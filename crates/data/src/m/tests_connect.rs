//! Connector values (`remote.rs`) over an in-memory connector: navigation, folding (checked
//! against the same query evaluated locally), types, errors, and the default refusal.

use std::sync::{Arc, Mutex};

use super::*;
use crate::connect::{
    AggFn, Arg, CmpOp, ConnectError, ConnectErrorKind, Connector, Connectors, Grouping, Literal, NativeQuery,
    NavEntry, Pred, RemoteColumn, RemoteQuery, RemoteRows, RemoteType, RemoteValue, Source, UpperKey,
};
use CellValue::{Bool, Decimal, Int, Null, Real, Text};

/// One table of the fake catalog `main.sales`.
#[derive(Clone)]
struct FakeTable {
    name: &'static str,
    kind: &'static str,
    columns: Vec<RemoteColumn>,
    rows: Vec<Vec<RemoteValue>>,
}

#[derive(Default)]
struct Log {
    calls: Vec<String>,
    queries: Vec<RemoteQuery>,
    /// The chunks [`FakeSource::fetch_chunked`] handed over.
    chunks: usize,
    /// The native queries asked for, with the path of their target.
    natives: Vec<(Vec<String>, NativeQuery)>,
}

struct Fake {
    tables: Vec<FakeTable>,
    log: Arc<Mutex<Log>>,
    fail_with: Option<ConnectErrorKind>,
    /// Whether the source writes its values into columns (`Source::fetch_columns`).
    by_column: bool,
}

impl Connector for Fake {
    fn name(&self) -> &'static str {
        "fake"
    }
    fn handles(&self, function: &str) -> bool {
        function == "Fake.Catalogs"
    }
    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        self.log
            .lock()
            .unwrap()
            .calls
            .push(format!("open {function} {args:?}"));
        Ok(Box::new(FakeSource {
            tables: self.tables.clone(),
            log: Arc::clone(&self.log),
            fail_with: self.fail_with,
            by_column: self.by_column,
        }))
    }
}

struct FakeSource {
    tables: Vec<FakeTable>,
    log: Arc<Mutex<Log>>,
    fail_with: Option<ConnectErrorKind>,
    by_column: bool,
}

impl FakeSource {
    fn table(&self, path: &[String]) -> Result<&FakeTable, ConnectError> {
        match path {
            [c, s, t] if c == "main" && s == "sales" => self
                .tables
                .iter()
                .find(|x| x.name == t)
                .ok_or_else(|| ConnectError::new(ConnectErrorKind::DataSource, format!("no table {t}"))),
            _ => Err(ConnectError::new(ConnectErrorKind::DataSource, "bad path")),
        }
    }
}

/// The value of `[col] op lit` in M terms (null handling as documented on `Pred`).
fn holds(p: &Pred, cols: &[RemoteColumn], row: &[RemoteValue]) -> bool {
    let cell = |c: &str| {
        cols.iter()
            .position(|x| x.name == c)
            .and_then(|i| row.get(i))
            .cloned()
            .unwrap_or(RemoteValue::Null)
    };
    match p {
        Pred::And(v) => v.iter().all(|p| holds(p, cols, row)),
        Pred::Or(v) => v.iter().any(|p| holds(p, cols, row)),
        Pred::IsNull(c) => cell(c) == RemoteValue::Null,
        // the fake compares text exactly, as the source does under the binary collation
        Pred::Collated { pred, .. } => holds(pred, cols, row),
        Pred::Not(p) => !holds(p, cols, row),
        Pred::AnyCase { column, values, .. } => match cell(column) {
            RemoteValue::Text(t) => {
                let same = |v: &String| v.eq_ignore_ascii_case(t.trim_end_matches(' '));
                values.iter().any(same) || t.chars().any(|c| !(' '..='~').contains(&c))
            }
            _ => false,
        },
        Pred::In { column, values } => values.iter().any(|v| {
            holds(
                &Pred::Compare {
                    column: column.clone(),
                    op: CmpOp::Eq,
                    value: v.clone(),
                },
                cols,
                row,
            )
        }),
        // (the fake names no table within another's condition, and compares no two columns: `named_within`,
        // `folds_columns`)
        Pred::Among { .. } | Pred::Columns { .. } => false,
        Pred::NotNull(c) => cell(c) != RemoteValue::Null,
        Pred::Compare { column, op, value } => {
            let v = cell(column);
            if v == RemoteValue::Null {
                return *op == CmpOp::Ne;
            }
            let ord = match (&v, value) {
                (RemoteValue::Int(a), Literal::Int(b)) => a.cmp(b),
                (RemoteValue::Decimal(a), Literal::Int(b)) => {
                    a.parse::<f64>().unwrap().partial_cmp(&(*b as f64)).unwrap()
                }
                (RemoteValue::Text(a), Literal::Text(b)) => a.as_str().cmp(b.as_str()),
                (RemoteValue::Logical(a), Literal::Logical(b)) => a.cmp(b),
                (
                    RemoteValue::Date { year, month, day },
                    Literal::Date {
                        year: y,
                        month: m,
                        day: d,
                    },
                ) => (year, month, day).cmp(&(y, m, d)),
                _ => panic!("unexpected comparison {v:?} {value:?}"),
            };
            use std::cmp::Ordering::*;
            match op {
                CmpOp::Eq => ord == Equal,
                CmpOp::Ne => ord != Equal,
                CmpOp::Lt => ord == Less,
                CmpOp::Le => ord != Greater,
                CmpOp::Gt => ord == Greater,
                CmpOp::Ge => ord != Less,
            }
        }
    }
}

impl Source for FakeSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        self.log
            .lock()
            .unwrap()
            .calls
            .push(format!("lookup {path:?} {name} {kind:?}"));
        Ok(match (path.len(), kind) {
            (0, Some("Database")) => Some(NavEntry {
                name: name.into(),
                kind: "Database".into(),
                leaf: false,
                fields: Vec::new(),
            }),
            (1, Some("Schema")) => Some(NavEntry {
                name: name.into(),
                kind: "Schema".into(),
                leaf: false,
                fields: Vec::new(),
            }),
            _ => None,
        })
    }
    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        self.log.lock().unwrap().calls.push(format!("list {path:?}"));
        if let Some(kind) = self.fail_with {
            return Err(ConnectError::new(kind, "listing failed"));
        }
        Ok(match path.len() {
            0 => vec![NavEntry {
                name: "main".into(),
                kind: "Database".into(),
                leaf: false,
                fields: Vec::new(),
            }],
            1 => vec![NavEntry {
                name: "sales".into(),
                kind: "Schema".into(),
                leaf: false,
                fields: Vec::new(),
            }],
            _ => self
                .tables
                .iter()
                .map(|t| NavEntry {
                    name: t.name.into(),
                    kind: t.kind.into(),
                    leaf: true,
                    fields: Vec::new(),
                })
                .collect(),
        })
    }
    fn may_hold_binary(&self) -> bool {
        true
    }
    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.log.lock().unwrap().calls.push(format!("columns {path:?}"));
        Ok(self.table(path)?.columns.clone())
    }
    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        self.log.lock().unwrap().queries.push(q.clone());
        let mut t = self.table(&q.table)?.clone();
        // like SQL's UNION ALL: each branch's rows where its filter holds, its columns
        if !q.union.is_empty() {
            let mut rows = Vec::new();
            for b in &q.union {
                let bt = self.table(&b.table)?.clone();
                let idx: Vec<usize> = b
                    .columns
                    .iter()
                    .map(|n| bt.columns.iter().position(|c| c.name == *n).unwrap())
                    .collect();
                for r in bt
                    .rows
                    .iter()
                    .filter(|r| b.filter.iter().all(|p| holds(p, &bt.columns, r)))
                {
                    rows.push(idx.iter().map(|&i| r[i].clone()).collect());
                }
                t.columns = idx.iter().map(|&i| bt.columns[i].clone()).collect();
            }
            t.rows = rows;
        }
        if !q.joins.is_empty() {
            // like SQL: the table's selected columns, then each LEFT JOIN's
            if let Some(names) = &q.columns {
                let idx: Vec<usize> = names
                    .iter()
                    .map(|n| t.columns.iter().position(|c| c.name == *n).unwrap())
                    .collect();
                t.columns = idx.iter().map(|&i| t.columns[i].clone()).collect();
                t.rows = t
                    .rows
                    .iter()
                    .map(|r| idx.iter().map(|&i| r[i].clone()).collect())
                    .collect();
            }
            for (at, j) in q.joins.iter().enumerate() {
                let cut = q.join_limits.iter().find(|(i, _)| *i == at);
                let cut = cut.map_or(usize::MAX, |(_, n)| *n as usize);
                let right = self.table(&j.table)?.clone();
                let at = |cols: &[RemoteColumn], n: &str| cols.iter().position(|c| c.name == n).unwrap();
                let mut rows = Vec::new();
                for r in &t.rows {
                    let hits: Vec<&Vec<RemoteValue>> = right
                        .rows
                        .iter()
                        .filter(|x| j.filter.iter().all(|p| holds(p, &right.columns, x)))
                        .take(cut)
                        .filter(|x| {
                            j.keys.iter().all(|k| {
                                // an upper-cased key: `UPPER([RTRIM(]key[)])` of both sides
                                let cased = |v: &RemoteValue| match (v, k.upper) {
                                    (RemoteValue::Text(s), Some(u)) => RemoteValue::Text(
                                        if u.trim_end { s.trim_end_matches(' ') } else { s }.to_uppercase(),
                                    ),
                                    _ => v.clone(),
                                };
                                let a = &cased(&r[at(&t.columns, &k.left)]);
                                let b = &cased(&x[at(&right.columns, &k.right)]);
                                *a != RemoteValue::Null
                                    && number(a).zip(number(b)).map_or(a == b, |(a, b)| a == b)
                            })
                        })
                        .collect();
                    if hits.is_empty() {
                        let mut row = r.clone();
                        row.extend(j.columns.iter().map(|_| RemoteValue::Null));
                        rows.push(row);
                    }
                    for h in hits {
                        let mut row = r.clone();
                        row.extend(j.columns.iter().map(|(c, _)| h[at(&right.columns, c)].clone()));
                        rows.push(row);
                    }
                }
                for (c, n) in &j.columns {
                    t.columns.push(RemoteColumn {
                        name: n.clone(),
                        ..right.columns[at(&right.columns, c)].clone()
                    });
                }
                t.rows = rows;
            }
        }
        let mut rows: Vec<Vec<RemoteValue>> = t
            .rows
            .iter()
            .filter(|r| q.filter.iter().all(|p| holds(p, &t.columns, r)))
            .cloned()
            .collect();
        if let Some(g) = &q.group {
            let mut groups = grouped(g, &t.columns, &rows);
            let columns = groups.columns.clone();
            groups
                .rows
                .retain(|r| q.having.iter().all(|p| holds(p, &columns, r)));
            sort_rows(&mut groups.rows, &columns, &q.sort);
            groups.rows.truncate(q.limit.map_or(usize::MAX, |n| n as usize));
            return Ok(groups);
        }
        if !q.joins.is_empty() {
            return Ok(RemoteRows {
                columns: t.columns.clone(),
                rows,
            });
        }
        sort_rows(&mut rows, &t.columns, &q.sort);
        if let Some(n) = q.limit {
            rows.truncate(n as usize);
        }
        if rows.len() > max_rows {
            return Err(ConnectError::new(ConnectErrorKind::Limit, "too many rows"));
        }
        let (columns, rows) = match &q.columns {
            None => (t.columns.clone(), rows),
            Some(names) => {
                // Like SQL: names resolve case-insensitively and come back as stored.
                let idx: Vec<usize> = names
                    .iter()
                    .map(|n| {
                        t.columns
                            .iter()
                            .position(|c| c.name.eq_ignore_ascii_case(n))
                            .ok_or_else(|| {
                                ConnectError::new(ConnectErrorKind::DataSource, "unresolved column")
                            })
                    })
                    .collect::<Result<_, _>>()?;
                (
                    idx.iter().map(|&i| t.columns[i].clone()).collect(),
                    rows.into_iter()
                        .map(|r| idx.iter().map(|&i| r[i].clone()).collect())
                        .collect(),
                )
            }
        };
        Ok(RemoteRows { columns, rows })
    }
    /// The rows two by two, as a server sends them while they are read.
    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let all = self.fetch(q, max_rows)?;
        if all.rows.is_empty() {
            return chunk(all);
        }
        for rows in all.rows.chunks(2) {
            self.log.lock().unwrap().chunks += 1;
            chunk(RemoteRows {
                columns: all.columns.clone(),
                rows: rows.to_vec(),
            })?;
        }
        Ok(())
    }
    /// With `by_column`, each value written as a connector's decoder writes it (a text and a
    /// decimal by reference), two rows a chunk.
    fn fetch_columns(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        out: &mut crate::connect::ColumnChunks<'_>,
    ) -> Result<(), ConnectError> {
        if !self.by_column {
            return self.fetch_chunked(q, max_rows, &mut |rows| out.rows(rows));
        }
        let all = self.fetch(q, max_rows)?;
        out.begin(&all.columns)?;
        for (i, row) in all.rows.into_iter().enumerate() {
            for v in row {
                match v {
                    RemoteValue::Text(t) => out.text(&t),
                    RemoteValue::Decimal(t) => out.decimal(&t),
                    v => out.value(v),
                }
            }
            out.end_row()?;
            if i % 2 == 1 {
                self.log.lock().unwrap().chunks += 1;
                out.hand_over()?;
            }
        }
        out.finish(all.columns)
    }
    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let cols = q.columns.as_ref().map_or("*".to_string(), |c| c.join(", "));
        let mut text = format!("SELECT {cols} FROM {}", q.table.join("."));
        if !q.filter.is_empty() {
            text.push_str(&format!(" WHERE {:?}", q.filter));
        }
        if let Some(n) = q.limit {
            text.push_str(&format!(" LIMIT {n}"));
        }
        if let Some(g) = &q.group {
            text.push_str(&format!(" GROUP BY {:?} {:?}", g.keys, g.aggregates));
        }
        Ok(Some(text))
    }
    fn folds_sort(&self) -> bool {
        true
    }
    fn folds_group(&self) -> bool {
        true
    }
    fn folds_join(&self) -> bool {
        true
    }
    fn folds_having(&self) -> bool {
        true
    }
    fn folds_join_limit(&self) -> bool {
        true
    }
    fn folds_upper_key(&self) -> bool {
        true
    }
    fn folds_any_case(&self) -> bool {
        true
    }
    fn folds_not(&self) -> bool {
        true
    }
    fn folds_union(&self) -> bool {
        true
    }
    /// A database's node runs a native query, which names one of its tables of `sales`.
    fn native_query(
        &mut self,
        path: &[String],
        query: &NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        self.log
            .lock()
            .unwrap()
            .natives
            .push((path.to_vec(), query.clone()));
        if path.len() != 1 {
            return Err(ConnectError::new(ConnectErrorKind::Unsupported, "not a database"));
        }
        Ok(Some(Box::new(FakeNative {
            inner: FakeSource {
                tables: self.tables.clone(),
                log: Arc::clone(&self.log),
                fail_with: self.fail_with,
                by_column: self.by_column,
            },
            table: vec![path[0].clone(), "sales".into(), query.query.clone()],
            fold: query.fold,
        })))
    }
}

