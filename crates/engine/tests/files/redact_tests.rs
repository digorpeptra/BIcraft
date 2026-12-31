//! M11.37: `file.redact` on PBIX and PBIP files built here from synthetic models: no original
//! secret survives anywhere in the written bytes (each part, the decompressed DataModel, every
//! file of a project; UTF-8 and UTF-16LE), the copy opens again, placeholders are stable.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const SECRETS: &[&str] = &[
    "alice-private-share",
    "param-secret-host.corp",
    "WarehouseSecretDb",
    "secret-corp.example",
    "tok-SECRET-123",
    "hunter2pass",
    "SecretDsn",
];

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

pub(crate) fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Every byte of a written copy: the files, each package part, the decompressed DataModel.
pub(crate) fn all_bytes(path: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        if p.is_dir() {
            for e in std::fs::read_dir(&p).unwrap() {
                stack.push(e.unwrap().path());
            }
            continue;
        }
        let bytes = std::fs::read(&p).unwrap();
        if p.file_name().is_some_and(|n| n == "cache.abf") {
            let (_, abf) =
                bicraft_pbix::read_data_model_keeping(&bytes, &bicraft_pbix::DataModelLimits::default())
                    .unwrap();
            out.push(("decompressed cache.abf".into(), abf.unwrap()));
        }
        if matches!(p.extension().and_then(|e| e.to_str()), Some("pbix" | "pbit")) {
            let pkg = bicraft_opc::Package::read_bytes(&bytes).unwrap();
            for part in &pkg.parts {
                if part.name == bicraft_pbix::DATA_MODEL {
                    let (_, abf) = bicraft_pbix::read_data_model_keeping(
                        &part.data,
                        &bicraft_pbix::DataModelLimits::default(),
                    )
                    .unwrap();
                    out.push(("decompressed DataModel".into(), abf.unwrap()));
                }
                if part.name == "DataMashup" {
                    out.extend(mashup_parts(&part.data));
                }
                out.push((part.name.clone(), part.data.clone()));
            }
        }
        out.push((p.display().to_string(), bytes));
    }
    out
}

pub(crate) fn assert_clean(path: &Path, secrets: &[&str]) {
    let all = all_bytes(path);
    assert!(!all.is_empty());
    for (what, bytes) in &all {
        for s in secrets {
            assert!(
                !contains(bytes, s.as_bytes()) && !contains(bytes, &utf16(s)),
                "`{s}` survives in {what}"
            );
        }
    }
}

fn assert_found(path: &Path, secret: &str) -> bool {
    all_bytes(path)
        .iter()
        .any(|(_, b)| contains(b, secret.as_bytes()) || contains(b, &utf16(secret)))
}

/// A PBIX with a CSV table under a "private" folder and shared queries holding a server
/// parameter, a database, a URL with a bearer token and an ODBC connection string.
fn shop_pbix(dir: &Path, host_in_data: bool) -> PathBuf {
    let share = dir.join("alice-private-share");
    std::fs::create_dir_all(&share).unwrap();
    let csv = share.join("sales.csv");
    let host = if host_in_data {
        "param-secret-host.corp"
    } else {
        "Marseille"
    };
    std::fs::write(
        &csv,
        format!("City,Amount\nParis-Secret-City,10\nLyon,20\n{host},30\n"),
    )
    .unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\"), [Delimiter = \",\", Encoding = 65001]), \
         Promoted = Table.PromoteHeaders(Source), Typed = Table.TransformColumnTypes(Promoted, {{{{\"Amount\", Int64.Type}}}}) in Typed",
        csv.display()
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": m, "data_root": dir}),
    );
    for (name, e) in [
        (
            "Server",
            "\"param-secret-host.corp\" meta [IsParameterQuery = true, Type = \"Text\", IsParameterQueryRequired = true]",
        ),
        (
            "Warehouse",
            "let Source = Sql.Database(Server, \"WarehouseSecretDb\") in Source",
        ),
        (
            "Api",
            "let Source = Json.Document(Web.Contents(\"https://api.secret-corp.example/v1/data\", [Headers = [Authorization = \"Bearer tok-SECRET-123\"]])) in Source",
        ),
        (
            "Legacy",
            "let Source = Odbc.DataSource(\"dsn=SecretDsn;uid=bob;pwd=hunter2pass\", [HierarchicalNavigation = true]) in Source",
        ),
    ] {
        run(&mut s, "expression.add", json!({"name": name, "expression": e}));
    }
    let pbix = dir.join("Shop.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix, "data_root": dir}));
    pbix
}

