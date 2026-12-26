//! Generated reports for the round-trip tests: every field of `bicraft_report::Report`, typed or in
//! `extra`, every enumeration value of the public PBIR schemas vendored in `crates/pbir/schemas`,
//! names, texts and numbers that are hard to write, and what BIcraft does not know. Included with
//! `gen_values.rs` (see there); needs `bicraft-report`.
#![allow(dead_code)]

use bicraft_report::{
    FieldBinding, FieldRef, NamedDocument, Page, Position, Properties, Report, Resource, ShowAs, Visual,
    query,
};
use serde_json::{Value, json};

use super::gen_values::{self, Rng, json_value, name, text, unknown_key};

/// What a generated report may hold.
#[derive(Debug, Clone, Copy)]
pub struct Shape {
    /// Properties, documents and objects BIcraft does not know.
    pub unknown: bool,
    /// Only what a legacy layout has a place for (`docs/formats/legacy-layout-bb.md`).
    pub legacy: bool,
}

/// Everything PBIR holds.
pub const PBIR: Shape = Shape {
    unknown: true,
    legacy: false,
};
/// Everything the writer of a legacy layout accepts.
pub const LEGACY: Shape = Shape {
    unknown: false,
    legacy: true,
};

const FILTER_TYPES: &[&str] = &[
    "Categorical",
    "Range",
    "Advanced",
    "Passthrough",
    "TopN",
    "Include",
    "Exclude",
    "RelativeDate",
    "Tuple",
    "RelativeTime",
    "VisualTopN",
];
const FILTER_CREATED: &[&str] = &["User", "Drill", "Include", "Exclude", "Drillthrough", "Auto"];
const SORT_ORDERS: &[&str] = &["Ascending", "Descending", "Custom"];
const VISUAL_CREATED: &[&str] = &[
    "Default",
    "Copilot",
    "CheckboxTickedInFieldList",
    "DraggedToCanvas",
    "VisualTypeIconClicked",
    "DraggedToFieldWell",
    "InsertVisualButton",
    "WhatIfParameterControl",
    "QnaAppBar",
    "QnaDoubleClick",
    "QnaKeyboardShortcut",
    "FieldParameterControl",
];
const DISPLAY_OPTIONS: &[&str] = &[
    "FitToPage",
    "FitToWidth",
    "ActualSize",
    "DeprecatedDynamic",
    "ActualSizeTopLeft",
];
const VISUAL_TYPES: &[&str] = &[
    "card",
    "tableEx",
    "pivotTable",
    "clusteredColumnChart",
    "slicer",
    "lineChart",
    "customVisual1234ABC",
];
const ROLES: &[&str] = &["Values", "Category", "Y", "Rows", "Columns", "Series"];
/// Names after the aggregation codes, in order (`bicraft_report::query`).
const FUNCTIONS: &[&str] = &[
    "Sum",
    "Avg",
    "Count",
    "Min",
    "Max",
    "CountNonNull",
    "Median",
    "StandardDeviation",
    "Variance",
];

struct Gen<'r> {
    rng: &'r mut Rng,
    shape: Shape,
}

/// The report of `seed`.
pub fn report(seed: u64, shape: Shape) -> Report {
    let mut rng = Rng::new(seed ^ 0x5EED_0000_0000);
    Gen { rng: &mut rng, shape }.report()
}

/// Runs `check` on `cases` generated reports ([`gen_values::run`]).
pub fn run(cases: u64, shape: Shape, check: impl Fn(&Report) -> Result<(), String> + Sync) {
    gen_values::run(cases, |seed| report(seed, shape), check, to_json, from_json);
}

/// A report as JSON with its resources' bytes (`Resource` serializes their number only).
pub fn to_json(r: &Report) -> Value {
    let mut v = serde_json::to_value(r).unwrap();
    if !r.resources.is_empty() {
        let list = r.resources.iter().map(|x| {
            let text = std::str::from_utf8(&x.bytes).map_or_else(|_| json!(x.bytes), Value::from);
            json!({"path": x.path, "bytes": text})
        });
        v["resources"] = list.collect();
    }
    v
}

