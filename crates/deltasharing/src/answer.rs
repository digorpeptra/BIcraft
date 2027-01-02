//! The answers of a Delta Sharing server, read as the open Delta Sharing protocol describes them
//! (`PROTOCOL.md` of github.com/delta-io/delta-sharing, Apache-2.0): a page of a listing (shares,
//! schemas or tables: `items` with their `name`, and `nextPageToken`), an error body
//! (`errorCode`, `message`), a profile file (`shareCredentialsVersion`, `endpoint`,
//! `bearerToken`, `expirationTime`), and the newline-delimited JSON of a table's metadata and
//! query: a `protocol` line, a `metaData` line with the Delta schema (`schemaString`) and the
//! partition columns, then one `file` line per Parquet file (its pre-signed `url`, `id`,
//! `partitionValues` and `size`).
//!
//! Only the Parquet response format with reader version 1 is read. The Delta response format
//! (`deltaProtocol`, `deltaMetadata`, `deltaSingleAction`), deletion vectors, change data feed
//! actions (`add`, `cdf`, `remove`) and asynchronous queries (`queryStatus`) are refused by name.
//! Every answer is hostile input: line lengths, item, file and column counts and text lengths are
//! bounded, and anything malformed is an error, never a panic.
//!
//! Role: read response

use serde_json::{Map, Value};

/// Longest name of a share, schema, table or column read, in characters.
pub const MAX_NAME: usize = 1024;
/// Longest page token kept, in bytes.
pub const MAX_TOKEN: usize = 8 << 10;
/// Longest pre-signed URL kept, in bytes.
pub const MAX_URL: usize = 16 << 10;
/// Most columns of a table's schema.
pub const MAX_COLUMNS: usize = 4096;
/// The only reader version of the Parquet response format BIcraft reads.
pub const READER_VERSION: i64 = 1;

/// Why an answer was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerError {
    /// Well-formed, but a feature BIcraft does not read (named in the message).
    Unsupported(String),
    /// Not an answer of the protocol.
    Malformed(String),
    /// Over one of the bounds.
    Limit(String),
}

impl std::fmt::Display for AnswerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AnswerError::Unsupported(m) | AnswerError::Malformed(m) | AnswerError::Limit(m) => f.write_str(m),
        }
    }
}

fn malformed(m: impl Into<String>) -> AnswerError {
    AnswerError::Malformed(m.into())
}

fn short(t: &str) -> String {
    t.chars().take(80).collect()
}

/// One page of a listing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    /// The items' names, in the server's order.
    pub names: Vec<String>,
    /// The next page's token; `None` (or an empty token) on the last page.
    pub next: Option<String>,
}

/// A name as the protocol gives it: text of 1 to [`MAX_NAME`] characters, no control character.
fn name_of(v: Option<&Value>, what: &str) -> Result<String, AnswerError> {
    match v {
        Some(Value::String(s))
            if !s.is_empty() && s.chars().count() <= MAX_NAME && !s.chars().any(char::is_control) =>
        {
            Ok(s.clone())
        }
        _ => Err(malformed(format!("the server gave {what} without a valid name"))),
    }
}

/// The JSON object of a whole body.
fn object(body: &[u8]) -> Result<Map<String, Value>, AnswerError> {
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Object(o)) => Ok(o),
        Ok(_) => Err(malformed("the answer is not a JSON object")),
        Err(e) => Err(malformed(format!("the answer is not JSON: {e}"))),
    }
}

