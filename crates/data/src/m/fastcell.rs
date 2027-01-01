//! The cell a type step makes of a value a file holds typed, without the evaluator's value in between: a whole number, a
//! double, a decimal, a truth value, a date, a moment or a text made another of these
//! (docs/formats/parquet.md, *Large files*).
//!
//! Role: convert value (fast-path)
//!
//! Each function gives `None` for what it leaves to the evaluator's own conversion ([`super::fastload::Conv::load`]): an
//! error, a rounding too near to call, a type that is rare. What it gives is the same cell, and what the step loses is
//! noted as it notes it (`tests_fastcell.rs` compares the two on every pair of types).

use std::collections::HashMap;

use super::convert::{self, CultureInfo};
use super::eval::{MAX_DAY, MIN_DAY};
use super::fastcsv::{self, Fast, Spec};
use super::fastload::Conv;
use super::fastremote::WHOLE;
use super::lib::parquet::decimal;
use super::value::{Facet, Kind, Num, Value};
use crate::CellValue;
use crate::stamp::Losing;

/// The texts of days kept, those of a century and more.
const DAYS: usize = 1 << 16;

/// The conversions of one column.
pub(super) struct Direct<'a> {
    /// The type asked for; `None`: no plain one, everything is left.
    to: Option<(Kind, Facet)>,
    /// How a text is read as that type.
    spec: Option<Spec>,
    losing: Option<Losing>,
    culture: &'a CultureInfo,
    /// The texts of the days met.
    days: HashMap<i64, String>,
}

impl<'a> Direct<'a> {
    pub fn new(c: &Conv, culture: &'a CultureInfo) -> Self {
        let plain = |t: &&super::value::MType| t.fields.is_none() && t.ext.is_none();
        let to = c.to.as_ref().filter(plain);
        let read = |s: &Spec| !matches!(s.fast, Fast::Text | Fast::General | Fast::Skip);
        Self {
            to: to.map(|t| (t.kind, t.facet)),
            spec: to.and_then(|t| Spec::of(t).ok()).filter(read),
            losing: c.losing.clone(),
            culture,
            days: HashMap::new(),
        }
    }

    pub fn whole(&self, v: i64) -> Option<CellValue> {
        let small = (-WHOLE..=WHOLE).contains(&v);
        Some(match self.to? {
            (Kind::Number, facet) if is_whole(facet) => CellValue::Int(within(v, facet)?),
            (Kind::Number, Facet::None | Facet::Double | Facet::Percentage | Facet::Decimal) if small => {
                CellValue::Real(v as f64)
            }
            (Kind::Text, _) => CellValue::Text(v.to_string()),
            (Kind::Logical, _) => CellValue::Bool(v != 0),
            (Kind::Date | Kind::DateTime, _) if (MIN_DAY..=MAX_DAY).contains(&v) => {
                CellValue::DateTime(v as f64)
            }
            _ => return None,
        })
    }

    pub fn real(&self, x: f64) -> Option<CellValue> {
        Some(match self.to? {
            (Kind::Number, facet) if is_whole(facet) => {
                let v = within(nearest(x)?, facet)?;
                if x.fract() != 0.0 {
                    self.note(x, || Value::num(x));
                }
                CellValue::Int(v)
            }
            (Kind::Number, Facet::Currency) => CellValue::Decimal(nearest(x * 1e4)?),
            (Kind::Number, Facet::None | Facet::Double | Facet::Percentage) => CellValue::Real(x),
            (Kind::Text, _) => CellValue::Text(convert::number_to_text(Num::F(x), self.culture)),
            (Kind::Logical, _) => CellValue::Bool(x != 0.0),
            _ => return None,
        })
    }

    pub fn decimal(&self, unscaled: i128, scale: u32) -> Option<CellValue> {
        let (kind, facet) = self.to?;
        Some(match kind {
            Kind::Number if is_whole(facet) => {
                let unit = 10i64.checked_pow(scale)?;
                let v = i64::try_from(unscaled).ok()?;
                let (floor, rest) = (v.checked_div_euclid(unit)?, v.checked_rem_euclid(unit)?);
                // half to even; both sides are far under what 64 bits hold
                let up = match (rest.checked_mul(2)?).cmp(&unit) {
                    std::cmp::Ordering::Less => 0,
                    std::cmp::Ordering::Equal => floor & 1,
                    std::cmp::Ordering::Greater => 1,
                };
                let whole = within(floor.checked_add(up)?, facet)?;
                if rest != 0 {
                    let n = decimal(unscaled, scale);
                    self.note(n.f(), || Value::Number(n));
                }
                CellValue::Int(whole)
            }
            Kind::Number if matches!(facet, Facet::None | Facet::Double | Facet::Percentage) => {
                CellValue::Real(decimal(unscaled, scale).f())
            }
            Kind::Text => CellValue::Text(convert::number_to_text(decimal(unscaled, scale), self.culture)),
            _ => return None,
        })
    }

