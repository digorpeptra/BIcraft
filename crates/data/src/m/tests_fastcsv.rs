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
    "2026-01-05 10:30:00.1234567",
    "2026-01-05T10:30:00Z",
    "2026-01-05T10:30:00+02:00",
    "05.01.2026 23:59:59",
    "1/5/26",
    "20260105",
    "31-DEC-26",
    "0.12345678901234567",
    "1234567.0",
    "NULL",
    "Jan 5, 2026",
    "true",
    "FALSE",
    "x",
    "é",
    "€",
    "10%",
    "(2.5)",
    "$(1,234.50)",
    "(-$7)",
    "((3))",
    "(2.5)%",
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
    "type datetimezone",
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

/// Every text of [`CELLS`], and the ends of what dates and decimals hold, in a column of every type: loaded as
/// a blank, or with strict errors not loaded, where the evaluator says so.
#[test]
fn every_text_in_every_type_is_the_evaluators() {
    let dir = TempDir::new("fastcsv-texts");
    let path = dir.join("t.csv");
    let ends = [
        // the date .NET and Go write for none
        "0001-01-01",
        "0001-01-01T00:00:00",
        "0001-01-01T00:00:00Z",
        "0099-12-31T23:59:59Z",
        "0100-01-01T00:00:00Z",
        "9999-12-31T23:59:59+14:00",
        "1.0000000000000002e-15",
        "1.0000000000000499e-15",
        "0.0000000000000010000000000000049",
        "1e-29",
    ];
    let texts: Vec<&str> = CELLS.iter().chain(&ends).copied().collect();
    // each alone: a value over the currency's range fails the whole load
    let load = |text: &str, ty: &str, strict: bool| {
        std::fs::write(&path, format!("A\n{text}\n\n{text}\n")).unwrap();
        let types = [("A".to_string(), ty)];
        let case = Case {
            expr: query("t.csv", ", [Delimiter = \"#(tab)\"]", true, &types, Some("en-US")),
            opts: SourceOptions {
                clock_local_offset_minutes: Some(60),
                strict_errors: strict,
                ..options(&dir, "en-US")
            },
        };
        compare(&case, true)
    };
    let mut taken = 0;
    for text in &texts {
        for ty in TYPES {
            taken += usize::from(load(text, ty, false));
            load(text, ty, true);
        }
    }
    let all = texts.len() * TYPES.len();
    assert!(taken * 10 > all * 9, "fast path taken in {taken} of {all} cases");
}

/// A cell of the longest size, all signs and parentheses: no level of it takes more of the stack.
#[test]
fn a_number_in_many_parentheses_does_not_overflow_the_stack() {
    let dir = TempDir::new("fastcsv-deep");
    for (open, close) in [("(", ")"), ("-$", ""), ("$(", ")")] {
        let n = 1_000_000 / (open.len() + close.len());
        let text = format!("A\n{}7{}\n", open.repeat(n), close.repeat(n));
        std::fs::write(dir.join("p.csv"), text).unwrap();
        let types = [("A".to_string(), "type number")];
        let case = Case {
            expr: query("p.csv", "", true, &types, Some("en-US")),
            opts: options(&dir, "en-US"),
        };
        compare(&case, false);
        let read = load_m_with(&case.expr, &case.opts).unwrap();
        // each level turns the sign
        let want = if n.is_multiple_of(2) { 7.0 } else { -7.0 };
        assert_eq!(read.columns()[0].values[0], CellValue::Real(want), "{open}");
    }
}

