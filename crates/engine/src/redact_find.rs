//! What reads as a secret in a text, whatever holds it (`file.redact`): addresses, paths,
//! connection strings, accounts, `name=value` credentials and the shapes of well-known keys.
//!
//! Role: find token
//!
//! Heuristics on content only; what a value's place says (a source function's argument, a
//! `Password` field) is `redact_m.rs` and `redact.rs`.

/// Most values taken from one text.
const MAX_IN_ONE: usize = 256;

/// Letters and digits of a name, lower case (`Client_Secret`, `client-secret` → `clientsecret`).
fn plain(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Names whose value is a credential when they are the whole name.
const CREDENTIAL_NAMES: &[&str] = &[
    "key",
    "user",
    "uid",
    "userid",
    "username",
    "login",
    "sas",
    "sig",
    "signature",
    "bearer",
    "account",
    "auth",
    "passphrase",
    "pat",
    "cookie",
];
/// Ends of a name whose value is a credential (`dbPassword`, `mapboxAccessToken`).
const CREDENTIAL_ENDS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "token",
    "apikey",
    "accesskey",
    "accountkey",
    "secretkey",
    "privatekey",
    "subscriptionkey",
    "sharedkey",
    "functionkey",
    "masterkey",
    "encryptionkey",
    "authorization",
    "connectionstring",
    "credential",
    "credentials",
    "sharedaccesssignature",
    "sastoken",
];

/// Whether `name` always names a credential, wherever it is met.
pub(crate) fn is_strong_name(name: &str) -> bool {
    let n = plain(name);
    CREDENTIAL_ENDS.iter().any(|e| n.ends_with(e))
}

/// Whether `name` names a credential in a query's record or step, where `Key` and `User` do too.
pub(crate) fn is_credential_name(name: &str) -> bool {
    let n = plain(name);
    CREDENTIAL_NAMES.contains(&n.as_str()) || is_strong_name(name)
}

/// Words a credential's place may hold that are no secret: replacing them everywhere would
/// break the file.
pub(crate) fn is_plain_word(v: &str) -> bool {
    let v = v.trim();
    v.is_empty()
        || v.chars().all(|c| !c.is_alphanumeric())
        || matches!(
            v.to_ascii_lowercase().as_str(),
            "true"
                | "false"
                | "null"
                | "none"
                | "yes"
                | "no"
                | "on"
                | "off"
                | "auto"
                | "default"
                | "text"
                | "number"
                | "string"
                | "any"
                | "logical"
                | "required"
                | "optional"
                | "bearer"
                | "basic"
                | "token"
                | "password"
                | "user"
                | "username"
                | "key"
                | "secret"
                | "anonymous"
                | "windows"
                | "oauth2"
                | "organizational"
                | "usernamepassword"
                | "serviceaccount"
                | "impersonateserviceaccount"
                | "encrypted"
                | "notencrypted"
        )
}

