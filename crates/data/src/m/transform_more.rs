//! The editor's row, column, text, number and date transforms beyond the first ribbon's
//! ([`super::transform`]): Remove and Keep rows, Fill, Replace errors, Transpose, Reverse rows,
//! Use headers as first row, Move (reorder), Duplicate column, Index column, Merge columns,
//! Conditional column, and the Transform / Add column menus' Format, Extract, Standard,
//! Scientific, Trigonometry, Rounding, Information, Date, Time and Duration items, each in place
//! (`Table.TransformColumns`) or as a new column (`Table.AddColumn`); Count rows, Convert to list,
//! Split column by number of characters, by positions and by a change of kind of character
//! (lowercase to uppercase, digit to non-digit and the reverse), Invoke custom function, and the Add column tab's
//! Standard operations between columns.
//!
//! The function shapes follow the public Power Query M function reference (Microsoft Learn:
//! `Table.Skip`, `Table.RemoveLastN`, `Table.FirstN`, `Table.LastN`, `Table.Range`,
//! `Table.AlternateRows`, `Table.RemoveRowsWithErrors`, `Table.SelectRowsWithErrors`,
//! `Table.ReplaceErrorValues`, `Table.FillDown`, `Table.FillUp`, `Table.Transpose`,
//! `Table.ReverseRows`, `Table.DemoteHeaders`, `Table.ReorderColumns`, `Table.DuplicateColumn`,
//! `Table.AddIndexColumn`, `Table.CombineColumns`, `Table.TransformColumns`, `Table.AddColumn`,
//! `Table.RowCount`, `Table.SplitColumn`, `Splitter.SplitTextByRepeatedLengths`,
//! `Splitter.SplitTextByPositions`, `Splitter.SplitTextByCharacterTransition`, `List.Product`
//! and the `Text.*`, `Number.*`, `Date.*`, `DateTime.*` and `Time.*` functions they call). The
//! English step and column names are BIcraft's choice in the style of the first ribbon's; they are
//! not compared with what Desktop writes.

use crate::DateKind;

use super::transform::{
    FilterOp, Literal, MAX_COLUMNS, MAX_PARTS, SplitAt, SplitTo, field, ident, split_step, text, texts,
};

/// Largest row count or position a row transform takes.
pub const MAX_ROWS: u64 = 1_000_000_000;
/// Most rules of one conditional column.
pub const MAX_RULES: usize = 100;

/// A per-value operation of the Transform and Add column menus.
#[derive(Debug, Clone, PartialEq)]
pub enum ColumnOp {
    Lower,
    Upper,
    Proper,
    Trim,
    Clean,
    Prefix(String),
    Suffix(String),
    Length,
    FirstChars(u64),
    LastChars(u64),
    /// Characters from `start` (0-based), `count` of them.
    TextRange {
        start: u64,
        count: u64,
    },
    BeforeDelimiter(String),
    AfterDelimiter(String),
    Year,
    Month,
    Day,
    Quarter,
    MonthName,
    DayName,
    DayOfWeek,
    WeekOfYear,
    DayOfYear,
    StartOfMonth,
    EndOfMonth,
    StartOfYear,
    EndOfYear,
    /// The date part of a date/time.
    DateOnly,
    Hour,
    Minute,
    Second,
    /// Round to these decimal places.
    Round(u32),
    RoundUp,
    RoundDown,
    Abs,
    Add(f64),
    Subtract(f64),
    Multiply(f64),
    Divide(f64),
    /// Text between a start and an end delimiter.
    BetweenDelimiters(String, String),
    IntegerDivide(f64),
    Modulo(f64),
    /// `n` percent of the value.
    Percentage(f64),
    /// The value as a percentage of `n`.
    PercentOf(f64),
    Power(f64),
    SquareRoot,
    Exponent,
    Log10,
    Ln,
    Factorial,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    IsEven,
    IsOdd,
    Sign,
    /// Today's date minus the date (a duration).
    Age,
    StartOfQuarter,
    EndOfQuarter,
    StartOfWeek,
    EndOfWeek,
    StartOfDay(Option<DateKind>),
    EndOfDay(Option<DateKind>),
    DaysInMonth,
    WeekOfMonth,
    /// The time part of a date/time.
    TimeOnly,
    StartOfHour(Option<DateKind>),
    EndOfHour(Option<DateKind>),
    DurationDays,
    DurationHours,
    DurationMinutes,
    DurationSeconds,
    /// Total days divided by 365.
    TotalYears,
    TotalDays,
    TotalHours,
    TotalMinutes,
    TotalSeconds,
    /// Parse › JSON: the text read as a JSON document.
    ParseJson,
    /// Parse › XML: the text read as an XML document's tables (`Xml.Tables`).
    ParseXml,
}

/// The operation names (`op` of `column_op`) and what each takes: `""` nothing, `"text"`,
/// `"texts"` (`text` and `end`), `"count"`, `"range"` (start and count), `"number"`, `"digits"`.
pub const COLUMN_OPS: [(&str, &str); 81] = [
    ("lower", ""),
    ("upper", ""),
    ("proper", ""),
    ("trim", ""),
    ("clean", ""),
    ("prefix", "text"),
    ("suffix", "text"),
    ("length", ""),
    ("first_chars", "count"),
    ("last_chars", "count"),
    ("text_range", "range"),
    ("before_delimiter", "text"),
    ("after_delimiter", "text"),
    ("year", ""),
    ("month", ""),
    ("day", ""),
    ("quarter", ""),
    ("month_name", ""),
    ("day_name", ""),
    ("day_of_week", ""),
    ("week_of_year", ""),
    ("day_of_year", ""),
    ("start_of_month", ""),
    ("end_of_month", ""),
    ("start_of_year", ""),
    ("end_of_year", ""),
    ("date_only", ""),
    ("hour", ""),
    ("minute", ""),
    ("second", ""),
    ("round", "digits"),
    ("round_up", ""),
    ("round_down", ""),
    ("abs", ""),
    ("add", "number"),
    ("subtract", "number"),
    ("multiply", "number"),
    ("divide", "number"),
    ("between_delimiters", "texts"),
    ("integer_divide", "number"),
    ("modulo", "number"),
    ("percentage", "number"),
    ("percent_of", "number"),
    ("power", "number"),
    ("square_root", ""),
    ("exponent", ""),
    ("log10", ""),
    ("ln", ""),
    ("factorial", ""),
    ("sin", ""),
    ("cos", ""),
    ("tan", ""),
    ("asin", ""),
    ("acos", ""),
    ("atan", ""),
    ("is_even", ""),
    ("is_odd", ""),
    ("sign", ""),
    ("age", ""),
    ("start_of_quarter", ""),
    ("end_of_quarter", ""),
    ("start_of_week", ""),
    ("end_of_week", ""),
    ("start_of_day", ""),
    ("end_of_day", ""),
    ("days_in_month", ""),
    ("week_of_month", ""),
    ("time_only", ""),
    ("start_of_hour", ""),
    ("end_of_hour", ""),
    ("duration_days", ""),
    ("duration_hours", ""),
    ("duration_minutes", ""),
    ("duration_seconds", ""),
    ("total_years", ""),
    ("total_days", ""),
    ("total_hours", ""),
    ("total_minutes", ""),
    ("total_seconds", ""),
    ("parse_json", ""),
    ("parse_xml", ""),
];

/// The arguments a [`ColumnOp`] is built from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpArgs {
    pub text: Option<String>,
    /// The end delimiter of `between_delimiters`.
    pub end: Option<String>,
    pub count: Option<u64>,
    pub start: Option<u64>,
    pub number: Option<f64>,
}

fn num(n: f64) -> String {
    Literal::Number(n).m()
}

