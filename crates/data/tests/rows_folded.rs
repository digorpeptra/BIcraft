//! G660: the steps a source runs over the rows of a query (merges of every kind, duplicates, cuts,
//! unpivots, replaced values) give what they give over the rows imported. The source is a connector
//! whose statements ([`bicraft_data::sql_text`]) SQLite runs, so the check needs no server; the live
//! tests of the SQL connectors compare more, on real ones (`testsupport/folding.rs`).

use std::sync::{Arc, Mutex};

use bicraft_data::connect::{
    AggFn, Arg, ConnectError, ConnectErrorKind, Connector, Connectors, Grouping, Literal, NavEntry,
    RemoteColumn, RemoteQuery, RemoteRows, RemoteType, RemoteValue, RowsFolding, Source, TableKeys,
};
use bicraft_data::m::folding::{Folding, probe};
use bicraft_data::m::load_m_with;
use bicraft_data::sql_text::{self, Dialect};
use bicraft_data::{CellValue, SourceOptions};

struct Sqlite;

impl Dialect for Sqlite {
    fn ident(&self, name: &str) -> String {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        match v {
            Literal::Int(n) => Ok(n.to_string()),
            Literal::Text(t) => Ok(format!("'{}'", t.replace('\'', "''"))),
            other => Err(format!("{other:?}")),
        }
    }
}

/// The tables: `l` (`id` its key, `k` with nulls and repeats, `t`) and `r` (`rid` its key, `rk` with
/// nulls and repeats, `x`).
const TABLES: &str = "CREATE TABLE l (id INTEGER NOT NULL PRIMARY KEY, k INTEGER, t TEXT); \
    INSERT INTO l VALUES (1, 1, 'a'), (2, NULL, 'b'), (3, 2, NULL), (4, 2, 'a'), (5, NULL, 'ba'), (6, 9, 'A'), (7, 1, 'a'); \
    CREATE TABLE r (rid INTEGER NOT NULL PRIMARY KEY, rk INTEGER, x INTEGER); \
    INSERT INTO r VALUES (1, 1, 10), (2, NULL, 20), (3, 2, NULL), (4, 2, 40), (5, NULL, 50), (6, 7, 60);";

type Db = Arc<Mutex<rusqlite::Connection>>;

/// The database, and whether its texts are compared without their case (and exactly under `BINARY`).
struct Server(Db, bool);

impl Connector for Server {
    fn name(&self) -> &'static str {
        "fake"
    }
    fn handles(&self, function: &str) -> bool {
        function == "Fake.Database"
    }
    fn open(&self, _: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Ok(Box::new(Tables(Arc::clone(&self.0), self.1)))
    }
}

struct Tables(Db, bool);

fn failed(e: impl ToString) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, e.to_string())
}

fn column(name: &str, ty: RemoteType) -> RemoteColumn {
    RemoteColumn {
        name: name.into(),
        ty,
        comparable: true,
        padded_text: false,
        binary_collation: None,
    }
}

const WORDS: (&str, &str) = ("ASC", "DESC");

impl Tables {
    fn select(&mut self, q: &RemoteQuery) -> Result<(String, Vec<RemoteColumn>), String> {
        let mut d = Sqlite;
        let (table, columns) = match &q.rows {
            Some(r) => {
                let (text, columns) = self.select(&r.query)?;
                sql_text::rows(&mut d, &text, &columns, r.change.as_ref(), WORDS)?
            }
            None => (d.path(&q.table), self.columns(&q.table).map_err(|e| e.message)?),
        };
        let mut joined = Vec::new();
        for (at, j) in q.joins.iter().enumerate() {
            joined.push(match q.joined_rows(at) {
                Some(r) => {
                    let (text, columns) = self.select(&r.query)?;
                    sql_text::rows(&mut d, &text, &columns, r.change.as_ref(), WORDS)?
                }
                None => (d.path(&j.table), self.columns(&j.table).map_err(|e| e.message)?),
            });
        }
        let grouped = |d: &mut Sqlite, g: &Grouping, from: &str, all: &[RemoteColumn]| {
            let mut items: Vec<String> = g
                .keys
                .iter()
                .map(|k| match all.iter().find(|c| c.name == *k) {
                    Some(c) => sql_text::key_item(d, c),
                    None => d.ident(k),
                })
                .collect();
            for a in &g.aggregates {
                let value = match &a.function {
                    AggFn::Rows => "COUNT(*)".to_string(),
                    AggFn::Count(c) => format!("COUNT({})", d.ident(c)),
                    AggFn::Sum(c) => format!("SUM({})", d.ident(c)),
                    AggFn::Max(c) => format!("MAX({})", d.ident(c)),
                    other => return Err(format!("{other:?}")),
                };
                items.push(format!("{value} AS {}", d.ident(&a.name)));
            }
            sql_text::grouped(d, q, &g.keys, all, from, items, "COUNT(*)")
        };
        let text = sql_text::select_limit(&mut d, q, &table, &columns, &joined, WORDS, grouped)?;
        let columns = sql_text::output(q, &columns, &joined)?;
        Ok((text, columns))
    }
}

