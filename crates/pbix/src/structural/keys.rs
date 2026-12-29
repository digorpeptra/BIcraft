//! The keys of a relationship's ends, read where they are while its index is made: the numbers in the `.dictionary`
//! just written, set aside or not, or from their data ids alone, the texts in their pool. Listed as cells, those of
//! two columns of ten million values took a gigabyte.
//!
//! Role: read vertipaq value (streaming)

use super::{
    Arc, CellRef, CellValue, CodedColumn, ColumnEncoding, Dictionary, FIRST_DATA_ID, FileBytes, FromKeys,
    LogicalType, NULL_DATA_ID, NumberPlaces, TextPool, ToRows, convert, ids_to_values,
};

/// Data ids told by one word of [`Among::Value`].
const WORD: usize = 64;

/// Values a thread reads at once: whole words of ids.
const READ: usize = if cfg!(test) { WORD } else { 256 * WORD };

/// Every distinct data id of a column with its value (blank: id 2).
#[derive(Debug, Clone)]
pub(super) struct Keys {
    /// Whether some row is blank.
    blank: bool,
    among: Among,
}

#[derive(Debug, Clone)]
enum Among {
    /// Nothing asks for them.
    None,
    Cells(Arc<Vec<(u32, CellValue)>>),
    /// Numbers in their `.dictionary` file, that of the first data id first.
    File(FileBytes, NumberPlaces, LogicalType),
    /// The values of a stored column's dictionary, that of the first data id first.
    Dictionary(Arc<Dictionary>, ColumnEncoding),
    /// Numbers their ids tell: a bit for each id there is.
    Value(Arc<Vec<u64>>, ColumnEncoding),
    /// Texts, that of the first data id first.
    Texts(Arc<TextPool>),
}

impl Keys {
    pub(super) fn none() -> Keys {
        Keys {
            blank: false,
            among: Among::None,
        }
    }

    pub(super) fn of_cells(entries: Vec<(u32, CellValue)>) -> Keys {
        Keys {
            blank: entries.iter().any(|(_, v)| matches!(v, CellValue::Null)),
            among: Among::Cells(Arc::new(entries)),
        }
    }

    pub(super) fn of_texts(texts: Arc<TextPool>, blank: bool) -> Keys {
        let among = Among::Texts(texts);
        Keys { blank, among }
    }

    /// The numbers of the `.dictionary` `file` of a column of `logical` type; `None`: they are not to be read there.
    pub(super) fn of_file(file: &FileBytes, logical: LogicalType, blank: bool) -> Option<Keys> {
        let head = file.read_range(0..NumberPlaces::HEAD.min(file.len())).ok()?;
        let places = NumberPlaces::of(&head, file.len())?;
        let among = Among::File(file.clone(), places, logical);
        Some(Keys { blank, among })
    }

    pub(super) fn of_dictionary(values: Dictionary, encoding: ColumnEncoding, blank: bool) -> Keys {
        let among = Among::Dictionary(Arc::new(values), encoding);
        Keys { blank, among }
    }

    /// The numbers of a value-encoded column whose rows have the data ids `ids`, each once or more.
    pub(super) fn of_ids(ids: impl Iterator<Item = u32>, encoding: ColumnEncoding) -> Keys {
        let (mut there, mut blank) = (Vec::<u64>::new(), false);
        for id in ids {
            if id == NULL_DATA_ID {
                blank = true;
                continue;
            }
            let (word, bit) = (id as usize / WORD, id as usize % WORD);
            if word >= there.len() {
                there.resize(word.saturating_add(1), 0);
            }
            if let Some(w) = there.get_mut(word) {
                *w |= 1 << bit;
            }
        }
        there.shrink_to_fit();
        let among = Among::Value(Arc::new(there), encoding);
        Keys { blank, among }
    }

    /// Whether the column stores doubles: a whole number given to it is stored as the nearest one.
    pub(super) fn doubles(&self) -> bool {
        let mut first = None;
        for part in 0..self.parts() {
            let read = self.read(part, &mut |_, v| {
                if !matches!(v, CellRef::Null) {
                    first.get_or_insert(matches!(v, CellRef::Real(_)));
                }
            });
            if first.is_some() || read.is_err() {
                break;
            }
        }
        first.unwrap_or(false)
    }

    pub(super) fn has_blank(&self) -> bool {
        self.blank
    }

    /// Bytes of memory they take beside the column's files, about.
    pub(super) fn heap_bytes(&self) -> usize {
        match &self.among {
            Among::None | Among::File(..) => 0,
            Among::Cells(entries) => entries.iter().fold(0usize, |n, (_, v)| {
                let text = if let CellValue::Text(t) = v { t.len() } else { 0 };
                n.saturating_add(size_of::<(u32, CellValue)>())
                    .saturating_add(text)
            }),
            Among::Dictionary(values, _) => values.len().saturating_mul(8),
            Among::Value(there, _) => there.len().saturating_mul(8),
            Among::Texts(texts) => texts.heap_bytes(),
        }
    }

