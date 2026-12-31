use super::*;

#[test]
fn lookup_falls_back_to_language_then_en_us() {
    assert_eq!(Locale::get("fr-FR").name, "fr-FR");
    assert_eq!(Locale::get("FR_fr").name, "fr-FR");
    assert_eq!(Locale::get("fr").name, "fr-FR");
    assert_eq!(Locale::get("fr-MC").name, "fr-FR");
    assert_eq!(Locale::get("de-LI").name, "de-DE");
    assert_eq!(Locale::get("xx-YY").name, "en-US");
    assert_eq!(Locale::get(&"x".repeat(10_000)).name, "en-US");
    assert!(Locale::get("").is_invariant());
    assert!(Locale::get("Invariant").is_invariant());
    assert_eq!(Locale::find("xx"), None);
    assert_eq!(Locale::en_us().name, "en-US");
    assert!(Locale::all().len() >= 30);
}

#[test]
fn every_culture_is_consistent() {
    for l in Locale::all().iter().chain([Locale::invariant()]) {
        assert!(!l.decimal.is_ascii_digit(), "{}", l.name);
        assert_ne!(l.decimal, l.group, "{}", l.name);
        for p in [
            l.short_date,
            l.long_date,
            l.long_time,
            l.short_time,
            l.vb.medium_date,
            l.vb.medium_time,
        ] {
            assert!(!p.is_empty(), "{}", l.name);
        }
        assert!(
            l.months.iter().chain(l.days.iter()).all(|n| !n.is_empty()),
            "{}",
            l.name
        );
        assert!(l.first_day < 7 && l.vb.first_day < 7, "{}", l.name);
    }
}

#[test]
fn required_cultures_are_present() {
    for c in [
        "en-US", "en-GB", "fr-FR", "de-DE", "es-ES", "it-IT", "nl-NL", "pt-BR", "ja-JP",
    ] {
        assert_eq!(Locale::get(c).name, c);
    }
}

#[test]
fn format_examples() {
    use vb::{Value, format};
    let fr = Locale::get("fr-FR");
    let de = Locale::get("de-DE");
    let us = Locale::get("en-US");
    let f = |v, s, l| format(v, s, l).unwrap_or_else(|| "<none>".into());
    assert_eq!(f(Value::Number(1234.5), "Currency", us), "$1,234.50");
    assert_eq!(f(Value::Number(-1234.5), "Currency", us), "($1,234.50)");
    assert_eq!(f(Value::Number(1234.5), "Currency", fr), "1\u{202f}234,50 €");
    assert_eq!(f(Value::Number(1234.5), "#,0.00", de), "1.234,50");
    assert_eq!(f(Value::Number(0.256), "0.0%", fr), "25,6%");
    // 2024-03-05 14:07:09
    let x = 45_356.0 + (14.0 * 3600.0 + 7.0 * 60.0 + 9.0) / 86_400.0;
    assert_eq!(f(Value::Date(x), "Long Date", fr), "mardi 5 mars 2024");
    assert_eq!(f(Value::Date(x), "dd/mm/yyyy", de), "05.03.2024");
    assert_eq!(f(Value::Date(x), "", us), "3/5/2024 2:07:09 PM");
    assert_eq!(f(Value::Date(x), "", fr), "05/03/2024 14:07:09");
    assert_eq!(f(Value::Date(x), "mmmm", Locale::get("ja-JP")), "March");
    assert_eq!(f(Value::Blank, "0.00", us), "");
    assert_eq!(f(Value::Text("abc"), "0.00", us), "abc");
    assert_eq!(f(Value::Text("1,5"), "0.00", fr), "1,50");
}

