//! The proxy a company's network sends its web requests through (docs/dev/proxy.md; G636): which one an
//! address goes to, and the sign-in on it. Databases' own protocols do not go through one
//! ([`not_for`]).
//!
//! Role: resolve connector
//!
//! One setting for the process, the first there is of:
//! - what [`set`] was given: `bicraft-cli serve --proxy`, or the choice the user saved in the app
//!   ([`load_with`]);
//! - [`PROXY`], with [`EXCEPT`], [`USER`] and [`PASSWORD`];
//! - the variables curl reads (<https://curl.se/docs/manpage.html>, "ENVIRONMENT" and `--noproxy`;
//!   <https://everything.curl.dev/usingcurl/proxies/env.html>): `https_proxy` or `http_proxy` by the
//!   address's scheme, else `all_proxy`, but for the hosts of `no_proxy`; lower case first, then upper case.
//!   curl leaves `HTTP_PROXY` in upper case out, since a web server hands a request's `Proxy:` header to
//!   a CGI program under that name: it is left out here only in such a program (`REQUEST_METHOD` is set);
//! - for the app and the command line, what Windows' or macOS's own settings name ([`crate::system_proxy`]).
//!
//! This machine's own addresses (`localhost`, loopback) never go to a proxy, where they would name the
//! proxy's machine. A setting that cannot be read is an error of every request, never passed over, and no
//! error, address or `Debug` holds the password.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, OnceLock, RwLock};

/// The address of the proxy for `http` and `https`; `none` for no proxy, whatever the other variables say.
pub const PROXY: &str = "BICRAFT_PROXY";
/// The hosts reached without [`PROXY`], written as in `NO_PROXY`.
pub const EXCEPT: &str = "BICRAFT_NO_PROXY";
/// The user name on the proxy, of whichever variable names it.
pub const USER: &str = "BICRAFT_PROXY_USER";
/// The password of [`USER`].
pub const PASSWORD: &str = "BICRAFT_PROXY_PASSWORD";
/// Longest list of hosts and most entries read.
const MAX_LIST: usize = 64 * 1024;
const MAX_ENTRIES: usize = 4096;

/// A user name and a password on a proxy.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub user: String,
    pub password: String,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Login")
    }
}

/// A proxy spoken to in SOCKS 5 (RFC 1928).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Socks {
    /// The proxy finds the names (`socks5h://`), or this machine does (`socks5://`), as curl writes it.
    pub finds_names: bool,
}

/// A proxy, spoken to in HTTP (RFC 9110, 9.3.6: `CONNECT`) unless it is a SOCKS one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proxy {
    /// Whether the connection to the proxy itself is TLS (`https://`).
    pub tls: bool,
    pub socks: Option<Socks>,
    /// Its host, an IPv6 address without brackets.
    pub host: String,
    pub port: u16,
    pub login: Option<Login>,
    /// The setting that names it, for messages.
    pub setting: String,
}

