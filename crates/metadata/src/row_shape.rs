//! What a new row of a metadata table takes from the rows already there: their columns, and the
//! integer they all hold in a column the new row does not name. Kept beside the rows and brought
//! up to date as rows come, so that adding a row does not read every row before it.
//!
//! Role: write row (fast-path)

use crate::input::{MetaRow, MetaValue, Row};

/// The integer every row holds in a column.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shared {
    /// Every row holds it.
    All(i64),
    /// Rows differ, or hold no integer there.
    No,
    /// A row changed: to be read again from the rows.
    Unread,
}

/// The columns of the rows of one table.
#[derive(Debug, Default)]
pub(crate) struct RowShape {
    /// In the order the rows first name them.
    columns: Vec<(String, Shared)>,
    rows: usize,
}

impl RowShape {
    pub(crate) fn of(rows: &[MetaRow]) -> Self {
        let mut shape = Self::default();
        for r in rows {
            shape.push(r);
        }
        shape
    }

    /// `row` was added after the others.
    pub(crate) fn push(&mut self, row: &MetaRow) {
        let first = self.rows == 0;
        self.rows = self.rows.saturating_add(1);
        for (name, shared) in &mut self.columns {
            if let Shared::All(v) = shared
                && Row(row).get(name) != Some(&MetaValue::Integer(*v))
            {
                *shared = Shared::No;
            }
        }
        for name in row.keys() {
            if self.columns.iter().any(|(c, _)| c == name) {
                continue;
            }
            // `Row::get` finds a column whatever its case: rows that spell it otherwise hold it
            let shared = match Row(row).get(name) {
                Some(MetaValue::Integer(v)) if first => Shared::All(*v),
                _ if first => Shared::No,
                _ => Shared::Unread,
            };
            self.columns.push((name.clone(), shared));
        }
    }

    /// Cell `col` of a row changed.
    pub(crate) fn changed(&mut self, col: &str) {
        for (name, shared) in &mut self.columns {
            if name.eq_ignore_ascii_case(col) {
                *shared = Shared::Unread;
            }
        }
    }

    /// The new row that `cells` make beside `rows` (those this shape is of). `take` gives the
    /// value of a cell whose column the rows have, `keep` that of one they lack (`None`: dropped).
    pub(crate) fn row<C>(
        &mut self,
        rows: &[MetaRow],
        cells: Vec<(&str, C)>,
        take: impl Fn(C) -> MetaValue,
        keep: impl Fn(C) -> Option<MetaValue>,
    ) -> MetaRow {
        let mut row = MetaRow::new();
        if rows.is_empty() {
            for (k, c) in cells {
                row.insert(k.to_string(), take(c));
            }
            return row;
        }
        let mut cells: Vec<(&str, Option<C>)> = cells.into_iter().map(|(k, c)| (k, Some(c))).collect();
        for (col, shared) in &mut self.columns {
            let v = match cells.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(col)) {
                Some((_, c)) => c.take().map_or(MetaValue::Null, &take),
                None => {
                    if *shared == Shared::Unread {
                        *shared = shared_integer(rows, col);
                    }
                    match shared {
                        Shared::All(v) => MetaValue::Integer(*v),
                        _ => MetaValue::Null,
                    }
                }
            };
            row.insert(col.clone(), v);
        }
        for (k, c) in cells {
            if let Some(v) = c.and_then(&keep)
                && v != MetaValue::Null
            {
                row.insert(k.to_string(), v);
            }
        }
        row
    }
}

/// The integer every row holds in `col`.
fn shared_integer(rows: &[MetaRow], col: &str) -> Shared {
    #[cfg(test)]
    READ.with(|n| n.set(n.get() + rows.len()));
    let mut values = rows.iter().map(|r| Row(r).get(col));
    match values.next().flatten() {
        Some(v @ MetaValue::Integer(i)) if values.all(|x| x == Some(v)) => Shared::All(*i),
        _ => Shared::No,
    }
}

#[cfg(test)]
thread_local! {
    /// How many rows were read again on this thread to learn what they share.
    static READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: &[(&str, MetaValue)]) -> MetaRow {
        cells.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    /// The columns and shared integers as the rows say, read from them all each time.
    fn read(rows: &[MetaRow]) -> Vec<(String, MetaValue)> {
        let mut names: Vec<&String> = rows.iter().flat_map(|r| r.keys()).collect();
        names.sort();
        names.dedup();
        names
            .into_iter()
            .map(|n| {
                let v = match shared_integer(rows, n) {
                    Shared::All(v) => MetaValue::Integer(v),
                    _ => MetaValue::Null,
                };
                (n.clone(), v)
            })
            .collect()
    }

    #[test]
    fn a_shape_kept_up_to_date_says_what_the_rows_say() {
        let int = MetaValue::Integer;
        let mut rows = Vec::new();
        let mut shape = RowShape::default();
        let steps = [
            row(&[("ID", int(1)), ("Kind", int(4)), ("Note", MetaValue::Null)]),
            row(&[("ID", int(2)), ("Kind", int(4)), ("Note", int(3))]),
            row(&[("ID", int(3)), ("kind", int(4)), ("Late", int(9))]),
            row(&[("ID", int(4)), ("Kind", int(5)), ("Late", int(9))]),
        ];
        for r in steps {
            shape.push(&r);
            rows.push(r);
            let new = shape.row(&rows, Vec::<(&str, MetaValue)>::new(), |v| v, Some);
            assert_eq!(new.into_iter().collect::<Vec<_>>(), read(&rows));
        }
        // the row that differed holds what the others do
        if let Some(r) = rows.last_mut() {
            r.insert("Kind".into(), int(4));
        }
        shape.changed("Kind");
        let new = shape.row(&rows, vec![("ID", int(7))], |v| v, Some);
        assert_eq!(new.get("Kind"), Some(&int(4)));
        assert_eq!(new.get("ID"), Some(&int(7)));
    }

    #[test]
    fn a_row_added_does_not_read_the_rows_before_it() {
        let mut rows = Vec::new();
        let mut shape = RowShape::default();
        READ.with(|n| n.set(0));
        for i in 0..200 {
            let r = shape.row(&rows, vec![("ID", MetaValue::Integer(i))], |v| v, Some);
            // one column in the first row only: the later ones take what it holds
            let mut r = r;
            if i == 0 {
                r.insert("Kind".into(), MetaValue::Integer(1));
            }
            shape.push(&r);
            rows.push(r);
        }
        assert!(rows.iter().all(|r| r.get("Kind") == Some(&MetaValue::Integer(1))));
        assert!(READ.with(std::cell::Cell::get) < rows.len());
    }
}
