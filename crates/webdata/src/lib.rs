//! L3: the Web and OData connectors of bicraft's Power Query evaluator.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows them (`allow_connectors: ["web"]`, `["odata"]`, `["sharepoint"]`), they run M functions
//! Power BI Desktop writes over HTTP or HTTPS (rustls with the bundled Mozilla roots), with the
//! credential stored for each URL ([`auth`]; anonymous when none is):
//!
//! - `Web.Contents(url, options)` ([`WebConnector`], [`web`]): the bytes of a resource, which the
//!   evaluator's own readers then read (`Json.Document`, `Csv.Document`, `Excel.Workbook`, …);
//! - `OData.Feed(serviceUri, headers, options)` ([`ODataConnector`], [`odata`]): the navigation
//!   table of a service's entity sets, each a remote table whose column selection, row filter,
//!   sort and row limit fold into `$select`, `$filter`, `$orderby` and `$top`;
//! - `SharePoint.Files`, `SharePoint.Contents`, `SharePoint.Tables` ([`SharePointConnector`],
//!   [`sharepoint`]): a site's files, folders and lists over its REST API;
//! - `Hdfs.Files`, `Hdfs.Contents` ([`HdfsConnector`], [`hdfs`]): a Hadoop folder's files over the
//!   name node's WebHDFS REST API;
//! - `GoogleSheets.Contents` ([`GoogleSheetsConnector`], [`google_sheets`]): a spreadsheet
//!   exported as a workbook through the Google Drive API;
//! - `GoogleAnalytics.Accounts` ([`GoogleAnalyticsConnector`], [`google_analytics`]): Google
//!   Analytics 4 accounts and properties, whose cube views run as Data API reports;
//! - `Cds.Entities` and `Dynamics365BusinessCentral.ApiContentsWithOptions` ([`dynamics`], run
//!   by [`ODataConnector`]): a Dataverse environment's Web API and Business Central online's API,
//!   OData services read with a Microsoft Entra sign-in only; `DynamicsNav.Contents` and
//!   `Dynamics365BusinessCentralOnPremises.Contents` (also [`dynamics`]): the OData web services
//!   of Dynamics NAV or Business Central on premises, read with a Basic credential only;
//! - `IntuneV2.Contents` ([`intune`], run by [`ODataConnector`]): the Intune Data Warehouse's
//!   OData feed, read with a Microsoft Entra sign-in only;
//! - `Cognite.Contents` ([`cognite`], run by [`ODataConnector`]): a Cognite Data Fusion project's
//!   OData service, read with a Microsoft Entra sign-in only;
//! - `MicrosoftGraphCalendar.Contents` ([`outlook`], run by [`ODataConnector`]): the signed-in
//!   user's Outlook calendars and events, read from Microsoft Graph with a Microsoft Entra
//!   sign-in only;
//! - `SmartsheetGlobal.Contents` ([`SmartsheetConnector`], [`smartsheet`]): the workspaces,
//!   folders, sheets and reports a Smartsheet access token reaches, each sheet and report a table;
//! - `SDMX.Contents` ([`SdmxConnector`], [`sdmx`]): an SDMX REST data query read as an SDMX-CSV
//!   message, anonymous, one row per observation with codes, labels or both.
//!
//! Every response is read with a size cap, every request has a deadline, and a connector keeps
//! the responses it already has (a query that reads a URL twice sends one request). Network
//! access goes only to the URLs the query names (and, for OData, the `$metadata` and next pages
//! on the feed's origin; for SharePoint, the site's `_api`; for HDFS, the data node the name node
//! redirects a read to, on the same scheme; for Google Sheets, the Drive API's export; for Google
//! Analytics, the Admin and Data APIs; for Outlook Calendar, Microsoft Graph's next pages; for
//! Smartsheet, the region's API root).
//! Credentials are the caller's ([`auth::Lookup`]; Google Sheets: a token provider), held in
//! memory; a service that refuses the request is a credentials error. See docs/formats/odata.md,
//! docs/formats/sharepoint.md, docs/formats/hdfs.md, docs/formats/google-sheets.md,
//! docs/formats/smartsheet.md, docs/formats/sdmx.md and
//! docs/formats/data-sources.md, *Web*.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod auth;
pub mod cognite;
pub mod csdl;
pub mod dynamics;
pub mod google_analytics;
pub mod google_sheets;
pub mod hdfs;
pub mod http;
pub mod intune;
pub mod legacy;
pub mod odata;
pub mod odata_nav;
pub mod outlook;
pub mod sdmx;
pub mod sharepoint;
pub mod smartsheet;
pub mod web;

#[cfg(feature = "fake-server")]
pub mod fake;

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{Arg, ConnectError, Connector, Contents, Source};

pub use google_analytics::GoogleAnalyticsConnector;
pub use google_sheets::GoogleSheetsConnector;
pub use smartsheet::SmartsheetConnector;

