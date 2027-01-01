//! `column.group`: Power BI Desktop's New group on a column (Data pane â€º New group, Column tools
//! â€º Data groups), as `docs/formats/groups.md` describes it.
//!
//! A group is a calculated column next to the grouped one, with the `GroupingMetadata` extended
//! property naming the column it groups:
//!
//! - a **list** group maps values to named groups with `SWITCH(TRUE, â€¦)`; a blank value that no
//!   group lists is `(Blank)`, the values left out go to `Other` (or keep their own value);
//! - a **bin** group puts numbers into bins of a size or into a number of equal bins between the
//!   column's minimum and maximum, and dates into bins of years, months, days, hours, minutes or
//!   seconds, with the DAX, unit codes and `GroupingDesignState` Desktop writes for its own bins.
//!
//! [`column_definition`] reads a group column back (the Edit groups dialog, the snapshot).

use bicraft_dax::ast::Expr;
use bicraft_daxlang::{column_ref, number_literal, text_literal};
use bicraft_model::{Column, DataType, SemanticModel};
use bicraft_vertipaq::system::{EquivalenceKey, TextStorage};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::edit::{Edit, apply, check_name, new_guid, table_index};
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::report::opt_num;

/// The extended property that marks a group column.
pub(crate) const GROUPING_METADATA: &str = "GroupingMetadata";
/// The text of a blank value that no group lists.
const BLANK_GROUP: &str = "(Blank)";
/// The group of the values no group lists, when `other` is on.
const OTHER_GROUP: &str = "Other";
/// Most groups, and most values over all groups.
const MAX_GROUPS: usize = 1_000;
const MAX_VALUES: usize = 10_000;
/// Most bins of a bin count.
const MAX_BINS: f64 = 10_000.0;
/// The kinds and the date units.
pub(crate) const KINDS: &[&str] = &["list", "bin"];
pub(crate) const UNITS: &[&str] = &["number", "year", "month", "day", "hour", "minute", "second"];

/// The JSON number of `x` (whole numbers without a fraction).
fn json_number(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9e15 {
        json!(x as i64)
    } else {
        json!(x)
    }
}

fn is_number(t: DataType) -> bool {
    matches!(t, DataType::Int64 | DataType::Double | DataType::Decimal)
}

/// A date `YYYY-MM-DD` (a time after it is ignored) as its parts.
fn date_parts(s: &str) -> Option<(i64, i64, i64)> {
    let d = s.get(..10)?;
    let mut it = d.split('-');
    let y: i64 = it.next()?.parse().ok()?;
    let m: i64 = it.next()?.parse().ok()?;
    let day: i64 = it.next()?.parse().ok()?;
    ((1..=9999).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&day)).then_some((y, m, day))
}

/// One listed value as a DAX literal of the column's type; `None` is a blank.
pub(crate) fn literal(v: &Value, t: DataType) -> Result<Option<String>, String> {
    Ok(Some(match (v, t) {
        (Value::Null, _) => return Ok(None),
        (Value::String(s), DataType::String) => text_literal(s),
        (Value::String(s), DataType::DateTime) => {
            let (y, m, d) = date_parts(s).ok_or_else(|| format!("`{s}` is not a date (YYYY-MM-DD)"))?;
            format!("DATE({y}, {m}, {d})")
        }
        (Value::Number(n), _) if is_number(t) => {
            let x = n
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or("a value is not a finite number")?;
            number_literal(x)
        }
        (Value::Bool(b), DataType::Boolean) => (if *b { "TRUE" } else { "FALSE" }).to_string(),
        (v, t) => {
            return Err(format!(
                "the value {v} does not fit the column's type ({})",
                t.as_tmsl().unwrap_or("unknown")
            ));
        }
    }))
}

/// A `json` extended property `GroupingMetadata` of `table[column]`, with `binning` when given.
fn metadata(table: &str, column: &str, binning: Option<Value>) -> Value {
    let mut v = json!({
        "version": 0,
        "groupedColumns": [{"Column": {"Expression": {"SourceRef": {"Entity": table}}, "Property": column}}],
    });
    if let Some(b) = binning {
        v["binningMetadata"] = b;
    }
    json!({"type": "json", "name": GROUPING_METADATA, "value": v})
}

/// The annotation in which Power BI Desktop keeps its Groups dialog's state; its Edit groups
/// lists the groups of a list group from it (Desktop 2.159.1231.0, docs/formats/groups.md).
pub(crate) const GROUPING_DESIGN_STATE: &str = "GroupingDesignState";

/// One listed value as a query literal (`'text'`, `1L`, `1.5D`, `true`,
/// `datetime'2025-01-31T00:00:00'`), as the public `semanticQuery` schema writes literals.
fn query_literal(v: &Value, t: DataType) -> Option<String> {
    Some(match (v, t) {
        (Value::String(s), DataType::String) => format!("'{}'", s.replace('\'', "''")),
        (Value::String(s), DataType::DateTime) => {
            let (y, m, d) = date_parts(s)?;
            format!("datetime'{y:04}-{m:02}-{d:02}T00:00:00'")
        }
        (Value::Number(n), DataType::Int64) => format!("{}L", number_literal(n.as_f64()?)),
        (Value::Number(n), DataType::Double) => format!("{}D", number_literal(n.as_f64()?)),
        (Value::Number(n), DataType::Decimal) => format!("{}M", number_literal(n.as_f64()?)),
        (Value::Bool(b), DataType::Boolean) => b.to_string(),
        _ => return None,
    })
}

/// The `GroupingDesignState` of a list group, as Desktop writes it for its own: the grouped
/// column through a source alias, a `(Blank)` placeholder item, one item per group with an `In`
/// of its values, and an `Other` item when `other` is on. Desktop has no blank member: when a
/// group lists a blank, the placeholder item takes that group's name and the blank stays out of
/// its `In`. Desktop 2.160.1151.0's Edit groups opens this form (it never finished loading one
/// with a `null` literal) and, if the dialog is confirmed, sends the blank back to its own
/// `(Blank)` (docs/formats/groups.md).
fn design_state(table: &str, column: &str, dt: DataType, groups: &[Group], other: bool) -> Option<String> {
    let (mut state, col) = design_header(table, column);
    let blank_group = groups
        .iter()
        .find(|g| g.values.iter().any(Value::is_null))
        .map_or(BLANK_GROUP, |g| g.name.as_str());
    let mut items = vec![json!({"DisplayName": blank_group, "BlankDefaultPlaceholder": true})];
    for g in groups {
        let values = g
            .values
            .iter()
            .filter(|v| !v.is_null())
            .map(|v| query_literal(v, dt).map(|l| json!([{"Literal": {"Value": l}}])))
            .collect::<Option<Vec<_>>>()?;
        if values.is_empty() {
            // a group of the blank only: the placeholder item carries its name
            continue;
        }
        items.push(json!({"DisplayName": g.name,
                          "Expression": {"In": {"Expressions": [col], "Values": values}}}));
    }
    if other {
        items.push(json!({"DisplayName": OTHER_GROUP}));
    }
    state["GroupItems"] = Value::Array(items);
    Some(state.to_string())
}

