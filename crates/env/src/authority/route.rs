//! Where a request's connection goes: to the server, or through the network's proxy ([`crate::proxy`]),
//! then TLS with the authorities the client trusts.
//!
//! Role: connect connector
//!
//! Through a proxy, an `https` address takes a tunnel (`CONNECT`, RFC 9110, 9.3.6) and an `http` one is
//! asked for in absolute form (RFC 9112, 3.2.2), as curl does: proxies often open tunnels to port 443
//! only. When the client's resolver gave the addresses to ask for (a server's connectors, whose rule is on
//! addresses: `bicraft_data::reach`), the tunnel goes to one of them, for `http` too, so the proxy does
//! not look the name up again. The sign-in is sent to the proxy alone, never to the server.

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

use base64::Engine as _;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, StreamOwned};
use ureq::config::Config;
use ureq::http::Uri;
use ureq::tls::RootCerts;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::time::Duration::NotHappening;
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, Either, LazyBuffers, NextTimeout, RustlsConnector, TcpConnector,
    Transport, TransportAdapter,
};

use super::{client_config, hint, in_time, narrow_config};
use crate::deadline;
use crate::proxy::{self, PASSWORD, Proxy, USER};

/// Longest answer to a `CONNECT` and longest first line of a request (bytes).
const MAX_HEAD: usize = 64 * 1024;
/// Most addresses of one name a proxy is asked for.
const MAX_ASKED: usize = 3;

fn other(why: impl Into<String>) -> ureq::Error {
    ureq::Error::Other(why.into().into())
}

/// The resolver of a client without a rule on addresses: a name a proxy will look up is not looked up here,
/// where a company's network may not know it.
#[derive(Debug, Default)]
pub struct Names(Lookup);

/// ureq's own resolver, whose thread for a lookup with a time limit ends after it was let go
/// ([`crate::threads`]): ureq detaches it as it ends.
#[derive(Debug, Default)]
pub struct Lookup(DefaultResolver);

impl Resolver for Lookup {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        // (without a limit, ureq starts no thread)
        let unlimited = NextTimeout {
            after: NotHappening,
            ..timeout
        };
        if timeout.after.is_not_happening() {
            return self.0.resolve(uri, config, unlimited);
        }
        let (tx, found) = sync_channel(1);
        let (uri, config) = (uri.clone(), config.clone());
        let thread = std::thread::Builder::new().name("bicraft-lookup".into());
        crate::threads::let_go(thread, move || {
            // (nobody listens any more once the time is over)
            let _ = tx.send(DefaultResolver::default().resolve(&uri, &config, unlimited));
        })?;
        let begun = Instant::now();
        loop {
            deadline::check()?;
            let left = timeout.after.saturating_sub(begun.elapsed());
            match found.recv_timeout(deadline::wait().map_or(left, |w| w.min(left))) {
                Ok(found) => return found,
                Err(RecvTimeoutError::Timeout) if begun.elapsed() < *timeout.after => {}
                Err(RecvTimeoutError::Timeout) => return Err(ureq::Error::Timeout(timeout.reason)),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(other("the lookup of the server's name stopped"));
                }
            }
        }
    }
}

impl Resolver for Names {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let https = uri.scheme_str() == Some("https");
        let set = proxy::current().map_err(other)?;
        if set.of(https, uri.host().unwrap_or_default()).is_some() {
            return Ok(self.empty());
        }
        self.0.resolve(uri, config, timeout)
    }
}

/// How the TLS of a client's servers is checked.
#[derive(Debug)]
enum Tls {
    /// By this configuration; `bundled` when every authority BIcraft trusts is in it, so
    /// [`super::CA_FILE`] is what adds one.
    Ours {
        config: Result<Arc<ClientConfig>, String>,
        bundled: bool,
    },
    /// As ureq's own settings say (a server whose certificate is not checked).
    Ureq(RustlsConnector),
}

/// The connector of every HTTP client: the socket, the proxy, TLS.
#[derive(Debug)]
pub(super) struct Route {
    direct: bool,
    tls: Tls,
}

