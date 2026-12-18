//! The server text of `PostgreSQL.Database`: `host`, `host:port`, `[IPv6]:port` or a bare IPv6
//! address; the port defaults to 5432 (5439 for Amazon Redshift, 5433 for Vertica, 5480 for IBM
//! Netezza, 35433 for Data Virtuality).

/// PostgreSQL's default port.
pub const DEFAULT_PORT: u16 = 5432;
/// Amazon Redshift's default port (clusters and serverless workgroups).
pub const REDSHIFT_PORT: u16 = 5439;

/// A server named by a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// Lower case, without brackets.
    pub host: String,
    pub port: u16,
}

/// Parses the server text.
pub fn parse(text: &str) -> Result<Server, String> {
    let (host, port) = bicraft_data::wire::host_port(text, "PostgreSQL", DEFAULT_PORT)?;
    Ok(Server { host, port })
}

/// Parses the server text of `AmazonRedshift.Database`: the port defaults to 5439.
pub fn parse_redshift(text: &str) -> Result<Server, String> {
    let (host, port) = bicraft_data::wire::host_port(text, "Amazon Redshift", REDSHIFT_PORT)?;
    Ok(Server { host, port })
}

/// Vertica's default port (its client port).
pub const VERTICA_PORT: u16 = 5433;

/// Parses the server text of `Vertica.Database`: the port defaults to 5433.
pub fn parse_vertica(text: &str) -> Result<Server, String> {
    let (host, port) = bicraft_data::wire::host_port(text, "Vertica", VERTICA_PORT)?;
    Ok(Server { host, port })
}

/// The name a Vertica server's credentials and privacy level are kept under: `host:port`, lower
/// case, the port defaulting to 5433.
pub fn vertica_key(text: &str) -> String {
    bicraft_data::wire::host_key(text, VERTICA_PORT)
}

/// Data Virtuality's default port (Microsoft Learn's Data Virtuality LDW connector; the
/// server's encrypted PostgreSQL-protocol port, `dv-odbc-ssl`).
pub const DATA_VIRTUALITY_PORT: u16 = 35433;

/// Parses the server text of `DataVirtuality.Database`: the port defaults to 35433.
pub fn parse_datavirtuality(text: &str) -> Result<Server, String> {
    let (host, port) = bicraft_data::wire::host_port(text, "Data Virtuality", DATA_VIRTUALITY_PORT)?;
    Ok(Server { host, port })
}

/// The name a Data Virtuality server's credentials and privacy level are kept under:
/// `host:port`, lower case, the port defaulting to 35433.
pub fn datavirtuality_key(text: &str) -> String {
    bicraft_data::wire::host_key(text, DATA_VIRTUALITY_PORT)
}

/// IBM Netezza's default port (Microsoft Learn's sample server `netezza:5480`).
pub const NETEZZA_PORT: u16 = 5480;

/// Parses the server text of `Netezza.Database`: the port defaults to 5480.
pub fn parse_netezza(text: &str) -> Result<Server, String> {
    let (host, port) = bicraft_data::wire::host_port(text, "Netezza", NETEZZA_PORT)?;
    Ok(Server { host, port })
}

/// The name a Netezza server's credentials and privacy level are kept under: `host:port`, lower
/// case, the port defaulting to 5480.
pub fn netezza_key(text: &str) -> String {
    bicraft_data::wire::host_key(text, NETEZZA_PORT)
}

/// The name credentials and privacy levels key a server by: `host:port`, lower case (an Amazon
/// Redshift host's port defaulting to 5439).
pub fn key(text: &str) -> String {
    let redshift = parse(text).is_ok_and(|s| is_redshift(&s.host));
    bicraft_data::wire::host_key(text, if redshift { REDSHIFT_PORT } else { DEFAULT_PORT })
}

/// The DNS suffixes of Azure Database for PostgreSQL servers (Azure's global, US Government and China clouds,
/// private links included): servers that take encrypted connections only.
const AZURE_SUFFIXES: &[&str] = &[
    ".postgres.database.azure.com",
    ".postgres.database.usgovcloudapi.net",
    ".postgres.database.chinacloudapi.cn",
];

