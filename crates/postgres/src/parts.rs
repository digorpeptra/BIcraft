//! The rows of a filtered table, a partitioned one, a view or a query written by hand, read by several connections
//! in one snapshot, when they are rows of one table's pages ([`crate::simple`]) that the server would read from
//! the first to the last anyway.
//!
//! Role: read postgresql table (streaming)
//!
//! The server is asked, in the shared transaction ([`crate::pages`]):
//!
//! - what the name in the statement is (`to_regclass`, `pg_class`): a table with its partitions and the tables that
//!   inherit from it (`pg_inherits`), or a view, whose definition (`pg_get_viewdef`) is read the same way;
//! - whether every function it calls gives two connections the same (`pg_proc.provolatile`);
//! - how it would read the rows (`EXPLAIN`, without running them): each table left by the filter read whole, one after
//!   the other. A filter an index answers is read by one connection, as is anything with another step.
//!
//! Each connection then runs the statement over a range of pages of one of these tables in its place. A table with
//! row security, or under a view (its owner's rights are not the caller's), is left to one connection.

use bicraft_data::connect::{ConnectError, ConnectErrorKind, RemoteValue};
use serde_json::Value;

use crate::conn::Conn;
use crate::pages;
use crate::simple::Simple;
use crate::sql;

/// Views defined by views, at most.
const MAX_VIEWS: usize = 8;
/// Tables read at most: each is named by the server's answer.
const MAX_TABLES: usize = 20_000;

/// A table whose pages are read.
#[derive(Debug, Clone, PartialEq)]
struct Leaf {
    /// Its schema and its name.
    name: (String, String),
    pages: u64,
}

/// A statement and the tables its rows are read from, by ranges of their pages.
#[derive(Debug)]
pub(crate) struct Parts {
    statement: Simple,
    /// The columns of the table it names, quoted: a partition may have its own in another order.
    columns: String,
    tables: Vec<Leaf>,
    /// The first range of each table.
    starts: Vec<u64>,
    pub(crate) ranges: u64,
    pub(crate) pages: u64,
}

impl Parts {
    /// The statement of range `at`.
    pub(crate) fn range(&self, at: u64) -> String {
        let i = self.starts.partition_point(|s| *s <= at).saturating_sub(1);
        let (Some(leaf), Some(start)) = (self.tables.get(i), self.starts.get(i)) else {
            return self.statement.over("");
        };
        let at = at.saturating_sub(*start);
        let last = at.saturating_add(1) >= pages::ranges(leaf.pages);
        let table = sql::path(&[&leaf.name.0, &leaf.name.1]);
        let rows = pages::range_of(&format!("SELECT {} FROM ONLY {table}", self.columns), at, last);
        self.statement.over(&format!("({rows})"))
    }
}

fn no(why: &str) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, why)
}

/// What the name of a relation is, with every table that inherits from it: a row each, its own first.
fn relation(name: &str) -> Result<String, ConnectError> {
    let name = sql::text_literal(name).map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))?;
    Ok(format!(
        "WITH RECURSIVE tree(oid, depth) AS (SELECT {name}::regclass::oid, 0 UNION ALL \
         SELECT i.inhrelid, tree.depth + 1 FROM tree JOIN pg_catalog.pg_inherits AS i ON i.inhparent = tree.oid) \
         SELECT n.nspname::text, c.relname::text, c.relkind::text, \
         c.relrowsecurity OR NOT has_table_privilege(c.oid, 'SELECT'), \
         coalesce((SELECT a.amname FROM pg_catalog.pg_am AS a WHERE a.oid = c.relam) = 'heap', false), \
         CASE WHEN c.relkind IN ('r', 'm') THEN (pg_catalog.pg_relation_size(c.oid) \
         / pg_catalog.current_setting('block_size')::bigint)::bigint ELSE 0 END, \
         CASE WHEN c.relkind = 'v' THEN pg_catalog.pg_get_viewdef(c.oid) END, \
         CASE WHEN tree.depth = 0 THEN (SELECT string_agg(quote_ident(a.attname), ', ' ORDER BY a.attnum) \
         FROM pg_catalog.pg_attribute AS a WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped) END \
         FROM tree JOIN pg_catalog.pg_class AS c ON c.oid = tree.oid \
         JOIN pg_catalog.pg_namespace AS n ON n.oid = c.relnamespace \
         ORDER BY tree.depth, c.oid"
    ))
}

