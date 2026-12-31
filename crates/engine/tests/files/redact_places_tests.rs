//! G104: made-up secrets in every place of a model.bim, a PBIT (with a `DataMashup`, bookmarks and
//! a custom visual), a TMDL project and a thin report: none survives, the objects of the model stay and
//! every byte of the report that is no secret, the copy opens with the same model and report, and a dry
//! run lists the same places and writes nothing.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::redact::tests::{left_out, listed};
use crate::tempdir::TempDir;
use bicraft_engine::Session;
use bicraft_opc::{Encoding, Package, decode_text, encode_text};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn redact(path: &Path, out: &Path) -> Value {
    run(
        &mut Session::new(),
        "file.redact",
        json!({"path": path, "out": out}),
    )
}

/// `new` is `old` with each secret replaced by something short, and nothing else changed.
fn same_but_secrets(what: &str, old: &str, new: &str, secrets: &[&str]) {
    let mut rest = old;
    let mut at = 0usize;
    let mut first = true;
    loop {
        let cut = secrets
            .iter()
            .filter_map(|s| rest.find(s).map(|i| (i, std::cmp::Reverse(s.len()))))
            .min();
        let piece = cut.map_or(rest, |(i, _)| &rest[..i]);
        let found = new[at..]
            .find(piece)
            .unwrap_or_else(|| panic!("{what}: `{piece}` changed in\n{new}"));
        assert!(
            if first { found == 0 } else { found <= 60 },
            "{what}: more than a secret changed before `{piece}`:\n{new}"
        );
        first = false;
        at += found + piece.len();
        match cut {
            Some((i, len)) => rest = &rest[i + len.0..],
            None => break,
        }
    }
    assert!(new.len() - at <= 60, "{what}: text added at the end");
}

const BIM_SECRETS: &[&str] = &[
    "Data Source=legacy-host;Initial Catalog=LegacyDb;User ID=svc-legacy;Password=legacy-pw-1",
    "CORP\\\\svc-legacy",
    "legacy-pw-1",
    "structured-host.corp",
    "StructuredDb",
    "struct-user-7",
    "struct-pw-7",
    "annotation-key-77",
    "nested-token-88",
    "extended-secret-99",
    "ana.member@corp.example",
    "rls.user@corp.example",
    "let-host.corp",
    "pw1",
    "prod-param-host",
    "dev-param-host",
    "old-host.corp",
    "comment-pw-5",
    "sas-sig-123",
    "desc-pw-42",
    "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJtYWRlLXVwIn0.c2lnbmF0dXJl",
    "help.desk@corp.example",
];

/// A model.bim with odd but valid formatting.
fn bim() -> String {
    r#"{
  "name" : "Shop",   "compatibilityLevel": 1567,
	"model": { "culture": "en-US", "defaultPowerBIDataSourceVersion": "powerBI_V3",
    "dataSources": [
      {"name": "Legacy", "connectionString": "Data Source=legacy-host;Initial Catalog=LegacyDb;User ID=svc-legacy;Password=legacy-pw-1",
       "impersonationMode": "impersonateAccount", "account": "CORP\\svc-legacy", "password": "legacy-pw-1"},
      {"type": "structured", "name": "Struct", "connectionDetails": {"protocol": "tds", "address": {"server": "structured-host.corp", "database": "StructuredDb"}},
       "credential": {"AuthenticationKind": "UsernamePassword", "kind": "SQL", "Username": "struct-user-7", "Password": "struct-pw-7", "EncryptConnection": true}}
    ],
    "tables": [
      {"name": "Shop", "lineageTag": "3f1c0000-0000-4000-8000-000000000001",
       "description": "Loaded with password=desc-pw-42 by help.desk@corp.example",
       "columns": [ {"name": "City", "dataType": "string", "sourceColumn": "City", "formatString": "\u0041"} ],
       "partitions": [ {"name": "Shop", "mode": "import", "source": {"type": "m", "expression": [
           "let  // was Sql.Database(\"old-host.corp\", \"x\"), password = \"comment-pw-5\"",
           "    host = \"let-host.corp\",",
           "    Source = Sql.Database(host, \"Shop\", [User = \"sa1\",  Password = \"pw1\"]),",
           "    Other = Web.Contents(ParamHost & \"?sv=1&sig=sas-sig-123\"),",
           "    Kept = Table.SelectRows(Source, each [City] <> \"pw1 street\")",
           "in",
           "    Kept" ]}} ],
       "measures": [ {"name": "Rows", "expression": "COUNTROWS ( Shop )  -- eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJtYWRlLXVwIn0.c2lnbmF0dXJl"},
                     {"name": "Plain", "expression": [ "VAR x = 1", "", "RETURN x" ]} ],
       "annotations": [ {"name": "Vendor_ApiKey", "value": "annotation-key-77"},
                        {"name": "Vendor_Setup", "value": "{\"a\":1, \"accessToken\":\"nested-token-88\"}"},
                        {"name": "PBI_ResultType", "value": "Table"} ]}
    ],
    "expressions": [ {"name": "ParamHost", "kind": "m",
       "expression": "\"prod-param-host\" meta [IsParameterQuery=true, List={\"dev-param-host\", \"prod-param-host\"}, DefaultValue=\"dev-param-host\", Type=\"Text\"]"} ],
    "roles": [ {"name": "Readers", "modelPermission": "read",
       "members": [ {"memberName": "ana.member@corp.example", "identityProvider": "AzureAD"} ],
       "tablePermissions": [ {"name": "Shop", "filterExpression": "USERPRINCIPALNAME() = \"rls.user@corp.example\""} ]} ],
    "annotations": [ {"name": "PBI_QueryOrder", "value": "[\"Shop\",\"ParamHost\"]"} ],
    "extendedProperties": [ {"type": "string", "name": "clientSecret", "value": "extended-secret-99"} ]
  }
}
"#
    .replace('\n', "\r\n")
}