/// Whether a value was put there by a redaction.
pub(crate) fn is_placeholder(v: &str) -> bool {
    v.contains("redacted.invalid")
        || v.starts_with("C:\\redacted\\")
        || [
            "connection_",
            "credential_",
            "database_",
            "text_",
            "schema_",
            "item_",
            "value_",
        ]
        .iter()
        .any(|p| {
            v.strip_prefix(p)
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
}

pub(crate) fn is_url(s: &str) -> bool {
    let l = s
        .trim_start()
        .get(..64)
        .unwrap_or(s.trim_start())
        .to_ascii_lowercase();
    [
        "http://",
        "https://",
        "ftp://",
        "sftp://",
        "abfss://",
        "abfs://",
        "wasbs://",
        "wasb://",
        "adl://",
        "jdbc:",
        "file://",
        "powerbi://",
        "asazure://",
        "s3://",
        "gs://",
    ]
    .iter()
    .any(|p| l.starts_with(p))
        && !l.starts_with("https://developer.microsoft.com/json-schemas/")
        && !l.starts_with("http://www.w3.org/")
        && !l.starts_with("http://schemas.")
}

pub(crate) fn is_path(s: &str) -> bool {
    let b = s.as_bytes();
    let drive = matches!(b, [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic());
    let unix = s
        .strip_prefix('/')
        .is_some_and(|rest| rest.contains('/') && !s.contains(' ') && !s.contains("//"));
    drive || s.starts_with("\\\\") || unix
}

pub(crate) fn is_connection_string(s: &str) -> bool {
    if !(s.contains('=') && s.contains(';')) {
        return false;
    }
    let l = s.to_ascii_lowercase();
    [
        "server=",
        "data source=",
        "database=",
        "initial catalog=",
        "uid=",
        "user id=",
        "pwd=",
        "password=",
        "dsn=",
        "provider=",
        "host=",
        "accountkey=",
        "sharedaccesskey=",
        "endpoint=",
    ]
    .iter()
    .any(|k| l.contains(k))
}

/// The URLs written inside a longer text (a text box's sentence, a tooltip): from a scheme to
/// the next space, quote or bracket.
fn embedded_urls(s: &str, out: &mut Vec<(String, &'static str)>) {
    if !s.contains("://") {
        return;
    }
    for scheme in [
        "http://",
        "https://",
        "ftp://",
        "sftp://",
        "file://",
        "powerbi://",
        "asazure://",
        "abfss://",
        "wasbs://",
        "s3://",
    ] {
        let mut from = 0;
        while let Some(at) = s.get(from..).and_then(|rest| rest.find(scheme)) {
            let start = from + at;
            let tail = s.get(start..).unwrap_or_default();
            let end = tail
                .find(|c: char| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']' | '}' | ',')
                })
                .unwrap_or(tail.len());
            let url = tail
                .get(..end)
                .unwrap_or_default()
                .trim_end_matches(['.', ';', ':', '\\']);
            if url.len() > scheme.len() && is_url(url) && out.len() < MAX_IN_ONE {
                out.push((url.to_string(), "url"));
            }
            from = start + scheme.len();
        }
    }
}

/// The absolute paths written inside a longer text (`Exported from C:\Data\Q3 sales.xlsx
/// daily`): from a drive (`C:\`), a UNC (`\\server`) or a `/a/b` start to the next space; a
/// Windows path goes on over a space while the next word holds a `\` or `/`. `unix`: whether
/// `/a/b` counts (it does not in XML, whose part names look like it).
fn embedded_paths(s: &str, with_unix: bool, out: &mut Vec<(String, &'static str)>) {
    let b = s.as_bytes();
    let mut i = 0usize;
    while i < b.len() && out.len() < MAX_IN_ONE {
        let before = i.checked_sub(1).and_then(|j| b.get(j)).copied();
        let boundary =
            before.is_none_or(|c| !c.is_ascii_alphanumeric() && c != b'\\' && c != b'/' && c != b':');
        let at = |k: usize| b.get(i + k).copied();
        let drive = at(0).is_some_and(|c| c.is_ascii_alphabetic())
            && at(1) == Some(b':')
            && matches!(at(2), Some(b'\\' | b'/'));
        let unc =
            at(0) == Some(b'\\') && at(1) == Some(b'\\') && at(2).is_some_and(|c| c.is_ascii_alphanumeric());
        let unix = with_unix
            && at(0) == Some(b'/')
            && at(1).is_some_and(|c| c.is_ascii_alphanumeric())
            && before.is_none_or(|c| c.is_ascii_whitespace() || matches!(c, b'(' | b'"' | b'\''));
        if !(boundary && (drive || unc || unix)) {
            i += 1;
            continue;
        }
        let rest = s.get(i..).unwrap_or_default();
        let word_end = |t: &str| {
            t.find(|c: char| c.is_whitespace() || matches!(c, '"' | '<' | '>' | '|' | '*' | '?'))
                .unwrap_or(t.len())
        };
        let mut end = word_end(rest);
        if !unix {
            // a Windows path goes on over spaces while the next word continues it
            loop {
                let tail = rest.get(end..).unwrap_or_default();
                let spaces = tail.len() - tail.trim_start_matches(' ').len();
                let next = tail.get(spaces..).unwrap_or_default();
                let w = word_end(next);
                let word = next.get(..w).unwrap_or_default();
                if spaces == 0
                    || w == 0
                    || !(word.contains('\\') || word.contains('/'))
                    || word.contains("://")
                {
                    break;
                }
                end += spaces + w;
            }
        }
        let path = rest
            .get(..end)
            .unwrap_or_default()
            .trim_end_matches(['.', ',', ';', ':', ')', '\'']);
        if path.len() > 3 && is_path(path) {
            out.push((path.to_string(), "path"));
        }
        i += end.max(1);
    }
}

/// The e-mail addresses and sign-in names (`name@company.com`) of a text.
fn accounts(s: &str, out: &mut Vec<(String, &'static str)>) {
    let mut from = 0usize;
    while let Some(at) = s.get(from..).and_then(|r| r.find('@')).map(|i| i + from) {
        from = at + 1;
        let head = s.get(..at).unwrap_or_default();
        let start = head
            .rfind(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')))
            .map_or(0, |i| {
                i + head
                    .get(i..)
                    .and_then(|t| t.chars().next())
                    .map_or(1, char::len_utf8)
            });
        let tail = s.get(from..).unwrap_or_default();
        let end = tail
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '-')))
            .unwrap_or(tail.len());
        let local = head
            .get(start..)
            .unwrap_or_default()
            .trim_start_matches(['.', '-', '+', '%']);
        let domain = tail.get(..end).unwrap_or_default().trim_end_matches(['.', '-']);
        let Some((name, tld)) = domain.rsplit_once('.') else {
            continue;
        };
        // `logo@2x.png` and `package@1.2` are no addresses
        let file = matches!(
            tld.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "json" | "js" | "css" | "ts" | "map"
        );
        if local.is_empty()
            || name.is_empty()
            || tld.len() < 2
            || !tld.chars().all(char::is_alphabetic)
            || file
            || out.len() >= MAX_IN_ONE
        {
            continue;
        }
        out.push((format!("{local}@{domain}"), "account"));
    }
}

/// At most `n` bytes from the start of `s`, cut between characters.
fn first(s: &str, n: usize) -> &str {
    let mut end = n.min(s.len());
    while !s.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    s.get(..end).unwrap_or_default()
}

/// At most `n` bytes from the end of `s`, cut between characters.
fn last(s: &str, n: usize) -> &str {
    let mut start = s.len().saturating_sub(n);
    while !s.is_char_boundary(start) {
        start = start.saturating_add(1);
    }
    s.get(start..).unwrap_or_default()
}

/// Longest credential looked for after a name, and longest name before it.
const MAX_VALUE: usize = 4096;
const MAX_NAME: usize = 80;

/// The credentials written as `name=value` or `name: value`. `code`: in a query or formula only
/// a quoted value counts, since a bare one is a name.
fn pairs(s: &str, code: bool, out: &mut Vec<(String, &'static str)>) {
    for (at, sep) in s.char_indices().filter(|(_, c)| matches!(c, '=' | ':')) {
        if out.len() >= MAX_IN_ONE {
            return;
        }
        let after = first(s.get(at + 1..).unwrap_or_default(), MAX_VALUE);
        let value = after.trim_start_matches(' ');
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''));
        if quote.is_none() && (code || (sep == '=' && value.len() != after.len())) {
            continue;
        }
        let value = match quote {
            Some(q) => {
                let inner = value.get(1..).unwrap_or_default();
                let Some(end) = inner.find(q) else { continue };
                let v = inner.get(..end).unwrap_or_default();
                // `"…;pwd=" & Password & "…"`: the quote closed the text before
                if v.trim() != v {
                    continue;
                }
                v
            }
            None => {
                let end = value
                    .find(|c: char| {
                        c.is_whitespace()
                            || matches!(c, ';' | '&' | '"' | '\'' | ',' | '<' | '>' | ')' | ']' | '}')
                    })
                    .unwrap_or(value.len());
                value.get(..end).unwrap_or_default()
            }
        };
        if value.starts_with(['{', '[', '<', '*', '@', '$', '=']) || is_plain_word(value) || value.len() < 3 {
            continue;
        }
        let head = last(s.get(..at).unwrap_or_default(), MAX_NAME);
        let head = if quote.is_some() {
            head.trim_end_matches(' ')
        } else {
            head
        };
        // `"password": "…"` in JSON text
        let head = head.strip_suffix(['"', '\'']).unwrap_or(head);
        let start = head
            .rfind(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | ' ')))
            .map_or(0, |i| {
                i + head
                    .get(i..)
                    .and_then(|t| t.chars().next())
                    .map_or(1, char::len_utf8)
            });
        let name = head.get(start..).unwrap_or_default();
        // the last one or two words (`user id`, `Data Source`)
        let mut words = name.split_whitespace().rev();
        let word = words.next().unwrap_or_default();
        let two = format!("{}{word}", words.next().unwrap_or_default());
        let strong = is_strong_name(word) || is_strong_name(&two) || plain(word) == "sig";
        if strong {
            // prose (`password: required by the gateway`) is no credential: a bare value after a
            // colon needs a digit
            if sep == ':' && quote.is_none() && !value.bytes().any(|b| b.is_ascii_digit()) {
                continue;
            }
            out.push((value.to_string(), "credential"));
            continue;
        }
        // the parts of a connection string: one of a list closed by `;`
        let in_list = after.contains(';') || head.get(..start).unwrap_or_default().ends_with(';');
        if sep == '=' && in_list && !code {
            let kind = match (plain(word).as_str(), plain(&two).as_str()) {
                ("server" | "host" | "addr" | "address", _) | (_, "datasource") => "server",
                ("database", _) | (_, "initialcatalog") => "database",
                ("uid" | "user" | "username" | "userid", _) | (_, "userid") => "credential",
                _ => continue,
            };
            if is_url(value) || is_path(value) {
                continue;
            }
            out.push((value.to_string(), kind));
        }
    }
}

