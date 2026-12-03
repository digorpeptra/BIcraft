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

fn host_ok(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

/// Parses the server text.
pub fn parse(text: &str) -> Result<Server, String> {
    let t = text.trim();
    let bad = || {
        format!(
            "`{}` is not a PostgreSQL server (host or host:port)",
            t.chars().take(80).collect::<String>()
        )
    };
    let (host, port) = if let Some(rest) = t.strip_prefix('[') {
        let (h, after) = rest.split_once(']').ok_or_else(bad)?;
        match after {
            "" => (h, None),
            p => (h, Some(p.strip_prefix(':').ok_or_else(bad)?)),
        }
    } else if t.matches(':').count() > 1 {
        (t, None)
    } else {
        match t.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (t, None),
        }
    };
    if !host_ok(host) {
        return Err(bad());
    }
    let port = match port {
        None => DEFAULT_PORT,
        Some(p) => p.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(bad)?,
    };
    Ok(Server {
        host: host.to_ascii_lowercase(),
        port,
    })
}

/// The name credentials and privacy levels key a server by: `host:port`, lower case.
pub fn key(text: &str) -> String {
    match parse(text) {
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