impl Proxy {
    /// A proxy written `[http://|https://|socks5://|socks5h://][user:password@]host[:port]`, percent-encoded as in a URL;
    /// the port is 1080 without one (443 for `https`), as curl's. The error never quotes the text.
    pub fn parse(text: &str, setting: &str) -> Result<Proxy, String> {
        let bad = |why: &str| {
            format!("{setting}: {why}; a proxy is written http://host:port (its user and password apart)")
        };
        let text = text.trim();
        let (scheme, rest) = text.split_once("://").unwrap_or(("http", text));
        let (tls, socks) = match scheme.to_ascii_lowercase().as_str() {
            "http" => (false, None),
            "https" => (true, None),
            "socks5" => (false, Some(Socks { finds_names: false })),
            "socks5h" => (false, Some(Socks { finds_names: true })),
            s if s.starts_with("socks") => {
                return Err(bad(
                    "of the SOCKS proxies, BIcraft speaks to version 5 (socks5:// or socks5h://)",
                ));
            }
            _ => return Err(bad("not an http, https or socks5 proxy")),
        };
        let rest = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let (login, at) = match rest.rsplit_once('@') {
            None => (None, rest),
            Some((who, at)) => {
                let (user, password) = who.split_once(':').unwrap_or((who, ""));
                let text = |s: &str| {
                    crate::encode::unpercent_strict(s)
                        .ok_or_else(|| bad("the user or password is not readable"))
                };
                (
                    Some(Login {
                        user: text(user)?,
                        password: text(password)?,
                    }),
                    at,
                )
            }
        };
        let (host, port) = if let Some(v6) = at.strip_prefix('[') {
            let (host, after) = v6
                .split_once(']')
                .ok_or_else(|| bad("the host is not readable"))?;
            host.parse::<Ipv6Addr>()
                .map_err(|_| bad("the host is not readable"))?;
            (
                host,
                after.strip_prefix(':').or((!after.is_empty()).then_some("?")),
            )
        } else {
            match at.split_once(':') {
                Some((h, p)) => (h, Some(p)),
                None => (at, None),
            }
        };
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':');
        if host.is_empty() || host.len() > 253 || !host.chars().all(plain) {
            return Err(bad("the host is not readable"));
        }
        let port = match port {
            None | Some("") if tls => 443,
            None | Some("") => 1080,
            Some(p) => p
                .parse::<u16>()
                .ok()
                .filter(|p| *p != 0)
                .ok_or_else(|| bad("the port is not a number from 1 to 65535"))?,
        };
        if let Some(l) = &login {
            check_login(l).map_err(bad)?;
        }
        Ok(Proxy {
            tls,
            socks,
            host: host.to_ascii_lowercase(),
            port,
            login,
            setting: setting.to_string(),
        })
    }

    /// `host:port`, as messages name it.
    pub fn at(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// Its address as [`Proxy::parse`] reads it, without the sign-in.
    pub fn address(&self) -> String {
        let scheme = match (self.socks, self.tls) {
            (Some(Socks { finds_names: true }), _) => "socks5h",
            (Some(_), _) => "socks5",
            (None, true) => "https",
            (None, false) => "http",
        };
        format!("{scheme}://{}", self.at())
    }
}

/// Basic authentication (RFC 7617, 2) has no way to send a colon in a user name or a control character.
pub fn check_login(l: &Login) -> Result<(), &'static str> {
    if l.user.is_empty() || l.user.contains(':') || l.user.len() > 1024 || l.password.len() > 1024 {
        return Err("the user name is empty, too long or has a colon, or the password is too long");
    }
    if l.user.chars().chain(l.password.chars()).any(char::is_control) {
        return Err("the user name or the password has a control character");
    }
    Ok(())
}

/// The sign-in that [`USER`] and [`PASSWORD`] hold.
pub fn login_from(get: &dyn Fn(&str) -> Option<String>) -> Result<Option<Login>, String> {
    let Some(user) = get(USER).filter(|u| !u.trim().is_empty()) else {
        return Ok(None);
    };
    let password = get(PASSWORD).unwrap_or_default();
    let l = Login { user, password };
    check_login(&l).map_err(|e| format!("{USER}: {e}"))?;
    Ok(Some(l))
}

/// An entry of a `NO_PROXY` list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Except {
    All,
    /// A host, and every host below it.
    Name(String),
    /// An address, or those that share its first bits.
    Net(IpAddr, u8),
    /// A host with `*` for any letters (the system's settings write `10.*`).
    Like(String),
    /// A name without a dot, as those of a company's own network.
    Simple,
}

