//! DuckDB's name for a result column written without `AS`: the expression printed back as DuckDB
//! v1.5.6 prints it (operators in parentheses, `LIKE` as `~~`, keywords quoted, CASE and CAST
//! spelled out), for the constructs whose printing its answers show; other expressions are
//! refused by name (docs/formats/local-sql.md, *Names*).
//!
//! Role: format column sql

use super::ast::{
    BinOp, Cross, Expr, Frame, FrameBound, FrameExclude, FrameUnit, Item, Join, OrderItem, Query, Select,
    SetOp, TableRef, TypeName, Window,
};

/// DuckDB v1.5.6's keywords (`duckdb_keywords()`, every category), sorted bytewise: a name that
/// is one of them is printed in double quotes.
const KEYWORDS: &[&str] = &[
    "abort",
    "absolute",
    "access",
    "action",
    "add",
    "admin",
    "after",
    "aggregate",
    "all",
    "also",
    "alter",
    "always",
    "analyse",
    "analyze",
    "and",
    "anti",
    "any",
    "array",
    "as",
    "asc",
    "asof",
    "assertion",
    "assignment",
    "asymmetric",
    "at",
    "attach",
    "attribute",
    "authorization",
    "backward",
    "before",
    "begin",
    "between",
    "bigint",
    "binary",
    "bit",
    "boolean",
    "both",
    "by",
    "cache",
    "call",
    "called",
    "cascade",
    "cascaded",
    "case",
    "cast",
    "catalog",
    "centuries",
    "century",
    "chain",
    "char",
    "character",
    "characteristics",
    "check",
    "checkpoint",
    "class",
    "close",
    "cluster",
    "coalesce",
    "collate",
    "collation",
    "column",
    "columns",
    "comment",
    "comments",
    "commit",
    "committed",
    "compression",
    "concurrently",
    "configuration",
    "conflict",
    "connection",
    "constraint",
    "constraints",
    "content",
    "continue",
    "conversion",
    "copy",
    "cost",
    "create",
    "cross",
    "csv",
    "cube",
    "current",
    "cursor",
    "cycle",
    "data",
    "database",
    "day",
    "days",
    "deallocate",
    "dec",
    "decade",
    "decades",
    "decimal",
    "declare",
    "default",
    "defaults",
    "deferrable",
    "deferred",
    "definer",
    "delete",
    "delimiter",
    "delimiters",
    "depends",
    "desc",
    "describe",
    "detach",
    "dictionary",
    "disable",
    "discard",
    "distinct",
    "do",
    "document",
    "domain",
    "double",
    "drop",
    "each",
    "else",
    "enable",
    "encoding",
    "encrypted",
    "end",
    "enum",
    "error",
    "escape",
    "event",
    "except",
    "exclude",
    "excluding",
    "exclusive",
    "execute",
    "exists",
    "explain",
    "export",
    "export_state",
    "extension",
    "extensions",
    "external",
    "extract",
    "false",
    "family",
    "fetch",
    "filter",
    "first",
    "float",
    "following",
    "for",
    "force",
    "foreign",
    "forward",
    "freeze",
    "from",
    "full",
    "function",
    "functions",
    "generated",
    "glob",
    "global",
    "grant",
    "granted",
    "group",
    "grouping",
    "grouping_id",
    "groups",
    "handler",
    "having",
    "header",
    "hold",
    "hour",
    "hours",
    "identity",
    "if",
    "ignore",
    "ilike",
    "immediate",
    "immutable",
    "implicit",
    "import",
    "in",
    "include",
    "including",
    "increment",
    "index",
    "indexes",
    "inherit",
    "inherits",
    "initially",
    "inline",
    "inner",
    "inout",
    "input",
    "insensitive",
    "insert",
    "install",
    "instead",
    "int",
    "integer",
    "intersect",
    "interval",
    "into",
    "invoker",
    "is",
    "isnull",
    "isolation",
    "join",
    "json",
    "key",
    "label",
    "lambda",
    "language",
    "large",
    "last",
    "lateral",
    "leading",
    "leakproof",
    "left",
    "level",
    "like",
    "limit",
    "listen",
    "load",
    "local",
    "location",
    "lock",
    "locked",
    "logged",
    "macro",
    "map",
    "mapping",
    "match",
    "matched",
    "materialized",
    "maxvalue",
    "merge",
    "method",
    "microsecond",
    "microseconds",
    "millennia",
    "millennium",
    "millisecond",
    "milliseconds",
    "minute",
    "minutes",
    "minvalue",
    "mode",
    "month",
    "months",
    "move",
    "name",
    "names",
    "national",
    "natural",
    "nchar",
    "new",
    "next",
    "no",
    "none",
    "not",
    "nothing",
    "notify",
    "notnull",
    "nowait",
    "null",
    "nullif",
    "nulls",
    "numeric",
    "object",
    "of",
    "off",
    "offset",
    "oids",
    "old",
    "on",
    "only",
    "operator",
    "option",
    "options",
    "or",
    "order",
    "ordinality",
    "others",
    "out",
    "outer",
    "over",
    "overlaps",
    "overlay",
    "overriding",
    "owned",
    "owner",
    "parallel",
    "parser",
    "partial",
    "partition",
    "partitioned",
    "passing",
    "password",
    "percent",
    "persistent",
    "pivot",
    "pivot_longer",
    "pivot_wider",
    "placing",
    "plans",
    "policy",
    "position",
    "positional",
    "pragma",
    "preceding",
    "precision",
    "prepare",
    "prepared",
    "preserve",
    "primary",
    "prior",
    "privileges",
    "procedural",
    "procedure",
    "program",
    "publication",
    "qualify",
    "quarter",
    "quarters",
    "quote",
    "range",
    "read",
    "real",
    "reassign",
    "recheck",
    "recursive",
    "ref",
    "references",
    "referencing",
    "refresh",
    "reindex",
    "relative",
    "release",
    "rename",
    "repeatable",
    "replace",
    "replica",
    "reset",
    "respect",
    "restart",
    "restrict",
    "returning",
    "returns",
    "revoke",
    "right",
    "role",
    "rollback",
    "rollup",
    "row",
    "rows",
    "rule",
    "sample",
    "savepoint",
    "schema",
    "schemas",
    "scope",
    "scroll",
    "search",
    "second",
    "seconds",
    "secret",
    "security",
    "select",
    "semi",
    "sequence",
    "sequences",
    "serializable",
    "server",
    "session",
    "set",
    "setof",
    "sets",
    "share",
    "show",
    "similar",
    "simple",
    "skip",
    "smallint",
    "snapshot",
    "some",
    "sorted",
    "source",
    "sql",
    "stable",
    "standalone",
    "start",
    "statement",
    "statistics",
    "stdin",
    "stdout",
    "storage",
    "stored",
    "strict",
    "strip",
    "struct",
    "subscription",
    "substring",
    "summarize",
    "symmetric",
    "sysid",
    "system",
    "table",
    "tables",
    "tablesample",
    "tablespace",
    "target",
    "temp",
    "template",
    "temporary",
    "text",
    "then",
    "ties",
    "time",
    "timestamp",
    "to",
    "trailing",
    "transaction",
    "transform",
    "treat",
    "trigger",
    "trim",
    "true",
    "truncate",
    "trusted",
    "try_cast",
    "type",
    "types",
    "unbounded",
    "uncommitted",
    "unencrypted",
    "union",
    "unique",
    "unknown",
    "unlisten",
    "unlogged",
    "unpack",
    "unpivot",
    "until",
    "update",
    "use",
    "user",
    "using",
    "vacuum",
    "valid",
    "validate",
    "validator",
    "value",
    "values",
    "varchar",
    "variable",
    "variadic",
    "varying",
    "verbose",
    "version",
    "view",
    "views",
    "virtual",
    "volatile",
    "week",
    "weeks",
    "when",
    "where",
    "whitespace",
    "window",
    "with",
    "within",
    "without",
    "work",
    "wrapper",
    "write",
    "xml",
    "xmlattributes",
    "xmlconcat",
    "xmlelement",
    "xmlexists",
    "xmlforest",
    "xmlnamespaces",
    "xmlparse",
    "xmlpi",
    "xmlroot",
    "xmlserialize",
    "xmltable",
    "year",
    "years",
    "yes",
    "zone",
];

