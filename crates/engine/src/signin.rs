//! Sign-in to data sources with an organizational account (G46, G68, G69): `source.sign_in` and
//! `source.sign_out`, and the access tokens the SQL Server, Azure Data Explorer, Azure Storage,
//! Web, OData and SharePoint connectors send. See docs/sign-in.md.
//!
//! `source.sign_in` starts OAuth 2.0 with Microsoft Entra ID (`bicraft_auth::signin`): in the
//! system browser (authorization code with PKCE, a loopback redirect; the answer carries the
//! page to open) or with a device code (the answer carries the code and the page to type it
//! in). The flow finishes on a thread of its own; `source.settings` shows its state, and `wait`
//! blocks the command until it ends. A signed-in source's access token is renewed with its
//! refresh token when it is about to expire. With `remember` (the default) the refresh token and
//! the provider's settings are kept in the user's credential store (`bicraft_auth::signin_store`:
//! the Windows Credential Manager, else an owner-only file), so a later session signs in
//! without asking; `source.sign_out` forgets both.
//!
//! Tokens are never written to a file of the model, the recovery journal, an answer, a log or an
//! error message.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bicraft_auth::oidc::now_secs;
use bicraft_auth::signin::{self, BrowserFlow, Client, DeviceFlow, Endpoints, Token, Tokens};
use bicraft_auth::signin_store::{self, Saved, TokenStore};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// The application (client) id registered in the organization's Entra tenant, when the command
/// does not give one.
pub const CLIENT_ID_ENV: &str = "BICRAFT_SIGNIN_CLIENT_ID";
/// The tenant (id or domain), when the command does not give one (default `organizations`).
pub const TENANT_ENV: &str = "BICRAFT_SIGNIN_TENANT";
/// The authority, when the command does not give one (default Entra's public cloud).
pub const AUTHORITY_ENV: &str = "BICRAFT_SIGNIN_AUTHORITY";

/// How long a browser or device sign-in may take.
const FLOW_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// An access token this close to its expiry is renewed first (seconds).
const RENEW_MARGIN: i64 = 120;
/// Most sources signed in at once.
const MAX_SIGN_INS: usize = 200;
/// Longest `wait`.
const MAX_WAIT_SECS: f64 = 600.0;
/// The access token scope of Azure Storage (Blob and Data Lake), for every account.
const AZURE_STORAGE_SCOPE: &str = "https://storage.azure.com/.default";

/// Where a sign-in stands.
#[derive(Clone)]
enum State {
    Pending {
        authorize_url: Option<String>,
        user_code: Option<String>,
        verification_uri: Option<String>,
        message: Option<String>,
    },
    SignedIn {
        access: Token,
        expires_at: i64,
        refresh: Option<Token>,
        account: Option<String>,
        /// Why the sign-in could not be remembered, when it could not.
        not_remembered: Option<String>,
    },
    Failed(String),
}

struct Entry {
    client: Client,
    flow: &'static str,
    remember: bool,
    /// Set to stop the flow's thread; also identifies the flow (a newer sign-in replaces it).
    cancel: Arc<AtomicBool>,
    state: State,
}

#[derive(Default)]
struct Inner {
    /// By (kind `sqlserver` | `kusto` | `web`, normalized source).
    entries: HashMap<(String, String), Entry>,
    /// Sources looked up in the store and not found there, so it is not read for every request.
    absent: HashSet<(String, String)>,
}

/// The sign-ins of a session, shared with the connectors and the flows' threads.
#[derive(Clone)]
pub struct SignIns {
    inner: Arc<Mutex<Inner>>,
    store: Arc<dyn TokenStore>,
}

impl Default for SignIns {
    fn default() -> Self {
        Self::with_store(signin_store::os_store())
    }
}

impl std::fmt::Debug for SignIns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.lock().entries.len();
        write!(f, "SignIns({n} sources, {})", self.store.describe())
    }
}

/// `key` and its parent paths, longest first (a web source's prefixes), at most 16.
fn prefixes(url: &str) -> Vec<String> {
    let u = bicraft_webdata::auth::normalize(url);
    let mut out = vec![u.clone()];
    let start = u.find("://").map_or(0, |i| i.saturating_add(3));
    let mut cur = u.as_str();
    while out.len() < 16 {
        match cur.rfind('/') {
            Some(i) if i > start => {
                cur = cur.get(..i).unwrap_or("");
                out.push(cur.to_string());
            }
            _ => break,
        }
    }
    out
}