/// The hosts of a `NO_PROXY` list, split at commas and spaces: a name stands for itself and what is below
/// it (a leading dot or `*.` changes nothing), an address for itself, `10.0.0.0/8` for the addresses it
/// holds, `*` for every host. An entry that is none of these matches nothing.
fn except(list: &str) -> Vec<Except> {
    let end = list
        .char_indices()
        .map(|(i, c)| i.saturating_add(c.len_utf8()))
        .take_while(|i| *i <= MAX_LIST)
        .last()
        .unwrap_or(0);
    let entry = |e: &str| {
        if e == "*" {
            return Except::All;
        }
        let bare = e.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = bare.parse::<IpAddr>() {
            return Except::Net(ip.to_canonical(), 128);
        }
        if let Some((net, bits)) = e.split_once('/')
            && let (Ok(ip), Ok(bits)) = (net.parse::<IpAddr>(), bits.parse::<u8>())
        {
            return Except::Net(ip, bits);
        }
        let name = e.strip_prefix('*').unwrap_or(e);
        Except::Name(name.trim_matches('.').to_ascii_lowercase())
    };
    list.get(..end)
        .unwrap_or_default()
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|e| !e.is_empty())
        .take(MAX_ENTRIES)
        .map(entry)
        .collect()
}

/// Whether `host` is `pattern`, whose `*` stand for any letters or none.
fn like(pattern: &str, host: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(mut rest) = host.strip_prefix(parts.next().unwrap_or_default()) else {
        return false;
    };
    let mut parts = parts.peekable();
    if parts.peek().is_none() {
        return rest.is_empty();
    }
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return rest.ends_with(part);
        }
        let Some(after) = rest
            .find(part)
            .and_then(|i| rest.get(i.saturating_add(part.len())..))
        else {
            return false;
        };
        rest = after;
    }
    true
}

/// An entry of the system's own list: as those of `NO_PROXY`, or with a `*` anywhere, a scheme or a port, or the first
/// numbers of a network alone (`169.254/16`).
fn system_entry(e: &str) -> Vec<Except> {
    let e = e.split_once("://").map_or(e, |(_, rest)| rest);
    let e = match e.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') && port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => e,
    };
    if let Some((net, bits)) = e.split_once('/')
        && !net.is_empty()
        && net.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        let missing = 3usize.saturating_sub(net.matches('.').count());
        return except(&format!("{net}{}/{bits}", ".0".repeat(missing)));
    }
    let inside = e.strip_prefix("*.").unwrap_or(e);
    match inside.contains('*') && e != "*" {
        true => vec![Except::Like(e.to_ascii_lowercase())],
        false => except(e),
    }
}

impl Except {
    fn holds(&self, host: &str, ip: Option<IpAddr>) -> bool {
        match (self, ip) {
            (Except::All, _) => true,
            (Except::Like(pattern), _) => like(pattern, host),
            (Except::Simple, _) => ip.is_none() && !host.contains('.'),
            (Except::Name(n), _) => {
                !n.is_empty()
                    && host
                        .strip_suffix(n.as_str())
                        .is_some_and(|before| before.is_empty() || before.ends_with('.'))
            }
            (Except::Net(IpAddr::V4(net), bits), Some(IpAddr::V4(ip))) => {
                let shift = 32u32.saturating_sub(u32::from(*bits));
                (net.to_bits() ^ ip.to_bits()).checked_shr(shift).unwrap_or(0) == 0
            }
            (Except::Net(IpAddr::V6(net), bits), Some(IpAddr::V6(ip))) => {
                let shift = 128u32.saturating_sub(u32::from(*bits));
                (net.to_bits() ^ ip.to_bits()).checked_shr(shift).unwrap_or(0) == 0
            }
            _ => false,
        }
    }
}

/// Which proxy each address goes to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    https: Option<Proxy>,
    http: Option<Proxy>,
    except: Vec<Except>,
    /// The list as it was written.
    list: String,
    /// A server's proxy finds the names by itself, and refuses the addresses the server's connectors keep
    /// off (docs/dev/proxy.md, "On a server"): its operator says so.
    pub resolves: bool,
}

impl Settings {
    /// `proxy` for every address but the hosts of `list` (as `NO_PROXY`); no proxy without one.
    pub fn new(proxy: Option<Proxy>, list: &str) -> Settings {
        Settings {
            https: proxy.clone(),
            http: proxy,
            except: except(list),
            list: list.to_string(),
            resolves: false,
        }
    }

