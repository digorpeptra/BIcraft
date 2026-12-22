//! `oracle-gen daxcol`: the order a stored text column sorts in (G53), over `daxmore`'s words
//! and more that separate the rules: every pair of combining marks on one letter in both
//! orders, three marks, marks after a capital, U+034F in several places, marks after no letter;
//! then `daxcase`'s words (symbols, ligatures, Greek, Cyrillic, other scripts, a blank).
//! The column is read with `ORDER BY` both ways, a table visual sorted by it each way and that
//! visual's Export data; `MIN`, `MAX`, `MINX`, `TOPN` and a sorted `CONCATENATEX` over pairs of
//! its values show which comparison each uses.
//! Role: create model (oracle)
//!
//! ```text
//! cargo xtask oracle-gen daxcol DIR           -> DIR/cmds.json, DIR/queries.json
//! bicraft-cli run --file DIR/cmds.json        -> DIR/col.pbix (table Words: Word, N; pages Asc, Desc)
//! launch.ps1 -File DIR/col.pbix; replay.ps1 -Port P -Queries DIR/queries.json -Out DIR/stored.json
//! refresh.ps1 -Port P                         (the engine loads the table again from its query)
//! replay.ps1 -Port P -Queries DIR/queries.json -Out DIR/dax.json
//! node export.mjs DEVTOOLS Asc 0; save-as.ps1 -ProcId PID -Path DIR/asc.csv (and Desc, desc.csv)
//! cargo xtask oracle-gen daxcol DIR collect OUT.json
//!                                             -> our record of the answers (the test data file)
//! ```
//! `stored.json` answers before the refresh, from the sort order BIcraft wrote in the file;
//! `dax.json` after it, from the engine's own. What Desktop answered is in
//! docs/formats/export-data.md ("DAX comparisons of text").

use std::path::Path;

use serde_json::{Value, json};

use super::dax_text_case::{lit, words as case_words};
use super::dax_text_more::{MARKS, words as more_words};
use super::{Cmds, read_json, stable_name, write_json};

/// Three marks on one letter, each set in every order.
const TRIPLES: &[[char; 3]] = &[
    ['\u{301}', '\u{300}', '\u{302}'],
    ['\u{30a}', '\u{301}', '\u{327}'],
    ['\u{302}', '\u{301}', '\u{323}'],
    ['\u{335}', '\u{301}', '\u{331}'],
    ['\u{323}', '\u{327}', '\u{301}'],
];

/// U+034F in other places, marks after no letter, after a digit, a hyphen, an apostrophe or a
/// space, and at the end of a text.
const OTHERS: &[&str] = &[
    "\u{34f}ox",
    "ox\u{34f}",
    "o\u{34f}\u{34f}x",
    "\u{34f}x",
    "-\u{34f}x",
    "o\u{34f}",
    "\u{34f}",
    "x\u{34f}",
    "o\u{301}\u{34f}\u{300}x",
    "-\u{300}x",
    "-\u{327}x",
    "-\u{30a}x",
    "-\u{323}x",
    "'\u{301}x",
    " \u{301}x",
    "\u{301}\u{300}x",
    "\u{300}\u{301}x",
    "\u{301}",
    "\u{327}",
    "1\u{300}x",
    "1\u{327}x",
    "x\u{300}",
    "x\u{327}",
    "-\u{301}",
    "\u{301}-x",
    "ux",
    "úx",
    "Úx",
    "ùx",
    "Ùx",
    "ûx",
    "Ûx",
];

/// The words of table `Words`: `daxmore`'s, then each mark and each ordered pair of different
/// marks on `o`, the [`TRIPLES`] in every order on `o`, each mark on a capital `U` and alone
/// before `x`, [`OTHERS`], then `daxcase`'s words; each text once. `None` is a blank.
pub fn words() -> Vec<Option<String>> {
    let mut w: Vec<String> = more_words().into_iter().flatten().collect();
    w.push("ox".into());
    for m in MARKS {
        w.push(format!("o{m}x"));
    }
    for a in MARKS {
        for b in MARKS {
            if a != b {
                w.push(format!("o{a}{b}x"));
            }
        }
    }
    for t in TRIPLES {
        for (i, j, k) in [(0, 1, 2), (0, 2, 1), (1, 0, 2), (1, 2, 0), (2, 0, 1), (2, 1, 0)] {
            if let (Some(a), Some(b), Some(c)) = (t.get(i), t.get(j), t.get(k)) {
                w.push(format!("o{a}{b}{c}x"));
            }
        }
    }
    for m in MARKS {
        w.push(format!("U{m}x"));
    }
    for m in MARKS {
        w.push(format!("{m}x"));
    }
    w.extend(OTHERS.iter().map(|o| (*o).to_string()));
    let mut all: Vec<Option<String>> = w.into_iter().map(Some).collect();
    all.extend(case_words());
    let mut seen = std::collections::HashSet::new();
    all.retain(|x| seen.insert(x.clone()));
    all
}

