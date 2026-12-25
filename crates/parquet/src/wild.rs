//! Copies of a decompressed page, made in whole words that may run past their end: the bytes after it
//! are written later, or are the room kept at the end of the buffer.
//!
//! Role: copy page (fast-path)

/// The bytes past its end a copy may write.
pub(crate) const SPARE: usize = 16;

/// `spare` as a buffer of `size` bytes and `room` more; `None` when it cannot be held.
pub(crate) fn buffer(mut spare: Vec<u8>, size: usize, room: usize) -> Option<Vec<u8>> {
    let all = size.checked_add(room)?;
    spare.try_reserve_exact(all.saturating_sub(spare.len())).ok()?;
    spare.resize(all, 0);
    Some(spare)
}

/// Writes at `to` the `len` bytes that start `back` before it, which may run into the ones written:
/// where they end. `None` when they start before the buffer, or when it has not [`SPARE`] bytes after
/// them.
#[inline(always)]
pub(crate) fn repeat(out: &mut [u8], to: usize, back: usize, len: usize) -> Option<usize> {
    let from = to.checked_sub(back)?;
    let end = to.checked_add(len)?;
    if back == 0 || end.checked_add(SPARE)? > out.len() {
        return None;
    }
    if back >= 16 {
        let (mut from, mut at) = (from, to);
        loop {
            let word = *out.get(from..)?.first_chunk::<16>()?;
            *out.get_mut(at..)?.first_chunk_mut::<16>()? = word;
            from += 16;
            at += 16;
            if at >= end {
                return Some(end);
            }
        }
    }
    if back >= 8 {
        let (mut from, mut at) = (from, to);
        loop {
            let word = *out.get(from..)?.first_chunk::<8>()?;
            *out.get_mut(at..)?.first_chunk_mut::<8>()? = word;
            from += 8;
            at += 8;
            if at >= end {
                return Some(end);
            }
        }
    }
    // what is written repeats every `back` bytes: the first word is made, then steps of the most whole
    // repeats a word holds are taken
    let seen = *out.get(from..)?.first_chunk::<8>()?;
    let mut word = [0u8; 8];
    for (i, b) in word.iter_mut().enumerate() {
        *b = *seen.get(i % back)?;
    }
    let step = 8 / back * back;
    let mut at = to;
    while at < end {
        *out.get_mut(at..)?.first_chunk_mut::<8>()? = word;
        at += step;
    }
    Some(end)
}

/// Writes at `to` the `len` bytes of `from` at `at`: where they end. `None` when one of the two has not
/// [`SPARE`] bytes after them.
#[inline(always)]
pub(crate) fn append(out: &mut [u8], to: usize, from: &[u8], at: usize, len: usize) -> Option<usize> {
    let end = to.checked_add(len)?;
    if end.checked_add(SPARE)? > out.len() || at.checked_add(len)?.checked_add(SPARE)? > from.len() {
        return None;
    }
    if len <= 16 {
        *out.get_mut(to..)?.first_chunk_mut::<16>()? = *from.get(at..)?.first_chunk::<16>()?;
    } else {
        out.get_mut(to..end)?.copy_from_slice(from.get(at..at + len)?);
    }
    Some(end)
}
