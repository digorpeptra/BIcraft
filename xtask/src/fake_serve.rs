//! `cargo xtask fake-serve KIND --port P [--cred FILE] [--plain] [--sqlam LEVEL] [--cert PEM --key PEM]`: runs one of
//! BIcraft's scripted database servers (the `fake` modules of `bicraft-postgres` (also as
//! Vertica), `bicraft-sqlserver`, `bicraft-hive`, `bicraft-db2` (Db2 and Informix),
//! `bicraft-mysql` and `bicraft-trino` (as Starburst, plain HTTP)) on a loopback port, with a small synthetic catalogue, so a client such as Power BI Desktop's
//! Get data can be pointed at it as a black box (docs/formats/desktop-connectors.md). What the
//! client sends is logged as it arrives: the statements and calls the fake saw, and for each
//! connection the bytes it sent, the last of them in hexadecimal when the fake closed it (a
//! message it does not handle). Runs until killed.
//!
//! Only 127.0.0.1 ports 18000–18199 are taken; the password is generated for the run and written
//! to `--cred FILE` (never printed), or read from that file when it exists, so a restarted fake
//! takes the password a client stored. The fakes are linked only with the `fakes` feature, so
//! `cargo xtask fake-serve` re-runs itself as `cargo run -p xtask --features fakes -- fake-serve …`.
//!
//! Role: serve connector (oracle)
#![cfg_attr(not(feature = "fakes"), allow(dead_code))]

const USAGE: &str = "usage: cargo xtask fake-serve \
postgres|redshift|vertica|sqlserver|spark|spark-http|hive|hive-http|impala|db2|informix|mysql|starburst \
--port 18000..18199 [--user NAME] [--cred FILE] [--plain] [--sqlam LEVEL] [--cert PEM --key PEM]";

/// Command-line options.
#[derive(Debug, Clone)]
pub struct Opts {
    pub kind: String,
    pub port: u16,
    pub user: String,
    pub cred: Option<std::path::PathBuf>,
    /// No TLS (the fakes that take it either way).
    pub plain: bool,
    /// The SQL application manager level the Db2 and Informix fakes announce (7 by default). Their
    /// descriptions and communications areas keep level 7's layouts: a higher level is a probe of
    /// what a client asks next, not a level-8 server (docs/formats/desktop-connectors.md).
    pub sqlam: Option<u16>,
    /// The PEM certificate chain and key the PostgreSQL fakes answer TLS with, instead of the
    /// test certificate committed with them: a certificate made for one run, whose CA a client
    /// that checks its system's trust store is told to trust (docs/formats/desktop-connectors.md).
    pub cert: Option<(std::path::PathBuf, std::path::PathBuf)>,
}

impl Opts {
    pub fn parse(args: &[String]) -> Result<Opts, String> {
        let mut it = args.iter();
        let kind = it.next().ok_or(USAGE)?.clone();
        let mut o = Opts {
            kind,
            port: 0,
            user: "bicraft".into(),
            cred: None,
            plain: false,
            sqlam: None,
            cert: None,
        };
        let (mut cert, mut key) = (None, None);
        while let Some(a) = it.next() {
            let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
            match a.as_str() {
                "--port" => o.port = value("--port")?.parse().map_err(|_| "--port: a number")?,
                "--user" => o.user = value("--user")?,
                "--cred" => o.cred = Some(value("--cred")?.into()),
                "--plain" => o.plain = true,
                "--sqlam" => o.sqlam = Some(value("--sqlam")?.parse().map_err(|_| "--sqlam: a number")?),
                "--cert" => cert = Some(value("--cert")?.into()),
                "--key" => key = Some(value("--key")?.into()),
                other => return Err(format!("unknown option `{other}`\n{USAGE}")),
            }
        }
        o.cert = match (cert, key) {
            (Some(c), Some(k)) => Some((c, k)),
            (None, None) => None,
            _ => return Err(format!("--cert and --key go together\n{USAGE}")),
        };
        if o.cert.is_some() && !matches!(o.kind.as_str(), "postgres" | "redshift" | "vertica") {
            return Err(format!(
                "--cert: only the PostgreSQL fakes (postgres, redshift, vertica) take one\n{USAGE}"
            ));
        }
        if !(18000..=18199).contains(&o.port) {
            return Err(format!("--port must be in 18000..=18199\n{USAGE}"));
        }
        Ok(o)
    }
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let o = Opts::parse(args)?;
    #[cfg(feature = "fakes")]
    {
        run::serve(&o)
    }
    #[cfg(not(feature = "fakes"))]
    {
        let _ = o;
        let mut c = crate::cargo();
        c.args([
            "run",
            "--quiet",
            "-p",
            "xtask",
            "--features",
            "fakes",
            "--",
            "fake-serve",
        ]);
        c.args(args);
        crate::run(c, "cargo run -p xtask --features fakes -- fake-serve")
    }
}

/// A password for one run: 24 letters and digits from the clock and the process id, mixed by
/// SplitMix64 (a throwaway test credential for a loopback fake, not a secret of any account).
pub fn run_password() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut x = nanos ^ (u64::from(std::process::id()) << 32);
    const ALPHABET: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    (0..24)
        .map(|_| {
            x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = x;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^= z >> 31;
            char::from(
                ALPHABET
                    .get((z % ALPHABET.len() as u64) as usize)
                    .copied()
                    .unwrap_or(b'x'),
            )
        })
        .collect()
}

