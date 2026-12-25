//! Reads workbooks as `Excel.Workbook` does and compares them item by item, cell by cell:
//! `workbook_compare FIRST OTHER…` prints what each of the others has that differs from the first.
//! (numbers by their first 15 digits). `workbook_compare FILE` prints the file's items and cells.
//!
//! Role: compare excel

use bicraft_data::m::load_m_with;
use bicraft_data::{CellValue, SourceOptions, TableData};

type Item = (String, Vec<Vec<String>>);

fn cells(t: &TableData) -> Vec<Vec<String>> {
    let cell = |v: Option<&CellValue>| match v {
        None | Some(CellValue::Null) => "-".to_string(),
        Some(v) => format!("{v:?}"),
    };
    let row = |r: usize| t.columns().iter().map(|c| cell(c.values.get(r))).collect();
    (0..t.row_count()).map(row).collect()
}

fn read(path: &str) -> Result<Vec<Item>, String> {
    let dir = std::path::Path::new(path)
        .parent()
        .unwrap_or(std::path::Path::new("."));
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    };
    let load = |rest: &str| {
        let m = format!("let S = Excel.Workbook(File.Contents(\"{path}\"), null, true) in {rest}");
        load_m_with(&m, &opts).map_err(|e| e.to_string())
    };
    let list = load("Table.SelectColumns(S, {\"Item\", \"Kind\", \"Hidden\"})")?;
    let mut out = Vec::new();
    for (i, key) in cells(&list).iter().enumerate() {
        // (an error as a text: it would load as a blank)
        let data = load(&format!(
            "Table.FromRows(List.Transform({{0..Table.RowCount(S{{{i}}}[Data]) - 1}}, (r) => \
             List.Transform(Table.ColumnNames(S{{{i}}}[Data]), (c) => let v = try \
             Record.Field(S{{{i}}}[Data]{{r}}, c) in if v[HasError] then \"error \" & v[Error][Message] else v[Value])))"
        ));
        let data = match data {
            Ok(d) => cells(&d),
            Err(e) => vec![vec![e]],
        };
        out.push((key.join(" "), data));
    }
    Ok(out)
}

/// Two numbers with the same first 15 digits, all that some programs write.
fn alike(x: &str, y: &str) -> bool {
    let number = |t: &str| {
        let t = t.trim_start_matches(|c: char| c.is_alphabetic() || c == '(' || c == '"');
        t.trim_end_matches(['"', ')']).parse::<f64>().ok()
    };
    match (number(x), number(y)) {
        (Some(a), Some(b)) => format!("{a:.13e}") == format!("{b:.13e}") || (a - b).abs() <= a.abs() * 1e-14,
        _ => false,
    }
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    let mut books = paths.iter().map(|p| (p, read(p)));
    let Some((path, first)) = books.next() else {
        eprintln!("workbook_compare FIRST [OTHER…]");
        return;
    };
    let first = match first {
        Ok(f) => f,
        Err(e) => return println!("{path}: {e}"),
    };
    if paths.len() == 1 {
        for (key, rows) in &first {
            println!("== {key}");
            for r in rows {
                println!("{}", r.join(" | "));
            }
        }
    }
    for (path, other) in books {
        let other = match other {
            Ok(o) => o,
            Err(e) => {
                println!("{path}: {e}");
                continue;
            }
        };
        let (mut same, mut differ) = (0usize, 0usize);
        for (key, rows) in &first {
            let Some((_, there)) = other.iter().find(|(k, _)| k == key) else {
                println!("{path}: no {key}");
                continue;
            };
            if rows.len() != there.len() {
                println!("{path}: {key}: {} rows, not {}", there.len(), rows.len());
            }
            for (r, (a, b)) in rows.iter().zip(there).enumerate() {
                for c in 0..a.len().max(b.len()) {
                    let (x, y) = (a.get(c), b.get(c));
                    if x == y || x.zip(y).is_some_and(|(x, y)| alike(x, y)) {
                        same += 1;
                        continue;
                    }
                    differ += 1;
                    if differ <= 40 {
                        println!("{path}: {key} row {r} column {c}: {y:?}, not {x:?}");
                    }
                }
            }
        }
        for (key, _) in &other {
            if !first.iter().any(|(k, _)| k == key) {
                println!("{path}: more: {key}");
            }
        }
        println!("{path}: {same} cells the same, {differ} differ");
    }
}
