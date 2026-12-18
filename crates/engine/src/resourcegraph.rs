//! The Azure Resource Graph connector of the session (G21): its access token, held in memory for
//! the session by `source.credentials {kind: resourcegraph}` (never written to a file, a
//! journal, a log or an answer), the connector `allow_connectors: ["resourcegraph"]` registers
//! (`refresh::connectors`), and `source.navigate {kind: resourcegraph}`.
//!
//! The connector's calls name no server: the session has one Azure Resource Graph source,
//! [`bicraft_resourcegraph::SOURCE`]. Its token is the one entered for the session, else the
//! organizational sign-in of `source.sign_in {kind: resourcegraph}` (a token for Azure Resource
//! Manager, renewed when due, `signin.rs`), else the environment variable
//! `BICRAFT_RESOURCE_GRAPH_TOKEN`. It is read when the first request runs. See
//! docs/formats/resource-graph.md.
//!
//! The Azure Cost Management connector (`allow_connectors: ["costmanagement"]`) shares that
//! token and settings, and `source.navigate {kind: costmanagement}` lists its tables
//! (docs/formats/cost-management.md).
//!
//! Role: connect connector

use std::sync::{Arc, Mutex};

use bicraft_data::connect::Arg;
use bicraft_data::{Limits, SourceOptions};
use bicraft_resourcegraph::cost::{self, CostManagementConnector};
use bicraft_resourcegraph::{ResourceGraphConnector, Settings, Token};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// The session's token, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct ResourceGraphTokens(Arc<Mutex<Option<Token>>>);

impl std::fmt::Debug for ResourceGraphTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ResourceGraphTokens(stored: {})", self.has())
    }
}

impl ResourceGraphTokens {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Token>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, t: Token) {
        *self.slot() = Some(t);
    }

    pub fn clear(&self) -> bool {
        self.slot().take().is_some()
    }

    pub fn get(&self) -> Option<Token> {
        self.slot().clone()
    }

    pub fn has(&self) -> bool {
        self.slot().is_some()
    }
}

/// The source's name as sign-ins, credentials and privacy levels key it.
pub(crate) fn key() -> String {
    bicraft_data::privacy::normalize("resourcegraph", bicraft_resourcegraph::SOURCE)
}

/// The token: the session's, else its sign-in's access token, else the environment's.
pub(crate) fn token(store: &ResourceGraphTokens, sign_ins: &crate::signin::SignIns) -> Result<Token, String> {
    if let Some(t) = store.get() {
        return Ok(t);
    }
    if let Some(t) = sign_ins.access_token("resourcegraph", &key()) {
        return t.and_then(|t| Token::new(t.expose()));
    }
    match bicraft_env::var(bicraft_resourcegraph::TOKEN_ENV) {
        Ok(t) if !t.trim().is_empty() => Token::new(&t),
        _ => Err(format!(
            "no Azure Resource Graph access token: sign in with your organizational account (source.sign_in \
             {{kind: resourcegraph}}), enter an access token for Azure Resource Manager (source.credentials \
             {{kind: resourcegraph, token}}), or set {} in the shell that runs bicraft; tokens are kept in memory \
             only, never stored",
            bicraft_resourcegraph::TOKEN_ENV
        )),
    }
}

/// How the connector connects: the session's settings, else the environment's.
pub(crate) fn settings(s: &Session) -> Result<Settings, String> {
    match &s.resourcegraph_settings {
        Some(st) => Ok(st.clone()),
        None => Settings::from_env(),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<ResourceGraphConnector>, String> {
    crate::sandbox::require_network(s, "the Azure Resource Graph connector")?;
    let settings = settings(s)?;
    let store = s.resourcegraph_tokens.clone();
    let sign_ins = s.sign_ins.clone();
    Ok(Arc::new(ResourceGraphConnector::new(
        Arc::new(move || token(&store, &sign_ins)),
        settings,
    )))
}

/// `source.credentials {kind: resourcegraph, authentication?: token, token?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "authentication", "token", "clear"])?;
    let source = bicraft_resourcegraph::SOURCE;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.resourcegraph_tokens.clear();
        return Ok(json!({"kind": "resourcegraph", "source": source, "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("token" | "bearer") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Azure Resource Graph (expected token: a Microsoft Entra access \
                 token for Azure Resource Manager; source.sign_in {{kind: resourcegraph}} signs in with an \
                 organizational account)"
            ));
        }
    }
    let t = Token::new(str_param(p, "token")?)?;
    s.resourcegraph_tokens.set(t);
    Ok(json!({
        "kind": "resourcegraph",
        "source": source,
        "authentication": "token",
        "stored": true,
        "note": "the token is used as given until it expires: bicraft does not renew a token entered here \
                 (source.sign_in {kind: resourcegraph} signs in and renews)",
    }))
}

