//! The tokens of the Snowflake and Databricks connectors for this session (G58): kept by
//! `source.credentials {kind: snowflake | databricks, server, token}` (or a user and their private key, for
//! Snowflake) in memory only (never
//! written to a file, a journal, a log or an answer), keyed by the account or workspace host, and
//! asked by the connectors at each request before the environment's token (`refresh::connectors`,
//! `BICRAFT_SNOWFLAKE_TOKEN`, `BICRAFT_DATABRICKS_TOKEN`). See docs/formats/data-sources.md,
//! *Snowflake* and *Databricks*.
//! Role: authenticate connector token

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Longest token accepted, in bytes.
const MAX_TOKEN: usize = 16 * 1024;
/// Most hosts a session keeps a token for, per connector.
const MAX_HOSTS: usize = 1000;

/// The Snowflake and Databricks tokens of a session, by normalized host.
#[derive(Clone, Default)]
pub struct CloudTokens {
    snowflake: Arc<Mutex<HashMap<String, bicraft_snowflake::Token>>>,
    databricks: Arc<Mutex<HashMap<String, bicraft_databricks::Token>>>,
    /// Whether a workspace's large results may come through its cloud storage, where it was chosen.
    links: Arc<Mutex<HashMap<String, bool>>>,
}

/// Turns Databricks' large results through cloud storage on or off where nobody chose.
const LINKS_ENV: &str = "BICRAFT_DATABRICKS_EXTERNAL_LINKS";

/// Whether Databricks' large results come through the workspace's cloud storage when neither the command
/// nor the workspace's own setting says: on the user's computer yes, on a server only when who runs it says
/// so, since the rows then come from another host than the workspace.
pub(crate) fn links_by_default(s: &Session) -> bool {
    let set = bicraft_env::var(LINKS_ENV).ok();
    set.and_then(|v| bicraft_data::wire::flag(&v))
        .unwrap_or(s.server_config().is_none())
}

impl std::fmt::Debug for CloudTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "CloudTokens({} Snowflake, {} Databricks hosts)",
            lock(&self.snowflake).len(),
            lock(&self.databricks).len()
        )
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    match m.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    }
}

/// The host a token is kept under: the connector's own reading of `server`.
fn host(kind: &str, server: &str) -> Result<String, String> {
    match kind {
        "snowflake" => bicraft_snowflake::parse_host(server),
        _ => bicraft_databricks::parse_host(server),
    }
}

impl CloudTokens {
    /// Whether a token is kept for `server` of connector `kind` (`snowflake` or `databricks`).
    pub fn has(&self, kind: &str, server: &str) -> bool {
        let Ok(h) = host(kind, server) else {
            return false;
        };
        match kind {
            "snowflake" => lock(&self.snowflake).contains_key(&h),
            "databricks" => lock(&self.databricks).contains_key(&h),
            _ => false,
        }
    }

    /// The choice kept for the Databricks workspace `server`.
    pub fn links(&self, server: &str) -> Option<bool> {
        let h = host("databricks", server).ok()?;
        lock(&self.links).get(&h).copied()
    }

    /// What the Databricks connector asks for a workspace host's choice.
    pub(crate) fn databricks_links(&self) -> bicraft_databricks::HostLinks {
        let map = Arc::clone(&self.links);
        Arc::new(move |h: &str| lock(&map).get(&h.to_ascii_lowercase()).copied())
    }

