//! The columns of a table an import read, each made ready when a question first reads it. The rows are all
//! there, decoded and checked, from the import on; telling a column's values apart, giving each row its code and
//! packing the codes takes as long as reading them did, and most questions read a few columns of a table. What adds up
//! or compares numbers reads them as they are ([`WaitingColumn::as_read`]): the first answer waits for no code. The
//! columns nobody asked for yet are made ready in the background once the session is idle ([`make_ready`]),
//! so that a question that comes later finds them as a load gives them.
//!
//! Role: load column (import-mode)

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::Duration;

use bicraft_scan::pool::{self, Once as _};
use bicraft_scan::{Added, ByValue, RealValues};
use bicraft_vertipaq::system::TextStorage;
use bicraft_vertipaq::{CodedColumn, GrowingColumn, NumberKind, encode::Runner};

use super::super::facts::Facts;
use super::{ColData, LiteralTable, Miss};

/// The number of each row of a column, for the expressions that read several columns.
#[derive(Debug, Clone)]
pub(crate) enum ByRow {
    /// Doubles, and whether some row has none.
    Reals(Arc<RealValues>, bool),
    /// Whole numbers, or units of Currency.
    Wholes(Arc<ByValue>, bool),
}

/// Some texts, and the rows that have one of them.
type Found = (Vec<String>, Arc<Vec<usize>>);

/// A column whose rows were read and wait to be numbered.
#[derive(Debug)]
pub(crate) struct WaitingColumn {
    /// Its rows, until they are. Who reads them meanwhile holds them too.
    rows: Mutex<Option<Arc<GrowingColumn>>>,
    /// The questions that read them so.
    served: AtomicUsize,
    /// Whether codes would make no question that adds them up, or looks for some of them, faster
    /// ([`GrowingColumn::has_many_numbers`]).
    many: OnceLock<bool>,
    /// Whether an expression over them reads the number of each row.
    spread: OnceLock<bool>,
    /// The number of each row, once an expression read them.
    by_row: OnceLock<Option<ByRow>>,
    /// The rows that have one of some texts, as questions asked: the visuals of a page ask the same.
    found: Mutex<Vec<Found>>,
    /// The bytes they take, about.
    bytes: usize,
    storage: TextStorage,
    /// A question waits for it: the background makes it without giving way.
    wanted: AtomicBool,
    data: OnceLock<Result<Arc<ColData>, Miss>>,
    /// The bytes it takes once ready: asked by each question that counts rows, and measured value by value.
    ready_bytes: OnceLock<usize>,
    /// What questions found of all its rows, then the ready column's too.
    facts: Arc<Facts>,
    /// Of rows only this session has: a save is to write them as they were read ([`WaitingColumn::stored`]).
    only_here: bool,
    /// The ready column has one value for two that were read, which are not two writings of one text, and nothing tells which.
    merged: AtomicBool,
    /// Its rows with every value, when the ready column has one value for two of them.
    exact: Mutex<Option<Exact>>,
}

/// The rows of a column whose ready form tells fewer values apart.
#[derive(Debug)]
enum Exact {
    Rows(Arc<GrowingColumn>),
    Column(CodedColumn),
}

impl WaitingColumn {
    pub fn new(rows: GrowingColumn, storage: TextStorage) -> Self {
        WaitingColumn {
            bytes: rows.heap_bytes(),
            rows: Mutex::new(Some(Arc::new(rows))),
            served: AtomicUsize::new(0),
            many: OnceLock::new(),
            spread: OnceLock::new(),
            by_row: OnceLock::new(),
            found: Mutex::default(),
            storage,
            wanted: AtomicBool::new(false),
            data: OnceLock::new(),
            ready_bytes: OnceLock::new(),
            facts: Arc::default(),
            only_here: false,
            merged: AtomicBool::new(false),
            exact: Mutex::default(),
        }
    }

    /// [`WaitingColumn::new`] of rows nothing gives again but their source: a save asks them of it.
    pub fn only_here(rows: GrowingColumn, storage: TextStorage) -> Self {
        WaitingColumn {
            only_here: true,
            ..Self::new(rows, storage)
        }
    }

