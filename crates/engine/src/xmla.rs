//! The Analysis Services connector of the session (G21): its credentials, held in memory for the
//! session by `source.credentials {kind: analysisservices}` (never written to a file, a journal,
//! a log or an answer), and the connector `allow_connectors: ["analysisservices"]` registers
//! (`refresh::connectors`).
//!
//! An endpoint's credential is looked up by its URL (`bicraft_xmla::key`): the one entered for
//! the session (Basic, an access token, or anonymous), else the organizational sign-in of
//! `source.sign_in {kind: analysisservices}` (renewed when due, `signin.rs`), else the
//! environment variables `BICRAFT_ANALYSISSERVICES_USER` / `_PASSWORD`, then
//! `BICRAFT_ANALYSISSERVICES_TOKEN`. It is read when the first request runs. See
//! docs/formats/xmla.md.
//!
//! AtScale (`AtScale.Cubes`, the same crate's other dialect) is kept apart: its credentials by
//! endpoint URL from `source.credentials {kind: atscale}` (a user name and password, or an AtScale
//! API token), else `BICRAFT_ATSCALE_USER` / `_PASSWORD`, else `BICRAFT_ATSCALE_TOKEN`; the
//! connector `allow_connectors: ["atscale"]` registers; and `source.navigate {kind: atscale,
//! server}`. Analysis Services' own Navigator is `source.navigate {kind: analysisservices, server,
//! database?}`. Both list cubes and perspectives; with `view` and `fields` they list a view's
//! dimensions, hierarchies, levels and measures and write the query of the fields chosen.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_xmla::{Credential, Secret, Settings, XmlaConnector};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Most endpoints a session keeps a credential for.
const MAX_ENDPOINTS: usize = 1000;

/// Credentials by endpoint, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct XmlaCredentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for XmlaCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "XmlaCredentials({n} endpoints)")
    }
}

impl XmlaCredentials {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Credential>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, server: &str, c: Credential) -> Result<(), String> {
        let mut m = self.map();
        let k = bicraft_xmla::key(server);
        if m.len() >= MAX_ENDPOINTS && !m.contains_key(&k) {
            return Err(format!(
                "credentials are kept for {MAX_ENDPOINTS} endpoints at most"
            ));
        }
        m.insert(k, c);
        Ok(())
    }

    pub fn clear(&self, server: &str) -> bool {
        self.map().remove(&bicraft_xmla::key(server)).is_some()
    }

    pub fn get(&self, server: &str) -> Option<Credential> {
        self.map().get(&bicraft_xmla::key(server)).cloned()
    }

    /// The endpoints a credential is kept for (their keys), sorted.
    pub fn sources(&self) -> Vec<String> {
        let mut v: Vec<String> = self.map().keys().cloned().collect();
        v.sort();
        v
    }
}

