//! A small writer of flat Parquet files, BIcraft's own, for tests and synthetic fixtures (the
//! reader's tests, the M evaluator's, the fuzz seeds). It writes what the reader reads: data
//! pages v1 or v2, an optional dictionary page, the encodings of [`Encoding`] and the codecs of
//! [`Codec`] (Snappy, LZ4 and ZSTD as literal or raw blocks, GZIP through `flate2`). It is not a
//! general-purpose writer and BIcraft does not export Parquet files.

use std::collections::HashMap;
use std::io::Write as _;

use crate::encoding::{Phys, PhysType};
pub use crate::meta::{Logical, Unit};
use crate::thrift::{Writer, ty};

/// How a column's values are encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Plain,
    /// A `PLAIN` dictionary page and `RLE_DICTIONARY` indices.
    Dictionary,
    /// A dictionary of the first half of the chunk's rows, then `PLAIN` pages, as writers go on once
    /// a dictionary is full.
    DictionaryFirst,
    /// `DELTA_BINARY_PACKED` (integers) or `DELTA_LENGTH_BYTE_ARRAY` (byte arrays).
    Delta,
    DeltaByteArray,
    ByteStreamSplit,
    /// `RLE` booleans.
    Rle,
}

/// Page compression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Uncompressed,
    Snappy,
    Gzip,
    Brotli,
    Zstd,
    Lz4Raw,
    Lz4Hadoop,
}

impl Codec {
    pub(crate) fn id(self) -> i32 {
        match self {
            Codec::Uncompressed => crate::codec::UNCOMPRESSED,
            Codec::Snappy => crate::codec::SNAPPY,
            Codec::Gzip => crate::codec::GZIP,
            Codec::Brotli => crate::codec::BROTLI,
            Codec::Zstd => crate::codec::ZSTD,
            Codec::Lz4Raw => crate::codec::LZ4_RAW,
            Codec::Lz4Hadoop => crate::codec::LZ4_HADOOP,
        }
    }

    pub(crate) fn compress(self, data: &[u8]) -> Vec<u8> {
        match self {
            Codec::Uncompressed => data.to_vec(),
            Codec::Snappy => {
                let mut out = Writer::default();
                out.varint(data.len() as u64);
                let mut out = out.out;
                for chunk in data.chunks(65_536) {
                    let n = chunk.len() - 1;
                    out.push(61 << 2);
                    out.extend((n as u16).to_le_bytes());
                    out.extend_from_slice(chunk);
                }
                out
            }
            Codec::Gzip => {
                let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
                let _ = gz.write_all(data);
                gz.finish().unwrap_or_default()
            }
            Codec::Brotli => {
                // uncompressed meta-blocks of 64 KiB at most (RFC 7932, 9.2), the window's size in a
                // bit before the first, and an empty last one
                let mut out = Vec::new();
                for (i, b) in data.chunks(1 << 16).enumerate() {
                    let head = (b.len() as u32 - 1) << 3 | 1 << 19;
                    out.extend(&(head << u32::from(i == 0)).to_le_bytes()[..3]);
                    out.extend_from_slice(b);
                }
                out.push(if data.is_empty() { 6 } else { 3 });
                out
            }
            Codec::Zstd => {
                // a single-segment frame of raw blocks
                let mut out = vec![0x28, 0xb5, 0x2f, 0xfd, 0xe0];
                out.extend((data.len() as u64).to_le_bytes());
                let blocks: Vec<&[u8]> = if data.is_empty() {
                    vec![&[]]
                } else {
                    data.chunks(1 << 16).collect()
                };
                let last = blocks.len() - 1;
                for (i, b) in blocks.iter().enumerate() {
                    let h = ((b.len() as u32) << 3) | u32::from(i == last);
                    out.extend(&h.to_le_bytes()[..3]);
                    out.extend_from_slice(b);
                }
                out
            }
            Codec::Lz4Raw => lz4_literals(data),
            Codec::Lz4Hadoop => {
                let block = lz4_literals(data);
                let mut out = (data.len() as u32).to_be_bytes().to_vec();
                out.extend((block.len() as u32).to_be_bytes());
                out.extend(block);
                out
            }
        }
    }
}