impl ColumnOp {
    /// The operation `name` with its arguments.
    pub fn from_name(name: &str, a: &OpArgs) -> Result<Self, String> {
        let need_text = |what: &str| {
            a.text
                .clone()
                .filter(|t| !t.is_empty())
                .ok_or_else(|| format!("`{name}` needs `{what}`"))
        };
        let need_count = || {
            a.count
                .filter(|n| (1..=MAX_ROWS).contains(n))
                .ok_or_else(|| format!("`{name}` needs `count` (1 to {MAX_ROWS})"))
        };
        let need_number = || {
            a.number
                .filter(|n| n.is_finite())
                .ok_or_else(|| format!("`{name}` needs `number`"))
        };
        Ok(match name {
            "lower" => ColumnOp::Lower,
            "upper" => ColumnOp::Upper,
            "proper" => ColumnOp::Proper,
            "trim" => ColumnOp::Trim,
            "clean" => ColumnOp::Clean,
            "prefix" => ColumnOp::Prefix(need_text("text")?),
            "suffix" => ColumnOp::Suffix(need_text("text")?),
            "length" => ColumnOp::Length,
            "first_chars" => ColumnOp::FirstChars(need_count()?),
            "last_chars" => ColumnOp::LastChars(need_count()?),
            "text_range" => ColumnOp::TextRange {
                start: a.start.filter(|n| *n <= MAX_ROWS).unwrap_or(0),
                count: need_count()?,
            },
            "before_delimiter" => ColumnOp::BeforeDelimiter(need_text("text")?),
            "after_delimiter" => ColumnOp::AfterDelimiter(need_text("text")?),
            "year" => ColumnOp::Year,
            "month" => ColumnOp::Month,
            "day" => ColumnOp::Day,
            "quarter" => ColumnOp::Quarter,
            "month_name" => ColumnOp::MonthName,
            "day_name" => ColumnOp::DayName,
            "day_of_week" => ColumnOp::DayOfWeek,
            "week_of_year" => ColumnOp::WeekOfYear,
            "day_of_year" => ColumnOp::DayOfYear,
            "start_of_month" => ColumnOp::StartOfMonth,
            "end_of_month" => ColumnOp::EndOfMonth,
            "start_of_year" => ColumnOp::StartOfYear,
            "end_of_year" => ColumnOp::EndOfYear,
            "date_only" => ColumnOp::DateOnly,
            "hour" => ColumnOp::Hour,
            "minute" => ColumnOp::Minute,
            "second" => ColumnOp::Second,
            "round" => {
                let d = a.count.unwrap_or(0);
                ColumnOp::Round(
                    u32::try_from(d)
                        .ok()
                        .filter(|d| *d <= 15)
                        .ok_or("`round` takes 0 to 15 decimal places (`count`)")?,
                )
            }
            "round_up" => ColumnOp::RoundUp,
            "round_down" => ColumnOp::RoundDown,
            "abs" => ColumnOp::Abs,
            "add" => ColumnOp::Add(need_number()?),
            "subtract" => ColumnOp::Subtract(need_number()?),
            "multiply" => ColumnOp::Multiply(need_number()?),
            "divide" => {
                let n = need_number()?;
                if n == 0.0 {
                    return Err("`divide` cannot divide by 0".into());
                }
                ColumnOp::Divide(n)
            }
            "between_delimiters" => {
                let end = a
                    .end
                    .clone()
                    .filter(|t| !t.is_empty())
                    .ok_or("`between_delimiters` needs `end` (the end delimiter)")?;
                ColumnOp::BetweenDelimiters(need_text("text")?, end)
            }
            "integer_divide" | "modulo" | "percent_of" => {
                let n = need_number()?;
                if n == 0.0 {
                    return Err(format!("`{name}` cannot divide by 0"));
                }
                match name {
                    "integer_divide" => ColumnOp::IntegerDivide(n),
                    "modulo" => ColumnOp::Modulo(n),
                    _ => ColumnOp::PercentOf(n),
                }
            }
            "percentage" => ColumnOp::Percentage(need_number()?),
            "power" => ColumnOp::Power(need_number()?),
            "square_root" => ColumnOp::SquareRoot,
            "exponent" => ColumnOp::Exponent,
            "log10" => ColumnOp::Log10,
            "ln" => ColumnOp::Ln,
            "factorial" => ColumnOp::Factorial,
            "sin" => ColumnOp::Sin,
            "cos" => ColumnOp::Cos,
            "tan" => ColumnOp::Tan,
            "asin" => ColumnOp::Asin,
            "acos" => ColumnOp::Acos,
            "atan" => ColumnOp::Atan,
            "is_even" => ColumnOp::IsEven,
            "is_odd" => ColumnOp::IsOdd,
            "sign" => ColumnOp::Sign,
            "age" => ColumnOp::Age,
            "start_of_quarter" => ColumnOp::StartOfQuarter,
            "end_of_quarter" => ColumnOp::EndOfQuarter,
            "start_of_week" => ColumnOp::StartOfWeek,
            "end_of_week" => ColumnOp::EndOfWeek,
            "start_of_day" => ColumnOp::StartOfDay(None),
            "end_of_day" => ColumnOp::EndOfDay(None),
            "days_in_month" => ColumnOp::DaysInMonth,
            "week_of_month" => ColumnOp::WeekOfMonth,
            "time_only" => ColumnOp::TimeOnly,
            "start_of_hour" => ColumnOp::StartOfHour(None),
            "end_of_hour" => ColumnOp::EndOfHour(None),
            "duration_days" => ColumnOp::DurationDays,
            "duration_hours" => ColumnOp::DurationHours,
            "duration_minutes" => ColumnOp::DurationMinutes,
            "duration_seconds" => ColumnOp::DurationSeconds,
            "total_years" => ColumnOp::TotalYears,
            "total_days" => ColumnOp::TotalDays,
            "total_hours" => ColumnOp::TotalHours,
            "total_minutes" => ColumnOp::TotalMinutes,
            "total_seconds" => ColumnOp::TotalSeconds,
            "parse_json" => ColumnOp::ParseJson,
            "parse_xml" => ColumnOp::ParseXml,
            other => {
                return Err(format!(
                    "unknown `op` `{other}` (expected {})",
                    COLUMN_OPS.map(|x| x.0).join(", ")
                ));
            }
        })
    }

