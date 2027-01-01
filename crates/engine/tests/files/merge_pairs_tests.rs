//! `file.merge` over generated pairs of changes: two people each edit a copy of one synthetic
//! project at random, and the two are merged both ways round, in every format a project comes in.
//!
//! - Swapping the sides gives the same project, and the same conflicts with their sides swapped.
//! - Where the two touched different things, there is no conflict and the merge says what the two
//!   edits say made one after the other.
//! - Where both touched one thing, a conflict says so, and either side's way out of it is that
//!   side's.
//!
//! `BICRAFT_FUZZ_CASES=N` runs N pairs per format instead of the gate's (`cargo xtask heavy`,
//! docs/dev/checks.md, "The long runs"), `BICRAFT_FUZZ_SEED=S` others.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use bicraft_diff::{Input, Options};
use bicraft_engine::Session;
use bicraft_model::{Column, DataType, Measure, NamedExpression, Relationship, SemanticModel, Table};
use bicraft_report::{FieldBinding, FieldRef, NamedDocument, Page, Position, Report, Visual};
use serde_json::{Value, json};

use crate::tempdir::TempDir;

/// Pairs per format in the gate.
const PAIRS: usize = 120;

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(n.max(1)).unwrap()).unwrap()
    }
}

#[derive(Clone)]
pub(super) struct Project {
    pub(super) model: SemanticModel,
    pub(super) report: Report,
}

// ---- the base project -----------------------------------------------------------------------

pub(super) fn base() -> Project {
    let measure = |n: usize| {
        json!({"name": format!("M{n}"), "expression": format!("SUM(Sales[Amount]) + {n}"),
               "formatString": "0", "lineageTag": format!("m{n}")})
    };
    let columns = |names: &[&str]| -> Vec<Value> {
        names
            .iter()
            .map(|n| {
                json!({"name": n, "dataType": "int64", "sourceColumn": n, "lineageTag": format!("c-{n}"),
                       "summarizeBy": "none"})
            })
            .collect()
    };
    let query = |n: usize| {
        json!({"name": "p", "mode": "import", "source": {"type": "m",
               "expression": ["let", &format!("    Source = {n}"), "in", "    Source"]}})
    };
    let bim = json!({"name": "Shop", "compatibilityLevel": 1600, "model": {
        "culture": "en-US",
        "tables": [
            {"name": "Sales", "lineageTag": "t-sales",
             "columns": columns(&["Amount", "DateKey", "StoreKey", "Qty", "Cost"]),
             "measures": [measure(0), measure(1), measure(2), measure(3)],
             "partitions": [query(1)]},
            {"name": "Date", "lineageTag": "t-date",
             "columns": columns(&["DateKey", "Year", "Month", "Day"]),
             "hierarchies": [{"name": "Calendar", "lineageTag": "h", "levels": [
                {"name": "Year", "ordinal": 0, "column": "Year", "lineageTag": "l-Year"},
                {"name": "Month", "ordinal": 1, "column": "Month", "lineageTag": "l-Month"}]}],
             "partitions": [query(2)]},
            {"name": "Stores", "lineageTag": "t-stores",
             "columns": columns(&["StoreKey", "City"]), "partitions": [query(3)]},
            {"name": "Notes", "lineageTag": "t-notes", "columns": columns(&["Text"]),
             "partitions": [query(4)]},
            {"name": "Time", "lineageTag": "t-time", "calculationGroup": {"calculationItems": [
                {"name": "Now", "ordinal": 0, "expression": "SELECTEDMEASURE()"},
                {"name": "Twice", "ordinal": 1, "expression": "SELECTEDMEASURE() * 2"}]},
             "columns": [{"name": "Item", "dataType": "string", "sourceColumn": "Name", "lineageTag": "c-Item"}],
             "partitions": [{"name": "Time", "mode": "import", "source": {"type": "calculationGroup"}}]}
        ],
        "relationships": [
            {"name": "r-date", "fromTable": "Sales", "fromColumn": "DateKey", "toTable": "Date", "toColumn": "DateKey"},
            {"name": "r-store", "fromTable": "Sales", "fromColumn": "StoreKey", "toTable": "Stores", "toColumn": "StoreKey"}
        ],
        "expressions": [{"name": "Root", "kind": "m", "expression": "\"a\"", "lineageTag": "e-root"}],
        "roles": [{"name": "Reader", "modelPermission": "read",
                   "tablePermissions": [{"name": "Stores", "filterExpression": "[City] = 1"}]}],
        "annotations": [{"name": "PBI_QueryOrder", "value": "[\"Sales\",\"Date\",\"Stores\",\"Notes\"]"},
                        {"name": "PBI_ProTooling", "value": "[\"DevMode\"]"}]
    }});
    let pages = (0..3)
        .map(|p| Page {
            name: format!("page{p}"),
            display_name: format!("Page {p}"),
            display_option: Some("FitToPage".into()),
            width: 1280.0,
            height: 720.0,
            visuals: (0..3).map(|v| visual(&format!("p{p}v{v}"), v)).collect(),
            ..Page::default()
        })
        .collect();
    Project {
        model: bicraft_tmsl::from_value(&bim).unwrap(),
        report: Report {
            pages,
            active_page: Some("page0".into()),
            bookmarks: vec![bookmark("b0"), bookmark("b1")],
            ..Report::default()
        },
    }
}

