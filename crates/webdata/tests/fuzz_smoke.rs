//! Fuzz smoke test: mutated OData `$metadata` documents, entity-set pages (JSON light, verbose
//! JSON, Atom XML; complex, collection, duration and navigation values against `/sales/`'s
//! metadata, nested expansions), function-import answers and call URLs, property values, `Web.Contents` URLs, HTML pages (`Web.Page`'s tables,
//! `Html.Table`'s selectors), WebHDFS listings and folder URLs (`Hdfs.Files`) and Microsoft Graph's
//! calendar and event pages (`MicrosoftGraphCalendar.Contents`) and Smartsheet's lists, sheets, reports and
//! error answers (`SmartsheetGlobal.Contents`) and SDMX-CSV data messages and call arguments
//! (`SDMX.Contents`) must give `Err` or values, never a panic, a hang or an unbounded
//! allocation. Mirrors the `odata_payloads` cargo-fuzz target (docs/fuzzing.md).

use bicraft_data::connect::Arg;
use bicraft_data::html;
use bicraft_webdata::csdl::{self, Property};
use bicraft_webdata::{
    fake, google_analytics, google_sheets, hdfs, http, legacy, odata, odata_nav, outlook, sdmx, smartsheet,
};

/// A column of every M type the connector reads.
fn columns() -> Vec<Property> {
    [
        ("s", "Edm.String"),
        ("b", "Edm.Boolean"),
        ("i8", "Edm.SByte"),
        ("i16", "Edm.Int16"),
        ("i32", "Edm.Int32"),
        ("i64", "Edm.Int64"),
        ("f", "Edm.Single"),
        ("d", "Edm.Double"),
        ("m", "Edm.Decimal"),
        ("dt", "Edm.Date"),
        ("t", "Edm.DateTime"),
        ("o", "Edm.DateTimeOffset"),
        ("tod", "Edm.TimeOfDay"),
        ("bin", "Edm.Binary"),
    ]
    .into_iter()
    .filter_map(|(n, e)| Property::primitive(n, e))
    .collect()
}

/// A page of `/sales/`'s customers ([`fake::SALES_METADATA`]): complex, collection and duration
/// values, an expanded entity and an expanded collection with a next link.
const SALES_PAGE: &[u8] = br#"{"@odata.context":"http://localhost/feed/$metadata#Customers","value":[{"ID":1,"Name":"Ann","Address":{"City":"Lyon","Zip":"69001","Geo":{"Lat":45.75,"Lon":4.85}},"Tags":["vip","eu"],"Visits":[{"City":"Paris","Zip":null,"Geo":null}],"Wait":"PT1H30M","Manager":{"ID":2,"Name":"Bob","Address":null,"Tags":[],"Visits":[],"Wait":"P1DT0.5S"},"Orders":[{"ID":10,"Amount":"12.50","Customer@odata.navigationLink":"Orders(10)/Customer"}],"Orders@odata.nextLink":"Customers(1)/Orders?$skiptoken=1"},{"ID":2,"@odata.id":"Customers(2)","Manager":null,"Orders":{"__deferred":{"uri":"Customers(2)/Orders"}}}]}"#;

/// Answers of `/sales/`'s function imports and singleton: a decimal value, a complex value, a
/// list, and an entity with expansions nested three levels deep.
const FUNCTION_ANSWERS: [&[u8]; 3] = [
    br#"{"@odata.context":"http://localhost/feed/$metadata#Edm.Decimal","value":19.5}"#,
    br#"{"@odata.context":"http://localhost/feed/$metadata#Customers/$entity","ID":1,"Name":"Ann","City":"Lyon","Zip":"69001","Geo":{"Lat":45.75,"Lon":4.85},"Orders":[{"ID":10,"Amount":"12.50","Customer":{"Name":"Ann","Orders":[{"ID":11,"Customer":null}]}}],"Orders@odata.nextLink":"Me/Orders?$skiptoken=1"}"#,
    br#"{"@odata.context":"http://localhost/feed/$metadata#Collection(Edm.String)","value":["vip","eu","new"]}"#,
];