    pub fn name(&self) -> &'static str {
        match self {
            ColumnOp::Lower => "lower",
            ColumnOp::Upper => "upper",
            ColumnOp::Proper => "proper",
            ColumnOp::Trim => "trim",
            ColumnOp::Clean => "clean",
            ColumnOp::Prefix(_) => "prefix",
            ColumnOp::Suffix(_) => "suffix",
            ColumnOp::Length => "length",
            ColumnOp::FirstChars(_) => "first_chars",
            ColumnOp::LastChars(_) => "last_chars",
            ColumnOp::TextRange { .. } => "text_range",
            ColumnOp::BeforeDelimiter(_) => "before_delimiter",
            ColumnOp::AfterDelimiter(_) => "after_delimiter",
            ColumnOp::Year => "year",
            ColumnOp::Month => "month",
            ColumnOp::Day => "day",
            ColumnOp::Quarter => "quarter",
            ColumnOp::MonthName => "month_name",
            ColumnOp::DayName => "day_name",
            ColumnOp::DayOfWeek => "day_of_week",
            ColumnOp::WeekOfYear => "week_of_year",
            ColumnOp::DayOfYear => "day_of_year",
            ColumnOp::StartOfMonth => "start_of_month",
            ColumnOp::EndOfMonth => "end_of_month",
            ColumnOp::StartOfYear => "start_of_year",
            ColumnOp::EndOfYear => "end_of_year",
            ColumnOp::DateOnly => "date_only",
            ColumnOp::Hour => "hour",
            ColumnOp::Minute => "minute",
            ColumnOp::Second => "second",
            ColumnOp::Round(_) => "round",
            ColumnOp::RoundUp => "round_up",
            ColumnOp::RoundDown => "round_down",
            ColumnOp::Abs => "abs",
            ColumnOp::Add(_) => "add",
            ColumnOp::Subtract(_) => "subtract",
            ColumnOp::Multiply(_) => "multiply",
            ColumnOp::Divide(_) => "divide",
            ColumnOp::BetweenDelimiters(..) => "between_delimiters",
            ColumnOp::IntegerDivide(_) => "integer_divide",
            ColumnOp::Modulo(_) => "modulo",
            ColumnOp::Percentage(_) => "percentage",
            ColumnOp::PercentOf(_) => "percent_of",
            ColumnOp::Power(_) => "power",
            ColumnOp::SquareRoot => "square_root",
            ColumnOp::Exponent => "exponent",
            ColumnOp::Log10 => "log10",
            ColumnOp::Ln => "ln",
            ColumnOp::Factorial => "factorial",
            ColumnOp::Sin => "sin",
            ColumnOp::Cos => "cos",
            ColumnOp::Tan => "tan",
            ColumnOp::Asin => "asin",
            ColumnOp::Acos => "acos",
            ColumnOp::Atan => "atan",
            ColumnOp::IsEven => "is_even",
            ColumnOp::IsOdd => "is_odd",
            ColumnOp::Sign => "sign",
            ColumnOp::Age => "age",
            ColumnOp::StartOfQuarter => "start_of_quarter",
            ColumnOp::EndOfQuarter => "end_of_quarter",
            ColumnOp::StartOfWeek => "start_of_week",
            ColumnOp::EndOfWeek => "end_of_week",
            ColumnOp::StartOfDay(_) => "start_of_day",
            ColumnOp::EndOfDay(_) => "end_of_day",
            ColumnOp::DaysInMonth => "days_in_month",
            ColumnOp::WeekOfMonth => "week_of_month",
            ColumnOp::TimeOnly => "time_only",
            ColumnOp::StartOfHour(_) => "start_of_hour",
            ColumnOp::EndOfHour(_) => "end_of_hour",
            ColumnOp::DurationDays => "duration_days",
            ColumnOp::DurationHours => "duration_hours",
            ColumnOp::DurationMinutes => "duration_minutes",
            ColumnOp::DurationSeconds => "duration_seconds",
            ColumnOp::TotalYears => "total_years",
            ColumnOp::TotalDays => "total_days",
            ColumnOp::TotalHours => "total_hours",
            ColumnOp::TotalMinutes => "total_minutes",
            ColumnOp::TotalSeconds => "total_seconds",
            ColumnOp::ParseJson => "parse_json",
            ColumnOp::ParseXml => "parse_xml",
        }
    }

    /// The M applied to value `x` (`_` in place, `[Column]` in a new column).
    pub(crate) fn apply(&self, x: &str) -> String {
        let call = |f: &str| format!("{f}({x})");
        match self {
            ColumnOp::Lower => call("Text.Lower"),
            ColumnOp::Upper => call("Text.Upper"),
            ColumnOp::Proper => call("Text.Proper"),
            ColumnOp::Trim => call("Text.Trim"),
            ColumnOp::Clean => call("Text.Clean"),
            ColumnOp::Prefix(p) => format!("{} & {x}", text(p)),
            ColumnOp::Suffix(s) => format!("{x} & {}", text(s)),
            ColumnOp::Length => call("Text.Length"),
            ColumnOp::FirstChars(n) => format!("Text.Start({x}, {n})"),
            ColumnOp::LastChars(n) => format!("Text.End({x}, {n})"),
            ColumnOp::TextRange { start, count } => format!("Text.Middle({x}, {start}, {count})"),
            ColumnOp::BeforeDelimiter(d) => format!("Text.BeforeDelimiter({x}, {})", text(d)),
            ColumnOp::AfterDelimiter(d) => format!("Text.AfterDelimiter({x}, {})", text(d)),
            ColumnOp::Year => call("Date.Year"),
            ColumnOp::Month => call("Date.Month"),
            ColumnOp::Day => call("Date.Day"),
            ColumnOp::Quarter => call("Date.QuarterOfYear"),
            ColumnOp::MonthName => call("Date.MonthName"),
            ColumnOp::DayName => call("Date.DayOfWeekName"),
            ColumnOp::DayOfWeek => call("Date.DayOfWeek"),
            ColumnOp::WeekOfYear => call("Date.WeekOfYear"),
            ColumnOp::DayOfYear => call("Date.DayOfYear"),
            ColumnOp::StartOfMonth => call("Date.StartOfMonth"),
            ColumnOp::EndOfMonth => call("Date.EndOfMonth"),
            ColumnOp::StartOfYear => call("Date.StartOfYear"),
            ColumnOp::EndOfYear => call("Date.EndOfYear"),
            ColumnOp::DateOnly => call("DateTime.Date"),
            ColumnOp::Hour => call("Time.Hour"),
            ColumnOp::Minute => call("Time.Minute"),
            ColumnOp::Second => call("Time.Second"),
            ColumnOp::Round(d) => format!("Number.Round({x}, {d})"),
            ColumnOp::RoundUp => call("Number.RoundUp"),
            ColumnOp::RoundDown => call("Number.RoundDown"),
            ColumnOp::Abs => call("Number.Abs"),
            ColumnOp::Add(n) => format!("{x} + {}", num(*n)),
            ColumnOp::Subtract(n) => format!("{x} - {}", num(*n)),
            ColumnOp::Multiply(n) => format!("{x} * {}", num(*n)),
            ColumnOp::Divide(n) => format!("{x} / {}", num(*n)),
            ColumnOp::BetweenDelimiters(s, e) => {
                format!("Text.BetweenDelimiters({x}, {}, {})", text(s), text(e))
            }
            ColumnOp::IntegerDivide(n) => format!("Number.IntegerDivide({x}, {})", num(*n)),
            ColumnOp::Modulo(n) => format!("Number.Mod({x}, {})", num(*n)),
            ColumnOp::Percentage(n) => format!("{x} * {} / 100", num(*n)),
            ColumnOp::PercentOf(n) => format!("{x} / {} * 100", num(*n)),
            ColumnOp::Power(n) => format!("Number.Power({x}, {})", num(*n)),
            ColumnOp::SquareRoot => call("Number.Sqrt"),
            ColumnOp::Exponent => call("Number.Exp"),
            ColumnOp::Log10 => call("Number.Log10"),
            ColumnOp::Ln => call("Number.Ln"),
            ColumnOp::Factorial => call("Number.Factorial"),
            ColumnOp::Sin => call("Number.Sin"),
            ColumnOp::Cos => call("Number.Cos"),
            ColumnOp::Tan => call("Number.Tan"),
            ColumnOp::Asin => call("Number.Asin"),
            ColumnOp::Acos => call("Number.Acos"),
            ColumnOp::Atan => call("Number.Atan"),
            ColumnOp::IsEven => call("Number.IsEven"),
            ColumnOp::IsOdd => call("Number.IsOdd"),
            ColumnOp::Sign => call("Number.Sign"),
            ColumnOp::Age => format!("Date.From(DateTime.LocalNow()) - {x}"),
            ColumnOp::StartOfQuarter => call("Date.StartOfQuarter"),
            ColumnOp::EndOfQuarter => call("Date.EndOfQuarter"),
            ColumnOp::StartOfWeek => call("Date.StartOfWeek"),
            ColumnOp::EndOfWeek => call("Date.EndOfWeek"),
            ColumnOp::StartOfDay(_) => call("Date.StartOfDay"),
            ColumnOp::EndOfDay(_) => call("Date.EndOfDay"),
            ColumnOp::DaysInMonth => call("Date.DaysInMonth"),
            ColumnOp::WeekOfMonth => call("Date.WeekOfMonth"),
            ColumnOp::TimeOnly => call("DateTime.Time"),
            ColumnOp::StartOfHour(_) => call("Time.StartOfHour"),
            ColumnOp::EndOfHour(_) => call("Time.EndOfHour"),
            ColumnOp::DurationDays => call("Duration.Days"),
            ColumnOp::DurationHours => call("Duration.Hours"),
            ColumnOp::DurationMinutes => call("Duration.Minutes"),
            ColumnOp::DurationSeconds => call("Duration.Seconds"),
            ColumnOp::TotalYears => format!("Duration.TotalDays({x}) / 365"),
            ColumnOp::TotalDays => call("Duration.TotalDays"),
            ColumnOp::TotalHours => call("Duration.TotalHours"),
            ColumnOp::TotalMinutes => call("Duration.TotalMinutes"),
            ColumnOp::TotalSeconds => call("Duration.TotalSeconds"),
            ColumnOp::ParseJson => call("Json.Document"),
            ColumnOp::ParseXml => call("Xml.Tables"),
        }
    }

    /// The function `Table.TransformColumns` takes: the library function itself when the
    /// operation is a one-argument call, else `each …` over `_`.
    fn function(&self) -> String {
        let a = self.apply("_");
        match a.strip_suffix("(_)") {
            Some(f) if !f.contains(' ') => f.to_string(),
            _ => format!("each {a}"),
        }
    }

    /// Whether the values have the type of the column read ([`ColumnOp::reads`]).
    pub fn follows_column(&self) -> bool {
        matches!(
            self,
            ColumnOp::StartOfDay(_)
                | ColumnOp::EndOfDay(_)
                | ColumnOp::StartOfHour(_)
                | ColumnOp::EndOfHour(_)
        )
    }

    /// Tells an operation that [follows its column](ColumnOp::follows_column) what the type of that is.
    pub fn reads(&mut self, column: Option<DateKind>) {
        if let ColumnOp::StartOfDay(kind)
        | ColumnOp::EndOfDay(kind)
        | ColumnOp::StartOfHour(kind)
        | ColumnOp::EndOfHour(kind) = self
        {
            *kind = column;
        }
    }

    /// The type of the values it gives.
    pub(crate) fn ty(&self) -> &'static str {
        match self {
            ColumnOp::Lower
            | ColumnOp::Upper
            | ColumnOp::Proper
            | ColumnOp::Trim
            | ColumnOp::Clean
            | ColumnOp::Prefix(_)
            | ColumnOp::Suffix(_)
            | ColumnOp::FirstChars(_)
            | ColumnOp::LastChars(_)
            | ColumnOp::TextRange { .. }
            | ColumnOp::BeforeDelimiter(_)
            | ColumnOp::AfterDelimiter(_)
            | ColumnOp::MonthName
            | ColumnOp::DayName => "type text",
            ColumnOp::Length
            | ColumnOp::Year
            | ColumnOp::Month
            | ColumnOp::Day
            | ColumnOp::Quarter
            | ColumnOp::DayOfWeek
            | ColumnOp::WeekOfYear
            | ColumnOp::DayOfYear
            | ColumnOp::Hour
            | ColumnOp::Minute
            | ColumnOp::RoundUp
            | ColumnOp::RoundDown => "Int64.Type",
            ColumnOp::StartOfMonth
            | ColumnOp::EndOfMonth
            | ColumnOp::StartOfYear
            | ColumnOp::EndOfYear
            | ColumnOp::DateOnly => "type date",
            ColumnOp::Second
            | ColumnOp::Round(_)
            | ColumnOp::Abs
            | ColumnOp::Add(_)
            | ColumnOp::Subtract(_)
            | ColumnOp::Multiply(_)
            | ColumnOp::Divide(_)
            | ColumnOp::Modulo(_)
            | ColumnOp::Percentage(_)
            | ColumnOp::PercentOf(_)
            | ColumnOp::Power(_)
            | ColumnOp::SquareRoot
            | ColumnOp::Exponent
            | ColumnOp::Log10
            | ColumnOp::Ln
            | ColumnOp::Factorial
            | ColumnOp::Sin
            | ColumnOp::Cos
            | ColumnOp::Tan
            | ColumnOp::Asin
            | ColumnOp::Acos
            | ColumnOp::Atan
            | ColumnOp::DurationSeconds
            | ColumnOp::TotalYears
            | ColumnOp::TotalDays
            | ColumnOp::TotalHours
            | ColumnOp::TotalMinutes
            | ColumnOp::TotalSeconds => "type number",
            ColumnOp::BetweenDelimiters(..) => "type text",
            ColumnOp::IntegerDivide(_)
            | ColumnOp::Sign
            | ColumnOp::DaysInMonth
            | ColumnOp::WeekOfMonth
            | ColumnOp::DurationDays
            | ColumnOp::DurationHours
            | ColumnOp::DurationMinutes => "Int64.Type",
            ColumnOp::IsEven | ColumnOp::IsOdd => "type logical",
            ColumnOp::Age => "type duration",
            ColumnOp::StartOfQuarter
            | ColumnOp::EndOfQuarter
            | ColumnOp::StartOfWeek
            | ColumnOp::EndOfWeek => "type date",
            // Start and End of day and hour give the type of the column they read
            ColumnOp::StartOfDay(kind)
            | ColumnOp::EndOfDay(kind)
            | ColumnOp::StartOfHour(kind)
            | ColumnOp::EndOfHour(kind) => match kind {
                Some(DateKind::Date) => "type date",
                Some(DateKind::Time) => "type time",
                Some(DateKind::DateTimeZone) => "type datetimezone",
                _ => "type datetime",
            },
            ColumnOp::TimeOnly => "type time",
            // a record, a list or a value: the step before an Expand
            ColumnOp::ParseJson => "type any",
            // the tables of the document: the step before an Expand
            ColumnOp::ParseXml => "type table",
        }
    }

    /// (step name in place, new column's default name).
    fn names(&self) -> (&'static str, &'static str) {
        match self {
            ColumnOp::Lower => ("Lowercased Text", "lowercase"),
            ColumnOp::Upper => ("Uppercased Text", "UPPERCASE"),
            ColumnOp::Proper => ("Capitalized Each Word", "Capitalize Each Word"),
            ColumnOp::Trim => ("Trimmed Text", "Trim"),
            ColumnOp::Clean => ("Cleaned Text", "Clean"),
            ColumnOp::Prefix(_) => ("Added Prefix", "Prefix"),
            ColumnOp::Suffix(_) => ("Added Suffix", "Suffix"),
            ColumnOp::Length => ("Calculated Text Length", "Length"),
            ColumnOp::FirstChars(_) => ("Extracted First Characters", "First Characters"),
            ColumnOp::LastChars(_) => ("Extracted Last Characters", "Last Characters"),
            ColumnOp::TextRange { .. } => ("Extracted Text Range", "Text Range"),
            ColumnOp::BeforeDelimiter(_) => ("Extracted Text Before Delimiter", "Text Before Delimiter"),
            ColumnOp::AfterDelimiter(_) => ("Extracted Text After Delimiter", "Text After Delimiter"),
            ColumnOp::Year => ("Extracted Year", "Year"),
            ColumnOp::Month => ("Extracted Month", "Month"),
            ColumnOp::Day => ("Extracted Day", "Day"),
            ColumnOp::Quarter => ("Extracted Quarter", "Quarter"),
            ColumnOp::MonthName => ("Extracted Month Name", "Month Name"),
            ColumnOp::DayName => ("Extracted Day Name", "Day Name"),
            ColumnOp::DayOfWeek => ("Extracted Day of Week", "Day of Week"),
            ColumnOp::WeekOfYear => ("Extracted Week of Year", "Week of Year"),
            ColumnOp::DayOfYear => ("Extracted Day of Year", "Day of Year"),
            ColumnOp::StartOfMonth => ("Calculated Start of Month", "Start of Month"),
            ColumnOp::EndOfMonth => ("Calculated End of Month", "End of Month"),
            ColumnOp::StartOfYear => ("Calculated Start of Year", "Start of Year"),
            ColumnOp::EndOfYear => ("Calculated End of Year", "End of Year"),
            ColumnOp::DateOnly => ("Extracted Date", "Date"),
            ColumnOp::Hour => ("Extracted Hour", "Hour"),
            ColumnOp::Minute => ("Extracted Minute", "Minute"),
            ColumnOp::Second => ("Extracted Second", "Second"),
            ColumnOp::Round(_) => ("Rounded Off", "Round"),
            ColumnOp::RoundUp => ("Rounded Up", "Round Up"),
            ColumnOp::RoundDown => ("Rounded Down", "Round Down"),
            ColumnOp::Abs => ("Calculated Absolute Value", "Absolute Value"),
            ColumnOp::Add(_) => ("Added to Column", "Addition"),
            ColumnOp::Subtract(_) => ("Subtracted from Column", "Subtraction"),
            ColumnOp::Multiply(_) => ("Multiplied Column", "Multiplication"),
            ColumnOp::Divide(_) => ("Divided Column", "Division"),
            ColumnOp::BetweenDelimiters(..) => {
                ("Extracted Text Between Delimiters", "Text Between Delimiters")
            }
            ColumnOp::IntegerDivide(_) => ("Integer-Divided Column", "Integer-Division"),
            ColumnOp::Modulo(_) => ("Calculated Modulo", "Modulo"),
            ColumnOp::Percentage(_) => ("Calculated Percentage", "Percentage"),
            ColumnOp::PercentOf(_) => ("Calculated Percent Of", "Percent Of"),
            ColumnOp::Power(_) => ("Calculated Power", "Power"),
            ColumnOp::SquareRoot => ("Calculated Square Root", "Square Root"),
            ColumnOp::Exponent => ("Calculated Exponent", "Exponent"),
            ColumnOp::Log10 => ("Calculated Base-10 Logarithm", "Base-10 Logarithm"),
            ColumnOp::Ln => ("Calculated Natural Logarithm", "Natural Logarithm"),
            ColumnOp::Factorial => ("Calculated Factorial", "Factorial"),
            ColumnOp::Sin => ("Calculated Sine", "Sine"),
            ColumnOp::Cos => ("Calculated Cosine", "Cosine"),
            ColumnOp::Tan => ("Calculated Tangent", "Tangent"),
            ColumnOp::Asin => ("Calculated Arcsine", "Arcsine"),
            ColumnOp::Acos => ("Calculated Arccosine", "Arccosine"),
            ColumnOp::Atan => ("Calculated Arctangent", "Arctangent"),
            ColumnOp::IsEven => ("Calculated Is Even", "Is Even"),
            ColumnOp::IsOdd => ("Calculated Is Odd", "Is Odd"),
            ColumnOp::Sign => ("Calculated Sign", "Sign"),
            ColumnOp::Age => ("Calculated Age", "Age"),
            ColumnOp::StartOfQuarter => ("Calculated Start of Quarter", "Start of Quarter"),
            ColumnOp::EndOfQuarter => ("Calculated End of Quarter", "End of Quarter"),
            ColumnOp::StartOfWeek => ("Calculated Start of Week", "Start of Week"),
            ColumnOp::EndOfWeek => ("Calculated End of Week", "End of Week"),
            ColumnOp::StartOfDay(_) => ("Calculated Start of Day", "Start of Day"),
            ColumnOp::EndOfDay(_) => ("Calculated End of Day", "End of Day"),
            ColumnOp::DaysInMonth => ("Calculated Days in Month", "Days in Month"),
            ColumnOp::WeekOfMonth => ("Extracted Week of Month", "Week of Month"),
            ColumnOp::TimeOnly => ("Extracted Time", "Time"),
            ColumnOp::StartOfHour(_) => ("Calculated Start of Hour", "Start of Hour"),
            ColumnOp::EndOfHour(_) => ("Calculated End of Hour", "End of Hour"),
            ColumnOp::DurationDays => ("Extracted Days", "Days"),
            ColumnOp::DurationHours => ("Extracted Hours", "Hours"),
            ColumnOp::DurationMinutes => ("Extracted Minutes", "Minutes"),
            ColumnOp::DurationSeconds => ("Extracted Seconds", "Seconds"),
            ColumnOp::TotalYears => ("Calculated Total Years", "Total Years"),
            ColumnOp::TotalDays => ("Calculated Total Days", "Total Days"),
            ColumnOp::TotalHours => ("Calculated Total Hours", "Total Hours"),
            ColumnOp::TotalMinutes => ("Calculated Total Minutes", "Total Minutes"),
            ColumnOp::TotalSeconds => ("Calculated Total Seconds", "Total Seconds"),
            ColumnOp::ParseJson => ("Parsed JSON", "JSON"),
            ColumnOp::ParseXml => ("Parsed XML", "XML"),
        }
    }

    /// The new column's default name.
    pub fn column_name(&self) -> &'static str {
        self.names().1
    }
}

