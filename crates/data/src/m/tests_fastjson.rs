//! The JSON fast path (`fastjson.rs`) against the evaluator: generated JSON lists of records
//! (numbers of every form, strings with escapes, dates, booleans, nulls, keys in another order,
//! extra, repeated and missing keys, nested values) and the Navigator's query over them, loaded
//! both ways, must give the same table or the same error.

use super::tests_fastexcel::{Rng, TYPES, compare};
use super::*;
use crate::tempdir::TempDir;

fn json_fast(
    main: &ast::Expr,
    interp: &mut eval::Interp,
    opts: &SourceOptions,
    sink: Option<fastcsv::CountSink<'_>>,
) -> Option<Result<(TableData, usize), Error>> {
    fastjson::try_load_into(main, interp, opts, sink)
}

const VALUES: &[&str] = &[
    "0",
    "7",
    "-12",
    "49",
    "123456789012345678",
    "9999999999999999999",
    "1e3",
    "1.5",
    "-0.25",
    "435.96",
    "12.34567",
    "1E-3",
    "0.1",
    "-0",
    "\"2025-01-23\"",
    "\"2026-02-30\"",
    "\"2026-01-05T10:30:00\"",
    "\"abc\"",
    "\"\"",
    "\"12.5\"",
    "\"true\"",
    "\"\\u00e9t\\u00e9\"",
    "\"line\\nbreak\"",
    "\"\\ud83d\\ude00\"",
    "\"05/01/2026\"",
    "\"a\\\"b\\\\c\\/d\"",
    // what looks like the end of a record and the start of the next one
    "\"}, {\"",
    "\"a},{\\\"K0\\\":1\"",
    "true",
    "false",
    "null",
];

fn record(rng: &mut Rng, names: &[String], odd: bool) -> String {
    let mut fields: Vec<String> = names
        .iter()
        .map(|n| format!("\"{n}\":{}", rng.pick(VALUES)))
        .collect();
    if rng.below(10) == 0 {
        fields.push(format!("\"Extra\":{}", rng.pick(VALUES)));
    }
    if rng.below(12) == 0 && !names.is_empty() {
        // a repeated key: the last value counts
        fields.push(format!("\"{}\":{}", names[0], rng.pick(VALUES)));
    }
    if rng.below(8) == 0 {
        // the keys in another order
        fields.reverse();
    }
    if odd {
        match rng.below(3) {
            0 if !fields.is_empty() => {
                fields.pop();
            }
            1 => fields.push("\"Nested\":{\"a\":[1,2]}".into()),
            _ => fields.push(format!("\"{}\":[1]", names.first().map_or("X", String::as_str))),
        }
    }
    let sep = if rng.below(4) == 0 { ", " } else { "," };
    format!("{{{}}}", fields.join(sep))
}

fn document(rng: &mut Rng, names: &[String], rows: usize, odd: bool) -> String {
    let mut recs = Vec::new();
    for i in 0..rows {
        let odd_one = odd && i > 0 && rng.below(rows.max(1)) == 0;
        recs.push(record(rng, names, odd_one));
    }
    let sep = if rng.below(2) == 0 { ",\n" } else { "," };
    let mut s = String::new();
    if rng.below(8) == 0 {
        s.push('\u{feff}');
    }
    if rng.below(4) == 0 {
        s.push_str(" \n");
    }
    s.push('[');
    s.push_str(&recs.join(sep));
    s.push_str("]\n");
    s
}

fn query(p: &str, enc: bool, types: &[(String, &str)], culture: Option<&str>) -> String {
    let enc = if enc { ", 65001" } else { "" };
    let mut s = format!(
        "let\n    Source = Json.Document(File.Contents(\"{p}\"){enc}),\n    #\"Converted to Table\" = Table.FromRecords(Source)"
    );
    let mut last = "#\"Converted to Table\"";
    if !types.is_empty() {
        let t: Vec<String> = types
            .iter()
            .map(|(c, ty)| format!("{{\"{}\", {ty}}}", c.replace('"', "\"\"")))
            .collect();
        let c = culture.map(|c| format!(", \"{c}\"")).unwrap_or_default();
        s.push_str(&format!(
            ",\n    #\"Changed Type\" = Table.TransformColumnTypes({last}, {{{}}}{c})",
            t.join(", ")
        ));
        last = "#\"Changed Type\"";
    }
    format!("{s}\nin\n    {last}")
}

