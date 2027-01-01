//! The tables a DirectQuery visual does not read that are related to those it does (G10, BIcraft's
//! own design, `preview_dq_agg.rs` and docs/formats/model-objects.md "Several facts"): the
//! purchases of a model, for a visual of its sales by product.
//!
//! Role: find relationship (direct-query)
//!
//! Such a table changes one thing of the visual: a row of it whose key no product has gives the
//! products a blank row, which a measure that has a value everywhere shows. The copy of the model
//! that holds the groups may not hold the products' own keys, and reading every purchase to learn
//! this would cost more than the visual. So its relationship is left out of the copy where that
//! blank row is not there or cannot show, and its rows are replaced by one with blank keys where
//! it is there: the source tells which from the distinct keys of both tables, kept for the session.
//! The other way round, a dimension of the sales that the visual neither reads nor filters changes
//! nothing of it: its relationship is left out too, so its rows are not read.
//!
//! An inactive relationship gives a blank row as an active one does, so it is treated alike. Between two
//! tables of the groups, whose copies do not hold its keys, it stays only where it gives one or a
//! measure activates it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bicraft_data::CellValue;
use bicraft_model::{Column, Relationship, SemanticModel, Table};
use bicraft_vertipaq::system::{EquivalenceKey, TextStorage};

use super::super::super::store::{ColData, LiteralTable, model_table};
use super::super::{Pushed, cache, key_of, learn, m_text, wrap};
use super::{Grouped, MAX_HOPS, activatable, data_column, first_column, readable};
use crate::Session;

/// What the copy does with the tables the visual does not read.
#[derive(Debug, Default)]
pub(super) struct Others<'m> {
    /// The relationships left out of the copy, by their place in the model.
    pub left_out: Vec<usize>,
    /// The tables whose rows are one row of blanks.
    pub blank: Vec<&'m Table>,
}

/// A key as the model compares it.
#[derive(PartialEq, Eq, Hash)]
pub(super) enum Id {
    Text(EquivalenceKey),
    /// A whole number, whichever type holds it: past 2^53 a double has none of its neighbours.
    Whole(i64),
    Number(u64),
}

/// How the model tells values apart.
pub(super) struct Ids(TextStorage);

impl Ids {
    pub(super) fn of(model: &SemanticModel) -> Ids {
        let culture = model.culture.as_deref().unwrap_or("en-US");
        Ids(TextStorage::for_culture(culture, true))
    }

    /// `v` as a key; `None`: a blank.
    pub(super) fn id(&self, v: &CellValue) -> Option<Id> {
        let number = |x: f64| match x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0 {
            true => Id::Whole(x as i64),
            false => Id::Number((x + 0.0).to_bits()),
        };
        Some(match v {
            CellValue::Null => return None,
            CellValue::Text(t) => Id::Text(self.0.equivalence_key(t)),
            CellValue::Int(n) => Id::Whole(*n),
            CellValue::Real(x) | CellValue::DateTime(x) => number(*x),
            CellValue::Decimal(n) => number(*n as f64 / 10_000.0),
            CellValue::Bool(b) => Id::Whole(i64::from(*b)),
        })
    }
}

/// Whether some key of `many` is blank or none of `one`, the keys compared as the model relates them.
pub(in crate::preview) fn unmatched(model: &SemanticModel, many: &[CellValue], one: &[CellValue]) -> bool {
    let ids = Ids::of(model);
    let id = |v: &CellValue| ids.id(v);
    let one: HashSet<Id> = one.iter().filter_map(id).collect();
    many.iter().any(|v| id(v).is_none_or(|v| !one.contains(&v)))
}

