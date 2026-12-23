//! The CSV fast path (`fastcsv.rs`) against the evaluator: generated CSV files of every shape
//! the fast path takes (quotes, embedded line breaks, empty fields, short and long records,
//! cultures, dates, decimals, currency, BOM, CRLF, lone CR, code pages, multi-byte
//! delimiters), loaded both ways, must give the same table or the same error. Blocks are tiny in
//! tests (`BLOCK`, `MIN_BLOCK`), so these small files cross many block boundaries.

use super::*;
use crate::tempdir::TempDir;

/// Tiny deterministic PRNG (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len())]
    }
}

const CELLS: &[&str] = &[
    "1",
    "-12",
    "007",
    "123456789012345678",
    "9999999999999999999",
    "1.5",
    "-0.25",
    "1,5",
    "1 234,5",
    "1,234.5",
    "$2.675",
    "-$1.5",
    "2,675 €",
    "1e3",
    "12.34567",
    "0.1",
    "",
    "",
    "",
    " 7 ",
    "+3",
    "abc",
    "2026-01-05",
    "2026-02-30",
    "05/01/2026",
    "1/5/2026 12:00",
    "2026-01-05T10:30:00",
    "Jan 5, 2026",
    "true",
    "FALSE",
    "x",
    "é",
    "€",
    "10%",
    "(2.5)",
    "NaN",
    "12:30",
    "1.02:03:04",
    "5.",
    ".5",
    "-",
];

const TYPES: &[&str] = &[
    "Int64.Type",
    "type number",
    "Currency.Type",
    "type date",
    "type datetime",
    "type text",
    "type logical",
    "Percentage.Type",
    "Int32.Type",
    "type time",
    "type duration",
    "Decimal.Type",
    "Double.Type",
    "type any",
];

fn field(rng: &mut Rng, delim: &str) -> String {
    let base = match rng.below(10) {
        0 => format!("a{delim}b"),
        1 => "line\nbreak".into(),
        2 => "cr\r\nlf".into(),
        3 => "say \"hi\"".into(),
        _ => rng.pick(CELLS).to_string(),
    };
    match rng.below(6) {
        0 => format!("\"{}\"", base.replace('"', "\"\"")),
        // Text after a closing quote, and a quote inside an unquoted field.
        1 => format!("\"{}\"x", base.replace('"', "\"\"")),
        2 if !base.contains(['\n', '\r']) && !base.contains(delim) => format!("{base}\"q"),
        _ if base.contains(['\n', '\r', '"']) || base.contains(delim) => {
            format!("\"{}\"", base.replace('"', "\"\""))
        }
        _ => base,
    }
}

fn csv_text(rng: &mut Rng, cols: usize, rows: usize, delim: &str) -> (String, Vec<String>) {
    let mut s = String::new();
    let eol = ["\n", "\r\n", "\r"];
    let line_end = eol[rng.below(2)];
    let names: Vec<String> = (0..cols)
        .map(|i| match rng.below(8) {
            0 => String::new(),
            1 => "Dup".into(),
            _ => format!("C{i}"),
        })
        .collect();
    s.push_str(&names.join(delim));
    s.push_str(line_end);
    for _ in 0..rows {
        let n = match rng.below(20) {
            0 => 0,
            1 => cols + 1,
            2 => cols.saturating_sub(1),
            _ => cols,
        };
        let fields: Vec<String> = (0..n).map(|_| field(rng, delim)).collect();
        s.push_str(&fields.join(delim));
        s.push_str(if rng.below(30) == 0 {
            eol[rng.below(3)]
        } else {
            line_end
        });
    }
    if rng.below(3) == 0 {
        // No line break after the last record.
        while s.ends_with(['\n', '\r']) {
            s.pop();
        }
    }
    (s, names)
}

struct Case {
    expr: String,
    opts: SourceOptions,
}

