//! Authentication of `bicraft-cli serve` and the workspace ACL (docs/dev/auth.md).
//!
//! Three modes, any combination:
//!
//! - **OIDC / OAuth 2.1 resource server** ([`oidc`]), per the MCP authorization spec (revision
//!   2026-07-28): bearer JWTs from configured issuers, keys found by discovery and JWKS (cached,
//!   refetched on rotation), signature (RS*, PS*, ES256/384, EdDSA; HS* only when explicitly
//!   configured; `none` never), `iss`, `exp`/`nbf`/`iat` with leeway, `aud` bound to this server,
//!   optional required scopes and claims, claims mapped to groups and roles.
//! - **Trusted identity header** ([`proxy`]) from an auth proxy, accepted only from configured
//!   proxy addresses.
//! - **Static API tokens** ([`tokens`]), stored as SHA-256, compared in constant time; the
//!   tokens files are read again when they change ([`Authenticator::reload_tokens`]).
//! - **Opaque access tokens** of an issuer with an introspection endpoint ([`introspect`],
//!   RFC 7662).
//!
//! OIDC access tokens carrying a `cnf` thumbprint are accepted only with that client certificate
//! ([`binding`], RFC 8705), which a trusted TLS-terminating proxy names in a header.
//!
//! An authenticated [`Identity`] then needs a grant in the [`acl::Acl`] for the workspace.
//! Nothing here logs or returns a token or a secret.
//!
//! It also holds the client side of OAuth 2.0 the data source connectors sign in with
//! ([`signin`]: authorization code with PKCE in the browser, device code, refresh) and where
//! those sign-ins are remembered ([`signin_store`]; docs/dev/sign-in.md).
//!
//! L0: no workspace dependency but `bicraft-env`, no async runtime (discovery, JWKS and the
//! token endpoints use a blocking client).

pub mod acl;
pub mod b64;
pub mod binding;
pub mod embed;
pub mod introspect;
pub mod jwk;
pub mod jwt;
pub mod logout;
pub mod oidc;
pub mod proxy;
pub mod scope;
pub mod service;
pub mod signin;
pub mod signin_store;
pub mod tokens;

#[cfg(feature = "fake-provider")]
pub mod fake_provider;

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use serde_json::{Map, Value, json};

pub use acl::{Access, Acl, Grant};
pub use introspect::IntrospectionConfig;
pub use jwk::Alg;
pub use logout::{Ended, ProviderSession};
pub use oidc::{Issuer, IssuerConfig};
pub use proxy::{Cidr, ProxyConfig};
pub use scope::GatewayScope;
pub use tokens::TokenEntry;

/// Where an identity comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Oidc { issuer: String },
    Proxy,
    Token,
}

/// An authenticated caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub source: Source,
    /// The subject claim, the proxy's user header, or the token's name.
    pub subject: String,
    pub email: Option<String>,
    pub groups: Vec<String>,
    pub roles: Vec<String>,
    pub scopes: Vec<String>,
    /// What BIcraft's gateway says of a reader ([`scope`]); it holds for the request that carried
    /// it, so it is not kept between runs ([`Identity::to_json`]).
    pub scope: Option<GatewayScope>,
}

impl Identity {
    /// A short label for logs: the mode and the subject (never a credential).
    pub fn label(&self) -> String {
        match &self.source {
            Source::Oidc { .. } => format!("oidc:{}", self.subject),
            Source::Proxy => format!("proxy:{}", self.subject),
            Source::Token => format!("token:{}", self.subject),
        }
    }

    /// The name `USERPRINCIPALNAME()` and `USERNAME()` return for this identity under model
    /// roles: the one its gateway computed with those roles; else its email when it has one, else
    /// its subject (the OIDC `sub`, the proxy's user header, the API token's name).
    pub fn user_name(&self) -> &str {
        match &self.scope {
            Some(s) if !s.roles.is_empty() => &s.user,
            _ => self.email.as_deref().unwrap_or(&self.subject),
        }
    }

    /// The identity as JSON, to keep it between runs (the viewer's persisted logins).
    pub fn to_json(&self) -> Value {
        let (mode, issuer) = match &self.source {
            Source::Oidc { issuer } => ("oidc", Some(issuer.as_str())),
            Source::Proxy => ("proxy", None),
            Source::Token => ("token", None),
        };
        json!({
            "mode": mode,
            "issuer": issuer,
            "subject": self.subject,
            "email": self.email,
            "groups": self.groups,
            "roles": self.roles,
            "scopes": self.scopes,
        })
    }

    /// The identity [`Identity::to_json`] wrote; `None` for anything else.
    pub fn from_json(v: &Value) -> Option<Identity> {
        let o = v.as_object()?;
        let text = |k: &str| o.get(k).and_then(Value::as_str);
        let list = |k: &str| -> Option<Vec<String>> {
            o.get(k)?
                .as_array()?
                .iter()
                .take(1024)
                .map(|x| x.as_str().map(str::to_string))
                .collect()
        };
        let source = match text("mode")? {
            "oidc" => Source::Oidc {
                issuer: text("issuer")?.to_string(),
            },
            "proxy" => Source::Proxy,
            "token" => Source::Token,
            _ => return None,
        };
        let email = match o.get("email") {
            None | Some(Value::Null) => None,
            Some(e) => Some(e.as_str()?.to_string()),
        };
        Some(Identity {
            source,
            subject: text("subject")?.to_string(),
            email,
            groups: list("groups")?,
            roles: list("roles")?,
            scopes: list("scopes")?,
            scope: None,
        })
    }
}

