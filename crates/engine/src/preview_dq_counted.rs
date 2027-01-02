//! The different rows of a DirectQuery table, each with how many times the table holds it, in place of its rows (G10,
//! BIcraft's own design, `preview_dq.rs` and docs/formats/model-objects.md "Rows with their number").
//!
//! Role: count table row (direct-query)
//!
//! A visual that no grouped query answers reads the columns it needs of every row: the quantity, the product and the day of
//! each sale. Few of those rows differ. The source groups them by all these columns and counts each group
//! (`SELECT qty, product, day, COUNT(*) … GROUP BY qty, product, day`); each group is then so many rows of the table here
//! ([`Repeats`]), so whatever DAX does with the rows it does with these. That holds for any function, whatever the relationships:
//! only the columns named are there, and an evaluation that asks for another reads the table again (`State::dq_short`).
//!
//! It is asked for where it spares most of the rows ([`spares`]): the source groups many rows into about as many groups
//! more slowly than it sends them. How many different rows there may be is told by the number of values of each column, a
//! relationship's by the rows of the table it leads to.

use bicraft_model::NameCase;
use std::collections::HashMap;
use std::sync::Arc;

use bicraft_data::CellValue;
use bicraft_model::{Column, DataType, SemanticModel, Table};

use super::super::store::{ColData, LiteralTable, Miss, Repeats, model_table};
use super::agg::{counted, first_column};
use super::{
    Fetched, Meta, Pushed, Run, Shape, cache, key_of, learn, m_text, one_side, run, runs_whole, texts, wrap,
};
use crate::Session;

/// The column that counts the rows of each group.
const NUMBER: &str = "bicraft_dq_number";
/// Fewest rows of a table for which they are counted rather than read (none too few in the tests that ask for it).
const FEWEST: usize = 50_000;
/// Fewest rows each different one stands for, as far as the columns tell.
const SPARED: f64 = 4.0;
/// Most rows the groups may stand for.
const MOST: usize = 200_000_000;
/// How many times the most rows a source may send the groups are tried for, when the rows are too many to read.
const TRIED: f64 = 4.0;

/// `n` as a double, or infinite.
fn double(n: usize) -> f64 {
    u32::try_from(n).map_or(f64::INFINITY, f64::from)
}

/// How many of `combinations` of values `rows` rows are likely to hold, each as likely as another.
pub(super) fn likely(combinations: f64, rows: f64) -> f64 {
    if !combinations.is_finite() {
        return rows;
    }
    combinations * (1.0 - (-rows / combinations.max(1.0)).exp())
}

/// How many rows the source has of `t`, whatever the filters.
pub(super) fn rows(s: &Session, model: &SemanticModel, t: &Table) -> Option<usize> {
    let expr = crate::direct_query::source_query(t)?;
    number(
        s,
        model,
        t,
        &wrap(&expr, None, &[], Some("{}, {{\"n\", each Table.RowCount(_)}}")),
    )
}

/// Whether `t` has rows enough for one more statement to spare some.
pub(super) fn large(s: &Session, model: &SemanticModel, t: &Table) -> bool {
    rows(s, model, t).is_some_and(|n| n >= FEWEST)
}

/// The one number query `text` over `t`'s gives, kept for the session.
pub(super) fn number(s: &Session, model: &SemanticModel, t: &Table, text: &str) -> Option<usize> {
    let key = key_of(s, t, text);
    let known = cache(s).counts.get(&key).copied();
    if let Some(n) = known {
        return n;
    }
    let n = first_column(s, model, t, text, None).and_then(|n| n.first().and_then(counted));
    learn(s, |c| c.counts.insert(key, n));
    n
}

/// How many different values column `c` of `t` has, or may have at most.
pub(super) fn values(s: &Session, model: &SemanticModel, t: &Table, c: &Column) -> Option<usize> {
    if c.data_type == DataType::Boolean {
        return Some(3);
    }
    // a relationship's column: the rows of the table it leads to, a blank among them
    let to = model
        .relationships
        .iter()
        .filter(|r| r.from_table.same_name(&t.name) && r.from_column.same_name(&c.name))
        .filter_map(|r| model_table(model, &r.to_table))
        .find(|to| one_side(model, to) && super::agg::readable(s, model, to));
    if let Some(n) = to.and_then(|to| rows(s, model, to)) {
        return n.checked_add(1);
    }
    let source = c.source_column.clone().unwrap_or_else(|| c.name.clone());
    if c.data_type == DataType::String {
        return texts(s, model, t, &source)?.len().checked_add(1);
    }
    let expr = crate::direct_query::source_query(t)?;
    let count = "{}, {{\"n\", each Table.RowCount(Table.Distinct(_))}}";
    number(s, model, t, &wrap(&expr, Some(&[source]), &[], Some(count)))
}

