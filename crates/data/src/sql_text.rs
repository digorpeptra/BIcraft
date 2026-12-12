//! The SQL text the connectors share for a folded [`RemoteQuery`]: predicates in M semantics,
//! `WHERE`, `LEFT JOIN`, `ORDER BY` and `GROUP BY` clauses, and the whole `SELECT … [LIMIT n]`
//! of the dialects that end with `LIMIT` and of the statement APIs. Each connector supplies its [`Dialect`]: how it quotes
//! identifiers and writes (or binds) constants; its types, casts and aggregates stay in its
//! crate.
//!
//! Role: write sql

use crate::connect::{CmpOp, Grouping, Join, Literal, Pred, RemoteColumn, RemoteQuery, SortKey};

/// How one SQL dialect writes names and constants.
pub trait Dialect {
    /// A quoted identifier.
    fn ident(&self, name: &str) -> String;
    /// A constant: its text, or the marker of a parameter it binds.
    fn literal(&mut self, v: &Literal) -> Result<String, String>;
    /// The column `column` as a comparison with `value` reads it.
    fn operand(&self, column: &str, value: &Literal) -> String {
        let _ = value;
        self.ident(column)
    }
    /// The condition of an empty `IN` list.
    fn never(&self) -> &'static str {
        "FALSE"
    }
    /// A table's (or a schema's) quoted path: its names quoted and joined with `.`.
    fn path(&self, names: &[String]) -> String {
        names.iter().map(|n| self.ident(n)).collect::<Vec<_>>().join(".")
    }
}

/// A predicate in M semantics as SQL: a SQL comparison with `NULL` excludes the row, which
/// matches M except for `<>`, where M keeps nulls.
pub fn predicate<D: Dialect + ?Sized>(d: &mut D, p: &Pred) -> Result<String, String> {
    Ok(match p {
        Pred::IsNull(c) => format!("{} IS NULL", d.ident(c)),
        Pred::NotNull(c) => format!("{} IS NOT NULL", d.ident(c)),
        Pred::And(v) => {
            let parts: Vec<String> = v.iter().map(|p| predicate(d, p)).collect::<Result<_, _>>()?;
            format!("({})", parts.join(" AND "))
        }
        Pred::In { column, values } => {
            let vs: Vec<String> = values.iter().map(|v| d.literal(v)).collect::<Result<_, _>>()?;
            match values.first() {
                None => d.never().to_string(),
                Some(first) => format!("{} IN ({})", d.operand(column, first), vs.join(", ")),
            }
        }
        Pred::Compare { column, op, value } => {
            let c = d.operand(column, value);
            let v = d.literal(value)?;
            match op {
                CmpOp::Eq => format!("{c} = {v}"),
                CmpOp::Ne => format!("({c} <> {v} OR {} IS NULL)", d.ident(column)),
                CmpOp::Lt => format!("{c} < {v}"),
                CmpOp::Le => format!("{c} <= {v}"),
                CmpOp::Gt => format!("{c} > {v}"),
                CmpOp::Ge => format!("{c} >= {v}"),
            }
        }
    })
}

/// ` WHERE a AND b …`, or nothing for no filter; `flatten` writes the top-level conjunctions'
/// parts in the list.
pub fn where_clause<D: Dialect + ?Sized>(
    d: &mut D,
    filter: &[Pred],
    flatten: bool,
) -> Result<String, String> {
    if filter.is_empty() {
        return Ok(String::new());
    }
    fn flat<'p>(p: &'p Pred, out: &mut Vec<&'p Pred>) {
        match p {
            Pred::And(v) => v.iter().for_each(|p| flat(p, out)),
            other => out.push(other),
        }
    }
    let mut atoms = Vec::new();
    if flatten {
        filter.iter().for_each(|p| flat(p, &mut atoms));
    } else {
        atoms.extend(filter);
    }
    let parts: Vec<String> = atoms
        .into_iter()
        .map(|p| predicate(d, p))
        .collect::<Result<_, _>>()?;
    Ok(format!(" WHERE {}", parts.join(" AND ")))
}

