//! `IntuneV2.Contents(dataWarehouseAsuUri [, options])`, Power Query's Intune Data Warehouse
//! (v2) connector: the Intune Data Warehouse's OData v4 feed, read through
//! [`crate::odata::Feed`] with a Microsoft Entra ID organizational account only (Learn lists no
//! other kind; any other credential is refused before a request is sent).
//!
//! - `dataWarehouseAsuUri` is the feed URL the Intune admin center gives
//!   (`https://fef.<location>.manage.microsoft.com/…/DataWarehouseFEService?api-version=v1.0`).
//!   Its query options are sent with every request: the service document, `$metadata`, each
//!   entity set and its next pages; `api-version=v1.0` is added when the URL names none.
//! - `options.maxHistoryDays` (1 to 7, 14 or 30, Learn's values) is sent as the query option
//!   `maxhistorydays`, which the warehouse applies to the collections keyed by date.
//! - The navigation table is the service document's entity sets (`Name`, `Data`, `Signature`
//!   `"table"`, `Kind` `"Table"`), as `OData.Feed` gives them; a set's rows follow
//!   `@odata.nextLink` on the feed's origin, within the page and row caps of [`crate::Settings`].
//! - Folding is the OData connector's, limited to what the warehouse accepts: a `$filter` only
//!   when every condition is on `DateKey` or `RowLastModifiedDateTimeUTC` ([`FILTER_PROPERTIES`]),
//!   no `$orderby`; the evaluator filters and sorts the rest once the rows are read.
//!
//! See docs/formats/intune.md.
//! Role: connect connector

use std::sync::Arc;

use bicraft_data::connect::{Arg, ConnectError};

use crate::dynamics::require_entra;
use crate::http::{self, Client, unsupported};
use crate::odata::{self, Feed};

/// `IntuneV2.Contents`.
pub const FUNCTION: &str = "IntuneV2.Contents";
/// The `api-version` sent when the feed URL names none (Learn, Intune Data Warehouse API).
pub const API_VERSION: &str = "v1.0";
/// The resource of the Intune Data Warehouse's access tokens (Learn, Intune Data Warehouse
/// application-only authentication), as a Microsoft Entra scope.
pub const TOKEN_SCOPE: &str = "https://api.manage.microsoft.com/.default";
/// The domain of Intune's service hosts (the feed's `fef.<location>.manage.microsoft.com`).
const HOST_SUFFIX: &str = ".manage.microsoft.com";
/// `maxHistoryDays` values Learn allows.
const HISTORY_DAYS: [u32; 9] = [1, 2, 3, 4, 5, 6, 7, 14, 30];
/// Most query options of a feed URL.
const MAX_QUERY: usize = 32;
/// The only properties the warehouse filters on (Learn, Intune Data Warehouse API endpoint:
/// `lt`, `le`, `eq`, `ge`, `gt` joined by `and`; any other is a bad request).
pub const FILTER_PROPERTIES: [&str; 2] = ["DateKey", "RowLastModifiedDateTimeUTC"];

/// The token scope of an Intune feed URL: [`TOKEN_SCOPE`] when the URL is on an Intune service
/// host, else `None` (the source's own default).
pub fn token_scope(url: &str) -> Option<&'static str> {
    let rest = url.trim().split_once("://")?.1;
    let host = rest.split(['/', '?', '#', ':']).next()?.to_ascii_lowercase();
    host.ends_with(HOST_SUFFIX).then_some(TOKEN_SCOPE)
}

/// The query options of `query` (the text after `?`), decoded.
fn pairs(query: &str) -> Result<Vec<(String, String)>, ConnectError> {
    let mut out = Vec::new();
    for kv in query.split('&').filter(|kv| !kv.is_empty()) {
        if out.len() >= MAX_QUERY {
            return Err(unsupported(format!(
                "{FUNCTION}: the feed URL has more than {MAX_QUERY} query options"
            )));
        }
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        let (k, v) = (http::decode_component(k), http::decode_component(v));
        if k.is_empty() || k.starts_with('$') {
            return Err(unsupported(format!(
                "{FUNCTION}: the feed URL's query option `{}` is not a custom query option",
                http::clip(&k)
            )));
        }
        out.push((k, v));
    }
    Ok(out)
}

/// Checks an `IntuneV2.Contents` call's arguments: the OData options of its feed.
pub fn options(args: &[Arg]) -> Result<odata::Options, ConnectError> {
    if args.len() > 2 {
        return Err(unsupported(format!(
            "{FUNCTION} takes the feed URL (dataWarehouseAsuUri) and an options record"
        )));
    }
    let url = match args.first() {
        Some(Arg::Text(u)) if !u.trim().is_empty() => u.trim(),
        _ => {
            return Err(unsupported(format!(
                "{FUNCTION}: give the OData feed URL of the Intune Data Warehouse (Intune admin \
                 center, Reports, Data warehouse) as text"
            )));
        }
    };
    http::check_url(url)?;
    let url = url.split('#').next().unwrap_or(url);
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let mut query = pairs(query)?;
    if !query.iter().any(|(k, _)| k.eq_ignore_ascii_case("api-version")) {
        query.push(("api-version".into(), API_VERSION.into()));
    }
    match args.get(1) {
        None | Some(Arg::Null) => {}
        Some(Arg::Record(fields)) => {
            for (name, v) in fields {
                match (name.as_str(), v) {
                    (_, Arg::Null) => {}
                    ("maxHistoryDays", Arg::Number(n))
                        if HISTORY_DAYS.iter().any(|d| f64::from(*d) == *n) =>
                    {
                        query.retain(|(k, _)| !k.eq_ignore_ascii_case("maxhistorydays"));
                        query.push(("maxhistorydays".into(), format!("{n}")));
                    }
                    ("maxHistoryDays", _) => {
                        return Err(unsupported(format!(
                            "{FUNCTION}: `maxHistoryDays` must be 1, 2, 3, 4, 5, 6, 7, 14 or 30"
                        )));
                    }
                    (other, _) => {
                        return Err(unsupported(format!(
                            "{FUNCTION}: the option `{}` is not supported (it takes maxHistoryDays)",
                            http::clip(other)
                        )));
                    }
                }
            }
        }
        Some(_) => return Err(unsupported(format!("{FUNCTION}: the options must be a record"))),
    }
    Ok(odata::Options {
        url: path.to_string(),
        headers: Vec::new(),
        query,
        timeout: None,
        more_columns: false,
        function_overloads: None,
        omit_nulls: false,
    })
}

/// Opens the feed of a checked call, after checking that its credential is a Microsoft Entra
/// sign-in.
pub fn open(client: Arc<Client>, opts: odata::Options) -> Result<Feed, ConnectError> {
    require_entra(&client, &opts.url, FUNCTION, &opts.url)?;
    let mut feed = Feed::open(client, opts)?;
    feed.query_on_metadata();
    feed.filter_only(&FILTER_PROPERTIES);
    Ok(feed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_of_intune_hosts_only() {
        assert_eq!(
            token_scope("https://fef.msua06.manage.microsoft.com/ReportingService/DataWarehouseFEService"),
            Some(TOKEN_SCOPE)
        );
        assert_eq!(token_scope("https://manage.microsoft.com.example.com/x"), None);
        assert_eq!(token_scope("https://contoso.example.com/odata"), None);
    }
}
