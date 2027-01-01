//! Sound files with one thing broken at a time: a check has to say it. What no check says is listed
//! with an empty text, and in docs/gaps-open.md (G681).
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use bicraft_engine::Session;
use bicraft_model::{DataType, SemanticModel};
use bicraft_report::{FieldRef, Page, Visual};
use serde_json::{Value, json};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A shop: three tables, their relationships, measures, a hierarchy, a role, two pages.
fn shop() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop", "culture": "en-US"}));
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Product", "columns": [
        {"name": "ProductKey", "type": "whole"}, {"name": "Product", "type": "text"}, {"name": "Category", "type": "text"},
        {"name": "Rank", "type": "whole"}],
        "rows": [[1, "Kayak", "Boats", 1], [2, "Canoe", "Boats", 2], [3, "Paddle", "Gear", 3]]}),
    );
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Store", "columns": [
        {"name": "StoreKey", "type": "whole"}, {"name": "Store", "type": "text"}, {"name": "Country", "type": "text"}],
        "rows": [[1, "Lyon", "France"], [2, "Bonn", "Germany"]]}),
    );
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Sales", "columns": [
        {"name": "SaleKey", "type": "whole"}, {"name": "ProductKey", "type": "whole"}, {"name": "StoreKey", "type": "whole"},
        {"name": "Date", "type": "date"}, {"name": "Amount", "type": "decimal"}],
        "rows": [[1, 1, 1, "2025-01-05", 10.5], [2, 2, 1, "2025-02-05", 20.0], [3, 3, 2, "2025-03-05", 5.0], [4, 1, 2, "2025-04-05", 11.0]]}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[ProductKey]", "to": "Product[ProductKey]"}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[StoreKey]", "to": "Store[StoreKey]"}),
    );
    run(
        &mut s,
        "column.set",
        json!({"table": "Product", "name": "Product", "sort_by_column": "Rank"}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Double", "expression": "Sales[Amount] * 2"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])", "format_string": "#,0"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Count", "expression": "COUNTROWS(Sales)", "format_string": "0"}),
    );
    run(
        &mut s,
        "hierarchy.add",
        json!({"table": "Product", "name": "Range", "levels": ["Category", "Product"]}),
    );
    run(&mut s, "role.add", json!({"name": "France"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "France", "table": "Store", "filter_expression": "Store[Country] = \"France\""}),
    );
    run(&mut s, "report.new", json!({"pages": ["One", "Two"]}));
    for (page, ty, x, y, fields) in [
        (
            "One",
            "clusteredColumnChart",
            20,
            20,
            json!([{"role": "Category", "field": "Product[Category]"}, {"role": "Y", "field": "[Total]"}]),
        ),
        (
            "One",
            "tableEx",
            420,
            20,
            json!([{"role": "Values", "field": "Product[Product]"}, {"role": "Values", "field": "Sum(Sales[Amount])"}]),
        ),
        (
            "One",
            "slicer",
            820,
            20,
            json!([{"role": "Values", "field": "Store[Country]"}]),
        ),
        (
            "Two",
            "card",
            20,
            20,
            json!([{"role": "Values", "field": "[Count]"}]),
        ),
    ] {
        run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": x, "y": y, "width": 380, "height": 300, "fields": fields}),
        );
    }
    run(&mut s, "bookmark.capture", json!({"display_name": "Start"}));
    s
}

