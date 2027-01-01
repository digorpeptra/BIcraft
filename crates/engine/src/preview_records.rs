//! The filter context of See records (`visual.records`, [`crate::see_records`]): the report's,
//! the page's and the visual's filters and the page's slicers ([`super::filters::collect`]) as
//! DAX filter arguments of the records query, so the rows are those the visual summarizes.
//!
//! - A column condition over one table becomes `FILTER(ALL(<its columns>), <condition>)`.
//! - A condition over columns of several tables (a hierarchy slicer's tuples, an `Or` across
//!   tables) becomes `FILTER(<the records' table>, <condition>)`, the other tables' columns read
//!   through `RELATED`, when each of those tables is on the one side of a chain of active
//!   relationships from the records' table.
//! - A top N filter becomes `CALCULATETABLE(TOPN(n, VALUES(<column>), <by>, DESC|ASC), <the
//!   column conditions>)`, the top N computed under the other filters as the evaluator does.
//! - A condition on a measure or an aggregation keeps or drops the visual's points: it becomes
//!   `CALCULATETABLE(FILTER(<the visual's grouping columns>, <condition>), <the column
//!   conditions>)` (`VALUES` of one grouping column, else `SUMMARIZE` of the records' table by
//!   them), so the rows are those of the points the filter keeps, the measure computed under the
//!   other filters as the visual computes it. Grouping columns of tables `RELATED` cannot reach
//!   from the records' table (no relationship, the many side) are crossed with the others
//!   (`CROSSJOIN` of their `VALUES`), as the visual crosses them.
//!   In a matrix with columns the points are the groups of its rows, and a measure it does not show is worked out over
//!   their cells with a value; in a combo with a legend, those where its columns have a value (`preview_untotalled.rs`).
//! - On a visual without grouping columns (a card), the condition is a check of the visual's one
//!   value (`checks`, computed under the column conditions by [`crate::see_records`]): when it
//!   fails the card shows blank and has no records.
//!
//! A conjunction that cannot be applied whole (a measure condition `&&` a condition on a column
//! the visual does not group by, a condition over several tables `RELATED` cannot reach) is
//! applied as its conjuncts, each on its own ([`split_conjunctions`]).
//!
//! A measure condition that also reads columns the visual does not group by, under `||` or
//! `NOT` (its parts cannot be separated), is tested per underlying row ([`row_measure_arg`]):
//! `FILTER(SUMMARIZE(<the records' table>, <the reached grouping columns>, <those columns>),
//! <condition>)`, the columns read from the row and the measure computed for the row's point
//! (`CALCULATE(<measure>, REMOVEFILTERS(<those columns>), <their own filters>)`). Of the columns that the
//! records' table does not reach, the point is kept when some of their values meet the condition; those the visual is grouped
//! by have one value, that of the point clicked.
//!
//! A condition over several tables some of which `RELATED` cannot reach, under `||` or `NOT`, is
//! applied as the evaluator applies it ([`projection_args`], `preview_eval_cross.rs`): each
//! table filtered by the condition's part over the columns it reaches.
//!
//! What cannot be applied is named in `not_applied`, the condition written out after the reason.

use bicraft_daxlang::{column_ref, quote_table, text_literal};
use bicraft_model::NameCase;
use bicraft_model::SemanticModel;
use bicraft_report::{FieldRef, Page, Report, Visual};

use super::filters::{CmpOp, Cond, Item, Operand, TextOp, TopN, Val, collect};

/// Most values written into one condition (a larger `In` list is not applied).
const MAX_VALUES: usize = 10_000;
/// Longest chain of relationships `RELATED` follows from the records' table.
const MAX_HOPS: usize = 8;

/// What the records are: the table whose rows they are and the visual's grouping columns.
pub(crate) struct RecordScope<'a> {
    /// The records' table (the model's name).
    pub fact: &'a str,
    /// The visual's grouping columns, `(table, column)`.
    pub groups: &'a [(String, String)],
    pub model: &'a SemanticModel,
    /// What the point clicked says of each of these columns, as a filter argument: a condition on a measure is then that
    /// point's, where the column does not filter the records' rows. Empty: the whole visual.
    pub clicked: &'a [((String, String), String)],
}

/// The DAX filter arguments of a visual's filters.
#[derive(Debug, Default)]
pub(crate) struct RecordFilters {
    /// Filter arguments for `CALCULATETABLE`.
    pub args: Vec<String>,
    /// What was not applied, and why.
    pub not_applied: Vec<String>,
    /// Conditions (DAX booleans) the value of a visual without grouping columns must meet:
    /// when one fails, the visual shows blank and has no records.
    pub checks: Vec<String>,
}

/// A DAX literal; `None` for a blank.
fn literal(v: &Val) -> Option<String> {
    Some(match v {
        Val::Null => return None,
        Val::Num(x) if x.is_finite() => format!("{x}"),
        Val::Whole(n) => n.to_string(),
        Val::Num(_) => return None,
        Val::Text(t) => text_literal(t),
        Val::Bool(b) => if *b { "TRUE()" } else { "FALSE()" }.to_string(),
        Val::Date(d) => return super::filters::date_dax(*d),
    })
}

/// The column of an operand (`None` for a measure or an aggregation).
fn col(o: &Operand) -> Option<(&str, &str)> {
    match o {
        Operand::Col { table, column } => Some((table, column)),
        _ => None,
    }
}

/// `left = value`, a blank as `ISBLANK(left)`.
fn equals(left: &str, v: &Val) -> String {
    match literal(v) {
        Some(l) => format!("{left} = {l}"),
        None => format!("ISBLANK({left})"),
    }
}

/// How a condition's operands are written in DAX.
type OperandDax<'a> = &'a dyn Fn(&Operand) -> Result<String, String>;

/// A column operand as its column reference; a measure or an aggregation is refused.
fn plain(o: &Operand) -> Result<String, String> {
    col(o)
        .map(|(t, c)| column_ref(t, c))
        .ok_or_else(|| "a condition on a measure or an aggregation".to_string())
}

/// A condition as a DAX boolean expression over its columns.
#[cfg(test)]
fn expr(c: &Cond, depth: usize) -> Result<String, String> {
    expr_with(c, depth, &plain)
}