impl Source for Tables {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }
    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let table = |name: &str| NavEntry {
            name: name.into(),
            kind: "Table".into(),
            leaf: true,
            fields: Vec::new(),
        };
        Ok(vec![table("l"), table("r")])
    }
    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(match path {
            [t] if t == "l" => vec![
                column("id", RemoteType::Int64),
                column("k", RemoteType::Int64),
                RemoteColumn {
                    comparable: !self.1,
                    binary_collation: self.1.then_some("BINARY"),
                    ..column("t", RemoteType::Text)
                },
            ],
            _ => ["rid", "rk", "x"].map(|c| column(c, RemoteType::Int64)).to_vec(),
        })
    }
    fn fetch(&mut self, q: &RemoteQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        let (text, _) = self.select(q).map_err(failed)?;
        let db = self.0.lock().unwrap();
        let mut statement = db.prepare(&text).map_err(|e| failed(format!("{e}: {text}")))?;
        let names: Vec<String> = statement.column_names().map(|n| n.to_string()).collect();
        let mut rows = Vec::new();
        let mut read = statement.query([]).map_err(failed)?;
        while let Some(row) = read.next().map_err(failed)? {
            let cell = |i| match row.get::<_, rusqlite::types::Value>(i).unwrap() {
                rusqlite::types::Value::Integer(n) => RemoteValue::Int(n),
                rusqlite::types::Value::Text(t) => RemoteValue::Text(t),
                _ => RemoteValue::Null,
            };
            rows.push((0..names.len()).map(cell).collect());
        }
        // the types a server says: the ones the values have here
        let typed = |(i, n): (usize, &String)| {
            let text = |r: &Vec<RemoteValue>| matches!(r[i], RemoteValue::Text(_));
            let ty = if rows.iter().any(text) || n == "t" {
                RemoteType::Text
            } else {
                RemoteType::Int64
            };
            column(n, ty)
        };
        Ok(RemoteRows {
            columns: names.iter().enumerate().map(typed).collect(),
            rows,
        })
    }
    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        self.select(q).map(|(text, _)| Some(text)).map_err(failed)
    }
    fn folds_sort(&self) -> bool {
        true
    }
    fn folds_group(&self) -> bool {
        true
    }
    fn folds_having(&self) -> bool {
        true
    }
    fn folds_columns(&self) -> bool {
        true
    }
    fn folds_join(&self) -> bool {
        true
    }
    fn folds_rows(&self) -> Option<RowsFolding> {
        Some(RowsFolding {
            full_join: true,
            ..RowsFolding::default()
        })
    }
    fn folds_fill(&mut self) -> Result<bool, ConnectError> {
        Ok(true)
    }
    fn table_keys(&mut self, path: &[String]) -> Result<TableKeys, ConnectError> {
        let key = if path == ["l"] { "id" } else { "rid" };
        Ok(TableKeys {
            not_null: vec![key.into()],
            unique: vec![vec![key.into()]],
        })
    }
}

fn options() -> SourceOptions {
    options_with(false)
}

fn options_with(no_case: bool) -> SourceOptions {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    let texts = if no_case {
        "t TEXT COLLATE NOCASE)"
    } else {
        "t TEXT)"
    };
    db.execute_batch(&TABLES.replace("t TEXT)", texts)).unwrap();
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(Server(Arc::new(Mutex::new(db)), no_case)));
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