/// DuckDB's name for `e`, or the construct whose name BIcraft does not reproduce.
pub(crate) fn duck_name(e: &Expr) -> Result<String, String> {
    let mut out = String::new();
    print(e, &mut out)?;
    Ok(out)
}

/// A name as DuckDB prints it: bare when it is an ASCII identifier and no keyword, else quoted.
fn ident(name: &str, out: &mut String) {
    let mut chars = name.chars();
    let plain = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && KEYWORDS
            .binary_search(&name.to_ascii_lowercase().as_str())
            .is_err();
    if plain {
        out.push_str(name);
    } else {
        out.push('"');
        out.push_str(&name.replace('"', "\"\""));
        out.push('"');
    }
}

/// An integer literal's value as written without its leading zeros; `None` past HUGEINT's 38
/// digits (DuckDB then reads a DOUBLE).
fn integer(n: &str) -> Option<&str> {
    let t = n.trim_start_matches('0');
    match t.len() {
        0 => Some("0"),
        1..=38 => Some(t),
        _ => None,
    }
}

fn number(n: &str, negative: bool, out: &mut String) -> Result<(), String> {
    let refused = || Err(format!("the number literal `{n}`"));
    if !n.bytes().all(|b| b.is_ascii_digit() || b == b'.') || n.ends_with('.') {
        return refused();
    }
    if !n.contains('.') {
        let Some(v) = integer(n) else { return refused() };
        if negative && v != "0" {
            out.push('-');
        }
        out.push_str(v);
        return Ok(());
    }
    // a DECIMAL literal: printed as written; a negated zero is not
    let digits = n.bytes().filter(u8::is_ascii_digit).count();
    if digits > 38 || (negative && !n.bytes().any(|b| (b'1'..=b'9').contains(&b))) {
        return refused();
    }
    if negative {
        out.push('-');
    }
    out.push_str(n);
    Ok(())
}