/// Scaling commas (right before the decimal point or the end of the numeric part) divide by
/// 1000 each, also when a literal follows; letters that are no format character are literal.
#[test]
fn scaling_commas_before_a_literal_suffix() {
    use vb::{Value, format};
    let us = Locale::get("en-US");
    let fr = Locale::get("fr-FR");
    let f = |v, s, l| format(v, s, l).unwrap_or_else(|| "<none>".into());
    assert_eq!(f(Value::Number(1_234_567.0), "#,##0,, \"M\"", us), "1 M");
    assert_eq!(f(Value::Number(1234.0), "0,K", us), "1K");
    assert_eq!(f(Value::Number(1_234_567.0), "#,0,K", us), "1,235K");
    assert_eq!(f(Value::Number(12_345.0), "#,0,.0 k€", fr), "12,3 k€");
    assert_eq!(f(Value::Number(-2500.0), "0,.0k;(0,.0k)", us), "(2.5k)");
    // date and time characters after a digit placeholder are literal, a sign-less E is dropped,
    // AM/PM beside a digit placeholder is literal (the engine, Desktop 2.160)
    assert_eq!(f(Value::Number(1_234_567.0), "#,##0,, M", us), "1 M");
    assert_eq!(f(Value::Number(5.0), "0 hh:nn", us), "5 hh:nn");
    assert_eq!(f(Value::Number(5.0), "0 E", us), "5 ");
    assert_eq!(f(Value::Number(5.0), "0 AM/PM", us), "5 AM/PM");
}

/// A date or time token before the first digit placeholder of the first section makes a date
/// format whose digits are literal and which keeps its first section; other letters there, and
/// any letter in a number format, are literal (the engine, Desktop 2.160).
#[test]
fn date_token_before_the_first_digit_placeholder() {
    use vb::{Value, format};
    let us = Locale::get("en-US");
    let f = |x: f64, s| format(Value::Number(x), s, us).unwrap_or_else(|| "<none>".into());
    assert_eq!(f(5.0, "M 0"), "1 0");
    assert_eq!(f(45_356.5, "M 0"), "3 0");
    assert_eq!(f(5.0, "d 0"), "4 0");
    assert_eq!(f(5.0, "yyyy #"), "1900 #");
    assert_eq!(f(5000.0, "M #,##0"), "9 #,##0");
    assert_eq!(f(1234.0, "MM 0,K"), "05 0,K");
    assert_eq!(f(5.0, "x M 0"), "x 1 0");
    assert_eq!(f(5.0, "AM/PM 0"), "AM 0");
    assert_eq!(f(5.0, "ttttt 0"), "12:00:00 AM 0");
    assert_eq!(f(-5.0, "M 0;(0)"), "12 0");
    assert_eq!(f(-5.0, "M;d"), "12");
    // number formats: the letter is literal
    assert_eq!(f(5.0, "t 0"), "t 5");
    assert_eq!(f(5.0, "e 0"), "e 5");
    assert_eq!(f(5.0, "\\M 0"), "M 5");
    assert_eq!(f(-5.0, "0;M 0"), "M 5");
    assert_eq!(f(-5.0, "#;d 0"), "d 5");
    assert_eq!(f(0.0, "0;0;M 2"), "M 2");
    assert_eq!(f(5.0, "0 M 0"), "0 M 5");
}

#[test]
fn value_parses_in_the_culture() {
    use parse::value;
    let fr = Locale::get("fr-FR");
    let us = Locale::get("en-US");
    let br = Locale::get("pt-BR");
    assert_eq!(value("1 234,5", fr), Some(1234.5));
    assert_eq!(value("1\u{202f}234,50 €", fr), Some(1234.5));
    assert_eq!(value("2.675", fr), None);
    assert_eq!(value("$2.675", us), Some(2.675));
    assert_eq!(value("(5)", us), Some(-5.0));
    assert_eq!(value("5-", us), Some(-5.0));
    assert_eq!(value("1.234,5", us), Some(1.2345));
    assert_eq!(value("R$ 1.234,50", br), Some(1234.5));
    assert_eq!(value("12%", us), None);
    assert_eq!(value("", us), None);
    assert_eq!(value("1E3", us), Some(1000.0));
    assert_eq!(value(&"9".repeat(1000), us), None);
}

