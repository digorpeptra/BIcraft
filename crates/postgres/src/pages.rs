//! A large table read by several connections, each a range of the table's pages after another
//! (PostgreSQL documentation, "System Columns", `ctid`; "TID Range Scan" since PostgreSQL 14).
//!
//! Role: read postgresql table (streaming)
//!
//! They all read one state of the table: the first connection opens a `REPEATABLE READ` transaction and
//! exports its snapshot (`pg_export_snapshot`), the others import it (`SET TRANSACTION SNAPSHOT`) before
//! they read. A server that refuses any of it (a pooler that gives no transaction of its own, a server that
//! only speaks PostgreSQL's protocol) has the table read by one connection, as before; one that refuses more
//! connections has it read by those it gave. The rows are handed over in the order of the pages, the one a
//! scan of the whole table has.

use std::net::{Shutdown, TcpStream};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bicraft_data::connect::{
    ChunkMaker, ColumnChunks, ConnectError, ConnectErrorKind, MadeChunks, RemoteValue,
};

use crate::conn::{Conn, Range, stopped};
use crate::proto::Field;
use crate::sql;

/// The pages of a table worth several connections: under 32 MB one has read it before the others are signed in.
pub(crate) const MANY: u64 = 4_096;
/// The pages of a range: a round trip to a distant server costs little beside them.
const RANGE: u64 = 4_096;
/// The most connections a table is read by: a server has other users.
const CONNECTIONS: usize = 4;
/// The most connections open at once beside the first one of each table, whatever is loaded: a refresh reads
/// several tables together, and a server allows so many connections and no more.
const BESIDE: usize = 6;
/// Those that are open.
static OPEN: AtomicUsize = AtomicUsize::new(0);

/// Leave to open some connections beside a table's first one, given back when dropped.
pub(crate) struct Leave<'a> {
    open: &'a AtomicUsize,
    pub(crate) count: usize,
}

impl Leave<'static> {
    /// Leave for `count` connections, or as many as are left.
    pub(crate) fn of(count: usize) -> Self {
        Leave::among(&OPEN, count)
    }
}

impl<'a> Leave<'a> {
    fn among(open: &'a AtomicUsize, count: usize) -> Self {
        let taken = |now: usize| count.min(BESIDE.saturating_sub(now));
        let before = open.try_update(Ordering::AcqRel, Ordering::Acquire, |now| {
            Some(now.saturating_add(taken(now)))
        });
        // (the update always gives a number, the one before it)
        let count = taken(before.unwrap_or(BESIDE));
        Leave { open, count }
    }
}

impl Drop for Leave<'_> {
    fn drop(&mut self) {
        self.open.fetch_sub(self.count, Ordering::AcqRel);
    }
}

/// Chunks of a range made before its turn comes.
const AHEAD: usize = 8;

/// How many connections this machine reads a table of `pages` pages by.
pub(crate) fn connections(pages: u64) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let ranges = usize::try_from(pages.div_ceil(RANGE)).unwrap_or(usize::MAX);
    cores.min(CONNECTIONS).min(ranges)
}

/// The snapshot the first connection exported and the pages of the table it saw.
pub(crate) struct Shared {
    pub(crate) snapshot: String,
    pub(crate) pages: u64,
}

const BEGIN: &str = "BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY";

/// Opens the transaction every connection reads in, on the first one, for `table` (a quoted name).
pub(crate) fn share(c: &mut Conn, table: &str) -> Result<Shared, ConnectError> {
    let name = sql::text_literal(table).map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))?;
    let said = c.simple_query(
        &format!(
            "{BEGIN}; SELECT pg_catalog.pg_export_snapshot(), (pg_catalog.pg_relation_size({name}::regclass) \
             / pg_catalog.current_setting('block_size')::bigint)::bigint"
        ),
        1,
    )?;
    match said.rows.first().map(Vec::as_slice) {
        Some([RemoteValue::Text(snapshot), RemoteValue::Int(pages)]) => Ok(Shared {
            snapshot: snapshot.clone(),
            pages: u64::try_from(*pages).unwrap_or(0),
        }),
        _ => Err(ConnectError::new(
            ConnectErrorKind::DataSource,
            "PostgreSQL: the server exported no snapshot",
        )),
    }
}