/// One LZ4 block of literals only.
fn lz4_literals(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    let n = data.len();
    if n < 15 {
        out.push((n as u8) << 4);
    } else {
        out.push(0xf0);
        let mut rest = n - 15;
        while rest >= 255 {
            out.push(255);
            rest -= 255;
        }
        out.push(rest as u8);
    }
    out.extend_from_slice(data);
    out
}

/// Bit-packs `values` LSB first at `w` bits each.
pub fn pack(values: &[u64], w: u32) -> Vec<u8> {
    let mut out = vec![0u8; (values.len() * w as usize).div_ceil(8)];
    for (i, v) in values.iter().enumerate() {
        for b in 0..w as usize {
            if (v >> b) & 1 == 1 {
                let bit = i * w as usize + b;
                if let Some(x) = out.get_mut(bit / 8) {
                    *x |= 1 << (bit % 8);
                }
            }
        }
    }
    out
}

fn uleb(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

/// `values` as one bit-packed run of the RLE / bit-packing hybrid.
pub fn hybrid_packed(values: &[u32], w: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let groups = values.len().div_ceil(8);
    uleb(&mut out, ((groups as u64) << 1) | 1);
    let mut padded: Vec<u64> = values.iter().map(|v| u64::from(*v)).collect();
    padded.resize(groups * 8, 0);
    out.extend(pack(&padded, w));
    out
}

/// `DELTA_BINARY_PACKED` of `values` (blocks of 128, 4 miniblocks of 32).
pub fn delta_binary_packed(values: &[i64]) -> Vec<u8> {
    let mut out = Vec::new();
    uleb(&mut out, 128);
    uleb(&mut out, 4);
    uleb(&mut out, values.len() as u64);
    uleb(&mut out, zigzag(values.first().copied().unwrap_or(0)));
    let deltas: Vec<i64> = values.windows(2).map(|w| w[1].wrapping_sub(w[0])).collect();
    for block in deltas.chunks(128) {
        let min = block.iter().copied().min().unwrap_or(0);
        uleb(&mut out, zigzag(min));
        let minis: Vec<Vec<u64>> = block
            .chunks(32)
            .map(|m| m.iter().map(|d| d.wrapping_sub(min) as u64).collect())
            .collect();
        let widths: Vec<u32> = minis
            .iter()
            .map(|m| 64 - m.iter().copied().max().unwrap_or(0).leading_zeros())
            .collect();
        for i in 0..4 {
            out.push(widths.get(i).copied().unwrap_or(0) as u8);
        }
        for (m, w) in minis.iter().zip(&widths) {
            let mut full = m.clone();
            full.resize(32, 0);
            out.extend(pack(&full, *w));
        }
    }
    out
}

/// `DELTA_LENGTH_BYTE_ARRAY` of `values`.
pub fn delta_length(values: &[Vec<u8>]) -> Vec<u8> {
    let mut out = delta_binary_packed(&values.iter().map(|v| v.len() as i64).collect::<Vec<_>>());
    for v in values {
        out.extend_from_slice(v);
    }
    out
}

/// `DELTA_BYTE_ARRAY` of `values`.
pub fn delta_byte_array(values: &[Vec<u8>]) -> Vec<u8> {
    let mut prefixes = Vec::with_capacity(values.len());
    let mut suffixes = Vec::with_capacity(values.len());
    let mut prev: &[u8] = &[];
    for v in values {
        let p = prev.iter().zip(v).take_while(|(a, b)| a == b).count();
        prefixes.push(p as i64);
        suffixes.push(v.get(p..).unwrap_or(&[]).to_vec());
        prev = v;
    }
    let mut out = delta_binary_packed(&prefixes);
    out.extend(delta_length(&suffixes));
    out
}

fn plain(p: &Phys, fixed: bool) -> Vec<u8> {
    let mut out = Vec::new();
    match p {
        Phys::Bool(v) => out = pack(&v.iter().map(|b| u64::from(*b)).collect::<Vec<_>>(), 1),
        Phys::I32(v) => v.iter().for_each(|x| out.extend(x.to_le_bytes())),
        Phys::I64(v) => v.iter().for_each(|x| out.extend(x.to_le_bytes())),
        Phys::I96(v) => v.iter().for_each(|x| out.extend(x)),
        Phys::F32(v) => v.iter().for_each(|x| out.extend(x.to_le_bytes())),
        Phys::F64(v) => v.iter().for_each(|x| out.extend(x.to_le_bytes())),
        Phys::Bytes(v) => v.iter().for_each(|x| {
            if !fixed {
                out.extend((x.len() as u32).to_le_bytes());
            }
            out.extend_from_slice(x);
        }),
    }
    out
}

fn byte_stream_split(p: &Phys) -> Vec<u8> {
    let (n, items): (usize, Vec<Vec<u8>>) = match p {
        Phys::I32(v) => (v.len(), v.iter().map(|x| x.to_le_bytes().to_vec()).collect()),
        Phys::I64(v) => (v.len(), v.iter().map(|x| x.to_le_bytes().to_vec()).collect()),
        Phys::F32(v) => (v.len(), v.iter().map(|x| x.to_le_bytes().to_vec()).collect()),
        Phys::F64(v) => (v.len(), v.iter().map(|x| x.to_le_bytes().to_vec()).collect()),
        Phys::Bytes(v) => (v.len(), v.clone()),
        _ => return plain(p, false),
    };
    let k = items.first().map_or(0, Vec::len);
    let mut out = Vec::with_capacity(n * k);
    for j in 0..k {
        for it in &items {
            out.push(it.get(j).copied().unwrap_or(0));
        }
    }
    out
}

/// The values of `p` at `idx`.
fn select(p: &Phys, idx: &[usize]) -> Phys {
    fn pick<T: Clone>(v: &[T], idx: &[usize]) -> Vec<T> {
        idx.iter().filter_map(|i| v.get(*i).cloned()).collect()
    }
    match p {
        Phys::Bool(v) => Phys::Bool(pick(v, idx)),
        Phys::I32(v) => Phys::I32(pick(v, idx)),
        Phys::I64(v) => Phys::I64(pick(v, idx)),
        Phys::I96(v) => Phys::I96(pick(v, idx)),
        Phys::F32(v) => Phys::F32(pick(v, idx)),
        Phys::F64(v) => Phys::F64(pick(v, idx)),
        Phys::Bytes(v) => Phys::Bytes(pick(v, idx)),
    }
}

/// One value of `p`, PLAIN-encoded (a dictionary key).
fn key(p: &Phys, i: usize) -> Vec<u8> {
    plain(&select(p, &[i]), false)
}

/// A column to write.
#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub phys: PhysType,
    pub optional: bool,
    pub repeated: bool,
    pub converted: Option<i32>,
    pub logical: Option<Logical>,
    /// Scale and precision of a converted `DECIMAL`.
    pub decimal: Option<(i32, i32)>,
    /// One value per row; a null row's slot holds a placeholder.
    pub values: Phys,
    pub valid: Vec<bool>,
    pub encoding: Encoding,
}

