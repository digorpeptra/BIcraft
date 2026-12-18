//! `SDMX.Contents(url, option, language)`: an SDMX REST data query read as an SDMX-CSV 1.0 data
//! message, one row per observation, codes, labels or both as the display option says.
//! Role: load connector
//!
//! Microsoft Learn's *SIS-CC SDMX* connector page documents the function (a data query URL, a
//! display format `"Show codes and labels"`, `"Show codes only"` or `"Show labels only"`, an
//! optional label language preference of IETF BCP 47 tags), Anonymous authentication only, and
//! SDMX-CSV as the one format read. The message's layout and its `labels=both` form
//! (`FREQ: Frequency`) come from the SDMX-CSV 1.0 field guide; the `Accept` and `Accept-Language`
//! headers from the SDMX 2.1 RESTful API (docs/formats/sdmx.md).
//!
//! One `GET` of the URL, anonymous, through the web connectors' client (size cap, deadline,
//! redirects, cache). The message is read by `bicraft-data`'s RFC 4180 reader within the row
//! limit and [`MAX_COLUMNS`]; anything that is not an SDMX-CSV data message is an error.

use std::sync::Arc;

use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, NavEntry, RemoteColumn, RemoteQuery, RemoteRows, RemoteType,
    RemoteValue, Source,
};
use bicraft_data::csv::{CsvOptions, read_csv};
use bicraft_data::{CellValue, Limits};

use crate::http::{Client, Request, check_url, clip, source, unsupported};

/// The M function this connector runs.
pub const FUNCTION: &str = "SDMX.Contents";
/// The media type asked for: SDMX-CSV 1.0, each coded value with its localised name.
pub const ACCEPT: &str = "application/vnd.sdmx.data+csv; version=1.0.0; labels=both";
/// The measure column of every SDMX-CSV data message.
pub const OBS_VALUE: &str = "OBS_VALUE";
/// The first column of every SDMX-CSV data message.
pub const DATAFLOW: &str = "DATAFLOW";
/// Most columns of one message.
pub const MAX_COLUMNS: usize = 1000;
/// Longest label language preference sent.
const MAX_LANGUAGE: usize = 256;
/// Longest code taken before `": "`.
const MAX_CODE: usize = 256;

/// The display format of a call (Learn's *Display format*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    /// `"Show codes and labels"`: `FREQ: Frequency`.
    CodesAndLabels,
    /// `"Show codes only"`: `FREQ`.
    Codes,
    /// `"Show labels only"`: `Frequency`.
    Labels,
}

/// The display format a call names: one of Learn's three values (case and surrounding spaces
/// ignored).
pub fn display(text: &str) -> Result<Display, ConnectError> {
    match text.trim().to_ascii_lowercase().as_str() {
        "show codes and labels" => Ok(Display::CodesAndLabels),
        "show codes only" => Ok(Display::Codes),
        "show labels only" => Ok(Display::Labels),
        _ => Err(unsupported(format!(
            "{FUNCTION}: the display format must be \"Show codes and labels\", \"Show codes only\" \
             or \"Show labels only\", not \"{}\"",
            clip(text)
        ))),
    }
}

/// A call's checked arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub url: String,
    pub display: Display,
    /// The `Accept-Language` value, when the call gives a language preference.
    pub language: Option<String>,
}

/// Checks a label language preference: language tags, `*`, weights and separators only.
fn language(text: &str) -> Result<Option<String>, ConnectError> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let ok = t.len() <= MAX_LANGUAGE
        && t.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" -*,;=.".contains(&b));
    if !ok {
        return Err(unsupported(format!(
            "{FUNCTION}: the label language preference must be IETF BCP 47 tags separated by \
             commas (\"fr-CH, fr, en\"), not \"{}\"",
            clip(text)
        )));
    }
    Ok(Some(t.to_string()))
}

/// Checks a call's arguments: `(url, option)` or `(url, option, language)`.
pub fn options(args: &[Arg]) -> Result<Options, ConnectError> {
    let (url, option, lang) = match args {
        [u, o] => (u, o, None),
        [u, o, l] => (u, o, Some(l)),
        _ => {
            return Err(unsupported(format!(
                "{FUNCTION} takes a data query URL, a display format and an optional label \
                 language ({} arguments given)",
                args.len()
            )));
        }
    };
    let Arg::Text(url) = url else {
        return Err(unsupported(format!(
            "{FUNCTION}: the data query URL must be text"
        )));
    };
    let url = url.trim().to_string();
    check_url(&url)?;
    let Arg::Text(option) = option else {
        return Err(unsupported(format!(
            "{FUNCTION}: the display format must be text"
        )));
    };
    let display = display(option)?;
    let language = match lang {
        None | Some(Arg::Null) => None,
        Some(Arg::Text(t)) => language(t)?,
        Some(_) => {
            return Err(unsupported(format!(
                "{FUNCTION}: the label language preference must be text"
            )));
        }
    };
    Ok(Options {
        url,
        display,
        language,
    })
}

