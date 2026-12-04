//! Whole files written by [`crate::write`] and read back: every type, encoding, codec and page
//! version gives the same document; nested and repeated columns and over-cap files are refused.

use crate::write::{Codec, Column as C, Encoding as E, File, Logical, Unit};
use crate::{Caps, ColumnType as T, Error, Value as V, read};

const N: usize = 300;

fn opt<X>(i: usize, x: X) -> Option<X> {
    (i % 7 != 3).then_some(x)
}

fn columns() -> Vec<C> {
    let r = 0..N;
    vec![
        C::boolean("b", r.clone().map(|i| opt(i, i % 3 == 0)).collect()),
        C::int32("i32", r.clone().map(|i| opt(i, i as i32 * 17 - 900)).collect()),
        C::int64("i64", r.clone().map(|i| Some((i as i64) << 33)).collect()).required(),
        C::float("f", r.clone().map(|i| opt(i, i as f32 / 4.0)).collect()),
        C::double("d", r.clone().map(|i| opt(i, -(i as f64) * 1.5)).collect()),
        C::text(
            "s",
            r.clone()
                .map(|i| opt(i, ["alpha", "alpine", "beta", "é"][i % 4]))
                .collect(),
        ),
        C::int64("dec", r.clone().map(|i| opt(i, 12_345 + i as i64)).collect()).logical(Logical::Decimal {
            scale: 2,
            precision: 18,
        }),
        C::fixed(
            "decb",
            16,
            r.clone()
                .map(|i| opt(i, (-(i as i128) - 5).to_be_bytes().to_vec()))
                .collect(),
        )
        .converted_decimal(3, 38),
        C::int32("date", r.clone().map(|i| opt(i, 19_000 + i as i32)).collect()).logical(Logical::Date),
        C::int64(
            "ts",
            r.clone().map(|i| opt(i, 1_500_123 + i as i64 * 1000)).collect(),
        )
        .logical(Logical::Timestamp {
            utc: false,
            unit: Unit::Micros,
        }),
        C::int64("tsz", r.clone().map(|i| opt(i, 86_400_000 * i as i64)).collect()).logical(
            Logical::Timestamp {
                utc: true,
                unit: Unit::Millis,
            },
        ),
        C::int64(
            "t",
            r.clone().map(|i| opt(i, 3_600_000_000_000 + i as i64)).collect(),
        )
        .logical(Logical::Time {
            utc: false,
            unit: Unit::Nanos,
        }),
        C::int32("u8", r.clone().map(|i| opt(i, 200 + (i % 50) as i32)).collect()).logical(
            Logical::Integer {
                bits: 8,
                signed: false,
            },
        ),
        C::int64("u64", r.clone().map(|i| opt(i, -1 - i as i64)).collect()).logical(Logical::Integer {
            bits: 64,
            signed: false,
        }),
        C::fixed(
            "uuid",
            16,
            r.clone()
                .map(|i| opt(i, (0..16u8).map(|b| b.wrapping_add(i as u8)).collect()))
                .collect(),
        )
        .logical(Logical::Uuid),
        C::bytes("bin", r.clone().map(|i| opt(i, vec![i as u8; i % 5])).collect()),
        C::int96(
            "i96",
            r.clone()
                .map(|i| {
                    let mut b = [0u8; 12];
                    b[..8].copy_from_slice(&1_000_000_000i64.to_le_bytes());
                    b[8..].copy_from_slice(&(2_440_589 + i as u32).to_le_bytes());
                    opt(i, b)
                })
                .collect(),
        ),
        C::int32("unk", r.clone().map(|_| None).collect()).logical(Logical::Unknown),
        C::int32("i16", r.map(|i| opt(i, i as i32 - 150)).collect()).converted(16),
    ]
}

fn file(e: E, codec: Codec, v2: bool) -> Vec<u8> {
    let mut f = File::new().codec(codec).group_rows(128).page_rows(50);
    if v2 {
        f = f.v2();
    }
    for c in columns() {
        f = f.column(c.encoding(e));
    }
    f.to_bytes()
}

