//! Expressions computed for the values of a part of a column: codes whose parts have unequal lengths, texts without the
//! mark or not ASCII, blanks, moments next to where a second, a day or the calendar turns.

use serde_json::json;

use super::super::super::super::super::V;
use super::super::super::super::super::same_tests::{EXACT, apart as differ, reference};
use super::super::super::super::super::storage_fuzz::Rng;
use super::super::super::super::super::text::{format_value, seconds_into};
use super::super::super::super::tests::{as_the_reference, by_blocks, ways_are_counted};
use super::super::PASSES;
use super::{PARTED, Range, Shape, told, told_by};
use crate::Session;
use crate::tempdir::TempDir;

/// A table of `rows` rows whose codes have parts of the lengths `uneven` says (`false`: the same in every text), imported,
/// then saved and opened again when there is a `folder`.
fn session(rows: usize, uneven: bool, folder: Option<&TempDir>) -> Session {
    let rows: Vec<String> = (0..rows)
        .map(|i| {
            let long = |k: usize| {
                if uneven {
                    "x".repeat(i * k % 4)
                } else {
                    "xx".into()
                }
            };
            let code = match i % 47 {
                0 => "null".to_string(),
                1 if uneven => format!("\"Éa_{}_b_{i}\"", i % 3),
                2 => format!("\"plain {}\"", i % 5),
                3 => format!("\"l{}_too_many_marks_{i}\"", i % 2),
                4 if uneven => format!("\"__{}_{i}\"", i % 3),
                _ => format!(
                    "\"{}{:02}{}_{}{}_{}_{i}\"",
                    if i % 5 == 0 { "l" } else { "L" },
                    i % 7,
                    long(3),
                    long(5),
                    ["T1", "GT", "TP"][i / 7 % 3],
                    2010 + i / 11 % 9
                ),
            };
            // (halves and thousandths of a second near its turn, the last second of a day, days before 1900)
            let day = [43_831, 43_832, 43_890, 1, 0, -3, 45_291][i % 7];
            let second = [0, 1, 3_599, 43_200, 50_399, 86_398, 86_399][i / 7 % 7];
            let part = [0.0, 0.25, 0.4996, 0.5, 0.7, 0.9996][i / 49 % 6];
            let at = match i % 53 {
                0 => "null".to_string(),
                _ => format!(
                    "#datetime(1899, 12, 30, 0, 0, 0) + #duration({day}, 0, 0, {})",
                    f64::from(second) + part + (i % 60) as f64 / 1e5
                ),
            };
            // (no mark, and nearly as many values as rows: their beginnings and ends are few)
            let name = format!(
                "{} n° {:05}{}",
                ["né", "Né", "ab"][i / 300 % 3],
                i * 7919 % 100_000,
                "a".repeat(i % 2)
            );
            // (letters that are not ASCII around two marks, one of them twice; a wide one, which a search takes for the narrow one)
            let path = match i % 61 {
                0 => format!("né－/x-{i}/"),
                1 => format!("e\u{301}/b-{i}/z"),
                _ => format!(
                    "{}/{}-{}{i}/é",
                    ["né", "ωψ", "ab", "É"][i / 7 % 4],
                    "ö".repeat(i / 5 % 3),
                    ["ß", "t", "Ω"][i / 3 % 3]
                ),
            };
            format!(
                "{{{code}, \"{name}\", \"{path}\", {at}, {}, {}}}",
                i * 37 % 600,
                i % 4
            )
        })
        .collect();
    let m = format!(
        "#table(type table [Code = text, Name = text, Path = text, At = datetime, Size = Int64.Type, A = Int64.Type], {{{}}})",
        rows.join(", ")
    );
    let mut s = Session::new();
    let mut run = |id: &str, p: serde_json::Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    };
    run("model.new", json!({"name": "M", "culture": "en-US"}));
    run("table.import", json!({"name": "T", "m": m}));
    if let Some(folder) = folder {
        let path = folder
            .join(if uneven { "uneven.pbix" } else { "even.pbix" })
            .display()
            .to_string();
        run("report.new", json!({}));
        run("file.save_as", json!({"path": path}));
        run("file.open", json!({"path": path}));
    }
    s
}

