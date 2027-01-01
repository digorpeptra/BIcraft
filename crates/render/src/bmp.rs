//! Windows bitmaps (`.bmp`): the header's size, and the pixels of the forms drawing programs save
//! (1, 4, 8, 16, 24 and 32 bits a pixel, plain, with colour masks or run-length encoded), from the
//! public description of the format
//! (<https://learn.microsoft.com/en-us/windows/win32/gdi/bitmap-storage>). One that holds a JPEG
//! or a PNG, or that OS/2 wrote, is not read. A row the file does not have stays white.
//!
//! Role: decode images

use tiny_skia::{ColorU8, Pixmap};

/// What the header says.
struct Head {
    w: u32,
    h: u32,
    /// The first row is the highest (a height below zero).
    down: bool,
    bits: u16,
    packing: u32,
    /// Where the pixels start, and where the colours do.
    pixels: usize,
    colors: usize,
    used: usize,
    /// The masks of red, green, blue and alpha.
    masks: [u32; 4],
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?))
}

const PLAIN: u32 = 0;
const RUNS8: u32 = 1;
const RUNS4: u32 = 2;
const MASKS: u32 = 3;
const MASKS_ALPHA: u32 = 6;

fn head(b: &[u8]) -> Option<Head> {
    if !b.starts_with(b"BM") {
        return None;
    }
    let size = usize::try_from(u32_at(b, 14)?)
        .ok()
        .filter(|s| (40..=124).contains(s))?;
    let (w, h) = (u32_at(b, 18)? as i32, u32_at(b, 22)? as i32);
    let (bits, packing) = (u16_at(b, 28)?, u32_at(b, 30)?);
    if u16_at(b, 26)? != 1 || w <= 0 || h == 0 {
        return None;
    }
    let fits = match packing {
        PLAIN => matches!(bits, 1 | 4 | 8 | 16 | 24 | 32),
        RUNS8 => bits == 8 && h > 0,
        RUNS4 => bits == 4 && h > 0,
        MASKS | MASKS_ALPHA => matches!(bits, 16 | 32),
        _ => false,
    };
    if !fits {
        return None;
    }
    let mut colors = 14usize.checked_add(size)?;
    let masks = match packing {
        MASKS | MASKS_ALPHA => {
            let alpha = size >= 56 || packing == MASKS_ALPHA;
            // (with the shortest header the masks stand after it)
            if size == 40 {
                colors += if packing == MASKS_ALPHA { 16 } else { 12 };
            }
            [
                u32_at(b, 54)?,
                u32_at(b, 58)?,
                u32_at(b, 62)?,
                if alpha { u32_at(b, 66)? } else { 0 },
            ]
        }
        _ if bits == 16 => [0x7C00, 0x03E0, 0x001F, 0],
        _ => [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0],
    };
    let used = usize::try_from(u32_at(b, 46)?).ok()?;
    let most = if bits <= 8 { 1usize << bits } else { 0 };
    Some(Head {
        w: w as u32,
        h: h.unsigned_abs(),
        down: h < 0,
        bits,
        packing,
        pixels: usize::try_from(u32_at(b, 10)?).ok()?,
        colors,
        used: if used == 0 { most } else { used.min(most) },
        masks,
    })
}

/// The width and height, in pixels.
pub fn size(b: &[u8]) -> Option<(u32, u32)> {
    head(b).map(|h| (h.w, h.h))
}

/// The part of `v` under `mask`, from 0 to 255.
fn part(v: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let most = u64::from(mask >> shift);
    (u64::from((v & mask) >> shift) * 255 / most) as u8
}