/// Every character a number, a date or a time holds, and every other one of ASCII, between fields that
/// hold them: a field ends at the delimiter, also where its text could go on (`…T10:30:00,5`).
#[test]
fn a_field_ends_at_the_delimiter_whatever_it_is() {
    let dir = TempDir::new("fastcsv-delimiters");
    let mut rng = Rng(0x5851_F42D_4C95_7F2D);
    let cells = [
        "2026-01-05",
        "2026-01-05T10:30",
        "2026-01-05T10:30:07",
        "2026-01-05 10:30:07",
        "2026-01-05T10:30:07.25",
        "2026-01-05T10:30:07,25",
        "2026-01-05T10:30:07Z",
        "2026-01-05T10:30:07+02:00",
        "10:30:07",
        "10:30",
        "5",
        "12",
        "-7",
        "1.5",
        "1,5",
        "1e3",
        "",
    ];
    let types = [
        "type datetime",
        "Int64.Type",
        "type datetime",
        "type number",
        "Currency.Type",
        "type date",
        "type time",
        "type datetimezone",
    ];
    let names: Vec<(String, &str)> = types
        .iter()
        .enumerate()
        .map(|(i, t)| (format!("C{i}"), *t))
        .collect();
    let mut taken = 0;
    for delim in (' '..='~').filter(|c| *c != '"').map(String::from) {
        // none of the header's names holds it
        let header: Vec<String> = names.iter().map(|(n, _)| format!("\"{n}\"")).collect();
        let mut s = header.join(&delim);
        s.push('\n');
        for _ in 0..60 {
            let cell = |i: usize| {
                // most cells are of the column's type
                let text = match rng.below(3) {
                    0 => rng.pick(&cells),
                    _ if matches!(i, 0 | 2 | 5 | 7) => cells[rng.below(8)],
                    _ if i == 6 => cells[8 + rng.below(2)],
                    _ => cells[10 + rng.below(6)],
                };
                match rng.below(20) {
                    // read as more fields than one
                    0 => text.to_string(),
                    _ if text.contains(&delim) => format!("\"{text}\""),
                    _ => text.to_string(),
                }
            };
            let cells: Vec<String> = (0..types.len()).map(cell).collect();
            s.push_str(&cells.join(&delim));
            s.push('\n');
        }
        for culture in ["en-US", "fr-FR"] {
            let path = dir.join("d.csv");
            std::fs::write(&path, &s).unwrap();
            let case = Case {
                expr: query(
                    "d.csv",
                    &format!(
                        ", [Delimiter = \"{}\", Columns = 8, ExtraValues = ExtraValues.Ignore]",
                        delim.replace('#', "#(#)")
                    ),
                    true,
                    &names,
                    Some(culture),
                ),
                opts: SourceOptions {
                    clock_local_offset_minutes: Some(60),
                    ..options(&dir, "en-US")
                },
            };
            taken += usize::from(compare(&case, true));
        }
    }
    assert!(taken > 150, "fast path taken in {taken} cases");
}

