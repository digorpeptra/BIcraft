//! Text files as ten countries write them (`textforms.rs`, `codepage.rs`, the type step of
//! `navigate.rs`): the types detected, the values loaded, and what is remarked when the same texts
//! read otherwise in another culture. All files are made here.

use super::entered::m_literal;
use super::navigate::{CHECKED_ROWS, Listed, NavKind, NavOptions, list, navigate};
use crate::csv::{CsvOptions, read_csv, read_csv_of, read_csv_remarked};
use crate::tempdir::TempDir;
use crate::value::ole_date;
use crate::{CellValue, Culture, DataType, Doubt, DoubtKind, SourceOptions, TableData};

fn opts(root: &std::path::Path, culture: &str) -> SourceOptions {
    SourceOptions {
        file_roots: vec![root.to_path_buf()],
        culture: Some(culture.into()),
        ..SourceOptions::default()
    }
}

/// `bytes` as a file listed by a model of culture `model`; `told`: the culture given for the file.
fn listed(bytes: &[u8], model: &str, told: Option<&str>) -> (Listed, TableData) {
    let dir = TempDir::new("countries");
    let path = dir.join("f.csv");
    std::fs::write(&path, bytes).unwrap();
    let o = opts(dir.path(), model);
    let nav = NavOptions {
        culture: told.map(str::to_string),
        ..NavOptions::default()
    };
    let l = list(NavKind::Csv, path.to_str().unwrap(), &o, &nav).unwrap();
    let data = super::load_m_with(&l.items[0].m, &o).unwrap();
    (l, data)
}

fn texts(t: &TableData, name: &str) -> Vec<String> {
    let c = t.columns().iter().find(|c| c.name == name).expect("a column");
    let text = |v: &CellValue| match v {
        CellValue::Text(t) => t.clone(),
        v => panic!("{v:?} is no text"),
    };
    c.values.iter().map(text).collect()
}

/// The numbers of a column; a date/time as days.
fn numbers(t: &TableData, name: &str) -> Vec<f64> {
    let c = t.column(name).unwrap_or_else(|| panic!("no column {name}"));
    c.values
        .iter()
        .map(|v| match v {
            CellValue::Real(x) | CellValue::DateTime(x) => *x,
            CellValue::Int(n) => *n as f64,
            CellValue::Decimal(n) => *n as f64 / 10_000.0,
            other => panic!("{name}: {other:?}"),
        })
        .collect()
}

fn day(y: i64, m: i64, d: i64) -> f64 {
    ole_date(y, m, d).unwrap() as f64
}

fn remark(doubts: &[(usize, Doubt)], column: &str) -> Option<Doubt> {
    doubts
        .iter()
        .map(|(_, d)| d)
        .find(|d| d.column == column || d.also.iter().any(|c| c == column))
        .cloned()
}

