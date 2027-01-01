//! Sign-in to data sources with an organizational account (G46, G68, G69) or a Salesforce account
//! (G21): `source.sign_in` and `source.sign_out`, and the access tokens the SQL Server, Azure Data
//! Explorer, Analysis Services, Azure Storage, Azure Resource Graph, Web, OData, SharePoint, FHIR and
//! Salesforce connectors send. See
//! docs/dev/sign-in.md.
//!
//! `source.sign_in` starts OAuth 2.0 with Microsoft Entra ID (`bicraft_auth::signin`), or with the
//! login URL of a Salesforce org and the user's own connected app (browser only): in the
//! system browser (authorization code with PKCE, a loopback redirect; the answer carries the
//! page to open) or with a device code (the answer carries the code and the page to type it
//! in), or, where nobody is there to sign in, as a service (`bicraft_auth::service`: the application's own secret or
//! certificate, from the environment). The flow finishes on a thread of its own; `source.settings` shows its state, and `wait`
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
use bicraft_auth::service::{self, Proof};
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
/// The consumer key of the user's Salesforce connected app, when the command does not give one.
pub const SALESFORCE_CLIENT_ID_ENV: &str = "BICRAFT_SALESFORCE_CLIENT_ID";

/// The flow of a service: nobody signs in.
const SERVICE: &str = "service";
/// How long a browser or device sign-in may take.
const FLOW_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// An access token this close to its expiry is renewed first (seconds).
const RENEW_MARGIN: i64 = 120;
/// Most sources signed in at once.
const MAX_SIGN_INS: usize = 200;
/// Longest `wait`.
const MAX_WAIT_SECS: f64 = 600.0;
/// The delegated scopes of the Fabric REST API listing workspaces and their warehouses and
/// lakehouses (Microsoft Learn, Fabric REST API *Scopes*, *List Workspaces*, *List Items*).
const FABRIC_API_SCOPES: &[&str] = &[
    "https://api.fabric.microsoft.com/Workspace.Read.All",
    "https://api.fabric.microsoft.com/Item.Read.All",
];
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
    /// What a service signs in by, again when its access token expires.
    proof: Option<Proof>,
    /// Set to stop the flow's thread; also identifies the flow (a newer sign-in replaces it).
    cancel: Arc<AtomicBool>,
    state: State,
}

#[derive(Default)]
struct Inner {
    /// By (kind `sqlserver` | `kusto` | `azurestorage` | `resourcegraph` | `salesforce` |
    /// `starburst` | `bigquery` | `fhir` | `web`, normalized source).
    entries: HashMap<(String, String), Entry>,
    /// Sources looked up in the store and not found there, so it is not read for every request.
    absent: HashSet<(String, String)>,
    /// How many flows have ended signed in.
    ended: u64,
}

