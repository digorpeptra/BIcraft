//! Elasticsearch's search API, the reader of an index when `ElasticSearch.Database` names a
//! `keyColumnName` (Microsoft Learn, *Elasticsearch*: the column that receives the document
//! identifiers), since the SQL API gives no document `_id`. From Elastic's public documentation
//! (*Search*, *Paginate search results*, *Open point in time*, *Close point in time*): a point in
//! time is opened on the index (`POST /<index>/_pit?keep_alive=1m`), each page is a `POST
//! /_search` naming it (no index in the path) with `size`, `sort` on `_shard_doc`,
//! `track_total_hits: false`, `_source: false`, the fields read in `fields`, and from the second
//! page the previous page's last `sort` values as `search_after`; each answer's `pit_id`, the
//! latest identifier, names it for the next page. The point in time is closed (`DELETE /_pit`)
//! whenever the read ends: read to the end, stopped early or failed.
//!
//! The SQL API reads its columns through the same `fields` option (Elastic, *SQL limitations*), so
//! a hit's `fields` give the values the SQL path gives: an object's dotted leaves, dates in
//! `strict_date_optional_time` (asked for). `fields` answers lists: none is null, one is the
//! value, more is refused by the field's name, as the SQL API refuses an array by default. A
//! search with shard failures or that timed out is an error, never a partial table.
//!
//! Every input is bounded as the SQL answers are: hits of a page, the identifiers, the point in
//! time's and the `sort` values' sizes; anything else is an error, never a panic.
//!
//! Role: load row

use std::time::Instant;

use bicraft_data::connect::{
    Chunks, ConnectError, ConnectErrorKind, RemoteColumn, RemoteQuery, RemoteType, RemoteValue,
};
use serde_json::{Map, Value, json};

use crate::answer::{self, MAX_CURSOR};
use crate::client::{self, Client, Flow, Target};
use crate::{Credential, Dialect, Field, OpenSearchSource, unsupported};

const D: Dialect = Dialect::Elasticsearch;

/// How long the point in time stays open after each request (it needs only to last until the
/// next page).
pub const KEEP_ALIVE: &str = "1m";
/// Longest document identifier accepted (bytes); Elasticsearch's own cap is 512.
const MAX_ID: usize = 4096;
/// Most values of a hit's `sort`.
const MAX_SORT: usize = 16;
/// The date format asked for date fields, the one the SQL API's JSON answers use.
const DATE_FORMAT: &str = "strict_date_optional_time";

/// One hit: the document's identifier, its `fields` (a list of values each) and its `sort`
/// values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hit {
    pub id: String,
    pub fields: Map<String, Value>,
    pub sort: Vec<Value>,
}

/// One page of a search's answer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hits {
    /// The point in time's latest identifier, when the answer gives one.
    pub pit_id: Option<String>,
    pub hits: Vec<Hit>,
}

fn object(bytes: &[u8]) -> Result<Map<String, Value>, ConnectError> {
    let v: Value = serde_json::from_slice(bytes)
        .map_err(|e| answer::protocol(D, format!("the answer is not JSON: {e}")))?;
    let Value::Object(o) = v else {
        return Err(answer::protocol(D, "the answer is not a JSON object"));
    };
    if o.contains_key("error") {
        let e = answer::read_error(bytes).unwrap_or_default();
        return Err(ConnectError::new(
            ConnectErrorKind::DataSource,
            format!("{}: {}", D.product(), e.text()),
        ));
    }
    Ok(o)
}

/// A point in time's identifier: a short text of printable ASCII.
fn pit_text(v: Option<&Value>) -> Result<Option<String>, ConnectError> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s))
            if !s.is_empty() && s.len() <= MAX_CURSOR && s.bytes().all(|b| b.is_ascii_graphic()) =>
        {
            Ok(Some(s.clone()))
        }
        Some(_) => Err(answer::protocol(D, "the point in time's id is not a short text")),
    }
}

/// The identifier of an opened point in time (`{"id": …}`).
pub fn read_pit(bytes: &[u8]) -> Result<String, ConnectError> {
    pit_text(object(bytes)?.get("id"))?
        .ok_or_else(|| answer::protocol(D, "the opened point in time has no id"))
}

