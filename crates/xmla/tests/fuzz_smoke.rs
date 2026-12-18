//! Fuzz smoke test: mutated XML for Analysis answers (rowsets with their inline schema, SOAP
//! faults, exceptions inside the result, the multidimensional data sets of a cube's MDX query)
//! must give `Err` or rows, never a panic, a hang or an unbounded allocation. Mirrors the
//! `xmla_answers` cargo-fuzz target (docs/fuzzing.md).

/// The readers over one input (shared logic with the fuzz target), at most 10 000 rows; a
/// rowset read is also taken as a cube's dimensions, levels and measures, whose fields a
/// Navigator lists.
fn exercise(data: &[u8]) {
    if let Ok(rows) = bicraft_xmla::read_answer(data, 10_000)
        && let Ok(m) = bicraft_xmla::cube::meta(&rows, &rows, &rows, true)
    {
        let _ = bicraft_xmla::cube::fields(&m);
    }
    let _ = bicraft_xmla::read_mddataset(data, 10_000);
}

/// A data set of two measures by two rows, a missing cell and a cell holding an error.
const DATASET: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis"><return><root xmlns="urn:schemas-microsoft-com:xml-analysis:mddataset" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><OlapInfo/><Axes><Axis name="Axis0"><Tuples><Tuple><Member Hierarchy="[Measures]"><UName>[Measures].[A]</UName><Caption>A</Caption></Member></Tuple><Tuple><Member Hierarchy="[Measures]"><UName>[Measures].[B]</UName><Caption>B</Caption></Member></Tuple></Tuples></Axis><Axis name="Axis1"><Tuples><Tuple><Member Hierarchy="[C].[City]"><UName>[C].[City].&amp;[Lyon]</UName><Caption>Lyon</Caption></Member></Tuple><Tuple><Member Hierarchy="[C].[City]"><UName>[C].[City].&amp;[Paris]</UName><Caption>Paris</Caption></Member></Tuple></Tuples></Axis><Axis name="SlicerAxis"><Tuples><Tuple/></Tuples></Axis></Axes><CellData><Cell CellOrdinal="0"><Value xsi:type="xsd:double">1.5</Value></Cell><Cell CellOrdinal="1"><Value xsi:type="xsd:long">2</Value></Cell><Cell CellOrdinal="3"><Value><Error><ErrorCode>1</ErrorCode><Description>bad cell</Description></Error></Value></Cell></CellData></root></return></ExecuteResponse></soap:Body></soap:Envelope>"#;

