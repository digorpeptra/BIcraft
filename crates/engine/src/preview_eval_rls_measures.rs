//! The roles' row filters that read a measure, as lists of keys, for the questions a DirectQuery source answers by groups
//! (`preview_eval_rls_exact.rs`).
//!
//! `[Total] > 100` on the products keeps those whose sales are over 100: the sales by key of the products are asked of their
//! source as a visual asks for them, without a role, each key is judged here, and the condition becomes `Products[Key] IN
//! {…}`, which the other filters are written with ([`written`]).
//!
//! A row filters by all its columns and its group by its key alone, which is the same unless what is asked takes the filter of
//! the key away and leaves those of the other columns, or looks at which columns are filtered: [`Asks`] takes the functions
//! that do neither. An expression around the measures (`ROUND([Total], 0)`, `SUMX(VALUES(Dates[Year]), [Total])`) is asked as
//! a measure of its own. What is left as it is sends the question the way of the rows, as before.
//!
//! Role: filter measure (direct-query)

use std::collections::HashMap;

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_model::{DataType, Measure, NameCase, Role, SemanticModel, Table};
use bicraft_vertipaq::CellValue;

use super::super::super::super::super::store::model_table;
use super::super::super::super::{ColId, Engine, TabId, V, compares, num, truth};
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
        if !reads_measure(&mut eng, &expr, 0) && !moves_row(&expr, 0) {
            continue;
        }
        let t = eng.table_id(&tp.table)?;
        let table = model_table(eng.model, &tp.table)?;
        let mut found = Vec::new();
        asked.leaves(&mut eng, (t, table), (&expr, &text), &mut found, 0)?;
        if found.is_empty() {
            continue;
        }
        tp.filter_expression = Some(replaced(&text, 0, found)?);
        any = true;
    }
    any.then_some(out)
}

/// `text`, which begins at the place `from` of the filter it is of, with each text of `with` in the place it has there.
fn replaced(text: &str, from: usize, mut with: Vec<(bicraft_dax::Span, String)>) -> Option<String> {
    // (from the last, so that the places of those before it stay)
    with.sort_by_key(|(at, _)| std::cmp::Reverse((at.start, at.end)));
    let mut text = text.to_string();
    for (at, new) in with {
        let at = at.start.checked_sub(from)?..at.end.checked_sub(from)?;
        text.get(at.clone())?;
        text.replace_range(at, &new);
    }
    Some(text)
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

/// Whether `e` takes the filters of its row by a `CALCULATE` of its own.
fn moves_row(e: &Expr, depth: usize) -> bool {
    depth <= MAX_DEPTH
        && (matches!(e, Expr::Call { name, .. } if name.eq_ignore_ascii_case("CALCULATE"))
            || parts(e).into_iter().any(|p| moves_row(p, depth + 1)))
}

/// Functions of values that change little where these do.
const SMOOTH: [&str; 5] = ["ABS", "BLANK", "COALESCE", "CURRENCY", "DIVIDE"];
/// Functions whose value jumps somewhere: what two ways of adding doubles up tell apart by their last digit may be on either
/// side.
const JUMPS: [&str; 18] = [
    "AND",
    "CEILING",
    "FALSE",
    "FLOOR",
    "IF",
    "INT",
    "ISBLANK",
    "MOD",
    "NOT",
    "OR",
    "QUOTIENT",
    "ROUND",
    "ROUNDDOWN",
    "ROUNDUP",
    "SIGN",
    "SWITCH",
    "TRUE",
    "TRUNC",
];
/// Iterators that give a number, and those of them that add up.
const ITERATORS: [&str; 5] = ["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"];
const ADD_UP: [&str; 2] = ["SUMX", "AVERAGEX"];
/// What reads rows or values under the filters as they are, whichever columns these are on. (`MIN` and `MAX` of two values too.)
const READS: [&str; 17] = [
    "AVERAGE",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "COUNTROWS",
    "DISTINCT",
    "DISTINCTCOUNT",
    "DISTINCTCOUNTNOBLANK",
    "FILTER",
    "HASONEVALUE",
    "ISEMPTY",
    "MAX",
    "MIN",
    "RELATED",
    "SELECTEDVALUE",
    "SUM",
    "VALUES",
];
/// What takes filters away from the columns it names.
const FREES: [&str; 3] = ["ALL", "ALLNOBLANKROW", "REMOVEFILTERS"];
/// What moves the dates of a column, which takes the filters of its whole table away where it is a calendar.
const TIMES: [&str; 13] = [
    "DATEADD",
    "DATESINPERIOD",
    "DATESMTD",
    "DATESQTD",
    "DATESYTD",
    "PARALLELPERIOD",
    "PREVIOUSDAY",
    "PREVIOUSMONTH",
    "PREVIOUSYEAR",
    "SAMEPERIODLASTYEAR",
    "TOTALMTD",
    "TOTALQTD",
    "TOTALYTD",
];

/// What an expression asked by key reads. Its value under a filter on the key `key` of the table `t` is the one it has in the
/// row of that key, or it is not taken.
struct Asks<'t> {
    table: &'t Table,
    key: &'t str,
    /// Sums of doubles, which depend on the order of what they add.
    doubles: bool,
    /// Something jumps, or takes a value from another: the last digit of a double may then change all of it.
    jumps: bool,
    /// It reads the columns of `t`: each of its rows must then have a key of its own.
    own: bool,
    /// What is written in the expression's place: where it stands, and the text.
    with: Vec<(bicraft_dax::Span, String)>,
}

