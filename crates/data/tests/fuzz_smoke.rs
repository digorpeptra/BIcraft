//! Fuzz smoke test: mutated Power Query (M) text, parsed and evaluated together with no file
//! access and no connector, must give `Err` or a table, never a panic, a hang, a stack overflow
//! or an unbounded allocation. Mirrors the `m_evaluate` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
#[path = "../../../testsupport/workbook_files.rs"]
#[allow(dead_code)]
mod workbook_files;

use bicraft_data::m::{load_m, load_m_with};
use bicraft_data::{Error, Limits, SourceOptions, arrow, store};

/// The default limits with smaller work and time caps, so that one input stays well within the
/// sweep's budget in a debug build: a loop that would run 500 million steps or two minutes under
/// the defaults stops at the same cap, sooner.
fn limits() -> Limits {
    Limits {
        max_steps: 2_000_000,
        max_millis: 1_000,
        ..Limits::default()
    }
}

/// The evaluator over one input (shared logic with the fuzz target): the text as a query, then as
/// the one cell of a table, which forces a value the query would leave unread.
fn exercise(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let limits = limits();
    for expr in [text.to_string(), format!("#table({{\"A\"}}, {{{{{text}}}}})")] {
        // `load_m` runs the evaluation on its own thread and turns a panic there into this
        // error, so it must never come back.
        if let Err(Error::LimitExceeded(m)) = load_m(&expr, &limits)
            && m == "M evaluation aborted"
        {
            panic!("the M evaluator panicked on {expr:?}");
        }
    }
}

const SEEDS: &[&str] = &[
    "let\n    Source = #table(type table [ProduitID = Int64.Type, Produit = text], {{1, \"V\u{e9}lo\"}, {2, \"Casque\"}, {3, \"Gourde\"}})\nin\n    Source",
    "let\r\n    Source = #table(type table [Date = date, ProduitID = Int64.Type, Montant = number], {{#date(2026,1,5), 1, 450}, {#date(2026,1,7), 2, 60}, {#date(2026,2,3), 1, 520}})\r\nin\r\n    Source",
    "Table.FromRecords({[CustomerID = 1, Name = \"Bob\", Revenue = 200], [CustomerID = 2, Name = \"Jim\", Revenue = 100]})",
    "Table.FromRows(List.Transform(Table.ToRows(Table.FromRecords({[a=1,b=2],[a=3]}, {\"a\",\"b\"}, MissingField.UseNull)), each {Text.Combine(List.Transform(_, each Text.From(_) ?? \"null\"), \",\")}), {\"R\"})",
    "Text.Combine(List.Generate(() => 1, each _ < 20, each _ * 3, each Text.From(_)), \",\")",
    "List.Count(List.Generate(() => 0, each true, each _ + 1))",
    "let f = (n) => if n <= 1 then 1 else n * @f(n - 1) in f(10)",
    "let f = (n) => if n = 0 then 0 else 1 + @f(n - 1) in f(1000000)",
    "let a = b, b = a in a",
    "let Source = Json.Document(\"[{\\\"name\\\":\\\"a\\\",\\\"age\\\":3,\\\"tags\\\":[1,2,{\\\"x\\\":null}]},{\\\"name\\\":\\\"b\\\",\\\"age\\\":1.5e3}]\"), T = Table.FromList(Source, Splitter.SplitByNothing(), null, null, ExtraValues.Error), E = Table.ExpandRecordColumn(T, \"Column1\", {\"name\", \"age\"}, {\"name\", \"age\"}), Typed = Table.TransformColumnTypes(E, {{\"name\", type text}, {\"age\", Int64.Type}}) in Typed",
    "Text.From(Json.Document(\"[123456789012345678]\"){0})",
    "Text.Combine({Text.Insert(\"abc\", 1, \"X\"), Text.Remove(\"a-b_c\", {\"-\",\"_\"}), Text.Select(\"a1b2c3\", {\"1\",\"2\"}), Text.Proper(\"ABC123def ghi-JKL\"), Text.PadStart(\"7\", 3, \"0\"), Text.Middle(\"abcdef\", 2, 3), Text.Replace(\"aaa\", \"a\", \"bb\"), Text.Upper(Text.Trim(\" x \"))}, \"|\")",
    "Text.Combine(Splitter.SplitTextByDelimiter(\",\", QuoteStyle.Csv)(\"a,\"\"b,c\"\",d\"), \"|\")",
    "try Number.FromText(\"x\") otherwise -1",
    "try error [Reason = \"Custom.Error\", Message = \"boom\"] otherwise 0",
    "let r = try 1/0 in if r[HasError] then r[Error][Message] else r[Value]",
    "Table.AddColumn(#table({\"A\"}, {{1}, {2}, {null}}), \"B\", each [A] * 2 ?? 0, type number)",
    "Table.SelectRows(Table.Sort(#table({\"A\",\"B\"}, {{3,\"x\"},{1,\"y\"},{2,\"z\"}}), {{\"A\", Order.Descending}}), each [A] > 1 and Text.StartsWith([B], \"x\"))",
    "Table.Group(#table({\"K\",\"V\"}, {{\"a\",1},{\"b\",2},{\"a\",3}}), {\"K\"}, {{\"S\", each List.Sum([V]), type number}, {\"N\", each Table.RowCount(_), Int64.Type}})",
    "Table.ExpandTableColumn(Table.NestedJoin(#table({\"K\"},{{1},{2}}), {\"K\"}, #table({\"K\",\"V\"},{{1,\"x\"}}), {\"K\"}, \"J\", JoinKind.LeftOuter), \"J\", {\"V\"})",
    "List.Accumulate({1..100}, 0, (s, x) => s + x)",
    "Table.TransformColumnTypes(#table({\"A\"}, {{\"1\"}, {\"x\"}, {\"2026-01-05\"}}), {{\"A\", Int64.Type}})",
    "Table.PromoteHeaders(Csv.Document(\"a,b\\n1,2\\n3,4\", [Delimiter = \",\", Encoding = 65001]))",
    "Csv.Document(\"a;b,c\"\"d\n1  2\", [Delimiter = {\",\", \";\"}, CsvStyle = CsvStyle.QuoteAlways, ExtraValues = ExtraValues.List, Columns = 2])",
    "Table.TransformColumnTypes(Csv.Document(\"13/08/2025 15:43 -03:00 é\n2\", 2, {0, 23}), {{\"Column1\", type datetimezone}})",
    "Table.AddColumn(Csv.Document(\"é a  1\nb\", null, \"\"), \"P\", each Text.PositionOf([Column1], \"a\", 2, (x, y) => x = y))",
    "#datetime(9999,12,31,23,59,59) + #duration(1000000000,0,0,0)",
    "Date.AddDays(#date(9999,12,31), 9007199254740991)",
    "Text.Length(Text.Repeat(\"x\", 1000000000))",
    "Binary.Length(Binary.Decompress(Binary.FromText(\"i45WMtQxVdJRMjDVNzDUNzIwMgNySopKU5VidaKVdI10jECyxob6hkYgWRAnLTGnGCJtaGBgABQA6dI1MNI1MAZyQoJCXcGSBjqGYOVAU2HmuiF0HlpgZGwCttkQaLM5SIUJ3OZYAA==\", BinaryEncoding.Base64), Compression.Deflate))",
    "Xml.Tables(\"<a><b>1</b><b>2</b></a>\")",
    "Record.ToTable([a = 1, b = error \"x\", c = {1, 2}, d = [e = #time(1,2,3)]])",
    "let t = type table [A = number, B = nullable text] meta [Documentation.Name = \"x\"] in Value.ReplaceType(#table({\"A\",\"B\"}, {{1, \"a\"}}), t)",
    "Web.Contents(\"https://example.com\")",
    "File.Contents(\"C:\\\\x.csv\")",
];

