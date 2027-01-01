//! Fuzz smoke test: mutated format strings and texts (a model's `formatString`, the cells a
//! culture reads) must give a text, a number or none, never a panic, a hang or an unbounded
//! result. Mirrors the `format_strings` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

use bicraft_locale::{Locale, datefmt, lcid, parse, vb};

/// The first eight bytes are a number, the next the culture, the rest the format or the text
/// (shared logic with the fuzz target).
fn exercise(data: &[u8]) {
    let Some((head, rest)) = data.split_first_chunk::<8>() else {
        return;
    };
    let x = f64::from_le_bytes(*head);
    let Some((c, rest)) = rest.split_first() else {
        return;
    };
    let all = Locale::all();
    let Some(loc) = all.get(usize::from(*c) % all.len()) else {
        return;
    };
    let text = String::from_utf8_lossy(rest);
    let _ = parse::value(&text, loc);
    let _ = lcid(&text);
    let _ = Locale::find(&text);
    let _ = vb::is_date_format(&text);
    for v in [
        vb::Value::Number(x),
        vb::Value::Text(&text),
        vb::Value::Bool(true),
    ] {
        for s in [vb::format(v, &text, loc), vb::format_ungrouped(v, &text, loc)]
            .into_iter()
            .flatten()
        {
            assert!(s.len() < 1 << 20, "{} bytes from one format", s.len());
        }
    }
    let _ = vb::format_date(x, &text, loc);
    let _ = vb::format_number(x, &text, loc);
    if let Some(p) = datefmt::DateParts::from_serial(x) {
        let _ = datefmt::format(&p, &text, loc);
    }
}

#[test]
fn format_strings() {
    let formats = [
        "#,0.00;(#,0.00);\"zero\"",
        "0.0%;-0.0%;0.0%",
        "General Date",
        "dddd, d mmmm yyyy hh:nn:ss AM/PM",
        "yyyy-MM-dd'T'HH:mm:ss.fff",
        "\\$#,0,,.0\"M\"",
        "0.00E+00",
        "1 234,56 €",
        "31/12/2026 23:59",
        "Currency",
        "[$-40C]d mmm",
    ];
    let numbers = [
        0.0,
        -1234.5678,
        46_027.75,
        1e300,
        f64::NAN,
        -657_434.0,
        2_958_465.999_99,
    ];
    let seeds: Vec<Vec<u8>> = formats
        .iter()
        .zip(numbers.iter().cycle())
        .enumerate()
        .map(|(i, (f, x))| {
            let mut b = x.to_le_bytes().to_vec();
            b.push((i * 17) as u8);
            b.extend_from_slice(f.as_bytes());
            b
        })
        .collect();
    let dict: &[&[u8]] = &[
        b"#",
        b"0",
        b",",
        b".",
        b";",
        b"%",
        b"E+0",
        b"\"",
        b"\\",
        b"yyyy",
        b"dddd",
        b"AM/PM",
        b"nn",
        b"[",
        b"'",
        b"0000000000000000",
        b"\xc3\xa9",
    ];
    smoke::run("format_strings", &seeds, dict, 40_000, exercise);
}