    /// What the system's own settings say: `hosts` are reached without a proxy, and with `simple` the names without a dot.
    pub(crate) fn of_system(
        https: Option<Proxy>,
        http: Option<Proxy>,
        hosts: &[&str],
        simple: bool,
    ) -> Settings {
        let hosts = || hosts.iter().take(MAX_ENTRIES).filter(|h| !h.starts_with('<'));
        let mut left_out: Vec<Except> = hosts().flat_map(|h| system_entry(h)).collect();
        left_out.extend(simple.then_some(Except::Simple));
        Settings {
            https,
            http,
            except: left_out,
            list: hosts().copied().collect::<Vec<_>>().join(","),
            resolves: false,
        }
    }

    /// The proxy of the system's settings, with the sign-in and the hosts left out that the variables name.
    fn with_vars(mut self, vars: &Settings, login: Option<Login>) -> Settings {
        for p in [&mut self.https, &mut self.http].into_iter().flatten() {
            p.login.clone_from(&login);
        }
        self.except.extend(vars.except.iter().cloned());
        if !vars.list.is_empty() {
            self.list = [self.list.as_str(), &vars.list]
                .into_iter()
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(",");
        }
        self
    }

    /// The hosts reached without a proxy, as they were written.
    pub fn list(&self) -> &str {
        &self.list
    }

    /// What the variables `get` reads say (the module's own words).
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Settings, String> {
        let get = |n: &str| get(n).filter(|v| !v.trim().is_empty());
        let login = login_from(&get)?;
        let proxy = |text: String, setting: &str| -> Result<Proxy, String> {
            let mut p = Proxy::parse(&text, setting)?;
            if login.is_some() {
                p.login.clone_from(&login);
            }
            Ok(p)
        };
        if let Some(own) = get(PROXY) {
            let named = match own.trim().eq_ignore_ascii_case("none") {
                true => None,
                false => Some(proxy(own, PROXY)?),
            };
            return Ok(Settings::new(named, &get(EXCEPT).unwrap_or_default()));
        }
        let either = |lower: &str| {
            let upper = lower.to_ascii_uppercase();
            let cgi = upper == "HTTP_PROXY" && get("REQUEST_METHOD").is_some();
            get(lower)
                .map(|v| (v, lower.to_string()))
                .or_else(|| get(&upper).filter(|_| !cgi).map(|v| (v, upper)))
        };
        let scheme = |name: &str| {
            either(name)
                .or_else(|| either("all_proxy"))
                .map(|(v, name)| proxy(v, &name))
                .transpose()
        };
        let list = either("no_proxy").map(|(v, _)| v).unwrap_or_default();
        Ok(Settings {
            https: scheme("https_proxy")?,
            http: scheme("http_proxy")?,
            ..Settings::new(None, &list)
        })
    }

    /// The proxy a request to `host` goes to; `None` when it goes there by itself.
    pub fn of(&self, https: bool, host: &str) -> Option<&Proxy> {
        let proxy = if https { &self.https } else { &self.http }.as_ref()?;
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let ip = host.parse::<IpAddr>().ok().map(|ip| ip.to_canonical());
        let here = host == "localhost"
            || host.ends_with(".localhost")
            || ip.is_some_and(|ip| ip.is_loopback() || ip.is_unspecified());
        (!here && !self.except.iter().any(|e| e.holds(&host, ip))).then_some(proxy)
    }

    /// The proxies named, `https` first (one when both are the same).
    pub fn proxies(&self) -> Vec<&Proxy> {
        let mut out: Vec<&Proxy> = self.https.iter().chain(self.http.iter()).collect();
        out.dedup();
        out
    }
}

/// The setting of the process, over the variables.
static SET: RwLock<Option<Arc<Settings>>> = RwLock::new(None);
/// Reads the choice the user saved, once.
type Load = fn() -> Result<Option<Settings>, String>;
static LOAD: OnceLock<Load> = OnceLock::new();
static LOADED: OnceLock<Result<(), String>> = OnceLock::new();