/// A secret value: never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub Vec<u8>);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// Why a request is not authenticated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Denial {
    /// No credentials (or another scheme than Bearer): 401 with the challenge.
    Missing,
    /// A bearer token that is not valid here: 401 `invalid_token`.
    InvalidToken(&'static str),
    /// A valid token without the required scopes: 403 `insufficient_scope`.
    InsufficientScope(Vec<String>),
    /// A malformed `Authorization` header, or identity headers from an untrusted address: 400
    /// `invalid_request`.
    InvalidRequest(&'static str),
}

/// The whole authentication configuration.
#[derive(Debug, Clone, Default)]
pub struct AuthConfig {
    /// The server's public origin (`https://bicraft.example.com`): resource identifiers,
    /// metadata URLs and the default audience derive from it.
    pub public_url: Option<String>,
    pub issuers: Vec<IssuerConfig>,
    /// `scopes_supported` of the protected resource metadata and the `scope` of challenges.
    /// Default: the issuers' required scopes.
    pub scopes_supported: Vec<String>,
    pub proxy: Option<ProxyConfig>,
    /// Every token: the configuration file's own and the tokens files'.
    pub tokens: Vec<TokenEntry>,
    /// The tokens files and the names of the tokens each gave ([`AuthConfig::add_tokens_file`]):
    /// read again when they change ([`Authenticator::reload_tokens`]).
    pub tokens_files: Vec<(PathBuf, Vec<String>)>,
    pub acl: Acl,
    /// Refuse OIDC access tokens that are not certificate-bound (`cnf`, RFC 8705).
    pub require_bound_tokens: bool,
    /// The server's own TLS verifies client certificates (`--tls-client-ca`): a source of
    /// certificates for bound tokens besides the proxy's header.
    pub tls_client_certs: bool,
    /// The origins allowed to frame the embed page (`--embed-origin`, docs/dev/embedding.md), checked
    /// by [`check_embed_origin`].
    pub embed_origins: Vec<String>,
    /// The secret embed tokens are signed with (`--embed-secret-file`).
    pub embed_key: Option<embed::EmbedKey>,
}

impl AuthConfig {
    /// Whether any mode is configured.
    pub fn any_mode(&self) -> bool {
        !self.issuers.is_empty() || self.proxy.is_some() || !self.tokens.is_empty()
    }

    /// Reads a configuration file (JSON, docs/dev/auth.md, "Configuration"). Relative file names inside it
    /// (`tokens_file`, `hmac_secret_file`) are relative to the file's folder.
    pub fn from_file(path: &Path) -> Result<AuthConfig, String> {
        let doc = read_json(path)?;
        let base = path.parent().unwrap_or(Path::new("."));
        let mut c = AuthConfig::default();
        c.merge_json(&doc, base)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(c)
    }

    /// Adds the settings of a configuration document.
    pub fn merge_json(&mut self, doc: &Value, base: &Path) -> Result<(), String> {
        let o = doc.as_object().ok_or("the auth configuration is a JSON object")?;
        known(
            o,
            &[
                "public_url",
                "oidc",
                "scopes_supported",
                "proxy",
                "tokens",
                "tokens_file",
                "acl",
                "require_bound_tokens",
                "embed_origins",
                "embed_secret_file",
                "comment",
            ],
            "auth configuration",
        )?;
        if let Some(u) = o.get("public_url") {
            self.public_url = Some(as_str(u, "public_url")?.to_string());
        }
        if let Some(list) = o.get("oidc") {
            let list = list.as_array().ok_or("`oidc` is a list of issuers")?;
            for i in list {
                self.issuers.push(issuer_from_json(i, base)?);
            }
        }
        if let Some(s) = o.get("scopes_supported") {
            self.scopes_supported.extend(str_list(s, "scopes_supported")?);
        }
        if let Some(p) = o.get("proxy") {
            self.proxy = Some(proxy_from_json(p)?);
        }
        if let Some(t) = o.get("tokens") {
            self.add_tokens(tokens::parse(t)?)?;
        }
        if let Some(f) = o.get("tokens_file") {
            let path = base.join(as_str(f, "tokens_file")?);
            self.add_tokens_file(&path)?;
        }
        if let Some(r) = o.get("require_bound_tokens") {
            self.require_bound_tokens = r.as_bool().ok_or("`require_bound_tokens` is true or false")?;
        }
        if let Some(e) = o.get("embed_origins") {
            for origin in str_list(e, "embed_origins")? {
                self.embed_origins.push(check_embed_origin(&origin)?);
            }
        }
        if let Some(f) = o.get("embed_secret_file") {
            let path = base.join(as_str(f, "embed_secret_file")?);
            self.embed_key = Some(embed::EmbedKey::from_file(&path)?);
        }
        if let Some(a) = o.get("acl") {
            let a = a.as_array().ok_or("`acl` is a list of grants")?;
            for g in a {
                self.acl.grants.push(Grant::parse_json(g)?);
            }
        }
        Ok(())
    }

    /// Adds the tokens of a tokens file, and remembers the file so that a change to it is read
    /// again while the server runs ([`Authenticator::reload_tokens`]).
    pub fn add_tokens_file(&mut self, path: &Path) -> Result<(), String> {
        let new = load_tokens_file(path)?;
        let names = new.iter().map(|t| t.name.clone()).collect();
        self.add_tokens(new)?;
        self.tokens_files.push((path.to_path_buf(), names));
        Ok(())
    }

    /// Adds tokens, refusing duplicate names or hashes.
    pub fn add_tokens(&mut self, new: Vec<TokenEntry>) -> Result<(), String> {
        for t in new {
            if self
                .tokens
                .iter()
                .any(|e| e.name == t.name || e.sha256 == t.sha256)
            {
                return Err(format!("token `{}` is configured twice", t.name));
            }
            self.tokens.push(t);
        }
        Ok(())
    }
}

/// Reads a tokens file (`{"tokens": [...]}`).
pub fn load_tokens_file(path: &Path) -> Result<Vec<TokenEntry>, String> {
    tokens::parse(&read_json(path)?).map_err(|e| format!("{}: {e}", path.display()))
}

/// The SHA-256 of the tokens files' paths and contents (each read capped like [`read_json`]).
fn tokens_fingerprint(files: &[PathBuf]) -> Result<[u8; 32], String> {
    let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    for f in files {
        let meta = std::fs::metadata(f).map_err(|e| format!("{}: {e}", f.display()))?;
        if meta.len() > 4 * 1024 * 1024 {
            return Err(format!("{}: larger than 4 MiB", f.display()));
        }
        let bytes = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
        ctx.update(f.to_string_lossy().as_bytes());
        ctx.update(&[0]);
        ctx.update(&u64::try_from(bytes.len()).unwrap_or(u64::MAX).to_le_bytes());
        ctx.update(&bytes);
    }
    let mut out = [0u8; 32];
    out.copy_from_slice(ctx.finish().as_ref());
    Ok(out)
}

fn read_json(path: &Path) -> Result<Value, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.len() > 4 * 1024 * 1024 {
        return Err(format!("{}: larger than 4 MiB", path.display()));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: not JSON ({e})", path.display()))
}

fn known(o: &Map<String, Value>, keys: &[&str], what: &str) -> Result<(), String> {
    match o.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(format!("{what}: unknown field `{k}`")),
        None => Ok(()),
    }
}