fn query(path: &str, opts: &str, promote: bool, types: &[(String, &str)], culture: Option<&str>) -> String {
    let p = path.replace('"', "\"\"");
    let mut steps = format!("let\n    Source = Csv.Document(File.Contents(\"{p}\"){opts}),\n");
    let mut last = "Source".to_string();
    if promote {
        steps.push_str(
            "    #\"Promoted Headers\" = Table.PromoteHeaders(Source, [PromoteAllScalars = true]),\n",
        );
        last = "#\"Promoted Headers\"".into();
    }
    if !types.is_empty() {
        let t: Vec<String> = types.iter().map(|(c, ty)| format!("{{\"{c}\", {ty}}}")).collect();
        let c = culture.map(|c| format!(", \"{c}\"")).unwrap_or_default();
        steps.push_str(&format!(
            "    #\"Changed Type\" = Table.TransformColumnTypes({last}, {{{}}}{c}),\n",
            t.join(", ")
        ));
        last = "#\"Changed Type\"".into();
    }
    let steps = steps.trim_end_matches(",\n").to_string();
    format!("{steps}\nin\n    {last}")
}

/// Whether two cells are the same value, doubles bit for bit.
fn same(x: &CellValue, y: &CellValue) -> bool {
    match (x, y) {
        (CellValue::Real(p), CellValue::Real(q)) => p.to_bits() == q.to_bits() || p.is_nan() && q.is_nan(),
        _ => x == y,
    }
}

/// Loads both ways; the fast path must take the query (unless `may_fall_back`). Returns
/// whether it did.
fn compare(case: &Case, may_fall_back: bool) -> bool {
    let main = parser::parse(&case.expr, &case.opts.limits).unwrap();
    let mut interp = eval::Interp::new(&case.opts, Vec::new());
    let fast = fastcsv::try_load(&main, &mut interp, &case.opts);
    drop(interp);
    let slow = evaluate_with(&case.expr, &case.opts, false);
    let Some(fast) = fast else {
        assert!(may_fall_back, "fast path not taken:\n{}", case.expr);
        return false;
    };
    match (&fast, &slow) {
        (Ok(f), Ok(s)) => {
            let names = |t: &TableData| {
                t.columns()
                    .iter()
                    .map(|c| (c.name.clone(), c.data_type))
                    .collect::<Vec<_>>()
            };
            assert_eq!(names(f), names(s), "{}", case.expr);
            assert_eq!(f.row_count(), s.row_count(), "{}", case.expr);
            for (a, b) in f.columns().iter().zip(s.columns()) {
                for (r, (x, y)) in a.values.iter().zip(&b.values).enumerate() {
                    assert!(
                        same(x, y),
                        "column {} row {}: {x:?} != {y:?}\n{}",
                        a.name,
                        r + 1,
                        case.expr
                    );
                }
            }
            for i in 0..f.columns().len() {
                assert_eq!(f.date_kind(i), s.date_kind(i), "{}", case.expr);
            }
        }
        (Err(f), Err(s)) => assert_eq!(f, s, "{}", case.expr),
        _ => panic!("fast {fast:?}\nslow {slow:?}\n{}", case.expr),
    }
    for packed in [false, true] {
        compare_chunked(case, &main, &fast, packed);
    }
    true
}

/// The same load handed to a sink block by block, its columns packed or one cell per row: the
/// chunks, end to end, are the fast path's table (or the load fails the same way). The sink may
/// see rows before the fast path gives up; then nothing else is compared.
fn compare_chunked(case: &Case, main: &ast::Expr, fast: &Result<TableData, Error>, packed: bool) {
    let mut chunks: Vec<TableData> = Vec::new();
    let mut sink = |t: crate::Chunk, _: &[usize]| -> Result<(), Error> {
        let cells = |c: &crate::ChunkColumn| matches!(c.values, crate::Values::Cells(_));
        assert!(packed || t.columns().iter().all(cells));
        chunks.push(t.into_table().unwrap());
        Ok(())
    };
    let mut interp = eval::Interp::new(&case.opts, Vec::new());
    let streamed = fastcsv::try_load_into(main, &mut interp, &case.opts, Some(&mut sink), packed);
    drop(interp);
    let (columns, rows) = match (fast, streamed) {
        (_, None) => {
            assert!(
                !chunks.is_empty(),
                "the sink made the fast path give up\n{}",
                case.expr
            );
            return;
        }
        (Err(f), Some(Err(s))) => {
            assert_eq!(f, &s, "{}", case.expr);
            return;
        }
        (Ok(_), Some(Ok(t))) => t,
        (f, Some(s)) => panic!("whole {f:?}\nchunked {s:?}\n{}", case.expr),
    };
    let Ok(f) = fast else { return };
    assert_eq!(rows, f.row_count(), "{}", case.expr);
    assert_eq!(columns.row_count(), 0, "{}", case.expr);
    for i in 0..f.columns().len() {
        assert_eq!(columns.date_kind(i), f.date_kind(i), "{}", case.expr);
    }
    for (ci, col) in f.columns().iter().enumerate() {
        assert_eq!(
            columns.columns().get(ci).map(|c| (&c.name, c.data_type)),
            Some((&col.name, col.data_type))
        );
        let joined: Vec<&CellValue> = chunks
            .iter()
            .flat_map(|t| t.columns().get(ci).map(|c| c.values.iter()).into_iter().flatten())
            .collect();
        assert_eq!(joined.len(), col.values.len(), "{}", case.expr);
        for (x, y) in joined.iter().zip(&col.values) {
            assert!(same(x, y), "column {}: {x:?} != {y:?}\n{}", col.name, case.expr);
        }
    }
}

