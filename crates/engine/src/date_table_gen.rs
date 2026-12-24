//! `model.add_date_table`: a date table generated as a standard model object (G145).
//!
//! Role: create table date
//!
//! The table is what `table.import` writes for a DAX table expression (a calculated table whose
//! columns are `calculatedTableColumn`s, `docs/formats/parameters.md`) or, with `source: "m"`,
//! for a Power Query expression (an import table with an M partition): no shape of its own. The
//! DAX is `ADDCOLUMNS(CALENDAR(DATE(…), DATE(…)), "Year", YEAR([Date]), …)`, the M a
//! `List.Dates` turned into a table with `Table.AddColumn` steps. Month and day names are
//! literals in the culture asked for, from `bicraft_locale` (the names DAX `FORMAT` prints for
//! DAX, the names Power Query prints for M), so the table reads the same whatever the model's
//! culture. The bounds come from `start`/`end`, or from the model's date columns rounded out to
//! whole years; the span is capped to 1900–2200 and 100 years.
//!
//! In the same edit (one `edit.undo` step, nothing changes when a part fails) the month, month
//! and year and day names get their sort-by column, the table is marked as a date table
//! (`table.set {data_category: Time, key_column: Date}`, checked against its rows), the fact
//! columns of `relate_to` get a many-to-one, single-direction active relationship
//! (`relationship.add`, which refuses an ambiguous or duplicate path), and `disable_auto_date`
//! turns the file's auto date/time off (the `__PBI_TimeIntelligenceEnabled` annotation the
//! Options page writes).

use bicraft_locale::{Locale, calendar};
use bicraft_model::{Annotation, DataType, SemanticModel};
use bicraft_vertipaq::CellValue;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::commands::model;
use crate::edit::{Edit, apply, check_name, dax_column, parse_column_ref};
use crate::params::{allow, opt_bool, opt_str};

/// The column groups `columns` may list.
pub(crate) const GROUPS: &[&str] = &[
    "year",
    "quarter",
    "month",
    "month_year",
    "week",
    "day_of_week",
    "fiscal",
    "holidays",
];
/// The groups a table has when `columns` is left out (plus fiscal and holidays when asked for).
const DEFAULT_GROUPS: &[&str] = &["year", "quarter", "month", "month_year", "week", "day_of_week"];
/// Where the table's rows come from.
pub(crate) const SOURCES: &[&str] = &["dax", "m"];
/// Days of the week, Sunday first (`first_day_of_week`).
pub(crate) const WEEKDAYS: &[&str] = &[
    "sunday",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
];
/// The years a date table may span.
const MIN_YEAR: i64 = 1900;
const MAX_YEAR: i64 = 2200;
/// Most years from the first day to the last.
const MAX_YEARS: i64 = 100;
const MAX_HOLIDAYS: usize = 1_000;
const MAX_HOLIDAY_NAME: usize = 200;
const MAX_RELATE: usize = 100;
/// Rows and columns read for `auto` bounds.
const MAX_SCAN_ROWS: usize = 5_000_000;
const MAX_SCAN_COLUMNS: usize = 500;
/// The model annotation of auto date/time (`"0"` off).
const AUTO_DATE: &str = "__PBI_TimeIntelligenceEnabled";
/// The key column.
const DATE: &str = "Date";

/// A column of the table: its name, type, DAX and M, its sort-by column.
#[derive(Debug, Clone)]
struct Col {
    name: &'static str,
    data_type: DataType,
    dax: String,
    m: String,
    sort_by: Option<&'static str>,
}

impl Col {
    fn int(name: &'static str, dax: String, m: String) -> Self {
        Col {
            name,
            data_type: DataType::Int64,
            dax,
            m,
            sort_by: None,
        }
    }

    fn text(name: &'static str, dax: String, m: String) -> Self {
        Col {
            name,
            data_type: DataType::String,
            dax,
            m,
            sort_by: None,
        }
    }

    fn sorted_by(mut self, by: &'static str) -> Self {
        self.sort_by = Some(by);
        self
    }
}

/// Everything the params decide.
#[derive(Debug)]
struct Spec {
    name: String,
    source: &'static str,
    /// Serials of the first and last days.
    start: i64,
    end: i64,
    fiscal_start: i64,
    first_day: usize,
    iso: bool,
    culture: &'static Locale,
    groups: Vec<&'static str>,
    /// (serial, name), sorted by day.
    holidays: Vec<(i64, String)>,
    mark: bool,
    relate: Vec<(String, String)>,
    disable_auto_date: bool,
    /// The columns named in the culture's language ([`in_language`]).
    localized: bool,
}

