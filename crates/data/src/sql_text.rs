//! The SQL text the connectors share for a folded [`RemoteQuery`]: predicates in M semantics,
//! `WHERE`, `LEFT JOIN`, `ORDER BY` and `GROUP BY` clauses, the `UNION ALL` of a union's branches, and the whole `SELECT … [LIMIT n]`
//! of the dialects that end with `LIMIT` and of the statement APIs. Each connector supplies its [`Dialect`]: how it quotes
//! identifiers and writes (or binds) constants; its types, casts and aggregates stay in its
//! crate.
//!
//! Role: write sql

use crate::connect::{
    Branch, Change, CmpOp, Grouping, Join, JoinKind, JoinRule, Literal, Pred, RemoteColumn, RemoteQuery,
    RemoteType, SortKey, TypedColumns,
};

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
    /// Whether the text `operand`, under a binary collation, holds a character that is not printable
    /// ASCII; `None`: not written in this dialect ([`crate::connect::Source::folds_any_case`]).
    fn beyond_ascii(&self, operand: &str) -> Option<String> {
        let _ = operand;
        None
    }
    /// The constant `v` a condition compares `column` with: [`Dialect::literal`].
    fn compared(&mut self, column: &str, v: &Literal) -> Result<String, String> {
        let _ = column;
        self.literal(v)
    }
    /// Whether `operand`, `column` as the comparison reads it, equals `constant`.
    fn equal(&self, column: &str, operand: &str, constant: &str) -> String {
        let _ = column;
        format!("{operand} = {constant}")
    }
    /// `operand`, `column` as the comparison reads it, where the rows wanted are those of another value.
    fn unlike(&self, column: &str, operand: &str) -> String {
        let _ = column;
        operand.to_string()
    }
    /// Whether `operand`, `column` as a list reads it, is one of `constants` (one or more):
    /// `operand IN (…)`.
    fn one_of(&self, column: &str, operand: &str, constants: &[String]) -> String {
        let _ = column;
        format!("{operand} IN ({})", constants.join(", "))
    }
    /// `columns`: those the conditions, keys and sorts written next name, for a dialect that writes
    /// them by a column's type.
    fn scope(&mut self, columns: &[RemoteColumn]) {
        let _ = columns;
    }
    /// What `write` writes in this dialect where the columns in scope are `columns`, those of a table that a condition
    /// names within ([`Pred::Among`]); `None`: this dialect writes none.
    fn scoped(
        &mut self,
        columns: &[RemoteColumn],
        write: &mut dyn FnMut(&mut dyn Dialect) -> Result<String, String>,
    ) -> Option<Result<String, String>> {
        let _ = (columns, write);
        None
    }
    /// `comparison`, the order comparison `op` of `column` with a constant, as it keeps the rows
    /// M keeps: a dialect whose order puts a value that is no number after every number adds a
    /// condition.
    fn ordered(&self, column: &str, op: CmpOp, comparison: String) -> String {
        let _ = (column, op);
        comparison
    }
    /// Whether `column` is null for M, or not null.
    fn is_null(&self, column: &str, null: bool) -> String {
        format!(
            "{} IS {}",
            self.ident(column),
            if null { "NULL" } else { "NOT NULL" }
        )
    }
    /// What a group key of `column` is, for a dialect that holds values M reads as null.
    fn grouped_as(&self, column: &str) -> Option<String> {
        let _ = column;
        None
    }
    /// The value of `column` as M reads it, for a dialect that holds values M reads as null.
    fn read(&self, column: &str) -> String {
        self.ident(column)
    }
    /// `column` in the list of a `SELECT`, for a dialect that has to send some values otherwise.
    fn selected(&self, column: &str) -> String {
        self.ident(column)
    }
    /// Whether two values of the type `ty` are equal or both null, as M's keys match, written so
    /// that the source need not compare every pair of rows.
    fn same(&self, a: &str, b: &str, ty: RemoteType) -> String {
        let _ = ty;
        format!("({a} = {b} OR ({a} IS NULL AND {b} IS NULL))")
    }
    /// The sort by `column`, `word` being the dialect's words for its direction.
    fn sort_key(&self, column: &str, descending: bool, word: &str) -> String {
        let _ = descending;
        format!("{} {word}", self.ident(column))
    }
    /// The place of a row in `order` (an `ORDER BY`), from 1, as a whole number that may be taken from a smaller one.
    fn row_number(&self, order: &str) -> String {
        format!("ROW_NUMBER() OVER ({order})")
    }
    /// The decimal join key `key`, for a source that does not compare decimals of unlike scales:
    /// both sides are written so.
    fn decimal_key(&self, key: String) -> String {
        key
    }
    /// The join key `key` of the type `ty`, for a source that does not match what M finds equal, or matches more: two zeros,
    /// texts of unlike lengths.
    fn joined_key(&self, key: String, ty: RemoteType) -> String {
        let _ = ty;
        key
    }
    /// What follows `SELECT` in a statement cut to its first `limit` rows after `skip`: nothing, the
    /// cut being at its end ([`Dialect::cut`]).
    fn top(&self, limit: Option<u64>, skip: u64) -> String {
        let _ = (limit, skip);
        String::new()
    }
    /// The end of a statement cut to its first `limit` rows after `skip`, `sorted` when an `ORDER BY`
    /// is before it: ` LIMIT n OFFSET m`, or nothing.
    fn cut(&self, limit: Option<u64>, skip: u64, sorted: bool) -> String {
        let _ = sorted;
        match (limit, skip) {
            (None, 0) => String::new(),
            (Some(n), 0) => format!(" LIMIT {n}"),
            // (MySQL has no `OFFSET` without a `LIMIT`)
            (n, skip) => format!(" LIMIT {} OFFSET {skip}", n.unwrap_or(i64::MAX as u64)),
        }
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
        Pred::IsNull(c) => d.is_null(c, true),
        Pred::NotNull(c) => d.is_null(c, false),
        Pred::And(v) => {
            let parts: Vec<String> = v.iter().map(|p| predicate(d, p)).collect::<Result<_, _>>()?;
            format!("({})", parts.join(" AND "))
        }
        Pred::Or(v) => {
            let parts: Vec<String> = v.iter().map(|p| predicate(d, p)).collect::<Result<_, _>>()?;
            format!("({})", parts.join(" OR "))
        }
        Pred::In { column, values } => {
            let vs: Vec<String> = values
                .iter()
                .map(|v| d.compared(column, v))
                .collect::<Result<_, _>>()?;
            match values.first() {
                None => d.never().to_string(),
                Some(first) => d.one_of(column, &d.operand(column, first), &vs),
            }
        }
        Pred::Collated { collation, pred } => {
            // through `dyn`, so a nested one does not instantiate this function again
            let c: &mut dyn Dialect = &mut Collating { d, collation };
            predicate(c, pred)?
        }
        Pred::Not(p) => format!("CASE WHEN {} THEN 0 ELSE 1 END = 1", predicate(d, p)?),
        Pred::Columns { left, op, right } => {
            let (a, b) = (d.ident(left), d.ident(right));
            let held = format!("{} AND {}", d.is_null(left, false), d.is_null(right, false));
            let mut both = format!("{a} {} {b}", op.sql());
            if *op != CmpOp::Ne {
                // (what is no number is over none and equal to none, on either side)
                for c in [left, right] {
                    both = d.ordered(c, CmpOp::Gt, both);
                }
            }
            format!("({held} AND {both})")
        }
        Pred::Among {
            column,
            table,
            key,
            columns,
            filter,
        } => {
            // (each name inside is one of the table's own columns, so none is taken for one outside)
            let rows = d
                .scoped(columns, &mut |d| {
                    let mut kept = Vec::with_capacity(filter.len());
                    for p in filter {
                        kept.push(predicate(d, p)?);
                    }
                    let when = if kept.is_empty() { "" } else { " WHERE " };
                    let kept = kept.join(" AND ");
                    Ok(format!("SELECT {} FROM {table}{when}{kept}", d.ident(key)))
                })
                .ok_or("this source takes no condition on the rows of another table")??;
            format!("{} IN ({rows})", d.ident(column))
        }
        Pred::AnyCase {
            column,
            values,
            collation,
        } => {
            let any = Literal::Text(String::new());
            let text = match collation {
                Some(c) => d.collate(&d.ident(column), c),
                None => d.operand(column, &any),
            };
            let odd = d
                .beyond_ascii(&text)
                .ok_or("this source does not say whether a text is ASCII")?;
            if values.is_empty() {
                return Ok(odd);
            }
            // (one side in capitals and the other so written: the comparison is the collation's, binary)
            let upper = d.upper(&d.trim_end(&match collation {
                Some(_) => text,
                None => d.ident(column),
            }));
            let upper = match collation {
                Some(c) => d.collate(&upper, c),
                None => upper,
            };
            let listed: Vec<String> = values
                .iter()
                .map(|v| d.literal(&Literal::Text(v.to_ascii_uppercase())))
                .collect::<Result<_, _>>()?;
            format!("({upper} IN ({}) OR {odd})", listed.join(", "))
        }
        Pred::Compare { column, op, value } => {
            let c = d.operand(column, value);
            let v = d.compared(column, value)?;
            match op {
                CmpOp::Eq => d.equal(column, &c, &v),
                CmpOp::Ne => format!("({} <> {v} OR {} IS NULL)", d.unlike(column, &c), d.ident(column)),
                CmpOp::Lt => d.ordered(column, *op, format!("{c} < {v}")),
                CmpOp::Le => d.ordered(column, *op, format!("{c} <= {v}")),
                CmpOp::Gt => d.ordered(column, *op, format!("{c} > {v}")),
                CmpOp::Ge => d.ordered(column, *op, format!("{c} >= {v}")),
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
    fn beyond_ascii(&self, operand: &str) -> Option<String> {
        self.d.beyond_ascii(operand)
    }
    fn compared(&mut self, column: &str, v: &Literal) -> Result<String, String> {
        self.d.compared(column, v)
    }
    fn one_of(&self, column: &str, operand: &str, constants: &[String]) -> String {
        self.d.one_of(column, operand, constants)
    }
    fn equal(&self, column: &str, operand: &str, constant: &str) -> String {
        self.d.equal(column, operand, constant)
    }
    fn unlike(&self, column: &str, operand: &str) -> String {
        self.d.unlike(column, operand)
    }
    fn ordered(&self, column: &str, op: CmpOp, comparison: String) -> String {
        self.d.ordered(column, op, comparison)
    }
    fn is_null(&self, column: &str, null: bool) -> String {
        self.d.is_null(column, null)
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
    let (table, on) = joined_table(d, i, j, from, flatten, None, (&[], &[]))?;
    Ok(format!(" LEFT JOIN {table} ON {on}"))
}

/// The types of the key columns of a join, each side's.
type KeyTypes<'a> = &'a [(RemoteType, RemoteType)];

/// The table and the condition of [`left_join`], of a table cut to its first `limit` rows
/// ([`RemoteQuery::join_limits`]); `same` holds, for each key whose nulls match
/// ([`JoinRule::nulls`]), its index, the left key as M reads it and its type, and `types` those of the two sides of
/// each key, when they are known ([`Dialect::decimal_key`], [`Dialect::joined_key`]).
fn joined_table<D: Dialect + ?Sized>(
    d: &mut D,
    i: usize,
    j: &Join,
    from: &str,
    flatten: bool,
    limit: Option<u64>,
    (same, types): (&[(usize, String, RemoteType)], KeyTypes<'_>),
) -> Result<(String, String), String> {
    let whole = |ty: RemoteType| {
        use RemoteType::{Decimal, Int8, Int16, Int32, Int64};
        matches!(ty, Int8 | Int16 | Int32 | Int64 | Decimal)
    };
    let exact = |d: &D, at: usize, key: String, right_side: bool| match types.get(at) {
        // (a decimal beside another of an unlike scale, or a whole number)
        Some((l, r)) if whole(*l) && whole(*r) && [*l, *r].contains(&RemoteType::Decimal) => {
            d.decimal_key(key)
        }
        Some((l, r)) => d.joined_key(key, if right_side { *r } else { *l }),
        None => key,
    };
    let nulls = |at: usize| same.iter().find(|(k, ..)| *k == at);
    let mut items: Vec<String> = j
        .keys
        .iter()
        .enumerate()
        .map(|(at, k)| {
            let key = match nulls(at) {
                Some(_) => d.read(&k.right),
                None => key_operand(d, &k.right, k),
            };
            format!("{} AS {}", exact(d, at, key, true), d.ident(&k.alias))
        })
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
        .enumerate()
        .map(|(at, k)| match (nulls(at), k.collation) {
            (Some((_, left, ty)), _) => d.same(&exact(d, at, left.clone(), false), &d.ident(&k.alias), *ty),
            (None, Some(c)) => format!(
                "{} = {}",
                d.collate(&key_operand(d, &k.left, k), c),
                d.collate(&d.ident(&k.alias), c)
            ),
            (None, None) => format!(
                "{} = {}",
                exact(d, at, key_operand(d, &k.left, k), false),
                d.ident(&k.alias)
            ),
        })
        .collect();
    let table = format!(
        "(SELECT {} FROM {from}{filter}{}) AS {}",
        items.join(", "),
        limit.map_or(String::new(), |n| format!(" LIMIT {n}")),
        d.ident(&format!("bicraft_join{i}")),
    );
    Ok((table, on.join(" AND ")))
}

/// The columns the rows of `q` have, `columns` being those of its table and `joined` its joined
/// tables': what a query over them reads ([`RemoteQuery::rows`]).
pub fn output(
    q: &RemoteQuery,
    columns: &[RemoteColumn],
    joined: &[(String, Vec<RemoteColumn>)],
) -> Result<Vec<RemoteColumn>, String> {
    let mut all = columns.to_vec();
    for (j, (_, cols)) in q.joins.iter().zip(joined) {
        for (c, n) in &j.columns {
            let mut col = find_column(cols, c)?.clone();
            col.name.clone_from(n);
            all.push(col);
        }
    }
    let find = |n: &String| find_column(&all, n).cloned();
    if let Some(g) = &q.group {
        let mut out = g.keys.iter().map(find).collect::<Result<Vec<_>, _>>()?;
        out.extend(g.aggregates.iter().map(|a| RemoteColumn {
            name: a.name.clone(),
            ty: a.function.answer_type(&all, q.wide_sums),
            comparable: true,
            padded_text: false,
            binary_collation: None,
        }));
        return Ok(out);
    }
    match &q.columns {
        Some(names) if !names.is_empty() => {
            let added = q.joins.iter().flat_map(|j| j.columns.iter().map(|(_, n)| n));
            names.iter().chain(added).map(find).collect()
        }
        _ => Ok(all),
    }
}

/// The rows of the statement `sql`, whose columns are `columns`, as the table of a `FROM`, after
/// `change`, whose sort uses the words `words` (ascending, descending); and the columns it has.
pub fn rows<D: Dialect + ?Sized>(
    d: &mut D,
    sql: &str,
    columns: &[RemoteColumn],
    change: Option<&Change>,
    words: (&str, &str),
) -> Result<(String, Vec<RemoteColumn>), String> {
    d.scope(columns);
    let table = format!("({sql}) AS {}", d.ident("bicraft_rows"));
    let mut items: Vec<String> = Vec::with_capacity(columns.len());
    match change {
        None => Ok((table, columns.to_vec())),
        Some(Change::Unpivot {
            columns: of,
            attribute,
            value,
        }) => {
            let (names, at, name) = (
                d.ident("bicraft_names"),
                d.ident("bicraft_at"),
                d.ident("bicraft_name"),
            );
            let mut out: Vec<RemoteColumn> = columns
                .iter()
                .filter(|c| !of.contains(&c.name))
                .cloned()
                .collect();
            items.extend(out.iter().map(|c| d.ident(&c.name)));
            let mut listed = Vec::with_capacity(of.len());
            let mut cases = String::new();
            for (i, c) in of.iter().enumerate() {
                let text = d.literal(&Literal::Text(c.clone()))?;
                listed.push(format!("SELECT {i} AS {at}, {text} AS {name}"));
                cases.push_str(&format!(" WHEN {i} THEN {}", d.read(c)));
            }
            let first = of.first().ok_or("an unpivot names no column")?;
            let mut made = find_column(columns, first)?.clone();
            made.name.clone_from(value);
            let cases = format!("CASE {names}.{at}{cases} END");
            items.push(format!("{names}.{name} AS {}", d.ident(attribute)));
            items.push(format!("{cases} AS {}", d.ident(value)));
            out.push(RemoteColumn {
                name: attribute.clone(),
                ty: RemoteType::Text,
                comparable: false,
                padded_text: false,
                binary_collation: None,
            });
            out.push(made);
            let sql = format!(
                "(SELECT {} FROM {table} CROSS JOIN ({}) AS {names} WHERE {cases} IS NOT NULL) AS {}",
                items.join(", "),
                listed.join(" UNION ALL "),
                d.ident("bicraft_unpivot")
            );
            Ok((sql, out))
        }
        Some(Change::Replace { columns: of, to }) => {
            for c in columns {
                let id = d.ident(&c.name);
                items.push(match of.iter().find(|(n, _)| *n == c.name) {
                    None => id,
                    Some((_, when)) => {
                        let when = predicate(d, when)?;
                        let to = to.as_ref().map_or(Ok("NULL".into()), |v| d.literal(v))?;
                        format!("CASE WHEN {when} THEN {to} ELSE {id} END AS {id}")
                    }
                });
            }
            let sql = format!(
                "(SELECT {} FROM {table}) AS {}",
                items.join(", "),
                d.ident("bicraft_replaced")
            );
            Ok((sql, columns.to_vec()))
        }
        Some(Change::Fill {
            columns: of,
            up,
            sort,
        }) => {
            // the rows from a value on, up to the next one, have the same number of values before them
            let sort: Vec<SortKey> = sort
                .iter()
                .map(|k| SortKey {
                    column: k.column.clone(),
                    descending: k.descending != *up,
                })
                .collect();
            let order = order_by(d, &sort, words.0, words.1);
            let order = order.trim_start();
            let (mut inner, mut counts) = (Vec::with_capacity(columns.len()), Vec::with_capacity(of.len()));
            for c in columns {
                let id = d.ident(&c.name);
                inner.push(id.clone());
                items.push(match of.iter().position(|n| *n == c.name) {
                    None => id,
                    Some(at) => {
                        let (read, run) = (d.read(&c.name), d.ident(&format!("bicraft_run{at}")));
                        counts.push(format!(
                            "COUNT({read}) OVER ({order} ROWS UNBOUNDED PRECEDING) AS {run}"
                        ));
                        format!("FIRST_VALUE({read}) OVER (PARTITION BY {run} {order}) AS {id}")
                    }
                });
            }
            inner.extend(counts);
            let sql = format!(
                "(SELECT {} FROM (SELECT {} FROM {table}) AS {}) AS {}",
                items.join(", "),
                inner.join(", "),
                d.ident("bicraft_runs"),
                d.ident("bicraft_filled")
            );
            Ok((sql, columns.to_vec()))
        }
        Some(Change::Index {
            name,
            start,
            step,
            sort,
        }) => {
            items.extend(columns.iter().map(|c| d.ident(&c.name)));
            let order = order_by(d, sort, words.0, words.1);
            let at = d.row_number(order.trim_start());
            // (no order is left to the rows read: the query around them has it)
            items.push(format!("{start} + {step} * ({at} - 1) AS {}", d.ident(name)));
            let sql = format!(
                "(SELECT {} FROM {table}) AS {}",
                items.join(", "),
                d.ident("bicraft_indexed")
            );
            let mut out = columns.to_vec();
            out.push(RemoteColumn {
                name: name.clone(),
                ty: RemoteType::Int64,
                comparable: true,
                padded_text: false,
                binary_collation: None,
            });
            Ok((sql, out))
        }
        Some(Change::ReplaceText {
            columns: of,
            from,
            to,
        }) => {
            let from = d.literal(&Literal::Text(from.clone()))?;
            let to = d.literal(&Literal::Text(to.clone()))?;
            for c in columns {
                let id = d.ident(&c.name);
                items.push(if of.contains(&c.name) {
                    format!("REPLACE({id}, {from}, {to}) AS {id}")
                } else {
                    id
                });
            }
            let sql = format!(
                "(SELECT {} FROM {table}) AS {}",
                items.join(", "),
                d.ident("bicraft_replaced")
            );
            Ok((sql, columns.to_vec()))
        }
    }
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

/// ` ORDER BY a ASC, b DESC …` with the dialect's words for each direction, or nothing. A key that
/// others follow is read as M reads it ([`Dialect::read`]): the rows it is null for are ordered by
/// those, whichever null the source holds.
pub fn order_by<D: Dialect + ?Sized>(d: &D, sort: &[SortKey], asc: &str, desc: &str) -> String {
    if sort.is_empty() {
        return String::new();
    }
    let keys: Vec<String> = sort
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let word = if k.descending { desc } else { asc };
            let read = d.read(&k.column);
            if i.saturating_add(1) < sort.len() && read != d.ident(&k.column) {
                format!("{read} {word}")
            } else {
                d.sort_key(&k.column, k.descending, word)
            }
        })
        .collect();
    format!(" ORDER BY {}", keys.join(", "))
}

/// The column `c` as a group key or a text list compares it: under its
/// [`RemoteColumn::binary_collation`] when it has one, else its identifier.
pub fn key<D: Dialect + ?Sized>(d: &D, c: &RemoteColumn) -> String {
    match c.binary_collation {
        Some(collation) => d.collate(&d.ident(&c.name), collation),
        None => d.grouped_as(&c.name).unwrap_or_else(|| d.ident(&c.name)),
    }
}

/// The select-list item of the group key `c`: [`key`], named after the column.
pub fn key_item<D: Dialect + ?Sized>(d: &D, c: &RemoteColumn) -> String {
    if c.binary_collation.is_some() || d.grouped_as(&c.name).is_some() {
        format!("{} AS {}", key(d, c), d.ident(&c.name))
    } else {
        d.ident(&c.name)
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
    if q.having.is_empty() && q.sort.is_empty() && q.limit.is_none() && q.skip == 0 {
        return Ok(groups);
    }
    let items: Vec<String> = g
        .keys
        .iter()
        .chain(g.aggregates.iter().map(|a| &a.name))
        .map(|n| d.ident(n))
        .collect();
    Ok(format!(
        "SELECT {}{} FROM ({groups}) AS {}{}{}{}",
        d.top(q.limit, q.skip),
        items.join(", "),
        d.ident("bicraft_groups"),
        where_clause(d, &q.having, true)?,
        order_by(d, &q.sort, asc, desc),
        d.cut(q.limit, q.skip, !q.sort.is_empty()),
    ))
}

/// The columns of the groups of `g` over rows of `columns`, under their names: a key as it is, an aggregate of a
/// column of its type (a sum of doubles may be no number too).
fn groups_columns(g: &Grouping, columns: &[RemoteColumn]) -> Vec<RemoteColumn> {
    let keys = g.keys.iter();
    keys.filter_map(|k| columns.iter().find(|c| c.name == *k).cloned())
        .chain(g.aggregates.iter().map(|a| RemoteColumn {
            name: a.name.clone(),
            ty: a.function.column_type(columns),
            comparable: true,
            padded_text: false,
            binary_collation: None,
        }))
        .collect()
}

/// The names of the doubles among `columns`, those a source may hold `NaN` in.
pub fn doubles(columns: &[RemoteColumn]) -> Vec<String> {
    let double = columns.iter().filter(|c| c.ty == RemoteType::Double);
    double.map(|c| c.name.clone()).collect()
}

/// `comparison`, the order comparison `op`, of a source that puts `NaN` over every number, where M has it over none:
/// with `number`, the condition that the column is one.
pub fn over_numbers(op: CmpOp, comparison: String, number: impl FnOnce() -> String) -> String {
    match op {
        CmpOp::Gt | CmpOp::Ge => format!("({comparison} AND {})", number()),
        _ => comparison,
    }
}

/// The double `operand` with one zero: what Spark and Hive read where a comparison with 0 skips the parts of a file whose
/// only zero is `-0.0` (and Hive's optimiser takes `x + 0` for `x`).
pub fn one_zero(operand: &str) -> String {
    format!("CASE WHEN ABS({operand}) = 0 THEN CAST(0 AS DOUBLE) ELSE {operand} END")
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
    let plain = JoinRule::default();
    // the rows some row of a joined table matches, or none does
    let mut matched: Vec<String> = Vec::new();
    for (i, (j, (name, cols))) in q.joins.iter().zip(joined).enumerate() {
        let rule = q.join_rules.iter().find(|(at, _)| *at == i);
        let rule = rule.map_or(&plain, |(_, r)| r);
        let mut same = Vec::with_capacity(rule.nulls.len());
        if !rule.nulls.is_empty() {
            let left: Vec<RemoteColumn> = columns.iter().chain(&added).cloned().collect();
            d.scope(&left);
            for at in &rule.nulls {
                let k = j.keys.get(*at).ok_or("a join names a key it does not have")?;
                same.push((*at, d.read(&k.left), find_column(&left, &k.left)?.ty));
            }
        }
        let mut types = Vec::with_capacity(j.keys.len());
        for k in &j.keys {
            let right = find_column(cols, &k.right)?.ty;
            let left = columns.iter().chain(&added).find(|c| c.name == k.left);
            types.push((left.map_or(RemoteType::Any, |c| c.ty), right));
        }
        for (c, n) in &j.columns {
            let mut col = find_column(cols, c)?.clone();
            col.name.clone_from(n);
            added.push(col);
        }
        let limit = q.join_limits.iter().find(|(at, _)| *at == i).map(|(_, n)| *n);
        d.scope(cols);
        let (table, on) = joined_table(d, i, j, name, true, limit, (&same, &types))?;
        let word = match rule.kind {
            JoinKind::Left => "LEFT",
            JoinKind::Inner => "INNER",
            JoinKind::Right => "RIGHT",
            JoinKind::Full => "FULL",
            JoinKind::RightAnti => {
                if rule.nulls.is_empty() {
                    // (beside a row that none matches, the columns before are null: they equal nothing)
                    matched.push(format!("CASE WHEN {on} THEN 0 ELSE 1 END = 1"));
                } else {
                    // (two nulls match, so a column tells which of them a row gave)
                    let held: Vec<String> = columns.iter().chain(&added).map(|c| d.ident(&c.name)).collect();
                    let own = held.len().saturating_sub(j.columns.len());
                    let held = held.get(..own).unwrap_or_default().join(", ");
                    let (row, before) = (d.ident("bicraft_row"), d.ident("bicraft_before"));
                    from = format!("(SELECT {held}, 1 AS {row} FROM {from}) AS {before}");
                    matched.push(format!("{row} IS NULL"));
                }
                "RIGHT"
            }
            JoinKind::Anti | JoinKind::Semi => {
                let not = if rule.kind == JoinKind::Anti { "NOT " } else { "" };
                matched.push(format!("{not}EXISTS (SELECT 1 FROM {table} WHERE {on})"));
                continue;
            }
        };
        from.push_str(&format!(" {word} JOIN {table} ON {on}"));
    }
    let filtered = |d: &mut D| -> Result<String, String> {
        let mut text = where_clause(d, &q.filter, true)?;
        for m in &matched {
            text.push_str(if text.is_empty() { " WHERE " } else { " AND " });
            text.push_str(m);
        }
        Ok(text)
    };
    let all: Vec<RemoteColumn> = columns.iter().chain(&added).cloned().collect();
    d.scope(&all);
    if let Some(g) = &q.group {
        if !matched.is_empty() {
            return Err("a grouping reads the rows of an anti join as a table".into());
        }
        let groups = grouped(d, g, &from, &all)?;
        d.scope(&groups_columns(g, &all));
        return of_groups(d, q, g, groups, (asc, desc));
    }
    let mut list: Vec<String> = match &q.columns {
        None => all.iter().map(|c| d.selected(&c.name)).collect(),
        Some(names) if names.is_empty() => all.iter().map(|c| d.selected(&c.name)).collect(),
        Some(names) => names
            .iter()
            .map(|n| find_column(&all, n).map(|c| d.selected(&c.name)))
            .collect::<Result<_, _>>()?,
    };
    if q.columns.as_ref().is_some_and(|c| !c.is_empty()) && !q.joins.is_empty() {
        list.extend(added.iter().map(|c| d.selected(&c.name)));
    }
    let mut sql = format!(
        "SELECT {}{} FROM {from}",
        d.top(q.limit, q.skip),
        if list.is_empty() {
            "*".to_string()
        } else {
            list.join(", ")
        }
    );
    sql.push_str(&filtered(d)?);
    sql.push_str(&order_by(d, &q.sort, asc, desc));
    sql.push_str(&d.cut(q.limit, q.skip, !q.sort.is_empty()));
    Ok(sql)
}

/// `SELECT … FROM path [LEFT JOIN …] [WHERE …] [GROUP BY … | LIMIT n]` of a statement API, whose
/// tables are named by their path ([`Dialect::path`]) and whose constants the dialect binds, in
/// the order of the text: the select list's first (a grouping's, written by `group_list`, which
/// may bind the texts of its row expressions), then the joins', then the filter's, then those of the
/// conditions on the groups ([`RemoteQuery::having`]). A join's filter is not flattened. A grouping's keys
/// are among `columns`' ([`group_by`]), which are in scope of the conditions on them ([`Dialect::scope`]).
pub fn select_bound<D: Dialect + ?Sized>(
    d: &mut D,
    q: &RemoteQuery,
    columns: &TypedColumns,
    group_list: impl FnOnce(&mut D, &Grouping) -> Result<String, String>,
) -> Result<String, String> {
    // with joins and no column list, the table's own columns under an alias: a bare `*` would
    // also list the joins' keys and columns, which are written once after it
    let own = (q.group.is_none() && !q.joins.is_empty() && q.columns.as_ref().is_none_or(|c| c.is_empty()))
        .then(|| d.ident("bicraft_table"));
    let star = own.as_ref().map_or("*".to_string(), |a| format!("{a}.*"));
    d.scope(&columns.rows);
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
        d.scope(&columns.table);
        union_all(d, &q.union, &names, true)?
    };
    let mut sql = format!("SELECT {cols} FROM {from}");
    if let Some(a) = &own {
        sql.push_str(&format!(" AS {a}"));
    }
    for (i, j) in q.joins.iter().enumerate() {
        let from = d.path(&j.table);
        d.scope(columns.joined.get(i).map_or(&[], Vec::as_slice));
        sql.push_str(&left_join(d, i, j, &from, false)?);
    }
    d.scope(&columns.rows);
    sql.push_str(&where_clause(d, &q.filter, true)?);
    if let Some(g) = &q.group {
        sql.push_str(&group_by(d, &g.keys, &columns.rows, "COUNT(*)"));
        d.scope(&groups_columns(g, &columns.rows));
        return of_groups(d, q, g, sql, ("ASC NULLS FIRST", "DESC NULLS LAST"));
    } else if let Some(n) = q.limit {
        sql.push_str(&format!(" LIMIT {n}"));
    }
    Ok(sql)
}