fn options(dir: &TempDir, culture: &str) -> SourceOptions {
    SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        culture: Some(culture.into()),
        ..SourceOptions::default()
    }
}

#[test]
fn generated_files_match_the_evaluator() {
    let dir = TempDir::new("fastcsv-diff");
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let delims = [",", ";", "\t", "||", "§"];
    let mut taken = 0;
    for case in 0..160 {
        let delim = delims[rng.below(delims.len())];
        let cols = 1 + rng.below(5);
        let rows = rng.below(if case % 10 == 0 { 400 } else { 40 });
        let (mut text, header) = csv_text(&mut rng, cols, rows, delim);
        let bom = rng.below(4) == 0;
        if bom {
            text.insert(0, '\u{feff}');
        }
        let path = dir.join(format!("f{case}.csv"));
        std::fs::write(&path, &text).unwrap();
        let quote = [
            "",
            ", QuoteStyle = QuoteStyle.Csv",
            ", QuoteStyle = QuoteStyle.None",
        ][rng.below(3)];
        let columns = match rng.below(4) {
            0 => format!(", Columns = {}", cols + rng.below(3) - 1),
            _ => String::new(),
        };
        let encoding = [", Encoding = 65001", ", Encoding = 1252", ""][rng.below(3)];
        let opts = format!(
            ", [Delimiter = \"{}\"{columns}{encoding}{quote}]",
            delim.replace('\t', "#(tab)")
        );
        let promote = rng.below(4) != 0;
        let names: Vec<String> = if promote {
            header.iter().filter(|n| n.starts_with('C')).cloned().collect()
        } else {
            (1..=cols).map(|i| format!("Column{i}")).collect()
        };
        let mut types: Vec<(String, &str)> = Vec::new();
        for n in &names {
            if rng.below(5) != 0 {
                types.push((n.clone(), rng.pick(TYPES)));
            }
        }
        let culture = [None, Some("en-US"), Some("fr-FR"), Some("de-DE"), Some("")][rng.below(5)];
        let model_culture = ["en-US", "fr-FR"][rng.below(2)];
        let mut o = options(&dir, model_culture);
        o.strict_errors = rng.below(5) == 0;
        let case = Case {
            expr: query(&path.display().to_string(), &opts, promote, &types, culture),
            opts: o,
        };
        // A header name may be missing (empty or duplicate names) and a long record with
        // ExtraValues defaults: the evaluator decides those.
        if compare(&case, true) {
            taken += 1;
        }
    }
    eprintln!("fast path taken in {taken} of 160 cases");
    assert!(taken >= 140, "fast path taken in {taken} of 160 cases");
}

