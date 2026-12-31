//! Where the connectors of a server may connect: not to the machine that serves, nor to its link,
//! whatever name, redirect or protocol leads there (docs/server/server-mode.md, "Where the connectors
//! connect"). An editor's query connects from the server: from there its other ports, a sidecar, an
//! auth proxy's back door and the cloud's metadata service would answer it as they answer the
//! server.
//!
//! The rule is the process's ([`keep_off_this_machine`], a server's start): a session reaches it
//! from any thread, and the desktop app and the command line, whose queries are their own user's,
//! never set it. It is checked on the addresses a name resolved to, and only those are connected
//! to, so a name cannot answer twice. Every connection of a connector goes through [`open`]: the
//! wire protocols by [`crate::wire::tcp`], HTTP by [`http_agent`] (feature `http`). A proxy would look a
//! name up by itself: it is asked for an address the rule allows, not for the name (docs/dev/proxy.md, "On a
//! server").
//!
//! Role: check connector (server)

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::RwLock;

/// The addresses on this machine the operator allows, once the rule is set.
static RULE: RwLock<Option<Vec<SocketAddr>>> = RwLock::new(None);

/// The clouds' metadata services outside the link-local ranges, which hand the machine's
/// credentials to whoever asks from it. Public pages, read 2026-12-23: Amazon EC2 User Guide,
/// "Access instance metadata" (IPv6 endpoint); Compute Engine, "View and query VM metadata"
/// (IPv6-only instances); Microsoft Learn, "What is IP address 168.63.129.16"; Alibaba Cloud ECS,
/// "Instance metadata".
const METADATA: [IpAddr; 4] = [
    IpAddr::V6(Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254)),
    IpAddr::V6(Ipv6Addr::new(0xfd20, 0xce, 0, 0, 0, 0, 0, 0x254)),
    IpAddr::V4(Ipv4Addr::new(168, 63, 129, 16)),
    IpAddr::V4(Ipv4Addr::new(100, 100, 100, 200)),
];

/// From now on no connector of this process connects to the machine itself or its link, but to
/// `allowed` (added to the addresses allowed before).
pub fn keep_off_this_machine(allowed: &[SocketAddr]) {
    let mut rule = RULE.write().unwrap_or_else(|e| e.into_inner());
    let list = rule.get_or_insert_default();
    list.extend(allowed.iter().map(canonical));
    list.sort_unstable();
    list.dedup();
}

/// Whether the rule is set.
#[cfg(feature = "http")]
fn ruled() -> bool {
    RULE.read().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// The addresses of `found` (what `host` resolved to) a connector may connect to; the refusal when
/// the rule leaves none of them.
pub fn open(host: &str, found: &[SocketAddr]) -> Result<Vec<SocketAddr>, String> {
    let rule = RULE.read().unwrap_or_else(|e| e.into_inner());
    let Some(allowed) = rule.as_ref() else {
        return Ok(found.to_vec());
    };
    let open: Vec<SocketAddr> = found
        .iter()
        .filter(|a| allowed.contains(&canonical(a)) || !near(a.ip()))
        .copied()
        .collect();
    if open.is_empty() && !found.is_empty() {
        return Err(format!(
            "`{host}` is the machine this server runs on, its link or its cloud's metadata service: a \
             server's connectors do not connect there (its operator allows an address with \
             --connect-near IP:PORT)"
        ));
    }
    Ok(open)
}

fn canonical(a: &SocketAddr) -> SocketAddr {
    SocketAddr::new(canonical_ip(a.ip()), a.port())
}

/// `ip` as the address a connection to it reaches: an IPv4 address written in IPv6, mapped
/// (`::ffff:0:0/96`) or for a NAT64 gateway (`64:ff9b::/96`, RFC 6052, and a /96 of
/// `64:ff9b:1::/48`, which RFC 8215 gives to a network's own gateways), is that IPv4 address.
fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => match v6.segments() {
            [0x64, 0xff9b, 0, 0, 0, 0, hi, lo] | [0x64, 0xff9b, 1, _, _, _, hi, lo] => {
                IpAddr::V4(Ipv4Addr::from_bits((u32::from(hi) << 16) | u32::from(lo)))
            }
            _ => IpAddr::V6(v6),
        },
        v4 => v4,
    }
}