/// How many of `code` the answer says the copy leaves out.
pub(crate) fn left_out(r: &Value, code: &str) -> u64 {
    let all = r["left_out"].as_array().unwrap().iter();
    all.filter(|x| x["code"] == code)
        .map(|x| x["count"].as_u64().unwrap())
        .sum()
}

/// Whether the answer lists `code` at a place that holds `place`.
pub(crate) fn listed(r: &Value, code: &str, place: &str) -> bool {
    ["kept", "unchecked"]
        .iter()
        .flat_map(|k| r["check"][k].as_array().unwrap())
        .any(|x| x["code"] == code && x["place"].as_str().unwrap().contains(place))
}

fn rows(s: &mut Session, table: &str) -> Value {
    run(s, "table.rows", json!({"table": table}))
}

#[test]
fn a_redacted_pbix_keeps_no_secret_and_its_data() {
    let dir = TempDir::new("redact-pbix");
    let pbix = shop_pbix(&dir, false);
    for s in SECRETS {
        assert!(assert_found(&pbix, s), "the fixture holds `{s}`");
    }
    let out = dir.join("Shop (redacted).pbix");
    let mut s = Session::new();
    let r = run(&mut s, "file.redact", json!({"path": pbix, "out": out}));
    assert_eq!(left_out(&r, "queries"), 5, "{r}");
    assert_eq!(r["verified"], false, "nothing proves a copy");
    assert!(
        !r.to_string().contains("hunter2pass"),
        "the result names no secret"
    );
    assert_clean(&out, SECRETS);
    // the data is kept, the queries give the same columns and nothing else, the copy opens
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": out}));
    let page = rows(&mut back, "Sales");
    assert_eq!(page["total_rows"], 3, "{page}");
    assert!(
        page.to_string().contains("Paris-Secret-City"),
        "data kept without `data`"
    );
    let m = back.model.as_ref().unwrap();
    let q = m.table("Sales").unwrap().partitions[0]
        .expression
        .clone()
        .unwrap();
    assert_eq!(
        q,
        "#table(type table [#\"City\" = text, #\"Amount\" = Int64.Type], {})"
    );
    let shared = |n: &str| {
        m.expressions
            .iter()
            .find(|e| e.name == n)
            .unwrap()
            .expression
            .clone()
    };
    assert_eq!(shared("Warehouse"), "null");
    let server = shared("Server");
    assert!(
        server.contains("IsParameterQuery=true") && server.contains("Type=\"Text\""),
        "a parameter stays one, of its type: {server}"
    );
    // what is kept is said, with its place
    assert!(listed(&r, "rows", "Sales"), "{r}");
    // stable: the same input gives the same placeholders
    let again = dir.join("again.pbix");
    let r2 = run(&mut s, "file.redact", json!({"path": pbix, "out": again}));
    assert_eq!(r["placeholders"], r2["placeholders"]);
    // the open session is not touched
    assert!(s.model.is_none());

    // with data: the text values go too
    let out2 = dir.join("Shop (data).pbix");
    let r = run(
        &mut s,
        "file.redact",
        json!({"path": pbix, "out": out2, "data": true}),
    );
    assert!(r["data_values"].as_u64().unwrap() >= 3, "{r}");
    assert_clean(&out2, &[SECRETS, &["Paris-Secret-City", "Marseille"]].concat());
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": out2}));
    let page = rows(&mut back, "Sales");
    assert_eq!(page["total_rows"], 3);
    assert!(page.to_string().contains("value_"), "{page}");
}

