//! CESU-8, the text encoding of SAP HANA's protocol (statements, names, text values): UTF-8
//! except that a character outside the Basic Multilingual Plane is written as its two UTF-16
//! surrogates, each in three bytes. Text that is valid UTF-8 reads as it is; four-byte UTF-8
//! sequences are accepted too.
//!
//! Role: convert text

/// The CESU-8 bytes of `text`.
pub fn encode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        if u32::from(c) <= 0xFFFF {
            let mut b = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
        } else {
            let mut units = [0u16; 2];
            for u in c.encode_utf16(&mut units).iter() {
                let u = u32::from(*u);
                out.push(0xE0 | ((u >> 12) & 0x0F) as u8);
                out.push(0x80 | ((u >> 6) & 0x3F) as u8);
                out.push(0x80 | (u & 0x3F) as u8);
            }
        }
    }
    out
}

/// The text of CESU-8 bytes; an unpaired surrogate becomes U+FFFD.
pub fn decode(bytes: &[u8]) -> Result<String, String> {
    if let Ok(t) = std::str::from_utf8(bytes) {
        return Ok(t.to_string());
    }
    let mut units: Vec<u16> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    let cont = |j: usize| -> Result<u32, String> {
        match bytes.get(j) {
            Some(b) if b & 0xC0 == 0x80 => Ok(u32::from(b & 0x3F)),
            _ => Err("a CESU-8 sequence ends early".to_string()),
        }
    };
    while let Some(&b) = bytes.get(i) {
        match b {
            0x00..=0x7F => {
                units.push(u16::from(b));
                i += 1;
            }
            0xC0..=0xDF => {
                let u = (u32::from(b & 0x1F) << 6) | cont(i + 1)?;
                units.push(u16::try_from(u).map_err(|_| "a bad CESU-8 sequence")?);
                i += 2;
            }
            0xE0..=0xEF => {
                let u = (u32::from(b & 0x0F) << 12) | (cont(i + 1)? << 6) | cont(i + 2)?;
                units.push(u16::try_from(u).map_err(|_| "a bad CESU-8 sequence")?);
                i += 3;
            }
            0xF0..=0xF4 => {
                let cp =
                    (u32::from(b & 0x07) << 18) | (cont(i + 1)? << 12) | (cont(i + 2)? << 6) | cont(i + 3)?;
                let c = char::from_u32(cp).ok_or("a bad four-byte sequence")?;
                let mut two = [0u16; 2];
                units.extend_from_slice(c.encode_utf16(&mut two));
                i += 4;
            }
            _ => return Err(format!("a byte 0x{b:02X} that does not start a CESU-8 sequence")),
        }
    }
    Ok(String::from_utf16_lossy(&units))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supplementary_characters_are_written_as_surrogates_and_read_back() {
        let text = "Zoë 😀 ok";
        let b = encode(text);
        // the emoji as two three-byte surrogates, not one four-byte sequence
        assert!(b.windows(3).any(|w| w == [0xED, 0xA0, 0xBD]));
        assert!(std::str::from_utf8(&b).is_err());
        assert_eq!(decode(&b).unwrap(), text);
        assert_eq!(decode(text.as_bytes()).unwrap(), text);
        for bad in [&[0xE0u8, 0x80][..], &[0xFF], &[0xC3]] {
            assert!(decode(bad).is_err(), "{bad:?}");
        }
        assert_eq!(decode(&[0xED, 0xA0, 0xBD]).unwrap(), "\u{FFFD}");
    }
}