#[test]
fn display_units_and_layout() {
    use display::{Unit, number, percent, with_unit};
    let fr = Locale::get("fr-FR");
    let es = Locale::get("es-ES");
    let us = Locale::get("en-US");
    assert_eq!(with_unit(1_234_567.0, Unit::Millions, 2, us), "1.23M");
    assert_eq!(with_unit(300_000.0, Unit::Millions, 1, fr), "0,3\u{a0}M");
    assert_eq!(with_unit(2e9, Unit::Billions, 0, us), "2bn");
    assert_eq!(number(1234.0, 0, 0, true, es), "1234");
    assert_eq!(number(12345.0, 0, 0, true, es), "12.345");
    assert_eq!(number(-0.004, 0, 2, true, us), "0");
    assert_eq!(percent(0.256, 1, 1, fr), "25,6\u{a0}%");
    assert_eq!(Unit::auto(-2500.0), Unit::Thousands);
    assert_eq!(Unit::from_property(1e6), Some(Unit::Millions));
    assert_eq!(Unit::from_property(0.0), None);
}

#[test]
fn dotnet_patterns() {
    use datefmt::{DateParts, format, format_pattern};
    let p = DateParts::from_serial(45_356.5).unwrap_or_else(|| panic!("serial"));
    let ru = Locale::get("ru-RU");
    assert_eq!(format(&p, "d MMMM", ru), "5 марта");
    // Power Query (Desktop 2.158) capitalizes the nominative.
    assert_eq!(format(&p, "MMMM", ru), "Март");
    assert_eq!(format(&p, "M", ru), "5 марта");
    assert_eq!(format(&p, "Y", Locale::get("es-ES")), "marzo de 2024");
    assert_eq!(format(&p, "D", Locale::get("fr-FR")), "mardi 5 mars 2024");
    assert_eq!(format(&p, "d", Locale::get("en-US")), "3/5/2024");
    assert_eq!(format(&p, "T", Locale::get("en-US")), "12:00:00 PM");
    assert_eq!(
        format_pattern(&p, "yyyy'-'MM'-'dd", &Locale::invariant().names()),
        "2024-03-05"
    );
    assert_eq!(DateParts::from_serial(f64::NAN), None);
    assert_eq!(DateParts::from_serial(1e300), None);
    let jan1 = DateParts::from_serial(45_292.0).unwrap_or_else(|| panic!("serial"));
    assert_eq!((jan1.year, jan1.month, jan1.day, jan1.weekday), (2024, 1, 1, 1));
}

/// Hostile format strings, values and texts never panic and stay bounded.
#[test]
fn hostile_input_is_bounded() {
    use datefmt::DateParts;
    let pieces = [
        "0", "#", ",", ".", "%", "E+", "e-", ";", "\"", "\\", "d", "m", "y", "h", "n", "s", "w", "q", "c",
        "t", "AM/PM", "a/p", "AMPM", "/", ":", "'", "dddddd", "ttttt", "yyyyy", "mmmmm", "x", "€",
        "\u{202f}",
    ];
    let values = [
        0.0,
        -0.0,
        1e300,
        -1e300,
        f64::NAN,
        f64::INFINITY,
        5e-324,
        45_356.75,
        -657_434.0,
        2_958_465.99,
    ];
    let mut seed = 12_345u64;
    let mut next = |n: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(seed >> 33).unwrap_or(0) % n
    };
    for round in 0..3000 {
        let mut f = String::new();
        for _ in 0..next(12) {
            f.push_str(pieces.get(next(pieces.len())).copied().unwrap_or(""));
        }
        let loc = Locale::all()
            .get(round % Locale::all().len())
            .unwrap_or_else(|| Locale::en_us());
        let x = values.get(next(values.len())).copied().unwrap_or(0.0);
        for v in [
            vb::Value::Number(x),
            vb::Value::Date(x),
            vb::Value::Text(&f),
            vb::Value::Bool(round % 2 == 0),
        ] {
            if let Some(s) = vb::format(v, &f, loc) {
                assert!(s.len() < 20_000, "{f:?}");
            }
        }
        let _ = parse::value(&f, loc);
        let p = DateParts::from_days_ms(i64::MAX, i64::MIN);
        assert!(datefmt::format_pattern(&p, &f, &loc.names()).len() < 20_000);
    }
    assert!(vb::format(vb::Value::Number(1.0), &"0".repeat(5000), Locale::en_us()).is_none());
    let long = "dddd".repeat(250);
    assert!(vb::format(vb::Value::Date(45_356.0), &long, Locale::en_us()).is_some_and(|s| s.len() < 20_000));
}

