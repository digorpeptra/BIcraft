//! The proxy set in Windows' or macOS's own settings (docs/dev/proxy.md, "The system's own setting"; G636), for the app
//! and the command line: a server's is its operator's. Linux has none that every desktop shares: its programs read the
//! variables ([`crate::proxy`]).
//!
//! Role: resolve connector
//!
//! - Windows: `ProxyEnable`, `ProxyServer`, `ProxyOverride` and `AutoConfigURL` of the user's Internet Settings. What the
//!   texts hold is in Microsoft's public page on `INTERNET_PROXY_INFO`
//!   (<https://learn.microsoft.com/en-us/windows/win32/api/wininet/ns-wininet-internet_proxy_info>): `host:port` for every
//!   address, or `http=…;https=…`; hosts to leave out with `*`, and `<local>` for the names without a dot.
//! - macOS: what `scutil --proxy` prints (its manual page), a list of `Key : value`.
//!
//! A configuration script (a PAC file) is JavaScript, which BIcraft does not run: [`script`] says that one is set, for the
//! error of a connection that fails.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::proxy::{Proxy, Settings};

/// How long what the system said is good for: a laptop goes from one network to another.
const FRESH: Duration = Duration::from_secs(30);

static FOLLOWED: AtomicBool = AtomicBool::new(false);

/// From now on, where neither BIcraft nor the variables name a proxy, the system's is used.
pub fn follow() {
    FOLLOWED.store(true, Ordering::Relaxed);
}

/// What the system's settings say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct System {
    /// The proxies, or why they cannot be read.
    pub named: Option<Result<Settings, String>>,
    /// An automatic configuration is set, and no address.
    pub script: bool,
}

/// What the system said last, and when.
static LAST: Mutex<Option<(Instant, Arc<System>)>> = Mutex::new(None);

/// What the system says now; nothing where it is not followed.
pub(crate) fn current() -> Arc<System> {
    if !FOLLOWED.load(Ordering::Relaxed) {
        return Arc::default();
    }
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, said)) = last.as_ref().filter(|(at, _)| at.elapsed() < FRESH) {
        return Arc::clone(said);
    }
    let said = Arc::new(read());
    *last = Some((Instant::now(), Arc::clone(&said)));
    said
}

/// What to add to the error of a connection made without a proxy, when the system has a configuration script.
pub fn script() -> Option<&'static str> {
    current().script.then_some(
        "this computer's network settings name an automatic configuration script, which BIcraft does not run: \
         if your network needs a proxy, type its address in File > Options > Network, or in BICRAFT_PROXY",
    )
}

#[cfg(windows)]
fn read() -> System {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    // the user's, else the machine's (where an administrator set one for everybody)
    for root in [windows_registry::CURRENT_USER, windows_registry::LOCAL_MACHINE] {
        let Ok(key) = root.open(KEY) else { continue };
        let text = |name: &str| key.get_string(name).unwrap_or_default();
        let on = key.get_u32("ProxyEnable").is_ok_and(|v| v != 0);
        let said = windows(
            on,
            &text("ProxyServer"),
            &text("ProxyOverride"),
            &text("AutoConfigURL"),
        );
        if said != System::default() {
            return said;
        }
    }
    System::default()
}

#[cfg(target_os = "macos")]
fn read() -> System {
    let said = std::process::Command::new("/usr/sbin/scutil")
        .arg("--proxy")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    said.map_or_else(
        |_| System::default(),
        |o| macos(&String::from_utf8_lossy(&o.stdout)),
    )
}

#[cfg(not(any(windows, target_os = "macos")))]
fn read() -> System {
    System::default()
}

const WINDOWS: &str = "the proxy of Windows' settings";
const MACOS: &str = "the proxy of macOS's settings";

/// A proxy spoken to in HTTP at `at`, whose port is 80 when it has none.
fn http(at: &str, setting: &str) -> Result<Proxy, String> {
    let bare = at.split_once("://").map_or(at, |(_, rest)| rest);
    let has_port = bare
        .trim_end_matches('/')
        .rsplit_once(':')
        .is_some_and(|(_, p)| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let named = match has_port {
        true => at.to_string(),
        false => format!("{}:80", at.trim_end_matches(['/', ':'])),
    };
    Proxy::parse(&named, setting)
}

/// What Windows' four values say.
pub fn windows(on: bool, server: &str, leave_out: &str, script: &str) -> System {
    let (mut https, mut plain) = (None, None);
    let entries = server.split(|c: char| c == ';' || c.is_whitespace());
    for e in entries.filter(|e| on && !e.is_empty()) {
        match e.split_once('=') {
            None => {
                https.get_or_insert(e);
                plain.get_or_insert(e);
            }
            Some((s, at)) if s.eq_ignore_ascii_case("https") => https = Some(at),
            Some((s, at)) if s.eq_ignore_ascii_case("http") => plain = Some(at),
            // (`ftp`, and `socks`, whose version is 4 there: BIcraft does not speak it)
            Some(_) => {}
        }
    }
    let hosts: Vec<&str> = leave_out
        .split(|c: char| c == ';' || c.is_whitespace())
        .filter(|h| !h.is_empty())
        .collect();
    let simple = hosts.iter().any(|h| h.eq_ignore_ascii_case("<local>"));
    made(
        https.map(|at| http(at, WINDOWS)),
        plain.map(|at| http(at, WINDOWS)),
        &hosts,
        simple,
        !script.trim().is_empty(),
    )
}

/// What `scutil --proxy` printed says.
pub fn macos(text: &str) -> System {
    let line = |l: &'_ str| {
        let (k, v) = l.trim().split_once(" : ")?;
        Some((k.to_string(), v.trim().to_string()))
    };
    let all: Vec<(String, String)> = text.lines().take(10_000).filter_map(line).collect();
    let get = |k: &str| all.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let on = |k: &str| get(k) == Some("1");
    let at = |scheme: &str| {
        let host =
            get(&format!("{scheme}Proxy")).filter(|h| on(&format!("{scheme}Enable")) && !h.is_empty())?;
        let host = match host.contains(':') && !host.starts_with('[') {
            true => format!("[{host}]"),
            false => host.to_string(),
        };
        Some(match get(&format!("{scheme}Port")) {
            Some(port) => format!("{host}:{port}"),
            None => host,
        })
    };
    let socks = at("SOCKS").map(|at| format!("socks5h://{at}"));
    let of = |scheme: &str| match (at(scheme), &socks) {
        (Some(at), _) => Some(http(&at, MACOS)),
        (None, Some(at)) => Some(Proxy::parse(at, MACOS)),
        (None, None) => None,
    };
    // the numbered lines are those of the only list there is, `ExceptionsList`
    let hosts: Vec<&str> = all
        .iter()
        .filter(|(k, _)| k.bytes().all(|b| b.is_ascii_digit()))
        .map(|(_, v)| v.as_str())
        .collect();
    let script = on("ProxyAutoConfigEnable") || on("ProxyAutoDiscoveryEnable");
    made(
        of("HTTPS"),
        of("HTTP"),
        &hosts,
        on("ExcludeSimpleHostnames"),
        script,
    )
}