/// A place in the code: a number, or one told by its marks or its length.
fn place(r: &mut Rng) -> String {
    match r.below(6) {
        0 => "SEARCH(\"_\", T[Code], 1, 1)".into(),
        1 => "FIND(\"_\", T[Code], SEARCH(\"_\", T[Code], 1, 1) + 1, 3)".into(),
        2 => format!("MAX(LEN(T[Code]) - {}, 1)", r.below(5)),
        3 => "IF(LEN(T[Code]) > 12, 2, 5)".into(),
        _ => format!("{}", 1 + r.below(8)),
    }
}

fn piece(r: &mut Rng) -> String {
    let k = r.below(7);
    match r.below(11) {
        9 => "LEN(T[Code])".into(),
        10 => format!("IF(LEN(T[Code]) > {k} + 6, \"long\", REPT(\"x\", LEN(T[Code])))"),
        0 | 1 => format!("LEFT(T[Code], {k})"),
        2 => format!("RIGHT(T[Code], {k})"),
        3 => format!("LEFT(T[Code], {} - 1)", place(r)),
        4 => format!("MID(T[Code], {} + 1, {k})", place(r)),
        5 => format!("MID(T[Code], {}, {k})", place(r)),
        6 => "VAR c = T[Code] VAR a = SEARCH(\"_\", c, 1, 1) VAR b = SEARCH(\"_\", c, a + 1, a + 1) \
              RETURN MID(c, a + 1, b - a - 1)"
            .into(),
        7 => format!(
            "IF(LEFT(T[Code], 1) = \"l\", MID(T[Code], {}, 2), \"none\")",
            place(r)
        ),
        _ => format!("LEFT(T[Code], {k}) & \"/\" & {}", place(r)),
    }
}

fn moment(r: &mut Rng) -> String {
    let part = *r.pick(&[
        "HOUR", "MINUTE", "SECOND", "YEAR", "QUARTER", "MONTH", "DAY", "WEEKDAY", "WEEKNUM",
    ]);
    let format = *r.pick(&[
        "yyyy-MM",
        "dd mmm yyyy",
        "dddd",
        "hh:mm",
        "h:nn AM/PM",
        "hh:mm:ss",
        "mm:ss",
        "Short Date",
        "Long Time",
        "c",
        "q yy",
        "\"\"h\"\" ss",
        "ampm h",
        "",
        "w ww",
        "y",
        "yyyy hh",
        "m",
    ]);
    match r.below(5) {
        0 | 1 => format!("{part}(T[At])"),
        2 | 3 => format!("FORMAT(T[At], \"{format}\")"),
        _ => format!(
            "SWITCH(TRUE(), ISBLANK(T[At]), \"none\", {part}(T[At]) < 6, \"low\", {part}(T[At]) < 18, \"mid\", \"high\")"
        ),
    }
}