fn as_str<'a>(v: &'a Value, what: &str) -> Result<&'a str, String> {
    v.as_str().ok_or(format!("`{what}` is a string"))
}

fn str_list(v: &Value, what: &str) -> Result<Vec<String>, String> {
    match v {
        Value::String(s) => Ok(vec![s.clone()]),
        Value::Array(a) => a
            .iter()
            .map(|x| x.as_str().map(str::to_string))
            .collect::<Option<Vec<_>>>()
            .ok_or(format!("`{what}` is a list of strings")),
        _ => Err(format!("`{what}` is a list of strings")),
    }
}

fn number(v: &Value, what: &str) -> Result<u64, String> {
    v.as_u64().ok_or(format!("`{what}` is a non-negative integer"))
}

fn issuer_from_json(v: &Value, base: &Path) -> Result<IssuerConfig, String> {
    let o = v.as_object().ok_or("an OIDC issuer is an object")?;
    known(
        o,
        &[
            "issuer",
            "audiences",
            "jwks_uri",
            "algorithms",
            "hmac_secret_file",
            "hmac_secret_env",
            "leeway_secs",
            "subject_claim",
            "email_claim",
            "groups_claim",
            "roles_claim",
            "role_map",
            "required_scopes",
            "required_claims",
            "jwks_refresh_secs",
            "jwks_min_refetch_secs",
            "advertise",
            "introspection",
            "backchannel_logout_clients",
            "ca_file",
            "comment",
        ],
        "OIDC issuer",
    )?;
    let issuer = o
        .get("issuer")
        .and_then(Value::as_str)
        .ok_or("an OIDC issuer needs `issuer`")?;
    let mut c = IssuerConfig::new(issuer);
    if let Some(a) = o.get("audiences") {
        c.audiences = str_list(a, "audiences")?;
    }
    if let Some(j) = o.get("jwks_uri") {
        c.jwks_uri = Some(as_str(j, "jwks_uri")?.to_string());
    }
    if let Some(a) = o.get("algorithms") {
        c.algorithms = str_list(a, "algorithms")?
            .iter()
            .map(|s| Alg::parse(s).ok_or(format!("unknown or refused algorithm `{s}`")))
            .collect::<Result<_, _>>()?;
    }
    match (o.get("hmac_secret_file"), o.get("hmac_secret_env")) {
        (Some(_), Some(_)) => return Err("give hmac_secret_file or hmac_secret_env, not both".into()),
        (Some(f), None) => {
            let path = base.join(as_str(f, "hmac_secret_file")?);
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let trimmed = trim_ascii_end(&bytes);
            c.hmac_secret = Some(Secret(trimmed.to_vec()));
        }
        (None, Some(e)) => {
            let name = as_str(e, "hmac_secret_env")?;
            let value = std::env::var(name).map_err(|_| format!("hmac_secret_env: `{name}` is not set"))?;
            c.hmac_secret = Some(Secret(value.into_bytes()));
        }
        (None, None) => {}
    }
    if let Some(n) = o.get("leeway_secs") {
        c.leeway_secs = number(n, "leeway_secs")?;
    }
    if let Some(s) = o.get("subject_claim") {
        c.subject_claim = as_str(s, "subject_claim")?.to_string();
    }
    if let Some(s) = o.get("email_claim") {
        c.email_claim = as_str(s, "email_claim")?.to_string();
    }
    for (key, slot) in [
        ("groups_claim", &mut c.groups_claim),
        ("roles_claim", &mut c.roles_claim),
    ] {
        match o.get(key) {
            None => {}
            Some(Value::Null) => *slot = None,
            Some(v) => *slot = Some(as_str(v, key)?.to_string()),
        }
    }
    if let Some(m) = o.get("role_map") {
        let m = m
            .as_object()
            .ok_or("`role_map` maps claim values to role names")?;
        for (k, v) in m {
            c.role_map.insert(k.clone(), str_list(v, "role_map")?);
        }
    }
    if let Some(s) = o.get("required_scopes") {
        c.required_scopes = str_list(s, "required_scopes")?;
    }
    if let Some(m) = o.get("required_claims") {
        let m = m
            .as_object()
            .ok_or("`required_claims` maps claim names to values")?;
        for (k, v) in m {
            c.required_claims
                .push((k.clone(), as_str(v, "required_claims")?.to_string()));
        }
    }
    if let Some(n) = o.get("jwks_refresh_secs") {
        c.jwks_refresh_secs = number(n, "jwks_refresh_secs")?.max(60);
    }
    if let Some(n) = o.get("jwks_min_refetch_secs") {
        c.jwks_min_refetch_secs = number(n, "jwks_min_refetch_secs")?;
    }
    if let Some(a) = o.get("advertise") {
        c.advertise = a.as_bool().ok_or("`advertise` is true or false")?;
    }
    if let Some(i) = o.get("introspection") {
        c.introspection = Some(introspection_from_json(i, base)?);
    }
    if let Some(l) = o.get("backchannel_logout_clients") {
        c.logout_clients = str_list(l, "backchannel_logout_clients")?;
    }
    if let Some(f) = o.get("ca_file") {
        let path = base.join(as_str(f, "ca_file")?);
        let bytes = std::fs::read(&path).map_err(|e| format!("ca_file {}: {e}", path.display()))?;
        c.ca = oidc::certificates(&bytes);
        if c.ca.is_empty() {
            return Err(format!("ca_file {}: no PEM certificate in it", path.display()));
        }
    }
    Ok(c)
}

