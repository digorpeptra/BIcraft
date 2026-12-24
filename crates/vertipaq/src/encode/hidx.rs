//! `.hidx` writer ([MS-XLDM] §2.3.3), the inverse of [`crate::parse_hash_index`].
//!
//! Desktop's files (value-encoded columns) hold one entry per distinct data id, the blank id 2
//! included when the column has blanks: hash = the data id, key = its rank in ascending id
//! order (so the blank, when present, has key 0), bin = the [MS-XLDM] §2.3.3.1.3
//! multiplicative hash of the id (the top `log2(bins)` bits of `id × 0x12B9B6A5` mod 2^32),
//! entries in key order within a bin, bins of 6 local entries, the statistics flag set with
//! all statistics zero and an empty 8-byte histogram.
//!
//! Bin count (observed on engine-written files of 3 to 1 000 000 entries): the smallest power
//! of two, at least 16, with `entries ≤ 4.5 × bins` (6 locals at a 0.75 load factor). A bin's
//! `count` is the number of entries that hash to it; when it exceeds 6, the extra entries go
//! to the overflow list, bin by bin in bin order (key order within a bin).

use crate::Error;
use crate::idf::NULL_DATA_ID;

const LOCAL_ENTRIES: usize = 6;
const MIN_BINS: usize = 16;
/// Bytes before the bins: the sizes and counts, the statistics and the empty histogram.
const HEADER_SIZE: usize = 101;
const BIN_SIZE: u32 = 16 + 8 * LOCAL_ENTRIES as u32;
/// Multiplier of the [MS-XLDM] §2.3.3.1.3 hash.
const MAGIC: u32 = 0x12B9_B6A5;

/// Bin of `key` in a table of `bins` bins (a power of two, at least 16).
fn bin_of(key: u32, bins: usize) -> usize {
    let bits = bins.trailing_zeros().min(32);
    key.wrapping_mul(MAGIC).checked_shr(32 - bits).unwrap_or(0) as usize
}

/// Bins of a hash index of `records` entries: grow (from 16) while the load is above 4.5.
fn bins_for(records: usize) -> Result<usize, Error> {
    let mut bins = MIN_BINS;
    while records.saturating_mul(2) > bins.saturating_mul(9) {
        if bins >= 1 << 31 {
            return Err(Error::LimitExceeded("hash index too large".into()));
        }
        bins *= 2;
    }
    Ok(bins)
}