impl Column {
    fn new(name: &str, phys: PhysType, values: Phys, valid: Vec<bool>) -> Self {
        Self {
            name: name.into(),
            phys,
            optional: true,
            repeated: false,
            converted: None,
            logical: None,
            decimal: None,
            values,
            valid,
            encoding: Encoding::Plain,
        }
    }

    fn split<T: Clone + Default>(v: Vec<Option<T>>) -> (Vec<T>, Vec<bool>) {
        let valid = v.iter().map(Option::is_some).collect();
        (v.into_iter().map(Option::unwrap_or_default).collect(), valid)
    }

    pub fn boolean(name: &str, v: Vec<Option<bool>>) -> Self {
        let (v, ok) = Self::split(v);
        Self::new(name, PhysType::Boolean, Phys::Bool(v), ok)
    }

    pub fn int32(name: &str, v: Vec<Option<i32>>) -> Self {
        let (v, ok) = Self::split(v);
        Self::new(name, PhysType::Int32, Phys::I32(v), ok)
    }

    pub fn int64(name: &str, v: Vec<Option<i64>>) -> Self {
        let (v, ok) = Self::split(v);
        Self::new(name, PhysType::Int64, Phys::I64(v), ok)
    }

    pub fn int96(name: &str, v: Vec<Option<[u8; 12]>>) -> Self {
        let (v, ok) = Self::split(v);
        Self::new(name, PhysType::Int96, Phys::I96(v), ok)
    }

