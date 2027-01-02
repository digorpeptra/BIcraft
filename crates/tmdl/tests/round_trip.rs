//! Round trips over synthetic fixtures written in Power BI Desktop's canonical TMDL style.
//!
//! Fixture files are stored with LF line endings (git may convert them); the tests turn them
//! into Desktop's CRLF before use.

use std::path::{Path, PathBuf};

use bicraft_tmdl::{format_document, read_documents, read_folder, write_documents, write_folder};

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
use tempdir::TempDir;

fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// `(relative path, CRLF text)` for every file of a fixture, sorted by path.
fn fixture(name: &str) -> Vec<(String, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                let text = std::fs::read_to_string(&path).unwrap();
                out.push((relative, text.replace("\r\n", "\n").replace('\n', "\r\n")));
            }
        }
    }
    let root = fixture_dir(name);
    let mut out = Vec::new();
    walk(&root, &root, &mut out);
    out.sort();
    out
}

/// Asserts two document sets are identical, showing the first differing line.
fn assert_same(expected: &[(String, String)], actual: &[(String, String)]) {
    let paths = |d: &[(String, String)]| d.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>();
    assert_eq!(paths(expected), paths(actual), "file lists differ");
    for ((path, want), (_, got)) in expected.iter().zip(actual) {
        if want == got {
            continue;
        }
        let w: Vec<&str> = want.split("\r\n").collect();
        let g: Vec<&str> = got.split("\r\n").collect();
        let line = w
            .iter()
            .zip(&g)
            .position(|(a, b)| a != b)
            .unwrap_or(w.len().min(g.len()));
        panic!(
            "{path}: first difference at line {}\n  want: {:?}\n  got:  {:?}\n--- got ---\n{got}",
            line + 1,
            w.get(line),
            g.get(line)
        );
    }
}

/// A guarded temp folder and a path inside it that does not exist yet.
fn temp_dir(tag: &str) -> (TempDir, PathBuf) {
    let tmp = TempDir::new(&format!("tmdl-{tag}"));
    let dir = tmp.join("out");
    (tmp, dir)
}

/// `contoso`: a realistic model. `edge`: names needing quotes, fenced expressions, quoted text
/// values, every column/measure/table property. `order`: every child object kind, to pin
/// Desktop's property and child order. `tom`: the TOM oracle's output for the synthetic model of
/// `cargo xtask tmdl-model` (every object kind TOM 17.0.87 writes, docs/formats/tmdl.md
/// "TOM oracle"). `tom-objects`: the same for `crates/metadata/tests/engine/objects.bim` (role
/// members with child objects, field parameters, column permissions).
const FIXTURES: [&str; 5] = ["contoso", "edge", "order", "tom", "tom-objects"];

#[test]
fn canonical_fixtures_round_trip_byte_for_byte() {
    for name in FIXTURES {
        let docs = fixture(name);
        let model = read_documents(&docs).unwrap();
        assert_same(&docs, &write_documents(&model));
    }
}

