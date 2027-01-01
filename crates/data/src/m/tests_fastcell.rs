//! A type step over a Parquet file, whose cells `fastcell` makes, against the evaluator's own conversion of the same values:
//! every type a file has made every plain type M has, in several languages, with the values where a rounding, a range or a
//! text turns. What the step says it lost is the same too.

use bicraft_parquet::write::{Column as C, Encoding, File, Logical, Unit};

use super::*;
use crate::stamp::Trace;
use crate::tempdir::TempDir;

#[path = "../../../../testsupport/smoke.rs"]
mod smoke;
use smoke::Rng;

const TYPES: &[&str] = &[
    "Int64.Type",
    "Int32.Type",
    "Int16.Type",
    "Int8.Type",
    "Byte.Type",
    "type number",
    "Double.Type",
    "Single.Type",
    "Decimal.Type",
    "Currency.Type",
    "Percentage.Type",
    "type text",
    "type logical",
    "type date",
    "type datetime",
    "type time",
    "type duration",
    "type nullable number",
];

/// Rows of a column: some drawn, the edges, and blanks.
fn rows<T: Clone>(r: &mut Rng, edges: &[T], mut drawn: impl FnMut(&mut Rng) -> T) -> Vec<Option<T>> {
    let mut out: Vec<Option<T>> = edges.iter().cloned().map(Some).collect();
    while out.len() < 400 {
        out.push(match r.next() % 12 {
            0 => None,
            1..=4 => Some(edges[(r.next() % edges.len() as u64) as usize].clone()),
            _ => Some(drawn(r)),
        });
    }
    out
}

fn columns(r: &mut Rng) -> Vec<C> {
    let wholes = [
        0,
        1,
        -1,
        127,
        128,
        -129,
        255,
        256,
        32_768,
        45_000,
        -700_000,
        2_958_465,
        2_958_466,
        1 << 31,
        999_999_999_999_999,
        1_000_000_000_000_001,
        i64::MAX,
        i64::MIN,
    ];
    let reals = [
        0.0,
        -0.0,
        0.5,
        1.5,
        2.5,
        -0.5,
        -2.5,
        0.499_999_999_999_999_94,
        1e-7,
        12_345.678_9,
        99_999_999_999_999.5,
        1e15,
        1e300,
        f64::NAN,
        f64::INFINITY,
        127.5,
        45_000.75,
        2_958_466.0,
    ];
    let texts = [
        "",
        " ",
        "12",
        "-7",
        "1.5",
        "1,5",
        "1,234",
        "1.234",
        "12,34,5",
        "1e3",
        "50%",
        "$5",
        "x",
        "true",
        "FALSE",
        "2026-01-05",
        "2026-01-05T13:45:00",
        "01/02/2026",
        "31.12.2025",
        "13:45",
        "9999999999999999999",
        "0.5",
        "2.5",
        "(3)",
        "١٢",
        " 8 ",
    ];
    let cents = [0, 50, 150, 250, -50, -250, 12_345, i64::MAX, i64::MIN, 25_550];
    let days = [0, -1, 19_000, i32::MAX, i32::MIN, 2_932_896, -683_003, -719_163];
    let moments = [
        0,
        -1,
        86_400_000_000,
        1_700_000_000_123_456,
        253_402_300_800_000_000,
        i64::MAX,
    ];
    let whole = |r: &mut Rng| (r.next() >> (r.next() % 60)) as i64;
    let real =
        |r: &mut Rng| (r.next() % 2_000_000) as f64 / [1.0, 2.0, 10.0, 1000.0, 7.0][(r.next() % 5) as usize];
    let plain = |v: Vec<Option<i64>>| v;
    let decimal = |scale| Logical::Decimal { scale, precision: 18 };
    let text: Vec<Option<String>> = rows(r, &texts.map(String::from), |r| {
        let x = (r.next() % 3_000_000) as f64 / 1000.0 - 500.0;
        if r.next().is_multiple_of(2) {
            format!("{x}")
        } else {
            format!("{}", x as i64)
        }
    });
    let text: Vec<Option<&str>> = text.iter().map(Option::as_deref).collect();
    let stamp = |utc| Logical::Timestamp {
        utc,
        unit: Unit::Micros,
    };
    let at = rows(r, &moments, |r| (r.next() % 4_000_000_000_000_000) as i64);
    vec![
        C::int64("Whole", plain(rows(r, &wholes, whole))),
        C::double("Real", rows(r, &reals, real)),
        C::int64(
            "Cents",
            rows(r, &cents, |r| (r.next() % 4_000_000) as i64 - 2_000_000),
        )
        .logical(decimal(2)),
        C::int64("Fine", rows(r, &cents, |r| (r.next() >> 20) as i64)).logical(decimal(7)),
        C::boolean("Flag", rows(r, &[true, false], |r| r.next().is_multiple_of(2))),
        C::int32("Day", rows(r, &days, |r| (r.next() % 60_000) as i32 - 30_000)).logical(Logical::Date),
        C::int64("At", at.clone()).logical(stamp(false)),
        C::int64("Zoned", at).logical(stamp(true)),
        C::text("Text", text.clone()),
        C::text("Coded", text).encoding(Encoding::Dictionary),
    ]
}