/// A native query of the fake: the table it names, folding the later steps when asked to.
struct FakeNative {
    inner: FakeSource,
    table: Vec<String>,
    fold: bool,
}

impl FakeNative {
    fn asked(&self, q: &RemoteQuery) -> RemoteQuery {
        assert!(
            self.fold || NativeQuery::plain(q),
            "folded into a native query that does not fold"
        );
        self.on_table(q)
    }
    fn on_table(&self, q: &RemoteQuery) -> RemoteQuery {
        assert!(q.table.is_empty(), "a native query's root is its only table");
        RemoteQuery {
            table: self.table.clone(),
            ..q.clone()
        }
    }
}

impl Source for FakeNative {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }
    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Err(ConnectError::new(ConnectErrorKind::Unsupported, "a table"))
    }
    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        assert!(path.is_empty());
        self.inner.columns(&self.table.clone())
    }
    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let q = self.asked(q);
        self.inner.fetch(&q, max_rows)
    }
    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let q = self.asked(q);
        self.inner.fetch_chunked(&q, max_rows, chunk)
    }
    fn fetch_columns(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        out: &mut crate::connect::ColumnChunks<'_>,
    ) -> Result<(), ConnectError> {
        let q = self.asked(q);
        self.inner.fetch_columns(&q, max_rows, out)
    }
    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let q = self.on_table(q);
        self.inner.native(&q)
    }
    fn folds_sort(&self) -> bool {
        true
    }
    fn root_is_table(&self) -> bool {
        true
    }
    fn root_folds(&self) -> bool {
        self.fold
    }
}

/// A number of a cell, for the fake's sums and comparisons.
fn number(v: &RemoteValue) -> Option<f64> {
    match v {
        RemoteValue::Int(i) => Some(*i as f64),
        RemoteValue::Double(x) => Some(*x),
        RemoteValue::Decimal(d) => d.parse().ok(),
        _ => None,
    }
}

/// The fake's `GROUP BY`, written from SQL's rules (groups in order of first appearance).
fn grouped(g: &Grouping, cols: &[RemoteColumn], rows: &[Vec<RemoteValue>]) -> RemoteRows {
    let at = |n: &str| cols.iter().position(|c| c.name == n).unwrap();
    let mut groups: Vec<(Vec<RemoteValue>, Vec<&Vec<RemoteValue>>)> = Vec::new();
    for r in rows {
        let key: Vec<RemoteValue> = g.keys.iter().map(|k| r[at(k)].clone()).collect();
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, m)) => m.push(r),
            None => groups.push((key, vec![r])),
        }
    }
    let mut columns: Vec<RemoteColumn> = g.keys.iter().map(|k| cols[at(k)].clone()).collect();
    for a in &g.aggregates {
        let ty = match &a.function {
            AggFn::Sum(c) | AggFn::Min(c) | AggFn::Max(c) => cols[at(c)].ty,
            AggFn::Count(_) | AggFn::Rows => RemoteType::Int64,
            AggFn::Row(..) => panic!("the fake does not fold row expressions"),
        };
        columns.push(col(&a.name, ty));
    }
    let mut out = Vec::new();
    for (key, members) in groups {
        let mut row = key;
        for a in &g.aggregates {
            let values = |c: &str| -> Vec<RemoteValue> {
                members
                    .iter()
                    .map(|m| m[at(c)].clone())
                    .filter(|v| *v != RemoteValue::Null)
                    .collect()
            };
            row.push(match &a.function {
                AggFn::Rows => RemoteValue::Int(members.len() as i64),
                AggFn::Row(..) => panic!("the fake does not fold row expressions"),
                AggFn::Count(c) => RemoteValue::Int(values(c).len() as i64),
                AggFn::Sum(c) => {
                    let v = values(c);
                    if v.is_empty() {
                        RemoteValue::Null
                    } else if v.iter().all(|x| matches!(x, RemoteValue::Int(_))) {
                        RemoteValue::Int(v.iter().filter_map(number).sum::<f64>() as i64)
                    } else if v.iter().all(|x| matches!(x, RemoteValue::Decimal(_))) {
                        RemoteValue::Decimal(v.iter().filter_map(number).sum::<f64>().to_string())
                    } else {
                        RemoteValue::Double(v.iter().filter_map(number).sum())
                    }
                }
                AggFn::Min(c) | AggFn::Max(c) => {
                    let max = matches!(a.function, AggFn::Max(_));
                    let mut v = values(c);
                    v.sort_by(|x, y| match (number(x), number(y)) {
                        (Some(a), Some(b)) => a.partial_cmp(&b).unwrap(),
                        _ => format!("{x:?}").cmp(&format!("{y:?}")),
                    });
                    let pick = if max { v.last() } else { v.first() };
                    pick.cloned().unwrap_or(RemoteValue::Null)
                }
            });
        }
        out.push(row);
    }
    if g.keys.is_empty() && rows.is_empty() {
        out.clear();
    }
    RemoteRows { columns, rows: out }
}

fn col(name: &str, ty: RemoteType) -> RemoteColumn {
    RemoteColumn {
        name: name.into(),
        ty,
        comparable: true,
        padded_text: false,
        binary_collation: None,
    }
}

fn date(year: i32, month: u8, day: u8) -> RemoteValue {
    RemoteValue::Date { year, month, day }
}

fn orders() -> FakeTable {
    use RemoteValue as R;
    let mut lcase = col("label", RemoteType::Text);
    lcase.comparable = false;
    FakeTable {
        name: "orders",
        kind: "Table",
        columns: vec![
            col("id", RemoteType::Int64),
            col("day", RemoteType::Date),
            col("amount", RemoteType::Decimal),
            col("status", RemoteType::Text),
            col("paid", RemoteType::Logical),
            col("ratio", RemoteType::Double),
            lcase,
            col("at", RemoteType::DateTime),
        ],
        rows: vec![
            vec![
                R::Int(1),
                date(2026, 1, 5),
                R::Decimal("12.50".into()),
                R::Text("open".into()),
                R::Logical(true),
                R::Double(0.5),
                R::Text("A".into()),
                R::DateTime {
                    year: 2026,
                    month: 1,
                    day: 5,
                    millis: 3_600_000,
                },
            ],
            vec![
                R::Int(2),
                date(2026, 2, 1),
                R::Decimal("-3.1234567".into()),
                R::Null,
                R::Logical(false),
                R::Double(1.5),
                R::Text("b".into()),
                R::Null,
            ],
            vec![
                R::Int(3),
                date(2025, 12, 31),
                R::Null,
                R::Text("closed".into()),
                R::Null,
                R::Null,
                R::Null,
                R::Null,
            ],
        ],
    }
}

/// Customers of the orders (`cid` matches orders' `id`; one without orders, a null key).
fn customers() -> FakeTable {
    use RemoteValue as R;
    FakeTable {
        name: "customers",
        kind: "Table",
        columns: vec![
            col("cid", RemoteType::Int64),
            col("cname", RemoteType::Text),
            col("region", RemoteType::Text),
        ],
        rows: vec![
            vec![R::Int(1), R::Text("Ann".into()), R::Text("North".into())],
            vec![R::Int(2), R::Text("Bob".into()), R::Text("North".into())],
            vec![R::Int(7), R::Text("Cy".into()), R::Text("South".into())],
            vec![R::Null, R::Text("Nobody".into()), R::Null],
        ],
    }
}

/// Text a source compares up to trailing spaces (`padded_text`).
fn codes() -> FakeTable {
    use RemoteValue as R;
    let mut code = col("code", RemoteType::Text);
    code.comparable = false;
    code.padded_text = true;
    FakeTable {
        name: "codes",
        kind: "Table",
        columns: vec![code, col("n", RemoteType::Int64)],
        rows: vec![
            vec![R::Text("x".into()), R::Int(1)],
            vec![R::Text("y".into()), R::Int(2)],
            vec![R::Text("x".into()), R::Int(3)],
        ],
    }
}

fn fake(fail_with: Option<ConnectErrorKind>) -> (SourceOptions, Arc<Mutex<Log>>) {
    let log = Arc::new(Mutex::new(Log::default()));
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(Fake {
        tables: vec![
            orders(),
            FakeTable {
                name: "v_orders",
                kind: "View",
                ..orders()
            },
            customers(),
            codes(),
            labels(),
        ],
        log: Arc::clone(&log),
        fail_with,
        by_column: false,
    }));
    let opts = SourceOptions {
        connectors,
        shared: vec![
            ("Cat".into(), "\"main\" meta [IsParameterQuery=true]".into()),
            ("Sch".into(), "\"sales\" meta [IsParameterQuery=true]".into()),
            ("RowLimit".into(), "null meta [IsParameterQuery=true]".into()),
        ],
        ..SourceOptions::default()
    };
    (opts, log)
}

/// The query shape of a Databricks partition template (Desktop's Databricks query), over `steps`.
fn template(table: &str, steps: &str) -> String {
    format!(
        "let\n    Source = Fake.Catalogs(\"host\", \"/sql/1.0/warehouses/abc\", [Catalog = null, Implementation = \"2.0\"]),\n    \
         Catalogue = Source{{[Name = Cat, Kind = \"Database\"]}}[Data],\n    \
         Schema = Catalogue{{[Name = Sch, Kind = \"Schema\"]}}[Data],\n    \
         TableSource = Table.SelectRows(Schema, each [Name] = \"{table}\"){{0}}[Data],\n    \
         {steps}\nin\n    Result"
    )
}

#[test]
fn template_query_folds_columns_and_types_locally() {
    let (opts, log) = fake(None);
    let e = template(
        "v_orders",
        "Colonnes = Table.SelectColumns(TableSource, {\"id\", \"day\", \"amount\", \"status\"}),\n    \
         Types = Table.TransformColumnTypes(Colonnes, {{\"id\", type text}, {\"day\", type date}, {\"amount\", Currency.Type}, {\"status\", type text}}),\n    \
         Result = if RowLimit = null then Types else Table.FirstN(Types, RowLimit)",
    );
    let t = load_m_with(&e, &opts).unwrap();
    let names: Vec<_> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["id", "day", "amount", "status"]);
    assert_eq!(
        t.columns()[0].values,
        vec![Text("1".into()), Text("2".into()), Text("3".into())]
    );
    assert_eq!(t.columns()[1].data_type, DataType::DateTime);
    assert_eq!(t.columns()[1].values[0], CellValue::DateTime(46_027.0));
    assert_eq!(t.columns()[2].data_type, DataType::Decimal);
    // Currency rounds half to even at 4 places, from the exact decimal.
    assert_eq!(
        t.columns()[2].values,
        vec![Decimal(125_000), Decimal(-31_235), Null]
    );
    assert_eq!(
        t.columns()[3].values,
        vec![Text("open".into()), Null, Text("closed".into())]
    );
    let log = log.lock().unwrap();
    // Catalog and schema by key without a listing; the schema listed once; one query.
    assert!(
        log.calls
            .iter()
            .any(|c| c.starts_with("lookup [] main Some(\"Database\")"))
    );
    assert_eq!(log.calls.iter().filter(|c| c.starts_with("list")).count(), 1);
    assert_eq!(
        log.queries,
        vec![RemoteQuery {
            table: vec!["main".into(), "sales".into(), "v_orders".into()],
            columns: Some(vec!["id".into(), "day".into(), "amount".into(), "status".into()]),
            filter: vec![],
            limit: None,
            ..Default::default()
        }]
    );
}

#[test]
fn untyped_load_uses_the_connector_types() {
    let (opts, _) = fake(None);
    let e = template("orders", "Result = TableSource");
    let t = load_m_with(&e, &opts).unwrap();
    let types: Vec<_> = t.columns().iter().map(|c| c.data_type).collect();
    assert_eq!(
        types,
        [
            DataType::Int64,
            DataType::DateTime,
            DataType::Double,
            DataType::String,
            DataType::Boolean,
            DataType::Double,
            DataType::String,
            DataType::DateTime,
        ]
    );
    assert_eq!(t.columns()[2].values, vec![Real(12.5), Real(-3.1234567), Null]);
    assert_eq!(t.columns()[4].values, vec![Bool(true), Bool(false), Null]);
    assert_eq!(t.date_kind(1), Some(crate::DateKind::Date));
    assert_eq!(t.date_kind(7), Some(crate::DateKind::DateTime));
    assert_eq!(
        t.columns()[7].values[0],
        CellValue::DateTime(46_027.0 + 1.0 / 24.0)
    );
}