/// The start of a design state of `table[column]`: `{Version, Sources, GroupedColumns}` (the
/// source alias is the table name's first letter in lower case, as Desktop's `s` for `Sales`),
/// and the grouped column through that alias.
fn design_header(table: &str, column: &str) -> (Value, Value) {
    let alias = table
        .chars()
        .next()
        .filter(char::is_ascii_alphabetic)
        .map_or_else(|| "t".to_string(), |c| c.to_ascii_lowercase().to_string());
    let col = json!({"Column": {"Expression": {"SourceRef": {"Source": alias}}, "Property": column}});
    let state = json!({"Version": 0, "Sources": [{"Name": alias, "Entity": table}], "GroupedColumns": [col]});
    (state, col)
}

/// How a bin group bins, for its design state.
enum BinBy {
    /// Bins of `size` (of a date `unit`, or numbers).
    Size { size: f64, unit: &'static str },
    /// `count` equal bins between the column's minimum and maximum.
    Count(f64),
}

/// The `GroupingDesignState` of a bin group, as Desktop writes it for its own: a `BinItem` whose
/// expression is the public `semanticQuery` `Floor` (a size, with a `TimeUnit` for dates) or the
/// `Min` member of a `Discretize` (a number of bins).
fn bin_design_state(table: &str, column: &str, by: &BinBy) -> String {
    let (mut state, col) = design_header(table, column);
    let item = match by {
        BinBy::Size { size, unit } => {
            let mut floor = json!({"Expression": col, "Size": size});
            if let Some(t) = time_unit(unit) {
                floor["TimeUnit"] = json!(t);
            }
            json!({"Floor": floor})
        }
        BinBy::Count(n) => json!({"Member": {
            "Expression": {"Discretize": {"Expression": col, "Count": json_number(*n)}},
            "Member": "Min",
        }}),
    };
    state["BinItem"] = json!({"Expression": item});
    state.to_string()
}

/// Puts the design state on the column in place of any, or removes it with `None`.
fn set_design_state(c: &mut Column, state: Option<&str>) {
    c.annotations.retain(|a| a.name != GROUPING_DESIGN_STATE);
    if let Some(v) = state {
        c.annotations.push(bicraft_model::Annotation {
            name: GROUPING_DESIGN_STATE.into(),
            value: v.to_string(),
        });
    }
}

/// The column's `GroupingMetadata` value, when it is a group column.
fn grouping(c: &Column) -> Option<&Value> {
    c.extra
        .get("extendedProperties")?
        .as_array()?
        .iter()
        .find(|e| e.get("name").and_then(Value::as_str) == Some(GROUPING_METADATA))?
        .get("value")
}

/// Whether `table[column]` is a group or bin column (it has `GroupingMetadata`).
pub(crate) fn is_group_column(m: &SemanticModel, table: &str, column: &str) -> bool {
    m.table(table)
        .and_then(|t| t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(column)))
        .is_some_and(|c| grouping(c).is_some())
}

/// One group of a list: its name and its values (`None` a blank).
struct Group {
    name: String,
    values: Vec<Value>,
}

fn parse_groups(p: &Value) -> Result<Vec<Group>, String> {
    let list = match p.get("groups") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(_) => return Err("`groups` must be a list of {name, values}".into()),
    };
    if list.len() > MAX_GROUPS {
        return Err(format!("at most {MAX_GROUPS} groups"));
    }
    let mut out: Vec<Group> = Vec::with_capacity(list.len());
    let mut total = 0usize;
    for (i, g) in list.iter().enumerate() {
        allow(g, &["name", "values"]).map_err(|e| format!("groups[{i}]: {e}"))?;
        let name = str_param(g, "name").map_err(|e| format!("groups[{i}]: {e}"))?;
        check_name("group", name).map_err(|e| format!("groups[{i}]: {e}"))?;
        if out.iter().any(|o| o.name.eq_ignore_ascii_case(name)) {
            return Err(format!("groups[{i}]: the group `{name}` is listed twice"));
        }
        let values = match g.get("values") {
            Some(Value::Array(a)) if !a.is_empty() => a.clone(),
            _ => return Err(format!("groups[{i}]: `values` must list at least one value")),
        };
        total = total.saturating_add(values.len());
        if total > MAX_VALUES {
            return Err(format!("at most {MAX_VALUES} values over all groups"));
        }
        out.push(Group {
            name: name.to_string(),
            values,
        });
    }
    Ok(out)
}

/// What tells two listed values apart: texts as the model stores them (docs/dev/text-order.md).
#[derive(PartialEq, Eq, Hash)]
enum ValueKey {
    Text(EquivalenceKey),
    Other(String),
}

fn value_key(v: &Value, keys: &TextStorage) -> ValueKey {
    match v {
        Value::String(s) => ValueKey::Text(keys.equivalence_key(s)),
        other => ValueKey::Other(other.to_string()),
    }
}