/// `{"endpoint", "client_id", "client_secret_file" | "client_secret_env", "cache_secs"?}`: the
/// secret is read from a file or a variable, never written in the configuration itself.
fn introspection_from_json(v: &Value, base: &Path) -> Result<IntrospectionConfig, String> {
    let o = v.as_object().ok_or("`introspection` is an object")?;
    known(
        o,
        &[
            "endpoint",
            "client_id",
            "client_secret_file",
            "client_secret_env",
            "cache_secs",
            "jwt",
            "comment",
        ],
        "introspection",
    )?;
    let endpoint = as_str(
        o.get("endpoint").ok_or("introspection needs `endpoint`")?,
        "endpoint",
    )?;
    let client_id = as_str(
        o.get("client_id").ok_or("introspection needs `client_id`")?,
        "client_id",
    )?;
    let secret = match (o.get("client_secret_file"), o.get("client_secret_env")) {
        (Some(f), None) => {
            let path = base.join(as_str(f, "client_secret_file")?);
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            trim_ascii_end(&bytes).to_vec()
        }
        (None, Some(e)) => {
            let name = as_str(e, "client_secret_env")?;
            std::env::var(name)
                .map_err(|_| format!("client_secret_env: `{name}` is not set"))?
                .into_bytes()
        }
        _ => return Err("introspection needs client_secret_file or client_secret_env (one of them)".into()),
    };
    let cache_secs = match o.get("cache_secs") {
        Some(n) => number(n, "cache_secs")?,
        None => 60,
    };
    Ok(IntrospectionConfig {
        endpoint: endpoint.to_string(),
        client_id: client_id.to_string(),
        client_secret: Secret(secret),
        cache_secs,
        jwt: match o.get("jwt") {
            Some(v) => v.as_bool().ok_or("introspection `jwt` is true or false")?,
            None => false,
        },
    })
}

fn trim_ascii_end(b: &[u8]) -> &[u8] {
    let n = b.iter().rev().take_while(|c| c.is_ascii_whitespace()).count();
    b.get(..b.len().saturating_sub(n)).unwrap_or_default()
}

fn proxy_from_json(v: &Value) -> Result<ProxyConfig, String> {
    let o = v.as_object().ok_or("`proxy` is an object")?;
    known(
        o,
        &[
            "trusted",
            "user_header",
            "email_header",
            "groups_header",
            "groups_separator",
            "cert_header",
            "comment",
        ],
        "proxy",
    )?;
    let trusted = str_list(o.get("trusted").unwrap_or(&Value::Null), "proxy.trusted")
        .map_err(|_| "`proxy.trusted` lists the proxy addresses or CIDR ranges".to_string())?
        .iter()
        .map(|s| Cidr::parse(s))
        .collect::<Result<Vec<_>, _>>()?;
    let mut c = ProxyConfig::new(trusted);
    if let Some(h) = o.get("user_header") {
        c.user_header = as_str(h, "user_header")?.to_string();
    }
    for (key, slot) in [
        ("email_header", &mut c.email_header),
        ("groups_header", &mut c.groups_header),
        ("cert_header", &mut c.cert_header),
    ] {
        match o.get(key) {
            None => {}
            Some(Value::Null) => *slot = None,
            Some(v) => *slot = Some(as_str(v, key)?.to_string()),
        }
    }
    if let Some(s) = o.get("groups_separator") {
        c.groups_separator = as_str(s, "groups_separator")?.to_string();
    }
    Ok(c)
}

/// `scheme://host[:port]` with no path, query or fragment.
fn valid_origin(u: &str) -> bool {
    let rest = match u.split_once("://") {
        Some((s, r)) if s.eq_ignore_ascii_case("https") || s.eq_ignore_ascii_case("http") => r,
        _ => return false,
    };
    !rest.is_empty()
        && !rest.contains(['/', '?', '#', '@', ' ', '"', '\\'])
        && rest.bytes().all(|b| b.is_ascii_graphic())
}

/// An origin allowed to frame the embed page (`--embed-origin`, docs/dev/embedding.md), as the
/// `frame-ancestors` source it becomes: `https://` or `http://`, a host name (letters, digits,
/// `-`, `.`) or a bracketed IPv6 address, an optional port 1 to 65535, nothing else (no path, no
/// `*`: a wildcard would let any site under a domain frame the reports). Returned lowercased,
/// without a trailing `/`.
pub fn check_embed_origin(origin: &str) -> Result<String, String> {
    let o = origin.trim().trim_end_matches('/').to_ascii_lowercase();
    let bad = || {
        Err(format!(
            "embed origin `{}` must be https://host[:port] (or http://), with no path and no `*`",
            origin.trim().chars().take(200).collect::<String>()
        ))
    };
    if o.contains('*') || !valid_origin(&o) {
        return bad();
    }
    let rest = o.split_once("://").map(|(_, r)| r).unwrap_or_default();
    let (host, port) = if let Some(v6) = rest.strip_prefix('[') {
        let Some((addr, after)) = v6.split_once(']') else {
            return bad();
        };
        if addr.parse::<std::net::Ipv6Addr>().is_err() {
            return bad();
        }
        (addr, after.strip_prefix(':'))
    } else {
        match rest.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (rest, None),
        }
    };
    let host_ok = !host.is_empty()
        && (rest.starts_with('[')
            || host
                .split('.')
                .all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')));
    let port_ok =
        port.is_none_or(|p| p.parse::<u16>().is_ok_and(|n| n > 0) && p.bytes().all(|b| b.is_ascii_digit()));
    if !host_ok || !port_ok {
        return bad();
    }
    Ok(o)
}

/// Largest header value read for identities (bytes).
const MAX_IDENTITY_HEADER: usize = 4096;