    pub fn flag(&self, b: bool) -> Option<CellValue> {
        Some(match self.to? {
            (Kind::Number, facet) if is_whole(facet) => CellValue::Int(i64::from(b)),
            (Kind::Number, Facet::None | Facet::Double | Facet::Percentage) => {
                CellValue::Real(f64::from(u8::from(b)))
            }
            (Kind::Text, _) => CellValue::Text(if b { "TRUE" } else { "FALSE" }.to_string()),
            _ => return None,
        })
    }

    /// A date, by its serial day.
    pub fn day(&mut self, day: i64) -> Option<CellValue> {
        if !(MIN_DAY..=MAX_DAY).contains(&day) {
            return None;
        }
        Some(match self.to? {
            (Kind::Text, _) => CellValue::Text(self.day_text(day)?),
            (Kind::DateTime, _) => CellValue::DateTime(day as f64),
            (Kind::Number, facet) if is_whole(facet) => CellValue::Int(within(day, facet)?),
            (Kind::Number, Facet::None | Facet::Double | Facet::Percentage) => CellValue::Real(day as f64),
            _ => return None,
        })
    }

    /// A date and time without an offset: its serial day and the ticks of the day.
    pub fn moment(&mut self, day: i64, ticks: i64) -> Option<CellValue> {
        if !(MIN_DAY..=MAX_DAY).contains(&day) {
            return None;
        }
        match self.to? {
            // (what notes the times dropped is the evaluator's)
            (Kind::Date, _) if self.losing.is_none() => Some(CellValue::DateTime(day as f64)),
            (Kind::Text, _) => {
                let time = convert::long_time(ticks, self.culture);
                Some(CellValue::Text(self.day_text(day)? + " " + &time))
            }
            _ => None,
        }
    }

    /// A value the evaluator already has.
    pub fn value(&mut self, v: &Value) -> Option<CellValue> {
        match v {
            Value::Number(Num::F(x)) => self.real(*x),
            Value::Logical(b) => self.flag(*b),
            Value::Date(d) => self.day(*d),
            Value::DateTime(t) => {
                let (day, ticks) = convert::split_ticks(*t);
                self.moment(day, ticks)
            }
            Value::Text(t) => self.text(t),
            _ => None,
        }
    }

    pub fn text(&self, s: &str) -> Option<CellValue> {
        let cell = fastcsv::plain(s, self.spec.as_ref()?, self.culture)?;
        convert::note_text(self.losing.as_ref(), s, self.culture);
        Some(cell)
    }

    /// The text of a day in the culture, made once.
    fn day_text(&mut self, day: i64) -> Option<String> {
        if let Some(t) = self.days.get(&day) {
            return Some(t.clone());
        }
        let text = convert::to_text(&Value::Date(day), self.culture)?;
        if self.days.len() < DAYS {
            self.days.insert(day, text.clone());
        }
        Some(text)
    }

    /// Notes the number `x`, made a value by `v`, which the step rounds; one that would not be told is passed over.
    fn note(&self, x: f64, v: impl FnOnce() -> Value) {
        if self
            .losing
            .as_ref()
            .is_some_and(|l| l.rounds() && l.would_note(x))
        {
            convert::note_changed(self.losing.as_ref(), &v(), self.culture);
        }
    }
}

/// The whole number nearest to `x`, when it is the one of the first fifteen digits of `x` too, whichever way a half goes: those
/// are what is rounded, half to even.
fn nearest(x: f64) -> Option<i64> {
    let off = ((x - x.trunc()).abs() - 0.5).abs();
    (x.abs() < 1e14 && off > x.abs() * 2e-14).then_some(x.round() as i64)
}

fn is_whole(facet: Facet) -> bool {
    use Facet::{Byte, Int8, Int16, Int32, Int64};
    matches!(facet, Int64 | Int32 | Int16 | Int8 | Byte)
}

/// `v` when a column of the type holds it.
fn within(v: i64, facet: Facet) -> Option<i64> {
    let held = match facet {
        Facet::Int32 => i32::try_from(v).is_ok(),
        Facet::Int16 => i16::try_from(v).is_ok(),
        Facet::Int8 => i8::try_from(v).is_ok(),
        Facet::Byte => u8::try_from(v).is_ok(),
        _ => true,
    };
    held.then_some(v)
}
