//! Pages and annotations other writers, or nobody honest, write: what a second reading of the reader found (G620).

use crate::thrift::{Writer, ty};
use crate::{Budget, Caps, Reader, Value as V, codec, nested, read};

/// A file of one `INT32` column chunk, `pages` being its pages' bytes.
fn one_chunk(optional: bool, codec: i32, rows: i64, pages: &[u8]) -> Vec<u8> {
    let mut out = [b"PAR1", pages].concat();
    let mut w = Writer::default();
    w.begin();
    w.i32(1, 1);
    w.list(2, ty::STRUCT, 2);
    w.begin();
    w.bin(4, b"schema");
    w.i32(5, 1);
    w.end();
    w.begin();
    w.i32(1, 1);
    w.i32(3, i32::from(optional));
    w.bin(4, b"n");
    w.end();
    w.i64(3, rows);
    w.list(4, ty::STRUCT, 1);
    w.begin();
    w.list(1, ty::STRUCT, 1);
    w.begin();
    w.field_struct(3);
    w.i32(1, 1);
    w.i32(4, codec);
    w.i64(5, rows);
    w.i64(7, pages.len() as i64);
    w.i64(9, 4);
    w.end();
    w.end();
    w.i64(3, rows);
    w.end();
    w.end();
    out.extend(&w.out);
    out.extend((w.out.len() as u32).to_le_bytes());
    out.extend(b"PAR1");
    out
}

/// A page of version 2: `(values, nulls)`, the levels' bytes, then those of the values, whose size is `size`
/// once decompressed.
fn page_v2((n, nulls): (i32, i32), reps: &[u8], defs: &[u8], body: &[u8], size: usize) -> Vec<u8> {
    let mut w = Writer::default();
    w.begin();
    w.i32(1, 3);
    w.i32(2, (reps.len() + defs.len() + size) as i32);
    w.i32(3, (reps.len() + defs.len() + body.len()) as i32);
    w.field_struct(8);
    w.i32(1, n);
    w.i32(2, nulls);
    w.i32(3, n);
    w.i32(4, 0);
    w.i32(5, defs.len() as i32);
    w.i32(6, reps.len() as i32);
    w.end();
    w.end();
    [&w.out, reps, defs, body].concat()
}

/// A page without a value says it is compressed and has no byte of values (parquet.thrift, `is_compressed`
/// true when missing): there is nothing to decompress.
#[test]
fn a_page_of_blanks_without_a_byte_of_values_is_blanks() {
    for codec in [
        codec::SNAPPY,
        codec::GZIP,
        codec::BROTLI,
        codec::ZSTD,
        codec::LZ4_HADOOP,
        codec::LZ4_RAW,
    ] {
        let f = one_chunk(true, codec, 3, &page_v2((3, 3), &[], &[3 << 1, 0], &[], 0));
        let doc = read(&f, &Caps::default());
        assert!(
            doc.as_ref()
                .is_ok_and(|d| d.columns[0].values == [V::Null, V::Null, V::Null]),
            "{}: {doc:?}",
            codec::name(codec)
        );
        assert_eq!(nested::read(&f, &Caps::default(), &|_| true).unwrap().len(), 3);
    }
}

/// Some writers give the repetition levels of a flat column, all 0: they are passed over.
#[test]
fn repetition_levels_of_a_flat_column_are_passed_over() {
    let values = [7i32.to_le_bytes(), 8i32.to_le_bytes()].concat();
    let page = page_v2((3, 1), &[3 << 1, 0], &[1 << 1 | 1, 0b101], &values, 8);
    let f = one_chunk(true, codec::UNCOMPRESSED, 3, &page);
    let doc = read(&f, &Caps::default()).unwrap();
    assert_eq!(doc.columns[0].values, [V::Int(7), V::Null, V::Int(8)]);
}

/// The first rows of a nested column cost what they are, however many a few bytes say a page has.
#[test]
fn the_first_rows_of_a_huge_nested_page_are_refused_before_its_levels_are_made() {
    const HUGE: i32 = 400_000_000;
    let run = [0x80, 0x90, 0xBC, 0xFD, 0x02, 0]; // HUGE << 1, level 0
    let f = one_chunk(
        true,
        codec::UNCOMPRESSED,
        i64::from(HUGE),
        &page_v2((HUGE, HUGE), &[], &run, &[], 0),
    );
    let mut r = nested::Reader::open(&f[..], &Caps::default(), &|_| true).unwrap();
    let got = r.read_first(0, 10);
    assert!(
        matches!(&got, Err(crate::Error::Limit(m)) if m.ends_with("cells")),
        "{got:?}"
    );
}

/// A page without rows, and without levels, before one with rows.
#[test]
fn a_page_without_rows_before_one_with_rows_is_passed_over() {
    let head = |n: i32, len: usize| {
        let mut w = Writer::default();
        w.begin();
        w.i32(1, 0);
        w.i32(2, len as i32);
        w.i32(3, len as i32);
        w.field_struct(5);
        w.i32(1, n);
        w.i32(2, 0);
        w.i32(3, 3);
        w.i32(4, 3);
        w.end();
        w.end();
        w.out
    };
    let body = [&2u32.to_le_bytes()[..], &[1 << 1, 1], &7i32.to_le_bytes()].concat();
    let pages = [head(0, 0), head(1, body.len()), body].concat();
    let f = one_chunk(true, 0, 1, &pages);
    assert_eq!(read(&f, &Caps::default()).unwrap().columns[0].values, [V::Int(7)]);
}

/// An annotation this reader does not know, or on a physical type that cannot hold it, is ignored
/// (LogicalTypes.md, *Unsupported Logical Types*).
#[test]
fn an_annotation_that_is_not_known_or_does_not_fit_is_ignored() {
    use crate::write::{Column, File, Logical};
    for l in [Logical::Other(2555), Logical::Uuid] {
        let f = File::new()
            .column(Column::int32("n", vec![Some(7)]).logical(l))
            .to_bytes();
        let doc = read(&f, &Caps::default()).unwrap();
        assert_eq!(
            (doc.columns[0].ty, &doc.columns[0].values[..]),
            (crate::ColumnType::Int32, &[V::Int(7)][..])
        );
    }
}

/// A column that says it is always null gives nulls whatever its pages hold, however it is read: the typed columns of a
/// load never look at their bytes.
#[test]
fn what_an_always_null_column_holds_is_not_read() {
    use crate::write::{Column, File, Logical};
    let text = Column::text("t", vec![Some("abcdef"); 3]).logical(Logical::Unknown);
    let mut file = File::new().column(text).to_bytes();
    // the length of its first value, past the end of the page
    let at = file.windows(6).position(|w| w == b"abcdef").unwrap();
    file[at - 4..at].copy_from_slice(&0x00ff_ffff_u32.to_le_bytes());
    let caps = Caps::default();
    let mut r = Reader::open(&file[..], &caps).unwrap();
    let budget = || Budget::new(caps.max_value_bytes, caps.max_value_total);
    let typed = r.read_group_typed(0, 3, &mut budget()).unwrap();
    assert_eq!(typed[0].to_values(), vec![V::Null; 3]);
    let values = r.read_group(0, 3, &mut budget()).unwrap();
    assert_eq!(values[0], typed[0].to_values());
}
