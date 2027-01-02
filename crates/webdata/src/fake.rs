//! A scripted HTTP/1.1 server on 127.0.0.1 for tests (feature `fake-server`): every request is
//! answered by a handler and recorded. [`shop`] is a small synthetic site and OData v4 service
//! (JSON and CSV files, an HTML page, a 404, entity sets `Products` and `Categories` with
//! `$select`, `$filter` on whole-number comparisons, `$orderby`, `$top` and server-driven paging
//! two entities a page, and a second service `/sales/` with navigation, complex, collection and
//! duration properties), written for these tests. [`hdfs`] is a synthetic WebHDFS name node and
//! data node; [`google_drive`] a synthetic Google Drive API export of a workbook the test gives;
//! [`google_analytics`] a synthetic Google Analytics 4 Admin and Data API; [`intune`] a synthetic
//! Intune Data Warehouse feed; [`cognite`] a synthetic Cognite Data Fusion OData service; [`outlook`] a
//! synthetic Microsoft Graph (Outlook calendars and events);
//! [`smartsheet`] a synthetic Smartsheet REST API; [`sdmx`] a synthetic SDMX REST data service
//! answering SDMX-CSV.

pub mod google_analytics;
pub mod sdmx;
pub mod smartsheet;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// A request the server received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    /// The path and query, as sent.
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        let hex = |j: usize| b.get(j).and_then(|x| char::from(*x).to_digit(16));
        match (c, hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
                i += 3;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Request {
    /// The path, without the query.
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or("")
    }

    /// A query parameter, decoded.
    pub fn query(&self, name: &str) -> Option<String> {
        let q = self.target.split_once('?')?.1;
        q.split('&').find_map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (decode(k) == name).then(|| decode(v))
        })
    }

    /// The decoded target (`/odata/Products?$top=2`).
    pub fn decoded(&self) -> String {
        decode(&self.target)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// An answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    /// More response headers (`Retry-After`).
    pub headers: Vec<(String, String)>,
    /// How the body is sent.
    pub framing: Framing,
}

/// How a [`Reply`]'s body is sent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Framing {
    /// With its length.
    #[default]
    Length,
    /// In chunks of a few bytes.
    Chunked,
    /// With its length, then the connection ends half way.
    CutLength,
    /// In chunks, then the connection ends half way.
    CutChunked,
}

impl Reply {
    pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: content_type.into(),
            body: body.into(),
            headers: Vec::new(),
            framing: Framing::Length,
        }
    }

    pub fn json(body: impl Into<String>) -> Self {
        Self::new(200, "application/json", body.into())
    }

    /// This answer with one more header.
    #[must_use]
    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    pub fn status(status: u16) -> Self {
        Self::new(status, "text/plain", format!("status {status}"))
    }
}

/// Answers a request; the second argument is the server's base URL (`http://127.0.0.1:port`).
pub type Handler = Arc<dyn Fn(&Request, &str) -> Reply + Send + Sync>;

/// A running server; dropping it stops it.
pub struct FakeHttp {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<Request>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl FakeHttp {
    /// `http://127.0.0.1:port` followed by `path`.
    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    /// The requests received so far.
    pub fn seen(&self) -> Vec<Request> {
        match self.seen.lock() {
            Ok(s) => s.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }
}

impl Drop for FakeHttp {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_secs(1));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Starts a server answering with `handler`.
pub fn start(handler: Handler) -> std::io::Result<FakeHttp> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let (s2, stop2) = (Arc::clone(&seen), Arc::clone(&stop));
    let base = format!("http://{addr}");
    let thread = std::thread::spawn(move || {
        for conn in listener.incoming() {
            if stop2.load(Ordering::SeqCst) {
                break;
            }
            let Ok(conn) = conn else { continue };
            let (h, s, b) = (Arc::clone(&handler), Arc::clone(&s2), base.clone());
            let _ = bicraft_env::threads::let_go(std::thread::Builder::new(), move || {
                let _ = serve(conn, &h, &s, &b);
            });
        }
    });
    Ok(FakeHttp {
        addr,
        seen,
        stop,
        thread: Some(thread),
    })
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        301 => "Moved Permanently",
        302 => "Found",
        307 => "Temporary Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

fn serve(conn: TcpStream, h: &Handler, seen: &Mutex<Vec<Request>>, base: &str) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut out = conn.try_clone()?;
    let mut r = BufReader::new(conn);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, target) = (
        parts.next().unwrap_or("").to_string(),
        parts.next().unwrap_or("").to_string(),
    );
    let mut headers = Vec::new();
    loop {
        let mut l = String::new();
        if r.read_line(&mut l)? == 0 || l.trim().is_empty() || headers.len() > 100 {
            break;
        }
        if let Some((n, v)) = l.split_once(':') {
            headers.push((n.trim().to_string(), v.trim().to_string()));
        }
    }
    let len = headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0)
        .min(1 << 20);
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    let req = Request {
        method,
        target,
        headers,
        body,
    };
    if let Ok(mut s) = seen.lock() {
        s.push(req.clone());
    }
    let reply = h(&req, base);
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nConnection: close\r\n",
        reply.status,
        reason(reply.status),
        reply.content_type,
    );
    let chunked = matches!(reply.framing, Framing::Chunked | Framing::CutChunked);
    if chunked {
        head.push_str("Transfer-Encoding: chunked\r\n");
    } else {
        head.push_str(&format!("Content-Length: {}\r\n", reply.body.len()));
    }
    if (300..400).contains(&reply.status) {
        head.push_str(&format!("Location: {}\r\n", String::from_utf8_lossy(&reply.body)));
    }
    for (n, v) in &reply.headers {
        head.push_str(&format!("{n}: {v}\r\n"));
    }
    head.push_str("\r\n");
    out.write_all(head.as_bytes())?;
    let cut = matches!(reply.framing, Framing::CutLength | Framing::CutChunked);
    let sent = if cut {
        reply.body.len() / 2
    } else {
        reply.body.len()
    };
    let body = reply.body.get(..sent).unwrap_or_default();
    if chunked {
        for c in body.chunks(7) {
            out.write_all(format!("{:x}\r\n", c.len()).as_bytes())?;
            out.write_all(c)?;
            out.write_all(b"\r\n")?;
        }
        if !cut {
            out.write_all(b"0\r\n\r\n")?;
        }
    } else {
        out.write_all(body)?;
    }
    out.flush()
}

/// The `$metadata` of [`shop`]'s OData service.
pub const SHOP_METADATA: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx">
  <edmx:DataServices>
    <Schema Namespace="Shop" xmlns="http://docs.oasis-open.org/odata/ns/edm">
      <EntityType Name="Product">
        <Key><PropertyRef Name="ID"/></Key>
        <Property Name="ID" Type="Edm.Int32" Nullable="false"/>
        <Property Name="Name" Type="Edm.String"/>
        <Property Name="Price" Type="Edm.Decimal"/>
        <Property Name="InStock" Type="Edm.Boolean"/>
        <Property Name="Released" Type="Edm.Date"/>
      </EntityType>
      <EntityType Name="Category">
        <Key><PropertyRef Name="ID"/></Key>
        <Property Name="ID" Type="Edm.Int32" Nullable="false"/>
        <Property Name="Name" Type="Edm.String"/>
      </EntityType>
      <EntityContainer Name="Container">
        <EntitySet Name="Products" EntityType="Shop.Product"/>
        <EntitySet Name="Categories" EntityType="Shop.Category"/>
      </EntityContainer>
    </Schema>
  </edmx:DataServices>
</edmx:Edmx>"#;

/// `(ID, Name, Price, InStock, Released)` of the products.
pub const PRODUCTS: &[(i64, &str, &str, bool, &str)] = &[
    (1, "Chai", "18.00", true, "2024-01-15"),
    (2, "Chang", "19.50", false, "2024-02-01"),
    (3, "Aniseed Syrup", "10.00", true, "2024-03-10"),
    (4, "Tofu", "23.25", true, "2024-04-22"),
    (5, "Konbu", "6.00", false, "2024-05-05"),
];

const PAGE: usize = 2;

fn product(p: &(i64, &str, &str, bool, &str)) -> serde_json::Value {
    serde_json::json!({
        "@odata.etag": "W/\"1\"",
        "ID": p.0, "Name": p.1, "Price": p.2, "InStock": p.3, "Released": p.4,
    })
}

/// A date (`YYYY-MM-DD`) or a date-time offset (`YYYY-MM-DDThh:mm[:ss[.f…]]` then `Z` or
/// `±hh:mm`) as milliseconds since 1970-01-01 UTC, the way OData compares them.
fn instant(s: &str) -> Option<i64> {
    let (d, t) = s.split_once('T').unwrap_or((s, ""));
    let (y, m, dd) = crate::odata::date(d)?;
    let day = bicraft_locale::calendar::days_from_civil(i64::from(y), i64::from(m), i64::from(dd));
    let (t, offset) = if t.is_empty() {
        ("00:00", 0)
    } else if let Some(t) = t.strip_suffix('Z') {
        (t, 0)
    } else {
        let at = t.rfind(['+', '-'])?;
        let (t, o) = t.split_at(at);
        let (h, mm) = o.get(1..)?.split_once(':')?;
        let minutes = h.parse::<i64>().ok()? * 60 + mm.parse::<i64>().ok()?;
        (t, if o.starts_with('-') { -minutes } else { minutes })
    };
    let ms = i64::from(crate::odata::time(t)?);
    Some(day * 86_400_000 + ms - offset * 60_000)
}

/// One `Col op n` comparison of a `$filter` (whole numbers, dates and date-time offsets,
/// `null`), `and`ed.
fn keep(e: &serde_json::Value, filter: &str) -> bool {
    let span = |s: &str| crate::odata::duration(s).map(|ms| ms as f64);
    filter.split(" and ").all(|c| {
        let c = c.trim_matches(|x| x == '(' || x == ')' || x == ' ');
        let mut it = c.split(' ');
        let (Some(col), Some(op), Some(lit)) = (it.next(), it.next(), it.next()) else {
            return false;
        };
        let v = e.get(col).and_then(|v| match v {
            serde_json::Value::String(s) => s
                .parse::<f64>()
                .ok()
                .or_else(|| instant(s).map(|i| i as f64))
                .or_else(|| span(s)),
            other => other.as_f64(),
        });
        if lit == "null" {
            return match op {
                "eq" => v.is_none(),
                "ne" => v.is_some(),
                _ => false,
            };
        }
        let n = lit
            .parse::<f64>()
            .ok()
            .or_else(|| instant(lit).map(|i| i as f64))
            .or_else(|| span(lit.strip_prefix("duration'")?.strip_suffix('\'')?));
        let (Some(v), Some(n)) = (v, n) else {
            return op == "ne";
        };
        match op {
            "eq" => v == n,
            "ne" => v != n,
            "lt" => v < n,
            "le" => v <= n,
            "gt" => v > n,
            "ge" => v >= n,
            _ => false,
        }
    })
}

fn entity_set(r: &Request, base: &str, name: &str, all: Vec<serde_json::Value>) -> Reply {
    entity_set_at(r, base, &format!("{base}/odata/$metadata#{name}"), all)
}

/// A page of the entity set `all` (after `$filter`, `$orderby`, `$top`, `$select`), whose
/// `@odata.context` is `context`.
fn entity_set_at(r: &Request, base: &str, context: &str, all: Vec<serde_json::Value>) -> Reply {
    let mut rows = all;
    if let Some(f) = r.query("$filter") {
        rows.retain(|e| keep(e, &f));
    }
    if let Some(o) = r.query("$orderby") {
        let (col, desc) = match o.split_once(' ') {
            Some((c, d)) => (c.to_string(), d == "desc"),
            None => (o.clone(), false),
        };
        rows.sort_by(|a, b| {
            let x = a.get(&col).map(ToString::to_string).unwrap_or_default();
            let y = b.get(&col).map(ToString::to_string).unwrap_or_default();
            let o = x.len().cmp(&y.len()).then(x.cmp(&y));
            if desc { o.reverse() } else { o }
        });
    }
    if let Some(t) = r.query("$top").and_then(|t| t.parse::<usize>().ok()) {
        rows.truncate(t);
    }
    if let Some(sel) = r.query("$select") {
        // the navigation properties `$expand` asks for are kept too
        let expand = r.query("$expand").unwrap_or_default();
        let keep: Vec<&str> = sel.split(',').chain(expand.split(',')).collect();
        for e in &mut rows {
            if let Some(o) = e.as_object_mut() {
                // a property's annotations (`name@…`) go with it
                o.retain(|k, _| k.starts_with('@') || keep.contains(&k.split('@').next().unwrap_or(k)));
            }
        }
    }
    let skip = r
        .query("$skiptoken")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let page: Vec<serde_json::Value> = rows.iter().skip(skip).take(PAGE).cloned().collect();
    let mut body = serde_json::json!({
        "@odata.context": context,
        "value": page,
    });
    if skip + PAGE < rows.len() {
        let mut next = r.target.clone();
        next = next.split("&$skiptoken=").next().unwrap_or(&next).to_string();
        next = next.split("?$skiptoken=").next().unwrap_or(&next).to_string();
        let sep = if next.contains('?') { '&' } else { '?' };
        body["@odata.nextLink"] = serde_json::json!(format!("{base}{next}{sep}$skiptoken={}", skip + PAGE));
    }
    Reply::new(200, "application/json;odata.metadata=minimal", body.to_string())
}