/// A condition as a DAX boolean expression, its operands written by `left`.
fn expr_with(c: &Cond, depth: usize, left: OperandDax<'_>) -> Result<String, String> {
    if depth > 32 {
        return Err("a condition nests too deeply".into());
    }
    Ok(match c {
        Cond::In { exprs, rows } => {
            if rows.len() > MAX_VALUES {
                return Err(format!("a list of more than {MAX_VALUES} values"));
            }
            let cols: Vec<String> = exprs.iter().map(left).collect::<Result<_, _>>()?;
            if rows.is_empty() {
                return Ok("FALSE()".into());
            }
            if let [one] = cols.as_slice() {
                let mut vals = Vec::new();
                let mut blank = false;
                for r in rows {
                    match r.first().and_then(literal) {
                        Some(l) => vals.push(l),
                        None => blank = true,
                    }
                }
                let mut parts = Vec::new();
                if !vals.is_empty() {
                    parts.push(format!("{one} IN {{{}}}", vals.join(", ")));
                }
                if blank {
                    parts.push(format!("ISBLANK({one})"));
                }
                parts.join(" || ")
            } else {
                rows.iter()
                    .map(|r| {
                        let ands: Vec<String> = cols.iter().zip(r).map(|(c, v)| equals(c, v)).collect();
                        format!("({})", ands.join(" && "))
                    })
                    .collect::<Vec<_>>()
                    .join(" || ")
            }
        }
        Cond::Cmp { op, left: l, right } => {
            let l = left(l)?;
            match (op, literal(right)) {
                (CmpOp::Eq, _) => equals(&l, right),
                (_, None) => return Err("a comparison with a blank".into()),
                (op, Some(r)) => {
                    let sym = match op {
                        CmpOp::Gt => ">",
                        CmpOp::Ge => ">=",
                        CmpOp::Lt => "<",
                        CmpOp::Le => "<=",
                        CmpOp::Eq => "=",
                    };
                    format!("{l} {sym} {r}")
                }
            }
        }
        Cond::Text { op, left: l, right } => {
            let l = left(l)?;
            let n = right.chars().count();
            match op {
                TextOp::Contains => format!("CONTAINSSTRING({l}, {})", text_literal(right)),
                TextOp::StartsWith => format!("LEFT({l}, {n}) = {}", text_literal(right)),
                TextOp::EndsWith => format!("RIGHT({l}, {n}) = {}", text_literal(right)),
            }
        }
        Cond::Not(x) => format!("NOT({})", expr_with(x, depth + 1, left)?),
        Cond::And(a, b) => format!(
            "({}) && ({})",
            expr_with(a, depth + 1, left)?,
            expr_with(b, depth + 1, left)?
        ),
        Cond::Or(a, b) => format!(
            "({}) || ({})",
            expr_with(a, depth + 1, left)?,
            expr_with(b, depth + 1, left)?
        ),
    })
}

/// Whether `to` is on the one side of a chain of active relationships from `from` (so
/// `RELATED` reads its columns from a row of `from`).
pub(crate) fn reaches(model: &SemanticModel, from: &str, to: &str) -> bool {
    let is = |c: &Option<String>, k: &str| c.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(k));
    let mut seen: Vec<&str> = vec![from];
    let mut frontier: Vec<&str> = vec![from];
    for _ in 0..MAX_HOPS {
        let mut next = Vec::new();
        for t in &frontier {
            let regular =
                |r: &&bicraft_model::Relationship| r.is_active && !crate::storage_mode::is_limited(model, r);
            for r in model.relationships.iter().filter(regular) {
                // the many (from) side reads the one (to) side; a one-to-one both ways
                let step = if r.from_table.same_name(t) && !is(&r.to_cardinality, "many") {
                    Some(r.to_table.as_str())
                } else if r.to_table.same_name(t)
                    && is(&r.from_cardinality, "one")
                    && !is(&r.to_cardinality, "many")
                {
                    Some(r.from_table.as_str())
                } else {
                    None
                };
                if let Some(n) = step
                    && !seen.iter().any(|x| x.eq_ignore_ascii_case(n))
                {
                    if n.same_name(to) {
                        return true;
                    }
                    seen.push(n);
                    next.push(n);
                }
            }
        }
        if next.is_empty() {
            return false;
        }
        frontier = next;
    }
    false
}

/// Whether a filter on table `from` reaches the rows of `to` by the active relationships, as the model
/// says they filter: from the one side to the many one, and back where they filter both ways.
fn filters(model: &SemanticModel, from: &str, to: &str) -> bool {
    let is = |c: &Option<String>, k: &str| c.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(k));
    let mut met: Vec<&str> = vec![from];
    let mut i = 0usize;
    while let Some(t) = met.get(i).copied() {
        i = i.saturating_add(1);
        for r in model.relationships.iter().filter(|r| r.is_active) {
            let both = is(&r.cross_filtering_behavior, "bothDirections")
                || is(&r.from_cardinality, "one") && !is(&r.to_cardinality, "many");
            let next = if r.to_table.same_name(t) {
                r.from_table.as_str()
            } else if both && r.from_table.same_name(t) {
                r.to_table.as_str()
            } else {
                continue;
            };
            if next.eq_ignore_ascii_case(to) {
                return true;
            }
            if !met.iter().any(|x| x.eq_ignore_ascii_case(next)) {
                met.push(next);
            }
        }
    }
    false
}

/// A list of members holding texts, or all but them, as the filter table `TREATAS` makes of them, where `=` and `IN` would take
/// `é` for `É`: beside a constant, a column of a DirectQuery table and one read through `RELATED` compare by DAX's `=`, and
/// a filter's list as the column keeps its texts apart. `None`: another condition, or one those say as well.
fn members_arg(c: &Cond, cols: &[(&str, &str)], model: &SemanticModel) -> Option<String> {
    let (list, but) = match c {
        Cond::Not(x) => (x.as_ref(), true),
        x => (x, false),
    };
    let Cond::In { exprs, rows } = list else {
        return None;
    };
    let texts = lists_texts(list);
    let (first, _) = cols.first()?;
    let several = cols.iter().any(|(t, _)| !t.eq_ignore_ascii_case(first));
    let live = cols.iter().any(|(t, _)| is_live(model, t));
    if !texts || rows.len() > MAX_VALUES || !(several || live) || (several && but) {
        return None;
    }
    let columns: Vec<String> = exprs.iter().map(plain).collect::<Result<_, _>>().ok()?;
    let columns = columns.join(", ");
    let kept = format!("TREATAS({{{}}}, {columns})", members(rows)?);
    Some(match but {
        true => format!("EXCEPT(ALL({columns}), {kept})"),
        false => kept,
    })
}

