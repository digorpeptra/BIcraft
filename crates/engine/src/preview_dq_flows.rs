//! Which tables of a model a filter goes to, and through which relationships (G10, BIcraft's own design,
//! `preview_dq_agg.rs` and docs/formats/model-objects.md "Several facts"): whether two facts can be grouped each on its own, and
//! what must be read beside them where they cannot.
//!
//! Role: find relationship (direct-query)

use bicraft_model::{Column, Relationship, SemanticModel, Table};

use super::super::super::store::model_table;
use super::data_column;

/// The two tables of a relationship, the many side first.
fn ends<'m>(model: &'m SemanticModel, r: &Relationship) -> Option<(&'m Table, &'m Table)> {
    Some((
        model_table(model, &r.from_table)?,
        model_table(model, &r.to_table)?,
    ))
}

/// Whether the filters of relationship `r` go from its many side too (or, one to one or many to many, both ways unless it
/// says otherwise).
fn both_ways(r: &Relationship) -> bool {
    let is = |c: &Option<String>, v: &str| c.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(v));
    is(&r.cross_filtering_behavior, "bothDirections")
        || is(&r.from_cardinality, "one")
        || (r.cross_filtering_behavior.is_some() && !is(&r.cross_filtering_behavior, "oneDirection"))
        || (r.cross_filtering_behavior.is_none() && is(&r.to_cardinality, "many"))
}

/// The tables whose filters reach `t` through active relationships.
pub(super) fn filtering<'m>(model: &'m SemanticModel, t: &Table) -> Vec<&'m Table> {
    let Some(t) = model_table(model, &t.name) else {
        return Vec::new();
    };
    let mut seen = vec![t];
    let mut i = 0;
    while let Some(&at) = seen.get(i) {
        for r in model.relationships.iter().filter(|r| r.is_active) {
            let Some((many, one)) = ends(model, r) else {
                continue;
            };
            let from = if std::ptr::eq(many, at) {
                one
            } else if std::ptr::eq(one, at) && both_ways(r) {
                many
            } else {
                continue;
            };
            if !seen.iter().any(|x| std::ptr::eq(*x, from)) {
                seen.push(from);
            }
        }
        i += 1;
    }
    seen.remove(0);
    seen
}

/// The relationships, active or not, that link `a` to `b` through any tables; `None`: none does.
pub(super) fn linked(model: &SemanticModel, a: &Table, b: &Table) -> Option<()> {
    let mut seen = vec![a];
    let mut i = 0;
    while let Some(&at) = seen.get(i) {
        for r in &model.relationships {
            let Some((many, one)) = ends(model, r) else {
                continue;
            };
            for (x, y) in [(many, one), (one, many)] {
                if std::ptr::eq(x, at) && !seen.iter().any(|s| std::ptr::eq(*s, y)) {
                    seen.push(y);
                }
            }
        }
        i += 1;
    }
    seen.iter().skip(1).any(|x| std::ptr::eq(*x, b)).then_some(())
}

/// `of`, each once, and the tables on a path of active relationships (or of `activated`) between two of them.
pub(super) fn between<'m>(
    model: &'m SemanticModel,
    of: impl Iterator<Item = &'m Table>,
    activated: &[&'m Relationship],
) -> Vec<&'m Table> {
    let mut asked: Vec<&'m Table> = Vec::new();
    for t in of {
        if !asked.iter().any(|x| std::ptr::eq(*x, t)) {
            asked.push(t);
        }
    }
    let links: Vec<(&'m Table, &'m Table)> = model
        .relationships
        .iter()
        .filter(|r| r.is_active || activated.iter().any(|a| std::ptr::eq(*a, *r)))
        .filter_map(|r| ends(model, r))
        .collect();
    // one is on such a path unless every way from it to those asked for goes through one same table
    let reaches = |from: &'m Table, without: &'m Table| {
        let mut seen = vec![from];
        let mut i = 0;
        while let Some(&at) = seen.get(i) {
            if !std::ptr::eq(at, from) && asked.iter().any(|x| std::ptr::eq(*x, at)) {
                return true;
            }
            for (a, b) in &links {
                for (x, y) in [(*a, *b), (*b, *a)] {
                    if std::ptr::eq(x, at)
                        && !std::ptr::eq(y, without)
                        && !seen.iter().any(|s| std::ptr::eq(*s, y))
                    {
                        seen.push(y);
                    }
                }
            }
            i += 1;
        }
        false
    };
    let mut kept = asked.clone();
    for t in &model.tables {
        let linked = links
            .iter()
            .any(|(a, b)| std::ptr::eq(*a, t) || std::ptr::eq(*b, t));
        let within = asked.iter().any(|x| std::ptr::eq(*x, t));
        let mut others = model.tables.iter().filter(|o| !std::ptr::eq(*o, t));
        if linked && !within && others.all(|o| reaches(t, o)) {
            kept.push(t);
        }
    }
    kept
}

/// The columns of `t` in its relationships, active or not, with the tables `of`; `None`: one is not a column of the data.
pub(super) fn columns_to<'m>(
    model: &'m SemanticModel,
    t: &'m Table,
    of: &[&'m Table],
) -> Option<Vec<(&'m Relationship, &'m Column)>> {
    let mut out = Vec::new();
    for r in &model.relationships {
        let Some((many, one)) = ends(model, r) else {
            continue;
        };
        for (own, name, other) in [(many, &r.from_column, one), (one, &r.to_column, many)] {
            if std::ptr::eq(own, t) && of.iter().any(|x| std::ptr::eq(*x, other)) {
                out.push((r, data_column(t, name)?));
            }
        }
    }
    Some(out)
}