/// A function's name as DuckDB prints it, for the functions BIcraft runs.
fn function(name: &str) -> Option<&'static str> {
    Some(match name {
        "lower" => "lower",
        "lcase" => "lcase",
        "upper" => "upper",
        "ucase" => "ucase",
        "length" => "length",
        "len" => "len",
        "char_length" => "char_length",
        "character_length" => "character_length",
        "substr" => "substr",
        "substring" => "main.\"substring\"",
        "abs" => "abs",
        "round" => "round",
        "coalesce" | "ifnull" => "COALESCE",
        "nullif" => "\"nullif\"",
        "sum" => "sum",
        "avg" => "avg",
        "min" => "min",
        "max" => "max",
        "count" => "count",
        "string_agg" => "string_agg",
        "group_concat" => "group_concat",
        "listagg" => "listagg",
        "trim" => "main.\"trim\"",
        "ltrim" => "ltrim",
        "rtrim" => "rtrim",
        "replace" => "\"replace\"",
        "strpos" => "strpos",
        "instr" => "instr",
        "concat" => "concat",
        "sign" => "sign",
        "floor" => "floor",
        "ceil" => "ceil",
        "ceiling" => "ceiling",
        "greatest" => "greatest",
        "least" => "least",
        "date_trunc" => "date_trunc",
        "strftime" => "strftime",
        "year" => "\"year\"",
        "month" => "\"month\"",
        "day" => "\"day\"",
        "extract" => "main.date_part",
        "date_part" => "date_part",
        "datepart" => "datepart",
        "date_diff" => "date_diff",
        "datediff" => "datediff",
        "decade" => "\"decade\"",
        "century" => "\"century\"",
        "millennium" => "\"millennium\"",
        "quarter" => "\"quarter\"",
        "week" => "\"week\"",
        "weekofyear" => "weekofyear",
        "isoyear" => "isoyear",
        "yearweek" => "yearweek",
        "dayofweek" => "dayofweek",
        "weekday" => "weekday",
        "isodow" => "isodow",
        "dayofyear" => "dayofyear",
        "dayofmonth" => "dayofmonth",
        "hour" => "\"hour\"",
        "minute" => "\"minute\"",
        "second" => "\"second\"",
        "epoch" => "epoch",
        "epoch_ms" => "epoch_ms",
        "dayname" => "dayname",
        "monthname" => "monthname",
        "last_day" => "last_day",
        "make_date" => "make_date",
        "left" => "\"left\"",
        "right" => "\"right\"",
        "split_part" => "split_part",
        "contains" => "contains",
        "starts_with" => "starts_with",
        "prefix" => "prefix",
        "ends_with" => "ends_with",
        "suffix" => "suffix",
        "median" => "median",
        _ => return None,
    })
}

