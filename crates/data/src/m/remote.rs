//! Values of an allowed connector ([`crate::connect`]): lazy navigation tables and remote tables.
//!
//! A connector function call (`DatabricksMultiCloud.Catalogs(…)`) is a navigation root. A key
//! lookup `{[Name = …, Kind = …]}` the connector can answer by itself descends without a query;
//! anything else lists the node into an ordinary table whose `Data` cells are again remote values
//! (so `Table.SelectRows(Schema, each [Name] = "t"){0}[Data]` lists the schema once and keeps the
//! table lazy).
//!
//! A remote table folds, while it has not been fetched:
//! - `Table.SelectColumns` and `Table.RemoveColumns` (missing-field mode `MissingField.Error`)
//!   into the column list;
//! - `Table.SelectRows` whose function is a conjunction of `[column] op constant` comparisons
//!   and `List.Contains({constants}, [column])` lists that the source evaluates exactly as M
//!   does ([`crate::connect::Pred`]), before any limit;
//! - `Table.FirstN` with a count into the row limit;
//! - `Table.Sort` by columns (names, `{name, Order.*}` pairs; no comparer, no key function),
//!   before any limit, on columns the source compares as M does and that are not text, when the
//!   source folds sorts ([`Source::folds_sort`]). A later sort puts its keys before the earlier
//!   ones (M's sort is stable). Ties keep the source's order, which a SQL source does not define,
//!   as it does not define the order of an unsorted table.
//! - `Table.Group` (global groups, no comparer), before any sort or limit, when the source folds
//!   groupings ([`Source::folds_group`]): keys the source compares as M does, aggregates
//!   `{name, each F}` where `F` is `List.Sum([c])`, `List.Min([c])`, `List.Max([c])` (numbers;
//!   dates too for the last two), `List.NonNullCount([c])` or `Table.RowCount(_)`, the library
//!   functions themselves; with [`Source::folds_products`], also one of the four list functions
//!   of `Table.TransformRows(_, each e)`, `e` made of fields, numbers, `-`, `*`, `??`,
//!   `List.Sum({…})`, `if … then … else …` (conditions of comparisons, lists of whole numbers,
//!   lists of texts of a text column the source compares as M does, `and`, `or`, `not`) and
//!   divisions by a value that is null for 0 ([`crate::connect::AggFn::Row`]); with
//!   [`RowsFolding::median`] and [`RowsFolding::average`], `List.Median([c])` and `List.Average([c])`.
//!   After it, only `Table.SelectRows`, `Table.Sort` and `Table.FirstN` over the groups' columns
//!   fold, by the rules above, when the source folds them there ([`Source::folds_having`]).
//!   An aggregate may be given a type of its values' kind (`{name, each F, type}`), which is put
//!   on the answer's column and not sent; a whole-number or currency one does not fold on a sum
//!   of numbers that are not whole ([`may_give`]). Without one it has none (`any`), as the local
//!   evaluator gives it none, so a load types it by its values; with `stored_text` (below) it has
//!   the source's. A sum of fractional numbers is the source's, whose last digits may differ from
//!   the evaluator's own order of additions.
//! - `Table.NestedJoin(left, keys, right, keys, name, JoinKind.LeftOuter)` of two remote tables
//!   of the same connection (same connector function and arguments), followed by
//!   `Table.ExpandTableColumn` of that column, into a left join ([`crate::connect::Join`]), when
//!   the source folds joins ([`Source::folds_join`]): the right table only selected and
//!   filtered (then cut by `Table.FirstN` when the source folds that, [`Source::folds_join_limit`]),
//!   with a `<> null` condition on each of its keys (M matches null keys, SQL does not),
//!   keys the source compares as M does. A nested join not expanded runs locally.
//! - `Table.Combine({t1, t2, …})` of two remote tables or more of the same connection, each only
//!   selected and filtered, with the same columns in the same order, each typed and compared
//!   alike ([`RemoteColumn`] equal), into a union ([`crate::connect::Branch`], a `UNION ALL`),
//!   when the source folds unions ([`Source::folds_union`]). Steps after it fold as over one
//!   table; a column selection and, before any join, a filter go into each branch.
//!
//! Where the source folds the rows of a query as a table ([`Source::folds_rows`]), a step that cannot
//! join the query so far is tried over its rows ([`over`]), and these fold too:
//! - `Table.NestedJoin` of the other kinds, and with keys that may hold nulls ([`join_rule`]);
//!   without its expansion, removing its column keeps the left rows, those that match or those that
//!   do not;
//! - `Table.Distinct` of every column ([`fold_distinct`]), and a group's
//!   `Table.RowCount(Table.Distinct(_))` ([`fold_distinct_rows`]);
//! - `Table.Skip`, `Table.Range`, `Table.LastN` and `Table.RemoveLastN` after a sort that leaves no
//!   tie, which the catalog's unique keys tell ([`total_order`]): a source has no first row otherwise;
//! - after such a sort, `Table.FillDown`, `Table.FillUp` ([`fold_fill`]) and `Table.AddIndexColumn` ([`fold_index`]);
//! - `Table.Unpivot` and `Table.UnpivotOtherColumns` ([`fold_unpivot`]), `Table.ReplaceValue`
//!   ([`fold_replace`]).
//!
//! With [`crate::SourceOptions::stored_text`] (DirectQuery evaluation), a text column the source
//! compares exactly but for trailing spaces ([`crate::connect::RemoteColumn::padded_text`]: SQL
//! Server `BIN`/`BIN2` collations) also folds as a group key and in `=` and lists: the model
//! drops trailing spaces of the values it stores, so the difference does not reach the answer.
//! A text column the source compares exactly under an explicit binary collation
//! ([`crate::connect::RemoteColumn::binary_collation`]: a case-insensitive SQL Server, MySQL,
//! Snowflake or Databricks collation) folds as a group key, in a row expression's text list and
//! in `=`, `<>` and lists the same way, the connector writing the collation there
//! ([`crate::connect::Pred::Collated`]); a sort does not fold on it. Such text columns, and
//! padded ones, also fold as the keys of a join, compared under the binary collation one of
//! them has (written on both sides, [`crate::connect::JoinKey::collation`]) or their own: the
//! caller checks that this comparison relates the rows it means to (DirectQuery evaluation
//! compares the keys' distinct values under the model's text identity). Where the source folds
//! upper-cased keys ([`Source::folds_upper_key`]), a `Table.AddColumn` of `Text.Upper([c])` or
//! `Text.Upper(Text.TrimEnd([c], " "))` over such a text column is kept as a key a later join
//! compares on both sides (`UPPER(RTRIM(c))`, [`crate::connect::JoinKey::upper`]), both keys
//! computed alike; the source's upper-casing agrees with M's on ASCII letters only, so the caller
//! checks the keys' values too. No query reads the added column but the join's `ON`: a grouping
//! drops it, and a table read with it computes it here ([`with_computed`]).
//!
//! A connector call that is a table itself (a native query, [`Source::root_is_table`]) folds
//! nothing. Any other use fetches the rows once (the result is kept) and continues in the local
//! evaluator, so a query is never approximated: folding only changes where the work is done.

use std::cell::RefCell;
use std::rc::Rc;

use super::ast::{BinOp, Expr, Handler, ListItem, TypeExpr, UnOp};
use super::cols::{Cell, Joined, Rows};
use super::decimal::Dec;
use super::eval::{Env, Interp, MAX_DAY, MIN_DAY, TICKS_PER_DAY, TICKS_PER_MS, whole};
use super::firewall::Target;
use super::folding::{Folding, Probe, SourceRequest};
use super::lib::table::MANY_RECORDS;
use super::value::{
    Bin, Column, Facet, Flow, Func, Kind, MError, MType, Native, Num, Record, Res, Table, Value, err, fatal,
};
use super::wire::{Made, Stepped, Untyped};
use crate::connect::{
    AggFn, Aggregate, Arg, Branch, Change, CmpOp, ColumnChunks, ConnectError, ConnectErrorKind, CubeColumn,
    CubeFields, CubeQuery, FnParam, Grouping, Handed, Join, JoinKey, JoinKind, JoinRule, ListFn, Literal,
    MAX_ROW_NODES, NativeQuery, NavData, NavEntry, Pred, RemoteColumn, RemoteFunction, RemoteQuery,
    RemoteRows, RemoteType, RemoteValue, RowCond, RowExpr, Rows as OtherRows, RowsFolding, SortKey, Source,
    UpperKey,
};
use crate::{DataType, Error};

/// Largest whole number a folded comparison uses (exact in a double).
const MAX_EXACT: f64 = 9_007_199_254_740_992.0;
/// Most values a folded `List.Contains` sends.
const MAX_IN_VALUES: usize = 1000;

/// A connector value: a navigation node or a remote table.
pub(crate) struct Remote {
    source: Rc<RefCell<Box<dyn Source>>>,
    /// The connector's family (`Connector::name`).
    connector: &'static str,
    /// Navigation names from the root.
    path: Vec<String>,
    node: Node,
    /// The listing or the rows, once fetched.
    forced: RefCell<Option<Rc<Table>>>,
    /// The connector call the value comes from: two tables of equal calls are of one connection.
    origin: Rc<Origin>,
    /// The source its requests go to, when the privacy firewall runs (`super::firewall`).
    target: Option<Rc<Target>>,
    /// The protected sources whose data its requests may carry (the arguments of the call,
    /// navigation keys, folded literals, a folded join's right table).
    carried: u64,
}

/// A connector call: its function and evaluated arguments.
#[derive(Debug, PartialEq)]
struct Origin {
    function: String,
    args: Vec<Arg>,
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Remote")
            .field("path", &self.path)
            .field("node", &self.node)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
enum Node {
    Nav,
    Table(Box<Plan>),
}

/// What a remote table's query asks for so far.
#[derive(Debug, Clone, Default)]
struct Plan {
    columns: Option<Vec<String>>,
    filter: Vec<Pred>,
    sort: Vec<SortKey>,
    limit: Option<u64>,
    /// The first rows left out, before `limit` counts ([`RemoteQuery::skip`]).
    skip: u64,
    /// The query whose rows are read instead of the table's ([`RemoteQuery::rows`]).
    rows: Option<Box<Over>>,
    /// How the join at an index joins ([`RemoteQuery::join_rules`]).
    rules: Vec<(usize, JoinRule)>,
    /// The rows the join at an index joins where they are not its table's ([`RemoteQuery::join_rows`]), and the
    /// table they come from.
    join_rows: Vec<(usize, Rc<Remote>, Over)>,
    /// The columns whose type is not the source's.
    told: Vec<Told>,
    /// A folded `Table.Group`: only conditions on its groups (`having`), `sort` and `limit` fold
    /// after it.
    group: Option<Grouping>,
    /// The type each of its aggregates is given (`{name, each F, type}`; `None`: none), put on
    /// the answer's columns: the source is not told, a type changes no value in M.
    given: Vec<Option<MType>>,
    /// Its sums are M's ([`RemoteQuery::wide_sums`]).
    wide_sums: bool,
    having: Vec<Pred>,
    /// The most rows of the joined table at an index ([`RemoteQuery::join_limits`]).
    join_limits: Vec<(usize, u64)>,
    /// Folded left outer joins (`Table.NestedJoin` then `Table.ExpandTableColumn`).
    joins: Vec<Join>,
    /// A `Table.NestedJoin` waiting for its `Table.ExpandTableColumn`: only that folds.
    pending: Option<Rc<Pending>>,
    /// A native query: nothing folds.
    fixed: bool,
    /// The view of a cube ([`Source::folds_cube`]): its columns, in order.
    cube: Vec<CubeColumn>,
    /// A folded `Table.Combine` ([`Source::folds_union`]): the tables combined, the remote
    /// table's path being the first one's.
    union: Vec<Branch>,
    /// Upper-cased text keys added by `Table.AddColumn` ([`fold_add_column`]), in the order
    /// added: no query reads them but a join's `ON`, and [`fetch`] computes them here.
    computed: Vec<Computed>,
}

/// The rows of the query `plan`, after `change`.
#[derive(Debug, Clone)]
struct Over {
    plan: Plan,
    change: Option<Change>,
}

/// A column a step made, with the type it gives it.
#[derive(Debug, Clone, Default)]
struct Told {
    column: String,
    /// A sum, which is M's ([`RemoteQuery::wide_sums`]).
    sum: bool,
    /// Its type; `None`: none (an unpivot's values, a total), and a load takes its values'.
    given: Option<MType>,
}

/// Most queries inside one.
const MAX_OVER: usize = 12;

impl Plan {
    /// Whether some of the rows are left out by their place.
    fn is_cut(&self) -> bool {
        self.limit.is_some() || self.skip > 0
    }

    /// The queries inside this one.
    fn queries(&self) -> usize {
        let joined = self.join_rows.iter().map(|(.., o)| o);
        let inside = self.rows.as_deref().into_iter().chain(joined);
        inside.fold(0, |n, o| n.saturating_add(o.plan.queries()).saturating_add(1))
    }

    /// The rows the join at index `at` joins, where they are not its table's.
    fn joined_rows(&self, at: usize) -> Option<(&Rc<Remote>, &Over)> {
        let of = self.join_rows.iter().find(|(i, ..)| *i == at);
        of.map(|(_, r, o)| (r, o))
    }

    /// The columns of the answer, in their order: the groups', or the ones selected and then each join's. `None`: the
    /// table's.
    fn names(&self) -> Option<Vec<&String>> {
        if let Some(g) = &self.group {
            return Some(
                g.keys
                    .iter()
                    .chain(g.aggregates.iter().map(|a| &a.name))
                    .collect(),
            );
        }
        if self.columns.is_none() && self.joins.is_empty() {
            return None;
        }
        let added = self.joins.iter().flat_map(|j| j.columns.iter().map(|(_, n)| n));
        Some(self.columns.iter().flatten().chain(added).collect())
    }

    fn told(&self, column: &str) -> Option<&Told> {
        self.told.iter().find(|t| t.column == column)
    }
}

/// A column a folded `Table.AddColumn` added: `name`, `Text.Upper` of the text column `column`
/// ([`UpperKey`]), at position `at` of the table's columns; `args` are the step's arguments, run
/// here over the rows read ([`with_computed`]).
#[derive(Debug, Clone)]
struct Computed {
    name: String,
    column: String,
    upper: UpperKey,
    at: usize,
    args: Vec<Value>,
}

/// A folded `Table.NestedJoin`: the right table, the keys, the nested column's name and the
/// call's arguments (to run it locally when no expansion follows).
#[derive(Debug)]
struct Pending {
    right: Rc<Remote>,
    right_plan: Plan,
    /// The keys' source columns (a computed key's [`Computed::column`]).
    left_keys: Vec<String>,
    right_keys: Vec<String>,
    /// Each key pair's explicit collation ([`JoinKey::collation`]).
    collations: Vec<Option<&'static str>>,
    /// Each key pair's upper-casing ([`JoinKey::upper`]).
    uppers: Vec<Option<UpperKey>>,
    rule: JoinRule,
    name: String,
    args: Vec<Value>,
    /// What the left table's requests carried before the join (the fallback sends it alone).
    left_carried: u64,
}

impl Remote {
    /// The child `entry`, whose requests may also carry `carried` (the key that named it).
    fn child(&self, entry: &NavEntry, carried: u64) -> Value {
        let mut path = self.path.clone();
        path.push(entry.name.clone());
        Value::Remote(Rc::new(Remote {
            source: Rc::clone(&self.source),
            connector: self.connector,
            path,
            node: if entry.leaf {
                Node::Table(Box::default())
            } else {
                Node::Nav
            },
            forced: RefCell::new(None),
            origin: Rc::clone(&self.origin),
            target: self.target.clone(),
            carried: self.carried | carried,
        }))
    }

    /// The same table with the query `plan`, built by a step holding `carried`.
    fn with_plan(&self, plan: Plan, carried: u64) -> Value {
        Value::Remote(Rc::new(Remote {
            source: Rc::clone(&self.source),
            connector: self.connector,
            path: self.path.clone(),
            node: Node::Table(Box::new(plan)),
            forced: RefCell::new(None),
            origin: Rc::clone(&self.origin),
            target: self.target.clone(),
            carried: self.carried | carried,
        }))
    }

    /// Whether `other` comes from an equal connector call (one connection). An equal call
    /// reaches one source, so the firewall's target is the same too; checked anyway, so a join
    /// only ever folds into a request to the source both tables' own requests go to.
    fn same_connection(&self, other: &Remote) -> bool {
        self.connector == other.connector
            && self.target == other.target
            && (Rc::ptr_eq(&self.source, &other.source) || *self.origin == *other.origin)
    }

