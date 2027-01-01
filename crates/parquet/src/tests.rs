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
        C::int32("i16", r.clone().map(|i| opt(i, i as i32 - 150)).collect()).converted(16),
        C::fixed(
            "half",
            2,
            r.map(|i| opt(i, HALVES[i % HALVES.len()].0.to_le_bytes().to_vec()))
                .collect(),
        )
        .logical(Logical::Float16),
    ]
}

/// Half-precision numbers and their values: one, the largest, the least normal, subnormal ones, an infinity.
const HALVES: [(u16, f64); 7] = [
    (0x3c00, 1.0),
    (0xfbff, -65_504.0),
    (0x0400, 6.103_515_625e-5),
    (0x3555, 0.333_251_953_125),
    (0x0001, 5.960_464_477_539_063e-8),
    (0x83ff, -6.097_555_160_522_461e-5),
    (0x7c00, f64::INFINITY),
];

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
            T::Single,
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
    assert_eq!(at("ts", 0), V::Timestamp(15_001_230));
    assert_eq!(at("tsz", 2), V::Timestamp(2 * 864_000_000_000));
    assert_eq!(at("t", 0), V::Time(36_000_000_000));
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
    assert_eq!(at("i96", 0), V::Timestamp(864_000_000_000 + 10_000_000));
    assert_eq!(at("unk", 0), V::Null);
    assert_eq!(at("i16", 0), V::Int(-150));
    for (row, (_, value)) in HALVES.iter().enumerate() {
        let want = if row % 4 == 3 { V::Null } else { V::Double(*value) };
        assert_eq!(at("half", row), want);
    }
}

/// A stream another encoder wrote (Arrow's, of a text of ours): its codes, copies and dictionary, where the
/// test writer's have none.
#[test]
fn a_brotli_stream_of_another_writer_reads() {
    const STREAM: [u8; 34] = [
        0x1b, 0x97, 0x01, 0x00, 0x24, 0x41, 0x58, 0xc2, 0xc0, 0x21, 0x07, 0xec, 0xff, 0x3c, 0x69, 0x91, 0x52,
        0xb0, 0x31, 0x36, 0xe4, 0x3b, 0x02, 0xcf, 0xa8, 0x4b, 0xe3, 0x82, 0xea, 0x02, 0x4b, 0x0f, 0xa3, 0x02,
    ];
    let text = b"a column store, a column, a store ".repeat(12);
    let read = |b: &[u8], size| {
        let page = crate::codec::decompress(crate::codec::BROTLI, b, size, Vec::new());
        page.map(std::borrow::Cow::into_owned)
    };
    assert_eq!(read(&STREAM, text.len()).unwrap(), text);
    // another size than the page says, and a stream cut short
    assert!(read(&STREAM, text.len() - 1).is_err());
    assert!(read(&STREAM, text.len() + 1).is_err());
    assert!(read(&STREAM[..20], text.len()).is_err());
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
            Codec::Brotli,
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
    // the typed decode charges the dictionary's entries and one text per row, as the `Value`
    // decode does
    assert!(matches!(typed_read(&amp, &caps), Err(Error::Limit(_))));
}

#[test]
fn columns_decoded_in_parallel_share_one_text_total() {
    // one row group big enough to decode its columns on several threads: each text column
    // alone fits the total, the two together do not
    let rows = 40_000;
    let text = "y".repeat(30);
    let f = File::new()
        .group_rows(rows)
        .column(C::int64("n", (0..rows as i64).map(Some).collect()))
        .column(C::text("a", vec![Some(text.as_str()); rows]).encoding(E::Dictionary))
        .column(C::text("b", vec![Some(text.as_str()); rows]).encoding(E::Dictionary))
        .to_bytes();
    let caps = |total| Caps {
        max_value_total: total,
        ..Caps::default()
    };
    let one = rows * text.len();
    if let Err(e) = read(&f, &caps(2 * one + one / 4)) {
        panic!("{e}");
    }
    assert!(matches!(read(&f, &caps(one + one / 2)), Err(Error::Limit(_))));
    if let Err(e) = typed_read(&f, &caps(2 * one + one / 4)) {
        panic!("{e}");
    }
    assert!(matches!(
        typed_read(&f, &caps(one + one / 2)),
        Err(Error::Limit(_))
    ));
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
    let dir = crate::tempdir::TempDir::new("parquet-src");
    let path = dir.join("f.parquet");
    std::fs::write(&path, &f).unwrap();
    let mut r = crate::Reader::open(crate::FileSource::open(&path).unwrap(), &caps).unwrap();
    assert_eq!(r.read_rows(Some(2050)).unwrap(), doc);
}

