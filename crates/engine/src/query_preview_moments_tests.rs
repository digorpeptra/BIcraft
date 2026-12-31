//! What the answers of the Power Query editor say of times of the day and of offsets, which a
//! loaded table does not hold.

use serde_json::{Value, json};

use crate::Session;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const VALUES: &str = "{{#datetimezone(2024, 1, 31, 8, 30, 0, 2, 0), #time(0, 0, 0), #time(8, 5, 0)}, \
                      {#datetimezone(2024, 1, 31, 0, 0, 0, -3, -30), #time(0, 0, 1), #datetimezone(2024, 1, 31, 0, 0, 0, 0, 0)}, \
                      {null, null, #datetime(2024, 1, 31, 0, 0, 0)}}";

/// A `datetimezone` is shown with its offset and a `time` without a date, midnight included, in
/// typed columns and in one of no type: in a preview, one that explains errors, an export and a
/// comparison of two steps. The loaded table keeps what Desktop loads: neither.
#[test]
fn offsets_and_times_of_the_day_are_said() {
    let dir = TempDir::new("preview-moments");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M"}));
    let m = format!(
        "let Source = #table(type table [z = datetimezone, t = time, u = any], {VALUES}), \
         Moved = Table.TransformColumns(Source, {{\"z\", each DateTimeZone.SwitchZone(_, 0), type datetimezone}}) in Source"
    );
    let shown = json!([
        ["2024-01-31T08:30:00+02:00", "00:00:00", "08:05:00"],
        [
            "2024-01-31T00:00:00-03:30",
            "00:00:01",
            "2024-01-31T00:00:00+00:00"
        ],
        [null, null, "2024-01-31"]
    ]);
    for explain in [false, true] {
        let v = run(
            &mut s,
            "query.preview",
            json!({"expression": m, "explain": explain}),
        );
        assert_eq!(v["rows"], shown, "{v}");
        assert_eq!(v["columns"][0]["date_kind"], "datetimezone", "{v}");
    }
    let out = dir.join("moments.csv");
    run(
        &mut s,
        "query.export",
        json!({"expression": m, "out": out.display().to_string()}),
    );
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("\r\n2024-01-31T00:00:00-03:30,00:00:01,"), "{text}");
    // the same instants at another offset are other values
    let v = run(
        &mut s,
        "query.step_diff",
        json!({"expression": m, "step": "Moved"}),
    );
    assert!(v.to_string().contains("2024-01-31T06:30:00+00:00"), "{v}");
    // an expectation may leave the offset unsaid
    for z in ["2024-01-31T08:30:00", "2024-01-31T08:30:00+02:00"] {
        let v = run(
            &mut s,
            "query.check",
            json!({"expression": m, "rows": [{"index": 0, "values": {"z": z}}]}),
        );
        assert_eq!(v["differences"], json!([]), "{v}");
    }
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    let v = run(&mut s, "dax.evaluate", json!({"query": "EVALUATE T"}));
    let rows = v["results"][0]["rows"].to_string();
    assert!(
        rows.contains("2024-01-31T08:30:00") && !rows.contains("+02:00"),
        "{rows}"
    );
}

/// A file read without the evaluator (a CSV file with its type step) keeps its offsets too.
#[test]
fn a_file_keeps_its_offsets() {
    let dir = TempDir::new("preview-moments-csv");
    std::fs::write(dir.join("a.csv"), "at,n\n2024-01-31T08:30:00+02:00,1\n").unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M"}));
    let m = format!(
        "Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents({}), [Delimiter=\",\"])), \
         {{{{\"at\", type datetimezone}}, {{\"n\", Int64.Type}}}})",
        super::m_text(&dir.join("a.csv").display().to_string())
    );
    let v = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "data_root": dir.display().to_string()}),
    );
    assert_eq!(v["rows"], json!([["2024-01-31T08:30:00+02:00", 1]]), "{v}");
}
