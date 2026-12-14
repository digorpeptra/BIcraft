//! Saved queries: their rows in the system table `MSysQueries`, grouped by query, the SQL rebuilt
//! from them, and the run of simple select queries over the database's tables
//! (`docs/formats/access.md`, *Saved queries*).
//!
//! Role: evaluate access query
//!
//! A query runs when it reads one table, or two joined on equal columns (inner, left or right),
//! with a list of columns (aliases kept), a `WHERE` condition of [`crate::sql`]'s subset,
//! `ORDER BY`, `DISTINCT` and `TOP n`. Any other query is refused with what is not run and, when
//! it is a select query, its rebuilt SQL.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use crate::sql::{self, Expr, Val};
use crate::{
    Column, ColumnType, Database, Error, Object, ObjectKind, Result, Table, Value, catalog, malformed, row,
    tdef,
};

const ATTR_TYPE: i64 = 1;
const ATTR_PARAMETER: i64 = 2;
const ATTR_FLAG: i64 = 3;
const ATTR_REMOTE: i64 = 4;
const ATTR_TABLE: i64 = 5;
const ATTR_COLUMN: i64 = 6;
const ATTR_JOIN: i64 = 7;
const ATTR_WHERE: i64 = 8;
const ATTR_GROUP_BY: i64 = 9;
const ATTR_HAVING: i64 = 10;
const ATTR_ORDER_BY: i64 = 11;

/// The select options (`Flag` of the attribute 3 row).
const OPT_ALL_FIELDS: i64 = 0x01;
const OPT_DISTINCT: i64 = 0x02;
const OPT_DISTINCT_ROW: i64 = 0x08;
const OPT_TOP: i64 = 0x10;
const OPT_PERCENT: i64 = 0x20;

/// The type of a select query (its `Flag` in an attribute 1 row; select queries have none).
const TYPE_SELECT: i64 = 1;
/// How deep a query may read other queries.
const MAX_NESTING: usize = 8;

/// A row of `MSysQueries`.
struct Row {
    attribute: i64,
    expression: Option<String>,
    flag: i64,
    name1: Option<String>,
    name2: Option<String>,
    order: Vec<u8>,
}

/// A join of two of the query's tables (by alias, or name without one).
struct Join {
    left: String,
    right: String,
    kind: i64,
    on: String,
}

/// A saved query's definition, from its rows.
#[derive(Default)]
struct Def {
    kind: Option<i64>,
    options: i64,
    top: Option<String>,
    parameters: Vec<String>,
    remote: bool,
    /// Name and alias.
    tables: Vec<(String, Option<String>)>,
    /// Expression and alias.
    columns: Vec<(String, Option<String>)>,
    joins: Vec<Join>,
    condition: Option<String>,
    group_by: Vec<String>,
    having: Option<String>,
    /// Expression and whether it is descending.
    order_by: Vec<(String, bool)>,
}

fn int(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Byte(b) => Some(i64::from(*b)),
        Value::Int16(i) => Some(i64::from(*i)),
        Value::Int32(i) => Some(i64::from(*i)),
        _ => None,
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::Text(t) => Some(t.clone()),
        _ => None,
    }
}

/// The rows of `MSysQueries` of the query `id`, in attribute order, then in each attribute the
/// `Order` column's.
fn rows_of(db: &Database<'_>, id: i64) -> Result<Vec<Row>> {
    let Some(page) = catalog::system_table(&db.pages, &db.caps, "MSysQueries")? else {
        return malformed("the database lists saved queries but has no MSysQueries table");
    };
    let def = tdef::read(&db.pages, page)?;
    let find = |name: &str| def.columns.iter().position(|c| c.name.eq_ignore_ascii_case(name));
    let names = [
        "Attribute",
        "Expression",
        "Flag",
        "Name1",
        "Name2",
        "ObjectId",
        "Order",
    ];
    let which: Option<Vec<usize>> = names.iter().map(|n| find(n)).collect();
    let Some(which) = which else {
        return malformed("the table MSysQueries lacks one of its columns");
    };
    let mut out: Vec<Row> = row::rows(&db.pages, &def, &which, &db.caps)?
        .into_iter()
        .filter(|r| int(r.get(5)) == Some(id))
        .map(|r| Row {
            attribute: int(r.first()).unwrap_or(-1),
            expression: text(r.get(1)),
            flag: int(r.get(2)).unwrap_or_default(),
            name1: text(r.get(3)),
            name2: text(r.get(4)),
            order: match r.get(6) {
                Some(Value::Binary(b)) => b.clone(),
                _ => Vec::new(),
            },
        })
        .collect();
    out.sort_by(|a, b| a.attribute.cmp(&b.attribute).then_with(|| a.order.cmp(&b.order)));
    Ok(out)
}

