//! Values → data ids: hash dictionaries and value-encoding parameters.

use std::collections::HashMap;
use std::sync::Mutex;

use super::dictionary::on_threads;
use super::{EncodeOptions, EncodingRequest, ValueParams};
use crate::TextPool;
use crate::coded::{CellRef, CodedColumn};
use crate::column::{EncodingKind, LogicalType, StorageType};
use crate::idf::{FIRST_DATA_ID, NULL_DATA_ID};
use crate::{Error, FileKind};

/// The entries of a dictionary in id order, its texts those of the column or of the seed.
pub(super) enum Entries<'a> {
    Long(Vec<i64>),
    Real(Vec<f64>),
    Text(Vec<&'a str>),
    /// Texts left where the column has them.
    Pool(&'a TextPool),
}

/// A column after id assignment.
pub(super) struct Assigned<'a> {
    /// The data id of each distinct value, by its code ([`CodedColumn::codes`]).
    pub by_code: Vec<u32>,
    /// Value encoding: the distinct ids of the non-blank values, ascending.
    pub sorted: Vec<u32>,
    pub kind: EncodingKind,
    pub storage_type: StorageType,
    pub base_id: i64,
    pub magnitude: f64,
    /// Distinct non-blank values present in the rows.
    pub distinct: u64,
    /// Hash encoding: the dictionary in id order (index `i` = id `i + 3`).
    pub dictionary: Option<Entries<'a>>,
}

/// A value in its physical (storage) form.
enum Physical<'a> {
    Null,
    Long(i64),
    Real(f64),
    Text(&'a str),
}

/// Values a thread goes through at once.
const BLOCK: usize = if cfg!(test) { 1 << 8 } else { 1 << 16 };

/// Largest dictionary: ids must stay below `u32::MAX`.
const MAX_DICTIONARY: usize = (u32::MAX - FIRST_DATA_ID) as usize;

fn storage_of(logical: LogicalType) -> Result<StorageType, Error> {
    Ok(match logical {
        LogicalType::String => StorageType::String,
        LogicalType::Double | LogicalType::DateTime => StorageType::Real,
        LogicalType::Int64 | LogicalType::Decimal | LogicalType::Boolean => StorageType::Long,
        LogicalType::Binary => return Err(unsupported("binary columns".into())),
    })
}

fn unsupported(message: String) -> Error {
    Error::Unsupported {
        kind: FileKind::Column,
        message,
    }
}

fn physical(v: CellRef<'_>, logical: LogicalType, row: usize) -> Result<Physical<'_>, Error> {
    Ok(match (logical, v) {
        (_, CellRef::Null) => Physical::Null,
        (LogicalType::String, CellRef::Text(s)) if s.contains('\0') => {
            // Uncompressed pages terminate strings with U+0000, so it cannot be stored.
            return Err(unsupported(format!("U+0000 inside the string at row {row}")));
        }
        (LogicalType::String, CellRef::Text(s)) => Physical::Text(s),
        (LogicalType::Int64, CellRef::Int(n)) => Physical::Long(n),
        (LogicalType::Decimal, CellRef::Decimal(n)) => Physical::Long(n),
        (LogicalType::Boolean, CellRef::Bool(b)) => Physical::Long(i64::from(b)),
        (LogicalType::Boolean, CellRef::Int(n @ (0 | 1))) => Physical::Long(n),
        (LogicalType::Double, CellRef::Real(r)) | (LogicalType::DateTime, CellRef::DateTime(r)) => {
            Physical::Real(r)
        }
        (LogicalType::Double, CellRef::Int(n)) => Physical::Real(n as f64),
        (LogicalType::DateTime, CellRef::Real(r)) => Physical::Real(r),
        (l, v) => {
            return Err(unsupported(format!(
                "value {} at row {row} in a {l:?} column",
                variant_name(v)
            )));
        }
    })
}

/// [`physical`] of distinct value `code` of `col`; an error names the first row holding it.
fn physical_of<'a>(
    col: &CodedColumn,
    code: usize,
    v: CellRef<'a>,
    logical: LogicalType,
) -> Result<Physical<'a>, Error> {
    physical(v, logical, 0).or_else(|_| {
        let row = u32::try_from(code)
            .ok()
            .and_then(|c| col.first_row(c))
            .unwrap_or(0);
        physical(v, logical, row)
    })
}