/// The request of a call.
pub fn request(opts: &Options) -> Request {
    let mut headers = vec![("Accept".to_string(), ACCEPT.to_string())];
    if let Some(l) = &opts.language {
        headers.push(("Accept-Language".to_string(), l.clone()));
    }
    Request {
        url: opts.url.clone(),
        headers,
        ..Request::default()
    }
}

/// Whether `s` can be the code before `": "`: an SDMX id, or a dataflow reference
/// `AGENCY:ID(VERSION)`.
fn is_code(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_CODE
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_@$-.:()".contains(&b))
}

/// A header or value as a code and its label (`"FREQ: Frequency"`), or a code alone.
fn split(text: &str) -> (&str, Option<&str>) {
    match text.split_once(": ") {
        Some((code, label)) if is_code(code) => (code, Some(label)),
        _ => (text, None),
    }
}

/// What a header or value shows under `display`.
fn shown(text: &str, display: Display) -> String {
    let (code, label) = split(text);
    match display {
        Display::CodesAndLabels => text.to_string(),
        Display::Codes => code.to_string(),
        Display::Labels => label.unwrap_or(code).to_string(),
    }
}

/// An observation value: a decimal number, or null when empty or `NaN`; `comma` reads `,` as the
/// decimal separator (a `;`-delimited message).
fn number(text: &str, comma: bool) -> Result<Option<f64>, String> {
    let t = text.trim();
    if t.is_empty() || t == "NaN" {
        return Ok(None);
    }
    let t = if comma && !t.contains('.') {
        t.replacen(',', ".", 1)
    } else {
        t.to_string()
    };
    let digits = t.bytes().any(|b| b.is_ascii_digit());
    let chars = t
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'+' | b'-' | b'e' | b'E'));
    match t.parse::<f64>() {
        Ok(x) if digits && chars && x.is_finite() => Ok(Some(x)),
        _ => Err(format!("`{}` is not a number", clip(text))),
    }
}

fn data_error(m: impl Into<String>) -> ConnectError {
    source(format!("{FUNCTION}: {}", m.into()))
}

/// Reads an SDMX-CSV 1.0 data message into one row per observation: the columns in the message's
/// order, named and filled as `display` says, `OBS_VALUE` a number column; at most `max_rows`
/// rows (more is [`ConnectErrorKind::Limit`]).
pub fn parse(body: &[u8], display: Display, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let text = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
    let delimiter = match text.strip_prefix(DATAFLOW.as_bytes()).and_then(|r| r.first()) {
        Some(b',') => ',',
        Some(b';') => ';',
        _ => {
            return Err(data_error(
                "the service did not answer an SDMX-CSV data message (it must start with \
                 DATAFLOW and a comma or semicolon; the connector reads SDMX-CSV only)",
            ));
        }
    };
    let opts = CsvOptions {
        delimiter: Some(delimiter),
        has_header: true,
        infer_types: false,
        limits: Limits {
            max_rows,
            max_columns: MAX_COLUMNS,
            ..Limits::default()
        },
        ..CsvOptions::default()
    };
    let table = read_csv(text, &opts).map_err(|e| match e {
        bicraft_data::Error::LimitExceeded(m) => {
            ConnectError::new(ConnectErrorKind::Limit, format!("{FUNCTION}: {m}"))
        }
        other => data_error(format!("the SDMX-CSV message cannot be read: {other}")),
    })?;
    let rows = table.row_count();
    let cols = table.into_columns();
    let obs = cols
        .iter()
        .position(|c| split(&c.name).0 == OBS_VALUE)
        .ok_or_else(|| data_error("the SDMX-CSV message has no OBS_VALUE column"))?;
    let mut columns: Vec<RemoteColumn> = Vec::with_capacity(cols.len());
    for (i, c) in cols.iter().enumerate() {
        let name = shown(&c.name, display);
        if columns.iter().any(|x| x.name == name) {
            return Err(data_error(format!(
                "two columns are named `{}` (choose another display format)",
                clip(&name)
            )));
        }
        columns.push(RemoteColumn {
            name,
            ty: if i == obs {
                RemoteType::Double
            } else {
                RemoteType::Text
            },
            comparable: false,
            padded_text: false,
            binary_collation: None,
        });
    }
    let comma = delimiter == ';';
    let mut out: Vec<Vec<RemoteValue>> = (0..rows).map(|_| Vec::with_capacity(cols.len())).collect();
    for (i, c) in cols.iter().enumerate() {
        for (r, (row, v)) in out.iter_mut().zip(&c.values).enumerate() {
            let text = match v {
                CellValue::Null => None,
                CellValue::Text(t) => Some(t.as_str()),
                _ => return Err(data_error("the SDMX-CSV reader gave a typed value")),
            };
            let value = match text {
                None => RemoteValue::Null,
                Some(t) if i == obs => match number(t, comma) {
                    Ok(Some(x)) => RemoteValue::Double(x),
                    Ok(None) => RemoteValue::Null,
                    Err(m) => {
                        return Err(data_error(format!(
                            "OBS_VALUE of observation {}: {m}",
                            r.saturating_add(1)
                        )));
                    }
                },
                Some("") => RemoteValue::Null,
                Some(t) => RemoteValue::Text(shown(t, display)),
            };
            row.push(value);
        }
    }
    Ok(RemoteRows { columns, rows: out })
}