/// A page of a listing of shares, schemas or tables, at most `max` items.
pub fn read_list(body: &[u8], max: usize) -> Result<Page, AnswerError> {
    let o = object(body)?;
    if let Some(e) = o.get("errorCode").and_then(|_| read_error(body)) {
        let parts = [e.code, e.message];
        let said: Vec<&str> = parts
            .iter()
            .map(String::as_str)
            .filter(|t| !t.is_empty())
            .collect();
        return Err(malformed(format!(
            "the server answered with an error: {}",
            said.join(": ")
        )));
    }
    let mut names = Vec::new();
    match o.get("items") {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            if items.len() > max {
                return Err(AnswerError::Limit(format!(
                    "the listing has more than {max} items"
                )));
            }
            for i in items {
                let Value::Object(i) = i else {
                    return Err(malformed("an item of the listing is not a JSON object"));
                };
                names.push(name_of(i.get("name"), "an item")?);
            }
        }
        Some(_) => return Err(malformed("the listing's `items` is not a list")),
    }
    let next = match o.get("nextPageToken") {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) if t.is_empty() => None,
        Some(Value::String(t)) if t.len() <= MAX_TOKEN => Some(t.clone()),
        Some(Value::String(_)) => {
            return Err(AnswerError::Limit(format!(
                "the listing's page token is longer than {MAX_TOKEN} bytes"
            )));
        }
        Some(_) => return Err(malformed("the listing's `nextPageToken` is not text")),
    };
    Ok(Page { names, next })
}

/// An error body: `{"errorCode": …, "message": …}`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ErrorBody {
    pub code: String,
    pub message: String,
}

/// The error body of a failed request, when it is one (each text at most 300 characters).
pub fn read_error(body: &[u8]) -> Option<ErrorBody> {
    let o = object(body).ok()?;
    let text = |k: &str| match o.get(k) {
        Some(Value::String(s)) => s.chars().filter(|c| !c.is_control()).take(300).collect(),
        _ => String::new(),
    };
    let e = ErrorBody {
        code: text("errorCode"),
        message: text("message"),
    };
    (!e.code.is_empty() || !e.message.is_empty()).then_some(e)
}

/// A profile file's bearer token and endpoint.
#[derive(Clone, PartialEq, Eq)]
pub struct Profile {
    /// The sharing server's URL (`endpoint`), as written.
    pub endpoint: String,
    pub token: String,
    /// `expirationTime` as written (ISO 8601), if any.
    pub expiration: Option<String>,
}

impl Profile {
    /// Whether `expirationTime` is past (a time that does not read is not).
    pub fn expired(&self) -> bool {
        self.expiration
            .as_deref()
            .and_then(|t| t.parse::<jiff::Timestamp>().ok())
            .is_some_and(|t| t < jiff::Timestamp::now())
    }
}

impl std::fmt::Debug for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Profile({}, token: ..)", self.endpoint)
    }
}

/// Longest profile file read, in bytes.
pub const MAX_PROFILE: usize = 64 << 10;

/// A profile file (`shareCredentialsVersion` 1, or a later version of type `bearer_token`): its
/// endpoint and bearer token. A profile of another type (OAuth client credentials, OIDC) is
/// refused by name: BIcraft signs in with a bearer token only. The token never appears in an
/// error.
pub fn read_profile(text: &[u8]) -> Result<Profile, AnswerError> {
    if text.len() > MAX_PROFILE {
        return Err(AnswerError::Limit(format!(
            "the profile file is larger than {MAX_PROFILE} bytes"
        )));
    }
    let o = match serde_json::from_slice::<Value>(text) {
        Ok(Value::Object(o)) => o,
        _ => return Err(malformed("the profile file is not a JSON object")),
    };
    match o.get("shareCredentialsVersion").and_then(Value::as_i64) {
        Some(v) if v >= 1 => {}
        _ => {
            return Err(malformed(
                "the profile file has no `shareCredentialsVersion` of 1 or more",
            ));
        }
    }
    match o.get("type") {
        None | Some(Value::Null) => {}
        Some(Value::String(t)) if t.eq_ignore_ascii_case("bearer_token") => {}
        Some(Value::String(t)) => {
            return Err(AnswerError::Unsupported(format!(
                "the profile's type `{}` is not read: BIcraft signs in to a Delta Sharing server with a bearer token \
                 only (no OIDC or OAuth sign-in)",
                short(t)
            )));
        }
        Some(_) => return Err(malformed("the profile's `type` is not text")),
    }
    let endpoint = match o.get("endpoint") {
        Some(Value::String(e)) if !e.trim().is_empty() && e.len() <= MAX_URL => e.trim().to_string(),
        _ => return Err(malformed("the profile file has no `endpoint`")),
    };
    let token = match o.get("bearerToken") {
        Some(Value::String(t))
            if !t.is_empty() && t.len() <= MAX_TOKEN && !t.chars().any(char::is_control) =>
        {
            t.clone()
        }
        _ => {
            return Err(malformed("the profile file has no valid `bearerToken`"));
        }
    };
    let expiration = match o.get("expirationTime") {
        Some(Value::String(t)) if t.len() <= 64 => Some(t.clone()),
        _ => None,
    };
    Ok(Profile {
        endpoint,
        token,
        expiration,
    })
}

