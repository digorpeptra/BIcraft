//! Every file BIcraft writes for a report, against the JSON schema its `$schema` names (G508):
//! what each command of the registry that edits a report writes, with every parameter of its form
//! and every value of its lists; the bookmarks of every view a reader can make; every formatting
//! property of every visual type of the catalogue, on the visual, its phone layout and in the
//! theme; the options of BIcraft's own visuals. The sample and the templates are then saved as a
//! project, a PBIX and a PBIT, redacted, and converted from a legacy layout.
//!
//! The gate runs a sample; `BICRAFT_SCHEMA_RUN=all` (`cargo xtask heavy`) runs everything.
//! The commands, their parameters and the values of their lists come from [`COMMANDS`]: a new one
//! is tried without a word here, and the test fails when no value of a parameter is accepted,
//! until `schemas_params.json` ([`OVERLAYS`]) gives one.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::OnceLock;

use bicraft_engine::{COMMANDS, Command, Kind, Need, Obj, Replay, Report, Session};
use bicraft_pbir::JsonSchema;
use bicraft_visuals::PropType;
use serde_json::{Map, Value, json};

use crate::tempdir::TempDir;

/// Whether the whole run is asked for.
fn whole() -> bool {
    std::env::var("BICRAFT_SCHEMA_RUN").is_ok_and(|v| v == "all")
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

// --- The check ------------------------------------------------------------------------------------

fn theme_schema() -> &'static JsonSchema {
    static SCHEMA: OnceLock<JsonSchema> = OnceLock::new();
    SCHEMA.get_or_init(|| JsonSchema::new(serde_json::from_str(bicraft_visuals::THEME_SCHEMA).unwrap()))
}

/// The published schema `url` names, for the files of a project outside its report's definition.
fn project_schema(url: &str) -> Option<&'static JsonSchema> {
    macro_rules! held {
        ($($key:literal),* $(,)?) => {
            [$(($key, include_str!(concat!("../../../pbip/schemas/", $key, "/schema.json")))),*]
        };
    }
    static SCHEMAS: OnceLock<Vec<(&str, JsonSchema)>> = OnceLock::new();
    let schemas = SCHEMAS.get_or_init(|| {
        held![
            "pbip/pbipProperties/1.0.0",
            "item/report/definitionProperties/1.0.0",
            "item/report/definitionProperties/2.0.0",
            "item/semanticModel/definitionProperties/1.0.0",
            "gitIntegration/platformProperties/2.0.0",
            "gitIntegration/platformProperties/2.1.0",
        ]
        .into_iter()
        .map(|(key, text)| (key, JsonSchema::new(serde_json::from_str(text).unwrap())))
        .collect()
    });
    let key = url
        .strip_prefix(bicraft_versions::SCHEMA_BASE)?
        .strip_suffix("/schema.json")?;
    schemas.iter().find(|(k, _)| *k == key).map(|(_, s)| s)
}

/// What was checked and what was found.
#[derive(Default)]
struct Checked {
    /// Documents already checked, by their hash.
    seen: HashSet<u64>,
    /// Documents checked, by schema (`page/2.1.0`, `theme`).
    documents: BTreeMap<String, usize>,
    /// Files that declare a schema the repository does not hold, by its key.
    unheld: BTreeSet<String>,
    /// One example of each violation: its place without indices and names, and its message.
    problems: BTreeMap<String, String>,
}

/// `pointer` without indices, so the same mistake in two entries is one problem.
fn shape(pointer: &str) -> String {
    pointer
        .split('/')
        .map(|p| if p.parse::<usize>().is_ok() { "#" } else { p })
        .collect::<Vec<_>>()
        .join("/")
}

impl Checked {
    /// The key of a `$schema` URL without its prefix and `schema.json`.
    fn count(&mut self, doc: &Value) {
        let url = doc["$schema"].as_str().unwrap_or("none");
        let mut parts = url.rsplit('/').skip(1);
        let (version, key) = (parts.next().unwrap_or(""), parts.next().unwrap_or(url));
        *self.documents.entry(format!("{key}/{version}")).or_default() += 1;
    }

    fn problem(&mut self, what: &str, path: &str, pointer: &str, message: &str) {
        let file = path.rsplit('/').next().unwrap_or(path);
        let file = if file.ends_with(".bookmark.json") {
            "bookmark.json"
        } else {
            file
        };
        self.problems
            .entry(format!("{file} {}: {message}", shape(pointer)))
            .or_insert_with(|| format!("{what}: {path} {pointer}"));
    }

    /// The documents of one report, by their path under the `.Report` folder.
    fn documents(&mut self, what: &str, docs: &[(String, Vec<u8>)]) {
        let mut fresh = false;
        for (path, bytes) in docs {
            let mut h = DefaultHasher::new();
            (path, bytes).hash(&mut h);
            if self.seen.insert(h.finish()) {
                fresh = true;
                if path.starts_with("definition/") {
                    self.count(&serde_json::from_slice(bytes).unwrap_or(Value::Null));
                }
            }
        }
        if !fresh {
            return;
        }
        for i in bicraft_pbir::validate_documents(docs) {
            // the oracle's layouts name a base theme of Power BI Desktop, which is not committed
            if i.message.contains("StaticResources/SharedResources/BaseThemes/") {
                continue;
            }
            self.problem(what, &i.path, &i.pointer, &i.message);
        }
        self.themes(what, docs);
    }

    /// The custom theme `definition/report.json` names, against the theme schema.
    fn themes(&mut self, what: &str, docs: &[(String, Vec<u8>)]) {
        let Some((_, report)) = docs.iter().find(|(p, _)| p == "definition/report.json") else {
            return;
        };
        let report: Value = serde_json::from_slice(report).unwrap();
        for package in report["resourcePackages"].as_array().into_iter().flatten() {
            for item in package["items"].as_array().into_iter().flatten() {
                if item["type"] != "CustomTheme" && item["type"] != "BaseTheme" {
                    continue;
                }
                let path = format!(
                    "StaticResources/{}/{}",
                    package["name"].as_str().unwrap_or_default(),
                    item["path"].as_str().unwrap_or_default()
                );
                let Some((_, bytes)) = docs.iter().find(|(p, _)| *p == path) else {
                    continue; // validate_documents reports a missing file
                };
                self.theme(what, bytes);
            }
        }
    }

    fn theme(&mut self, what: &str, bytes: &[u8]) {
        let mut h = DefaultHasher::new();
        ("theme", bytes).hash(&mut h);
        if !self.seen.insert(h.finish()) {
            return;
        }
        *self.documents.entry("theme".into()).or_default() += 1;
        let theme: Value = serde_json::from_slice(bytes).unwrap();
        for (pointer, message) in theme_schema().validate(&theme) {
            self.problem(what, "theme.json", &pointer, &message);
        }
    }

    fn report(&mut self, what: &str, r: &Report) {
        self.documents(what, &bicraft_pbir::write_documents(r));
    }

    /// Every file of a saved project: the report's documents, and the other JSON files, against the schema
    /// they name when it is held here ([`project_schema`]); it must at least be one Microsoft publishes.
    fn project(&mut self, what: &str, dir: &Path) {
        let mut files = Vec::new();
        walk(dir, dir, &mut files);
        let mut report = Vec::new();
        for (path, bytes) in files {
            if let Some((_, inner)) = path.split_once(".Report/")
                && (inner.starts_with("definition/")
                    || inner.starts_with("StaticResources/")
                    || inner.starts_with("CustomVisuals/"))
            {
                report.push((inner.to_string(), bytes));
                continue;
            }
            let name = path.rsplit('/').next().unwrap_or(&path);
            if name == ".platform"
                || [".json", ".pbip", ".pbir", ".pbism"]
                    .iter()
                    .any(|e| name.ends_with(e))
            {
                self.other(what, &path, &bytes);
            }
        }
        if report.iter().any(|(p, _)| p == "definition/report.json") {
            self.documents(what, &report);
        } else {
            let kept: Vec<_> = report.iter().filter(|(p, _)| p.ends_with(".json")).collect();
            for (path, bytes) in kept {
                if path.starts_with("StaticResources/RegisteredResources/")
                    && serde_json::from_slice::<Value>(bytes).is_ok_and(|v| v.get("dataColors").is_some())
                {
                    self.theme(what, bytes);
                }
            }
        }
    }

