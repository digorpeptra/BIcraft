//! The data privacy firewall (`firewall.rs`): which combinations of sources at which levels are
//! refused, and that a refused request never reaches its source (the fake connectors' logs).

use std::sync::{Arc, Mutex};

use super::*;
use crate::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, Connectors, NavEntry, RemoteColumn, RemoteQuery,
    RemoteRows, RemoteType, RemoteValue, Source,
};
use crate::privacy::{Level, Privacy, SourceLevel, may_send, normalize};

/// What the fake sources were sent.
type Log = Arc<Mutex<Vec<String>>>;

/// `Web.Contents(url)`: answers `ok` and logs the URL.
struct FakeWeb(Log);

impl Connector for FakeWeb {
    fn name(&self) -> &'static str {
        "web"
    }
    fn handles(&self, function: &str) -> bool {
        function == "Web.Contents"
    }
    fn open(&self, _: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Err(ConnectError::new(ConnectErrorKind::Unsupported, "binary only"))
    }
    fn returns_binary(&self, _: &str) -> bool {
        true
    }
    fn contents(&self, _: &str, args: &[Arg], _: usize) -> Result<Vec<u8>, ConnectError> {
        if let Some(Arg::Text(u)) = args.first() {
            self.0.lock().unwrap().push(u.clone());
        }
        Ok(b"ok".to_vec())
    }
}

/// `Sql.Database(server, db)`: one table `dbo.t` with a text column `name`; logs every query.
struct FakeSql(Log);

impl Connector for FakeSql {
    fn name(&self) -> &'static str {
        "sqlserver"
    }
    fn handles(&self, function: &str) -> bool {
        function == "Sql.Database"
    }
    fn open(&self, _: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Ok(Box::new(SqlSource(Arc::clone(&self.0))))
    }
}

struct SqlSource(Log);

fn name_column() -> Vec<RemoteColumn> {
    vec![RemoteColumn {
        name: "name".into(),
        ty: RemoteType::Text,
        comparable: true,
        padded_text: false,
        binary_collation: None,
    }]
}

impl Source for SqlSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        _: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        self.0.lock().unwrap().push(format!("lookup {path:?} {name}"));
        Ok(Some(NavEntry {
            name: name.into(),
            kind: "Table".into(),
            leaf: true,
            fields: Vec::new(),
        }))
    }
    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(Vec::new())
    }
    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(name_column())
    }
    fn fetch(&mut self, q: &RemoteQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        self.0.lock().unwrap().push(format!("query {q:?}"));
        Ok(RemoteRows {
            columns: name_column(),
            rows: vec![vec![RemoteValue::Text("a".into())]],
        })
    }
}

/// A folder holding `secret.txt` (`SECRET42`), the options with both fake connectors and the
/// firewall on, the web log and the SQL log.
struct Setup {
    _tmp: crate::tempdir::TempDir,
    folder: String,
    opts: SourceOptions,
    web: Log,
    sql: Log,
}

const WEB: &str = "https://w.example/api";

fn setup(file: Option<Level>, web: Option<Level>, sql: Option<Level>) -> Setup {
    let tmp = crate::tempdir::TempDir::new("firewall");
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("secret.txt"), "SECRET42").unwrap();
    let folder = root.to_string_lossy().to_string();
    let web_log: Log = Arc::default();
    let sql_log: Log = Arc::default();
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(FakeWeb(Arc::clone(&web_log))));
    connectors.push(Arc::new(FakeSql(Arc::clone(&sql_log))));
    let mut levels = Vec::new();
    for (kind, source, level) in [
        ("file", folder.as_str(), file),
        ("web", WEB, web),
        ("sqlserver", "Srv", sql),
    ] {
        if let Some(level) = level {
            levels.push(SourceLevel {
                kind: kind.into(),
                source: normalize(kind, source),
                level,
            });
        }
    }
    let opts = SourceOptions {
        file_roots: vec![root.clone()],
        connectors,
        privacy: Privacy {
            enforce: true,
            levels,
            query: "Q".into(),
        },
        ..SourceOptions::default()
    };
    Setup {
        _tmp: tmp,
        folder,
        opts,
        web: web_log,
        sql: sql_log,
    }
}

fn secret(s: &Setup) -> String {
    format!(
        "Text.FromBinary(File.Contents(\"{}\"))",
        std::path::Path::new(&s.folder)
            .join("secret.txt")
            .to_string_lossy()
    )
}

