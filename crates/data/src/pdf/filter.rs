//! Stream filters (ISO 32000-1 §7.4): `FlateDecode` with its PNG predictors, `ASCIIHexDecode`,
//! `ASCII85Decode` and `RunLengthDecode`, each output capped. `LZWDecode` and the image filters
//! are refused with their name.
//!
//! Role: decompress pdf

use super::object::{Dict, Obj, get};
use super::{PdfError, R, bad};

/// Applies the filters `names` (with their parameters) to `data`, each output at most `max`
/// bytes.
pub(crate) fn decode(
    mut data: Vec<u8>,
    names: &[Vec<u8>],
    params: &[Option<Dict>],
    max: usize,
) -> R<Vec<u8>> {
    for (i, name) in names.iter().enumerate() {
        let p = params.get(i).and_then(Option::as_ref);
        data = match name.as_slice() {
            b"FlateDecode" | b"Fl" => predict(inflate(&data, max)?, p, max)?,
            b"ASCIIHexDecode" | b"AHx" => ascii_hex(&data)?,
            b"ASCII85Decode" | b"A85" => ascii85(&data, max)?,
            b"RunLengthDecode" | b"RL" => run_length(&data, max)?,
            other => {
                return Err(PdfError::Unsupported(format!(
                    "the stream filter {} is not supported",
                    String::from_utf8_lossy(other)
                )));
            }
        };
    }
    Ok(data)
}

fn too_large<T>(max: usize) -> R<T> {
    Err(PdfError::Limit(format!(
        "a PDF stream decodes to more than {max} bytes"
    )))
}

fn inflate(data: &[u8], max: usize) -> R<Vec<u8>> {
    use miniz_oxide::inflate::{
        TINFLStatus, decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit,
    };
    match decompress_to_vec_zlib_with_limit(data, max) {
        Ok(out) => Ok(out),
        // the data is whole; only its checksum is wrong, as some writers leave it
        Err(e) if e.status == TINFLStatus::Adler32Mismatch => Ok(e.output),
        Err(e) if e.status == TINFLStatus::HasMoreOutput => too_large(max),
        // a raw deflate stream without its zlib header
        Err(_) => match decompress_to_vec_with_limit(data, max) {
            Ok(out) => Ok(out),
            Err(e) if e.status == TINFLStatus::HasMoreOutput => too_large(max),
            Err(_) => bad("a FlateDecode stream does not inflate"),
        },
    }
}

/// The PNG predictors (10–15) of `/DecodeParms`; predictor 1 is none, TIFF's 2 is refused.
fn predict(data: Vec<u8>, p: Option<&Dict>, max: usize) -> R<Vec<u8>> {
    let int = |k: &[u8], d: i64| p.and_then(|p| get(p, k)).and_then(Obj::int).unwrap_or(d);
    let predictor = int(b"Predictor", 1);
    if predictor <= 1 {
        return Ok(data);
    }
    if predictor == 2 {
        return Err(PdfError::Unsupported(
            "the TIFF predictor is not supported".into(),
        ));
    }
    if !(10..=15).contains(&predictor) {
        return bad(format!("predictor {predictor}"));
    }
    let (colors, bits, columns) = (int(b"Colors", 1), int(b"BitsPerComponent", 8), int(b"Columns", 1));
    if !(1..=32).contains(&colors) || ![1, 2, 4, 8, 16].contains(&bits) || !(1..=1 << 20).contains(&columns) {
        return bad("predictor parameters out of range");
    }
    let bits_per_pixel = (colors * bits) as usize;
    let bpp = bits_per_pixel.div_ceil(8);
    let row = (bits_per_pixel * columns as usize).div_ceil(8);
    let mut out = Vec::with_capacity(data.len().min(max));
    let mut prev = vec![0u8; row];
    for chunk in data.chunks(row + 1) {
        let Some((&kind, line)) = chunk.split_first() else {
            break;
        };
        let mut cur = vec![0u8; row];
        for (i, &x) in line.iter().enumerate() {
            let a = if i >= bpp {
                cur.get(i - bpp).copied().unwrap_or(0)
            } else {
                0
            };
            let b = prev.get(i).copied().unwrap_or(0);
            let c = if i >= bpp {
                prev.get(i - bpp).copied().unwrap_or(0)
            } else {
                0
            };
            let v = match kind {
                0 => x,
                1 => x.wrapping_add(a),
                2 => x.wrapping_add(b),
                3 => x.wrapping_add(((u16::from(a) + u16::from(b)) / 2) as u8),
                4 => x.wrapping_add(paeth(a, b, c)),
                _ => return bad(format!("PNG filter type {kind}")),
            };
            if let Some(slot) = cur.get_mut(i) {
                *slot = v;
            }
        }
        let n = line.len().min(row);
        out.extend_from_slice(cur.get(..n).unwrap_or_default());
        if out.len() > max {
            return too_large(max);
        }
        prev = cur;
    }
    Ok(out)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn ascii_hex(data: &[u8]) -> R<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() / 2);
    let mut high: Option<u8> = None;
    for &c in data {
        if c == b'>' {
            break;
        }
        if super::object::is_space(c) {
            continue;
        }
        let v = match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => return bad("ASCIIHexDecode data"),
        };
        match high.take() {
            Some(h) => out.push(h * 16 + v),
            None => high = Some(v),
        }
    }
    if let Some(h) = high {
        out.push(h * 16);
    }
    Ok(out)
}