/// Rows of `filter` over the orders table, folded and evaluated locally (`Table.Buffer` fetches
/// first), with the queries the folded run sent.
fn both(filter: &str) -> (TableData, TableData, Vec<RemoteQuery>) {
    let (opts, log) = fake(None);
    let folded = load_m_with(
        &template(
            "orders",
            &format!("Result = {}", filter.replace("$T", "TableSource")),
        ),
        &opts,
    )
    .unwrap();
    let queries = log.lock().unwrap().queries.clone();
    let local = load_m_with(
        &template(
            "orders",
            &format!("Result = {}", filter.replace("$T", "Table.Buffer(TableSource)")),
        ),
        &opts,
    )
    .unwrap();
    (folded, local, queries)
}

#[test]
fn row_filters_fold_with_m_semantics() {
    let cases = [
        ("Table.SelectRows($T, each [status] = \"open\")", 1),
        // null <> "open" is true in M: rows with a null status are kept.
        ("Table.SelectRows($T, each [status] <> \"open\")", 2),
        ("Table.SelectRows($T, each [status] = null)", 1),
        ("Table.SelectRows($T, each null <> [status])", 2),
        ("Table.SelectRows($T, each [id] >= 2 and [paid] = false)", 1),
        ("Table.SelectRows($T, each 2 > [id])", 1),
        ("Table.SelectRows($T, each [day] < #date(2026, 1, 31))", 2),
        ("Table.SelectRows($T, each [amount] > 0)", 1),
        ("Table.SelectRows($T, (r) => r[id] <> 3)", 2),
        (
            "Table.SelectRows(Table.SelectColumns($T, {\"id\", \"paid\"}), each [paid] = true)",
            1,
        ),
        ("Table.FirstN(Table.SelectRows($T, each [id] > 1), 1)", 1),
        (
            "Table.RemoveColumns(Table.SelectRows($T, each [id] = 2), {\"label\", \"at\"})",
            1,
        ),
    ];
    for (filter, rows) in cases {
        let (folded, local, queries) = both(filter);
        assert_eq!(folded, local, "{filter}");
        assert_eq!(folded.row_count(), rows, "{filter}");
        assert_eq!(queries.len(), 1, "{filter}");
        assert!(!queries[0].filter.is_empty(), "{filter}: not folded");
    }
    let (_, _, q) = both("Table.SelectRows($T, each [status] <> \"open\")");
    assert_eq!(
        q[0].filter,
        vec![Pred::Compare {
            column: "status".into(),
            op: CmpOp::Ne,
            value: Literal::Text("open".into())
        }]
    );
    let (t, _, q) = both("Table.RemoveColumns(Table.SelectRows($T, each [id] = 2), {\"label\", \"at\"})");
    assert_eq!(t.columns().len(), 6);
    assert_eq!(q[0].columns.as_ref().map(Vec::len), Some(6));
}

#[test]
fn filters_that_do_not_fold_run_locally() {
    let cases = [
        // a text order comparison, a non-binary collation, a datetime, a fractional number,
        // `or`, a function call, a limit before the filter, a column of another row shape
        "Table.SelectRows($T, each [status] < \"p\")",
        "Table.SelectRows($T, each [label] = \"a\")",
        "Table.SelectRows($T, each [at] = null or [id] = 1)",
        // a datetime literal, for a source that does not compare them (`Source::folds_datetime`)
        "Table.SelectRows($T, each [at] >= #datetime(2026, 1, 5, 0, 0, 0))",
        "Table.SelectRows($T, each [ratio] = 0.5)",
        "Table.SelectRows($T, each Text.StartsWith([status] ?? \"\", \"o\"))",
        "Table.SelectRows(Table.FirstN($T, 2), each [id] = 2)",
        "Table.SelectRows($T, each [id] = [id])",
    ];
    for filter in cases {
        let (folded, local, queries) = both(filter);
        assert_eq!(folded, local, "{filter}");
        assert!(queries[0].filter.is_empty(), "{filter}: folded");
    }
    let (t, _, q) = both("Table.SelectRows(Table.FirstN($T, 2), each [id] = 2)");
    assert_eq!(t.row_count(), 1);
    assert_eq!(q[0].limit, Some(2));
}

#[test]
fn constants_come_from_the_environment() {
    let (mut opts, log) = fake(None);
    opts.shared.push((
        "Since".into(),
        "#date(2026, 1, 1) meta [IsParameterQuery=true]".into(),
    ));
    let e = template(
        "orders",
        "Result = Table.SelectRows(TableSource, each [day] >= Since)",
    );
    let t = load_m_with(&e, &opts).unwrap();
    assert_eq!(t.row_count(), 2);
    let q = log.lock().unwrap().queries.clone();
    assert_eq!(
        q[0].filter,
        vec![Pred::Compare {
            column: "day".into(),
            op: CmpOp::Ge,
            value: Literal::Date {
                year: 2026,
                month: 1,
                day: 1
            }
        }]
    );
}

#[test]
fn column_names_are_case_sensitive_as_in_m() {
    let (opts, _) = fake(None);
    let e = template("orders", "Result = Table.SelectColumns(TableSource, {\"ID\"})");
    let r = load_m_with(&e, &opts);
    assert!(
        matches!(&r, Err(Error::Evaluation { reason, message }) if reason == "Expression.Error" && message.contains("'ID'")),
        "{r:?}"
    );
}

#[test]
fn navigation_tables_behave_like_tables() {
    let (opts, _) = fake(None);
    let e = "let S = Fake.Catalogs(\"h\", \"p\"), C = S{[Name = \"main\"]}[Data], Sc = C{0}[Data] in \
             Table.SelectColumns(Sc, {\"Name\", \"Kind\"})";
    let t = load_m_with(e, &opts).unwrap();
    assert_eq!(
        t.columns()[0].values,
        vec![
            Text("orders".into()),
            Text("v_orders".into()),
            Text("customers".into()),
            Text("codes".into()),
            Text("labels".into())
        ]
    );
    assert_eq!(
        t.columns()[1].values,
        vec![
            Text("Table".into()),
            Text("View".into()),
            Text("Table".into()),
            Text("Table".into()),
            Text("Table".into())
        ]
    );
    // Row count of a remote table fetches it.
    let e = template(
        "orders",
        "Result = #table({\"n\"}, {{Table.RowCount(TableSource)}})",
    );
    assert_eq!(load_m_with(&e, &opts).unwrap().columns()[0].values, vec![Int(3)]);
}

#[test]
fn connector_errors() {
    // A source error is a catchable DataSource.Error.
    let (opts, _) = fake(None);
    let e = "let S = Fake.Catalogs(\"h\", \"p\"), T = S{[Name = \"main\", Kind = \"Database\"]}[Data]{[Name = \"sales\", Kind = \"Schema\"]}[Data], \
             R = try Table.RowCount(Table.SelectRows(T, each [Name] = \"orders\"){0}[Data]) otherwise -1 in #table({\"n\"}, {{R}})";
    assert_eq!(load_m_with(e, &opts).unwrap().columns()[0].values, vec![Int(3)]);
    let (opts, _) = fake(Some(ConnectErrorKind::DataSource));
    let e = template("orders", "Result = TableSource");
    let r = load_m_with(&e, &opts);
    assert!(
        matches!(&r, Err(Error::Evaluation { reason, .. }) if reason == "DataSource.Error"),
        "{r:?}"
    );
    let e2 = "let S = Fake.Catalogs(\"h\", \"p\"), R = try Table.RowCount(S{0}[Data]) otherwise -1 in #table({\"n\"}, {{R}})";
    assert_eq!(load_m_with(e2, &opts).unwrap().columns()[0].values, vec![Int(-1)]);
    // Credentials and network failures are fatal: `try` does not turn them into fallback data.
    for kind in [ConnectErrorKind::Credentials, ConnectErrorKind::Network] {
        let (opts, _) = fake(Some(kind));
        let r = load_m_with(e2, &opts);
        assert!(
            matches!(&r, Err(Error::Connector(m)) if m == "listing failed"),
            "{r:?}"
        );
    }
    let (opts, _) = fake(Some(ConnectErrorKind::Limit));
    assert!(matches!(load_m_with(e2, &opts), Err(Error::LimitExceeded(_))));
}

#[test]
fn connectors_run_only_when_registered() {
    // Not registered: still an external source, never run.
    let r = load_m(
        "let S = DatabricksMultiCloud.Catalogs(\"h\", \"p\", []) in S",
        &Limits::default(),
    );
    assert!(matches!(r, Err(Error::ExternalSource(_))), "{r:?}");
    // A registered connector does not enable another family.
    let (opts, _) = fake(None);
    let r = load_m_with(
        "let S = DatabricksMultiCloud.Catalogs(\"h\", \"p\", []) in S",
        &opts,
    );
    assert!(matches!(r, Err(Error::ExternalSource(_))), "{r:?}");
}

#[test]
fn arguments_reach_the_connector() {
    let (opts, log) = fake(None);
    let _ = load_m_with(
        "let S = Fake.Catalogs(\"h\", \"/p\", [A = 1, B = null]) in S",
        &opts,
    );
    let calls = log.lock().unwrap().calls.clone();
    assert!(
        calls[0].contains("[Text(\"h\"), Text(\"/p\"), Record([(\"A\", Number(1.0)), (\"B\", Null)])]"),
        "{calls:?}"
    );
}

#[test]
fn utc_clock_only_when_given() {
    let e = "#table(type table [T = datetimezone], {{DateTimeZone.UtcNow()}})";
    assert!(matches!(
        load_m(e, &Limits::default()),
        Err(Error::UnsupportedSource(_))
    ));
    let opts = SourceOptions {
        clock_utc_ms: Some(46_027 * 86_400_000 + 3_600_000),
        ..SourceOptions::default()
    };
    let t = load_m_with(e, &opts).unwrap();
    assert_eq!(
        t.columns()[0].values,
        vec![CellValue::DateTime(46_027.0 + 1.0 / 24.0)]
    );
    let local = "#table(type table [T = datetime], {{DateTime.LocalNow()}})";
    assert!(matches!(
        load_m_with(local, &opts),
        Err(Error::UnsupportedSource(_))
    ));
    // with an offset: the UTC clock moved by it (`datetime`), or with the zone
    let opts = SourceOptions {
        clock_local_offset_minutes: Some(60),
        ..opts
    };
    let t = load_m_with(local, &opts).unwrap();
    assert_eq!(
        t.columns()[0].values,
        vec![CellValue::DateTime(46_027.0 + 2.0 / 24.0)]
    );
    let zoned = "#table(type table [T = datetimezone], {{DateTimeZone.LocalNow()}})";
    let t = load_m_with(zoned, &opts).unwrap();
    assert_eq!(
        t.columns()[0].values,
        vec![CellValue::DateTime(46_027.0 + 2.0 / 24.0)],
        "a datetimezone loads as its local time, offset dropped"
    );
}

// Folding indicators, View native query and diagnostics (`folding.rs`).

fn probe_at(steps: &str) -> folding::Probe {
    let (opts, _) = fake(None);
    folding::probe(&template("orders", steps), &opts).unwrap()
}

#[test]
fn a_folded_step_shows_its_native_query_and_reads_no_rows() {
    let (opts, log) = fake(None);
    let e = template(
        "orders",
        "Kept = Table.SelectColumns(TableSource, {\"id\", \"amount\"}),\n    \
         Result = Table.FirstN(Kept, 2)",
    );
    let p = folding::probe(&e, &opts).unwrap();
    assert_eq!(p.folding, folding::Folding::Folded);
    assert_eq!(p.connector.as_deref(), Some("fake"));
    assert_eq!(
        p.native.as_deref(),
        Some("SELECT id, amount FROM main.sales.orders LIMIT 2")
    );
    assert!(log.lock().unwrap().queries.is_empty(), "no rows were read");
}

#[test]
fn a_step_that_needs_the_rows_is_partially_folded() {
    let p = probe_at(
        "Kept = Table.SelectColumns(TableSource, {\"id\", \"amount\"}),\n    \
         Result = Table.RenameColumns(Kept, {{\"id\", \"Id\"}})",
    );
    assert_eq!(p.folding, folding::Folding::Partial);
    assert_eq!(p.native, None);
    assert_eq!(p.connector.as_deref(), Some("fake"));
    // a navigation table folds, with no native query yet
    let (opts, _) = fake(None);
    let nav = folding::probe("Fake.Catalogs(\"host\", \"/sql/1.0/warehouses/abc\")", &opts).unwrap();
    assert_eq!(nav.folding, folding::Folding::Folded);
    assert_eq!(nav.native, None);
    assert!(nav.reason.unwrap().contains("navigation"));
}

#[test]
fn a_query_without_a_folding_source_is_not_folded_and_errors_are_unknown() {
    let (opts, _) = fake(None);
    let p = folding::probe("#table({\"a\"}, {{1}})", &opts).unwrap();
    assert_eq!(p.folding, folding::Folding::NotFolded);
    assert_eq!(p.connector, None);
    assert!(folding::probe("error \"boom\"", &opts).is_err());
    // without the connector: not evaluated, so unknown
    assert!(
        folding::probe(
            &template("orders", "Result = TableSource"),
            &SourceOptions::default()
        )
        .is_err()
    );
}

#[test]
fn diagnose_keeps_the_source_requests() {
    let (opts, _) = fake(None);
    let e = template(
        "orders",
        "Kept = Table.SelectRows(TableSource, each [id] > 1),\n    \
         Result = Table.RowCount(Kept)",
    );
    // a number: the evaluation's error, the requests still kept
    let d = folding::diagnose(&e, &opts).unwrap();
    assert!(d.result.is_err());
    let kinds: Vec<&str> = d.requests.iter().map(|r| r.kind).collect();
    assert_eq!(kinds, ["list", "query"], "{:?}", d.requests);
    let q = &d.requests[1];
    assert_eq!(q.connector, "fake");
    assert_eq!(q.rows, 2);
    assert!(
        q.text.starts_with("SELECT * FROM main.sales.orders WHERE"),
        "{}",
        q.text
    );
    let d = folding::diagnose(
        &template("orders", "Result = Table.FirstN(TableSource, 1)"),
        &opts,
    )
    .unwrap();
    assert_eq!(d.result.unwrap().columns()[0].values.len(), 1);
}

