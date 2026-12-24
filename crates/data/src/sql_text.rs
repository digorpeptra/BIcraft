//! The SQL text the connectors share for a folded [`RemoteQuery`]: predicates in M semantics,
//! `WHERE`, `LEFT JOIN`, `ORDER BY` and `GROUP BY` clauses, the `UNION ALL` of a union's branches, and the whole `SELECT … [LIMIT n]`
//! of the dialects that end with `LIMIT` and of the statement APIs. Each connector supplies its [`Dialect`]: how it quotes
//! identifiers and writes (or binds) constants; its types, casts and aggregates stay in its
//! crate.
//!
//! Role: write sql

use crate::connect::{Branch, CmpOp, Grouping, Join, Literal, Pred, RemoteColumn, RemoteQuery, SortKey};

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
    /// `operand` under the explicit collation `collation` (`operand COLLATE collation`).
    fn collate(&self, operand: &str, collation: &str) -> String {
        format!("{operand} COLLATE {collation}")
    }
    /// The condition of an empty `IN` list.
    fn never(&self) -> &'static str {
        "FALSE"
    }
    /// `operand` upper-cased ([`crate::connect::UpperKey`]): `UPPER(operand)`.
    fn upper(&self, operand: &str) -> String {
        format!("UPPER({operand})")
    }
    /// `operand` without its trailing spaces: `RTRIM(operand)`.
    fn trim_end(&self, operand: &str) -> String {
        format!("RTRIM({operand})")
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
        Pred::Or(v) => {
            let parts: Vec<String> = v.iter().map(|p| predicate(d, p)).collect::<Result<_, _>>()?;
            format!("({})", parts.join(" OR "))
        }
        Pred::In { column, values } => {
            let vs: Vec<String> = values.iter().map(|v| d.literal(v)).collect::<Result<_, _>>()?;
            match values.first() {
                None => d.never().to_string(),
                Some(first) => format!("{} IN ({})", d.operand(column, first), vs.join(", ")),
            }
        }
        Pred::Collated { collation, pred } => {
            // through `dyn`, so a nested one does not instantiate this function again
            let c: &mut dyn Dialect = &mut Collating { d, collation };
            predicate(c, pred)?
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

/// A dialect whose comparisons read their column under the explicit collation `collation`
/// ([`Pred::Collated`]).
struct Collating<'d, D: ?Sized> {
    d: &'d mut D,
    collation: &'static str,
}

impl<D: Dialect + ?Sized> Dialect for Collating<'_, D> {
    fn ident(&self, name: &str) -> String {
        self.d.ident(name)
    }
    fn literal(&mut self, v: &Literal) -> Result<String, String> {
        self.d.literal(v)
    }
    fn operand(&self, column: &str, _value: &Literal) -> String {
        self.d.collate(&self.d.ident(column), self.collation)
    }
    fn collate(&self, operand: &str, collation: &str) -> String {
        self.d.collate(operand, collation)
    }
    fn never(&self) -> &'static str {
        self.d.never()
    }
    fn upper(&self, operand: &str) -> String {
        self.d.upper(operand)
    }
    fn trim_end(&self, operand: &str) -> String {
        self.d.trim_end(operand)
    }
    fn path(&self, names: &[String]) -> String {
        self.d.path(names)
    }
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
/// bicraft_join<i> ON left = alias …` of the `i`-th join (a key with a collation compared as
/// `left COLLATE c = alias COLLATE c`, [`crate::connect::JoinKey::collation`]), `from` being
/// the joined table's quoted name: the joined table's columns under their new names, its keys
/// under names no other column has, so no reference is ambiguous. An upper-cased key
/// ([`crate::connect::JoinKey::upper`]) is `UPPER([RTRIM(]column[ COLLATE c][)])` on both sides,
/// the right one selected so under its alias. `flatten` as in [`where_clause`].
pub fn left_join<D: Dialect + ?Sized>(
    d: &mut D,
    i: usize,
    j: &Join,
    from: &str,
    flatten: bool,
) -> Result<String, String> {
    limited_join(d, i, j, from, flatten, None)
}

