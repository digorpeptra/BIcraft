//! `model.add_date_table` (G145): the columns' values on hand-checked days (fiscal year, ISO
//! weeks, week and weekday numbering, culture names) from both the DAX and the M table, bounds
//! taken from the model's dates, the date-table mark, sort-by columns and relationships in one
//! undo step, refusals that change nothing, and a PBIP round trip that keeps the table.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Sales(Order Date, Ship Date, Amount): dates from 2023-03-04 to 2024-11-30.
fn shop() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "csv": "Order Date,Ship Date,Amount\n2023-03-04,2023-03-06,10\n2024-01-15,2024-01-20,20\n2024-11-30,2024-12-02,30\n"}),
    );
    s
}

/// The table's rows as {column: value}, keyed by the day (`YYYY-MM-DD`).
fn rows_by_day(s: &mut Session, table: &str) -> std::collections::HashMap<String, Value> {
    // dax.evaluate loads literal tables only: a calculated table is read by evaluating its DAX
    let t = s.model.as_ref().unwrap().table(table).unwrap();
    let q = if t.partitions[0].source_type == "calculated" {
        format!("EVALUATE {}", t.partitions[0].expression.clone().unwrap())
    } else {
        format!("EVALUATE '{table}'")
    };
    let r = run(s, "dax.evaluate", json!({"query": q, "max_rows": 100000}));
    let rows = r["results"][0]["rows"].as_array().cloned().unwrap_or_default();
    assert!(!rows.is_empty(), "{r}");
    let key = format!("{table}[Date]");
    let bare = "[Date]".to_string();
    rows.into_iter()
        .map(|row| {
            let day = row
                .get(&key)
                .or_else(|| row.get(&bare))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .get(..10)
                .unwrap_or_default()
                .to_string();
            (day, row)
        })
        .collect()
}

fn cell<'a>(
    rows: &'a std::collections::HashMap<String, Value>,
    table: &str,
    day: &str,
    col: &str,
) -> &'a Value {
    let row = rows.get(day).unwrap_or_else(|| panic!("no row for {day}"));
    row.get(format!("{table}[{col}]").as_str())
        .or_else(|| row.get(format!("[{col}]").as_str()))
        .unwrap_or_else(|| panic!("no column {col} in {row}"))
}

fn check_hand_values(source: &str) {
    let mut s = shop();
    let r = run(
        &mut s,
        "model.add_date_table",
        json!({"name": "Calendar", "source": source, "start": "2020-12-28", "end": "2026-12-31",
               "fiscal_year_start_month": 7, "iso_weeks": true, "culture": "fr-FR",
               "columns": ["year", "quarter", "month", "month_year", "week", "day_of_week", "fiscal"]}),
    );
    assert_eq!(r["start"], "2020-12-28");
    assert_eq!(r["end"], "2026-12-31");
    let rows = rows_by_day(&mut s, "Calendar");
    // one row per day
    assert_eq!(rows.len(), 2195, "{source}");
    let c = |day: &str, col: &str| cell(&rows, "Calendar", day, col).clone();
    // fiscal year starting in July, named by the year it ends in
    assert_eq!(c("2024-06-30", "Fiscal Year"), json!(2024), "{source}");
    assert_eq!(c("2024-06-30", "Fiscal Quarter"), json!(4), "{source}");
    assert_eq!(c("2024-06-30", "Fiscal Month Number"), json!(12), "{source}");
    assert_eq!(c("2024-07-01", "Fiscal Year"), json!(2025), "{source}");
    assert_eq!(c("2024-07-01", "Fiscal Quarter"), json!(1), "{source}");
    assert_eq!(c("2024-07-01", "Fiscal Month Number"), json!(1), "{source}");
    assert_eq!(c("2025-01-15", "Fiscal Quarter"), json!(3), "{source}");
    assert_eq!(c("2025-01-15", "Fiscal Month Number"), json!(7), "{source}");
    // ISO weeks: 2021-01-03 is in week 53 of 2020, 2024-12-30 in week 1 of 2025, 2026 has 53
    assert_eq!(c("2021-01-03", "ISO Week"), json!(53), "{source}");
    assert_eq!(c("2021-01-03", "ISO Year"), json!(2020), "{source}");
    assert_eq!(c("2021-01-04", "ISO Week"), json!(1), "{source}");
    assert_eq!(c("2024-12-30", "ISO Week"), json!(1), "{source}");
    assert_eq!(c("2024-12-30", "ISO Year"), json!(2025), "{source}");
    assert_eq!(c("2024-12-30", "Year"), json!(2024), "{source}");
    assert_eq!(c("2026-12-31", "ISO Week"), json!(53), "{source}");
    // weeks start on Monday: Sunday 2025-01-05 is day 7, Monday 2025-01-06 day 1
    assert_eq!(c("2025-01-05", "Day of Week Number"), json!(7), "{source}");
    assert_eq!(c("2025-01-06", "Day of Week Number"), json!(1), "{source}");
    // French names
    assert_eq!(c("2025-02-10", "Month"), json!("février"), "{source}");
    assert_eq!(c("2025-01-05", "Day of Week"), json!("dimanche"), "{source}");
    assert_eq!(c("2025-02-10", "Quarter"), json!("Q1"), "{source}");
    assert_eq!(c("2025-02-10", "Month Year Number"), json!(202502), "{source}");
    let m = s.model.as_ref().unwrap();
    let t = m.table("Calendar").unwrap();
    if source == "m" {
        // the M table's rows are read, so the date-table mark is checked against them
        assert!(r["data_checked"].is_string(), "{r}");
    }
    let expected = if source == "m" { "m" } else { "calculated" };
    assert_eq!(t.partitions[0].source_type, expected);
    let by = |c: &str| t.column(c).unwrap().sort_by_column.clone();
    assert_eq!(by("Month").as_deref(), Some("Month Number"));
    assert_eq!(by("Month Year").as_deref(), Some("Month Year Number"));
    assert_eq!(by("Day of Week").as_deref(), Some("Day of Week Number"));
    assert_eq!(t.column("Year").unwrap().summarize_by.as_deref(), Some("none"));
}

