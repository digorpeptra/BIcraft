//! Generated models that run: the models of `gen_model.rs` a `DataModel` holds, whose queries,
//! calculated tables, columns, measures, calculation items, functions and role filters are real M and
//! DAX over a few rows, so that a test can compare the rows and the answers of queries as well as the
//! metadata. [`queries`] makes the DAX queries. Included with `gen_values.rs` and `gen_model.rs`
//! (see there); needs `bicraft-model`.
#![allow(dead_code)]

use bicraft_model::{DataType, NamedExpression, SemanticModel, Table};
use serde_json::{Value, json};

use super::gen_model::{self, STORED};
use super::gen_values::{Rng, TEXTS};

/// `'T'`, as DAX quotes a table.
pub fn dax_table(name: &str) -> String {
    format!("'{}'", name.replace('\'', "''"))
}

/// `[C]`, as DAX quotes a column or a measure.
pub fn dax_member(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

fn dax_column(table: &str, column: &str) -> String {
    dax_table(table) + &dax_member(column)
}

fn dax_text(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// A text as M writes it, what is no plain character escaped.
fn m_text(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\"\""),
            '#' => out.push_str("#(#)"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{ffff}') => {
                out.push_str(&format!("#({:04x})", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn m_name(s: &str) -> String {
    format!("#{}", m_text(s))
}

/// A cell of a data column. `at`: the row of a key, whose values are all different.
fn cell(rng: &mut Rng, t: DataType, at: Option<usize>, dax: bool) -> String {
    let n = at.unwrap_or_else(|| rng.below(4));
    if at.is_none() && rng.one_in(5) {
        return if dax { "BLANK()" } else { "null" }.to_string();
    }
    let wide = at.is_none();
    match t {
        DataType::Int64 if wide => (*rng.pick(&["-1", "0", "1", "3", "9007199254740993"])).to_string(),
        DataType::Int64 => n.to_string(),
        DataType::Double if wide => (*rng.pick(&["-0.5", "0", "0.1", "1234567.875", "1E+20"])).to_string(),
        DataType::Double => format!("{n}.5"),
        DataType::Decimal if wide => {
            (*rng.pick(&["-2.25", "0", "0.0001", "1.5", "922337203685"])).to_string()
        }
        DataType::Decimal => format!("{n}.25"),
        DataType::DateTime if dax => format!("\"2024-0{}-15\"", n + 1),
        DataType::DateTime if wide => (*rng.pick(&[
            "#datetime(1900, 3, 1, 0, 0, 0)",
            "#datetime(2024, 2, 29, 23, 59, 59)",
            "#datetime(2024, 12, 31, 12, 30, 0)",
        ]))
        .to_string(),
        DataType::DateTime => format!("#datetime(2024, {}, 15, 0, 0, 0)", n + 1),
        DataType::Boolean => (*rng.pick(&["true", "false"])).to_string(),
        _ if dax => dax_text(&format!("text {n}")),
        _ if wide && rng.one_in(2) => m_text(rng.pick::<&str>(TEXTS)),
        _ => m_text(&format!("k{n}")),
    }
}

/// A DAX constant for a filter on a column of type `t`, one of the values [`cell`] gives.
fn constant(t: DataType) -> &'static str {
    match t {
        DataType::Int64 => "1",
        DataType::Double => "0.5",
        DataType::Decimal => "1.5",
        DataType::DateTime => "DATE(2024, 1, 15)",
        DataType::Boolean => "TRUE()",
        _ => "\"k1\"",
    }
}

fn m_type(t: DataType) -> &'static str {
    match t {
        DataType::Int64 => "Int64.Type",
        DataType::Double => "number",
        DataType::Decimal => "Currency.Type",
        DataType::DateTime => "datetime",
        DataType::Boolean => "logical",
        _ => "text",
    }
}

fn dax_type(t: DataType) -> &'static str {
    match t {
        DataType::Int64 => "INTEGER",
        DataType::Double => "DOUBLE",
        DataType::Decimal => "CURRENCY",
        DataType::DateTime => "DATETIME",
        DataType::Boolean => "BOOLEAN",
        _ => "STRING",
    }
}

fn is_group(t: &Table) -> bool {
    t.extra.contains_key("calculationGroup")
}

/// Sets every `expression` under `v` to `text`, or to a text when it formats a value.
fn expressions(v: &mut Value, text: &str) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                match k.as_str() {
                    "formatStringDefinition" => *x = json!({"expression": "\"0.0\""}),
                    "expression" => *x = json!(text),
                    _ => expressions(x, text),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| expressions(x, text)),
        _ => {}
    }
}