#[test]
fn m_evaluate() {
    let seeds: Vec<Vec<u8>> = SEEDS.iter().map(|s| s.as_bytes().to_vec()).collect();
    // The seeds evaluate as their tests expect: a table, or the error of a cap or a refused
    // source, never a panic.
    let limits = limits();
    assert!(load_m(SEEDS[0], &limits).is_ok());
    assert!(matches!(load_m(SEEDS[7], &limits), Err(Error::LimitExceeded(_))));
    assert!(matches!(
        load_m(SEEDS[SEEDS.len() - 2], &limits),
        Err(Error::ExternalSource(_))
    ));
    let dict: &[&[u8]] = &[
        b"let ",
        b" in ",
        b"each ",
        b"_",
        b" => ",
        b"@f(",
        b"try ",
        b" otherwise ",
        b"error ",
        b"if true then ",
        b" else ",
        b"#table({\"A\"}, {{",
        b"{1..1000000}",
        b"List.Generate(() => 0, each true, each _ + 1)",
        b"Table.Repeat(",
        b"Text.Repeat(\"ab\", 100000)",
        b"List.Numbers(1, 100000)",
        b"Json.Document(\"",
        b"[[[[[[[[",
        b"((((((((",
        b"{{{{{{{{",
        b"type table [",
        b" meta [",
        b"#date(",
        b"#duration(",
        b"9007199254740991",
        b"-1e308",
        b"Number.Round(",
        b"Text.Middle(",
        b"Table.Pivot(",
        b"Table.Unpivot(",
        b"Splitter.SplitTextByPositions({",
        b"\\u0000",
        b"#(lf)",
        b"#\"",
    ];
    smoke::run("m_evaluate", &seeds, dict, 3000, exercise);
}

/// The ODBC connection-string parser and driver map over one input: `Ok` or `Err`, never a panic.
fn odbc_exercise(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok(pairs) = bicraft_data::m::odbc_drivers::parse(&text) {
        assert!(pairs.len() <= bicraft_data::m::odbc_drivers::MAX_ATTRIBUTES);
        let _ = bicraft_data::m::odbc_drivers::reach(&pairs);
    }
    let _ = bicraft_data::m::odbc_drivers::target_of(&text);
}

