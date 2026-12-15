//! G108: `#shared`, `#sections` and `Expression.Evaluate` (`eval/shared.rs`), and identifier
//! scopes. What they give follows the Microsoft Learn pages of `Expression.Evaluate` and of the M
//! language's sections, and what Power BI Desktop 2.160.1233.0 gave for the probes of
//! `tests/desktop/m_semantics.json` (`names_and_scopes_follow_desktop`); the not-supported
//! functions and the order of the library's fields are BIcraft's.

use super::*;

/// Options whose shared queries are `queries` (name, M).
fn with(queries: &[(&str, &str)]) -> SourceOptions {
    SourceOptions {
        shared: queries
            .iter()
            .map(|(n, m)| (n.to_string(), m.to_string()))
            .collect(),
        ..SourceOptions::default()
    }
}

fn eq_in(opts: &SourceOptions, actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = load_m_with(&e, opts)
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

fn eq(actual: &str, expected: &str) {
    eq_in(&SourceOptions::default(), actual, expected);
}

/// `expr` stops the evaluation with an error containing `why`.
fn refused_in(opts: &SourceOptions, expr: &str, why: &str) {
    let e = format!("#table({{\"A\"}}, {{{{{expr}}}}})");
    let got = load_m_with(&e, opts).map(|_| ()).map_err(|e| e.to_string());
    assert!(got.as_ref().is_err_and(|m| m.contains(why)), "{expr}: {got:?}");
}

const CYCLE: &str = "\"A cyclic reference was encountered during evaluation.\"";

#[test]
fn expression_evaluate_sees_only_its_environment() {
    eq("Expression.Evaluate(\"1 + 1\")", "2");
    eq("Expression.Evaluate(\"x * 2\", [x = 3])", "6");
    // the library is in scope only when the environment gives it
    eq(
        "Expression.Evaluate(\"Upper(\"\"hello\"\")\", [Upper = Text.Upper])",
        "\"HELLO\"",
    );
    eq(
        "(try Expression.Evaluate(\"Text.Upper(\"\"a\"\")\"))[Error][Message]",
        "\"[1,1-1,11] The name 'Text.Upper' does not exist in the current context.\"",
    );
    // every name is checked before the text runs, in a branch never taken too
    eq(
        "(try Expression.Evaluate(\"if false then zz else 1\"))[Error][Message]",
        "\"[1,15-1,17] The name 'zz' does not exist in the current context.\"",
    );
    eq(
        "(try Expression.Evaluate(\"let f = (n) => if n = 0 then 1 else n * f(n - 1) in f(5)\"))[Error][Message]",
        "\"[1,41-1,42] The name 'f' does not exist in the current context.\"",
    );
    // the caller's steps are not in scope; the `#` intrinsics are
    eq(
        "let y = 1 in (try Expression.Evaluate(\"y\", []))[HasError]",
        "true",
    );
    eq(
        "Expression.Evaluate(\"#date(2020, 1, 2)\", [])",
        "#date(2020, 1, 2)",
    );
    // text that does not parse: an Expression.Error placed by the token where parsing stopped
    eq(
        "(try Expression.Evaluate(\"1 +\"))[Error][Reason]",
        "\"Expression.Error\"",
    );
    eq(
        "(try Expression.Evaluate(\"1 +\"))[Error][Message]",
        "\"[1,4-1,4] Token Literal expected.\"",
    );
    eq(
        "(try Expression.Evaluate(\"let x = in x\"))[Error][Message]",
        "\"[1,9-1,11] Token Literal expected.\"",
    );
}

#[test]
fn expression_evaluate_with_shared_reaches_the_library_and_the_queries() {
    let opts = with(&[("Base", "41")]);
    // a query the evaluated one names (here in a step never used) has its value there
    eq_in(
        &opts,
        "let b = Base in Expression.Evaluate(\"Base + 1\", #shared)",
        "42",
    );
    eq_in(
        &opts,
        "let b = Base in Expression.Evaluate(\"Text.Upper(\"\"a\"\") & Text.From(Base)\", #shared)",
        "\"A41\"",
    );
    eq_in(&opts, "Record.Field(#shared, \"Text.Upper\")(\"a\")", "\"A\"");
    eq_in(
        &opts,
        "let b = Base in #shared[Base] + #shared[Order.Descending]",
        "42",
    );
}

#[test]
fn sections_gives_the_queries_of_section1() {
    let opts = with(&[("Q1", "41"), ("Q2", "Q1 + 1")]);
    eq_in(&opts, "Record.FieldNames(#sections)", "{\"Section1\"}");
    eq_in(
        &opts,
        "Record.FieldNames(#sections[Section1])",
        "{\"Q1\", \"Q2\"}",
    );
    eq_in(&opts, "[a = Q2, b = #sections[Section1][Q2]][b]", "42");
    // the document's queries come first in `#shared`, then the library
    eq_in(
        &opts,
        "List.FirstN(Record.FieldNames(#shared), 2)",
        "{\"Q1\", \"Q2\"}",
    );
}

#[test]
fn a_query_reading_itself_through_shared_is_a_cycle() {
    let opts = with(&[
        ("Direct", "#shared[Direct] + 1"),
        ("Evaluated", "Expression.Evaluate(\"Evaluated + 1\", #shared)"),
        ("Sections", "#sections[Section1][Sections]"),
        ("Field", "Record.Field(#shared, \"Field\")"),
    ]);
    for q in ["Direct", "Evaluated", "Sections", "Field"] {
        eq_in(&opts, &format!("(try {q})[Error][Message]"), CYCLE);
    }
}

#[test]
fn building_shared_evaluates_no_query() {
    // each query, evaluated, would take far more steps than the cap allows
    let heavy = "List.Accumulate({1..1000000}, 0, (s, x) => s + x)";
    let names: Vec<String> = (0..200).map(|i| format!("Heavy{i}")).collect();
    let mut queries: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), heavy)).collect();
    queries.push(("Light", "7"));
    let mut opts = with(&queries);
    opts.limits.max_steps = 50_000;
    // the whole catalogue and every query listed, none evaluated
    eq_in(&opts, "Record.FieldCount(#shared) > 700", "true");
    eq_in(&opts, "Record.FieldCount(#sections[Section1])", "201");
    eq_in(
        &opts,
        "Record.HasFields(#shared, {\"Heavy0\", \"Table.SelectRows\"})",
        "true",
    );
    // reading one query evaluates that one only, however often `#shared` is built or read
    eq_in(
        &opts,
        "let l = Light in List.Sum(List.Transform({1..20}, each #shared[Light] + #sections[Section1][Light]))",
        "280",
    );
    // and the cap is real: reading a heavy one stops the evaluation
    refused_in(&opts, "let h = Heavy3 in #shared[Heavy3]", "steps");
}

