//! How tall a line of a text box is: Power BI Desktop gives each font's own line, not one height for all.
//! Role: measure font
//!
//! Seen: 14 px of Segoe UI makes lines 18.65 px apart there (2.161.732.0), which is the line its own tables give it,
//! 1.33 times its size. The other fonts' come from their published ascent, descent and gap
//! (`@capsizecss/metrics` 4.5.0, MIT), and Calibri's from the font of its metrics that BIcraft bundles (Carlito).

/// The line of a font of a Windows computer, as a share of its size, by the start of its name in lower case.
const LINES: [(&str, f32); 10] = [
    ("segoe ui", SEGOE_UI),
    ("georgia", 1.1362),
    ("arial black", TALLEST),
    ("arial", 1.1499),
    ("trebuchet ms", 1.1611),
    ("courier new", 1.1328),
    ("times new roman", 1.1499),
    ("verdana", 1.2153),
    ("tahoma", 1.2070),
    ("calibri", 1.2207),
];

/// The line of Segoe UI, which a text without a font has.
const SEGOE_UI: f32 = 1.3301;

/// The line taken for a font whose own is not known here: taller than that of each font above, so that a text given this
/// room has its own.
const TALLEST: f32 = 1.42;

/// The families of a CSS list that a Windows computer may lack, where the next one is drawn.
const LACKED: [&str; 3] = ["helvetica neue", "gelasio", "liberation"];

/// The line of a text in the families of the CSS list `families`, as a share of its size.
pub fn share(families: &str) -> f32 {
    let named = families
        .split(',')
        .map(|f| f.trim().trim_matches(['\'', '"']).to_lowercase())
        .find(|f| !f.is_empty() && !LACKED.iter().any(|l| f.starts_with(l)));
    let Some(f) = named else {
        return SEGOE_UI;
    };
    let known = LINES.iter().find(|(name, _)| f.starts_with(name));
    known.map_or(TALLEST, |(_, line)| *line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_that_of_the_font_drawn_on_windows() {
        assert!(share("Segoe UI Semibold") > share("Georgia, Gelasio, serif"));
        assert_eq!(share("'Helvetica Neue', Arial, sans-serif"), share("Arial"));
        assert!(share("'Arial Black', Impact") > share("Arial"));
        assert!(share("Some font of ours") >= share("Segoe UI"));
    }
}