/// The authenticator: configured modes plus the ACL.
pub struct Authenticator {
    public_url: Option<String>,
    issuers: Vec<Issuer>,
    scopes_supported: Vec<String>,
    proxy: Option<ProxyConfig>,
    /// The tokens in use: the fixed ones and the tokens files' (replaced by a reload).
    tokens: RwLock<Vec<TokenEntry>>,
    /// The tokens that come from no tokens file (the configuration file's own list).
    fixed_tokens: Vec<TokenEntry>,
    tokens_files: Vec<PathBuf>,
    /// The fingerprint of the tokens files' contents last read (a reload reads them only when
    /// it changed).
    tokens_seen: Mutex<Option<[u8; 32]>>,
    acl: Acl,
    require_bound_tokens: bool,
    embed_origins: Vec<String>,
    embed_key: Option<embed::EmbedKey>,
}

impl std::fmt::Debug for Authenticator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.summary())
    }
}

impl Authenticator {
    /// Checks the configuration: at least one mode and one grant, valid issuers and proxy.
    pub fn new(config: AuthConfig) -> Result<Self, String> {
        if !config.any_mode() {
            return Err("no authentication mode is configured".into());
        }
        if config.acl.grants.is_empty() {
            return Err(
                "no ACL grant: nobody could open a workspace (add --grant SUBJECT=WORKSPACES, e.g. \
                 --grant 'group:bi-team=*')"
                    .into(),
            );
        }
        let public_url = match config.public_url {
            Some(u) => {
                let u = u.trim_end_matches('/').to_string();
                if !valid_origin(&u) {
                    return Err(format!(
                        "public URL `{u}` must be scheme://host[:port] with no path (https://bicraft.example.com)"
                    ));
                }
                Some(u)
            }
            None => None,
        };
        for i in &config.issuers {
            i.check()?;
        }
        for (n, i) in config.issuers.iter().enumerate() {
            if config
                .issuers
                .iter()
                .skip(n.saturating_add(1))
                .any(|j| j.issuer == i.issuer)
            {
                return Err(format!("OIDC issuer `{}` is configured twice", i.issuer));
            }
        }
        if let Some(p) = &config.proxy {
            p.check()?;
        }
        if config.require_bound_tokens {
            if config.issuers.is_empty() {
                return Err(
                    "--require-bound-tokens needs an OIDC issuer (it applies to OIDC access tokens)".into(),
                );
            }
            if !config.tls_client_certs && !config.proxy.as_ref().is_some_and(|p| p.cert_header.is_some()) {
                return Err(
                    "--require-bound-tokens needs the client certificate: from the server's own TLS \
                     (--tls-client-ca) or from a TLS-terminating proxy (--trusted-proxy with its \
                     certificate header)"
                        .into(),
                );
            }
        }
        let mut scopes = config.scopes_supported;
        if scopes.is_empty() {
            for i in &config.issuers {
                for s in &i.required_scopes {
                    if !scopes.contains(s) {
                        scopes.push(s.clone());
                    }
                }
            }
        }
        if let Some(bad) = scopes.iter().find(|s| !scope_token(s)) {
            return Err(format!("`{bad}` is not a valid scope name"));
        }
        let from_files: Vec<&String> = config.tokens_files.iter().flat_map(|(_, n)| n).collect();
        let fixed_tokens = config
            .tokens
            .iter()
            .filter(|t| !from_files.contains(&&t.name))
            .cloned()
            .collect();
        let tokens_files: Vec<PathBuf> = config.tokens_files.into_iter().map(|(p, _)| p).collect();
        let seen = tokens_fingerprint(&tokens_files).ok();
        Ok(Self {
            public_url,
            issuers: config.issuers.into_iter().map(Issuer::new).collect(),
            scopes_supported: scopes,
            proxy: config.proxy,
            tokens: RwLock::new(config.tokens),
            fixed_tokens,
            tokens_files,
            tokens_seen: Mutex::new(seen),
            acl: config.acl,
            require_bound_tokens: config.require_bound_tokens,
            embed_origins: config.embed_origins,
            embed_key: config.embed_key,
        })
    }

    /// The origins allowed to frame the embed page (docs/dev/embedding.md).
    pub fn embed_origins(&self) -> &[String] {
        &self.embed_origins
    }

    /// The secret embed tokens are signed with, when embed tokens are on.
    pub fn embed_key(&self) -> Option<&embed::EmbedKey> {
        self.embed_key.as_ref()
    }

    /// Whether the API tokens come from files that [`Authenticator::reload_tokens`] watches.
    pub fn has_tokens_files(&self) -> bool {
        !self.tokens_files.is_empty()
    }

    /// Reads the tokens files again when their contents changed since they were last read:
    /// `Ok(Some(n))` when the tokens were replaced (`n` tokens now), `Ok(None)` when nothing
    /// changed. A file that cannot be read or is not a valid tokens file keeps the previous
    /// tokens and gives `Err` (once per change: the same bad contents are not reported again).
    pub fn reload_tokens(&self) -> Result<Option<usize>, String> {
        if self.tokens_files.is_empty() {
            return Ok(None);
        }
        // an unreadable file is fingerprinted by its error, so it is reported once, not on
        // every poll
        let read = tokens_fingerprint(&self.tokens_files);
        let fingerprint = match &read {
            Ok(f) => *f,
            Err(e) => tokens::digest(&format!("error: {e}")),
        };
        {
            let mut seen = self.tokens_seen.lock().unwrap_or_else(|e| e.into_inner());
            if *seen == Some(fingerprint) {
                return Ok(None);
            }
            *seen = Some(fingerprint);
        }
        read?;
        let mut c = AuthConfig {
            tokens: self.fixed_tokens.clone(),
            ..AuthConfig::default()
        };
        for f in &self.tokens_files {
            c.add_tokens_file(f)?;
        }
        let n = c.tokens.len();
        *self.tokens.write().unwrap_or_else(|e| e.into_inner()) = c.tokens;
        Ok(Some(n))
    }