fn definition(rows: Vec<Row>) -> Def {
    let mut d = Def::default();
    for r in rows {
        let expr = r.expression.unwrap_or_default();
        match r.attribute {
            ATTR_TYPE => d.kind = Some(r.flag),
            ATTR_PARAMETER => d.parameters.push(r.name1.unwrap_or_default()),
            ATTR_FLAG => {
                d.options = r.flag;
                d.top = r.name1;
            }
            ATTR_REMOTE => d.remote = true,
            ATTR_TABLE => d.tables.push((r.name1.unwrap_or_default(), r.name2)),
            ATTR_COLUMN => d.columns.push((expr, r.name1)),
            ATTR_JOIN => d.joins.push(Join {
                left: r.name1.unwrap_or_default(),
                right: r.name2.unwrap_or_default(),
                kind: r.flag,
                on: expr,
            }),
            ATTR_WHERE => d.condition = Some(expr),
            ATTR_GROUP_BY => d.group_by.push(expr),
            ATTR_HAVING => d.having = Some(expr),
            ATTR_ORDER_BY => {
                let desc = r.name1.is_some_and(|n| n.eq_ignore_ascii_case("D"));
                d.order_by.push((expr, desc));
            }
            _ => {}
        }
    }
    d
}

/// A name as SQL writes it: in brackets unless it is a plain word.
fn name(n: &str) -> String {
    let plain = n.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if plain { n.to_string() } else { format!("[{n}]") }
}

fn aliased(what: String, alias: &Option<String>) -> String {
    match alias {
        Some(a) => format!("{what} AS {}", name(a)),
        None => what,
    }
}

fn join_kind(kind: i64) -> Option<&'static str> {
    match kind {
        1 => Some("INNER"),
        2 => Some("LEFT"),
        3 => Some("RIGHT"),
        _ => None,
    }
}

/// The query's SQL, rebuilt from its rows; the error says why it is not.
fn sql(d: &Def) -> std::result::Result<String, String> {
    match d.kind {
        None | Some(TYPE_SELECT) => {}
        Some(k) => {
            let what = match k {
                2 => "a make-table query",
                3 => "an append query",
                4 => "an update query",
                5 => "a delete query",
                6 => "a crosstab query",
                7 => "a data-definition query",
                8 => "a pass-through query",
                9 => "a union query",
                _ => "a query of an unknown type",
            };
            return Err(format!("it is {what}"));
        }
    }
    if !d.parameters.is_empty() {
        let names: Vec<String> = d.parameters.iter().map(|p| format!("`{p}`")).collect();
        return Err(format!("it takes parameters ({})", names.join(", ")));
    }
    if d.remote {
        return Err("it reads another database".into());
    }
    let mut s = String::from("SELECT ");
    if d.options & OPT_DISTINCT != 0 {
        s.push_str("DISTINCT ");
    } else if d.options & OPT_DISTINCT_ROW != 0 {
        s.push_str("DISTINCTROW ");
    }
    if d.options & OPT_TOP != 0 {
        s.push_str(&format!("TOP {} ", d.top.as_deref().unwrap_or_default()));
        if d.options & OPT_PERCENT != 0 {
            s.push_str("PERCENT ");
        }
    }
    let mut columns: Vec<String> = Vec::new();
    if d.options & OPT_ALL_FIELDS != 0 {
        columns.push("*".into());
    }
    columns.extend(d.columns.iter().map(|(e, a)| aliased(e.clone(), a)));
    if columns.is_empty() {
        return Err("it has no column".into());
    }
    s.push_str(&columns.join(", "));
    let table = |(n, a): &(String, Option<String>)| aliased(name(n), a);
    let from = match d.joins.as_slice() {
        [] => d.tables.iter().map(table).collect::<Vec<_>>().join(", "),
        [j] if d.tables.len() == 2 => {
            let find = |r: &str| {
                d.tables
                    .iter()
                    .find(|(n, a)| a.as_deref().unwrap_or(n.as_str()).eq_ignore_ascii_case(r))
            };
            let (Some(l), Some(r), Some(kind)) = (find(&j.left), find(&j.right), join_kind(j.kind)) else {
                return Err("its join names tables it does not read".into());
            };
            format!("{} {kind} JOIN {} ON {}", table(l), table(r), j.on)
        }
        _ => return Err("it has several joins, whose nesting BIcraft does not rebuild".into()),
    };
    if from.is_empty() {
        return Err("it reads no table".into());
    }
    s.push_str(&format!(" FROM {from}"));
    if let Some(c) = &d.condition {
        s.push_str(&format!(" WHERE {c}"));
    }
    if !d.group_by.is_empty() {
        s.push_str(&format!(" GROUP BY {}", d.group_by.join(", ")));
    }
    if let Some(h) = &d.having {
        s.push_str(&format!(" HAVING {h}"));
    }
    if !d.order_by.is_empty() {
        let items: Vec<String> = d
            .order_by
            .iter()
            .map(|(e, desc)| if *desc { format!("{e} DESC") } else { e.clone() })
            .collect();
        s.push_str(&format!(" ORDER BY {}", items.join(", ")));
    }
    s.push(';');
    Ok(s)
}

