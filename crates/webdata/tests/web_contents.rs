//! `Web.Contents` as real servers answer it, through bicraft's M evaluator against the
//! in-process test server: compressed, chunked and cut answers, redirects, requests sent again,
//! credentials, the cache's key, the metadata of the answer.

use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use bicraft_data::connect::Connectors;
use bicraft_data::retry::Retry;
use bicraft_data::{CellValue, Error, SourceOptions};
use bicraft_webdata::fake::{self, FakeHttp, Framing, Reply, Request};
use bicraft_webdata::{Settings, WebConnector};

fn settings() -> Settings {
    Settings {
        web_retry: Retry {
            max_wait: Duration::from_millis(5),
            first_backoff: Duration::from_millis(1),
            ..Settings::default().web_retry
        },
        ..Settings::default()
    }
}

/// The value of the M expression `m` (`@` standing for the server's URL) as text.
fn text(srv: &FakeHttp, m: &str) -> Result<String, Error> {
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(WebConnector::new(settings())));
    let options = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    let m = m.replace('@', &srv.url(""));
    // an error of the cell would load as null: raised instead
    let m = format!(
        "let R = try ({m}) in if R[HasError] then error R[Error] \
         else #table(type table [r = text], {{{{R[Value]}}}})"
    );
    let t = bicraft_data::m::load_m_with(&m, &options)?;
    match t.columns()[0].values.first() {
        Some(CellValue::Text(t)) => Ok(t.clone()),
        other => panic!("{other:?}"),
    }
}

fn start(f: impl Fn(&Request, &str) -> Reply + Send + Sync + 'static) -> FakeHttp {
    fake::start(Arc::new(f)).unwrap()
}

fn gzip(b: &[u8]) -> Vec<u8> {
    let mut w = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    w.write_all(b).unwrap();
    w.finish().unwrap()
}

const BODY: &str = "a body long enough to be sent in several pieces, é";

#[test]
fn compressed_and_chunked_bodies_read_as_their_text() {
    let srv = start(|r, _| {
        let plain = Reply::new(200, "text/plain", BODY);
        match r.path() {
            "/gzip" => Reply::new(200, "text/plain", gzip(BODY.as_bytes())).with("Content-Encoding", "gzip"),
            "/zlib" => {
                let mut w = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                w.write_all(BODY.as_bytes()).unwrap();
                Reply::new(200, "text/plain", w.finish().unwrap()).with("Content-Encoding", "deflate")
            }
            "/deflate" => {
                let mut w = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                w.write_all(BODY.as_bytes()).unwrap();
                Reply::new(200, "text/plain", w.finish().unwrap()).with("Content-Encoding", "Deflate")
            }
            "/chunked" => Reply {
                framing: Framing::Chunked,
                ..plain
            },
            "/bomb" => {
                Reply::new(200, "text/plain", gzip(&vec![b'x'; 300 << 20])).with("Content-Encoding", "gzip")
            }
            "/other" => plain.with("Content-Encoding", "br"),
            _ => Reply::new(200, "text/plain", &b"\x1F\x8Bnot gzip"[..]).with("Content-Encoding", "gzip"),
        }
    });
    for path in ["gzip", "zlib", "deflate", "chunked"] {
        assert_eq!(
            text(&srv, &format!("Text.FromBinary(Web.Contents(\"@/{path}\"))")).unwrap(),
            BODY,
            "{path}"
        );
    }
    assert_eq!(srv.seen()[0].header("accept-encoding"), Some("gzip, deflate"));
    // the cap counts the bytes the body becomes
    let e = text(&srv, "Text.FromBinary(Web.Contents(\"@/bomb\"))").unwrap_err();
    assert!(matches!(e, Error::LimitExceeded(_)), "{e}");
    for path in ["other", "damaged"] {
        let e = text(&srv, &format!("Text.FromBinary(Web.Contents(\"@/{path}\"))")).unwrap_err();
        assert!(matches!(e, Error::Connector(_)), "{path}: {e}");
    }
}

/// Half a body is an error, never the content.
#[test]
fn a_cut_answer_is_an_error() {
    for framing in [Framing::CutLength, Framing::CutChunked] {
        let srv = start(move |_, _| Reply {
            framing,
            ..Reply::new(200, "text/plain", BODY)
        });
        let r = text(&srv, "Text.FromBinary(Web.Contents(\"@/\"))");
        assert!(matches!(r, Err(Error::Connector(_))), "{framing:?}: {r:?}");
    }
}

#[test]
fn redirects_follow_the_documented_methods() {
    let srv = start(|r, _| match r.path().trim_start_matches("/r/") {
        code @ ("300" | "301" | "302" | "303" | "307") => {
            Reply::new(code.parse().unwrap(), "text/plain", "../to/my file?from=é")
        }
        "query" => Reply::new(302, "text/plain", "?page=2"),
        _ => Reply::new(
            200,
            "text/plain",
            format!("{} {} {}", r.method, r.decoded(), r.body.len()),
        ),
    });
    for (code, method, sent) in [
        (300, "GET", 0),
        (301, "GET", 0),
        (302, "GET", 0),
        (303, "GET", 0),
        (307, "POST", 2),
    ] {
        assert_eq!(
            text(
                &srv,
                &format!("Text.FromBinary(Web.Contents(\"@/r/{code}\", [Content = Text.ToBinary(\"ab\")]))")
            )
            .unwrap(),
            format!("{method} /to/my file?from=é {sent}"),
            "{code}"
        );
    }
    // a redirect the query handles itself is not followed
    assert_eq!(
        text(
            &srv,
            "Text.From(Value.Metadata(Web.Contents(\"@/r/302\", [ManualStatusHandling = {302}]))[Response.Status])"
        )
        .unwrap(),
        "302"
    );
    // whether or not the same address was followed before
    let both = "Text.From(Value.Metadata(Web.Contents(\"@/r/301\", [ManualStatusHandling = {301}]))[Response.Status])";
    assert_eq!(
        text(
            &srv,
            &format!("Text.Middle(Text.FromBinary(Web.Contents(\"@/r/301\")), 0, 3) & {both}")
        )
        .unwrap(),
        "GET301"
    );
    // a reference that is only a query keeps the path: this one leads to itself
    let e = text(&srv, "Text.FromBinary(Web.Contents(\"@/r/query\"))").unwrap_err();
    assert!(e.to_string().contains("redirected more than"), "{e}");
    assert!(srv.seen().iter().any(|r| r.target == "/r/query?page=2"));
}

