//! Applied steps (`steps.rs`) and the transforms' M (`transform.rs`): the split keeps the user's
//! text, edits touch only the step changed, and each transform's step evaluates to the table the
//! M function reference describes.

use super::steps::{
    self, at_step, extract_previous, insert_step, movable, move_step, remove_step, remove_until_end,
    rename_step, set_description, set_step,
};
use super::transform::{Aggregate, ColumnType, FilterOp, JoinKind, Literal, SplitAt, SplitTo, Transform};
use super::*;
use CellValue::{Int, Null, Real, Text};

fn lim() -> Limits {
    Limits::default()
}

/// A query with comments, odd spacing and a quoted step name.
const Q: &str = "let\r\n    // the rows\r\n    Source = #table({\"Name\", \"Qty\", \"City\"}, {{\"a\", 1, \"Paris\"}, {\"b\", 5, \"Lyon\"}, {\"c\", 3, \"Paris\"}}),\r\n    #\"Changed Type\" = Table.TransformColumnTypes(Source,{{\"Qty\", Int64.Type}}) /* typed */,\r\n    Big   =   Table.SelectRows(#\"Changed Type\", each [Qty] > 2)\r\nin\r\n    Big";

fn load(m: &str) -> TableData {
    load_m(m, &lim()).unwrap_or_else(|e| panic!("{e}\n{m}"))
}

fn col(t: &TableData, name: &str) -> Vec<CellValue> {
    t.columns()
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("no column {name}"))
        .values
        .clone()
}

fn names(t: &TableData) -> Vec<String> {
    t.columns().iter().map(|c| c.name.clone()).collect()
}

fn s(x: &str) -> CellValue {
    Text(x.into())
}

#[test]
fn steps_split_the_let_as_written() {
    let st = steps::steps(Q, &lim()).unwrap();
    assert!(st.is_let);
    let n: Vec<&str> = st.steps.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(n, ["Source", "Changed Type", "Big"]);
    assert_eq!(
        st.steps[1].expression,
        "Table.TransformColumnTypes(Source,{{\"Qty\", Int64.Type}})"
    );
    assert_eq!(
        st.steps[1].function.as_deref(),
        Some("Table.TransformColumnTypes")
    );
    assert_eq!(
        st.steps[2].expression,
        "Table.SelectRows(#\"Changed Type\", each [Qty] > 2)"
    );
    assert_eq!(&Q[st.steps[1].name_span.clone()], "#\"Changed Type\"");
    assert_eq!(st.result, "Big");
    assert_eq!(st.result_step, Some(2));
    assert_eq!(st.last().map(|x| x.name.as_str()), Some("Big"));
}

#[test]
fn nested_lets_records_and_lists_stay_in_their_step() {
    let q = "let A = let x = 1, y = [a = 2, b = {3, 4}] in x + y[a], B = A * 2 in B";
    let st = steps::steps(q, &lim()).unwrap();
    assert_eq!(st.steps.len(), 2);
    assert_eq!(
        st.steps[0].expression,
        "let x = 1, y = [a = 2, b = {3, 4}] in x + y[a]"
    );
    assert_eq!(st.steps[1].expression, "A * 2");
}

#[test]
fn a_query_that_is_not_a_let_is_one_source_step() {
    let q = "#table({\"A\"}, {{1}, {2}})";
    let st = steps::steps(q, &lim()).unwrap();
    assert!(!st.is_let);
    assert_eq!(st.steps.len(), 1);
    assert_eq!(st.steps[0].name, "Source");
    // the first step added wraps it
    let out = insert_step(q, None, "Kept", "Table.FirstN(Source, 1)", &lim()).unwrap();
    assert_eq!(
        out,
        "let\n    Source = #table({\"A\"}, {{1}, {2}}),\n    Kept = Table.FirstN(Source, 1)\nin\n    Kept"
    );
    assert_eq!(col(&load(&out), "A"), vec![Int(1)]);
}

