//! `Python.Execute` and `R.Execute` in the engine's evaluations (G108): a script runs only when
//! the caller names its family in `allow_connectors` (nothing names it for them), never in
//! server mode, and then with the user's own interpreter (tested only where Python with pandas
//! is on the PATH; no test runs R).

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{ServerConfig, Session};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const SCRIPT: &str = r#"let
    Source = #table(type table [n = Int64.Type, s = text], {{1, "a"}, {2, "b"}, {3, null}}),
    Run = Python.Execute("out = dataset[dataset['n'] >= 2].copy()#(lf)out['n2'] = out['n'] * 10", [dataset = Source]),
    out = Run{[Name = "out"]}[Value]
in
    out"#;

fn python_with_pandas() -> bool {
    let exe = if cfg!(windows) { "python" } else { "python3" };
    let ok = std::process::Command::new(exe)
        .args(["-c", "import pandas"])
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("note: no Python with pandas on the PATH; the script run is not tested");
    }
    ok
}

#[test]
fn scripts_run_only_when_allowed_and_never_on_a_server() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M"}));
    // not named: the script never runs, and the error says how to allow it
    for allow in [json!(null), json!([]), json!(["web"]), json!(["r"])] {
        let e = s
            .execute(
                "query.preview",
                &json!({"expression": SCRIPT, "allow_connectors": allow}),
            )
            .unwrap_err();
        assert!(e.contains("allow_connectors: [\"python\"]"), "{allow}: {e}");
    }
    // the folding indicators of a script step do not name it either (nothing allows it unasked)
    match s.execute("query.folding", &json!({"expression": SCRIPT})) {
        Ok(v) => assert!(!v["connectors"].to_string().contains("python"), "{v}"),
        Err(e) => assert!(!e.contains("[\"python\"] to let"), "{e}"),
    }
    // a server never runs one
    let dir = TempDir::new("engine-scripts-server");
    let mut srv = Session::server(ServerConfig::new(dir.path()).unwrap().allow_network(true));
    run(&mut srv, "model.new", json!({"name": "M"}));
    let e = srv
        .execute(
            "query.preview",
            &json!({"expression": SCRIPT, "allow_connectors": ["python"]}),
        )
        .unwrap_err();
    assert!(e.contains("server mode") && e.contains("never run"), "{e}");
    // allowed in a local session: the user's own Python runs it
    if !python_with_pandas() {
        return;
    }
    let v = run(
        &mut s,
        "query.preview",
        json!({"expression": SCRIPT, "allow_connectors": ["python"]}),
    );
    assert_eq!(v["rows"], json!([[2, "b", 20], [3, null, 30]]), "{v}");
    assert_eq!(v["columns"][0], json!({"name": "n", "data_type": "int64"}), "{v}");
}