/// The M of `steps` (`@` the step before, `R` the other table), each table read by `wrap`.
fn query(steps: &[&str], wrap: &str) -> String {
    let mut m = format!(
        "let S = Fake.Database(), R = {wrap}(S{{[Name=\"r\",Kind=\"Table\"]}}[Data]), \
         P0 = {wrap}(S{{[Name=\"l\",Kind=\"Table\"]}}[Data])"
    );
    for (i, s) in steps.iter().enumerate() {
        m.push_str(&format!(", P{} = {}", i + 1, s.replace('@', &format!("P{i}"))));
    }
    format!("{m} in P{}", steps.len())
}

/// The columns and rows of `steps`, in one order unless they are `sorted`.
fn answer(steps: &[&str], wrap: &str, sorted: bool, o: &SourceOptions) -> (Vec<String>, Vec<String>) {
    let t = load_m_with(&query(steps, wrap), o).unwrap_or_else(|e| panic!("{steps:?}: {e}"));
    let columns = t
        .columns()
        .iter()
        .map(|c| format!("{} {:?}", c.name, c.data_type));
    let row = |i| -> Vec<CellValue> { t.row(i).unwrap().into_iter().cloned().collect() };
    let mut rows: Vec<String> = (0..t.row_count()).map(|i| format!("{:?}", row(i))).collect();
    if !sorted {
        rows.sort();
    }
    (columns.collect(), rows)
}

fn check(steps: &[&str], sorted: bool, folds: bool, o: &SourceOptions) {
    let sent = probe(&query(steps, ""), o).unwrap();
    assert_eq!(sent.folding == Folding::Folded, folds, "{steps:?}: {sent:?}");
    let (folded, imported) = (
        answer(steps, "", sorted, o),
        answer(steps, "Table.Buffer", sorted, o),
    );
    assert_eq!(folded, imported, "{steps:?}: {sent:?}");
    assert!(!folded.1.is_empty(), "{steps:?} compares no row");
}

const EXPAND: &str = "Table.ExpandTableColumn(@, \"j\", {\"rid\", \"x\"}, {\"j.rid\", \"j.x\"})";

#[test]
fn merges_of_every_kind_fold_as_their_window_writes_them() {
    let o = options();
    for kind in ["LeftOuter", "Inner", "RightOuter", "FullOuter"] {
        // `k` and `rk` hold nulls, which match; `id` holds none
        for (l, r) in [("k", "rk"), ("id", "rk"), ("k", "rid")] {
            let join = format!("Table.NestedJoin(@, {{\"{l}\"}}, R, {{\"{r}\"}}, \"j\", JoinKind.{kind})");
            check(&[&join, EXPAND], false, true, &o);
            // a filter before the join leaves the unmatched rows of the right table
            check(
                &["Table.SelectRows(@, each [id] > 3)", &join, EXPAND],
                false,
                true,
                &o,
            );
            check(
                &[&join, EXPAND, "Table.SelectRows(@, each [j.x] <> null)"],
                false,
                true,
                &o,
            );
        }
    }
    // the rows of the right table that none matches, two nulls matching
    for (l, r) in [("id", "rk"), ("k", "rid"), ("k", "rk")] {
        let join = format!("Table.NestedJoin(@, {{\"{l}\"}}, R, {{\"{r}\"}}, \"j\", JoinKind.RightAnti)");
        check(&[&join, EXPAND], false, true, &o);
        // (no row of the left table holds a null: one of the right table's stays)
        let some = "Table.SelectRows(@, each [k] <> null)";
        check(&[some, &join, EXPAND], false, true, &o);
        let kept = [&join, EXPAND, "Table.SelectRows(@, each [j.x] <> null)"];
        check(&kept, false, true, &o);
        let group = "Table.Group(@, {\"t\"}, {{\"n\", each Table.RowCount(_), Int64.Type}})";
        check(&[&join, EXPAND, group], false, true, &o);
    }
    // a column added under the name of one removed before
    check(
        &[
            "Table.SelectColumns(@, {\"k\"})",
            "Table.NestedJoin(@, {\"k\"}, R, {\"rk\"}, \"j\", JoinKind.LeftOuter)",
            "Table.ExpandTableColumn(@, \"j\", {\"x\"}, {\"id\"})",
        ],
        false,
        true,
        &o,
    );
    for kind in ["LeftAnti", "LeftSemi", "Inner", "LeftOuter"] {
        let join = format!("Table.NestedJoin(@, {{\"k\"}}, R, {{\"rk\"}}, \"j\", JoinKind.{kind})");
        let group = "Table.Group(@, {\"t\"}, {{\"n\", each Table.RowCount(_), Int64.Type}})";
        check(&[&join, "Table.RemoveColumns(@, {\"j\"})"], false, true, &o);
        check(
            &[&join, "Table.RemoveColumns(@, {\"j\"})", group],
            false,
            true,
            &o,
        );
    }
}