#[test]
fn bad_text_is_refused() {
    for q in ["let A = in A", "let A = 1,", "let A 1 in A", "", "let in 1"] {
        assert!(steps::steps(q, &lim()).is_err(), "{q}");
    }
}

#[test]
fn at_step_evaluates_the_steps_up_to_it() {
    let m = at_step(Q, "Changed Type", &lim()).unwrap();
    assert!(m.ends_with("/* typed */\r\nin\r\n    #\"Changed Type\""), "{m}");
    assert_eq!(load(&m).row_count(), 3);
    assert_eq!(load(&at_step(Q, "Big", &lim()).unwrap()).row_count(), 2);
    assert!(at_step(Q, "Nope", &lim()).is_err());
    // case is forgiven when one step matches
    assert_eq!(load(&at_step(Q, "big", &lim()).unwrap()).row_count(), 2);
}

#[test]
fn insert_after_the_last_step_keeps_the_rest_of_the_text() {
    let out = insert_step(
        Q,
        None,
        "Sorted Rows",
        "Table.Sort(Big,{{\"Qty\", Order.Descending}})",
        &lim(),
    )
    .unwrap();
    let expected = Q.replace(
        "each [Qty] > 2)\r\nin\r\n    Big",
        "each [Qty] > 2),\r\n    #\"Sorted Rows\" = Table.Sort(Big,{{\"Qty\", Order.Descending}})\r\nin\r\n    #\"Sorted Rows\"",
    );
    assert_eq!(out, expected);
    assert_eq!(col(&load(&out), "Qty"), vec![Int(5), Int(3)]);
}

#[test]
fn insert_in_the_middle_rewires_the_next_step() {
    let out = insert_step(
        Q,
        Some("Changed Type"),
        "Paris",
        "Table.SelectRows(#\"Changed Type\", each [City] = \"Paris\")",
        &lim(),
    )
    .unwrap();
    assert!(out.contains(
        "/* typed */,\r\n    Paris = Table.SelectRows(#\"Changed Type\", each [City] = \"Paris\"),"
    ));
    assert!(
        out.contains("Big   =   Table.SelectRows(Paris, each [Qty] > 2)"),
        "{out}"
    );
    assert!(out.contains("// the rows"));
    assert_eq!(col(&load(&out), "Name"), vec![s("c")]);
    // a name already taken is refused
    assert!(insert_step(Q, None, "Big", "Big", &lim()).is_err());
}

#[test]
fn remove_a_step_and_its_users_read_the_one_before() {
    let out = remove_step(Q, "Changed Type", &lim()).unwrap();
    assert_eq!(
        out,
        "let\r\n    // the rows\r\n    Source = #table({\"Name\", \"Qty\", \"City\"}, {{\"a\", 1, \"Paris\"}, {\"b\", 5, \"Lyon\"}, {\"c\", 3, \"Paris\"}}),\r\n    Big   =   Table.SelectRows(Source, each [Qty] > 2)\r\nin\r\n    Big"
    );
    assert_eq!(load(&out).row_count(), 2);
    // the last step: the result names the step before
    let out = remove_step(Q, "Big", &lim()).unwrap();
    assert!(
        out.ends_with("/* typed */\r\nin\r\n    #\"Changed Type\""),
        "{out}"
    );
    assert_eq!(load(&out).row_count(), 3);
    // the first step, used by the next one
    assert!(remove_step(Q, "Source", &lim()).is_err());
    // an unused first step goes
    let q = "let A = 1, B = 2 in B";
    assert_eq!(remove_step(q, "A", &lim()).unwrap(), "let B = 2 in B");
    assert!(remove_step("let A = 1 in A", "A", &lim()).is_err());
}