    /// The hosts a token or a choice is kept for: (kind, host), sorted.
    pub fn list(&self) -> Vec<(&'static str, String)> {
        let mut out: Vec<(&'static str, String)> = lock(&self.snowflake)
            .keys()
            .map(|h| ("snowflake", h.clone()))
            .chain(lock(&self.databricks).keys().map(|h| ("databricks", h.clone())))
            .chain(lock(&self.links).keys().map(|h| ("databricks", h.clone())))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// What the Snowflake connector asks for an account host's token.
    pub(crate) fn snowflake_hosts(&self) -> bicraft_snowflake::HostTokens {
        let map = Arc::clone(&self.snowflake);
        Arc::new(move |h: &str| lock(&map).get(&h.to_ascii_lowercase()).cloned())
    }

    /// What the Databricks connector asks for a workspace host's token.
    pub(crate) fn databricks_hosts(&self) -> bicraft_databricks::HostTokens {
        let map = Arc::clone(&self.databricks);
        Arc::new(move |h: &str| lock(&map).get(&h.to_ascii_lowercase()).cloned())
    }
}

/// `source.credentials {kind: snowflake | databricks, server, token?, authentication?, clear?}`, and for
/// Databricks `external_links?`, alone or with a token.
pub(crate) fn source_credentials(s: &mut Session, p: &Value, kind: &'static str) -> Result<Value, String> {
    let mut known = vec!["kind", "server", "authentication", "token", "clear"];
    match kind {
        "databricks" => known.push("external_links"),
        _ => known.extend(["user", "private_key_file"]),
    }
    allow(p, &known)?;
    let server = str_param(p, "server")?;
    let h = host(kind, server)?;
    let tokens = &s.cloud_tokens;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = match kind {
            "snowflake" => lock(&tokens.snowflake).remove(&h).is_some(),
            _ => {
                let links = lock(&tokens.links).remove(&h).is_some();
                lock(&tokens.databricks).remove(&h).is_some() || links
            }
        };
        return Ok(json!({"kind": kind, "server": h, "stored": false, "cleared": cleared}));
    }
    let method = opt_str(p, "authentication")?.map(str::to_ascii_lowercase);
    let by_key = kind == "snowflake" && method.as_deref() == Some("key_pair");
    match method.as_deref() {
        None | Some("token") => {}
        Some("key_pair") if by_key => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for {kind} (expected token: a {})",
                if kind == "snowflake" {
                    "programmatic access token, or key_pair: a user and their private key"
                } else {
                    "personal access token"
                }
            ));
        }
    }
    let links = opt_bool(p, "external_links")?;
    if let Some(on) = links {
        let mut m = lock(&tokens.links);
        if !m.contains_key(&h) && m.len() >= MAX_HOSTS {
            return Err(format!(
                "this session already keeps {MAX_HOSTS} {kind} workspaces"
            ));
        }
        m.insert(h.clone(), on);
        if p.get("token").is_none_or(Value::is_null) {
            drop(m);
            let stored = tokens.has(kind, &h);
            return Ok(json!({"kind": kind, "server": h, "external_links": on, "stored": stored}));
        }
    }
    if by_key {
        if p.get("token").is_some_and(|t| !t.is_null()) {
            return Err("a key pair takes no `token`: give `user` and `private_key_file`".into());
        }
        let file = str_param(p, "private_key_file")?;
        let pair =
            bicraft_snowflake::Token::from_key_file(str_param(p, "user")?, std::path::Path::new(file))?;
        keep(&tokens.snowflake, &h, pair, kind)?;
        return Ok(json!({"kind": kind, "server": h, "authentication": "key_pair", "stored": true}));
    }
    for name in ["user", "private_key_file"] {
        if p.get(name).is_some_and(|v| !v.is_null()) {
            return Err(format!("`{name}` goes with `authentication`: \"key_pair\""));
        }
    }
    let text = match p.get("token") {
        Some(Value::String(t)) => t.as_str(),
        None | Some(Value::Null) => return Err("`token` must hold the access token".into()),
        Some(_) => return Err("`token` must be text".into()),
    };
    if text.len() > MAX_TOKEN || text.chars().any(char::is_control) {
        return Err(format!(
            "`token` is longer than {MAX_TOKEN} bytes or holds a control character"
        ));
    }
    match kind {
        "snowflake" => {
            let t = bicraft_snowflake::Token::new(text).ok_or("`token` is empty")?;
            keep(&tokens.snowflake, &h, t, kind)?;
        }
        _ => {
            let t = bicraft_databricks::Token::new(text).ok_or("`token` is empty")?;
            keep(&tokens.databricks, &h, t, kind)?;
        }
    }
    let mut out = json!({"kind": kind, "server": h, "authentication": "token", "stored": true});
    if let Some(on) = links {
        out["external_links"] = json!(on);
    }
    Ok(out)
}