/// How many different rows `t` may have of `columns` at most, `more` times as many for what another table adds; infinite where
/// the source does not tell, or as soon as they are far more than the rows.
fn combinations(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    columns: &[&Column],
    more: f64,
    rows: f64,
) -> f64 {
    let mut n = more.max(1.0);
    for c in columns {
        if n > rows * 1_000.0 {
            return f64::INFINITY;
        }
        n *= values(s, model, t, c).map_or(f64::INFINITY, |v| double(v).max(1.0));
    }
    n
}

/// Whether the groups of `t` by `columns`, with `more` for each that another table adds, are few beside its rows.
pub(super) fn spares(s: &Session, model: &SemanticModel, t: &Table, columns: &[&Column], more: f64) -> bool {
    let Some(n) = rows(s, model, t).filter(|n| *n >= FEWEST) else {
        return false;
    };
    let n = double(n);
    likely(combinations(s, model, t, columns, more, n), n) * SPARED <= n
}

/// Whether the groups of `t` by `columns`, with `more` for each that another table adds, are to be tried though they may not be few
/// ([`spares`]): the source may not send its rows, which are more than it may, and may send the groups, which values that go
/// together make fewer than their numbers tell (the amounts of each category's products).
pub(super) fn tried(s: &Session, model: &SemanticModel, t: &Table, columns: &[&Column], more: f64) -> bool {
    let most = double(s.direct_query.max_rows());
    let Some(n) = rows(s, model, t).map(double).filter(|n| *n > most) else {
        return false;
    };
    likely(combinations(s, model, t, columns, more, n), n) <= most * TRIED
}

/// How the rows of a table are to be read.
pub(super) enum Way {
    /// Grouped and counted.
    Counted,
    /// As they are; grouped and counted if they are more than the source may send (`true`).
    Rows(bool),
}

/// How the columns `read` of `t`'s rows under `filters` are best read.
pub(super) fn way(s: &Session, model: &SemanticModel, t: &Table, filters: &[Pushed], read: &[Column]) -> Way {
    let columns: Vec<&Column> = read
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
        .collect();
    // (the rows of a dimension differ by its key)
    // (nor is a table asked how many rows it has where roles hide some)
    let roles = filters.iter().any(|f| f.roles);
    if s.direct_query.every_row || roles || columns.is_empty() || one_side(model, t) {
        return Way::Rows(false);
    }
    let Some(n) = rows(s, model, t).filter(|n| *n >= FEWEST || s.direct_query.counted) else {
        return Way::Rows(false);
    };
    let n = double(n);
    let groups = likely(combinations(s, model, t, &columns, 1.0, n), n);
    let most = double(s.direct_query.max_rows());
    if groups * SPARED <= n || s.direct_query.counted {
        return Way::Counted;
    }
    match (n > most, groups <= most * TRIED) {
        (true, true) if filters.is_empty() => Way::Counted,
        (_, tried) => Way::Rows(tried),
    }
}

/// The columns `read` of `t`'s rows under `filters`, from their groups and the number of rows of each; `None`: the source does
/// not group them all as DAX tells them apart, or has too many groups.
pub(super) fn read(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    filters: &[Pushed],
    read: &[Column],
) -> Option<Fetched> {
    let expr = crate::direct_query::source_query(t)?;
    let mut fetched: Vec<Column> = read
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
        .cloned()
        .collect();
    let columns = super::source_columns(&fetched);
    let keys: Vec<String> = columns.iter().map(|c| m_text(c)).collect();
    let group = format!(
        "{{{}}}, {{{{{}, each Table.RowCount(_)}}}}",
        keys.join(", "),
        m_text(NUMBER)
    );
    let text = wrap(&expr, Some(&columns), filters, Some(&group));
    // (what failed is not asked again)
    let key = key_of(s, t, &text);
    if cache(s).counts.get(&key) == Some(&None) || !runs_whole(s, model, t, &text) {
        return None;
    }
    fetched.push(number_column(NUMBER));
    let shape = Shape {
        path: "counted",
        ..Shape::rows(&fetched)
    };
    let told = run(s, model, t, &expr, &text, filters, &shape);
    let Some(f) = told.ok() else {
        learn(s, |c| c.counts.insert(key, None));
        return None;
    };
    let data = repeated(&f.data, &[NUMBER.to_string()], &[])?;
    Some(Fetched {
        data: Arc::new(data),
        meta: f.meta,
    })
}