    pub fn float(name: &str, v: Vec<Option<f32>>) -> Self {
        let (v, ok) = Self::split(v);
        Self::new(name, PhysType::Float, Phys::F32(v), ok)
    }

    pub fn double(name: &str, v: Vec<Option<f64>>) -> Self {
        let (v, ok) = Self::split(v);
        Self::new(name, PhysType::Double, Phys::F64(v), ok)
    }

    pub fn bytes(name: &str, v: Vec<Option<Vec<u8>>>) -> Self {
        let (v, ok) = Self::split(v);
        Self::new(name, PhysType::ByteArray, Phys::Bytes(v), ok)
    }

    /// A `FIXED_LEN_BYTE_ARRAY` column of `len` bytes per value.
    pub fn fixed(name: &str, len: usize, v: Vec<Option<Vec<u8>>>) -> Self {
        let (mut v, ok) = Self::split(v);
        for x in &mut v {
            x.resize(len, 0);
        }
        Self::new(name, PhysType::Fixed(len), Phys::Bytes(v), ok)
    }

    /// A `STRING` column.
    pub fn text(name: &str, v: Vec<Option<&str>>) -> Self {
        Self::bytes(
            name,
            v.into_iter().map(|s| s.map(|s| s.as_bytes().to_vec())).collect(),
        )
        .logical(Logical::String)
    }

    pub fn logical(mut self, l: Logical) -> Self {
        self.logical = Some(l);
        self
    }

    /// A legacy converted type (`ConvertedType` of `parquet.thrift`), without a logical type.
    pub fn converted(mut self, c: i32) -> Self {
        self.converted = Some(c);
        self
    }

    /// A converted `DECIMAL` with its scale and precision.
    pub fn converted_decimal(mut self, scale: i32, precision: i32) -> Self {
        self.converted = Some(5);
        self.decimal = Some((scale, precision));
        self
    }

    /// Every value present (`REQUIRED`).
    pub fn required(mut self) -> Self {
        self.optional = false;
        self
    }

    /// `REPEATED` (which the reader refuses).
    pub fn repeated(mut self) -> Self {
        self.repeated = true;
        self
    }

    pub fn encoding(mut self, e: Encoding) -> Self {
        self.encoding = e;
        self
    }

    fn rows(&self) -> usize {
        self.valid.len()
    }

    fn phys_code(&self) -> i32 {
        match self.phys {
            PhysType::Boolean => 0,
            PhysType::Int32 => 1,
            PhysType::Int64 => 2,
            PhysType::Int96 => 3,
            PhysType::Float => 4,
            PhysType::Double => 5,
            PhysType::ByteArray => 6,
            PhysType::Fixed(_) => 7,
        }
    }
}

/// A file to write.
#[derive(Debug, Clone)]
pub struct File {
    pub columns: Vec<Column>,
    pub codec: Codec,
    /// Data pages v2 instead of v1.
    pub v2: bool,
    /// Rows per row group.
    pub group_rows: usize,
    /// Rows per data page.
    pub page_rows: usize,
    /// A nested group (with one `INT32` child) written after the columns, to test the refusal.
    pub nested_group: Option<String>,
    /// `created_by`, written when set.
    pub created_by: Option<String>,
    /// `key_value_metadata`, written when not empty.
    pub key_value: Vec<(String, Option<String>)>,
}

impl Default for File {
    fn default() -> Self {
        Self::new()
    }
}

impl File {
    pub fn new() -> Self {
        Self {
            columns: Vec::new(),
            codec: Codec::Uncompressed,
            v2: false,
            group_rows: 1 << 20,
            page_rows: 1 << 20,
            nested_group: None,
            created_by: None,
            key_value: Vec::new(),
        }
    }

