//! The tables `ActiveDirectory.Domains` returns (bicraft's own shape; docs/formats/active-directory.md):
//!
//! - the forest's domains: `Name` (the domain's DNS name, `dnsRoot`), `Data` (its categories),
//!   `Kind` (`Domain`), from the `crossRef` objects of `CN=Partitions` in the configuration
//!   naming context the rootDSE names (RFC 4512 section 5.1, [MS-ADTS] *rootDSE Attributes* and
//!   *Cross-Ref Objects*): those whose `systemFlags` mark a domain naming context
//!   (`FLAG_CR_NTDS_NC` and `FLAG_CR_NTDS_DOMAIN`);
//! - a domain's categories: `Name` (the `lDAPDisplayName` of a `classSchema` object that is some
//!   class's `defaultObjectCategory`), `Data` (its objects), `Kind` (`Table`), read from the
//!   schema naming context;
//! - a category's objects in the domain (a subtree search of the domain's naming context for
//!   `objectCategory`): `distinguishedName` (text), `objectClass` (a list of texts) and
//!   `Attributes`, a record of every attribute the server returns, in its order: one value as a
//!   value, several as a list; text when the value is UTF-8 without control characters, binary
//!   otherwise and always for [`BINARY_ATTRIBUTES`].
//!
//! The domain the query names is reached at the server it names; the forest's other domains by
//! their DNS name (or [`crate::Settings::servers`]) on the same port. Each read opens its own
//! connection and signs in with the forest's credentials, asked once. Continuation references
//! (objects held by another domain) are not followed.
//!
//! Role: read table (import-mode)

use std::sync::{Arc, OnceLock};

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, Lazy, LazyRows, NavEntry, RemoteColumn, RemoteQuery, RemoteRows,
    RemoteType, RemoteValue, Source,
};
use rustls::ClientConfig;

use crate::conn::{Conn, Target};
use crate::message::{Entry, Filter, Scope, Search};
use crate::{Credential, CredentialProvider, PRODUCT, Settings};

/// Attributes read as binary values whatever their bytes: those of the octet-string, SID and
/// security-descriptor syntaxes among the common ones ([MS-ADTS] syntaxes).
pub const BINARY_ATTRIBUTES: &[&str] = &[
    "objectguid",
    "objectsid",
    "sidhistory",
    "tokengroups",
    "ntsecuritydescriptor",
    "msds-generationid",
    "ms-ds-consistencyguid",
    "msexchmailboxguid",
    "logonhours",
    "thumbnailphoto",
    "jpegphoto",
    "usercertificate",
    "cacertificate",
    "schemaidguid",
    "attributesecurityguid",
    "replpropertymetadata",
    "replupToDateVector",
    "dsasignature",
];

/// `systemFlags` of a `crossRef` naming a domain: `FLAG_CR_NTDS_NC | FLAG_CR_NTDS_DOMAIN`.
const DOMAIN_FLAGS: i64 = 0x3;

/// Most domains and schema classes read.
const MAX_DOMAINS: usize = 10_000;
const MAX_CLASSES: usize = 100_000;

/// A server to connect to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Server {
    pub host: String,
    pub port: u16,
}

/// The forest a call reads, shared by its lazy tables.
pub(crate) struct Forest {
    root: Server,
    key: String,
    provider: CredentialProvider,
    credential: OnceLock<Result<Credential, String>>,
    settings: Settings,
    tls: Arc<ClientConfig>,
}

impl std::fmt::Debug for Forest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Forest({})", self.key)
    }
}

/// A domain of the forest.
#[derive(Debug, Clone)]
struct Domain {
    nc: String,
    schema: String,
    server: Server,
}

fn net(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message)
}

fn limit_rows(max: usize) -> ConnectError {
    ConnectError::new(
        ConnectErrorKind::Limit,
        format!("{PRODUCT}: more than {max} rows"),
    )
}

impl Forest {
    pub(crate) fn new(
        root: Server,
        key: String,
        provider: CredentialProvider,
        settings: Settings,
        tls: Arc<ClientConfig>,
    ) -> Self {
        Self {
            root,
            key,
            provider,
            credential: OnceLock::new(),
            settings,
            tls,
        }
    }