#[test]
fn types_follow_the_mapping_and_values_convert() {
    let doc = read(&file(E::Plain, Codec::Uncompressed, false), &Caps::default()).unwrap();
    assert_eq!(doc.rows, N);
    let ty: Vec<T> = doc.columns.iter().map(|c| c.ty).collect();
    assert_eq!(
        ty,
        [
            T::Logical,
            T::Int32,
            T::Int64,
            T::Single,
            T::Double,
            T::Text,
            T::Decimal,
            T::Decimal,
            T::Date,
            T::DateTime,
            T::DateTimeZone,
            T::Time,
            T::Byte,
            T::Decimal,
            T::Text,
            T::Binary,
            T::DateTime,
            T::Null,
            T::Int16,
        ]
    );
    let at = |c: &str, r: usize| doc.columns.iter().find(|x| x.name == c).unwrap().values[r].clone();
    assert_eq!(at("b", 0), V::Bool(true));
    assert_eq!(at("b", 3), V::Null);
    assert_eq!(at("i32", 1), V::Int(17 - 900));
    assert_eq!(at("i64", 3), V::Int(3 << 33));
    assert_eq!(at("f", 2), V::Double(0.5));
    assert_eq!(at("s", 2), V::Text("beta".into()));
    assert_eq!(at("s", 5), V::Text("alpine".into()));
    assert_eq!(
        at("dec", 1),
        V::Decimal {
            unscaled: 12_346,
            scale: 2
        }
    );
    assert_eq!(
        at("decb", 1),
        V::Decimal {
            unscaled: -6,
            scale: 3
        }
    );
    assert_eq!(at("date", 0), V::Date(19_000));
    assert_eq!(at("ts", 0), V::Timestamp(1500));
    assert_eq!(at("tsz", 2), V::Timestamp(2 * 86_400_000));
    assert_eq!(at("t", 0), V::Time(3_600_000));
    assert_eq!(at("u8", 0), V::Int(200));
    assert_eq!(
        at("u64", 0),
        V::Decimal {
            unscaled: i128::from(u64::MAX),
            scale: 0
        }
    );
    assert_eq!(
        at("uuid", 0),
        V::Text("00010203-0405-0607-0809-0a0b0c0d0e0f".into())
    );
    assert_eq!(at("bin", 4), V::Bytes(vec![4; 4]));
    assert_eq!(at("i96", 0), V::Timestamp(86_400_000 + 1000));
    assert_eq!(at("unk", 0), V::Null);
    assert_eq!(at("i16", 0), V::Int(-150));
}

#[test]
fn every_encoding_codec_and_page_version_reads_the_same() {
    let base = read(&file(E::Plain, Codec::Uncompressed, false), &Caps::default()).unwrap();
    for e in [
        E::Plain,
        E::Dictionary,
        E::Delta,
        E::DeltaByteArray,
        E::ByteStreamSplit,
        E::Rle,
    ] {
        for codec in [
            Codec::Uncompressed,
            Codec::Snappy,
            Codec::Gzip,
            Codec::Zstd,
            Codec::Lz4Raw,
            Codec::Lz4Hadoop,
        ] {
            for v2 in [false, true] {
                let got = read(&file(e, codec, v2), &Caps::default())
                    .unwrap_or_else(|err| panic!("{e:?} {codec:?} v2={v2}: {err}"));
                for (g, b) in got.columns.iter().zip(&base.columns) {
                    let diff = g.values.iter().zip(&b.values).position(|(x, y)| x != y);
                    assert!(
                        g.ty == b.ty && diff.is_none(),
                        "{e:?} {codec:?} v2={v2} column {} row {diff:?}: {:?}",
                        b.name,
                        diff.map(|r| (&g.values[r], &b.values[r]))
                    );
                }
                assert_eq!(got, base, "{e:?} {codec:?} v2={v2}");
            }
        }
    }
}