/// Reads one page of a search's answer, at most `max_rows` hits.
pub fn read_hits(bytes: &[u8], max_rows: usize) -> Result<Hits, ConnectError> {
    let o = object(bytes)?;
    if o.get("timed_out") == Some(&Value::Bool(true)) {
        return Err(ConnectError::new(
            ConnectErrorKind::DataSource,
            format!("{}: the search timed out on the cluster", D.product()),
        ));
    }
    let failed = o
        .get("_shards")
        .and_then(|s| s.get("failed"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if failed > 0 {
        return Err(ConnectError::new(
            ConnectErrorKind::DataSource,
            format!(
                "{}: {failed} shards of the index failed to answer the search",
                D.product()
            ),
        ));
    }
    let pit_id = pit_text(o.get("pit_id"))?;
    let Some(Value::Array(list)) = o.get("hits").and_then(|h| h.get("hits")) else {
        return Err(answer::protocol(D, "the answer has no hits.hits list"));
    };
    if list.len() > max_rows {
        return Err(ConnectError::new(
            ConnectErrorKind::Limit,
            format!("{}: a page has more than {max_rows} hits", D.product()),
        ));
    }
    let mut hits = Vec::with_capacity(list.len());
    for h in list {
        let id = match h.get("_id") {
            Some(Value::String(s)) if !s.is_empty() && s.len() <= MAX_ID => s.clone(),
            _ => return Err(answer::protocol(D, "a hit has no _id")),
        };
        let fields = match h.get("fields") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(f)) => f.clone(),
            Some(_) => return Err(answer::protocol(D, "a hit's fields are not an object")),
        };
        let sort = match h.get("sort") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(s))
                if s.len() <= MAX_SORT && s.iter().all(|v| !v.is_array() && !v.is_object()) =>
            {
                s.clone()
            }
            Some(_) => return Err(answer::protocol(D, "a hit's sort values are not a short list")),
        };
        hits.push(Hit { id, fields, sort });
    }
    Ok(Hits { pit_id, hits })
}

/// The M value of a field of a hit (its `fields` entry, `None` when absent), of type `ty`,
/// `os_type` its Elasticsearch type name: no value is null, one value is read as the SQL path
/// reads it, several values are refused.
pub fn cell(ty: RemoteType, os_type: &str, values: Option<&Value>) -> Result<RemoteValue, String> {
    match values {
        None | Some(Value::Null) => Ok(RemoteValue::Null),
        Some(Value::Array(v)) => match v.as_slice() {
            [] => Ok(RemoteValue::Null),
            [one] => answer::value(ty, os_type, one),
            _ => Err(format!(
                "{} values (an array), which BIcraft does not read, as Elasticsearch's SQL API does not",
                v.len()
            )),
        },
        Some(other) => answer::value(ty, os_type, other),
    }
}

/// A search page's body: `size` hits of the point in time `pit` after `after`, the `fields`
/// (name, whether it is a date) and no `_source`.
pub fn body(pit: &str, size: u32, fields: &[(&str, bool)], after: Option<&[Value]>) -> String {
    let fields: Vec<Value> = fields
        .iter()
        .map(|(name, date)| {
            if *date {
                json!({"field": name, "format": DATE_FORMAT})
            } else {
                json!({"field": name})
            }
        })
        .collect();
    let mut b = json!({
        "size": size,
        "pit": {"id": pit, "keep_alive": KEEP_ALIVE},
        "sort": [{"_shard_doc": "asc"}],
        "track_total_hits": false,
        "_source": false,
        "fields": fields,
    });
    if let (Some(after), Some(o)) = (after, b.as_object_mut()) {
        o.insert("search_after".into(), Value::Array(after.to_vec()));
    }
    b.to_string()
}

/// An index name as one path segment: every byte but the unreserved ones percent-encoded, so it
/// stays one segment under the client's prefix.
fn segment(index: &str) -> Result<String, ConnectError> {
    if index.is_empty() || index == "." || index == ".." || index.len() > 1024 {
        return Err(unsupported(format!(
            "{}: `{}` is not an index name BIcraft can search",
            D.product(),
            index.chars().take(80).collect::<String>()
        )));
    }
    let mut out = String::with_capacity(index.len());
    for b in index.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    Ok(out)
}

