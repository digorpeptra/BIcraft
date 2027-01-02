//! `dax.evaluate` over a DirectQuery fact answered from the groups its source sends (G1005, BIcraft's own design,
//! `preview_dq_agg.rs` and docs/formats/model-objects.md "Queries from groups").
//!
//! Role: evaluate query (direct-query)
//!
//! `EVALUATE SUMMARIZECOLUMNS(columns, filters, "name", value, …)`, alone, within `TOPN` or as `ROW("name", value)`, asks what
//! a visual of the same columns, filters and values does ([`read`]): the groups are those of such a visual. The query itself
//! is then evaluated over the copy of the model that holds them, each value a measure of the copy. It is one the copy
//! answers: its columns are keys of the groups, its filters read columns only, and its values are taken apart as a visual's.
//! So do `SUMMARIZE(table, columns, "name", value, …)`, where the table is the one its values aggregate, and `ADDCOLUMNS` of such a
//! combination or of the values of columns, within `FILTER`, `CALCULATETABLE` and `TOPN`. `UNION` and `GENERATE` of such tables
//! ask for the groups of all their columns together, of which each table of the query is then a grouping ([`several`]).
//!
//! Any other query is evaluated over the rows, of which it reads the columns it names ([`columns`]) where no table is asked for
//! as it is.
//!
//! A table read whole before is asked nothing more, and a small one is read whole as before: it serves the queries that follow.

use std::collections::HashMap;

use bicraft_dax::ast::{Define, Expr, Query};
use bicraft_dax::{Span, TokenKind};
use bicraft_model::{Measure, NameCase, SemanticModel};
use bicraft_report::{FieldBinding, FieldRef, Visual};
use serde_json::Value;

use super::super::super::filters::{Applied, Cond, Item, Operand, Val};
use super::super::super::store::{literal_key, model_table};
use super::super::super::{PreviewLimits, State};
use super::super::counted;
use super::{Reading, composite, data_column, each_way, items};
use crate::Session;

/// Deepest filter read.
const MAX_DEPTH: usize = 32;
/// Most `FILTER` and `CALCULATETABLE` a query is read within.
const MAX_WITHIN: usize = 4;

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
    /// The table whose combinations of the columns it lists, if it does.
    rows_of: Option<String>,
    /// Whether it lists the values of columns, which have a row whatever the values beside them.
    every: bool,
    /// Whether some value is not that of the filters a row becomes ([`moved`]).
    unmoved: bool,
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
        || st.held_to_roles()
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
        let at = with_parentheses(*at, text)?;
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
    if asked.every {
        // (a value that every row has, by which the tables of the columns are read whole)
        let name = "bicraft_dq_every".to_string();
        home.measures.push(Measure {
            name: name.clone(),
            expression: "0".into(),
            is_hidden: true,
            ..Measure::default()
        });
        fields.push(bind(FieldRef::Measure {
            table: home.name.clone(),
            measure: name,
        }));
    }
    // (nor is the value of a query a reference to a measure, which alone a calculation item changes)
    let of_query = Visual {
        fields: fields.clone(),
        ..Visual::default()
    };
    let lists = Applied {
        items: asked.lists.iter().cloned().map(Item::Cond).collect(),
        ..Applied::default()
    };
    if items::apply(&over, &of_query, &lists) {
        return None;
    }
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
    let aggregated = composite::aggregated(&over, &parts)?;
    if !aggregated.iter().any(worth) {
        return None;
    }
    // (the groups are those of one table's rows, by its active relationships)
    if let Some(of) = &asked.rows_of
        && !(aggregated.iter().all(|t| t.name.same_name(of))
            && parts.leaves.iter().all(|l| l.simple.activates.is_none()))
    {
        return None;
    }
    let v = Visual {
        name: "bicraft_dq_query".into(),
        visual_type: Some("tableEx".into()),
        fields,
        ..Visual::default()
    };
    let rewritten = Rewritten {
        text: &asks,
        model: &over,
        values,
    };
    let mut ask = |iso: &mut State| ask(iso, &rewritten);
    let mut why = None;
    each_way(s, st, &over, &v, &lists, (limits, Some(&mut ask)), &mut why)
}