#[test]
fn ungrouped_formats_keep_everything_but_the_group_separator() {
    // Desktop 2.160's CSV export of a visual's data, display in fr-FR (docs/formats/export-data.md)
    let fr = Locale::get("fr-FR");
    let n = |x: f64, f: &str| vb::format_ungrouped(vb::Value::Number(x), f, fr);
    assert_eq!(n(1234.567, "\\$#,0.00;(\\$#,0.00)").as_deref(), Some("$1234,57"));
    assert_eq!(n(-0.5, "\\$#,0.00;(\\$#,0.00)").as_deref(), Some("($0,50)"));
    assert_eq!(n(1_234_567.0, "#,0.0").as_deref(), Some("1234567,0"));
    assert_eq!(n(1234.567, "0.00E+00").as_deref(), Some("1,23E+03"));
    assert_eq!(n(0.0012345, "0.0%").as_deref(), Some("0,1%"));
    // the grouped form differs: the separator is what is left out
    let grouped = vb::format(vb::Value::Number(1_234_567.0), "#,0.0", fr).unwrap_or_default();
    assert!(grouped.chars().count() > "1234567,0".chars().count());
}

/// The text values of the CSV Power BI Desktop 2.160.1233.0 exported from a table visual sorted
/// by a text column (crates/engine/tests/desktop/export_text_order.json): the first column of
/// each row, unquoted, without the `'` Desktop puts before `=`, `-`, `+` and `@`.
fn desktop_text_order() -> Vec<String> {
    let doc: serde_json::Value =
        serde_json::from_str(include_str!("../../engine/tests/desktop/export_text_order.json")).unwrap();
    doc["csv"]
        .as_array()
        .unwrap()
        .iter()
        .skip(1)
        .map(|l| {
            let l = l.as_str().unwrap();
            let cell = &l[..l.rfind(',').unwrap()];
            let cell = match cell.strip_prefix('"').and_then(|c| c.strip_suffix('"')) {
                Some(q) => q.replace("\"\"", "\""),
                None => cell.to_string(),
            };
            match cell.strip_prefix('\'') {
                Some(rest) if rest.starts_with(['=', '-', '+', '@']) => rest.to_string(),
                _ => cell,
            }
        })
        .collect()
}

#[test]
fn text_sorts_in_the_order_desktop_exported() {
    let order = desktop_text_order();
    // the blank comes first (as an empty cell, outside text order), then the empty text
    assert_eq!(order.first().map(String::as_str), Some(""));
    let texts: Vec<String> = order.into_iter().skip(1).collect();
    assert_eq!(texts.first().map(String::as_str), Some(""));
    assert!(texts.len() > 80);
    // from the order loaded, reversed and interleaved
    let mut shuffled: Vec<String> = texts.iter().rev().step_by(2).cloned().collect();
    shuffled.extend(texts.iter().step_by(2).cloned());
    shuffled.extend(texts.iter().rev().skip(1).step_by(2).cloned());
    shuffled.extend(texts.iter().skip(1).step_by(2).cloned());
    shuffled.sort_by(|a, b| collation::TextOrder::default().compare(a, b));
    shuffled.dedup();
    assert_eq!(shuffled, texts);
}

#[test]
fn hostile_text_keeps_a_total_order() {
    let words = [
        "",
        "-",
        "'",
        "\u{301}",
        "a\u{301}",
        "\u{130}",
        "\u{10FFFF}",
        "\0",
        "ẞ",
        "Ǆ",
        "ﬀ",
    ];
    for a in words {
        assert_eq!(
            collation::TextOrder::default().compare(a, a),
            std::cmp::Ordering::Equal,
            "{a:?}"
        );
        for b in words {
            assert_eq!(
                collation::TextOrder::default().compare(a, b),
                collation::TextOrder::default().compare(b, a).reverse(),
                "{a:?} {b:?}"
            );
        }
    }
    let long = "é-'".repeat(10_000);
    assert!(collation::TextOrder::default().sort_key(&long).len() < 200_000);
}