/// `YYYY-MM-DD` as a serial, inside the years a date table may span.
fn parse_date(key: &str, text: &str) -> Result<i64, String> {
    let bad = || format!("`{key}` must be a date written YYYY-MM-DD, got `{}`", clip(text));
    let mut parts = text.trim().split('-');
    let mut next = |len: usize| -> Result<i64, String> {
        let p = parts.next().ok_or_else(bad)?;
        if p.len() != len || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        p.parse::<i64>().map_err(|_| bad())
    };
    let (y, m, d) = (next(4)?, next(2)?, next(2)?);
    if parts.next().is_some() {
        return Err(bad());
    }
    let serial = calendar::serial_of_valid(y, m, d)
        .ok_or_else(|| format!("`{key}`: {text} is not a day of the calendar"))?;
    check_year(key, y)?;
    Ok(serial)
}

fn check_year(what: &str, y: i64) -> Result<(), String> {
    if (MIN_YEAR..=MAX_YEAR).contains(&y) {
        Ok(())
    } else {
        Err(format!(
            "`{what}`: year {y} is outside the years a date table may span ({MIN_YEAR} to {MAX_YEAR})"
        ))
    }
}

fn clip(s: &str) -> String {
    s.chars().take(40).collect()
}

/// `YYYY-MM-DD` of a serial.
fn iso_text(x: i64) -> String {
    let (y, m, d) = calendar::civil_from_serial(x);
    format!("{y:04}-{m:02}-{d:02}")
}

/// An integer parameter in `lo..=hi`.
fn opt_int(p: &Value, key: &str, lo: i64, hi: i64) -> Result<Option<i64>, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_i64() {
            Some(n) if (lo..=hi).contains(&n) => Ok(Some(n)),
            _ => Err(format!("`{key}` must be a whole number from {lo} to {hi}")),
        },
    }
}

/// A list parameter, at most `max` items.
fn opt_list<'a>(p: &'a Value, key: &str, max: usize) -> Result<Option<&'a Vec<Value>>, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() <= max => Ok(Some(a)),
        Some(Value::Array(_)) => Err(format!("`{key}` holds at most {max} items")),
        Some(_) => Err(format!("`{key}` must be a list")),
    }
}