/// The tables related to those of `gs` that no group is of. One whose keys the source does not
/// tell is read as it is, so the dimensions it is related to keep their keys
/// (`super::Dim::keyless`). `None`: a relationship of a table of the groups may give it a blank row the visual
/// shows, and the source does not tell.
pub(super) fn of<'m>(
    s: &Session,
    model: &'m SemanticModel,
    gs: &mut [Grouped<'m>],
    pushed: &[(&Table, Vec<Pushed>)],
) -> Option<Others<'m>> {
    let within = |gs: &[Grouped<'m>], x: &Table| {
        gs.iter().any(|g| {
            std::ptr::eq(g.table, x)
                || g.dims.iter().any(|d| d.keyed && std::ptr::eq(d.table, x))
                || g.held.iter().any(|(t, _)| std::ptr::eq(*t, x))
        })
    };
    let strict = gs.iter().all(|g| g.strict);
    let activated: Vec<&Relationship> = gs
        .iter()
        .flat_map(|g| &g.parts.leaves)
        .filter_map(|l| activatable(model, l.simple.activates.as_deref()?).ok()?)
        .collect();
    // by table: its relationships, each with whether it gives a blank row
    type Links<'m> = Vec<(usize, &'m Table, Option<bool>)>;
    let mut tables: Vec<(&'m Table, Links<'m>)> = Vec::new();
    let mut out = Others::default();
    for (i, r) in model.relationships.iter().enumerate() {
        let (Some(from), Some(to)) = (model_table(model, &r.from_table), model_table(model, &r.to_table))
        else {
            continue;
        };
        let inside = within(gs, from);
        // (a measure follows the one it activates, whatever the visual reads)
        if activated.iter().any(|a| std::ptr::eq(*a, r))
            || inside == within(gs, to) && (r.is_active || !inside)
        {
            continue;
        }
        // a dimension nothing reads nor filters
        if inside && !within(gs, to) {
            // (but where `from` is a one side too, the rows of `to` without a match give it a blank row, which a value
            // that is not of the groups alone shows)
            let one = |c: &Option<String>| c.as_deref().is_some_and(|c| c.eq_ignore_ascii_case("one"));
            let filtered = pushed
                .iter()
                .any(|(x, c)| std::ptr::eq(*x, from) && !c.is_empty());
            if one(&r.from_cardinality) && !strict && !filtered {
                return None;
            }
            out.left_out.push(i);
            continue;
        }
        // a value nowhere but in the groups, or a filter sent to the dimension (which keeps no
        // blank: `super::super::text_condition`), hides the blank row
        let filtered = pushed.iter().any(|(x, c)| std::ptr::eq(*x, to) && !c.is_empty());
        let blank = if strict || filtered || many_side(model, r) {
            Some(false)
        } else {
            gives_blank(s, model, r, 0, false)
        };
        if inside {
            // (the copy's rows hold no key of it: they are the blank ones)
            if !blank? {
                out.left_out.push(i);
            }
            continue;
        }
        match tables.iter_mut().find(|(x, _)| std::ptr::eq(*x, from)) {
            Some((_, l)) => l.push((i, to, blank)),
            None => tables.push((from, vec![(i, to, blank)])),
        }
    }
    for (x, links) in tables {
        if links.iter().any(|(.., b)| b.is_none()) {
            // (the groups of the table itself hold no key of it)
            let of_groups = |to: &Table| gs.iter().any(|g| std::ptr::eq(g.table, to));
            if links.iter().any(|(_, to, b)| b.is_none() && of_groups(to)) {
                return None;
            }
            for d in gs.iter_mut().flat_map(|g| g.dims.iter_mut()) {
                d.keyless &= !links.iter().any(|(_, to, _)| std::ptr::eq(*to, d.table));
            }
            continue;
        }
        if links.iter().any(|(.., b)| *b == Some(true)) {
            out.blank.push(x);
        }
        out.left_out
            .extend(links.iter().filter(|(.., b)| *b == Some(false)).map(|(i, ..)| *i));
    }
    Some(out)
}