/// A DAX literal of a word: its text, or `BLANK()`.
fn dax(w: &Option<String>) -> String {
    w.as_deref().map_or_else(|| "BLANK()".to_string(), lit)
}

/// Pairs of stored values whose `MIN`, `MAX`, `TOPN` and sorted `CONCATENATEX` show which order
/// each uses (DAX's `<` and the stored column's sort may differ on them).
const PROBES: &[(&str, &str)] = &[
    ("a\u{327}x", "a\u{30b}x"),
    ("a\u{34f}x", "a\u{345}x"),
    ("a\u{34f}x", "ax"),
    ("a\u{335}x", "a\u{323}x"),
    ("a\u{30a}\u{301}x", "a\u{30b}x"),
    ("e\u{302}\u{301}x", "e\u{30c}x"),
    ("ǎx", "xx"),
    ("\u{301}x", "-\u{301}x"),
    ("ếx", "e\u{335}x"),
    ("e\u{302}\u{323}x", "e\u{345}x"),
    ("o\u{301}\u{300}x", "o\u{300}\u{301}x"),
    ("Úx", "úx"),
];

/// One probe's query: `MIN`, `MAX`, `MINX`, `MAXX`, `TOPN(1)` both ways and a sorted
/// `CONCATENATEX` over the stored values `vals` (all of them when empty).
fn probe_query(vals: &[&str]) -> String {
    let filter = if vals.is_empty() {
        String::new()
    } else {
        let v: Vec<String> = vals.iter().map(|w| lit(w)).collect();
        format!(", Words[Word] IN {{{}}}", v.join(", "))
    };
    let t = format!("CALCULATETABLE(VALUES(Words[Word]){filter})");
    format!(
        "EVALUATE ROW(\"min\", CALCULATE(MIN(Words[Word]){filter}), \"max\", \
         CALCULATE(MAX(Words[Word]){filter}), \"minx\", MINX({t}, Words[Word]), \"maxx\", \
         MAXX({t}, Words[Word]), \"topasc\", CONCATENATEX(TOPN(1, {t}, Words[Word], ASC), \
         Words[Word], \"|\"), \"topdesc\", CONCATENATEX(TOPN(1, {t}, Words[Word], DESC), \
         Words[Word], \"|\"), \"cat\", CONCATENATEX({t}, Words[Word], \"|\", Words[Word], ASC))"
    )
}

/// The table constructor of the words: `{("ax", 1), ...}`.
fn words_table() -> String {
    let rows: Vec<String> = words()
        .iter()
        .zip(1..)
        .map(|(w, n)| format!("({}, {n})", dax(w)))
        .collect();
    format!("{{{}}}", rows.join(", "))
}

/// Every query: the column's values sorted both ways, the words of a table constructor sorted
/// by DAX's `<`, the whole column's `MIN` and the like, then each probe.
pub fn queries() -> Vec<String> {
    let mut q = vec![
        "EVALUATE VALUES(Words[Word])\nORDER BY Words[Word]".to_string(),
        "EVALUATE VALUES(Words[Word])\nORDER BY Words[Word] DESC".to_string(),
        format!("EVALUATE {}\nORDER BY [Value1], [Value2]", words_table()),
        probe_query(&[]),
    ];
    q.extend(PROBES.iter().map(|(a, b)| probe_query(&[a, b])));
    q
}

pub fn cmd(args: &[&str]) -> Result<(), String> {
    match args {
        [dir] => generate(dir),
        [dir, "collect", out] => collect(Path::new(dir), Path::new(out)),
        _ => Err("usage: oracle-gen daxcol DIR [collect OUT.json]".into()),
    }
}

