//! A table read by row groups, each decoded by itself into typed columns, so that several threads
//! may read one table: whole numbers, doubles, dates and decimals as one machine number per row, a
//! text column as its distinct strings and one code per row, any other as its values
//! (docs/formats/duckdb.md, *Serialization*). The rows a `.wal` added come after the file's.
//!
//! Role: parse duckdb table column

use crate::block::Image;
use crate::catalog::TableInfo;
use crate::table::{ColumnSource, Decode, Group, Plan, Rows};
use crate::value::{Phys, Type, Value};
use crate::{Result, corrupt};

/// The rows a `.wal` added are read this many at a time, as many as DuckDB's own row groups hold.
const ADDED: usize = 122_880;

/// One column of a row group, the deleted rows left out.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub data: ColumnValues,
    /// Which rows hold a value, one flag per row; empty when all do. [`ColumnValues::Values`] and
    /// [`ColumnValues::Text`] hold their NULLs themselves.
    pub valid: Vec<bool>,
}

/// A column's values, one per row (a NULL row's number means nothing).
#[derive(Debug, Clone, PartialEq)]
pub enum ColumnValues {
    /// TINYINT to BIGINT, UTINYINT to UINTEGER.
    Int(Vec<i64>),
    /// DOUBLE and FLOAT.
    Double(Vec<f64>),
    /// Days since 1970-01-01, DuckDB's infinities included.
    Date(Vec<i32>),
    /// DECIMAL of at most 18 digits: `value / 10^scale`.
    Decimal { values: Vec<i64>, scale: u8 },
    /// VARCHAR: strings (some may be equal), and each row's, `None` for a NULL.
    Text {
        entries: Vec<String>,
        codes: Vec<Option<u32>>,
    },
    /// Any other type.
    Values(Vec<Value>),
}

/// A table's row groups, not decoded.
pub struct Groups<'a> {
    img: &'a Image,
    plan: Plan,
    groups: Vec<Group>,
}

