//! The Windows language identifiers (LCID) of culture names, which a semantic model's files store
//! beside the names (the database's `Language`, a column's `ColumnStorage.Locale`).
//!
//! Role: find locale

/// Culture names and their LCID, from the public table of [MS-LCID] (Windows Language Code
/// Identifier Reference). The first culture of a language is the one its other regions fall
/// back to.
const LCIDS: &[(&str, u32)] = &[
    ("en-US", 1033),
    ("en-GB", 2057),
    ("en-AU", 3081),
    ("en-CA", 4105),
    ("en-NZ", 5129),
    ("en-IE", 6153),
    ("en-ZA", 7177),
    ("en-IN", 16393),
    ("en-SG", 18441),
    ("fr-FR", 1036),
    ("fr-BE", 2060),
    ("fr-CA", 3084),
    ("fr-CH", 4108),
    ("fr-LU", 5132),
    ("de-DE", 1031),
    ("de-CH", 2055),
    ("de-AT", 3079),
    ("de-LU", 4103),
    ("es-ES", 3082),
    ("es-MX", 2058),
    ("es-CO", 9226),
    ("es-AR", 11274),
    ("it-IT", 1040),
    ("it-CH", 2064),
    ("nl-NL", 1043),
    ("nl-BE", 2067),
    ("pt-BR", 1046),
    ("pt-PT", 2070),
    ("sv-SE", 1053),
    ("da-DK", 1030),
    ("nb-NO", 1044),
    ("nn-NO", 2068),
    ("fi-FI", 1035),
    ("is-IS", 1039),
    ("pl-PL", 1045),
    ("cs-CZ", 1029),
    ("sk-SK", 1051),
    ("hu-HU", 1038),
    ("ro-RO", 1048),
    ("bg-BG", 1026),
    ("hr-HR", 1050),
    ("sl-SI", 1060),
    ("sr-Latn-RS", 9242),
    ("lt-LT", 1063),
    ("lv-LV", 1062),
    ("et-EE", 1061),
    ("ru-RU", 1049),
    ("uk-UA", 1058),
    ("el-GR", 1032),
    ("tr-TR", 1055),
    ("az-Latn-AZ", 1068),
    ("ca-ES", 1027),
    ("ja-JP", 1041),
    ("ko-KR", 1042),
    ("zh-CN", 2052),
    ("zh-TW", 1028),
    ("id-ID", 1057),
    ("ms-MY", 1086),
    ("vi-VN", 1066),
    ("hi-IN", 1081),
    ("eu-ES", 1069),
    ("gl-ES", 1110),
    ("kk-KZ", 1087),
    ("sr-Cyrl-RS", 10266),
    ("th-TH", 1054),
    ("ar-SA", 1025),
    ("ar-EG", 3073),
    ("ar-AE", 14337),
    ("ar-MA", 6145),
    ("ar-JO", 11265),
    ("ar-DZ", 5121),
    ("ar-TN", 7169),
    ("he-IL", 1037),
    ("fa-IR", 1065),
    ("ur-PK", 1056),
    ("ps-AF", 1123),
];

/// The LCID of a culture name (`fr-FR`, any case), else of the first listed culture of its
/// language and script (`fr-MC` as `fr-FR`, `sr-Cyrl-ME` as `sr-Cyrl-RS`); `None` for a language
/// not listed.
pub fn lcid(culture: &str) -> Option<u32> {
    let name = culture.trim().replace('_', "-");
    let language = |s: &str| s.split('-').next().unwrap_or("").to_ascii_lowercase();
    let mine = language(&name);
    LCIDS
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(&name))
        .or_else(|| LCIDS.iter().find(|(n, _)| crate::same_script(n, &name)))
        .or_else(|| LCIDS.iter().find(|(n, _)| language(n) == mine))
        .map(|&(_, l)| l)
}