/// What a conditional column gives, or compares a column with: a value, or the row's value of another column.
#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    Value(Literal),
    Column(String),
}

impl Operand {
    fn m(&self) -> String {
        match self {
            Operand::Value(v) => v.m(),
            Operand::Column(c) => field(c),
        }
    }
}

/// One rule of a conditional column: when `column op value`, the output.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub column: String,
    pub op: FilterOp,
    pub value: Operand,
    pub output: Operand,
}

/// A statistic of the Transform and Add column tabs' Statistics menus, with the `List.*`
/// function of the M reference that computes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stat {
    Sum,
    Min,
    Max,
    Median,
    Average,
    StandardDeviation,
    /// The values that are not null.
    Count,
    /// The distinct values that are not null.
    CountDistinct,
}

impl Stat {
    pub const ALL: [Stat; 8] = [
        Stat::Sum,
        Stat::Min,
        Stat::Max,
        Stat::Median,
        Stat::Average,
        Stat::StandardDeviation,
        Stat::Count,
        Stat::CountDistinct,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Stat::Sum => "sum",
            Stat::Min => "min",
            Stat::Max => "max",
            Stat::Median => "median",
            Stat::Average => "average",
            Stat::StandardDeviation => "standard_deviation",
            Stat::Count => "count",
            Stat::CountDistinct => "count_distinct",
        }
    }

    pub fn from_name(name: &str) -> Option<Stat> {
        Stat::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The M of the statistic of list `list`.
    fn m(self, list: &str) -> String {
        match self {
            Stat::Sum => format!("List.Sum({list})"),
            Stat::Min => format!("List.Min({list})"),
            Stat::Max => format!("List.Max({list})"),
            Stat::Median => format!("List.Median({list})"),
            Stat::Average => format!("List.Average({list})"),
            Stat::StandardDeviation => format!("List.StandardDeviation({list})"),
            Stat::Count => format!("List.NonNullCount({list})"),
            Stat::CountDistinct => format!("List.NonNullCount(List.Distinct({list}))"),
        }
    }

    /// (the word of its step names, the new column's default name).
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Stat::Sum => ("Sum", "Sum"),
            Stat::Min => ("Minimum", "Minimum"),
            Stat::Max => ("Maximum", "Maximum"),
            Stat::Median => ("Median", "Median"),
            Stat::Average => ("Average", "Average"),
            Stat::StandardDeviation => ("Standard Deviation", "Standard Deviation"),
            Stat::Count => ("Count", "Count"),
            Stat::CountDistinct => ("Distinct Count", "Distinct Count"),
        }
    }

    fn ty(self) -> &'static str {
        match self {
            Stat::Count | Stat::CountDistinct => "Int64.Type",
            _ => "type number",
        }
    }
}