/// The five documented statuses are sent again, three times at most; others are not, nor one the
/// query handles itself.
#[test]
fn a_busy_service_is_asked_again() {
    let count = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&count);
    let srv = start(move |r, _| {
        let n = c.fetch_add(1, Ordering::SeqCst);
        let status = r.query("s").and_then(|s| s.parse().ok()).unwrap_or(500);
        let fails = r
            .query("times")
            .and_then(|s| s.parse().ok())
            .unwrap_or(usize::MAX);
        if n < fails {
            Reply::status(status).with("Retry-After", "1")
        } else {
            Reply::new(200, "text/plain", "ready")
        }
    });
    let sent = |m: &str| {
        count.store(0, Ordering::SeqCst);
        let r = text(&srv, m);
        (r, count.load(Ordering::SeqCst))
    };
    for status in [408, 429, 503, 504, 509] {
        let (r, n) = sent(&format!(
            "Text.FromBinary(Web.Contents(\"@/?s={status}&times=2\"))"
        ));
        assert_eq!((r.unwrap().as_str(), n), ("ready", 3), "{status}");
    }
    let (r, n) = sent("Text.FromBinary(Web.Contents(\"@/?s=503\"))");
    assert!(r.unwrap_err().to_string().contains("(503)"));
    assert_eq!(n, 4);
    let (r, n) = sent("Text.FromBinary(Web.Contents(\"@/?s=500\"))");
    assert!(r.unwrap_err().to_string().contains("(500)"));
    assert_eq!(n, 1);
    let (r, n) = sent("Text.FromBinary(Web.Contents(\"@/?s=503\", [ManualStatusHandling = {503}]))");
    assert_eq!((r.unwrap().as_str(), n), ("status 503", 1));
}

/// 401 and 403 ask for credentials, whatever the query handles; `try` does not hide them.
#[test]
fn a_refused_request_is_a_credentials_error() {
    let srv = start(|r, _| Reply::status(if r.path() == "/a" { 401 } else { 403 }));
    for path in ["a", "b"] {
        let e = text(
            &srv,
            &format!("try Text.FromBinary(Web.Contents(\"@/{path}\", [ManualStatusHandling = {{401, 403}}])) otherwise \"\""),
        )
        .unwrap_err();
        assert!(
            matches!(&e, Error::Connector(m) if m.contains("source.credentials")),
            "{e}"
        );
    }
}

/// The documented way to read an answer's status, and the headers given with it.
#[test]
fn the_answer_describes_itself() {
    let srv = start(|r, _| {
        Reply::new(
            if r.path() == "/x" { 500 } else { 200 },
            "application/json; charset=utf-8",
            "{}",
        )
        .with("Cache-Control", "no-cache")
        .with("Set-Cookie", "session=1")
    });
    let meta = "Value.Metadata(Web.Contents(\"@/x\", [ManualStatusHandling = {500}]))";
    for (field, value) in [
        ("[Response.Status] = 500", "true"),
        ("[Content.Type] = \"application/json; charset=utf-8\"", "true"),
        ("[Headers][#\"Cache-Control\"] = \"no-cache\"", "true"),
        ("[Headers][#\"Set-Cookie\"]? = null", "true"),
    ] {
        assert_eq!(
            text(&srv, &format!("Text.From({meta}{field})")).unwrap(),
            value,
            "{field}"
        );
    }
}

#[test]
fn the_cache_and_the_url_sent() {
    let srv = start(|r, _| Reply::new(200, "text/plain", r.decoded()));
    // a header out of the key: one request for two values of it
    let m = |id: u8, more: &str| {
        format!("Text.FromBinary(Web.Contents(\"@/c\", [Headers = [#\"X-Id\" = \"{id}\"]{more}]))")
    };
    let out = ", ExcludedFromCacheKey = {\"x-id\"}";
    text(&srv, &format!("{} & {}", m(1, out), m(2, out))).unwrap();
    assert_eq!(srv.seen().len(), 1);
    text(&srv, &format!("{} & {}", m(1, ""), m(2, ""))).unwrap();
    assert_eq!(srv.seen().len(), 3);
    text(&srv, &format!("{} & {}", m(1, ""), m(1, ", IsRetry = true"))).unwrap();
    assert_eq!(srv.seen().len(), 5);
    // a URL as people type it
    assert_eq!(
        text(&srv, "Text.FromBinary(Web.Contents(\"@/été/my file.csv?q=a b\"))").unwrap(),
        "/été/my file.csv?q=a b"
    );
    // a slow answer stops at the query's own deadline
    let slow = start(|_, _| {
        std::thread::sleep(Duration::from_secs(3));
        Reply::new(200, "text/plain", "late")
    });
    let e = text(
        &slow,
        "Text.FromBinary(Web.Contents(\"@/\", [Timeout = #duration(0, 0, 0, 1)]))",
    )
    .unwrap_err();
    assert!(matches!(e, Error::Connector(_)), "{e}");
}