#[test]
fn odbc_connection_string() {
    let seeds: Vec<Vec<u8>> = [
        "Driver={ODBC Driver 18 for SQL Server};Server=tcp:db,1433;Database={a;b=c}}d};Encrypt=yes",
        "DRIVER={MySQL ODBC 8.0 Unicode Driver};SERVER=my;PORT=3306;DATABASE=shop;SSLMODE=REQUIRED",
        "driver={PostgreSQL Unicode(x64)};servername=pg;port=5432;database=sales;uid=u;pwd={x;y}",
        "dsn=Shop;driver={SQL Server}",
        "driver={SQLite3 ODBC Driver};database=C:\\data\\shop.db",
        "Driver={MariaDB ODBC 3.1 Driver};Server=m;Port=3307;DB=shop;ForceTLS=1",
        "Driver={Snowflake ODBC};Server=a.snowflakecomputing.com;Warehouse=W;Database=D;Schema=S;Role=R",
        "Driver={ClickHouse ODBC Driver (Unicode)};Host=ch;Port=8443;Database=shop;SSLMode=require",
        "Driver={Simba Spark ODBC Driver};Host=h.cloud.databricks.com;HTTPPath=/p;SSL=1;Catalog=c;Schema=s",
        "DRIVER={IBM DB2 ODBC DRIVER};Hostname=h;Port=50001;Database=SAMPLE;Security=SSL",
        "Driver={Cloudera ODBC Driver for Impala};Host=i;Port=21050;AuthMech=3;SSL=1",
        "Driver={Cloudera ODBC Driver for Apache Hive};Host=h;Schema=s;ThriftTransport=2;HTTPPath=cliservice",
        "DRIVER={IBM INFORMIX ODBC DRIVER};HOST=i;SERVICE=9089;SERVER=ol;DATABASE=stores",
        "DRIVER={Exasol Driver};EXAHOST=exa1..3/0a1b:8563;SSLCertificate=SSL_VERIFY_SERVER",
        "Driver=Vertica;Servername=v;Port=5433;Database=d;SSLMode=require",
        "driver={HDBODBC};serverNode={h1:30015,h2:30015};encrypt=TRUE",
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect();
    for s in &seeds {
        assert!(bicraft_data::m::odbc_drivers::parse(&String::from_utf8_lossy(s)).is_ok());
    }
    let dict: &[&[u8]] = &[
        b";",
        b"=",
        b"{",
        b"}",
        b"}}",
        b"driver=",
        b"dsn=",
        b"pwd=",
        b"port=",
        b" ",
        b"host=",
        b"database=",
        b"schema=",
        b"catalog=",
        b"httppath=",
        b"thrifttransport=2",
        b"exahost=",
        b"servernode=",
        b"service=",
        b"authmech=",
        b"..",
    ];
    smoke::run("odbc_connection_string", &seeds, dict, 3000, odbc_exercise);
}

/// The local SQL engine (SQLite and DuckDB views, `Odbc.Query`) over one statement: parsed in
/// both dialects and run over its built-in tables, rows or an error, never a panic.
fn local_sql_exercise(data: &[u8]) {
    bicraft_data::m::local_sql::fuzz::exercise(&String::from_utf8_lossy(data));
}

/// The seeds of the local SQL engine, shared with the cargo-fuzz target `local_sql`.
const LOCAL_SQL_SEEDS: &[&str] = &[
    "SELECT * FROM t",
    "SELECT DISTINCT t.*, b AS x FROM t WHERE a > 1 AND b LIKE 'A%' ORDER BY 1 DESC NULLS FIRST",
    "SELECT a, count(*) AS n, sum(c) AS s, avg(d) AS m, min(b), max(e) FROM t GROUP BY a HAVING count(*) > 0",
    "SELECT t.a, u.b FROM t LEFT JOIN u ON u.a = t.a INNER JOIN v ON v.a = t.a",
    "SELECT a FROM t UNION ALL SELECT a FROM u ORDER BY a LIMIT 2 OFFSET 1",
    "SELECT a + 1, a * 2 - 3 / 4 % 5, a // 2, -a, b || 'x' || a FROM t",
    "SELECT CASE WHEN a > 1 THEN 'y' WHEN a IS NULL THEN NULL ELSE 'n' END AS k, CASE b WHEN 'Ann' THEN 1 END FROM t",
    "SELECT CAST(a AS TEXT), CAST(b AS INTEGER), CAST(c AS DECIMAL(9,2)), d::DOUBLE, CAST(e AS VARCHAR) FROM t",
    "SELECT lower(b), upper(b), length(b), substr(b, 2, -1), abs(c), round(d, 1), coalesce(b, 'z'), ifnull(a, 0), nullif(a, 1) FROM t",
    "SELECT a FROM t WHERE a IN (1, 2, NULL) OR a NOT BETWEEN 0 AND 9 OR b ILIKE '_o%' OR NOT (c IS NOT NULL)",
    "SELECT * FROM w",
    "SELECT * FROM loop",
    "SELECT * FROM bad",
    "SELECT 9223372036854775807 + 1, 1 / 0, 7 % 0, 0.1 + 0.2, 1e308 * 10",
    "SELECT [a], `b`, \"c\" FROM main.t AS x",
    "CREATE VIEW s.v (x, y) AS SELECT a, b FROM t",
    "WITH x AS (SELECT 1) SELECT * FROM x",
    "SELECT ((((a)))) FROM t WHERE (a = '1') = TRUE",
    "SELECT a, (SELECT max(c) FROM u WHERE u.a = t.a) AS m FROM t WHERE a IN (SELECT a FROM u) AND NOT EXISTS (SELECT 1 FROM v WHERE v.a = t.a)",
    "SELECT x.a, x.n FROM (SELECT a, count(*) AS n FROM t GROUP BY a) AS x JOIN (SELECT a FROM u) y ON y.a = x.a",
    "WITH p AS (SELECT a, b FROM t), q (k) AS MATERIALIZED (SELECT a FROM p WHERE a > (SELECT min(a) FROM u)) SELECT * FROM q",
    "SELECT a, row_number() OVER (PARTITION BY b ORDER BY a DESC NULLS LAST), rank() OVER (ORDER BY c), ntile(3) OVER (), lag(b, 1, 'z') OVER (ORDER BY a), sum(a) OVER (ORDER BY a ROWS BETWEEN 2 PRECEDING AND 1 FOLLOWING), last_value(d) OVER (ORDER BY a RANGE BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING) FROM t",
    "WITH RECURSIVE r AS (SELECT 1 AS n UNION ALL SELECT n + 1 FROM r) SELECT * FROM r",
    "WITH RECURSIVE r(n, m) AS (SELECT a, b FROM t UNION SELECT t.a + 1, r.m FROM r JOIN t ON t.a = r.n WHERE n < 9 LIMIT 3, 40) SELECT n, m FROM r ORDER BY n",
    "SELECT EXTRACT(year FROM e), date_part('isoyear', e), date_diff('week', e, DATE '2024-01-01'), last_day(e), dayname(e), make_date(a, 2, 30), median(c), total(a), left(b, -2), right(b, 9), split_part(b, '', -1), contains(b, 'n'), b LIKE 'A!%' ESCAPE '!' FROM t",
    "SELECT julianday(b, '+1 day'), unixepoch('2024-02-29'), printf('%-08.3f|%+,d|%5.1s|%x|%%', d, a, b, c), total(a) FROM t LIMIT 1, 2",
    "SELECT \"select\" + 1, -0, -.5, -0.0, 00012, 1e3, 5., - -1, +a, NOT a, a > 1 AND b = 'x' AND c < 2 OR a <> 3, TRUE, b NOT ILIKE 'a', a NOT BETWEEN 1 AND 2, CAST(a AS INT1), CAST(d AS NUMERIC(5)), CASE a WHEN 1 THEN 'i''s' END, count(*) OVER () FROM t",
    "SELECT trim(b), ltrim(b, 'A'), rtrim(b, NULL), replace(b, 'o', 'oo'), instr(b, 'o'), strpos(b, ''), concat(a, b, d, e), sign(c), floor(d), ceil(c), ceiling(a), greatest(a, 1, 300), least(d, 2), max(a, b), min(1, 1.0), typeof(b) FROM t",
    "SELECT date('2024-01-31', '+1 month', 'start of month', 'weekday 0', '-3 days'), time(a, 'unixepoch'), datetime(b, '+9999999999 years'), strftime('%Y %m %d %H %M %S %f %j %w %u %W %U %e %k %l %I %p %P %F %R %T %s %%', '2024-02-29 23:59:59.999'), date_trunc('week', e), year(e), month(e), day(e), strftime(e, '%a %A %b %B %-d %-m %y %-j %g %f %Q') FROM t",
    "SELECT e + INTERVAL 1 MONTH, e - INTERVAL '1 year -3 days 90 minutes', INTERVAL (a) DAY + e, e + INTERVAL 2147483647 YEARS, e + INTERVAL 'x' HOUR, e - e, e + INTERVAL 1 MILLENNIUM - INTERVAL 1 MICROSECOND, INTERVAL '1 day', greatest(a, NULL, 1) FROM t",
    "SELECT a FROM t UNION SELECT a FROM u INTERSECT ALL SELECT 1 EXCEPT (SELECT 2 UNION ALL SELECT a FROM both) ORDER BY ALL DESC NULLS LAST",
    "SELECT * EXCLUDE (b), row_number() OVER (ORDER BY a) AS rn FROM t JOIN u USING (a, b) QUALIFY rn < 3 AND count(*) FILTER (a > 0) OVER () > 0",
    "SELECT count(DISTINCT b COLLATE NOCASE), group_concat(b, '-' ORDER BY a DESC, b) FILTER (WHERE a IS NOT NULL), string_agg(DISTINCT b), min(b COLLATE RTRIM) FROM t GROUP BY b COLLATE NOCASE HAVING b = 'ANN' ORDER BY b COLLATE BINARY",
    "SELECT e - TIMESTAMP '2024-01-31 10:00:00', -(INTERVAL '1 day 02:30:00.5') * 3, INTERVAL (c) SECOND + INTERVAL '-9999999999 hours', DATE '2024-02-29' - a, (INTERVAL (c) MONTH)::VARCHAR, TIME '10:00' FROM t WHERE e - e < INTERVAL '30 days'",
];

#[test]
fn local_sql_statement() {
    let seeds: Vec<Vec<u8>> = LOCAL_SQL_SEEDS.iter().map(|s| s.as_bytes().to_vec()).collect();
    let dict: &[&[u8]] = &[
        b"SELECT ",
        b" FROM ",
        b" WHERE ",
        b" GROUP BY ",
        b" HAVING ",
        b" ORDER BY ",
        b" LIMIT ",
        b" UNION ALL ",
        b" UNION ",
        b" INTERSECT ",
        b" EXCEPT ",
        b" COLLATE NOCASE",
        b" FILTER (WHERE ",
        b" QUALIFY ",
        b" EXCLUDE ",
        b" USING (a)",
        b"group_concat(",
        b"TIMESTAMP '2024-01-31'",
        b" JOIN ",
        b" LEFT JOIN ",
        b" ON ",
        b" AND ",
        b" OR ",
        b" NOT ",
        b" IS NULL",
        b" IN (",
        b" BETWEEN ",
        b" LIKE ",
        b"CASE WHEN ",
        b" THEN ",
        b" END",
        b"CAST(",
        b"INTERVAL ",
        b" AS ",
        b"::",
        b"//",
        b"||",
        b"(",
        b")",
        b",",
        b"'",
        b"\"",
        b"count(*)",
        b"sum(",
        b"DISTINCT ",
        b" NULLS LAST",
        b"(SELECT ",
        b" EXISTS ",
        b"WITH ",
        b" OVER (",
        b"PARTITION BY ",
        b" ROWS BETWEEN ",
        b" PRECEDING",
        b" FOLLOWING",
        b"row_number()",
        b"win",
        b"trim(",
        b"replace(",
        b"concat(",
        b"greatest(",
        b"date(",
        b"strftime(",
        b"date_trunc(",
        b"'%Y-%m-%d'",
        b"'+1 month'",
        b"'unixepoch'",
        b"9223372036854775807",
        b"-",
        b"t",
        b"u",
        b"v",
        b"w",
        b"loop",
    ];
    smoke::run("local_sql", &seeds, dict, 3000, local_sql_exercise);
}

/// The seeds of `xls_read`, `xlsb_read` and `ods_read`: small random workbooks.
fn workbooks(write: impl Fn(&workbook_files::Book) -> Vec<u8>) -> Vec<Vec<u8>> {
    let mut rng = smoke::Rng::new(583);
    (0..6)
        .map(|i| write(&workbook_files::random(|| rng.next() >> 8, i % 2 == 0)))
        .collect()
}

/// Excel 97-2003 workbooks: whole compound files, and their records bare, which mutations of the
/// container cannot hide.
#[test]
fn xls_read() {
    use workbook_files::Xls;
    let v8 = Xls {
        page: None,
        record: 60,
    };
    let v5 = Xls {
        page: Some((1252, encoding_rs::WINDOWS_1252)),
        record: 8224,
    };
    let seeds = [
        workbooks(|b| v8.write(b)),
        workbooks(|b| v8.stream(b)),
        workbooks(|b| v5.stream(b)),
    ];
    let dict: &[&[u8]] = &[
        b"\x09\x08\x10\x00",
        b"\x3c\x00\x04\x00",
        b"\xfe\xff\xff\xff",
        b"\xbd\x00",
        b"\x72\x08",
    ];
    smoke::run(
        "xls_read",
        &seeds.concat(),
        dict,
        6000,
        bicraft_data::m::workbooks::fuzz::xls,
    );
}

/// An archive of one stored file that its directory names once for each of `places`, the fields of Zip64
/// used for all when `long`.
fn zip_fields(places: &[u64], long: bool) -> Vec<u8> {
    let data = b"x,y\n1,2\n";
    let sum = |n: u16| n.to_le_bytes();
    let mut out = b"PK\x03\x04\x2d\0\0\0\0\0\0\0\0\0".to_vec();
    out.extend([0; 12]);
    out.extend([sum(5), sum(0)].concat());
    out.extend(b"a.csv");
    out.extend(data);
    let start = out.len() as u64;
    let size = data.len() as u64;
    for place in places {
        out.extend(b"PK\x01\x02\x2d\0\x2d\0\0\0\0\0\0\0\0\0");
        out.extend(crc32fast::hash(data).to_le_bytes());
        let short = |n: u64| if long { u32::MAX } else { n as u32 };
        out.extend([size, size].map(|n| short(n).to_le_bytes()).concat());
        out.extend([5, if long { 28 } else { 0 }, 0, 0, 0, 0, 0].map(sum).concat());
        out.extend(short(*place).to_le_bytes());
        out.extend(b"a.csv");
        if long {
            out.extend([sum(1), sum(24)].concat());
            out.extend([size, size, *place].map(u64::to_le_bytes).concat());
        }
    }
    let (end, count) = (out.len() as u64, places.len() as u64);
    if long {
        out.extend(b"PK\x06\x06\x2c\0\0\0\0\0\0\0\x2d\0\x2d\0\0\0\0\0\0\0\0\0");
        out.extend([count, count, end - start, start].map(u64::to_le_bytes).concat());
        out.extend(b"PK\x06\x07\0\0\0\0");
        out.extend(end.to_le_bytes());
        out.extend(1u32.to_le_bytes());
    }
    let short = |n: u64| if long { u32::MAX } else { n as u32 };
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend([if long { u16::MAX } else { count as u16 }; 2].map(sum).concat());
    out.extend([short(end - start), short(start)].map(u32::to_le_bytes).concat());
    out.extend([0; 2]);
    out
}

/// ZIP archives: their directory and the files in them.
#[test]
fn zip_read() {
    let mut seeds: Vec<Vec<u8>> = [false, true]
        .into_iter()
        .map(|stored| {
            let mut p = bicraft_opc::Package::default();
            p.put("a/b.csv", b"x,y\n1,2\n3,4\n3,4\n3,4\n".to_vec(), stored);
            p.put("c.txt", vec![b'0'; 5000], !stored);
            p.to_bytes().unwrap()
        })
        .collect();
    // names that climb out and an archive in the archive, a file that swells, one place for two files, and
    // the fields of Zip64
    let mut p = bicraft_opc::Package::default();
    p.put("../../up.csv", b"x\n1\n".to_vec(), true);
    p.put("in.zip", seeds[0].clone(), true);
    seeds.push(p.to_bytes().unwrap());
    let mut p = bicraft_opc::Package::default();
    p.put("big.csv", vec![b'0'; 300_000], false);
    seeds.push(p.to_bytes().unwrap());
    seeds.push(zip_fields(&[0, 0], false));
    seeds.push(zip_fields(&[0], true));
    let dict: &[&[u8]] = &[
        b"PK\x01\x02",
        b"PK\x03\x04",
        b"PK\x05\x06",
        b"PK\x06\x06",
        b"PK\x06\x07",
        b"\x01\0\x18\0",
        b"\xff\xff",
        b"\xff\xff\xff\xff",
        b"\0\0\0\0",
    ];
    smoke::run("zip_read", &seeds, dict, 20_000, |data| {
        bicraft_data::m::navigate::archive::exercise(data, 1 << 20);
    });
}

fn parts_exercise(data: &[u8]) {
    let docs = smoke::docs(data);
    let parts: Vec<(&str, &[u8])> = docs.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
    bicraft_data::m::workbooks::fuzz::parts(&parts);
}

/// Excel's binary workbooks, as their parts.
#[test]
fn xlsb_read() {
    let seeds = workbooks(|b| smoke::pack_docs(&workbook_files::xlsb_parts(b)));
    let dict: &[&[u8]] = &[
        b"\x91\x01\x00",
        b"\xff\xff\xff\xff",
        b"\x07\x0c",
        b"xl/workbook.bin",
    ];
    smoke::run("xlsb_read", &seeds, dict, 20_000, parts_exercise);
}

/// OpenDocument sheets, as their parts.
#[test]
fn ods_read() {
    let kind = "application/vnd.oasis.opendocument.spreadsheet";
    let seeds = workbooks(|b| {
        smoke::pack_docs(&[
            ("mimetype".into(), kind.into()),
            ("content.xml".into(), workbook_files::ods_content(b).into_bytes()),
        ])
    });
    let dict: &[&[u8]] = &[
        b" table:number-rows-repeated=\"4294967295\"",
        b" table:number-columns-repeated=\"4294967295\"",
        b"<text:s text:c=\"4294967295\"/>",
        b"</table:table-row>",
        b"<table:table>",
        b"</table:table>",
        b"$'S'.$A$1:.$XFD$1048576",
    ];
    smoke::run("ods_read", &seeds, dict, 20_000, parts_exercise);
}

/// The OLE DB connection-string parser and provider map over one input: `Ok` or `Err`, never a
/// panic.
fn oledb_exercise(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    if let Ok(pairs) = bicraft_data::m::oledb_providers::parse(&text) {
        assert!(pairs.len() <= bicraft_data::m::oledb_providers::MAX_PROPERTIES);
        let _ = bicraft_data::m::oledb_providers::reach(&pairs);
    }
    let _ = bicraft_data::m::oledb_providers::source_of(&text);
}

#[test]
fn oledb_connection_string() {
    let seeds: Vec<Vec<u8>> = [
        "Provider=MSOLEDBSQL19;Data Source=tcp:db,1433;Initial Catalog=\"a;b\";Use Encryption for Data=Mandatory",
        "Provider=SQLOLEDB.1;Server=db;Database='it''s';Integrated Security=SSPI",
        "Provider=Microsoft.ACE.OLEDB.12.0;Data Source=C:\\data\\shop.accdb;Mode=Read",
        "Provider=MSOLAP.8;Data Source=https://h/olap/msmdpump.dll;Initial Catalog=Sales",
        "Provider=MSDASQL;Driver={ODBC Driver 18 for SQL Server};Server=db;Database=x",
        "Verification==Security=True;x=\"\"\"q\"\"\"",
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect();
    for s in &seeds {
        assert!(bicraft_data::m::oledb_providers::parse(&String::from_utf8_lossy(s)).is_ok());
    }
    let dict: &[&[u8]] = &[
        b";",
        b"=",
        b"==",
        b"\"",
        b"'",
        b"\"\"",
        b"provider=",
        b"data source=",
        b"initial catalog=",
        b"password=",
        b"msdasql",
        b"driver={",
        b"}",
        b" ",
    ];
    smoke::run("oledb_connection_string", &seeds, dict, 3000, oledb_exercise);
}

/// A PDF file of `objs` (object 1 first) with a classic cross-reference; `root` is the catalog.
fn pdf_file(objs: &[Vec<u8>], root: usize) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root {root} 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn pdf_stream(extra: &str, data: &[u8]) -> Vec<u8> {
    let mut v = format!("<< /Length {} {extra} >>\nstream\n", data.len()).into_bytes();
    v.extend_from_slice(data);
    v.extend_from_slice(b"\nendstream");
    v
}

/// A one-page file: `content` (Flate-compressed when `flate`) with the font `font` as F1.
fn pdf_page(content: &[u8], font: &str, flate: bool, extra: &[Vec<u8>]) -> Vec<u8> {
    let stream = if flate {
        pdf_stream(
            "/Filter /FlateDecode",
            &miniz_oxide::deflate::compress_to_vec_zlib(content, 6),
        )
    } else {
        pdf_stream("", content)
    };
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> /XObject << /X1 6 0 R >> >> >>".to_vec(),
        stream,
        font.as_bytes().to_vec(),
    ];
    objs.extend(extra.iter().cloned());
    pdf_file(&objs, 1)
}

/// `data` as an `LZWDecode` stream of plain codes, the table cleared before codes grow.
fn lzw(data: &[u8]) -> Vec<u8> {
    let mut bits = String::new();
    for chunk in data.chunks(200) {
        bits.push_str(&format!("{:09b}", 256));
        chunk.iter().for_each(|b| bits.push_str(&format!("{b:09b}")));
    }
    bits.push_str(&format!("{:09b}0000000", 257));
    let (bytes, _) = bits.as_bytes().as_chunks::<8>();
    bytes
        .iter()
        .map(|b| b.iter().fold(0, |byte, bit| byte << 1 | (bit - b'0')))
        .collect()
}

/// The PDF reader (`Pdf.Tables`) over mutated files: `Err` or pages and their tables, never a
/// panic or a hang.
fn pdf_exercise(data: &[u8]) {
    let caps = bicraft_data::pdf::Caps {
        max_ops: 200_000,
        max_stream_bytes: 1 << 20,
        max_total_bytes: 4 << 20,
        max_glyphs: 100_000,
        max_cmap_entries: 100_000,
        ..bicraft_data::pdf::Caps::default()
    };
    for enforce_border_lines in [false, true] {
        let options = bicraft_data::pdf::Options {
            enforce_border_lines,
            ..bicraft_data::pdf::Options::default()
        };
        if let Ok(pages) = bicraft_data::pdf::pages(data, &caps, &options) {
            let _ = bicraft_data::pdf::tables(&pages, true);
        }
    }
}

#[test]
fn pdf_read() {
    let simple = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding << /Differences [65 /eacute /f_i] >> >>";
    let table = b"BT /F1 10 Tf 72 700 Td (Name) Tj 128 0 Td (Amount) Tj ET\n\
        BT /F1 10 Tf 72 686 Td [(Ap) -20 (ple)] TJ 14 TL T* (A\\101\\(\\)) ' ET /X1 Do\n\
        q 1 0 0 1 5 5 cm BI /W 1 /H 1 ID \x00 EI Q\n\
        70 680 60 30 re 130 680 60 30 re S 70 695 m 190 695 l 190 650 l h f 10 10 m 20 20 30 30 40 40 c S";
    let cmap = b"begincmap 1 begincodespacerange <0000> <FFFF> endcodespacerange\n\
        1 beginbfchar <0003> <0048> endbfchar 1 beginbfrange <0010> <0012> [<0061> <0062> <0063>] endbfrange endcmap";
    let type0 = "<< /Type /Font /Subtype /Type0 /BaseFont /S /Encoding /Identity-H /DescendantFonts [<< /Subtype /CIDFontType2 /W [3 [600] 16 18 500] >>] /ToUnicode 7 0 R >>";
    let form = pdf_stream(
        "/Type /XObject /Subtype /Form /Matrix [1 0 0 1 0 -20]",
        b"BT /F1 9 Tf 72 600 Td (Form) Tj ET",
    );
    // a page drawn sideways: a grid whose first row is one merged cell and whose last holds two
    // records, a header turned in its cell, a stamp, and stripes with a header above them
    let helvetica = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";
    let grid = b"q 0 1 -1 0 800 0 cm 70 640 180 80 re 70 700 180 20 re S\n\
        130 700 m 130 640 l S 190 700 m 190 640 l S 70 680 m 250 680 l S\n\
        BT /F1 10 Tf 14 TL 120 706 Td (Stock 2026) Tj -46 -20 Td (Item) Tj 60 0 Td (Qty) Tj\n\
        -60 -20 Td (Nut) Tj T* (Bolt) Tj 60 14 Td (4) Tj T* (7) Tj ET\n\
        BT /F1 9 Tf 0 1 -1 0 220 684 Tm (Bin) Tj .7 .7 -.7 .7 90 600 Tm (DRAFT) Tj ET\n\
        70 540 90 20 re f 160 540 90 20 re f 70 500 90 20 re f 160 500 90 20 re f\n\
        BT /F1 10 Tf 20 TL 74 566 Td (Name) Tj T* (Apple) Tj T* (Pear) Tj T* (Plum) Tj ET\n\
        BT /F1 10 Tf 20 TL 164 566 Td (Amount) Tj T* (12) Tj T* (3) Tj T* (5) Tj ET Q";
    let packed = pdf_stream("/Filter /LZWDecode /DecodeParms << /EarlyChange 1 >>", &lzw(grid));
    let mut objs = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R 6 0 R] /Count 2 >>".to_vec(),
        b"<< /Type /Page /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
        packed.clone(),
        helvetica.as_bytes().to_vec(),
        b"<< /Type /Page /Contents 4 0 R /Resources << /Font << /F1 7 0 R >> >> >>".to_vec(),
    ];
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Symbol >>".to_vec());
    let seeds = vec![
        pdf_page(grid, helvetica, false, &[]),
        pdf_file(&objs, 1),
        pdf_page(table, simple, false, std::slice::from_ref(&form)),
        pdf_page(table, simple, true, std::slice::from_ref(&form)),
        pdf_page(
            b"BT /F1 10 Tf 72 700 Td <000300100011> Tj ET",
            type0,
            true,
            &[form, pdf_stream("", cmap)],
        ),
    ];
    for s in &seeds {
        assert!(
            bicraft_data::pdf::pages(
                s,
                &bicraft_data::pdf::Caps::default(),
                &bicraft_data::pdf::Options::default()
            )
            .is_ok_and(|pages| pages.iter().all(|p| p.rows.is_ok()))
        );
    }
    let dict: &[&[u8]] = &[
        b"/Filter /LZWDecode",
        b"/Predictor 2",
        b" l S ",
        b" 0 1 -1 0 ",
        b" Tm ",
        b" 0 obj",
        b" 0 R",
        b"stream\n",
        b"endstream",
        b"<<",
        b">>",
        b"[[[[",
        b"/Filter /FlateDecode",
        b"/Kids [3 0 R 2 0 R]",
        b"/Length 99999",
        b" Tj ",
        b" TJ ",
        b" Tf ",
        b" Do ",
        b" q ",
        b" cm ",
        b" re S ",
        b" l h f ",
        b"beginbfrange",
        b"<0000> <FFFF>",
        b"xref\n0 1\n",
        b"startxref\n",
    ];
    smoke::run("pdf_read", &seeds, dict, 3000, pdf_exercise);
}