impl Asks<'_> {
    fn is_key(&self, table: Option<&str>, name: &str) -> bool {
        table.is_none_or(|t| t.same_name(&self.table.name)) && name.same_name(self.key)
    }

    /// Whether `e` names the key.
    fn names_key(&self, e: &Expr, depth: usize) -> bool {
        depth > MAX_DEPTH
            || matches!(e, Expr::Column { table, name, .. } if self.is_key(table.as_deref(), name))
            || parts(e).into_iter().any(|p| self.names_key(p, depth + 1))
    }

    /// Whether `e` names the table, or a column of no table.
    fn names_own(&self, e: &Expr, depth: usize) -> bool {
        depth > MAX_DEPTH
            || match e {
                Expr::Column { table, .. } => table.as_deref().is_none_or(|t| t.same_name(&self.table.name)),
                Expr::Name { name, .. } => name.same_name(&self.table.name),
                _ => false,
            }
            || parts(e).into_iter().any(|p| self.names_own(p, depth + 1))
    }

    fn operator(&mut self, op: &str, adds: bool) {
        match op {
            "*" => {}
            // (quotients added up)
            "/" => self.doubles |= adds,
            _ => self.jumps = true,
        }
    }

    /// Whether `e`, an expression of a row of the table as the filter writes it, is taken: measures, what a `CALCULATE` or an
    /// iterator makes of them, and functions of values. `within`: in the row of an iterator, whose columns it may read.
    fn row(&mut self, eng: &mut Engine<'_, '_>, e: &Expr, within: bool, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        let d = depth + 1;
        match e {
            Expr::Number { text, .. } => {
                self.doubles |= within && text.contains(['.', 'e', 'E']);
                Some(())
            }
            Expr::Bool { .. } | Expr::Str { .. } | Expr::Date { .. } => Some(()),
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                if let Some(m) = eng.measure_def(table.as_deref(), name) {
                    return self.under(eng, m.expr.as_ref()?, within, d);
                }
                let t = table.as_deref()?;
                let c = eng.col_id(t, name)?;
                match t.same_name(&self.table.name) {
                    false if within => {
                        self.doubles |= !self.exact(eng, c);
                        Some(())
                    }
                    // (a column of the row: the one value of its key)
                    true if !within
                        && matches!(eng.col_type(c), Some(DataType::Int64 | DataType::Decimal)) =>
                    {
                        self.own = true;
                        let named = format!(
                            "MAX('{}'[{}])",
                            self.table.name.replace('\'', "''"),
                            name.replace(']', "]]")
                        );
                        self.with.push((e.span(), named));
                        Some(())
                    }
                    _ => None,
                }
            }
            Expr::Unary { op, operand, .. } => {
                self.jumps |= op.eq_ignore_ascii_case("NOT");
                self.row(eng, operand, within, d)
            }
            Expr::Binary { op, lhs, rhs, .. } if op != "&" => {
                self.operator(op, within);
                self.row(eng, lhs, within, d)?;
                match &**rhs {
                    Expr::TableCtor { rows, .. } if op.eq_ignore_ascii_case("IN") => {
                        rows.iter().try_for_each(|r| self.row(eng, r, within, d))
                    }
                    rhs => self.row(eng, rhs, within, d),
                }
            }
            Expr::Chain { operands, ops, .. } if !ops.iter().any(|o| ["&", "IN"].contains(o)) => {
                ops.iter().for_each(|o| self.operator(o, within));
                operands.iter().try_for_each(|o| self.row(eng, o, within, d))
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let is = |of: &[&str]| of.contains(&up.as_str());
                let given: Vec<&Expr> = args.iter().map(Option::as_ref).collect::<Option<_>>()?;
                if is(&SMOOTH) || is(&JUMPS) {
                    self.jumps |= is(&JUMPS);
                    self.doubles |= within && up == "DIVIDE";
                    return given.into_iter().try_for_each(|a| self.row(eng, a, within, d));
                }
                // (an iterator's row takes the place of none in what it asks for)
                if up == "CALCULATE" {
                    return self.under(eng, e, within, d);
                }
                // (the rows iterated are those of no filter: a role's filter is evaluated under none)
                if let (true, false, [of, body]) = (is(&ITERATORS), within, given.as_slice()) {
                    if !listed(of) || self.names_own(of, 0) {
                        return None;
                    }
                    let at = of.span();
                    let first = bicraft_dax::Span { end: at.start, ..at };
                    let last = bicraft_dax::Span { start: at.end, ..at };
                    self.with.push((first, "CALCULATETABLE(".into()));
                    let own = self.table.name.replace('\'', "''");
                    self.with.push((last, format!(", ALL('{own}'))")));
                    return self.row(eng, body, true, d);
                }
                None
            }
            _ => None,
        }
    }

    /// Whether the column `c` holds no double.
    fn exact(&self, eng: &Engine<'_, '_>, c: ColId) -> bool {
        eng.col_type(c).is_some_and(|t| t != DataType::Double)
    }

    /// Whether `e` has the same value under the filter of the key as under those of the whole row: a measure's expression, or a
    /// `CALCULATE`. `adds`: its values are added up.
    fn under(&mut self, eng: &mut Engine<'_, '_>, e: &Expr, adds: bool, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        let d = depth + 1;
        let own = |t: &str| t.same_name(&self.table.name);
        match e {
            Expr::Number { text, .. } => {
                self.doubles |= adds && text.contains(['.', 'e', 'E']);
                Some(())
            }
            Expr::Bool { .. } | Expr::Str { .. } | Expr::Date { .. } => Some(()),
            Expr::Name { name, .. } => {
                self.own |= own(name);
                Some(())
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                if let Some(m) = eng.measure_def(table.as_deref(), name) {
                    return self.under(eng, m.expr.as_ref()?, adds, d);
                }
                self.own |= table.as_deref().is_none_or(own);
                let c = table.as_deref().and_then(|t| eng.col_id(t, name));
                self.doubles |= c.is_none_or(|c| !self.exact(eng, c));
                Some(())
            }
            Expr::Unary { op, operand, .. } => {
                self.jumps |= op.eq_ignore_ascii_case("NOT");
                self.under(eng, operand, adds, d)
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                self.operator(op, adds);
                self.under(eng, lhs, adds, d)?;
                self.under(eng, rhs, adds, d)
            }
            Expr::Chain { operands, ops, .. } => {
                ops.iter().for_each(|o| self.operator(o, adds));
                operands.iter().try_for_each(|o| self.under(eng, o, adds, d))
            }
            Expr::TableCtor { rows: of, .. } | Expr::Tuple { items: of, .. } => {
                of.iter().try_for_each(|o| self.under(eng, o, adds, d))
            }
            Expr::Var { bindings, body, .. } => {
                for b in bindings {
                    self.under(eng, &b.value, adds, d)?;
                }
                self.under(eng, body, adds, d)
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let is = |of: &[&str]| of.contains(&up.as_str());
                let given: Vec<&Expr> = args.iter().map(Option::as_ref).collect::<Option<_>>()?;
                let calculates = up == "CALCULATE" || up == "CALCULATETABLE";
                let taken = is(&SMOOTH) || is(&JUMPS) || is(&READS) || is(&ITERATORS) || is(&FREES);
                if !(taken || calculates || is(&TIMES) || up == "KEEPFILTERS") {
                    return None;
                }
                let filters = given.get(usize::from(calculates)..).unwrap_or_default();
                // (the key let go, and not the other columns of its row)
                if (calculates || is(&FREES)) && filters.iter().any(|a| self.names_key(a, 0)) {
                    return None;
                }
                let dates = given
                    .get(usize::from(up.starts_with("TOTAL"))..)
                    .unwrap_or_default();
                if is(&TIMES) && dates.iter().any(|a| self.names_own(a, 0)) {
                    return None;
                }
                self.jumps |= is(&JUMPS);
                let quotient = ["DIVIDE", "AVERAGE", "AVERAGEX"].contains(&up.as_str());
                self.doubles |= adds && quotient;
                let adds = adds || is(&ADD_UP);
                given.into_iter().try_for_each(|a| self.under(eng, a, adds, d))
            }
            _ => None,
        }
    }
}

