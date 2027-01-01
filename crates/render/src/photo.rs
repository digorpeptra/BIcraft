//! How a photo is held: the orientation its camera wrote beside the pixels (the EXIF tag 0x0112 of
//! a JPEG, <https://www.cipa.jp/std/documents/e/DC-008-2012_E.pdf>), which every browser turns it
//! by, Power BI's among them, and the picture turned so.
//!
//! Role: decode images

use tiny_skia::Pixmap;

/// The orientation of JPEG `b`, 1 (as it is) to 8; 1 when it says none.
pub fn orientation(b: &[u8]) -> u8 {
    of_jpeg(b).filter(|o| (1..=8).contains(o)).unwrap_or(1)
}

/// Whether orientation `o` lays the picture on its side: its width is its height.
pub fn on_its_side(o: u8) -> bool {
    (5..=8).contains(&o)
}

fn of_jpeg(b: &[u8]) -> Option<u8> {
    let mut at = 2usize;
    // the segments before the picture's
    for _ in 0..1_000 {
        let (mark, kind) = (*b.get(at)?, *b.get(at + 1)?);
        if mark != 0xFF {
            return None;
        }
        if kind == 0xFF {
            at += 1;
            continue;
        }
        if matches!(kind, 0xDA | 0xD9) {
            return None;
        }
        let long = usize::from(u16::from_be_bytes([*b.get(at + 2)?, *b.get(at + 3)?]));
        if long < 2 {
            return None;
        }
        let end = at + 2 + long;
        if kind == 0xE1
            && let Some(exif) = b.get(at + 4..end.min(b.len()))?.strip_prefix(b"Exif\0\0")
        {
            return of_exif(exif);
        }
        at = end;
    }
    None
}

/// The orientation among the first directory of a TIFF header.
fn of_exif(t: &[u8]) -> Option<u8> {
    let little = match t.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let two = |i: usize| -> Option<u16> {
        let l = [*t.get(i)?, *t.get(i.checked_add(1)?)?];
        Some(if little {
            u16::from_le_bytes(l)
        } else {
            u16::from_be_bytes(l)
        })
    };
    let four = |i: usize| -> Option<usize> {
        let (a, b) = (usize::from(two(i)?), usize::from(two(i.checked_add(2)?)?));
        Some(if little { b << 16 | a } else { a << 16 | b })
    };
    let first = four(4)?;
    (0..usize::from(two(first)?))
        .map_while(|i| first.checked_add(2 + i * 12))
        .find(|e| two(*e) == Some(0x0112))
        // (one short number, written in the place of its address)
        .filter(|e| two(e + 2) == Some(3))
        .and_then(|e| u8::try_from(two(e + 8)?).ok())
}

/// `img` turned as `orientation` says.
pub(crate) fn upright(img: Pixmap, orientation: u8) -> Option<Pixmap> {
    if !(2..=8).contains(&orientation) {
        return Some(img);
    }
    let (w, h) = (img.width() as usize, img.height() as usize);
    let side = on_its_side(orientation);
    let mut out = if side {
        Pixmap::new(img.height(), img.width())?
    } else {
        Pixmap::new(img.width(), img.height())?
    };
    let wide = if side { h } else { w };
    let src = img.pixels();
    for (i, p) in out.pixels_mut().iter_mut().enumerate() {
        let (x, y) = (i % wide, i / wide);
        // where the pixel shown at (x, y) is stored
        let (sx, sy) = match orientation {
            2 => (w - 1 - x, y),
            3 => (w - 1 - x, h - 1 - y),
            4 => (x, h - 1 - y),
            5 => (y, x),
            6 => (y, h - 1 - x),
            7 => (w - 1 - y, h - 1 - x),
            _ => (w - 1 - y, x),
        };
        if let Some(s) = src.get(sy * w + sx) {
            *p = *s;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JPEG's first segments, the camera's orientation among them.
    fn head(little: bool, orientation: u16) -> Vec<u8> {
        let two = |v: u16| if little { v.to_le_bytes() } else { v.to_be_bytes() };
        let four = |v: u32| if little { v.to_le_bytes() } else { v.to_be_bytes() };
        let mut t: Vec<u8> = if little {
            b"II*\0".to_vec()
        } else {
            b"MM\0*".to_vec()
        };
        t.extend(four(8));
        t.extend(two(2));
        for (tag, v) in [(0x0100, 9), (0x0112, orientation)] {
            t.extend(two(tag));
            t.extend(two(3));
            t.extend(four(1));
            t.extend(two(v));
            t.extend([0, 0]);
        }
        let mut b = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 2, 0xFF, 0xE1];
        b.extend((t.len() as u16 + 8).to_be_bytes());
        b.extend(b"Exif\0\0");
        b.extend(t);
        b.extend([0xFF, 0xDA]);
        b
    }

    #[test]
    fn a_photo_says_how_it_was_held() {
        for o in 1..=8 {
            assert_eq!(orientation(&head(true, o)), o as u8);
            assert_eq!(orientation(&head(false, o)), o as u8);
        }
        assert_eq!(orientation(&head(true, 9)), 1);
        let whole = head(false, 6);
        for i in 0..whole.len() {
            let _ = orientation(&whole[..i]);
            let mut b = whole.clone();
            b[i] = 0xFF;
            let _ = orientation(&b);
        }
    }

    #[test]
    fn each_orientation_puts_the_top_at_the_top() {
        // the letters a b c / d e f, as each way of holding the camera stores them
        let shown = [[1u8, 2, 3], [4, 5, 6]];
        let stored: [(u8, usize, Vec<u8>); 8] = [
            (1, 3, vec![1, 2, 3, 4, 5, 6]),
            (2, 3, vec![3, 2, 1, 6, 5, 4]),
            (3, 3, vec![6, 5, 4, 3, 2, 1]),
            (4, 3, vec![4, 5, 6, 1, 2, 3]),
            (5, 2, vec![1, 4, 2, 5, 3, 6]),
            (6, 2, vec![3, 6, 2, 5, 1, 4]),
            (7, 2, vec![6, 3, 5, 2, 4, 1]),
            (8, 2, vec![4, 1, 5, 2, 6, 3]),
        ];
        for (o, w, l) in stored {
            let mut img = Pixmap::new(w as u32, (l.len() / w) as u32).unwrap();
            for (p, v) in img.pixels_mut().iter_mut().zip(&l) {
                *p = tiny_skia::ColorU8::from_rgba(*v, 0, 0, 255).premultiply();
            }
            let up = upright(img, o).unwrap();
            assert_eq!((up.width(), up.height()), (3, 2), "{o}");
            let got: Vec<u8> = up.pixels().iter().map(|p| p.red()).collect();
            assert_eq!(got, shown.concat(), "{o}");
        }
    }
}