/// How the connectors reach the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The deadline of one request (Power Query's `Web.Contents` default: 100 s), unless the
    /// query's `Timeout` option says otherwise.
    pub timeout: Duration,
    /// The deadline of one request of `OData.Feed` (Learn: 600 s) unless its `Timeout` says
    /// otherwise.
    pub odata_timeout: Duration,
    /// Largest response body read, in bytes.
    pub max_response_bytes: u64,
    /// Most pages of one OData entity set followed.
    pub max_pages: usize,
    /// Most redirects followed.
    pub max_redirects: u32,
    /// How `Web.Contents` and the OData connector send a request again that the service could not
    /// take ([`http::Client::send_with`]).
    pub web_retry: bicraft_data::retry::Retry,
    /// How a connector that retries throttled requests (Google Analytics) retries them.
    pub retry: bicraft_data::retry::Retry,
    /// Certificates of private authorities (DER) trusted besides the bundled roots
    /// ([`CA_FILE_ENV`]).
    pub extra_roots: Vec<Vec<u8>>,
}

/// The PEM file of the private authorities whose web servers are trusted besides those of the
/// bundled roots (G434).
pub const CA_FILE_ENV: &str = "BICRAFT_WEB_CA_FILE";

impl Settings {
    /// The defaults with the authorities of [`CA_FILE_ENV`].
    pub fn from_env() -> Result<Self, String> {
        let mut s = Self::default();
        if let Some(path) = bicraft_env::var_os(CA_FILE_ENV).filter(|p| !p.is_empty()) {
            let text = std::fs::read(&path).map_err(|e| format!("{CA_FILE_ENV}: {e}"))?;
            s.extra_roots = Self::roots_of(&text);
            if s.extra_roots.is_empty() {
                return Err(format!("{CA_FILE_ENV}: no certificate in the file"));
            }
        }
        Ok(s)
    }

    /// The certificates of a PEM text, as [`Settings::extra_roots`] takes them.
    pub fn roots_of(pem: &[u8]) -> Vec<Vec<u8>> {
        ureq::tls::parse_pem(pem)
            .filter_map(|item| match item {
                Ok(ureq::tls::PemItem::Certificate(c)) => Some(c.der().to_vec()),
                _ => None,
            })
            .collect()
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(100),
            odata_timeout: Duration::from_secs(600),
            max_response_bytes: 256 << 20,
            max_pages: 10_000,
            max_redirects: 10,
            // Learn, *Handle status codes by using Web.Contents*: three times, at most 120 s apart
            web_retry: bicraft_data::retry::Retry {
                max_retries: 3,
                max_wait: Duration::from_secs(120),
                max_total: Duration::from_secs(360),
                first_backoff: Duration::from_secs(1),
            },
            retry: bicraft_data::retry::Retry::default(),
            extra_roots: Vec::new(),
        }
    }
}

/// `Web.Contents` (`allow_connectors: ["web"]`).
pub struct WebConnector {
    client: http::Client,
}

impl WebConnector {
    pub fn new(settings: Settings) -> Self {
        Self::with_credentials(settings, None)
    }

    /// A connector that sends the credential `credentials` gives each URL.
    pub fn with_credentials(settings: Settings, credentials: Option<auth::Lookup>) -> Self {
        Self {
            client: http::Client::with_credentials(settings, credentials),
        }
    }
}

impl Connector for WebConnector {
    fn name(&self) -> &'static str {
        "web"
    }

    fn handles(&self, function: &str) -> bool {
        function == "Web.Contents"
    }

    fn open(&self, function: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Err(http::unsupported(format!("`{function}` returns a binary value")))
    }

    fn returns_binary(&self, function: &str) -> bool {
        function == "Web.Contents"
    }

    fn contents(&self, function: &str, args: &[Arg], max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        self.described_contents(function, args, max_bytes)
            .map(|c| c.bytes)
    }

    fn described_contents(&self, _: &str, args: &[Arg], max_bytes: usize) -> Result<Contents, ConnectError> {
        let call = web::call(args)?;
        web::run(&self.client, &call, max_bytes)
    }
}

/// `OData.Feed`, `Cds.Entities`, `Dynamics365BusinessCentral.ApiContentsWithOptions`,
/// `DynamicsNav.Contents`, `Dynamics365BusinessCentralOnPremises.Contents` and
/// `IntuneV2.Contents`, `MicrosoftGraphCalendar.Contents` and `Cognite.Contents`
/// (`allow_connectors: ["odata"]`).
pub struct ODataConnector {
    client: Arc<http::Client>,
    /// Business Central's API root ([`dynamics::BUSINESS_CENTRAL_ROOT`]).
    business_central: String,
    /// Microsoft Graph's REST root ([`outlook::GRAPH_ROOT`]).
    graph: String,
}

impl ODataConnector {
    pub fn new(settings: Settings) -> Self {
        Self::with_credentials(settings, None)
    }

    pub fn with_credentials(settings: Settings, credentials: Option<auth::Lookup>) -> Self {
        Self {
            client: Arc::new(http::Client::with_credentials(settings, credentials)),
            business_central: dynamics::BUSINESS_CENTRAL_ROOT.to_string(),
            graph: outlook::GRAPH_ROOT.to_string(),
        }
    }

