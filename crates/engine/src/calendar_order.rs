//! The calendar order of days, months and hours written as texts.
//!
//! Role: sort column
//!
//! A model sorts a text column by its texts unless it names a column to sort by. [`ensure`] reads a
//! column's values; when every one of them is a day of the week, a month or an hour, in one of the
//! languages `bicraft_locale` knows, it gives the column its calendar order: by a number column of
//! its table that already says it, else through two hidden calculated columns: the order, and a copy
//! of the column sorted by it. (A column cannot be sorted by one calculated from it: the engine
//! refuses the circle; the copy and the order only read it, so the column itself is left as it is.)
//! Either way it changes the model, and gives back what it changed for the caller to say. It guesses nothing: one value that
//! is not recognised, or values that could be days as well as months, leave the column as it is.

use bicraft_locale::Locale;
use bicraft_model::{DataType, SemanticModel, Table};
use bicraft_report::FieldRef;
use serde_json::{Value, json};

use crate::Session;
use crate::refs::field_text;

pub(crate) const ORDERS: &[&str] = &["auto", "keep"];
pub(crate) const WEEK_STARTS: &[&str] = &["auto", "monday", "sunday", "saturday"];

/// Most values of a column looked at: twelve months, or 25 hours, in a few spellings.
const MAX_VALUES: usize = 100;
/// Most rows read for a column's values.
const MAX_ROWS: usize = 50_000_000;
/// Most number columns of a table compared with the names.
const MAX_CANDIDATES: usize = 40;

/// What a column's texts are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// 0 Sunday to 6 Saturday.
    Days,
    /// 1 to 12.
    Months,
    /// 0 to 24.
    Hours,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Days => "days of the week",
            Kind::Months => "months",
            Kind::Hours => "hours",
        }
    }
}

/// A name as it is compared: without case, spaces around it, or an abbreviation's points.
fn plain(name: &str) -> String {
    name.trim().trim_end_matches('.').to_lowercase()
}

/// The hour `text` names: `9`, `09`, `9h`, `09:00`, `9 h 00`, `9 AM`, `12 p.m.`.
fn hour(text: &str) -> Option<i64> {
    let t = text.trim().to_lowercase();
    let end = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    let (digits, rest) = t.split_at_checked(end)?;
    if digits.is_empty() || digits.len() > 2 {
        return None;
    }
    let n: i64 = digits.parse().ok()?;
    let mut rest: String = rest.chars().filter(|c| !c.is_whitespace() && *c != '.').collect();
    let half = ["am", "pm"].into_iter().find(|h| rest.ends_with(h));
    if half.is_some() {
        rest.truncate(rest.len().saturating_sub(2));
    }
    if !matches!(rest.as_str(), "" | "h" | "h00" | ":00" | ":00:00") {
        return None;
    }
    match half {
        None => (0..=24).contains(&n).then_some(n),
        Some(h) => (1..=12)
            .contains(&n)
            .then_some(n % 12 + if h == "pm" { 12 } else { 0 }),
    }
}

/// The place of every one of `texts` in the names of `l`, days (0 Sunday) or months (1 to 12).
fn in_locale(texts: &[String], l: &Locale, kind: Kind) -> Option<Vec<i64>> {
    let (n, v) = (l.names(), l.vb_names());
    let lists: Vec<&[&str]> = match kind {
        Kind::Days => vec![n.days, n.days_abbr, v.days, v.days_abbr],
        Kind::Months => vec![
            n.months,
            n.months_genitive,
            n.months_abbr,
            n.months_abbr_genitive,
            v.months,
            v.months_genitive,
            v.months_abbr,
            v.months_abbr_genitive,
        ],
        Kind::Hours => return None,
    };
    let first = i64::from(kind == Kind::Months);
    let place = |t: &String| {
        let t = plain(t);
        let mut found = lists.iter().filter_map(|names| {
            let i = names.iter().position(|x| !x.is_empty() && plain(x) == t)?;
            i64::try_from(i).ok()?.checked_add(first)
        });
        let one = found.next()?;
        // an abbreviation two names share says neither
        found.all(|x| x == one).then_some(one)
    };
    texts.iter().map(place).collect()
}

/// What `texts` are, and the place of each; `None` when they are not all days, all months or all
/// hours, or could be two of these. The model's `culture` is asked first, then every other.
pub(crate) fn recognise(texts: &[String], culture: Option<&str>) -> Option<(Kind, Vec<i64>)> {
    if texts.len() < 2 || texts.len() > MAX_VALUES {
        return None;
    }
    if let Some(hours) = texts.iter().map(|t| hour(t)).collect::<Option<Vec<i64>>>() {
        return Some((Kind::Hours, hours));
    }
    let own = culture.and_then(Locale::find);
    for l in own.into_iter().chain(Locale::all()) {
        let days = in_locale(texts, l, Kind::Days);
        let months = in_locale(texts, l, Kind::Months);
        match (days, months) {
            (Some(d), None) => return Some((Kind::Days, d)),
            (None, Some(m)) => return Some((Kind::Months, m)),
            (Some(_), Some(_)) => return None,
            (None, None) => {}
        }
    }
    None
}