/// The name `visual.add` gives the visual keyed `key` on the page added with key `page`.
fn visual_name(page: &str, key: &str) -> String {
    stable_name(&format!("{}/{key}", stable_name(page)))
}

fn generate(dir: &str) -> Result<(), String> {
    let d = Path::new(dir);
    std::fs::create_dir_all(d).map_err(|e| format!("{dir}: {e}"))?;
    let rows: Vec<String> = words()
        .iter()
        .zip(1..)
        .map(|(w, n)| match w {
            Some(w) => format!("{{{}, {n}}}", lit(w)),
            None => format!("{{null, {n}}}"),
        })
        .collect();
    let mut c = Cmds::default();
    c.c("model.new", json!({"name": "Col"}));
    c.c(
        "table.import",
        json!({"name": "Words", "m": format!(
            "#table(type table [Word = nullable text, N = Int64.Type], {{{}}})", rows.join(", "))}),
    );
    c.c("report.new", json!({}));
    for (page, dir) in [("Asc", "asc"), ("Desc", "desc")] {
        c.c(
            "page.add",
            json!({"display_name": page, "width": 1280, "height": 720, "key": page}),
        );
        c.c(
            "visual.add",
            json!({"page": page, "visual_type": "tableEx", "x": 20, "y": 20, "width": 500,
                   "height": 680, "fields": [{"role": "Values", "field": "Words[Word]"}],
                   "key": "words"}),
        );
        c.c(
            "visual.set_sort",
            json!({"page": page, "visual": visual_name(page, "words"), "field": "Words[Word]",
                   "direction": dir}),
        );
    }
    let pbix = d.join("col.pbix");
    c.c(
        "file.save_as",
        json!({"path": pbix.to_string_lossy(), "overwrite": true}),
    );
    write_json(&d.join("cmds.json"), &c.value(), 1)?;
    let q: Vec<Value> = queries().into_iter().map(Value::String).collect();
    write_json(&d.join("queries.json"), &Value::Array(q), 1)?;
    println!("{} words, {} queries", words().len(), queries().len());
    Ok(())
}

/// The rows of a replayed query's first result as arrays of cells, or `None` when refused.
fn rows_of(entry: &Value) -> Option<Vec<Vec<Value>>> {
    let rows = entry.get("results")?.get(0)?.get("rows")?.as_array()?;
    Some(
        rows.iter()
            .map(|r| match r {
                Value::Object(m) => m.values().cloned().collect(),
                Value::Array(a) => a.clone(),
                other => vec![other.clone()],
            })
            .collect(),
    )
}

/// The word number (1-based) of a stored value (`None`: the blank): the first word equal to it
/// up to ASCII case, as the column keeps the first spelling loaded.
fn number_of(words: &[Option<String>], v: Option<&str>) -> Result<u64, String> {
    words
        .iter()
        .position(|w| match (w.as_deref(), v) {
            (Some(w), Some(v)) => w.eq_ignore_ascii_case(v),
            (None, None) => true,
            _ => false,
        })
        .map(|i| i as u64 + 1)
        .ok_or_else(|| format!("{v:?} is not one of the words"))
}

/// The answers of `DIR/<file>` (`replay.ps1`'s output for `DIR/queries.json`), checked against
/// [`queries`].
fn answers(dir: &Path, file: &str) -> Result<Vec<Value>, String> {
    let replay = read_json(&dir.join(file))?;
    let got = replay
        .get("queries")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{file}: no queries"))?;
    let want = queries();
    if got.len() != want.len()
        || got
            .iter()
            .zip(&want)
            .any(|(g, w)| g.get("query").and_then(Value::as_str) != Some(w))
    {
        return Err(format!(
            "{file} answers other queries: run `oracle-gen daxcol DIR` again"
        ));
    }
    Ok(got.clone())
}

/// The word numbers of a column-values query's rows, in their order.
fn column_order(words: &[Option<String>], entry: &Value) -> Result<Vec<u64>, String> {
    rows_of(entry)
        .ok_or("an ORDER BY query was refused")?
        .iter()
        .map(|r| number_of(words, r.first().and_then(Value::as_str)))
        .collect()
}