/// Whether `e` is a table whose rows are those of a name or of columns alone.
fn listed(e: &Expr) -> bool {
    let plain = |e: &Expr| matches!(e, Expr::Name { .. } | Expr::Column { variation: None, .. });
    match e {
        Expr::Call { name, args, .. } => {
            ["VALUES", "DISTINCT", "ALL"]
                .iter()
                .any(|f| name.eq_ignore_ascii_case(f))
                && args.len() == 1
                && args.iter().flatten().all(plain)
        }
        e => matches!(e, Expr::Name { .. }),
    }
}

/// The measure that stands for an expression of a role.
const ASKED: &str = "bicraft_role_value";

/// A key of a table as its list writes it, its value, and that of a measure for it.
type ByKey = HashMap<String, V>;

/// One side of a condition on measures.
enum Side {
    /// By key; whether it is a sum of doubles, whose last digits depend on the order of what it adds.
    Measure(ByKey, bool),
    Value(V),
}

impl Side {
    fn of(&self, key: &str) -> V {
        match self {
            Side::Measure(by, _) => by.get(key).cloned().unwrap_or(V::Blank),
            Side::Value(v) => v.clone(),
        }
    }

    fn doubles(&self) -> bool {
        matches!(self, Side::Measure(_, true))
    }
}