/// What a dry run and a run say of the same file: the same placeholders at the same places, no
/// original value.
fn dry_run_says_the_same(path: &Path, done: &Value, secrets: &[&str]) {
    let folder = path.parent().unwrap();
    let count = || std::fs::read_dir(folder).unwrap().count();
    let before = count();
    let dry = run(
        &mut Session::new(),
        "file.redact",
        // (under the name the copy has: the places of a project's files begin with it)
        json!({"path": path, "out": done["out"], "dry_run": true}),
    );
    assert_eq!(count(), before, "a dry run writes nothing");
    assert!(dry["check"]["kept_count"].as_u64().unwrap() > 0, "{dry}");
    assert_eq!(dry["check"], done["check"]);
    assert_eq!(dry["verified"], false);
    assert_eq!(dry["placeholders"], done["placeholders"]);
    assert_eq!(dry["removed_parts"], done["removed_parts"]);
    assert_eq!(dry["left_out"], done["left_out"]);
    assert_eq!(
        (dry["dry_run"].as_bool(), dry["out"].is_null()),
        (Some(true), true)
    );
    for p in dry["placeholders"].as_array().unwrap() {
        assert!(p["count"].as_u64().unwrap() > 0, "no place for {p}");
        assert!(!p["places"].as_array().unwrap().is_empty(), "{p}");
    }
    for s in secrets {
        assert!(!dry.to_string().contains(s), "the dry run says `{s}`");
        assert!(!done.to_string().contains(s), "the run says `{s}`");
    }
}

/// The queries, the descriptions, the comments and the tools' notes are out; the objects, their settings and
/// their formulas are those of the source.
#[test]
fn a_model_bim_keeps_its_objects() {
    let dir = TempDir::new("redact-bim");
    let src = dir.join("model.bim");
    let text = bim();
    std::fs::write(&src, &text).unwrap();
    for s in BIM_SECRETS {
        assert!(text.contains(s), "the fixture holds `{s}`");
    }
    let out = dir.join("red.bim");
    let r = redact(&src, &out);
    let new = std::fs::read_to_string(&out).unwrap();
    for s in BIM_SECRETS
        .iter()
        .chain(&["sa1", "Vendor_", "clientSecret", "Loaded with"])
    {
        assert!(!new.contains(s), "`{s}` survives:\n{new}");
    }
    for (code, n) in [
        ("queries", 2),
        ("comments", 1),
        ("descriptions", 1),
        ("annotations", 3),
    ] {
        assert_eq!(left_out(&r, code), n, "{code}: {r}");
    }
    // how the source signs in is no secret, and Power BI's own notes are kept
    for kept in [
        "\"UsernamePassword\"",
        "impersonateAccount",
        "PBI_ResultType",
        "PBI_QueryOrder",
    ] {
        assert!(new.contains(kept), "{kept}: {new}");
    }
    let (mut before, mut back) = (Session::new(), Session::new());
    run(&mut before, "file.open", json!({"path": src}));
    run(&mut back, "file.open", json!({"path": out}));
    let (a, b) = (before.model.as_ref().unwrap(), back.model.as_ref().unwrap());
    let (x, y) = (a.table("Shop").unwrap(), b.table("Shop").unwrap());
    assert_eq!(x.columns, y.columns);
    assert_eq!(
        y.partitions[0].expression.as_deref(),
        Some("#table(type table [#\"City\" = text], {})")
    );
    assert_eq!(y.measures[0].expression, "COUNTROWS ( Shop )");
    assert_eq!(x.measures[1], y.measures[1]);
    assert_eq!(b.expressions[0].name, "ParamHost");
    assert_eq!(
        a.roles[0].table_permissions.len(),
        b.roles[0].table_permissions.len()
    );
    // `pw1` is a piece of other texts
    let kept: Vec<&str> = BIM_SECRETS.iter().copied().filter(|s| *s != "pw1").collect();
    dry_run_says_the_same(&src, &r, &kept);
}

/// Without anything to leave out, the copy is the same model.
#[test]
fn a_model_without_a_secret_stays_the_same() {
    let dir = TempDir::new("redact-none");
    let src = dir.join("a.bim");
    let text = "{\"name\":\"A\",\r\n \"compatibilityLevel\":1567, \"model\":{\"tables\":[{\"name\":\"T\",\"columns\":[{\"name\":\"C\\u0041\",\"dataType\":\"string\"}],\"partitions\":[{\"name\":\"T\",\"source\":{\"type\":\"m\",\"expression\":\"#table({\\\"CA\\\"}, {})\"}}]}]}}";
    std::fs::write(&src, text).unwrap();
    let r = redact(&src, &dir.join("b.bim"));
    assert_eq!(r["redacted"], 0, "{r}");
    let model = |p: &Path| {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": p}));
        s.model.clone().unwrap()
    };
    let (mut a, b) = (model(&src), model(&dir.join("b.bim")));
    a.tables[0].partitions[0].expression = Some("#table(type table [#\"CA\" = text], {})".into());
    assert_eq!(a, b);
}

