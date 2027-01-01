//! The plumbing the wire-protocol SQL connectors (`bicraft-mysql`, `bicraft-postgres`,
//! `bicraft-sqlserver`) share: the TCP connection with its timeout, the protocol and I/O errors,
//! the `host[:port]` server text, the duration options of their M functions and the socket whose
//! reads and writes stop at a statement's deadline ([`Timed`]). Each crate keeps
//! its own protocol, sign-in and SQL dialect; the TLS client configuration is in [`tls`] (feature
//! `tls`), the test servers' TLS and listener in [`fake`] (feature `fake-server`).
//!
//! Role: connect connector

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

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
/// reused. `message` names the part of the answer that is wrong; what to do follows it.
pub fn protocol(product: &str, message: impl Into<String>) -> ConnectError {
    network(format!(
        "{product}: the answer could not be read ({}): check that the address and the port are those of \
         {product}, and that no proxy stands between; if they are right, run it again",
        message.into()
    ))
}

/// A limit met on this side, or a fault of the connection that is no answer: `message` says it whole.
pub fn stopped(product: &str, message: impl Into<String>) -> ConnectError {
    network(format!("{product}: {}", message.into()))
}

/// An I/O error of `product`'s connection as a protocol error.
pub fn io_error(product: &str, e: &std::io::Error) -> ConnectError {
    use std::io::ErrorKind;
    if let Some(d) = e.get_ref().and_then(|i| i.downcast_ref::<DeadlinePassed>()) {
        return stopped(product, d.to_string());
    }
    match e.kind() {
        ErrorKind::UnexpectedEof => stopped(product, "the server's answer ended early"),
        ErrorKind::TimedOut | ErrorKind::WouldBlock => stopped(product, "the server did not answer in time"),
        _ => stopped(product, format!("connection failed: {e}")),
    }
}

/// The error of a read or a write on a [`Timed`] stream past its deadline.
#[derive(Debug)]
struct DeadlinePassed(Duration);

impl std::fmt::Display for DeadlinePassed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the statement did not finish within {} s (CommandTimeout)",
            self.0.as_secs()
        )
    }
}

impl std::error::Error for DeadlinePassed {}

/// A socket whose reads and writes fail once its deadline has passed. The socket's own read
/// timeout bounds each wait; this bounds their sum, so a server that sends one byte within each
/// timeout cannot hold a statement past its command timeout. It sits under TLS, where one read
/// of the connection may take many reads of the socket.
#[derive(Debug)]
pub struct Timed<S> {
    inner: S,
    deadline: Option<Instant>,
    limit: Duration,
}

/// A name of its own for a statement, by which its server is asked to stop it: another client's could not be meant.
pub fn statement_id() -> String {
    use std::hash::{BuildHasher as _, RandomState};
    let half = || RandomState::new().hash_one(Instant::now());
    format!("bicraft-{:016x}{:016x}", half(), half())
}

impl<S> Timed<S> {
    /// `inner` without a deadline.
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            deadline: None,
            limit: Duration::ZERO,
        }
    }

    /// Starts the clock: reads and writes fail once `limit` has passed from now (never, when
    /// that time cannot be represented).
    pub fn start(&mut self, limit: Duration) {
        self.deadline = Instant::now().checked_add(limit);
        self.limit = limit;
    }

    pub fn get_ref(&self) -> &S {
        &self.inner
    }

    /// Whether nobody waits for the answer any more: its time or the command's is over, or it was cancelled.
    pub fn is_over(&self) -> bool {
        self.check().is_err()
    }

    /// Why nobody waits for the answer any more ([`Timed::is_over`]).
    pub fn check(&self) -> std::io::Result<()> {
        bicraft_env::deadline::check()?;
        match self.deadline {
            Some(d) if Instant::now() >= d => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                DeadlinePassed(self.limit),
            )),
            _ => Ok(()),
        }
    }
}

