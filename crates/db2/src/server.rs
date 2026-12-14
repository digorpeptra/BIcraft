//! The server text of `DB2.Database`: `host`, `host:port`, `[IPv6]:port` or a bare IPv6
//! address; the port defaults to 50000, Db2's usual one (bicraft connects with TLS, so the text
//! names the server's TLS port, its `SSL_SVCENAME`, when that differs).
//!
//! Role: parse connector

/// The port when the server text names none.
pub const DEFAULT_PORT: u16 = 50000;

/// A server named by a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// Lower case, without brackets.
    pub host: String,
    pub port: u16,
}

/// Parses the server text.
pub fn parse(text: &str) -> Result<Server, String> {
    let (host, port) = bicraft_data::wire::host_port(text, "Db2", DEFAULT_PORT)?;
    Ok(Server { host, port })
}

/// Parses the server text of `Informix.Database`, which must name the port: Informix answers
/// DRDA clients on a listener of its own (an `sqlhosts` entry of protocol `drsoctcp` or, with
/// TLS, `drsocssl`), with no usual port number.
pub fn parse_informix(text: &str) -> Result<Server, String> {
    let (host, port) = bicraft_data::wire::host_port(text, "Informix", 0)?;
    if port == 0 {
        return Err(format!(
            "`{}` names no port: give the Informix server's DRDA port (host:port)",
            text.trim().chars().take(80).collect::<String>()
        ));
    }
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
        assert_eq!(s("DB2.example.com"), Ok(("db2.example.com".into(), 50000)));
        assert_eq!(s(" localhost:50001 "), Ok(("localhost".into(), 50001)));
        assert_eq!(s("[::1]:446"), Ok(("::1".into(), 446)));
        for bad in ["", "a b", "h:0", "h:x"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(key("Srv"), "srv:50000");
    }
}