    /// Sends Business Central's requests to `root` (an http or https URL before the environment)
    /// instead of Microsoft's service: tests and private endpoints.
    pub fn with_business_central_root(mut self, root: &str) -> Result<Self, ConnectError> {
        http::check_url(root)?;
        self.business_central = root.trim().to_string();
        Ok(self)
    }

    /// Sends Microsoft Graph's requests to `root` (an http or https URL standing for
    /// `https://graph.microsoft.com/v1.0/`) instead of Microsoft's service: tests.
    pub fn with_graph_root(mut self, root: &str) -> Result<Self, ConnectError> {
        http::check_url(root)?;
        self.graph = root.trim().to_string();
        Ok(self)
    }
}

impl Connector for ODataConnector {
    fn name(&self) -> &'static str {
        "odata"
    }

    fn handles(&self, function: &str) -> bool {
        function == "OData.Feed"
            || dynamics::handles(function)
            || function == intune::FUNCTION
            || function == outlook::FUNCTION
            || function == cognite::FUNCTION
    }

    /// `OData.Feed` reads the document at its URL to tell what it is.
    fn opens_online(&self) -> bool {
        true
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        match function {
            dynamics::CDS => {
                let opts = dynamics::cds_options(args)?;
                Ok(Box::new(dynamics::Cds::new(Arc::clone(&self.client), opts)))
            }
            dynamics::BUSINESS_CENTRAL => {
                let opts = dynamics::bc_options(args)?;
                Ok(Box::new(dynamics::BusinessCentral::new(
                    Arc::clone(&self.client),
                    &self.business_central,
                    opts,
                )))
            }
            dynamics::NAV | dynamics::BC_ON_PREMISES => {
                let f = if function == dynamics::NAV {
                    dynamics::NAV
                } else {
                    dynamics::BC_ON_PREMISES
                };
                let opts = dynamics::nav_options_for(f, args)?;
                Ok(Box::new(dynamics::Nav::new(Arc::clone(&self.client), opts)))
            }
            cognite::FUNCTION => {
                let opts = cognite::options(args)?;
                Ok(Box::new(cognite::open(Arc::clone(&self.client), opts)?))
            }
            intune::FUNCTION => {
                let opts = intune::options(args)?;
                Ok(Box::new(intune::open(Arc::clone(&self.client), opts)?))
            }
            outlook::FUNCTION => {
                let opts = outlook::options(args)?;
                Ok(Box::new(outlook::Calendar::new(
                    Arc::clone(&self.client),
                    &self.graph,
                    opts,
                )))
            }
            _ => {
                let opts = odata::options(args)?;
                Ok(Box::new(odata::Feed::open(Arc::clone(&self.client), opts)?))
            }
        }
    }
}

/// `SharePoint.Files`, `SharePoint.Contents`, `SharePoint.Tables` (`allow_connectors:
/// ["sharepoint"]`).
pub struct SharePointConnector {
    client: Arc<http::Client>,
}

impl SharePointConnector {
    pub fn new(settings: Settings, credentials: Option<auth::Lookup>) -> Self {
        Self {
            client: Arc::new(http::Client::with_credentials(settings, credentials)),
        }
    }
}

impl Connector for SharePointConnector {
    fn name(&self) -> &'static str {
        "sharepoint"
    }

    fn handles(&self, function: &str) -> bool {
        sharepoint::Function::of(function).is_some()
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let opts = sharepoint::options(function, args)?;
        Ok(Box::new(sharepoint::Call::open(Arc::clone(&self.client), opts)))
    }
}

/// `Hdfs.Files`, `Hdfs.Contents` (`allow_connectors: ["hdfs"]`).
pub struct HdfsConnector {
    client: Arc<http::Client>,
}

impl HdfsConnector {
    pub fn new(settings: Settings, credentials: Option<auth::Lookup>) -> Self {
        Self {
            client: Arc::new(http::Client::with_credentials(settings, credentials)),
        }
    }
}

impl Connector for HdfsConnector {
    fn name(&self) -> &'static str {
        "hdfs"
    }

    fn handles(&self, function: &str) -> bool {
        hdfs::Function::of(function).is_some()
    }

    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let opts = hdfs::options(function, args)?;
        Ok(Box::new(hdfs::Call::open(Arc::clone(&self.client), opts)))
    }
}

/// `SDMX.Contents` (`allow_connectors: ["sdmx"]`): anonymous only, as Learn documents.
pub struct SdmxConnector {
    client: Arc<http::Client>,
}

impl SdmxConnector {
    pub fn new(settings: Settings) -> Self {
        Self {
            client: Arc::new(http::Client::new(settings)),
        }
    }
}

impl Connector for SdmxConnector {
    fn name(&self) -> &'static str {
        "sdmx"
    }

    fn handles(&self, function: &str) -> bool {
        function == sdmx::FUNCTION
    }

    fn open(&self, _: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let opts = sdmx::options(args)?;
        Ok(Box::new(sdmx::Call::open(Arc::clone(&self.client), opts)))
    }
}
