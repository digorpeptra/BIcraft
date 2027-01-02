//! The fuzzers' entry to the local SQL engine: a statement is parsed in both dialects and, when
//! it parses, run over a few small built-in tables and views, so the evaluator meets hostile
//! statements as the parser does (docs/dev/checks.md, "Fuzzing", `local_sql`).
//!
//! Role: test sql query

use std::rc::Rc;

use super::ast::TableRef;
use super::collate::Coll;
use super::exec::{Catalog, ColMeta, Fam, Found, Rel, TableKey, ViewDef, run_query};
use super::store::Store;
use super::val::{IntTy, Val};
use super::{Dialect, parse, parse_view};
use crate::m::eval::Interp;
use crate::m::value::{Kind, MType, Res, err};
use crate::{Limits, SourceOptions};

/// The views the built-in catalog holds: one of each kind the engine expands, a view that
/// names itself and one outside the subset.
const VIEWS: &[(&str, &str)] = &[
    ("v", "CREATE VIEW v AS SELECT a, b FROM t WHERE a > 1"),
    (
        "w",
        "CREATE VIEW w (x, y) AS SELECT a, count(*) FROM t GROUP BY a",
    ),
    ("loop", "CREATE VIEW loop AS SELECT * FROM loop"),
    ("bad", "CREATE VIEW bad AS SELECT a FROM t NATURAL JOIN u"),
    (
        "both",
        "CREATE VIEW both AS SELECT a FROM t UNION SELECT a FROM u",
    ),
    (
        "win",
        "CREATE VIEW win AS WITH x AS (SELECT a, b FROM t) SELECT a, rank() OVER (ORDER BY b) FROM x",
    ),
    (
        "rec",
        "CREATE VIEW rec AS WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 5) SELECT n FROM r",
    ),
];

struct Fixed(Dialect);

fn col(name: &str, fam: Fam, aff: char) -> ColMeta {
    ColMeta {
        name: Rc::from(name),
        ty: MType::prim(Kind::Any),
        typed: false,
        aff,
        fam,
        int: None,
        dec: None,
        unnamed: None,
        coll: match (name, aff) {
            ("b", 't') => Some(Coll::NoCase),
            _ => None,
        },
        merged: false,
        filled: false,
    }
}

impl Catalog for Fixed {
    fn dialect(&self) -> Dialect {
        self.0
    }

    fn find(&self, t: &TableRef, _scope: Option<&str>) -> Res<Found> {
        let name = t.name.to_ascii_lowercase();
        if let Some((n, sql)) = VIEWS.iter().find(|(n, _)| *n == name) {
            return Ok(Found::View(ViewDef {
                schema: "main".into(),
                name: (*n).into(),
                sql: (*sql).into(),
                columns: Vec::new(),
            }));
        }
        match name.as_str() {
            "t" | "u" => Ok(Found::Table(TableKey {
                schema: "main".into(),
                name,
            })),
            _ => err("DataSource.Error", "no such table"),
        }
    }

    fn read(&self, interp: &mut Interp, key: &TableKey) -> Res<Rel> {
        let int = |v: i128| Val::Int(v, IntTy::I32, false);
        let text = |s: &str| Val::Text(Rc::from(s));
        let (cols, mut rows) = if key.name == "t" {
            let duck = self.0 == Dialect::Duckdb;
            (
                vec![
                    col("a", Fam::Int, 'i'),
                    col("b", Fam::Text, 't'),
                    col("c", Fam::Double, 'r'),
                    col("d", if duck { Fam::Dec } else { Fam::Any }, 'n'),
                    col("e", if duck { Fam::Date } else { Fam::Any }, ' '),
                ],
                vec![
                    vec![
                        int(1),
                        text("Ann"),
                        Val::Real(2.5),
                        Val::Dec(1250, 2),
                        Val::Date(0),
                    ],
                    vec![int(2), text("bob"), Val::Real(-0.0), Val::Dec(-5, 1), Val::Null],
                    vec![
                        int(i128::from(i32::MAX)),
                        Val::Null,
                        Val::Real(f64::MAX),
                        Val::Dec(i128::MAX / 10, 38),
                        Val::Date(i32::MAX),
                    ],
                    vec![Val::Null, text("Ćao%_"), Val::Null, Val::Null, Val::Date(-1)],
                ],
            )
        } else {
            (
                vec![col("a", Fam::Int, 'i'), col("b", Fam::Text, 't')],
                vec![
                    vec![int(1), text("x")],
                    vec![int(1), Val::Null],
                    vec![Val::Null, text("")],
                ],
            )
        };
        if self.0 == Dialect::Sqlite {
            // SQLite holds any storage class in any column
            for r in &mut rows {
                for v in r.iter_mut() {
                    *v = match std::mem::replace(v, Val::Null) {
                        Val::Int(i, ..) => Val::Int(i, IntTy::I64, false),
                        Val::Dec(x, _) => Val::Int(x, IntTy::I64, false),
                        Val::Date(d) => Val::Blob(Rc::from(d.to_le_bytes().as_slice())),
                        other => other,
                    };
                }
            }
        }
        interp.check_rows(rows.len())?;
        let rows = Store::of(cols.len(), rows);
        Ok(Rel { cols, rows })
    }
}

/// Parses `sql` as a statement and as a view in both dialects, and runs each statement that
/// parses over the built-in tables `t` and `u` and views `v`, `w`, `loop`, `bad`, `both` and `win`. Any input
/// gives rows or an error; a panic is a bug the fuzzers report.
pub fn exercise(sql: &str) {
    let opts = SourceOptions {
        limits: Limits {
            max_rows: 10_000,
            max_millis: 2_000,
            ..Limits::default()
        },
        ..SourceOptions::default()
    };
    for d in [Dialect::Sqlite, Dialect::Duckdb] {
        let _ = parse_view(sql, d);
        if let Ok(q) = parse(sql, d) {
            let mut interp = Interp::new(&opts, Vec::new());
            let _ = run_query(&mut interp, &Fixed(d), &q);
        }
    }
}