    pub fn column(mut self, c: Column) -> Self {
        self.columns.push(c);
        self
    }

    pub fn codec(mut self, c: Codec) -> Self {
        self.codec = c;
        self
    }

    pub fn v2(mut self) -> Self {
        self.v2 = true;
        self
    }

    pub fn group_rows(mut self, n: usize) -> Self {
        self.group_rows = n.max(1);
        self
    }

    pub fn page_rows(mut self, n: usize) -> Self {
        self.page_rows = n.max(1);
        self
    }

    pub fn nested_group(mut self, name: &str) -> Self {
        self.nested_group = Some(name.into());
        self
    }

    pub fn created_by(mut self, s: &str) -> Self {
        self.created_by = Some(s.into());
        self
    }

    pub fn key_value(mut self, key: &str, value: Option<&str>) -> Self {
        self.key_value.push((key.into(), value.map(Into::into)));
        self
    }

    fn page_header(&self, ty: i32, unc: usize, comp: usize, inner: impl FnOnce(&mut Writer)) -> Vec<u8> {
        let mut w = Writer::default();
        w.begin();
        w.i32(1, ty);
        w.i32(2, unc as i32);
        w.i32(3, comp as i32);
        inner(&mut w);
        w.end();
        w.out
    }

    /// One column chunk (rows `from..to`): its bytes, whether it starts with a dictionary page,
    /// and its encodings.
    fn chunk(&self, c: &Column, from: usize, to: usize) -> (Vec<u8>, bool, Vec<i32>) {
        let fixed = matches!(c.phys, PhysType::Fixed(_));
        let mut out = Vec::new();
        let mut encodings = vec![crate::encoding::RLE];
        // the rows whose pages hold indices
        let coded = match c.encoding {
            Encoding::Dictionary => to,
            Encoding::DictionaryFirst => {
                let pages = (to - from).div_ceil(self.page_rows) / 2;
                from + pages * self.page_rows
            }
            _ => from,
        };
        let dictionary = matches!(c.encoding, Encoding::Dictionary | Encoding::DictionaryFirst);
        let dict: Option<HashMap<Vec<u8>, u32>> = dictionary.then(|| {
            let mut map = HashMap::new();
            let mut order = Vec::new();
            for i in from..coded {
                if c.valid.get(i) == Some(&true) {
                    let k = key(&c.values, i);
                    if let std::collections::hash_map::Entry::Vacant(e) = map.entry(k) {
                        e.insert(order.len() as u32);
                        order.push(i);
                    }
                }
            }
            let page = plain(&select(&c.values, &order), fixed);
            let body = self.codec.compress(&page);
            out.extend(self.page_header(2, page.len(), body.len(), |w| {
                w.field_struct(7);
                w.i32(1, order.len() as i32);
                w.i32(2, crate::encoding::PLAIN);
                w.end();
            }));
            out.extend(body);
            map
        });
        let mut start = from;
        while start < to {
            let end = (start + self.page_rows).min(to);
            let present: Vec<usize> = (start..end).filter(|i| c.valid.get(*i) == Some(&true)).collect();
            let vals = select(&c.values, &present);
            let (encoding, data) = match (&dict, c.encoding) {
                (Some(map), _) if start < coded => {
                    let idx: Vec<u32> = present
                        .iter()
                        .map(|i| map.get(&key(&c.values, *i)).copied().unwrap_or(0))
                        .collect();
                    let w = 32 - (map.len().saturating_sub(1) as u32).leading_zeros();
                    let mut d = vec![w as u8];
                    d.extend(hybrid_packed(&idx, w));
                    (crate::encoding::RLE_DICTIONARY, d)
                }
                (None, Encoding::Delta) => match &vals {
                    Phys::I32(v) => (
                        crate::encoding::DELTA_BINARY_PACKED,
                        delta_binary_packed(&v.iter().map(|x| i64::from(*x)).collect::<Vec<_>>()),
                    ),
                    Phys::I64(v) => (crate::encoding::DELTA_BINARY_PACKED, delta_binary_packed(v)),
                    Phys::Bytes(v) if c.phys == PhysType::ByteArray => {
                        (crate::encoding::DELTA_LENGTH_BYTE_ARRAY, delta_length(v))
                    }
                    other => (crate::encoding::PLAIN, plain(other, fixed)),
                },
                (None, Encoding::DeltaByteArray) => match &vals {
                    Phys::Bytes(v) => (crate::encoding::DELTA_BYTE_ARRAY, delta_byte_array(v)),
                    other => (crate::encoding::PLAIN, plain(other, fixed)),
                },
                (None, Encoding::ByteStreamSplit)
                    if !matches!(c.phys, PhysType::Boolean | PhysType::Int96 | PhysType::ByteArray) =>
                {
                    (crate::encoding::BYTE_STREAM_SPLIT, byte_stream_split(&vals))
                }
                (None, Encoding::Rle) => match &vals {
                    Phys::Bool(v) => {
                        let h = hybrid_packed(&v.iter().map(|b| u32::from(*b)).collect::<Vec<_>>(), 1);
                        let mut d = (h.len() as u32).to_le_bytes().to_vec();
                        d.extend(h);
                        (crate::encoding::RLE, d)
                    }
                    other => (crate::encoding::PLAIN, plain(other, fixed)),
                },
                _ => (crate::encoding::PLAIN, plain(&vals, fixed)),
            };
            if !encodings.contains(&encoding) {
                encodings.push(encoding);
            }
            let n = end - start;
            let levels: Vec<u32> = (start..end)
                .map(|i| u32::from(c.valid.get(i) == Some(&true)))
                .collect();
            let def = if c.optional {
                hybrid_packed(&levels, 1)
            } else {
                Vec::new()
            };
            let nulls = n - present.len();
            if self.v2 {
                let body = self.codec.compress(&data);
                let mut page = def.clone();
                page.extend(&body);
                out.extend(self.page_header(3, def.len() + data.len(), page.len(), |w| {
                    w.field_struct(8);
                    w.i32(1, n as i32);
                    w.i32(2, nulls as i32);
                    w.i32(3, n as i32);
                    w.i32(4, encoding);
                    w.i32(5, def.len() as i32);
                    w.i32(6, 0);
                    w.bool(7, self.codec != Codec::Uncompressed);
                    w.end();
                }));
                out.extend(page);
            } else {
                let mut page = Vec::new();
                if c.optional {
                    page.extend((def.len() as u32).to_le_bytes());
                    page.extend(&def);
                }
                page.extend(&data);
                let body = self.codec.compress(&page);
                out.extend(self.page_header(0, page.len(), body.len(), |w| {
                    w.field_struct(5);
                    w.i32(1, n as i32);
                    w.i32(2, encoding);
                    w.i32(3, crate::encoding::RLE);
                    w.i32(4, crate::encoding::RLE);
                    w.end();
                }));
                out.extend(body);
            }
            start = end;
        }
        (out, dict.is_some(), encodings)
    }

