//! What `file.save` writes into a PBIX and what it refuses (G479): each edit is saved, the file opened
//! again and compared with the session that wrote it (the model, every table's rows, the measures,
//! the report); each refusal says why and leaves the file as it was.

use std::collections::BTreeMap;
use std::path::Path;

use bicraft_engine::Session;
use bicraft_model::{Column, SemanticModel, Table};
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

const LIVE: &str = "let\n    Source = Sql.Database(\"srv.example.com\", \"shop\"),\n    T = Source{[Schema=\"dbo\", Item=\"Live\"]}[Data]\nin\n    T";

fn base(path: &Path) {
    let mut s = Session::new();
    let mut step = |id: &str, p: Value| run(&mut s, id, p);
    step("model.new", json!({"name": "Shop"}));
    step(
        "table.import",
        json!({"name": "Sales", "csv": "Id,Product,Region,Amount,Qty,Date\n1,A,North,1.5,2,2024-01-02\n2,B,South,20,4,2024-02-03\n3,A,North,3.25,7,2024-03-04\n4,C,,8,1,2024-04-05\n"}),
    );
    step(
        "table.import",
        json!({"name": "Product", "csv": "Product,Name,Colour,Price,Rank\nA,Alpha,Red,10,3\nB,Beta,Red,12.5,1\nC,Gamma,Blue,4,2\n"}),
    );
    step(
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    step(
        "relationship.add",
        json!({"from": "Sales[Product]", "to": "Product[Product]", "name": "sales to product"}),
    );
    step(
        "column.add",
        json!({"table": "Sales", "name": "Double", "data_type": "double", "expression": "Sales[Amount] * 2"}),
    );
    step(
        "column.add",
        json!({"table": "Sales", "name": "Price", "data_type": "double", "expression": "RELATED(Product[Price])"}),
    );
    step(
        "column.add",
        json!({"table": "Sales", "name": "Value", "data_type": "double", "expression": "Sales[Price] * Sales[Qty]"}),
    );
    step(
        "table.add",
        json!({"name": "Top", "partition": {"source_type": "calculated", "expression": "FILTER(Sales, Sales[Qty] > 3)"}}),
    );
    step(
        "hierarchy.add",
        json!({"table": "Product", "name": "Products", "levels": ["Colour", "Name"]}),
    );
    step("role.add", json!({"name": "Readers"}));
    step(
        "role.set_filter",
        json!({"role": "Readers", "table": "Product", "filter_expression": "Product[Colour] = \"Red\""}),
    );
    step("culture.add", json!({"name": "fr-FR"}));
    step(
        "translation.set",
        json!({"culture": "fr-FR", "object": {"table": "Product"}, "property": "caption", "value": "Produit"}),
    );
    step(
        "translation.set",
        json!({"culture": "fr-FR", "object": {"table": "Product", "column": "Name"}, "property": "caption", "value": "Nom"}),
    );
    step("perspective.add", json!({"name": "Short", "tables": ["Product"]}));
    step(
        "expression.add",
        json!({"name": "Region", "expression": "\"North\" meta [IsParameterQuery = true, Type = \"Text\", IsParameterQueryRequired = true]"}),
    );
    step(
        "expression.add",
        json!({"name": "Staging", "expression": "#table(type table [Product = text, Units = Int64.Type], {{\"A\", 1}, {\"B\", 2}})"}),
    );
    step("report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 400, "height": 300,
        "fields": [{"role": "Values", "field": "Product[Name]"}, {"role": "Values", "field": "[Total]"}]}),
    );
    run(&mut s, "file.save_as", json!({"path": path}));
}

