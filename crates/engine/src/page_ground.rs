//! What the picture of a page's ground was laid from: Power BI repeats no image over a page, so a mosaic or a
//! small motif is stored as one picture of the page's size. The settings and the image it was made from are kept
//! in the picture's own PNG, in a chunk every reader leaves aside (<https://www.w3.org/TR/png-3/#5Chunk-naming-conventions>:
//! ancillary, private, lost when a program edits the pixels), so that another size or colour of the page lays it again
//! and the page's format window shows its settings.
//!
//! Role: edit page png

use serde_json::{Value, json};

/// The name of the chunk.
const CHUNK: &[u8; 4] = b"bcGR";
/// A PNG's signature and its first chunk, `IHDR`.
const HEAD: usize = 8 + 25;
/// Largest image kept beside the picture made of it.
const MAX_SOURCE: usize = 4 << 20;
/// Longest text of the settings.
const MAX_TEXT: usize = 64 << 10;

/// What a picture was laid from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Laid {
    /// A small motif; otherwise a mosaic.
    pub motif: bool,
    /// `background_mosaic` or `background_motif`, as the command takes it.
    pub settings: Value,
    /// The image laid; empty for an icon.
    pub source: Vec<u8>,
    /// The name the image came with.
    pub name: String,
}

impl Laid {
    /// The parameter of `page.format` that lays it.
    pub(crate) fn param(&self) -> &'static str {
        if self.motif { "motif" } else { "mosaic" }
    }

    /// `png` with what it was laid from; as it is when the image is too large to keep.
    pub(crate) fn beside(&self, png: Vec<u8>) -> Vec<u8> {
        let text = json!({"lay": self.param(), "settings": self.settings, "name": self.name}).to_string();
        let (Ok(long), Some((head, rest))) = (u32::try_from(text.len()), png.split_at_checked(HEAD)) else {
            return png;
        };
        if self.source.len() > MAX_SOURCE || text.len() > MAX_TEXT {
            return png;
        }
        let mut body = CHUNK.to_vec();
        body.extend(long.to_be_bytes());
        body.extend(text.as_bytes());
        body.extend(&self.source);
        let Ok(size) = u32::try_from(body.len().saturating_sub(CHUNK.len())) else {
            return png;
        };
        let sum = crc32fast::hash(&body);
        let mut out = Vec::with_capacity(png.len().saturating_add(body.len()).saturating_add(8));
        out.extend(head);
        out.extend(size.to_be_bytes());
        out.extend(body);
        out.extend(sum.to_be_bytes());
        out.extend(rest);
        out
    }

    /// What `png` (untrusted) says it was laid from.
    pub(crate) fn of(png: &[u8]) -> Option<Laid> {
        let four = |b: &[u8]| Some(u32::from_be_bytes(b.get(..4)?.try_into().ok()?) as usize);
        let rest = png
            .strip_prefix(b"\x89PNG\r\n\x1a\n")?
            .get(HEAD.checked_sub(8)?..)?;
        let long = four(rest)?;
        let body = rest.get(4..)?.strip_prefix(CHUNK)?.get(..long)?;
        let text = four(body)?;
        let (text, source) = body.get(4..)?.split_at_checked(text)?;
        if text.len() > MAX_TEXT || source.len() > MAX_SOURCE {
            return None;
        }
        let v: Value = serde_json::from_slice(text).ok()?;
        Some(Laid {
            motif: match v.get("lay")?.as_str()? {
                "motif" => true,
                "mosaic" => false,
                _ => return None,
            },
            settings: v.get("settings")?.clone(),
            source: source.to_vec(),
            name: v.get("name")?.as_str()?.chars().take(200).collect(),
        })
    }
}