    /// A request of this value to its source, checked by the privacy firewall; the step then
    /// holds the source's data.
    fn request(&self, interp: &mut Interp, extra: u64) -> Res<()> {
        interp.fw_request(self.target.as_ref(), self.carried | extra)
    }
}

/// A connector error as an M flow: source errors are catchable `DataSource.Error`s, the rest is
/// fatal.
pub(crate) fn flow(e: ConnectError) -> Flow {
    crate::connect::note_failure(e.kind);
    match e.kind {
        ConnectErrorKind::DataSource => Flow::Err(Rc::new(MError {
            reason: "DataSource.Error".into(),
            message: e.message,
            detail: Value::Null,
            parameters: Value::Null,
            code: Value::Null,
            view: false,
            file: None,
            described: false,
        })),
        ConnectErrorKind::Limit => Flow::Fatal(Error::LimitExceeded(e.message)),
        ConnectErrorKind::Unsupported => Flow::Fatal(Error::UnsupportedSource(e.message)),
        ConnectErrorKind::Credentials | ConnectErrorKind::Network => Flow::Fatal(Error::Connector(e.message)),
    }
}

fn to_arg(v: &Value) -> Res<Arg> {
    Ok(match v {
        Value::Null => Arg::Null,
        Value::Logical(b) => Arg::Logical(*b),
        Value::Number(n) => Arg::Number(n.f()),
        Value::Text(t) => Arg::Text(t.to_string()),
        Value::Duration(t) => Arg::Duration(t / TICKS_PER_MS),
        Value::Date(d) => {
            let (y, m, day) = bicraft_locale::calendar::civil_from_serial(*d);
            match (i32::try_from(y), u8::try_from(m), u8::try_from(day)) {
                (Ok(year), Ok(month), Ok(day)) => Arg::Date { year, month, day },
                _ => Arg::Other("date"),
            }
        }
        Value::Time(t) => time_millis(*t).map_or(Arg::Other("time"), Arg::Time),
        Value::DateTime(t) => datetime_arg(*t, None).unwrap_or(Arg::Other("datetime")),
        Value::DateTimeZone(t, offset) => i16::try_from(*offset)
            .ok()
            .and_then(|o| datetime_arg(*t, Some(o)))
            .unwrap_or(Arg::Other("datetimezone")),
        Value::Binary(_) => Arg::Binary(super::lib::misc::binary(v)?.to_vec()),
        Value::Record(r) => Arg::Record(
            r.names
                .iter()
                .zip(r.values.iter())
                .map(|(n, v)| Ok((n.to_string(), to_arg(&v.clone().check()?)?)))
                .collect::<Res<_>>()?,
        ),
        Value::List(l) => Arg::List(
            l.iter()
                .map(|v| to_arg(&v.clone().check()?))
                .collect::<Res<_>>()?,
        ),
        other => Arg::Other(other.type_name()),
    })
}

/// A `datetime` or `datetimezone` ([`datetime_literal`]) as an argument.
fn datetime_arg(t: i64, offset_minutes: Option<i16>) -> Option<Arg> {
    match datetime_literal(t, offset_minutes)? {
        Literal::DateTime {
            year,
            month,
            day,
            millis,
            offset_minutes,
        } => Some(Arg::DateTime {
            year,
            month,
            day,
            millis,
            offset_minutes,
        }),
        _ => None,
    }
}

/// Calls connector function `name`: a navigation root.
pub(crate) fn open(interp: &mut Interp, name: &str, args: &[Value]) -> Res<Value> {
    let Some(connector) = interp.connector(name).cloned() else {
        return fatal(Error::UnsupportedSource(format!(
            "connector `{name}` is not allowed"
        )));
    };
    interp.tick(1)?;
    if connector.runs_script(name) {
        return super::lib::script::execute(interp, connector.as_ref(), name, args);
    }
    let mut checked = Vec::with_capacity(args.len());
    for a in args {
        checked.push(to_arg(&a.clone().check()?)?);
    }
    let target = interp.firewall.is_some().then(|| {
        let first = checked.iter().find_map(|a| match a {
            Arg::Text(t) => Some(t.as_str()),
            _ => None,
        });
        let (kind, source) = super::firewall::connector_source(connector.name(), name, first);
        interp.fw_target(&kind, &source)
    });
    let target = target.flatten();
    // what the arguments may carry: the data the calling step holds
    let carried = interp.fw_carried();
    if connector.returns_binary(name) {
        interp.fw_request(target.as_ref(), carried)?;
        let crate::connect::Contents { bytes, metadata } = connector
            .described_contents(name, &checked, interp.limits.max_bytes)
            .map_err(flow)?;
        if bytes.len() > interp.limits.max_bytes {
            return fatal(Error::LimitExceeded(format!(
                "`{name}` returned more than {} bytes",
                interp.limits.max_bytes
            )));
        }
        if connector.returns_workbook(name) {
            return super::lib::source::workbook(interp, Value::bytes(bytes));
        }
        let metadata = m_value(interp, connector.name(), RemoteValue::Record(metadata))?;
        return Ok(Value::described_bytes(bytes, metadata));
    }
    if connector.opens_online() {
        interp.fw_check(target.as_ref(), carried)?;
    }
    let mut source = connector.open(name, &checked).map_err(flow)?;
    if let Some(v) = source.root_value().map_err(flow)? {
        interp.fw_request(target.as_ref(), carried)?;
        return m_value(interp, connector.name(), v);
    }
    let node = if source.root_is_table() {
        Node::Table(Box::new(Plan {
            fixed: !source.root_folds(),
            ..Plan::default()
        }))
    } else {
        Node::Nav
    };
    Ok(Value::Remote(Rc::new(Remote {
        source: Rc::new(RefCell::new(source)),
        connector: connector.name(),
        path: Vec::new(),
        node,
        forced: RefCell::new(None),
        origin: Rc::new(Origin {
            function: name.to_string(),
            args: checked,
        }),
        target,
        carried,
    })))
}

/// `Value.NativeQuery(target, query, parameters, options)` on a connector's navigation node
/// (`docs/formats/data-sources.md`, *Native queries*): a table of the same source whose rows are
/// the query's answer. It folds nothing, unless `EnableFolding = true` and the connector writes
/// the later steps as a query over it ([`Source::root_folds`]).
pub(crate) fn native_query(interp: &mut Interp, r: &Remote, args: &[Value]) -> Res<Value> {
    if !matches!(r.node, Node::Nav) {
        return super::value::expr_err(
            "Value.NativeQuery: the target is a table; give the database (navigation node) to run the query in",
        );
    }
    let query = match args.get(1) {
        Some(Value::Text(t)) => t.to_string(),
        Some(v) => return super::lib::conv_err(v, "Text"),
        None => return super::lib::conv_err(&Value::Null, "Text"),
    };
    let parameters = match args.get(2).map(|v| v.clone().check()).transpose()? {
        None | Some(Value::Null) => Arg::Null,
        Some(v @ (Value::Record(_) | Value::List(_))) => to_arg(&v)?,
        Some(v) => return super::lib::conv_err(&v, "Record"),
    };
    let mut fold = false;
    match args.get(3).map(|v| v.clone().check()).transpose()? {
        None | Some(Value::Null) => {}
        Some(Value::Record(rec)) => {
            for (n, v) in rec.names.iter().zip(rec.values.iter()) {
                match (&**n, v.clone().check()?) {
                    ("EnableFolding", Value::Logical(b)) => fold = b,
                    ("EnableFolding", Value::Null) => {}
                    (n, _) => {
                        return fatal(Error::UnsupportedSource(format!(
                            "Value.NativeQuery: option `{n}` is not supported by bicraft"
                        )));
                    }
                }
            }
        }
        Some(v) => return super::lib::conv_err(&v, "Record"),
    }
    interp.tick(1)?;
    let native = NativeQuery {
        query,
        parameters,
        fold,
    };
    let made = r
        .source
        .borrow_mut()
        .native_query(&r.path, &native)
        .map_err(flow)?;
    let Some(source) = made else {
        return fatal(Error::UnsupportedSource(format!(
            "Value.NativeQuery: the {} connector runs no native query",
            r.connector
        )));
    };
    let fixed = !(source.root_is_table() && source.root_folds());
    let NativeQuery {
        query, parameters, ..
    } = native;
    Ok(Value::Remote(Rc::new(Remote {
        source: Rc::new(RefCell::new(source)),
        connector: r.connector,
        path: Vec::new(),
        node: Node::Table(Box::new(Plan {
            fixed,
            ..Plan::default()
        })),
        forced: RefCell::new(None),
        // never the call of another table: a join folds only within one native query's source
        origin: Rc::new(Origin {
            function: "Value.NativeQuery".into(),
            args: vec![
                Arg::Text(r.origin.function.clone()),
                Arg::List(r.origin.args.clone()),
                Arg::List(r.path.iter().cloned().map(Arg::Text).collect()),
                Arg::Text(query),
                parameters,
                Arg::Logical(fold),
            ],
        }),
        target: r.target.clone(),
        // the parameters are data the step holds, sent to the source
        carried: r.carried | interp.fw_carried(),
    })))
}

/// Whether a value is read on first use: a connector value or a lazy table.
fn deferred(v: &Value) -> bool {
    matches!(v, Value::Remote(_) | Value::Lazy(_))
}

/// The library functions that count the items of a list or hand some on, whatever they are: a function
/// called for each row must not go through a list of a million values to take one.
const PASS_ON: &[&str] = &[
    "List.Count",
    "List.First",
    "List.IsEmpty",
    "List.Last",
    "List.Range",
];

/// Whether the arguments of a call of `name` hold a connector value or a lazy table (directly or as a
/// list item the function reads).
pub(crate) fn has_remote(name: &str, args: &[Value]) -> bool {
    args.iter().any(|a| match a {
        Value::List(_) if PASS_ON.contains(&name) => false,
        Value::List(l) => l.iter().any(deferred),
        other => deferred(other),
    })
}

/// A connector value fetched into a table, a lazy table read; any other value unchanged.
pub(crate) fn force_value(interp: &mut Interp, v: Value) -> Res<Value> {
    match v {
        Value::Remote(r) => Ok(Value::Table(force(interp, &r)?)),
        Value::Lazy(l) => Ok(Value::Table(l.force(interp)?)),
        other => Ok(other),
    }
}

/// Fetches the connector values and reads the lazy tables among a call's arguments (and their
/// list items).
pub(crate) fn force_args(interp: &mut Interp, args: &mut [Value]) -> Res<()> {
    for a in args.iter_mut() {
        match a {
            Value::Remote(r) => {
                let t = force(interp, r)?;
                *a = Value::Table(t);
            }
            Value::Lazy(l) => {
                let t = l.force(interp)?;
                *a = Value::Table(t);
            }
            Value::List(l) if l.iter().any(deferred) => {
                let mut items = Vec::with_capacity(l.len());
                for v in l.iter() {
                    items.push(force_value(interp, v.clone())?);
                }
                *a = Value::list(items);
            }
            _ => {}
        }
    }
    Ok(())
}

/// The navigation table or the rows of `r` (fetched once).
pub(crate) fn force(interp: &mut Interp, r: &Remote) -> Res<Rc<Table>> {
    let cached = r.forced.borrow().as_ref().map(Rc::clone);
    if let Some(t) = cached {
        // the step uses the source's data read before
        interp.fw_reuse(r.target.as_ref())?;
        return Ok(t);
    }
    let t = match &r.node {
        Node::Nav => {
            r.request(interp, 0)?;
            let started = interp.logs_requests().then(std::time::Instant::now);
            let entries = r.source.borrow_mut().list(&r.path).map_err(flow)?;
            if interp.logs_requests() {
                interp.log_request(SourceRequest::new(
                    r.connector,
                    "list",
                    if r.path.is_empty() {
                        "(root)".to_string()
                    } else {
                        r.path.join(" › ")
                    },
                    entries.len(),
                    started,
                ));
            }
            interp.check_rows(entries.len())?;
            interp.tick(entries.len() as u64)?;
            let none: Vec<(String, String)>;
            let fields = match entries.first() {
                Some(e) => {
                    // (a list that holds none says the same: every connector whose tests list something is checked)
                    debug_assert!(
                        (e.fields.iter().map(|f| f.0.as_str())).eq(r
                            .source
                            .borrow()
                            .fields(&r.path)
                            .iter()
                            .copied()),
                        "`Source::fields` of {} at {:?} are not those it lists",
                        r.connector,
                        r.path
                    );
                    e.fields.as_slice()
                }
                None => {
                    let names = r.source.borrow().fields(&r.path);
                    none = names.iter().map(|n| ((*n).into(), String::new())).collect();
                    none.as_slice()
                }
            };
            // the entries that are values or functions rather than tables
            let mut items = Vec::with_capacity(entries.len());
            for e in &entries {
                items.push(r.source.borrow_mut().item(&r.path, e).map_err(flow)?);
            }
            let columns = nav_columns(fields, items.iter().any(Option::is_some));
            let mut rows = Vec::with_capacity(entries.len());
            for (e, item) in entries.iter().zip(items) {
                if e.fields.len() != fields.len()
                    || e.fields.iter().zip(fields).any(|((a, _), (b, _))| a != b)
                {
                    return fatal(Error::Connector(
                        "the source listed entries with different columns".into(),
                    ));
                }
                rows.push(nav_row(interp, r, e, 0, item)?);
            }
            Table {
                columns,
                rows: rows.into(),
                keys: Vec::new(),
                partition: None,
                cube: None,
            }
        }
        Node::Table(plan) => {
            if interp.probe {
                // folding indicators never read rows: the query continues in the evaluator
                interp.probe_hit = Some(r.connector);
                return fatal(Error::Connector(
                    "the rows of the source's query are needed (not read for folding indicators)".into(),
                ));
            }
            if let Some(p) = &plan.pending {
                // no expansion followed: the nested join runs here over both tables' rows, each
                // table's request checked as the row path checks it (the left one carrying what it
                // carried before the join, the right one its own)
                interp.fw_request(r.target.as_ref(), p.left_carried)?;
                let left = Plan {
                    pending: None,
                    ..(**plan).clone()
                };
                let left = Value::Table(Rc::new(fetch(interp, r, &left)?));
                let right = Value::Table(force(interp, &p.right)?);
                let mut args = p.args.clone();
                if let Some(a) = args.get_mut(0) {
                    *a = left;
                }
                if let Some(a) = args.get_mut(2) {
                    *a = right;
                }
                let Some(b) = interp.builtin("Table.NestedJoin") else {
                    return fatal(Error::Connector("Table.NestedJoin is not available".into()));
                };
                super::lib::check_args(b, &args)?;
                let joined = (b.f)(interp, &args)?;
                let Value::Table(t) = joined else {
                    return fatal(Error::Connector("Table.NestedJoin did not return a table".into()));
                };
                *r.forced.borrow_mut() = Some(Rc::clone(&t));
                return Ok(t);
            }
            r.request(interp, 0)?;
            fetch(interp, r, plan)?
        }
    };
    let t = Rc::new(t);
    *r.forced.borrow_mut() = Some(Rc::clone(&t));
    Ok(t)
}

/// A foreign key among the tables given to [`foreign_keys`]: the index of the table holding
/// it, its columns, the index of the table it references and the referenced columns.
pub(crate) type KeyAmong = (usize, Vec<String>, usize, Vec<String>);

/// The foreign keys among `tables`, connector tables as navigated (`Tables.GetRelationships`),
/// read from their sources' catalogs: keys whose two tables are both in `tables`, source by
/// source in the order the sources give them. A table changed by a step, a native query's
/// table, or a table of a connector that reads no foreign keys is refused.
pub(crate) fn foreign_keys(interp: &mut Interp, tables: &[Rc<Remote>]) -> Res<Vec<KeyAmong>> {
    let mut out = Vec::new();
    let mut done = vec![false; tables.len()];
    for (first, r) in tables.iter().enumerate() {
        if done.get(first).copied().unwrap_or(true) {
            continue;
        }
        // the tables of this source, by index
        let group: Vec<usize> = (first..tables.len())
            .filter(|&i| tables.get(i).is_some_and(|t| Rc::ptr_eq(&t.source, &r.source)))
            .collect();
        for &i in &group {
            if let Some(d) = done.get_mut(i) {
                *d = true;
            }
        }
        let mut paths = Vec::with_capacity(group.len());
        let mut carried = 0;
        for &i in &group {
            let Some(t) = tables.get(i) else { continue };
            if !as_navigated(t) {
                return fatal(Error::UnsupportedSource(
                    "`Tables.GetRelationships`: BIcraft reads the foreign keys of a connector's tables as \
                     navigated, not of a table a step changed or of a native query"
                        .into(),
                ));
            }
            carried |= t.carried;
            paths.push(t.path.clone());
        }
        interp.tick(1)?;
        interp.fw_request(r.target.as_ref(), carried)?;
        let started = interp.logs_requests().then(std::time::Instant::now);
        let keys = r.source.borrow_mut().foreign_keys(&paths).map_err(flow)?;
        let Some(keys) = keys else {
            return fatal(Error::UnsupportedSource(format!(
                "`Tables.GetRelationships`: the {} connector reads no foreign keys, so BIcraft cannot \
                 give its tables' relationships",
                r.connector
            )));
        };
        if interp.logs_requests() {
            interp.log_request(SourceRequest::new(
                r.connector,
                "keys",
                format!("{} tables", paths.len()),
                keys.len(),
                started,
            ));
        }
        interp.check_rows(keys.len())?;
        interp.tick(keys.len() as u64)?;
        let index = |path: &[String]| {
            paths
                .iter()
                .position(|p| p.as_slice() == path)
                .and_then(|at| group.get(at).copied())
        };
        for k in keys {
            if k.columns.is_empty() || k.columns.len() != k.to_columns.len() {
                continue;
            }
            if let (Some(from), Some(to)) = (index(&k.table), index(&k.to_table)) {
                out.push((from, k.columns, to, k.to_columns));
            }
        }
    }
    Ok(out)
}

/// Whether `t` is a connector's table as navigated: no step changed it and it is not a native
/// query's table (the tables whose keys a catalog gives).
fn as_navigated(t: &Remote) -> bool {
    let plain = match &t.node {
        Node::Table(p) => {
            p.columns.is_none()
                && p.filter.is_empty()
                && p.sort.is_empty()
                && !p.is_cut()
                && p.rows.is_none()
                && p.group.is_none()
                && p.joins.is_empty()
                && p.pending.is_none()
                && p.computed.is_empty()
                && !p.fixed
        }
        Node::Nav => false,
    };
    plain && !t.path.is_empty()
}

/// [`foreign_keys`] that refuses nothing: the keys among the connector tables of `tables` (a
/// `None` is not one), tables of equal connector calls taken as one connection. A table that is
/// not as navigated, or whose connector reads no foreign keys or fails to, carries none and is
/// listed with why, by index.
pub(crate) fn keys_among(
    interp: &mut Interp,
    tables: &[Option<Rc<Remote>>],
) -> Res<(Vec<KeyAmong>, super::Passed)> {
    let mut out = Vec::new();
    let mut passed = Vec::new();
    let mut done = vec![false; tables.len()];
    for (first, r) in tables.iter().enumerate() {
        let Some(r) = r else { continue };
        if done.get(first).copied().unwrap_or(true) {
            continue;
        }
        if !as_navigated(r) {
            if let Some(d) = done.get_mut(first) {
                *d = true;
            }
            passed.push((
                first,
                "a step changes the connector's table, or it is a native query's".to_string(),
            ));
            continue;
        }
        let group: Vec<usize> = (first..tables.len())
            .filter(|&i| {
                !done.get(i).copied().unwrap_or(true)
                    && tables
                        .get(i)
                        .and_then(Option::as_ref)
                        .is_some_and(|t| as_navigated(t) && t.same_connection(r))
            })
            .collect();
        let mut paths = Vec::with_capacity(group.len());
        let mut carried = 0;
        for &i in &group {
            if let Some(d) = done.get_mut(i) {
                *d = true;
            }
            if let Some(Some(t)) = tables.get(i) {
                carried |= t.carried;
                paths.push(t.path.clone());
            }
        }
        interp.tick(1)?;
        interp.fw_request(r.target.as_ref(), carried)?;
        let keys = match r.source.borrow_mut().foreign_keys(&paths) {
            Ok(Some(k)) => k,
            Ok(None) => {
                let why = format!("the {} connector reads no foreign keys", r.connector);
                passed.extend(group.iter().map(|&i| (i, why.clone())));
                continue;
            }
            Err(e) => {
                let why = format!("its source's foreign keys could not be read: {}", e.message);
                passed.extend(group.iter().map(|&i| (i, why.clone())));
                continue;
            }
        };
        interp.check_rows(keys.len())?;
        interp.tick(keys.len() as u64)?;
        let index = |path: &[String]| {
            paths
                .iter()
                .position(|p| p.as_slice() == path)
                .and_then(|at| group.get(at).copied())
        };
        for k in keys {
            if k.columns.is_empty() || k.columns.len() != k.to_columns.len() {
                continue;
            }
            if let (Some(from), Some(to)) = (index(&k.table), index(&k.to_table)) {
                out.push((from, k.columns, to, k.to_columns));
            }
        }
    }
    Ok((out, passed))
}

/// The fields of `v` when it is a connector's cube as navigated ([`Source::cube_fields`]): its
/// dimensions, hierarchies, levels and measures, read from the source (a request the privacy
/// firewall checks); `None` for any other value, or a source that does not list them.
pub(crate) fn cube_fields(interp: &mut Interp, v: &Value) -> Res<Option<CubeFields>> {
    let Value::Remote(r) = v else { return Ok(None) };
    let fresh = matches!(&r.node, Node::Table(p) if p.cube.is_empty());
    if !fresh || !as_navigated(r) || !r.source.borrow().folds_cube() {
        return Ok(None);
    }
    interp.tick(1)?;
    r.request(interp, 0)?;
    r.source.borrow_mut().cube_fields(&r.path).map_err(flow)
}

/// The name of a connector table: the last name of its navigation path.
pub(crate) fn table_name(r: &Remote) -> &str {
    r.path.last().map_or("", String::as_str)
}

/// `Name`, `Data` (tables, else any value when `values`: records, functions), the entries' own
/// fields, `Kind`.
fn nav_columns(fields: &[(String, String)], values: bool) -> Vec<Column> {
    let text = |n: &str| Column {
        name: n.into(),
        ty: MType::prim(Kind::Text),
    };
    let mut out = vec![
        text("Name"),
        Column {
            name: "Data".into(),
            ty: if values {
                MType::any()
            } else {
                MType::prim(Kind::Table)
            },
        },
    ];
    out.extend(fields.iter().map(|(n, _)| text(n)));
    out.push(text("Kind"));
    out
}

/// A row of a navigation table: its `Data` the child table or navigation table, or the value or
/// function `item` the source gave for it ([`Source::item`]).
fn nav_row(
    interp: &Interp,
    r: &Remote,
    e: &NavEntry,
    carried: u64,
    item: Option<NavData>,
) -> Res<Vec<Value>> {
    let mut row = Vec::with_capacity(3 + e.fields.len());
    row.push(Value::text(e.name.as_str()));
    row.push(match item {
        None => r.child(e, carried),
        Some(NavData::Value(v)) => m_value(interp, r.connector, v)?,
        Some(NavData::Function(f)) => super::lib::native(super::value::Native::Remote(Rc::new(
            RemoteFn::new(f.0, r.connector, r.target.clone(), r.carried | carried),
        ))),
    });
    row.extend(e.fields.iter().map(|(_, v)| Value::text(v.as_str())));
    row.push(Value::text(e.kind.as_str()));
    Ok(row)
}

/// A connector's function ([`NavData::Function`]): each call asks its source, through the privacy
/// firewall as the source's other requests.
pub(crate) struct RemoteFn {
    f: std::sync::Arc<dyn RemoteFunction>,
    params: Vec<FnParam>,
    /// Its M type: its parameters' and what it returns.
    pub(crate) ty: Rc<MType>,
    connector: &'static str,
    target: Option<Rc<Target>>,
    /// What its navigation key carried.
    carried: u64,
}

impl std::fmt::Debug for RemoteFn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteFn")
            .field("f", &self.f)
            .finish_non_exhaustive()
    }
}

impl RemoteFn {
    fn new(
        f: std::sync::Arc<dyn RemoteFunction>,
        connector: &'static str,
        target: Option<Rc<Target>>,
        carried: u64,
    ) -> Self {
        let params = f.params();
        let ty = MType::function(super::value::FnSig {
            params: params
                .iter()
                .map(|p| {
                    let t = m_type(p.ty);
                    let t = if p.nullable || matches!(p.ty, RemoteType::Any) {
                        t
                    } else {
                        MType { nullable: false, ..t }
                    };
                    (Rc::<str>::from(p.name.as_str()), t, p.optional)
                })
                .collect(),
            returns: m_type(f.returns()),
        });
        Self {
            f,
            params,
            ty: Rc::new(ty),
            connector,
            target,
            carried,
        }
    }
}

/// Calls a connector's function: its arguments checked against its parameters' types, then one
/// request to its source.
pub(crate) fn call_function(interp: &mut Interp, f: &RemoteFn, args: Vec<Value>) -> Res<Value> {
    let required = f.params.iter().filter(|p| !p.optional).count();
    if args.len() < required || args.len() > f.params.len() {
        return super::value::expr_err(format!(
            "{} arguments were passed to a function which expects {}.",
            args.len(),
            super::eval::arity_text(required, f.params.len())
        ));
    }
    let types = f.ty.ext().sig.map(|s| s.params.clone()).unwrap_or_default();
    let mut checked = Vec::with_capacity(args.len());
    for (v, (_, t, optional)) in args.iter().zip(&types) {
        if let Value::Error(e) = v {
            return Err(Flow::Err(Rc::clone(e)));
        }
        if !((*optional && v.is_null()) || super::eval::conforms(v, t)) {
            return super::lib::conv_err(v, super::lib::kind_title(t.kind));
        }
        checked.push(to_arg(v)?);
    }
    interp.tick(1)?;
    // the arguments go to the source: what the calling step holds goes with them
    let carried = f.carried | interp.fw_carried();
    interp.fw_request(f.target.as_ref(), carried)?;
    let v = f.f.call(&checked, interp.limits.max_rows).map_err(flow)?;
    m_value(interp, f.connector, v)
}

/// `node{[Name = …, Kind = …]}` answered by the connector without listing the node.
pub(crate) fn lookup(interp: &mut Interp, r: &Remote, key: &Record) -> Res<Option<Value>> {
    if !matches!(r.node, Node::Nav) || r.forced.borrow().is_some() {
        return Ok(None);
    }
    let mut name = None;
    let mut kind = None;
    for (n, v) in key.names.iter().zip(key.values.iter()) {
        match (&**n, v) {
            ("Name", Value::Text(t)) => name = Some(t.to_string()),
            ("Kind", Value::Text(t)) => kind = Some(t.to_string()),
            _ => return Ok(None),
        }
    }
    let Some(name) = name else {
        return Ok(None);
    };
    interp.tick(1)?;
    // the key names the child: what the step holds may go with it
    let carried = interp.fw_carried();
    r.request(interp, carried)?;
    let found = r
        .source
        .borrow_mut()
        .lookup(&r.path, &name, kind.as_deref())
        .map_err(flow)?;
    let Some(e) = found else {
        return Ok(None);
    };
    let item = r.source.borrow_mut().item(&r.path, &e).map_err(flow)?;
    let names: Vec<Rc<str>> = nav_columns(&e.fields, item.is_some())
        .into_iter()
        .map(|c| c.name)
        .collect();
    let row = nav_row(interp, r, &e, carried, item)?;
    Ok(Some(Value::Record(Rc::new(Record {
        names: Rc::new(names),
        view_error: false,
        ty: None,
        values: row.into(),
    }))))
}

fn m_type(t: RemoteType) -> MType {
    let num = |f: Facet| MType::facet(Kind::Number, f).nullable();
    match t {
        RemoteType::Text => MType::prim(Kind::Text).nullable(),
        RemoteType::Logical => MType::prim(Kind::Logical).nullable(),
        RemoteType::Int8 => num(Facet::Int8),
        RemoteType::Int16 => num(Facet::Int16),
        RemoteType::Int32 => num(Facet::Int32),
        RemoteType::Int64 => num(Facet::Int64),
        RemoteType::Single => num(Facet::Single),
        RemoteType::Double => num(Facet::Double),
        RemoteType::Decimal => num(Facet::Decimal),
        RemoteType::Date => MType::prim(Kind::Date).nullable(),
        RemoteType::DateTime => MType::prim(Kind::DateTime).nullable(),
        RemoteType::DateTimeZone => MType::prim(Kind::DateTimeZone).nullable(),
        RemoteType::Time => MType::prim(Kind::Time).nullable(),
        RemoteType::Binary => MType::prim(Kind::Binary).nullable(),
        RemoteType::Record => MType::prim(Kind::Record).nullable(),
        RemoteType::Table => MType::prim(Kind::Table).nullable(),
        RemoteType::Any => MType::any(),
    }
}

pub(crate) fn day(year: i32, month: u8, day: u8) -> Result<i64, String> {
    crate::value::ole_date(i64::from(year), i64::from(month), i64::from(day))
}