/// An operation of the Standard menu between the values of several columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arithmetic {
    Add,
    Multiply,
    Subtract,
    Divide,
    IntegerDivide,
    Modulo,
    /// `[A] * [B] / 100`: B percent of A.
    Percentage,
    /// `[A] / [B] * 100`: A as a percentage of B.
    PercentOf,
}

impl Arithmetic {
    pub const ALL: [Arithmetic; 8] = [
        Arithmetic::Add,
        Arithmetic::Multiply,
        Arithmetic::Subtract,
        Arithmetic::Divide,
        Arithmetic::IntegerDivide,
        Arithmetic::Modulo,
        Arithmetic::Percentage,
        Arithmetic::PercentOf,
    ];

    /// The name of the same operation with a value (`column_op`).
    pub fn name(self) -> &'static str {
        match self {
            Arithmetic::Add => "add",
            Arithmetic::Multiply => "multiply",
            Arithmetic::Subtract => "subtract",
            Arithmetic::Divide => "divide",
            Arithmetic::IntegerDivide => "integer_divide",
            Arithmetic::Modulo => "modulo",
            Arithmetic::Percentage => "percentage",
            Arithmetic::PercentOf => "percent_of",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name() == name)
    }

    /// Whether it takes more than two columns.
    pub fn takes_many(self) -> bool {
        matches!(self, Arithmetic::Add | Arithmetic::Multiply)
    }

    /// The new column's default name.
    pub fn column_name(self) -> &'static str {
        match self {
            Arithmetic::Add => "Addition",
            Arithmetic::Multiply => "Multiplication",
            Arithmetic::Subtract => "Subtraction",
            Arithmetic::Divide => "Division",
            Arithmetic::IntegerDivide => "Integer-Division",
            Arithmetic::Modulo => "Modulo",
            Arithmetic::Percentage => "Percentage",
            Arithmetic::PercentOf => "Percent Of",
        }
    }

    /// The M over the values `x` (two or more).
    fn m(self, x: &[String], skip_blanks: bool) -> Result<String, String> {
        if self.takes_many() && x.len() >= 2 {
            if skip_blanks {
                let list = if self == Arithmetic::Add { "Sum" } else { "Product" };
                return Ok(format!("List.{list}({{{}}})", x.join(", ")));
            }
            let sign = if self == Arithmetic::Add { " + " } else { " * " };
            return Ok(x.join(sign));
        }
        let [a, b] = x else {
            return Err(format!(
                "column_arithmetic: `{}` takes {} columns",
                self.name(),
                if self.takes_many() { "two or more" } else { "two" }
            ));
        };
        Ok(match self {
            Arithmetic::Add => format!("{a} + {b}"),
            Arithmetic::Multiply => format!("{a} * {b}"),
            Arithmetic::Subtract => format!("{a} - {b}"),
            Arithmetic::Divide => format!("{a} / {b}"),
            Arithmetic::IntegerDivide => format!("Number.IntegerDivide({a}, {b})"),
            Arithmetic::Modulo => format!("Number.Mod({a}, {b})"),
            Arithmetic::Percentage => format!("{a} * {b} / 100"),
            Arithmetic::PercentOf => format!("{a} / {b} * 100"),
        })
    }

    /// The new column's M type.
    fn ty(self) -> &'static str {
        match self {
            Arithmetic::IntegerDivide => "Int64.Type",
            _ => "type number",
        }
    }
}

