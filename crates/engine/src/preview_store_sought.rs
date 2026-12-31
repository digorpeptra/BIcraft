//! The code of a text of a large column, looked for among the texts themselves: a slicer on a name names two of ten
//! million. The table that finds any text at once ([`super::CodeIndex`]) decodes and hashes each of them first; here
//! the first characters of each are compared with those looked for, on every thread, and the few that have them are
//! read whole. What was found is kept; past [`MOST`] different texts the table is worth it.
//!
//! Role: find column value (fast-path)

use bicraft_env::seams::Seam;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use bicraft_vertipaq::system::TextStorage;
use bicraft_vertipaq::{FEW_CHARACTERS, TextWanted};

use super::{ColData, Key};

/// Values of a column from which its texts are looked through.
const FROM: Seam = Seam::new("store::sought::FROM", if cfg!(test) { 1 << 6 } else { 1 << 18 }).or(1 << 18);

/// Different texts looked for in a column, most: the table takes the time of some twenty.
pub(crate) const MOST: usize = 16;

/// The same of texts held in memory, a pass over which takes a fortieth of the table's time.
const MOST_IN_PLACE: usize = 40;

/// Texts a thread looks through at a time.
const SHARE: Seam = Seam::new("store::sought::SHARE", if cfg!(test) { 1 << 5 } else { 1 << 14 }).or(1 << 14);

/// The texts looked for in a column, and the code of each; `None`: it has none.
#[derive(Debug, Default)]
pub(crate) struct Sought(Mutex<HashMap<String, Option<u32>>>);

impl ColData {
    /// The first code whose text is `text` as the texts of `keys` are told apart. `None`: not told so (few values, other
    /// than texts of the file, a language whose texts are alike in more than case, many looked for already).
    pub fn code_of_text(&self, text: &str, keys: &TextStorage) -> Option<Option<u32>> {
        self.look_for(&[text], keys)?;
        let derived = self.derived.get();
        let held = derived.sought.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.get(text).copied()
    }

    /// [`ColData::look_for`] among texts held in memory: their bytes are compared where they are, on every thread; `fold`: the
    /// case of ASCII letters left out.
    fn look_in_place(&self, texts: &[&str], fold: bool) -> Option<()> {
        let derived = self.derived.get();
        let held = || derived.sought.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut wanted: Vec<&str> = Vec::new();
        {
            let held = held();
            for text in texts {
                if !held.contains_key(*text) && !wanted.contains(text) {
                    wanted.push(text);
                }
            }
            if held.len().saturating_add(wanted.len()) > MOST_IN_PLACE {
                return None;
            }
        }
        if wanted.is_empty() {
            return Some(());
        }
        let find: Vec<TextWanted<'_>> = wanted.iter().map(|t| TextWanted::new(t, !fold)).collect();
        let n = self.values.len();
        // (the first code of each among these)
        let shares = bicraft_scan::pool::map(n.div_ceil(SHARE.get()), |i| {
            let from = i.saturating_mul(SHARE.get());
            let mut found = vec![None; find.len()];
            for code in from..from.saturating_add(SHARE.get()).min(n) {
                let Some(text) = self.values.text_in_place(code) else {
                    continue;
                };
                for (find, found) in find.iter().zip(&mut found) {
                    if found.is_none() && find.is(text.as_bytes()) {
                        *found = Some(code);
                    }
                }
            }
            found
        })?;
        let first = |at: usize| shares.iter().find_map(|s| s.get(at).copied().flatten());
        let told = (wanted.iter().enumerate())
            .map(|(at, text)| Some((text.to_string(), first(at).map(u32::try_from).transpose().ok()?)));
        let told = told.collect::<Option<Vec<_>>>()?;
        held().extend(told);
        bicraft_env::timings::mark("column: texts looked for in memory");
        Some(())
    }