/// Reads `index` through a point in time, `size` hits a page, handing each page's hits to
/// `page` until the last page or until `page` stops the read; the point in time is closed
/// whatever happens once it is open.
pub(crate) fn read_index(
    client: &Client,
    credential: &Credential,
    index: &str,
    fields: &[(&str, bool)],
    size: u32,
    page: &mut dyn FnMut(Vec<Hit>) -> Result<Flow, ConnectError>,
) -> Result<(), ConnectError> {
    let deadline = Instant::now()
        .checked_add(client.timeout)
        .unwrap_or_else(Instant::now);
    let open = format!("/{}/_pit", segment(index)?);
    let bytes = client.send(
        credential,
        &Target::post(&open, &[("keep_alive", KEEP_ALIVE)]),
        "",
        deadline,
        client::ERROR_BYTES,
    )?;
    let mut pit = read_pit(&bytes)?;
    let r = pages(client, credential, &mut pit, fields, size.max(1), deadline, page);
    close(client, credential, &pit);
    r
}

fn pages(
    client: &Client,
    credential: &Credential,
    pit: &mut String,
    fields: &[(&str, bool)],
    size: u32,
    deadline: Instant,
    page: &mut dyn FnMut(Vec<Hit>) -> Result<Flow, ConnectError>,
) -> Result<(), ConnectError> {
    let mut after: Option<Vec<Value>> = None;
    let mut pages = 0usize;
    loop {
        pages = pages.saturating_add(1);
        if pages > client.max_pages {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!(
                    "{}: the answer has more than {} pages",
                    D.product(),
                    client.max_pages
                ),
            ));
        }
        let body = body(pit, size, fields, after.as_deref());
        let bytes = client.send(
            credential,
            &Target::post("/_search", &[]),
            &body,
            deadline,
            client.max_page_bytes,
        )?;
        let hits = read_hits(&bytes, client::MAX_PAGE_ROWS)?;
        if let Some(p) = hits.pit_id {
            *pit = p;
        }
        let count = hits.hits.len();
        let last = hits.hits.last().map(|h| h.sort.clone());
        if page(hits.hits)? == Flow::Stop || count < usize::try_from(size).unwrap_or(usize::MAX) {
            return Ok(());
        }
        match last {
            Some(s) if !s.is_empty() => after = Some(s),
            _ => return Err(answer::protocol(D, "a hit has no sort values to page after")),
        }
    }
}

/// Closes the point in time, waiting at most [`client::CLOSE_TIMEOUT`]; the answer is not read.
fn close(client: &Client, credential: &Credential, pit: &str) {
    let deadline = Instant::now()
        .checked_add(client::CLOSE_TIMEOUT)
        .unwrap_or_else(Instant::now);
    let target = Target {
        method: "DELETE",
        path: "/_pit",
        query: &[],
    };
    let body = json!({ "id": pit }).to_string();
    let _ = client.send(credential, &target, &body, deadline, client::ERROR_BYTES);
}

/// The key column: the documents' identifiers, as text.
pub(crate) fn key_column(name: &str) -> RemoteColumn {
    answer::column(name, "keyword")
}

/// The key column's name names a field of the index too: refused, the table would have two
/// columns of that name.
pub(crate) fn clash(key: &str, fields: &[Field]) -> Result<(), ConnectError> {
    if fields.iter().any(|f| f.column.name == key) {
        return Err(unsupported(format!(
            "{}: keyColumnName `{}` is also the name of a field of the index; choose another name",
            D.product(),
            key.chars().take(200).collect::<String>()
        )));
    }
    Ok(())
}

