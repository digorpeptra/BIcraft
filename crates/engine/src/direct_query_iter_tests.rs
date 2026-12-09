//! G141: iterators over a product of a DirectQuery table's columns (`SUMX(Sales, Sales[QTY] *
//! Sales[PRICE])`, `AVERAGEX`, `MINX`, `MAXX`, `COUNTX`) are sent to the fake PostgreSQL and
//! MySQL servers as aggregates of the product in the `GROUP BY` query, and give the values of
//! the rows (blanks, negatives, fractions); an iterator whose expression SQL would not compute
//! as DAX does (a division) reads the rows.

use super::*;

/// ID, GRP, QTY (whole numbers), PRICE (a double) and AMOUNT (a decimal of 4 places, in
/// ten-thousandths): blank quantities, prices and amounts, negatives, fractions, a group (3)
/// whose products are all blank, a blank group.
type Row = (i64, Option<i64>, Option<i64>, Option<f64>, Option<i64>);
const T: &[Row] = &[
    (1, Some(1), Some(4), Some(2.5), Some(123_400)),
    (2, Some(1), None, Some(3.0), Some(10_000)),
    (3, Some(2), Some(7), Some(-1.25), Some(-55_001)),
    (4, None, Some(1), Some(0.1), Some(3)),
    (5, Some(2), Some(-2), Some(0.3), None),
    (6, Some(3), None, None, Some(7)),
    (7, Some(3), Some(5), None, None),
    (8, Some(1), Some(3), Some(0.7), Some(99_999)),
];
const COLS: [&str; 5] = ["ID", "GRP", "QTY", "PRICE", "AMOUNT"];

/// A cell's type: a whole number, a double, a decimal.
#[derive(Clone, Copy, PartialEq)]
enum Ty {
    I,
    F,
    D,
}

/// A cell: a whole number, a double, or a decimal in ten-thousandths.
#[derive(Clone, Copy, PartialEq)]
enum N {
    I(i64),
    F(f64),
    D(i64),
}

impl N {
    fn f(self) -> f64 {
        match self {
            N::I(i) => i as f64,
            N::D(d) => d as f64 / 10_000.0,
            N::F(x) => x,
        }
    }
    fn text(self) -> String {
        match self {
            N::I(i) => i.to_string(),
            N::F(x) => format!("{x}"),
            N::D(d) => format!(
                "{}{}.{:04}",
                if d < 0 { "-" } else { "" },
                d.abs() / 10_000,
                d.abs() % 10_000
            ),
        }
    }
    fn times(self, b: N) -> Option<N> {
        Some(match (self, b) {
            (N::I(a), N::I(b)) => N::I(a.checked_mul(b)?),
            (N::I(a), N::D(b)) | (N::D(b), N::I(a)) => N::D(a.checked_mul(b)?),
            (a, b) => N::F(a.f() * b.f()),
        })
    }
    fn plus(self, b: N) -> N {
        match (self, b) {
            (N::I(a), N::I(b)) => N::I(a + b),
            (N::D(a), N::D(b)) => N::D(a + b),
            (a, b) => N::F(a.f() + b.f()),
        }
    }
}

fn cell(r: &Row, c: &str) -> Option<N> {
    match c {
        "ID" => Some(N::I(r.0)),
        "GRP" => r.1.map(N::I),
        "QTY" => r.2.map(N::I),
        "PRICE" => r.3.map(N::F),
        "AMOUNT" => r.4.map(N::D),
        _ => None,
    }
}

fn ty_of(c: &str) -> Ty {
    match c {
        "PRICE" => Ty::F,
        "AMOUNT" => Ty::D,
        _ => Ty::I,
    }
}

/// A fake's answer: the columns and their types, the rows as text.
type Answer = (Vec<(String, Ty)>, Vec<Vec<Option<String>>>);

/// How the fake's SQL quotes names and writes the casts.
struct Dialect {
    quote: char,
    table: &'static str,
    /// The cast of a whole-number result (`CAST(… AS bigint)`).
    int_cast: &'static str,
}