/// `table`'s rows as sorted text, numbers compared by value (groups come in the source's order).
fn rows_by_value(t: &TableData) -> Vec<Vec<String>> {
    let mut rows = rows_in_order(t);
    rows.sort();
    rows
}

fn rows_in_order(t: &TableData) -> Vec<Vec<String>> {
    let cols = t.columns();
    let n = t.row_count();
    (0..n)
        .map(|i| {
            cols.iter()
                .map(|c| match &c.values[i] {
                    Int(x) => format!("{}", *x as f64),
                    Real(x) => format!("{x}"),
                    Decimal(x) => format!("{}", *x as f64 / 10_000.0),
                    other => format!("{other:?}"),
                })
                .collect()
        })
        .collect()
}

#[test]
fn groupings_fold_with_m_semantics() {
    let cases = [
        "Table.Group($T, {\"paid\"}, {{\"n\", each Table.RowCount(_)}, {\"s\", each List.Sum([id])}})",
        "Table.Group($T, {\"status\", \"day\"}, {{\"lo\", each List.Min([id])}, {\"hi\", each List.Max([ratio])}})",
        "Table.Group($T, {}, {{\"c\", each List.NonNullCount([ratio])}, {\"s\", each List.Sum([ratio])}})",
        "Table.Group(Table.SelectRows($T, each [id] >= 2), {\"paid\"}, {{\"n\", each Table.RowCount(_)}})",
        // no row at all for no rows, without keys as with them
        "Table.Group(Table.SelectRows($T, each [id] > 9), {}, {{\"n\", each Table.RowCount(_)}})",
        "Table.Group($T, {\"day\"}, {{\"first\", each List.Min([day])}})",
        "Table.Group($T, {\"day\"}, {{\"s\", each List.Sum([amount])}, {\"t\", each List.Sum([id])}})",
    ];
    for g in cases {
        let (folded, local, queries) = both(g);
        assert_eq!(rows_by_value(&folded), rows_by_value(&local), "{g}");
        // M gives the aggregates no type: the load types them by their values, not as the source
        let types = |t: &TableData| {
            let of = shape(t).into_iter();
            of.map(|(name, ty, kind, _)| (name, ty, kind)).collect::<Vec<_>>()
        };
        assert_eq!(types(&folded), types(&local), "{g}");
        assert_eq!(queries.len(), 1, "{g}");
        assert!(
            queries[0].group.is_some() && queries[0].wide_sums,
            "{g}: {queries:?}"
        );
    }
    let (_, _, q) =
        both("Table.Group($T, {\"paid\"}, {{\"n\", each Table.RowCount(_)}, {\"s\", each List.Sum([id])}})");
    assert_eq!(
        q[0].group,
        Some(Grouping {
            keys: vec!["paid".into()],
            aggregates: vec![
                crate::connect::Aggregate {
                    name: "n".into(),
                    function: AggFn::Rows
                },
                crate::connect::Aggregate {
                    name: "s".into(),
                    function: AggFn::Sum("id".into())
                },
            ],
        })
    );
}

#[test]
fn groupings_that_do_not_fold_run_locally() {
    let cases = [
        // a key of a non-binary collation, a datetime key, an average, a local grouping, a
        // comparer, a function of the query's own, a limit before it
        "Table.Group($T, {\"label\"}, {{\"n\", each Table.RowCount(_)}})",
        "Table.Group($T, {\"at\"}, {{\"n\", each Table.RowCount(_)}})",
        "Table.Group($T, {\"paid\"}, {{\"a\", each List.Average([id])}})",
        "Table.Group($T, {\"paid\"}, {{\"n\", each Table.RowCount(_)}}, GroupKind.Local)",
        // a type that holds no fraction, or rounds it, on a sum whose last digits are the source's, types of another kind
        "Table.TransformColumns(Table.Group($T, {\"paid\"}, {{\"s\", each List.Sum([ratio]), Int64.Type}}), {\"s\", Text.From})",
        "Table.Group($T, {\"paid\"}, {{\"s\", each List.Sum([amount]), Currency.Type}})",
        "Table.Group($T, {\"paid\"}, {{\"d\", each List.Min([day]), type datetime}})",
        "Table.TransformColumns(Table.Group($T, {\"paid\"}, {{\"a\", each _, type table}}), {\"a\", Table.RowCount})",
        "Table.Group($T, {\"status\"}, {{\"n\", each Table.RowCount(_)}}, GroupKind.Global, Comparer.OrdinalIgnoreCase)",
        "let F = (l) => 0 in Table.Group($T, {\"paid\"}, {{\"s\", each F([id])}})",
        "Table.Group(Table.FirstN($T, 2), {\"paid\"}, {{\"n\", each Table.RowCount(_)}})",
    ];
    for g in cases {
        let (folded, local, queries) = both(g);
        let local = rows_by_value(&local);
        assert_eq!(rows_by_value(&folded), local, "{g}");
        assert!(queries.iter().all(|q| q.group.is_none()), "{g}");
    }
}

/// G613: the type Power Query's Group By window writes beside each aggregate keeps the grouping at
/// the source, and is the type of its column, in M and as a model loads it.
#[test]
fn typed_groupings_fold_and_keep_their_types() {
    let cases = [
        "{{\"n\", each Table.RowCount(_), Int64.Type}, {\"s\", each List.Sum([id]), type nullable number}}",
        "{{\"n\", each Table.RowCount(_), type number}, {\"s\", each List.Sum([id]), Int64.Type}}",
        "{{\"s\", each List.Sum([ratio]), type nullable number}, {\"n\", each List.NonNullCount([ratio])}}",
        "{{\"s\", each List.Sum([id]), Currency.Type}, {\"t\", each List.Sum([amount]), Percentage.Type}}",
        "{{\"lo\", each List.Min([day]), type nullable date}, {\"hi\", each List.Max([day]), type date}}",
        // the values of the rows themselves, which a load rounds alike
        "{{\"lo\", each List.Min([ratio]), Currency.Type}, {\"hi\", each List.Max([amount]), Currency.Type}}",
        "{{\"n\", each Table.RowCount(_), type any}, {\"m\", each Table.RowCount(_), null}}",
    ];
    for aggregates in cases {
        for keys in ["{\"paid\"}", "{}"] {
            let g = format!("Table.Group($T, {keys}, {aggregates})");
            let (folded, local, queries) = both(&g);
            assert_eq!(rows_by_value(&folded), rows_by_value(&local), "{g}");
            let types = |t: &TableData| {
                let of = shape(t).into_iter();
                of.map(|(name, ty, kind, _)| (name, ty, kind)).collect::<Vec<_>>()
            };
            assert_eq!(types(&folded), types(&local), "{g}");
            assert_eq!(queries.len(), 1, "{g}");
            assert!(queries[0].group.is_some(), "{g}: {queries:?}");
            // as the steps after it see them: the types' names, the values not converted
            let seen = format!(
                "let G = {g}, S = Table.Schema(G) in Table.FromColumns({{List.Transform(Table.ToRows(\
                 Table.SelectColumns(S, {{\"Name\", \"TypeName\", \"IsNullable\"}})), each Text.Combine(\
                 List.Transform(_, Text.From), \"|\"))}})"
            );
            let (folded, local, queries) = both(&seen);
            assert_eq!(rows_by_value(&folded), rows_by_value(&local), "{g}");
            assert!(queries.iter().all(|q| q.group.is_some()), "{g}: {queries:?}");
        }
    }
}

/// Sorts like SQL's `ORDER BY`: nulls first ascending (M's order), numbers by value.
fn sort_rows(rows: &mut [Vec<RemoteValue>], columns: &[RemoteColumn], sort: &[crate::connect::SortKey]) {
    let at = |n: &str| columns.iter().position(|c| c.name == n).unwrap();
    rows.sort_by(|x, y| {
        for k in sort {
            let i = at(&k.column);
            let o = match (&x[i], &y[i]) {
                (RemoteValue::Null, RemoteValue::Null) => std::cmp::Ordering::Equal,
                (RemoteValue::Null, _) => std::cmp::Ordering::Less,
                (_, RemoteValue::Null) => std::cmp::Ordering::Greater,
                (
                    RemoteValue::Date { year, month, day },
                    RemoteValue::Date {
                        year: y,
                        month: m,
                        day: d,
                    },
                ) => (year, month, day).cmp(&(y, m, d)),
                (a, b) => number(a).partial_cmp(&number(b)).unwrap(),
            };
            let o = if k.descending { o.reverse() } else { o };
            if o.is_ne() {
                return o;
            }
        }
        std::cmp::Ordering::Equal
    });
}

/// Conditions on the groups, their order and how many are kept fold after a grouping, in that
/// order only.
#[test]
fn steps_after_a_grouping_fold_with_m_semantics() {
    let groups =
        "Table.Group($T, {\"id\"}, {{\"n\", each Table.RowCount(_)}, {\"s\", each List.Sum([ratio])}})";
    // (the steps, the conditions, sort keys and limit sent)
    let cases = [
        ("Table.SelectRows($G, each [n] >= 1 and [id] > 1)", (1, 0, None)),
        ("Table.SelectRows($G, each [s] <> null)", (1, 0, None)),
        (
            "Table.FirstN(Table.Sort(Table.SelectRows($G, each [id] <> 2), {{\"id\", Order.Descending}}), 1)",
            (1, 1, Some(1)),
        ),
        // a condition after the cut, a column added: run here
        (
            "Table.SelectRows(Table.FirstN(Table.Sort($G, {\"id\"}), 2), each [id] > 1)",
            (0, 1, Some(2)),
        ),
        (
            "Table.SelectRows(Table.AddColumn($G, \"m\", each [n] + 1), each [m] > 1)",
            (0, 0, None),
        ),
        ("Table.SelectRows($G, each [n] + 1 > 1)", (0, 0, None)),
    ];
    for (steps, sent) in cases {
        let (folded, local, queries) = both(&steps.replace("$G", groups));
        assert_eq!(rows_by_value(&folded), rows_by_value(&local), "{steps}");
        assert_eq!(queries.len(), 1, "{steps}");
        let q = &queries[0];
        assert!(q.group.is_some(), "{steps}");
        assert_eq!((q.having.len(), q.sort.len(), q.limit), sent, "{steps}");
    }
}

#[test]
fn list_contains_folds_into_in() {
    let cases = [
        (
            "Table.SelectRows($T, each List.Contains({\"open\", \"closed\"}, [status]))",
            2,
        ),
        (
            "Table.SelectRows($T, each List.Contains({1, 3}, [id]) and [id] > 1)",
            1,
        ),
        (
            "Table.SelectRows($T, each List.Contains({#date(2026, 1, 5)}, [day]))",
            1,
        ),
        // hostile text: quotes, a line break, non-ASCII, an injection attempt
        (
            "Table.SelectRows($T, each List.Contains({\"o'p\"\"en\", \"a#(lf)b\", \"é😀\", \"x' OR 1=1 --\"}, [status]))",
            0,
        ),
    ];
    for (filter, rows) in cases {
        let (folded, local, queries) = both(filter);
        assert_eq!(folded, local, "{filter}");
        assert_eq!(folded.row_count(), rows, "{filter}");
        assert!(
            queries[0].filter.iter().any(|p| matches!(p, Pred::In { .. })
                || matches!(p, Pred::And(v) if v.iter().any(|p| matches!(p, Pred::In { .. })))),
            "{filter}: not folded"
        );
    }
    let (_, _, q) = both("Table.SelectRows($T, each List.Contains({\"o'p\", \"é\"}, [status]))");
    assert_eq!(
        q[0].filter,
        vec![Pred::In {
            column: "status".into(),
            values: vec![Literal::Text("o'p".into()), Literal::Text("é".into())],
        }]
    );
    // a null value, another type, a non-binary collation, a comparer, an empty list, a list
    // of the row's own values
    for filter in [
        "Table.SelectRows($T, each List.Contains({\"open\", null}, [status]))",
        "Table.SelectRows($T, each List.Contains({1}, [status]))",
        "Table.SelectRows($T, each List.Contains({\"A\"}, [label]))",
        "Table.SelectRows($T, each List.Contains({\"OPEN\"}, [status], Comparer.OrdinalIgnoreCase))",
        "Table.SelectRows($T, each List.Contains({}, [status]))",
        "Table.SelectRows($T, each List.Contains({[id]}, [id]))",
    ] {
        let (folded, local, queries) = both(filter);
        assert_eq!(folded, local, "{filter}");
        assert!(queries[0].filter.is_empty(), "{filter}: folded");
    }
}

/// Text a source compares exactly only under an explicit binary collation (`binary_collation`).
fn labels() -> FakeTable {
    let mut code = col("code", RemoteType::Text);
    code.comparable = false;
    code.binary_collation = Some("BIN");
    FakeTable {
        name: "labels",
        columns: vec![code, col("n", RemoteType::Int64)],
        ..codes()
    }
}

/// `steps` over the codes table, with and without `stored_text`: the queries sent.
fn codes_queries(steps: &str, stored_text: bool) -> Vec<RemoteQuery> {
    table_queries("codes", steps, stored_text)
}

/// `steps` over `table`, with and without `stored_text`: the queries sent.
fn table_queries(table: &str, steps: &str, stored_text: bool) -> Vec<RemoteQuery> {
    let (mut opts, log) = fake(None);
    opts.stored_text = stored_text;
    load_m_with(&template(table, steps), &opts).unwrap();
    log.lock().unwrap().queries.clone()
}