/// Texts a source compares without their case are counted apart under its exact collation, for a caller that stores them as a model
/// does only.
#[test]
fn distinct_rows_with_texts_of_another_collation_are_counted_apart() {
    let mut o = options_with(true);
    let steps = [
        "Table.SelectColumns(@, {\"k\", \"t\"})",
        "Table.Group(@, {\"k\"}, {{\"n\", each Table.RowCount(Table.Distinct(_))}})",
    ];
    let by_text = [
        "Table.SelectColumns(@, {\"t\", \"id\"})",
        "Table.Group(@, {\"t\"}, {{\"n\", each Table.RowCount(Table.Distinct(_))}})",
    ];
    for steps in [&steps, &by_text] {
        o.stored_text = false;
        assert_ne!(probe(&query(steps, ""), &o).unwrap().folding, Folding::Folded);
        o.stored_text = true;
        assert_eq!(probe(&query(steps, ""), &o).unwrap().folding, Folding::Folded);
        assert_eq!(
            answer(steps, "", false, &o).1,
            answer(steps, "Table.Buffer", false, &o).1
        );
    }
}

/// Two columns of a row compared by the source: a null equals a null, and is before and after nothing. Whole numbers of 64 bits
/// are one in M where a double is, so they are compared there only for a caller that stores them as they are.
#[test]
fn two_columns_of_a_row_are_compared_by_the_source() {
    let mut o = options();
    for op in ["=", "<>", "<", "<=", ">", ">="] {
        let steps = [
            "Table.Join(@, {\"id\"}, R, {\"rid\"}, JoinKind.LeftOuter)".to_string(),
            format!("Table.SelectRows(@, each [k] {op} [rk])"),
        ];
        let alone = [format!("Table.SelectRows(@, each [id] {op} [k])")];
        let alone: Vec<&str> = alone.iter().map(String::as_str).collect();
        o.stored_text = false;
        assert_ne!(probe(&query(&alone, ""), &o).unwrap().folding, Folding::Folded);
        o.stored_text = true;
        assert_eq!(
            probe(&query(&alone, ""), &o).unwrap().folding,
            Folding::Folded,
            "{op}"
        );
        for steps in [alone, steps.iter().map(String::as_str).collect()] {
            let rows = |wrap| answer(&steps, wrap, false, &o).1;
            assert_eq!(rows(""), rows("Table.Buffer"), "{steps:?}");
        }
    }
}