/// An Arrow file or stream (`Arrow.Document`) under small caps. Mirrors the `arrow_read`
/// cargo-fuzz target.
fn arrow_exercise(data: &[u8]) {
    let caps = arrow::Caps {
        max_rows: 10_000,
        max_columns: 64,
        max_bytes: 1 << 20,
    };
    if let Ok(b) = arrow::read(data, &caps) {
        assert!(b.columns.iter().all(|c| c.len() <= caps.max_rows));
        let _ = arrow::write_stream(&b);
    }
}

#[test]
fn arrow_read() {
    use arrow::{ArrowType as T, Cell as C, Unit};
    let columns = [
        (T::Bool, C::Bool(true)),
        (
            T::Int {
                bits: 8,
                signed: false,
            },
            C::Int(200),
        ),
        (
            T::Int {
                bits: 64,
                signed: true,
            },
            C::Int(-5),
        ),
        (T::Float { bits: 64 }, C::Float(1.5)),
        (T::Date { millis: false }, C::Date(20_000)),
        (
            T::Time {
                unit: Unit::Milli,
                bits: 32,
            },
            C::Time(1000),
        ),
        (
            T::Timestamp {
                unit: Unit::Micro,
                zoned: true,
            },
            C::Timestamp(1_700_000_000_000),
        ),
        (T::Duration { unit: Unit::Milli }, C::Duration(-9)),
        (T::Utf8 { large: false }, C::Text("caf\u{e9}".into())),
        (T::Binary { large: false }, C::Bytes(vec![0, 1, 2])),
    ];
    let mut seeds = Vec::new();
    for (ty, cell) in columns {
        let batch = arrow::Batch {
            fields: vec![arrow::Field { name: "c".into(), ty }],
            columns: vec![vec![cell, C::Null]],
        };
        if let Ok(bytes) = arrow::write_stream(&batch) {
            seeds.push(bytes);
        }
    }
    assert!(seeds.len() >= 6, "{} seeds", seeds.len());
    smoke::run(
        "arrow_read",
        &seeds,
        &[b"ARROW1", b"\xff\xff\xff\xff"],
        20_000,
        arrow_exercise,
    );
}