    /// A JSON file outside the report's definition.
    fn other(&mut self, what: &str, path: &str, bytes: &[u8]) {
        let doc: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
        // files without a published schema: the legacy report.json, the model's diagram
        if path.ends_with(".Report/report.json") || path.ends_with("diagramLayout.json") {
            return;
        }
        let url = doc["$schema"].as_str().unwrap_or_default();
        if let Some(schema) = project_schema(url) {
            self.count(&doc);
            for (pointer, message) in schema.validate(&doc) {
                self.problem(what, path, &pointer, &message);
            }
            return;
        }
        match bicraft_versions::WRITTEN
            .iter()
            .chain(bicraft_versions::KNOWN)
            .find(|s| s.url() == url)
        {
            Some(s) => {
                self.unheld.insert(s.key.to_string());
            }
            None => self.problem(what, path, "/$schema", &format!("`{url}` is no published schema")),
        }
    }

    /// The parts of a saved package.
    fn package(&mut self, what: &str, path: &Path) {
        let p = bicraft_opc::Package::read_bytes(&std::fs::read(path).unwrap()).unwrap();
        let docs: Vec<(String, Vec<u8>)> = p
            .parts
            .iter()
            .filter_map(|x| Some((x.name.strip_prefix("Report/")?.to_string(), x.data.to_vec())))
            .collect();
        if docs.iter().any(|(p, _)| p == "definition/report.json") {
            self.documents(what, &docs);
        }
    }

    fn merge(&mut self, other: Checked) {
        for (k, n) in other.documents {
            *self.documents.entry(k).or_default() += n;
        }
        self.unheld.extend(other.unheld);
        for (k, v) in other.problems {
            self.problems.entry(k).or_insert(v);
        }
    }

    #[track_caller]
    fn assert_clean(&self) {
        eprintln!(
            "documents checked: {:?}; schemas not held: {:?}",
            self.documents, self.unheld
        );
        let list: Vec<String> = self
            .problems
            .iter()
            .map(|(k, v)| format!("{k}\n    {v}"))
            .collect();
        assert!(list.is_empty(), "{} violations:\n{}", list.len(), list.join("\n"));
    }
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            walk(root, &p, out);
        } else {
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            out.push((rel, std::fs::read(&p).unwrap()));
        }
    }
}

// --- The sample -----------------------------------------------------------------------------------

const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#118DFF"/></svg>"##;
const GEOJSON: &str = r#"{"type":"FeatureCollection","features":[{"type":"Feature","id":"North","properties":{"name":"North"},"geometry":{"type":"Polygon","coordinates":[[[0,0],[1,0],[1,1],[0,0]]]}}]}"#;

/// A model and a report that hold one of each thing a command may want: visuals of several
/// kinds, a slicer, a text box, an image, a button, a group, a bookmark in a group, a second
/// page, a sparkline, a visual calculation, a phone layout, filters, a theme, one of BIcraft's
/// visuals. Returns the first page's name.
fn sample() -> (Session, String) {
    sample_on(None, false)
}

/// The first minor of each document's major, as an older Power BI Desktop declared it.
const OLDER: &[(&str, &str)] = &[
    ("report", "report/3.0.0"),
    ("page", "page/2.0.0"),
    ("pages", "pagesMetadata/1.0.0"),
    ("visual", "visualContainer/2.0.0"),
    ("mobile", "visualContainerMobileState/2.0.0"),
    ("bookmark", "bookmark/2.0.0"),
];

fn declare_older(s: &mut Session) {
    for (kind, schema) in OLDER {
        let url = format!(
            "{}item/report/definition/{schema}/schema.json",
            bicraft_versions::SCHEMA_BASE
        );
        s.report
            .as_mut()
            .unwrap()
            .schemas
            .insert((*kind).into(), json!(url));
    }
}

/// What a legacy layout has no place for: the commands or the save refuse it, saying so.
const NOT_IN_A_LAYOUT: &[&str] = &[
    "report_measure.add",
    "theme.set_colors",
    "image.add",
    "icon.add",
    "bookmark.capture",
];

