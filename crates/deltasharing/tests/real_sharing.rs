//! Checks against a real sharing server (`deltaio/delta-sharing-server`, Apache-2.0), only when
//! `BICRAFT_DELTA_SHARING_TEST_SERVER` (its URL, prefix included) and `BICRAFT_DELTA_SHARING_TOKEN`
//! are set (`oracles/real-servers/delta-sharing.sh`, docs/formats/delta-sharing.md). The shared
//! table, `sales.eu.orders`, is made of the values below: with `BICRAFT_DELTA_SHARING_WRITE_TABLE`
//! the same test writes its folder there instead, for the script to put in the server's storage.

use std::sync::Arc;

use bicraft_data::connect::{Arg, Connector, RemoteQuery, RemoteRows, RemoteValue, Source};
use bicraft_deltasharing::{DeltaSharingConnector, FUNCTION, Settings, TOKEN_ENV, Token};
use bicraft_parquet::write;
use serde_json::{Value, json};

const FILES: i64 = 3;
const ROWS: i64 = 400;

fn name(id: i64) -> Option<String> {
    (id % 7 != 0).then(|| format!("Zoë & co {id}"))
}

fn region(file: i64) -> Option<&'static str> {
    [Some("North"), Some("Île-de-France"), None][file as usize % 3]
}

/// The table's folder: three Parquet files of two partitions and a null one, and its log.
fn write_table(to: &std::path::Path) {
    std::fs::create_dir_all(to.join("_delta_log")).unwrap();
    let field = |n: &str, t: &str| json!({"name": n, "type": t, "nullable": true, "metadata": {}});
    let schema = json!({"type": "struct", "fields": [field("id", "long"), field("name", "string"),
        field("amount", "double"), field("paid", "boolean"), field("region", "string"), field("late", "integer")]});
    let mut log: Vec<Value> = vec![
        json!({"protocol": {"minReaderVersion": 1, "minWriterVersion": 2}}),
        json!({"metaData": {"id": "bicraft-orders", "format": {"provider": "parquet", "options": {}},
            "schemaString": schema.to_string(), "partitionColumns": ["region"], "configuration": {},
            "createdTime": 1_767_225_600_000_i64}}),
    ];
    for f in 0..FILES {
        let ids: Vec<i64> = (f * ROWS..(f + 1) * ROWS).collect();
        let names: Vec<Option<String>> = ids.iter().map(|i| name(*i)).collect();
        let bytes = write::File::new()
            .column(write::Column::int64("id", ids.iter().map(|i| Some(*i)).collect()))
            .column(write::Column::text(
                "name",
                names.iter().map(|n| n.as_deref()).collect(),
            ))
            .column(write::Column::double(
                "amount",
                ids.iter().map(|i| Some(*i as f64 / 8.0)).collect(),
            ))
            .column(write::Column::boolean(
                "paid",
                ids.iter().map(|i| Some(i % 2 == 0)).collect(),
            ))
            .to_bytes();
        let path = format!("part-{f}.parquet");
        std::fs::write(to.join(&path), &bytes).unwrap();
        log.push(
            json!({"add": {"path": path, "partitionValues": {"region": region(f)}, "size": bytes.len(),
            "modificationTime": 1_767_225_600_000_i64, "dataChange": true}}),
        );
    }
    let lines: Vec<String> = log.iter().map(Value::to_string).collect();
    std::fs::write(
        to.join("_delta_log/00000000000000000000.json"),
        lines.join("\n") + "\n",
    )
    .unwrap();
}

fn fetch(source: &mut dyn Source, limit: Option<u64>) -> RemoteRows {
    let q = RemoteQuery {
        table: ["sales", "eu", "orders"].map(String::from).to_vec(),
        limit,
        ..RemoteQuery::default()
    };
    source.fetch(&q, 1_000_000).unwrap()
}

#[test]
fn a_table_of_a_real_sharing_server_is_read_whole() {
    let var = |n: &str| std::env::var(n).ok();
    if let Some(to) = var("BICRAFT_DELTA_SHARING_WRITE_TABLE") {
        return write_table(std::path::Path::new(&to));
    }
    let (Some(url), Some(token)) = (var("BICRAFT_DELTA_SHARING_TEST_SERVER"), var(TOKEN_ENV)) else {
        eprintln!("note: BICRAFT_DELTA_SHARING_TEST_SERVER or _TOKEN is unset; skipped");
        return;
    };
    let c = DeltaSharingConnector::new(
        Arc::new(move |_: &str| Token::new(&token).ok_or_else(|| "no token".to_string())),
        Settings::from_env().unwrap(),
    );
    let mut source = c.open(FUNCTION, &[Arg::Text(url)]).unwrap();
    let names = |s: &mut dyn Source, p: &[&str]| -> Vec<String> {
        let path: Vec<String> = p.iter().map(|s| s.to_string()).collect();
        s.list(&path).unwrap().into_iter().map(|e| e.name).collect()
    };
    assert_eq!(names(&mut *source, &[]), ["sales"]);
    assert_eq!(names(&mut *source, &["sales"]), ["eu"]);
    assert_eq!(names(&mut *source, &["sales", "eu"]), ["orders"]);
    let read = fetch(&mut *source, None);
    eprintln!("{:?}\n{:?}", read.columns, read.rows[1]);
    let columns: Vec<&str> = read.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(columns, ["id", "name", "amount", "paid", "region", "late"]);
    let text = |t: Option<String>| t.map_or(RemoteValue::Null, RemoteValue::Text);
    let wanted: Vec<String> = (0..FILES * ROWS)
        .map(|i| {
            let row = [
                RemoteValue::Int(i),
                text(name(i)),
                RemoteValue::Double(i as f64 / 8.0),
                RemoteValue::Logical(i % 2 == 0),
                text(region(i / ROWS).map(String::from)),
                // added to the table after its files
                RemoteValue::Null,
            ];
            format!("{row:?}")
        })
        .collect();
    let mut rows: Vec<&Vec<RemoteValue>> = read.rows.iter().collect();
    rows.sort_by_key(|r| match r[0] {
        RemoteValue::Int(i) => i,
        _ => -1,
    });
    let rows: Vec<String> = rows.iter().map(|r| format!("{r:?}")).collect();
    assert_eq!(rows, wanted);
    assert_eq!(fetch(&mut *source, Some(10)).rows.len(), 10);
}