#[test]
fn nested_and_repeated_columns_are_refused_by_name() {
    let f = File::new()
        .column(C::int32("a", vec![Some(1)]))
        .nested_group("address")
        .to_bytes();
    let e = read(&f, &Caps::default()).unwrap_err();
    assert!(
        matches!(&e, Error::Unsupported(m) if m.contains("'address'")),
        "{e}"
    );
    let f = File::new()
        .column(C::int32("tags", vec![Some(1)]).repeated())
        .to_bytes();
    let e = read(&f, &Caps::default()).unwrap_err();
    assert!(matches!(&e, Error::Unsupported(m) if m.contains("'tags'")), "{e}");
}

#[test]
fn caps_are_enforced() {
    let f = file(E::Plain, Codec::Uncompressed, false);
    let small = |caps: Caps| matches!(read(&f, &caps), Err(Error::Limit(_)));
    assert!(small(Caps {
        max_rows: N - 1,
        ..Caps::default()
    }));
    assert!(small(Caps {
        max_columns: 3,
        ..Caps::default()
    }));
    assert!(small(Caps {
        max_cells: 1000,
        ..Caps::default()
    }));
    assert!(small(Caps {
        max_value_bytes: 2,
        ..Caps::default()
    }));
    assert!(small(Caps {
        max_metadata_bytes: 100,
        ..Caps::default()
    }));
    assert!(small(Caps {
        max_page_bytes: 100,
        ..Caps::default()
    }));
    // one long text repeated through a dictionary is charged once per row
    let long = "x".repeat(1000);
    let amp = File::new()
        .column(C::text("t", vec![Some(long.as_str()); 5000]).encoding(E::Dictionary))
        .to_bytes();
    assert!(amp.len() < 20_000);
    let caps = Caps {
        max_value_total: 1 << 20,
        ..Caps::default()
    };
    assert!(matches!(read(&amp, &caps), Err(Error::Limit(_))));
}

#[test]
fn damaged_files_are_errors() {
    let f = file(E::Dictionary, Codec::Snappy, false);
    for cut in [0, 4, 11, f.len() / 2, f.len() - 1] {
        assert!(read(&f[..cut], &Caps::default()).is_err(), "cut at {cut}");
    }
    let mut enc = f.clone();
    let n = enc.len();
    enc[n - 4..].copy_from_slice(b"PARE");
    assert!(matches!(read(&enc, &Caps::default()), Err(Error::Unsupported(_))));
    // a page byte changed: an error or other values, never a panic
    for at in (4..f.len() - 8).step_by(97) {
        let mut g = f.clone();
        g[at] ^= 0x5a;
        let _ = read(&g, &Caps::default());
    }
}

#[test]
fn empty_file_has_columns_and_no_rows() {
    let f = File::new().column(C::int64("a", Vec::new())).to_bytes();
    let doc = read(&f, &Caps::default()).unwrap();
    assert_eq!(doc.rows, 0);
    assert_eq!(doc.columns.len(), 1);
}

#[test]
fn first_rows_read_only_the_groups_they_need() {
    let ids: Vec<Option<i64>> = (0..10_000).map(Some).collect();
    let f = File::new()
        .group_rows(1000)
        .page_rows(100)
        .column(C::int64("id", ids))
        .to_bytes();
    // the whole file is over the row cap; its first rows are not
    let caps = Caps {
        max_rows: 2500,
        ..Caps::default()
    };
    assert!(matches!(read(&f, &caps), Err(Error::Limit(_))));
    let mut r = crate::Reader::open(&f[..], &caps).unwrap();
    assert_eq!(r.rows(), 10_000);
    assert_eq!(r.groups().len(), 10);
    let doc = r.read_rows(Some(2050)).unwrap();
    assert_eq!(doc.rows, 2050);
    assert_eq!(doc.columns[0].values.len(), 2050);
    assert_eq!(doc.columns[0].values[2049], crate::Value::Int(2049));
    // a file on disk reads the same
    let dir = std::env::temp_dir().join(format!("bicraft-parquet-src-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("f.parquet");
    std::fs::write(&path, &f).unwrap();
    let mut r = crate::Reader::open(crate::FileSource::open(&path).unwrap(), &caps).unwrap();
    assert_eq!(r.read_rows(Some(2050)).unwrap(), doc);
    let _ = std::fs::remove_dir_all(&dir);
}