/// Whether a list of texts is among the parts of `c`.
fn lists_texts(c: &Cond) -> bool {
    match c {
        Cond::In { rows, .. } => rows.iter().flatten().any(|v| matches!(v, Val::Text(_))),
        Cond::Not(x) => lists_texts(x),
        Cond::And(a, b) | Cond::Or(a, b) => lists_texts(a) || lists_texts(b),
        Cond::Cmp { .. } | Cond::Text { .. } => false,
    }
}

/// The rows of `base`, a table of distinct combinations of the condition's columns, that a condition holding a list of
/// texts keeps, each list taken as [`members_arg`] takes one: its parts are tables, brought together as it says. `crossed`:
/// the columns of `base`, when it is every combination of their values and not those of the rows of a table. `None`:
/// no list of texts, or one too long.
pub(super) fn members_among(
    c: &Cond,
    base: &str,
    crossed: Option<&[String]>,
    depth: usize,
) -> Option<String> {
    if depth > 32 || !lists_texts(c) {
        return None;
    }
    let part = |x: &Cond| match lists_texts(x) {
        true => members_among(x, base, crossed, depth.saturating_add(1)),
        false => Some(format!("FILTER({base}, {})", expr_with(x, 0, &plain).ok()?)),
    };
    Some(match c {
        Cond::In { exprs, rows } => {
            let columns: Vec<String> = exprs.iter().map(plain).collect::<Result<_, _>>().ok()?;
            let listed = format!("TREATAS({{{}}}, {})", members(rows)?, columns.join(", "));
            match crossed {
                None => format!("CALCULATETABLE({base}, {listed})"),
                Some(all) if all == columns => listed,
                // (in the order of `base`: tables are brought together by the place of their columns)
                Some(all) => {
                    let others = all.iter().filter(|c| !columns.contains(c));
                    let others: String = others.map(|c| format!(", ALL({c})")).collect();
                    let table = if others.is_empty() {
                        listed
                    } else {
                        format!("CROSSJOIN({listed}{others})")
                    };
                    format!("SELECTCOLUMNS({table}, {})", all.join(", "))
                }
            }
        }
        Cond::Not(x) => format!("EXCEPT({base}, {})", part(x)?),
        Cond::And(a, b) => format!("INTERSECT({}, {})", part(a)?, part(b)?),
        Cond::Or(a, b) => format!("DISTINCT(UNION({}, {}))", part(a)?, part(b)?),
        Cond::Cmp { .. } | Cond::Text { .. } => return None,
    })
}

/// The rows of a list as those of a table constructor.
fn members(rows: &[Vec<Val>]) -> Option<String> {
    if rows.len() > MAX_VALUES {
        return None;
    }
    let value = |v: &Val| match v {
        Val::Null => Some("BLANK()".to_string()),
        v => literal(v),
    };
    let row = |r: &Vec<Val>| {
        let r: Vec<String> = r.iter().map(value).collect::<Option<_>>()?;
        Some(match r.as_slice() {
            [one] => one.clone(),
            many => format!("({})", many.join(", ")),
        })
    };
    Some(rows.iter().map(row).collect::<Option<Vec<_>>>()?.join(", "))
}

/// The list of values `c` as a filter table; `None`: another condition, or too long a list.
pub(super) fn listed(c: &Cond) -> Option<String> {
    let Cond::In { exprs, rows } = c else { return None };
    let columns: Vec<String> = exprs.iter().map(plain).collect::<Result<_, _>>().ok()?;
    Some(format!("TREATAS({{{}}}, {})", members(rows)?, columns.join(", ")))
}

/// Whether table `t` is read live from its source.
pub(crate) fn is_live(model: &SemanticModel, t: &str) -> bool {
    let table = model.tables.iter().find(|x| x.name.same_name(t));
    table.is_some_and(|x| crate::storage_mode::is_direct_query(model, x))
}

/// A column condition as a filter argument (`scope`: the records, for a condition over several
/// tables).
pub(super) fn cond_arg(c: &Cond, scope: Option<&RecordScope<'_>>) -> Result<String, String> {
    let ops = c.operands();
    let mut cols: Vec<(&str, &str)> = Vec::new();
    for o in &ops {
        let Some(tc) = col(o) else {
            return Err("a condition on a measure or an aggregation".into());
        };
        if !cols.contains(&tc) {
            cols.push(tc);
        }
    }
    let Some((table, _)) = cols.first() else {
        return Err("a condition without a column".into());
    };
    if cols.iter().any(|(t, _)| !t.eq_ignore_ascii_case(table)) {
        // over several tables: the records' rows that meet it, the others through RELATED
        let Some(sc) = scope else {
            return Err("a condition over columns of several tables".into());
        };
        if cols
            .iter()
            .any(|(t, _)| !t.eq_ignore_ascii_case(sc.fact) && !reaches(sc.model, sc.fact, t))
        {
            return projection_args(c, &cols, sc);
        }
        let base = || {
            let cols: Vec<String> = cols.iter().map(|(t, c)| column_ref(t, c)).collect();
            format!("SUMMARIZE({}, {})", quote_table(sc.fact), cols.join(", "))
        };
        if let Some(members) = members_arg(c, &cols, sc.model).or_else(|| members_among(c, &base(), None, 0))
        {
            return Ok(members);
        }
        let map = |o: &Operand| -> Result<String, String> {
            let (t, c) = col(o).ok_or("a condition on a measure or an aggregation")?;
            Ok(if t.eq_ignore_ascii_case(sc.fact) {
                column_ref(t, c)
            } else {
                format!("RELATED({})", column_ref(t, c))
            })
        };
        return Ok(format!(
            "FILTER({}, {})",
            quote_table(sc.fact),
            expr_with(c, 0, &map)?
        ));
    }
    let all: Vec<String> = cols.iter().map(|(t, c)| column_ref(t, c)).collect();
    if let Some(sc) = scope {
        let base = format!("SUMMARIZE({}, {})", quote_table(table), all.join(", "));
        let live = is_live(sc.model, table);
        let among = || members_among(c, &base, None, 0).filter(|_| live);
        if let Some(members) = members_arg(c, &cols, sc.model).or_else(among) {
            return Ok(members);
        }
    }
    Ok(format!(
        "FILTER(ALL({}), {})",
        all.join(", "),
        expr_with(c, 0, &plain)?
    ))
}