/// The model of `seed`.
pub fn model(seed: u64) -> SemanticModel {
    let mut m = gen_model::model(seed, STORED);
    let mut rng = Rng::new(seed ^ 0xDA7A_0000_0000);
    let rng = &mut rng;
    // what functions and calendars ask for, or more
    if m.compatibility_level.is_none_or(|l| l < 1702) {
        m.compatibility_level = Some(*rng.pick(&[1702, 1703]));
    }
    m.culture = Some((*rng.pick(&["en-US", "fr-FR", "he-IL"])).to_string());
    if m.tables.iter().any(is_group) {
        m.extra.insert("discourageImplicitMeasures".into(), json!(true));
    }
    let keys = relationships(&mut m);
    for (i, e) in m.expressions.iter_mut().enumerate() {
        e.expression = match rng.below(3) {
            0 => "\"a \"\"b\"\"\" meta [IsParameterQuery=true, Type=\"Text\", IsParameterQueryRequired=true]"
                .into(),
            1 => format!("{i}"),
            _ => "let\n    Source = (x) => x + 1\nin\n    Source".into(),
        };
        e.extra.shift_remove("mAttributes");
    }
    let shared: Vec<String> = m.expressions.iter().map(|e| e.name.clone()).collect();
    for t in &mut m.tables {
        if is_group(t) {
            if let Some(g) = t.extra.get_mut("calculationGroup") {
                expressions(g, "SELECTEDMEASURE()");
                let items = g.pointer_mut("/calculationItems").and_then(Value::as_array_mut);
                for (i, item) in items.into_iter().flatten().enumerate() {
                    if i > 0 {
                        item["expression"] = json!("VAR x = SELECTEDMEASURE()\nRETURN\n    x & \"\"");
                    }
                }
            }
            continue;
        }
        table(rng, t, &keys, &shared);
    }
    let columns: Vec<(String, String, DataType)> = data_columns(&m);
    let functions = functions(&mut m);
    let mut measures: Vec<String> = Vec::new();
    for t in &mut m.tables {
        for x in &mut t.measures {
            let (table, column, kind) = rng.pick(&columns).clone();
            let c = dax_column(&table, &column);
            x.expression = match rng.below(8) {
                0 => format!("COUNTROWS({})", dax_table(&table)),
                1 => format!("DISTINCTCOUNT({c})"),
                2 if !measures.is_empty() => {
                    format!(
                        "CALCULATE(\n    {},\n    {c} = {}\n)",
                        rng.pick(&measures),
                        constant(kind)
                    )
                }
                3 if !functions.is_empty() => {
                    format!("{}(COUNTROWS({}))", rng.pick(&functions), dax_table(&table))
                }
                4 | 5 if matches!(kind, DataType::Int64 | DataType::Decimal) => format!("SUM({c})"),
                6 if kind != DataType::Boolean => format!("MAX({c})"),
                7 => format!("VAR n = COUNTA({c})\n\nRETURN\n    n + 1 // one more"),
                _ => format!("COUNTBLANK({c})"),
            };
            if let Some(k) = x.extra.get_mut("kpi").and_then(Value::as_object_mut) {
                for key in ["targetExpression", "statusExpression", "trendExpression"] {
                    if k.contains_key(key) {
                        k.insert(key.into(), json!("1"));
                    }
                }
            }
            if let Some(d) = x.extra.get_mut("detailRowsDefinition") {
                *d = json!({"expression": format!("SELECTCOLUMNS({}, \"c\", {c})", dax_table(&table))});
            }
            if let Some(d) = x.extra.get_mut("formatStringDefinition") {
                *d = json!({"expression": "\"0.0\""});
            }
            measures.push(dax_member(&x.name));
        }
    }
    more(rng, &mut m, &columns);
    for r in &mut m.roles {
        for p in &mut r.table_permissions {
            if p.filter_expression.is_none() {
                continue;
            }
            let own = columns.iter().find(|(t, ..)| *t == p.table);
            p.filter_expression =
                own.map(|(t, c, kind)| format!("{} = {}", dax_column(t, c), constant(*kind)));
        }
    }
    m
}

