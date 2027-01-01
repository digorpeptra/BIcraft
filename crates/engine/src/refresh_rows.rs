//! The rows of a project's refresh while it runs: a table's, loaded as those of a `.pbix` are, are coded and never
//! one value for each cell, and once the tables loaded are large they wait in a temporary file, as the bytes the
//! data file will have (G438).
//!
//! Role: load table (streaming)

use bicraft_model::NameCase;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use bicraft_data::store::{Packed, Snapshot, StoredColumn, StoredTable, WriteError, checked, pack};
use bicraft_env::aside::SetAside;
use bicraft_model::{DataType, Partition, SemanticModel, Table};
use bicraft_vertipaq::JoinedColumn;

use crate::Session;
use crate::pbix_struct::{LoadError, load_columns, on_pool, stored_coded};
use crate::query_diagnostics::{Diagnostics, For};
use crate::refresh_parallel::Halt;
use crate::refresh_ranges::{Job, Piece};
use crate::write_memory::HELD_FILES;

/// Where the rows of the tables loaded wait for the file to be written.
pub(crate) struct Shelf {
    aside: SetAside,
    /// The bytes of those that stay in memory.
    held: AtomicUsize,
}

#[cfg(test)]
thread_local! {
    /// Bytes the shelves dropped by this thread had put in their temporary file.
    pub(crate) static SHELVED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
impl Drop for Shelf {
    fn drop(&mut self) {
        SHELVED.with(|b| b.set(b.get().max(self.aside.bytes())));
    }
}

impl Shelf {
    pub(crate) fn new() -> Shelf {
        Shelf {
            aside: SetAside::new(crate::preview::memory::spill_dir(), 0),
            held: AtomicUsize::new(0),
        }
    }

    /// What to tell of the temporary file ([`SetAside::told`]).
    pub(crate) fn told(&self) -> Option<String> {
        self.aside.told()
    }

    /// Takes the columns of a table: they stay in memory while all there are take little.
    pub(crate) fn take(&self, columns: &mut [StoredColumn]) -> Result<(), bicraft_data::Error> {
        let bytes = |c: &StoredColumn| c.heap_bytes();
        let all = columns.iter().map(bytes).fold(0, usize::saturating_add);
        let mut held = self.held.fetch_add(all, Ordering::Relaxed).saturating_add(all);
        let mut turns: Vec<&mut StoredColumn> = columns.iter_mut().collect();
        turns.sort_by_key(|c| std::cmp::Reverse(bytes(c)));
        let mut gone = false;
        for c in turns {
            if held <= HELD_FILES {
                break;
            }
            let was = bytes(c);
            c.set_aside(&self.aside)?;
            let less = was.saturating_sub(bytes(c));
            gone |= less > 0;
            held = held.saturating_sub(less);
            self.held.fetch_sub(less, Ordering::Relaxed);
        }
        if gone {
            bicraft_mem::give_back();
        }
        Ok(())
    }
}

/// The data columns of `t` when the model says the type of each: their rows are then coded as they are read.
fn typed(t: &Table) -> Option<Vec<&bicraft_model::Column>> {
    let data = t.columns.iter();
    let data: Vec<_> = data
        .filter(|c| c.expression.is_none() && !c.is_row_number())
        .collect();
    let known = !data.is_empty() && data.iter().all(|c| c.data_type != DataType::Unknown);
    known.then_some(data)
}

/// What the loads of a refresh share.
#[derive(Clone, Copy)]
pub(crate) struct Loads<'a> {
    pub model: &'a SemanticModel,
    /// The folder the queries may read, for what is said of a file.
    pub root: Option<&'a Path>,
    pub halt: &'a Halt,
    /// Where the rows are counted while they load.
    pub pool: &'static bicraft_mem::Pool,
    /// Who is told how many rows are read.
    pub told: Option<&'a crate::Teller>,
    /// Where the queries run are recorded, while query diagnostics run.
    pub diagnostics: &'a Diagnostics,
}