    /// The forest's credentials, asked once.
    fn credential(&self) -> Result<&Credential, ConnectError> {
        self.credential
            .get_or_init(|| (self.provider)(&self.key))
            .as_ref()
            .map_err(|m| ConnectError::new(ConnectErrorKind::Credentials, m.clone()))
    }

    /// A connection to `server`, signed in.
    fn session(&self, server: &Server) -> Result<Conn, ConnectError> {
        let c = self.credential()?;
        let mut conn = Conn::connect(&Target {
            host: &server.host,
            port: server.port,
            security: self.settings.security,
            tls: Arc::clone(&self.tls),
            connect_timeout: self.settings.connect_timeout,
            command_timeout: self.settings.command_timeout,
            limits: self.settings.limits,
        })?;
        conn.simple_bind(&c.user, &c.password)?;
        Ok(conn)
    }

    fn search(
        &self,
        conn: &mut Conn,
        search: &Search,
        max: usize,
        entry: &mut dyn FnMut(Entry) -> Result<(), ConnectError>,
    ) -> Result<usize, ConnectError> {
        conn.search(
            search,
            self.settings.page_size,
            self.settings.max_pages,
            max,
            entry,
        )
    }

    /// The server of the domain `dns`: [`Settings::servers`]'s, else its name on the root's port.
    fn server_for(&self, dns: &str) -> Result<Server, ConnectError> {
        let lower = dns.to_ascii_lowercase();
        let text = self
            .settings
            .servers
            .iter()
            .find(|(d, _)| *d == lower)
            .map_or(dns, |(_, s)| s.as_str());
        let (host, port) = bicraft_data::wire::host_port(text, PRODUCT, self.root.port).map_err(net)?;
        Ok(Server { host, port })
    }
}

fn col(name: &str, ty: RemoteType) -> RemoteColumn {
    RemoteColumn {
        name: name.into(),
        ty,
        comparable: false,
        padded_text: false,
        binary_collation: None,
    }
}

/// The columns of the domains and categories tables.
fn navigation_columns() -> Vec<RemoteColumn> {
    vec![
        col("Name", RemoteType::Text),
        col("Data", RemoteType::Table),
        col("Kind", RemoteType::Text),
    ]
}

/// The columns of a category's objects table.
pub fn object_columns() -> Vec<RemoteColumn> {
    vec![
        col("distinguishedName", RemoteType::Text),
        col("objectClass", RemoteType::Any),
        col("Attributes", RemoteType::Record),
    ]
}

/// One value of the attribute `name`: binary for [`BINARY_ATTRIBUTES`], else text when the
/// bytes are UTF-8 without control characters but tabs and line breaks, else binary.
pub fn attribute_value(name: &str, bytes: Vec<u8>) -> RemoteValue {
    let lower = name.to_ascii_lowercase();
    if BINARY_ATTRIBUTES.iter().any(|b| b.eq_ignore_ascii_case(&lower)) {
        return RemoteValue::Binary(bytes);
    }
    match String::from_utf8(bytes) {
        Ok(s)
            if !s
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n')) =>
        {
            RemoteValue::Text(s)
        }
        Ok(s) => RemoteValue::Binary(s.into_bytes()),
        Err(e) => RemoteValue::Binary(e.into_bytes()),
    }
}

/// An object's row ([`object_columns`]). An attribute named twice keeps its first values.
pub fn entry_row(e: Entry) -> Vec<RemoteValue> {
    let classes = e
        .values("objectClass")
        .iter()
        .map(|v| attribute_value("objectClass", v.clone()))
        .collect();
    let mut record: Vec<(String, RemoteValue)> = Vec::with_capacity(e.attributes.len());
    for (name, mut values) in e.attributes {
        if record.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let v = match values.len() {
            0 => RemoteValue::Null,
            1 => attribute_value(&name, values.pop().unwrap_or_default()),
            _ => RemoteValue::List(values.into_iter().map(|v| attribute_value(&name, v)).collect()),
        };
        record.push((name, v));
    }
    vec![
        RemoteValue::Text(e.dn),
        RemoteValue::List(classes),
        RemoteValue::Record(record),
    ]
}