/// The sample in a new session or, given a folder, on a PBIX of that folder whose report is a
/// legacy layout: the commands then edit what the layout holds, without what it has no place for ([`NOT_IN_A_LAYOUT`], a custom visual's package, a
/// drillthrough page). `older`: its documents declare the versions of [`OLDER`].
fn sample_on(legacy: Option<&Path>, older: bool) -> (Session, String) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Sample"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "csv": "Product,Region,Amount,Date,Sign\nA,North,1.5,2025-01-01,snowflake\nB,South,2,2025-01-02,sun\nA,South,-3,2025-01-03,sun\n,North,0,2025-01-04,snowflake\n"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Product", "csv": "Product,Name\nA,Alpha\nB,Beta\n"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Text", "expression": "\"#112233\""}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Product]", "to": "Product[Product]"}),
    );
    run(
        &mut s,
        "hierarchy.add",
        json!({"table": "Product", "name": "Products", "levels": ["Product", "Name"]}),
    );
    run(
        &mut s,
        "column.set_value_styles",
        json!({"table": "Sales", "column": "Region", "styles": {"rules": [{"when": {"equals": "North"}, "style": {"color": "#AA0000", "background": "#00AA00"}}]}, "apply": false}),
    );
    run(&mut s, "report.new", json!({}));
    if let Some(dir) = legacy {
        let path = dir.join("Legacy.pbix");
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut p = bicraft_opc::Package::read_bytes(&std::fs::read(&path).unwrap()).unwrap();
        p.parts.retain(|x| !x.name.starts_with("Report/definition/"));
        let layout = json!({"id": 0, "config": "{}", "layoutOptimization": 0, "resourcePackages": [], "sections": [
            {"id": 0, "name": "ReportSection", "displayName": "Page 1", "width": 1280, "height": 720,
             "displayOption": 1, "visualContainers": [], "config": "{}", "filters": "[]"}]});
        let utf16: Vec<u8> = layout
            .to_string()
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        p.parts
            .push(bicraft_opc::Part::new("Report/Layout", utf16, false));
        std::fs::write(&path, p.to_bytes().unwrap()).unwrap();
        s = Session::new();
        run(&mut s, "file.open", json!({"path": path}));
        assert_eq!(s.report_error, None);
    }
    if older {
        declare_older(&mut s);
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let date = |n: &str| json!({"name": n, "type": "date"});
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Fairs", "columns": [date("Date"), date("End"), "Title", "Kind"], "rows": [["2025-01-01", "2025-01-02", "Fair", "Shop"]]}),
    );
    let region = json!({"role": "Category", "field": "Sales[Region]"});
    let total = json!({"role": "Y", "field": "[Total]"});
    let amount = json!({"role": "Y", "field": "Sum(Sales[Amount])"});
    let value = |f: &str| json!({"role": "Values", "field": f});
    for (i, (key, ty, fields)) in [
        ("column", "clusteredColumnChart", json!([region, total])),
        ("line", "lineChart", json!([{"role": "Category", "field": "Sales[Date]"}, total])),
        ("scatter", "scatterChart", json!([region, {"role": "X", "field": "[Total]"}, amount])),
        ("table", "tableEx", json!([value("Sales[Region]"), value("Sum(Sales[Amount])"), value("[Total]")])),
        (
            "matrix",
            "pivotTable",
            json!([{"role": "Rows", "field": "Sales[Region]"}, {"role": "Rows", "field": "Sales[Product]"},  {"role": "Columns", "field": "Sales[Product]"}, value("[Total]")]),
        ),
        ("card", "card", json!([value("[Total]")])),
        ("slicer", "slicer", json!([value("Sales[Product]")])),
        ("dates", "slicer", json!([value("Sales[Date]")])),
        ("shape-map", "shapeMap", json!([region, {"role": "Value", "field": "[Total]"}])),
        ("member-1", "card", json!([value("[Total]")])),
        ("member-2", "card", json!([value("[Total]")])),
        (
            "bullet",
            bicraft_engine::bvis::def("bullet").unwrap().guid,
            json!([{"role": "category", "field": "Sales[Region]"}, {"role": "value", "field": "[Total]"}]),
        ),
        ("org", bicraft_engine::chart_pack::find("org").unwrap().guid, json!([])),
        (
            "curve",
            bicraft_engine::chart_pack::find("linearea").unwrap().guid,
            json!([{"role": "axis", "field": "Sales[Date]"}, {"role": "value", "field": "[Total]"}]),
        ),
        (
            "marked",
            bicraft_engine::chart_pack::find("linearea").unwrap().guid,
            json!([{"role": "axis", "field": "Sales[Date]"}, {"role": "value", "field": "[Total]"}]),
        ),
    ]
    .into_iter()
    .filter(|(key, ..)| legacy.is_none() || !matches!(*key, "bullet" | "org" | "curve" | "marked"))
    .enumerate()
    {
        let (x, y) = ((i % 4) * 310, (i / 4) * 230);
        run(
            &mut s,
            "visual.add",
            json!({"page": page, "key": key, "visual_type": ty, "x": x, "y": y, "width": 300, "height": 220, "fields": fields}),
        );
    }
    let by_type = |s: &Session, ty: &str| -> Vec<String> {
        s.report.as_ref().unwrap().pages[0]
            .visuals
            .iter()
            .filter(|v| v.visual_type.as_deref() == Some(ty))
            .map(|v| v.name.clone())
            .collect()
    };
    // a curve with an event of its own, to correct and to remove
    if let Some(v) = by_type(&s, bicraft_engine::chart_pack::find("linearea").unwrap().guid).pop() {
        run(
            &mut s,
            "visual.add_event",
            json!({"page": page, "visual": v, "date": "2025-01-02", "title": "Launch", "kind": "Shop"}),
        );
    }
    let (table, cards, column) = (
        by_type(&s, "tableEx").remove(0),
        by_type(&s, "card"),
        by_type(&s, "clusteredColumnChart").remove(0),
    );
    for (id, p) in [
        ("page.add", json!({"display_name": "Second"})),
        ("page.add", json!({"display_name": "Detail", "key": "detail"})),
        ("textbox.add", json!({"page": page, "text": "Notes"})),
        ("image.add", json!({"page": page, "data": PNG, "name": "dot"})),
        ("icon.add", json!({"page": page, "icon": "house"})),
        ("button.add", json!({"page": page, "kind": "bookmark"})),
        ("shape.add", json!({"page": page, "shape": "rectangle"})),
        (
            "visual.add",
            json!({"page": page, "key": "broken", "visual_type": "tableEx", "x": 0, "y": 700, "width": 90, "height": 20, "force": true, "fields": [value("Sales[Gone]")]}),
        ),
        (
            "visual.format",
            json!({"page": page, "visual": column, "objects": [{"object": "dataPoint", "property": "fill", "value": {"color": "#010203"}, "selector": {"metadata": "Gone.Ref"}}]}),
        ),
        (
            "visual.group",
            json!({"page": page, "visuals": [cards[1], cards[2]], "display_name": "Cards"}),
        ),
        (
            "visual.add_sparkline",
            json!({"page": page, "visual": table, "y": "[Total]", "x": "Sales[Date]"}),
        ),
        (
            "visual.calculation.add",
            json!({"page": page, "visual": table, "expression": "[Total] * 2", "name": "Twice"}),
        ),
        (
            "visual.filter",
            json!({"page": page, "visual": column, "field": "Sales[Region]", "in": ["North"]}),
        ),
        (
            "page.filter",
            json!({"page": page, "field": "Sales[Region]", "in": ["North", "South"]}),
        ),
        (
            "report.filter",
            json!({"field": "Sales[Amount]", "op": ">", "value": 0}),
        ),
        (
            "visual.mobile",
            json!({"page": page, "visual": column, "x": 0, "y": 0, "width": 300, "height": 200}),
        ),
        ("theme.set_colors", json!({"data_colors": ["#112233", "#445566"]})),
        (
            "report_measure.add",
            json!({"table": "Sales", "name": "Report Total", "expression": "[Total] + 1"}),
        ),
        ("bookmark.capture", json!({"display_name": "One", "key": "one"})),
        ("bookmark.capture", json!({"display_name": "Two", "key": "two"})),
    ] {
        if legacy.is_none() || !NOT_IN_A_LAYOUT.contains(&id) {
            run(&mut s, id, p);
        }
    }
    // a queryRef that names another field, as an edit by hand leaves it
    let broken = s.report.as_mut().unwrap().pages[0]
        .visuals
        .iter_mut()
        .find(|v| v.name == cards[1])
        .unwrap();
    let query = broken
        .visual_extra
        .entry("query")
        .or_insert_with(|| bicraft_report::query::regenerate(None, &broken.fields).unwrap());
    query["queryState"]["Values"]["projections"][0]["queryRef"] = json!("Sales.Old");
    let (second, detail) = {
        let r = s.report.as_ref().unwrap();
        (r.pages[1].name.clone(), r.pages[2].name.clone())
    };
    run(
        &mut s,
        "visual.add",
        json!({"page": second, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": [{"role": "Values", "field": "Sales[Region]"}]}),
    );
    if legacy.is_some() {
        return (s, page);
    }
    let two = s.report.as_ref().unwrap().bookmarks[1].name.clone();
    run(
        &mut s,
        "bookmark.group",
        json!({"bookmarks": [two], "display_name": "Group"}),
    );

    run(
        &mut s,
        "page.set_type",
        json!({"page": detail, "type": "drillthrough", "fields": ["Sales[Region]"]}),
    );
    (s, page)
}

// --- The commands of the registry -----------------------------------------------------------------

/// Parameters a command takes together, and values of the parameters whose form says only "text",
/// "list" or "JSON", as JSON over the required parameters: `(command, params)`, where `*.filter`
/// is every command whose id ends so. The `$…` texts stand for the sample's names and files
/// ([`names`]); the other names come from [`candidates`]. A required parameter that a use of the command
/// refuses is a fault of its form. The rows of `view.interact` are the views of
/// [`the_bookmarks_of_every_view_follow_the_schemas`]; their `after` is the action run before.
const OVERLAYS: &str = include_str!("schemas_params.json");

/// Parameters no value of which the sample can show accepted, and why.
const NOT_TRIED: &[(&str, &str, &str)] = &[
    (
        "visual.axis",
        "label_angle",
        "refused: Power BI Desktop has no such setting",
    ),
    (
        "visual.axis",
        "ticks",
        "refused: Power BI Desktop has no such setting",
    ),
];

/// The commands that edit a report: they need one, and the recovery journal keeps what they do.
fn report_commands() -> Vec<&'static Command> {
    COMMANDS
        .iter()
        .filter(|c| c.enabled.contains(&Need::Report))
        .filter(|c| matches!(c.replay, Replay::Exact | Replay::Copy))
        .collect()
}

/// Whether overlay key `pattern` (one `*` at most) names command `id`.
fn names_command(pattern: &str, id: &str) -> bool {
    match pattern.split_once('*') {
        Some((a, b)) => id.len() >= a.len() + b.len() && id.starts_with(a) && id.ends_with(b),
        None => pattern == id,
    }
}

/// The sample's names for the `$…` texts of [`OVERLAYS`].
struct Names {
    page: String,
    visuals: Vec<String>,
    subst: BTreeMap<&'static str, Value>,
}