impl OpenSearchSource {
    /// [`bicraft_data::connect::Source::fetch_chunked`] through the search API, `key` the key
    /// column: the columns `q` reads (the key column first, then the index's fields, when it
    /// names none), its row limit; no filter (they stay in the evaluator, `folds_filter`).
    pub(crate) fn fetch_search(
        &mut self,
        q: &RemoteQuery,
        index: &str,
        fields: Vec<Field>,
        key: &str,
        max_rows: usize,
        chunk: &mut dyn FnMut(bicraft_data::connect::RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let product = D.product();
        if !q.filter.is_empty() || !q.sort.is_empty() || q.group.is_some() || !q.joins.is_empty() {
            return Err(unsupported(format!(
                "{product}: with keyColumnName, a filter, sort, grouping or join does not fold into the search"
            )));
        }
        clash(key, &fields)?;
        // `None`: the key column
        let read: Vec<Option<Field>> = match &q.columns {
            None => std::iter::once(None)
                .chain(fields.into_iter().map(Some))
                .collect(),
            Some(names) => names
                .iter()
                .map(|n| {
                    if n == key {
                        Ok(None)
                    } else {
                        crate::find_field(product, &fields, index, n).map(Some)
                    }
                })
                .collect::<Result<_, _>>()?,
        };
        if let Some(f) = read.iter().flatten().find(|f| crate::answer::unread(&f.column)) {
            return Err(crate::unread(product, f));
        }
        let columns: Vec<RemoteColumn> = read
            .iter()
            .map(|f| f.as_ref().map_or_else(|| key_column(key), |f| f.column.clone()))
            .collect();
        let mut chunks = Chunks::new(chunk);
        let limit = q.limit.map(|l| usize::try_from(l).unwrap_or(usize::MAX));
        if limit == Some(0) {
            return chunks.finish(columns);
        }
        let asked: Vec<(&str, bool)> = read
            .iter()
            .flatten()
            .map(|f| (f.column.name.as_str(), f.column.ty == RemoteType::DateTime))
            .collect();
        let size = match (self.fetch_size, limit) {
            (Some(f), Some(l)) => u32::try_from(l).map_or(f, |l| f.min(l)),
            (Some(f), None) => f,
            (None, _) => crate::MAX_FETCH_SIZE,
        };
        let c = self.credential()?;
        let mut count = 0usize;
        read_index(&self.client, &c, index, &asked, size, &mut |hits| {
            for hit in hits {
                if limit.is_some_and(|l| count >= l) {
                    return Ok(Flow::Stop);
                }
                if count >= max_rows {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("{product}: the answer has more than {max_rows} rows"),
                    ));
                }
                let mut values = Vec::with_capacity(read.len());
                for f in &read {
                    values.push(match f {
                        None => RemoteValue::Text(hit.id.clone()),
                        Some(f) => {
                            cell(f.column.ty, &f.os_type, hit.fields.get(&f.column.name)).map_err(|m| {
                                let name = f.column.name.chars().take(200).collect::<String>();
                                ConnectError::new(
                                    ConnectErrorKind::DataSource,
                                    format!(
                                        "{product}: the field `{name}` of the document `{}` has {m}",
                                        hit.id
                                    ),
                                )
                            })?
                        }
                    });
                }
                chunks.row(&columns, values)?;
                count = count.saturating_add(1);
            }
            Ok(if limit.is_some_and(|l| count >= l) {
                Flow::Stop
            } else {
                Flow::More
            })
        })?;
        chunks.finish(columns.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_and_cells() {
        let h = read_hits(
            br#"{"pit_id":"p2","timed_out":false,"_shards":{"total":1,"successful":1,"failed":0},
                "hits":{"hits":[{"_index":"i","_id":"a1","sort":[3],"fields":{"x.y":["v"]}},{"_id":"a2"}]}}"#,
            10,
        )
        .unwrap();
        assert_eq!(h.pit_id.as_deref(), Some("p2"));
        assert_eq!(h.hits.len(), 2);
        assert_eq!(h.hits.first().map(|x| x.sort.clone()), Some(vec![json!(3)]));
        for bad in [
            &br#"{"hits":{"hits":[{"fields":{}}]}}"#[..],
            br#"{"hits":{"hits":[{"_id":"a","sort":[[1]]}]}}"#,
            br#"{"hits":{}}"#,
            br#"{"timed_out":true,"hits":{"hits":[]}}"#,
            br#"{"_shards":{"failed":1},"hits":{"hits":[]}}"#,
            br#"{"pit_id":7,"hits":{"hits":[]}}"#,
        ] {
            assert!(read_hits(bad, 10).is_err(), "{}", String::from_utf8_lossy(bad));
        }
        assert!(read_hits(br#"{"hits":{"hits":[{"_id":"a"},{"_id":"b"}]}}"#, 1).is_err());
        assert_eq!(read_pit(br#"{"id":"abc=="}"#).unwrap(), "abc==");
        assert!(read_pit(br#"{"id":""}"#).is_err());
        let t = RemoteType::Text;
        assert_eq!(cell(t, "keyword", None).unwrap(), RemoteValue::Null);
        assert_eq!(cell(t, "keyword", Some(&json!([]))).unwrap(), RemoteValue::Null);
        assert_eq!(
            cell(t, "keyword", Some(&json!(["a"]))).unwrap(),
            RemoteValue::Text("a".into())
        );
        assert!(cell(t, "keyword", Some(&json!(["a", "b"]))).is_err());
        assert_eq!(segment("logs-2026.01").unwrap(), "logs-2026.01");
        assert_eq!(segment("a/../b").unwrap(), "a%2F..%2Fb");
        assert!(segment("..").is_err());
    }
}