fn firewall_error(r: Result<TableData, Error>) -> String {
    match r {
        Err(Error::Evaluation { reason, message }) if reason == "Formula.Firewall" => message,
        other => panic!("expected a firewall error, got {other:?}"),
    }
}

const LEVELS: [Option<Level>; 5] = [
    None,
    Some(Level::None),
    Some(Level::Public),
    Some(Level::Organizational),
    Some(Level::Private),
];

#[test]
fn a_file_value_reaches_a_web_request_only_when_the_levels_allow_it() {
    for file in LEVELS {
        for web in LEVELS {
            let s = setup(file, web, None);
            // the URL is built in a step that references the step reading the file
            let e = format!(
                "let K = {}, R = Web.Contents(\"{WEB}?q=\" & K) in #table({{\"n\"}}, {{{{Binary.Length(R)}}}})",
                secret(&s)
            );
            let r = load_m_with(&e, &s.opts);
            let sent = s.web.lock().unwrap().clone();
            // (one partition: with a level each, data must be allowed both ways)
            let set = |l: Option<Level>| !matches!(l, None | Some(Level::None));
            let both = set(file) && set(web);
            if may_send(file, web) && (!both || may_send(web, file)) {
                assert!(r.is_ok(), "{file:?} -> {web:?}: {r:?}");
                assert_eq!(sent, vec![format!("{WEB}?q=SECRET42")], "{file:?} -> {web:?}");
            } else {
                let m = firewall_error(r);
                let why = if file.is_none() {
                    "Query 'Q' (step 'R') combines data sources, and information about data privacy is required"
                } else if both {
                    "Query 'Q' (step 'R') is accessing data sources that have privacy levels which cannot be used together"
                } else {
                    "Query 'Q' (step 'R') references other queries or steps"
                };
                assert!(m.contains(why), "{file:?} -> {web:?}: {m}");
                assert!(sent.is_empty(), "{file:?} -> {web:?}: refused but sent {sent:?}");
            }
        }
    }
}

#[test]
fn sources_read_in_one_step_are_refused_with_the_combination_error() {
    let s = setup(Some(Level::Private), Some(Level::Public), None);
    let e = format!(
        "let R = Web.Contents(\"{WEB}?q=\" & {}) in #table({{\"n\"}}, {{{{Binary.Length(R)}}}})",
        secret(&s)
    );
    let m = firewall_error(load_m_with(&e, &s.opts));
    assert!(
        m.contains("Query 'Q' (step 'R') is accessing data sources that have privacy levels which cannot be used together"),
        "{m}"
    );
    assert!(s.web.lock().unwrap().is_empty());
}

/// One step may read two sources only when data may go both ways between them, whichever it
/// reads first; two steps of one query that reference no other query are one partition, and as one step
/// (Learn, *Behind the scenes of the Data Privacy Firewall*, "Grouping").
#[test]
fn one_step_reads_only_sources_that_may_exchange_data() {
    let read = |s: &Setup, first_file: bool| {
        let (f, w) = (secret(s), format!("Text.FromBinary(Web.Contents(\"{WEB}\"))"));
        let (a, b) = if first_file { (f, w) } else { (w, f) };
        format!("let R = {a} & {b} in #table({{\"n\"}}, {{{{R}}}})")
    };
    for (file, web, allowed) in [
        (Level::Public, Level::Public, true),
        (Level::Organizational, Level::Organizational, true),
        (Level::Public, Level::Organizational, false),
        (Level::Public, Level::Private, false),
        (Level::Private, Level::Private, false),
    ] {
        for first_file in [true, false] {
            let s = setup(Some(file), Some(web), None);
            let r = load_m_with(&read(&s, first_file), &s.opts);
            if allowed {
                assert!(r.is_ok(), "{file:?} {web:?} {first_file}: {r:?}");
            } else {
                let m = firewall_error(r);
                assert!(
                    m.contains("(step 'R') is accessing data sources that have privacy levels which cannot be used together"),
                    "{m}"
                );
            }
        }
    }
    for (file, web, allowed) in [
        (Level::Public, Level::Public, true),
        (Level::Organizational, Level::Organizational, true),
        (Level::Organizational, Level::Public, false),
        (Level::Public, Level::Organizational, false),
        (Level::Private, Level::Private, false),
    ] {
        for order in [
            "Binary.Length(W) + Text.Length(F)",
            "Text.Length(F) + Binary.Length(W)",
        ] {
            let mut s = setup(Some(file), Some(web), None);
            let steps = format!("let W = Web.Contents(\"{WEB}\"), F = {}", secret(&s));
            let one = format!("{steps} in #table({{\"n\"}}, {{{{{order}}}}})");
            let r = load_m_with(&one, &s.opts);
            if allowed {
                assert!(r.is_ok(), "{file:?} {web:?} {order}: {r:?}");
            } else {
                let m = firewall_error(r);
                assert!(
                    m.contains("cannot be used together"),
                    "{file:?} {web:?} {order}: {m}"
                );
            }
            // each in a query of its own, a third combines what they read, beside steps of its own
            s.opts.shared = vec![
                ("Web1".into(), format!("Web.Contents(\"{WEB}\")")),
                ("File1".into(), secret(&s)),
            ];
            let apart = format!("let W = Web1, F = File1, N = 1 in #table({{\"n\"}}, {{{{{order} + N}}}})");
            load_m_with(&apart, &s.opts).unwrap_or_else(|e| panic!("{file:?} {web:?}: {e:?}"));
            // a step that references another query is no part of the query's own partition
            let beside = format!(
                "let W = Web1, F = {} in #table({{\"n\"}}, {{{{{order}}}}})",
                secret(&s)
            );
            load_m_with(&beside, &s.opts).unwrap_or_else(|e| panic!("{file:?} {web:?} {order}: {e:?}"));
        }
    }
}