#[test]
fn canonical_fixture_reads_into_typed_fields() {
    let m = read_documents(&fixture("contoso")).unwrap();
    assert_eq!(m.name, "Contoso Sales");
    assert_eq!(m.compatibility_level, Some(1601));
    assert_eq!(m.culture.as_deref(), Some("en-US"));
    assert_eq!(
        m.description.as_deref(),
        Some("Synthetic sales model\nused by bicraft tests.")
    );
    let names: Vec<_> = m.tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Order Lines",
            "Calendar",
            "Product",
            "Time Intelligence",
            "2024 Targets",
            "Sales.Archive"
        ]
    );
    let roles: Vec<_> = m.roles.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(roles, ["Sales Reader", "Admins"], "`ref role` order wins");

    let lines = m.table("Order Lines").unwrap();
    assert_eq!(
        lines.description.as_deref(),
        Some("Fact table of order lines.\nOne row per line.")
    );
    let key = lines.column("Order Key").unwrap();
    assert_eq!(key.source_column.as_deref(), Some("OrderKey"));
    assert_eq!(key.summarize_by.as_deref(), Some("none"));
    assert_eq!(key.annotations[0].name, "SummarizationSetBy");
    let total = lines.column("Line Total").unwrap();
    assert_eq!(
        total.expression.as_deref(),
        Some("\n    VAR q = 'Order Lines'[Qty]\n    RETURN\n        q * 'Order Lines'[Unit Price]")
    );
    let sales = lines.measure("Sales Amount").unwrap();
    assert_eq!(sales.display_folder.as_deref(), Some("Key Figures"));
    assert_eq!(sales.description.as_deref(), Some("Sum of the line amounts."));
    assert_eq!(
        sales.extra["kpi"]["statusExpression"],
        "VAR x = [Sales Amount]\nRETURN IF(x > 1000, 1, -1)"
    );
    let part = &lines.partitions[0];
    assert_eq!(
        (part.source_type.as_str(), part.mode.as_deref()),
        ("m", Some("import"))
    );
    assert!(
        part.expression
            .as_deref()
            .unwrap()
            .starts_with("let\n    Source = #\"Sales Staging\",")
    );
    assert_eq!(part.extra["queryGroup"], "Staging");

    let cal = m.table("Calendar").unwrap();
    assert_eq!(
        cal.column("Month Name").unwrap().sort_by_column.as_deref(),
        Some("Month Number")
    );
    let levels = &cal.extra["hierarchies"][0]["levels"];
    assert_eq!(levels[1]["name"], "Month");
    assert_eq!(levels[1]["ordinal"], 1, "level ordinals are restored");
    assert_eq!(levels[1]["column"], "Month Name");
    assert_eq!(cal.partitions[0].source_type, "calculated");

    let ti = m.table("Time Intelligence").unwrap();
    assert_eq!(ti.extra["calculationGroup"]["precedence"], 10);
    assert_eq!(
        ti.extra["calculationGroup"]["calculationItems"][1]["formatStringDefinition"]["expression"],
        "\"#,0\""
    );

    let r = &m.relationships[1];
    assert_eq!(
        (
            r.from_table.as_str(),
            r.from_column.as_str(),
            r.to_column.as_str()
        ),
        ("Order Lines", "Product Key", "Product Key")
    );
    assert_eq!(r.cross_filtering_behavior.as_deref(), Some("bothDirections"));
    assert_eq!(r.extra["relyOnReferentialIntegrity"], true);
    assert!(!m.relationships[2].is_active);
    assert_eq!(m.relationships[2].to_cardinality.as_deref(), Some("many"));

    let param = &m.expressions[0];
    assert_eq!(param.kind, "m");
    assert!(param.expression.contains("IsParameterQuery=true"));
    assert_eq!(param.extra["queryGroup"], "Parameters");

    let reader = &m.roles[0];
    assert_eq!(reader.model_permission.as_deref(), Some("read"));
    assert_eq!(reader.extra["description"], "Can read bike sales.");
    assert_eq!(reader.table_permissions[1].table, "Product");
    assert_eq!(
        reader.table_permissions[1].filter_expression.as_deref(),
        Some("Product[Category] = \"Bikes\"\n    || Product[Category] = \"Accessories\"")
    );
    assert_eq!(reader.extra["members"][0]["memberName"], "user@contoso.com");

    assert_eq!(m.extra["dataAccessOptions"]["legacyRedirects"], true);
    assert_eq!(m.extra["queryGroups"][1]["folder"], "Parameters");
    assert_eq!(m.extra["perspectives"][0]["tables"][1]["includeAll"], true);
    let en = &m.extra["cultures"][0];
    assert_eq!(en["linguisticMetadata"]["contentType"], "json");
    assert_eq!(en["linguisticMetadata"]["content"]["Language"], "en-US");
    let fr = &m.extra["cultures"][1]["translations"]["model"];
    assert_eq!(fr["translatedCaption"], "Modèle");
    assert_eq!(
        fr["tables"][0]["measures"][0]["translatedDisplayFolder"],
        "Chiffres clés"
    );
    assert_eq!(m.annotations.len(), 3);
}

