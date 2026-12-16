//! `Python.Execute` and `R.Execute` (G108) through a script connector of the tests' own, which
//! records the tables it is given and answers with fixed data frames: the arguments a script
//! receives, the navigation table it gives back and the errors around it. Real interpreters
//! run in `crates/scripts/tests`.

use std::sync::{Arc, Mutex};

use crate::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, Connectors, RemoteColumn, RemoteRows, RemoteType,
    RemoteValue, ScriptRun, Source,
};
use crate::{CellValue, Error, SourceOptions};

/// Gives back its inputs, then a frame `extra`; keeps the inputs it was given.
#[derive(Default)]
struct Echo {
    seen: Mutex<Vec<(String, RemoteRows)>>,
}

impl Connector for Echo {
    fn name(&self) -> &'static str {
        "python"
    }

    fn handles(&self, function: &str) -> bool {
        function == "Python.Execute"
    }

    fn open(&self, _: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Err(ConnectError::new(ConnectErrorKind::Unsupported, "no source"))
    }

    fn runs_script(&self, function: &str) -> bool {
        self.handles(function)
    }

    fn run_script(
        &self,
        _: &str,
        script: &str,
        inputs: &[(String, RemoteRows)],
        _: &ScriptRun,
    ) -> Result<Vec<(String, RemoteRows)>, ConnectError> {
        if script == "fail" {
            return Err(ConnectError::new(
                ConnectErrorKind::DataSource,
                "The Python script failed: boom",
            ));
        }
        if let Ok(mut seen) = self.seen.lock() {
            seen.extend(inputs.iter().cloned());
        }
        let mut out = inputs.to_vec();
        out.push((
            "extra".into(),
            RemoteRows {
                columns: vec![RemoteColumn {
                    name: "s".into(),
                    ty: RemoteType::Text,
                    comparable: true,
                    padded_text: false,
                    binary_collation: None,
                }],
                rows: vec![vec![RemoteValue::Text(script.into())]],
            },
        ));
        Ok(out)
    }
}

fn opts(echo: &Arc<Echo>) -> SourceOptions {
    let mut connectors = Connectors::new();
    connectors.push(echo.clone());
    SourceOptions {
        connectors,
        ..SourceOptions::default()
    }
}

fn first(opts: &SourceOptions, m: &str) -> Result<Vec<CellValue>, String> {
    super::load_m_with(m, opts)
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string())
}

const SOURCE: &str = "#table(type table [n = Int64.Type, x = number, t = text, d = date, \
                      dt = datetime, u = any], {{1, 2.5, \"a\", #date(2024, 1, 31), \
                      #datetime(2024, 1, 31, 8, 30, 0.25), 1.5}, {2, null, null, null, null, null}})";

/// Each table of the arguments record reaches the script under its field name, typed; the
/// result is a `Name`/`Value` navigation table of every data frame the script leaves.
#[test]
fn tables_reach_the_script_and_frames_come_back() {
    let echo = Arc::new(Echo::default());
    let o = opts(&echo);
    let run = format!("Python.Execute(\"print(1)\", [dataset = {SOURCE}])");
    let check = format!(
        "#table({{\"OK\"}}, {{{{Table.ColumnNames({run}) = {{\"Name\", \"Value\"}} and \
         {run}[Name] = {{\"dataset\", \"extra\"}} and \
         {run}{{[Name = \"extra\"]}}[Value]{{0}}[s] = \"print(1)\" and \
         {run}{{[Name = \"dataset\"]}}[Value]{{0}}[d] = #date(2024, 1, 31) and \
         Table.RowCount({run}{{[Name = \"dataset\"]}}[Value]) = 2}}}})"
    );
    assert_eq!(first(&o, &check), Ok(vec![CellValue::Bool(true)]));
    let seen = echo.seen.lock().unwrap();
    let (name, rows) = &seen[0];
    assert_eq!(name, "dataset");
    let types: Vec<RemoteType> = rows.columns.iter().map(|c| c.ty).collect();
    assert_eq!(
        types,
        [
            RemoteType::Int64,
            RemoteType::Double,
            RemoteType::Text,
            RemoteType::Date,
            RemoteType::DateTime,
            RemoteType::Double
        ]
    );
    assert_eq!(
        rows.rows[0],
        [
            RemoteValue::Int(1),
            RemoteValue::Double(2.5),
            RemoteValue::Text("a".into()),
            RemoteValue::Date {
                year: 2024,
                month: 1,
                day: 31
            },
            RemoteValue::DateTime {
                year: 2024,
                month: 1,
                day: 31,
                millis: 30_600_250
            },
            RemoteValue::Double(1.5)
        ]
    );
    assert!(rows.rows[1].iter().skip(1).all(|v| *v == RemoteValue::Null));
}

/// What a script is not given: other values than tables, columns of other kinds; the
/// arguments counted as for a library function; the script's own failure catchable.
#[test]
fn script_arguments_and_failures() {
    let echo = Arc::new(Echo::default());
    let o = opts(&echo);
    for (m, wanted) in [
        ("Python.Execute(\"x\", [dataset = 1])", "passes only tables"),
        (
            "Python.Execute(\"x\", [d = #table({\"a\"}, {{1}, {\"b\"}})])",
            "mixes kinds",
        ),
        (
            "Python.Execute(\"x\", [d = #table({\"a\"}, {{{1}}})])",
            "mixes kinds",
        ),
        ("Python.Execute(\"x\", null, 3)", "between 1 and 2"),
        ("Python.Execute(1)", "Text"),
        ("Python.Execute(\"fail\")", "boom"),
    ] {
        let r = first(&o, m);
        assert!(r.as_ref().is_err_and(|e| e.contains(wanted)), "{m}: {r:?}");
    }
    let caught = "#table({\"A\"}, {{try Table.RowCount(Python.Execute(\"fail\")) otherwise -1}})";
    assert_eq!(first(&o, caught), Ok(vec![CellValue::Int(-1)]));
    // without the connector the script never runs, and the message says how to allow it
    let r = super::load_m_with("Python.Execute(\"x\")", &SourceOptions::default());
    let Err(Error::ExternalSource(m)) = r else {
        panic!("{r:?}")
    };
    assert!(m.contains("only when you allow script execution"), "{m}");
    assert!(echo.seen.lock().unwrap().is_empty());
}

/// Get data's Navigator of a script (`navigate::script`): an item per data frame the script
/// leaves, each `Source{[Name=…]}[Value]` over the script's call, which loads the frame.
#[test]
fn the_navigator_lists_a_scripts_frames_and_each_loads() {
    let echo = Arc::new(Echo::default());
    let o = opts(&echo);
    let items = super::navigate::script("Python.Execute", "df = \"#1\"", &o).unwrap();
    let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["extra"]);
    let m = &items[0].m;
    assert!(
        m.contains("Python.Execute(\"df = \"\"#(#)1\"\"\")") && m.contains("Source{[Name=\"extra\"]}[Value]"),
        "{m}"
    );
    assert_eq!(first(&o, m), Ok(vec![CellValue::Text("df = \"#1\"".into())]));
    let e = super::navigate::script("Python.Execute", "fail", &o).unwrap_err();
    assert!(e.to_string().contains("boom"), "{e}");
}