pub(crate) fn m_value(interp: &Interp, connector: &'static str, v: RemoteValue) -> Res<Value> {
    Ok(match v {
        RemoteValue::Null => Value::Null,
        RemoteValue::Logical(b) => Value::Logical(b),
        RemoteValue::Int(i) => Value::Number(Num::int(i128::from(i))),
        RemoteValue::Double(x) => Value::num(x),
        RemoteValue::Decimal(text) => match Dec::parse(text.trim()) {
            Some(d) => Value::dec(d),
            None => match text.trim().parse::<f64>() {
                Ok(x) => Value::num(x),
                Err(_) => return err("DataFormat.Error", format!("Invalid decimal value `{text}`.")),
            },
        },
        RemoteValue::Text(t) => {
            interp.check_text(t.len())?;
            Value::text(t)
        }
        RemoteValue::Date { year, month, day: d } => match day(year, month, d) {
            Ok(n) => Value::Date(n),
            Err(e) => return err("DataFormat.Error", e),
        },
        RemoteValue::DateTime {
            year,
            month,
            day: d,
            millis,
        } => match day(year, month, d) {
            Ok(n) if millis < 86_400_000 => {
                Value::DateTime(n * TICKS_PER_DAY + i64::from(millis) * TICKS_PER_MS)
            }
            Ok(_) => return err("DataFormat.Error", "Invalid time of day."),
            Err(e) => return err("DataFormat.Error", e),
        },
        RemoteValue::DateTimeZone {
            year,
            month,
            day: d,
            millis,
            offset_minutes,
        } => match day(year, month, d) {
            Ok(n) if millis < 86_400_000 && (-14 * 60..=14 * 60).contains(&offset_minutes) => {
                Value::DateTimeZone(
                    n * TICKS_PER_DAY + i64::from(millis) * TICKS_PER_MS,
                    i32::from(offset_minutes),
                )
            }
            Ok(_) => return err("DataFormat.Error", "Invalid time of day or offset."),
            Err(e) => return err("DataFormat.Error", e),
        },
        RemoteValue::Time { millis } if millis < 86_400_000 => Value::Time(i64::from(millis) * TICKS_PER_MS),
        RemoteValue::Time { .. } => return err("DataFormat.Error", "Invalid time of day."),
        RemoteValue::Ticks { .. } => {
            let Some((whole, below)) = v.coarse() else {
                return Ok(Value::Null);
            };
            let below = i64::from(below);
            match m_value(interp, connector, whole)? {
                Value::DateTime(t) => Value::DateTime(t.saturating_add(below)),
                Value::DateTimeZone(t, offset) => Value::DateTimeZone(t.saturating_add(below), offset),
                Value::Time(t) => Value::Time(t.saturating_add(below)),
                other => other,
            }
        }
        RemoteValue::Binary(b) => {
            interp.check_text(b.len())?;
            Value::bytes(b)
        }
        RemoteValue::Content(c) => Value::Binary(Rc::new(Bin::remote(c.0, interp.limits.max_bytes))),
        RemoteValue::Rows(rows) => Value::Remote(Rc::new(Remote {
            source: Rc::new(RefCell::new(Box::new(RowsSource {
                rows: rows.0,
                columns: None,
            }))),
            connector,
            path: Vec::new(),
            node: Node::Table(Box::new(Plan {
                fixed: true,
                ..Plan::default()
            })),
            forced: RefCell::new(None),
            // a table of its own: never of one connection with another
            origin: Rc::new(Origin {
                function: String::new(),
                args: vec![Arg::Other("rows")],
            }),
            target: None,
            carried: 0,
        })),
        RemoteValue::Record(fields) => {
            interp.check_rows(fields.len())?;
            let mut names = Vec::with_capacity(fields.len());
            let mut values = Vec::with_capacity(fields.len());
            for (n, v) in fields {
                names.push(Rc::<str>::from(n.as_str()));
                values.push(Value::store(m_value(interp, connector, v))?);
            }
            Value::Record(Rc::new(Record {
                names: Rc::new(names),
                view_error: false,
                ty: None,
                values: values.into(),
            }))
        }
        RemoteValue::Entity(e) => Value::Deferred(Rc::new(super::value::DeferredRecord::new(e.0, connector))),
        RemoteValue::Duration { ticks } => Value::Duration(ticks),
        RemoteValue::List(items) => {
            interp.check_rows(items.len())?;
            let mut values = Vec::with_capacity(items.len());
            for v in items {
                values.push(Value::store(m_value(interp, connector, v))?);
            }
            Value::list(values)
        }
    })
}

/// A table a connector reads when it is used ([`RemoteValue::Rows`]): folds nothing.
#[derive(Debug)]
struct RowsSource {
    rows: std::sync::Arc<dyn crate::connect::LazyRows>,
    columns: Option<Vec<RemoteColumn>>,
}

impl Source for RowsSource {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            "a table is not a navigation table",
        ))
    }

    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        if let Some(c) = &self.columns {
            return Ok(c.clone());
        }
        let got = self.rows.rows(usize::MAX)?;
        self.columns = Some(got.columns.clone());
        Ok(got.columns)
    }

    fn fetch(&mut self, _: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        self.rows.rows(max_rows)
    }

    fn root_is_table(&self) -> bool {
        true
    }
}

fn other_rows(r: &Remote, o: &Over) -> OtherRows {
    OtherRows {
        query: query_of(r, &o.plan),
        change: o.change.clone(),
    }
}

fn query_of(r: &Remote, plan: &Plan) -> RemoteQuery {
    RemoteQuery {
        table: r.path.clone(),
        columns: plan.columns.clone(),
        filter: plan.filter.clone(),
        sort: plan.sort.clone(),
        limit: plan.limit,
        group: plan.group.clone(),
        joins: plan.joins.clone(),
        union: plan.union.clone(),
        having: plan.having.clone(),
        join_limits: plan.join_limits.clone(),
        wide_sums: plan.wide_sums,
        rows: plan.rows.as_ref().map(|o| Box::new(other_rows(r, o))),
        join_rows: plan
            .join_rows
            .iter()
            .map(|(at, r, o)| (*at, other_rows(r, o)))
            .collect(),
        skip: plan.skip,
        join_rules: plan.rules.clone(),
    }
}

/// The folding indicator of a value that is still a connector value: everything up to it goes to
/// the source; a table's query as the source would be sent it.
pub(crate) fn describe(r: &Remote) -> Probe {
    let mut p = Probe {
        folding: Folding::Folded,
        connector: Some(r.connector.to_string()),
        native: None,
        reason: None,
    };
    match &r.node {
        Node::Nav => {
            p.reason = Some("a navigation table: the source lists its items, no query is sent yet".into());
        }
        Node::Table(plan) if plan.pending.is_some() => {
            p.folding = Folding::Partial;
            p.reason = Some("a nested join without its expansion: the tables are joined here".into());
        }
        Node::Table(plan) if !plan.computed.is_empty() => {
            p.folding = Folding::Partial;
            p.reason = Some("a column added by Table.AddColumn: it is computed here".into());
        }
        Node::Table(plan) => match r.source.borrow_mut().native(&query_of(r, plan)) {
            Ok(Some(text)) => p.native = Some(text),
            Ok(None) => p.reason = Some(format!("the {} connector does not show its queries", r.connector)),
            Err(e) => p.reason = Some(e.message),
        },
    }
    p
}

/// The number of rows of a remote table not read yet, when its source counts them itself
/// ([`Source::count`]); `None`: the rows are read, here or already.
pub(crate) fn count(interp: &mut Interp, v: &Value) -> Res<Option<u64>> {
    let Some(r) = streamable(v) else {
        return Ok(None);
    };
    let Node::Table(plan) = &r.node else {
        return Ok(None);
    };
    let plain = plan.group.is_none()
        && plan.joins.is_empty()
        && plan.union.is_empty()
        && plan.cube.is_empty()
        && plan.rows.is_none()
        && plan.skip == 0;
    if interp.probe || !plain {
        return Ok(None);
    }
    r.request(interp, 0)?;
    let q = query_of(&r, plan);
    let n = r.source.borrow_mut().count(&q).map_err(flow)?;
    Ok(n)
}

/// Runs a remote table's query and converts the rows.
fn fetch(interp: &mut Interp, r: &Remote, plan: &Plan) -> Res<Table> {
    if !plan.computed.is_empty() {
        let read = Plan {
            computed: Vec::new(),
            ..plan.clone()
        };
        let t = fetch(interp, r, &read)?;
        return with_computed(interp, t, &plan.computed);
    }
    // each value written into its column as it comes
    let mut made: Vec<Joined> = Vec::new();
    let mut count = 0usize;
    let columns = fetch_chunks(interp, r, plan, None, &mut |interp, got| {
        let Handed::Rows(chunk) = got else {
            return fatal(Error::Connector("the source handed columns over unasked".into()));
        };
        if made.is_empty() {
            made.resize_with(chunk.columns.len(), Joined::default);
        }
        count = count.saturating_add(chunk.rows.len());
        push_rows(interp, r, chunk.rows, &mut made)
    })?;
    let rows = Rows::of_joined(count, made);
    Ok(Table {
        columns,
        // a small table is quicker as rows
        rows: if count < MANY_RECORDS || interp.by_rows {
            rows.to_vec().into()
        } else {
            rows
        },
        keys: Vec::new(),
        partition: None,
        cube: None,
    })
}

/// `t` (the rows read without them) with the `computed` columns, each by its own
/// `Table.AddColumn` step run here, then moved to its place among the columns.
fn with_computed(interp: &mut Interp, mut t: Table, computed: &[Computed]) -> Res<Table> {
    let Some(b) = interp.builtin("Table.AddColumn") else {
        return fatal(Error::Connector("Table.AddColumn is not available".into()));
    };
    for c in computed {
        let mut args = c.args.clone();
        if let Some(a) = args.get_mut(0) {
            *a = Value::Table(Rc::new(t));
        }
        super::lib::check_args(b, &args)?;
        let Value::Table(added) = (b.f)(interp, &args)? else {
            return fatal(Error::Connector("Table.AddColumn did not return a table".into()));
        };
        t = Rc::unwrap_or_clone(added);
        // the step added it last; columns joined after it come after it
        if let Some(col) = t.columns.pop() {
            let at = c.at.min(t.columns.len());
            t.columns.insert(at, col);
            t.rows.move_last(c.at);
        }
    }
    Ok(t)
}

/// Receives the rows of [`stream`] chunk by chunk: rows, or rows by column (G139).
pub(crate) type ChunkSink<'a> = &'a mut dyn FnMut(&mut Interp, Handed) -> Res<()>;

/// A remote table whose rows [`stream`] can read: a folded query not read yet (no nested join
/// waiting for its expansion).
pub(crate) fn streamable(v: &Value) -> Option<Rc<Remote>> {
    match v {
        Value::Remote(r)
            if r.forced.borrow().is_none()
                && matches!(&r.node, Node::Table(p) if p.pending.is_none() && p.computed.is_empty()) =>
        {
            Some(Rc::clone(r))
        }
        _ => None,
    }
}

/// The rows of a [`streamable`] table handed to `chunk` as they arrive (each row checked to have
/// the table's width), without converting them to M values or keeping them; a connector that
/// writes its values into columns ([`crate::connect::Source::fetch_columns`]) hands them over
/// by column: the table's columns. The request is checked and logged as [`force`] does, and the caps apply.
///
/// `steps`: the columns whose values the caller converts, and the types they get
/// ([`super::fastremote::typed`]).
pub(crate) fn stream(
    interp: &mut Interp,
    r: &Remote,
    steps: &Stepped,
    chunk: ChunkSink<'_>,
) -> Res<Vec<Column>> {
    let Node::Table(plan) = &r.node else {
        return fatal(Error::Connector(
            "a navigation table has no rows to stream".into(),
        ));
    };
    if interp.probe {
        interp.probe_hit = Some(r.connector);
        return fatal(Error::Connector(
            "the rows of the source's query are needed (not read for folding indicators)".into(),
        ));
    }
    r.request(interp, 0)?;
    fetch_chunks(interp, r, plan, Some(steps), chunk)
}

/// Converts one value of a remote row as the evaluator does (`M` value of a source value).
pub(crate) fn value_of(interp: &Interp, r: &Remote, v: RemoteValue) -> Res<Value> {
    Value::store(m_value(interp, r.connector, v))
}

/// Runs a remote table's query, handing the rows to `chunk` as the source sends them (each row
/// of the columns' width), `by_column` (the columns a step types): as the source writes them into columns
/// ([`crate::connect::Source::fetch_columns`]); the columns. The rows are never held whole
/// here.
fn fetch_chunks(
    interp: &mut Interp,
    r: &Remote,
    plan: &Plan,
    by_column: Option<&Stepped>,
    chunk: ChunkSink<'_>,
) -> Res<Vec<Column>> {
    let q = query_of(r, plan);
    let started = interp.logs_requests().then(std::time::Instant::now);
    let grouped = plan.group.is_some();
    let want: Option<Vec<String>> = plan.names().map(|names| names.into_iter().cloned().collect());
    let want = want.as_ref();
    // M gives the aggregates of a group no type but the one written beside them; a caller that
    // stores text as a model does (DirectQuery) reads the source's
    let mut untyped = Untyped::default();
    if let Some(g) = plan.group.as_ref().filter(|_| plan.wide_sums) {
        untyped.0.resize_with(g.keys.len(), || None);
        for (i, a) in g.aggregates.iter().enumerate() {
            let given = plan.given.get(i).and_then(Option::as_ref);
            untyped.0.push(Some(Made {
                sum: a.function.is_sum(),
                given: given.and_then(|t| super::column_type(t).ok().flatten()),
            }));
        }
    }
    untyped.1.clone_from(&interp.currencies);
    if !plan.told.is_empty() && !interp.stored_text {
        for (i, n) in want.iter().flat_map(|w| w.iter()).enumerate() {
            if untyped.0.len() <= i {
                untyped.0.push(None);
            }
            if let Some(m @ None) = untyped.0.get_mut(i)
                && let Some(t) = plan.told(n)
            {
                *m = Some(Made {
                    sum: t.sum,
                    given: t
                        .given
                        .as_ref()
                        .and_then(|t| super::column_type(t).ok().flatten()),
                });
            }
        }
    }
    let max_rows = interp.limits.max_rows;
    let max_text = interp.limits.max_cell_bytes;
    let mut columns: Option<Vec<RemoteColumn>> = None;
    let mut total = 0usize;
    // what stopped the read from this side (the source then sees a refused chunk)
    let mut stopped: Option<Flow> = None;
    let mut handed = |mut got: Handed| {
        if let Handed::Rows(rows) = &mut got {
            untyped.rows(rows);
        }
        let step = (|| -> Res<()> {
            let got_columns = match &got {
                Handed::Rows(rows) => rows.columns.as_slice(),
                Handed::Columns(c) => c.columns(),
            };
            {
                if columns.is_none() {
                    if let Some(want) = want {
                        if grouped && got_columns.len() != want.len() {
                            return fatal(Error::Connector(format!(
                                "the source returned {} columns for a grouping of {}",
                                got_columns.len(),
                                want.len()
                            )));
                        }
                        for (i, w) in want.iter().enumerate() {
                            if got_columns.get(i).is_none_or(|c| c.name != *w) {
                                return super::value::missing_column(w);
                            }
                        }
                    }
                    if let Err(e) = interp.limits.check_columns(got_columns.len()) {
                        return fatal(e);
                    }
                    columns = Some(got_columns.to_vec());
                } else if columns.as_deref() != Some(got_columns) {
                    return fatal(Error::Connector(
                        "the source returned chunks of different columns".into(),
                    ));
                }
            }
            let width = got_columns.len();
            match &got {
                Handed::Rows(rows) => {
                    total = total.saturating_add(rows.rows.len());
                    interp.check_rows(total)?;
                    for row in &rows.rows {
                        interp.tick(1)?;
                        if row.len() != width {
                            return fatal(Error::Connector(format!(
                                "the source returned a row of {} values for {width} columns",
                                row.len()
                            )));
                        }
                    }
                }
                // each column of the chunk's rows, a row each (`ColumnChunks` ends a row only
                // at the columns' width)
                Handed::Columns(c) => {
                    total = total.saturating_add(c.row_count());
                    interp.check_rows(total)?;
                    interp.tick(u64::try_from(c.row_count()).unwrap_or(u64::MAX))?;
                }
            }
            chunk(interp, got)
        })();
        step.map_err(|f| {
            stopped = Some(f);
            ConnectError::new(ConnectErrorKind::Limit, "the read was stopped")
        })
    };
    let cube = r.source.borrow().folds_cube();
    let read = if cube {
        let cq = CubeQuery {
            table: r.path.clone(),
            columns: plan.cube.clone(),
            filter: plan.filter.clone(),
            limit: plan.limit,
        };
        let rows = r.source.borrow_mut().fetch_cube(&cq, max_rows);
        rows.and_then(|rows| handed(Handed::Rows(rows)))
    } else if let Some(steps) = by_column {
        let mut out = ColumnChunks::new(max_text, &mut handed)
            .untyped(untyped.clone())
            .stepped(steps.clone());
        r.source.borrow_mut().fetch_columns(&q, max_rows, &mut out)
    } else {
        r.source
            .borrow_mut()
            .fetch_chunked(&q, max_rows, &mut |rows| handed(Handed::Rows(rows)))
    };
    if stopped.is_none() {
        read.map_err(flow)?;
        for said in r.source.borrow_mut().cut() {
            interp.mark_cut(said);
        }
    }
    if interp.logs_requests() {
        let mut req = SourceRequest::new(r.connector, "query", String::new(), total, started);
        // the text the source was sent, as View native query shows it
        req.text = match r.source.borrow_mut().native(&q) {
            Ok(Some(t)) => t,
            _ => r.path.join(" › "),
        };
        interp.log_request(req);
    }
    if let Some(f) = stopped {
        return Err(f);
    }
    let Some(columns) = columns else {
        return fatal(Error::Connector("the source returned no columns".into()));
    };
    let kinds = kinds_of(r, plan)?;
    Ok(columns_as_read(interp, r, &columns, &kinds))
}

/// The columns of a table of the source that no type of [`RemoteType`] tells: the structured ones, then the durations.
type Kinds = (Vec<String>, Vec<String>);

/// Asks the source for them; none for a table the query makes.
fn kinds_of(r: &Remote, plan: &Plan) -> Res<Kinds> {
    if plan.group.is_some() || !plan.joins.is_empty() || plan.rows.is_some() {
        return Ok(Kinds::default());
    }
    let structured = r.source.borrow_mut().structured(&r.path).map_err(flow)?;
    let durations = r.source.borrow_mut().durations(&r.path).map_err(flow)?;
    Ok((structured, durations))
}

/// The columns `columns` of the answer to `r`'s query, typed.
fn columns_as_read(
    interp: &Interp,
    r: &Remote,
    columns: &[RemoteColumn],
    (structured, durations): &Kinds,
) -> Vec<Column> {
    let mut out: Vec<Column> = columns.iter().map(|c| column_read(interp, c)).collect();
    for (c, t) in out.iter_mut().zip(given(r)) {
        if let Some(t) = t {
            c.ty = t;
        }
    }
    // the source's structured columns, marked so that a model load leaves them out; its
    // duration columns typed
    for (c, rc) in out.iter_mut().zip(columns) {
        if structured.iter().any(|s| *s == *c.name) {
            c.ty = c.ty.clone().with_ext(|e| e.structured = true);
        } else if rc.ty == RemoteType::Any && durations.iter().any(|d| *d == *c.name) {
            c.ty = MType::prim(Kind::Duration).nullable();
        }
    }
    out
}

/// Whether `v` is a table of a source, not a list of tables to choose from.
pub(crate) fn is_table(v: &Value) -> bool {
    matches!(v, Value::Remote(r) if matches!(&r.node, Node::Table(_)))
}

/// What the library function `f` gives of `args`, the first one a connector's table, when its source takes the step:
/// a table not read yet. `None`: the step is made of its rows.
pub(crate) fn taken(interp: &mut Interp, f: &Value, args: &[Value]) -> Res<Option<Value>> {
    let Value::Function(f) = f else { return Ok(None) };
    let super::value::Func::Builtin(b) = &**f else {
        return Ok(None);
    };
    // (counting the rows is a request)
    if b.name == "Table.RowCount" || args.len() < b.min || args.len() > b.max {
        return Ok(None);
    }
    let mut args = args.to_vec();
    args.resize(b.max, Value::Null);
    Ok(fold(interp, b.name, &args)?.filter(is_table))
}

/// A remote table whose rows [`pieces`] can read: its query was not sent yet, and no join waits for its expansion.
pub(crate) fn in_pieces(v: &Value) -> Option<Rc<Remote>> {
    match v {
        Value::Remote(r)
            if r.forced.borrow().is_none() && matches!(&r.node, Node::Table(p) if p.pending.is_none()) =>
        {
            Some(Rc::clone(r))
        }
        _ => None,
    }
}

/// Notes that the current step reads the rows of the table `v`, which are not asked for yet.
pub(crate) fn foresee(interp: &mut Interp, v: &Value) -> Res<()> {
    match v {
        Value::Remote(r) => interp.fw_foresee(r.target.as_ref(), r.carried),
        _ => Ok(()),
    }
}

/// The rows of an [`in_pieces`] table as [`force`] reads them, handed to `out` in tables of `rows` rows or a little
/// more, one at least; the request is checked and logged as it does, and was noted before ([`foresee`]).
pub(crate) fn pieces(
    interp: &mut Interp,
    r: &Remote,
    rows: usize,
    out: &mut dyn FnMut(&mut Interp, Rc<Table>) -> Res<()>,
) -> Res<()> {
    let Node::Table(plan) = &r.node else {
        return fatal(Error::Connector("a navigation table has no rows to read".into()));
    };
    interp.fw_check(r.target.as_ref(), r.carried)?;
    // asked before the read: the source is busy while it hands the rows over
    let kinds = kinds_of(r, plan)?;
    let read = Plan {
        computed: Vec::new(),
        ..(**plan).clone()
    };
    let (mut columns, mut made, mut count): (Vec<Column>, Vec<Joined>, usize) = Default::default();
    let mut given = false;
    let mut give = |interp: &mut Interp, columns: &[Column], made: &mut Vec<Joined>, count: usize| {
        let t = Table {
            columns: columns.to_vec(),
            rows: Rows::of_joined(count, std::mem::take(made)),
            keys: Vec::new(),
            partition: None,
            cube: None,
        };
        let t = with_computed(interp, t, &plan.computed)?;
        out(interp, Rc::new(t))
    };
    fetch_chunks(interp, r, &read, None, &mut |interp, got| {
        let Handed::Rows(chunk) = got else {
            return fatal(Error::Connector("the source handed columns over unasked".into()));
        };
        if columns.is_empty() {
            columns = columns_as_read(interp, r, &chunk.columns, &kinds);
        }
        if made.is_empty() {
            made.resize_with(chunk.columns.len(), Joined::default);
        }
        interp.read_rows(chunk.rows.len());
        count = count.saturating_add(chunk.rows.len());
        push_rows(interp, r, chunk.rows, &mut made)?;
        if count >= rows {
            given = true;
            give(interp, &columns, &mut made, std::mem::take(&mut count))?;
        }
        Ok(())
    })?;
    if count > 0 || !given {
        made.resize_with(columns.len(), Joined::default);
        give(interp, &columns, &mut made, count)?;
    }
    Ok(())
}

/// Appends rows of the source to the columns `made`, each value as M has it.
fn push_rows(interp: &Interp, r: &Remote, rows: Vec<Vec<RemoteValue>>, made: &mut [Joined]) -> Res<()> {
    for row in rows {
        for (v, out) in row.into_iter().zip(made.iter_mut()) {
            match v {
                RemoteValue::Text(t) => {
                    interp.check_text(t.len())?;
                    out.push_cell(&Cell::Text(t.into()));
                }
                v => out.push(&Value::store(m_value(interp, r.connector, v))?),
            }
        }
    }
    Ok(())
}

/// The error of a model load that leaves every column out.
pub(crate) fn nothing_to_load(names: &[String]) -> Error {
    Error::UnsupportedSource(format!(
        "every column of the query holds structured or binary values, which a model load leaves out \
         ({}): expand or convert one, or add a column built from it",
        names.join(", ")
    ))
}

/// The columns of the [`streamable`] table `r` as its source types them, when it is a table of the source or
/// some of its columns and rows: `None` for one the query makes (a grouping, a join, a native query).
pub(crate) fn plain_columns(r: &Rc<Remote>) -> Option<Vec<RemoteColumn>> {
    let Node::Table(plan) = &r.node else {
        return None;
    };
    let made = plan.group.is_some() || !plan.joins.is_empty() || !plan.cube.is_empty() || plan.rows.is_some();
    if made || plan.fixed || r.path.is_empty() || !plan.told.is_empty() || !plan.computed.is_empty() {
        return None;
    }
    let shown = visible(r, plan).ok()?;
    let all = plan
        .columns
        .as_ref()
        .is_none_or(|names| names.len() == shown.len());
    all.then_some(shown)
}

