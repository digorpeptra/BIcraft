//! Two faults of the bundled font files, put right in memory (the files stay as their authors
//! published them): the emoji icon font also draws the full-width marks of Chinese and Japanese
//! (`（`, `？`, `％`), narrow and bold among the letters of another face; and the four Selawik faces
//! give `„` a left edge that is not its outline's, so it is drawn a third of its width too far left,
//! against the word before a German quotation.
//!
//! Role: edit font

/// The bytes of a TrueType file, read by offset; `None` past its end.
struct File<'a>(&'a [u8]);

impl File<'_> {
    fn u16(&self, at: usize) -> Option<usize> {
        let b = self.0.get(at..at.checked_add(2)?)?;
        Some(usize::from(u16::from_be_bytes(b.try_into().ok()?)))
    }

    fn u32(&self, at: usize) -> Option<usize> {
        let b = self.0.get(at..at.checked_add(4)?)?;
        usize::try_from(u32::from_be_bytes(b.try_into().ok()?)).ok()
    }

    /// Where table `tag` starts.
    fn table(&self, tag: &[u8; 4]) -> Option<usize> {
        let record = (0..self.u16(4)?)
            .map(|i| 12 + 16 * i)
            .find(|at| self.0.get(*at..at + 4) == Some(tag.as_slice()))?;
        self.u32(record + 8)
    }

    /// Where each `cmap` subtable starts, with its format.
    fn cmaps(&self) -> Option<Vec<(usize, usize)>> {
        let cmap = self.table(b"cmap")?;
        (0..self.u16(cmap.checked_add(2)?)?)
            .map(|i| {
                let at = cmap.checked_add(self.u32(cmap.checked_add(8 + 8 * i)?)?)?;
                Some((at, self.u16(at)?))
            })
            .collect()
    }

    /// The glyph of `c`, a character of the basic plane, by a format 4 subtable.
    fn glyph(&self, c: usize) -> Option<usize> {
        let (at, _) = self.cmaps()?.into_iter().find(|(_, format)| *format == 4)?;
        let runs = self.u16(at.checked_add(6)?)?;
        let ends = at.checked_add(14)?;
        let i = (0..runs / 2).find(|i| self.u16(ends + 2 * i).is_some_and(|end| end >= c))?;
        let starts = ends + runs + 2;
        let start = self.u16(starts + 2 * i)?;
        let delta = self.u16(starts + runs + 2 * i)?;
        let range_at = starts + 2 * runs + 2 * i;
        let id = match self.u16(range_at)? {
            0 => c,
            range => self.u16(range_at + range + 2 * c.checked_sub(start)?)?,
        };
        (start <= c && id != 0).then_some((id + delta) % 0x1_0000)
    }
}

fn put(out: &mut [u8], at: usize, bytes: &[u8]) {
    let to = at.checked_add(bytes.len()).and_then(|end| out.get_mut(at..end));
    if let Some(to) = to {
        to.copy_from_slice(bytes);
    }
}

/// `font` without its characters of the block "Halfwidth and Fullwidth Forms": each run of them in
/// its `cmap` subtables (formats 4 and 12) is moved to U+FFF0, which is no character. A file that
/// does not read is given back as it is.
pub fn without_wide_forms(font: &[u8]) -> Vec<u8> {
    let wide = |c: usize| (0xFF00..=0xFFEF).contains(&c);
    let file = File(font);
    let mut out = font.to_vec();
    let mut mend = || -> Option<()> {
        for (at, format) in file.cmaps()? {
            if format == 4 {
                // the ends of the runs, a word, then their starts
                let runs = file.u16(at.checked_add(6)?)?;
                for i in 0..runs / 2 {
                    let end = at.checked_add(14 + 2 * i)?;
                    let start = end.checked_add(runs + 2)?;
                    if wide(file.u16(start)?) && wide(file.u16(end)?) {
                        put(&mut out, start, &[0xFF, 0xF0]);
                        put(&mut out, end, &[0xFF, 0xF0]);
                    }
                }
            } else if format == 12 {
                for i in 0..file.u32(at.checked_add(12)?)?.min(0x1_0000) {
                    let start = at.checked_add(16 + 12 * i)?;
                    if wide(file.u32(start)?) && wide(file.u32(start.checked_add(4)?)?) {
                        put(&mut out, start, &[0, 0, 0xFF, 0xF0, 0, 0, 0xFF, 0xF0]);
                    }
                }
            }
        }
        Some(())
    };
    match mend() {
        Some(()) => out,
        None => font.to_vec(),
    }
}