#[test]
fn a_private_value_never_folds_into_a_less_private_source() {
    let query = |s: &Setup| {
        format!(
            "let K = {}, S = Sql.Database(\"Srv\", \"db\"), T = S{{[Name = \"t\"]}}[Data], \
             F = Table.SelectRows(T, each [name] = K) in F",
            secret(s)
        )
    };
    for (file, sql, allowed) in [
        (Level::Private, Level::Public, false),
        (Level::Private, Level::Private, false),
        (Level::Organizational, Level::Public, false),
        (Level::Organizational, Level::Organizational, true),
        (Level::Public, Level::Private, false),
    ] {
        let s = setup(Some(file), None, Some(sql));
        let r = load_m_with(&query(&s), &s.opts);
        let log = s.sql.lock().unwrap().join("\n");
        if allowed {
            assert!(r.is_ok(), "{file:?} -> {sql:?}: {r:?}");
            assert!(log.contains("SECRET42"), "the filter folds: {log}");
        } else {
            firewall_error(r);
            assert!(!log.contains("SECRET42"), "{file:?} -> {sql:?}: {log}");
            assert!(!log.contains("query"), "no query is sent: {log}");
        }
    }
    // the value in a query of its own, whose data goes where its level lets it
    for (file, sql, allowed) in [
        (Level::Private, Level::Public, false),
        (Level::Private, Level::Private, false),
        (Level::Organizational, Level::Public, false),
        (Level::Organizational, Level::Organizational, true),
        (Level::Public, Level::Private, true),
    ] {
        let mut s = setup(Some(file), None, Some(sql));
        s.opts.shared = vec![("K".into(), secret(&s))];
        let r = load_m_with(
            "let T = Sql.Database(\"Srv\", \"db\"){[Name = \"t\"]}[Data] in Table.SelectRows(T, each [name] = K)",
            &s.opts,
        );
        let log = s.sql.lock().unwrap().join("\n");
        assert_eq!(log.contains("SECRET42"), allowed, "{file:?} -> {sql:?}: {log}");
        assert_eq!(r.is_ok(), allowed, "{file:?} -> {sql:?}: {r:?}");
    }
    // with the levels ignored the same query folds the value
    let mut s = setup(Some(Level::Private), None, Some(Level::Public));
    s.opts.privacy.enforce = false;
    load_m_with(&query(&s), &s.opts).unwrap();
    assert!(s.sql.lock().unwrap().join("\n").contains("SECRET42"));
}

#[test]
fn queries_that_only_combine_what_other_queries_read_are_allowed() {
    let mut s = setup(
        Some(Level::Private),
        Some(Level::Public),
        Some(Level::Organizational),
    );
    s.opts.shared = vec![
        (
            "Secret".into(),
            format!("#table({{\"name\"}}, {{{{{}}}}})", secret(&s)),
        ),
        (
            "Remote".into(),
            "Sql.Database(\"Srv\", \"db\"){[Name = \"t\"]}[Data]".into(),
        ),
    ];
    let t = load_m_with("Table.Combine({Secret, Remote})", &s.opts).unwrap();
    assert_eq!(t.row_count(), 2);
    let log = s.sql.lock().unwrap().join("\n");
    assert!(log.contains("query") && !log.contains("SECRET42"), "{log}");
    // the same remote table filtered by the private value in the combining query is refused,
    // named after the query that references the shared ones
    let e = "let K = Secret{0}[name], F = Table.SelectRows(Remote, each [name] = K) in F";
    let m = firewall_error(load_m_with(e, &s.opts));
    assert!(m.contains("Query 'Q' (step 'F')"), "{m}");
}

