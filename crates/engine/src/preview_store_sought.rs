//! The code of a text of a large column, looked for among the texts themselves: a slicer on a name names two of ten
//! million. The table that finds any text at once ([`super::CodeIndex`]) decodes and hashes each of them first; here
//! the first characters of each are compared with those looked for, on every thread, and the few that have them are
//! read whole. What was found is kept; past [`MOST`] different texts the table is worth it.
//!
//! Role: find column value (fast-path)

use bicraft_env::seams::Seam;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use bicraft_vertipaq::system::{Alike, TextStorage};
use bicraft_vertipaq::{FEW_CHARACTERS, TextWanted};

use super::{ColData, DerivedSet, Key};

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

/// What the first characters of a text looked for are compared by.
enum Start<'t> {
    /// Its ASCII characters before any other: letters that are not ASCII are alike as they are alone.
    Bytes(&'t [u8]),
    InLanguage(Alike<'t>),
}

impl<'t> Start<'t> {
    /// `None`: its first characters do not tell it.
    fn of(text: &'t str, keys: &TextStorage) -> Option<Start<'t>> {
        if keys.by_bytes().is_none() {
            let alike = keys.wanted(text)?.into_alike()?;
            return alike.is_told().then_some(Start::InLanguage(alike));
        }
        let ascii = text.bytes().take_while(u8::is_ascii).take(FEW_CHARACTERS);
        let start = text.as_bytes().get(..ascii.count())?;
        (!start.is_empty()).then_some(Start::Bytes(start))
    }

    /// Whether a text that starts with `own`, or is it, may be the one looked for.
    fn may_be_that_of(&self, own: &str) -> bool {
        match self {
            Start::Bytes(start) => {
                let (own, some) = (own.as_bytes(), start.len().min(own.len()));
                let both = own.get(..some).zip(start.get(..some));
                some > 0 && both.is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
            }
            Start::InLanguage(alike) => !own.is_empty() && alike.may_start(own),
        }
    }
}

impl ColData {
    /// The first code whose text is `text` as the texts of `keys` are told apart. `None`: not told so (few values, other
    /// than texts of the file, a text whose first letters do not tell it, many looked for already).
    pub fn code_of_text(&self, text: &str, keys: &TextStorage) -> Option<Option<u32>> {
        let derived = self.derived.get_for(keys);
        self.look_among(&derived, &[text], keys)?;
        let held = derived.sought.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.get(text).copied()
    }

    /// [`ColData::look_for`] among texts held in memory: they are compared where they are, on every thread.
    fn look_in_place(&self, derived: &DerivedSet, texts: &[&str], keys: &TextStorage) -> Option<()> {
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
        let find: Vec<TextWanted<'_>> = wanted.iter().map(|t| keys.wanted(t)).collect::<Option<_>>()?;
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
        self.look_among(&self.derived.get_for(keys), texts, keys)
    }

    /// [`ColData::look_for`], what is found kept in `derived`.
    fn look_among(&self, derived: &DerivedSet, texts: &[&str], keys: &TextStorage) -> Option<()> {
        let n = self.values.len_at_most();
        if n < FROM.get() {
            return None;
        }
        if self.values.in_place() && self.values.texts() {
            return self.look_in_place(derived, texts, keys);
        }
        let sought = || derived.sought.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut wanted: Vec<(&str, Start<'_>, Key)> = Vec::new();
        let held = sought();
        for text in texts {
            if held.contains_key(*text) || wanted.iter().any(|w| w.0 == *text) {
                continue;
            }
            let start = Start::of(text, keys)?;
            if held.len().saturating_add(wanted.len()) >= MOST {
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
                let own = read.text(k).unwrap_or_default();
                for ((_, start, key), found) in wanted.iter().zip(&mut found) {
                    if found.is_none()
                        && start.may_be_that_of(own)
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

    /// How many texts were looked for so.
    #[cfg(test)]
    pub fn sought(&self) -> usize {
        let derived = self.derived.get();
        derived
            .sought
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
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
    use bicraft_scan::pool::Once as _;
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
        for keys in [
            TextStorage::for_culture("en-US", false),
            TextStorage::for_culture("fr-FR", false),
            TextStorage::for_culture("tr-TR", false),
            TextStorage::exact(),
        ] {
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

    /// A question that began before the model's language changed goes on with the one it has: what it looks up is not
    /// found by the questions after it.
    #[test]
    fn a_running_question_keeps_no_text_under_another_language() {
        let mut rows = TextRows::with_capacity(200);
        for i in 0..200 {
            assert!(rows.push(&format!("É{i}")));
        }
        let run = &crate::pbix_struct::on_pool;
        let mut column = GrowingColumn::default();
        column.append_later(Rows::Texts(rows), run).unwrap();
        let data = ColData::of_loaded(column.finish(run).unwrap()).unwrap();
        // (`é7` is `É7` in French, and another text in English)
        let [before, after] = ["en-US", "fr-FR"].map(|c| TextStorage::for_culture(c, false));
        let alone = |keys: &TextStorage| {
            let key = |v: &CellValue| Key::related(v, keys);
            CodeIndex::new(&data.values, key).code(
                &data.values,
                &key(&CellValue::Text("é7".into())).unwrap(),
                key,
            )
        };
        assert_ne!(alone(&before), alone(&after));
        assert_eq!(data.code_of_text("é7", &before), Some(alone(&before)));
        data.derived.leave_language(after);
        let index = |keys: &TextStorage| {
            let key = |v: &CellValue| Key::related(v, keys);
            let held = data.derived.get_for(keys);
            let made = held
                .index
                .once(|| std::sync::Arc::new(CodeIndex::new(&data.values, key)));
            made.code(&data.values, &key(&CellValue::Text("é7".into())).unwrap(), key)
        };
        // the one still running, then a new one
        data.look_for(&["é7"], &before);
        assert_eq!(index(&before), alone(&before));
        assert_eq!(data.code_of_text("é7", &after), Some(alone(&after)));
        assert_eq!(index(&after), alone(&after));
    }
}