/// [`share`] when no table is named: the snapshot.
pub(crate) fn share_snapshot(c: &mut Conn) -> Result<String, ConnectError> {
    let said = c.simple_query(&format!("{BEGIN}; SELECT pg_catalog.pg_export_snapshot()"), 1)?;
    match said.rows.first().map(Vec::as_slice) {
        Some([RemoteValue::Text(snapshot)]) => Ok(snapshot.clone()),
        _ => Err(ConnectError::new(
            ConnectErrorKind::DataSource,
            "PostgreSQL: the server exported no snapshot",
        )),
    }
}

/// How long another connection may take to open the shared transaction: a pooler that has no more connections for it
/// answers nothing until one is given back, which may be the one that waits for it here.
const JOINED_WITHIN: Duration = Duration::from_secs(2);

/// Opens the same transaction on another connection.
pub(crate) fn join(c: &mut Conn, shared: &Shared) -> Result<(), ConnectError> {
    let snapshot = sql::text_literal(&shared.snapshot)
        .map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))?;
    let statement = format!("{BEGIN}; SET TRANSACTION SNAPSHOT {snapshot}; SELECT 1 AS ok");
    c.within(JOINED_WITHIN, |c| c.simple_query(&statement, 1))
        .map(|_| ())
}

/// Ends the transaction; the connection waits for a statement again.
pub(crate) fn end(c: &mut Conn) -> Result<(), ConnectError> {
    c.simple_query("ROLLBACK; SELECT 1 AS ok", 1).map(|_| ())
}

/// The statement of range `at`: `text`, a `SELECT … FROM table` alone, over its pages. The last range has no end.
pub(crate) fn range_of(text: &str, at: u64, last: bool) -> String {
    let from = at.saturating_mul(RANGE);
    let to = from.saturating_add(RANGE);
    if last {
        format!("{text} WHERE ctid >= '({from},0)'::tid")
    } else {
        format!("{text} WHERE ctid >= '({from},0)'::tid AND ctid < '({to},0)'::tid")
    }
}

/// The ranges of a table of `pages` pages.
pub(crate) fn ranges(pages: u64) -> u64 {
    pages.div_ceil(RANGE).max(1)
}

/// What a thread says of a range: the rows of its next chunk, or why there are no more.
type Said = Result<MadeChunks, ConnectError>;

