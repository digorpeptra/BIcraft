//! Object-level security: `role.set_permission` writes a table's or a column's
//! `metadataPermission` (and removes it), refuses a table that would break a relationship chain,
//! and View as applies it: what a role hides fails as a missing object in `dax.evaluate` and in
//! visuals, the rest works; RLS and OLS from different roles are refused; TMDL, TMSL and PBIX
//! saves keep it.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Sales(ProductKey, Amount) many-to-one Product(ProductKey, Name, Cost); [Total] and [Cost
/// total]; roles NoCost (hides Product[Cost]), NoProduct (hides Product) and East (a row filter).
fn shop() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "m": "#table(type table [ProductKey = number, Amount = number], {{1, 10}, {1, 5}, {2, 7}})"}),
        ),
        (
            "table.import",
            json!({"name": "Product", "m": "#table(type table [ProductKey = number, Name = text, Cost = number], {{1, \"Bike\", 4}, {2, \"Car\", 300}})"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[ProductKey]", "to": "Product[ProductKey]"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Cost total", "expression": "SUM(Product[Cost])"}),
        ),
        ("role.add", json!({"name": "NoCost"})),
        (
            "role.set_permission",
            json!({"role": "NoCost", "table": "Product", "column": "cost", "metadata_permission": "none"}),
        ),
        ("role.add", json!({"name": "NoProduct"})),
        (
            "role.set_permission",
            json!({"role": "NoProduct", "table": "Product", "metadata_permission": "none"}),
        ),
        ("role.add", json!({"name": "East"})),
        (
            "role.set_filter",
            json!({"role": "East", "table": "Sales", "filter_expression": "[ProductKey] = 1"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    s
}

fn perms(s: &Session, role: &str) -> Value {
    let r = s
        .model
        .as_ref()
        .unwrap()
        .roles
        .iter()
        .find(|r| r.name == role)
        .unwrap();
    serde_json::to_value(&r.table_permissions).unwrap()
}

fn eval(s: &mut Session, q: &str) -> Result<Value, String> {
    s.execute("dax.evaluate", &json!({"query": q}))
}

fn view_as(s: &mut Session, roles: &[&str]) {
    run(s, "view.interact", json!({"action": "view_as", "roles": roles}));
}

#[test]
fn set_permission_writes_and_removes_metadata_permission() {
    let mut s = shop();
    assert_eq!(
        perms(&s, "NoCost"),
        json!([{"table": "Product", "extra": {"columnPermissions": [{"name": "Cost", "metadataPermission": "none"}]}}])
    );
    assert_eq!(
        perms(&s, "NoProduct"),
        json!([{"table": "Product", "extra": {"metadataPermission": "none"}}])
    );
    // read is written as is; null removes it, and the emptied permission goes
    run(
        &mut s,
        "role.set_permission",
        json!({"role": "NoProduct", "table": "Product", "metadata_permission": "read"}),
    );
    assert_eq!(perms(&s, "NoProduct")[0]["extra"]["metadataPermission"], "read");
    run(
        &mut s,
        "role.set_permission",
        json!({"role": "NoCost", "table": "Product", "column": "Cost", "metadata_permission": null}),
    );
    assert_eq!(perms(&s, "NoCost"), json!([]));
    // a row filter keeps its table permission
    run(
        &mut s,
        "role.set_permission",
        json!({"role": "East", "table": "Sales", "column": "Amount", "metadata_permission": "none"}),
    );
    run(
        &mut s,
        "role.set_permission",
        json!({"role": "East", "table": "Sales", "column": "Amount", "metadata_permission": null}),
    );
    assert_eq!(perms(&s, "East")[0]["filter_expression"], "[ProductKey] = 1");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(
        perms(&s, "East")[0]["extra"]["columnPermissions"][0]["name"],
        "Amount"
    );
    for bad in [
        json!({"role": "Nobody", "table": "Sales", "metadata_permission": "none"}),
        json!({"role": "East", "table": "Nope", "metadata_permission": "none"}),
        json!({"role": "East", "table": "Sales", "column": "Nope", "metadata_permission": "none"}),
        json!({"role": "East", "table": "Sales", "metadata_permission": "write"}),
        json!({"role": "East", "table": "Sales"}),
    ] {
        assert!(s.execute("role.set_permission", &bad).is_err(), "{bad}");
    }
}

#[test]
fn a_table_in_a_relationship_chain_cannot_be_secured() {
    let mut s = shop();
    run(
        &mut s,
        "table.import",
        json!({"name": "Supplier", "m": "#table(type table [SupplierKey = number], {{1}})"}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Product", "name": "SupplierKey", "expression": "1", "data_type": "int64"}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Product[SupplierKey]", "to": "Supplier[SupplierKey]"}),
    );
    let e = s
        .execute(
            "role.set_permission",
            &json!({"role": "East", "table": "Product", "metadata_permission": "none"}),
        )
        .unwrap_err();
    assert!(e.contains("relationship chain"), "{e}");
    // its columns can be
    run(
        &mut s,
        "role.set_permission",
        json!({"role": "East", "table": "Product", "column": "Cost", "metadata_permission": "none"}),
    );
}

#[test]
fn view_as_hides_what_the_role_secures() {
    let mut s = shop();
    view_as(&mut s, &["NoCost"]);
    let ok = eval(&mut s, "EVALUATE ROW(\"t\", [Total])").unwrap();
    assert!(ok.to_string().contains("22"), "{ok}");
    // the column, and a measure that reads it, fail as a missing object
    let e = eval(&mut s, "EVALUATE ROW(\"c\", SUM(Product[Cost]))").unwrap_err();
    assert!(e.contains("cannot find column 'Product'[Cost]"), "{e}");
    let e = eval(&mut s, "EVALUATE ROW(\"c\", [Cost total])").unwrap_err();
    assert!(e.contains("object-level security"), "{e}");
    // the other columns of the table still work
    let names = eval(&mut s, "EVALUATE VALUES(Product[Name])").unwrap();
    assert!(names.to_string().contains("Bike"), "{names}");
    // a whole table
    view_as(&mut s, &["NoProduct"]);
    let e = eval(&mut s, "EVALUATE VALUES(Product[Name])").unwrap_err();
    assert!(e.contains("cannot find table 'Product'"), "{e}");
    let e = eval(&mut s, "EVALUATE ROW(\"n\", COUNTROWS(Product))").unwrap_err();
    assert!(e.contains("object-level security"), "{e}");
    // stopped: everything is back
    run(
        &mut s,
        "view.interact",
        json!({"action": "view_as", "roles": null}),
    );
    let all = eval(&mut s, "EVALUATE ROW(\"c\", [Cost total])").unwrap();
    assert!(all.to_string().contains("304"), "{all}");
}

#[test]
fn roles_unite_and_rls_with_ols_from_another_role_is_refused() {
    let mut s = shop();
    // an object is hidden only when every role hides it: NoCost grants the table and its other columns
    view_as(&mut s, &["NoCost", "NoProduct"]);
    let names = eval(&mut s, "EVALUATE VALUES(Product[Name])").unwrap();
    assert!(names.to_string().contains("Bike"), "{names}");
    // a row filter in one role and object-level security in another, whichever comes first, and when one of
    // them has both
    run(
        &mut s,
        "role.set_permission",
        json!({"role": "East", "table": "Sales", "column": "Amount", "metadata_permission": "none"}),
    );
    for roles in [["East", "NoCost"], ["NoCost", "East"]] {
        view_as(&mut s, &roles);
        let e = eval(&mut s, "EVALUATE ROW(\"n\", COUNTROWS(Sales))").unwrap_err();
        assert!(e.contains("cannot be combined"), "{roles:?}: {e}");
    }
}

/// Neither role shows the column: one hides it, the other hides its whole table.
#[test]
fn a_column_hidden_by_one_role_in_a_table_hidden_by_the_other_is_seen_by_neither() {
    for roles in [["NoCost", "NoProduct"], ["NoProduct", "NoCost"]] {
        let mut s = shop();
        view_as(&mut s, &roles);
        for q in [
            "EVALUATE ROW(\"c\", [Cost total])",
            "EVALUATE VALUES(Product[Cost])",
        ] {
            let e = eval(&mut s, q).unwrap_err();
            assert!(e.contains("object-level security"), "{roles:?} {q}: {e}");
        }
        let info = eval(&mut s, "EVALUATE INFO.VIEW.COLUMNS()").unwrap().to_string();
        assert!(info.contains("\"Name\"") && !info.contains("\"Cost\""), "{info}");
    }
}

/// "It's as if the secured tables or columns don't exist" (Microsoft Learn, "Object-level security (OLS) with
/// Power BI"): the rows of the table are those of its other columns.
#[test]
fn a_table_is_read_without_its_hidden_column() {
    let mut s = shop();
    view_as(&mut s, &["NoCost"]);
    for q in [
        "EVALUATE Product",
        "EVALUATE TOPN(5, Product)",
        "EVALUATE DISTINCT(Product)",
        "EVALUATE UNION(Product, Product)",
        "EVALUATE FILTER(Product, Product[ProductKey] > 0)",
        "EVALUATE CALCULATETABLE(Product, Sales[Amount] > 0)",
        "EVALUATE FILTER(Product, FALSE())",
        "EVALUATE ADDCOLUMNS(Product, \"t\", [Total])",
    ] {
        let v = eval(&mut s, q).unwrap_or_else(|e| panic!("{q}: {e}")).to_string();
        assert!(v.contains("Product[Name]") && !v.contains("Cost"), "{q}: {v}");
        assert!(q.contains("FALSE") || v.contains("Car"), "{q}: {v}");
    }
}

/// "Relationships that reference a secured column work provided the table the column is in is not secured" (Microsoft
/// Learn, "Object-level security", Restrictions); the key itself is told to nobody, by its name nor in a row.
#[test]
fn a_relationship_by_a_hidden_key_filters_and_the_key_is_not_read() {
    for (table, filter) in [
        ("Product", None),
        ("Sales", None),
        ("Product", Some("[Name] = \"Bike\"")),
    ] {
        let mut s = shop();
        for (id, p) in [
            ("role.add", json!({"name": "NoKey"})),
            (
                "role.set_permission",
                json!({"role": "NoKey", "table": table, "column": "ProductKey", "metadata_permission": "none"}),
            ),
        ] {
            run(&mut s, id, p);
        }
        if let Some(f) = filter {
            let p = json!({"role": "NoKey", "table": table, "filter_expression": f});
            run(&mut s, "role.set_filter", p);
        }
        view_as(&mut s, &["NoKey"]);
        let v = eval(&mut s, "EVALUATE SUMMARIZECOLUMNS(Product[Name], \"t\", [Total])").unwrap();
        let rows = &v["results"][0]["rows"];
        assert_eq!(rows[0], json!({"Product[Name]": "Bike", "[t]": 15.0}), "{v}");
        assert_eq!(rows[1].is_null(), filter.is_some(), "{v}");
        let v = eval(
            &mut s,
            "EVALUATE SELECTCOLUMNS(Sales, \"n\", RELATED(Product[Name]))",
        )
        .unwrap();
        assert!(v.to_string().contains("Bike"), "{v}");
        for q in [
            format!("EVALUATE DISTINCT({table}[ProductKey])"),
            format!("EVALUATE ROW(\"k\", SUMX({table}, [ProductKey]))"),
            format!("EVALUATE ROW(\"k\", MAX({table}[ProductKey]))"),
            format!("EVALUATE FILTER({table}, [ProductKey] = 1)"),
        ] {
            let e = eval(&mut s, &q).unwrap_err();
            let told = ["object-level security", "neither a measure nor a column"];
            assert!(told.iter().any(|t| e.contains(t)), "{q}: {e}");
        }
        let v = eval(&mut s, &format!("EVALUATE {table}")).unwrap().to_string();
        assert!(!v.contains("ProductKey"), "{v}");
    }
}

/// The column that sorts another is hidden: the other is in its own order, and nothing gives the hidden values.
#[test]
fn a_column_sorted_by_a_hidden_one_is_in_its_own_order() {
    let mut s = shop();
    let orders = |s: &mut Session, v: &Value| {
        let r = run(s, "visual.rows", json!({"page": "Main", "visual": v}));
        (r["data"]["rows"].clone(), r.to_string())
    };
    for (id, p) in [
        (
            "column.add",
            json!({"table": "Product", "name": "Turn", "expression": "-Product[ProductKey]", "data_type": "int64"}),
        ),
        (
            "column.set",
            json!({"table": "Product", "name": "Name", "sort_by_column": "Turn"}),
        ),
        ("role.add", json!({"name": "NoTurn"})),
        (
            "role.set_permission",
            json!({"role": "NoTurn", "table": "Product", "column": "Turn", "metadata_permission": "none"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "slicer", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Product[Name]"}]}),
    )["visual"]
        .clone();
    assert_eq!(orders(&mut s, &v).0, json!([["Car"], ["Bike"]]));
    view_as(&mut s, &["NoTurn"]);
    let (rows, all) = orders(&mut s, &v);
    assert_eq!(rows, json!([["Bike"], ["Car"]]));
    assert!(!all.contains("-1") && !all.contains("Turn"), "{all}");
}

/// A reader under a server's model roles is not told that a name is taken by an object hidden from them: they define
/// theirs as if it did not exist. But a column's: Power BI Desktop 2.161.851.0 refuses it, the name being used in the
/// table (2026-12-29, G1081).
#[test]
fn a_query_may_take_the_name_of_a_hidden_object() {
    let mut s = shop();
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Products", "expression": "COUNTROWS(Product)"}),
    );
    let reader = |role: &str| {
        bicraft_engine::served_roles(Some(bicraft_engine::ServedRoles {
            roles: vec![role.into()],
            user: "ana".into(),
            custom_data: None,
        }))
    };
    for (role, q) in [
        (
            "NoCost",
            "DEFINE MEASURE Product[Cost] = 42 EVALUATE ROW(\"v\", [Cost])",
        ),
        ("NoProduct", "DEFINE TABLE Product = {42} EVALUATE Product"),
        (
            "NoProduct",
            "DEFINE MEASURE Sales[Products] = 42 EVALUATE ROW(\"v\", [Products])",
        ),
    ] {
        let _held = reader(role);
        let v = eval(&mut s, q).unwrap_or_else(|e| panic!("{q}: {e}"));
        let row = v["results"][0]["rows"][0].as_object().unwrap();
        assert!(row.values().all(|x| x == 42), "{q}: {v}");
    }
    let _held = reader("NoCost");
    let q = |c: &str| format!("DEFINE COLUMN Product[{c}] = 41 + 1 EVALUATE ROW(\"v\", MAX(Product[{c}]))");
    let e = eval(&mut s, &q("Cost")).unwrap_err();
    assert!(e.contains("already has a column") && !e.contains("300"), "{e}");
    let v = eval(&mut s, &q("Price")).unwrap();
    assert_eq!(v["results"][0]["rows"][0]["[v]"], 42);
}

/// A report has measures of its own: those over a hidden table or column are listed to nobody it is hidden from.
#[test]
fn the_reports_own_measures_over_a_hidden_object_are_not_listed() {
    let mut s = shop();
    for (id, p) in [
        ("report.new", json!({})),
        (
            "report_measure.add",
            json!({"table": "Product", "name": "Own cost", "expression": "MAX(Product[Cost])"}),
        ),
        (
            "report_measure.add",
            json!({"table": "Sales", "name": "Own of own", "expression": "[Own cost] + 1"}),
        ),
        (
            "report_measure.add",
            json!({"table": "Sales", "name": "Own lines", "expression": "COUNTROWS(Sales)"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    for (role, listed) in [
        ("NoCost", vec!["Own lines"]),
        ("NoProduct", vec!["Own lines"]),
        ("East", vec!["Own cost", "Own of own", "Own lines"]),
    ] {
        let _held = bicraft_engine::served_roles(Some(bicraft_engine::ServedRoles {
            roles: vec![role.into()],
            user: "ana".into(),
            custom_data: None,
        }));
        let snap = s.snapshot();
        let of = snap["report"]["measures"].as_array().unwrap().iter();
        let names: Vec<_> = of.filter_map(|m| m["name"].as_str()).collect();
        assert_eq!(names, listed, "{role}");
    }
}

/// See records lists the table's columns: a reader is told no name of a hidden one, with rows or without.
#[test]
fn see_records_names_no_hidden_column() {
    let mut s = shop();
    for (id, p) in [
        (
            "column.add",
            json!({"table": "Sales", "name": "Twice", "expression": "Sales[Amount] * 2", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Lines", "expression": "COUNTROWS(Sales)"}),
        ),
        ("role.add", json!({"name": "NoAmount"})),
        (
            "role.set_permission",
            json!({"role": "NoAmount", "table": "Sales", "column": "Amount", "metadata_permission": "none"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(&mut s, id, p);
    }
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Product[Name]"}, {"role": "Values", "field": "[Lines]"}]}),
    )["visual"]
        .clone();
    let reader = bicraft_engine::ServedRoles {
        roles: vec!["NoAmount".into()],
        user: "ana".into(),
        custom_data: None,
    };
    let _held = bicraft_engine::served_roles(Some(reader));
    for (name, rows) in [("Nothing", 0), ("Bike", 2)] {
        let r = run(
            &mut s,
            "visual.records",
            json!({"page": "Main", "visual": v, "point": [{"c": 0, "v": name}]}),
        );
        assert_eq!(r["row_count"], rows, "{name}: {r}");
        assert_eq!(r["columns"].as_array().map(Vec::len), Some(1), "{name}: {r}");
        let told = r.to_string();
        assert!(
            !told.contains("Amount") && !told.contains("Twice"),
            "{name}: {told}"
        );
    }
}

#[test]
fn object_level_security_is_saved_to_tmdl_tmsl_and_pbix() {
    let tmp = TempDir::new("engine-ols-save");
    for (format, file) in [
        ("pbip-tmdl", "Tmdl.pbip"),
        ("pbip-tmsl", "Tmsl.pbip"),
        ("pbix", "shop.pbix"),
    ] {
        let mut s = shop();
        let path = tmp.path().join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path}));
        assert_eq!(back.model_error, None, "{format}");
        assert_eq!(perms(&back, "NoCost"), perms(&s, "NoCost"), "{format}");
        assert_eq!(perms(&back, "NoProduct"), perms(&s, "NoProduct"), "{format}");
        view_as(&mut back, &["NoCost"]);
        assert!(
            eval(&mut back, "EVALUATE ROW(\"c\", SUM(Product[Cost]))").is_err(),
            "{format}"
        );
    }
}

/// The author's filter on a hidden table stays, so the records cannot be read; what a reader is told of it names nothing.
/// Nor does a join, whose columns are those of every table the rows lead to.
#[test]
fn nothing_names_a_hidden_table() {
    let mut s = shop();
    for (id, p) in [
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        (
            "report.filter",
            json!({"field": "Product[Name]", "not_in": ["Car"]}),
        ),
        (
            "role.set_filter",
            json!({"role": "NoProduct", "table": "Sales", "filter_expression": "FALSE()"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Sales[Amount]"}, {"role": "Values", "field": "[Total]"}]}),
    )["visual"]
        .clone();
    let _held = bicraft_engine::served_roles(Some(bicraft_engine::ServedRoles {
        roles: vec!["NoProduct".into()],
        user: "ana".into(),
        custom_data: None,
    }));
    let records = json!({"page": "Main", "visual": v});
    let e = s.execute("visual.records", &records).unwrap_err();
    assert!(
        e.contains("object-level security") && !e.contains("Product"),
        "{e}"
    );
    // (no row of the sales is left: the columns are told all the same)
    for q in [
        "EVALUATE NATURALLEFTOUTERJOIN(Sales, Sales)",
        "EVALUATE NATURALINNERJOIN(Sales, Sales)",
    ] {
        let v = eval(&mut s, q).unwrap_or_else(|e| panic!("{q}: {e}")).to_string();
        assert!(v.contains("Sales[Amount]") && !v.contains("Product["), "{q}: {v}");
    }
}

/// A decomposition tree reads its fields one by one, as they are opened: one that is hidden conceals the visual before,
/// in its rows and its export as in the page.
#[test]
fn a_hidden_field_that_is_not_read_yet_is_not_named() {
    let mut s = shop();
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "decompositionTreeVisual", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Analyze", "field": "[Total]"}, {"role": "ExplainBy", "field": "Product[Name]"},
                          {"role": "ExplainBy", "field": "Product[Cost]"}]}),
    )["visual"]
        .clone();
    let p = json!({"page": "Main", "visual": v});
    assert!(run(&mut s, "visual.rows", p.clone()).to_string().contains("22"));
    let _held = bicraft_engine::served_roles(Some(bicraft_engine::ServedRoles {
        roles: vec!["NoCost".into()],
        user: "ana".into(),
        custom_data: None,
    }));
    let rows = run(&mut s, "visual.rows", p.clone());
    assert_eq!(rows["data"]["status"], "error", "{rows}");
    let export = s.execute("visual.export_data", &p).unwrap_err();
    for told in [rows.to_string(), export] {
        assert!(
            told.contains("object-level security") && !told.contains("Cost"),
            "{told}"
        );
    }
}

/// A drillthrough to another report hands the reader the source's filters, for them to be applied there: not those of the
/// author on a column hidden from them.
#[test]
fn a_drillthrough_to_another_report_names_no_hidden_column() {
    let dir = TempDir::new("engine-ols-cross");
    let mut s = shop();
    for (id, p) in [
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        ("page.add", json!({"display_name": "Detail"})),
        (
            "page.set_type",
            json!({"page": "Detail", "type": "drillthrough", "fields": ["Product[Name]"], "cross_report": true}),
        ),
        ("report.settings", json!({"cross_report_drillthrough": true})),
        (
            "page.filter",
            json!({"page": "Main", "field": "Product[Cost]", "not_in": [5]}),
        ),
        (
            "page.filter",
            json!({"page": "Main", "field": "Sales[Amount]", "not_in": [6]}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Product[Name]"}, {"role": "Values", "field": "[Total]"}]}),
    )["visual"]
        .clone();
    let other = dir.path().join("Other.pbip");
    for path in [&other, &dir.path().join("Shop.pbip")] {
        run(&mut s, "file.save_as", json!({"path": path}));
    }
    let drill = json!({"action": "drillthrough", "page": "Main", "visual": v, "point": [{"c": 0, "v": "Bike"}],
        "target": "Detail", "report": other});
    let handed = |s: &Session| {
        let r = s.interact_view(&mut bicraft_engine::Interactions::default(), &drill);
        r.unwrap_or_else(|e| panic!("{e}"))["cross_report"].clone()
    };
    // the author's window carries them all
    let all = handed(&s).to_string();
    assert!(all.contains("Cost") && all.contains("Amount"), "{all}");
    let _held = bicraft_engine::served_roles(Some(bicraft_engine::ServedRoles {
        roles: vec!["NoCost".into()],
        user: "ana".into(),
        custom_data: None,
    }));
    let h = handed(&s);
    let told = h.to_string();
    assert!(!told.contains("Cost") && told.contains("Amount"), "{told}");
    assert_eq!(h["values"].as_array().map(Vec::len), Some(1), "{told}");
}