#[test]
fn dax_table_holds_the_hand_checked_fiscal_and_iso_values() {
    check_hand_values("dax");
}

#[test]
fn m_table_holds_the_same_values() {
    check_hand_values("m");
}

#[test]
fn weeks_follow_the_first_day_and_english_is_the_default_culture() {
    let mut s = shop();
    run(
        &mut s,
        "model.add_date_table",
        json!({"start": "2025-01-01", "end": "2025-12-31", "first_day_of_week": "sunday"}),
    );
    let rows = rows_by_day(&mut s, "Date");
    let c = |day: &str, col: &str| cell(&rows, "Date", day, col).clone();
    // 2025-01-01 is a Wednesday: Sunday the 5th starts week 2
    assert_eq!(c("2025-01-04", "Week of Year"), json!(1));
    assert_eq!(c("2025-01-05", "Week of Year"), json!(2));
    assert_eq!(c("2025-01-05", "Day of Week Number"), json!(1));
    assert_eq!(c("2025-01-05", "Day of Week"), json!("Sunday"));
    assert_eq!(c("2025-02-10", "Month Year"), json!("Feb 2025"));
}

#[test]
fn auto_bounds_are_whole_years_of_the_model_dates() {
    let mut s = shop();
    let r = run(&mut s, "model.add_date_table", json!({"auto": true}));
    assert_eq!(r["start"], "2023-01-01", "{r}");
    assert_eq!(r["end"], "2024-12-31", "{r}");
    assert_eq!(r["rows"], 731, "{r}");
    // without bounds, auto is the default
    let mut s = shop();
    let r = run(&mut s, "model.add_date_table", json!({"name": "Dates"}));
    assert_eq!(r["start"], "2023-01-01", "{r}");
}

#[test]
fn marks_sorts_and_relates_in_one_undo_step() {
    let mut s = shop();
    let before = s.model.clone();
    let r = run(
        &mut s,
        "model.add_date_table",
        json!({"start": "2023-01-01", "end": "2024-12-31", "relate_to": ["Sales[Order Date]"],
               "disable_auto_date": true}),
    );
    assert_eq!(r["marked_as_date_table"], true);
    assert_eq!(r["auto_date_time"], "off");
    let m = s.model.as_ref().unwrap();
    let t = m.table("Date").unwrap();
    assert_eq!(t.extra["dataCategory"], "Time");
    assert_eq!(t.column("Date").unwrap().extra["isKey"], true);
    let rel = m
        .relationships
        .iter()
        .find(|x| x.to_table == "Date")
        .expect("the relationship");
    assert_eq!(
        (rel.from_table.as_str(), rel.from_column.as_str()),
        ("Sales", "Order Date")
    );
    assert_eq!(rel.to_column, "Date");
    assert!(rel.is_active, "{rel:?}");
    assert!(
        m.annotations
            .iter()
            .any(|a| a.name == "__PBI_TimeIntelligenceEnabled" && a.value == "0")
    );
    // one undo step takes all of it back
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.model, before);
}