impl Route {
    pub(super) fn of(config: &Config, direct: bool) -> Route {
        let set = config.tls_config();
        let tls = match set.root_certs() {
            _ if set.disable_verification() => Tls::Ureq(RustlsConnector::default()),
            RootCerts::WebPki => Tls::Ours {
                config: client_config(&[]),
                bundled: true,
            },
            RootCerts::Specific(certs) => Tls::Ours {
                config: narrow_config(
                    certs
                        .iter()
                        .map(|c| CertificateDer::from(c.der().to_vec()))
                        .collect(),
                ),
                bundled: false,
            },
            _ => Tls::Ureq(RustlsConnector::default()),
        };
        Route { direct, tls }
    }

    fn open(&self, details: &ConnectionDetails) -> Result<Box<dyn Transport>, ureq::Error> {
        let https = details.needs_tls();
        let set = match self.direct {
            true => Arc::default(),
            false => proxy::current().map_err(other)?,
        };
        let tcp = match set.of(https, details.uri.host().unwrap_or_default()) {
            None => socket(details)?,
            Some(p) => through(p, details)?,
        };
        if !https {
            return Ok(tcp);
        }
        match &self.tls {
            Tls::Ours { config, bundled } => {
                let config = config.as_ref().map_err(|e| other(e.clone()))?;
                let host = details.uri.host().unwrap_or_default();
                let made = secure(tcp, config, host, details);
                made.map_err(|e| if *bundled { explained(e) } else { e })
            }
            Tls::Ureq(c) => match c.connect(details, Some(tcp))? {
                Some(Either::A(t)) => Ok(t),
                Some(Either::B(t)) => Ok(Box::new(t)),
                None => Err(ureq::Error::ConnectionFailed),
            },
        }
    }
}

impl Connector<()> for Route {
    type Out = Box<dyn Transport>;

    fn connect(&self, details: &ConnectionDetails, _: Option<()>) -> Result<Option<Self::Out>, ureq::Error> {
        // (the connection and its TLS handshake, which no transport bounds yet)
        self.open(&with(
            details,
            details.uri,
            details.addrs.clone(),
            in_time(details.timeout)?,
        ))
        .map(Some)
    }
}

/// `details` for `uri` at `addrs`, with `timeout`.
fn with<'a>(
    details: &'a ConnectionDetails<'a>,
    uri: &'a Uri,
    addrs: ResolvedSocketAddrs,
    timeout: NextTimeout,
) -> ConnectionDetails<'a> {
    ConnectionDetails {
        uri,
        addrs,
        config: details.config,
        request_level: details.request_level,
        resolver: details.resolver,
        now: details.now,
        timeout,
        current_time: Arc::clone(&details.current_time),
        run_connector: Arc::clone(&details.run_connector),
        register_shutdown: Arc::clone(&details.register_shutdown),
    }
}

/// A socket to one of the addresses of `details`, whose waits end when the command does.
fn socket(details: &ConnectionDetails) -> Result<Box<dyn Transport>, ureq::Error> {
    let (uri, config, addrs) = (details.uri.clone(), details.config.clone(), details.addrs.clone());
    let (request_level, now, timeout) = (details.request_level, details.now, details.timeout);
    let current_time = Arc::clone(&details.current_time);
    let run_connector = Arc::clone(&details.run_connector);
    let register_shutdown = Arc::clone(&details.register_shutdown);
    let made: Option<Either<(), _>> = deadline::leaving(move || {
        let details = ConnectionDetails {
            uri: &uri,
            addrs,
            config: &config,
            request_level,
            resolver: &DefaultResolver::default(),
            now,
            timeout,
            current_time,
            run_connector,
            register_shutdown,
        };
        TcpConnector::default().connect(&details, None)
    })??;
    match made {
        Some(Either::B(t)) => Ok(Box::new(Looking(Box::new(t)))),
        _ => Err(ureq::Error::ConnectionFailed),
    }
}

/// A socket that waits for its server a moment at a time, and looks between them whether the command was
/// cancelled ([`deadline::wait`]): whatever TLS or proxy is above it waits so too.
#[derive(Debug)]
struct Looking(Box<dyn Transport>);