/// The sign-ins of a session, shared with the connectors and the flows' threads.
#[derive(Clone)]
pub struct SignIns {
    inner: Arc<Mutex<Inner>>,
    store: Arc<dyn TokenStore>,
    /// What a service signs in by; `None`: what the environment says ([`Proof::from_env`]).
    service: Option<Proof>,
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
            service: None,
        }
    }

    /// Signs in as a service by `proof`, whatever the environment says.
    pub fn with_service(mut self, proof: Proof) -> Self {
        self.service = Some(proof);
        self
    }

    /// Where the user's secrets are kept.
    pub(crate) fn store(&self) -> Arc<dyn TokenStore> {
        Arc::clone(&self.store)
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
                    proof: None,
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
        enum Again {
            With(Token),
            Service(Proof),
        }
        let (client, again) = {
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
                    match (&e.proof, refresh) {
                        (Some(proof), _) => (e.client.clone(), Again::Service(proof.clone())),
                        (None, Some(r)) => (e.client.clone(), Again::With(r.clone())),
                        (None, None) => {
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
        let (made, service) = match &again {
            Again::With(refresh) => (signin::refresh(&client, refresh), false),
            Again::Service(proof) => (service::sign_in(&client, proof), true),
        };
        match made {
            Ok(t) => {
                let access = t.access.clone();
                self.complete(&key, None, t);
                Some(Ok(access))
            }
            // (the provider may answer the next time: a service asks again)
            Err(e) if service => Some(Err(format!("the service's sign-in to {source} failed: {e}"))),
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
        g.ended = g.ended.saturating_add(u64::from(flow.is_some()));
    }

    /// A sign-in to `source` that ended well in the browser.
    #[cfg(test)]
    pub(crate) fn end_one(&self, source: &str) {
        let key = ("web".to_string(), source.to_string());
        let cancel = Arc::new(AtomicBool::new(false));
        let endpoints = Endpoints::entra(signin::ENTRA_AUTHORITY, signin::ENTRA_DEFAULT_TENANT).unwrap();
        let entry = Entry {
            client: Client::new(endpoints, "app", vec!["scope".into()]).unwrap(),
            flow: "browser",
            remember: false,
            proof: None,
            cancel: Arc::clone(&cancel),
            state: State::Failed("not finished".into()),
        };
        self.lock().entries.insert(key.clone(), entry);
        let tokens = Tokens {
            access: Token::new("t"),
            refresh: None,
            expires_at: i64::MAX,
            account: None,
        };
        self.complete(&key, Some(&cancel), tokens);
    }

    /// How many sign-ins have ended well, in the browser or with a code: what was asked of a source before one may be told now.
    pub(crate) fn ended(&self) -> u64 {
        self.lock().ended
    }

    fn fail(&self, key: &(String, String), flow: &Arc<AtomicBool>, why: String) {
        let mut g = self.lock();
        if let Some(e) = g.entries.get_mut(key)
            && Arc::ptr_eq(flow, &e.cancel)
        {
            e.state = State::Failed(why);
        }
    }

    /// Signs in to a source as a service, in place of its previous sign-in; it is not remembered.
    fn start_service(&self, key: (String, String), client: Client, proof: Proof) -> Result<(), String> {
        let tokens = service::sign_in(&client, &proof).map_err(|e| e.message)?;
        let mut g = self.lock();
        if !g.entries.contains_key(&key) && g.entries.len() >= MAX_SIGN_INS {
            return Err(format!("this session already signs in to {MAX_SIGN_INS} sources"));
        }
        let entry = Entry {
            client,
            flow: SERVICE,
            remember: false,
            proof: Some(proof),
            cancel: Arc::new(AtomicBool::new(false)),
            state: State::SignedIn {
                access: tokens.access,
                expires_at: tokens.expires_at,
                refresh: None,
                account: None,
                not_remembered: None,
            },
        };
        if let Some(old) = g.entries.insert(key.clone(), entry) {
            old.cancel.store(true, Ordering::Relaxed);
        }
        g.absent.remove(&key);
        g.ended = g.ended.saturating_add(1);
        Ok(())
    }

    /// Starts a sign-in, replacing the source's previous one; the flow finishes on its thread.
    fn start(
        &self,
        key: (String, String),
        client: Client,
        device: bool,
        port: u16,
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
            let f = BrowserFlow::start_on(&client, port).map_err(|e| e.message)?;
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
                    proof: None,
                    cancel: Arc::clone(&cancel),
                    state: pending,
                },
            );
            g.absent.remove(&key);
        }
        let me = self.clone();
        let spawned = bicraft_env::threads::let_go(
            std::thread::Builder::new().name("bicraft-sign-in".into()),
            move || {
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
            },
        );
        spawned.map_err(|e| format!("cannot start the sign-in ({e})"))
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
        Some("analysisservices") => {
            let server = str_param(p, "server")?;
            bicraft_xmla::endpoint(server)?;
            return Ok((
                "analysisservices".into(),
                bicraft_xmla::key(server),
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
        Some("salesforce") => {
            let login = crate::salesforce::login_param(p)?;
            return Ok(("salesforce".into(), login.clone(), login));
        }
        // Azure Resource Graph: one source per session, whatever the call
        Some("resourcegraph") => {
            for k in ["server", "account", "url"] {
                if p.get(k).is_some_and(|v| !v.is_null()) {
                    return Err(format!(
                        "`{k}` does not apply to Azure Resource Graph (one source, {})",
                        bicraft_resourcegraph::SOURCE
                    ));
                }
            }
            return Ok((
                "resourcegraph".into(),
                crate::resourcegraph::key(),
                bicraft_resourcegraph::SOURCE.to_string(),
            ));
        }
        // Google BigQuery (Microsoft Entra ID): one source, `GoogleBigQueryAad`, whatever the call
        Some("bigquery") => {
            for k in ["account", "url"] {
                if p.get(k).is_some_and(|v| !v.is_null()) {
                    return Err(format!("`{k}` does not apply to Google BigQuery"));
                }
            }
            if let Some(server) = opt_str(p, "server")?.map(str::trim)
                && !server.is_empty()
                && !server.eq_ignore_ascii_case(bicraft_bigquery::SOURCE_AAD)
            {
                return Err(format!(
                    "Google BigQuery signs in with Microsoft Entra ID for one source, {}",
                    bicraft_bigquery::SOURCE_AAD
                ));
            }
            return Ok((
                "bigquery".into(),
                crate::bigquery::aad_key(),
                bicraft_bigquery::SOURCE_AAD.to_string(),
            ));
        }
        // a FHIR server: by its base URL (`bicraft_fhir::key`), the key its connector asks by
        Some("fhir") => {
            for k in ["server", "account"] {
                if p.get(k).is_some_and(|v| !v.is_null()) {
                    return Err(format!(
                        "`{k}` does not apply to a FHIR server (its base URL is `url`)"
                    ));
                }
            }
            let url = crate::fhir::url_param(p)?;
            return Ok(("fhir".into(), bicraft_fhir::key(url), url.to_string()));
        }
        // Starburst secured by Microsoft Entra ID (StarburstAad.Contents): by host, any port
        Some("starburst") => {
            let server = str_param(p, "server")?;
            bicraft_trino::host(server)?;
            return Ok((
                "starburst".into(),
                bicraft_trino::key(server),
                server.trim().to_string(),
            ));
        }
        Some("web" | "odata" | "sharepoint") => true,
        None => p.get("url").is_some() && p.get("server").is_none(),
        Some(k) => {
            return Err(format!(
                "unknown `kind` `{k}` (expected sqlserver, kusto, analysisservices, azurestorage, resourcegraph, salesforce, starburst, bigquery, fhir, web, odata or sharepoint)"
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
            "redirect_port",
            "remember",
            "wait",
        ],
    )?;
    let (kind, source, given) = source_param(p)?;
    crate::sandbox::require_network(s, "signing in to a data source")?;
    let (device, as_service) = match opt_str(p, "flow")?.map(str::to_ascii_lowercase).as_deref() {
        None | Some("browser") => (false, false),
        Some("device" | "device_code") => (true, false),
        Some(SERVICE) => (false, true),
        Some(f) => {
            return Err(format!(
                "unknown `flow` `{f}` (expected browser, device or service)"
            ));
        }
    };
    let port = match p.get("redirect_port") {
        None | Some(Value::Null) => 0,
        Some(v) => v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n >= 1024)
            .ok_or("`redirect_port` must be a port number from 1024 to 65535")?,
    };
    if kind == "salesforce" {
        if as_service {
            return Err("Salesforce sign-in runs in the browser only (flow: browser)".into());
        }
        return sign_in_salesforce(s, p, &source, device, port);
    }
    let client_id = setting(p, "client_id", CLIENT_ID_ENV, None)?.ok_or_else(|| {
        format!(
            "no application (client) id to sign in with: register a public client application in your \
             organization's Microsoft Entra tenant (redirect URI http://localhost, delegated permissions to \
             the data source) and give its id as `client_id` or in {CLIENT_ID_ENV} (docs/guide/sign-in.md)"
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
            // Fabric's REST API: reading the workspaces and their items (Learn, Fabric REST API
            // scopes); its SQL endpoints take the Azure SQL scope below
            Ok(srv) if srv.host == bicraft_sqlserver::fabric::API_HOST => {
                FABRIC_API_SCOPES.iter().map(|s| (*s).to_string()).collect()
            }
            _ => vec![signin::AZURE_SQL_SCOPE.to_string()],
        },
        // the cluster's own URL is the token's resource (Learn, Kusto REST API authentication)
        None if kind == "kusto" => vec![format!("https://{source}/.default")],
        // Azure Storage's resource, whatever the account (Learn, Authorize with Microsoft Entra ID)
        None if kind == "azurestorage" => vec![AZURE_STORAGE_SCOPE.to_string()],
        // Azure Resource Manager's resource (Learn, Resource Graph REST API: user_impersonation)
        None if kind == "resourcegraph" => vec![bicraft_resourcegraph::token_scope(
            &crate::resourcegraph::settings(s)?.endpoint,
        )?],
        // the coordinator's own Entra application names its scope: there is no default
        None if kind == "starburst" => {
            return Err(
                "give the `scope` of the Starburst coordinator's Microsoft Entra application \
                        (as its administrator registered it, such as api://<application id>/.default)"
                    .into(),
            );
        }
        // the Entra application the Google workforce pool's provider trusts names it: no default
        None if kind == "bigquery" => {
            return Err(
                "give the `scope` of the Microsoft Entra application your Google workforce pool's provider \
                        trusts (its client id, such as api://<application id>/.default)"
                    .into(),
            );
        }
        // a FHIR server's audience is its base URL, its delegated scope user_impersonation
        // (Learn, Power Query connector for FHIR, Authentication)
        None if kind == "fhir" => vec![format!("{source}/user_impersonation")],
        // the Intune Data Warehouse's tokens are for Intune's API, not the feed's host (Learn)
        None if kind == "web" && bicraft_webdata::intune::token_scope(&given).is_some() => {
            vec![bicraft_webdata::intune::TOKEN_SCOPE.to_string()]
        }
        None => vec![signin::default_scope(&given).ok_or("give the `scope` of the source's access token")?],
    };
    let wait = wait_param(p)?;
    let remember = opt_bool(p, "remember")?;
    let key = (kind.clone(), source.clone());
    if as_service {
        if remember == Some(true) {
            return Err(
                "a service's sign-in is not remembered: its secret stays where the environment has it".into(),
            );
        }
        // (an application has a home: no organization of its own answers for "any")
        if ["organizations", "common", "consumers"].contains(&tenant.to_ascii_lowercase().as_str()) {
            return Err(format!(
                "a service signs in to one tenant: give its id or domain as `tenant` or in {TENANT_ENV}"
            ));
        }
        let scopes = match opt_str(p, "scope")?.map(str::trim).filter(|v| !v.is_empty()) {
            Some(_) => scopes,
            None => vec![whole_resource(&scopes)],
        };
        let client = Client::new(Endpoints::entra(&authority, &tenant)?, &client_id, scopes)?;
        let proof = match &s.sign_ins.service {
            Some(proof) => proof.clone(),
            None => Proof::from_env(&|name| bicraft_env::var(name).ok())?,
        };
        s.sign_ins.start_service(key.clone(), client, proof)?;
    } else {
        let client = Client::new(Endpoints::entra(&authority, &tenant)?, &client_id, scopes)?;
        s.sign_ins
            .start(key.clone(), client, device, port, remember.unwrap_or(true))?;
    }
    // one credential per source: the sign-in replaces what source.credentials stored
    match kind.as_str() {
        "sqlserver" => {
            s.sql_credentials.clear(&given);
        }
        "kusto" => {
            s.kusto_tokens.clear(&given);
        }
        "analysisservices" => {
            s.xmla_credentials.clear(&given);
        }
        "azurestorage" => {
            s.azstorage_credentials.clear(&given);
        }
        "resourcegraph" => {
            s.resourcegraph_tokens.clear();
        }
        "starburst" => {
            s.starburst_credentials.clear(&given);
        }
        "bigquery" => {
            s.bigquery_credentials.entra.clear();
        }
        "fhir" => {
            s.fhir_tokens.clear(&given);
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

/// The scope by which an application asks for what it was granted of the resource of `scopes`: delegated
/// permissions, such as a person's, are not its own.
fn whole_resource(scopes: &[String]) -> String {
    let first = scopes.first().map_or("", String::as_str);
    let resource = first.rsplit_once('/').map_or(first, |(r, _)| r);
    format!("{resource}/.default")
}

/// `wait` of `source.sign_in`, in seconds.
fn wait_param(p: &Value) -> Result<f64, String> {
    match p.get("wait") {
        None | Some(Value::Null) => Ok(0.0),
        Some(v) => v
            .as_f64()
            .filter(|w| w.is_finite() && (0.0..=MAX_WAIT_SECS).contains(w))
            .ok_or_else(|| format!("`wait` must be a number of seconds from 0 to {MAX_WAIT_SECS}")),
    }
}

/// `source.sign_in {kind: salesforce, url?, client_id?, scope?, redirect_port?}`: Salesforce's
/// OAuth 2.0 web server flow with PKCE at the login URL's `/services/oauth2/authorize` and
/// `/services/oauth2/token`, for the user's own connected app (its consumer key as `client_id`,
/// no secret; its callback URL `http://localhost:<redirect_port>/`), asking for the `api` scope
/// (and a refresh token) unless `scope` names others.
fn sign_in_salesforce(
    s: &mut Session,
    p: &Value,
    login: &str,
    device: bool,
    port: u16,
) -> Result<Value, String> {
    if device {
        return Err("Salesforce sign-in runs in the browser only (flow: browser)".into());
    }
    for k in ["tenant", "authority", "server", "account"] {
        if p.get(k).is_some_and(|v| !v.is_null()) {
            return Err(format!("`{k}` does not apply to a Salesforce sign-in"));
        }
    }
    let client_id = setting(p, "client_id", SALESFORCE_CLIENT_ID_ENV, None)?.ok_or_else(|| {
        format!(
            "no consumer key to sign in to Salesforce with: create a connected app (or an external client app) \
             in your org with OAuth enabled, the callback URL http://localhost:<port>/, PKCE required, no secret \
             for the web server flow and the scopes api and refresh_token, then give its consumer key as \
             `client_id` (or in {SALESFORCE_CLIENT_ID_ENV}) and the port as `redirect_port` (docs/guide/sign-in.md)"
        )
    })?;
    let scopes: Vec<String> = match opt_str(p, "scope")?.map(str::trim).filter(|v| !v.is_empty()) {
        Some(sc) => sc.split_whitespace().map(str::to_string).collect(),
        None => vec!["api".to_string()],
    };
    let wait = wait_param(p)?;
    let remember = opt_bool(p, "remember")?.unwrap_or(true);
    let (authorize, token) = bicraft_salesforce::oauth_endpoints(login)?;
    let endpoints = Endpoints {
        authorize,
        token,
        device: None,
    };
    let client = Client::new(endpoints, &client_id, scopes)?;
    let key = ("salesforce".to_string(), login.to_string());
    s.sign_ins.start(key.clone(), client, false, port, remember)?;
    // one credential per source: the sign-in replaces the token source.credentials stored
    s.salesforce_tokens.clear(login);
    if wait > 0.0 {
        s.sign_ins.wait(&key, Duration::from_secs_f64(wait));
    }
    let mut v = s
        .sign_ins
        .status("salesforce", login)
        .unwrap_or_else(|| json!({}));
    v["kind"] = json!("salesforce");
    v["source"] = json!(login);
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