/// A query over a database no test reaches: its table is written without rows (`empty_tables`).
pub const UNRUNNABLE: &str = "let\n    Source = Sql.Database(\"sales.example.com\", \"shop\"),\n    \
                              Sales = Source{[Schema=\"dbo\", Item=\"Sales\"]}[Data]\nin\n    Sales";

/// What `gen_model.rs` leaves out of a stored model: detail rows of a table, the default measure, data
/// sources, partitions of several queries, a source BIcraft cannot run.
fn more(rng: &mut Rng, m: &mut SemanticModel, columns: &[(String, String, DataType)]) {
    for t in m.tables.iter_mut().filter(|t| !is_group(t)) {
        if rng.one_in(6) {
            let own = columns.iter().find(|(table, ..)| *table == t.name);
            if let Some((table, column, _)) = own {
                let c = dax_column(table, column);
                let dax = format!("SELECTCOLUMNS({}, \"c\", {c})", dax_table(table));
                t.extra
                    .insert("defaultDetailRowsDefinition".into(), json!({"expression": dax}));
            }
        }
        // (the rows of a key would come twice)
        let plain =
            t.partitions.iter().all(|p| p.source_type == "m") && !t.extra.contains_key("refreshPolicy");
        if let (true, Some(p)) = (plain && rng.one_in(6), t.partitions.first().cloned()) {
            let mut second = p.clone();
            second.name = format!("{} 2", p.name);
            let dax = p.expression.unwrap_or_default();
            second.expression = Some(format!("Table.FirstN({dax}, 0)"));
            t.partitions.push(second);
        }
    }
    if rng.one_in(12) {
        let plain = |t: &&mut Table| t.partitions.len() == 1 && t.partitions[0].source_type == "m";
        if let Some(t) = m.tables.iter_mut().find(plain) {
            t.partitions[0].expression = Some(UNRUNNABLE.into());
        }
    }
    let named = m
        .tables
        .iter()
        .find_map(|t| Some((t.name.clone(), t.measures.first()?.name.clone())));
    if let (true, Some((table, measure))) = (rng.one_in(6), named) {
        m.extra.insert(
            "defaultMeasure".into(),
            json!({"table": table, "measure": measure}),
        );
    }
    if rng.one_in(6) {
        let address = json!({"server": "sales.example.com", "database": "shop"});
        let list = json!([
            {"name": "Old source", "connectionString": "Data Source=old.example.com", "maxConnections": 4},
            {"type": "structured", "name": "SQL/sales", "connectionDetails": {"protocol": "tds", "address": address}},
        ]);
        m.extra.insert("dataSources".into(), list);
    }
    live_and_ranged(rng, m);
    linguistic(rng, m);
}