    /// The rows as they were read, numbered as loading the table for a save numbers them: they stay here too.
    pub fn stored(&self) -> Result<CodedColumn, String> {
        let run = &crate::pbix_struct::on_pool;
        let finished = |rows: Arc<GrowingColumn>| Arc::unwrap_or_clone(rows).finish(run);
        // (they are taken before it is looked whether the column is ready: it is once they are gone)
        let rows = self.rows.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let Some(rows) = rows {
            return finished(rows).map_err(|e| e.to_string());
        }
        let ready = self.data().map_err(|m| match m {
            Miss::Unavailable(why) | Miss::Error(why) => why,
        })?;
        let exact = self.exact.lock().unwrap_or_else(PoisonError::into_inner);
        let made = match exact.as_ref() {
            Some(Exact::Rows(rows)) => finished(Arc::clone(rows)),
            Some(Exact::Column(column)) => Ok(column.clone()),
            None => ready.to_coded(),
        };
        made.map_err(|e| e.to_string())
    }

    /// [`WaitingColumn::stored`] of rows that their source would give again; `None`: they are not all told apart any more.
    pub fn stored_again(&self) -> Option<CodedColumn> {
        let made = self.stored().ok()?;
        // (looked at once they are made: it is told as they are)
        (!self.merged.load(Ordering::Acquire)).then_some(made)
    }

    /// What is known of the whole column.
    pub fn facts(&self) -> Arc<Facts> {
        Arc::clone(&self.facts)
    }

    /// The column, made ready now if it is not.
    pub fn data(&self) -> Result<Arc<ColData>, Miss> {
        if let Some(made) = self.data.get() {
            return made.clone();
        }
        self.wanted.store(true, Ordering::Release);
        self.data.once(|| self.make(&crate::pbix_struct::on_pool)).clone()
    }

    /// The column, if it is ready.
    pub fn ready(&self) -> Option<&Arc<ColData>> {
        self.data.get().and_then(|made| made.as_ref().ok())
    }

    /// Its rows as they were read, for a question that needs no code of them; `None`: they are
    /// ready, or about to be, or enough questions read them so for the next to have them ready.
    pub fn as_read(&self) -> Option<Arc<GrowingColumn>> {
        let rows = self.as_kept()?;
        let served = self.served.load(Ordering::Relaxed);
        let most = match served < MOST_SERVED || rows.told_apart() {
            true => MOST_SERVED,
            false => MOST_SERVED_APART,
        };
        (served < most || self.has_many(&rows)).then_some(rows)
    }

    fn has_many(&self, rows: &GrowingColumn) -> bool {
        // (a text of its own on nearly each row: what is looked for among them is looked for in as many texts either way)
        *(self.many).once(|| rows.has_many_numbers() || rows.texts_as_stored().is_some())
    }

    /// The rows that have one of `texts`, if they were looked for lately.
    pub fn found(&self, texts: &[&str]) -> Option<Arc<Vec<usize>>> {
        let found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        found
            .iter()
            .find(|(of, _)| of == texts)
            .map(|(_, rows)| Arc::clone(rows))
    }

    /// Keeps the rows that have one of `texts`, when they are few.
    pub fn keep_found(&self, texts: &[&str], rows: &Arc<Vec<usize>>) {
        if rows.len() > MOST_ROWS_FOUND {
            return;
        }
        let mut found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        if found.len() >= MOST_FOUND {
            found.remove(0);
        }
        found.push((texts.iter().map(|t| t.to_string()).collect(), Arc::clone(rows)));
    }

    /// Whether its rows wait and are numbers of so many values that an expression over them would read the number of each
    /// row, not a table of the values, once they have codes ([`ByValue`], [`RealValues::by_row`]): it needs none of these.
    pub fn is_by_row(&self) -> bool {
        let Some(rows) = self.as_kept() else { return false };
        let many = || rows.kind_as_read().is_some() && rows.has_spread_numbers();
        *self.spread.once(many) || always_by_row() && rows.kind_as_read().is_some()
    }

    /// [`WaitingColumn::by_row`], if somebody asked for it.
    pub fn by_row_made(&self) -> Option<&Option<ByRow>> {
        self.by_row.get()
    }

    /// The number of each row of such a column, made once; `None`: dates, or numbers that cannot be held so.
    pub fn by_row(&self) -> Option<ByRow> {
        if !self.is_by_row() {
            return None;
        }
        let made = self.by_row.once(|| {
            let rows = self.as_kept()?;
            let read = rows.as_read(&crate::pbix_struct::on_pool)?;
            let made = match read.kind() {
                NumberKind::Real => {
                    let of =
                        |from: usize, out: &mut [f64]| read.reals(from, f64::from_bits(Added::NO_REAL), out);
                    let (made, blank) = RealValues::of_read(read.len(), of)?;
                    ByRow::Reals(Arc::new(made), blank)
                }
                kind @ (NumberKind::Int | NumberKind::Decimal) => {
                    let of = |from: usize, out: &mut [i64]| read.wholes(from, Added::NO_WHOLE, out);
                    let made = ByValue::of_read(read.len(), read.ends(), of)?;
                    ByRow::Wholes(Arc::new(made), kind == NumberKind::Decimal)
                }
                NumberKind::DateTime => return None,
            };
            bicraft_env::timings::mark("imported column: a number for each row");
            Some(made)
        });
        made.clone()
    }