const MASHUP_SECRETS: &[&str] = &["mashup-host.corp", "perm-host.corp", "meta.owner@corp.example"];
const REPORT_SECRETS: &[&str] = &[
    "pk.eyJ1IjoibWFkZS11cCIsImEiOiJ4eXoifQ.AbCdEf123456",
    "visual-secret-31",
    "visual-pw-32",
    "bookmark.user@corp.example",
    "bookmark-token-33",
    "https://intranet.corp.example/wiki",
    "settings-key-34",
    "svg-host.corp.example",
];

fn data_mashup() -> Vec<u8> {
    use bicraft_pbix::mashup::{DataMashup, MashupMetadata};
    let mut pkg = Package::default();
    pkg.put("[Content_Types].xml", b"<Types/>".to_vec(), false);
    pkg.put(
        "Config/Package.xml",
        b"<Package><Culture>en-US</Culture></Package>".to_vec(),
        false,
    );
    pkg.put(
        "Formulas/Section1.m",
        b"section Section1;\r\n\r\nshared Host = \"mashup-host.corp\";\r\nshared Q = Sql.Database(Host, \"Shop\");\r\n".to_vec(),
        false,
    );
    let mut content = Package::default();
    content.put("[Content_Types].xml", b"<Types/>".to_vec(), false);
    let meta = MashupMetadata {
        xml: b"<LocalPackageMetadataFile><Items><Item><ItemLocation><ItemPath>Section1/Q</ItemPath></ItemLocation><StableEntries><Entry Type=\"Owner\" Value=\"meta.owner@corp.example\" /></StableEntries></Item></Items></LocalPackageMetadataFile>".to_vec(),
        content: content.to_bytes().unwrap(),
        tail: vec![],
    };
    DataMashup {
        package: pkg.to_bytes().unwrap(),
        permissions: b"<PermissionList><Permission><Path>https://perm-host.corp/api</Path></Permission></PermissionList>".to_vec(),
        metadata: meta.to_bytes().unwrap(),
        bindings: vec![7; 16],
        tail: vec![],
    }
    .to_bytes()
    .unwrap()
}

fn text_literal(v: &str) -> Value {
    json!({"expr": {"Literal": {"Value": format!("'{v}'")}}})
}

/// A legacy report: settings of a custom visual, a bookmark and texts, kept as JSON in strings.
fn layout() -> String {
    let visual = json!({"name": "v1", "layouts": [{"id": 0, "position": {"x": 10.0, "y": 0, "width": 300, "height": 200}}],
        "singleVisual": {"visualType": "mapThing0123", "objects": {
            "settings": [{"properties": {"mapboxAccessToken": text_literal("pk.eyJ1IjoibWFkZS11cCIsImEiOiJ4eXoifQ.AbCdEf123456"),
                "clientSecret": text_literal("visual-secret-31"), "showPassword": {"expr": {"Literal": {"Value": "true"}}},
                "apiKey": {"expr": {"Column": {"Expression": {"SourceRef": {"Entity": "Shop"}}, "Property": "City"}}}}}],
            "saved": [{"properties": {"state": text_literal("{\"user\":\"x\",\"dbPassword\":\"visual-pw-32\"}")}}]},
            "vcObjects": {"title": [{"properties": {"text": text_literal("See https://intranet.corp.example/wiki.")}}]}}});
    let config = json!({"version": "5.50", "bookmarks": [{"displayName": "B1", "name": "Bookmark1", "explorationState": {
        "version": "1.3", "activeSection": "ReportSection1", "filters": {"byExpr": [{"name": "F1", "type": "Categorical",
        "filter": {"Where": [{"Condition": {"In": {"Values": [[{"Literal": {"Value": "'bookmark.user@corp.example'"}}]]}}}]}}]},
        "sections": {"ReportSection1": {"visualContainers": {"v1": {"singleVisual": {"visualType": "mapThing0123",
        "objects": {"merge": {"settings": [{"properties": {"refreshToken": text_literal("bookmark-token-33")}}]}}}}}}}}}]});
    let doc = json!({"id": 0, "sections": [{"id": 0, "name": "ReportSection1", "displayName": "Page 1", "filters": "[]", "ordinal": 0,
        "visualContainers": [{"x": 10.0, "y": 0, "z": 0, "width": 300, "height": 200, "config": visual.to_string(), "filters": "[]"}],
        "config": "{}", "displayOption": 1, "width": 1280, "height": 720}],
        "config": config.to_string(), "layoutOptimization": 0,
        "resourcePackages": [{"resourcePackage": {"name": "SharedResources", "type": 2, "disabled": false,
            "items": [{"type": 202, "path": "BaseThemes/Base.json", "name": "Base"}]}}]});
    // a spelling BIcraft's own writer would not give
    doc.to_string()
        .replace("\"id\":0", "\"id\" : 0")
        .replace("Page 1", "Page\\u00201")
}

const CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"json\" ContentType=\"\" /><Override PartName=\"/Version\" ContentType=\"\" /><Override PartName=\"/DataMashup\" ContentType=\"\" /><Override PartName=\"/SecurityBindings\" ContentType=\"\" /><Override PartName=\"/DataModelSchema\" ContentType=\"\" /><Override PartName=\"/Report/Layout\" ContentType=\"\" /></Types>";