fn ascii85(data: &[u8], max: usize) -> R<Vec<u8>> {
    let mut out = Vec::new();
    let mut group = [0u32; 5];
    let mut n = 0usize;
    let mut iter = data.iter().copied();
    if data.starts_with(b"<~") {
        iter.nth(1);
    }
    for c in iter {
        match c {
            b'~' => break,
            b'z' if n == 0 => out.extend_from_slice(&[0, 0, 0, 0]),
            b'!'..=b'u' => {
                if let Some(slot) = group.get_mut(n) {
                    *slot = u32::from(c - b'!');
                }
                n += 1;
                if n == 5 {
                    out.extend_from_slice(&a85_word(&group)?);
                    n = 0;
                }
            }
            _ if super::object::is_space(c) => {}
            _ => return bad("ASCII85Decode data"),
        }
        if out.len() > max {
            return too_large(max);
        }
    }
    if n == 1 {
        return bad("ASCII85Decode data ends with one character");
    }
    if n > 1 {
        for slot in group.iter_mut().skip(n) {
            *slot = 84;
        }
        let word = a85_word(&group)?;
        out.extend_from_slice(word.get(..n - 1).unwrap_or_default());
    }
    Ok(out)
}

fn a85_word(g: &[u32; 5]) -> R<[u8; 4]> {
    let v = g.iter().try_fold(0u64, |acc, &d| {
        acc.checked_mul(85).and_then(|a| a.checked_add(u64::from(d)))
    });
    match v.and_then(|v| u32::try_from(v).ok()) {
        Some(v) => Ok(v.to_be_bytes()),
        None => bad("ASCII85Decode group out of range"),
    }
}

fn run_length(data: &[u8], max: usize) -> R<Vec<u8>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while let Some(&len) = data.get(i) {
        i += 1;
        match len {
            128 => break,
            0..=127 => {
                let n = usize::from(len) + 1;
                let Some(run) = data.get(i..i + n) else {
                    return bad("RunLengthDecode data cut");
                };
                out.extend_from_slice(run);
                i += n;
            }
            _ => {
                let Some(&b) = data.get(i) else {
                    return bad("RunLengthDecode data cut");
                };
                out.extend(std::iter::repeat_n(b, 257 - usize::from(len)));
                i += 1;
            }
        }
        if out.len() > max {
            return too_large(max);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(n: &[&str]) -> Vec<Vec<u8>> {
        n.iter().map(|s| s.as_bytes().to_vec()).collect()
    }

    #[test]
    fn filters_decode() {
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(b"hello", 6);
        assert_eq!(
            decode(packed, &names(&["FlateDecode"]), &[], 100).unwrap(),
            b"hello"
        );
        assert_eq!(
            decode(b"68 65 6C6C6>".to_vec(), &names(&["AHx"]), &[], 100).unwrap(),
            b"hell`"
        );
        assert_eq!(
            decode(b"BOu!rDZ~>".to_vec(), &names(&["A85"]), &[], 100).unwrap(),
            b"hello"
        );
        assert_eq!(
            decode(vec![1, b'a', b'b', 254, b'c', 128], &names(&["RL"]), &[], 100).unwrap(),
            b"abccc"
        );
    }

    #[test]
    fn png_up_predictor_adds_the_row_above() {
        let params = vec![
            (b"Predictor".to_vec(), Obj::Int(12)),
            (b"Columns".to_vec(), Obj::Int(2)),
        ];
        let raw = vec![2, 1, 2, 2, 1, 1];
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
        let out = decode(packed, &names(&["FlateDecode"]), &[Some(params)], 100).unwrap();
        assert_eq!(out, vec![1, 2, 2, 3]);
    }

    #[test]
    fn outputs_are_capped_and_unknown_filters_refused() {
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(&[0u8; 10_000], 6);
        assert!(matches!(
            decode(packed, &names(&["FlateDecode"]), &[], 100),
            Err(PdfError::Limit(_))
        ));
        assert!(matches!(
            decode(vec![], &names(&["LZWDecode"]), &[], 100),
            Err(PdfError::Unsupported(_))
        ));
        assert!(decode(vec![1, 2, 3], &names(&["FlateDecode"]), &[], 100).is_err());
    }
}