#[test]
fn move_a_step_and_the_chain_follows() {
    // Big up: it reads what Changed Type read, Changed Type reads it, the result follows
    let up = move_step(Q, "Big", 1, &lim()).unwrap();
    assert_eq!(
        up,
        "let\r\n    // the rows\r\n    Source = #table({\"Name\", \"Qty\", \"City\"}, {{\"a\", 1, \"Paris\"}, {\"b\", 5, \"Lyon\"}, {\"c\", 3, \"Paris\"}}),\r\n    Big   =   Table.SelectRows(Source, each [Qty] > 2),\r\n    #\"Changed Type\" = Table.TransformColumnTypes(Big,{{\"Qty\", Int64.Type}}) /* typed */\r\nin\r\n    #\"Changed Type\""
    );
    assert_eq!(load(&up).row_count(), 2);
    // and back down: the text the user wrote, byte for byte
    assert_eq!(move_step(&up, "Big", 2, &lim()).unwrap(), Q);
    // a step that reads the first step cannot go before it
    let e = move_step(Q, "Changed Type", 0, &lim()).unwrap_err();
    assert!(e.contains("Changed Type") && e.contains("Source"), "{e}");
    assert_eq!(
        movable(Q, &lim()).unwrap(),
        [(false, false), (false, true), (true, false)]
    );
    // steps that do not read each other swap as they are
    let q = "let A = 1, B = 2, C = A + B in C";
    assert_eq!(
        move_step(q, "B", 0, &lim()).unwrap(),
        "let B = 2, A = 1, C = A + B in C"
    );
    assert!(move_step(q, "B", 3, &lim()).is_err());
    assert!(move_step(q, "Nope", 0, &lim()).is_err());
}

#[test]
fn delete_until_end_keeps_the_steps_before() {
    let out = remove_until_end(Q, "Changed Type", &lim()).unwrap();
    assert!(
        out.ends_with("{\"c\", 3, \"Paris\"}})\r\nin\r\n    Source"),
        "{out}"
    );
    assert_eq!(load(&out).row_count(), 3);
    assert!(remove_until_end(Q, "Source", &lim()).is_err());
    // a step kept that reads a step deleted
    let e = remove_until_end("let A = C, B = 1, C = 2 in A", "B", &lim()).unwrap_err();
    assert!(e.contains("`A` reads `C`"), "{e}");
}

#[test]
fn extract_previous_starts_the_query_from_the_new_one() {
    let (head, rest) = extract_previous(Q, "Big", "Typed", &lim()).unwrap();
    // the new query: the steps before, as written, up to the step just before
    assert_eq!(head, at_step(Q, "Changed Type", &lim()).unwrap());
    assert_eq!(load(&head).row_count(), 3);
    // this query reads it from a first step, the steps after kept as written
    assert_eq!(
        rest,
        "let\r\n    // the rows\r\n    Source = Typed,\r\n    Big   =   Table.SelectRows(Source, each [Qty] > 2)\r\nin\r\n    Big"
    );
    // a step kept named Source: the first step keeps the extracted step's name
    let (_, rest) = extract_previous(
        "let A = 1, B = A + 1, Source = B * 2 in Source",
        "Source",
        "Q",
        &lim(),
    )
    .unwrap();
    assert_eq!(rest, "let B = Q, Source = B * 2 in Source");
    assert!(extract_previous(Q, "Source", "Typed", &lim()).is_err());
    // a step kept that reads a step extracted other than the one before
    let e = extract_previous("let A = 1, B = 2, C = A + B in C", "C", "Q", &lim()).unwrap_err();
    assert!(e.contains("reads `A`"), "{e}");
}

