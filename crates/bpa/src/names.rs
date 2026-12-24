//! Where a model's objects are by name, and what relates to each table or column.
//!
//! Role: map model
//!
//! A rule asks these questions once per object: answered by reading the whole model each time,
//! they cost the square of its size. Names compare ignoring ASCII case, the first of two equal
//! names wins, and every list is in model order.

use std::collections::HashMap;

use bicraft_model::SemanticModel;
use serde_json::Value;

use crate::objects::{hierarchies, levels};

/// A table's columns, measures and the columns' uses, by lowercase name.
#[derive(Default)]
struct TableNames {
    columns: HashMap<String, usize>,
    measures: HashMap<String, usize>,
    /// Columns sorted by a column.
    sorted_by: HashMap<String, Vec<usize>>,
    /// Hierarchy levels over a column.
    levels: HashMap<String, Vec<(usize, usize)>>,
    /// Relationships with an end on the table.
    relationships: Vec<usize>,
    /// Relationships with an end on a column.
    column_relationships: HashMap<String, Vec<usize>>,
    /// Names of the variations whose default column is a column.
    variations: HashMap<String, Vec<String>>,
}

pub(crate) struct NameIndex {
    tables: HashMap<String, usize>,
    /// The first measure of a name in the model.
    measures: HashMap<String, (usize, usize)>,
    per_table: Vec<TableNames>,
}

fn key(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// Adds `ri` once (a relationship may have both ends on one table or column).
fn add_once(list: &mut Vec<usize>, ri: usize) {
    if list.last() != Some(&ri) {
        list.push(ri);
    }
}

impl NameIndex {
    pub(crate) fn new(m: &SemanticModel) -> Self {
        let mut tables = HashMap::new();
        let mut measures = HashMap::new();
        let mut per_table = Vec::with_capacity(m.tables.len());
        for (ti, t) in m.tables.iter().enumerate() {
            tables.entry(key(&t.name)).or_insert(ti);
            let mut n = TableNames::default();
            for (ci, c) in t.columns.iter().enumerate() {
                if !c.is_row_number() {
                    n.columns.entry(key(&c.name)).or_insert(ci);
                }
                if let Some(s) = &c.sort_by_column {
                    n.sorted_by.entry(key(s)).or_default().push(ci);
                }
            }
            for (mi, x) in t.measures.iter().enumerate() {
                n.measures.entry(key(&x.name)).or_insert(mi);
                measures.entry(key(&x.name)).or_insert((ti, mi));
            }
            for (hi, h) in hierarchies(t).iter().enumerate() {
                for (li, l) in levels(h).iter().enumerate() {
                    if let Some(c) = l.get("column").and_then(Value::as_str) {
                        n.levels.entry(key(c)).or_default().push((hi, li));
                    }
                }
            }
            per_table.push(n);
        }
        let mut out = NameIndex {
            tables,
            measures,
            per_table,
        };
        for (ri, r) in m.relationships.iter().enumerate() {
            for (t, c) in [(&r.from_table, &r.from_column), (&r.to_table, &r.to_column)] {
                if let Some(n) = out.of_mut(t) {
                    add_once(&mut n.relationships, ri);
                    add_once(n.column_relationships.entry(key(c)).or_default(), ri);
                }
            }
        }
        for v in m
            .tables
            .iter()
            .flat_map(|t| &t.columns)
            .flat_map(|c| c.variations())
        {
            if let Some((t, c)) = &v.default_column
                && let Some(n) = out.of_mut(t)
            {
                n.variations.entry(key(c)).or_default().push(v.name.clone());
            }
        }
        out
    }

    fn of_mut(&mut self, table: &str) -> Option<&mut TableNames> {
        let ti = *self.tables.get(&key(table))?;
        self.per_table.get_mut(ti)
    }

    /// What is known of the first table named as table `name`: two tables of one name share it.
    fn of(&self, name: &str) -> Option<&TableNames> {
        self.per_table.get(self.table(name)?)
    }

    pub(crate) fn table(&self, name: &str) -> Option<usize> {
        self.tables.get(&key(name)).copied()
    }

    /// Column `name` of table `ti` (row-number columns excluded).
    pub(crate) fn column(&self, ti: usize, name: &str) -> Option<usize> {
        self.per_table.get(ti)?.columns.get(&key(name)).copied()
    }

    /// Measure `name` of table `ti`.
    pub(crate) fn measure_in(&self, ti: usize, name: &str) -> Option<usize> {
        self.per_table.get(ti)?.measures.get(&key(name)).copied()
    }

    /// The first measure named `name`: its table and position.
    pub(crate) fn measure(&self, name: &str) -> Option<(usize, usize)> {
        self.measures.get(&key(name)).copied()
    }

    /// The columns of table `ti` sorted by its column `name`.
    pub(crate) fn sorted_by(&self, ti: usize, name: &str) -> &[usize] {
        self.per_table
            .get(ti)
            .and_then(|n| n.sorted_by.get(&key(name)))
            .map_or(&[], Vec::as_slice)
    }

    /// The levels (hierarchy, level) of table `ti` over its column `name`.
    pub(crate) fn levels_over(&self, ti: usize, name: &str) -> &[(usize, usize)] {
        self.per_table
            .get(ti)
            .and_then(|n| n.levels.get(&key(name)))
            .map_or(&[], Vec::as_slice)
    }

    /// The relationships with an end on `table`, or on its column `column`.
    pub(crate) fn relationships(&self, table: &str, column: Option<&str>) -> &[usize] {
        self.of(table)
            .and_then(|n| match column {
                None => Some(&n.relationships),
                Some(c) => n.column_relationships.get(&key(c)),
            })
            .map_or(&[], Vec::as_slice)
    }

    /// The variations whose default column is `table[column]`.
    pub(crate) fn variations_on(&self, table: &str, column: &str) -> &[String] {
        self.of(table)
            .and_then(|n| n.variations.get(&key(column)))
            .map_or(&[], Vec::as_slice)
    }
}