    fn schema_element(w: &mut Writer, c: &Column) {
        w.begin();
        w.i32(1, c.phys_code());
        if let PhysType::Fixed(l) = c.phys {
            w.i32(2, l as i32);
        }
        w.i32(
            3,
            if c.repeated {
                2
            } else if c.optional {
                1
            } else {
                0
            },
        );
        w.bin(4, c.name.as_bytes());
        if let Some(ct) = c.converted {
            w.i32(6, ct);
        }
        if let Some((s, p)) = c.decimal {
            w.i32(7, s);
            w.i32(8, p);
        }
        if let Some(l) = c.logical {
            w.field_struct(10);
            let unit = |w: &mut Writer, u: Unit| {
                w.field_struct(2);
                w.field_struct(match u {
                    Unit::Millis => 1,
                    Unit::Micros => 2,
                    Unit::Nanos => 3,
                });
                w.end();
                w.end();
            };
            match l {
                Logical::Decimal { scale, precision } => {
                    w.field_struct(5);
                    w.i32(1, scale);
                    w.i32(2, precision);
                    w.end();
                }
                Logical::Time { utc, unit: u } | Logical::Timestamp { utc, unit: u } => {
                    w.field_struct(if matches!(l, Logical::Time { .. }) { 7 } else { 8 });
                    w.bool(1, utc);
                    unit(w, u);
                    w.end();
                }
                Logical::Integer { bits, signed } => {
                    w.field_struct(10);
                    w.byte(1, bits as i8);
                    w.bool(2, signed);
                    w.end();
                }
                other => {
                    let id = match other {
                        Logical::String => 1,
                        Logical::Map => 2,
                        Logical::List => 3,
                        Logical::Enum => 4,
                        Logical::Date => 6,
                        Logical::Unknown => 11,
                        Logical::Json => 12,
                        Logical::Bson => 13,
                        Logical::Uuid => 14,
                        Logical::Float16 => 15,
                        Logical::Other(id) => id,
                        _ => 1,
                    };
                    w.field_struct(id);
                    w.end();
                }
            }
            w.end();
        }
        w.end();
    }