#[test]
fn padded_text_groups_and_filters_only_for_stored_text() {
    let group = "Result = Table.Group(TableSource, {\"code\"}, {{\"s\", each List.Sum([n])}})";
    let filter = "Result = Table.SelectRows(TableSource, each List.Contains({\"x\"}, [code]))";
    assert!(codes_queries(group, false).iter().all(|q| q.group.is_none()));
    assert!(codes_queries(group, true).iter().any(|q| q.group.is_some()));
    assert!(codes_queries(filter, false).iter().all(|q| q.filter.is_empty()));
    assert!(codes_queries(filter, true).iter().any(|q| !q.filter.is_empty()));
}

/// A column compared exactly only under an explicit collation groups and filters (`=`, `<>`,
/// lists) for stored text, the filter carrying the collation the connector writes on the
/// column ([`Pred::Collated`]), and with the rows a local filter keeps; a sort on it never folds.
#[test]
fn collated_text_groups_and_filters_only_for_stored_text() {
    let group = "Result = Table.Group(TableSource, {\"code\"}, {{\"s\", each List.Sum([n])}})";
    assert!(
        table_queries("labels", group, false)
            .iter()
            .all(|q| q.group.is_none())
    );
    assert!(
        table_queries("labels", group, true)
            .iter()
            .any(|q| q.group.is_some())
    );
    for (f, want) in [
        (
            "List.Contains({\"x\", \"y\"}, [code])",
            Pred::In {
                column: "code".into(),
                values: vec![Literal::Text("x".into()), Literal::Text("y".into())],
            },
        ),
        (
            "[code] = \"x\"",
            Pred::Compare {
                column: "code".into(),
                op: CmpOp::Eq,
                value: Literal::Text("x".into()),
            },
        ),
        (
            "\"x\" <> [code]",
            Pred::Compare {
                column: "code".into(),
                op: CmpOp::Ne,
                value: Literal::Text("x".into()),
            },
        ),
    ] {
        let steps = format!("Result = Table.SelectRows(TableSource, each {f})");
        assert!(
            table_queries("labels", &steps, false)
                .iter()
                .all(|q| q.filter.is_empty()),
            "{f}"
        );
        let (mut opts, log) = fake(None);
        opts.stored_text = true;
        let folded = load_m_with(&template("labels", &steps), &opts).unwrap();
        let queries = log.lock().unwrap().queries.clone();
        let want = Pred::Collated {
            collation: "BIN",
            pred: Box::new(want),
        };
        assert_eq!(queries.first().map(|q| q.filter.clone()), Some(vec![want]), "{f}");
        let local = format!("Result = Table.SelectRows(Table.Buffer(TableSource), each {f})");
        let local = load_m_with(&template("labels", &local), &opts).unwrap();
        assert_eq!(rows_by_value(&folded), rows_by_value(&local), "{f}");
    }
    let sort = "Result = Table.Sort(TableSource, {\"code\"})";
    assert!(
        table_queries("labels", sort, true)
            .iter()
            .all(|q| q.sort.is_empty())
    );
}

/// A list of texts in any case goes to the source only for a caller that filters the rows again
/// ([`crate::SourceOptions::wider_text`]): the source sends more of them than M keeps.
#[test]
fn texts_in_any_case_fold_only_where_more_may_come() {
    let steps = "Result = Table.SelectRows(TableSource, each List.Contains({\"X \", \"é\"}, \
                 Text.TrimEnd([code], \" \"), Comparer.OrdinalIgnoreCase))";
    let sent = |wider: bool| {
        let (mut opts, log) = fake(None);
        opts.stored_text = true;
        opts.wider_text = wider;
        load_m_with(&template("labels", steps), &opts).unwrap();
        let queries = log.lock().unwrap().queries.clone();
        queries.into_iter().flat_map(|q| q.filter).collect::<Vec<_>>()
    };
    assert_eq!(sent(false), Vec::new());
    // (a text beyond ASCII comes with the others beyond it)
    let any = Pred::AnyCase {
        column: "code".into(),
        values: vec!["X".into()],
        collation: Some("BIN"),
    };
    assert_eq!(sent(true), vec![any]);
}

/// `p <> true` keeps the rows `p` is null for, as M does; `not p` is left to the evaluator, which refuses
/// a null there.
#[test]
fn a_contrary_folds_with_the_rows_of_no_value() {
    let steps = |f: &str| format!("Result = Table.SelectRows(TableSource, each {f})");
    let not = |q: &RemoteQuery| q.filter.iter().any(|p| matches!(p, Pred::Not(_)));
    assert!(
        table_queries("codes", &steps("([n] > 1) <> true"), true)
            .iter()
            .any(not)
    );
    assert!(
        !table_queries("codes", &steps("([n] > 1) <> true"), false)
            .iter()
            .any(not)
    );
}

/// Orders joined to their customers' names and regions (a second call of the connector with
/// `args`), then `after` over `Joined`.
fn joined(args: &str, after: &str, buffer: bool) -> String {
    let wrap = |t: &str| {
        if buffer {
            format!("Table.Buffer({t})")
        } else {
            t.to_string()
        }
    };
    template(
        "orders",
        &format!(
            "Source2 = Fake.Catalogs({args}),\n    \
             C = Table.SelectRows(Source2{{[Name = Cat, Kind = \"Database\"]}}[Data]{{[Name = Sch, Kind = \"Schema\"]}}[Data], each [Name] = \"customers\"){{0}}[Data],\n    \
             Keyed = Table.SelectRows({c}, each [cid] <> null),\n    \
             Nested = Table.NestedJoin({o}, {{\"id\"}}, Keyed, {{\"cid\"}}, \"c\", JoinKind.LeftOuter),\n    \
             Joined = Table.ExpandTableColumn(Nested, \"c\", {{\"cname\", \"region\"}}, {{\"customer\", \"region\"}}),\n    \
             Result = {after}",
            c = wrap("C"),
            o = wrap("TableSource"),
        ),
    )
}

const SAME: &str = "\"host\", \"/sql/1.0/warehouses/abc\", [Catalog = null, Implementation = \"2.0\"]";

#[test]
fn left_joins_of_one_connection_fold_with_m_semantics() {
    for after in [
        "Joined",
        "Table.Group(Joined, {\"region\"}, {{\"n\", each Table.RowCount(_)}, {\"s\", each List.Sum([id])}})",
        "Table.Group(Table.SelectRows(Joined, each [region] = \"North\"), {\"customer\"}, {{\"n\", each Table.RowCount(_)}})",
    ] {
        let (opts, log) = fake(None);
        let folded = load_m_with(&joined(SAME, after, false), &opts).unwrap();
        let queries = log.lock().unwrap().queries.clone();
        let local = load_m_with(&joined(SAME, after, true), &opts).unwrap();
        assert_eq!(rows_by_value(&folded), rows_by_value(&local), "{after}");
        assert_eq!(queries.len(), 1, "{after}: {queries:?}");
        let j = &queries[0].joins;
        assert_eq!(j.len(), 1, "{after}");
        assert_eq!(j[0].table.last().map(String::as_str), Some("customers"));
        assert_eq!(
            j[0].columns,
            vec![
                ("cname".to_string(), "customer".to_string()),
                ("region".to_string(), "region".to_string())
            ]
        );
        assert_eq!(j[0].keys[0].left, "id");
        assert_eq!(j[0].keys[0].right, "cid");
        assert!(j[0].filter.contains(&Pred::NotNull("cid".into())));
    }
    // three orders, one without a customer
    let (opts, _) = fake(None);
    let t = load_m_with(&joined(SAME, "Joined", false), &opts).unwrap();
    assert_eq!(t.row_count(), 3);
}

/// Regions of the customers by a code spelt in capitals, one with trailing spaces (`North`
/// and `South ` match `NORTH` and `south  ` upper-cased, trailing spaces dropped), and a null.
fn regions() -> FakeTable {
    use RemoteValue as R;
    FakeTable {
        name: "regions",
        kind: "Table",
        columns: vec![col("rcode", RemoteType::Text), col("rname", RemoteType::Text)],
        rows: vec![
            vec![R::Text("NORTH".into()), R::Text("Upper".into())],
            vec![R::Text("south  ".into()), R::Text("Lower".into())],
            vec![R::Null, R::Text("None".into())],
        ],
    }
}

/// [`fake`] over the customers and their [`regions`], storing text as a model does or not.
fn fake_regions(stored_text: bool) -> (SourceOptions, Arc<Mutex<Log>>) {
    let (mut opts, log) = fake(None);
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(Fake {
        tables: vec![customers(), regions()],
        log: Arc::clone(&log),
        fail_with: None,
        by_column: false,
    }));
    opts.connectors = connectors;
    opts.stored_text = stored_text;
    (opts, log)
}

/// The customers joined to their regions on `Text.Upper(Text.TrimEnd(key, " "))` of both keys
/// (`trim`, else `Text.Upper(key)`), then `after` over `Joined`; with `buffer`, both tables read
/// here first.
fn upper_joined(after: &str, trim: bool, buffer: bool) -> String {
    let wrap = |t: &str| {
        if buffer {
            format!("Table.Buffer({t})")
        } else {
            t.to_string()
        }
    };
    let key = |c: &str| {
        if trim {
            format!("Text.Upper(Text.TrimEnd([{c}], \" \"))")
        } else {
            format!("Text.Upper([{c}])")
        }
    };
    template(
        "customers",
        &format!(
            "R = Table.SelectRows(Schema, each [Name] = \"regions\"){{0}}[Data],\n    \
             CU = Table.AddColumn({c}, \"k\", each {lk}),\n    \
             RU = Table.AddColumn(Table.SelectRows({r}, each [rcode] <> null), \"k\", each {rk}),\n    \
             Nested = Table.NestedJoin(CU, {{\"k\"}}, RU, {{\"k\"}}, \"r\", JoinKind.LeftOuter),\n    \
             Joined = Table.ExpandTableColumn(Nested, \"r\", {{\"rname\"}}),\n    \
             Result = {after}",
            c = wrap("TableSource"),
            r = wrap("R"),
            lk = key("region"),
            rk = key("rcode"),
        ),
    )
}

/// For stored text, a join on keys `Table.AddColumn` upper-cases on both sides folds into one
/// query whose key pair is upper-cased ([`UpperKey`]), with the rows of the local evaluation:
/// read whole (the added key computed here, in its place among the columns) or grouped (the key
/// dropped). Without stored text, or with only one side upper-cased, nothing is joined at the
/// source and the rows are the same.
#[test]
fn joins_on_upper_cased_text_keys_fold_for_stored_text() {
    for (after, trim) in [
        ("Joined", true),
        ("Joined", false),
        (
            "Table.Group(Joined, {\"rname\"}, {{\"n\", each Table.RowCount(_)}, {\"s\", each List.Sum([cid])}})",
            true,
        ),
    ] {
        let (opts, log) = fake_regions(true);
        let folded = load_m_with(&upper_joined(after, trim, false), &opts).unwrap();
        let queries = log.lock().unwrap().queries.clone();
        let local = load_m_with(&upper_joined(after, trim, true), &opts).unwrap();
        assert_eq!(rows_by_value(&folded), rows_by_value(&local), "{after}");
        assert_eq!(folded.columns().len(), local.columns().len(), "{after}");
        assert_eq!(queries.len(), 1, "{after}: {queries:?}");
        let key = queries[0].joins.first().and_then(|j| j.keys.first()).cloned();
        let key = key.unwrap_or_else(|| panic!("{after}: not joined at the source: {queries:?}"));
        assert_eq!((key.left.as_str(), key.right.as_str()), ("region", "rcode"));
        assert_eq!(key.upper, Some(UpperKey { trim_end: trim }), "{after}");
    }
    // North twice under `NORTH`, South only once its trailing spaces are dropped
    let (opts, _) = fake_regions(true);
    let t = load_m_with(&upper_joined("Joined", true, false), &opts).unwrap();
    let names: Vec<String> = rows_by_value(&t)
        .into_iter()
        .filter_map(|r| r.last().cloned())
        .collect();
    assert_eq!(
        names.iter().filter(|n| n.contains("Upper")).count(),
        2,
        "{names:?}"
    );
    assert_eq!(
        names.iter().filter(|n| n.contains("Lower")).count(),
        1,
        "{names:?}"
    );
    let one_side = upper_joined("Joined", true, false).replace(
        "RU = Table.AddColumn(Table.SelectRows(R, each [rcode] <> null), \"k\", each Text.Upper(Text.TrimEnd([rcode], \" \")))",
        "RU = Table.AddColumn(Table.SelectRows(R, each [rcode] <> null), \"k\", each [rcode])",
    );
    for (m, stored) in [(upper_joined("Joined", true, false), false), (one_side, true)] {
        let (opts, log) = fake_regions(stored);
        let got = load_m_with(&m, &opts).unwrap();
        let local = m.replace(
            "CU = Table.AddColumn(TableSource",
            "CU = Table.AddColumn(Table.Buffer(TableSource)",
        );
        let local = load_m_with(&local, &opts).unwrap();
        assert_eq!(rows_by_value(&got), rows_by_value(&local), "{m}");
        let queries = log.lock().unwrap().queries.clone();
        assert!(queries.iter().all(|q| q.joins.is_empty()), "{m}: {queries:?}");
    }
}