#[test]
fn an_ambiguous_relationship_is_refused_and_nothing_changes() {
    let mut s = shop();
    let before = s.model.clone();
    let e = s
        .execute(
            "model.add_date_table",
            &json!({"start": "2023-01-01", "end": "2024-12-31",
                    "relate_to": ["Sales[Order Date]", "Sales[Ship Date]"]}),
        )
        .unwrap_err();
    assert!(e.contains("Ship Date"), "{e}");
    assert_eq!(s.model, before);
}

#[test]
fn invalid_params_change_nothing() {
    let mut s = shop();
    let before = s.model.clone();
    for p in [
        json!({"start": "2025-01-01"}),
        json!({"start": "2025-12-31", "end": "2025-01-01"}),
        json!({"start": "2025-02-30", "end": "2025-03-01"}),
        json!({"start": "1899-01-01", "end": "1900-12-31"}),
        json!({"start": "2100-01-01", "end": "2201-01-01"}),
        json!({"start": "1950-01-01", "end": "2050-01-01"}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "auto": true}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "fiscal_year_start_month": 13}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "first_day_of_week": "someday"}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "iso_weeks": true, "first_day_of_week": "sunday"}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "culture": "xx-YY"}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "columns": ["decade"]}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "columns": ["holidays"]}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "holidays": [{"date": "2025-01-01"}]}),
        json!({"start": "2025-01-01", "end": "2025-12-31",
               "holidays": [{"date": "2025-01-01", "name": "A"}, {"date": "2025-01-01", "name": "B"}]}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "relate_to": ["Sales[Amount]"]}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "relate_to": ["Nope[Date]"]}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "name": "Sales"}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "source": "sql"}),
        json!({"start": "2025-01-01", "end": "2025-12-31", "bogus": 1}),
    ] {
        assert!(s.execute("model.add_date_table", &p).is_err(), "accepted {p}");
        assert_eq!(s.model, before, "{p} changed the model");
    }
    // no date column to take auto bounds from
    let mut empty = Session::new();
    run(&mut empty, "model.new", json!({"name": "Empty"}));
    let e = empty.execute("model.add_date_table", &json!({})).unwrap_err();
    assert!(e.contains("start"), "{e}");
}

#[test]
fn holidays_name_their_days() {
    let mut s = shop();
    let r = run(
        &mut s,
        "model.add_date_table",
        json!({"start": "2025-01-01", "end": "2025-12-31",
               "holidays": [{"date": "2025-12-25", "name": "Winter break"}, {"date": "2025-01-01", "name": "New \"Year\""},
                            {"date": "2030-01-01", "name": "Later"}]}),
    );
    assert!(r["warnings"].to_string().contains("outside"), "{r}");
    let rows = rows_by_day(&mut s, "Date");
    assert_eq!(
        cell(&rows, "Date", "2025-12-25", "Holiday"),
        &json!("Winter break")
    );
    assert_eq!(
        cell(&rows, "Date", "2025-01-01", "Holiday"),
        &json!("New \"Year\"")
    );
    assert_eq!(cell(&rows, "Date", "2025-01-02", "Holiday"), &Value::Null);
}