/// `SWITCH(TRUE, â€¦)` of a list group.
fn list_expression(
    c: &str,
    dt: DataType,
    groups: &[Group],
    other: bool,
    keys: &TextStorage,
) -> Result<String, String> {
    let mut seen = std::collections::HashSet::new();
    let mut branches: Vec<(String, String)> = Vec::new();
    let mut blank_grouped = false;
    for g in groups {
        let mut lits = Vec::new();
        let mut blank = false;
        for v in &g.values {
            if !seen.insert(value_key(v, keys)) {
                return Err(format!("the value {v} is in more than one group"));
            }
            match literal(v, dt)? {
                Some(l) => lits.push(l),
                None => blank = true,
            }
        }
        let mut cond = Vec::new();
        if blank {
            blank_grouped = true;
            cond.push(format!("ISBLANK({c})"));
        }
        if !lits.is_empty() {
            cond.push(format!("{c} IN {{{}}}", lits.join(", ")));
        }
        branches.push((cond.join(" || "), text_literal(&g.name)));
    }
    let mut lines = vec!["TRUE".to_string()];
    if !blank_grouped {
        lines.push(format!("ISBLANK({c}), {}", text_literal(BLANK_GROUP)));
    }
    for (cond, name) in branches {
        lines.push(format!("{cond}, {name}"));
    }
    lines.push(if other {
        text_literal(OTHER_GROUP)
    } else if dt == DataType::String {
        c.to_string()
    } else {
        format!("{c} & \"\"")
    });
    Ok(format!("SWITCH(\n    {}\n)", lines.join(",\n    ")))
}

/// `body` for the non-blank values of `c`, a blank for a blank.
fn unless_blank(c: &str, body: &str) -> String {
    format!("IF(\n    ISBLANK({c}),\n    BLANK(),\n    {body}\n)")
}

/// The bin expression of a date column by `unit` of `n` units, in Desktop's form: years and
/// months restart each year; days count from day 1 of the date serial numbers; hours, minutes and
/// seconds floor the fraction of the day.
fn date_bins(c: &str, unit: &str, n: i64) -> String {
    let body = match (unit, n) {
        ("year", 1) => format!("DATE(YEAR({c}), 1, 1)"),
        ("year", n) => format!("DATE(INT(YEAR({c}) / {n}) * {n}, 1, 1)"),
        ("month", 1) => format!("DATE(YEAR({c}), 1 + (MONTH({c}) - 1), 1)"),
        ("month", n) => format!("DATE(YEAR({c}), 1 + (INT((MONTH({c}) - 1) / {n}) * {n}), 1)"),
        ("hour", n) => format!("(INT(({c} * 24) / {n}) * {n}) / 24"),
        ("minute", n) => format!("(INT(({c} * 1440) / {n}) * {n}) / 1440"),
        ("second", n) => format!("(INT(({c} * 86400) / {n}) * {n}) / 86400"),
        (_, n) => format!("1 + (INT((INT({c}) - 1) / {n}) * {n})"),
    };
    unless_blank(c, &body)
}

/// Bins of numbers of size `n` (DAX), toward zero on both sides of it, as Desktop writes them.
fn number_bins(c: &str, n: &str) -> String {
    unless_blank(
        c,
        &format!(
            "IF(\n        {c} >= 0,\n        ROUNDDOWN({c} / {n}, 0) * {n},\n        ROUNDUP({c} / {n}, 0) * {n}\n    )"
        ),
    )
}

/// `count` equal bins between the column's minimum and maximum, computed by the expression (they
/// follow the data on refresh), as Desktop writes them.
fn count_bins(c: &str, count: &str) -> String {
    format!(
        "VAR __Count = {count}\nVAR __Min = MIN({c})\nVAR __Max = MAX({c})\nVAR __Difference = (__Max - __Min)\n\
         VAR __Size = IF(__Difference > 0, __Difference / __Count, 1)\n\
         VAR __BinNumber = INT(({c} - __Min) / __Size)\nRETURN\n    {}",
        unless_blank(c, "__Min + (MIN(__BinNumber, __Count - 1) * __Size)").replace('\n', "\n    ")
    )
}

/// `count` equal bins between a date column's first and last date, as Power BI Desktop
/// 2.160.1151.0 writes them: the numbers' form with the bin number guarded for a blank date.
fn date_count_bins(c: &str, count: &str) -> String {
    format!(
        "VAR __Count = {count}\nVAR __Min = MIN({c})\nVAR __Max = MAX({c})\nVAR __Difference = (__Max - __Min)\n\
         VAR __Size = IF(__Difference > 0, __Difference / __Count, 1)\n\
         VAR __BinNumber = {}\nRETURN\n    {}",
        unless_blank(c, &format!("ROUNDDOWN(({c} - __Min) / __Size, 0)")).replace('\n', "\n    "),
        unless_blank(c, "__Min + (MIN(__BinNumber, __Count - 1) * __Size)").replace('\n', "\n    ")
    )
}

/// The format string Desktop gives a date bin column of `unit`.
fn date_format(unit: &str) -> &'static str {
    match unit {
        "year" => "yyyy",
        "month" => "mmmm yyyy",
        "day" => "Short Date",
        _ => "General Date",
    }
}

