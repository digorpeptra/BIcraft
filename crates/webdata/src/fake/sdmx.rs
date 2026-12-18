//! A synthetic SDMX REST data service for tests (feature `fake-server`): one dataflow answered
//! as an SDMX-CSV 1.0 data message, written from the SDMX-CSV field guide and the SDMX 2.1 REST
//! API over data made up here.
//! Role: serve connector (test)
//!
//! [`DATA_PATH`] answers the dataflow `SYN:PRICES(1.0)` (dimensions `FREQ`, `REF_AREA`,
//! `TIME_PERIOD`, the measure `OBS_VALUE`, a coded attribute `OBS_STATUS` and a free-text one
//! `COMMENT`): three observations, one without a value. With `labels=both` in `Accept` each
//! header and coded value carries its name in the first language of `Accept-Language` the
//! service has (`en` or `fr`, a tag shortened from the right until it matches), else in `en`, the
//! default; a name missing in French falls back to English, and one code has no name at all. A
//! French answer is `;`-delimited with `,` decimals, as the field guide allows for the client's
//! locale. An `Accept` without the SDMX-CSV media type gets a `406`. [`XML_PATH`] answers an
//! SDMX-ML message, [`NO_MEASURE_PATH`] a CSV without `OBS_VALUE`, [`BAD_VALUE_PATH`] a value
//! that is not a number; any other path is a `404` (the REST API's "no results").

use super::{FakeHttp, Reply, Request, start};

/// The dataflow's data query.
pub const DATA_PATH: &str = "/rest/data/SYN,PRICES,1.0/A..";
/// An SDMX-ML answer.
pub const XML_PATH: &str = "/rest/data/xml";
/// A message without a measure column.
pub const NO_MEASURE_PATH: &str = "/rest/data/no-measure";
/// An observation value that is not a number.
pub const BAD_VALUE_PATH: &str = "/rest/data/bad-value";

/// The SDMX-CSV media type.
const CSV: &str = "application/vnd.sdmx.data+csv";

/// The names of the codes and components, `(code, English, French)`; `None`: no name.
const NAMES: &[(&str, Option<&str>, Option<&str>)] = &[
    (
        "SYN:PRICES(1.0)",
        Some("Synthetic prices"),
        Some("Prix synthétiques"),
    ),
    ("FREQ", Some("Frequency"), Some("Fréquence")),
    ("REF_AREA", Some("Reference area"), Some("Zone de référence")),
    ("TIME_PERIOD", Some("Time period"), Some("Période")),
    (
        "OBS_STATUS",
        Some("Observation status"),
        Some("Statut de l'observation"),
    ),
    ("COMMENT", Some("Comment"), Some("Commentaire")),
    ("A", Some("Annual"), Some("Annuel")),
    ("N1", Some("North"), Some("Nord")),
    // no French name: the English one is given
    ("S1", Some("South"), None),
    ("OK", Some("Normal value"), Some("Valeur normale")),
    ("MISS", Some("Missing value"), Some("Valeur manquante")),
    // no name in any language
    ("X9", None, None),
];

/// The observations: dataflow, frequency, area, period, value, status, comment.
const ROWS: &[[&str; 7]; 3] = &[
    ["SYN:PRICES(1.0)", "A", "N1", "2024", "12.5", "OK", ""],
    [
        "SYN:PRICES(1.0)",
        "A",
        "N1",
        "2025",
        "",
        "MISS",
        "Not yet published",
    ],
    [
        "SYN:PRICES(1.0)",
        "A",
        "S1",
        "2024",
        "7.25",
        "X9",
        "Revised, see notes",
    ],
];

/// The columns of [`ROWS`], and whether each is coded.
const COLUMNS: [(&str, bool); 7] = [
    ("DATAFLOW", true),
    ("FREQ", true),
    ("REF_AREA", true),
    ("TIME_PERIOD", false),
    ("OBS_VALUE", false),
    ("OBS_STATUS", true),
    ("COMMENT", false),
];

/// The language the service answers in: the first of `Accept-Language` it has, else English.
fn language(r: &Request) -> &'static str {
    let Some(header) = r.header("Accept-Language") else {
        return "en";
    };
    for range in header.split(',') {
        let mut tag = range.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        loop {
            match tag.as_str() {
                "en" => return "en",
                "fr" => return "fr",
                _ => {}
            }
            match tag.rfind('-') {
                Some(i) => tag.truncate(i),
                None => break,
            }
        }
    }
    "en"
}

/// `code: name` in `lang` (French falling back to English), or the code when it has no name.
fn labelled(code: &str, lang: &str) -> String {
    let name = NAMES
        .iter()
        .find(|(c, _, _)| *c == code)
        .and_then(|(_, en, fr)| if lang == "fr" { fr.or(*en) } else { *en });
    match name {
        Some(n) => format!("{code}: {n}"),
        None => code.to_string(),
    }
}

fn quoted(field: &str, delim: char) -> String {
    if field.contains([delim, '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// The data message, labelled or not, in `lang`.
fn message(labels: bool, lang: &str) -> String {
    let delim = if lang == "fr" { ';' } else { ',' };
    let sep = delim.to_string();
    let mut out = String::new();
    let header: Vec<String> = COLUMNS
        .iter()
        .map(|(c, _)| {
            // DATAFLOW and OBS_VALUE are fixed terms
            if labels && *c != "DATAFLOW" && *c != "OBS_VALUE" {
                quoted(&labelled(c, lang), delim)
            } else {
                c.to_string()
            }
        })
        .collect();
    out.push_str(&header.join(&sep));
    out.push_str("\r\n");
    for row in ROWS {
        let cells: Vec<String> = row
            .iter()
            .zip(COLUMNS)
            .map(|(v, (col, coded))| {
                let v = if col == "OBS_VALUE" && lang == "fr" {
                    v.replace('.', ",")
                } else if labels && coded && !v.is_empty() {
                    labelled(v, lang)
                } else {
                    v.to_string()
                };
                quoted(&v, delim)
            })
            .collect();
        out.push_str(&cells.join(&sep));
        out.push_str("\r\n");
    }
    out
}

/// The service.
pub fn sdmx(r: &Request, _: &str) -> Reply {
    let accept = r.header("Accept").unwrap_or("");
    let path = r.path();
    if path == XML_PATH {
        return Reply::new(
            200,
            "application/vnd.sdmx.genericdata+xml;version=2.1",
            "<?xml version=\"1.0\"?><message:GenericData/>",
        );
    }
    if !accept.contains(CSV) {
        return Reply::new(406, "text/plain", "Not Acceptable");
    }
    let lang = language(r);
    let body = match path {
        DATA_PATH => message(accept.contains("labels=both"), lang),
        NO_MEASURE_PATH => "DATAFLOW,FREQ\r\nSYN:PRICES(1.0),A\r\n".to_string(),
        BAD_VALUE_PATH => "DATAFLOW,FREQ,OBS_VALUE\r\nSYN:PRICES(1.0),A,n/a\r\n".to_string(),
        _ => return Reply::new(404, "text/plain", "No results found"),
    };
    let mut reply = Reply::new(200, &format!("{CSV}; version=1.0.0; charset=utf-8"), body);
    reply.headers.push(("Content-Language".into(), lang.into()));
    reply
}

/// A server running [`sdmx`].
pub fn start_sdmx() -> std::io::Result<FakeHttp> {
    start(std::sync::Arc::new(sdmx))
}
