//! The sign-in on a proxy (docs/dev/proxy.md, "The sign-in"): Basic (RFC 7617) is sent at once; a proxy that
//! answers 407 and wants another kind is answered by Digest (RFC 7616) or NTLM ([MS-NLMP], over HTTP as
//! [MS-NTHT] frames it), with the same user name and password.
//!
//! Role: authenticate connector
//!
//! Digest and NTLM never send the password. What a proxy wants is remembered, so that it is asked for once
//! per process and the next requests go through at the first try.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, MutexGuard};

use aws_lc_rs::digest;
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use winauth::NextBytes as _;

use super::route::other;
use crate::proxy::{Login, PASSWORD, Proxy, USER};

/// Most proxies whose kind of sign-in is remembered.
const MAX_KNOWN: usize = 64;
/// Most challenges and parameters read of one answer.
const MAX_CHALLENGES: usize = 16;
const MAX_PARAMS: usize = 32;

/// A kind of sign-in a proxy offers, with its parameters.
#[derive(Debug, Default)]
struct Offer {
    scheme: String,
    /// What follows the scheme when it is one word (NTLM's token).
    token: String,
    params: Vec<(String, String)>,
}

impl Offer {
    fn param(&self, name: &str) -> Option<&str> {
        let found = self.params.iter().find(|(n, _)| n.eq_ignore_ascii_case(name));
        found.map(|(_, v)| v.as_str())
    }
}

/// The offers of the `Proxy-Authenticate` lines of `head` (RFC 9110, 11.6.1): several to a line, or a line
/// for each.
fn offers(head: &str) -> Vec<Offer> {
    let lines = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("proxy-authenticate"));
    offers_of(lines.map(|(_, line)| line))
}

/// The offers of the values of `Proxy-Authenticate` or `WWW-Authenticate` headers.
fn offers_of<'a>(values: impl Iterator<Item = &'a str>) -> Vec<Offer> {
    let mut out: Vec<Offer> = Vec::new();
    for line in values {
        for item in items(line) {
            let (first, rest) = item.split_once([' ', '\t']).unwrap_or((item.as_str(), ""));
            let body = if first.contains('=') || rest.trim_start().starts_with('=') {
                item.as_str()
            } else {
                if out.len() >= MAX_CHALLENGES || !first.starts_with(|c: char| c.is_ascii_alphanumeric()) {
                    return out;
                }
                out.push(Offer {
                    scheme: first.to_string(),
                    ..Offer::default()
                });
                rest.trim()
            };
            let Some(offer) = out.last_mut() else { continue };
            match body.split_once('=') {
                // (an NTLM token ends in one `=` or two)
                Some((name, value)) if !value.trim_matches('=').is_empty() => {
                    if offer.params.len() < MAX_PARAMS {
                        let name = name.trim().to_string();
                        offer.params.push((name, unquoted(value.trim())));
                    }
                }
                _ => offer.token = body.to_string(),
            }
        }
    }
    out
}

/// The parts of a list split at its commas, but for those in quotes.
fn items(line: &str) -> Vec<String> {
    let (mut out, mut item) = (Vec::new(), String::new());
    let (mut quoted, mut escaped) = (false, false);
    for c in line.chars() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ',' if !quoted => {
                out.push(std::mem::take(&mut item));
                continue;
            }
            _ => {}
        }
        item.push(c);
    }
    out.push(item);
    out.iter()
        .map(|i| i.trim().to_string())
        .filter(|i| !i.is_empty())
        .collect()
}

fn unquoted(v: &str) -> String {
    let Some(v) = v.strip_prefix('"').map(|v| v.strip_suffix('"').unwrap_or(v)) else {
        return v.to_string();
    };
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        out.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    out
}

fn quoted(v: &str) -> String {
    v.replace('\\', "\\\\").replace('"', "\\\"")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hash {
    Md5,
    Sha256,
    Sha512_256,
}

impl Hash {
    fn hex(self, text: &str) -> String {
        let of = |a: &'static digest::Algorithm| {
            digest::digest(a, text.as_bytes())
                .as_ref()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        };
        match self {
            Hash::Md5 => format!("{:x}", md5::compute(text)),
            Hash::Sha256 => of(&digest::SHA256),
            Hash::Sha512_256 => of(&digest::SHA512_256),
        }
    }
}