/// The rank of place `x`: the days from `first` (0 Sunday), the months and hours as they are.
fn rank(kind: Kind, x: i64, first: i64) -> i64 {
    match kind {
        Kind::Days => (x - first).rem_euclid(7) + 1,
        Kind::Months | Kind::Hours => x,
    }
}

fn quoted(t: &str) -> String {
    format!("\"{}\"", t.replace('"', "\"\""))
}

fn reference(table: &str, column: &str) -> String {
    format!("'{}'[{}]", table.replace('\'', "''"), column.replace(']', "]]"))
}

/// A visible or hidden number column of `t` that gives each of `texts` its one number, in calendar
/// order: from 1 or 0, the week from any day (the model's own first day), hours as themselves.
fn number_column(
    s: &Session,
    t: &Table,
    column: &str,
    texts: &[String],
    kind: Kind,
    places: &[i64],
) -> Option<String> {
    let numbers: Vec<&str> = t
        .columns
        .iter()
        .filter(|c| !c.is_row_number() && !c.name.eq_ignore_ascii_case(column))
        .filter(|c| {
            matches!(
                c.data_type,
                DataType::Int64 | DataType::Double | DataType::Decimal
            )
        })
        // one that is itself sorted by another says nothing of its own
        .filter(|c| c.sort_by_column.is_none())
        .map(|c| c.name.as_str())
        .take(MAX_CANDIDATES)
        .collect();
    if numbers.is_empty() {
        return None;
    }
    let key = reference(&t.name, column);
    let mut query = format!("EVALUATE SELECTCOLUMNS(VALUES({key}), \"k\", {key}");
    for (i, n) in numbers.iter().enumerate() {
        let n = reference(&t.name, n);
        query.push_str(&format!(
            ", \"a{i}\", CALCULATE(MIN({n})), \"b{i}\", CALCULATE(MAX({n}))"
        ));
    }
    query.push(')');
    let d = crate::preview::dax_evaluate(s, &json!({"query": query, "max_rows": 1000})).ok()?;
    let rows = d.pointer("/results/0/rows").and_then(Value::as_array)?;
    let of = |text: &str, name: &str| {
        rows.iter()
            .find(|r| r.get("[k]").and_then(Value::as_str) == Some(text))
            .and_then(|r| r.get(name))
            .and_then(Value::as_f64)
    };
    let says = |i: usize| {
        let mut shift: Option<i64> = None;
        for (text, place) in texts.iter().zip(places) {
            let (Some(a), Some(b)) = (of(text, &format!("[a{i}]")), of(text, &format!("[b{i}]"))) else {
                return false;
            };
            if a != b || a.fract() != 0.0 || !(0.0..=24.0).contains(&a) {
                return false;
            }
            let x = a as i64;
            let by = match kind {
                Kind::Days if x <= 7 => (x - place).rem_euclid(7),
                Kind::Months if x <= 12 => x - place,
                Kind::Hours => x - place,
                _ => return false,
            };
            if *shift.get_or_insert(by) != by {
                return false;
            }
        }
        // a week numbered 0 to 6 or 1 to 7 has no two days of one number; the others keep theirs
        match kind {
            Kind::Days => {
                let has = |n: f64| texts.iter().any(|t| of(t, &format!("[a{i}]")) == Some(n));
                !(has(0.0) && has(7.0))
            }
            Kind::Months => matches!(shift, Some(-1 | 0)),
            Kind::Hours => shift == Some(0),
        }
    };
    (0..numbers.len())
        .find(|i| says(*i))
        .and_then(|i| numbers.get(i))
        .map(|n| (*n).to_string())
}

/// A column name of `t` not taken: `Day order`, `Day order 2`…
fn free_name(m: &SemanticModel, t: &Table, base: &str) -> String {
    let taken = |n: &str| {
        t.columns.iter().any(|c| c.name.eq_ignore_ascii_case(n))
            || m.tables
                .iter()
                .any(|t| t.measures.iter().any(|x| x.name.eq_ignore_ascii_case(n)))
    };
    std::iter::once(base.to_string())
        .chain((2..1000).map(|i| format!("{base} {i}")))
        .find(|n| !taken(n))
        .unwrap_or_else(|| base.to_string())
}

/// The order given to a column.
pub(crate) struct Ordered {
    /// The column to show in place of the one asked, when it is not that one.
    pub shown: Option<FieldRef>,
    /// What was changed in the model, to say; `None` when a grid before this one had changed it.
    pub change: Option<Value>,
}

