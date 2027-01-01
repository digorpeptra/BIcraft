//! Auto date/time applied (File › Options › Current file › Data load, G106): the hidden date
//! table Power BI Desktop gives each date column, built and removed by the engine.
//!
//! Role: create table date relationship
//!
//! With the file's auto date/time on (the model annotation `__PBI_TimeIntelligenceEnabled` =
//! `1`), every date column of an import table that is not on the "many" side of a relationship
//! gets a hidden calculated table `LocalDateTable_<guid>` (`Date` over `CALENDAR` from the first
//! to the last full year of the column's values, then `Year`, `MonthNo`, `Month`, `QuarterNo`,
//! `Quarter`, `Day` and the `Date Hierarchy`), a `datePartOnly` relationship from the column to
//! the table's `Date`, and a default variation that points to it, so DAX reads
//! `'Sales'[OrderDate].[Year]` (Microsoft Learn, "Auto date/time in Power BI Desktop"; the shape
//! is the one recorded in docs/formats/dax-functions.md "Column variations" and opened by Desktop
//! 2.160, docs/formats/pbir.md "Hierarchies and date variations"). Turning the option off removes
//! those tables, their relationships and the variations that point to them.
//!
//! `model.set {auto_date_time}` turns the option on or off and applies it at once; while it is
//! on, [`follow`] gives a column that becomes a date column of an import table in any later
//! model edit (a table loaded, a column added or retyped) its table in the same edit, as Desktop
//! does when data is loaded, and takes it back from a column that leaves those rules (retyped, made the
//! many side of a relationship, gone), unless a formula or the report reads it. Columns that already have a variation are left as they are.

use bicraft_dax::deps::ObjectRef;
use bicraft_model::NameCase;
use bicraft_model::{Annotation, Column, DataType, Partition, Relationship, SemanticModel, Table};
use bicraft_report::Report;
use serde_json::{Value, json};

use crate::edit::{dax_column, dax_measure, new_guid};
use crate::model_props::is_auto_date_table;

/// The model annotation of auto date/time (`"1"` on, `"0"` off).
pub(crate) const ANNOTATION: &str = "__PBI_TimeIntelligenceEnabled";
/// The annotation that marks an auto date table.
const LOCAL_ANNOTATION: &str = "__PBI_LocalDateTable";
/// The annotation of Desktop's template date table (one per model, [`ensure_template`]).
const TEMPLATE_ANNOTATION: &str = "__PBI_TemplateDateTable";
const TEMPLATE_PREFIX: &str = "DateTableTemplate_";
const LOCAL_PREFIX: &str = "LocalDateTable_";
/// The hierarchy of an auto date table.
const HIERARCHY: &str = "Date Hierarchy";
/// The name Desktop gives a column's auto date/time variation.
const VARIATION: &str = "Variation";
/// The annotation that says a `dateTime` column holds times only.
const UNDERLYING: &str = "UnderlyingDateTimeDataType";

/// Whether the model's auto date/time is on (the annotation is `1`).
pub(crate) fn is_on(m: &SemanticModel) -> bool {
    m.annotations
        .iter()
        .any(|a| a.name == ANNOTATION && a.value.trim() == "1")
}

/// Sets the model's auto date/time annotation.
pub(crate) fn set_flag(m: &mut SemanticModel, on: bool) {
    let value = if on { "1" } else { "0" };
    match m.annotations.iter_mut().find(|a| a.name == ANNOTATION) {
        Some(a) => a.value = value.to_string(),
        None => m.annotations.push(Annotation {
            name: ANNOTATION.into(),
            value: value.into(),
        }),
    }
}

fn is_template(t: &Table) -> bool {
    t.name
        .get(..TEMPLATE_PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(TEMPLATE_PREFIX))
        || t.annotations
            .iter()
            .any(|a| a.name == TEMPLATE_ANNOTATION && a.value.eq_ignore_ascii_case("true"))
}

/// Every partition of the table is in import mode (a partition without a mode takes the model's
/// `defaultMode`, import when absent).
fn is_import(m: &SemanticModel, t: &Table) -> bool {
    let default = m
        .extra
        .get("defaultMode")
        .and_then(Value::as_str)
        .unwrap_or("import");
    !t.partitions.is_empty()
        && t.partitions.iter().all(|p| {
            p.mode
                .as_deref()
                .unwrap_or(default)
                .eq_ignore_ascii_case("import")
        })
}