/// ` LEFT JOIN (SELECT key AS alias, …, column AS name, … FROM table [WHERE …]) AS
/// bicraft_join<i> ON left = alias …` of the `i`-th join, `from` being the joined table's quoted
/// name: the joined table's columns under their new names, its keys under names no other column
/// has, so no reference is ambiguous. `flatten` as in [`where_clause`].
pub fn left_join<D: Dialect + ?Sized>(
    d: &mut D,
    i: usize,
    j: &Join,
    from: &str,
    flatten: bool,
) -> Result<String, String> {
    let mut items: Vec<String> = j
        .keys
        .iter()
        .map(|k| format!("{} AS {}", d.ident(&k.right), d.ident(&k.alias)))
        .collect();
    items.extend(
        j.columns
            .iter()
            .map(|(c, n)| format!("{} AS {}", d.ident(c), d.ident(n))),
    );
    let filter = where_clause(d, &j.filter, flatten)?;
    let on: Vec<String> = j
        .keys
        .iter()
        .map(|k| format!("{} = {}", d.ident(&k.left), d.ident(&k.alias)))
        .collect();
    Ok(format!(
        " LEFT JOIN (SELECT {} FROM {from}{filter}) AS {} ON {}",
        items.join(", "),
        d.ident(&format!("bicraft_join{i}")),
        on.join(" AND ")
    ))
}

/// ` ORDER BY a ASC, b DESC …` with the dialect's words for each direction, or nothing.
pub fn order_by<D: Dialect + ?Sized>(d: &D, sort: &[SortKey], asc: &str, desc: &str) -> String {
    if sort.is_empty() {
        return String::new();
    }
    let keys: Vec<String> = sort
        .iter()
        .map(|k| format!("{} {}", d.ident(&k.column), if k.descending { desc } else { asc }))
        .collect();
    format!(" ORDER BY {}", keys.join(", "))
}

/// ` GROUP BY` the keys; without keys, ` HAVING <count> > 0`, so no rows give no row (as M's
/// `Table.Group`).
pub fn group_by<D: Dialect + ?Sized>(d: &D, keys: &[String], count: &str) -> String {
    if keys.is_empty() {
        format!(" HAVING {count} > 0")
    } else {
        let keys: Vec<String> = keys.iter().map(|k| d.ident(k)).collect();
        format!(" GROUP BY {}", keys.join(", "))
    }
}

/// `SELECT items FROM table [WHERE …] GROUP BY …` of a grouping (`count` alone when there are
/// no items).
pub fn grouped<D: Dialect + ?Sized>(
    d: &mut D,
    q: &RemoteQuery,
    keys: &[String],
    table: &str,
    mut items: Vec<String>,
    count: &str,
) -> Result<String, String> {
    if items.is_empty() {
        items.push(count.to_string());
    }
    let mut sql = format!("SELECT {} FROM {table}", items.join(", "));
    sql.push_str(&where_clause(d, &q.filter, true)?);
    sql.push_str(&group_by(d, keys, count));
    Ok(sql)
}

/// The column named `n`.
pub fn find_column<'c>(columns: &'c [RemoteColumn], n: &str) -> Result<&'c RemoteColumn, String> {
    columns
        .iter()
        .find(|c| c.name == n)
        .ok_or_else(|| format!("The column '{n}' of the table wasn't found."))
}