fn table<'m>(m: &'m mut SemanticModel, n: &str) -> &'m mut Table {
    m.tables.iter_mut().find(|t| t.name == n).unwrap()
}
fn column<'m>(m: &'m mut SemanticModel, t: &str, n: &str) -> &'m mut Column {
    table(m, t).columns.iter_mut().find(|c| c.name == n).unwrap()
}
fn edit(s: &mut Session, f: impl FnOnce(&mut SemanticModel)) {
    f(s.model.as_mut().unwrap());
    s.dirty = true;
}
fn cmd(s: &mut Session, id: &str, p: Value) {
    run(s, id, p);
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({ "path": path }));
    s
}

/// Every table's rows and every measure, as the session answers them.
fn answers(s: &mut Session) -> BTreeMap<String, Vec<String>> {
    let mut queries = Vec::new();
    for t in &s.model.as_ref().unwrap().tables {
        queries.push(format!("EVALUATE '{}'", t.name));
        queries.extend(
            t.measures
                .iter()
                .map(|m| format!("EVALUATE ROW(\"v\", [{}])", m.name)),
        );
    }
    let answer = |q: String| {
        let rows = match s.execute("dax.evaluate", &json!({"query": q})) {
            Ok(v) => {
                let v = &v["results"][0];
                // a row by the names of its columns: their order is the table's
                let cells = |r: &Value| {
                    let mut cells: Vec<String> = r
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(n, x)| format!("{n}={x}"))
                        .collect();
                    cells.sort();
                    cells.join(" ")
                };
                let list = |k: &str| v[k].as_array().unwrap().clone();
                let mut rows: Vec<String> = list("rows").iter().map(cells).collect();
                rows.extend(list("columns").iter().map(|c| c.to_string()));
                rows.sort();
                rows
            }
            Err(e) => vec![e],
        };
        (q, rows)
    };
    queries.into_iter().map(answer).collect()
}

/// Lists whose order is the one the objects were written in.
fn sorted(v: &mut Value) {
    match v {
        Value::Object(o) => o.values_mut().for_each(sorted),
        Value::Array(a) => {
            a.iter_mut().for_each(sorted);
            a.sort_by_key(|x| {
                x["name"]
                    .as_str()
                    .or(x["table"].as_str())
                    .unwrap_or_default()
                    .to_string()
            });
        }
        _ => {}
    }
}

/// Where `saved` is not `edited`, but for what a save adds: lineage tags, a row-number column, the
/// columns a new calculated table gets from its expression.
fn differences(edited: &Value, saved: &Value, at: &str, out: &mut Vec<String>) {
    match (edited, saved) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, y) in b {
                match a.get(k) {
                    Some(x) => differences(x, y, &format!("{at}/{k}"), out),
                    None if k == "lineage_tag" || k == "lineageTag" || y.is_null() => {}
                    None => out.push(format!("{at}/{k}: added {y}")),
                }
            }
            out.extend(
                a.iter()
                    .filter(|(k, x)| !b.contains_key(*k) && !x.is_null() && **x != json!([]))
                    .map(|(k, x)| format!("{at}/{k}: lost {x}")),
            );
        }
        (Value::Array(a), Value::Array(b)) => {
            let generated = |x: &&Value| x["type"] != "rowNumber" && x["extra"]["type"] != "rowNumber";
            let (a, b): (Vec<&Value>, Vec<&Value>) = (
                a.iter().filter(generated).collect(),
                b.iter().filter(generated).collect(),
            );
            if a.is_empty() && at.ends_with("/columns") {
                return;
            }
            if a.len() != b.len() {
                out.push(format!("{at}: {} items, {} saved", a.len(), b.len()));
            }
            for (i, (x, y)) in a.iter().zip(&b).enumerate() {
                differences(
                    x,
                    y,
                    &format!(
                        "{at}/{}",
                        x["name"].as_str().map_or(i.to_string(), str::to_string)
                    ),
                    out,
                );
            }
        }
        (Value::Null, Value::String(_)) if at.ends_with("lineage_tag") || at.ends_with("lineageTag") => {}
        (a, b) if a == b => {}
        (a, b) => out.push(format!("{at}: {a} | {b}")),
    }
}