/// A PBIT built part by part.
fn pbit(path: &Path) {
    let wide = |s: &str| encode_text(s, Encoding::Utf16Le);
    let mut p = Package::default();
    p.put("Version", wide("1.28"), false);
    p.put("[Content_Types].xml", CONTENT_TYPES.as_bytes().to_vec(), false);
    p.put("DataMashup", data_mashup(), false);
    p.put("DataModelSchema", wide(&bim()), false);
    p.put("Report/Layout", wide(&layout()), false);
    p.put(
        "Settings",
        wide(r#"{"Version": 4, "ReportSettings": {}, "vendorApiKey": "settings-key-34"}"#),
        false,
    );
    p.put(
        "Metadata",
        wide(r#"{"Version":5,"AutoCreatedRelationships":[],"CreatedFrom":"Cloud"}"#),
        false,
    );
    p.put(
        "Report/StaticResources/RegisteredResources/logo.png",
        b"\x89PNG\r\n\x1a\nnot a real picture".to_vec(),
        false,
    );
    p.put(
        "Report/StaticResources/RegisteredResources/pin.svg",
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><image href=\"https://svg-host.corp.example/p.png\"/></svg>".to_vec(),
        false,
    );
    p.put(
        "Report/CustomVisuals/mapThing0123/package.json",
        br#"{"visual":{"name":"mapThing","supportUrl":"https://intranet.corp.example/wiki"},"author":{"email":"maker@visual.example"}}"#.to_vec(),
        false,
    );
    p.put(
        "Report/CustomVisuals/mapThing0123/resources/mapThing.js",
        b"var help = \"https://intranet.corp.example/wiki\";".to_vec(),
        false,
    );
    p.put("SecurityBindings", vec![1, 0, 0, 0, 9, 9, 9], false);
    std::fs::write(path, p.to_bytes().unwrap()).unwrap();
}

#[test]
fn a_template_is_clean_in_every_part_and_keeps_the_rest() {
    let dir = TempDir::new("redact-pbit");
    let src = dir.join("Shop.pbit");
    pbit(&src);
    let out = dir.join("red.pbit");
    let r = redact(&src, &out);
    assert_eq!(r["removed_parts"], json!(["SecurityBindings"]));
    let (a, b) = (Package::open(&src).unwrap(), Package::open(&out).unwrap());
    let names = |p: &Package| p.parts.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
    let mut left = names(&a);
    left.retain(|n| n != "SecurityBindings");
    assert_eq!(left, names(&b), "the same parts in the same order");
    let ct = String::from_utf8(b.get("[Content_Types].xml").unwrap().data.clone()).unwrap();
    assert!(
        !ct.contains("SecurityBindings") && ct.contains("/DataMashup"),
        "{ct}"
    );
    // parts without a secret, the custom visual's own code included: the same bytes
    for n in [
        "Version",
        "Metadata",
        "Report/StaticResources/RegisteredResources/logo.png",
        "Report/CustomVisuals/mapThing0123/package.json",
        "Report/CustomVisuals/mapThing0123/resources/mapThing.js",
    ] {
        assert_eq!(a.get(n).unwrap().data, b.get(n).unwrap().data, "{n}");
    }
    let text = |p: &Package, n: &str| decode_text(n, &p.get(n).unwrap().data).unwrap().0;
    let secrets: Vec<&str> = [BIM_SECRETS, REPORT_SECRETS].concat();
    for n in [
        "Report/Layout",
        "Settings",
        "Report/StaticResources/RegisteredResources/pin.svg",
    ] {
        let (old, new) = (text(&a, n), text(&b, n));
        for s in &secrets {
            assert!(!new.contains(s), "`{s}` survives in {n}: {new}");
        }
        let whole = ["https://svg-host.corp.example/p.png"];
        same_but_secrets(n, &old, &new, &[&secrets[..], &whole].concat());
    }
    // a setting bound to a field, and one that is no text, are kept
    let new = text(&b, "Report/Layout");
    assert!(
        new.contains("showPassword") && new.contains(r#"\"Property\":\"City\""#),
        "{new}"
    );
    assert!(new.contains("Page\\u00201"), "spellings are kept");
    assert!(
        new.contains("\"path\":\"BaseThemes/Base.json\""),
        "a resource's path is no secret"
    );
    // the DataMashup: the queries of the copy's model alone
    let dm = bicraft_pbix::mashup::DataMashup::read(&b.get("DataMashup").unwrap().data).unwrap();
    let meta = bicraft_pbix::mashup::MashupMetadata::read(&dm.metadata).unwrap();
    let section = Package::read_bytes(&dm.package).unwrap();
    let section = String::from_utf8(section.get("Formulas/Section1.m").unwrap().data.clone()).unwrap();
    let parts = [
        String::from_utf8(dm.permissions.clone()).unwrap(),
        String::from_utf8(meta.xml).unwrap(),
        section.clone(),
    ];
    for s in MASHUP_SECRETS {
        assert!(parts.iter().all(|p| !p.contains(s)), "`{s}` survives: {parts:?}");
    }
    assert!(
        !section.contains("shared"),
        "its two queries are none of the model's: {section}"
    );
    // what is kept unread is said
    for (code, place) in [
        ("picture", "logo.png"),
        ("picture", "pin.svg"),
        ("visual_code", "CustomVisuals/mapThing0123"),
        ("report_text", "Page 1"),
    ] {
        assert!(listed(&r, code, place), "{code} {place}: {r}");
    }

    let mut back = Session::new();
    let opened = run(&mut back, "file.open", json!({"path": out}));
    assert_eq!(opened["report"]["visuals"], 1, "{opened}");
    let mut before = Session::new();
    run(&mut before, "file.open", json!({"path": src}));
    let (x, y) = (before.report.as_ref().unwrap(), back.report.as_ref().unwrap());
    assert_eq!(x.pages[0].visuals[0].position, y.pages[0].visuals[0].position);
    dry_run_says_the_same(
        &src,
        &r,
        &[&secrets[..], MASHUP_SECRETS]
            .concat()
            .into_iter()
            .filter(|s| *s != "pw1")
            .collect::<Vec<_>>(),
    );
}

/// A visual's code is a published program, but a password of this file found in it stops the
/// copy.
#[test]
fn a_credential_in_a_visuals_code_stops_the_copy() {
    let dir = TempDir::new("redact-code");
    let src = dir.join("Shop.pbit");
    pbit(&src);
    let mut p = Package::open(&src).unwrap();
    p.put(
        "Report/CustomVisuals/mapThing0123/resources/mapThing.js",
        b"var k = 'visual-secret-31';".to_vec(),
        false,
    );
    std::fs::write(&src, p.to_bytes().unwrap()).unwrap();
    let out = dir.join("red.pbit");
    let e = Session::new()
        .execute("file.redact", &json!({"path": src, "out": out}))
        .unwrap_err();
    assert!(
        e.contains("credential survives") && e.contains("mapThing.js"),
        "{e}"
    );
    assert!(!e.contains("visual-secret-31") && !out.exists(), "{e}");
}

fn write(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// A TMDL project written by hand.
fn project(root: &Path) -> PathBuf {
    write(
        root,
        "Shop.pbip",
        "{\n  \"version\": \"1.0\",\n  \"artifacts\": [ {\"report\": {\"path\": \"Shop.Report\"}} ],\n  \"settings\": {}\n}",
    );
    write(
        root,
        "Shop.SemanticModel/definition.pbism",
        "{ \"version\": \"4.2\",  \"settings\": {} }",
    );
    write(
        root,
        "Shop.SemanticModel/.platform",
        "{ \"metadata\": {\"type\": \"SemanticModel\", \"displayName\": \"Shop\"},\r\n \"config\": {\"version\": \"2.0\", \"logicalId\": \"00000000-0000-0000-0000-000000000001\"} }",
    );
    write(
        root,
        "Shop.SemanticModel/.pbi/localSettings.json",
        "{\"userConsent\": \"machine-state-55\"}",
    );
    write(
        root,
        "Shop.SemanticModel/definition/database.tmdl",
        "database\n\tcompatibilityLevel: 1601\n\n",
    );
    write(
        root,
        "Shop.SemanticModel/definition/model.tmdl",
        "model Model\n\tculture: en-US\n\n\tannotation Vendor_ApiKey = tmdl-key-51\n\nref table City\nref table Shop\n",
    );
    write(
        root,
        "Shop.SemanticModel/definition/tables/City.tmdl",
        "table City\n\n\tcolumn   Name\n\t\tdataType: string\n\t\tsourceColumn: Name\n\n\tpartition City = m\n\t\tsource = #table({\"Name\"}, {{\"Lyon\"}})\n\n",
    );
    write(
        root,
        "Shop.SemanticModel/definition/tables/Shop.tmdl",
        "/// Ask tmdl.owner@corp.example,   or see \\\\tmdl-filer\\share\\how to.docx\r\ntable Shop\r\n\r\n\tcolumn 'Order  Id'\r\n\t\tdataType: int64\r\n\t\tsourceColumn: Order  Id\r\n\r\n\tpartition Shop = m\r\n\t\tmode: import\r\n\t\tsource =\r\n\t\t\t\tlet\r\n\t\t\t\t    // odd   spacing kept\r\n\t\t\t\t    pwd = \"p9\",\r\n\t\t\t\t    Source = Sql.Database(\"tmdl-host.corp\", \"Shop\", [Password = pwd]),\r\n\r\n\t\t\t\t    T = Source{[Schema=\"dbo\",Item=\"Shop\"]}[Data]\r\n\t\t\t\tin\r\n\t\t\t\t    T\r\n\r\n",
    );
    write(
        root,
        "Shop.SemanticModel/definition/expressions.tmdl",
        "expression Base = \"https://tmdl-api.corp.example/v1\" meta [IsParameterQuery=true, Type=\"Text\", IsParameterQueryRequired=true]\n\tlineageTag: 5a1c0000-0000-4000-8000-000000000001\n\n",
    );
    write(
        root,
        "Shop.SemanticModel/definition/roles/R.tmdl",
        "role R\n\tmodelPermission: read\n\n\ttablePermission Shop = USERPRINCIPALNAME() = \"tmdl.rls@corp.example\"\n\n\tmember 'tmdl.member@corp.example'\n\n",
    );
    write(
        root,
        "Shop.Report/definition.pbir",
        "{ \"version\": \"4.0\", \"datasetReference\": { \"byPath\": { \"path\": \"../Shop.SemanticModel\" } } }",
    );
    write(
        root,
        "Shop.Report/definition/version.json",
        "{\"version\": \"2.0.0\"}",
    );
    write(
        root,
        "Shop.Report/definition/report.json",
        "{\n  \"themeCollection\": {},\n  \"annotations\": [ {\"name\": \"vendorSecret\", \"value\": \"report-secret-52\"} ]\n}",
    );
    write(
        root,
        "Shop.Report/definition/pages/pages.json",
        "{\"pageOrder\": [\"p1\"], \"activePageName\": \"p1\"}",
    );
    write(
        root,
        "Shop.Report/definition/pages/p1/page.json",
        "{\"name\": \"p1\",  \"displayName\": \"First\", \"displayOption\": \"FitToPage\", \"height\": 720, \"width\": 1280}",
    );
    write(
        root,
        "Shop.Report/StaticResources/RegisteredResources/a.bin",
        "\u{0}raw",
    );
    root.join("Shop.pbip")
}

const TMDL_SECRETS: &[&str] = &[
    "tmdl-key-51",
    "tmdl.owner@corp.example",
    "\\\\tmdl-filer\\share\\how to.docx",
    "\\\\tmdl-filer\\share\\how",
    "tmdl-host.corp",
    "https://tmdl-api.corp.example/v1",
    "tmdl.rls@corp.example",
    "tmdl.member@corp.example",
    "report-secret-52",
    "machine-state-55",
];

/// The model's files are written again; every byte of the others that is no secret stays.
#[test]
fn a_tmdl_project_keeps_its_objects_and_its_report() {
    let dir = TempDir::new("redact-tmdl");
    let src_dir = dir.join("src");
    let src = project(&src_dir);
    let out_dir = dir.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let out = out_dir.join("Shared.pbip");
    let r = redact(&src, &out);
    let read = |root: &Path, rel: &str| std::fs::read_to_string(root.join(rel)).unwrap();
    for (rel, same) in [
        ("SemanticModel/definition.pbism", true),
        ("Report/definition/version.json", true),
        ("Report/definition/pages/pages.json", true),
        ("Report/definition/pages/p1/page.json", true),
        ("Report/StaticResources/RegisteredResources/a.bin", true),
        ("Report/definition/report.json", false),
    ] {
        let old = read(&src_dir, &format!("Shop.{rel}"));
        let new = read(&out_dir, &format!("Shared.{rel}"));
        if same {
            assert_eq!(old, new, "{rel}");
        } else {
            same_but_secrets(rel, &old, &new, &["vendorSecret", "report-secret-52"]);
        }
    }
    for rel in ["model", "expressions", "roles/R", "tables/Shop", "tables/City"] {
        let new = read(&out_dir, &format!("Shared.SemanticModel/definition/{rel}.tmdl"));
        for s in TMDL_SECRETS.iter().chain(&["p9", "dbo", "odd   spacing"]) {
            assert!(!new.contains(s), "`{s}` survives in {rel}: {new}");
        }
    }
    let table = read(&out_dir, "Shared.SemanticModel/definition/tables/Shop.tmdl");
    assert!(table.contains("column 'Order  Id'"), "{table}");
    // the rows that a query writes itself stay with it when the file has them nowhere else, and are said to
    let city = read(&out_dir, "Shared.SemanticModel/definition/tables/City.tmdl");
    assert!(city.contains("Lyon") && listed(&r, "rows", "City"), "{city}\n{r}");
    assert!(listed(&r, "part_unknown", "a.bin"), "{r}");
    // the copy's own name, and nothing of the machine
    assert!(read(&out_dir, "Shared.pbip").contains("\"path\": \"Shared.Report\""));
    assert!(read(&out_dir, "Shared.Report/definition.pbir").contains("../Shared.SemanticModel"));
    assert!(read(&out_dir, "Shared.SemanticModel/.platform").contains("\"displayName\": \"Shared\"},\r\n"));
    assert!(!out_dir.join("Shared.SemanticModel/.pbi").exists());
    let mut back = Session::new();
    let opened = run(&mut back, "file.open", json!({"path": out}));
    assert_eq!(opened["report"]["pages"], 1, "{opened}");
    assert!(back.model.as_ref().unwrap().table("Shop").is_some());
    dry_run_says_the_same(&src, &r, TMDL_SECRETS);
    // never over a project
    assert!(
        Session::new()
            .execute("file.redact", &json!({"path": src, "out": out}))
            .is_err()
    );
}

/// A report on a published model has no model of its own: its connection goes.
#[test]
fn a_thin_reports_connection_is_redacted() {
    let dir = TempDir::new("redact-thin");
    let src = dir.join("Thin.pbix");
    pbit(&src);
    let mut p = Package::open(&src).unwrap();
    p.parts
        .retain(|x| x.name != "DataModelSchema" && x.name != "DataMashup");
    let connection = "Data Source=powerbi://api.powerbi.com/v1.0/myorg/Secret Workspace;Initial Catalog=SecretSet;Access Mode=readonly";
    p.put(
        "Connections",
        json!({"Version": 1, "Connections": [{"Name": "EntityDataSource", "ConnectionString": connection,
            "ConnectionType": "pbiServiceLive", "PbiModelDatabaseName": "secret-dataset-id"}]})
        .to_string()
        .into_bytes(),
        false,
    );
    std::fs::write(&src, p.to_bytes().unwrap()).unwrap();
    let out = dir.join("red.pbix");
    let r = redact(&src, &out);
    let b = Package::open(&out).unwrap();
    let c = String::from_utf8(b.get("Connections").unwrap().data.clone()).unwrap();
    for s in ["Secret Workspace", "SecretSet", "secret-dataset-id"] {
        assert!(!c.contains(s), "{c}");
    }
    assert!(
        c.contains("pbiServiceLive") && c.contains("EntityDataSource"),
        "{c}"
    );
    assert_eq!(r["verified"], false);
}

/// Hostile files: an error or a clean copy, never a panic, and nothing left behind on an error.
#[test]
fn hostile_files_are_refused_or_copied() {
    let dir = TempDir::new("redact-hostile");
    let good = dir.join("Shop.pbit");
    pbit(&good);
    let bytes = std::fs::read(&good).unwrap();
    let deep = format!("{}1{}", "[".repeat(5000), "]".repeat(5000));
    let wide = |s: &str| encode_text(s, Encoding::Utf16Le);
    let mut cases: Vec<Vec<u8>> = vec![bytes[..bytes.len() / 2].to_vec(), b"PK\x03\x04junk".to_vec()];
    for (name, data) in [
        ("DataMashup", vec![0, 0, 0, 0, 255, 255, 255, 255]),
        ("Settings", wide(&deep)),
        ("Settings", wide(&"password=\"".repeat(20_000))),
        ("Settings", wide(&"a@".repeat(50_000))),
        (
            "DataModelSchema",
            wide(
                "{\"model\": {\"tables\": [{\"name\": \"T\"}, {\"name\": \"T\", \"name\": \"https://twice.example/x\"}]}}",
            ),
        ),
    ] {
        let mut p = Package::open(&good).unwrap();
        p.put(name, data, false);
        cases.push(p.to_bytes().unwrap());
    }
    for (i, c) in cases.iter().enumerate() {
        let src = dir.join(format!("h{i}.pbit"));
        std::fs::write(&src, c).unwrap();
        let out = dir.join(format!("o{i}.pbit"));
        let r = Session::new().execute("file.redact", &json!({"path": src, "out": out}));
        assert_eq!(r.is_ok(), out.exists(), "case {i}: {r:?}");
        if let Err(e) = r {
            assert!(!e.contains("panic"), "case {i}: {e}");
        }
    }
}

/// Two names the secrets touch but do not own: a table named like its database, and the path of a
/// theme in a legacy report.
#[test]
fn names_that_are_no_secret_are_kept() {
    let dir = TempDir::new("redact-names");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M"}));
    let m = "let Source = Sql.Database(\"names-host.corp\", \"Orders\") in Source";
    run(
        &mut s,
        "table.add",
        json!({"name": "Orders", "partition": {"source_type": "m", "expression": m}}),
    );
    let pbit = dir.join("M.pbit");
    run(&mut s, "file.save_as", json!({"path": pbit}));
    let mut p = Package::open(&pbit).unwrap();
    p.parts.retain(|x| !x.name.starts_with("Report/"));
    let layout = r#"{"id":0,"sections":[],"config":"{}","resourcePackages":[{"resourcePackage":{"name":"SharedResources","type":2,"items":[{"type":202,"path":"BaseThemes/Base.json","name":"Base"}],"disabled":false}}]}"#;
    p.put("Report/Layout", encode_text(layout, Encoding::Utf16Le), false);
    std::fs::write(&pbit, p.to_bytes().unwrap()).unwrap();
    let out = dir.join("red.pbit");
    redact(&pbit, &out);
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": out}));
    let names: Vec<&str> = back
        .model
        .as_ref()
        .unwrap()
        .tables
        .iter()
        .map(|t| t.name.as_str())
        .collect();
    assert_eq!(names, ["Orders"]);
    let b = Package::open(&out).unwrap();
    let kept = decode_text("Layout", &b.get("Report/Layout").unwrap().data)
        .unwrap()
        .0;
    assert_eq!(kept, layout);
}

/// A place is said by the names of the properties that lead to it, and a name may hold a value
/// that is replaced elsewhere: the answer shows its placeholder there too.
#[test]
fn a_place_never_shows_a_value() {
    let dir = TempDir::new("redact-place-names");
    let src = dir.join("Shop.pbit");
    let link = "https://key-host.corp.example/a";
    let mut p = Package::default();
    p.put("DataModelSchema", encode_text(&bim(), Encoding::Utf16Le), false);
    p.put(
        "Settings",
        json!({"help": link, link: {"apiKey": "settings-key-34"}})
            .to_string()
            .into_bytes(),
        false,
    );
    std::fs::write(&src, p.to_bytes().unwrap()).unwrap();
    let r = run(
        &mut Session::new(),
        "file.redact",
        json!({"path": src, "dry_run": true}),
    );
    let said = r["placeholders"].to_string();
    assert!(said.contains("Settings: help"), "{said}");
    assert!(
        said.contains(".apiKey") && !said.contains(link),
        "a value shows in a place: {said}"
    );
}

/// A table's query in the source's own language goes too, in M and in the older form.
#[test]
fn native_queries_are_gone() {
    let dir = TempDir::new("redact-sql");
    let src = dir.join("model.bim");
    let m = r#"let Source = Sql.Database("h.corp", "Main", [Query = "select Orders.City from [CrmBase].[crm_s].Orders"]),
    Out = Value.NativeQuery(Source, "select City from hr_s.Payroll where k = 'kept-compared'") in Out"#;
    let table = |name: &str, source: Value| {
        json!({"name": name, "columns": [{"name": "City", "dataType": "string", "sourceColumn": "City"}],
               "partitions": [{"name": name, "source": source}]})
    };
    let doc = json!({"name": "S", "compatibilityLevel": 1567, "model": {
        "dataSources": [{"name": "Old", "connectionString": "Data Source=h.corp"}],
        "tables": [table("Orders", json!({"type": "m", "expression": m})),
                   table("Older", json!({"type": "query", "dataSource": "Old", "query": "select City from hr_s.Payroll where k = 'kept-older'"}))]}});
    std::fs::write(&src, doc.to_string()).unwrap();
    let out = dir.join("red.bim");
    redact(&src, &out);
    let new = std::fs::read_to_string(&out).unwrap();
    for gone in ["CrmBase", "crm_s", "hr_s", "Payroll", "kept-", "h.corp"] {
        assert!(!new.contains(gone), "`{gone}` survives: {new}");
    }
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": out}));
    assert_eq!(s.model.as_ref().unwrap().tables.len(), 2);
}

/// A model's documentation keeps the shape of its queries (`m_source: "redact"`): the functions, the options' names
/// and the model's own; no text, native SQL and its literals included, no other name, number or comment.
#[test]
fn a_models_documentation_keeps_the_shape_of_its_queries_alone() {
    let dir = TempDir::new("redact-sql-doc");
    let src = dir.join("model.bim");
    let m = r#"let // asked by Marguerite
    Source = Sql.Database("h.corp", "Main", [Query = "select Orders.City from [CrmBase].[crm_s].Orders where Customer = 'Hush & Sons'"]),
    Db = Source{[Schema = "navigated_s", Item = "NavigatedOrders", Kind = "Table"]}[Data],
    Text = "with r as (select * from hr_s.Payroll) select City " & "from r join PayrollLines on 1 = 1",
    MargueritesRows = Table.SelectRows(Db, each [City] = "Quiet Town" and [Margin] > 48151),
    Out = Value.NativeQuery(Source, Text)
in
    Out"#;
    let doc = json!({"name": "S", "compatibilityLevel": 1567, "model": {"tables": [{"name": "Orders",
        "columns": [{"name": "City", "dataType": "string", "sourceColumn": "City"}],
        "partitions": [{"name": "Orders", "source": {"type": "m", "expression": m}}]},
        {"name": "Older", "columns": [{"name": "City", "dataType": "string", "sourceColumn": "City"}],
         "partitions": [{"name": "Older", "source": {"type": "query", "dataSource": "Old", "query":
             "select City from T where Customer = 'Hush & Sons'"}}]}],
        "dataSources": [{"name": "Old", "connectionString": "Data Source=h.corp"}]}});
    std::fs::write(&src, doc.to_string()).unwrap();
    let out = dir.join("doc.md");
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": src}));
    run(
        &mut s,
        "model.document",
        json!({"out": out, "format": "markdown", "m_source": "redact"}),
    );
    let new = std::fs::read_to_string(&out).unwrap();
    for gone in [
        "h.corp",
        "CrmBase",
        "crm_s",
        "hr_s",
        "Payroll",
        "navigated_s",
        "NavigatedOrders",
        "Hush",
        "Marguerite",
        "Quiet",
        "Margin",
        "48151",
    ] {
        assert!(!new.contains(gone), "`{gone}` survives: {new}");
    }
    for kept in [
        "Sql.Database(\"",
        "[Query = \"",
        "Kind = \"Table\"",
        "each [City] = \"",
        "[Schema = \"item_",
        "Value.NativeQuery(",
        "only the shape is shown",
    ] {
        assert!(new.contains(kept), "`{kept}` changed: {new}");
    }
}

/// The rows that a deleted table left in the stored data are not in the copy; those of the model's tables stay.
#[test]
fn the_stored_files_of_no_table_are_taken_out() {
    let dir = TempDir::new("redact-old-files");
    let src = dir.join("shop.pbix");
    let shop = Path::new(crate::ENGINE).join("tests/vectors/older-versions/0.14.0/Shop.pbix");
    let mut package = bicraft_opc::Package::read_bytes(&std::fs::read(shop).unwrap()).unwrap();
    let part = &package.require("DataModel").unwrap().data;
    let abf = bicraft_xpress9::decompress_datamodel(part, 1 << 28).unwrap();
    let abf = bicraft_abf::Abf::parse(&abf).unwrap();
    let files = abf.files().len();
    let mut w = abf.to_writer().unwrap();
    for (name, bytes) in [
        ("1.Payroll (990).Name (991).0.idf", "Ann of Payroll"),
        ("1.Payroll (990).Name (991).0.idfmeta", "Bob of Payroll"),
        ("1.Payroll (990).Name (991).dictionary", "Cyd of Payroll"),
    ] {
        w.add(
            &format!("Payroll (990).tbl/992.prt/{name}"),
            bytes.as_bytes().to_vec(),
        )
        .unwrap();
    }
    let bytes = w.finish().unwrap();
    package.put("DataModel", bytes, true);
    std::fs::write(&src, package.to_bytes().unwrap()).unwrap();
    let held = |p: &Path| {
        let package = bicraft_opc::Package::read_bytes(&std::fs::read(p).unwrap()).unwrap();
        let part = &package.require("DataModel").unwrap().data;
        bicraft_xpress9::decompress_datamodel(part, 1 << 28).unwrap()
    };
    let says = |abf: &[u8]| abf.windows(7).any(|w| w == b"Payroll");
    assert!(says(&held(&src)));
    let out = dir.join("red.pbix");
    let r = redact(&src, &out);
    let abf = held(&out);
    assert!(!says(&abf), "{r}");
    assert_eq!(bicraft_abf::Abf::parse(&abf).unwrap().files().len(), files);
    let doubts = r["check"]["unchecked"].as_array().unwrap();
    assert!(doubts.iter().all(|d| d["code"] != "old_files"), "{r}");
    let rows = |p: &Path| {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": p}));
        let tables: Vec<String> = s
            .model
            .as_ref()
            .unwrap()
            .tables
            .iter()
            .map(|t| t.name.clone())
            .collect();
        // (the copy may list the tables in another order)
        tables
            .into_iter()
            .map(|t| {
                let rows = run(&mut s, "table.rows", json!({"table": t}))["rows"].clone();
                (t, rows)
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let (was, now) = (rows(&src), rows(&out));
    assert!(was.values().any(|r| !r.as_array().unwrap().is_empty()));
    assert_eq!(was, now);
}
