//! The forms `written.rs` reads at once against the long way (`convert::any_number`, `any_datetime`,
//! `any_time`), over generated texts in every culture; and the dates other programs write.

use super::convert::{self, CultureInfo};
use super::fastcsv::plain;
use super::tests_fastexcel::Rng;
use super::value::{Facet, Num};
use super::*;

fn digits(rng: &mut Rng, most: usize) -> String {
    (0..rng.below(most + 1))
        .map(|_| char::from(b'0' + if rng.below(3) == 0 { 0 } else { rng.below(10) as u8 }))
        .collect()
}

/// A number as `c` writes it, or nearly.
fn number(rng: &mut Rng, c: &CultureInfo) -> String {
    let mut s = String::from(["", "", "-", "+", "(", " "][rng.below(6)]);
    let symbol = c.loc.pq.currency.symbol;
    if rng.below(5) == 0 {
        s.push_str(symbol);
        s.push_str(["", " ", "\u{a0}"][rng.below(3)]);
    }
    let most = [24, 11, 11, 11, 11, 11, 11, 11][rng.below(8)];
    let whole = digits(rng, most);
    let grouped = rng.below(3) == 0;
    let group = [c.group, c.loc.pq.currency.group, ' ', ','][[0, 0, 0, 0, 1, 2, 3][rng.below(7)]];
    for (i, d) in whole.chars().enumerate() {
        if grouped && i > 0 && (whole.len() - i).is_multiple_of(3) || rng.below(60) == 0 {
            s.push(group);
        }
        s.push(d);
    }
    if rng.below(3) > 0 {
        s.push([c.decimal, c.loc.pq.currency.decimal, '.', ','][[0, 0, 0, 0, 1, 2, 3][rng.below(7)]]);
        let most = [32, 9, 9, 9][rng.below(4)];
        s.push_str(&digits(rng, most));
    }
    if rng.below(8) == 0 {
        s.push(['e', 'E'][rng.below(2)]);
        s.push_str(["", "-", "+"][rng.below(3)]);
        let most = [400, 32, 32, 32, 32][rng.below(5)];
        s.push_str(&rng.below(most).to_string());
    }
    if rng.below(10) == 0 {
        s.push_str(["%", " %", ")", " ", "\u{a0}", "x", "-", "nan"][rng.below(8)]);
    }
    if rng.below(8) == 0 {
        s.push_str(["", " ", "\u{202f}"][rng.below(3)]);
        s.push_str(symbol);
    }
    s
}

/// A date, a time or both, in some program's form.
fn moment(rng: &mut Rng) -> String {
    let (y, m, d) = (1890 + rng.below(220), 1 + rng.below(13), 1 + rng.below(32));
    let sep = ["/", "-", "."][rng.below(3)];
    let mut s = match rng.below(12) {
        0..=2 => format!("{y:04}-{m:02}-{d:02}"),
        3 => format!("{y:04}{m:02}{d:02}"),
        4 => format!("{d}{sep}{m}{sep}{y}"),
        5 => format!("{m:02}{sep}{d:02}{sep}{y}"),
        6 => format!("{y}{sep}{m}{sep}{d}"),
        7 => format!("{d:02}{sep}{m:02}{sep}{:02}", y % 100),
        8 => format!("{m}{sep}{d}{sep}{}", y % 1000),
        9 => format!("{d:02}-{}-{y}", ["Jan", "Feb", "Mar"][rng.below(3)]),
        10 => format!("{m}{sep}{d}/{y}"),
        _ => String::new(),
    };
    if s.is_empty() || rng.below(2) == 0 {
        if !s.is_empty() {
            s.push_str(["T", " ", " ", "  ", "t"][rng.below(5)]);
        }
        let (h, min, sec) = (rng.below(26), rng.below(61), rng.below(61));
        s.push_str(&match rng.below(3) {
            0 => format!("{h}:{min:02}"),
            1 => format!("{h:02}:{min:02}:{sec:02}"),
            _ => format!(
                "{h:02}:{min:02}:{sec:02}{}{}",
                [".", ","][rng.below(2)],
                digits(rng, 9)
            ),
        });
        s.push_str(
            [
                "", "", "", " PM", " AM", "pm", "Z", "+02:00", "-0330", " -03:00", " x", " ",
            ][rng.below(12)],
        );
    }
    s
}