impl SignIns {
    pub fn with_store(store: Arc<dyn TokenStore>) -> Self {
        Self {
            inner: Arc::default(),
            store,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    /// The session's entry for a source, or one loaded from the store (signed in with an expired
    /// access token, renewed at first use). False when there is none.
    fn ensure(&self, key: &(String, String)) -> bool {
        {
            let g = self.lock();
            if g.entries.contains_key(key) {
                return true;
            }
            if g.absent.contains(key) {
                return false;
            }
        }
        let saved = self
            .store
            .load(&signin_store::record_name(&key.0, &key.1))
            .ok()
            .flatten();
        let mut g = self.lock();
        match saved {
            Some(s) if g.entries.len() < MAX_SIGN_INS => {
                g.entries.entry(key.clone()).or_insert(Entry {
                    client: s.client,
                    flow: "remembered",
                    remember: true,
                    cancel: Arc::new(AtomicBool::new(false)),
                    state: State::SignedIn {
                        access: Token::new(""),
                        expires_at: 0,
                        refresh: Some(s.refresh),
                        account: s.account,
                        not_remembered: None,
                    },
                });
                true
            }
            _ => {
                if g.absent.len() < 10_000 {
                    g.absent.insert(key.clone());
                }
                false
            }
        }
    }

    /// The access token of a source: `None` without a sign-in, `Err` when it cannot be used
    /// (pending, failed, or expired and not renewable). Renews it when it is about to expire.
    pub fn access_token(&self, kind: &str, source: &str) -> Option<Result<Token, String>> {
        let key = (kind.to_string(), source.to_string());
        if !self.ensure(&key) {
            return None;
        }
        let (client, refresh) = {
            let g = self.lock();
            let e = g.entries.get(&key)?;
            match &e.state {
                State::SignedIn {
                    access,
                    expires_at,
                    refresh,
                    ..
                } => {
                    if !access.is_empty() && *expires_at > now_secs().saturating_add(RENEW_MARGIN) {
                        return Some(Ok(access.clone()));
                    }
                    match refresh {
                        Some(r) => (e.client.clone(), r.clone()),
                        None => {
                            return Some(Err(format!(
                                "the sign-in to {source} has expired: sign in again (Data source settings)"
                            )));
                        }
                    }
                }
                State::Pending { .. } => {
                    return Some(Err(format!(
                        "the sign-in to {source} is not finished: complete it in the browser, or sign in again"
                    )));
                }
                State::Failed(why) => {
                    return Some(Err(format!(
                        "the sign-in to {source} failed ({why}): sign in again (Data source settings)"
                    )));
                }
            }
        };
        match signin::refresh(&client, &refresh) {
            Ok(t) => {
                let access = t.access.clone();
                self.complete(&key, None, t);
                Some(Ok(access))
            }
            Err(e) => {
                let mut g = self.lock();
                if let Some(entry) = g.entries.get_mut(&key) {
                    entry.state = State::Failed(e.message.clone());
                }
                Some(Err(format!(
                    "the sign-in to {source} has expired and could not be renewed ({e}): sign in again \
                     (Data source settings)"
                )))
            }
        }
    }

    /// The credential of a web request from a sign-in covering its URL (the longest prefix).
    pub fn web_credential(&self, url: &str) -> Option<bicraft_webdata::auth::Credential> {
        use bicraft_webdata::auth::{Credential, Secret};
        let found = prefixes(url)
            .into_iter()
            .find(|p| self.ensure(&("web".to_string(), p.clone())))?;
        Some(match self.access_token("web", &found)? {
            Ok(t) => Credential::Bearer {
                token: Secret::new(t.expose()),
            },
            Err(reason) => Credential::Unavailable { reason },
        })
    }

    /// A flow's result: the entry signs in (when `cancel` is still its flow's), and is
    /// remembered when asked.
    fn complete(&self, key: &(String, String), flow: Option<&Arc<AtomicBool>>, t: Tokens) {
        let mut g = self.lock();
        let Some(e) = g.entries.get_mut(key) else {
            return;
        };
        if flow.is_some_and(|f| !Arc::ptr_eq(f, &e.cancel)) {
            return;
        }
        let (old_refresh, old_account) = match &e.state {
            State::SignedIn { refresh, account, .. } => (refresh.clone(), account.clone()),
            _ => (None, None),
        };
        let refresh = t.refresh.or(old_refresh);
        let account = t.account.or(old_account);
        let mut not_remembered = None;
        if e.remember
            && let Some(r) = &refresh
        {
            let saved = Saved {
                client: e.client.clone(),
                refresh: r.clone(),
                account: account.clone(),
            };
            if let Err(why) = self
                .store
                .save(&signin_store::record_name(&key.0, &key.1), &saved)
            {
                not_remembered = Some(why);
            }
        }
        e.state = State::SignedIn {
            access: t.access,
            expires_at: t.expires_at,
            refresh,
            account,
            not_remembered,
        };
        g.absent.remove(key);
    }

    fn fail(&self, key: &(String, String), flow: &Arc<AtomicBool>, why: String) {
        let mut g = self.lock();
        if let Some(e) = g.entries.get_mut(key)
            && Arc::ptr_eq(flow, &e.cancel)
        {
            e.state = State::Failed(why);
        }
    }

    /// Starts a sign-in, replacing the source's previous one; the flow finishes on its thread.
    fn start(
        &self,
        key: (String, String),
        client: Client,
        device: bool,
        remember: bool,
    ) -> Result<(), String> {
        let cancel = Arc::new(AtomicBool::new(false));
        enum Flow {
            Browser(BrowserFlow),
            Device(DeviceFlow),
        }
        let (flow, pending) = if device {
            let f = DeviceFlow::start(&client).map_err(|e| e.message)?;
            let pending = State::Pending {
                authorize_url: None,
                user_code: Some(f.user_code.clone()),
                verification_uri: Some(f.verification_uri.clone()),
                message: f.message.clone(),
            };
            (Flow::Device(f), pending)
        } else {
            let f = BrowserFlow::start(&client).map_err(|e| e.message)?;
            let pending = State::Pending {
                authorize_url: Some(f.authorize_url.clone()),
                user_code: None,
                verification_uri: None,
                message: None,
            };
            (Flow::Browser(f), pending)
        };
        {
            let mut g = self.lock();
            if !g.entries.contains_key(&key) && g.entries.len() >= MAX_SIGN_INS {
                return Err(format!("this session already signs in to {MAX_SIGN_INS} sources"));
            }
            if let Some(old) = g.entries.get(&key) {
                old.cancel.store(true, Ordering::Relaxed);
            }
            g.entries.insert(
                key.clone(),
                Entry {
                    client: client.clone(),
                    flow: if device { "device" } else { "browser" },
                    remember,
                    cancel: Arc::clone(&cancel),
                    state: pending,
                },
            );
            g.absent.remove(&key);
        }
        let me = self.clone();
        let spawned = std::thread::Builder::new()
            .name("bicraft-sign-in".into())
            .spawn(move || {
                let deadline = Instant::now() + FLOW_TIMEOUT;
                let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match flow {
                    Flow::Browser(f) => f.finish(&client, deadline, &cancel),
                    Flow::Device(f) => f.finish(&client, deadline, &cancel),
                }));
                match run {
                    Ok(Ok(t)) => me.complete(&key, Some(&cancel), t),
                    Ok(Err(e)) => me.fail(&key, &cancel, e.message),
                    Err(_) => me.fail(&key, &cancel, "the sign-in stopped unexpectedly".into()),
                }
            });
        spawned
            .map(|_| ())
            .map_err(|e| format!("cannot start the sign-in ({e})"))
    }