#[test]
fn a_function_bicraft_lacks_fails_only_when_called() {
    // `Identity.From` is a documented library function the evaluator does not run
    eq("Record.HasFields(#shared, \"Identity.From\")", "true");
    eq("Record.Field(#shared, \"Identity.From\") is function", "true");
    refused_in(
        &SourceOptions::default(),
        "Record.Field(#shared, \"Identity.From\")(\"x\")",
        "M function `Identity.From` is not supported by bicraft",
    );
    // a connector refused by name, as a reference to it is
    let direct = load_m(
        "#table({\"A\"}, {{Sql.Database(\"s\", \"d\")}})",
        &Limits::default(),
    )
    .unwrap_err();
    let shared = load_m(
        "#table({\"A\"}, {{#shared[Sql.Database](\"s\", \"d\")}})",
        &Limits::default(),
    )
    .unwrap_err();
    assert_eq!(shared.to_string(), direct.to_string());
}

#[test]
fn record_to_table_of_shared_reads_a_query_only_in_the_cell_used() {
    let opts = with(&[("Q1", "41"), ("Broken", "error \"never read\"")]);
    eq_in(
        &opts,
        "let q = Q1 in Table.SelectRows(Record.ToTable(#shared), each [Name] = \"Q1\"){0}[Value]",
        "41",
    );
    eq_in(
        &opts,
        "Table.RowCount(Table.SelectRows(Record.ToTable(#shared), each Text.StartsWith([Name], \"Text.\"))) > 10",
        "true",
    );
}