#[test]
fn a_steps_description_is_the_comment_lines_above_it() {
    let st = steps::steps(Q, &lim()).unwrap();
    let d: Vec<Option<&str>> = st.steps.iter().map(|x| x.description.as_deref()).collect();
    assert_eq!(d, [Some("the rows"), None, None]);
    // a comment after the step before, on its line, is not a description
    let st = steps::steps("let A = 1, // one\n    B = A in B", &lim()).unwrap();
    assert_eq!(st.steps[1].description, None);
    // set: `//` lines above the name, indented as it, the rest kept
    let out = set_description(Q, "Big", Some("more than two\nper city"), &lim()).unwrap();
    assert!(
        out.contains("/* typed */,\r\n    // more than two\r\n    // per city\r\n    Big   =   Table"),
        "{out}"
    );
    let st = steps::steps(&out, &lim()).unwrap();
    assert_eq!(
        st.steps[2].description.as_deref(),
        Some("more than two\nper city")
    );
    assert_eq!(load(&out).row_count(), 2);
    // changed, then removed: the text the user wrote, byte for byte
    let out = set_description(&out, "Big", Some("big"), &lim()).unwrap();
    assert_eq!(
        steps::steps(&out, &lim()).unwrap().steps[2]
            .description
            .as_deref(),
        Some("big")
    );
    assert_eq!(set_description(&out, "Big", None, &lim()).unwrap(), Q);
    assert_eq!(
        set_description(Q, "Source", Some(" "), &lim()).unwrap(),
        Q.replace("    // the rows\r\n", "")
    );
    // a step moved takes its description with it
    let moved = move_step(Q, "Source", 1, &lim());
    assert!(moved.is_err(), "Changed Type reads Source");
    let q = "let\n    // first\n    A = 1,\n    // second\n    B = 2\nin\n    B";
    let out = move_step(q, "B", 0, &lim()).unwrap();
    assert_eq!(
        out,
        "let\n    // second\n    B = 2,\n    // first\n    A = 1\nin\n    B"
    );
    // removing the first step removes its description, not the next one's
    assert_eq!(
        remove_step(q, "A", &lim()).unwrap(),
        "let\n    // second\n    B = 2\nin\n    B"
    );
    assert!(set_description(Q, "Nope", Some("x"), &lim()).is_err());
    assert!(set_description(Q, "Big", Some("a\u{7}b"), &lim()).is_err());
}

#[test]
fn rename_follows_the_references() {
    let out = rename_step(Q, "Changed Type", "Typed", &lim()).unwrap();
    assert!(out.contains("    Typed = Table.TransformColumnTypes(Source,"));
    assert!(out.contains("Table.SelectRows(Typed, each [Qty] > 2)"));
    let out = rename_step(Q, "Big", "Big ones", &lim()).unwrap();
    assert!(out.ends_with("in\r\n    #\"Big ones\""), "{out}");
    assert!(rename_step(Q, "Big", "Source", &lim()).is_err());
    assert!(rename_step(Q, "Big", " ", &lim()).is_err());
    assert_eq!(load(&out).row_count(), 2);
}

#[test]
fn set_step_replaces_only_its_expression() {
    let out = set_step(
        Q,
        "Big",
        "= Table.SelectRows(#\"Changed Type\", each [Qty] > 4)",
        &lim(),
    )
    .unwrap();
    assert_eq!(out, Q.replace("each [Qty] > 2)", "each [Qty] > 4)"));
    assert_eq!(load(&out).row_count(), 1);
    assert!(set_step(Q, "Big", "Table.SelectRows(", &lim()).is_err());
    assert!(set_step(Q, "Big", "  ", &lim()).is_err());
    assert_eq!(
        set_step(
            Q,
            "Big",
            "Table.SelectRows(#\"Changed Type\", each [Qty] > 2)",
            &lim()
        )
        .unwrap(),
        Q
    );
}

#[test]
fn free_names_count_up_as_the_editor_does() {
    let st = steps::steps(Q, &lim()).unwrap();
    assert_eq!(st.free_name("Changed Type"), "Changed Type1");
    assert_eq!(st.free_name("Sorted Rows"), "Sorted Rows");
}