#[test]
fn duplicates_unpivots_and_replaced_values_fold() {
    let o = options();
    let kt = "Table.SelectColumns(@, {\"k\", \"t\"})";
    for steps in [
        &[kt, "Table.Distinct(@)"][..],
        &[kt, "Table.Distinct(@)", "Table.SelectRows(@, each [k] = null)"],
        &["Table.Group(@, {\"k\"}, {{\"n\", each Table.RowCount(Table.Distinct(_)), Int64.Type}})"],
        &[
            kt,
            "Table.Group(@, {\"k\"}, {{\"n\", each Table.RowCount(Table.Distinct(_)), Int64.Type}})",
        ],
        &["Table.Unpivot(@, {\"id\", \"k\"}, \"Attribute\", \"Value\")"],
        &[
            "Table.UnpivotOtherColumns(@, {\"t\"}, \"Attribute\", \"Value\")",
            "Table.SelectRows(@, each [Value] > 1)",
        ],
        &[
            "Table.ReplaceValue(@, null, 0, Replacer.ReplaceValue, {\"k\"})",
            "Table.SelectRows(@, each [k] < 2)",
        ],
        &["Table.ReplaceValue(@, 2, null, Replacer.ReplaceValue, {\"id\", \"k\"})"],
        &["Table.ReplaceValue(@, \"a\", \"o\", Replacer.ReplaceText, {\"t\"})"],
        &["Table.FirstN(@, 100)", "Table.SelectRows(@, each [k] = 2)"],
    ] {
        check(steps, false, true, &o);
    }
    // the first row of each value, and values of two kinds in one column, are this side's
    for steps in [
        &["Table.Distinct(@, {\"k\"})"][..],
        &["Table.Unpivot(@, {\"k\", \"t\"}, \"Attribute\", \"Value\")"],
        &[
            "Table.ReplaceValue(@, 1, \"one\", Replacer.ReplaceValue, {\"k\"})",
            "Table.TransformColumnTypes(@, {{\"k\", type text}})",
        ],
    ] {
        check(steps, false, false, &o);
    }
}

/// A column of the groups that no one needs is not asked for; without one of its keys there would be rows alike.
#[test]
fn aggregates_left_out_are_not_asked_for() {
    let o = options();
    let group = "Table.Group(@, {\"k\", \"t\"}, {{\"n\", each Table.RowCount(_), Int64.Type}, {\"m\", each Table.RowCount(_), Int64.Type}})";
    for (step, folds) in [
        ("Table.RemoveColumns(@, {\"n\"})", true),
        ("Table.RemoveColumns(@, {\"n\", \"m\"})", true),
        ("Table.SelectColumns(@, {\"k\", \"t\", \"m\"})", true),
        // (the groups are read as a table)
        ("Table.SelectColumns(@, {\"t\", \"k\", \"m\"})", true),
        ("Table.RemoveColumns(@, {\"t\"})", true),
    ] {
        check(&[group, step], false, folds, &o);
    }
    check(
        &[
            group,
            "Table.SelectRows(@, each [n] > 1)",
            "Table.RemoveColumns(@, {\"n\"})",
        ],
        false,
        true,
        &o,
    );
}

/// The rows of a merge are those of another query: groups, groups with totals, another merge, changed rows; and its
/// own may be groups with totals.
#[test]
fn merges_of_changed_tables_fold() {
    let o = options();
    let totals = "Table.Group(R, {\"rk\"}, {{\"n\", each Table.RowCount(_), Int64.Type}, {\"s\", each List.Sum([x]), type nullable number}, {\"u\", each List.Sum([x])}})";
    for (other, columns) in [
        ("Table.Distinct(Table.SelectColumns(R, {\"rk\"}))".to_string(), "{\"rk\"}"),
        (totals.to_string(), "{\"s\", \"u\", \"n\"}"),
        (format!("Table.SelectRows({totals}, each [n] > 1)"), "{\"rk\", \"u\"}"),
        ("Table.Sort(R, {{\"x\", Order.Descending}})".to_string(), "{\"rid\", \"x\"}"),
        ("Table.FirstN(Table.Sort(R, {{\"rid\", Order.Descending}}), 3)".to_string(), "{\"rid\", \"x\"}"),
        ("Table.ReplaceValue(R, null, 2, Replacer.ReplaceValue, {\"rk\"})".to_string(), "{\"rid\", \"rk\"}"),
        (
            "Table.ExpandTableColumn(Table.NestedJoin(R, {\"rk\"}, R, {\"rid\"}, \"i\", JoinKind.LeftOuter), \"i\", {\"x\"}, {\"y\"})".to_string(),
            "{\"rid\", \"y\"}",
        ),
    ] {
        for kind in ["LeftOuter", "Inner", "RightOuter", "FullOuter"] {
            let join = format!("Table.NestedJoin(@, {{\"k\"}}, {other}, {{\"rk\"}}, \"j\", JoinKind.{kind})");
            let expand = format!("Table.ExpandTableColumn(@, \"j\", {columns})");
            check(&[&join, &expand], false, true, &o);
            let more = [&join, &expand, "Table.SelectRows(@, each [id] <> 3)", "Table.RemoveColumns(@, {\"t\"})"];
            check(&more, false, true, &o);
        }
    }
    let group = "Table.Group(@, {\"k\"}, {{\"n\", each Table.RowCount(_), Int64.Type}, {\"m\", each List.Sum([id]), type number}})";
    for (l, r) in [("k", "rk"), ("n", "rid")] {
        let join = format!("Table.NestedJoin(@, {{\"{l}\"}}, R, {{\"{r}\"}}, \"j\", JoinKind.LeftOuter)");
        check(&[group, &join, EXPAND], false, true, &o);
    }
    // a sum is a double in M, whose last digits are not the source's: it finds no row there
    let by_sum = "Table.NestedJoin(@, {\"m\"}, R, {\"rid\"}, \"j\", JoinKind.LeftOuter)";
    check(&[group, by_sum, EXPAND], false, false, &o);
}