/// Every reader over one input (shared logic with the fuzz target): the `$metadata` parser, the
/// URL checks, the value readers, an entity-set page in each format, an HTML page's tables and
/// selectors, a WebHDFS listing and folder URL, a Google Drive error answer and spreadsheet URL, and
/// the Google Analytics account list, metadata, report page and error answer, and Microsoft
/// Graph's calendar and event pages and `Retry-After` values, and Smartsheet's list pages, sheet
/// and report pages, error answers and ISO dates, and SDMX-CSV messages in each display format.
fn exercise(data: &[u8]) {
    for d in [
        sdmx::Display::CodesAndLabels,
        sdmx::Display::Codes,
        sdmx::Display::Labels,
    ] {
        let _ = sdmx::parse(data, d, 10_000);
    }
    let _ = smartsheet::parse_page_list(data, smartsheet::ItemKind::Sheet);
    let _ = smartsheet::parse_key_list(data, None);
    let _ = smartsheet::parse_table(data, false);
    let _ = smartsheet::parse_table(data, true);
    let _ = smartsheet::answer_error("x", 429, data);
    let _ = outlook::page_rows(data);
    let _ = outlook::calendar_page(data);
    let _ = legacy::from_atom(data, "http://h/s/X");
    let _ = hdfs::statuses(data);
    let _ = google_sheets::answer_error("x", 403, data);
    let _ = google_analytics::answer_error("x", 429, data);
    let _ = google_analytics::quota_wait(429, data);
    let _ = google_analytics::parse_accounts(data);
    let _ = google_analytics::parse_metadata(data);
    let _ = google_analytics::parse_report(data, &["date", "country"], &["activeUsers", "purchaseRevenue"]);
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = hdfs::options("Hdfs.Files", &[Arg::Text(text.to_string())]);
        let _ = google_sheets::spreadsheet_id(text);
        let _ = csdl::parse(text);
        let limits = html::Limits {
            max_nodes: 100_000,
            max_cells: 1_000_000,
            ..html::Limits::default()
        };
        if let Ok(doc) = html::parse(text, &limits) {
            let mut budget = 2_000_000u64;
            for t in doc.table_nodes() {
                let _ = doc.table(t, &limits, &mut budget);
            }
            if let Ok(s) = html::Selector::parse(text.get(..text.len().min(200)).unwrap_or("td")) {
                let _ = doc.select(0, &s, &mut budget);
            }
        }
        if http::check_url(text).is_ok() {
            let _ = http::join_path(text, text);
            let _ = http::with_query(text, &[(text.to_string(), text.to_string())]);
        }
        for s in text.split('"').take(1000) {
            let _ = http::retry_after(s);
            let _ = odata::date(s);
            let _ = odata::time(s);
            let _ = odata::base64(s);
            let _ = odata::duration(s);
            let _ = smartsheet::parse_iso(s);
            let _ = smartsheet::region(s);
            let _ = sdmx::display(s);
            let _ = sdmx::options(&[
                Arg::Text(s.to_string()),
                Arg::Text("Show codes only".into()),
                Arg::Text(s.to_string()),
            ]);
        }
    }
    let _ = odata::page_rows(data, &columns());
    if let Ok(m) = csdl::parse(fake::SALES_METADATA) {
        let _ = odata_nav::page_entities(data, m.clone(), "Customers");
        let _ = odata_nav::function_answers(data, m);
    }
}