fn made(
    https: Option<Result<Proxy, String>>,
    http: Option<Result<Proxy, String>>,
    hosts: &[&str],
    simple: bool,
    script: bool,
) -> System {
    if https.is_none() && http.is_none() {
        return System { named: None, script };
    }
    let named = https
        .transpose()
        .and_then(|https| Ok(Settings::of_system(https, http.transpose()?, hosts, simple)));
    System {
        named: Some(named),
        script: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goes(s: &System, https: bool, host: &str) -> Option<String> {
        let named = s.named.as_ref()?.as_ref().unwrap();
        named.of(https, host).map(Proxy::address)
    }

    #[test]
    fn the_proxy_of_windows_settings() {
        let s = windows(
            true,
            "proxy.example:8080",
            "*.in.example;10.*;printer;<local>",
            "",
        );
        for https in [true, false] {
            assert_eq!(
                goes(&s, https, "www.example.org").as_deref(),
                Some("http://proxy.example:8080")
            );
        }
        for direct in ["a.in.example", "10.1.2.3", "printer", "intranet", "localhost"] {
            assert_eq!(goes(&s, true, direct), None, "{direct}");
        }
        for by_proxy in ["11.0.0.1", "in.example.org", "a.printer.org"] {
            assert!(goes(&s, true, by_proxy).is_some(), "{by_proxy}");
        }
        // one for each kind of address, without a port; SOCKS 4 is left out
        let s = windows(
            true,
            "http=plain.example;https=http://safe.example:3128 socks=old:1080",
            "",
            "",
        );
        assert_eq!(
            goes(&s, true, "intranet").as_deref(),
            Some("http://safe.example:3128")
        );
        assert_eq!(
            goes(&s, false, "a.example").as_deref(),
            Some("http://plain.example:80")
        );
        assert_eq!(windows(true, "socks=old:1080", "", ""), System::default());
        // off; a script alone
        assert_eq!(windows(false, "proxy.example:8080", "", ""), System::default());
        let script = windows(false, "proxy.example:8080", "", "http://in.example/proxy.pac");
        assert!(script.script && script.named.is_none());
        assert!(!windows(true, "p:1", "", "http://in.example/proxy.pac").script);
        let e = windows(true, "p:99999", "", "").named.unwrap().unwrap_err();
        assert!(e.starts_with(WINDOWS), "{e}");
    }

    #[test]
    fn the_proxy_of_macos_settings() {
        let text = "<dictionary> {\n  ExceptionsList : <array> {\n    0 : *.local\n    1 : 169.254/16\n  }\n  \
                    ExcludeSimpleHostnames : 1\n  FTPPassive : 1\n  HTTPEnable : 0\n  HTTPProxy : old.example\n  \
                    HTTPSEnable : 1\n  HTTPSPort : 8080\n  HTTPSProxy : proxy.example\n  SOCKSEnable : 1\n  \
                    SOCKSPort : 1081\n  SOCKSProxy : socks.example\n}\n";
        let s = macos(text);
        assert_eq!(
            goes(&s, true, "a.example").as_deref(),
            Some("http://proxy.example:8080")
        );
        assert_eq!(
            goes(&s, false, "a.example").as_deref(),
            Some("socks5h://socks.example:1081")
        );
        for direct in ["mac.local", "169.254.3.4", "intranet"] {
            assert_eq!(goes(&s, true, direct), None, "{direct}");
        }
        assert!(goes(&s, true, "169.253.3.4").is_some());
        let script =
            macos("  ProxyAutoConfigEnable : 1\n  ProxyAutoConfigURLString : http://in.example/p.pac\n");
        assert!(script.script && script.named.is_none());
        for nothing in ["", "<dictionary> {\n}\n", "HTTPSEnable : 1", " : : 1\n\u{0} : 1"] {
            assert_eq!(macos(nothing), System::default(), "{nothing}");
        }
    }
}
