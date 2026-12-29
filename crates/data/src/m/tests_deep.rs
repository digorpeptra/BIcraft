//! What a query makes as deep as it likes: values one in another, and expressions as high as they are long. Each is tried on a
//! small stack: what calls itself for each level ends the program there, where a test only says that it failed.

use super::parser::parse;
use super::value::Value;
use super::*;

/// Half of what the smallest thread of a Windows program has.
fn on_a_small_stack(f: impl FnOnce() + Send + 'static) {
    let t = std::thread::Builder::new().stack_size(512 << 10).spawn(f);
    if let Err(e) = t.unwrap().join() {
        std::panic::resume_unwind(e);
    }
}

fn value(text: &str) -> Value {
    let opts = SourceOptions::default();
    let e = parse(text, &opts.limits).unwrap();
    let mut interp = eval::Interp::new(&opts, Vec::new());
    match interp.eval(&e, &None) {
        Ok(v) => v,
        Err(e) => panic!("{text}: {}", flow_error(e)),
    }
}

/// How many levels.
const DEEP: usize = 40_000;

fn nested(first: &str, level: &str) -> String {
    format!("List.Accumulate({{1..{DEEP}}}, {first}, (s, _) => {level})")
}

#[test]
fn values_one_in_another_do_not_fill_the_stack() {
    on_a_small_stack(|| {
        for (first, level) in [
            ("null", "{s}"),
            ("null", "[a = s]"),
            ("null", "#table({\"a\"}, {{s}})"),
            ("null", "Table.FromRows({{s}}, {\"a\"})"),
            ("null", "(x) => s"),
            ("null", "let a = s in each a"),
            ("null", "try error [Reason = \"a\", Message = \"b\", Detail = s]"),
            ("null", "1 meta [a = s]"),
            ("null", "Function.From(type function () as any, each s)"),
            ("type number", "type {s}"),
            ("type number", "type [a = s]"),
            ("type number", "type table [a = s]"),
            ("type number", "type number meta [a = s]"),
            // (several kinds in turn)
            ("null", "{[a = #table({\"a\"}, {{each s}})]}"),
        ] {
            let v = value(&nested(first, level));
            assert!(!matches!(v, Value::Null), "{level}");
            drop(v);
        }
    });
}

#[test]
fn values_one_in_another_are_compared() {
    on_a_small_stack(|| {
        for level in ["{s}", "[a = s]", "#table({\"a\"}, {{s}})"] {
            let (one, other) = (nested("1", level), nested("2", level));
            for (a, b, same) in [(&one, &one, true), (&one, &other, false)] {
                for made in [
                    "a = b",
                    "List.Contains({a}, b)",
                    "List.Count(List.Distinct({a, b})) = 1",
                    "Table.RowCount(Table.Distinct(#table({\"c\"}, {{a}, {b}}))) = 1",
                ] {
                    let v = value(&format!("let a = {a}, b = {b} in {made}"));
                    assert!(matches!(v, Value::Logical(x) if x == same), "{level}: {made}");
                }
            }
        }
    });
}

/// An expression of `n` operators or steps, each on the one before.
fn chains(n: usize) -> Vec<String> {
    [
        ("1", " + 1"),
        ("\"a\"", " & \"b\""),
        ("true", " and true"),
        ("[a = 1]", "[a]?"),
        ("f", "()"),
        ("{1}", "{0}?"),
        ("1", " as any"),
        ("1", " is any"),
        ("1", " meta []"),
    ]
    .iter()
    .map(|(first, next)| format!("{first}{}", next.repeat(n)))
    .collect()
}

/// Everything that reads the text of a query without evaluating it.
fn read(text: &str) {
    let limits = Limits::default();
    let _ = steps::steps(text, &limits);
    let _ = lineage::trace(text, "a", None, &limits);
    let _ = signature::function_parameters(text, &limits);
    let _ = transform_parse::settings(text, &limits);
    let _ = analyze(text, &limits);
    let _ = format(text, &FormatOptions::default(), &limits);
}

/// Text pieces joined by thousands (`"SELECT " & #(lf) & …`) are read whatever the stack of the thread that asks.
#[test]
fn expressions_as_high_as_they_are_long_are_read_on_a_small_stack() {
    on_a_small_stack(|| {
        // (the longest read where they are, then on a thread with a larger stack)
        for n in [SHORT / 2 - 8, 60_000] {
            for text in chains(n) {
                read(&text);
            }
        }
        let limits = Limits::default();
        let long = "1".to_string() + &" + 1".repeat(60_000);
        assert_eq!(steps::steps(&long, &limits).unwrap().steps.len(), 1);
        let function = signature::function_parameters(&format!("(x) => {long}"), &limits);
        assert_eq!(function.unwrap().len(), 1);
    });
}

/// Refused before the end of the largest stack.
#[test]
fn expressions_higher_than_the_largest_stack_are_refused_in_words() {
    for (first, next) in [("1", "+1"), ("f", "()"), ("[a = 1]", "[a]")] {
        for (n, fits) in [(240_000, true), (1_000_000, false)] {
            let text = format!("{first}{}", next.repeat(n));
            let limits = Limits::default();
            let refused = analyze(&text, &limits).syntax.map(|e| e.message);
            assert_eq!(refused.is_none(), fits, "{next}: {refused:?}");
            let e = load_m(&text, &limits).unwrap_err().to_string();
            let why = if fits { "nested deeper" } else { "one on another" };
            assert!(e.contains(why), "{next}: {e}");
            let e = steps::steps(&text, &limits);
            assert_eq!(e.is_ok(), fits, "{next}: {e:?}");
        }
    }
    // each chain in the first operand of the next
    let mut text = "1".to_string();
    for _ in 0..20 {
        text = format!("({text}{})", "+1".repeat(20_000));
    }
    let e = parse_on_the_thread(&text).unwrap_err().to_string();
    assert!(e.contains("one on another"), "{e}");
    // one beside another is no higher than each
    let one = format!("1{}", "+1".repeat(20_000));
    parse_on_the_thread(&format!("{{{}}}", vec![one; 20].join(", "))).unwrap();
}

fn parse_on_the_thread(text: &str) -> Result<(), Error> {
    with_room(text, || parse(text, &Limits::default()).map(drop))
}
