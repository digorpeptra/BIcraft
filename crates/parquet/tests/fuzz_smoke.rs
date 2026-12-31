//! Stable-Rust fuzz smoke test of the Parquet reader (docs/dev/checks.md, "The smoke tests"): random bytes, and
//! files of
//! BIcraft's own writer with bytes changed or cut, never panic, what reads stays within the caps,
//! and the typed columns a load reads hold the same values.

use std::sync::Arc;

use bicraft_parquet::nested::Nested;
use bicraft_parquet::write::{Codec, Column, Encoding, File, Logical, Unit};
use bicraft_parquet::write_nested::{self, Field, Kind, Pages};
use bicraft_parquet::{Budget, Caps, ColumnValues, Few, Reader, TextValues, Value};

fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn seeds() -> Vec<Vec<u8>> {
    let n = 40;
    let cols = || {
        vec![
            Column::int64(
                "a",
                (0..n).map(|i| (i % 5 != 0).then_some(i as i64 * 3)).collect(),
            ),
            Column::text("b", (0..n).map(|i| Some(["x", "xy", "z"][i % 3])).collect()),
            Column::double("c", (0..n).map(|i| Some(i as f64)).collect()).required(),
            Column::boolean("d", (0..n).map(|i| Some(i % 2 == 0)).collect()),
            Column::int64("e", (0..n).map(|i| Some(i as i64)).collect()).logical(Logical::Timestamp {
                utc: true,
                unit: Unit::Micros,
            }),
            Column::fixed("f", 4, (0..n).map(|i| Some(vec![i as u8; 4])).collect()).logical(
                Logical::Decimal {
                    scale: 1,
                    precision: 9,
                },
            ),
        ]
    };
    let mut out = Vec::new();
    for (e, codec, v2) in [
        (Encoding::Plain, Codec::Uncompressed, false),
        (Encoding::Dictionary, Codec::Snappy, false),
        (Encoding::Delta, Codec::Lz4Raw, true),
        (Encoding::DeltaByteArray, Codec::Gzip, true),
        (Encoding::ByteStreamSplit, Codec::Zstd, false),
        (Encoding::Rle, Codec::Lz4Hadoop, false),
        (Encoding::Plain, Codec::Brotli, false),
    ] {
        let mut f = File::new().codec(codec).page_rows(16).group_rows(25);
        if v2 {
            f = f.v2();
        }
        for c in cols() {
            f = f.column(c.encoding(e));
        }
        out.push(f.to_bytes());
    }
    // enough rows for each entry that a load keeps the codes
    let few = |i: i64| (i % 7 != 0).then_some(i % 3);
    let f = File::new().codec(Codec::Snappy).page_rows(50);
    let dictionary = |c: Column| c.encoding(Encoding::Dictionary);
    out.push(
        f.column(dictionary(Column::int64("a", (0..200).map(few).collect())))
            .column(dictionary(Column::double(
                "b",
                (0..200).map(|i| few(i).map(|v| v as f64)).collect(),
            )))
            .to_bytes(),
    );
    out
}

/// A file of nested columns, plain and compressed.
fn nested() -> Vec<Vec<u8>> {
    let fields = [
        Field::group(
            "add",
            vec![Field::value("path", Kind::Text), Field::map("values")],
        ),
        Field::list("names"),
    ];
    let group = |fields: Vec<(&str, Nested)>| {
        Nested::Group(fields.into_iter().map(|(n, v)| (Arc::from(n), v)).collect())
    };
    let text = |s: String| Nested::Value(Value::Text(s));
    let rows: Vec<Nested> = (0..30)
        .map(|i| {
            let pair = |k: usize| group(vec![("key", text(format!("k{k}"))), ("value", Nested::Null)]);
            let values = group(vec![("key_value", Nested::List((0..i % 4).map(pair).collect()))]);
            let item = |k: usize| group(vec![("element", text(format!("n{k}")))]);
            let names = group(vec![("list", Nested::List((0..i % 3).map(item).collect()))]);
            let add = group(vec![("path", text(format!("p{i}"))), ("values", values)]);
            let add = if i % 5 == 0 { Nested::Null } else { add };
            group(vec![("add", add), ("names", names)])
        })
        .collect();
    let how = |snappy, v2, dictionary| Pages {
        snappy,
        v2,
        dictionary,
    };
    [how(false, false, false), how(true, true, true)]
        .map(|how| write_nested::to_bytes(&fields, &rows, how))
        .into()
}