/// The `$metadata` of [`shop`]'s OData v3 services (`/atom/`, `/verbose/`): the same entity
/// sets, `Released` an `Edm.DateTime` as v3 has no date type; the function imports
/// `ProductsAbove(Price)` (the products dearer than `Price`) and `ProductCount()`, read with
/// `GET`, and `Discontinue(ID)`, an action.
pub const SHOP_METADATA_V3: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<edmx:Edmx Version="1.0" xmlns:edmx="http://schemas.microsoft.com/ado/2007/06/edmx">
  <edmx:DataServices m:DataServiceVersion="3.0" xmlns:m="http://schemas.microsoft.com/ado/2007/08/dataservices/metadata">
    <Schema Namespace="Shop" xmlns="http://schemas.microsoft.com/ado/2009/11/edm">
      <EntityType Name="Product">
        <Key><PropertyRef Name="ID"/></Key>
        <Property Name="ID" Type="Edm.Int32" Nullable="false"/>
        <Property Name="Name" Type="Edm.String"/>
        <Property Name="Price" Type="Edm.Decimal"/>
        <Property Name="InStock" Type="Edm.Boolean"/>
        <Property Name="Released" Type="Edm.DateTime"/>
      </EntityType>
      <EntityType Name="Category">
        <Key><PropertyRef Name="ID"/></Key>
        <Property Name="ID" Type="Edm.Int32" Nullable="false"/>
        <Property Name="Name" Type="Edm.String"/>
      </EntityType>
      <EntityContainer Name="Container" m:IsDefaultEntityContainer="true">
        <EntitySet Name="Products" EntityType="Shop.Product"/>
        <EntitySet Name="Categories" EntityType="Shop.Category"/>
        <FunctionImport Name="ProductsAbove" ReturnType="Collection(Shop.Product)" EntitySet="Products" m:HttpMethod="GET">
          <Parameter Name="Price" Type="Edm.Decimal" Mode="In"/>
        </FunctionImport>
        <FunctionImport Name="ProductCount" ReturnType="Edm.Int32" m:HttpMethod="GET"/>
        <FunctionImport Name="Discontinue" ReturnType="Edm.Int32">
          <Parameter Name="ID" Type="Edm.Int32" Mode="In"/>
        </FunctionImport>
      </EntityContainer>
    </Schema>
  </edmx:DataServices>
</edmx:Edmx>"#;

/// An HTML page of [`shop`] with two tables (one with a caption, header rows and spans) and
/// an empty one.
pub const SHOP_TABLES_PAGE: &str = "<!DOCTYPE html>\n<html><head><title>Prices</title></head><body>\n\
<h1>Prices</h1>\n<table id=\"prices\"><caption>Price list</caption>\n\
<thead><tr><th>Product</th><th>Price</th></tr></thead>\n\
<tbody><tr><td>Chai</td><td>18.00</td></tr><tr><td>Chang</td><td>19.50</td></tr></tbody></table>\n\
<p>Stock<table><tr><td>Tofu<td>4<tr><td>Konbu<td>0</table>\n\
<table></table></body></html>";

