//! The Azure Data Explorer (Kusto) connector of the session (G21): its access tokens, held in
//! memory for the session by `source.credentials {kind: kusto}` (never written to a file, a
//! journal, a log or an answer), and the connector `allow_connectors: ["kusto"]` registers
//! (`refresh::connectors`).
//!
//! A cluster's token is looked up by its host (`bicraft_kusto::key`): the token entered for the
//! session, else the organizational sign-in of `source.sign_in {kind: kusto}` (renewed when due,
//! `signin.rs`), else the environment variable `BICRAFT_KUSTO_TOKEN`. It is read when the first
//! request runs. See docs/formats/kusto.md.
//!
//! Role: connect connector

use std::sync::Arc;

use bicraft_kusto::{KustoConnector, Settings, Token};
use serde_json::{Value, json};

use crate::Session;
use crate::credentials_kept::{Kept, KeptBy};
use crate::params::{allow, opt_bool, str_param};

/// Access tokens by cluster, shared by the connectors of the session.
pub type KustoTokens = Kept<Clusters>;

/// What [`KustoTokens`] are kept by.
pub struct Clusters;

impl KeptBy for Clusters {
    type Held = Token;
    const NAME: &'static str = "KustoTokens";
    const WHAT: &'static str = "tokens";
    const SOURCES: &'static str = "clusters";

    fn key(source: &str) -> String {
        bicraft_kusto::key(source)
    }
}

/// The token of the cluster `key`: the session's, else its sign-in's access token, else the
/// environment's.
fn token(store: &KustoTokens, sign_ins: &crate::signin::SignIns, key: &str) -> Result<Token, String> {
    if let Some(t) = store.get(key) {
        return Ok(t);
    }
    if let Some(t) = sign_ins.access_token("kusto", key) {
        return t.and_then(|t| Token::new(t.expose()));
    }
    match bicraft_env::var(bicraft_kusto::TOKEN_ENV) {
        Ok(t) if !t.trim().is_empty() => Token::new(&t),
        _ => Err(format!(
            "no Azure Data Explorer access token for `{key}`: sign in with your organizational account \
             (source.sign_in {{kind: kusto}}), enter an access token in Get data › Azure Data Explorer \
             (source.credentials), or set {} in the shell that runs bicraft; tokens are kept in memory only, \
             never stored",
            bicraft_kusto::TOKEN_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<KustoConnector>, String> {
    crate::sandbox::require_network(s, "the Azure Data Explorer connector")?;
    let settings = match &s.kusto_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.kusto_tokens.clone();
    let sign_ins = s.sign_ins.clone();
    let c = KustoConnector::new(Arc::new(move |key: &str| token(&store, &sign_ins, key)), settings);
    Ok(Arc::new(c.with_told(crate::call_scope::told_now())))
}

/// `source.credentials {kind: kusto, server, token?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "authentication", "token", "clear"])?;
    let server = str_param(p, "server")?;
    bicraft_kusto::cluster(server)?;
    let cluster = bicraft_kusto::key(server);
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.kusto_tokens.clear(server);
        return Ok(json!({"kind": "kusto", "server": cluster, "stored": false, "cleared": cleared}));
    }
    match p.get("authentication").and_then(Value::as_str) {
        None => {}
        Some(a) if a.eq_ignore_ascii_case("token") || a.eq_ignore_ascii_case("bearer") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Azure Data Explorer (expected token: a Microsoft Entra \
                 access token; source.sign_in {{kind: kusto}} signs in with an organizational account)"
            ));
        }
    }
    let t = Token::new(str_param(p, "token")?)?;
    s.kusto_tokens.set(server, t)?;
    Ok(json!({
        "kind": "kusto",
        "server": cluster,
        "authentication": "token",
        "stored": true,
        "note": "the token is used as given until it expires: bicraft does not renew a token entered here \
                 (source.sign_in {kind: kusto} signs in and renews)",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        let c = KustoTokens::default();
        c.set("https://Help.Kusto.Windows.Net/", Token::new("hunter2").unwrap())
            .unwrap();
        assert!(c.get("help.kusto.windows.net").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("HELP.kusto.windows.net:443"));
        assert!(c.get("help.kusto.windows.net").is_none());
    }
}