/// What a parameter of an invoked function is given.
#[derive(Debug, Clone, PartialEq)]
pub enum Argument {
    /// The row's value in this column.
    Column(String),
    Value(Literal),
}

/// Where Split column cuts a text by its characters: between one of the first kind and one of the
/// second that follows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transition {
    LowerToUpper,
    UpperToLower,
    DigitToNonDigit,
    NonDigitToDigit,
}

impl Transition {
    pub const ALL: [Transition; 4] = [
        Transition::LowerToUpper,
        Transition::UpperToLower,
        Transition::DigitToNonDigit,
        Transition::NonDigitToDigit,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Transition::LowerToUpper => "lower_to_upper",
            Transition::UpperToLower => "upper_to_lower",
            Transition::DigitToNonDigit => "digit_to_non_digit",
            Transition::NonDigitToDigit => "non_digit_to_digit",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    /// The two arguments of `Splitter.SplitTextByCharacterTransition`: lists of characters, or a
    /// function that says whether a character is no digit.
    fn arguments(self) -> &'static str {
        match self {
            Transition::LowerToUpper => "{\"a\"..\"z\"}, {\"A\"..\"Z\"}",
            Transition::UpperToLower => "{\"A\"..\"Z\"}, {\"a\"..\"z\"}",
            Transition::DigitToNonDigit => "{\"0\"..\"9\"}, (c) => not List.Contains({\"0\"..\"9\"}, c)",
            Transition::NonDigitToDigit => "(c) => not List.Contains({\"0\"..\"9\"}, c), {\"0\"..\"9\"}",
        }
    }
}

/// The transforms of this module.
#[derive(Debug, Clone, PartialEq)]
pub enum More {
    /// The query's value becomes the table's number of rows.
    CountRows,
    /// Convert to list, Drill down: the query's value becomes the column's values.
    ToList(String),
    /// Split a text column every `length` characters into `parts` columns `column.1`…
    SplitLength {
        column: String,
        length: u64,
        at: SplitAt,
        to: SplitTo,
    },
    /// Split a text column at `positions` (from 0, in order), one column for each.
    SplitPositions {
        column: String,
        positions: Vec<u64>,
        /// A row for each part instead of a column.
        rows: bool,
    },
    /// Split a text column where its characters change kind, into `parts` columns.
    SplitTransition {
        column: String,
        transition: Transition,
        to: SplitTo,
    },
    RemoveTopRows(u64),
    RemoveBottomRows(u64),
    KeepTopRows(u64),
    KeepBottomRows(u64),
    /// Keep `count` rows from row `first` (1-based, as the dialog counts).
    KeepRange {
        first: u64,
        count: u64,
    },
    /// From row `first` (1-based), remove `remove` rows then keep `keep`, again and again.
    RemoveAlternateRows {
        first: u64,
        remove: u64,
        keep: u64,
    },
    /// Rows whose every value is null or empty text.
    RemoveBlankRows,
    /// Rows with an error in these columns (none: in any column).
    RemoveErrors(Vec<String>),
    KeepErrors(Vec<String>),
    ReplaceErrors {
        columns: Vec<String>,
        value: Literal,
    },
    FillDown(Vec<String>),
    FillUp(Vec<String>),
    ReverseRows,
    Transpose,
    /// Use headers as first row.
    DemoteHeaders,
    /// Move: the columns in this order (the others keep their places after them).
    ReorderColumns(Vec<String>),
    DuplicateColumn {
        column: String,
        name: String,
    },
    AddIndex {
        name: String,
        start: i64,
        step: i64,
    },
    /// Merge columns into `name` with `delimiter`, in place or as a new column (`add`).
    MergeColumns {
        columns: Vec<String>,
        delimiter: String,
        name: String,
        add: bool,
    },
    ConditionalColumn {
        name: String,
        rules: Vec<Rule>,
        otherwise: Operand,
    },
    /// A per-value operation over `columns` in place, or into a new column `name` read from the
    /// first column (`add`).
    ColumnOp {
        op: ColumnOp,
        columns: Vec<String>,
        add: bool,
        name: Option<String>,
    },
    /// Statistics: of one column, the query's value then (not a table), or of each row's values
    /// in `columns` as a new column `name` (`add`).
    Statistics {
        stat: Stat,
        columns: Vec<String>,
        add: bool,
        name: Option<String>,
    },
    /// Standard over several columns: a new column `name` with `op` between each row's values, in
    /// the columns' order. A blank gives a blank, as M's operators do, unless `skip_blanks`: Add and
    /// Multiply then leave it out, as `List.Sum` and `List.Product` do (and Statistics › Sum).
    ColumnArithmetic {
        op: Arithmetic,
        columns: Vec<String>,
        name: Option<String>,
        skip_blanks: bool,
    },
    /// Invoke custom function: a new column `name` with function query `function` called for
    /// each row.
    InvokeFunction {
        function: String,
        arguments: Vec<Argument>,
        name: Option<String>,
    },
}

/// Most arguments of one invoked function.
pub const MAX_ARGUMENTS: usize = 100;

fn columns_ok(what: &str, c: &[String], may_be_empty: bool) -> Result<(), String> {
    if c.is_empty() && !may_be_empty {
        return Err(format!("{what}: name at least one column"));
    }
    if c.len() > MAX_COLUMNS {
        return Err(format!("{what}: at most {MAX_COLUMNS} columns"));
    }
    if c.iter().any(|x| x.is_empty()) {
        return Err(format!("{what}: a column name cannot be empty"));
    }
    Ok(())
}