/// Reads and checks the params (the bounds left for later when `auto`).
fn read_spec(s: &Session, p: &Value) -> Result<(Spec, Option<bool>), String> {
    allow(
        p,
        &[
            "name",
            "source",
            "start",
            "end",
            "auto",
            "fiscal_year_start_month",
            "first_day_of_week",
            "iso_weeks",
            "culture",
            "columns",
            "holidays",
            "mark_as_date_table",
            "relate_to",
            "disable_auto_date",
            "localized_names",
        ],
    )?;
    let m = model(s)?;
    let name = opt_str(p, "name")?.unwrap_or(DATE).to_string();
    check_name("table", &name)?;
    if let Some(t) = m.table(&name) {
        return Err(format!("a table named `{}` already exists", t.name));
    }
    let source = match opt_str(p, "source")? {
        None => "dax",
        Some(x) => SOURCES
            .iter()
            .copied()
            .find(|k| k.eq_ignore_ascii_case(x))
            .ok_or_else(|| format!("unknown source `{}` (expected dax or m)", clip(x)))?,
    };
    let start = opt_str(p, "start")?.map(|t| parse_date("start", t)).transpose()?;
    let end = opt_str(p, "end")?.map(|t| parse_date("end", t)).transpose()?;
    let auto = opt_bool(p, "auto")?;
    let (start, end) = match (start, end, auto) {
        (Some(a), Some(b), None | Some(false)) => {
            if b < a {
                return Err(format!(
                    "`end` ({}) is before `start` ({})",
                    iso_text(b),
                    iso_text(a)
                ));
            }
            (a, b)
        }
        (None, None, None | Some(true)) => (0, -1),
        (None, None, Some(false)) => {
            return Err(
                "pass `start` and `end`, or `auto: true` to take the bounds from the model's dates".into(),
            );
        }
        (Some(_), Some(_), Some(true)) => return Err("pass `start` and `end`, or `auto`, not both".into()),
        _ => return Err("pass both `start` and `end` (YYYY-MM-DD)".into()),
    };
    let fiscal_given = opt_int(p, "fiscal_year_start_month", 1, 12)?;
    let fiscal_start = fiscal_given.unwrap_or(1);
    let iso = opt_bool(p, "iso_weeks")?.unwrap_or(false);
    let culture_name = match opt_str(p, "culture")? {
        Some(c) => c.to_string(),
        None => m.culture.clone().unwrap_or_else(|| "en-US".into()),
    };
    let culture = Locale::find(&culture_name).ok_or_else(|| {
        format!(
            "unknown culture `{}` for the month and day names (a culture like en-US or fr-FR)",
            clip(&culture_name)
        )
    })?;
    let first_day = match opt_str(p, "first_day_of_week")? {
        Some(d) => {
            let i = WEEKDAYS
                .iter()
                .position(|w| w.eq_ignore_ascii_case(d.trim()))
                .ok_or_else(|| format!("unknown first_day_of_week `{}` (sunday … saturday)", clip(d)))?;
            if iso && i != 1 {
                return Err("ISO weeks start on Monday: leave first_day_of_week out or pass monday".into());
            }
            i
        }
        None if iso => 1,
        None => usize::from(culture.first_day).min(6),
    };
    let holidays = read_holidays(p)?;
    let groups = match opt_list(p, "columns", GROUPS.len() * 4)? {
        Some(list) => {
            let mut g: Vec<&'static str> = Vec::new();
            for (i, v) in list.iter().enumerate() {
                let k = v
                    .as_str()
                    .ok_or_else(|| format!("columns[{i}] must be one of {}", GROUPS.join(", ")))?;
                let k = GROUPS
                    .iter()
                    .copied()
                    .find(|x| x.eq_ignore_ascii_case(k.trim()))
                    .ok_or_else(|| {
                        format!(
                            "columns[{i}]: unknown `{}` (one of {})",
                            clip(k),
                            GROUPS.join(", ")
                        )
                    })?;
                if !g.contains(&k) {
                    g.push(k);
                }
            }
            g
        }
        None => {
            let mut g = DEFAULT_GROUPS.to_vec();
            if fiscal_given.is_some() {
                g.push("fiscal");
            }
            if !holidays.is_empty() {
                g.push("holidays");
            }
            g
        }
    };
    if groups.contains(&"holidays") && holidays.is_empty() {
        return Err("the holidays column needs `holidays`: a list of {date: YYYY-MM-DD, name}".into());
    }
    if !holidays.is_empty() && !groups.contains(&"holidays") {
        return Err("`holidays` is given but `columns` leaves out holidays".into());
    }
    let mark = opt_bool(p, "mark_as_date_table")?.unwrap_or(true);
    let mut relate = Vec::new();
    if let Some(list) = opt_list(p, "relate_to", MAX_RELATE)? {
        for (i, v) in list.iter().enumerate() {
            let text = v
                .as_str()
                .ok_or_else(|| format!("relate_to[{i}] must be a column like Sales[Order Date]"))?;
            let (t, c) = parse_column_ref(text).map_err(|e| format!("relate_to[{i}]: {e}"))?;
            let table = m
                .table(&t)
                .ok_or_else(|| format!("relate_to[{i}]: no table named `{}`", clip(&t)))?;
            let col = table.column(&c).filter(|c| !c.is_row_number()).ok_or_else(|| {
                format!(
                    "relate_to[{i}]: table `{}` has no column `{}`",
                    table.name,
                    clip(&c)
                )
            })?;
            if col.data_type != DataType::DateTime {
                return Err(format!(
                    "relate_to[{i}]: {} is not a date column (data type {})",
                    dax_column(&table.name, &col.name),
                    col.data_type.as_tmsl().unwrap_or("unknown")
                ));
            }
            let pair = (table.name.clone(), col.name.clone());
            if relate.contains(&pair) {
                return Err(format!(
                    "relate_to[{i}]: {} is listed twice",
                    dax_column(&pair.0, &pair.1)
                ));
            }
            relate.push(pair);
        }
    }
    let disable_auto_date = opt_bool(p, "disable_auto_date")?.unwrap_or(false);
    Ok((
        Spec {
            name,
            source,
            start,
            end,
            fiscal_start,
            first_day,
            iso,
            culture,
            groups,
            holidays,
            mark,
            relate,
            disable_auto_date,
            localized: opt_bool(p, "localized_names")?.unwrap_or(false),
        },
        auto,
    ))
}

