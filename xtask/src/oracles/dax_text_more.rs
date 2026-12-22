//! `oracle-gen daxmore`: the DAX text cases left after `daxcase` (G53): the order of accents no
//! letter carries together (each combining mark after the same letters, against the precomposed
//! letters and against each other), several marks on one letter, accents on different letters of
//! one text, tuples on the left of `IN`, variables computed from columns compared with a column,
//! and which `VALUES` arguments the engine takes.
//! Role: create model (oracle)
//!
//! ```text
//! cargo xtask oracle-gen daxmore DIR          -> DIR/cmds.json, DIR/queries.json
//! bicraft-cli run --file DIR/cmds.json        -> DIR/more.pbix (tables Words: Word, N; Pairs: A, B, N)
//! launch.ps1 -File DIR/more.pbix; replay.ps1 -Port P -Queries DIR/queries.json -Out DIR/dax.json
//! cargo xtask oracle-gen daxmore DIR collect OUT.json
//!                                             -> our record of the answers (the test data file)
//! ```
//! What the engine answered is in docs/formats/export-data.md ("DAX comparisons of text").

use std::path::Path;

use serde_json::{Value, json};

use super::dax_text_case::{collect_record, lit, order_queries};
use super::{Cmds, write_json};

/// Combining marks (U+0300 to U+036F) put after each base letter of [`BASES`]: the accents of the
/// precomposed letters, then marks no precomposed Latin-1 or Latin Extended-A letter carries.
pub(super) const MARKS: &[char] = &[
    '\u{301}', '\u{300}', '\u{307}', '\u{302}', '\u{308}', '\u{30c}', '\u{306}', '\u{304}', '\u{303}',
    '\u{30a}', '\u{328}', '\u{30b}', '\u{327}', '\u{335}', '\u{338}', '\u{323}', '\u{324}', '\u{325}',
    '\u{326}', '\u{32d}', '\u{331}', '\u{309}', '\u{31b}', '\u{30f}', '\u{311}', '\u{330}', '\u{342}',
    '\u{345}', '\u{34f}',
];

/// The letters the marks follow.
const BASES: &[&str] = &["a", "c", "e"];

/// Precomposed letters of the same bases, among them letters outside Latin-1 and Latin
/// Extended-A (`ǎ`, `ȧ`, `ạ`, `ȩ`, `ẽ`, `ḉ`).
const PRECOMPOSED: &[&str] = &[
    "á", "à", "â", "ä", "ã", "å", "ā", "ă", "ą", "ǎ", "ȧ", "ạ", "ả", "ȁ", "ȃ", "ḁ", "ç", "ć", "ĉ", "ċ", "č",
    "ḉ", "é", "è", "ê", "ë", "ē", "ĕ", "ė", "ę", "ě", "ȩ", "ẽ", "ẹ", "ẻ", "ȅ", "ȇ", "ḙ", "ḛ",
];

/// Several marks on one letter, in both orders, against the precomposed letters; capitals with
/// a combining mark; accents on two letters of one text; a mark after no letter.
const OTHERS: &[&str] = &[
    "a\u{301}\u{327}x",
    "a\u{327}\u{301}x",
    "ǻx",
    "a\u{30a}\u{301}x",
    "å\u{301}x",
    "ệx",
    "e\u{323}\u{302}x",
    "e\u{302}\u{323}x",
    "ê\u{323}x",
    "ếx",
    "e\u{302}\u{301}x",
    "e\u{301}\u{302}x",
    "c\u{327}\u{301}x",
    "ç\u{301}x",
    "A\u{30a}x",
    "C\u{327}x",
    "E\u{301}x",
    "ca",
    "cá",
    "ça",
    "çá",
    "cå",
    "çå",
    "ćå",
    "ća",
    "čå",
    "ćá",
    "ca\u{327}",
    "c\u{30a}a",
    "\u{301}x",
    "x\u{301}",
    "x",
    "xx",
    "1\u{301}x",
    "-\u{301}x",
];

/// The words compared pairwise: each base with no mark and with each mark, the precomposed
/// letters and [`OTHERS`], each base word before the same tail `x`.
pub fn words() -> Vec<Option<String>> {
    let mut w = Vec::new();
    for b in BASES {
        w.push(Some(format!("{b}x")));
        for m in MARKS {
            w.push(Some(format!("{b}{m}x")));
        }
    }
    w.extend(PRECOMPOSED.iter().map(|p| Some(format!("{p}x"))));
    w.extend(OTHERS.iter().map(|o| Some((*o).to_string())));
    w
}

