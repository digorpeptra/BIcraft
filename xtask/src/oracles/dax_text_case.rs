//! `oracle-gen daxcase`: the DAX text comparisons left after `fluentchecks` (G53): the order of
//! the other accents (ring, cedilla, tilde, caron, ogonek, double acute, stroke, macron, breve,
//! dot), Greek and Cyrillic case pairs, the spelling of texts a DAX function computes, and
//! `INTERSECT`, `EXCEPT`, `IN`, `CONTAINS`, `LOOKUPVALUE`, filters by value and `TOPN`'s ties over
//! texts equal up to ASCII case and texts differing only by case outside ASCII.
//! Role: create model (oracle)
//!
//! ```text
//! cargo xtask oracle-gen daxcase DIR          -> DIR/cmds.json, DIR/queries.json
//! bicraft-cli run --file DIR/cmds.json        -> DIR/case.pbix (table Words: Word, N)
//! launch.ps1 -File DIR/case.pbix; replay.ps1 -Port P -Queries DIR/queries.json -Out DIR/dax.json
//! cargo xtask oracle-gen daxcase DIR collect OUT.json
//!                                             -> our record of the answers (the test data file)
//! ```
//! What the engine answered is in docs/formats/export-data.md ("DAX comparisons of text").

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use super::fluent2_checks::query_words;
use super::{Cmds, read_json, write_json};

/// One letter with each accent BIcraft's collation names, before the same tail `x`, so that only
/// the accent tells them apart.
const ACCENTS: &[&str] = &[
    "a", "á", "à", "â", "ä", "ã", "å", "ā", "ă", "ą", "c", "ć", "ĉ", "ċ", "č", "ç", "e", "é", "è", "ê", "ë",
    "ē", "ĕ", "ė", "ę", "ě", "o", "ó", "ò", "ô", "ö", "õ", "ø", "ō", "ŏ", "ő", "u", "ú", "ù", "û", "ü", "ũ",
    "ū", "ŭ", "ů", "ű", "ų", "n", "ń", "ņ", "ň", "ñ", "s", "ś", "ŝ", "ş", "š", "z", "ź", "ż", "ž", "l", "ĺ",
    "ļ", "ľ", "ł", "d", "ď", "đ", "i", "í", "ì", "î", "ï", "ĩ", "ī", "ı", "t", "ť", "ţ", "r", "ŕ", "ř", "g",
    "ğ", "ģ", "y", "ý", "ÿ",
];

/// Greek and Cyrillic case pairs (final sigma, tonos, `ё`, `й`, Ukrainian letters), a decomposed
/// accent next to its precomposed letter, and `İ`.
const SCRIPTS: &[&str] = &[
    "σ",
    "Σ",
    "ς",
    "σοφία",
    "ΣΟΦΊΑ",
    "σοφια",
    "Σοφία",
    "ά",
    "Ά",
    "α",
    "ёж",
    "ЁЖ",
    "Ёж",
    "еж",
    "йод",
    "ЙОД",
    "иод",
    "ї",
    "Ї",
    "і",
    "І",
    "ґ",
    "Ґ",
    "e\u{301}x",
    "E\u{301}x",
    "İx",
];

/// The texts of the queries: `fluentchecks`' 118, then each accent word, its capital, and
/// [`SCRIPTS`]. `None` is a blank.
pub fn words() -> Vec<Option<String>> {
    let mut w: Vec<Option<String>> = query_words().into_iter().map(|w| w.map(str::to_string)).collect();
    for a in ACCENTS {
        w.push(Some(format!("{a}x")));
    }
    for a in ACCENTS {
        let mut up = a.chars().flat_map(char::to_uppercase);
        if let (Some(u), None) = (up.next(), up.next()) {
            w.push(Some(format!("{u}x")));
        }
    }
    w.extend(SCRIPTS.iter().map(|s| Some((*s).to_string())));
    w
}