/// A cast's type as DuckDB prints it, for the types BIcraft casts to.
fn type_name(t: &TypeName, out: &mut String) -> Result<(), String> {
    let name = match (t.name.as_str(), t.args.as_slice()) {
        ("INTEGER" | "INT" | "INT4" | "SIGNED", []) => "INTEGER",
        ("BIGINT" | "INT8" | "LONG", []) => "BIGINT",
        ("SMALLINT" | "INT2" | "SHORT", []) => "SMALLINT",
        ("TINYINT" | "INT1", []) => "\"TINYINT\"",
        ("HUGEINT", []) => "\"HUGEINT\"",
        ("DOUBLE" | "FLOAT8", []) => "\"DOUBLE\"",
        ("VARCHAR" | "TEXT" | "STRING" | "BPCHAR", []) => "VARCHAR",
        ("BOOLEAN" | "BOOL", []) => "BOOLEAN",
        ("DATE", []) => "\"DATE\"",
        ("TIME", []) => "TIME",
        ("TIMESTAMP" | "DATETIME", []) => "TIMESTAMP",
        ("INTERVAL", []) => "INTERVAL",
        ("DECIMAL" | "NUMERIC", []) => "DECIMAL",
        ("DECIMAL" | "NUMERIC", [p]) => {
            out.push_str(&format!("DECIMAL({p})"));
            return Ok(());
        }
        ("DECIMAL" | "NUMERIC", [p, s]) => {
            out.push_str(&format!("DECIMAL({p}, {s})"));
            return Ok(());
        }
        _ => return Err(format!("CAST to {}", t.name)),
    };
    out.push_str(name);
    Ok(())
}

fn list(items: &[Expr], out: &mut String) -> Result<(), String> {
    for (i, x) in items.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        print(x, out)?;
    }
    Ok(())
}

/// The operands of a chain of one operator (`a AND b AND c`), which DuckDB prints flat.
fn chain<'e>(op: BinOp, e: &'e Expr, into: &mut Vec<&'e Expr>) {
    match e {
        Expr::Binary(o, l, r) if *o == op => {
            chain(op, l, into);
            chain(op, r, into);
        }
        _ => into.push(e),
    }
}

/// A window function's name as DuckDB prints it, but for the aggregates ([`function`]).
fn window_function(name: &str) -> Option<&'static str> {
    [
        "row_number",
        "rank",
        "dense_rank",
        "ntile",
        "lag",
        "lead",
        "first_value",
        "last_value",
    ]
    .into_iter()
    .find(|f| *f == name)
}

/// `ORDER BY …`: a direction and the place of NULLs only when they are written.
fn ordered(order: &[OrderItem], out: &mut String) -> Result<(), String> {
    for (i, o) in order.iter().enumerate() {
        out.push_str(if i == 0 { "ORDER BY " } else { ", " });
        if o.all {
            out.push_str("COLUMNS(*)");
        } else {
            print(&o.expr, out)?;
        }
        out.push_str(match (o.desc, o.asc) {
            (true, _) => " DESC",
            (_, true) => " ASC",
            _ => "",
        });
        out.push_str(match o.nulls_first {
            Some(true) => " NULLS FIRST",
            Some(false) => " NULLS LAST",
            None => "",
        });
    }
    Ok(())
}

