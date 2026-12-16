//! L3: the Active Directory connector of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows it (`allow_connectors: ["activedirectory"]`), it runs Power Query's
//! `ActiveDirectory.Domains(forestRootDomainName)` over LDAP v3 ([`conn`], [`message`],
//! [`ber`]), on a TLS connection ([`tls`]: LDAPS, or StartTLS), signing in with a simple bind of
//! a user name and a password:
//!
//! - the call is a table of the forest's domains (`Name`, `Data`, `Kind` `Domain`), read from the
//!   `crossRef` objects of the partitions container ([MS-ADTS]);
//! - a domain's `Data` is a table of the object categories of the forest's schema (`Name`, the
//!   category's `lDAPDisplayName`, `Data`, `Kind` `Table`);
//! - a category's `Data` is a table of the domain's objects of that category (`distinguishedName`,
//!   `objectClass` as a list, and `Attributes`, a record of every attribute the server returns).
//!
//! Every nested table is read when it is used. The table shape is bicraft's own: Microsoft Learn
//! describes the connector's Navigator (a domain, then its objects) but not its columns, so they
//! have not been compared with Power BI Desktop ([`directory`], docs/formats/active-directory.md).
//! Desktop signs in with Windows authentication; bicraft takes a user name and a password and
//! sends them only over TLS. Network access goes only to the domain the query names and to the
//! domains of its forest. No real domain controller has been reached yet: the protocol is
//! implemented from its RFCs and tested against the fake server of [`fake`].
//!
//! Role: connect connector

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod ber;
pub mod conn;
mod directory;
pub mod message;
pub mod tls;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bicraft_data::connect::{Arg, ConnectError, ConnectErrorKind, Connector, Source};
use rustls::ClientConfig;

pub use directory::{attribute_value, entry_row, object_columns};

/// The product in errors.
pub const PRODUCT: &str = "Active Directory";

/// The M function this connector runs.
pub const FUNCTION: &str = "ActiveDirectory.Domains";

/// The environment variables the engine's default credential provider and [`Settings::from_env`]
/// read.
pub const USER_ENV: &str = "BICRAFT_ACTIVEDIRECTORY_USER";
pub const PASSWORD_ENV: &str = "BICRAFT_ACTIVEDIRECTORY_PASSWORD";
pub const CA_FILE_ENV: &str = "BICRAFT_ACTIVEDIRECTORY_CA_FILE";
pub const TRUST_ENV: &str = "BICRAFT_ACTIVEDIRECTORY_TRUST_SERVER_CERTIFICATE";
pub const SECURITY_ENV: &str = "BICRAFT_ACTIVEDIRECTORY_SECURITY";
pub const SERVERS_ENV: &str = "BICRAFT_ACTIVEDIRECTORY_SERVERS";

/// LDAPS's port (LDAP over TLS) and LDAP's (RFC 4511 section 5.2).
pub const LDAPS_PORT: u16 = 636;
pub const LDAP_PORT: u16 = 389;

/// A password. Its `Debug` output hides it; it has no `Display`.
#[derive(Clone)]
pub struct Password(Arc<str>);

impl Password {
    pub fn new(text: &str) -> Self {
        Self(text.into())
    }

    pub(crate) fn text(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(***)")
    }
}

/// A user name as the domain takes it in a simple bind (`user@contoso.com`, `CONTOSO\user` or a
/// distinguished name) and its password.
#[derive(Debug, Clone)]
pub struct Credential {
    pub user: String,
    pub password: Password,
}

/// Where the credentials of a forest come from, asked with the forest's [`key`] when the first
/// connection opens (`Err`: why there are none, shown to the user).
pub type CredentialProvider = Arc<dyn Fn(&str) -> Result<Credential, String> + Send + Sync>;

/// How the connection is secured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Security {
    /// TLS from the first byte, port 636 by default (the default).
    Ldaps,
    /// StartTLS on the LDAP port, 389 by default.
    StartTls,
    /// No TLS: the sign-in is refused. Only for the tests of that refusal.
    Plain,
}

impl Security {
    /// The port a server named without one is reached on.
    pub fn default_port(self) -> u16 {
        match self {
            Security::Ldaps => LDAPS_PORT,
            Security::StartTls | Security::Plain => LDAP_PORT,
        }
    }
}

/// How the connector connects.
#[derive(Debug, Clone)]
pub struct Settings {
    pub security: Security,
    pub connect_timeout: Duration,
    /// Longest wait for one exchange (a bind, a page of a search).
    pub command_timeout: Duration,
    /// Accept any server certificate (still encrypted, but not authenticated).
    pub trust_server_certificate: bool,
    /// More trusted CA certificates (DER), beside the bundled Mozilla roots.
    pub extra_roots: Vec<Vec<u8>>,
    /// The server of a domain of the forest (its DNS name, lower case) when it is not reached by
    /// that name: `host` or `host:port`.
    pub servers: Vec<(String, String)>,
    /// Entries asked per page of a search.
    pub page_size: i64,
    /// Most pages of one search.
    pub max_pages: usize,
    /// The bounds of each message read.
    pub limits: message::Limits,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            security: Security::Ldaps,
            connect_timeout: Duration::from_secs(15),
            command_timeout: Duration::from_secs(2 * 60),
            trust_server_certificate: false,
            extra_roots: Vec::new(),
            servers: Vec::new(),
            page_size: 500,
            max_pages: 100_000,
            limits: message::Limits::default(),
        }
    }
}

