//! `GoogleSheets.Contents(url)`: a Google Sheets spreadsheet, exported as an Office Open XML
//! workbook through the Google Drive API v3 and read as `Excel.Workbook(…, null, true)`.
//! Role: load connector
//!
//! Microsoft Learn's *Google Sheets* connector page documents one argument, the spreadsheet's
//! URL, which must start with `https://docs.google.com/spreadsheets/d/`; the connector takes the
//! spreadsheet's id from it and ignores the rest, and its Navigator lists the spreadsheet's
//! sheets. Google's `files.export` (Drive API v3) returns a spreadsheet as a workbook (MIME type
//! [`XLSX`]) of at most 10 MB, one sheet per sheet, so BIcraft's own workbook reader lists them
//! with their `Data` ([`bicraft_data::connect::Connector::returns_workbook`]).
//!
//! The request carries the session's Google access token as a bearer header, sent only to the
//! API root: a token for the `drive.readonly` scope (Google's OAuth 2.0 scopes) reads every
//! spreadsheet the account can open. See docs/formats/google-sheets.md.

use std::sync::Arc;

use bicraft_data::connect::{Arg, ConnectError, ConnectErrorKind, Connector, Source};
use serde_json::Value;

use crate::Settings;
use crate::auth::{Credential, Secret};
use crate::http::{self, Client, Request, clip, encode, source, unsupported};

/// The M function this connector runs.
pub const FUNCTION: &str = "GoogleSheets.Contents";
/// The start every spreadsheet URL must have (Microsoft Learn, *Google Sheets*, URL parsing).
pub const URL_PREFIX: &str = "https://docs.google.com/spreadsheets/d/";
/// The root of Google's Drive API v3.
pub const DEFAULT_API_ROOT: &str = "https://www.googleapis.com/drive/v3/";
/// The export format: an Office Open XML workbook (Google Drive, *Export MIME types*).
pub const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
/// Largest export read: Drive exports at most 10 MB (`files.export`).
pub const MAX_EXPORT_BYTES: usize = 10 << 20;
/// Longest spreadsheet id taken.
const MAX_ID: usize = 256;

/// Where the access token comes from, asked for each request (`Err`: why there is none, shown to
/// the user).
pub type TokenProvider = Arc<dyn Fn() -> Result<Secret, String> + Send + Sync>;

/// The spreadsheet id of a Google Sheets URL: what follows [`URL_PREFIX`] up to the next `/`,
/// `?` or `#`. Other URLs, and ids with other characters than letters, digits, `-` and `_`, are
/// refused.
pub fn spreadsheet_id(url: &str) -> Result<String, ConnectError> {
    let url = url.trim();
    let rest = url
        .get(..URL_PREFIX.len())
        .filter(|p| p.eq_ignore_ascii_case(URL_PREFIX))
        .and_then(|_| url.get(URL_PREFIX.len()..))
        .ok_or_else(|| {
            unsupported(format!(
                "{FUNCTION}: `{}` is not a Google Sheets URL; it must start with {URL_PREFIX}",
                clip(url)
            ))
        })?;
    let id = rest.split(['/', '?', '#']).next().unwrap_or("");
    if id.is_empty()
        || id.len() > MAX_ID
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(unsupported(format!(
            "{FUNCTION}: `{}` names no spreadsheet id after {URL_PREFIX}",
            clip(url)
        )));
    }
    Ok(id.to_string())
}

/// An API root as requests use it (ending with `/`): `https://…`, or `http://` to a loopback
/// address (tests and private endpoints).
pub fn api_root(text: &str) -> Result<String, String> {
    let t = text.trim();
    http::check_url(t).map_err(|e| e.message)?;
    let lower = t.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("http://") {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = match host.strip_prefix('[') {
            Some(v6) => v6.split(']').next().map(|h| format!("[{h}]")).unwrap_or_default(),
            None => host.split(':').next().unwrap_or("").to_string(),
        };
        if !["127.0.0.1", "localhost", "[::1]"].contains(&host.as_str()) {
            return Err("plain HTTP is allowed to a loopback address only; use https://".into());
        }
    }
    if t.contains(['?', '#']) {
        return Err("the API root takes no query or fragment".into());
    }
    Ok(if t.ends_with('/') {
        t.to_string()
    } else {
        format!("{t}/")
    })
}

/// The export request of spreadsheet `id`.
pub fn export_url(api_root: &str, id: &str) -> String {
    format!("{api_root}files/{}/export?mimeType={}", encode(id), encode(XLSX))
}

/// `GoogleSheets.Contents` (`allow_connectors: ["googlesheets"]`).
pub struct GoogleSheetsConnector {
    client: Client,
    api_root: String,
}

impl GoogleSheetsConnector {
    /// A connector whose requests go to `api_root` ([`api_root`] checks it) with the token
    /// `token` gives; the token is sent to no other URL.
    pub fn new(settings: Settings, api_root_url: &str, token: TokenProvider) -> Result<Self, String> {
        let root = api_root(api_root_url)?;
        let scope = root.clone();
        let lookup: crate::auth::Lookup = Arc::new(move |url: &str| {
            url.starts_with(&scope).then(|| match token() {
                Ok(token) => Credential::Bearer { token },
                Err(reason) => Credential::Unavailable { reason },
            })
        });
        Ok(Self {
            client: Client::with_credentials(settings, Some(lookup)),
            api_root: root,
        })
    }