/// The rows that definition levels, 1 or 0, describe.
fn validity(levels: &[u32]) -> crate::Validity {
    let mut valid = crate::Validity::default();
    levels.iter().for_each(|l| valid.push_bits(u64::from(*l), 1));
    valid
}

/// Every row group of `f` decoded into typed buffers (`read`'s typed twin).
fn typed_read(f: &[u8], caps: &Caps) -> crate::Result<Vec<Vec<crate::ColumnValues>>> {
    let mut r = crate::Reader::open(f, caps)?;
    let groups = r.groups().to_vec();
    let mut budget = crate::Budget::new(caps.max_value_bytes, caps.max_value_total);
    let mut typed = Vec::new();
    for (i, &n) in groups.iter().enumerate() {
        typed.push(r.read_group_typed(i, n, &mut budget)?);
    }
    Ok(typed)
}

/// Columns read side by side charge a budget that others share as they charge one of their own.
#[test]
fn columns_read_at_once_charge_a_shared_budget() {
    let texts: Vec<String> = (0..30_000).map(|i| format!("text {i:06}")).collect();
    let column = |name| C::text(name, texts.iter().map(|t| Some(t.as_str())).collect());
    let f = File::new().column(column("A")).column(column("B")).to_bytes();
    let mut r = crate::Reader::open(&f[..], &Caps::default()).unwrap();
    let mut read = |total| {
        let whole = crate::Budget::shared(1 << 10, total);
        r.read_group_typed(0, texts.len(), &mut whole.share())
            .map(|_| whole.share().charge(400_000).is_ok())
    };
    // (11 bytes each, twice: 660,000)
    assert!(read(1 << 20).is_ok_and(|room| !room));
    assert!(read(1 << 21).is_ok_and(|room| room));
    assert!(read(600_000).is_err());
}

/// A file's row groups: their values as `Value`s, and as typed buffers.
type Both = (Vec<Vec<Vec<V>>>, Vec<Vec<crate::ColumnValues>>);

/// Every row group read both ways: the values as `Value`s and as typed buffers.
fn read_both(f: &[u8], caps: &Caps) -> crate::Result<Both> {
    let mut r = crate::Reader::open(f, caps)?;
    let groups = r.groups().to_vec();
    let mut budget = crate::Budget::new(caps.max_value_bytes, caps.max_value_total);
    let mut values = Vec::new();
    let mut typed = Vec::new();
    for (i, &n) in groups.iter().enumerate() {
        values.push(r.read_group(i, n, &mut budget)?);
        typed.push(r.read_group_typed(i, n, &mut budget)?);
    }
    Ok((values, typed))
}

/// The typed decode is the `Value` decode for every physical type, encoding, codec, page
/// version and null pattern: same values, same rows, and text as a dictionary with codes (a
/// dictionary-encoded column) or as offsets and bytes (a plain one).
#[test]
fn every_encoding_codec_and_page_version_decodes_to_the_same_typed_columns() {
    for e in [
        E::Plain,
        E::Dictionary,
        E::DictionaryFirst,
        E::Delta,
        E::DeltaByteArray,
        E::ByteStreamSplit,
        E::Rle,
    ] {
        let coded = matches!(e, E::Dictionary | E::DictionaryFirst);
        for codec in [
            Codec::Uncompressed,
            Codec::Snappy,
            Codec::Gzip,
            Codec::Brotli,
            Codec::Zstd,
            Codec::Lz4Raw,
            Codec::Lz4Hadoop,
        ] {
            for v2 in [false, true] {
                let f = file(e, codec, v2);
                let (values, typed) = read_both(&f, &Caps::default())
                    .unwrap_or_else(|err| panic!("{e:?} {codec:?} v2={v2}: {err}"));
                for (gi, (groups, typed_groups)) in values.iter().zip(&typed).enumerate() {
                    assert_eq!(groups.len(), typed_groups.len());
                    for (k, (want, got)) in groups.iter().zip(typed_groups).enumerate() {
                        assert_eq!(
                            got.rows(),
                            want.len(),
                            "{e:?} {codec:?} v2={v2} group {gi} column {k}: rows"
                        );
                        assert_eq!(
                            got.to_values(),
                            *want,
                            "{e:?} {codec:?} v2={v2} group {gi} column {k} ({}): values",
                            columns()[k].name
                        );
                    }
                    // the text column: a dictionary and codes when the file has a dictionary
                    // page, offsets and bytes when its pages are plain
                    match typed_groups.get(5) {
                        Some(crate::ColumnValues::Text(crate::TextValues::Dictionary { codes, .. })) => {
                            assert!(coded, "{e:?} {codec:?} v2={v2}: dictionary");
                            assert_eq!(codes.len(), groups.get(5).map_or(0, Vec::len));
                        }
                        Some(crate::ColumnValues::Text(crate::TextValues::Plain { offsets, .. })) => {
                            assert!(!coded, "{e:?} {codec:?} v2={v2}: plain");
                            assert_eq!(offsets.len(), groups.get(5).map_or(0, Vec::len) + 1);
                        }
                        other => panic!("{e:?} {codec:?} v2={v2}: text is {other:?}"),
                    }
                }
            }
        }
    }
}