/// From now on every request follows `settings`; the variables again with `None`.
pub fn set(settings: Option<Settings>) {
    // a choice made now is newer than the saved one
    let _ = LOADED.set(Ok(()));
    *SET.write().unwrap_or_else(|e| e.into_inner()) = settings.map(Arc::new);
}

/// Whether requests follow a setting of BIcraft's own rather than the variables.
pub fn is_set() -> bool {
    current().is_ok() && SET.read().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// `load` gives the choice the user saved, read when an address is first asked for (an app's start; a
/// server's setting is its operator's).
pub fn load_with(load: Load) {
    let _ = LOAD.set(load);
}

/// The setting requests follow now.
pub fn current() -> Result<Arc<Settings>, String> {
    if let Some(load) = LOAD.get() {
        LOADED
            .get_or_init(|| {
                if let Some(saved) = load()? {
                    *SET.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(saved));
                }
                Ok(())
            })
            .clone()?;
    }
    if let Some(s) = SET.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return Ok(Arc::clone(s));
    }
    let var = |n: &str| crate::var(n).ok();
    let named = Settings::from_vars(var)?;
    // (`none` is a choice)
    if !named.proxies().is_empty() || var(PROXY).is_some_and(|v| !v.trim().is_empty()) {
        return Ok(Arc::new(named));
    }
    match &crate::system_proxy::current().named {
        None => Ok(Arc::new(named)),
        Some(system) => Ok(Arc::new(system.clone()?.with_vars(&named, login_from(&var)?))),
    }
}

/// What to add to the failure of a connection a proxy does not carry (a database's own protocol) to
/// `host`; empty when no proxy is named for it.
pub fn not_for(host: &str) -> String {
    match current() {
        Ok(s) => s.of(true, host).map_or_else(String::new, |p| {
            format!(
                "; the proxy {} ({}) carries web requests only, not a database's own protocol: this server \
                 has to be reached directly, over the company's network or its VPN",
                p.at(),
                p.setting
            )
        }),
        Err(_) => String::new(),
    }
}