/// BIcraft's data snapshot, as it is and (its body being deflated, a mutated file rarely gets
/// past the inflater) as the body of a file made right around it. Mirrors the `data_snapshot`
/// cargo-fuzz target.
fn snapshot_exercise(data: &[u8]) {
    let limits = Limits {
        max_bytes: 4 << 20,
        max_rows: 100_000,
        ..Limits::default()
    };
    let _ = store::read_snapshot(data, &limits);
    let _ = store::read_head(data);
    // the whole body of version 1, then the directory of version 2 and the piece after it
    let packed = miniz_oxide::deflate::compress_to_vec(data, 1);
    let pieces = [(1u8, &[][..]), (2, &packed[..])];
    for (version, rest) in pieces {
        let mut file = b"BICRAFT-DATA\0\0\0\0".to_vec();
        file.extend_from_slice(&[version, 0, 0, 0]);
        file.extend_from_slice(&(packed.len() as u64).to_le_bytes());
        file.extend_from_slice(&packed);
        file.extend_from_slice(rest);
        let whole = store::read_snapshot(&file, &limits);
        let _ = store::read_head(&file[..]);
        // what is read is written again, and a table may be left in the file
        if let Ok(snap) = whole {
            store::write_snapshot(&snap).unwrap();
            let file = std::io::Cursor::new(&file[..]);
            let some = store::read_some(file, &limits, &|name| name.len() % 2 == 0, &mut |_| Ok(()));
            assert_eq!(some.unwrap().tables.len(), snap.tables.len());
        }
    }
    for rows in [3, 1_000] {
        if let Ok(snap) = piece_exercise(data, rows) {
            assert_eq!(snap.tables[0].row_count() as u64, rows);
            store::write_snapshot(&snap).unwrap();
        }
    }
}