/// Functions that are not surely the same for two connections, among `names`.
fn unlike(names: &[String]) -> Result<String, ConnectError> {
    let mut list = Vec::with_capacity(names.len());
    for n in names {
        list.push(sql::text_literal(n).map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))?);
    }
    Ok(format!(
        "SELECT count(*)::bigint FROM unnest(ARRAY[{}]::text[]) AS f(name) WHERE NOT EXISTS (SELECT 1 FROM \
         pg_catalog.pg_proc AS p WHERE p.proname = f.name) OR EXISTS (SELECT 1 FROM pg_catalog.pg_proc AS p \
         WHERE p.proname = f.name AND (p.provolatile = 'v' OR p.provolatile = 's' \
         AND p.pronamespace <> 'pg_catalog'::regnamespace))",
        list.join(", ")
    ))
}

fn text(v: Option<&RemoteValue>) -> Option<&str> {
    match v {
        Some(RemoteValue::Text(t)) => Some(t),
        _ => None,
    }
}

/// The parts of `statement`, on a connection in the shared transaction; an error: one connection is to read it.
pub(crate) fn of(c: &mut Conn, statement: Simple) -> Result<Parts, ConnectError> {
    // (the tables of a partitioned one are then listed in the order of their bounds)
    c.simple_query("SET LOCAL max_parallel_workers_per_gather = 0; SELECT 1 AS ok", 1)?;
    let plan = format!(
        "EXPLAIN (VERBOSE, FORMAT JSON) {}",
        statement.over(&statement.table)
    );
    let mut statement = statement;
    let mut views = 0usize;
    let (columns, all) = loop {
        let said = c.simple_query(&relation(&statement.table)?, MAX_TABLES)?;
        let own = said.rows.first().ok_or_else(|| no("no relation"))?;
        if let Some(definition) = text(own.get(6)) {
            views = views.saturating_add(1);
            if views > MAX_VIEWS {
                return Err(no("views of views"));
            }
            let inner = Simple::of(definition).ok_or_else(|| no("a view of more than rows"))?;
            statement = statement.through(&inner);
            continue;
        }
        let columns = text(own.get(7)).ok_or_else(|| no("no column"))?.to_string();
        let mut all = Vec::with_capacity(said.rows.len());
        for row in &said.rows {
            let (Some(schema), Some(name), Some(kind)) =
                (text(row.first()), text(row.get(1)), text(row.get(2)))
            else {
                return Err(no("a relation without a name"));
            };
            let (guarded, heap, pages) = (row.get(3), row.get(4), row.get(5));
            if guarded != Some(&RemoteValue::Logical(false)) {
                return Err(no("a table with row security"));
            }
            match kind {
                "p" => {}
                "r" | "m" if heap == Some(&RemoteValue::Logical(true)) => {
                    let pages = match pages {
                        Some(RemoteValue::Int(n)) => u64::try_from(*n).unwrap_or(0),
                        _ => 0,
                    };
                    all.push(Leaf {
                        name: (schema.to_string(), name.to_string()),
                        pages,
                    });
                }
                _ => return Err(no("a table without pages")),
            }
        }
        break (columns, all);
    };
    // what a small table takes is not worth the questions that follow
    if sum(&all) < pages::MANY {
        return Err(no("a small table"));
    }
    let functions = statement
        .functions()
        .ok_or_else(|| no("a value of the connection's own"))?;
    if !functions.is_empty() {
        let said = c.simple_query(&unlike(&functions)?, 1)?;
        if said.rows.first().and_then(|r| r.first()) != Some(&RemoteValue::Int(0)) {
            return Err(no("a function that may give two connections two values"));
        }
    }
    let plan = c.simple_query(&plan, 100_000)?;
    let plan: Vec<&str> = plan.rows.iter().filter_map(|r| text(r.first())).collect();
    let read = scanned(&plan.concat())
        .ok_or_else(|| no("rows that are not read from the first page to the last"))?;
    let mut tables: Vec<Leaf> = Vec::with_capacity(read.len());
    for name in read {
        let leaf = all
            .iter()
            .find(|l| l.name == name)
            .ok_or_else(|| no("another table"))?;
        if tables.contains(leaf) {
            return Err(no("a table read twice"));
        }
        tables.push(leaf.clone());
    }
    let pages = sum(&tables);
    if pages < pages::MANY {
        return Err(no("a small part"));
    }
    let mut ranges = 0u64;
    let mut starts = Vec::with_capacity(tables.len());
    for t in &tables {
        starts.push(ranges);
        ranges = ranges.saturating_add(pages::ranges(t.pages));
    }
    Ok(Parts {
        statement,
        columns,
        tables,
        starts,
        ranges,
        pages,
    })
}