/// The row groups of a file read by `read`, `None` when one is refused.
fn groups<T>(
    data: &[u8],
    caps: &Caps,
    mut read: impl FnMut(&mut Reader<&[u8]>, usize, usize, &mut Budget) -> bicraft_parquet::Result<T>,
) -> Option<Vec<T>> {
    let mut r = Reader::open(data, caps).ok()?;
    let mut budget = Budget::new(caps.max_value_bytes, caps.max_value_total);
    let rows = r.groups().to_vec();
    rows.iter()
        .enumerate()
        .map(|(i, n)| read(&mut r, i, *n, &mut budget).ok())
        .collect()
}

/// The columns of row group `i` of `r`, a reader of `data`, each as its values between two of the `cuts`
/// that follow one another.
fn pieces(
    r: &Reader<&[u8]>,
    data: &[u8],
    (i, cuts): (usize, &[usize]),
    coded: bool,
    budget: &mut Budget,
) -> bicraft_parquet::Result<Vec<Vec<ColumnValues>>> {
    r.check_group(i)?;
    (0..r.columns().len())
        .map(|c| {
            let column = r.open_column(&mut &data[..], i, c, budget)?;
            let ranges = cuts.windows(2).map(|w| w[0]..w[1]);
            ranges
                .map(|rows| r.read_piece(&mut &data[..], &column, rows, coded, budget))
                .collect()
        })
        .collect()
}

#[test]
fn random_inputs_never_panic() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    for len in 0..400 {
        let mut data: Vec<u8> = (0..len).map(|_| (xorshift(&mut state) >> 24) as u8).collect();
        bicraft_parquet::fuzz(&data);
        // with the magic numbers and a plausible footer length
        if len >= 12 {
            data[..4].copy_from_slice(b"PAR1");
            let n = data.len();
            data[n - 4..].copy_from_slice(b"PAR1");
            data[n - 8..n - 4].copy_from_slice(&((len as u32 - 12) / 2).to_le_bytes());
            bicraft_parquet::fuzz(&data);
        }
    }
}