impl Loads<'_> {
    /// Why a query gave no rows: where an M error starts (the step, the cell, the value it read); only a failing
    /// table pays for finding it (G124).
    fn why(&self, e: LoadError, query: &str, opts: &bicraft_data::SourceOptions) -> String {
        match e {
            LoadError::Source(e) => {
                self.halt.note(&e);
                crate::m_error_context::load_failure(&e, query, opts, self.root)
            }
            LoadError::Rows(e) => e,
        }
    }
}

/// [`part_rows`] of the partition `named` of `t`, recorded while query diagnostics run.
fn load_part(
    of: &Loads<'_>,
    t: &Table,
    (part, named): (&Partition, Option<&str>),
    opts: &bicraft_data::SourceOptions,
) -> Result<Vec<StoredColumn>, LoadError> {
    let count = |columns: &Vec<StoredColumn>| rows(columns);
    of.diagnostics
        .load(For::Refresh, (&t.name, named), opts, count, |opts| {
            part_rows(of, t, part, opts)
        })
}

/// The rows of the partition `part` of `t`.
fn part_rows(
    of: &Loads<'_>,
    t: &Table,
    part: &Partition,
    opts: &bicraft_data::SourceOptions,
) -> Result<Vec<StoredColumn>, LoadError> {
    let opts = &bicraft_data::SourceOptions {
        rows_read: of.told.map(|told| told.rows_of(&t.name)),
        ..opts.clone()
    };
    let query = part.expression.as_deref();
    let query = query.filter(|_| part.source_type.eq_ignore_ascii_case("m"));
    let (Some(columns), Some(query)) = (typed(t), query) else {
        let data = bicraft_data::load_partition_opts(part, &t.columns, opts).map_err(LoadError::Source)?;
        return data.try_into().map_err(LoadError::Source);
    };
    let loaded = load_columns(t, of.model, query, opts, of.pool)?;
    let column = |(name, rows): (String, _)| {
        let of = columns.iter().find(|c| c.name == name);
        StoredColumn::new(name, of.map_or(DataType::Unknown, |c| c.data_type), rows)
    };
    Ok(loaded.into_iter().map(column).collect())
}

/// The rows of a table put together part after part, then stored as the model stores them.
#[derive(Default)]
struct Joined(Vec<(String, DataType, JoinedColumn)>);