/// Whether a column of the [`streamable`] table `r` may hold date-times with an offset: one is
/// typed so, or the query makes the columns.
pub(crate) fn may_be_zoned(r: &Rc<Remote>) -> bool {
    plain_columns(r).is_none_or(|all| {
        all.iter()
            .any(|c| matches!(c.ty, RemoteType::DateTimeZone | RemoteType::Any))
    })
}

/// The streamable table `r` without the columns a model load leaves out (the source's
/// [`Source::structured`] ones, and the binary ones), and their names: the source is not asked
/// for them. `r` itself when it has none, or when its query is sent as it is (a grouping, a
/// join, a native query: the load drops their binary columns once read).
pub(crate) fn without_unloaded(r: &Rc<Remote>) -> Res<(Rc<Remote>, Vec<String>)> {
    let same = || Ok((Rc::clone(r), Vec::new()));
    let Node::Table(plan) = &r.node else {
        return same();
    };
    if plan.group.is_some() || !plan.joins.is_empty() || !plan.cube.is_empty() || plan.rows.is_some() {
        return same();
    }
    let structured = r.source.borrow_mut().structured(&r.path).map_err(flow)?;
    let binary =
        r.source.borrow().may_hold_binary() && !plan.fixed && !r.path.is_empty() && plan.computed.is_empty();
    if structured.is_empty() && !binary {
        return same();
    }
    let shown = match visible(r, plan) {
        // the read says it
        Err(_) if structured.is_empty() => return same(),
        shown => shown?,
    };
    // a column selected that the table does not have: the read says it
    if plan
        .columns
        .as_ref()
        .is_some_and(|names| names.len() != shown.len())
    {
        return same();
    }
    let (left, kept): (Vec<RemoteColumn>, Vec<RemoteColumn>) = shown
        .into_iter()
        .partition(|c| c.ty == RemoteType::Binary || structured.contains(&c.name));
    let left: Vec<String> = left.into_iter().map(|c| c.name).collect();
    if left.is_empty() {
        return same();
    }
    if kept.is_empty() {
        return fatal(nothing_to_load(&left));
    }
    let narrowed = Plan {
        columns: Some(kept.into_iter().map(|c| c.name).collect()),
        ..(**plan).clone()
    };
    match r.with_plan(narrowed, 0) {
        Value::Remote(n) => Ok((n, left)),
        _ => same(),
    }
}

/// The columns of the remote table `r` whose values are durations ([`Source::durations`]).
pub(crate) fn durations(r: &Remote) -> Result<Vec<String>, ConnectError> {
    r.source.borrow_mut().durations(&r.path)
}

/// The type a step gives each column of the answer (`Table.Group`'s `{name, each F, type}`); `None`: the source's,
/// or an aggregate given none. Empty for a table no step gives one in.
pub(crate) fn given(r: &Remote) -> Vec<Option<MType>> {
    let Node::Table(plan) = &r.node else {
        return Vec::new();
    };
    let told = |names: Vec<&String>| -> Vec<Option<MType>> {
        let given = names.into_iter().map(|n| plan.told(n)?.given.clone());
        given.collect()
    };
    match &plan.group {
        Some(g) => {
            let keys = told(g.keys.iter().collect());
            keys.into_iter().chain(plan.given.iter().cloned()).collect()
        }
        None if plan.told.is_empty() => Vec::new(),
        None => plan.names().map_or(Vec::new(), told),
    }
}

/// The M column of a source column.
pub(crate) fn column_of(c: &RemoteColumn) -> Column {
    Column {
        name: c.name.as_str().into(),
        ty: m_type(c.ty),
    }
}

/// [`column_of`] of a column read for a caller that holds some decimals as a currency
/// ([`crate::SourceOptions::currencies`]).
pub(crate) fn column_read(interp: &Interp, c: &RemoteColumn) -> Column {
    let mut column = column_of(c);
    if c.ty == RemoteType::Decimal && interp.currencies.contains(&c.name) {
        column.ty = MType::facet(Kind::Number, Facet::Currency).nullable();
    }
    column
}

/// The new value when `name(args)` folds into the remote table `args[0]`; `None`: run it
/// locally over the fetched rows.
pub(crate) fn fold(interp: &mut Interp, name: &str, args: &[Value]) -> Res<Option<Value>> {
    if name == "Table.Combine" {
        return fold_combine(interp, args);
    }
    let Some(Value::Remote(r)) = args.first() else {
        return Ok(None);
    };
    if name == "Value.NativeQuery" {
        return native_query(interp, r, args).map(Some);
    }
    if name == "Table.RowCount" {
        let v = args.first().cloned().unwrap_or(Value::Null);
        return Ok(count(interp, &v)?.map(|n| Value::num(n as f64)));
    }
    let Node::Table(plan) = &r.node else {
        return Ok(None);
    };
    // only the right table of a nested join may be another remote value
    let others = args.iter().enumerate().skip(1).any(|(i, a)| {
        matches!(a, Value::Remote(_)) && !(matches!(name, "Table.NestedJoin" | "Table.Join") && i == 2)
    });
    if plan.fixed || r.forced.borrow().is_some() || others {
        return Ok(None);
    }
    // a folded join's request also carries what the right table's own request would have (same source: its
    // own data needs no check, the protected data folded into it does)
    let right = match args.get(2) {
        Some(Value::Remote(right)) => right.carried,
        _ => 0,
    };
    // folding asks the source for the table's columns, which sends it what the steps before hold (a
    // native query's parameters)
    interp.fw_check(r.target.as_ref(), r.carried)?;
    if let Some(g) = &plan.group {
        let mut next = fold_groups(interp, r, plan, g, name, args)?;
        if next.is_none()
            && let Some(o) = over(r, plan)?
        {
            next = fold_step(interp, r, &o, name, args)?;
        }
        // (read once the step's own values are evaluated, as below)
        let carried = interp.fw_carried() | right;
        return Ok(next.map(|p| r.with_plan(p, carried)));
    }
    if r.source.borrow().folds_cube() {
        let next = fold_cube(interp, r, plan, name, args)?;
        let carried = interp.fw_carried();
        return Ok(next.map(|p| r.with_plan(p, carried)));
    }
    // with a computed key, only the steps that keep it where it is
    if !plan.computed.is_empty()
        && !matches!(
            name,
            "Table.AddColumn"
                | "Table.NestedJoin"
                | "Table.ExpandTableColumn"
                | "Table.SelectRows"
                | "Table.Group"
        )
    {
        return Ok(None);
    }
    if let Some(p) = &plan.pending {
        let next = match name {
            "Table.ExpandTableColumn" => fold_expand(r, plan, p, args)?,
            "Table.AggregateTableColumn" => fold_aggregated(r, plan, p, args, interp.stored_text)?,
            "Table.RemoveColumns" => fold_unexpanded(plan, p, args),
            _ => None,
        };
        let carried = interp.fw_carried();
        return Ok(next.map(|p| r.with_plan(p, carried)));
    }
    let mut next = fold_step(interp, r, plan, name, args)?;
    if next.is_none()
        && let Some(o) = over(r, plan)?
    {
        next = fold_step(interp, r, &o, name, args)?;
    }
    // the folded arguments come from the step that folds them
    let carried = interp.fw_carried() | right;
    Ok(next.map(|p| r.with_plan(p, carried)))
}

/// `name(args)` folded into the query `plan` of rows that are no groups; `None`: it cannot join it.
fn fold_step(interp: &mut Interp, r: &Remote, plan: &Plan, name: &str, args: &[Value]) -> Res<Option<Plan>> {
    let joined = !plan.joins.is_empty();
    Ok(match name {
        "Table.SelectColumns" if !joined => fold_select(plan, args),
        "Table.RemoveColumns" if !joined => fold_remove(r, plan, args)?,
        "Table.FirstN" if !joined => fold_first(plan, args),
        "Table.SelectRows" => fold_rows(interp, r, plan, args)?,
        "Table.Sort" if !joined => {
            let columns = visible(r, plan)?;
            fold_sort(r, plan, args, &columns)
        }
        "Table.Group" => fold_group(interp, r, plan, args)?,
        "Table.NestedJoin" => fold_nested_join(r, plan, args, interp.stored_text)?,
        "Table.Join" => fold_kept(r, plan, args, interp.stored_text)?,
        "Table.FillDown" | "Table.FillUp" => fold_fill(r, plan, name == "Table.FillUp", args)?,
        "Table.AddColumn" => fold_add_column(interp, r, plan, args)?,
        "Table.AddIndexColumn" => fold_index(r, plan, args)?,
        "Table.Distinct" => fold_distinct(r, plan, args.get(1), false)?,
        "Table.Skip" | "Table.RemoveFirstN" | "Table.Range" | "Table.LastN" | "Table.RemoveLastN" => {
            fold_cut(r, plan, name, args)?
        }
        "Table.Unpivot" | "Table.UnpivotOtherColumns" => fold_unpivot(r, plan, name, args)?,
        "Table.ReplaceValue" => fold_replace(r, plan, args)?,
        _ => None,
    })
}

/// A query over the rows of `plan`, which gives the same rows in the same order: what a step that
/// cannot join `plan` is tried on. `None`: the source does not read them as a table, or `plan` is
/// the table as it is.
fn over(r: &Remote, plan: &Plan) -> Res<Option<Plan>> {
    let same = !plan.is_cut()
        && plan.joins.is_empty()
        && plan.filter.is_empty()
        && plan.sort.is_empty()
        && plan.union.is_empty()
        && plan.group.is_none();
    if same {
        return Ok(None);
    }
    over_rows(r, plan, None)
}

/// [`over`], after `change`. The sort stays the outer query's, which has no other order; a column of
/// a type a load treats by its source (structured, binary, a duration) is not read so.
fn over_rows(r: &Remote, plan: &Plan, change: Option<Change>) -> Res<Option<Plan>> {
    if r.source.borrow().folds_rows().is_none()
        || plan.fixed
        || plan.pending.is_some()
        || !plan.computed.is_empty()
        || !plan.cube.is_empty()
        || plan.queries() >= MAX_OVER
    {
        return Ok(None);
    }
    let read = rows_columns(r, plan)?;
    let typed = |c: &RemoteColumn| {
        !matches!(
            c.ty,
            RemoteType::Any | RemoteType::Binary | RemoteType::Record | RemoteType::Table
        )
    };
    let sorted = |k: &SortKey| read.iter().any(|c| c.name == k.column);
    if read.is_empty() || !read.iter().all(typed) || !plan.sort.iter().all(sorted) {
        return Ok(None);
    }
    for path in std::iter::once(&r.path).chain(plan.joins.iter().map(|j| &j.table)) {
        let structured = r.source.borrow_mut().structured(path).map_err(flow)?;
        if read.iter().any(|c| structured.contains(&c.name)) {
            return Ok(None);
        }
    }
    let mut inner = plan.clone();
    if !inner.is_cut() {
        inner.sort.clear();
    }
    let rows = Over { plan: inner, change };
    let columns: Vec<String> = over_columns(r, &rows)?.into_iter().map(|c| c.name).collect();
    if same_in_any_case(&columns) {
        return Ok(None);
    }
    let mut told = Vec::new();
    match &plan.group {
        Some(g) => {
            told.extend(g.keys.iter().filter_map(|k| plan.told(k).cloned()));
            if plan.wide_sums {
                told.extend(g.aggregates.iter().enumerate().map(|(i, a)| Told {
                    column: a.name.clone(),
                    sum: a.function.is_sum(),
                    given: plan.given.get(i).cloned().flatten(),
                }));
            }
        }
        None => told.extend(read.iter().filter_map(|c| plan.told(&c.name).cloned())),
    }
    Ok(Some(Plan {
        columns: Some(columns),
        sort: plan.sort.clone(),
        told,
        rows: Some(Box::new(rows)),
        ..Plan::default()
    }))
}

/// Whether two of `names` differ by their case alone: a source that knows none (SQL Server, MySQL)
/// refuses a table with both.
fn same_in_any_case(names: &[String]) -> bool {
    let mut seen = std::collections::HashSet::with_capacity(names.len());
    !names.iter().all(|n| seen.insert(n.to_lowercase()))
}

/// The columns of the rows of `plan`: its groups', or the visible ones. A sum whose last digits are the source's
/// equals nothing: M's is a double.
fn rows_columns(r: &Remote, plan: &Plan) -> Res<Vec<RemoteColumn>> {
    let Some(g) = &plan.group else {
        return visible(r, plan);
    };
    let rows = visible(r, plan)?;
    let mut out = group_columns(r, plan, g)?;
    let keys = out.len().saturating_sub(g.aggregates.len());
    for (a, c) in g.aggregates.iter().zip(out.iter_mut().skip(keys)) {
        c.ty = a.function.answer_type(&rows, plan.wide_sums);
        c.comparable &= !a.function.is_sum() || c.ty == RemoteType::Int64;
    }
    Ok(out)
}

/// The columns of the rows of `o`.
fn over_columns(r: &Remote, o: &Over) -> Res<Vec<RemoteColumn>> {
    let mut columns = rows_columns(r, &o.plan)?;
    if let Some(Change::Unpivot {
        columns: of,
        attribute,
        value,
    }) = &o.change
    {
        // whole numbers of several sizes are the widest one's
        let made = columns.iter().filter(|c| of.contains(&c.name));
        let made = made.max_by_key(|c| match c.ty {
            RemoteType::Int8 => 0,
            RemoteType::Int16 => 1,
            RemoteType::Int32 => 2,
            _ => 3,
        });
        let made = made.cloned();
        columns.retain(|c| !of.contains(&c.name));
        columns.push(RemoteColumn {
            name: attribute.clone(),
            ty: RemoteType::Text,
            comparable: r.source.borrow().folds_rows().is_some_and(|f| f.exact_texts),
            padded_text: false,
            binary_collation: None,
        });
        columns.extend(made.map(|c| RemoteColumn {
            name: value.clone(),
            ..c
        }));
    }
    if let Some(Change::Index { name, .. }) = &o.change {
        columns.push(RemoteColumn {
            name: name.clone(),
            ty: RemoteType::Int64,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        });
    }
    Ok(columns)
}

/// Whether some join of `plan` only keeps or drops its rows, or those of its table.
fn keeps_rows(plan: &Plan) -> bool {
    let kept = |(_, rule): &(usize, JoinRule)| {
        matches!(rule.kind, JoinKind::Anti | JoinKind::Semi | JoinKind::RightAnti)
    };
    plan.rules.iter().any(kept)
}

/// Whether the filter `p` keeps no row where `column` is null.
fn refuses_null(p: &Pred, column: &str) -> bool {
    match p {
        Pred::NotNull(c) => *c == column,
        Pred::And(v) => v.iter().any(|p| refuses_null(p, column)),
        _ => false,
    }
}

/// Whether the column `column` of the rows of `plan` never holds a null, as its filter or the
/// source's catalog says.
fn never_null(r: &Remote, plan: &Plan, column: &str) -> Res<bool> {
    if let Some(g) = &plan.group {
        if plan.having.iter().any(|p| refuses_null(p, column)) {
            return Ok(true);
        }
        if let Some(a) = g.aggregates.iter().find(|a| a.name == column) {
            let counts = matches!(
                a.function,
                AggFn::Count(_) | AggFn::Rows | AggFn::Row(ListFn::Count, _)
            );
            return Ok(counts);
        }
    }
    if plan.filter.iter().any(|p| refuses_null(p, column)) {
        return Ok(true);
    }
    let outer = |(_, rule): &(usize, JoinRule)| {
        matches!(rule.kind, JoinKind::Right | JoinKind::Full | JoinKind::RightAnti)
    };
    let added = |j: &Join| j.columns.iter().any(|(_, n)| n == column);
    if plan.rules.iter().any(outer) || plan.joins.iter().any(added) || !plan.union.is_empty() {
        return Ok(false);
    }
    let Some(o) = &plan.rows else {
        let keys = r.source.borrow_mut().table_keys(&r.path).map_err(flow)?;
        return Ok(keys.not_null.iter().any(|c| c == column));
    };
    match &o.change {
        Some(Change::Unpivot { attribute, value, .. }) if column == attribute || column == value => Ok(true),
        Some(Change::Index { name, .. }) if column == name => Ok(true),
        Some(Change::Replace { columns, to }) => match columns.iter().find(|(c, _)| c == column) {
            Some(_) if to.is_none() => Ok(false),
            Some((_, Pred::IsNull(_))) => Ok(true),
            _ => never_null(r, &o.plan, column),
        },
        _ => never_null(r, &o.plan, column),
    }
}

/// Sets of columns no two rows of `plan` have the same values of.
fn unique_sets(r: &Remote, plan: &Plan) -> Res<Vec<Vec<String>>> {
    if let Some(g) = &plan.group {
        return Ok(vec![g.keys.clone()]);
    }
    let adds = |i: usize| {
        let rule = plan.rules.iter().find(|(at, _)| *at == i);
        rule.is_none_or(|(_, rule)| !matches!(rule.kind, JoinKind::Anti | JoinKind::Semi))
    };
    if !plan.union.is_empty() || (0..plan.joins.len()).any(adds) {
        return Ok(Vec::new());
    }
    let Some(o) = &plan.rows else {
        let keys = r.source.borrow_mut().table_keys(&r.path).map_err(flow)?;
        // two rows may both hold a null
        let whole = |set: &Vec<String>| set.iter().all(|c| keys.not_null.contains(c));
        return Ok(keys.unique.iter().filter(|set| whole(set)).cloned().collect());
    };
    let mut sets = unique_sets(r, &o.plan)?;
    match &o.change {
        None => {}
        Some(Change::Unpivot { .. }) => sets.clear(),
        Some(Change::Index { name, .. }) => sets.push(vec![name.clone()]),
        Some(Change::Replace { columns, .. }) => {
            sets.retain(|set| !columns.iter().any(|(c, _)| set.contains(c)));
        }
        Some(Change::ReplaceText { columns, .. } | Change::Fill { columns, .. }) => {
            sets.retain(|set| !columns.iter().any(|c| set.contains(c)));
        }
    }
    Ok(sets)
}

/// Whether the sort of `plan` leaves no tie: its rows then have one order.
fn total_order(r: &Remote, plan: &Plan) -> Res<bool> {
    let sorted = |c: &String| plan.sort.iter().any(|k| k.column == *c);
    Ok(!plan.sort.is_empty() && unique_sets(r, plan)?.iter().any(|set| set.iter().all(sorted)))
}

/// `Table.Distinct` of the rows, by every column (`by`: none, or all of their names): their groups
/// by every column, which the source compares as M does (`stored_text`: as [`groupable`] takes them).
fn fold_distinct(r: &Remote, plan: &Plan, by: Option<&Value>, stored_text: bool) -> Res<Option<Plan>> {
    if r.source.borrow().folds_rows().is_none() || plan.is_cut() || keeps_rows(plan) {
        return Ok(None);
    }
    let columns = visible(r, plan)?;
    let keys: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
    let every = match by {
        None | Some(Value::Null) => true,
        by => names_arg(by).is_some_and(|by| by.len() == keys.len() && keys.iter().all(|k| by.contains(k))),
    };
    if !every
        || keys.is_empty()
        || !columns.iter().all(|c| groupable(c, stored_text))
        || !plan.sort.iter().all(|k| keys.contains(&k.column))
    {
        return Ok(None);
    }
    Ok(Some(Plan {
        group: Some(Grouping {
            keys,
            aggregates: Vec::new(),
        }),
        wide_sums: true,
        given: Vec::new(),
        ..plan.clone()
    }))
}

/// A count of rows a step is given.
fn count_arg(v: Option<&Value>) -> Option<u64> {
    let Some(Value::Number(n)) = v else {
        return None;
    };
    whole(n.f()).and_then(|n| u64::try_from(n).ok())
}

/// `Table.Skip`, `Table.Range`, `Table.LastN` and `Table.RemoveLastN` with counts, after a sort that
/// leaves no tie ([`total_order`]). The last rows are the first ones of the reverse sort.
fn fold_cut(r: &Remote, plan: &Plan, name: &str, args: &[Value]) -> Res<Option<Plan>> {
    if r.source.borrow().folds_rows().is_none() || plan.sort.is_empty() {
        return Ok(None);
    }
    let Some(n) = count_arg(args.get(1)) else {
        return Ok(None);
    };
    let take = match (name, args.get(2)) {
        ("Table.Range", Some(v)) if !v.is_null() => match count_arg(Some(v)) {
            Some(take) => Some(take),
            None => return Ok(None),
        },
        _ => None,
    };
    if !total_order(r, plan)? {
        return Ok(None);
    }
    let without = |plan: &Plan, n: u64| -> Option<Plan> {
        let skip = plan.skip.checked_add(n).filter(|s| i64::try_from(*s).is_ok())?;
        let left = plan.limit.map(|l| l.saturating_sub(n));
        let limit = left.into_iter().chain(take).min();
        Some(Plan {
            skip: if limit == Some(0) { 0 } else { skip },
            limit,
            ..plan.clone()
        })
    };
    if !matches!(name, "Table.LastN" | "Table.RemoveLastN") {
        return Ok(without(plan, n));
    }
    if plan.is_cut() {
        return Ok(None);
    }
    let mut reversed = plan.clone();
    for k in &mut reversed.sort {
        k.descending = !k.descending;
    }
    let reversed = if name == "Table.LastN" {
        reversed.limit = Some(n);
        Some(reversed)
    } else {
        without(&reversed, n)
    };
    let Some(reversed) = reversed else {
        return Ok(None);
    };
    Ok(over_rows(r, &reversed, None)?.map(|o| Plan {
        sort: plan.sort.clone(),
        ..o
    }))
}

/// Most columns a folded unpivot reads.
const MAX_UNPIVOT: usize = 256;

/// `Table.Unpivot` and `Table.UnpivotOtherColumns` of columns of one kind, whose values the source
/// writes in one column as they are, of rows in no order (M keeps theirs, then the columns').
fn fold_unpivot(r: &Remote, plan: &Plan, name: &str, args: &[Value]) -> Res<Option<Plan>> {
    let Some(folds) = r.source.borrow().folds_rows().filter(|_| plan.sort.is_empty()) else {
        return Ok(None);
    };
    let (Some(named), Some(Value::Text(attribute)), Some(Value::Text(value))) =
        (names_arg(args.get(1)), args.get(2), args.get(3))
    else {
        return Ok(None);
    };
    let columns = visible(r, plan)?;
    if !named.iter().all(|n| columns.iter().any(|c| c.name == *n)) {
        return Ok(None);
    }
    let pivoted = |c: &&RemoteColumn| named.contains(&c.name) == (name == "Table.Unpivot");
    let (of, kept): (Vec<&RemoteColumn>, Vec<&RemoteColumn>) = columns.iter().partition(pivoted);
    let whole = |c: &RemoteColumn| {
        matches!(
            c.ty,
            RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64
        )
    };
    let alike = match of.first().map(|c| c.ty) {
        None => false,
        Some(RemoteType::Decimal) if !folds.mixed_decimals => of.len() == 1,
        Some(RemoteType::Double | RemoteType::Decimal | RemoteType::Date) => {
            of.iter().all(|c| Some(c.ty) == of.first().map(|f| f.ty))
        }
        // (texts of unlike collations have none in common)
        Some(RemoteType::Text) => of.len() == 1,
        Some(_) => of.iter().all(|c| whole(c)),
    };
    let taken = |n: &str| kept.iter().any(|c| c.name == n);
    // (a total is a number of its own kind)
    let total = |c: &&RemoteColumn| plan.told(&c.name).is_some_and(|t| t.sum || t.given.is_some());
    if !alike
        || of.iter().any(total)
        || of.len() > MAX_UNPIVOT
        || attribute == value
        || taken(attribute)
        || taken(value)
    {
        return Ok(None);
    }
    let change = Change::Unpivot {
        columns: of.iter().map(|c| c.name.clone()).collect(),
        attribute: attribute.to_string(),
        value: value.to_string(),
    };
    Ok(over_rows(r, plan, Some(change))?.map(|mut o| {
        o.told.retain(|t| taken(&t.column));
        o.told.push(Told {
            column: value.to_string(),
            ..Told::default()
        });
        o
    }))
}