/// The M specification's exclusive identifier references: a let variable's or record field's
/// initializer does not see that binding by its plain name (the enclosing scope's one is read);
/// `@name` does, for recursion.
#[test]
fn a_plain_name_in_its_own_initializer_reads_the_enclosing_scope() {
    eq("let x = 1 in [x = x]", "[x = 1]");
    eq("let x = 1 in let x = x + 1 in x", "2");
    eq("let x = 10 in [x = () => x][x]()", "10");
    // the hidden binding is the one being initialized only: an inner binding of the name is seen
    eq("[x = let x = 2 in x][x]", "2");
    eq("let x = 1 in [x = [y = x][y]][x]", "1");
    // the other fields stay in scope: a sibling reading the field back is still a cycle
    eq("let x = 1 in (try [x = y, y = x][y])[Error][Message]", CYCLE);
    // with nothing outside to read, the name is bound nowhere: an error raised where it is read
    // (Power BI Desktop's message), which `try` catches
    eq(
        "(try let f = (n) => if n = 0 then 1 else n * f(n - 1) in f(5))[Error][Message]",
        "\"The import f matches no exports. Did you miss a module reference?\"",
    );
    eq(
        "let f = (n) => n * f(n - 1) in [a = try f(3), b = f][b] is function",
        "true",
    );
}

#[test]
fn an_inclusive_reference_sees_the_binding_being_initialized() {
    eq("let f = (n) => if n = 0 then 1 else n * @f(n - 1) in f(5)", "120");
    eq(
        "[Factorial = (n) => if n <= 1 then 1 else n * @Factorial(n - 1), x = Factorial(5)][x]",
        "120",
    );
    // both in one initializer: `@f` the field, plain `f` the enclosing scope's
    eq(
        "let f = 1 in [f = (n) => if n = 0 then f else n * @f(n - 1)][f](3)",
        "6",
    );
    eq("(try [x = @x][x])[Error][Message]", CYCLE);
    eq("(try let x = @x in x)[Error][Message]", CYCLE);
    // outside an initializer of its name, `@x` is `x`
    eq("let x = 1 in @x + 1", "2");
}

#[test]
fn a_query_that_does_not_parse_is_an_error_only_where_it_is_read() {
    let opts = with(&[("Q1", "41"), ("Broken", "let x = in x")]);
    eq_in(&opts, "Q1 + #shared[Q1]", "82");
    eq_in(
        &opts,
        "Record.FieldNames(#sections[Section1])",
        "{\"Q1\", \"Broken\"}",
    );
    eq_in(
        &opts,
        "let b = Broken in (try #shared[Broken])[Error][Reason]",
        "\"Expression.SyntaxError\"",
    );
    eq_in(
        &opts,
        "Text.Contains((try Broken)[Error][Message], \"Broken\")",
        "true",
    );
}

/// Every enumeration constant and type name `lib::constant` gives is in the catalogue, so in
/// `#shared` with its value.
#[test]
fn every_constant_the_evaluator_knows_is_in_shared() {
    let src = include_str!("lib/mod.rs");
    let body = src
        .split("pub(crate) fn constant(")
        .nth(1)
        .and_then(|s| s.split("\n}").next())
        .unwrap();
    let names: Vec<&str> = body
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|n| n.contains('.'))
        .collect();
    assert!(names.len() > 100, "{names:?}");
    let listed = |n: &str| {
        bicraft_mlang::constants().iter().any(|c| c.name == n)
            || bicraft_mlang::functions().iter().any(|f| f.name == n)
    };
    let missing: Vec<&&str> = names.iter().filter(|n| !listed(n)).collect();
    assert!(missing.is_empty(), "not in the catalogue: {missing:?}");
    let quoted: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
    eq(
        &format!("Record.HasFields(#shared, {{{}}})", quoted.join(", ")),
        "true",
    );
    eq("#shared[HiveProtocol.HTTP] = HiveProtocol.HTTP", "true");
}

/// Desktop's French message `s` in the English BIcraft writes, through the fixture's pairs
/// (`{0}` stands for any text, kept).
fn in_english(s: &str, pairs: &[(String, String)]) -> String {
    let mut s = s.to_string();
    for (fr, en) in pairs {
        match fr.split_once("{0}") {
            None => s = s.replace(fr.as_str(), en),
            Some((head, tail)) => {
                let mut out = String::new();
                let mut rest = s.as_str();
                while let Some(i) = rest.find(head) {
                    let after = &rest[i + head.len()..];
                    let Some(j) = after.find(tail) else { break };
                    out.push_str(&rest[..i]);
                    out.push_str(&en.replace("{0}", &after[..j]));
                    rest = &after[j + tail.len()..];
                }
                out.push_str(rest);
                s = out;
            }
        }
    }
    s
}