/// A Digest challenge, and how many times its nonce was used.
#[derive(Debug, Clone)]
struct Challenge {
    realm: String,
    nonce: String,
    opaque: Option<String>,
    /// As the proxy wrote it.
    algorithm: Option<String>,
    hash: Hash,
    session: bool,
    /// `qop=auth`; without it, the older form of RFC 2069.
    auth: bool,
    count: u32,
}

impl Challenge {
    /// `None` for an algorithm or a protection BIcraft does not have.
    fn of(o: &Offer) -> Option<Challenge> {
        let algorithm = o.param("algorithm").map(str::to_string);
        let name = algorithm.as_deref().unwrap_or("MD5").to_ascii_uppercase();
        let (name, session) = match name.strip_suffix("-SESS") {
            Some(n) => (n, true),
            None => (name.as_str(), false),
        };
        let hash = match name {
            "MD5" => Hash::Md5,
            "SHA-256" => Hash::Sha256,
            "SHA-512-256" => Hash::Sha512_256,
            _ => return None,
        };
        let auth = match o.param("qop") {
            None => false,
            Some(q) => {
                let mut kinds = q.split(',').map(str::trim);
                kinds.any(|k| k.eq_ignore_ascii_case("auth")).then_some(true)?
            }
        };
        Some(Challenge {
            realm: o.param("realm").unwrap_or_default().to_string(),
            nonce: o.param("nonce")?.to_string(),
            opaque: o.param("opaque").map(str::to_string),
            algorithm,
            hash,
            session,
            auth,
            count: 0,
        })
    }

    /// The value of `Proxy-Authorization` (RFC 7616, 3.4), with a number nobody guesses in `own`.
    fn answer(&mut self, l: &Login, method: &str, target: &str, own: &str) -> String {
        self.count = self.count.saturating_add(1);
        let (h, nonce) = (self.hash, &self.nonce);
        let count = format!("{:08x}", self.count);
        let mut who = h.hex(&format!("{}:{}:{}", l.user, self.realm, l.password));
        if self.session {
            who = h.hex(&format!("{who}:{nonce}:{own}"));
        }
        let what = h.hex(&format!("{method}:{target}"));
        let response = match self.auth {
            true => h.hex(&format!("{who}:{nonce}:{count}:{own}:auth:{what}")),
            false => h.hex(&format!("{who}:{nonce}:{what}")),
        };
        let mut out = format!(
            "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\", response=\"{response}\"",
            quoted(&l.user),
            quoted(&self.realm),
            quoted(nonce),
            quoted(target)
        );
        if let Some(a) = &self.algorithm {
            out.push_str(&format!(", algorithm={a}"));
        }
        if self.auth {
            out.push_str(&format!(", qop=auth, nc={count}"));
        }
        if self.auth || self.session {
            out.push_str(&format!(", cnonce=\"{own}\""));
        }
        if let Some(o) = &self.opaque {
            out.push_str(&format!(", opaque=\"{}\"", quoted(o)));
        }
        out
    }
}

/// What a proxy is known to want.
#[derive(Debug, Clone)]
enum Known {
    Digest(Challenge),
    Ntlm,
}

static KNOWN: Mutex<Option<HashMap<String, Known>>> = Mutex::new(None);

fn known() -> MutexGuard<'static, Option<HashMap<String, Known>>> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

fn learn(key: &str, k: Option<Known>) {
    let mut all = known();
    let all = all.get_or_insert_default();
    match k {
        Some(k) if all.len() < MAX_KNOWN || all.contains_key(key) => {
            all.insert(key.to_string(), k);
        }
        Some(_) => {}
        None => {
            all.remove(key);
        }
    }
}

enum Stage {
    /// The user name and the password as they are, or nothing without a sign-in.
    Plain,
    /// `fresh`: the proxy has just given the nonce.
    Digest {
        challenge: Challenge,
        fresh: bool,
    },
    Ntlm(Ntlm),
}

/// An NTLM sign-in over HTTP ([MS-NTHT]), on a proxy or a server: one connection carries its messages.
pub struct Ntlm {
    client: winauth::NtlmV2Client<'static>,
    /// The next message to send; `rounds`: how many were.
    next: Vec<u8>,
    rounds: u8,
}

// (what it holds comes from the password)
impl std::fmt::Debug for Ntlm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ntlm")
    }
}