/// `Table.ReplaceValue` with the library's own replacers: a value or a null the source compares as M
/// does, by a constant of the column's type; a text in texts the source compares exactly.
fn fold_replace(r: &Remote, plan: &Plan, args: &[Value]) -> Res<Option<Plan>> {
    if r.source.borrow().folds_rows().is_none() {
        return Ok(None);
    }
    let (Some(old), Some(new), Some(Value::Function(f)), Some(names)) =
        (args.get(1), args.get(2), args.get(3), names_arg(args.get(4)))
    else {
        return Ok(None);
    };
    let Func::Builtin(b) = &**f else {
        return Ok(None);
    };
    // the rows keep the order of the values before
    if names.is_empty() || plan.sort.iter().any(|k| names.contains(&k.column)) {
        return Ok(None);
    }
    let columns = visible(r, plan)?;
    let mut of = Vec::with_capacity(names.len());
    for n in &names {
        match columns.iter().find(|c| c.name == *n) {
            Some(c) => of.push(c),
            None => return Ok(None),
        }
    }
    let writes = |p: &Pred| r.source.borrow().folds_filter(p);
    let text = |t: &str| Pred::Compare {
        column: String::new(),
        op: CmpOp::Eq,
        value: Literal::Text(t.to_string()),
    };
    let change = match (b.name, old, new) {
        ("Replacer.ReplaceText", Value::Text(from), Value::Text(to)) => {
            let exact = |c: &&RemoteColumn| c.ty == RemoteType::Text && c.comparable;
            if from.is_empty() || !of.iter().all(exact) || !writes(&text(from)) || !writes(&text(to)) {
                return Ok(None);
            }
            Change::ReplaceText {
                columns: names,
                from: from.to_string(),
                to: to.to_string(),
            }
        }
        ("Replacer.ReplaceValue", ..) => {
            let mut when = Vec::with_capacity(of.len());
            let mut to: Option<Option<Literal>> = None;
            for c in of {
                let read = numeric(c) || matches!(c.ty, RemoteType::Date | RemoteType::Text);
                let Some(p) = atom(c, CmpOp::Eq, old, false, false).filter(|p| read && writes(p)) else {
                    return Ok(None);
                };
                let constant = if new.is_null() {
                    None
                } else {
                    // (written, not compared)
                    let c = RemoteColumn {
                        comparable: true,
                        ..c.clone()
                    };
                    match atom(&c, CmpOp::Eq, new, false, false).filter(|p| writes(p)) {
                        Some(Pred::Compare { value, .. }) => Some(value),
                        _ => return Ok(None),
                    }
                };
                if to.as_ref().is_some_and(|t| *t != constant) {
                    return Ok(None);
                }
                to = Some(constant);
                when.push((c.name.clone(), p));
            }
            Change::Replace {
                columns: when,
                to: to.flatten(),
            }
        }
        _ => return Ok(None),
    };
    over_rows(r, plan, Some(change))
}

/// Most columns of a cube's view.
const MAX_CUBE_COLUMNS: usize = 256;

/// `name(args)` on a cube of a source that runs its own reports ([`Source::folds_cube`]): the
/// cube functions that only choose the view's columns fold into the plan, `Table.FirstN` into its
/// limit, a `Table.SelectRows` over the view's comparable columns (their clock tests too,
/// [`clock_test`]) into its filter; the other cube functions are refused (the cube cannot be read
/// whole), and any other function runs over the view's rows. No cube function folds after a filter or a limit.
fn fold_cube(interp: &mut Interp, r: &Remote, plan: &Plan, name: &str, args: &[Value]) -> Res<Option<Plan>> {
    let mut next = plan.clone();
    let open = plan.limit.is_none() && plan.filter.is_empty();
    match name {
        "Table.FirstN" if !plan.cube.is_empty() => return Ok(fold_first(plan, args)),
        "Table.SelectRows" if !plan.cube.is_empty() && plan.limit.is_none() => {
            let pred = rows_pred(interp, r, args, true, || cube_columns(r, &plan.cube))?;
            let Some(pred) = pred else {
                return Ok(None);
            };
            next.filter.push(pred);
        }
        "Cube.Transform" if open => {
            let steps = super::lib::items(args.get(1).unwrap_or(&Value::Null))?;
            for step in steps {
                let parts = super::lib::items(&step)?;
                let Some((f, rest)) = parts.split_first() else {
                    return super::value::expr_err(
                        "Each cube transform must be a list starting with a function.",
                    );
                };
                let step_name = match f {
                    Value::Function(g) => match &**g {
                        Func::Builtin(b) => b.name,
                        _ => "a function of the query",
                    },
                    other => return super::lib::conv_err(other, "Function"),
                };
                cube_step(r, &mut next.cube, step_name, rest)?;
            }
        }
        n if n.starts_with("Cube.") && open => {
            cube_step(r, &mut next.cube, n, args.get(1..).unwrap_or_default())?;
        }
        _ => return Ok(None),
    }
    Ok(Some(next))
}

/// One cube function, its arguments after the cube, applied to the view's columns.
fn cube_step(r: &Remote, cols: &mut Vec<CubeColumn>, name: &str, args: &[Value]) -> Res<()> {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null).check();
    let texts =
        |v: Value| -> Res<Vec<String>> { Ok(super::lib::names(&v)?.iter().map(|s| s.to_string()).collect()) };
    match name {
        "Cube.AddAndExpandDimensionColumn" => {
            let dimension = match arg(0)? {
                Value::Text(t) => t.to_string(),
                other => {
                    return fatal(Error::UnsupportedSource(format!(
                        "Cube.AddAndExpandDimensionColumn: a {} cube's dimension is named by text, not a {}",
                        r.connector,
                        other.type_name()
                    )));
                }
            };
            let attributes = texts(arg(1)?)?;
            let shown = match arg(2)? {
                Value::Null => attributes.clone(),
                v => texts(v)?,
            };
            if shown.len() != attributes.len() {
                return super::value::expr_err(
                    "The number of new column names doesn't match the number of attributes.",
                );
            }
            for (attribute, name) in attributes.into_iter().zip(shown) {
                cols.push(CubeColumn::Dimension {
                    dimension: dimension.clone(),
                    attribute,
                    name,
                });
            }
        }
        "Cube.AddMeasureColumn" => {
            let name = match arg(0)? {
                Value::Text(t) => t.to_string(),
                other => return super::lib::conv_err(&other, "Text"),
            };
            let measure = match arg(1)? {
                Value::Text(t) => t.to_string(),
                _ => {
                    return fatal(Error::UnsupportedSource(format!(
                        "Cube.AddMeasureColumn: a {} cube's measure is named by text; a measure function \
                         would need the cube's facts, which the source does not give",
                        r.connector
                    )));
                }
            };
            cols.push(CubeColumn::Measure { measure, name });
        }
        "Cube.CollapseAndRemoveColumns" => {
            for n in texts(arg(0)?)? {
                let before = cols.len();
                cols.retain(|c| c.name() != n);
                if cols.len() == before {
                    return super::value::missing_column(&n);
                }
            }
        }
        other => {
            return fatal(Error::UnsupportedSource(format!(
                "{other} is not supported on a {} cube: its views are reports the source runs, chosen with \
                 Cube.AddAndExpandDimensionColumn, Cube.AddMeasureColumn and Cube.CollapseAndRemoveColumns \
                 (or Cube.Transform of them)",
                r.connector
            )));
        }
    }
    if cols.len() > MAX_CUBE_COLUMNS {
        return fatal(Error::LimitExceeded(format!(
            "a cube view of more than {MAX_CUBE_COLUMNS} columns"
        )));
    }
    for (i, c) in cols.iter().enumerate() {
        if cols.iter().take(i).any(|d| d.name() == c.name()) {
            return super::lib::name_taken(c.name());
        }
    }
    Ok(())
}

/// A column list argument (text or list of texts), without duplicates.
fn names_arg(v: Option<&Value>) -> Option<Vec<String>> {
    let names: Vec<String> = match v? {
        Value::Text(t) => vec![t.to_string()],
        Value::List(l) => l
            .iter()
            .map(|v| match v {
                Value::Text(t) => Some(t.to_string()),
                _ => None,
            })
            .collect::<Option<_>>()?,
        _ => return None,
    };
    let distinct = names
        .iter()
        .enumerate()
        .all(|(i, n)| !names.iter().take(i).any(|m| m == n));
    distinct.then_some(names)
}

/// `MissingField.Error` (the default) only: the other modes need the local evaluator.
fn missing_is_error(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Number(n)) => n.f() == 0.0,
        _ => false,
    }
}

fn fold_select(plan: &Plan, args: &[Value]) -> Option<Plan> {
    if !missing_is_error(args.get(2)) {
        return None;
    }
    let names = names_arg(args.get(1))?;
    if !plan.union.is_empty() && names.is_empty() {
        return None;
    }
    if let Some(cur) = &plan.columns
        && !names.iter().all(|n| cur.contains(n))
    {
        return None;
    }
    Some(Plan {
        union: narrowed(plan, &names),
        columns: Some(names),
        ..plan.clone()
    })
}

/// The branches of the union of `plan`, each returning `names` (a selection of their columns)
/// and the columns the union is sorted by, which the query around it reads.
fn narrowed(plan: &Plan, names: &[String]) -> Vec<Branch> {
    let mut columns = names.to_vec();
    for k in &plan.sort {
        if !columns.contains(&k.column) {
            columns.push(k.column.clone());
        }
    }
    plan.union
        .iter()
        .map(|b| Branch {
            columns: columns.clone(),
            ..b.clone()
        })
        .collect()
}

/// `Table.Combine({t1, t2, …})` (no column list) of remote tables of one connection that fold
/// into a union ([`Source::folds_union`]): each table only selected and filtered, not a union
/// itself, with the same columns ([`RemoteColumn`] equal) in the same order.
fn fold_combine(interp: &mut Interp, args: &[Value]) -> Res<Option<Value>> {
    let ([Value::List(items)] | [Value::List(items), Value::Null]) = args else {
        return Ok(None);
    };
    let mut tables: Vec<(&Rc<Remote>, &Plan)> = Vec::with_capacity(items.len());
    for item in items.iter() {
        let Value::Remote(r) = item else {
            return Ok(None);
        };
        let Node::Table(plan) = &r.node else {
            return Ok(None);
        };
        let plain = !plan.fixed
            && plan.group.is_none()
            && plan.joins.is_empty()
            && plan.pending.is_none()
            && plan.sort.is_empty()
            && !plan.is_cut()
            && plan.rows.is_none()
            && plan.cube.is_empty()
            && plan.union.is_empty()
            && plan.computed.is_empty()
            && !r.path.is_empty()
            && r.forced.borrow().is_none();
        if !plain {
            return Ok(None);
        }
        tables.push((r, plan));
    }
    let Some(&(first, first_plan)) = tables.first() else {
        return Ok(None);
    };
    if tables.len() < 2
        || !first.source.borrow().folds_union()
        || !tables.iter().all(|(r, _)| first.same_connection(r))
    {
        return Ok(None);
    }
    let columns = visible(first, first_plan)?;
    let mut union = Vec::with_capacity(tables.len());
    let mut carried = 0;
    for (r, plan) in &tables {
        if visible(r, plan)? != columns {
            return Ok(None);
        }
        union.push(Branch {
            table: r.path.clone(),
            columns: columns.iter().map(|c| c.name.clone()).collect(),
            filter: plan.filter.clone(),
        });
        carried |= r.carried;
    }
    let plan = Plan {
        columns: Some(columns.into_iter().map(|c| c.name).collect()),
        union,
        ..Plan::default()
    };
    Ok(Some(first.with_plan(plan, carried | interp.fw_carried())))
}

/// The visible columns of a remote table: its selection, else the source's columns.
fn visible(r: &Remote, plan: &Plan) -> Res<Vec<RemoteColumn>> {
    let all = match &plan.rows {
        Some(o) => over_columns(r, o)?,
        None => r.source.borrow_mut().columns(&r.path).map_err(flow)?,
    };
    let mut out: Vec<RemoteColumn> = match &plan.columns {
        None => all,
        Some(names) => names
            .iter()
            .filter_map(|n| all.iter().find(|c| c.name == *n).cloned())
            .collect(),
    };
    // each join's columns, under their new names
    for (at, j) in plan.joins.iter().enumerate() {
        let right = match plan.joined_rows(at) {
            Some((right, o)) => over_columns(right, o)?,
            None => r.source.borrow_mut().columns(&j.table).map_err(flow)?,
        };
        for (c, name) in &j.columns {
            if let Some(rc) = right.iter().find(|x| x.name == *c) {
                out.push(RemoteColumn {
                    name: name.clone(),
                    ..rc.clone()
                });
            }
        }
    }
    Ok(out)
}

/// The keys of a join, as `Table.NestedJoin` takes them (a name or a list of names).
fn join_keys(v: Option<&Value>) -> Option<Vec<String>> {
    names_arg(v).filter(|k| !k.is_empty())
}

/// How the source compares the values of `a` and `b` when joining, when it does as M does: both
/// keys of one comparable kind (numbers with numbers), `Some(None)`. With `stored_text`
/// ([`crate::SourceOptions::stored_text`]), also two text keys each compared exactly up to
/// trailing spaces ([`groupable`]), under the explicit binary collation one of them has
/// (`Some(Some(c))`, written on both sides; two different ones do not join).
fn joinable(a: &RemoteColumn, b: &RemoteColumn, stored_text: bool) -> Option<Option<&'static str>> {
    if groupable(a, false) && groupable(b, false) && (a.ty == b.ty || (numeric(a) && numeric(b))) {
        return Some(None);
    }
    let text = |c: &RemoteColumn| c.ty == RemoteType::Text && groupable(c, true);
    if !stored_text || !text(a) || !text(b) {
        return None;
    }
    match (a.binary_collation, b.binary_collation) {
        (Some(x), Some(y)) if x != y => None,
        (x, y) => Some(x.or(y)),
    }
}

/// `Table.NestedJoin(left, keys, right, keys, name, JoinKind.LeftOuter)` of two tables of one
/// connection, the right one's rows without null keys: kept for the expansion that follows.
fn fold_nested_join(r: &Remote, plan: &Plan, args: &[Value], stored_text: bool) -> Res<Option<Plan>> {
    if plan.is_cut() || !plan.sort.is_empty() || !r.source.borrow().folds_join() {
        return Ok(None);
    }
    let Some(Value::Remote(right)) = args.get(2) else {
        return Ok(None);
    };
    let Node::Table(rp) = &right.node else {
        return Ok(None);
    };
    if !r.same_connection(right) || rp.fixed || rp.pending.is_some() || right.forced.borrow().is_some() {
        return Ok(None);
    }
    let more = r.source.borrow().folds_rows();
    // some rows and columns of its table, or those of another query
    let plain = rp.group.is_none()
        && rp.joins.is_empty()
        && rp.union.is_empty()
        && rp.skip == 0
        && (rp.limit.is_none() || rp.sort.is_empty() && r.source.borrow().folds_join_limit());
    let changed = match &more {
        _ if plain && (rp.sort.is_empty() || rp.is_cut()) => None,
        None => return Ok(None),
        // (a join gives its rows in no order)
        Some(_) if plain => Some(Plan {
            sort: Vec::new(),
            ..(**rp).clone()
        }),
        Some(_) => match over_rows(right, rp, None)? {
            Some(o) => Some(Plan {
                sort: Vec::new(),
                ..o
            }),
            None => return Ok(None),
        },
    };
    let rp = changed.as_ref().unwrap_or(rp);
    if plan.queries().saturating_add(rp.queries()) > MAX_OVER {
        return Ok(None);
    }
    let kind = match (args.get(5), &more) {
        (Some(Value::Number(n)), _) if n.f() == 1.0 => JoinKind::Left,
        (Some(Value::Number(n)), Some(more)) => match whole(n.f()) {
            Some(0) => JoinKind::Inner,
            Some(2) => JoinKind::Right,
            Some(3) if more.full_join => JoinKind::Full,
            Some(4) => JoinKind::Anti,
            Some(5) => JoinKind::RightAnti,
            Some(6) => JoinKind::Semi,
            _ => return Ok(None),
        },
        _ => return Ok(None),
    };
    // the rows so far filtered, then joined: the filter would come after the join
    let filtered = !plan.filter.is_empty() || !plan.joins.is_empty();
    if matches!(kind, JoinKind::Right | JoinKind::Full | JoinKind::RightAnti) && filtered {
        return Ok(None);
    }
    // no key comparers
    if args.get(6).is_some_and(|a| !a.is_null()) {
        return Ok(None);
    }
    let (Some(lk), Some(rk), Some(Value::Text(name))) =
        (join_keys(args.get(1)), join_keys(args.get(3)), args.get(4))
    else {
        return Ok(None);
    };
    if lk.len() != rk.len() {
        return Ok(None);
    }
    let lcols = visible(r, plan)?;
    let rcols = visible(right, rp)?;
    if lcols.iter().any(|c| *c.name == **name) || plan.computed.iter().any(|c| *c.name == **name) {
        return Ok(None);
    }
    // a key computed by `Table.AddColumn`: its text column, upper-cased
    let source = |computed: &[Computed], key: &str| match computed.iter().find(|c| c.name == key) {
        Some(c) => (c.column.clone(), Some(c.upper)),
        None => (key.to_string(), None),
    };
    let mut collations = Vec::with_capacity(lk.len());
    let mut uppers = Vec::with_capacity(lk.len());
    let (mut left_keys, mut right_keys) = (Vec::with_capacity(lk.len()), Vec::with_capacity(rk.len()));
    let mut nulls = Vec::new();
    for (l, k) in lk.iter().zip(&rk) {
        let ((l, lu), (k, ku)) = (source(&plan.computed, l), source(&rp.computed, k));
        let (Some(a), Some(b)) = (
            lcols.iter().find(|c| c.name == l),
            rcols.iter().find(|c| c.name == k),
        ) else {
            return Ok(None);
        };
        // a null right key would match a null left key in M, never in SQL (an upper-cased key
        // is null where its column is)
        let mut not_null = rp.filter.iter().any(|p| refuses_null(p, &k));
        // both keys computed alike, or neither
        if lu != ku || (lu.is_some() && !r.source.borrow().folds_upper_key()) {
            return Ok(None);
        }
        // or matches it where the condition says so, on keys compared as they are
        if !not_null && more.is_some() && lu.is_none() && joinable(a, b, false).is_some() {
            if !never_null(right, rp, &k)? && !never_null(r, plan, &l)? {
                nulls.push(left_keys.len());
            }
            not_null = true;
        }
        match joinable(a, b, stored_text) {
            Some(c) if not_null && r.source.borrow().joins_types(a.ty, b.ty) => collations.push(c),
            _ => return Ok(None),
        }
        uppers.push(lu);
        left_keys.push(l);
        right_keys.push(k);
    }
    let mut next = plan.clone();
    // the rows keep the table's columns by name from here on
    if next.columns.is_none() && next.joins.is_empty() {
        next.columns = Some(lcols.iter().map(|c| c.name.clone()).collect());
    }
    next.pending = Some(Rc::new(Pending {
        right: Rc::clone(right),
        right_plan: rp.clone(),
        left_keys,
        right_keys,
        collations,
        uppers,
        rule: JoinRule { kind, nulls },
        name: name.to_string(),
        args: args.to_vec(),
        left_carried: r.carried,
    }));
    Ok(Some(next))
}

/// `Table.ExpandTableColumn(…, name, columns[, new names])` of a folded nested join: a join.
fn fold_expand(r: &Remote, plan: &Plan, p: &Pending, args: &[Value]) -> Res<Option<Plan>> {
    let (Some(Value::Text(name)), Some(cols)) = (args.get(1), names_arg(args.get(2))) else {
        return Ok(None);
    };
    let adds = !matches!(p.rule.kind, JoinKind::Anti | JoinKind::Semi);
    if **name != *p.name || cols.is_empty() || !adds {
        return Ok(None);
    }
    let names = match args.get(3) {
        None | Some(Value::Null) => cols.clone(),
        v => match names_arg(v) {
            Some(n) if n.len() == cols.len() => n,
            _ => return Ok(None),
        },
    };
    let right = visible(&p.right, &p.right_plan)?;
    if !cols.iter().all(|c| right.iter().any(|x| x.name == *c)) {
        return Ok(None);
    }
    let Some((before, left)) = beside(r, plan, &names)? else {
        return Ok(None);
    };
    let columns = cols.into_iter().zip(names).collect();
    Ok(Some(with_join(before, &left, p, p.rule.clone(), columns)))
}

/// The rows of `plan` before its folded nested join, ready for the columns `names` the join adds, and their columns.
fn beside(r: &Remote, plan: &Plan, names: &[String]) -> Res<Option<(Plan, Vec<RemoteColumn>)>> {
    let mut before = Plan {
        pending: None,
        ..plan.clone()
    };
    let left = visible(r, &before)?;
    let taken = |n: &String| left.iter().any(|c| c.name == *n) || plan.computed.iter().any(|c| c.name == *n);
    if names.iter().any(taken) {
        return Ok(None);
    }
    // a column removed before is still one of its table's, where one added under its name (in any
    // case, for a source that knows none) would be ambiguous: the rows so far are read as a table
    let lower = |n: &str| n.to_lowercase();
    let added: Vec<String> = names.iter().map(|n| lower(n)).collect();
    if left.iter().any(|c| added.contains(&lower(&c.name))) {
        return Ok(None);
    }
    let held = match &before.rows {
        Some(o) => over_columns(r, o)?,
        None => r.source.borrow_mut().columns(&r.path).map_err(flow)?,
    };
    if before.union.is_empty() && held.iter().any(|c| added.contains(&lower(&c.name))) {
        match over_rows(r, &before, None)? {
            Some(rows) => before = rows,
            None => return Ok(None),
        }
    }
    Ok(Some((before, left)))
}

