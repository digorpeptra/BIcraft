//! A scripted LDAP server on 127.0.0.1 for tests (feature `fake-server`): it speaks LDAPS (TLS
//! at once, with a test certificate for `localhost` and `127.0.0.1` signed by [`CA_PEM`]),
//! StartTLS or plain LDAP, checks the simple bind against its script's user and password, and
//! answers searches over its script's entries: base, one-level and subtree scopes, the filters of
//! [`crate::message::Filter::matches`], the attributes asked, pages of at most [`Script::page_max`] entries with
//! the paged results control, and a continuation reference for each naming context below a
//! subtree search's base, whose entries it leaves out as a domain controller does. It notes
//! each request it reads (never a password). No real directory server is involved.
//!
//! Role: serve connector (test)

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::Security;
use crate::message::{self, Entry, LdapResult, Limits, Paging, Request, Scope};

/// The test CA that signed the fake server's certificate.
pub const CA_PEM: &[u8] = include_bytes!("../testdata/ca.pem");
const CERT_PEM: &[u8] = include_bytes!("../testdata/server.pem");
const KEY_PEM: &[u8] = include_bytes!("../testdata/server.key");

/// What the server holds and how it behaves.
#[derive(Debug, Clone)]
pub struct Script {
    pub security: Security,
    pub user: String,
    pub password: String,
    /// Every entry, the rootDSE (DN `""`) included.
    pub entries: Vec<Entry>,
    /// The naming contexts the entries belong to (a subtree search stays in its base's).
    pub naming_contexts: Vec<String>,
    /// Most entries of a page, whatever the client asks.
    pub page_max: usize,
    /// Refuse StartTLS.
    pub refuse_start_tls: bool,
    /// After the first page, send empty pages and its cookie again.
    pub repeat_cookie: bool,
    /// Name the search by one cookie, the same with every page, and keep the place of the next one here, as Samba does.
    pub one_cookie: bool,
}

const ONE_COOKIE: &str = "the search";

/// What the server saw, in order: `bind <name>`, `bind ok`/`bind refused`, `search <base>
/// <scope> page <n>`, `starttls`, `unbind`, `sasl <mechanism>`; with `plain:` before each
/// request read without TLS.
#[derive(Debug, Default)]
pub struct Seen {
    pub requests: Vec<String>,
}