    /// How many values there are to go through, or words of ids.
    fn len(&self) -> usize {
        match &self.among {
            Among::None => 0,
            Among::Cells(entries) => entries.len(),
            Among::File(_, places, _) => places.count(),
            Among::Dictionary(values, _) => values.len(),
            Among::Value(there, _) => there.len().saturating_mul(WORD),
            Among::Texts(texts) => texts.len(),
        }
    }
}

/// The data id of the value at `place` of a dictionary.
fn id_at(place: usize) -> Result<u32, String> {
    let id = u32::try_from(place)
        .ok()
        .and_then(|p| p.checked_add(FIRST_DATA_ID));
    id.ok_or_else(|| "too many distinct values".into())
}

impl FromKeys for Keys {
    fn parts(&self) -> usize {
        match self.among {
            // (the one that says so)
            Among::None => 1,
            _ => self.len().div_ceil(READ),
        }
    }

    fn read(&self, part: usize, each: &mut dyn FnMut(u32, CellRef<'_>)) -> Result<(), String> {
        let from = part.saturating_mul(READ);
        let to = from.saturating_add(READ).min(self.len());
        let mut decoded = |ids: &[u32], dictionary: Option<&Dictionary>, encoding: ColumnEncoding| {
            let values = ids_to_values(ids, dictionary, encoding).map_err(|e| e.to_string())?;
            ids.iter().zip(&values).for_each(|(id, v)| each(*id, v.into()));
            Ok(())
        };
        match &self.among {
            Among::None => Err("the values of this column were not kept".into()),
            Among::Cells(entries) => {
                let some = entries.get(from..to).unwrap_or_default();
                some.iter().for_each(|(id, v)| each(*id, v.into()));
                Ok(())
            }
            Among::File(file, places, logical) => {
                let range = places.bytes(from..to).ok_or("a dictionary is too short")?;
                let bytes = file.read_range(range).map_err(|e| e.to_string())?;
                for (v, place) in places.values(&bytes).zip(from..) {
                    each(id_at(place)?, (&convert(v, Some(*logical))).into());
                }
                Ok(())
            }
            Among::Dictionary(values, encoding) => {
                let ids: Vec<u32> = (from..to).map(id_at).collect::<Result<_, _>>()?;
                decoded(&ids, Some(values), *encoding)
            }
            Among::Value(there, encoding) => {
                let words = there.get(from / WORD..to / WORD).unwrap_or_default();
                let mut ids = Vec::new();
                for (word, at) in words.iter().zip((from..).step_by(WORD)) {
                    let mut left = *word;
                    while left != 0 {
                        let id = at.saturating_add(left.trailing_zeros() as usize);
                        ids.extend(u32::try_from(id));
                        left &= left.wrapping_sub(1);
                    }
                }
                decoded(&ids, None, *encoding)
            }
            Among::Texts(texts) => {
                for place in from..to {
                    each(
                        id_at(place)?,
                        texts.get(place).map_or(CellRef::Null, CellRef::Text),
                    );
                }
                Ok(())
            }
        }
    }

    fn count_and_last(&self) -> (usize, u32) {
        let blank = if self.blank { NULL_DATA_ID } else { 0 };
        let of_dictionary = |n: usize| (n, n.checked_sub(1).and_then(|p| id_at(p).ok()).unwrap_or(blank));
        match &self.among {
            Among::Cells(entries) => entries.as_slice().count_and_last(),
            Among::Value(there, _) => {
                let count = there
                    .iter()
                    .fold(0usize, |n, w| n.saturating_add(w.count_ones() as usize));
                let last = there.iter().rposition(|w| *w != 0).and_then(|word| {
                    let bit = WORD
                        .checked_sub(1)?
                        .checked_sub(there.get(word)?.leading_zeros() as usize)?;
                    u32::try_from(word.saturating_mul(WORD).saturating_add(bit)).ok()
                });
                (count, last.unwrap_or(blank))
            }
            _ => of_dictionary(self.len()),
        }
    }
}

/// The rows of a column whose values are all different and none of them blank: its distinct values are its rows.
#[derive(Debug, Clone, Copy)]
pub(super) struct UniqueRows<'c>(pub(super) &'c CodedColumn);

impl ToRows for UniqueRows<'_> {
    fn rows(&self) -> usize {
        self.0.len()
    }

    #[inline]
    fn value(&self, row: usize) -> CellRef<'_> {
        let code = u32::try_from(row).ok().and_then(|r| r.checked_add(1));
        code.and_then(|c| self.0.value(c)).unwrap_or(CellRef::Null)
    }
}