/// The distinct non-blank ids among `ids`, ascending.
fn sorted_distinct(ids: &[u32]) -> Vec<u32> {
    // (room for all at once: grown as it fills, it would be held twice)
    let mut sorted: Vec<u32> = Vec::with_capacity(ids.len());
    sorted.extend(ids.iter().copied().filter(|&i| i != NULL_DATA_ID));
    if !sorted.is_sorted() {
        crate::system::sorting::sort_on_threads(&mut sorted);
    }
    sorted.dedup();
    sorted
}

fn variant_name(v: CellRef<'_>) -> &'static str {
    match v {
        CellRef::Null => "Null",
        CellRef::Int(_) => "Int",
        CellRef::Real(_) => "Real",
        CellRef::Text(_) => "Text",
        CellRef::Bool(_) => "Bool",
        CellRef::DateTime(_) => "DateTime",
        CellRef::Decimal(_) => "Decimal",
    }
}

/// Assigns data ids according to the options.
pub(super) fn assign<'a>(
    values: &'a CodedColumn,
    texts: Option<&'a TextPool>,
    logical: LogicalType,
    options: &'a EncodeOptions,
) -> Result<Assigned<'a>, Error> {
    let storage = storage_of(logical)?;
    let numeric_long = matches!(logical, LogicalType::Int64 | LogicalType::Decimal);
    match options.encoding {
        EncodingRequest::Hash => hash(values, texts, logical, storage, options),
        EncodingRequest::Value { params } => {
            let assigned = if logical == LogicalType::Double {
                value_real(values, logical, params)?
            } else if numeric_long {
                value(values, logical, params)?
            } else {
                return Err(unsupported(format!("value encoding of a {logical:?} column")));
            };
            assigned.ok_or_else(|| Error::LimitExceeded("value-encoded ids do not fit in 32 bits".into()))
        }
        EncodingRequest::Auto => {
            // the ids of a relationship's many side number an index as long as the largest of them
            let near = |a: &Assigned<'_>| {
                let last = a.sorted.last().copied().unwrap_or(NULL_DATA_ID);
                !options.indexes_ids || !super::far_apart(last, a.distinct)
            };
            if logical == LogicalType::Decimal
                && let Some(a) = value(values, logical, None)?
                && near(&a)
            {
                return Ok(a);
            }
            // Int64 without a hint (observed on engine- and Desktop-written columns of 28 to
            // 1 000 000 rows): value encoding when there are at most 20 rows per distinct value
            // (15 and 20 value-encoded, 22 and more hashed) and the ids stay below 2^31 (a
            // range of 4·10^9 was hashed, one of 6.4·10^5 value-encoded).
            if logical == LogicalType::Int64
                && let Some(a) = value(values, logical, None)?
                && a.distinct > 0
                && (values.len() as u64) <= a.distinct.saturating_mul(INT64_VALUE_ROWS_PER_VALUE)
                && a.sorted.last().is_none_or(|&id| id < 1 << 31)
                && near(&a)
            {
                return Ok(a);
            }
            hash(values, texts, logical, storage, options)
        }
    }
}

/// Most rows per distinct value for which an int64 column without a hint is value-encoded.
const INT64_VALUE_ROWS_PER_VALUE: u64 = 20;

/// Hash key of a value: exact bits for reals (−0 folded into +0, one NaN).
#[derive(Hash, PartialEq, Eq)]
enum Key<'a> {
    Long(i64),
    Real(u64),
    Text(&'a str),
}

fn real_key(r: f64) -> u64 {
    if r == 0.0 {
        0
    } else if r.is_nan() {
        f64::NAN.to_bits()
    } else {
        r.to_bits()
    }
}

/// Hash dictionary under construction.
struct HashBuilder<'a> {
    map: HashMap<Key<'a>, u32>,
    longs: Vec<i64>,
    reals: Vec<f64>,
    texts: Vec<&'a str>,
}