/// The base project as `format` holds it.
pub(super) fn base_in(format: &str) -> Project {
    let mut base = base();
    if format == "legacy" {
        base.report = bicraft_layout::read_layout(legacy()).unwrap();
    }
    base
}

/// The base project's report as the legacy `report.json` writes it.
fn legacy() -> &'static str {
    static TEXT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TEXT.get_or_init(|| {
        let empty = r#"{"config":"{\"version\":\"5.50\"}","layoutOptimization":0,"sections":[]}"#;
        let mut report = base().report;
        let read = bicraft_layout::read_layout(empty).unwrap();
        report.extra = read.extra;
        let text = bicraft_layout::write_layout(empty, &report).unwrap();
        // on lines of its own, as a project saves it
        serde_json::to_string_pretty(&serde_json::from_str::<Value>(&text).unwrap()).unwrap()
    })
}

/// `p` written and read, with the measures it renames since `base` renamed as the command does it: what shows or
/// names them, on either side, follows.
fn names_followed(p: &Project, base: &Project, at: &Path, format: &str) -> Project {
    let mut p = p.clone();
    let mut renames = Vec::new();
    for was in base.model.tables.iter().flat_map(|t| &t.measures) {
        let tag = was.lineage_tag.as_deref().unwrap();
        if let Some(m) = measure(&mut p.model, tag)
            && m.name != was.name
        {
            renames.push((was.name.clone(), std::mem::replace(&mut m.name, was.name.clone())));
        }
    }
    let at = write(&p, at, format);
    if !renames.is_empty() {
        let to = at.join("Shop.Report/definition.pbir");
        if !to.exists() {
            let model =
                r#"{"version": "1.0", "datasetReference": {"byPath": {"path": "../Shop.SemanticModel"}}}"#;
            std::fs::write(to, model).unwrap();
        }
        let mut s = Session::new();
        s.execute("file.open", &json!({"path": at.join("Shop.pbip")}))
            .unwrap();
        for (old, new) in renames {
            let p = json!({"name": old, "new_name": new, "update_report": true});
            s.execute("measure.rename", &p).unwrap();
        }
        s.execute("file.save", &json!({})).unwrap();
    }
    read(&at)
}

/// A measure in the visual's values: its projection follows from it.
fn field(n: &str) -> FieldBinding {
    FieldBinding {
        role: "Values".into(),
        field: FieldRef::Measure {
            table: "Sales".into(),
            measure: n.into(),
        },
        ..FieldBinding::default()
    }
}

pub(super) fn literal(v: &str) -> Value {
    json!({"expr": {"Literal": {"Value": v}}})
}

pub(super) fn visual(name: &str, i: usize) -> Visual {
    let extra = json!({
        "objects": {"values": [
            {"properties": {"wordWrap": literal("true")}},
            {"selector": {"metadata": "Sales.M0"}, "properties": {"fontSize": literal("10D")}}]},
        "visualContainerObjects": {"title": [{"properties": {"text": literal("'Title'")}}]}
    });
    Visual {
        name: name.into(),
        position: Position {
            x: 10.0 + 300.0 * i as f64,
            y: 20.0,
            z: i as f64,
            width: 280.0,
            height: 200.5,
            tab_order: Some(i64::try_from(i).unwrap()),
        },
        visual_type: Some("tableEx".into()),
        fields: vec![field("M0"), field("M1")],
        visual_extra: extra.as_object().unwrap().clone(),
        ..Visual::default()
    }
}

fn bookmark(name: &str) -> NamedDocument {
    NamedDocument {
        name: name.into(),
        document: json!({"name": name, "displayName": format!("Bookmark {name}"),
            "explorationState": {"version": "1.3", "activeSection": "page0", "sections": {}}})
        .into(),
    }
}

// ---- the edits ------------------------------------------------------------------------------