fn seeds() -> Vec<Vec<u8>> {
    vec![
        fake::SHOP_METADATA.as_bytes().to_vec(),
        br#"{"@odata.context":"http://h/$metadata#X","value":[{"s":"a","b":true,"i8":-1,"i16":300,"i32":7,
            "i64":"9007199254740993","f":1.5,"d":"INF","m":"12.50","dt":"2024-02-29",
            "t":"/Date(86400000+0060)/","o":"2024-02-29T10:20:30.1234567+02:00","tod":"13:45:00.5",
            "bin":"AQID_w=="},{"s":null}],"@odata.nextLink":"X?$skiptoken=2"}"#
            .to_vec(),
        b"https://h.example.com/a/b?c=d e#f".to_vec(),
        fake::SHOP_TABLES_PAGE.as_bytes().to_vec(),
        br#"<feed xml:base="http://h/s/" xmlns="http://www.w3.org/2005/Atom" xmlns:d="http://schemas.microsoft.com/ado/2007/08/dataservices" xmlns:m="http://schemas.microsoft.com/ado/2007/08/dataservices/metadata"><link rel="self" href="X"/><entry><content><m:properties><d:i32 m:type="Edm.Int32">7</d:i32><d:b m:type="Edm.Boolean">true</d:b><d:s m:null="true"/></m:properties></content></entry><link rel="next" href="X?$skiptoken=2"/></feed>"#.to_vec(),
        br#"{"d":{"results":[{"__metadata":{},"i64":"5","t":"/Date(-86400000)/","m":"1.5"}],"__next":"http://h/s/X?$skiptoken=1"}}"#.to_vec(),
        b"TABLE > * > TR > :nth-child(2n+1), a[href^='x'] ~ span.k#i".to_vec(),
        br#"{"FileStatuses":{"FileStatus":[{"pathSuffix":"a.csv","type":"FILE","length":12,"modificationTime":1320171722771,"accessTime":0},{"pathSuffix":"sub","type":"DIRECTORY"}]}}"#.to_vec(),
        b"http://nn.example.com:9870/webhdfs/v1/data/sales%202024/".to_vec(),
        br#"{"error":{"code":403,"message":"too large","errors":[{"reason":"exportSizeLimitExceeded"}]}}"#.to_vec(),
        b"https://docs.google.com/spreadsheets/d/1Abc_-9/edit#gid=0".to_vec(),
        br#"{"accountSummaries":[{"account":"accounts/1","displayName":"A","propertySummaries":[{"property":"properties/2","displayName":"P"}]}],"nextPageToken":"t"}"#.to_vec(),
        br#"{"dimensions":[{"apiName":"date","uiName":"Date","category":"Time"}],"metrics":[{"apiName":"activeUsers","type":"TYPE_INTEGER"}]}"#.to_vec(),
        br#"{"dimensionHeaders":[{"name":"date"},{"name":"country"}],"metricHeaders":[{"name":"activeUsers","type":"TYPE_INTEGER"},{"name":"purchaseRevenue","type":"TYPE_CURRENCY"}],"rows":[{"dimensionValues":[{"value":"20240229"},{"value":"(not set)"}],"metricValues":[{"value":"12"},{"value":"1.50"}]}],"rowCount":"1"}"#.to_vec(),
        br#"{"error":{"code":429,"message":"Exhausted property tokens per hour.","status":"RESOURCE_EXHAUSTED"}}"#.to_vec(),
        br#"{"value":[{"id":"AAMk/1=","name":"Calendar"}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/calendars?$skip=1"}"#.to_vec(),
        br#"{"value":[{"id":"e1","subject":"S","start":{"dateTime":"2026-12-01T09:00:00.0000000","timeZone":"UTC"},"categories":["a"],"attendees":[{"emailAddress":{"name":"N"}}],"isAllDay":false,"createdDateTime":"2026-11-20T08:15:30.1234567Z","reminderMinutesBeforeStart":15}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/me/events?$skip=1"}"#.to_vec(),
        br#"<edmx:Edmx><edmx:DataServices><Schema Namespace="N" Alias="a"><EntityType Name="T" BaseType="a.T"><Property Name="P" Type="a.T"/></EntityType><TypeDefinition Name="D" UnderlyingType="a.D"/><EntityContainer><EntitySet Name="S" EntityType="a.T"/></EntityContainer></Schema></edmx:DataServices></edmx:Edmx>"#.to_vec(),
        br#"{"data":[{"id":9001,"name":"W","resourceType":"folder"},{"id":"5001","name":"S","resourceType":"sheet"}],"lastKey":"2","totalPages":3}"#.to_vec(),
        br#"{"totalRowCount":2,"columns":[{"id":1,"virtualId":1,"title":"A","type":"TEXT_NUMBER"},{"id":2,"virtualId":2,"title":"D","type":"DATE"},{"id":3,"virtualId":3,"title":"C","type":"CHECKBOX"},{"id":4,"virtualId":4,"title":"M","type":"DATETIME"}],"rows":[{"cells":[{"columnId":1,"virtualColumnId":1,"value":1.5},{"columnId":2,"virtualColumnId":2,"value":"2024-02-29"},{"columnId":3,"virtualColumnId":3,"value":true},{"columnId":4,"virtualColumnId":4,"value":"2024-02-29T10:20:30.5+02:00"}]}],"errorCode":4003,"message":"Rate limit exceeded."}"#.to_vec(),
        "\u{feff}DATAFLOW;FREQ: Fréquence;OBS_VALUE;COMMENT: Commentaire\r\nSYN:PRICES(1.0): Prix;A: Annuel;12,5;\"Révisé; voir\"\r\nSYN:PRICES(1.0);S1;NaN;\r\n".as_bytes().to_vec(),
        fake::SALES_METADATA.as_bytes().to_vec(),
        SALES_PAGE.to_vec(),
        FUNCTION_ANSWERS[0].to_vec(),
        FUNCTION_ANSWERS[1].to_vec(),
        FUNCTION_ANSWERS[2].to_vec(),
    ]
}

