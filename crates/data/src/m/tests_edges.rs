//! Each library function at its edges (docs/formats/data-sources.md, *Functions at their edges*): the
//! answers for null, nothing, a missing field, another type, a negative count, each optional argument and
//! an error inside, one case a line in `tests/m_edges/cases.txt`. The answers were written from each
//! function's public reference page and the language specification, never from BIcraft, and are compared
//! as text, the types of a table's columns included, so M's own equality is not trusted either.
//!
//! `BICRAFT_M_EDGES=part of a line` runs the lines so written only.

use std::fmt::Write;

use super::*;
use eval::Interp;

/// `v` as the case file writes an answer: M's literals, with a table as its type and its rows and an
/// error as `!` and its reason.
fn shown(interp: &mut Interp, v: &Value) -> String {
    let all = |interp: &mut Interp, vs: &[Value]| {
        let items: Vec<String> = vs.iter().map(|v| shown(interp, v)).collect();
        items.join(", ")
    };
    match v {
        Value::Null => "null".into(),
        Value::Logical(b) => b.to_string(),
        Value::Number(n) if n.f().is_nan() => "#nan".into(),
        Value::Number(n) if n.f().is_infinite() => {
            if n.f() > 0.0 { "#infinity" } else { "-#infinity" }.into()
        }
        Value::Number(Num::F(x)) if x.abs() >= 1e15 || (*x != 0.0 && x.abs() < 1e-6) => format!("{x:e}"),
        Value::Number(Num::F(x)) => x.to_string(),
        Value::Number(Num::D(d)) => {
            let s = d.to_text('.');
            match s.contains('.') {
                true => s.trim_end_matches('0').trim_end_matches('.').into(),
                false => s,
            }
        }
        Value::Text(t) => {
            let mut s = String::from("\"");
            for c in t.chars() {
                match c {
                    '"' => s.push_str("\"\""),
                    '\n' => s.push_str("#(lf)"),
                    '\r' => s.push_str("#(cr)"),
                    '\t' => s.push_str("#(tab)"),
                    c if c.is_control() || matches!(c, '\u{feff}' | '\u{a0}') => {
                        let _ = write!(s, "#({:04X})", u32::from(c));
                    }
                    c => s.push(c),
                }
            }
            s + "\""
        }
        Value::Binary(b) => match b.get() {
            Ok(b) => b.iter().fold(String::from("0x"), |s, b| format!("{s}{b:02X}")),
            Err(_) => "!".into(),
        },
        Value::List(l) => format!("{{{}}}", all(interp, l)),
        Value::Record(r) => {
            let fields = r.names.iter().zip(&r.values);
            let fields: Vec<_> = fields
                .map(|(n, v)| format!("{n} = {}", shown(interp, v)))
                .collect();
            format!("[{}]", fields.join(", "))
        }
        Value::Table(t) => {
            let rows: Vec<_> = t.rows.iter().map(|r| format!("{{{}}}", all(interp, r))).collect();
            format!("{} {{{}}}", type_shown(&t.ty()), rows.join(", "))
        }
        Value::Lazy(l) => match l.force(interp) {
            Ok(t) => shown(interp, &Value::Table(t)),
            Err(_) => "!".into(),
        },
        Value::Function(_) => "function".into(),
        Value::Type(t) => format!("type {}", type_shown(t)),
        Value::Error(e) => format!("!{}", e.reason),
        Value::Described(d) => shown(interp, &d.value),
        v => {
            let days = |t: i64| (t.div_euclid(TICKS_A_DAY), t.rem_euclid(TICKS_A_DAY));
            let day = |d: i64| {
                let (y, m, d) = cv::civil_from_days(d - 25_569);
                format!("{y}, {m}, {d}")
            };
            let time = |t: i64| {
                let s = (t % (60 * TICKS_A_SECOND)) as f64 / TICKS_A_SECOND as f64;
                let minutes = t / (60 * TICKS_A_SECOND);
                format!("{}, {}, {s}", minutes / 60, minutes % 60)
            };
            match v {
                Value::Date(d) => format!("#date({})", day(*d)),
                Value::DateTime(t) => format!("#datetime({}, {})", day(days(*t).0), time(days(*t).1)),
                Value::DateTimeZone(t, o) => format!(
                    "#datetimezone({}, {}, {}, {})",
                    day(days(*t).0),
                    time(days(*t).1),
                    o / 60,
                    o % 60
                ),
                Value::Time(t) => format!("#time({})", time(*t)),
                Value::Duration(t) => {
                    let sign = if *t < 0 { "-" } else { "" };
                    let (d, t) = days(t.abs());
                    format!("{sign}#duration({d}, {})", time(t))
                }
                v => format!("{v:?}"),
            }
        }
    }
}