#[test]
fn model_to_tmdl_to_model_is_lossless() {
    for name in FIXTURES {
        let model = read_documents(&fixture(name)).unwrap();
        let again = read_documents(&write_documents(&model)).unwrap();
        assert_eq!(again, model, "{name}");
    }
}

#[test]
fn writing_twice_gives_identical_bytes_and_folders_round_trip() {
    let model = read_documents(&fixture("contoso")).unwrap();
    assert_eq!(write_documents(&model), write_documents(&model));

    let (_tmp, dir) = temp_dir("folder");
    write_folder(&model, &dir).unwrap();
    let first = fixture_like(&dir);
    std::fs::create_dir_all(dir.join("tables/nested")).unwrap();
    std::fs::write(dir.join("tables/Stale.tmdl"), "table Stale\n").unwrap();
    std::fs::write(dir.join("tables/nested/Old.TMDL"), "table Old\n").unwrap();
    std::fs::write(dir.join("notes.md"), "keep me").unwrap();
    std::fs::write(dir.join("tables/keep.json"), "{}").unwrap();
    write_folder(&model, &dir).unwrap();
    assert_eq!(fixture_like(&dir), first, "stale .tmdl files are removed");
    assert!(dir.join("notes.md").exists() && dir.join("tables/keep.json").exists());
    assert_eq!(read_folder(&dir).unwrap(), model);
    assert_same(&fixture("contoso"), &first);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `.tmdl` files of a folder as `(relative path, text)`.
fn fixture_like(dir: &Path) -> Vec<(String, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tmdl")) {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push((relative, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// F1 (docs/dev/checks.md, "What the readers cap", found by the `tmdl_read` target): an expression
/// with a line that is just ``` and whitespace that would ask for a fence is written indented,
/// since the ``` line would close the fence early. It reads back unchanged.
#[test]
fn expression_with_a_fence_line_round_trips() {
    let text = "table T\n\
                \tcolumn C\n\
                \t\tdataType: string\n\
                \t\te =\n\
                \t\t\t\ta\n\
                \t\t\t\t```\n\
                \t\t\t\tb\n\
                \n\
                \tmeasure M =\n\
                \t\t\t\tx\n\
                \t\t\t  ``` \n\
                \t\t\ty\n";
    let docs = vec![("tables/T.tmdl".to_string(), text.to_string())];
    let model = read_documents(&docs).unwrap();
    let measure = &model.tables[0].measures[0];
    assert_eq!(measure.expression, "\tx\n  ``` \ny");
    let written = write_documents(&model);
    let again = read_documents(&written).unwrap();
    assert_eq!(again, model);
    assert_eq!(write_documents(&again), written, "stable");

    // Text no TMDL form can hold exactly (a trailing line break wants a fence, the ``` line
    // forbids one) still writes readable output, minus the whitespace at the very end.
    let mut lossy = model.clone();
    lossy.tables[0].measures[0].expression = " a \n```\n\n".to_string();
    let back = read_documents(&write_documents(&lossy)).unwrap();
    assert_eq!(back.tables[0].measures[0].expression, " a \n```");
}

/// Fuzz finding F5: JSON values can carry keys that are not TMDL keywords (`a b`, `""`, `-x`,
/// U+FFFD). Inside a nested property block the writer wrote them as bare property lines, which
/// do not read back. Such a block is written as `key = <JSON>` and reads back as that value.
#[test]
fn json_keys_that_are_not_keywords_read_back() {
    // An extended property under an unknown model block: its JSON value goes through the
    // nested property writer.
    let text = "model Model\n\
                \tblock\n\
                \t\textendedProperty Ext =\n\
                \t\t\t\t{\n\
                \t\t\t\t  \"a b\": 1\n\
                \t\t\t\t}\n";
    let docs = vec![("model.tmdl".to_string(), text.to_string())];
    let model = read_documents(&docs).unwrap();
    let written = write_documents(&model);
    let again = read_documents(&written).unwrap();
    assert_eq!(write_documents(&again), written, "stable");

    // The same keys in a column's unknown properties, objects and collections.
    let mut model = read_documents(&[(
        "tables/T.tmdl".to_string(),
        "table T\n\tcolumn C\n\t\tdataType: string\n".to_string(),
    )])
    .unwrap();
    let extra = serde_json::json!({
        "x": {"a b": 1, "ok": {"": [true, null]}},
        "items": [{"name": "n", "-y": 2}],
        "s": [{"name": "n"}],
        "translations": {"cultures": [{"name": "fr", "a.b": "c"}]},
    });
    model.tables[0].columns[0].extra = extra.as_object().unwrap().clone();
    let written = write_documents(&model);
    assert!(
        written[2]
            .1
            .contains("\t\tx = {\"a b\":1,\"ok\":{\"\":[true,null]}}\r\n")
    );
    let again = read_documents(&written).unwrap();
    assert_eq!(again.tables[0].columns[0].extra, model.tables[0].columns[0].extra);
    assert_eq!(write_documents(&again), written, "stable");
}

/// Found by the generated models (`generated.rs`): values of unknown properties that no property
/// line or block gives back. `[]` was left out, `{}` read back as `true`, an array of texts as one
/// text, objects without a name or under a key without a plural `s` as something else, and an
/// unknown collection of the database moved to the model.
#[test]
fn values_of_unknown_properties_read_back() {
    let model = |extra: &serde_json::Value| {
        let mut m = read_documents(&[(
            "tables/T.tmdl".to_string(),
            "table T\n\tcolumn C\n\t\tdataType: string\n".to_string(),
        )])
        .unwrap();
        m.tables[0].columns[0].extra = extra.as_object().unwrap().clone();
        m.extra = m.tables[0].columns[0].extra.clone();
        m.database_extra = m.extra.clone();
        m
    };
    for extra in [
        serde_json::json!({"x": []}),
        serde_json::json!({"x": {}}),
        serde_json::json!({"x": [1, "a", null]}),
        serde_json::json!({"x": ["a", "b"]}),
        serde_json::json!({"x": "[1]", "y": "{}"}),
        serde_json::json!({"items": [{"name": "a"}, {"name": "b", "on": true}]}),
        serde_json::json!({"items": [{"on": true}]}),
        serde_json::json!({"item": [{"on": true}, {"on": false, "k": 1}]}),
        serde_json::json!({"data": [{"name": "a"}]}),
        serde_json::json!({"refs": [{"name": "a"}]}),
        serde_json::json!({"items": [{"name": "a", "expression": {"k": 1}}]}),
        serde_json::json!({"block": {"list": [], "none": {}, "items": [{"name": "a", "n": [[]]}]}}),
        serde_json::json!({"dataAccessOptions": {}, "kpi": {}}),
    ] {
        let m = model(&extra);
        let written = write_documents(&m);
        assert_eq!(read_documents(&written).unwrap(), m, "{extra}\n{written:#?}");
    }
}

/// Found by the generated models: of two blocks of one unknown kind the reader kept the last, an
/// unknown object of a translation lost its value, one of the database moved to the model.
#[test]
fn unknown_blocks_are_all_kept() {
    let read = |path: &str, text: &str| read_documents(&[(path.to_string(), text.to_string())]).unwrap();
    let blocks = "\tfutureItem\n\t\ta: 1\n\n\tfutureItem\n\t\ta: 2\n";
    let m = read("tables/T.tmdl", &format!("table T\n\n{blocks}"));
    assert_eq!(
        m.tables[0].extra["futureItem"],
        serde_json::json!([{"a": 1}, {"a": 2}])
    );
    assert_eq!(read_documents(&write_documents(&m)).unwrap(), m);

    let text = "cultureInfo fr\n\n\ttranslations\n\t\tmodel Model\n\t\t\tfutureItem X = y\n";
    let m = read("cultures/fr.tmdl", text);
    let culture = &write_documents(&m)[0];
    assert!(
        culture.1.contains("futureItem X\r\n\t\t\t\texpression: y\r\n"),
        "{}",
        culture.1
    );
    assert_eq!(read_documents(&write_documents(&m)).unwrap(), m);

    let m = read("database.tmdl", "database D\n\n\tfutureItem X = y\n");
    assert_eq!(m.database_extra["futureItems"][0]["expression"], "y");
    assert_eq!(read_documents(&write_documents(&m)).unwrap(), m);
}

/// Found by the generated models: `source` alone is a partition without an expression, so an empty
/// expression came back as none.
#[test]
fn an_empty_partition_expression_is_not_an_absent_one() {
    let text = "table T\n\tpartition P = m\n\t\tmode: import\n\t\tsource = x\n";
    let mut m = read_documents(&[("tables/T.tmdl".to_string(), text.to_string())]).unwrap();
    for expression in [Some(String::new()), None] {
        m.tables[0].partitions[0].expression = expression;
        assert_eq!(read_documents(&write_documents(&m)).unwrap(), m);
    }
}

/// Found by the generated models: names that differ only by letter case. Roles kept their two
/// names but not their order; two tables were merged into one and two columns gave files that do
/// not read back, so such a model is refused before anything is written.
#[test]
fn names_that_differ_by_letter_case() {
    let role = |name: &str| bicraft_model::Role {
        name: name.into(),
        ..Default::default()
    };
    let mut m = bicraft_model::SemanticModel {
        name: "M".into(),
        roles: vec![role("a"), role("A"), role("b")],
        ..Default::default()
    };
    assert_eq!(read_documents(&write_documents(&m)).unwrap(), m);

    let (_tmp, dir) = temp_dir("same-name");
    let table = |name: &str, columns: &[&str]| bicraft_model::Table {
        name: name.into(),
        columns: columns
            .iter()
            .map(|c| bicraft_model::Column {
                name: (*c).into(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    for tables in [
        vec![table("Sales", &[]), table("SALES", &[])],
        vec![table("Sales", &["Amount", "amount"])],
    ] {
        m.tables = tables;
        let refused = write_folder(&m, &dir).unwrap_err();
        assert!(refused.to_string().contains("letter case"), "{refused}");
        assert!(!dir.join("model.tmdl").exists(), "nothing is written");
    }
    m.tables = vec![table("Sales", &["Amount"]), table("Other", &["amount"])];
    write_folder(&m, &dir).unwrap();
    assert_eq!(read_folder(&dir).unwrap(), m);
}

/// G24: what Desktop's serializer writes reads into the TMSL shape Desktop's own reader gives
/// (compared with TOM's TMDL reader, through the development oracles, when the fixture was recorded).
#[test]
fn tom_fixture_reads_like_tom() {
    let m = read_documents(&fixture("tom")).unwrap();
    let sources = &m.extra["dataSources"];
    // A provider data source: `= provider` in TMDL, no `type` in TMSL.
    assert_eq!(sources[0]["name"], "SQL Legacy");
    assert!(sources[0].get("type").is_none());
    assert_eq!(sources[0]["maxConnections"], 4);
    // A structured one: `type` implied in TMDL; `options`/`credential` are JSON text plus, for
    // the credential, its well-known fields as properties.
    let s = &sources[1];
    assert_eq!(s["type"], "structured");
    assert_eq!(s["options"], serde_json::json!({"commandTimeout": "PT5M"}));
    assert_eq!(
        s["credential"],
        serde_json::json!({"kind": "SQL", "path": "srv;db", "AuthenticationKind": "UsernamePassword", "Username": "u"})
    );
    assert_eq!(s["contextExpression"], "let\n  x = 1\nin\n  x");

    // Role members: bare = external user, `= group`, `= activeDirectory` = Windows member.
    let members = &m.roles[0].extra["members"];
    assert_eq!(
        members,
        &serde_json::json!([
            {"memberName": "user@contoso.com", "identityProvider": "AzureAD", "memberType": "user"},
            {"memberName": "Group A", "identityProvider": "AzureAD", "memberType": "group"},
            {"memberName": "DOMAIN\\user"}
        ])
    );

    // Calendars: repeated `associatedColumn:` / `column:` lines are TMSL name arrays.
    let cal = &m.table("Fiscal Calendar").unwrap().extra["calendars"][0];
    assert_eq!(cal["description"], "fiscal calendar");
    assert_eq!(
        cal["calendarColumnGroups"],
        serde_json::json!([
            {"timeUnit": "year", "primaryColumn": "Year"},
            {"timeUnit": "monthOfYear", "primaryColumn": "Month No", "associatedColumns": ["Month", "Week Day"]},
            {"columns": ["Date", "Week Day"]}
        ])
    );

    // Implied values TOM restores: the calculation group's partition, calculated table column
    // types, positional ordinals, midnight on TMDL dates.
    let ti = m.table("Time Intelligence").unwrap();
    assert_eq!(ti.partitions.len(), 1);
    assert_eq!(
        (
            ti.partitions[0].name.as_str(),
            ti.partitions[0].mode.as_deref(),
            ti.partitions[0].source_type.as_str()
        ),
        ("Partition", Some("import"), "calculationGroup")
    );
    let items = &ti.extra["calculationGroup"]["calculationItems"];
    let names: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["name"].clone(), i["ordinal"].clone()))
        .collect();
    assert_eq!(
        names,
        [
            ("YTD".into(), 0.into()),
            ("Out of order".into(), 1.into()),
            ("Current".into(), 2.into())
        ]
    );
    let calc = m.table("Calc Table").unwrap();
    assert_eq!(calc.columns[0].extra["type"], "calculatedTableColumn");
    assert!(
        m.table("Order Lines")
            .unwrap()
            .columns
            .iter()
            .all(|c| c.extra.get("type").is_none())
    );
    let range = &m.table("Incremental").unwrap().partitions[0];
    assert_eq!(range.source_extra["start"], "2024-01-01T00:00:00");
    assert_eq!(range.source_extra["end"], "2025-01-01T00:00:00");

    // Other kinds and properties of TOM 17.0.87.
    let lines = m.table("Order Lines").unwrap();
    assert_eq!(
        lines.partitions[1].extra["dataCoverageDefinition"],
        serde_json::json!({"description": "dcd", "expression": "RELATED('Product'[Category]) = \"Bikes\""})
    );
    assert_eq!(
        lines.measure("Quote'n").unwrap().format_string.as_deref(),
        Some("\"$\"#,0")
    );
    assert_eq!(
        lines.column("colon").unwrap().format_string.as_deref(),
        Some("\"q\"")
    );
    assert_eq!(m.extra["bindingInfoCollection"][0]["connectionId"], "conn-1");
    assert_eq!(
        m.extra["functions"][0]["expression"],
        "(x : NUMERIC) =>\n    x + 1"
    );
    assert_eq!(m.extra["valueFilterBehavior"], "independent");
    let param = m.expressions.iter().find(|x| x.name == "Param").unwrap();
    assert_eq!(
        param.extra["parameterValuesColumn"],
        serde_json::json!({"table": "Product", "column": "Category"})
    );
    let copy = m.expressions.iter().find(|x| x.name == "DL Copy").unwrap();
    assert_eq!(copy.extra["expressionSource"], "DL");
    assert_eq!(
        m.table("Product").unwrap().column("Category").unwrap().extra["stringIndexingBehavior"],
        "full"
    );
}

/// A calculation group whose items all went is still one.
#[test]
fn an_empty_calculation_group_reads_back() {
    let mut m = read_documents(&fixture("contoso")).unwrap();
    let i = m
        .tables
        .iter()
        .position(|t| t.extra.contains_key("calculationGroup"))
        .unwrap();
    let none = serde_json::json!({});
    m.tables[i].extra.insert("calculationGroup".into(), none.clone());
    let back = read_documents(&write_documents(&m)).unwrap();
    let table = back.table(&m.tables[i].name).unwrap();
    assert_eq!(table.extra["calculationGroup"], none);
}

#[test]
fn formatting_the_writers_layout_changes_nothing() {
    for name in FIXTURES {
        let mut docs = fixture(name);
        docs.extend(write_documents(&read_documents(&fixture(name)).unwrap()));
        for (file, text) in docs {
            let formatted = format_document(&file, &text, &mut |_, _| None).unwrap();
            assert_eq!(formatted, text, "{name}/{file}");
        }
    }
}

/// Indentation by spaces, blank lines and spacing that are not the writer's; a description no
/// entry takes, a property after a child object, fenced expressions, a byte-order mark.
const UNTIDY: &str = "\u{feff}/// taken by no entry é😀\n\n\ntable   'Été 😀'\n    lineageTag:abc   \n    /// Total é\n    measure   'Total é'   =   SUM ( 'Été 😀'[x] )\n        formatString:    0.00\n\n\n\n        annotation A=1\n    measure F = ```\n            1 +\n              2  \n            ```\n        isHidden\n    column x\n        dataType:int64   \n    partition p = m\n        mode: import\n        source =\n            let a = \"é\" in a\n\n\n\n    annotation PBI_ResultType = Table\n";

#[test]
fn formatting_keeps_every_entry_in_its_order() {
    let tidy = "\u{feff}/// taken by no entry é😀\n\ntable 'Été 😀'\n\tlineageTag: abc\n\n\t/// Total é\n\tmeasure 'Total é' = SUM ( 'Été 😀'[x] )\n\t\tformatString: 0.00\n\n\t\tannotation A = 1\n\n\tmeasure F = ```\n\t\t\t1 +\n\t\t\t  2  \n\t\t\t```\n\t\tisHidden\n\n\tcolumn x\n\t\tdataType: int64\n\n\tpartition p = m\n\t\tmode: import\n\t\tsource = let a = \"é\" in a\n\n\tannotation PBI_ResultType = Table\n\n";
    let once = format_document("t.tmdl", UNTIDY, &mut |_, _| None).unwrap();
    assert_eq!(once, tidy);
    assert_eq!(format_document("t.tmdl", &once, &mut |_, _| None).unwrap(), once);
    // CRLF stays CRLF
    let crlf = format_document("t.tmdl", &UNTIDY.replace('\n', "\r\n"), &mut |_, _| None).unwrap();
    assert_eq!(crlf, once.replace('\n', "\r\n"));
    // a new layout of an expression is written where the writer puts it, and read back
    let laid_out = format_document("t.tmdl", &once, &mut |_, e| {
        (e == "let a = \"é\" in a").then(|| "let\n    a = \"é\"\nin\n    a".to_string())
    })
    .unwrap();
    assert!(
        laid_out.contains("\t\tsource =\n\t\t\t\tlet\n\t\t\t\t    a = \"é\"\n\t\t\t\tin\n\t\t\t\t    a\n\n"),
        "{laid_out}"
    );
    // a layout the file cannot hold formats nothing
    assert!(format_document("t.tmdl", &once, &mut |_, _| Some("```\n".to_string())).is_err());
    // a file that does not parse gets an error
    assert!(format_document("t.tmdl", "table My Table\n", &mut |_, _| None).is_err());
}