/// `Table.AggregateTableColumn(…, name, {{column, function, new name}, …})` of a folded nested join: the joined
/// table's rows grouped by its keys, then joined. A row that matches none has the function of `{null}`: a count
/// of it is 1, of its values 0.
fn fold_aggregated(
    r: &Remote,
    plan: &Plan,
    p: &Pending,
    args: &[Value],
    stored_text: bool,
) -> Res<Option<Plan>> {
    let (Some(Value::Text(name)), Some(Value::List(specs))) = (args.get(1), args.get(2)) else {
        return Ok(None);
    };
    let Some(rows) = r.source.borrow().folds_rows() else {
        return Ok(None);
    };
    let plain = p.collations.iter().all(Option::is_none) && p.uppers.iter().all(Option::is_none);
    if **name != *p.name
        || specs.is_empty()
        || !plain
        || p.rule.kind == JoinKind::Semi
        || same_in_any_case(&p.right_keys)
    {
        return Ok(None);
    }
    let right = visible(&p.right, &p.right_plan)?;
    let mut aggregates: Vec<Aggregate> = Vec::with_capacity(specs.len());
    let mut names = Vec::with_capacity(specs.len());
    // the columns null where no row matches, and what they are there
    let mut counts: [Vec<(String, Pred)>; 2] = Default::default();
    for spec in specs.iter() {
        let Value::List(spec) = spec else {
            return Ok(None);
        };
        let [Value::Text(c), Value::Function(f), Value::Text(n)] = spec.as_slice() else {
            return Ok(None);
        };
        let (Func::Builtin(b), Some(c)) = (&**f, right.iter().find(|x| *x.name == **c)) else {
            return Ok(None);
        };
        let n = n.to_string();
        let function = match b.name {
            "List.Count" => AggFn::Rows,
            of => match list_aggregate(of, c, rows) {
                Some(f) => f,
                None => return Ok(None),
            },
        };
        let null = (n.clone(), Pred::IsNull(n.clone()));
        match (&mut counts, &function) {
            ([zero, _], AggFn::Count(_)) => zero.push(null),
            ([_, one], AggFn::Rows) => one.push(null),
            _ => {}
        }
        aggregates.push(Aggregate {
            name: format!("bicraft_total{}", names.len()),
            function,
        });
        names.push(n);
    }
    if same_in_any_case(&names) {
        return Ok(None);
    }
    let of = if p.right_plan.is_cut() {
        match over_rows(&p.right, &p.right_plan, None)? {
            Some(o) => o,
            None => return Ok(None),
        }
    } else {
        p.right_plan.clone()
    };
    let totals: Vec<String> = aggregates.iter().map(|a| a.name.clone()).collect();
    let groups = Plan {
        given: vec![None; aggregates.len()],
        group: Some(Grouping {
            keys: p.right_keys.clone(),
            aggregates,
        }),
        wide_sums: !stored_text,
        ..of
    };
    let (Some(groups), Some((before, left))) =
        (over_rows(&p.right, &groups, None)?, beside(r, plan, &names)?)
    else {
        return Ok(None);
    };
    if before.queries().saturating_add(groups.queries()) > MAX_OVER {
        return Ok(None);
    }
    let joined = Pending {
        right: Rc::clone(&p.right),
        right_plan: groups,
        left_keys: p.left_keys.clone(),
        right_keys: p.right_keys.clone(),
        collations: p.collations.clone(),
        uppers: p.uppers.clone(),
        rule: p.rule.clone(),
        name: p.name.clone(),
        args: Vec::new(),
        left_carried: p.left_carried,
    };
    let columns = totals.into_iter().zip(names).collect();
    let (mut before, mut rule) = (before, p.rule.clone());
    if rule.kind == JoinKind::Anti {
        // the rows that no group matches, beside which there is none then
        before = with_join(before, &[], &joined, rule.clone(), Vec::new());
        rule.kind = JoinKind::Left;
    }
    let mut next = with_join(before, &left, &joined, rule, columns);
    if matches!(p.rule.kind, JoinKind::Left | JoinKind::Full | JoinKind::Anti) {
        for (columns, n) in counts.into_iter().zip([0, 1]).filter(|(c, _)| !c.is_empty()) {
            let change = Change::Replace {
                columns,
                to: Some(Literal::Int(n)),
            };
            match over_rows(r, &next, Some(change))? {
                Some(o) => next = o,
                None => return Ok(None),
            }
        }
    }
    Ok(Some(next))
}

/// `Table.Join(t, keys, other, keys, JoinKind.Inner)` with a table of nothing but these keys, each once (the *Keep
/// duplicates* window's): the rows of `t` that one of its rows matches.
fn fold_kept(r: &Remote, plan: &Plan, args: &[Value], stored_text: bool) -> Res<Option<Plan>> {
    let (Some(keys), Some(others), Some(Value::Remote(right))) =
        (join_keys(args.get(1)), join_keys(args.get(3)), args.get(2))
    else {
        return Ok(None);
    };
    let Node::Table(of) = &right.node else {
        return Ok(None);
    };
    let inner = matches!(args.get(4), None | Some(Value::Null))
        || matches!(args.get(4), Some(Value::Number(n)) if n.f() == 0.0);
    let more = args.iter().skip(5).any(|a| !a.is_null());
    if keys != others
        || !inner
        || more
        || of.pending.is_some()
        || r.source.borrow().folds_rows().is_none()
        || !r.same_connection(right)
    {
        return Ok(None);
    }
    let columns = rows_columns(right, of)?;
    let once = unique_sets(right, of)?;
    if !columns.iter().all(|c| keys.contains(&c.name))
        || !once.iter().any(|s| s.iter().all(|c| keys.contains(c)))
    {
        return Ok(None);
    }
    let name = Value::Text("bicraft_kept".into());
    let mut join: Vec<Value> = args.iter().take(4).cloned().collect();
    join.extend([name.clone(), Value::num(6.0)]);
    let Some(mut next) = fold_nested_join(r, plan, &join, stored_text)? else {
        return Ok(None);
    };
    let Some(p) = next.pending.take() else {
        return Ok(None);
    };
    Ok(fold_unexpanded(&next, &p, &[Value::Null, name]))
}

/// `Table.FillDown` or `Table.FillUp` of rows whose sort leaves no tie, by columns it does not fill.
fn fold_fill(r: &Remote, plan: &Plan, up: bool, args: &[Value]) -> Res<Option<Plan>> {
    let Some(names) = names_arg(args.get(1)).filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    // the rows keep the order of the values before
    if r.source.borrow().folds_rows().is_none()
        || plan.sort.iter().any(|k| names.contains(&k.column))
        || !total_order(r, plan)?
    {
        return Ok(None);
    }
    let columns = visible(r, plan)?;
    let filled = |n: &String| {
        columns.iter().find(|c| c.name == *n).is_some_and(|c| {
            let whole = numeric(c) || matches!(c.ty, RemoteType::Date | RemoteType::DateTime);
            whole || c.ty == RemoteType::Logical || groupable(c, true)
        })
    };
    if !names.iter().all(filled) || !r.source.borrow_mut().folds_fill().map_err(flow)? {
        return Ok(None);
    }
    let change = Change::Fill {
        columns: names,
        up,
        sort: plan.sort.clone(),
    };
    over_rows(r, plan, Some(change))
}

/// Largest start and step, in size, of an index column numbered by the source: no row goes past 64 bits.
const MOST_INDEX: f64 = 1e6;

/// `Table.AddIndexColumn(t, name, start, step, type)` of rows whose sort leaves no tie, from a whole number by another.
fn fold_index(r: &Remote, plan: &Plan, args: &[Value]) -> Res<Option<Plan>> {
    let Some(Value::Text(name)) = args.get(1) else {
        return Ok(None);
    };
    let number = |at: usize, none: i64| match args.get(at) {
        None | Some(Value::Null) => Some(none),
        Some(Value::Number(n)) if n.f().fract() == 0.0 && n.f().abs() <= MOST_INDEX => Some(n.f() as i64),
        _ => None,
    };
    let given = match args.get(4) {
        None | Some(Value::Null) => MType::facet(Kind::Number, Facet::Int64),
        Some(Value::Type(t)) if t.kind == Kind::Number => (**t).clone(),
        _ => return Ok(None),
    };
    let (Some(start), Some(step)) = (number(2, 0), number(3, 1)) else {
        return Ok(None);
    };
    if step == 0 || r.source.borrow().folds_rows().is_none() || !total_order(r, plan)? {
        return Ok(None);
    }
    // (a source that knows no case takes two such names for one)
    let held = |c: &RemoteColumn| c.name.to_lowercase() == name.to_lowercase();
    if visible(r, plan)?.iter().any(held) || !r.source.borrow_mut().folds_fill().map_err(flow)? {
        return Ok(None);
    }
    let change = Change::Index {
        name: name.to_string(),
        start,
        step,
        sort: plan.sort.clone(),
    };
    let mut next = over_rows(r, plan, Some(change))?;
    if let Some(next) = &mut next {
        next.told.push(Told {
            column: name.to_string(),
            sum: false,
            given: Some(given),
        });
    }
    Ok(next)
}

/// `Table.RemoveColumns` of the column of a folded nested join, never expanded: the rows of the left
/// table, once each, that the join keeps.
fn fold_unexpanded(plan: &Plan, p: &Pending, args: &[Value]) -> Option<Plan> {
    if !missing_is_error(args.get(2)) || names_arg(args.get(1))? != [p.name.clone()] {
        return None;
    }
    let before = Plan {
        pending: None,
        ..plan.clone()
    };
    let kind = match p.rule.kind {
        JoinKind::Left => return Some(before),
        JoinKind::Inner | JoinKind::Semi => JoinKind::Semi,
        JoinKind::Anti => JoinKind::Anti,
        JoinKind::Right | JoinKind::Full | JoinKind::RightAnti => return None,
    };
    let rule = JoinRule {
        kind,
        ..p.rule.clone()
    };
    Some(with_join(before, &[], p, rule, Vec::new()))
}

/// `plan`, whose rows have the columns `left`, with the join `p` adding `columns` (their names in
/// its table, and in the rows).
fn with_join(
    plan: Plan,
    left: &[RemoteColumn],
    p: &Pending,
    rule: JoinRule,
    columns: Vec<(String, String)>,
) -> Plan {
    // a name for each right key that no column of the query has
    let mut taken: Vec<String> = left
        .iter()
        .map(|c| c.name.clone())
        .chain(plan.columns.iter().flatten().cloned())
        .chain(columns.iter().map(|(_, n)| n.clone()))
        .chain(
            plan.joins
                .iter()
                .flat_map(|j| j.keys.iter().map(|k| k.alias.clone())),
        )
        .collect();
    let mut keys = Vec::with_capacity(p.left_keys.len());
    for (i, (l, k)) in p.left_keys.iter().zip(&p.right_keys).enumerate() {
        let mut alias = format!("bicraft_join{}_key{i}", plan.joins.len());
        while taken.contains(&alias) {
            alias.push('_');
        }
        taken.push(alias.clone());
        keys.push(JoinKey {
            left: l.clone(),
            right: k.clone(),
            alias,
            collation: p.collations.get(i).copied().flatten(),
            upper: p.uppers.get(i).copied().flatten(),
        });
    }
    let mut next = plan;
    let at = next.joins.len();
    if !columns.is_empty() {
        next.told.retain(|t| left.iter().any(|c| c.name == t.column));
        next.told.extend(columns.iter().filter_map(|(c, n)| {
            Some(Told {
                column: n.clone(),
                ..p.right_plan.told(c)?.clone()
            })
        }));
    }
    if let Some(rows) = &p.right_plan.rows {
        next.join_rows.push((at, Rc::clone(&p.right), (**rows).clone()));
    }
    if let Some(n) = p.right_plan.limit {
        next.join_limits.push((at, n));
    }
    if rule != JoinRule::default() {
        next.rules.push((at, rule));
    }
    next.joins.push(Join {
        table: p.right.path.clone(),
        filter: p.right_plan.filter.clone(),
        keys,
        columns,
    });
    next
}

/// `Table.AddColumn(t, name, each Text.Upper([c]))` (or of `Text.TrimEnd([c], " ")`, no type)
/// over a text column `c` a join may compare ([`groupable`]), for a caller that stores text as a
/// model does and a source that folds upper-cased join keys ([`Source::folds_upper_key`]): kept
/// as a key a later `Table.NestedJoin` may join on ([`Computed`]).
fn fold_add_column(interp: &mut Interp, r: &Remote, plan: &Plan, args: &[Value]) -> Res<Option<Plan>> {
    if !interp.stored_text
        || !r.source.borrow().folds_upper_key()
        || (plan.limit.is_some() && !r.source.borrow().folds_join_limit())
        || plan.skip > 0
        || !plan.sort.is_empty()
        || plan.pending.is_some()
        || !plan.cube.is_empty()
    {
        return Ok(None);
    }
    let (Some(Value::Text(name)), Some(Value::Function(f))) = (args.get(1), args.get(2)) else {
        return Ok(None);
    };
    if args.get(3).is_some_and(|a| !a.is_null()) {
        return Ok(None);
    }
    let Func::Closure { params, body, env } = &**f else {
        return Ok(None);
    };
    let [param] = params.as_slice() else {
        return Ok(None);
    };
    let Some((column, upper)) = upper_key(interp, body, &param.name, env) else {
        return Ok(None);
    };
    let columns = visible(r, plan)?;
    let text = columns
        .iter()
        .any(|c| c.name == column && c.ty == RemoteType::Text && groupable(c, true));
    if !text || columns.iter().any(|c| *c.name == **name) || plan.computed.iter().any(|c| *c.name == **name) {
        return Ok(None);
    }
    let mut next = plan.clone();
    next.computed.push(Computed {
        name: name.to_string(),
        column,
        upper,
        at: columns.len().saturating_add(plan.computed.len()),
        args: args.to_vec(),
    });
    Ok(Some(next))
}

/// The column and upper-casing of `Text.Upper([c])` or `Text.Upper(Text.TrimEnd([c], " "))`
/// (the library functions themselves) over the row `param`.
fn upper_key(interp: &mut Interp, body: &Expr, param: &str, env: &Env) -> Option<(String, UpperKey)> {
    let Expr::Call(callee, args) = body else {
        return None;
    };
    let [arg] = args.as_slice() else {
        return None;
    };
    if builtin(interp, callee, param, env) != Some("Text.Upper") {
        return None;
    }
    if let Some(c) = field_of(arg, param) {
        return Some((c.to_string(), UpperKey { trim_end: false }));
    }
    let Expr::Call(callee, args) = arg else {
        return None;
    };
    let [field, Expr::Const(Value::Text(chars))] = args.as_slice() else {
        return None;
    };
    if &**chars != " " || builtin(interp, callee, param, env) != Some("Text.TrimEnd") {
        return None;
    }
    Some((field_of(field, param)?.to_string(), UpperKey { trim_end: true }))
}

fn fold_remove(r: &Remote, plan: &Plan, args: &[Value]) -> Res<Option<Plan>> {
    if !missing_is_error(args.get(2)) {
        return Ok(None);
    }
    let Some(removed) = names_arg(args.get(1)) else {
        return Ok(None);
    };
    let cur: Vec<String> = visible(r, plan)?.into_iter().map(|c| c.name).collect();
    if !removed.iter().all(|n| cur.contains(n)) {
        return Ok(None);
    }
    let kept: Vec<String> = cur.into_iter().filter(|c| !removed.contains(c)).collect();
    if !plan.union.is_empty() && kept.is_empty() {
        return Ok(None);
    }
    Ok(Some(Plan {
        union: narrowed(plan, &kept),
        columns: Some(kept),
        ..plan.clone()
    }))
}

fn fold_first(plan: &Plan, args: &[Value]) -> Option<Plan> {
    let Some(Value::Number(n)) = args.get(1) else {
        return None;
    };
    let n = whole(n.f()).and_then(|n| u64::try_from(n).ok())?;
    Some(Plan {
        limit: Some(plan.limit.map_or(n, |l| l.min(n))),
        ..plan.clone()
    })
}

/// The keys of a `Table.Sort` criteria argument naming columns only: `"a"`, `{"a", Order.*}`,
/// `{"a", "b"}`, `{{"a", Order.*}, …}`.
fn sort_keys(v: Option<&Value>) -> Option<Vec<SortKey>> {
    let order = |v: Option<&Value>| match v {
        None | Some(Value::Null) => Some(false),
        Some(Value::Number(n)) if n.f() == 0.0 => Some(false),
        Some(Value::Number(n)) if n.f() == 1.0 => Some(true),
        _ => None,
    };
    let key = |column: &str, descending: bool| SortKey {
        column: column.to_string(),
        descending,
    };
    let one = |x: &Value| -> Option<SortKey> {
        match x {
            Value::Text(t) => Some(key(t, false)),
            Value::List(p) if (1..=2).contains(&p.len()) => match p.first() {
                Some(Value::Text(t)) => Some(key(t, order(p.get(1))?)),
                _ => None,
            },
            _ => None,
        }
    };
    let keys = match v? {
        Value::List(l) if l.len() == 2 && matches!(l.get(1), Some(Value::Number(_))) => vec![one(v?)?],
        Value::List(l) => l.iter().map(one).collect::<Option<Vec<_>>>()?,
        other => vec![one(other)?],
    };
    (!keys.is_empty()).then_some(keys)
}

/// `Table.Sort` by some of `columns`, those of the rows so far.
fn fold_sort(r: &Remote, plan: &Plan, args: &[Value], columns: &[RemoteColumn]) -> Option<Plan> {
    // (a source that sorts groups says so apart: `fold_groups`)
    if plan.is_cut() || !(plan.group.is_some() || r.source.borrow().folds_sort()) {
        return None;
    }
    let keys = sort_keys(args.get(1))?;
    let sortable = |k: &SortKey| {
        columns.iter().find(|c| c.name == k.column).is_some_and(|c| {
            c.comparable && !matches!(c.ty, RemoteType::Text | RemoteType::Any | RemoteType::Binary)
        })
    };
    if !keys.iter().all(sortable) {
        return None;
    }
    // the new keys first, then the earlier ones (a stable sort keeps their order among ties)
    let mut sort: Vec<SortKey> = Vec::with_capacity(keys.len() + plan.sort.len());
    for k in keys.into_iter().chain(plan.sort.iter().cloned()) {
        if !sort.iter().any(|s| s.column == k.column) {
            sort.push(k);
        }
    }
    Some(Plan { sort, ..plan.clone() })
}

/// `name(args)` over the groups of the folded grouping `g` of `plan`, when the source filters,
/// sorts and cuts them ([`Source::folds_having`]): a condition on the groups' columns before any
/// limit, a sort, a row limit.
fn fold_groups(
    interp: &mut Interp,
    r: &Remote,
    plan: &Plan,
    g: &Grouping,
    name: &str,
    args: &[Value],
) -> Res<Option<Plan>> {
    if matches!(name, "Table.RemoveColumns" | "Table.SelectColumns") {
        return Ok(fewer_aggregates(plan, g, name, args));
    }
    let names: Vec<String> = (g.keys.iter())
        .chain(g.aggregates.iter().map(|a| &a.name))
        .cloned()
        .collect();
    if !r.source.borrow().folds_having() || same_in_any_case(&names) {
        return Ok(None);
    }
    Ok(match name {
        "Table.SelectRows" if !plan.is_cut() => {
            let pred = rows_pred(interp, r, args, false, || group_columns(r, plan, g))?;
            pred.filter(|p| r.source.borrow().folds_filter(p)).map(|p| {
                let mut next = plan.clone();
                next.having.push(p);
                next
            })
        }
        "Table.Sort" => {
            let columns = group_columns(r, plan, g)?;
            fold_sort(r, plan, args, &columns)
        }
        "Table.FirstN" => fold_first(plan, args),
        _ => None,
    })
}

/// The groups `g` of `plan` without some of its aggregates, which no condition nor sort on the groups reads: a key left out would
/// leave rows alike.
fn fewer_aggregates(plan: &Plan, g: &Grouping, name: &str, args: &[Value]) -> Option<Plan> {
    if !missing_is_error(args.get(2)) || !plan.having.is_empty() || !plan.sort.is_empty() {
        return None;
    }
    let named = names_arg(args.get(1))?;
    let all = g.keys.iter().chain(g.aggregates.iter().map(|a| &a.name));
    if !named.iter().all(|n| all.clone().any(|x| x == n)) {
        return None;
    }
    let removes = name == "Table.RemoveColumns";
    let kept: Vec<&String> = all.filter(|n| named.contains(n) != removes).collect();
    // (in the order they are in)
    if !g.keys.iter().all(|k| kept.contains(&k)) || !removes && !kept.iter().copied().eq(named.iter()) {
        return None;
    }
    let keeps: Vec<bool> = g.aggregates.iter().map(|a| kept.contains(&&a.name)).collect();
    let mut next = plan.clone();
    let group = next.group.as_mut()?;
    let mut at = keeps.iter().copied();
    group.aggregates.retain(|_| at.next().unwrap_or(true));
    let mut at = keeps.iter().copied();
    next.given.retain(|_| at.next().unwrap_or(true));
    (!(group.keys.is_empty() && group.aggregates.is_empty())).then_some(next)
}

/// The columns of the groups of `g`: its keys, then its aggregates, typed as the source computes
/// them (an aggregate it types otherwise compares with nothing).
fn group_columns(r: &Remote, plan: &Plan, g: &Grouping) -> Res<Vec<RemoteColumn>> {
    let rows = visible(r, plan)?;
    let find = |n: &str| rows.iter().find(|c| c.name == n);
    let mut out: Vec<RemoteColumn> = g.keys.iter().filter_map(|k| find(k).cloned()).collect();
    for a in &g.aggregates {
        let ty = a.function.column_type(&rows);
        out.push(RemoteColumn {
            name: a.name.clone(),
            ty,
            comparable: ty != RemoteType::Any,
            padded_text: false,
            binary_collation: None,
        });
    }
    Ok(out)
}

/// Whether the source groups and compares the values of `c` as M does (a grouping key); with
/// `stored_text`, also text compared exactly up to trailing spaces
/// ([`crate::SourceOptions::stored_text`]), under its own collation or an explicit binary one
/// ([`RemoteColumn::binary_collation`]).
fn groupable(c: &RemoteColumn, stored_text: bool) -> bool {
    if stored_text && (c.padded_text || c.binary_collation.is_some()) && c.ty == RemoteType::Text {
        return true;
    }
    c.comparable
        && matches!(
            c.ty,
            RemoteType::Text
                | RemoteType::Logical
                | RemoteType::Int8
                | RemoteType::Int16
                | RemoteType::Int32
                | RemoteType::Int64
                | RemoteType::Double
                | RemoteType::Decimal
                | RemoteType::Date
        )
}

/// Whole numbers, doubles and decimals (a sum, a minimum).
fn numeric(c: &RemoteColumn) -> bool {
    matches!(
        c.ty,
        RemoteType::Int8
            | RemoteType::Int16
            | RemoteType::Int32
            | RemoteType::Int64
            | RemoteType::Double
            | RemoteType::Decimal
    )
}

/// Whether the aggregate `f` of rows of `columns` may be given the type `ty` over the source's
/// answer: a type of the kind its values have. A type changes no value in M, only how a load
/// writes it, so one that a load rounds to or refuses a fraction in (currency, whole numbers) is
/// refused on a sum whose last digits are the source's: 2.9999999999999996 is not 3 there.
fn may_give(ty: &MType, f: &AggFn, columns: &[RemoteColumn]) -> bool {
    let of = f.column_type(columns);
    match ty.kind {
        Kind::Any => true,
        Kind::Date => of == RemoteType::Date,
        Kind::Number => {
            let whole = matches!(
                of,
                RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64
            );
            let number = whole || matches!(of, RemoteType::Double | RemoteType::Decimal);
            let narrow = !matches!(super::column_type(ty), Ok(Some(DataType::Double)));
            number && (whole || !narrow || !f.is_sum())
        }
        _ => false,
    }
}