/// 29 February 2024 and −1,234,567.891 in the five cultures CLDR alone gives, as ICU 78.3
/// (CLDR 48) writes them, in the engine's shapes (four-digit years, Desktop's own word patterns).
#[test]
fn the_cldr_only_cultures_write_cldrs_formats() {
    use display::{Unit, percent, with_unit};
    use vb::{Value, format};
    let day = calendar::serial_from_civil(2024, 2, 29) as f64;
    for (culture, number, currency, pct, short, long, million) in [
        (
            "eu-ES",
            "-1.234.567,89",
            "-1.234.567,89\u{a0}€",
            "%\u{a0}25,6",
            "2024/2/29",
            "2024(e)ko otsailaren 29(a), osteguna",
            // CLDR has no form for thousands in Basque and Galician: English units
            "1,2M",
        ),
        (
            "gl-ES",
            "-1.234.567,89",
            "-1.234.567,89\u{a0}€",
            "25,6\u{a0}%",
            "29/02/2024",
            "xoves, 29 de febreiro de 2024",
            "1,2M",
        ),
        (
            "kk-KZ",
            "-1\u{a0}234\u{a0}567,89",
            "-1\u{a0}234\u{a0}567,89\u{a0}₸",
            "25,6%",
            "29.02.2024",
            // `FORMAT` writes the stand-alone month names in the long date (ru-RU, uk-UA)
            "2024\u{202f}ж. 29 Ақпан, бейсенбі",
            "1,2\u{a0}млн",
        ),
        (
            "sr-Cyrl-RS",
            "-1.234.567,89",
            "-1.234.567,89\u{a0}RSD",
            "25,6%",
            "29. 2. 2024.",
            "четвртак, 29. фебруар 2024.",
            "1,2\u{a0}мил.",
        ),
        (
            "th-TH",
            "-1,234,567.89",
            "-฿1,234,567.89",
            "25.6%",
            "29/2/2567",
            "วันพฤหัสบดีที่ 29 กุมภาพันธ์ พ.ศ. 2567",
            "1.2M",
        ),
        (
            "ar-SA",
            "-1,234,567.89",
            "-1,234,567.89\u{a0}ر.س.",
            "25.6%",
            // (this date, and those and the number of the two below, as Power BI Desktop 2.161.851.0 wrote them)
            "29/02/2024",
            "الخميس، 29 فبراير 2024",
            "1.2\u{a0}مليون",
        ),
        (
            "ar-MA",
            "-1,234,567.89",
            "-1,234,567.89\u{a0}د.م.",
            "25.6%",
            "29-02-2024",
            "الخميس، 29 فبراير 2024",
            "1.2\u{a0}مليون",
        ),
        (
            "he-IL",
            "-1,234,567.89",
            "-1,234,567.89\u{a0}\u{200f}₪",
            "25.6%",
            "29/02/2024",
            "יום חמישי, 29 בפברואר 2024",
            "1.2M",
        ),
        // (CLDR's, not compared with Desktop)
        (
            "fa-IR",
            "-1,234,567.89",
            "-ریال\u{a0}1,234,568",
            "25.6%",
            "2024/2/29",
            "پنجشنبه 29 فوریه 2024",
            "1.2\u{a0}میلیون",
        ),
        (
            "ur-PK",
            "-1,234,567.89",
            "-Rs\u{a0}1,234,568",
            "25.6%",
            "29/2/2024",
            "جمعرات، 29 فروری، 2024",
            "1.2M",
        ),
        (
            "ps-AF",
            "-1.234.567,89",
            "-؋\u{a0}1.234.568",
            "25,6%",
            "2024/2/29",
            "پينځنۍ د 2024 د فېبروري 29",
            "1,2M",
        ),
    ] {
        let l = Locale::get(culture);
        assert_eq!(l.name, culture);
        let f = |v, s| format(v, s, l).unwrap_or_default();
        assert_eq!(
            [
                f(Value::Number(-1_234_567.891), "#,0.00"),
                f(Value::Number(-1_234_567.891), "Currency"),
                percent(0.256, 1, 1, l),
                f(Value::Date(day), "Short Date"),
                f(Value::Date(day), "Long Date"),
                with_unit(1_200_000.0, Unit::Millions, 1, l),
            ],
            [number, currency, pct, short, long, million],
            "{culture}"
        );
    }
}