/// The credential of the endpoint `key`: the session's, else its sign-in's access token, else
/// the environment's.
fn credential(
    store: &XmlaCredentials,
    sign_ins: &crate::signin::SignIns,
    key: &str,
) -> Result<Credential, String> {
    if let Some(c) = store.get(key) {
        return Ok(c);
    }
    if let Some(t) = sign_ins.access_token("analysisservices", key) {
        return t.and_then(|t| Secret::token(t.expose()).map(Credential::Token));
    }
    let user = bicraft_env::var(bicraft_xmla::USER_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty());
    if let Some(user) = user {
        let password = bicraft_env::var(bicraft_xmla::PASSWORD_ENV).unwrap_or_default();
        return Credential::basic(&user, &password);
    }
    match bicraft_env::var(bicraft_xmla::TOKEN_ENV) {
        Ok(t) if !t.trim().is_empty() => Secret::token(&t).map(Credential::Token),
        _ => Err(format!(
            "no Analysis Services credentials for `{key}`: enter a user name and password, an access token, or \
             anonymous access (source.credentials {{kind: analysisservices}}), sign in with an organizational \
             account (source.sign_in {{kind: analysisservices, scope}}), or set {} and {} in the shell that runs \
             bicraft; they are kept in memory only, never stored",
            bicraft_xmla::USER_ENV,
            bicraft_xmla::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<XmlaConnector>, String> {
    crate::sandbox::require_network(s, "the Analysis Services connector")?;
    let settings = match &s.xmla_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.xmla_credentials.clone();
    let sign_ins = s.sign_ins.clone();
    Ok(Arc::new(XmlaConnector::new(
        Arc::new(move |key: &str| credential(&store, &sign_ins, key)),
        settings,
    )))
}

/// `source.credentials {kind: analysisservices, server, authentication?: basic | token |
/// anonymous, user?, password?, token?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "server",
            "authentication",
            "user",
            "password",
            "token",
            "clear",
        ],
    )?;
    let server = str_param(p, "server")?;
    bicraft_xmla::endpoint(server)?;
    let endpoint = bicraft_xmla::key(server);
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.xmla_credentials.clear(server);
        return Ok(
            json!({"kind": "analysisservices", "server": endpoint, "stored": false, "cleared": cleared}),
        );
    }
    let auth = match opt_str(p, "authentication")?.map(str::to_ascii_lowercase) {
        Some(a) => a,
        None if p.get("token").is_some() => "token".into(),
        None => "basic".into(),
    };
    let c = match auth.as_str() {
        "basic" | "database" => {
            let password = match p.get("password") {
                None | Some(Value::Null) => "",
                Some(Value::String(pw)) => pw.as_str(),
                Some(_) => return Err("`password` must be text".into()),
            };
            Credential::basic(str_param(p, "user")?, password)?
        }
        "token" | "bearer" => Credential::Token(Secret::token(str_param(p, "token")?)?),
        "anonymous" => Credential::Anonymous,
        "windows" => {
            return Err(
                "Windows sign-in to Analysis Services is not supported by bicraft (it has no Kerberos or NTLM \
                 client): use Basic over HTTPS, an access token, or anonymous access"
                    .into(),
            );
        }
        other => {
            return Err(format!(
                "unknown `authentication` `{other}` for Analysis Services (expected basic, token or anonymous)"
            ));
        }
    };
    let kind = c.kind();
    s.xmla_credentials.set(server, c)?;
    Ok(json!({"kind": "analysisservices", "server": endpoint, "authentication": kind, "stored": true}))
}

/// The credential of the AtScale endpoint `key`: the session's, else the environment's
/// (`BICRAFT_ATSCALE_USER` / `_PASSWORD`, else `BICRAFT_ATSCALE_TOKEN`).
fn atscale_credential(store: &XmlaCredentials, key: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(key) {
        return Ok(c);
    }
    let user = bicraft_env::var(bicraft_xmla::ATSCALE_USER_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty());
    if let Some(user) = user {
        let password = bicraft_env::var(bicraft_xmla::ATSCALE_PASSWORD_ENV).unwrap_or_default();
        return Credential::basic(&user, &password);
    }
    match bicraft_env::var(bicraft_xmla::ATSCALE_TOKEN_ENV) {
        Ok(t) if !t.trim().is_empty() => Secret::token(&t).map(Credential::Token),
        _ => Err(format!(
            "no AtScale credentials for `{key}`: enter a user name and password or an AtScale API token \
             (source.credentials {{kind: atscale}}), or set {} and {} (or {}) in the shell that runs bicraft; they \
             are kept in memory only, never stored",
            bicraft_xmla::ATSCALE_USER_ENV,
            bicraft_xmla::ATSCALE_PASSWORD_ENV,
            bicraft_xmla::ATSCALE_TOKEN_ENV
        )),
    }
}

/// The AtScale connector of the session (`AtScale.Cubes`).
pub(crate) fn atscale_connector(s: &Session) -> Result<Arc<XmlaConnector>, String> {
    crate::sandbox::require_network(s, "the AtScale connector")?;
    let settings = match &s.xmla_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.atscale_credentials.clone();
    Ok(Arc::new(XmlaConnector::atscale(
        Arc::new(move |key: &str| atscale_credential(&store, key)),
        settings,
    )))
}

/// `source.credentials {kind: atscale, server, authentication?: basic | token, user?, password?,
/// token?, clear?}`: a user name and password (HTTP Basic) or an AtScale API token (a bearer
/// token), sent over HTTPS only.
pub(crate) fn atscale_source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "server",
            "authentication",
            "user",
            "password",
            "token",
            "clear",
        ],
    )?;
    let server = str_param(p, "server")?;
    bicraft_xmla::atscale_endpoint(server)?;
    let endpoint = bicraft_xmla::key(server);
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.atscale_credentials.clear(server);
        return Ok(json!({"kind": "atscale", "server": endpoint, "stored": false, "cleared": cleared}));
    }
    let auth = match opt_str(p, "authentication")?.map(str::to_ascii_lowercase) {
        Some(a) => a,
        None if p.get("token").is_some() => "token".into(),
        None => "basic".into(),
    };
    let c = match auth.as_str() {
        "basic" | "usernamepassword" => {
            let password = match p.get("password") {
                None | Some(Value::Null) => "",
                Some(Value::String(pw)) => pw.as_str(),
                Some(_) => return Err("`password` must be text".into()),
            };
            Credential::basic(str_param(p, "user")?, password)?
        }
        "token" | "bearer" => Credential::Token(Secret::token(str_param(p, "token")?)?),
        other => {
            return Err(format!(
                "unknown `authentication` `{other}` for AtScale (expected basic or token: AtScale's endpoint takes \
                 a user name and password or an API token; Windows sign-in, which needs Kerberos, is not supported \
                 by bicraft)"
            ));
        }
    };
    let kind = c.kind();
    s.atscale_credentials.set(server, c)?;
    Ok(json!({
        "kind": "atscale",
        "server": endpoint,
        "authentication": kind,
        "stored": true,
        "note": "kept in memory for this session only",
    }))
}