fn other(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

/// An entry of `dn` with text attributes.
pub fn entry(dn: &str, attributes: &[(&str, &[&str])]) -> Entry {
    Entry {
        dn: dn.into(),
        attributes: attributes
            .iter()
            .map(|(n, v)| (n.to_string(), v.iter().map(|x| x.as_bytes().to_vec()).collect()))
            .collect(),
    }
}

/// The root domain of [`Script::forest`].
pub const ROOT_NC: &str = "DC=contoso,DC=test";
/// Its child domain.
pub const CHILD_NC: &str = "DC=emea,DC=contoso,DC=test";
pub const CONFIG_NC: &str = "CN=Configuration,DC=contoso,DC=test";
pub const SCHEMA_NC: &str = "CN=Schema,CN=Configuration,DC=contoso,DC=test";
/// The person category's DN.
pub const PERSON: &str = "CN=Person,CN=Schema,CN=Configuration,DC=contoso,DC=test";

impl Script {
    /// A forest of two domains, `contoso.test` and its child `emea.contoso.test`, a schema of
    /// four classes in three categories (`computer`, `group`, `person`; `user` objects are
    /// `person`s), three people, a computer and a group in the root domain and one person in the
    /// child; LDAPS, pages of two entries.
    pub fn forest(user: &str, password: &str) -> Self {
        let class = |cn: &str, name: &str, category: &str| {
            entry(
                &format!("CN={cn},{SCHEMA_NC}"),
                &[
                    ("objectClass", &["top", "classSchema"]),
                    ("lDAPDisplayName", &[name]),
                    ("defaultObjectCategory", &[&format!("CN={category},{SCHEMA_NC}")]),
                ],
            )
        };
        let cross_ref = |cn: &str, dns: &str, nc: &str, flags: &str| {
            entry(
                &format!("CN={cn},CN=Partitions,{CONFIG_NC}"),
                &[
                    ("objectClass", &["top", "crossRef"]),
                    ("dnsRoot", &[dns]),
                    ("nCName", &[nc]),
                    ("systemFlags", &[flags]),
                ],
            )
        };
        let person = |dn: &str, cn: &str, account: &str| {
            entry(
                dn,
                &[
                    ("objectClass", &["top", "person", "organizationalPerson", "user"]),
                    ("cn", &[cn]),
                    ("sAMAccountName", &[account]),
                    ("objectCategory", &[PERSON]),
                ],
            )
        };
        let mut ann = person(&format!("CN=Ann Lee,CN=Users,{ROOT_NC}"), "Ann Lee", "ann");
        ann.attributes.push((
            "memberOf".into(),
            vec![
                format!("CN=Sales,CN=Users,{ROOT_NC}").into_bytes(),
                format!("CN=Staff,CN=Users,{ROOT_NC}").into_bytes(),
            ],
        ));
        ann.attributes
            .push(("objectGUID".into(), vec![vec![0x41, 0x00, 0xFF, 0x7E]]));
        ann.attributes
            .push(("description".into(), vec![b"first\nsecond".to_vec()]));
        let entries = vec![
            entry(
                "",
                &[
                    ("objectClass", &["top"]),
                    ("defaultNamingContext", &[ROOT_NC]),
                    ("rootDomainNamingContext", &[ROOT_NC]),
                    ("configurationNamingContext", &[CONFIG_NC]),
                    ("schemaNamingContext", &[SCHEMA_NC]),
                ],
            ),
            cross_ref("CONTOSO", "contoso.test", ROOT_NC, "3"),
            cross_ref("EMEA", "emea.contoso.test", CHILD_NC, "3"),
            cross_ref("Enterprise Configuration", "contoso.test", CONFIG_NC, "1"),
            cross_ref("Enterprise Schema", "contoso.test", SCHEMA_NC, "1"),
            cross_ref(
                "ForestDnsZones",
                "ForestDnsZones.contoso.test",
                "DC=ForestDnsZones,DC=contoso,DC=test",
                "5",
            ),
            class("Person", "person", "Person"),
            class("User", "user", "Person"),
            class("Computer", "computer", "Computer"),
            class("Group", "group", "Group"),
            ann,
            person(&format!("CN=Bob,CN=Users,{ROOT_NC}"), "Bob", "bob"),
            person(&format!("CN=Carol,CN=Users,{ROOT_NC}"), "Carol", "carol"),
            entry(
                &format!("CN=WS01,CN=Computers,{ROOT_NC}"),
                &[
                    ("objectClass", &["top", "computer"]),
                    ("cn", &["WS01"]),
                    ("objectCategory", &[&format!("CN=Computer,{SCHEMA_NC}")]),
                ],
            ),
            entry(
                &format!("CN=Sales,CN=Users,{ROOT_NC}"),
                &[
                    ("objectClass", &["top", "group"]),
                    ("cn", &["Sales"]),
                    ("objectCategory", &[&format!("CN=Group,{SCHEMA_NC}")]),
                ],
            ),
            person(&format!("CN=Dora,CN=Users,{CHILD_NC}"), "Dora", "dora"),
        ];
        Self {
            security: Security::Ldaps,
            user: user.into(),
            password: password.into(),
            entries,
            naming_contexts: vec![
                ROOT_NC.into(),
                CHILD_NC.into(),
                CONFIG_NC.into(),
                SCHEMA_NC.into(),
            ],
            page_max: 2,
            refuse_start_tls: false,
            repeat_cookie: false,
            one_cookie: false,
        }
    }
}

/// Starts a server playing `script`.
pub fn start(script: Script) -> io::Result<bicraft_data::wire::fake::Listener<Seen>> {
    let tls = bicraft_data::wire::fake::server_config(CERT_PEM, KEY_PEM, false)?;
    bicraft_data::wire::fake::listen(script, tls, serve)
}

enum Io {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ServerConnection, TcpStream>>),
}

