//! The code of a value of a column, found by the value's key: a table of codes alone, in which a
//! code found is checked against the value the column holds. A map that holds the keys takes over
//! two hundred bytes for each of ten million names; this one takes six to twelve for each, however
//! long they are.
//! Role: index column value

use std::hash::{BuildHasher, RandomState};

use super::{Key, Values};

/// Bits of a place that hold a code when the column has `values` values; the others hold some of
/// the bits of its key's hash, so that another value's code is seldom looked at.
fn code_bits(values: usize) -> u32 {
    (usize::BITS - values.leading_zeros()).clamp(1, u32::BITS)
}

/// The codes of a column's values by key; of values that share a key, the first one's.
#[derive(Debug)]
pub(crate) struct CodeIndex {
    /// A code and some bits of its key's hash; 0: free. The code of the blank, 0, is not there.
    places: Vec<u32>,
    code_bits: u32,
    hasher: RandomState,
    /// Different keys.
    keys: usize,
}

impl CodeIndex {
    /// Places for `values` values: a power of two, at most two thirds of them taken.
    fn places_for(values: usize) -> usize {
        values.saturating_add(values / 2).max(4).next_power_of_two()
    }

    /// Bytes the index of `values` values takes.
    pub fn bytes_for(values: usize) -> usize {
        Self::places_for(values).saturating_mul(4)
    }

    /// Bytes held for `values` values while it is made, those it takes included.
    pub fn making_bytes(values: usize) -> usize {
        Self::bytes_for(values).saturating_add(values.saturating_mul(8))
    }

    /// The index of `values`, whose keys `key` gives (`None`: a blank).
    pub fn new(values: &Values, key: impl Fn(&super::CellValue) -> Option<Key> + Sync) -> CodeIndex {
        let hasher = RandomState::new();
        // (0: a blank)
        let hashes: Vec<u64> = values.each(|v| key(v).map_or(0, |k| hasher.hash_one(&k).max(1)));
        let mut index = CodeIndex {
            places: vec![0; Self::places_for(values.len())],
            code_bits: code_bits(values.len()),
            hasher,
            keys: 0,
        };
        for (code, hash) in hashes.iter().enumerate().skip(1) {
            let Some(code) = u32::try_from(code).ok().filter(|_| *hash != 0) else {
                continue;
            };
            let same = |other: u32| {
                hashes.get(other as usize) == Some(hash)
                    && values.with(other as usize, &key) == values.with(code as usize, &key)
            };
            if let Err(free) = index.place(*hash, same)
                && let Some(place) = index.places.get_mut(free)
            {
                *place = code | tag(*hash, index.code_bits);
                index.keys = index.keys.saturating_add(1);
            }
        }
        index
    }

    /// The code `same` accepts among those kept for `hash`, or where one would be kept.
    fn place(&self, hash: u64, same: impl Fn(u32) -> bool) -> Result<u32, usize> {
        let last = self.places.len().saturating_sub(1);
        let (tag, bits) = (tag(hash, self.code_bits), self.code_bits);
        // (some place is always free: at most two thirds are taken)
        let mut at = usize::try_from(hash & u64::from(u32::MAX)).unwrap_or(0) & last;
        loop {
            let place = self.places.get(at).copied().unwrap_or(0);
            if place == 0 {
                return Err(at);
            }
            let code = place & low(bits);
            if place & !low(bits) == tag && same(code) {
                return Ok(code);
            }
            at = at.wrapping_add(1) & last;
        }
    }

    /// The code of the value of `values` whose key, as `key` gives it, is `wanted`.
    pub fn code(
        &self,
        values: &Values,
        wanted: &Key,
        key: impl Fn(&super::CellValue) -> Option<Key>,
    ) -> Option<u32> {
        let same = |code: u32| values.with(code as usize, &key).as_ref() == Some(wanted);
        self.place(self.hasher.hash_one(wanted).max(1), same).ok()
    }

    /// How many different keys the values have.
    pub fn len(&self) -> usize {
        self.keys
    }

    pub fn bytes(&self) -> usize {
        self.places.capacity().saturating_mul(4)
    }
}

/// The lowest `bits` bits.
fn low(bits: u32) -> u32 {
    u32::MAX.checked_shr(u32::BITS.saturating_sub(bits)).unwrap_or(0)
}

/// The bits of `hash` kept above a code of `bits` bits: its highest, its lowest say where.
fn tag(hash: u64, bits: u32) -> u32 {
    u32::try_from(hash >> 32).unwrap_or(0) & !low(bits)
}

#[cfg(test)]
mod tests {
    use bicraft_vertipaq::CellValue;

    use super::super::{Key, Values};
    use super::CodeIndex;

    /// Every value is found at the first code that has its key, and nothing else is.
    #[test]
    fn a_value_is_found_at_the_first_code_of_its_key() {
        for n in [0usize, 1, 5, 1_000, 40_000] {
            let mut cells = vec![CellValue::Null];
            // (each text twice, in another case the second time)
            cells.extend((0..n).map(|i| CellValue::Text(format!("name {i}"))));
            cells.extend((0..n).map(|i| CellValue::Text(format!("NAME {i}"))));
            cells.push(CellValue::Null);
            cells.extend((0..n).map(|i| CellValue::Int(i as i64)));
            let values = Values::from(cells);
            let index = CodeIndex::new(&values, Key::of);
            assert_eq!(index.len(), 2 * n);
            assert!(index.bytes() <= CodeIndex::bytes_for(values.len()));
            let code = |v: &CellValue| index.code(&values, &Key::of(v).unwrap(), Key::of);
            // (all of them: of the most, some share the bits kept of their hash with a value beside them)
            for i in 0..n {
                let text = CellValue::Text(format!("Name {i}"));
                assert_eq!(code(&text), Some(1 + i as u32));
                assert_eq!(code(&CellValue::Text(format!("other {i}"))), None);
                assert_eq!(code(&CellValue::Real(i as f64)), Some((2 * n + 2 + i) as u32));
            }
            assert_eq!(code(&CellValue::Text("another".into())), None);
            assert_eq!(code(&CellValue::Int(-1)), None);
        }
    }
}
