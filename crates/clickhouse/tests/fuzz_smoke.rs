//! Fuzz smoke test: mutated ClickHouse answers (`JSONCompactEachRowWithNamesAndTypes` rows and
//! error texts in the middle of them) must give `Err` or rows, never a panic, a hang or an
//! unbounded allocation. Mirrors the `clickhouse_answers` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

/// The reader over one input (shared logic with the fuzz target), at most 10 000 rows.
fn exercise(data: &[u8]) {
    let _ = bicraft_clickhouse::read_answer(data, 10_000);
}

/// An answer with a column of every type the reader maps.
const ANSWER: &[u8] = br#"["s","lc","fs","e","b","i8","u8","u16","u32","u64","i128","f32","f64","d","dt","d32","ts","ts64","t","n","a","m","uuid"]
["String","LowCardinality(Nullable(String))","FixedString(3)","Enum8('a' = 1, 'b' = 2)","Bool","Int8","UInt8","UInt16","UInt32","UInt64","Int128","Float32","Nullable(Float64)","Decimal(38, 10)","Date","Date32","DateTime('Europe/Paris')","DateTime64(9)","Time","Nullable(Nothing)","Array(Nullable(Int32))","Map(String, UInt8)","UUID"]
["a","b","ab\u0000","a",true,-128,255,65535,"4294967295","18446744073709551615","-170141183460469231731687303715884105728",1.5,"-inf","-123.4567890123","2149-06-06","1900-01-01","2106-02-07 06:28:15","1970-01-01 00:00:00.123456789","23:59:59",null,[1,null],{"k":1},"61f0c404-5cb3-11e7-907b-a6006ad3dba0"]
["",null,"\u0000\u0000\u0000","b",false,0,0,0,"0","0","0",0,"nan","0","1970-01-01","2299-12-31","1970-01-01 00:00:00","2000-02-29 12:00:00.5","00:00:00",null,[],{},"00000000-0000-0000-0000-000000000000"]
"#;
const BROKEN: &[u8] = b"[\"x\"]\n[\"UInt8\"]\n[1]\n__exception__\nCode: 395. DB::Exception: boom. (FUNCTION_THROW_IF_VALUE_IS_NON_ZERO)\n";

fn seeds() -> Vec<Vec<u8>> {
    vec![
        ANSWER.to_vec(),
        BROKEN.to_vec(),
        b"[]\n[]\n[]\n\n".to_vec(),
        b"[\"a\",\"b\"]\n[\"Nullable(Nullable(Nullable(Nullable(Nullable(String)))))\",\"Decimal256(76)\"]\n[\"x\",\"-1e5\"]\n".to_vec(),
    ]
}

#[test]
fn clickhouse_answers() {
    let seeds = seeds();
    let rows = bicraft_clickhouse::read_answer(&seeds[0], 10_000).unwrap();
    assert_eq!(rows.columns.len(), 23);
    assert_eq!(rows.rows.len(), 2);
    let dict: &[&[u8]] = &[
        b"Nullable(",
        b"LowCardinality(",
        b"DateTime64(3, 'UTC')",
        b"Decimal(",
        b"\"UInt64\"",
        b"\"18446744073709551616\"",
        b"\"9999-99-99 99:99:99.9999999999\"",
        b"Code: 516. DB::Exception: ",
        b"__exception__",
        b"\n",
    ];
    let mut dict = dict.to_vec();
    dict.extend_from_slice(smoke::JSON_DICT);
    smoke::run("clickhouse_answers", &seeds, &dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
