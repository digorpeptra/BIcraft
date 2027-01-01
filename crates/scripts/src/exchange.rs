//! The files a script run exchanges with BIcraft's wrapper: tables as CSV text with a row of
//! column names, a row of column kinds, then the rows (`docs/formats/scripts.md`, *Exchange*).
//!
//! Role: convert table
//!
//! Every field is quoted. An empty field is null; a text value is written after a leading `s`,
//! so the empty text (`"s"`) differs from null. Kinds and values: `int` (decimal digits),
//! `float` (the shortest text that reads back as the same double; `NaN`, `Inf`, `-Inf`),
//! `text`, `logical` (`1`, `0`), `date` (`2024-01-31`), `datetime` (`2024-01-31T08:30:00.250`),
//! `datetimezone` (written in UTC, `…+00:00`; read with any offset or `Z`) and `time`
//! (`08:30:00.250`). Fractions of seconds are written in thousandths, or to 100 ns
//! (a `time`, whose digits Python counts, to the microsecond) when there are digits below, and read back to 100 ns.

use bicraft_data::connect::{
    ConnectError, ConnectErrorKind, RemoteColumn, RemoteRows, RemoteType, RemoteValue, ticks_below,
};
use bicraft_locale::calendar::{civil_from_days, days_from_civil};

const MS_PER_DAY: i64 = 86_400_000;

fn malformed(message: impl Into<String>) -> ConnectError {
    ConnectError::new(ConnectErrorKind::DataSource, message)
}

/// The kind a column of type `ty` is written as; `None`: it is not passed to a script.
pub fn kind_of(ty: RemoteType) -> Option<&'static str> {
    Some(match ty {
        RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => "int",
        RemoteType::Single | RemoteType::Double | RemoteType::Decimal => "float",
        RemoteType::Text => "text",
        RemoteType::Logical => "logical",
        RemoteType::Date => "date",
        RemoteType::DateTime => "datetime",
        RemoteType::DateTimeZone => "datetimezone",
        RemoteType::Time => "time",
        _ => return None,
    })
}

fn type_of(kind: &str) -> Option<RemoteType> {
    Some(match kind {
        "int" => RemoteType::Int64,
        "float" => RemoteType::Double,
        "text" => RemoteType::Text,
        "logical" => RemoteType::Logical,
        "date" => RemoteType::Date,
        "datetime" => RemoteType::DateTime,
        "datetimezone" => RemoteType::DateTimeZone,
        "time" => RemoteType::Time,
        _ => return None,
    })
}

/// Appends `field` quoted, and a separator unless it ends the record.
fn push_field(out: &mut String, field: &str, last: bool) {
    out.push('"');
    out.push_str(&field.replace('"', "\"\""));
    out.push('"');
    out.push(if last { '\n' } else { ',' });
}

/// CSV records (each a list of fields).
pub fn write_records(records: &[Vec<String>]) -> String {
    let mut out = String::new();
    for r in records {
        for (i, f) in r.iter().enumerate() {
            push_field(&mut out, f, i + 1 == r.len());
        }
        if r.is_empty() {
            out.push('\n');
        }
    }
    out
}

fn date_text(year: i64, month: i64, day: i64) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

fn time_text(millis: i64) -> String {
    let s = millis / 1000;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        s / 3600,
        s / 60 % 60,
        s % 60,
        millis % 1000
    )
}

/// The offset every moment with one is written with.
const UTC: &str = "+00:00";

