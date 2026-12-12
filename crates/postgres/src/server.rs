//! The server text of `PostgreSQL.Database`: `host`, `host:port`, `[IPv6]:port` or a bare IPv6
//! address; the port defaults to 5432.

/// PostgreSQL's default port.
pub const DEFAULT_PORT: u16 = 5432;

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

/// The name credentials and privacy levels key a server by: `host:port`, lower case.
pub fn key(text: &str) -> String {
    bicraft_data::wire::host_key(text, DEFAULT_PORT)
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
        assert_eq!(key("[::1]"), "[::1]:5432");
    }
}