/// A text close to the longer direct forms: numbers of many digits, with an exponent or not, dates in
/// several orders with a time or not, truth values; one byte of it sometimes replaced or added.
fn near_long(rng: &mut Rng, kind: &str) -> String {
    let digits = |rng: &mut Rng, n: usize| -> String {
        (0..n).map(|_| char::from(b'0' + rng.below(10) as u8)).collect()
    };
    let mut s = match kind {
        "logical" => rng
            .pick(&[
                "true", "false", "TRUE", "False", "tRue", "1", "0", "yes", " true", "",
            ])
            .to_string(),
        // halfway between two doubles once a decimal has dropped its 29th digit
        "number" if rng.below(30) == 0 => "9007199254740993.0000000000001".into(),
        "number" => {
            let (n, m) = (1 + rng.below(20), rng.below(20));
            let mut s = digits(rng, n);
            if m > 0 {
                s.push_str([".", ","][rng.below(2)]);
                s.push_str(&digits(rng, m));
            }
            if rng.below(2) == 0 {
                s.push_str(rng.pick(&["e", "E", "e-", "e+", "E-"]));
                let (n, few) = (rng.below(4), rng.below(2) == 0);
                s.push_str(&if few {
                    rng.below(12).to_string()
                } else {
                    digits(rng, n)
                });
            }
            if rng.below(3) == 0 { format!("-{s}") } else { s }
        }
        "whole" => {
            let n = 17 + rng.below(5);
            let s = [
                "9223372036854775807",
                "9223372036854775808",
                "0000000000000000000012",
            ];
            let s = if rng.below(4) == 0 {
                rng.pick(&s).to_string()
            } else {
                digits(rng, n)
            };
            if rng.below(2) == 0 { format!("-{s}") } else { s }
        }
        _ => {
            let (y, m, d) = (1900 + rng.below(200), 1 + rng.below(12), 1 + rng.below(30));
            let date = match rng.below(9) {
                0 => format!("{d:02}/{m:02}/{y}"),
                1 => format!("{m:02}/{d:02}/{y}"),
                2 => format!("{m}/{d}/{y}"),
                3 => format!("{d}.{m}.{y}"),
                4 => format!("{y}/{m:02}/{d:02}"),
                5 => format!("{d} Jan {y}"),
                6 => format!("{y}-{m}-{d}"),
                _ => format!("{y}-{m:02}-{d:02}"),
            };
            let hour = rng.below(25);
            let time = match rng.below(10) {
                0 | 1 => String::new(),
                2 => format!(" {hour}:{:02}", rng.below(61)),
                3 => format!(
                    " {}:{:02}:07 {}",
                    rng.below(14),
                    rng.below(60),
                    rng.pick(&["AM", "PM", "pm", "P"])
                ),
                4 => format!("T{hour:02}:{:02}:{:02}Z", rng.below(60), rng.below(61)),
                5 => format!(" {hour:02}:59:59.{}", "9".repeat(rng.below(9))),
                6 => format!("T{hour:02}:10:00+0{}:30", rng.below(10)),
                7 => format!(" {hour:02}:{}", rng.below(60)),
                8 => format!("  {hour:02}:00"),
                _ => format!(
                    "{}{hour:02}:{:02}:{:02}",
                    rng.pick(&[" ", "T"]),
                    rng.below(60),
                    rng.below(60)
                ),
            };
            date + &time
        }
    };
    if rng.below(8) == 0 {
        let odd = [
            "/", ":", " ", "-", "+", ".", ",", "e", "T", "Z", "AM", "\0", "é", "\u{a0}", "0",
        ];
        let mut at = rng.below(s.len() + 1);
        while !s.is_char_boundary(at) {
            at -= 1;
        }
        s.insert_str(at, rng.pick(&odd));
    }
    s
}

/// Long numbers, times, dates in a culture's form and truth values are those the evaluator reads,
/// whatever the culture and the delimiter: one that a number or a time holds too, a blank.
#[test]
fn times_long_numbers_and_truth_values_read_in_place_are_the_evaluators() {
    let dir = TempDir::new("fastcsv-direct-long");
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let columns = [
        ("whole", "Int64.Type"),
        ("number", "type number"),
        ("number", "Double.Type"),
        ("moment", "type datetime"),
        ("moment", "type date"),
        ("logical", "type logical"),
    ];
    let cultures = ["en-US", "fr-FR", "de-DE", "ja-JP", "th-TH", "ar-SA", "en-GB"];
    let delims = [",", ";", "\t", ";", " ", ":", ".", "e", "T", "/", "+", "|"];
    let mut read = [0usize; 6];
    for (round, delim) in delims.iter().chain(&[",", ";"]).enumerate() {
        let culture = cultures[round % cultures.len()];
        let mut s = ["C0", "C1", "C2", "C3", "C4", "C5"].join(delim) + "\n";
        for _ in 0..500 {
            let cells = columns.map(|(kind, _)| {
                let text = near_long(&mut rng, kind);
                if text.contains(delim) || round % 3 == 1 {
                    format!("\"{text}\"")
                } else {
                    text
                }
            });
            s.push_str(&cells.join(delim));
            s.push('\n');
        }
        std::fs::write(dir.join("l.csv"), &s).unwrap();
        let types: Vec<(String, &str)> = (0..6).map(|i| (format!("C{i}"), columns[i].1)).collect();
        let opts = format!(", [Delimiter = \"{}\"]", delim.replace('\t', "#(tab)"));
        let case = Case {
            expr: query("l.csv", &opts, true, &types, Some(culture)),
            opts: options(&dir, "en-US"),
        };
        compare(&case, false);
        let t = load_m_with(&case.expr, &case.opts).unwrap();
        for (read, c) in read.iter_mut().zip(t.columns()) {
            *read += c.values.iter().filter(|v| **v != CellValue::Null).count();
        }
    }
    assert!(read.iter().all(|n| *n > 1000), "{read:?}");
}