fn fold_group(interp: &mut Interp, r: &Remote, plan: &Plan, args: &[Value]) -> Res<Option<Plan>> {
    if plan.is_cut() || !plan.sort.is_empty() || keeps_rows(plan) || !r.source.borrow().folds_group() {
        return Ok(None);
    }
    // GroupKind.Global (the default), no comparer
    let global = match args.get(3) {
        None | Some(Value::Null) => true,
        Some(Value::Number(n)) => n.f() == 1.0,
        _ => false,
    };
    if !global || args.get(4).is_some_and(|a| !a.is_null()) {
        return Ok(None);
    }
    let Some(keys) = names_arg(args.get(1)) else {
        return Ok(None);
    };
    let Some(Value::List(specs)) = args.get(2) else {
        return Ok(None);
    };
    if let Some(counted) = fold_distinct_rows(interp, r, plan, &keys, specs)? {
        return Ok(Some(counted));
    }
    let columns = visible(r, plan)?;
    // (a model holds a moment less finely than a source: a group more of the same moment changes none of its values)
    let moment = |c: &RemoteColumn| interp.stored_text && c.ty == RemoteType::DateTime;
    if !keys.iter().all(|k| {
        columns
            .iter()
            .any(|c| c.name == *k && (groupable(c, interp.stored_text) || moment(c)))
    }) {
        return Ok(None);
    }
    let mut aggregates: Vec<Aggregate> = Vec::with_capacity(specs.len());
    let mut given = Vec::with_capacity(specs.len());
    interp.whole_decimals = whole_decimals(r, plan, &columns)?;
    for spec in specs.iter() {
        let Value::List(items) = spec else {
            return Ok(None);
        };
        let (Some(Value::Text(name)), Some(Value::Function(f))) = (items.first(), items.get(1)) else {
            return Ok(None);
        };
        // the type Power Query's Group By window writes beside each function
        let ty = match (items.len(), items.get(2)) {
            (2, _) | (3, Some(Value::Null)) => None,
            (3, Some(Value::Type(t))) => Some((**t).clone()),
            _ => return Ok(None),
        };
        let name = name.to_string();
        if keys.contains(&name) || aggregates.iter().any(|a| a.name == name) {
            return Ok(None);
        }
        let saved = std::mem::replace(&mut interp.text_order, r.source.borrow().folds_text_order());
        let rows = r.source.borrow().folds_rows().unwrap_or_default();
        let function = aggregate_of(interp, f, &columns, r.source.borrow().folds_products(), rows);
        interp.text_order = saved;
        let Some(function) = function else {
            return Ok(None);
        };
        let taken = |p: &Pred| r.source.borrow().folds_filter(p);
        if ty.as_ref().is_some_and(|t| !may_give(t, &function, &columns))
            || !function.dates().iter().all(taken)
        {
            return Ok(None);
        }
        given.push(ty);
        aggregates.push(Aggregate { name, function });
    }
    if keys.is_empty() && aggregates.is_empty() {
        return Ok(None);
    }
    // the computed keys are not among the groups' columns
    Ok(Some(Plan {
        group: Some(Grouping { keys, aggregates }),
        // (DirectQuery's own groupings, which give no type, take the source's sums and types)
        wide_sums: !interp.stored_text || given.iter().any(Option::is_some),
        given,
        computed: Vec::new(),
        ..plan.clone()
    }))
}

/// The decimals of `columns`, those of the rows of `plan`, that hold whole numbers alone, under their names in it.
fn whole_decimals(r: &Remote, plan: &Plan, columns: &[RemoteColumn]) -> Res<Vec<String>> {
    let decimal = |c: &RemoteColumn| c.ty == RemoteType::Decimal;
    if plan.rows.is_some() || !plan.union.is_empty() || !columns.iter().any(decimal) {
        return Ok(Vec::new());
    }
    let mut source = r.source.borrow_mut();
    let mut out = source.whole_decimals(&r.path).map_err(flow)?;
    // (a joined column may take the name of one of the table's that is not kept)
    out.retain(|c| !plan.joins.iter().any(|j| j.columns.iter().any(|(_, n)| n == c)));
    for (at, j) in plan.joins.iter().enumerate() {
        if plan.joined_rows(at).is_some() {
            continue;
        }
        let of = source.whole_decimals(&j.table).map_err(flow)?;
        let named = j.columns.iter().filter(|(c, _)| of.contains(c));
        out.extend(named.map(|(_, n)| n.clone()));
    }
    Ok(out)
}

/// `Table.Group` whose aggregates each count distinct rows, `Table.RowCount(Table.Distinct(_))` (the
/// Group By window's): the rows of the distinct rows' groups. `None`: another grouping.
fn fold_distinct_rows(
    interp: &mut Interp,
    r: &Remote,
    plan: &Plan,
    keys: &[String],
    specs: &[Value],
) -> Res<Option<Plan>> {
    if r.source.borrow().folds_rows().is_none() || specs.is_empty() {
        return Ok(None);
    }
    let mut aggregates: Vec<Aggregate> = Vec::with_capacity(specs.len());
    let mut given = Vec::with_capacity(specs.len());
    for spec in specs {
        let Value::List(items) = spec else {
            return Ok(None);
        };
        let (Some(Value::Text(name)), Some(Value::Function(f))) = (items.first(), items.get(1)) else {
            return Ok(None);
        };
        let ty = match (items.len(), items.get(2)) {
            (2, _) | (3, Some(Value::Null)) => None,
            (3, Some(Value::Type(t))) if may_give(t, &AggFn::Rows, &[]) => Some((**t).clone()),
            _ => return Ok(None),
        };
        let name = name.to_string();
        let taken = keys.contains(&name) || aggregates.iter().any(|a| a.name == name);
        if taken || !counts_distinct_rows(interp, f) {
            return Ok(None);
        }
        given.push(ty);
        aggregates.push(Aggregate {
            name,
            function: AggFn::Rows,
        });
    }
    // (DirectQuery evaluation counts texts of an exact collation of the source's, or up to trailing spaces)
    let Some(distinct) = fold_distinct(r, plan, None, interp.stored_text)? else {
        return Ok(None);
    };
    let Some(rows) = over(r, &distinct)? else {
        return Ok(None);
    };
    if !keys.iter().all(|k| rows.columns.iter().flatten().any(|c| c == k)) {
        return Ok(None);
    }
    Ok(Some(Plan {
        group: Some(Grouping {
            keys: keys.to_vec(),
            aggregates,
        }),
        wide_sums: true,
        given,
        ..rows
    }))
}

/// Whether `f` is `each Table.RowCount(Table.Distinct(_))`, of the library's functions.
fn counts_distinct_rows(interp: &mut Interp, f: &Func) -> bool {
    let Func::Closure { params, body, env } = f else {
        return false;
    };
    let ([param], Expr::Call(count, of)) = (params.as_slice(), &**body) else {
        return false;
    };
    let [Expr::Call(distinct, of)] = of.as_slice() else {
        return false;
    };
    matches!(of.as_slice(), [Expr::Ident(p)] if *p == param.name)
        && builtin(interp, count, &param.name, env) == Some("Table.RowCount")
        && builtin(interp, distinct, &param.name, env) == Some("Table.Distinct")
}

/// The value `e` (the body of `each …`, row parameter `param`) stands for, when every part of it
/// is a [`RowExpr`]: fields, number constants, `-`, `*`, `??`, `List.Sum({…})`, `if … then …
/// else …`, the divisions that never divide by 0: `a / (if b = 0 then null else b)` and `a /
/// n` by a constant other than 0, `Double.From(e * 10000)` and `Currency.From(
/// Number.RoundAwayFromZero(e) / 10000)` (the library functions themselves).
fn row_of(
    interp: &mut Interp,
    e: &Expr,
    param: &str,
    env: &Env,
    columns: &[RemoteColumn],
) -> Option<RowExpr> {
    if let Some(c) = field_of(e, param) {
        return columns
            .iter()
            .any(|x| x.name == c)
            .then(|| RowExpr::Column(c.to_string()));
    }
    Some(match e {
        Expr::Const(Value::Number(n)) => {
            let x = n.f();
            match whole(x) {
                Some(i) => RowExpr::Int(i),
                None if x.is_finite() => RowExpr::Real(x.to_bits()),
                None => return None,
            }
        }
        Expr::Unary(UnOp::Neg, x) => RowExpr::Neg(Box::new(row_of(interp, x, param, env, columns)?)),
        Expr::Binary(BinOp::Mul, a, b) => RowExpr::Mul(
            Box::new(row_of(interp, a, param, env, columns)?),
            Box::new(row_of(interp, b, param, env, columns)?),
        ),
        Expr::Binary(BinOp::Coalesce, a, b) => RowExpr::Coalesce(
            Box::new(row_of(interp, a, param, env, columns)?),
            Box::new(row_of(interp, b, param, env, columns)?),
        ),
        Expr::If(c, t, f) if matches!(&**f, Expr::Const(Value::Null)) => RowExpr::Where(
            Box::new(cond_of(interp, c, param, env, columns)?),
            Box::new(row_of(interp, t, param, env, columns)?),
        ),
        Expr::If(c, t, f) => RowExpr::If(
            Box::new(cond_of(interp, c, param, env, columns)?),
            Box::new(row_of(interp, t, param, env, columns)?),
            Box::new(row_of(interp, f, param, env, columns)?),
        ),
        Expr::Binary(BinOp::Div, a, b) => {
            let a = row_of(interp, a, param, env, columns)?;
            let b = match &**b {
                // `if y = 0 then null else y`: null for 0, as `NULLIF(y, 0)`
                Expr::If(c, t, f) if matches!(&**t, Expr::Const(Value::Null)) => {
                    let Expr::Binary(BinOp::Eq, y, zero) = &**c else {
                        return None;
                    };
                    let y = row_of(interp, y, param, env, columns)?;
                    if row_of(interp, zero, param, env, columns)? != RowExpr::Int(0)
                        || row_of(interp, f, param, env, columns)? != y
                    {
                        return None;
                    }
                    y
                }
                // a constant other than 0 (M divides by 0 into an infinity, SQL fails)
                b => {
                    let b = row_of(interp, b, param, env, columns)?;
                    b.nonzero_constant().then_some(b)?
                }
            };
            RowExpr::Div(Box::new(a), Box::new(b))
        }
        // `Int64.From([c])` of whole numbers
        Expr::Call(callee, args) if builtin(interp, callee, param, env) == Some("Int64.From") => {
            let [c] = args.as_slice() else {
                return None;
            };
            let c = field_of(c, param)?;
            match columns.iter().find(|x| x.name == c)?.ty {
                RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => {
                    RowExpr::Column(c.to_string())
                }
                RemoteType::Decimal if interp.whole_decimals.iter().any(|x| x == c) => {
                    RowExpr::Whole(c.to_string())
                }
                _ => return None,
            }
        }
        // `Double.From(e * 10000)`: a decimal's ten-thousandths as a double
        Expr::Call(callee, args) if builtin(interp, callee, param, env) == Some("Double.From") => {
            let [Expr::Binary(BinOp::Mul, e, scale)] = args.as_slice() else {
                return None;
            };
            if row_of(interp, scale, param, env, columns)? != RowExpr::Int(10_000) {
                return None;
            }
            RowExpr::Units(Box::new(row_of(interp, e, param, env, columns)?))
        }
        // `Currency.From(Number.RoundAwayFromZero(e) / 10000)`: ten-thousandths rounded half away
        // from zero, as a Currency
        Expr::Call(callee, args) if builtin(interp, callee, param, env) == Some("Currency.From") => {
            let [Expr::Binary(BinOp::Div, rounded, scale)] = args.as_slice() else {
                return None;
            };
            let Expr::Call(round, inner) = &**rounded else {
                return None;
            };
            let [e] = inner.as_slice() else {
                return None;
            };
            if builtin(interp, round, param, env) != Some("Number.RoundAwayFromZero")
                || row_of(interp, scale, param, env, columns)? != RowExpr::Int(10_000)
            {
                return None;
            }
            RowExpr::Round(Box::new(row_of(interp, e, param, env, columns)?))
        }
        // `Record.FieldOrDefault([a = 1, …], [c] ?? "", n)`: the number that goes with a text
        Expr::Call(callee, args) if builtin(interp, callee, param, env) == Some("Record.FieldOrDefault") => {
            let [record, name, other] = args.as_slice() else {
                return None;
            };
            let c = or_empty(name, param)?;
            let col = columns.iter().find(|x| x.name == c)?;
            if col.ty != RemoteType::Text
                || !groupable(col, interp.stored_text)
                || mentions(record, param)
                || mentions(other, param)
            {
                return None;
            }
            let Ok(Value::Record(fields)) = interp.eval(record, env).and_then(Value::check) else {
                return None;
            };
            let number = |v: Value| match v.check() {
                Ok(Value::Number(n)) => whole(n.f()),
                _ => None,
            };
            let other = number(interp.eval(other, env).ok()?)?;
            if fields.names.len() > MAX_IN_VALUES {
                return None;
            }
            let mut of = Vec::with_capacity(fields.names.len());
            for (name, v) in fields.names.iter().zip(fields.values.iter()) {
                of.push((name.to_string(), number(v.clone())?));
            }
            RowExpr::Rank {
                column: c.to_string(),
                of,
                other,
            }
        }
        Expr::Call(callee, args) if builtin(interp, callee, param, env) == Some("List.Sum") => {
            let [Expr::List(items)] = args.as_slice() else {
                return None;
            };
            let mut terms = Vec::with_capacity(items.len());
            for i in items {
                let ListItem::One(x) = i else {
                    return None;
                };
                terms.push(row_of(interp, x, param, env, columns)?);
                if terms.len() > MAX_ROW_NODES {
                    return None;
                }
            }
            RowExpr::Sum(terms)
        }
        _ => return None,
    })
}

/// The condition `e` stands for: `and`, `or`, `not`, comparisons, `x <> null`,
/// `List.Contains({whole numbers}, x)`, `List.Contains({texts}, [c])` of a text column the
/// source compares as M does and a comparison of a column of dates with a date ([`RowCond`]).
fn cond_of(
    interp: &mut Interp,
    e: &Expr,
    param: &str,
    env: &Env,
    columns: &[RemoteColumn],
) -> Option<RowCond> {
    match e {
        Expr::Binary(BinOp::And, a, b) => {
            let mut parts = Vec::new();
            for x in [a, b] {
                match cond_of(interp, x, param, env, columns)? {
                    RowCond::And(v) => parts.extend(v),
                    c => parts.push(c),
                }
            }
            Some(RowCond::And(parts))
        }
        Expr::Binary(BinOp::Or, a, b) => {
            let mut parts = Vec::new();
            for x in [a, b] {
                match cond_of(interp, x, param, env, columns)? {
                    RowCond::Or(v) => parts.extend(v),
                    c => parts.push(c),
                }
            }
            Some(RowCond::Or(parts))
        }
        Expr::Unary(UnOp::Not, x) => Some(RowCond::Not(Box::new(cond_of(interp, x, param, env, columns)?))),
        Expr::Binary(BinOp::Ne, x, null) if matches!(&**null, Expr::Const(Value::Null)) => {
            Some(RowCond::NotNull(row_of(interp, x, param, env, columns)?))
        }
        Expr::Binary(op, a, b) => {
            if let Some(c) = text_cmp(interp, *op, a, b, param, env, columns) {
                return Some(c);
            }
            if let Some(c) = date_cmp(interp, *op, a, b, param, env, columns) {
                return Some(c);
            }
            if *op == BinOp::Eq
                && let Some(c) = same_texts(interp, a, b, param, columns)
            {
                return Some(c);
            }
            Some(RowCond::Compare(
                row_of(interp, a, param, env, columns)?,
                cmp_op(*op)?,
                row_of(interp, b, param, env, columns)?,
            ))
        }
        Expr::Call(callee, args) if builtin(interp, callee, param, env) == Some("List.Contains") => {
            let [list, x] = args.as_slice() else {
                return None;
            };
            if mentions(list, param) {
                return None;
            }
            let Ok(Value::List(items)) = interp.eval(list, env) else {
                return None;
            };
            if items.is_empty() || items.len() > MAX_IN_VALUES {
                return None;
            }
            // texts: of a text column the source groups and compares as M does (a filter's rule)
            if let Some(c) = field_of(x, param) {
                let col = columns.iter().find(|x| x.name == c)?;
                if col.ty == RemoteType::Text {
                    if !groupable(col, interp.stored_text) {
                        return None;
                    }
                    let mut texts = Vec::with_capacity(items.len());
                    for v in items.iter() {
                        let Ok(Value::Text(t)) = v.clone().check() else {
                            return None;
                        };
                        texts.push(t.to_string());
                    }
                    return Some(RowCond::Texts(c.to_string(), texts));
                }
            }
            let mut values = Vec::with_capacity(items.len());
            for v in items.iter() {
                let Ok(Value::Number(n)) = v.clone().check() else {
                    return None;
                };
                values.push(whole(n.f())?);
            }
            Some(RowCond::In(row_of(interp, x, param, env, columns)?, values))
        }
        _ => None,
    }
}

/// `[c] op "t"` (or `"t" op [c]`; `=`, `<`, `<=`, `>`, `>=`) of a text column the source
/// compares exactly and orders ([`crate::connect::Source::folds_text_order`]), for a caller that
/// stores text as a model does: a [`RowCond::TextCmp`].
fn text_cmp(
    interp: &mut Interp,
    op: BinOp,
    a: &Expr,
    b: &Expr,
    param: &str,
    env: &Env,
    columns: &[RemoteColumn],
) -> Option<RowCond> {
    if !(interp.stored_text && interp.text_order) {
        return None;
    }
    let op = cmp_op(op).filter(|o| *o != CmpOp::Ne)?;
    let (c, other, op) = match (field_of(a, param), field_of(b, param)) {
        (Some(c), None) => (c, b, op),
        (None, Some(c)) => (c, a, flip(op)),
        _ => return None,
    };
    if mentions(other, param) {
        return None;
    }
    let col = columns.iter().find(|x| x.name == c)?;
    if col.ty != RemoteType::Text || !groupable(col, true) {
        return None;
    }
    let Ok(Value::Text(t)) = interp.eval(other, env).and_then(Value::check) else {
        return None;
    };
    Some(RowCond::TextCmp(c.to_string(), op, t.to_string()))
}

/// The column `c` of `[c] ?? ""`, `param` being the row.
fn or_empty<'e>(e: &'e Expr, param: &str) -> Option<&'e str> {
    match e {
        Expr::Binary(BinOp::Coalesce, c, empty) if matches!(&**empty, Expr::Const(Value::Text(t)) if t.is_empty()) => {
            field_of(c, param)
        }
        _ => None,
    }
}

/// `([a] ?? "") = ([b] ?? "")` of two text columns the source compares as M does, both under their own
/// collation or under one that is explicit: a [`RowCond::SameTexts`].
fn same_texts(interp: &Interp, a: &Expr, b: &Expr, param: &str, columns: &[RemoteColumn]) -> Option<RowCond> {
    let of = |e| {
        let c = or_empty(e, param)?;
        let col = columns.iter().find(|x| x.name == c)?;
        (col.ty == RemoteType::Text && groupable(col, interp.stored_text)).then_some(col)
    };
    let (a, b) = (of(a)?, of(b)?);
    (a.binary_collation == b.binary_collation).then(|| RowCond::SameTexts(a.name.clone(), b.name.clone()))
}

/// `[c] op #date(y, m, d)` (or the other way round) of a column of dates the source compares as M
/// does: a [`RowCond::DateCmp`].
fn date_cmp(
    interp: &mut Interp,
    op: BinOp,
    a: &Expr,
    b: &Expr,
    param: &str,
    env: &Env,
    columns: &[RemoteColumn],
) -> Option<RowCond> {
    let op = cmp_op(op)?;
    let (c, other, op) = match (field_of(a, param), field_of(b, param)) {
        (Some(c), None) => (c, b, op),
        (None, Some(c)) => (c, a, flip(op)),
        _ => return None,
    };
    let col = columns.iter().find(|x| x.name == c)?;
    if col.ty != RemoteType::Date || mentions(other, param) {
        return None;
    }
    let value = interp.eval(other, env).and_then(Value::check).ok()?;
    match atom(col, op, &value, false, false)? {
        Pred::Compare { value, .. } => Some(RowCond::DateCmp(c.to_string(), op, value)),
        _ => None,
    }
}

/// The name of the library function `callee` evaluates to, when it does not depend on the row.
fn builtin(interp: &mut Interp, callee: &Expr, param: &str, env: &Env) -> Option<&'static str> {
    if mentions(callee, param) {
        return None;
    }
    let Ok(Value::Function(g)) = interp.eval(callee, env) else {
        return None;
    };
    match &*g {
        Func::Builtin(b) => Some(b.name),
        _ => None,
    }
}

/// `Table.TransformRows(_, each e)` over the group `param`, `e` a valid [`RowExpr`] (an
/// [`AggFn::Row`]).
fn rows_of(
    interp: &mut Interp,
    arg: &Expr,
    param: &str,
    env: &Env,
    columns: &[RemoteColumn],
) -> Option<RowExpr> {
    let Expr::Call(callee, args) = arg else {
        return None;
    };
    let [Expr::Ident(table), Expr::Func(params, body)] = args.as_slice() else {
        return None;
    };
    let [row] = params.as_slice() else {
        return None;
    };
    if **table != *param
        || row.ty.is_some()
        || builtin(interp, callee, param, env) != Some("Table.TransformRows")
    {
        return None;
    }
    let e = row_of(interp, body, &row.name, env, columns)?;
    e.kind(&|c| columns.iter().find(|x| x.name == c).map(|x| x.ty))?;
    Some(e)
}

/// The aggregate the `each …` function `f` stands for, when the source computes it as M does
/// (with `products`, also a list function of the rows' values of a [`RowExpr`]; with `rows.median`, the
/// median of a column of whole numbers of at most 32 bits, exact in a double; with `rows.average`, the
/// average of a column of numbers, whose last digit is the source's).
fn aggregate_of(
    interp: &mut Interp,
    f: &Func,
    columns: &[RemoteColumn],
    products: bool,
    rows: RowsFolding,
) -> Option<AggFn> {
    if let Func::Builtin(b) = f {
        return (b.name == "Table.RowCount").then_some(AggFn::Rows);
    }
    let Func::Closure { params, body, env } = f else {
        return None;
    };
    let [param] = params.as_slice() else {
        return None;
    };
    let Expr::Call(callee, call_args) = &**body else {
        return None;
    };
    let [arg] = call_args.as_slice() else {
        return None;
    };
    if mentions(callee, &param.name) {
        return None;
    }
    // the library function itself, not a name the query rebinds
    let Ok(Value::Function(g)) = interp.eval(callee, env) else {
        return None;
    };
    let Func::Builtin(b) = &*g else {
        return None;
    };
    if b.name == "Table.RowCount" {
        return matches!(arg, Expr::Ident(p) if *p == param.name).then_some(AggFn::Rows);
    }
    if products && matches!(arg, Expr::Call(..)) {
        let list = match b.name {
            "List.Sum" => ListFn::Sum,
            "List.Min" => ListFn::Min,
            "List.Max" => ListFn::Max,
            "List.NonNullCount" => ListFn::Count,
            _ => return None,
        };
        return Some(AggFn::Row(list, rows_of(interp, arg, &param.name, env, columns)?));
    }
    let column = field_of(arg, &param.name)?;
    let c = columns.iter().find(|c| c.name == column)?;
    list_aggregate(b.name, c, rows)
}

/// The aggregate the list function `function` of the values of `c` is ([`aggregate_of`]).
fn list_aggregate(function: &str, c: &RemoteColumn, rows: RowsFolding) -> Option<AggFn> {
    let name = c.name.clone();
    let ordered = c.comparable && (numeric(c) || c.ty == RemoteType::Date);
    Some(match function {
        "List.Sum" if numeric(c) => AggFn::Sum(name),
        "List.Min" if ordered => AggFn::Min(name),
        "List.Max" if ordered => AggFn::Max(name),
        "List.Median"
            if rows.median && matches!(c.ty, RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32) =>
        {
            AggFn::Row(ListFn::Median, RowExpr::Column(name))
        }
        "List.Average" if rows.average && numeric(c) => AggFn::Row(ListFn::Average, RowExpr::Column(name)),
        "List.NonNullCount" if !matches!(c.ty, RemoteType::Any | RemoteType::Record | RemoteType::Table) => {
            AggFn::Count(name)
        }
        _ => return None,
    })
}