pub fn from_json(v: &Value) -> Option<Report> {
    let mut v = v.clone();
    let list = v.as_object_mut()?.shift_remove("resources");
    let mut r: Report = serde_json::from_value(v).ok()?;
    for x in list.iter().flat_map(|l| l.as_array()).flatten() {
        r.resources.push(Resource {
            path: x.get("path")?.as_str()?.to_string(),
            bytes: match x.get("bytes")? {
                Value::String(s) => s.clone().into_bytes(),
                other => serde_json::from_value(other.clone()).ok()?,
            },
        });
    }
    Some(r)
}

/// `before` with the schemas of `after` where the writer raised one: a page or a visual holding a
/// property its version does not define declares a newer minor of the same major.
fn raised(before: &Report, after: &Report) -> Report {
    fn raise(own: &mut Properties, now: &Properties) {
        // (the URL up to its major, then the minor)
        fn parts(v: Option<&Value>) -> Option<(&str, u64)> {
            let (folder, _) = v?.as_str()?.rsplit_once('/')?;
            let (minor, major) = {
                let mut n = folder.rsplitn(3, '.');
                let _patch = n.next()?;
                (n.next()?, n.next()?)
            };
            Some((major, minor.parse().ok()?))
        }
        let (was, is) = (parts(own.get("$schema")), parts(now.get("$schema")));
        if let (Some(was), Some(is)) = (was, is)
            && was.0 == is.0
            && was.1 < is.1
            && let Some(url) = now.get("$schema")
        {
            own.insert("$schema".into(), url.clone());
        }
    }
    let mut r = before.clone();
    for (p, q) in r.pages.iter_mut().zip(&after.pages) {
        raise(&mut p.extra, &q.extra);
        for (v, w) in p.visuals.iter_mut().zip(&q.visuals) {
            raise(&mut v.extra, &w.extra);
        }
    }
    r
}

/// `Ok` when the reports are equal but for the schemas the writer raises, else the first difference.
pub fn same(before: &Report, after: &Report) -> Result<(), String> {
    let before = &raised(before, after);
    if before == after {
        return Ok(());
    }
    let difference = gen_values::first_difference(&to_json(before), &to_json(after));
    Err(difference.unwrap_or_else(|| "the reports are not equal".into()))
}

/// The list of a report's bookmarks, which the writers make when there is none.
pub const BOOKMARKS: &str = "definition/bookmarks/bookmarks.json";

/// The visuals as every form reads them: a query for each one with fields, and a group member's
/// place without the last digits, since the files hold it in its group (sums of doubles round).
fn settle(visuals: &mut [Visual]) {
    for v in visuals {
        if let Some(q) = query::effective(v) {
            v.visual_extra.insert("query".into(), q);
        }
        if v.parent_group.is_some() {
            v.position.x = (v.position.x * 1e6).round() / 1e6;
            v.position.y = (v.position.y * 1e6).round() / 1e6;
        }
    }
}

/// The report as PBIR holds it: what the format always says (a theme collection, a version, a
/// display option, each document's schema, `page_schema` and `visual_schema` where the report
/// names none), and visuals and files in the order of their paths.
pub fn as_pbir(report: &Report, page_schema: &str, visual_schema: &str) -> Report {
    let mut r = report.clone();
    r.theme_collection.get_or_insert(json!({}));
    r.version_extra
        .entry("version".to_string())
        .or_insert(json!("2.0.0"));
    // each document's schema, said by itself or once for its kind
    let schema = |own: &mut Properties, kind: &str, default: &str| {
        let of_kind = report.schemas.get(kind).cloned();
        own.entry("$schema".to_string())
            .or_insert(of_kind.unwrap_or_else(|| default.into()));
    };
    r.schemas.clear();
    for p in &mut r.pages {
        schema(&mut p.extra, "page", page_schema);
        let option = p.display_option.get_or_insert("FitToPage".into());
        if option == "DeprecatedDynamic" {
            (p.width, p.height) = (0.0, 0.0);
        }
        p.visuals.sort_by(|a, b| a.name.cmp(&b.name));
        for v in &mut p.visuals {
            schema(&mut v.extra, "visual", visual_schema);
        }
        settle(&mut p.visuals);
    }
    for b in &mut r.bookmarks {
        if let Some(d) = std::sync::Arc::make_mut(&mut b.document).as_object_mut() {
            d.shift_remove("$schema");
        }
    }
    r.resources.retain(|x| x.path != BOOKMARKS);
    r.resources.sort_by(|a, b| a.path.cmp(&b.path));
    r
}