/// Applies `t` after the last step of `q` and loads the result.
fn apply(q: &str, t: &Transform) -> TableData {
    let st = steps::steps(q, &lim()).unwrap();
    let prev = st.last().unwrap().name.clone();
    let m = t.m(&prev).unwrap();
    let out = insert_step(q, None, &st.free_name(&t.step_name()), &m, &lim()).unwrap();
    load(&out)
}

const T: &str = "let\n    Source = #table(type table [Name = text, Qty = Int64.Type, City = text, Tags = text], {{\"a\", 1, \"Paris\", \"x,y\"}, {\"b\", 5, \"Lyon\", \"z\"}, {\"c\", 3, \"Paris\", null}, {\"a\", 1, \"Paris\", \"x,y\"}})\nin\n    Source";

#[test]
fn filter_rows() {
    let f = |op, v| Transform::FilterRows {
        column: "City".into(),
        op,
        value: v,
        and: None,
    };
    assert_eq!(
        apply(T, &f(FilterOp::Equals, Literal::Text("Paris".into()))).row_count(),
        3
    );
    assert_eq!(
        apply(T, &f(FilterOp::NotEquals, Literal::Text("Paris".into()))).row_count(),
        1
    );
    assert_eq!(
        apply(T, &f(FilterOp::BeginsWith, Literal::Text("Ly".into()))).row_count(),
        1
    );
    assert_eq!(
        apply(T, &f(FilterOp::Contains, Literal::Text("ar".into()))).row_count(),
        3
    );
    assert_eq!(
        apply(T, &f(FilterOp::NotContains, Literal::Text("ar".into()))).row_count(),
        1
    );
    assert_eq!(
        apply(T, &f(FilterOp::EndsWith, Literal::Text("on".into()))).row_count(),
        1
    );
    let q = |op, n| Transform::FilterRows {
        column: "Qty".into(),
        op,
        value: Literal::Number(n),
        and: None,
    };
    assert_eq!(apply(T, &q(FilterOp::Greater, 1.0)).row_count(), 2);
    assert_eq!(apply(T, &q(FilterOp::GreaterOrEqual, 3.0)).row_count(), 2);
    assert_eq!(apply(T, &q(FilterOp::Less, 3.0)).row_count(), 2);
    assert_eq!(apply(T, &q(FilterOp::LessOrEqual, 3.0)).row_count(), 3);
    let n = Transform::FilterRows {
        column: "Tags".into(),
        op: FilterOp::IsNull,
        value: Literal::Null,
        and: None,
    };
    assert_eq!(apply(T, &n).row_count(), 1);
}

/// The value list of a column's filter menu: kept values joined by `or`, left-out ones by `and`.
#[test]
fn filter_values() {
    let f = |values: Vec<Literal>, exclude| Transform::FilterValues {
        column: "City".into(),
        values,
        exclude,
    };
    let kept = f(
        vec![Literal::Text("Paris".into()), Literal::Text("Lyon".into())],
        false,
    );
    assert_eq!(
        kept.m("Source").unwrap(),
        "Table.SelectRows(Source, each ([City] = \"Paris\" or [City] = \"Lyon\"))"
    );
    assert_eq!(kept.step_name(), "Filtered Rows");
    assert_eq!(kept.kind(), "filter_values");
    assert_eq!(apply(T, &kept).row_count(), 4);
    let out = f(vec![Literal::Text("Lyon".into())], true);
    assert_eq!(
        out.m("Source").unwrap(),
        "Table.SelectRows(Source, each ([City] <> \"Lyon\"))"
    );
    assert_eq!(apply(T, &out).row_count(), 3);
    let nulls = Transform::FilterValues {
        column: "Tags".into(),
        values: vec![Literal::Null, Literal::Text("z".into())],
        exclude: false,
    };
    assert_eq!(apply(T, &nulls).row_count(), 2);
    let qty = Transform::FilterValues {
        column: "Qty".into(),
        values: vec![Literal::Number(1.0)],
        exclude: true,
    };
    assert_eq!(apply(T, &qty).row_count(), 2);
    assert!(f(Vec::new(), false).m("Source").is_err());
    let unnamed = Transform::FilterValues {
        column: String::new(),
        values: vec![Literal::Null],
        exclude: false,
    };
    assert!(unnamed.m("Source").is_err());
}