/// `column.group {table, column, name?, kind?, groups?, other?, bin_size?, bin_count?, unit?, replace?}`.
pub(crate) fn group(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "table",
            "column",
            "name",
            "kind",
            "groups",
            "other",
            "bin_size",
            "bin_count",
            "unit",
            "replace",
        ],
    )?;
    let table = str_param(p, "table")?;
    let column = str_param(p, "column")?;
    let (table, column, dt) = {
        let m = crate::commands::model(s)?;
        let t = m.table(table).ok_or_else(|| crate::not_found::table(m, table))?;
        let c = t
            .columns
            .iter()
            .find(|c| !c.is_row_number() && c.name.eq_ignore_ascii_case(column))
            .ok_or_else(|| crate::not_found::column(t, column))?;
        (t.name.clone(), c.name.clone(), c.data_type)
    };
    let bins_fit = is_number(dt) || dt == DataType::DateTime;
    let kind = match opt_str(p, "kind")? {
        Some(k) => KINDS
            .iter()
            .copied()
            .find(|x| x.eq_ignore_ascii_case(k))
            .ok_or_else(|| format!("unknown kind `{k}` (expected list or bin)"))?,
        None if bins_fit && p.get("groups").is_none() => "bin",
        None => "list",
    };
    if kind == "bin" && !bins_fit {
        return Err(format!(
            "'{table}'[{column}] is not a number or a date: bins need one (use kind: list)"
        ));
    }
    let suffix = if kind == "bin" { "(bins)" } else { "(groups)" };
    let name = match opt_str(p, "name")? {
        Some(n) => n.to_string(),
        None => format!("{column} {suffix}"),
    };
    check_name("column", &name)?;
    let replace = opt_bool(p, "replace")?.unwrap_or(false);
    let c = column_ref(&table, &column);
    let mut result = Map::new();
    let design: Option<String>;
    let mut format: Option<&str> = None;
    let (expression, out_type, binning) = if kind == "list" {
        for k in ["bin_size", "bin_count", "unit"] {
            if p.get(k).is_some_and(|v| !v.is_null()) {
                return Err(format!("`{k}` is for bins (kind: bin)"));
            }
        }
        let groups = parse_groups(p)?;
        if groups.is_empty() {
            return Err("a list group needs `groups`: [{name, values}]".into());
        }
        let other = opt_bool(p, "other")?.unwrap_or(true);
        result.insert("other".into(), json!(other));
        let keys = crate::datasrc::member_keys(s.model.as_ref());
        let e = list_expression(&c, dt, &groups, other, &keys)?;
        design = design_state(&table, &column, dt, &groups, other);
        (e, DataType::String, None)
    } else {
        if p.get("groups").is_some_and(|v| !v.is_null()) || p.get("other").is_some_and(|v| !v.is_null()) {
            return Err("`groups` and `other` are for list groups (kind: list)".into());
        }
        let size = opt_num(p, "bin_size")?;
        let count = opt_num(p, "bin_count")?;
        let default_unit = if dt == DataType::DateTime {
            "year"
        } else {
            "number"
        };
        let given_unit = match opt_str(p, "unit")? {
            Some(u) => Some(
                UNITS
                    .iter()
                    .copied()
                    .find(|x| x.eq_ignore_ascii_case(u))
                    .ok_or_else(|| {
                        format!(
                            "unknown unit `{u}` (expected number, year, month, day, hour, minute or second)"
                        )
                    })?,
            ),
            None => None,
        };
        let unit = given_unit.unwrap_or(default_unit);
        if (unit == "number") != is_number(dt) {
            return Err(if is_number(dt) {
                format!("'{table}'[{column}] is a number: its unit is `number`")
            } else {
                format!("'{table}'[{column}] is a date: its unit is year, month, day, hour, minute or second")
            });
        }
        match (size, count) {
            (Some(_), Some(_)) => return Err("pass either `bin_size` or `bin_count`, not both".into()),
            (None, None) if unit == "number" => {
                return Err("a bin group needs `bin_size` (> 0) or `bin_count`".into());
            }
            _ => {}
        }
        if let (false, Some(count)) = (unit == "number", count) {
            // a number of bins on dates: Desktop 2.160.1151.0's form, the numbers' `Discretize`
            // over the dates, its bins the span from the first to the last date divided by the
            // count (they follow the data on refresh), with no unit
            if given_unit.is_some() {
                return Err(
                    "a number of bins on dates takes no unit: the span of the dates is divided by \
                     the count (pass bin_size and unit for calendar bins)"
                        .into(),
                );
            }
            if count < 1.0 || count.fract() != 0.0 || count > MAX_BINS {
                return Err(format!("`bin_count` must be a whole number from 1 to {MAX_BINS}"));
            }
            result.insert("bin_count".into(), json_number(count));
            design = Some(bin_design_state(&table, &column, &BinBy::Count(count)));
            format = Some("General Date");
            (
                date_count_bins(&c, &number_literal(count)),
                DataType::DateTime,
                None,
            )
        } else if unit != "number" {
            let n = size.unwrap_or(1.0);
            if n < 1.0 || n.fract() != 0.0 || n > 10_000.0 {
                return Err(
                    "`bin_size` of a date bin must be a whole number of units from 1 to 10000".into(),
                );
            }
            result.insert("unit".into(), json!(unit));
            result.insert("bin_size".into(), json_number(n));
            design = Some(bin_design_state(&table, &column, &BinBy::Size { size: n, unit }));
            format = Some(date_format(unit));
            (
                date_bins(&c, unit, n as i64),
                DataType::DateTime,
                Some(json!({"binSize": {"value": n, "unit": unit_code(unit)}})),
            )
        } else if let Some(size) = size {
            if size <= 0.0 {
                return Err("`bin_size` must be greater than 0".into());
            }
            let ty = if dt == DataType::Int64 && size.fract() == 0.0 {
                DataType::Int64
            } else {
                DataType::Double
            };
            let n = number_literal(size);
            result.insert("unit".into(), json!(unit));
            result.insert("bin_size".into(), json_number(size));
            design = Some(bin_design_state(&table, &column, &BinBy::Size { size, unit }));
            (
                number_bins(&c, &n),
                ty,
                Some(json!({"binSize": {"value": size, "unit": unit_code(unit)}})),
            )
        } else {
            let count = count.unwrap_or(1.0);
            if count < 1.0 || count.fract() != 0.0 || count > MAX_BINS {
                return Err(format!("`bin_count` must be a whole number from 1 to {MAX_BINS}"));
            }
            result.insert("unit".into(), json!(unit));
            result.insert("bin_count".into(), json_number(count));
            design = Some(bin_design_state(&table, &column, &BinBy::Count(count)));
            // Desktop writes no binningMetadata for a number of bins
            (count_bins(&c, &number_literal(count)), DataType::Double, None)
        }
    };
    let ext = metadata(&table, &column, binning);
    let out = apply(s, &json!({}), |m| {
        let ti = table_index(m, &table)?;
        let t = m.tables.get_mut(ti).ok_or("internal: table index out of range")?;
        let existing = t
            .columns
            .iter()
            .position(|x| !x.is_row_number() && x.name.eq_ignore_ascii_case(&name));
        let mut edit = Edit::new(json!({}));
        edit.check(
            format!("calculated column {}", column_ref(&t.name, &name)),
            &expression,
            Some(&t.name),
        );
        match existing {
            Some(i) => {
                let x = t
                    .columns
                    .get_mut(i)
                    .ok_or("internal: column index out of range")?;
                if !replace {
                    return Err(format!(
                        "table `{table}` already has a column `{}` (pass replace: true to edit the group)",
                        x.name
                    ));
                }
                if grouping(x).is_none() {
                    return Err(format!("`{}` is not a group column: it is not replaced", x.name));
                }
                x.expression = Some(expression.clone());
                x.data_type = out_type;
                if let Some(f) = format {
                    x.format_string = Some(f.to_string());
                }
                set_metadata(x, ext.clone());
                set_design_state(x, design.as_deref());
            }
            None => {
                let mut col = Column {
                    name: name.clone(),
                    data_type: out_type,
                    expression: Some(expression.clone()),
                    lineage_tag: Some(new_guid()),
                    summarize_by: Some("none".into()),
                    format_string: format.map(str::to_string),
                    ..Default::default()
                };
                set_metadata(&mut col, ext.clone());
                set_design_state(&mut col, design.as_deref());
                // `SummarizationSetBy` Automatic, as Desktop 2.161.851.0 writes it on its groups
                crate::desktop_defaults::new_column(&mut col, false, None);
                t.columns.push(col);
            }
        }
        Ok(edit)
    })?;
    result.insert("table".into(), json!(table));
    result.insert("column".into(), json!(name));
    result.insert("grouped_column".into(), json!(column));
    result.insert("kind".into(), json!(kind));
    result.insert("expression".into(), json!(expression));
    result.insert("data_type".into(), json!(out_type.as_tmsl()));
    if let Some(o) = out.as_object() {
        for k in ["warnings", "diagnostics"] {
            if let Some(v) = o.get(k) {
                result.insert(k.into(), v.clone());
            }
        }
    }
    Ok(Value::Object(result))
}

