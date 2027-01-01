//! Values, texts and numbers at the ends of what a column holds: what a second reading of the encoders found (G620).

use bicraft_vertipaq::*;

fn run(n: usize, task: &(dyn Fn(usize) + Sync)) -> bool {
    (0..n).for_each(task);
    true
}

#[test]
fn a_multiple_of_ten_to_the_eighteenth_comes_back() {
    for n in [
        1_000_000_000_000_000_000i64,
        9_000_000_000_000_000_000,
        -3_000_000_000_000_000_000,
    ] {
        for (logical, cell) in [
            (LogicalType::Int64, CellValue::Int(n)),
            (LogicalType::Decimal, CellValue::Decimal(n)),
        ] {
            let made =
                encode_column(std::slice::from_ref(&cell), logical, &EncodeOptions::default()).unwrap();
            let s = &made.stats;
            let encoding = ColumnEncoding::value(s.base_id, s.magnitude, s.storage_type)
                .with_logical_type(Some(logical));
            let back = decode_column(&made.idf, &made.idfmeta, None, encoding).unwrap();
            assert_eq!(back, [cell], "{s:?}");
        }
    }
}

#[test]
fn numbers_near_the_greatest_are_told_apart_once() {
    let rows = [i64::MAX, i64::MAX - 10, i64::MAX - 12, i64::MAX - 12];
    let mut column = CodedColumn::default();
    for some in [&rows[..1], &rows[1..2], &rows[2..]] {
        column.extend_numbers(Numbers::Int(some), &[]).unwrap();
    }
    let pushed = CodedColumn::from_values(rows.iter().map(|n| CellValue::Int(*n)).collect()).unwrap();
    assert_eq!(column.codes(), pushed.codes());
}

#[test]
fn whole_numbers_that_are_one_double_have_one_id() {
    let cells = [CellValue::Int(1 << 53), CellValue::Int((1 << 53) + 1)];
    let options = EncodeOptions {
        encoding: EncodingRequest::Hash,
        ..EncodeOptions::default()
    };
    let made = encode_column(&cells, LogicalType::Double, &options).unwrap();
    let values = parse_dictionary(&made.dictionary.unwrap()).unwrap().values;
    assert_eq!(values, DictionaryValues::Real(vec![9_007_199_254_740_992.0]));
}

#[test]
fn blanks_alone_do_not_change_the_doubles_of_other_chunks() {
    const ROWS: usize = 1 << 16;
    let m = 1_809_356_236_450.0;
    let mut column = GrowingColumn::default();
    column
        .append_later(Rows::Real(vec![m; ROWS], Vec::new()), &run)
        .unwrap();
    column
        .append_later(Rows::Real(vec![1e-6; ROWS], vec![true; ROWS]), &run)
        .unwrap();
    let column = column.finish(&run).unwrap();
    assert_eq!(column.get(0), Some(&CellValue::Real(m)));
}

#[test]
fn a_text_pushed_after_a_buffer_is_itself() {
    let mut rows = TextRows::of_buffer("abXX".to_string().into(), vec![0, 2], |_| true).unwrap();
    assert!(rows.push("c"));
    assert_eq!(rows.get(1), Some(CellValue::Text("c".into())));
}

#[test]
fn a_text_that_starts_past_its_page_is_an_error_however_it_is_read() {
    let cells: Vec<CellValue> = (0..40).map(|i| CellValue::Text(format!("text {i}"))).collect();
    let options = EncodeOptions {
        string_compression: StringCompression::Always,
        ..EncodeOptions::default()
    };
    let mut file = encode_column(&cells, LogicalType::String, &options)
        .unwrap()
        .dictionary
        .unwrap();
    let at = file.len() - 8;
    file[at..at + 4].copy_from_slice(&1_000_000u32.to_le_bytes());
    let file = StoredDictionary::open(file).unwrap().unwrap();
    assert!(file.value(39).is_err());
    let (mut out, mut ends) = (Vec::new(), Vec::new());
    assert!(
        file.push_ascii_starts((0, 40), 4, &mut out, &mut ends).is_err(),
        "{ends:?}"
    );
}

#[test]
fn a_large_whole_number_is_one_key_however_it_is_stored() {
    let n = 9_100_000_000_000_000_000i64;
    let text = bicraft_vertipaq::system::TextStorage::default();
    let made =
        build_relationship_index(&[(3, CellValue::Real(n as f64))], &[CellValue::Int(n)], &text).unwrap();
    assert_eq!(made.index()[3], 0);
}

#[test]
fn a_text_cut_in_a_character_is_not_taken() {
    let page = |last: &[u8]| {
        let (mut bytes, mut ends) = (Vec::new(), Vec::new());
        for i in 0..1usize << 13 {
            bytes.extend([0xa9, 0, 0, 0].iter().map(|b| if i == 1 { *b } else { 0 }));
            bytes.extend(if i == 0 { last } else { b"b" });
            ends.push(bytes.len() as u32);
        }
        (bytes, ends)
    };
    let (bytes, ends) = page(b"a\xc3");
    let marks = page_marks(&bytes, false);
    let rows = TextRows::shared_pages((&[(&bytes, 0, &ends)], marks), 4, 1 << 13, |_| true);
    assert!(
        rows.is_none(),
        "{:?}",
        rows.map(|r| (r.get(0), r.get(1), r.get(2)))
    );
}