/// The rows of a column cut anywhere and decoded range by range, in any order, are the column's, from a
/// chunk held whole or read again page by page; cut where the pages start, no page is read twice.
#[test]
fn ranges_of_rows_decode_to_the_rows_of_the_column() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut below = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        ((seed >> 20) % n.max(1) as u64) as usize
    };
    let mut files = Vec::new();
    for e in [
        E::Plain,
        E::Dictionary,
        E::DictionaryFirst,
        E::Delta,
        E::DeltaByteArray,
        E::ByteStreamSplit,
        E::Rle,
    ] {
        for (codec, v2) in [
            (Codec::Uncompressed, false),
            (Codec::Snappy, true),
            (Codec::Snappy, false),
        ] {
            files.push((format!("{e:?} {codec:?} v2={v2}"), file(e, codec, v2)));
        }
    }
    // few values in many rows, which a column of numbers may be given by
    let some = |i: i64| (i % 13 != 5).then_some(i * i % 11);
    let numbers = |name: &str| C::int64(name, (0..3000).map(some).collect()).encoding(E::Dictionary);
    let all = C::double("d", (0..3000).map(|i| Some((i / 7 % 9) as f64)).collect());
    let few = File::new()
        .page_rows(170)
        .column(numbers("a"))
        .column(all.encoding(E::Dictionary))
        .to_bytes();
    files.push(("few".into(), few));
    let mark: crate::Marks = |texts, spaces| {
        let of = texts.iter().filter(|b| **b != b' ');
        of.fold(u8::from(spaces) << 7, |all, b| all | 1 << (b % 7))
    };
    let (mut coded, mut paged, mut kept, mut apart, mut narrow) = (0, 0, 0, 0, 0);
    for (name, f) in &files {
        let caps = Caps::default();
        let mut r = crate::Reader::open(&f[..], &caps).unwrap();
        let (marked, several) = (below(4) > 0, below(2) > 0);
        if marked {
            r.mark_texts(mark, several);
        }
        if below(4) > 0 {
            let few = crate::Few {
                scale: (below(2) > 0).then_some(4),
                most_scale: 4,
                parts: &[1.0, 100.0],
            };
            r.keep_few(vec![Some(few); r.width()]);
        }
        for (i, rows) in r.groups().to_vec().into_iter().enumerate() {
            let mut budget = crate::Budget::new(caps.max_value_bytes, caps.max_value_total);
            let want = r.read_group(i, rows, &mut budget).unwrap();
            let open = |c| r.open_column(&mut &f[..], i, c, &mut crate::Budget::new(1 << 20, 1 << 30));
            let columns: Vec<_> = (0..r.width()).map(|c| open(c).unwrap()).collect();
            let cuts = crate::cuts(&columns.iter().collect::<Vec<_>>(), rows, 4);
            assert!(cuts.first() == Some(&0) && cuts.last() == Some(&rows) && cuts.is_sorted());
            for (c, want) in columns.iter().zip(&want) {
                let mut at = [0, below(rows + 1), below(rows + 1), rows];
                at.sort_unstable();
                // forwards too: a range may start in the page the one before it ended in
                let ranges = at.windows(2).rev().chain(at.windows(2));
                for w in ranges.chain(cuts.windows(2)) {
                    let mut budget = crate::Budget::new(1 << 20, 1 << 30);
                    let may = below(3) > 0;
                    let got = r
                        .read_piece(&mut &f[..], c, w[0]..w[1], may, &mut budget)
                        .unwrap();
                    assert_eq!(got.to_values(), want[w[0]..w[1]], "{name} rows {w:?}");
                    if let crate::ColumnValues::Text(crate::TextValues::Pages { parts, .. }) = &got {
                        let texts = want[w[0]..w[1]].iter().filter_map(|v| match v {
                            crate::Value::Text(t) => Some(mark(t.as_bytes(), t.ends_with(' '))),
                            _ => None,
                        });
                        let some: Vec<u8> = texts.collect();
                        let held = parts.iter().map(|p| p.ends.len()).sum::<usize>();
                        assert!(marked && held == some.len(), "{name} rows {w:?}");
                        assert!(several || parts.len() == 1, "{name} rows {w:?}");
                        let mut some = some.iter();
                        for p in parts {
                            // (and those of rows left out, maybe)
                            let own = some.by_ref().take(p.ends.len());
                            assert!(
                                own.fold(true, |all, m| all & (p.marks & m == *m)),
                                "{name} rows {w:?}"
                            );
                            assert!(
                                std::str::from_utf8(&p.bytes).is_ok(),
                                "{name}: bytes that are no text's"
                            );
                            // (a page that is the rows' buffer, its levels before them)
                            kept += usize::from(p.start > 0);
                        }
                        paged += 1;
                        apart += usize::from(parts.len() > 1);
                    }
                    narrow += usize::from(matches!(got, crate::ColumnValues::Few { .. }));
                    if let crate::ColumnValues::Coded { codes, .. } = &got {
                        // in the order the rows first have them
                        let mut most = 0;
                        assert!(codes.to_wide().iter().all(|code| {
                            let next = *code <= most + 1;
                            most = most.max(*code);
                            next
                        }));
                        coded += 1;
                    }
                }
            }
        }
    }
    assert!(
        coded > 5 && paged > 5 && kept > 1 && apart > 5 && narrow > 5,
        "{coded} {paged} {kept} {apart} {narrow}"
    );
}

