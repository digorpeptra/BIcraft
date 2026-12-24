//! The code pages of `char`, `varchar` and `text` values: which one a collation names
//! (`bicraft_data::codepage` reads their characters).
//!
//! Role: map text
//!
//! A TDS collation ([MS-TDS] 2.2.5.1.2) gives an LCID and, for the `SQL_*` collations, a sort
//! order id. The code page of each is what SQL Server documents and answers for its own
//! collations (`fn_helpcollations()`, `COLLATIONPROPERTY(name, 'CodePage')`, read from SQL Server
//! 2022; docs/formats/tds.md, *Code pages*).

/// The code page of a collation: 65001 for the UTF-8 ones, the ANSI code page of the sort order
/// or of the LCID's primary language otherwise. `None`: a language written in two scripts (its
/// code page follows from more than the language) or without an ANSI code page.
pub fn of(collation: [u8; 5]) -> Option<u32> {
    let [a, b, c, d, sort_id] = collation;
    let info = u32::from_le_bytes([a, b, c, d]);
    if info & (1 << 26) != 0 {
        return Some(65001);
    }
    if sort_id != 0 {
        return Some(match sort_id {
            30..=34 => 437,
            40..=44 | 49 | 55..=61 => 850,
            51..=54 | 183..=186 | 210..=219 => 1252,
            81..=96 => 1250,
            105..=108 => 1251,
            113 | 114 | 120 | 122 | 124 => 1253,
            129 | 130 => 1254,
            137 | 138 => 1255,
            145 | 146 => 1256,
            153..=160 => 1257,
            _ => return None,
        });
    }
    Some(match info & 0x3FF {
        0x03
        | 0x06
        | 0x07
        | 0x09..=0x0C
        | 0x0F
        | 0x10
        | 0x13
        | 0x14
        | 0x16
        | 0x17
        | 0x1D
        | 0x21
        | 0x2D
        | 0x2E
        | 0x36..=0x38
        | 0x3B
        | 0x3E
        | 0x41
        | 0x52
        | 0x56
        | 0x5F
        | 0x62
        | 0x7A
        | 0x7C
        | 0x7E
        | 0x83 => 1252,
        0x05 | 0x0E | 0x15 | 0x18 | 0x1B | 0x1C | 0x24 | 0x42 => 1250,
        0x02 | 0x19 | 0x22 | 0x23 | 0x2F | 0x3F | 0x44 | 0x6D | 0x85 => 1251,
        0x08 => 1253,
        0x1F | 0x43 => 1254,
        0x0D => 1255,
        0x01 | 0x20 | 0x29 | 0x80 | 0x8C => 1256,
        0x25..=0x27 => 1257,
        0x2A => 1258,
        0x1E => 874,
        0x11 => 932,
        0x04 => match info & 0xF_FFFF {
            // the simplified script (China, Singapore), then the traditional one
            0x0804 | 0x1004 | 0x2_0804 | 0x2_1004 => 936,
            _ => 950,
        },
        0x12 => 949,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use bicraft_data::codepage::decode;

    use super::*;

    #[test]
    fn a_collation_names_its_code_page_and_its_bytes_read_as_text() {
        // (LCID, sort order), a word in that code page
        for (lcid, sort, bytes, text) in [
            (0x0419u32, 0u8, &b"\xCF\xF0\xE8\xE2\xE5\xF2"[..], "Привет"),
            (0x0405, 0, b"\xE8e\x9Atina", "čeština"),
            (0x0408, 0, b"\xC1\xE8\xDE\xED\xE1", "Αθήνα"),
            (0x040D, 0, b"\xF9\xEC\xE5\xED", "שלום"),
            (0x041E, 0, b"\xE4\xB7\xC2", "ไทย"),
            (0x0409, 42, b"caf\x82", "café"),
            (0x0409, 88, b"\xB3\xF3d\x9F", "łódź"),
        ] {
            let [a, b, c, d] = lcid.to_le_bytes();
            let page = of([a, b, c, d, sort]).unwrap();
            assert_eq!(
                decode(bytes, i64::from(page)).as_deref(),
                Some(text),
                "code page {page}"
            );
        }
        // Western European by its sort order, and a double-byte code page
        assert_eq!(of([0x09, 0x04, 0, 0, 52]), Some(1252));
        assert_eq!(of([0x11, 0x04, 0, 0, 0]), Some(932));
        // Bosnian is written in two scripts
        assert_eq!(of([0x1A, 0x14, 0, 0, 0]), None);
    }
}