/// Days since 1970-01-01 of a `YYYY-MM-DD` date.
fn unix_days(d: &str) -> i64 {
    let mut it = d.split('-').map(|p| p.parse::<i64>().unwrap_or(1));
    let (y, m, dd) = (
        it.next().unwrap_or(1970),
        it.next().unwrap_or(1),
        it.next().unwrap_or(1),
    );
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// An entity set of [`shop`]'s v3 services, as an Atom feed (`atom`) or verbose JSON: `$filter`
/// (whole numbers), `$top`, `$select` and paging two entities a page.
fn legacy_set(r: &Request, base: &str, prefix: &str, name: &str, atom: bool) -> Reply {
    // the function import `ProductsAbove?Price=…M`: a decimal literal carries its `M`
    let above = if name == "ProductsAbove" {
        match r
            .query("Price")
            .and_then(|p| p.strip_suffix('M').and_then(|n| n.parse::<f64>().ok()))
        {
            Some(p) => Some(p),
            None => return Reply::status(400),
        }
    } else {
        None
    };
    let mut rows: Vec<serde_json::Value> = if name == "Products" || above.is_some() {
        PRODUCTS
            .iter()
            .map(|p| serde_json::json!({"ID": p.0, "Name": p.1, "Price": p.2, "InStock": p.3, "Released": p.4}))
            .collect()
    } else {
        vec![
            serde_json::json!({"ID": 1, "Name": "Beverages"}),
            serde_json::json!({"ID": 2, "Name": null}),
        ]
    };
    if let Some(min) = above {
        rows.retain(|e| {
            e.get("Price")
                .and_then(serde_json::Value::as_str)
                .and_then(|p| p.parse::<f64>().ok())
                .is_some_and(|p| p > min)
        });
    }
    if let Some(f) = r.query("$filter") {
        rows.retain(|e| keep(e, &f));
    }
    if let Some(t) = r.query("$top").and_then(|t| t.parse::<usize>().ok()) {
        rows.truncate(t);
    }
    if let Some(sel) = r.query("$select") {
        let keep: Vec<&str> = sel.split(',').collect();
        for e in &mut rows {
            if let Some(o) = e.as_object_mut() {
                o.retain(|k, _| keep.contains(&k.as_str()));
            }
        }
    }
    let skip = r
        .query("$skiptoken")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let page: Vec<&serde_json::Value> = rows.iter().skip(skip).take(PAGE).collect();
    let next = (skip + PAGE < rows.len()).then(|| {
        let mut q: Vec<String> = r
            .target
            .split_once('?')
            .map(|(_, q)| {
                q.split('&')
                    .filter(|kv| !kv.starts_with("$skiptoken="))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        q.push(format!("$skiptoken={}", skip + PAGE));
        format!("{name}?{}", q.join("&"))
    });
    if atom {
        let mut x = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<feed xml:base=\"{base}{prefix}\" \
             xmlns=\"http://www.w3.org/2005/Atom\" xmlns:d=\"http://schemas.microsoft.com/ado/2007/08/dataservices\" \
             xmlns:m=\"http://schemas.microsoft.com/ado/2007/08/dataservices/metadata\">\n\
             <id>{base}{prefix}{name}</id><title type=\"text\">{name}</title>\
             <link rel=\"self\" title=\"{name}\" href=\"{name}\" />\n"
        );
        for e in page {
            x.push_str("<entry><title /><content type=\"application/xml\"><m:properties>");
            for (k, v) in e.as_object().into_iter().flatten() {
                let ty = match k.as_str() {
                    "ID" => " m:type=\"Edm.Int32\"",
                    "Price" => " m:type=\"Edm.Decimal\"",
                    "InStock" => " m:type=\"Edm.Boolean\"",
                    "Released" => " m:type=\"Edm.DateTime\"",
                    _ => "",
                };
                match v {
                    serde_json::Value::Null => x.push_str(&format!("<d:{k} m:null=\"true\" />")),
                    serde_json::Value::String(s) if k == "Released" => {
                        x.push_str(&format!("<d:{k}{ty}>{s}T00:00:00</d:{k}>"));
                    }
                    serde_json::Value::String(s) => {
                        x.push_str(&format!("<d:{k}{ty}>{}</d:{k}>", xml_escape(s)));
                    }
                    other => x.push_str(&format!("<d:{k}{ty}>{other}</d:{k}>")),
                }
            }
            x.push_str("</m:properties></content></entry>\n");
        }
        if let Some(n) = next {
            x.push_str(&format!("<link rel=\"next\" href=\"{}\" />\n", xml_escape(&n)));
        }
        x.push_str("</feed>");
        return Reply::new(200, "application/atom+xml;type=feed;charset=utf-8", x);
    }
    let results: Vec<serde_json::Value> = page
        .into_iter()
        .map(|e| {
            let mut e = e.clone();
            if let Some(o) = e.as_object_mut() {
                if let Some(serde_json::Value::String(d)) = o.get("Released") {
                    let ms = unix_days(d) * 86_400_000;
                    o.insert("Released".into(), serde_json::json!(format!("/Date({ms})/")));
                }
                o.insert(
                    "__metadata".into(),
                    serde_json::json!({"uri": format!("{base}{prefix}{name}"), "type": "Shop.Product"}),
                );
            }
            e
        })
        .collect();
    let mut d = serde_json::json!({ "results": results });
    if let Some(n) = next {
        d["__next"] = serde_json::json!(format!("{base}{prefix}{n}"));
    }
    Reply::json(serde_json::json!({ "d": d }).to_string())
}

/// The synthetic site: `/data.json`, `/data.csv`, `/page.html` (an empty table),
/// `/tables.html` ([`SHOP_TABLES_PAGE`]), `/missing` (404), `/private` (401), the OData v4
/// service at `/odata/`, and the same entity sets from OData v3 services that answer in Atom XML
/// (`/atom/`) and in verbose JSON (`/verbose/`), whatever the request accepts.
pub fn shop(r: &Request, base: &str) -> Reply {
    if r.path() == "/sales" || r.path().starts_with("/sales/") {
        return sales(r, base);
    }
    match r.path() {
        "/tables.html" => Reply::new(200, "text/html; charset=utf-8", SHOP_TABLES_PAGE),
        "/atom" | "/atom/" => Reply::new(
            200,
            "application/atomsvc+xml;charset=utf-8",
            format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<service xml:base=\"{base}/atom/\" \
                 xmlns=\"http://www.w3.org/2007/app\" xmlns:atom=\"http://www.w3.org/2005/Atom\">\
                 <workspace><atom:title>Default</atom:title>\
                 <collection href=\"Products\"><atom:title>Products</atom:title></collection>\
                 <collection href=\"Categories\"><atom:title>Categories</atom:title></collection>\
                 </workspace></service>"
            ),
        ),
        "/verbose" | "/verbose/" => Reply::json(r#"{"d": {"EntitySets": ["Products", "Categories"]}}"#),
        "/atom/$metadata" | "/verbose/$metadata" => Reply::new(200, "application/xml", SHOP_METADATA_V3),
        "/atom/Products" => legacy_set(r, base, "/atom/", "Products", true),
        "/atom/Categories" => legacy_set(r, base, "/atom/", "Categories", true),
        "/verbose/Products" => legacy_set(r, base, "/verbose/", "Products", false),
        "/verbose/Categories" => legacy_set(r, base, "/verbose/", "Categories", false),
        "/verbose/ProductsAbove" => legacy_set(r, base, "/verbose/", "ProductsAbove", false),
        "/verbose/ProductCount" => {
            Reply::json(serde_json::json!({"d": {"ProductCount": PRODUCTS.len()}}).to_string())
        }
        "/data.json" => {
            Reply::json(r#"[{"id": 1, "name": "Ann", "score": 9.5}, {"id": 2, "name": "Bob", "score": 7}]"#)
        }
        "/nested.json" => Reply::json(r#"{"orders": [{"id": 1}, {"id": 2}], "meta": {"count": 2}}"#),
        "/data.csv" => Reply::new(200, "text/csv", "id,name\r\n1,Ann\r\n2,Bob\r\n"),
        "/page.html" => Reply::new(
            200,
            "text/html",
            "<!doctype html><html><body><table></table></body></html>",
        ),
        "/echo" => Reply::new(200, "application/octet-stream", r.body.clone()),
        "/private" => Reply::status(401),
        "/odata" | "/odata/" => Reply::new(
            200,
            "application/json;odata.metadata=minimal",
            serde_json::json!({
                "@odata.context": format!("{base}/odata/$metadata"),
                "value": [
                    {"name": "Products", "kind": "EntitySet", "url": "Products"},
                    {"name": "Categories", "kind": "EntitySet", "url": "Categories"},
                    {"name": "Me", "kind": "Singleton", "url": "Me"},
                ],
            })
            .to_string(),
        ),
        "/odata/$metadata" => Reply::new(200, "application/xml", SHOP_METADATA),
        "/odata/Products" => entity_set(r, base, "Products", PRODUCTS.iter().map(product).collect()),
        "/odata/Categories" => entity_set(
            r,
            base,
            "Categories",
            vec![
                serde_json::json!({"ID": 1, "Name": "Beverages"}),
                serde_json::json!({"ID": 2, "Name": "Condiments"}),
            ],
        ),
        _ => Reply::status(404),
    }
}

/// A server running [`shop`].
pub fn start_shop() -> std::io::Result<FakeHttp> {
    start(Arc::new(shop))
}

/// The `$metadata` of [`shop`]'s second OData v4 service, `/sales/` (G69): customers with a
/// complex `Address` (itself holding a complex `Geo`), a collection of texts `Tags`, a collection
/// of complex `Visits`, an `Edm.Duration` `Wait`, a collection-valued navigation property
/// `Orders` and a single-valued one `Manager`; orders with a single-valued `Customer` (so
/// `Orders` and `Customer` link back and forth without end); the singleton `Me` (customer 1);
/// the function imports `TopCustomers(Count)`, `CustomerByName(Name)`, `OrderTotal(Customer)`
/// and its overload `OrderTotal(Customer, Min)`, `AddressOf(Customer)`, `AllTags()`,
/// `AverageWait()`, `Echo(At, For, Clock, Mark)` (the text of its arguments), and the action
/// import `Reset`; the functions `Orders()` bound to a customer and `Cheapest(Count)` bound to a
/// set of orders, and the action `Close` bound to an order.
pub const SALES_METADATA: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx">
  <edmx:DataServices>
    <Schema Namespace="Sales" xmlns="http://docs.oasis-open.org/odata/ns/edm">
      <ComplexType Name="Point">
        <Property Name="Lat" Type="Edm.Double"/>
        <Property Name="Lon" Type="Edm.Double"/>
      </ComplexType>
      <ComplexType Name="Address">
        <Property Name="City" Type="Edm.String"/>
        <Property Name="Zip" Type="Edm.String"/>
        <Property Name="Geo" Type="Sales.Point"/>
      </ComplexType>
      <EntityType Name="Customer">
        <Key><PropertyRef Name="ID"/></Key>
        <Property Name="ID" Type="Edm.Int32" Nullable="false"/>
        <Property Name="Name" Type="Edm.String"/>
        <Property Name="Address" Type="Sales.Address"/>
        <Property Name="Tags" Type="Collection(Edm.String)"/>
        <Property Name="Visits" Type="Collection(Sales.Address)"/>
        <Property Name="Wait" Type="Edm.Duration"/>
        <NavigationProperty Name="Orders" Type="Collection(Sales.Order)" Partner="Customer"/>
        <NavigationProperty Name="Manager" Type="Sales.Customer"/>
      </EntityType>
      <EntityType Name="Order">
        <Key><PropertyRef Name="ID"/></Key>
        <Property Name="ID" Type="Edm.Int32" Nullable="false"/>
        <Property Name="Amount" Type="Edm.Decimal"/>
        <NavigationProperty Name="Customer" Type="Sales.Customer" Nullable="false" Partner="Orders"/>
      </EntityType>
      <Function Name="TopCustomers">
        <Parameter Name="Count" Type="Edm.Int32" Nullable="false"/>
        <ReturnType Type="Collection(Sales.Customer)"/>
      </Function>
      <Function Name="CustomerByName">
        <Parameter Name="Name" Type="Edm.String"/>
        <ReturnType Type="Sales.Customer"/>
      </Function>
      <Function Name="OrderTotal">
        <Parameter Name="Customer" Type="Edm.Int32" Nullable="false"/>
        <ReturnType Type="Edm.Decimal"/>
      </Function>
      <Function Name="OrderTotal">
        <Parameter Name="Customer" Type="Edm.Int32" Nullable="false"/>
        <Parameter Name="Min" Type="Edm.Decimal" Nullable="false"/>
        <ReturnType Type="Edm.Decimal"/>
      </Function>
      <Function Name="AddressOf">
        <Parameter Name="Customer" Type="Edm.Int32" Nullable="false"/>
        <ReturnType Type="Sales.Address"/>
      </Function>
      <Function Name="AllTags">
        <ReturnType Type="Collection(Edm.String)"/>
      </Function>
      <Function Name="AverageWait">
        <ReturnType Type="Edm.Duration"/>
      </Function>
      <Function Name="Orders" IsBound="true">
        <Parameter Name="c" Type="Sales.Customer"/>
        <ReturnType Type="Collection(Sales.Order)"/>
      </Function>
      <Function Name="Cheapest" IsBound="true">
        <Parameter Name="orders" Type="Collection(Sales.Order)"/>
        <Parameter Name="Count" Type="Edm.Int32" Nullable="false"/>
        <ReturnType Type="Collection(Sales.Order)"/>
      </Function>
      <Function Name="Echo">
        <Parameter Name="At" Type="Edm.DateTimeOffset"/>
        <Parameter Name="For" Type="Edm.Duration"/>
        <Parameter Name="Clock" Type="Edm.TimeOfDay"/>
        <Parameter Name="Mark" Type="Edm.Binary"/>
        <ReturnType Type="Edm.String"/>
      </Function>
      <Action Name="Reset"/>
      <Action Name="Close" IsBound="true"><Parameter Name="o" Type="Sales.Order"/></Action>
      <EntityContainer Name="Container">
        <EntitySet Name="Customers" EntityType="Sales.Customer">
          <NavigationPropertyBinding Path="Orders" Target="Orders"/>
          <NavigationPropertyBinding Path="Manager" Target="Customers"/>
        </EntitySet>
        <EntitySet Name="Orders" EntityType="Sales.Order">
          <NavigationPropertyBinding Path="Customer" Target="Customers"/>
        </EntitySet>
        <Singleton Name="Me" Type="Sales.Customer">
          <NavigationPropertyBinding Path="Orders" Target="Orders"/>
        </Singleton>
        <FunctionImport Name="TopCustomers" Function="Sales.TopCustomers" EntitySet="Customers"/>
        <FunctionImport Name="CustomerByName" Function="Sales.CustomerByName" EntitySet="Customers"/>
        <FunctionImport Name="OrderTotal" Function="Sales.OrderTotal"/>
        <FunctionImport Name="AddressOf" Function="Sales.AddressOf"/>
        <FunctionImport Name="AllTags" Function="Sales.AllTags"/>
        <FunctionImport Name="AverageWait" Function="Sales.AverageWait"/>
        <FunctionImport Name="Echo" Function="Sales.Echo"/>
        <ActionImport Name="Reset" Action="Sales.Reset"/>
      </EntityContainer>
    </Schema>
  </edmx:DataServices>
</edmx:Edmx>"#;

/// The customers of [`SALES_METADATA`]: `(ID, Name, Manager)`; customer 3's orders are a page
/// whose next link is itself.
const SALES_CUSTOMERS: &[(i64, &str, Option<i64>)] =
    &[(1, "Ann", Some(2)), (2, "Bob", None), (3, "Cy", Some(1))];
/// `(ID, Amount, Customer)`.
const SALES_ORDERS: &[(i64, &str, i64)] = &[(10, "12.50", 1), (11, "7", 1), (12, "3.25", 2)];

fn sales_customer(id: i64) -> Option<serde_json::Value> {
    let (id, name, _) = SALES_CUSTOMERS.iter().find(|c| c.0 == id)?;
    Some(match id {
        1 => serde_json::json!({
            "ID": 1, "Name": name,
            "Address": {"City": "Lyon", "Zip": "69001", "Geo": {"Lat": 45.75, "Lon": 4.85}},
            "Tags": ["vip", "eu"],
            "Visits": [{"City": "Paris", "Zip": null, "Geo": null}],
            "Wait": "PT1H30M",
        }),
        2 => {
            serde_json::json!({"ID": 2, "Name": name, "Address": null, "Tags": [], "Visits": [], "Wait": "P1DT0.5S"})
        }
        _ => {
            serde_json::json!({"ID": id, "Name": name, "Address": {"City": null, "Zip": null, "Geo": null}, "Tags": ["new"], "Visits": [], "Wait": null})
        }
    })
}

fn sales_order(id: i64) -> Option<serde_json::Value> {
    let (id, amount, _) = SALES_ORDERS.iter().find(|o| o.0 == id)?;
    Some(serde_json::json!({"ID": id, "Amount": amount}))
}

/// What a `/sales/` path names: one entity (or none: 204), or a collection and its entity type.
enum SalesTarget {
    Customer(i64),
    Order(i64),
    NoEntity,
    Customers(Vec<i64>),
    Orders(Vec<i64>),
}

fn sales_orders_of(customer: i64) -> Vec<i64> {
    SALES_ORDERS
        .iter()
        .filter(|o| o.2 == customer)
        .map(|o| o.0)
        .collect()
}

/// Walks `Customers(1)/Orders(10)/Customer/Manager`… (OData v4 *Part 2: URL Conventions*, §4.3).
fn sales_walk(path: &str) -> Option<SalesTarget> {
    let mut at: Option<SalesTarget> = None;
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        let (name, key) = match seg.split_once('(') {
            Some((n, k)) => (n, Some(k.strip_suffix(')')?.parse::<i64>().ok()?)),
            None => (seg, None),
        };
        let all_customers = || SALES_CUSTOMERS.iter().map(|c| c.0).collect::<Vec<_>>();
        let next = match (at.take(), name) {
            (None, "Customers") => SalesTarget::Customers(all_customers()),
            (None, "Me") => SalesTarget::Customer(1),
            (None, "Orders") => SalesTarget::Orders(SALES_ORDERS.iter().map(|o| o.0).collect()),
            (Some(SalesTarget::Customer(c)), "Orders") => SalesTarget::Orders(sales_orders_of(c)),
            (Some(SalesTarget::Customer(c)), "Manager") => SALES_CUSTOMERS
                .iter()
                .find(|x| x.0 == c)
                .and_then(|x| x.2)
                .map_or(SalesTarget::NoEntity, SalesTarget::Customer),
            (Some(SalesTarget::Order(o)), "Customer") => {
                SalesTarget::Customer(SALES_ORDERS.iter().find(|x| x.0 == o)?.2)
            }
            _ => return None,
        };
        at = Some(match (next, key) {
            (SalesTarget::Customers(ids), Some(k)) => ids.contains(&k).then_some(SalesTarget::Customer(k))?,
            (SalesTarget::Orders(ids), Some(k)) => ids.contains(&k).then_some(SalesTarget::Order(k))?,
            (n, None) => n,
            _ => return None,
        });
    }
    at
}

/// The entities `$expand` asks for, added to `e` (a customer or an order).
fn sales_expand(
    r: &Request,
    base: &str,
    e: &mut serde_json::Value,
    customer: Option<i64>,
    order: Option<i64>,
) {
    if let Some(expand) = r.query("$expand") {
        sales_expand_with(&expand, base, e, customer, order);
    }
}

/// `text` split at `sep` outside parentheses.
fn split_top(text: &str, sep: char) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c == sep && depth == 0 => {
                out.push(text.get(start..i).unwrap_or(""));
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(text.get(start..).unwrap_or(""));
    out
}

/// [`sales_expand`] of the `$expand` value `expand`: each item `Nav` or `Nav(options)`, its
/// options (`;`-separated) a nested `$expand` and a `$select` of the expanded entities
/// (OData v4 *Part 2: URL Conventions*, §5.1.3).
fn sales_expand_with(
    expand: &str,
    base: &str,
    e: &mut serde_json::Value,
    customer: Option<i64>,
    order: Option<i64>,
) {
    for item in split_top(expand, ',') {
        let item = item.trim();
        let (nav, options) = match item.split_once('(') {
            Some((n, o)) => (n.trim(), o.strip_suffix(')').unwrap_or(o)),
            None => (item, ""),
        };
        let mut nested = "";
        let mut select: Option<Vec<&str>> = None;
        for o in split_top(options, ';') {
            if let Some(x) = o.strip_prefix("$expand=") {
                nested = x;
            } else if let Some(x) = o.strip_prefix("$select=") {
                select = Some(x.split(',').collect());
            }
        }
        // one expanded entity: its own expansions, then its selected properties
        let shape = |mut x: serde_json::Value, c: Option<i64>, o: Option<i64>| {
            if !nested.is_empty() {
                sales_expand_with(nested, base, &mut x, c, o);
            }
            if let (Some(sel), Some(obj)) = (&select, x.as_object_mut()) {
                let expanded = split_top(nested, ',')
                    .into_iter()
                    .map(|n| n.split('(').next().unwrap_or(n).trim());
                let kept: Vec<&str> = sel.iter().copied().chain(expanded).collect();
                obj.retain(|k, _| kept.contains(&k.as_str()));
            }
            x
        };
        let v = match (nav, customer, order) {
            ("Orders", Some(c), _) => {
                if c == 3 && nested.is_empty() {
                    // an expansion whose next link goes round in a loop
                    e["Orders@odata.nextLink"] =
                        serde_json::json!(format!("{base}/sales/Customers(3)/Orders"));
                }
                serde_json::Value::Array(
                    sales_orders_of(c)
                        .into_iter()
                        .filter_map(|o| Some(shape(sales_order(o)?, None, Some(o))))
                        .collect(),
                )
            }
            ("Manager", Some(c), _) => SALES_CUSTOMERS
                .iter()
                .find(|x| x.0 == c)
                .and_then(|x| x.2)
                .and_then(|m| Some(shape(sales_customer(m)?, Some(m), None)))
                .unwrap_or(serde_json::Value::Null),
            ("Customer", _, Some(o)) => SALES_ORDERS
                .iter()
                .find(|x| x.0 == o)
                .and_then(|x| Some(shape(sales_customer(x.2)?, Some(x.2), None)))
                .unwrap_or(serde_json::Value::Null),
            _ => continue,
        };
        e[nav] = v;
    }
}

/// A function import of `/sales/` called as `Name(p=v,…)`: its answer (`None`: no such function
/// or arguments).
fn sales_function(base: &str, r: &Request, segment: &str) -> Option<Reply> {
    let (name, args) = segment.strip_suffix(')')?.split_once('(')?;
    let args = decode(args);
    let mut given: Vec<(&str, &str)> = Vec::new();
    for a in args.split(',').filter(|a| !a.is_empty()) {
        given.push(a.split_once('=')?);
    }
    let int = |k: &str| given.iter().find(|(n, _)| *n == k)?.1.parse::<i64>().ok();
    let context = format!("{base}/sales/$metadata");
    let value = |ty: &str, v: serde_json::Value| {
        Reply::json(serde_json::json!({"@odata.context": format!("{context}#{ty}"), "value": v}).to_string())
    };
    Some(match (name, given.len()) {
        ("TopCustomers", 1) => {
            let n = usize::try_from(int("Count")?).ok()?;
            let all = SALES_CUSTOMERS
                .iter()
                .take(n)
                .filter_map(|c| sales_customer(c.0))
                .collect();
            entity_set_at(r, base, &format!("{context}#Customers"), all)
        }
        ("CustomerByName", 1) => {
            let want = given.first()?.1;
            match SALES_CUSTOMERS.iter().find(|c| format!("'{}'", c.1) == want) {
                Some(c) => {
                    let mut e = sales_customer(c.0)?;
                    e["@odata.context"] = serde_json::json!(format!("{context}#Customers/$entity"));
                    Reply::json(e.to_string())
                }
                None => Reply::status(204),
            }
        }
        ("OrderTotal", 1 | 2) => {
            let c = int("Customer")?;
            let min: f64 = match given.iter().find(|(n, _)| *n == "Min") {
                Some((_, m)) => m.parse().ok()?,
                None => f64::MIN,
            };
            let total: f64 = SALES_ORDERS
                .iter()
                .filter(|o| o.2 == c)
                .filter_map(|o| o.1.parse::<f64>().ok())
                .filter(|a| *a >= min)
                .sum();
            value("Edm.Decimal", serde_json::json!(total))
        }
        ("AddressOf", 1) => {
            let mut a = sales_customer(int("Customer")?)?.get("Address")?.clone();
            if a.is_null() {
                return Some(Reply::status(204));
            }
            a["@odata.context"] = serde_json::json!(format!("{context}#Sales.Address"));
            Reply::json(a.to_string())
        }
        ("AllTags", 0) => value("Collection(Edm.String)", serde_json::json!(["vip", "eu", "new"])),
        ("Echo", 4) => value("Edm.String", serde_json::json!(args)),
        ("AverageWait", 0) => value("Edm.Duration", serde_json::json!("PT45M")),
        _ => return None,
    })
}

/// [`shop`]'s `/sales/` service ([`SALES_METADATA`]): its service document, `$metadata`, the
/// entity sets and any navigation path from them, single entities answered alone (204 for a
/// customer without manager), collections through the same `$filter`, `$select`, `$top` and
/// paging as `/odata/`, `$expand` of `Orders`, `Manager` and `Customer` inline. Customer 3's
/// orders are an empty page whose next link is itself.
fn sales(r: &Request, base: &str) -> Reply {
    let path = r.path().strip_prefix("/sales").unwrap_or("");
    match path {
        "" | "/" => {
            return Reply::new(
                200,
                "application/json;odata.metadata=minimal",
                serde_json::json!({
                    "@odata.context": format!("{base}/sales/$metadata"),
                    "value": [
                        {"name": "Customers", "kind": "EntitySet", "url": "Customers"},
                        {"name": "Orders", "kind": "EntitySet", "url": "Orders"},
                        {"name": "Me", "kind": "Singleton", "url": "Me"},
                    ],
                })
                .to_string(),
            );
        }
        "/$metadata" => return Reply::new(200, "application/xml", SALES_METADATA),
        "/Reset" | "/Reset()" => return Reply::status(405),
        "/Customers(3)/Orders" => {
            return Reply::json(
                serde_json::json!({
                    "@odata.context": format!("{base}/sales/$metadata#Orders"),
                    "value": [],
                    "@odata.nextLink": format!("{base}/sales/Customers(3)/Orders"),
                })
                .to_string(),
            );
        }
        _ => {}
    }
    let context = format!("{base}/sales/$metadata");
    // the bound functions: `Orders` of a customer, `Cheapest` of the orders
    let decoded = decode(path);
    let orders = |ids: Vec<i64>| {
        let all = ids.into_iter().filter_map(sales_order).collect();
        entity_set_at(r, base, &format!("{context}#Orders"), all)
    };
    if let Some(on) = decoded.strip_suffix("/Sales.Orders()") {
        return match sales_walk(on) {
            Some(SalesTarget::Customer(c)) => orders(sales_orders_of(c)),
            _ => Reply::status(404),
        };
    }
    if let Some(count) = decoded.strip_prefix("/Orders/Sales.Cheapest(Count=") {
        let mut ids = [12, 11, 10].to_vec();
        ids.truncate(count.trim_end_matches(')').parse().unwrap_or(0));
        return orders(ids);
    }
    if let Some(segment) = path.strip_prefix('/').filter(|p| !p.contains('/'))
        && segment.contains('(')
        && !segment.starts_with("Customers(")
        && !segment.starts_with("Orders(")
    {
        return sales_function(base, r, segment).unwrap_or_else(|| Reply::status(404));
    }
    match sales_walk(path) {
        Some(SalesTarget::NoEntity) => Reply::status(204),
        Some(SalesTarget::Customer(c)) => match sales_customer(c) {
            Some(mut e) => {
                sales_expand(r, base, &mut e, Some(c), None);
                e["@odata.context"] = serde_json::json!(format!("{context}#Customers/$entity"));
                Reply::json(e.to_string())
            }
            None => Reply::status(404),
        },
        Some(SalesTarget::Order(o)) => match sales_order(o) {
            Some(mut e) => {
                sales_expand(r, base, &mut e, None, Some(o));
                e["@odata.context"] = serde_json::json!(format!("{context}#Orders/$entity"));
                Reply::json(e.to_string())
            }
            None => Reply::status(404),
        },
        Some(SalesTarget::Customers(ids)) => {
            let all = ids
                .into_iter()
                .filter_map(|c| {
                    let mut e = sales_customer(c)?;
                    sales_expand(r, base, &mut e, Some(c), None);
                    Some(e)
                })
                .collect();
            entity_set_at(r, base, &format!("{context}#Customers"), all)
        }
        Some(SalesTarget::Orders(ids)) => {
            let all = ids
                .into_iter()
                .filter_map(|o| {
                    let mut e = sales_order(o)?;
                    sales_expand(r, base, &mut e, None, Some(o));
                    Some(e)
                })
                .collect();
            entity_set_at(r, base, &format!("{context}#Orders"), all)
        }
        None => Reply::status(404),
    }
}

/// The bearer token [`sharepoint`] accepts.
pub const SP_TOKEN: &str = "sp-test-token";
/// The id of [`sharepoint`]'s `Tasks` list.
pub const SP_TASKS: &str = "11111111-2222-3333-4444-555555555555";

/// The files of [`sharepoint`]'s site: (server-relative URL, content).
pub const SP_FILES: &[(&str, &str)] = &[
    (
        "/sites/team/Shared Documents/a.csv",
        "id,name\r\n1,Ann\r\n2,Bob\r\n",
    ),
    ("/sites/team/Shared Documents/Budget.json", r#"{"total": 42}"#),
    ("/sites/team/Shared Documents/Reports/q1.csv", "id\r\n7\r\n"),
    ("/sites/team/Shared Documents/Reports/Old/x.txt", "old"),
    ("/sites/team/Style Library/hidden.css", "x"),
];

fn sp_folder(path: &str) -> Option<serde_json::Value> {
    let prefix = format!("{path}/");
    let mut files = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    for (f, body) in SP_FILES {
        let Some(rest) = f.strip_prefix(&prefix) else {
            continue;
        };
        match rest.split_once('/') {
            None => files.push(serde_json::json!({
                "Name": rest,
                "ServerRelativeUrl": f,
                "Length": body.len().to_string(),
                "TimeCreated": "2024-01-15T09:30:00Z",
                "TimeLastModified": "2024-02-01T10:00:00Z",
            })),
            Some((dir, _)) => {
                let d = format!("{path}/{dir}");
                if !folders.contains(&d) {
                    folders.push(d);
                }
            }
        }
    }
    if !SP_FILES.iter().any(|(f, _)| f.starts_with(&prefix)) {
        return None;
    }
    let folders: Vec<serde_json::Value> = folders
        .iter()
        .map(|d| {
            serde_json::json!({
                "Name": d.rsplit('/').next().unwrap_or(""),
                "ServerRelativeUrl": d,
                "TimeCreated": "2024-01-10T08:00:00Z",
                "TimeLastModified": "2024-01-11T08:00:00Z",
            })
        })
        .collect();
    Some(serde_json::json!({
        "Name": path.rsplit('/').next().unwrap_or(""),
        "ServerRelativeUrl": path,
        "Files": files,
        "Folders": folders,
    }))
}

/// A synthetic SharePoint site at `/sites/team` (REST API, JSON without metadata), written for
/// these tests: the document libraries `Documents` and the hidden `Style Library`, folders and
/// files ([`SP_FILES`]), the list `Tasks` (three items, two a page, its default view) and the
/// hidden list `Hidden`. Every request needs `Authorization: Bearer` [`SP_TOKEN`], else 401.
pub fn sharepoint(r: &Request, base: &str) -> Reply {
    if r.header("authorization") != Some(format!("Bearer {SP_TOKEN}").as_str()) {
        return Reply::new(
            401,
            "application/json",
            r#"{"error":{"code":"-2147024891","message":{"lang":"en-US","value":"Access denied."}}}"#,
        );
    }
    let path = decode(r.path());
    let Some(api) = path.strip_prefix("/sites/team/_api/web") else {
        return Reply::status(404);
    };
    let tasks = format!("/lists(guid'{SP_TASKS}')");
    let json = |v: serde_json::Value| Reply::json(v.to_string());
    if api == "/lists" {
        return json(serde_json::json!({"value": [
            {"Id": "aaaaaaaa-0000-0000-0000-000000000001", "Title": "Documents", "Hidden": false,
             "BaseTemplate": 101, "RootFolder": {"ServerRelativeUrl": "/sites/team/Shared Documents"}},
            {"Id": "aaaaaaaa-0000-0000-0000-000000000002", "Title": "Style Library", "Hidden": true,
             "BaseTemplate": 101, "RootFolder": {"ServerRelativeUrl": "/sites/team/Style Library"}},
            {"Id": SP_TASKS, "Title": "Tasks", "Hidden": false, "BaseTemplate": 100,
             "RootFolder": {"ServerRelativeUrl": "/sites/team/Lists/Tasks"}},
            {"Id": "aaaaaaaa-0000-0000-0000-000000000003", "Title": "Hidden", "Hidden": true,
             "BaseTemplate": 100, "RootFolder": {"ServerRelativeUrl": "/sites/team/Lists/Hidden"}},
        ]}));
    }
    if api == "/RootFolder" {
        return json(
            serde_json::json!({"Name": "", "ServerRelativeUrl": "/sites/team", "Files": [],
            "Folders": [{"Name": "Shared Documents", "ServerRelativeUrl": "/sites/team/Shared Documents",
                         "TimeCreated": "2024-01-01T00:00:00Z", "TimeLastModified": "2024-01-02T00:00:00Z"}]}),
        );
    }
    if let Some(p) = api
        .strip_prefix("/GetFolderByServerRelativeUrl('")
        .and_then(|p| p.strip_suffix("')"))
    {
        return match sp_folder(&p.replace("''", "'")) {
            Some(v) => json(v),
            None => Reply::new(
                404,
                "application/json",
                r#"{"error":{"message":{"value":"File Not Found."}}}"#,
            ),
        };
    }
    if let Some(p) = api
        .strip_prefix("/GetFileByServerRelativeUrl('")
        .and_then(|p| p.strip_suffix("')/$value"))
    {
        let p = p.replace("''", "'");
        return match SP_FILES.iter().find(|(f, _)| *f == p) {
            Some((_, body)) => Reply::new(200, "application/octet-stream", *body),
            None => Reply::status(404),
        };
    }
    if api == format!("{tasks}/DefaultView/ViewFields") {
        return json(serde_json::json!({"Items": ["Title", "Done", "Owner"]}));
    }
    if api == format!("{tasks}/fields") {
        return json(serde_json::json!({"value": [
            {"InternalName": "Title", "TypeAsString": "Text", "LookupField": ""},
            {"InternalName": "Done", "TypeAsString": "Boolean", "LookupField": ""},
            {"InternalName": "Owner", "TypeAsString": "User", "LookupField": ""},
            {"InternalName": "Tags", "TypeAsString": "LookupMulti", "LookupField": "Label"},
        ]}));
    }
    if api == format!("{tasks}/items") {
        let all = [
            serde_json::json!({"odata.type": "SP.Data.TasksListItem", "Id": 1, "Title": "Plan", "Done": true, "Owner": {"Title": "Ann"}}),
            serde_json::json!({"odata.type": "SP.Data.TasksListItem", "Id": 2, "Title": "Build", "Done": false, "Owner": {"Title": "Bob"}}),
            serde_json::json!({"odata.type": "SP.Data.TasksListItem", "Id": 3, "Title": "Ship", "Done": false, "Owner": null}),
        ];
        let select = r.query("$select");
        // as SharePoint, a field of a lookup is selected only with the lookup expanded
        let expand = r.query("$expand").unwrap_or_default();
        if let Some(s) = &select
            && s.split(',')
                .filter_map(|f| f.split_once('/'))
                .any(|(l, _)| !expand.split(',').any(|e| e == l))
        {
            return Reply::new(
                400,
                "application/json",
                r#"{"error":{"message":{"value":"The $expand query string must contain the lookup."}}}"#,
            );
        }
        let skip = r
            .query("$skiptoken")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(0);
        let page: Vec<serde_json::Value> = all
            .iter()
            .skip(skip)
            .take(2)
            .map(|v| match &select {
                Some(s) => {
                    let keep: Vec<&str> = s.split(',').map(|f| f.split('/').next().unwrap_or(f)).collect();
                    let o: serde_json::Map<String, serde_json::Value> = v
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter(|(k, _)| keep.contains(&k.as_str()))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    serde_json::Value::Object(o)
                }
                None => v.clone(),
            })
            .collect();
        let mut body = serde_json::json!({ "value": page });
        if skip + 2 < all.len() {
            let mut next = format!("{base}/sites/team/_api/web{tasks}/items?$skiptoken={}", skip + 2);
            if let Some(s) = &select {
                next.push_str(&format!("&$select={s}"));
            }
            if !expand.is_empty() {
                next.push_str(&format!("&$expand={expand}"));
            }
            body["odata.nextLink"] = serde_json::json!(next);
        }
        return json(body);
    }
    Reply::status(404)
}

/// A server running [`sharepoint`].
pub fn start_sharepoint() -> std::io::Result<FakeHttp> {
    start(Arc::new(sharepoint))
}

/// The files of the fake name node ([`hdfs`]): HDFS path and bytes, written for these tests.
pub const HDFS_FILES: &[(&str, &str)] = &[
    (
        "/data/sales/2024.csv",
        "Region,Amount\r\nNorth,10\r\nSouth,20\r\n",
    ),
    ("/data/sales/2025.csv", "Region,Amount\r\nEast,30\r\n"),
    ("/data/sales/archive/old.csv", "Region,Amount\r\nWest,5\r\n"),
    ("/data/notes.txt", "synthetic notes"),
    // the name node sends its read to another scheme
    ("/data/elsewhere.csv", "never read"),
    ("/odd/a+b 100%41.csv", "Region,Amount\r\nNorth,7\r\n"),
];

/// A synthetic WebHDFS name node (`/webhdfs/v1/…?op=LISTSTATUS`, `op=OPEN`) over [`HDFS_FILES`]
/// and its folders, written from the WebHDFS REST API's documented answers: a read is
/// redirected (307) to the data node at `/datanode/webhdfs/v1/…` on the same server, except
/// `/data/elsewhere.csv`'s, redirected to an `https` URL; an unknown path is a 404 with a
/// `RemoteException`, `/forbidden` a 403.
pub fn hdfs(r: &Request, base: &str) -> Reply {
    let path = decode(r.path());
    let remote = |status: u16, exception: &str, message: &str| {
        Reply::new(
            status,
            "application/json",
            serde_json::json!({"RemoteException": {"exception": exception,
                "javaClassName": format!("java.io.{exception}"), "message": message}})
            .to_string(),
        )
    };
    if let Some(p) = path.strip_prefix("/datanode/webhdfs/v1") {
        return match HDFS_FILES.iter().find(|(f, _)| *f == p) {
            Some((_, body)) if r.query("op").as_deref() == Some("OPEN") => {
                Reply::new(200, "application/octet-stream", *body)
            }
            _ => remote(404, "FileNotFoundException", "File does not exist."),
        };
    }
    let Some(p) = path.strip_prefix("/webhdfs/v1") else {
        return Reply::status(404);
    };
    let p = if p.is_empty() {
        "/"
    } else {
        p.trim_end_matches('/')
    };
    let p = if p.is_empty() { "/" } else { p };
    if p.starts_with("/forbidden") {
        return remote(403, "AccessControlException", "Permission denied: user=dr.who");
    }
    match r.query("op").as_deref() {
        Some("OPEN") => {
            if !HDFS_FILES.iter().any(|(f, _)| *f == p) {
                return remote(404, "FileNotFoundException", &format!("File {p} does not exist."));
            }
            let target = if p == "/data/elsewhere.csv" {
                format!(
                    "{}/datanode/webhdfs/v1{p}?op=OPEN",
                    base.replacen("http://", "https://", 1)
                )
            } else {
                let p = p.replace('%', "%25").replace(' ', "%20").replace('+', "%2B");
                format!("{base}/datanode/webhdfs/v1{p}?op=OPEN&namenoderpcaddress=nn:8020&offset=0")
            };
            Reply::new(307, "application/octet-stream", target)
        }
        Some("LISTSTATUS") => {
            let prefix = if p == "/" {
                "/".to_string()
            } else {
                format!("{p}/")
            };
            let mut names: Vec<(String, bool, usize)> = Vec::new();
            for (f, body) in HDFS_FILES {
                if *f == p {
                    // a file's own listing: one entry with an empty name
                    names = vec![(String::new(), false, body.len())];
                    break;
                }
                let Some(rest) = f.strip_prefix(&prefix) else {
                    continue;
                };
                let (name, dir) = match rest.split_once('/') {
                    Some((d, _)) => (d.to_string(), true),
                    None => (rest.to_string(), false),
                };
                if !names.iter().any(|(n, _, _)| *n == name) {
                    names.push((name, dir, if dir { 0 } else { body.len() }));
                }
            }
            if names.is_empty() {
                return remote(404, "FileNotFoundException", &format!("File {p} does not exist."));
            }
            let list: Vec<serde_json::Value> = names
                .iter()
                .map(|(n, dir, len)| {
                    serde_json::json!({"accessTime": if *dir { 0 } else { 1_704_103_200_000_i64 },
                        "blockSize": 134_217_728, "childrenNum": 0, "fileId": 16_386, "group": "supergroup",
                        "length": len, "modificationTime": 1_704_067_200_000_i64, "owner": "hdfs",
                        "pathSuffix": n, "permission": "644", "replication": 3, "storagePolicy": 0,
                        "type": if *dir { "DIRECTORY" } else { "FILE" }})
                })
                .collect();
            Reply::json(serde_json::json!({"FileStatuses": {"FileStatus": list}}).to_string())
        }
        _ => remote(
            400,
            "IllegalArgumentException",
            "Invalid value for webhdfs parameter \"op\"",
        ),
    }
}

/// A server running [`hdfs`].
pub fn start_hdfs() -> std::io::Result<FakeHttp> {
    start(Arc::new(hdfs))
}

/// The bearer token [`dynamics`]'s Dataverse environment accepts.
pub const DV_TOKEN: &str = "dv-test-token";
/// The bearer token [`dynamics`]'s Business Central API accepts.
pub const BC_TOKEN: &str = "bc-test-token";
/// The id of [`dynamics`]'s company `CRONUS USA, Inc.`.
pub const BC_CRONUS: &str = "11111111-aaaa-bbbb-cccc-000000000001";

/// The `$metadata` of [`dynamics`]'s Dataverse Web API: `accounts` (a choice field `industrycode`,
/// a status `statuscode`, a lookup `_parentaccountid_value` and its navigation properties
/// `parentaccountid` and `Account_ParentAccount`) and `contacts`, in the
/// `Microsoft.Dynamics.CRM` namespace with its `mscrm` alias, as the Web API names them.
pub const DV_METADATA: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx">
  <edmx:DataServices>
    <Schema Namespace="Microsoft.Dynamics.CRM" Alias="mscrm" xmlns="http://docs.oasis-open.org/odata/ns/edm">
      <EntityType Name="crmbaseentity" Abstract="true"/>
      <EntityType Name="account" BaseType="mscrm.crmbaseentity">
        <Key><PropertyRef Name="accountid"/></Key>
        <Property Name="name" Type="Edm.String"/>
        <Property Name="accountid" Type="Edm.Guid"/>
        <Property Name="revenue" Type="Edm.Decimal"/>
        <Property Name="statuscode" Type="Edm.Int32"/>
        <Property Name="industrycode" Type="Edm.Int32"/>
        <Property Name="createdon" Type="Edm.DateTimeOffset"/>
        <Property Name="_parentaccountid_value" Type="Edm.Guid"/>
        <NavigationProperty Name="parentaccountid" Type="mscrm.account" Partner="Account_ParentAccount"/>
        <NavigationProperty Name="Account_ParentAccount" Type="Collection(mscrm.account)" Partner="parentaccountid"/>
      </EntityType>
      <EntityType Name="contact" BaseType="mscrm.crmbaseentity">
        <Key><PropertyRef Name="contactid"/></Key>
        <Property Name="contactid" Type="Edm.Guid"/>
        <Property Name="fullname" Type="Edm.String"/>
      </EntityType>
      <EntityContainer Name="System">
        <EntitySet Name="accounts" EntityType="Microsoft.Dynamics.CRM.account"/>
        <EntitySet Name="contacts" EntityType="Microsoft.Dynamics.CRM.contact"/>
      </EntityContainer>
    </Schema>
  </edmx:DataServices>
</edmx:Edmx>"#;

/// The `$metadata` of [`dynamics`]'s Business Central API (`Microsoft.NAV`).
pub const BC_METADATA: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx">
  <edmx:DataServices>
    <Schema Namespace="Microsoft.NAV" xmlns="http://docs.oasis-open.org/odata/ns/edm">
      <EntityType Name="company">
        <Key><PropertyRef Name="id"/></Key>
        <Property Name="id" Type="Edm.Guid"/>
        <Property Name="name" Type="Edm.String"/>
      </EntityType>
      <EntityType Name="customer">
        <Key><PropertyRef Name="id"/></Key>
        <Property Name="id" Type="Edm.Guid"/>
        <Property Name="number" Type="Edm.String"/>
        <Property Name="displayName" Type="Edm.String"/>
        <Property Name="balanceDue" Type="Edm.Decimal"/>
        <Property Name="lastModifiedDateTime" Type="Edm.DateTimeOffset"/>
      </EntityType>
      <EntityType Name="item">
        <Key><PropertyRef Name="id"/></Key>
        <Property Name="id" Type="Edm.Guid"/>
        <Property Name="number" Type="Edm.String"/>
        <Property Name="unitPrice" Type="Edm.Decimal"/>
      </EntityType>
      <EntityContainer Name="NAV">
        <EntitySet Name="companies" EntityType="Microsoft.NAV.company"/>
        <EntitySet Name="customers" EntityType="Microsoft.NAV.customer"/>
        <EntitySet Name="items" EntityType="Microsoft.NAV.item"/>
      </EntityContainer>
    </Schema>
  </edmx:DataServices>
</edmx:Edmx>"#;

fn odata_error(status: u16, code: &str, message: &str) -> Reply {
    Reply::new(
        status,
        "application/json",
        serde_json::json!({"error": {"code": code, "message": message}}).to_string(),
    )
}

fn service_document(context: &str, sets: &[&str]) -> Reply {
    let value: Vec<serde_json::Value> = sets
        .iter()
        .map(|n| serde_json::json!({"name": n, "kind": "EntitySet", "url": n}))
        .collect();
    Reply::new(
        200,
        "application/json;odata.metadata=minimal",
        serde_json::json!({"@odata.context": context, "value": value}).to_string(),
    )
}

/// One Dataverse account; its choice labels as the Web API gives them when the request asks for
/// formatted values.
fn account(a: &(&str, &str, &str, i64, &str, i64, &str), labels: bool) -> serde_json::Value {
    let mut v = serde_json::json!({
        "@odata.etag": "W/\"7\"",
        "accountid": a.0, "name": a.1, "revenue": a.2, "statuscode": a.3,
        "industrycode": a.5, "createdon": a.6, "_parentaccountid_value": null,
    });
    if labels {
        v["statuscode@OData.Community.Display.V1.FormattedValue"] = serde_json::json!(a.4);
        v["industrycode@OData.Community.Display.V1.FormattedValue"] =
            serde_json::json!(if a.5 == 1 { "Accounting" } else { "Brokers" });
        v["revenue@OData.Community.Display.V1.FormattedValue"] = serde_json::json!(format!("${}", a.2));
    }
    v
}

/// [`dynamics`]'s accounts: (id, name, revenue, statuscode, its label, industrycode, created).
pub const DV_ACCOUNTS: &[(&str, &str, &str, i64, &str, i64, &str)] = &[
    (
        "a0000000-0000-0000-0000-000000000001",
        "Fourth Coffee",
        "1500.25",
        1,
        "Active",
        1,
        "2025-01-02T03:04:05Z",
    ),
    (
        "a0000000-0000-0000-0000-000000000002",
        "Litware",
        "980",
        2,
        "Inactive",
        2,
        "2025-02-03T04:05:06Z",
    ),
    (
        "a0000000-0000-0000-0000-000000000003",
        "Adventure Works",
        "75000.5",
        1,
        "Active",
        2,
        "2025-03-04T05:06:07Z",
    ),
];

/// A synthetic Dataverse environment and Business Central API, written for these tests from the
/// public Web API and API v2.0 references: the Dataverse Web API at `/api/data/v9.2/` (bearer
/// [`DV_TOKEN`]: service document, `$metadata`, `accounts` and `contacts` two entities a page,
/// formatted values when `Prefer` asks for them, `EntityDefinitions` with the accounts'
/// attributes), and Business Central's API root at `/bc/v2.0/` (bearer [`BC_TOKEN`]):
/// environment `Production`, its companies, and the `customers` and `items` of each company;
/// and a Dynamics NAV server instance at `/nav/BC/ODataV4/` ([`NAV_METADATA`]).
pub fn dynamics(r: &Request, base: &str) -> Reply {
    let path = r.path();
    let auth = r.header("Authorization").unwrap_or("");
    if let Some(rest) = path.strip_prefix("/api/data/v9.2") {
        if auth != format!("Bearer {DV_TOKEN}") {
            return odata_error(401, "0x80072560", "The user is not a member of the organization.");
        }
        let api = format!("{base}/api/data/v9.2/");
        let labels = r
            .header("Prefer")
            .is_some_and(|p| p.contains("OData.Community.Display.V1.FormattedValue"));
        return match rest {
            "" | "/" => service_document(&format!("{api}$metadata"), &["accounts", "contacts"]),
            "/$metadata" => Reply::new(200, "application/xml", DV_METADATA),
            "/accounts" => entity_set_at(
                r,
                base,
                &format!("{api}$metadata#accounts"),
                DV_ACCOUNTS.iter().map(|a| account(a, labels)).collect(),
            ),
            "/contacts" => entity_set_at(
                r,
                base,
                &format!("{api}$metadata#contacts"),
                vec![
                    serde_json::json!({"contactid": "c0000000-0000-0000-0000-000000000001", "fullname": "Ann Lee"}),
                ],
            ),
            "/EntityDefinitions" => {
                let attrs = if r.query("$filter").as_deref() == Some("EntitySetName eq 'accounts'") {
                    serde_json::json!([{
                        "LogicalName": "account",
                        "Attributes": [
                            {"LogicalName": "accountid", "AttributeType": "Uniqueidentifier"},
                            {"LogicalName": "name", "AttributeType": "String"},
                            {"LogicalName": "revenue", "AttributeType": "Money"},
                            {"LogicalName": "statuscode", "AttributeType": "Status"},
                            {"LogicalName": "industrycode", "AttributeType": "Picklist"},
                            {"LogicalName": "createdon", "AttributeType": "DateTime"},
                            {"LogicalName": "parentaccountid", "AttributeType": "Lookup"},
                        ],
                    }])
                } else {
                    serde_json::json!([])
                };
                Reply::json(serde_json::json!({"@odata.context": format!("{api}$metadata#EntityDefinitions"), "value": attrs}).to_string())
            }
            _ => odata_error(404, "0x80060888", "Resource not found for the segment."),
        };
    }
    if let Some(rest) = path.strip_prefix("/nav/BC/ODataV4") {
        return nav(r, base, rest);
    }
    if let Some(rest) = path.strip_prefix("/bc/v2.0/") {
        if auth != format!("Bearer {BC_TOKEN}") {
            return odata_error(
                401,
                "Authentication_InvalidCredentials",
                "The credentials provided are incorrect",
            );
        }
        let Some(rest) = rest.strip_prefix("Production/api/v2.0") else {
            return odata_error(404, "NoEnvironment", "The environment does not exist.");
        };
        let api = format!("{base}/bc/v2.0/Production/api/v2.0/");
        let companies = [
            (BC_CRONUS, "CRONUS USA, Inc."),
            ("22222222-aaaa-bbbb-cccc-000000000002", "My Company"),
            ("22222222-aaaa-bbbb-cccc-000000000003", "Third Company"),
        ];
        if rest.is_empty() || rest == "/" {
            return service_document(&format!("{api}$metadata"), &["companies", "customers", "items"]);
        }
        if rest == "/$metadata" {
            return Reply::new(200, "application/xml", BC_METADATA);
        }
        if rest == "/companies" {
            let v: Vec<serde_json::Value> = companies
                .iter()
                .map(|(id, n)| serde_json::json!({"id": id, "systemVersion": "1", "name": n, "displayName": n}))
                .collect();
            return entity_set_at(r, base, &format!("{api}$metadata#companies"), v);
        }
        for (id, name) in companies {
            let Some(set) = rest.strip_prefix(&format!("/companies({id})/")) else {
                continue;
            };
            let cronus = id == BC_CRONUS;
            let rows: Vec<serde_json::Value> = match set {
                "customers" if cronus => vec![
                    serde_json::json!({"id": "c1000000-0000-0000-0000-000000000001", "number": "10000", "displayName": "Adatum Corporation", "balanceDue": 4316.92, "lastModifiedDateTime": "2025-06-01T10:00:00Z"}),
                    serde_json::json!({"id": "c1000000-0000-0000-0000-000000000002", "number": "20000", "displayName": "Trey Research", "balanceDue": 0, "lastModifiedDateTime": "2025-06-02T10:00:00Z"}),
                    serde_json::json!({"id": "c1000000-0000-0000-0000-000000000003", "number": "30000", "displayName": "School of Fine Art", "balanceDue": 120.5, "lastModifiedDateTime": "2025-06-03T10:00:00Z"}),
                ],
                "customers" => vec![
                    serde_json::json!({"id": "c2000000-0000-0000-0000-000000000001", "number": "C1", "displayName": format!("{name} customer"), "balanceDue": 1, "lastModifiedDateTime": "2025-06-01T10:00:00Z"}),
                ],
                "items" => vec![
                    serde_json::json!({"id": "d1000000-0000-0000-0000-000000000001", "number": "1896-S", "unitPrice": 1000.8}),
                ],
                _ => {
                    return odata_error(
                        404,
                        "BadRequest_ResourceNotFound",
                        "Resource not found for the segment.",
                    );
                }
            };
            return entity_set_at(r, base, &format!("{api}$metadata#companies({id})/{set}"), rows);
        }
        return odata_error(
            404,
            "BadRequest_ResourceNotFound",
            "Resource not found for the segment.",
        );
    }
    Reply::status(404)
}

/// The user name [`dynamics`]'s NAV server accepts.
pub const NAV_USER: &str = "nav-user";
/// The web service access key [`dynamics`]'s NAV server accepts.
pub const NAV_KEY: &str = "nav-test-key";
/// The company of [`dynamics`]'s NAV server, with a quote, a slash and spaces to encode.
pub const NAV_COMPANY: &str = "O'Neil / Sons Ltd.";

/// The `$metadata` of [`dynamics`]'s NAV server: the companies and two published web services,
/// `Customer` (a page) and `SalesTotals` (a query), in the `NAV` namespace.
pub const NAV_METADATA: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx">
  <edmx:DataServices>
    <Schema Namespace="NAV" xmlns="http://docs.oasis-open.org/odata/ns/edm">
      <EntityType Name="Company">
        <Key><PropertyRef Name="Name"/></Key>
        <Property Name="Name" Type="Edm.String" Nullable="false"/>
      </EntityType>
      <EntityType Name="Customer">
        <Key><PropertyRef Name="No"/></Key>
        <Property Name="No" Type="Edm.String" Nullable="false"/>
        <Property Name="Name" Type="Edm.String"/>
        <Property Name="Balance_LCY" Type="Edm.Decimal"/>
        <Property Name="Credit_Limit_LCY" Type="Edm.Int32"/>
        <Property Name="Blocked" Type="Edm.Boolean"/>
        <Property Name="Last_Date_Modified" Type="Edm.Date"/>
      </EntityType>
      <EntityType Name="SalesTotals">
        <Key><PropertyRef Name="Year"/></Key>
        <Property Name="Year" Type="Edm.Int32" Nullable="false"/>
        <Property Name="Amount" Type="Edm.Decimal"/>
      </EntityType>
      <EntityContainer Name="NAV">
        <EntitySet Name="Company" EntityType="NAV.Company"/>
        <EntitySet Name="Customer" EntityType="NAV.Customer"/>
        <EntitySet Name="SalesTotals" EntityType="NAV.SalesTotals"/>
      </EntityContainer>
    </Schema>
  </edmx:DataServices>
</edmx:Edmx>"#;

/// [`dynamics`]'s NAV server instance at `/nav/BC/ODataV4/` (Basic [`NAV_USER`] and
/// [`NAV_KEY`]): written for these tests from the Business Central documentation of OData V4 web
/// services (`Company('<name>')/<service>`, server-driven paging).
fn nav(r: &Request, base: &str, rest: &str) -> Reply {
    let basic = format!(
        "Basic {}",
        bicraft_env::encode::base64(format!("{NAV_USER}:{NAV_KEY}").as_bytes())
    );
    if r.header("Authorization") != Some(basic.as_str()) {
        return odata_error(
            401,
            "Unauthorized",
            "The server has rejected the client credentials.",
        );
    }
    let root = format!("{base}/nav/BC/ODataV4/");
    if rest.is_empty() || rest == "/" {
        return service_document(
            &format!("{root}$metadata"),
            &["Company", "Customer", "SalesTotals"],
        );
    }
    if rest == "/$metadata" {
        return Reply::new(200, "application/xml", NAV_METADATA);
    }
    // the request target as sent: the company segment percent-encoded
    let raw = r.path().strip_prefix("/nav/BC/ODataV4").unwrap_or("");
    let company = "/Company('O''Neil%20%2F%20Sons%20Ltd.')/";
    let Some(service) = raw.strip_prefix(company) else {
        return odata_error(404, "BadRequest_NotFound", "The company does not exist.");
    };
    let rows = match service {
        "Customer" => vec![
            serde_json::json!({"No": "10000", "Name": "Adatum", "Balance_LCY": 4316.92, "Credit_Limit_LCY": 0, "Blocked": false, "Last_Date_Modified": "2025-06-01"}),
            serde_json::json!({"No": "20000", "Name": "Trey Research", "Balance_LCY": 0, "Credit_Limit_LCY": 5000, "Blocked": true, "Last_Date_Modified": "2025-06-02"}),
            serde_json::json!({"No": "30000", "Name": "Fine Art", "Balance_LCY": 120.5, "Credit_Limit_LCY": 0, "Blocked": false, "Last_Date_Modified": null}),
        ],
        "SalesTotals" => vec![serde_json::json!({"Year": 2025, "Amount": 98000.25})],
        _ => return odata_error(404, "BadRequest_NotFound", "The web service does not exist."),
    };
    entity_set_at(r, base, &format!("{root}$metadata#{service}"), rows)
}

/// A server running [`dynamics`].
pub fn start_dynamics() -> std::io::Result<FakeHttp> {
    start(Arc::new(dynamics))
}

/// The bearer token [`intune`]'s warehouse accepts.
pub const INTUNE_TOKEN: &str = "intune-test-token";
/// The path of [`intune`]'s feed below the server's base URL.
pub const INTUNE_FEED: &str = "/ReportingService/DataWarehouseFEService";

/// The `$metadata` of [`intune`]'s warehouse: `dates` and `devices`, a few of the properties the
/// Intune Data Warehouse data model documents for them.
pub const INTUNE_METADATA: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx">
  <edmx:DataServices>
    <Schema Namespace="Warehouse" xmlns="http://docs.oasis-open.org/odata/ns/edm">
      <EntityType Name="date">
        <Key><PropertyRef Name="dateKey"/></Key>
        <Property Name="dateKey" Type="Edm.Int32" Nullable="false"/>
        <Property Name="fullDate" Type="Edm.DateTimeOffset"/>
        <Property Name="dayOfWeek" Type="Edm.Int32"/>
      </EntityType>
      <EntityType Name="device">
        <Key><PropertyRef Name="deviceKey"/></Key>
        <Property Name="deviceKey" Type="Edm.Int64" Nullable="false"/>
        <Property Name="deviceName" Type="Edm.String"/>
        <Property Name="isDeleted" Type="Edm.Boolean"/>
        <Property Name="rowLastModifiedDateTimeUTC" Type="Edm.DateTimeOffset"/>
      </EntityType>
      <EntityContainer Name="Warehouse">
        <EntitySet Name="dates" EntityType="Warehouse.date"/>
        <EntitySet Name="devices" EntityType="Warehouse.device"/>
      </EntityContainer>
    </Schema>
  </edmx:DataServices>
</edmx:Edmx>"#;

/// Whether a `$filter` is one the Intune Data Warehouse accepts (Learn, Intune Data Warehouse API
/// endpoint): `DateKey` or `RowLastModifiedDateTimeUTC` (any case) compared with `lt le eq ge
/// gt`, conditions joined by `and`.
fn intune_filter(filter: &str) -> bool {
    filter.split(" and ").all(|c| {
        let c = c.trim_matches(|x| x == '(' || x == ')' || x == ' ');
        let parts: Vec<&str> = c.split(' ').collect();
        let [col, op, _] = parts.as_slice() else {
            return false;
        };
        ["DateKey", "RowLastModifiedDateTimeUTC"]
            .iter()
            .any(|p| p.eq_ignore_ascii_case(col))
            && ["lt", "le", "eq", "ge", "gt"].contains(op)
    })
}

/// A synthetic Intune Data Warehouse feed at [`INTUNE_FEED`], written for these tests from the
/// public Intune Data Warehouse API reference: every request needs `api-version=v1.0` (else a
/// 400) and the bearer [`INTUNE_TOKEN`] (else a 401); a `$filter` on another property than
/// `DateKey` or `RowLastModifiedDateTimeUTC`, or with another operator than `lt le eq ge gt` and
/// `and`, is a 400; a service document, `$metadata` ([`INTUNE_METADATA`]), `dates` (five days,
/// the last `maxhistorydays` of them when the query gives it) and `devices`, two entities a page.
pub fn intune(r: &Request, base: &str) -> Reply {
    let Some(rest) = r.path().strip_prefix(INTUNE_FEED) else {
        return Reply::status(404);
    };
    if r.header("Authorization") != Some(format!("Bearer {INTUNE_TOKEN}").as_str()) {
        return odata_error(401, "Unauthorized", "The user is not authorized.");
    }
    if r.query("api-version").as_deref() != Some("v1.0") {
        return odata_error(400, "BadRequest", "The api-version query parameter is required.");
    }
    if r.query("$filter").is_some_and(|f| !intune_filter(&f)) {
        return odata_error(400, "BadRequest", "The filter is not supported.");
    }
    let feed = format!("{base}{INTUNE_FEED}/");
    match rest {
        "" | "/" => service_document(&format!("{feed}$metadata"), &["dates", "devices"]),
        "/$metadata" => Reply::new(200, "application/xml", INTUNE_METADATA),
        "/dates" => {
            let mut days: Vec<serde_json::Value> = (1..=5)
                .map(|d| {
                    serde_json::json!({"dateKey": 20250100 + d, "fullDate": format!("2025-01-{d:02}T00:00:00Z"), "dayOfWeek": (d + 2) % 7})
                })
                .collect();
            if let Some(n) = r.query("maxhistorydays").and_then(|n| n.parse::<usize>().ok()) {
                days = days.split_off(days.len().saturating_sub(n));
            }
            entity_set_at(r, base, &format!("{feed}$metadata#dates"), days)
        }
        "/devices" => entity_set_at(
            r,
            base,
            &format!("{feed}$metadata#devices"),
            vec![
                serde_json::json!({"deviceKey": 1, "deviceName": "LAPTOP-01", "isDeleted": false, "rowLastModifiedDateTimeUTC": "2025-01-02T08:30:00Z"}),
                serde_json::json!({"deviceKey": 2, "deviceName": "PHONE-02", "isDeleted": true, "rowLastModifiedDateTimeUTC": "2025-01-04T23:15:00.5Z"}),
                serde_json::json!({"deviceKey": 3, "deviceName": "TABLET-03", "isDeleted": false, "rowLastModifiedDateTimeUTC": null}),
            ],
        ),
        _ => odata_error(404, "NotFound", "The entity collection does not exist."),
    }
}

/// A server running [`intune`].
pub fn start_intune() -> std::io::Result<FakeHttp> {
    start(Arc::new(intune))
}

/// The bearer token [`cognite`] accepts.
pub const COGNITE_TOKEN: &str = "cognite-test-token";
/// The CDF project [`cognite`] serves.
pub const COGNITE_PROJECT: &str = "publicdata";
/// The path of [`cognite`]'s data model service, after the project's.
pub const COGNITE_MODEL: &str = "/models/spaces/demo/datamodels/Cities/versions/1";

/// The `$metadata` of [`cognite`]'s project service: two entity sets of BIcraft's own, named after
/// the asset-centric tables Cognite's OData reference lists (their properties are not Cognite's).
const COGNITE_METADATA: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx">
  <edmx:DataServices>
    <Schema Namespace="Cdf" xmlns="http://docs.oasis-open.org/odata/ns/edm">
      <EntityType Name="Asset">
        <Key><PropertyRef Name="Id"/></Key>
        <Property Name="Id" Type="Edm.Int64" Nullable="false"/>
        <Property Name="Name" Type="Edm.String"/>
        <Property Name="ParentId" Type="Edm.Int64"/>
      </EntityType>
      <EntityType Name="Event">
        <Key><PropertyRef Name="Id"/></Key>
        <Property Name="Id" Type="Edm.Int64" Nullable="false"/>
        <Property Name="Type" Type="Edm.String"/>
      </EntityType>
      <EntityContainer Name="Cdf">
        <EntitySet Name="Assets" EntityType="Cdf.Asset"/>
        <EntitySet Name="Events" EntityType="Cdf.Event"/>
      </EntityContainer>
    </Schema>
  </edmx:DataServices>
</edmx:Edmx>"#;

/// The `$metadata` of [`cognite`]'s data model service: one view, `City`.
const COGNITE_MODEL_METADATA: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<edmx:Edmx Version="4.0" xmlns:edmx="http://docs.oasis-open.org/odata/ns/edmx">
  <edmx:DataServices>
    <Schema Namespace="Model" xmlns="http://docs.oasis-open.org/odata/ns/edm">
      <EntityType Name="City">
        <Key><PropertyRef Name="externalId"/></Key>
        <Property Name="externalId" Type="Edm.String" Nullable="false"/>
        <Property Name="name" Type="Edm.String"/>
      </EntityType>
      <EntityContainer Name="Model">
        <EntitySet Name="City" EntityType="Model.City"/>
      </EntityContainer>
    </Schema>
  </edmx:DataServices>
</edmx:Edmx>"#;

/// A synthetic CDF OData service written for these tests from Cognite's public OData reference:
/// the project [`COGNITE_PROJECT`] at `/odata/{apiVersion}/projects/{project}` (`v1` or
/// `20230821`), with `Assets` (three, two a page) and `Events`, and its data model service at
/// [`COGNITE_MODEL`] after it, with `City`. Every request needs the bearer [`COGNITE_TOKEN`] (else
/// a 401); any other path is a 404.
pub fn cognite(r: &Request, base: &str) -> Reply {
    let Some((version, rest)) = r.path().strip_prefix("/odata/").and_then(|p| p.split_once('/')) else {
        return Reply::status(404);
    };
    let Some(rest) = rest.strip_prefix(&format!("projects/{COGNITE_PROJECT}")) else {
        return Reply::status(404);
    };
    if !matches!(version, "v1" | "20230821") {
        return Reply::status(404);
    }
    if r.header("Authorization") != Some(format!("Bearer {COGNITE_TOKEN}").as_str()) {
        return odata_error(401, "Unauthorized", "The user is not authorized.");
    }
    let project = format!("{base}/odata/{version}/projects/{COGNITE_PROJECT}");
    if let Some(rest) = rest.strip_prefix(COGNITE_MODEL) {
        let root = format!("{project}{COGNITE_MODEL}");
        return match rest {
            "" | "/" => service_document(&format!("{root}/$metadata"), &["City"]),
            "/$metadata" => Reply::new(200, "application/xml", COGNITE_MODEL_METADATA),
            "/City" => entity_set_at(
                r,
                base,
                &format!("{root}/$metadata#City"),
                vec![
                    serde_json::json!({"externalId": "osl", "name": "Oslo"}),
                    serde_json::json!({"externalId": "brg", "name": "Bergen"}),
                ],
            ),
            _ => odata_error(404, "NotFound", "The view does not exist."),
        };
    }
    match rest {
        "" | "/" => service_document(&format!("{project}/$metadata"), &["Assets", "Events"]),
        "/$metadata" => Reply::new(200, "application/xml", COGNITE_METADATA),
        "/Assets" => entity_set_at(
            r,
            base,
            &format!("{project}/$metadata#Assets"),
            vec![
                serde_json::json!({"Id": 1, "Name": "Plant", "ParentId": null}),
                serde_json::json!({"Id": 2, "Name": "Pump 1", "ParentId": 1}),
                serde_json::json!({"Id": 3, "Name": "Pump 2", "ParentId": 1}),
            ],
        ),
        "/Events" => entity_set_at(
            r,
            base,
            &format!("{project}/$metadata#Events"),
            vec![serde_json::json!({"Id": 10, "Type": "maintenance"})],
        ),
        _ => odata_error(404, "NotFound", "The resource does not exist."),
    }
}

/// A server running [`cognite`].
pub fn start_cognite() -> std::io::Result<FakeHttp> {
    start(Arc::new(cognite))
}

/// The bearer token [`outlook`] accepts.
pub const OUTLOOK_TOKEN: &str = "outlook-test-token";
/// The path of [`outlook`]'s Graph root (`ODataConnector::with_graph_root`).
pub const GRAPH_ROOT: &str = "/graph/v1.0/";
/// The id of [`outlook`]'s first calendar (a `/` and a `+`, so it must be sent encoded).
pub const OUTLOOK_CALENDAR_ID: &str = "AAMk/cal+1=";

/// The events of [`outlook`]: (calendar index, id, subject, start).
const OUTLOOK_EVENTS: &[(usize, &str, &str, &str)] = &[
    (0, "e1", "Planning", "2026-12-01T09:00:00.0000000"),
    (0, "e2", "Review", "2026-12-02T14:30:00.0000000"),
    (0, "e3", "Retrospective", "2026-12-03T16:00:00.0000000"),
    (1, "e4", "Ada's birthday", "2026-12-10T00:00:00.0000000"),
];

fn outlook_event(i: usize, (cal, id, subject, start): &(usize, &str, &str, &str)) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "subject": subject,
        "start": {"dateTime": start, "timeZone": "UTC"},
        "end": {"dateTime": start, "timeZone": "UTC"},
        "isAllDay": *cal == 1,
        "isCancelled": false,
        "categories": if i == 0 { serde_json::json!(["Blue category", "Team"]) } else { serde_json::json!([]) },
        "importance": "normal",
        "sensitivity": "normal",
        "showAs": "busy",
        "type": "singleInstance",
        "webLink": format!("https://outlook.example.com/calendar/item/{id}"),
        "location": {"displayName": format!("Room {}", i + 1), "locationType": "default"},
        "organizer": {"emailAddress": {"name": "Ada", "address": "ada@example.com"}},
        "attendees": [{"type": "required", "status": {"response": "accepted", "time": "2026-11-20T08:00:00Z"},
                       "emailAddress": {"name": "Grace", "address": "grace@example.com"}}],
        "createdDateTime": "2026-11-20T08:15:30.1234567Z",
        "lastModifiedDateTime": "2026-11-21T10:00:00.5+01:00",
        "reminderMinutesBeforeStart": 15,
        "hasAttachments": false,
        "bodyPreview": format!("About {subject}"),
        "body": {"contentType": "html", "content": format!("<p>About {subject}</p>")},
    })
}

/// A page of `all` as Graph answers it: the properties `$select` names, `$top` items (at most
/// two) from `$skip`, and an absolute `@odata.nextLink` with the same query when more follow.
fn graph_page(r: &Request, base: &str, all: Vec<serde_json::Value>) -> Reply {
    let select: Option<Vec<String>> = r
        .query("$select")
        .map(|s| s.split(',').map(str::to_string).collect());
    let top = r
        .query("$top")
        .and_then(|t| t.parse::<usize>().ok())
        .unwrap_or(10)
        .clamp(1, 2);
    let skip = r
        .query("$skip")
        .and_then(|t| t.parse::<usize>().ok())
        .unwrap_or(0);
    let value: Vec<serde_json::Value> = all
        .iter()
        .skip(skip)
        .take(top)
        .map(|e| match (&select, e.as_object()) {
            (Some(names), Some(o)) => serde_json::Value::Object(
                o.iter()
                    .filter(|(k, _)| names.iter().any(|n| n == *k))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            ),
            _ => e.clone(),
        })
        .collect();
    let mut page = serde_json::json!({ "value": value });
    if skip + top < all.len() {
        let mut q = Vec::new();
        if let Some(s) = r.query("$select") {
            q.push(format!("$select={s}"));
        }
        q.push(format!("$top={top}"));
        q.push(format!("$skip={}", skip + top));
        page["@odata.nextLink"] = serde_json::json!(format!("{base}{}?{}", r.path(), q.join("&")));
    }
    Reply::json(page.to_string())
}

/// A synthetic Microsoft Graph v1.0 at [`GRAPH_ROOT`], written for these tests from Graph's
/// public REST reference: every request needs the bearer [`OUTLOOK_TOKEN`] (else a 401 with
/// Graph's JSON error); the first `throttled` requests are answered 429 with `Retry-After:
/// <retry_after>`; `me/calendars` lists three calendars (`Calendar`, id [`OUTLOOK_CALENDAR_ID`],
/// `Birthdays` and the empty `Holidays`), and `me/events` and `me/calendars/{id}/events` their events, every list
/// honouring `$select`, `$top` (at most two a page) and `$skip` in its `@odata.nextLink`.
pub fn outlook(throttled: usize, retry_after: &'static str) -> Handler {
    let count = Arc::new(Mutex::new(0usize));
    Arc::new(move |r: &Request, base: &str| {
        let n = match count.lock() {
            Ok(mut c) => {
                *c += 1;
                *c
            }
            Err(_) => 0,
        };
        if n <= throttled {
            let mut reply = odata_error(429, "TooManyRequests", "Please retry again later.");
            reply.headers.push(("Retry-After".into(), retry_after.into()));
            return reply;
        }
        if r.header("Authorization") != Some(format!("Bearer {OUTLOOK_TOKEN}").as_str()) {
            return odata_error(
                401,
                "InvalidAuthenticationToken",
                "Access token is empty or invalid.",
            );
        }
        let Some(rest) = r.path().strip_prefix(GRAPH_ROOT) else {
            return Reply::status(404);
        };
        let ids = [OUTLOOK_CALENDAR_ID, "cal-2", "cal-3"];
        let events = |cal: Option<usize>| -> Vec<serde_json::Value> {
            OUTLOOK_EVENTS
                .iter()
                .enumerate()
                .filter(|(_, e)| cal.is_none_or(|c| e.0 == c))
                .map(|(i, e)| outlook_event(i, e))
                .collect()
        };
        match rest {
            "me/calendars" => graph_page(
                r,
                base,
                vec![
                    serde_json::json!({"id": ids[0], "name": "Calendar", "color": "auto"}),
                    serde_json::json!({"id": ids[1], "name": "Birthdays", "color": "lightBlue"}),
                    serde_json::json!({"id": ids[2], "name": "Holidays", "color": "lightGreen"}),
                ],
            ),
            "me/events" => graph_page(r, base, events(None)),
            other => {
                let id = other
                    .strip_prefix("me/calendars/")
                    .and_then(|x| x.strip_suffix("/events"))
                    .map(decode);
                match id.and_then(|id| ids.iter().position(|x| *x == id)) {
                    Some(c) => graph_page(r, base, events(Some(c))),
                    None => odata_error(
                        404,
                        "ErrorItemNotFound",
                        "The specified object was not found in the store.",
                    ),
                }
            }
        }
    })
}

/// A server running [`outlook`] without throttling.
pub fn start_outlook() -> std::io::Result<FakeHttp> {
    start(outlook(0, "0"))
}

/// The spreadsheet id the fake Drive ([`google_drive`]) exports.
pub const GOOGLE_SHEET_ID: &str = "1bicraftSyntheticSheet_0123456789";
/// A spreadsheet id the fake Drive answers with an export larger than Drive's 10 MB.
pub const GOOGLE_SHEET_OVERSIZE: &str = "1bicraftOversizeSheet";
/// A spreadsheet id the fake Drive refuses as too large to export (Drive's 403
/// `exportSizeLimitExceeded`).
pub const GOOGLE_SHEET_TOO_LARGE: &str = "1bicraftTooLargeSheet";

/// A synthetic Google Drive API v3 export (`/drive/v3/files/<id>/export?mimeType=…`), written
/// from Drive's documented answers: with `Authorization: Bearer <token>` and the workbook MIME
/// type, [`GOOGLE_SHEET_ID`] is `workbook`; another token is a 401, another MIME type a 400,
/// another id a 404, each with Drive's JSON error.
pub fn google_drive(workbook: Vec<u8>, token: &str) -> Handler {
    let bearer = format!("Bearer {token}");
    Arc::new(move |r: &Request, _: &str| {
        let error = |status: u16, reason: &str, message: &str| {
            Reply::new(
                status,
                "application/json; charset=UTF-8",
                serde_json::json!({"error": {"code": status, "message": message,
                    "errors": [{"domain": "global", "reason": reason, "message": message}]}})
                .to_string(),
            )
        };
        if r.header("authorization") != Some(bearer.as_str()) {
            return error(
                401,
                "authError",
                "Request had invalid authentication credentials.",
            );
        }
        let Some(id) = r
            .path()
            .strip_prefix("/drive/v3/files/")
            .and_then(|p| p.strip_suffix("/export"))
        else {
            return error(404, "notFound", "Not Found");
        };
        if r.query("mimeType").as_deref() != Some(crate::google_sheets::XLSX) {
            return error(400, "badRequest", "The requested conversion is not supported.");
        }
        match id {
            GOOGLE_SHEET_ID => Reply::new(200, crate::google_sheets::XLSX, workbook.clone()),
            GOOGLE_SHEET_OVERSIZE => {
                let mut big = b"PK\x03\x04".to_vec();
                big.resize(crate::google_sheets::MAX_EXPORT_BYTES + 1024, 0);
                Reply::new(200, crate::google_sheets::XLSX, big)
            }
            GOOGLE_SHEET_TOO_LARGE => error(
                403,
                "exportSizeLimitExceeded",
                "This file is too large to be exported.",
            ),
            _ => error(404, "notFound", &format!("File not found: {id}.")),
        }
    })
}

/// A server running [`google_drive`].
pub fn start_google_drive(workbook: Vec<u8>, token: &str) -> std::io::Result<FakeHttp> {
    start(google_drive(workbook, token))
}

/// A workbook of sheets (name, rows of cells: a cell that reads as a number is a number, any
/// other an inline string), written with bicraft-opc: what the fake Drive exports, made by the
/// tests themselves. At most 26 columns.
pub fn workbook(sheets: &[(&str, &[&[&str]])]) -> Result<Vec<u8>, String> {
    let esc = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let pkg_rel = "http://schemas.openxmlformats.org/package/2006/relationships";
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let mut pkg = bicraft_opc::Package::default();
    let (mut types, mut list, mut rels) = (String::new(), String::new(), String::new());
    for (n, (name, rows)) in (1..).zip(sheets) {
        types.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
        list.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>",
            esc(name)
        ));
        rels.push_str(&format!(
            "<Relationship Id=\"rId{n}\" Type=\"{rel}/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>"
        ));
        let mut data = String::new();
        for (r, row) in (1..).zip(rows.iter()) {
            data.push_str(&format!("<row r=\"{r}\">"));
            for (col, v) in (b'A'..=b'Z').zip(row.iter()) {
                let at = format!("{}{r}", char::from(col));
                if v.parse::<f64>().is_ok() {
                    data.push_str(&format!("<c r=\"{at}\"><v>{v}</v></c>"));
                } else {
                    data.push_str(&format!(
                        "<c r=\"{at}\" t=\"inlineStr\"><is><t>{}</t></is></c>",
                        esc(v)
                    ));
                }
            }
            data.push_str("</row>");
        }
        pkg.put(
            &format!("xl/worksheets/sheet{n}.xml"),
            format!("<worksheet xmlns=\"{main}\"><sheetData>{data}</sheetData></worksheet>").into_bytes(),
            false,
        );
    }
    pkg.put(
        "[Content_Types].xml",
        format!(
            "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>{types}</Types>"
        )
        .into_bytes(),
        false,
    );
    pkg.put(
        "_rels/.rels",
        format!(
            "<Relationships xmlns=\"{pkg_rel}\"><Relationship Id=\"rId1\" Type=\"{rel}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
        )
        .into_bytes(),
        false,
    );
    pkg.put(
        "xl/workbook.xml",
        format!("<workbook xmlns=\"{main}\" xmlns:r=\"{rel}\"><sheets>{list}</sheets></workbook>")
            .into_bytes(),
        false,
    );
    pkg.put(
        "xl/_rels/workbook.xml.rels",
        format!("<Relationships xmlns=\"{pkg_rel}\">{rels}</Relationships>").into_bytes(),
        false,
    );
    pkg.to_bytes().map_err(|e| e.to_string())
}