#[test]
fn a_secret_left_in_the_data_fails_and_deletes_the_copy() {
    let dir = TempDir::new("redact-survivor");
    let pbix = shop_pbix(&dir, true);
    let out = dir.join("red.pbix");
    let mut s = Session::new();
    let e = s
        .execute("file.redact", &json!({"path": pbix, "out": out}))
        .unwrap_err();
    assert!(e.contains("survives") && e.contains("data: true"), "{e}");
    assert!(!out.exists(), "the copy is deleted");
    run(
        &mut s,
        "file.redact",
        json!({"path": pbix, "out": out, "data": true}),
    );
    assert_clean(&out, SECRETS);
}

#[test]
fn a_redacted_project_keeps_no_secret_in_any_file() {
    let dir = TempDir::new("redact-pbip");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Hub"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Files", "partition": {"source_type": "m",
            "expression": "let Source = Folder.Files(\"\\\\fileserver-secret\\alice-private-share\\exports\") in Source"}}),
    );
    run(
        &mut s,
        "expression.add",
        json!({"name": "Api", "expression": "Web.Contents(\"https://api.secret-corp.example/v1\", [ApiKeyName = \"k\", Headers = [Authorization = \"Bearer tok-SECRET-123\"]])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "textbox.add",
        json!({"page": page, "text": "Docs: https://wiki.secret-corp.example/page"}),
    );
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    run(&mut s, "file.save_as", json!({"path": src.join("Hub.pbip")}));
    let red = dir.join("red");
    std::fs::create_dir_all(&red).unwrap();
    let r = run(
        &mut s,
        "file.redact",
        json!({"path": src.join("Hub.pbip"), "out": red.join("Hub.pbip")}),
    );
    assert_eq!(r["verified"], false, "{r}");
    assert!(assert_found(&src, "fileserver-secret"));
    assert_clean(
        &red,
        &[
            "fileserver-secret",
            "alice-private-share",
            "secret-corp.example",
            "tok-SECRET-123",
        ],
    );
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": red.join("Hub.pbip")}));
    let rep = serde_json::to_string(back.report.as_ref().unwrap()).unwrap();
    assert!(
        rep.contains("redacted.invalid"),
        "the text box's link is a placeholder"
    );
}

#[test]
fn bad_parameters_are_errors() {
    let dir = TempDir::new("redact-bad");
    let mut s = Session::new();
    for p in [
        json!({}),
        json!({"path": 1, "out": "x.pbix"}),
        json!({"path": "a.pbix"}),
        json!({"path": "a.pbix", "out": "b.pbip"}),
        json!({"path": "a.pbip", "out": "b.pbix"}),
        json!({"path": "a.txt", "out": "b.txt"}),
        json!({"path": "a.pbix", "out": "a.pbix"}),
        json!({"path": dir.join("missing.pbix"), "out": dir.join("o.pbix")}),
        json!({"path": "", "out": ""}),
        json!({"path": "a.pbix", "out": "b.pbix", "data": "yes"}),
        json!({"path": "a.pbix", "out": "b.pbix", "extra": 1}),
    ] {
        assert!(s.execute("file.redact", &p).is_err(), "{p}");
    }
}

/// G104: the names an item access navigates to (`Source{[Name = "db"]}`, `{[Schema, Item]}`)
/// go with the queries, and the paths written in a sentence are placeholders.
#[test]
fn navigation_names_and_paths_in_sentences_are_redacted() {
    let dir = TempDir::new("redact-nav");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Nav"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Orders", "description": "Kept on C:\\Users\\Alice Secretname\\secret-exports\\q3.xlsx and on /home/alicesecret/drop for now",
            "partition": {"source_type": "m",
            "expression": "let Source = Sql.Databases(Server), Db = Source{[Name = \"NavSecretDb\"]}[Data], \
                T = Db{[Schema = \"secretschema\", Item = \"SecretOrders\"]}[Data], \
                O = Odbc.DataSource(\"dsn=x;uid=y\"), D2 = O{[Name = \"db\", Kind = \"Database\"]}[Data] in T"}}),
    );
    run(
        &mut s,
        "expression.add",
        json!({"name": "Server", "expression": "\"nav-host.corp\""}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "textbox.add",
        json!({"page": page, "text": "Source: \\\\filer-secret\\share\\q3.xlsx, refreshed daily"}),
    );
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    run(&mut s, "file.save_as", json!({"path": src.join("Nav.pbip")}));
    let red = dir.join("red");
    std::fs::create_dir_all(&red).unwrap();
    run(
        &mut s,
        "file.redact",
        json!({"path": src.join("Nav.pbip"), "out": red.join("Nav.pbip")}),
    );
    for secret in ["NavSecretDb", "secretschema", "SecretOrders", "filer-secret"] {
        assert!(assert_found(&src, secret), "the fixture holds `{secret}`");
    }
    assert_clean(
        &red,
        &[
            "NavSecretDb",
            "secretschema",
            "SecretOrders",
            "Alice Secretname",
            "secret-exports",
            "alicesecret",
            "filer-secret",
        ],
    );
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": red.join("Nav.pbip")}));
    let m = back.model.as_ref().unwrap();
    // the model's own names are not touched
    assert!(m.table("Orders").is_some());
}