    /// Waits up to `timeout` while the source's sign-in is pending.
    fn wait(&self, key: &(String, String), timeout: Duration) {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            let pending = matches!(
                self.lock().entries.get(key).map(|e| &e.state),
                Some(State::Pending { .. })
            );
            if !pending {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The source's sign-in as JSON (never a token), `None` without one.
    pub fn status(&self, kind: &str, source: &str) -> Option<Value> {
        let key = (kind.to_string(), source.to_string());
        if !self.ensure(&key) {
            return None;
        }
        let g = self.lock();
        let e = g.entries.get(&key)?;
        let mut v = json!({"flow": e.flow, "remember": e.remember});
        match &e.state {
            State::Pending {
                authorize_url,
                user_code,
                verification_uri,
                message,
            } => {
                v["state"] = json!("pending");
                v["authorize_url"] = json!(authorize_url);
                v["user_code"] = json!(user_code);
                v["verification_uri"] = json!(verification_uri);
                v["message"] = json!(message);
            }
            State::SignedIn {
                account,
                expires_at,
                not_remembered,
                ..
            } => {
                v["state"] = json!("signed_in");
                v["account"] = json!(account);
                if *expires_at > 0 {
                    v["expires_in"] = json!(expires_at.saturating_sub(now_secs()).max(0));
                }
                v["not_remembered"] = json!(not_remembered);
            }
            State::Failed(why) => {
                v["state"] = json!("failed");
                v["error"] = json!(why);
            }
        }
        Some(v)
    }

    /// Forgets a source's sign-in, in the session and in the store: (was signed in, was
    /// remembered).
    fn sign_out(&self, key: &(String, String)) -> Result<(bool, bool), String> {
        let had = {
            let mut g = self.lock();
            g.absent.remove(key);
            match g.entries.remove(key) {
                Some(e) => {
                    e.cancel.store(true, Ordering::Relaxed);
                    true
                }
                None => false,
            }
        };
        let saved = self.store.delete(&signin_store::record_name(&key.0, &key.1))?;
        Ok((had, saved))
    }

    /// The sources signed in during this session.
    pub fn sources(&self) -> Vec<(String, String)> {
        let mut v: Vec<_> = self.lock().entries.keys().cloned().collect();
        v.sort();
        v
    }
}

/// The source a command names: (kind, normalized source, the source as given).
fn source_param(p: &Value) -> Result<(String, String, String), String> {
    let web = match opt_str(p, "kind")?.map(str::to_ascii_lowercase).as_deref() {
        Some("sqlserver") => false,
        Some("kusto") => {
            let server = str_param(p, "server")?;
            bicraft_kusto::cluster(server)?;
            return Ok((
                "kusto".into(),
                bicraft_kusto::key(server),
                server.trim().to_string(),
            ));
        }
        Some("azurestorage") => {
            let account = crate::azstorage::account_param(p)?;
            return Ok((
                "azurestorage".into(),
                bicraft_azstorage::key(account),
                account.trim().to_string(),
            ));
        }
        Some("web" | "odata" | "sharepoint") => true,
        None => p.get("url").is_some() && p.get("server").is_none(),
        Some(k) => {
            return Err(format!(
                "unknown `kind` `{k}` (expected sqlserver, kusto, azurestorage, web, odata or sharepoint)"
            ));
        }
    };
    if web {
        let url = str_param(p, "url")?.trim();
        bicraft_webdata::http::check_url(url).map_err(|e| e.message)?;
        if url.len() > 8 * 1024 {
            return Err("`url` is longer than 8192 bytes".into());
        }
        Ok((
            "web".into(),
            bicraft_webdata::auth::normalize(url),
            url.to_string(),
        ))
    } else {
        let server = str_param(p, "server")?;
        bicraft_sqlserver::server::parse(server)?;
        Ok((
            "sqlserver".into(),
            crate::sqlserver::key(server),
            server.trim().to_string(),
        ))
    }
}

/// A setting from the command, else its environment variable, else `default`.
fn setting(p: &Value, key: &str, env: &str, default: Option<&str>) -> Result<Option<String>, String> {
    if let Some(v) = opt_str(p, key)?.map(str::trim).filter(|v| !v.is_empty()) {
        return Ok(Some(v.to_string()));
    }
    Ok(bicraft_env::var(env)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| default.map(str::to_string)))
}

/// `source.sign_in`.
pub(crate) fn sign_in(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "server",
            "account",
            "url",
            "flow",
            "client_id",
            "tenant",
            "authority",
            "scope",
            "remember",
            "wait",
        ],
    )?;
    let (kind, source, given) = source_param(p)?;
    crate::sandbox::require_network(s, "signing in to a data source")?;
    let device = match opt_str(p, "flow")?.map(str::to_ascii_lowercase).as_deref() {
        None | Some("browser") => false,
        Some("device" | "device_code") => true,
        Some(f) => return Err(format!("unknown `flow` `{f}` (expected browser or device)")),
    };
    let client_id = setting(p, "client_id", CLIENT_ID_ENV, None)?.ok_or_else(|| {
        format!(
            "no application (client) id to sign in with: register a public client application in your \
             organization's Microsoft Entra tenant (redirect URI http://localhost, delegated permissions to \
             the data source) and give its id as `client_id` or in {CLIENT_ID_ENV} (docs/sign-in.md)"
        )
    })?;
    let tenant = setting(p, "tenant", TENANT_ENV, Some(signin::ENTRA_DEFAULT_TENANT))?
        .unwrap_or_else(|| signin::ENTRA_DEFAULT_TENANT.to_string());
    let authority = setting(p, "authority", AUTHORITY_ENV, Some(signin::ENTRA_AUTHORITY))?
        .unwrap_or_else(|| signin::ENTRA_AUTHORITY.to_string());
    let scopes: Vec<String> = match opt_str(p, "scope")?.map(str::trim).filter(|v| !v.is_empty()) {
        Some(sc) => sc.split_whitespace().map(str::to_string).collect(),
        // a Dataverse environment's TDS endpoint takes a token for the environment's own URL
        None if kind == "sqlserver" => match bicraft_sqlserver::server::parse(&given) {
            Ok(srv) if bicraft_sqlserver::server::is_dataverse(&srv.host) => {
                vec![format!("https://{}/.default", srv.host)]
            }
            _ => vec![signin::AZURE_SQL_SCOPE.to_string()],
        },
        // the cluster's own URL is the token's resource (Learn, Kusto REST API authentication)
        None if kind == "kusto" => vec![format!("https://{source}/.default")],
        // Azure Storage's resource, whatever the account (Learn, Authorize with Microsoft Entra ID)
        None if kind == "azurestorage" => vec![AZURE_STORAGE_SCOPE.to_string()],
        None => vec![signin::default_scope(&given).ok_or("give the `scope` of the source's access token")?],
    };
    let wait = match p.get("wait") {
        None | Some(Value::Null) => 0.0,
        Some(v) => v
            .as_f64()
            .filter(|w| w.is_finite() && (0.0..=MAX_WAIT_SECS).contains(w))
            .ok_or_else(|| format!("`wait` must be a number of seconds from 0 to {MAX_WAIT_SECS}"))?,
    };
    let remember = opt_bool(p, "remember")?.unwrap_or(true);
    let client = Client::new(Endpoints::entra(&authority, &tenant)?, &client_id, scopes)?;
    let key = (kind.clone(), source.clone());
    s.sign_ins.start(key.clone(), client, device, remember)?;
    // one credential per source: the sign-in replaces what source.credentials stored
    match kind.as_str() {
        "sqlserver" => {
            s.sql_credentials.clear(&given);
        }
        "kusto" => {
            s.kusto_tokens.clear(&given);
        }
        "azurestorage" => {
            s.azstorage_credentials.clear(&given);
        }
        _ => {
            s.web_credentials.clear(&given);
        }
    }
    if wait > 0.0 {
        s.sign_ins.wait(&key, Duration::from_secs_f64(wait));
    }
    let mut v = s.sign_ins.status(&kind, &source).unwrap_or_else(|| json!({}));
    v["kind"] = json!(kind);
    v["source"] = json!(source);
    Ok(v)
}

/// `source.sign_out`.
pub(crate) fn sign_out(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "account", "url"])?;
    let (kind, source, _) = source_param(p)?;
    let (signed_out, forgotten) = s.sign_ins.sign_out(&(kind.clone(), source.clone()))?;
    Ok(json!({"kind": kind, "source": source, "signed_out": signed_out, "forgotten": forgotten}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_prefixes_from_longest() {
        assert_eq!(
            prefixes("https://Contoso.example.com/sites/a/b?x=1"),
            [
                "https://contoso.example.com/sites/a/b",
                "https://contoso.example.com/sites/a",
                "https://contoso.example.com/sites",
                "https://contoso.example.com",
            ]
        );
    }
}
