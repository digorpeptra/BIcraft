//! The footer's `FileMetaData` and the page headers, decoded from the Thrift compact protocol
//! (field ids of `parquet.thrift`, apache/parquet-format). Only the fields the reader or
//! [`crate::metadata`] uses are kept; the rest are skipped.

use crate::thrift::Reader;
use crate::{Error, Result};

/// A time or timestamp unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Millis,
    Micros,
    Nanos,
}

/// `LogicalType` (a union: one field set).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Logical {
    String,
    Map,
    List,
    Enum,
    Decimal {
        scale: i32,
        precision: i32,
    },
    Date,
    Time {
        utc: bool,
        unit: Unit,
    },
    Timestamp {
        utc: bool,
        unit: Unit,
    },
    Integer {
        bits: i32,
        signed: bool,
    },
    Unknown,
    Json,
    Bson,
    Uuid,
    Float16,
    /// A logical type this reader does not know (its field id).
    Other(i16),
}

#[derive(Debug, Clone, Default)]
pub struct SchemaElement {
    pub ty: Option<i32>,
    pub type_length: Option<i32>,
    pub repetition: Option<i32>,
    pub name: String,
    pub num_children: Option<i32>,
    pub converted: Option<i32>,
    pub scale: Option<i32>,
    pub precision: Option<i32>,
    /// The number its writer gave the field.
    pub field_id: Option<i32>,
    pub logical: Option<Logical>,
}