/// A delimiter that a time or a number may hold ends the field all the same: what follows it is the
/// next field, not the rest of the value.
#[test]
fn a_delimiter_ends_a_time_or_a_number_that_could_hold_it() {
    let dir = TempDir::new("fastcsv-delimiters");
    let moment = ["type datetime", "Int64.Type"];
    let number = ["type number", "Int64.Type"];
    for (delim, culture, types, row, first, second) in [
        (":", "en-US", moment, "2024-01-01 9:30:45:x", None, 30),
        (
            ".",
            "de-DE",
            moment,
            "2024-01-01 09:30:00.250.x",
            Some(45_292.395_833_333_336),
            250,
        ),
        ("+", "en-US", number, "1e+5+x", None, 5),
        ("e", "en-US", number, "7e5ex", Some(7.0), 5),
        ("T", "en-US", moment, "2024-01-01T10Tx", Some(45_292.0), 10),
    ] {
        let text = format!("A{delim}B{delim}C\n{}", format!("{row}\n").repeat(40));
        std::fs::write(dir.join("d.csv"), text).unwrap();
        let types = [("A".to_string(), types[0]), ("B".to_string(), types[1])];
        let opts = format!(", [Delimiter = \"{delim}\"]");
        let case = Case {
            expr: query("d.csv", &opts, true, &types, Some(culture)),
            opts: options(&dir, "en-US"),
        };
        compare(&case, false);
        let t = load_m_with(&case.expr, &case.opts).unwrap();
        let want = match (types[0].1, first) {
            (_, None) => CellValue::Null,
            ("type datetime", Some(x)) => CellValue::DateTime(x),
            (_, Some(x)) => CellValue::Real(x),
        };
        assert_eq!(t.columns()[0].values[20], want, "{delim}");
        assert_eq!(t.columns()[1].values[20], CellValue::Int(second), "{delim}");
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
        // U+220A and U+0A22, whose bytes in UTF-16 are those of a line break and a quote
        b"\xE2\x88\x8A\xE0\xA8\xA2",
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
        // no line feed at all, those inside quotes included
        if case % 6 == 5 {
            for b in bytes.iter_mut().filter(|b| **b == b'\n') {
                *b = b'\r';
            }
        }
        std::fs::write(&path, &bytes).unwrap();
        for quote in ["QuoteStyle.Csv", "QuoteStyle.None"] {
            let encoding = [
                "",
                ", Encoding = 1252",
                ", Encoding = 28591",
                ", Encoding = 20127",
                ", Encoding = 1250",
                ", Encoding = 850",
            ][rng.below(6)];
            let opts = format!(", [Delimiter = \";\"{encoding}, QuoteStyle = {quote}]");
            let types = [("C0".into(), "Int64.Type"), ("C2".into(), "type number")];
            let case = Case {
                expr: query("b.csv", &opts, true, &types, Some("en-US")),
                opts: options(&dir, "en-US"),
            };
            compare(&case, false);
        }
        // the same text in two bytes a unit, with a byte order mark or without, and a byte too many
        let text = String::from_utf8_lossy(&bytes);
        let (big, mark) = (rng.below(2) == 1, rng.below(2) == 1);
        let units = mark.then_some(0xFEFF).into_iter().chain(text.encode_utf16());
        let two = |u: u16| if big { u.to_be_bytes() } else { u.to_le_bytes() };
        let mut wide: Vec<u8> = units.flat_map(two).collect();
        wide.extend(&b"\n"[..rng.below(2)]);
        std::fs::write(&path, &wide).unwrap();
        let page = if big { 1201 } else { 1200 };
        let quote = ["QuoteStyle.Csv", "QuoteStyle.None"][rng.below(2)];
        let opts = format!(", [Delimiter = \";\", Encoding = {page}, QuoteStyle = {quote}]");
        let types = [("C0".into(), "Int64.Type"), ("C2".into(), "type number")];
        let case = Case {
            expr: query("b.csv", &opts, true, &types, Some("en-US")),
            opts: options(&dir, "en-US"),
        };
        compare(&case, false);
    }
}

