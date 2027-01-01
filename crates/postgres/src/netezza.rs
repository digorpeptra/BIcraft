//! IBM Netezza's connector (`allow_connectors: ["netezza"]`): `Netezza.Database(server,
//! database, [options])`, the function of Power Query's IBM Netezza connector (Microsoft Learn),
//! over Netezza's own protocol ([`crate::nz_conn`]), TLS unless the PostgreSQL settings turn it
//! off, signing in with a user name and password. See docs/formats/netezza.md.
//!
//! - Navigation: the database's tables and views from its catalogue views
//!   ([`sql::NETEZZA_OBJECTS`]), flat by default (`Name` `schema.item`, `Schema`, `Item`, `Kind`,
//!   as `PostgreSQL.Database`) or by schema then item (`Kind` `Schema`, then `Table` or `View`)
//!   with `HierarchicalNavigation = true`.
//! - A table's columns from its row description; its folded query (columns, row filter, row
//!   limit) as one `SELECT` in Netezza's dialect ([`sql::select_netezza`]). Sorts, groupings and
//!   joins do not fold: the evaluator runs them.
//! - The options Learn documents: `ConnectionTimeout`, `CommandTimeout`, `NormalizeDatabaseName`
//!   (default true: the database name in upper case), `HierarchicalNavigation`;
//!   `CreateNavigationProperties` changes nothing in the rows read. No native query.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_data::connect::{
    Arg, Chunks, ConnectError, ConnectErrorKind, Connector, NavEntry, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteValue, Source,
};
use rustls::ClientConfig;

use crate::nz_conn::{self, NzConn};
use crate::{CredentialProvider, Settings, server, sql};

/// The M function this connector runs.
pub const FUNCTION: &str = "Netezza.Database";
/// The variables of a Netezza user and password (the engine's default credentials).
pub const USER_ENV: &str = "BICRAFT_NETEZZA_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_NETEZZA_PASSWORD";

/// Most navigation entries listed.
const MAX_LISTING: usize = 100_000;

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// The IBM Netezza connector ([`Connector`] named `netezza`).
pub struct NetezzaConnector {
    credentials: CredentialProvider,
    settings: Settings,
    tls: Mutex<Option<Arc<ClientConfig>>>,
}

impl NetezzaConnector {
    /// The connector with these credentials (`BICRAFT_NETEZZA_USER` / `_PASSWORD` in the engine)
    /// and the PostgreSQL connector's encryption settings.
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
            tls: Mutex::new(None),
        }
    }
}

/// The logical value of an option (`null`: its default).
fn logical(name: &str, v: &Arg, default: bool) -> Result<bool, ConnectError> {
    match v {
        Arg::Null => Ok(default),
        Arg::Logical(b) => Ok(*b),
        _ => Err(unsupported(format!(
            "{FUNCTION}: option `{name}` must be a logical value"
        ))),
    }
}

impl Connector for NetezzaConnector {
    fn name(&self) -> &'static str {
        "netezza"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, _function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let f = FUNCTION;
        let text = |i: usize, what: &str| match args.get(i) {
            Some(Arg::Text(t)) => Ok(t.clone()),
            _ => Err(unsupported(format!("{f}: the {what} must be text"))),
        };
        let server_text = text(0, "server")?;
        let server = server::parse_netezza(&server_text).map_err(unsupported)?;
        let database = text(1, "database")?;
        if database.trim().is_empty() || database.len() > 128 || database.contains('\0') {
            return Err(unsupported(format!(
                "{f}: the database name must be 1 to 128 bytes"
            )));
        }
        if args.len() > 3 {
            return Err(unsupported(format!("{f} takes at most 3 arguments")));
        }
        let mut settings = self.settings.clone();
        let (mut normalize, mut hierarchical) = (true, false);
        match args.get(2) {
            None | Some(Arg::Null) => {}
            Some(Arg::Record(fields)) => {
                for (name, v) in fields {
                    match (name.as_str(), v) {
                        ("ConnectionTimeout" | "CommandTimeout", Arg::Null) => {}
                        ("ConnectionTimeout", v) => {
                            settings.connect_timeout = bicraft_data::wire::duration(f, name, v)?
                        }
                        ("CommandTimeout", v) => {
                            settings.command_timeout = bicraft_data::wire::duration(f, name, v)?
                        }
                        ("NormalizeDatabaseName", v) => normalize = logical(name, v, true)?,
                        ("HierarchicalNavigation", v) => hierarchical = logical(name, v, false)?,
                        // relationship columns: nothing in the rows read changes
                        ("CreateNavigationProperties", v) => {
                            logical(name, v, true)?;
                        }
                        (n, _) => {
                            return Err(unsupported(format!(
                                "{f}: option `{n}` is not supported by bicraft"
                            )));
                        }
                    }
                }
            }
            Some(_) => return Err(unsupported(format!("{f}: the options must be a record"))),
        }
        let tls = if settings.encrypt {
            Some(nz_conn::tls_config(
                &self.tls,
                &settings.extra_roots,
                settings.trust_server_certificate,
            )?)
        } else {
            None
        };
        Ok(Box::new(NzSource {
            server,
            server_text,
            database: if normalize {
                database.to_uppercase()
            } else {
                database
            },
            hierarchical,
            settings,
            credentials: Arc::clone(&self.credentials),
            tls,
            conn: None,
            listing: None,
            tables: HashMap::new(),
        }))
    }
}