/// [`left_join`] of a table cut to its first `limit` rows ([`RemoteQuery::join_limits`]).
fn limited_join<D: Dialect + ?Sized>(
    d: &mut D,
    i: usize,
    j: &Join,
    from: &str,
    flatten: bool,
    limit: Option<u64>,
) -> Result<String, String> {
    let mut items: Vec<String> = j
        .keys
        .iter()
        .map(|k| format!("{} AS {}", key_operand(d, &k.right, k), d.ident(&k.alias)))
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
        .map(|k| match k.collation {
            Some(c) => format!(
                "{} = {}",
                d.collate(&key_operand(d, &k.left, k), c),
                d.collate(&d.ident(&k.alias), c)
            ),
            None => format!("{} = {}", key_operand(d, &k.left, k), d.ident(&k.alias)),
        })
        .collect();
    Ok(format!(
        " LEFT JOIN (SELECT {} FROM {from}{filter}{}) AS {} ON {}",
        items.join(", "),
        limit.map_or(String::new(), |n| format!(" LIMIT {n}")),
        d.ident(&format!("bicraft_join{i}")),
        on.join(" AND ")
    ))
}

/// The column `name` as key `k` compares it: its identifier, or, upper-cased, the dialect's
/// `UPPER` of it (of its `RTRIM` with [`crate::connect::UpperKey::trim_end`]), read under the
/// key's collation when it has one, so the source's case mapping is that collation's.
fn key_operand<D: Dialect + ?Sized>(d: &D, name: &str, k: &crate::connect::JoinKey) -> String {
    let Some(u) = k.upper else {
        return d.ident(name);
    };
    let column = match k.collation {
        Some(c) => d.collate(&d.ident(name), c),
        None => d.ident(name),
    };
    d.upper(&if u.trim_end { d.trim_end(&column) } else { column })
}