fn cell(v: &RemoteValue) -> Result<String, ConnectError> {
    Ok(match v {
        RemoteValue::Null => String::new(),
        RemoteValue::Logical(b) => if *b { "1" } else { "0" }.to_string(),
        RemoteValue::Int(i) => i.to_string(),
        RemoteValue::Double(x) if x.is_nan() => "NaN".to_string(),
        RemoteValue::Double(x) if x.is_infinite() => if *x > 0.0 { "Inf" } else { "-Inf" }.to_string(),
        RemoteValue::Double(x) => format!("{x:?}"),
        RemoteValue::Decimal(d) => d.trim().to_string(),
        RemoteValue::Text(t) => format!("s{t}"),
        RemoteValue::Date { year, month, day } => {
            date_text(i64::from(*year), i64::from(*month), i64::from(*day))
        }
        RemoteValue::DateTime {
            year,
            month,
            day,
            millis,
        } => format!(
            "{}T{}",
            date_text(i64::from(*year), i64::from(*month), i64::from(*day)),
            time_text(i64::from(*millis))
        ),
        RemoteValue::DateTimeZone {
            year,
            month,
            day,
            millis,
            offset_minutes,
        } => {
            let local = days_from_civil(i64::from(*year), i64::from(*month), i64::from(*day))
                .checked_mul(MS_PER_DAY)
                .and_then(|d| d.checked_add(i64::from(*millis)))
                .ok_or_else(|| malformed("a date and time out of range"))?;
            let utc = local - i64::from(*offset_minutes) * 60_000;
            let (y, m, d) = civil_from_days(utc.div_euclid(MS_PER_DAY));
            format!(
                "{}T{}{UTC}",
                date_text(y, m, d),
                time_text(utc.rem_euclid(MS_PER_DAY))
            )
        }
        RemoteValue::Time { millis } => time_text(i64::from(*millis)),
        // the digits after the millisecond's; Python's time of day holds six in all
        RemoteValue::Ticks { date, .. } => {
            let (whole, below) = v.coarse().unwrap_or((RemoteValue::Null, 0));
            let text = cell(&whole)?;
            let (text, offset) = text.strip_suffix(UTC).map_or((text.as_str(), ""), |t| (t, UTC));
            match date {
                Some(_) => format!("{text}{below:04}{offset}"),
                None => format!("{text}{:03}", below / 10),
            }
        }
        other => return Err(malformed(format!("a value a script cannot take: {other:?}"))),
    })
}

/// A table as the CSV text the wrapper reads.
pub fn write_table(t: &RemoteRows) -> Result<String, ConnectError> {
    if t.columns.is_empty() {
        return Err(malformed("a table without columns cannot be passed to a script"));
    }
    let mut kinds = Vec::with_capacity(t.columns.len());
    for c in &t.columns {
        let kind = kind_of(c.ty)
            .ok_or_else(|| malformed(format!("the column `{}` has a type a script cannot take", c.name)))?;
        kinds.push(kind.to_string());
    }
    let mut out = write_records(&[t.columns.iter().map(|c| c.name.clone()).collect(), kinds]);
    for row in &t.rows {
        for (i, v) in row.iter().enumerate() {
            push_field(&mut out, &cell(v)?, i + 1 == row.len());
        }
    }
    Ok(out)
}

/// The records of CSV `text` (`"` quotes, `""` a quote inside quotes; LF or CRLF ends a record).
/// An empty line is a record without fields. At most `max_records` records.
pub fn read_records(text: &str, max_records: usize) -> Result<Vec<Vec<String>>, ConnectError> {
    let mut records = Vec::new();
    let mut record: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' => {
                quoted = true;
                started = true;
            }
            ',' => {
                record.push(std::mem::take(&mut field));
                started = true;
            }
            '\r' if chars.peek() == Some(&'\n') => {}
            '\n' => {
                if started || !field.is_empty() {
                    record.push(std::mem::take(&mut field));
                }
                if records.len() >= max_records {
                    return Err(ConnectError::new(
                        ConnectErrorKind::Limit,
                        format!("a data frame of the script has more than {max_records} rows"),
                    ));
                }
                records.push(std::mem::take(&mut record));
                started = false;
            }
            c => {
                field.push(c);
                started = true;
            }
        }
    }
    if quoted {
        return Err(malformed("a quoted field is not closed"));
    }
    if started || !field.is_empty() {
        record.push(field);
        if records.len() >= max_records {
            return Err(ConnectError::new(
                ConnectErrorKind::Limit,
                format!("a data frame of the script has more than {max_records} rows"),
            ));
        }
        records.push(record);
    }
    Ok(records)
}

fn number<T: std::str::FromStr>(s: &str) -> Option<T> {
    s.parse().ok()
}

/// `YYYY-MM-DD` → (year, month, day), checked.
fn date(s: &str) -> Option<(i32, u8, u8)> {
    let mut p = s.splitn(3, '-');
    let (y, m, d) = (p.next()?, p.next()?, p.next()?);
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let (y, m, d): (i32, u8, u8) = (number(y)?, number(m)?, number(d)?);
    let back = civil_from_days(days_from_civil(i64::from(y), i64::from(m), i64::from(d)));
    (back == (i64::from(y), i64::from(m), i64::from(d)) && y >= 1).then_some((y, m, d))
}