#[test]
fn columns_remove_keep_rename_type() {
    let t = apply(T, &Transform::RemoveColumns(vec!["Tags".into(), "City".into()]));
    assert_eq!(names(&t), ["Name", "Qty"]);
    let t = apply(T, &Transform::KeepColumns(vec!["City".into(), "Name".into()]));
    assert_eq!(names(&t), ["City", "Name"]);
    let t = apply(
        T,
        &Transform::RenameColumns(vec![("Qty".into(), "Quantity \"n\"".into())]),
    );
    assert_eq!(names(&t), ["Name", "Quantity \"n\"", "City", "Tags"]);
    let t = apply(
        T,
        &Transform::ChangeType(
            vec![
                ("Qty".into(), ColumnType::Text),
                ("Name".into(), ColumnType::Text),
            ],
            None,
        ),
    );
    assert_eq!(col(&t, "Qty")[1], s("5"));
    assert_eq!(t.columns()[1].data_type, DataType::String);
    for ty in ColumnType::ALL {
        // and the step's settings read back, with the culture it reads texts in
        for culture in [None, Some("fr-FR".to_string())] {
            let m = Transform::ChangeType(vec![("Qty".into(), ty)], culture.clone())
                .m("Source")
                .unwrap();
            let (from, v) = super::transform_parse::settings(&m, &Limits::default()).unwrap();
            assert_eq!(
                (from.as_str(), &v["kind"]),
                ("Source", &serde_json::json!("change_type"))
            );
            assert_eq!(
                v["columns"],
                serde_json::json!([{"column": "Qty", "type": ty.name()}]),
                "{m}"
            );
            assert_eq!(v.get("culture").and_then(|c| c.as_str()), culture.as_deref());
        }
    }
}

#[test]
fn promote_headers_sort_distinct_replace() {
    let raw = "let Source = #table({\"Column1\", \"Column2\"}, {{\"A\", \"B\"}, {\"x\", \"2\"}, {\"y\", \"1\"}}) in Source";
    let t = apply(raw, &Transform::PromoteHeaders);
    assert_eq!(names(&t), ["A", "B"]);
    assert_eq!(t.row_count(), 2);
    let t = apply(
        T,
        &Transform::Sort(vec![("Qty".into(), true), ("Name".into(), false)]),
    );
    assert_eq!(col(&t, "Qty"), vec![Int(5), Int(3), Int(1), Int(1)]);
    assert_eq!(apply(T, &Transform::RemoveDuplicates(vec![])).row_count(), 3);
    assert_eq!(
        apply(T, &Transform::RemoveDuplicates(vec!["City".into()])).row_count(),
        2
    );
    let t = apply(
        T,
        &Transform::ReplaceValues {
            columns: vec!["City".into()],
            find: Literal::Text("Par".into()),
            replace: Literal::Text("Mar".into()),
        },
    );
    assert_eq!(col(&t, "City")[0], s("Maris"));
    let t = apply(
        T,
        &Transform::ReplaceValues {
            columns: vec!["Qty".into()],
            find: Literal::Number(1.0),
            replace: Literal::Number(-7.0),
        },
    );
    assert_eq!(col(&t, "Qty")[0], Int(-7));
}

