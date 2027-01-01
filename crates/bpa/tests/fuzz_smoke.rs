//! Fuzz smoke test: mutated best-practice rule files, and rule expressions run over a small
//! model, must give rules, findings or reasons, never a panic, a hang or unbounded recursion.
//! Mirrors the `bpa_rules` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

#[path = "../../../testsupport/smoke.rs"]
mod smoke;

use bicraft_model::SemanticModel;

/// The first frame is a rule file, or, when it is not JSON, the expression of one rule over the
/// scope the second frame names; the last is a DAX expression given to a measure of the model
/// the rules run over (shared logic with the fuzz target).
fn exercise(model: &SemanticModel, data: &[u8]) {
    let f = smoke::frames(data, 3);
    let text = String::from_utf8_lossy(f[0]);
    let scope = String::from_utf8_lossy(f[1]);
    let rules = bicraft_bpa::parse_rules(&text, "fuzz").or_else(|_| {
        let rule = serde_json::json!([{"ID": "R", "Scope": scope, "Expression": text}]);
        bicraft_bpa::parse_rules(&rule.to_string(), "fuzz")
    });
    let Ok(rules) = rules else { return };
    let mut model = model.clone();
    if let Some(m) = model.tables.iter_mut().find_map(|t| t.measures.first_mut()) {
        m.expression = String::from_utf8_lossy(f[2]).into_owned();
    }
    let few = rules.rules.len().min(8);
    let _ = bicraft_bpa::analyze(&model, &rules.rules[..few], &bicraft_bpa::Options::default());
}

const EXPRESSIONS: &[(&str, &str)] = &[
    (
        "Measure",
        "Tokenize().Any(Type = DIV and Next.Type <> INTEGER_LITERAL)",
    ),
    (
        "Measure, CalculatedColumn",
        "RegEx.IsMatch(Expression, \"(?i)sum\\s*\\(\") or not IsHidden",
    ),
    (
        "DataColumn",
        "IsHidden == false && Name.StartsWith(\"A\") ? true : Name.Length > 3",
    ),
    (
        "Table",
        "Columns.Count(x => x.IsHidden) + Measures.Count() > 1 and Columns.Any()",
    ),
    (
        "Table",
        "Columns.Where(it.Name.ToUpper() = outerIt.Name.Substring(0, 1)).Count() % 2 = -1",
    ),
    (
        "Relationship",
        "FromColumn.DataType <> ToColumn.DataType or IsActive",
    ),
    (
        "Model",
        "Tables.SelectMany(Columns).Any(string.IsNullOrWhitespace(Description))",
    ),
];

#[test]
fn bpa_rules() {
    let model = bicraft_tmsl::read(include_str!("../../tmsl/tests/fixtures/sales.bim")).unwrap();
    let dax = b"VAR a = SUM('Sales'[Amount]) RETURN a / 2 + [Total]";
    let mut seeds: Vec<Vec<u8>> = EXPRESSIONS
        .iter()
        .map(|(scope, e)| smoke::frame(&[e.as_bytes(), scope.as_bytes(), dax]))
        .collect();
    let file = serde_json::json!([{"ID": "R", "Scope": "Measure", "Severity": 2, "Expression": "IsHidden"}]);
    seeds.push(smoke::frame(&[file.to_string().as_bytes(), b"", dax]));
    let mut dict = smoke::JSON_DICT.to_vec();
    dict.extend_from_slice(&[
        &b"("[..],
        b")",
        b"=>",
        b".Any(",
        b".Where(",
        b"Tokenize()",
        b"RegEx.IsMatch(",
        b" and ",
        b" or ",
        b"not ",
        b"outerIt",
        b"Next.",
        b"VAR ",
        b"??",
    ]);
    smoke::run("bpa_rules", &seeds, &dict, 6000, |d| exercise(&model, d));
}

/// Inputs that asked for more memory than there is (which ends the process) or for minutes.
#[test]
fn long_rules_and_expressions() {
    let model = bicraft_tmsl::read(include_str!("../../tmsl/tests/fixtures/sales.bim")).unwrap();
    let input = |rule: &str, dax: &str| smoke::frame(&[rule.as_bytes(), b"Measure", dax.as_bytes()]);
    let wide = "a".repeat(99);
    let vars: String = (0..60_000).map(|i| format!("VAR v{i} = v{} ", i / 2)).collect();
    let inputs = [
        (
            "a text multiplied by each call",
            input(
                &format!(
                    "Expression{}.Length > 5",
                    format!(".Replace(\"a\", \"{wide}\")").repeat(12)
                ),
                "a",
            ),
        ),
        (
            "variables looked up for each word",
            input("Tokenize().Any(Type = DIV)", &format!("{vars} RETURN 1")),
        ),
    ];
    smoke::long("bpa_rules", &inputs, |d| exercise(&model, d));
}

/// The default rules read a model of 10,000 columns and 10,000 measures to the end: the rules that
/// compare each object with every other stopped at their step budget, and said so.
#[test]
fn the_default_rules_finish_on_a_model_of_thousands_of_objects() {
    let tables: Vec<_> = (0..100)
        .map(|t| {
            let columns: Vec<_> = (0..100)
                .map(|c| {
                    serde_json::json!({"name": format!("C{c}"), "dataType": "int64", "sourceColumn": "c",
                        "isHidden": c % 2 == 0})
                })
                .collect();
            let measures: Vec<_> = (0..100)
                .map(|m| {
                    // the last measure of each table is the same
                    let e = if m == 99 {
                        "1 + 1".to_string()
                    } else {
                        format!("SUM('T{t}'[C{m}])")
                    };
                    serde_json::json!({"name": format!("M{t} {m}"), "expression": e})
                })
                .collect();
            serde_json::json!({"name": format!("T{t}"), "columns": columns, "measures": measures})
        })
        .collect();
    let model = serde_json::json!({"compatibilityLevel": 1600, "model": {"tables": tables}});
    let model = bicraft_tmsl::read(&model.to_string()).unwrap();
    let rules = bicraft_bpa::default_rules().rules;
    let a = bicraft_bpa::analyze(&model, &rules, &bicraft_bpa::Options::default());
    for r in &a.rules {
        let budget = r.reason.as_deref().is_some_and(|w| w.contains("steps"));
        assert!(!budget, "{}: {:?}", r.rule_id, r.reason);
    }
    let twins = a.rules.iter().find(|r| r.rule_id == "AVOID_DUPLICATE_MEASURES");
    assert_eq!(twins.map(|r| r.findings), Some(100));
}