/// A cube Navigator's items as JSON: each carries `view`, the names `source.navigate`'s `view`
/// parameter takes to list its fields.
fn cube_items(items: Vec<bicraft_data::m::navigate::CubeItem>) -> Vec<Value> {
    items
        .into_iter()
        .map(|c| {
            let i = c.item;
            json!({
                "name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden, "error": i.error,
                "view": {"database": c.database, "cube": c.cube, "view": c.view},
            })
        })
        .collect()
}

/// Longest database, cube or view name, and most fields, a `view` parameter takes.
const MAX_NAME: usize = 1024;
const MAX_CHOSEN: usize = 256;

/// The `view` parameter: `{database, cube, view?}` (view: the cube itself by default).
fn view_param(p: &Value) -> Result<Option<(String, String, String)>, String> {
    let v = match p.get("view") {
        None | Some(Value::Null) => return Ok(None),
        Some(v @ Value::Object(_)) => v,
        Some(_) => return Err("`view` must be an object {database, cube, view?}".into()),
    };
    allow(v, &["database", "cube", "view"]).map_err(|e| format!("`view`: {e}"))?;
    let name = |key: &str, value: Option<&str>| -> Result<String, String> {
        match value.map(str::trim) {
            Some(t) if !t.is_empty() && t.len() <= MAX_NAME => Ok(t.to_string()),
            _ => Err(format!("`view.{key}` must be a name of 1 to {MAX_NAME} bytes")),
        }
    };
    let database = name("database", opt_str(v, "database")?)?;
    let cube = name("cube", opt_str(v, "cube")?)?;
    let view = match opt_str(v, "view")? {
        None => cube.clone(),
        some => name("view", some)?,
    };
    Ok(Some((database, cube, view)))
}

/// The `fields` parameter: the unique names of the levels and measures a view adds.
fn fields_param(p: &Value) -> Result<Vec<String>, String> {
    let chosen = crate::refresh::string_list(p, "fields")?.unwrap_or_default();
    if chosen.len() > MAX_CHOSEN || chosen.iter().any(|c| c.is_empty() || c.len() > MAX_NAME) {
        return Err(format!(
            "`fields` holds at most {MAX_CHOSEN} unique names of levels and measures"
        ));
    }
    Ok(chosen)
}

/// The answer of a cube's `view`: its fields (dimensions > hierarchies > levels, measures with
/// their display folders), the chosen `fields` and the query of that view.
fn view_answer(v: bicraft_data::m::navigate::CubeView, key: (&str, &str, &str), chosen: &[String]) -> Value {
    let dimensions: Vec<Value> = v
        .fields
        .dimensions
        .iter()
        .map(|d| {
            let hierarchies: Vec<Value> = d
                .hierarchies
                .iter()
                .map(|h| {
                    let levels: Vec<Value> = h
                        .levels
                        .iter()
                        .map(|(name, caption)| json!({"name": name, "caption": caption}))
                        .collect();
                    json!({"name": h.name, "caption": h.caption, "levels": levels})
                })
                .collect();
            json!({"name": d.name, "caption": d.caption, "hierarchies": hierarchies})
        })
        .collect();
    let measures: Vec<Value> = v
        .fields
        .measures
        .iter()
        .map(|m| json!({"name": m.name, "caption": m.caption, "folder": m.folder}))
        .collect();
    json!({
        "view": {"database": key.0, "cube": key.1, "view": key.2, "kind": v.kind},
        "dimensions": dimensions,
        "measures": measures,
        "fields": chosen,
        "m": v.m,
        "error": v.error,
    })
}