#[test]
fn group_by() {
    let t = apply(
        T,
        &Transform::GroupBy {
            keys: vec!["City".into()],
            aggregations: vec![
                ("Count".into(), Aggregate::Count, None),
                ("Total".into(), Aggregate::Sum, Some("Qty".into())),
                ("Most".into(), Aggregate::Max, Some("Qty".into())),
            ],
        },
    );
    assert_eq!(names(&t), ["City", "Count", "Total", "Most"]);
    assert_eq!(col(&t, "City"), vec![s("Paris"), s("Lyon")]);
    assert_eq!(col(&t, "Count"), vec![Int(3), Int(1)]);
    assert_eq!(col(&t, "Total"), vec![Real(5.0), Real(5.0)]);
    let bad = Transform::GroupBy {
        keys: vec!["City".into()],
        aggregations: vec![("S".into(), Aggregate::Sum, None)],
    };
    assert!(bad.m("Source").is_err());
}

/// `T` and a second query `Cities` as shared expressions.
fn with_cities(main: &str) -> TableData {
    let opts = SourceOptions {
        shared: vec![
            (
                "Cities".into(),
                "#table(type table [City = text, Country = text], {{\"Paris\", \"FR\"}, {\"Lyon\", \"FR\"}})"
                    .into(),
            ),
            (
                "More".into(),
                "#table(type table [Name = text, Qty = Int64.Type, City = text, Tags = text], {{\"d\", 9, \"Nice\", null}})"
                    .into(),
            ),
        ],
        ..SourceOptions::default()
    };
    load_m_with(main, &opts).unwrap_or_else(|e| panic!("{e}\n{main}"))
}

fn add(q: &str, t: &Transform) -> String {
    let st = steps::steps(q, &lim()).unwrap();
    let prev = st.last().unwrap().name.clone();
    insert_step(
        q,
        None,
        &st.free_name(&t.step_name()),
        &t.m(&prev).unwrap(),
        &lim(),
    )
    .unwrap()
}

#[test]
fn merge_expand_and_append() {
    let merged = add(
        T,
        &Transform::Merge {
            other: "Cities".into(),
            keys: vec!["City".into()],
            other_keys: vec!["City".into()],
            kind: JoinKind::LeftOuter,
            column: "Cities".into(),
        },
    );
    assert!(merged.contains("#\"Merged Queries\" = Table.NestedJoin(Source, {\"City\"}, Cities, {\"City\"}, \"Cities\", JoinKind.LeftOuter)"));
    let expanded = add(
        &merged,
        &Transform::Expand {
            column: "Cities".into(),
            columns: vec!["Country".into()],
            prefix: true,
            record: false,
        },
    );
    let t = with_cities(&expanded);
    assert_eq!(names(&t), ["Name", "Qty", "City", "Tags", "Cities.Country"]);
    assert_eq!(
        col(&t, "Cities.Country"),
        vec![s("FR"), s("FR"), s("FR"), s("FR")]
    );
    let appended = add(T, &Transform::Append(vec!["More".into()]));
    let t = with_cities(&appended);
    assert_eq!(t.row_count(), 5);
    assert_eq!(col(&t, "Qty")[4], Int(9));
    assert!(Transform::Append(vec![]).m("Source").is_err());
}