/// Longest group name Group data makes from the values it joins.
const MAX_JOINED_NAME: usize = 120;

/// A group's default name from its values, joined with ` & ` (as Desktop names a group of several
/// values); a blank is `(Blank)`, a date its day. Long lists keep their first three values.
fn joined_name(values: &[Value], dt: DataType) -> String {
    let shown = |v: &Value| match v {
        Value::Null => BLANK_GROUP.to_string(),
        Value::String(s) if dt == DataType::DateTime => s.get(..10).unwrap_or(s).to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    let all: Vec<String> = values.iter().map(shown).collect();
    let name = all.join(" & ");
    if name.chars().count() <= MAX_JOINED_NAME {
        return name;
    }
    let head: Vec<String> = all.iter().take(3).map(|s| s.chars().take(30).collect()).collect();
    format!("{} & …", head.join(" & "))
}

/// The key that tells two values of a `dt` column apart as the group's DAX compares them (a date
/// and its midnight alike).
fn member_key(v: &Value, dt: DataType, keys: &TextStorage) -> ValueKey {
    match literal(v, dt) {
        Ok(Some(_)) if v.is_string() && dt == DataType::String => value_key(v, keys),
        Ok(Some(l)) => ValueKey::Other(l.to_ascii_lowercase()),
        Ok(None) => ValueKey::Other("\u{0}blank".to_string()),
        Err(_) => value_key(v, keys),
    }
}

/// Most group columns of one column Group data numbers (`… (groups) 2`, `… (groups) 3`…).
const MAX_GROUP_COLUMNS: usize = 1_000;

/// Visual types that offer no Group data in Power BI Desktop 2.161.851.0 (a table's row, a
/// matrix's row header or value; docs/formats/groups.md "Group data").
const NO_GROUP_DATA: &[&str] = &["tableEx", "table", "pivotTable", "matrix"];

/// What Group data groups: the points' column, and the group columns of it the visual shows
/// (Desktop's `GroupRef` legend), which Group data joins.
struct PointColumn {
    table: String,
    column: String,
    /// Group columns of `column` the point also gives a value of.
    shown_groups: Vec<String>,
}

/// The column Group data groups for the data points of a visual, from the fields the points'
/// entries index (`fields`, as bound): as Power BI Desktop 2.161.851.0 offers it, a point of one
/// column, or of one column and a group of it shown as a `GroupRef` (a group column bound as a
/// plain `Column` is another column there: Desktop offers no Group data on such a point).
fn point_column(
    fields: &[bicraft_report::FieldRef],
    points: &[Vec<crate::interact::Pv>],
) -> Result<PointColumn, String> {
    use bicraft_report::FieldRef;
    let first = points
        .first()
        .filter(|x| !x.is_empty())
        .ok_or("no data point is given")?;
    // each entry: (table, column, the columns its GroupRef groups)
    type Entry<'a> = (&'a str, &'a str, Vec<(String, String)>);
    let entries: Vec<Entry> = first
        .iter()
        .map(|x| {
            let grouped = match fields.get(x.c) {
                Some(FieldRef::Other { raw }) => bicraft_report::query::group_ref_grouped(raw),
                _ => Vec::new(),
            };
            (x.table.as_str(), x.column.as_str(), grouped)
        })
        .collect();
    let same = |(t, c): (&str, &str), (t2, c2): (&str, &str)| {
        t.eq_ignore_ascii_case(t2) && c.eq_ignore_ascii_case(c2)
    };
    // the grouped column: the entry that is no GroupRef (on a point of a GroupRef alone, its
    // group column: a group of groups, as on a group column bound as a column)
    let mut grouped: Option<(&str, &str)> = None;
    for (t, c, _) in entries.iter().filter(|e| e.2.is_empty()) {
        match grouped {
            Some(g) if !same(g, (t, c)) => {
                return Err(format!(
                    "Group data takes data points of one column (and a group of it the visual shows); these points are of '{}'[{}] and '{t}'[{c}]",
                    g.0, g.1
                ));
            }
            _ => grouped = Some((t, c)),
        }
    }
    let (table, column) = match grouped {
        Some(x) => x,
        None => entries
            .first()
            .map(|(t, c, _)| (*t, *c))
            .ok_or("no data point is given")?,
    };
    let groups_it = |by: &[(String, String)]| by.iter().any(|(bt, bc)| same((bt, bc), (table, column)));
    for (t, c, by) in entries.iter().filter(|e| !e.2.is_empty()) {
        if !same((t, c), (table, column)) && !(t.eq_ignore_ascii_case(table) && groups_it(by)) {
            return Err(format!(
                "Group data takes data points of one column (and a group of it the visual shows); '{t}'[{c}] does not group '{table}'[{column}]"
            ));
        }
    }
    // the groups of the column the visual shows (`GroupRef`s), whatever the points' entries
    let mut shown_groups: Vec<String> = Vec::new();
    for f in fields {
        if let FieldRef::Other { raw } = f
            && let Some((t, g)) = bicraft_report::query::group_ref(raw)
            && t.eq_ignore_ascii_case(table)
            && !g.eq_ignore_ascii_case(column)
            && groups_it(&bicraft_report::query::group_ref_grouped(raw))
            && !shown_groups.iter().any(|x| x.eq_ignore_ascii_case(&g))
        {
            shown_groups.push(g);
        }
    }
    Ok(PointColumn {
        table: table.to_string(),
        column: column.to_string(),
        shown_groups,
    })
}

/// The first of `<column> (groups)`, `<column> (groups) 2`, `<column> (groups) 3`… that no column
/// or measure of `t` is named, as Power BI Desktop names the group columns Group data makes (in
/// its UI language).
fn free_group_name(t: &bicraft_model::Table, column: &str) -> String {
    let base = format!("{column} (groups)");
    let taken = |n: &str| {
        t.columns.iter().any(|c| c.name.eq_ignore_ascii_case(n))
            || t.measures.iter().any(|x| x.name.eq_ignore_ascii_case(n))
    };
    if !taken(&base) {
        return base;
    }
    (2..=MAX_GROUP_COLUMNS)
        .map(|i| format!("{base} {i}"))
        .find(|n| !taken(n))
        .unwrap_or(base)
}

/// `visual.group_points {page, visual, points?, point?, name?, group?, other?}`: Group data on
/// the data points selected in a visual (Ctrl+click, then the point's menu), as Power BI Desktop
/// 2.161.851.0 does it (docs/formats/groups.md "Group data"): a list group of the points' column
/// holding their values, through [`group`]. When the visual shows a group of that column with it
/// (Desktop's `GroupRef` legend), the new group joins that group column: its values leave the
/// groups that listed them (a group left empty goes), a group of the same name takes them, and
/// the visual is left as it is. Otherwise a new group column is made, named `<column> (groups)`
/// (`… 2`, `… 3` when taken), and shown in the visual. `name` picks the group column instead
/// (joined when it is a list group of the column). Refused where Desktop offers no Group data:
/// tables and matrices, points of several columns, a true/false column.
pub(crate) fn group_points(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["page", "visual", "points", "point", "name", "group", "other"],
    )?;
    let points = crate::interact::given_points(s, p)?;
    let fields = crate::interact::point_fields(s, p)?;
    let (page_name, visual_name) = {
        let r = crate::report::report_ref(s)?;
        let (page, v) = crate::interact::find_visual(r, p)?;
        if let Some(t) = v
            .visual_type
            .as_deref()
            .filter(|t| NO_GROUP_DATA.iter().any(|x| x.eq_ignore_ascii_case(t)))
        {
            return Err(format!(
                "Group data takes the data points of a chart, not of a {t} (Power BI Desktop offers it on charts only)"
            ));
        }
        (page.name.clone(), v.name.clone())
    };
    let pc = point_column(&fields, &points)?;
    let (table, column) = (pc.table.clone(), pc.column.clone());
    let mut values: Vec<Value> = Vec::new();
    for pt in &points {
        let pv = pt
            .iter()
            .find(|x| x.table.eq_ignore_ascii_case(&table) && x.column.eq_ignore_ascii_case(&column))
            .ok_or_else(|| format!("a point has no value of '{table}'[{column}]"))?;
        if !values.iter().any(|x| x == &pv.value) {
            values.push(pv.value.clone());
        }
    }
    let (column, dt, existing) = {
        let m = crate::commands::model(s)?;
        let t = m
            .table(&table)
            .ok_or_else(|| crate::not_found::table(m, &table))?;
        let c = t
            .columns
            .iter()
            .find(|c| !c.is_row_number() && c.name.eq_ignore_ascii_case(&column))
            .ok_or_else(|| crate::not_found::column(t, &column))?;
        if c.data_type == DataType::Boolean {
            return Err(format!(
                "'{table}'[{}] holds true and false: Group data makes no group of it (Power BI Desktop offers none)",
                c.name
            ));
        }
        let name = match opt_str(p, "name")? {
            Some(n) => n.to_string(),
            None => match pc.shown_groups.first() {
                Some(g) => g.clone(),
                None => free_group_name(t, &c.name),
            },
        };
        let existing = t
            .columns
            .iter()
            .find(|x| !x.is_row_number() && x.name.eq_ignore_ascii_case(&name))
            .map(|x| (x.name.clone(), column_definition(x)));
        (c.name.clone(), c.data_type, (name, existing))
    };
    let (name, existing) = existing;
    let group_name = match opt_str(p, "group")? {
        Some(g) => g.to_string(),
        None => joined_name(&values, dt),
    };
    let other = opt_bool(p, "other")?;
    let same = crate::datasrc::member_keys(s.model.as_ref());
    let keys: std::collections::HashSet<ValueKey> = values.iter().map(|v| member_key(v, dt, &same)).collect();
    let (groups, other, replace) = match existing {
        // a new group column (a column that is not a group: column.group refuses the name)
        None | Some((_, None)) => (
            vec![json!({"name": group_name, "values": values})],
            other.unwrap_or(true),
            false,
        ),
        Some((found, Some(def))) => {
            let list = def.get("groups").and_then(Value::as_array);
            let same_column = def
                .get("column")
                .and_then(Value::as_str)
                .is_some_and(|c| c.eq_ignore_ascii_case(&column));
            let (true, Some(list)) = (same_column && def["kind"] == "list", list) else {
                return Err(format!(
                    "`{found}` is not a list group of '{table}'[{column}]: pass another `name`"
                ));
            };
            let mut out: Vec<Value> = Vec::new();
            let mut placed = false;
            for g in list {
                let gname = g.get("name").and_then(Value::as_str).unwrap_or_default();
                let kept: Vec<Value> = g
                    .get("values")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|v| !keys.contains(&member_key(v, dt, &same)))
                    .cloned()
                    .collect();
                if gname.eq_ignore_ascii_case(&group_name) {
                    let mut all = kept;
                    all.extend(values.iter().cloned());
                    out.push(json!({"name": gname, "values": all}));
                    placed = true;
                } else if !kept.is_empty() {
                    out.push(json!({"name": gname, "values": kept}));
                }
            }
            if !placed {
                out.push(json!({"name": group_name, "values": values}));
            }
            let was = def.get("other").and_then(Value::as_bool).unwrap_or(true);
            (out, other.unwrap_or(was), true)
        }
    };
    let saved = (s.model.clone(), s.model_error.clone(), s.dirty);
    let mut r = group(
        s,
        &json!({"table": table, "column": column, "name": name, "kind": "list",
                "groups": groups, "other": other, "replace": replace}),
    )?;
    // the column `group` wrote (its spelling when it existed)
    let written = r
        .get("column")
        .and_then(Value::as_str)
        .unwrap_or(&name)
        .to_string();
    // a group the visual shows already: the visual stays as it is, as in Desktop
    let shown = pc.shown_groups.iter().any(|g| g.eq_ignore_ascii_case(&written));
    let bound = if shown {
        s.interactions.clear_selection_in(&page_name, &visual_name);
        Vec::new()
    } else {
        match show_group(s, &page_name, &visual_name, &table, &column, &written) {
            Ok(b) => b,
            Err(e) => {
                // the group and the visual change together, or not at all
                (s.model, s.model_error, s.dirty) = saved;
                return Err(e);
            }
        }
    };
    if let Some(o) = r.as_object_mut() {
        o.insert("group".into(), json!(group_name));
        o.insert("values".into(), Value::Array(values));
        o.insert("bound".into(), Value::Array(bound));
    }
    Ok(r)
}