/// The options a cube Navigator's queries run with: the connector `name` alone.
fn cube_opts(s: &Session, name: &str) -> Result<bicraft_data::SourceOptions, String> {
    let (connectors, _) = crate::refresh::connectors(s, &[name.to_string()], false)?;
    Ok(bicraft_data::SourceOptions {
        limits: bicraft_data::Limits::default(),
        culture: Some(crate::get_data::culture_name(s)),
        connectors,
        ..bicraft_data::SourceOptions::default()
    })
}

/// `source.navigate {kind: atscale, server}`: the cubes and perspectives of the endpoint's
/// catalogs through the AtScale connector, each item's `m` `AtScale.Cubes(server)` then the
/// catalog, the cube and the view, its `error` saying that Cube.Transform picks its columns, and
/// its `view`. With `view: {database, cube, view?}` (the catalog's cube or perspective), the
/// view's fields and the query adding `fields` (unique names of levels and measures).
pub(crate) fn atscale_navigate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "view", "fields"])?;
    let server = str_param(p, "server")?.trim();
    bicraft_xmla::atscale_endpoint(server)?;
    let view = view_param(p)?;
    let chosen = fields_param(p)?;
    if view.is_none() && p.get("fields").is_some_and(|f| !f.is_null()) {
        return Err("`fields` is taken with `view`".into());
    }
    let opts = cube_opts(s, "atscale")?;
    let describe = |e: bicraft_data::Error| crate::datasrc::describe(&e, None);
    if let Some((database, cube, name)) = view {
        let v = bicraft_data::m::navigate::atscale_view(server, &database, &cube, &name, &chosen, &opts)
            .map_err(describe)?;
        let mut out = view_answer(v, (&database, &cube, &name), &chosen);
        out["kind"] = json!("atscale");
        out["server"] = json!(bicraft_xmla::key(server));
        out["allow_connectors"] = json!(["atscale"]);
        return Ok(out);
    }
    let (items, truncated) = bicraft_data::m::navigate::atscale(server, &opts).map_err(describe)?;
    Ok(json!({
        "kind": "atscale",
        "server": bicraft_xmla::key(server),
        "items": cube_items(items),
        "truncated": truncated,
        "allow_connectors": ["atscale"],
    }))
}

/// `source.navigate {kind: analysisservices, server, database?}`: the cubes and perspectives of
/// the endpoint's databases (of `database` alone when given) through the Analysis Services
/// connector, each item's `m` `AnalysisServices.Databases(server)` then the database, the cube and
/// the view (`AnalysisServices.Database(server, database)` then the cube and the view with a
/// database), its `error` saying that Cube.Transform picks its columns, and its `view`. With
/// `view: {database, cube, view?}`, the view's fields and the query adding `fields`.
pub(crate) fn navigate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "database", "view", "fields"])?;
    let server = str_param(p, "server")?.trim();
    bicraft_xmla::endpoint(server)?;
    let database = opt_str(p, "database")?.map(str::trim).filter(|d| !d.is_empty());
    let view = view_param(p)?;
    let chosen = fields_param(p)?;
    if view.is_none() && p.get("fields").is_some_and(|f| !f.is_null()) {
        return Err("`fields` is taken with `view`".into());
    }
    let opts = cube_opts(s, "analysisservices")?;
    let describe = |e: bicraft_data::Error| crate::datasrc::describe(&e, None);
    if let Some((db, cube, name)) = view {
        let v = bicraft_data::m::navigate::analysis_services_view(
            server, database, &db, &cube, &name, &chosen, &opts,
        )
        .map_err(describe)?;
        let mut out = view_answer(v, (&db, &cube, &name), &chosen);
        out["kind"] = json!("analysisservices");
        out["server"] = json!(bicraft_xmla::key(server));
        out["database"] = json!(database);
        out["allow_connectors"] = json!(["analysisservices"]);
        return Ok(out);
    }
    let (items, truncated) =
        bicraft_data::m::navigate::analysis_services(server, database, &opts).map_err(describe)?;
    Ok(json!({
        "kind": "analysisservices",
        "server": bicraft_xmla::key(server),
        "database": database,
        "items": cube_items(items),
        "truncated": truncated,
        "allow_connectors": ["analysisservices"],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        let c = XmlaCredentials::default();
        c.set(
            "HTTPS://BI.example.com/olap/msmdpump.dll",
            Credential::basic("u", "hunter2").unwrap(),
        )
        .unwrap();
        assert!(c.get("https://bi.example.com:443/olap/msmdpump.dll/").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("https://bi.example.com/olap/msmdpump.dll"));
        assert!(c.get("https://bi.example.com/olap/msmdpump.dll").is_none());
    }
}