#[test]
fn the_bench_shape_takes_the_fast_path() {
    let dir = TempDir::new("fastcsv-bench-shape");
    let mut s = String::from("Date,ProduitKey,MagasinKey,ClientKey,Quantite,Montant\n");
    for k in 0..3000u64 {
        s.push_str(&format!(
            "2024-{:02}-{:02},{},{},{},{},{}.{:02}\n",
            1 + k % 12,
            1 + k % 28,
            k % 1000,
            k % 200,
            k * 7919 % 100_000,
            1 + k % 10,
            k * 31 % 5000,
            k % 100
        ));
    }
    let path = dir.join("Ventes.csv");
    std::fs::write(&path, &s).unwrap();
    let types: Vec<(String, &str)> = vec![
        ("Date".into(), "type date"),
        ("ProduitKey".into(), "Int64.Type"),
        ("MagasinKey".into(), "Int64.Type"),
        ("ClientKey".into(), "Int64.Type"),
        ("Quantite".into(), "Int64.Type"),
        ("Montant".into(), "Currency.Type"),
    ];
    for (opts, culture) in [
        (
            ", [Delimiter = \",\", Encoding = 65001, QuoteStyle = QuoteStyle.None]",
            Some("en-US"),
        ),
        (
            ", [Delimiter = \",\", Columns = 6, Encoding = 1252, QuoteStyle = QuoteStyle.None]",
            None,
        ),
        ("", None),
    ] {
        let case = Case {
            expr: query(&path.display().to_string(), opts, true, &types, culture),
            opts: options(&dir, "en-US"),
        };
        compare(&case, false);
    }
    // Nested calls, no let.
    let p = path.display().to_string().replace('"', "\"\"");
    let case = Case {
        expr: format!(
            "Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"{p}\"))), {{{{\"Quantite\", Int64.Type}}}})"
        ),
        opts: options(&dir, "en-US"),
    };
    compare(&case, false);
}

/// A text close to what the direct forms read: digits of every length, a sign, a separator and a
/// few decimals (at most `most` digits on each side of it) or an ISO date, one byte of it
/// sometimes replaced or added.
fn near_number(rng: &mut Rng, most: usize) -> String {
    let digits = |rng: &mut Rng, n: usize| -> String {
        (0..n).map(|_| char::from(b'0' + rng.below(10) as u8)).collect()
    };
    let mut s = match rng.below(4) {
        0 => format!(
            "{}{}-{:02}-{:02}",
            [19, 20][rng.below(2)],
            digits(rng, 2),
            rng.below(14),
            rng.below(33)
        ),
        1 => {
            let n = rng.below(most + 4);
            digits(rng, n)
        }
        _ => {
            let (n, m) = (rng.below(most + 1), rng.below(most + 1));
            let sep = [".", ","][rng.below(2)];
            let (whole, part) = (digits(rng, n), digits(rng, m));
            if rng.below(5) == 0 {
                format!("0{sep}{}", "0".repeat(m))
            } else {
                format!("{whole}{sep}{part}")
            }
        }
    };
    if rng.below(3) == 0 {
        s.insert(0, '-');
    }
    if rng.below(5) == 0 {
        // the bytes next to the digits in ASCII among them
        let odd = ["/", ":", " ", "-", "+", ".", "e", "\0", "é", "\u{a0}", "p"];
        let at = rng.below(s.len() + 1);
        let end = if rng.below(2) == 0 {
            at
        } else {
            (at + 1).min(s.len())
        };
        s.replace_range(at..end, rng.pick(&odd));
    }
    s
}

#[test]
fn numbers_and_dates_read_in_place_are_the_evaluators() {
    let dir = TempDir::new("fastcsv-direct");
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    let path = dir.join("n.csv");
    for (culture, delim) in [
        ("en-US", ","),
        ("fr-FR", ";"),
        ("de-DE", "\t"),
        ("en-US", "-"),
        ("fr-FR", ","),
    ] {
        let types = [
            "Int64.Type",
            "type number",
            "Currency.Type",
            "type date",
            "type datetime",
        ];
        let mut s = String::from("C0;C1;C2;C3;C4\n").replace(';', delim);
        for _ in 0..700 {
            let most = |ty: &str| if ty == "Currency.Type" { 6 } else { 17 };
            let cell = |ty: &&str| {
                let text = near_number(&mut rng, most(ty));
                if text.contains(delim) {
                    format!("\"{text}\"")
                } else {
                    text
                }
            };
            let cells: Vec<String> = types.iter().map(cell).collect();
            s.push_str(&cells.join(delim));
            s.push('\n');
        }
        std::fs::write(&path, &s).unwrap();
        let types: Vec<(String, &str)> = (0..5).map(|i| (format!("C{i}"), types[i])).collect();
        let opts = format!(", [Delimiter = \"{}\"]", delim.replace('\t', "#(tab)"));
        let case = Case {
            expr: query("n.csv", &opts, true, &types, Some(culture)),
            opts: options(&dir, "en-US"),
        };
        compare(&case, false);
        // one value over the currency's range would fail both loads, and compare nothing
        let t = load_m_with(&case.expr, &case.opts).unwrap();
        for c in t.columns() {
            let read = c.values.iter().filter(|v| **v != CellValue::Null).count();
            assert!(read > 50, "{} has {read} values", c.name);
        }
    }
}

