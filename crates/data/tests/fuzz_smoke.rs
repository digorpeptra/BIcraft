//! Fuzz smoke test: mutated Power Query (M) text, parsed and evaluated together with no file
//! access and no connector, must give `Err` or a table, never a panic, a hang, a stack overflow
//! or an unbounded allocation. Mirrors the `m_evaluate` cargo-fuzz target (docs/fuzzing.md).

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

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
    if let Ok(pages) = bicraft_data::pdf::pages(data, &caps, 1, None) {
        let _ = bicraft_data::pdf::tables(&pages, true);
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
    let seeds = vec![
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
        assert!(bicraft_data::pdf::pages(s, &bicraft_data::pdf::Caps::default(), 1, None).is_ok());
    }
    let dict: &[&[u8]] = &[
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
    let packed = miniz_oxide::deflate::compress_to_vec(data, 1);
    let mut file = b"BICRAFT-DATA\0\0\0\0\x01\0\0\0".to_vec();
    file.extend_from_slice(&(packed.len() as u64).to_le_bytes());
    file.extend_from_slice(&packed);
    let _ = store::read_snapshot(&file, &limits);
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
            data,
        }],
    })
    .unwrap();
    // the header is 28 bytes: 16 of magic, the version, the length of the deflated body
    let body = miniz_oxide::inflate::decompress_to_vec(&file[28..]).unwrap();
    smoke::run("data_snapshot", &[body, file], &[], 15_000, snapshot_exercise);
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
            "<workbook xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><workbookPr/><sheets><sheet name=\"S\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>",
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
        let t = std::time::Instant::now();
        let _ = load_m(&m, &Limits::default());
        let took = t.elapsed();
        assert!(took.as_secs() < 3, "{name}: {} bytes took {took:.2?}", m.len());
    }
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