/// `HH:MM:SS[.fraction]` → milliseconds (the fraction cut to milliseconds).
fn time(s: &str) -> Option<u32> {
    let (hms, fraction) = s.split_once('.').unwrap_or((s, ""));
    let mut p = hms.splitn(3, ':');
    let (h, m, sec): (u32, u32, u32) = (number(p.next()?)?, number(p.next()?)?, number(p.next()?)?);
    if h > 23 || m > 59 || sec > 59 || !fraction.bytes().all(|b| b.is_ascii_digit()) || fraction.len() > 9 {
        return None;
    }
    let ms = format!("{fraction:0<3}");
    let ms: u32 = number(ms.get(..3)?)?;
    Some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

/// `…[Z|±HH:MM[:SS]]` → the text before the offset and the offset in minutes.
fn split_offset(s: &str) -> Option<(&str, i16)> {
    if let Some(rest) = s.strip_suffix('Z') {
        return Some((rest, 0));
    }
    let at = s.rfind(['+', '-'])?;
    let (rest, off) = s.split_at(at);
    let sign: i16 = if off.starts_with('-') { -1 } else { 1 };
    let mut p = off.get(1..)?.split(':');
    let (h, m): (i16, i16) = (number(p.next()?)?, number(p.next()?)?);
    if p.next()
        .is_some_and(|sec| !sec.trim_start_matches('0').is_empty())
        || h > 14
        || m > 59
    {
        return None;
    }
    Some((rest, sign * (h * 60 + m)))
}

/// One field of a column of kind `kind`; `None`: it is not such a value.
fn value(kind: &str, s: &str) -> Option<RemoteValue> {
    if s.is_empty() {
        return Some(RemoteValue::Null);
    }
    Some(match kind {
        "text" => RemoteValue::Text(s.strip_prefix('s')?.to_string()),
        "int" => RemoteValue::Int(number(s)?),
        "float" => match number::<f64>(s)? {
            x if x.is_nan() => RemoteValue::Null,
            x => RemoteValue::Double(x),
        },
        "logical" => RemoteValue::Logical(match s {
            "1" => true,
            "0" => false,
            _ => return None,
        }),
        "date" => {
            let (year, month, day) = date(s)?;
            RemoteValue::Date { year, month, day }
        }
        "datetime" => {
            let (d, t) = s.split_once(['T', ' '])?;
            let (year, month, day) = date(d)?;
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis: time(t)?,
            }
            .finer(ticks_below(t))
        }
        "datetimezone" => {
            let (s, offset_minutes) = split_offset(s)?;
            let (d, t) = s.split_once(['T', ' '])?;
            let (year, month, day) = date(d)?;
            RemoteValue::DateTimeZone {
                year,
                month,
                day,
                millis: time(t)?,
                offset_minutes,
            }
            .finer(ticks_below(t))
        }
        "time" => RemoteValue::Time { millis: time(s)? }.finer(ticks_below(s)),
        _ => return None,
    })
}

/// A data frame the wrapper wrote: at most `max_rows` rows.
pub fn read_table(text: &str, max_rows: usize) -> Result<RemoteRows, ConnectError> {
    let records = read_records(text, max_rows.saturating_add(2))?;
    let mut records = records.into_iter();
    let names = records.next().unwrap_or_default();
    let kinds = records.next().unwrap_or_default();
    let width = kinds.len();
    if names.len() != width && !(width == 1 && names.is_empty()) {
        return Err(malformed(
            "the names and kinds of a data frame's columns differ in number",
        ));
    }
    let mut columns = Vec::with_capacity(width);
    for (i, kind) in kinds.iter().enumerate() {
        let ty = type_of(kind).ok_or_else(|| malformed(format!("unknown column kind `{kind}`")))?;
        columns.push(RemoteColumn {
            name: names.get(i).cloned().unwrap_or_default(),
            ty,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        });
    }
    let mut rows = Vec::new();
    for (n, mut r) in records.enumerate() {
        if r.is_empty() && width == 1 {
            r.push(String::new());
        }
        if r.len() != width {
            return Err(malformed(format!(
                "row {} of a data frame has {} fields, not {width}",
                n + 1,
                r.len()
            )));
        }
        let mut row = Vec::with_capacity(width);
        for (f, kind) in r.iter().zip(&kinds) {
            row.push(
                value(kind, f)
                    .ok_or_else(|| malformed(format!("row {}: `{f}` is not a {kind} value", n + 1)))?,
            );
        }
        rows.push(row);
    }
    Ok(RemoteRows { columns, rows })
}

/// A value converted to another column type; `None`: it does not fit.
type Convert = fn(&RemoteValue) -> Option<RemoteValue>;

