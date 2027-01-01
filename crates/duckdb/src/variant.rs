//! VARIANT columns (docs/formats/duckdb.md, *VARIANT*): each row's value, a number, a text, a list or an object, from a
//! store of its parts, and from columns of their own for the parts that most rows have alike.
//!
//! Role: decode duckdb values

use std::sync::OnceLock;

use crate::geometry::{self, Layout};
use crate::table::{Budget, ColumnData, Decode, cell, whole};
use crate::value::{Phys, Ty, Type, Value, string_cell};
use crate::{Result, corrupt, unsupported};

/// The deepest value read.
const MAX_DEPTH: u32 = 64;

const fn ty(ty: Type, phys: Phys, scale_to_us: i64) -> Ty {
    Ty {
        ty,
        phys,
        children: Vec::new(),
        scale_to_us,
    }
}

/// The type of a VARIANT's store: a STRUCT of the keys, the children of lists and objects, the values and their bytes.
pub(crate) fn store_ty() -> &'static Ty {
    static STORE: OnceLock<Ty> = OnceLock::new();
    STORE.get_or_init(|| {
        let text = || ty(Type::Varchar, Phys::Varchar, 1);
        let index = || ty(Type::UInteger, Phys::U32, 1);
        let kind = ty(Type::UTinyInt, Phys::U8, 1);
        let list = |of: Ty| Ty {
            children: vec![of.clone()],
            ..ty(Type::List(Box::new(of.ty)), Phys::List, 1)
        };
        let record = |fields: Vec<(&str, Ty)>| {
            let names = fields.iter().map(|(n, t)| (n.to_string(), t.ty.clone()));
            Ty {
                ty: Type::Struct(names.collect()),
                phys: Phys::Struct,
                children: fields.into_iter().map(|(_, t)| t).collect(),
                scale_to_us: 1,
            }
        };
        record(vec![
            ("keys", list(text())),
            (
                "children",
                list(record(vec![("keys_index", index()), ("values_index", index())])),
            ),
            (
                "values",
                list(record(vec![("type_id", kind), ("byte_offset", index())])),
            ),
            ("data", ty(Type::Blob, Phys::Varchar, 1)),
        ])
    })
}

fn too_much(what: &str) -> crate::Error {
    unsupported(format!(
        "{what} holds more values in one row group than BIcraft reads at once"
    ))
}

/// The parts of every row of a VARIANT column: of a row, its slice of the lists that `…_ends` cut.
#[derive(Default)]
pub(crate) struct Store {
    key_ends: Vec<usize>,
    /// The distinct keys, and which one each is.
    keys: Vec<Option<Vec<u8>>>,
    key_codes: Vec<u32>,
    child_ends: Vec<usize>,
    /// The key of an object's child among its row's, none for a list's.
    child_keys: Vec<Option<u32>>,
    child_values: Vec<u32>,
    value_ends: Vec<usize>,
    kinds: Vec<u8>,
    offsets: Vec<u32>,
    bytes: Vec<Value>,
}

/// The items of list `row`.
fn of_row<'a, T>(items: &'a [T], ends: &[usize], row: usize) -> Option<&'a [T]> {
    let start = match row.checked_sub(1) {
        Some(before) => *ends.get(before)?,
        None => 0,
    };
    items.get(start..*ends.get(row)?)
}

/// A number of up to five bytes, seven bits in each, the lowest first.
fn varint(bytes: &mut &[u8]) -> Option<u32> {
    let mut out = 0u32;
    for shift in [0, 7, 14, 21, 28] {
        let (&b, rest) = bytes.split_first()?;
        *bytes = rest;
        out |= u32::from(b & 0x7f).checked_shl(shift)?;
        if b & 0x80 == 0 {
            return Some(out);
        }
    }
    None
}