/// What is asked of a table by its parts is what the general evaluator says: grouped, filtered, added up.
fn compared(s: &mut Session, seed: u64, asked: usize) -> (usize, usize) {
    let mut r = Rng(seed);
    let mut wrong = Vec::new();
    PASSES.with(|p| p.set(0));
    let mut parted = 0;
    for _ in 0..asked {
        let key = |r: &mut Rng| match r.below(10) {
            0..=4 => piece(r),
            5 => piece(r).replace("T[Code]", "T[Name]"),
            6 => {
                let x = piece(r).replace("T[Code]", "T[Path]");
                x.replace("\"_\"", r.pick::<&str>(&["\"-\"", "\"/\""]))
            }
            _ => moment(r),
        };
        let (g0, g1) = (
            key(&mut r),
            if r.chance(30) { key(&mut r) } else { "T[A]".into() },
        );
        let kept = match r.below(5) {
            0 => format!("FILTER(T, ({g1}) = ({g0}))"),
            1 => "FILTER(T, MID(T[Code], SEARCH(\"_\", T[Code], 1, 1) + 1, 2) IN {\"GT\", \"xT\", \"xx\"})"
                .into(),
            2 => "FILTER(T, HOUR(T[At]) >= 12)".into(),
            _ => "T".into(),
        };
        let v = *r.pick(&["T[Size]", "HOUR(T[At]) + 1", "LEN(LEFT(T[Code], 3))"]);
        let q = format!(
            "DEFINE VAR p = SELECTCOLUMNS({kept}, \"g0\", {g0}, \"g1\", {g1}, \"n\", 1, \"v\", {v}) EVALUATE GROUPBY(p, {}, \
             \"k\", SUMX(CURRENTGROUP(), [n]), \"a\", {}(CURRENTGROUP(), [v]))",
            r.pick(&["[g0]", "[g0]", "[g0], [g1]"]),
            r.pick(&["SUMX", "AVERAGEX", "MAXX", "COUNTX"])
        );
        s.execute("dax.clear_cache", &json!({})).unwrap();
        PARTED.with(|p| p.set(0));
        let (got, why) = by_blocks(s, &q);
        parted += usize::from(PARTED.with(std::cell::Cell::get) > 0);
        let want = reference(s, &q);
        if why.is_some() || !as_the_reference(&want, &got, false) {
            wrong.push(format!("{q}\n  {why:?} {:?}", differ(&want, &got, EXACT)));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(3)].join("\n\n")
    );
    (parted, PASSES.with(std::cell::Cell::get))
}

#[test]
fn parts_of_columns_answer_as_the_general_evaluator() {
    let given = |name: &str| std::env::var(name).ok().and_then(|s| s.parse::<u64>().ok());
    let seed = given("BICRAFT_FUZZ_SEED");
    let asked = given("BICRAFT_FUZZ_CASES").unwrap_or(240) as usize / 4;
    let seed = seed.unwrap_or(0x0911_0001);
    let folder = TempDir::new("column-parts");
    for (uneven, folder) in [
        (false, None),
        (true, None),
        (false, Some(&folder)),
        (true, Some(&folder)),
    ] {
        let mut s = session(given("BICRAFT_FUZZ_ROWS").unwrap_or(900) as usize, uneven, folder);
        let (parted, passes) = compared(&mut s, seed, asked);
        println!(
            "uneven {uneven}, saved {}: {parted} by parts, {passes} in one pass, of {asked}",
            folder.is_some()
        );
        assert!(parted * 4 > asked || !ways_are_counted(), "{parted}");
    }
}

/// How long a text is needs neither a mark in the texts nor the texts: a number held for each row says it.
#[test]
fn lengths_of_texts_are_told_by_a_part() {
    let mut s = session(900, true, None);
    for (length, taken) in [("LEN(T[Name])", true), ("LEN(TRIM(T[Name]))", false)] {
        let q = format!(
            "DEFINE VAR p = SELECTCOLUMNS(T, \"g\", {length}, \"n\", 1) EVALUATE GROUPBY(p, [g], \"k\", SUMX(CURRENTGROUP(), [n]))"
        );
        s.execute("dax.clear_cache", &json!({})).unwrap();
        PARTED.with(|p| p.set(0));
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert_eq!(PARTED.with(std::cell::Cell::get) > 0, taken, "{q}");
        assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
    }
}