/// What the sources were asked.
struct Asked {
    /// The tables read from their source, lower-cased.
    live: Vec<String>,
    /// The values by key of what was asked, by the lower-cased table and the expression.
    values: HashMap<(String, String), ByKey>,
}

impl Asked {
    /// The conditions of `e` that read a measure, each with the list that takes its place, through what joins conditions.
    fn leaves(
        &mut self,
        eng: &mut Engine<'_, '_>,
        t: (TabId, &Table),
        (e, text): (&Expr, &str),
        out: &mut Vec<(bicraft_dax::Span, String)>,
        depth: usize,
    ) -> Option<()> {
        let named = reads_measure(eng, e, 0);
        if !named && !moves_row(e, 0) {
            return Some(());
        }
        if depth > MAX_DEPTH {
            return None;
        }
        let joins = |name: &str| ["AND", "OR", "NOT"].iter().any(|j| j.eq_ignore_ascii_case(name));
        match e {
            Expr::Binary { op, lhs, rhs, .. } if op == "&&" || op == "||" => {
                self.leaves(eng, t, (lhs, text), out, depth + 1)?;
                self.leaves(eng, t, (rhs, text), out, depth + 1)
            }
            Expr::Unary { op, operand, .. } if op.eq_ignore_ascii_case("NOT") => {
                self.leaves(eng, t, (operand, text), out, depth + 1)
            }
            Expr::Call { name, args, .. } if joins(name) => {
                for a in args {
                    self.leaves(eng, t, (a.as_ref()?, text), out, depth + 1)?;
                }
                Some(())
            }
            _ => {
                match self.list(eng, t, e, text) {
                    Some(list) => out.push((dq::with_parentheses(e.span(), text)?, list)),
                    // (what names no measure may be told otherwise)
                    None if !named => {}
                    None => return None,
                }
                Some(())
            }
        }
    }