impl<'a> HashBuilder<'a> {
    fn add(&mut self, p: Physical<'a>) -> Result<u32, Error> {
        let key = match p {
            Physical::Null => return Ok(NULL_DATA_ID),
            Physical::Long(n) => Key::Long(n),
            Physical::Real(r) => Key::Real(real_key(r)),
            Physical::Text(s) => Key::Text(s),
        };
        if let Some(&id) = self.map.get(&key) {
            return Ok(id);
        }
        let len = self.map.len();
        if len >= MAX_DICTIONARY {
            return Err(Error::LimitExceeded(format!(
                "more than {MAX_DICTIONARY} distinct values"
            )));
        }
        // `len` < MAX_DICTIONARY, so the id fits in u32.
        let id = FIRST_DATA_ID + len as u32;
        match &key {
            Key::Long(n) => self.longs.push(*n),
            Key::Real(bits) => self.reals.push(f64::from_bits(*bits)),
            Key::Text(s) => self.texts.push(s),
        }
        self.map.insert(key, id);
        Ok(id)
    }
}

fn hash<'a>(
    values: &'a CodedColumn,
    texts: Option<&'a TextPool>,
    logical: LogicalType,
    storage: StorageType,
    options: &'a EncodeOptions,
) -> Result<Assigned<'a>, Error> {
    if options.dictionary_seed.is_empty()
        && let Some(assigned) = hash_as_coded(values, texts, logical, storage)?
    {
        return Ok(assigned);
    }
    let mut b = HashBuilder {
        map: HashMap::new(),
        longs: Vec::new(),
        reals: Vec::new(),
        texts: Vec::new(),
    };
    for (row, v) in options.dictionary_seed.iter().enumerate() {
        b.add(physical(v.into(), logical, row)?)?;
    }
    // Distinct values in first-occurrence order get the ids the rows would give them in order.
    let mut by_code: Vec<u32> = Vec::with_capacity(values.distinct_len());
    for (code, v) in values.values().enumerate() {
        by_code.push(b.add(physical_of(values, code, v, logical)?)?);
    }
    // ids used by the rows (every distinct value but the blank occurs in a row)
    let distinct = sorted_distinct(by_code.get(1..).unwrap_or_default()).len() as u64;
    let dictionary = match storage {
        StorageType::String => Entries::Text(b.texts),
        StorageType::Real => Entries::Real(b.reals),
        _ => Entries::Long(b.longs),
    };
    Ok(hashed(by_code, storage, distinct, dictionary))
}

fn hashed(by_code: Vec<u32>, storage: StorageType, distinct: u64, dictionary: Entries<'_>) -> Assigned<'_> {
    Assigned {
        by_code,
        sorted: Vec::new(),
        kind: EncodingKind::Hash,
        storage_type: storage,
        base_id: 2,
        magnitude: 0.0,
        distinct,
        dictionary: Some(dictionary),
    }
}

/// [`hash`] of a column whose distinct values are stored as distinct ones: the ids follow the codes,
/// no value is looked up. `None` for values of two kinds (a truth value and the number it is stored
/// as), a −0 or a NaN, which another value may be stored as, and more values than a dictionary holds.
fn hash_as_coded<'a>(
    values: &'a CodedColumn,
    texts: Option<&'a TextPool>,
    logical: LogicalType,
    storage: StorageType,
) -> Result<Option<Assigned<'a>>, Error> {
    if let Some(pool) = texts
        && logical == LogicalType::String
        && pool.len() <= MAX_DICTIONARY
    {
        // (one that is stored as it is has no such character)
        let ended = |text: &str| text.contains('\0');
        if pool.is_odd()
            && let Some(place) = pool.iter().position(ended)
        {
            physical_of(values, place.saturating_add(1), CellRef::Text("\0"), logical)?;
        }
        let count = u32::try_from(pool.len()).unwrap_or(u32::MAX);
        return Ok(Some(hashed(
            following_ids(count),
            storage,
            u64::from(count),
            Entries::Pool(pool),
        )));
    }
    let Some(distinct) = values.distinct_len().checked_sub(1) else {
        return Ok(None);
    };
    let first = values.value(1);
    let alike = |v| first.is_some_and(|first| std::mem::discriminant(&first) == std::mem::discriminant(&v));
    let of_one = || values.numbers().is_some() || values.values().skip(1).all(alike);
    if distinct > MAX_DICTIONARY || !of_one() {
        return Ok(None);
    }
    let (mut longs, mut reals, mut texts) = (Vec::new(), Vec::new(), Vec::new());
    match storage {
        StorageType::String => texts.reserve_exact(distinct),
        StorageType::Real => reals.reserve_exact(distinct),
        _ => longs.reserve_exact(distinct),
    }
    for (code, v) in values.values().enumerate().skip(1) {
        // (two whole numbers so large may be one double)
        if matches!(v, CellRef::Int(n) if storage == StorageType::Real && n.unsigned_abs() > 1 << 53) {
            return Ok(None);
        }
        match physical_of(values, code, v, logical)? {
            Physical::Long(n) => longs.push(n),
            Physical::Real(r) if r.is_nan() || (r == 0.0 && r.is_sign_negative()) => return Ok(None),
            Physical::Real(r) => reals.push(r),
            Physical::Text(s) => texts.push(s),
            Physical::Null => return Ok(None),
        }
    }
    let count = u32::try_from(distinct).unwrap_or(u32::MAX);
    let dictionary = match storage {
        StorageType::String => Entries::Text(texts),
        StorageType::Real => Entries::Real(reals),
        _ => Entries::Long(longs),
    };
    Ok(Some(hashed(
        following_ids(count),
        storage,
        u64::from(count),
        dictionary,
    )))
}