/// A Desktop CSV export of one text column: its values in order (`None` for an empty field, a
/// blank; `""` is the empty text), the header dropped, a quoted field unquoted.
fn csv_column(path: &Path) -> Result<Vec<Option<String>>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut out = Vec::new();
    for line in text.split_terminator("\r\n").skip(1) {
        out.push(match line.strip_prefix('"').and_then(|l| l.strip_suffix('"')) {
            Some(q) => Some(q.replace("\"\"", "\"")),
            None if line.is_empty() => None,
            None => Some(line.to_string()),
        });
    }
    Ok(out)
}

/// The word number of an exported value: the value itself, else without the `'` Desktop puts
/// before a text starting with `=` or `-`.
fn exported_number(words: &[Option<String>], v: Option<&str>) -> Result<u64, String> {
    number_of(words, v).or_else(|e| match v.and_then(|v| v.strip_prefix('\'')) {
        Some(rest) => number_of(words, Some(rest)),
        None => Err(e),
    })
}

/// Reads the answers before and after the refresh and the two exports, and writes our record.
fn collect(dir: &Path, out: &Path) -> Result<(), String> {
    let words = words();
    let after = answers(dir, "dax.json")?;
    let stored = answers(dir, "stored.json")?;
    let at = |a: &[Value], i: usize| a.get(i).cloned().ok_or_else(|| format!("no answer {i}"));
    let dax_order: Vec<u64> = rows_of(&at(&after, 2)?)
        .ok_or("the table constructor's ORDER BY was refused")?
        .iter()
        .map(|r| r.get(1).and_then(Value::as_u64).ok_or("bad row"))
        .collect::<Result<_, _>>()?;
    let probe = |a: &[Value], i: usize| -> Result<Value, String> {
        let r = rows_of(&at(a, i)?)
            .and_then(|r| r.into_iter().next())
            .ok_or("a probe was refused")?;
        let keys = ["min", "max", "minx", "maxx", "topasc", "topdesc", "cat"];
        Ok(Value::Object(
            keys.iter().zip(r).map(|(k, v)| ((*k).to_string(), v)).collect(),
        ))
    };
    let mut probes = Vec::new();
    for (i, vals) in std::iter::once(Vec::new())
        .chain(PROBES.iter().map(|(a, b)| vec![*a, *b]))
        .enumerate()
    {
        let mut p = probe(&after, 3 + i)?;
        if let Some(m) = p.as_object_mut() {
            m.insert("values".into(), json!(vals));
        }
        probes.push(p);
    }
    let export = |f: &str| -> Result<Vec<u64>, String> {
        csv_column(&dir.join(f))?
            .iter()
            .map(|v| exported_number(&words, v.as_deref()))
            .collect()
    };
    let doc = json!({
        "source": "Power BI Desktop 2.161.732.0 (Store), 2026-12-17: a model we generated (cargo xtask oracle-gen daxcol: table Words: Word, N, the words below; pages Asc and Desc, a table visual of Words[Word] sorted by it), opened in Desktop and its table loaded again by the engine (oracles/interaction-oracle/refresh.ps1); DAX queries we wrote (queries.json) run through the public ADOMD.NET client (oracles/interaction-oracle/replay.ps1) and each visual's Export data (oracles/render-oracle/export.mjs). Values are our own record of the answers.",
        "words": words,
        "orders_note": "Word numbers (1-based; a value stored once for words equal up to ASCII case has the first one's number) in the order each answer gave them.",
        "order_by_asc": column_order(&words, &at(&after, 0)?)?,
        "order_by_desc": column_order(&words, &at(&after, 1)?)?,
        "visual_asc": export("asc.csv")?,
        "visual_desc": export("desc.csv")?,
        "dax_order_note": "EVALUATE of a table constructor of the words, ORDER BY [Value1], [Value2]: DAX's comparison, equal words by their number.",
        "dax_order": dax_order,
        "stored_note": "Before the refresh: ORDER BY Words[Word] over the sort order the file BIcraft wrote holds, read back as written.",
        "stored_order_by_asc": column_order(&words, &at(&stored, 0)?)?,
        "probes_note": "MIN, MAX, MINX, MAXX, TOPN(1) ASC and DESC and CONCATENATEX sorted ASC (separator |) over the stored values `values` (the whole column when empty).",
        "probes": probes,
    });
    write_json(out, &doc, 1)?;
    println!("wrote {}", out.display());
    Ok(())
}