/// A hidden column of whole numbers.
pub(super) fn number_column(name: &str) -> Column {
    Column {
        name: name.to_string(),
        data_type: DataType::Int64,
        source_column: Some(name.to_string()),
        is_hidden: true,
        ..Column::default()
    }
}

/// The rows of `groups`, each as many times as the first of its columns `numbers` that is not blank says (once when all are),
/// without these columns; the columns `once` have their value the first time only.
pub(super) fn repeated(groups: &LiteralTable, numbers: &[String], once: &[String]) -> Option<LiteralTable> {
    let named = |n: &String| groups.columns.get(&n.to_lowercase()).map(|c| &**c);
    let numbers_of: Vec<&ColData> = numbers.iter().filter_map(named).collect();
    let mut wrong = false;
    let counts: Vec<usize> = (0..groups.rows)
        .map(|r| {
            let told = numbers_of.iter().find_map(|c| {
                let code = c.codes.get(r).filter(|code| *code != 0)?;
                Some(c.values.cell(usize::try_from(code).ok()?).into_owned())
            });
            match told {
                None | Some(CellValue::Null) => 1,
                Some(v) => counted(&v).unwrap_or_else(|| {
                    wrong = true;
                    1
                }),
            }
        })
        .collect();
    if wrong {
        return None;
    }
    let by = Repeats::of(counts.into_iter(), MOST)?;
    let once: Vec<String> = once.iter().map(|n| n.to_lowercase()).collect();
    let dropped: Vec<String> = numbers.iter().map(|n| n.to_lowercase()).collect();
    let columns: HashMap<String, Arc<ColData>> = groups
        .columns
        .iter()
        .filter(|(n, _)| !dropped.contains(n) || once.contains(n))
        .map(|(n, c)| (n.clone(), Arc::new(c.repeated(&by, once.contains(n)))))
        .collect();
    Some(LiteralTable::of(by.rows(), columns))
}

/// Whether `m` says that a source has more rows than it may send.
pub(super) fn too_many(m: &Run) -> bool {
    matches!(m, Run::Miss(Miss::Error(e)) if e.starts_with(TOO_MANY))
}

/// How the refusal of a table with too many rows starts.
pub(super) const TOO_MANY: &str = "too many rows for DirectQuery evaluation";

/// The rows a read kept for the session holds of its source.
pub(super) fn cells(f: &Fetched) -> usize {
    let rows = match f.meta.path {
        "counted" => f.meta.rows,
        _ => f.data.rows,
    };
    rows.saturating_mul(f.data.columns.len().max(1))
}

/// The groups a read counted, for its note.
pub(super) fn is_counted(m: &Meta) -> bool {
    m.path == "counted"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each row as many times as it is counted, an aggregate once, at the ends of the segments too.
    #[test]
    fn rows_are_repeated_as_counted() {
        for n in [3usize, 40, 200] {
            let counts: Vec<usize> = (0..n).map(|i| 1 + i * 7 % 23).collect();
            let column = |of: &dyn Fn(usize) -> CellValue| {
                Arc::new(ColData::from_kept((0..n).map(of).collect()).unwrap())
            };
            let key = |i: usize| match i % 5 {
                0 => CellValue::Null,
                k => CellValue::Text(format!("t{k}")),
            };
            let groups = LiteralTable::of(
                n,
                HashMap::from([
                    ("k".to_string(), column(&key)),
                    ("sum".to_string(), column(&|i| CellValue::Int(i as i64 + 1))),
                    ("n".to_string(), column(&|i| CellValue::Int(counts[i] as i64))),
                ]),
            );
            let got = repeated(&groups, &["N".into()], &["Sum".into()]).unwrap();
            let cells = |c: &str| -> Vec<CellValue> {
                let c = &got.columns[c];
                (0..got.rows)
                    .map(|r| c.values.cell(c.codes.get(r).unwrap() as usize).into_owned())
                    .collect()
            };
            let (mut keys, mut sums) = (Vec::new(), Vec::new());
            for (i, times) in counts.iter().enumerate() {
                for k in 0..*times {
                    keys.push(key(i));
                    sums.push(if k == 0 {
                        CellValue::Int(i as i64 + 1)
                    } else {
                        CellValue::Null
                    });
                }
            }
            assert_eq!(cells("k"), keys);
            assert_eq!(cells("sum"), sums);
            assert!(!got.columns.contains_key("n"));
        }
        // more rows than are held
        assert!(Repeats::of([5, 6].into_iter(), 10).is_none());
    }

    #[test]
    fn combinations_are_few_or_as_many_as_the_rows() {
        assert!(likely(10.0, 1e6) <= 10.0);
        assert!(likely(1e9, 1e6) > 0.9e6);
        assert_eq!(likely(f64::INFINITY, 5.0), 5.0);
    }
}