/// A column type of a Delta schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeltaType {
    String,
    Long,
    Integer,
    Short,
    Byte,
    Float,
    Double,
    Decimal {
        precision: u32,
        scale: u32,
    },
    Boolean,
    Binary,
    Date,
    Timestamp,
    TimestampNtz,
    /// A type BIcraft does not read (`array`, `map`, `struct`, `variant`, …), by its name.
    Other(String),
}

/// One column of a table's schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: DeltaType,
}

/// `decimal(p,s)`: precision 1 to 38, scale at most the precision.
fn decimal(t: &str) -> Option<DeltaType> {
    let inner = t.strip_prefix("decimal(")?.strip_suffix(')')?;
    let (p, s) = inner.split_once(',')?;
    let precision: u32 = p.trim().parse().ok()?;
    let scale: u32 = s.trim().parse().ok()?;
    ((1..=38).contains(&precision) && scale <= precision).then_some(DeltaType::Decimal { precision, scale })
}

fn delta_type(v: &Value) -> DeltaType {
    match v {
        Value::String(t) => {
            let l = t.trim().to_ascii_lowercase();
            match l.as_str() {
                "string" => DeltaType::String,
                "long" => DeltaType::Long,
                "integer" => DeltaType::Integer,
                "short" => DeltaType::Short,
                "byte" => DeltaType::Byte,
                "float" => DeltaType::Float,
                "double" => DeltaType::Double,
                "boolean" => DeltaType::Boolean,
                "binary" => DeltaType::Binary,
                "date" => DeltaType::Date,
                "timestamp" => DeltaType::Timestamp,
                "timestamp_ntz" => DeltaType::TimestampNtz,
                _ => decimal(&l).unwrap_or_else(|| DeltaType::Other(short(t))),
            }
        }
        Value::Object(o) => match o.get("type") {
            Some(Value::String(t)) => DeltaType::Other(short(t)),
            _ => DeltaType::Other("an unnamed nested type".into()),
        },
        _ => DeltaType::Other("an unnamed type".into()),
    }
}

/// A table's schema: the JSON of `schemaString`, `{"type": "struct", "fields": [{name, type,
/// nullable, metadata}]}`, at most [`MAX_COLUMNS`] columns of distinct names (the case ignored).
pub fn read_schema(schema: &str) -> Result<Vec<Field>, AnswerError> {
    let o = match serde_json::from_str::<Value>(schema) {
        Ok(Value::Object(o)) => o,
        _ => return Err(malformed("the table's schema is not a JSON object")),
    };
    if o.get("type").and_then(Value::as_str) != Some("struct") {
        return Err(malformed("the table's schema is not a struct type"));
    }
    let Some(Value::Array(fields)) = o.get("fields") else {
        return Err(malformed("the table's schema has no fields"));
    };
    if fields.len() > MAX_COLUMNS {
        return Err(AnswerError::Limit(format!(
            "the table has more than {MAX_COLUMNS} columns"
        )));
    }
    let mut out: Vec<Field> = Vec::with_capacity(fields.len());
    for f in fields {
        let Value::Object(f) = f else {
            return Err(malformed("a field of the table's schema is not a JSON object"));
        };
        let name = name_of(f.get("name"), "a column")?;
        if out.iter().any(|x| x.name.eq_ignore_ascii_case(&name)) {
            return Err(malformed(format!(
                "the table's schema names the column `{}` twice",
                short(&name)
            )));
        }
        let ty = f
            .get("type")
            .map_or(DeltaType::Other("no type".into()), delta_type);
        out.push(Field { name, ty });
    }
    Ok(out)
}

