//! Where a request's connection goes: to the server, or through the network's proxy ([`crate::proxy`]),
//! then TLS with the authorities the client trusts.
//!
//! Role: connect connector
//!
//! Through a proxy, an `https` address takes a tunnel (`CONNECT`, RFC 9110, 9.3.6) and an `http` one is
//! asked for in absolute form (RFC 9112, 3.2.2), as curl does: proxies often open tunnels to port 443
//! only. When the client's resolver gave the addresses to ask for (a server's connectors, whose rule is on
//! addresses: `bicraft_data::reach`), the tunnel goes to one of them, for `http` too, so the proxy does
//! not look the name up again. The sign-in ([`super::sign_in`]) is sent to the proxy alone, never to the
//! server. A SOCKS proxy ([`super::socks`]) opens a connection for `http` as for `https`.

use std::io::{ErrorKind, Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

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

use super::sign_in::{Again, SignIn};
use super::{client_config, hint, in_time, narrow_config, socks};
use crate::deadline;
use crate::proxy::{self, Proxy, Socks};

/// Longest answer to a `CONNECT` and longest first line of a request (bytes).
const MAX_HEAD: usize = 64 * 1024;
/// Most addresses of one name a proxy is asked for.
const MAX_ASKED: usize = 3;
/// Most times a request is sent for its sign-in on a proxy: the plain one, NTLM's two messages, or a
/// Digest nonce renewed.
const MAX_ROUNDS: usize = 4;
/// Longest request kept to be sent again after a proxy asked for a sign-in, and longest text it says so with.
const MAX_AGAIN: usize = 8 * 1024 * 1024;
const MAX_REFUSAL: usize = 1024 * 1024;

pub(super) fn other(why: impl Into<String>) -> ureq::Error {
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
        self.0.resolve(uri, config, timeout).map_err(unscripted)
    }
}

