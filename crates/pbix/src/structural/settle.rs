//! An edited model as the file stores it: what a text of the model (a TMDL script, a `model.bim`)
//! leaves out that the file keeps, and whether the rows stored for a table are still its own.
//!
//! Role: find model column

use std::borrow::Cow;

use bicraft_model::rows_kept::same_queries;
use bicraft_model::{SemanticModel, Table};

use super::{base_table, find, is_row_number, stored_column};

/// `model` with what the file keeps of its objects and a text of it does not say: each table's
/// row-number column, and the lineage tags; the ends of its relationships spelled as its tables and
/// columns are.
pub fn settled<'m>(base: &SemanticModel, model: &'m SemanticModel) -> Cow<'m, SemanticModel> {
    let mut out = Cow::Borrowed(model);
    for (i, t) in model.tables.iter().enumerate() {
        let untagged = t.lineage_tag.is_none()
            || t.columns.iter().any(|c| c.lineage_tag.is_none())
            || t.measures.iter().any(|x| x.lineage_tag.is_none());
        let unnumbered = !t.columns.iter().any(is_row_number);
        if !untagged && !unnumbered {
            continue;
        }
        let Some(b) = base_table(base, model, t) else {
            continue;
        };
        // (told before anything is filled in)
        let mut new = t.clone();
        if new.lineage_tag.is_none() {
            new.lineage_tag.clone_from(&b.lineage_tag);
        }
        for (c, was) in new.columns.iter_mut().zip(&t.columns) {
            if c.lineage_tag.is_none() {
                c.lineage_tag = stored_column(b, t, was).and_then(|o| o.lineage_tag.clone());
            }
        }
        for x in new.measures.iter_mut().filter(|x| x.lineage_tag.is_none()) {
            let o = find(&b.measures, &x.name, |o| &o.name);
            x.lineage_tag = o.and_then(|o| o.lineage_tag.clone());
        }
        if unnumbered
            && let Some(at) = b.columns.iter().position(is_row_number)
            && let Some(c) = b.columns.get(at)
        {
            new.columns.insert(at.min(new.columns.len()), c.clone());
        }
        if new != *t
            && let Some(t) = out.to_mut().tables.get_mut(i)
        {
            *t = new;
        }
    }
    let spelled = |table: &str, column: &str| {
        let t = find(&model.tables, table, |t| &t.name)?;
        let c = find(&t.columns, column, |c| &c.name).map_or(column, |c| &c.name);
        let same = t.name == table && c == column;
        (!same).then(|| (t.name.clone(), c.to_string()))
    };
    for (i, r) in model.relationships.iter().enumerate() {
        let from = spelled(&r.from_table, &r.from_column);
        let to = spelled(&r.to_table, &r.to_column);
        if from.is_none() && to.is_none() {
            continue;
        }
        if let Some(r) = out.to_mut().relationships.get_mut(i) {
            if let Some(end) = from {
                (r.from_table, r.from_column) = end;
            }
            if let Some(end) = to {
                (r.to_table, r.to_column) = end;
            }
        }
    }
    out
}

/// Whether the rows stored for `o` are those `t` defines: the same partitions, whatever their names,
/// groups and notes, and the same calculation items; or those it keeps
/// ([`bicraft_model::rows_kept`]).
pub fn same_rows(o: &Table, t: &Table) -> bool {
    o.partitions.len() == t.partitions.len()
        && o.partitions.iter().zip(&t.partitions).all(|(a, b)| {
            a.source_type == b.source_type && a.mode == b.mode && a.source_extra == b.source_extra
        })
        && same_queries(o, t)
        && super::calculation_rows(o) == super::calculation_rows(t)
}