/// The rows of table `Pairs` (`A`, `B`; `N` is the position): two columns whose texts differ by
/// ASCII case, by case outside ASCII, by an accent and by a ligature.
const PAIRS: &[(&str, &str)] = &[
    ("x", "Y"),
    ("X", "y"),
    ("x", "y"),
    ("é", "Y"),
    ("e", "Y"),
    ("ω", "Ж"),
    ("Ω", "ж"),
    ("straße", "Y"),
    ("strasse", "y"),
    ("e\u{301}", "y"),
];

/// Probes of `(Pairs[A], Pairs[B]) IN {(a, b)}`.
const TUPLES: &[(&str, &str)] = &[
    ("x", "Y"),
    ("X", "y"),
    ("X", "Y"),
    ("É", "y"),
    ("e", "y"),
    ("Ω", "Ж"),
    ("ω", "ж"),
    ("STRASSE", "Y"),
    ("STRAßE", "y"),
    ("e\u{301}", "Y"),
];

/// The `N`s of a table's rows, sorted, as one text.
fn ns(t: &str) -> String {
    format!("CONCATENATEX({t}, Pairs[N], \",\", Pairs[N], ASC)")
}

/// The words' `N`s of a filtered `Words`, sorted, as one text.
fn wns(t: &str) -> String {
    format!("CONCATENATEX({t}, Words[N], \",\", Words[N], ASC)")
}

/// The `VALUES` forms (and `DISTINCT`, `ALL` and `ALLNOBLANKROW` of the same arguments, to
/// compare), each as a query.
fn values_queries() -> Vec<String> {
    let mut q = Vec::new();
    for arg in [
        "Pairs",
        "'Pairs'",
        "Pairs[A]",
        "FILTER(Pairs, Pairs[N] <= 2)",
        "ALL(Pairs)",
        "ALL(Pairs[A])",
        "SUMMARIZE(Pairs, Pairs[A])",
        "VALUES(Pairs[A])",
        "DISTINCT(Pairs[A])",
        "CALCULATETABLE(Pairs)",
        "TOPN(1, Pairs, Pairs[N])",
        "{1, 2, 2}",
        "SELECTCOLUMNS(Pairs, \"A\", Pairs[A])",
        "Pairs[A] & \"\"",
    ] {
        for f in ["VALUES", "DISTINCT", "ALL", "ALLNOBLANKROW"] {
            q.push(format!("EVALUATE {f}({arg})"));
        }
    }
    q.push("EVALUATE VAR t = FILTER(Pairs, Pairs[N] <= 2) RETURN VALUES(t)".into());
    q.push("EVALUATE VAR t = Pairs RETURN VALUES(t)".into());
    q.push("EVALUATE ROW(\"n\", COUNTROWS(VALUES(FILTER(Pairs, Pairs[N] <= 2))))".into());
    q.push(
        "DEFINE MEASURE Pairs[m] = COUNTROWS(VALUES(FILTER(Pairs, Pairs[N] <= 2)))\nEVALUATE ROW(\"m\", [m])"
            .into(),
    );
    q.push("DEFINE MEASURE Pairs[m] = COUNTROWS(VALUES(Pairs))\nEVALUATE ROW(\"m\", [m])".into());
    q.push("DEFINE TABLE T2 = FILTER(Pairs, Pairs[N] <= 2)\nEVALUATE VALUES(T2)".into());
    q
}

