//! Text encodings. Several PBIX parts (`Report/Layout`, `DataModelSchema`, `Version`, …) are
//! UTF-16LE, usually without a BOM; PBIP/PBIR files are UTF-8.

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16LeBom,
}

impl Encoding {
    fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 | Encoding::Utf8Bom => "UTF-8",
            Encoding::Utf16Le | Encoding::Utf16LeBom => "UTF-16LE",
        }
    }
}

/// Decodes a text part, detecting its encoding. Without a BOM, UTF-16LE is recognised by its first
/// character (the JSON, XML and version texts of these parts start in ASCII: a byte, then a NUL, the
/// pattern of RFC 4627 section 3), else by NUL bytes in odd positions.
pub fn decode_text(part: &str, bytes: &[u8]) -> Result<(String, Encoding)> {
    let enc = detect(bytes);
    let body = match enc {
        Encoding::Utf8 | Encoding::Utf16Le => bytes,
        Encoding::Utf8Bom => bytes.get(3..).unwrap_or_default(),
        Encoding::Utf16LeBom => bytes.get(2..).unwrap_or_default(),
    };
    let text = match enc {
        Encoding::Utf8 | Encoding::Utf8Bom => String::from_utf8(body.to_vec()).ok(),
        Encoding::Utf16Le | Encoding::Utf16LeBom => {
            if body.len() % 2 != 0 {
                None
            } else {
                let units: Vec<u16> = body
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                String::from_utf16(&units).ok()
            }
        }
    };
    text.map(|t| (t, enc))
        .ok_or_else(|| Error::BadText(part.to_string(), enc.name()))
}

/// Encodes text in the given encoding (the inverse of [`decode_text`]).
pub fn encode_text(text: &str, enc: Encoding) -> Vec<u8> {
    match enc {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => [&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat(),
        Encoding::Utf16Le | Encoding::Utf16LeBom => {
            let mut out = Vec::with_capacity(text.len().saturating_mul(2).saturating_add(2));
            if enc == Encoding::Utf16LeBom {
                out.extend_from_slice(&[0xFF, 0xFE]);
            }
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out
        }
    }
}

/// Whether a file of a Copilot or verified-answers container (package parts `Copilot/…` and
/// `VerifiedAnswers/…`, project files `<Name>.SemanticModel/Copilot/…`) is text: the `.json` and
/// `.md` files, except the raw resource packages (`pbix-package.md` §2, "Copilot containers").
/// Text files are UTF-16LE without BOM in a package and UTF-8 without BOM in a project.
pub fn is_container_text(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    (lower.ends_with(".json") || lower.ends_with(".md"))
        && !lower.split('/').any(|seg| seg == "resourcepackages")
}

/// A container text file from its package form (UTF-16LE) to its project form (UTF-8, no BOM);
/// `None` when the bytes are not valid UTF-16LE text.
pub fn container_text_to_project(bytes: &[u8]) -> Option<Vec<u8>> {
    let body = bytes.strip_prefix(&[0xFF, 0xFE][..]).unwrap_or(bytes);
    if !body.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = body
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16(&units).ok().map(String::into_bytes)
}

/// A container text file from its project form (UTF-8) to its package form (UTF-16LE, no BOM);
/// `None` when the bytes are not valid UTF-8.
pub fn container_text_to_package(bytes: &[u8]) -> Option<Vec<u8>> {
    let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(bytes);
    std::str::from_utf8(body)
        .ok()
        .map(|t| encode_text(t, Encoding::Utf16Le))
}

fn detect(bytes: &[u8]) -> Encoding {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Encoding::Utf8Bom;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Encoding::Utf16LeBom;
    }
    if matches!(bytes, [first, 0, ..] if *first != 0) {
        return Encoding::Utf16Le;
    }
    let sample = bytes.get(..bytes.len().min(256)).unwrap_or_default();
    let odd_nuls = sample.iter().skip(1).step_by(2).filter(|b| **b == 0).count();
    let pairs = sample.len() / 2;
    if pairs > 0 && odd_nuls * 2 >= pairs {
        Encoding::Utf16Le
    } else {
        Encoding::Utf8
    }
}

/// Most comparisons an XML parser may make over the attributes and the namespaces of a text.
const MAX_XML_WORK: usize = 250_000_000;