/// The words that have the shape of a well-known key, and private keys in PEM text.
fn keys(s: &str, out: &mut Vec<(String, &'static str)>) {
    let mut from = 0usize;
    while let Some(at) = s
        .get(from..)
        .and_then(|r| r.find("-----BEGIN "))
        .map(|i| i + from)
    {
        let tail = s.get(at..).unwrap_or_default();
        let head = tail.get(..80).unwrap_or(tail);
        let end = tail
            .find("-----END ")
            .and_then(|e| Some(e + 9 + tail.get(e + 9..)?.find("-----")? + 5));
        let Some(end) = end else { break };
        if head.contains("PRIVATE KEY") && out.len() < MAX_IN_ONE {
            out.push((tail.get(..end).unwrap_or_default().to_string(), "credential"));
        }
        from = at + end;
    }
    for w in s.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))) {
        if w.len() < 20 || out.len() >= MAX_IN_ONE {
            continue;
        }
        let w = w.trim_matches(['.', '-']);
        let jwt = |t: &str| t.starts_with("eyJ") && t.matches('.').count() >= 1 && t.len() >= 30;
        let prefixed = [
            "ghp_",
            "gho_",
            "ghs_",
            "ghu_",
            "github_pat_",
            "glpat-",
            "xoxb-",
            "xoxp-",
            "xoxa-",
            "sk-",
            "sk_live_",
            "sk_test_",
            "pk_live_",
            "rk_live_",
            "SG.",
        ]
        .iter()
        .any(|p| w.starts_with(p))
            && w.bytes().any(|b| b.is_ascii_digit());
        let aws = w.len() == 20
            && (w.starts_with("AKIA") || w.starts_with("ASIA"))
            && w.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        let google = w.len() == 39 && w.starts_with("AIza");
        let databricks = w.starts_with("dapi")
            && w.len() >= 36
            && w.get(4..36)
                .is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
        let map = w
            .strip_prefix("pk.")
            .or_else(|| w.strip_prefix("sk."))
            .is_some_and(jwt);
        if jwt(w) || prefixed || aws || google || databricks || map {
            out.push((w.to_string(), "credential"));
        }
    }
}