/// `holidays: [{date, name}]`, sorted by day.
fn read_holidays(p: &Value) -> Result<Vec<(i64, String)>, String> {
    let Some(list) = opt_list(p, "holidays", MAX_HOLIDAYS)? else {
        return Ok(Vec::new());
    };
    let mut out: Vec<(i64, String)> = Vec::with_capacity(list.len());
    for (i, v) in list.iter().enumerate() {
        if !v.is_object() {
            return Err(format!("holidays[{i}] must be {{date: YYYY-MM-DD, name}}"));
        }
        allow(v, &["date", "name"]).map_err(|e| format!("holidays[{i}]: {e}"))?;
        let date = v
            .get("date")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("holidays[{i}]: missing `date` (YYYY-MM-DD)"))?;
        let day = parse_date("date", date).map_err(|e| format!("holidays[{i}]: {e}"))?;
        let name = v
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or_else(|| format!("holidays[{i}]: missing `name`"))?;
        if name.chars().count() > MAX_HOLIDAY_NAME || name.chars().any(char::is_control) {
            return Err(format!(
                "holidays[{i}]: the name must be at most {MAX_HOLIDAY_NAME} characters, without control characters"
            ));
        }
        if out.iter().any(|(d, _)| *d == day) {
            return Err(format!("holidays[{i}]: {} is listed twice", iso_text(day)));
        }
        out.push((day, name.to_string()));
    }
    out.sort_by_key(|(d, _)| *d);
    Ok(out)
}

/// Bounds from the model's date columns: the first day of the earliest year to the last day of
/// the latest, from the data columns of import tables (not calculated ones, not auto date/time
/// tables). Values outside 1900–2200 are left out with a warning.
fn auto_bounds(s: &Session, warnings: &mut Vec<String>) -> Result<(i64, i64), String> {
    let m = model(s)?;
    let mut columns: Vec<(String, String)> = Vec::new();
    for t in &m.tables {
        let generated = crate::model_props::is_auto_date_table(t)
            || t.annotations.iter().any(|a| a.name == "__PBI_TemplateDateTable");
        let calculated = t.partitions.iter().any(|p| p.source_type == "calculated");
        if generated || calculated {
            continue;
        }
        for c in &t.columns {
            if c.data_type == DataType::DateTime && c.expression.is_none() && !c.is_row_number() {
                columns.push((t.name.clone(), c.name.clone()));
            }
        }
    }
    if columns.len() > MAX_SCAN_COLUMNS {
        warnings.push(format!(
            "auto bounds: only the first {MAX_SCAN_COLUMNS} of {} date columns were read",
            columns.len()
        ));
        columns.truncate(MAX_SCAN_COLUMNS);
    }
    let lo = calendar::serial_from_civil(MIN_YEAR, 1, 1);
    let hi = calendar::serial_from_civil(MAX_YEAR, 12, 31);
    let (mut min, mut max) = (i64::MAX, i64::MIN);
    let mut outside = 0usize;
    let mut read = Vec::new();
    for (t, c) in &columns {
        match crate::preview::column_values(s, t, c, MAX_SCAN_ROWS) {
            Ok(Some(values)) => {
                read.push(dax_column(t, c));
                for v in values {
                    let x = match v {
                        CellValue::DateTime(x) | CellValue::Real(x) if x.is_finite() => x.floor(),
                        _ => continue,
                    };
                    if x < lo as f64 || x > hi as f64 {
                        outside = outside.saturating_add(1);
                        continue;
                    }
                    let d = x as i64;
                    min = min.min(d);
                    max = max.max(d);
                }
            }
            Ok(None) => {}
            Err(e) => warnings.push(format!(
                "auto bounds: {} could not be read: {e}",
                dax_column(t, c)
            )),
        }
    }
    if outside > 0 {
        warnings.push(format!(
            "auto bounds: {outside} value(s) outside {MIN_YEAR}–{MAX_YEAR} were left out"
        ));
    }
    if min > max {
        return Err(
            "auto: the model's date columns hold no date to take the bounds from (no data in the session, \
             or no date column); pass `start` and `end`"
                .into(),
        );
    }
    let (y0, _, _) = calendar::civil_from_serial(min);
    let (y1, _, _) = calendar::civil_from_serial(max);
    warnings.push(format!(
        "auto bounds: whole years {y0} to {y1} from {}",
        read.join(", ")
    ));
    Ok((
        calendar::serial_from_civil(y0, 1, 1),
        calendar::serial_from_civil(y1, 12, 31),
    ))
}

/// The span cap: at most 100 years from the first day.
fn check_span(start: i64, end: i64) -> Result<(), String> {
    let limit = calendar::add_months_clip(start, MAX_YEARS.saturating_mul(12));
    if end >= limit {
        return Err(format!(
            "the date table would span {} to {}: at most {MAX_YEARS} years",
            iso_text(start),
            iso_text(end)
        ));
    }
    Ok(())
}