/// Whether `ip` is written in `host` (`[::1]`, `127.0.0.1`).
pub fn literal(host: &str) -> Option<IpAddr> {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    bare.parse::<Ipv4Addr>()
        .map(IpAddr::V4)
        .or_else(|_| bare.parse::<Ipv6Addr>().map(IpAddr::V6))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(v: &[(&str, &str)]) -> Result<Settings, String> {
        Settings::from_vars(|n| v.iter().find(|(k, _)| *k == n).map(|(_, v)| (*v).to_string()))
    }

    fn goes(s: &Settings, https: bool, host: &str) -> Option<String> {
        s.of(https, host).map(Proxy::at)
    }

    #[test]
    fn the_variables_curl_reads() {
        let s = vars(&[
            ("https_proxy", "http://secure:3128"),
            ("HTTPS_PROXY", "http://upper:1"),
            ("ALL_PROXY", "rest"),
        ])
        .unwrap();
        assert_eq!(goes(&s, true, "a.example").as_deref(), Some("secure:3128"));
        assert_eq!(goes(&s, false, "a.example").as_deref(), Some("rest:1080"));
        let s = vars(&[("HTTP_PROXY", "http://plain:80")]).unwrap();
        assert_eq!(goes(&s, false, "a.example").as_deref(), Some("plain:80"));
        assert_eq!(goes(&s, true, "a.example"), None);
        // a CGI program's HTTP_PROXY is a header of the request
        let s = vars(&[("HTTP_PROXY", "http://plain:80"), ("REQUEST_METHOD", "GET")]).unwrap();
        assert_eq!(goes(&s, false, "a.example"), None);
        // an empty variable is one that is not there
        assert_eq!(vars(&[("https_proxy", " ")]).unwrap(), Settings::default());
    }

    #[test]
    fn bicrafts_own_setting_wins() {
        let env = ("HTTPS_PROXY", "http://env:1");
        let s = vars(&[env, (PROXY, "own:2"), (EXCEPT, "in.example"), ("NO_PROXY", "*")]).unwrap();
        assert_eq!(goes(&s, true, "a.example").as_deref(), Some("own:2"));
        assert_eq!(goes(&s, false, "a.example").as_deref(), Some("own:2"));
        assert_eq!(goes(&s, true, "db.in.example"), None);
        assert_eq!(
            goes(&vars(&[env, (PROXY, "None")]).unwrap(), true, "a.example"),
            None
        );
    }

    #[test]
    fn no_proxy_names_hosts_domains_and_networks() {
        let list =
            "in.example, .dot.example,*.star.example 10.0.0.0/8,192.0.2.7,2001:db8::/32,[fd00::1],x/y,/";
        let s = Settings::new(Some(Proxy::parse("p:1", "t").unwrap()), list);
        for direct in [
            "in.example",
            "IN.example.",
            "a.b.in.example",
            "dot.example",
            "a.dot.example",
            "a.star.example",
            "10.200.3.4",
            "[::ffff:10.0.0.1]",
            "192.0.2.7",
            "[2001:db8::9]",
            "fd00::1",
            // this machine, whatever the list
            "localhost",
            "app.localhost",
            "127.0.0.9",
            "[::1]",
            "0.0.0.0",
        ] {
            assert_eq!(goes(&s, true, direct), None, "{direct}");
        }
        for by_proxy in [
            "notin.example",
            "in.example.org",
            "11.0.0.1",
            "192.0.2.70",
            "2001:db9::1",
            "fd00::2",
            "169.254.169.254",
        ] {
            assert!(goes(&s, true, by_proxy).is_some(), "{by_proxy}");
        }
        let all = Settings::new(Some(Proxy::parse("p:1", "t").unwrap()), " * ");
        assert_eq!(goes(&all, true, "a.example"), None);
        let bits = Settings::new(Some(Proxy::parse("p:1", "t").unwrap()), "10.0.0.0/0,10.1.2.3/255");
        assert_eq!(goes(&bits, true, "192.0.2.1"), None);
    }

    #[test]
    fn a_proxys_address() {
        let p = Proxy::parse("https://j%40corp:p%3Aw%25@Proxy.Example/", "t").unwrap();
        assert!(p.tls);
        assert_eq!((p.at().as_str(), p.port), ("proxy.example:443", 443));
        let l = p.login.clone().unwrap();
        assert_eq!((l.user.as_str(), l.password.as_str()), ("j@corp", "p:w%"));
        assert_eq!(p.address(), "https://proxy.example:443");
        assert_eq!(
            Proxy::parse("[2001:db8::1]:8080", "t").unwrap().at(),
            "[2001:db8::1]:8080"
        );
        for kept in ["socks5://h:1080", "socks5h://h:9", "http://h:3128"] {
            assert_eq!(Proxy::parse(kept, "t").unwrap().address(), kept);
        }
    }

    #[test]
    fn a_setting_that_cannot_be_read_is_an_error_without_the_password() {
        for bad in [
            "socks4://u:hunter2@h:1080",
            "ftp://u:hunter2@h",
            "http://u:hunter2@",
            "http://u:hunter2@h:0",
            "http://u:hunter2@h:99999",
            "http://u:hunter2%zz@h:1",
            "http://u:hunter2%0d%0a@h:1",
            "http://:hunter2@h:1",
            "http://u:hunter2@[::1:3128",
            "http://u:hunter2@[::1]x",
            "http://u:hunter2@h h:1",
        ] {
            let e = vars(&[("https_proxy", bad)]).unwrap_err();
            assert!(
                e.starts_with("https_proxy: ") && !e.contains("hunter2"),
                "{bad}: {e}"
            );
        }
        let s = vars(&[(PROXY, "h:1"), (USER, "u"), (PASSWORD, "hunter2")]).unwrap();
        assert_eq!(s.proxies()[0].login.as_ref().unwrap().password, "hunter2");
        assert!(!format!("{s:?}").contains("hunter2"));
    }
}
