//! `RData.FromBinary` (G108) over the files of `crates/rdata/tests/data` (written by the Python
//! package `rdata`, see its SOURCE.txt) and a stream written here byte by byte, read through
//! `File.Contents`. The record's shape follows Learn's one line ("a record of data frames");
//! nothing was compared with Desktop.

use crate::{CellValue, SourceOptions};

/// The files copied into a folder the evaluator may read; the M text of a file's path.
fn setup(files: &[(&str, Vec<u8>)]) -> (crate::tempdir::TempDir, SourceOptions) {
    let dir = crate::tempdir::TempDir::new("mq-rdata");
    for (name, bytes) in files {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    (dir, opts)
}

fn fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../rdata/tests/data")
        .join(name);
    std::fs::read(path).unwrap()
}

fn contents(dir: &crate::tempdir::TempDir, name: &str) -> String {
    let p = dir.join(name).to_str().unwrap().replace('"', "\"\"");
    format!("RData.FromBinary(File.Contents(\"{p}\"))")
}

/// `actual = expected` is true.
fn eq(opts: &SourceOptions, actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = super::load_m_with(&e, opts)
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

#[test]
fn rdata_from_binary_gives_a_record_of_typed_tables() {
    let (dir, opts) = setup(&[
        ("frames.rda", fixture("frames.rda")),
        ("frames-v2.rda", fixture("frames-v2.rda")),
        ("people.rds", fixture("people.rds")),
    ]);
    for name in ["frames.rda", "frames-v2.rda"] {
        let r = contents(&dir, name);
        // the data frames, in the file's order; the double vector `notes` is left out
        eq(
            &opts,
            &format!("Record.FieldNames({r})"),
            "{\"people\", \"scores\"}",
        );
        let people = format!("{r}[people]");
        eq(
            &opts,
            &format!("Table.Schema({people})[TypeName]"),
            "{\"Int32.Type\", \"Double.Type\", \"Logical.Type\", \"Text.Type\", \"Text.Type\"}",
        );
        eq(
            &opts,
            &format!("Table.RemoveColumns({people}, \"score\")"),
            "#table(type table [id = Int32.Type, member = logical, city = text, size = text], \
             {{1, true, \"Lyon\", \"small\"}, {2, false, \"Zürich\", \"large\"}, \
             {null, null, null, \"large\"}, {4, true, \"Kraków\", \"small\"}})",
        );
        eq(&opts, &format!("Number.IsNaN({people}{{1}}[score])"), "true");
        eq(&opts, &format!("{people}{{3}}[score]"), "1e10");
        eq(
            &opts,
            &format!("{r}[scores]"),
            "#table({\"n\", \"label\"}, {{10, \"a\"}, {20, \"b\"}})",
        );
    }
    // a single-object file: its data frame is the field `Data`
    let r = contents(&dir, "people.rds");
    eq(&opts, &format!("Record.FieldNames({r})"), "{\"Data\"}");
    eq(&opts, &format!("Table.RowCount({r}[Data])"), "4");
}

#[test]
fn rdata_from_binary_refuses_other_compressions_and_bad_bytes() {
    let (dir, opts) = setup(&[("frames-xz.rda", fixture("frames-xz.rda"))]);
    let e = super::load_m_with(&contents(&dir, "frames-xz.rda"), &opts).unwrap_err();
    assert!(e.to_string().contains("xz"), "{e}");
    eq(
        &opts,
        "(try RData.FromBinary(Text.ToBinary(\"not R data\")))[Error][Reason]",
        "\"DataFormat.Error\"",
    );
    eq(
        &opts,
        "(try RData.FromBinary(\"text\"))[Error][Reason]",
        "\"Expression.Error\"",
    );
}

/// A single-object stream written byte by byte: a data frame with a `Date` column, a `POSIXct`
/// column, raw bytes and two columns named `a`.
fn dates_rds() -> Vec<u8> {
    let mut out = b"X\n".to_vec();
    let int = |out: &mut Vec<u8>, v: i32| out.extend_from_slice(&v.to_be_bytes());
    let text = |out: &mut Vec<u8>, s: &str| {
        int(out, 9 | (64 << 12));
        int(out, s.len() as i32);
        out.extend_from_slice(s.as_bytes());
    };
    let sym = |out: &mut Vec<u8>, s: &str| {
        int(out, 1);
        text(out, s);
    };
    let strs = |out: &mut Vec<u8>, v: &[&str]| {
        int(out, 16);
        int(out, v.len() as i32);
        for s in v {
            text(out, s);
        }
    };
    let class = |out: &mut Vec<u8>, v: &[&str]| {
        int(out, 2 | (1 << 10));
        sym(out, "class");
        strs(out, v);
        int(out, 254);
    };
    let reals = |out: &mut Vec<u8>, v: &[f64]| {
        int(out, 14 | (1 << 9));
        int(out, v.len() as i32);
        for x in v {
            out.extend_from_slice(&x.to_bits().to_be_bytes());
        }
    };
    for v in [2, 0x0004_0200, 0x0002_0300] {
        int(&mut out, v);
    }
    // the list of four columns, with attributes
    int(&mut out, 19 | (1 << 8) | (1 << 9));
    int(&mut out, 4);
    reals(&mut out, &[19_723.0, -0.5]);
    class(&mut out, &["Date"]);
    reals(&mut out, &[1_704_067_200.25, f64::INFINITY]);
    class(&mut out, &["POSIXct", "POSIXt"]);
    int(&mut out, 24);
    int(&mut out, 2);
    out.extend_from_slice(&[1, 2]);
    int(&mut out, 13);
    int(&mut out, 2);
    int(&mut out, 5);
    int(&mut out, i32::MIN);
    // names, class, row.names
    int(&mut out, 2 | (1 << 10));
    sym(&mut out, "names");
    strs(&mut out, &["day", "at", "a", "a"]);
    int(&mut out, 2 | (1 << 10));
    sym(&mut out, "class");
    strs(&mut out, &["data.frame"]);
    int(&mut out, 2 | (1 << 10));
    sym(&mut out, "row.names");
    int(&mut out, 13);
    int(&mut out, 2);
    int(&mut out, i32::MIN);
    int(&mut out, -2);
    int(&mut out, 254);
    out
}

#[test]
fn rdata_from_binary_types_dates_times_and_unread_columns() {
    let (dir, opts) = setup(&[("dates.rds", dates_rds())]);
    let t = format!("{}[Data]", contents(&dir, "dates.rds"));
    eq(
        &opts,
        &format!("Table.ColumnNames({t})"),
        "{\"day\", \"at\", \"a\", \"a_1\"}",
    );
    eq(
        &opts,
        &format!("Table.Schema({t})[TypeName]"),
        "{\"Date.Type\", \"Datetimezone.Type\", \"Any.Type\", \"Int32.Type\"}",
    );
    eq(
        &opts,
        &format!("{t}[day]"),
        "{#date(2024, 1, 1), #date(1969, 12, 31)}",
    );
    eq(
        &opts,
        &format!("{t}{{0}}[at]"),
        "#datetimezone(2024, 1, 1, 0, 0, 0.25, 0, 0)",
    );
    eq(&opts, &format!("{t}[a_1]"), "{5, null}");
    // an infinite time and a raw column are errors in their cells; the other cells read
    eq(&opts, &format!("(try {t}{{1}}[at])[HasError]"), "true");
    eq(
        &opts,
        &format!("Text.Contains((try {t}{{0}}[a])[Error][Message], \"raw bytes\")"),
        "true",
    );
}
