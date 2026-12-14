//! The server text of `SapHana.Database`: `host:port`, `host`, `[IPv6]:port` or a bare IPv6
//! address; the port defaults to 30015, the SQL port of a single-container system (Microsoft
//! Learn, SAP HANA database connector). SAP HANA Cloud hosts end in `.hanacloud.ondemand.com`
//! and take encrypted connections only.
//!
//! Role: parse connector

/// The port when the server text names none.
pub const DEFAULT_PORT: u16 = 30015;

/// A server named by a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// Lower case, without brackets.
    pub host: String,
    pub port: u16,
}

/// Parses the server text.
pub fn parse(text: &str) -> Result<Server, String> {
    let (host, port) = bicraft_data::wire::host_port(text, "SAP HANA", DEFAULT_PORT)?;
    Ok(Server { host, port })
}

/// The name credentials and privacy levels key a server by: `host:port`, lower case.
pub fn key(text: &str) -> String {
    bicraft_data::wire::host_key(text, DEFAULT_PORT)
}

/// Whether `host` (lower case, as [`parse`] gives it) names an SAP HANA Cloud instance.
pub fn is_cloud(host: &str) -> bool {
    host.trim_end_matches('.').ends_with(".hanacloud.ondemand.com")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_parse() {
        let s = |t: &str| parse(t).map(|s| (s.host, s.port));
        assert_eq!(s("HANA.example.com"), Ok(("hana.example.com".into(), 30015)));
        assert_eq!(s(" localhost:30041 "), Ok(("localhost".into(), 30041)));
        assert_eq!(s("[::1]:443"), Ok(("::1".into(), 443)));
        for bad in ["", "a b", "h:0", "h:x"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(key("Srv"), "srv:30015");
        assert!(is_cloud("abc.hana.prod-eu10.hanacloud.ondemand.com"));
        assert!(is_cloud("abc.hanacloud.ondemand.com."));
        assert!(!is_cloud("hanacloud.ondemand.com.example.org"));
    }
}