/// The rebuilt SQL of a saved query, or why it is not rebuilt.
pub(crate) fn query_sql(db: &Database<'_>, object: &Object) -> Result<String> {
    let d = definition(rows_of(db, object.id)?);
    sql(&d).map_err(|why| {
        Error::Unsupported(format!(
            "the SQL of the saved query `{}` is not rebuilt: {why}",
            object.name
        ))
    })
}

/// A table the query reads: the name or alias its expressions use, and its columns and rows.
struct Source {
    reference: String,
    table: Table,
}

/// Where a column reference points: a source and its column.
type At = (usize, usize);

fn resolve(sources: &[Source], e: &Expr) -> std::result::Result<At, String> {
    let Expr::Column(table, column) = e else {
        return Err("is not a column".into());
    };
    let mut found = sources.iter().enumerate().filter_map(|(s, src)| {
        if table
            .as_ref()
            .is_some_and(|t| !t.eq_ignore_ascii_case(&src.reference))
        {
            return None;
        }
        let c = src
            .table
            .columns
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(column))?;
        Some((s, c))
    });
    match (found.next(), found.next()) {
        (Some(at), None) => Ok(at),
        (Some(_), Some(_)) => Err(format!("names `{column}`, a column of both its tables")),
        (None, _) => Err(format!(
            "names `{column}`, which is not a column of its tables (a parameter?)"
        )),
    }
}

/// A row of the sources together: one value per source column, sources in order.
struct Joined {
    offsets: Vec<usize>,
}

impl Joined {
    fn at(&self, (s, c): At) -> usize {
        self.offsets.get(s).copied().unwrap_or_default() + c
    }
}

fn is_text(t: ColumnType) -> bool {
    matches!(t, ColumnType::Text | ColumnType::Memo)
}

/// Columns Access neither joins on nor sorts by (Learn's JOIN and ORDER BY pages).
fn is_long(t: ColumnType) -> bool {
    matches!(t, ColumnType::Memo | ColumnType::Ole | ColumnType::Complex)
}

