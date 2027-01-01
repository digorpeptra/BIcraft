//! The rows of a project's last refresh as the evaluator reads them: each column is made ready when a table that has it
//! is first asked for, and what the file gave goes then, so that no row is held twice (G916).
//!
//! Role: store table (incremental)

use bicraft_model::NameCase;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use bicraft_data::store::{Snapshot, StoredColumn};
use bicraft_scan::pool::{self, Once as _};

use super::store::{ColData, Miss};
use crate::refresh::RANGES;
use crate::refresh_ranges::State;

/// See the module documentation.
#[derive(Debug)]
pub(crate) struct OwnRows {
    /// What the file says beside the rows.
    pub refreshed_at: String,
    pub notes: Vec<(String, String)>,
    tables: Vec<OwnTable>,
}

/// A table of the last refresh.
#[derive(Debug)]
pub(crate) struct OwnTable {
    name: String,
    origin: String,
    rows: usize,
    columns: Vec<OwnColumn>,
}

/// A column of it.
#[derive(Debug)]
pub(crate) struct OwnColumn {
    pub name: String,
    /// What the file gave; none once it is made ready.
    given: Mutex<Option<StoredColumn>>,
    made: OnceLock<Result<Arc<ColData>, Miss>>,
}

impl OwnRows {
    pub(crate) fn of(snapshot: Snapshot) -> OwnRows {
        let column = |c: StoredColumn| OwnColumn {
            name: c.name.clone(),
            given: Mutex::new(Some(c)),
            made: OnceLock::new(),
        };
        let tables = snapshot.tables.into_iter().map(|t| OwnTable {
            rows: t.row_count(),
            name: t.name,
            origin: t.origin,
            columns: t.columns.into_iter().map(column).collect(),
        });
        OwnRows {
            refreshed_at: snapshot.refreshed_at,
            notes: snapshot.notes,
            tables: tables.collect(),
        }
    }

    /// The table of that name (exact, then case-insensitive).
    pub(crate) fn table(&self, name: &str) -> Option<&OwnTable> {
        let mut all = self.tables.iter();
        let exact = all.find(|t| t.name == name);
        exact.or_else(|| self.tables.iter().find(|t| t.name.same_name(name)))
    }
}

impl OwnRows {
    /// The ranges of its refresh policy the rows of the table `stored` were read by.
    pub(crate) fn ranges_of(&self, stored: &str) -> Option<State> {
        let t = self.table(stored).filter(|t| t.origin == RANGES)?;
        State::of(&self.notes, &t.name, t.rows)
    }
}

impl OwnTable {
    pub(crate) fn rows(&self) -> usize {
        self.rows
    }

    pub(crate) fn columns(&self) -> &[OwnColumn] {
        &self.columns
    }
}

impl OwnColumn {
    /// Its rows, shared by all who read them.
    pub(crate) fn data(&self) -> Result<Arc<ColData>, Miss> {
        let make = || {
            let mut given = self.given.lock().unwrap_or_else(PoisonError::into_inner);
            let given = given
                .take()
                .ok_or_else(|| Miss::Error("its rows are not there".into()))?;
            let rows = given.rows().map_err(|e| Miss::Error(e.to_string()))?;
            drop(given);
            // (nobody else has them)
            ColData::of_loaded(Arc::unwrap_or_clone(rows)).map(Arc::new)
        };
        // (whole, though who asks may leave meanwhile: what the file gave is taken out, and nobody could make it again)
        self.made.once(|| pool::unstopped(make)).clone()
    }

    /// Whether what the file gave is still held.
    #[cfg(test)]
    pub(crate) fn is_given(&self) -> bool {
        self.given
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }
}

#[cfg(test)]
mod tests {
    use bicraft_data::store::StoredTable;
    use bicraft_model::DataType;
    use bicraft_vertipaq::{CellValue, CodedColumn};

    use super::*;

    /// A question stopped while it makes a column ready leaves its rows to those who ask next.
    #[test]
    fn a_question_that_leaves_loses_no_rows() {
        // (values told apart one by one, a loop that looks whether it is to stop)
        let rows = (0..100_000).map(|i| CellValue::Text(format!("{}", i % 7)));
        let rows = CodedColumn::from_values(rows.collect()).unwrap();
        let own = OwnRows::of(Snapshot {
            tables: vec![StoredTable {
                name: "Sales".into(),
                fingerprint: 1,
                origin: "m".into(),
                columns: vec![StoredColumn::new("Id".into(), DataType::String, rows)],
            }],
            ..Snapshot::default()
        });
        let [id] = own.table("Sales").unwrap().columns() else {
            panic!("one column");
        };
        let left = pool::stoppable(pool::Stop::when(|| true), || {
            let made = id.data().map(|d| d.codes.len());
            pool::look();
            made
        });
        assert!(left.is_err(), "nobody was stopped");
        assert_eq!(id.data().unwrap().codes.len(), 100_000);
    }

    /// G916: what the file gave of a column goes once it is made ready, and every reader has the same rows.
    #[test]
    fn a_column_is_held_once() {
        let column = |name: &str| {
            let rows = (0..100).map(|i| match i % 3 {
                0 => CellValue::Null,
                _ => CellValue::Int(i / 2),
            });
            let rows = CodedColumn::from_values(rows.collect()).unwrap();
            StoredColumn::new(name.into(), DataType::Int64, rows)
        };
        let own = OwnRows::of(Snapshot {
            tables: vec![StoredTable {
                name: "Sales".into(),
                fingerprint: 1,
                origin: "m".into(),
                columns: vec![column("Id"), column("Other")],
            }],
            ..Snapshot::default()
        });
        let t = own.table("SALES").unwrap();
        assert_eq!(t.rows(), 100);
        let [id, other] = t.columns() else {
            panic!("{t:?}");
        };
        let (first, again) = (id.data().unwrap(), id.data().unwrap());
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!((id.is_given(), other.is_given()), (false, true));
        assert_eq!(first.values.len(), 1 + 66 - 16);
    }
}
