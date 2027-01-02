//! The first rows of a DirectQuery table asked of its source (G1114, BIcraft's own design; docs/formats/model-objects.md
//! "First rows"): See records and `EVALUATE Table` show a thousand rows of a table of millions, which was read whole.
//!
//! Role: read table row (direct-query)
//!
//! [`answer`] takes a query that gives the rows of one table, alone or under filters on columns, in no order or in that of one
//! of its columns. The source filters them, orders them and sends the first ones; another statement counts them all. The query is
//! then evaluated over these rows on a state of its own, which says each value as it would of the whole table
//! (but for a text that the source holds under several spellings: the first of those read).
//!
//! - A filter on a column of the table is sent as a visual's are ([`pushed_of`]). One on a column of a table that its rows lead
//!   to is read here first: the keys it keeps are the list sent for the relationship's column.
//! - A query whose filters or order cannot all be sent is none of these, as one of a table with calculated columns, or the
//!   statement of which the source does not run whole: the table is read as before.
//! - A source may hold "not a number", which it orders in its own way: the largest value of a column of doubles says so.

use std::collections::BTreeSet;
use std::sync::Arc;

use bicraft_data::CellValue;
use bicraft_dax::ast::{Expr, Query};
use bicraft_model::NameCase;
use bicraft_model::{Column, DataType, SemanticModel, Table};
use serde_json::{Value, json};

use super::super::State;
use super::super::filters::{CmpOp, Cond, Operand, Val};
use super::super::store::{literal_key, model_table};
use super::{
    Fetched, MAX_LISTED, Pushed, Shape, agg, cache, compared, computed_over, conjuncts, counted, isolated,
    key_of, m_text, many_side, note, pushed_of, run, runs_whole, schema, single_column, wrap,
};
use crate::Session;

/// Deepest condition read, and most relationships followed.
const MAX_DEPTH: usize = 16;

/// The connectors whose `MAX` gives a "not a number" that some row holds, or that hold none.
const TOLD_BY_MAX: &[&str] = &[
    "postgresql",
    "mysql",
    "mariadb",
    "sqlserver",
    "snowflake",
    "databricks",
    "bigquery",
];

/// How the query is evaluated over a state: its answer.
pub(in crate::preview) type Ask<'a> = dyn FnMut(&mut State) -> Option<Value> + 'a;

/// The values of the one column that a query of a model gives, [`MOST_KEYS`] at most.
pub(in crate::preview) type Keys<'a> = dyn FnMut(&mut State, &SemanticModel, &str) -> Option<Vec<Value>> + 'a;

/// One more than a list sent may hold.
pub(in crate::preview) const MOST_KEYS: usize = MAX_LISTED + 1;

