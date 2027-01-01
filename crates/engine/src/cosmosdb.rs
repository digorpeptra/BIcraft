//! The Azure Cosmos DB connector of the session (G21): the accounts' keys, held in memory for
//! the session by `source.credentials {kind: cosmosdb}` (never written to a file, a journal, a
//! log or an answer), and the connector `allow_connectors: ["cosmosdb"]` registers
//! (`refresh::connectors`).
//!
//! An account's key is looked up by its endpoint's host (`bicraft_cosmosdb::key`): the key
//! entered for the session, else the environment variable `BICRAFT_COSMOSDB_KEY`. It is read
//! when the first request runs. See docs/formats/cosmosdb.md.
//!
//! Role: connect connector

use std::sync::Arc;

use bicraft_cosmosdb::{AccountKey, CosmosDbConnector, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::credentials_kept::{Kept, KeptBy};
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Account keys by account, shared by the connectors of the session.
pub type CosmosDbCredentials = Kept<Accounts>;

/// What [`CosmosDbCredentials`] are kept by.
pub struct Accounts;

impl KeptBy for Accounts {
    type Held = AccountKey;
    const NAME: &'static str = "CosmosDbCredentials";
    const WHAT: &'static str = "keys";
    const SOURCES: &'static str = "accounts";

    fn key(source: &str) -> String {
        bicraft_cosmosdb::key(source)
    }
}

/// The key of the account `key`: the session's, else the environment's.
fn credential(store: &CosmosDbCredentials, key: &str) -> Result<AccountKey, String> {
    if let Some(k) = store.get(key) {
        return Ok(k);
    }
    match bicraft_env::var(bicraft_cosmosdb::KEY_ENV) {
        Ok(k) if !k.trim().is_empty() => AccountKey::new(&k),
        _ => Err(format!(
            "no account key for the Azure Cosmos DB account `{key}`: enter it in Data source settings \
             (source.credentials {{kind: cosmosdb, url, key}}) or set {} in the shell that runs bicraft; keys are \
             kept in memory only, never stored",
            bicraft_cosmosdb::KEY_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<CosmosDbConnector>, String> {
    crate::sandbox::require_network(s, "the Azure Cosmos DB connector")?;
    let settings = match &s.cosmosdb_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.cosmosdb_credentials.clone();
    Ok(Arc::new(CosmosDbConnector::new(
        Arc::new(move |key: &str| credential(&store, key)),
        settings,
    )))
}

/// The endpoint a command names (`url`, else `server`): checked, as given.
pub(crate) fn url_param(p: &Value) -> Result<&str, String> {
    let url = match opt_str(p, "url")? {
        Some(u) => u,
        None => str_param(p, "server")
            .map_err(|_| "give the Azure Cosmos DB account's endpoint `url` (https://<account>.documents.azure.com:443/)".to_string())?,
    };
    bicraft_cosmosdb::endpoint(url)?;
    Ok(url)
}

/// `source.credentials {kind: cosmosdb, url, authentication?: key, key?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "server", "authentication", "key", "clear"])?;
    let url = url_param(p)?;
    let shown = bicraft_cosmosdb::key(url);
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.cosmosdb_credentials.clear(url);
        return Ok(json!({"kind": "cosmosdb", "url": shown, "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("key" | "accountkey" | "account_key") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Azure Cosmos DB (expected key: the account key; bicraft \
                 does not sign in to Cosmos DB with an organizational account)"
            ));
        }
    }
    let key = AccountKey::new(str_param(p, "key")?)?;
    s.cosmosdb_credentials.set(url, key)?;
    Ok(json!({
        "kind": "cosmosdb",
        "url": shown,
        "authentication": "key",
        "stored": true,
        "note": "kept in memory for this session only",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        let c = CosmosDbCredentials::default();
        c.set(
            "https://Contoso.documents.azure.com:443/",
            AccountKey::new("aHVudGVyMg==").unwrap(),
        )
        .unwrap();
        assert!(c.get("https://contoso.documents.azure.com").is_some());
        assert!(c.get("https://other.documents.azure.com").is_none());
        assert!(!format!("{c:?}").contains("aHVudGVyMg"));
        assert!(c.clear("HTTPS://CONTOSO.documents.azure.com:443"));
        assert!(c.get("https://contoso.documents.azure.com").is_none());
    }
}
