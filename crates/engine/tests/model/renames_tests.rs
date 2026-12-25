//! Renames through every definition of a model that names a column or a table (G452): a model whose
//! definitions all name `Zqtable[Zqcolumn]` keeps neither name once both are renamed, in either order.

use serde_json::{Value, json};

use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn column(name: &str, more: Value) -> Value {
    let mut c = json!({"name": name, "dataType": "string", "sourceColumn": name});
    for (k, v) in more.as_object().unwrap() {
        c[k] = v.clone();
    }
    c
}

/// A model that names `Zqtable` and its `Zqcolumn` in each kind of definition BIcraft reads.
fn model() -> Session {
    let m = |expression: &str| json!([{"name": "p", "source": {"type": "m", "expression": expression}}]);
    let calculated =
        |expression: &str| json!([{"name": "p", "source": {"type": "calculated", "expression": expression}}]);
    let linguistic = json!({"Version": "1.0.0", "Language": "en-US", "Entities": {
        "zqtable.zqcolumn": {"Definition": {"Binding": {"ConceptualEntity": "Zqtable",
            "ConceptualProperty": "Zqcolumn"}}, "State": "Generated"}}});
    let doc = json!({"name": "R", "compatibilityLevel": 1702, "model": {
        "culture": "en-US",
        "tables": [
            {"name": "Zqtable",
             "columns": [
                column("Zqcolumn", json!({"sourceColumn": "c", "variations": [{"name": "v",
                    "relationship": "r", "isDefault": true,
                    "defaultHierarchy": {"table": "Zqtable", "hierarchy": "H"}}]})),
                column("Sorted", json!({"sortByColumn": "Zqcolumn"})),
                column("Shown", json!({"relatedColumnDetails":
                    {"groupByColumns": [{"groupingColumn": "Zqcolumn"}]}})),
             ],
             "hierarchies": [{"name": "H", "levels": [
                {"name": "First", "ordinal": 0, "column": "Zqcolumn"},
                {"name": "Second", "ordinal": 1, "column": "Shown"}]}],
             "calendars": [{"name": "C", "calendarColumnGroups": [
                {"timeUnit": "year", "primaryColumn": "Zqcolumn", "associatedColumns": ["Sorted"]},
                {"timeUnit": "month", "primaryColumn": "Shown", "associatedColumns": ["Zqcolumn"]}]}],
             "measures": [
                {"name": "M", "expression": "COUNTROWS(DISTINCT(Zqtable[Zqcolumn]))",
                 "formatStringDefinition": {"expression": "MAX('Zqtable'[Zqcolumn])"},
                 "detailRowsDefinition": {"expression": "SELECTCOLUMNS(Zqtable, \"x\", Zqtable[Zqcolumn])"},
                 "kpi": {"targetExpression": "COUNTROWS(VALUES(Zqtable[Zqcolumn]))"}}],
             "defaultDetailRowsDefinition": {"expression": "SELECTCOLUMNS(Zqtable, \"x\", [Zqcolumn])"},
             "partitions": m("#table({\"c\"}, {})")},
            {"name": "Agg", "columns": [column("K", json!({"alternateOf": {
                "baseColumn": {"table": "Zqtable", "column": "Zqcolumn"}, "summarization": "groupBy"}})),
                column("N", json!({"dataType": "int64", "alternateOf": {
                    "baseTable": "Zqtable", "summarization": "count"}}))],
             "partitions": m("#table({\"K\", \"N\"}, {})")},
            {"name": "Copy", "columns": [
                {"type": "calculatedTableColumn", "name": "Kept", "dataType": "string",
                 "sourceColumn": "Zqtable[Zqcolumn]"},
                {"type": "calculatedTableColumn", "name": "Zqcolumn", "dataType": "string",
                 "isNameInferred": true, "sourceColumn": "Zqtable[Zqcolumn]"}],
             "partitions": calculated("SELECTCOLUMNS(Zqtable, \"Kept\", Zqtable[Zqcolumn], Zqtable[Zqcolumn])")},
            {"name": "Items", "calculationGroup": {"precedence": 1,
                "noSelectionExpression": {"expression": "CALCULATE(SELECTEDMEASURE(), Zqtable[Zqcolumn] = \"a\")",
                    "formatStringDefinition": {"expression": "MAX(Zqtable[Zqcolumn])"}},
                "multipleOrEmptySelectionExpression": {"expression": "COUNTROWS(VALUES(Zqtable[Zqcolumn]))",
                    "formatStringDefinition": {"expression": "MIN(Zqtable[Zqcolumn])"}},
                "calculationItems": [
                {"name": "Only", "expression": "CALCULATE(SELECTEDMEASURE(), Zqtable[Zqcolumn] = \"a\")"}]},
             "columns": [column("Name", json!({}))],
             "partitions": [{"name": "p", "source": {"type": "calculationGroup"}}]},
        ],
        "relationships": [{"name": "r", "fromTable": "Zqtable", "fromColumn": "Zqcolumn",
            "toTable": "Copy", "toColumn": "Kept"}],
        "roles": [{"name": "R", "modelPermission": "read", "tablePermissions": [{"name": "Zqtable",
            "filterExpression": "[Zqcolumn] = \"a\" && Zqtable[Zqcolumn] <> \"b\"",
            "columnPermissions": [{"name": "Zqcolumn", "metadataPermission": "none"}]}]}],
        "perspectives": [{"name": "P", "tables": [{"name": "Zqtable",
            "columns": [{"name": "Zqcolumn"}], "hierarchies": [{"name": "H"}]}]}],
        "cultures": [{"name": "fr-FR",
            "translations": {"model": {"name": "Model", "tables": [{"name": "Zqtable",
                "translatedCaption": "Une table",
                "columns": [{"name": "Zqcolumn", "translatedCaption": "Une colonne"}]}]}},
            "linguisticMetadata": {"content": linguistic, "contentType": "json"}}],
    }});
    let mut s = Session::new();
    s.model = Some(bicraft_tmsl::read(&doc.to_string()).unwrap());
    let of = json!({"table": "Zqtable", "column": "Zqcolumn"});
    let mut list = of.clone();
    list["name"] = json!("Grouped");
    list["groups"] = json!([{"name": "ab", "values": ["a", "b"]}]);
    run(&mut s, "column.group", list);
    run(
        &mut s,
        "column.add",
        json!({"table": "Zqtable", "name": "Number", "data_type": "int64"}),
    );
    run(
        &mut s,
        "parameter.fields",
        json!({"name": "Pick", "fields": [{"field": "Zqtable[Zqcolumn]", "label": "One"}]}),
    );
    s
}