/// The words beside a number shown in millions are worth a million: those of a language that counts by hundreds of
/// thousands (`15 लाख` for 1.5 million) are not taken for them.
#[test]
fn a_count_by_lakhs_gives_no_word_for_a_million() {
    use display::{Unit, with_unit};
    for culture in ["hi-IN", "ur-PK"] {
        let l = Locale::get(culture);
        let shown = |x: f64, u: Unit| with_unit(x, u, 1, l);
        assert_eq!(shown(1_200_000.0, Unit::Millions), "1.2M", "{culture}");
        assert_eq!(shown(1.5e12, Unit::Trillions), "1.5T", "{culture}");
    }
}

/// Thai writes the years of the Buddhist era, in every pattern but the sortable ones, and reads
/// them back; a Gregorian year stays one.
#[test]
fn thai_years_are_of_the_buddhist_era() {
    let th = Locale::get("th-TH");
    let day = calendar::serial_from_civil(2024, 2, 29) as f64;
    let vb = |f: &str| vb::format_date(day, f, th).unwrap_or_default();
    assert_eq!(vb("yyyy-mm-dd"), "2567-02-29");
    assert_eq!(vb("yy"), "67");
    // the day of the year is not a year
    assert_eq!(vb("y"), "60");
    let p = datefmt::DateParts::from_serial(day).unwrap();
    assert_eq!(datefmt::format(&p, "yyyy", th), "2567");
    assert_eq!(datefmt::format(&p, "s", th), "2024-02-29T00:00:00");
    assert_eq!(th.gregorian_year(2567), 2024);
    assert_eq!(th.gregorian_year(2024), 2024);
    assert_eq!(th.gregorian_year(9999), 9999);
    assert_eq!(th.two_digit_year(67), 2024);
    let us = Locale::en_us();
    assert_eq!(us.gregorian_year(2567), 2567);
    assert_eq!(us.two_digit_year(24), 2024);
    assert_eq!(us.two_digit_year(49), 2049);
    assert_eq!(us.two_digit_year(50), 1950);
    assert_eq!(us.two_digit_year(93), 1993);
}

/// An Arabic country without data of its own takes the first Arabic culture, not English.
#[test]
fn arabic_hebrew_and_persian_are_found_by_their_language() {
    for (name, want, lcid) in [
        ("ar", "ar-SA", 1025),
        ("ar-KW", "ar-SA", 1025),
        ("ar-EG", "ar-EG", 3073),
        ("he", "he-IL", 1037),
        ("fa", "fa-IR", 1065),
        ("ur-IN", "ur-PK", 1056),
        ("ps", "ps-AF", 1123),
    ] {
        assert_eq!(Locale::get(name).name, want, "{name}");
        assert_eq!(lcid::lcid(name), Some(lcid), "{name}");
    }
}

/// The two scripts of Serbian are two cultures; a name without a script stays Latin, as before.
#[test]
fn serbian_is_found_by_its_script() {
    for (name, want, lcid) in [
        ("sr-Cyrl-RS", "sr-Cyrl-RS", 10266),
        ("sr-Cyrl-ME", "sr-Cyrl-RS", 10266),
        ("sr_cyrl", "sr-Cyrl-RS", 10266),
        ("sr-Latn-ME", "sr-Latn-RS", 9242),
        ("sr-RS", "sr-Latn-RS", 9242),
        ("sr", "sr-Latn-RS", 9242),
    ] {
        assert_eq!(Locale::get(name).name, want, "{name}");
        assert_eq!(lcid::lcid(name), Some(lcid), "{name}");
    }
}