#[test]
fn a_shared_query_is_named_in_its_own_refusal() {
    let mut s = setup(Some(Level::Private), Some(Level::Public), None);
    s.opts.shared = vec![
        ("Key".into(), secret(&s)),
        (
            "Call".into(),
            format!("let Url = \"{WEB}?q=\" & Key, Got = Web.Contents(Url) in Got"),
        ),
    ];
    let m = firewall_error(load_m_with("#table({\"n\"}, {{Binary.Length(Call)}})", &s.opts));
    assert!(m.contains("Query 'Call' (step 'Got')"), "{m}");
    assert!(s.web.lock().unwrap().is_empty());
}

/// A query read through `#shared`, `#sections` or `Expression.Evaluate` is the same partition as
/// a reference to it by name: combining queries is allowed, sending one's data to another's
/// source is refused.
#[test]
fn queries_read_by_name_lookup_meet_the_same_firewall() {
    let mut s = setup(
        Some(Level::Private),
        Some(Level::Public),
        Some(Level::Organizational),
    );
    s.opts.shared = vec![
        (
            "Secret".into(),
            format!("#table({{\"name\"}}, {{{{{}}}}})", secret(&s)),
        ),
        (
            "Remote".into(),
            "Sql.Database(\"Srv\", \"db\"){[Name = \"t\"]}[Data]".into(),
        ),
    ];
    // each query names both (step `N`, never read), so their values are there to read by name
    // lookup (a query it does not name is null there)
    let t = load_m_with(
        "let N = {Secret, Remote}, R = Table.Combine({#shared[Secret], #sections[Section1][Remote]}) in R",
        &s.opts,
    )
    .unwrap();
    assert_eq!(t.row_count(), 2);
    for e in [
        "let N = {Secret, Remote}, K = #shared[Secret]{0}[name], F = Table.SelectRows(#sections[Section1][Remote], each [name] = K) in F",
        "let N = {Secret, Remote}, K = Record.Field(#shared, \"Secret\"){0}[name], F = Table.SelectRows(Expression.Evaluate(\"Remote\", #shared), each [name] = K) in F",
    ] {
        let m = firewall_error(load_m_with(e, &s.opts));
        assert!(m.contains("Query 'Q' (step 'F')"), "{m}");
    }
    let log = s.sql.lock().unwrap().join("\n");
    assert!(!log.contains("SECRET42"), "{log}");
}

/// `Sql.Database(server, db)` whose tables `t` and `d` both have the text column `name`, folding
/// left joins when `joins`; a query returns one row of `"a"` per column it asks for.
struct JoinSql {
    log: Log,
    joins: bool,
}

impl Connector for JoinSql {
    fn name(&self) -> &'static str {
        "sqlserver"
    }
    fn handles(&self, function: &str) -> bool {
        function == "Sql.Database"
    }
    fn open(&self, _: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Ok(Box::new(JoinSource {
            inner: SqlSource(Arc::clone(&self.log)),
            joins: self.joins,
        }))
    }
}

struct JoinSource {
    inner: SqlSource,
    joins: bool,
}

impl Source for JoinSource {
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        self.inner.lookup(path, name, kind)
    }
    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        self.inner.list(path)
    }
    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.inner.columns(path)
    }
    fn fetch(&mut self, q: &RemoteQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        self.inner.0.lock().unwrap().push(format!("query {q:?}"));
        let mut columns = name_column();
        for j in &q.joins {
            for (_, n) in &j.columns {
                columns.push(RemoteColumn {
                    name: n.clone(),
                    ..name_column().remove(0)
                });
            }
        }
        let row = columns.iter().map(|_| RemoteValue::Text("a".into())).collect();
        Ok(RemoteRows {
            columns,
            rows: vec![row],
        })
    }
    fn folds_join(&self) -> bool {
        self.joins
    }
    fn folds_group(&self) -> bool {
        self.joins
    }
    fn folds_having(&self) -> bool {
        self.joins
    }
    fn native_query(
        &mut self,
        _: &[String],
        q: &crate::connect::NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        Ok(Some(Box::new(NativeSource {
            log: Arc::clone(&self.inner.0),
            text: format!("{q:?}"),
        })))
    }
}