/// A table's metadata: its columns and which of them are partition columns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Metadata {
    pub fields: Vec<Field>,
    pub partition_columns: Vec<String>,
}

/// One Parquet file of a table's query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileAction {
    /// The pre-signed URL (it carries its own authorization).
    pub url: String,
    pub id: String,
    /// The partition columns' values as the protocol serializes them (`None`: null).
    pub partition_values: Vec<(String, Option<String>)>,
    /// The file's size in bytes, when given.
    pub size: Option<u64>,
}

/// The answer of a table's metadata (no files) or query.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answer {
    pub metadata: Metadata,
    pub files: Vec<FileAction>,
}

/// The bounds of [`read_answer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnswerCaps {
    /// Longest line, in bytes.
    pub max_line: usize,
    /// Most files.
    pub max_files: usize,
}

impl Default for AnswerCaps {
    fn default() -> Self {
        Self {
            max_line: 16 << 20,
            max_files: 100_000,
        }
    }
}

fn refuse_delta(what: &str) -> AnswerError {
    AnswerError::Unsupported(format!(
        "the server answered in the Delta response format ({what}): BIcraft reads tables shared in the Parquet \
         format only, not tables that need responseformat=delta (deletion vectors, column mapping)"
    ))
}

fn protocol(p: &Value) -> Result<(), AnswerError> {
    let Value::Object(p) = p else {
        return Err(malformed("the `protocol` line is not a JSON object"));
    };
    if p.contains_key("deltaProtocol") {
        return Err(refuse_delta("deltaProtocol"));
    }
    match p.get("minReaderVersion").and_then(Value::as_i64) {
        Some(v) if v <= READER_VERSION => Ok(()),
        Some(v) => Err(AnswerError::Unsupported(format!(
            "the table needs Delta Sharing reader version {v}; BIcraft reads version {READER_VERSION}"
        ))),
        None => Err(malformed("the `protocol` line has no `minReaderVersion`")),
    }
}

fn metadata(m: &Value) -> Result<Metadata, AnswerError> {
    let Value::Object(m) = m else {
        return Err(malformed("the `metaData` line is not a JSON object"));
    };
    if m.contains_key("deltaMetadata") {
        return Err(refuse_delta("deltaMetadata"));
    }
    match m
        .get("format")
        .and_then(|f| f.get("provider"))
        .and_then(Value::as_str)
    {
        None => {}
        Some(p) if p.eq_ignore_ascii_case("parquet") => {}
        Some(p) => {
            return Err(AnswerError::Unsupported(format!(
                "the table's files are in the format `{}`; BIcraft reads Parquet files",
                short(p)
            )));
        }
    }
    let Some(Value::String(schema)) = m.get("schemaString") else {
        return Err(malformed("the `metaData` line has no `schemaString`"));
    };
    let fields = read_schema(schema)?;
    let mut partition_columns = Vec::new();
    match m.get("partitionColumns") {
        None | Some(Value::Null) => {}
        Some(Value::Array(cols)) => {
            for c in cols {
                let n = name_of(Some(c), "a partition column")?;
                if !fields.iter().any(|f| f.name == n) {
                    return Err(malformed(format!(
                        "the partition column `{}` is not a column of the table's schema",
                        short(&n)
                    )));
                }
                if !partition_columns.contains(&n) {
                    partition_columns.push(n);
                }
            }
        }
        Some(_) => return Err(malformed("`partitionColumns` is not a list")),
    }
    Ok(Metadata {
        fields,
        partition_columns,
    })
}