/// Keeps `token` for `host`, in place of the one it had.
fn keep<T>(all: &Mutex<HashMap<String, T>>, host: &str, token: T, kind: &str) -> Result<(), String> {
    let mut all = lock(all);
    if all.len() >= MAX_HOSTS && !all.contains_key(host) {
        return Err(format!("this session already keeps {MAX_HOSTS} {kind} tokens"));
    }
    all.insert(host.to_string(), token);
    Ok(())
}

/// Tests of other crates (the UI's kittests): a connector's requests for `host` go to a fake on
/// the loopback `base` (`testsupport/fake_snowflake.rs`, `fake_databricks.rs`); the connectors
/// refuse any other base.
#[cfg(any(test, feature = "fake-endpoints"))]
impl Session {
    pub fn fake_snowflake_endpoint(&mut self, host: &str, base: &str) {
        let settings = bicraft_snowflake::Settings {
            poll_initial: std::time::Duration::from_millis(5),
            poll_max: std::time::Duration::from_millis(20),
            retry_delay: std::time::Duration::from_millis(1),
            ..bicraft_snowflake::Settings::default()
        };
        self.snowflake_test_endpoint = Some((host.to_string(), base.to_string(), settings));
    }

    pub fn fake_databricks_endpoint(&mut self, host: &str, base: &str) {
        self.test_endpoint = Some(crate::refresh::TestEndpoint {
            host: host.to_string(),
            base: base.to_string(),
            settings: bicraft_databricks::Settings {
                poll_initial: std::time::Duration::from_millis(5),
                poll_max: std::time::Duration::from_millis(20),
                retry_delay: std::time::Duration::from_millis(1),
                ..bicraft_databricks::Settings::default()
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_kept_by_host_and_never_shown() {
        let mut s = Session::new();
        let set = |s: &mut Session, kind, p: Value| source_credentials(s, &p, kind);
        let r = set(
            &mut s,
            "snowflake",
            json!({"server": "https://Acct.snowflakecomputing.com/", "token": "pat-hunter2"}),
        )
        .unwrap();
        assert_eq!(r["server"], "acct.snowflakecomputing.com");
        assert!(!r.to_string().contains("hunter2"));
        assert!(s.cloud_tokens.has("snowflake", "ACCT.snowflakecomputing.com"));
        assert!(!s.cloud_tokens.has("databricks", "acct.snowflakecomputing.com"));
        assert!((s.cloud_tokens.snowflake_hosts())("acct.snowflakecomputing.com").is_some());
        assert!(!format!("{:?}", s.cloud_tokens).contains("hunter2"));
        for (kind, p) in [
            ("snowflake", json!({"server": "evil.example", "token": "t"})),
            (
                "snowflake",
                json!({"server": "a.snowflakecomputing.com", "token": " "}),
            ),
            ("snowflake", json!({"server": "a.snowflakecomputing.com"})),
            (
                "snowflake",
                json!({"server": "a.snowflakecomputing.com", "token": "t", "user": "u"}),
            ),
            (
                "snowflake",
                json!({"server": "a.snowflakecomputing.com", "authentication": "key_pair", "user": "u",
                       "private_key_file": "/no/such/file"}),
            ),
            (
                "databricks",
                json!({"server": "h.example.com", "authentication": "key_pair", "user": "u",
                       "private_key_file": "/no/such/file"}),
            ),
            ("databricks", json!({"server": "h.example.com/x", "token": "t"})),
            ("databricks", json!({"server": "h.example.com", "token": "a\nb"})),
            (
                "databricks",
                json!({"server": "h.example.com", "token": "t", "authentication": "oauth"}),
            ),
            (
                "databricks",
                json!({"server": "h.example.com", "token": "t", "user": "u"}),
            ),
        ] {
            assert!(set(&mut s, kind, p.clone()).is_err(), "{p}");
        }
        let r = set(
            &mut s,
            "snowflake",
            json!({"server": "acct.snowflakecomputing.com", "clear": true}),
        )
        .unwrap();
        assert_eq!(r["cleared"], true);
        assert!(s.cloud_tokens.list().is_empty());
    }
}
