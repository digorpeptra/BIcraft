//! Embed tokens (docs/server/embedding.md, gap G162): short-lived credentials an owner issues so that
//! another site can show one report of a workspace, view only, in a frame.
//! Role: authenticate token (server)
//!
//! A token is `bce_<payload>.<signature>`: the payload is a JSON object in unpadded base64url,
//! the signature HMAC-SHA256 over `bicraft-embed-v1.<payload>` with the server's embed secret
//! (`--embed-secret-file`, 32 bytes at least). The payload holds:
//!
//! | Field | Meaning |
//! |---|---|
//! | `v` | 1 |
//! | `ws` | the workspace |
//! | `file` | the workspace file the token opens (workspace-relative, `/` separators) |
//! | `access` | always `reader`: a token with anything else is refused |
//! | `iat`, `exp` | issued and expiry times (Unix seconds); at most [`MAX_TTL_SECS`] apart |
//! | `roles` | the model roles the viewer reads the data through (may be empty) |
//! | `user` | the name `USERPRINCIPALNAME()` returns under those roles (needs `roles`) |
//! | `custom_data` | the text `CUSTOMDATA()` returns under those roles (needs `roles`; absent: blank) |
//! | `export` | what the frame's reader may export, of `pdf` and `data` ([`Exports`]; absent: nothing) |
//! | `lang` | the language tag BIcraft's words are written in for the reader (absent: the reader's own) |
//! | `jti` | the token's id: 128 random bits, so two tokens are never equal |
//!
//! A token is valid while its signature and times hold, so changing the secret invalidates every
//! token signed with the old one. An owner can also revoke one token by its id before it expires:
//! the server keeps the revoked ids ([`RevokedIds`], at most [`MAX_REVOKED`] a workspace) until each
//! token's own expiry. The checks are coarse on purpose: a refusal names its class ([`EmbedDenial`]),
//! never a claim value or the secret.

use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::acl::{MAX_CUSTOM_DATA, valid_custom_data};
use crate::{Secret, b64, tokens};

/// The prefix of an embed token.
pub const PREFIX: &str = "bce_";
/// The longest life of a token, and the default one.
pub const MAX_TTL_SECS: u64 = 24 * 3600;
pub const DEFAULT_TTL_SECS: u64 = 3600;
/// The shortest life of a token.
pub const MIN_TTL_SECS: u64 = 60;
/// Clocks of the replicas that issue and check tokens may differ this much.
const LEEWAY_SECS: u64 = 60;
/// The shortest secret.
pub const MIN_SECRET_BYTES: usize = 32;
/// The longest token read (larger ones are refused before any decoding).
const MAX_TOKEN_BYTES: usize = 8 * 1024;
/// Model roles a token may carry at most, and the longest name.
const MAX_ROLES: usize = 64;
const MAX_NAME: usize = 256;
/// The longest language tag.
const MAX_LANG: usize = 35;
/// The longest token id (`jti`).
const MAX_ID: usize = 64;
/// Revoked token ids a server keeps at most for one workspace (each until its token's expiry, 24 h
/// at most), and for all of them: an owner fills their own workspace's share, not the others'.
pub const MAX_REVOKED: usize = 4096;
pub const MAX_REVOKED_ALL: usize = 8 * MAX_REVOKED;
/// Issued tokens a server lists per workspace at most, and the most bytes of their names.
pub const MAX_ISSUED: usize = 256;
pub const MAX_ISSUED_BYTES: usize = 256 * 1024;
/// What the signature covers before the payload.
const CONTEXT: &str = "bicraft-embed-v1.";

/// The server's embed secret: never printed (`Debug` hides it).
#[derive(Clone, PartialEq, Eq)]
pub struct EmbedKey(Secret);

impl std::fmt::Debug for EmbedKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EmbedKey(<redacted>)")
    }
}

impl EmbedKey {
    /// A key from secret bytes: at least [`MIN_SECRET_BYTES`].
    pub fn new(secret: &[u8]) -> Result<EmbedKey, String> {
        if secret.len() < MIN_SECRET_BYTES {
            return Err(format!(
                "the embed secret must have at least {MIN_SECRET_BYTES} bytes (it has {})",
                secret.len()
            ));
        }
        Ok(EmbedKey(Secret(secret.to_vec())))
    }

    /// The key in a file (trailing white space dropped, as a `Secret` mounted as a file or written
    /// by `echo` ends with a newline). The error names the file, never its content.
    pub fn from_file(path: &Path) -> Result<EmbedKey, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let end = bytes
            .iter()
            .rposition(|b| !b.is_ascii_whitespace())
            .map_or(0, |i| i.saturating_add(1));
        EmbedKey::new(bytes.get(..end).unwrap_or_default()).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// A new random secret (256 bits, hex), to write to the secret file.
    pub fn generate_secret() -> Result<String, String> {
        tokens::random_hex(32)
    }

    fn sign(&self, payload_b64: &str) -> Vec<u8> {
        let key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, &self.0.0);
        let mut msg = String::with_capacity(CONTEXT.len().saturating_add(payload_b64.len()));
        msg.push_str(CONTEXT);
        msg.push_str(payload_b64);
        aws_lc_rs::hmac::sign(&key, msg.as_bytes()).as_ref().to_vec()
    }

    fn verify(&self, payload_b64: &str, sig: &[u8]) -> bool {
        let key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, &self.0.0);
        let mut msg = String::with_capacity(CONTEXT.len().saturating_add(payload_b64.len()));
        msg.push_str(CONTEXT);
        msg.push_str(payload_b64);
        aws_lc_rs::hmac::verify(&key, msg.as_bytes(), sig).is_ok()
    }
}

