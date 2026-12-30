//! The pages of the built-in templates over DirectQuery tables, drawn by the evaluator and by the plan by
//! blocks (`testsupport/both_engines.rs`): their rows are those of a fake PostgreSQL server, which
//! answers each engine's grouped queries, and the calculated tables stay imported beside them.

use std::path::Path;

use bicraft_data::CellValue;

use super::fold_tests::postgres::Source;
use super::*;
use crate::{SnapshotLimits, tempdir};

#[path = "../../../testsupport/both_engines.rs"]
mod both_engines;

use both_engines::{Case, all, compare, run};

/// The cells of a column as `table.rows` gives them, typed as the model has it.
fn cell(v: &Value, ty: &str) -> CellValue {
    match (ty, v) {
        (_, Value::Null) => CellValue::Null,
        ("int64", v) => v.as_i64().map_or(CellValue::Null, CellValue::Int),
        ("decimal", v) => {
            let x = v.as_f64().unwrap_or(0.0) * 10_000.0;
            CellValue::Decimal(x.round() as i64)
        }
        ("double", v) => v.as_f64().map_or(CellValue::Null, CellValue::Real),
        ("boolean", v) => v.as_bool().map_or(CellValue::Null, CellValue::Bool),
        ("dateTime", v) => {
            let day = v
                .as_str()
                .and_then(|t| t.get(..10)?.parse::<jiff::civil::Date>().ok());
            // (a serial number counts the days from 1899-12-30)
            let days = day.and_then(|d| d.since(jiff::civil::date(1899, 12, 30)).ok());
            days.map_or(CellValue::Null, |s| CellValue::DateTime(f64::from(s.get_days())))
        }
        (_, v) => CellValue::Text(v.as_str().map_or_else(|| v.to_string(), str::to_string)),
    }
}

/// A table of the model: its name, then each column's name, type and values.
type Held = (String, Vec<(String, String, Vec<CellValue>)>);

/// The rows of the tables a source could hold.
fn held(s: &mut Session) -> Result<Vec<Held>, String> {
    let model = s.model.as_ref().ok_or("no model")?;
    let tables: Vec<String> = model
        .tables
        .iter()
        .filter(|t| t.partitions.iter().any(|p| p.source_type == "m"))
        .map(|t| t.name.clone())
        .collect();
    let mut out = Vec::new();
    for name in tables {
        let mut columns: Vec<(String, String, Vec<CellValue>)> = Vec::new();
        for page in 0.. {
            let p = json!({"table": name, "offset": page * 10_000, "limit": 10_000});
            let got = run(s, "table.rows", &p)?;
            let said: Vec<&Value> = got["columns"].as_array().into_iter().flatten().collect();
            let own: Vec<usize> = (0..said.len()).filter(|i| said[*i]["kind"] == "data").collect();
            let rows: Vec<&Value> = got["rows"].as_array().into_iter().flatten().collect();
            for (n, i) in own.iter().enumerate() {
                let of = |k: &str| said[*i][k].as_str().unwrap_or_default().to_string();
                if page == 0 {
                    columns.push((of("name"), of("data_type"), Vec::new()));
                }
                let (_, ty, values) = &mut columns[n];
                values.extend(rows.iter().map(|r| cell(&r[*i], ty)));
            }
            if rows.len() < 10_000 {
                break;
            }
        }
        out.push((name, columns));
    }
    Ok(out)
}

/// The template `id`, its typed tables read from a source.
fn over_a_source(id: &str) -> Result<Session, String> {
    let mut s = Session::new();
    run(&mut s, "view.set_as_of", &json!({"as_of": "2026-06-15"}))?;
    run(
        &mut s,
        "template.new",
        &json!({"id": id, "lang": "en", "as_of": "2026-06-15"}),
    )?;
    let tables = held(&mut s)?;
    // (the server answers for as long as the process draws)
    let source: &'static Source = Box::leak(Box::new(Source::start()));
    let given: Vec<_> = tables
        .iter()
        .map(|(name, columns)| {
            let columns = columns
                .iter()
                .map(|(n, ty, v)| (n.as_str(), ty.as_str(), v.as_slice()));
            (name.as_str(), columns.collect())
        })
        .collect();
    source.hold(&given, false);
    source.allow(&mut s);
    for (name, _) in &tables {
        let partition = s.model.as_ref().and_then(|m| {
            let t = m.tables.iter().find(|t| t.name == *name)?;
            t.partitions.first().map(|p| p.name.clone())
        });
        let query = format!(
            "let\n    Source = PostgreSQL.Database(\"{}\", \"shop\"),\n    T = Source{{[Schema=\"public\", Item=\"{name}\"]}}[Data]\nin\n    T",
            source.server()
        );
        let set = json!({"table": name, "partition": partition, "expression": query});
        run(&mut s, "partition.set", &set)?;
        run(
            &mut s,
            "table.set_storage_mode",
            &json!({"table": name, "mode": "directQuery"}),
        )?;
    }
    run(
        &mut s,
        "view.set_direct_query",
        &json!({"allow_connectors": ["postgresql"]}),
    )?;
    Ok(s)
}

#[test]
fn every_page_over_a_source_is_drawn_alike_by_both_engines() {
    let cases: Vec<Case> = bicraft_templates::ids()
        .into_iter()
        .enumerate()
        // the gate takes a few of them
        .filter(|(i, _)| all() || i % 4 == 0)
        .map(|(_, id)| Case::new(format!("source {id}"), move |_: &Path| over_a_source(&id)))
        .collect();
    let test =
        "direct_query::agg_tests::pages_tests::every_page_over_a_source_is_drawn_alike_by_both_engines";
    let Some(tally) = compare(test, &cases) else {
        return;
    };
    assert!(
        tally.differences.is_empty(),
        "{} visuals differ",
        tally.differences.len()
    );
}