/// `(SELECT c, … FROM t1 [WHERE …] UNION ALL SELECT c, … FROM t2 [WHERE …] …) AS
/// bicraft_union` of a [`RemoteQuery::union`], `names` holding each branch's table as the
/// statement names it (quoted), its constants in the order of the text; `flatten` as in
/// [`where_clause`].
pub fn union_all<D: Dialect + ?Sized>(
    d: &mut D,
    branches: &[Branch],
    names: &[String],
    flatten: bool,
) -> Result<String, String> {
    if branches.len() < 2 || names.len() != branches.len() {
        return Err("a union needs two tables or more, each named".into());
    }
    let mut parts = Vec::with_capacity(branches.len());
    for (b, table) in branches.iter().zip(names) {
        if b.columns.is_empty() {
            return Err("a union's table returns no column".into());
        }
        let cols: Vec<String> = b.columns.iter().map(|c| d.ident(c)).collect();
        let filter = where_clause(d, &b.filter, flatten)?;
        parts.push(format!("SELECT {} FROM {table}{filter}", cols.join(", ")));
    }
    Ok(format!(
        "({}) AS {}",
        parts.join(" UNION ALL "),
        d.ident("bicraft_union")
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

/// The column `c` as a group key or a text list compares it: under its
/// [`RemoteColumn::binary_collation`] when it has one, else its identifier.
pub fn key<D: Dialect + ?Sized>(d: &D, c: &RemoteColumn) -> String {
    match c.binary_collation {
        Some(collation) => d.collate(&d.ident(&c.name), collation),
        None => d.ident(&c.name),
    }
}

/// The select-list item of the group key `c`: [`key`], named after the column.
pub fn key_item<D: Dialect + ?Sized>(d: &D, c: &RemoteColumn) -> String {
    match c.binary_collation {
        Some(_) => format!("{} AS {}", key(d, c), d.ident(&c.name)),
        None => d.ident(&c.name),
    }
}

/// ` GROUP BY` the keys, each as [`key`] writes it (`columns` holds them; one it does not is
/// its identifier); without keys, ` HAVING <count> > 0`, so no rows give no row (as M's
/// `Table.Group`).
pub fn group_by<D: Dialect + ?Sized>(
    d: &D,
    keys: &[String],
    columns: &[RemoteColumn],
    count: &str,
) -> String {
    if keys.is_empty() {
        format!(" HAVING {count} > 0")
    } else {
        let keys: Vec<String> = keys
            .iter()
            .map(|k| match columns.iter().find(|c| c.name == *k) {
                Some(c) => key(d, c),
                None => d.ident(k),
            })
            .collect();
        format!(" GROUP BY {}", keys.join(", "))
    }
}

/// `SELECT items FROM table [WHERE …] GROUP BY …` of a grouping (`count` alone when there are
/// no items), its keys among `columns`.
pub fn grouped<D: Dialect + ?Sized>(
    d: &mut D,
    q: &RemoteQuery,
    keys: &[String],
    columns: &[RemoteColumn],
    table: &str,
    mut items: Vec<String>,
    count: &str,
) -> Result<String, String> {
    if items.is_empty() {
        items.push(count.to_string());
    }
    let mut sql = format!("SELECT {} FROM {table}", items.join(", "));
    sql.push_str(&where_clause(d, &q.filter, true)?);
    sql.push_str(&group_by(d, keys, columns, count));
    Ok(sql)
}

/// `SELECT … FROM (groups) AS bicraft_groups [WHERE …] [ORDER BY …] [LIMIT n]`: the statement
/// `groups` of the grouping `g` with the conditions, the sort and the limit `q` puts on its groups
/// ([`RemoteQuery::having`]); `groups` itself without any.
fn of_groups<D: Dialect + ?Sized>(
    d: &mut D,
    q: &RemoteQuery,
    g: &Grouping,
    groups: String,
    (asc, desc): (&str, &str),
) -> Result<String, String> {
    if q.having.is_empty() && q.sort.is_empty() && q.limit.is_none() {
        return Ok(groups);
    }
    let items: Vec<String> = g
        .keys
        .iter()
        .chain(g.aggregates.iter().map(|a| &a.name))
        .map(|n| d.ident(n))
        .collect();
    Ok(format!(
        "SELECT {} FROM ({groups}) AS {}{}{}{}",
        items.join(", "),
        d.ident("bicraft_groups"),
        where_clause(d, &q.having, true)?,
        order_by(d, &q.sort, asc, desc),
        q.limit.map_or(String::new(), |n| format!(" LIMIT {n}")),
    ))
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
/// the grouping, the `FROM` text and every column (the joins' after the table's), the conditions,
/// sort and limit on its groups around it ([`RemoteQuery::having`]); sorts use the words `asc`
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
        let limit = q.join_limits.iter().find(|(at, _)| *at == i).map(|(_, n)| *n);
        from.push_str(&limited_join(d, i, j, name, true, limit)?);
    }
    let all: Vec<RemoteColumn> = columns.iter().chain(&added).cloned().collect();
    if let Some(g) = &q.group {
        let groups = grouped(d, g, &from, &all)?;
        return of_groups(d, q, g, groups, (asc, desc));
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
/// the order of the text: the select list's first (a grouping's, written by `group_list`, which
/// may bind the texts of its row expressions), then the joins', then the filter's. A join's
/// filter is not flattened. A grouping's keys are among `columns` ([`group_by`]).
pub fn select_bound<D: Dialect + ?Sized>(
    d: &mut D,
    q: &RemoteQuery,
    columns: &[RemoteColumn],
    group_list: impl FnOnce(&mut D, &Grouping) -> Result<String, String>,
) -> Result<String, String> {
    // with joins and no column list, the table's own columns under an alias: a bare `*` would
    // also list the joins' keys and columns, which are written once after it
    let own = (q.group.is_none() && !q.joins.is_empty() && q.columns.as_ref().is_none_or(|c| c.is_empty()))
        .then(|| d.ident("bicraft_table"));
    let star = own.as_ref().map_or("*".to_string(), |a| format!("{a}.*"));
    let cols = match (&q.group, &q.columns) {
        (Some(g), _) => group_list(d, g)?,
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
    let from = if q.union.is_empty() {
        d.path(&q.table)
    } else {
        let names: Vec<String> = q.union.iter().map(|b| d.path(&b.table)).collect();
        union_all(d, &q.union, &names, true)?
    };
    let mut sql = format!("SELECT {cols} FROM {from}");
    if let Some(a) = &own {
        sql.push_str(&format!(" AS {a}"));
    }
    for (i, j) in q.joins.iter().enumerate() {
        let from = d.path(&j.table);
        sql.push_str(&left_join(d, i, j, &from, false)?);
    }
    sql.push_str(&where_clause(d, &q.filter, true)?);
    if let Some(g) = &q.group {
        sql.push_str(&group_by(d, &g.keys, columns, "COUNT(*)"));
    } else if let Some(n) = q.limit {
        sql.push_str(&format!(" LIMIT {n}"));
    }
    Ok(sql)
}
