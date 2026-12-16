//! The server text of `Oracle.Database`, in the Easy Connect form: `host`, `host:port`,
//! `host/service`, `host:port/service`, `[IPv6]:port/service`, each optionally after `tcp://` or
//! `tcps://` (TLS). The port defaults to 1521. Connect descriptors (`(DESCRIPTION=…)`), the
//! `host:port:SID` form, Easy Connect parameters (`?…`), server types and instance names are
//! refused with their reason; a name with no port nor service is taken as a host name, never
//! looked up in a `tnsnames.ora` file (BIcraft reads none).
//!
//! Role: parse connector

/// The port when the server text names none.
pub const DEFAULT_PORT: u16 = 1521;

/// A server named by a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// Lower case, without brackets.
    pub host: String,
    pub port: u16,
    /// The service name (empty: the listener's default service).
    pub service: String,
    /// `tcps://`: connect with TLS.
    pub tls: bool,
}

fn refuse(t: &str, why: &str) -> String {
    format!(
        "`{}` is not an Oracle server BIcraft connects to: {why}",
        t.chars().take(80).collect::<String>()
    )
}

/// Parses the server text.
pub fn parse(text: &str) -> Result<Server, String> {
    let t = text.trim();
    if t.starts_with('(') {
        return Err(refuse(
            t,
            "connect descriptors are not supported; give host:port/service_name",
        ));
    }
    if t.contains('?') {
        return Err(refuse(t, "Easy Connect parameters (`?…`) are not supported"));
    }
    let lower = t.to_ascii_lowercase();
    let (tls, rest) = if lower.starts_with("tcps://") {
        (true, t.get(7..).unwrap_or_default())
    } else if lower.starts_with("tcp://") {
        (false, t.get(6..).unwrap_or_default())
    } else if lower.contains("://") {
        return Err(refuse(t, "the protocol must be tcp or tcps"));
    } else {
        (false, t)
    };
    let (address, service) = match rest.split_once('/') {
        Some((a, s)) => (a, s),
        None => (rest, ""),
    };
    if service.contains('/') {
        return Err(refuse(
            t,
            "instance names (`/service/instance`) are not supported",
        ));
    }
    if service.contains(':') {
        return Err(refuse(
            t,
            "server types (`:dedicated`, `:pooled`) are not supported",
        ));
    }
    if !service
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '$' | '#'))
        || service.len() > 255
    {
        return Err(refuse(
            t,
            "the service name holds characters a service name cannot",
        ));
    }
    // `host:port:SID`, the old form of some drivers
    let parts: Vec<&str> = address.split(':').collect();
    if let [host, port, _] = parts.as_slice()
        && !address.starts_with('[')
        && host.chars().any(|c| c.is_ascii_alphabetic() || c == '.')
        && !port.is_empty()
        && port.chars().all(|c| c.is_ascii_digit())
    {
        return Err(refuse(
            t,
            "the host:port:SID form is not supported; give host:port/service_name",
        ));
    }
    let (host, port) = bicraft_data::wire::host_port(address, "Oracle", DEFAULT_PORT)?;
    Ok(Server {
        host,
        port,
        service: service.to_string(),
        tls,
    })
}

/// The name credentials and privacy levels key a server by: `host:port/service`, lower case
/// (`[IPv6]:port/service`; no `/` without a service), or the trimmed lower-case text when it does
/// not parse.
pub fn key(text: &str) -> String {
    match parse(text) {
        Ok(s) => {
            let host = if s.host.contains(':') {
                format!("[{}]", s.host)
            } else {
                s.host
            };
            let mut k = format!("{host}:{}", s.port);
            if !s.service.is_empty() {
                k.push('/');
                k.push_str(&s.service.to_ascii_lowercase());
            }
            k
        }
        Err(_) => text.trim().to_ascii_lowercase(),
    }
}

/// The connect data sent to the listener: the service, the program and the address. `program`
/// and `user` stand for the client program and its operating-system user; BIcraft sends fixed
/// generic values, never the machine's.
pub fn connect_data(s: &Server, host: &str, port: u16) -> String {
    let protocol = if s.tls { "tcps" } else { "tcp" };
    format!(
        "(DESCRIPTION=(CONNECT_DATA=(SERVICE_NAME={})(CID=(PROGRAM=bicraft)(HOST=bicraft)(USER=bicraft)))\
         (ADDRESS=(PROTOCOL={protocol})(HOST={host})(PORT={port})))",
        s.service
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easy_connect_texts_parse() {
        let s = |t: &str| parse(t).map(|s| (s.host, s.port, s.service, s.tls));
        assert_eq!(
            s("DB.example.com"),
            Ok(("db.example.com".into(), 1521, String::new(), false))
        );
        assert_eq!(
            s(" db:1522/ORCLPDB1 "),
            Ok(("db".into(), 1522, "ORCLPDB1".into(), false))
        );
        assert_eq!(
            s("tcps://db/sales.example"),
            Ok(("db".into(), 1521, "sales.example".into(), true))
        );
        assert_eq!(s("[::1]:1521/x"), Ok(("::1".into(), 1521, "x".into(), false)));
        for bad in [
            "",
            "(DESCRIPTION=(ADDRESS=(HOST=h)))",
            "db:1521:ORCL",
            "db/svc/inst",
            "db/svc:dedicated",
            "db/svc?ssl_server_dn_match=yes",
            "ldap://dir/x",
            "db:0/x",
            "a b",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert_eq!(key("DB:1521/OrclPdb"), "db:1521/orclpdb");
        assert_eq!(key("db"), "db:1521");
        let c = connect_data(&parse("tcps://h:2484/s").unwrap(), "h", 2484);
        assert!(c.contains("(SERVICE_NAME=s)") && c.contains("(PROTOCOL=tcps)") && c.contains("(PORT=2484)"));
    }
}
