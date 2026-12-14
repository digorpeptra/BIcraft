//! The server text of `Exasol.Database` (Microsoft Learn's "Connection String", e.g.
//! `192.168.80.11..15:8563`): Exasol's connection string of hosts, `host[/fingerprint][,host…][:port]`.
//! A host may be a range, `prefix<a>..<b>suffix` (`10.0.0.11..15`, `exa1..3.example.com`), the
//! hosts `a` to `b`; the port, after the last host, defaults to 8563 (Learn's example); a host
//! may carry the SHA-256 fingerprint of its server certificate after a `/` (hexadecimal), which
//! then replaces the certificate chain check. BIcraft tries the hosts in the order written and
//! keeps the first that accepts the TCP connection. An ODBC data source name (`DSN=…`) is not a
//! host list: BIcraft reads no ODBC configuration.
//!
//! Role: parse connector

/// The port when the server text names none.
pub const DEFAULT_PORT: u16 = 8563;
/// Most hosts a server text expands to.
pub const MAX_HOSTS: usize = 64;

/// A host of a server text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    /// Lower case.
    pub name: String,
    /// The certificate's SHA-256 fingerprint, upper-case hexadecimal, when given.
    pub fingerprint: Option<String>,
}

/// A server named by a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub hosts: Vec<Host>,
    pub port: u16,
}

fn host_ok(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}

/// `prefix<a>..<b>suffix` as its hosts, or the name alone.
fn expand(name: &str, out: &mut Vec<String>) -> Result<(), String> {
    let Some((left, right)) = name.split_once("..") else {
        out.push(name.to_string());
        return Ok(());
    };
    let a_at = left.rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + 1);
    let (prefix, a) = left.split_at(a_at);
    let b_len = right.find(|c: char| !c.is_ascii_digit()).unwrap_or(right.len());
    let (b, suffix) = right.split_at(b_len);
    let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) else {
        return Err(format!("`{name}` is not a host range (prefix1..3suffix)"));
    };
    if a > b || suffix.contains("..") {
        return Err(format!("`{name}` is not a host range (prefix1..3suffix)"));
    }
    for i in a..=b {
        if out.len() >= MAX_HOSTS {
            return Err(format!("the server text names more than {MAX_HOSTS} hosts"));
        }
        out.push(format!("{prefix}{i}{suffix}"));
    }
    Ok(())
}

/// Parses the server text.
pub fn parse(text: &str) -> Result<Server, String> {
    let t = text.trim();
    let bad = || {
        format!(
            "`{}` is not an Exasol server (host[..range][/fingerprint][,host…][:port])",
            t.chars().take(80).collect::<String>()
        )
    };
    if t.len() >= 4 && t.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("DSN=")) {
        return Err(format!(
            "`{}` names an ODBC data source; BIcraft reads no ODBC configuration: give the hosts and port \
             (host:8563)",
            t.chars().take(80).collect::<String>()
        ));
    }
    let (list, port) = match t.rsplit_once(':') {
        Some((l, p)) => (
            l,
            p.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(bad)?,
        ),
        None => (t, DEFAULT_PORT),
    };
    let mut hosts = Vec::new();
    for item in list.split(',') {
        let (name, fingerprint) = match item.trim().split_once('/') {
            Some((n, f)) => {
                let f = f.trim();
                if f.len() != 64 || !f.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!(
                        "`{}` is not a certificate fingerprint (64 hexadecimal digits of its SHA-256)",
                        f.chars().take(80).collect::<String>()
                    ));
                }
                (n.trim(), Some(f.to_ascii_uppercase()))
            }
            None => (item.trim(), None),
        };
        let mut names = Vec::new();
        expand(&name.to_ascii_lowercase(), &mut names)?;
        for n in names {
            if !host_ok(&n) {
                return Err(bad());
            }
            if hosts.len() >= MAX_HOSTS {
                return Err(format!("the server text names more than {MAX_HOSTS} hosts"));
            }
            hosts.push(Host {
                name: n,
                fingerprint: fingerprint.clone(),
            });
        }
    }
    if hosts.is_empty() {
        return Err(bad());
    }
    Ok(Server { hosts, port })
}

/// The name credentials and privacy levels key a server by: its hosts as written (ranges kept,
/// fingerprints dropped) and its port, lower case; the trimmed lower-case text when it does not
/// parse.
pub fn key(text: &str) -> String {
    let t = text.trim();
    if parse(t).is_err() {
        return t.to_ascii_lowercase();
    }
    let (list, port) = match t.rsplit_once(':') {
        Some((l, p)) => (l, p.trim().parse::<u16>().unwrap_or(DEFAULT_PORT)),
        None => (t, DEFAULT_PORT),
    };
    let hosts: Vec<String> = list
        .split(',')
        .map(|h| h.split('/').next().unwrap_or(h).trim().to_ascii_lowercase())
        .collect();
    format!("{}:{port}", hosts.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_parse() {
        let names =
            |t: &str| parse(t).map(|s| (s.hosts.into_iter().map(|h| h.name).collect::<Vec<_>>(), s.port));
        assert_eq!(
            names("EXA.example.com"),
            Ok((vec!["exa.example.com".into()], 8563))
        );
        assert_eq!(
            names("192.168.80.11..13:8563"),
            Ok((
                vec![
                    "192.168.80.11".into(),
                    "192.168.80.12".into(),
                    "192.168.80.13".into()
                ],
                8563
            ))
        );
        assert_eq!(
            names("exa1..2.corp, other:9000"),
            Ok((vec!["exa1.corp".into(), "exa2.corp".into(), "other".into()], 9000))
        );
        let fp = "ab".repeat(32);
        let s = parse(&format!("h1/{fp},h2:8563")).unwrap();
        assert_eq!(s.hosts[0].fingerprint.as_deref(), Some("AB".repeat(32).as_str()));
        assert_eq!(s.hosts[1].fingerprint, None);
        for bad in [
            "",
            "a b",
            "h:0",
            "h:x",
            "h/zz",
            "h3..1",
            "h1..x",
            "1..1000",
            "DSN=exa-one",
            "h,",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(parse("DSN=exa-one").unwrap_err().contains("ODBC"));
        assert_eq!(
            key("Exa1..3 , B/{fp}:9000".replace("{fp}", &fp).as_str()),
            "exa1..3,b:9000"
        );
        assert_eq!(key("srv"), "srv:8563");
    }
}