/// Whether an XML text can be parsed in a time in keeping with its size. The parser compares
/// each attribute of a tag with the others of that tag, and looks each name's prefix up among
/// the namespaces declared around it, so a tag of a hundred thousand attributes, or as many
/// namespaces around as many elements, takes minutes in a file of a few megabytes. The count is
/// made from above: the `=` of each tag, and the `xmlns` of the elements still open.
pub fn xml_fits(text: &str) -> bool {
    let b = text.as_bytes();
    let mut work = 0usize;
    // the namespaces declared by each open element, and by all of them
    let mut open: Vec<usize> = Vec::new();
    let mut declared = 0usize;
    let mut at = 0usize;
    while let Some(from) = b.get(at..).and_then(|r| r.iter().position(|c| *c == b'<')) {
        at = at.saturating_add(from);
        let rest = b.get(at..).unwrap_or_default();
        let skipped = [
            (&b"<!--"[..], "-->"),
            (&b"<![CDATA["[..], "]]>"),
            (&b"<?"[..], "?>"),
        ]
        .iter()
        .find(|(start, _)| rest.starts_with(start))
        .map(|(_, end)| *end);
        if let Some(end) = skipped {
            match text.get(at..).and_then(|r| r.find(end)) {
                Some(n) => at = at.saturating_add(n).saturating_add(end.len()),
                None => break,
            }
            continue;
        }
        // the tag, whose quoted values may hold any other character
        let (mut attributes, mut quote, mut len) = (0usize, None, rest.len());
        for (i, c) in rest.iter().enumerate() {
            match (quote, c) {
                (Some(q), c) if q == c => quote = None,
                (Some(_), _) => {}
                (None, b'"' | b'\'') => quote = Some(c),
                (None, b'=') => attributes = attributes.saturating_add(1),
                (None, b'>') => {
                    len = i.saturating_add(1);
                    break;
                }
                _ => {}
            }
        }
        let tag = rest.get(..len).unwrap_or_default();
        at = at.saturating_add(len);
        if tag.starts_with(b"</") {
            declared = declared.saturating_sub(open.pop().unwrap_or(0));
            continue;
        }
        let own = match attributes {
            0 => 0,
            _ => tag.windows(5).filter(|w| w == b"xmlns").count().min(attributes),
        };
        let names = attributes.saturating_add(1);
        let around = declared.saturating_add(own);
        work = work
            .saturating_add(attributes.saturating_mul(attributes))
            .saturating_add(around.saturating_mul(names));
        if work > MAX_XML_WORK {
            return false;
        }
        if !tag.ends_with(b"/>") {
            open.push(own);
            declared = around;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_text_files_convert_both_ways() {
        assert!(is_container_text("Copilot/settings.json"));
        assert!(is_container_text("Copilot/Instructions/instructions.MD"));
        assert!(!is_container_text(
            "Copilot/VerifiedAnswers/ResourcePackages/x.json"
        ));
        assert!(!is_container_text("Copilot/x.png"));
        let text = "Réponds en français 中文";
        let pkg = container_text_to_package(text.as_bytes()).unwrap();
        assert_eq!(pkg, encode_text(text, Encoding::Utf16Le));
        assert_eq!(container_text_to_project(&pkg).unwrap(), text.as_bytes());
        let bom = [&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat();
        assert_eq!(container_text_to_package(&bom).unwrap(), pkg);
        assert!(container_text_to_project(&[0x41]).is_none());
        assert!(container_text_to_project(&[0x00, 0xD8]).is_none());
        assert!(container_text_to_package(&[0xFF]).is_none());
    }

    #[test]
    fn round_trips_every_encoding() {
        let s = "{\"name\":\"Ventes – Été\"}";
        for enc in [
            Encoding::Utf8,
            Encoding::Utf8Bom,
            Encoding::Utf16Le,
            Encoding::Utf16LeBom,
        ] {
            let bytes = encode_text(s, enc);
            let (back, got) = decode_text("p", &bytes).unwrap();
            assert_eq!(back, s);
            assert_eq!(got, enc);
        }
    }

    /// Found by the generated reports (`crates/pbixwriter/tests/generated.rs`): a UTF-16LE text whose
    /// first characters are mostly not Latin was taken for UTF-8.
    #[test]
    fn utf16_is_recognised_whatever_the_script() {
        for name in ["מכירות", "売上高", "Продажи", "\u{1f600}"] {
            let text = format!("{{\"name\":\"{}\"}}", name.repeat(60));
            for enc in [Encoding::Utf16Le, Encoding::Utf8] {
                assert_eq!(
                    decode_text("p", &encode_text(&text, enc)).unwrap(),
                    (text.clone(), enc)
                );
            }
        }
    }

    #[test]
    fn odd_length_utf16_is_an_error_not_a_panic() {
        assert!(decode_text("p", &[0xFF, 0xFE, 0x41]).is_err());
    }

    #[test]
    fn empty_part_is_empty_utf8() {
        assert_eq!(decode_text("p", &[]).unwrap(), (String::new(), Encoding::Utf8));
    }

    #[test]
    fn xml_of_too_many_attributes_or_namespaces_does_not_fit() {
        let attributes = |n: usize| -> String { (0..n).map(|i| format!("a{i}='1' ")).collect() };
        let spaces = |n: usize| -> String { (0..n).map(|i| format!("xmlns:n{i}='u{i}' ")).collect() };
        assert!(xml_fits(&format!("<r {}/>", attributes(1000))));
        assert!(!xml_fits(&format!("<r {}/>", attributes(100_000))));
        assert!(xml_fits(&format!(
            "<r {}>{}</r>",
            spaces(30),
            "<e/>".repeat(100_000)
        )));
        assert!(!xml_fits(&format!(
            "<r {}>{}</r>",
            spaces(3000),
            "<e/>".repeat(100_000)
        )));
        // each element's own namespace is not around the next ones, whatever comments hold
        let own = "<!-- <x a=\"'--><e xmlns='u' b='>'>t</e><![CDATA[<q ]]><?p <?>".repeat(100_000);
        assert!(xml_fits(&format!("<r>{own}</r>")));
    }
}