fn file(f: &Value) -> Result<FileAction, AnswerError> {
    let Value::Object(f) = f else {
        return Err(malformed("a `file` line is not a JSON object"));
    };
    if f.contains_key("deltaSingleAction") {
        return Err(refuse_delta("deltaSingleAction"));
    }
    if f.contains_key("deletionVectorFileId") {
        return Err(AnswerError::Unsupported(
            "a file of the table has a deletion vector, which BIcraft does not read".into(),
        ));
    }
    let url = match f.get("url") {
        Some(Value::String(u)) if !u.is_empty() && u.len() <= MAX_URL => u.clone(),
        _ => return Err(malformed("a file has no valid pre-signed `url`")),
    };
    let id = match f.get("id") {
        Some(Value::String(i)) if i.len() <= MAX_NAME => i.clone(),
        None | Some(Value::Null) => String::new(),
        _ => return Err(malformed("a file's `id` is not text")),
    };
    let mut partition_values = Vec::new();
    match f.get("partitionValues") {
        None | Some(Value::Null) => {}
        Some(Value::Object(pv)) => {
            if pv.len() > MAX_COLUMNS {
                return Err(AnswerError::Limit(format!(
                    "a file has more than {MAX_COLUMNS} partition values"
                )));
            }
            for (k, v) in pv {
                let v = match v {
                    Value::Null => None,
                    Value::String(s) => Some(s.clone()),
                    _ => return Err(malformed("a partition value is not text")),
                };
                partition_values.push((k.clone(), v));
            }
        }
        Some(_) => return Err(malformed("a file's `partitionValues` is not an object")),
    }
    let size = match f.get("size") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .ok_or_else(|| malformed("a file's `size` is not a whole number"))?,
        ),
    };
    Ok(FileAction {
        url,
        id,
        partition_values,
        size,
    })
}

/// The last line of an answer, which has a name of its own in the Delta format and may have none in the Parquet one
/// (*EndStreamAction* of the protocol): an error met once the answer had begun, or files that only another request gives.
fn end(o: &Map<String, Value>) -> Result<(), AnswerError> {
    let said = |k: &str| match o.get(k) {
        None | Some(Value::Null) => None,
        Some(Value::String(t)) => Some(
            t.chars()
                .filter(|c| !c.is_control())
                .take(300)
                .collect::<String>(),
        ),
        // (an error that is no text is one all the same)
        Some(v) => Some(short(&v.to_string())),
    };
    let error = said("errorMessage").or_else(|| said("errorCode"));
    if let Some(m) = error {
        return Err(malformed(format!("the server stopped the answer: {m}")));
    }
    if said("nextPageToken").is_some_and(|t| !t.is_empty()) {
        return Err(AnswerError::Unsupported(
            "the server gave the table's files in several pages, which BIcraft did not ask for and does not read".into(),
        ));
    }
    Ok(())
}