impl Io {
    fn read_message(&mut self) -> io::Result<Vec<u8>> {
        let mut buf = vec![0u8; 2];
        self.read_exact(&mut buf)?;
        let total = loop {
            match crate::ber::element_len(&buf, Limits::default().max_message).map_err(other)? {
                Some(t) => break t,
                None if buf.len() < 6 => {
                    let mut b = [0u8; 1];
                    self.read_exact(&mut b)?;
                    buf.extend_from_slice(&b);
                }
                None => return Err(other("a malformed header")),
            }
        };
        let have = buf.len();
        buf.resize(total.max(have), 0);
        if let Some(body) = buf.get_mut(have..) {
            self.read_exact(body)?;
        }
        Ok(buf)
    }
}

impl Read for Io {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Io::Plain(t) => t.read(buf),
            Io::Tls(s) => s.read(buf),
        }
    }
}

impl Write for Io {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Io::Plain(t) => t.write(buf),
            Io::Tls(s) => s.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Io::Plain(t) => t.flush(),
            Io::Tls(s) => s.flush(),
        }
    }
}

fn note(seen: &Mutex<Seen>, tls: bool, what: String) {
    if let Ok(mut s) = seen.lock() {
        s.requests.push(if tls { what } else { format!("plain: {what}") });
    }
}

fn tls_io(tcp: TcpStream, config: Arc<ServerConfig>) -> io::Result<Io> {
    let conn = ServerConnection::new(config).map_err(other)?;
    Ok(Io::Tls(Box::new(StreamOwned::new(conn, tcp))))
}

/// The DN's parent: what follows its first comma.
fn parent(dn: &str) -> &str {
    dn.split_once(',').map_or("", |(_, p)| p)
}

fn under(dn: &str, base: &str) -> bool {
    let (dn, base) = (dn.to_ascii_lowercase(), base.to_ascii_lowercase());
    dn == base || base.is_empty() || dn.ends_with(&format!(",{base}"))
}

/// The naming context holding `dn`: the longest one it is under.
fn context<'a>(script: &'a Script, dn: &str) -> Option<&'a str> {
    script
        .naming_contexts
        .iter()
        .filter(|nc| under(dn, nc))
        .max_by_key(|nc| nc.len())
        .map(String::as_str)
}

/// The entries a search finds, and the naming contexts below its base it refers to.
fn find<'a>(script: &'a Script, s: &message::Search) -> (Vec<&'a Entry>, Vec<&'a str>) {
    let home = context(script, &s.base);
    let values = |e: &Entry| {
        let e = e.clone();
        move |name: &str| -> Vec<Vec<u8>> { e.values(name).to_vec() }
    };
    let found = script
        .entries
        .iter()
        .filter(|e| match s.scope {
            Scope::Base => e.dn.eq_ignore_ascii_case(&s.base),
            Scope::OneLevel => parent(&e.dn).eq_ignore_ascii_case(&s.base) && !e.dn.is_empty(),
            Scope::Subtree => !e.dn.is_empty() && under(&e.dn, &s.base) && context(script, &e.dn) == home,
        })
        .filter(|e| s.filter.matches(&values(e)))
        .collect();
    let refs = match s.scope {
        Scope::Subtree => script
            .naming_contexts
            .iter()
            .filter(|nc| Some(nc.as_str()) != home && under(nc, &s.base) && !s.base.is_empty())
            .map(String::as_str)
            .collect(),
        _ => Vec::new(),
    };
    (found, refs)
}

/// `e` with only the attributes `asked` (all when empty).
fn select(e: &Entry, asked: &[String]) -> Entry {
    if asked.is_empty() {
        return e.clone();
    }
    Entry {
        dn: e.dn.clone(),
        attributes: e
            .attributes
            .iter()
            .filter(|(n, _)| asked.iter().any(|a| a.eq_ignore_ascii_case(n)))
            .cloned()
            .collect(),
    }
}

