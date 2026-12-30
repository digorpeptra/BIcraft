//! What a drawn model offers to the composer of questions ([`super::compose`]): its first facts and the tables that
//! filter them, each column with some of its values as DAX and as SQL write them.
//!
//! What it says of keys and literals, the SQL of the drawn forms ([`super::sql`]) reads too. The engine's comparison
//! with the general evaluator (`preview_eval_unseen_tests.rs`) reads this file by its path, as it does its neighbours.
//!
//! Role: read model (test)

use serde_json::Value;

use super::asks::{Field, Reach};
use super::compose::{Around, Calendar, Col, Ground, Hop, Number, Sample, Ty};
use super::forms;
use super::models::{Codes, Column, Model, Style, Table, Use, Words};

/// A column: its table and its place there.
pub type At = (usize, usize);

/// A column in the SQL of every engine.
pub fn name((t, c): At) -> String {
    format!("c{t}_{c}")
}

/// Whether every key of `from` is one of `to`'s: the inner join keeps every row.
pub fn whole(m: &Model, from: At, to: At) -> Result<bool, String> {
    let (key, rows) = (column(m, from)?, table(m, to.0)?.rows);
    let known = match key.codes {
        Codes::With(_) | Codes::Run | Codes::Row => false,
        // the day of a moment: the last one may fall past the calendar
        Codes::Over(of, n) => {
            let moments = column(m, (from.0, of))?.card;
            moments.saturating_sub(1) / n.max(1) < rows
        }
        _ => key.card <= rows,
    };
    Ok(known && key.blanks == 0)
}

