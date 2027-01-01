//! `Cognite.Contents(project [, environment])`, Power Query's Cognite Data Fusion (OData)
//! connector: a Cognite Data Fusion (CDF) project's OData service, read through
//! [`crate::odata::Feed`] with a Microsoft Entra ID organizational account only (Learn lists no
//! other kind; any other credential is refused before a request is sent).
//!
//! - `project` (Learn's *Data Source Identifier*) is a project name, read at
//!   `{environment}/odata/{apiVersion}/projects/{project}` (Cognite's documented service URL), or
//!   an http or https URL (a data model's service URL), read as given. `tenantId=…` after a `?` is
//!   dropped (it picks the tenant of Desktop's sign-in); any other query option is refused, a
//!   custom query (`$filter`, `$select`…) by name.
//! - `environment` (*CDF API URL*, default [`DEFAULT_ENVIRONMENT`]) is the cluster's URL, its path
//!   at most one segment, the API version (Learn's `https://bluefield.cognitedata.com/20230821`);
//!   without one the version is [`API_VERSION`]. How the connector builds the service URL from it
//!   is BIcraft's reading: neither Learn nor Cognite states the rule.
//! - The navigation table is the service document's entity sets, as `OData.Feed` gives them.
//!
//! See docs/formats/cognite.md.
//! Role: connect connector

use std::sync::Arc;

use bicraft_data::connect::{Arg, ConnectError};

use crate::dynamics::require_entra;
use crate::http::{self, Client, unsupported};
use crate::odata::{self, Feed};

/// `Cognite.Contents`.
pub const FUNCTION: &str = "Cognite.Contents";
/// The CDF API URL when the call gives none (Learn's sample).
pub const DEFAULT_ENVIRONMENT: &str = "https://api.cognitedata.com";
/// The API version of the service URL when the environment names none (Cognite: the
/// asset-centric service's latest).
pub const API_VERSION: &str = "v1";
/// Longest project name or API version taken (characters).
const MAX_NAME: usize = 255;