/// G104: with `data`, Enter data rows, `#table` literal rows and calculated tables (their DAX
/// literals and stored text) hold placeholders; numbers stay.
#[test]
fn literal_data_and_calculated_tables_are_redacted_with_data() {
    let dir = TempDir::new("redact-literal");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Lit"}));
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Entered", "columns": ["Client", "Amount"],
            "rows": [["EnteredSecretClient", 12], ["Other client", 30]]}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Csv", "csv": "Who,N\nCsvSecretPerson,5\nNobody,6\n"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Calc", "dax": "DATATABLE(\"Name\", STRING, \"Rank\", INTEGER, {{\"CalcSecretName\", 1}, {\"Plain\", 2}})"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Copy", "dax": "DISTINCT(Entered[Client])"}),
    );
    let pbix = dir.join("Lit.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix}));
    let secrets = ["EnteredSecretClient", "CsvSecretPerson", "CalcSecretName"];
    for secret in secrets {
        assert!(assert_found(&pbix, secret), "the fixture holds `{secret}`");
    }
    let out = dir.join("Lit (data).pbix");
    let r = run(
        &mut s,
        "file.redact",
        json!({"path": pbix, "out": out, "data": true}),
    );
    assert_eq!(r["verified"], false, "{r}");
    assert_clean(&out, &secrets);
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": out}));
    for (table, rows_kept) in [("Entered", 2), ("Csv", 2), ("Calc", 2), ("Copy", 2)] {
        let page = rows(&mut back, table);
        assert_eq!(page["total_rows"], rows_kept, "{table}: {page}");
        assert!(page.to_string().contains("value_"), "{table}: {page}");
    }
    // numbers are kept, and the same text has the same placeholder in a query and in the data
    let typed = rows(&mut back, "Entered").to_string();
    assert!(typed.contains("12") && typed.contains("30"), "{typed}");
    let first = rows(&mut back, "Entered")["rows"][0].to_string();
    let first = first
        .split('"')
        .find(|x| x.starts_with("value_"))
        .unwrap()
        .to_string();
    assert!(rows(&mut back, "Copy").to_string().contains(&first));
    // the numbers are kept, and said to be
    assert!(listed(&r, "numbers", "Entered") && !listed(&r, "rows", ""), "{r}");
}