/// `bytes` with the run password masked by `*` before they are logged: its text in ASCII and
/// in UTF-16LE (a SASL `PLAIN` response, a login record) and every `Authorization:` header's
/// value up to its line end (HTTP basic authentication carries it in base64).
pub fn redact(bytes: &[u8], password: &str) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let wide: Vec<u8> = password.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for needle in [password.as_bytes(), wide.as_slice()] {
        if needle.is_empty() {
            continue;
        }
        let mut i = 0usize;
        while let Some(w) = out.get(i..i.saturating_add(needle.len())) {
            if w == needle {
                out.iter_mut().skip(i).take(needle.len()).for_each(|b| *b = b'*');
                i = i.saturating_add(needle.len());
            } else {
                i = i.saturating_add(1);
            }
        }
    }
    let header = b"authorization:";
    let mut i = 0usize;
    while let Some(w) = out.get(i..i.saturating_add(header.len())) {
        if w.eq_ignore_ascii_case(header) {
            let start = i.saturating_add(header.len());
            out.iter_mut()
                .skip(start)
                .take_while(|b| **b != b'\r' && **b != b'\n')
                .for_each(|b| *b = b'*');
            i = start;
        } else {
            i = i.saturating_add(1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn redact_masks_the_password_in_every_form_a_client_sends() {
        let pw = "s3cretRun";
        let mut sasl = b"\x02\x00\x00\x00\x13\x00bicraft\x00".to_vec();
        sasl.extend_from_slice(pw.as_bytes());
        let wide: Vec<u8> = pw.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let http =
            b"POST /cli HTTP/1.1\r\nAuthorization: Basic YmljcmFmdDpzM2NyZXRSdW4=\r\nHost: x\r\n".to_vec();
        for input in [sasl, wide.clone(), http] {
            let out = super::redact(&input, pw);
            assert_eq!(out.len(), input.len(), "same length");
            assert!(!out.windows(pw.len()).any(|w| w == pw.as_bytes()));
            assert!(!out.windows(wide.len()).any(|w| w == wide.as_slice()));
            assert!(
                !out.windows(8).any(|w| w == b"YmljcmFm"),
                "basic credentials masked"
            );
        }
        assert!(
            super::redact(b"bicraft", pw).starts_with(b"bicraft"),
            "other bytes kept"
        );
    }
}

#[cfg(feature = "fakes")]
mod run {
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::Opts;

    /// The synthetic catalogue: one table `sales` (and a view `v_sales` over it) of three rows.
    pub const COLUMNS: [&str; 5] = ["id", "label", "amount", "day", "ok"];
    pub const ROWS: [[&str; 5]; 3] = [
        ["1", "alpha", "10.50", "2026-01-02", "true"],
        ["2", "beta", "-3.25", "2026-02-03", "false"],
        ["3", "gamma", "0.00", "2026-03-04", "true"],
    ];

    fn log(line: &str) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }

    pub fn serve(o: &Opts) -> Result<(), String> {
        // a restarted fake keeps the password of its file, which the client may have stored
        let kept = o.cred.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
        let password = match kept.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            Some(p) => p,
            None => super::run_password(),
        };
        if let Some(path) = &o.cred {
            std::fs::write(path, &password).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        let (upstream, mut poll): (u16, Box<dyn FnMut() -> Vec<String> + Send>) = match o.kind.as_str() {
            "postgres" | "redshift" | "vertica" => pg::start(o, &password)?,
            "db2" | "informix" => db2::start(o, &password)?,
            "mysql" => mysql::start(o, &password)?,
            "starburst" => trino::start(o, &password)?,
            "sqlserver" => tds::start(o, &password)?,
            "spark" | "spark-http" | "hive" | "hive-http" | "impala" => hive::start(o, &password)?,
            other => return Err(format!("unknown kind `{other}`\n{}", super::USAGE)),
        };
        let listener =
            TcpListener::bind(("127.0.0.1", o.port)).map_err(|e| format!("port {}: {e}", o.port))?;
        log(&format!(
            "fake {} on 127.0.0.1:{} (user {}, tls {})",
            o.kind, o.port, o.user, !o.plain
        ));
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(300));
                for line in poll() {
                    log(&line);
                }
            }
        });
        let count = Arc::new(AtomicUsize::new(0));
        let password: Arc<str> = password.into();
        for client in listener.incoming().flatten() {
            let n = count.fetch_add(1, Ordering::SeqCst) + 1;
            let password = Arc::clone(&password);
            std::thread::spawn(move || proxy(n, client, upstream, password));
        }
        Ok(())
    }

    /// Passes one connection's bytes to the fake and back, then logs what the client sent.
    fn proxy(n: usize, client: TcpStream, upstream: u16, password: Arc<str>) {
        let Ok(server) = TcpStream::connect(("127.0.0.1", upstream)) else {
            log(&format!("conn {n}: fake unreachable"));
            return;
        };
        log(&format!("conn {n}: open"));
        let (Ok(mut c_in), Ok(mut s_out)) = (client.try_clone(), server.try_clone()) else {
            return;
        };
        let tail = Arc::new(Mutex::new((0usize, Vec::<u8>::new())));
        let t2 = Arc::clone(&tail);
        let up = std::thread::spawn(move || {
            let mut buf = [0u8; 16 << 10];
            while let Ok(k @ 1..) = c_in.read(&mut buf) {
                let Some(b) = buf.get(..k) else { break };
                if let Ok(mut t) = t2.lock() {
                    t.0 += k;
                    t.1.extend_from_slice(b);
                    let excess = t.1.len().saturating_sub(512);
                    t.1.drain(..excess);
                }
                if s_out.write_all(b).is_err() {
                    break;
                }
            }
            let _ = s_out.shutdown(Shutdown::Write);
        });
        let (mut s_in, mut c_out) = (server, client);
        let mut back = 0usize;
        let mut buf = [0u8; 16 << 10];
        while let Ok(k @ 1..) = s_in.read(&mut buf) {
            back += k;
            if buf.get(..k).is_none_or(|b| c_out.write_all(b).is_err()) {
                break;
            }
        }
        let client_open = !up.is_finished();
        let _ = c_out.shutdown(Shutdown::Both);
        let _ = up.join();
        let (sent, last) = tail.lock().map(|t| (t.0, t.1.clone())).unwrap_or_default();
        let hex: String = super::redact(&last, &password)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        log(&format!(
            "conn {n}: closed by {} (client sent {sent} bytes, fake sent {back}); client's last bytes: {hex}",
            if client_open { "the fake" } else { "the client" }
        ));
    }

    /// The column names of a select's outer list (each item's `as NAME`, else its last
    /// identifier), read before its first line that starts with `from`: the columns of an empty
    /// answer to a query the catalogue does not hold.
    pub fn aliases(sql: &str) -> Vec<String> {
        let head: String = sql
            .lines()
            .take_while(|l| !l.trim_start().to_ascii_lowercase().starts_with("from"))
            .collect::<Vec<_>>()
            .join(" ");
        let head = head.trim_start();
        let list = head
            .get(..6)
            .filter(|s| s.eq_ignore_ascii_case("select"))
            .and_then(|_| head.get(6..))
            .unwrap_or_default();
        // the items, split at the commas outside parentheses
        let (mut items, mut cur, mut depth) = (Vec::new(), String::new(), 0i32);
        for c in list.chars() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                ',' if depth == 0 => {
                    items.push(std::mem::take(&mut cur));
                    continue;
                }
                _ => {}
            }
            cur.push(c);
        }
        items.push(cur);
        items
            .iter()
            .filter_map(|item| {
                let words: Vec<&str> = item.split_whitespace().collect();
                let name = match words.as_slice() {
                    [.., a, n] if a.eq_ignore_ascii_case("as") => n,
                    [.., n] => n.rsplit('.').next().unwrap_or(n),
                    [] => return None,
                };
                Some(
                    name.trim_matches(|c| c == '"' || c == '[' || c == ']')
                        .to_string(),
                )
            })
            .collect()
    }

    /// New entries of a list the fake keeps, as log lines.
    fn fresh<T: std::fmt::Debug>(label: &str, list: &[T], seen: &mut usize) -> Vec<String> {
        let out = list
            .iter()
            .skip(*seen)
            .map(|x| format!("{label}: {x:?}"))
            .collect();
        *seen = list.len();
        out
    }

    mod pg {
        use std::sync::Arc;

        use bicraft_postgres::fake::{self, Reply, Script};
        use bicraft_postgres::types::oid;

        use super::{COLUMNS, Opts, ROWS, fresh};

        type Started = (u16, Box<dyn FnMut() -> Vec<String> + Send>);

        fn answer(sql: &str) -> Reply {
            let q = sql.to_ascii_lowercase();
            let table = |cols: &[(&str, u32)], rows: Vec<Vec<Option<String>>>| Reply::Rows {
                columns: cols.iter().map(|(n, o)| (n.to_string(), *o)).collect(),
                rows,
            };
            if q.contains("from \"public\".\"sales\"") || q.contains("from public.sales") {
                let cols = [
                    (COLUMNS[0], oid::INT4),
                    (COLUMNS[1], oid::TEXT),
                    (COLUMNS[2], oid::NUMERIC),
                    (COLUMNS[3], oid::DATE),
                    (COLUMNS[4], oid::BOOL),
                ];
                let rows = ROWS
                    .iter()
                    .map(|r| {
                        r.iter()
                            .map(|c| match *c {
                                "true" => Some("t".to_string()),
                                "false" => Some("f".to_string()),
                                c => Some(c.to_string()),
                            })
                            .collect()
                    })
                    .collect();
                return table(&cols, rows);
            }
            // a driver's catalogue of types: the base types of pg_catalog, `record` and `void`
            if q.contains("load all supported types") {
                let cols = [
                    ("nspname", oid::NAME),
                    ("typname", oid::NAME),
                    ("oid", oid::OID),
                    ("typrelid", oid::OID),
                    ("typbasetype", oid::OID),
                    ("type", oid::CHAR),
                    ("elemoid", oid::OID),
                    ("ord", oid::INT4),
                ];
                let types: [(&str, u32, &str); 25] = [
                    ("bool", 16, "b"),
                    ("bytea", 17, "b"),
                    ("char", 18, "b"),
                    ("name", 19, "b"),
                    ("int8", 20, "b"),
                    ("int2", 21, "b"),
                    ("int4", 23, "b"),
                    ("text", 25, "b"),
                    ("oid", 26, "b"),
                    ("json", 114, "b"),
                    ("xml", 142, "b"),
                    ("float4", 700, "b"),
                    ("float8", 701, "b"),
                    ("money", 790, "b"),
                    ("bpchar", 1042, "b"),
                    ("varchar", 1043, "b"),
                    ("date", 1082, "b"),
                    ("time", 1083, "b"),
                    ("timestamp", 1114, "b"),
                    ("timestamptz", 1184, "b"),
                    ("interval", 1186, "b"),
                    ("numeric", 1700, "b"),
                    ("uuid", 2950, "b"),
                    ("record", 2249, "p"),
                    ("void", 2278, "p"),
                ];
                let rows = types
                    .iter()
                    .map(|(name, id, kind)| {
                        ["pg_catalog", name, &id.to_string(), "0", "0", kind, "0", "0"]
                            .iter()
                            .map(|c| Some(c.to_string()))
                            .collect()
                    })
                    .collect();
                return table(&cols, rows);
            }
            if q.contains("information_schema.character_sets") {
                return table(
                    &[("character_set_name", oid::VARCHAR)],
                    vec![vec![Some("UTF8".into())]],
                );
            }
            if q.contains("information_schema.tables") {
                let rows = [("public", "sales", "BASE TABLE"), ("public", "v_sales", "VIEW")]
                    .iter()
                    .map(|(s, t, k)| vec![Some(s.to_string()), Some(t.to_string()), Some(k.to_string())])
                    .collect();
                return table(
                    &[
                        ("table_schema", oid::VARCHAR),
                        ("table_name", oid::VARCHAR),
                        ("table_type", oid::VARCHAR),
                    ],
                    rows,
                );
            }
            if q.contains("information_schema.columns") {
                let types = ["integer", "text", "numeric", "date", "boolean"];
                let rows = COLUMNS
                    .iter()
                    .zip(types)
                    .enumerate()
                    .map(|(i, (c, t))| {
                        vec![
                            Some(c.to_string()),
                            Some((i + 1).to_string()),
                            Some("YES".into()),
                            Some(t.to_string()),
                        ]
                    })
                    .collect();
                return table(
                    &[
                        ("column_name", oid::VARCHAR),
                        ("ordinal_position", oid::INT4),
                        ("is_nullable", oid::VARCHAR),
                        ("data_type", oid::VARCHAR),
                    ],
                    rows,
                );
            }
            if q.contains("load field definitions") {
                return table(
                    &[("oid", oid::OID), ("attname", oid::NAME), ("atttypid", oid::OID)],
                    Vec::new(),
                );
            }
            if q.contains("load enum fields") {
                return table(&[("oid", oid::OID), ("enumlabel", oid::NAME)], Vec::new());
            }
            if q.starts_with("select version()") || q.contains("version()") {
                return table(
                    &[("version", oid::TEXT)],
                    vec![vec![Some("PostgreSQL 16.0 (fake)".into())]],
                );
            }
            // any other select (keys, constraints): no rows, its columns named by its aliases
            let names = super::aliases(sql);
            let cols: Vec<(&str, u32)> = names.iter().map(|n| (n.as_str(), oid::VARCHAR)).collect();
            table(&cols, Vec::new())
        }

        pub fn start(o: &Opts, password: &str) -> Result<Started, String> {
            let mut script = Script::new(&o.user, password, Arc::new(answer));
            script.tls = !o.plain;
            script.vertica = o.kind == "vertica";
            let f = match &o.cert {
                Some((cert, key)) => {
                    let read =
                        |p: &std::path::Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
                    fake::start_with_cert(script, &read(cert)?, &read(key)?)
                }
                None => fake::start(script),
            }
            .map_err(|e| e.to_string())?;
            let port = f.port;
            let mut at = [0usize; 5];
            let poll = move || {
                let s = f.seen();
                let mut out = fresh("login", &s.logins, &mut at[0]);
                out.extend(fresh("auth", &s.auth, &mut at[1]));
                out.extend(fresh("query", &s.queries, &mut at[2]));
                out.extend(fresh("prepared", &s.prepared, &mut at[3]));
                out.extend(fresh("bound", &s.bound, &mut at[4]));
                out
            };
            Ok((port, Box::new(poll)))
        }
    }

    mod tds {
        use std::sync::Arc;

        use bicraft_sqlserver::fake::{self, Script, tok};

        use super::{COLUMNS, Opts, ROWS, fresh};

        type Started = (u16, Box<dyn FnMut() -> Vec<String> + Send>);

        fn answer(sql: &str) -> Option<Vec<u8>> {
            let q = sql.to_ascii_lowercase();
            if q.contains("@@version _version") {
                // the version, engine edition (3: an Enterprise server), not a SaaS database, UTF-8
                // collations available
                let mut t = tok::columns(&[
                    ("_VERSION", tok::NVARCHAR),
                    ("_EDITION", tok::NVARCHAR),
                    ("_IS_SAAS", tok::INT),
                    ("_UTF8_COLLATION", tok::INT),
                ]);
                t.extend_from_slice(&tok::row(&[
                    &tok::nvarchar(Some("Microsoft SQL Server 2022 (RTM) - 16.0.1000.6 (X64) (fake)")),
                    &tok::nvarchar(Some("3")),
                    &tok::int(Some(0)),
                    &tok::int(Some(1)),
                ]));
                return Some(t);
            }
            if q.contains("from [information_schema].[tables]") {
                let mut t = tok::columns(&[
                    ("TABLE_CATALOG", tok::NVARCHAR),
                    ("TABLE_SCHEMA", tok::NVARCHAR),
                    ("TABLE_NAME", tok::NVARCHAR),
                    ("TABLE_TYPE", tok::NVARCHAR),
                    ("CREATED_DATE", tok::DATETIME2),
                    ("MODIFIED_DATE", tok::DATETIME2),
                    ("DESCRIPTION", tok::NVARCHAR),
                ]);
                for (schema, name, kind) in [
                    ("dbo", "sales", "BASE TABLE"),
                    ("dbo", "v_sales", "VIEW"),
                    ("ops", "events", "BASE TABLE"),
                ] {
                    t.extend_from_slice(&tok::row(&[
                        &tok::nvarchar(Some("shop")),
                        &tok::nvarchar(Some(schema)),
                        &tok::nvarchar(Some(name)),
                        &tok::nvarchar(Some(kind)),
                        &[0],
                        &[0],
                        &tok::nvarchar(None),
                    ]));
                }
                return Some(t);
            }
            if q.contains("@@version") {
                let mut t = tok::columns(&[("", tok::NVARCHAR)]);
                t.extend_from_slice(&tok::row(&[&tok::nvarchar(Some(
                    "Microsoft SQL Server 2022 (fake)",
                ))]));
                return Some(t);
            }
            if q.contains("join sys.columns c") && q.contains("[column_name]") {
                let names = super::aliases(sql);
                // typed as the catalogue views type them: the position a bigint, nullability a
                // bit, the numeric facets integers, the rest text
                let ty = |n: &str| -> &'static [u8] {
                    match n {
                        "ORDINAL_POSITION" => tok::BIGINT,
                        "IS_NULLABLE" => tok::BIT,
                        "NUMERIC_PRECISION_RADIX"
                        | "NUMERIC_PRECISION"
                        | "NUMERIC_SCALE"
                        | "DATETIME_PRECISION"
                        | "CHARACTER_MAXIMUM_LENGTH"
                        | "IS_WRITABLE" => tok::INT,
                        _ => tok::NVARCHAR,
                    }
                };
                let cols: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), ty(n))).collect();
                let mut t = tok::columns(&cols);
                let types = [
                    ("int", None, Some(10), Some(0)),
                    ("nvarchar", Some(100), None, None),
                    ("decimal", None, Some(18), Some(2)),
                    ("date", None, None, None),
                    ("bit", None, None, None),
                ];
                for table in ["sales", "v_sales"] {
                    for (i, (col, (dt, len, prec, scale))) in COLUMNS.iter().zip(types).enumerate() {
                        let values: Vec<Vec<u8>> = names
                            .iter()
                            .map(|n| match n.as_str() {
                                "TABLE_SCHEMA" => tok::nvarchar(Some("dbo")),
                                "TABLE_NAME" => tok::nvarchar(Some(table)),
                                "COLUMN_NAME" => tok::nvarchar(Some(col)),
                                "ORDINAL_POSITION" => tok::bigint(i as i64 + 1),
                                "IS_NULLABLE" => tok::bit(true),
                                "DATA_TYPE" => tok::nvarchar(Some(dt)),
                                "NUMERIC_PRECISION_RADIX" => tok::int(prec.map(|_| 10)),
                                "NUMERIC_PRECISION" => tok::int(prec),
                                "NUMERIC_SCALE" => tok::int(scale),
                                "CHARACTER_MAXIMUM_LENGTH" => tok::int(len),
                                "IS_WRITABLE" => tok::int(Some(1)),
                                n if ty(n) == tok::INT => tok::int(None),
                                _ => tok::nvarchar(None),
                            })
                            .collect();
                        let refs: Vec<&[u8]> = values.iter().map(Vec::as_slice).collect();
                        t.extend_from_slice(&tok::row(&refs));
                    }
                }
                return Some(t);
            }
            if q.contains("from [dbo].[sales]") {
                let mut t = tok::columns(&[
                    (COLUMNS[0], tok::INT),
                    (COLUMNS[1], tok::NVARCHAR),
                    (COLUMNS[2], tok::DECIMAL),
                    (COLUMNS[3], tok::DATE),
                    (COLUMNS[4], tok::BIT),
                ]);
                for r in ROWS {
                    let [id, label, amount, day, ok] = r;
                    let cents = amount.replace('.', "").parse::<i64>().unwrap_or(0);
                    let mut ymd = day.split('-').map(|p| p.parse::<i64>().unwrap_or(1));
                    let (y, m, d) = (
                        ymd.next().unwrap_or(1),
                        ymd.next().unwrap_or(1),
                        ymd.next().unwrap_or(1),
                    );
                    // days since 0001-01-01: 719162 of them before 1970-01-01
                    let days = bicraft_locale::calendar::days_from_civil(y, m, d) + 719_162;
                    t.extend_from_slice(&tok::row(&[
                        &tok::int(id.parse().ok()),
                        &tok::nvarchar(Some(label)),
                        &tok::decimal(cents),
                        &tok::date(u32::try_from(days).unwrap_or(0)),
                        &tok::bit(ok == "true"),
                    ]));
                }
                return Some(t);
            }
            // any other select: no rows, its columns named by its list
            let names = super::aliases(sql);
            let cols: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), tok::NVARCHAR)).collect();
            Some(tok::columns(&cols))
        }

        pub fn start(o: &Opts, password: &str) -> Result<Started, String> {
            let mut script = Script::new(&o.user, password, Arc::new(answer));
            if o.plain {
                // a server that does not force encryption: TLS only when the client asks for it
                script.encryption = fake::ENCRYPT_OFF;
            }
            let f = fake::start(script).map_err(|e| e.to_string())?;
            let port = f.port;
            let mut at = [0usize; 3];
            let poll = move || {
                let s = f.seen();
                let mut out = fresh("login", &s.logins, &mut at[0]);
                out.extend(fresh("auth", &s.auth, &mut at[1]));
                out.extend(fresh("batch", &s.batches, &mut at[2]));
                out
            };
            Ok((port, Box::new(poll)))
        }
    }

    /// The catalogue's tables: (schema, table, kind), the kind `T` (table) or `V` (view).
    pub const TABLES: [(&str, &str, &str); 3] = [
        ("default", "sales", "T"),
        ("default", "v_sales", "V"),
        ("ops", "events", "T"),
    ];

    /// A catalogue listing's cell for a column named `col`, for the table `(schema, name, kind)`:
    /// the schema for a column naming a schema, owner or creator, the kind for a type, the table
    /// name for another name, else nothing. `kind_words` gives the kind as `TABLE`/`VIEW`.
    pub fn catalogue_cell(
        col: &str,
        (schema, name, kind): (&str, &str, &str),
        kind_words: bool,
    ) -> Option<String> {
        let c = col.to_ascii_uppercase();
        if c.contains("SCHEM") || c.contains("OWNER") || c.contains("CREATOR") {
            Some(schema.to_string())
        } else if c.contains("TYPE") {
            Some(match (kind, kind_words) {
                ("V", true) => "VIEW".into(),
                (_, true) => "TABLE".into(),
                (k, false) => k.into(),
            })
        } else if c.contains("NAME") {
            Some(name.to_string())
        } else {
            None
        }
    }

    mod db2 {
        use std::sync::Arc;

        use bicraft_db2::fake::{self, Col, Reply, Script};
        use bicraft_db2::types::sqltype;

        use super::{COLUMNS, Opts, ROWS, TABLES, aliases, catalogue_cell, fresh};

        type Started = (u16, Box<dyn FnMut() -> Vec<String> + Send>);

        /// Names as the server keeps them: Db2 folds them to upper case, Informix to lower case.
        fn case(informix: bool, t: &str) -> String {
            if informix {
                t.to_ascii_lowercase()
            } else {
                t.to_ascii_uppercase()
            }
        }

        fn cols(informix: bool) -> Vec<Col> {
            let n = |i: usize| case(informix, COLUMNS.get(i).copied().unwrap_or_default());
            vec![
                Col::new(&n(0), sqltype::INTEGER),
                Col::new(&n(1), sqltype::VARCHAR),
                Col::decimal(&n(2), 18, 2),
                Col::new(&n(3), sqltype::DATE),
                Col::new(&n(4), sqltype::BOOLEAN),
            ]
        }

        fn answer(informix: bool, sql: &str) -> Reply {
            let upper = sql.to_ascii_uppercase();
            let table = |c: &[Col], rows: Vec<Vec<Option<String>>>| Reply::Rows {
                columns: c.to_vec(),
                rows,
            };
            let names = aliases(sql);
            let text_cols = |names: &[String]| -> Vec<Col> {
                names
                    .iter()
                    .map(|n| Col::new(n, sqltype::VARCHAR).length(128))
                    .collect()
            };
            if upper.contains("TABLES") && !upper.contains("SALES") {
                let rows = TABLES
                    .iter()
                    .map(|(s, t, k)| {
                        let schema = if *s == "default" { "BICRAFT" } else { s };
                        let item = (case(informix, schema), case(informix, t), k.to_string());
                        names
                            .iter()
                            .map(|n| catalogue_cell(n, (&item.0, &item.1, &item.2), true))
                            .collect()
                    })
                    .collect();
                return table(&text_cols(&names), rows);
            }
            if upper.contains("SALES") && !upper.contains("COLUMNS") {
                let all = cols(informix);
                let named: Vec<usize> = names
                    .iter()
                    .filter_map(|a| {
                        COLUMNS
                            .iter()
                            .position(|c| c.eq_ignore_ascii_case(a.trim_matches('"')))
                    })
                    .collect();
                let picked: Vec<usize> = if named.is_empty() {
                    (0..COLUMNS.len()).collect()
                } else {
                    named
                };
                return Reply::Rows {
                    columns: picked.iter().filter_map(|i| all.get(*i).cloned()).collect(),
                    rows: ROWS
                        .iter()
                        .map(|r| picked.iter().map(|i| r.get(*i).map(|v| v.to_string())).collect())
                        .collect(),
                };
            }
            // any other statement: no rows, its columns named by its list
            table(&text_cols(&names), Vec::new())
        }

        pub fn start(o: &Opts, password: &str) -> Result<Started, String> {
            let informix = o.kind == "informix";
            let reply = Arc::new(move |sql: &str| answer(informix, sql));
            let mut script = if informix {
                // Desktop's Informix client sends the database name in upper case
                Script::informix(&o.user, password, "SHOP", reply)
            } else {
                Script::new(&o.user, password, "shop", reply)
            };
            script.tls = !o.plain;
            if let Some(level) = o.sqlam {
                script.sqlam = level;
            }
            let f = fake::start(script).map_err(|e| e.to_string())?;
            let port = f.port;
            let mut at = [0usize; 4];
            let poll = move || {
                let s = f.seen();
                let mut out = fresh("login", &s.logins, &mut at[0]);
                out.extend(fresh("auth", &s.auth, &mut at[1]));
                out.extend(fresh("query", &s.queries, &mut at[2]));
                let codes: Vec<String> = s.unsupported.iter().map(|c| format!("{c:04X}")).collect();
                out.extend(fresh("not supported", &codes, &mut at[3]));
                out
            };
            Ok((port, Box::new(poll)))
        }
    }

    mod mysql {
        use std::sync::Arc;

        use bicraft_mysql::fake::{self, Col, Reply, Script};
        use bicraft_mysql::types::field;

        use super::{COLUMNS, Opts, ROWS, TABLES, aliases, catalogue_cell, fresh};

        type Started = (u16, Box<dyn FnMut() -> Vec<String> + Send>);

        fn answer(sql: &str) -> Reply {
            let lower = sql.to_ascii_lowercase();
            let names = aliases(sql);
            let text_cols: Vec<Col> = names.iter().map(|n| Col::new(n, field::VAR_STRING)).collect();
            if lower.starts_with("set") || lower.starts_with("use") {
                return Reply::Ok;
            }
            if lower.contains("information_schema.tables") {
                let rows: Vec<Vec<Option<Vec<u8>>>> = TABLES
                    .iter()
                    .map(|(s, t, k)| {
                        let schema = if *s == "default" { "shop" } else { s };
                        names
                            .iter()
                            .map(|n| catalogue_cell(n, (schema, t, k), true).map(String::into_bytes))
                            .collect()
                    })
                    .collect();
                return Reply::Rows {
                    columns: text_cols,
                    rows,
                };
            }
            if lower.contains("sales") && !lower.contains("information_schema") {
                let cols = [
                    Col::new(COLUMNS[0], field::LONG),
                    Col::new(COLUMNS[1], field::VAR_STRING),
                    Col::new(COLUMNS[2], field::NEWDECIMAL),
                    Col::new(COLUMNS[3], field::DATE),
                    Col::new(COLUMNS[4], field::TINY),
                ];
                let rows: Vec<Vec<Option<&str>>> = ROWS
                    .iter()
                    .map(|r| {
                        r.iter()
                            .map(|c| match *c {
                                "true" => Some("1"),
                                "false" => Some("0"),
                                c => Some(c),
                            })
                            .collect()
                    })
                    .collect();
                let rows: Vec<&[Option<&str>]> = rows.iter().map(Vec::as_slice).collect();
                return Reply::rows(&cols, &rows);
            }
            Reply::Rows {
                columns: text_cols,
                rows: Vec::new(),
            }
        }

        pub fn start(o: &Opts, password: &str) -> Result<Started, String> {
            let mut script = Script::new(&o.user, password, Arc::new(answer));
            script.tls = !o.plain;
            let f = fake::start(script).map_err(|e| e.to_string())?;
            let port = f.port;
            let mut at = [0usize; 3];
            let poll = move || {
                let s = f.seen();
                let mut out = fresh("login", &s.logins, &mut at[0]);
                out.extend(fresh("auth", &s.auth, &mut at[1]));
                out.extend(fresh("query", &s.queries, &mut at[2]));
                out
            };
            Ok((port, Box::new(poll)))
        }
    }

    mod trino {
        use std::sync::Arc;

        use bicraft_trino::fake::{self, Reply, Script};
        use serde_json::{Value, json};

        use super::{COLUMNS, Opts, ROWS, TABLES, aliases, catalogue_cell, fresh};

        type Started = (u16, Box<dyn FnMut() -> Vec<String> + Send>);

        fn answer(sql: &str) -> Reply {
            let lower = sql.to_ascii_lowercase();
            let names = aliases(sql);
            let varchar: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "varchar")).collect();
            if lower.contains("show catalogs") || lower.contains("system.metadata.catalogs") {
                return Reply::rows(&[("Catalog", "varchar")], &[vec![json!("shop")]]);
            }
            if lower.contains("show schemas") || lower.contains("information_schema.schemata") {
                let rows: Vec<Vec<Value>> = ["default", "ops", "information_schema"]
                    .iter()
                    .map(|s| vec![json!(s)])
                    .collect();
                return Reply::rows(&[("Schema", "varchar")], &rows);
            }
            if lower.contains("information_schema.tables") || lower.contains("show tables") {
                let rows: Vec<Vec<Value>> = TABLES
                    .iter()
                    .map(|item| {
                        names
                            .iter()
                            .map(|n| match n.to_ascii_lowercase().as_str() {
                                "table_catalog" => json!("shop"),
                                _ => catalogue_cell(n, *item, true).map_or(Value::Null, Value::from),
                            })
                            .collect()
                    })
                    .collect();
                return Reply::rows(&varchar, &rows);
            }
            if lower.contains("sales") && !lower.contains("information_schema") {
                let types = ["integer", "varchar", "decimal(18,2)", "date", "boolean"];
                let cols: Vec<(&str, &str)> = COLUMNS.iter().copied().zip(types).collect();
                let rows: Vec<Vec<Value>> = ROWS
                    .iter()
                    .map(|r| {
                        let [id, label, amount, day, ok] = *r;
                        vec![
                            json!(id.parse::<i64>().unwrap_or(0)),
                            json!(label),
                            json!(amount),
                            json!(day),
                            json!(ok == "true"),
                        ]
                    })
                    .collect();
                return Reply::rows(&cols, &rows);
            }
            Reply::rows(&varchar, &[])
        }

        pub fn start(o: &Opts, password: &str) -> Result<Started, String> {
            let f =
                fake::start(Script::new(&o.user, password, Arc::new(answer))).map_err(|e| e.to_string())?;
            let port = f.port();
            let mut at = [0usize; 2];
            let poll = move || {
                let s = f.seen();
                let mut out = fresh("request", &s.requests, &mut at[0]);
                out.extend(fresh("query", &s.queries, &mut at[1]));
                out
            };
            Ok((port, Box::new(poll)))
        }
    }

    mod hive {
        use std::sync::Arc;

        use bicraft_hive::fake::{self, Col, Mode, Reply, Script};
        use bicraft_hive::types::id;

        use super::{COLUMNS, Opts, ROWS, aliases, fresh};

        type Started = (u16, Box<dyn FnMut() -> Vec<String> + Send>);

        /// The catalogue's columns as the fake describes them.
        fn cols() -> Vec<Col> {
            vec![
                Col::new("id", id::INT),
                Col::new("label", id::STRING),
                Col::decimal("amount", 18, 2),
                Col::new("day", id::DATE),
                Col::new("ok", id::BOOLEAN),
            ]
        }

        fn answer(sql: &str) -> Reply {
            let lower = sql.trim_start().to_ascii_lowercase();
            if lower.starts_with("set") {
                return Reply::rows(&[Col::new("set", id::STRING)], &[]);
            }
            if lower.starts_with("describe") && lower.contains("sales") {
                // a column per row: name, type, comment
                let s = |n: &str| Col::new(n, id::STRING);
                let types = ["int", "string", "decimal(18,2)", "date", "boolean"];
                let rows: Vec<Vec<Option<&str>>> = COLUMNS
                    .iter()
                    .zip(types)
                    .map(|(c, t)| vec![Some(*c), Some(t), Some("")])
                    .collect();
                let rows: Vec<&[Option<&str>]> = rows.iter().map(Vec::as_slice).collect();
                return Reply::rows(&[s("col_name"), s("data_type"), s("comment")], &rows);
            }
            if !(lower.starts_with("select") && lower.contains("sales")) {
                return Reply::error(10001, "42S02", "Table not found");
            }
            // the columns the select names, in its order (all of them for `*`)
            let named: Vec<usize> = aliases(sql)
                .iter()
                .filter_map(|a| COLUMNS.iter().position(|c| c.eq_ignore_ascii_case(a)))
                .collect();
            let picked: Vec<usize> = if named.is_empty() {
                (0..COLUMNS.len()).collect()
            } else {
                named
            };
            let all = cols();
            Reply::Rows {
                columns: picked.iter().filter_map(|i| all.get(*i).cloned()).collect(),
                rows: ROWS
                    .iter()
                    .map(|r| picked.iter().map(|i| r.get(*i).map(|v| v.to_string())).collect())
                    .collect(),
            }
        }

        pub fn start(o: &Opts, password: &str) -> Result<Started, String> {
            let mode = if o.kind.ends_with("-http") {
                Mode::Http
            } else {
                Mode::Sasl
            };
            let mut script = Script::new(mode, &o.user, password, Arc::new(answer))
                .tables(&[
                    ("default", "sales", "TABLE"),
                    ("default", "v_sales", "VIEW"),
                    ("ops", "events", "TABLE"),
                ])
                .columns("default", "sales", &cols())
                .columns("default", "v_sales", &cols())
                .columns("ops", "events", &cols());
            script.tls = !o.plain;
            script.dbms = match o.kind.as_str() {
                "impala" => ("Impala".into(), "4.4.0".into()),
                k if k.starts_with("spark") => ("Spark SQL".into(), "3.5.0".into()),
                _ => script.dbms,
            };
            let f = fake::start(script).map_err(|e| e.to_string())?;
            let port = f.port;
            let mut at = [0usize; 5];
            let poll = move || {
                let s = f.seen();
                let mut out = fresh("login", &s.logins, &mut at[0]);
                out.extend(fresh("user", &s.users, &mut at[1]));
                out.extend(fresh("statement", &s.statements, &mut at[2]));
                out.extend(fresh("tables", &s.table_patterns, &mut at[3]));
                out.extend(fresh("call", &s.calls, &mut at[4]));
                out
            };
            Ok((port, Box::new(poll)))
        }
    }
}