const PG: Dialect = Dialect {
    quote: '"',
    table: " FROM \"public\".\"sales\"",
    int_cast: " AS bigint)",
};
const MY: Dialect = Dialect {
    quote: '`',
    table: " FROM `shop`.`sales`",
    int_cast: " AS SIGNED)",
};

impl Dialect {
    fn unquote(&self, s: &str) -> Option<String> {
        let q = self.quote;
        let inner = s.trim().strip_prefix(q)?.strip_suffix(q)?;
        Some(inner.replace(&format!("{q}{q}"), &q.to_string()))
    }

    /// One factor of a product: a column, a cast column or the double `1e0`, and its type.
    fn factor(&self, f: &str) -> Option<(Option<String>, Ty)> {
        if f == "1e0" {
            return Some((None, Ty::F));
        }
        if let Some(inner) = f.strip_prefix("CAST(") {
            let (col, ty) = inner.strip_suffix(')')?.split_once(" AS ")?;
            let c = self.unquote(col)?;
            let t = match ty {
                "double precision" => Ty::F,
                // only whole numbers are cast to integers
                "bigint" | "SIGNED" if ty_of(&c) == Ty::I => Ty::I,
                _ => return None,
            };
            return Some((Some(c), t));
        }
        let c = self.unquote(f)?;
        let t = ty_of(&c);
        Some((Some(c), t))
    }

    /// The value of a product for one row (the SQL rules: a double anywhere makes it a double,
    /// as MySQL computes `1e0 * …` and PostgreSQL casts every factor), and its type.
    fn product(&self, arg: &str, r: &Row) -> Option<(Option<N>, Ty)> {
        let mut t = Ty::I;
        let mut acc: Option<N> = Some(N::I(1));
        for f in arg.split(" * ") {
            let (c, ft) = self.factor(f)?;
            t = match (t, ft) {
                (Ty::F, _) | (_, Ty::F) => Ty::F,
                (Ty::D, _) | (_, Ty::D) => Ty::D,
                _ => Ty::I,
            };
            let v = match c {
                None => Some(N::F(1.0)),
                Some(c) => cell(r, &c).map(|n| if ft == Ty::F { N::F(n.f()) } else { n }),
            };
            acc = match (acc, v) {
                (Some(a), Some(b)) => Some(a.times(b)?),
                _ => None,
            };
        }
        Some((acc, t))
    }