/// Shows group column `group` in the visual Group data ran on, as Power BI Desktop's `GroupRef`
/// field (`{"GroupRef": {…, "Property": group, "GroupedColumns": [<the column>]}}`). A visual
/// whose `Category` shows `'table'[column]`, by itself or as a level of a hierarchy, and whose legend (`Series`) is empty keeps the column
/// and takes the group as its legend, as Power BI Desktop 2.161.851.0 does (docs/formats/groups.md
/// "Group data"). Otherwise (a chart without a legend role; BIcraft's own choice, Desktop not
/// observed) the group takes the column's place in each role that shows it; a role that already
/// shows the group column only loses the grouped one. The page's selection of points in that
/// visual is cleared: its points name values the visual now groups. Returns the roles changed.
fn show_group(
    s: &mut Session,
    page: &str,
    visual: &str,
    table: &str,
    column: &str,
    group: &str,
) -> Result<Vec<Value>, String> {
    use bicraft_report::FieldRef;
    let model = s.model.clone();
    let is_col = |f: &FieldRef, c: &str| match f {
        FieldRef::Column { table: t, column: x } => {
            t.eq_ignore_ascii_case(table) && x.eq_ignore_ascii_case(c)
        }
        FieldRef::Other { raw } => bicraft_report::query::group_ref(raw)
            .or_else(|| {
                let (t, h, l) = bicraft_report::query::hierarchy_level(raw)?;
                let c = crate::hierarchy::level_column(model.as_ref()?, &t, &h, &l)?;
                Some((t, c))
            })
            .is_some_and(|(t, x)| t.eq_ignore_ascii_case(table) && x.eq_ignore_ascii_case(c)),
        _ => false,
    };
    let group_field = FieldRef::Other {
        raw: bicraft_report::query::group_ref_json(table, group, &[(table, column)]),
    };
    let r = s.report.as_mut().ok_or("no report is open")?;
    let v = r
        .pages
        .iter_mut()
        .find(|x| x.name == page)
        .and_then(|x| x.visuals.iter_mut().find(|v| v.name == visual))
        .ok_or_else(|| format!("no visual `{visual}` on page `{page}`"))?;
    let in_role = |role: &str, pred: &dyn Fn(&FieldRef) -> bool| {
        v.fields
            .iter()
            .any(|b| b.role.eq_ignore_ascii_case(role) && pred(&b.field))
    };
    let legend = v
        .visual_type
        .as_deref()
        .is_some_and(|t| bicraft_visuals::data_role(t, "Series").is_some())
        && in_role("Category", &|f| is_col(f, column))
        && !in_role("Series", &|_| true);
    if legend {
        let mut b = v
            .fields
            .iter()
            .find(|b| b.role.eq_ignore_ascii_case("Category") && is_col(&b.field, column))
            .cloned()
            .ok_or("internal: the grouped column left the visual")?;
        b.role = "Series".to_string();
        b.show_as = None;
        b.field = group_field;
        b.display_name = None;
        v.fields.push(b);
        s.report_dirty = true;
        s.interactions.clear_selection_in(page, visual);
        return Ok(vec![json!("Series")]);
    }
    let mut roles: Vec<String> = Vec::new();
    let mut fields = Vec::with_capacity(v.fields.len());
    for b in &v.fields {
        if !is_col(&b.field, column) {
            fields.push(b.clone());
            continue;
        }
        let shown = v
            .fields
            .iter()
            .any(|o| o.role.eq_ignore_ascii_case(&b.role) && is_col(&o.field, group));
        if !shown {
            let mut b = b.clone();
            b.field = group_field.clone();
            b.display_name = None;
            fields.push(b);
        }
        if !roles.iter().any(|x| x.eq_ignore_ascii_case(&b.role)) {
            roles.push(b.role.clone());
        }
    }
    if roles.is_empty() {
        return Ok(Vec::new());
    }
    v.fields = fields;
    s.report_dirty = true;
    s.interactions.clear_selection_in(page, visual);
    Ok(roles.into_iter().map(Value::String).collect())
}

