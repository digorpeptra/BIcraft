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

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bicraft_data::CellValue;
use bicraft_model::{Column, Relationship, SemanticModel, Table};
use bicraft_vertipaq::system::{EquivalenceKey, TextStorage};

use super::super::super::store::{ColData, LiteralTable, model_table};
use super::super::{Pushed, cache, key_of, m_text, wrap};
use super::{Grouped, MAX_HOPS, data_column, first_column, readable};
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
enum Id {
    Text(EquivalenceKey),
    Number(u64),
}

/// The tables related to those of `gs` that no group is of. One whose keys the source does not
/// tell is read as it is, so the dimensions it is related to keep their keys
/// (`super::Dim::keyless`).
pub(super) fn of<'m>(
    s: &Session,
    model: &'m SemanticModel,
    gs: &mut [Grouped<'m>],
    pushed: &[(&Table, Vec<Pushed>)],
) -> Others<'m> {
    let within = |gs: &[Grouped<'m>], x: &Table| {
        gs.iter()
            .any(|g| std::ptr::eq(g.table, x) || g.dims.iter().any(|d| d.keyed && std::ptr::eq(d.table, x)))
    };
    let strict = gs.iter().all(|g| g.strict);
    // by table: its relationships, each with whether it gives a blank row
    type Links<'m> = Vec<(usize, &'m Table, Option<bool>)>;
    let mut tables: Vec<(&'m Table, Links<'m>)> = Vec::new();
    let mut out = Others::default();
    for (i, r) in model
        .relationships
        .iter()
        .enumerate()
        .filter(|(_, r)| r.is_active)
    {
        let (Some(from), Some(to)) = (model_table(model, &r.from_table), model_table(model, &r.to_table))
        else {
            continue;
        };
        if within(gs, from) == within(gs, to) {
            continue;
        }
        // a dimension nothing reads nor filters
        if within(gs, from) {
            out.left_out.push(i);
            continue;
        }
        // a value nowhere but in the groups, or a filter sent to the dimension (which keeps no
        // blank: `super::super::text_condition`), hides the blank row
        let filtered = pushed.iter().any(|(x, c)| std::ptr::eq(*x, to) && !c.is_empty());
        let blank = if strict || filtered {
            Some(false)
        } else {
            gives_blank(s, model, r, 0)
        };
        match tables.iter_mut().find(|(x, _)| std::ptr::eq(*x, from)) {
            Some((_, l)) => l.push((i, to, blank)),
            None => tables.push((from, vec![(i, to, blank)])),
        }
    }
    for (x, links) in tables {
        if links.iter().any(|(.., b)| b.is_none()) {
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
    out
}

/// Whether relationship `r` gives its one side a blank row: a key of its many side is blank or no
/// key of the one side, or the many side has a blank row itself, `depth` tables away at most
/// [`MAX_HOPS`]. `None` when the sources do not tell.
fn gives_blank(s: &Session, model: &SemanticModel, r: &Relationship, depth: usize) -> Option<bool> {
    let is = |c: &Option<String>, v: &str| c.as_deref().is_none_or(|c| c.eq_ignore_ascii_case(v));
    let (from, to) = (
        model_table(model, &r.from_table)?,
        model_table(model, &r.to_table)?,
    );
    if depth > MAX_HOPS
        || !is(&r.from_cardinality, "many")
        || !is(&r.to_cardinality, "one")
        || !readable(s, model, from)
        || !readable(s, model, to)
    {
        return None;
    }
    let storage = TextStorage::for_culture(model.culture.as_deref().unwrap_or("en-US"), true);
    let id = |v: &CellValue| match v {
        CellValue::Null => None,
        CellValue::Text(t) => Some(Id::Text(storage.equivalence_key(t))),
        CellValue::Int(n) => Some(Id::Number((*n as f64).to_bits())),
        CellValue::Real(x) | CellValue::DateTime(x) => Some(Id::Number((x + 0.0).to_bits())),
        CellValue::Decimal(n) => Some(Id::Number((*n as f64 / 10_000.0).to_bits())),
        CellValue::Bool(b) => Some(Id::Number(u64::from(*b))),
    };
    let many = keys(s, model, from, data_column(from, &r.from_column)?)?;
    let one: HashSet<Option<Id>> = keys(s, model, to, data_column(to, &r.to_column)?)?
        .iter()
        .map(id)
        .collect();
    if many.iter().any(|v| {
        let v = id(v);
        v.is_none() || !one.contains(&v)
    }) {
        return Some(true);
    }
    for next in model.relationships.iter().filter(|r| r.is_active) {
        if model_table(model, &next.to_table).is_some_and(|x| std::ptr::eq(x, from))
            && gives_blank(s, model, next, depth.saturating_add(1))?
        {
            return Some(true);
        }
    }
    Some(false)
}

/// The distinct values of column `c` of `t` (a blank among them), grouped by the source.
pub(super) fn keys(s: &Session, model: &SemanticModel, t: &Table, c: &Column) -> Option<Arc<Vec<CellValue>>> {
    let expr = crate::direct_query::source_query(t)?;
    let column = c.source_column.clone().unwrap_or_else(|| c.name.clone());
    let group = format!("{{{}}}, {{}}", m_text(&column));
    let text = wrap(&expr, Some(std::slice::from_ref(&column)), &[], Some(&group));
    let key = key_of(s, t, &text);
    let known = cache(s).keys.get(&key).cloned();
    if let Some(known) = known {
        return known;
    }
    let got = first_column(s, model, t, &text).map(Arc::new);
    cache(s).keys.insert(key, got.clone());
    got
}

/// One row of table `t`, every column blank.
pub(super) fn blank_row(t: &Table) -> Option<LiteralTable> {
    let mut columns = HashMap::new();
    for c in t.columns.iter().filter(|c| c.expression.is_none()) {
        let blank = ColData::from_stored(vec![CellValue::Null]).ok()?;
        columns.insert(c.name.to_lowercase(), Arc::new(blank));
    }
    Some(LiteralTable { rows: 1, columns })
}