/// A value as SQL writes it.
pub fn literal(c: &Column, code: u64) -> String {
    let mut cell = String::new();
    c.words.write(code, &mut cell);
    match &c.words {
        Words::Day { .. } | Words::Monday(_) => format!("DATE '{cell}'"),
        Words::Moment { .. } => format!("TIMESTAMP '{}'", cell.replace('T', " ")),
        Words::Text {
            style: Style::Twins, ..
        } => quoted(&cell.to_ascii_lowercase()),
        Words::Flag => cell.to_uppercase(),
        // (compared as the exact number it is)
        Words::Money { .. } => format!("CAST({cell} AS DECIMAL(18, 4))"),
        // (as a floating-point number, not an exact decimal of many digits)
        Words::Real { .. } => format!("{:e}", cell.parse::<f64>().unwrap_or(0.0)),
        w if w.is_text() => quoted(&cell),
        _ => cell,
    }
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn number(c: &Column) -> bool {
    matches!(c.words.m_type(), "Int64.Type" | "Currency.Type" | "type number")
}

/// The number of a code, to know on which side of zero it lies; past zero for what is no number.
pub fn low(c: &Column, code: u64) -> f64 {
    let mut cell = String::new();
    c.words.write(code, &mut cell);
    if number(c) {
        cell.parse().unwrap_or(1.0)
    } else {
        1.0
    }
}

fn table(m: &Model, t: usize) -> Result<&Table, String> {
    m.tables.get(t).ok_or_else(|| format!("no table {t}"))
}

fn column(m: &Model, (t, c): At) -> Result<&Column, String> {
    table(m, t)?
        .columns
        .get(c)
        .ok_or_else(|| format!("no column {c}"))
}

/// The column a view names.
fn place_of(m: &Model, named: &str) -> Result<At, String> {
    for (t, table) in m.tables.iter().enumerate() {
        if let Some(c) = table.columns.iter().position(|c| table.field_name(c) == named) {
            return Ok((t, c));
        }
    }
    Err(format!("no column {named}"))
}

/// What the first facts of a drawn model offer. The tables behind a relationship of many to many are left out: a
/// fact would count in several groups, and a total would be no sum of them.
pub fn ground(m: &Model) -> Result<Ground, String> {
    let view = m.views.first().ok_or("no facts")?;
    let numbers: Vec<At> = view
        .nums
        .iter()
        .map(|n| place_of(m, &n.column))
        .collect::<Result<_, _>>()?;
    let first = numbers.first().copied().ok_or("facts without a number")?;
    let fact = first.0;
    let around = |t: usize, hop: Option<Hop>| {
        let dax = view_name(m, t);
        Around {
            dax,
            sql: format!("t{t}"),
            hop,
        }
    };
    let mut places = vec![fact];
    let mut g = Ground {
        rows: table(m, fact)?.rows,
        tables: vec![around(fact, None)],
        ..Ground::default()
    };
    let mut at = 0;
    while let Some(&t) = places.get(at) {
        for l in m.links.iter().filter(|l| l.from.0 == t && l.active && !l.many) {
            if !places.contains(&l.to.0) {
                places.push(l.to.0);
                let hop = Hop {
                    parent: at,
                    from: name(l.from),
                    to: name(l.to),
                    whole: whole(m, l.from, l.to)?,
                };
                g.tables.push(around(l.to.0, Some(hop)));
            }
        }
        at += 1;
    }
    let mut known: Vec<At> = Vec::new();
    for (i, t) in places.iter().enumerate() {
        for (c, column) in table(m, *t)?.columns.iter().enumerate() {
            let here = g.columns.len();
            let calendar = Some(*t) == m.calendar;
            let time = matches!(column.words, Words::Day { .. } | Words::Moment { .. });
            // (a table of two hundred columns is loaded for its questions: a dozen of its numbers say as much)
            let number = numbers.iter().position(|n| *n == (*t, c)).is_some_and(|n| n < 12);
            match (column.usage, i == 0) {
                (Use::Group, _) => g.by.push(here),
                (Use::Key | Use::Id, true) => g.ids.push(here),
                (Use::Number, true) if !number => continue,
                (Use::Number, true) => {}
                (Use::Number, false) => g.prices.push(here),
                (Use::Day, _) if calendar || i == 0 => {}
                _ => continue,
            }
            if time {
                g.times.push(here);
            }
            known.push((*t, c));
            g.columns.push(offered(m, (*t, c), i)?);
        }
    }
    let place = |at: At| {
        known
            .iter()
            .position(|k| *k == at)
            .ok_or("a column that is not offered")
    };
    for (n, at) in view.nums.iter().zip(&numbers).take(12) {
        let mark = m.marks.iter().find(|k| k.0 == at.0 && n.measure.is_some());
        g.nums.push(Number {
            column: place(*at)?,
            measure: n.measure.clone(),
            mark: mark.map(|k| name(*k)),
        });
    }
    if let Some(d) = &view.days {
        g.calendar = Some(Calendar {
            date: place(place_of(m, &d.date.name)?)?,
            year: place(place_of(m, &d.year.name)?)?,
            month: place(place_of(m, &d.month.name)?)?,
        });
    }
    Ok(g)
}

/// `piece` where one of the samples holds it, else the last two letters of the one in the middle: a filter by a
/// piece no text has says nothing.
fn held(piece: String, samples: &[Sample]) -> String {
    let texts = || samples.iter().map(|s| s.sql.trim_matches('\''));
    if texts().any(|t| t.contains(&piece)) || samples.len() >= 9 {
        return piece;
    }
    let letters: Vec<char> = texts().nth(samples.len() / 2).unwrap_or("").chars().collect();
    let end: String = letters.iter().skip(letters.len().saturating_sub(2)).collect();
    if !end.is_empty() && end.chars().all(char::is_alphanumeric) {
        end
    } else {
        piece
    }
}

/// What a real set offers, as `real.py ground` wrote it.
pub fn read(v: &Value) -> Result<Ground, String> {
    let text = |v: &Value, k: &str| {
        let text = v[k].as_str().map(str::to_string);
        text.ok_or_else(|| format!("no `{k}` in {v}"))
    };
    let place = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok());
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut g = Ground {
        rows: v["rows"].as_u64().ok_or("no rows")?,
        ..Ground::default()
    };
    for t in list(&v["tables"]) {
        let hop = match &t["hop"] {
            Value::Null => None,
            h => Some(Hop {
                parent: place(&h["parent"]).ok_or("a table without its parent")?,
                from: text(h, "from")?,
                to: text(h, "to")?,
                whole: h["whole"] == true,
            }),
        };
        g.tables.push(Around {
            dax: text(&t, "dax")?,
            sql: text(&t, "sql")?,
            hop,
        });
    }
    for c in list(&v["columns"]) {
        let here = g.columns.len();
        let ty = type_of(&text(&c, "type")?);
        let mut samples = Vec::new();
        for s in list(&c["samples"]) {
            samples.push(Sample {
                dax: s[0].as_str().ok_or("a value without its DAX")?.into(),
                sql: s[1].as_str().ok_or("a value without its SQL")?.into(),
                value: s[2].as_f64().ok_or("a value without its number")?,
            });
        }
        let distinct = c["distinct"].as_u64().unwrap_or(1);
        let field = Field {
            samples: samples.iter().map(|s| s.dax.clone()).collect(),
            ..Field::default()
        };
        for role in list(&c["roles"]) {
            match role.as_str() {
                Some("by") => g.by.push(here),
                Some("id") => g.ids.push(here),
                Some("time") => g.times.push(here),
                Some("num") => g.nums.push(Number {
                    column: here,
                    measure: None,
                    mark: None,
                }),
                _ => return Err(format!("an unknown role: {role}")),
            }
        }
        g.columns.push(Col {
            dax: text(&c, "dax")?,
            sql: text(&c, "sql")?,
            table: place(&c["table"]).ok_or("a column without its table")?,
            ty,
            distinct,
            blank: c["blank"] == true,
            ordered: ty != Ty::Text,
            samples,
            piece: c["piece"].as_str().map(str::to_string),
            cuts: if ty == Ty::Text && distinct > 8 {
                forms::cuts(&field)
            } else {
                Vec::new()
            },
            low: c["low"].as_f64().unwrap_or(0.0),
            high: c["high"].as_f64().unwrap_or(0.0),
            decimals: 0,
            fractions: c["fractions"] == true,
        });
    }
    if let [date, year, month] = list(&v["calendar"]).as_slice() {
        let at = |v: &Value| place(v).ok_or("a calendar without its columns");
        g.calendar = Some(Calendar {
            date: at(date)?,
            year: at(year)?,
            month: at(month)?,
        });
    }
    Ok(g)
}

