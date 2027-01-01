//! Fuzz smoke test: mutated Amazon Athena answers (the JSON of ListDataCatalogs, ListDatabases,
//! ListTableMetadata, GetQueryExecution and GetQueryResults, error bodies) must give `Err` or
//! items, never a panic, a hang or an unbounded allocation; each result cell is also read as every
//! column type. Mirrors the `athena_answers` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

use bicraft_data::connect::RemoteType;

/// The readers over one input (shared logic with the fuzz target), at most 1 000 items.
fn exercise(data: &[u8]) {
    let _ = bicraft_athena::read_catalogs(data, 1000);
    let _ = bicraft_athena::read_databases(data, 1000);
    let _ = bicraft_athena::read_tables(data, 1000);
    let _ = bicraft_athena::read_status(data);
    let _ = bicraft_athena::answer::read_started(data);
    let _ = bicraft_athena::read_error(data);
    if let Ok(r) = bicraft_athena::read_results(data, 1000) {
        for (name, ty) in &r.columns {
            let _ = bicraft_athena::types::column(name, ty);
        }
        for cell in r.rows.iter().flatten().take(1000) {
            for ty in [
                RemoteType::Logical,
                RemoteType::Int64,
                RemoteType::Double,
                RemoteType::Decimal,
                RemoteType::Date,
                RemoteType::DateTime,
                RemoteType::Text,
            ] {
                let _ = bicraft_athena::types::value(cell.as_deref(), ty);
            }
        }
    }
}

const TABLES: &[u8] = br#"{"TableMetadataList":[{"Name":"orders","TableType":"EXTERNAL_TABLE","Columns":[{"Name":"id","Type":"bigint"},{"Name":"day","Type":"date"}],"PartitionKeys":[{"Name":"dt","Type":"string"}]}],"NextToken":"2"}"#;
const RESULTS: &[u8] = br#"{"ResultSet":{"Rows":[{"Data":[{"VarCharValue":"id"},{"VarCharValue":"at"}]},{"Data":[{"VarCharValue":"-12.50"},{"VarCharValue":"2026-12-16 10:20:30.123"}]},{"Data":[{},{"VarCharValue":"NaN"}]}],"ResultSetMetadata":{"ColumnInfo":[{"Name":"id","Type":"decimal","Precision":10,"Scale":2},{"Name":"at","Type":"timestamp"}]}},"NextToken":"t"}"#;
const STATUS: &[u8] = br#"{"QueryExecution":{"QueryExecutionId":"q1","Status":{"State":"FAILED","StateChangeReason":"x","AthenaError":{"ErrorCategory":2,"ErrorType":1301,"ErrorMessage":"y"}}}}"#;
const CATALOGS: &[u8] = br#"{"DataCatalogsSummary":[{"CatalogName":"AwsDataCatalog","Type":"GLUE"}],"DatabaseList":[{"Name":"sales"}],"QueryExecutionId":"q1"}"#;
const ERROR: &[u8] =
    br#"{"__type":"com.amazonaws.athena#InvalidRequestException","Message":"line 1:8: mismatched input"}"#;

fn seeds() -> Vec<Vec<u8>> {
    vec![
        TABLES.to_vec(),
        RESULTS.to_vec(),
        STATUS.to_vec(),
        CATALOGS.to_vec(),
        ERROR.to_vec(),
    ]
}

#[test]
fn athena_answers() {
    let seeds = seeds();
    let t = bicraft_athena::read_tables(&seeds[0], 1000).unwrap();
    assert_eq!((t.items.len(), t.next.as_deref()), (1, Some("2")));
    assert_eq!(
        bicraft_athena::read_results(&seeds[1], 1000).unwrap().rows.len(),
        3
    );
    assert!(bicraft_athena::read_results(&seeds[1], 2).is_err());
    assert_eq!(bicraft_athena::read_status(&seeds[2]).unwrap().state, "FAILED");
    assert_eq!(
        bicraft_athena::read_catalogs(&seeds[3], 1000).unwrap().items,
        ["AwsDataCatalog"]
    );
    assert_eq!(
        bicraft_athena::read_error(&seeds[4]).kind,
        "InvalidRequestException"
    );
    let dict: &[&[u8]] = &[
        b"{\"TableMetadataList\":[",
        b"{\"ResultSet\":{\"Rows\":[",
        b"{\"Data\":[{\"VarCharValue\":",
        b"\"ColumnInfo\":[{\"Name\":",
        b"\"NextToken\":\"",
        b"\"State\":\"SUCCEEDED\"",
        b"\"Type\":\"array(varchar)\"",
        b"\"VarCharValue\":\"99999999999999999999\"",
        b"\"VarCharValue\":\"9999-99-99 99:99:99.9999999999999\"",
        b"\"VarCharValue\":\"1e999\"",
        b"[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[",
        b"\\u0000\\ud800",
        b"\"__type\":\"#:\"",
    ];
    smoke::run("athena_answers", &seeds, dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
