//! The Smartsheet connector of the session (G21): its Smartsheet access token, held in memory for
//! the session by `source.credentials {kind: smartsheet}` (never written to a file, a journal, a
//! log or an answer), the connector `allow_connectors: ["smartsheet"]` registers
//! (`refresh::connectors`), and its Navigator (`source.navigate {kind: smartsheet}`).
//!
//! Role: connect connector
//!
//! Power BI Desktop signs in to Smartsheet with OAuth through an app registration BIcraft cannot
//! share, so a session takes a Smartsheet API access token instead: one for every call, as
//! `SmartsheetGlobal.Contents` names a region, not an account; without one it reads
//! `BICRAFT_SMARTSHEET_TOKEN`. The token is read when a request is sent. See
//! docs/formats/smartsheet.md.

use std::sync::{Arc, Mutex};

use bicraft_webdata::SmartsheetConnector;
use bicraft_webdata::auth::Secret;
use bicraft_webdata::google_sheets::TokenProvider;
use bicraft_webdata::smartsheet::{self as sm, ItemKind};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str};

/// The environment variable holding a token when the session has none.
pub const TOKEN_ENV: &str = "BICRAFT_SMARTSHEET_TOKEN";
/// Most levels of `within`.
const MAX_DEPTH: usize = 64;

/// The session's Smartsheet token, shared by its connectors.
#[derive(Clone, Default)]
pub struct SmartsheetCredentials(Arc<Mutex<Option<Secret>>>);

impl std::fmt::Debug for SmartsheetCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "SmartsheetCredentials({})",
            if self.has() { "a token" } else { "none" }
        )
    }
}

impl SmartsheetCredentials {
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
fn token(store: &SmartsheetCredentials) -> Result<Secret, String> {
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
                "no Smartsheet access token: give one with source.credentials {{kind: smartsheet, token}}, \
                 or set {TOKEN_ENV} in the shell that runs bicraft (Desktop's OAuth sign-in is not \
                 available); it is kept in memory only, never stored"
            )
        })
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<SmartsheetConnector>, String> {
    crate::sandbox::require_network(s, "the Smartsheet connector")?;
    let (us, eu) = match &s.smartsheet_roots {
        Some((us, eu)) => (us.clone(), eu.clone()),
        None => (sm::US_ROOT.to_string(), sm::EU_ROOT.to_string()),
    };
    let store = s.smartsheet_credentials.clone();
    let provider: TokenProvider = Arc::new(move || token(&store));
    SmartsheetConnector::new(bicraft_webdata::Settings::default(), &us, &eu, provider)
        .map(Arc::new)
        .map_err(|e| format!("the Smartsheet API roots: {e}"))
}

/// `source.credentials {kind: smartsheet, token?, clear?}`: one token for every call (`server`,
/// when given, must be `Smartsheet`: Data source settings names its row so).
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "authentication", "token", "clear"])?;
    if let Some(server) = opt_str(p, "server")?
        && !server.trim().is_empty()
        && !server.trim().eq_ignore_ascii_case(sm::SOURCE)
    {
        return Err(format!(
            "`server` must be {} (SmartsheetGlobal.Contents names a region: one token serves every call)",
            sm::SOURCE
        ));
    }
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.smartsheet_credentials.clear();
        return Ok(json!({"kind": "smartsheet", "server": sm::SOURCE, "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("token") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Smartsheet (expected token: a Smartsheet API \
                 access token; Desktop's OAuth sign-in is not available)"
            ));
        }
    }
    let text = match p.get("token") {
        Some(Value::String(t)) => t.trim(),
        _ => return Err("`token` must be text (a Smartsheet API access token)".into()),
    };
    // a token travels in an HTTP header: no line breaks or other control characters
    if text.len() > 8192 || text.chars().any(char::is_control) {
        return Err("`token` is longer than 8192 bytes or holds a control character".into());
    }
    if text.is_empty() {
        return Err("`token` is empty".into());
    }
    s.smartsheet_credentials.set(Secret::new(text));
    Ok(json!({"kind": "smartsheet", "server": sm::SOURCE, "authentication": "token", "stored": true}))
}