/// The report as a legacy layout holds it, without the format's own properties (`legacy:…`).
pub fn as_legacy(report: &Report) -> Report {
    let mut r = report.clone();
    r.extra.retain(|k, _| !k.starts_with("legacy:"));
    for p in &mut r.pages {
        p.extra.retain(|k, _| !k.starts_with("legacy:"));
        for v in &mut p.visuals {
            v.extra.retain(|k, _| !k.starts_with("legacy:"));
        }
        settle(&mut p.visuals);
    }
    r
}

/// A page, visual or bookmark name: letters, digits, `_` and `-`, which is
/// what Power BI loads, unique for the disks of every system.
fn object_name(rng: &mut Rng, used: &mut Vec<String>) -> String {
    const NAMES: &[&str] = &[
        "ReportSection",
        "p",
        "Page-1",
        "a_b",
        "0",
        "-",
        "_",
        "Seite\u{e4}",
        "\u{5e9}\u{5dc}\u{5d5}\u{5dd}",
        "\u{65e5}\u{672c}",
        "\u{130}",
        "stra\u{df}e",
        "STRASSE",
        "console",
        "CONx",
        "pages",
        "visuals",
        "page",
        "bookmarks",
    ];
    let mut n = match rng.below(4) {
        0 => format!("{:016x}{:04x}", rng.next(), rng.below(0xffff)),
        1 => "x".repeat(1 + rng.below(50)),
        _ => (*rng.pick(NAMES)).to_string(),
    };
    let key = bicraft_env::names::key;
    while used.iter().any(|u| key(u) == key(&n)) {
        n = format!("{}{}", rng.pick(NAMES), rng.below(100_000));
    }
    used.push(n.clone());
    n
}

/// A length or a coordinate: whole, with a few decimals, or any double.
fn coordinate(rng: &mut Rng) -> f64 {
    match rng.below(6) {
        0 => 0.0,
        1 | 2 => rng.below(2000) as f64,
        3 => rng.below(8000) as f64 / 4.0,
        4 => rng.below(1_000_000) as f64 / 997.0,
        _ => (rng.next() >> 12) as f64 / (1u64 << 40) as f64,
    }
}

fn literal(v: Value) -> Value {
    json!({"expr": {"Literal": {"Value": v}}})
}