/// `SELECT … FROM table [LEFT JOIN …] [WHERE …] [ORDER BY …] [LIMIT n]` over `table` (a quoted
/// name) whose columns are `columns`; `joined` holds each joined table's quoted name and
/// columns, in the order of [`RemoteQuery::joins`]. A grouping is written by `grouped`, given
/// the grouping, the `FROM` text and every column (the joins' after the table's); sorts use the words `asc`
/// and `desc`.
pub fn select_limit<D: Dialect + ?Sized>(
    d: &mut D,
    q: &RemoteQuery,
    table: &str,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
    (asc, desc): (&str, &str),
    grouped: impl FnOnce(&mut D, &Grouping, &str, &[RemoteColumn]) -> Result<String, String>,
) -> Result<String, String> {
    if joined.len() != q.joins.len() {
        return Err("a joined table is missing".into());
    }
    let mut added: Vec<RemoteColumn> = Vec::new();
    let mut from = table.to_string();
    for (i, (j, (name, cols))) in q.joins.iter().zip(joined).enumerate() {
        for k in &j.keys {
            find_column(cols, &k.right)?;
        }
        for (c, n) in &j.columns {
            let mut col = find_column(cols, c)?.clone();
            col.name.clone_from(n);
            added.push(col);
        }
        from.push_str(&left_join(d, i, j, name, true)?);
    }
    let all: Vec<RemoteColumn> = columns.iter().chain(&added).cloned().collect();
    if let Some(g) = &q.group {
        return grouped(d, g, &from, &all);
    }
    let mut list: Vec<String> = match &q.columns {
        None => all.iter().map(|c| d.ident(&c.name)).collect(),
        Some(names) if names.is_empty() => all.iter().map(|c| d.ident(&c.name)).collect(),
        Some(names) => names
            .iter()
            .map(|n| find_column(&all, n).map(|c| d.ident(&c.name)))
            .collect::<Result<_, _>>()?,
    };
    if q.columns.as_ref().is_some_and(|c| !c.is_empty()) && !q.joins.is_empty() {
        list.extend(added.iter().map(|c| d.ident(&c.name)));
    }
    let mut sql = format!(
        "SELECT {} FROM {from}",
        if list.is_empty() {
            "*".to_string()
        } else {
            list.join(", ")
        }
    );
    sql.push_str(&where_clause(d, &q.filter, true)?);
    sql.push_str(&order_by(d, &q.sort, asc, desc));
    if let Some(n) = q.limit {
        sql.push_str(&format!(" LIMIT {n}"));
    }
    Ok(sql)
}

/// `SELECT … FROM path [LEFT JOIN …] [WHERE …] [GROUP BY … | LIMIT n]` of a statement API, whose
/// tables are named by their path ([`Dialect::path`]) and whose constants the dialect binds, in
/// the order of the text: the joins' first, then the filter's. A grouping's select list is
/// written by `group_list`; a join's filter is not flattened.
pub fn select_bound<D: Dialect + ?Sized>(
    d: &mut D,
    q: &RemoteQuery,
    group_list: impl FnOnce(&Grouping) -> Result<String, String>,
) -> Result<String, String> {
    // with joins and no column list, the table's own columns under an alias: a bare `*` would
    // also list the joins' keys and columns, which are written once after it
    let own = (q.group.is_none() && !q.joins.is_empty() && q.columns.as_ref().is_none_or(|c| c.is_empty()))
        .then(|| d.ident("bicraft_table"));
    let star = own.as_ref().map_or("*".to_string(), |a| format!("{a}.*"));
    let cols = match (&q.group, &q.columns) {
        (Some(g), _) => group_list(g)?,
        (None, None) => star,
        (None, Some(c)) if c.is_empty() => star,
        (None, Some(c)) => c.iter().map(|n| d.ident(n)).collect::<Vec<_>>().join(", "),
    };
    // a join's columns after the table's
    let added: Vec<String> = q
        .joins
        .iter()
        .flat_map(|j| j.columns.iter().map(|(_, n)| d.ident(n)))
        .collect();
    let cols = if q.group.is_none() && !added.is_empty() {
        format!("{cols}, {}", added.join(", "))
    } else {
        cols
    };
    let mut sql = format!("SELECT {cols} FROM {}", d.path(&q.table));
    if let Some(a) = &own {
        sql.push_str(&format!(" AS {a}"));
    }
    for (i, j) in q.joins.iter().enumerate() {
        let from = d.path(&j.table);
        sql.push_str(&left_join(d, i, j, &from, false)?);
    }
    sql.push_str(&where_clause(d, &q.filter, true)?);
    if let Some(g) = &q.group {
        sql.push_str(&group_by(d, &g.keys, "COUNT(*)"));
    } else if let Some(n) = q.limit {
        sql.push_str(&format!(" LIMIT {n}"));
    }
    Ok(sql)
}