/// `source.navigate {kind: smartsheet, region?, within?}`: the items of the root (`within`
/// empty or absent: the workspaces, then every sheet and every report), or of the workspace or
/// folder the ids of `within` reach from the root. Each sheet or report is an item with its
/// query; each workspace or folder names the `within` that lists it.
pub(crate) fn navigate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "region", "within"])?;
    let region = sm::region(opt_str(p, "region")?.unwrap_or("US")).map_err(|e| e.message)?;
    let container: Vec<String> = match p.get("within") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) if a.len() <= MAX_DEPTH => a
            .iter()
            .map(|v| match v {
                Value::String(id)
                    if !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_alphanumeric()) =>
                {
                    Ok(id.clone())
                }
                _ => {
                    Err("`within` must list Smartsheet ids (digits, or sheets or reports first)".to_string())
                }
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(format!("`within` must be a list of at most {MAX_DEPTH} ids")),
    };
    let c = connector(s)?;
    let list = c.list(region, &container).map_err(|e| e.message)?;
    // the names and ids of the steps down to the container (names by id; the root's two folders)
    let mut path: Vec<(String, String)> = Vec::new();
    for (i, id) in container.iter().enumerate() {
        let name = match id.as_str() {
            sm::SHEETS_ID => "Sheets".to_string(),
            sm::REPORTS_ID => "Reports".to_string(),
            _ => c
                .list(region, container.get(..i).unwrap_or_default())
                .ok()
                .and_then(|l| l.into_iter().find(|x| x.id == *id).map(|x| x.name))
                .unwrap_or_else(|| id.clone()),
        };
        path.push((name, id.clone()));
    }
    let mut items = Vec::new();
    let expand = |parent: &[(String, String)], item: &sm::Item| {
        let mut p = parent.to_vec();
        p.push((item.name.clone(), item.id.clone()));
        p
    };
    let add = |prefix: &str, parent: &[(String, String)], item: &sm::Item, items: &mut Vec<Value>| {
        if items.len() >= bicraft_data::m::navigate::MAX_ITEMS {
            return;
        }
        let shown = if item.name.is_empty() {
            item.id.clone()
        } else {
            item.name.clone()
        };
        let name = if prefix.is_empty() {
            shown
        } else {
            format!("{prefix} › {shown}")
        };
        let mut v = json!({"name": name, "kind": item.kind.name(), "id": item.id, "hidden": false});
        if matches!(item.kind, ItemKind::Sheet | ItemKind::Report) {
            v["m"] = json!(bicraft_data::m::navigate::smartsheet_query(
                region.name(),
                &expand(parent, item)
            ));
        } else {
            let ids: Vec<String> = expand(parent, item).into_iter().map(|(_, id)| id).collect();
            v["within"] = json!(ids);
        }
        items.push(v);
    };
    if container.is_empty() {
        // the workspaces to open, then every sheet and every report, flat
        for item in list.iter().filter(|i| i.kind == ItemKind::Workspace) {
            add("", &[], item, &mut items);
        }
        for (folder, label) in [(sm::SHEETS_ID, "Sheets"), (sm::REPORTS_ID, "Reports")] {
            let parent = vec![(label.to_string(), folder.to_string())];
            for item in c.list(region, &[folder.to_string()]).map_err(|e| e.message)? {
                add(label, &parent, &item, &mut items);
            }
        }
    } else {
        for item in &list {
            add("", &path, item, &mut items);
        }
    }
    Ok(json!({
        "kind": "smartsheet",
        "server": sm::SOURCE,
        "region": region.name(),
        "within": container,
        "allow_connectors": ["smartsheet"],
        "truncated": items.len() >= bicraft_data::m::navigate::MAX_ITEMS,
        "items": items,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_kept_hidden_and_cleared() {
        let mut s = Session::new();
        let r = source_credentials(
            &mut s,
            &json!({"kind": "smartsheet", "token": "synthetic-hunter2"}),
        )
        .unwrap();
        assert_eq!(r["stored"], true);
        assert!(!r.to_string().contains("hunter2"));
        assert!(!format!("{:?}", s.smartsheet_credentials).contains("hunter2"));
        assert!(s.smartsheet_credentials.has());
        for bad in [
            json!({"kind": "smartsheet"}),
            json!({"kind": "smartsheet", "token": " "}),
            json!({"kind": "smartsheet", "token": "a\nb"}),
            json!({"kind": "smartsheet", "token": "t", "server": "other"}),
            json!({"kind": "smartsheet", "token": "t", "authentication": "oauth"}),
        ] {
            assert!(source_credentials(&mut s, &bad).is_err(), "{bad}");
        }
        let r = source_credentials(&mut s, &json!({"kind": "smartsheet", "clear": true})).unwrap();
        assert_eq!(r["cleared"], true);
        assert!(!s.smartsheet_credentials.has());
    }
}