/// The probes of `tests/desktop/m_semantics.json` where BIcraft keeps its own answer, and why.
const OWN_CHOICES: &[(&str, &str)] = &[(
    "n02",
    "`Text.NoSuch(\"a\")`: Desktop's missing-name error; BIcraft cannot tell a dotted name it \
     does not know from one of the library functions it lacks, so it refuses it as not supported",
)];

/// Names, scopes, `#shared`, `#sections` and `Expression.Evaluate` as Power BI Desktop
/// 2.160.1233.0 evaluated them in a refresh (`tests/desktop/m_semantics.json`, recorded on
/// 2026-12-14; docs/formats/data-sources.md, *Names and scopes in Power BI Desktop*): each probe
/// query runs here with the same queries beside it (the file's shared expressions first, then
/// every probe table's query, its own included, as the engine gives them) and gives Desktop's
/// value, error reason and message (in English), or fails as the refresh did, except the probes
/// of [`OWN_CHOICES`], which must still differ.
#[test]
fn names_and_scopes_follow_desktop() {
    let doc: serde_json::Value =
        serde_json::from_str(include_str!("../../tests/desktop/m_semantics.json")).unwrap();
    let wrapper = doc["wrapper"].as_str().unwrap();
    let pairs: Vec<(String, String)> = doc["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p[0].as_str().unwrap().to_string(),
                p[1].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let text = |v: &serde_json::Value| v.as_str().map(|s| in_english(s, &pairs));
    let cell = |c: &CellValue| match c {
        CellValue::Text(s) => Some(s.clone()),
        CellValue::Null => None,
        other => Some(format!("{other:?}")),
    };
    let (mut checked, mut wrong) = (0, Vec::new());
    for file in doc["files"].as_array().unwrap() {
        let cases = file["cases"].as_array().unwrap();
        let query = |c: &serde_json::Value| {
            let (id, m) = (c["id"].as_str().unwrap(), c["m"].as_str().unwrap());
            if c["raw"].as_bool() == Some(true) {
                m.to_string()
            } else {
                wrapper.replace("@@PROBE@@", m).replace("@@ID@@", id)
            }
        };
        let mut shared: Vec<(String, String)> = file["shared"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| {
                (
                    q[0].as_str().unwrap().to_string(),
                    q[1].as_str().unwrap().to_string(),
                )
            })
            .collect();
        shared.extend(
            cases
                .iter()
                .map(|c| (c["id"].as_str().unwrap().to_string(), query(c))),
        );
        let opts = SourceOptions {
            shared,
            ..SourceOptions::default()
        };
        for c in cases {
            let id = c["id"].as_str().unwrap();
            let d = &c["desktop"];
            let got = load_m_with(&query(c), &opts);
            checked += 1;
            let ok = match (d["outcome"].as_str().unwrap(), &got) {
                ("query_error", Err(e)) => e.to_string().contains(&text(&d["message"]).unwrap()),
                ("query_error", Ok(_)) => false,
                (outcome, Ok(t)) => {
                    let row: Vec<Option<String>> = t
                        .columns()
                        .iter()
                        .map(|col| col.values.first().and_then(cell))
                        .collect();
                    let want = match outcome {
                        "value" => vec![Some("value".into()), text(&d["value"]), None, None],
                        _ => vec![
                            Some("error".into()),
                            None,
                            text(&d["reason"]),
                            text(&d["message"]),
                        ],
                    };
                    // (a raw probe's value cell that is an error: Desktop loaded it blank)
                    row.get(1..).map(<[_]>::to_vec).unwrap_or_default() == want
                }
                (_, Err(_)) => false,
            };
            let own = OWN_CHOICES.iter().any(|(o, _)| *o == id);
            if ok == own {
                let why = if own {
                    "now agrees: drop it from OWN_CHOICES"
                } else {
                    "differs"
                };
                wrong.push(format!("{id} {why}: Desktop {d}, BIcraft {got:?}"));
            }
        }
    }
    assert!(checked > 70, "{checked}");
    assert!(
        wrong.is_empty(),
        "{} of {checked} differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