/// One `SDMX.Contents` call: a table (nothing folds into it).
pub struct Call {
    client: Arc<Client>,
    opts: Options,
    rows: Option<RemoteRows>,
}

impl Call {
    pub fn open(client: Arc<Client>, opts: Options) -> Self {
        Self {
            client,
            opts,
            rows: None,
        }
    }

    fn read(&mut self, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        if let Some(r) = &self.rows {
            return Ok(r.clone());
        }
        let max = usize::try_from(self.client.settings().max_response_bytes).unwrap_or(usize::MAX);
        let r = self.client.send(&request(&self.opts), max, false)?;
        if !(200..300).contains(&r.status) {
            return Err(source(format!(
                "{FUNCTION} failed to get data from '{}' ({}): {}",
                clip(&self.opts.url),
                r.status,
                r.reason
            )));
        }
        let rows = parse(&r.body, self.opts.display, max_rows)?;
        self.rows = Some(rows.clone());
        Ok(rows)
    }
}

impl Source for Call {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }

    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Err(unsupported(format!("{FUNCTION} returns a table")))
    }

    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(self.read(Limits::default().max_rows)?.columns)
    }

    fn fetch(&mut self, _: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let r = self.read(max_rows)?;
        if r.rows.len() > max_rows {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("{FUNCTION}: more than {max_rows} rows"),
            ));
        }
        Ok(r)
    }

    fn root_is_table(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_options() {
        let t = |s: &str| Arg::Text(s.into());
        let o = options(&[t(" https://h/rest/data/F/A.. "), t("show CODES only")]).unwrap();
        assert_eq!(
            (o.url.as_str(), o.display, o.language),
            ("https://h/rest/data/F/A..", Display::Codes, None)
        );
        let o = options(&[t("https://h/x"), t("Show labels only"), t("fr-CH, fr;q=0.9, en")]).unwrap();
        assert_eq!(o.language.as_deref(), Some("fr-CH, fr;q=0.9, en"));
        let req = request(&o);
        assert!(
            req.headers
                .iter()
                .any(|(n, v)| n == "Accept" && v.contains("labels=both"))
        );
        assert!(req.headers.iter().any(|(n, _)| n == "Accept-Language"));
        for bad in [
            vec![t("https://h/x")],
            vec![t("ftp://h/x"), t("Show codes only")],
            vec![t("https://h/x"), t("Codes only")],
            vec![t("https://h/x"), t("Show codes only"), t("fr\r\nX-Evil: 1")],
            vec![t("https://h/x"), t("Show codes only"), Arg::Number(1.0)],
            vec![t("https://h/x"), t("Show codes only"), Arg::Null, Arg::Null],
        ] {
            assert!(options(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn codes_labels_and_numbers() {
        assert_eq!(split("FREQ: Frequency"), ("FREQ", Some("Frequency")));
        assert_eq!(
            split("ESTAT:NA_MAIN(1.6): Main: aggregates"),
            ("ESTAT:NA_MAIN(1.6)", Some("Main: aggregates"))
        );
        assert_eq!(
            split("Revised in 2024: see notes"),
            ("Revised in 2024: see notes", None)
        );
        assert_eq!(number(" 12.5 ", false), Ok(Some(12.5)));
        assert_eq!(number("12,4", true), Ok(Some(12.4)));
        assert_eq!(number("NaN", false), Ok(None));
        for bad in ["12,4", "inf", "1e999", "n/a", "--"] {
            assert!(number(bad, false).is_err(), "{bad}");
        }
    }
}