/// `e`, of a server reached without a proxy, with what to do where the system names its proxy by a script. What ran out
/// of time stays what it is: its caller tells it apart.
fn unscripted(e: ureq::Error) -> ureq::Error {
    let (kind, text) = match &e {
        ureq::Error::Io(io) => (io.kind(), io.to_string()),
        ureq::Error::HostNotFound => (ErrorKind::NotFound, e.to_string()),
        ureq::Error::ConnectionFailed => (ErrorKind::ConnectionRefused, e.to_string()),
        _ => return e,
    };
    match crate::system_proxy::script() {
        Some(why) => ureq::Error::Io(std::io::Error::new(kind, format!("{text} ({why})"))),
        None => e,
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
            None => socket(details).map_err(|e| match self.direct {
                true => e,
                false => unscripted(e),
            })?,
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

/// Makes another connection to the proxy, once the first one's `details` are gone.
type Dial = Box<dyn Fn(NextTimeout) -> Result<Box<dyn Transport>, ureq::Error> + Send + Sync>;

fn dial_later(p: &Proxy, d: &ConnectionDetails) -> Dial {
    let (p, uri, config) = (p.clone(), d.uri.clone(), d.config.clone());
    let (request_level, now) = (d.request_level, d.now);
    let current_time = Arc::clone(&d.current_time);
    let run_connector = Arc::clone(&d.run_connector);
    let register_shutdown = Arc::clone(&d.register_shutdown);
    Box::new(move |timeout| {
        let resolver = DefaultResolver::default();
        let details = ConnectionDetails {
            uri: &uri,
            addrs: resolver.empty(),
            config: &config,
            request_level,
            resolver: &resolver,
            now,
            timeout,
            current_time: Arc::clone(&current_time),
            run_connector: Arc::clone(&run_connector),
            register_shutdown: Arc::clone(&register_shutdown),
        };
        dial(&p, &details)
    })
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
    if !details.needs_tls() && details.addrs.is_empty() && p.socks.is_none() {
        let at = port.map_or_else(|| host.to_string(), |port| format!("{host}:{port}"));
        return Ok(Box::new(Forward {
            inner: dial(p, details)?,
            origin: format!("http://{at}"),
            sign_in: SignIn::new(p)?,
            request: Vec::new(),
            started: false,
            heard: false,
            rounds: 1,
            proxy: p.clone(),
            dial: dial_later(p, details),
        }));
    }
    let port = port.unwrap_or(if details.needs_tls() { 443 } else { 80 });
    let open = |host: &str, port: u16| match p.socks {
        Some(_) => by_socks(p, host, port, details),
        None => tunnel(p, &format!("{host}:{port}"), details),
    };
    let looked_up;
    let addrs = match p.socks {
        // `socks5://`: this machine finds the name, as curl does
        Some(Socks { finds_names: false }) if details.addrs.is_empty() && proxy::literal(host).is_none() => {
            looked_up = Lookup::default().resolve(details.uri, details.config, details.timeout)?;
            &looked_up
        }
        _ => &details.addrs,
    };
    if addrs.is_empty() {
        return open(host, port).map_err(|(e, _)| e);
    }
    let mut last = ureq::Error::HostNotFound;
    for a in addrs.iter().take(MAX_ASKED) {
        let ip = match a.ip() {
            std::net::IpAddr::V6(ip) => format!("[{ip}]"),
            ip => ip.to_string(),
        };
        match open(&ip, a.port()) {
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

/// The connection to `host` that the SOCKS proxy `p` opens; an error with whether another address of the name
/// may do.
fn by_socks(
    p: &Proxy,
    host: &str,
    port: u16,
    details: &ConnectionDetails,
) -> Result<Box<dyn Transport>, (ureq::Error, bool)> {
    let mut io = TransportAdapter::new(
        dial(p, details).map_err(|e| (e, false))?,
        Arc::clone(&details.current_time),
    );
    io.set_timeout(details.timeout);
    match socks::connect(&mut io, p.login.as_ref(), host, port) {
        Ok(()) => Ok(Box::new(Tunnel(io.into_inner()))),
        Err(e) => {
            // (a cancelled command, or its time over, stays what it is)
            let ours = matches!(
                e.kind(),
                ErrorKind::InvalidData | ErrorKind::HostUnreachable | ErrorKind::UnexpectedEof
            );
            if !ours {
                return Err((e.into(), false));
            }
            let again = e.kind() == ErrorKind::HostUnreachable;
            let why = match e.kind() {
                ErrorKind::UnexpectedEof => "it ended the conversation".to_string(),
                _ => e.to_string(),
            };
            let at = p.at();
            Err((
                other(format!(
                    "no connection to {host}:{port} through the proxy {at} ({why})"
                )),
                again,
            ))
        }
    }
}

/// The head of an answer, read a byte at a time from the transport's buffer: what follows it is not taken.
fn read_head(io: &mut TransportAdapter, p: &Proxy) -> Result<String, ureq::Error> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut byte = [0u8];
        let n = io.read(&mut byte)?;
        if n == 0 || head.len() >= MAX_HEAD {
            return Err(other(format!(
                "the proxy {} that {} names did not answer as an HTTP proxy does",
                p.at(),
                p.setting
            )));
        }
        head.extend_from_slice(&byte);
    }
    Ok(String::from_utf8_lossy(&head).into_owned())
}

/// The value of a header in the head of an answer.
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines()
        .filter_map(|l| l.split_once(':'))
        .find_map(|(n, v)| n.trim().eq_ignore_ascii_case(name).then(|| v.trim()))
}

/// The length of the text after a 407's head, when the connection goes on after it.
fn goes_on(head: &str, p: &Proxy) -> Result<usize, ureq::Error> {
    let closes = ["connection", "proxy-connection"]
        .iter()
        .filter_map(|n| header(head, n))
        .any(|v| v.to_ascii_lowercase().contains("close"));
    header(head, "content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| !closes && *n <= MAX_REFUSAL)
        .ok_or_else(|| {
            other(format!(
                "the proxy {} ends the connection its NTLM sign-in began on",
                p.at()
            ))
        })
}

/// A tunnel to `target` (`host:port`); an error with whether another address of the name may do.
fn tunnel(
    p: &Proxy,
    target: &str,
    details: &ConnectionDetails,
) -> Result<Box<dyn Transport>, (ureq::Error, bool)> {
    let stop = |e: ureq::Error| (e, false);
    let connection = || -> Result<TransportAdapter, ureq::Error> {
        let mut io = TransportAdapter::new(dial(p, details)?, Arc::clone(&details.current_time));
        io.set_timeout(details.timeout);
        Ok(io)
    };
    let mut io = connection().map_err(stop)?;
    let mut sign_in = SignIn::new(p).map_err(stop)?;
    for _ in 0..MAX_ROUNDS {
        let line = sign_in.line("CONNECT", target).map_err(stop)?;
        let ask = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{line}\r\n");
        io.write_all(ask.as_bytes()).map_err(|e| stop(e.into()))?;
        let head = read_head(&mut io, p).map_err(stop)?;
        match status(head.as_bytes()) {
            Some(200..=299) => return Ok(Box::new(Tunnel(io.into_inner()))),
            Some(407) => match sign_in.refused(&head).map_err(stop)? {
                Again::Anywhere => io = connection().map_err(stop)?,
                Again::Here => {
                    let n = goes_on(&head, p).map_err(stop)?;
                    let mut text = vec![0u8; n];
                    io.read_exact(&mut text).map_err(|e| stop(e.into()))?;
                }
            },
            Some(s @ 502..=504) => {
                return Err((
                    other(format!(
                        "the proxy {} could not reach {target} (HTTP {s})",
                        p.at()
                    )),
                    true,
                ));
            }
            Some(s) => return Err(stop(refused(p, target, s, details))),
            None => {
                return Err(stop(other(format!(
                    "the proxy {} did not answer in HTTP",
                    p.at()
                ))));
            }
        }
    }
    Err(stop(asks_again(p)))
}

fn asks_again(p: &Proxy) -> ureq::Error {
    other(format!(
        "the proxy {} asks for its sign-in again and again",
        p.at()
    ))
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

/// A connection to a proxy that carries one `http` request, its address in absolute form.
struct Forward {
    inner: Box<dyn Transport>,
    /// `http://host`, before the request's own path.
    origin: String,
    sign_in: SignIn,
    /// What was sent, as the client wrote it: sent again when the proxy asks for another sign-in. Empty once it is
    /// too long.
    request: Vec<u8>,
    started: bool,
    /// Whether the answer's first bytes were looked at.
    heard: bool,
    rounds: usize,
    proxy: Proxy,
    dial: Dial,
}

// (the request may hold a server's sign-in)
impl std::fmt::Debug for Forward {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Forward")
    }
}

/// The start of a request, `GET /path HTTP/1.1\r\n…`, as a proxy takes it.
fn absolute(request: &[u8], origin: &str, sign_in: &mut SignIn) -> Result<Vec<u8>, ureq::Error> {
    // (ureq writes whole lines)
    let none = || other("the request has no first line");
    let end = request.windows(2).position(|w| w == b"\r\n").ok_or_else(none)?;
    let (line, rest) = request.split_at_checked(end).ok_or_else(none)?;
    let line = std::str::from_utf8(line).map_err(|_| none())?;
    let mut parts = line.splitn(3, ' ');
    let (Some(method), Some(path), Some(version)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(none());
    };
    let target = format!("{origin}{path}");
    let signed = sign_in.line(method, &target)?;
    let first = format!("{method} {target} {version}\r\n{signed}");
    let rest = rest.get(2..).unwrap_or_default();
    Ok([first.as_bytes(), rest].concat())
}

/// Sends `bytes` through the buffer of `to`.
fn send(to: &mut dyn Transport, mut bytes: &[u8], timeout: NextTimeout) -> Result<(), ureq::Error> {
    while !bytes.is_empty() {
        let out = to.buffers().output();
        let n = bytes.len().min(out.len());
        let (now, later) = bytes.split_at(n);
        match out.get_mut(..n) {
            Some(out) if n > 0 => out.copy_from_slice(now),
            _ => return Err(other("no room to send the request")),
        }
        to.transmit_output(n, timeout)?;
        bytes = later;
    }
    Ok(())
}

impl Forward {
    /// Sends the request again, signed as the proxy asks in `head`, whose text begins at `after` in the buffer.
    fn again(&mut self, head: &str, after: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        let how = self.sign_in.refused(head)?;
        self.rounds = self.rounds.saturating_add(1);
        if self.rounds > MAX_ROUNDS {
            return Err(asks_again(&self.proxy));
        }
        if self.request.is_empty() {
            return Err(other(format!(
                "the proxy {} asked for its sign-in after a request too long to be sent twice: try again",
                self.proxy.at()
            )));
        }
        match how {
            Again::Anywhere => self.inner = (self.dial)(timeout)?,
            Again::Here => {
                let mut left = goes_on(head, &self.proxy)?;
                self.inner.buffers().input_consume(after);
                while left > 0 {
                    let n = self.inner.buffers().input().len().min(left);
                    self.inner.buffers().input_consume(n);
                    left = left.saturating_sub(n);
                    if left > 0 && !self.inner.await_input(timeout)? {
                        return Err(other(format!(
                            "the proxy {} ended the connection its sign-in began on",
                            self.proxy.at()
                        )));
                    }
                }
            }
        }
        let request = absolute(&self.request, &self.origin, &mut self.sign_in)?;
        send(self.inner.as_mut(), &request, timeout)
    }
}

impl Transport for Forward {
    fn buffers(&mut self) -> &mut dyn Buffers {
        self.inner.buffers()
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        let part = self.inner.buffers().output().get(..amount).unwrap_or_default();
        if !self.started || !self.request.is_empty() {
            if self.request.len().saturating_add(part.len()) > MAX_AGAIN {
                self.request = Vec::new();
            } else {
                self.request.extend_from_slice(part);
            }
        }
        if self.started {
            return self.inner.transmit_output(amount, timeout);
        }
        self.started = true;
        let sent = absolute(part, &self.origin, &mut self.sign_in)?;
        send(self.inner.as_mut(), &sent, timeout)
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        loop {
            let more = self.inner.await_input(timeout)?;
            if self.heard {
                return Ok(more);
            }
            let input = self.inner.buffers().input();
            let end = input.windows(4).position(|w| w == b"\r\n\r\n");
            if status(input).is_some_and(|s| s != 407) || (more && end.is_none() && input.len() > MAX_HEAD) {
                self.heard = true;
                return Ok(more);
            }
            match end {
                // (whole or not, a 407 is not the server's answer)
                Some(end) if status(input) == Some(407) => {
                    let after = end.saturating_add(4);
                    let head = String::from_utf8_lossy(input.get(..after).unwrap_or_default()).into_owned();
                    self.again(&head, after, timeout)?;
                }
                _ if !more || end.is_some() => {
                    self.heard = true;
                    return Ok(more);
                }
                _ => {}
            }
        }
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