/// The data id of each code of a column of `count` values whose ids follow the codes.
fn following_ids(count: u32) -> Vec<u32> {
    let ids = (FIRST_DATA_ID..=u32::MAX).take(count as usize);
    std::iter::once(NULL_DATA_ID).chain(ids).collect()
}

/// Value encoding; `Ok(None)` when the ids would not fit in 32 bits.
fn value(
    values: &CodedColumn,
    logical: LogicalType,
    params: Option<ValueParams>,
) -> Result<Option<Assigned<'static>>, Error> {
    let count = values.distinct_len();
    let blocks = count.div_ceil(BLOCK);
    // (each value is read where it is, by blocks on several threads, not held beside: `None` for the blank)
    let longs = |b: usize| {
        let from = b.saturating_mul(BLOCK);
        (from..from.saturating_add(BLOCK).min(count)).map(|code| {
            let v = u32::try_from(code).ok().and_then(|c| values.value(c));
            Ok::<_, Error>(
                match physical_of(values, code, v.unwrap_or(CellRef::Null), logical)? {
                    Physical::Long(n) => Some(n),
                    _ => None,
                },
            )
        })
    };
    let (divisor, base_id, magnitude) = match params {
        Some(p) => {
            let divisor = divisor_of(p.magnitude)?;
            let whole = on_threads(blocks, |b| {
                longs(b).try_fold(true, |all, n| {
                    Ok::<_, Error>(all && n?.is_none_or(|n| n % divisor == 0))
                })
            });
            for whole in whole {
                if !whole? {
                    return Err(unsupported(format!(
                        "a value is not a multiple of 1/Magnitude ({divisor})"
                    )));
                }
            }
            (divisor, p.base_id, p.magnitude)
        }
        None => {
            let met = on_threads(blocks, |b| {
                let (mut least, mut power) = (None, None);
                for n in longs(b) {
                    let Some(n) = n? else { continue };
                    least = Some(least.map_or(n, |l: i64| l.min(n)));
                    power = power_of_ten(n, power);
                }
                Ok::<_, Error>((least, power))
            });
            let (mut least, mut power) = (None::<i64>, None::<u32>);
            for met in met {
                let (n, p) = met?;
                least = least.into_iter().chain(n).min();
                power = power.into_iter().chain(p).min();
            }
            let divisor = power.map_or(1, |k| 10i64.pow(k));
            // (a division that drops the rest keeps the order)
            let min = least.map_or(0, |n| n / divisor);
            let Some(base) = min.checked_sub(i64::from(FIRST_DATA_ID)) else {
                return Ok(None);
            };
            (divisor, base, 1.0 / divisor as f64)
        }
    };
    let mut ids = vec![NULL_DATA_ID; count];
    let places: Vec<_> = ids.chunks_mut(BLOCK).map(|i| Mutex::new(Some(i))).collect();
    let fit = on_threads(places.len(), |b| {
        let here = places.get(b).and_then(|p| p.lock().ok()?.take());
        let here = here.ok_or_else(|| Error::LimitExceeded("a value was not given its id".into()))?;
        for (n, place) in longs(b).zip(here) {
            let Some(n) = n? else { continue };
            let id = (n / divisor)
                .checked_sub(base_id)
                .and_then(|i| u32::try_from(i).ok());
            match id {
                Some(id) if (FIRST_DATA_ID..u32::MAX).contains(&id) => *place = id,
                _ => return Ok(false),
            }
        }
        Ok::<_, Error>(true)
    });
    drop(places);
    for fit in fit {
        match (fit?, params) {
            (true, _) => {}
            (false, None) => return Ok(None),
            (false, Some(_)) => {
                return Err(Error::LimitExceeded(
                    "a value maps outside the data-id range with the given BaseId".into(),
                ));
            }
        }
    }
    let sorted = sorted_distinct(ids.get(1..).unwrap_or_default());
    Ok(Some(Assigned {
        by_code: ids,
        distinct: sorted.len() as u64,
        sorted,
        kind: EncodingKind::Value,
        storage_type: StorageType::Long,
        base_id,
        magnitude,
        dictionary: None,
    }))
}