/// Builds the hash index of a column's distinct ids: `sorted` (ascending, without the blank id), and
/// the blank's when the column has blanks.
pub(super) fn write(sorted: &[u32], blank: bool) -> Result<Vec<u8>, Error> {
    let too_large = || Error::LimitExceeded("hash index too large".into());
    let records = sorted.len().saturating_add(usize::from(blank));
    let bins = bins_for(records)?;
    // each bin's first entries lie in its place in the file, written as they come
    let table_at = HEADER_SIZE;
    let table_len = bins.checked_mul(BIN_SIZE as usize).ok_or_else(too_large)?;
    let mut out = Vec::with_capacity(table_len.saturating_add(HEADER_SIZE + 8));
    out.extend_from_slice(&(-1i32).to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&BIN_SIZE.to_le_bytes());
    out.extend_from_slice(&(LOCAL_ENTRIES as u32).to_le_bytes());
    out.extend_from_slice(&(bins as u64).to_le_bytes());
    out.extend_from_slice(&(records as i64).to_le_bytes());
    out.extend_from_slice(&((bins - 1) as i64).to_le_bytes());
    out.push(1); // statistics present, all zero
    out.extend_from_slice(&[0u8; 7 * 8]);
    out.extend_from_slice(&8u32.to_le_bytes());
    out.resize(table_at.saturating_add(table_len), 0);
    let mut counts = vec![0u32; bins];
    let mut overflow: Vec<(usize, u32, u32)> = Vec::new();
    let ids = blank
        .then_some(NULL_DATA_ID)
        .into_iter()
        .chain(sorted.iter().copied());
    for (rank, id) in ids.enumerate() {
        let rank = u32::try_from(rank).map_err(|_| too_large())?;
        let bin = bin_of(id, bins);
        let count = counts.get_mut(bin).ok_or_else(too_large)?;
        let k = *count as usize;
        *count = count.checked_add(1).ok_or_else(too_large)?;
        if k >= LOCAL_ENTRIES {
            overflow.push((bin, id, rank));
            continue;
        }
        // a bin: its chain (8 bytes), its count (4), its entries, padding (4)
        let at = table_at + bin * BIN_SIZE as usize + 12 + k * 8;
        if let Some(entry) = out.get_mut(at..at + 8) {
            entry.copy_from_slice(&(u64::from(id) | u64::from(rank) << 32).to_le_bytes());
        }
    }
    let table = out.get_mut(table_at..).unwrap_or_default();
    for (bin, count) in table
        .as_chunks_mut::<{ BIN_SIZE as usize }>()
        .0
        .iter_mut()
        .zip(&counts)
    {
        if let Some(c) = bin.get_mut(8..12) {
            c.copy_from_slice(&count.to_le_bytes());
        }
    }
    // bin by bin, in key order (a stable sort keeps it)
    overflow.sort_by_key(|(bin, ..)| *bin);
    out.extend_from_slice(&(overflow.len() as u64).to_le_bytes());
    for (_, hash, key) in overflow {
        out.extend_from_slice(&hash.to_le_bytes());
        out.extend_from_slice(&key.to_le_bytes());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bins_follow_the_spec_hash() {
        assert_eq!(bin_of(3, 16), 3);
        assert_eq!(bin_of(6, 16), 7);
        assert_eq!(bin_of(14, 16), 0);
        assert!(bin_of(u32::MAX, 1 << 20) < 1 << 20);
    }

    #[test]
    fn bins_grow_at_a_load_of_four_and_a_half() {
        // (entries, bins) pairs of engine-written files
        for (records, bins) in [
            (3, 16),
            (52, 16),
            (13_335, 4096),
            (17_144, 4096),
            (18_183, 4096),
            (18_668, 8192),
            (20_000, 8192),
            (99_991, 32_768),
            (500_001, 131_072),
            (1_000_000, 262_144),
        ] {
            assert_eq!(bins_for(records).unwrap(), bins, "{records} entries");
        }
    }

    #[test]
    fn full_bins_spill_to_the_overflow_list_in_bin_order() {
        // 18 183 ids at a load of 4.44: many bins hold more than 6 entries
        let ids: Vec<u32> = (3..18_186).collect();
        let bytes = write(&ids, false).unwrap();
        let h = crate::parse_hash_index(&bytes).unwrap();
        assert_eq!(h.bin_count, 4096);
        assert!(!h.overflow.is_empty());
        let spilled: u64 = h.bins.iter().map(|b| u64::from(b.count.saturating_sub(6))).sum();
        assert_eq!(spilled, h.overflow.len() as u64);
        let order: Vec<(usize, u32)> = h.overflow.iter().map(|e| (bin_of(e.hash, 4096), e.key)).collect();
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(order, sorted);
        assert_eq!(h.used_entries().count(), 18_183);
    }

    #[test]
    fn parses_back() {
        let ids: Vec<u32> = (3..2000).collect();
        let bytes = write(&ids, true).unwrap();
        let h = crate::parse_hash_index(&bytes).unwrap();
        assert_eq!(h.record_count, 1998, "1997 values and the blank");
        let mut keys: Vec<u32> = h.used_entries().map(|e| e.key).collect();
        keys.sort_unstable();
        assert_eq!(keys, (0..1998).collect::<Vec<_>>());
        assert!(h.used_entries().any(|e| e.hash == 2 && e.key == 0), "blank first");
        assert!(h.bin_count.is_power_of_two() && h.bin_count >= 16);
    }

    /// The index as it was built before, a list per bin: the reference [`write`] must match.
    fn write_by_lists(keys: &[u32]) -> Vec<u8> {
        let bins = bins_for(keys.len()).unwrap();
        let mut table: Vec<Vec<(u32, u32)>> = vec![Vec::new(); bins];
        for (rank, &id) in keys.iter().enumerate() {
            table[bin_of(id, bins)].push((id, rank as u32));
        }
        let mut out = Vec::new();
        for n in [u32::MAX, 8, BIN_SIZE, LOCAL_ENTRIES as u32] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        for n in [bins, keys.len(), bins - 1] {
            out.extend_from_slice(&(n as u64).to_le_bytes());
        }
        out.push(1);
        out.extend_from_slice(&[0u8; 7 * 8]);
        out.extend_from_slice(&8u32.to_le_bytes());
        let entry = |out: &mut Vec<u8>, (hash, key): (u32, u32)| {
            out.extend_from_slice(&hash.to_le_bytes());
            out.extend_from_slice(&key.to_le_bytes());
        };
        for bin in &table {
            out.extend_from_slice(&0u64.to_le_bytes());
            out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            for k in 0..LOCAL_ENTRIES {
                entry(&mut out, bin.get(k).copied().unwrap_or((0, 0)));
            }
            out.extend_from_slice(&0u32.to_le_bytes());
        }
        let overflow: Vec<_> = table.iter().flat_map(|b| b.iter().skip(LOCAL_ENTRIES)).collect();
        out.extend_from_slice(&(overflow.len() as u64).to_le_bytes());
        for e in overflow {
            entry(&mut out, *e);
        }
        out
    }

    #[test]
    fn the_bytes_are_those_of_a_list_per_bin() {
        let mut x = 7u64;
        for round in 0..200u32 {
            let mut random = || {
                x = x
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (x >> 33) as u32
            };
            let n = random() % if round % 20 == 0 { 40_000 } else { 200 };
            // close together, far apart, or in few bins
            let spread = [2 * n + 1, u32::MAX / 2, 64][round as usize % 3];
            let mut ids: Vec<u32> = (0..n).map(|_| 3 + random() % spread).collect();
            ids.sort_unstable();
            ids.dedup();
            assert!(
                write(&ids, false).unwrap() == write_by_lists(&ids),
                "round {round}"
            );
            let blank: Vec<u32> = std::iter::once(NULL_DATA_ID).chain(ids.iter().copied()).collect();
            assert!(
                write(&ids, true).unwrap() == write_by_lists(&blank),
                "round {round}, blank"
            );
        }
    }
}