#[test]
fn odata_payloads() {
    let seeds = seeds();
    assert_eq!(columns().len(), 14);
    assert_eq!(csdl::parse(fake::SHOP_METADATA).unwrap().sets.len(), 2);
    let (rows, next) = odata::page_rows(&seeds[1], &columns()).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(next.as_deref(), Some("X?$skiptoken=2"));
    assert_eq!(outlook::calendar_page(&seeds[15]).unwrap().0.len(), 1);
    assert_eq!(outlook::page_rows(&seeds[16]).unwrap().0.len(), 1);
    assert_eq!(smartsheet::parse_key_list(&seeds[18], None).unwrap().0.len(), 2);
    assert_eq!(smartsheet::parse_table(&seeds[19], true).unwrap().rows.len(), 1);
    let t = sdmx::parse(&seeds[20], sdmx::Display::Labels, 10).unwrap();
    assert_eq!(t.rows.len(), 2);
    assert_eq!(t.columns[1].name, "Fréquence");
    let sales = csdl::parse(fake::SALES_METADATA).unwrap();
    assert_eq!(
        odata_nav::page_entities(&seeds[22], sales.clone(), "Customers").unwrap(),
        2
    );
    // each answer reads as the value of some of the functions (the decimal as `OrderTotal`'s two
    // overloads, the entity as `CustomerByName`'s and `AddressOf`'s, the list as `AllTags`'s
    // and `TopCustomers`' page)
    for (i, at_least) in [(23, 2), (24, 2), (25, 2)] {
        let read = odata_nav::function_answers(&seeds[i], sales.clone()).unwrap();
        assert!(read >= at_least, "seed {i}: {read}");
    }
    let dict: &[&[u8]] = &[
        b"<EntityType Name=\"",
        b"<Property Name=\"x\" Type=\"Edm.Int32\"/>",
        b"BaseType=\"",
        b"</",
        b"\"value\":[",
        b"\"@odata.nextLink\":\"",
        b"\"/Date(",
        b"T23:59:59.9999999-14:00",
        b"\"INF\"",
        b"9223372036854775808",
        b"[[[[[[[[",
        b"<m:properties>",
        b"<entry>",
        b" m:null=\"true\"",
        b"{\"d\":{\"results\":[",
        b"<table><tr><td>",
        b" colspan=1000 rowspan=0>",
        b"&#x10FFFF;&eacute",
        b":nth-last-of-type(-n+3)",
        b"{\"pathSuffix\":\"..\",\"type\":\"DIRECTORY\"}",
        b"\"modificationTime\":-9223372036854775808",
        b"{\"dateTime\":\"",
        b"\"reminderMinutesBeforeStart\":2147483648",
        b"DATAFLOW,",
        b"OBS_VALUE",
        b": ",
        b"\"\"\"",
        b"\"Collection(",
        b"<ComplexType Name=\"",
        b"\"PT1H30M\"",
        b"@odata.navigationLink\":\"",
        b"{\"__deferred\":{\"uri\":\"",
        b"\"Orders\":[{\"Orders\":[{",
        b"<FunctionImport Name=\"F\" Function=\"",
        b"<Parameter Name=\"p\" Type=\"Edm.Int32\" Nullable=\"false\"/>",
        b"<ReturnType Type=\"Collection(",
        b"<Singleton Name=\"",
        b"\"Customer\":{\"Orders\":[{\"Customer\":{",
    ];

    smoke::run("odata_payloads", &seeds, dict, 20000, exercise);
}