fn names(s: &mut Session, page: &str, dir: &Path) -> Names {
    let file = |name: &str, bytes: &[u8]| {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        json!(path)
    };
    let pbiviz = bicraft_engine::bvis::package_bytes("histogram").unwrap();
    let r = s.report.clone().unwrap();
    let p = &r.pages[0];
    // a legacy sample lacks some of them
    let of = |ty: &str| {
        p.visuals
            .iter()
            .find(|v| v.visual_type.as_deref() == Some(ty))
            .map(|v| v.name.clone())
            .unwrap_or_default()
    };
    let slicers: Vec<Value> = p
        .visuals
        .iter()
        .filter(|v| v.visual_type.as_deref() == Some("slicer"))
        .map(|v| json!({"page": page, "visual": v.name}))
        .collect();
    let group = p
        .visuals
        .iter()
        .find(|v| v.visual_type.is_none())
        .unwrap()
        .name
        .clone();
    let clip = run(
        s,
        "visual.copy",
        json!({"page": page, "visuals": [of("clusteredColumnChart"), of("actionButton")]}),
    );
    let spec = run(s, "visual.spec_template", json!({}));
    run(
        s,
        "identity.save",
        json!({"name": "Kept", "settings": {"bars": {"shape": "rounded"}}}),
    );
    let org = of(bicraft_engine::chart_pack::find("org").unwrap().guid);
    if !org.is_empty() {
        run(
            s,
            "identity.apply",
            json!({"settings": {"title": {"weight": 700}}, "page": page, "visual": org}),
        );
    };
    // the filter card of the column chart that has a condition
    let card = p
        .visuals
        .iter()
        .filter(|v| v.visual_type.as_deref() == Some("clusteredColumnChart"))
        .filter_map(|v| v.filter_config.as_ref()?["filters"].as_array())
        .flatten()
        .find(|f| f.get("filter").is_some())
        .cloned()
        .unwrap();
    let curve = bicraft_engine::chart_pack::find("linearea").unwrap().guid;
    let mut curves = (r.pages[0].visuals.iter()).filter(|v| v.visual_type.as_deref() == Some(curve));
    let marked = curves.next_back().map(|v| v.name.clone());
    let subst = BTreeMap::from([
        ("$filter", card["filter"].clone()),
        ("$card", card["name"].clone()),
        ("$page2", json!(r.pages[1].name)),
        ("$drill", json!(r.pages[2].name)),
        ("$bookmark", json!(r.bookmarks.first().map(|b| b.name.as_str()))),
        ("$group", json!(group)),
        ("$visual", json!(of("tableEx"))),
        ("$phone", json!(of("clusteredColumnChart"))),
        ("$visuals", json!([of("tableEx"), of("clusteredColumnChart")])),
        ("$slicers", json!(slicers)),
        ("$png", json!(PNG)),
        ("$geojson", json!(GEOJSON)),
        ("$image_path", file("dot.svg", SVG.as_bytes())),
        ("$map_path", file("map.json", GEOJSON.as_bytes())),
        (
            "$theme_path",
            file("theme.json", br##"{"name": "File", "dataColors": ["#102030"]}"##),
        ),
        (
            "$identity_path",
            file(
                "identity.json",
                br##"{"bicraft_identity": 1, "name": "File", "settings": {"bars": {"shape": "rounded"}}}"##,
            ),
        ),
        ("$pbiviz_path", file("histogram.pbiviz", &pbiviz)),
        ("$pbiviz", json!(crate::rich_tests::b64(&pbiviz))),
        ("$page", json!(page)),
        ("$matrix", json!(of("pivotTable"))),
        ("$slicer", json!(slicers[0]["visual"])),
        ("$dates", json!(slicers[1]["visual"])),
        ("$button", json!(of("actionButton"))),
        ("$tree", json!(of("decompositionTreeVisual"))),
        ("$influencers", json!(of("keyDriversVisual"))),
        ("$gantt", json!(of("ganttChart"))),
        ("$levels", json!(of("listSlicer"))),
        ("$scatter", json!(of("scatterChart"))),
        (
            "$curve",
            json!(of(bicraft_engine::chart_pack::find("linearea").unwrap().guid)),
        ),
        ("$marked", json!(marked)),
        (
            "$org",
            json!(of(bicraft_engine::chart_pack::find("org").unwrap().guid)),
        ),
        (
            "$bullet",
            json!(of(bicraft_engine::bvis::def("bullet").unwrap().guid)),
        ),
        (
            "$bullets",
            json!([of(bicraft_engine::bvis::def("bullet").unwrap().guid)]),
        ),
        ("$charts", json!([of("clusteredColumnChart"), of("lineChart")])),
        ("$second", json!(r.pages[1].visuals[0].name)),
        ("$clip", clip),
        ("$spec", spec["spec"].clone()),
        ("$theme", json!(bicraft_visuals::BUILTIN_THEMES[0].id)),
        (
            "$custom",
            json!(bicraft_engine::bvis::def("bullet").unwrap().guid),
        ),
    ]);
    // the visuals that take most commands first
    let mut visuals: Vec<String> = p.visuals.iter().map(|v| v.name.clone()).collect();
    visuals.sort_by_key(|n| *n == group);
    Names {
        page: page.to_string(),
        visuals,
        subst,
    }
}

fn substituted(v: Value, n: &Names) -> Value {
    match v {
        Value::String(t) => n.subst.get(t.as_str()).cloned().unwrap_or(Value::String(t)),
        Value::Array(a) => a.into_iter().map(|x| substituted(x, n)).collect(),

        Value::Object(o) => o.into_iter().map(|(k, x)| (k, substituted(x, n))).collect(),
        v => v,
    }
}

/// The values a parameter of `kind` is tried with; the first ones are the likeliest.
fn candidates(kind: Kind, name: &str, n: &Names) -> Vec<Value> {
    let texts = |l: &[&str]| l.iter().map(|x| json!(x)).collect::<Vec<Value>>();
    match kind {
        Kind::Name(o) => match o {
            Obj::Table => texts(&["Sales", "Product"]),
            Obj::Column => texts(&["Amount", "Region"]),
            Obj::Measure => texts(&["Total"]),
            Obj::Hierarchy => texts(&["Products"]),
            Obj::Page if name == "to_page" || name == "destination" => vec![n.subst["$page2"].clone()],
            Obj::Page => vec![json!(n.page), n.subst["$page2"].clone()],
            Obj::Visual => n.visuals.iter().map(|v| json!(v)).collect(),
            Obj::ReportMeasure => texts(&["Report Total"]),
            Obj::DataRole => texts(&["Values", "Category", "Y", "X", "Rows", "Columns", "Series"]),
            Obj::VisualType => bicraft_visuals::visual_types().iter().map(|t| json!(t)).collect(),
            _ => Vec::new(),
        },
        Kind::Text
        | Kind::List
        | Kind::Json
        | Kind::Path
        | Kind::Paths
        | Kind::PathOrText
        | Kind::Code
        | Kind::M => {
            if name.contains("name") || name.contains("text") || name.contains("tooltip") {
                texts(&["Text é \"quoted\" 'x'"])
            } else {
                Vec::new()
            }
        }
        Kind::Field => texts(&[
            "Sales[Region]",
            "[Total]",
            "Sales[Date]",
            "Sum(Sales[Amount])",
            "Sales[Product]",
            "Sales[Amount]",
        ]),
        Kind::Dax => texts(&["[Total]"]),
        Kind::Bool => vec![json!(true), json!(false)],
        Kind::Integer => vec![json!(1), json!(0), json!(3)],
        Kind::Number => vec![json!(10), json!(12.5), json!(100), json!(1)],
        Kind::Enum(values) => texts(values),
        Kind::Color => texts(&["#112233"]),
    }
}

/// What the sweep of one command found.
#[derive(Default)]
struct Swept {
    accepted: usize,
    tried: usize,
    /// Its parameters no value of which was accepted.
    never: Vec<&'static str>,
    /// The last refusal of each of them.
    refusals: BTreeMap<&'static str, String>,
}

/// A command's id, what its sweep found and the seconds it took.
type Timed = (&'static str, Swept, f64);

struct Sweep {
    s: Session,
    report: Option<Report>,
    model: Option<bicraft_model::SemanticModel>,
    names: Names,
    checked: Checked,
    /// The package the report is written into and read back from, for a legacy layout.
    layout: Option<bicraft_opc::Package>,
}

impl Sweep {
    /// `dir` takes the files the parameters name, and the legacy PBIX.
    fn new(dir: &Path, legacy: bool, older: bool) -> Self {
        let (mut s, page) = sample_on(legacy.then_some(dir), older);
        let names = names(&mut s, &page, dir);
        Self {
            layout: legacy.then(|| {
                bicraft_opc::Package::read_bytes(&std::fs::read(dir.join("Legacy.pbix")).unwrap()).unwrap()
            }),
            report: s.report.clone(),
            model: s.model.clone(),
            s,
            names,
            checked: Checked::default(),
        }
    }

    /// Runs `c` on the sample as it was; what it wrote is checked.
    fn try_one(&mut self, c: &Command, params: &Value) -> Result<(), String> {
        let r = self.s.execute(c.id, params);
        if r.is_ok() {
            let shown: String = params.to_string().chars().take(400).collect();
            self.check(&format!("{} {shown}", c.id));
            self.s.report.clone_from(&self.report);
            self.s.model.clone_from(&self.model);
        }
        r.map(|_| ())
    }

    /// The report as it stands; one of a legacy layout is written into its layout and read again,
    /// and checked in the PBIR form a conversion writes.
    fn check(&mut self, what: &str) {
        let Some(layout) = &self.layout else {
            return self.checked.report(what, self.s.report.as_ref().unwrap());
        };
        let written = match bicraft_pbix::write_report(layout, self.s.report.as_ref().unwrap()) {
            Ok((p, _)) => p,
            // what the layout has no place for is refused, with the reason
            Err(e) => {
                assert!(e.to_string().contains("no legacy layout form"), "{what}: {e}");
                *self
                    .checked
                    .documents
                    .entry("refused by the layout".into())
                    .or_default() += 1;
                return;
            }
        };
        let bytes = &written.get("Report/Layout").unwrap().data;
        let mut h = DefaultHasher::new();
        bytes.hash(&mut h);
        if !self.checked.seen.insert(h.finish()) {
            return;
        }
        self.s.report = Some(bicraft_pbix::read_report(&written).unwrap());
        *self.checked.documents.entry("legacy layout".into()).or_default() += 1;
        let v = run(&mut self.s, "report.validate", json!({}));
        for i in v["schema_issues"].as_array().unwrap() {
            let of = |k: &str| i[k].as_str().unwrap_or_default().to_string();
            self.checked
                .problem(what, &of("path"), &of("pointer"), &of("message"));
        }
    }

    /// Every way to fill the required parameters `fixed` leaves out, then the page and the visual
    /// too when that is refused: the first accepted one (or all of them in the whole run).
    /// Returns the parameter sets accepted, else the refusals.
    fn fill(
        &mut self,
        c: &Command,
        fixed: &Map<String, Value>,
        swept: &mut Swept,
        all: bool,
    ) -> Result<Vec<Value>, String> {
        let mut refusals = BTreeSet::new();
        for places in [false, true] {
            let mut open: Vec<(&str, Vec<Value>)> = c
                .form
                .iter()
                .filter(|p| p.required || (places && matches!(p.name, "page" | "visual")))
                .filter(|p| !fixed.contains_key(p.name))
                .map(|p| (p.name, candidates(p.kind, p.name, &self.names)))
                .collect();
            for (name, values) in &mut open {
                if values.is_empty() {
                    return Err(format!("`{name}` has no value"));
                }
                // a list of values is varied on its own; here one that works is enough
                if !matches!(*name, "visual" | "group" | "from" | "role" | "field") {
                    values.truncate(1);
                }
            }
            let total: usize = open.iter().map(|(_, v)| v.len()).product();
            let mut good = Vec::new();
            for i in 0..total {
                let mut p = fixed.clone();
                let mut k = i;
                for (name, values) in &open {
                    p.insert((*name).into(), values[k % values.len()].clone());
                    k /= values.len();
                }
                let p = Value::Object(p);
                swept.tried += 1;
                match self.try_one(c, &p) {
                    Ok(()) => {
                        swept.accepted += 1;
                        good.push(p);
                        if !all {
                            break;
                        }
                    }
                    Err(e) => {
                        refusals.insert(e.chars().take(160).collect::<String>());
                    }
                }
            }
            if !good.is_empty() {
                return Ok(good);
            }
        }
        Err(refusals.into_iter().take(6).collect::<Vec<_>>().join(" | "))
    }

    /// Every parameter of `c`, with every value it is tried with.
    fn command(&mut self, c: &'static Command, all: bool) -> Swept {
        let mut swept = Swept::default();
        let mut shown: BTreeSet<&str> = BTreeSet::new();
        let mut bases = vec![Map::new()];
        let overlays: Vec<(String, Value)> = serde_json::from_str(OVERLAYS).unwrap();
        for (pattern, overlay) in overlays {
            if !names_command(&pattern, c.id) {
                continue;
            }
            let v = substituted(overlay, &self.names);
            let Value::Object(o) = v else {
                panic!("{pattern}: not an object")
            };
            // a wildcard's parameters the command does not have say nothing about it
            if o.keys().all(|k| c.form.iter().any(|p| p.name == k)) {
                bases.push(o);
            }
        }
        let mut works: Vec<Map<String, Value>> = Vec::new();
        let mut refused: BTreeMap<&'static str, String> = BTreeMap::new();
        for b in bases {
            match self.fill(c, &b, &mut swept, all) {
                Ok(l) => {
                    for p in l {
                        let Value::Object(p) = p else { continue };
                        for f in c.form {
                            if p.contains_key(f.name) {
                                shown.insert(f.name);
                            }
                        }
                        works.push(p);
                    }
                }
                Err(e) => {
                    for f in c.form.iter().filter(|f| b.is_empty() || b.contains_key(f.name)) {
                        refused.insert(f.name, e.clone());
                    }
                }
            }
        }
        // the same on a visual group, which has no visual of its own to write in
        if let Some(mut p) = works.first().filter(|p| p.contains_key("visual")).cloned() {
            p.insert("visual".into(), self.names.subst["$group"].clone());
            swept.tried += 1;
            swept.accepted += usize::from(self.try_one(c, &Value::Object(p)).is_ok());
        }
        for f in c.form {
            for v in candidates(f.kind, f.name, &self.names) {
                if matches!(f.kind, Kind::Name(Obj::Page | Obj::Visual)) && shown.contains(f.name) {
                    break;
                }
                let mut done = false;
                let limit = if all { usize::MAX } else { 40 };
                for w in works.iter().take(limit) {
                    let mut p = w.clone();
                    p.insert(f.name.into(), v.clone());
                    swept.tried += 1;
                    match self.try_one(c, &Value::Object(p)) {
                        Ok(()) => {
                            swept.accepted += 1;
                            done = true;
                            if !all {
                                break;
                            }
                        }
                        Err(e) => {
                            refused.insert(f.name, e);
                        }
                    }
                }
                if done {
                    shown.insert(f.name);
                }
            }
        }
        for f in c.form {
            let known = NOT_TRIED.iter().any(|(id, p, _)| *id == c.id && *p == f.name);
            if !shown.contains(f.name) && !known {
                swept.never.push(f.name);
                swept
                    .refusals
                    .insert(f.name, refused.remove(f.name).unwrap_or_default());
            }
        }
        swept
    }
}

/// What a bookmark captures, and what "keep the drill" saves, after every action of a reader
/// (`view.interact`), one at a time and one on top of the other.
#[test]
fn the_bookmarks_of_every_view_follow_the_schemas() {
    let tmp = TempDir::new("schemas-views");
    let (mut s, page) = sample();
    let region = json!({"role": "Category", "field": "Sales[Region]"});
    for (key, ty, fields) in [
        (
            "tree",
            "decompositionTreeVisual",
            json!([{"role": "Analyze", "field": "[Total]"}, {"role": "ExplainBy", "field": "Sales[Region]"}, {"role": "ExplainBy", "field": "Sales[Product]"}]),
        ),
        (
            "influencers",
            "keyDriversVisual",
            json!([{"role": "Target", "field": "Sum(Sales[Amount])"}, {"role": "ExplainBy", "field": "Sales[Region]"}]),
        ),
        (
            "levels",
            "listSlicer",
            json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "Sales[Product]"}]),
        ),
        (
            "gantt",
            "ganttChart",
            json!([region, {"role": "Category", "field": "Sales[Product]"}, {"role": "Start", "field": "Sales[Date]"}, {"role": "End", "field": "Sales[Date]"}]),
        ),
    ] {
        run(
            &mut s,
            "visual.add",
            json!({"page": page, "key": key, "visual_type": ty, "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields, "force": true}),
        );
    }
    let n = names(&mut s, &page, tmp.path());
    // a report-page tooltip, a cross-report drillthrough page and a button that opens a bookmark
    let tip = run(&mut s, "page.add", json!({"display_name": "Tip"}))["page"].clone();
    let cross = run(&mut s, "page.add", json!({"display_name": "Cross"}))["page"].clone();
    for (id, p) in [
        ("page.set_type", json!({"page": tip, "type": "tooltip"})),
        (
            "visual.tooltip_page",
            json!({"page": page, "visual": n.subst["$phone"], "tooltip_page": tip}),
        ),
        (
            "page.set_type",
            json!({"page": cross, "type": "drillthrough", "fields": ["Sales[Region]"], "cross_report": true}),
        ),
        ("report.settings", json!({"cross_report_drillthrough": true})),
        (
            "visual.set_action",
            json!({"page": page, "visual": n.subst["$button"], "type": "bookmark", "bookmark": n.subst["$bookmark"]}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let form = COMMANDS.iter().find(|c| c.id == "view.interact").unwrap().form;
    let Some(Kind::Enum(actions)) = form.iter().find(|p| p.name == "action").map(|p| p.kind) else {
        panic!("view.interact has a list of actions")
    };
    let overlays: Vec<(String, Value)> = serde_json::from_str(OVERLAYS).unwrap();
    let views: Vec<Value> = overlays
        .into_iter()
        .filter(|(id, _)| id == "view.interact")
        .map(|(_, v)| {
            let mut v = substituted(v, &n);
            for at in ["", "/after"] {
                if let Some(o) = v.pointer_mut(at).and_then(Value::as_object_mut)
                    && o.contains_key("visual")
                {
                    o.insert("page".into(), json!(page));
                }
            }
            v
        })
        .collect();
    let (report, start) = (s.report.clone(), s.interactions.clone());
    let mut checked = Checked::default();
    let mut done = BTreeSet::new();
    let mut refused = Vec::new();
    for piled in [false, true] {
        for v in &views {
            if !piled {
                s.interactions = start.clone();
            }
            s.report.clone_from(&report);
            let action = v["action"].as_str().unwrap();
            if piled && matches!(action, "reset" | "page" | "clear_slicers" | "drillthrough_apply") {
                continue;
            }
            // the action `after` comes first
            let mut v = v.clone();
            if let Some(before) = v.as_object_mut().unwrap().shift_remove("after") {
                let _ = s.execute("view.interact", &before);
            }
            let v = &v;
            match s.execute("view.interact", v) {
                Ok(_) => done.insert(action.to_string()),
                Err(e) => {
                    refused.push(format!("{v}: {e}"));
                    continue;
                }
            };
            run(
                &mut s,
                "bookmark.capture",
                json!({"display_name": "Seen", "key": "seen"}),
            );
            checked.report(
                &format!("a bookmark after {v}, piled: {piled}"),
                s.report.as_ref().unwrap(),
            );
            if let Some(visual) = v.get("visual") {
                let _ = s.execute("view.keep_drill", &json!({"page": page, "visual": visual}));
                checked.report(&format!("view.keep_drill after {v}"), s.report.as_ref().unwrap());
            }
        }
    }
    eprintln!("views refused:\n{}", refused.join("\n"));
    checked.assert_clean();
    let missing: Vec<&&str> = actions.iter().filter(|a| !done.contains(**a)).collect();
    assert!(
        missing.is_empty(),
        "no view with {missing:?}:\n{}",
        refused.join("\n")
    );
}

/// What each command that edits a report writes, with every parameter of its form and every
/// value of its lists.
#[test]
fn what_the_commands_write_follows_the_schemas() {
    let tmp = TempDir::new("schemas-commands");
    let (checked, never) = sweep(tmp.path(), false, false, whole());
    checked.assert_clean();
    assert!(
        never.is_empty(),
        "give OVERLAYS a value of these parameters:\n{}",
        never.join("\n")
    );
}

/// The same commands on a report an older Power BI Desktop saved: what they add to a document that
/// its version does not define raises the version it declares. The gate has `bicraft-pbir`'s own
/// test of it; the whole run takes every command.
#[test]
fn what_the_commands_write_in_an_older_report_follows_the_schemas() {
    if !whole() {
        eprintln!("not run: only BICRAFT_SCHEMA_RUN=all sweeps the commands on an older report");
        return;
    }
    let tmp = TempDir::new("schemas-older");
    let (checked, _) = sweep(tmp.path(), false, true, false);
    checked.assert_clean();
    assert!(
        checked.documents.contains_key("visualContainer/2.0.0"),
        "documents of an older minor"
    );
}

/// The same commands on a report read from a legacy layout, written into the layout, read again
/// and converted to PBIR.
#[test]
fn what_the_commands_write_in_a_legacy_layout_follows_the_schemas_once_converted() {
    let tmp = TempDir::new("schemas-legacy");
    let (checked, never) = sweep(tmp.path(), true, false, whole());
    eprintln!("not taken by a legacy layout: {}", never.len());
    checked.assert_clean();
}

/// Every command of [`report_commands`] on the sample, shared by one thread per core. Returns the
/// parameters no value of which was accepted, with the refusal.
fn sweep(tmp: &Path, legacy: bool, older: bool, all: bool) -> (Checked, Vec<String>) {
    let commands = report_commands();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(2, usize::from);
    let results: Vec<(Checked, Vec<Timed>)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|i| {
                let (commands, next) = (&commands, &next);
                scope.spawn(move || {
                    let dir = tmp.join(i.to_string());
                    std::fs::create_dir_all(&dir).unwrap();
                    let mut w = Sweep::new(&dir, legacy, older);
                    w.check("the sample");
                    w.s.report.clone_from(&w.report);
                    let mut out = Vec::new();
                    while let Some(c) = commands.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        let t = std::time::Instant::now();
                        let swept = w.command(c, all);
                        out.push((c.id, swept, t.elapsed().as_secs_f64()));
                    }
                    (w.checked, out)
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).collect()
    });
    let mut checked = Checked::default();
    let mut never = Vec::new();
    let mut slow = Vec::new();
    let (mut accepted, mut tried) = (0, 0);
    for (c, l) in results {
        checked.merge(c);
        for (id, swept, took) in l {
            accepted += swept.accepted;
            tried += swept.tried;
            slow.push((took, id, swept.tried, swept.accepted));
            never.extend(
                swept
                    .never
                    .iter()
                    .map(|p| format!("{id} {p}: {}", swept.refusals.get(p).map_or("", |r| r.as_str()))),
            );
        }
    }
    slow.sort_by(|a, b| b.0.total_cmp(&a.0));
    eprintln!(
        "{} commands, {accepted} of {tried} runs accepted; slowest: {:?}",
        commands.len(),
        &slow[..8.min(slow.len())]
    );
    never.sort();
    eprintln!("never accepted ({}):\n{}", never.len(), never.join("\n"));
    (checked, never)
}

// --- The catalogue of visual types ----------------------------------------------------------------

/// The `k`-th value of a property as `visual.format` takes it (the last one when it has fewer),
/// and how many it has; `None` for a kind the command takes no plain value of.
fn value_of(p: &bicraft_visuals::Property, k: usize, theme: bool) -> Option<(Value, usize)> {
    let pick = |l: Vec<Value>| {
        let n = l.len();
        l.into_iter().nth(k.min(n.saturating_sub(1))).map(|v| (v, n))
    };
    match &p.ty {
        PropType::Bool => pick(vec![json!(true), json!(false)]),
        PropType::Number { min, max, integer } => {
            let low = min.unwrap_or(1.0);
            let mut l = vec![low, max.unwrap_or(low + 9.0), low + 1.0];
            if !integer {
                l.push(low + 0.5);
            }
            pick(
                l.into_iter()
                    .map(|v| {
                        if v.fract() == 0.0 {
                            json!(v as i64)
                        } else {
                            json!(v)
                        }
                    })
                    .collect(),
            )
        }
        PropType::Text => pick(vec![json!("0.0 \"é\" 'x'")]),
        PropType::Color if theme => pick(vec![json!({"solid": {"color": "#C00000"}})]),
        PropType::Color => pick(vec![
            json!({"color": "#C00000"}),
            json!({"solid": {"color": {"expr": {"ThemeDataColor": {"ColorId": 2, "Percent": 0.4}}}}}),
        ]),
        PropType::Enum { values } => pick(
            values
                .iter()
                .map(|v| match v.parse::<f64>() {
                    Ok(n) if theme => json!(n as i64),
                    Ok(_) => json!({"literal": format!("{v}D")}),
                    Err(_) => json!(v),
                })
                .collect(),
        ),
        PropType::Font => pick(vec![json!("Arial")]),
        PropType::Image | PropType::Field | PropType::Other { .. } => None,
    }
}

/// The entries of `l` one run takes: all of them, or, when it refuses, those its halves take.
/// Returns the refused ones with the reason.
fn halved(l: &[Value], run: &mut dyn FnMut(&[Value]) -> Result<(), String>) -> Vec<(Value, String)> {
    match run(l) {
        Ok(()) => Vec::new(),
        Err(e) if l.len() <= 1 => l.iter().map(|v| (v.clone(), e.clone())).collect(),
        Err(_) => {
            let (a, b) = l.split_at(l.len() / 2);
            let mut out = halved(a, run);
            out.extend(halved(b, run));
            out
        }
    }
}

/// The states a button, a navigator, a shape or a slicer is formatted for.
const STATES: &[&str] = &[
    "hover",
    "press",
    "selected",
    "disabled",
    "selection",
    "selection:selected",
    "selection:unselected",
    "expansion:expanded",
    "expansion:collapsed",
];

/// Every property that takes a field's value (the format pane's fx) with a measure, and every
/// property of the visual's own objects in each state ([`STATES`]).
fn fields_and_states(vt: &bicraft_visuals::VisualType) -> Vec<Value> {
    let measure = json!({"Measure": {"Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": "Text"}});
    let mut out = Vec::new();
    for o in &vt.objects {
        let target = if o.container { "container" } else { "visual" };
        for p in &o.properties {
            if p.conditional {
                let value = match p.ty {
                    PropType::Color => json!({"solid": {"color": {"expr": measure}}}),
                    _ => json!({"expr": measure}),
                };
                out.push(json!({"object": o.name, "property": p.name, "value": value, "target": target}));
            }
            for state in STATES.iter().filter(|_| !o.container) {
                if let Some((v, _)) = value_of(p, 0, false) {
                    out.push(json!({"object": o.name, "property": p.name, "value": v, "target": target, "state": state}));
                }
            }
        }
    }
    out.sort_by_key(|v| (v["object"].to_string(), v["state"].to_string()));
    out
}

/// Every property of one visual type with every value of its lists, on the visual, on its
/// phone layout and in the theme.
fn catalogue_of(ty: &str, older: bool, all: bool) -> (Checked, Vec<String>) {
    let mut s = Session::new();
    run(&mut s, "report.new", json!({}));
    if older {
        declare_older(&mut s);
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut checked = Checked::default();
    let mut refused = Vec::new();
    let added = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": ty, "x": 0, "y": 0, "width": 300, "height": 200}),
    );
    let visual = added["visual"]
        .as_str()
        .or(added["name"].as_str())
        .unwrap()
        .to_string();
    run(
        &mut s,
        "visual.mobile",
        json!({"page": page, "visual": visual, "x": 0, "y": 0, "width": 300, "height": 200}),
    );
    let vt = bicraft_visuals::visual(ty).unwrap();
    let most = if all { 64 } else { 2 };
    for k in 0..most {
        let (mut on_visual, mut in_theme) = (Vec::new(), Vec::new());
        let mut more = false;
        if k == 0 {
            checked.report(&format!("a new {ty}"), s.report.as_ref().unwrap());
            let mut format = |l: &[Value]| {
                s.execute(
                    "visual.format",
                    &json!({"page": page, "visual": visual, "objects": l}),
                )
                .map(|_| ())
            };
            // most objects have no states, which the command says of the first property
            let of = |v: &Value| (v["object"].clone(), v["state"].clone());
            let entries = fields_and_states(vt);
            for l in entries.chunk_by(|a, b| of(a) == of(b)) {
                match format(&l[..1]) {
                    Err(e) if e.contains("states") || e.contains("state `") => continue,
                    _ => {}
                }
                let out = halved(l, &mut format);
                refused.extend(
                    out.into_iter()
                        .map(|(v, e)| format!("{ty} visual.format {v}: {e}")),
                );
            }
            checked.report(&format!("fields and states of {ty}"), s.report.as_ref().unwrap());
        }
        for o in &vt.objects {
            let target = if o.container { "container" } else { "visual" };
            for p in &o.properties {
                if let Some((v, n)) = value_of(p, k, false)
                    && k < n
                {
                    more |= k + 1 < n;
                    on_visual
                        .push(json!({"object": o.name, "property": p.name, "value": v, "target": target}));
                }
                if let Some((v, n)) = value_of(p, k, true)
                    && k < n
                {
                    in_theme
                        .push(json!({"visual_type": ty, "object": o.name, "property": p.name, "value": v}));
                }
            }
        }
        for id in ["visual.format", "visual.mobile_format"] {
            let out = halved(&on_visual, &mut |l| {
                s.execute(id, &json!({"page": page, "visual": visual, "objects": l}))
                    .map(|_| ())
            });
            refused.extend(out.into_iter().map(|(v, e)| format!("{ty} {id} {v}: {e}")));
            checked.report(
                &format!("{id} of every property of {ty}, value {k}"),
                s.report.as_ref().unwrap(),
            );
        }
        for l in in_theme.chunks(200) {
            let out = halved(l, &mut |l| {
                s.execute("theme.customize", &json!({"styles": l})).map(|_| ())
            });
            refused.extend(
                out.into_iter()
                    .map(|(v, e)| format!("{ty} theme.customize {v}: {e}")),
            );
        }
        checked.report(
            &format!("theme.customize of every property of {ty}, value {k}"),
            s.report.as_ref().unwrap(),
        );
        if !more {
            break;
        }
    }
    (checked, refused)
}

/// Every option of one of BIcraft's own visuals, with every value of its lists; the options are
/// those its package declares, and the package's capabilities follow the API's schema.
fn custom_of(package: &Value) -> (Checked, Vec<String>) {
    let mut checked = Checked::default();
    let mut refused = Vec::new();
    let guid = package["visual"]["guid"].as_str().unwrap();
    let schema = Path::new(crate::ENGINE).join("tests/report/powerbi-visuals-api/schema.capabilities.json");
    let schema = JsonSchema::new(serde_json::from_slice(&std::fs::read(schema).unwrap()).unwrap());
    *checked.documents.entry("capabilities".into()).or_default() += 1;
    for (pointer, message) in schema.validate(&package["capabilities"]) {
        checked.problem(guid, "capabilities.json", &pointer, &message);
    }
    let mut s = Session::new();
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let added = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": guid, "x": 0, "y": 0, "width": 300, "height": 200}),
    );
    let visual = added["visual"].as_str().unwrap().to_string();
    // the image some of its properties name
    let image = json!([{"name": "dot", "data": crate::rich_tests::b64(SVG.as_bytes())}]);
    let p = json!({"page": page, "visual": visual, "border": true, "image_data": image});
    run(&mut s, "visual.format", p);
    for k in 0..64 {
        let mut entries = Vec::new();
        for (object, o) in package["capabilities"]["objects"].as_object().unwrap() {
            for (property, p) in o["properties"].as_object().unwrap() {
                let t = p["type"].as_object().unwrap();
                let values = match t.keys().next().map(String::as_str) {
                    Some("bool") => vec![json!(true), json!(false)],
                    Some("numeric" | "integer") => vec![json!(1), json!(2.5)],
                    Some("fill") => vec![json!({"color": "#C00000"})],
                    Some("enumeration") => t["enumeration"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|e| e["value"].clone())
                        .collect(),
                    _ if matches!(object.as_str(), "idFills" | "idGround") => vec![json!("dot")],
                    _ => vec![json!("text 'x'")],
                };
                if let Some(v) = values.get(k) {
                    entries.push(json!({"object": object, "property": property, "value": v}));
                }
            }
        }
        if entries.is_empty() {
            break;
        }
        let out = halved(&entries, &mut |l| {
            s.execute(
                "visual.format",
                &json!({"page": page, "visual": visual, "objects": l}),
            )
            .map(|_| ())
        });
        refused.extend(
            out.into_iter()
                .map(|(v, e)| format!("{guid} visual.format {v}: {e}")),
        );
        checked.report(
            &format!("every option of {guid}, value {k}"),
            s.report.as_ref().unwrap(),
        );
    }
    (checked, refused)
}

/// The gate's visual types; the whole run takes the whole catalogue.
const SOME_TYPES: &[&str] = &["clusteredColumnChart", "tableEx", "cardVisual", "actionButton"];

#[test]
fn every_formatting_property_follows_the_schemas() {
    let all = whole();
    let types: Vec<&str> = if all {
        bicraft_visuals::visual_types()
    } else {
        SOME_TYPES.to_vec()
    };
    // the gate has tests of its own for each package's capabilities (`chart_pack_tests`, `bvis_tests`)
    let packages = if all {
        crate::visual_languages_tests::packages()
    } else {
        let guid = bicraft_engine::bvis::def("bullet").unwrap().guid;
        let bytes = bicraft_engine::bvis::package_bytes("bullet").unwrap();
        vec![("bullet", crate::chart_pack_tests::package_json(guid, &bytes))]
    };
    assert_eq!(packages.len(), if all { 17 } else { 1 });
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<(Checked, Vec<String>)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..std::thread::available_parallelism().map_or(2, usize::from))
            .map(|_| {
                scope.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        match (types.get(i), packages.get(i.saturating_sub(types.len()))) {
                            (Some(t), _) => {
                                out.push(catalogue_of(t, false, all));
                                if all {
                                    out.push(catalogue_of(t, true, false));
                                }
                            }
                            (None, Some((_, p))) => out.push(custom_of(p)),
                            (None, None) => break,
                        }
                    }
                    out
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });
    let mut checked = Checked::default();
    let mut refused = Vec::new();
    for (c, r) in results {
        checked.merge(c);
        refused.extend(r);
    }
    refused.sort();
    checked.assert_clean();
    // a visual takes every value the catalogue gives it; a theme has no place for a container's
    // property where the type has an object of the same name
    refused.retain(|r| !(r.contains(" theme.customize ") && r.contains("force: true writes it anyway")));
    assert!(
        refused.is_empty(),
        "{} values refused:\n{}",
        refused.len(),
        refused.join("\n")
    );
}