/// What a list of a table's rows asks.
struct Asked<'q> {
    table: &'q str,
    /// Its filters, each as the query writes it, and whether it compares texts: `=` takes `é` for `É` in a live table, where a list
    /// of members (`TREATAS`) does not.
    filters: Vec<(Cond, &'q str, bool)>,
    /// The column it is ordered by, from the largest or not.
    order: Option<(&'q str, bool)>,
}

/// The answer to `q`, written `text`, from the first `most` rows that the source of its table sends. `keys`: the values of the one
/// column of a query. `None`: another query, or the source does not do it all.
pub(in crate::preview) fn answer(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    (q, text): (&Query, &str),
    most: usize,
    keys: &mut Keys<'_>,
    ask: &mut Ask<'_>,
) -> Option<Value> {
    let dq = &s.direct_query;
    if dq.allow.is_empty() || dq.rows_only || dq.every_column || st.security.is_some() || most == 0 {
        return None;
    }
    let asked = read(q, text)?;
    let t = model_table(model, asked.table)?;
    let held = st.literal.get(&t.name.to_lowercase());
    if !crate::storage_mode::is_direct_query(model, t)
        || crate::direct_query::runnable(s, t).is_err()
        || held.is_some_and(|(key, rows)| *key == literal_key(t) && rows.is_ok())
        || computed_over(model, t)
        || !(dq.counted || counted::large(s, model, t))
    {
        return None;
    }
    let most = most.min(dq.max_rows());
    let types = schema(s, model, t)?;
    let data = |name: &str| {
        let mut all = t.columns.iter();
        all.find(|c| c.name.same_name(name) && c.expression.is_none())
    };
    let of = |c: &Column| c.source_column.clone().unwrap_or_else(|| c.name.clone());
    let sent = |c: &Column, cond: &Cond| pushed_of(s, model, t, c, types.get(&of(c)).copied(), cond);
    let (mut conds, mut under): (Vec<Pushed>, Vec<Pushed>) = (Vec::new(), Vec::new());
    // (filters on other tables, by the relationship that leads to them, and whether the rows that lead nowhere, which are those of a
    // blank, meet them all)
    let mut led: Vec<(&bicraft_model::Relationship, Vec<&str>, bool)> = Vec::new();
    for (cond, written, compares) in &asked.filters {
        let mut parts = Vec::new();
        conjuncts(cond, &mut parts);
        for c in parts {
            let (table, column) = single_column(c)?;
            if t.name.same_name(table) {
                let column = data(column)?;
                if *compares && column.data_type == DataType::String {
                    return None;
                }
                match sent(column, c) {
                    Some(c) => conds.push(c),
                    None => {
                        let Cond::Cmp { op, right, .. } = c else {
                            return None;
                        };
                        let src = types.get(&of(column)).copied();
                        under.push(compared(&of(column), column.data_type, src, *op, right)?.0);
                    }
                }
                continue;
            }
            let via = leads(model, t, model_table(model, table)?)?;
            let blank = agg::having::holds_blank(model, c);
            match led.iter_mut().find(|(r, ..)| std::ptr::eq(*r, via)) {
                Some((_, all, met)) => {
                    *met = *met && blank;
                    if !all.contains(written) {
                        all.push(written);
                    }
                }
                None => led.push((via, vec![written], blank)),
            }
        }
    }
    // (`[c] < 3` keeps a blank, unless another condition on the column drops it: a range)
    for c in under {
        if !conds.iter().any(|x| x.column == c.column) {
            return None;
        }
        conds.push(c);
    }
    let alone = (!led.is_empty()).then(|| among(model, t));
    for (r, filters, blank) in led {
        if blank {
            return None;
        }
        let key = bicraft_daxlang::column_ref(&r.to_table, &r.to_column);
        let q = format!("EVALUATE CALCULATETABLE(DISTINCT({key}), {})", filters.join(", "));
        let found = keys(st, alone.as_ref()?, &q)?;
        if found.is_empty() || found.len() > MAX_LISTED {
            return None;
        }
        let value = |v: &Value| match v {
            Value::Number(n) => n
                .as_i64()
                .filter(|n| n.unsigned_abs() < (1 << 53))
                .map(|n| Val::Num(n as f64)),
            Value::String(x) if !x.is_empty() => Some(Val::Text(x.clone())),
            _ => None,
        };
        let c = data(&r.from_column)?;
        let listed = Cond::In {
            exprs: vec![Operand::Col {
                table: t.name.clone(),
                column: c.name.clone(),
            }],
            rows: found
                .iter()
                .map(|v| value(v).map(|v| vec![v]))
                .collect::<Option<_>>()?,
        };
        conds.push(sent(c, &listed)?);
    }
    let order = match asked.order {
        None => None,
        Some((name, desc)) => {
            let c = data(name)?;
            let src = types.get(&of(c)).copied()?;
            let ordered = matches!(
                c.data_type,
                DataType::Int64 | DataType::Decimal | DataType::Double | DataType::DateTime
            );
            if !ordered || src.ty == DataType::String || src.ty == DataType::Boolean {
                return None;
            }
            Some((of(c), desc, src.ty == DataType::Double))
        }
    };
    let (f, all) = first(s, model, t, &conds, order.as_ref(), most)?;
    let mut iso = isolated(st);
    let lower = t.name.to_lowercase();
    let rows = Ok(Arc::clone(&f.data));
    iso.literal.insert(lower.clone(), (literal_key(t), rows));
    let mut told = ask(&mut iso)?;
    let result = told.get_mut("results")?.get_mut(0)?.as_object_mut()?;
    // (every row sent is one of the query's)
    if result.get("row_count")?.as_u64()? != u64::try_from(f.data.rows).ok()? {
        return None;
    }
    let shown = f.data.rows.min(most);
    result.insert("row_count".into(), json!(all));
    result.insert("truncated".into(), json!(shown < all));
    let named = told.pointer("/direct_query/tables").and_then(Value::as_array);
    let named = named.into_iter().flatten().filter_map(|t| t["table"].as_str());
    let mut used: BTreeSet<String> = named.map(str::to_lowercase).collect();
    used.insert(lower.clone());
    let metas = std::collections::HashMap::from([(lower, Arc::clone(&f.meta))]);
    note(s, model, &mut told, &used, &metas, None);
    Some(told)
}

/// The first `most` rows of `t` under `conds`, in the order of a column, with how many there are.
fn first(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    conds: &[Pushed],
    order: Option<&(String, bool, bool)>,
    most: usize,
) -> Option<(Arc<Fetched>, usize)> {
    let expr = crate::direct_query::source_query(t)?;
    let mut text = format!(
        "let\n    bicraft_dq_all =\n{}\n,\n",
        wrap(&expr, Some(&super::source_columns(&t.columns)), conds, None)
    );
    let mut last = "bicraft_dq_all";
    if let Some((column, desc, _)) = order {
        let way = if *desc { "Descending" } else { "Ascending" };
        text.push_str(&format!(
            "    bicraft_dq_ordered = Table.Sort({last}, {{{{{}, Order.{way}}}}}),\n",
            m_text(column)
        ));
        last = "bicraft_dq_ordered";
    }
    text.push_str(&format!(
        "    bicraft_dq_first = Table.FirstN({last}, {most})\nin\n    bicraft_dq_first"
    ));
    if !runs_whole(s, model, t, &text) {
        return None;
    }
    let asks = |of: &str| {
        wrap(
            &expr,
            None,
            conds,
            Some(&format!("{{}}, {{{{\"n\", each {of}}}}}")),
        )
    };
    if let Some((column, _, true)) = order {
        if !agg::runs_on(s, t, TOLD_BY_MAX) {
            return None;
        }
        let largest = asks(&format!("List.Max([#{}])", m_text(column)));
        let largest = agg::first_column(s, model, t, &largest, None)?;
        if matches!(largest.first(), Some(CellValue::Real(x)) if !x.is_finite()) {
            return None;
        }
    }
    let all = counted::number(s, model, t, &asks("Table.RowCount(_)"))?;
    let key = key_of(s, t, &text);
    let known = cache(s).get(&key);
    let f = match known {
        Some(f) => f,
        None => {
            let f = Arc::new(run(s, model, t, &expr, &text, conds, &Shape::rows(&t.columns)).ok()?);
            cache(s).put(key, Arc::clone(&f));
            f
        }
    };
    // (rows that came or went between the two statements)
    (f.data.rows == all.min(most)).then_some((f, all))
}

/// `model` with the relationships of the tables that the rows of `t` lead to alone: whether a fact gives these a blank row is not asked,
/// which its rows would tell.
fn among(model: &SemanticModel, t: &Table) -> SemanticModel {
    let mut led: Vec<String> = vec![t.name.clone()];
    for _ in 0..MAX_DEPTH {
        let more: Vec<String> = (model.relationships.iter())
            .filter(|r| led.iter().any(|n| r.from_table.same_name(n)))
            .filter(|r| !led.iter().any(|n| r.to_table.same_name(n)))
            .map(|r| r.to_table.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        led.extend(more);
    }
    let mut out = model.clone();
    let own = led.split_off(1);
    out.relationships
        .retain(|r| own.iter().any(|n| r.from_table.same_name(n)));
    out
}

/// The one relationship of `t` by which a filter on `to` reaches its rows, where nothing else can.
fn leads<'m>(model: &'m SemanticModel, t: &Table, to: &Table) -> Option<&'m bicraft_model::Relationship> {
    let active = || model.relationships.iter().filter(|r| r.is_active);
    let both = |r: &bicraft_model::Relationship| {
        let way = r.cross_filtering_behavior.as_deref();
        way.is_some_and(|w| !w.eq_ignore_ascii_case("oneDirection"))
            || r.from_cardinality
                .as_deref()
                .is_some_and(|c| !c.eq_ignore_ascii_case("many"))
            || r.to_cardinality
                .as_deref()
                .is_some_and(|c| !c.eq_ignore_ascii_case("one"))
    };
    if active().any(both) {
        return None;
    }
    let reaches = |from: &str| {
        let (mut at, mut found) = (vec![from], 0usize);
        for _ in 0..MAX_DEPTH {
            found = found.saturating_add(at.iter().filter(|n| to.name.same_name(n)).count());
            at = active()
                .filter(|r| at.iter().any(|n| r.from_table.same_name(n)))
                .map(|r| r.to_table.as_str())
                .collect();
            if at.is_empty() || found > 1 {
                break;
            }
        }
        found
    };
    let mut led = active()
        .filter(|r| r.from_table.same_name(&t.name))
        .map(|r| (r, reaches(&r.to_table)))
        .filter(|(_, n)| *n > 0);
    match (led.next(), led.next()) {
        (Some((r, 1)), None) if !many_side(model, r) => Some(r),
        _ => None,
    }
}