/// A DAX string literal.
fn dax_str(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// An M text literal.
fn m_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\"\""),
            '#' => out.push_str("#(#)"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn dax_date(x: i64) -> String {
    let (y, m, d) = calendar::civil_from_serial(x);
    format!("DATE({y}, {m}, {d})")
}

fn m_date(x: i64) -> String {
    let (y, m, d) = calendar::civil_from_serial(x);
    format!("#date({y}, {m}, {d})")
}

/// `SWITCH(selector, 1, "a", 2, "b", …)` over `names`, numbered from `first`.
fn dax_names(selector: &str, names: &[&str], first: usize) -> String {
    let arms: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(i, n)| format!("{}, {}", i + first, dax_str(n)))
        .collect();
    format!("SWITCH({selector}, {})", arms.join(", "))
}

/// `{"a", "b", …}{index}`.
fn m_names(index: &str, names: &[&str]) -> String {
    let list: Vec<String> = names.iter().map(|n| m_str(n)).collect();
    format!("{{{}}}{{{index}}}", list.join(", "))
}

/// M's `Day.*` constant of a weekday (0 = Sunday).
fn m_day(i: usize) -> &'static str {
    match i {
        0 => "Day.Sunday",
        1 => "Day.Monday",
        2 => "Day.Tuesday",
        3 => "Day.Wednesday",
        4 => "Day.Thursday",
        5 => "Day.Friday",
        _ => "Day.Saturday",
    }
}

/// `WEEKNUM`'s return type for weeks starting on weekday `i` (0 = Sunday): 1 Sunday, 2 Monday,
/// 12 to 16 Tuesday to Saturday.
fn weeknum_type(i: usize) -> usize {
    match i {
        0 => 1,
        1 => 2,
        n => 10 + n,
    }
}

/// The generated columns' names in French, by their English one.
const FRENCH: &[(&str, &str)] = &[
    ("Year", "Année"),
    ("Quarter", "Trimestre"),
    ("Month Number", "Numéro du mois"),
    ("Month", "Mois"),
    ("Month Year Number", "Numéro mois année"),
    ("Month Year", "Mois année"),
    ("ISO Week", "Semaine ISO"),
    ("ISO Year", "Année ISO"),
    ("Week of Year", "Semaine de l'année"),
    ("Day of Week Number", "Numéro du jour de la semaine"),
    ("Day of Week", "Jour de la semaine"),
    ("Fiscal Year", "Année fiscale"),
    ("Fiscal Quarter", "Trimestre fiscal"),
    ("Fiscal Month Number", "Numéro du mois fiscal"),
    ("Holiday", "Jour férié"),
];

/// The names of the columns in `culture`'s language, by their English one; `None`: BIcraft has
/// none in that language.
fn in_language(culture: &Locale) -> Option<&'static [(&'static str, &'static str)]> {
    match culture.name.split('-').next().unwrap_or_default() {
        "en" => Some(&[]),
        "fr" => Some(FRENCH),
        _ => None,
    }
}

/// The table's columns after the date, in order, named as `localized_names` asks.
fn columns(spec: &Spec) -> Vec<Col> {
    let mut out = english_columns(spec);
    let names = in_language(spec.culture)
        .filter(|_| spec.localized)
        .unwrap_or_default();
    let named = |n: &'static str| names.iter().find(|(en, _)| *en == n).map_or(n, |(_, l)| l);
    for c in &mut out {
        c.name = named(c.name);
        c.sort_by = c.sort_by.map(named);
    }
    out
}