fn type_of(m_type: &str) -> Ty {
    match m_type {
        "Int64.Type" => Ty::Whole,
        "Currency.Type" => Ty::Fixed,
        "type number" => Ty::Real,
        "type date" => Ty::Day,
        "type datetime" => Ty::Moment,
        "type logical" => Ty::Flag,
        _ => Ty::Text,
    }
}

/// A table's name as DAX writes it.
fn view_name(m: &Model, t: usize) -> String {
    let name = m.tables.get(t).map_or("", |t| t.name.as_str());
    format!("'{}'", name.replace('\'', "''"))
}

/// A column as the composer reads it, of the table at `table` of the ground.
fn offered(m: &Model, at: At, around: usize) -> Result<Col, String> {
    let (t, c) = (table(m, at.0)?, column(m, at)?);
    let ty = type_of(c.words.m_type());
    let field = m.field(at.0, at.1, Reach::Near).ok_or("no such column")?;
    let mut samples: Vec<Sample> = Vec::new();
    for (code, dax) in Model::samples(t, c) {
        let sql = literal(c, code);
        // (a moment to filter by is the beginning of a day: its parts of a day would be no exact number)
        let (dax, sql) = match (ty, dax.split_once(" + TIME"), sql.split_once(' ')) {
            (Ty::Moment, Some((day, _)), Some((_, at))) => {
                let date = at.split(' ').next().unwrap_or("").trim_matches('\'');
                (day.to_string(), format!("TIMESTAMP '{date} 00:00:00'"))
            }
            _ => (dax, sql),
        };
        let new = Sample {
            dax,
            sql,
            value: low(c, code),
        };
        if !samples.iter().any(|s| s.dax == new.dax) {
            samples.push(new);
        }
    }
    let last = Model::codes_of(t, c).saturating_sub(1);
    let (mut least, mut most) = (low(c, 0).min(low(c, last)), low(c, 0).max(low(c, last)));
    if let Some(odd) = c.odd.and_then(|(_, t)| t.parse::<f64>().ok()) {
        (least, most) = (least.min(odd), most.max(odd));
    }
    let decimals = match c.words {
        Words::Money { first, step } => match (first % 10, step % 10) {
            (0, 0) if first % 100 == 0 && step % 100 == 0 => 2,
            (0, 0) => 3,
            _ => 4,
        },
        _ => 0,
    };
    let text = ty == Ty::Text;
    let piece = field.piece.clone().filter(|_| text).map(|p| held(p, &samples));
    Ok(Col {
        dax: field.name.clone(),
        sql: name(at),
        table: around,
        ty,
        distinct: field.distinct,
        // (a member above the depth of an ancestor has none)
        blank: c.blanks > 0 || c.blanks_by.is_some() || matches!(c.words, Words::Ancestor { .. }),
        ordered: field.ordered && ty.number() || matches!(ty, Ty::Day | Ty::Moment),
        samples,
        piece,
        cuts: if text && field.distinct > 8 && !matches!(c.codes, Codes::Run) {
            forms::cuts(&field)
        } else {
            Vec::new()
        },
        low: least,
        high: most,
        decimals,
        fractions: false,
    })
}
