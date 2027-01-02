//! The roles' row filters that read a measure, as lists of keys, for the questions a DirectQuery source answers by groups
//! (`preview_eval_rls_exact.rs`).
//!
//! `[Total] > 100` on the products keeps those whose sales are over 100: the sales by key of the products are asked of their
//! source as a visual asks for them, without a role, each key is judged here, and the condition becomes `Products[Key] IN
//! {…}`, which the other filters are written with ([`written`]).
//!
//! A row filters by all its columns and its group by its key alone, which is the same unless the measure takes some filters
//! away: only measures made of plain aggregates and arithmetic are asked for so ([`plain`]). What is left as it is sends the
//! question the way of the rows, as before.
//!
//! Role: filter measure (direct-query)

use std::collections::HashMap;

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_model::{DataType, NameCase, Role, Table};
use bicraft_vertipaq::CellValue;

use super::super::super::super::super::store::model_table;
use super::super::super::super::{Engine, TabId, V, compares};
use super::super::super::codes_held;
use super::super::{constant, parts};
use super::{dq, live_tables, most_keys};
use crate::preview::Ctx;

/// Deepest expression looked into, the measures' own expressions included.
const MAX_DEPTH: usize = 48;
/// Most keys judged.
const MAX_JUDGED: usize = 100_000;

/// `roles` with each condition on a measure as a list of keys; `None`: no filter of theirs reads a measure, or one cannot be
/// written so.
pub(super) fn written(ctx: &mut Ctx<'_>, roles: &[&Role]) -> Option<Vec<Role>> {
    let live: Vec<String> = live_tables(ctx).iter().map(|t| t.name.to_lowercase()).collect();
    let mut eng = Engine::new(ctx);
    let mut asked = Asked {
        live,
        values: HashMap::new(),
    };
    let mut out: Vec<Role> = roles.iter().map(|r| (*r).clone()).collect();
    let mut any = false;
    for tp in out.iter_mut().flat_map(|r| &mut r.table_permissions) {
        let Some(text) = tp.filter_expression.clone() else {
            continue;
        };
        let (expr, diags) = bicraft_dax::parse_expression(&text);
        if (diags.iter()).any(|d| d.severity == bicraft_dax::Severity::Error) {
            return None;
        }
        let expr = expr?;
        if !reads_measure(&mut eng, &expr, 0) {
            continue;
        }
        let t = eng.table_id(&tp.table)?;
        let table = model_table(eng.model, &tp.table)?;
        let mut found = Vec::new();
        asked.leaves(&mut eng, (t, table), &expr, &mut found, 0)?;
        // (from the last, so that the places of those before it stay)
        found.sort_by_key(|(at, _)| std::cmp::Reverse(at.start));
        let mut text = text;
        for (at, list) in found {
            text.get(at.start..at.end)?;
            text.replace_range(at.start..at.end, &list);
        }
        tp.filter_expression = Some(text);
        any = true;
    }
    any.then_some(out)
}

/// Whether `e` names a measure.
fn reads_measure(eng: &mut Engine<'_, '_>, e: &Expr, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    if let Expr::Column { table, name, .. } = e {
        return eng.measure_def(table.as_deref(), name).is_some();
    }
    let inside = parts(e);
    inside.into_iter().any(|p| reads_measure(eng, p, depth + 1))
}

/// Whether the value of `e` under a filter on the key of a table is the one it has in the row of that key: aggregates of
/// columns, and arithmetic over them. `inside`: it is what an aggregate reads.
fn plain(eng: &mut Engine<'_, '_>, e: &Expr, inside: bool, depth: usize) -> bool {
    const AGGREGATES: [&str; 8] = [
        "SUM",
        "MIN",
        "MAX",
        "AVERAGE",
        "COUNT",
        "COUNTA",
        "COUNTROWS",
        "DISTINCTCOUNT",
    ];
    const SCALARS: [&str; 9] = [
        "DIVIDE", "IF", "COALESCE", "ISBLANK", "ABS", "NOT", "AND", "OR", "BLANK",
    ];
    if depth > MAX_DEPTH {
        return false;
    }
    let d = depth + 1;
    match e {
        Expr::Number { .. } | Expr::Bool { .. } => !inside,
        Expr::Column {
            table,
            name,
            variation,
            ..
        } => match eng.measure_def(table.as_deref(), name) {
            Some(m) => !inside && m.expr.as_ref().is_some_and(|e| plain(eng, e, false, d)),
            None => inside && variation.is_none(),
        },
        Expr::Name { .. } => inside,
        Expr::Unary { operand, .. } => !inside && plain(eng, operand, false, d),
        Expr::Binary { op, lhs, rhs, .. } => {
            !inside
                && !["&", "IN"].contains(&op.to_ascii_uppercase().as_str())
                && plain(eng, lhs, false, d)
                && plain(eng, rhs, false, d)
        }
        Expr::Call { name, args, .. } => {
            let up = name.to_ascii_uppercase();
            let reads = AGGREGATES.contains(&up.as_str());
            !inside
                && (reads && args.len() == 1 || SCALARS.contains(&up.as_str()))
                && (args.iter()).all(|a| a.as_ref().is_some_and(|a| plain(eng, a, reads, d)))
        }
        _ => false,
    }
}