/// A table or view.
#[derive(Debug, Clone)]
struct Object {
    schema: String,
    item: String,
    view: bool,
}

/// The navigation tree and queries of one connector call.
struct NzSource {
    server: server::Server,
    server_text: String,
    database: String,
    hierarchical: bool,
    settings: Settings,
    credentials: CredentialProvider,
    tls: Option<Arc<ClientConfig>>,
    conn: Option<NzConn>,
    listing: Option<Vec<Object>>,
    /// Columns of a table by its quoted name.
    tables: HashMap<String, Vec<RemoteColumn>>,
}

fn text_at(row: &[RemoteValue], i: usize) -> Option<String> {
    match row.get(i) {
        Some(RemoteValue::Text(t)) => Some(t.trim_end().to_string()),
        _ => None,
    }
}

impl NzSource {
    /// Runs `f` on the connection, opened at the first call; a failure other than a server
    /// error drops it.
    fn with<T>(&mut self, f: impl FnOnce(&mut NzConn) -> Result<T, ConnectError>) -> Result<T, ConnectError> {
        if self.conn.is_none() {
            let credential = (self.credentials)(&self.server_text)
                .map_err(|e| ConnectError::new(ConnectErrorKind::Credentials, e))?;
            let target = nz_conn::Target {
                host: &self.server.host,
                port: self.server.port,
                user: &credential.user,
                password: credential.password.text(),
                database: &self.database,
                tls: self.tls.clone(),
                connect_timeout: self.settings.connect_timeout,
                command_timeout: self.settings.command_timeout,
                max_message: self.settings.max_message_bytes,
                max_value: self.settings.max_value_bytes,
            };
            self.conn = Some(nz_conn::open(&target)?);
        }
        let conn = self
            .conn
            .as_mut()
            .ok_or_else(|| ConnectError::new(ConnectErrorKind::Network, "Netezza: no connection"))?;
        let r = f(conn);
        if let Err(e) = &r
            && e.kind != ConnectErrorKind::DataSource
        {
            self.conn = None;
        }
        r
    }

    fn objects(&mut self) -> Result<Vec<Object>, ConnectError> {
        if let Some(l) = &self.listing {
            return Ok(l.clone());
        }
        let r = self.with(|c| c.query(sql::NETEZZA_OBJECTS, MAX_LISTING))?;
        let list: Vec<Object> = r
            .rows
            .iter()
            .filter_map(|row| {
                Some(Object {
                    schema: text_at(row, 0)?,
                    item: text_at(row, 1)?,
                    view: text_at(row, 2)? == "VIEW",
                })
            })
            .collect();
        self.listing = Some(list.clone());
        Ok(list)
    }