/// Largest power of ten tried for a value-encoded double (`Magnitude` 10^k).
const MAX_REAL_DIGITS: u32 = 15;

/// Value encoding of a double column: `Magnitude` = 10^k (k ≥ 0) such that every value times
/// 10^k is an integer `n` with `n / 10^k` giving back exactly the same double; data id =
/// `n − BaseId`. `Ok(None)` when no such k ≤ 15 exists (without `params`) or the ids would not
/// fit in 32 bits. Observed on engine-written columns: `Value/2.5` stored with Magnitude 10,
/// `Value/62.5` with Magnitude 1000, `Value/10000` with Magnitude 10^4,
/// `DictionaryStorage.DataType` 8. Given `params`, k may also be negative (down to −15): the
/// engine stored the multiples of 10^15 of `Value * 1E+15` with Magnitude 10^−12 (`n` = value /
/// 10^12, read back as `n × 10^12`); without `params` the encoder never picks k < 0 (when the
/// engine does is unknown).
fn value_real(
    values: &CodedColumn,
    logical: LogicalType,
    params: Option<ValueParams>,
) -> Result<Option<Assigned<'static>>, Error> {
    let col = values;
    let mut reals: Vec<Option<f64>> = Vec::with_capacity(col.distinct_len());
    for (code, v) in col.values().enumerate() {
        reals.push(match physical_of(col, code, v, logical)? {
            Physical::Real(r) => Some(r),
            _ => None,
        });
    }
    // n with n / scale == r exactly, if any. A scale below 1 is 1 / an integer power of ten
    // (`down`): n = r / down, read back as n × down (the reader's rule).
    let scaled = |r: f64, scale: f64| -> Option<i64> {
        if scale < 1.0 {
            let down = (1.0 / scale).round();
            if !(r.fract() == 0.0 && r.abs() < 9.0e18 && (1.0..1e18).contains(&down)) {
                return None;
            }
            let (whole, down) = (r as i64, down as i64);
            let n = whole.checked_div(down)?;
            let back = n.checked_mul(down)?;
            return (back == whole && back as f64 == r).then_some(n);
        }
        let n = (r * scale).round();
        (n.abs() < 9.0e15 && n / scale == r).then_some(n as i64)
    };
    let (scale, base_id, magnitude) = match params {
        Some(p) => {
            let m = p.magnitude;
            let k = m.log10().round();
            let digits = f64::from(MAX_REAL_DIGITS);
            if !m.is_finite() || !(-digits..=digits).contains(&k) || 10f64.powi(k as i32) != m {
                return Err(unsupported(format!(
                    "value-encoding Magnitude {m} for a double column"
                )));
            }
            if reals.iter().flatten().any(|&r| scaled(r, m).is_none()) {
                return Err(unsupported(format!(
                    "a value is not a multiple of 1/Magnitude ({m})"
                )));
            }
            (m, p.base_id, m)
        }
        None => {
            let Some(scale) = (0..=MAX_REAL_DIGITS)
                .map(|k| 10f64.powi(k as i32))
                .find(|&m| reals.iter().flatten().all(|&r| scaled(r, m).is_some()))
            else {
                return Ok(None);
            };
            let min = reals
                .iter()
                .flatten()
                .filter_map(|&r| scaled(r, scale))
                .min()
                .unwrap_or(0);
            let Some(base) = min.checked_sub(i64::from(FIRST_DATA_ID)) else {
                return Ok(None);
            };
            (scale, base, scale)
        }
    };
    let mut ids = Vec::with_capacity(reals.len());
    for r in &reals {
        let id = match r {
            None => NULL_DATA_ID,
            Some(r) => {
                let id = scaled(*r, scale)
                    .and_then(|n| n.checked_sub(base_id))
                    .and_then(|i| u32::try_from(i).ok());
                match id {
                    Some(id) if (FIRST_DATA_ID..u32::MAX).contains(&id) => id,
                    _ if params.is_none() => return Ok(None),
                    _ => {
                        return Err(Error::LimitExceeded(
                            "a value maps outside the data-id range with the given BaseId".into(),
                        ));
                    }
                }
            }
        };
        ids.push(id);
    }
    let sorted = sorted_distinct(ids.get(1..).unwrap_or_default());
    Ok(Some(Assigned {
        by_code: ids,
        distinct: sorted.len() as u64,
        sorted,
        kind: EncodingKind::Value,
        storage_type: StorageType::Real,
        base_id,
        magnitude,
        dictionary: None,
    }))
}