/// A file of one column of `rows` rows, all in the piece `data`: its directory says how long it is, and is right.
fn piece_exercise(data: &[u8], rows: u64) -> Result<store::Snapshot, bicraft_data::Error> {
    let packed = miniz_oxide::deflate::compress_to_vec(data, 1);
    let text = |t: &str| [&(t.len() as u32).to_le_bytes()[..], t.as_bytes()].concat();
    let directory = [
        &text("t")[..],
        &text("p"),
        &0u32.to_le_bytes(),
        &65_536u32.to_le_bytes(),
        &1u32.to_le_bytes(),
        &text("T"),
        &7u64.to_le_bytes(),
        &text("m"),
        &rows.to_le_bytes(),
        &1u32.to_le_bytes(),
        &text("c"),
        &[8],
        &(packed.len() as u64).to_le_bytes(),
        &(data.len() as u64).to_le_bytes(),
    ];
    let directory = miniz_oxide::deflate::compress_to_vec(&directory.concat(), 1);
    let length = (directory.len() as u64).to_le_bytes();
    let file = [
        &b"BICRAFT-DATA\0\0\0\0\x02\0\0\0"[..],
        &length,
        &directory,
        &packed,
    ]
    .concat();
    store::read_snapshot(
        &file,
        &Limits {
            max_rows: 100_000,
            ..Limits::default()
        },
    )
}

