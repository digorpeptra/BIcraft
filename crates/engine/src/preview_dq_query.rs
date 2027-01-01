//! `dax.evaluate` over a DirectQuery fact answered from the groups its source sends (G1005, BIcraft's own design,
//! `preview_dq_agg.rs` and docs/formats/model-objects.md "Queries from groups").
//!
//! Role: evaluate query (direct-query)
//!
//! `EVALUATE SUMMARIZECOLUMNS(columns, filters, "name", value, …)`, alone, within `TOPN` or as `ROW("name", value)`, asks what
//! a visual of the same columns, filters and values does ([`read`]): the groups are those of such a visual. The query itself
//! is then evaluated over the copy of the model that holds them, each value a measure of the copy. It is one the copy
//! answers: its columns are keys of the groups, its filters read columns only, and its values are taken apart as a visual's.
//!
//! A table read whole before is asked nothing more, and a small one is read whole as before: it serves the queries that follow.

use bicraft_dax::Span;
use bicraft_dax::ast::{Define, Expr, Query};
use bicraft_model::{Measure, SemanticModel};
use bicraft_report::{FieldBinding, FieldRef, Visual};
use serde_json::Value;

use super::super::super::filters::{Applied, Cond, Item, Operand, Val};
use super::super::super::store::{literal_key, model_table};
use super::super::super::{PreviewLimits, State};
use super::super::counted;
use super::{Reading, composite, data_column, each_way};
use crate::Session;

/// Deepest filter read.
const MAX_DEPTH: usize = 32;

/// Evaluates a query over a state that holds the groups; `None`: not evaluated.
pub(in crate::preview) type Ask<'a> = dyn FnMut(&mut State, &Rewritten<'_>) -> Option<Value> + 'a;

/// A query whose values are measures.
pub(in crate::preview) struct Rewritten<'a> {
    pub text: &'a str,
    /// The model asked, with these measures as the query writes them, which tell the type of each value.
    pub model: &'a SemanticModel,
    /// Each value's name in the query, and its measure's.
    pub values: Vec<(&'a str, String)>,
}

/// What a query asks.
#[derive(Debug, Default, PartialEq)]
struct Asked {
    /// The columns it groups or filters by.
    columns: Vec<(String, String)>,
    /// Its values: where each stands in its text.
    values: Vec<Span>,
    names: Vec<String>,
    /// The lists of constants it filters by.
    lists: Vec<Cond>,
}

/// The answer of `ask` to the query `q`, written `text`, over the groups it needs; `None`: it is evaluated over the rows.
pub(in crate::preview) fn answer(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    (q, text): (&Query, &str),
    limits: &PreviewLimits,
    ask: &mut Ask<'_>,
) -> Option<Value> {
    let live = |t: &&bicraft_model::Table| crate::storage_mode::is_direct_query(model, t);
    if s.direct_query.allow.is_empty()
        || s.direct_query.rows_only
        || s.direct_query.every_column
        || st.security.is_some()
        || !model.tables.iter().any(|t| live(&t))
    {
        return None;
    }
    let asked = read(q)?;
    // the values, measures of the model asked
    let mut over = model.clone();
    let mut asks = String::with_capacity(text.len());
    let mut done = 0;
    let mut fields = Vec::new();
    let mut values = Vec::new();
    let bind = |field: FieldRef| FieldBinding {
        role: "Values".into(),
        field,
        ..FieldBinding::default()
    };
    for (table, column) in &asked.columns {
        let t = model_table(model, table)?;
        data_column(t, column)?;
        fields.push(bind(FieldRef::Column {
            table: t.name.clone(),
            column: column.clone(),
        }));
    }
    let home = over.tables.first_mut()?;
    for (i, at) in asked.values.iter().enumerate() {
        let name = format!("bicraft_dq_value{i}");
        asks.push_str(text.get(done..at.start)?);
        asks.push_str(&format!("[{name}]"));
        done = at.end;
        values.push((asked.names.get(i)?.as_str(), name.clone()));
        home.measures.push(Measure {
            name: name.clone(),
            expression: text.get(at.start..at.end)?.to_string(),
            is_hidden: true,
            ..Measure::default()
        });
        fields.push(bind(FieldRef::Measure {
            table: home.name.clone(),
            measure: name,
        }));
    }
    asks.push_str(text.get(done..)?);
    // (a table held whole answers without its source, and a small one is best held; no other table is asked anything)
    let named = over.tables.iter().flat_map(|t| &t.measures);
    let named: Vec<(&str, &str)> = named
        .filter(|m| values.iter().any(|(_, name)| *name == m.name))
        .map(|m| (m.name.as_str(), m.expression.as_str()))
        .collect();
    let read = |how| composite::read(&over, &named, &[], None, how);
    let parts = read(Reading::Groups).or_else(|| read(Reading::Iterated))?;
    let worth = |t: &&bicraft_model::Table| {
        let held = st.literal.get(&t.name.to_lowercase());
        let held = held.is_some_and(|(key, rows)| *key == literal_key(t) && rows.is_ok());
        live(t) && !held && (s.direct_query.counted || counted::large(s, model, t))
    };
    if !composite::aggregated(&over, &parts)?.iter().any(worth) {
        return None;
    }
    let v = Visual {
        name: "bicraft_dq_query".into(),
        visual_type: Some("tableEx".into()),
        fields,
        ..Visual::default()
    };
    let applied = Applied {
        items: asked.lists.iter().cloned().map(Item::Cond).collect(),
        ..Applied::default()
    };
    let rewritten = Rewritten {
        text: &asks,
        model: &over,
        values,
    };
    let mut ask = |iso: &mut State| ask(iso, &rewritten);
    let mut why = None;
    each_way(s, st, &over, &v, &applied, (limits, Some(&mut ask)), &mut why)
}