/// Texts in pages with blanks, without, and of blanks alone, given by a dictionary, by one that is
/// full halfway, or by none: the texts written, what is not UTF-8 in them replaced.
#[test]
fn text_pages_with_and_without_blanks_decode_to_the_texts_written() {
    const ROWS: usize = 1200;
    let texts: [&[u8]; 5] = [
        b"",
        b"a",
        "\u{e9}t\u{e9}".as_bytes(),
        &[b'x', 0xff, b'y'],
        b"a longer text",
    ];
    for blanks in 0..3usize {
        // page by page: no blank, some, only blanks
        let some = |i: usize| match (blanks, i / 100 % 3) {
            (0, _) | (_, 0) => true,
            (1, _) | (_, 1) => i % 4 != 1,
            _ => false,
        };
        let text = |i: usize| [texts[i % 5], (i / 7).to_string().as_bytes()].concat();
        let values: Vec<Option<Vec<u8>>> = (0..ROWS).map(|i| some(i).then(|| text(i))).collect();
        let want: Vec<V> = values
            .iter()
            .map(|v| match v {
                Some(b) => V::Text(String::from_utf8_lossy(b).into_owned()),
                None => V::Null,
            })
            .collect();
        for e in [E::Plain, E::Dictionary, E::DictionaryFirst, E::DeltaByteArray] {
            for required in [false, true] {
                if required && blanks > 0 {
                    continue;
                }
                let column = C::bytes("t", values.clone()).logical(Logical::String).encoding(e);
                let column = if required { column.required() } else { column };
                let f = File::new().page_rows(100).column(column).to_bytes();
                let (read, typed) = read_both(&f, &Caps::default()).unwrap();
                assert_eq!(read[0][0], want, "{e:?}, blanks {blanks}");
                assert_eq!(typed[0][0].to_values(), want, "{e:?}, blanks {blanks}, typed");
            }
        }
    }
}