/// [`columns`] under their English names.
fn english_columns(spec: &Spec) -> Vec<Col> {
    let dax_names_of = spec.culture.vb_names();
    let m_names_of = spec.culture.names();
    let mut out = Vec::new();
    let fm = spec.fiscal_start;
    for g in &spec.groups {
        match *g {
            "year" => out.push(Col::int(
                "Year",
                "YEAR([Date])".into(),
                "Date.Year([Date])".into(),
            )),
            "quarter" => out.push(Col::text(
                "Quarter",
                "\"Q\" & QUARTER([Date])".into(),
                "\"Q\" & Text.From(Date.QuarterOfYear([Date]))".into(),
            )),
            "month" => {
                out.push(Col::int(
                    "Month Number",
                    "MONTH([Date])".into(),
                    "Date.Month([Date])".into(),
                ));
                out.push(
                    Col::text(
                        "Month",
                        dax_names("MONTH([Date])", dax_names_of.months, 1),
                        m_names("Date.Month([Date]) - 1", m_names_of.months),
                    )
                    .sorted_by("Month Number"),
                );
            }
            "month_year" => {
                out.push(Col::int(
                    "Month Year Number",
                    "YEAR([Date]) * 100 + MONTH([Date])".into(),
                    "Date.Year([Date]) * 100 + Date.Month([Date])".into(),
                ));
                out.push(
                    Col::text(
                        "Month Year",
                        format!(
                            "{} & \" \" & YEAR([Date])",
                            dax_names("MONTH([Date])", dax_names_of.months_abbr, 1)
                        ),
                        format!(
                            "{} & \" \" & Text.From(Date.Year([Date]))",
                            m_names("Date.Month([Date]) - 1", m_names_of.months_abbr)
                        ),
                    )
                    .sorted_by("Month Year Number"),
                );
            }
            "week" if spec.iso => {
                out.push(Col::int(
                    "ISO Week",
                    "WEEKNUM([Date], 21)".into(),
                    "Number.IntegerDivide(Date.DayOfYear(Date.AddDays([Date], 3 - Date.DayOfWeek([Date], Day.Monday))) - 1, 7) + 1".into(),
                ));
                out.push(Col::int(
                    "ISO Year",
                    "YEAR([Date] + 4 - WEEKDAY([Date], 2))".into(),
                    "Date.Year(Date.AddDays([Date], 3 - Date.DayOfWeek([Date], Day.Monday)))".into(),
                ));
            }
            "week" => out.push(Col::int(
                "Week of Year",
                format!("WEEKNUM([Date], {})", weeknum_type(spec.first_day)),
                format!("Date.WeekOfYear([Date], {})", m_day(spec.first_day)),
            )),
            "day_of_week" => {
                let f = spec.first_day;
                let dax_number = match f {
                    0 => "WEEKDAY([Date], 1)".to_string(),
                    1 => "WEEKDAY([Date], 2)".to_string(),
                    _ => format!("MOD(WEEKDAY([Date], 1) + {}, 7) + 1", 6 - f),
                };
                out.push(Col::int(
                    "Day of Week Number",
                    dax_number,
                    format!("Date.DayOfWeek([Date], {}) + 1", m_day(f)),
                ));
                out.push(
                    Col::text(
                        "Day of Week",
                        dax_names("WEEKDAY([Date], 1)", dax_names_of.days, 1),
                        m_names("Date.DayOfWeek([Date], Day.Sunday)", m_names_of.days),
                    )
                    .sorted_by("Day of Week Number"),
                );
            }
            "fiscal" => {
                let (dax_year, m_year) = if fm == 1 {
                    ("YEAR([Date])".to_string(), "Date.Year([Date])".to_string())
                } else {
                    (
                        format!("YEAR([Date]) + IF(MONTH([Date]) >= {fm}, 1, 0)"),
                        format!("Date.Year([Date]) + (if Date.Month([Date]) >= {fm} then 1 else 0)"),
                    )
                };
                let shift = 12 - fm;
                out.push(Col::int("Fiscal Year", dax_year, m_year));
                out.push(Col::int(
                    "Fiscal Quarter",
                    format!("QUOTIENT(MOD(MONTH([Date]) + {shift}, 12), 3) + 1"),
                    format!("Number.IntegerDivide(Number.Mod(Date.Month([Date]) + {shift}, 12), 3) + 1"),
                ));
                out.push(Col::int(
                    "Fiscal Month Number",
                    format!("MOD(MONTH([Date]) + {shift}, 12) + 1"),
                    format!("Number.Mod(Date.Month([Date]) + {shift}, 12) + 1"),
                ));
            }
            "holidays" => {
                let arms: Vec<String> = spec
                    .holidays
                    .iter()
                    .map(|(d, n)| format!("{}, {}", dax_date(*d), dax_str(n)))
                    .collect();
                out.push(Col::text(
                    "Holiday",
                    format!("SWITCH([Date], {}, BLANK())", arms.join(", ")),
                    "let i = List.PositionOf(HolidayDates, [Date]) in if i < 0 then null else HolidayNames{i}".into(),
                ));
            }
            _ => {}
        }
    }
    out
}

/// The calculated table's DAX.
fn dax_expression(spec: &Spec, cols: &[Col]) -> String {
    let calendar = format!("CALENDAR({}, {})", dax_date(spec.start), dax_date(spec.end));
    if cols.is_empty() {
        return calendar;
    }
    let mut out = format!("ADDCOLUMNS(\n\t{calendar}");
    for c in cols {
        out.push_str(&format!(",\n\t{}, {}", dax_str(c.name), c.dax));
    }
    out.push_str("\n)");
    out
}