/// The small queries whose rows are recorded as they come.
pub fn case_queries() -> Vec<String> {
    let mut q = values_queries();
    // a stored column against a decomposed or precomposed constant
    for (pre, dec) in [
        ("éx", "e\u{301}x"),
        ("åx", "a\u{30a}x"),
        ("çx", "c\u{327}x"),
        ("Éx", "E\u{301}x"),
    ] {
        let (p, d) = (lit(pre), lit(dec));
        q.push(format!(
            "EVALUATE ROW(\"pre\", {}, \"dec\", {}, \"in\", {}, \"calc\", {}, \"treatas\", {}, \
             \"lookup\", LOOKUPVALUE(Words[N], Words[Word], {d}, -1), \"contains\", \
             CONTAINS(Words, Words[Word], {d}), \"computed\", {}, \"intersect\", \
             CONCATENATEX(INTERSECT(VALUES(Words[Word]), {{{d}}}), Words[Word], \"|\"))",
            wns(&format!("FILTER(Words, Words[Word] = {p})")),
            wns(&format!("FILTER(Words, Words[Word] = {d})")),
            wns(&format!("FILTER(Words, Words[Word] IN {{{d}}})")),
            wns(&format!("CALCULATETABLE(Words, Words[Word] = {d})")),
            wns(&format!("CALCULATETABLE(Words, TREATAS({{{d}}}, Words[Word]))")),
            wns(&format!("FILTER(Words, Words[Word] & \"\" = {d})")),
        ));
    }
    q.push("EVALUATE ROW(\"distinct\", COUNTROWS(VALUES(Words[Word])), \"rows\", COUNTROWS(Words))".into());
    q.push(
        "EVALUATE SELECTCOLUMNS({1, 2, 3, 4}, \"W\", SWITCH([Value], 1, \"e\u{301}x\", 2, \"éx\", 3, \
         \"Éx\", \"E\u{301}x\"))"
            .into(),
    );
    q.push(
        "EVALUATE DISTINCT(SELECTCOLUMNS({1, 2, 3, 4}, \"W\", SWITCH([Value], 1, \"e\u{301}x\", 2, \
         \"éx\", 3, \"Éx\", \"E\u{301}x\")))"
            .into(),
    );
    q.push("EVALUATE VALUES(Words[Word])\nORDER BY Words[Word]".into());
    // tuples on the left of IN
    q.push("EVALUATE Pairs\nORDER BY Pairs[N]".into());
    for (a, b) in TUPLES {
        let (a, b) = (lit(a), lit(b));
        q.push(format!(
            "EVALUATE ROW(\"filter\", {}, \"calc\", {}, \"upper\", {}, \"treatas\", {}, \
             \"contains\", CONTAINS(Pairs, Pairs[A], {a}, Pairs[B], {b}), \"insummarize\", \
             ({a}, {b}) IN SUMMARIZE(Pairs, Pairs[A], Pairs[B]), \"const\", ({a}, {b}) IN \
             {{(\"x\", \"y\")}}, \"single\", {})",
            ns(&format!("FILTER(Pairs, (Pairs[A], Pairs[B]) IN {{({a}, {b})}})")),
            ns(&format!(
                "CALCULATETABLE(Pairs, (Pairs[A], Pairs[B]) IN {{({a}, {b})}})"
            )),
            ns(&format!(
                "FILTER(Pairs, (UPPER(Pairs[A]), Pairs[B]) IN {{({a}, {b})}})"
            )),
            ns(&format!(
                "CALCULATETABLE(Pairs, TREATAS({{({a}, {b})}}, Pairs[A], Pairs[B]))"
            )),
            ns(&format!("FILTER(Pairs, Pairs[A] IN {{{a}}})")),
        ));
    }
    q.push(format!(
        "EVALUATE ADDCOLUMNS(SELECTCOLUMNS({{1, 2}}, \"p\", SWITCH([Value], 1, \"X\", \"Ω\"), \"q\", \
         SWITCH([Value], 1, \"y\", \"Ж\")), \"in\", {})",
        ns("FILTER(Pairs, (Pairs[A], Pairs[B]) IN {([p], [q])})"),
    ));
    q.push(
        "EVALUATE ROW(\"t1\", (\"x\", \"Y\") IN {(\"X\", \"y\")}, \"t2\", (\"ω\", \"Ж\") IN {(\"Ω\", \"ж\")}, \
         \"t3\", (\"é\", \"y\") IN {(\"e\", \"y\")}, \"t4\", (\"straße\", \"y\") IN {(\"STRASSE\", \"Y\")}, \
         \"t5\", (\"e\u{301}\", \"y\") IN {(\"É\", \"Y\")})"
            .into(),
    );
    // variables computed from columns, compared with a column
    let v6 = "MAXX(FILTER(Pairs, Pairs[N] = 6), Pairs[A])";
    q.push(format!(
        "EVALUATE ROW(\"rowupper\", {}, \"rowconcat\", {}, \"maxvar\", VAR v = MAXX(FILTER(Pairs, \
         Pairs[N] = 7), Pairs[A]) RETURN {}, \"uppervar\", VAR v = UPPER({v6}) RETURN {}, \
         \"calcvar\", VAR v = UPPER({v6}) RETURN {}, \"invar\", VAR v = UPPER({v6}) RETURN {}, \
         \"lookupvar\", VAR v = UPPER({v6}) RETURN LOOKUPVALUE(Pairs[N], Pairs[A], v, -1), \
         \"containsvar\", VAR v = UPPER({v6}) RETURN CONTAINS(Pairs, Pairs[A], v), \"constupper\", \
         VAR v = UPPER(\"ω\") RETURN {}, \"asciivar\", VAR v = UPPER(MAXX(FILTER(Pairs, Pairs[N] = 1), \
         Pairs[A])) RETURN {}, \"ssvar\", VAR v = UPPER(MAXX(FILTER(Pairs, Pairs[N] = 9), Pairs[A])) \
         RETURN {})",
        ns("FILTER(Pairs, VAR v = UPPER(Pairs[A]) RETURN Pairs[A] = v)"),
        ns("FILTER(Pairs, VAR v = Pairs[A] & \"\" RETURN Pairs[A] = v)"),
        ns("FILTER(Pairs, Pairs[A] = v)"),
        ns("FILTER(Pairs, Pairs[A] = v)"),
        ns("CALCULATETABLE(Pairs, Pairs[A] = v)"),
        ns("FILTER(Pairs, Pairs[A] IN {v})"),
        ns("FILTER(Pairs, Pairs[A] = v)"),
        ns("FILTER(Pairs, Pairs[A] = v)"),
        ns("FILTER(Pairs, Pairs[A] = v)"),
    ));
    q.push(
        "EVALUATE ADDCOLUMNS(Pairs, \"same\", VAR v = UPPER(Pairs[A]) RETURN COUNTROWS(FILTER(ALL(Pairs), \
         Pairs[A] = v)), \"calc\", VAR v = UPPER(Pairs[A]) RETURN COUNTROWS(CALCULATETABLE(Pairs, \
         ALL(Pairs), Pairs[A] = v)))\nORDER BY Pairs[N]"
            .into(),
    );
    q
}

