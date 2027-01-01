//! What the queries of the unseen-data bench may read in a file somebody else made: its tables,
//! relationships and columns, asked of BIcraft itself with DAX (docs/dev/benches.md, "Data nobody
//! tuned for", step `file`).
//!
//! Role: describe model (test)

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::asks::{Days, Field, Num, Reach, View};
use crate::engine_bench::{Mcp, eval_params, str_of};

/// The first result of `dax`, its rows as name and value.
fn ask(s: &mut Mcp, dax: &str) -> Result<Vec<Value>, String> {
    let v = s.command("dax.evaluate", eval_params(dax, 120_000))?.1;
    let v = v.map_err(|e| format!("{dax}: {e}"))?;
    let rows = v.pointer("/results/0/rows").and_then(Value::as_array);
    Ok(rows.cloned().unwrap_or_default())
}

struct Column {
    table: String,
    field: Field,
    kind: String,
}

/// A value of an answer as DAX writes it.
fn literal(v: &Value, kind: &str) -> Option<String> {
    match v {
        Value::String(t) if kind == "date" => {
            let n: Vec<u32> = t.split(['-', 'T', ':']).map_while(|n| n.parse().ok()).collect();
            let part = |i: usize| n.get(i).copied().unwrap_or(0);
            let day = format!("DATE({}, {}, {})", part(0), part(1), part(2));
            Some(format!("{day} + TIME({}, {}, {})", part(3), part(4), part(5)))
        }
        Value::String(t) => Some(format!("\"{}\"", t.replace('"', "\"\""))),
        Value::Bool(b) => Some(format!("{b}()").to_uppercase()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The columns of the model with what a filter needs to know of them.
fn columns(s: &mut Mcp) -> Result<Vec<Column>, String> {
    let listed = ask(
        s,
        "EVALUATE SELECTCOLUMNS(FILTER(INFO.VIEW.COLUMNS(), NOT [IsHidden]), \"t\", [Table], \"c\", [Name], \
         \"k\", [DataType])",
    )?;
    let mut all = Vec::new();
    for c in listed {
        let table = str_of(&c, "[t]").to_string();
        let name = format!(
            "'{}'[{}]",
            table.replace('\'', "''"),
            str_of(&c, "[c]").replace(']', "]]")
        );
        let kind = match str_of(&c, "[k]").to_lowercase().as_str() {
            "text" | "string" => "text",
            "date" | "datetime" | "date/time" | "time" => "date",
            "true/false" | "boolean" => "flag",
            "binary" | "variant" | "unknown" => continue,
            _ => "number",
        };
        let counted = ask(
            s,
            &format!("EVALUATE ROW(\"d\", DISTINCTCOUNTNOBLANK({name}), \"b\", COUNTBLANK({name}))"),
        )?;
        let number = |k: &str| {
            let n = counted.first().and_then(|r| r.get(k)).and_then(Value::as_u64);
            n.unwrap_or(0)
        };
        let (distinct, blanks) = (number("[d]"), number("[b]"));
        let sampled = ask(
            s,
            &format!(
                "EVALUATE SAMPLE(9, FILTER(VALUES({name}), NOT(ISBLANK({name}))), {name}) ORDER BY {name}"
            ),
        )?;
        let samples: Vec<String> = sampled
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|r| literal(r.values().next()?, kind))
            .collect();
        // two letters from inside a middle value
        let piece = samples
            .get(samples.len() / 2)
            .filter(|_| kind == "text")
            .map(|t| {
                let letters: Vec<char> = t.trim_matches('"').chars().filter(|c| *c != '"').collect();
                letters.iter().skip(letters.len() / 3).take(2).collect()
            });
        all.push(Column {
            table,
            field: Field {
                name,
                distinct: distinct.max(1),
                reach: Reach::Fact,
                ordered: matches!(kind, "date" | "number") && samples.len() > 2,
                samples,
                piece,
                blanks: blanks > 0,
                unique: false,
            },
            kind: kind.into(),
        });
    }
    Ok(all)
}

/// The view of each table that another one filters, or of the largest table when none is; the
/// facts with the most rows first.
pub fn views(s: &mut Mcp) -> Result<Vec<View>, String> {
    let columns = columns(s)?;
    let links = ask(
        s,
        "EVALUATE SELECTCOLUMNS(INFO.VIEW.RELATIONSHIPS(), \"f\", [FromTable], \"g\", [FromColumn], \"t\", \
         [ToTable], \"u\", [ToColumn], \"a\", [IsActive])",
    )?;
    let active = |l: &&Value| l.get("[a]") != Some(&Value::Bool(false));
    let mut rows: BTreeMap<&str, u64> = BTreeMap::new();
    for c in &columns {
        if !rows.contains_key(c.table.as_str()) {
            let table = format!("'{}'", c.table.replace('\'', "''"));
            let n = ask(s, &format!("EVALUATE ROW(\"n\", COUNTROWS({table}))"))?;
            let n = n.first().and_then(|r| r.get("[n]")).and_then(Value::as_u64);
            rows.insert(&c.table, n.unwrap_or(0));
        }
    }
    let from: BTreeSet<&str> = links.iter().filter(active).map(|l| str_of(l, "[f]")).collect();
    let to: BTreeSet<&str> = links.iter().filter(active).map(|l| str_of(l, "[t]")).collect();
    let mut facts: Vec<&str> = rows.keys().copied().collect();
    if from.is_empty() {
        facts.sort_by_key(|t| std::cmp::Reverse(rows.get(t)));
        facts.truncate(1);
    } else {
        facts.retain(|t| from.contains(t) && !to.contains(t));
        facts.sort_by_key(|t| std::cmp::Reverse(rows.get(t)));
    }
    Ok(facts
        .into_iter()
        .map(|f| view(f, &columns, &links, &rows))
        .collect())
}

fn view(fact: &str, columns: &[Column], links: &[Value], rows: &BTreeMap<&str, u64>) -> View {
    let count = |t: &str| rows.get(t).copied().unwrap_or(0);
    let mut near = vec![(fact.to_string(), Reach::Fact)];
    let mut at = 0;
    while let Some((t, reach)) = near.get(at).cloned() {
        at += 1;
        for l in links {
            let (f, to) = (str_of(l, "[f]"), str_of(l, "[t]"));
            let off = l.get("[a]") == Some(&Value::Bool(false));
            if f == t && !off && !near.iter().any(|(n, _)| n == to) {
                let next = if reach == Reach::Fact {
                    Reach::Near
                } else {
                    Reach::Far
                };
                near.push((to.to_string(), next));
            }
        }
    }
    let joins = |c: &Column| {
        let named = |l: &Value, t: &str, k: &str| {
            str_of(l, t) == c.table && c.field.name.ends_with(&format!("[{}]", str_of(l, k)))
        };
        links
            .iter()
            .any(|l| named(l, "[f]", "[g]") || named(l, "[t]", "[u]"))
    };
    let mut v = View {
        fact: format!("'{}'", fact.replace('\'', "''")),
        rows: count(fact),
        ..View::default()
    };
    for (table, reach) in near {
        let of_table: Vec<&Column> = columns.iter().filter(|c| c.table == table).collect();
        let n = count(&table).max(1);
        for c in &of_table {
            let mut field = c.field.clone();
            field.reach = reach;
            let own = reach == Reach::Fact;
            let number = c.kind == "number" && field.distinct > 40 && !joins(c);
            match (number, own) {
                (true, true) => v.nums.push(Num {
                    column: field.name.clone(),
                    measure: None,
                    // (not looked at: the added forms are not asked of a file somebody made)
                    real: false,
                    middle: field
                        .samples
                        .get(field.samples.len() / 2)
                        .cloned()
                        .unwrap_or_default(),
                    high: field.samples.last().cloned().unwrap_or_default(),
                }),
                (true, false) => v.prices.push(field.name),
                // more than half the rows have a value of their own
                _ if own && (joins(c) || field.distinct > n / 2) => v.ids.push(field),
                _ => {
                    if c.kind == "date" && !own && field.distinct == n && joins(c) {
                        // the column with about as many values as there are months, or years
                        let nearest = |days: u64| {
                            let others = of_table.iter().filter(|o| o.field.name != field.name);
                            let near = others.min_by_key(|o| o.field.distinct.abs_diff(n.div_ceil(days)));
                            near.map(|o| o.field.clone()).unwrap_or_else(|| field.clone())
                        };
                        v.days = Some(Days {
                            week: Field::default(),
                            month: nearest(30),
                            year: nearest(365),
                            date: field.clone(),
                            inactive: Vec::new(),
                        });
                    }
                    v.by.push(field);
                }
            }
        }
    }
    v
}