/// Pages of more than 64 rows, with and without blanks one after the other, of columns whose
/// dictionaries take indices of 1 to 17 bits: the values written, whatever the encoding.
#[test]
fn long_pages_decode_to_the_values_written() {
    const ROWS: usize = 70_000;
    // the second of every three pages has blanks
    let some = |i: usize| i / 1000 % 3 != 1 || !i.is_multiple_of(5);
    for distinct in [2, 5, 200, 300, 5000, ROWS] {
        let at = |i: usize| i.wrapping_mul(7919) % distinct;
        let int = |i: usize| some(i).then(|| at(i) as i64 - 3);
        let small = |i: usize| some(i).then(|| (at(i) as i32).wrapping_mul(-61_000));
        for e in [E::Plain, E::Dictionary, E::DictionaryFirst] {
            let ints = |v: Vec<Option<i32>>| C::int32("c", v).encoding(e);
            let small_values = || (0..ROWS).map(small).collect::<Vec<_>>();
            let f = File::new()
                .codec(Codec::Snappy)
                .group_rows(ROWS)
                .page_rows(1000)
                .column(C::int64("i64", (0..ROWS).map(int).collect()).encoding(e))
                .column(ints(small_values()))
                .column(ints(small_values()).logical(Logical::Integer {
                    bits: 32,
                    signed: false,
                }))
                .column(
                    C::double("d", (0..ROWS).map(|i| int(i).map(|v| v as f64 / 8.0)).collect()).encoding(e),
                )
                .column(ints((0..ROWS).map(|i| int(i).map(|v| v as i32)).collect()).logical(Logical::Date))
                .column(
                    C::int64("dec", (0..ROWS).map(int).collect())
                        .encoding(e)
                        .logical(Logical::Decimal {
                            scale: 2,
                            precision: 18,
                        }),
                )
                .to_bytes();
            let want: [&dyn Fn(usize) -> Option<V>; 6] = [
                &|i| int(i).map(V::Int),
                &|i| small(i).map(|v| V::Int(v.into())),
                &|i| small(i).map(|v| V::Int(i64::from(v as u32))),
                &|i| int(i).map(|v| V::Double(v as f64 / 8.0)),
                &|i| int(i).map(|v| V::Date(v as i32)),
                &|i| {
                    int(i).map(|v| V::Decimal {
                        unscaled: v.into(),
                        scale: 2,
                    })
                },
            ];
            let (values, typed) = read_both(&f, &Caps::default()).unwrap();
            for (c, want) in want.iter().enumerate() {
                let (typed, values) = (typed[0][c].to_values(), &values[0][c]);
                assert_eq!((typed.len(), values.len()), (ROWS, ROWS));
                for row in 0..ROWS {
                    let want = want(row).unwrap_or(V::Null);
                    let got = (&typed[row], &values[row]);
                    assert_eq!(got, (&want, &want), "{distinct} {e:?} column {c} row {row}");
                }
            }
        }
    }
}

/// A decimal wider than 128 bits is a double, given by its row: the typed decode places it at
/// the same row but the second page's, and its unscaled buffer stays aligned.
#[test]
fn a_wide_decimal_decodes_to_the_same_typed_values_in_every_page() {
    let values: Vec<Option<Vec<u8>>> = (0..40u8)
        .map(|i| {
            let mut b = vec![0xFFu8; 20];
            b[19] = i;
            Some(b)
        })
        .collect();
    let f = File::new()
        .group_rows(16)
        .page_rows(8)
        .column(C::fixed("wide", 20, values).converted_decimal(2, 38))
        .to_bytes();
    let (values, typed) = read_both(&f, &Caps::default()).unwrap();
    for (group, (want, got)) in values.iter().zip(&typed).enumerate() {
        assert_eq!(got.len(), 1);
        let got = got.first().unwrap().to_values();
        assert_eq!(got, want[0], "group {group}");
        // every row is a real double once the column is read whole
        assert!(got.iter().all(|v| matches!(v, V::Double(_))), "group {group}");
    }
}