/// A column is cut at the mark its texts have most and at one other that is asked for, though its letters are not ASCII; a wide
/// dash is one for `SEARCH` and none for `FIND`.
#[test]
fn texts_are_cut_at_two_marks_among_letters_of_any_script() {
    let mut s = session(900, true, None);
    for (piece, taken) in [
        ("MID(T[Path], SEARCH(\"/\", T[Path], 1, 1) + 1, 1)", true),
        ("MID(T[Path], SEARCH(\"-\", T[Path], 1, 1) + 1, 1)", true),
        ("MID(T[Path], FIND(\"-\", T[Path], 1, 1) + 1, 1)", true),
        ("MID(T[Path], SEARCH(\"+\", T[Path], 1, 1) + 1, 1)", false),
    ] {
        let q = format!(
            "DEFINE VAR p = SELECTCOLUMNS(T, \"g\", {piece}, \"n\", 1) EVALUATE GROUPBY(p, [g], \"k\", SUMX(CURRENTGROUP(), [n]))"
        );
        s.execute("dax.clear_cache", &json!({})).unwrap();
        PARTED.with(|p| p.set(0));
        let (got, why) = by_blocks(&mut s, &q);
        assert_eq!(why, None, "{q}");
        assert_eq!(PARTED.with(std::cell::Cell::get) > 0, taken, "{q}");
        assert!(as_the_reference(&reference(&mut s, &q), &got, false), "{q}");
    }
}

/// The numbers a moment has are those of what writes it and of what takes it apart, also where they do not agree.
#[test]
fn a_moment_is_told_by_its_day_and_its_second() {
    let days = [1.0, 2.0, 60.0, 45_678.0, 2_958_464.0];
    let turns = [0.0, 0.4994, 0.4996, 0.5, 0.9994, 0.9996];
    let written = |x: f64| {
        let loc = bicraft_locale::Locale::en_us();
        format_value(&V::Date(x), "yyyy-mm-dd hh:nn:ss", loc).unwrap()
    };
    let mut both = [0usize; 2];
    for day in days {
        for second in [0.0, 59.0, 3_599.0, 43_199.0, 86_399.0] {
            for turn in turns {
                let x: f64 = day + (second + turn) / 86_400.0;
                match told(x) {
                    Some((d, s)) => {
                        assert_eq!(f64::from(d), x.floor(), "{x}");
                        assert_eq!(i64::from(s / 2), seconds_into(x), "{x}");
                        let next = f64::from(s / 2 + s % 2) / 86_400.0;
                        assert_eq!(written(f64::from(d) + next), written(x), "{x}");
                        both[0] += 1;
                    }
                    None => {
                        assert_eq!(written(x), written(day + 1.0), "{x}");
                        both[1] += 1;
                    }
                }
            }
        }
    }
    assert!(both[0] > 0 && both[1] > 0, "{both:?}");
    assert!(
        [0.5, -3.25, 2_958_466.0, f64::NAN]
            .into_iter()
            .all(|x| told(x).is_none())
    );
}

/// A place is one of a part only where every length of the others leaves it there.
#[test]
fn lengths_say_which_parts_are_read() {
    let of = |lens: &[Vec<u32>], range: fn(&[u32]) -> Range, parts: &[usize]| {
        let shapes: Vec<Shape<'_>> = lens
            .iter()
            .map(|l| Shape {
                lens: l,
                pieces: vec![range(l)],
                lengths: Vec::new(),
            })
            .collect();
        told_by(&shapes, &[true, true, false], &parts.iter().copied().collect())
    };
    let uneven = [vec![4, 2, 3], vec![2, 2, 3], vec![4, 5, 1]];
    let even = [vec![4, 2, 3], vec![4, 5, 1]];
    // the first two characters, the first three (the mark after a part of two is told by its length), the first four
    assert!(of(&uneven, |_| (0, 2), &[0]));
    assert!(of(&uneven, |_| (0, 3), &[0]));
    assert!(!of(&uneven, |_| (0, 4), &[0]) && of(&uneven, |_| (0, 4), &[0, 1]));
    // what follows the first mark, wherever it is, and at a place
    assert!(of(&uneven, |l| (l[0] + 1, l[0] + 3), &[1]));
    assert!(!of(&uneven, |_| (5, 7), &[1]) && of(&even, |_| (5, 7), &[1]));
}