/// Whether `t` is a name BIcraft puts in a URL path as is: ASCII letters, digits, `-` and `_`.
fn plain(t: &str) -> bool {
    !t.is_empty()
        && t.len() <= MAX_NAME
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The identifier without its query, after checking that query holds only `tenantId`.
fn identifier(text: &str) -> Result<&str, ConnectError> {
    let text = text.split('#').next().unwrap_or(text);
    let Some((head, query)) = text.split_once('?') else {
        return Ok(text);
    };
    for kv in query.split('&').filter(|kv| !kv.is_empty()) {
        let k = http::decode_component(kv.split_once('=').map_or(kv, |(k, _)| k));
        if k.eq_ignore_ascii_case("tenantId") {
            continue;
        }
        return Err(unsupported(if k.starts_with('$') {
            format!(
                "{FUNCTION}: custom OData queries (`{}`) are not supported by bicraft: give a project \
                 name or a data model URL, then filter and choose columns in the query",
                http::clip(&k)
            )
        } else {
            format!(
                "{FUNCTION}: the query option `{}` is not supported (only tenantId is)",
                http::clip(&k)
            )
        }));
    }
    Ok(head)
}

/// The service URL of `environment` (a CDF API URL) and `project`.
fn service_url(environment: &str, project: &str) -> Result<String, ConnectError> {
    let env = environment.trim();
    http::check_url(env)?;
    if env.contains(['?', '#']) {
        return Err(unsupported(format!(
            "{FUNCTION}: the CDF API URL takes no query or fragment"
        )));
    }
    let (scheme, rest) = env.split_once("://").unwrap_or(("https", env));
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let version = match segments.as_slice() {
        [] => API_VERSION,
        [v] if plain(v) => v,
        _ => {
            return Err(unsupported(format!(
                "{FUNCTION}: the CDF API URL must be the cluster's URL, with at most the API version \
                 after it (https://<cluster>.cognitedata.com or https://<cluster>.cognitedata.com/20230821), \
                 not `{}`",
                http::clip(env)
            )));
        }
    };
    if host.is_empty() {
        return Err(unsupported(format!("{FUNCTION}: the CDF API URL names no host")));
    }
    Ok(format!("{scheme}://{host}/odata/{version}/projects/{project}"))
}

/// Checks a `Cognite.Contents` call's arguments: the OData options of its service.
pub fn options(args: &[Arg]) -> Result<odata::Options, ConnectError> {
    if args.len() > 2 {
        return Err(unsupported(format!(
            "{FUNCTION} takes the data source identifier (project) and the CDF API URL (environment)"
        )));
    }
    let id = match args.first() {
        Some(Arg::Text(t)) if !t.trim().is_empty() => identifier(t.trim())?.trim(),
        _ => {
            return Err(unsupported(format!(
                "{FUNCTION}: give the data source identifier (a CDF project name, or a data model URL) \
                 as text"
            )));
        }
    };
    let environment = match args.get(1) {
        None | Some(Arg::Null) => None,
        Some(Arg::Text(t)) if t.trim().is_empty() => None,
        Some(Arg::Text(t)) => Some(t.trim()),
        Some(_) => {
            return Err(unsupported(format!(
                "{FUNCTION}: the CDF API URL (environment) must be text or null"
            )));
        }
    };
    let low = id.get(..8).unwrap_or(id).to_ascii_lowercase();
    let url = if low.starts_with("http://") || low.starts_with("https://") {
        // a data model's (or any) service URL: the environment is not used
        http::check_url(id)?;
        id.trim_end_matches('/').to_string()
    } else if plain(id) {
        service_url(environment.unwrap_or(DEFAULT_ENVIRONMENT), id)?
    } else {
        return Err(unsupported(format!(
            "{FUNCTION}: `{}` is not a CDF project name (letters, digits, - and _) or an http or https \
             URL",
            http::clip(id)
        )));
    };
    Ok(odata::Options {
        url,
        headers: Vec::new(),
        query: Vec::new(),
        timeout: None,
        more_columns: false,
        function_overloads: None,
        omit_nulls: false,
    })
}

/// Opens the service of a checked call, after checking that its credential is a Microsoft Entra
/// sign-in.
pub fn open(client: Arc<Client>, opts: odata::Options) -> Result<Feed, ConnectError> {
    require_entra(&client, &opts.url, FUNCTION, &opts.url)?;
    Feed::open(client, opts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(args: &[Arg]) -> Result<String, String> {
        options(args).map(|o| o.url).map_err(|e| e.message)
    }

    fn t(s: &str) -> Arg {
        Arg::Text(s.into())
    }

    /// The service URL comes from the project and the CDF API URL, the API version from the
    /// latter's path (Learn's samples).
    #[test]
    fn the_service_url_is_built_from_the_arguments() {
        assert_eq!(
            url(&[t("publicdata")]).unwrap(),
            "https://api.cognitedata.com/odata/v1/projects/publicdata"
        );
        assert_eq!(
            url(&[t("publicdata"), t("https://az-eastus-1.cognitedata.com/")]).unwrap(),
            "https://az-eastus-1.cognitedata.com/odata/v1/projects/publicdata"
        );
        assert_eq!(
            url(&[t("publicdata"), t("https://bluefield.cognitedata.com/20230821"),]).unwrap(),
            "https://bluefield.cognitedata.com/odata/20230821/projects/publicdata"
        );
        assert_eq!(
            url(&[t("publicdata?tenantId=contoso.onmicrosoft.com"), Arg::Null]).unwrap(),
            "https://api.cognitedata.com/odata/v1/projects/publicdata"
        );
        let model = "https://westeurope-1.cognitedata.com/odata/20230821/projects/p/models/spaces/s/datamodels/m/versions/1";
        assert_eq!(url(&[t(model), t("https://ignored.example")]).unwrap(), model);
    }

    #[test]
    fn what_it_does_not_run_is_refused() {
        for (args, want) in [
            (vec![t("publicdata?$filter=Name eq 'x'")], "custom OData queries"),
            (vec![t("publicdata?foo=1")], "foo"),
            (vec![t("public data")], "not a CDF project name"),
            (vec![t("p/../x")], "not a CDF project name"),
            (
                vec![t("p"), t("https://api.cognitedata.com/a/b")],
                "at most the API version",
            ),
            (
                vec![t("p"), t("ftp://api.cognitedata.com")],
                "not an http or https URL",
            ),
            (vec![t("p"), t("https://api.cognitedata.com?x=1")], "no query"),
            (vec![t("p"), Arg::Number(1.0)], "text or null"),
            (vec![], "data source identifier"),
            (
                vec![t("p"), Arg::Null, Arg::Null],
                "takes the data source identifier",
            ),
        ] {
            let e = url(&args).unwrap_err();
            assert!(e.contains(want), "{args:?}: {e}");
        }
    }
}
