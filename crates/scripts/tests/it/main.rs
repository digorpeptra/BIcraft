//! Scripts run by a real interpreter: Python with pandas when the machine has them (each test
//! prints a note and passes without them, so CI machines without Python pass), and R where it is found.
//! How scripts are stopped is tested with a stand-in, everywhere (`stopped.rs`).

#[path = "../../../../testsupport/script_stand_in.rs"]
mod script_stand_in;
mod stopped;
#[path = "../../../../testsupport/tempdir.rs"]
mod tempdir;

use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::connect::{
    ConnectErrorKind, Connector, Connectors, RemoteColumn, RemoteRows, RemoteType, RemoteValue, ScriptRun,
};
use bicraft_data::{CellValue, DataType, DateKind, SourceOptions};
use bicraft_scripts::{Language, ScriptConnector, Settings};

/// Whether `python` (or `python3`) with pandas runs here; prints a note when not.
fn python() -> bool {
    let Ok(exe) = bicraft_scripts::run::interpreter(Language::Python, None) else {
        return false;
    };
    let ok = std::process::Command::new(exe)
        .args(["-c", "import pandas"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("note: no Python with pandas on the PATH; the Python script test is skipped");
    }
    ok
}

/// Whether `Rscript` runs here; prints a note when not.
fn r() -> bool {
    let ok = bicraft_scripts::run::interpreter(Language::R, None).is_ok_and(|exe| {
        let version = std::process::Command::new(exe).arg("--version").output();
        version.is_ok_and(|o| o.status.success())
    });
    if !ok {
        eprintln!("note: no Rscript on the PATH; the R script test is skipped");
    }
    ok
}

/// The times a script is given come back from it as they were: to 100 ns through pandas, to the microsecond, which is
/// all their doubles hold, through R.
#[test]
fn times_come_back_from_a_script_as_they_were() {
    // (the ticks that the values are whole numbers of)
    let languages = [
        (Language::Python, "Python.Execute", python(), 1),
        (Language::R, "R.Execute", r(), 10),
    ];
    for (language, function, there, step) in languages {
        if !there {
            continue;
        }
        let rows = (0..500u16).map(|i| {
            let day = RemoteValue::DateTime {
                year: 2026,
                month: 1,
                day: 5,
                millis: u32::from(i) * 172_799,
            };
            vec![day.finer(i * 13 / step * step)]
        });
        let input = RemoteRows {
            columns: vec![column("at", RemoteType::DateTime)],
            rows: rows.collect(),
        };
        let connector = ScriptConnector::new(language, Settings::default());
        let given = [("dataset".to_string(), input.clone())];
        let frames = connector
            .run_script(function, "y = 1", &given, &caps(None))
            .unwrap();
        assert_eq!(frames[0].1, input, "{function}");
    }
}

fn connector() -> ScriptConnector {
    ScriptConnector::new(Language::Python, Settings::default())
}

fn caps(timeout: Option<Duration>) -> ScriptRun {
    ScriptRun {
        max_rows: 1_000_000,
        max_bytes: 64 << 20,
        timeout,
    }
}

fn column(name: &str, ty: RemoteType) -> RemoteColumn {
    RemoteColumn {
        name: name.into(),
        ty,
        comparable: true,
        padded_text: false,
        binary_collation: None,
    }
}

/// An M query whose script filters its input and adds a column: the table comes back with its
/// rows, values and types (whole numbers, numbers, text with nulls and the empty text,
/// logicals, dates, date-times).
#[test]
fn a_script_filters_and_adds_a_column() {
    if !python() {
        return;
    }
    let script = "import pandas as pd\n\
                  out = dataset[dataset['n'] > 1].copy()\n\
                  out['twice'] = out['x'] * 2\n";
    let m = format!(
        "let Source = #table(type table [n = Int64.Type, x = number, t = text, b = logical, \
         d = date, dt = datetime], {{\
           {{1, 0.5, \"a\", true, #date(2024, 1, 31), #datetime(2024, 1, 31, 8, 30, 0.25)}}, \
           {{2, 1.25, null, false, #date(1999, 12, 31), null}}, \
           {{3, -2, \"\", null, null, #datetime(2000, 2, 29, 23, 59, 59)}}}}), \
         Run = Python.Execute(\"{}\", [dataset = Source]), \
         out = Run{{[Name = \"out\"]}}[Value] in out",
        script.replace('\n', "#(lf)").replace('"', "\"\"")
    );
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(connector()));
    let opts = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    let t = bicraft_data::m::load_m_with(&m, &opts).unwrap();
    let names: Vec<&str> = t.columns().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["n", "x", "t", "b", "d", "dt", "twice"]);
    let types: Vec<DataType> = t.columns().iter().map(|c| c.data_type).collect();
    assert_eq!(
        types,
        [
            DataType::Int64,
            DataType::Double,
            DataType::String,
            DataType::Boolean,
            DataType::DateTime,
            DataType::DateTime,
            DataType::Double
        ]
    );
    assert_eq!(t.date_kind(4), Some(DateKind::Date));
    assert_eq!(t.date_kind(5), Some(DateKind::DateTime));
    assert_eq!(t.row_count(), 2);
    let col = |n: &str| t.column(n).unwrap().values.clone();
    assert_eq!(col("n"), [CellValue::Int(2), CellValue::Int(3)]);
    assert_eq!(col("twice"), [CellValue::Real(2.5), CellValue::Real(-4.0)]);
    assert_eq!(col("t"), [CellValue::Null, CellValue::Text(String::new())]);
    assert_eq!(col("b"), [CellValue::Bool(false), CellValue::Null]);
    assert_eq!(col("d")[0], CellValue::DateTime(36_525.0));
    assert_eq!(col("d")[1], CellValue::Null);
    assert_eq!(col("dt")[0], CellValue::Null);
    let CellValue::DateTime(x) = col("dt")[1] else {
        panic!("{:?}", col("dt"));
    };
    assert!((x - (36_585.0 + 86_399.0 / 86_400.0)).abs() < 1e-9, "{x}");
}