fn serve(tcp: TcpStream, script: &Script, tls: Arc<ServerConfig>, seen: &Mutex<Seen>) -> io::Result<()> {
    let mut io = match script.security {
        Security::Ldaps => tls_io(tcp, Arc::clone(&tls))?,
        Security::StartTls | Security::Plain => Io::Plain(tcp),
    };
    let limits = Limits::default();
    let mut bound = false;
    let mut place = 0;
    loop {
        let bytes = io.read_message()?;
        let secure = matches!(io, Io::Tls(_));
        let (id, request) = message::read_request(&bytes, &limits).map_err(other)?;
        match request {
            Request::Extended(name) if name == message::START_TLS => {
                note(seen, secure, "starttls".into());
                if script.refuse_start_tls || secure || script.security != Security::StartTls {
                    let r = LdapResult::error(2, "StartTLS is not offered (fake)");
                    io.write_all(&message::extended_response(id, &r, None))?;
                    continue;
                }
                io.write_all(&message::extended_response(id, &LdapResult::success(), None))?;
                io.flush()?;
                let Io::Plain(tcp) = io else {
                    return Err(other("not plain"));
                };
                io = tls_io(tcp, Arc::clone(&tls))?;
            }
            Request::Extended(name) => {
                note(seen, secure, format!("extended {name}"));
                let r = LdapResult::error(2, "unknown extended operation (fake)");
                io.write_all(&message::extended_response(id, &r, None))?;
            }
            Request::Bind {
                version,
                name,
                password,
            } => {
                note(seen, secure, format!("bind {name}"));
                let ok = version == 3 && name == script.user && password == script.password.as_bytes();
                note(
                    seen,
                    secure,
                    if ok {
                        "bind ok".into()
                    } else {
                        "bind refused".into()
                    },
                );
                bound = ok;
                let r = if ok {
                    LdapResult::success()
                } else {
                    LdapResult::error(49, "the user name or password is wrong (fake)")
                };
                io.write_all(&message::bind_response(id, &r))?;
            }
            Request::Sasl { mechanism, .. } => {
                note(seen, secure, format!("sasl {mechanism}"));
                let r = LdapResult::error(7, "only simple binds (fake)");
                io.write_all(&message::bind_response(id, &r))?;
            }
            Request::Unbind => {
                note(seen, secure, "unbind".into());
                return Ok(());
            }
            Request::Search(s, paging) => {
                let offset: usize = paging
                    .as_ref()
                    .and_then(|p| std::str::from_utf8(&p.cookie).ok())
                    .and_then(|c| {
                        if c == ONE_COOKIE {
                            Some(place)
                        } else {
                            c.parse().ok()
                        }
                    })
                    .unwrap_or(0);
                let scope = match s.scope {
                    Scope::Base => "base",
                    Scope::OneLevel => "one",
                    Scope::Subtree => "sub",
                };
                note(seen, secure, format!("search {} {scope} from {offset}", s.base));
                if !bound {
                    let r = LdapResult::error(1, "a bind is required (fake)");
                    io.write_all(&message::done_response(id, &r, None))?;
                    continue;
                }
                let (found, refs) = find(script, &s);
                let size = paging
                    .as_ref()
                    .and_then(|p| usize::try_from(p.size).ok())
                    .filter(|n| *n > 0)
                    .unwrap_or(usize::MAX)
                    .min(script.page_max.max(1));
                let size = if script.repeat_cookie && offset > 0 {
                    0
                } else {
                    size
                };
                let page: Vec<&&Entry> = found.iter().skip(offset).take(size).collect();
                for e in &page {
                    io.write_all(&message::entry_response(id, &select(e, &s.attributes)))?;
                }
                if offset == 0 {
                    for nc in refs {
                        io.write_all(&message::reference_response(id, &format!("ldap://fake/{nc}")))?;
                    }
                }
                let next = offset + page.len();
                let cookie = if next >= found.len() {
                    Vec::new()
                } else if script.repeat_cookie && offset > 0 {
                    offset.to_string().into_bytes()
                } else if script.one_cookie {
                    place = next;
                    ONE_COOKIE.into()
                } else {
                    next.to_string().into_bytes()
                };
                let control = paging.as_ref().map(|_| Paging { size: 0, cookie });
                io.write_all(&message::done_response(
                    id,
                    &LdapResult::success(),
                    control.as_ref(),
                ))?;
            }
        }
        io.flush()?;
    }
}