/// A culture's file: its separator, and how it writes 1234.5, 12 and -2000.25; 12.5 % and 3 %; 1234.5
/// and 5.1 of its currency; 5 January 2026 and 6 February 2026, at 14:30 and 8:05.
struct Country {
    culture: &'static str,
    delimiter: &'static str,
    amounts: [&'static str; 3],
    percents: [&'static str; 3],
    prices: [&'static str; 3],
    dates: [&'static str; 3],
    times: [&'static str; 3],
}

const COUNTRIES: [Country; 10] = [
    Country {
        culture: "fr-FR",
        delimiter: ";",
        amounts: ["1\u{202f}234,50", "12", "-2\u{202f}000,25"],
        percents: ["12,5 %", "3 %", "100 %"],
        prices: ["1\u{202f}234,50 €", "5,10 €", "-3 €"],
        dates: ["05/01/2026", "06/02/2026", "07/03/2026"],
        times: ["05/01/2026 14:30", "06/02/2026 08:05", "07/03/2026 23:59"],
    },
    Country {
        culture: "de-DE",
        delimiter: ";",
        amounts: ["1.234,50", "12", "-2.000,25"],
        percents: ["12,5 %", "3 %", "100 %"],
        prices: ["1.234,50 €", "5,10 €", "-3 €"],
        dates: ["05.01.2026", "06.02.2026", "07.03.2026"],
        times: ["05.01.2026 14:30", "06.02.2026 08:05", "07.03.2026 23:59"],
    },
    Country {
        culture: "de-CH",
        delimiter: ";",
        amounts: ["1’234.50", "12", "-2’000.25"],
        percents: ["12.5%", "3%", "100%"],
        prices: ["CHF 1’234.50", "CHF 5.10", "-CHF 3"],
        dates: ["05.01.2026", "06.02.2026", "07.03.2026"],
        times: ["05.01.2026 14:30", "06.02.2026 08:05", "07.03.2026 23:59"],
    },
    Country {
        culture: "en-GB",
        delimiter: ",",
        amounts: ["1,234.50", "12", "(2,000.25)"],
        percents: ["12.5%", "3%", "100%"],
        prices: ["£1,234.50", "£5.10", "-£3"],
        dates: ["05/01/2026", "06/02/2026", "07/03/2026"],
        times: ["05/01/2026 2:30 PM", "06/02/2026 8:05 AM", "07/03/2026 11:59 pm"],
    },
    Country {
        culture: "en-IN",
        delimiter: ",",
        amounts: ["1,234.50", "12", "-2,000.25"],
        percents: ["12.5%", "3%", "100%"],
        prices: ["₹1,234.50", "₹ 5.10", "-₹3"],
        dates: ["05-01-2026", "06-02-2026", "07-03-2026"],
        times: [
            "05-01-2026 02:30 pm",
            "06-02-2026 08:05 am",
            "07-03-2026 11:59 pm",
        ],
    },
    Country {
        culture: "pt-BR",
        delimiter: ";",
        amounts: ["1.234,50", "12", "-2.000,25"],
        percents: ["12,5%", "3%", "100%"],
        prices: ["R$ 1.234,50", "R$ 5,10", "-R$ 3"],
        dates: ["05/01/2026", "06/02/2026", "07/03/2026"],
        times: ["05/01/2026 14:30", "06/02/2026 08:05", "07/03/2026 23:59"],
    },
    Country {
        culture: "es-ES",
        delimiter: ";",
        amounts: ["1.234,50", "12", "-2.000,25"],
        percents: ["12,5 %", "3 %", "100 %"],
        prices: ["1.234,50 €", "5,10 €", "-3 €"],
        dates: ["5/1/2026", "6/2/2026", "7/3/2026"],
        times: ["05/01/2026 14:30", "06/02/2026 8:05", "07/03/2026 23:59"],
    },
    Country {
        culture: "sv-SE",
        delimiter: ";",
        amounts: ["1\u{a0}234,50", "12", "-2 000,25"],
        percents: ["12,5 %", "3 %", "100 %"],
        prices: ["1 234,50 kr", "5,10 kr", "-3 kr"],
        dates: ["2026-01-05", "2026-02-06", "2026-03-07"],
        times: ["2026-01-05 14:30", "2026-02-06 08:05", "2026-03-07 23:59"],
    },
    Country {
        culture: "pl-PL",
        delimiter: ";",
        amounts: ["1\u{a0}234,50", "12", "-2 000,25"],
        percents: ["12,5%", "3%", "100%"],
        prices: ["1 234,50 zł", "5,10 zł", "-3 zł"],
        dates: ["05.01.2026", "06.02.2026", "07.03.2026"],
        times: ["05.01.2026 14:30", "06.02.2026 08:05", "07.03.2026 23:59"],
    },
    Country {
        culture: "ja-JP",
        delimiter: ",",
        amounts: ["1,234.50", "12", "-2,000.25"],
        percents: ["12.5%", "3%", "100%"],
        prices: ["¥1,234.50", "¥5.10", "-¥3"],
        dates: ["2026/01/05", "2026/2/6", "2026/03/07"],
        times: ["2026/01/05 14:30", "2026/02/06 8:05", "2026/03/07 23:59"],
    },
];

impl Country {
    fn file(&self) -> String {
        let columns = [self.amounts, self.percents, self.prices, self.dates, self.times];
        let mut out = ["Amount", "Share", "Price", "Day", "At"].join(self.delimiter);
        for i in 0..3 {
            let row = columns.map(|c| {
                let t = c[i];
                if t.contains(self.delimiter) {
                    format!("\"{t}\"")
                } else {
                    t.into()
                }
            });
            out = format!("{out}\r\n{}", row.join(self.delimiter));
        }
        out + "\r\n"
    }
}

fn check_values(t: &TableData, culture: &str) {
    assert_eq!(numbers(t, "Amount"), [1234.5, 12.0, -2000.25], "{culture}");
    assert_eq!(numbers(t, "Share"), [0.125, 0.03, 1.0], "{culture}");
    assert_eq!(numbers(t, "Price"), [1234.5, 5.1, -3.0], "{culture}");
    assert_eq!(
        t.column("Price").unwrap().data_type,
        DataType::Decimal,
        "{culture}"
    );
    let days = [day(2026, 1, 5), day(2026, 2, 6), day(2026, 3, 7)];
    assert_eq!(numbers(t, "Day"), days, "{culture}");
    let minutes = [14 * 60 + 30, 8 * 60 + 5, 23 * 60 + 59];
    for ((at, day), minute) in numbers(t, "At").iter().zip(days).zip(minutes) {
        assert!(
            (at - day - f64::from(minute) / 1440.0).abs() < 1e-6,
            "{culture}: {at}"
        );
    }
}

#[test]
fn the_file_of_each_country_loads_its_values_in_a_model_of_its_culture_and_in_another() {
    for c in &COUNTRIES {
        let file = c.file();
        let (l, t) = listed(file.as_bytes(), c.culture, None);
        check_values(&t, c.culture);
        assert!(!l.items[0].m.contains(&format!("\"{}\"", c.culture)));
        // a model of another culture, told the file's
        for model in ["en-US", "fr-FR", "ja-JP"] {
            let (l, t) = listed(file.as_bytes(), model, Some(c.culture));
            check_values(&t, c.culture);
            assert!(l.doubts.is_empty(), "{}: {:?}", c.culture, l.doubts);
        }
        // and the reader of `table.import {csv}`
        let read = read_csv(
            file.as_bytes(),
            &CsvOptions::with_culture(Culture::from_name(c.culture)),
        );
        check_values(&read.unwrap(), c.culture);
    }
}

/// What a reader who is not told the file's culture gets: the right values, texts, or a remark.
#[test]
fn a_value_read_wrong_in_another_culture_is_never_without_a_word() {
    for c in &COUNTRIES {
        for model in COUNTRIES.iter().map(|m| m.culture).chain(["en-US"]) {
            let (l, t) = listed(c.file().as_bytes(), model, None);
            let (_, right) = listed(c.file().as_bytes(), model, Some(c.culture));
            for column in t.columns() {
                let truth = right.column(&column.name).unwrap();
                let told = remark(&l.doubts, &column.name).is_some();
                assert!(
                    column.data_type == DataType::String || column.values == truth.values || told,
                    "{} in {model}: {} is {:?}",
                    c.culture,
                    column.name,
                    column.values
                );
            }
        }
    }
}

#[test]
fn thousands_taken_for_decimals_are_remarked_unless_the_file_proves_its_separators() {
    let (l, t) = listed(b"Units;Name\n1.234;a\n12.500;b\n", "en-US", None);
    assert_eq!(numbers(&t, "Units"), [1.234, 12.5]);
    let d = remark(&l.doubts, "Units").unwrap();
    assert_eq!(
        (d.kind, d.read.as_str(), d.other.as_str()),
        (DoubtKind::Separator, "1.234", "1234")
    );
    // and the other way round
    let (l, t) = listed(b"Units;Name\n1,234;a\n12,500;b\n", "en-US", None);
    assert_eq!(numbers(&t, "Units"), [1234.0, 12500.0]);
    assert_eq!(remark(&l.doubts, "Units").unwrap().other, "1.234");
    // another number of the file has a separator that reads one way only
    let (l, _) = listed(b"Units;Rate\n1,234;0.5\n12,500;12.25\n", "en-US", None);
    assert!(l.doubts.is_empty(), "{:?}", l.doubts);
}

#[test]
fn days_and_months_that_swap_are_remarked_unless_the_file_proves_their_order() {
    let (l, t) = listed(b"Day\n05/01/2026\n06/02/2026\n", "en-US", None);
    assert_eq!(numbers(&t, "Day"), [day(2026, 5, 1), day(2026, 6, 2)]);
    let d = remark(&l.doubts, "Day").unwrap();
    assert_eq!((d.kind, d.other.as_str()), (DoubtKind::DayMonth, "2026-01-05"));
    let (l, _) = listed(b"Day\n05/01/2026\n06/20/2026\n", "en-US", None);
    assert!(l.doubts.is_empty(), "{:?}", l.doubts);
    let (l, _) = listed(b"Day\n2026-01-05\n2026-02-06\n", "en-US", None);
    assert!(l.doubts.is_empty(), "{:?}", l.doubts);
    // two digits of the year, written in full; a version number stays a text
    let (_, t) = listed(b"Day;Version\n05/01/26;1.2.10\n25/12/99;1.4.22\n", "fr-FR", None);
    assert_eq!(numbers(&t, "Day"), [day(2026, 1, 5), day(1999, 12, 25)]);
    assert_eq!(t.column("Version").unwrap().data_type, DataType::String);
}

/// Types come from the first 200 rows: what a later row holds is looked at too.
#[test]
fn a_later_row_read_wrong_or_not_at_all_is_remarked() {
    let mut file = String::from("Amount;Day\n");
    (0..300).for_each(|i| file.push_str(&format!("{i};01/15/2026\n")));
    let (l, t) = listed(format!("{file}1,5;x\n2,5;y\n").as_bytes(), "en-US", None);
    let last = numbers(&t, "Amount")[300];
    assert_eq!(last, 15.0, "the evaluator drops the separator, as .NET does");
    let d = remark(&l.doubts, "Amount").unwrap();
    assert_eq!(
        (d.kind, d.row, d.count, d.read.as_str()),
        (DoubtKind::Groups, 301, 2, "15")
    );
    let d = remark(&l.doubts, "Day").unwrap();
    assert_eq!((d.kind, d.text.as_str(), d.row), (DoubtKind::Unread, "x", 301));
}

#[test]
fn plain_spaces_between_thousands_are_replaced_before_the_type_step() {
    // fr-FR's type step takes no plain space between thousands: another step takes them out first; some
    // percentages, some not, stay texts
    let (l, t) = listed(b"A;B\n1 234,5;5\n2 000,5;3 %\n", "fr-FR", None);
    assert!(l.items[0].m.contains("Table.ReplaceValue("), "{}", l.items[0].m);
    assert_eq!(numbers(&t, "A"), [1234.5, 2000.5]);
    assert_eq!(t.column("B").unwrap().data_type, DataType::String);
    // the file's own reader takes the spaces
    let o = CsvOptions::with_culture(Culture::fr_fr());
    let t = read_csv(b"A;B\n1 234,5;5\n2 000,5;3 %\n", &o).unwrap();
    assert_eq!(numbers(&t, "A"), [1234.5, 2000.5]);
    assert_eq!(t.column("B").unwrap().data_type, DataType::String);
    // groups that are not thousands, codes with a zero in front
    let t = read_csv(b"A;B;C\n1 23;001 234;1.234\n", &o).unwrap();
    assert!(
        t.columns().iter().all(|c| c.data_type == DataType::String),
        "{t:?}"
    );
}

#[test]
fn a_file_is_read_in_its_encoding() {
    let words = |t: &TableData| match &t.columns()[0].values[0] {
        CellValue::Text(w) => w.clone(),
        other => panic!("{other:?}"),
    };
    let utf16 = |s: &str, mark: bool| -> Vec<u8> {
        let units = mark.then_some(0xfeff).into_iter().chain(s.encode_utf16());
        units.flat_map(u16::to_le_bytes).collect()
    };
    let file = "Ville;N\r\nŁódź;1\r\n";
    // Ł, ó, d, ź in Windows-1250
    let polish = b"Ville;N\r\n\xa3\xf3d\x9f;1\r\n";
    // 表計算 in Shift-JIS, the second byte of whose first character is a backslash
    let japanese = b"\x96\xbc\x91O,N\r\n\x95\\\x8cv\x8eZ,1\r\n";
    for (bytes, model, want) in [
        (file.as_bytes().to_vec(), "en-US", "Łódź"),
        ([b"\xef\xbb\xbf", file.as_bytes()].concat(), "ja-JP", "Łódź"),
        (utf16(file, true), "en-US", "Łódź"),
        (utf16(file, false), "fr-FR", "Łódź"),
        (polish.to_vec(), "pl-PL", "Łódź"),
        (b"Ville;N\r\nOrl\xe9ans;1\r\n".to_vec(), "fr-FR", "Orléans"),
        (japanese.to_vec(), "ja-JP", "表計算"),
    ] {
        let (l, t) = listed(&bytes, model, None);
        assert_eq!(words(&t), want, "{model}: {}", l.items[0].m);
        assert_eq!(numbers(&t, "N"), [1.0]);
        assert!(l.doubts.is_empty(), "{:?}", l.doubts);
    }
    // a first row of numbers in UTF-16 is no header
    let (_, t) = listed(&utf16("1;2\r\n3;4\r\n", true), "en-US", None);
    assert_eq!(t.row_count(), 2);
    // letters of another code page read as signs inside a word
    for word in [&b"z\xb3oty"[..], b"\xa3\xf3d\x9f", b"\xa3\xf3d"] {
        let file = [b"Ville;N\r\n", word, b";1\r\n"].concat();
        let (l, _) = listed(&file, "en-US", None);
        let d = remark(&l.doubts, "Ville").unwrap();
        assert_eq!(d.kind, DoubtKind::Characters);
    }
    // letters another language writes, in a file whose bytes do not tell its page: Gdańsk, Dvořák
    for (word, model, told) in [
        (&b"Gda\xf1sk"[..], "fr-FR", true),
        (b"Dvo\xf8\xe1k", "de-DE", true),
        (b"Orl\xe9ans", "fr-FR", false),
        (b"M\xfcnchen", "de-DE", false),
        (b"Espa\xf1a", "es-ES", false),
        (b"Espa\xf1a", "en-US", false),
    ] {
        let file = [b"Ville;N\r\n", word, b";1\r\n"].concat();
        let (l, _) = listed(&file, model, None);
        let d = remark(&l.doubts, "Ville");
        assert_eq!(
            d.is_some_and(|d| d.kind == DoubtKind::Characters),
            told,
            "{model}: {word:?}"
        );
    }
    let (l, _) = listed("Ville;N\r\nGdańsk;1\r\n".as_bytes(), "fr-FR", None);
    assert!(l.doubts.is_empty(), "{:?}", l.doubts);
    // signs that belong there
    let (l, _) = listed(
        "Prix\n5 £k\n12 m³ d’eau\n«Œuvre»\n¿Qué?\n".as_bytes(),
        "en-US",
        None,
    );
    assert!(l.doubts.is_empty(), "{:?}", l.doubts);
    // told, the code page is the one given
    let dir = TempDir::new("countries-page");
    let path = dir.join("f.csv");
    std::fs::write(&path, polish).unwrap();
    let o = opts(dir.path(), "en-US");
    let nav = NavOptions {
        code_page: crate::codepage::named("windows-1250"),
        ..NavOptions::default()
    };
    let items = navigate(NavKind::Csv, path.to_str().unwrap(), &o, &nav).unwrap();
    assert_eq!(words(&super::load_m_with(&items[0].m, &o).unwrap()), "Łódź");
}

#[test]
fn decimal_commas_and_quoted_line_breaks_do_not_hide_the_separator() {
    // no header, and more commas than semicolons
    for (file, width) in [
        ("1,5;2,5;3,5\n4,5;5,5;6,5\n", 3),
        ("\"Unit\nprice, net\";\"N\"\n\"a, b\";\"2\"\n", 2),
        ("1,2,3\n4,5,6\n", 3),
        ("a|b|c\n\"1|2\"|x|y\n", 3),
    ] {
        let (l, t) = listed(file.as_bytes(), "fr-FR", None);
        assert_eq!(t.columns().len(), width, "{file}: {}", l.items[0].m);
    }
    let o = CsvOptions::with_culture(Culture::fr_fr());
    let t = read_csv(
        b"1,5;2,5\n4,5;5,5\n",
        &CsvOptions {
            has_header: false,
            ..o
        },
    )
    .unwrap();
    assert_eq!(numbers(&t, "Column2"), [2.5, 5.5]);
}

#[test]
fn an_import_without_a_culture_says_what_may_read_otherwise() {
    let file = b"Day;Units\n05/01/2026;1.234\n06/02/2026;12.500\n";
    let (_, doubts) = read_csv_remarked(file, &CsvOptions::new(), false).unwrap();
    let kinds: Vec<_> = doubts.iter().map(|d| (d.column.as_str(), d.kind)).collect();
    assert_eq!(
        kinds,
        [("Day", DoubtKind::DayMonth), ("Units", DoubtKind::Separator)]
    );
    assert!(
        doubts[0].message().contains("2026-01-05"),
        "{}",
        doubts[0].message()
    );
    let german = CsvOptions::with_culture(Culture::from_name("de-DE"));
    let (t, doubts) = read_csv_remarked(file, &german, true).unwrap();
    assert!(doubts.is_empty(), "{doubts:?}");
    assert_eq!(numbers(&t, "Units"), [1234.0, 12500.0]);
}

/// A column of numbers or dates that marks for a missing value make text says so; a column of texts, one
/// given a type and one whose other texts are not numbers do not.
#[test]
fn an_import_says_which_columns_are_text_for_their_marks_alone() {
    let file = b"N,Day,Name,Code,Mixed\n1,2026-01-05,NA,NA,NA\n-,n/a,Ann,7,8\n3.5,2026-02-06,Bob,8,x\n";
    let mut opts = CsvOptions::new();
    opts.column_types = vec![("Code".into(), DataType::String)];
    let (t, doubts) = read_csv_remarked(file, &opts, false).unwrap();
    assert!(t.columns().iter().all(|c| c.data_type == DataType::String));
    let told: Vec<_> = doubts
        .iter()
        .map(|d| (d.column.as_str(), d.kind, d.text.as_str(), d.row, d.read.as_str()))
        .collect();
    assert_eq!(
        told,
        [
            ("N", DoubtKind::Marks, "-", 2, "double"),
            ("Day", DoubtKind::Marks, "n/a", 2, "dateTime"),
        ]
    );
}

/// A file that is not Unicode, read by someone of its country and by someone else, with and without a last
/// line end: its letters, or a remark.
#[test]
fn an_import_reads_the_encoding_of_the_readers_country() {
    let cp1252 = b"Ville;Prix\nN\xeemes;1,5\nOrl\xe9ans;2,5\n";
    let found = read_csv_of(cp1252, &CsvOptions::new(), "fr-FR", false).unwrap();
    assert_eq!(texts(&found.data, "Ville"), ["Nîmes", "Orléans"]);
    assert_eq!(numbers(&found.data, "Prix"), [1.5, 2.5]);
    assert_eq!((found.code_page, found.doubts), (Some(1252), vec![]));
    let end = read_csv_of(b"Ville\nLyon\nSarl\xe9", &CsvOptions::new(), "fr-FR", false).unwrap();
    assert_eq!(texts(&end.data, "Ville"), ["Lyon", "Sarlé"]);
    let polish = b"Miasto\nGda\xf1sk\n";
    let found = read_csv_of(polish, &CsvOptions::new(), "pl-PL", false).unwrap();
    assert_eq!(texts(&found.data, "Miasto"), ["Gdańsk"]);
    let found = read_csv_of(polish, &CsvOptions::new(), "fr-FR", false).unwrap();
    assert_eq!(found.doubts[0].kind, DoubtKind::Characters);
    let given = CsvOptions {
        code_page: Some(1250),
        ..CsvOptions::new()
    };
    let found = read_csv_of(polish, &given, "fr-FR", false).unwrap();
    assert_eq!(texts(&found.data, "Miasto"), ["Gdańsk"]);
    assert_eq!((found.code_page, found.doubts), (None, vec![]));
    let wide: Vec<u8> = "a\té\n1\t2\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let found = read_csv_of(&wide, &CsvOptions::new(), "", false).unwrap();
    assert_eq!(numbers(&found.data, "é"), [2.0]);
}

/// Without a culture, the reader's reads a file it reads whole; one that programs wrote keeps its values.
#[test]
fn an_import_takes_the_readers_culture_where_it_reads_as_much() {
    let read = |file: &str, name: &str| {
        read_csv_of(file.as_bytes(), &CsvOptions::new(), name, false)
            .unwrap()
            .data
    };
    let own = read("Day;Units\n05/01/2026;1,5\n06/02/2026;1.234,5\n", "de-DE");
    assert_eq!(numbers(&own, "Units"), [1.5, 1234.5]);
    assert_eq!(own.columns()[0].values[0], CellValue::DateTime(46_027.0));
    // points for decimals, which German would leave as text; commas between the fields
    for file in [
        "Day;Units\n2026-01-05;1.5\n2026-02-06;2.25\n",
        "Day,Units\n2026-01-05,1.500\n2026-02-06,2.250\n",
    ] {
        let t = read(file, "de-DE");
        assert_eq!(numbers(&t, "Units").first(), Some(&1.5), "{file}");
    }
}

/// A number read past a separator that is not between thousands is told by the load, wherever its row is
/// and whichever way the table is read.
#[test]
fn a_load_says_which_numbers_have_a_separator_out_of_place() {
    let dir = TempDir::new("countries-misgrouped");
    let mut text = String::from("n,m,t\n");
    for i in 0..CHECKED_ROWS + 50_000 {
        text.push_str(&format!("{i}.5,\"1,234\",\"x,1\"\n"));
    }
    text.push_str("\"1,5\",\"12,345.6\",\"1,5\"\n");
    std::fs::write(dir.join("late.csv"), text).unwrap();
    let typed = "{{\"n\", type number}, {\"m\", type number}, {\"t\", type text}}, \"en-US\")";
    let file = m_literal(&dir.join("late.csv").display().to_string());
    let tables = [
        format!("Table.PromoteHeaders(Csv.Document(File.Contents({file}), [Delimiter=\",\"]))"),
        "#table({\"n\", \"m\", \"t\"}, {{\"0.5\", \"1,234\", \"1,5\"}, {\"1,5\", \"1,234\", \"\"}})"
            .to_string(),
    ];
    for t in tables {
        let trace = crate::stamp::Trace::new();
        let opts = SourceOptions {
            trace: Some(trace.clone()),
            file_roots: vec![dir.path().to_path_buf()],
            ..SourceOptions::default()
        };
        let m = format!("Table.TransformColumnTypes({t}, {typed}");
        crate::m::load_m_with(&m, &opts).unwrap();
        assert_eq!(trace.misgrouped_columns(), [("n".to_string(), 15.0)], "{t}");
        assert!(trace.rounded_columns().is_empty());
    }
}

/// A code read as a number without its zeros in front is told by the load with the code, wherever its row is and
/// whichever way the table is read; a zero, a decimal and a column of text are not.
#[test]
fn a_load_says_which_codes_lose_their_zeros() {
    let dir = TempDir::new("countries-zeros");
    let mut text = String::from("whole,real,money,t,z,quoted\n");
    for i in 0..CHECKED_ROWS + 50_000 {
        text.push_str(&format!("{i},{i},{i},{i},0,\"{i}\"\n"));
    }
    text.push_str("00123,007,000,0012,0.5,\"012345678901234567890\"\n0123,0008,0000,01,0,\"00\"\n");
    std::fs::write(dir.join("late.csv"), text).unwrap();
    std::fs::write(
        dir.join("late.json"),
        r#"[{"whole":"1","real":"2","money":"3","t":"0012","z":"0","quoted":"1"},
            {"whole":"00123","real":"007","money":"000","t":"0012","z":"0.5","quoted":"012345678901234567890"},
            {"whole":"0123","real":"0008","money":"0000","t":"01","z":"0","quoted":"00"}]"#,
    )
    .unwrap();
    let at = |name: &str| m_literal(&dir.join(name).display().to_string());
    let (csv, json) = (at("late.csv"), at("late.json"));
    let typed = "{{\"whole\", Int64.Type}, {\"real\", type number}, {\"money\", Currency.Type}, {\"t\", type text}, \
                 {\"z\", type number}, {\"quoted\", type number}}, \"en-US\")";
    let names = "{\"whole\", \"real\", \"money\", \"t\", \"z\", \"quoted\"}";
    let promoted =
        format!("Table.PromoteHeaders(Csv.Document(File.Contents({csv}), [Delimiter=\",\", Columns=6]))");
    let tables = [
        promoted.clone(),
        // (the evaluator's columns)
        format!("Table.Buffer({promoted})"),
        format!("Table.FromRecords(Json.Document(File.Contents({json})))"),
        format!(
            "#table({names}, {{{{\"00123\", \"007\", \"000\", \"0012\", \"0.5\", \"012345678901234567890\"}}, \
             {{\"0123\", \"0008\", \"0000\", \"01\", \"0\", \"00\"}}}})"
        ),
    ];
    for t in tables {
        let trace = crate::stamp::Trace::new();
        let opts = SourceOptions {
            trace: Some(trace.clone()),
            file_roots: vec![dir.path().to_path_buf()],
            ..SourceOptions::default()
        };
        let m = format!("Table.TransformColumnTypes({t}, {typed}");
        crate::m::load_m_with(&m, &opts).unwrap();
        let told = trace.unzeroed_columns();
        let told: Vec<_> = told.iter().map(|(c, x)| (c.as_str(), x.as_str())).collect();
        assert_eq!(
            told,
            [
                ("whole", "0123"),
                ("real", "007"),
                ("money", "000"),
                ("quoted", "00")
            ],
            "{t}"
        );
    }
}

/// Persian, Urdu and Pashto files: their digits and separators, the year first in Persian. Dates of the solar
/// calendar, which are not converted, are told, unless one of the column is of our years.
#[test]
fn persian_urdu_and_pashto_files_are_read() {
    let read =
        |file: &str, name: &str| read_csv_of(file.as_bytes(), &CsvOptions::new(), name, false).unwrap();
    let persian = read("روز;مقدار\n۲۰۲۶/۰۳/۰۱;۱٬۲۳۴٫۵\n2026/12/31;7.25\n", "fa-IR");
    assert_eq!(numbers(&persian.data, "روز"), [46_082.0, 46_387.0]);
    assert_eq!(numbers(&persian.data, "مقدار"), [1234.5, 7.25]);
    assert!(persian.doubts.is_empty(), "{:?}", persian.doubts);
    let urdu = read("دن;رقم\n01/03/2026;1,234.5\n31/12/2026;2.5\n", "ur-PK");
    assert_eq!(numbers(&urdu.data, "دن"), [46_082.0, 46_387.0]);
    let pashto = read("a;b\n2026/3/1;1.234,5\n2026/12/31;2,5\n", "ps-AF");
    assert_eq!(numbers(&pashto.data, "b"), [1234.5, 2.5]);

    let solar = read(
        "d;e;n\n1404/10/10;1404/01/02;1\n1403/12/29;2026/01/02;2\n",
        "fa-IR",
    );
    let told: Vec<_> = solar
        .doubts
        .iter()
        .map(|d| (d.column.as_str(), d.kind, d.text.as_str()))
        .collect();
    assert_eq!(told, [("d", DoubtKind::Calendar, "1404/10/10")]);
}

/// Any text, in any culture: no panic, and a number read is the plain parser's.
#[test]
fn hostile_texts_are_read_or_left() {
    let pieces = [
        "1", "234", ",", ".", " ", "\u{a0}", "'", "’", "-", "\u{2212}", "(", ")", "%", "€", "$", "CHF", "e",
        "/", "26", ":", "\u{66b}", "\u{661}", "é", "\"", "\n",
    ];
    let mut seed = 7u64;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % n
    };
    for _ in 0..20_000 {
        let text: String = (0..next(9)).map(|_| pieces[next(pieces.len())]).collect();
        for c in ["fr-FR", "de-CH", "en-IN", "ja-JP", ""] {
            let c = Culture::from_name(c);
            if let Some(w) = crate::textforms::number(&text, &c) {
                assert!(
                    crate::value::parse_double(&w.plain, c.decimal_separator).is_some(),
                    "{text:?} {w:?}"
                );
            }
            let _ = crate::textforms::plain(&text, &c);
        }
        let _ = crate::textforms::delimiter(&text);
        let _ = crate::codepage::sniff(text.as_bytes(), "ja-JP");
    }
}