/// A rowset with a column of every type the reader maps, a null and an untyped column.
const ROWSET: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?><soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis"><return><root xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:sql="urn:schemas-microsoft-com:xml-sql"><xsd:schema><xsd:complexType name="row"><xsd:sequence><xsd:element name="T_x005B_s_x005D_" sql:field="T[s]" type="xsd:string" minOccurs="0"/><xsd:element name="b" type="xsd:boolean"/><xsd:element name="i8" type="xsd:byte"/><xsd:element name="u8" type="xsd:unsignedByte"/><xsd:element name="i16" type="xsd:short"/><xsd:element name="i32" type="xsd:int"/><xsd:element name="i64" type="xsd:long"/><xsd:element name="u64" type="xsd:unsignedLong"/><xsd:element name="f" type="xsd:float"/><xsd:element name="d" type="xsd:double"/><xsd:element name="m" type="xsd:decimal"/><xsd:element name="dt" type="xsd:dateTime"/><xsd:element name="da" type="xsd:date"/><xsd:element name="t" type="xsd:time"/><xsd:element name="bin" type="xsd:base64Binary"/><xsd:element name="v"/><xsd:element name="r"><xsd:simpleType><xsd:restriction base="xsd:string"><xsd:maxLength value="10"/></xsd:restriction></xsd:simpleType></xsd:element></xsd:sequence></xsd:complexType></xsd:schema><row><T_x005B_s_x005D_>a &amp; b</T_x005B_s_x005D_><b>true</b><i8>-128</i8><u8>255</u8><i16>-32768</i16><i32>2147483647</i32><i64>-9223372036854775808</i64><u64>18446744073709551615</u64><f>1.5E3</f><d>-INF</d><m>-123.4567890123</m><dt>2026-01-05T10:20:30.1234567</dt><da>9999-12-31</da><t>23:59:59.999</t><bin>AQID</bin><v xsi:type="xsd:long">7</v><r>x</r></row><row><b>0</b><d>NaN</d><v xsi:type="xsd:dateTime">1899-12-30T00:00:00</v><i64 xsi:nil="true"/></row></root></return></ExecuteResponse></soap:Body></soap:Envelope>"#;
const FAULT: &[u8] = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><soap:Fault><faultcode>XMLAnalysisError.0xc10a0004</faultcode><faultstring>boom</faultstring><detail><Error ErrorCode="3238658052" Description="Query (1, 1) boom." Source="x"/></detail></soap:Fault></soap:Body></soap:Envelope>"#;
/// Column names escaped as `_xHHHH_` without `sql:field`, decoded from the element names.
const ESCAPED: &[u8] = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis"><return><root xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsd="http://www.w3.org/2001/XMLSchema"><xsd:schema><xsd:complexType name="row"><xsd:sequence><xsd:element name="a_x0020_b_x00E9_" type="xsd:int"/><xsd:element name="_x005B_c_x005D_"/></xsd:sequence></xsd:complexType></xsd:schema><row><a_x0020_b_x00E9_>1</a_x0020_b_x00E9_></row></root></return></ExecuteResponse></soap:Body></soap:Envelope>"#;
const EXCEPTION: &[u8] = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><ExecuteResponse xmlns="urn:schemas-microsoft-com:xml-analysis"><return><root xmlns="urn:schemas-microsoft-com:xml-analysis:empty"><Exception xmlns="urn:schemas-microsoft-com:xml-analysis:exception"/><Messages xmlns="urn:schemas-microsoft-com:xml-analysis:exception"><Error ErrorCode="1" Description="gone"/></Messages></root></return></ExecuteResponse></soap:Body></soap:Envelope>"#;

/// One rowset holding every column a cube's fields read: a dimension, a hierarchy's levels (its
/// All level too) and measures, one with a display folder.
const LEVELS: &[u8] = br#"<soap:Envelope xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"><soap:Body><DiscoverResponse xmlns="urn:schemas-microsoft-com:xml-analysis"><return><root xmlns="urn:schemas-microsoft-com:xml-analysis:rowset" xmlns:xsd="http://www.w3.org/2001/XMLSchema"><xsd:schema><xsd:complexType name="row"><xsd:sequence><xsd:element name="DIMENSION_UNIQUE_NAME" type="xsd:string"/><xsd:element name="DIMENSION_TYPE" type="xsd:short"/><xsd:element name="HIERARCHY_UNIQUE_NAME" type="xsd:string"/><xsd:element name="LEVEL_UNIQUE_NAME" type="xsd:string"/><xsd:element name="LEVEL_TYPE" type="xsd:int"/><xsd:element name="LEVEL_CAPTION" type="xsd:string"/><xsd:element name="MEASURE_NAME" type="xsd:string"/><xsd:element name="MEASURE_UNIQUE_NAME" type="xsd:string"/><xsd:element name="MEASURE_DISPLAY_FOLDER" type="xsd:string"/><xsd:element name="DATA_TYPE" type="xsd:unsignedShort"/></xsd:sequence></xsd:complexType></xsd:schema><row><DIMENSION_UNIQUE_NAME>[C]</DIMENSION_UNIQUE_NAME><DIMENSION_TYPE>3</DIMENSION_TYPE><HIERARCHY_UNIQUE_NAME>[C].[Geo]</HIERARCHY_UNIQUE_NAME><LEVEL_UNIQUE_NAME>[C].[Geo].[(All)]</LEVEL_UNIQUE_NAME><LEVEL_TYPE>1</LEVEL_TYPE><MEASURE_NAME>A</MEASURE_NAME><MEASURE_UNIQUE_NAME>[Measures].[A]</MEASURE_UNIQUE_NAME><DATA_TYPE>5</DATA_TYPE></row><row><DIMENSION_UNIQUE_NAME>[C]</DIMENSION_UNIQUE_NAME><HIERARCHY_UNIQUE_NAME>[C].[Geo]</HIERARCHY_UNIQUE_NAME><LEVEL_UNIQUE_NAME>[C].[Geo].[City]]x]</LEVEL_UNIQUE_NAME><LEVEL_TYPE>0</LEVEL_TYPE><LEVEL_CAPTION>City</LEVEL_CAPTION><MEASURE_UNIQUE_NAME>[Measures].[B]</MEASURE_UNIQUE_NAME><MEASURE_DISPLAY_FOLDER>F\\G</MEASURE_DISPLAY_FOLDER></row></root></return></DiscoverResponse></soap:Body></soap:Envelope>"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        LEVELS.to_vec(),
        ROWSET.to_vec(),
        FAULT.to_vec(),
        EXCEPTION.to_vec(),
        ESCAPED.to_vec(),
        DATASET.to_vec(),
        b"<soap:Envelope xmlns:soap=\"http://schemas.xmlsoap.org/soap/envelope/\"><soap:Body><DiscoverResponse xmlns=\"urn:schemas-microsoft-com:xml-analysis\"><return/></DiscoverResponse></soap:Body></soap:Envelope>".to_vec(),
    ]
}

