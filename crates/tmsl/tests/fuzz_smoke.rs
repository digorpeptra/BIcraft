//! Fuzz smoke test (M7.3): mutated `model.bim` / `DataModelSchema` JSON must give `Err` or a model,
//! never a panic, a hang or an unbounded allocation; a model that reads must write and read back.
//! Mirrors the `tmsl_read` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

const MINIMAL: &str = r#"{"name":"m","compatibilityLevel":1567,"model":{"culture":"en-US","tables":[{"name":"T","columns":[{"name":"C","dataType":"int64","sourceColumn":"C"}],"measures":[{"name":"M","expression":"SUM(T[C])"}],"partitions":[{"name":"p","source":{"type":"m","expression":"let x = 1 in x"}}]}],"relationships":[{"name":"r","fromTable":"T","fromColumn":"C","toTable":"T","toColumn":"C"}],"roles":[{"name":"R","tablePermissions":[{"name":"T","filterExpression":"TRUE()"}]}]}}"#;

#[test]
fn tmsl_read() {
    let seeds = vec![
        include_bytes!("fixtures/sales.bim").to_vec(),
        MINIMAL.as_bytes().to_vec(),
        b"{}".to_vec(),
    ];
    smoke::run("tmsl_read", &seeds, smoke::JSON_DICT, 20000, |data| {
        let text = String::from_utf8_lossy(data);
        if let Ok(model) = bicraft_tmsl::read(&text) {
            let written = bicraft_tmsl::write(&model);
            if let Err(e) = bicraft_tmsl::read(&written) {
                panic!("written model must read back: {e}");
            }
        }
    });
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