impl Ntlm {
    /// `user`: `DOMAIN\user`, `user@domain` or a name of the server's own.
    pub fn start(user: &str, password: &str, host: &str) -> Result<Ntlm, String> {
        let (domain, user) = match user.split_once('\\') {
            Some((d, u)) => (Some(d.to_string()), u.to_string()),
            None => (None, user.to_string()),
        };
        let mut client = winauth::NtlmV2ClientBuilder::new()
            .target_spn(format!("HTTP/{host}"))
            .build(domain, user, password.to_string());
        let next = client.next_bytes(None).ok().flatten();
        Ok(Ntlm {
            client,
            next: next.ok_or("it did not start")?,
            rounds: 0,
        })
    }

    /// The value of the header that carries the next message.
    pub fn header(&mut self) -> String {
        self.rounds = self.rounds.saturating_add(1);
        format!("NTLM {}", BASE64_STANDARD.encode(&self.next))
    }

    /// Reads the other side's challenge, in base64, sent back on the first message only; else why the sign-in
    /// failed, without a secret.
    pub fn challenged(&mut self, token: &str) -> Result<(), String> {
        let unreadable = || "its answer is not readable".to_string();
        let token = BASE64_STANDARD
            .decode(token)
            .ok()
            .filter(|t| ntlm_challenge_is_sound(t))
            .ok_or_else(unreadable)?;
        // (the answer is the network's: the crate that reads it is kept from ending the program)
        match catch_unwind(AssertUnwindSafe(|| self.client.next_bytes(Some(&token)))) {
            Ok(Ok(Some(answer))) => self.next = answer,
            Ok(Ok(None)) => return Err("it ended before the password was asked for".into()),
            // winauth's messages name the step, never a secret
            Ok(Err(e)) => return Err(e.to_string()),
            Err(_) => return Err(unreadable()),
        }
        Ok(())
    }
}

/// What NTLM says in the values of a server's `WWW-Authenticate` headers: its challenge, empty when it is only
/// offered; `None` when it is not.
pub fn ntlm_offer<'a>(values: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut offers = offers_of(values).into_iter();
    let ntlm = offers.find(|o| o.scheme.eq_ignore_ascii_case("ntlm"));
    ntlm.map(|o| o.token)
}

/// What to do after a 407.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Again {
    /// Ask again, on any connection.
    Anywhere,
    /// Ask again on this connection: the sign-in is its own.
    Here,
}

/// The sign-in of one request on a proxy.
pub(super) struct SignIn {
    proxy: Proxy,
    key: String,
    stage: Stage,
}

// (what it holds comes from the password)
impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SignIn")
    }
}

impl SignIn {
    pub(super) fn new(p: &Proxy) -> Result<SignIn, ureq::Error> {
        let user = p.login.as_ref().map(|l| l.user.as_str()).unwrap_or_default();
        let key = format!("{}\n{user}", p.address());
        let wanted = match p.login {
            Some(_) => known().as_ref().and_then(|k| k.get(&key).cloned()),
            None => None,
        };
        let stage = match wanted {
            None => Stage::Plain,
            Some(Known::Digest(challenge)) => Stage::Digest {
                challenge,
                fresh: false,
            },
            Some(Known::Ntlm) => ntlm(p)?,
        };
        Ok(SignIn {
            proxy: p.clone(),
            key,
            stage,
        })
    }

    /// The line `Proxy-Authorization` of a request; empty without a sign-in.
    pub(super) fn line(&mut self, method: &str, target: &str) -> Result<String, ureq::Error> {
        let Some(l) = &self.proxy.login else {
            return Ok(String::new());
        };
        let value = match &mut self.stage {
            Stage::Plain => {
                let pair = BASE64_STANDARD.encode(format!("{}:{}", l.user, l.password));
                format!("Basic {pair}")
            }
            Stage::Digest { challenge, .. } => {
                // (the count of a nonce goes up from one request to the next, in turn or not)
                if let Some(Known::Digest(c)) = known().as_mut().and_then(|k| k.get_mut(&self.key))
                    && c.nonce == challenge.nonce
                {
                    challenge.count = challenge.count.max(c.count);
                    c.count = challenge.count.saturating_add(1);
                }
                challenge.answer(l, method, target, &random()?)
            }
            Stage::Ntlm(n) => n.header(),
        };
        Ok(format!("Proxy-Authorization: {value}\r\n"))
    }