/// Whether the to end of the relationship `r` of `model` is many, or is not known to be one: such a relationship gives no
/// blank row.
pub(in crate::preview) fn many_side(model: &SemanticModel, r: &Relationship) -> bool {
    (r.to_cardinality.as_deref()).is_some_and(|c| c.eq_ignore_ascii_case("many"))
        || crate::storage_mode::is_limited(model, r)
}

/// Whether no row of table `t` gives a table related to it a blank row.
pub(in super::super) fn no_blank_row(s: &Session, model: &SemanticModel, t: &Table) -> bool {
    model
        .relationships
        .iter()
        .filter(|r| !many_side(model, r))
        .filter(|r| model_table(model, &r.from_table).is_some_and(|x| std::ptr::eq(x, t)))
        .all(|r| gives_blank(s, model, r, 0, false) == Some(false))
}

/// Whether relationship `r` gives its one side a blank row: a key of its many side is blank or no
/// key of the one side, or the many side has a blank row itself, `depth` tables away at most
/// [`MAX_HOPS`]. `None` when the sources do not tell.
pub(in super::super) fn gives_blank(
    s: &Session,
    model: &SemanticModel,
    r: &Relationship,
    depth: usize,
    by_row: bool,
) -> Option<bool> {
    let is = |c: &Option<String>, v: &str| c.as_deref().is_none_or(|c| c.eq_ignore_ascii_case(v));
    let (from, to) = (
        model_table(model, &r.from_table)?,
        model_table(model, &r.to_table)?,
    );
    if crate::storage_mode::is_limited(model, r) {
        return Some(false);
    }
    if depth > MAX_HOPS
        || !is(&r.from_cardinality, "many")
        || !is(&r.to_cardinality, "one")
        || !readable(s, model, from)
        || !readable(s, model, to)
    {
        return None;
    }
    let (many, one) = (data_column(from, &r.from_column)?, data_column(to, &r.to_column)?);
    let row = by_row
        .then(|| unmatched_row(s, model, (from, many), (to, one)))
        .flatten();
    let lone = match row {
        Some(lone) => lone,
        None => unmatched(model, &keys(s, model, from, many)?, &keys(s, model, to, one)?),
    };
    if lone {
        return Some(true);
    }
    for next in &model.relationships {
        if model_table(model, &next.to_table).is_some_and(|x| std::ptr::eq(x, from))
            && gives_blank(s, model, next, depth.saturating_add(1), by_row)?
        {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether a row of the first table has a key that is blank or none of the second's, as its source finds one: no key is
/// read. `None`: it does not say, or the keys are known here already, or are texts, which a model does not match as a source.
fn unmatched_row(
    s: &Session,
    model: &SemanticModel,
    (from, many): (&Table, &Column),
    (to, one): (&Table, &Column),
) -> Option<bool> {
    let whole = |c: &Column| {
        matches!(
            c.data_type,
            bicraft_model::DataType::Int64 | bicraft_model::DataType::DateTime
        )
    };
    if !whole(many) || !whole(one) || known(s, from, many) && known(s, to, one) {
        return None;
    }
    let source = |c: &Column| m_text(c.source_column.as_deref().unwrap_or(&c.name));
    let query = crate::direct_query::source_query(to)?;
    let (many, one) = (source(many), source(one));
    let cond = format!(
        "((List.Contains(Table.Column(Table.SelectRows((\n{query}\n), each [#{one}] <> null), {one}), [#{many}])) <> true)"
    );
    holds_no_row(s, model, &super::super::only(from, &cond)?).map(|none| !none)
}

/// Whether the different values of column `c` of `t` were asked for before.
fn known(s: &Session, t: &Table, c: &Column) -> bool {
    let Some(expr) = crate::direct_query::source_query(t) else {
        return false;
    };
    let column = c.source_column.clone().unwrap_or_else(|| c.name.clone());
    let group = format!("{{{}}}, {{}}", m_text(&column));
    let text = wrap(&expr, Some(std::slice::from_ref(&column)), &[], Some(&group));
    let key = key_of(s, t, &text);
    cache(s).keys.get(&key).is_some_and(Option::is_some)
}

/// The distinct values of column `c` of `t` (a blank among them), grouped by the source.
pub(in super::super) fn keys(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    c: &Column,
) -> Option<Arc<Vec<CellValue>>> {
    let expr = crate::direct_query::source_query(t)?;
    let column = c.source_column.clone().unwrap_or_else(|| c.name.clone());
    let group = format!("{{{}}}, {{}}", m_text(&column));
    let text = wrap(&expr, Some(std::slice::from_ref(&column)), &[], Some(&group));
    let key = key_of(s, t, &text);
    let known = cache(s).keys.get(&key).cloned();
    if let Some(known) = known {
        return known;
    }
    let got = first_column(s, model, t, &text, None).map(Arc::new);
    learn(s, |c| c.keys.insert(key, got.clone()));
    got
}

/// [`keys`], when there are at most `most`.
pub(in super::super) fn few_keys(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    c: &Column,
    most: usize,
) -> Option<Arc<Vec<CellValue>>> {
    let expr = crate::direct_query::source_query(t)?;
    let column = c.source_column.clone().unwrap_or_else(|| c.name.clone());
    let group = format!("{{{}}}, {{}}", m_text(&column));
    let all = wrap(&expr, Some(std::slice::from_ref(&column)), &[], Some(&group));
    // (the key first: it asks for the cache too)
    let whole = key_of(s, t, &all);
    let known = cache(s).keys.get(&whole).cloned();
    if let Some(known) = known {
        return known.filter(|k| k.len() <= most);
    }
    let key = key_of(s, t, &format!("{all}\n// {most} at most"));
    let known = cache(s).keys.get(&key).cloned();
    if let Some(known) = known {
        return known;
    }
    let got = first_column(s, model, t, &all, Some(most)).map(Arc::new);
    learn(s, |c| c.keys.insert(key, got.clone()));
    got
}

/// Whether the source of `t` holds no row; `None`: it does not say.
pub(in super::super) fn holds_no_row(s: &Session, model: &SemanticModel, t: &Table) -> Option<bool> {
    let expr = crate::direct_query::source_query(t)?;
    let text = format!("Table.FirstN(\n{expr}\n, 1)");
    let key = key_of(s, t, &text);
    let known = cache(s).keys.get(&key).cloned();
    let got = known.unwrap_or_else(|| {
        let got = first_column(s, model, t, &text, None).map(Arc::new);
        learn(s, |c| c.keys.insert(key, got.clone()));
        got
    });
    Some(got?.is_empty())
}

/// [`keys`] of column `column` of `table`, when the session reads the table from its source; the rows of that
/// one column where the source groups none (a time, of which it may hold more digits than the model).
pub(in crate::preview) fn distinct_keys(
    s: &Session,
    model: &SemanticModel,
    table: &str,
    column: &str,
) -> Option<Arc<Vec<CellValue>>> {
    let t = model_table(model, table).filter(|t| readable(s, model, t))?;
    let c = data_column(t, column)?;
    if let Some(known) = keys(s, model, t, c) {
        return Some(known);
    }
    let read = super::super::table(s, model, t, &[], Some(std::slice::from_ref(&c.name))).ok()?;
    let d = read.data.columns.get(&c.name.to_lowercase())?;
    let blank = (0..read.data.rows).any(|r| d.codes.get(r) == Some(0));
    let values = d.values.iter().skip(usize::from(!blank));
    Some(Arc::new(values.cloned().collect()))
}

/// One row of table `t`, every column blank.
pub(super) fn blank_row(t: &Table) -> Option<LiteralTable> {
    let mut columns = HashMap::new();
    for c in t
        .columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
    {
        let blank = ColData::from_stored(vec![CellValue::Null]).ok()?;
        columns.insert(c.name.to_lowercase(), Arc::new(blank));
    }
    Some(LiteralTable::of(1, columns))
}