/// Whether `ip` is this machine, its link or a metadata service.
fn near(ip: IpAddr) -> bool {
    let ip = canonical_ip(ip);
    let special = match ip {
        // 0.0.0.0/8 is "this host" (RFC 1122, 3.2.1.3)
        IpAddr::V4(v4) => v4.is_loopback() || v4.octets()[0] == 0 || v4.is_link_local() || v4.is_broadcast(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified() || v6.is_unicast_link_local(),
    };
    special || ip.is_multicast() || METADATA.contains(&ip) || own(ip)
}

/// Whether `ip` is an address of one of this machine's interfaces: the source the system would
/// connect to it from is then the address itself (a UDP socket's `connect` sends nothing).
fn own(ip: IpAddr) -> bool {
    let any: IpAddr = match ip {
        IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    UdpSocket::bind((any, 0))
        .and_then(|s| s.connect((ip, 9)).and_then(|()| s.local_addr()))
        .is_ok_and(|from| from.ip() == ip)
}

/// The name of a cloud's metadata service, which a proxy in the same cloud would find: "View and query VM
/// metadata" (Compute Engine).
#[cfg(feature = "http")]
const METADATA_NAME: &str = "metadata.google.internal";

/// The IPv4 address `host` is when written as numbers, as the C libraries read them: one to four, in
/// decimal, octal (`0…`) or hexadecimal (`0x…`), the last one filling the bytes that are left. A system
/// that does not read them finds no such name, and a proxy on another may.
#[cfg(feature = "http")]
fn in_numbers(host: &str) -> Option<Ipv4Addr> {
    let number = |s: &str| match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some("") => Some(0),
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None if s.len() > 1 && s.starts_with('0') => u32::from_str_radix(s, 8).ok(),
        None => s.parse().ok(),
    };
    let parts = host.split('.').map(number).collect::<Option<Vec<u32>>>()?;
    let (last, first) = parts.split_last()?;
    let left = 32u32.checked_sub(u32::try_from(first.len()).ok()?.checked_mul(8)?)?;
    if left == 0 || last.checked_shr(left).is_some_and(|over| over != 0) {
        return None;
    }
    let mut ip = *last;
    for (n, shift) in first.iter().zip([24, 16, 8]) {
        ip |= u32::from(u8::try_from(*n).ok()?) << shift;
    }
    Some(Ipv4Addr::from_bits(ip))
}

/// The addresses a proxy is asked for in the place of `host`, under the rule: those of `found` it allows;
/// none, so the proxy finds the name by itself, without a rule or when the operator says the proxy keeps to
/// it (`resolves`), and then no address of the name may be one the rule refuses.
#[cfg(feature = "http")]
fn by_proxy(
    (host, port): (&str, u16),
    found: Option<&[SocketAddr]>,
    resolves: bool,
) -> Result<Vec<SocketAddr>, String> {
    let name = host.trim_end_matches('.');
    if resolves && let Some(ip) = in_numbers(name) {
        open(host, &[SocketAddr::new(ip.into(), port)])?;
    }
    let allowed = match found {
        _ if resolves && name.eq_ignore_ascii_case(METADATA_NAME) => {
            return Err(format!(
                "`{host}` is a cloud's metadata service: a server's connectors do not connect there"
            ));
        }
        Some(found) => open(host, found)?,
        None if resolves => return Ok(Vec::new()),
        None => {
            return Err(format!(
                "this server finds no address for `{host}`, so it cannot check where its proxy would connect: \
                 its operator lets a proxy that refuses the machine's own network by itself find the names, \
                 with --proxy-resolves"
            ));
        }
    };
    if !resolves {
        return Ok(allowed);
    }
    let near: Vec<SocketAddr> = found
        .unwrap_or_default()
        .iter()
        .filter(|a| !allowed.contains(a))
        .copied()
        .collect();
    open(host, &near).map(|_| Vec::new())
}

/// The HTTP client of a connector: [`ureq`] with `config`, whose names resolve under the rule, which
/// trusts the organization's own authorities ([`bicraft_env::authority`]) and goes through the network's
/// proxy ([`bicraft_env::proxy`]). A connector never makes a bare agent (a test below reads their sources
/// for one).
#[cfg(feature = "http")]
pub fn http_agent(config: ureq::config::Config) -> ureq::Agent {
    use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
    use ureq::unversioned::transport::NextTimeout;

    #[derive(Debug, Default)]
    struct Guarded(bicraft_env::authority::Lookup);

    impl Resolver for Guarded {
        fn resolve(
            &self,
            uri: &ureq::http::Uri,
            config: &ureq::config::Config,
            timeout: NextTimeout,
        ) -> Result<ResolvedSocketAddrs, ureq::Error> {
            let refused = |why: String| ureq::Error::Other(why.into());
            let timeout = bicraft_env::authority::in_time(timeout)?;
            let host = uri.host().unwrap_or_default();
            let port = match (uri.port_u16(), uri.scheme_str()) {
                (Some(port), _) => port,
                (None, Some("https")) => 443,
                (None, _) => 80,
            };
            let set = bicraft_env::proxy::current().map_err(refused)?;
            let mut out = self.empty();
            let open = if set.of(uri.scheme_str() == Some("https"), host).is_none() {
                open(host, &self.0.resolve(uri, config, timeout)?)
            } else if !ruled() {
                return Ok(out);
            } else {
                match self.0.resolve(uri, config, timeout) {
                    Ok(found) => by_proxy((host, port), Some(&found), set.resolves),
                    Err(e @ ureq::Error::Timeout(_)) if !set.resolves => return Err(e),
                    Err(_) => by_proxy((host, port), None, set.resolves),
                }
            };
            // no more than were found, which the list holds
            for a in open.map_err(refused)? {
                out.push(a);
            }
            Ok(out)
        }
    }

    bicraft_env::authority::agent_with(config, Guarded::default(), in_time::InTime)
}

/// Requests that end with the time a server gives a command, whatever the connector's own
/// timeouts are.
#[cfg(feature = "http")]
mod in_time {
    use bicraft_env::authority::in_time;
    use ureq::unversioned::transport::{Buffers, ConnectionDetails, Connector, NextTimeout, Transport};

    #[derive(Debug)]
    pub(super) struct InTime;

    impl<In: Transport> Connector<In> for InTime {
        type Out = Bounded<In>;

        fn connect(
            &self,
            _: &ConnectionDetails,
            chained: Option<In>,
        ) -> Result<Option<Self::Out>, ureq::Error> {
            Ok(chained.map(Bounded))
        }
    }

    #[derive(Debug)]
    pub(super) struct Bounded<T>(T);

    impl<T: Transport> Transport for Bounded<T> {
        fn buffers(&mut self) -> &mut dyn Buffers {
            self.0.buffers()
        }

        fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
            self.0.transmit_output(amount, in_time(timeout)?)
        }

        fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
            self.0.await_input(in_time(timeout)?)
        }

        fn is_open(&mut self) -> bool {
            self.0.is_open()
        }

        fn is_tls(&self) -> bool {
            self.0.is_tls()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_is_the_machine_its_link_and_the_metadata_services() {
        for ip in [
            "127.0.0.1",
            "127.8.9.10",
            "0.0.0.0",
            "0.1.2.3",
            "169.254.169.254",
            "::1",
            "::",
            "fe80::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::7f00:1",
            "64:ff9b::a9fe:a9fe",
            "64:ff9b:1::a9fe:a9fe",
            "64:ff9b:1:fffe::7f00:1",
            "fd00:ec2::254",
            "fd20:ce::254",
            "168.63.129.16",
            "::ffff:100.100.100.200",
        ] {
            assert!(near(ip.parse().unwrap()), "{ip}");
        }
        // a company's own network is where its databases are
        for ip in [
            "192.0.2.7",
            "198.51.100.20",
            "2001:db8::7",
            "fd12:3456::7",
            "64:ff9b::c000:207",
        ] {
            assert!(!near(ip.parse().unwrap()), "{ip}");
        }
    }

    /// Windows finds no name in the numbers of an address, which a proxy on another system may read.
    #[cfg(feature = "http")]
    #[test]
    fn an_address_written_as_numbers_is_read_whatever_the_system_finds() {
        let near: Ipv4Addr = "169.254.169.254".parse().unwrap();
        for host in [
            "2852039166",
            "0xA9FEA9FE",
            "0251.0376.0251.0376",
            "169.16689662",
            "169.254.43518",
        ] {
            assert_eq!(in_numbers(host), Some(near), "{host}");
        }
        assert_eq!(in_numbers("127.1"), Some(Ipv4Addr::LOCALHOST));
        for host in [
            "",
            "1.2.3.4.5",
            "4294967296",
            "1.2.3.256",
            "256.1",
            "08.1",
            "data.example.test",
            "10.example",
        ] {
            assert_eq!(in_numbers(host), None, "{host}");
        }
    }

    /// A server that opens a connection and never says anything of TLS held a command for the connector's
    /// own time to connect, whatever time the command had.
    #[cfg(feature = "http")]
    #[test]
    fn a_silent_tls_handshake_ends_with_the_commands_time() {
        use std::time::{Duration, Instant};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/", server.local_addr().unwrap());
        let own = Duration::from_secs(20);
        let agent = http_agent(ureq::Agent::config_builder().timeout_connect(Some(own)).build());
        let start = Instant::now();
        let _until = bicraft_env::deadline::set(start.checked_add(Duration::from_millis(200)));
        assert!(agent.get(&url).call().is_err());
        assert!(start.elapsed() < own / 2, "{:?}", start.elapsed());
        // past it, nothing is asked of a server any more
        server.set_nonblocking(true).unwrap();
        while server.accept().is_ok() {}
        assert!(agent.get(&url).call().is_err());
        assert!(server.accept().is_err(), "a connection was opened");
    }

    /// The same of the wire protocols.
    #[test]
    fn no_connection_is_opened_once_the_commands_time_is_over() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let own = std::time::Duration::from_secs(20);
        assert!(crate::wire::tcp("Test", "127.0.0.1", port, own).is_ok());
        server.set_nonblocking(true).unwrap();
        while server.accept().is_ok() {}
        let _until = bicraft_env::deadline::set(Some(std::time::Instant::now()));
        let refused = crate::wire::tcp("Test", "127.0.0.1", port, own).unwrap_err();
        assert!(
            refused.to_string().contains("the time this server gives"),
            "{refused}"
        );
        assert!(server.accept().is_err(), "a connection was opened");
    }

    /// The shipped code of the `.rs` files under `dir`, without whitespace nor its test modules.
    fn sources(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            if name.contains("test") || name.contains("fake") {
                continue;
            }
            if p.is_dir() {
                sources(&p, out);
            } else if name.ends_with(".rs") {
                let text = std::fs::read_to_string(&p).unwrap();
                let shipped = text.split("#[cfg(test)]").next().unwrap_or_default();
                let code: String = shipped
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("//"))
                    .flat_map(str::split_whitespace)
                    .collect();
                out.push((p.to_string_lossy().replace('\\', "/"), code));
            }
        }
    }

    /// A connector that dials by itself would go where the rule forbids: every crate that takes part
    /// in a query (it uses this one) connects through this module.
    #[test]
    fn every_connector_connects_under_the_rule() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut files = Vec::new();
        for e in std::fs::read_dir(&crates).unwrap() {
            let dir = e.unwrap().path();
            let uses =
                std::fs::read_to_string(dir.join("Cargo.toml")).is_ok_and(|t| t.contains("bicraft-data"));
            let src = dir.join("src");
            // (the engine's integration tests are a package without one)
            if uses && src.is_dir() {
                sources(&src, &mut files);
            }
        }
        let mut agents = 0usize;
        for (path, code) in &files {
            let (all, held) = (
                code.matches("config_builder()").count(),
                code.matches("reach::http_agent(ureq::Agent::config_builder()")
                    .count(),
            );
            assert_eq!(all, held, "{path}: an HTTP client made without reach::http_agent");
            agents += held;
            for bare in [
                "Agent::new",
                ".new_agent(",
                "ureq::get(",
                "ureq::post(",
                "config::Config::builder(",
            ] {
                assert!(!code.contains(bare), "{path}: {bare} connects outside the rule");
            }
            let dials = code.contains("TcpStream::connect") || code.contains("UdpSocket::");
            if dials && !path.ends_with("data/src/reach.rs") {
                assert!(
                    code.contains("reach::open("),
                    "{path}: a socket connected outside the rule"
                );
            }
        }
        assert!(agents > 0, "the connectors' sources were not found");
    }

    #[test]
    fn an_interfaces_address_is_the_machine() {
        // the address this machine reaches others from, when it has a route
        let from =
            UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("192.0.2.1:9").and_then(|()| s.local_addr()));
        if let Ok(a) = from {
            assert!(near(a.ip()), "{a}");
        }
    }
}
