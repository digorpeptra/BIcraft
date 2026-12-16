//! The Google Analytics connector of the session (G21): its Google access token, held in memory
//! for the session by `source.credentials {kind: googleanalytics}` (never written to a file, a
//! journal, a log or an answer), the connector `allow_connectors: ["googleanalytics"]` registers
//! (`refresh::connectors`), and its Navigator (`source.navigate {kind: googleanalytics}`).
//!
//! Role: connect connector
//!
//! `GoogleAnalytics.Accounts` names no account, so a session holds one token for every call, as
//! for Google BigQuery (`bigquery.rs`): a Google OAuth access token for the `analytics.readonly`
//! scope; without one it reads `BICRAFT_GOOGLE_ANALYTICS_TOKEN`. The token is read when a request
//! is sent. See docs/formats/google-analytics.md.

use std::sync::{Arc, Mutex};

use bicraft_webdata::GoogleAnalyticsConnector;
use bicraft_webdata::auth::Secret;
use bicraft_webdata::google_analytics::{self as ga, Field};
use bicraft_webdata::google_sheets::TokenProvider;
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str};

/// The environment variable holding a token when the session has none.
pub const TOKEN_ENV: &str = "BICRAFT_GOOGLE_ANALYTICS_TOKEN";
/// The environment variable naming another Admin API root (tests, private endpoints).
pub const ADMIN_ROOT_ENV: &str = "BICRAFT_GOOGLE_ANALYTICS_ADMIN_ROOT";
/// The environment variable naming another Data API root (tests, private endpoints).
pub const DATA_ROOT_ENV: &str = "BICRAFT_GOOGLE_ANALYTICS_DATA_ROOT";
/// Most dimensions and measures one Navigator query takes.
const MAX_PICKED: usize = 64;

/// The session's Google Analytics token, shared by its connectors.
#[derive(Clone, Default)]
pub struct GoogleAnalyticsCredentials(Arc<Mutex<Option<Secret>>>);

impl std::fmt::Debug for GoogleAnalyticsCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "GoogleAnalyticsCredentials({})",
            if self.has() { "a token" } else { "none" }
        )
    }
}

impl GoogleAnalyticsCredentials {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Secret>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, t: Secret) {
        *self.slot() = Some(t);
    }

    pub fn clear(&self) -> bool {
        self.slot().take().is_some()
    }

    pub fn has(&self) -> bool {
        self.slot().is_some()
    }

    fn get(&self) -> Option<Secret> {
        self.slot().clone()
    }
}

/// The session's token, else the environment's.
fn token(store: &GoogleAnalyticsCredentials) -> Result<Secret, String> {
    store
        .get()
        .or_else(|| {
            bicraft_env::var(TOKEN_ENV)
                .ok()
                .filter(|t| !t.trim().is_empty())
                .map(|t| Secret::new(t.trim()))
        })
        .ok_or_else(|| {
            format!(
                "no Google Analytics access token: enter one in Get data › Google Analytics \
                 (source.credentials), or set {TOKEN_ENV} in the shell that runs bicraft; it needs the \
                 analytics.readonly scope and is kept in memory only, never stored"
            )
        })
}