/// `1 / magnitude` as an integer divisor (magnitude must be `1/m`, `m` ≥ 1).
fn divisor_of(magnitude: f64) -> Result<i64, Error> {
    let bad = || unsupported(format!("value-encoding Magnitude {magnitude}"));
    if !magnitude.is_finite() || magnitude <= 0.0 || magnitude > 1.0 {
        return Err(bad());
    }
    if let Some(power) = crate::column::power_of_ten(magnitude) {
        return Ok(power);
    }
    let inverse = 1.0 / magnitude;
    let m = inverse.round();
    if (inverse - m).abs() > 1e-9 * m || m > 1e18 {
        return Err(bad());
    }
    Ok(m as i64)
}

/// The largest `k`, no more than that `of` the values before, for which `10^k` divides `n`; zero, which all of them divide,
/// changes nothing.
fn power_of_ten(n: i64, of: Option<u32>) -> Option<u32> {
    if n == 0 {
        return of;
    }
    let mut k = of.unwrap_or(18);
    while k > 0 && n % 10i64.pow(k) != 0 {
        k -= 1;
    }
    Some(k)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CellValue;

    fn coded(v: &[CellValue]) -> CodedColumn {
        CodedColumn::from_slice(v).unwrap()
    }

    /// A column whose ids follow its codes is encoded as one whose values are looked up (a seed that
    /// holds no value asks for that), those whose values are stored as others' included.
    #[test]
    fn ids_that_follow_the_codes_are_those_looked_up() {
        use CellValue::{Bool, DateTime, Decimal, Int, Null, Real};
        let text = |s: &str| CellValue::Text(s.to_string());
        let columns = [
            (
                LogicalType::String,
                vec![text("b"), Null, text("a"), text("B"), text("b"), text("")],
            ),
            (
                LogicalType::Int64,
                vec![Int(4), Int(-1), Int(4), Int(i64::MAX), Null],
            ),
            (LogicalType::Decimal, vec![Decimal(15_000), Null, Decimal(-3)]),
            (LogicalType::Boolean, vec![Bool(true), Bool(false), Null]),
            (
                LogicalType::Boolean,
                vec![Int(1), Bool(false), Bool(true), Int(0)],
            ),
            (
                LogicalType::Double,
                vec![Real(1.5), Real(-2.5), Null, Real(1e300)],
            ),
            (LogicalType::Double, vec![Real(1.0), Int(1), Real(2.0)]),
            (LogicalType::Double, vec![Real(0.0), Real(-0.0), Real(1.0)]),
            (LogicalType::Double, vec![Real(-0.0), Real(1.0)]),
            (
                LogicalType::Double,
                vec![Real(f64::NAN), Real(-f64::NAN), Real(1.0)],
            ),
            (
                LogicalType::DateTime,
                vec![DateTime(2.0), Real(2.0), DateTime(1.25)],
            ),
            (LogicalType::DateTime, vec![DateTime(2.0), DateTime(1.25), Null]),
            (LogicalType::String, vec![Null, Null]),
            (LogicalType::String, Vec::new()),
            (LogicalType::String, vec![text("a"), Int(1)]),
            (LogicalType::String, vec![text("a"), text("\0")]),
        ];
        let options = |seed: Vec<CellValue>| EncodeOptions {
            encoding: EncodingRequest::Hash,
            dictionary_seed: seed,
            ..EncodeOptions::default()
        };
        for (logical, values) in columns {
            let column = coded(&values);
            let encode = |seed| super::super::encode_coded(&column, logical, &options(seed));
            assert_eq!(encode(Vec::new()), encode(vec![Null]), "{values:?}");
        }
    }

    fn common_power_of_ten(values: impl Iterator<Item = i64>) -> i64 {
        let power = values.fold(None, |of, n| power_of_ten(n, of));
        power.map_or(1, |k| 10i64.pow(k))
    }

    /// Values read by blocks, on several threads, have the ids and the base of the same ones read in turn.
    #[test]
    fn blocks_of_values_have_the_ids_of_all() {
        let mut values: Vec<CellValue> = (0..3 * BLOCK as i64 + 11)
            .map(|i| CellValue::Int((i * 7919 % 1_000_003) * 1000 - 40_000))
            .collect();
        values.insert(5, CellValue::Null);
        // (what divides those of the last block does not divide all)
        values.insert(20, CellValue::Int(-90_100));
        let column = coded(&values);
        let a = value(&column, LogicalType::Int64, None).unwrap().unwrap();
        assert_eq!((a.base_id, a.magnitude), (-901 - 3, 0.01));
        for (code, id) in a.by_code.iter().enumerate() {
            match column.value(code as u32).map(CellValue::from) {
                Some(CellValue::Int(n)) => assert_eq!((i64::from(*id) + a.base_id) * 100, n),
                _ => assert_eq!(*id, NULL_DATA_ID),
            }
        }
        // one that fits no id, whatever its block; one that is no whole number
        values.push(CellValue::Int(i64::MAX));
        assert!(
            value(&coded(&values), LogicalType::Int64, None)
                .unwrap()
                .is_none()
        );
        values.push(CellValue::Real(0.5));
        assert!(value(&coded(&values), LogicalType::Int64, None).is_err());
    }

    #[test]
    fn powers_of_ten() {
        assert_eq!(common_power_of_ten([90000, 3990000].into_iter()), 10000);
        assert_eq!(common_power_of_ten([437020, 0].into_iter()), 10);
        assert_eq!(common_power_of_ten([7, 70].into_iter()), 1);
        assert_eq!(common_power_of_ten([0, 0].into_iter()), 1);
        assert_eq!(common_power_of_ten([i64::MIN].into_iter()), 1);
        assert_eq!(divisor_of(0.0001).unwrap(), 10000);
        assert_eq!(divisor_of(1.0).unwrap(), 1);
        assert!(divisor_of(0.3).is_err());
        assert!(divisor_of(2.0).is_err());
        assert!(divisor_of(f64::NAN).is_err());
    }

    #[test]
    fn doubles_with_few_decimals_are_value_encoded() {
        let vals: Vec<CellValue> = (1..=100).map(|i| CellValue::Real(f64::from(i) / 2.5)).collect();
        let a = value_real(&coded(&vals), LogicalType::Double, None)
            .unwrap()
            .unwrap();
        assert_eq!(
            (a.magnitude, a.base_id, a.storage_type),
            (10.0, 1, StorageType::Real)
        );
        assert_eq!(a.by_code.get(1), Some(&3));
        let thirds: Vec<CellValue> = (1..=10).map(|i| CellValue::Real(f64::from(i) / 3.0)).collect();
        assert!(
            value_real(&coded(&thirds), LogicalType::Double, None)
                .unwrap()
                .is_none()
        );
        let p = ValueParams {
            base_id: 13,
            magnitude: 1000.0,
        };
        let sixteenths: Vec<CellValue> = (1..=10).map(|i| CellValue::Real(f64::from(i) / 62.5)).collect();
        let a = value_real(&coded(&sixteenths), LogicalType::Double, Some(p))
            .unwrap()
            .unwrap();
        assert_eq!(a.by_code.get(1), Some(&3));
        let bad = ValueParams {
            base_id: 0,
            magnitude: 3.0,
        };
        assert!(value_real(&coded(&sixteenths), LogicalType::Double, Some(bad)).is_err());
    }

    /// Regression (G10, engine-written `Value * 1E+15`): Magnitude 10^-12 with the engine's
    /// BaseId re-encodes to the engine's ids; values that are not multiples are refused.
    #[test]
    fn doubles_scaled_down_by_a_negative_power_of_ten() {
        let vals: Vec<CellValue> = (1..=5000).map(|i| CellValue::Real(f64::from(i) * 1e15)).collect();
        let p = ValueParams {
            base_id: 997,
            magnitude: 1e-12,
        };
        let a = value_real(&coded(&vals), LogicalType::Double, Some(p))
            .unwrap()
            .unwrap();
        assert_eq!(a.by_code.get(1), Some(&3));
        assert_eq!(a.by_code.last(), Some(&4_999_003));
        assert!(value_real(&coded(&[CellValue::Real(1.5e12)]), LogicalType::Double, Some(p)).is_err());
        assert!(value_real(&coded(&[CellValue::Real(0.5)]), LogicalType::Double, Some(p)).is_err());
        let p16 = ValueParams {
            base_id: 0,
            magnitude: 1e-16,
        };
        assert!(value_real(&coded(&vals), LogicalType::Double, Some(p16)).is_err());
        // Without parameters the encoder does not pick a negative power: hash encoding.
        assert!(
            value_real(&coded(&vals), LogicalType::Double, None)
                .unwrap()
                .is_none()
        );
    }

    /// The segments of a partition from the ids its column has are those of its rows encoded with the
    /// column's dictionary, or its parameters.
    #[test]
    fn rows_encoded_with_the_columns_ids_are_those_of_its_dictionary() {
        use super::super::{EncodingRequest, ValueParams, encode_coded, encode_rows};
        let mut seed = 0xA5A5_1234_u64;
        let mut below = |n: u64| {
            seed = seed.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E);
            (seed >> 33) % n
        };
        for round in 0..200 {
            let (rows, distinct) = (below(900), 1 + below(400));
            let runs = 1 + below(90);
            let mut last = CellValue::Null;
            let column: Vec<CellValue> = (0..rows)
                .map(|_| {
                    if below(runs) == 0 {
                        let n = below(distinct);
                        last = match (n % 7, round % 2) {
                            (0, _) => CellValue::Null,
                            (_, 0) => CellValue::Text(format!("t{n}")),
                            _ => CellValue::Int(n as i64 * 3),
                        };
                    }
                    last.clone()
                })
                .collect();
            let column = CodedColumn::from_values(column).unwrap();
            let logical = [LogicalType::String, LogicalType::Int64][round % 2];
            let options = EncodeOptions {
                segment_rows: 1 + below(300),
                build_hidx: false,
                ..EncodeOptions::default()
            };
            let whole = encode_coded(&column, logical, &options).unwrap();
            let mut values: Vec<_> = whole.ids.iter().zip(column.distinct()).skip(1).collect();
            values.sort_by_key(|(id, _)| **id);
            let encoding = match whole.stats.kind {
                EncodingKind::Hash => EncodingRequest::Hash,
                _ => EncodingRequest::Value {
                    params: Some(ValueParams {
                        base_id: whole.stats.base_id,
                        magnitude: whole.stats.magnitude,
                    }),
                },
            };
            let as_whole = EncodeOptions {
                encoding,
                dictionary_seed: values.into_iter().map(|(_, v)| v.clone()).collect(),
                ..options.clone()
            };
            let from = below(rows + 1) as usize;
            let n = below(rows - from as u64 + 1) as usize;
            let slice = column.range(from, from + n).unwrap();
            let want = encode_coded(&slice, logical, &as_whole).unwrap();
            let got = encode_rows(&column, (from, n), &whole.ids, whole.stats.kind, &options);
            let got = got.unwrap().unwrap();
            assert_eq!((got.idf, got.idfmeta), (want.idf, want.idfmeta), "round {round}");
            assert_eq!(got.segments, want.stats.segments);
            let past = encode_rows(
                &column,
                (from, rows as usize + 1),
                &whole.ids,
                whole.stats.kind,
                &options,
            );
            assert_eq!(past, Ok(None));
        }
    }
}