/// The columns the query `text` names of each large live table of `model`, by lower-cased name, where that leaves some out and no
/// such table is asked for as it is: its rows are then read without the others ([`super::super::wanted`]). `None`: every table is
/// to be read whole.
pub(in crate::preview) fn columns(
    s: &Session,
    st: &State,
    model: &SemanticModel,
    text: &str,
) -> Option<HashMap<String, Vec<String>>> {
    if s.direct_query.allow.is_empty()
        || s.direct_query.rows_only
        || s.direct_query.every_column
        || st.held_to_roles()
    {
        return None;
    }
    let mut dax = super::super::items_of(model);
    dax.push(text.to_lowercase());
    let mut out = super::super::wanted(model, "", &dax);
    if out.is_empty() {
        return None;
    }
    let said = said(text);
    out.retain(|t, _| {
        let Some(table) = model_table(model, t) else {
            return false;
        };
        let held = st.literal.get(t);
        let held = held.is_some_and(|(key, rows)| *key == literal_key(table) && rows.is_ok());
        said.iter().any(|(x, _)| table.name.same_name(x))
            && !held
            && (s.direct_query.counted || counted::large(s, model, table))
    });
    let whole = said
        .iter()
        .any(|(t, whole)| *whole && out.keys().any(|k| k.same_name(t)));
    (!out.is_empty() && !whole).then_some(out)
}

/// The tables `text` names, each with whether its rows are asked for as they are: where no function that reads some of their
/// columns takes them.
fn said(text: &str) -> Vec<(String, bool)> {
    const OF_COLUMNS: &[&str] = &[
        "ALL",
        "ALLEXCEPT",
        "ALLSELECTED",
        "AVERAGEX",
        "CALCULATE",
        "CONCATENATEX",
        "COUNTAX",
        "COUNTROWS",
        "COUNTX",
        "GROUPBY",
        "ISEMPTY",
        "MAXX",
        "MEDIANX",
        "MINX",
        "PRODUCTX",
        "REMOVEFILTERS",
        "SELECTCOLUMNS",
        "STDEVX.P",
        "STDEVX.S",
        "SUMMARIZE",
        "SUMMARIZECOLUMNS",
        "SUMX",
        "VARX.P",
        "VARX.S",
    ];
    // (what they give is asked for by what takes them)
    const THROUGH: &[&str] = &["CALCULATETABLE", "FILTER", "KEEPFILTERS"];
    let tokens = bicraft_dax::tokenize(text);
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut within: Vec<Option<&str>> = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        let next = tokens.get(i.saturating_add(1)).map(|t| &t.kind);
        match &t.kind {
            TokenKind::LParen => {
                let before = i.checked_sub(1).and_then(|i| tokens.get(i)).map(|t| &t.kind);
                within.push(match before {
                    Some(TokenKind::Ident(f)) => Some(f.as_str()),
                    _ => None,
                });
            }
            TokenKind::RParen => {
                within.pop();
            }
            TokenKind::Ident(n) | TokenKind::QuotedTable(n) if next != Some(&TokenKind::LParen) => {
                let is = |of: &[&str], f: &str| of.iter().any(|x| x.eq_ignore_ascii_case(f));
                let taken = within.iter().rev().flatten().find(|f| !is(THROUGH, f));
                let columns = matches!(next, Some(TokenKind::Bracket(_)));
                out.push((n.clone(), !columns && !taken.is_some_and(|f| is(OF_COLUMNS, f))));
            }
            _ => {}
        }
    }
    out
}