/// Every query: pairwise `<` and `=` over [`words`], `ORDER BY` both ways, then [`case_queries`].
pub fn queries() -> Vec<String> {
    let mut q = order_queries(&words(), &[]);
    q.extend(case_queries());
    q
}

pub fn cmd(args: &[&str]) -> Result<(), String> {
    match args {
        [dir] => generate(dir),
        [dir, "collect", out] => collect(Path::new(dir), Path::new(out)),
        _ => Err("usage: oracle-gen daxmore DIR [collect OUT.json]".into()),
    }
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
    let pairs: Vec<String> = PAIRS
        .iter()
        .zip(1..)
        .map(|((a, b), n)| format!("{{{}, {}, {n}}}", lit(a), lit(b)))
        .collect();
    let mut c = Cmds::default();
    c.c("model.new", json!({"name": "More"}));
    c.c(
        "table.import",
        json!({"name": "Words", "m": format!(
            "#table(type table [Word = nullable text, N = Int64.Type], {{{}}})", rows.join(", "))}),
    );
    c.c(
        "table.import",
        json!({"name": "Pairs", "m": format!(
            "#table(type table [A = text, B = text, N = Int64.Type], {{{}}})", pairs.join(", "))}),
    );
    c.c("report.new", json!({}));
    let pbix = d.join("more.pbix");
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

fn collect(dir: &Path, out: &Path) -> Result<(), String> {
    let source = "Power BI Desktop 2.161.732.0 (Store), 2026-12-17: DAX queries we wrote (cargo xtask oracle-gen daxmore, queries.json) run on the engine of a model we generated (tables Words: Word, N, the words below stored; Pairs: A, B, N), through the public ADOMD.NET client (oracles/interaction-oracle/replay.ps1). Values are our own record of the answers.";
    let mut doc = collect_record(
        dir,
        source,
        &words(),
        &[],
        &case_queries(),
        "dax.json answers other queries: run `oracle-gen daxmore DIR` again",
    )?;
    if let Some(m) = doc.as_object_mut() {
        m.insert(
            "pairs_note".into(),
            json!("The rows of table Pairs (A, B); N is the row's number."),
        );
        m.insert("pairs".into(), json!(PAIRS));
    }
    write_json(out, &doc, 1)?;
    println!("wrote {}", out.display());
    Ok(())
}