/// What a frame's reader may export (docs/server/embedding.md, "Export and print"): nothing unless the
/// token says so.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Exports {
    /// The report's pages to a PDF file, and Print.
    pub pdf: bool,
    /// A visual's data (Export data), as the report's export setting allows.
    pub data: bool,
}

impl Exports {
    /// The permissions by name, as a token carries them.
    pub fn names(self) -> Vec<&'static str> {
        [(self.pdf, "pdf"), (self.data, "data")]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .collect()
    }

    /// The permissions named (`None`: an unknown name).
    pub fn from_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<Exports> {
        let mut out = Exports::default();
        for name in names {
            match name {
                "pdf" => out.pdf = true,
                "data" => out.data = true,
                _ => return None,
            }
        }
        Some(out)
    }

    /// Whether the viewer export `action` (`export_pdf`, `print`, `export_data`) is allowed.
    /// Every other export is not, whatever the permissions.
    pub fn allows(self, action: &str) -> bool {
        match action {
            "export_pdf" | "print" => self.pdf,
            "export_data" => self.data,
            _ => false,
        }
    }
}

/// What a token grants: one file of one workspace, read only, through `roles` as `user`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbedGrant {
    pub workspace: String,
    pub file: String,
    pub roles: Vec<String>,
    pub user: Option<String>,
    /// What `CUSTOMDATA()` returns (`None`: blank).
    pub custom_data: Option<String>,
    pub exports: Exports,
    /// The language tag of the words BIcraft writes (`None`: the reader's own language).
    pub lang: Option<String>,
    /// Expiry (Unix seconds).
    pub expires: u64,
    /// The token's id (`jti`), by which an owner revokes it.
    pub id: String,
}

impl EmbedGrant {
    /// What the token grants, as a short stable key (hex SHA-256 of the workspace, the file, the
    /// roles, the user, the custom data and the exports): two tokens with the same scope open the same report
    /// the same way, so a frame handed a renewed token keeps its view (docs/server/embedding.md, "Renewal
    /// in the frame"). Not the language: a renewed token may give another, and the view goes on in it.
    pub fn scope(&self) -> String {
        let doc = json!([
            self.workspace,
            self.file,
            self.roles,
            self.user,
            self.custom_data,
            self.exports.names()
        ])
        .to_string();
        b64::hex(&tokens::digest(&doc))
    }
}

/// A token just signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issued {
    pub token: String,
    /// Expiry (Unix seconds).
    pub expires_at: u64,
    /// Its id (`jti`), by which an owner revokes it.
    pub id: String,
}

/// What to put in a new token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbedRequest {
    pub workspace: String,
    pub file: String,
    pub roles: Vec<String>,
    pub user: Option<String>,
    /// What `CUSTOMDATA()` returns for the token's reader (`None`: blank).
    pub custom_data: Option<String>,
    pub exports: Exports,
    /// The language tag of the words BIcraft writes (`fr-FR`; `None`: the reader's own language).
    pub lang: Option<String>,
    /// The token's life in seconds ([`MIN_TTL_SECS`] to [`MAX_TTL_SECS`]).
    pub ttl_secs: u64,
}

/// Why a token is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedDenial {
    /// Not a token this server signed, malformed, or tampered with: 401.
    Invalid,
    /// Past its expiry, or issued in the future: 401.
    Expired,
    /// Valid, but for another workspace: 403.
    WrongWorkspace,
    /// Valid, but asking more than reader access: 403.
    NotReader,
    /// Valid, but revoked by an owner: 401.
    Revoked,
}

impl EmbedDenial {
    /// The HTTP status the refusal answers with.
    pub fn status(self) -> u16 {
        match self {
            EmbedDenial::Invalid | EmbedDenial::Expired | EmbedDenial::Revoked => 401,
            EmbedDenial::WrongWorkspace | EmbedDenial::NotReader => 403,
        }
    }

    /// A coarse description: no claim value, no secret.
    pub fn describe(self) -> &'static str {
        match self {
            EmbedDenial::Invalid => "invalid embed token",
            EmbedDenial::Expired => "embed token expired",
            EmbedDenial::WrongWorkspace => "this embed token is for another workspace",
            EmbedDenial::NotReader => "an embed token gives reader access only",
            EmbedDenial::Revoked => "embed token revoked",
        }
    }
}

/// Whether a bearer credential is an embed token (by its prefix only).
pub fn is_embed_token(token: &str) -> bool {
    token.starts_with(PREFIX)
}