/// Regression: deeply nested XML overflowed the stack of the `$metadata` parser (fixed by the
/// nesting check in `csdl::parse`).
#[test]
fn deep_metadata_is_refused() {
    let e = csdl::parse(&"<a>".repeat(50_000)).unwrap_err();
    assert!(e.contains("deep"), "{e}");
    // deep JSON stops at serde_json's recursion limit
    assert!(odata::page_rows(&[b'['; 100_000], &columns()).is_err());
}

// ------------------------------------------------------------------------------------------------
// Deterministic mutation engine. The same block is copied into every crate's `tests/fuzz_smoke.rs`
// (crates cannot share test code without a new crate); keep the copies identical. See
// docs/fuzzing.md.

#[allow(dead_code)]
mod smoke {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// Slowest acceptable single input in a debug build: catches pathological slowness.
    const SLOW_INPUT: Duration = Duration::from_secs(3);
    /// No progress for this long is a hang: the watchdog saves the input and aborts the process.
    const HANG: Duration = Duration::from_secs(60);

    /// xorshift64: tiny, deterministic, good enough to pick mutations.
    pub struct Rng(u64);

    impl Rng {
        pub fn new(seed: u64) -> Self {
            Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
        }

        pub fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        pub fn below(&mut self, n: usize) -> usize {
            if n == 0 {
                0
            } else {
                (self.next() % n as u64) as usize
            }
        }
    }

    const INTERESTING: [u64; 16] = [
        0,
        1,
        2,
        0x7f,
        0x80,
        0xff,
        0x100,
        0x7fff,
        0x8000,
        0xffff,
        0x1_0000,
        0x7fff_ffff,
        0x8000_0000,
        0xffff_ffff,
        0x7fff_ffff_ffff_ffff,
        u64::MAX,
    ];

    /// Applies 1–6 random mutations: bit flips, byte sets, truncation, insertion, deletion,
    /// interesting integers, splices and crossovers with other seeds, chunk copies and
    /// dictionary tokens.
    pub fn mutate(rng: &mut Rng, seeds: &[Vec<u8>], dict: &[&[u8]], data: &mut Vec<u8>, max_len: usize) {
        for _ in 0..1 + rng.below(6) {
            let len = data.len();
            match rng.below(11) {
                0 if len > 0 => {
                    let i = rng.below(len);
                    data[i] ^= 1 << rng.below(8);
                }
                1 if len > 0 => {
                    let i = rng.below(len);
                    data[i] = rng.next() as u8;
                }
                2 => data.truncate(rng.below(len + 1)),
                3 => {
                    let at = rng.below(len + 1);
                    let n = 1 + rng.below(16);
                    let bytes: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
                    data.splice(at..at, bytes);
                }
                4 if len > 0 => {
                    let a = rng.below(len);
                    let b = (a + 1 + rng.below(64)).min(len);
                    data.drain(a..b);
                }
                5 if len > 0 => {
                    let bytes = INTERESTING[rng.below(INTERESTING.len())].to_le_bytes();
                    let width = [1usize, 2, 4, 8][rng.below(4)];
                    let at = rng.below(len);
                    for (k, b) in bytes.iter().take(width).enumerate() {
                        if let Some(slot) = data.get_mut(at + k) {
                            *slot = *b;
                        }
                    }
                }
                6 if !seeds.is_empty() => {
                    // Splice: overwrite a range with a slice of another seed.
                    let other = &seeds[rng.below(seeds.len())];
                    let from = rng.below(other.len() + 1);
                    let n = rng.below(other.len() - from + 1).min(256);
                    let at = rng.below(len + 1);
                    let end = (at + rng.below(256)).min(len);
                    data.splice(at..end, other[from..from + n].iter().copied());
                }
                7 if !seeds.is_empty() => {
                    // Crossover: our head, another seed's tail.
                    let other = &seeds[rng.below(seeds.len())];
                    data.truncate(rng.below(len + 1));
                    let from = rng.below(other.len() + 1);
                    data.extend_from_slice(&other[from..]);
                }
                8 if len > 1 => {
                    let a = rng.below(len);
                    let n = (1 + rng.below(64)).min(len - a);
                    let chunk = data[a..a + n].to_vec();
                    let at = rng.below(len + 1);
                    data.splice(at..at, chunk);
                }
                9 if !dict.is_empty() => {
                    let token = dict[rng.below(dict.len())];
                    let at = rng.below(len + 1);
                    data.splice(at..at, token.iter().copied());
                }
                10 if len > 0 => {
                    let i = rng.below(len);
                    data[i] = data[i].wrapping_add(rng.below(5) as u8).wrapping_sub(2);
                }
                _ => {}
            }
        }
        data.truncate(max_len);
    }