/// Whether a condition over columns reads a table `RELATED` cannot reach from the records' table.
fn beyond_related(c: &Cond, sc: &RecordScope<'_>) -> bool {
    c.operands()
        .iter()
        .filter_map(|o| col(o))
        .any(|(t, _)| !t.eq_ignore_ascii_case(sc.fact) && !reaches(sc.model, sc.fact, t))
}

/// A column condition over several tables, some of which `RELATED` cannot reach from the
/// records' table (a table with no relationship, the many side, a many-to-many relationship):
/// the filters the evaluator applies (`preview_eval_cross.rs`), each table filtered by the part
/// of the condition over the columns it reaches. One `FILTER(<table>, …)` for each table that
/// reaches some of the columns, but one whose filter flows to it from a table it reaches over
/// the same columns (as the evaluator chooses them): its rows kept when some values of the
/// columns it does not reach (`ALL` of each, crossed) meet the condition with the row's own
/// (`VAR`s, the other tables' read through `RELATED`).
fn projection_args(c: &Cond, cols: &[(&str, &str)], sc: &RecordScope<'_>) -> Result<String, String> {
    let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
    let mut need: Vec<&str> = Vec::new();
    for (t, _) in cols {
        if !need.iter().any(|x| same(x, t)) {
            need.push(t);
        }
    }
    let part = |h: &str| -> Vec<&str> {
        need.iter()
            .copied()
            .filter(|t| same(h, t) || reaches(sc.model, h, t))
            .collect()
    };
    let mut args = Vec::new();
    for table in &sc.model.tables {
        let h = table.name.as_str();
        let held = part(h);
        if held.is_empty() {
            continue;
        }
        // the filter flows to h from a table it reaches over the same columns
        if sc
            .model
            .tables
            .iter()
            .any(|o| !same(&o.name, h) && reaches(sc.model, h, &o.name) && part(&o.name) == held)
        {
            continue;
        }
        let known = |t: &str| held.iter().any(|x| same(x, t));
        // a list of texts: the members of the columns it reaches, whatever the others are
        if let Cond::In { exprs, rows } = c
            && lists_texts(c)
        {
            let mine: Vec<(usize, String)> = (exprs.iter().enumerate())
                .filter_map(|(i, o)| {
                    let (t, n) = col(o).filter(|(t, _)| known(t))?;
                    Some((i, column_ref(t, n)))
                })
                .collect();
            let mut of: Vec<Vec<Val>> = Vec::new();
            for row in rows.iter().take(MAX_VALUES.saturating_add(1)) {
                let row: Vec<Val> = mine.iter().filter_map(|(i, _)| row.get(*i).cloned()).collect();
                if !of.contains(&row) {
                    of.push(row);
                }
            }
            let columns: Vec<String> = mine.into_iter().map(|(_, c)| c).collect();
            let list = members(&of).filter(|_| rows.len() <= MAX_VALUES);
            let list = list.ok_or_else(|| format!("a list of more than {MAX_VALUES} values"))?;
            args.push(format!("TREATAS({{{list}}}, {})", columns.join(", ")));
            continue;
        }
        let mut vars: Vec<String> = Vec::new();
        let mut unknown: Vec<String> = Vec::new();
        for (t, n) in cols {
            if known(t) {
                let read = if same(t, h) {
                    column_ref(t, n)
                } else {
                    format!("RELATED({})", column_ref(t, n))
                };
                vars.push(format!("VAR __c{} = {read}", vars.len()));
            } else {
                unknown.push(format!("ALL({})", column_ref(t, n)));
            }
        }
        let test = if unknown.is_empty() {
            let map = |o: &Operand| -> Result<String, String> {
                let (t, n) = col(o).ok_or("a condition on a measure or an aggregation")?;
                Ok(if same(t, h) {
                    column_ref(t, n)
                } else {
                    format!("RELATED({})", column_ref(t, n))
                })
            };
            expr_with(c, 0, &map)?
        } else {
            let map = |o: &Operand| -> Result<String, String> {
                let (t, n) = col(o).ok_or("a condition on a measure or an aggregation")?;
                if !known(t) {
                    return Ok(column_ref(t, n));
                }
                let k = cols
                    .iter()
                    .filter(|(x, _)| known(x))
                    .position(|(x, y)| same(x, t) && same(y, n))
                    .ok_or("a column of the condition not found")?;
                Ok(format!("__c{k}"))
            };
            let domain = match unknown.as_slice() {
                [one] => one.clone(),
                many => format!("CROSSJOIN({})", many.join(", ")),
            };
            format!(
                "{} RETURN NOT(ISEMPTY(FILTER({domain}, {})))",
                vars.join(" "),
                expr_with(c, 0, &map)?
            )
        };
        args.push(format!("FILTER({}, {test})", quote_table(h)));
    }
    if args.is_empty() {
        return Err("a condition over several tables no table reaches".into());
    }
    Ok(args.join(", "))
}

/// Whether a condition reads a measure or an aggregation.
fn on_measure(c: &Cond) -> bool {
    c.operands().iter().any(|o| col(o).is_none())
}

/// Whether a filter on the columns of table `t` filters the rows of `fact`: it is that table, or one whose filters reach it.
pub(crate) fn filters_rows(model: &SemanticModel, t: &str, fact: &str) -> bool {
    t.eq_ignore_ascii_case(fact) || reaches(model, fact, t) || filters(model, t, fact)
}

/// A measure filter of the records: a filter argument over the visual's points, or, on a visual
/// without grouping columns (a card), a condition the visual's one value must meet.
enum MeasureFilter {
    Arg(String),
    Check(String),
}