/// One edit: what it touches (`object/property`; an object whole when it is deleted), the ordered
/// list it adds to or reorders, and what it does.
struct Edit {
    touches: Vec<String>,
    list: Option<String>,
    apply: Box<dyn Fn(&mut Project)>,
}

fn edit(touches: &[String], list: Option<String>, apply: impl Fn(&mut Project) + 'static) -> Edit {
    Edit {
        touches: touches.to_vec(),
        list,
        apply: Box::new(apply),
    }
}

/// Objects are found by what a rename leaves alone.
pub(super) fn table<'m>(m: &'m mut SemanticModel, tag: &str) -> Option<&'m mut Table> {
    m.tables
        .iter_mut()
        .find(|t| t.lineage_tag.as_deref() == Some(tag))
}

pub(super) fn measure<'m>(m: &'m mut SemanticModel, tag: &str) -> Option<&'m mut Measure> {
    m.tables
        .iter_mut()
        .flat_map(|t| t.measures.iter_mut())
        .find(|x| x.lineage_tag.as_deref() == Some(tag))
}

fn column<'m>(m: &'m mut SemanticModel, tag: &str) -> Option<&'m mut Column> {
    m.tables
        .iter_mut()
        .flat_map(|t| t.columns.iter_mut())
        .find(|x| x.lineage_tag.as_deref() == Some(tag))
}

fn page<'r>(r: &'r mut Report, name: &str) -> Option<&'r mut Page> {
    r.pages.iter_mut().find(|p| p.name == name)
}

fn on_visual(r: &mut Report, name: &str, f: impl Fn(&mut Visual)) {
    r.pages
        .iter_mut()
        .flat_map(|p| p.visuals.iter_mut())
        .filter(|v| v.name == name)
        .for_each(f);
}

/// A named array of a table (`levels` of its hierarchy, `calculationItems` of its group).
fn numbered(p: &mut Project, list: &str, f: impl Fn(&mut Vec<Value>)) {
    let slot = if list == "levels" {
        table(&mut p.model, "t-date")
            .and_then(|t| t.extra.get_mut("hierarchies")?.get_mut(0)?.get_mut("levels"))
    } else {
        table(&mut p.model, "t-time")
            .and_then(|t| t.extra.get_mut("calculationGroup")?.get_mut("calculationItems"))
    };
    let Some(Value::Array(items)) = slot else {
        return;
    };
    items.sort_by_key(|i| i["ordinal"].as_u64());
    f(items);
    for (i, item) in items.iter_mut().enumerate() {
        item["ordinal"] = json!(i);
    }
}

fn query_order(m: &mut SemanticModel, f: impl Fn(&mut Vec<String>)) {
    let a = m
        .annotations
        .iter_mut()
        .find(|a| a.name == "PBI_QueryOrder")
        .unwrap();
    let mut names: Vec<String> = serde_json::from_str(&a.value).unwrap();
    f(&mut names);
    a.value = serde_json::to_string(&names).unwrap();
}

const KINDS: usize = 43;