#[test]
fn custom_column_split_unpivot_pivot() {
    let t = apply(
        T,
        &Transform::AddColumn {
            name: "Double".into(),
            formula: "= [Qty] * 2".into(),
            ty: None,
        },
    );
    assert_eq!(col(&t, "Double")[1], Int(10));
    let t = apply(
        T,
        &Transform::SplitColumn {
            column: "Tags".into(),
            delimiter: ",".into(),
            at: SplitAt::Each,
            to: SplitTo::Columns(2),
        },
    );
    assert_eq!(col(&t, "Tags.1")[0], s("x"));
    assert_eq!(col(&t, "Tags.2")[0], s("y"));
    assert_eq!(col(&t, "Tags.2")[1], Null);
    let small = "let Source = #table(type table [Id = Int64.Type, A = Int64.Type, B = Int64.Type], {{1, 10, 20}, {2, 30, 40}}) in Source";
    let t = apply(
        small,
        &Transform::Unpivot {
            columns: vec!["Id".into()],
            other: true,
        },
    );
    assert_eq!(names(&t), ["Id", "Attribute", "Value"]);
    assert_eq!(t.row_count(), 4);
    let t = apply(
        small,
        &Transform::Unpivot {
            columns: vec!["A".into()],
            other: false,
        },
    );
    assert_eq!(names(&t), ["Id", "B", "Attribute", "Value"]);
    let long = "let Source = #table(type table [Id = Int64.Type, K = text, V = Int64.Type], {{1, \"a\", 10}, {1, \"b\", 20}, {2, \"a\", 30}, {1, \"a\", 5}}) in Source";
    let t = apply(
        long,
        &Transform::Pivot {
            column: "K".into(),
            values: "V".into(),
            aggregate: Some(Aggregate::Sum),
        },
    );
    assert_eq!(names(&t), ["Id", "a", "b"]);
    assert_eq!(col(&t, "a")[0], Int(15));
    let t = apply(T, &Transform::Custom);
    assert_eq!(t.row_count(), 4);
}

#[test]
fn literals_and_fields_are_escaped() {
    assert_eq!(Literal::Text("a\"b\n#(c)".into()).m(), "\"a\"\"b#(lf)#(#)(c)\"");
    assert_eq!(super::transform::field("My Col"), "[My Col]");
    assert_eq!(super::transform::field("a]b"), "[#\"a]b\"]");
    let q = "let Source = #table({\"a]b\", \"#(#)(x)\"}, {{1, \"#(#)(x)\"}, {2, \"y\"}}) in Source";
    let t = apply(
        q,
        &Transform::FilterRows {
            column: "a]b".into(),
            op: FilterOp::Equals,
            value: Literal::Number(2.0),
            and: None,
        },
    );
    assert_eq!(t.row_count(), 1);
    let t = apply(
        q,
        &Transform::FilterRows {
            column: "#(x)".into(),
            op: FilterOp::Equals,
            value: Literal::Text("#(x)".into()),
            and: None,
        },
    );
    assert_eq!(t.row_count(), 1);
}

/// Change type with a culture: the texts of another country read, and the step read back by the gear, each
/// type as it was written.
#[test]
fn change_type_with_a_culture_reads_its_texts_and_reads_back() {
    let m = "let\n    Source = #table({\"Day\", \"Price\", \"At\"}, {{\"05/01/2026\", \"1.234,5\", \"10:30\"}})\nin\n    Source";
    let typed = |culture: Option<&str>| {
        let columns = vec![
            ("Day".to_string(), ColumnType::Date),
            ("Price".to_string(), ColumnType::Decimal),
            ("At".to_string(), ColumnType::Time),
        ];
        Transform::ChangeType(columns, culture.map(str::to_string))
            .m("Source")
            .unwrap()
    };
    let read = |culture: Option<&str>| {
        let m = m.replace(
            "in\n    Source",
            &format!(",\n    T = {}\nin\n    T", typed(culture)),
        );
        let m = m.replace("}})\n,", "}}),");
        let t = crate::m::load_m(&m, &Limits::default()).unwrap();
        (col(&t, "Day")[0].clone(), col(&t, "Price")[0].clone())
    };
    let (day, price) = read(Some("de-DE"));
    assert_eq!(price, CellValue::Real(1234.5));
    assert_ne!((day, price), read(Some("en-US")));
    for ty in ColumnType::ALL {
        let step = Transform::ChangeType(vec![("A \"b\"".into(), ty)], Some("de-DE".into()));
        let back = super::transform_parse::settings(&step.m("Prev step").unwrap(), &Limits::default());
        let want = serde_json::json!({"kind": "change_type", "culture": "de-DE",
            "columns": [{"column": "A \"b\"", "type": ty.name()}]});
        assert_eq!(back, Some(("Prev step".to_string(), want)));
    }
}