/// A copy of `'table'[column]` made by [`ensure`] before: a calculated column that is only that
/// column, sorted by one with `expression` (any, when `None`).
fn made_before(t: &Table, column: &str, expression: Option<&str>) -> Option<String> {
    let copy = reference(&t.name, column);
    let same = |c: &bicraft_model::Column, e: &str| c.expression.as_deref().is_some_and(|x| x.trim() == e);
    t.columns
        .iter()
        .filter(|c| same(c, &copy))
        .find(|c| {
            let by = c.sort_by_column.as_deref();
            by.is_some_and(|by| {
                expression.is_none_or(|e| {
                    t.columns
                        .iter()
                        .any(|o| o.name.eq_ignore_ascii_case(by) && same(o, e))
                })
            })
        })
        .map(|c| c.name.clone())
}

/// Gives column `f` its calendar order when its texts have one and the model does not say it.
/// `first`: the week's first day (0 Sunday), else the one of the model's culture. `None` when
/// nothing had to be done; `Err` when the order is known but could not be set, the model then as
/// it was.
pub(crate) fn ensure(s: &mut Session, f: &FieldRef, first: Option<i64>) -> Result<Option<Ordered>, String> {
    let FieldRef::Column { table, column } = f else {
        return Ok(None);
    };
    let Some(m) = s.model.as_ref() else {
        return Ok(None);
    };
    let Some(t) = m.table(table) else { return Ok(None) };
    let Some(c) = t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(column)) else {
        return Ok(None);
    };
    if c.data_type != DataType::String || c.sort_by_column.is_some() {
        return Ok(None);
    }
    // values that cannot be read are not recognised
    let Ok(Some(values)) = crate::preview::distinct_values(s, table, column, MAX_ROWS) else {
        return Ok(None);
    };
    // in the order the texts have now; a blank stays first
    let texts: Vec<String> = values
        .iter()
        .filter_map(Value::as_str)
        .filter(|t| !t.trim().is_empty())
        .map(str::to_string)
        .collect();
    let Some((kind, places)) = recognise(&texts, m.culture.as_deref()) else {
        return Ok(None);
    };
    let day = first.unwrap_or_else(|| {
        let l = m
            .culture
            .as_deref()
            .and_then(Locale::find)
            .unwrap_or(Locale::en_us());
        i64::from(l.first_day)
    });
    let ranks: Vec<i64> = places.iter().map(|x| rank(kind, *x, day)).collect();
    if ranks.is_sorted() {
        return Ok(None);
    }
    let (table, column) = (t.name.clone(), c.name.clone());
    let sort = |name: &str, by: &str| json!({"table": table, "name": name, "sort_by_column": by});
    // the table's own numbers, unless another first day is asked of the week
    if (first.is_none() || kind != Kind::Days)
        && let Some(by) = number_column(s, t, &column, &texts, kind, &places)
        // (one calculated from the column is refused)
        && crate::model_props::column_set(s, &sort(&column, &by)).is_ok()
    {
        let message = format!(
            "{} is now sorted by {by}, a column of its table ({} in calendar order)",
            field_text(f),
            kind.name()
        );
        return Ok(Some(Ordered {
            shown: None,
            change: Some(json!({"column": field_text(f), "recognised": kind.name(),
                                "sort_by_column": by, "added": [], "message": message})),
        }));
    }
    let m = crate::commands::model(s)?;
    let t = m.table(&table).ok_or("internal: the table is gone")?;
    let cases: Vec<String> = texts
        .iter()
        .zip(&ranks)
        .map(|(t, r)| format!("{}, {r}", quoted(t)))
        .collect();
    let expression = format!("SWITCH({}, {})", reference(&table, &column), cases.join(", "));
    let field = |column: String| FieldRef::Column {
        table: table.clone(),
        column,
    };
    if let Some(name) = made_before(t, &column, first.map(|_| expression.as_str())) {
        return Ok(Some(Ordered {
            shown: Some(field(name)),
            change: None,
        }));
    }
    let by = free_name(m, t, &format!("{column} order"));
    let copy = free_name(m, t, &format!("{column} in order"));
    let mut added: Vec<&str> = Vec::new();
    let made = (|| {
        for (name, ty, e) in [
            (&by, "int64", expression.clone()),
            (&copy, "string", reference(&table, &column)),
        ] {
            crate::model_props::column_add(
                s,
                &json!({"table": table, "name": name, "data_type": ty, "expression": e, "hidden": true,
                        "summarize_by": "none"}),
            )?;
            added.push(name);
        }
        crate::model_props::column_set(s, &sort(&copy, &by))
    })();
    if let Err(e) = made {
        // nothing is left of an order that could not be set
        for name in added.iter().rev() {
            crate::model_props::column_remove(s, &json!({"table": table, "name": name}))?;
        }
        return Err(e);
    }
    let message = format!(
        "two hidden calculated columns were added to {table}: {by}, and {copy}, which the grid shows for {} \
         ({} in calendar order)",
        field_text(f),
        kind.name()
    );
    Ok(Some(Ordered {
        shown: Some(field(copy.clone())),
        change: Some(
            json!({"column": field_text(f), "recognised": kind.name(), "sort_by_column": by,
                            "added": [by, copy], "expression": expression, "message": message}),
        ),
    }))
}

#[cfg(test)]
#[path = "calendar_order_tests.rs"]
mod tests;