fn eq_dn(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// The forest's domains.
fn domains(forest: &Arc<Forest>, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let mut conn = forest.session(&forest.root)?;
    let mut root_dse = None;
    let dse = Search {
        base: String::new(),
        scope: Scope::Base,
        filter: Filter::Present("objectClass".into()),
        attributes: vec![
            "defaultNamingContext".into(),
            "configurationNamingContext".into(),
            "schemaNamingContext".into(),
        ],
    };
    forest.search(&mut conn, &dse, 1, &mut |e| {
        root_dse = Some(e);
        Ok(())
    })?;
    let dse = root_dse.ok_or_else(|| net(format!("{PRODUCT}: the server has no rootDSE")))?;
    let need = |name: &str| {
        dse.text(name).filter(|t| !t.trim().is_empty()).ok_or_else(|| {
            net(format!(
                "{PRODUCT}: the rootDSE names no {name} (is the server a domain controller?)"
            ))
        })
    };
    let config = need("configurationNamingContext")?;
    let schema = need("schemaNamingContext")?;
    let default = dse.text("defaultNamingContext");
    let partitions = Search {
        base: format!("CN=Partitions,{config}"),
        scope: Scope::OneLevel,
        filter: Filter::equal("objectClass", "crossRef"),
        attributes: vec!["dnsRoot".into(), "nCName".into(), "systemFlags".into()],
    };
    let mut found: Vec<(String, String)> = Vec::new();
    forest.search(&mut conn, &partitions, MAX_DOMAINS, &mut |e| {
        let flags = e
            .text("systemFlags")
            .and_then(|f| f.trim().parse::<i64>().ok())
            .unwrap_or(0);
        if flags & DOMAIN_FLAGS == DOMAIN_FLAGS
            && let (Some(dns), Some(nc)) = (e.text("dnsRoot"), e.text("nCName"))
        {
            found.push((dns, nc));
        }
        Ok(())
    })?;
    conn.unbind();
    found.sort_by_key(|(dns, _)| dns.to_ascii_lowercase());
    found.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
    if found.len() > max_rows {
        return Err(limit_rows(max_rows));
    }
    let mut rows = Vec::with_capacity(found.len());
    for (dns, nc) in found {
        let server = if default.as_deref().is_some_and(|d| eq_dn(d, &nc)) {
            forest.root.clone()
        } else {
            forest.server_for(&dns)?
        };
        let domain = Arc::new(Domain {
            nc,
            schema: schema.clone(),
            server,
        });
        let data = RemoteValue::Rows(Lazy(Arc::new(Categories {
            forest: Arc::clone(forest),
            domain,
        })));
        rows.push(vec![
            RemoteValue::Text(dns),
            data,
            RemoteValue::Text("Domain".into()),
        ]);
    }
    Ok(RemoteRows {
        columns: navigation_columns(),
        rows,
    })
}

/// A domain's object categories.
fn categories(
    forest: &Arc<Forest>,
    domain: &Arc<Domain>,
    max_rows: usize,
) -> Result<RemoteRows, ConnectError> {
    let mut conn = forest.session(&domain.server)?;
    let classes = Search {
        base: domain.schema.clone(),
        scope: Scope::OneLevel,
        filter: Filter::equal("objectClass", "classSchema"),
        attributes: vec!["lDAPDisplayName".into(), "defaultObjectCategory".into()],
    };
    let mut names: Vec<(String, String)> = Vec::new();
    let mut used: Vec<String> = Vec::new();
    forest.search(&mut conn, &classes, MAX_CLASSES, &mut |e| {
        if let Some(n) = e.text("lDAPDisplayName") {
            names.push((e.dn.clone(), n));
        }
        if let Some(c) = e.text("defaultObjectCategory")
            && !used.iter().any(|u| eq_dn(u, &c))
        {
            used.push(c);
        }
        Ok(())
    })?;
    conn.unbind();
    let mut found: Vec<(String, String)> = used
        .into_iter()
        .filter_map(|dn| {
            let name = names.iter().find(|(d, _)| eq_dn(d, &dn))?.1.clone();
            Some((name, dn))
        })
        .collect();
    found.sort_by_key(|(name, _)| name.to_ascii_lowercase());
    found.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
    if found.len() > max_rows {
        return Err(limit_rows(max_rows));
    }
    let rows = found
        .into_iter()
        .map(|(name, dn)| {
            let data = RemoteValue::Rows(Lazy(Arc::new(Objects {
                forest: Arc::clone(forest),
                domain: Arc::clone(domain),
                category: dn,
            })));
            vec![RemoteValue::Text(name), data, RemoteValue::Text("Table".into())]
        })
        .collect();
    Ok(RemoteRows {
        columns: navigation_columns(),
        rows,
    })
}

/// A category's objects in a domain.
fn objects(
    forest: &Forest,
    domain: &Domain,
    category: &str,
    max_rows: usize,
) -> Result<RemoteRows, ConnectError> {
    let mut conn = forest.session(&domain.server)?;
    let search = Search {
        base: domain.nc.clone(),
        scope: Scope::Subtree,
        filter: Filter::equal("objectCategory", category),
        attributes: Vec::new(),
    };
    let mut rows = Vec::new();
    forest.search(&mut conn, &search, max_rows, &mut |e| {
        rows.push(entry_row(e));
        Ok(())
    })?;
    conn.unbind();
    Ok(RemoteRows {
        columns: object_columns(),
        rows,
    })
}

/// A domain's categories, read when used.
#[derive(Debug)]
struct Categories {
    forest: Arc<Forest>,
    domain: Arc<Domain>,
}

impl LazyRows for Categories {
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        categories(&self.forest, &self.domain, max_rows)
    }
}