/// A random edit by `who` (`a` or `b`), the `n`th of theirs: what it adds has a name of its own.
fn random(r: &mut Rng, who: &'static str, n: usize) -> Edit {
    let id = format!("{who}{n}");
    let (m, v, p) = (r.below(4), r.below(3), r.below(3));
    let (mt, vn, pn) = (format!("m{m}"), format!("p{p}v{v}"), format!("page{p}"));
    let (ms, vs, ps) = (
        format!("measure:{mt}"),
        format!("page:{pn}/visual:{vn}"),
        format!("page:{pn}"),
    );
    let cols = ["Qty", "Cost", "Year", "City"];
    let ct = format!("c-{}", cols[r.below(cols.len())]);
    let cs = format!("column:{ct}");
    let value = r.below(1000);
    match r.below(KINDS) {
        0 | 1 => {
            let t = ["t-sales", "t-date", "t-stores"][r.below(3)];
            edit(&[format!("table:{t}/measure:{id}")], None, move |p| {
                let new = Measure {
                    name: format!("New {id}"),
                    expression: format!("{value} + 1"),
                    lineage_tag: Some(format!("tag-{id}")),
                    ..Measure::default()
                };
                table(&mut p.model, t).unwrap().measures.push(new);
            })
        }
        2 | 3 => edit(&[format!("{ms}/expression")], None, move |p| {
            if let Some(x) = measure(&mut p.model, &mt) {
                x.expression = format!("COUNTROWS(Sales) + {value} + \"{id}\"");
            }
        }),
        4 => edit(&[format!("{ms}/format")], None, move |p| {
            if let Some(x) = measure(&mut p.model, &mt) {
                x.format_string = Some(format!("0.0 \"{id}\""));
            }
        }),
        5 => edit(&[format!("{ms}/description")], None, move |p| {
            if let Some(x) = measure(&mut p.model, &mt) {
                x.description = Some(format!("Said by {id}\non two lines"));
            }
        }),
        6 => edit(&[format!("{ms}/name")], None, move |p| {
            if let Some(x) = measure(&mut p.model, &mt) {
                x.name = format!("Renamed {id}");
            }
        }),
        7 => edit(&[ms], None, move |p| {
            for t in &mut p.model.tables {
                t.measures.retain(|x| x.lineage_tag.as_deref() != Some(&mt));
            }
        }),
        8 => edit(&[format!("{cs}/hidden")], None, move |p| {
            if let Some(c) = column(&mut p.model, &ct) {
                c.is_hidden = true;
            }
        }),
        9 => edit(&[format!("{cs}/format")], None, move |p| {
            if let Some(c) = column(&mut p.model, &ct) {
                c.format_string = Some(format!("#,0 \"{id}\""));
            }
        }),
        10 => edit(&[format!("table:t-sales/column:{id}")], None, move |p| {
            table(&mut p.model, "t-sales").unwrap().columns.push(Column {
                name: format!("Col {id}"),
                data_type: DataType::String,
                source_column: Some(format!("Col {id}")),
                lineage_tag: Some(format!("tag-{id}")),
                ..Column::default()
            });
        }),
        // the order of measures and tables says nothing
        11 => edit(&[], None, |p| {
            table(&mut p.model, "t-sales").unwrap().measures.reverse();
        }),
        12 => edit(&[format!("table:{id}")], Some("queries".into()), move |p| {
            let mut new = table(&mut base().model, "t-notes").unwrap().clone();
            new.name = format!("Table {id}");
            new.lineage_tag = Some(format!("tag-{id}"));
            new.columns.clear();
            new.columns.push(Column {
                name: "K".into(),
                data_type: DataType::Int64,
                source_column: Some("K".into()),
                lineage_tag: Some(format!("tag-{id}-k")),
                ..Column::default()
            });
            let name = new.name.clone();
            p.model.tables.push(new);
            query_order(&mut p.model, |q| q.push(name.clone()));
        }),
        13 => edit(
            // (what names the table follows it: a relationship the other side deleted goes)
            &["table:t-stores/name".into()],
            Some("queries".into()),
            move |p| {
                let new = format!("Stores {id}");
                let old = table(&mut p.model, "t-stores").unwrap().name.clone();
                table(&mut p.model, "t-stores").unwrap().name.clone_from(&new);
                for r in &mut p.model.relationships {
                    if r.to_table == old {
                        r.to_table.clone_from(&new);
                    }
                }
                for t in p.model.roles.iter_mut().flat_map(|r| &mut r.table_permissions) {
                    if t.table == old {
                        t.table.clone_from(&new);
                    }
                }
                query_order(&mut p.model, |q| {
                    if let Some(x) = q.iter_mut().find(|x| **x == old) {
                        x.clone_from(&new);
                    }
                });
            },
        ),
        14 => edit(&["table:t-notes".into()], Some("queries".into()), |p| {
            p.model
                .tables
                .retain(|t| t.lineage_tag.as_deref() != Some("t-notes"));
            query_order(&mut p.model, |q| q.retain(|x| x != "Notes"));
        }),
        15 => edit(&["table:t-notes/description".into()], None, move |p| {
            if let Some(t) = table(&mut p.model, "t-notes") {
                t.description = Some(format!("Notes of {id}"));
            }
        }),
        16 => edit(&["relationship:r-date/active".into()], None, |p| {
            for r in p.model.relationships.iter_mut().filter(|r| r.name == "r-date") {
                r.is_active = false;
            }
        }),
        17 => edit(&["relationship:r-date/filter".into()], None, |p| {
            for r in p.model.relationships.iter_mut().filter(|r| r.name == "r-date") {
                r.cross_filtering_behavior = Some("bothDirections".into());
            }
        }),
        18 => edit(&["role:Reader/filter".into()], None, move |p| {
            p.model.roles[0].table_permissions[0].filter_expression =
                Some(format!("[City] = {value} && {id:?} <> \"\""));
        }),
        19 => edit(&["expression:Root".into()], None, move |p| {
            for e in p.model.expressions.iter_mut().filter(|e| e.name == "Root") {
                e.expression = format!("\"{id}\"");
            }
        }),
        20 | 21 => {
            let list = ["levels", "calculationItems"][r.below(2)];
            let at = r.below(3);
            edit(&[format!("{list}:{id}")], Some(list.into()), move |p| {
                numbered(p, list, |items| {
                    let new = if list == "levels" {
                        json!({"name": format!("L{id}"), "ordinal": 0, "column": "Day", "lineageTag": format!("tag-{id}")})
                    } else {
                        json!({"name": format!("I{id}"), "ordinal": 0, "expression": format!("{value}")})
                    };
                    items.insert(at.min(items.len()), new);
                });
            })
        }
        22 => {
            let list = ["levels", "calculationItems"][r.below(2)];
            edit(&[format!("{list}/order")], Some(list.into()), move |p| {
                numbered(p, list, |items| items.swap(0, 1));
            })
        }
        23 | 24 => edit(&[format!("{vs}/position")], None, move |p| {
            on_visual(&mut p.report, &vn, |v| {
                v.position.x = value as f64 + 0.125;
                v.position.y = value as f64 / 3.0;
            });
        }),
        25 => edit(&[format!("{vs}/title")], None, move |p| {
            on_visual(&mut p.report, &vn, |v| {
                v.visual_extra["visualContainerObjects"]["title"][0]["properties"]["text"] =
                    literal(&format!("'Title {id}'"));
            });
        }),
        26 => edit(&[format!("{ps}/visual:{id}")], None, move |p| {
            if let Some(page) = page(&mut p.report, &pn) {
                page.visuals.push(visual(&format!("v{id}"), 3));
            }
        }),
        27 => edit(&[vs], None, move |p| {
            for page in &mut p.report.pages {
                page.visuals.retain(|v| v.name != vn);
            }
        }),
        28 => edit(
            &[format!("{vs}/field:{id}")],
            Some(format!("fields:{vn}")),
            move |p| {
                on_visual(&mut p.report, &vn, |v| {
                    v.fields.push(field(&format!("F{id}")));
                });
            },
        ),
        29 => edit(&[format!("{vs}/format:{id}")], None, move |p| {
            on_visual(&mut p.report, &vn, |v| {
                let list = v.visual_extra["objects"]["values"].as_array_mut().unwrap();
                list.push(json!({"selector": {"metadata": format!("Sales.{id}")},
                                 "properties": {"fontSize": literal("12D")}}));
            });
        }),
        30 => edit(&[format!("page:{id}")], Some("pages".into()), move |p| {
            p.report.pages.push(Page {
                name: format!("new{id}"),
                display_name: format!("New {id}"),
                width: 1280.0,
                height: 720.0,
                visuals: vec![visual(&format!("{id}v"), 0)],
                ..Page::default()
            });
            p.report.active_page = Some(format!("new{id}"));
        }),
        31 => edit(&[ps], None, move |p| {
            p.report.pages.retain(|x| x.name != pn);
            if p.report.active_page.as_ref() == Some(&pn) {
                p.report.active_page = p.report.pages.first().map(|p| p.name.clone());
            }
        }),
        32 => edit(&[format!("{ps}/title")], None, move |p| {
            if let Some(page) = page(&mut p.report, &pn) {
                page.display_name = format!("Page {id}");
            }
        }),
        // the last object of a list takes its file with it
        33 => {
            let name = ["r-date", "r-store"][r.below(2)];
            edit(&[format!("relationship:{name}")], None, move |p| {
                p.model.relationships.retain(|r| r.name != name);
            })
        }
        34 => edit(
            &["relationship:r-date".into(), "relationship:r-store".into()],
            None,
            |p| {
                p.model
                    .relationships
                    .retain(|r| !["r-date", "r-store"].contains(&r.name.as_str()))
            },
        ),
        35 => edit(&[format!("relationship:{id}")], None, move |p| {
            p.model.relationships.push(Relationship {
                name: format!("r-{id}"),
                from_table: "Sales".into(),
                from_column: ["Qty", "Cost"][usize::from(who == "b")].into(),
                to_table: "Date".into(),
                to_column: ["Year", "Month", "Day"][n % 3].into(),
                ..Relationship::default()
            });
        }),
        36 => edit(&["expression:Root".into()], None, |p| {
            p.model.expressions.retain(|e| e.name != "Root")
        }),
        37 => edit(&[format!("expression:{id}")], None, move |p| {
            p.model.expressions.push(NamedExpression {
                name: format!("Query {id}"),
                kind: "m".into(),
                expression: format!("{value}"),
                lineage_tag: Some(format!("tag-{id}")),
                ..NamedExpression::default()
            });
        }),
        38 => edit(
            &["bookmark:b0".into(), "bookmark:b1".into()],
            Some("bookmarks".into()),
            |p| {
                p.report
                    .bookmarks
                    .retain(|b| !["b0", "b1"].contains(&b.name.as_str()))
            },
        ),
        40 => edit(&["pages/order".into()], Some("pages".into()), |p| {
            p.report.pages.sort_by_key(|p| match p.name.as_str() {
                "page2" => 0,
                "page0" => 1,
                "page1" => 2,
                _ => 3,
            });
        }),
        41 => edit(&["bookmarks/order".into()], Some("bookmarks".into()), |p| {
            p.report.bookmarks.reverse();
        }),
        39 => edit(&["bookmark:b0/title".into()], None, move |p| {
            for b in p.report.bookmarks.iter_mut().filter(|b| b.name == "b0") {
                std::sync::Arc::make_mut(&mut b.document)["displayName"] = json!(format!("Renamed {id}"));
            }
        }),
        _ => edit(
            &[format!("bookmark:new-{id}")],
            Some("bookmarks".into()),
            move |p| {
                p.report.bookmarks.push(bookmark(&format!("bm{id}")));
            },
        ),
    }
}