#[derive(Debug, Clone, Default)]
pub struct ChunkMeta {
    pub file_path: Option<String>,
    pub ty: i32,
    pub encodings: Vec<i32>,
    pub path_in_schema: Vec<String>,
    pub codec: i32,
    pub num_values: i64,
    pub total_compressed: i64,
    pub total_uncompressed: i64,
    pub data_page_offset: i64,
    pub dictionary_page_offset: Option<i64>,
    pub has_meta: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RowGroup {
    pub columns: Vec<ChunkMeta>,
    pub num_rows: i64,
    pub total_byte_size: i64,
}

#[derive(Debug, Clone, Default)]
pub struct FileMeta {
    pub version: i32,
    pub schema: Vec<SchemaElement>,
    pub num_rows: i64,
    pub row_groups: Vec<RowGroup>,
    pub key_value: Vec<(String, Option<String>)>,
    pub created_by: Option<String>,
}

/// Page types.
pub const DATA_PAGE: i32 = 0;
pub const DICTIONARY_PAGE: i32 = 2;
pub const DATA_PAGE_V2: i32 = 3;

#[derive(Debug, Clone, Default)]
pub struct DataHeader {
    pub num_values: i32,
    pub encoding: i32,
    pub def_encoding: i32,
    pub rep_encoding: i32,
}

#[derive(Debug, Clone, Default)]
pub struct DictHeader {
    pub num_values: i32,
    pub encoding: i32,
}

#[derive(Debug, Clone)]
pub struct V2Header {
    pub num_values: i32,
    pub num_nulls: i32,
    pub encoding: i32,
    pub def_len: i32,
    pub rep_len: i32,
    pub compressed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct PageHeader {
    pub ty: i32,
    pub uncompressed: i32,
    pub compressed: i32,
    pub data: Option<DataHeader>,
    pub dict: Option<DictHeader>,
    pub v2: Option<V2Header>,
}

fn unit(r: &mut Reader, t: u8) -> Result<Unit> {
    let mut u = None;
    r.struct_field(t, |r, id, t| {
        match id {
            1 => u = Some(Unit::Millis),
            2 => u = Some(Unit::Micros),
            3 => u = Some(Unit::Nanos),
            _ => {}
        }
        r.skip(t)
    })?;
    u.ok_or_else(|| Error::Malformed("a time unit without a unit".into()))
}

fn time_like(r: &mut Reader, t: u8) -> Result<(bool, Unit)> {
    let (mut utc, mut u) = (false, None);
    r.struct_field(t, |r, id, t| {
        match id {
            1 => utc = r.bool_field(t)?,
            2 => u = Some(unit(r, t)?),
            _ => r.skip(t)?,
        }
        Ok(())
    })?;
    Ok((
        utc,
        u.ok_or_else(|| Error::Malformed("a time type without a unit".into()))?,
    ))
}

fn logical(r: &mut Reader, t: u8) -> Result<Option<Logical>> {
    let mut out = None;
    r.struct_field(t, |r, id, t| {
        let v = match id {
            5 => {
                let (mut scale, mut precision) = (0, 0);
                r.struct_field(t, |r, id, t| {
                    match id {
                        1 => scale = r.int_field(t)?,
                        2 => precision = r.int_field(t)?,
                        _ => r.skip(t)?,
                    }
                    Ok(())
                })?;
                Logical::Decimal { scale, precision }
            }
            7 | 8 => {
                let (utc, unit) = time_like(r, t)?;
                if id == 7 {
                    Logical::Time { utc, unit }
                } else {
                    Logical::Timestamp { utc, unit }
                }
            }
            10 => {
                let (mut bits, mut signed) = (0, true);
                r.struct_field(t, |r, id, t| {
                    match id {
                        1 => bits = r.int_field(t)?,
                        2 => signed = r.bool_field(t)?,
                        _ => r.skip(t)?,
                    }
                    Ok(())
                })?;
                Logical::Integer { bits, signed }
            }
            _ => {
                r.skip(t)?;
                match id {
                    1 => Logical::String,
                    2 => Logical::Map,
                    3 => Logical::List,
                    4 => Logical::Enum,
                    6 => Logical::Date,
                    11 => Logical::Unknown,
                    12 => Logical::Json,
                    13 => Logical::Bson,
                    14 => Logical::Uuid,
                    15 => Logical::Float16,
                    other => Logical::Other(other),
                }
            }
        };
        out = Some(v);
        Ok(())
    })?;
    Ok(out)
}

fn schema_element(r: &mut Reader, t: u8) -> Result<SchemaElement> {
    let mut e = SchemaElement::default();
    r.struct_elem(t, |r, id, t| {
        match id {
            1 => e.ty = Some(r.int_field(t)?),
            2 => e.type_length = Some(r.int_field(t)?),
            3 => e.repetition = Some(r.int_field(t)?),
            4 => e.name = r.string_field(t)?,
            5 => e.num_children = Some(r.int_field(t)?),
            6 => e.converted = Some(r.int_field(t)?),
            7 => e.scale = Some(r.int_field(t)?),
            8 => e.precision = Some(r.int_field(t)?),
            9 => e.field_id = Some(r.int_field(t)?),
            10 => e.logical = logical(r, t)?,
            _ => r.skip(t)?,
        }
        Ok(())
    })?;
    Ok(e)
}

fn column_meta(r: &mut Reader, t: u8, c: &mut ChunkMeta) -> Result<()> {
    c.has_meta = true;
    r.struct_field(t, |r, id, t| {
        match id {
            1 => c.ty = r.int_field(t)?,
            2 => r.list_field(t, |r, et| {
                c.encodings.push(r.int_field(et)?);
                Ok(())
            })?,
            3 => r.list_field(t, |r, et| {
                c.path_in_schema.push(r.string_field(et)?);
                Ok(())
            })?,
            4 => c.codec = r.int_field(t)?,
            5 => c.num_values = r.i64_field(t)?,
            6 => c.total_uncompressed = r.i64_field(t)?,
            7 => c.total_compressed = r.i64_field(t)?,
            9 => c.data_page_offset = r.i64_field(t)?,
            11 => c.dictionary_page_offset = Some(r.i64_field(t)?),
            _ => r.skip(t)?,
        }
        Ok(())
    })
}

fn row_group(r: &mut Reader, t: u8) -> Result<RowGroup> {
    let mut g = RowGroup::default();
    r.struct_elem(t, |r, id, t| {
        match id {
            1 => r.list_field(t, |r, et| {
                let mut c = ChunkMeta::default();
                r.struct_elem(et, |r, id, t| {
                    match id {
                        1 => c.file_path = Some(r.string_field(t)?),
                        3 => column_meta(r, t, &mut c)?,
                        _ => r.skip(t)?,
                    }
                    Ok(())
                })?;
                g.columns.push(c);
                Ok(())
            })?,
            2 => g.total_byte_size = r.i64_field(t)?,
            3 => g.num_rows = r.i64_field(t)?,
            _ => r.skip(t)?,
        }
        Ok(())
    })?;
    Ok(g)
}

/// Decodes `FileMetaData`.
pub fn file_meta(buf: &[u8]) -> Result<FileMeta> {
    let mut m = FileMeta::default();
    let mut r = Reader::new(buf);
    r.read_struct(|r, id, t| {
        match id {
            1 => m.version = r.int_field(t)?,
            2 => r.list_field(t, |r, et| {
                m.schema.push(schema_element(r, et)?);
                Ok(())
            })?,
            3 => m.num_rows = r.i64_field(t)?,
            4 => r.list_field(t, |r, et| {
                m.row_groups.push(row_group(r, et)?);
                Ok(())
            })?,
            5 => r.list_field(t, |r, et| {
                let (mut key, mut value) = (String::new(), None);
                r.struct_elem(et, |r, id, t| {
                    match id {
                        1 => key = r.string_field(t)?,
                        2 => value = Some(r.string_field(t)?),
                        _ => r.skip(t)?,
                    }
                    Ok(())
                })?;
                m.key_value.push((key, value));
                Ok(())
            })?,
            6 => m.created_by = Some(r.string_field(t)?),
            _ => r.skip(t)?,
        }
        Ok(())
    })?;
    Ok(m)
}

/// Decodes a page header at the start of `buf`; also returns its length in bytes.
pub fn page_header(buf: &[u8]) -> Result<(PageHeader, usize)> {
    let mut h = PageHeader::default();
    let mut r = Reader::new(buf);
    r.read_struct(|r, id, t| {
        match id {
            1 => h.ty = r.int_field(t)?,
            2 => h.uncompressed = r.int_field(t)?,
            3 => h.compressed = r.int_field(t)?,
            5 => {
                let mut d = DataHeader::default();
                r.struct_field(t, |r, id, t| {
                    match id {
                        1 => d.num_values = r.int_field(t)?,
                        2 => d.encoding = r.int_field(t)?,
                        3 => d.def_encoding = r.int_field(t)?,
                        4 => d.rep_encoding = r.int_field(t)?,
                        _ => r.skip(t)?,
                    }
                    Ok(())
                })?;
                h.data = Some(d);
            }
            7 => {
                let mut d = DictHeader::default();
                r.struct_field(t, |r, id, t| {
                    match id {
                        1 => d.num_values = r.int_field(t)?,
                        2 => d.encoding = r.int_field(t)?,
                        _ => r.skip(t)?,
                    }
                    Ok(())
                })?;
                h.dict = Some(d);
            }
            8 => {
                let mut d = V2Header {
                    num_values: 0,
                    num_nulls: 0,
                    encoding: 0,
                    def_len: 0,
                    rep_len: 0,
                    compressed: true,
                };
                r.struct_field(t, |r, id, t| {
                    match id {
                        1 => d.num_values = r.int_field(t)?,
                        2 => d.num_nulls = r.int_field(t)?,
                        4 => d.encoding = r.int_field(t)?,
                        5 => d.def_len = r.int_field(t)?,
                        6 => d.rep_len = r.int_field(t)?,
                        7 => d.compressed = r.bool_field(t)?,
                        _ => r.skip(t)?,
                    }
                    Ok(())
                })?;
                h.v2 = Some(d);
            }
            _ => r.skip(t)?,
        }
        Ok(())
    })?;
    Ok((h, r.position()))
}
