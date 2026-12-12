//! The plumbing the wire-protocol SQL connectors (`bicraft-mysql`, `bicraft-postgres`,
//! `bicraft-sqlserver`) share: the TCP connection with its timeout, the protocol and I/O errors,
//! the `host[:port]` server text and the duration options of their M functions. Each crate keeps
//! its own protocol, sign-in and SQL dialect; the TLS client configuration is in [`tls`] (feature
//! `tls`), the test servers' TLS and listener in [`fake`] (feature `fake-server`).
//!
//! Role: connect connector

use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use crate::connect::{Arg, ConnectError, ConnectErrorKind};

#[cfg(feature = "fake-server")]
pub mod fake;
#[cfg(feature = "tls")]
pub mod tls;

/// A network error.
pub fn network(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::Network, message.into())
}

/// A protocol error of `product` (a malformed or truncated message): the connection is not
/// reused.
pub fn protocol(product: &str, message: impl Into<String>) -> ConnectError {
    network(format!("{product}: {}", message.into()))
}

/// An I/O error of `product`'s connection as a protocol error.
pub fn io_error(product: &str, e: &std::io::Error) -> ConnectError {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::UnexpectedEof => protocol(product, "the server's answer ended early"),
        ErrorKind::TimedOut | ErrorKind::WouldBlock => protocol(product, "the server did not answer in time"),
        _ => protocol(product, format!("connection failed: {e}")),
    }
}

/// A TCP connection to `host:port`, trying at most 16 of its addresses, each within `timeout`.
pub fn tcp(product: &str, host: &str, port: u16, timeout: Duration) -> Result<TcpStream, ConnectError> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| network(format!("{product}: cannot resolve `{host}` ({e})")))?
        .take(16)
        .collect();
    let mut last = None;
    for a in &addrs {
        match TcpStream::connect_timeout(a, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last = Some(e),
        }
    }
    Err(network(match last {
        Some(e) => format!("{product}: cannot connect to {host}:{port} ({e})"),
        None => format!("{product}: `{host}` has no address"),
    }))
}

/// A duration option of `function`, bounded to 1 s – 24 h.
pub fn duration(function: &str, name: &str, v: &Arg) -> Result<Duration, ConnectError> {
    let unsupported = |m: String| ConnectError::new(ConnectErrorKind::Unsupported, m);
    match v {
        Arg::Duration(ms) if *ms >= 1000 && *ms <= 86_400_000 => Ok(Duration::from_millis(ms.unsigned_abs())),
        Arg::Duration(_) => Err(unsupported(format!(
            "{function}: {name} must be between 1 second and 24 hours"
        ))),
        _ => Err(unsupported(format!("{function}: {name} must be a duration"))),
    }
}

/// An on/off setting of the environment: `1`/`true`/`yes` or `0`/`false`/`no`.
pub fn flag(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

fn host_ok(h: &str) -> bool {
    !h.is_empty()
        && h.len() <= 253
        && h.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

/// A server text `host`, `host:port`, `[IPv6]:port` or a bare IPv6 address: the host in lower
/// case without brackets, and the port (`default_port` when none is given). The error names
/// `product`.
pub fn host_port(text: &str, product: &str, default_port: u16) -> Result<(String, u16), String> {
    let t = text.trim();
    let bad = || {
        format!(
            "`{}` is not a {product} server (host or host:port)",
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
        None => default_port,
        Some(p) => p.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(bad)?,
    };
    Ok((host.to_ascii_lowercase(), port))
}

/// The name credentials and privacy levels key a [`host_port`] server by: `host:port`, lower
/// case (`[IPv6]:port`), or the trimmed lower-case text when it does not parse.
pub fn host_key(text: &str, default_port: u16) -> String {
    match host_port(text, "", default_port) {
        Ok((h, port)) if h.contains(':') => format!("[{h}]:{port}"),
        Ok((h, port)) => format!("{h}:{port}"),
        Err(_) => text.trim().to_ascii_lowercase(),
    }
}