/// ` OVER (…)`: the frame only when it is not the default one.
fn window(w: &Window, out: &mut String) -> Result<(), String> {
    out.push_str(" OVER (");
    let mut parts = Vec::new();
    if !w.partition.is_empty() {
        let mut by = "PARTITION BY ".to_string();
        list(&w.partition, &mut by)?;
        parts.push(by);
    }
    if !w.order.is_empty() {
        let mut by = String::new();
        ordered(&w.order, &mut by)?;
        parts.push(by);
    }
    parts.extend(w.frame.as_ref().and_then(frame));
    out.push_str(&parts.join(" "));
    out.push(')');
    Ok(())
}

fn frame(f: &Frame) -> Option<String> {
    use FrameBound::{CurrentRow, Following, Preceding, UnboundedFollowing, UnboundedPreceding};
    let bound = |b: FrameBound| match b {
        UnboundedPreceding => "UNBOUNDED PRECEDING".to_string(),
        Preceding(n) => format!("{n} PRECEDING"),
        CurrentRow => "CURRENT ROW".to_string(),
        Following(n) => format!("{n} FOLLOWING"),
        UnboundedFollowing => "UNBOUNDED FOLLOWING".to_string(),
    };
    let whole = (f.start, f.end) == (UnboundedPreceding, UnboundedFollowing);
    let usual = f.unit == FrameUnit::Range && (f.start, f.end) == (UnboundedPreceding, CurrentRow);
    if usual && f.exclude == FrameExclude::NoOthers {
        return None;
    }
    let unit = match f.unit {
        // every row, whatever is counted
        _ if whole => "ROWS",
        FrameUnit::Rows => "ROWS",
        FrameUnit::Range => "RANGE",
        FrameUnit::Groups => "GROUPS",
    };
    let exclude = match f.exclude {
        FrameExclude::NoOthers => "",
        FrameExclude::CurrentRow => " EXCLUDE CURRENT ROW",
        FrameExclude::Group => " EXCLUDE GROUP",
        FrameExclude::Ties => " EXCLUDE TIES",
    };
    Some(format!(
        "{unit} BETWEEN {} AND {}{exclude}",
        bound(f.start),
        bound(f.end)
    ))
}

/// A subquery as DuckDB prints it.
fn query(q: &Query, out: &mut String) -> Result<(), String> {
    if q.ctes.iter().any(|c| c.recursive) {
        return Err("WITH RECURSIVE".into());
    }
    for (i, c) in q.ctes.iter().enumerate() {
        out.push_str(if i == 0 { "WITH " } else { ", " });
        ident(&c.name, out);
        if !c.columns.is_empty() {
            out.push_str(" (");
            idents(&c.columns, out);
            out.push(')');
        }
        out.push_str(match c.materialized {
            None => " AS (",
            Some(true) => " AS MATERIALIZED (",
            Some(false) => " AS NOT MATERIALIZED (",
        });
        query(&c.query, out)?;
        out.push(')');
    }
    let mut parts = Vec::with_capacity(q.parts.len());
    for part in &q.parts {
        let mut s = String::new();
        select(part, &mut s)?;
        parts.push(s);
    }
    // INTERSECT goes before the others, which run from left to right
    let of = |i: usize| -> Option<String> {
        let (op, all) = q.ops.get(i)?;
        let named = q.by_name.get(i).copied().unwrap_or(false);
        let all = if *all { " ALL" } else { "" };
        let by = if named { " BY NAME" } else { "" };
        Some(format!("{}{all}{by}", op.word()))
    };
    let joined = |a: String, op: String, b: String| format!("({a}) {op} ({b})");
    let mut done: Option<(String, String)> = None;
    let mut term: Option<(String, String)> = None;
    let mut whole = String::new();
    for (i, mut part) in parts.into_iter().enumerate() {
        if let Some((left, op)) = term.take() {
            part = joined(left, op, part);
        }
        let op = of(i);
        if let (Some(op), Some((SetOp::Intersect, _))) = (&op, q.ops.get(i)) {
            term = Some((part, op.clone()));
            continue;
        }
        if let Some((left, op)) = done.take() {
            part = joined(left, op, part);
        }
        match op {
            Some(op) => done = Some((part, op)),
            None => whole = part,
        }
    }
    out.push_str(&whole);
    if !q.order.is_empty() {
        out.push(' ');
        ordered(&q.order, out)?;
    }
    for (word, n) in [(" LIMIT ", &q.limit), (" OFFSET ", &q.offset)] {
        if let Some(n) = n {
            out.push_str(word);
            print(n, out)?;
        }
    }
    Ok(())
}