/// Every finding of the checks, but the advice of the best-practice rules of severity info.
fn found(s: &mut Session) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let v = run(s, "model.validate", json!({}));
    for part in [
        &v["objects_with_diagnostics"],
        &v["m"]["objects_with_diagnostics"],
    ] {
        for o in part.as_array().into_iter().flatten() {
            for d in o["diagnostics"].as_array().into_iter().flatten() {
                out.insert(format!("model.validate {}: {}", d["code"], d["message"]));
            }
        }
    }
    for w in ["warnings", "format_strings", "cycles"]
        .iter()
        .flat_map(|k| v[*k].as_array().into_iter().flatten())
        .chain(v["relationships"]["invalid"].as_array().into_iter().flatten())
    {
        out.insert(format!("model.validate {}", w["message"]));
    }
    if let Ok(v) = s.execute("query.check", &json!({})) {
        for q in v["queries"].as_array().into_iter().flatten() {
            if q["status"] != "ok" {
                out.insert(format!("query.check {q}"));
            }
        }
    }
    for w in v["references"]["invalid"].as_array().into_iter().flatten() {
        out.insert(format!(
            "model.validate reference {} {}",
            w["severity"], w["message"]
        ));
    }
    let v = run(
        s,
        "model.analyze",
        json!({"severity_min": 2, "max_findings": 10000}),
    );
    for f in v["findings"].as_array().unwrap() {
        out.insert(format!("model.analyze {} {}", f["rule_id"], f["message"]));
    }
    let v = run(s, "report.validate", json!({"values": true}));
    for i in v["issues"].as_array().unwrap() {
        out.insert(format!("report.validate {} {}", i["severity"], i["message"]));
    }
    for i in v["schema_issues"].as_array().unwrap() {
        out.insert(format!("report.validate schema {i}"));
    }
    out
}

fn m(s: &mut Session) -> &mut SemanticModel {
    s.model.as_mut().unwrap()
}
fn t<'a>(s: &'a mut Session, n: &str) -> &'a mut bicraft_model::Table {
    m(s).tables.iter_mut().find(|t| t.name == n).unwrap()
}
fn measure(s: &mut Session, dax: &str) {
    t(s, "Sales").measures[0].expression = dax.into();
}
fn page(s: &mut Session, i: usize) -> &mut Page {
    &mut s.report.as_mut().unwrap().pages[i]
}
fn v(s: &mut Session, i: usize) -> &mut Visual {
    &mut page(s, 0).visuals[i]
}
fn vname(s: &mut Session, i: usize) -> String {
    v(s, i).name.clone()
}
/// The same change in the typed fields and the raw query.
fn swap(s: &mut Session, i: usize, from: &str, to: &str) {
    let x = v(s, i);
    let text = serde_json::to_string(x).unwrap().replace(from, to);
    *x = serde_json::from_str(&text).unwrap();
}
fn put(s: &mut Session, i: usize, object: &str, props: Value) {
    let o = v(s, i)
        .visual_extra
        .entry("objects".to_string())
        .or_insert_with(|| json!({}));
    o[object] = json!([{"properties": props}]);
}
fn container(s: &mut Session, i: usize, object: &str, props: Value) {
    let o = v(s, i)
        .visual_extra
        .entry("visualContainerObjects".to_string())
        .or_insert_with(|| json!({}));
    o[object] = json!([{"properties": props}]);
}
fn lit(x: &str) -> Value {
    json!({"expr": {"Literal": {"Value": x}}})
}
fn filter(s: &mut Session, id: &str, p: Value) {
    run(s, id, p);
}

/// What is broken, what a finding must say of it (nothing: no check says it, docs/gaps-open.md G681), and
/// how it is broken.
type Case = (&'static str, &'static str, fn(&mut Session));