#[test]
fn every_type_made_another_is_the_evaluators() {
    let dir = TempDir::new("fast-cells");
    let mut r = Rng::new(20_261_231);
    let columns = columns(&mut r);
    let names = [
        "Whole", "Real", "Cents", "Fine", "Flag", "Day", "At", "Zoned", "Text", "Coded",
    ];
    let file = columns
        .into_iter()
        .fold(File::new().group_rows(150), File::column);
    let path = dir.join("all.parquet");
    std::fs::write(&path, file.to_bytes()).unwrap();
    let path = path.to_string_lossy().replace('\\', "/");
    let mut straight = 0;
    for culture in ["en-US", "fr-FR", "de-DE", "ja-JP"] {
        for ty in TYPES {
            for name in names {
                let q = format!(
                    "Table.TransformColumnTypes(Table.SelectColumns(Parquet.Document(File.Contents(\"{path}\")), \
                     {{\"{name}\"}}), {{{{\"{name}\", {ty}}}}}, \"{culture}\")"
                );
                let options = || SourceOptions {
                    file_roots: vec![dir.to_path_buf()],
                    clock_local_offset_minutes: Some(90),
                    trace: Some(Trace::new()),
                    ..SourceOptions::default()
                };
                // (a double as it is to the bit, one that is no number too)
                let shown = |cells: &[CellValue]| cells.iter().map(|c| format!("{c:?}")).collect::<Vec<_>>();
                let lost = |opts: &SourceOptions| {
                    let told = opts.trace.as_ref().unwrap();
                    (
                        told.rounded_columns(),
                        told.misgrouped_columns(),
                        told.unzeroed_columns(),
                    )
                };
                let opts = options();
                let slow = load_m_counting_errors(&q, &opts)
                    .map(|(t, errors)| (shown(&t.columns()[0].values), errors[0], lost(&opts)));
                let opts = options();
                let (mut cells, mut errors) = (Vec::new(), 0);
                let mut sink = |c: crate::Chunk, erred: &[usize]| -> Result<(), Error> {
                    errors += erred[0];
                    cells.extend(shown(&c.into_columns().remove(0).values.into_cells()));
                    Ok(())
                };
                let main = parser::parse(&q, &opts.limits).unwrap();
                let mut interp = eval::Interp::new(&opts, Vec::new());
                let done = fastparquet::try_load_into(&main, &mut interp, &opts, Some(&mut sink), true);
                // (what the evaluator reports of the whole query is left to it)
                let Some(Ok(_)) = done else { continue };
                let slow = slow.unwrap();
                let fast = (cells, errors, lost(&opts));
                let at = (0..fast.0.len()).find(|i| fast.0.get(*i) != slow.0.get(*i));
                let unlike = at.map(|i| (i, &fast.0[i], slow.0.get(i)));
                assert_eq!(unlike, None, "{name} as {ty} in {culture}");
                assert_eq!(
                    (fast.0.len(), fast.1, fast.2),
                    (slow.0.len(), slow.1, slow.2),
                    "{name} as {ty} in {culture}"
                );
                straight += 1;
            }
        }
    }
    assert!(straight > 600, "{straight} pairs loaded");
}