/// A key of a table as its list writes it, its value, and that of a measure for it.
type ByKey = HashMap<String, V>;

/// One side of a condition on measures.
enum Side {
    Measure(ByKey),
    Value(V),
}

impl Side {
    fn of(&self, key: &str) -> V {
        match self {
            Side::Measure(by) => by.get(key).cloned().unwrap_or(V::Blank),
            Side::Value(v) => v.clone(),
        }
    }
}

/// What the sources were asked.
struct Asked {
    /// The tables read from their source, lower-cased.
    live: Vec<String>,
    /// The values of a measure by key, by the lower-cased table and measure.
    values: HashMap<(String, String), ByKey>,
}

impl Asked {
    /// The conditions of `e` that read a measure, each with the list that takes its place, through what joins conditions.
    fn leaves(
        &mut self,
        eng: &mut Engine<'_, '_>,
        t: (TabId, &Table),
        e: &Expr,
        out: &mut Vec<(bicraft_dax::Span, String)>,
        depth: usize,
    ) -> Option<()> {
        if !reads_measure(eng, e, 0) {
            return Some(());
        }
        if depth > MAX_DEPTH {
            return None;
        }
        let joins = |name: &str| ["AND", "OR", "NOT"].iter().any(|j| j.eq_ignore_ascii_case(name));
        match e {
            Expr::Binary { op, lhs, rhs, .. } if op == "&&" || op == "||" => {
                self.leaves(eng, t, lhs, out, depth + 1)?;
                self.leaves(eng, t, rhs, out, depth + 1)
            }
            Expr::Unary { op, operand, .. } if op.eq_ignore_ascii_case("NOT") => {
                self.leaves(eng, t, operand, out, depth + 1)
            }
            Expr::Call { name, args, .. } if joins(name) => {
                for a in args {
                    self.leaves(eng, t, a.as_ref()?, out, depth + 1)?;
                }
                Some(())
            }
            _ => {
                let list = self.list(eng, t, e)?;
                out.push((e.span(), list));
                Some(())
            }
        }
    }