/// The picture, whose size the caller has found acceptable.
pub(crate) fn decode(b: &[u8]) -> Option<Pixmap> {
    let d = head(b)?;
    let (w, h) = (usize::try_from(d.w).ok()?, usize::try_from(d.h).ok()?);
    let mut out = Pixmap::new(d.w, d.h)?;
    out.fill(tiny_skia::Color::WHITE);
    let palette: Vec<ColorU8> = (0..d.used)
        .map_while(|i| {
            let c = b.get(d.colors + i * 4..d.colors + i * 4 + 4)?;
            Some(ColorU8::from_rgba(*c.get(2)?, *c.get(1)?, *c.first()?, 255))
        })
        .collect();
    let data = b.get(d.pixels..)?;
    let row_of = |line: usize| if d.down { line } else { h - 1 - line };
    let px = out.pixels_mut();
    if d.packing == RUNS8 || d.packing == RUNS4 {
        runs(data, d.packing == RUNS4, (w, h), |x, line, color| {
            if let (Some(c), Some(p)) = (palette.get(usize::from(color)), px.get_mut(row_of(line) * w + x)) {
                *p = c.premultiply();
            }
        });
        return Some(out);
    }
    let bits = usize::from(d.bits);
    let wide = w.checked_mul(bits)?.div_ceil(32).checked_mul(4)?;
    // (many programs leave the fourth byte of a pixel at 0 and mean it opaque)
    let clear = d.bits == 32
        && d.masks[3] != 0
        && data
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| part(u32::from_le_bytes(*p), d.masks[3]) == 0);
    for (line, row) in data.chunks(wide).take(h).enumerate() {
        for x in 0..w {
            let color = match bits {
                1 | 4 | 8 => row.get(x * bits / 8).and_then(|v| {
                    let at = 8 - bits - (x * bits) % 8;
                    let i = (usize::from(*v) >> at) & ((1 << bits) - 1);
                    palette.get(i).copied()
                }),
                24 => row
                    .get(x * 3..x * 3 + 3)
                    .and_then(|c| Some(ColorU8::from_rgba(*c.get(2)?, *c.get(1)?, *c.first()?, 255))),
                _ => {
                    let v = if bits == 16 {
                        u16_at(row, x * 2).map(u32::from)
                    } else {
                        u32_at(row, x * 4)
                    };
                    v.map(|v| {
                        let [r, g, b, a] = d.masks;
                        let a = if a == 0 || clear { 255 } else { part(v, a) };
                        ColorU8::from_rgba(part(v, r), part(v, g), part(v, b), a)
                    })
                }
            };
            if let (Some(c), Some(p)) = (color, px.get_mut(row_of(line) * w + x)) {
                *p = c.premultiply();
            }
        }
    }
    Some(out)
}

