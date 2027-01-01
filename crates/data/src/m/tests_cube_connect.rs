//! Cubes of a connector that runs its own reports (`Source::folds_cube`, Google Analytics):
//! the cube functions that choose a view fold into one `CubeQuery`, checked against the same
//! cube functions evaluated locally over the facts; the other cube functions are refused.

use std::sync::{Arc, Mutex};

use super::*;
use crate::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, Connectors, CubeColumn, CubeQuery, NavEntry,
    RemoteColumn, RemoteQuery, RemoteRows, RemoteType, RemoteValue, Source,
};

/// The facts behind the fake cube: city, channel, users.
const FACTS: &[(&str, &str, i64)] = &[
    ("Paris", "web", 3),
    ("Lyon", "app", 5),
    ("Paris", "app", 7),
    ("Nantes", "web", 1),
    ("Lyon", "web", 2),
];

struct FakeCube(Arc<Mutex<Vec<CubeQuery>>>);

impl Connector for FakeCube {
    fn name(&self) -> &'static str {
        "fakecube"
    }
    fn handles(&self, function: &str) -> bool {
        function == "FakeCube.Accounts"
    }
    fn open(&self, _: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Ok(Box::new(CubeSource(Arc::clone(&self.0))))
    }
}

struct CubeSource(Arc<Mutex<Vec<CubeQuery>>>);

fn col(name: &str, ty: RemoteType) -> RemoteColumn {
    RemoteColumn {
        name: name.into(),
        ty,
        comparable: true,
        padded_text: false,
        binary_collation: None,
    }
}

impl Source for CubeSource {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }
    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        let (name, leaf) = if path.is_empty() {
            ("acct", false)
        } else {
            ("prop", true)
        };
        Ok(vec![NavEntry {
            name: name.into(),
            kind: if leaf { "Cube" } else { "Folder" }.into(),
            leaf,
            fields: vec![("Id".into(), format!("{name}-1"))],
        }])
    }
    fn fields(&self, _: &[String]) -> &'static [&'static str] {
        &["Id"]
    }

    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(vec![
            col("city", RemoteType::Text),
            col("channel", RemoteType::Text),
            col("users", RemoteType::Int64),
        ])
    }
    fn fetch(&mut self, _: &RemoteQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            "a cube is read through fetch_cube",
        ))
    }
    fn folds_cube(&self) -> bool {
        true
    }
    /// The view grouped by the dimension columns in order of first appearance (as the local cube
    /// view groups), each measure the sum of `users`.
    fn fetch_cube(&mut self, q: &CubeQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        self.0.lock().unwrap().push(q.clone());
        let field = |f: &(&str, &str, i64), d: &str| match d {
            "city" => f.0.to_string(),
            "channel" => f.1.to_string(),
            other => panic!("dimension {other}"),
        };
        let dims: Vec<&str> = q
            .columns
            .iter()
            .filter_map(|c| match c {
                CubeColumn::Dimension { attribute, .. } => Some(attribute.as_str()),
                CubeColumn::Measure { .. } => None,
            })
            .collect();
        let mut groups: Vec<(Vec<String>, i64)> = Vec::new();
        if !q.columns.is_empty() {
            for f in FACTS {
                let key: Vec<String> = dims.iter().map(|d| field(f, d)).collect();
                match groups.iter_mut().find(|(k, _)| *k == key) {
                    Some(g) => g.1 += f.2,
                    None => groups.push((key, f.2)),
                }
            }
        }
        let columns = q
            .columns
            .iter()
            .map(|c| match c {
                CubeColumn::Dimension { name, .. } => col(name, RemoteType::Text),
                CubeColumn::Measure { name, .. } => col(name, RemoteType::Int64),
            })
            .collect();
        let take = q.limit.map_or(usize::MAX, |l| l as usize);
        let rows: Vec<Vec<RemoteValue>> = groups
            .into_iter()
            .map(|(key, users)| {
                let mut k = key.into_iter();
                q.columns
                    .iter()
                    .map(|c| match c {
                        CubeColumn::Dimension { .. } => RemoteValue::Text(k.next().unwrap()),
                        CubeColumn::Measure { .. } => RemoteValue::Int(users),
                    })
                    .collect()
            })
            .filter(|row: &Vec<RemoteValue>| {
                let cell = |name: &str| {
                    let i = q.columns.iter().position(|c| c.name() == name)?;
                    row.get(i).cloned()
                };
                q.filter.iter().all(|p| p.holds(&cell).unwrap())
            })
            .take(take)
            .collect();
        Ok(RemoteRows { columns, rows })
    }
}

fn opts() -> (SourceOptions, Arc<Mutex<Vec<CubeQuery>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(FakeCube(Arc::clone(&log))));
    (
        SourceOptions {
            connectors,
            ..SourceOptions::default()
        },
        log,
    )
}

const PROPERTY: &str =
    "FakeCube.Accounts([Implementation=\"2.0\"]){[Id=\"acct-1\"]}[Data]{[Id=\"prop-1\"]}[Data]";

/// The facts as a local table, whose own cube view the evaluator builds.
fn local_facts() -> String {
    let rows: Vec<String> = FACTS
        .iter()
        .map(|(c, ch, u)| format!("{{\"{c}\", \"{ch}\", {u}}}"))
        .collect();
    format!(
        "#table(type table [city = text, channel = text, users = Int64.Type], {{{}}})",
        rows.join(", ")
    )
}