/// What `q`, written `text`, asks, when it is a list of a table's rows.
fn read<'q>(q: &'q Query, text: &'q str) -> Option<Asked<'q>> {
    let [e] = q.statements.as_slice() else {
        return None;
    };
    if !q.defines.is_empty() || !e.start_at.is_empty() {
        return None;
    }
    let (table, filters) = match &e.expr {
        Expr::Name { name, .. } => (name.as_str(), &[][..]),
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("CALCULATETABLE") => {
            let (Some(Expr::Name { name, .. }), rest) = args.split_first()? else {
                return None;
            };
            (name.as_str(), rest)
        }
        _ => return None,
    };
    let filters = filters.iter().map(|f| {
        let f = f.as_ref()?;
        let span = f.span();
        let mut compares = false;
        let c = cond(f, &mut compares, 0)?;
        Some((c, text.get(span.start..span.end)?, compares))
    });
    let order = match e.order_by.as_slice() {
        [] => None,
        [k] => match &k.expr {
            Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } if t.same_name(table) => Some((name.as_str(), k.descending)),
            _ => return None,
        },
        _ => return None,
    };
    Some(Asked {
        table,
        filters: filters.collect::<Option<_>>()?,
        order,
    })
}

/// The column `e` is.
fn column(e: &Expr) -> Option<Operand> {
    match e {
        Expr::Column {
            table: Some(t),
            name,
            variation: None,
            ..
        } => Some(Operand::Col {
            table: t.clone(),
            column: name.clone(),
        }),
        _ => None,
    }
}