/// Saves what `edit` makes of the file; the file opened again, compared with the session.
fn saved(path: &Path, bytes: &[u8], name: &str, edit: fn(&mut Session)) -> Session {
    std::fs::write(path, bytes).unwrap();
    let mut s = open(path);
    edit(&mut s);
    assert!(s.dirty, "{name}: nothing to save");
    let edited = s.model.clone().unwrap();
    let before = answers(&mut s);
    let out = s
        .execute("file.save", &json!({"backup": false}))
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(out["warnings"], json!([]), "{name}");
    let mut back = open(path);
    assert_eq!(back.model, s.model, "{name}: the session holds what it saved");
    let (mut a, mut b) = (
        serde_json::to_value(&edited).unwrap(),
        serde_json::to_value(&back.model).unwrap(),
    );
    // (what the save adds: which tables' rows are older than the model, for who opens the file, G978)
    for t in b["tables"].as_array_mut().into_iter().flatten() {
        if let Some(l) = t["annotations"].as_array_mut() {
            l.retain(|x| x["name"] != "BIcraft_RowsReadBy");
        }
    }
    sorted(&mut a);
    sorted(&mut b);
    let mut differ = Vec::new();
    differences(&a, &b, "", &mut differ);
    assert!(differ.is_empty(), "{name}: {}", differ.join("\n  "));
    assert_eq!(back.report, s.report, "{name}");
    let after = answers(&mut back);
    assert_eq!(
        before, after,
        "{name}: the rows of the edited session, and of the saved file"
    );
    back
}

fn script(s: &mut Session, table_name: &str, f: impl Fn(String) -> String) {
    let t = run(
        s,
        "tmdl.script",
        json!({"objects": [{"kind": "table", "name": table_name}]}),
    );
    let text = t["script"].as_str().unwrap_or_else(|| panic!("{t}")).to_string();
    let text = f(text);
    cmd(s, "tmdl.apply", json!({"script": text}));
}

