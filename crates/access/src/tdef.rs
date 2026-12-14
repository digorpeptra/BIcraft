//! Table definitions: the definition pages of a table, its column descriptors and names, and the
//! usage map of the pages it owns (`docs/formats/access.md`, *Table definitions*).
//!
//! Role: parse access schema

use crate::page::{self, Pages, TABLE_DEF_PAGE, u16_at, u32_at};
use crate::{Result, malformed};

/// A column's type as the table definition gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    /// Yes/No: kept in the row's null mask.
    Bool,
    Byte,
    /// Integer (16 bits).
    Int16,
    /// Long Integer (32 bits), also the type of autonumbers.
    Int32,
    /// Large Number (64 bits).
    Int64,
    Single,
    Double,
    Currency,
    DateTime,
    Guid,
    /// Decimal with its precision and scale.
    Decimal {
        precision: u8,
        scale: u8,
    },
    /// Short text (at most 255 characters).
    Text,
    /// Long text (memo).
    Memo,
    /// Binary (at most 255 bytes).
    Binary,
    /// OLE object.
    Ole,
    /// Attachment or multi-value field (the key of rows in a hidden table).
    Complex,
    /// Date/Time Extended.
    ExtendedDateTime,
    /// Another type code.
    Unknown(u8),
}

impl ColumnType {
    fn from_code(code: u8, precision: u8, scale: u8) -> Self {
        match code {
            0x01 => ColumnType::Bool,
            0x02 => ColumnType::Byte,
            0x03 => ColumnType::Int16,
            0x04 => ColumnType::Int32,
            0x05 => ColumnType::Currency,
            0x06 => ColumnType::Single,
            0x07 => ColumnType::Double,
            0x08 => ColumnType::DateTime,
            0x09 => ColumnType::Binary,
            0x0A => ColumnType::Text,
            0x0B => ColumnType::Ole,
            0x0C => ColumnType::Memo,
            0x0F => ColumnType::Guid,
            0x10 => ColumnType::Decimal { precision, scale },
            0x12 => ColumnType::Complex,
            0x13 => ColumnType::Int64,
            0x14 => ColumnType::ExtendedDateTime,
            c => ColumnType::Unknown(c),
        }
    }

    /// The bytes a fixed-length column of this type takes in a row.
    pub(crate) fn fixed_size(self) -> Option<usize> {
        Some(match self {
            ColumnType::Byte => 1,
            ColumnType::Int16 => 2,
            ColumnType::Int32 | ColumnType::Single | ColumnType::Complex => 4,
            ColumnType::Int64 | ColumnType::Double | ColumnType::Currency | ColumnType::DateTime => 8,
            ColumnType::Guid => 16,
            ColumnType::Decimal { .. } => 17,
            ColumnType::ExtendedDateTime => 42,
            _ => return None,
        })
    }
}

/// A column descriptor.
#[derive(Debug, Clone)]
pub(crate) struct ColumnDef {
    pub name: String,
    pub ty: ColumnType,
    /// The column's bit in a row's null mask.
    pub number: usize,
    /// Its place in a row's table of variable-length offsets.
    pub var_index: usize,
    /// Where its value starts in a row's fixed-length part.
    pub fixed_offset: usize,
    /// Whether its value sits in the row's fixed-length part.
    pub fixed: bool,
    /// The declared length (for fixed columns of an unknown type).
    pub length: usize,
}

/// A table definition.
#[derive(Debug, Clone)]
pub(crate) struct TableDef {
    /// The definition's first page (data pages name it).
    pub page: u32,
    /// In the definition's order (the order Access shows them in).
    pub columns: Vec<ColumnDef>,
    /// The pages the table owns.
    pub owned: Vec<u32>,
}

const OFFSET_NEXT_PAGE: usize = 4;
const OFFSET_NUM_COLS: usize = 45;
const OFFSET_NUM_REAL_INDEXES: usize = 51;
const OFFSET_OWNED_PAGES: usize = 55;
const OFFSET_INDEX_DEFS: usize = 63;
const INDEX_DEF_SIZE: usize = 12;
const COLUMN_DEF_SIZE: usize = 25;
/// Flags of a column descriptor (byte 15).
const FIXED_LENGTH: u8 = 0x01;

/// The definition's bytes: its first page whole, then each continuation page after its 8-byte
/// header.
fn definition_bytes(pages: &Pages<'_>, first: u32) -> Result<Vec<u8>> {
    let p = pages.get(first)?;
    if p.first() != Some(&TABLE_DEF_PAGE) {
        return malformed(format!("page {first} is not a table definition"));
    }
    let mut out = p.to_vec();
    let mut next = u32_at(p, OFFSET_NEXT_PAGE).unwrap_or_default();
    let mut seen = 1usize;
    while next != 0 {
        seen += 1;
        if seen > pages.count() {
            return malformed("a table definition's pages point to each other");
        }
        let p = pages.get(next)?;
        if p.first() != Some(&TABLE_DEF_PAGE) {
            return malformed(format!("page {next} is not a table definition"));
        }
        out.extend_from_slice(p.get(8..).unwrap_or_default());
        next = u32_at(p, OFFSET_NEXT_PAGE).unwrap_or_default();
    }
    Ok(out)
}

/// Reads the definition of the table whose first definition page is `first`.
pub(crate) fn read(pages: &Pages<'_>, first: u32) -> Result<TableDef> {
    let b = definition_bytes(pages, first)?;
    let short = || malformed("a table definition is shorter than its columns");
    let (Some(num_cols), Some(real_indexes)) =
        (u16_at(&b, OFFSET_NUM_COLS), u32_at(&b, OFFSET_NUM_REAL_INDEXES))
    else {
        return short();
    };
    let num_cols = num_cols as usize;
    // each index takes 12 bytes: more than the definition holds is broken
    let Some(cols_at) = (real_indexes as usize)
        .checked_mul(INDEX_DEF_SIZE)
        .and_then(|n| n.checked_add(OFFSET_INDEX_DEFS))
        .filter(|n| *n <= b.len())
    else {
        return short();
    };
    let Some(mut name_at) = num_cols
        .checked_mul(COLUMN_DEF_SIZE)
        .and_then(|n| n.checked_add(cols_at))
        .filter(|n| *n <= b.len())
    else {
        return short();
    };
    let mut columns = Vec::with_capacity(num_cols);
    for i in 0..num_cols {
        let d = cols_at + i * COLUMN_DEF_SIZE;
        let Some(desc) = b.get(d..d + COLUMN_DEF_SIZE) else {
            return short();
        };
        let byte = |at: usize| desc.get(at).copied().unwrap_or_default();
        let word = |at: usize| u16_at(desc, at).unwrap_or_default() as usize;
        let Some(len) = u16_at(&b, name_at).map(usize::from) else {
            return short();
        };
        let Some(name) = b.get(name_at + 2..name_at + 2 + len) else {
            return short();
        };
        name_at += 2 + len;
        columns.push(ColumnDef {
            name: crate::row::utf16(name),
            ty: ColumnType::from_code(byte(0), byte(11), byte(12)),
            number: word(5),
            var_index: word(7),
            fixed_offset: word(21),
            fixed: byte(15) & FIXED_LENGTH != 0,
            length: word(23),
        });
    }
    let Some(owned_at) = page::row_pointer(&b, OFFSET_OWNED_PAGES) else {
        return short();
    };
    let owned = pages.usage_map(owned_at)?;
    Ok(TableDef {
        page: first,
        columns,
        owned,
    })
}