/// The M query.
fn m_expression(spec: &Spec, cols: &[Col]) -> String {
    let days = spec.end.saturating_sub(spec.start).saturating_add(1);
    let mut steps = vec![format!(
        "Source = List.Dates({}, {days}, #duration(1, 0, 0, 0))",
        m_date(spec.start)
    )];
    if spec.groups.contains(&"holidays") {
        let dates: Vec<String> = spec.holidays.iter().map(|(d, _)| m_date(*d)).collect();
        let names: Vec<String> = spec.holidays.iter().map(|(_, n)| m_str(n)).collect();
        steps.push(format!("HolidayDates = {{{}}}", dates.join(", ")));
        steps.push(format!("HolidayNames = {{{}}}", names.join(", ")));
    }
    let mut last = "#\"Converted to Table\"".to_string();
    steps.push(format!(
        "{last} = Table.FromColumns({{Source}}, type table [Date = date])"
    ));
    for c in cols {
        let step = format!("#\"Added {}\"", c.name);
        let ty = if c.data_type == DataType::Int64 {
            "Int64.Type"
        } else {
            "type text"
        };
        steps.push(format!(
            "{step} = Table.AddColumn({last}, {}, each {}, {ty})",
            m_str(c.name),
            c.m
        ));
        last = step;
    }
    format!("let\n    {}\nin\n    {last}", steps.join(",\n    "))
}

/// `model.add_date_table`.
pub(crate) fn add_date_table(s: &mut Session, p: &Value) -> Result<Value, String> {
    let (mut spec, auto) = read_spec(s, p)?;
    let mut warnings: Vec<String> = Vec::new();
    if spec.end < spec.start {
        // no bounds given: auto (explicitly or by default)
        if auto.is_none() {
            warnings.push("no `start`/`end`: bounds taken from the model's dates (auto)".into());
        }
        (spec.start, spec.end) = auto_bounds(s, &mut warnings)?;
    }
    check_span(spec.start, spec.end)?;
    let outside = spec
        .holidays
        .iter()
        .filter(|(d, _)| *d < spec.start || *d > spec.end)
        .count();
    if outside > 0 {
        warnings.push(format!(
            "{outside} holiday(s) fall outside {} to {} and appear on no row",
            iso_text(spec.start),
            iso_text(spec.end)
        ));
    }
    let cols = columns(&spec);
    if spec.localized && in_language(spec.culture).is_none() {
        warnings.push(format!(
            "the columns keep their English names: BIcraft names them in English and French, not in {}",
            spec.culture.name
        ));
    }
    let expression = match spec.source {
        "m" => m_expression(&spec, &cols),
        _ => dax_expression(&spec, &cols),
    };
    let table = spec.name.clone();
    let key = dax_column(&table, DATE);
    crate::parameters::atomic(s, |s| {
        let import = if spec.source == "m" {
            json!({"name": table, "m": expression})
        } else {
            json!({"name": table, "dax": expression})
        };
        let loaded = crate::pbix_struct::import(s, &import, false, false)?;
        let rows = loaded.get("rows").cloned().unwrap_or(Value::Null);
        // types, summarization and sort-by columns, the DAX check, auto date/time: one model edit
        let edited = apply(s, &json!({}), |m| {
            let mut edit = Edit::new(json!({}));
            if spec.source == "dax" {
                edit.check(format!("calculated table {}", quoted(&table)), &expression, None);
            }
            set_columns(m, &table, &cols)?;
            if spec.disable_auto_date {
                set_auto_date_off(m, &mut edit.notes);
            }
            Ok(edit)
        })?;
        let mut marked = Value::Null;
        if spec.mark {
            let r = crate::edit::table_set(
                s,
                &json!({"name": table, "data_category": crate::date_table::TIME, "key_column": DATE}),
            )?;
            marked = r.get("data_checked").cloned().unwrap_or(Value::Null);
            collect(&r, &mut warnings);
        }
        let mut relationships = Vec::new();
        for (t, c) in &spec.relate {
            let from = dax_column(t, c);
            let r = crate::relationship_review::relationship_add(
                s,
                &json!({
                    "from": from,
                    "to": key,
                    "active": true,
                    "cross_filter": "single",
                    "from_cardinality": "many",
                    "to_cardinality": "one",
                }),
            )
            .map_err(|e| format!("relate_to {from}: {e}"))?;
            relationships.push(
                json!({"from": from, "to": key, "name": r.get("name").cloned().unwrap_or(Value::Null)}),
            );
            collect(&r, &mut warnings);
        }
        collect(&edited, &mut warnings);
        collect(&loaded, &mut warnings);
        let mut out = Map::new();
        out.insert("table".into(), json!(table));
        out.insert("source".into(), json!(spec.source));
        out.insert("expression".into(), json!(expression));
        out.insert("start".into(), json!(iso_text(spec.start)));
        out.insert("end".into(), json!(iso_text(spec.end)));
        out.insert("rows".into(), rows);
        let mut names = vec![DATE];
        names.extend(cols.iter().map(|c| c.name));
        out.insert("columns".into(), json!(names));
        out.insert("culture".into(), json!(spec.culture.name));
        out.insert("first_day_of_week".into(), json!(WEEKDAYS.get(spec.first_day)));
        out.insert("iso_weeks".into(), json!(spec.iso));
        out.insert("fiscal_year_start_month".into(), json!(spec.fiscal_start));
        out.insert("marked_as_date_table".into(), json!(spec.mark));
        out.insert("data_checked".into(), marked);
        out.insert("relationships".into(), json!(relationships));
        out.insert(
            "auto_date_time".into(),
            json!(if spec.disable_auto_date {
                "off"
            } else {
                "unchanged"
            }),
        );
        out.insert("warnings".into(), json!(warnings));
        if let Some(d) = edited.get("diagnostics") {
            out.insert("diagnostics".into(), d.clone());
        }
        Ok(Value::Object(out))
    })
}