    /// The API token configured under `name` now (`None`: no such token, or a reload of its file
    /// removed it). A browser login made with a token checks it is still the same one.
    pub fn token(&self, name: &str) -> Option<TokenEntry> {
        self.tokens
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|t| t.name == name)
            .cloned()
    }

    pub fn public_url(&self) -> Option<&str> {
        self.public_url.as_deref()
    }

    pub fn has_oidc(&self) -> bool {
        !self.issuers.is_empty()
    }

    /// Header names the server must accept once only (identity headers and `Authorization`).
    pub fn unique_headers(&self) -> Vec<String> {
        let mut v = vec!["authorization".to_string()];
        if let Some(p) = &self.proxy {
            v.extend(p.header_names().iter().map(|h| h.to_ascii_lowercase()));
        }
        v
    }

    /// The modes and counts, for the startup line (no secret).
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if !self.issuers.is_empty() {
            let names: Vec<&str> = self.issuers.iter().map(|i| i.config.issuer.as_str()).collect();
            parts.push(format!("OIDC ({})", names.join(", ")));
        }
        if let Some(p) = &self.proxy {
            parts.push(format!(
                "trusted header {} from {} range(s)",
                p.user_header,
                p.trusted.len()
            ));
        }
        if self.require_bound_tokens {
            parts.push("certificate-bound OIDC tokens required".into());
        }
        let tokens = self.tokens.read().map_or(0, |t| t.len());
        if tokens > 0 || !self.tokens_files.is_empty() {
            parts.push(format!("{tokens} API token(s)"));
        }
        format!("{}; {} ACL grant(s)", parts.join(" + "), self.acl.grants.len())
    }

    /// Fetches every issuer's keys now; the issuers whose keys are unavailable, each with why.
    pub fn prefetch(&self) -> Vec<(String, String)> {
        self.issuers
            .iter()
            .filter(|i| {
                !i.config.algorithms.iter().all(|a| a.is_hmac())
                    && i.introspector.as_ref().is_none_or(|x| x.config.jwt)
            })
            .filter_map(|i| i.prefetch().err().map(|why| (i.config.issuer.clone(), why)))
            .collect()
    }

    /// Authenticates a request from `peer`. `header` reads a request header (case-insensitive);
    /// `resources` are this request's own resource identifiers (the workspace endpoint URL and
    /// the server's public URL), accepted as token audiences. A client certificate comes from the
    /// trusted proxy's header ([`Authenticator::authenticate_with`] for the server's own TLS).
    pub fn authenticate<'h>(
        &self,
        peer: IpAddr,
        header: impl Fn(&str) -> Option<&'h str>,
        resources: &[String],
    ) -> Result<Identity, Denial> {
        self.authenticate_with(peer, binding::ClientCert::Proxy, header, resources)
    }

    /// [`Authenticator::authenticate`], with the client certificate from `cert`.
    pub fn authenticate_with<'h>(
        &self,
        peer: IpAddr,
        cert: binding::ClientCert,
        header: impl Fn(&str) -> Option<&'h str>,
        resources: &[String],
    ) -> Result<Identity, Denial> {
        self.authenticate_session(peer, cert, header, resources)
            .map(|(id, _)| id)
    }

    /// [`Authenticator::authenticate_with`], with the session at its provider an OIDC caller's
    /// token came from: what the caller is given for longer than the token ends with it
    /// ([`Authenticator::has_ended`]).
    pub fn authenticate_session<'h>(
        &self,
        peer: IpAddr,
        cert: binding::ClientCert,
        header: impl Fn(&str) -> Option<&'h str>,
        resources: &[String],
    ) -> Result<(Identity, Option<ProviderSession>), Denial> {
        if let Some(p) = &self.proxy
            && let Some(user) = header(&p.user_header)
        {
            if !p.trusts(peer) {
                return Err(Denial::InvalidRequest(
                    "identity header from an untrusted address",
                ));
            }
            return proxy_identity(p, user, &header).map(|id| (id, None));
        }
        if self
            .proxy
            .as_ref()
            .and_then(|p| p.scope_header.as_deref())
            .and_then(&header)
            .is_some()
        {
            return Err(Denial::InvalidRequest("gateway scope without its identity"));
        }
        let binding = binding::Binding {
            presented: match cert {
                binding::ClientCert::Proxy => self.presented_certificate(peer, &header)?,
                binding::ClientCert::Tls(t) => t,
            },
            required: self.require_bound_tokens,
        };
        let Some(auth) = header("authorization") else {
            return Err(Denial::Missing);
        };
        let token = match bearer(auth) {
            Bearer::Token(t) => t,
            Bearer::OtherScheme => return Err(Denial::Missing),
            Bearer::Malformed => {
                return Err(Denial::InvalidRequest("malformed Authorization header"));
            }
        };
        {
            let list = self.tokens.read().unwrap_or_else(|e| e.into_inner());
            if let Some(e) = tokens::find(&list, token) {
                let id = Identity {
                    source: Source::Token,
                    subject: e.name.clone(),
                    email: None,
                    groups: e.groups.clone(),
                    roles: e.roles.clone(),
                    scopes: Vec::new(),
                    scope: None,
                };
                return Ok((id, None));
            }
        }
        if self.issuers.is_empty() || token.starts_with(tokens::PREFIX) {
            return Err(Denial::InvalidToken("unknown token"));
        }
        let mut audiences: Vec<String> = resources.to_vec();
        if let Some(u) = &self.public_url {
            audiences.push(u.clone());
        }
        let parsed = match jwt::parse(token) {
            Ok(p) => p,
            // not a JWT: an opaque token, for the issuers that introspect theirs
            Err(e) => return self.introspect(token, &audiences, &binding, e),
        };
        let iss = parsed.claims.get("iss").and_then(Value::as_str);
        let Some(issuer) = self
            .issuers
            .iter()
            .find(|i| Some(i.config.issuer.as_str()) == iss)
        else {
            return Err(Denial::InvalidToken(jwt::JwtError::UnknownIssuer.description()));
        };
        let (id, session) = issuer
            .validate(token, &parsed, &audiences, &binding)
            .map_err(|e| Denial::InvalidToken(e.description()))?;
        let required = &issuer.config.required_scopes;
        if !required.iter().all(|s| id.scopes.contains(s)) {
            return Err(Denial::InsufficientScope(required.clone()));
        }
        Ok((id, Some(session)))
    }

    /// An opaque token through the introspection endpoints, issuer by issuer: the first active
    /// answer whose claims pass names the identity. Without an introspecting issuer, the token
    /// is refused as malformed (`not_jwt`).
    fn introspect(
        &self,
        token: &str,
        audiences: &[String],
        binding: &binding::Binding,
        not_jwt: jwt::JwtError,
    ) -> Result<(Identity, Option<ProviderSession>), Denial> {
        let mut why = not_jwt;
        for issuer in &self.issuers {
            match issuer.introspect(token, audiences, binding) {
                None => {}
                Some(Ok((id, session))) => {
                    let required = &issuer.config.required_scopes;
                    if !required.iter().all(|s| id.scopes.contains(s)) {
                        return Err(Denial::InsufficientScope(required.clone()));
                    }
                    return Ok((id, Some(session)));
                }
                Some(Err(e)) => why = e,
            }
        }
        Err(Denial::InvalidToken(why.description()))
    }

    /// Why issuers cannot be asked about tokens (introspection), once for each new reason: what the
    /// callers refused for it are not told.
    pub fn take_troubles(&self) -> Vec<String> {
        self.issuers
            .iter()
            .filter_map(|i| i.introspector.as_ref()?.take_trouble())
            .collect()
    }

    /// Whether some issuer's logout tokens are taken ([`IssuerConfig::logout_clients`]).
    pub fn takes_logouts(&self) -> bool {
        self.issuers.iter().any(|i| !i.config.logout_clients.is_empty())
    }

    /// Takes a provider's logout token (OpenID Connect Back-Channel Logout): the access tokens of
    /// what it ends are refused from now on, and the caller ends what it gave for them. `Err`: why
    /// the token is refused.
    pub fn logout(&self, token: &str) -> Result<Ended, &'static str> {
        let taken = jwt::parse(token).and_then(|parsed| {
            let iss = parsed.claims.get("iss").and_then(Value::as_str);
            self.issuers
                .iter()
                .find(|i| Some(i.config.issuer.as_str()) == iss)
                .ok_or(jwt::JwtError::UnknownIssuer)?
                .logout(&parsed)
        });
        taken.map_err(|e| e.description())
    }

    /// The sessions their providers ended lately, to be kept in a file and shared with other
    /// servers: names of sessions and people at their issuers, never a token.
    pub fn ended_to_json(&self) -> Value {
        let list: Vec<Value> = self
            .issuers
            .iter()
            .flat_map(|i| i.ended.all())
            .map(|e| e.to_json())
            .collect();
        serde_json::json!({"version": 1, "ended": list})
    }

    /// Adds the ended sessions [`Authenticator::ended_to_json`] wrote, here or on another server; an
    /// entry that is malformed or of an issuer that is not configured is left out. `false` when
    /// `doc` is not such a list.
    pub fn merge_ended(&self, doc: &Value) -> bool {
        let Some(list) = doc.get("ended").and_then(Value::as_array) else {
            return false;
        };
        let most = logout::MAX_ENDED.saturating_mul(self.issuers.len());
        let list: Vec<Ended> = list.iter().take(most).filter_map(Ended::from_json).collect();
        for i in &self.issuers {
            let own = list.iter().filter(|e| e.issuer() == i.config.issuer);
            i.ended.merge(own.cloned());
        }
        true
    }

    /// Whether the session `s` ended at its provider, as far as this server was told.
    pub fn has_ended(&self, s: &ProviderSession) -> bool {
        self.issuers
            .iter()
            .any(|i| i.config.issuer == s.issuer && i.has_ended(s))
    }

    /// The client certificate's thumbprint the proxy's certificate header names. The header is
    /// read only from a trusted proxy address (from anyone else it is ignored: a bound token then
    /// finds no certificate); a malformed value from a trusted proxy is a 400.
    fn presented_certificate<'h>(
        &self,
        peer: IpAddr,
        header: &impl Fn(&str) -> Option<&'h str>,
    ) -> Result<Option<binding::Thumbprint>, Denial> {
        let Some(p) = &self.proxy else {
            return Ok(None);
        };
        let Some(value) = p.cert_header.as_deref().and_then(header) else {
            return Ok(None);
        };
        if !p.trusts(peer) {
            return Ok(None);
        }
        binding::header_thumbprint(value).map_err(Denial::InvalidRequest)
    }

    /// The grants.
    pub fn acl(&self) -> &Acl {
        &self.acl
    }

    /// Whether this server applies the scopes of BIcraft's gateway ([`ProxyConfig::scope_header`]).
    pub fn takes_gateway_scope(&self) -> bool {
        self.proxy.as_ref().is_some_and(|p| p.scope_header.is_some())
    }

    /// The access `id` has on `workspace` (`None`: closed; answer as if it did not exist).
    ///
    /// Behind BIcraft's gateway ([`Authenticator::takes_gateway_scope`]) a scope naming model roles
    /// is itself the reader's grant: the gateway puts such a reader in no access group, so a server
    /// that does not read the scope opens nothing. Closed as well, never open without roles: a
    /// reader without a scope, a scope for another workspace, one given to an editor or an owner,
    /// and one beside grants of this server's own that name roles.
    pub fn access(&self, id: &Identity, workspace: &str) -> Option<Access> {
        let granted = self.acl.access(id, workspace);
        if id.source != Source::Proxy || !self.takes_gateway_scope() {
            return granted;
        }
        let edits = granted.is_some_and(|a| a > Access::Reader);
        match &id.scope {
            None => granted.filter(|_| edits),
            Some(s)
                if edits || s.workspace != workspace || !self.acl.model_roles(id, workspace).is_empty() =>
            {
                None
            }
            Some(s) if s.roles.is_empty() => granted,
            Some(_) => Some(Access::Reader),
        }
    }

    /// The model roles a reader `id` reads `workspace` through (its gateway's scope, else
    /// [`Acl::model_roles`]; empty: none).
    pub fn model_roles(&self, id: &Identity, workspace: &str) -> Vec<String> {
        match &id.scope {
            Some(s) => s.roles.clone(),
            None => self.acl.model_roles(id, workspace),
        }
    }

    /// The model roles the grants on `workspace` name ([`Acl::role_lists`]).
    pub fn role_lists(&self, workspace: &str) -> Vec<&[String]> {
        self.acl.role_lists(workspace)
    }

    /// The text `CUSTOMDATA()` returns for a reader `id` of `workspace` (its gateway's scope, else
    /// [`Acl::custom_data`]).
    pub fn custom_data(
        &self,
        id: &Identity,
        workspace: &str,
    ) -> Result<Option<String>, acl::CustomDataConflict> {
        match &id.scope {
            Some(s) => Ok(s.custom_data.clone()),
            None => self.acl.custom_data(id, workspace),
        }
    }

    /// The protected resource metadata (RFC 9728) of `resource`. `None` without an OIDC issuer
    /// (the MCP spec requires at least one authorization server in it).
    pub fn resource_metadata(&self, resource: &str) -> Option<Value> {
        let servers: Vec<&str> = self
            .issuers
            .iter()
            .filter(|i| i.config.advertise)
            .map(|i| i.config.issuer.as_str())
            .collect();
        if servers.is_empty() {
            return None;
        }
        let mut doc = json!({
            "resource": resource,
            "authorization_servers": servers,
            "bearer_methods_supported": ["header"],
            "resource_name": "BIcraft",
        });
        if !self.scopes_supported.is_empty()
            && let Some(o) = doc.as_object_mut()
        {
            o.insert("scopes_supported".into(), json!(self.scopes_supported));
        }
        Some(doc)
    }

    /// The status and `WWW-Authenticate` value for a denial (RFC 6750 §3, RFC 9728 §5.1, MCP
    /// authorization "Error Handling"). `metadata_url` is the resource metadata URL, given when
    /// OIDC is configured.
    pub fn challenge(&self, denial: &Denial, metadata_url: Option<&str>) -> (u16, String) {
        let mut params: Vec<(&str, String)> = Vec::new();
        let status = match denial {
            Denial::Missing => 401,
            Denial::InvalidToken(why) => {
                params.push(("error", "invalid_token".into()));
                params.push(("error_description", (*why).into()));
                401
            }
            Denial::InsufficientScope(scopes) => {
                params.push(("error", "insufficient_scope".into()));
                params.push(("scope", scopes.join(" ")));
                params.push(("error_description", "the token lacks a required scope".into()));
                403
            }
            Denial::InvalidRequest(why) => {
                params.push(("error", "invalid_request".into()));
                params.push(("error_description", (*why).into()));
                400
            }
        };
        let metadata = metadata_url.filter(|_| self.has_oidc());
        match metadata {
            Some(url) => params.insert(0, ("resource_metadata", url.to_string())),
            None => params.insert(0, ("realm", "bicraft".to_string())),
        }
        if matches!(denial, Denial::Missing | Denial::InvalidToken(_))
            && metadata.is_some()
            && !self.scopes_supported.is_empty()
        {
            params.push(("scope", self.scopes_supported.join(" ")));
        }
        let rendered: Vec<String> = params
            .iter()
            .map(|(k, v)| format!("{k}=\"{}\"", quote(v)))
            .collect();
        (status, format!("Bearer {}", rendered.join(", ")))
    }
}