/// Whether two edits touch one thing: the same property, or a property of an object the other
/// deletes.
fn overlap(a: &str, b: &str) -> bool {
    let below = |x: &str, y: &str| {
        x.strip_prefix(y)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    below(a, b) || below(b, a)
}

// ---- files ----------------------------------------------------------------------------------

pub(super) fn write(p: &Project, dir: &Path, format: &str) -> PathBuf {
    let put = |rel: &str, bytes: &[u8]| {
        let path = rel.split('/').fold(dir.to_path_buf(), |d, x| d.join(x));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    put("Shop.pbip", b"{\n  \"version\": \"1.0\"\n}\n");
    if format == "tmsl" {
        put(
            "Shop.SemanticModel/model.bim",
            bicraft_tmsl::write(&p.model).as_bytes(),
        );
    } else {
        for (rel, text) in bicraft_tmdl::write_documents(&p.model) {
            put(&format!("Shop.SemanticModel/definition/{rel}"), text.as_bytes());
        }
    }
    if format == "legacy" {
        let text = bicraft_layout::write_layout(legacy(), &p.report).unwrap();
        put("Shop.Report/report.json", text.as_bytes());
        return dir.to_path_buf();
    }
    for (rel, bytes) in bicraft_pbir::write_documents(&p.report) {
        put(&format!("Shop.Report/{rel}"), &bytes);
    }
    dir.to_path_buf()
}

pub(super) fn read(dir: &Path) -> Project {
    let project = bicraft_pbip::locate(dir).unwrap();
    Project {
        model: bicraft_pbip::read_model(&project).unwrap(),
        report: bicraft_pbip::read_report(&project).unwrap(),
    }
}

fn differences(a: &Project, b: &Project) -> Vec<Value> {
    let input = |p| -> Input<'_> {
        let p: &Project = p;
        Input {
            model: Some(&p.model),
            report: Some(&p.report),
            data: None,
        }
    };
    let d = bicraft_diff::diff(&input(a), &input(b), &Options::default());
    d.changes
        .iter()
        .map(|c| serde_json::to_value(c).unwrap())
        .collect()
}

/// `p` with every ordered list sorted by name.
fn unordered(p: &mut Project) {
    for list in ["levels", "calculationItems"] {
        numbered(p, list, |items| {
            items.sort_by_key(|i| i["name"].to_string());
        });
    }
    query_order(&mut p.model, |q| q.sort());
    p.report.pages.sort_by(|a, b| a.name.cmp(&b.name));
    p.report.bookmarks.sort_by(|a, b| a.name.cmp(&b.name));
    // the bookmarks' list, kept as the file has it
    p.report.resources.retain(|r| !r.path.ends_with("bookmarks.json"));
    for v in p.report.pages.iter_mut().flat_map(|p| &mut p.visuals) {
        v.visual_extra.remove("query");
        v.fields.sort_by_key(|f| format!("{:?}", f.field));
    }
}

struct Run {
    conflicts: Vec<Value>,
    project: Project,
    dir: PathBuf,
}

fn merge(dir: &Path, name: &str, [base, ours, theirs]: [&Path; 3], on_conflict: &str) -> Run {
    let out = dir.join(name);
    let r = Session::new()
        .execute(
            "file.merge",
            &json!({"base": base, "ours": ours, "theirs": theirs, "out": out, "on_conflict": on_conflict}),
        )
        .unwrap();
    let conflicts = r["conflicts"].as_array().unwrap().clone();
    let unread = r["problems"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["message"].as_str().unwrap().contains("does not read"));
    assert!(unread.is_none(), "{unread:?}");
    Run {
        conflicts,
        project: read(&out),
        dir: out,
    }
}

/// A conflict without its path (an object renamed by one side has two), its sides in one order.
fn key(c: &Value, swapped: bool) -> String {
    let (a, b) = if swapped {
        ("theirs", "ours")
    } else {
        ("ours", "theirs")
    };
    json!([c["property"], c["base"], c[a], c[b]]).to_string()
}

fn text_files(dir: &Path, rel: &str, out: &mut Vec<(String, String)>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let r = format!("{rel}/{}", e.file_name().to_string_lossy());
        if e.file_type().unwrap().is_dir() {
            text_files(&e.path(), &r, out);
        } else {
            out.push((r, std::fs::read_to_string(e.path()).unwrap()));
        }
    }
}