    /// The file's bytes.
    pub fn to_bytes(&self) -> Vec<u8> {
        let rows = self.columns.first().map_or(0, Column::rows);
        let mut out = b"PAR1".to_vec();
        let mut groups = Vec::new();
        let mut from = 0;
        while from < rows || (rows == 0 && groups.is_empty()) {
            let to = (from + self.group_rows).min(rows);
            let mut chunks = Vec::new();
            for c in &self.columns {
                let offset = out.len();
                let (bytes, has_dict, encodings) = self.chunk(c, from, to);
                out.extend(&bytes);
                chunks.push((c, offset, bytes.len(), has_dict, encodings));
            }
            groups.push((to - from, chunks));
            from = to;
            if rows == 0 {
                break;
            }
        }
        let mut w = Writer::default();
        w.begin();
        w.i32(1, 1);
        let extra = if self.nested_group.is_some() { 2 } else { 0 };
        w.list(2, ty::STRUCT, self.columns.len() + 1 + extra);
        w.begin();
        w.bin(4, b"schema");
        w.i32(5, (self.columns.len() + usize::from(extra > 0)) as i32);
        w.end();
        for c in &self.columns {
            Self::schema_element(&mut w, c);
        }
        if let Some(g) = &self.nested_group {
            w.begin();
            w.i32(3, 1);
            w.bin(4, g.as_bytes());
            w.i32(5, 1);
            w.end();
            Self::schema_element(&mut w, &Column::int32("x", Vec::new()));
        }
        w.i64(3, rows as i64);
        w.list(4, ty::STRUCT, groups.len());
        for (n, chunks) in &groups {
            w.begin();
            w.list(1, ty::STRUCT, chunks.len());
            for (c, offset, len, has_dict, encodings) in chunks {
                w.begin();
                w.i64(2, *offset as i64);
                w.field_struct(3);
                w.i32(1, c.phys_code());
                w.list(2, ty::I32, encodings.len());
                for e in encodings {
                    w.elem_i32(*e);
                }
                w.list(3, ty::BINARY, 1);
                w.elem_bin(c.name.as_bytes());
                w.i32(4, self.codec.id());
                w.i64(5, *n as i64);
                w.i64(6, *len as i64);
                w.i64(7, *len as i64);
                // the first data page follows the dictionary page: its offset is not needed by
                // the reader, which starts at the dictionary
                w.i64(9, *offset as i64);
                if *has_dict {
                    w.i64(11, *offset as i64);
                }
                w.end();
                w.end();
            }
            w.i64(2, 0);
            w.i64(3, *n as i64);
            w.end();
        }
        if !self.key_value.is_empty() {
            w.list(5, ty::STRUCT, self.key_value.len());
            for (k, v) in &self.key_value {
                w.begin();
                w.bin(1, k.as_bytes());
                if let Some(v) = v {
                    w.bin(2, v.as_bytes());
                }
                w.end();
            }
        }
        if let Some(s) = &self.created_by {
            w.bin(6, s.as_bytes());
        }
        w.end();
        let meta = w.out;
        out.extend(&meta);
        out.extend((meta.len() as u32).to_le_bytes());
        out.extend(b"PAR1");
        out
    }
}