/// A table queried live, and one in the ranges of its refresh policy.
fn live_and_ranged(rng: &mut Rng, m: &mut SemanticModel) {
    let joined = |m: &SemanticModel, t: &str| {
        let mut all = m.relationships.iter();
        all.any(|r| r.from_table == t || r.to_table == t)
    };
    let plain: Vec<String> = m
        .tables
        .iter()
        .filter(|t| t.partitions.len() == 1 && t.partitions[0].source_type == "m")
        .filter(|t| t.columns.iter().all(|c| c.expression.is_none()))
        .filter(|t| !t.extra.contains_key("refreshPolicy") && !joined(m, &t.name))
        .map(|t| t.name.clone())
        .collect();
    if let (true, Some(live)) = (rng.one_in(6), plain.first()) {
        let t = m.tables.iter_mut().find(|t| t.name == *live).unwrap();
        t.partitions[0].mode = Some("directQuery".into());
        t.partitions[0].expression = Some(UNRUNNABLE.into());
    }
    let (true, Some(ranged)) = (rng.one_in(6), plain.get(1)) else {
        return;
    };
    for (name, day) in [("RangeStart", "2023, 1, 1"), ("RangeEnd", "2025, 1, 1")] {
        if m.expressions.iter().any(|e| e.name == name) {
            return;
        }
        m.expressions.push(NamedExpression {
            name: name.into(),
            kind: "m".into(),
            expression: format!(
                "#datetime({day}, 0, 0, 0) meta [IsParameterQuery=true, Type=\"DateTime\", IsParameterQueryRequired=true]"
            ),
            ..NamedExpression::default()
        });
    }
    let t = m.tables.iter_mut().find(|t| t.name == *ranged).unwrap();
    let query = t.partitions[0].expression.clone().unwrap_or_default();
    // the rows are those of 2024
    let query = format!(
        "let\n    Rows = {query},\n    Of = Table.SelectRows(Rows, each #datetime(2024, 1, 1, 0, 0, 0) >= RangeStart and #datetime(2024, 1, 1, 0, 0, 0) < RangeEnd)\nin\n    Of"
    );
    let policy = json!({"policyType": "basic", "rollingWindowGranularity": "year", "rollingWindowPeriods": 2,
        "incrementalGranularity": "year", "incrementalPeriods": 1, "sourceExpression": query});
    t.extra.insert("refreshPolicy".into(), policy);
    let range = |year: i32| {
        let mut p = t.partitions[0].clone();
        p.name = year.to_string();
        p.source_type = "policyRange".into();
        p.expression = None;
        p.source_extra
            .insert("start".into(), json!(format!("{year}-01-01T00:00:00")));
        p.source_extra
            .insert("end".into(), json!(format!("{}-01-01T00:00:00", year + 1)));
        p.source_extra.insert("granularity".into(), json!("year"));
        p
    };
    t.partitions = vec![range(2023), range(2024)];
}

/// A linguistic schema over names the model has.
fn linguistic(rng: &mut Rng, m: &mut SemanticModel) {
    let Some((table, column)) = m
        .tables
        .iter()
        .find_map(|t| Some((t.name.clone(), t.columns.first()?.name.clone())))
    else {
        return;
    };
    let cultures = m.extra.get_mut("cultures").and_then(Value::as_array_mut);
    let schema = cultures.into_iter().flatten().find_map(|c| {
        let content = c.pointer_mut("/linguisticMetadata/content")?;
        content.get_mut("Entities")
    });
    if let (true, Some(entities)) = (rng.one_in(2), schema) {
        *entities = json!({
            "the_table": {"Definition": {"Binding": {"ConceptualEntity": table}}, "State": "Generated",
                "Terms": [{"sold \"things\"": {"State": "Suggested"}}]},
            "the_table.column": {"Definition": {"Binding": {"ConceptualEntity": table,
                "ConceptualProperty": column}}, "State": "Generated", "Terms": [{"été": {}}]},
        });
    }
}

/// Makes the relationships ones that load, and gives the columns whose values must all differ.
fn relationships(m: &mut SemanticModel) -> Vec<(String, String)> {
    let mut keys = Vec::new();
    // the tables an active relationship joins already
    let mut groups: Vec<Vec<String>> = Vec::new();
    for r in &mut m.relationships {
        if r.to_cardinality.as_deref() != Some("many") {
            keys.push((r.to_table.clone(), r.to_column.clone()));
        }
        if r.from_cardinality.as_deref() == Some("one") {
            keys.push((r.from_table.clone(), r.from_column.clone()));
        }
        let at = |t: &String| groups.iter().position(|g| g.contains(t));
        if !r.is_active {
            continue;
        }
        match (at(&r.from_table), at(&r.to_table)) {
            (Some(a), Some(b)) if a == b => {
                r.is_active = false;
                r.extra.shift_remove("isActive");
            }
            (a, b) => {
                let mut joined = vec![r.from_table.clone(), r.to_table.clone()];
                let mut at: Vec<usize> = a.into_iter().chain(b).collect();
                at.sort_unstable();
                for i in at.into_iter().rev() {
                    joined.extend(groups.remove(i));
                }
                groups.push(joined);
            }
        }
    }
    for t in &m.tables {
        for c in &t.columns {
            let set = |key: &str, v: bool| c.extra.get(key) == Some(&json!(v));
            if set("isKey", true) || set("isUnique", true) || set("isNullable", false) {
                keys.push((t.name.clone(), c.name.clone()));
            }
        }
    }
    keys
}