/// The type of a value of fixed size by its kind (`VariantLogicalType`).
fn fixed_ty(kind: u8) -> Option<Ty> {
    Some(match kind {
        3 => ty(Type::TinyInt, Phys::I8, 1),
        4 => ty(Type::SmallInt, Phys::I16, 1),
        5 => ty(Type::Integer, Phys::I32, 1),
        6 => ty(Type::BigInt, Phys::I64, 1),
        7 => ty(Type::HugeInt, Phys::I128, 1),
        8 => ty(Type::UTinyInt, Phys::U8, 1),
        9 => ty(Type::USmallInt, Phys::U16, 1),
        10 => ty(Type::UInteger, Phys::U32, 1),
        11 => ty(Type::UBigInt, Phys::U64, 1),
        12 => ty(Type::UHugeInt, Phys::U128, 1),
        13 => ty(Type::Float, Phys::F32, 1),
        14 => ty(Type::Double, Phys::F64, 1),
        18 => ty(Type::Uuid, Phys::I128, 1),
        19 => ty(Type::Date, Phys::I32, 1),
        20 => ty(Type::Time, Phys::I64, 1),
        21 => ty(Type::TimeNs, Phys::I64, 1),
        22 => ty(Type::Timestamp, Phys::I64, 1_000_000),
        23 => ty(Type::Timestamp, Phys::I64, 1_000),
        24 => ty(Type::Timestamp, Phys::I64, 1),
        25 => ty(Type::TimestampNs, Phys::I64, 1),
        26 => ty(Type::TimeTz, Phys::U64, 1),
        27 => ty(Type::TimestampTz, Phys::I64, 1),
        28 => ty(Type::Interval, Phys::Interval, 1),
        _ => return None,
    })
}

/// The first bytes of `bytes` as a value of the type `ty`.
fn fixed(ty: &Ty, bytes: &[u8], what: &str) -> Result<Value> {
    let raw = ty.phys.size().and_then(|size| bytes.get(..size));
    let raw = raw.ok_or_else(|| damaged(what))?;
    let mut word = [0u8; 16];
    for (to, from) in word.iter_mut().zip(raw) {
        *to = *from;
    }
    cell(ty, u128::from_le_bytes(word), what)
}

fn damaged(what: &str) -> crate::Error {
    corrupt(format!("a VARIANT of {what}"))
}

impl Store {
    /// The store whose four parts are these values, one a row, as a `.wal` holds them.
    pub(crate) fn of_values(parts: Vec<Vec<Value>>, what: &str) -> Result<Store> {
        let mut out = Store::default();
        let mut parts = parts.into_iter();
        let mut part = || parts.next().unwrap_or_default();
        let items = |v| match v {
            Value::List(items) => items,
            _ => Vec::new(),
        };
        let number = |v: &Value| match v {
            Value::UInt(n) => u32::try_from(*n).ok(),
            _ => None,
        };
        let pair = |v: &Value| match v {
            Value::Struct(f) => match f.as_slice() {
                [(_, a), (_, b)] => Some((number(a), number(b)?)),
                _ => None,
            },
            _ => None,
        };
        for row in part() {
            for key in items(row) {
                let code = u32::try_from(out.keys.len()).map_err(|_| too_much(what))?;
                out.key_codes.push(code);
                out.keys.push(match key {
                    Value::Text(t) => Some(t.into_bytes()),
                    _ => None,
                });
            }
            out.key_ends.push(out.key_codes.len());
        }
        for row in part() {
            for child in items(row) {
                let (key, value) = pair(&child).ok_or_else(|| damaged(what))?;
                out.child_keys.push(key);
                out.child_values.push(value);
            }
            out.child_ends.push(out.child_values.len());
        }
        for row in part() {
            for value in items(row) {
                let (kind, offset) = pair(&value).ok_or_else(|| damaged(what))?;
                let kind = kind.and_then(|k| u8::try_from(k).ok());
                out.kinds.push(kind.ok_or_else(|| damaged(what))?);
                out.offsets.push(offset);
            }
            out.value_ends.push(out.kinds.len());
        }
        out.bytes = part();
        Ok(out)
    }