impl Gen<'_> {
    fn unknown(&mut self, o: &mut Properties) {
        if self.shape.unknown && self.rng.one_in(5) {
            let k = unknown_key(self.rng, true);
            let v = json_value(self.rng, 0, true);
            o.entry(k).or_insert(v);
        }
    }

    fn of(&mut self, items: &[&str]) -> Value {
        json!(*self.rng.pick(items))
    }

    fn report(&mut self) -> Report {
        let mut r = Report::default();
        let mut used = Vec::new();
        for _ in 0..self.rng.below(4) {
            let n = object_name(self.rng, &mut used);
            let page = self.page(n);
            r.pages.push(page);
        }
        if !r.pages.is_empty() && self.rng.one_in(2) {
            r.active_page = Some(self.rng.pick(&r.pages).name.clone());
        }
        if self.rng.one_in(2) {
            r.filter_config = Some(self.filter_config(true));
        }
        self.bookmarks(&mut r);
        self.settings(&mut r);
        if self.shape.legacy {
            return r;
        }
        if self.rng.one_in(2) {
            r.theme_collection = Some(json!({
                "baseTheme": {
                    "name": text(self.rng),
                    "reportVersionAtImport": {"visual": "2.1.0", "report": "3.0.0", "page": "2.3.0"},
                    "type": "SharedResources",
                },
                "customTheme": {"name": "T", "type": self.of(&["RegisteredResources", "SharedResources"])},
            }));
        }
        if self.rng.one_in(2) {
            r.version_extra.insert("version".into(), json!("2.0.0"));
        }
        if self.rng.one_in(3) && !r.pages.is_empty() {
            let landing = self.rng.pick(&r.pages).name.clone();
            r.pages_extra.insert("landingPageName".into(), json!(landing));
        }
        self.unknown(&mut r.version_extra);
        self.unknown(&mut r.pages_extra);
        self.unknown(&mut r.extra);
        self.resources(&mut r);
        r
    }

    fn settings(&mut self, r: &mut Report) {
        let e = &mut r.extra;
        if self.rng.one_in(3) {
            let shown = self.rng.one_in(2).to_string();
            e.insert(
                "objects".into(),
                json!({"outspacePane": [{"properties": {"expanded": literal(json!(shown))}}]}),
            );
        }
        if self.rng.one_in(2) {
            let mut s = Properties::new();
            for key in [
                "isPersistentUserStateDisabled",
                "useStylableVisualContainerHeader",
                "defaultDrillFilterOtherVisuals",
                "allowChangeFilterTypes",
                "useEnhancedTooltips",
            ] {
                if self.rng.one_in(2) {
                    s.insert(key.into(), json!(self.rng.one_in(2)));
                }
            }
            if self.rng.one_in(2) {
                let mode = if self.shape.legacy {
                    self.of(&["AllowSummarized", "None"])
                } else {
                    self.of(&["AllowSummarized", "AllowSummarizedAndUnderlying", "None"])
                };
                s.insert("exportDataMode".into(), mode);
            }
            if self.rng.one_in(3) {
                let limits: &[&str] = if self.shape.legacy {
                    &["None", "SQLServerAS"]
                } else {
                    &[
                        "None",
                        "Shared",
                        "Premium",
                        "SQLServerAS",
                        "AzureAS",
                        "Custom",
                        "Auto",
                    ]
                };
                s.insert("queryLimitOption".into(), self.of(limits));
            }
            if self.rng.one_in(3) {
                s.insert("pagesPosition".into(), json!("Bottom"));
                s.insert("locale".into(), json!("fr-FR"));
            }
            self.unknown(&mut s);
            if !s.is_empty() {
                r.extra.insert("settings".into(), Value::Object(s));
            }
        }
        if self.rng.one_in(4) {
            r.extra.insert(
                "slowDataSourceSettings".into(),
                json!({"isCrossHighlightingDisabled": true, "isFieldWellButtonEnabled": self.rng.one_in(2)}),
            );
        }
        if self.rng.one_in(4) {
            r.extra
                .insert("publicCustomVisuals".into(), json!(["customVisual1234ABC"]));
        }
        if self.shape.legacy {
            return;
        }
        if self.rng.one_in(3) {
            let annotations = self.annotations();
            r.extra.insert("annotations".into(), annotations);
            let source = self.of(&[
                "Default",
                "SharePoint",
                "Teams",
                "QuickCreate",
                "EmbedQuickCreate",
                "Datamart",
                "DataExplore",
            ]);
            r.extra.insert("reportSource".into(), source);
        }
        if self.rng.one_in(4) {
            r.extra
                .insert("dataSourceVariables".into(), json!(text(self.rng)));
            r.extra.insert(
                "organizationCustomVisuals".into(),
                json!([{"name": "Org", "path": "org.pbiviz", "disabled": false}]),
            );
        }
    }

    fn annotations(&mut self) -> Value {
        json!([{"name": name(self.rng), "value": text(self.rng)}, {"name": "b", "value": ""}])
    }

    fn page(&mut self, n: String) -> Page {
        let options: &[&str] = if self.shape.legacy {
            &["FitToPage", "FitToWidth", "ActualSize"]
        } else {
            DISPLAY_OPTIONS
        };
        let mut p = Page {
            name: n,
            display_name: text(self.rng),
            display_option: self.rng.one_in(2).then(|| (*self.rng.pick(options)).to_string()),
            width: coordinate(self.rng),
            height: coordinate(self.rng),
            visibility: match self.rng.below(4) {
                0 => Some("HiddenInViewMode".into()),
                1 if !self.shape.legacy => Some("AlwaysVisible".into()),
                _ => None,
            },
            ..Page::default()
        };
        if self.rng.one_in(3) {
            p.filter_config = Some(self.filter_config(true));
        }
        if self.rng.one_in(3) {
            let color = literal(json!(format!("'{}'", text(self.rng))));
            p.extra.insert(
                "objects".into(),
                json!({"background": [{"properties": {"color": {"solid": {"color": color}}}}]}),
            );
        }
        if self.rng.one_in(4) {
            p.extra
                .insert("type".into(), self.of(&["Drillthrough", "Tooltip"]));
        }
        let mut used = Vec::new();
        for _ in 0..self.rng.below(6) {
            let n = object_name(self.rng, &mut used);
            let v = self.visual(n, &p.visuals);
            p.visuals.push(v);
        }
        if p.visuals.len() > 1 && self.rng.one_in(2) {
            let kinds: &[&str] = if self.shape.legacy {
                &["DataFilter", "HighlightFilter", "NoFilter"]
            } else {
                &["Default", "DataFilter", "HighlightFilter", "NoFilter"]
            };
            let (a, b) = (p.visuals[0].name.clone(), p.visuals[1].name.clone());
            p.extra.insert(
                "visualInteractions".into(),
                json!([{"source": a, "target": b, "type": self.of(kinds)}]),
            );
        }
        if self.shape.legacy {
            return p;
        }
        if self.rng.one_in(4) {
            p.extra.insert(
                "pageBinding".into(),
                json!({
                    "name": "Pod",
                    "type": self.of(&["Default", "Drillthrough", "Tooltip"]),
                    "referenceScope": self.of(&["Default", "CrossReport"]),
                    "acceptsFilterContext": self.of(&["Default", "None"]),
                    "parameters": [{"name": "P", "boundFilter": "f", "fieldExpr": self.field(), "future": 1}],
                }),
            );
        }
        if self.rng.one_in(4) {
            let a = self.annotations();
            p.extra.insert("annotations".into(), a);
            p.extra
                .insert("howCreated".into(), self.of(&["Default", "Copilot"]));
            p.extra
                .insert("autoPageGenerationConfig".into(), json!({"selector": {"x": 1}}));
        }
        if self.rng.one_in(8) {
            p.extra.insert(
                "$schema".into(),
                json!("https://developer.microsoft.com/json-schemas/fabric/item/report/definition/page/1.0.0/schema.json"),
            );
        }
        self.unknown(&mut p.extra);
        p
    }

    /// A model field as PBIR writes it, of every kind.
    fn field(&mut self) -> Value {
        let table = json!({"SourceRef": {"Entity": name(self.rng)}});
        let column = json!({"Column": {"Expression": table, "Property": name(self.rng)}});
        match self.rng.below(6) {
            0 | 1 => column,
            2 => json!({"Measure": {"Expression": table, "Property": name(self.rng)}}),
            3 | 4 => json!({"Aggregation": {"Expression": column, "Function": self.rng.below(9)}}),
            _ => json!({"HierarchyLevel": {
                "Expression": {"Hierarchy": {"Expression": table, "Hierarchy": name(self.rng)}},
                "Level": name(self.rng),
            }}),
        }
    }

    fn filter_config(&mut self, sorted: bool) -> Value {
        let mut list = Vec::new();
        for i in 0..self.rng.below(4) {
            let mut f = Properties::new();
            f.insert(
                "name".into(),
                json!(format!("Filter{i}_{}", self.rng.below(1000))),
            );
            if self.rng.one_in(2) {
                f.insert("displayName".into(), json!(text(self.rng)));
            }
            if self.rng.one_in(2) {
                f.insert("ordinal".into(), json!(self.rng.below(9)));
            }
            f.insert("field".into(), self.field());
            f.insert("type".into(), self.of(FILTER_TYPES));
            if self.rng.one_in(2) {
                f.insert(
                    "filter".into(),
                    json!({
                        "Version": 2,
                        "From": [{"Name": "t", "Entity": name(self.rng), "Type": 0}],
                        "Where": [{"Condition": {"In": {
                            "Expressions": [{"Column": {"Expression": {"SourceRef": {"Source": "t"}}, "Property": "C"}}],
                            "Values": [[{"Literal": {"Value": format!("'{}'", text(self.rng))}}], [{"Literal": {"Value": "null"}}]],
                        }}}],
                    }),
                );
            }
            if self.rng.one_in(2) {
                let created = if self.shape.legacy {
                    // `Auto` is the absence of the legacy code
                    &FILTER_CREATED[..FILTER_CREATED.len() - 1]
                } else {
                    FILTER_CREATED
                };
                f.insert("howCreated".into(), self.of(created));
            }
            for key in ["isHiddenInViewMode", "isLockedInViewMode"] {
                if self.rng.one_in(3) {
                    f.insert(key.into(), json!(self.rng.one_in(2)));
                }
            }
            if self.rng.one_in(3) {
                f.insert(
                    "objects".into(),
                    json!({"general": [{"properties": {"requireSingleSelect": literal(json!("true"))}}]}),
                );
            }
            self.unknown(&mut f);
            list.push(Value::Object(f));
        }
        let mut c = Properties::new();
        if !list.is_empty() || !self.shape.legacy {
            c.insert("filters".into(), Value::Array(list));
        }
        if c.is_empty() || (sorted && self.rng.one_in(2)) {
            c.insert("filterSortOrder".into(), self.of(SORT_ORDERS));
        }
        self.unknown(&mut c);
        Value::Object(c)
    }

    fn visual(&mut self, n: String, before: &[Visual]) -> Visual {
        let groups: Vec<&Visual> = before
            .iter()
            .filter(|v| v.extra.contains_key("visualGroup"))
            .collect();
        let mut v = Visual {
            name: n,
            position: Position {
                x: coordinate(self.rng),
                y: coordinate(self.rng),
                z: coordinate(self.rng),
                width: coordinate(self.rng),
                height: coordinate(self.rng),
                tab_order: self.rng.one_in(2).then(|| self.rng.below(20_000) as i64),
            },
            parent_group: (!groups.is_empty() && self.rng.one_in(2))
                .then(|| self.rng.pick(&groups).name.clone()),
            ..Visual::default()
        };
        if !self.shape.legacy {
            if self.rng.one_in(6) {
                v.extra.insert("position".into(), json!({"angle": 90}));
            }
            if self.rng.one_in(4) {
                let a = self.annotations();
                v.extra.insert("annotations".into(), a);
            }
            self.unknown(&mut v.extra);
        }
        if self.rng.one_in(4) {
            v.extra.insert("howCreated".into(), self.of(VISUAL_CREATED));
        }
        if self.rng.one_in(4) {
            v.extra.insert(
                "visualGroup".into(),
                json!({"displayName": text(self.rng), "groupMode": self.of(&["ScaleMode", "ScrollMode"])}),
            );
            return v;
        }
        v.visual_type = Some((*self.rng.pick(VISUAL_TYPES)).to_string());
        v.is_hidden = self.rng.one_in(4);
        if self.rng.one_in(3) {
            v.filter_config = Some(self.filter_config(true));
        }
        if self.rng.one_in(4) {
            v.visual_extra
                .insert("autoSelectVisualType".into(), json!(self.rng.one_in(2)));
        }
        match self.rng.below(4) {
            0 => {}
            1 => v.fields = self.fields(),
            _ => {
                let q = self.query();
                v.fields = query::derive(Some(&q));
                v.visual_extra.insert("query".into(), q);
            }
        }
        if self.rng.one_in(3) {
            v.visual_extra.insert(
                "expansionStates".into(),
                json!([{"roles": ["Rows"], "levels": [{"queryRefs": ["T.C"], "isCollapsed": true}], "root": {}}]),
            );
        }
        for key in ["objects", "visualContainerObjects"] {
            if self.rng.one_in(2) {
                let mut objects = Properties::new();
                objects.insert(
                    "title".into(),
                    json!([
                        {"properties": {"text": literal(json!(format!("'{}'", text(self.rng))))}},
                        {"properties": {"show": literal(json!("true"))}, "selector": {"metadata": "T.C"}},
                    ]),
                );
                self.unknown(&mut objects);
                v.visual_extra.insert(key.into(), Value::Object(objects));
            }
        }
        if self.rng.one_in(4) {
            v.visual_extra.insert(
                "syncGroup".into(),
                json!({"groupName": text(self.rng), "fieldChanges": true, "filterChanges": false}),
            );
        }
        if self.rng.one_in(2) {
            v.visual_extra
                .insert("drillFilterOtherVisuals".into(), json!(self.rng.one_in(2)));
        }
        if !self.shape.legacy {
            self.unknown(&mut v.visual_extra);
        }
        v
    }

    /// Bindings alone, as a new visual has them: the writer makes the query.
    fn fields(&mut self) -> Vec<FieldBinding> {
        let mut out: Vec<FieldBinding> = Vec::new();
        for role in ROLES.iter().take(1 + self.rng.below(ROLES.len())) {
            for _ in 0..self.rng.below(3) {
                let (table, item) = (name(self.rng), name(self.rng));
                let field = match self.rng.below(3) {
                    0 => FieldRef::Column { table, column: item },
                    1 => FieldRef::Measure { table, measure: item },
                    _ => FieldRef::Aggregation {
                        table,
                        column: item,
                        function: (*self.rng.pick(FUNCTIONS)).to_string(),
                    },
                };
                if out.iter().any(|b| b.field == field) {
                    continue;
                }
                let value = !matches!(field, FieldRef::Column { .. });
                out.push(FieldBinding {
                    role: (*role).to_string(),
                    field,
                    display_name: self.rng.one_in(4).then(|| format!("{}n", text(self.rng))),
                    show_as: (value && self.rng.one_in(4)).then(|| {
                        *self
                            .rng
                            .pick(&[ShowAs::GrandTotal, ShowAs::ColumnTotal, ShowAs::RowTotal])
                    }),
                });
            }
        }
        out
    }

    fn query(&mut self) -> Value {
        let mut state = Properties::new();
        let mut refs = 0;
        let mut first = None;
        for role in ROLES.iter().take(1 + self.rng.below(ROLES.len())) {
            let mut list = Vec::new();
            for _ in 0..1 + self.rng.below(3) {
                refs += 1;
                let field = self.field();
                first.get_or_insert(field.clone());
                let mut p = Properties::new();
                p.insert("field".into(), field);
                p.insert("queryRef".into(), json!(format!("T.C{refs}")));
                p.insert("nativeQueryRef".into(), json!(format!("C{refs}")));
                if self.rng.one_in(3) {
                    p.insert("active".into(), json!(true));
                }
                if self.rng.one_in(4) {
                    p.insert("displayName".into(), json!(format!("{}n", text(self.rng))));
                }
                if self.rng.one_in(6) && !self.shape.legacy {
                    p.insert("format".into(), json!("#,0"));
                    self.unknown(&mut p);
                }
                list.push(Value::Object(p));
            }
            let mut r = Properties::new();
            r.insert("projections".into(), Value::Array(list));
            if self.rng.one_in(6) {
                r.insert("showAll".into(), json!(true));
            }
            state.insert((*role).into(), Value::Object(r));
        }
        let mut q = Properties::new();
        q.insert("queryState".into(), Value::Object(state));
        if let Some(field) = first.filter(|_| self.rng.one_in(3)) {
            q.insert(
                "sortDefinition".into(),
                json!({"sort": [{"field": field, "direction": self.of(&["Ascending", "Descending"])}], "isDefaultSort": true}),
            );
        }
        if !self.shape.legacy {
            self.unknown(&mut q);
        }
        Value::Object(q)
    }

    fn bookmarks(&mut self, r: &mut Report) {
        let mut used = Vec::new();
        for _ in 0..self.rng.below(4) {
            let n = object_name(self.rng, &mut used);
            let page = r.pages.first().map_or("p", |p| p.name.as_str());
            let mut d = Properties::new();
            d.insert("displayName".into(), json!(text(self.rng)));
            d.insert("name".into(), json!(n));
            d.insert(
                "explorationState".into(),
                json!({
                    "version": "1.3",
                    "activeSection": page,
                    "sections": {page: {"visualContainers": {"v": {"singleVisual": {
                        "visualType": "card",
                        "display": {"mode": *self.rng.pick(&["maximize", "spotlight", "elevation", "hidden"])},
                    }}}}},
                }),
            );
            if self.rng.one_in(2) {
                d.insert(
                    "options".into(),
                    json!({"targetVisualNames": ["v"], "suppressData": self.rng.one_in(2)}),
                );
            }
            self.unknown(&mut d);
            r.bookmarks.push(NamedDocument {
                name: n,
                document: Value::Object(d).into(),
            });
        }
    }

    fn resources(&mut self, r: &mut Report) {
        const FILES: &[&str] = &[
            "logo.png",
            "my logo.png",
            "a#b%41+c&d=e;f,g@h!.png",
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd}.svg",
            "\u{1f4c8}.json",
            "e\u{301}.png",
            "no extension",
            "archive.tar.gz",
            ".hidden",
            "[1](2){3}.jpg",
        ];
        let mut items = Vec::new();
        for file in FILES {
            if self.rng.one_in(4) {
                items.push(json!({"name": file, "path": file, "type": "Image"}));
                let bytes = self.bytes();
                self.resource(r, format!("StaticResources/RegisteredResources/{file}"), bytes);
            }
        }
        if !items.is_empty() {
            r.extra.insert(
                "resourcePackages".into(),
                json!([{"name": "RegisteredResources", "type": "RegisteredResources", "items": items}]),
            );
        }
        if self.rng.one_in(3) {
            let bytes = self.bytes();
            self.resource(
                r,
                "StaticResources/SharedResources/BaseThemes/CY24SU10.json".into(),
                bytes,
            );
        }
        if self.rng.one_in(3) {
            let folder = "CustomVisuals/customVisual1234ABC";
            self.resource(r, format!("{folder}/package.json"), b"{\"v\": 1}".to_vec());
            let bytes = self.bytes();
            self.resource(r, format!("{folder}/resources/visual.pbiviz.json"), bytes);
        }
        if self.rng.one_in(3) {
            let document = json!({"name": "extension", "entities": [{"name": "T", "measures": [{"name": "M", "dataType": "Double", "expression": "1"}]}]});
            self.resource(
                r,
                "definition/reportExtensions.json".into(),
                document.to_string().into_bytes(),
            );
        }
        if self.shape.unknown && self.rng.one_in(3) {
            self.resource(r, "definition/future.json".into(), b"{ \"a\":1 }\r\n".to_vec());
            let bytes = self.bytes();
            self.resource(r, "definition/future/deep/er.bin".into(), bytes);
        }
        let mut documents = Vec::new();
        for p in &r.pages {
            for v in &p.visuals {
                if self.rng.one_in(6) {
                    let state = json!({"position": {"x": 1, "y": 2.5, "width": 3, "height": 4, "z": 0}});
                    documents.push((
                        format!("definition/pages/{}/visuals/{}/mobile.json", p.name, v.name),
                        state,
                    ));
                }
            }
            if self.shape.unknown && self.rng.one_in(8) {
                documents.push((format!("definition/pages/{}/future.json", p.name), json!([1])));
            }
        }
        if !r.bookmarks.is_empty() && self.rng.one_in(2) {
            let names: Vec<&str> = r.bookmarks.iter().map(|b| b.name.as_str()).collect();
            let (first, rest) = names.split_at(1);
            let mut list = vec![json!({"name": first[0]})];
            if !rest.is_empty() {
                list.push(json!({"name": "group", "displayName": text(self.rng), "children": rest}));
            }
            documents.push((
                "definition/bookmarks/bookmarks.json".into(),
                json!({"items": list, "future": true}),
            ));
        }
        for (path, document) in documents {
            self.resource(r, path, document.to_string().into_bytes());
        }
        r.resources.sort_by(|a, b| a.path.cmp(&b.path));
    }

    fn resource(&mut self, r: &mut Report, path: String, bytes: Vec<u8>) {
        r.resources.push(Resource { path, bytes });
    }

    fn bytes(&mut self) -> Vec<u8> {
        match self.rng.below(5) {
            0 => Vec::new(),
            1 => text(self.rng).into_bytes(),
            2 => b"\xef\xbb\xbf{\"name\": \"theme\"}\r\n".to_vec(),
            3 => b"\xff\xfe\x00\x01PK\x03\x04".to_vec(),
            _ => (0..self.rng.below(3000)).map(|_| self.rng.next() as u8).collect(),
        }
    }
}
