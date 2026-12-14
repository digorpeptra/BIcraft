//! The server text of `ApacheSpark.Tables`, `Impala.Database`, `ApacheHiveLLAP.Database` and
//! `AzureHiveLLAP.Database`: `host[:port]` for the TCP transports (a URL's scheme and path
//! dropped), a URL `http[s]://host[:port][/path]` or `host[:port]` for Thrift over HTTP.
//! Impala's port defaults to 21050 (Microsoft Learn, Impala database connector); Spark's to
//! HiveServer2's 10000 (TCP), 10001 (`http`) or 443 (`https`), the HTTP path to `/cliservice`;
//! Hive LLAP's to 10500 (Standard) or 10501 (HTTP) (Microsoft Learn, Hive LLAP connector);
//! Azure HDInsight's to 443 and the path `/hive2` (Microsoft Learn, HDInsight's Hive JDBC
//! connection string).
//!
//! Role: parse connector

/// Ports when the server text names none.
pub const IMPALA_PORT: u16 = 21050;
pub const SPARK_PORT: u16 = 10000;
pub const SPARK_HTTP_PORT: u16 = 10001;
pub const HIVE_LLAP_PORT: u16 = 10500;
pub const HIVE_LLAP_HTTP_PORT: u16 = 10501;
pub const AZURE_HIVE_LLAP_PORT: u16 = 443;
/// The HTTP path when the URL names none.
pub const HTTP_PATH: &str = "/cliservice";
/// The HTTP path of an Azure HDInsight cluster's HiveServer2.
pub const AZURE_HTTP_PATH: &str = "/hive2";

/// A server named by a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// Lower case, without brackets.
    pub host: String,
    pub port: u16,
    /// The HTTP path (`/cliservice`); empty for the TCP transports.
    pub path: String,
}

/// `scheme://rest` split, the scheme in lower case.
fn scheme(text: &str) -> (Option<String>, &str) {
    match text.split_once("://") {
        Some((s, rest)) if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '+') => {
            (Some(s.to_ascii_lowercase()), rest)
        }
        _ => (None, text),
    }
}

/// The server of a TCP transport (`default_port` when none is named).
pub fn parse_tcp(text: &str, product: &str, default_port: u16) -> Result<Server, String> {
    let (_, rest) = scheme(text.trim());
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port) = bicraft_data::wire::host_port(authority, product, default_port)?;
    Ok(Server {
        host,
        port,
        path: String::new(),
    })
}

/// The server of Thrift over HTTP (Spark's defaults).
pub fn parse_http(text: &str, product: &str) -> Result<Server, String> {
    parse_http_at(text, product, SPARK_HTTP_PORT, HTTP_PATH)
}

/// The server of Thrift over HTTP: `default_port` when the text names no port and no `https`
/// scheme, `default_path` when it names no path.
pub fn parse_http_at(
    text: &str,
    product: &str,
    default_port: u16,
    default_path: &str,
) -> Result<Server, String> {
    let (scheme, rest) = scheme(text.trim());
    let default_port = match scheme.as_deref() {
        None | Some("http") => default_port,
        Some("https") => 443,
        Some(other) => return Err(format!("`{other}://` is not an HTTP URL of a {product} server")),
    };
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => rest.split_at(i),
        None => (rest, ""),
    };
    let (host, port) = bicraft_data::wire::host_port(authority, product, default_port)?;
    let path = path.split(['?', '#']).next().unwrap_or("");
    let path = if path.is_empty() || path == "/" {
        default_path.to_string()
    } else if path.chars().all(|c| c.is_ascii_graphic()) {
        path.to_string()
    } else {
        return Err(format!("`{path}` is not an HTTP path"));
    };
    Ok(Server { host, port, path })
}

/// The name credentials and privacy levels key a server by: `host:port`, lower case
/// (`default_port` when the text names none).
pub fn key(text: &str, http: bool, default_port: u16) -> String {
    let parsed = if http {
        parse_http_at(text, "", default_port, HTTP_PATH)
    } else {
        parse_tcp(text, "", default_port)
    };
    match parsed {
        Ok(s) if s.host.contains(':') => format!("[{}]:{}", s.host, s.port),
        Ok(s) => format!("{}:{}", s.host, s.port),
        Err(_) => text.trim().to_ascii_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_parse() {
        let tcp = |t: &str| parse_tcp(t, "Impala", IMPALA_PORT).map(|s| (s.host, s.port));
        assert_eq!(
            tcp("Impala.example.com"),
            Ok(("impala.example.com".into(), 21050))
        );
        assert_eq!(tcp(" h:21000 "), Ok(("h".into(), 21000)));
        assert_eq!(tcp("http://h:10000/cliservice"), Ok(("h".into(), 10000)));
        assert_eq!(tcp("[::1]:1"), Ok(("::1".into(), 1)));
        for bad in ["", "a b", "h:0", "h:x"] {
            assert!(parse_tcp(bad, "Impala", IMPALA_PORT).is_err(), "{bad}");
        }
        let http = |t: &str| parse_http(t, "Spark").map(|s| (s.host, s.port, s.path));
        assert_eq!(
            http("http://example.com:10000/cliservice"),
            Ok(("example.com".into(), 10000, "/cliservice".into()))
        );
        assert_eq!(
            http("HTTPS://h/sparkhive2?x=1"),
            Ok(("h".into(), 443, "/sparkhive2".into()))
        );
        assert_eq!(http("h"), Ok(("h".into(), 10001, "/cliservice".into())));
        assert!(parse_http("ftp://h", "Spark").is_err());
        assert!(parse_http("http://h/a b", "Spark").is_err());
        assert_eq!(key("HTTP://H:1/x", true, 0), "h:1");
        assert_eq!(key("srv", false, IMPALA_PORT), "srv:21050");
        let azure = |t: &str| {
            parse_http_at(t, "HDInsight", AZURE_HIVE_LLAP_PORT, AZURE_HTTP_PATH)
                .map(|s| (s.host, s.port, s.path))
        };
        assert_eq!(
            azure("Cluster.azurehdinsight.net"),
            Ok(("cluster.azurehdinsight.net".into(), 443, "/hive2".into()))
        );
        assert_eq!(azure("http://h:8443/x"), Ok(("h".into(), 8443, "/x".into())));
        assert_eq!(key("http://h", true, HIVE_LLAP_HTTP_PORT), "h:10501");
    }
}