/// `font` with the left edge its header gives the outline of `c` set to the glyph's left side
/// bearing: a rasteriser moves the outline by the difference of the two. A file that does not
/// read is given back as it is.
pub fn glyph_at_its_bearing(font: &[u8], c: char) -> Vec<u8> {
    let file = File(font);
    let mut out = font.to_vec();
    let edge = || -> Option<(usize, usize)> {
        let glyph = file.glyph(usize::try_from(u32::from(c)).ok()?)?;
        let long = file.u16(file.table(b"head")?.checked_add(50)?)? == 1;
        let loca = file.table(b"loca")?;
        let from = if long {
            file.u32(loca.checked_add(4 * glyph)?)?
        } else {
            2 * file.u16(loca.checked_add(2 * glyph)?)?
        };
        let measured = file.u16(file.table(b"hhea")?.checked_add(34)?)?;
        let hmtx = file.table(b"hmtx")?;
        // four bytes a glyph, an advance and a bearing, then the bearings alone
        let bearing = match glyph.checked_sub(measured) {
            None => hmtx.checked_add(4 * glyph + 2)?,
            Some(more) => hmtx.checked_add(4 * measured + 2 * more)?,
        };
        Some((file.table(b"glyf")?.checked_add(from)?.checked_add(2)?, bearing))
    };
    if let Some((to, bearing)) = edge()
        && let Some(b) = bearing.checked_add(2).and_then(|end| font.get(bearing..end))
    {
        put(&mut out, to, b);
    }
    out
}

#[cfg(test)]
mod tests {
    use skrifa::instance::{LocationRef, Size};
    use skrifa::outline::{DrawSettings, OutlinePen};
    use skrifa::{FontRef, MetadataProvider};

    use super::*;

    /// The left edge of an outline as it is drawn.
    struct Left(f32);

    impl OutlinePen for Left {
        fn move_to(&mut self, x: f32, _: f32) {
            self.0 = self.0.min(x);
        }
        fn line_to(&mut self, x: f32, _: f32) {
            self.0 = self.0.min(x);
        }
        fn quad_to(&mut self, _: f32, _: f32, x: f32, _: f32) {
            self.0 = self.0.min(x);
        }
        fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, x: f32, _: f32) {
            self.0 = self.0.min(x);
        }
        fn close(&mut self) {}
    }

    /// The „ of a German quotation starts inside its own place, in each of the four faces.
    #[test]
    fn the_german_quotation_mark_stands_in_its_place() {
        let left = |bytes: &[u8]| -> f32 {
            let font = FontRef::new(bytes).unwrap();
            let glyph = font.charmap().map('„').unwrap();
            let mut pen = Left(f32::MAX);
            font.outline_glyphs()
                .get(glyph)
                .unwrap()
                .draw(
                    DrawSettings::unhinted(Size::unscaled(), LocationRef::default()),
                    &mut pen,
                )
                .unwrap();
            pen.0
        };
        for face in [
            crate::SELAWIK_REGULAR,
            crate::SELAWIK_SEMIBOLD,
            crate::SELAWIK_BOLD,
            crate::SELAWIK_LIGHT,
        ] {
            assert!(left(face) < 0.0, "the file is mended: this module can go");
            assert!(left(&glyph_at_its_bearing(face, '„')) >= 0.0);
        }
    }
}