/// A DAX string literal.
pub(super) fn lit(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// The table constructor of `words`: `{("apple", 1), ...}` (`Value1`, `Value2`).
fn words_table(words: &[Option<String>]) -> String {
    let rows: Vec<String> = words
        .iter()
        .zip(1..)
        .map(|(w, n)| match w {
            Some(w) => format!("({}, {n})", lit(w)),
            None => format!("(BLANK(), {n})"),
        })
        .collect();
    format!("{{{}}}", rows.join(", "))
}

/// Small sets whose `MINX`, `MAXX` and sorted concatenation show the order of the new accents.
fn tie_sets() -> Vec<Vec<String>> {
    let group = |from: &str, to: &str| -> Vec<String> {
        let i = ACCENTS.iter().position(|a| *a == from).unwrap_or(0);
        let j = ACCENTS.iter().position(|a| *a == to).unwrap_or(0);
        ACCENTS
            .get(i..=j)
            .unwrap_or_default()
            .iter()
            .rev()
            .map(|a| format!("{a}x"))
            .collect()
    };
    let mut sets = vec![
        group("a", "ą"),
        group("c", "ç"),
        group("e", "ě"),
        group("o", "ő"),
        group("u", "ų"),
        group("n", "ñ"),
        group("s", "š"),
        group("z", "ž"),
        group("l", "ł"),
        group("d", "đ"),
        group("i", "ı"),
    ];
    for s in [
        &["Σ", "σ", "ς"][..],
        &["ΣΟΦΊΑ", "σοφία", "Σοφία", "σοφια"],
        &["ЁЖ", "ёж", "еж"],
        &["e\u{301}x", "éx", "ex"],
    ] {
        sets.push(s.iter().map(|w| (*w).to_string()).collect());
    }
    sets
}

/// Texts computed in a query with their spellings kept by `SWITCH` (a constructor would already
/// write `Apple` as `apple`): equal up to ASCII case, and equal up to case outside ASCII.
const W6: &str = "SELECTCOLUMNS({1, 2, 3, 4, 5, 6}, \"W\", SWITCH([Value], 1, \"apple\", 2, \"Apple\", \
                  3, \"Ω\", 4, \"ω\", 5, \"жук\", \"ЖУК\"))";

/// Probes compared with the stored column `Words[Word]`: equal to a stored text up to ASCII
/// case, up to case outside ASCII, or both, a ligature, and stored texts themselves.
const PROBES: &[&str] = &[
    "apple", "APPLE", "ñANDU", "Ñandu", "ÑANDU", "École", "ÉCOLE", "Ωmega", "ΩMEGA", "ωmega", "жуК", "Æble",
    "ǅ", "STRAßE", "áX", "ÁX", "Ãx", "σ", "ς", "ЁЖ",
];

/// The small queries whose rows are recorded as they come (`cases`).
pub fn case_queries() -> Vec<String> {
    let w = W6;
    let mut q: Vec<String> = Vec::new();
    // spellings of computed texts, kept or made one
    q.push(format!("EVALUATE {w}"));
    for t in [
        format!("DISTINCT({w})"),
        format!("VALUES({w})"),
        format!("SUMMARIZE({w}, [W])"),
        format!("GROUPBY({w}, [W])"),
        format!("INTERSECT({w}, {{\"ω\", \"APPLE\"}})"),
        format!("EXCEPT({w}, {{\"ω\", \"APPLE\"}})"),
        format!("INTERSECT({{\"ω\", \"APPLE\"}}, {w})"),
        format!("EXCEPT({{\"ω\", \"APPLE\"}}, {w})"),
        format!("FILTER({w}, [W] IN {{\"ω\"}})"),
        format!("FILTER({w}, [W] IN {{\"APPLE\"}})"),
        format!("FILTER({w}, [W] = \"жуК\")"),
        format!("FILTER({w}, [W] == \"жуК\")"),
        format!("TOPN(1, {w}, [W], ASC)"),
        format!("TOPN(1, {w}, [W], DESC)"),
        format!("TOPN(3, {w}, [W], ASC)"),
    ] {
        q.push(format!("EVALUATE {t}"));
    }
    q.push(format!("EVALUATE {w}\nORDER BY [W]"));
    q.push(format!(
        "EVALUATE ROW(\"c1\", CONTAINS({w}, [W], \"Ω\"), \"c2\", CONTAINS({w}, [W], \"ЖуК\"), \
         \"c3\", CONTAINS({w}, [W], \"APPLE\"), \"r1\", CONTAINSROW({w}, \"ω\"), \"i1\", \"ω\" IN {{\"Ω\"}}, \
         \"i2\", \"apple\" IN {{\"APPLE\"}}, \"i3\", \"ЖуК\" IN {w})"
    ));
    q.push(
        "EVALUATE TOPN(1, SELECTCOLUMNS({1, 2, 3}, \"W\", SWITCH([Value], 1, \"ω\", 2, \"Ω\", \"ωa\")), [W], ASC)"
            .into(),
    );
    q.push(
        "EVALUATE TOPN(1, SELECTCOLUMNS({1, 2, 3}, \"W\", SWITCH([Value], 1, \"b\", 2, \"B\", \"c\")), [W], ASC)"
            .into(),
    );
    // UPPER in a query: spellings of a column that mixes computed and copied texts
    let mixed =
        "SELECTCOLUMNS({1, 2, 3}, \"x\", SWITCH([Value], 1, \"apple\", 2, UPPER(\"apple\"), \"Apple\"))";
    q.push(format!("EVALUATE {mixed}"));
    q.push(format!("EVALUATE DISTINCT({mixed})"));
    q.push("EVALUATE SELECTCOLUMNS({\"apple\", \"Banana\", \"ω\"}, \"x\", UPPER([Value]))".into());
    q.push(
        "EVALUATE ADDCOLUMNS(FILTER(Words, Words[N] <= 3), \"u\", UPPER(Words[Word]), \"x\", \
         IF(Words[N] = 2, UPPER(Words[Word]), Words[Word]))\nORDER BY Words[N]"
            .into(),
    );
    q.push(
        "EVALUATE DISTINCT(SELECTCOLUMNS(FILTER(Words, Words[N] <= 3), \"x\", IF(Words[N] = 2, \
         UPPER(Words[Word]), Words[Word])))"
            .into(),
    );
    q.push(
        "EVALUATE DISTINCT(SELECTCOLUMNS(FILTER(Words, Words[N] <= 3), \"x\", IF(Words[N] = 1, \
         UPPER(Words[Word]), Words[Word])))"
            .into(),
    );
    q.push("EVALUATE UNION({\"apple\"}, {\"APPLE\"}, {\"Ω\"}, {\"ω\"})".into());
    q.push("EVALUATE DISTINCT(UNION({\"apple\"}, {\"APPLE\"}, {\"Ω\"}, {\"ω\"}))".into());
    q.push("EVALUATE VALUES(Words[Word])\nORDER BY Words[Word]".into());
    // the stored column against each probe
    for p in PROBES {
        let p = lit(p);
        let ns = |t: &str| format!("CONCATENATEX({t}, Words[N], \",\", Words[N], ASC)");
        q.push(format!(
            "EVALUATE ROW(\"filter\", {}, \"strict\", {}, \"calc\", {}, \"in\", {}, \"calcin\", {}, \
             \"treatas\", {}, \"contains\", CONTAINS(Words, Words[Word], {p}), \"containsrow\", \
             CONTAINSROW(VALUES(Words[Word]), {p}), \"invalues\", {p} IN VALUES(Words[Word]), \
             \"lookup\", LOOKUPVALUE(Words[N], Words[Word], {p}, -1), \"intersect\", \
             CONCATENATEX(INTERSECT(VALUES(Words[Word]), {{{p}}}), Words[Word], \"|\"), \
             \"intersect2\", CONCATENATEX(INTERSECT({{{p}}}, VALUES(Words[Word])), [Value], \"|\"), \
             \"except\", COUNTROWS(EXCEPT({{{p}}}, VALUES(Words[Word]))))",
            ns(&format!("FILTER(Words, Words[Word] = {p})")),
            ns(&format!("FILTER(Words, Words[Word] == {p})")),
            ns(&format!("CALCULATETABLE(Words, Words[Word] = {p})")),
            ns(&format!("FILTER(Words, Words[Word] IN {{{p}}})")),
            ns(&format!("CALCULATETABLE(Words, Words[Word] IN {{{p}}})")),
            ns(&format!("CALCULATETABLE(Words, TREATAS({{{p}}}, Words[Word]))")),
        ));
    }
    // where the stored column's identity stops: a range, a row context, computed texts, a value
    // that is not a constant (asked after the first run, on the same engine)
    q.push("EVALUATE ROW(\"range\", CONCATENATEX(FILTER(Words, Words[Word] >= \"ωmega\" && Words[Word] <= \"ωmega\"), Words[N], \",\", Words[N], ASC), \"rowctx\", CONCATENATEX(FILTER(ADDCOLUMNS(Words, \"m\", IF(Words[Word] = \"ωmega\", 1)), [m] = 1), Words[N], \",\", Words[N], ASC), \"upper\", CONCATENATEX(FILTER(Words, UPPER(Words[Word]) = \"ΩMEGA\"), Words[N], \",\", Words[N], ASC), \"concat\", CONCATENATEX(FILTER(Words, Words[Word] & \"\" = \"ωmega\"), Words[N], \",\", Words[N], ASC), \"values\", CONCATENATEX(FILTER(VALUES(Words[Word]), Words[Word] = \"ωmega\"), Words[Word], \"|\"), \"all\", CONCATENATEX(FILTER(ALL(Words[Word]), [Word] = \"ωmega\"), [Word], \"|\"), \"sel\", CALCULATE(IF(SELECTEDVALUE(Words[Word]) = \"ωmega\", 1, 0), Words[N] = 68), \"minx\", CONCATENATEX(FILTER(Words, MINX(FILTER(Words, Words[N] = 68), Words[Word]) = Words[Word]), Words[N], \",\", Words[N], ASC), \"countx\", COUNTROWS(FILTER(Words, Words[Word] = \"σ\" || Words[N] < 0)), \"var\", VAR p = \"ωmega\" RETURN CONCATENATEX(FILTER(Words, Words[Word] = p), Words[N], \",\", Words[N], ASC))".into());
    q.push("EVALUATE ROW(\"lt\", COUNTROWS(FILTER(Words, Words[Word] < \"b\")), \"ltcalc\", COUNTROWS(CALCULATETABLE(Words, Words[Word] < \"b\")), \"ltconst\", COUNTROWS(FILTER(SELECTCOLUMNS(Words, \"w\", Words[Word] & \"\"), [w] < \"b\")), \"dec\", CONCATENATEX(FILTER(Words, Words[Word] = \"éx\"), Words[N], \",\", Words[N], ASC), \"decsel\", CONCATENATEX(FILTER(Words, Words[Word] & \"\" = \"éx\"), Words[N], \",\", Words[N], ASC))".into());
    q.push("EVALUATE SELECTCOLUMNS(FILTER(Words, Words[N] >= 66 && Words[N] <= 69), \"w\", Words[Word] & \"\", \"n\", Words[N])\nORDER BY [n]".into());
    q.push("EVALUATE ADDCOLUMNS(SELECTCOLUMNS({1, 2}, \"W\", SWITCH([Value], 1, \"Ωmega\", \"ωmega\")), \"hit\", CONCATENATEX(FILTER(Words, Words[Word] = [W]), Words[N], \",\", Words[N], ASC), \"look\", LOOKUPVALUE(Words[N], Words[Word], [W], -1))".into());
    q.push("EVALUATE ROW(\"ne\", COUNTROWS(FILTER(Words, Words[Word] <> \"ωmega\")), \"nec\", COUNTROWS(CALCULATETABLE(Words, Words[Word] <> \"ωmega\")), \"fold\", CONCATENATEX(FILTER(Words, Words[Word] = \"ЖуК\" & \"\"), Words[N], \",\", Words[N], ASC), \"infold\", CONCATENATEX(FILTER(Words, Words[Word] IN {\"ЖуК\" & \"\"}), Words[N], \",\", Words[N], ASC), \"total\", COUNTROWS(Words))".into());
    q.push("EVALUATE ADDCOLUMNS(SELECTCOLUMNS({1}, \"W\", \"ЖуК\"), \"in\", CONCATENATEX(FILTER(Words, Words[Word] IN {[W]}), Words[N], \",\", Words[N], ASC), \"contains\", CONTAINS(Words, Words[Word], [W]), \"treatas\", CONCATENATEX(CALCULATETABLE(Words, TREATAS({[W]}, Words[Word])), Words[N], \",\", Words[N], ASC), \"invalues\", [W] IN VALUES(Words[Word]), \"containsrow\", CONTAINSROW(VALUES(Words[Word]), [W]), \"intersect\", COUNTROWS(INTERSECT(VALUES(Words[Word]), {[W]})), \"lookup\", LOOKUPVALUE(Words[N], Words[Word], [W], -1))".into());
    q
}

/// Every query: pairwise `<` and `=` over [`words`], `ORDER BY` both ways, the tie sets, then
/// [`case_queries`].
pub fn queries() -> Vec<String> {
    let mut q = order_queries(&words(), &tie_sets());
    q.extend(case_queries());
    q
}

/// Pairwise `<` and `=` over `words`, `ORDER BY` both ways, then `MINX`, `MAXX` and sorted
/// `CONCATENATEX` over each tie set.
pub(super) fn order_queries(words: &[Option<String>], ties: &[Vec<String>]) -> Vec<String> {
    let t = words_table(words);
    let pairs = |cond: &str| {
        format!(
            "EVALUATE\nVAR T = {t}\nVAR A = SELECTCOLUMNS(T, \"A\", [Value1], \"NA\", [Value2])\n\
             VAR B = SELECTCOLUMNS(T, \"B\", [Value1], \"NB\", [Value2])\n\
             RETURN SELECTCOLUMNS(FILTER(CROSSJOIN(A, B), {cond}), \"NA\", [NA], \"NB\", [NB])"
        )
    };
    let mut q = vec![
        pairs("[A] < [B]"),
        pairs("[A] = [B] && [NA] <> [NB]"),
        format!("EVALUATE {t}\nORDER BY [Value1], [Value2]"),
        format!("EVALUATE {t}\nORDER BY [Value1] DESC, [Value2]"),
    ];
    for set in ties {
        let s: Vec<String> = set.iter().map(|w| format!("({})", lit(w))).collect();
        let s = format!("{{{}}}", s.join(", "));
        q.push(format!(
            "EVALUATE ROW(\"min\", MINX({s}, [Value]), \"max\", MAXX({s}, [Value]), \"asc\", \
             CONCATENATEX({s}, [Value], \"|\", [Value], ASC), \"desc\", CONCATENATEX({s}, [Value], \
             \"|\", [Value], DESC))"
        ));
    }
    q
}

pub fn cmd(args: &[&str]) -> Result<(), String> {
    match args {
        [dir] => generate(dir),
        [dir, "collect", out] => collect(Path::new(dir), Path::new(out)),
        _ => Err("usage: oracle-gen daxcase DIR [collect OUT.json]".into()),
    }
}

fn generate(dir: &str) -> Result<(), String> {
    let d = Path::new(dir);
    std::fs::create_dir_all(d).map_err(|e| format!("{dir}: {e}"))?;
    let rows: Vec<String> = words()
        .iter()
        .zip(1..)
        .map(|(w, n)| match w {
            Some(w) => format!("{{\"{}\", {n}}}", w.replace('"', "\"\"")),
            None => format!("{{null, {n}}}"),
        })
        .collect();
    let mut c = Cmds::default();
    c.c("model.new", json!({"name": "Case"}));
    c.c(
        "table.import",
        json!({"name": "Words", "m": format!(
            "#table(type table [Word = nullable text, N = Int64.Type], {{{}}})", rows.join(", "))}),
    );
    c.c("report.new", json!({}));
    let pbix = d.join("case.pbix");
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

/// A replayed query's rows as arrays of cells (`replay.ps1` writes them as objects keyed by
/// column name, in column order), or `None` for a refused query.
fn rows_of(entry: &Value) -> Option<Vec<Value>> {
    let set = entry.get("results")?.get(0)?;
    let rows = set.get("rows")?.as_array()?;
    Some(
        rows.iter()
            .map(|r| match r {
                Value::Object(m) => Value::Array(m.values().cloned().collect()),
                other => other.clone(),
            })
            .collect(),
    )
}

/// The numbers of a pairwise query's rows: `(NA, NB)`.
fn pairs_of(entry: &Value) -> Result<Vec<(u64, u64)>, String> {
    let rows = rows_of(entry).ok_or("a pairwise query was refused")?;
    rows.iter()
        .map(|r| {
            let n = |i: usize| r.get(i).and_then(Value::as_u64).ok_or("bad pair row");
            Ok((n(0)?, n(1)?))
        })
        .collect()
}

/// Reads `DIR/dax.json` (`replay.ps1`'s output for `DIR/queries.json`) and writes our record:
/// the words in groups (ascending under `<`, equal under `=` within a group), `ORDER BY` both
/// ways, the tie sets and the rows of the small queries.
fn collect(dir: &Path, out: &Path) -> Result<(), String> {
    let source = "Power BI Desktop 2.161.732.0 (Store), 2026-12-17: DAX queries we wrote (cargo xtask oracle-gen daxcase, queries.json) run on the engine of a model we generated (table Words: Word, N; the words below, stored), through the public ADOMD.NET client (oracles/interaction-oracle/replay.ps1). Values are our own record of the answers.";
    let doc = collect_record(
        dir,
        source,
        &words(),
        &tie_sets(),
        &case_queries(),
        "dax.json answers other queries: run `oracle-gen daxcase DIR` again",
    )?;
    write_json(out, &doc, 1)?;
    println!("wrote {}", out.display());
    Ok(())
}

/// The record of `DIR/dax.json`, the answers to [`order_queries`] of `words` and `ties` followed
/// by `cases`: the words in groups, `ORDER BY` both ways, the tie sets and the cases' rows.
pub(super) fn collect_record(
    dir: &Path,
    source: &str,
    words: &[Option<String>],
    sets: &[Vec<String>],
    cases: &[String],
    stale: &str,
) -> Result<Value, String> {
    let replay = read_json(&dir.join("dax.json"))?;
    let got = replay
        .get("queries")
        .and_then(Value::as_array)
        .ok_or("dax.json: no queries")?;
    let mut want = order_queries(words, sets);
    want.extend(cases.iter().cloned());
    if got.len() != want.len() {
        return Err(format!("{} answers for {} queries", got.len(), want.len()));
    }
    for (g, w) in got.iter().zip(&want) {
        if g.get("query").and_then(Value::as_str) != Some(w.as_str()) {
            return Err(stale.into());
        }
    }
    let at = |i: usize| got.get(i).ok_or_else(|| format!("no answer {i}"));
    let n = words.len() as u64;
    let lt = pairs_of(at(0)?)?;
    let eq = pairs_of(at(1)?)?;
    // below[a]: how many words are less than a; words equal under `=` share it
    let mut below: BTreeMap<u64, u64> = (1..=n).map(|i| (i, 0)).collect();
    for (_, b) in &lt {
        if let Some(c) = below.get_mut(b) {
            *c += 1;
        }
    }
    let mut groups: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (w, c) in &below {
        groups.entry(*c).or_default().push(*w);
    }
    let group_of: BTreeMap<u64, u64> = below.clone();
    for (a, b) in &eq {
        if group_of.get(a) != group_of.get(b) {
            return Err(format!("words {a} and {b} are equal but not in one group"));
        }
    }
    let eq_count: usize = groups.values().map(|g| g.len() * g.len().saturating_sub(1)).sum();
    if eq_count != eq.len() {
        return Err(format!(
            "{} equal pairs, {eq_count} from the groups: `<` and `=` disagree",
            eq.len()
        ));
    }
    let order = |e: &Value| -> Result<Vec<Value>, String> {
        let rows = rows_of(e).ok_or("an ORDER BY query was refused")?;
        Ok(rows
            .iter()
            .map(|r| r.get(1).cloned().unwrap_or(Value::Null))
            .collect())
    };
    let mut ties = Vec::new();
    for (i, set) in sets.iter().enumerate() {
        let r = rows_of(at(4 + i)?)
            .and_then(|r| r.into_iter().next())
            .ok_or("a tie query was refused")?;
        let cell = |k: usize| r.get(k).cloned().unwrap_or(Value::Null);
        ties.push(json!({"set": set, "min": cell(0), "max": cell(1), "asc": cell(2), "desc": cell(3)}));
    }
    let cases: Vec<Value> = cases
        .iter()
        .zip(got.iter().skip(4 + sets.len()))
        .map(|(q, e)| match rows_of(e) {
            Some(rows) => json!({"query": q, "rows": rows}),
            None => json!({"query": q, "error": true}),
        })
        .collect();
    Ok(json!({
        "source": source,
        "words": words,
        "groups_note": "The words' numbers (1-based) in ascending order under DAX `<`; the numbers in one group are equal under `=`.",
        "groups": groups.into_values().collect::<Vec<_>>(),
        "order_by_asc": order(at(2)?)?,
        "order_by_desc": order(at(3)?)?,
        "ties_note": "MINX, MAXX and CONCATENATEX ... ASC / DESC (separator |) over each set, as written in the query.",
        "ties": ties,
        "cases_note": "Each query as run, and the rows the engine returned (cells in column order); `error` when it refused the query.",
        "cases": cases,
    }))
}