/// The packed columns of a CSV file: numbers and dates as machine numbers, texts as codes whether
/// they repeat or not.
#[test]
fn columns_are_packed() {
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
    let mut chunks = 0;
    let mut sink = |t: crate::Chunk| -> Result<(), Error> {
        let kind = |i: usize| match &t.columns()[i].values {
            crate::Values::Cells(_) => "cells",
            crate::Values::Coded(_) | crate::Values::Indexed(_) => "coded",
            crate::Values::Texts(_) => "texts",
            crate::Values::Kept(_) => "kept",
            crate::Values::Int { .. } => "int",
            crate::Values::Decimal { .. } => "decimal",
            crate::Values::Real { .. } => "real",
            crate::Values::DateTime { .. } => "datetime",
        };
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(kind),
            ["int", "texts", "texts", "datetime", "real", "decimal"]
        );
        chunks += 1;
        Ok(())
    };
    let loaded = fast_chunks(&case.expr, &case.opts, &mut sink).unwrap();
    assert!(
        matches!(loaded, Chunked::Streamed { rows: 400, .. }),
        "{loaded:?}"
    );
    assert!(chunks > 1, "{chunks} chunks");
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
    match fast_chunked(&expr, &opts, &mut sink).unwrap() {
        Chunked::Streamed { columns, rows } => {
            assert_eq!((rows, columns.row_count(), columns.columns().len()), (2000, 0, 2));
        }
        Chunked::Whole(_) => panic!("not streamed"),
    }
    assert!(chunks > 1 && seen == 2000, "{chunks} chunks, {seen} rows");
    // An error from the sink stops the load.
    let mut refuse = |_: TableData| -> Result<(), Error> { Err(Error::LimitExceeded("no room".into())) };
    assert!(fast_chunked(&expr, &opts, &mut refuse).is_err());
    // Another query: evaluated whole, the sink untouched.
    let mut untouched = |_: TableData| -> Result<(), Error> { panic!("no chunk expected") };
    match fast_chunked("#table({\"a\"}, {{1}, {2}})", &opts, &mut untouched).unwrap() {
        Chunked::Whole(t) => assert_eq!(t.row_count(), 2),
        Chunked::Streamed { .. } => panic!("streamed"),
    }
}