    struct Watch {
        progress: AtomicU64,
        done: AtomicBool,
        input: Mutex<Vec<u8>>,
    }

    fn fnv(s: &str) -> u64 {
        s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        })
    }

    fn save(target: &str, kind: &str, input: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!("bicraft-fuzz-smoke-{target}-{kind}.bin"));
        let _ = std::fs::write(&path, input);
        path
    }

    /// `BICRAFT_FUZZ_SEED_DIR=<dir>` writes the seeds to `<dir>/<target>/` (how the cargo-fuzz
    /// corpus under `fuzz/corpus/` is generated).
    fn dump_seeds(target: &str, seeds: &[Vec<u8>]) {
        let Some(dir) = bicraft_env::var_os("BICRAFT_FUZZ_SEED_DIR") else {
            return;
        };
        let dir = PathBuf::from(dir).join(target);
        std::fs::create_dir_all(&dir).unwrap();
        for (i, s) in seeds.iter().enumerate() {
            std::fs::write(dir.join(format!("seed-{i:03}")), s).unwrap();
        }
    }

    fn watchdog(target: &str, watch: &Watch) {
        let mut last = u64::MAX;
        let mut since = Instant::now();
        while !watch.done.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
            let now = watch.progress.load(Ordering::Relaxed);
            if now != last {
                last = now;
                since = Instant::now();
            } else if since.elapsed() > HANG {
                let input = watch.input.lock().map(|g| g.clone()).unwrap_or_default();
                let path = save(target, "hang", &input);
                eprintln!(
                    "{target}: no progress for {HANG:?}; input saved to {}",
                    path.display()
                );
                std::process::exit(1);
            }
        }
    }

    /// Runs every seed, then `iters` mutated inputs, through `exercise`. Fails on a panic or on
    /// an input slower than [`SLOW_INPUT`]; the offending input is saved under the temp dir.
    /// `BICRAFT_FUZZ_SMOKE_ITERS` overrides `iters`.
    pub fn run(target: &str, seeds: &[Vec<u8>], dict: &[&[u8]], iters: usize, exercise: impl Fn(&[u8])) {
        assert!(!seeds.is_empty(), "{target}: no seeds");
        dump_seeds(target, seeds);
        // `BICRAFT_FUZZ_REPLAY=<file>` runs one saved input (a reproducer) and nothing else.
        if let Some(path) = bicraft_env::var_os("BICRAFT_FUZZ_REPLAY") {
            exercise(&std::fs::read(path).unwrap());
            return;
        }
        let iters = bicraft_env::var("BICRAFT_FUZZ_SMOKE_ITERS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(iters);
        let max_len = seeds.iter().map(Vec::len).max().unwrap_or(0) * 2 + 64;
        let watch = Arc::new(Watch {
            progress: AtomicU64::new(0),
            done: AtomicBool::new(false),
            input: Mutex::new(Vec::new()),
        });
        let dog = {
            let watch = Arc::clone(&watch);
            let target = target.to_string();
            std::thread::spawn(move || watchdog(&target, &watch))
        };
        let mut rng = Rng::new(fnv(target));
        let start = Instant::now();
        let mut slowest = (Duration::ZERO, Vec::new());
        for i in 0..seeds.len() + iters {
            let input = match seeds.get(i) {
                Some(seed) => seed.clone(),
                None => {
                    let mut data = seeds[rng.below(seeds.len())].clone();
                    mutate(&mut rng, seeds, dict, &mut data, max_len);
                    data
                }
            };
            if let Ok(mut slot) = watch.input.lock() {
                slot.clone_from(&input);
            }
            let t = Instant::now();
            let outcome = catch_unwind(AssertUnwindSafe(|| exercise(&input)));
            let took = t.elapsed();
            watch.progress.fetch_add(1, Ordering::Relaxed);
            if outcome.is_err() {
                watch.done.store(true, Ordering::Relaxed);
                let path = save(target, "crash", &input);
                panic!(
                    "{target}: input #{i} panicked; reproducer saved to {}",
                    path.display()
                );
            }
            if took > slowest.0 {
                slowest = (took, input);
            }
        }
        watch.done.store(true, Ordering::Relaxed);
        let _ = dog.join();
        eprintln!(
            "{target}: {} inputs in {:.2?}, slowest {:.2?}",
            seeds.len() + iters,
            start.elapsed(),
            slowest.0
        );
        if slowest.0 > SLOW_INPUT {
            let path = save(target, "slow", &slowest.1);
            panic!(
                "{target}: one input took {:.2?} (budget {SLOW_INPUT:?}); saved to {}",
                slowest.0,
                path.display()
            );
        }
    }

    /// Splits `data` into `n` frames; all but the last carry a u32 LE length prefix (clamped to
    /// what is left). The fuzz targets use the same framing.
    pub fn frames(data: &[u8], n: usize) -> Vec<&[u8]> {
        let mut out = Vec::with_capacity(n);
        let mut rest = data;
        for _ in 1..n {
            let (len, tail) = match rest.split_first_chunk::<4>() {
                Some((l, t)) => (u32::from_le_bytes(*l) as usize, t),
                None => (0, &[][..]),
            };
            let len = len.min(tail.len());
            out.push(&tail[..len]);
            rest = &tail[len..];
        }
        out.push(rest);
        out
    }

    /// The inverse of [`frames`].
    pub fn frame(parts: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for (i, p) in parts.iter().enumerate() {
            if i + 1 < parts.len() {
                out.extend_from_slice(&(p.len() as u32).to_le_bytes());
            }
            out.extend_from_slice(p);
        }
        out
    }

    /// Documents as `[u16 LE name length][name][u32 LE data length][data]`, repeated (lengths
    /// clamped, at most 4096 documents). The fuzz targets use the same encoding.
    pub fn docs(mut data: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        while !data.is_empty() && out.len() < 4096 {
            let (n, rest) = match data.split_first_chunk::<2>() {
                Some((l, t)) => (usize::from(u16::from_le_bytes(*l)), t),
                None => (0, &[][..]),
            };
            let n = n.min(rest.len());
            let name = String::from_utf8_lossy(&rest[..n]).into_owned();
            let rest = &rest[n..];
            let (m, rest) = match rest.split_first_chunk::<4>() {
                Some((l, t)) => (u32::from_le_bytes(*l) as usize, t),
                None => (0, &[][..]),
            };
            let m = m.min(rest.len());
            out.push((name, rest[..m].to_vec()));
            data = &rest[m..];
        }
        out
    }

    /// The inverse of [`docs`].
    pub fn pack_docs(docs: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, data) in docs {
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
        }
        out
    }

    /// Reads every file under `dir` as `(path relative to dir with '/' separators, bytes)`,
    /// sorted by path.
    pub fn read_tree(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
        fn walk(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(String, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    let rel = path
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.push((rel, std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    /// JSON-ish tokens for text formats.
    pub const JSON_DICT: &[&[u8]] = &[
        b"{",
        b"}",
        b"[",
        b"]",
        b"\"",
        b":",
        b",",
        b"null",
        b"true",
        b"-1",
        b"1e999",
        b"0.5",
        b"\\u0000",
        b"\\\"",
        b"{\"\":",
        b"[[[[",
        b"\"name\"",
        b"\"config\"",
        b"\"expression\"",
    ];
}