/// The newline-delimited JSON of a table's metadata or query: the `protocol` line first, the
/// `metaData` line second, then the `file` lines. A line of another action is refused by name
/// (change data feed, asynchronous queries); a line with no known action is skipped unless it
/// carries an `errorMessage` (the server stopped the answer), which is an error.
pub fn read_answer(body: &[u8], caps: &AnswerCaps) -> Result<Answer, AnswerError> {
    let mut proto = false;
    let mut meta: Option<Metadata> = None;
    let mut files = Vec::new();
    for line in body.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if line.len() > caps.max_line {
            return Err(AnswerError::Limit(format!(
                "a line of the answer is longer than {} bytes",
                caps.max_line
            )));
        }
        let o = match serde_json::from_slice::<Value>(line) {
            Ok(Value::Object(o)) => o,
            Ok(_) => return Err(malformed("a line of the answer is not a JSON object")),
            Err(e) => return Err(malformed(format!("a line of the answer is not JSON: {e}"))),
        };
        if let Some(p) = o.get("protocol") {
            if proto {
                return Err(malformed("the answer has two `protocol` lines"));
            }
            protocol(p)?;
            proto = true;
        } else if let Some(m) = o.get("metaData") {
            if !proto || meta.is_some() {
                return Err(malformed(
                    "the answer's `metaData` line does not follow its `protocol` line",
                ));
            }
            meta = Some(metadata(m)?);
        } else if let Some(f) = o.get("file") {
            if meta.is_none() {
                return Err(malformed("a `file` line comes before the `metaData` line"));
            }
            if files.len() >= caps.max_files {
                return Err(AnswerError::Limit(format!(
                    "the table has more than {} files",
                    caps.max_files
                )));
            }
            files.push(file(f)?);
        } else if ["add", "cdf", "remove"].iter().any(|k| o.contains_key(*k)) {
            return Err(AnswerError::Unsupported(
                "the server answered with change data feed actions, which BIcraft does not read".into(),
            ));
        } else if o.contains_key("queryStatus") {
            return Err(AnswerError::Unsupported(
                "the server answered an asynchronous query, which BIcraft does not run".into(),
            ));
        } else {
            end(o.get("endStreamAction").and_then(Value::as_object).unwrap_or(&o))?;
        }
    }
    match meta {
        Some(metadata) => Ok(Answer { metadata, files }),
        None => Err(malformed("the answer has no `protocol` and `metaData` lines")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An error told once the answer had begun, under its name or not, and files left to another page.
    #[test]
    fn an_answer_that_stops_on_the_way_is_no_answer() {
        let answer = |last: &str| {
            let schema = r#"{\"type\":\"struct\",\"fields\":[]}"#;
            let body = format!(
                "{{\"protocol\":{{\"minReaderVersion\":1}}}}\n{{\"metaData\":{{\"schemaString\":\"{schema}\"}}}}\n{last}"
            );
            read_answer(body.as_bytes(), &AnswerCaps::default())
        };
        for last in [
            r#"{"errorMessage":"lost"}"#,
            r#"{"endStreamAction":{"errorMessage":"lost"}}"#,
            r#"{"endStreamAction":{"errorMessage":{"why":"lost"}}}"#,
        ] {
            let e = answer(last).unwrap_err().to_string();
            assert!(e.contains("lost"), "{last}: {e}");
        }
        let more = answer(r#"{"endStreamAction":{"nextPageToken":"t"}}"#).unwrap_err();
        assert!(more.to_string().contains("several pages"), "{more}");
        for end in [
            r#"{"endStreamAction":{"refreshToken":"t","nextPageToken":""}}"#,
            r#"{"unknown":1}"#,
        ] {
            assert!(answer(end).is_ok(), "{end}");
        }
        let listed = read_list(br#"{"errorCode":"INTERNAL_ERROR","message":"lost"}"#, 10).unwrap_err();
        assert!(listed.to_string().contains("INTERNAL_ERROR: lost"), "{listed}");
    }

    #[test]
    fn schema_types() {
        let s = r#"{"type":"struct","fields":[
            {"name":"a","type":"long","nullable":true,"metadata":{}},
            {"name":"b","type":"decimal(10,2)","nullable":true,"metadata":{}},
            {"name":"c","type":{"type":"array","elementType":"string","containsNull":true},"nullable":true,"metadata":{}},
            {"name":"d","type":"timestamp_ntz","nullable":true,"metadata":{}}]}"#;
        let f = read_schema(s).unwrap();
        assert_eq!(f[0].ty, DeltaType::Long);
        assert_eq!(
            f[1].ty,
            DeltaType::Decimal {
                precision: 10,
                scale: 2
            }
        );
        assert_eq!(f[2].ty, DeltaType::Other("array".into()));
        assert_eq!(f[3].ty, DeltaType::TimestampNtz);
        assert!(
            read_schema(
                r#"{"type":"struct","fields":[{"name":"a","type":"long"},{"name":"A","type":"long"}]}"#
            )
            .is_err()
        );
        assert_eq!(decimal("decimal(39,0)"), None);
        assert_eq!(decimal("decimal(5,6)"), None);
    }

    #[test]
    fn answers_and_refusals() {
        let meta = r#"{"metaData":{"id":"t","format":{"provider":"parquet"},"schemaString":"{\"type\":\"struct\",\"fields\":[{\"name\":\"d\",\"type\":\"date\"}]}","partitionColumns":["d"]}}"#;
        let body = format!(
            "{{\"protocol\":{{\"minReaderVersion\":1}}}}\n{meta}\n{{\"file\":{{\"url\":\"https://x/f\",\"id\":\"1\",\"partitionValues\":{{\"d\":\"2026-01-02\"}},\"size\":3}}}}\n{{\"refreshToken\":\"r\"}}\n"
        );
        let a = read_answer(body.as_bytes(), &AnswerCaps::default()).unwrap();
        assert_eq!(a.metadata.partition_columns, ["d"]);
        assert_eq!(
            a.files[0].partition_values,
            [("d".to_string(), Some("2026-01-02".to_string()))]
        );
        let caps = AnswerCaps {
            max_files: 0,
            ..AnswerCaps::default()
        };
        assert!(matches!(
            read_answer(body.as_bytes(), &caps),
            Err(AnswerError::Limit(_))
        ));
        for bad in [
            "{\"protocol\":{\"minReaderVersion\":2}}",
            "{\"protocol\":{\"deltaProtocol\":{\"minReaderVersion\":3}}}",
            "{\"add\":{}}",
        ] {
            assert!(
                matches!(
                    read_answer(bad.as_bytes(), &AnswerCaps::default()),
                    Err(AnswerError::Unsupported(_))
                ),
                "{bad}"
            );
        }
        let stopped =
            format!("{{\"protocol\":{{\"minReaderVersion\":1}}}}\n{meta}\n{{\"errorMessage\":\"gone\"}}");
        assert!(read_answer(stopped.as_bytes(), &AnswerCaps::default()).is_err());
        assert!(read_answer(meta.as_bytes(), &AnswerCaps::default()).is_err());
    }

    #[test]
    fn listings_errors_and_profiles() {
        let p = read_list(
            br#"{"items":[{"name":"s1"},{"name":"s2","id":"x"}],"nextPageToken":""}"#,
            10,
        )
        .unwrap();
        assert_eq!((p.names.len(), p.next), (2, None));
        assert!(read_list(br#"{"items":[{"name":""}]}"#, 10).is_err());
        assert!(read_list(br#"{"items":[{"name":"a"},{"name":"b"}]}"#, 1).is_err());
        assert_eq!(
            read_error(br#"{"errorCode":"UNAUTHENTICATED","message":"no"}"#)
                .unwrap()
                .code,
            "UNAUTHENTICATED"
        );
        let pr = read_profile(br#"{"shareCredentialsVersion":1,"endpoint":"https://h/delta-sharing/","bearerToken":"tok-secret"}"#).unwrap();
        assert_eq!(pr.endpoint, "https://h/delta-sharing/");
        assert!(!format!("{pr:?}").contains("tok-secret"));
        let e = read_profile(
            br#"{"shareCredentialsVersion":2,"type":"oauth_client_credentials","endpoint":"https://h"}"#,
        )
        .unwrap_err();
        assert!(matches!(e, AnswerError::Unsupported(_)), "{e}");
    }
}