    /// The proxy answered 407 with `head`: how to ask again, or why not to.
    pub(super) fn refused(&mut self, head: &str) -> Result<Again, ureq::Error> {
        let offers = offers(head);
        let digest = || {
            offers
                .iter()
                .filter(|o| o.scheme.eq_ignore_ascii_case("digest"))
                .find_map(|o| Some((Challenge::of(o)?, o)))
        };
        let offered = |s: &str| offers.iter().find(|o| o.scheme.eq_ignore_ascii_case(s));
        if self.proxy.login.is_none() {
            return Err(self.wants(&offers));
        }
        match &mut self.stage {
            // (its password was refused: another way with the same one could close the account)
            Stage::Plain if offered("basic").is_some() => Err(self.wants(&offers)),
            Stage::Plain => {
                if let Some((challenge, _)) = digest() {
                    learn(&self.key, Some(Known::Digest(challenge.clone())));
                    self.stage = Stage::Digest {
                        challenge,
                        fresh: true,
                    };
                } else if offered("ntlm").is_some() {
                    learn(&self.key, Some(Known::Ntlm));
                    self.stage = ntlm(&self.proxy)?;
                } else {
                    return Err(self.wants(&offers));
                }
                Ok(Again::Anywhere)
            }
            Stage::Digest { fresh, .. } => {
                let renewed = digest().filter(|(_, o)| {
                    let stale = o.param("stale").is_some_and(|s| s.eq_ignore_ascii_case("true"));
                    // (a nonce of an earlier request: the proxy may have started again since)
                    !*fresh || stale
                });
                let Some((challenge, _)) = renewed else {
                    learn(&self.key, None);
                    return Err(self.wants(&offers));
                };
                learn(&self.key, Some(Known::Digest(challenge.clone())));
                self.stage = Stage::Digest {
                    challenge,
                    fresh: true,
                };
                Ok(Again::Anywhere)
            }
            Stage::Ntlm(n) => {
                let token = offered("ntlm").map(|o| o.token.as_str()).unwrap_or_default();
                if n.rounds != 1 || token.is_empty() {
                    learn(&self.key, None);
                    return Err(self.wants(&offers));
                }
                n.challenged(token).map_err(|why| {
                    let at = self.proxy.at();
                    other(format!("the NTLM sign-in on the proxy {at} failed ({why})"))
                })?;
                Ok(Again::Here)
            }
        }
    }

    /// What sign-in the proxy wants, and where it is set.
    fn wants(&self, offers: &[Offer]) -> ureq::Error {
        let at = self.proxy.at();
        let ours = |o: &Offer| {
            ["basic", "ntlm"].iter().any(|s| o.scheme.eq_ignore_ascii_case(s))
                || (o.scheme.eq_ignore_ascii_case("digest") && Challenge::of(o).is_some())
        };
        if !offers.is_empty() && !offers.iter().any(ours) {
            let known = |s: &&str| s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            let schemes: Vec<&str> = offers
                .iter()
                .map(|o| o.scheme.as_str())
                .filter(known)
                .take(4)
                .collect();
            return other(format!(
                "the proxy {at} asks for a sign-in BIcraft does not have ({}): it signs in with a user name \
                 and a password (Basic, Digest or NTLM)",
                schemes.join(", ")
            ));
        }
        let what = match &self.proxy.login {
            Some(_) => "did not accept the user name and password",
            None => "asks for a user name and a password",
        };
        let place = match self.proxy.setting.as_str() {
            s if s.contains(' ') => "they are set beside its address".to_string(),
            _ => format!("{USER} and {PASSWORD} hold them"),
        };
        other(format!("the proxy {at} {what}: {place}"))
    }
}

/// Whether the parts of an NTLM challenge ([MS-NLMP] 2.2.1.2) lie inside it, one after the other. The crate that
/// reads it takes the places a server names for granted: it would make room for gigabytes, or stop.
pub fn ntlm_challenge_is_sound(token: &[u8]) -> bool {
    let part = |at: usize| -> Option<(usize, usize)> {
        let b = token.get(at..at.checked_add(8)?)?;
        let length = u16::from_le_bytes([*b.first()?, *b.get(1)?]);
        let from = u32::from_le_bytes([*b.get(4)?, *b.get(5)?, *b.get(6)?, *b.get(7)?]);
        let from = usize::try_from(from).ok()?;
        Some((from, from.checked_add(length.into())?))
    };
    let (Some(name), Some(info)) = (part(12), part(40)) else {
        return false;
    };
    let (first, second) = if name.0 < info.0 {
        (name, info)
    } else {
        (info, name)
    };
    let empty = |p: (usize, usize)| p.0 == p.1;
    let inside = |p: (usize, usize)| empty(p) || (p.0 >= 48 && p.1 <= token.len());
    inside(first) && inside(second) && (empty(first) || empty(second) || first.1 <= second.0)
}