impl Settings {
    /// The defaults with `BICRAFT_ACTIVEDIRECTORY_SECURITY` (`ldaps` or `starttls`),
    /// `_CA_FILE` (a PEM file of CA certificates), `_TRUST_SERVER_CERTIFICATE` (`1`/`true`) and
    /// `_SERVERS` (`domain=host[:port]`, separated by `;`) applied.
    pub fn from_env() -> Result<Self, String> {
        let mut s = Self::default();
        if let Ok(v) = bicraft_env::var(SECURITY_ENV) {
            s.security = match v.trim().to_ascii_lowercase().as_str() {
                "" | "ldaps" => Security::Ldaps,
                "starttls" => Security::StartTls,
                _ => return Err(format!("{SECURITY_ENV}: expected ldaps or starttls")),
            };
        }
        if let Ok(v) = bicraft_env::var(TRUST_ENV) {
            s.trust_server_certificate = bicraft_data::wire::flag(&v).unwrap_or(false);
        }
        if let Some(path) = bicraft_env::var_os(CA_FILE_ENV).filter(|p| !p.is_empty()) {
            let text = std::fs::read(&path).map_err(|e| format!("{CA_FILE_ENV}: {e}"))?;
            s.extra_roots = tls::pem_certificates(&text).map_err(|e| format!("{CA_FILE_ENV}: {e}"))?;
        }
        if let Ok(v) = bicraft_env::var(SERVERS_ENV) {
            s.servers = servers(&v).map_err(|e| format!("{SERVERS_ENV}: {e}"))?;
        }
        Ok(s)
    }
}

/// Reads `domain=host[:port];…`.
pub fn servers(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (domain, server) = part.split_once('=').ok_or_else(|| {
            format!(
                "`{}` is not domain=host[:port]",
                part.chars().take(80).collect::<String>()
            )
        })?;
        let (domain, server) = (domain.trim(), server.trim());
        bicraft_data::wire::host_port(domain, PRODUCT, LDAPS_PORT)?;
        bicraft_data::wire::host_port(server, PRODUCT, LDAPS_PORT)?;
        out.push((domain.to_ascii_lowercase(), server.to_string()));
        if out.len() > 1000 {
            return Err("more than 1000 servers".into());
        }
    }
    Ok(out)
}

/// The name credentials and privacy levels key a forest by: the domain as the query names it,
/// trimmed, in lower case.
pub fn key(text: &str) -> String {
    bicraft_data::privacy::normalize("activedirectory", text)
}

fn unsupported(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Unsupported, message)
}

/// The domain a call names: `forestRootDomainName`, as `host` or `host:port`.
pub fn domain_argument(args: &[Arg]) -> Result<&str, ConnectError> {
    if args.len() > 1 {
        return Err(unsupported(format!(
            "{FUNCTION} takes one argument, the forest root domain's name"
        )));
    }
    match args.first() {
        Some(Arg::Text(t)) if !t.trim().is_empty() => Ok(t.as_str()),
        None | Some(Arg::Null) | Some(Arg::Text(_)) => Err(unsupported(format!(
            "{FUNCTION} without a domain reads the domain of the machine it runs on, which bicraft does not look \
             up: name the forest root domain (ActiveDirectory.Domains(\"contoso.com\"))"
        ))),
        Some(_) => Err(unsupported(format!("{FUNCTION}: the domain must be text"))),
    }
}

/// The Active Directory connector ([`Connector`] named `activedirectory`).
pub struct ActiveDirectoryConnector {
    credentials: CredentialProvider,
    settings: Settings,
    tls: Mutex<Option<Arc<ClientConfig>>>,
}

impl ActiveDirectoryConnector {
    pub fn new(credentials: CredentialProvider, settings: Settings) -> Self {
        Self {
            credentials,
            settings,
            tls: Mutex::new(None),
        }
    }
}

impl Connector for ActiveDirectoryConnector {
    fn name(&self) -> &'static str {
        "activedirectory"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        if !self.handles(function) {
            return Err(unsupported(format!(
                "`{function}` is not an Active Directory function"
            )));
        }
        let text = domain_argument(args)?;
        let (host, port) =
            bicraft_data::wire::host_port(text, PRODUCT, self.settings.security.default_port())
                .map_err(|m| unsupported(format!("{FUNCTION}: {m}")))?;
        let tls = tls::TLS.cached_config(
            &self.tls,
            &self.settings.extra_roots,
            self.settings.trust_server_certificate,
        )?;
        let forest = directory::Forest::new(
            directory::Server { host, port },
            key(text),
            Arc::clone(&self.credentials),
            self.settings.clone(),
            tls,
        );
        Ok(Box::new(directory::Call::new(forest)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_and_keys() {
        let t = |s: &str| Arg::Text(s.into());
        assert_eq!(domain_argument(&[t("contoso.com")]).unwrap(), "contoso.com");
        for bad in [
            vec![],
            vec![Arg::Null],
            vec![t(" ")],
            vec![Arg::Number(1.0)],
            vec![t("a"), t("b")],
        ] {
            assert!(domain_argument(&bad).is_err(), "{bad:?}");
        }
        assert_eq!(key(" Contoso.COM "), "contoso.com");
        assert!(!format!("{:?}", Password::new("hunter2")).contains("hunter2"));
    }

    #[test]
    fn server_lists() {
        assert_eq!(
            servers("Child.contoso.com = dc1.child.contoso.com:636 ; x.test=127.0.0.1").unwrap(),
            [
                (
                    "child.contoso.com".to_string(),
                    "dc1.child.contoso.com:636".to_string()
                ),
                ("x.test".to_string(), "127.0.0.1".to_string())
            ]
        );
        assert!(servers("child.contoso.com").is_err());
        assert!(servers("a=b c").is_err());
    }
}