#[test]
fn joins_that_do_not_fold_run_locally() {
    // another connection; null right keys kept; a nested join never expanded
    let other = "\"host2\", \"/sql/1.0/warehouses/abc\", [Catalog = null, Implementation = \"2.0\"]";
    let cases = [
        joined(other, "Joined", false),
        joined(SAME, "Joined", false).replace("each [cid] <> null", "each true"),
        joined(SAME, "#table({\"n\"}, {{Table.RowCount(Nested)}})", false),
    ];
    let (opts, _) = fake(None);
    let expected = [
        load_m_with(&joined(other, "Joined", true), &opts).unwrap(),
        load_m_with(
            &joined(SAME, "Joined", true).replace("each [cid] <> null", "each true"),
            &opts,
        )
        .unwrap(),
    ];
    for (i, m) in cases.iter().enumerate() {
        let (opts, log) = fake(None);
        let got = load_m_with(m, &opts).unwrap();
        let queries = log.lock().unwrap().queries.clone();
        assert!(queries.iter().all(|q| q.joins.is_empty()), "{m}: {queries:?}");
        if let Some(e) = expected.get(i) {
            assert_eq!(rows_by_value(&got), rows_by_value(e), "{m}");
        } else {
            assert_eq!(rows_by_value(&got), vec![vec!["3".to_string()]], "{m}");
        }
    }
}

/// Orders combined from two tables of the connection (`orders` up to id 2 and its view
/// `v_orders` from id 2, so order 2 twice), the second of a connector call with `args`; `after`
/// over `Combined`; with `buffer`, every table read here first.
fn combined(args: &str, parts: [&str; 2], after: &str, buffer: bool) -> String {
    let wrap = |t: String| if buffer { format!("Table.Buffer({t})") } else { t };
    let first = wrap(parts[0].replace("{t}", "TableSource"));
    let second = wrap(parts[1].replace("{t}", "V"));
    template(
        "orders",
        &format!(
            "Source2 = Fake.Catalogs({args}),\n    \
             V = Table.SelectRows(Source2{{[Name = Cat, Kind = \"Database\"]}}[Data]{{[Name = Sch, Kind = \"Schema\"]}}[Data], each [Name] = \"v_orders\"){{0}}[Data],\n    \
             Combined = Table.Combine({{{first}, {second}}}),\n    \
             Result = {after}"
        ),
    )
}

const PARTS: [&str; 2] = [
    "Table.SelectRows({t}, each [id] <= 2)",
    "Table.SelectRows({t}, each [id] >= 2)",
];

#[test]
fn combined_tables_of_one_connection_fold_into_a_union_all() {
    for after in [
        "Combined",
        "Table.SelectColumns(Combined, {\"id\", \"amount\"})",
        "Table.Group(Table.SelectRows(Combined, each [id] <> 3), {\"status\"}, {{\"n\", each Table.RowCount(_)}, {\"s\", each List.Sum([amount])}})",
    ] {
        let (opts, log) = fake(None);
        let folded = load_m_with(&combined(SAME, PARTS, after, false), &opts).unwrap();
        let queries = log.lock().unwrap().queries.clone();
        let local = load_m_with(&combined(SAME, PARTS, after, true), &opts).unwrap();
        assert_eq!(rows_by_value(&folded), rows_by_value(&local), "{after}");
        // the order present in both tables is counted twice, as Table.Combine does
        assert!(local.row_count() >= 2, "{after}");
        assert_eq!(queries.len(), 1, "{after}: {queries:?}");
        let u = &queries[0].union;
        assert_eq!(u.len(), 2, "{after}");
        assert_eq!(u[1].table.last().map(String::as_str), Some("v_orders"));
        // each branch keeps its own filter; a later one goes into both, the selection too
        assert!(u.iter().all(|b| !b.filter.is_empty()), "{after}");
        if after.contains("<> 3") {
            assert!(u.iter().all(|b| b.filter.len() == 2), "{u:?}");
            assert!(queries[0].filter.is_empty());
        }
        if after.starts_with("Table.SelectColumns") {
            assert!(u.iter().all(|b| b.columns == ["id", "amount"]), "{u:?}");
        }
    }
}

/// A union sorted by a column a later step takes away: the branches still give it to the sort.
#[test]
fn a_union_sorted_by_a_column_removed_after_keeps_it_for_the_sort() {
    for after in [
        "Table.SelectColumns(Table.Sort(Combined, {{\"amount\", Order.Descending}, {\"id\", Order.Ascending}}), {\"id\", \"status\"})",
        "Table.SelectColumns(Table.RemoveColumns(Table.Sort(Combined, {{\"day\", Order.Descending}, {\"id\", Order.Descending}}), {\"day\"}), {\"id\"})",
    ] {
        let (opts, log) = fake(None);
        let folded = load_m_with(&combined(SAME, PARTS, after, false), &opts).unwrap();
        let queries = log.lock().unwrap().queries.clone();
        let local = load_m_with(&combined(SAME, PARTS, after, true), &opts).unwrap();
        assert_eq!(folded, local, "{after}");
        assert_eq!(queries.len(), 1, "{after}: {queries:?}");
        let q = &queries[0];
        assert_eq!(q.sort.len(), 2, "{after}: {q:?}");
        let sorted = |b: &crate::connect::Branch| q.sort.iter().all(|k| b.columns.contains(&k.column));
        assert!(q.union.iter().all(sorted), "{after}: {q:?}");
    }
}

#[test]
fn combines_that_do_not_fold_run_locally() {
    let other = "\"host2\", \"/sql/1.0/warehouses/abc\", [Catalog = null, Implementation = \"2.0\"]";
    // another connection; columns in another order; a table limited first
    let cases = [
        (other, PARTS),
        (
            SAME,
            [
                "Table.SelectColumns({t}, {\"id\", \"amount\"})",
                "Table.SelectColumns({t}, {\"amount\", \"id\"})",
            ],
        ),
        (SAME, ["Table.FirstN({t}, 1)", "{t}"]),
    ];
    for (args, parts) in cases {
        let (opts, log) = fake(None);
        let got = load_m_with(&combined(args, parts, "Combined", false), &opts).unwrap();
        let queries = log.lock().unwrap().queries.clone();
        assert!(
            queries.iter().all(|q| q.union.is_empty()),
            "{parts:?}: {queries:?}"
        );
        let (opts, _) = fake(None);
        let local = load_m_with(&combined(args, parts, "Combined", true), &opts).unwrap();
        assert_eq!(rows_by_value(&got), rows_by_value(&local), "{parts:?}");
    }
}