/// Reads run-length encoded pixels (`half`: two to a byte), giving each to `put` with its place from
/// the left and its line from the foot.
fn runs(data: &[u8], half: bool, (w, h): (usize, usize), mut put: impl FnMut(usize, usize, u8)) {
    let (mut x, mut y) = (0usize, 0usize);
    let mut at = 0usize;
    let of = |v: u8, i: usize| match (half, i % 2) {
        (false, _) => v,
        (true, 0) => v >> 4,
        (true, _) => v & 15,
    };
    while y < h {
        let (Some(&n), Some(&v)) = (data.get(at), data.get(at + 1)) else {
            return;
        };
        at += 2;
        if n > 0 {
            for i in 0..usize::from(n) {
                if x < w {
                    put(x, y, of(v, i));
                    x += 1;
                }
            }
            continue;
        }
        match v {
            0 => (x, y) = (0, y + 1),
            1 => return,
            2 => {
                let (Some(&dx), Some(&dy)) = (data.get(at), data.get(at + 1)) else {
                    return;
                };
                at += 2;
                (x, y) = (x + usize::from(dx), y + usize::from(dy));
            }
            n => {
                let n = usize::from(n);
                for i in 0..n {
                    let Some(&v) = data.get(at + if half { i / 2 } else { i }) else {
                        return;
                    };
                    if x < w {
                        put(x, y, of(v, i));
                        x += 1;
                    }
                }
                // (whole pairs of bytes)
                at += if half { n.div_ceil(2) } else { n }.next_multiple_of(2);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of `bits` a pixel: the header, the colours or masks, the rows from the foot.
    fn file(w: i32, h: i32, bits: u16, packing: u32, colors: &[u8], data: &[u8]) -> Vec<u8> {
        let mut b = b"BM\0\0\0\0\0\0\0\0".to_vec();
        b.extend((54 + colors.len() as u32).to_le_bytes());
        b.extend(40u32.to_le_bytes());
        b.extend(w.to_le_bytes());
        b.extend(h.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(bits.to_le_bytes());
        b.extend(packing.to_le_bytes());
        b.extend([0; 12]);
        let used = if bits <= 8 { colors.len() as u32 / 4 } else { 0 };
        b.extend(used.to_le_bytes());
        b.extend([0; 4]);
        b.extend(colors);
        b.extend(data);
        b
    }

    fn pixels(b: &[u8]) -> Vec<[u8; 4]> {
        let p = decode(b).unwrap();
        let of = |c: &tiny_skia::PremultipliedColorU8| [c.red(), c.green(), c.blue(), c.alpha()];
        p.pixels().iter().map(of).collect()
    }

    const R: [u8; 4] = [255, 0, 0, 255];
    const G: [u8; 4] = [0, 255, 0, 255];
    const B: [u8; 4] = [0, 0, 255, 255];
    const W: [u8; 4] = [255, 255, 255, 255];
    /// Red, green, blue, white, as the file writes them.
    const COLORS: [u8; 16] = [0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0];

    /// The same picture, two by two, in every form: red and green over blue and white.
    #[test]
    fn every_form_gives_the_same_picture() {
        let want = [R, G, B, W];
        let rows24 = [255, 0, 0, 255, 255, 255, 0, 0, 0, 0, 255, 0, 255, 0, 0, 0];
        let down24 = [0, 0, 255, 0, 255, 0, 0, 0, 255, 0, 0, 255, 255, 255, 0, 0];
        let wide = |l: [u32; 4]| l.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let masks = [0xFFu32, 0xFF00, 0xFF_0000]
            .iter()
            .flat_map(|m| m.to_le_bytes())
            .collect::<Vec<u8>>();
        let mut short = Vec::new();
        for l in [[0x001Fu16, 0x7FFF], [0x7C00, 0x03E0]] {
            short.extend(l.iter().flat_map(|v| v.to_le_bytes()));
        }
        for (name, b) in [
            ("24", file(2, 2, 24, 0, &[], &rows24)),
            ("from the top", file(2, -2, 24, 0, &[], &down24)),
            (
                "32",
                file(2, 2, 32, 0, &[], &wide([0xFF, 0xFF_FFFF, 0xFF_0000, 0xFF00])),
            ),
            (
                "masks",
                file(2, 2, 32, 3, &masks, &wide([0xFF_0000, 0xFF_FFFF, 0xFF, 0xFF00])),
            ),
            ("16", file(2, 2, 16, 0, &[], &short)),
            ("8", file(2, 2, 8, 0, &COLORS, &[2, 3, 0, 0, 0, 1, 0, 0])),
            ("4", file(2, 2, 4, 0, &COLORS, &[0x23, 0, 0, 0, 0x01, 0, 0, 0])),
            (
                "8 in runs",
                file(2, 2, 8, 1, &COLORS, &[1, 2, 1, 3, 0, 0, 1, 0, 1, 1, 0, 1]),
            ),
            (
                "4 in runs",
                file(2, 2, 4, 2, &COLORS, &[2, 0x23, 0, 0, 2, 0x01, 0, 1]),
            ),
        ] {
            assert_eq!(pixels(&b), want, "{name}");
            assert_eq!(size(&b), Some((2, 2)), "{name}");
        }
        let b = file(3, 1, 8, 1, &COLORS, &[0, 3, 0, 1, 2, 0, 0, 1]);
        assert_eq!(pixels(&b), [R, G, B], "one by one");
        let b = file(3, 1, 8, 1, &COLORS, &[0, 2, 1, 0, 2, 1, 0, 1]);
        assert_eq!(pixels(&b), [W, G, G], "a step aside");
        assert_eq!(pixels(&file(2, 1, 1, 0, &COLORS[..8], &[0x40, 0, 0, 0])), [R, G]);
    }

    #[test]
    fn a_damaged_bitmap_ends_no_program() {
        let good = file(
            5,
            4,
            4,
            2,
            &COLORS,
            &[5, 0x12, 0, 0, 0, 5, 0x12, 0x30, 0x10, 0, 0, 2, 1, 1, 9, 9],
        );
        for i in 0..good.len() {
            let _ = decode(good.get(..i).unwrap());
            for v in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut b = good.clone();
                b[i] = v;
                // (the size is checked before the pixels are read)
                if size(&b).is_some_and(|(w, h)| u64::from(w) * u64::from(h) < 1 << 20) {
                    let _ = decode(&b);
                }
            }
        }
    }
}