/// `source.navigate {kind: resourcegraph, query, scope?, subscriptions?, management_groups?,
/// result_truncated?}`: the query's table, run once through the Azure Resource Graph connector,
/// as one item whose `m` is `AzureResourceGraph.Query(…)`.
pub(crate) fn navigate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "query",
            "scope",
            "subscriptions",
            "management_groups",
            "result_truncated",
        ],
    )?;
    let query = str_param(p, "query")?;
    let text = |k: &str| -> Result<Option<&str>, String> {
        Ok(opt_str(p, k)?.map(str::trim).filter(|v| !v.is_empty()))
    };
    let scope = text("scope")?;
    let subscriptions = text("subscriptions")?;
    let groups = text("management_groups")?;
    let truncated = opt_bool(p, "result_truncated")?.unwrap_or(true);
    // the connector's own checks, before any request
    let arg = |v: Option<&str>| v.map_or(Arg::Null, |t| Arg::Text(t.to_string()));
    bicraft_resourcegraph::arguments(&[
        Arg::Text(query.to_string()),
        arg(scope),
        arg(subscriptions),
        arg(groups),
        Arg::Record(vec![("resultTruncated".into(), Arg::Logical(truncated))]),
    ])
    .map_err(|e| e.message)?;
    let source = bicraft_data::m::navigate::resource_graph_source(
        query,
        scope.and_then(bicraft_resourcegraph::scope_name),
        subscriptions,
        groups,
        !truncated,
    );
    let (connectors, _) = crate::refresh::connectors(s, &["resourcegraph".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(crate::get_data::culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let (item, columns) = bicraft_data::m::navigate::resource_graph(&source, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    Ok(json!({
        "kind": "resourcegraph",
        "source": bicraft_resourcegraph::SOURCE,
        "items": [{"name": item.name, "kind": item.kind, "m": item.m, "hidden": item.hidden, "columns": columns}],
        "truncated": false,
        "allow_connectors": ["resourcegraph"],
    }))
}

/// The Azure Cost Management connector of the session (`allow_connectors: ["costmanagement"]`):
/// the same settings and token as Resource Graph's, both Microsoft Entra tokens for Azure
/// Resource Manager (docs/formats/cost-management.md).
pub(crate) fn cost_connector(s: &Session) -> Result<Arc<CostManagementConnector>, String> {
    crate::sandbox::require_network(s, "the Azure Cost Management connector")?;
    let settings = settings(s)?;
    let store = s.resourcegraph_tokens.clone();
    let sign_ins = s.sign_ins.clone();
    Ok(Arc::new(CostManagementConnector::new(
        Arc::new(move || token(&store, &sign_ins)),
        settings,
    )))
}

/// The Cost Management source's name as privacy levels key it.
pub(crate) fn cost_key() -> String {
    bicraft_data::privacy::normalize("costmanagement", cost::SOURCE)
}

/// `source.navigate {kind: costmanagement, scope, scope_value, months, start_date?,
/// end_date?}`: the tables Learn lists for the scope's level, each item's `m`
/// `AzureCostManagement.Tables(…){[Key=…]}[Data]` with its columns. Nothing is read.
pub(crate) fn navigate_cost(_: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["kind", "scope", "scope_value", "months", "start_date", "end_date"],
    )?;
    let scope = str_param(p, "scope")?;
    let value = str_param(p, "scope_value")?;
    let months = match p.get("months").and_then(Value::as_u64) {
        Some(m) => u32::try_from(m).map_err(|_| "`months` is too large".to_string())?,
        None => {
            return Err(
                "`months` is required: a whole number of months, 0 for start_date and end_date".into(),
            );
        }
    };
    let date = |k: &str| -> Result<Option<(i32, u8, u8)>, String> {
        match opt_str(p, k)? {
            None => Ok(None),
            Some(t) => cost::parse_date(t)
                .map(Some)
                .ok_or_else(|| format!("`{k}` is a date written YYYY-MM-DD")),
        }
    };
    let (start, end) = (date("start_date")?, date("end_date")?);
    let as_arg =
        |d: Option<(i32, u8, u8)>| d.map_or(Arg::Null, |(year, month, day)| Arg::Date { year, month, day });
    let mut args = vec![
        Arg::Text(scope.to_string()),
        Arg::Text(value.to_string()),
        Arg::Number(f64::from(months)),
    ];
    if start.is_some() || end.is_some() {
        args.push(Arg::Record(vec![
            ("startDate".into(), as_arg(start)),
            ("endDate".into(), as_arg(end)),
        ]));
    }
    // the connector's own checks, before anything is written
    let call = cost::arguments(&args, cost::today()).map_err(|e| e.message)?;
    let source = bicraft_data::m::navigate::cost_management_source(
        cost::scope_name(scope).unwrap_or(scope),
        value.trim(),
        months,
        start.zip(end),
    );
    let items: Vec<Value> = cost::tables(call.scope.level)
        .map(|t| {
            let columns: Vec<&str> = t.columns.iter().map(|(n, _)| *n).collect();
            json!({
                "name": t.name,
                "kind": "Table",
                "key": t.key(),
                "m": bicraft_data::m::navigate::cost_management_item(&source, t.name, &t.key()),
                "hidden": false,
                "columns": columns,
            })
        })
        .collect();
    Ok(json!({
        "kind": "costmanagement",
        "source": cost::SOURCE,
        "items": items,
        "truncated": false,
        "allow_connectors": ["costmanagement"],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_token_is_hidden() {
        let c = ResourceGraphTokens::default();
        c.set(Token::new("hunter2").unwrap());
        assert!(c.has());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear());
        assert!(!c.clear());
    }
}