/// What `q` asks, when it is of the shape of a visual.
fn read(q: &Query) -> Option<Asked> {
    let [e] = q.statements.as_slice() else {
        return None;
    };
    if !e.start_at.is_empty() || !q.defines.iter().all(|d| matches!(d, Define::Measure { .. })) {
        return None;
    }
    let mut out = Asked::default();
    let grouped = table(&e.expr, &mut out, 0)?;
    // sorted by what it gives
    let given = |k: &Expr| match k {
        Expr::Column {
            table: Some(t),
            name,
            variation: None,
            ..
        } => {
            let mut own = out.columns.iter().take(grouped);
            own.any(|(x, c)| x.eq_ignore_ascii_case(t) && c.eq_ignore_ascii_case(name))
        }
        Expr::Column {
            table: None, name, ..
        } => out.names.iter().any(|n| n.eq_ignore_ascii_case(name)),
        _ => false,
    };
    let sorts = e.order_by.iter().all(|k| given(&k.expr));
    (sorts && !out.values.is_empty()).then_some(out)
}

/// Reads the table `e` gives into `out`; the number of its columns that are the model's.
fn table(e: &Expr, out: &mut Asked, depth: usize) -> Option<usize> {
    let Expr::Call { name, args, .. } = e else {
        return None;
    };
    let args: Vec<&Expr> = args.iter().map(Option::as_ref).collect::<Option<_>>()?;
    let mut rest = args.iter().copied().peekable();
    match name.to_ascii_uppercase().as_str() {
        "TOPN" if depth == 0 => {
            rest.next()?.constant_number()?;
            let grouped = table(rest.next()?, out, 1)?;
            // (the columns it gives, and the order of each)
            let own = |x: &Expr| match x {
                Expr::Column {
                    table: Some(t), name, ..
                } => {
                    let mut own = out.columns.iter().take(grouped);
                    own.any(|(x, c)| x.eq_ignore_ascii_case(t) && c.eq_ignore_ascii_case(name))
                }
                Expr::Column {
                    table: None, name, ..
                } => out.names.iter().any(|n| n.eq_ignore_ascii_case(name)),
                Expr::Name { name, .. } => ["ASC", "DESC"].iter().any(|k| k.eq_ignore_ascii_case(name)),
                Expr::Number { .. } => true,
                _ => false,
            };
            rest.all(own).then_some(grouped)
        }
        "ROW" => {
            values(rest, out)?;
            Some(0)
        }
        "SUMMARIZECOLUMNS" => {
            while let Some(Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            }) = rest.peek()
            {
                out.columns.push((t.clone(), name.clone()));
                rest.next();
            }
            let grouped = out.columns.len();
            while let Some(e @ Expr::Call { .. }) = rest.peek() {
                filter(e, out)?;
                rest.next();
            }
            values(rest, out)?;
            Some(grouped)
        }
        _ => None,
    }
}

/// Reads `"name", value, …`.
fn values<'e>(mut rest: impl Iterator<Item = &'e Expr>, out: &mut Asked) -> Option<()> {
    while let Some(name) = rest.next() {
        let Expr::Str { value, .. } = name else {
            return None;
        };
        out.names.push(value.clone());
        out.values.push(rest.next()?.span());
    }
    Some(())
}

