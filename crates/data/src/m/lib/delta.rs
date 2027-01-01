//! `DeltaLake.Table`: the rows of a Delta Lake table's last version, from the listing of its
//! folder (`docs/formats/data-sources.md`, *Delta Lake tables*). The log is replayed by
//! [`super::delta_log`], the data files read by [`super::delta_rows`], and those that a filter leaves out found by
//! [`super::delta_prune`].
//!
//! Role: convert parquet table

use std::cell::RefCell;
use std::rc::Rc;

use super::delta_log::{DeltaColumn, Snapshot, Tree, snapshot};
use super::delta_rows::{Found, Held, Reading};
use super::table::make_rows;
use super::{Builtin, arg, b, conv_err, tbl};
use crate::m::cols::{Rows, stack};
use crate::m::eval::Interp;
use crate::m::remote::force_value;
use crate::m::value::{Res, Value, fatal, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[b("DeltaLake.Table", 1, 2, delta_table)];

/// The fewest rows given on at a time, of files of few rows.
const FEW: usize = if cfg!(test) { 8 } else { 1 << 17 };

/// A Delta table whose log was read.
pub(crate) struct Opened {
    tree: RefCell<Tree>,
    pub(super) table: Snapshot,
}

impl Opened {
    /// The table of `DeltaLake.Table`'s arguments.
    pub(crate) fn of(interp: &mut Interp, a: &[Value]) -> Res<Self> {
        let root = force_value(interp, arg(a, 0).clone())?;
        match arg(a, 1) {
            Value::Null => {}
            Value::Record(r) => {
                if let Some(name) = r.names.first() {
                    return unsupported(format!("`DeltaLake.Table` option `{name}`"));
                }
            }
            other => return conv_err(other, "Record"),
        }
        let mut tree = Tree::new(tbl(&root)?)?;
        let table = snapshot(interp, &mut tree)?;
        let tree = RefCell::new(tree);
        Ok(Self { tree, table })
    }

    /// The table's columns, by their names and what a file holds of each; `None` when a file has rows deleted.
    pub(crate) fn held(&self) -> Option<Vec<(String, Held)>> {
        if self.table.files.iter().any(|f| f.deleted.is_some()) {
            return None;
        }
        let of = |c: &DeltaColumn| (c.name.to_string(), Held::of(&c.ty));
        Some(self.table.columns.iter().map(of).collect())
    }

    /// The table's data files, each with its path on the disk, its bytes and where the columns at `places` are in it; `None` when one
    /// is not a file of the disk, or not as the table says: the evaluator reads them, or says what is wrong.
    pub(crate) fn found(
        &self,
        interp: &mut Interp,
        places: &[usize],
    ) -> Option<Vec<(std::path::PathBuf, u64, Vec<Found>)>> {
        let reading = Reading::new(interp, &self.table).in_pieces(Some(places));
        let mut out = Vec::with_capacity(self.table.files.len());
        for file in &self.table.files {
            interp.check_stop().ok()?;
            let content = self.tree.borrow_mut().file(interp, &file.path).ok()?;
            let Value::Binary(b) = &content else { return None };
            let path = b.file_path()?.to_path_buf();
            let bytes = std::fs::metadata(&path).ok()?.len();
            out.push((path, bytes, reading.found(&content, file)?));
        }
        Some(out)
    }

    pub(crate) fn names(&self) -> Vec<Rc<str>> {
        self.table.columns.iter().map(|c| Rc::clone(&c.name)).collect()
    }

    /// The bytes of its data files.
    pub(crate) fn bytes(&self) -> u64 {
        self.table.files.iter().fold(0, |n, f| n.saturating_add(f.size))
    }

    /// Gives the rows of the files at `files` (`None`: all) to `out` a piece at a time, one piece at least, until it says
    /// not to go on: of its columns those at `keep` (`None`: all).
    pub(crate) fn pieces(
        &self,
        interp: &mut Interp,
        keep: Option<&[usize]>,
        files: Option<&[usize]>,
        out: &mut dyn FnMut(&mut Interp, Value) -> Res<bool>,
    ) -> Res<()> {
        let mut reading = Reading::new(interp, &self.table).in_pieces(keep);
        let columns = reading.columns();
        let mut parts: Vec<Rows> = Vec::new();
        let (mut held, mut given) = (0usize, false);
        let every: Vec<usize> = (0..self.table.files.len()).collect();
        let files = files.unwrap_or(&every);
        for file in files.iter().filter_map(|at| self.table.files.get(*at)) {
            let mut open = reading.open(interp, &mut self.tree.borrow_mut(), file)?;
            while let Some(rows) = reading.next(interp, &mut open)? {
                held = held.saturating_add(rows.len());
                parts.push(rows);
                if held >= FEW {
                    held = 0;
                    given = true;
                    let rows = together(std::mem::take(&mut parts), columns.len())?;
                    let piece = make_rows(interp, columns.clone(), rows)?;
                    if !out(interp, piece)? {
                        return Ok(());
                    }
                }
            }
        }
        if held > 0 || !given {
            let rows = together(parts, columns.len())?;
            let piece = make_rows(interp, columns, rows)?;
            out(interp, piece)?;
        }
        Ok(())
    }
}

/// The rows of `parts` one after the other.
fn together(mut parts: Vec<Rows>, width: usize) -> Res<Rows> {
    if parts.len() < 2 {
        return Ok(parts.pop().unwrap_or_else(|| Rows::from(Vec::new())));
    }
    match stack(parts, width) {
        Some(rows) => Ok(rows),
        None => fatal(crate::Error::LimitExceeded("a Delta table's rows".into())),
    }
}

/// `DeltaLake.Table(directory, options)`: the rows of the last version of the Delta table whose
/// folder `directory` lists as a tree, as `Folder.Contents` does.
fn delta_table(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    // the first rows only under `Table.FirstN` (`eval::prefix`): the first files
    let most = interp.row_hint.take().unwrap_or(usize::MAX);
    let opened = Opened::of(interp, a)?;
    let table = &opened.table;
    let mut reading = Reading::new(interp, table);
    let mut parts: Vec<Rows> = Vec::new();
    let mut held = 0usize;
    'files: for file in &table.files {
        if held >= most {
            break;
        }
        let mut open = reading.open(interp, &mut opened.tree.borrow_mut(), file)?;
        if most == usize::MAX {
            // (the rows deleted are read too)
            reading.count(interp, held.saturating_add(open.rows()))?;
        }
        while let Some(rows) = reading.next(interp, &mut open)? {
            held = held.saturating_add(rows.len());
            reading.count(interp, held)?;
            parts.push(rows);
            if held >= most {
                break 'files;
            }
        }
    }
    let rows = together(parts, table.columns.len())?;
    let rows = if held > most { rows.range(0..most) } else { rows };
    make_rows(interp, reading.columns(), rows)
}