    /// The value numbered `index` of `row`, those inside it included.
    pub(crate) fn value(
        &self,
        row: usize,
        index: u32,
        what: &str,
        (values, text): (&mut usize, &mut usize),
        depth: u32,
    ) -> Result<Value> {
        if depth > MAX_DEPTH {
            return Err(unsupported(format!(
                "{what} holds a VARIANT nested more than {MAX_DEPTH} deep"
            )));
        }
        *values = values.checked_sub(1).ok_or_else(|| too_much(what))?;
        let bad = || damaged(what);
        let at = index as usize;
        let kind = of_row(&self.kinds, &self.value_ends, row).and_then(|k| k.get(at));
        let offset = of_row(&self.offsets, &self.value_ends, row).and_then(|o| o.get(at));
        let (&kind, &offset) = kind.zip(offset).ok_or_else(bad)?;
        match kind {
            0 => return Ok(Value::Null),
            1 | 2 => return Ok(Value::Bool(kind == 1)),
            _ => {}
        }
        let Some(Value::Blob(bytes)) = self.bytes.get(row) else {
            return Err(bad());
        };
        let mut bytes = bytes.get(offset as usize..).ok_or_else(bad)?;
        if let Some(ty) = fixed_ty(kind) {
            return fixed(&ty, bytes, what);
        }
        let first = varint(&mut bytes).ok_or_else(bad)?;
        match kind {
            // a DECIMAL: its digits, its scale, and the smallest integer that holds so many digits
            15 => {
                let scale = varint(&mut bytes).ok_or_else(bad)?;
                let (width, scale) = u8::try_from(first)
                    .ok()
                    .zip(u8::try_from(scale).ok())
                    .filter(|(width, scale)| *width <= 38 && scale <= width)
                    .ok_or_else(bad)?;
                let phys = Phys::of_decimal(width);
                fixed(&ty(Type::Decimal { width, scale }, phys, 1), bytes, what)
            }
            16 | 17 | 31 | 32 | 33 => {
                let bytes = bytes.get(..first as usize).ok_or_else(bad)?;
                *text = text.checked_sub(bytes.len()).ok_or_else(|| too_much(what))?;
                let of = match kind {
                    16 => Type::Varchar,
                    17 => Type::Blob,
                    31 => Type::BigNum,
                    32 => Type::Bit,
                    _ => return geometry::cell(&Layout::Wkb, bytes, what, text),
                };
                string_cell(&of, bytes.to_vec(), what, text)
            }
            29 | 30 => {
                let from = if first == 0 {
                    0
                } else {
                    varint(&mut bytes).ok_or_else(bad)? as usize
                };
                let range = from..from.saturating_add(first as usize);
                let children = of_row(&self.child_values, &self.child_ends, row)
                    .and_then(|c| c.get(range.clone()))
                    .ok_or_else(bad)?;
                if children.len() > *values {
                    return Err(too_much(what));
                }
                if kind == 30 {
                    let items = children
                        .iter()
                        .map(|&c| self.value(row, c, what, (&mut *values, &mut *text), depth + 1));
                    return Ok(Value::List(items.collect::<Result<_>>()?));
                }
                let keys = of_row(&self.child_keys, &self.child_ends, row)
                    .and_then(|k| k.get(range))
                    .ok_or_else(bad)?;
                let named = of_row(&self.key_codes, &self.key_ends, row).ok_or_else(bad)?;
                let mut fields = Vec::with_capacity(children.len());
                for (key, &child) in keys.iter().zip(children) {
                    let name = key
                        .and_then(|k| named.get(k as usize))
                        .and_then(|&code| self.keys.get(code as usize))
                        .and_then(Option::as_ref)
                        .ok_or_else(bad)?;
                    *text = text.checked_sub(name.len()).ok_or_else(|| too_much(what))?;
                    let name = String::from_utf8_lossy(name).into_owned();
                    fields.push((
                        name,
                        self.value(row, child, what, (&mut *values, &mut *text), depth + 1)?,
                    ));
                }
                Ok(Value::Struct(fields))
            }
            _ => Err(unsupported(format!("{what} holds a VARIANT of kind {kind}"))),
        }
    }
}

/// A field's place among the children, and its type.
type At<'t> = (usize, &'t Ty);

/// The type of a VARIANT's part that has columns of its own: a typed value, and the number of the value of the store that
/// the typed one is not enough for; or the typed value alone.
fn parts<'t>(ty: &'t Ty, what: &str) -> Result<(Option<At<'t>>, Option<usize>)> {
    let Type::Struct(names) = &ty.ty else {
        return Ok((Some((0, ty)), None));
    };
    let at = |name: &str| names.iter().position(|(n, _)| n == name);
    let (typed, index) = (at("typed_value"), at("untyped_value_index"));
    let known = usize::from(typed.is_some()) + usize::from(index.is_some());
    if known == 0 || known != names.len() {
        return Err(corrupt(format!("the typed part of a VARIANT of {what}")));
    }
    Ok((typed.and_then(|i| Some((i, ty.children.get(i)?))), index))
}

