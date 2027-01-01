//! What the page a report opens on reads, decompressed as soon as the file is open, before anything asks for it: the
//! blocks of the columns its visuals name, themselves or through their measures, and of those that relate their
//! tables.
//!
//! Only blocks are read ahead, as many as a question holds at once: the columns are still made when they are asked
//! for, by the evaluation that reserves them, and wait for the blocks being decompressed rather than ask for them
//! again. When nobody asks for them they go after [`HELD`].
//!
//! Role: decompress column (incremental)

use bicraft_model::NameCase;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use bicraft_dax::deps::{ObjectRef, References};
use bicraft_model::SemanticModel;
use bicraft_report::{FieldRef, Report};

use super::store::VertipaqStore;

/// How long the blocks wait for a question.
const HELD: Duration = Duration::from_secs(5);

/// Expressions read at most: those of the page's measures, and theirs.
const MOST_EXPRESSIONS: usize = 256;

/// Starts decompressing what the first page of `report` reads of `store`.
pub(crate) fn read_ahead(store: &VertipaqStore, model: &SemanticModel, report: &Report) {
    let Some((ranged, files)) = store.lot_files(&columns_of(model, report)) else {
        return;
    };
    let read = move || {
        let awaited = ranged.decode_ahead(&files);
        bicraft_env::timings::mark("first page: blocks decoded");
        // (the file may be closed meanwhile: nothing here keeps it)
        let left = Arc::downgrade(&ranged);
        drop(ranged);
        std::thread::sleep(HELD);
        if let Some(ranged) = left.upgrade() {
            ranged.read_ahead(awaited);
        }
    };
    // (no thread to be had: each column's are when it is asked for)
    let _ = bicraft_env::threads::let_go(
        std::thread::Builder::new().name("bicraft-first-page".into()),
        read,
    );
}

/// The columns that the visuals of the page `report` opens on read, about: the table and the name of each, those of the
/// visuals first.
fn columns_of(model: &SemanticModel, report: &Report) -> Vec<(String, String)> {
    let active = report.active_page.as_deref();
    let shown = report.pages.iter().find(|p| Some(p.name.as_str()) == active);
    let Some(page) = shown.or(report.pages.first()) else {
        return Vec::new();
    };
    let mut met: HashSet<(String, String)> = HashSet::new();
    let mut columns: Vec<(String, String)> = Vec::new();
    let mut column = |table: &str, name: &str| {
        let key = (table.to_lowercase(), name.to_lowercase());
        if met.insert(key.clone()) {
            columns.push(key);
        }
    };
    let mut measures: Vec<(String, String)> = Vec::new();
    for field in page.visuals.iter().flat_map(|v| &v.fields) {
        match &field.field {
            FieldRef::Column { table, column: name }
            | FieldRef::Aggregation {
                table, column: name, ..
            } => {
                column(table, name);
            }
            FieldRef::Measure { table, measure } => measures.push((table.clone(), measure.clone())),
            _ => {}
        }
    }
    let mut read: HashSet<(String, String)> = HashSet::new();
    // (the names of the model are looked at once, not for each measure)
    let names = (!measures.is_empty()).then(|| References::new(model));
    while let Some((table, name)) = measures.pop() {
        let key = (table.to_lowercase(), name.to_lowercase());
        if read.len() >= MOST_EXPRESSIONS || !read.insert(key) {
            continue;
        }
        let of = model.tables.iter().find(|t| t.name.same_name(&table));
        let Some(m) = of.and_then(|t| t.measures.iter().find(|m| m.name.same_name(&name))) else {
            continue;
        };
        let objects = names.as_ref().map(|n| n.of(&m.expression, Some(&table), false));
        for object in objects.unwrap_or_default() {
            match object {
                ObjectRef::Column { table, name } => column(&table, &name),
                ObjectRef::Measure { table, name } => measures.push((table, name)),
                _ => {}
            }
        }
    }
    let tables: BTreeSet<String> = columns.iter().map(|(t, _)| t.clone()).collect();
    for r in model.relationships.iter().filter(|r| r.is_active) {
        let ends = [&r.from_table, &r.to_table].map(|t| tables.contains(&t.to_lowercase()));
        if ends == [true, true] {
            columns.push((r.from_table.to_lowercase(), r.from_column.to_lowercase()));
            columns.push((r.to_table.to_lowercase(), r.to_column.to_lowercase()));
        }
    }
    columns
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::columns_of;
    use crate::Session;

    /// The columns of the page the report opens on, those its measures read through others, and those that relate
    /// their tables; none of another page.
    #[test]
    fn the_first_page_names_its_columns() {
        let mut s = Session::new();
        let mut run = |id: &str, params| s.execute(id, &params).unwrap_or_else(|e| panic!("{id}: {e}"));
        run("model.new", json!({"name": "Ahead"}));
        let m = "let Source = #table(type table [Kind = Int64.Type, Bytes = Int64.Type, Other = Int64.Type, \
                 Late = Int64.Type], {{1, 2, 3, 4}}) in Source";
        run("table.import", json!({"name": "Scenes", "m": m}));
        let m = "let Source = #table(type table [Kind = Int64.Type, Label = text], {{1, \"a\"}}) in Source";
        run("table.import", json!({"name": "Kinds", "m": m}));
        run(
            "relationship.add",
            json!({"from": "Scenes[Kind]", "to": "Kinds[Kind]"}),
        );
        for (name, expression) in [("Total", "SUM(Scenes[Bytes])"), ("Twice", "2 * [Total]")] {
            run(
                "measure.add",
                json!({"table": "Scenes", "name": name, "expression": expression}),
            );
        }
        run("report.new", json!({}));
        run("page.add", json!({"display_name": "Next"}));
        let pages: Vec<String> = s
            .report
            .as_ref()
            .unwrap()
            .pages
            .iter()
            .map(|p| p.name.clone())
            .collect();
        for (page, category, value) in [
            (&pages[0], "Kinds[Label]", "[Twice]"),
            (&pages[1], "Scenes[Other]", "Sum(Scenes[Late])"),
        ] {
            let fields = json!([{"role": "Category", "field": category}, {"role": "Y", "field": value}]);
            let drawn = json!({"page": page, "visual_type": "clusteredColumnChart", "x": 0, "y": 0, "width": 200,
                               "height": 160, "fields": fields});
            s.execute("visual.add", &drawn).unwrap();
        }
        s.execute("page.set_active", &json!({"page": pages[0]})).unwrap();
        let mut read = columns_of(s.model.as_ref().unwrap(), s.report.as_ref().unwrap());
        read.sort();
        let read: Vec<(&str, &str)> = read.iter().map(|(t, c)| (t.as_str(), c.as_str())).collect();
        assert_eq!(
            read,
            [
                ("kinds", "kind"),
                ("kinds", "label"),
                ("scenes", "bytes"),
                ("scenes", "kind")
            ]
        );
    }
}