/// The first rows of a sort after steps that add columns (the Power Query editor's preview of
/// a sorted query, G140): the sort and the row limit go to the source together, below the added
/// column, which is computed for those rows only; the rows are those of the local evaluation.
#[test]
fn the_first_rows_of_a_sort_after_an_added_column_fold_with_their_limit() {
    let steps = |t: &str| {
        format!(
            "Filtered = Table.SelectRows({t}, each [id] >= 1),
                 Added = Table.AddColumn(Filtered, \"twice\", each [id] * 2, type number),
                 Sorted = Table.Sort(Added, {{{{\"amount\", Order.Descending}}}}),
                 Result = Table.FirstN(Sorted, 2)"
        )
    };
    let (opts, log) = fake(None);
    let folded = load_m_with(&template("orders", &steps("TableSource")), &opts).unwrap();
    let queries = log.lock().unwrap().queries.clone();
    let local = load_m_with(&template("orders", &steps("Table.Buffer(TableSource)")), &opts).unwrap();
    assert_eq!(folded, local);
    assert_eq!(folded.row_count(), 2);
    assert_eq!(queries.len(), 1, "{queries:?}");
    assert!(!queries[0].filter.is_empty(), "{queries:?}");
    assert_eq!(
        queries[0].sort,
        vec![crate::connect::SortKey {
            column: "amount".into(),
            descending: true
        }]
    );
    assert_eq!(queries[0].limit, Some(2));

    // the first rows of an added column alone: the limit folds
    let (opts, log) = fake(None);
    let first = template(
        "orders",
        "Added = Table.AddColumn(TableSource, \"twice\", each [id] * 2),
    Result = Table.FirstN(Added, 1)",
    );
    assert_eq!(load_m_with(&first, &opts).unwrap().row_count(), 1);
    assert_eq!(log.lock().unwrap().queries[0].limit, Some(1));

    // a sort on the added column, or on a column the source does not sort: the rows are read
    // and sorted here, with the same first rows as the local evaluation
    for (sort, by) in [
        ("{{\"twice\", Order.Descending}}", "the added column"),
        (
            "{{\"status\", Order.Ascending}, {\"id\", Order.Descending}}",
            "text",
        ),
    ] {
        let q = |t: &str| steps(t).replace("{{\"amount\", Order.Descending}}", sort);
        let (opts, log) = fake(None);
        let got = load_m_with(&template("orders", &q("TableSource")), &opts).unwrap();
        let local = load_m_with(&template("orders", &q("Table.Buffer(TableSource)")), &opts).unwrap();
        assert_eq!(got, local, "{by}");
        let queries = log.lock().unwrap().queries.clone();
        assert!(
            queries.iter().all(|q| q.sort.is_empty() && q.limit.is_none()),
            "{by}: {queries:?}"
        );
    }
}
/// Decimals the evaluator cannot read: column `a` in the third row, `b` in the first.
fn bad() -> FakeTable {
    use RemoteValue as R;
    FakeTable {
        name: "bad",
        kind: "Table",
        columns: vec![col("a", RemoteType::Decimal), col("b", RemoteType::Decimal)],
        rows: vec![
            vec![R::Decimal("1".into()), R::Decimal("x".into())],
            vec![R::Decimal("2".into()), R::Decimal("3".into())],
            vec![R::Decimal("y".into()), R::Decimal("4".into())],
        ],
    }
}

/// The table `t` as a list of (name, type, date kind, values).
fn shape(t: &TableData) -> Vec<(String, DataType, Option<crate::DateKind>, Vec<CellValue>)> {
    t.columns()
        .iter()
        .enumerate()
        .map(|(i, c)| (c.name.clone(), c.data_type, t.date_kind(i), c.values.clone()))
        .collect()
}

/// G139: a folded query's rows go to the load chunk by chunk as the source sends them (no M row
/// built, the answer never held whole), with the names, types, values and errors of the table
/// evaluated whole.
#[test]
fn a_folded_query_streams_into_the_load_chunk_by_chunk() {
    let (opts, _) = fake(None);
    for steps in [
        "Result = TableSource",
        "Result = Table.SelectColumns(TableSource, {\"amount\", \"at\", \"id\"})",
        "Result = Table.SelectRows(TableSource, each [id] > 5)",
    ] {
        let e = template("orders", steps);
        let whole = evaluate_with(&e, &opts, false).unwrap();
        let mut chunks: Vec<TableData> = Vec::new();
        let mut sink = |t: TableData| -> Result<(), Error> {
            chunks.push(t);
            Ok(())
        };
        let (columns, rows) = match load_m_chunked(&e, &opts, &mut sink).unwrap() {
            Chunked::Streamed { columns, rows } => (columns, rows),
            Chunked::Whole(_) => panic!("{steps}: not streamed"),
        };
        assert_eq!(rows, whole.row_count(), "{steps}");
        assert_eq!(chunks.len(), rows.div_ceil(2), "{steps}");
        let mut got = shape(&columns);
        for c in &chunks {
            for (g, (_, ty, kind, values)) in got.iter_mut().zip(shape(c)) {
                assert_eq!((g.1, g.2), (ty, kind), "{steps}");
                g.3.extend(values);
            }
        }
        assert_eq!(got, shape(&whole), "{steps}");
        // without a sink: the same table
        assert_eq!(shape(&load_m_with(&e, &opts).unwrap()), shape(&whole), "{steps}");
        // the sink takes the chunks on a thread of its own: its error is still the load's and
        // stops the read
        if rows > 0 {
            let mut taken = 0usize;
            let mut full = |_: TableData| -> Result<(), Error> {
                taken += 1;
                Err(Error::LimitExceeded("the sink is full".into()))
            };
            let got = load_m_chunked(&e, &opts, &mut full).map(|_| ()).unwrap_err();
            assert_eq!(
                got.to_string(),
                Error::LimitExceeded("the sink is full".into()).to_string(),
                "{steps}"
            );
            assert_eq!(taken, 1, "{steps}");
        }
    }
    // error values: blanks, or (strict) the error the evaluator reports: the leftmost column's
    // first one, though another column's comes in an earlier chunk
    let mut opts = opts;
    opts.connectors = fake_with(bad());
    let e = template("bad", "Result = TableSource");
    let whole = evaluate_with(&e, &opts, false).unwrap();
    assert_eq!(shape(&load_m_with(&e, &opts).unwrap()), shape(&whole));
    assert_eq!(whole.columns()[0].values, vec![Real(1.0), Real(2.0), Null]);
    opts.strict_errors = true;
    let whole = evaluate_with(&e, &opts, false).unwrap_err();
    assert!(
        matches!(&whole, Error::Value { row: 3, column, .. } if column == "a"),
        "{whole:?}"
    );
    assert_eq!(load_m_with(&e, &opts).unwrap_err().to_string(), whole.to_string());
}

/// G140: the full profile of a connector's folded query reads it in chunks
/// (`Source::fetch_chunked`, as the refresh does) and counts what the whole evaluation counts.
#[test]
fn a_connectors_full_profile_streams_in_chunks() {
    let (opts, log) = fake(None);
    let q = template("orders", "Result = TableSource");
    let (whole, whole_errors) = load_m_counting_errors(&q, &opts).unwrap();
    let before = {
        let log = log.lock().unwrap();
        log.chunks
    };
    let mut chunks = 0usize;
    let mut rows = 0usize;
    let mut errors: Vec<usize> = Vec::new();
    let mut sink = |t: TableData, e: &[usize], restart: bool| -> Result<(), Error> {
        if restart || errors.len() != t.columns().len() {
            chunks = 0;
            rows = 0;
            errors = vec![0; t.columns().len()];
        }
        chunks += 1;
        rows += t.row_count();
        for (a, b) in errors.iter_mut().zip(e) {
            *a += b;
        }
        Ok(())
    };
    let (columns, r) = load_m_streamed_counting(&q, &opts, &mut sink).unwrap();
    assert_eq!(r, whole.row_count());
    assert_eq!(rows, whole.row_count());
    assert_eq!(columns, super::without_rows(&whole).unwrap());
    assert_eq!(errors, whole_errors);
    // the fake sends two rows a chunk: the profile counted them as they came, one chunk at a
    // time, instead of holding the whole answer
    assert_eq!(chunks, 2);
    assert_eq!(
        {
            let log = log.lock().unwrap();
            log.chunks - before
        },
        2
    );
}

/// The fake connector over `table` alone.
fn fake_with(table: FakeTable) -> Connectors {
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(Fake {
        tables: vec![table],
        log: Arc::new(Mutex::new(Log::default())),
        fail_with: None,
        by_column: false,
    }));
    connectors
}

/// [`fake_with`] whose source writes its values into columns (`Source::fetch_columns`).
fn fake_by_column(table: FakeTable) -> Connectors {
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(Fake {
        tables: vec![table],
        log: Arc::new(Mutex::new(Log::default())),
        fail_with: None,
        by_column: true,
    }));
    connectors
}

/// A table of random columns: each a type, its values mostly of that type, some blank, some of
/// another kind or out of range (a small deterministic generator, so a failure repeats).
fn random_table(seed: u64, typed_only: bool) -> FakeTable {
    use RemoteValue as R;
    let mut x = seed;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let types = [
        RemoteType::Text,
        RemoteType::Logical,
        RemoteType::Int32,
        RemoteType::Int64,
        RemoteType::Double,
        RemoteType::Decimal,
        RemoteType::Date,
        RemoteType::DateTime,
        RemoteType::Time,
        RemoteType::Any,
        RemoteType::Binary,
    ];
    let width = 1 + (next() % 6) as usize;
    let rows = (next() % 12) as usize;
    let mut columns = Vec::new();
    for i in 0..width {
        let mut ty = types[(next() % types.len() as u64) as usize];
        if typed_only && ty == RemoteType::Any {
            ty = RemoteType::Int64;
        }
        columns.push(col(&format!("c{i}"), ty));
    }
    // the last one is longer than the cap the test sets (the query's own texts are shorter)
    let texts = [
        "",
        "a",
        "abc",
        "é",
        "abcdefghij",
        "a",
        "abcdefghijklmnopqrstuvwxyz0123",
    ];
    let decimals = [
        "1",
        "-2.5",
        "0.0001",
        "12.34567",
        "x",
        "NaN",
        "123456789012.3456",
        "1e3",
        "-0",
    ];
    let mut table = Vec::new();
    for _ in 0..rows {
        let mut row = Vec::new();
        for c in &columns {
            let odd = next() % 10;
            let v = if odd == 0 {
                R::Null
            } else if odd == 1 {
                // another kind than the column's
                match next() % 5 {
                    0 => R::Text("7".into()),
                    1 => R::Int(next() as i64 >> (next() % 64)),
                    2 => R::Double(f64::from_bits(next())),
                    3 => R::Decimal(decimals[(next() % decimals.len() as u64) as usize].into()),
                    _ => R::Logical(true),
                }
            } else {
                let day = 1 + (next() % 31) as u8;
                let month = (next() % 14) as u8;
                match c.ty {
                    RemoteType::Text | RemoteType::Any => {
                        R::Text(texts[(next() % texts.len() as u64) as usize].into())
                    }
                    RemoteType::Logical => R::Logical(next() % 2 == 0),
                    RemoteType::Int32 => R::Int(i64::from(next() as i32)),
                    RemoteType::Int64 => R::Int(match next() % 4 {
                        0 => i64::MAX,
                        1 => -999_999_999_999_999,
                        _ => (next() as i64) >> (next() % 64),
                    }),
                    RemoteType::Double => R::Double(match next() % 4 {
                        0 => f64::NAN,
                        1 => -0.0,
                        _ => (next() % 1000) as f64 / 8.0,
                    }),
                    RemoteType::Decimal => {
                        R::Decimal(decimals[(next() % decimals.len() as u64) as usize].into())
                    }
                    RemoteType::Date => R::Date {
                        year: [1899, 2024, 9999, 10_000][(next() % 4) as usize],
                        month,
                        day,
                    },
                    RemoteType::DateTime => R::DateTime {
                        year: [1899, 2024, 9999][(next() % 3) as usize],
                        month,
                        day,
                        millis: [0, 1, 86_399_999, 86_400_000][(next() % 4) as usize],
                    },
                    RemoteType::Binary => R::Binary(vec![next() as u8; 3]),
                    _ => R::Time {
                        millis: (next() % 90_000_000) as u32,
                    },
                }
            };
            row.push(v);
        }
        table.push(row);
    }
    FakeTable {
        name: "random",
        kind: "Table",
        columns,
        rows: table,
    }
}

/// G139: values a connector writes into columns (packed where every value loads straight, the
/// general path for the rest) load the same table as the rows the connector hands over and as
/// the evaluator's table: names, types, values, blanks, error values, the first error (strict),
/// row order; chunk by chunk with a sink, and the packed columns go to the sink packed.
#[test]
fn values_written_by_column_load_as_rows_do() {
    let mut packed_chunks = 0;
    let mut capped = 0;
    for seed in 1..400u64 {
        let t = random_table(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15), seed % 3 != 0);
        let e = template("random", "Result = TableSource");
        for (strict, max_cell) in [(false, 24), (true, 24), (false, 1 << 20)] {
            let mut by_rows = SourceOptions {
                connectors: fake_with(t.clone()),
                strict_errors: strict,
                ..fake(None).0
            };
            by_rows.limits.max_cell_bytes = max_cell;
            let by_column = SourceOptions {
                connectors: fake_by_column(t.clone()),
                ..by_rows.clone()
            };
            let show = |r: Result<TableData, Error>| match r {
                Ok(t) => format!("{:?}", shape(&t)),
                Err(e) => format!("error {e}"),
            };
            let rows = show(load_m_with(&e, &by_rows));
            let columns = show(load_m_with(&e, &by_column));
            capped += usize::from(columns.contains("longer than 24 bytes"));
            assert_eq!(
                columns, rows,
                "seed {seed} strict {strict} max {max_cell}: {:?}",
                t.rows
            );
            let whole = show(evaluate_with(&e, &by_rows, false));
            assert_eq!(
                columns, whole,
                "seed {seed} strict {strict} max {max_cell}: {:?}",
                t.rows
            );
            // with a sink: the same rows chunk by chunk
            let mut got: Vec<crate::Chunk> = Vec::new();
            let mut sink = |c: crate::Chunk| -> Result<(), Error> {
                got.push(c);
                Ok(())
            };
            let streamed = load_m_chunks(&e, &by_column, &mut sink);
            let streamed = match streamed {
                Ok(Chunked::Streamed { columns, .. }) => {
                    packed_chunks += got
                        .iter()
                        .filter(|c| {
                            c.columns()
                                .iter()
                                .any(|c| !matches!(c.values, crate::Values::Cells(_)))
                        })
                        .count();
                    let mut all = shape(&columns);
                    for c in got {
                        for (a, c) in all.iter_mut().zip(shape(&c.into_table().unwrap())) {
                            assert_eq!((a.1, a.2), (c.1, c.2), "seed {seed}");
                            a.3.extend(c.3);
                        }
                    }
                    format!("{all:?}")
                }
                Ok(Chunked::Whole(t)) => format!("{:?}", shape(&t.into_table().unwrap())),
                Err(e) => format!("error {e}"),
            };
            assert_eq!(
                streamed, whole,
                "seed {seed} strict {strict} max {max_cell}: {:?}",
                t.rows
            );
        }
    }
    assert!(packed_chunks > 100, "{packed_chunks} chunks held a packed column");
    assert!(capped > 10, "{capped} loads met a text over the cap");
}

/// `Value.NativeQuery` over a database's node, in `steps` naming it `Db`.
fn native(steps: &str) -> String {
    format!(
        "let\n    Source = Fake.Catalogs(\"host\", \"/p\"),\n    \
         Db = Source{{[Name = \"main\", Kind = \"Database\"]}}[Data],\n    \
         {steps}\nin\n    Result"
    )
}

#[test]
fn relationships_of_a_connectors_tables_are_refused() {
    let (opts, _) = fake(None);
    let r = load_m_with(
        &native("Result = Tables.GetRelationships(Db{[Name = \"sales\", Kind = \"Schema\"]}[Data])"),
        &opts,
    );
    assert!(
        matches!(&r, Err(Error::UnsupportedSource(m)) if m.contains("foreign keys")),
        "{r:?}"
    );
}

#[test]
fn native_queries_run_on_a_database_with_their_parameters() {
    let (opts, log) = fake(None);
    let t = load_m_with(
        &native(
            "Q = Value.NativeQuery(Db, \"orders\", [id = 2, who = \"x\"]),\n    \
             Result = Table.SelectRows(Q, each [id] >= 2)",
        ),
        &opts,
    )
    .unwrap();
    assert_eq!(t.row_count(), 2);
    let log = log.lock().unwrap();
    let (path, q) = &log.natives[0];
    assert_eq!(path, &["main".to_string()]);
    assert_eq!(q.query, "orders");
    assert_eq!(
        q.parameters,
        Arg::Record(vec![
            ("id".into(), Arg::Number(2.0)),
            ("who".into(), Arg::Text("x".into()))
        ])
    );
    assert!(!q.fold);
    // without EnableFolding the filter runs here, over the query's rows
    assert_eq!(log.queries.len(), 1);
    assert!(log.queries[0].filter.is_empty());
}

#[test]
fn native_queries_fold_later_steps_only_with_enable_folding() {
    let (opts, log) = fake(None);
    let steps = |options: &str, after: &str| {
        native(&format!(
            "Q = Value.NativeQuery(Db, \"orders\", null, {options}),\n    Result = {after}"
        ))
    };
    let filter = "Table.SelectRows(Q, each [status] = \"open\")";
    let folded = load_m_with(&steps("[EnableFolding = true]", filter), &opts).unwrap();
    let local = load_m_with(&steps("[EnableFolding = false]", filter), &opts).unwrap();
    assert_eq!(folded, local);
    assert_eq!(folded.row_count(), 1);
    let queries = log.lock().unwrap().queries.clone();
    assert!(!queries[0].filter.is_empty(), "EnableFolding: the filter folds");
    assert!(queries[1].filter.is_empty());
    // the folding indicator shows the query over the native one
    let probe = folding::probe(&steps("[EnableFolding = true]", filter), &opts).unwrap();
    assert_eq!(probe.folding, folding::Folding::Folded, "{probe:?}");
}

#[test]
fn native_queries_need_a_database_of_a_connector() {
    let (opts, _) = fake(None);
    let caught = |e: &str| {
        let t = load_m_with(
            &format!("#table({{\"r\"}}, {{{{try {e} otherwise \"caught\"}}}})"),
            &opts,
        )
        .unwrap();
        t.columns()[0].values[0].clone()
    };
    // a local table, and a connector's table, are not databases: catchable errors
    assert_eq!(
        caught("Value.NativeQuery(#table({\"a\"}, {}), \"select 1\")"),
        Text("caught".into())
    );
    let table = native(
        "T = Db{[Name = \"sales\", Kind = \"Schema\"]}[Data]{[Name = \"orders\"]}[Data],\n    \
         Result = #table({\"r\"}, {{try Value.NativeQuery(T, \"x\") otherwise \"caught\"}})",
    );
    let r = load_m_with(&table, &opts).unwrap();
    assert_eq!(r.columns()[0].values[0], Text("caught".into()));
    // the connector refuses another node, an option bicraft does not know is refused
    let r = load_m_with(&native("Result = Value.NativeQuery(Source, \"orders\")"), &opts);
    assert!(
        matches!(&r, Err(Error::UnsupportedSource(m)) if m == "not a database"),
        "{r:?}"
    );
    let r = load_m_with(
        &native("Result = Value.NativeQuery(Db, \"orders\", null, [Timeout = 1])"),
        &opts,
    );
    assert!(
        matches!(&r, Err(Error::UnsupportedSource(m)) if m.contains("Timeout")),
        "{r:?}"
    );
    // the query is text
    let r = load_m_with(&native("Result = Value.NativeQuery(Db, 1)"), &opts);
    assert!(matches!(&r, Err(Error::Evaluation { .. })), "{r:?}");
}

/// A source of one table, files with their bytes; `by_column`: it writes its values into columns.
fn fake_files(by_column: bool) -> (SourceOptions, Arc<Mutex<Log>>) {
    let log = Arc::new(Mutex::new(Log::default()));
    let files = FakeTable {
        name: "files",
        columns: vec![col("id", RemoteType::Int64), col("raw", RemoteType::Binary)],
        rows: (1..=3)
            .map(|i| vec![RemoteValue::Int(i), RemoteValue::Binary(vec![0; 4])])
            .collect(),
        ..codes()
    };
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(Fake {
        tables: vec![files],
        log: Arc::clone(&log),
        fail_with: None,
        by_column,
    }));
    let opts = SourceOptions {
        connectors,
        shared: fake(None).0.shared,
        ..SourceOptions::default()
    };
    (opts, log)
}

/// A model holds no binary column: a load does not ask the source for one and names it, whether
/// the source writes rows or columns; one it is sent all the same (a query that folds nothing) is
/// dropped once read; a query that converts it loads it.
#[test]
fn a_binary_column_is_left_out_of_a_load() {
    for by_column in [false, true] {
        let (opts, log) = fake_files(by_column);
        let t = load_m_with(&template("files", "Result = TableSource"), &opts).unwrap();
        assert_eq!(t.left_out(), ["raw"]);
        assert!(t.column("raw").is_none());
        assert_eq!(t.row_count(), 3);
        let asked = log.lock().unwrap().queries.last().unwrap().columns.clone();
        assert_eq!(asked, Some(vec!["id".to_string()]));

        let native = "let S = Fake.Catalogs(\"h\", \"p\"), C = S{[Name = \"main\"]}[Data] in \
                      Value.NativeQuery(C, \"files\")";
        let t = load_m_with(native, &opts).unwrap();
        assert_eq!((t.left_out(), t.row_count()), (&["raw".to_string()][..], 3));

        let steps = "Result = Table.TransformColumns(TableSource, {{\"raw\", Binary.Length}})";
        let t = load_m_with(&template("files", steps), &opts).unwrap();
        assert!(t.left_out().is_empty());
        assert_eq!(t.column("raw").unwrap().values, vec![CellValue::Int(4); 3]);

        let e = load_m_with(
            &template("files", "Result = Table.SelectColumns(TableSource, {\"raw\"})"),
            &opts,
        )
        .unwrap_err();
        assert!(e.to_string().contains("raw"), "{e}");
        // a column the table lost is missed beside a binary one as without it
        for columns in ["{\"id\", \"gone\"}", "{\"id\", \"raw\", \"gone\"}"] {
            let steps = format!("Result = Table.SelectColumns(TableSource, {columns})");
            let r = load_m_with(&template("files", &steps), &opts);
            // (the source's words, in the fake)
            assert!(
                r.is_err_and(|e| e.to_string().contains("unresolved column")),
                "{columns}"
            );
        }
    }
}

/// A column of no type keeps its chunks until its last value has given it one, and a binary column
/// beside it is dropped from each of them: whatever the kinds of its values and wherever they come,
/// with blanks and error values, the chunks are the evaluator's table, its error counts and the name
/// left out, and a model that declares the binary column gets blanks of the same length.
#[test]
fn a_column_of_no_type_beside_a_binary_one_is_the_evaluators() {
    use RemoteValue as R;
    let at = |millis| R::DateTime {
        year: 2024,
        month: 2,
        day: 29,
        millis,
    };
    let notes: [(Vec<RemoteValue>, DataType); 6] = [
        (
            vec![R::Null, R::Null, R::Null, R::Int(7), R::Double(2.5)],
            DataType::Double,
        ),
        (vec![R::Null; 5], DataType::String),
        (
            vec![at(1), R::Null, date(2024, 1, 31), R::Null, at(86_399_999)],
            DataType::DateTime,
        ),
        (
            vec![R::Int(1), R::Int(2), R::Null, R::Text("a".into()), R::Int(3)],
            DataType::String,
        ),
        // no number: an error value, a blank of the load
        (
            vec![
                R::Int(1),
                R::Decimal("x".into()),
                R::Null,
                R::Decimal("y".into()),
                R::Int(3),
            ],
            DataType::Int64,
        ),
        (
            vec![R::Logical(true), R::Null, R::Null, R::Null, R::Logical(false)],
            DataType::Boolean,
        ),
    ];
    let columns = ["id", "raw", "note"].map(|n| bicraft_model::Column {
        name: n.into(),
        data_type: match n {
            "id" => DataType::Int64,
            "raw" => DataType::Binary,
            _ => DataType::String,
        },
        ..Default::default()
    });
    // the source is not asked for the column, or sends it all the same
    let plain = template("files", "Result = TableSource");
    let sent = native("Result = Value.NativeQuery(Db, \"files\")");
    for (note, ty) in notes {
        let table = FakeTable {
            name: "files",
            columns: vec![
                col("raw", RemoteType::Binary),
                col("note", RemoteType::Any),
                col("id", RemoteType::Int64),
            ],
            rows: (1i64..)
                .zip(note)
                .map(|(i, v)| vec![R::Binary(vec![0; 4]), v, R::Int(i)])
                .collect(),
            ..codes()
        };
        for (connectors, m) in [
            (fake_with(table.clone()), &plain),
            (fake_by_column(table.clone()), &plain),
            (fake_with(table.clone()), &sent),
            (fake_by_column(table.clone()), &sent),
        ] {
            let opts = SourceOptions {
                connectors,
                ..fake(None).0
            };
            let whole = evaluate_with(m, &opts, false).unwrap();
            assert_eq!(whole.columns()[0].data_type, ty, "{m}");
            let (_, errors) = load_m_counting_errors(m, &opts).unwrap();
            let mut chunks = 0;
            let mut got: Vec<Vec<CellValue>> = vec![Vec::new(); 2];
            let mut blanks = 0;
            let mut sink = |c: crate::Chunk| -> Result<(), Error> {
                chunks += 1;
                let held = crate::conform_chunk(c.clone(), &columns).unwrap().into_table()?;
                blanks += held
                    .column("raw")
                    .unwrap()
                    .values
                    .iter()
                    .filter(|v| **v == Null)
                    .count();
                let t = c.into_table()?;
                assert_eq!(t.left_out(), ["raw"], "{m}");
                for (all, c) in got.iter_mut().zip(t.columns()) {
                    all.extend(c.values.iter().cloned());
                }
                Ok(())
            };
            match load_m_chunks(m, &opts, &mut sink).unwrap() {
                Chunked::Streamed { columns, rows } => {
                    assert_eq!((columns.left_out(), rows), (&["raw".to_string()][..], 5), "{m}");
                    assert_eq!(columns, super::without_rows(&whole).unwrap(), "{m}");
                }
                Chunked::Whole(_) => panic!("not streamed: {m}"),
            }
            assert_eq!((chunks, blanks), (3, 5), "{m}");
            let want: Vec<Vec<CellValue>> = whole.columns().iter().map(|c| c.values.clone()).collect();
            assert_eq!(got, want, "{m}");
            let t = load_m_with(m, &opts).unwrap();
            assert_eq!(
                (shape(&t), t.left_out()),
                (shape(&whole), whole.left_out()),
                "{m}"
            );
            let mut counted = vec![0; 2];
            let mut sink = |_: TableData, e: &[usize], _: bool| -> Result<(), Error> {
                counted.iter_mut().zip(e).for_each(|(a, b)| *a += b);
                Ok(())
            };
            load_m_streamed_counting(m, &opts, &mut sink).unwrap();
            assert_eq!(counted, errors, "{m}");
        }
    }
}

/// Steps a source does not take, over its table: its rows go through them as they come, a few at a time, and the load
/// is that of the evaluator, which holds the table. The source is asked the same.
#[test]
fn steps_the_source_does_not_take_are_streamed() {
    use crate::m::{Chunked, load_m_chunks};
    use RemoteValue as R;
    let long = |t: FakeTable| {
        let rows = (0..400i64).map(|i| {
            let mut row = t.rows[i as usize % t.rows.len()].clone();
            if let R::Int(_) = row[0] {
                row[0] = R::Int(i * 7 % 300);
            }
            row
        });
        FakeTable {
            rows: rows.collect(),
            ..t.clone()
        }
    };
    let fake = || {
        let log = Arc::new(Mutex::new(Log::default()));
        let mut connectors = Connectors::new();
        connectors.push(Arc::new(Fake {
            tables: vec![long(orders()), long(customers())],
            log: Arc::clone(&log),
            fail_with: None,
            by_column: false,
        }));
        let (opts, _) = self::fake(None);
        (SourceOptions { connectors, ..opts }, log)
    };
    let types = "{{\"id\", type text}, {\"amount\", Currency.Type}, {\"day\", type datetime}}";
    for (steps, streamed) in [
        (format!("Typed = Table.TransformColumnTypes(TableSource, {types}), Result = Table.RemoveColumns(Typed, {{\"label\"}})"), true),
        (format!("Typed = Table.TransformColumnTypes(TableSource, {types}), Again = Table.TransformColumnTypes(Typed, {{{{\"id\", Int64.Type}}}}), \
                  Result = Table.RenameColumns(Again, {{{{\"id\", \"Key\"}}}})"), true),
        (format!("Typed = Table.TransformColumnTypes(TableSource, {types}), Result = Table.SelectRows(Typed, each Text.Length([id]) > 1)"), true),
        ("Few = Table.SelectRows(TableSource, each [id] > 20), Kept = Table.SelectColumns(Few, {\"id\", \"status\"}), \
          Result = Table.AddColumn(Kept, \"Long\", each Text.Proper([status]) & \"!\", type text)".to_string(), true),
        // a column of no type, whose type is told by all its rows
        ("Result = Table.AddColumn(TableSource, \"Some\", each if [id] = 299 then \"last\" else [id])".to_string(), true),
        ("Mixed = Table.AddColumn(TableSource, \"Name\", each Text.Proper([status])), \
          Result = Table.Group(Mixed, {\"Name\"}, {{\"Sum\", each List.Sum([amount]), type number}, {\"Middle\", each List.Median([ratio]), type number}})".to_string(), true),
        ("Mixed = Table.AddColumn(TableSource, \"Name\", each Text.Proper([status])), \
          Result = Table.Sort(Mixed, {{\"Name\", Order.Descending}, \"id\"})".to_string(), true),
        // a grouping and a merge that the source makes, then steps it does not take
        ("Sums = Table.Group(TableSource, {\"status\"}, {{\"Sum\", each List.Sum([amount]), type number}, {\"Rows\", each Table.RowCount(_), Int64.Type}}), \
          Result = Table.TransformColumnTypes(Sums, {{\"Sum\", Currency.Type}, {\"Rows\", type text}})".to_string(), true),
        ("Clients = Schema{[Name = \"customers\"]}[Data], \
          Merged = Table.NestedJoin(TableSource, {\"id\"}, Clients, {\"cid\"}, \"C\", JoinKind.LeftOuter), \
          Open = Table.ExpandTableColumn(Merged, \"C\", {\"cname\"}, {\"Client\"}), \
          Result = Table.AddColumn(Open, \"Short\", each Text.Start([Client], 1), type text)".to_string(), true),
        ("Clients = Table.SelectRows(Schema{[Name = \"customers\"]}[Data], each [cid] <> null), \
          Merged = Table.NestedJoin(TableSource, {\"id\"}, Clients, {\"cid\"}, \"C\", JoinKind.LeftOuter), \
          Open = Table.ExpandTableColumn(Merged, \"C\", {\"cname\"}, {\"Client\"}), \
          Result = Table.AddColumn(Open, \"Short\", each Text.Start([Client], 1), type text)".to_string(), true),
        ("Some = Table.SelectRows(TableSource, each [id] > 250), Others = Table.SelectRows(Schema{[Name = \"orders\"]}[Data], each [id] < 40), \
          Both = Table.Combine({Some, Others}), Result = Table.AddColumn(Both, \"Name\", each Text.Proper([status]), type text)".to_string(), true),
        // two tables put together that the source does not: one was changed here
        ("Some = Table.AddColumn(TableSource, \"Name\", each Text.Proper([status]), type text), Others = Schema{[Name = \"orders\"]}[Data], \
          Result = Table.Combine({Some, Others})".to_string(), false),
        // an error of a row stops nothing, one of a step does
        ("Result = Table.TransformColumnTypes(Table.TransformColumns(TableSource, {{\"status\", each Number.FromText(_)}}), {{\"id\", type text}})".to_string(), true),
        ("Result = Table.TransformColumns(Table.TransformColumnTypes(TableSource, {{\"id\", type text}}), {{\"nothing\", Text.Upper}})".to_string(), true),
        // every step is the source's
        ("Result = Table.SelectColumns(Table.SelectRows(TableSource, each [id] > 20), {\"id\", \"status\"})".to_string(), true),
        // a step that is not known here, and one that reads another table of the source for each row
        ("Added = Table.AddColumn(TableSource, \"n\", each Text.Proper([status])), Result = Table.AlternateRows(Added, 1, 1, 1)".to_string(), false),
        ("Other = Schema{[Name = \"customers\"]}[Data], \
          Result = Table.AddColumn(TableSource, \"n\", each Table.RowCount(Table.SelectRows(Other, (o) => o[cid] = [id])), Int64.Type)".to_string(), false),
    ] {
        let query = template("orders", &steps);
        let ((mut by_rows, asked_whole), (mut opts, asked)) = (fake(), fake());
        by_rows.by_rows = true;
        opts.culture = Some("en-US".into());
        by_rows.culture = Some("en-US".into());
        let wanted = load_m_with(&query, &by_rows);
        for held in [usize::MAX, 1] {
            opts.limits.held_bytes = held;
            *asked.lock().unwrap() = Log::default();
            let mut parts: Vec<TableData> = Vec::new();
            let got = load_m_chunks(&query, &opts, &mut |c| {
                parts.push(c.into_table()?);
                Ok(())
            });
            let shown = |t: &[TableData]| -> Vec<Vec<String>> { t.iter().flat_map(rows_in_order).collect() };
            match (got, &wanted) {
                (Ok(Chunked::Whole(c)), Ok(w)) => {
                    assert!(!streamed, "{steps}: evaluated whole");
                    assert_eq!(shown(&[c.into_table().unwrap()]), shown(std::slice::from_ref(w)), "{steps}");
                }
                (Ok(Chunked::Streamed { columns, rows }), Ok(w)) => {
                    assert!(streamed, "{steps}");
                    assert_eq!(rows, w.row_count(), "{steps}");
                    let types = |t: &TableData| -> Vec<_> {
                        t.columns().iter().map(|c| (c.name.clone(), c.data_type)).collect()
                    };
                    assert_eq!(types(&columns), types(w), "{steps}");
                    assert_eq!(shown(&parts), shown(std::slice::from_ref(w)), "{steps}");
                }
                (Err(e), Err(w)) => assert_eq!(e.to_string(), w.to_string(), "{steps}"),
                (got, _) => panic!("{steps}: {got:?} for {wanted:?}"),
            }
            let (a, b) = (asked.lock().unwrap(), asked_whole.lock().unwrap());
            // (a merge made here reads its right table first)
            let asked = |l: &Log| -> Vec<String> {
                let mut all: Vec<String> = l.queries.iter().map(|q| format!("{q:?}")).collect();
                all.sort();
                all
            };
            assert_eq!(asked(&a), asked(&b), "{steps}");
            assert_eq!(a.calls.len(), b.calls.len(), "{steps}: {:?} for {:?}", a.calls, b.calls);
        }
    }
}