const CASES: &[Case] = &[
    ("measure: missing column", "unknown-column", |s| {
        measure(s, "SUM(Sales[Gone])")
    }),
    ("measure: missing table", "unknown-table", |s| {
        measure(s, "COUNTROWS(Gone)")
    }),
    ("measure: missing measure", "unknown-reference", |s| {
        measure(s, "[Gone] + 1")
    }),
    ("measure: syntax", "\"syntax\"", |s| {
        measure(s, "SUM(Sales[Amount]")
    }),
    ("measure: empty", "empty-expression", |s| measure(s, "")),
    ("measure: sum of a text", "runtime-aggregation-type", |s| {
        measure(s, "SUM(Product[Product])")
    }),
    ("measure: text that is no number", "runtime-conversion", |s| {
        measure(s, "\"abc\" + SUM(Sales[Amount])")
    }),
    ("measure: column without aggregation", "no-row-context", |s| {
        measure(s, "Sales[Amount]")
    }),
    (
        "measure: several values where one is wanted",
        "its values give an error",
        |s| measure(s, "VALUES(Product[Product]) & \"\""),
    ),
    ("measure: ERROR()", "its values give an error", |s| {
        measure(s, "ERROR(\"no\")")
    }),
    (
        "measure: VALUE of a text column",
        "its values give an error",
        |s| measure(s, "SUMX(Product, VALUE(Product[Product]))"),
    ),
    ("measure: cycle", "circular-dependency", |s| {
        measure(s, "[Total] + 1")
    }),
    (
        "measure: filter that keeps nothing",
        "did you mean \\\"Boats\\\"",
        |s| measure(s, "CALCULATE(SUM(Sales[Amount]), Product[Category] = \"Boat\")"),
    ),
    (
        "measure: filter on a number no row holds",
        "with 2031, which is none of its values",
        |s| measure(s, "CALCULATE(SUM(Sales[Amount]), Store[StoreKey] = 2031)"),
    ),
    (
        "measure: filter on numbers no row holds",
        "with -7, which is none of its values",
        |s| measure(s, "CALCULATE(SUM(Sales[Amount]), Store[StoreKey] IN {-7, 9})"),
    ),
    (
        "measure: filter on a date no row holds",
        "with DATE(2024, 2, 5), which is none of its values",
        |s| measure(s, "CALCULATE(SUM(Sales[Amount]), Sales[Date] = DATE(2024, 2, 5))"),
    ),
    (
        "measure: date intelligence without contiguous dates",
        "moves through time over",
        |s| measure(s, "TOTALYTD(SUM(Sales[Amount]), Sales[Date])"),
    ),
    ("measure: USERELATIONSHIP on none", "no-relationship", |s| {
        measure(
            s,
            "CALCULATE(SUM(Sales[Amount]), USERELATIONSHIP(Sales[SaleKey], Store[StoreKey]))",
        )
    }),
    ("measure: RELATED without relationship", "no-relationship", |s| {
        measure(s, "SUMX(Product, RELATED(Store[StoreKey]))")
    }),
    (
        "measure: dynamic format string broken",
        "unknown-reference",
        |s| {
            let x = &mut t(s, "Sales").measures[0];
            x.format_string = None;
            x.extra.insert(
                "formatStringDefinition".into(),
                json!({"expression": "IF([Gone], \"0\", \"0.0\")"}),
            );
        },
    ),
    ("measure: detail rows broken", "unknown-column", |s| {
        t(s, "Sales").measures[0].extra.insert(
            "detailRowsDefinition".into(),
            json!({"expression": "SELECTCOLUMNS(Sales, \"a\", Sales[Gone])"}),
        );
    }),
    ("table: detail rows broken", "unknown-column", |s| {
        t(s, "Sales").extra.insert(
            "defaultDetailRowsDefinition".into(),
            json!({"expression": "SELECTCOLUMNS(Sales, \"a\", Sales[Gone])"}),
        );
    }),
    ("measure: KPI target broken", "unknown-reference", |s| {
        t(s, "Sales").measures[0].extra.insert(
            "kpi".into(),
            json!({"targetExpression": "[Gone]", "statusExpression": "1"}),
        );
    }),
    ("calculated column: missing column", "unknown-column", |s| {
        t(s, "Sales")
            .columns
            .iter_mut()
            .find(|c| c.name == "Double")
            .unwrap()
            .expression = Some("Sales[Gone] * 2".into());
    }),
    ("calculated column: wrong type", "runtime-conversion", |s| {
        t(s, "Sales")
            .columns
            .iter_mut()
            .find(|c| c.name == "Double")
            .unwrap()
            .expression = Some("VALUE(\"x\")".into());
    }),
    ("calculated column: declared another type", "", |s| {
        t(s, "Sales")
            .columns
            .iter_mut()
            .find(|c| c.name == "Double")
            .unwrap()
            .expression = Some("\"abc\"".into());
    }),
    (
        "relationship: missing column",
        "needs the column Sales[Gone]",
        |s| m(s).relationships[0].from_column = "Gone".into(),
    ),
    (
        "relationship: missing table",
        "needs the column Gone[ProductKey]",
        |s| m(s).relationships[0].to_table = "Gone".into(),
    ),
    (
        "relationship: keys of other types",
        "RELATIONSHIP_COLUMNS_SAME_DATA_TYPE",
        |s| {
            let r = &mut m(s).relationships[0];
            r.to_column = "Product".into();
        },
    ),
    (
        "relationship: wrong key, no value in common",
        "MODEL_RELATIONSHIP_WITHOUT_MATCH",
        |s| {
            let r = &mut m(s).relationships[0];
            r.from_column = "Amount".into();
            t(s, "Sales")
                .columns
                .iter_mut()
                .find(|c| c.name == "Amount")
                .unwrap()
                .data_type = DataType::Double;
        },
    ),
    (
        "relationship: one side repeats",
        "MODEL_RELATIONSHIP_ONE_SIDE_REPEATS",
        |s| {
            let r = &mut m(s).relationships[1];
            r.from_table = "Product".into();
            r.from_column = "ProductKey".into();
            r.to_table = "Sales".into();
            r.to_column = "ProductKey".into();
            r.is_active = false;
        },
    ),
    ("relationship: two active", "MODEL_DUPLICATE_ACTIVE", |s| {
        let mut r = m(s).relationships[0].clone();
        r.name = "again".into();
        r.from_column = "SaleKey".into();
        m(s).relationships.push(r);
    }),
    (
        "relationship: ambiguous path",
        "MODEL_AMBIGUOUS_FILTER_PATH",
        |s| {
            let mut r = m(s).relationships[0].clone();
            r.name = "loop".into();
            r.from_table = "Product".into();
            r.from_column = "Rank".into();
            r.to_table = "Store".into();
            r.to_column = "StoreKey".into();
            m(s).relationships.push(r);
        },
    ),
    ("relationship: two of one name", "(relationship)", |s| {
        let n = m(s).relationships[0].name.clone();
        m(s).relationships[1].name = n;
    }),
    (
        "relationship: a column with itself",
        "a relationship joins two tables",
        |s| {
            let r = &mut m(s).relationships[0];
            r.to_table = r.from_table.clone();
            r.to_column = r.from_column.clone();
        },
    ),
    ("column: sorted by a missing one", "is sorted by [Gone]", |s| {
        t(s, "Product").columns[1].sort_by_column = Some("Gone".into());
    }),
    ("column: sorted by several values", "MODEL_SORT_BY_SEVERAL", |s| {
        t(s, "Product").columns[2].sort_by_column = Some("Rank".into());
    }),
    (
        "hierarchy: level on a missing column",
        "has a level on [Gone]",
        |s| {
            t(s, "Product").extra["hierarchies"][0]["levels"][0]["column"] = json!("Gone");
        },
    ),
    (
        "hierarchy: one column on two levels",
        "two levels on [Product]",
        |s| {
            t(s, "Product").extra["hierarchies"][0]["levels"][0]["column"] = json!("Product");
        },
    ),
    ("hierarchy: without levels", "has no level", |s| {
        t(s, "Product").extra["hierarchies"][0]["levels"] = json!([]);
    }),
    ("role: missing column", "unknown-column", |s| {
        m(s).roles[0].table_permissions[0].filter_expression = Some("Store[Gone] = 1".into())
    }),
    ("role: missing table", "filters the table `Gone`", |s| {
        m(s).roles[0].table_permissions[0].table = "Gone".into()
    }),
    ("role: not true or false", "runtime-non-boolean-filter", |s| {
        m(s).roles[0].table_permissions[0].filter_expression = Some("Store[StoreKey] + 1".into())
    }),
    (
        "role: text against a number",
        "runtime-incompatible-comparison",
        |s| {
            m(s).roles[0].table_permissions[0].filter_expression = Some("Store[StoreKey] = \"France\"".into())
        },
    ),
    (
        "role: a filter that keeps nothing",
        "did you mean \\\"France\\\"",
        |s| m(s).roles[0].table_permissions[0].filter_expression = Some("Store[Country] = \"Frence\"".into()),
    ),
    (
        "two tables of one name",
        "two objects named `PRODUCT` (table)",
        |s| {
            let mut x = t(s, "Product").clone();
            x.name = "PRODUCT".into();
            m(s).tables.push(x);
        },
    ),
    ("two columns of one name", "two objects named `Category`", |s| {
        let c = t(s, "Product").columns[2].clone();
        t(s, "Product").columns.push(c);
    }),
    ("two measures of one name", "two objects named `Total`", |s| {
        let mut x = t(s, "Sales").measures[1].clone();
        x.name = "TOTAL".into();
        t(s, "Product").measures.push(x);
    }),
    (
        "a measure with a column's name",
        "two objects named `amount`",
        |s| {
            let mut x = t(s, "Sales").measures[1].clone();
            x.name = "amount".into();
            t(s, "Sales").measures.push(x);
        },
    ),
    ("M: syntax", "m-syntax", |s| {
        t(s, "Store").partitions[0].expression = Some("let a = in a".into())
    }),
    ("M: missing step", "m-undefined-name", |s| {
        t(s, "Store").partitions[0].expression = Some("let a = 1 in b".into())
    }),
    ("M: missing function", "m-unknown-function", |s| {
        t(s, "Store").partitions[0].expression = Some("Table.Gone(1)".into())
    }),
    ("M: wrong number of arguments", "m-argument-count", |s| {
        t(s, "Store").partitions[0].expression = Some("Table.FromRecords()".into())
    }),
    ("M: a cycle of queries", "m-cyclic-reference", |s| {
        t(s, "Store").partitions[0].expression = Some("Store".into())
    }),
    (
        "M: a column the query does not give",
        "not found in the source data",
        |s| {
            let c = &mut t(s, "Store").columns[1];
            c.source_column = Some("Gone".into());
        },
    ),
    ("table: no partition", "", |s| t(s, "Store").partitions.clear()),
    (
        "table: marked as dates, key missing",
        "marked as a date table",
        |s| {
            t(s, "Product").extra.insert("dataCategory".into(), json!("Time"));
        },
    ),
    ("perspective: missing table", "shows the table `Gone`", |s| {
        m(s).extra.insert(
            "perspectives".into(),
            json!([{"name": "P", "tables": [{"name": "Gone"}]}]),
        );
    }),
    ("perspective: missing measure", "shows the measure `Gone`", |s| {
        m(s).extra.insert(
            "perspectives".into(),
            json!([{"name": "P", "tables": [{"name": "Sales", "measures": [{"name": "Gone"}]}]}]),
        );
    }),
    (
        "refresh policy without RangeStart",
        "refresh policy that cannot run",
        |s| {
            t(s, "Sales").extra.insert("refreshPolicy".into(), json!({"policyType": "basic", "rollingWindowGranularity": "year", "rollingWindowPeriods": 1, "incrementalGranularity": "day", "incrementalPeriods": 1, "sourceExpression": "Sales"}));
        },
    ),
    // the report
    ("visual: missing column", "has no column `Gone`", |s| {
        swap(s, 0, "Category\"", "Gone\"")
    }),
    ("visual: missing measure", "no measure named [Gone]", |s| {
        swap(s, 0, "Total\"", "Gone\"")
    }),
    ("visual: missing table", "no table named `Gone`", |s| {
        swap(s, 0, "Product\"", "Gone\"")
    }),
    ("visual: a text column summed", "which holds no numbers", |s| {
        v(s, 1).fields[1].field = FieldRef::Aggregation {
            table: "Store".into(),
            column: "Country".into(),
            function: "Sum".into(),
        }
    }),
    ("visual: unrelated fields", "does not filter [Total]", |s| {
        m(s).relationships.remove(0);
    }),
    ("visual: no field", "it has no field", |s| {
        let x = v(s, 0);
        x.fields.clear();
        x.visual_extra.shift_remove("query");
    }),
    ("visual: unknown type", "neither a visual of Power BI", |s| {
        v(s, 0).visual_type = Some("clusterdColumnChart".into())
    }),
    (
        "visual: custom visual not in the file",
        "neither a visual of Power BI",
        |s| v(s, 0).visual_type = Some("Sunburst1445472000808".into()),
    ),
    (
        "visual: its measure gives an error",
        "its values give an error",
        |s| measure(s, "DIVIDE(1, 1) + VALUE(\"x\")"),
    ),
    (
        "visual: sorted by a field it lacks",
        "sorted by Store[Country], which it does not show",
        |s| {
            let q = v(s, 0)
                .visual_extra
                .entry("query".to_string())
                .or_insert_with(|| json!({}));
            q["sortDefinition"] = json!({"sort": [{"field": {"Column": {"Expression": {"SourceRef": {"Entity": "Store"}}, "Property": "Country"}}, "direction": "Ascending"}]});
        },
    ),
    ("visual: negative size", "the visual has no size", |s| {
        v(s, 0).position.width = -5.0
    }),
    ("visual: off the page", "entirely outside the page", |s| {
        v(s, 0).position.x = 5000.0
    }),
    ("visual: over another", "the visual overlaps", |s| {
        let p = v(s, 1).position;
        v(s, 0).position = p;
    }),
    ("visual: missing group", "its group `gone`", |s| {
        v(s, 0).parent_group = Some("gone".into())
    }),
    ("visual: of its own group", "is not on the page", |s| {
        let n = vname(s, 0);
        v(s, 0).parent_group = Some(n);
    }),
    ("visual: two of one name", "duplicate visual name", |s| {
        let n = vname(s, 0);
        v(s, 1).name = n;
    }),
    (
        "visual: title from a missing measure",
        "no measure named [Gone]",
        |s| {
            container(
                s,
                0,
                "title",
                json!({"text": {"expr": {"Measure": {"Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": "Gone"}}}}),
            )
        },
    ),
    ("visual: colour that is none", "is not a colour", |s| {
        put(
            s,
            0,
            "dataPoint",
            json!({"fill": {"solid": {"color": lit("'#GG0000'")}}}),
        )
    }),
    ("visual: picture not in the file", "the picture `gone.png`", |s| {
        container(
            s,
            0,
            "background",
            json!({"image": {"image": {"name": lit("'a.png'"), "url": {"expr": {"ResourcePackageItem": {"PackageName": "RegisteredResources", "PackageType": 1, "ItemName": "gone.png"}}}, "scaling": lit("'Fit'")}}}),
        )
    }),
    ("visual: tooltip page missing", "its tooltip page `gone`", |s| {
        container(
            s,
            0,
            "visualTooltip",
            json!({"section": lit("'gone'"), "type": lit("'Canvas'")}),
        )
    }),
    ("visual: button to a missing page", "the page `gone`", |s| {
        container(
            s,
            0,
            "visualLink",
            json!({"show": lit("true"), "type": lit("'PageNavigation'"), "navigationSection": lit("'gone'")}),
        )
    }),
    (
        "visual: button to a missing bookmark",
        "the bookmark `gone`",
        |s| {
            container(
                s,
                0,
                "visualLink",
                json!({"show": lit("true"), "type": lit("'Bookmark'"), "bookmark": lit("'gone'")}),
            )
        },
    ),
    (
        "visual: button to a missing drillthrough",
        "the page `gone`",
        |s| {
            container(
                s,
                0,
                "visualLink",
                json!({"show": lit("true"), "type": lit("'Drillthrough'"), "drillthroughSection": lit("'gone'")}),
            )
        },
    ),
    ("visual: button without address", "names no address", |s| {
        container(
            s,
            0,
            "visualLink",
            json!({"show": lit("true"), "type": lit("'WebUrl'")}),
        )
    }),
    (
        "visual: axis upside down",
        "the start must be under the end",
        |s| {
            put(
                s,
                0,
                "valueAxis",
                json!({"start": lit("100D"), "end": lit("10D")}),
            )
        },
    ),
    ("filter: value the data lacks (visual)", "keep no value", |s| {
        let n = vname(s, 0);
        filter(
            s,
            "visual.filter",
            json!({"page": "One", "visual": n, "field": "Product[Category]", "in": ["Boat"]}),
        );
    }),
    ("filter: value the data lacks (page)", "keep no value", |s| {
        filter(
            s,
            "page.filter",
            json!({"page": "One", "field": "Store[Country]", "in": ["Frence"]}),
        )
    }),
    ("filter: value the data lacks (report)", "keep no value", |s| {
        filter(
            s,
            "report.filter",
            json!({"field": "Store[Country]", "in": ["Frence"]}),
        )
    }),
    ("filter: number the data lacks (page)", "keep no value", |s| {
        filter(
            s,
            "page.filter",
            json!({"page": "One", "field": "Store[StoreKey]", "in": [2031]}),
        )
    }),
    ("filter: date the data lacks (report)", "keep no value", |s| {
        filter(
            s,
            "report.filter",
            json!({"field": "Sales[Date]", "in": ["2031-02-05"]}),
        )
    }),
    ("filter: page and report share no value", "keep no value", |s| {
        filter(
            s,
            "page.filter",
            json!({"page": "One", "field": "Store[Country]", "in": ["France"]}),
        );
        filter(
            s,
            "report.filter",
            json!({"field": "Store[Country]", "in": ["Germany"]}),
        );
    }),
    ("filter: above and below nothing", "keep no value", |s| {
        let n = vname(s, 0);
        filter(
            s,
            "visual.filter",
            json!({"page": "One", "visual": n, "field": "Sales[Amount]", "conditions": [{"op": ">", "value": 100}, {"op": "<", "value": 1}]}),
        );
    }),
    ("filter: missing column", "has no column `Gone`", |s| {
        filter(
            s,
            "page.filter",
            json!({"page": "One", "field": "Store[Country]", "in": ["France"]}),
        );
        let f = page(s, 0).filter_config.as_mut().unwrap();
        *f = serde_json::from_str(&f.to_string().replace("Country", "Gone")).unwrap();
    }),
    (
        "filter: text for a number",
        "a text value is compared with",
        |s| {
            filter(
                s,
                "page.filter",
                json!({"page": "One", "field": "Store[StoreKey]", "in": [1]}),
            );
            let f = page(s, 0).filter_config.as_mut().unwrap();
            *f = serde_json::from_str(&f.to_string().replace("1L", "'one'")).unwrap();
        },
    ),
    ("report: active page missing", "the active page `gone`", |s| {
        s.report.as_mut().unwrap().active_page = Some("gone".into())
    }),
    ("report: no page", "the report has no page", |s| {
        s.report.as_mut().unwrap().pages.clear()
    }),
    ("report: every page hidden", "every page is hidden", |s| {
        for i in 0..2 {
            page(s, i).visibility = Some("HiddenInViewMode".into());
        }
    }),
    (
        "report: two pages of one title",
        "REPORT_DUPLICATE_PAGE_NAME",
        |s| page(s, 1).display_name = "One".into(),
    ),
    ("report: page without size", "the page has no size", |s| {
        page(s, 0).width = 0.0
    }),
    ("report: empty page", "", |s| page(s, 1).visuals.clear()),
    ("report: theme not in the file", "theme `gone.json`", |s| {
        s.report.as_mut().unwrap().theme_collection = Some(
            json!({"customTheme": {"name": "gone.json", "reportVersionAtImport": {"visual": "2.0.0", "report": "3.0.0", "page": "2.3.0"}, "type": "RegisteredResources"}}),
        )
    }),
    (
        "report: page picture not in the file",
        "the picture `gone.png`",
        |s| {
            page(s, 0).extra.insert("objects".into(), json!({"background": [{"properties": {"image": {"image": {"name": lit("'a.png'"), "url": {"expr": {"ResourcePackageItem": {"PackageName": "RegisteredResources", "PackageType": 1, "ItemName": "gone.png"}}}, "scaling": lit("'Fit'")}}}}]}));
        },
    ),
    ("bookmark: missing page", "its active page `gone`", |s| {
        let b = &mut s.report.as_mut().unwrap().bookmarks[0];
        Arc::make_mut(&mut b.document)["explorationState"]["activeSection"] = json!("gone");
    }),
    (
        "report: drillthrough on a missing column",
        "has no column `Gone`",
        |s| {
            page(s, 1).extra.insert("pageBinding".into(), json!({"name": "p", "type": "Drillthrough", "parameters": [{"name": "a", "boundFilter": "f", "fieldExpr": {"Column": {"Expression": {"SourceRef": {"Entity": "Store"}}, "Property": "Gone"}}}]}));
        },
    ),
    (
        "report: interaction with a missing visual",
        "REPORT_DANGLING_INTERACTION",
        |s| {
            page(s, 0).extra.insert(
                "visualInteractions".into(),
                json!([{"source": "gone", "target": "gone2", "type": "NoFilter"}]),
            );
        },
    ),
];