#[test]
fn data_snapshot() {
    use bicraft_data::{CellValue as V, ColumnData, DataType, TableData};
    let col = |name: &str, data_type, values| ColumnData {
        name: name.into(),
        data_type,
        values,
    };
    let data = TableData::new(vec![
        col("t", DataType::String, vec![V::Text("a".into()), V::Null]),
        col(
            "d",
            DataType::DateTime,
            vec![V::DateTime(46_027.5), V::DateTime(-1.0)],
        ),
        col("m", DataType::Decimal, vec![V::Decimal(-5), V::Decimal(10_000)]),
        col("b", DataType::Boolean, vec![V::Bool(true), V::Null]),
    ])
    .unwrap();
    let file = store::write_snapshot(&store::Snapshot {
        refreshed_at: "2026-10-23T08:00:00Z".into(),
        producer: "fuzz".into(),
        notes: vec![("k".into(), "v".into())],
        tables: vec![store::StoredTable {
            name: "T".into(),
            fingerprint: 7,
            origin: "m".into(),
            columns: data.try_into().unwrap(),
        }],
    })
    .unwrap();
    // the header is 28 bytes: 16 of magic, the version, the length of the deflated directory
    let length = u64::from_le_bytes(*file[20..].first_chunk().unwrap()) as usize;
    let directory = miniz_oxide::inflate::decompress_to_vec(&file[28..28 + length]).unwrap();
    // rows of a piece, of each kind: whole numbers, doubles with a blank, texts, few values, cells
    let pieces = [
        b"\x01\0\x05\0\0\0\0\0\0\0\x01abc".to_vec(),
        [&b"\x02\x01\0\x01\0"[..], &[7; 24]].concat(),
        b"\x06\x01\xff\x02\0\xff\0\0\xff\0\0\xff\0abc".to_vec(),
        b"\x07\x02\0\0\0\x01\x01\0\x02\x06\x01\x01\0\0\0\0\0\0ab".to_vec(),
        b"\x07\x02\0\0\0\x01\x01\x02\x01\0\x05\x01\x05\0".to_vec(),
        b"\0\x05\x01\0\x06\x01\0\0\0a".to_vec(),
    ];
    let mut seeds = vec![directory, file];
    for piece in pieces {
        let back = piece_exercise(&piece, 3);
        assert!(back.is_ok(), "{piece:?}: {back:?}");
        seeds.push(piece);
    }
    smoke::run("data_snapshot", &seeds, &[], 15_000, snapshot_exercise);
}

/// The queries Get data writes over a local file, by the first frame's kind: the direct loaders
/// (CSV, Excel, JSON, Parquet) and the evaluator.
const FILE_QUERIES: &[(&str, &str)] = &[
    (
        "f.csv",
        "let S = Csv.Document(File.Contents(\"@\"), [Delimiter=\",\", Encoding=65001, QuoteStyle=QuoteStyle.Csv]), H = Table.PromoteHeaders(S, [PromoteAllScalars=true]), T = Table.TransformColumnTypes(H, {{\"a\", Int64.Type}, {\"b\", type number}, {\"c\", type date}}) in T",
    ),
    (
        "f.csv",
        "Csv.Document(File.Contents(\"@\"), [Delimiter=\"||\", Columns=3, Encoding=1200, QuoteStyle=QuoteStyle.None])",
    ),
    (
        "f.json",
        "let S = Json.Document(File.Contents(\"@\")), T = Table.FromList(S, Splitter.SplitByNothing(), null, null, ExtraValues.Error), E = Table.ExpandRecordColumn(T, \"Column1\", {\"a\", \"b\"}, {\"a\", \"b\"}), C = Table.TransformColumnTypes(E, {{\"a\", Int64.Type}, {\"b\", type text}}) in C",
    ),
    (
        "f.xlsx",
        "let S = Excel.Workbook(File.Contents(\"@\"), null, true), D = S{[Item=\"S\",Kind=\"Sheet\"]}[Data], H = Table.PromoteHeaders(D, [PromoteAllScalars=true]), T = Table.TransformColumnTypes(H, {{\"a\", Int64.Type}, {\"b\", type text}}) in T",
    ),
    ("f.xlsx", "Excel.Workbook(File.Contents(\"@\"), true)"),
    (
        "f.parquet",
        "let S = Parquet.Document(File.Contents(\"@\")), T = Table.TransformColumnTypes(S, {{\"n\", Int64.Type}, {\"t\", type text}}) in T",
    ),
    ("f.xml", "Xml.Tables(File.Contents(\"@\"))"),
    (
        "f.txt",
        "Table.FromColumns({Lines.FromBinary(File.Contents(\"@\"), null, null, 1252)})",
    ),
];