/// The start of an NTLM sign-in on the proxy.
fn ntlm(p: &Proxy) -> Result<Stage, ureq::Error> {
    let Some(l) = &p.login else {
        return Ok(Stage::Plain);
    };
    Ntlm::start(&l.user, &l.password, &p.host)
        .map(Stage::Ntlm)
        .map_err(|why| other(format!("the NTLM sign-in on the proxy failed ({why})")))
}

fn random() -> Result<String, ureq::Error> {
    let mut b = [0u8; 16];
    aws_lc_rs::rand::fill(&mut b).map_err(|_| other("no random number for the proxy's sign-in"))?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login(user: &str, password: &str) -> Login {
        Login {
            user: user.into(),
            password: password.into(),
        }
    }

    /// The example of RFC 7616, 3.9.1, both algorithms.
    #[test]
    fn digest_answers_the_rfcs_example() {
        let head = "HTTP/1.1 407 No\r\nProxy-Authenticate: Digest realm=\"http-auth@example.org\", \
            qop=\"auth, auth-int\", algorithm=SHA-256, nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\", \
            opaque=\"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS\"\r\nProxy-Authenticate: Digest \
            realm=\"http-auth@example.org\", qop=\"auth, auth-int\", algorithm=MD5, \
            nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\"\r\n\r\n";
        let found = offers(head);
        let answers: Vec<String> = found
            .iter()
            .map(|o| {
                Challenge::of(o).unwrap().answer(
                    &login("Mufasa", "Circle of Life"),
                    "GET",
                    "/dir/index.html",
                    "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ",
                )
            })
            .collect();
        assert!(
            answers[0]
                .contains("response=\"753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1\"")
        );
        assert!(answers[1].contains("response=\"8ca523f5e9506fed4657c9700eebdbec\""));
        assert!(!answers.concat().contains("Circle"));
    }

    /// A challenge that names places outside itself, or over one another, never reaches the crate that reads it.
    #[test]
    fn a_challenge_that_lies_about_its_parts_is_refused() {
        let made = |name: (u16, u32), info: (u16, u32)| {
            let mut t = vec![0u8; 80];
            for (at, (length, from)) in [(12, name), (40, info)] {
                t[at..at + 2].copy_from_slice(&length.to_le_bytes());
                t[at + 4..at + 8].copy_from_slice(&from.to_le_bytes());
            }
            t
        };
        for (name, info, sound) in [
            ((6, 56), (18, 62), true),
            ((6, 74), (18, 56), true),
            ((0, 0), (24, 56), true),
            ((6, 56), (18, 61), false),
            ((6, 56), (18, 63), false),
            ((6, 40), (18, 62), false),
            ((6, u32::MAX), (18, 56), false),
            ((6, 56), (18, 0xf000_0000), false),
        ] {
            assert_eq!(
                ntlm_challenge_is_sound(&made(name, info)),
                sound,
                "{name:?} {info:?}"
            );
        }
        assert!(!ntlm_challenge_is_sound(b"NTLMSSP\0"));
    }

    #[test]
    fn offers_are_read_however_they_are_written() {
        let read = |lines: &str| -> Vec<(String, String, usize)> {
            offers(&format!("HTTP/1.1 407 No\r\n{lines}\r\n"))
                .into_iter()
                .map(|o| (o.scheme, o.token, o.params.len()))
                .collect()
        };
        let one = |s: &str, t: &str, n: usize| (s.to_string(), t.to_string(), n);
        assert_eq!(
            read(
                "Proxy-Authenticate: Negotiate, NTLM, Digest realm=\"a, b=\\\"c\\\"\", nonce=x, Basic realm=\"r\"\r\n"
            ),
            [
                one("Negotiate", "", 0),
                one("NTLM", "", 0),
                one("Digest", "", 2),
                one("Basic", "", 1)
            ]
        );
        assert_eq!(
            read("proxy-authenticate: NTLM TlRMTVNTUAAC==\r\n"),
            [one("NTLM", "TlRMTVNTUAAC==", 0)]
        );
        assert_eq!(
            read("Proxy-Authenticate: Basic realm=\"\"\r\n"),
            [one("Basic", "", 1)]
        );
        assert_eq!(read("X: y\r\nProxy-Authenticate: ,=,\"\r\n").len(), 0);
        let long = "Proxy-Authenticate: a, b, c, d, e, f, g, h\r\n".repeat(100);
        assert_eq!(read(&long).len(), MAX_CHALLENGES);
    }
}