    /// The condition `e` on measures in the rows of `t`, as the list of the keys it holds for.
    fn list(&mut self, eng: &mut Engine<'_, '_>, t: (TabId, &Table), e: &Expr, text: &str) -> Option<String> {
        let (op, lhs, rhs) = match e {
            Expr::Binary { op, lhs, rhs, .. }
                if ["=", "==", "<>", "<", "<=", ">", ">="].contains(&op.as_str()) =>
            {
                (Some(op.as_str()), &**lhs, Some(&**rhs))
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("ISBLANK") => match args.as_slice() {
                [Some(a)] => (Some("=="), a, None),
                _ => return None,
            },
            // (any other condition, whole)
            _ => (None, e, None),
        };
        let (key, keys) = self.keys(eng, t.1)?;
        let a = self.side(eng, t, &key, lhs, text)?;
        let b = match rhs {
            Some(b) => self.side(eng, t, &key, b, text)?,
            None => Side::Value(V::Blank),
        };
        let doubles = a.doubles() || b.doubles();
        let lang = TextOrder::for_culture(eng.model.culture.as_deref());
        let holds = |k: &str| {
            let (a, b) = (a.of(k), b.of(k));
            let Some(op) = op else {
                return if doubles { None } else { truth(&a).ok() };
            };
            // (sums of doubles added up in another order may be on the other side of it, and a double does not tell two amounts
            // apart past 900 billion)
            if !(a.is_blank() || b.is_blank())
                && (doubles || matches!(a, V::Num(_)) || matches!(b, V::Num(_)))
                && let (Ok(Some(x)), Ok(Some(y))) = (num(&a), num(&b))
                && (x != y || doubles || x.abs() > 9e11)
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
        // (the row of the sales of no known product, which a blank names beside every number but 0 and every text but an empty
        // one: where such a key is not kept too, the list does not tell them apart)
        if holds(BLANK)? {
            let alike = |k: &&String| *k == "0" || *k == "\"\"";
            if keys.iter().filter(alike).any(|k| !kept.contains(k)) {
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
        let keys = held.iter().map(|v| named_key(v).filter(|k| k != BLANK));
        Some((column.name.clone(), keys.collect::<Option<_>>()?))
    }

    /// The values of the side `e` of a condition on `t`, by its column `key`; `text`: the filter it is written in.
    fn side(
        &mut self,
        eng: &mut Engine<'_, '_>,
        (t, table): (TabId, &Table),
        key: &str,
        e: &Expr,
        text: &str,
    ) -> Option<Side> {
        if let Some(v) = constant(eng, t, e) {
            return Some(Side::Value(v));
        }
        let mut asks = Asks {
            table,
            key,
            doubles: false,
            jumps: false,
            own: false,
            with: Vec::new(),
        };
        asks.row(eng, e, false, 0)?;
        if asks.doubles && asks.jumps {
            return None;
        }
        let (s, model) = (eng.ctx.s, eng.model);
        // (two rows of one key are two in the row, and one by the key)
        if asks.own && self.live.contains(&table.name.to_lowercase()) {
            let key = table.columns.iter().find(|c| c.name.same_name(key))?;
            dq::held_once(s, model, table, key)?;
        }
        let at = dq::with_parentheses(e.span(), text)?;
        let written = replaced(
            text.get(at.start..at.end)?,
            at.start,
            std::mem::take(&mut asks.with),
        )?;
        let asked = (table.name.to_lowercase(), written);
        if let Some(known) = self.values.get(&asked) {
            return Some(Side::Measure(known.clone(), asks.doubles));
        }
        // (a measure is asked as it is, and anything else as one of a copy of the model)
        let named = match e {
            Expr::Column {
                table: of,
                name,
                variation: None,
                ..
            } => eng.measure_def(of.as_deref(), name),
            _ => None,
        };
        let home = |model: &SemanticModel, name: &str| {
            let mut tables = model.tables.iter();
            let home = tables.find(|t| t.measures.iter().any(|m| m.name.same_name(name)));
            home.map(|t| t.name.clone())
        };
        let by_key = |model: &SemanticModel, home: &str, name: &str| {
            dq::measure_by(s, eng.ctx.st, model, (&table.name, key), (home, name), MAX_JUDGED)
        };
        let rows = match named {
            Some(def) => by_key(model, &home(model, &def.name)?, &def.name)?,
            None => {
                let mut over = model.clone();
                let first = over.tables.first_mut()?;
                first.measures.push(Measure {
                    name: ASKED.into(),
                    expression: asked.1.clone(),
                    is_hidden: true,
                    ..Measure::default()
                });
                let first = first.name.clone();
                by_key(&over, &first, ASKED)?
            }
        };
        let mut by = ByKey::with_capacity(rows.len());
        for (k, v) in rows {
            let v = match v {
                CellValue::Null | CellValue::Int(_) | CellValue::Real(_) | CellValue::Bool(_) => {
                    V::of_cell(&v)
                }
                _ => return None,
            };
            by.insert(named_key(&k)?, v);
        }
        self.values.insert(asked, by.clone());
        Some(Side::Measure(by, asks.doubles))
    }
}

/// How the blank is written in a list.
const BLANK: &str = "BLANK()";

/// A key as DAX writes it.
fn named_key(v: &CellValue) -> Option<String> {
    Some(match v {
        CellValue::Null => BLANK.to_string(),
        CellValue::Int(n) => n.to_string(),
        CellValue::Text(t) => format!("\"{}\"", t.replace('"', "\"\"")),
        _ => return None,
    })
}