fn sum(tables: &[Leaf]) -> u64 {
    tables.iter().fold(0, |n, t| n.saturating_add(t.pages))
}

/// The tables a plan (`EXPLAIN (FORMAT JSON, VERBOSE)`) reads whole, one after the other, and does nothing else but
/// filter their rows; `None`: it does something else.
fn scanned(plan: &str) -> Option<Vec<(String, String)>> {
    let plan: Value = serde_json::from_str(plan).ok()?;
    let mut out = Vec::new();
    walk(plan.get(0)?.get("Plan")?, 0, &mut out)?;
    (!out.is_empty()).then_some(out)
}

fn walk(node: &Value, depth: usize, out: &mut Vec<(String, String)>) -> Option<()> {
    if depth > 16 || out.len() > MAX_TABLES {
        return None;
    }
    let of = |k: &str| node.get(k).and_then(Value::as_str);
    let inner = node.get("Plans").and_then(Value::as_array);
    match of("Node Type")? {
        "Seq Scan" if inner.is_none() => {
            out.push((of("Schema")?.to_string(), of("Relation Name")?.to_string()));
            Some(())
        }
        "Append" | "Gather" | "Subquery Scan" | "Result" => {
            let inner = inner?;
            // (a query run once beside the rows, `InitPlan` or `SubPlan`, is no part of them)
            let part = |p: &Value| {
                let how = p.get("Parent Relationship").and_then(Value::as_str);
                matches!(how, Some("Member" | "Outer" | "Subquery")).then_some(())
            };
            inner.iter().try_for_each(|p| {
                part(p)?;
                walk(p, depth.saturating_add(1), out)
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_of_whole_tables_names_them_in_order() {
        let scan = |t: &str, how: &str| {
            format!(
                r#"{{"Node Type":"Seq Scan","Parent Relationship":"{how}","Schema":"s","Relation Name":"{t}"}}"#
            )
        };
        let of =
            |node: &str, inner: &str| format!(r#"[{{"Plan":{{"Node Type":"{node}","Plans":[{inner}]}}}}]"#);
        let two = format!("{},{}", scan("b", "Member"), scan("a", "Member"));
        let names = scanned(&of("Append", &two)).unwrap();
        assert_eq!(names, [("s".into(), "b".into()), ("s".into(), "a".into())]);
        assert!(scanned(&format!(r#"[{{"Plan":{}}}]"#, scan("a", "Outer"))).is_some());
        for (node, inner) in [
            ("Sort", scan("a", "Outer")),
            ("Append", scan("a", "InitPlan")),
            (
                "Append",
                r#"{"Node Type":"Index Scan","Parent Relationship":"Member"}"#.to_string(),
            ),
        ] {
            assert_eq!(scanned(&of(node, &inner)), None, "{node}");
        }
        assert_eq!(scanned(r#"[{"Plan":{"Node Type":"Result"}}]"#), None);
        assert_eq!(scanned("[]"), None);
    }

    /// Every page of every table is in one range, in the order of the tables.
    #[test]
    fn ranges_go_from_table_to_table() {
        let leaf = |t: &str, pages: u64| Leaf {
            name: ("s".into(), t.into()),
            pages,
        };
        let parts = Parts {
            statement: Simple::of("SELECT a FROM p WHERE a > 1").unwrap(),
            columns: "a, b".into(),
            tables: vec![leaf("one", 5_000), leaf("none", 0), leaf("two", 10)],
            starts: vec![0, 2, 3],
            ranges: 4,
            pages: 5_010,
        };
        let all: Vec<String> = (0..parts.ranges).map(|i| parts.range(i)).collect();
        for (text, table) in all.iter().zip(["one", "one", "none", "two"]) {
            let of = format!("SELECT a FROM (SELECT a, b FROM ONLY \"s\".\"{table}\" WHERE ctid >= '(");
            assert!(
                text.starts_with(&of) && text.ends_with(") AS p WHERE a > 1"),
                "{text}"
            );
        }
        let open = |i: usize| !all[i].contains("ctid <");
        assert_eq!([open(0), open(1), open(2), open(3)], [false, true, true, true]);
    }
}