/// The keys a connection string starts with; a sentence that quotes one starts otherwise.
const CONNECTION_KEYS: &[&str] = &[
    "server",
    "datasource",
    "address",
    "addr",
    "networkaddress",
    "host",
    "hostname",
    "dsn",
    "driver",
    "provider",
    "database",
    "initialcatalog",
    "dbq",
    "uid",
    "userid",
    "user",
    "username",
    "pwd",
    "password",
    "endpoint",
    "defaultendpointsprotocol",
    "accountname",
    "accountendpoint",
    "integratedsecurity",
    "trustedconnection",
    "persistsecurityinfo",
    "timeout",
    "connecttimeout",
    "applicationname",
    "port",
];

/// What kind of text is searched.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Text {
    /// A name, a description, a value.
    Plain,
    /// A query or a formula: `name=value` only when the value is quoted.
    Code,
    /// XML: `/a/b` is a part's name, not a path.
    Xml,
}

/// Every value of `s` that reads as a secret, with its kind.
pub(crate) fn secrets_in(s: &str, text: Text) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    if s.len() < 3 {
        return out;
    }
    if text == Text::Plain {
        if is_url(s) && !s.trim().contains(char::is_whitespace) {
            out.push((s.trim().to_string(), "url"));
            return out;
        }
        if is_path(s) && !s.contains('\n') {
            out.push((s.trim().to_string(), "path"));
            return out;
        }
        // a whole connection string: `Data Source=…;…`, one line, its first key before the `=`
        let key = s.split('=').next().unwrap_or_default();
        if is_connection_string(s) && !s.contains('\n') && CONNECTION_KEYS.contains(&plain(key).as_str()) {
            out.push((s.trim().to_string(), "connection"));
            return out;
        }
    }
    embedded_urls(s, &mut out);
    embedded_paths(s, text != Text::Xml, &mut out);
    if s.contains('@') {
        accounts(s, &mut out);
    }
    if s.contains(['=', ':']) {
        pairs(s, text == Text::Code, &mut out);
    }
    if s.len() >= 20 {
        keys(s, &mut out);
    }
    out.retain(|(v, _)| !is_placeholder(v));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(s: &str, t: Text) -> Vec<(String, &'static str)> {
        secrets_in(s, t)
    }

    #[test]
    fn credentials_are_found_and_code_is_left_alone() {
        for (s, t, expect) in [
            (
                "grant_type=x&client_secret=abc123&scope=y",
                Text::Plain,
                ("abc123", "credential"),
            ),
            (
                "mail bob.martin@corp.example now",
                Text::Plain,
                ("bob.martin@corp.example", "account"),
            ),
            (
                r#"// old: Password = "pw-old""#,
                Text::Code,
                ("pw-old", "credential"),
            ),
            (r#"{"apiKey": "k-1"}"#, Text::Plain, ("k-1", "credential")),
            ("api key: a9b8c7", Text::Plain, ("a9b8c7", "credential")),
            ("see Server=srv9;Uid=sam;x", Text::Plain, ("srv9", "server")),
        ] {
            let got = found(s, t);
            assert!(got.contains(&(expect.0.to_string(), expect.1)), "{s}: {got:?}");
        }
        for (s, t) in [
            ("[Token = Token, Password = Pwd]", Text::Code),
            (r#""dsn=x;pwd=" & Password & ";""#, Text::Code),
            ("password: required by the gateway", Text::Plain),
            ("logo@2x.png and lodash@4.17", Text::Plain),
            ("Sales[Key] = 5 && Sales[Token] = 1", Text::Code),
            ("credential_1 server_1.redacted.invalid", Text::Plain),
        ] {
            assert_eq!(found(s, t), Vec::new(), "{s}");
        }
        let pem = "a -----BEGIN RSA PRIVATE KEY-----\nMIIB\n-----END RSA PRIVATE KEY----- b";
        let got = found(pem, Text::Plain);
        assert!(
            got.iter()
                .any(|(v, _)| v.contains("MIIB") && v.ends_with("-----")),
            "{got:?}"
        );
    }
}