    /// The same however many questions read them.
    pub fn as_kept(&self) -> Option<Arc<GrowingColumn>> {
        if self.ready().is_some() {
            return None;
        }
        self.rows.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Notes that a question read its rows as they are.
    pub fn serve(&self) {
        self.served.fetch_add(1, Ordering::Relaxed);
    }

    /// The bytes held for it, about.
    pub fn bytes(&self) -> usize {
        let by_row = match self.by_row.get() {
            Some(Some(ByRow::Reals(v, _))) => v.bytes(),
            Some(Some(ByRow::Wholes(v, _))) => v.bytes(),
            _ => 0,
        };
        self.ready().map_or(self.bytes.saturating_add(by_row), |c| {
            *self.ready_bytes.once(|| super::super::memory::base_bytes(c))
        })
    }

    fn keep_exact(&self, exact: Exact) {
        *self.exact.lock().unwrap_or_else(PoisonError::into_inner) = Some(exact);
    }

    /// Numbers its rows on the threads of `run`.
    fn make(&self, run: Runner<'_>) -> Result<Arc<ColData>, Miss> {
        let made = self.numbered(run)?;
        made.derived.set_facts(self.facts());
        // (the number of each row is the same once it has a code)
        match self.by_row.get() {
            Some(Some(ByRow::Reals(v, _))) => drop(made.derived.get().reals.set(Some(Arc::clone(v)))),
            Some(Some(ByRow::Wholes(v, _))) => drop(made.derived.get().by_value.set(Some(Arc::clone(v)))),
            _ => {}
        }
        Ok(made)
    }

    fn numbered(&self, run: Runner<'_>) -> Result<Arc<ColData>, Miss> {
        let held = || self.rows.lock().unwrap_or_else(PoisonError::into_inner);
        let lost = || Miss::Error("a column could not be stored".into());
        let rows = held().clone().ok_or_else(lost)?;
        let form = bicraft_env::timings::on().then(|| rows.form());
        let ready = || {
            if let Some(form) = &form {
                bicraft_env::timings::mark(&format!("imported column: ready, {form}"));
            }
        };
        let failed = |e: bicraft_vertipaq::Error| Miss::Error(e.to_string());
        if let Some(chunks) = rows.by_chunks(run).map_err(failed)? {
            let values = chunks.distinct_len();
            let made = ColData::of_chunks(chunks, &self.storage)?;
            // (texts stored as one are made one by the save too, which takes no time to speak of)
            if made.values.len() != values {
                match self.only_here {
                    true => self.keep_exact(Exact::Rows(Arc::clone(&rows))),
                    // (the save makes texts one in the same way)
                    false if matches!(made.values.held(), super::Held::Texts(_)) => {}
                    false => self.merged.store(true, Ordering::Release),
                }
            }
            drop(rows);
            *held() = None;
            ready();
            return Ok(Arc::new(made));
        }
        // (numbers that are near one another, or few: a question may read them until the codes are there)
        let apart = rows.numbered_apart(run);
        // (from here on the rows are held nowhere else: a question stopped before the column is made would lose them, G1258)
        let column = pool::unstopped(|| {
            let column = match apart {
                Ok(None) => {
                    *held() = None;
                    // (whoever reads them now goes on with them: a copy of what is kept in few bytes is numbered)
                    Arc::unwrap_or_clone(rows).finish_loose(run)
                }
                made => {
                    drop(rows);
                    *held() = None;
                    made.map(Option::unwrap_or_default)
                }
            };
            column.and_then(|c| c.canonicalize(&self.storage))
        });
        let column = column.map_err(|e| Miss::Error(e.to_string()))?;
        if !super::kept_apart(&column) {
            match self.only_here {
                true => self.keep_exact(Exact::Column(column.clone())),
                false => self.merged.store(true, Ordering::Release),
            }
        }
        let made = pool::unstopped(|| ColData::of_loaded(column)).map(Arc::new);
        ready();
        made
    }
}

/// Makes ready, on this thread and those of the background, the columns of `tables` that no question read yet.
/// Their work stops between two of its tasks as long as `idle` is false, unless a question waits for the column
/// being made, and ends with the tables: nobody reads them any more.
pub(crate) fn make_ready(tables: Vec<Weak<LiteralTable>>, idle: impl Fn() -> bool + Sync) {
    // a question never waits behind them for a worker
    let threads = bicraft_scan::configured_threads();
    for table in tables {
        let columns = table.upgrade().map(|t| t.waiting.values().cloned().collect());
        let columns: Vec<Arc<WaitingColumn>> = columns.unwrap_or_default();
        for column in columns {
            let give_way = || {
                while !idle() && !column.wanted.load(Ordering::Acquire) && table.strong_count() > 0 {
                    std::thread::sleep(PAUSE);
                }
            };
            give_way();
            if table.strong_count() == 0 {
                break;
            }
            column.data.once(|| {
                pool::set_background(Some(threads));
                let made = column.make(&|n, task| {
                    pool::run(n, |i| {
                        give_way();
                        task(i);
                    })
                });
                pool::set_background(None);
                made
            });
        }
    }
    // (the rows as they were read are let go of)
    bicraft_mem::give_back();
}

/// The questions that read a column's rows as they are before it is made ready for the next one. When each chunk has its
/// values told apart, the first alone: the codes cost little more than one such reading, and who comes back reads them several
/// times faster. When they are not, numbering the rows takes what some eight more such readings do over the codes': half of
/// that is spent on them first. A column with a number of its own on nearly each row is read so however many come back: its
/// codes make no sum faster.
const MOST_SERVED: usize = 1;
const MOST_SERVED_APART: usize = 4;

/// The lists of texts whose rows a column keeps, most, and the rows of one.
const MOST_FOUND: usize = 32;
const MOST_ROWS_FOUND: usize = 1 << 10;

#[cfg(test)]
thread_local! {
    /// Whether this thread's expressions read every column of numbers by row, whatever its values are.
    pub(crate) static ALWAYS_BY_ROW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn always_by_row() -> bool {
    ALWAYS_BY_ROW.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn always_by_row() -> bool {
    false
}

/// How long the background waits before it looks again whether the session is idle.
const PAUSE: Duration = Duration::from_millis(2);

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::AtomicUsize;

    use bicraft_vertipaq::Rows;

    use super::*;

    /// Whole numbers far apart, each on a few rows: they wait to be numbered.
    fn numbers(rows: usize) -> GrowingColumn {
        let mut column = GrowingColumn::default();
        for from in (0..rows).step_by(1 << 16) {
            let value = |i: usize| ((i % 200_003) as i64).wrapping_mul(0x9e37_79b9_7f4a_7c15u64 as i64);
            let values = (from..rows.min(from + (1 << 16))).map(value).collect();
            column
                .append(Rows::Int(values, Vec::new()), &crate::pbix_struct::on_pool)
                .unwrap();
        }
        assert!(column.waiting_bytes() > 0);
        column
    }

    /// A column whose chunks told their values apart is read as it was kept by one question, one of numbers that wait to be
    /// numbered by a few, and one with a number of its own on each row by however many.
    #[test]
    fn a_column_is_read_as_kept_as_long_as_its_codes_would_cost_more() {
        let of = |value: &dyn Fn(i64) -> i64, coded: bool| {
            let mut kept = GrowingColumn::default();
            for from in 0..4i64 {
                let rows: Vec<i64> = (0..50_000).map(|i| value(from * 50_000 + i)).collect();
                let on_pool = &crate::pbix_struct::on_pool;
                match coded {
                    true => {
                        let cells = rows.into_iter().map(bicraft_vertipaq::CellValue::Int);
                        let chunk = bicraft_vertipaq::CodedColumn::from_values(cells.collect()).unwrap();
                        kept.append_coded_later(chunk, on_pool).unwrap();
                    }
                    false => kept.append_later(Rows::Int(rows, Vec::new()), on_pool).unwrap(),
                }
            }
            let column = WaitingColumn::new(kept, TextStorage::default());
            (0..20)
                .take_while(|_| column.as_read().map(|_| column.serve()).is_some())
                .count()
        };
        assert_eq!(of(&|i| i % 30, true), MOST_SERVED);
        assert_eq!(of(&|i| i * 7 % 9_000, false), MOST_SERVED_APART);
        assert_eq!(of(&|i| i * 7_919, false), 20);
    }

    /// Numbers of many values are given to expressions by row though a fifth of the rows have the same one; few values, however
    /// spread among the rows, are left to their codes.
    #[test]
    fn numbers_of_many_values_are_read_by_row() {
        let of = |value: &dyn Fn(i64) -> i64| {
            let mut kept = GrowingColumn::default();
            for from in 0..8i64 {
                let rows: Vec<i64> = (0..100_000).map(|i| value(from * 100_000 + i)).collect();
                kept.append_later(Rows::Int(rows, Vec::new()), &crate::pbix_struct::on_pool)
                    .unwrap();
            }
            let column = WaitingColumn::new(kept, TextStorage::default());
            (column.is_by_row(), column.by_row().is_some())
        };
        // (in no order)
        let mixed = |i: i64| ((i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40) as i64;
        assert_eq!(of(&|i| mixed(i) % 700_000), (true, true));
        assert_eq!(
            of(&|i| if i % 5 == 0 { 0 } else { mixed(i) % 700_000 }),
            (true, true)
        );
        assert_eq!(of(&|i| mixed(i) % 20_000), (false, false));
        assert_eq!(of(&|i| i % 5), (false, false));
    }

    /// Chunks that told their own values apart, some of them stored as one, make the column that numbering each row does.
    #[test]
    fn chunks_with_values_of_their_own_make_the_column_of_their_rows() {
        use bicraft_vertipaq::CellValue;
        let storage = TextStorage::for_culture("en-US", true);
        let spelled = ["Ab", "ab", "x ", "x", "", "Zz", "ab ", "é"];
        let text = |i: usize| match i * 7919 % 13 {
            n if n < spelled.len() => CellValue::Text(spelled[n].into()),
            8 => CellValue::Null,
            n => CellValue::Text(format!("t{}", n + i / 700)),
        };
        // (two zeros are one value, whichever sign the first has)
        let number = |i: usize| match i * 31 % 9 {
            0 => CellValue::Real(-0.0),
            1 => CellValue::Real(0.0),
            2 => CellValue::Null,
            n => CellValue::Real((n + i / 900) as f64 / 3.0),
        };
        let cells: [&dyn Fn(usize) -> CellValue; 2] = [&text, &number];
        for cell in cells {
            let (mut kept, mut pushed) = (GrowingColumn::default(), CodedColumn::default());
            for from in (0..3_000).step_by(500) {
                let mut chunk = CodedColumn::default();
                for i in from..from + 500 {
                    chunk.push(cell(i)).unwrap();
                    pushed.push(cell(i)).unwrap();
                }
                kept.append_coded_later(chunk, &crate::pbix_struct::on_pool)
                    .unwrap();
            }
            assert!(kept.by_chunks(&crate::pbix_struct::on_pool).unwrap().is_some());
            let made = WaitingColumn::new(kept, storage).data().unwrap();
            let want = ColData::of_loaded(pushed.canonicalize(&storage).unwrap()).unwrap();
            assert_eq!(*made, want);
        }
    }

    /// G1258: a question stopped while it numbered a column nobody had read left it without its rows, and every later one was
    /// refused. Stopped at each of its first looks, it leaves a column that the next one reads whole.
    #[test]
    fn a_question_stopped_while_it_numbers_a_column_leaves_it_whole() {
        let whole = numbers(1 << 19).finish(&crate::pbix_struct::on_pool).unwrap();
        let want = ColData::of_loaded(whole).unwrap();
        for at in 0..4 {
            let column = WaitingColumn::new(numbers(1 << 19), TextStorage::default());
            let asked = AtomicUsize::new(0);
            let stop = pool::Stop::when(move || asked.fetch_add(1, Ordering::Relaxed) >= at);
            // (stopped or not: what it leaves is what counts)
            let _ = pool::stoppable(stop, || column.data().is_ok());
            assert_eq!(*column.data().unwrap(), want, "stopped at look {at}");
        }
    }

    /// A question that needs the column the background is making gets it though the session is not idle, the
    /// question itself being what keeps it busy, and gets the one it would have made.
    #[test]
    fn a_question_has_the_column_the_background_began() {
        let mut table = LiteralTable::of(1 << 19, HashMap::new());
        let column = Arc::new(WaitingColumn::new(numbers(1 << 19), TextStorage::default()));
        table.waiting.insert("n".into(), Arc::clone(&column));
        let table = Arc::new(table);
        // idle until its work has begun, then never again
        let asked = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        let tables = vec![Arc::downgrade(&table)];
        std::thread::spawn(move || make_ready(tables, || count.fetch_add(1, Ordering::Relaxed) < 3));
        while asked.load(Ordering::Relaxed) < 5 {
            std::thread::sleep(PAUSE);
        }
        assert!(column.ready().is_none(), "it gives way");
        let made = table.column("n").unwrap().unwrap();
        let whole = numbers(1 << 19).finish(&crate::pbix_struct::on_pool).unwrap();
        assert_eq!(*made, ColData::of_loaded(whole).unwrap());
    }
}