fn same(a: Option<Num>, b: Option<Num>) -> bool {
    match (a, b) {
        (Some(Num::F(x)), Some(Num::F(y))) => x.to_bits() == y.to_bits() || x.is_nan() && y.is_nan(),
        (Some(Num::D(x)), Some(Num::D(y))) => x == y,
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// The value a column of `ty` loads of a number read the long way.
fn loaded(n: Num, ty: &MType) -> Option<CellValue> {
    let v = Value::Number(convert::apply_facet(n, ty.facet).ok()?);
    let declared = column_type(ty).unwrap();
    let cell = cell(&v, declared, true).unwrap();
    let as_is = crate::value::Coercion {
        parse_text: false,
        format_text: false,
    };
    crate::value::coerce(cell, declared.unwrap(), as_is).ok()
}

#[test]
fn forms_read_at_once_are_those_read_the_long_way() {
    let cultures: Vec<CultureInfo> = bicraft_locale::Locale::all()
        .iter()
        .map(|l| CultureInfo::from_name(l.name))
        .collect();
    assert!(cultures.len() > 50);
    let types = [Facet::None, Facet::Int64, Facet::Currency].map(|f| MType::facet(value::Kind::Number, f));
    // rounded at the 28th decimal, nothing but zeros is left after the 15th
    for s in [
        "1.0000000000000002e-15",
        "-1.0000000000000499e-15",
        "0.0000000000071000000000000001",
        "3e-15",
    ] {
        let c = &CultureInfo::from_name("en-US");
        if let Some(n) = c.forms.number(s).and_then(|w| w.num()) {
            assert!(same(Some(n), convert::any_number(s, c)), "{s}: {n:?}");
        }
    }
    let mut rng = Rng(0x51ed_270b_3f2a_9c11);
    let mut read = [0usize; 3];
    for i in 0..400_000 {
        let c = &cultures[i % cultures.len()];
        let s = number(&mut rng, c);
        let any = convert::any_number(&s, c);
        if let Some(w) = c.forms.number(&s) {
            if let Some(n) = w.num() {
                assert!(same(Some(n), any), "{s:?} in {}: {n:?} {any:?}", c.name);
                read[0] += 1;
            }
            for ty in &types {
                let spec = fastcsv::Spec::of(ty).ok().unwrap();
                let Some(v) = plain(&s, &spec, c) else {
                    continue;
                };
                let want = loaded(any.unwrap(), ty);
                let bits = |v: &CellValue| match v {
                    CellValue::Real(x) => Some(x.to_bits()),
                    _ => None,
                };
                assert!(
                    want.as_ref() == Some(&v) && want.as_ref().map(bits) == Some(bits(&v)),
                    "{s:?} in {} as {:?}: {v:?} {want:?}",
                    c.name,
                    ty.facet
                );
            }
        }
        let s = moment(&mut rng);
        if let Some(m) = c.forms.moment(&s) {
            let ticks = m.day * eval::TICKS_PER_DAY + m.time.unwrap_or(0);
            assert_eq!(
                Some((ticks, m.offset)),
                convert::any_datetime(&s, c),
                "{s:?} in {}",
                c.name
            );
            read[1] += 1;
        }
        if let Some(t) = written::time(&s) {
            assert_eq!(Some(t), convert::any_time(&s), "{s:?}");
            read[2] += 1;
        }
    }
    // most of the numbers and a good part of the dates are written plainly
    assert!(
        read[0] > 200_000 && read[1] > 100_000 && read[2] > 5_000,
        "{read:?}"
    );
}

/// What `text` typed as `ty` loads in `culture`.
fn typed(text: &str, ty: &str, culture: &str) -> CellValue {
    let m = format!(
        "Table.TransformColumnTypes(#table({{\"A\"}}, {{{{\"{text}\"}}}}), {{{{\"A\", {ty}}}}}, \"{culture}\")"
    );
    let t = load_m(&m, &Limits::default()).unwrap();
    t.columns()[0].values[0].clone()
}

#[test]
fn dates_as_other_programs_write_them() {
    let day = |y, m, d| CellValue::DateTime(crate::value::ole_date(y, m, d).unwrap() as f64);
    for ty in ["type date", "type datetime"] {
        // SAP, AS/400 and many exports: eight digits
        assert_eq!(typed("20240131", ty, "en-US"), day(2024, 1, 31));
        assert_eq!(typed("20241331", ty, "en-US"), CellValue::Null);
        // a year of two digits, in the culture's order and Windows' hundred years
        assert_eq!(typed("12/31/24", ty, "en-US"), day(2024, 12, 31));
        assert_eq!(typed("31.12.93", ty, "de-DE"), day(1993, 12, 31));
        assert_eq!(typed("31/12/49", ty, "fr-FR"), day(2049, 12, 31));
        assert_eq!(typed("5-Jan-50", ty, "en-US"), day(1950, 1, 5));
        // which one is the year is not known where the year comes first
        assert_eq!(typed("24/12/31", ty, "ja-JP"), CellValue::Null);
    }
    let noon = crate::value::ole_date(2024, 12, 31).unwrap() as f64 + 0.5;
    assert_eq!(
        typed("12/31/24  12:00", "type datetime", "en-US"),
        CellValue::DateTime(noon)
    );
}