/// Every column of the tables with rows: (table, column, type).
fn data_columns(m: &SemanticModel) -> Vec<(String, String, DataType)> {
    let tables = m.tables.iter().filter(|t| !is_group(t));
    tables
        .flat_map(|t| {
            t.columns
                .iter()
                .map(|c| (t.name.clone(), c.name.clone(), c.data_type))
        })
        .collect()
}

fn functions(m: &mut SemanticModel) -> Vec<String> {
    let mut names = Vec::new();
    let list = m.extra.get_mut("functions").and_then(Value::as_array_mut);
    for (i, f) in list.into_iter().flatten().enumerate() {
        let n = format!("Shop.Fn_{i}");
        f["name"] = json!(n);
        f["expression"] = json!(["(x) => x + 1", "(\n    x : NUMERIC // a number\n) =>\n    x * 2"][i % 2]);
        names.push(n);
    }
    names
}

/// Gives `t` its rows: a query or a calculated table, and calculated columns over them.
fn table(rng: &mut Rng, t: &mut Table, keys: &[(String, String)], shared: &[String]) {
    let calculated = t.partitions.iter().any(|p| p.source_type == "calculated");
    let key = |c: &str| keys.iter().any(|(x, y)| *x == t.name && y == c);
    let kept: Vec<bool> = t.columns.iter().map(|c| key(&c.name)).collect();
    let mut used = Vec::new();
    let any_data = t.columns.iter().any(|c| c.expression.is_none());
    for (i, c) in t.columns.iter_mut().enumerate() {
        if kept[i] || (i == 0 && !any_data) {
            c.expression = None;
        }
        if c.expression.is_some() {
            c.extra.shift_remove("type");
            continue;
        }
        if calculated {
            c.source_column = Some(dax_member(&c.name));
            c.extra.insert("type".into(), json!("calculatedTableColumn"));
        } else {
            c.extra.shift_remove("isDataTypeInferred");
            c.extra.shift_remove("isNameInferred");
            let own = rng.one_in(2);
            let source = if own { c.name.clone() } else { format!("src {i}") };
            used.push(source.clone());
            c.source_column = Some(source);
        }
    }
    let data: Vec<(String, String, DataType, bool)> = t
        .columns
        .iter()
        .zip(&kept)
        .filter(|(c, _)| c.expression.is_none())
        .map(|(c, k)| {
            (
                c.name.clone(),
                c.source_column.clone().unwrap_or_default(),
                c.data_type,
                *k,
            )
        })
        .collect();
    let (first, ..) = data[0].clone();
    let first = dax_column(&t.name, &first);
    for c in t.columns.iter_mut().filter(|c| c.expression.is_some()) {
        let blank = format!("ISBLANK({first})");
        c.expression = Some(match c.data_type {
            DataType::Int64 => format!("IF({blank}, 1, 2)"),
            DataType::Double => format!("IF({blank}, 0.5, 1.5)"),
            DataType::Decimal => format!("CURRENCY(\n    IF({blank}, 0.5, 1.5)\n)"),
            DataType::DateTime => format!("DATE(2024, 1, IF({blank}, 1, 2))"),
            DataType::Boolean => blank,
            _ => format!("IF({blank}, \"none\", \"some\")"),
        });
    }
    let rows: Vec<String> = (0..usize::from(calculated) + rng.below(6))
        .map(|row| {
            let cells: Vec<String> = data
                .iter()
                .map(|(_, _, kind, key)| cell(rng, *kind, key.then_some(row), calculated))
                .collect();
            format!("{{{}}}", cells.join(", "))
        })
        .collect();
    let rows = rows.join(", ");
    let query = if calculated {
        let columns: Vec<String> = data
            .iter()
            .map(|(n, _, kind, _)| format!("{}, {}", dax_text(n), dax_type(*kind)))
            .collect();
        format!("DATATABLE(\n    {},\n    {{{rows}}}\n)", columns.join(", "))
    } else {
        let columns: Vec<String> = data
            .iter()
            .map(|(_, s, kind, _)| format!("{} = {}", m_name(s), m_type(*kind)))
            .collect();
        let made = format!("#table(type table [{}], {{{rows}}})", columns.join(", "));
        match shared.first().filter(|_| rng.one_in(2)) {
            Some(s) => format!(
                "let\n    Shared = {},\n    Source = {made}\nin\n    Source",
                m_name(s)
            ),
            None => made,
        }
    };
    for p in &mut t.partitions {
        p.mode = Some("import".into());
        p.expression = Some(query.clone());
        // for a DirectQuery partition only
        p.extra.shift_remove("dataCoverageDefinition");
        p.extra.shift_remove("dataView");
    }
    if let Some(o) = t.extra.get_mut("refreshPolicy").and_then(Value::as_object_mut) {
        for k in ["pollingExpression", "sourceExpression"] {
            if o.contains_key(k) {
                o.insert(k.into(), json!(query));
            }
        }
    }
}

