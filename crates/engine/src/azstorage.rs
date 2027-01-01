//! The Azure Blob Storage and Azure Data Lake Storage Gen2 connector of the session (G21): the
//! accounts' credentials, held in memory for the session by `source.credentials {kind:
//! azurestorage}` (never written to a file, a journal, a log or an answer), and the connector
//! `allow_connectors: ["azurestorage"]` registers (`refresh::connectors`).
//!
//! An account's credential is looked up by its name (`bicraft_azstorage::key`): the account key,
//! access token or anonymous access entered for the session, else the organizational sign-in of
//! `source.sign_in {kind: azurestorage}` (renewed when due, `signin.rs`), else the environment
//! variables `BICRAFT_AZURE_STORAGE_KEY` (an account key), then `BICRAFT_AZURE_STORAGE_TOKEN`. It
//! is read when the first request runs. See docs/formats/azure-storage.md.
//!
//! Role: connect connector

use std::sync::Arc;

use bicraft_azstorage::{AccountKey, AzStorageConnector, Credential, Sas, Settings, Token};
use serde_json::{Value, json};

use crate::Session;
use crate::credentials_kept::{Kept, KeptBy};
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Credentials by account, shared by the connectors of the session.
pub type AzStorageCredentials = Kept<Accounts>;

/// What [`AzStorageCredentials`] are kept by.
pub struct Accounts;

impl KeptBy for Accounts {
    type Held = Credential;
    const NAME: &'static str = "AzStorageCredentials";
    const SOURCES: &'static str = "accounts";

    fn key(source: &str) -> String {
        bicraft_azstorage::key(source)
    }
}

/// The credential of the account `key`: the session's, else its sign-in's access token, else
/// the environment's key, then token.
fn credential(
    store: &AzStorageCredentials,
    sign_ins: &crate::signin::SignIns,
    key: &str,
) -> Result<Credential, String> {
    if let Some(c) = store.get(key) {
        return Ok(c);
    }
    if let Some(t) = sign_ins.access_token("azurestorage", key) {
        return t.and_then(|t| Token::new(t.expose())).map(Credential::Token);
    }
    if let Ok(k) = bicraft_env::var(bicraft_azstorage::KEY_ENV)
        && !k.trim().is_empty()
    {
        return AccountKey::new(&k).map(Credential::Key);
    }
    match bicraft_env::var(bicraft_azstorage::TOKEN_ENV) {
        Ok(t) if !t.trim().is_empty() => Token::new(&t).map(Credential::Token),
        _ => Err(format!(
            "no credential for the Azure Storage account `{key}`: enter its account key or an access token in \
             Get data › Azure Blob Storage or Azure Data Lake Storage Gen2 (source.credentials {{kind: azurestorage}}), \
             sign in with your organizational account (source.sign_in {{kind: azurestorage}}), or set {} or {} in \
             the shell that runs bicraft; credentials are kept in memory only, never stored",
            bicraft_azstorage::KEY_ENV,
            bicraft_azstorage::TOKEN_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<AzStorageConnector>, String> {
    crate::sandbox::require_network(s, "the Azure Storage connector")?;
    let settings = match &s.azstorage_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.azstorage_credentials.clone();
    let sign_ins = s.sign_ins.clone();
    Ok(Arc::new(AzStorageConnector::new(
        Arc::new(move |key: &str| credential(&store, &sign_ins, key)),
        settings,
    )))
}

/// The account a command names (`account`, else `server`): checked, as given.
pub(crate) fn account_param(p: &Value) -> Result<&str, String> {
    let account = match opt_str(p, "account")? {
        Some(a) => a,
        None => {
            str_param(p, "server").map_err(|_| "give the storage `account` (its name or URL)".to_string())?
        }
    };
    bicraft_azstorage::endpoint(account, bicraft_azstorage::Service::Blob)?;
    Ok(account)
}

/// `source.credentials {kind: azurestorage, account, authentication?: key | token | sas |
/// anonymous, key?, token? (an access token, or the shared access signature), clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "account",
            "server",
            "authentication",
            "key",
            "token",
            "clear",
        ],
    )?;
    let account = account_param(p)?;
    let shown = bicraft_azstorage::key(account);
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.azstorage_credentials.clear(account);
        return Ok(json!({"kind": "azurestorage", "account": shown, "stored": false, "cleared": cleared}));
    }
    let auth = match opt_str(p, "authentication")?.map(str::to_ascii_lowercase) {
        Some(a) => a,
        None if p.get("token").is_some() => "token".into(),
        None => "key".into(),
    };
    let c = match auth.as_str() {
        "key" | "accountkey" | "account_key" => Credential::Key(AccountKey::new(str_param(p, "key")?)?),
        "token" | "bearer" => Credential::Token(Token::new(str_param(p, "token")?)?),
        "sas" => Credential::Sas(Sas::new(str_param(p, "token")?)?),
        "anonymous" => Credential::Anonymous,
        other => {
            return Err(format!(
                "unknown `authentication` `{other}` for Azure Storage (expected key: the account key, token: a \
                 Microsoft Entra access token, sas: a shared access signature in `token`, or anonymous; source.sign_in {{kind: azurestorage}} signs in with an \
                 organizational account)"
            ));
        }
    };
    let kind = c.kind();
    s.azstorage_credentials.set(account, c)?;
    Ok(json!({
        "kind": "azurestorage",
        "account": shown,
        "authentication": kind,
        "stored": true,
        "note": "kept in memory for this session only; bicraft does not renew a token entered here \
                 (source.sign_in {kind: azurestorage} signs in and renews)",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        let c = AzStorageCredentials::default();
        c.set(
            "https://Contoso.blob.core.windows.net/",
            Credential::Token(Token::new("hunter2").unwrap()),
        )
        .unwrap();
        assert!(c.get("contoso").is_some());
        assert!(c.get("https://contoso.dfs.core.windows.net/raw").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("CONTOSO"));
        assert!(c.get("contoso").is_none());
    }

    #[test]
    fn privacy_keys_are_the_credential_keys() {
        for account in [
            "Contoso",
            "https://contoso.blob.core.windows.net",
            "https://CONTOSO.dfs.core.windows.net/raw/2026/",
            "http://127.0.0.1:10000/DevAcct/c",
            "http://localhost/devacct",
            "http://[::1]:10000/devacct",
        ] {
            let key = bicraft_azstorage::key(account);
            assert_eq!(
                bicraft_data::privacy::normalize("azurestorage", account),
                key,
                "{account}"
            );
            // levels are looked up by the normalized name again
            assert_eq!(
                bicraft_data::privacy::normalize("azurestorage", &key),
                key,
                "{account}"
            );
            assert_eq!(bicraft_azstorage::key(&key), key, "{account}");
        }
    }
}