/// The constant that `e` is, a date of `DATE` among them.
fn constant(e: &Expr) -> Option<Val> {
    let Expr::Call { name, args, .. } = e else {
        return agg::constant(e);
    };
    let whole = |e: &Option<Expr>| match e.as_ref()? {
        Expr::Number { text, .. } => text.parse::<i64>().ok(),
        _ => None,
    };
    match args.as_slice() {
        [y, m, d] if name.eq_ignore_ascii_case("DATE") => {
            // (past a month's end, or before 1900, `DATE` has rules of its own)
            let (y, m, d) = (whole(y)?, whole(m)?, whole(d)?);
            let days = bicraft_locale::calendar::serial_of_valid(y, m, d).filter(|_| y >= 1900)?;
            Some(Val::Date(f64::from(i32::try_from(days).ok()?)))
        }
        _ => None,
    }
}

/// The filter `e` as a condition on columns (`compares`: one of texts, otherwise than by a list of members); `None`: another one.
fn cond(e: &Expr, compares: &mut bool, depth: usize) -> Option<Cond> {
    if depth > MAX_DEPTH {
        return None;
    }
    let d = depth.saturating_add(1);
    let listed = |of: &Expr, rows: &[Expr]| {
        let rows = rows.iter().map(|r| constant(r).map(|v| vec![v]));
        Some(Cond::In {
            exprs: vec![column(of)?],
            rows: rows.collect::<Option<_>>()?,
        })
    };
    match e {
        Expr::Binary { op, lhs, rhs, .. } => {
            let mut both = || {
                Some((
                    Box::new(cond(lhs, compares, d)?),
                    Box::new(cond(rhs, compares, d)?),
                ))
            };
            let op = match op.as_str() {
                "&&" => return both().map(|(a, b)| Cond::And(a, b)),
                "||" => return both().map(|(a, b)| Cond::Or(a, b)),
                "IN" => {
                    let Expr::TableCtor { rows, .. } = rhs.as_ref() else {
                        return None;
                    };
                    *compares |= rows.iter().any(|r| matches!(r, Expr::Str { .. }));
                    return listed(lhs, rows);
                }
                "=" => CmpOp::Eq,
                ">" => CmpOp::Gt,
                ">=" => CmpOp::Ge,
                "<" => CmpOp::Lt,
                "<=" => CmpOp::Le,
                _ => return None,
            };
            *compares |= matches!(rhs.as_ref(), Expr::Str { .. });
            Some(Cond::Cmp {
                op,
                left: column(lhs)?,
                right: constant(rhs)?,
            })
        }
        Expr::Call { name, args, .. } => match (name.to_ascii_uppercase().as_str(), args.as_slice()) {
            ("TREATAS", [Some(Expr::TableCtor { rows, .. }), Some(of)]) => listed(of, rows),
            // (the filter is on the columns that it lists: those the condition reads)
            ("FILTER", [Some(Expr::Call { name, args, .. }), Some(of)])
                if name.eq_ignore_ascii_case("ALL") =>
            {
                let all: Vec<Operand> = args.iter().map(|a| column(a.as_ref()?)).collect::<Option<_>>()?;
                let of = cond(of, compares, d)?;
                of.operands().iter().all(|o| all.contains(o)).then_some(of)
            }
            _ => None,
        },
        _ => None,
    }
}