/// A text column is charged by the typed decode as by the `Value` decode. `DELTA_BYTE_ARRAY`:
/// each value while the page is built (so a page whose values repeat a long prefix cannot build
/// more text than the budget allows) and again as the column keeps it. Under a total between
/// one and two times the column's text, both decodes refuse the file. A plain page's text is
/// charged once: one byte under it, both refuse the file.
#[test]
fn a_text_column_charges_the_typed_decode_as_the_value_decode() {
    let long = "p".repeat(200);
    let text: Vec<String> = (0..N).map(|i| format!("{long}{i}")).collect();
    let total: usize = text.iter().map(String::len).sum();
    let f = File::new()
        .group_rows(N)
        .page_rows(N)
        .column(C::text("s", text.iter().map(|s| Some(s.as_str())).collect()).encoding(E::DeltaByteArray))
        .to_bytes();
    let caps = |max_value_total| Caps {
        max_value_total,
        ..Caps::default()
    };
    assert!(read(&f, &caps(2 * total + 64)).is_ok());
    assert!(typed_read(&f, &caps(2 * total + 64)).is_ok());
    let half = total + total / 2;
    assert!(matches!(read(&f, &caps(half)), Err(Error::Limit(_))));
    assert!(matches!(typed_read(&f, &caps(half)), Err(Error::Limit(_))));
    // plain pages, with and without blanks, are charged once
    for blanks in [false, true] {
        let f = File::new()
            .group_rows(N)
            .page_rows(N / 3)
            .column(C::text(
                "s",
                text.iter()
                    .enumerate()
                    .map(|(i, s)| (!blanks || i % 5 != 0).then_some(s.as_str()))
                    .collect(),
            ))
            .to_bytes();
        let kept: usize = text
            .iter()
            .enumerate()
            .filter(|(i, _)| !blanks || i % 5 != 0)
            .map(|(_, s)| s.len())
            .sum();
        assert!(read(&f, &caps(kept)).is_ok());
        assert!(typed_read(&f, &caps(kept)).is_ok(), "blanks {blanks}");
        assert!(matches!(read(&f, &caps(kept - 1)), Err(Error::Limit(_))));
        assert!(
            matches!(typed_read(&f, &caps(kept - 1)), Err(Error::Limit(_))),
            "blanks {blanks}"
        );
    }
}

/// A dictionary-encoded page whose rows are all blank holds no values, and may hold no bit
/// width either, nor follow a dictionary page: the `Value` decode reads nothing from it, and
/// the typed decode gives the same blanks.
#[test]
fn an_all_blank_dictionary_page_without_values_decodes_to_blanks() {
    use crate::column::{Conv, Leaf, Target};
    for (phys, conv, ty) in [
        (crate::PhysType::ByteArray, Conv::Text, T::Text),
        (crate::PhysType::Int64, Conv::Int, T::Int64),
    ] {
        let leaf = Leaf {
            name: "c".into(),
            phys,
            optional: true,
            ty,
            conv,
        };
        let mut t = crate::typed::AsTyped::new(&leaf, 0, false);
        let mut budget = crate::Budget::new(1 << 20, 1 << 20);
        let page = t.page(
            &mut crate::encoding::Cur::new(&[]),
            crate::encoding::RLE_DICTIONARY,
            Some(&validity(&[0, 0, 0])),
            0,
            None,
            &mut budget,
        );
        assert!(page.is_ok(), "{conv:?}: {page:?}");
        assert_eq!(t.finish().to_values(), vec![V::Null; 3], "{conv:?}");
    }
}

/// A page's bytes, levels, encoding and count of values.
type Page = (Vec<u8>, Option<Vec<u32>>, i32, usize);