impl Read for Timed<TcpStream> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.check()?;
        // a server that says nothing holds a command no longer than the command has, nor past its cancellation
        let own = self.inner.read_timeout()?;
        let Some(wait) = bicraft_env::deadline::wait().filter(|w| own.is_none_or(|own| own > *w)) else {
            return self.inner.read(buf);
        };
        let begun = Instant::now();
        self.inner.set_read_timeout(Some(wait))?;
        let read = loop {
            let r = self.inner.read(buf);
            let silent = |e: &std::io::Error| {
                matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                )
            };
            match r {
                Err(e) if silent(&e) && own.is_none_or(|own| begun.elapsed() < own) => {
                    if let Err(over) = self.check() {
                        break Err(over);
                    }
                }
                r => break r,
            }
        };
        self.inner.set_read_timeout(own)?;
        read
    }
}

impl<S: Write> Write for Timed<S> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.check()?;
        self.inner.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// A TCP connection to `host:port`, trying at most 16 of its addresses: the lookup of the name and all of them
/// within `timeout`, and within the time a server gives the command.
pub fn tcp(product: &str, host: &str, port: u16, timeout: Duration) -> Result<TcpStream, ConnectError> {
    use bicraft_env::deadline;
    deadline::check().map_err(|e| network(format!("{product}: {e}")))?;
    let of_command = deadline::left().filter(|left| *left <= timeout);
    let _ends = deadline::set(Instant::now().checked_add(of_command.unwrap_or(timeout)));
    let stopped = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::TimedOut if of_command.is_none() => network(format!(
            "{product}: {host}:{port} did not answer within {} seconds{}",
            timeout.as_secs(),
            bicraft_env::proxy::not_for(host)
        )),
        _ => network(format!("{product}: {e}")),
    };
    let name = host.to_string();
    let found = deadline::leaving(move || (name.as_str(), port).to_socket_addrs());
    let addrs: Vec<_> = found
        .map_err(stopped)?
        .map_err(|_| {
            network(format!(
                "{product}: no server named `{host}` is found on the network: check the name, the connection and the VPN{}",
                bicraft_env::proxy::not_for(host)
            ))
        })?
        .take(16)
        .collect();
    let addrs = crate::reach::open(host, &addrs).map_err(|why| network(format!("{product}: {why}")))?;
    let mut last = None;
    for (n, a) in addrs.iter().enumerate() {
        deadline::check().map_err(stopped)?;
        let left = share(deadline::left().unwrap_or(timeout), addrs.len().saturating_sub(n));
        let to = *a;
        match deadline::leaving(move || TcpStream::connect_timeout(&to, left)).map_err(stopped)? {
            Ok(s) => return Ok(s),
            Err(e) => last = Some(e),
        }
    }
    Err(network(match last {
        Some(e) => format!(
            "{product}: cannot connect to {host}:{port} ({e}){}",
            bicraft_env::proxy::not_for(host)
        ),
        None => format!("{product}: `{host}` has no address"),
    }))
}

/// How long the next of `addresses` still to try may take of the time `left`: one that never answers leaves theirs
/// to the others.
fn share(left: Duration, addresses: usize) -> Duration {
    let of = u32::try_from(addresses).unwrap_or(u32::MAX).max(1);
    left.checked_div(of).unwrap_or(left).max(Duration::from_millis(1))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An answer that is not the protocol's says what to check; a limit of the connection says itself alone.
    #[test]
    fn a_broken_answer_says_what_to_do_and_a_silence_does_not() {
        let broken = protocol("PostgreSQL", "a message of 3 bytes").message;
        assert!(broken.contains("a message of 3 bytes") && broken.contains("check that the address"));
        let late = io_error("PostgreSQL", &std::io::ErrorKind::TimedOut.into()).message;
        assert!(!late.contains("check that the address"), "{late}");
    }

    /// 16 addresses that never answer took 16 times the time to connect.
    #[test]
    fn the_addresses_of_a_name_share_the_time_to_connect() {
        let all = Duration::from_secs(15);
        let mut left = all;
        for n in (1..=16).rev() {
            let one = share(left, n);
            assert!(one <= left && one >= Duration::from_millis(900), "{one:?}");
            left = left.saturating_sub(one);
        }
        assert_eq!(share(all, 1), all);
    }
}
