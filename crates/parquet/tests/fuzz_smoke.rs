//! Stable-Rust fuzz smoke test of the Parquet reader (docs/dev/checks.md, "The smoke tests"): random bytes, and
//! files of
//! BIcraft's own writer with bytes changed or cut, never panic, what reads stays within the caps,
//! and the typed columns a load reads hold the same values.

use std::cell::Cell;
use std::sync::Arc;

use bicraft_parquet::nested::Nested;
use bicraft_parquet::write::{Codec, Column, Encoding, File, Logical, Unit};
use bicraft_parquet::write_nested::{self, Field, Kind, Pages};
use bicraft_parquet::{Budget, Caps, ColumnValues, Few, Reader, TextValues, Value};

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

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
    let bytes = |rng: &mut smoke::Rng| {
        let mut data = smoke::random(rng, 400);
        let n = data.len();
        // with the magic numbers and a plausible footer length
        if n >= 12 && rng.below(2) == 0 {
            data[..4].copy_from_slice(b"PAR1");
            data[n - 4..].copy_from_slice(b"PAR1");
            data[n - 8..n - 4].copy_from_slice(&((n as u32 - 12) / 2).to_le_bytes());
        }
        data
    };
    smoke::run_made("parquet_random", &[Vec::new()], 800, bytes, bicraft_parquet::fuzz);
}

#[test]
fn mutated_files_never_panic() {
    let caps = bicraft_parquet::Caps {
        max_rows: 1000,
        max_value_total: 1 << 20,
        ..Default::default()
    };
    let seeds = seeds();
    assert!(
        seeds
            .iter()
            .all(|good| bicraft_parquet::read(good, &caps).is_ok())
    );
    let [read, coded, paged, narrow] = [const { Cell::new(0usize) }; 4];
    let bump = |count: &Cell<usize>, seen: bool| count.set(count.get() + usize::from(seen));
    let change = |rng: &mut smoke::Rng| smoke::bytes_set(rng, &seeds, 4);
    let made = smoke::run_made("parquet_read", &seeds, 24_000, change, |input| {
        let mut rng = smoke::Rng::of(input);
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
            few(r, input.len().is_multiple_of(3).then_some(4));
            r.mark_texts(
                |texts, _| u8::from(texts.is_empty()),
                input.len().is_multiple_of(2),
            );
            pieces(r, input, (i, &[0, n]), true, b)
        };
        let codes = groups(input, &caps, whole).map(|groups| {
            let first = |mut pieces: Vec<ColumnValues>| pieces.remove(0);
            let columns = |g: Vec<_>| g.into_iter().map(first).collect();
            groups.into_iter().map(columns).collect::<Vec<Vec<_>>>()
        });
        // rows cut anywhere: the same values one range after the other
        let apart = groups(input, &caps, |r, i, n, b| {
            let mut cuts = [0, rng.below(n + 1), rng.below(n + 1), n];
            cuts.sort_unstable();
            let coded = rng.below(2) == 0;
            if rng.below(2) == 0 {
                few(r, None);
            }
            if rng.below(2) == 0 {
                r.mark_texts(
                    |texts, _| u8::from(texts.is_empty()),
                    input.len().is_multiple_of(2),
                );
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
            bump(&read, true);
            bump(
                &coded,
                matches!(
                    c,
                    ColumnValues::Coded { .. } | ColumnValues::Text(TextValues::Few { .. })
                ),
            );
            bump(&narrow, matches!(c, ColumnValues::Few { .. }));
            bump(&paged, matches!(c, ColumnValues::Text(TextValues::Pages { .. })));
        }
    });
    let [read, coded, paged, narrow] = [read, coded, paged, narrow].map(Cell::into_inner);
    // (one input replayed, or the seeds alone, reads few)
    assert!(
        made < 24_000 || read > 1000 && coded > 100 && paged > 100 && narrow > 100,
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
    let seeds = nested();
    for good in &seeds {
        assert_eq!(read(good).map(|rows| rows.len()).ok(), Some(30));
    }
    let ok = Cell::new(0usize);
    let change = |rng: &mut smoke::Rng| smoke::bytes_set(rng, &seeds, 4);
    let made = smoke::run_made("parquet_nested", &seeds, 16_000, change, |input| {
        ok.set(ok.get() + usize::from(read(input).is_ok_and(|rows| rows.len() <= 1000)));
        // the footer comes last: a file cut anywhere does not read
        let cut = smoke::Rng::of(input).below(input.len());
        assert!(read(&input[..cut]).is_err());
    });
    let ok = ok.into_inner();
    assert!(made < 16_000 || ok > 100, "{ok} read");
}