/// RFC 6749 scope token: visible ASCII except `"` and `\`.
fn scope_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b == b'!' || (b'#'..=b'[').contains(&b) || (b']'..=b'~').contains(&b))
}

/// A quoted-string body: `"` and `\` escaped, controls and non-ASCII dropped.
fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            _ => {}
        }
    }
    out
}

/// The SHA-256 of the bearer token an `Authorization` value carries (`None`: another scheme or a
/// malformed value).
pub fn bearer_hash(authorization: &str) -> Option<[u8; 32]> {
    match bearer(authorization) {
        Bearer::Token(t) => Some(tokens::digest(t)),
        Bearer::OtherScheme | Bearer::Malformed => None,
    }
}

enum Bearer<'a> {
    Token(&'a str),
    OtherScheme,
    Malformed,
}

/// `Bearer <token68>` (scheme case-insensitive, RFC 6750 §2.1).
fn bearer(value: &str) -> Bearer<'_> {
    let value = value.trim();
    let (scheme, rest) = match value.split_once([' ', '\t']) {
        Some((s, r)) => (s, r.trim()),
        None => (value, ""),
    };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return Bearer::OtherScheme;
    }
    let token68 =
        |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'+' | b'/' | b'=');
    if rest.is_empty() || rest.len() > jwt::MAX_TOKEN_BYTES || !rest.bytes().all(token68) {
        return Bearer::Malformed;
    }
    Bearer::Token(rest)
}