/// G104: a project copy keeps a `.pbi/cache.abf`, rebuilt from the redacted model (its text
/// values replaced with `data`).
#[test]
fn a_redacted_project_rebuilds_its_cache() {
    let dir = TempDir::new("redact-cache");
    let pbix = shop_pbix(&dir, false);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": pbix}));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).unwrap();
    run(&mut s, "file.save_as", json!({"path": src.join("Shop.pbip")}));
    let cache = |root: &Path| root.join("Shop.SemanticModel").join(".pbi").join("cache.abf");
    assert!(cache(&src).is_file());
    for (sub, data) in [("plain", false), ("data", true)] {
        let red = dir.join(sub);
        std::fs::create_dir_all(&red).unwrap();
        let r = run(
            &mut s,
            "file.redact",
            json!({"path": src.join("Shop.pbip"), "out": red.join("Shop.pbip"), "data": data}),
        );
        assert!(cache(&red).is_file(), "{r}");
        let extra: &[&str] = if data { &["Paris-Secret-City"] } else { &[] };
        assert_clean(&red, &[SECRETS, extra].concat());
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": red.join("Shop.pbip")}));
        let page = rows(&mut back, "Sales");
        assert_eq!(page["total_rows"], 3, "{page}");
        assert_eq!(page.to_string().contains("Paris-Secret-City"), !data, "{page}");
    }
}

/// The decompressed contents of a `DataMashup` part: its package's parts, the permissions, the
/// metadata XML and the metadata content's parts.
fn mashup_parts(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    use bicraft_pbix::mashup::{DataMashup, MashupMetadata};
    let dm = DataMashup::read(bytes).unwrap();
    let meta = MashupMetadata::read(&dm.metadata).unwrap();
    let mut out = vec![
        ("DataMashup permissions".to_string(), dm.permissions.clone()),
        ("DataMashup metadata XML".to_string(), meta.xml.clone()),
    ];
    for zip in [&dm.package, &meta.content] {
        for p in bicraft_opc::Package::read_bytes(zip).unwrap().parts {
            out.push((format!("DataMashup {}", p.name), p.data));
        }
    }
    out
}

/// A `DataMashup` part (the public [MS-QDEFF] layout) holding `section` as its
/// `Formulas/Section1.m` (UTF-8 with a BOM), and `metadata_xml`.
fn data_mashup(section: &str, metadata_xml: &str) -> Vec<u8> {
    use bicraft_pbix::mashup::{DataMashup, MashupMetadata};
    let mut pkg = bicraft_opc::Package::default();
    pkg.put(
        "[Content_Types].xml",
        b"<?xml version=\"1.0\" encoding=\"utf-8\"?><Types/>".to_vec(),
        false,
    );
    pkg.put(
        "Config/Package.xml",
        b"<?xml version=\"1.0\" encoding=\"utf-8\"?><Package><Culture>en-US</Culture></Package>".to_vec(),
        false,
    );
    pkg.put(
        "Formulas/Section1.m",
        bicraft_opc::encode_text(section, bicraft_opc::Encoding::Utf8Bom),
        false,
    );
    let mut content = bicraft_opc::Package::default();
    content.put("[Content_Types].xml", b"<Types/>".to_vec(), false);
    let meta = MashupMetadata {
        xml: metadata_xml.as_bytes().to_vec(),
        content: content.to_bytes().unwrap(),
        tail: vec![],
    };
    DataMashup {
        package: pkg.to_bytes().unwrap(),
        permissions: b"<?xml version=\"1.0\" encoding=\"utf-8\"?><PermissionList/>".to_vec(),
        metadata: meta.to_bytes().unwrap(),
        bindings: vec![7; 16],
        tail: vec![],
    }
    .to_bytes()
    .unwrap()
}