/// `count` queries over `m`: the rows of each table, then measures, filters, groupings, calculation
/// items and functions.
pub fn queries(m: &SemanticModel, seed: u64, count: usize) -> Vec<String> {
    let mut rng = Rng::new(seed ^ 0x0DA5_0000_0000);
    let rng = &mut rng;
    let tables: Vec<&Table> = m
        .tables
        .iter()
        .filter(|t| !is_group(t) && !t.columns.is_empty())
        .collect();
    let columns = data_columns(m);
    let mut out: Vec<String> = tables
        .iter()
        .map(|t| format!("EVALUATE {}", dax_table(&t.name)))
        .collect();
    if tables.is_empty() || columns.is_empty() {
        return out;
    }
    let measures: Vec<String> = m
        .tables
        .iter()
        .flat_map(|t| &t.measures)
        .map(|x| dax_member(&x.name))
        .collect();
    let functions: Vec<&str> = m
        .extra
        .get("functions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f["name"].as_str())
        .collect();
    let group = m
        .tables
        .iter()
        .find(|t| is_group(t))
        .and_then(|t| Some((t, t.columns.first()?)));
    while out.len() < count {
        let (table, column, kind) = rng.pick(&columns);
        let (c, t) = (dax_column(table, column), dax_table(table));
        let (table2, column2, _) = rng.pick(&columns);
        let other = dax_column(table2, column2);
        let measure = if measures.is_empty() {
            format!("COUNTROWS({t})")
        } else {
            rng.pick(&measures).clone()
        };
        out.push(match rng.below(8) {
            0 => format!("EVALUATE SUMMARIZECOLUMNS({c}, \"m\", {measure})"),
            1 => format!("EVALUATE ROW(\"m\", {measure}, \"n\", COUNTROWS({t}))"),
            2 => format!(
                "EVALUATE CALCULATETABLE(VALUES({other}), {c} = {})",
                constant(*kind)
            ),
            3 => format!(
                "EVALUATE ADDCOLUMNS(VALUES({c}), \"n\", CALCULATE(COUNTROWS({})))",
                dax_table(table2)
            ),
            4 => format!(
                "EVALUATE ROW(\"m\", CALCULATE({measure}, {c} = {}))",
                constant(*kind)
            ),
            5 => match group {
                Some((g, name)) => {
                    format!(
                        "EVALUATE SUMMARIZECOLUMNS({}, \"m\", {measure})",
                        dax_column(&g.name, &name.name)
                    )
                }
                None => format!("EVALUATE FILTER({t}, NOT ISBLANK({c}))"),
            },
            6 if !functions.is_empty() => format!("EVALUATE ROW(\"f\", {}(3))", rng.pick(&functions)),
            _ => format!("EVALUATE ROW(\"d\", DISTINCTCOUNT({c}), \"m\", MAX({other}))"),
        });
    }
    out
}