/// A date or date/time column (not one that holds times only).
fn is_date(c: &Column) -> bool {
    c.data_type == DataType::DateTime
        && !c
            .annotations
            .iter()
            .any(|a| a.name == UNDERLYING && a.value.eq_ignore_ascii_case("Time"))
}

/// The column is the "many" side of a relationship (other than one to an auto date table).
fn many_side(m: &SemanticModel, table: &str, column: &str) -> bool {
    let is = |t: &str, c: &str| t.eq_ignore_ascii_case(table) && c.eq_ignore_ascii_case(column);
    let auto = |t: &str| m.table(t).is_some_and(is_auto_date_table);
    m.relationships.iter().any(|r| {
        let from_many = r.from_cardinality.as_deref().unwrap_or("many") == "many";
        let to_many = r.to_cardinality.as_deref() == Some("many");
        (is(&r.from_table, &r.from_column) && from_many && !auto(&r.to_table))
            || (is(&r.to_table, &r.to_column) && to_many && !auto(&r.from_table))
    })
}

/// Whether Desktop gives `t[c]` an auto date table.
fn eligible(m: &SemanticModel, t: &Table, c: &Column) -> bool {
    !is_auto_date_table(t)
        && !is_template(t)
        && is_import(m, t)
        && is_date(c)
        && !many_side(m, &t.name, &c.name)
}

/// The eligible columns that have no variation yet, as (table, column).
fn wanting(m: &SemanticModel) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for t in &m.tables {
        for c in &t.columns {
            if c.extra.get("variations").is_none() && eligible(m, t, c) {
                out.push((t.name.clone(), c.name.clone()));
            }
        }
    }
    out
}

/// A name `prefix<guid>` no table or relationship of the model has.
fn fresh_name(m: &SemanticModel, prefix: &str) -> String {
    loop {
        let name = format!("{prefix}{}", new_guid());
        let taken =
            m.table(&name).is_some() || m.relationships.iter().any(|r| r.name.eq_ignore_ascii_case(&name));
        if !taken {
            return name;
        }
    }
}

/// A hidden calculated column of the auto date tables, with its Desktop format string (`""`:
/// none) and template id.
fn calc(name: &str, data_type: DataType, expression: &str, category: &str, format: &str, id: &str) -> Column {
    let mut c = Column {
        name: name.into(),
        data_type,
        expression: Some(expression.into()),
        format_string: (!format.is_empty()).then(|| format.to_string()),
        data_category: Some(category.into()),
        summarize_by: Some("none".into()),
        lineage_tag: Some(new_guid()),
        is_hidden: true,
        annotations: vec![
            annotation("SummarizationSetBy", "User"),
            annotation("TemplateId", id),
        ],
        ..Default::default()
    };
    c.extra.insert("isDataTypeInferred".into(), json!(true));
    c
}

fn annotation(name: &str, value: &str) -> Annotation {
    Annotation {
        name: name.into(),
        value: value.into(),
    }
}

/// A date table named `name` over the calculated `partition`: Desktop's columns and hierarchy,
/// shared by the template and each column's table (docs/formats/dax-functions.md "Auto date/time
/// applied").
fn date_table(name: &str, partition: String, annotations: Vec<Annotation>) -> Table {
    let mut date = Column {
        name: "Date".into(),
        data_type: DataType::DateTime,
        source_column: Some("[Date]".into()),
        format_string: Some("General Date".into()),
        data_category: Some("PaddedDateTableDates".into()),
        summarize_by: Some("none".into()),
        lineage_tag: Some(new_guid()),
        is_hidden: true,
        annotations: vec![annotation("SummarizationSetBy", "User")],
        ..Default::default()
    };
    date.extra.insert("type".into(), json!("calculatedTableColumn"));
    date.extra.insert("isNameInferred".into(), json!(true));
    date.extra.insert("isDataTypeInferred".into(), json!(true));
    let mut month = calc(
        "Month",
        DataType::String,
        "FORMAT([Date], \"MMMM\")",
        "Months",
        "",
        "Month",
    );
    month.sort_by_column = Some("MonthNo".into());
    let mut quarter = calc(
        "Quarter",
        DataType::String,
        "\"Qtr \" & [QuarterNo]",
        "Quarters",
        "",
        "Quarter",
    );
    quarter.sort_by_column = Some("QuarterNo".into());
    let columns = vec![
        date,
        calc("Year", DataType::Int64, "YEAR([Date])", "Years", "0", "Year"),
        calc(
            "MonthNo",
            DataType::Int64,
            "MONTH([Date])",
            "MonthOfYear",
            "0",
            "MonthNumber",
        ),
        month,
        calc(
            "QuarterNo",
            DataType::Int64,
            "INT(([MonthNo] + 2) / 3)",
            "QuarterOfYear",
            "0",
            "QuarterNumber",
        ),
        quarter,
        calc("Day", DataType::Int64, "DAY([Date])", "DayOfMonth", "0", "Day"),
    ];
    let levels: Vec<Value> = ["Year", "Quarter", "Month", "Day"]
        .iter()
        .enumerate()
        .map(|(i, l)| json!({"name": l, "ordinal": i, "column": l, "lineageTag": new_guid()}))
        .collect();
    let mut t = Table {
        name: name.into(),
        lineage_tag: Some(new_guid()),
        is_hidden: true,
        columns,
        partitions: vec![Partition {
            name: name.into(),
            mode: Some("import".into()),
            source_type: "calculated".into(),
            expression: Some(partition),
            ..Default::default()
        }],
        annotations,
        ..Default::default()
    };
    t.extra.insert(
        "hierarchies".into(),
        json!([{
            "name": HIERARCHY,
            "lineageTag": new_guid(),
            "levels": levels,
            "annotations": [{"name": "TemplateId", "value": "DateHierarchy"}],
        }]),
    );
    t
}