impl Joined {
    fn append(&mut self, part: Vec<StoredColumn>) -> Result<(), String> {
        for c in part {
            let rows = c.rows().map_err(|e| e.to_string())?;
            let (name, data_type) = (c.name.clone(), c.data_type);
            drop(c);
            let rows = std::sync::Arc::unwrap_or_clone(rows);
            let at = match self.0.iter().position(|(n, ..)| *n == name) {
                Some(at) => at,
                None => {
                    self.0.push((name, data_type, JoinedColumn::default()));
                    self.0.len().saturating_sub(1)
                }
            };
            if let Some((_, _, all)) = self.0.get_mut(at) {
                all.append(rows, &on_pool).map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }

    fn finish(self, model: &SemanticModel) -> Result<Vec<StoredColumn>, String> {
        let one = |(name, data_type, all): (String, DataType, JoinedColumn)| {
            let rows = all.finish(&on_pool).map_err(|e| e.to_string())?;
            Ok(StoredColumn::new(
                name,
                data_type,
                stored_coded(model, true, rows)?,
            ))
        };
        let columns = self.0.into_iter().map(one).collect::<Result<Vec<_>, String>>()?;
        checked(columns).map_err(|e| e.to_string())
    }
}

/// How many rows `columns` have.
pub(crate) fn rows(columns: &[StoredColumn]) -> usize {
    columns.first().map_or(0, StoredColumn::len)
}

/// The rows of an import table's M partitions, concatenated in partition order and stored as the
/// model stores them. With the rows of each partition.
pub(crate) fn load_query(
    of: &Loads<'_>,
    t: &Table,
    part_opts: &[bicraft_data::SourceOptions],
) -> Result<(Vec<StoredColumn>, Vec<usize>), String> {
    let mut all = Joined::default();
    let mut counts = Vec::with_capacity(t.partitions.len());
    for (part, opts) in t.partitions.iter().zip(part_opts) {
        let query = part.expression.as_deref().unwrap_or_default();
        let named = (t.partitions.len() > 1).then_some(part.name.as_str());
        let part = load_part(of, t, (part, named), opts).map_err(|e| of.why(e, query, opts))?;
        counts.push(rows(&part));
        all.append(part)?;
    }
    Ok((all.finish(of.model)?, counts))
}

/// The rows of a table read by the ranges of its refresh policy: those held in `previous`, and
/// those `job` reads from the source, partition after partition; with each partition's rows. At most `most`.
pub(crate) fn load_ranges(
    of: &Loads<'_>,
    t: &Table,
    job: &Job,
    opts: &bicraft_data::SourceOptions,
    previous: Option<&StoredTable>,
    most: usize,
) -> Result<(Vec<StoredColumn>, Vec<usize>), String> {
    let query = Partition {
        name: t.name.clone(),
        source_type: "m".into(),
        expression: Some(job.source.clone()),
        ..Partition::default()
    };
    let is_data = |name: &str| {
        let mut data = t.columns.iter().filter(|c| c.expression.is_none());
        data.any(|c| c.name.same_name(name))
    };
    // (read back once, whatever the number of ranges)
    let holds = |p: &Piece| matches!(p, Piece::Held(_, n) if *n > 0);
    let mut held = Vec::new();
    if job.pieces().any(|(_, pieces)| pieces.iter().any(holds)) {
        let st = previous.ok_or("internal: no rows are held")?;
        for c in st.columns.iter().filter(|c| is_data(&c.name)) {
            held.push((c, c.rows().map_err(|e| e.to_string())?));
        }
    }
    let mut all = Joined::default();
    let (mut counts, mut total) = (Vec::new(), 0usize);
    for (name, pieces) in job.pieces() {
        let mut here = 0usize;
        for piece in pieces {
            let columns = match piece {
                Piece::Held(_, 0) => continue,
                Piece::Held(first, n) => {
                    let end = first.saturating_add(*n);
                    let part = held.iter().map(|(c, rows)| {
                        Some(StoredColumn::new(
                            c.name.clone(),
                            c.data_type,
                            rows.range(*first, end)?,
                        ))
                    });
                    part.collect::<Option<Vec<_>>>().ok_or("internal: rows held")?
                }
                Piece::Read(start, end) => {
                    if of.halt.stops() {
                        return Err(format!("partition `{name}`: not read"));
                    }
                    let mut opts = opts.clone();
                    crate::refresh_ranges::bind(&mut opts, *start, *end);
                    load_part(of, t, (&query, Some(name)), &opts)
                        .map_err(|e| format!("partition `{name}`: {}", of.why(e, &job.source, &opts)))?
                }
            };
            here = here.saturating_add(rows(&columns));
            total = total.saturating_add(rows(&columns));
            if total > most {
                return Err(format!("more than {most} rows"));
            }
            all.append(columns)?;
        }
        counts.push(here);
    }
    Ok((all.finish(of.model)?, counts))
}

/// The file of `snap`, compressed in memory or, when it is large, in a temporary file: the one it replaces is
/// written over once all of it is there.
pub(crate) fn packed(s: &Session, snap: &Snapshot) -> Result<Packed, String> {
    let body = SetAside::new(crate::preview::memory::spill_dir(), HELD_FILES).start();
    pack(snap, body, crate::refresh::MAX_SNAPSHOT_BYTES, &|| {
        !s.is_cancelled()
    })
    .map_err(|e| match e {
        WriteError::Io(e) => bicraft_env::files::explain(&e),
        WriteError::Rows(e) => e.to_string(),
        WriteError::Stopped => crate::CANCELLED.into(),
    })
}
