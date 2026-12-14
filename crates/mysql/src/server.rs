//! The server text of `MySQL.Database`: `host`, `host:port`, `[IPv6]:port` or a bare IPv6
//! address; the port defaults to 3306. `MariaDB.Contents` may add `;database` to it.

/// MySQL's default port.
pub const DEFAULT_PORT: u16 = 3306;

/// A server named by a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// Lower case, without brackets.
    pub host: String,
    pub port: u16,
}

/// Parses the server text.
pub fn parse(text: &str) -> Result<Server, String> {
    let (host, port) = bicraft_data::wire::host_port(text, "MySQL", DEFAULT_PORT)?;
    Ok(Server { host, port })
}

/// The name credentials and privacy levels key a server by: `host:port`, lower case.
pub fn key(text: &str) -> String {
    bicraft_data::wire::host_key(text, DEFAULT_PORT)
}

/// `MariaDB.Contents`' server text, `server[;database]` (Microsoft Learn's MariaDB connector page:
/// the data source is `servername:portnumber;databasename`, port and database optional): the
/// server and the database it names, if any.
pub fn split_mariadb(text: &str) -> (&str, Option<&str>) {
    match text.split_once(';') {
        Some((server, database)) => (server, Some(database.trim()).filter(|d| !d.is_empty())),
        None => (text, None),
    }
}

/// The DNS suffixes of Azure Database for MySQL servers (Azure's global, US Government and China clouds,
/// private links included): servers that take encrypted connections only.
const AZURE_SUFFIXES: &[&str] = &[
    ".mysql.database.azure.com",
    ".mysql.database.usgovcloudapi.net",
    ".mysql.database.chinacloudapi.cn",
];

/// Whether `host` (lower case, as [`parse`] gives it) names an Azure Database for MySQL server.
pub fn is_azure(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    AZURE_SUFFIXES.iter().any(|s| host.ends_with(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_parse() {
        let s = |t: &str| parse(t).map(|s| (s.host, s.port));
        assert_eq!(s("DB.example.com"), Ok(("db.example.com".into(), 3306)));
        assert_eq!(s(" localhost:6543 "), Ok(("localhost".into(), 6543)));
        assert_eq!(s("[::1]:5433"), Ok(("::1".into(), 5433)));
        assert_eq!(s("fe80::1"), Ok(("fe80::1".into(), 3306)));
        for bad in ["", "a b", "h:0", "h:99999", "h:x", "[::1", "[::1]x", "h/x"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(key("Srv"), "srv:3306");
        assert!(is_azure(
            &parse("Srv.mysql.database.azure.com")
                .map(|s| s.host)
                .unwrap_or_default()
        ));
        assert!(is_azure("srv.privatelink.mysql.database.azure.com."));
        assert!(!is_azure("mysql.database.azure.com.example.com"));
        assert!(!is_azure("localhost"));
        assert_eq!(key("[::1]"), "[::1]:3306");
        assert_eq!(split_mariadb("srv:3307;shop"), ("srv:3307", Some("shop")));
        assert_eq!(split_mariadb("srv; "), ("srv", None));
        assert_eq!(split_mariadb("srv"), ("srv", None));
    }
}