    /// The quoted name of the table at `path`.
    fn table(&mut self, path: &[String]) -> Result<String, ConnectError> {
        let (schema, item) = match (self.hierarchical, path) {
            (false, [name]) => (None, name.as_str()),
            (true, [schema, item]) => (Some(schema.as_str()), item.as_str()),
            _ => return Err(unsupported("this Netezza navigation path is not a table")),
        };
        let list = self.objects()?;
        let o = list
            .iter()
            .find(|o| match schema {
                Some(schema) => o.schema == schema && o.item == item,
                None => format!("{}.{}", o.schema, o.item) == item,
            })
            .ok_or_else(|| {
                ConnectError::new(
                    ConnectErrorKind::DataSource,
                    format!("Netezza: no table or view `{}`", path.join(".")),
                )
            })?;
        Ok(sql::path(&[&o.schema, &o.item]))
    }

    fn table_columns(&mut self, name: &str) -> Result<Vec<RemoteColumn>, ConnectError> {
        if let Some(c) = self.tables.get(name) {
            return Ok(c.clone());
        }
        let text = sql::columns(name);
        let cols = self.with(|c| c.query(&text, 0))?.columns;
        self.tables.insert(name.to_string(), cols.clone());
        Ok(cols)
    }

    fn select(&mut self, q: &RemoteQuery) -> Result<String, ConnectError> {
        if !q.joins.is_empty() {
            return Err(unsupported("Netezza: joins do not fold"));
        }
        let name = self.table(&q.table)?;
        let cols = self.table_columns(&name)?;
        sql::select_netezza(q, &name, &cols, &[])
            .map_err(|e| ConnectError::new(ConnectErrorKind::DataSource, e))
    }
}

impl Source for NzSource {
    fn lookup(
        &mut self,
        _path: &[String],
        _name: &str,
        _kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let list = self.objects()?;
        let entry = |o: &Object, name: String, fields| NavEntry {
            name,
            kind: if o.view { "View" } else { "Table" }.to_string(),
            leaf: true,
            fields,
        };
        match (self.hierarchical, path) {
            (false, []) => Ok(list
                .iter()
                .map(|o| {
                    entry(
                        o,
                        format!("{}.{}", o.schema, o.item),
                        vec![
                            ("Schema".into(), o.schema.clone()),
                            ("Item".into(), o.item.clone()),
                        ],
                    )
                })
                .collect()),
            (true, []) => {
                let mut schemas: Vec<&str> = list.iter().map(|o| o.schema.as_str()).collect();
                schemas.sort_unstable();
                schemas.dedup();
                Ok(schemas
                    .into_iter()
                    .map(|s| NavEntry {
                        name: s.to_string(),
                        kind: "Schema".into(),
                        leaf: false,
                        fields: Vec::new(),
                    })
                    .collect())
            }
            (true, [schema]) => Ok(list
                .iter()
                .filter(|o| o.schema == *schema)
                .map(|o| entry(o, o.item.clone(), Vec::new()))
                .collect()),
            _ => Err(unsupported("this Netezza navigation path has no children")),
        }
    }

    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        if path.is_empty() && !self.hierarchical {
            &["Schema", "Item"]
        } else {
            &[]
        }
    }

    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let name = self.table(path)?;
        self.table_columns(&name)
    }

    fn fetch(&mut self, q: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let text = self.select(q)?;
        let r = self.with(|c| c.query(&text, max_rows))?;
        Ok(RemoteRows {
            columns: r.columns,
            rows: r.rows,
        })
    }

    fn fetch_chunked(
        &mut self,
        q: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let text = self.select(q)?;
        let mut chunks = Chunks::new(chunk);
        let read = self.with(|c| {
            let mut sink = |cols: &[RemoteColumn], row| chunks.row(cols, row);
            c.query_each(&text, max_rows, &mut sink)
        });
        if chunks.failed() {
            // stopped in the middle of an answer: the connection is not reused
            self.conn = None;
        }
        chunks.finish(read?)
    }

    fn native(&mut self, q: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        self.select(q).map(Some)
    }

    /// Where Netezza's `ORDER BY` puts nulls is not settled here: the evaluator sorts.
    fn folds_sort(&self) -> bool {
        false
    }

    fn folds_group(&self) -> bool {
        false
    }

    fn folds_join(&self) -> bool {
        false
    }

    fn native_query(
        &mut self,
        _path: &[String],
        _native: &bicraft_data::connect::NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        // Microsoft Learn documents no native query for Netezza.Database
        Err(unsupported(
            "Value.NativeQuery: bicraft runs no native query on Netezza.Database",
        ))
    }
}