/// The visual's points, in two parts: the grouping columns the records' table reaches (itself,
/// or through `RELATED`), `VALUES` of one, else `SUMMARIZE` of the records' table by them, crossed with
/// those of the tables that filter it otherwise (a relationship both ways, or many-to-many); and
/// the values of the other grouping columns (a table with no relationship, the many side),
/// `CROSSJOIN`ed when they come from several tables, as the visual crosses them. The second
/// part does not filter the records' rows: it is iterated inside the condition.
fn point_parts(sc: &RecordScope<'_>) -> (Option<String>, Option<String>) {
    let near = |t: &str| t.eq_ignore_ascii_case(sc.fact) || reaches(sc.model, sc.fact, t);
    let refs = |cols: &[&(String, String)]| {
        cols.iter()
            .map(|(t, c)| column_ref(t, c))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let reached: Vec<&(String, String)> = sc.groups.iter().filter(|(t, _)| near(t)).collect();
    let near_part = match reached.as_slice() {
        [] => None,
        [(t, c)] => Some(format!("VALUES({})", column_ref(t, c))),
        many => Some(format!("SUMMARIZE({}, {})", quote_table(sc.fact), refs(many))),
    };
    let mut others: Vec<&str> = Vec::new();
    for (t, _) in sc.groups.iter().filter(|(t, _)| !near(t)) {
        if !others.iter().any(|x| x.eq_ignore_ascii_case(t)) {
            others.push(t);
        }
    }
    let (filtering, others): (Vec<&str>, Vec<&str>) =
        others.into_iter().partition(|t| filters(sc.model, t, sc.fact));
    let values = |tables: &[&str]| -> Vec<String> {
        let one = |t: &&str| {
            let cols: Vec<&(String, String)> = sc
                .groups
                .iter()
                .filter(|(x, _)| x.eq_ignore_ascii_case(t))
                .collect();
            match cols.as_slice() {
                [(t, c)] => format!("VALUES({})", column_ref(t, c)),
                _ => format!("SUMMARIZE({}, {})", quote_table(t), refs(&cols)),
            }
        };
        tables.iter().map(one).collect()
    };
    let crossed = |parts: Vec<String>| match parts.as_slice() {
        [] => None,
        [one] => Some(one.clone()),
        _ => Some(format!("CROSSJOIN({})", parts.join(", "))),
    };
    let near_part = crossed(near_part.into_iter().chain(values(&filtering)).collect());
    // (of the point clicked, the one value it has of each)
    let held = |(t, _): &&(String, String)| others.iter().any(|o| o.eq_ignore_ascii_case(t));
    let clicked = sc.clicked.iter().filter(|(c, _)| held(&c));
    let clicked: Vec<&str> = clicked.map(|(_, arg)| arg.as_str()).collect();
    let far = crossed(values(&others)).map(|far| match clicked.is_empty() {
        true => far,
        false => format!("CALCULATETABLE({far}, {})", clicked.join(", ")),
    });
    (near_part, far)
}

/// Which points the conditions on measures are on, where it is not each of the visual's
/// ([`super::untotalled::kept_by`]).
#[derive(Default)]
struct KeptPoints {
    /// The grouping columns of a matrix's rows.
    lines: Option<Vec<(String, String)>>,
    /// The condition, in DAX, of a point that shows a value.
    valued: Option<String>,
}

impl KeptPoints {
    fn of(v: &Visual, items: &[Item], sc: &RecordScope<'_>) -> KeptPoints {
        let levels = super::normalized(sc.model, v);
        let v = levels.as_ref().unwrap_or(v);
        let on = items.iter().filter_map(|it| match it {
            Item::Cond(c) if on_measure(c) => Some(c.clone()),
            _ => None,
        });
        let by = super::untotalled::kept_by(v, &on.collect::<Vec<_>>());
        let across = |t: &str, c: &str| {
            v.fields.iter().any(|b| {
                b.role.eq_ignore_ascii_case("Columns")
                    && matches!(&b.field, bicraft_report::FieldRef::Column { table, column }
                        if table.eq_ignore_ascii_case(t) && column.eq_ignore_ascii_case(c))
            })
        };
        KeptPoints {
            lines: by
                .lines
                .then(|| sc.groups.iter().filter(|(t, c)| !across(t, c)).cloned().collect()),
            valued: super::perf::one_valued(&by.valued),
        }
    }
}

/// A condition on a measure or an aggregation as a filter of the visual's points (see the
/// module docs), under the column conditions `conds`.
fn measure_arg(
    c: &Cond,
    sc: &RecordScope<'_>,
    conds: &[String],
    kept: &KeptPoints,
) -> Result<MeasureFilter, String> {
    let map = |o: &Operand| -> Result<String, String> {
        match o {
            Operand::Col { table, column } => {
                if sc
                    .groups
                    .iter()
                    .any(|(t, c)| t.eq_ignore_ascii_case(table) && c.eq_ignore_ascii_case(column))
                {
                    Ok(column_ref(table, column))
                } else {
                    Err(format!(
                        "a measure condition that also reads {}, which the visual does not group by",
                        column_ref(table, column)
                    ))
                }
            }
            other => by_expr(other),
        }
    };
    let mut test = expr_with(c, 0, &map)?;
    let (mut near, mut far) = point_parts(sc);
    if let Some(lines) = &kept.lines {
        // the condition is on the groups of the matrix's rows, over their cells with a value: those of the whole row, not
        // the cell clicked alone
        (near, far) = point_parts(&RecordScope { clicked: &[], ..*sc });
        let points = [near.as_deref(), far.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let points = match points.as_slice() {
            [one] => (*one).to_string(),
            all => format!("CROSSJOIN({})", all.join(", ")),
        };
        (near, far) = point_parts(&RecordScope { groups: lines, ..*sc });
        if let Some(valued) = &kept.valued {
            // (of the row's cells alone: the values are worked out in its row too)
            test = format!("CALCULATE({test}, KEEPFILTERS(FILTER({points}, {valued})))");
        }
    } else if let Some(valued) = &kept.valued {
        test = format!("({test}) && ({valued})");
    }
    if let Some(far) = far {
        // a point of the reached columns is kept when one of its combinations with the other
        // columns' values meets the condition (the measure computed for each combination)
        test = format!("NOT(ISEMPTY(FILTER({far}, {test})))");
    }
    let Some(near) = near else {
        // no grouping column the records' table reaches (a card): a check of the visual's
        // value under the column conditions, as the visual computes it
        return Ok(MeasureFilter::Check(if conds.is_empty() {
            test
        } else {
            format!("CALCULATE({test}, {})", conds.join(", "))
        }));
    };
    let keep = format!("FILTER({near}, {test})");
    Ok(MeasureFilter::Arg(if conds.is_empty() {
        keep
    } else {
        format!("CALCULATETABLE({keep}, {})", conds.join(", "))
    }))
}

/// A measure condition that also reads columns the visual does not group by (see the module
/// docs): the points of a visual that would group by them too, where the condition holds, the measure computed for the point (those columns' filters removed,
/// then their own filters `col_args` put back), under the column conditions `conds`. `None`
/// when the condition reads no such column.
fn row_measure_arg(
    c: &Cond,
    sc: &RecordScope<'_>,
    conds: &[String],
    col_args: &[ColArg],
) -> Option<Result<MeasureFilter, String>> {
    let same =
        |a: &(String, String), t: &str, n: &str| a.0.eq_ignore_ascii_case(t) && a.1.eq_ignore_ascii_case(n);
    let grouped = |t: &str, n: &str| sc.groups.iter().any(|g| same(g, t, n));
    let mut ungrouped: Vec<(String, String)> = Vec::new();
    for o in c.operands() {
        if let Operand::Col { table, column } = o
            && !grouped(table, column)
            && !ungrouped.iter().any(|u| same(u, table, column))
        {
            ungrouped.push((table.clone(), column.clone()));
        }
    }
    if ungrouped.is_empty() {
        return None;
    }
    // the points and the values of those columns, as a visual that groups by them too would have them
    let all: Vec<(String, String)> = sc.groups.iter().chain(&ungrouped).cloned().collect();
    let (near, far) = point_parts(&RecordScope { groups: &all, ..*sc });
    let refs: Vec<String> = ungrouped.iter().map(|(t, n)| column_ref(t, n)).collect();
    // the measure of the row's point: the row's ungrouped values removed, the filters on them
    // (and on no grouping column) put back, as the visual computes the point
    let mut modifiers = vec![format!("REMOVEFILTERS({})", refs.join(", "))];
    for a in col_args {
        let on = |set: &[(String, String)]| a.cols.iter().any(|(t, n)| set.iter().any(|x| same(x, t, n)));
        if on(&ungrouped) && !on(sc.groups) {
            modifiers.push(a.arg.clone());
        }
    }
    let map = |o: &Operand| -> Result<String, String> {
        match o {
            Operand::Col { table, column } => Ok(column_ref(table, column)),
            other => Ok(format!(
                "CALCULATE({}, {})",
                by_expr(other)?,
                modifiers.join(", ")
            )),
        }
    };
    let mut test = match expr_with(c, 0, &map) {
        Ok(t) => t,
        Err(e) => return Some(Err(e)),
    };
    // (kept when some value of the columns that do not filter the records' rows meets it)
    if let Some(far) = far {
        test = format!("NOT(ISEMPTY(FILTER({far}, {test})))");
    }
    Some(Ok(match (near, conds.is_empty()) {
        (Some(near), true) => MeasureFilter::Arg(format!("FILTER({near}, {test})")),
        (Some(near), false) => MeasureFilter::Arg(format!(
            "CALCULATETABLE(FILTER({near}, {test}), {})",
            conds.join(", ")
        )),
        (None, true) => MeasureFilter::Check(test),
        (None, false) => MeasureFilter::Check(format!("CALCULATE({test}, {})", conds.join(", "))),
    }))
}

/// A column condition's filter argument and the columns it filters (empty: a condition over
/// several tables, which filters the records' table as a whole).
struct ColArg {
    cols: Vec<(String, String)>,
    arg: String,
}

/// A condition written out for `not_applied` (its DAX, a measure as `[name]`), at most
/// [`MAX_DESCRIBED`] characters.
fn describe(c: &Cond) -> String {
    let name = |o: &Operand| -> Result<String, String> {
        Ok(match o {
            Operand::Col { table, column } => column_ref(table, column),
            Operand::Measure { name, .. } => format!("[{}]", name.replace(']', "]]")),
            Operand::Agg {
                table,
                column,
                function,
            } => format!("{function}({})", column_ref(table, column)),
        })
    };
    let text = expr_with(c, 0, &name).unwrap_or_else(|e| format!("({e})"));
    if text.chars().count() > MAX_DESCRIBED {
        let mut t: String = text.chars().take(MAX_DESCRIBED).collect();
        t.push('…');
        t
    } else {
        text
    }
}

/// Longest condition text in a `not_applied` reason, in characters.
const MAX_DESCRIBED: usize = 300;

/// The value of a measure or of an aggregation: what a top N filter ranks by.
pub(super) fn by_expr(o: &Operand) -> Result<String, String> {
    Ok(match o {
        Operand::Measure { name, .. } => format!("[{}]", name.replace(']', "]]")),
        Operand::Agg {
            table,
            column,
            function,
        } => {
            let f = super::perf::agg_function(function)
                .ok_or_else(|| format!("a top N ranked by `{function}`"))?;
            format!("CALCULATE({f}({}))", column_ref(table, column))
        }
        Operand::Col { .. } => return Err("a top N ranked by a column".into()),
    })
}

fn top_arg(t: &TopN, conds: &[String]) -> Result<String, String> {
    let top = format!(
        "TOPN({}, VALUES({}), {}, {})",
        t.n,
        column_ref(&t.table, &t.column),
        by_expr(&t.by)?,
        if t.desc { "DESC" } else { "ASC" }
    );
    Ok(if conds.is_empty() {
        top
    } else {
        format!("CALCULATETABLE({top}, {})", conds.join(", "))
    })
}

/// Most conjuncts one condition is split into.
const MAX_CONJUNCTS: usize = 64;

/// The conjuncts of `c` (`a && (b && c)`: a, b, c), at most [`MAX_CONJUNCTS`]; `None` when it
/// is not a conjunction or has more.
fn conjuncts(c: &Cond) -> Option<Vec<Cond>> {
    let mut out = Vec::new();
    let mut stack = vec![c];
    while let Some(x) = stack.pop() {
        match x {
            Cond::And(a, b) => {
                stack.push(b);
                stack.push(a);
            }
            other => out.push(other.clone()),
        }
        if out.len() + stack.len() > MAX_CONJUNCTS {
            return None;
        }
    }
    (out.len() > 1).then_some(out)
}

/// The filters with each conjunction that cannot be applied whole (a measure condition that also
/// reads a column the visual does not group by, a condition over several tables `RELATED`
/// cannot reach) split into its conjuncts, each applied on its own: a column conjunct as a
/// column filter (which the model's relationships carry to the records, both ways and
/// many-to-many included, as the evaluator propagates them), a measure conjunct over the
/// visual's points. A conjunction that can be applied whole is kept as it is.
fn split_conjunctions(items: &[Item], scope: &RecordScope<'_>) -> Vec<Item> {
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let Item::Cond(c) = it else {
            out.push(it.clone());
            continue;
        };
        let whole = if on_measure(c) {
            measure_arg(c, scope, &[], &KeptPoints::default()).is_ok()
        } else {
            // a condition over a table RELATED cannot reach is applied whole only under `||` or
            // `NOT`: a conjunction of such parts applies as its conjuncts, simpler filters
            cond_arg(c, Some(scope)).is_ok() && !beyond_related(c, scope)
        };
        match conjuncts(c).filter(|_| !whole) {
            Some(parts) => out.extend(parts.into_iter().map(Item::Cond)),
            None => out.push(it.clone()),
        }
    }
    out
}

/// The filter arguments of every filter that applies to `v` on `page` (see the module docs).
pub(crate) fn record_filters(
    report: &Report,
    page: &Page,
    v: &Visual,
    now: f64,
    scope: &RecordScope<'_>,
) -> RecordFilters {
    let applied = collect(report, page, v, now);
    let mut out = RecordFilters {
        not_applied: applied.ignored.clone(),
        ..RecordFilters::default()
    };
    let items = split_conjunctions(&applied.items, scope);
    let mut col_args: Vec<ColArg> = Vec::new();
    for it in &items {
        if let Item::Cond(c) = it
            && !on_measure(c)
        {
            match cond_arg(c, Some(scope)) {
                Ok(a) => {
                    let mut cols: Vec<(String, String)> = Vec::new();
                    for o in c.operands() {
                        if let Some((t, n)) = col(o)
                            && !cols.iter().any(|(x, y)| x == t && y == n)
                        {
                            cols.push((t.to_string(), n.to_string()));
                        }
                    }
                    if cols
                        .iter()
                        .all(|(t, _)| cols.first().is_some_and(|f| f.0.eq_ignore_ascii_case(t)))
                    {
                        col_args.push(ColArg { cols, arg: a.clone() });
                    }
                    out.args.push(a);
                }
                Err(e) => out.not_applied.push(format!("{e}: {}", describe(c))),
            }
        }
    }
    // the filters of the visual's points (measures, top N), under the column conditions
    let kept = KeptPoints::of(v, &items, scope);
    let conds = out.args.clone();
    // (the first N are those without what a click lights up)
    let under = split_conjunctions(&applied.under_first(), scope);
    let under = under.iter().filter_map(|it| match it {
        Item::Cond(c) => cond_arg(c, Some(scope)).ok(),
        Item::TopN(_) => None,
    });
    let under: Vec<_> = under.collect();
    for it in &items {
        let r = match it {
            // one that also reads columns the visual does not group by: tested per row
            Item::Cond(c) if on_measure(c) => measure_arg(c, scope, &conds, &kept)
                .or_else(|e| row_measure_arg(c, scope, &conds, &col_args).unwrap_or(Err(e)))
                .map_err(|e| format!("{e}: {}", describe(c))),
            Item::Cond(_) => continue,
            Item::TopN(t) => top_arg(t, &under).map(MeasureFilter::Arg),
        };
        match r {
            Ok(MeasureFilter::Arg(a)) => out.args.push(a),
            Ok(MeasureFilter::Check(k)) => out.checks.push(k),
            Err(e) => out.not_applied.push(e),
        }
    }
    out.not_applied.sort();
    out.not_applied.dedup();
    out
}

/// How many rows of a table an underlying export of `v` is made of: those that its filters leave of the one table whose
/// columns are written beside the visual's. `Err(true)`: they could not be counted; `Err(false)`: it writes no table's rows.
pub(crate) fn rows_exported(
    s: &crate::Session,
    report: &Report,
    page: &Page,
    v: &Visual,
) -> Result<u64, bool> {
    let model = s.model.as_ref().ok_or(false)?;
    let mut homes: Vec<&bicraft_model::Table> = Vec::new();
    for b in &v.fields {
        let (FieldRef::Aggregation { table, .. } | FieldRef::Measure { table, .. }) = &b.field else {
            continue;
        };
        let home = model.tables.iter().find(|t| t.name.same_name(table));
        let written = |t: &&bicraft_model::Table| t.columns.iter().any(super::is_exported);
        homes.extend(
            home.filter(written)
                .filter(|t| !homes.iter().any(|h| h.name == t.name)),
        );
    }
    let home = match homes.as_slice() {
        [] => return Err(false),
        [one] => &one.name,
        _ => return Err(true),
    };
    let mut flat = v.clone();
    flat.fields = super::export_fields(s, v, true);
    let column = |b: &bicraft_report::FieldBinding| match &b.field {
        FieldRef::Column { table, column } => Some((table.clone(), column.clone())),
        _ => None,
    };
    let groups: Vec<(String, String)> = flat.fields.iter().filter_map(column).collect();
    let near = |(t, _): &(String, String)| t.eq_ignore_ascii_case(home) || reaches(model, home, t);
    if !groups.iter().all(near) {
        return Err(true);
    }
    let scope = RecordScope {
        fact: home,
        groups: &groups,
        model,
        clicked: &[],
    };
    let of = record_filters(report, page, &flat, super::filters::clock(s), &scope);
    if !of.not_applied.is_empty() || !of.checks.is_empty() {
        return Err(true);
    }
    let mut args = vec![format!("COUNTROWS({})", quote_table(home))];
    args.extend(of.args);
    let query = format!("EVALUATE ROW(\"n\", CALCULATE({}) + 0)", args.join(", "));
    let made = super::dax_evaluate(s, &serde_json::json!({"query": query, "max_rows": 1}));
    let made = made.map_err(|_| true)?;
    let row = made
        .pointer("/results/0/rows/0")
        .and_then(serde_json::Value::as_object);
    row.and_then(|r| r.values().next()?.as_u64()).ok_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(t: &str, n: &str) -> Operand {
        Operand::Col {
            table: t.into(),
            column: n.into(),
        }
    }

    /// A measure condition `&&` a condition on a column the visual does not group by, and a
    /// condition over a table `RELATED` cannot reach `&&` one over the records' table: applied as
    /// their conjuncts (docs/gaps.md G49); under `||` they stay not applied.
    #[test]
    fn conjunctions_that_cannot_apply_whole_apply_as_their_conjuncts() {
        let model = SemanticModel::default();
        let groups = vec![("Product".to_string(), "Category".to_string())];
        let sc = RecordScope {
            fact: "Sales",
            groups: &groups,
            model: &model,
            clicked: &[],
        };
        let total = Cond::Cmp {
            op: CmpOp::Gt,
            left: Operand::Measure {
                table: "Sales".into(),
                name: "Total".into(),
            },
            right: Val::Num(10.0),
        };
        let red = Cond::Cmp {
            op: CmpOp::Eq,
            left: c("Product", "Color"),
            right: Val::Text("Red".into()),
        };
        let big = Cond::Cmp {
            op: CmpOp::Gt,
            left: c("Sales", "Amount"),
            right: Val::Num(5.0),
        };
        let and = |a: &Cond, b: &Cond| Cond::And(Box::new(a.clone()), Box::new(b.clone()));
        // whole, neither applies
        assert!(measure_arg(&and(&total, &red), &sc, &[], &KeptPoints::default()).is_err());
        assert!(cond_arg(&and(&red, &big), Some(&sc)).is_err());
        let items = vec![
            Item::Cond(and(&total, &red)),
            Item::Cond(and(&red, &big)),
            Item::Cond(Cond::Or(Box::new(total.clone()), Box::new(red.clone()))),
        ];
        let split = split_conjunctions(&items, &sc);
        assert_eq!(
            split,
            vec![
                Item::Cond(total),
                Item::Cond(red.clone()),
                Item::Cond(red),
                Item::Cond(big.clone()),
                items[2].clone()
            ]
        );
        // each conjunct applies on its own
        for it in &split[..4] {
            let Item::Cond(x) = it else {
                panic!("a condition: {it:?}")
            };
            let ok = if on_measure(x) {
                measure_arg(x, &sc, &[], &KeptPoints::default()).is_ok()
            } else {
                cond_arg(x, Some(&sc)).is_ok()
            };
            assert!(ok, "{x:?}");
        }
        // a conjunction that applies whole is kept whole
        let one = and(&big, &big);
        assert_eq!(
            split_conjunctions(&[Item::Cond(one.clone())], &sc),
            vec![Item::Cond(one)]
        );
    }

    /// A condition that is not applied is written out, its measures by their names (G49).
    #[test]
    fn a_condition_is_written_out() {
        let total = Operand::Measure {
            table: "Sales".into(),
            name: "Total]s".into(),
        };
        let cmp = |left: Operand, op: CmpOp, right: Val| Box::new(Cond::Cmp { op, left, right });
        let either = Cond::Or(
            cmp(total, CmpOp::Gt, Val::Num(75.0)),
            cmp(c("Region", "Name"), CmpOp::Eq, Val::Text("North".into())),
        );
        let text = describe(&either);
        assert!(
            text.contains("[Total]]s] > 75") && text.contains("'Region'[Name] = \"North\""),
            "{text}"
        );
    }

    #[test]
    fn conditions_become_dax() {
        let cat = c("Product", "Category");
        let f = Cond::In {
            exprs: vec![cat.clone()],
            rows: vec![vec![Val::Text("Toys".into())], vec![Val::Null]],
        };
        assert_eq!(
            cond_arg(&f, None).unwrap(),
            "FILTER(ALL('Product'[Category]), 'Product'[Category] IN {\"Toys\"} || ISBLANK('Product'[Category]))"
        );
        let d = Cond::And(
            Box::new(Cond::Cmp {
                op: CmpOp::Ge,
                left: c("Cal", "Day"),
                right: Val::Date(45_322.0),
            }),
            Box::new(Cond::Cmp {
                op: CmpOp::Lt,
                left: c("Cal", "Day"),
                right: Val::Date(45_322.5),
            }),
        );
        assert_eq!(
            cond_arg(&d, None).unwrap(),
            "FILTER(ALL('Cal'[Day]), ('Cal'[Day] >= DATE(2024, 1, 31)) && ('Cal'[Day] < (DATE(2024, 1, 31) + TIME(12, 0, 0))))"
        );
        let t = Cond::Not(Box::new(Cond::Text {
            op: TextOp::StartsWith,
            left: c("O'Brien", "N]x"),
            right: "a\"b".into(),
        }));
        assert_eq!(
            cond_arg(&t, None).unwrap(),
            "FILTER(ALL('O''Brien'[N]]x]), NOT(LEFT('O''Brien'[N]]x], 3) = \"a\"\"b\"))"
        );
        // measures and several tables are not applied
        let m = Cond::Cmp {
            op: CmpOp::Gt,
            left: Operand::Measure {
                table: "S".into(),
                name: "Total".into(),
            },
            right: Val::Num(1.0),
        };
        assert!(cond_arg(&m, None).is_err());
        let two = Cond::In {
            exprs: vec![c("A", "x"), c("B", "y")],
            rows: vec![vec![Val::Num(1.0), Val::Num(2.0)]],
        };
        assert!(cond_arg(&two, None).is_err());
        let tuple = Cond::In {
            exprs: vec![c("A", "x"), c("A", "y")],
            rows: vec![vec![Val::Num(1.0), Val::Null]],
        };
        assert_eq!(
            cond_arg(&tuple, None).unwrap(),
            "FILTER(ALL('A'[x], 'A'[y]), ('A'[x] = 1 && ISBLANK('A'[y])))"
        );
        let mut deep = m.clone();
        for _ in 0..40 {
            deep = Cond::Not(Box::new(deep));
        }
        assert!(expr(&deep, 0).is_err());
        let top = TopN {
            table: "Product".into(),
            column: "Category".into(),
            n: 2,
            by: Operand::Agg {
                table: "Sales".into(),
                column: "Amount".into(),
                function: "Sum".into(),
            },
            desc: true,
        };
        assert_eq!(
            top_arg(&top, &[]).unwrap(),
            "TOPN(2, VALUES('Product'[Category]), CALCULATE(SUM('Sales'[Amount])), DESC)"
        );
        assert!(
            top_arg(
                &TopN {
                    by: c("S", "x"),
                    ..top
                },
                &[]
            )
            .is_err()
        );
    }
}