/// The code of a bin unit in `binningMetadata.binSize.unit`, as Power BI Desktop 2.159.1231.0
/// writes it (docs/formats/groups.md).
fn unit_code(unit: &str) -> i64 {
    match unit {
        "year" => 4,
        "month" => 6,
        "day" => 8,
        "hour" => 9,
        "minute" => 10,
        "second" => 11,
        _ => 0,
    }
}

/// The unit of a `binningMetadata` code; 1, 2 and 3 are the codes BIcraft wrote for years, months
/// and days before it had Desktop's.
fn unit_name(code: i64) -> &'static str {
    match code {
        4 | 1 => "year",
        6 | 2 => "month",
        8 | 3 => "day",
        9 => "hour",
        10 => "minute",
        11 => "second",
        _ => "number",
    }
}

/// The public `semanticQuery` `TimeUnit` of a date bin unit (the design state's `Floor`).
fn time_unit(unit: &str) -> Option<i64> {
    match unit {
        "day" => Some(0),
        "month" => Some(2),
        "year" => Some(3),
        "second" => Some(5),
        "minute" => Some(6),
        "hour" => Some(7),
        _ => None,
    }
}

/// Puts `ext` in the column's extended properties in place of any `GroupingMetadata`.
fn set_metadata(c: &mut Column, ext: Value) {
    let list = c
        .extra
        .entry("extendedProperties".to_string())
        .or_insert_with(|| json!([]));
    if !list.is_array() {
        *list = json!([]);
    }
    if let Some(a) = list.as_array_mut() {
        a.retain(|e| e.get("name").and_then(Value::as_str) != Some(GROUPING_METADATA));
        a.push(ext);
    }
}

// ---------------------------------------------------------------------------------------------
// Reading a group back
// ---------------------------------------------------------------------------------------------