/// Reads the rows of the `ranges` statements `range` gives by `conns`, all in the shared transaction, and hands them to
/// `out` in their order: `fields` are their columns, `max_rows` the most rows they may have.
pub(crate) fn read(
    conns: &mut [Conn],
    range: &(dyn Fn(u64) -> String + Sync),
    ranges: u64,
    fields: &[Field],
    max_rows: usize,
    out: &mut ColumnChunks<'_>,
) -> Result<(), ConnectError> {
    let count = usize::try_from(ranges).unwrap_or(usize::MAX);
    let maker = out.maker();
    let begun = Instant::now();
    let ends = bicraft_env::deadline::here();
    let (next, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
    let sockets: Vec<TcpStream> = conns.iter().filter_map(Conn::socket).collect();
    std::thread::scope(|scope| {
        // each range has a queue of its own: the thread that reads the one whose turn it is never waits for another
        let (starts, started) = sync_channel::<(usize, Receiver<Said>)>(1);
        let claim = Arc::new(Mutex::new(starts));
        let mut working = false;
        for c in conns.iter_mut() {
            let (next, stop, maker, claim, ends) = (&next, &stop, &maker, Arc::clone(&claim), &ends);
            let work = move || {
                let _ends = bicraft_env::deadline::enter(ends.clone());
                loop {
                    // (claimed and announced together: the receivers come in the order of the ranges, near enough)
                    let (at, say) = {
                        let starts = claim.lock().unwrap_or_else(PoisonError::into_inner);
                        let at = next.fetch_add(1, Ordering::Relaxed);
                        if at >= count || stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let (say, said) = sync_channel(AHEAD);
                        if starts.send((at, said)).is_err() {
                            return;
                        }
                        (at, say)
                    };
                    let statement = range(at as u64);
                    let range = Range {
                        statement: &statement,
                        fields,
                        begun,
                        stop,
                    };
                    if !one(c, &range, maker, &say) {
                        return;
                    }
                }
            };
            let thread = std::thread::Builder::new().name("bicraft-pages".into());
            // (one that does not start leaves its ranges to the others)
            working |= bicraft_env::threads::let_go_in(scope, thread, work).is_ok();
        }
        drop(claim);
        if !working {
            return Err(stopped());
        }
        let handed = hand_over(&started, count, max_rows, out);
        stop.store(true, Ordering::Relaxed);
        // (a thread that waits for room in a queue finds its receiver gone)
        drop(started);
        if handed.is_err() {
            // one that waits for the server waits no longer: its connection is not used again
            for s in &sockets {
                let _ = s.shutdown(Shutdown::Both);
            }
        }
        handed
    })
}

/// Reads one range and says its rows; `false` when the connection is not to read another.
fn one(c: &mut Conn, range: &Range<'_>, maker: &ChunkMaker, say: &SyncSender<Said>) -> bool {
    let mut give = |made: MadeChunks| say.send(Ok(made)).map_err(|_| stopped());
    let read = std::panic::catch_unwind(AssertUnwindSafe(|| c.range(range, maker, &mut give)));
    match read.unwrap_or_else(|_| Err(stopped())) {
        Ok(()) => true,
        Err(e) => {
            // (nobody listens any more when the read was stopped)
            let _ = say.send(Err(e));
            false
        }
    }
}

/// Hands the rows of every range over in their order; the first error of the first range that has one ends it.
fn hand_over(
    started: &Receiver<(usize, Receiver<Said>)>,
    count: usize,
    max_rows: usize,
    out: &mut ColumnChunks<'_>,
) -> Result<(), ConnectError> {
    let mut rows = 0usize;
    for at in 0..count {
        let (which, said) = started.recv().map_err(|_| stopped())?;
        if which != at {
            return Err(stopped());
        }
        for made in said {
            let made = made?;
            rows = rows.saturating_add(made.row_count());
            if rows > max_rows {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("PostgreSQL: the query returned more than {max_rows} rows"),
                ));
            }
            out.hand_made(made)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tables loaded together open no more connections than a server can be asked for, and what one gives back
    /// another takes.
    #[test]
    fn tables_read_together_share_the_connections() {
        let open = AtomicUsize::new(0);
        let first = Leave::among(&open, 3);
        let second = Leave::among(&open, 3);
        let third = Leave::among(&open, 3);
        assert_eq!([first.count, second.count, third.count], [3, BESIDE - 3, 0]);
        drop(first);
        drop(third);
        assert_eq!(Leave::among(&open, 9).count, 3);
        drop(second);
        assert_eq!(open.load(Ordering::Relaxed), 0);
    }

    /// Every page is in one range, whatever the table's size, and those added since are in the last.
    #[test]
    fn ranges_hold_every_page_once() {
        for pages in [0, 1, RANGE - 1, RANGE, RANGE + 1, RANGE * 3 + 7] {
            let n = ranges(pages);
            let text: Vec<String> = (0..n).map(|i| range_of("SELECT 1", i, i + 1 == n)).collect();
            for (i, t) in text.iter().enumerate() {
                let from = i as u64 * RANGE;
                assert!(t.contains(&format!(">= '({from},0)'")), "{t}");
                assert_eq!(i + 1 == text.len(), !t.contains('<'), "{t}");
            }
            for (a, b) in text.iter().zip(text.iter().skip(1)) {
                let end = a.split("< ").nth(1);
                assert!(
                    end.is_some_and(|e| b.contains(&format!(">= {e}"))),
                    "{a} then {b}"
                );
            }
            assert!((n - 1) * RANGE <= pages);
        }
    }
}