impl Transport for Looking {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.0.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        deadline::check()?;
        self.0.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let begun = Instant::now();
        loop {
            deadline::check()?;
            let mut moment = timeout;
            let left = match timeout.after.is_not_happening() {
                true => None,
                false => Some(timeout.after.saturating_sub(begun.elapsed())),
            };
            let Some(wait) = deadline::wait().filter(|w| left.is_none_or(|left| left > *w)) else {
                // (no more than is left of it)
                if let Some(left) = left {
                    moment.after = left.max(Duration::from_millis(1)).into();
                }
                return self.0.await_input(moment);
            };
            moment.after = wait.into();
            match self.0.await_input(moment) {
                Err(ureq::Error::Timeout(_)) => {}
                r => return r,
            }
        }
    }

    fn is_open(&mut self) -> bool {
        self.0.is_open()
    }

    fn is_tls(&self) -> bool {
        self.0.is_tls()
    }
}

/// The connection to `details`' server that `p` opens.
fn through(p: &Proxy, details: &ConnectionDetails) -> Result<Box<dyn Transport>, ureq::Error> {
    let host = details.uri.host().unwrap_or_default();
    let port = details.uri.port_u16();
    if !details.needs_tls() && details.addrs.is_empty() {
        let at = port.map_or_else(|| host.to_string(), |port| format!("{host}:{port}"));
        return Ok(Box::new(Forward {
            inner: dial(p, details)?,
            head: Some(Head {
                origin: format!("http://{at}"),
                sign_in: sign_in(p),
            }),
            heard: false,
            proxy: p.clone(),
        }));
    }
    let port = port.unwrap_or(if details.needs_tls() { 443 } else { 80 });
    if details.addrs.is_empty() {
        return tunnel(p, &format!("{host}:{port}"), details).map_err(|(e, _)| e);
    }
    let mut last = ureq::Error::HostNotFound;
    for a in details.addrs.iter().take(MAX_ASKED) {
        match tunnel(p, &a.to_string(), details) {
            Ok(t) => return Ok(t),
            Err((e, again)) => {
                last = e;
                if !again {
                    break;
                }
            }
        }
    }
    Err(last)
}

/// A connection to the proxy itself.
fn dial(p: &Proxy, details: &ConnectionDetails) -> Result<Box<dyn Transport>, ureq::Error> {
    let down = |e: ureq::Error| match e {
        ureq::Error::Timeout(_) => e,
        e => other(format!(
            "cannot connect to the proxy {} that {} names ({e})",
            p.at(),
            p.setting
        )),
    };
    let uri: Uri = p
        .address()
        .parse()
        .map_err(|_| other(format!("{}: the proxy's address is not readable", p.setting)))?;
    let addrs = Lookup::default()
        .resolve(&uri, details.config, details.timeout)
        .map_err(down)?;
    let at = with(details, &uri, addrs, details.timeout);
    let tcp = socket(&at).map_err(down)?;
    if !p.tls {
        return Ok(tcp);
    }
    let config = client_config(&[]).map_err(other)?;
    let tls = secure(tcp, &config, &p.host, &at).map_err(|e| down(explained(e)))?;
    Ok(Box::new(Tunnel(tls)))
}

/// `Proxy-Authorization`'s line (RFC 7617, UTF-8), when there is a sign-in.
fn sign_in(p: &Proxy) -> String {
    p.login.as_ref().map_or_else(String::new, |l| {
        let pair = base64::prelude::BASE64_STANDARD.encode(format!("{}:{}", l.user, l.password));
        format!("Proxy-Authorization: Basic {pair}\r\n")
    })
}

/// A tunnel to `target` (`host:port`); an error with whether another address of the name may do.
fn tunnel(
    p: &Proxy,
    target: &str,
    details: &ConnectionDetails,
) -> Result<Box<dyn Transport>, (ureq::Error, bool)> {
    let stop = |e: ureq::Error| (e, false);
    let mut io = TransportAdapter::new(dial(p, details).map_err(stop)?, Arc::clone(&details.current_time));
    io.set_timeout(details.timeout);
    let ask = format!(
        "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{}\r\n",
        sign_in(p)
    );
    io.write_all(ask.as_bytes()).map_err(|e| stop(e.into()))?;
    let mut head = Vec::new();
    // a byte at a time from the transport's buffer: what follows the head is the server's
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8];
        let n = io.read(&mut byte).map_err(|e| stop(e.into()))?;
        if n == 0 || head.len() >= MAX_HEAD {
            return Err(stop(other(format!(
                "the proxy {} that {} names did not answer as an HTTP proxy does",
                p.at(),
                p.setting
            ))));
        }
        head.extend_from_slice(&byte);
    }
    let head = String::from_utf8_lossy(&head);
    match status(head.as_bytes()) {
        Some(200..=299) => Ok(Box::new(Tunnel(io.into_inner()))),
        Some(407) => Err(stop(wants_sign_in(p, &head))),
        Some(s @ 502..=504) => Err((
            other(format!(
                "the proxy {} could not reach {target} (HTTP {s})",
                p.at()
            )),
            true,
        )),
        Some(s) => Err(stop(refused(p, target, s, details))),
        None => Err(stop(other(format!(
            "the proxy {} did not answer in HTTP",
            p.at()
        )))),
    }
}