fn mashup_of(pbix: &Path) -> bicraft_pbix::mashup::DataMashup {
    let pkg = bicraft_opc::Package::open(pbix).unwrap();
    bicraft_pbix::mashup::DataMashup::read(&pkg.get("DataMashup").unwrap().data).unwrap()
}

fn section_of(pbix: &Path) -> String {
    let inner = bicraft_opc::Package::read_bytes(&mashup_of(pbix).package).unwrap();
    let (text, _) = bicraft_opc::decode_text(
        "Formulas/Section1.m",
        &inner.get("Formulas/Section1.m").unwrap().data,
    )
    .unwrap();
    text
}

/// G104, G876: a PBIX's `DataMashup` part (an older model's Power Query document) has the queries of the copy's
/// model and nothing else: none that is found only there, no permission, no setting, no binding.
#[test]
fn the_data_mashup_part_has_the_queries_of_the_copy() {
    let dir = TempDir::new("redact-mashup");
    let pbix = shop_pbix(&dir, false);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": pbix}));
    let m = s.model.as_ref().unwrap();
    let sales = m.table("Sales").unwrap().partitions[0]
        .expression
        .clone()
        .unwrap();
    let mut section = String::from("section Section1;\r\n\r\n");
    for e in &m.expressions {
        section.push_str(&format!("shared {} = {};\r\n\r\n", e.name, e.expression));
    }
    section.push_str(&format!("shared Sales = {sales};\r\n\r\n"));
    section.push_str(
        "shared Hidden = let Source = Sql.Database(\"mashup-only-host.corp\", \"MashupOnlyDb\"), \
         T = Source{[Schema = \"mashupschema\", Item = \"MashupOnlyOrders\"]}[Data] in T;\r\n\r\n\
         shared Cities = #table({\"City\"}, {{\"Paris-Secret-City\"}, {\"42\"}});\r\n",
    );
    let csv = dir.join("alice-private-share").join("sales.csv");
    let metadata = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><LocalPackageMetadataFile><Items><Item><ItemLocation>\
         <ItemType>Formula</ItemType><ItemPath>Section1/Sales</ItemPath></ItemLocation><StableEntries>\
         <Entry Type=\"Description\" Value=\"{}\" /></StableEntries></Item></Items></LocalPackageMetadataFile>",
        csv.display()
    );
    let mut pkg = bicraft_opc::Package::open(&pbix).unwrap();
    pkg.put("DataMashup", data_mashup(&section, &metadata), false);
    let src = dir.join("Mashup.pbix");
    std::fs::write(&src, pkg.to_bytes().unwrap()).unwrap();

    let only_here = [
        "mashup-only-host.corp",
        "MashupOnlyDb",
        "mashupschema",
        "MashupOnlyOrders",
    ];
    for secret in SECRETS.iter().chain(&only_here).chain(&["Paris-Secret-City"]) {
        assert!(assert_found(&src, secret), "the fixture holds `{secret}`");
    }
    for (sub, data) in [("plain", false), ("data", true)] {
        let out = dir.join(format!("{sub}.pbix"));
        let r = run(
            &mut s,
            "file.redact",
            json!({"path": src, "out": out, "data": data}),
        );
        assert_eq!(r["verified"], false, "{r}");
        let extra: &[&str] = if data { &["Paris-Secret-City"] } else { &[] };
        assert_clean(&out, &[SECRETS, &only_here, extra].concat());
        let doc = section_of(&out);
        assert!(doc.starts_with("section Section1;"), "{doc}");
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": out}));
        let bm = back.model.as_ref().unwrap();
        let q = bm.table("Sales").unwrap().partitions[0]
            .expression
            .clone()
            .unwrap();
        assert!(
            doc.contains(&format!("shared #\"Sales\" = {q};")),
            "{doc}\n---\n{q}"
        );
        for e in &bm.expressions {
            let member = format!("shared #\"{}\" = {};", e.name, e.expression);
            assert!(doc.contains(&member), "{member}: {doc}");
        }
        assert!(!doc.contains("Hidden") && !doc.contains("Cities"), "{doc}");
        let dm = mashup_of(&out);
        assert_eq!(dm.bindings, vec![0; 16]);
        let permissions = String::from_utf8(dm.permissions).unwrap();
        assert!(permissions.ends_with("<PermissionList />"), "{permissions}");
    }
}