/// The auto date table of `table[column]`, named `name`: from the first to the last full year
/// of the column's values, written as Desktop writes it.
fn local_table(name: &str, table: &str, column: &str) -> Table {
    // the table always quoted, as Desktop writes it
    let source = format!("'{}'{}", table.replace('\'', "''"), dax_measure(column));
    let mut t = date_table(
        name,
        format!("Calendar(Date(Year(MIN({source})), 1, 1), Date(Year(MAX({source})), 12, 31))"),
        vec![annotation(LOCAL_ANNOTATION, "true")],
    );
    t.extra.insert("showAsVariationsOnly".into(), json!(true));
    t
}

/// Desktop's template date table, once per model with auto date tables: hidden, private, one
/// day of 2015, related to nothing.
fn ensure_template(m: &mut SemanticModel) {
    if m.tables.iter().any(is_template) {
        return;
    }
    let name = fresh_name(m, TEMPLATE_PREFIX);
    let mut t = date_table(
        &name,
        "Calendar(Date(2015,1,1), Date(2015,1,1))".into(),
        vec![
            annotation(TEMPLATE_ANNOTATION, "true"),
            annotation("DefaultItem", "DateHierarchy"),
        ],
    );
    t.extra.insert("isPrivate".into(), json!(true));
    m.tables.push(t);
}

/// Gives `table[column]` its auto date table, relationship and default variation; returns the
/// table's name.
fn add_for(m: &mut SemanticModel, table: &str, column: &str) -> Option<String> {
    let name = fresh_name(m, LOCAL_PREFIX);
    let relationship = fresh_name(m, "");
    let t = m.tables.iter_mut().find(|t| t.name.same_name(table))?;
    let c = t.columns.iter_mut().find(|c| c.name.same_name(column))?;
    let variation = json!({
        "name": VARIATION,
        "relationship": relationship,
        "defaultHierarchy": {"table": name, "hierarchy": HIERARCHY},
        "isDefault": true,
    });
    c.extra.insert("variations".into(), json!([variation]));
    let (table, column) = (t.name.clone(), c.name.clone());
    let mut r = Relationship {
        name: relationship,
        from_table: table.clone(),
        from_column: column.clone(),
        to_table: name.clone(),
        to_column: "Date".into(),
        is_active: true,
        ..Default::default()
    };
    r.extra.insert("joinOnDateBehavior".into(), json!("datePartOnly"));
    ensure_template(m);
    m.tables.push(local_table(&name, &table, &column));
    m.relationships.push(r);
    Some(name)
}

/// Gives every eligible column without a variation its auto date table; returns the tables
/// added, as `{table, column, date_table}`.
pub(crate) fn add_all(m: &mut SemanticModel) -> Vec<Value> {
    let mut out = Vec::new();
    for (table, column) in wanting(m) {
        if let Some(name) = add_for(m, &table, &column) {
            out.push(json!({"table": table, "column": column, "date_table": name}));
        }
    }
    out
}

/// The auto date tables of the model.
pub(crate) fn tables(m: &SemanticModel) -> Vec<String> {
    m.tables
        .iter()
        .filter(|t| is_auto_date_table(t))
        .map(|t| t.name.clone())
        .collect()
}