/// Whether `host` (lower case, as [`parse`] gives it) names an Azure Database for PostgreSQL server.
pub fn is_azure(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    AZURE_SUFFIXES.iter().any(|s| host.ends_with(s))
}

/// The DNS suffix of Azure HorizonDB endpoints
/// (`<cluster>.rw.<cluster id>.<region>.horizondb.azure.com`, Microsoft Learn, "Public access
/// and private endpoints in Azure HorizonDB"): servers that take encrypted connections only.
const HORIZONDB_SUFFIX: &str = ".horizondb.azure.com";

/// Whether `host` (lower case, as [`parse`] gives it) names an Azure HorizonDB endpoint.
pub fn is_horizondb(host: &str) -> bool {
    host.trim_end_matches('.').ends_with(HORIZONDB_SUFFIX)
}

/// The DNS suffixes of Amazon Redshift endpoints: provisioned clusters
/// (`<cluster>.<id>.<region>.redshift.amazonaws.com`) and serverless workgroups
/// (`<workgroup>.<account>.<region>.redshift-serverless.amazonaws.com`), AWS China's included.
const REDSHIFT_SUFFIXES: &[&str] = &[
    ".redshift.amazonaws.com",
    ".redshift-serverless.amazonaws.com",
    ".redshift.amazonaws.com.cn",
    ".redshift-serverless.amazonaws.com.cn",
];

/// Whether `host` (lower case, as [`parse`] gives it) names an Amazon Redshift endpoint.
pub fn is_redshift(host: &str) -> bool {
    let host = host.trim_end_matches('.');
    REDSHIFT_SUFFIXES.iter().any(|s| host.ends_with(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_parse() {
        let s = |t: &str| parse(t).map(|s| (s.host, s.port));
        assert_eq!(s("DB.example.com"), Ok(("db.example.com".into(), 5432)));
        assert_eq!(s(" localhost:6543 "), Ok(("localhost".into(), 6543)));
        assert_eq!(s("[::1]:5433"), Ok(("::1".into(), 5433)));
        assert_eq!(s("fe80::1"), Ok(("fe80::1".into(), 5432)));
        for bad in ["", "a b", "h:0", "h:99999", "h:x", "[::1", "[::1]x", "h/x"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(key("Srv"), "srv:5432");
        assert!(is_azure(
            &parse("Srv.postgres.database.azure.com")
                .map(|s| s.host)
                .unwrap_or_default()
        ));
        assert!(is_azure("srv.privatelink.postgres.database.azure.com."));
        assert!(!is_azure("postgres.database.azure.com.example.com"));
        assert!(!is_azure("localhost"));
        assert!(is_horizondb("shop.rw.abc123.westeurope.horizondb.azure.com."));
        assert!(!is_horizondb("horizondb.azure.com.example.com") && !is_horizondb("localhost"));
        assert_eq!(key("[::1]"), "[::1]:5432");
        let rs = "Shop.ab12.eu-west-1.redshift.amazonaws.com";
        assert!(is_redshift(&parse(rs).map(|s| s.host).unwrap_or_default()));
        assert!(is_redshift(
            "wg.123456789012.us-east-1.redshift-serverless.amazonaws.com"
        ));
        assert!(!is_redshift("redshift.amazonaws.com.example.com") && !is_redshift("localhost"));
        assert_eq!(parse_redshift(rs).map(|s| s.port), Ok(5439));
        assert_eq!(key(rs), format!("{}:5439", rs.to_ascii_lowercase()));
        assert_eq!(key(&format!("{rs}:5439")), key(rs));
        assert_eq!(parse_vertica("Vdb").map(|s| s.port), Ok(5433));
        assert_eq!(vertica_key("VDB"), "vdb:5433");
        assert_eq!(vertica_key("vdb:5433"), vertica_key("Vdb"));
        assert_eq!(parse_netezza("NZ").map(|s| s.port), Ok(5480));
        assert_eq!(netezza_key("nz:5480"), netezza_key("NZ"));
        assert_eq!(parse_datavirtuality("DV").map(|s| s.port), Ok(35433));
        assert_eq!(datavirtuality_key("dv:35433"), datavirtuality_key("DV"));
    }
}