#[test]
fn generated_json_lists_load_the_same_by_the_fast_path() {
    let mut rng = Rng(0x5eed_4321_dcba_0002);
    let (mut taken, mut runs) = (0, 0);
    for _ in 0..80 {
        let cols = 1 + rng.below(6);
        let names: Vec<String> = (0..cols)
            .map(|i| match rng.below(10) {
                0 => "\\u00e9t\\u00e9".into(),
                1 => format!("K{i}\\\"q"),
                _ => format!("K{i}"),
            })
            .collect();
        // the column names as the table has them (the keys' escapes read)
        let plain: Vec<String> = names
            .iter()
            .map(|n| n.replace("\\u00e9", "é").replace("\\\"", "\""))
            .collect();
        let odd = rng.below(5) == 0;
        let rows = if rng.below(15) == 0 { 0 } else { 1 + rng.below(60) };
        let text = document(&mut rng, &names, rows, odd);
        let dir = TempDir::new("fastjson");
        let path = dir.join("data.json");
        std::fs::write(&path, &text).unwrap();
        let p = path.to_str().unwrap().replace('"', "\"\"");
        for _ in 0..3 {
            let mut types: Vec<(String, &str)> = Vec::new();
            if rng.below(5) != 0 {
                for n in &plain {
                    if rng.below(4) != 0 && !types.iter().any(|(m, _)| m == n) {
                        types.push((n.clone(), rng.pick(TYPES)));
                    }
                }
            }
            let culture = rng.pick(&["", "", "en-US", "fr-FR"]);
            let culture = (!culture.is_empty()).then_some(culture);
            let opts = SourceOptions {
                file_roots: vec![dir.to_path_buf()],
                culture: Some(rng.pick(&["en-US", "fr-FR"]).into()),
                strict_errors: rng.below(5) == 0,
                ..SourceOptions::default()
            };
            let q = query(&p, rng.below(4) == 0, &types, culture);
            runs += 1;
            if compare(json_fast, &q, &opts, true) {
                taken += 1;
            }
        }
    }
    assert!(taken * 2 > runs, "fast path taken {taken} times of {runs}");
}

#[test]
fn the_navigators_query_of_a_json_list_takes_the_fast_path() {
    let mut s = String::from("[");
    for r in 0..500 {
        if r > 0 {
            s.push_str(",\n");
        }
        s.push_str(&format!(
            "{{\"Date\":\"2025-{:02}-{:02}\",\"ProduitKey\":{},\"Quantite\":{},\"Montant\":{}.{}}}",
            1 + r % 12,
            1 + r % 28,
            r % 997,
            r % 7,
            r * 3,
            r % 100
        ));
    }
    s.push_str("]\n");
    let dir = TempDir::new("fastjson-bench");
    let path = dir.join("Ventes.json");
    std::fs::write(&path, &s).unwrap();
    let p = path.to_str().unwrap().replace('"', "\"\"");
    let types: Vec<(String, &str)> = vec![
        ("Date".into(), "type date"),
        ("ProduitKey".into(), "Int64.Type"),
        ("Quantite".into(), "Int64.Type"),
        ("Montant".into(), "Currency.Type"),
    ];
    for types in [&types[..], &[]] {
        for strict in [false, true] {
            let opts = SourceOptions {
                file_roots: vec![dir.to_path_buf()],
                strict_errors: strict,
                ..SourceOptions::default()
            };
            assert!(compare(
                json_fast,
                &query(&p, false, types, Some("en-US")),
                &opts,
                false
            ));
        }
    }
    // the row cap holds
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        limits: crate::Limits {
            max_rows: 100,
            ..crate::Limits::default()
        },
        ..SourceOptions::default()
    };
    // (the evaluator refuses the document for its number of values: the fast path may leave
    // that to it)
    compare(json_fast, &query(&p, false, &types, None), &opts, true);
}

/// A block cut inside a string can read as records of its own: it counts only where the block
/// before it stopped.
#[test]
fn a_block_cut_inside_a_string_is_read_again() {
    // in the first key's value: the end of a record, then what reads as `{",":5}` up to the next
    // cut, in the second key (which no column has)
    let pad = " ".repeat(200);
    let one = format!("{{\",\":\"{pad}}},{{{pad}\",\":5}},{{\":1}}");
    let dir = TempDir::new("fastjson-cut");
    let path = dir.join("cut.json");
    std::fs::write(&path, format!("[{{\",\":\"\"}},{}]", vec![one; 40].join(","))).unwrap();
    let p = path.to_str().unwrap().replace('"', "\"\"");
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    for types in [&[][..], &[(",".into(), "type text")]] {
        assert!(compare(json_fast, &query(&p, false, types, None), &opts, false));
    }
}

/// A document of more values than the evaluator reads is refused, however few its rows.
#[test]
fn a_document_of_too_many_values_is_the_evaluators() {
    let dir = TempDir::new("fastjson-items");
    let path = dir.join("items.json");
    let extra: Vec<String> = (0..40).map(|i| format!("\"X{i}\":{i}")).collect();
    let more = format!(",{{\"A\":1,{}}}", extra.join(",")).repeat(5);
    std::fs::write(&path, format!("[{{\"A\":1}}{more}]")).unwrap();
    let p = path.to_str().unwrap().replace('"', "\"\"");
    let opts = |max_rows| SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        limits: crate::Limits {
            max_rows,
            ..crate::Limits::default()
        },
        ..SourceOptions::default()
    };
    let q = query(&p, false, &[], None);
    assert!(load_m_with(&q, &opts(10)).is_err());
    assert!(!compare(json_fast, &q, &opts(10), true));
    assert!(compare(json_fast, &q, &opts(20), false));
}