/// Removes every auto date table and Desktop's template date table, the variations that point
/// to one and their relationships; returns (tables, relationships) removed.
pub(crate) fn remove_all(m: &mut SemanticModel) -> (Vec<String>, Vec<String>) {
    let mut gone = tables(m);
    gone.extend(m.tables.iter().filter(|t| is_template(t)).map(|t| t.name.clone()));
    let is_gone = |t: &str| gone.iter().any(|g| g.eq_ignore_ascii_case(t));
    let pointing: Vec<crate::model_props::VarRef> = crate::model_props::all_variations(m)
        .into_iter()
        .filter(|v| v.target.as_deref().is_some_and(is_gone))
        .collect();
    crate::model_props::drop_variations(m, &pointing);
    let mut relationships = Vec::new();
    for t in &gone {
        relationships.extend(crate::model_props::drop_table(m, t));
    }
    (gone, relationships)
}

/// Whether the report reads the variation of `table[column]` (its date hierarchy).
fn report_reads(r: &Report, table: &str, column: &str) -> bool {
    let mut found = false;
    for (_, doc) in crate::refs::raw_documents_ref(r) {
        crate::refs::find_refs(doc, &mut |site| {
            found |= site.variation
                && site.entity.eq_ignore_ascii_case(table)
                && site.property.eq_ignore_ascii_case(column);
        });
        if found {
            return true;
        }
    }
    false
}

/// The auto date tables of `after` whose column had them by the rules in `before` and no longer does, the
/// column gone or not: removed with their relationships and variations, unless a formula or the report
/// still reads them. Returns a note for each.
fn leave(before: &SemanticModel, after: &mut SemanticModel, report: Option<&Report>) -> Vec<String> {
    let mut notes = Vec::new();
    for v in crate::model_props::all_variations(before) {
        let Some(target) = &v.target else { continue };
        let had = before
            .table(&v.table)
            .and_then(|t| t.column(&v.column).map(|c| (t, c)))
            .is_some_and(|(t, c)| eligible(before, t, c));
        let here = |m: &SemanticModel| m.table(target).is_some_and(is_auto_date_table);
        if !had || !here(before) || !here(after) {
            continue;
        }
        let label = dax_column(&v.table, &v.column);
        let now = after
            .table(&v.table)
            .and_then(|t| t.column(&v.column).map(|c| (t, c)));
        if now.is_some_and(|(t, c)| eligible(after, t, c)) {
            continue;
        }
        // the column renamed, or its table: the variation goes on pointing to its date table
        let pointing = crate::model_props::all_variations(after);
        let to_it = |x: &crate::model_props::VarRef| {
            x.target
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(target))
        };
        if now.is_none() && pointing.iter().any(to_it) {
            continue;
        }
        let of = ObjectRef::Table { name: target.clone() };
        let read = report.is_some_and(|r| report_reads(r, &v.table, &v.column));
        if read || !crate::dax_rename::dependants(after, &of).is_empty() {
            notes.push(format!(
                "{label} no longer takes an automatic date table, but {} still reads `{target}`: it is kept",
                if read { "the report" } else { "a formula" }
            ));
            continue;
        }
        let gone: Vec<crate::model_props::VarRef> = pointing.into_iter().filter(to_it).collect();
        crate::model_props::drop_variations(after, &gone);
        crate::model_props::drop_table(after, target);
        notes.push(format!(
            "{label} no longer takes an automatic date table: `{target}` was removed"
        ));
    }
    notes
}

/// After a model edit, with auto date/time on: the columns `after` makes eligible that `before`
/// did not have as eligible (a new table or column, a column now of a date type) get their auto
/// date table, and those it makes ineligible lose theirs ([`leave`]). Returns a note for each.
pub(crate) fn follow(
    before: &SemanticModel,
    after: &mut SemanticModel,
    report: Option<&Report>,
) -> Vec<String> {
    if !is_on(after) {
        return Vec::new();
    }
    let was_eligible = |table: &str, column: &str| {
        before
            .table(table)
            .and_then(|t| t.column(column).map(|c| eligible(before, t, c)))
            .unwrap_or(false)
    };
    let new: Vec<(String, String)> = wanting(after)
        .into_iter()
        .filter(|(t, c)| !was_eligible(t, c))
        .collect();
    let mut notes = leave(before, after, report);
    for (table, column) in new {
        if let Some(name) = add_for(after, &table, &column) {
            notes.push(format!(
                "auto date/time is on: {} got the hidden date table `{name}`",
                dax_column(&table, &column)
            ));
        }
    }
    notes
}