/// An API root: the session's, else its environment variable, else Google's.
fn root(given: Option<&String>, env: &str, default: &str) -> String {
    match given {
        Some(r) => r.clone(),
        None => match bicraft_env::var(env) {
            Ok(v) if !v.trim().is_empty() => v,
            _ => default.to_string(),
        },
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<GoogleAnalyticsConnector>, String> {
    crate::sandbox::require_network(s, "the Google Analytics connector")?;
    let roots = s.google_analytics_roots.as_ref();
    let admin = root(roots.map(|r| &r.0), ADMIN_ROOT_ENV, ga::DEFAULT_ADMIN_ROOT);
    let data = root(roots.map(|r| &r.1), DATA_ROOT_ENV, ga::DEFAULT_DATA_ROOT);
    let store = s.google_analytics_credentials.clone();
    let provider: TokenProvider = Arc::new(move || token(&store));
    GoogleAnalyticsConnector::new(bicraft_webdata::Settings::default(), &admin, &data, provider)
        .map(Arc::new)
        .map_err(|e| format!("the Google Analytics API roots: {e}"))
}

/// `source.credentials {kind: googleanalytics, token?, clear?}`: one token for every call
/// (`server`, when given, must be `GoogleAnalytics`: Data source settings names its row so).
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "authentication", "token", "clear"])?;
    if let Some(server) = opt_str(p, "server")?
        && !server.trim().is_empty()
        && !server.trim().eq_ignore_ascii_case(ga::SOURCE)
    {
        return Err(format!(
            "`server` must be {} (GoogleAnalytics.Accounts names no account: one token serves every call)",
            ga::SOURCE
        ));
    }
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.google_analytics_credentials.clear();
        return Ok(
            json!({"kind": "googleanalytics", "server": ga::SOURCE, "stored": false, "cleared": cleared}),
        );
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("token") | Some("organizational") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Google Analytics (expected token: a Google OAuth \
                 access token for the analytics.readonly scope)"
            ));
        }
    }
    let text = match p.get("token") {
        Some(Value::String(t)) => t.trim(),
        _ => return Err("`token` must be text (a Google OAuth access token)".into()),
    };
    // a token travels in an HTTP header: no line breaks or other control characters
    if text.len() > 8192 || text.chars().any(char::is_control) {
        return Err("`token` is longer than 8192 bytes or holds a control character".into());
    }
    if text.is_empty() {
        return Err("`token` is empty".into());
    }
    s.google_analytics_credentials.set(Secret::new(text));
    Ok(json!({"kind": "googleanalytics", "server": ga::SOURCE, "authentication": "token", "stored": true}))
}

/// A list of API names (`dimensions`, `measures`).
fn picked(p: &Value, key: &str) -> Result<Vec<String>, String> {
    let out: Vec<String> = match p.get(key) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| match v {
                Value::String(s)
                    if !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control) =>
                {
                    Ok(s.trim().to_string())
                }
                _ => Err(format!("`{key}` must list API names (text of at most 256 bytes)")),
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(format!("`{key}` must be a list of API names")),
    };
    if out.len() > MAX_PICKED {
        return Err(format!("`{key}` takes at most {MAX_PICKED} names"));
    }
    Ok(out)
}

/// A field as the Navigator lists it.
fn field_json(f: &Field, kind: &str) -> Value {
    let mut v = json!({"id": f.api_name, "name": f.ui_name, "folder": f.category, "kind": kind});
    if !f.kind.is_empty() {
        v["type"] = json!(f.kind);
    }
    v
}