const TICKS_A_SECOND: i64 = 10_000_000;
const TICKS_A_DAY: i64 = 86_400 * TICKS_A_SECOND;

/// A type as its expression writes it; a column of any type is its name only.
fn type_shown(t: &MType) -> String {
    let fields = |open: bool| {
        let ext = t.ext();
        let mut all: Vec<_> = t
            .fields
            .iter()
            .flat_map(|f| f.iter())
            .map(|(n, t)| {
                let optional = if ext.optional.contains(n) { "optional " } else { "" };
                match type_shown(t).as_str() {
                    "any" => format!("{optional}{n}"),
                    t => format!("{optional}{n} = {t}"),
                }
            })
            .collect();
        if open {
            all.push("...".into());
        }
        all.join(", ")
    };
    let ext = t.ext();
    let base = match t.kind {
        Kind::Table if t.fields.is_some() => format!("table [{}]", fields(false)),
        Kind::Record if t.fields.is_some() => format!("[{}]", fields(ext.open)),
        Kind::List if ext.item.is_some() => {
            format!("{{{}}}", ext.item.as_ref().map(type_shown).unwrap_or_default())
        }
        Kind::Function if ext.sig.is_some() => {
            let sig = ext.sig.as_deref();
            let params: Vec<_> = sig
                .iter()
                .flat_map(|s| &s.params)
                .map(|(n, t, o)| format!("{}{n} as {}", if *o { "optional " } else { "" }, type_shown(t)))
                .collect();
            let returns = sig.map(|s| type_shown(&s.returns)).unwrap_or_default();
            format!("function ({}) as {returns}", params.join(", "))
        }
        Kind::Number if t.facet != Facet::None => format!("{:?}.Type", t.facet),
        _ => t.name().to_string(),
    };
    if t.nullable && !matches!(t.kind, Kind::Any | Kind::Null) {
        format!("nullable {base}")
    } else {
        base
    }
}

fn answer(expr: &str) -> String {
    let opts = SourceOptions {
        clock_utc_ms: Some(3_918_371_696_789),
        clock_local_offset_minutes: Some(120),
        ..SourceOptions::default()
    };
    let expr = expr.to_string();
    let r = on_eval_thread(move || {
        let (main, shared) = parsed(&expr, &opts)?;
        let mut interp = Interp::new(&opts, shared);
        Ok(match interp.eval(&main, &None).and_then(Value::check) {
            Ok(v) => shown(&mut interp, &v),
            Err(Flow::Err(e)) => format!("!{}: {}", e.reason, e.message),
            Err(Flow::Fatal(e)) => format!("fatal: {e}"),
        })
    });
    r.unwrap_or_else(|e| format!("not run: {e}"))
}

/// Whether `got` is the answer `want`: an error may be given without its message or its reason.
fn same(got: &str, want: &str) -> bool {
    got == want
        || got.strip_prefix('!').is_some_and(|got| {
            let want = want.strip_prefix('!');
            want.is_some_and(|want| {
                want.is_empty() || got.strip_prefix(want).is_some_and(|r| r.starts_with(": "))
            })
        })
}

#[test]
fn every_function_answers_as_its_page_says_at_its_edges() {
    let file = std::env::var("BICRAFT_M_EDGES_FILE")
        .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/tests/m_edges/cases.txt").into());
    let cases = std::fs::read_to_string(file).unwrap();
    let only = std::env::var("BICRAFT_M_EDGES").unwrap_or_default();
    let (mut run, mut wrong) = (0, String::new());
    for (i, line) in cases.lines().enumerate() {
        if line.is_empty() || line.starts_with("//") || !line.contains(&only) {
            continue;
        }
        let Some((expr, want)) = line.split_once(" ==> ") else {
            panic!("line {}: no answer", i + 1);
        };
        run += 1;
        let got = answer(expr);
        if !same(&got, want) {
            let _ = writeln!(wrong, "line {}: {expr}\n  want {want}\n  got  {got}", i + 1);
        }
    }
    assert!(run > 0, "no case holds `{only}`");
    assert!(
        wrong.is_empty(),
        "{} of {run} differ\n{wrong}",
        wrong.matches("  want ").count()
    );
}