fn idents(names: &[String], out: &mut String) {
    for (i, n) in names.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        ident(n, out);
    }
}

fn select(s: &Select, out: &mut String) -> Result<(), String> {
    out.push_str(if s.distinct { "SELECT DISTINCT " } else { "SELECT " });
    for (i, item) in s.items.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        match item {
            Item::Expr { expr, alias, .. } => {
                print(expr, out)?;
                if let Some(a) = alias {
                    out.push_str(" AS ");
                    ident(a, out);
                }
            }
            Item::Star {
                table,
                exclude,
                replace,
                rename,
            } => {
                if let Some(t) = table {
                    ident(t, out);
                    out.push('.');
                }
                out.push('*');
                // (DuckDB prints several in an order of its own)
                if exclude.len().max(replace.len()).max(rename.len()) > 1 {
                    return Err("a subquery whose * leaves out or changes several columns".into());
                }
                if let Some(x) = exclude.first() {
                    out.push_str(" EXCLUDE (");
                    ident(x, out);
                    out.push(')');
                }
                if let Some((e, x)) = replace.first() {
                    out.push_str(" REPLACE (");
                    print(e, out)?;
                    out.push_str(" AS ");
                    ident(x, out);
                    out.push(')');
                }
                if let Some((x, to)) = rename.first() {
                    out.push_str(" RENAME (");
                    ident(x, out);
                    out.push_str(" AS ");
                    ident(to, out);
                    out.push(')');
                }
            }
        }
    }
    if let Some(from) = &s.from {
        out.push_str(" FROM ");
        table(&from.first, out)?;
        for j in &from.joins {
            join(j, out)?;
        }
    }
    if let Some(w) = &s.filter {
        out.push_str(" WHERE ");
        print(w, out)?;
    }
    if s.group_all {
        out.push_str(" GROUP BY ALL");
    } else if !s.group.is_empty() {
        out.push_str(" GROUP BY ");
        list(&s.group, out)?;
    }
    for (word, e) in [(" HAVING ", &s.having), (" QUALIFY ", &s.qualify)] {
        if let Some(e) = e {
            out.push_str(word);
            print(e, out)?;
        }
    }
    Ok(())
}

fn table(t: &TableRef, out: &mut String) -> Result<(), String> {
    match &t.query {
        Some(q) => {
            out.push('(');
            query(q, out)?;
            out.push(')');
        }
        None => {
            for part in [&t.catalog, &t.schema].into_iter().flatten() {
                ident(part, out);
                out.push('.');
            }
            ident(&t.name, out);
        }
    }
    if let Some(a) = &t.alias {
        out.push_str(" AS ");
        ident(a, out);
    }
    Ok(())
}

fn join(j: &Join, out: &mut String) -> Result<(), String> {
    match j.cross {
        Some(Cross::Comma) => out.push_str(" , "),
        Some(Cross::Join) => out.push_str(" CROSS JOIN "),
        None => {
            out.push_str(if j.natural { " NATURAL" } else { "" });
            out.push_str(match (j.left, j.right) {
                (true, true) => " FULL JOIN ",
                (true, false) => " LEFT JOIN ",
                (false, true) => " RIGHT JOIN ",
                (false, false) => " INNER JOIN ",
            });
        }
    }
    table(&j.table, out)?;
    if j.cross.is_some() || j.natural {
        return Ok(());
    }
    if j.using.is_empty() {
        out.push_str(" ON (");
        print(&j.on, out)?;
        out.push(')');
    } else {
        out.push_str(" USING (");
        idents(&j.using, out);
        out.push(')');
    }
    Ok(())
}