fn proxy_identity<'h>(
    p: &ProxyConfig,
    user: &str,
    header: &impl Fn(&str) -> Option<&'h str>,
) -> Result<Identity, Denial> {
    let clean = |v: &str| -> Option<String> {
        let v = v.trim();
        (!v.is_empty() && v.len() <= MAX_IDENTITY_HEADER && !v.chars().any(char::is_control))
            .then(|| v.to_string())
    };
    let subject = clean(user).ok_or(Denial::InvalidRequest("empty or invalid identity header"))?;
    let email = p.email_header.as_deref().and_then(header).and_then(clean);
    let groups = p
        .groups_header
        .as_deref()
        .and_then(header)
        .map(|g| {
            g.split(p.groups_separator.as_str())
                .filter_map(clean)
                .take(1024)
                .collect()
        })
        .unwrap_or_default();
    let scope = match p.scope_header.as_deref().and_then(header) {
        None => None,
        Some(v) => Some(GatewayScope::decode(v).ok_or(Denial::InvalidRequest("malformed gateway scope"))?),
    };
    Ok(Identity {
        source: Source::Proxy,
        subject,
        email,
        groups,
        roles: Vec::new(),
        scopes: Vec::new(),
        scope,
    })
}

#[cfg(test)]
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
#[cfg(test)]
mod tests;