/// The *Aggregate* choice of a merged column: a row that no row matches has the function of a null, which counts one row
/// and no value.
#[test]
fn a_merged_table_is_aggregated_by_the_source() {
    let o = options();
    let join = |kind: &str| format!("Table.NestedJoin(@, {{\"k\"}}, R, {{\"rk\"}}, \"j\", JoinKind.{kind})");
    let total = "Table.AggregateTableColumn(@, \"j\", {{\"x\", List.Sum, \"Sum of x\"}, {\"x\", List.NonNullCount, \"Values\"}, \
                 {\"rid\", List.Count, \"Rows\"}, {\"rid\", List.Max, \"rk\"}})";
    for kind in [
        "LeftOuter",
        "Inner",
        "RightOuter",
        "FullOuter",
        "LeftAnti",
        "RightAnti",
    ] {
        check(&[&join(kind), total], false, true, &o);
        check(
            &[
                &join(kind),
                total,
                "Table.SelectRows(@, each [Rows] < 2)",
                "Table.RemoveColumns(@, {\"Rows\"})",
            ],
            false,
            true,
            &o,
        );
    }
    // the rows that match, with one row each: what M gives of them is not looked for
    check(&[&join("LeftSemi"), total], false, false, &o);
}

/// An index column is numbered by the source in the order of a sort without ties, whatever follows it.
#[test]
fn an_index_is_numbered_where_the_sort_leaves_no_tie() {
    let o = options();
    for (way, more) in [
        ("Ascending", ""),
        ("Descending", ", 1, 1, Int64.Type"),
        ("Ascending", ", 10, -3"),
    ] {
        let sort = format!("Table.Sort(@, {{{{\"id\", Order.{way}}}}})");
        let index = format!("Table.AddIndexColumn(@, \"n\"{more})");
        for next in [
            "Table.SelectRows(@, each [n] > 2)",
            "Table.Sort(@, {{\"n\", Order.Descending}})",
            "Table.Skip(@, 2)",
            "Table.FillDown(@, {\"k\"})",
            "Table.AddIndexColumn(@, \"again\")",
        ] {
            check(&[&sort, &index, next], true, true, &o);
        }
        check(&[&sort, &index], true, true, &o);
        // the first rows, numbered
        check(&[&sort, "Table.FirstN(@, 4)", &index], true, true, &o);
    }
    let sort = "Table.Sort(@, {{\"id\", Order.Ascending}})";
    for steps in [
        // rows in no order of the source's, or in one that two of them share
        &["Table.AddIndexColumn(@, \"n\")"][..],
        &[
            "Table.Sort(@, {{\"k\", Order.Ascending}})",
            "Table.AddIndexColumn(@, \"n\")",
        ],
        // a fraction, a type a load rounds to or reads otherwise, one number for all
        &[sort, "Table.AddIndexColumn(@, \"n\", 0.5)"],
        &[sort, "Table.AddIndexColumn(@, \"n\", 0, 1, type text)"],
        &[sort, "Table.AddIndexColumn(@, \"n\", 7, 0)"],
    ] {
        let sent = probe(&query(steps, ""), &o).unwrap();
        assert_ne!(sent.folding, Folding::Folded, "{steps:?}");
    }
}