/// The first frame picks the query, the second is the file; a workbook's file is its parts
/// (documents), zipped again, so that mutations reach the XML and not the ZIP's CRC check.
/// Mirrors the `local_files` cargo-fuzz target.
fn files_exercise(dir: &tempdir::TempDir, data: &[u8]) {
    let f = smoke::frames(data, 2);
    let pick = usize::from(f[0].first().copied().unwrap_or(0)) % FILE_QUERIES.len();
    let (name, query) = FILE_QUERIES[pick];
    let path = dir.join(name);
    if name == "f.xlsx" {
        let mut pkg = bicraft_opc::Package::default();
        for (n, d) in smoke::docs(f[1]) {
            pkg.put(&n, d, false);
        }
        let Ok(bytes) = pkg.to_bytes() else { return };
        std::fs::write(&path, bytes).unwrap();
    } else {
        std::fs::write(&path, f[1]).unwrap();
    }
    let opts = SourceOptions {
        limits: Limits {
            max_rows: 100_000,
            ..limits()
        },
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    let query = query.replace('@', &path.to_string_lossy());
    if let Err(Error::LimitExceeded(m)) = load_m_with(&query, &opts)
        && m == "M evaluation aborted"
    {
        panic!("the M evaluator panicked on {query}");
    }
}

/// The parts of a small workbook: shared, inline and formula strings, a date style, a table.
fn workbook() -> Vec<u8> {
    let part = |n: &str, t: &str| (n.to_string(), t.as_bytes().to_vec());
    smoke::pack_docs(&[
        part(
            "xl/workbook.xml",
            "<workbook xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><workbookPr/><sheets><sheet name=\"S\" sheetId=\"1\" r:id=\"rId1\"/></sheets><definedNames><definedName name=\"N\">S!$A$1:$B$4</definedName><definedName name=\"C\" localSheetId=\"0\">'S'!$A:$B</definedName></definedNames></workbook>",
        ),
        part(
            "xl/_rels/workbook.xml.rels",
            "<Relationships><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings\" Target=\"sharedStrings.xml\"/></Relationships>",
        ),
        part(
            "xl/sharedStrings.xml",
            "<sst><si><t>a</t></si><si><r><t>b</t></r></si></sst>",
        ),
        part(
            "xl/styles.xml",
            "<styleSheet><numFmts><numFmt numFmtId=\"164\" formatCode=\"yyyy-mm-dd\"/></numFmts><cellXfs><xf numFmtId=\"0\"/><xf numFmtId=\"164\"/></cellXfs></styleSheet>",
        ),
        part(
            "xl/worksheets/sheet1.xml",
            "<worksheet><dimension ref=\"A1:B4\"/><sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\" t=\"s\"><v>1</v></c></row><row r=\"2\"><c r=\"A2\"><v>7</v></c><c r=\"B2\" t=\"inlineStr\"><is><t>x</t></is></c></row><row r=\"4\"><c r=\"A4\" s=\"1\"><v>45680.5</v></c><c r=\"B4\" t=\"str\"><v>&amp;y</v></c><c r=\"D4\" t=\"e\"><v>#N/A</v></c></row></sheetData></worksheet>",
        ),
    ])
}

#[test]
fn local_files() {
    let dir = tempdir::TempDir::new("data-fuzz-files");
    let parquet = bicraft_parquet::write::File::new()
        .column(bicraft_parquet::write::Column::int64(
            "n",
            vec![Some(1), None, Some(-3)],
        ))
        .column(bicraft_parquet::write::Column::text(
            "t",
            vec![Some("a"), Some("b"), None],
        ))
        .to_bytes();
    let utf16: Vec<u8> = "1||2||3\n4||\"5"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let bodies: [&[u8]; 8] = [
        b"a,b,c\n1,2.5,2026-01-05\n\"2\",\"1,5\",\r\n3,\"x\"\"y\nz\",2026-02-30\n",
        &utf16,
        br#"[{"a": 1, "b": "x"}, {"b": null, "a": 2.5e1, "c": [1, {"d": "\u00e9"}]}, {"a": "7"}]"#,
        &workbook(),
        &workbook(),
        &parquet,
        b"<?xml version=\"1.0\"?><r a=\"1\"><i k=\"x\">1</i><i><j>2</j><![CDATA[t]]></i></r>",
        b"one\r\ntwo\nthr\xe9e",
    ];
    let seeds: Vec<Vec<u8>> = bodies
        .iter()
        .enumerate()
        .map(|(i, b)| smoke::frame(&[&[i as u8], b]))
        .collect();
    let dict: &[&[u8]] = &[
        b"\"",
        b"\n",
        b"\r",
        b",",
        b"||",
        b"{",
        b"[[[[",
        b"}",
        b"]",
        b"1e999",
        b"<c r=\"XFD1048576\"><v>1</v></c>",
        b"<row r=\"1048576\">",
        b"<i>",
        b"</i>",
        b"t=\"s\"",
        b"&#x10FFFF;",
        b"<![CDATA[",
        b"PAR1",
        b"\xff\xfe",
    ];
    smoke::run("local_files", &seeds, dict, 1500, |d| files_exercise(&dir, d));
}

/// Long documents whose reading took a time growing with the square of their size.
#[test]
fn long_documents() {
    let many = |n: usize, f: &dyn Fn(usize) -> String| -> String { (0..n).map(f).collect() };
    let text = |t: &str| format!("\"{}\"", t.replace('"', "\"\""));
    let inputs = [
        (
            "fields of a JSON object",
            format!(
                "Json.Document({})",
                text(&format!(
                    "{{{}\"z\": 1}}",
                    many(60_000, &|i| format!("\"k{i}\": 1, "))
                ))
            ),
        ),
        (
            "fields of a record",
            format!("[{} z = 1]", many(60_000, &|i| format!("k{i} = 1, "))),
        ),
        (
            "elements of different names",
            format!(
                "Xml.Tables({})",
                text(&format!(
                    "<r>{}</r>",
                    many(40_000, &|i| format!("<k{i}>1</k{i}>"))
                ))
            ),
        ),
        (
            "attributes of one element",
            format!(
                "Xml.Document({})",
                text(&format!("<r {}/>", many(100_000, &|i| format!("k{i}='1' "))))
            ),
        ),
        (
            "headers all alike",
            format!(
                "Table.PromoteHeaders(Csv.Document({}))",
                text(&format!("{}a\n", "a,".repeat(4_000)))
            ),
        ),
    ];
    for (name, m) in inputs {
        let what = format!("{name}: {} bytes", m.len());
        let _ = smoke::in_time(&what, || load_m(&m, &Limits::default()));
    }
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

/// The token scans of M text that `file.open` and `file.redact` rest on: every range they give is
/// a piece of the text, whatever the text.
#[test]
fn m_scans() {
    use bicraft_data::m::scan::{comments, is_section, placed, section_members, text_literals};
    let seeds: Vec<Vec<u8>> = [
        "[Staging = [Kind = \"x\"]] section S; [Description = \"d\"] shared A = 1; shared #\"B c\" = {1; 2};",
        "let pwd = \"p\", S = Sql.Database(\"s\" & h, \"d\", [Password = pwd]){[Schema = \"dbo\"]}[Data] /* old */ in S // end",
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .collect();
    smoke::run(
        "m_scans",
        &seeds,
        &[b"[", b"]", b"{", b"\"", b"section ", b"let ", b" in "],
        3000,
        |data| {
            let text = String::from_utf8_lossy(data);
            let limits = limits();
            let _ = (is_section(&text, &limits), comments(&text, &limits));
            let _ = section_members(&text, &limits);
            for p in placed(&text, &limits).unwrap_or_default() {
                assert!(text.get(p.span.0..p.span.1).is_some(), "{p:?}");
            }
            if let Ok((lits, _)) = text_literals(&text, &limits) {
                assert!(lits.iter().all(|l| text.get(l.span.0..l.span.1).is_some()));
            }
        },
    );
}