#[test]
fn mutated_files_never_panic() {
    let caps = bicraft_parquet::Caps {
        max_rows: 1000,
        max_value_total: 1 << 20,
        ..Default::default()
    };
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let (mut read, mut coded, mut paged, mut narrow) = (0, 0, 0, 0);
    for good in seeds() {
        assert!(bicraft_parquet::read(&good, &caps).is_ok());
        for _ in 0..1500 {
            let mut bytes = good.clone();
            for _ in 0..1 + xorshift(&mut state) % 4 {
                let at = (xorshift(&mut state) as usize) % bytes.len();
                bytes[at] = (xorshift(&mut state) >> 40) as u8;
            }
            let cut = (xorshift(&mut state) as usize) % (bytes.len() + 1);
            for input in [&bytes[..], &bytes[..cut]] {
                if let Ok(doc) = bicraft_parquet::read(input, &caps) {
                    assert!(doc.rows <= 1000);
                    assert!(doc.columns.iter().all(|c| c.values.len() == doc.rows));
                }
                bicraft_parquet::fuzz(input);
                let values = groups(input, &caps, |r, i, n, b| r.read_group(i, n, b));
                let typed = groups(input, &caps, |r, i, n, b| r.read_group_typed(i, n, b));
                let few = |r: &mut Reader<&[u8]>, scale: Option<u32>| {
                    let few = Few {
                        scale,
                        most_scale: 4,
                        parts: &[1.0, 100.0],
                    };
                    r.keep_few(vec![Some(few); r.width()]);
                };
                let whole = |r: &mut Reader<&[u8]>, i, n, b: &mut Budget| {
                    few(r, cut.is_multiple_of(3).then_some(4));
                    r.mark_texts(|texts, _| u8::from(texts.is_empty()), cut.is_multiple_of(2));
                    pieces(r, input, (i, &[0, n]), true, b)
                };
                let codes = groups(input, &caps, whole).map(|groups| {
                    let first = |mut pieces: Vec<ColumnValues>| pieces.remove(0);
                    let columns = |g: Vec<_>| g.into_iter().map(first).collect();
                    groups.into_iter().map(columns).collect::<Vec<Vec<_>>>()
                });
                // rows cut anywhere: the same values one range after the other
                let apart = groups(input, &caps, |r, i, n, b| {
                    let mut cuts = [
                        0,
                        xorshift(&mut state) as usize % (n + 1),
                        xorshift(&mut state) as usize % (n + 1),
                        n,
                    ];
                    cuts.sort_unstable();
                    let coded = xorshift(&mut state).is_multiple_of(2);
                    if xorshift(&mut state).is_multiple_of(2) {
                        few(r, None);
                    }
                    if xorshift(&mut state).is_multiple_of(2) {
                        r.mark_texts(|texts, _| u8::from(texts.is_empty()), cut.is_multiple_of(2));
                    }
                    pieces(r, input, (i, &cuts), coded, b)
                });
                assert_eq!(values.is_some(), apart.is_some());
                for (v, pieces) in values
                    .iter()
                    .flatten()
                    .flatten()
                    .zip(apart.iter().flatten().flatten())
                {
                    let all: Vec<Value> = pieces.iter().flat_map(ColumnValues::to_values).collect();
                    assert_eq!(format!("{v:?}"), format!("{all:?}"));
                }
                assert_eq!(
                    (values.is_some(), typed.is_some()),
                    (typed.is_some(), codes.is_some())
                );
                let columns = |g: Option<Vec<Vec<ColumnValues>>>| g.into_iter().flatten().flatten();
                let values = values.into_iter().flatten().flatten();
                for ((v, t), c) in values.zip(columns(typed)).zip(columns(codes)) {
                    // compared as text: a changed byte can make a NaN
                    assert_eq!(format!("{v:?}"), format!("{:?}", t.to_values()));
                    assert_eq!(format!("{v:?}"), format!("{:?}", c.to_values()));
                    read += 1;
                    coded += usize::from(matches!(
                        c,
                        ColumnValues::Coded { .. } | ColumnValues::Text(TextValues::Few { .. })
                    ));
                    narrow += usize::from(matches!(c, ColumnValues::Few { .. }));
                    paged += usize::from(matches!(c, ColumnValues::Text(TextValues::Pages { .. })));
                }
            }
        }
    }
    assert!(
        read > 1000 && coded > 100 && paged > 100 && narrow > 100,
        "{read} columns read, {coded} coded, {narrow} in few bytes, {paged} texts as in their pages"
    );
}

/// Changed or cut files of nested columns: never a panic, and what reads keeps the row count.
#[test]
fn mutated_nested_files_never_panic() {
    let caps = Caps {
        max_rows: 1000,
        max_cells: 100_000,
        max_value_total: 1 << 20,
        ..Default::default()
    };
    let read = |bytes: &[u8]| bicraft_parquet::nested::read(bytes, &caps, &|_| true);
    let mut state = 0x0DDB_1A5E_5BAD_5EEDu64;
    let mut ok = 0;
    for good in nested() {
        assert_eq!(read(&good).map(|rows| rows.len()).ok(), Some(30));
        for _ in 0..4000 {
            let mut bytes = good.clone();
            for _ in 0..1 + xorshift(&mut state) % 4 {
                let at = (xorshift(&mut state) as usize) % bytes.len();
                bytes[at] = (xorshift(&mut state) >> 40) as u8;
            }
            let cut = (xorshift(&mut state) as usize) % (bytes.len() + 1);
            ok += usize::from(read(&bytes).is_ok_and(|rows| rows.len() <= 1000));
            assert!(read(&bytes[..cut]).is_err() || cut == bytes.len());
        }
    }
    assert!(ok > 100, "{ok} read");
}