impl<'a> Groups<'a> {
    pub(crate) fn open(img: &'a Image, table: &TableInfo, columns: &[usize]) -> Result<Groups<'a>> {
        let mut rows = Rows::open(img, table, columns)?;
        let mut groups = Vec::new();
        while let Some(g) = rows.next_pointer()? {
            groups.push(g);
        }
        Ok(Groups {
            img,
            plan: rows.into_plan(),
            groups,
        })
    }

    /// How many there are, the rows a `.wal` added included.
    pub fn len(&self) -> usize {
        self.groups
            .len()
            .saturating_add(self.plan.changes.appended.len().div_ceil(ADDED))
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The requested columns of group `i`, all of as many rows.
    pub fn read(&self, i: usize) -> Result<Vec<Column>> {
        let Some(g) = self.groups.get(i) else {
            let from = i.saturating_sub(self.groups.len()).saturating_mul(ADDED);
            let rows = (from..from.saturating_add(ADDED))
                .map_while(|i| self.plan.added(i))
                .flatten();
            return Ok(self.turned(rows));
        };
        if self.plan.changed(g) {
            return Ok(self.turned(self.plan.rows(self.img, g, 1)?.into_iter()));
        }
        let decode = Decode { img: self.img };
        let mut columns = self
            .plan
            .sources(g)
            .map(|s| typed(decode, &s?, g.rows))
            .collect::<Result<Vec<_>>>()?;
        let gone = self.plan.gone(self.img, g)?;
        if !gone.is_empty() {
            for c in &mut columns {
                c.keep(&gone);
            }
        }
        Ok(columns)
    }

    /// Rows turned into columns of values.
    fn turned(&self, rows: impl Iterator<Item = Vec<Value>>) -> Vec<Column> {
        let mut columns: Vec<Vec<Value>> = (0..self.plan.width()).map(|_| Vec::new()).collect();
        for row in rows {
            for (c, v) in columns.iter_mut().zip(row) {
                c.push(v);
            }
        }
        columns.into_iter().map(Column::of).collect()
    }
}

/// `rows` without those flagged in `gone`.
fn kept<T>(rows: &mut Vec<T>, gone: &[bool]) {
    let mut flags = gone.iter();
    rows.retain(|_| !flags.next().copied().unwrap_or(false));
}

impl Column {
    fn of(values: Vec<Value>) -> Column {
        Column {
            data: ColumnValues::Values(values),
            valid: Vec::new(),
        }
    }

    /// The value of each row.
    pub fn into_values(self) -> Vec<Value> {
        let valid = self.valid;
        let values: Vec<Value> = match self.data {
            ColumnValues::Int(v) => v.into_iter().map(Value::Int).collect(),
            ColumnValues::Double(v) => v.into_iter().map(Value::Double).collect(),
            ColumnValues::Date(v) => v.into_iter().map(Value::Date).collect(),
            ColumnValues::Decimal { values, scale } => {
                let of = |v: i64| Value::Decimal {
                    value: i128::from(v),
                    scale,
                };
                values.into_iter().map(of).collect()
            }
            ColumnValues::Text { entries, codes } => {
                let of = |code: Option<u32>| entries.get(code? as usize).cloned();
                let text = |code| of(code).map_or(Value::Null, Value::Text);
                codes.into_iter().map(text).collect()
            }
            ColumnValues::Values(v) => v,
        };
        let mut holds = valid.into_iter().chain(std::iter::repeat(true));
        let held = |v| {
            if holds.next() == Some(false) {
                Value::Null
            } else {
                v
            }
        };
        values.into_iter().map(held).collect()
    }

    pub fn len(&self) -> usize {
        match &self.data {
            ColumnValues::Int(v) | ColumnValues::Decimal { values: v, .. } => v.len(),
            ColumnValues::Double(v) => v.len(),
            ColumnValues::Date(v) => v.len(),
            ColumnValues::Text { codes, .. } => codes.len(),
            ColumnValues::Values(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn keep(&mut self, gone: &[bool]) {
        kept(&mut self.valid, gone);
        match &mut self.data {
            ColumnValues::Int(v) | ColumnValues::Decimal { values: v, .. } => kept(v, gone),
            ColumnValues::Double(v) => kept(v, gone),
            ColumnValues::Date(v) => kept(v, gone),
            ColumnValues::Text { codes, .. } => kept(codes, gone),
            ColumnValues::Values(v) => kept(v, gone),
        }
    }
}

/// One column of a row group in the closest form its type has.
fn typed(decode: Decode, s: &ColumnSource, rows: usize) -> Result<Column> {
    let what = format!("column {}", s.name);
    // the stored word of a value, sign-extended from its width
    let signed = |v: u64| match s.ty.phys {
        Phys::I8 => i64::from(v as i8),
        Phys::I16 => i64::from(v as i16),
        Phys::I32 => i64::from(v as i32),
        _ => v as i64,
    };
    let narrow = matches!(s.ty.phys, Phys::I16 | Phys::I32 | Phys::I64);
    let number = match &s.ty.ty {
        Type::TinyInt | Type::SmallInt | Type::Integer | Type::BigInt => true,
        Type::UTinyInt | Type::USmallInt | Type::UInteger => true,
        Type::Float | Type::Double | Type::Date => true,
        Type::Decimal { .. } => narrow,
        _ => false,
    };
    if !number && s.ty.ty != Type::Varchar {
        return decode.column(s.at, s.ty, s.name, rows).map(Column::of);
    }
    let data = decode.data(s.at, s.ty, &what)?;
    let valid = decode.mask(&data, &what, rows)?;
    if !number {
        let (entries, codes) = decode.coded(&data, &what, rows)?;
        let null: Vec<bool> = entries.iter().map(Option::is_none).collect();
        let entries = entries.into_iter().map(|s| text(s.unwrap_or_default())).collect();
        let codes = codes
            .into_iter()
            .enumerate()
            .map(|(row, c)| {
                let holds = valid.get(row).copied().unwrap_or(true);
                let none = *null
                    .get(c as usize)
                    .ok_or_else(|| corrupt(format!("a string of {what} past its entries")))?;
                Ok((holds && !none).then_some(c))
            })
            .collect::<Result<_>>()?;
        return Ok(Column {
            data: ColumnValues::Text { entries, codes },
            valid: Vec::new(),
        });
    }
    let words = decode.words(&data, s.ty.phys, &what, rows)?.into_iter();
    let data = match &s.ty.ty {
        Type::Float => ColumnValues::Double(words.map(|v| f64::from(f32::from_bits(v as u32))).collect()),
        Type::Double => ColumnValues::Double(words.map(f64::from_bits).collect()),
        Type::Date => ColumnValues::Date(words.map(|v| v as i32).collect()),
        Type::Decimal { scale, .. } => ColumnValues::Decimal {
            values: words.map(signed).collect(),
            scale: *scale,
        },
        _ => ColumnValues::Int(words.map(signed).collect()),
    };
    Ok(Column { data, valid })
}

fn text(s: Vec<u8>) -> String {
    String::from_utf8(s).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}