    /// The workbook of the spreadsheet `url` names, at most `max_bytes` (and
    /// [`MAX_EXPORT_BYTES`]).
    pub fn export(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        let id = spreadsheet_id(url)?;
        let limit = max_bytes.min(MAX_EXPORT_BYTES);
        let r = Request {
            url: export_url(&self.api_root, &id),
            ..Request::default()
        };
        let resp = self.client.send(&r, limit, false)?;
        if resp.status == 200 {
            if !resp.body.starts_with(b"PK\x03\x04") {
                return Err(source(format!(
                    "{FUNCTION}: Google Drive did not export spreadsheet {id} as a workbook"
                )));
            }
            if resp.body.len() > limit {
                return Err(ConnectError::new(
                    ConnectErrorKind::Limit,
                    format!("{FUNCTION}: the export of spreadsheet {id} is larger than {limit} bytes"),
                ));
            }
            return Ok(resp.body.to_vec());
        }
        Err(answer_error(&id, resp.status, &resp.body))
    }
}

/// The error of a Drive answer other than 200, from its status and its JSON error (`error.message`,
/// `error.errors[].reason`).
pub fn answer_error(id: &str, status: u16, body: &[u8]) -> ConnectError {
    let json: Option<Value> = serde_json::from_slice(body).ok();
    let error = json.as_ref().and_then(|j| j.get("error"));
    let message = error
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .map(clip)
        .unwrap_or_default();
    let reasons: Vec<&str> = error
        .and_then(|e| e.get("errors"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| e.get("reason").and_then(Value::as_str))
        .collect();
    let said = if message.is_empty() {
        format!("HTTP {status}")
    } else {
        format!("HTTP {status}: {message}")
    };
    if reasons.contains(&"exportSizeLimitExceeded") {
        return ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{FUNCTION}: spreadsheet {id} is larger than Google Drive exports ({said})"),
        );
    }
    match status {
        401 => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{FUNCTION}: Google refused the access token ({said}); sign in again \
                 (source.credentials {{kind: googlesheets}})"
            ),
        ),
        403 => ConnectError::new(
            ConnectErrorKind::Credentials,
            format!(
                "{FUNCTION}: the signed-in Google account may not read spreadsheet {id}, or the token \
                 lacks a Drive read scope ({said})"
            ),
        ),
        404 => source(format!(
            "{FUNCTION}: no spreadsheet {id}, or the signed-in Google account cannot see it ({said})"
        )),
        _ => source(format!(
            "{FUNCTION}: Google Drive answered {said} for spreadsheet {id}"
        )),
    }
}

/// The spreadsheet URL of a call: exactly one text argument.
fn url_arg(args: &[Arg]) -> Result<&str, ConnectError> {
    match args {
        [Arg::Text(url)] => Ok(url),
        [_] => Err(unsupported(format!(
            "{FUNCTION}: the spreadsheet URL must be text"
        ))),
        _ => Err(unsupported(format!(
            "{FUNCTION} takes one argument, the spreadsheet's URL ({} given)",
            args.len()
        ))),
    }
}

impl Connector for GoogleSheetsConnector {
    fn name(&self) -> &'static str {
        "googlesheets"
    }

    fn handles(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn open(&self, function: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Err(unsupported(format!("`{function}` returns a workbook")))
    }

    fn returns_binary(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn returns_workbook(&self, function: &str) -> bool {
        function == FUNCTION
    }

    fn contents(&self, _: &str, args: &[Arg], max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        self.export(url_arg(args)?, max_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_come_from_the_documented_url_form_only() {
        let id = "1BxiMVs0XRA5nFMdKvBdBZjgmUUqptlbs74OgvE2upms";
        for url in [
            format!("{URL_PREFIX}{id}"),
            format!("{URL_PREFIX}{id}/edit#gid=0"),
            format!("{URL_PREFIX}{id}?usp=sharing"),
            format!(" HTTPS://DOCS.GOOGLE.COM/spreadsheets/d/{id}/edit "),
        ] {
            assert_eq!(spreadsheet_id(&url).unwrap(), id, "{url}");
        }
        for bad in [
            "http://docs.google.com/spreadsheets/d/abc".to_string(),
            "https://docs.google.com/document/d/abc".to_string(),
            "https://drive.google.com/file/d/abc".to_string(),
            URL_PREFIX.to_string(),
            format!("{URL_PREFIX}/edit"),
            format!("{URL_PREFIX}a%2Fb"),
            format!("{URL_PREFIX}{}", "a".repeat(MAX_ID + 1)),
            "https://docs.google.com.evil.example/spreadsheets/d/abc".to_string(),
        ] {
            assert!(spreadsheet_id(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn api_roots_are_https_or_loopback() {
        assert_eq!(api_root(DEFAULT_API_ROOT).unwrap(), DEFAULT_API_ROOT);
        assert_eq!(
            api_root("http://127.0.0.1:9/drive/v3").unwrap(),
            "http://127.0.0.1:9/drive/v3/"
        );
        assert!(api_root("http://[::1]:9/").is_ok());
        for bad in [
            "http://example.com/",
            "ftp://127.0.0.1/",
            "https://h/?a=1",
            "http://127.0.0.1.evil/",
        ] {
            assert!(api_root(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn drive_errors_map_to_their_kinds() {
        let big = br#"{"error":{"code":403,"message":"This file is too large to be exported.","errors":[{"reason":"exportSizeLimitExceeded"}]}}"#;
        assert_eq!(answer_error("x", 403, big).kind, ConnectErrorKind::Limit);
        assert_eq!(answer_error("x", 401, b"").kind, ConnectErrorKind::Credentials);
        assert_eq!(answer_error("x", 403, b"{}").kind, ConnectErrorKind::Credentials);
        assert_eq!(
            answer_error("x", 404, b"not json").kind,
            ConnectErrorKind::DataSource
        );
        assert_eq!(answer_error("x", 500, b"").kind, ConnectErrorKind::DataSource);
    }
}
