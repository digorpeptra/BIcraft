//! The fast reading of `#table` literals (`fastliteral.rs`) against the evaluator: generated
//! literals of every type it takes, whole and damaged, must give the evaluator's table wherever the
//! fast path answers, and be left to the evaluator where that one fails.

use super::tests_fastexcel::Rng;
use super::*;

const TYPES: [&str; 7] = [
    "text",
    "Int64.Type",
    "number",
    "Currency.Type",
    "date",
    "datetime",
    "logical",
];

fn cell(rng: &mut Rng, ty: &str) -> String {
    let own: &[&str] = match ty {
        "text" => &[
            r#""""#,
            r#""Lyon""#,
            r#""lyon ""#,
            r##""a ""b"" #(lf)#(tab)#(cr)#(#)(x) # é #(00E9)#(0001F600)""##,
            r##""#""##,
        ],
        "Int64.Type" => &[
            "0",
            "-0",
            "-17",
            "999999999999999",
            "1234567890123456789",
            "-9223372036854775808",
            "1e3",
        ],
        "number" => &[
            "0.0",
            "-0.0",
            "1.5",
            "-2.25e-7",
            "1e300",
            "0.1234567890123456789",
            "#nan",
            "-#infinity",
            "12",
        ],
        "Currency.Type" => &["1.5", "-0.0001", "922337203685477.5807", "2.00005", "-3"],
        "date" => &["#date(2024, 2, 29)", "#date(1899, 12, 30)", "#date( 1,1 ,1)"],
        "datetime" => &[
            "#datetime(2024, 2, 29, 23, 59, 59.999)",
            "#datetime(1899, 12, 29, 6, 0, 0)",
            // under a millisecond: M counts it, the model's column drops it
            "#datetime(2024, 1, 1, 0, 0, 0.0006)",
            "#datetime(1899, 12, 29, 23, 59, 59.9999999)",
            "#datetime(2024, 12, 31, 23, 59, 59.99999999)",
            "#date(2024, 1, 1)",
        ],
        _ => &["true", "false"],
    };
    match rng.below(8) {
        0 => "null".into(),
        _ => rng.pick(own).into(),
    }
}

fn literal(rng: &mut Rng) -> String {
    let types: Vec<&str> = (0..1 + rng.below(4)).map(|_| rng.pick(&TYPES)).collect();
    let header: Vec<String> = types
        .iter()
        .enumerate()
        .map(|(i, t)| format!("#\"c \"\"{i}\" = {t}"))
        .collect();
    let rows: Vec<String> = (0..rng.below(6))
        .map(|_| {
            let cells: Vec<String> = types.iter().map(|t| cell(rng, t)).collect();
            format!("{{{}}}", cells.join(", "))
        })
        .collect();
    format!(
        "let\n    Source = #table(type table [{}], {{\n        {}\n    }})\nin\n    Source",
        header.join(", "),
        rows.join(",\n        ")
    )
}

/// Whether the fast path answers for `text`, its answer the evaluator's.
fn same(text: &str, opts: &SourceOptions) -> bool {
    let slow = evaluate_with(text, opts, false);
    for packed in [false, true] {
        let Some(fast) = fastliteral::load(text, opts, packed) else {
            return false;
        };
        let (fast, slow) = (fast.and_then(crate::Chunk::into_table), &slow);
        // a NaN is not equal to itself
        assert_eq!(format!("{fast:?}"), format!("{slow:?}"), "{text}");
    }
    true
}

#[test]
fn table_literals_are_read_as_the_evaluator_reads_them() {
    let opts = SourceOptions::default();
    let mut rng = Rng(0x51_7e_a1);
    let mut damaged = 0;
    for _ in 0..1_500 {
        let text = literal(&mut rng);
        assert!(same(&text, &opts), "left to the evaluator: {text}");
        // a few characters lost, doubled or put elsewhere
        let mut chars: Vec<char> = text.chars().collect();
        for _ in 0..1 + rng.below(2) {
            let (from, to) = (rng.below(chars.len()), rng.below(chars.len()));
            match rng.below(3) {
                0 => drop(chars.remove(from)),
                1 => chars.insert(to, chars[from]),
                _ => chars.swap(from, to),
            }
        }
        damaged += usize::from(same(&chars.iter().collect::<String>(), &opts));
    }
    assert!(damaged > 100, "{damaged} damaged literals read");
}

#[test]
fn a_literal_past_a_cap_or_of_another_form_is_the_evaluators() {
    let two = "let Source = #table(type table [a = text], {{\"long\"}, {\"b\"}}) in Source";
    let two = &two.replace("a =", "#\"a\" =");
    let taken = |text: &str, change: &dyn Fn(&mut SourceOptions)| {
        let mut opts = SourceOptions::default();
        change(&mut opts);
        same(text, &opts)
    };
    assert!(taken(two, &|_| {}));
    assert!(!taken(two, &|o| o.limits.max_rows = 1));
    assert!(!taken(two, &|o| o.limits.max_cell_bytes = 3));
    assert!(!taken(two, &|o| o.limits.max_steps = 10));
    // a query that takes a type's name, and one the lexer refuses at once
    let shared = |name: &str, m: &str| vec![(name.to_string(), m.to_string())];
    assert!(!taken(two, &|o| o.shared = shared("Int64.Type", "type text")));
    assert!(taken(two, &|o| o.shared = shared("Other", "1 +")));
    for other in [
        "let Source = #table({\"a\"}, {{1}}) in Source",
        "let Source = #table(type table [#\"a\" = text, #\"a\" = text], {{\"x\", \"y\"}}) in Source",
        "let Source = #table(type table [#\"a\" = Int64.Type], {{1.5}}) in Source",
        "let Source = #table(type table [#\"a\" = text], {{1}}) in Source",
        "let Source = #table(type table [#\"a\" = date], {{#date(2023, 2, 29)}}) in Source",
        "let Source = #table(type table [#\"a\" = text], {{\"x\", \"y\"}}) in Source",
        "let Source = #table(type table [#\"a\" = text], {{\"x\"}}), T = Source in T",
    ] {
        assert!(!taken(other, &|_| {}), "{other}");
    }
}