    fn answer(&self, q: &str) -> Option<Answer> {
        let (items, tail) = q.strip_prefix("SELECT ")?.split_once(self.table)?;
        if items == "*" && tail == " LIMIT 0" {
            return Some((
                COLS.iter().map(|c| (c.to_string(), ty_of(c))).collect(),
                Vec::new(),
            ));
        }
        let keys: Vec<String> = match tail.split_once(" GROUP BY ") {
            Some(("", k)) => k.split(", ").map(|k| self.unquote(k)).collect::<Option<_>>()?,
            None if tail == " HAVING COUNT(*) > 0" => Vec::new(),
            None if tail.is_empty() => {
                let names: Vec<String> = items
                    .split(", ")
                    .map(|n| self.unquote(n))
                    .collect::<Option<_>>()?;
                let out = T
                    .iter()
                    .map(|r| names.iter().map(|n| cell(r, n).map(N::text)).collect())
                    .collect();
                return Some((names.iter().map(|n| (n.clone(), ty_of(n))).collect(), out));
            }
            _ => return None,
        };
        let mut groups: Vec<(Vec<Option<i64>>, Vec<&Row>)> = Vec::new();
        for r in T {
            let k: Vec<Option<i64>> = keys.iter().map(|c| cell(r, c).map(|n| n.f() as i64)).collect();
            match groups.iter_mut().find(|(g, _)| *g == k) {
                Some((_, m)) => m.push(r),
                None => groups.push((k, vec![r])),
            }
        }
        let mut cols: Vec<(String, Ty)> = Vec::new();
        let mut out: Vec<Vec<Option<String>>> = vec![Vec::new(); groups.len()];
        for item in items.split(", ") {
            let Some((call, alias)) = item.rsplit_once(" AS ") else {
                let c = self.unquote(item)?;
                for (row, (_, m)) in out.iter_mut().zip(&groups) {
                    row.push(cell(m[0], &c).map(N::text));
                }
                cols.push((c.clone(), ty_of(&c)));
                continue;
            };
            let call = match call
                .strip_prefix("CAST(")
                .and_then(|c| c.strip_suffix(self.int_cast))
            {
                Some(inner) => inner,
                None => call,
            };
            let (f, arg) = call.split_once('(')?;
            let arg = arg.strip_suffix(')')?;
            let mut t = Ty::I;
            for (row, (_, m)) in out.iter_mut().zip(&groups) {
                let mut vals: Vec<N> = Vec::new();
                for r in m {
                    if arg == "*" {
                        vals.push(N::I(1));
                        continue;
                    }
                    let (v, pt) = self.product(arg, r)?;
                    if f != "COUNT" {
                        t = pt;
                    }
                    vals.extend(v);
                }
                let v = match f {
                    "COUNT" => Some(N::I(vals.len() as i64)),
                    "SUM" => vals.iter().copied().reduce(N::plus),
                    "MIN" => vals
                        .iter()
                        .copied()
                        .reduce(|a, b| if b.f() < a.f() { b } else { a }),
                    "MAX" => vals
                        .iter()
                        .copied()
                        .reduce(|a, b| if b.f() > a.f() { b } else { a }),
                    _ => return None,
                };
                row.push(v.map(N::text));
            }
            cols.push((self.unquote(alias)?, t));
        }
        Some((cols, out))
    }
}

/// The measures: iterators of products (whole numbers, a whole number by a double, by a
/// Currency, unqualified columns), of one column, and two the source would not compute as DAX
/// does (a division; a Currency by a double, which DAX rounds to 4 decimals at each row).
const MEASURES: &[(&str, &str)] = &[
    ("Revenue", "SUMX(Sales, Sales[QTY] * Sales[PRICE])"),
    ("Weighted", "SUMX('Sales', Sales[QTY] * Sales[ID])"),
    ("Mean", "AVERAGEX(Sales, [QTY] * [PRICE])"),
    ("Lowest", "MINX(Sales, Sales[PRICE] * Sales[QTY])"),
    ("Highest", "MAXX(Sales, Sales[QTY] * Sales[ID] * Sales[QTY])"),
    ("Priced", "COUNTX(Sales, Sales[QTY] * Sales[PRICE])"),
    ("Prices", "SUMX(Sales, Sales[PRICE])"),
    ("Turnover", "SUMX(Sales, Sales[QTY] * Sales[AMOUNT])"),
    ("Mean amount", "AVERAGEX(Sales, Sales[AMOUNT] * Sales[QTY])"),
    ("Least amount", "MINX(Sales, Sales[AMOUNT] * Sales[QTY])"),
    ("Added", "SUMX(Sales, Sales[QTY] / 2)"),
    ("Mixed", "SUMX(Sales, Sales[AMOUNT] * Sales[PRICE])"),
];
const ON_ROWS: [&str; 2] = ["Added", "Mixed"];