/// The current Unix time.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A workspace-relative file name a token may name: not empty, at most 1024 bytes, `/`
/// separators, no `..`, `.` or empty segment, no absolute path, no drive, no control character.
fn valid_file(f: &str) -> bool {
    !f.is_empty()
        && f.len() <= 1024
        && !f.starts_with('/')
        && !f.contains('\\')
        && !f.contains(':')
        && !f.chars().any(char::is_control)
        && f.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

/// A token id: 1 to [`MAX_ID`] ASCII letters, digits, `-` or `_`.
pub fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_ID
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn valid_name(s: &str) -> bool {
    !s.trim().is_empty() && s.chars().count() <= MAX_NAME && !s.chars().any(char::is_control)
}

/// A language tag's shape (`fr`, `fr-FR`, `pt_BR`): what `--lang` takes.
fn valid_lang(s: &str) -> bool {
    let mut parts = s.split(['-', '_']);
    s.len() <= MAX_LANG
        && parts
            .next()
            .is_some_and(|p| matches!(p.len(), 2 | 3) && p.bytes().all(|b| b.is_ascii_alphabetic()))
        && parts.all(|p| matches!(p.len(), 1..=8) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Checks a request before it is signed (the issuing command and endpoint).
pub fn check_request(r: &EmbedRequest) -> Result<(), String> {
    if r.workspace.is_empty() || r.workspace.len() > 128 {
        return Err("an embed token needs a workspace".into());
    }
    if !valid_file(&r.file) {
        return Err("the file must be a workspace-relative path (`/` separators, no `..`)".into());
    }
    if !(MIN_TTL_SECS..=MAX_TTL_SECS).contains(&r.ttl_secs) {
        return Err(format!(
            "an embed token lasts {MIN_TTL_SECS} s to {MAX_TTL_SECS} s ({} h)",
            MAX_TTL_SECS / 3600
        ));
    }
    if r.roles.len() > MAX_ROLES || !r.roles.iter().all(|x| valid_name(x)) {
        return Err(format!(
            "at most {MAX_ROLES} model roles, each a name of 1 to {MAX_NAME} characters"
        ));
    }
    if let Some(u) = &r.user {
        if !valid_name(u) {
            return Err(format!("the user is a name of 1 to {MAX_NAME} characters"));
        }
        if r.roles.is_empty() {
            return Err("an effective user needs model roles (`--role`), which apply it".into());
        }
    }
    if let Some(d) = &r.custom_data {
        if !valid_custom_data(d) {
            return Err(format!(
                "the custom data is a text of 1 to {MAX_CUSTOM_DATA} characters, no control character"
            ));
        }
        if r.roles.is_empty() {
            return Err("custom data needs model roles (`--role`), which apply it".into());
        }
    }
    if r.lang.as_deref().is_some_and(|l| !valid_lang(l)) {
        return Err("the language is a language tag (e.g. en-US, fr-FR, de, ja-JP)".into());
    }
    Ok(())
}

/// Signs a token for `r`, issued now.
pub fn issue(key: &EmbedKey, r: &EmbedRequest) -> Result<Issued, String> {
    issue_at(key, r, now_secs())
}

/// [`issue`] at time `now` (tests).
pub fn issue_at(key: &EmbedKey, r: &EmbedRequest, now: u64) -> Result<Issued, String> {
    check_request(r)?;
    let exp = now.saturating_add(r.ttl_secs);
    let jti = tokens::random_hex(16)?;
    let mut payload = json!({
        "v": 1,
        "ws": r.workspace,
        "file": r.file,
        "access": "reader",
        "iat": now,
        "exp": exp,
        "roles": r.roles,
        "user": r.user,
        "jti": jti,
    });
    if let Some(d) = &r.custom_data {
        payload["custom_data"] = json!(d);
    }
    if r.exports != Exports::default() {
        payload["export"] = json!(r.exports.names());
    }
    if let Some(l) = &r.lang {
        payload["lang"] = json!(l);
    }
    let token = sign_payload(key, &payload);
    if token.len() > MAX_TOKEN_BYTES {
        return Err("the roles, the user and the custom data are too long for one embed token".into());
    }
    Ok(Issued {
        token,
        expires_at: exp,
        id: jti,
    })
}

/// Signs any payload (tests build tampered and editor-scoped tokens with it).
pub fn sign_payload(key: &EmbedKey, payload: &Value) -> String {
    let p = b64::encode(payload.to_string().as_bytes());
    let s = b64::encode(&key.sign(&p));
    format!("{PREFIX}{p}.{s}")
}

/// Checks `token` for workspace `workspace` now.
pub fn verify(key: &EmbedKey, token: &str, workspace: &str) -> Result<EmbedGrant, EmbedDenial> {
    verify_at(key, token, workspace, now_secs())
}

/// [`verify`] at time `now`.
pub fn verify_at(key: &EmbedKey, token: &str, workspace: &str, now: u64) -> Result<EmbedGrant, EmbedDenial> {
    use EmbedDenial::{Expired, Invalid, NotReader, WrongWorkspace};
    if token.len() > MAX_TOKEN_BYTES {
        return Err(Invalid);
    }
    let body = token.strip_prefix(PREFIX).ok_or(Invalid)?;
    let (p, s) = body.split_once('.').ok_or(Invalid)?;
    let sig = b64::decode(s).ok_or(Invalid)?;
    // the signature first: nothing of an unsigned payload is read
    if !key.verify(p, &sig) {
        return Err(Invalid);
    }
    let bytes = b64::decode(p).ok_or(Invalid)?;
    let Ok(Value::Object(o)) = serde_json::from_slice::<Value>(&bytes) else {
        return Err(Invalid);
    };
    if o.get("v").and_then(Value::as_u64) != Some(1) {
        return Err(Invalid);
    }
    let text = |k: &str| o.get(k).and_then(Value::as_str);
    let (Some(iat), Some(exp)) = (
        o.get("iat").and_then(Value::as_u64),
        o.get("exp").and_then(Value::as_u64),
    ) else {
        return Err(Invalid);
    };
    if exp <= iat || exp.saturating_sub(iat) > MAX_TTL_SECS {
        return Err(Invalid);
    }
    if now >= exp || iat > now.saturating_add(LEEWAY_SECS) {
        return Err(Expired);
    }
    if text("access") != Some("reader") {
        return Err(NotReader);
    }
    let ws = text("ws").ok_or(Invalid)?;
    if ws != workspace {
        return Err(WrongWorkspace);
    }
    let file = text("file").filter(|f| valid_file(f)).ok_or(Invalid)?;
    let roles = match o.get("roles") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) if a.len() <= MAX_ROLES => a
            .iter()
            .map(|r| r.as_str().filter(|r| valid_name(r)).map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .ok_or(Invalid)?,
        Some(_) => return Err(Invalid),
    };
    let user = match o.get("user") {
        None | Some(Value::Null) => None,
        Some(Value::String(u)) if valid_name(u) && !roles.is_empty() => Some(u.clone()),
        Some(_) => return Err(Invalid),
    };
    let custom_data = match o.get("custom_data") {
        None | Some(Value::Null) => None,
        Some(Value::String(d)) if valid_custom_data(d) && !roles.is_empty() => Some(d.clone()),
        Some(_) => return Err(Invalid),
    };
    let exports = match o.get("export") {
        None | Some(Value::Null) => Exports::default(),
        Some(Value::Array(a)) if a.len() <= 8 => a
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()
            .and_then(Exports::from_names)
            .ok_or(Invalid)?,
        Some(_) => return Err(Invalid),
    };
    let lang = match o.get("lang") {
        None | Some(Value::Null) => None,
        Some(Value::String(l)) if valid_lang(l) => Some(l.clone()),
        Some(_) => return Err(Invalid),
    };
    let id = text("jti").filter(|j| valid_id(j)).ok_or(Invalid)?;
    Ok(EmbedGrant {
        workspace: ws.to_string(),
        file: file.to_string(),
        roles,
        user,
        custom_data,
        exports,
        lang,
        expires: exp,
        id: id.to_string(),
    })
}

/// The ids of revoked tokens, by workspace, each kept until its token's expiry (Unix seconds)
/// and forgotten after it (an expired token is refused anyway). At most [`MAX_REVOKED`] a workspace
/// and [`MAX_REVOKED_ALL`]: past that, a revocation is refused and the secret is rotated instead.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RevokedIds {
    ids: HashMap<(String, String), u64>,
}

impl RevokedIds {
    /// Revokes token `id` of `workspace` until `until`; a token revoked again keeps the later
    /// time. Expired entries are forgotten first. `Err` when the list is full.
    pub fn revoke(&mut self, workspace: &str, id: &str, until: u64, now: u64) -> Result<(), String> {
        if !valid_id(id) {
            return Err("a token id is 1 to 64 letters, digits, `-` or `_`".into());
        }
        self.purge(now);
        let key = (workspace.to_string(), id.to_string());
        if let Some(t) = self.ids.get_mut(&key) {
            *t = (*t).max(until);
            return Ok(());
        }
        let here = self.ids.keys().filter(|(ws, _)| ws == workspace).count();
        if here >= MAX_REVOKED || self.ids.len() >= MAX_REVOKED_ALL {
            return Err(format!(
                "{here} embed tokens of this workspace are revoked already: rotate the embed secret to end \
                 them all"
            ));
        }
        self.ids.insert(key, until);
        Ok(())
    }

    /// Adds what another replica revoked, past the caps if it must (each list is under them):
    /// the workspace and id of the tokens that were not known here.
    pub fn merge(&mut self, other: &RevokedIds, now: u64) -> Vec<(String, String)> {
        self.purge(now);
        let mut new = Vec::new();
        for (key, until) in other.ids.iter().filter(|(_, until)| now < **until) {
            match self.ids.get_mut(key) {
                Some(t) => *t = (*t).max(*until),
                None => {
                    self.ids.insert(key.clone(), *until);
                    new.push(key.clone());
                }
            }
        }
        new
    }

    /// Whether token `id` of `workspace` is revoked at `now`.
    pub fn contains(&self, workspace: &str, id: &str, now: u64) -> bool {
        self.ids
            .get(&(workspace.to_string(), id.to_string()))
            .is_some_and(|until| now < *until)
    }

    /// Forgets the ids whose token expired.
    pub fn purge(&mut self, now: u64) {
        self.ids.retain(|_, until| now < *until);
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The list as JSON (`{"version": 1, "revoked": [{"workspace", "id", "until"}]}`), to keep it
    /// across restarts.
    pub fn to_json(&self) -> Value {
        let mut list: Vec<(&(String, String), &u64)> = self.ids.iter().collect();
        list.sort();
        let list: Vec<Value> = list
            .into_iter()
            .map(|((ws, id), until)| json!({"workspace": ws, "id": id, "until": until}))
            .collect();
        json!({"version": 1, "revoked": list})
    }

    /// The list [`Self::to_json`] wrote, without the entries expired at `now` or malformed, at
    /// most [`MAX_REVOKED_ALL`]; `None` when it is not such a document.
    pub fn from_json(doc: &Value, now: u64) -> Option<RevokedIds> {
        let list = doc.get("revoked")?.as_array()?;
        let mut out = RevokedIds::default();
        for e in list.iter().take(MAX_REVOKED_ALL) {
            let entry = || -> Option<(String, String, u64)> {
                let ws = e.get("workspace")?.as_str()?;
                let id = e.get("id")?.as_str().filter(|i| valid_id(i))?;
                let until = e.get("until")?.as_u64()?;
                (!ws.is_empty() && ws.len() <= 128).then(|| (ws.to_string(), id.to_string(), until))
            };
            if let Some((ws, id, until)) = entry()
                && now < until
            {
                out.ids.insert((ws, id), until);
            }
        }
        Some(out)
    }
}

/// A token a server process issued, as an owner lists it: never the token itself, nor its user
/// name or custom data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedToken {
    /// Its id (`jti`), by which an owner revokes it.
    pub id: String,
    pub file: String,
    pub roles: Vec<String>,
    pub exports: Exports,
    /// Expiry (Unix seconds).
    pub expires: u64,
}

impl IssuedToken {
    fn bytes(&self) -> usize {
        self.roles
            .iter()
            .fold(self.id.len().saturating_add(self.file.len()), |n, r| {
                n.saturating_add(r.len())
            })
    }
}

/// The tokens a server issued, by workspace, newest last, for the owner's list: kept
/// until each expires or is revoked, at most [`MAX_ISSUED`] and [`MAX_ISSUED_BYTES`]
/// a workspace (past that the one that expires first is left out of the list, which says so).
#[derive(Debug, Default)]
pub struct IssuedTokens {
    by_workspace: HashMap<String, Listed>,
}

#[derive(Debug, Default)]
struct Listed {
    tokens: Vec<IssuedToken>,
    /// The latest expiry of a token left out: the list is complete again after it.
    left_out_until: u64,
}

impl IssuedTokens {
    /// Remembers a token just issued for `workspace` at `now`.
    pub fn add(&mut self, workspace: &str, token: IssuedToken, now: u64) {
        let listed = self.by_workspace.entry(workspace.to_string()).or_default();
        listed.tokens.retain(|t| now < t.expires);
        listed.tokens.push(token);
        let mut bytes = listed
            .tokens
            .iter()
            .fold(0usize, |n, t| n.saturating_add(t.bytes()));
        while listed.tokens.len() > MAX_ISSUED || bytes > MAX_ISSUED_BYTES {
            let Some((i, _)) = listed.tokens.iter().enumerate().min_by_key(|(_, t)| t.expires) else {
                break;
            };
            let gone = listed.tokens.remove(i);
            bytes = bytes.saturating_sub(gone.bytes());
            listed.left_out_until = listed.left_out_until.max(gone.expires);
        }
    }

    /// The tokens of `workspace` still valid at `now`, newest first, and whether none was left
    /// out.
    pub fn list(&self, workspace: &str, now: u64) -> (Vec<&IssuedToken>, bool) {
        let Some(listed) = self.by_workspace.get(workspace) else {
            return (Vec::new(), true);
        };
        let tokens = listed.tokens.iter().rev().filter(|t| now < t.expires).collect();
        (tokens, listed.left_out_until <= now)
    }

    /// The list as JSON, to keep it across restarts: what an owner is shown of each token, by
    /// workspace, and until when some were left out. No token, user name or custom data is in it.
    pub fn to_json(&self) -> Value {
        let mut names: Vec<&String> = self.by_workspace.keys().collect();
        names.sort();
        let workspaces: Vec<Value> = names
            .into_iter()
            .filter_map(|ws| {
                let listed = self.by_workspace.get(ws)?;
                let tokens: Vec<Value> = listed
                    .tokens
                    .iter()
                    .map(|t| {
                        json!({"id": t.id, "file": t.file, "roles": t.roles,
                               "exports": t.exports.names(), "expires": t.expires})
                    })
                    .collect();
                Some(json!({"workspace": ws, "tokens": tokens, "left_out_until": listed.left_out_until}))
            })
            .collect();
        json!({"version": 1, "issued": workspaces})
    }

    /// The list [`Self::to_json`] wrote, without the tokens expired at `now` or malformed, under
    /// the caps of [`Self::add`]; `None` when it is not such a document.
    pub fn from_json(doc: &Value, now: u64) -> Option<IssuedTokens> {
        let mut out = IssuedTokens::default();
        for w in doc.get("issued")?.as_array()? {
            let Some(ws) = w.get("workspace").and_then(Value::as_str) else {
                continue;
            };
            let tokens = w.get("tokens").and_then(Value::as_array);
            for t in tokens.into_iter().flatten() {
                let token = || -> Option<IssuedToken> {
                    let names: Vec<&str> = t
                        .get("exports")?
                        .as_array()?
                        .iter()
                        .map(Value::as_str)
                        .collect::<Option<_>>()?;
                    Some(IssuedToken {
                        id: t.get("id")?.as_str().filter(|i| valid_id(i))?.to_string(),
                        file: t.get("file")?.as_str()?.to_string(),
                        roles: t
                            .get("roles")?
                            .as_array()?
                            .iter()
                            .map(|r| r.as_str().map(str::to_string))
                            .collect::<Option<_>>()?,
                        exports: Exports::from_names(names)?,
                        expires: t.get("expires")?.as_u64().filter(|e| now < *e)?,
                    })
                };
                if let Some(t) = token() {
                    out.add(ws, t, now);
                }
            }
            if let Some(until) = w.get("left_out_until").and_then(Value::as_u64)
                && now < until
            {
                let listed = out.by_workspace.entry(ws.to_string()).or_default();
                listed.left_out_until = listed.left_out_until.max(until);
            }
        }
        Some(out)
    }

    /// Adds the tokens another replica issued, under the caps of [`Self::add`]: theirs, then those
    /// only this process knows.
    pub fn merge(&mut self, other: IssuedTokens, now: u64) {
        let mine = std::mem::replace(self, other);
        for (ws, listed) in mine.by_workspace {
            for t in listed.tokens.into_iter().filter(|t| now < t.expires) {
                if self
                    .by_workspace
                    .get(&ws)
                    .is_none_or(|l| l.tokens.iter().all(|x| x.id != t.id))
                {
                    self.add(&ws, t, now);
                }
            }
            let here = self.by_workspace.entry(ws).or_default();
            here.left_out_until = here.left_out_until.max(listed.left_out_until);
        }
    }

    /// Forgets token `id` of `workspace` (revoked).
    pub fn remove(&mut self, workspace: &str, id: &str) {
        if let Some(listed) = self.by_workspace.get_mut(workspace) {
            listed.tokens.retain(|t| t.id != id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> EmbedKey {
        EmbedKey::new(&[7u8; 32]).unwrap()
    }

    fn request() -> EmbedRequest {
        EmbedRequest {
            workspace: "sales".into(),
            file: "Sales.pbix".into(),
            roles: vec!["West".into()],
            user: Some("ana@example.com".into()),
            custom_data: None,
            exports: Exports::default(),
            lang: None,
            ttl_secs: 3600,
        }
    }

    #[test]
    fn a_token_round_trips_and_names_nothing_secret() {
        let Issued {
            token: t,
            expires_at: exp,
            id,
        } = issue_at(&key(), &request(), 1_000_000).unwrap();
        assert!(t.starts_with(PREFIX));
        assert_eq!(exp, 1_003_600);
        let g = verify_at(&key(), &t, "sales", 1_000_100).unwrap();
        assert_eq!(g.id, id);
        assert_eq!(g.file, "Sales.pbix");
        assert_eq!(g.roles, vec!["West".to_string()]);
        assert_eq!(g.user.as_deref(), Some("ana@example.com"));
        // two tokens for the same request differ
        assert_ne!(issue_at(&key(), &request(), 1_000_000).unwrap().token, t);
        assert!(!format!("{:?}", key()).contains("7"));
    }

    /// The custom data is signed with the rest, capped, needs roles to apply it, and is part of
    /// the scope: a token with another text never takes over a view.
    #[test]
    fn custom_data_is_signed_capped_and_part_of_the_scope() {
        let with = |d: Option<&str>| EmbedRequest {
            custom_data: d.map(str::to_string),
            ..request()
        };
        let grant = |d: Option<&str>| {
            let t = issue_at(&key(), &with(d), 1_000_000).unwrap().token;
            (verify_at(&key(), &t, "sales", 1_000_100).unwrap(), t)
        };
        let ((one, token), (two, _), (none, _)) =
            (grant(Some("tenant-1")), grant(Some("tenant-2")), grant(None));
        assert_eq!(one.custom_data.as_deref(), Some("tenant-1"));
        assert_eq!(none.custom_data, None);
        assert_ne!(one.scope(), two.scope());
        assert_ne!(one.scope(), none.scope());
        // another text under the same signature
        let (p, s) = token.trim_start_matches(PREFIX).split_once('.').unwrap();
        let doc: Value = serde_json::from_slice(&b64::decode(p).unwrap()).unwrap();
        let mut other = doc.clone();
        other["custom_data"] = json!("tenant-2");
        let forged = format!("{PREFIX}{}.{s}", b64::encode(other.to_string().as_bytes()));
        assert_eq!(
            verify_at(&key(), &forged, "sales", 1_000_100),
            Err(EmbedDenial::Invalid)
        );
        // never issued, nor taken when signed: empty, too long, a control character, another
        // type, or with no roles to apply it
        let long = "x".repeat(MAX_CUSTOM_DATA + 1);
        for bad in ["", "a\nb", &long] {
            assert!(issue_at(&key(), &with(Some(bad)), 1_000_000).is_err());
        }
        let no_roles = EmbedRequest {
            roles: Vec::new(),
            user: None,
            ..with(Some("tenant-1"))
        };
        assert!(issue_at(&key(), &no_roles, 1_000_000).is_err());
        for (k, v) in [
            ("custom_data", json!("")),
            ("custom_data", json!(long)),
            ("custom_data", json!(["tenant-1"])),
            ("roles", json!([])),
        ] {
            let mut bad = doc.clone();
            bad["user"] = Value::Null;
            bad[k] = v;
            assert_eq!(
                verify_at(&key(), &sign_payload(&key(), &bad), "sales", 1_000_100),
                Err(EmbedDenial::Invalid),
                "{k}"
            );
        }
        // what is issued is always short enough to be taken
        let widest = EmbedRequest {
            roles: (0..64).map(|i| format!("{i:0>250}")).collect(),
            ..with(Some("tenant-1"))
        };
        assert!(issue_at(&key(), &widest, 1_000_000).is_err());
    }

    /// The reader's language travels in the token; one that is no language tag is refused where the token is
    /// made and where it is read, and a renewed token may change it for the same view.
    #[test]
    fn a_token_gives_the_language_of_its_reader() {
        let with = |lang: &str| EmbedRequest {
            lang: Some(lang.into()),
            ..request()
        };
        let grant = |r: &EmbedRequest| {
            let t = issue_at(&key(), r, 1_000_000).unwrap().token;
            verify_at(&key(), &t, "sales", 1_000_100).unwrap()
        };
        assert_eq!(grant(&request()).lang, None);
        assert_eq!(grant(&with("ja-JP")).lang.as_deref(), Some("ja-JP"));
        assert_eq!(grant(&with("ja-JP")).scope(), grant(&with("fr")).scope());
        let long = format!("fr-{}", "a-".repeat(40));
        for bad in [
            "",
            "f",
            "french",
            "fr-",
            "fr\u{0}",
            "../fr",
            "fr;q=1",
            "日本語",
            &long,
        ] {
            assert!(issue_at(&key(), &with(bad), 1_000_000).is_err(), "{bad:?}");
            let t = issue_at(&key(), &with("fr"), 1_000_000).unwrap().token;
            let p = t.trim_start_matches(PREFIX).split_once('.').unwrap().0;
            let mut doc: Value = serde_json::from_slice(&b64::decode(p).unwrap()).unwrap();
            for lang in [json!(bad), json!([bad]), json!(7)] {
                doc["lang"] = lang;
                assert_eq!(
                    verify_at(&key(), &sign_payload(&key(), &doc), "sales", 1_000_100),
                    Err(EmbedDenial::Invalid),
                    "{bad:?}"
                );
            }
        }
    }

    /// Nothing is exported unless the token says so; what it says is signed, checked and part of
    /// the scope.
    #[test]
    fn exports_are_off_unless_signed_into_the_token() {
        let with = |exports: Exports| {
            let r = EmbedRequest { exports, ..request() };
            let t = issue_at(&key(), &r, 1_000_000).unwrap().token;
            (verify_at(&key(), &t, "sales", 1_000_100).unwrap(), t)
        };
        let (none, token) = with(Exports::default());
        assert_eq!(none.exports, Exports::default());
        for action in ["export_pdf", "print", "export_data"] {
            assert!(!none.exports.allows(action), "{action}");
        }
        let pdf = Exports {
            pdf: true,
            data: false,
        };
        let (g, _) = with(pdf);
        assert_eq!(g.exports, pdf);
        assert!(g.exports.allows("export_pdf") && g.exports.allows("print"));
        assert!(!g.exports.allows("export_data"));
        assert_ne!(g.scope(), none.scope());
        // every other export stays refused, whatever the token says
        let (all, _) = with(Exports {
            pdf: true,
            data: true,
        });
        assert!(all.exports.allows("export_data"));
        for action in ["export_png", "document", "convert", "redact", ""] {
            assert!(!all.exports.allows(action), "{action}");
        }
        let p = token.trim_start_matches(PREFIX).split_once('.').unwrap().0;
        let doc: Value = serde_json::from_slice(&b64::decode(p).unwrap()).unwrap();
        for bad in [
            json!("pdf"),
            json!(["pdf", "all"]),
            json!([1]),
            json!(vec!["pdf"; 9]),
        ] {
            let mut d = doc.clone();
            d["export"] = bad.clone();
            assert_eq!(
                verify_at(&key(), &sign_payload(&key(), &d), "sales", 1_000_100),
                Err(EmbedDenial::Invalid),
                "{bad}"
            );
        }
    }

    #[test]
    fn refusals() {
        let t = issue_at(&key(), &request(), 1_000_000).unwrap().token;
        // expired, or issued in the future
        assert_eq!(
            verify_at(&key(), &t, "sales", 1_003_600),
            Err(EmbedDenial::Expired)
        );
        assert_eq!(verify_at(&key(), &t, "sales", 999_000), Err(EmbedDenial::Expired));
        // another workspace
        assert_eq!(
            verify_at(&key(), &t, "hr", 1_000_100),
            Err(EmbedDenial::WrongWorkspace)
        );
        // another secret (rotation)
        let other = EmbedKey::new(&[8u8; 32]).unwrap();
        assert_eq!(
            verify_at(&other, &t, "sales", 1_000_100),
            Err(EmbedDenial::Invalid)
        );
        // a payload changed after signing
        let (p, s) = t.trim_start_matches(PREFIX).split_once('.').unwrap();
        let mut doc: Value = serde_json::from_slice(&b64::decode(p).unwrap()).unwrap();
        doc["file"] = json!("Other.pbix");
        let forged = format!("{PREFIX}{}.{s}", b64::encode(doc.to_string().as_bytes()));
        assert_eq!(
            verify_at(&key(), &forged, "sales", 1_000_100),
            Err(EmbedDenial::Invalid)
        );
        // a signed token asking for editor access
        doc["file"] = json!("Sales.pbix");
        doc["access"] = json!("editor");
        let editor = sign_payload(&key(), &doc);
        assert_eq!(
            verify_at(&key(), &editor, "sales", 1_000_100),
            Err(EmbedDenial::NotReader)
        );
        // a signed token living longer than the cap
        doc["access"] = json!("reader");
        doc["exp"] = json!(1_000_000 + MAX_TTL_SECS + 1);
        let long = sign_payload(&key(), &doc);
        assert_eq!(
            verify_at(&key(), &long, "sales", 1_000_100),
            Err(EmbedDenial::Invalid)
        );
        // garbage
        for bad in ["", "bce_", "bce_.", "bce_x.y", "bct_abc", &"bce_a".repeat(3000)] {
            assert_eq!(
                verify_at(&key(), bad, "sales", 1_000_100),
                Err(EmbedDenial::Invalid),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_revoked_id_is_kept_until_its_tokens_expiry_then_forgotten() {
        let mut r = RevokedIds::default();
        r.revoke("sales", "abc", 2_000, 1_000).unwrap();
        assert!(r.contains("sales", "abc", 1_999));
        // per workspace, per id
        assert!(!r.contains("hr", "abc", 1_500));
        assert!(!r.contains("sales", "abd", 1_500));
        // at the expiry the token is refused as expired: its id is forgotten
        assert!(!r.contains("sales", "abc", 2_000));
        r.revoke("sales", "other", 5_000, 2_000).unwrap();
        assert_eq!(r.len(), 1, "the expired id is purged by the next revocation");
        // kept across a restart, without the expired entries or malformed ones
        let mut doc = r.to_json();
        doc["revoked"].as_array_mut().unwrap().extend([
            json!({"workspace": "sales", "id": "gone", "until": 10}),
            json!({"id": "x y"}),
        ]);
        let back = RevokedIds::from_json(&doc, 2_500).unwrap();
        assert_eq!(back, r);
        assert!(RevokedIds::from_json(&json!({"nope": 1}), 0).is_none());
        // bounded: a full list refuses, until ids expire
        let mut full = RevokedIds::default();
        for i in 0..MAX_REVOKED {
            full.revoke("sales", &format!("id{i}"), 3_000, 1_000).unwrap();
        }
        assert!(full.revoke("sales", "one-more", 3_000, 1_000).is_err());
        // another workspace's owner still revokes, and both lists come back from a file
        let mut both = full.clone();
        both.revoke("hr", "leaked", 3_000, 1_000).unwrap();
        let back = RevokedIds::from_json(&both.to_json(), 1_000).unwrap();
        assert_eq!(back, both);
        // revoking an id already there takes no room
        full.revoke("sales", "id0", 4_000, 1_000).unwrap();
        assert!(full.contains("sales", "id0", 3_500));
        full.revoke("sales", "one-more", 9_000, 3_000).unwrap();
        assert_eq!(full.len(), 2);
        assert!(r.clone().revoke("sales", "not an id", 9, 1).is_err());
    }

    #[test]
    fn issued_tokens_are_listed_newest_first_until_they_expire_within_their_caps() {
        let token = |id: &str, expires: u64| IssuedToken {
            id: id.into(),
            file: "Sales.pbix".into(),
            roles: vec!["West".into()],
            exports: Exports::default(),
            expires,
        };
        let mut l = IssuedTokens::default();
        l.add("sales", token("a", 2_000), 1_000);
        l.add("sales", token("b", 3_000), 1_000);
        l.add("hr", token("c", 3_000), 1_000);
        let ids = |l: &IssuedTokens, ws: &str, now| -> (Vec<String>, bool) {
            let (t, complete) = l.list(ws, now);
            (t.iter().map(|t| t.id.clone()).collect(), complete)
        };
        // per workspace, newest first, expired ones gone
        assert_eq!(ids(&l, "sales", 1_500), (vec!["b".into(), "a".into()], true));
        assert_eq!(ids(&l, "sales", 2_000).0, vec!["b".to_string()]);
        assert!(ids(&l, "other", 1_500).0.is_empty());
        // revoked: gone
        l.remove("sales", "b");
        assert_eq!(ids(&l, "sales", 1_500).0, vec!["a".to_string()]);
        // full: the one that expires first is left out, and the list says so until it would
        // have expired anyway
        for i in 0..MAX_ISSUED {
            l.add("sales", token(&format!("t{i}"), 5_000 + i as u64), 1_000);
        }
        let (all, complete) = ids(&l, "sales", 1_500);
        assert_eq!(all.len(), MAX_ISSUED);
        assert!(!complete && !all.contains(&"a".to_string()));
        assert!(ids(&l, "sales", 2_000).1, "the token left out has expired");
        // the names' bytes are capped too
        let big = IssuedToken {
            file: "f".repeat(1024),
            roles: vec!["r".repeat(1000); 64],
            ..token("big", 9_000)
        };
        let mut l = IssuedTokens::default();
        for _ in 0..8 {
            l.add("sales", big.clone(), 1_000);
        }
        let (t, complete) = l.list("sales", 1_500);
        assert!(t.len() < 8 && !t.is_empty() && !complete, "{}", t.len());
    }

    #[test]
    fn the_scope_names_what_a_token_opens() {
        let a = issue_at(&key(), &request(), 1_000_000).unwrap().token;
        let b = issue_at(&key(), &request(), 1_000_500).unwrap().token;
        let ga = verify_at(&key(), &a, "sales", 1_000_600).unwrap();
        let gb = verify_at(&key(), &b, "sales", 1_000_600).unwrap();
        assert_ne!(ga.id, gb.id);
        assert_eq!(ga.scope(), gb.scope());
        let mut r = request();
        r.roles = vec!["East".into()];
        let c = issue_at(&key(), &r, 1_000_000).unwrap().token;
        let gc = verify_at(&key(), &c, "sales", 1_000_600).unwrap();
        assert_ne!(ga.scope(), gc.scope());
    }

    #[test]
    fn embed_origins_are_checked() {
        for (given, kept) in [
            ("https://portal.example.com", "https://portal.example.com"),
            ("HTTPS://Portal.Example.com/", "https://portal.example.com"),
            ("http://localhost:8080", "http://localhost:8080"),
            ("https://[::1]:8443", "https://[::1]:8443"),
        ] {
            assert_eq!(crate::check_embed_origin(given).as_deref(), Ok(kept), "{given}");
        }
        for bad in [
            "*",
            "https://*",
            "https://*.example.com",
            "portal.example.com",
            "ftp://portal.example.com",
            "https://portal.example.com/app",
            "https://portal.example.com?x",
            "https://user@portal.example.com",
            "https://portal.example.com:0",
            "https://portal.example.com:99999",
            "https://portal.example.com:80x",
            "https://bad_host.example.com",
            "https://[nope]",
            "'self'",
            "https://a.example.com https://b.example.com",
            "https://a.example.com;script-src *",
        ] {
            assert!(crate::check_embed_origin(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn requests_are_checked() {
        let mut r = request();
        r.ttl_secs = MAX_TTL_SECS + 1;
        assert!(check_request(&r).is_err());
        r.ttl_secs = 30;
        assert!(check_request(&r).is_err());
        for f in [
            "",
            "/abs.pbix",
            "../x.pbix",
            "a/../b.pbix",
            "C:/x.pbix",
            "a\\b.pbix",
            "a//b",
        ] {
            let mut r = request();
            r.file = f.into();
            assert!(check_request(&r).is_err(), "{f}");
        }
        let mut r = request();
        r.roles.clear();
        assert!(check_request(&r).is_err(), "a user without roles");
        r.user = None;
        assert!(check_request(&r).is_ok());
        assert!(EmbedKey::new(&[1u8; 31]).is_err());
    }
}
