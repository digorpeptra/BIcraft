//! BIcraft's ready visual identities (docs/formats/visual-identity.md): the text of each one's file,
//! as `identity.export` writes it. The plain look, which has no setting, is not one of them.
//!
//! Original work of the BIcraft contributors (ATTRIBUTION.md): settings only, no picture and no
//! font file.
//!
//! Role: list report visual colours

/// The ready identities, in the gallery's order.
pub const IDENTITIES: [&str; 5] = [
    include_str!("../identities/press.json"),
    include_str!("../identities/poster.json"),
    include_str!("../identities/soft.json"),
    include_str!("../identities/comic.json"),
    include_str!("../identities/night.json"),
];