/// Each thing broken alone in a sound file is said by a check, in words about it. A case no check
/// speaks of has an empty text: one that starts to be found is to be given its words here.
#[test]
fn every_broken_thing_is_said() {
    let base = found(&mut shop());
    let sound: Vec<&String> = base.iter().filter(|f| !f.starts_with("model.analyze")).collect();
    assert!(sound.is_empty(), "{sound:#?}");
    let mut wrong = Vec::new();
    let mut by_check: BTreeMap<String, usize> = BTreeMap::new();
    for (name, says, break_it) in CASES {
        let mut s = shop();
        break_it(&mut s);
        let new: Vec<String> = found(&mut s).difference(&base).cloned().collect();
        let said: Vec<&String> = new.iter().filter(|f| f.contains(says)).collect();
        if says.is_empty() != said.is_empty() {
            wrong.push(format!("{name}: {new:#?}"));
        }
        let checks: BTreeSet<&str> = said.iter().filter_map(|f| f.split(' ').next()).collect();
        for c in checks {
            *by_check.entry(c.to_string()).or_default() += 1;
        }
    }
    println!("{} things broken, said by: {by_check:?}", CASES.len());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Without `values`, the check of a report loads no table: it judges the visuals the page has
/// evaluated and counts the others.
#[test]
fn values_are_judged_once_evaluated_or_when_asked() {
    let mut s = shop();
    measure(&mut s, "ERROR(\"no\")");
    let says = |v: &Value| v.to_string().contains("its values give an error");
    let v = run(&mut s, "report.validate", json!({}));
    assert!(!says(&v), "{v}");
    assert_eq!(v["values_not_checked"], 4, "{v}");
    s.snapshot();
    let v = run(&mut s, "report.validate", json!({}));
    assert!(says(&v), "{v}");
    assert_eq!(v["values_not_checked"], Value::Null, "{v}");
}

/// A table without rows yet is no fault of the visuals over it.
#[test]
fn a_model_without_data_is_not_said_to_show_nothing() {
    let mut s = shop();
    for t in &mut m(&mut s).tables {
        for p in &mut t.partitions {
            let empty: Vec<String> = t
                .columns
                .iter()
                .filter(|c| c.expression.is_none())
                .map(|c| format!("#\"{}\" = any", c.source_column.as_deref().unwrap_or(&c.name)))
                .collect();
            p.expression = Some(format!("#table(type table [{}], {{}})", empty.join(", ")));
        }
    }
    let v = run(&mut s, "report.validate", json!({"values": true}));
    assert!(!v.to_string().contains("shows nothing"), "{v}");
}

/// What a formula rightly compares a column with is not said: values it holds, zero, a list that goes
/// past the years loaded, the ends of a period, a parameter of another type.
#[test]
fn numbers_and_dates_rightly_compared_are_not_said() {
    for dax in [
        "CALCULATE(SUM(Sales[Amount]), Store[StoreKey] = 2)",
        "CALCULATE(SUM(Sales[Amount]), Sales[Amount] = 10.5)",
        "CALCULATE(SUM(Sales[Amount]), Store[StoreKey] IN {2, 3, 4})",
        "CALCULATE(SUM(Sales[Amount]), Sales[Date] = DATE(2025, 2, 5))",
        "CALCULATE(SUM(Sales[Amount]), Sales[Date] = dt\"2025-02-05\")",
        "CALCULATE(SUM(Sales[Amount]), Sales[Date] >= DATE(2031, 1, 1))",
        "IF(SELECTEDVALUE(Store[StoreKey]) = 0, BLANK(), SUM(Sales[Amount]))",
        "IF(MAX(Store[StoreKey]) = 50, 1, 2)",
    ] {
        let mut s = shop();
        measure(&mut s, dax);
        let v = run(&mut s, "model.analyze", json!({}));
        assert!(!v.to_string().contains("none of its values"), "{dax}: {v}");
    }
}