/// `source.navigate {kind: googleanalytics, property?, dimensions?, measures?}`: without
/// `property`, the properties of each account (kind Cube; each names the property to give);
/// with it, the property's dimensions and measures by display folder (`fields`), and as items
/// either one query per field or, given `dimensions` and `measures`, the one query of that view.
pub(crate) fn navigate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "property", "dimensions", "measures"])?;
    let property = opt_str(p, "property")?.map(str::trim).filter(|v| !v.is_empty());
    let (dimensions, measures) = (picked(p, "dimensions")?, picked(p, "measures")?);
    if property.is_none() && (!dimensions.is_empty() || !measures.is_empty()) {
        return Err("`dimensions` and `measures` are a property's: give its `property` id".into());
    }
    let c = connector(s)?;
    let accounts = c.accounts().map_err(|e| e.message)?;
    let mut out = json!({
        "kind": "googleanalytics",
        "server": ga::SOURCE,
        "allow_connectors": ["googleanalytics"],
    });
    let Some(property) = property else {
        let mut items = Vec::new();
        for a in &accounts {
            for pr in &a.properties {
                if items.len() >= bicraft_data::m::navigate::MAX_ITEMS {
                    break;
                }
                items.push(json!({
                    "name": format!("{} › {}", a.display_name, pr.display_name),
                    "kind": "Cube",
                    "account": a.id,
                    "property": pr.id,
                    "m": bicraft_data::m::navigate::google_analytics_query(&a.id, &pr.id, &[], &[]),
                    "hidden": false,
                    "error": format!(
                        "a property is a cube: choose its dimensions and measures (source.navigate {{kind: \
                         googleanalytics, property: \"{}\"}})",
                        pr.id
                    ),
                }));
            }
        }
        out["truncated"] = json!(items.len() >= bicraft_data::m::navigate::MAX_ITEMS);
        out["items"] = json!(items);
        return Ok(out);
    };
    let Some((account, prop)) = accounts
        .iter()
        .find_map(|a| a.properties.iter().find(|x| x.id == property).map(|x| (a, x)))
    else {
        return Err(format!(
            "no Google Analytics property {property} among the accounts the token reaches"
        ));
    };
    let meta = c.metadata(&prop.id).map_err(|e| e.message)?;
    let fields: Vec<Value> = meta
        .dimensions
        .iter()
        .map(|f| field_json(f, "Dimension"))
        .chain(meta.metrics.iter().map(|f| field_json(f, "Measure")))
        .collect();
    let find = |list: &[Field], id: &str, what: &str| -> Result<(String, String), String> {
        list.iter()
            .find(|f| f.api_name == id)
            .map(|f| (f.api_name.clone(), f.ui_name.clone()))
            .ok_or_else(|| format!("property {} has no {what} `{id}`", prop.id))
    };
    let items: Vec<Value> = if dimensions.is_empty() && measures.is_empty() {
        let one = |f: &Field, measure: bool| {
            let pair = [(f.api_name.clone(), f.ui_name.clone())];
            let none: &[(String, String)] = &[];
            let (d, m) = if measure {
                (none, &pair[..])
            } else {
                (&pair[..], none)
            };
            json!({
                "name": f.ui_name,
                "kind": if measure { "Measure" } else { "Dimension" },
                "folder": f.category,
                "m": bicraft_data::m::navigate::google_analytics_query(&account.id, &prop.id, d, m),
                "hidden": false,
            })
        };
        meta.dimensions
            .iter()
            .map(|f| one(f, false))
            .chain(meta.metrics.iter().map(|f| one(f, true)))
            .take(bicraft_data::m::navigate::MAX_ITEMS)
            .collect()
    } else {
        let d: Vec<(String, String)> = dimensions
            .iter()
            .map(|x| find(&meta.dimensions, x, "dimension"))
            .collect::<Result<_, _>>()?;
        let m: Vec<(String, String)> = measures
            .iter()
            .map(|x| find(&meta.metrics, x, "measure"))
            .collect::<Result<_, _>>()?;
        vec![json!({
            "name": if prop.display_name.is_empty() { prop.id.clone() } else { prop.display_name.clone() },
            "kind": "Table",
            "m": bicraft_data::m::navigate::google_analytics_query(&account.id, &prop.id, &d, &m),
            "hidden": false,
        })]
    };
    out["property"] = json!(prop.id);
    out["account"] = json!(account.id);
    out["truncated"] = json!(items.len() >= bicraft_data::m::navigate::MAX_ITEMS);
    out["fields"] = json!(fields);
    out["items"] = json!(items);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_kept_hidden_and_cleared() {
        let mut s = Session::new();
        let r = source_credentials(
            &mut s,
            &json!({"kind": "googleanalytics", "token": "ya29.hunter2"}),
        )
        .unwrap();
        assert_eq!(r["stored"], true);
        assert!(!r.to_string().contains("hunter2"));
        assert!(!format!("{:?}", s.google_analytics_credentials).contains("hunter2"));
        assert!(s.google_analytics_credentials.has());
        for bad in [
            json!({"kind": "googleanalytics"}),
            json!({"kind": "googleanalytics", "token": " "}),
            json!({"kind": "googleanalytics", "token": "a\nb"}),
            json!({"kind": "googleanalytics", "token": "t", "server": "other"}),
            json!({"kind": "googleanalytics", "token": "t", "authentication": "basic"}),
        ] {
            assert!(source_credentials(&mut s, &bad).is_err(), "{bad}");
        }
        let r = source_credentials(&mut s, &json!({"kind": "googleanalytics", "clear": true})).unwrap();
        assert_eq!(r["cleared"], true);
        assert!(!s.google_analytics_credentials.has());
    }
}