/// Marks made null, separators rewritten and packed files: the fast path takes the query Get data
/// writes and gives the evaluator's answer, block by block.
#[test]
fn replacements_and_packed_files_are_the_evaluators() {
    let dir = TempDir::new("fastcsv-replaced");
    let mut rng = Rng(0x5ca1_ab1e);
    let cells = [
        "NA",
        "-",
        "..",
        " NA",
        "na",
        "1\u{a0}234,5",
        "1 234",
        "\u{2212}5",
        "12",
        "3,25",
        "",
        " ",
        "x",
        "\"NA\"",
        "\"1 234\"",
        "2026-01-05",
        "-7",
        "10 %",
    ];
    let mut text = String::from("a;b;c;d\n");
    for _ in 0..600 {
        let row: Vec<&str> = (0..4).map(|_| rng.pick(&cells)).collect();
        text.push_str(&format!("{}\n", row.join(";")));
    }
    let plain = dir.join("t.csv");
    std::fs::write(&plain, &text).unwrap();
    let packed = dir.join("t.csv.gz");
    let mut bytes = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    bytes.extend(miniz_oxide::deflate::compress_to_vec(text.as_bytes(), 6));
    bytes.extend([0; 4]);
    bytes.extend((text.len() as u32).to_le_bytes());
    std::fs::write(&packed, &bytes).unwrap();
    let file = |p: &std::path::Path| format!("File.Contents(\"{}\")", p.display());
    let sources = [
        file(&plain),
        format!("Binary.Decompress({}, Compression.GZip)", file(&packed)),
    ];
    for source in sources {
        for last in ["type date", "type text", "type logical"] {
            let expr = format!(
                "let S = Csv.Document({source}, [Delimiter=\";\", Encoding=65001]), H = Table.PromoteHeaders(S), \
                 A = Table.ReplaceValue(H, \"NA\", null, Replacer.ReplaceValue, {{\"a\", \"b\", \"c\"}}), \
                 B = Table.ReplaceValue(A, \"-\", null, Replacer.ReplaceValue, {{\"a\", \"c\"}}), \
                 C = Table.ReplaceValue(B, \"#(00A0)\", \"\", Replacer.ReplaceText, {{\"a\", \"b\"}}), \
                 D = Table.ReplaceValue(C, \" \", \"\", Replacer.ReplaceText, {{\"a\"}}), \
                 E = Table.ReplaceValue(D, \"#(2212)\", \"-\", Replacer.ReplaceText, {{\"a\", \"b\"}}), \
                 T = Table.TransformColumnTypes(E, {{{{\"a\", type number}}, {{\"b\", Int64.Type}}, \
                 {{\"c\", {last}}}}}, \"fr-FR\") in T"
            );
            let opts = options(&dir, "en-US");
            assert!(compare(&Case { expr, opts }, false), "{last}");
        }
        // after the types, or without any: the texts alone are replaced
        for types in [
            "{{\"a\", type number}, {\"b\", type text}, {\"c\", type text}, {\"d\", type date}}",
            "",
        ] {
            let typed = match types {
                "" => "H".to_string(),
                types => format!("Table.TransformColumnTypes(H, {types}, \"fr-FR\")"),
            };
            let numbers = if types.is_empty() { "" } else { "\"a\", \"d\", " };
            let expr = format!(
                "let S = Csv.Document({source}, [Delimiter=\";\", Encoding=65001]), H = Table.PromoteHeaders(S), \
                 T = {typed}, \
                 A = Table.ReplaceValue(T, \"\", null, Replacer.ReplaceValue, {{{numbers}\"b\", \"c\"}}), \
                 B = Table.ReplaceValue(A, \"12\", null, Replacer.ReplaceValue, {{\"b\"}}), \
                 C = Table.ReplaceValue(B, \"3\", \"NA\", Replacer.ReplaceText, {{\"b\"}}), \
                 D = Table.ReplaceValue(C, \"1 2NA4\", null, Replacer.ReplaceValue, {{\"b\", \"c\"}}) in D"
            );
            let opts = options(&dir, "en-US");
            assert!(compare(&Case { expr, opts }, false), "{types}");
        }
    }
    // what the numbers read in place could be is not replaced here
    for (old, new, by) in [("1", "null", "ReplaceValue"), (",", "\"\"", "ReplaceText")] {
        let expr = format!(
            "let S = Csv.Document({}, [Delimiter=\";\", Encoding=65001]), H = Table.PromoteHeaders(S), \
             A = Table.ReplaceValue(H, \"{old}\", {new}, Replacer.{by}, {{\"a\"}}), \
             T = Table.TransformColumnTypes(A, {{{{\"a\", type number}}}}, \"fr-FR\") in T",
            file(&plain)
        );
        let opts = options(&dir, "en-US");
        assert!(!compare(&Case { expr, opts }, true));
    }
    // with columns chosen before the types: one that is not there any more is not replaced either
    for (of, fast) in [("b", true), ("c", false)] {
        let expr = format!(
            "let S = Csv.Document({}, [Delimiter=\";\", Encoding=65001]), H = Table.PromoteHeaders(S), \
             R = Table.RemoveColumns(H, {{\"c\"}}), \
             T = Table.TransformColumnTypes(R, {{{{\"b\", type text}}}}, \"fr-FR\"), \
             A = Table.ReplaceValue(T, \"12\", null, Replacer.ReplaceValue, {{\"{of}\"}}), \
             L = Table.SelectColumns(A, {{\"b\", \"a\"}}) in L",
            file(&plain)
        );
        let opts = options(&dir, "en-US");
        assert_eq!(compare(&Case { expr, opts }, true), fast, "{of}");
    }
}