#[test]
fn xmla_answers() {
    let seeds = seeds();
    let levels = bicraft_xmla::read_answer(LEVELS, 10_000).unwrap();
    let meta = bicraft_xmla::cube::meta(&levels, &levels, &levels, true).unwrap();
    let fields = bicraft_xmla::cube::fields(&meta).unwrap();
    assert_eq!(
        (fields.dimensions.len(), fields.measures.len()),
        (1, 2),
        "the seed's fields read"
    );
    let rows = bicraft_xmla::read_answer(ROWSET, 10_000).unwrap();
    assert_eq!(rows.columns.len(), 17);
    assert_eq!(rows.rows.len(), 2);
    assert!(bicraft_xmla::read_answer(FAULT, 10_000).is_err());
    let names = bicraft_xmla::read_answer(ESCAPED, 10_000).unwrap().columns;
    assert_eq!(names.first().map(|c| c.name.as_str()), Some("a b\u{e9}"));
    let set = bicraft_xmla::read_mddataset(DATASET, 10_000).unwrap();
    assert_eq!(
        (
            set.columns.len(),
            set.rows.as_ref().map(Vec::len),
            set.cells.len()
        ),
        (2, Some(2), 3)
    );
    assert!(bicraft_xmla::read_mddataset(DATASET, 1).is_err());
    let dict: &[&[u8]] = &[
        b"<row>",
        b"</row>",
        b"xsi:type=\"xsd:",
        b"xsi:nil=\"true\"",
        b"type=\"xsd:dateTime\"",
        b"sql:field=\"",
        b"_x005B_",
        b"_x",
        b"_x00",
        b"&amp;",
        b"&#x0;",
        b"<!DOCTYPE x [<!ENTITY a \"aaaaaaaaaa\">]>",
        b"<soap:Fault>",
        b"<Exception/>",
        b"<xsd:element name=\"",
        b"9999-99-99T99:99:99.9999999999",
        b"18446744073709551616",
        b"<Tuple>",
        b"</Tuple>",
        b"<Member Hierarchy=\"[x]\"><UName>[x]</UName><Caption>x</Caption></Member>",
        b"CellOrdinal=\"",
        b"<Axis name=\"Axis1\">",
        b"<Error><Description>",
        b"<LEVEL_UNIQUE_NAME>[a].[b]]",
        b"<LEVEL_TYPE>1</LEVEL_TYPE>",
        b"<DIMENSION_TYPE>2</DIMENSION_TYPE>",
        b"<MEASURE_DISPLAY_FOLDER>",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("xmla_answers", &seeds, &dict, 50000, exercise);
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
