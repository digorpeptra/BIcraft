//! The Web, OData and SharePoint connectors of the session (lot 11): `allow_connectors: ["web"]`
//! registers `Web.Contents`, `["odata"]` registers `OData.Feed`, `["sharepoint"]` registers
//! `SharePoint.Files`, `SharePoint.Contents` and `SharePoint.Tables`, `["hdfs"]` registers
//! `Hdfs.Files` and `Hdfs.Contents` (`refresh::connectors`).
//! Each request carries the credential the session holds for its URL (`source.credentials {kind:
//! web}`, anonymous otherwise). All need network access (refused in server mode unless the server
//! allows it). See docs/formats/odata.md, docs/formats/sharepoint.md, docs/formats/hdfs.md and
//! docs/formats/data-sources.md, *Web*.

use std::sync::Arc;

use bicraft_webdata::{HdfsConnector, ODataConnector, Settings, SharePointConnector, WebConnector};

use crate::Session;

/// The credential of a request: the one `source.credentials` stored for its URL, else the access
/// token of a sign-in covering it (`signin.rs`), else none (anonymous).
fn lookup(s: &Session) -> bicraft_webdata::auth::Lookup {
    let stored = s.web_credentials.clone();
    let sign_ins = s.sign_ins.clone();
    Arc::new(move |url: &str| stored.get(url).or_else(|| sign_ins.web_credential(url)))
}

pub(crate) fn web(s: &Session) -> Result<Arc<WebConnector>, String> {
    crate::sandbox::require_network(s, "the Web connector")?;
    Ok(Arc::new(WebConnector::with_credentials(
        Settings::default(),
        Some(lookup(s)),
    )))
}

/// The environment variable that sends Business Central's requests elsewhere than Microsoft's
/// service (tests, private endpoints): an http or https URL before the environment.
pub const BUSINESS_CENTRAL_ROOT_ENV: &str = "BICRAFT_BUSINESSCENTRAL_API_ROOT";

pub(crate) fn odata(s: &Session) -> Result<Arc<ODataConnector>, String> {
    crate::sandbox::require_network(s, "the OData connector")?;
    let c = ODataConnector::with_credentials(Settings::default(), Some(lookup(s)));
    let c = match bicraft_env::var(BUSINESS_CENTRAL_ROOT_ENV) {
        Ok(root) if !root.trim().is_empty() => c
            .with_business_central_root(&root)
            .map_err(|e| format!("{BUSINESS_CENTRAL_ROOT_ENV}: {}", e.message))?,
        _ => c,
    };
    Ok(Arc::new(c))
}

pub(crate) fn sharepoint(s: &Session) -> Result<Arc<SharePointConnector>, String> {
    crate::sandbox::require_network(s, "the SharePoint connector")?;
    Ok(Arc::new(SharePointConnector::new(
        Settings::default(),
        Some(lookup(s)),
    )))
}

pub(crate) fn hdfs(s: &Session) -> Result<Arc<HdfsConnector>, String> {
    crate::sandbox::require_network(s, "the HDFS connector")?;
    Ok(Arc::new(HdfsConnector::new(Settings::default(), Some(lookup(s)))))
}