/// A table name as DAX, always quoted (`'Date'`).
fn quoted(table: &str) -> String {
    format!("'{}'", table.replace('\'', "''"))
}

/// Adds an answer's `warnings` to `into`.
fn collect(answer: &Value, into: &mut Vec<String>) {
    if let Some(w) = answer.get("warnings").and_then(Value::as_array) {
        for x in w.iter().filter_map(Value::as_str) {
            if !into.iter().any(|y| y == x) {
                into.push(x.to_string());
            }
        }
    }
}

/// The generated columns' types, `summarizeBy: none` (a year is not summed) and sort-by columns.
fn set_columns(m: &mut SemanticModel, table: &str, cols: &[Col]) -> Result<(), String> {
    let t = m
        .tables
        .iter_mut()
        .find(|t| t.name == table)
        .ok_or("internal: the date table is gone")?;
    for spec in cols {
        let c = t
            .columns
            .iter_mut()
            .find(|c| c.name == spec.name)
            .ok_or_else(|| format!("internal: the date table has no column `{}`", spec.name))?;
        if c.data_type != spec.data_type {
            c.data_type = spec.data_type;
            c.format_string = None;
        }
        c.summarize_by = Some("none".into());
        c.sort_by_column = spec.sort_by.map(str::to_string);
        crate::desktop_defaults::new_column(c, true, None);
    }
    if let Some(c) = t.columns.iter_mut().find(|c| c.name == DATE) {
        c.summarize_by = Some("none".into());
        crate::desktop_defaults::new_column(c, true, Some(bicraft_data::DateKind::Date));
    }
    Ok(())
}

/// Turns auto date/time off for the file (the annotation the Options page writes).
fn set_auto_date_off(m: &mut SemanticModel, notes: &mut Vec<String>) {
    match m.annotations.iter_mut().find(|a| a.name == AUTO_DATE) {
        Some(a) => a.value = "0".into(),
        None => m.annotations.push(Annotation {
            name: AUTO_DATE.into(),
            value: "0".into(),
        }),
    }
    let left = m
        .tables
        .iter()
        .filter(|t| crate::model_props::is_auto_date_table(t))
        .count();
    if left > 0 {
        notes.push(format!(
            "auto date/time is off for the file; its {left} auto date table(s) stay until \
             column.remove_variation removes them (Power BI Desktop removes them when the option is cleared)"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_parse_strictly() {
        assert!(parse_date("start", "2025-02-28").is_ok());
        for bad in [
            "2025-02-30",
            "2025-2-1",
            "25-01-01",
            "2025-01-01-01",
            "",
            "1899-12-31",
            "2201-01-01",
        ] {
            assert!(parse_date("start", bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn span_cap() {
        let a = calendar::serial_from_civil(2000, 1, 1);
        assert!(check_span(a, calendar::serial_from_civil(2099, 12, 31)).is_ok());
        assert!(check_span(a, calendar::serial_from_civil(2100, 1, 1)).is_err());
    }
}