impl Decode<'_> {
    /// The values of a VARIANT column.
    pub(crate) fn variants(
        &self,
        data: &ColumnData,
        what: &str,
        valid: &[bool],
        budget: &mut Budget,
    ) -> Result<Vec<Value>> {
        let rows = valid.len();
        let store = data.children.first().ok_or_else(|| damaged(what))?;
        let store = self.store(store, what, rows, budget)?;
        let typed = match (&data.shredded, data.children.get(1)) {
            (Some(ty), Some(part)) => {
                let of: Vec<usize> = (0..rows).collect();
                Some(self.typed((part, ty), what, &of, &store, budget, 0)?)
            }
            _ => None,
        };
        let Some(typed) = typed else {
            return (0..rows)
                .map(|row| match valid.get(row) {
                    Some(true) => store.value(row, 0, what, (&mut budget.values, &mut budget.text), 0),
                    _ => Ok(Value::Null),
                })
                .collect();
        };
        Ok(typed
            .into_iter()
            .zip(valid)
            .map(|(v, ok)| if *ok { v.unwrap_or_default() } else { Value::Null })
            .collect())
    }

    /// The ends of a column of lists, which go forwards, and the last of them.
    fn ends(
        &self,
        data: &ColumnData,
        what: &str,
        rows: usize,
        budget: &Budget,
    ) -> Result<(Vec<usize>, usize)> {
        let mut last = 0usize;
        let ends = self.raw(&data.data, Phys::U64, what, rows)?;
        let ends: Option<Vec<usize>> = ends
            .into_iter()
            .map(|end| {
                let end = usize::try_from(end).ok().filter(|end| *end >= last)?;
                last = end;
                Some(end)
            })
            .collect();
        let ends = ends.ok_or_else(|| corrupt(format!("the list ends of {what} go backwards")))?;
        if last > budget.values {
            return Err(too_much(what));
        }
        Ok((whole(ends, what, rows)?, last))
    }

    /// The `n` numbers of a column of the store.
    fn numbers(&self, data: &ColumnData, phys: Phys, what: &str, n: usize) -> Result<Vec<u32>> {
        let words = self.words(data, phys, what, n)?;
        Ok(words.into_iter().map(|w| w as u32).collect())
    }

    fn store(&self, data: &ColumnData, what: &str, rows: usize, budget: &mut Budget) -> Result<Store> {
        let bad = || damaged(what);
        let [keys, children, values, bytes] = data.children.as_slice() else {
            return Err(bad());
        };
        let (key_ends, n) = self.ends(keys, what, rows, budget)?;
        let of = keys.children.first().ok_or_else(bad)?;
        let (names, key_codes) = self.coded(of, what, n)?;
        let (child_ends, n) = self.ends(children, what, rows, budget)?;
        let of = children.children.first().ok_or_else(bad)?;
        let [of_keys, of_values] = of.children.as_slice() else {
            return Err(bad());
        };
        let held = self.validity(&of_keys.validity, what, n)?;
        let child_keys = self.numbers(of_keys, Phys::U32, what, n)?;
        let child_keys = child_keys
            .into_iter()
            .zip(held)
            .map(|(k, held)| held.then_some(k))
            .collect();
        let child_values = self.numbers(of_values, Phys::U32, what, n)?;
        let (value_ends, n) = self.ends(values, what, rows, budget)?;
        let of = values.children.first().ok_or_else(bad)?;
        let [of_kinds, of_offsets] = of.children.as_slice() else {
            return Err(bad());
        };
        let kinds = self.words(of_kinds, Phys::U8, what, n)?;
        let blob = ty(Type::Blob, Phys::Varchar, 1);
        Ok(Store {
            key_ends,
            keys: names,
            key_codes,
            child_ends,
            child_keys,
            child_values,
            value_ends,
            kinds: kinds.into_iter().map(|k| k as u8).collect(),
            offsets: self.numbers(of_offsets, Phys::U32, what, n)?,
            bytes: self.values(bytes, &blob, what, rows, budget, 0)?,
        })
    }

    /// The values a typed part holds, each of the row of the store `of` says, those of the store that complete them
    /// included; `None` where an object has no such field.
    fn typed(
        &self,
        (data, ty): (&ColumnData, &Ty),
        what: &str,
        of: &[usize],
        store: &Store,
        budget: &mut Budget,
        depth: u32,
    ) -> Result<Vec<Option<Value>>> {
        if depth > MAX_DEPTH {
            return Err(corrupt("column data nests too deeply"));
        }
        let rows = of.len();
        let (typed, index) = parts(ty, what)?;
        let part = |i: usize| match &ty.ty {
            Type::Struct(_) => data.children.get(i).ok_or_else(|| damaged(what)),
            _ => Ok(data),
        };
        let mut out = match typed {
            Some((i, ty)) => self.typed_values((part(i)?, ty), what, of, store, budget, depth)?,
            None => vec![Some(Value::Null); rows],
        };
        let Some(i) = index else {
            return Ok(out);
        };
        let index = part(i)?;
        let held = self.validity(&index.validity, what, rows)?;
        let index = self.numbers(index, Phys::U32, what, rows)?;
        for (((out, held), index), row) in out.iter_mut().zip(held).zip(index).zip(of) {
            if !held {
                continue;
            }
            let Some(index) = index.checked_sub(1) else {
                *out = None;
                continue;
            };
            let rest = store.value(*row, index, what, (&mut budget.values, &mut budget.text), 0)?;
            match (out.as_mut(), rest) {
                (Some(Value::Struct(fields)), Value::Struct(more)) => fields.extend(more),
                (None | Some(Value::Null), rest) => *out = Some(rest),
                _ => return Err(damaged(what)),
            }
        }
        Ok(out)
    }

    /// The values of a typed part without those of the store.
    fn typed_values(
        &self,
        (data, ty): (&ColumnData, &Ty),
        what: &str,
        of: &[usize],
        store: &Store,
        budget: &mut Budget,
        depth: u32,
    ) -> Result<Vec<Option<Value>>> {
        let rows = of.len();
        if matches!(ty.ty, Type::Struct(_) | Type::List(_)) {
            budget.values = budget.values.checked_sub(rows).ok_or_else(|| too_much(what))?;
        }
        match &ty.ty {
            Type::Struct(names) => {
                if data.children.len() != names.len() || ty.children.len() != names.len() {
                    return Err(damaged(what));
                }
                let valid = self.validity(&data.validity, what, rows)?;
                let mut out: Vec<Vec<(String, Value)>> = vec![Vec::new(); rows];
                for ((child, ty), (name, _)) in data.children.iter().zip(&ty.children).zip(names) {
                    let values = self.typed((child, ty), what, of, store, budget, depth + 1)?;
                    for ((fields, v), ok) in out.iter_mut().zip(values).zip(&valid) {
                        if let (Some(v), true) = (v, ok) {
                            budget.text = budget
                                .text
                                .checked_sub(name.len())
                                .ok_or_else(|| too_much(what))?;
                            fields.push((name.clone(), v));
                        }
                    }
                }
                let object = |(fields, ok)| Some(if ok { Value::Struct(fields) } else { Value::Null });
                Ok(out.into_iter().zip(valid).map(object).collect())
            }
            Type::List(_) => {
                let valid = self.validity(&data.validity, what, rows)?;
                let (child, ty) = data
                    .children
                    .first()
                    .zip(ty.children.first())
                    .ok_or_else(|| damaged(what))?;
                let (ends, total) = self.ends(data, what, rows, budget)?;
                let mut rows_of = Vec::with_capacity(total);
                for (row, end) in of.iter().zip(&ends) {
                    rows_of.resize(*end, *row);
                }
                let mut items = self
                    .typed((child, ty), what, &rows_of, store, budget, depth + 1)?
                    .into_iter();
                let mut start = 0;
                let list = |(end, ok): (usize, bool)| {
                    let n = end.saturating_sub(start);
                    start = end;
                    let items = items.by_ref().take(n).map(Option::unwrap_or_default);
                    let items: Vec<Value> = items.collect();
                    Some(if ok { Value::List(items) } else { Value::Null })
                };
                Ok(ends.into_iter().zip(valid).map(list).collect())
            }
            _ => Ok(self
                .values(data, ty, what, rows, budget, depth)?
                .into_iter()
                .map(Some)
                .collect()),
        }
    }
}