/// G104: with `data`, the text literals of measures and calculated columns get the stored
/// data's placeholders (a filter on a value still finds its rows); `FORMAT`'s format is kept.
#[test]
fn measure_and_calculated_column_literals_are_redacted_with_data() {
    let dir = TempDir::new("redact-dax");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Dax"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Csv", "csv": "Who,N\nCsvSecretPerson,5\nNobody,6\n"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Csv", "name": "Secret N", "expression": "CALCULATE(SUM(Csv[N]), Csv[Who] = \"CsvSecretPerson\")"}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Csv", "name": "Flag", "data_type": "string",
            "expression": "IF(Csv[Who] = \"CsvSecretPerson\", \"MeasureSecretLabel\", FORMAT(Csv[N], \"Currency\"))"}),
    );
    let pbix = dir.join("Dax.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix}));
    let secrets = ["CsvSecretPerson", "MeasureSecretLabel"];
    for secret in secrets {
        assert!(assert_found(&pbix, secret), "the fixture holds `{secret}`");
    }
    let out = dir.join("red.pbix");
    run(
        &mut s,
        "file.redact",
        json!({"path": pbix, "out": out, "data": true}),
    );
    assert_clean(&out, &secrets);
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": out}));
    let t = back.model.as_ref().unwrap().table("Csv").unwrap().clone();
    let measure = &t.measures[0].expression;
    let flag = t.columns.iter().find(|c| c.name == "Flag").unwrap();
    let flag = flag.expression.clone().unwrap();
    assert!(flag.contains("\"Currency\""), "the format is kept: {flag}");
    assert!(measure.contains("\"value_"), "{measure}");
    let v = run(
        &mut back,
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"v\", [Secret N])"}),
    );
    assert!(v.to_string().contains('5'), "the filter still finds its row: {v}");
}

/// G624: on a server the copy is opened again by its path from the workspace's root, as the paths of every
/// command are, for each kind of file and in a folder of the root too.
#[test]
fn a_server_writes_a_redacted_copy_into_its_workspace() {
    let dir = TempDir::new("redact-server");
    shop_pbix(&dir, false);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": dir.join("Shop.pbix")}));
    run(&mut s, "file.save_as", json!({"path": dir.join("Shop.pbip")}));
    run(&mut s, "file.save_as", json!({"path": dir.join("model.bim")}));
    std::fs::create_dir_all(dir.join("shared")).unwrap();
    let mut server = Session::server(bicraft_engine::ServerConfig::new(dir.path()).unwrap());
    for (path, out) in [
        ("Shop.pbix", "Redacted.pbix"),
        ("Shop.pbix", "shared/Redacted.pbix"),
        ("Shop.pbip", "shared/Project.pbip"),
        ("model.bim", "redacted.bim"),
    ] {
        run(&mut server, "file.redact", json!({"path": path, "out": out}));
        assert_clean(&dir.join(out), SECRETS);
        run(&mut server, "file.open", json!({"path": out}));
    }
    // a trial says what it would replace, and writes nothing
    let tried = run(
        &mut server,
        "file.redact",
        json!({"path": "Shop.pbix", "dry_run": true}),
    );
    assert_eq!(tried["dry_run"], json!(true), "{tried}");
    // the root still holds: nothing is written beside it
    let outside = json!({"path": "Shop.pbix", "out": "../outside.pbix"});
    assert!(server.execute("file.redact", &outside).is_err());
}