/// Runs a saved query: its columns typed as the columns they read.
pub(crate) fn run(db: &Database<'_>, object: &Object, depth: usize) -> Result<Table> {
    let refuse = |why: String, sql: Option<&str>| -> Error {
        let sql = sql.map(|s| format!(". Its SQL: {s}")).unwrap_or_default();
        Error::Unsupported(format!(
            "the saved query `{}` is not run: {why}{sql}",
            object.name
        ))
    };
    let d = definition(rows_of(db, object.id)?);
    let text = match sql(&d) {
        Ok(s) => s,
        Err(why) => return Err(refuse(why, None)),
    };
    let no = |why: &str| Err(refuse(why.to_string(), Some(&text)));
    if !d.group_by.is_empty() || d.having.is_some() {
        return no("it groups rows (GROUP BY)");
    }
    if d.options & OPT_PERCENT != 0 {
        return no("it keeps a percentage of its rows (TOP PERCENT)");
    }
    if d.options & OPT_DISTINCT_ROW != 0 && d.tables.len() > 1 {
        return no("it keeps distinct rows of a join (DISTINCTROW)");
    }
    if d.tables.len() > 2 || (d.tables.len() == 2 && d.joins.len() != 1) {
        return no("it reads more than one table without one join between two");
    }
    if depth >= MAX_NESTING {
        return no("it reads queries nested deeper than BIcraft follows");
    }
    let top = match (d.options & OPT_TOP != 0, d.top.as_deref()) {
        (false, _) => None,
        (true, Some(n)) => match n.trim().parse::<usize>() {
            Ok(n) => Some(n),
            Err(_) => return no("its TOP count is not a whole number"),
        },
        (true, None) => return no("its TOP count is missing"),
    };

    // the tables (or queries) it reads
    let objects = db.objects()?;
    let mut sources = Vec::with_capacity(d.tables.len());
    for (table_name, alias) in &d.tables {
        let Some(o) = objects.iter().find(|o| o.name.eq_ignore_ascii_case(table_name)) else {
            return no(&format!(
                "it reads `{table_name}`, which the database does not list"
            ));
        };
        let table = match o.kind {
            ObjectKind::Query => run(db, o, depth + 1)?,
            _ => db.read(o)?,
        };
        sources.push(Source {
            reference: alias.clone().unwrap_or_else(|| table_name.clone()),
            table,
        });
    }
    let mut offsets = Vec::with_capacity(sources.len());
    let mut width = 0usize;
    for s in &sources {
        offsets.push(width);
        width += s.table.columns.len();
    }
    let joined = Joined { offsets };
    let ty = |(s, c): At| -> ColumnType {
        sources
            .get(s)
            .and_then(|src| src.table.columns.get(c))
            .map_or(ColumnType::Unknown(0), |c| c.ty)
    };
    let parse = |what: &str, e: &str| match sql::parse(e) {
        Ok(x) => Ok(x),
        Err(why) => Err(refuse(format!("its {what} `{e}` {why}"), Some(&text))),
    };
    let place = |what: &str, src: &str, e: &Expr| match resolve(&sources, e) {
        Ok(at) => Ok(at),
        Err(why) => Err(refuse(format!("its {what} `{src}` {why}"), Some(&text))),
    };

    // the rows of the sources together
    let mut rows: Vec<Vec<Value>> = Vec::new();
    match (sources.as_slice(), d.joins.first()) {
        ([one], _) => rows = one.table.rows.clone(),
        ([_, _], Some(j)) => {
            let side = |r: &str| sources.iter().position(|s| s.reference.eq_ignore_ascii_case(r));
            let (Some(left), Some(right)) = (side(&j.left), side(&j.right)) else {
                return no("its join names tables it does not read");
            };
            if left == right {
                return no("its join joins a table to itself");
            }
            // the condition: equal columns, one of each table, combined with AND
            let cond = parse("join", &j.on)?;
            let mut pairs: Vec<(At, At)> = Vec::new();
            let mut stack = vec![&cond];
            while let Some(e) = stack.pop() {
                match e {
                    Expr::And(a, b) => {
                        stack.push(b);
                        stack.push(a);
                    }
                    Expr::Cmp(sql::CmpOp::Eq, a, b) => {
                        let (a, b) = (place("join", &j.on, a)?, place("join", &j.on, b)?);
                        let pair = match (a.0 == left, b.0 == left) {
                            (true, false) => (a, b),
                            (false, true) => (b, a),
                            _ => return no("its join compares two columns of the same table"),
                        };
                        if is_long(ty(pair.0)) || is_long(ty(pair.1)) {
                            return no("its join compares a Memo or OLE Object column, which Access refuses");
                        }
                        if is_text(ty(pair.0)) != is_text(ty(pair.1)) {
                            return no("its join compares a text column with another type");
                        }
                        pairs.push(pair);
                    }
                    _ => return no("its join is not equal columns combined with AND"),
                }
            }
            // the side every row of which is kept leads; the other is looked up by its key
            let (outer, inner, keep) = match j.kind {
                1 => (left, right, false),
                2 => (left, right, true),
                3 => (right, left, true),
                _ => return no("its join is of an unknown kind"),
            };
            let key_of = |row: &[Value], side: usize| -> Option<String> {
                let mut k = String::new();
                for (l, r) in &pairs {
                    let c = if side == left { l.1 } else { r.1 };
                    let v = Val::of(row.get(c)?);
                    if v == Val::Null {
                        return None;
                    }
                    k.push_str(&sql::key(&v));
                    k.push('\u{1}');
                }
                Some(k)
            };
            let (outer_t, inner_t) = match (sources.get(outer), sources.get(inner)) {
                (Some(o), Some(i)) => (&o.table, &i.table),
                _ => return no("its join names tables it does not read"),
            };
            let mut index: HashMap<String, Vec<usize>> = HashMap::new();
            for (i, r) in inner_t.rows.iter().enumerate() {
                if let Some(k) = key_of(r, inner) {
                    index.entry(k).or_default().push(i);
                }
            }
            let nulls = vec![Value::Null; inner_t.columns.len()];
            for o in &outer_t.rows {
                let matches = key_of(o, outer).and_then(|k| index.get(&k));
                let partners: Vec<&Vec<Value>> = match matches {
                    Some(m) => m.iter().filter_map(|i| inner_t.rows.get(*i)).collect(),
                    None if keep => vec![&nulls],
                    None => Vec::new(),
                };
                for p in partners {
                    if rows.len() >= db.caps.max_rows {
                        return Err(Error::Limit(format!(
                            "the saved query `{}` gives more than {} rows",
                            object.name, db.caps.max_rows
                        )));
                    }
                    // the sources' order: the outer side's values go where its source is
                    let mut r = Vec::with_capacity(width);
                    if outer < inner {
                        r.extend(o.iter().cloned());
                        r.extend(p.iter().cloned());
                    } else {
                        r.extend(p.iter().cloned());
                        r.extend(o.iter().cloned());
                    }
                    rows.push(r);
                }
            }
        }
        _ => return no("it reads no table"),
    }

    // WHERE
    if let Some(c) = &d.condition {
        let cond = parse("condition", c)?;
        let mut bound = HashMap::new();
        bind(&cond, &sources, &mut bound)
            .map_err(|why| refuse(format!("its condition `{c}` {why}"), Some(&text)))?;
        let mut kept = Vec::with_capacity(rows.len());
        for r in rows {
            let column = |e: &Expr| -> std::result::Result<Val, String> {
                let at = bound.get(&format!("{e:?}")).copied().unwrap_or_default();
                Ok(r.get(joined.at(at)).map_or(Val::Null, Val::of))
            };
            match sql::eval(&cond, &column) {
                Ok(Val::Bool(true)) => kept.push(r),
                Ok(Val::Num(x)) if x != 0.0 => kept.push(r),
                Ok(_) => {}
                Err(why) => return Err(refuse(format!("its condition `{c}` {why}"), Some(&text))),
            }
        }
        rows = kept;
    }

    // the columns it gives
    let mut out_cols: Vec<(String, At)> = Vec::new();
    if d.options & OPT_ALL_FIELDS != 0 {
        for (s, src) in sources.iter().enumerate() {
            for (c, col) in src.table.columns.iter().enumerate() {
                out_cols.push((col.name.clone(), (s, c)));
            }
        }
    }
    for (e, alias) in &d.columns {
        let x = parse("column", e)?;
        if !matches!(x, Expr::Column(..)) {
            return no(&format!("its column `{e}` is not a column of its tables"));
        }
        let at = place("column", e, &x)?;
        let own = match &x {
            Expr::Column(_, n) => n.clone(),
            _ => e.clone(),
        };
        out_cols.push((alias.clone().unwrap_or(own), at));
    }
    let mut seen = HashSet::new();
    for (n, _) in &out_cols {
        if !seen.insert(n.to_lowercase()) {
            return no(&format!("it gives two columns named `{n}`"));
        }
    }
    let select = |r: &[Value]| -> Vec<Value> {
        out_cols
            .iter()
            .map(|(_, at)| r.get(joined.at(*at)).cloned().unwrap_or(Value::Null))
            .collect()
    };

    // ORDER BY: source columns, or the query's own column names
    let mut order: Vec<(usize, bool)> = Vec::new();
    for (e, desc) in &d.order_by {
        let x = parse("ORDER BY item", e)?;
        let at = match resolve(&sources, &x) {
            Ok(at) => at,
            Err(why) => match &x {
                Expr::Column(None, n) => match out_cols.iter().find(|(o, _)| o.eq_ignore_ascii_case(n)) {
                    Some((_, at)) => *at,
                    None => return no(&format!("its ORDER BY item `{e}` {why}")),
                },
                _ => return no(&format!("its ORDER BY item `{e}` {why}")),
            },
        };
        if is_long(ty(at)) {
            return no(&format!(
                "its ORDER BY item `{e}` is a Memo or OLE Object column, which Access refuses"
            ));
        }
        order.push((joined.at(at), *desc));
    }

    // DISTINCT keeps the first row of each set of equal rows
    if d.options & OPT_DISTINCT != 0 {
        let mut seen = HashSet::new();
        rows.retain(|r| {
            let k: String = select(r)
                .iter()
                .map(|v| match v {
                    Value::Guid(_) | Value::Binary(_) | Value::Error(_) => format!("{v:?}\u{1}"),
                    v => format!("{}\u{1}", sql::key(&Val::of(v))),
                })
                .collect();
            seen.insert(k)
        });
    }

    if !order.is_empty() {
        let mut failed: Option<String> = None;
        let mut cmp = |a: &Vec<Value>, b: &Vec<Value>| -> Ordering {
            for (at, desc) in &order {
                let (x, y) = (
                    a.get(*at).map_or(Val::Null, Val::of),
                    b.get(*at).map_or(Val::Null, Val::of),
                );
                let o = match (&x, &y) {
                    (Val::Null, Val::Null) => Ordering::Equal,
                    (Val::Null, _) => Ordering::Less,
                    (_, Val::Null) => Ordering::Greater,
                    _ => match sql::compare(&x, &y) {
                        Ok(o) => o.unwrap_or(Ordering::Equal),
                        Err(why) => {
                            failed.get_or_insert(why);
                            Ordering::Equal
                        }
                    },
                };
                let o = if *desc { o.reverse() } else { o };
                if o != Ordering::Equal {
                    return o;
                }
            }
            Ordering::Equal
        };
        rows.sort_by(&mut cmp);
        if let Some(why) = failed {
            return no(&format!("it {why}"));
        }
    }

    // TOP n keeps the rows tied with the n-th in the ORDER BY items
    if let Some(n) = top
        && rows.len() > n
    {
        let mut end = n;
        if n > 0 && !order.is_empty() {
            let tied = |a: &Vec<Value>, b: &Vec<Value>| {
                order.iter().all(|(at, _)| {
                    sql::same(
                        &a.get(*at).map_or(Val::Null, Val::of),
                        &b.get(*at).map_or(Val::Null, Val::of),
                    )
                })
            };
            while let (Some(last), Some(next)) = (rows.get(n - 1), rows.get(end)) {
                if !tied(last, next) {
                    break;
                }
                end += 1;
            }
        }
        rows.truncate(end);
    }

    Ok(Table {
        columns: out_cols
            .iter()
            .map(|(n, at)| Column {
                name: n.clone(),
                ty: ty(*at),
            })
            .collect(),
        rows: rows.iter().map(|r| select(r)).collect(),
    })
}

/// Resolves the column references of a condition, keyed by their debug text.
fn bind(e: &Expr, sources: &[Source], out: &mut HashMap<String, At>) -> std::result::Result<(), String> {
    match e {
        Expr::Column(..) => {
            out.insert(format!("{e:?}"), resolve(sources, e)?);
        }
        Expr::Const(_) => {}
        Expr::Not(x) | Expr::IsNull(x, _) | Expr::Like(x, _, _) => bind(x, sources, out)?,
        Expr::And(a, b) | Expr::Or(a, b) | Expr::Cmp(_, a, b) => {
            bind(a, sources, out)?;
            bind(b, sources, out)?;
        }
        Expr::Between(a, b, c, _) => {
            bind(a, sources, out)?;
            bind(b, sources, out)?;
            bind(c, sources, out)?;
        }
    }
    Ok(())
}