/// A double that is a whole number exactly as a double (below 2^53) as a whole number.
fn to_int(v: &RemoteValue) -> Option<RemoteValue> {
    match v {
        RemoteValue::Null => Some(RemoteValue::Null),
        RemoteValue::Double(x) if x.fract() == 0.0 && x.abs() < 9.007_199_254_740_992e15 => {
            Some(RemoteValue::Int(*x as i64))
        }
        _ => None,
    }
}

/// A date-time at midnight as a date.
fn to_date(v: &RemoteValue) -> Option<RemoteValue> {
    match v {
        RemoteValue::Null => Some(RemoteValue::Null),
        RemoteValue::DateTime {
            year,
            month,
            day,
            millis: 0,
        } => Some(RemoteValue::Date {
            year: *year,
            month: *month,
            day: *day,
        }),
        _ => None,
    }
}

/// Gives back their input type to the columns the script returns under the name of an input
/// column when every value fits it: whole numbers that came back as doubles (pandas turns a
/// whole-number column with a missing value into doubles) and dates that came back as
/// date-times at midnight (data frames hold dates as date-times).
pub fn restore_types(frames: &mut [(String, RemoteRows)], inputs: &[(String, RemoteRows)]) {
    let input_type = |name: &str| {
        inputs
            .iter()
            .flat_map(|(_, t)| &t.columns)
            .find(|c| c.name == name)
            .map(|c| c.ty)
    };
    for (_, t) in frames.iter_mut() {
        for (i, c) in t.columns.iter_mut().enumerate() {
            let was = input_type(&c.name);
            let (convert, ty): (Convert, RemoteType) = match (c.ty, was) {
                (
                    RemoteType::Double,
                    Some(RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64),
                ) => (to_int, RemoteType::Int64),
                (RemoteType::DateTime, Some(RemoteType::Date)) => (to_date, RemoteType::Date),
                _ => continue,
            };
            let converted: Option<Vec<RemoteValue>> =
                t.rows.iter().map(|r| r.get(i).and_then(convert)).collect();
            if let Some(values) = converted {
                for (r, v) in t.rows.iter_mut().zip(values) {
                    if let Some(slot) = r.get_mut(i) {
                        *slot = v;
                    }
                }
                c.ty = ty;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, ty: RemoteType) -> RemoteColumn {
        RemoteColumn {
            name: name.into(),
            ty,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        }
    }

    /// Every kind reads back as it was written, nulls and the empty text apart, quotes, commas
    /// and line breaks inside text included.
    #[test]
    fn tables_round_trip() {
        let t = RemoteRows {
            columns: vec![
                column("n", RemoteType::Int64),
                column("x", RemoteType::Double),
                column("t, \"quoted\"", RemoteType::Text),
                column("b", RemoteType::Logical),
                column("d", RemoteType::Date),
                column("dt", RemoteType::DateTime),
                column("tm", RemoteType::Time),
            ],
            rows: vec![
                vec![
                    RemoteValue::Int(-9_007_199_254_740_993),
                    RemoteValue::Double(0.1),
                    RemoteValue::Text("a,\"b\"\r\nc".into()),
                    RemoteValue::Logical(true),
                    RemoteValue::Date {
                        year: 1,
                        month: 1,
                        day: 1,
                    },
                    RemoteValue::DateTime {
                        year: 2024,
                        month: 2,
                        day: 29,
                        millis: 86_399_999,
                    },
                    RemoteValue::Time { millis: 1 },
                ],
                vec![
                    RemoteValue::Int(1),
                    RemoteValue::Double(0.5),
                    RemoteValue::Null,
                    RemoteValue::Null,
                    RemoteValue::Null,
                    RemoteValue::DateTime {
                        year: 2024,
                        month: 2,
                        day: 29,
                        millis: 7,
                    }
                    .finer(1234),
                    RemoteValue::Time { millis: 1 }.finer(1230),
                ],
                vec![
                    RemoteValue::Null,
                    RemoteValue::Double(-1e300),
                    RemoteValue::Text(String::new()),
                    RemoteValue::Null,
                    RemoteValue::Null,
                    RemoteValue::Null,
                    RemoteValue::Null,
                ],
                vec![
                    RemoteValue::Int(0),
                    RemoteValue::Double(f64::INFINITY),
                    RemoteValue::Null,
                    RemoteValue::Logical(false),
                    RemoteValue::Date {
                        year: 9999,
                        month: 12,
                        day: 31,
                    },
                    RemoteValue::Null,
                    RemoteValue::Null,
                ],
            ],
        };
        let text = write_table(&t).unwrap();
        assert_eq!(read_table(&text, 10).unwrap(), t);
    }

    /// A date and time with an offset is written as the same instant in UTC and read back with
    /// the offset it is written with.
    #[test]
    fn offsets_keep_the_instant() {
        let at = |offset_minutes, day, millis| RemoteValue::DateTimeZone {
            year: 2024,
            month: 1,
            day,
            millis,
            offset_minutes,
        };
        let t = RemoteRows {
            columns: vec![column("z", RemoteType::DateTimeZone)],
            rows: vec![vec![at(120, 1, 3_600_000)]],
        };
        let text = write_table(&t).unwrap();
        assert!(text.contains("2023-12-31T23:00:00.000+00:00"), "{text}");
        let back = read_table(&text, 10).unwrap();
        let utc = RemoteValue::DateTimeZone {
            year: 2023,
            month: 12,
            day: 31,
            millis: 82_800_000,
            offset_minutes: 0,
        };
        assert_eq!(back.rows, vec![vec![utc]]);
        let v = value("datetimezone", "2024-01-01T01:00:00.5-05:30");
        assert_eq!(v, Some(at(-330, 1, 3_600_500)));
        let fine = cell(&at(-330, 1, 3_600_500).finer(1234)).unwrap();
        assert_eq!(fine, "2024-01-01T06:30:00.5001234+00:00");
    }

    /// What the wrappers write and BIcraft reads: other spellings, and malformed fields refused.
    #[test]
    fn wrapper_output_reads() {
        let text = "\"a\",\"b\",\"c\"\n\"float\",\"datetime\",\"text\"\n\"inf\",\"2024-01-02T03:04:05.678901\",\"\"\n\"nan\",\"2024-01-02 03:04:05\",\"sx\"\n";
        let t = read_table(text, 10).unwrap();
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.rows[0][0], RemoteValue::Double(f64::INFINITY));
        assert_eq!(t.rows[1][0], RemoteValue::Null);
        assert!(matches!(
            t.rows[0][1].coarse(),
            Some((
                RemoteValue::DateTime {
                    millis: 11_045_678,
                    ..
                },
                9010
            ))
        ));
        assert_eq!(t.rows[0][2], RemoteValue::Null);
        assert_eq!(t.rows[1][2], RemoteValue::Text("x".into()));
        for bad in [
            "\"a\"\n\"text\"\n\"x\"\n",
            "\"a\"\n\"date\"\n\"2023-02-29\"\n",
            "\"a\"\n\"time\"\n\"24:00:00\"\n",
        ] {
            assert!(read_table(bad, 10).is_err(), "{bad}");
        }
        let err = read_table("\"a\"\n\"int\"\n\"1\"\n\"2\"\n", 1).unwrap_err();
        assert_eq!(err.kind, ConnectErrorKind::Limit);
    }

    /// A one-column frame's null rows are empty lines; an empty file is a frame without columns.
    #[test]
    fn empty_lines_and_files() {
        let t = read_table("\"a\"\n\"int\"\n\n\"2\"\n", 10).unwrap();
        assert_eq!(t.rows, vec![vec![RemoteValue::Null], vec![RemoteValue::Int(2)]]);
        let t = read_table("", 10).unwrap();
        assert!(t.columns.is_empty() && t.rows.is_empty());
    }

    /// Whole numbers and dates the script turned into doubles and date-times get their type back,
    /// unless a value no longer fits it.
    #[test]
    fn input_types_come_back() {
        let input = RemoteRows {
            columns: vec![column("n", RemoteType::Int64), column("d", RemoteType::Date)],
            rows: Vec::new(),
        };
        let frame = |n: f64, millis: u32| RemoteRows {
            columns: vec![column("n", RemoteType::Double), column("d", RemoteType::DateTime)],
            rows: vec![
                vec![
                    RemoteValue::Double(n),
                    RemoteValue::DateTime {
                        year: 2024,
                        month: 1,
                        day: 1,
                        millis,
                    },
                ],
                vec![RemoteValue::Null, RemoteValue::Null],
            ],
        };
        let mut frames = vec![("a".to_string(), frame(2.0, 0)), ("b".to_string(), frame(2.5, 1))];
        restore_types(&mut frames, &[("dataset".into(), input)]);
        let a = &frames[0].1;
        assert_eq!(
            (a.columns[0].ty, a.columns[1].ty),
            (RemoteType::Int64, RemoteType::Date)
        );
        assert_eq!(a.rows[0][0], RemoteValue::Int(2));
        let b = &frames[1].1;
        assert_eq!(
            (b.columns[0].ty, b.columns[1].ty),
            (RemoteType::Double, RemoteType::DateTime)
        );
    }
}