/// A column given by its codes holds the rows its values do, whatever its pages (indices, plain values
/// after them, blanks only, a last page read in part), its entries in the order the rows first use
/// them; a dictionary too large beside the rows gives values.
#[test]
fn a_column_given_by_its_codes_holds_the_same_rows() {
    use crate::column::{Conv, Leaf, Target};
    use crate::encoding::{Cur, PLAIN, Phys, PhysType, RLE_DICTIONARY};
    use crate::typed::AsTyped;
    let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let kinds = [
        (PhysType::Int64, Conv::Int, T::Int64),
        (PhysType::Int32, Conv::UInt32, T::Int64),
        (PhysType::Int32, Conv::Date, T::Date),
        (PhysType::Double, Conv::Float, T::Double),
        (PhysType::Int64, Conv::Decimal(2), T::Int64),
        (
            PhysType::Int64,
            Conv::Timestamp(crate::meta::Unit::Millis),
            T::Int64,
        ),
    ];
    let (mut coded, mut plain) = (0, 0);
    for round in 0..600 {
        let (phys, conv, ty) = kinds[round % kinds.len()];
        let leaf = Leaf {
            name: "c".into(),
            phys,
            optional: true,
            ty,
            conv,
        };
        let most = [12, 200][next(2)];
        let len = 1 + next(most);
        let value = |i: usize| (i as i64 * 7919) % 1000 - 300;
        let entries = match phys {
            PhysType::Int32 => Phys::I32((0..len).map(|i| value(i) as i32).collect()),
            PhysType::Double => Phys::F64((0..len).map(|i| value(i) as f64 / 8.0).collect()),
            _ => Phys::I64((0..len).map(value).collect()),
        };
        let rows = 64 + next(400);
        let mut pages: Vec<Page> = Vec::new();
        let mut have = 0;
        while have < rows {
            let n = 1 + next(90);
            let levels: Option<Vec<u32>> = match next(4) {
                0 => None,
                1 => Some(vec![0; n]),
                _ => Some((0..n).map(|_| next(3).min(1) as u32).collect()),
            };
            let nn = levels
                .as_ref()
                .map_or(n, |l| l.iter().filter(|x| **x == 1).count());
            let w = 8;
            let page = if next(12) == 0 {
                let values = (0..nn).map(|_| value(next(40)));
                let bytes = match phys {
                    PhysType::Int32 => values.flat_map(|v| (v as i32).to_le_bytes()).collect(),
                    PhysType::Double => values.flat_map(|v| (v as f64).to_le_bytes()).collect(),
                    _ => values.flat_map(i64::to_le_bytes).collect(),
                };
                (bytes, levels, PLAIN, nn)
            } else {
                let indices: Vec<u32> = (0..nn).map(|_| next(len) as u32).collect();
                let mut bytes = vec![w];
                bytes.extend(crate::write::hybrid_packed(&indices, w.into()));
                (bytes, levels, RLE_DICTIONARY, nn)
            };
            pages.push(page);
            have += n;
        }
        let decode = |coded: bool| {
            let mut budget = crate::Budget::new(1 << 20, 1 << 20);
            let mut t = AsTyped::new(&leaf, rows, coded);
            let dict = t.dictionary(entries.clone(), &leaf, &mut budget).unwrap();
            for (bytes, levels, encoding, nn) in &pages {
                let mut cur = Cur::new(bytes);
                t.page(
                    &mut cur,
                    *encoding,
                    levels.as_deref().map(validity).as_ref(),
                    *nn,
                    Some(&dict),
                    &mut budget,
                )
                .unwrap();
            }
            assert_eq!(t.len(), have);
            t.truncate(rows);
            t.finish()
        };
        let (want, got) = (decode(false), decode(true));
        assert_eq!(want.rows(), rows);
        assert_eq!(
            (got.rows(), got.nulls()),
            (want.rows(), want.nulls()),
            "round {round}"
        );
        assert_eq!(got.to_values(), want.to_values(), "round {round}");
        if let crate::ColumnValues::Coded { entries, codes } = &got {
            let mut most = 0;
            for code in codes.to_wide() {
                assert!(code <= most + 1, "round {round}");
                most = most.max(code);
            }
            assert!(entries.rows() >= most as usize && entries.nulls() == 0);
            assert!(len * crate::typed::ROWS_PER_ENTRY <= rows);
            coded += 1;
        } else {
            plain += 1;
        }
        assert_eq!(got.decode(), want, "round {round}");
    }
    assert!(coded > 100 && plain > 100, "{coded} coded, {plain} not");
}

/// A damaged length that runs past the page is a truncated page for both decodes, however long it
/// says the value is; a value that is there but over the cap is the cap's error for both.
#[test]
fn a_damaged_text_length_is_the_same_error_in_both_decodes() {
    let texts = vec![Some("a text to damage"), Some("another")];
    let sound = File::new().column(C::text("s", texts).required()).to_bytes();
    let at = sound
        .windows(4)
        .position(|w| w == b"a te")
        .and_then(|p| p.checked_sub(4))
        .unwrap();
    let said = |f: &[u8], caps: &Caps| {
        let mut r = crate::Reader::open(f, caps).unwrap();
        let mut budget = crate::Budget::new(caps.max_value_bytes, caps.max_value_total);
        let value = r.read_group(0, 2, &mut budget).unwrap_err().to_string();
        let typed = r.read_group_typed(0, 2, &mut budget).unwrap_err().to_string();
        (value, typed)
    };
    let mut damaged = sound.clone();
    damaged[at + 3] = 0x7f;
    let (value, typed) = said(&damaged, &Caps::default());
    assert!(value.contains("truncated"), "{value}");
    assert_eq!(value, typed);
    let few = Caps {
        max_value_bytes: 8,
        ..Caps::default()
    };
    let (value, typed) = said(&sound, &few);
    assert!(value.contains("longer than 8 bytes"), "{value}");
    assert_eq!(value, typed);
}