/// The places of the model as saved that still say `word`, their line and the ones around it.
fn left(s: &Session, word: &str) -> Vec<String> {
    let text = bicraft_tmsl::write(s.model.as_ref().unwrap());
    let lines: Vec<&str> = text.lines().collect();
    let said = |l: &str| l.to_lowercase().contains(word);
    (0..lines.len())
        .filter(|i| said(lines[*i]))
        .map(|i| lines[i.saturating_sub(2)..(i + 2).min(lines.len())].join("\n"))
        .collect()
}

fn rename_column(s: &mut Session, table: &str) {
    run(
        s,
        "column.rename",
        json!({"table": table, "name": "Zqcolumn", "new_name": "New name"}),
    );
}

fn rename_table(s: &mut Session) {
    run(
        s,
        "table.rename",
        json!({"name": "Zqtable", "new_name": "New table"}),
    );
}

#[test]
fn no_definition_keeps_the_old_name_of_a_column_or_a_table() {
    for column_first in [true, false] {
        let mut s = model();
        let before = bicraft_tmsl::write(s.model.as_ref().unwrap());
        assert!(left(&s, "zqcolumn").len() > 20 && left(&s, "zqtable").len() > 15);
        if column_first {
            rename_column(&mut s, "Zqtable");
            assert_eq!(left(&s, "zqcolumn"), Vec::<String>::new());
            rename_table(&mut s);
        } else {
            rename_table(&mut s);
            assert_eq!(left(&s, "zqtable"), Vec::<String>::new());
            rename_column(&mut s, "New table");
        }
        for word in ["zqcolumn", "zqtable"] {
            assert_eq!(
                left(&s, word),
                Vec::<String>::new(),
                "column first: {column_first}"
            );
        }
        // each definition still says something, of the new names
        let m = s.model.as_ref().unwrap();
        let hidden = &m.roles[0].table_permissions[0].extra["columnPermissions"][0];
        assert_eq!(hidden["name"], "New name");
        // one undo step per rename, metadata included
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(bicraft_tmsl::write(s.model.as_ref().unwrap()), before);
    }
}