/// A category's objects, read when used.
#[derive(Debug)]
struct Objects {
    forest: Arc<Forest>,
    domain: Arc<Domain>,
    category: String,
}

impl LazyRows for Objects {
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        objects(&self.forest, &self.domain, &self.category, max_rows)
    }
}

/// One `ActiveDirectory.Domains` call: the domains table, read once.
pub(crate) struct Call {
    forest: Arc<Forest>,
    rows: Option<RemoteRows>,
}

impl Call {
    pub(crate) fn new(forest: Forest) -> Self {
        Self {
            forest: Arc::new(forest),
            rows: None,
        }
    }
}

impl Source for Call {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            "ActiveDirectory.Domains returns a table of domains, navigated by Name",
        ))
    }

    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(navigation_columns())
    }

    fn fetch(&mut self, _: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if let Some(r) = &self.rows {
            if r.rows.len() > max_rows {
                return Err(limit_rows(max_rows));
            }
            return Ok(r.clone());
        }
        let r = domains(&self.forest, max_rows)?;
        self.rows = Some(r.clone());
        Ok(r)
    }

    fn root_is_table(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_typed_by_name_and_bytes() {
        assert_eq!(
            attribute_value("cn", b"Ann".to_vec()),
            RemoteValue::Text("Ann".into())
        );
        assert_eq!(
            attribute_value("description", b"a\tb\r\nc".to_vec()),
            RemoteValue::Text("a\tb\r\nc".into())
        );
        // printable bytes of a GUID stay binary
        assert_eq!(
            attribute_value("objectGUID", b"abcd".to_vec()),
            RemoteValue::Binary(b"abcd".to_vec())
        );
        assert_eq!(
            attribute_value("x", vec![0xFF, 0]),
            RemoteValue::Binary(vec![0xFF, 0])
        );
        assert_eq!(
            attribute_value("x", vec![b'a', 1]),
            RemoteValue::Binary(vec![b'a', 1])
        );
    }

    #[test]
    fn rows_keep_first_values_and_lists() {
        let e = Entry {
            dn: "CN=Ann,DC=contoso,DC=com".into(),
            attributes: vec![
                ("objectClass".into(), vec![b"top".to_vec(), b"user".to_vec()]),
                ("cn".into(), vec![b"Ann".to_vec()]),
                ("CN".into(), vec![b"dup".to_vec()]),
                ("none".into(), vec![]),
            ],
        };
        let row = entry_row(e);
        assert_eq!(row.len(), object_columns().len());
        let RemoteValue::Record(r) = &row[2] else {
            panic!("{row:?}")
        };
        assert_eq!(r.len(), 3);
        assert_eq!(r[1], ("cn".to_string(), RemoteValue::Text("Ann".into())));
        assert_eq!(r[2].1, RemoteValue::Null);
        assert_eq!(
            row[1],
            RemoteValue::List(vec![
                RemoteValue::Text("top".into()),
                RemoteValue::Text("user".into())
            ])
        );
    }
}