/// Files many blocks long whose records do not end where a block's quotes say: line breaks in
/// quotes, stray quotes, records longer than a block, lines ending with a CR alone, bytes that are
/// not UTF-8.
#[test]
fn blocks_that_end_inside_records() {
    let dir = TempDir::new("fastcsv-blocks");
    let mut rng = Rng(0x2127_599B_F432_5C37);
    let path = dir.join("b.csv");
    let quoted: &[&[u8]] = &[
        b"\"two\nlines\"",
        b"\"cr\r\nlf \"\"q\"\"\"",
        b"\"\n\n\n\"",
        b"\"v\xE9lo\n\"",
        b"\"a\"x",
    ];
    let plain: &[&[u8]] = &[
        b"v\xE9lo",
        b"\xC3\xA9t\xC3\xA9",
        b"5\" pipe",
        b"",
        b"\xE2\x82",
        b"x",
    ];
    for case in 0..48 {
        let end: &[u8] = [&b"\n"[..], b"\r\n", b"\r"][case % 3];
        let stray = case % 4 == 0;
        let mut bytes = b"C0;C1;C2".to_vec();
        bytes.extend(end);
        for row in 0..150 {
            bytes.extend(row.to_string().as_bytes());
            bytes.push(b';');
            match rng.below(12) {
                0 => bytes.extend(format!("\"{}\"", "long\n".repeat(20 + rng.below(200))).as_bytes()),
                1..4 => bytes.extend(quoted[rng.below(quoted.len())]),
                4 if !stray => bytes.push(b'y'),
                _ => bytes.extend(plain[rng.below(plain.len())]),
            }
            bytes.extend(format!(";{}.5", rng.below(1000)).as_bytes());
            bytes.extend(end);
        }
        std::fs::write(&path, &bytes).unwrap();
        for quote in ["QuoteStyle.Csv", "QuoteStyle.None"] {
            let encoding = [
                "",
                ", Encoding = 1252",
                ", Encoding = 28591",
                ", Encoding = 20127",
            ][rng.below(4)];
            let opts = format!(", [Delimiter = \";\"{encoding}, QuoteStyle = {quote}]");
            let types = [("C0".into(), "Int64.Type"), ("C2".into(), "type number")];
            let case = Case {
                expr: query("b.csv", &opts, true, &types, Some("en-US")),
                opts: options(&dir, "en-US"),
            };
            compare(&case, false);
        }
    }
}

/// The packed columns of a CSV file: numbers and dates as machine numbers, a text column as its
/// distinct values and codes while they repeat, else one text per row.
#[test]
fn columns_are_packed_and_unrepeated_texts_are_not() {
    let dir = TempDir::new("fastcsv-packed");
    let mut s = String::from("N;Few;Many;D;F;C\n");
    for i in 0..400 {
        s.push_str(&format!("{i};same;t{i};2026-01-{:02};{i}.5;", 1 + i % 28));
        s.push_str(if i % 7 == 0 { "\n" } else { "2.5\n" });
    }
    std::fs::write(dir.join("p.csv"), &s).unwrap();
    let types = [
        ("N".into(), "Int64.Type"),
        ("D".into(), "type date"),
        ("F".into(), "type number"),
        ("C".into(), "Currency.Type"),
    ];
    let case = Case {
        expr: query("p.csv", ", [Delimiter = \";\"]", true, &types, None),
        opts: options(&dir, "en-US"),
    };
    compare(&case, false);
    let (mut chunks, mut unrepeated) = (0, 0);
    let mut sink = |t: crate::Chunk| -> Result<(), Error> {
        let kind = |i: usize| match &t.columns()[i].values {
            crate::Values::Cells(_) => "cells",
            crate::Values::Coded(_) => "coded",
            crate::Values::Int { .. } => "int",
            crate::Values::Decimal { .. } => "decimal",
            crate::Values::Real { .. } => "real",
            crate::Values::DateTime { .. } => "datetime",
        };
        assert_eq!(
            [0, 1, 3, 4, 5].map(kind),
            ["int", "coded", "datetime", "real", "decimal"]
        );
        chunks += 1;
        unrepeated += usize::from(kind(2) == "cells");
        Ok(())
    };
    let loaded = load_m_chunks(&case.expr, &case.opts, &mut sink).unwrap();
    assert!(
        matches!(loaded, Chunked::Streamed { rows: 400, .. }),
        "{loaded:?}"
    );
    assert!(chunks > 1 && unrepeated > 0, "{unrepeated} of {chunks} chunks");
}