/// Reads the filter `e`: a list of constants (`TREATAS({…}, t[c])`), or a table of columns alone.
fn filter(e: &Expr, out: &mut Asked) -> Option<()> {
    let Expr::Call { name, args, .. } = e else {
        return None;
    };
    if name.eq_ignore_ascii_case("KEEPFILTERS")
        && let [Some(of)] = args.as_slice()
    {
        return filter(of, out);
    }
    if name.eq_ignore_ascii_case("TREATAS")
        && let [
            Some(Expr::TableCtor { rows, .. }),
            Some(Expr::Column {
                table: Some(t), name, ..
            }),
        ] = args.as_slice()
    {
        let of = Operand::Col {
            table: t.clone(),
            column: name.clone(),
        };
        if let Some(rows) = rows.iter().map(|r| constant(r).map(|v| vec![v])).collect() {
            out.lists.push(Cond::In {
                exprs: vec![of],
                rows,
            });
        }
    }
    columns_of(e, out, 0)
}

/// A constant a list may hold.
fn constant(e: &Expr) -> Option<Val> {
    match e {
        Expr::Str { value, .. } => Some(Val::Text(value.clone())),
        Expr::Bool { value, .. } => Some(Val::Bool(*value)),
        Expr::Date { serial, .. } => Some(Val::Date(*serial)),
        _ => e.constant_number().map(Val::Num),
    }
}

/// The columns `e`, a filter, names; `None`: it holds what is not a column, a constant or a comparison of them.
fn columns_of(e: &Expr, out: &mut Asked, depth: usize) -> Option<()> {
    const TAKEN: &[&str] = &[
        "ALL",
        "AND",
        "BLANK",
        "DATE",
        "DISTINCT",
        "FILTER",
        "KEEPFILTERS",
        "NOT",
        "OR",
        "TREATAS",
        "VALUES",
    ];
    if depth > MAX_DEPTH {
        return None;
    }
    let mut of = |e: &Expr| columns_of(e, out, depth.saturating_add(1));
    match e {
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => Some(()),
        Expr::Column {
            table: Some(t),
            name,
            variation: None,
            ..
        } => {
            let c = (t.clone(), name.clone());
            if !out.columns.contains(&c) {
                out.columns.push(c);
            }
            Some(())
        }
        Expr::Unary { operand, .. } => of(operand),
        Expr::Binary { lhs, rhs, .. } => of(lhs).and_then(|()| of(rhs)),
        Expr::Chain { operands, .. } => operands.iter().try_for_each(of),
        Expr::TableCtor { rows: items, .. } | Expr::Tuple { items, .. } => items.iter().try_for_each(of),
        Expr::Call { name, args, .. } if TAKEN.contains(&name.to_ascii_uppercase().as_str()) => {
            args.iter().try_for_each(|a| of(a.as_ref()?))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(q: &str) -> Option<Asked> {
        let (parsed, wrong) = bicraft_dax::parse_query(q);
        assert!(wrong.is_empty(), "{q}: {wrong:?}");
        read(&parsed.unwrap())
    }

    /// A query is taken when a visual could ask it: what a filter or a sort reads beside is left to the rows.
    #[test]
    fn queries_of_the_shape_of_a_visual_are_read() {
        let q = "EVALUATE TOPN(3, SUMMARIZECOLUMNS(D[a], TREATAS({1, 2}, D[b]), \"x\", SUM(S[c]), \"y\", [m]), [x], DESC) ORDER BY [x], D[a]";
        let a = asked(q).unwrap();
        let columns: Vec<&str> = a.columns.iter().map(|(_, c)| c.as_str()).collect();
        assert_eq!((columns, a.lists.len()), (vec!["a", "b"], 1));
        let values: Vec<&str> = a.values.iter().map(|v| &q[v.start..v.end]).collect();
        assert_eq!(values, ["SUM(S[c])", "[m]"]);
        for q in [
            "EVALUATE S",
            "EVALUATE SUMMARIZECOLUMNS(D[a])",
            "EVALUATE SUMMARIZECOLUMNS(D[a], FILTER(S, S[c] > 1), \"x\", [m])",
            "EVALUATE SUMMARIZECOLUMNS(D[a], FILTER(VALUES(D[a]), [m] > 1), \"x\", [m])",
            "EVALUATE SUMMARIZECOLUMNS(D[a], \"x\", [m]) ORDER BY D[b]",
            "EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(D[a], \"t\"), \"x\", [m])",
            "DEFINE VAR v = 1 EVALUATE ROW(\"x\", [m] + v)",
            "EVALUATE ROW(\"x\", [m]) EVALUATE ROW(\"y\", [m])",
        ] {
            assert_eq!(asked(q), None, "{q}");
        }
    }
}