    /// Looks for the codes of `texts` in one pass over the column, for [`ColData::code_of_text`] to give. `None`: not
    /// looked for so.
    pub fn look_for(&self, texts: &[&str], keys: &TextStorage) -> Option<()> {
        let n = self.values.len_at_most();
        let fold = keys.by_bytes().filter(|_| n >= FROM.get())?;
        if self.values.in_place() && self.values.texts() {
            return self.look_in_place(texts, fold);
        }
        let derived = self.derived.get();
        let sought = || derived.sought.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut wanted: Vec<(&str, &[u8], Key)> = Vec::new();
        let held = sought();
        for text in texts {
            if held.contains_key(*text) || wanted.iter().any(|w| w.0 == *text) {
                continue;
            }
            // (letters that are not ASCII are alike as they are alone: the characters before them are compared)
            let ascii = text.bytes().take_while(u8::is_ascii).take(FEW_CHARACTERS);
            let start = text.as_bytes().get(..ascii.count())?;
            if start.is_empty() || held.len().saturating_add(wanted.len()) >= MOST {
                return None;
            }
            wanted.push((*text, start, Key::Related(keys.equivalence_key(text))));
        }
        drop(held);
        if wanted.is_empty() {
            return Some(());
        }
        if !self.values.texts() || !self.values.by_parts() {
            return None;
        }
        let n = self.values.len();
        // (the first code of each wanted among these)
        let share = |i: usize| -> Option<Vec<Option<usize>>> {
            let from = i.saturating_mul(SHARE.get());
            let codes = from..from.saturating_add(SHARE.get()).min(n);
            let read = self.values.decoded(codes.clone(), Some(FEW_CHARACTERS))?;
            let mut found = vec![None; wanted.len()];
            for (k, code) in codes.enumerate() {
                let own = read.text(k).unwrap_or_default().as_bytes();
                for ((_, start, key), found) in wanted.iter().zip(&mut found) {
                    let some = start.len().min(own.len());
                    let same = some > 0
                        && own
                            .get(..some)
                            .zip(start.get(..some))
                            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
                    if same
                        && found.is_none()
                        && self
                            .values
                            .with(code, |v| Key::related(v, keys).as_ref() == Some(key))
                    {
                        *found = Some(code);
                    }
                }
            }
            Some(found)
        };
        let shares = bicraft_scan::pool::map(n.div_ceil(SHARE.get()), share)?;
        let shares = shares.into_iter().collect::<Option<Vec<_>>>()?;
        let mut told = Vec::with_capacity(wanted.len());
        for (at, (text, ..)) in wanted.iter().enumerate() {
            let code = shares.iter().find_map(|s| s.get(at).copied().flatten());
            told.push((text.to_string(), code.map(u32::try_from).transpose().ok()?));
        }
        sought().extend(told);
        bicraft_env::timings::mark("column: texts looked for");
        Some(())
    }

    /// As a column nobody looked in.
    #[cfg(test)]
    pub fn forget_sought(&self) {
        let derived = self.derived.get();
        derived
            .sought
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

#[cfg(test)]
mod tests {
    use bicraft_vertipaq::{CellValue, GrowingColumn, Rows, TextRows};

    use super::super::CodeIndex;
    use super::*;

    /// A text looked for among those in memory has the code that the table of all of them gives, however its letters are written,
    /// in a language that tells a case apart or not; past enough different ones the table is asked.
    #[test]
    fn a_text_in_memory_has_the_code_of_the_table() {
        let mut rows = TextRows::with_capacity(3_000);
        for i in 0..3_000 {
            match i % 5 {
                0 => rows.push_blank(),
                1 => assert!(rows.push(&format!("É{i}"))),
                2 if i < 10 => assert!(rows.push("")),
                _ => assert!(rows.push(&format!("Order n° {i}"))),
            }
        }
        let run = &crate::pbix_struct::on_pool;
        let mut column = GrowingColumn::default();
        column.append_later(Rows::Texts(rows), run).unwrap();
        let column = column.finish(run).unwrap();
        for keys in [TextStorage::for_culture("en-US", false), TextStorage::exact()] {
            let data = ColData::of_loaded(column.clone()).unwrap();
            assert!(data.values.in_place());
            let key = |v: &CellValue| Key::related(v, &keys);
            let index = CodeIndex::new(&data.values, key);
            let texts = [
                "ORDER N° 2998",
                "Order n° 2998",
                "É11",
                "é11",
                "",
                "Order n°",
                "none",
            ];
            let mut found = 0;
            for text in texts {
                let wanted = key(&CellValue::Text(text.into())).unwrap();
                let want = index.code(&data.values, &wanted, key);
                assert_eq!(data.code_of_text(text, &keys), Some(want), "{text}");
                found += usize::from(want.is_some());
            }
            assert!(found >= 3, "{found}");
            let many = (0..60).map(|i| data.code_of_text(&format!("another {i}"), &keys));
            assert!(many.last().unwrap().is_none());
            assert!(
                data.code_of_text("Order n° 2998", &keys).is_some(),
                "what was found is kept"
            );
        }
    }
}