/// The proxy will not open a tunnel to `target`.
fn refused(p: &Proxy, target: &str, status: u16, details: &ConnectionDetails) -> ureq::Error {
    let host = details.uri.host().unwrap_or_default();
    let named = target.starts_with(&format!("{host}:"));
    let by_address = if named {
        String::new()
    } else {
        format!(
            "; this server asked for the address of `{host}` that it checked: its operator lets a proxy that \
             refuses the machine's own network by itself find the names, with --proxy-resolves"
        )
    };
    other(format!(
        "the proxy {} refuses a connection to {target} (HTTP {status}){by_address}",
        p.at()
    ))
}

/// The status of an HTTP answer's first line.
fn status(head: &[u8]) -> Option<u16> {
    let rest = head.strip_prefix(b"HTTP/1.")?;
    let digits = rest.get(1..)?.strip_prefix(b" ")?.get(..3)?;
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// The proxy answered 407: what sign-in it wants, and where that is set.
fn wants_sign_in(p: &Proxy, head: &str) -> ureq::Error {
    let schemes: Vec<&str> = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("proxy-authenticate"))
        .filter_map(|(_, v)| v.split_whitespace().next())
        .take(4)
        .collect();
    let at = p.at();
    if !schemes.is_empty() && !schemes.iter().any(|s| s.eq_ignore_ascii_case("basic")) {
        let known = |s: &&&str| s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let schemes: Vec<&str> = schemes.iter().filter(known).copied().collect();
        return other(format!(
            "the proxy {at} asks for a sign-in BIcraft does not have ({}): it signs in with a user name and a \
             password (Basic)",
            schemes.join(", ")
        ));
    }
    let what = match &p.login {
        Some(_) => "did not accept the user name and password",
        None => "asks for a user name and a password",
    };
    let place = match p.setting.as_str() {
        s if s.contains(' ') => "they are set beside its address".to_string(),
        _ => format!("{USER} and {PASSWORD} hold them"),
    };
    other(format!("the proxy {at} {what}: {place}"))
}

/// What the first line of a request through the proxy becomes.
#[derive(Debug)]
struct Head {
    origin: String,
    sign_in: String,
}

/// A connection to a proxy that carries one `http` request, its address in absolute form.
struct Forward {
    inner: Box<dyn Transport>,
    /// Until the request's first line is sent.
    head: Option<Head>,
    /// Whether the answer's first bytes were looked at.
    heard: bool,
    proxy: Proxy,
}

// (the head holds the sign-in)
impl std::fmt::Debug for Forward {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Forward")
    }
}

/// The start of a request, `GET /path HTTP/1.1\r\n…`, as a proxy takes it.
fn absolute(request: &[u8], head: &Head) -> Option<Vec<u8>> {
    let end = request.windows(2).position(|w| w == b"\r\n")?;
    let (line, rest) = request.split_at_checked(end.checked_add(2)?)?;
    let space = line.iter().position(|b| *b == b' ')?;
    let (method, path) = line.split_at_checked(space.checked_add(1)?)?;
    Some(
        [
            method,
            head.origin.as_bytes(),
            path,
            head.sign_in.as_bytes(),
            rest,
        ]
        .concat(),
    )
}

