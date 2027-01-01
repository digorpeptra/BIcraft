//! FSST string decoding: a symbol table of up to 255 symbols of one to eight bytes, read from
//! its serialized form, and codes that each emit a symbol, or code 255 followed by a literal
//! byte (the format of the MIT-licensed FSST library DuckDB vendors in `third_party/fsst`;
//! docs/formats/duckdb.md, *Compressions*).
//!
//! Role: decompress duckdb value

use crate::{Result, corrupt};

/// The format version FSST writes in the high half of its first word.
const FSST_VERSION: u64 = 20_190_218;
/// The escape code: the next byte is a literal.
const ESCAPE: u8 = 255;

/// A decoder: each code's symbol bytes.
pub(crate) struct Decoder {
    symbols: Vec<Vec<u8>>,
}

impl Decoder {
    /// Reads a serialized symbol table: an 8-byte version, a flags byte (bit 0: code 0 is the
    /// terminator `\0`), eight symbol counts by length (index 0 counts 1-byte symbols), then
    /// the symbols, longest first after the 1-byte ones are moved last.
    pub(crate) fn import(buf: &[u8]) -> Result<Decoder> {
        let version = buf
            .get(..8)
            .map(|b| {
                let mut a = [0u8; 8];
                a.copy_from_slice(b);
                u64::from_le_bytes(a)
            })
            .ok_or_else(|| corrupt("an FSST symbol table is cut short"))?;
        if version >> 32 != FSST_VERSION {
            return Err(corrupt("an FSST symbol table of an unknown version"));
        }
        let zero_terminated = buf.get(8).copied().unwrap_or(0) & 1 != 0;
        let mut histo = [0u8; 8];
        histo.copy_from_slice(
            buf.get(9..17)
                .ok_or_else(|| corrupt("an FSST symbol table is cut short"))?,
        );
        let mut symbols: Vec<Vec<u8>> = Vec::new();
        if zero_terminated {
            symbols.push(vec![0]);
            histo[0] = histo[0].saturating_sub(1);
        }
        let mut pos = 17usize;
        for l in 1..=8usize {
            let len = (l & 7) + 1;
            let count = histo.get(l & 7).copied().unwrap_or(0);
            for _ in 0..count {
                if symbols.len() >= usize::from(ESCAPE) {
                    return Err(corrupt("an FSST symbol table holds more than 255 symbols"));
                }
                let sym = buf
                    .get(pos..pos + len)
                    .ok_or_else(|| corrupt("an FSST symbol table is cut short"))?;
                symbols.push(sym.to_vec());
                pos += len;
            }
        }
        Ok(Decoder { symbols })
    }

    /// Decodes one compressed string, refusing output longer than `max`.
    pub(crate) fn decode(&self, codes: &[u8], max: usize) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(codes.len().saturating_mul(2).min(max));
        let mut it = codes.iter();
        while let Some(&code) = it.next() {
            if code == ESCAPE {
                let lit = it
                    .next()
                    .ok_or_else(|| corrupt("an FSST string ends in an escape"))?;
                out.push(*lit);
            } else {
                let sym = self
                    .symbols
                    .get(usize::from(code))
                    .ok_or_else(|| corrupt(format!("an FSST code {code} the symbol table does not hold")))?;
                out.extend_from_slice(sym);
            }
            if out.len() > max {
                return Err(corrupt("an FSST string longer than its block"));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(zero_terminated: bool, histo: [u8; 8], symbols: &[u8]) -> Vec<u8> {
        let mut t = (FSST_VERSION << 32).to_le_bytes().to_vec();
        t.push(u8::from(zero_terminated));
        t.extend_from_slice(&histo);
        t.extend_from_slice(symbols);
        t
    }

    #[test]
    fn codes_emit_symbols_by_length_with_one_byte_symbols_last() {
        // two 2-byte symbols then one 1-byte symbol: codes 0 "ab", 1 "cd", 2 "x"
        let t = table(false, [1, 2, 0, 0, 0, 0, 0, 0], b"abcdx");
        let d = Decoder::import(&t).unwrap();
        assert_eq!(d.decode(&[1, 0, 2, ESCAPE, b'!'], 100).unwrap(), b"cdabx!");
    }

    #[test]
    fn a_zero_terminated_table_puts_the_terminator_at_code_zero() {
        let t = table(true, [2, 1, 0, 0, 0, 0, 0, 0], b"hiz");
        let d = Decoder::import(&t).unwrap();
        assert_eq!(d.decode(&[1, 2, 0], 100).unwrap(), b"hiz\0");
    }

    #[test]
    fn hostile_tables_and_codes_are_refused() {
        assert!(Decoder::import(&[0; 4]).is_err());
        let t = table(false, [255, 255, 0, 0, 0, 0, 0, 0], &[b'a'; 2000]);
        assert!(Decoder::import(&t).is_err());
        let d = Decoder::import(&table(false, [1, 0, 0, 0, 0, 0, 0, 0], b"a")).unwrap();
        assert!(d.decode(&[7], 100).is_err());
        assert!(d.decode(&[ESCAPE], 100).is_err());
        assert!(d.decode(&[0; 10], 5).is_err());
    }
}