/// The columns a query names, over a list or over a line a record: records that lack some or hold objects
/// and lists in other fields, keys in another order, blank lines and lines cut in two. The same table or
/// error as the evaluator's, and most of them by the fast path.
#[test]
fn columns_named_over_lists_and_lines_load_the_same_by_the_fast_path() {
    let mut rng = Rng(0x5eed_4321_dcba_0003);
    let dir = TempDir::new("fastjson-lines");
    let path = dir.join("data.json");
    let p = path.to_str().unwrap().replace('"', "\"\"");
    let (mut taken, mut runs) = ([0; 4], [0; 4]);
    for case in 0..160 {
        let keys: Vec<String> = (0..2 + rng.below(6)).map(|i| format!("K{i}")).collect();
        let damaged = rng.below(8) == 0;
        let records: Vec<String> = (0..1 + rng.below(60))
            .map(|_| {
                let mut fields: Vec<String> = Vec::new();
                for (i, k) in keys.iter().enumerate() {
                    // the last key is never asked for
                    let odd = i + 1 == keys.len() || damaged && rng.below(200) == 0;
                    match rng.below(6) {
                        0 => {}
                        1 if odd => fields.push(format!(
                            "\"{k}\": {{\"a\": [1, {{\"K0\": 2}}], \"b\": \"}}, {{\"}}"
                        )),
                        2 if odd => fields.push(format!("\"{k}\":[]")),
                        _ => fields.push(format!("\"{k}\":{}", rng.pick(VALUES))),
                    }
                }
                if rng.below(9) == 0 {
                    fields.reverse();
                }
                if rng.below(12) == 0 {
                    let again = rng.pick(VALUES);
                    fields.push(format!("\"K0\":{again}"));
                }
                format!("{{{}}}", fields.join([",", ", "][rng.below(2)]))
            })
            .collect();
        let form = case % 4;
        let text = if form < 2 {
            format!("[{}]", records.join([",", ",\n", " , "][rng.below(3)]))
        } else {
            let end = ["\n", "\r\n", "\r"][rng.below(3)];
            let mut text = records.join(end);
            match rng.below(if damaged { 6 } else { 2 }) {
                0 => text.push_str(end),
                2 => text = text.replacen(end, &format!("{end}{end}"), 1),
                3 => text = text.replacen(',', &format!(",{end}"), 1),
                4 => text.push_str(" ["),
                5 => text = text.replacen('{', "", 1),
                _ => {}
            }
            text
        };
        std::fs::write(&path, &text).unwrap();
        // some of the fields, one no record has, in another order, under other names
        let mut asked: Vec<String> = keys[..keys.len() - 1].to_vec();
        if rng.below(3) == 0 {
            asked.push("None".into());
        }
        if rng.below(3) == 0 {
            asked.rotate_left(1);
        }
        let quoted = |names: &[String]| {
            let names: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
            format!("{{{}}}", names.join(", "))
        };
        let (names, table) = if form == 0 {
            let table = format!(
                "Table.FromRecords(Json.Document(File.Contents(\"{p}\")), {}, MissingField.UseNull)",
                quoted(&asked)
            );
            (asked, table)
        } else {
            let names: Vec<String> = match rng.below(2) {
                0 => asked.clone(),
                _ => asked.iter().map(|n| format!("Column1.{n}")).collect(),
            };
            let list = "Splitter.SplitByNothing(), null, null, ExtraValues.Error)";
            let rows = match form {
                1 => format!("Table.FromList(Json.Document(File.Contents(\"{p}\")), {list}"),
                2 => format!(
                    "Table.TransformColumns(Table.FromColumns({{Lines.FromBinary(File.Contents(\"{p}\"), \
                     null, null, 65001)}}), {{{{\"Column1\", Json.Document}}}})"
                ),
                _ => format!(
                    "Table.TransformColumns(Table.FromList(Lines.FromBinary(File.Contents(\"{p}\")), \
                     {list}, {{\"Column1\", Json.Document}})"
                ),
            };
            let table = format!(
                "Table.ExpandRecordColumn({rows}, \"Column1\", {}, {})",
                quoted(&asked),
                quoted(&names)
            );
            (names, table)
        };
        let types: Vec<String> = names
            .iter()
            .filter_map(|n| {
                let ty = rng.pick(TYPES);
                (rng.below(4) != 0).then(|| format!("{{\"{n}\", {ty}}}"))
            })
            .collect();
        let q = if types.is_empty() {
            format!("let T = {table} in T")
        } else {
            format!(
                "let T = {table}, Typed = Table.TransformColumnTypes(T, {{{}}}, \"{}\") in Typed",
                types.join(", "),
                rng.pick(&["en-US", "fr-FR"])
            )
        };
        let opts = SourceOptions {
            file_roots: vec![dir.to_path_buf()],
            strict_errors: rng.below(6) == 0,
            ..SourceOptions::default()
        };
        runs[form] += usize::from(!damaged);
        taken[form] += usize::from(compare(json_fast, &q, &opts, true) && !damaged);
    }
    assert!(
        taken.iter().zip(&runs).all(|(t, n)| t * 2 > *n),
        "fast path taken {taken:?} times of {runs:?}"
    );
}