fn fold_rows(interp: &mut Interp, r: &Remote, plan: &Plan, args: &[Value]) -> Res<Option<Plan>> {
    if plan.is_cut() {
        return Ok(None);
    }
    let own = plan.rows.is_none() && plan.union.is_empty() && plan.joins.is_empty();
    let saved = std::mem::replace(&mut interp.own_columns, own);
    let pred = rows_pred(interp, r, args, false, || visible(r, plan));
    interp.own_columns = saved;
    let Some(pred) = pred? else {
        return Ok(None);
    };
    if !r.source.borrow().folds_filter(&pred) {
        return Ok(None);
    }
    // over a union and before any join, the condition goes into each branch
    if !plan.union.is_empty() && plan.joins.is_empty() {
        let mut union = plan.union.clone();
        for b in &mut union {
            b.filter.push(pred.clone());
        }
        return Ok(Some(Plan {
            union,
            ..plan.clone()
        }));
    }
    let mut filter = plan.filter.clone();
    filter.push(pred);
    Ok(Some(Plan {
        filter,
        ..plan.clone()
    }))
}

/// The filter a `Table.SelectRows` (its arguments `args`) stands for over the `columns`, when it
/// is an `each …` whose every part folds exactly (with `clock_tests`, also the library's clock
/// tests of a date column, [`clock_test`]).
fn rows_pred(
    interp: &mut Interp,
    r: &Remote,
    args: &[Value],
    clock_tests: bool,
    columns: impl FnOnce() -> Res<Vec<RemoteColumn>>,
) -> Res<Option<Pred>> {
    let Some(Value::Function(f)) = args.get(1) else {
        return Ok(None);
    };
    let Func::Closure { params, body, env } = &**f else {
        return Ok(None);
    };
    let [param] = params.as_slice() else {
        return Ok(None);
    };
    let columns = columns()?;
    let saved = std::mem::replace(&mut interp.text_order, r.source.borrow().folds_text_order());
    let any_case = interp.wider_text && r.source.borrow().folds_any_case();
    let any_case = std::mem::replace(&mut interp.any_case, any_case);
    let not = interp.stored_text && r.source.borrow().folds_not();
    let not = std::mem::replace(&mut interp.folds_not, not);
    let moments = interp.stored_text && r.source.borrow().folds_moments();
    let moments = std::mem::replace(&mut interp.folds_moments, moments);
    let pred = predicate(interp, r, body, &param.name, env, &columns, clock_tests);
    interp.text_order = saved;
    interp.any_case = any_case;
    interp.folds_not = not;
    interp.folds_moments = moments;
    let fraction = |v: &Literal| matches!(v, Literal::Fraction { .. });
    Ok(pred.filter(|p| {
        let source = r.source.borrow();
        let moments = source.folds_datetime() || interp.stored_text && source.folds_moments();
        (!p.compares(&Literal::is_datetime) || moments)
            && (!p.compares(&fraction) || r.source.borrow().folds_fractions())
    }))
}

/// The columns of a cube's view, under their names in it, typed and compared as the source's
/// columns of the same dimension or measure.
fn cube_columns(r: &Remote, view: &[CubeColumn]) -> Res<Vec<RemoteColumn>> {
    let all = r.source.borrow_mut().columns(&r.path).map_err(flow)?;
    Ok(view
        .iter()
        .filter_map(|c| {
            let source = match c {
                CubeColumn::Dimension { dimension, .. } => dimension,
                CubeColumn::Measure { measure, .. } => measure,
            };
            all.iter().find(|x| x.name == *source).map(|x| RemoteColumn {
                name: c.name().to_string(),
                ..x.clone()
            })
        })
        .collect())
}

/// The filter `e` (the body of `each …`, row parameter `param`) stands for, when every part of it
/// folds exactly (with `clock_tests`, also the library's clock tests of a date column,
/// [`clock_test`]).
fn predicate(
    interp: &mut Interp,
    r: &Remote,
    e: &Expr,
    param: &str,
    env: &Env,
    columns: &[RemoteColumn],
    clock_tests: bool,
) -> Option<Pred> {
    match e {
        Expr::Binary(BinOp::And, a, b) => {
            let a = predicate(interp, r, a, param, env, columns, clock_tests)?;
            let b = predicate(interp, r, b, param, env, columns, clock_tests)?;
            Some(Pred::And(vec![a, b]))
        }
        // `a or b`, for a caller that stores text as a model does (its runs of texts)
        Expr::Binary(BinOp::Or, a, b) if interp.stored_text => {
            let mut parts = Vec::new();
            for x in [a, b] {
                match predicate(interp, r, x, param, env, columns, clock_tests)? {
                    Pred::Or(v) => parts.extend(v),
                    p => parts.push(p),
                }
            }
            Some(Pred::Or(parts))
        }
        // `p <> true`: the rows `p` does not keep, those it is null for among them
        Expr::Binary(BinOp::Ne, p, t)
            if interp.folds_not
                && matches!(&**t, Expr::Const(Value::Logical(true)))
                && field_of(p, param).is_none() =>
        {
            let p = predicate(interp, r, p, param, env, columns, clock_tests)?;
            Some(Pred::Not(Box::new(p)))
        }
        Expr::Binary(op, a, b) => {
            let op = cmp_op(*op)?;
            if let (Some((x, rounds)), Some((y, too))) =
                (amount_of(interp, a, param, env), amount_of(interp, b, param, env))
                && (rounds || too)
            {
                let mut source = r.source.borrow_mut();
                if !(interp.stored_text && interp.own_columns && source.folds_columns()) {
                    return None;
                }
                let cents = source.cents(&r.path).ok()?;
                let held = |c: &str, rounds: bool| !rounds || cents.iter().any(|x| x == c);
                return (held(x, rounds) && held(y, too))
                    .then(|| two_columns(columns, x, op, y, true))
                    .flatten();
            }
            let (column, other, op) = match (field_of(a, param), field_of(b, param)) {
                (Some(c), None) => (c, b, op),
                (None, Some(c)) => (c, a, flip(op)),
                (Some(a), Some(b)) if r.source.borrow().folds_columns() => {
                    return two_columns(columns, a, op, b, interp.stored_text);
                }
                _ => return None,
            };
            if mentions(other, param) {
                return None;
            }
            let col = columns.iter().find(|c| c.name == column)?;
            let value = interp.eval(other, env).ok()?;
            if let Value::DateTime(t) = value
                && interp.folds_moments
                && col.ty == RemoteType::DateTime
            {
                return Some(Pred::Compare {
                    column: col.name.clone(),
                    op,
                    value: datetime_literal(t, None)?,
                });
            }
            atom(col, op, &value, interp.stored_text, interp.text_order)
        }
        // `List.Contains({…}, [column])`, the library function itself
        Expr::Call(callee, call_args) => {
            if clock_tests && let Some(p) = clock_test(interp, callee, call_args, param, env, columns) {
                return Some(p);
            }
            if interp.any_case && call_args.len() == 3 {
                return any_case(interp, callee, call_args, param, env, columns);
            }
            let [list, field] = call_args.as_slice() else {
                return None;
            };
            let column = field_of(field, param)?;
            if mentions(callee, param) || mentions(list, param) {
                return None;
            }
            let Ok(Value::Function(g)) = interp.eval(callee, env) else {
                return None;
            };
            if !matches!(&*g, Func::Builtin(b) if b.name == "List.Contains") {
                return None;
            }
            let col = columns.iter().find(|c| c.name == column)?;
            if let Expr::Call(of, args) = list
                && builtin(interp, of, param, env) == Some("Table.Column")
            {
                return among(interp, r, col, args, env);
            }
            let Ok(Value::List(items)) = interp.eval(list, env) else {
                return None;
            };
            if items.is_empty() || items.len() > MAX_IN_VALUES {
                return None;
            }
            let mut values = Vec::with_capacity(items.len());
            let mut collated = None;
            for v in items.iter() {
                let v = v.clone().check().ok()?;
                let value = match atom(col, CmpOp::Eq, &v, interp.stored_text, false)? {
                    Pred::Compare { value, .. } => value,
                    Pred::Collated { collation, pred } => match *pred {
                        Pred::Compare { value, .. } => {
                            collated = Some(collation);
                            value
                        }
                        _ => return None,
                    },
                    _ => return None,
                };
                values.push(value);
            }
            let pred = Pred::In {
                column: column.to_string(),
                values,
            };
            Some(match collated {
                Some(collation) => Pred::Collated {
                    collation,
                    pred: Box::new(pred),
                },
                None => pred,
            })
        }
        _ => None,
    }
}

/// `[left] op [right]` of two columns of whole numbers or of two of dates; for a caller that stores what it reads as a model does
/// (`stored`), of any two of numbers, whole numbers past a double's told apart. A null is equal to a null, and neither before nor
/// after anything.
fn two_columns(columns: &[RemoteColumn], left: &str, op: CmpOp, right: &str, stored: bool) -> Option<Pred> {
    let of = |name: &str| columns.iter().find(|c| c.name == name && c.comparable);
    let (a, b) = (of(left)?, of(right)?);
    let small = |t: &RemoteType| matches!(t, RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32);
    let exact = |t: &RemoteType| small(t) || stored && matches!(t, RemoteType::Int64 | RemoteType::Decimal);
    let alike = exact(&a.ty) && exact(&b.ty)
        || a.ty == RemoteType::Date && b.ty == RemoteType::Date
        || stored && a.ty == RemoteType::Double && b.ty == RemoteType::Double;
    if !alike {
        return None;
    }
    let (left, right) = (left.to_string(), right.to_string());
    let one_null =
        |x: &String, y: &String| Pred::And(vec![Pred::IsNull(x.clone()), Pred::NotNull(y.clone())]);
    let nulls = match op {
        CmpOp::Eq => vec![Pred::And(vec![
            Pred::IsNull(left.clone()),
            Pred::IsNull(right.clone()),
        ])],
        CmpOp::Ne => vec![one_null(&left, &right), one_null(&right, &left)],
        _ => Vec::new(),
    };
    let held = Pred::Columns { left, op, right };
    Some(match nulls.is_empty() {
        true => held,
        false => Pred::Or(std::iter::once(held).chain(nulls).collect()),
    })
}

/// `List.Contains(Table.Column(rows, key), [column])`, `args` being those of `Table.Column` and `rows` a table of the
/// connection of `r` with nothing but conditions, which keep no null key: a [`Pred::Among`].
fn among(interp: &mut Interp, r: &Remote, col: &RemoteColumn, args: &[Expr], env: &Env) -> Option<Pred> {
    let [rows, Expr::Const(Value::Text(key))] = args else {
        return None;
    };
    let Ok(Value::Remote(of)) = interp.eval(rows, env) else {
        return None;
    };
    let Node::Table(plan) = &of.node else {
        return None;
    };
    let plain = !plan.is_cut()
        && !plan.fixed
        && plan.group.is_none()
        && plan.rows.is_none()
        && plan.pending.is_none()
        && plan.joins.is_empty()
        && plan.union.is_empty()
        && plan.cube.is_empty()
        && plan.computed.is_empty();
    if !plain || !r.same_connection(&of) || !plan.filter.iter().any(|p| refuses_null(p, key)) {
        return None;
    }
    let columns = r.source.borrow_mut().columns(&of.path).ok()?;
    joinable(col, columns.iter().find(|c| *c.name == **key)?, false)?;
    let table = r.source.borrow_mut().named_within(&of.path).ok()??;
    Some(Pred::Among {
        column: col.name.clone(),
        table,
        key: key.to_string(),
        columns,
        filter: plan.filter.clone(),
    })
}

/// Whether `e` is the library's `Comparer.OrdinalIgnoreCase`.
fn ignores_case(interp: &mut Interp, e: &Expr, param: &str, env: &Env) -> bool {
    if mentions(e, param) {
        return false;
    }
    let Ok(Value::Function(f)) = interp.eval(e, env) else {
        return false;
    };
    matches!(
        &*f,
        Func::Native(Native::Comparer {
            ignore_case: true,
            culture: None
        })
    )
}

/// `List.Contains({texts}, Text.TrimEnd([column], " "), Comparer.OrdinalIgnoreCase)`, the library
/// functions themselves, of a text column the source compares exactly: [`Pred::AnyCase`], which keeps
/// every text beyond ASCII, those of the list among them.
fn any_case(
    interp: &mut Interp,
    callee: &Expr,
    args: &[Expr],
    param: &str,
    env: &Env,
    columns: &[RemoteColumn],
) -> Option<Pred> {
    let [list, Expr::Call(trim, of), comparer] = args else {
        return None;
    };
    let [field, Expr::Const(Value::Text(chars))] = of.as_slice() else {
        return None;
    };
    if &**chars != " "
        || builtin(interp, callee, param, env) != Some("List.Contains")
        || builtin(interp, trim, param, env) != Some("Text.TrimEnd")
        || mentions(list, param)
        || !ignores_case(interp, comparer, param, env)
    {
        return None;
    }
    let column = field_of(field, param)?;
    let col = columns.iter().find(|c| c.name == column)?;
    if col.ty != RemoteType::Text || !groupable(col, true) {
        return None;
    }
    let Ok(Value::List(items)) = interp.eval(list, env) else {
        return None;
    };
    if items.len() > MAX_IN_VALUES {
        return None;
    }
    let mut values = Vec::with_capacity(items.len());
    for v in items.iter() {
        let Value::Text(t) = v.clone().check().ok()? else {
            return None;
        };
        if t.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            values.push(t.trim_end_matches(' ').to_string());
        }
    }
    Some(Pred::AnyCase {
        column: column.to_string(),
        values,
        collation: col.binary_collation.filter(|_| !col.comparable),
    })
}

/// `Date.IsInPreviousNDays([column], n)` and the library's other clock tests
/// (`Date.IsInCurrentMonth([column])`, …) of a date column the source compares as M does: the
/// days the test keeps under the evaluation's clock (`super::lib::clock::test_days`), as `>=` and
/// `<=` comparisons (no day: two comparisons no date meets). Only for a source whose filter is
/// read once, as the query runs (a report's dates): the days are the clock's of this evaluation.
fn clock_test(
    interp: &mut Interp,
    callee: &Expr,
    args: &[Expr],
    param: &str,
    env: &Env,
    columns: &[RemoteColumn],
) -> Option<Pred> {
    let (field, count) = match args {
        [field] => (field, None),
        [field, count] => (field, Some(count)),
        _ => return None,
    };
    let column = field_of(field, param)?;
    let col = columns.iter().find(|c| c.name == column)?;
    if col.ty != RemoteType::Date {
        return None;
    }
    let name = builtin(interp, callee, param, env)?;
    let count = match count {
        None => None,
        Some(e) if !mentions(e, param) => Some(interp.eval(e, env).and_then(Value::check).ok()?),
        Some(_) => return None,
    };
    let (first, last) = super::lib::clock::test_days(interp, name, count.as_ref())?;
    let bound = |op: CmpOp, day: i64| atom(col, op, &Value::Date(day), false, false);
    let parts = if first > last {
        vec![
            bound(CmpOp::Ge, MIN_DAY.saturating_add(1))?,
            bound(CmpOp::Le, MIN_DAY)?,
        ]
    } else {
        let mut parts = Vec::with_capacity(2);
        if first > MIN_DAY {
            parts.push(bound(CmpOp::Ge, first)?);
        }
        if last < MAX_DAY {
            parts.push(bound(CmpOp::Le, last)?);
        }
        parts
    };
    (!parts.is_empty()).then_some(Pred::And(parts))
}

fn cmp_op(op: BinOp) -> Option<CmpOp> {
    Some(match op {
        BinOp::Eq => CmpOp::Eq,
        BinOp::Ne => CmpOp::Ne,
        BinOp::Lt => CmpOp::Lt,
        BinOp::Le => CmpOp::Le,
        BinOp::Gt => CmpOp::Gt,
        BinOp::Ge => CmpOp::Ge,
        _ => return None,
    })
}

fn flip(op: CmpOp) -> CmpOp {
    match op {
        CmpOp::Lt => CmpOp::Gt,
        CmpOp::Le => CmpOp::Ge,
        CmpOp::Gt => CmpOp::Lt,
        CmpOp::Ge => CmpOp::Le,
        o => o,
    }
}

/// `[column]` (that is `param[column]`).
fn field_of<'e>(e: &'e Expr, param: &str) -> Option<&'e str> {
    match e {
        Expr::Field(target, name, false) => match &**target {
            Expr::Ident(p) if &**p == param => Some(name),
            _ => None,
        },
        _ => None,
    }
}

/// The field of the row that `e` reads, itself or rounded to four decimals (`Currency.From`, and `true`).
fn amount_of<'e>(interp: &mut Interp, e: &'e Expr, param: &str, env: &Env) -> Option<(&'e str, bool)> {
    if let Some(c) = field_of(e, param) {
        return Some((c, false));
    }
    let Expr::Call(callee, args) = e else { return None };
    let [arg] = args.as_slice() else { return None };
    let c = field_of(arg, param)?;
    (builtin(interp, callee, param, env) == Some("Currency.From")).then_some((c, true))
}

/// One comparison, when the source evaluates it as M does (with `stored_text`, also an equality
/// of text compared exactly up to trailing spaces, under its own collation or an explicit binary
/// one: [`Pred::Collated`]; with `text_order` too, an order comparison of such a text, in the
/// source's binary order: [`crate::connect::Source::folds_text_order`]).
fn atom(col: &RemoteColumn, op: CmpOp, value: &Value, stored_text: bool, text_order: bool) -> Option<Pred> {
    let column = col.name.clone();
    let equality = matches!(op, CmpOp::Eq | CmpOp::Ne);
    if value.is_null() {
        return match op {
            CmpOp::Eq => Some(Pred::IsNull(column)),
            CmpOp::Ne => Some(Pred::NotNull(column)),
            _ => None,
        };
    }
    let text = stored_text && col.ty == RemoteType::Text;
    let collation = col.binary_collation.filter(|_| text && !col.comparable);
    if !col.comparable && !(text && col.padded_text) && collation.is_none() {
        return None;
    }
    let literal = match (col.ty, value) {
        (RemoteType::Text, Value::Text(t)) if equality || (text && text_order) => {
            Literal::Text(t.to_string())
        }
        (RemoteType::Logical, Value::Logical(b)) if equality => Literal::Logical(*b),
        (
            RemoteType::Int8
            | RemoteType::Int16
            | RemoteType::Int32
            | RemoteType::Int64
            | RemoteType::Decimal
            | RemoteType::Double,
            Value::Number(n),
        ) => {
            let x = n.f();
            if x.is_nan() || x.abs() > MAX_EXACT {
                return None;
            }
            match whole(x) {
                Some(n) => Literal::Int(n),
                None if stored_text && x.is_finite() => Literal::Fraction {
                    digits: format!("{x:?}"),
                    float: col.ty == RemoteType::Double,
                },
                None => return None,
            }
        }
        (RemoteType::Date, Value::Date(d)) => {
            let (y, m, dd) = crate::value::civil_from_days(d.checked_add(crate::value::OLE_EPOCH)?);
            Literal::Date {
                year: i32::try_from(y).ok()?,
                month: u8::try_from(m).ok()?,
                day: u8::try_from(dd).ok()?,
            }
        }
        // a `datetime` against a `datetime` column, a `datetimezone` against a `datetimezone`
        // one (M compares the other pairs as never equal, or fails): [`Source::folds_datetime`]
        (RemoteType::DateTime, Value::DateTime(t)) => datetime_literal(*t, None)?,
        (RemoteType::DateTimeZone, Value::DateTimeZone(t, offset)) => {
            datetime_literal(*t, Some(i16::try_from(*offset).ok()?))?
        }
        (RemoteType::Time, Value::Time(t)) => Literal::Time(time_millis(*t)?),
        // a comparable column of no type is a duration one ([`Source::durations`])
        (RemoteType::Any, Value::Duration(t)) => Literal::Duration(whole_millis(*t)?),
        _ => return None,
    };
    let pred = Pred::Compare {
        column,
        op,
        value: literal,
    };
    Some(match collation {
        Some(collation) => Pred::Collated {
            collation,
            pred: Box::new(pred),
        },
        None => pred,
    })
}

/// Ticks as milliseconds; `None` when there are digits below one.
fn whole_millis(t: i64) -> Option<i64> {
    (t % TICKS_PER_MS == 0).then_some(t / TICKS_PER_MS)
}

/// A `time` (ticks since midnight) in milliseconds; `None` when there are digits below one.
fn time_millis(t: i64) -> Option<u32> {
    u32::try_from(whole_millis(t)?).ok()
}

/// A `datetime` (ticks since 1899-12-30T00:00, local for a `datetimezone` of offset
/// `offset_minutes`) as a [`Literal::DateTime`]; `None` for digits below the millisecond, which the literal
/// has no place for.
fn datetime_literal(t: i64, offset_minutes: Option<i16>) -> Option<Literal> {
    if t % TICKS_PER_MS != 0 {
        return None;
    }
    let day = t.div_euclid(TICKS_PER_DAY);
    let millis = u32::try_from(t.rem_euclid(TICKS_PER_DAY) / TICKS_PER_MS).ok()?;
    let (y, m, d) = crate::value::civil_from_days(day.checked_add(crate::value::OLE_EPOCH)?);
    Some(Literal::DateTime {
        year: i32::try_from(y).ok()?,
        month: u8::try_from(m).ok()?,
        day: u8::try_from(d).ok()?,
        millis,
        offset_minutes,
    })
}

/// Whether `e` refers to the name `name` anywhere (conservatively: shadowing is ignored).
fn mentions(e: &Expr, name: &str) -> bool {
    let m = |x: &Expr| mentions(x, name);
    match e {
        Expr::Const(_) | Expr::NotImplemented | Expr::StepCycle => false,
        Expr::Ident(n) | Expr::Inclusive(n) => &**n == name,
        Expr::HidesOwnName(x) => m(x),
        Expr::Let(b, body) => b.iter().any(|(_, x)| m(x)) || m(body),
        Expr::Record(b) => b.iter().any(|(_, x)| m(x)),
        Expr::If(c, t, f) => m(c) || m(t) || m(f),
        // (a parameter of that name hides it)
        Expr::Func(params, body) => params.iter().all(|p| *p.name != *name) && m(body),
        Expr::Call(f, args) => m(f) || args.iter().any(m),
        Expr::Field(t, ..) | Expr::Project(t, ..) => m(t),
        Expr::Item(a, b, _) | Expr::Meta(a, b) => m(a) || m(b),
        Expr::List(items) => items.iter().any(|i| match i {
            ListItem::One(x) => m(x),
            ListItem::Range(a, b) => m(a) || m(b),
        }),
        Expr::Unary(_, x) | Expr::Error(x) => m(x),
        Expr::Binary(_, a, b) => m(a) || m(b),
        Expr::Is(x, t) | Expr::As(x, t) => m(x) || type_mentions(t, name),
        Expr::Type(t) => type_mentions(t, name),
        Expr::Try(x, h) => {
            m(x) || match h {
                Handler::None => false,
                Handler::Otherwise(o) => m(o),
                Handler::Catch(_, body) => m(body),
            }
        }
    }
}

fn type_mentions(t: &TypeExpr, name: &str) -> bool {
    match t {
        TypeExpr::Prim(_) => false,
        TypeExpr::Nullable(t) | TypeExpr::List(t) | TypeExpr::Table(t) => type_mentions(t, name),
        TypeExpr::Record(fields, _) => fields.iter().any(|(_, t, _)| type_mentions(t, name)),
        TypeExpr::Function(p, r) => type_mentions(p, name) || type_mentions(r, name),
        TypeExpr::Expr(e) => mentions(e, name),
    }
}