/// `steps` (with `$C` the cube) over the connector's cube and over the local facts.
fn both(steps: &str) -> (TableData, TableData, Vec<CubeQuery>) {
    let (o, log) = opts();
    let folded = load_m_with(&steps.replace("$C", PROPERTY), &o).unwrap();
    let queries = log.lock().unwrap().clone();
    let local = load_m_with(&steps.replace("$C", &local_facts()), &o).unwrap();
    (folded, local, queries)
}

fn values(t: &TableData) -> Vec<(String, Vec<CellValue>)> {
    t.columns()
        .iter()
        .map(|c| (c.name.clone(), c.values.clone()))
        .collect()
}

#[test]
fn a_cube_transform_folds_into_one_report() {
    let (folded, local, queries) = both(
        "Cube.Transform($C, {{Cube.AddAndExpandDimensionColumn, \"city\", {\"city\"}, {\"City\"}}, \
         {Cube.AddMeasureColumn, \"Users\", \"users\"}})",
    );
    assert_eq!(values(&folded), values(&local));
    assert_eq!(
        queries,
        vec![CubeQuery {
            table: vec!["acct".into(), "prop".into()],
            columns: vec![
                CubeColumn::Dimension {
                    dimension: "city".into(),
                    attribute: "city".into(),
                    name: "City".into(),
                },
                CubeColumn::Measure {
                    measure: "users".into(),
                    name: "Users".into(),
                },
            ],
            filter: Vec::new(),
            limit: None,
        }]
    );
}

#[test]
fn chained_cube_steps_collapse_and_first_rows_fold() {
    let (folded, local, queries) = both(
        "Table.FirstN(Cube.CollapseAndRemoveColumns(Cube.AddMeasureColumn(Cube.AddAndExpandDimensionColumn(\
         Cube.AddAndExpandDimensionColumn($C, \"channel\", {\"channel\"}), \"city\", {\"city\"}), \"U\", \"users\"), \
         {\"channel\"}), 2)",
    );
    assert_eq!(values(&folded), values(&local));
    let q = queries.last().unwrap();
    assert_eq!(q.limit, Some(2));
    let names: Vec<&str> = q.columns.iter().map(CubeColumn::name).collect();
    assert_eq!(names, ["city", "U"]);
    assert_eq!(queries.len(), 1, "{queries:?}");
}

#[test]
fn other_steps_run_over_the_reports_rows() {
    let (folded, local, queries) = both(
        "Table.SelectRows(Cube.Transform($C, {{Cube.AddAndExpandDimensionColumn, \"city\", {\"city\"}}, \
         {Cube.AddMeasureColumn, \"Users\", \"users\"}}), each Text.StartsWith([city], \"L\"))",
    );
    assert_eq!(values(&folded), values(&local));
    assert_eq!(folded.row_count(), 1);
    assert_eq!(queries.len(), 1);
    assert!(queries[0].filter.is_empty(), "{queries:?}");
}

#[test]
fn a_filter_on_the_view_folds_into_the_report_before_its_first_rows() {
    let (folded, local, queries) = both(
        "Table.FirstN(Table.SelectRows(Cube.Transform($C, {{Cube.AddAndExpandDimensionColumn, \"city\", \
         {\"city\"}, {\"City\"}}, {Cube.AddMeasureColumn, \"Users\", \"users\"}}), each [Users] > 4 and \
         [City] <> \"Paris\"), 1)",
    );
    assert_eq!(values(&folded), values(&local));
    assert_eq!(folded.row_count(), 1);
    assert_eq!(queries.len(), 1, "{queries:?}");
    assert_eq!(queries[0].filter.len(), 1, "{queries:?}");
    assert_eq!(queries[0].limit, Some(1));
}

#[test]
fn a_cube_without_columns_is_an_empty_view() {
    let (o, log) = opts();
    let t = load_m_with(
        &format!("#table({{\"n\"}}, {{{{Table.RowCount({PROPERTY})}}}})"),
        &o,
    )
    .unwrap();
    assert_eq!(t.columns()[0].values, vec![CellValue::Int(0)]);
    assert!(log.lock().unwrap().iter().all(|q| q.columns.is_empty()));
}

#[test]
fn cube_functions_that_need_the_facts_are_refused() {
    let (o, log) = opts();
    for e in [
        format!("Cube.Dimensions({PROPERTY})"),
        format!("Cube.ApplyParameter({PROPERTY}, \"p\", {{}})"),
        format!("Cube.AddMeasureColumn({PROPERTY}, \"U\", each Table.RowCount(_))"),
        format!(
            "Cube.Transform({PROPERTY}, {{{{Cube.AddAndExpandDimensionColumn, \"city\", {{\"city\"}}}}, \
             {{Cube.ReplaceDimensions, #table({{\"Name\", \"Data\"}}, {{}})}}}})"
        ),
    ] {
        let r = load_m_with(&e, &o);
        assert!(
            matches!(&r, Err(Error::UnsupportedSource(m)) if m.contains("fakecube")),
            "{e}: {r:?}"
        );
    }
    // a duplicate name and a collapse of a column the view lacks are M errors
    for e in [
        format!(
            "Cube.AddMeasureColumn(Cube.AddAndExpandDimensionColumn({PROPERTY}, \"city\", {{\"city\"}}, {{\"X\"}}), \"X\", \"users\")"
        ),
        format!("Cube.CollapseAndRemoveColumns({PROPERTY}, {{\"city\"}})"),
    ] {
        let r = load_m_with(&e, &o);
        assert!(
            matches!(&r, Err(Error::Evaluation { reason, .. }) if reason == "Expression.Error"),
            "{e}: {r:?}"
        );
    }
    assert!(log.lock().unwrap().is_empty(), "nothing reaches the source");
}