// --- The files ------------------------------------------------------------------------------------

/// The sample and the templates saved in every format, converted to every other, and read again
/// from a legacy layout: each file against its schema.
#[test]
fn the_saved_files_follow_the_schemas() {
    let tmp = TempDir::new("schemas-files");
    let mut checked = Checked::default();
    for legacy in [false, true] {
        let dir = tmp.path().join(format!("legacy-{legacy}"));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut s, _) = sample_on(legacy.then_some(dir.as_path()), false);
        if legacy {
            run(&mut s, "file.save", json!({}));
            for (name, form) in [("kept", "keep"), ("converted", "pbir")] {
                let to = dir.join(name);
                std::fs::create_dir_all(&to).unwrap();
                run(
                    &mut Session::new(),
                    "file.convert",
                    json!({"from": dir.join("Legacy.pbix"), "to": to.join("C.pbip"), "report_format": form}),
                );
                checked.project(&format!("the legacy sample {name}"), &to);
            }
        }
    }
    // the layouts of the oracle's fixtures, which hold what the commands cannot write in one
    for case in ["groups", "visuals"] {
        let from =
            Path::new(crate::ENGINE).join(format!("tests/fixtures/layout-oracle/{case}/legacy/{case}.pbip"));
        let to = tmp.path().join(case);
        std::fs::create_dir_all(&to).unwrap();
        run(
            &mut Session::new(),
            "file.convert",
            json!({"from": from, "to": to.join("C.pbip"), "report_format": "pbir"}),
        );
        checked.project(&format!("the layout {case} converted"), &to);
    }
    let (mut s, _) = sample();
    saved(&mut s, "the sample", &tmp.path().join("sample"), &mut checked);
    let ids = bicraft_templates::ids();
    for id in ids.iter().take(if whole() { usize::MAX } else { 1 }) {
        let t = bicraft_templates::get(id, bicraft_templates::Lang::En).unwrap();
        // the French of the main layout, then each layout in English
        let layouts = std::iter::once(("fr", None))
            .chain([("en", None)])
            .chain(t.variants.iter().map(|v| ("en", Some(v))));
        for (lang, variant) in layouts.take(if whole() { usize::MAX } else { 1 }) {
            let mut s = Session::new();
            run(
                &mut s,
                "template.new",
                json!({"id": id, "lang": lang, "variant": variant}),
            );
            let what = format!("template {id} {lang} {}", variant.map_or("main", |v| v.as_str()));
            saved(
                &mut s,
                &what,
                &tmp.path().join(what.replace(' ', "-")),
                &mut checked,
            );
        }
    }
    checked.assert_clean();
}

fn saved(s: &mut Session, what: &str, dir: &Path, checked: &mut Checked) {
    std::fs::create_dir_all(dir).unwrap();
    checked.report(what, s.report.as_ref().unwrap());
    run(s, "project.new", json!({"dir": dir.join("p"), "name": "P"}));
    checked.project(&format!("{what} as a project"), &dir.join("p"));
    let shared = dir.join("shared");
    run(
        s,
        "file.redact",
        json!({"path": dir.join("p").join("P.pbip"), "out": shared.join("S.pbip")}),
    );
    checked.project(&format!("{what} redacted"), &shared);
    for ext in ["pbix", "pbit"] {
        let path = dir.join(format!("P.{ext}"));
        run(s, "file.save_as", json!({"path": path}));
        checked.package(&format!("{what} as {ext}"), &path);
        for format in ["pbip-tmdl", "pbip-tmsl"] {
            let to = dir.join(format!("{ext}-{format}"));
            std::fs::create_dir_all(&to).unwrap();
            run(
                &mut Session::new(),
                "file.convert",
                json!({"from": path, "to": to.join("C.pbip"), "format": format}),
            );
            checked.project(&format!("{what} as {ext}, then {format}"), &to);
        }
    }
}