/// The definition of group column `c` as `column.group` takes it (`{column, kind,
/// groups, other}` or `{column, kind, bin_size, unit}`), when it is one: what the Edit groups
/// dialog starts from. A list group whose expression is not the `SWITCH(TRUE, â€¦)` form gives
/// its column and kind only.
pub(crate) fn column_definition(c: &Column) -> Option<Value> {
    let meta = grouping(c)?;
    let source = meta
        .pointer("/groupedColumns/0/Column/Property")
        .and_then(Value::as_str)?;
    let mut out = json!({"column": source});
    // a number of bins: Desktop keeps the count in the design state only
    let count = c
        .annotations
        .iter()
        .find(|a| a.name == GROUPING_DESIGN_STATE)
        .and_then(|a| serde_json::from_str::<Value>(&a.value).ok())
        .and_then(|d| {
            d.pointer("/BinItem/Expression/Member/Expression/Discretize/Count")
                .and_then(Value::as_f64)
        });
    if let Some(n) = count {
        out["kind"] = json!("bin");
        out["bin_count"] = json_number(n);
        // a number of bins on dates has no unit (Desktop 2.160.1151.0)
        if c.data_type != DataType::DateTime {
            out["unit"] = json!("number");
        }
        return Some(out);
    }
    if let Some(b) = meta.get("binningMetadata") {
        out["kind"] = json!("bin");
        if let Some(n) = b.get("binCount").and_then(Value::as_f64) {
            out["bin_count"] = json_number(n);
        } else if let Some(x) = b.pointer("/binSize/value").and_then(Value::as_f64) {
            out["bin_size"] = json_number(x);
        }
        let unit = b.pointer("/binSize/unit").and_then(Value::as_i64).unwrap_or(0);
        out["unit"] = json!(unit_name(unit));
        return Some(out);
    }
    out["kind"] = json!("list");
    if let Some((groups, other)) = c.expression.as_deref().and_then(read_switch) {
        out["groups"] = Value::Array(groups);
        out["other"] = json!(other);
    }
    Some(out)
}

/// A literal of a group's list back as JSON (`DATE(y, m, d)` as `YYYY-MM-DD`).
fn literal_value(e: &Expr) -> Option<Value> {
    match e {
        Expr::Str { value, .. } => Some(json!(value)),
        Expr::Date { serial, .. } if serial.fract() == 0.0 => {
            let (y, m, d) = bicraft_locale::calendar::civil_from_serial(*serial as i64);
            Some(json!(format!("{y:04}-{m:02}-{d:02}")))
        }
        Expr::Number { text, .. } => text.parse::<f64>().ok().map(json_number),
        Expr::Bool { value, .. } => Some(json!(value)),
        Expr::Unary { op, operand, .. } if op == "-" => match literal_value(operand)? {
            Value::Number(n) => n.as_f64().map(|x| json_number(-x)),
            _ => None,
        },
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("DATE") => {
            let part = |i: usize| match args.get(i) {
                Some(Some(Expr::Number { text, .. })) => text.parse::<i64>().ok(),
                _ => None,
            };
            Some(json!(format!("{:04}-{:02}-{:02}", part(0)?, part(1)?, part(2)?)))
        }
        _ => None,
    }
}

/// The values one condition of the `SWITCH` lists: `ISBLANK(c)`, `c IN {â€¦}`, or both joined by
/// `||`.
fn condition_values(e: &Expr, out: &mut Vec<Value>) -> Option<()> {
    match e {
        Expr::Binary { op, lhs, rhs, .. } if op == "||" => {
            condition_values(lhs, out)?;
            condition_values(rhs, out)
        }
        Expr::Call { name, .. } if name.eq_ignore_ascii_case("ISBLANK") => {
            out.push(Value::Null);
            Some(())
        }
        Expr::Binary { op, rhs, .. } if op.eq_ignore_ascii_case("IN") => {
            let Expr::TableCtor { rows, .. } = rhs.as_ref() else {
                return None;
            };
            for r in rows {
                out.push(literal_value(r)?);
            }
            Some(())
        }
        _ => None,
    }
}

/// The groups and `other` of a `SWITCH(TRUE, cond, "name", â€¦, else)` list group.
fn read_switch(expression: &str) -> Option<(Vec<Value>, bool)> {
    let (Some(Expr::Call { name, args, .. }), _) = bicraft_dax::parse_expression(expression) else {
        return None;
    };
    if !name.eq_ignore_ascii_case("SWITCH") || args.len() < 2 {
        return None;
    }
    let args: Vec<&Expr> = args.iter().map(Option::as_ref).collect::<Option<_>>()?;
    let (first, rest) = args.split_first()?;
    let is_true = match first {
        Expr::Bool { value, .. } => *value,
        Expr::Name { name, .. } => name.eq_ignore_ascii_case("TRUE"),
        Expr::Call { name, args, .. } => name.eq_ignore_ascii_case("TRUE") && args.is_empty(),
        _ => false,
    };
    if !is_true {
        return None;
    }
    let (last, pairs) = rest.split_last()?;
    if pairs.len() % 2 != 0 {
        return None;
    }
    let other = matches!(last, Expr::Str { value, .. } if value == OTHER_GROUP);
    let mut groups = Vec::new();
    for pair in pairs.chunks(2) {
        let (cond, label) = (pair.first()?, pair.get(1)?);
        let Expr::Str { value: label, .. } = label else {
            return None;
        };
        let mut values = Vec::new();
        condition_values(cond, &mut values)?;
        // the branch of the blanks no group lists
        if label == BLANK_GROUP && values == [Value::Null] {
            continue;
        }
        groups.push(json!({"name": label, "values": values}));
    }
    Some((groups, other))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The dates of a list group read back written either way; one with a time is no value of the list.
    #[test]
    fn a_grouped_date_reads_back_from_its_literal() {
        let of = |date: &str| read_switch(&format!("SWITCH(TRUE, T[d] IN {{{date}}}, \"First\", \"x\")"));
        let want = json!([{"name": "First", "values": ["2024-02-03"]}]);
        assert_eq!(
            of("DATE(2024, 2, 3)"),
            want.as_array().map(|g| (g.clone(), false))
        );
        assert_eq!(of("dt\"2024-2-03\""), of("DATE(2024, 2, 3)"));
        assert_eq!(of("dt\"2024-02-03T10:00:00\""), None);
    }
}