/// A record longer than a block is read beside a table already kept: the budget covers both.
#[test]
fn a_long_record_counts_beside_the_table_kept() {
    let dir = TempDir::new("fastcsv-long-record");
    let mut s = String::from("A,B\n");
    for i in 0..100_000 {
        s.push_str(&format!("{},{}\n", i % 10, "x".repeat(20)));
    }
    let load = |text: &str, budget: usize| {
        std::fs::write(dir.join("l.csv"), text).unwrap();
        let expr = query(
            "l.csv",
            ", [Delimiter = \",\", Columns = 1]",
            true,
            &[("A".into(), "Int64.Type")],
            None,
        );
        let mut o = options(&dir, "en-US");
        o.limits.max_load_bytes = budget;
        load_m_with(&expr, &o).map(|t| t.row_count())
    };
    let long = format!("{s}1,{}\n", "y".repeat(600_000));
    let budget = 3_600_000;
    assert_eq!(load(&s, budget), Ok(100_000));
    let refused = load(&long, budget).unwrap_err();
    assert!(
        matches!(&refused, Error::LimitExceeded(m) if m.contains("load budget")),
        "{refused}"
    );
    assert_eq!(load(&long, 20 * budget), Ok(100_001));
}

#[test]
fn encodings_and_line_endings() {
    let dir = TempDir::new("fastcsv-enc");
    let body = "Nom;Prix;Quand\r\nVélo;1,5;05/01/2026\r\n\"Cas\r\nque\";-2,25;2026-12-31\rCafé;3;\r\n";
    let mut files: Vec<(String, Vec<u8>, &str)> = vec![
        ("utf8.csv".into(), body.as_bytes().to_vec(), ", Encoding = 65001"),
        (
            "bom.csv".into(),
            [&[0xEF, 0xBB, 0xBF][..], body.as_bytes()].concat(),
            ", Encoding = 1252",
        ),
        // Invalid UTF-8 (a lone 0xE9): decoded with replacement characters.
        ("bad.csv".into(), b"A;B\r\nv\xE9lo;1\r\n".to_vec(), ""),
        // Windows-1252 é.
        (
            "cp.csv".into(),
            b"A;B\r\nv\xE9lo;1\r\n".to_vec(),
            ", Encoding = 1252",
        ),
        ("ascii.csv".into(), b"A;B\nx;1\n".to_vec(), ", Encoding = 20127"),
    ];
    let mut le = vec![0xFF, 0xFE];
    le.extend(body.encode_utf16().flat_map(u16::to_le_bytes));
    files.push(("utf16.csv".into(), le, ", Encoding = 1200"));
    // A multi-byte character across the tiny regions.
    let long: String = (0..2000).map(|i| format!("é€{i};{i}\n")).collect();
    files.push(("long.csv".into(), format!("A;B\n{long}").into_bytes(), ""));
    for (name, bytes, enc) in files {
        let path = dir.join(&name);
        std::fs::write(&path, &bytes).unwrap();
        for quote in ["QuoteStyle.Csv", "QuoteStyle.None"] {
            let opts = format!(", [Delimiter = \";\"{enc}, QuoteStyle = {quote}]");
            let promoted = query(&path.display().to_string(), &opts, true, &[], None);
            let case = Case {
                expr: promoted,
                opts: options(&dir, "fr-FR"),
            };
            compare(&case, false);
        }
    }
}