#[test]
fn pbip_round_trip_keeps_the_date_table() {
    for source in ["dax", "m"] {
        let dir = TempDir::new("date-table-pbip");
        let mut s = shop();
        let r = run(
            &mut s,
            "model.add_date_table",
            json!({"source": source, "start": "2024-01-01", "end": "2024-12-31", "relate_to": ["Sales[Order Date]"]}),
        );
        // created with its columns, one row per day
        let names: Vec<String> = serde_json::from_value(r["columns"].clone()).unwrap();
        assert_eq!(r["rows"], 366, "{source}");
        let model_columns: Vec<String> = s
            .model
            .as_ref()
            .unwrap()
            .table("Date")
            .unwrap()
            .columns
            .iter()
            .filter(|c| !c.is_row_number())
            .map(|c| c.name.clone())
            .collect();
        assert_eq!(model_columns, names, "{source}");
        let path = dir.path().join("Shop.pbip");
        run(
            &mut s,
            "file.save_as",
            json!({"path": path.to_string_lossy(), "format": "pbip-tmdl"}),
        );
        // a refresh loads the table's rows into the project's data
        run(&mut s, "model.refresh", json!({}));
        assert_eq!(
            loaded(&mut s, "Date"),
            (names.clone(), 366),
            "{source} after refresh"
        );
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path.to_string_lossy()}));
        let m = back.model.as_ref().unwrap();
        let t = m.table("Date").expect("the date table is kept");
        let original = s.model.as_ref().unwrap().table("Date").unwrap();
        assert_eq!(
            t.partitions[0].expression, original.partitions[0].expression,
            "{source}"
        );
        assert_eq!(t.extra["dataCategory"], "Time", "{source}");
        assert_eq!(t.column("Date").unwrap().extra["isKey"], true, "{source}");
        assert_eq!(
            t.column("Month").unwrap().sort_by_column.as_deref(),
            Some("Month Number"),
            "{source}"
        );
        assert!(
            m.relationships
                .iter()
                .any(|r| r.from_column == "Order Date" && r.to_table == "Date" && r.to_column == "Date"),
            "{source}"
        );
        // reopened, the table and its rows are there
        assert_eq!(
            loaded(&mut back, "Date"),
            (names, 366),
            "{source} after reopening"
        );
    }
}

/// The columns and row count of `table` as the session's data holds it (`EVALUATE 'T'`).
fn loaded(s: &mut Session, table: &str) -> (Vec<String>, usize) {
    let r = run(
        s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE '{table}'"), "max_rows": 100000}),
    );
    let res = &r["results"][0];
    let prefix = format!("{table}[");
    let cols = res["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let n = c["name"].as_str().unwrap();
            n.strip_prefix(&prefix)
                .and_then(|x| x.strip_suffix(']'))
                .unwrap_or(n)
                .to_string()
        })
        .collect();
    (cols, res["row_count"].as_u64().unwrap() as usize)
}

/// `localized_names`: the columns, and the ones they are sorted by, in the culture's language.
#[test]
fn columns_are_named_in_the_models_language() {
    for source in ["dax", "m"] {
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Ventes", "culture": "fr-FR"}));
        let r = run(
            &mut s,
            "model.add_date_table",
            json!({"name": "Calendrier", "source": source, "start": "2025-01-01", "end": "2025-12-31",
                   "localized_names": true, "fiscal_year_start_month": 4}),
        );
        let names: Vec<&str> = r["columns"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for n in [
            "Date",
            "Année",
            "Trimestre",
            "Mois",
            "Numéro du mois",
            "Jour de la semaine",
            "Année fiscale",
        ] {
            assert!(names.contains(&n), "{n} in {names:?}");
        }
        assert!(
            !names.iter().any(|n| n.contains("Month") || n.contains("Year")),
            "{names:?}"
        );
        let rows = rows_by_day(&mut s, "Calendrier");
        assert_eq!(
            cell(&rows, "Calendrier", "2025-02-10", "Mois"),
            "février",
            "{source}"
        );
        let t = s.model.as_ref().unwrap().table("Calendrier").unwrap();
        let by = |c: &str| t.column(c).unwrap().sort_by_column.clone();
        assert_eq!(by("Mois").as_deref(), Some("Numéro du mois"));
        assert_eq!(by("Mois année").as_deref(), Some("Numéro mois année"));
        assert_eq!(
            by("Jour de la semaine").as_deref(),
            Some("Numéro du jour de la semaine")
        );
    }
    // a language without names of its own says so
    let mut s = shop();
    let r = run(
        &mut s,
        "model.add_date_table",
        json!({"start": "2025-01-01", "end": "2025-12-31", "culture": "de-DE", "localized_names": true}),
    );
    assert!(r["columns"].as_array().unwrap().contains(&json!("Year")), "{r}");
    assert!(r["warnings"].to_string().contains("de-DE"), "{r}");
}