/// A session over table Sales of the fake server at `query`, and its visuals: every folded
/// measure by group, the same as totals, then each measure that is not folded by group.
fn session(
    dir: &TempDir,
    connector: &str,
    query: &str,
    setup: impl FnOnce(&mut Session),
) -> (Session, Vec<String>) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Iter"}));
    setup(&mut s);
    run(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": query}}),
    );
    for c in COLS {
        let ty = match ty_of(c) {
            Ty::I => "int64",
            Ty::F => "double",
            Ty::D => "decimal",
        };
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": c, "data_type": ty, "source_column": c}),
        );
    }
    for (name, expr) in MEASURES {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": expr}),
        );
    }
    run(
        &mut s,
        "table.set_storage_mode",
        json!({"table": "Sales", "mode": "directQuery"}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let field = |n: &str| json!({"role": "Values", "field": format!("[{n}]")});
    let folded: Vec<Value> = MEASURES
        .iter()
        .filter(|(n, _)| !ON_ROWS.contains(n))
        .map(|(n, _)| field(n))
        .collect();
    let grp = json!({"role": "Values", "field": "Sales[GRP]"});
    let mut by_group = vec![grp.clone()];
    by_group.extend(folded.iter().cloned());
    let mut all = vec![Value::Array(by_group), Value::Array(folded)];
    all.extend(ON_ROWS.iter().map(|n| json!([grp, field(n)])));
    let mut visuals = Vec::new();
    for fields in all {
        visuals.push(
            run(
                &mut s,
                "visual.add",
                json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                       "height": 300, "fields": fields}),
            )["visual"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Iter"}));
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    (s, visuals)
}

/// The folded visuals take the grouped path with the rows' values; the others read the rows.
fn check(s: &mut Session, connector: &str, visuals: &[String]) {
    for v in &visuals[2..] {
        let d = data(s, v);
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(&d), "rows", "{d}");
    }
    let grouped = compare_paths(s, connector, &visuals[..2]);
    for d in &grouped {
        assert_eq!(path(d), "aggregate", "{d}");
    }
    // groups 1, 2, 3 and the blank group
    assert_eq!(grouped[0]["rows"].as_array().unwrap().len(), 4, "{}", grouped[0]);
}

mod postgres {
    use super::*;
    use bicraft_postgres::fake::{self, Reply, Script};
    use bicraft_postgres::tls;
    use bicraft_postgres::types::oid;

    const USER: &str = "reader";
    const PASSWORD: &str = "iter-pg-s3cret";

    fn answer(q: &str) -> Reply {
        if q == bicraft_postgres::sql::OBJECTS {
            return Reply::rows(
                &[
                    ("nspname", oid::NAME),
                    ("relname", oid::NAME),
                    ("relkind", oid::TEXT),
                ],
                &[&[Some("public"), Some("sales"), Some("r")]],
            );
        }
        let Some((cols, out)) = PG.answer(q) else {
            return Reply::Error("42601".into(), format!("the fake does not know `{q}`"));
        };
        let cols: Vec<(&str, u32)> = cols
            .iter()
            .map(|(n, t)| {
                let o = match t {
                    Ty::I => oid::INT8,
                    Ty::F => oid::FLOAT8,
                    Ty::D => oid::NUMERIC,
                };
                (n.as_str(), o)
            })
            .collect();
        let cells: Vec<Vec<Option<&str>>> = out
            .iter()
            .map(|r| r.iter().map(Option::as_deref).collect())
            .collect();
        let refs: Vec<&[Option<&str>]> = cells.iter().map(Vec::as_slice).collect();
        Reply::rows(&cols, &refs)
    }

    #[test]
    fn postgresql_iterators_of_products_are_sent_in_the_group_by() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
        let query = format!(
            "let\n    Source = PostgreSQL.Database(\"{}\", \"shop\"),\n    \
             public_sales = Source{{[Schema=\"public\",Item=\"sales\"]}}[Data]\nin\n    public_sales",
            srv.server()
        );
        let dir = TempDir::new("engine-dq-iter-postgres");
        let server = srv.server();
        let (mut s, visuals) = session(&dir, "postgresql", &query, |s| {
            s.pg_settings = Some(crate::PgSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::PgSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "postgresql", "server": server, "user": USER, "password": PASSWORD}),
            );
        });
        check(&mut s, "postgresql", &visuals);
        let queries = srv.seen().prepared;
        for want in [
            "SUM(CAST(\"QTY\" AS double precision) * CAST(\"PRICE\" AS double precision)) AS ",
            "CAST(SUM(CAST(\"QTY\" AS bigint) * CAST(\"ID\" AS bigint)) AS bigint) AS ",
            "MAX(CAST(\"QTY\" AS bigint) * CAST(\"ID\" AS bigint) * CAST(\"QTY\" AS bigint)) AS ",
            "COUNT(CAST(\"QTY\" AS double precision) * CAST(\"PRICE\" AS double precision)) AS ",
            "SUM(CAST(\"QTY\" AS bigint) * \"AMOUNT\") AS ",
        ] {
            assert!(
                queries
                    .iter()
                    .any(|q| q.contains(want) && q.ends_with(" GROUP BY \"GRP\"")),
                "{want}\n{queries:?}"
            );
        }
    }
}