#[test]
fn limits_are_the_evaluators() {
    let dir = TempDir::new("fastcsv-limits");
    let mut s = String::from("A,B\n");
    for i in 0..500 {
        s.push_str(&format!("{i},\"{}\"\n", "x".repeat(i % 50)));
    }
    let path = dir.join("t.csv");
    std::fs::write(&path, &s).unwrap();
    let expr = query("t.csv", "", true, &[("A".into(), "Int64.Type")], None);
    for limits in [
        Limits {
            max_rows: 300,
            ..Limits::default()
        },
        Limits {
            max_rows: 500,
            ..Limits::default()
        },
        Limits {
            max_rows: 501,
            ..Limits::default()
        },
        Limits {
            max_steps: 900,
            ..Limits::default()
        },
        Limits {
            max_cell_bytes: 40,
            ..Limits::default()
        },
    ] {
        let mut o = options(&dir, "en-US");
        o.limits = limits;
        compare(
            &Case {
                expr: expr.clone(),
                opts: o,
            },
            false,
        );
    }
    // Text after the quoted part counts toward the cell limit.
    std::fs::write(&path, format!("A\n\"{}\"{}\n", "y".repeat(30), "z".repeat(20))).unwrap();
    let mut o = options(&dir, "en-US");
    o.limits.max_cell_bytes = 40;
    let expr = query("t.csv", "", true, &[], None);
    compare(&Case { expr, opts: o }, false);
}

#[test]
fn files_over_the_old_cap_and_the_budget() {
    let dir = TempDir::new("fastcsv-cap");
    let mut s = String::from("A,B\n");
    for i in 0..20_000 {
        s.push_str(&format!("{i},{}\n", i * 3));
    }
    let path = dir.join("big.csv");
    std::fs::write(&path, &s).unwrap();
    let expr = query(
        &path.display().to_string(),
        "",
        true,
        &[("A".into(), "Int64.Type"), ("B".into(), "Int64.Type")],
        None,
    );
    // The evaluator's file cap no longer applies to this shape...
    let mut o = options(&dir, "en-US");
    o.limits.max_bytes = 1000;
    let t = load_m_with(&expr, &o).unwrap();
    assert_eq!(t.row_count(), 20_000);
    assert_eq!(t.columns()[1].values[19_999], CellValue::Int(59_997));
    // ...the streamed-file cap and the memory budget do, refused cleanly.
    o.limits.max_file_bytes = 1000;
    let e = load_m_with(&expr, &o).unwrap_err();
    assert!(
        matches!(&e, Error::LimitExceeded(m) if m.contains("larger than 1000 bytes")),
        "{e}"
    );
    let mut o = options(&dir, "en-US");
    o.limits.max_load_bytes = 100_000;
    let e = load_m_with(&expr, &o).unwrap_err();
    assert!(
        matches!(&e, Error::LimitExceeded(m) if m.contains("load budget")),
        "{e}"
    );
    // Other shapes that hold the whole file keep the evaluator's cap...
    let mut o = options(&dir, "en-US");
    o.limits.max_bytes = 1000;
    let p = path.display().to_string().replace('"', "\"\"");
    let other = format!("Table.FirstN(Table.Buffer(Csv.Document(File.Contents(\"{p}\"))), 2)");
    assert!(matches!(load_m_with(&other, &o), Err(Error::LimitExceeded(_))));
    // ...while the first rows read only the start of the file (G135).
    let first = format!("Table.FirstN(Csv.Document(File.Contents(\"{p}\")), 2)");
    assert_eq!(load_m_with(&first, &o).unwrap().row_count(), 2);
}