impl Transport for Forward {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        let Some(head) = self.head.take() else {
            return self.inner.transmit_output(amount, timeout);
        };
        let request = self.inner.buffers().output().get(..amount).unwrap_or_default();
        // (ureq writes whole lines)
        let sent = absolute(request, &head).ok_or_else(|| other("the request has no first line"))?;
        let mut rest = sent.as_slice();
        while !rest.is_empty() {
            let out = self.inner.buffers().output();
            let n = rest.len().min(out.len());
            let (now, later) = rest.split_at(n);
            match out.get_mut(..n) {
                Some(out) if n > 0 => out.copy_from_slice(now),
                _ => return Err(other("no room to send the request")),
            }
            self.inner.transmit_output(n, timeout)?;
            rest = later;
        }
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let more = self.inner.await_input(timeout)?;
        if !self.heard {
            let input = self.inner.buffers().input();
            if input.windows(4).any(|w| w == b"\r\n\r\n") || !more || input.len() > MAX_HEAD {
                self.heard = true;
                if status(input) == Some(407) {
                    let head = String::from_utf8_lossy(input).into_owned();
                    return Err(wants_sign_in(&self.proxy, &head));
                }
            }
        }
        Ok(more)
    }

    /// One request each: the next one's first line would have to be changed too.
    fn is_open(&mut self) -> bool {
        false
    }
}

/// A connection the proxy handed over: whatever its own TLS, the server's has not started.
#[derive(Debug)]
struct Tunnel(Box<dyn Transport>);

impl Transport for Tunnel {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.0.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.0.transmit_output(amount, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        self.0.await_input(timeout)
    }

    fn is_open(&mut self) -> bool {
        self.0.is_open()
    }
}

/// `e` with [`hint`] after its own text.
fn explained(e: ureq::Error) -> ureq::Error {
    let refused = match &e {
        ureq::Error::Rustls(t) => hint(t),
        ureq::Error::Io(io) => io
            .get_ref()
            .and_then(|i| i.downcast_ref::<rustls::Error>())
            .and_then(hint),
        _ => None,
    };
    match (refused, e) {
        (Some(h), ureq::Error::Io(io)) => {
            ureq::Error::Io(std::io::Error::new(io.kind(), format!("{io} ({h})")))
        }
        (Some(h), e) => ureq::Error::Other(format!("{e} ({h})").into()),
        (None, e) => e,
    }
}

/// TLS over `tcp` with the server `host`, checked by `config`.
fn secure(
    tcp: Box<dyn Transport>,
    config: &Arc<ClientConfig>,
    host: &str,
    details: &ConnectionDetails,
) -> Result<Box<dyn Transport>, ureq::Error> {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let name = ServerName::try_from(host.to_string())
        .map_err(|_| ureq::Error::Tls("the address has no valid host name"))?;
    let mut conn = ClientConnection::new(Arc::clone(config), name)?;
    let mut sock = TransportAdapter::new(tcp, Arc::clone(&details.current_time));
    sock.set_timeout(details.timeout);
    conn.complete_io(&mut sock)?;
    Ok(Box::new(Secure {
        buffers: LazyBuffers::new(
            details.config.input_buffer_size(),
            details.config.output_buffer_size(),
        ),
        stream: StreamOwned::new(conn, sock),
    }))
}

/// An open TLS connection, as ureq reads and writes it.
struct Secure {
    buffers: LazyBuffers,
    stream: StreamOwned<ClientConnection, TransportAdapter>,
}

impl std::fmt::Debug for Secure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secure")
    }
}

impl Transport for Secure {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.stream.sock.set_timeout(timeout);
        let out = self.buffers.output().get(..amount).unwrap_or_default();
        self.stream.write_all(out)?;
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        self.stream.sock.set_timeout(timeout);
        let n = self.stream.read(self.buffers.input_append_buf())?;
        self.buffers.input_appended(n);
        Ok(n > 0)
    }

    fn is_open(&mut self) -> bool {
        self.stream.sock.get_mut().is_open()
    }

    fn is_tls(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ureq::unversioned::transport::time::Duration;

    #[test]
    fn a_lookup_with_a_limit_gives_what_one_without_gives() {
        let (lookup, config) = (Lookup::default(), Config::default());
        let ask = |after: Duration| {
            let reason = ureq::Timeout::Resolve;
            let uri = Uri::from_static("http://127.0.0.1:81/x");
            let limit = NextTimeout {
                after,
                reason,
                ..NextTimeout::default()
            };
            lookup.resolve(&uri, &config, limit)
        };
        let found = ask(Duration::from_secs(60)).unwrap();
        assert_eq!(*found, *ask(NotHappening).unwrap());
        assert_eq!(found.iter().map(|a| a.port()).collect::<Vec<_>>(), [81]);
    }
}