type Case = (&'static str, fn(&mut Session));

/// Sets a property of column Sales[Qty] / of a table / of the model.
fn on_column(s: &mut Session, all: &[(&str, Value)]) {
    edit(s, |m| set(&mut column(m, "Sales", "Qty").extra, all));
}

fn set(x: &mut bicraft_model::Properties, all: &[(&str, Value)]) {
    for (k, v) in all {
        x.insert((*k).to_string(), v.clone());
    }
}

fn rename(s: &mut Session, table: &str, from: &str, to: &str) {
    cmd(
        s,
        "column.rename",
        json!({"table": table, "name": from, "new_name": to}),
    );
}

const DETAIL: &str = "SELECTCOLUMNS(Sales, \"a\", Sales[Id])";
const OTHER_PRICES: &str =
    "Product,Name,Colour,Price,Rank\nA,Alpha,Red,100,3\nB,Beta,Red,12.5,1\nC,Gamma,Blue,4,2\n";

const EDITS: &[Case] = &[
    // a table replaced by a script of it: the same, without its tags, with another expression
    ("a table scripted as it is", |s| {
        script(s, "Product", |t| t + "\n\n\tannotation Note = scripted\n")
    }),
    ("a table scripted without tags", |s| {
        script(s, "Product", |t| {
            t.lines()
                .filter(|l| !l.contains("lineageTag"))
                .collect::<Vec<_>>()
                .join("\n")
                + "\n\n\tannotation Note = scripted\n"
        })
    }),
    ("a calculated table scripted", |s| {
        script(s, "Top", |t| t + "\n\n\tannotation Note = scripted\n")
    }),
    ("a calculated column scripted anew", |s| {
        script(s, "Sales", |t| {
            t.replace("Sales[Amount] * 2", "Sales[Amount] * 3")
        })
    }),
    // names taken over and exchanged
    ("a column takes the name another had", |s| {
        rename(s, "Product", "Name", "Other");
        rename(s, "Product", "Colour", "Name");
    }),
    ("two columns exchange their names", |s| {
        rename(s, "Product", "Name", "x");
        rename(s, "Product", "Colour", "Name");
        rename(s, "Product", "x", "Colour");
    }),
    (
        "two columns of a relationship and a formula exchange their names",
        |s| {
            rename(s, "Sales", "Product", "x");
            rename(s, "Sales", "Qty", "Product");
            rename(s, "Sales", "x", "Qty");
        },
    ),
    ("two tables exchange their names", |s| {
        for (from, to) in [("Product", "x"), ("Sales", "Product"), ("x", "Sales")] {
            cmd(s, "table.rename", json!({"name": from, "new_name": to}));
        }
    }),
    ("a column takes the name of one removed", |s| {
        cmd(s, "column.remove", json!({"table": "Sales", "name": "Region"}));
        rename(s, "Sales", "Qty", "Region");
    }),
    ("a table takes the name of one removed", |s| {
        cmd(s, "table.remove", json!({"name": "Product", "force": true}));
        cmd(s, "table.rename", json!({"name": "Sales", "new_name": "Product"}));
    }),
    ("a column of another definition under the same name", |s| {
        cmd(s, "column.remove", json!({"table": "Sales", "name": "Double"}));
        cmd(
            s,
            "column.add",
            json!({"table": "Sales", "name": "Double", "data_type": "int64", "expression": "Sales[Qty] + 1"}),
        );
    }),
    ("a name in another case", |s| rename(s, "Product", "Name", "NAME")),
    // a column's definition
    ("another expression", |s| {
        cmd(
            s,
            "column.set",
            json!({"table": "Sales", "name": "Double", "expression": "Sales[Amount] * 3"}),
        )
    }),
    ("another expression others read", |s| {
        cmd(
            s,
            "column.set",
            json!({"table": "Sales", "name": "Price", "expression": "RELATED(Product[Price]) + 1"}),
        )
    }),
    ("a calculated column of another type", |s| {
        cmd(
            s,
            "column.set",
            json!({"table": "Sales", "name": "Double", "data_type": "decimal"}),
        )
    }),
    ("a whole number made a decimal one", |s| {
        cmd(
            s,
            "column.set",
            json!({"table": "Sales", "name": "Qty", "data_type": "double"}),
        )
    }),
    ("a key made text at one end of its relationship", |s| {
        cmd(
            s,
            "column.set",
            json!({"table": "Product", "name": "Rank", "data_type": "string"}),
        )
    }),
    ("another source column", |s| {
        edit(s, |m| column(m, "Sales", "Qty").source_column = Some("Id".into()))
    }),
    ("a data column made calculated", |s| {
        edit(s, |m| {
            let c = column(m, "Sales", "Qty");
            c.expression = Some("Sales[Id] + 1".into());
            c.source_column = None;
        })
    }),
    ("a calculated column made data", |s| {
        edit(s, |m| {
            let c = column(m, "Sales", "Double");
            c.expression = None;
            c.source_column = Some("Amount".into());
        })
    }),
    ("a column left out of MDX", |s| {
        on_column(s, &[("isAvailableInMdx", json!(false))])
    }),
    // what reads new values
    ("new rows a calculated column of another table reads", |s| {
        cmd(
            s,
            "table.set_data",
            json!({"name": "Product", "csv": OTHER_PRICES}),
        )
    }),
    ("a calculated table of another expression", |s| {
        cmd(
            s,
            "partition.set",
            json!({"table": "Top", "expression": "FILTER(Sales, Sales[Qty] > 1)"}),
        )
    }),
    ("a relationship two calculated columns read gone", |s| {
        cmd(
            s,
            "column.set",
            json!({"table": "Sales", "name": "Price", "expression": "CALCULATE(SUM(Product[Price]))"}),
        );
        cmd(s, "relationship.remove", json!({"name": "sales to product"}));
    }),
    // a table read from its source
    ("a DirectQuery table", |s| {
        cmd(
            s,
            "table.add",
            json!({"name": "Live", "partition": {"source_type": "m", "expression": LIVE}}),
        );
        for (c, ty) in [("Id", "int64"), ("Label", "string")] {
            cmd(
                s,
                "column.add",
                json!({"table": "Live", "name": c, "data_type": ty}),
            );
        }
        cmd(
            s,
            "relationship.add",
            json!({"from": "Sales[Id]", "to": "Live[Id]", "name": "to live", "active": false}),
        );
        cmd(
            s,
            "table.set_storage_mode",
            json!({"table": "Live", "mode": "directQuery"}),
        );
    }),
    // storage in another form
    ("the \"one\" end over a column stored by value", |s| {
        cmd(
            s,
            "relationship.add",
            json!({"from": "Sales[Qty]", "to": "Product[Rank]", "name": "ranks", "active": false}),
        )
    }),
    ("a hierarchy over a table without rows", |s| {
        cmd(
            s,
            "table.import",
            json!({"name": "None", "m": "#table(type table [A = Int64.Type, B = text], {})"}),
        );
        cmd(s, "file.save", json!({"backup": false}));
        cmd(
            s,
            "hierarchy.add",
            json!({"table": "None", "name": "AB", "levels": ["A", "B"]}),
        );
    }),
    // objects the edited ones are named by
    (
        "a column of a perspective, a translation and a hierarchy removed",
        |s| {
            cmd(
                s,
                "column.remove",
                json!({"table": "Product", "name": "Colour", "force": true}),
            )
        },
    ),
    ("the sort-by column removed", |s| {
        cmd(
            s,
            "column.set",
            json!({"table": "Product", "name": "Name", "sort_by_column": "Rank"}),
        );
        cmd(s, "column.remove", json!({"table": "Product", "name": "Rank"}));
    }),
    ("a sort-by column of another type", |s| {
        cmd(
            s,
            "column.set",
            json!({"table": "Product", "name": "Name", "sort_by_column": "Rank"}),
        );
        cmd(s, "file.save", json!({"backup": false}));
        cmd(
            s,
            "column.set",
            json!({"table": "Product", "name": "Rank", "data_type": "double"}),
        );
    }),
    ("a level's column of another type", |s| {
        cmd(
            s,
            "column.set",
            json!({"table": "Product", "name": "Name", "sort_by_column": "Rank"}),
        )
    }),
    ("a table removed with all that names it", |s| {
        cmd(s, "table.remove", json!({"name": "Product", "force": true}))
    }),
    ("the default measure's table given new rows", |s| {
        edit(s, |m| {
            set(
                &mut m.extra,
                &[("defaultMeasure", json!({"table": "Sales", "measure": "Total"}))],
            )
        });
        cmd(s, "file.save", json!({"backup": false}));
        cmd(
            s,
            "table.set_data",
            json!({"name": "Sales", "csv": "Id,Product,Region,Amount,Qty,Date\n1,A,North,1.5,9,2024-01-02\n"}),
        );
    }),
    ("detail rows of a table given new rows", |s| {
        edit(s, |m| {
            set(
                &mut table(m, "Sales").extra,
                &[("defaultDetailRowsDefinition", json!({"expression": DETAIL}))],
            )
        });
        cmd(
            s,
            "table.set_data",
            json!({"name": "Sales", "csv": "Id,Product,Region,Amount,Qty,Date\n1,A,North,1.5,9,2024-01-02\n"}),
        );
    }),
    ("auto date tables", |s| {
        cmd(s, "model.set", json!({"auto_date_time": true}))
    }),
    ("auto date tables taken out", |s| {
        cmd(s, "model.set", json!({"auto_date_time": true}));
        cmd(s, "file.save", json!({"backup": false}));
        cmd(s, "model.set", json!({"auto_date_time": false}));
    }),
    ("a date column with an auto date table of another type", |s| {
        cmd(s, "model.set", json!({"auto_date_time": true}));
        cmd(s, "file.save", json!({"backup": false}));
        rename(s, "Sales", "Date", "Day");
        cmd(
            s,
            "column.set",
            json!({"table": "Sales", "name": "Double", "expression": "Sales[Amount] * 5"}),
        );
    }),
    // properties no stored row depends on
    ("a column's properties", |s| {
        on_column(
            s,
            &[
                ("isNullable", json!(false)),
                ("encodingHint", json!("hash")),
                ("alignment", json!("left")),
                ("sourceProviderType", json!("bigint")),
                ("sourceLineageTag", json!("x")),
            ],
        )
    }),
    ("a table's properties", |s| {
        edit(s, |m| {
            set(
                &mut table(m, "Sales").extra,
                &[
                    ("isPrivate", json!(true)),
                    ("showAsVariationsOnly", json!(true)),
                    ("sourceLineageTag", json!("x")),
                ],
            )
        })
    }),
    ("the model's properties", |s| {
        edit(s, |m| {
            set(
                &mut m.extra,
                &[
                    ("disableAutoExists", json!(1)),
                    ("dataAccessOptions", json!({"legacyRedirects": true})),
                ],
            )
        })
    }),
    ("other lineage tags", |s| {
        edit(s, |m| {
            table(m, "Sales").lineage_tag = Some("11111111-2222-4333-8444-555555555555".into());
            column(m, "Sales", "Qty").lineage_tag = Some("11111111-2222-4333-8444-666666666666".into());
        })
    }),
    ("a partition's name and note", |s| {
        edit(s, |m| {
            let p = &mut table(m, "Sales").partitions[0];
            p.name = "P1".into();
            p.extra.insert("description".into(), json!("x"));
        })
    }),
    ("a shared expression added, one renamed, one gone", |s| {
        edit(s, |m| {
            let mut e = m.expressions[0].clone();
            e.name = "Added".into();
            e.lineage_tag = None;
            m.expressions[0].name = "Renamed".into();
            m.expressions.remove(1);
            m.expressions.push(e);
        })
    }),
    ("shared expressions by their commands", |s| {
        cmd(s, "expression.add", json!({"name": "Rate", "expression": "2"}));
        cmd(
            s,
            "expression.rename",
            json!({"name": "Staging", "new_name": "Stage"}),
        );
        cmd(s, "expression.remove", json!({"name": "Region"}));
    }),
    ("query groups", |s| {
        cmd(
            s,
            "query.set_group",
            json!({"name": "Product", "group": "Dimensions"}),
        );
        cmd(
            s,
            "query.set_group",
            json!({"name": "Staging", "group": "Dimensions\\Raw"}),
        );
        cmd(s, "file.save", json!({"backup": false}));
        cmd(
            s,
            "query_group.rename",
            json!({"folder": "Dimensions", "new_folder": "Dims"}),
        );
        cmd(s, "query_group.remove", json!({"folder": "Dims\\Raw"}));
    }),
    ("a query's load turned on, another's off", |s| {
        cmd(s, "table.import", json!({"name": "Extra", "csv": "A\n1\n"}));
        cmd(s, "file.save", json!({"backup": false}));
        cmd(s, "query.set_load", json!({"name": "Staging", "load": true}));
        cmd(s, "query.set_load", json!({"name": "Extra", "load": false}));
    }),
    ("a calculation group", |s| {
        cmd(s, "calculation_group.add", json!({"name": "Show as"}));
        cmd(
            s,
            "calculation_item.add",
            json!({"group": "Show as", "name": "Current", "expression": "SELECTEDMEASURE()"}),
        );
    }),
    ("a second partition", |s| {
        cmd(
            s,
            "partition.add",
            json!({"table": "Product", "name": "P2", "expression": "#table(type table [Product = text, Name = text, Colour = text, Price = number, Rank = Int64.Type], {{\"D\", \"Delta\", \"Red\", 1, 5}})"}),
        )
    }),
];

#[test]
fn an_edited_pbix_is_saved_as_the_session_shows_it() {
    let dir = TempDir::new("saves-refused");
    let first = dir.path().join("Shop.pbix");
    base(&first);
    let bytes = std::fs::read(&first).unwrap();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for lane in 0..4 {
            let (next, failed, bytes) = (&next, &failed, &bytes);
            let path = dir.path().join(format!("Shop{lane}.pbix"));
            scope.spawn(move || {
                while let Some((name, edit)) =
                    EDITS.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let run = || drop(saved(&path, bytes, name, *edit));
                    if let Err(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
                        let text = p.downcast_ref::<String>().cloned();
                        let text = text.unwrap_or_else(|| format!("{name}: a panic"));
                        failed.lock().unwrap().push(text);
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(
        failed.is_empty(),
        "{} of {} edits:\n{}",
        failed.len(),
        EDITS.len(),
        failed.join("\n\n")
    );
}

/// A calculated column BIcraft cannot compute again keeps its values, which the save says; what reads
/// it is computed over them.
#[test]
fn a_value_that_cannot_be_computed_again_is_kept_and_said() {
    let dir = TempDir::new("saves-stale");
    let path = dir.path().join("Shop.pbix");
    base(&path);
    let mut s = open(&path);
    let prices = "EVALUATE SELECTCOLUMNS(Sales, \"p\", Sales[Price], \"v\", Sales[Value])";
    let was = run(&mut s, "dax.evaluate", json!({"query": prices}))["results"][0]["rows"].clone();
    edit(&mut s, |m| {
        let p = &mut table(m, "Product").partitions[0];
        p.mode = Some("directQuery".into());
        p.expression = Some(LIVE.into());
    });
    let out = run(&mut s, "file.save", json!({"backup": false}));
    let said: Vec<&str> = out["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let [one] = said.as_slice() else {
        panic!("{said:?}")
    };
    assert!(one.contains("'Sales'[Price] keeps the values it had"), "{one}");
    let mut back = open(&path);
    assert_eq!(
        run(&mut back, "dax.evaluate", json!({"query": prices}))["results"][0]["rows"],
        was
    );
    let e = back
        .execute("dax.evaluate", &json!({"query": "EVALUATE Product"}))
        .unwrap_err();
    assert!(e.contains("DirectQuery"), "{e}");
}

/// What the file could not hold as the session shows it, or only another program can load, is refused
/// with the reason, and the file left as it was.
#[test]
fn what_a_pbix_cannot_hold_is_refused_with_the_reason() {
    let dir = TempDir::new("saves-still-refused");
    let path = dir.path().join("Shop.pbix");
    base(&path);
    let bytes = std::fs::read(&path).unwrap();
    let cases: &[Case] = &[
        // the order and the equality of the stored texts follow them: a language without an identifier has none
        ("culture changed", |s| {
            edit(s, |m| m.culture = Some("tlh-Latn".into()))
        }),
        ("`collation` changed", |s| {
            edit(s, |m| {
                set(&mut m.extra, &[("collation", json!("Latin1_General_100_CS_AS"))])
            })
        }),
        ("`defaultMode` changed", |s| {
            edit(s, |m| set(&mut m.extra, &[("defaultMode", json!("directQuery"))]))
        }),
        // the rows only its source can give
        ("Power Query source cannot be run", |s| {
            cmd(
                s,
                "table.add",
                json!({"name": "Live", "partition": {"source_type": "m", "expression": LIVE}}),
            );
            cmd(
                s,
                "column.add",
                json!({"table": "Live", "name": "Id", "data_type": "int64"}),
            );
        }),
        ("not found in the source data", |s| {
            cmd(
                s,
                "column.add",
                json!({"table": "Sales", "name": "More", "data_type": "string"}),
            )
        }),
        ("a table needs a partition", |s| {
            cmd(s, "table.add", json!({"name": "Bare"}))
        }),
        ("the table declares no columns", |s| {
            cmd(
                s,
                "table.add",
                json!({"name": "Bare", "partition": {"source_type": "m", "expression": "#table({\"A\"}, {{1}})"}}),
            )
        }),
        // values that are not what the model says
        ("does not fit a column of type int64", |s| {
            cmd(
                s,
                "column.set",
                json!({"table": "Sales", "name": "Double", "data_type": "int64"}),
            )
        }),
        ("must be unique", |s| {
            edit(s, |m| {
                let mut r = m.relationships[0].clone();
                r.name = "twice".into();
                r.is_active = false;
                (r.from_table, r.from_column) = ("Product".into(), "Rank".into());
                (r.to_table, r.to_column) = ("Sales".into(), "Product".into());
                m.relationships.push(r);
            })
        }),
        ("one-to-many relationships cannot be written", |s| {
            edit(s, |m| {
                let r = &mut m.relationships[0];
                (r.from_cardinality, r.to_cardinality) = (Some("one".into()), Some("many".into()));
            })
        }),
        ("has no attribute hierarchy", |s| {
            edit(s, |m| {
                set(
                    &mut column(m, "Product", "Name").extra,
                    &[("isAvailableInMdx", json!(false))],
                )
            })
        }),
        ("isAvailableInMdx false on the column [Name] is sorted by", |s| {
            cmd(
                s,
                "column.set",
                json!({"table": "Product", "name": "Name", "sort_by_column": "Rank"}),
            );
            edit(s, |m| {
                set(
                    &mut column(m, "Product", "Rank").extra,
                    &[("isAvailableInMdx", json!(false))],
                )
            });
        }),
        ("not supported by bicraft's DAX evaluator", |s| {
            edit(s, |m| {
                column(m, "Sales", "Double").expression = Some("USERCULTURE()".into())
            })
        }),
    ];
    for (why, change) in cases {
        let mut s = open(&path);
        change(&mut s);
        let e = s.execute("file.save", &json!({"backup": false})).expect_err(why);
        assert!(e.contains(why), "{why}: {e}");
        assert!(e.contains("cannot be saved into"), "{why}: {e}");
        assert!(s.dirty, "{why}: the edit is still there");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            bytes,
            "{why}: the file is as it was"
        );
    }
}

/// New rows in a table change the calculated columns of the tables that read it, what reads those and
/// the calculated tables over them, before the save and in the file.
#[test]
fn what_reads_new_rows_is_computed_again() {
    let dir = TempDir::new("saves-readers");
    let path = dir.path().join("Shop.pbix");
    base(&path);
    let mut s = open(&path);
    cmd(
        &mut s,
        "table.set_data",
        json!({"name": "Product", "csv": OTHER_PRICES}),
    );
    let query = json!({"query": "EVALUATE ROW(\"price\", SUM(Sales[Price]), \"value\", SUM(Sales[Value]), \"top\", SUM('Top'[Value]))"});
    // A at 100 twice, B at 12.5, C at 4; times 2, 7, 4 and 1; over 3 units, A's second row and B's
    let want = json!([{"[price]": 216.5, "[value]": 954.0, "[top]": 750.0}]);
    let answer = |s: &mut Session| run(s, "dax.evaluate", query.clone())["results"][0]["rows"].clone();
    assert_eq!(answer(&mut s), want, "the edited session");
    let out = run(&mut s, "file.save", json!({"backup": false}));
    assert_eq!(out["warnings"], json!([]));
    assert_eq!(answer(&mut open(&path)), want, "the saved file");
}