#[test]
fn hostile_inputs_never_panic() {
    let dir = TempDir::new("fastcsv-hostile");
    let mut rng = Rng(7);
    let pieces: &[&[u8]] = &[
        b",",
        b";",
        b"\"",
        b"\"\"",
        b"\r",
        b"\n",
        b"\r\n",
        b"1",
        b"a",
        b"\xC3\xA9",
        b"\xFF",
        b"\xE2\x82",
        b"\xEF\xBB\xBF",
        b"\0",
        b"2026-01-05",
        b"1,5",
    ];
    for case in 0..120 {
        let n = rng.below(400);
        let mut bytes = Vec::new();
        for _ in 0..n {
            bytes.extend_from_slice(pieces[rng.below(pieces.len())]);
        }
        let path = dir.join(format!("h{case}.bin"));
        std::fs::write(&path, &bytes).unwrap();
        let quote = ["QuoteStyle.Csv", "QuoteStyle.None"][case % 2];
        let opts = format!(", [Delimiter = \",\", QuoteStyle = {quote}]");
        let expr = query(
            &path.display().to_string(),
            &opts,
            case % 3 != 0,
            &[("Column1".into(), "Int64.Type")],
            None,
        );
        compare(
            &Case {
                expr,
                opts: options(&dir, "en-US"),
            },
            true,
        );
    }
    // A huge line, an unterminated quote over the whole file, binary junk.
    let huge = format!("A,B\n1,{}\n", "q".repeat(20_000));
    let open = format!("A,B\n1,\"{}\n2,3\n", "w\n".repeat(3000));
    let junk: Vec<u8> = (0..20_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    for (i, bytes) in [huge.into_bytes(), open.into_bytes(), junk]
        .into_iter()
        .enumerate()
    {
        let path = dir.join(format!("x{i}.csv"));
        std::fs::write(&path, &bytes).unwrap();
        for quote in ["QuoteStyle.Csv", "QuoteStyle.None"] {
            let opts = format!(", [Delimiter = \",\", QuoteStyle = {quote}]");
            let expr = query(&path.display().to_string(), &opts, true, &[], None);
            compare(
                &Case {
                    expr,
                    opts: options(&dir, "en-US"),
                },
                true,
            );
        }
    }
}

#[test]
fn other_shapes_fall_back() {
    let dir = TempDir::new("fastcsv-shapes");
    let path = dir.join("t.csv");
    std::fs::write(&path, "A,B\n1,2\n").unwrap();
    let p = path.display().to_string().replace('"', "\"\"");
    for expr in [
        // A binding shadows a library function.
        format!(
            "let\n    #\"Csv.Document\" = (x) => #table({{\"A\"}}, {{{{1}}}}),\n    S = Csv.Document(File.Contents(\"{p}\"))\nin\n    S"
        ),
        format!("Table.FirstN(Csv.Document(File.Contents(\"{p}\")), 1)"),
        format!("Csv.Document(File.Contents(\"{p}\"), [Columns = {{\"X\", \"Y\"}}])"),
        format!("Csv.Document(File.Contents(\"{p}\"), [ExtraValues = ExtraValues.List])"),
        format!(
            "Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"{p}\"))), {{{{\"Missing\", Int64.Type}}}})"
        ),
        format!(
            "Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"{p}\"))), {{{{\"A\", type datetimezone}}}})"
        ),
        format!("Csv.Document(File.Contents(\"{p}\"), [Encoding = 437])"),
        "Csv.Document(File.Contents(\"missing.csv\"))".to_string(),
    ] {
        compare(
            &Case {
                expr,
                opts: options(&dir, "en-US"),
            },
            true,
        );
    }
}

#[test]
fn chunked_loads_stream_csv_files_and_evaluate_other_queries_whole() {
    let dir = TempDir::new("fastcsv-chunked");
    let mut text = String::from("K,V\n");
    for k in 0..2000 {
        text.push_str(&format!("{k},v{}\n", k % 7));
    }
    let path = dir.join("t.csv");
    std::fs::write(&path, &text).unwrap();
    let types: Vec<(String, &str)> = vec![("K".into(), "Int64.Type"), ("V".into(), "type text")];
    let expr = query(&path.display().to_string(), "", true, &types, None);
    let opts = options(&dir, "en-US");
    let mut chunks = 0usize;
    let mut seen = 0usize;
    let mut sink = |t: TableData| -> Result<(), Error> {
        chunks += 1;
        seen += t.row_count();
        Ok(())
    };
    match load_m_chunked(&expr, &opts, &mut sink).unwrap() {
        Chunked::Streamed { columns, rows } => {
            assert_eq!((rows, columns.row_count(), columns.columns().len()), (2000, 0, 2));
        }
        Chunked::Whole(_) => panic!("not streamed"),
    }
    assert!(chunks > 1 && seen == 2000, "{chunks} chunks, {seen} rows");
    // An error from the sink stops the load.
    let mut refuse = |_: TableData| -> Result<(), Error> { Err(Error::LimitExceeded("no room".into())) };
    assert!(load_m_chunked(&expr, &opts, &mut refuse).is_err());
    // Another query: evaluated whole, the sink untouched.
    let mut untouched = |_: TableData| -> Result<(), Error> { panic!("no chunk expected") };
    match load_m_chunked("#table({\"a\"}, {{1}, {2}})", &opts, &mut untouched).unwrap() {
        Chunked::Whole(t) => assert_eq!(t.row_count(), 2),
        Chunked::Streamed { .. } => panic!("streamed"),
    }
}