/// Every data frame the script leaves is a row of the result, the inputs included.
#[test]
fn two_data_frames_give_two_tables() {
    if !python() {
        return;
    }
    let input = RemoteRows {
        columns: vec![column("a", RemoteType::Int64)],
        rows: vec![vec![RemoteValue::Int(7)]],
    };
    let frames = connector()
        .run_script(
            "Python.Execute",
            "import pandas as pd\nsecond = pd.DataFrame({'s': ['x', None]})\nnot_a_frame = 3\n",
            &[("dataset".into(), input.clone())],
            &caps(None),
        )
        .unwrap();
    let names: Vec<&str> = frames.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["dataset", "second"]);
    assert_eq!(frames[0].1, input);
    assert_eq!(
        frames[1].1.rows,
        [vec![RemoteValue::Text("x".into())], vec![RemoteValue::Null]]
    );
}

/// A failing script is a data source error carrying the interpreter's message.
#[test]
fn a_failing_script_reports_its_error() {
    if !python() {
        return;
    }
    let e = connector()
        .run_script(
            "Python.Execute",
            "x = 1\nraise ValueError('no such column: zz')\n",
            &[],
            &caps(None),
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert!(
        e.message.contains("ValueError") && e.message.contains("no such column: zz"),
        "{}",
        e.message
    );
}

/// A script that never ends is stopped at the run's deadline.
#[test]
fn a_looping_script_is_stopped() {
    if !python() {
        return;
    }
    let start = Instant::now();
    let e = connector()
        .run_script(
            "Python.Execute",
            "while True:\n    pass\n",
            &[],
            &caps(Some(Duration::from_secs(2))),
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{}", e.message);
    assert!(start.elapsed() < Duration::from_secs(60), "{:?}", start.elapsed());
}

/// The home directory set is the one used: a folder without an interpreter is refused.
#[test]
fn a_home_without_an_interpreter_is_refused() {
    let home = tempdir::TempDir::new("scripts-home");
    let c = ScriptConnector::new(
        Language::R,
        Settings {
            home: Some(home.to_path_buf()),
            ..Settings::default()
        },
    );
    let e = c.run_script("R.Execute", "x <- 1", &[], &caps(None)).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported);
    assert!(e.message.contains("no R interpreter"), "{}", e.message);
}