/// A native query whose later steps fold: asking for its columns sends its text and parameters.
struct NativeSource {
    log: Log,
    text: String,
}

impl Source for NativeSource {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }
    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(Vec::new())
    }
    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        self.log.lock().unwrap().push(format!("columns of {}", self.text));
        Ok(name_column())
    }
    fn fetch(&mut self, _: &RemoteQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        self.log.lock().unwrap().push(format!("rows of {}", self.text));
        Ok(RemoteRows {
            columns: name_column(),
            rows: vec![vec![RemoteValue::Text("a".into())]],
        })
    }
    fn root_is_table(&self) -> bool {
        true
    }
    fn root_folds(&self) -> bool {
        true
    }
}

/// The options of [`setup`] with a SQL source that folds joins, groups and what comes after a native
/// query, and its log.
fn folding(file: Level, sql: Level) -> (Setup, Log) {
    let mut s = setup(Some(file), None, Some(sql));
    let log: Log = Arc::default();
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(JoinSql {
        log: Arc::clone(&log),
        joins: true,
    }));
    s.opts.connectors = connectors;
    (s, log)
}

/// A private value compared with the groups of a folded `Table.Group`, or given to a native query
/// that later steps fold over, reaches no source it may not go to: not even to ask for columns.
#[test]
fn a_private_value_is_not_sent_by_a_filter_on_groups_nor_by_a_native_query() {
    let groups = "S = Sql.Database(\"Srv\", \"db\"), T = S{[Name = \"t\"]}[Data], \
                  G = Table.Group(T, {\"name\"}, {{\"n\", each Table.RowCount(_)}}), \
                  F = Table.SelectRows(G, each [name] = K) in F";
    let native = "S = Sql.Database(\"Srv\", \"db\"), \
                  Q = Value.NativeQuery(S, \"select * from t where k = @k\", [k = K], [EnableFolding = true]), \
                  F = Table.SelectRows(Q, each [name] <> \"x\") in F";
    for steps in [groups, native] {
        for (file, sql, allowed) in [
            (Level::Private, Level::Public, false),
            (Level::Organizational, Level::Organizational, true),
        ] {
            for apart in [false, true] {
                let (mut s, log) = folding(file, sql);
                let key = secret(&s);
                let r = if apart {
                    s.opts.shared = vec![("K".into(), key)];
                    load_m_with(&format!("let {steps}"), &s.opts)
                } else {
                    load_m_with(&format!("let K = {key}, {steps}"), &s.opts)
                };
                let sent = log.lock().unwrap().join("\n");
                assert_eq!(sent.contains("SECRET42"), allowed, "{steps}: {r:?}\n{sent}");
                if !allowed {
                    firewall_error(r);
                }
            }
        }
    }
}