/// A whole number of 19 digits is written with all of them (a double holds 15 to 17); a format that
/// scales it, or shows it in scientific notation, goes by the double.
#[test]
fn a_whole_number_keeps_its_digits() {
    use crate::vb::{Value, format, format_ungrouped};
    let us = crate::Locale::en_us();
    let n = 1_234_567_890_123_456_789;
    let f = |n: i64, f: &str| format(Value::Whole(n), f, us).unwrap();
    assert_eq!(f(n, ""), "1234567890123456789");
    assert_eq!(f(-n, "General Number"), "-1234567890123456789");
    assert_eq!(f(n, "0"), "1234567890123456789");
    assert_eq!(f(-n, "#,0.00"), "-1,234,567,890,123,456,789.00");
    assert_eq!(f(-n, "0;(0)"), "(1234567890123456789)");
    assert_eq!(f(n, "Standard"), "1,234,567,890,123,456,789.00");
    assert_eq!(f(n, "Currency"), "$1,234,567,890,123,456,789.00");
    assert_eq!(f(i64::MIN, "0"), "-9223372036854775808");
    let plain = format_ungrouped(Value::Whole(n), "#,0", us);
    assert_eq!(plain.as_deref(), Some("1234567890123456789"));
    // the same text as the number's otherwise
    for (n, s) in [
        (0, "#"),
        (0, "0;(0);\"zero\""),
        (-5, "0;(0)"),
        (12, "0.00%"),
        (1_234_567, "#,0,\"K\""),
        (n, "0.00E+00"),
        (n, "#,0,,\"M\""),
        (45_000, "yyyy-mm-dd"),
        (1, "Yes/No"),
    ] {
        assert_eq!(
            format(Value::Whole(n), s, us),
            format(Value::Number(n as f64), s, us),
            "{n} {s}"
        );
    }
}

/// What a format is said not to read of a moment changes nothing of what it writes.
#[test]
fn a_format_reads_the_day_or_the_time_it_says() {
    let us = Locale::get("en-US");
    let read = |f| vb::moment_reads(f);
    assert_eq!(read("yyyy-mm"), (true, false));
    assert_eq!(read("hh:mm"), (false, true));
    assert_eq!(read("h:nn AM/PM"), (false, true));
    assert_eq!((read("mm:ss"), read("dd hh")), ((false, true), (true, true)));
    let tokens = [
        "y", "yy", "yyyy", "yyyyy", "m", "mm", "mmm", "mmmm", "mmmmm", "d", "dd", "ddd", "dddd", "ddddd",
        "dddddd", "h", "hh", "n", "nn", "s", "ss", "q", "w", "ww", "c", "t", "ttttt", "AM/PM", "a/p", "ampm",
        "a", " ", ":", "\\h", "\"dh\"", ";", "/", "0",
    ];
    let mut formats: Vec<String> = [
        "Long Date",
        "short date",
        "Medium Date",
        "Long Time",
        "Medium Time",
        "Short Time",
    ]
    .iter()
    .chain(&[
        "General Date",
        "",
        "Fixed",
        "Yes/No",
        "Standard",
        "Currency",
        "Scientific",
        "On/Off",
    ])
    .map(|f| f.to_string())
    .collect();
    for a in tokens {
        for b in tokens {
            formats.extend(["", ":", " am/pm "].iter().map(|with| format!("{a}{with}{b}")));
            formats.extend(["h", "s", "m", "d"].iter().map(|c| format!("{a}{b}{c}")));
        }
    }
    let days = [45_291.0, 45_356.0, 1.0, 60.0];
    let seconds = [0.0, 1.0, 59.0, 3_599.0, 43_200.0, 50_829.0, 86_399.0];
    let (mut one, mut wrong) = (0, Vec::new());
    for f in &formats {
        let write = |day: f64, second: f64| vb::format(vb::Value::Date(day + second / 86_400.0), f, us);
        let (day, time) = vb::moment_reads(f);
        one += usize::from(day != time);
        let same_day = |d: &f64| seconds.iter().all(|s| write(*d, *s) == write(*d, 0.0));
        let same_time = |s: &f64| days.iter().all(|d| write(*d, *s) == write(1.0, *s));
        if !time && !days.iter().all(same_day) || !day && !seconds.iter().all(same_time) {
            wrong.push(f);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    assert!(one > formats.len() / 4, "{one} of {}", formats.len());
}