/// The comparison DuckDB prints for `NOT e`, whatever number of `NOT` is before it: one turned round, `IN (…)` as `NOT IN (…)`.
fn turned(e: &Expr) -> Option<Expr> {
    match e {
        Expr::Binary(op, a, b) => {
            let op = match op {
                BinOp::Eq => BinOp::Ne,
                BinOp::Ne => BinOp::Eq,
                BinOp::Lt => BinOp::Ge,
                BinOp::Ge => BinOp::Lt,
                BinOp::Gt => BinOp::Le,
                BinOp::Le => BinOp::Gt,
                _ => return None,
            };
            Some(Expr::Binary(op, a.clone(), b.clone()))
        }
        Expr::InList {
            expr,
            list,
            not: false,
        } => Some(Expr::InList {
            expr: expr.clone(),
            list: list.clone(),
            not: true,
        }),
        Expr::Not(x) => turned(&turned(x)?),
        _ => None,
    }
}

fn print(e: &Expr, out: &mut String) -> Result<(), String> {
    match e {
        Expr::Null => out.push_str("NULL"),
        Expr::Bool(b) => out.push_str(if *b {
            "CAST('t' AS BOOLEAN)"
        } else {
            "CAST('f' AS BOOLEAN)"
        }),
        Expr::Number(n) => number(n, false, out)?,
        Expr::Str(s) => {
            out.push('\'');
            out.push_str(&s.replace('\'', "''"));
            out.push('\'');
        }
        Expr::Column { qualifier, name } => {
            if let Some(q) = qualifier {
                ident(q, out);
                out.push('.');
            }
            ident(name, out);
        }
        Expr::Neg(x) => match &**x {
            Expr::Number(n) => number(n, true, out)?,
            Expr::Neg(_) | Expr::Pos(_) => return Err("a sign before a sign".into()),
            x => {
                out.push_str("-(");
                print(x, out)?;
                out.push(')');
            }
        },
        Expr::Pos(x) => {
            if matches!(&**x, Expr::Neg(_) | Expr::Pos(_)) {
                return Err("a sign before a sign".into());
            }
            out.push_str("+(");
            print(x, out)?;
            out.push(')');
        }
        Expr::Not(x) if turned(x).is_some() => {
            if let Some(turned) = turned(x) {
                print(&turned, out)?;
            }
        }
        Expr::Not(x) => {
            out.push_str("(NOT ");
            print(x, out)?;
            out.push(')');
        }
        Expr::Binary(op @ (BinOp::And | BinOp::Or), ..) => {
            let mut parts = Vec::new();
            chain(*op, e, &mut parts);
            out.push('(');
            for (i, p) in parts.into_iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                    out.push_str(op.symbol());
                    out.push(' ');
                }
                print(p, out)?;
            }
            out.push(')');
        }
        Expr::Binary(op, l, r) => {
            out.push('(');
            print(l, out)?;
            out.push(' ');
            out.push_str(match op {
                BinOp::Ne => "!=",
                op => op.symbol(),
            });
            out.push(' ');
            print(r, out)?;
            out.push(')');
        }
        Expr::IsNull { expr, not } => {
            out.push('(');
            print(expr, out)?;
            out.push_str(if *not { " IS NOT NULL)" } else { " IS NULL)" });
        }
        Expr::InList {
            expr,
            list: items,
            not,
        } => {
            out.push('(');
            print(expr, out)?;
            out.push_str(if *not { " NOT IN (" } else { " IN (" });
            list(items, out)?;
            out.push_str("))");
        }
        Expr::Between { expr, low, high, not } => {
            out.push_str(if *not { "(NOT (" } else { "(" });
            print(expr, out)?;
            out.push_str(" BETWEEN ");
            print(low, out)?;
            out.push_str(" AND ");
            print(high, out)?;
            out.push_str(if *not { "))" } else { ")" });
        }
        Expr::Like {
            expr,
            pattern,
            insensitive,
            escape: Some(escape),
            not,
        } => {
            out.push_str(match (not, insensitive) {
                (false, false) => "main.like_escape(",
                (true, false) => "main.not_like_escape(",
                (false, true) => "main.ilike_escape(",
                (true, true) => "main.not_ilike_escape(",
            });
            print(expr, out)?;
            out.push_str(", ");
            print(pattern, out)?;
            out.push_str(", ");
            print(&Expr::Str(escape.clone()), out)?;
            out.push(')');
        }
        Expr::Like {
            expr,
            pattern,
            insensitive,
            escape: None,
            not,
        } => {
            out.push('(');
            print(expr, out)?;
            out.push_str(match (not, insensitive) {
                (false, false) => " ~~ ",
                (true, false) => " !~~ ",
                (false, true) => " ~~* ",
                (true, true) => " !~~* ",
            });
            print(pattern, out)?;
            out.push(')');
        }
        Expr::Case {
            operand,
            whens,
            otherwise,
        } => {
            out.push_str("CASE ");
            for (w, t) in whens {
                out.push_str(" WHEN (");
                match operand {
                    Some(o) => print(&Expr::Binary(BinOp::Eq, o.clone(), Box::new(w.clone())), out)?,
                    None => print(w, out)?,
                }
                out.push_str(") THEN (");
                print(t, out)?;
                out.push(')');
            }
            out.push_str(" ELSE ");
            match otherwise {
                Some(x) => print(x, out)?,
                None => out.push_str("NULL"),
            }
            out.push_str(" END");
        }
        Expr::Cast(x, t) => {
            out.push_str("CAST(");
            print(x, out)?;
            out.push_str(" AS ");
            type_name(t, out)?;
            out.push(')');
        }
        Expr::Func {
            name,
            args,
            star,
            mods,
            over,
        } => {
            if *star && name == "count" {
                out.push_str(if over.is_some() { "count()" } else { "count_star()" });
            } else {
                let windowed = || over.as_ref().and_then(|_| window_function(name));
                let Some(f) = function(name).or_else(windowed).filter(|_| !star) else {
                    return Err(format!("the function {}()", name.to_ascii_uppercase()));
                };
                out.push_str(f);
                out.push('(');
                if mods.as_ref().is_some_and(|m| m.distinct) {
                    out.push_str("DISTINCT ");
                }
                list(args, out)?;
                if let Some(m) = mods.as_ref().filter(|m| !m.order.is_empty()) {
                    out.push(' ');
                    ordered(&m.order, out)?;
                }
                out.push(')');
            }
            if let Some(keep) = mods.as_ref().and_then(|m| m.filter.as_ref()) {
                out.push_str(" FILTER (WHERE ");
                print(keep, out)?;
                out.push(')');
            }
            if let Some(w) = over {
                window(w, out)?;
            }
        }
        Expr::Collate(..) => return Err("COLLATE".into()),
        Expr::Subquery(q) => {
            out.push('(');
            query(q, out)?;
            out.push(')');
        }
        Expr::InQuery { expr, query: q, not } => {
            out.push_str(if *not { "(NOT (" } else { "(" });
            print(expr, out)?;
            out.push_str(" = ANY(");
            query(q, out)?;
            out.push_str(if *not { ")))" } else { "))" });
        }
        Expr::Exists(q) => {
            out.push_str("EXISTS(");
            query(q, out)?;
            out.push(')');
        }
        // `INTERVAL n unit` as the function DuckDB makes of it; `INTERVAL 'text'` as a cast
        Expr::Interval { amount, unit: None } => {
            out.push_str("CAST(");
            print(amount, out)?;
            out.push_str(" AS INTERVAL)");
        }
        Expr::Interval {
            amount,
            unit: Some(u),
        } => {
            let (f, ty) = u.duck_function();
            out.push_str(f);
            if ty == "DOUBLE" {
                out.push_str("(CAST(");
                print(amount, out)?;
                out.push_str(" AS DOUBLE))");
            } else {
                out.push_str("(CAST(trunc(CAST(");
                print(amount, out)?;
                out.push_str(&format!(" AS DOUBLE)) AS {ty}))"));
            }
        }
    }
    Ok(())
}
