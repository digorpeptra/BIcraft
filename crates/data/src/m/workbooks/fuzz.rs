//! The fuzzers' entry to the workbook readers: a file is opened as `Excel.Workbook` opens it and
//! its sheets are walked, tables listed (docs/dev/checks.md, "Fuzzing", `xls_read`, `xlsb_read`, `ods_read`).
//!
//! Role: test excel

use super::{Cells, Globals, Other};

/// The cells of a sheet walked, and the bytes repeated cells may take.
const CELLS: usize = 100_000;
const BUDGET: u64 = 1 << 20;

fn walk(g: &Globals, book: &Other) {
    for i in 0..g.sheets.len().min(64) {
        let _ = book.tables(i);
        let mut cells: Option<Cells<'_>> = book.cells(i);
        let mut n = 0;
        while n < CELLS && cells.as_mut().and_then(Cells::next).is_some() {
            n += 1;
        }
    }
}

/// A `.xls` file, or bare records.
pub fn xls(data: &[u8]) {
    if super::is_binary(data)
        && let Ok((g, book)) = super::open_bytes(data)
    {
        walk(&g, &book);
    }
}

/// The parts of a `.xlsb` or `.ods` file, named (the package's checksums do not stop a damaged
/// one from being read).
pub fn parts(parts: &[(&str, &[u8])]) {
    let mut pkg = bicraft_opc::Package::default();
    for (name, data) in parts {
        pkg.put(name, data.to_vec(), false);
    }
    if let Ok(Ok((g, book))) = super::open_package(pkg, BUDGET) {
        walk(&g, &book);
    }
}