/// A new column's name: the one given (never empty), else `default`.
fn new_name<'a>(what: &str, given: Option<&'a str>, default: &'a str) -> Result<&'a str, String> {
    match given.map(str::trim) {
        None => Ok(default),
        Some("") => Err(format!("{what}: the new column's name cannot be empty")),
        Some(n) => Ok(n),
    }
}

fn rows_ok(what: &str, n: u64) -> Result<u64, String> {
    if (1..=MAX_ROWS).contains(&n) {
        Ok(n)
    } else {
        Err(format!("{what}: 1 to {MAX_ROWS} rows"))
    }
}

impl More {
    pub fn kind(&self) -> &'static str {
        match self {
            More::CountRows => "count_rows",
            More::ToList(_) => "to_list",
            More::SplitLength { .. } => "split_length",
            More::SplitPositions { .. } => "split_positions",
            More::SplitTransition { .. } => "split_transition",
            More::RemoveTopRows(_) => "remove_top_rows",
            More::RemoveBottomRows(_) => "remove_bottom_rows",
            More::KeepTopRows(_) => "keep_top_rows",
            More::KeepBottomRows(_) => "keep_bottom_rows",
            More::KeepRange { .. } => "keep_range",
            More::RemoveAlternateRows { .. } => "remove_alternate_rows",
            More::RemoveBlankRows => "remove_blank_rows",
            More::RemoveErrors(_) => "remove_errors",
            More::KeepErrors(_) => "keep_errors",
            More::ReplaceErrors { .. } => "replace_errors",
            More::FillDown(_) => "fill_down",
            More::FillUp(_) => "fill_up",
            More::ReverseRows => "reverse_rows",
            More::Transpose => "transpose",
            More::DemoteHeaders => "demote_headers",
            More::ReorderColumns(_) => "reorder_columns",
            More::DuplicateColumn { .. } => "duplicate_column",
            More::AddIndex { .. } => "add_index",
            More::MergeColumns { .. } => "merge_columns",
            More::ConditionalColumn { .. } => "conditional_column",
            More::ColumnOp { .. } => "column_op",
            More::Statistics { .. } => "statistics",
            More::ColumnArithmetic { .. } => "column_arithmetic",
            More::InvokeFunction { .. } => "invoke_function",
        }
    }

    pub fn step_name(&self) -> String {
        match self {
            More::CountRows => "Counted Rows".into(),
            // the column's name, as a drill down reads in the steps list
            More::ToList(column) => column.clone(),
            More::SplitLength { .. } | More::SplitPositions { .. } => "Split Column by Position".into(),
            More::SplitTransition { .. } => "Split Column by Character Transition".into(),
            More::RemoveTopRows(_) => "Removed Top Rows".into(),
            More::RemoveBottomRows(_) => "Removed Bottom Rows".into(),
            More::KeepTopRows(_) => "Kept First Rows".into(),
            More::KeepBottomRows(_) => "Kept Last Rows".into(),
            More::KeepRange { .. } => "Kept Range of Rows".into(),
            More::RemoveAlternateRows { .. } => "Removed Alternate Rows".into(),
            More::RemoveBlankRows => "Removed Blank Rows".into(),
            More::RemoveErrors(_) => "Removed Errors".into(),
            More::KeepErrors(_) => "Kept Errors".into(),
            More::ReplaceErrors { .. } => "Replaced Errors".into(),
            More::FillDown(_) => "Filled Down".into(),
            More::FillUp(_) => "Filled Up".into(),
            More::ReverseRows => "Reversed Rows".into(),
            More::Transpose => "Transposed Table".into(),
            More::DemoteHeaders => "Demoted Headers".into(),
            More::ReorderColumns(_) => "Reordered Columns".into(),
            More::DuplicateColumn { .. } => "Duplicated Column".into(),
            More::AddIndex { .. } => "Added Index".into(),
            More::MergeColumns { add: false, .. } => "Merged Columns".into(),
            More::MergeColumns { add: true, .. } => "Inserted Merged Column".into(),
            More::ConditionalColumn { .. } => "Added Conditional Column".into(),
            More::ColumnOp { op, add: false, .. } => op.names().0.into(),
            More::ColumnOp { op, add: true, .. } => {
                let n = op.names().0;
                format!("Inserted {}", n.strip_prefix("Extracted ").unwrap_or(n))
            }
            More::Statistics {
                stat: Stat::Count,
                add: false,
                ..
            } => "Counted Values".into(),
            More::Statistics {
                stat: Stat::CountDistinct,
                add: false,
                ..
            } => "Counted Distinct Values".into(),
            More::Statistics { stat, add: false, .. } => format!("Calculated {}", stat.names().0),
            More::Statistics { stat, add: true, .. } => format!("Inserted {}", stat.names().0),
            More::ColumnArithmetic { op, .. } => format!("Inserted {}", op.column_name()),
            More::InvokeFunction { .. } => "Invoked Custom Function".into(),
        }
    }

    /// The step's M, reading step `prev` (its name, unquoted).
    pub fn m(&self, prev: &str) -> Result<String, String> {
        let p = ident(prev);
        Ok(match self {
            More::CountRows => format!("Table.RowCount({p})"),
            More::ToList(column) => {
                if column.is_empty() {
                    return Err("to_list: name the column".into());
                }
                format!("{p}{}", field(column))
            }
            More::SplitLength {
                column,
                length,
                at,
                to,
            } => {
                if !(1..=MAX_ROWS).contains(length) {
                    return Err(format!("split_length: `length` 1 to {MAX_ROWS} characters"));
                }
                let splitter = match at {
                    SplitAt::Each => format!("Splitter.SplitTextByRepeatedLengths({length})"),
                    SplitAt::EachFromEnd => format!("Splitter.SplitTextByRepeatedLengths({length}, true)"),
                    SplitAt::First => format!("Splitter.SplitTextByPositions({{0, {length}}}, false)"),
                    SplitAt::Last => format!("Splitter.SplitTextByPositions({{0, {length}}}, true)"),
                };
                split_step("split_length", &p, column, &splitter, *to)?
            }
            More::SplitPositions {
                column,
                positions,
                rows,
            } => {
                if !(1..=MAX_PARTS).contains(&positions.len()) {
                    return Err(format!("split_positions: 1 to {MAX_PARTS} positions"));
                }
                if positions.windows(2).any(|w| matches!(w, [a, b] if a >= b))
                    || positions.iter().any(|x| *x > MAX_ROWS)
                {
                    return Err(format!(
                        "split_positions: `positions` go up, each from 0 (the start of the text) to {MAX_ROWS}, \
                         such as 0, 6, 14"
                    ));
                }
                let at: Vec<String> = positions.iter().map(u64::to_string).collect();
                let splitter = format!("Splitter.SplitTextByPositions({{{}}})", at.join(", "));
                let to = if *rows {
                    SplitTo::Rows
                } else {
                    SplitTo::Columns(positions.len())
                };
                split_step("split_positions", &p, column, &splitter, to)?
            }
            More::SplitTransition {
                column,
                transition,
                to,
            } => {
                let splitter = format!(
                    "Splitter.SplitTextByCharacterTransition({})",
                    transition.arguments()
                );
                split_step("split_transition", &p, column, &splitter, *to)?
            }
            More::RemoveTopRows(n) => format!("Table.Skip({p},{})", rows_ok("remove_top_rows", *n)?),
            More::RemoveBottomRows(n) => {
                format!("Table.RemoveLastN({p},{})", rows_ok("remove_bottom_rows", *n)?)
            }
            More::KeepTopRows(n) => format!("Table.FirstN({p},{})", rows_ok("keep_top_rows", *n)?),
            More::KeepBottomRows(n) => format!("Table.LastN({p},{})", rows_ok("keep_bottom_rows", *n)?),
            More::KeepRange { first, count } => {
                let f = rows_ok("keep_range: `first`", *first)?;
                let c = rows_ok("keep_range: `count`", *count)?;
                format!("Table.Range({p},{},{c})", f.saturating_sub(1))
            }
            More::RemoveAlternateRows { first, remove, keep } => {
                let f = rows_ok("remove_alternate_rows: `first`", *first)?;
                let r = rows_ok("remove_alternate_rows: `remove`", *remove)?;
                if *keep > MAX_ROWS {
                    return Err(format!("remove_alternate_rows: `keep` 0 to {MAX_ROWS}"));
                }
                format!("Table.AlternateRows({p},{},{r},{keep})", f.saturating_sub(1))
            }
            More::RemoveBlankRows => format!(
                "Table.SelectRows({p}, each not List.IsEmpty(List.RemoveMatchingItems(Record.FieldValues(_), {{\"\", null}})))"
            ),
            More::RemoveErrors(c) | More::KeepErrors(c) => {
                columns_ok(self.kind(), c, true)?;
                let f = if matches!(self, More::RemoveErrors(_)) {
                    "Table.RemoveRowsWithErrors"
                } else {
                    "Table.SelectRowsWithErrors"
                };
                if c.is_empty() {
                    format!("{f}({p})")
                } else {
                    format!("{f}({p}, {})", texts(c))
                }
            }
            More::ReplaceErrors { columns, value } => {
                columns_ok("replace_errors", columns, false)?;
                let items: Vec<String> = columns
                    .iter()
                    .map(|c| format!("{{{}, {}}}", text(c), value.m()))
                    .collect();
                format!("Table.ReplaceErrorValues({p}, {{{}}})", items.join(", "))
            }
            More::FillDown(c) | More::FillUp(c) => {
                columns_ok(self.kind(), c, false)?;
                let f = if matches!(self, More::FillDown(_)) {
                    "Table.FillDown"
                } else {
                    "Table.FillUp"
                };
                format!("{f}({p},{})", texts(c))
            }
            More::ReverseRows => format!("Table.ReverseRows({p})"),
            More::Transpose => format!("Table.Transpose({p})"),
            More::DemoteHeaders => format!("Table.DemoteHeaders({p})"),
            More::ReorderColumns(c) => {
                columns_ok("reorder_columns", c, false)?;
                format!("Table.ReorderColumns({p},{})", texts(c))
            }
            More::DuplicateColumn { column, name } => {
                if column.is_empty() || name.trim().is_empty() {
                    return Err("duplicate_column: name the column and the copy".into());
                }
                format!("Table.DuplicateColumn({p}, {}, {})", text(column), text(name))
            }
            More::AddIndex { name, start, step } => {
                if name.trim().is_empty() {
                    return Err("add_index: name the new column".into());
                }
                format!(
                    "Table.AddIndexColumn({p}, {}, {start}, {step}, Int64.Type)",
                    text(name)
                )
            }
            More::MergeColumns {
                columns,
                delimiter,
                name,
                add,
            } => {
                columns_ok("merge_columns", columns, false)?;
                if columns.len() < 2 {
                    return Err("merge_columns: name at least two columns".into());
                }
                if name.trim().is_empty() {
                    return Err("merge_columns: name the merged column".into());
                }
                if *add {
                    let parts: Vec<String> = columns
                        .iter()
                        .map(|c| format!("Text.From({})", field(c)))
                        .collect();
                    format!(
                        "Table.AddColumn({p}, {}, each Text.Combine({{{}}}, {}), type text)",
                        text(name),
                        parts.join(", "),
                        text(delimiter)
                    )
                } else {
                    // the columns as text first: the combiner joins texts
                    let typed: Vec<String> = columns
                        .iter()
                        .map(|c| format!("{{{}, type text}}", text(c)))
                        .collect();
                    format!(
                        "Table.CombineColumns(Table.TransformColumnTypes({p}, {{{}}}),{},Combiner.CombineTextByDelimiter({}, QuoteStyle.None),{})",
                        typed.join(", "),
                        texts(columns),
                        text(delimiter),
                        text(name)
                    )
                }
            }
            More::ConditionalColumn {
                name,
                rules,
                otherwise,
            } => {
                if name.trim().is_empty() {
                    return Err("conditional_column: name the new column".into());
                }
                if rules.is_empty() || rules.len() > MAX_RULES {
                    return Err(format!("conditional_column: 1 to {MAX_RULES} rules"));
                }
                let mut body = String::new();
                for (i, r) in rules.iter().enumerate() {
                    if r.column.is_empty() {
                        return Err(format!("conditional_column: rules[{i}] names no column"));
                    }
                    if i > 0 {
                        body.push_str(" else ");
                    }
                    body.push_str(&format!(
                        "if {} then {}",
                        r.op.compared(&r.column, &r.value.m()),
                        r.output.m()
                    ));
                }
                format!(
                    "Table.AddColumn({p}, {}, each {body} else {})",
                    text(name),
                    otherwise.m()
                )
            }
            More::ColumnOp {
                op,
                columns,
                add,
                name,
            } => {
                columns_ok("column_op", columns, false)?;
                if *add {
                    let [c] = columns.as_slice() else {
                        return Err("column_op: a new column reads one column".into());
                    };
                    let n = name
                        .as_deref()
                        .map(str::trim)
                        .filter(|n| !n.is_empty())
                        .unwrap_or(op.column_name());
                    format!(
                        "Table.AddColumn({p}, {}, each {}, {})",
                        text(n),
                        op.apply(&field(c)),
                        op.ty()
                    )
                } else {
                    let f = op.function();
                    let items: Vec<String> = columns
                        .iter()
                        .map(|c| format!("{{{}, {f}, {}}}", text(c), op.ty()))
                        .collect();
                    format!("Table.TransformColumns({p},{{{}}})", items.join(", "))
                }
            }
            More::Statistics {
                stat,
                columns,
                add,
                name,
            } => {
                columns_ok("statistics", columns, false)?;
                if *add {
                    let n = match name.as_deref().map(str::trim) {
                        None => stat.names().1,
                        Some("") => return Err("statistics: the new column's name cannot be empty".into()),
                        Some(n) => n,
                    };
                    let values: Vec<String> = columns.iter().map(|c| field(c)).collect();
                    format!(
                        "Table.AddColumn({p}, {}, each {}, {})",
                        text(n),
                        stat.m(&format!("{{{}}}", values.join(", "))),
                        stat.ty()
                    )
                } else {
                    let [c] = columns.as_slice() else {
                        return Err("statistics: in place it reads one column (add: true for several)".into());
                    };
                    if name.is_some() {
                        return Err("statistics: `name` goes with add: true".into());
                    }
                    stat.m(&format!("{p}{}", field(c)))
                }
            }
            More::ColumnArithmetic {
                op,
                columns,
                name,
                skip_blanks,
            } => {
                columns_ok("column_arithmetic", columns, false)?;
                let x: Vec<String> = columns.iter().map(|c| field(c)).collect();
                let n = new_name(self.kind(), name.as_deref(), op.column_name())?;
                format!(
                    "Table.AddColumn({p}, {}, each {}, {})",
                    text(n),
                    op.m(&x, *skip_blanks)?,
                    op.ty()
                )
            }
            More::InvokeFunction {
                function,
                arguments,
                name,
            } => {
                if function.trim().is_empty() {
                    return Err("invoke_function: name the function query".into());
                }
                if arguments.len() > MAX_ARGUMENTS {
                    return Err(format!("invoke_function: at most {MAX_ARGUMENTS} arguments"));
                }
                let args = arguments
                    .iter()
                    .map(|a| match a {
                        Argument::Column(c) if c.is_empty() => {
                            Err("invoke_function: a column name cannot be empty".to_string())
                        }
                        Argument::Column(c) => Ok(field(c)),
                        Argument::Value(v) => Ok(v.m()),
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let n = new_name(self.kind(), name.as_deref(), function)?;
                format!(
                    "Table.AddColumn({p}, {}, each {}({}))",
                    text(n),
                    ident(function),
                    args.join(", ")
                )
            }
        })
    }
}