    /// The condition `e` on measures in the rows of `t`, as the list of the keys it holds for.
    fn list(&mut self, eng: &mut Engine<'_, '_>, t: (TabId, &Table), e: &Expr) -> Option<String> {
        let (op, lhs, rhs) = match e {
            Expr::Binary { op, lhs, rhs, .. }
                if ["=", "==", "<>", "<", "<=", ">", ">="].contains(&op.as_str()) =>
            {
                (op.as_str(), &**lhs, Some(&**rhs))
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("ISBLANK") => match args.as_slice() {
                [Some(a)] => ("==", a, None),
                _ => return None,
            },
            _ => return None,
        };
        let (key, keys) = self.keys(eng, t.1)?;
        let a = self.side(eng, t, &key, lhs)?;
        let b = match rhs {
            Some(b) => self.side(eng, t, &key, b)?,
            None => Side::Value(V::Blank),
        };
        let lang = TextOrder::for_culture(eng.model.culture.as_deref());
        let holds = |k: &str| {
            let (a, b) = (a.of(k), b.of(k));
            // (sums of doubles added up in another order may be on the other side of it)
            if let (V::Num(x), V::Num(y)) = (&a, &b)
                && x != y
                && (x - y).abs() <= x.abs().max(y.abs()) * 1e-12
            {
                return None;
            }
            compares(lang, op, &a, &b)
        };
        let mut kept = Vec::new();
        for k in &keys {
            if holds(k)? {
                kept.push(k.clone());
            }
        }
        // (the row of the sales of no known product, which a blank names beside every number but 0)
        if holds(BLANK)? {
            if keys.iter().any(|k| k == "0" || k == "\"\"") {
                return None;
            }
            kept.push(BLANK.to_string());
        }
        if kept.len() > most_keys() {
            return None;
        }
        if kept.is_empty() {
            return Some("FALSE()".into());
        }
        Some(format!(
            "('{}'[{}] IN {{{}}})",
            t.1.name.replace('\'', "''"),
            key.replace(']', "]]"),
            kept.join(", ")
        ))
    }

    /// The column of `t` that names each of its rows, and what it holds, as DAX writes it.
    fn keys(&self, eng: &mut Engine<'_, '_>, table: &Table) -> Option<(String, Vec<String>)> {
        let one = |c: Option<&str>, no: bool| c.map_or(no, |c| c.eq_ignore_ascii_case("one"));
        let column = eng.model.relationships.iter().find_map(|r| {
            let to = r.is_active
                && r.to_table.eq_ignore_ascii_case(&table.name)
                && one(r.to_cardinality.as_deref(), true);
            let c = table
                .columns
                .iter()
                .find(|c| to && c.name.same_name(&r.to_column))?;
            (c.expression.is_none() && matches!(c.data_type, DataType::Int64 | DataType::String)).then_some(c)
        })?;
        let held: Vec<CellValue> = if self.live.contains(&table.name.to_lowercase()) {
            let held = dq::values_of(eng.ctx.s, eng.model, table, column, MAX_JUDGED)?;
            held.to_vec()
        } else {
            let c = eng.col_id(&table.name, &column.name)?;
            let d = eng.col_values(c).ok()?;
            let held = codes_held(&d, None).ok()?;
            if held.len() > MAX_JUDGED {
                return None;
            }
            let codes = held.iter().enumerate().filter(|(_, h)| **h);
            codes.map(|(code, _)| d.values.cell(code).into_owned()).collect()
        };
        // (a row without a key has the values of no key)
        let keys = held.iter().map(|v| named(v).filter(|k| k != BLANK));
        Some((column.name.clone(), keys.collect::<Option<_>>()?))
    }

    /// The values of the side `e` of a condition on `t`, by its column `key`.
    fn side(
        &mut self,
        eng: &mut Engine<'_, '_>,
        (t, table): (TabId, &Table),
        key: &str,
        e: &Expr,
    ) -> Option<Side> {
        let Expr::Column {
            table: of,
            name,
            variation: None,
            ..
        } = e
        else {
            return constant(eng, t, e).map(Side::Value);
        };
        let def = eng.measure_def(of.as_deref(), name)?;
        if !plain(eng, def.expr.as_ref()?, false, 0) {
            return None;
        }
        let home = (eng.model.tables.iter())
            .find(|t| t.measures.iter().any(|m| m.name.same_name(&def.name)))?
            .name
            .clone();
        let asked = (table.name.to_lowercase(), def.name.to_lowercase());
        if let Some(known) = self.values.get(&asked) {
            return Some(Side::Measure(known.clone()));
        }
        let (s, model) = (eng.ctx.s, eng.model);
        let rows = dq::measure_by(
            s,
            eng.ctx.st,
            model,
            (&table.name, key),
            (&home, &def.name),
            MAX_JUDGED,
        )?;
        let mut by = ByKey::with_capacity(rows.len());
        for (k, v) in rows {
            let v = match v {
                CellValue::Null | CellValue::Int(_) | CellValue::Real(_) | CellValue::Bool(_) => {
                    V::of_cell(&v)
                }
                _ => return None,
            };
            by.insert(named(&k)?, v);
        }
        self.values.insert(asked, by.clone());
        Some(Side::Measure(by))
    }
}

/// How the blank is written in a list.
const BLANK: &str = "BLANK()";

/// A key as DAX writes it.
fn named(v: &CellValue) -> Option<String> {
    Some(match v {
        CellValue::Null => BLANK.to_string(),
        CellValue::Int(n) => n.to_string(),
        CellValue::Text(t) => format!("\"{}\"", t.replace('"', "\"\"")),
        _ => return None,
    })
}