/// The place `at` of an expression of `text` with the parentheses it needs: that of `([a] + [b]) * 2` begins after the first one.
pub(in crate::preview) fn with_parentheses(at: Span, text: &str) -> Option<Span> {
    let tokens = bicraft_dax::tokenize(text);
    let first = tokens.iter().position(|t| t.span.start >= at.start)?;
    let after = (tokens.iter().skip(first)).take_while(|t| t.span.end <= at.end && t.kind != TokenKind::Eof);
    let after = first.checked_add(after.count())?;
    // (those closed and not opened in it, then those opened and not closed)
    let (mut closed, mut open) = (0usize, 0usize);
    for t in tokens.get(first..after)? {
        match t.kind {
            TokenKind::LParen => open += 1,
            TokenKind::RParen if open == 0 => closed += 1,
            TokenKind::RParen => open -= 1,
            _ => {}
        }
    }
    let (first, last) = (first.checked_sub(closed)?, after.checked_add(open)?);
    let (before, behind) = (tokens.get(first..first + closed)?, tokens.get(after..last)?);
    let all = before.iter().all(|t| t.kind == TokenKind::LParen)
        && behind.iter().all(|t| t.kind == TokenKind::RParen);
    let start = before.first().map_or(at.start, |t| t.span.start);
    let end = behind.last().map_or(at.end, |t| t.span.end);
    all.then_some(Span { start, end })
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
        // (a column of several tables has no table, and the name of the first's)
        Expr::Column {
            table: None, name, ..
        } => {
            let mut own = out.columns.iter().take(grouped).map(|(_, c)| c);
            out.names
                .iter()
                .chain(own.by_ref())
                .any(|n| n.eq_ignore_ascii_case(name))
        }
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
        "TOPN" if depth < MAX_WITHIN => {
            rest.next()?.constant_number()?;
            let grouped = table(rest.next()?, out, depth.saturating_add(1))?;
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
        // (of what it gives alone: each row is whole)
        "FILTER" if depth < MAX_WITHIN => {
            let grouped = table(rest.next()?, out, depth.saturating_add(1))?;
            let keeps = rest.next()?;
            (rest.next().is_none() && of_given(keeps, out, grouped, 0)).then_some(grouped)
        }
        "CALCULATETABLE" if depth < MAX_WITHIN => {
            let grouped = table(rest.next()?, out, depth.saturating_add(1))?;
            for e in rest {
                match e {
                    Expr::Call { .. } => filter(e, out)?,
                    _ => columns_of(e, out, 0)?,
                }
            }
            Some(grouped)
        }
        "UNION" | "GENERATE" | "GENERATEALL" if depth < MAX_WITHIN => several(name, &args, out, depth),
        "SUMMARIZE" => {
            listed(e, out)?;
            let grouped = out.columns.len();
            let given = args.get(grouped.checked_add(1)?..)?;
            valued(given, out, |_| true).then_some(grouped)
        }
        "ADDCOLUMNS" => {
            let rows = rest.next()?;
            listed(rows, out)?;
            let grouped = out.columns.len();
            // (nothing but columns)
            let alone = match rows {
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("SUMMARIZE") => {
                    args.len() == grouped.checked_add(1)?
                }
                _ => true,
            };
            (alone && valued(args.get(1..)?, out, |v| moved(v, 0))).then_some(grouped)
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

/// Reads `UNION` of tables, or `GENERATE` of one for each row of another, into `out`; the number of their columns that are the
/// model's. Each table is a grouping of the groups by the columns of all of them.
fn several(name: &str, args: &[&Expr], out: &mut Asked, depth: usize) -> Option<usize> {
    let union = name.eq_ignore_ascii_case("UNION");
    if args.len() < 2 || !union && args.len() != 2 {
        return None;
    }
    let mut each = Vec::with_capacity(args.len());
    for e in args {
        let mut one = Asked::default();
        let grouped = match table(e, &mut one, depth.saturating_add(1)) {
            Some(grouped) => grouped,
            None => {
                one = Asked::default();
                columns_alone(e, &mut one)?
            }
        };
        each.push((one, grouped));
    }
    let (first, others) = each.split_first()?;
    let alike = |(x, n): &(Asked, usize)| *n == first.1 && x.names.len() == first.0.names.len();
    // (a value is a measure once it is asked for, which takes the filters of the row around it)
    if union && !others.iter().all(alike) || !union && others.iter().any(|(x, _)| x.unmoved) {
        return None;
    }
    // (a list goes to the source where it filters every table)
    let lists = first.0.lists.iter();
    out.lists = lists
        .filter(|l| union && others.iter().all(|(x, _)| x.lists.contains(l)))
        .cloned()
        .collect();
    // (the columns given first)
    let heads = each.iter().flat_map(|(x, n)| x.columns.iter().take(*n));
    let all = heads.chain(each.iter().flat_map(|(x, _)| &x.columns));
    for c in all {
        if !out.columns.contains(c) {
            out.columns.push(c.clone());
        }
    }
    let grouped = match union {
        true => first.1,
        false => each.iter().map(|(_, n)| n).sum(),
    };
    let named: Vec<String> = first.0.names.clone();
    for (x, _) in each {
        if x.rows_of.is_some() && out.rows_of.is_some() && x.rows_of != out.rows_of {
            return None;
        }
        out.rows_of = out.rows_of.take().or(x.rows_of);
        out.every |= x.every;
        out.unmoved |= x.unmoved;
        out.values.extend(x.values);
        // (a column of a union has the name that the first table gives it)
        out.names.extend(if union { named.clone() } else { x.names });
    }
    (grouped <= out.columns.len()).then_some(grouped)
}

/// Reads a table of columns alone: their combinations, or their values.
fn columns_alone(e: &Expr, out: &mut Asked) -> Option<usize> {
    listed(e, out)?;
    let grouped = out.columns.len();
    let named = match e {
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("SUMMARIZE") => {
            args.len() != grouped.checked_add(1)?
        }
        _ => false,
    };
    (!named).then_some(grouped)
}

/// Reads the rows `ADDCOLUMNS` takes: the combinations of columns in a table, or the values of columns.
fn listed(e: &Expr, out: &mut Asked) -> Option<()> {
    let Expr::Call { name, args, .. } = e else {
        return None;
    };
    let mut args = args.iter().map(Option::as_ref);
    let column = |e: &Expr| match e {
        Expr::Column {
            table: Some(t),
            name,
            variation: None,
            ..
        } => Some((t.clone(), name.clone())),
        _ => None,
    };
    match name.to_ascii_uppercase().as_str() {
        "SUMMARIZE" => {
            let Expr::Name { name, .. } = args.next()?? else {
                return None;
            };
            out.rows_of = Some(name.clone());
            for c in args.map_while(|a| column(a?)) {
                if out.columns.contains(&c) {
                    return None;
                }
                out.columns.push(c);
            }
            (!out.columns.is_empty()).then_some(())
        }
        "VALUES" | "DISTINCT" => {
            let c = column(args.next()??)?;
            if args.next().is_some() || out.columns.contains(&c) {
                return None;
            }
            out.every = true;
            out.columns.push(c);
            Some(())
        }
        "CROSSJOIN" => {
            for a in args {
                let a = a?;
                let values = matches!(a, Expr::Call { name, .. }
                    if name.eq_ignore_ascii_case("VALUES") || name.eq_ignore_ascii_case("DISTINCT"));
                values.then(|| listed(a, out))??;
            }
            out.every.then_some(())
        }
        _ => None,
    }
}

/// Whether the value `e`, of a row, is that of the filters the row becomes: each measure or `CALCULATE` in it takes the row's.
fn moved(e: &Expr, depth: usize) -> bool {
    const PURE: &[&str] = &[
        "ABS", "AND", "COALESCE", "DIVIDE", "IF", "INT", "ISBLANK", "MOD", "NOT", "OR", "ROUND", "SIGN",
        "SQRT", "SWITCH",
    ];
    if depth > MAX_DEPTH {
        return false;
    }
    let of = |e: &Expr| moved(e, depth.saturating_add(1));
    match e {
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
        Expr::Column {
            table: None,
            variation: None,
            ..
        } => true,
        Expr::Unary { operand, .. } => of(operand),
        Expr::Binary { lhs, rhs, .. } => of(lhs) && of(rhs),
        Expr::Chain { operands, .. } => operands.iter().all(of),
        Expr::Call { name, args, .. } => {
            name.eq_ignore_ascii_case("CALCULATE")
                || PURE.iter().any(|p| p.eq_ignore_ascii_case(name)) && args.iter().flatten().all(of)
        }
        _ => false,
    }
}

/// Whether the condition `e` reads only what the table gives: its first `grouped` columns, and its values by their names.
fn of_given(e: &Expr, out: &Asked, grouped: usize, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let of = |e: &Expr| of_given(e, out, grouped, depth.saturating_add(1));
    match e {
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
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
        Expr::Unary { operand, .. } => of(operand),
        Expr::Binary { lhs, rhs, .. } => of(lhs) && of(rhs),
        Expr::Chain { operands, .. } => operands.iter().all(of),
        Expr::Call { name, args, .. } => {
            ["AND", "BLANK", "ISBLANK", "NOT", "OR"]
                .iter()
                .any(|p| p.eq_ignore_ascii_case(name))
                && args.iter().flatten().all(of)
        }
        _ => false,
    }
}

/// Reads `"name", value, …` of each row of a table, each value one that `takes` says; whether they are of that shape.
fn valued(given: &[&Expr], out: &mut Asked, takes: impl Fn(&Expr) -> bool) -> bool {
    !given.is_empty()
        && given.iter().skip(1).step_by(2).all(|v| takes(v))
        && values(given.iter().copied(), out).is_some()
}

/// Reads `"name", value, …`.
fn values<'e>(mut rest: impl Iterator<Item = &'e Expr>, out: &mut Asked) -> Option<()> {
    while let Some(name) = rest.next() {
        let Expr::Str { value, .. } = name else {
            return None;
        };
        out.names.push(value.clone());
        let value = rest.next()?;
        out.unmoved |= !moved(value, 0);
        out.values.push(value.span());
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
pub(in super::super) fn constant(e: &Expr) -> Option<Val> {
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
        // the combinations of a table's columns, and the values of columns, which each have a row
        let listed = [
            (
                "EVALUATE SUMMARIZE(S, D[a], S[b], \"x\", SUM(S[c]))",
                Some((true, false)),
            ),
            (
                "EVALUATE SUMMARIZE(S, D[a], S[b], \"x\", [m])",
                Some((true, false)),
            ),
            (
                "EVALUATE ADDCOLUMNS(SUMMARIZE(S, D[a]), \"x\", [m] / 2)",
                Some((true, false)),
            ),
            (
                "EVALUATE FILTER(ADDCOLUMNS(VALUES(D[a]), \"x\", CALCULATE(SUM(S[c]))), [x] > 1 && D[a] <> 2) ORDER BY [x]",
                Some((false, true)),
            ),
            (
                "EVALUATE CALCULATETABLE(ADDCOLUMNS(CROSSJOIN(VALUES(D[a]), VALUES(D[b])), \"x\", [m]), D[c] = 1)",
                Some((false, true)),
            ),
            (
                "EVALUATE UNION(SUMMARIZECOLUMNS(D[a], \"x\", [m]), ADDCOLUMNS(VALUES(D[b]), \"y\", [n])) ORDER BY [x]",
                Some((false, true)),
            ),
            (
                "EVALUATE GENERATE(SUMMARIZE(S, D[a]), TOPN(2, ADDCOLUMNS(VALUES(D[b]), \"x\", [m]), [x]))",
                Some((true, true)),
            ),
            (
                "EVALUATE GENERATE(VALUES(D[a]), ROW(\"x\", [m], \"y\", CALCULATE(SUM(S[c]))))",
                Some((false, true)),
            ),
            // (the sum of every row, beside each)
            ("EVALUATE GENERATE(VALUES(D[a]), ROW(\"x\", SUM(S[c])))", None),
            (
                "EVALUATE UNION(SUMMARIZE(S, D[a], \"x\", [m]), SUMMARIZE(T, D[a], \"x\", [m]))",
                None,
            ),
            (
                "EVALUATE UNION(SUMMARIZE(S, D[a], \"x\", [m]), ROW(\"x\", [m]))",
                None,
            ),
            ("EVALUATE ADDCOLUMNS(VALUES(D[a]), \"x\", SUM(S[c]))", None),
            ("EVALUATE ADDCOLUMNS(ALL(D[a]), \"x\", [m])", None),
            (
                "EVALUATE ADDCOLUMNS(SUMMARIZE(S, D[a], \"y\", [m]), \"x\", [m])",
                None,
            ),
            (
                "EVALUATE FILTER(ADDCOLUMNS(VALUES(D[a]), \"x\", [m]), D[b] = 1)",
                None,
            ),
        ];
        for (q, want) in listed {
            let got = asked(q).map(|a| (a.rows_of.is_some(), a.every));
            assert_eq!(got, want, "{q}");
        }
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

    /// A list goes to the source with the groups of several tables where it filters each of them.
    #[test]
    fn a_list_of_one_table_of_a_union_is_not_sent() {
        let of = |second: &str| {
            let first = "SUMMARIZECOLUMNS(D[a], TREATAS({1}, D[b]), \"x\", [m])";
            let q = format!("EVALUATE UNION({first}, SUMMARIZECOLUMNS(D[a], {second}\"x\", [m]))");
            asked(&q).unwrap().lists.len()
        };
        assert_eq!(
            (of("TREATAS({1}, D[b]), "), of("TREATAS({2}, D[b]), "), of("")),
            (1, 0, 0)
        );
    }

    /// A table whose rows a query gives, or compares whole, is read whole.
    #[test]
    fn tables_asked_for_as_they_are_are_told_apart() {
        for (q, whole) in [
            ("EVALUATE SUMMARIZE(S, D[a], \"x\", SUM(S[c]))", false),
            ("EVALUATE ROW(\"x\", SUMX(FILTER(S, S[a] > 1), S[c]))", false),
            (
                "EVALUATE ROW(\"x\", CALCULATE([m], FILTER('S', S[a] > 1)))",
                false,
            ),
            ("EVALUATE S", true),
            ("EVALUATE FILTER(S, S[a] > 1)", true),
            ("EVALUATE TOPN(3, CALCULATETABLE(S, D[a] = 1), S[c])", true),
            ("EVALUATE ROW(\"x\", COUNTROWS(DISTINCT('S')))", true),
        ] {
            let told = said(q).iter().any(|(t, whole)| t == "S" && *whole);
            assert_eq!(told, whole, "{q}");
        }
    }
}