#[test]
fn a_folded_join_is_refused_exactly_when_its_two_tables_would_be() {
    // the private value filters the right table, then the left one: either way the joined
    // query would carry it to the source, as one of the two row queries would; a nested join
    // not expanded runs locally over the two tables' own queries, as the row path does
    for (left, right) in [("", " and [name] <> K"), (" and [name] <> K", "")] {
        for expand in [true, false] {
            let query = || {
                let tail = if expand {
                    "E = Table.ExpandTableColumn(J, \"d\", {\"name\"}, {\"dname\"})"
                } else {
                    "E = #table({\"n\"}, {{Table.RowCount(J)}})"
                };
                format!(
                    "let S = Sql.Database(\"Srv\", \"db\"), \
                     T = Table.SelectRows(S{{[Name = \"t\"]}}[Data], each [name] <> null{left}), \
                     D = Table.SelectRows(S{{[Name = \"d\"]}}[Data], each [name] <> null{right}), \
                     J = Table.NestedJoin(T, {{\"name\"}}, D, {{\"name\"}}, \"d\", JoinKind.LeftOuter), \
                     {tail} in E"
                )
            };
            for (file, sql, allowed) in [
                (Level::Private, Level::Public, false),
                (Level::Private, Level::Private, false),
                (Level::Organizational, Level::Organizational, true),
                (Level::Public, Level::Private, true),
            ] {
                let mut refusals = Vec::new();
                let mut logs = Vec::new();
                for joins in [false, true] {
                    let mut s = setup(Some(file), None, Some(sql));
                    let log: Log = Arc::default();
                    let mut connectors = Connectors::new();
                    connectors.push(Arc::new(JoinSql {
                        log: Arc::clone(&log),
                        joins,
                    }));
                    s.opts.connectors = connectors;
                    // (a query of its own: beside the other source, its steps are refused before any fold)
                    s.opts.shared = vec![("K".into(), secret(&s))];
                    let r = load_m_with(&query(), &s.opts);
                    let sent = log.lock().unwrap().join("\n");
                    let case = format!(
                        "{file:?} -> {sql:?}, joins {joins}, expand {expand}, left{left:?} right{right:?}"
                    );
                    let folded = joins && expand;
                    if allowed {
                        let t = r.unwrap_or_else(|e| panic!("{case}: {e:?}"));
                        assert_eq!(t.row_count(), 1, "{case}");
                        assert!(sent.contains("SECRET42"), "{case}: the filter folds: {sent}");
                        // folded: one query, the join in it; else one query per table
                        let queries = sent.lines().filter(|l| l.starts_with("query")).count();
                        assert_eq!(queries, if folded { 1 } else { 2 }, "{case}: {sent}");
                        assert_eq!(sent.contains("joins: [Join"), folded, "{case}: {sent}");
                    } else {
                        refusals.push(firewall_error(r));
                        assert!(!sent.contains("SECRET42"), "{case}: {sent}");
                        if folded {
                            assert!(!sent.contains("query"), "{case}: no query is sent: {sent}");
                        }
                    }
                    // the fallback names the left table's columns, the row path reads them all
                    logs.push(sent.replace("columns: Some([\"name\"])", "columns: None"));
                }
                if !expand {
                    assert_eq!(
                        logs.first(),
                        logs.get(1),
                        "{file:?} -> {sql:?}: the same requests"
                    );
                }
                if let [rows, folded] = refusals.as_slice() {
                    assert!(
                        rows.contains("references other queries or steps")
                            && folded.contains("references other queries or steps"),
                        "{rows} / {folded}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_source_without_a_level_sends_its_data_only_to_its_own_place() {
    // no level at all: the file's data may not reach the web source, and the error names both
    let s = setup(None, None, None);
    let e = format!(
        "let K = {}, R = Web.Contents(\"{WEB}?q=\" & K) in #table({{\"n\"}}, {{{{Binary.Length(R)}}}})",
        secret(&s)
    );
    let m = firewall_error(load_m_with(&e, &s.opts));
    assert!(
        m.contains("file ") && m.contains("web https://w.example have no privacy level"),
        "{m}"
    );
    assert!(m.contains("source.privacy"), "{m}");
    assert!(s.web.lock().unwrap().is_empty());
    // requests to the same host, or to files on the same drive, are one source
    let same = format!(
        "let A = Web.Contents(\"{WEB}/a\"), B = Web.Contents(\"{WEB}/b?n=\" & Text.From(Binary.Length(A)))          in #table({{\"n\"}}, {{{{Binary.Length(B)}}}})"
    );
    load_m_with(&same, &s.opts).unwrap();
    assert_eq!(s.web.lock().unwrap().len(), 2);
    // with the levels ignored (the user confirmed it) nothing is checked
    let mut off = setup(None, None, None);
    off.opts.privacy.enforce = false;
    load_m_with(&e.replace(&s.folder, &off.folder), &off.opts).unwrap();
    assert_eq!(off.web.lock().unwrap().len(), 1);
}

/// The first rows of a query of one source (the Power Query editor's preview, G140) with the
/// firewall on and no level set: the row limit still reaches the source through a step that
/// adds a column.
#[test]
fn the_first_rows_of_one_source_fold_their_limit_under_the_firewall() {
    let s = setup(None, None, None);
    let e = "let S = Sql.Database(\"Srv\", \"db\"), T = S{[Name = \"t\"]}[Data], \
             A = Table.AddColumn(T, \"x\", each 1) in Table.FirstN(A, 1)";
    let t = load_m_with(e, &s.opts).unwrap();
    assert_eq!(t.row_count(), 1);
    let log = s.sql.lock().unwrap().join("\n");
    assert!(log.contains("limit: Some(1)"), "{log}");
}

/// The first rows of a query (`Table.FirstN` with a literal count, read step by step) and the
/// same rows cut after the whole evaluation (`1 + 0` is no literal): the firewall allows and
/// refuses the same requests, with the same message.
#[test]
fn the_first_rows_are_refused_as_the_whole_query_is() {
    let outcome = |s: &Setup, e: &str| {
        let r = load_m_with(e, &s.opts).map(|t| t.row_count());
        let r = match r {
            Err(Error::Evaluation { reason, message }) => Err(format!("{reason}: {message}")),
            Err(other) => panic!("{e}: {other:?}"),
            Ok(n) => Ok(n),
        };
        let mut sent = s.sql.lock().unwrap().clone();
        sent.retain(|l| l.contains("SECRET42"));
        s.sql.lock().unwrap().clear();
        (r, !sent.is_empty())
    };
    for file in LEVELS {
        for sql in LEVELS {
            let s = setup(file, None, sql);
            let q = |count: &str| {
                format!(
                    "let K = {}, S = Sql.Database(\"Srv\", \"db\"), T = S{{[Name = \"t\"]}}[Data], \
                     F = Table.SelectRows(T, each [name] = K), A = Table.AddColumn(F, \"x\", each 1), \
                     O = Table.Sort(A, {{\"name\"}}), R = Table.FirstN(O, {count}) in R",
                    secret(&s)
                )
            };
            let first = outcome(&s, &q("1"));
            let whole = outcome(&s, &q("1 + 0"));
            assert_eq!(first, whole, "{file:?} -> {sql:?}");
        }
    }
    // a file value in a web request, the first rows of the result
    for file in LEVELS {
        for web in LEVELS {
            let s = setup(file, web, None);
            let q = |count: &str| {
                format!(
                    "let K = {}, R = Web.Contents(\"{WEB}?q=\" & K), \
                     T = Table.AddColumn(#table({{\"n\"}}, {{{{Binary.Length(R)}}}}), \"x\", each 1) \
                     in Table.FirstN(T, {count})",
                    secret(&s)
                )
            };
            let run = |e: &str| {
                let r = load_m_with(e, &s.opts).map_err(|e| format!("{e:?}"));
                let sent = std::mem::take(&mut *s.web.lock().unwrap());
                (r.map(|t| t.row_count()), sent)
            };
            assert_eq!(run(&q("1")), run(&q("1 + 0")), "{file:?} -> {web:?}");
        }
    }
}

/// The Fabric entries name no server: each one's source is the Fabric REST API that lists the
/// workspaces, never the workspace id `OneLake.SqlAnalytics` takes as its first argument.
#[test]
fn the_fabric_entries_are_the_fabric_apis_source() {
    let api = ("sqlserver".to_string(), sources::FABRIC_API.to_string());
    for (function, first) in [
        ("Fabric.Warehouse", None),
        ("FabricSql.Contents", None),
        ("OneLake.SqlAnalytics", Some("w-2")),
    ] {
        assert_eq!(
            firewall::connector_source("sqlserver", function, first),
            api,
            "{function}"
        );
    }
}

/// `SDMX.Contents` reads its data query URL anonymously: a web source named by that URL, so a
/// level set for the service's web address applies to it.
#[test]
fn sdmx_is_a_web_source_named_by_its_url() {
    let url = "https://stats.example.org/rest/data/F/A..";
    let (kind, name) = firewall::connector_source("sdmx", "SDMX.Contents", Some(url));
    assert_eq!((kind.as_str(), name.as_str()), ("web", url));
}

/// `OneLake.Contents` names a path, not a server: its source is OneLake's Data Lake Storage
/// endpoint, an Azure Storage source normalized as the `onelake` account its credential is kept
/// under, whatever the path.
#[test]
fn onelake_files_is_onelakes_storage_source() {
    let (kind, name) = firewall::connector_source(
        "azurestorage",
        "OneLake.Contents",
        Some("/ws-sales/Orders.Lakehouse/Files"),
    );
    assert_eq!((kind.as_str(), name.as_str()), ("azurestorage", sources::ONELAKE));
    assert_eq!(normalize(&kind, &name), "onelake");
}

/// `Sql.Database` of two servers, `Srv` and `Other`, each with the log of its own ([`FakeSql`]).
struct TwoServers(Log, Log);

impl Connector for TwoServers {
    fn name(&self) -> &'static str {
        "sqlserver"
    }
    fn handles(&self, function: &str) -> bool {
        function == "Sql.Database"
    }
    fn open(&self, _: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let other = matches!(args.first(), Some(Arg::Text(t)) if t == "Other");
        Ok(Box::new(SqlSource(Arc::clone(if other {
            &self.1
        } else {
            &self.0
        }))))
    }
}

/// The queries of connectors go piece after piece with the firewall on, where nothing that they read may be refused; else the
/// evaluator has them. The table, the refusal and what each source was sent are the evaluator's, whatever the levels (G1074).
#[test]
fn queries_of_connectors_are_read_in_pieces_under_the_firewall() {
    use crate::m::{Chunked, load_m_chunks};
    let table = |server: &str| format!("Sql.Database(\"{server}\", \"d\"){{[Name = \"t\"]}}[Data]");
    let long = |of: &str| format!("Table.AddColumn({of}, \"n\", each Text.Length([name]))");
    let (a, b) = (table("Srv"), table("Other"));
    let queries = [
        format!("let A = {a}, L = {} in L", long("A")),
        // two sources beside each other, in steps of their own and in one
        format!(
            "let A = {a}, B = {b}, L = {}, M = {} in Table.Combine({{L, M}})",
            long("A"),
            long("B")
        ),
        format!("let R = Table.Combine({{{}, {}}}) in R", long(&a), long(&b)),
        format!(
            "let A = {a}, B = {b}, J = Table.NestedJoin(A, {{\"name\"}}, B, {{\"name\"}}, \"j\", JoinKind.LeftOuter) in \
             Table.ExpandTableColumn(J, \"j\", {{\"name\"}}, {{\"other\"}})"
        ),
        // the data of one goes to the other: in its query, and beside it
        format!(
            "let A = {a}, B = {b}, F = Table.SelectRows(A, each [name] = B{{0}}[name]), L = {} in L",
            long("F")
        ),
        format!(
            "let A = {a}, B = {b}, F = Table.SelectRows(A, each Text.Upper([name]) = Text.Upper(B{{0}}[name])), L = {} in L",
            long("F")
        ),
    ];
    let (mut streamed, mut refused) = (0, 0);
    for query in &queries {
        for first in LEVELS {
            for second in LEVELS {
                let run = |by_rows: bool| {
                    let logs: (Log, Log) = Default::default();
                    let mut s = setup(None, None, first);
                    s.opts.connectors = Connectors::new();
                    s.opts
                        .connectors
                        .push(Arc::new(TwoServers(Arc::clone(&logs.0), Arc::clone(&logs.1))));
                    s.opts.privacy.levels.extend(second.map(|level| SourceLevel {
                        kind: "sqlserver".into(),
                        source: normalize("sqlserver", "Other"),
                        level,
                    }));
                    s.opts.by_rows = by_rows;
                    let mut parts = Vec::new();
                    let got = load_m_chunks(query, &s.opts, &mut |c| {
                        parts.push(c.into_table()?);
                        Ok(())
                    });
                    let whole = match got {
                        Ok(Chunked::Whole(c)) => {
                            parts = vec![c.into_table().unwrap()];
                            Ok(true)
                        }
                        Ok(Chunked::Streamed { .. }) => Ok(false),
                        Err(e) => Err(e.to_string()),
                    };
                    let rows = |t: &TableData| {
                        let row = |i| format!("{:?}", t.row(i).unwrap());
                        (0..t.row_count()).map(row).collect::<Vec<_>>()
                    };
                    let rows: Vec<String> = parts.iter().flat_map(rows).collect();
                    let asked = |l: &Log| {
                        let l = l.lock().unwrap();
                        l.iter()
                            .filter(|q| q.starts_with("query"))
                            .cloned()
                            .collect::<Vec<_>>()
                    };
                    (whole, rows, [asked(&logs.0), asked(&logs.1)])
                };
                let what = format!("{first:?} {second:?}: {query}");
                let ((got, rows, asked), (want, all, of_evaluator)) = (run(false), run(true));
                match (&got, &want) {
                    (Err(got), Err(want)) => {
                        refused += 1;
                        assert!(got.contains("Formula.Firewall"), "{what}: {got}");
                        assert_eq!(got, want, "{what}");
                    }
                    (Ok(whole), Ok(_)) => {
                        streamed += usize::from(!whole);
                        assert_eq!(rows, all, "{what}");
                    }
                    _ => panic!("{what}: {got:?} for {want:?}"),
                }
                assert_eq!(asked, of_evaluator, "{what}");
            }
        }
    }
    // (one source alone, and every merge that the evaluator does not refuse)
    assert!(
        streamed >= 25 + 18 && refused > 30,
        "{streamed} in pieces, {refused} refused"
    );
}