/// Edit groups starts from the grouped column under its new name, for a list, bins of a size and a
/// number of bins, after a rename of the column, of the table and of both.
#[test]
fn groups_and_bins_are_edited_after_a_rename_of_their_column_and_table() {
    let rows = "#table(type table [Qty = Int64.Type, Kind = text], {{1, \"a\"}, {12, \"b\"}, {25, \"c\"}})";
    for (rename, both) in [("column", false), ("table", false), ("both", true)] {
        let mut s = Session::new();
        for (id, p) in [
            ("model.new", json!({"name": "G"})),
            (
                "table.add",
                json!({"name": "T", "partition": {"source_type": "m", "expression": rows}}),
            ),
            (
                "column.add",
                json!({"table": "T", "name": "Qty", "data_type": "int64"}),
            ),
            (
                "column.add",
                json!({"table": "T", "name": "Kind", "data_type": "string"}),
            ),
            (
                "column.group",
                json!({"table": "T", "column": "Kind", "name": "List",
                       "groups": [{"name": "ab", "values": ["a", "b"]}]}),
            ),
            (
                "column.group",
                json!({"table": "T", "column": "Qty", "name": "Sized", "bin_size": 10}),
            ),
            (
                "column.group",
                json!({"table": "T", "column": "Qty", "name": "Counted", "bin_count": 3}),
            ),
        ] {
            run(&mut s, id, p);
        }
        let table = if rename == "column" { "T" } else { "Facts" };
        if both || rename == "table" {
            run(&mut s, "table.rename", json!({"name": "T", "new_name": "Facts"}));
        }
        let (kind, qty) = match rename {
            "table" => ("Kind", "Qty"),
            _ => ("Sort of", "Units"),
        };
        if kind != "Kind" {
            for (old, new) in [("Kind", kind), ("Qty", qty)] {
                run(
                    &mut s,
                    "column.rename",
                    json!({"table": table, "name": old, "new_name": new}),
                );
            }
        }
        let t = s.model.as_ref().unwrap().table(table).unwrap();
        for (group, of) in [("List", kind), ("Sized", qty), ("Counted", qty)] {
            let c = t.columns.iter().find(|c| c.name == group).unwrap();
            let kept = &c.extra["extendedProperties"][0]["value"]["groupedColumns"][0]["Column"];
            assert_eq!(kept["Property"], of, "{rename}, {group}");
            assert_eq!(
                kept["Expression"]["SourceRef"]["Entity"], table,
                "{rename}, {group}"
            );
            let state = c
                .annotations
                .iter()
                .find(|a| a.name == "GroupingDesignState")
                .unwrap();
            let state: Value = serde_json::from_str(&state.value).unwrap();
            assert_eq!(state["Sources"][0]["Entity"], table, "{rename}, {group}");
            assert_eq!(state["GroupedColumns"][0]["Column"]["Property"], of);
            let said = state.to_string();
            assert!(!said.contains("\"Kind\"") || rename == "table", "{said}");
            assert!(!said.contains("\"Qty\"") || rename == "table", "{said}");
        }
    }
}