/// The *Keep duplicates* window's steps.
#[test]
fn duplicates_are_kept_by_the_source() {
    let o = options();
    let keep = |keys: &str, more: &str| {
        format!(
            "let c = {keys}, a = Table.Group(@, c, {{{{\"Count\", Table.RowCount, type number}}}}), \
             s = Table.SelectRows(a, each [Count] > 1), r = Table.RemoveColumns(s, \"Count\") \
             in Table.Join(@, c, {more}, c, JoinKind.Inner)"
        )
    };
    check(&[&keep("{\"k\", \"t\"}", "r")], false, true, &o);
    check(
        &[&keep("{\"k\"}", "r"), "Table.SelectRows(@, each [id] > 1)"],
        false,
        true,
        &o,
    );
    // rows alike, which match a row each, and columns more
    let all = "Table.SelectColumns(@, {\"k\"})";
    check(
        &[&format!(
            "let c = {{\"k\"}} in Table.Join(@, c, {all}, c, JoinKind.Inner)"
        )],
        false,
        false,
        &o,
    );
}

#[test]
fn nulls_are_filled_where_the_sort_leaves_no_tie() {
    let o = options();
    for fill in ["FillDown", "FillUp"] {
        for down in ["Order.Ascending", "Order.Descending"] {
            let sort = format!("Table.Sort(@, {{{{\"id\", {down}}}}})");
            let step = format!("Table.{fill}(@, {{\"k\", \"t\"}})");
            check(&[&sort, &step], true, true, &o);
            check(&[&sort, "Table.FirstN(@, 4)", &step], true, true, &o);
            check(
                &[&sort, &step, "Table.SelectRows(@, each [k] = 2)"],
                true,
                true,
                &o,
            );
            check(&[&step, &sort], true, false, &o);
            let ties = format!("Table.Sort(@, {{{{\"k\", {down}}}}})");
            check(&[&ties, &format!("Table.{fill}(@, {{\"t\"}})")], true, false, &o);
            let by_filled = format!("Table.Sort(@, {{{{\"k\", {down}}}, {{\"id\", Order.Ascending}}}})");
            check(&[&by_filled, &step], true, false, &o);
        }
    }
}

/// SQL Server and MySQL refuse a derived table with two names alike but for their case, which M tells apart.
#[test]
fn names_alike_but_for_their_case_are_not_sent_as_one_table() {
    let o = options();
    check(
        &[
            "Table.Unpivot(@, {\"id\", \"k\"}, \"T\", \"Value\")",
            "Table.SelectColumns(@, {\"T\", \"Value\"})",
        ],
        false,
        false,
        &o,
    );
    check(
        &[
            "Table.Group(@, {\"k\"}, {{\"K\", each Table.RowCount(_), Int64.Type}})",
            "Table.SelectRows(@, each [K] > 1)",
            "Table.RenameColumns(@, {{\"K\", \"n\"}})",
        ],
        false,
        false,
        &o,
    );
}

#[test]
fn rows_are_cut_by_their_place_only_where_the_sort_leaves_no_tie() {
    let o = options();
    for cut in [
        "Table.Skip(@, 2)",
        "Table.Range(@, 1, 3)",
        "Table.Range(@, 5)",
        "Table.LastN(@, 3)",
        "Table.RemoveLastN(@, 3)",
    ] {
        for down in ["Order.Ascending", "Order.Descending"] {
            let whole = format!("Table.Sort(@, {{{{\"k\", {down}}}, {{\"id\", Order.Ascending}}}})");
            check(&[&whole, cut], true, true, &o);
            check(&[&whole, "Table.FirstN(@, 6)", cut], true, true, &o);
            check(
                &[&whole, cut, "Table.SelectRows(@, each [id] <> 4)"],
                true,
                true,
                &o,
            );
            let ties = format!("Table.Sort(@, {{{{\"k\", {down}}}}})");
            check(&[&ties, cut], true, false, &o);
        }
    }
    // the sort's key replaced: the rows keep the order of the values before
    let whole = "Table.Sort(@, {{\"id\", Order.Ascending}})";
    let replaced = "Table.ReplaceValue(@, 1, 100, Replacer.ReplaceValue, {\"id\"})";
    check(&[whole, replaced], true, false, &o);
}