/// `marked` with ours' part, or theirs', of every conflict.
fn one_part(marked: &str, theirs: bool) -> Vec<&str> {
    let mut part = None;
    marked
        .lines()
        .filter(|l| {
            match *l {
                bicraft_tmdl::MARKER_OURS => part = Some(false),
                bicraft_tmdl::MARKER_SPLIT => part = Some(true),
                bicraft_tmdl::MARKER_THEIRS => part = None,
                _ => return part.is_none_or(|p| p == theirs),
            }
            false
        })
        .collect()
}

// ---- the test -------------------------------------------------------------------------------

fn pairs(format: &str, seed: u64) {
    let count = bicraft_env::var("BICRAFT_FUZZ_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(PAIRS);
    // (added to the format's own seed, so that the three do not run the same pairs)
    let other: u64 = bicraft_env::var("BICRAFT_FUZZ_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let seed = seed.wrapping_add(other);
    let base = base_in(format);
    let (mut clean, mut disputed) = (0, 0);
    for i in 0..count {
        let mut r = Rng(seed.wrapping_add(u64::try_from(i).unwrap() * 7919) | 1);
        let n = [1 + r.below(4), 1 + r.below(4)];
        let a: Vec<Edit> = (0..n[0]).map(|k| random(&mut r, "a", k)).collect();
        let b: Vec<Edit> = (0..n[1]).map(|k| random(&mut r, "b", k)).collect();
        let apply = |to: &Project, edits: &[&Vec<Edit>]| {
            let mut p = to.clone();
            for e in edits.iter().flat_map(|e| e.iter()) {
                (e.apply)(&mut p);
            }
            p
        };
        let (ours, theirs) = (apply(&base, &[&a]), apply(&base, &[&b]));
        // what one touched in an object they then deleted says nothing more
        let what = |e: &[Edit]| -> Vec<String> {
            let all: Vec<String> = e.iter().flat_map(|e| e.touches.clone()).collect();
            let inside = |x: &String, y: &String| {
                x.strip_prefix(y.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
            };
            all.iter()
                .filter(|x| !all.iter().any(|y| inside(x, y)))
                .cloned()
                .collect()
        };
        let about = format!("{format} pair {i}: a {:?}, b {:?}", what(&a), what(&b));

        let dir = TempDir::new("engine-merge-pairs");
        let at = [
            write(&base, &dir.join("base"), format),
            write(&ours, &dir.join("ours"), format),
            write(&theirs, &dir.join("theirs"), format),
        ];
        let (forth, back) = (
            [at[0].as_path(), at[1].as_path(), at[2].as_path()],
            [at[0].as_path(), at[2].as_path(), at[1].as_path()],
        );
        let one = merge(&dir, "one", forth, "ours");
        let two = merge(&dir, "two", back, "theirs");
        // the same project, and the same conflicts, whichever side is ours
        let d = differences(&one.project, &two.project);
        assert!(
            d.is_empty(),
            "{about}\nboth ways differ: {d:#?}\n{:#?}",
            one.conflicts
        );
        let keys = |c: &[Value], swapped| c.iter().map(|c| key(c, swapped)).collect::<BTreeSet<_>>();
        assert_eq!(keys(&one.conflicts, false), keys(&two.conflicts, true), "{about}");

        let shared: Vec<(String, String)> = what(&a)
            .into_iter()
            .flat_map(|x| what(&b).into_iter().map(move |y| (x.clone(), y)))
            .filter(|(x, y)| overlap(x, y))
            .collect();
        let lists = |e: &[Edit]| e.iter().filter_map(|e| e.list.clone()).collect::<BTreeSet<_>>();
        let same_list = lists(&a).intersection(&lists(&b)).next().is_some();
        if one.conflicts.is_empty() {
            clean += 1;
        } else {
            disputed += 1;
            assert!(
                !shared.is_empty(),
                "{about}\nconflicts of nobody: {:#?}",
                one.conflicts
            );
            // theirs' way out, both ways round, and the two parts of the marked files
            let three = merge(&dir, "three", forth, "theirs");
            let four = merge(&dir, "four", back, "ours");
            let d = differences(&three.project, &four.project);
            assert!(d.is_empty(), "{about}\ntheirs' way differs: {d:#?}");
            marked(&dir, forth, [&one, &three], &about);
        }
        // apart from each other: what the two edits say one after the other, but for the order of
        // what both added to one list
        if shared.is_empty() {
            assert!(one.conflicts.is_empty(), "{about}\n{:#?}", one.conflicts);
            let both = apply(&base, &[&a, &b]);
            let mut expected = names_followed(&both, &base, &dir.join("expected"), format);
            let mut merged = one.project;
            if same_list {
                unordered(&mut expected);
                unordered(&mut merged);
            }
            let d = differences(&expected, &merged);
            assert!(d.is_empty(), "{about}\nnot both edits: {d:#?}");
        }
        // changes to one thing are said, unless they are the same change
        let made = |p: &Project| differences(&base, p);
        let quiet = |(x, y): &(String, String)| {
            // both deleted it, or both gave it the one other value it has
            let whole = |x: &str| x.rsplit('/').next().is_some_and(|last| last.contains(':'));
            (x == y && whole(x))
                || ["/hidden", "/active", "/filter", "/order"]
                    .iter()
                    .any(|p| x.ends_with(p))
        };
        if shared.iter().any(|s| !quiet(s)) && !made(&ours).is_empty() && !made(&theirs).is_empty() {
            assert!(
                !one.conflicts.is_empty(),
                "{about}\nshared {shared:?}, no conflict"
            );
        }
    }
    assert!(
        clean > 0 && disputed > 0,
        "{format}: {clean} clean, {disputed} with conflicts"
    );
    eprintln!("{format}: {clean} pairs merged clean, {disputed} with conflicts");
}

/// The files with markers: ours' part of each conflict is ours' way, theirs' part theirs'.
fn marked(dir: &Path, at: [&Path; 3], ways: [&Run; 2], about: &str) {
    let out = dir.join("marked");
    Session::new()
        .execute(
            "file.merge",
            &json!({"base": at[0], "ours": at[1], "theirs": at[2], "out": out}),
        )
        .unwrap();
    let mut files = Vec::new();
    text_files(&out, "", &mut files);
    for (rel, text) in files {
        for (way, theirs) in ways.iter().zip([false, true]) {
            let path = rel.split('/').skip(1).fold(way.dir.clone(), |d, x| d.join(x));
            // a file one side deleted, or a list (its pages stay while a conflict is open)
            let Ok(want) = std::fs::read_to_string(&path) else {
                continue;
            };
            let lists = ["pages.json", "model.tmdl", "bookmarks.json"];
            if lists.iter().any(|l| rel.ends_with(l)) {
                continue;
            }
            let part = one_part(&text, theirs);
            if rel.ends_with(".tmdl") {
                assert_eq!(part, want.lines().collect::<Vec<_>>(), "{about}\n{rel}\n{text}");
            } else {
                let value = |s: &str| {
                    let mut v = serde_json::from_str::<Value>(s)
                        .unwrap_or_else(|e| panic!("{about}\n{rel}: {e}\n{text}"));
                    // a legacy report counts the pages before the one it opens on: settled once
                    // the conflicts are
                    if rel.ends_with("Shop.Report/report.json") {
                        let mut config: Value = serde_json::from_str(v["config"].as_str().unwrap()).unwrap();
                        config["activeSectionIndex"] = Value::Null;
                        v["config"] = config;
                        // its pages are in the order of their numbers, wherever the file has them
                        if let Some(pages) = v["sections"].as_array_mut() {
                            pages.sort_by_key(|p| p["ordinal"].as_u64());
                        }
                    }
                    v
                };
                assert_eq!(value(&part.join("\n")), value(&want), "{about}\n{rel}\n{text}");
            }
        }
    }
}

#[test]
fn pairs_of_changes_to_a_tmdl_project_merge_the_same_both_ways() {
    pairs("tmdl", 11);
}

#[test]
fn pairs_of_changes_to_a_model_bim_project_merge_the_same_both_ways() {
    pairs("tmsl", 23);
}

#[test]
fn pairs_of_changes_to_a_legacy_report_merge_the_same_both_ways() {
    pairs("legacy", 37);
}