mod mysql {
    use super::*;
    use bicraft_mysql::fake::{self, Col, Reply, Script};
    use bicraft_mysql::tls;
    use bicraft_mysql::types::field;

    const USER: &str = "reader";
    const PASSWORD: &str = "iter-my-s3cret";

    fn answer(q: &str) -> Reply {
        if q == bicraft_mysql::sql::OBJECTS {
            return Reply::rows(
                &[
                    Col::new("TABLE_SCHEMA", field::VAR_STRING),
                    Col::new("TABLE_NAME", field::VAR_STRING),
                    Col::new("TABLE_TYPE", field::VAR_STRING),
                ],
                &[&[Some("shop"), Some("sales"), Some("BASE TABLE")]],
            );
        }
        let Some((cols, out)) = MY.answer(q) else {
            return Reply::error(1064, "42000", &format!("the fake does not know `{q}`"));
        };
        let cols: Vec<Col> = cols
            .iter()
            .map(|(n, t)| {
                let f = match t {
                    Ty::I => field::LONGLONG,
                    Ty::F => field::DOUBLE,
                    Ty::D => field::NEWDECIMAL,
                };
                Col::new(n, f)
            })
            .collect();
        let cells: Vec<Vec<Option<&str>>> = out
            .iter()
            .map(|r| r.iter().map(Option::as_deref).collect())
            .collect();
        let refs: Vec<&[Option<&str>]> = cells.iter().map(Vec::as_slice).collect();
        Reply::rows(&cols, &refs)
    }

    #[test]
    fn mysql_iterators_of_products_are_sent_in_the_group_by() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
        let query = format!(
            "let\n    Source = MySQL.Database(\"{}\", \"shop\"),\n    \
             shop_sales = Source{{[Schema=\"shop\",Item=\"sales\"]}}[Data]\nin\n    shop_sales",
            srv.server()
        );
        let dir = TempDir::new("engine-dq-iter-mysql");
        let server = srv.server();
        let (mut s, visuals) = session(&dir, "mysql", &query, |s| {
            s.mysql_settings = Some(crate::MySqlSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::MySqlSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "mysql", "server": server, "user": USER, "password": PASSWORD}),
            );
        });
        check(&mut s, "mysql", &visuals);
        let queries = srv.seen().queries;
        for want in [
            "SUM(1e0 * CAST(`QTY` AS SIGNED) * `PRICE`) AS ",
            "CAST(SUM(CAST(`QTY` AS SIGNED) * CAST(`ID` AS SIGNED)) AS SIGNED) AS ",
            "MAX(CAST(`QTY` AS SIGNED) * CAST(`ID` AS SIGNED) * CAST(`QTY` AS SIGNED)) AS ",
            "COUNT(1e0 * CAST(`QTY` AS SIGNED) * `PRICE`) AS ",
            "SUM(CAST(`QTY` AS SIGNED) * `AMOUNT`) AS ",
        ] {
            assert!(
                queries
                    .iter()
                    .any(|q| q.contains(want) && q.ends_with(" GROUP BY `GRP`")),
                "{want}\n{queries:?}"
            );
        }
    }
}
