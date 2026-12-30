//! A report saved with an earlier version of BIcraft's visuals keeps their drawing
//! (docs/formats/visual-look.md "Reports saved with an earlier version"): such a visual's theme
//! carries `earlier`, under which every golden case, as given, under Bold and on a dark theme,
//! hashes to what the renderer drew before version 2.0.0.0 of the visuals (the hashes of
//! `look_earlier.json` were written by that code, 2026-12-30). Power BI Desktop goes on running the
//! older TypeScript the file holds, so nothing of a later look may show here.
//! `BICRAFT_BLESS_EARLIER=1` rewrites the hashes, only for a fault corrected in every version.

use std::collections::BTreeMap;
use std::path::Path;

use bicraft_render::{bvis, chart_pack, spec};
use serde_json::{Value, json};

/// FNV-1a, 64 bits, of the layouts' JSON text.
fn fnv(s: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// `theme` as a visual of an earlier version gets it.
fn earlier(theme: Option<&Value>) -> Value {
    let mut t = theme
        .filter(|t| t.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    t["earlier"] = json!(true);
    t
}

/// The style and theme a case is drawn with: as given, under Bold, on a dark theme.
fn variants(style: &Value, preset: &str, theme: Option<&Value>) -> [(Value, Value); 3] {
    let given = if style.is_object() {
        style.clone()
    } else {
        json!({})
    };
    let mut bold = given.clone();
    bold[preset] = json!("bold");
    let mut night = earlier(theme);
    night["background"] = json!("#1F1F1F");
    [
        (given.clone(), earlier(theme)),
        (bold, earlier(theme)),
        (given, night),
    ]
}

fn hashes() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let packs = crate::chart_pack_tests::cases()
        .into_iter()
        .chain(crate::waterfall_gauge_tests::cases())
        .chain(crate::table_pack_tests::cases());
    for (name, kind, input, w, h) in packs {
        let mut all = String::new();
        for (style, theme) in variants(&input["options"], "stylePreset", input.get("theme")) {
            let mut input = input.clone();
            input["options"] = style;
            input["theme"] = theme;
            all += &chart_pack::layout(kind, &input, w, h).json_scrolled().to_string();
        }
        out.insert(format!("pack/{name}"), fnv(&all));
    }
    for (name, kind, data, opts, w, h) in crate::bvis_tests::cases() {
        let data = bvis::Data::from_json(&data);
        let mut all = String::new();
        for (style, theme) in variants(&opts["style"], "preset", opts.get("$theme")) {
            let mut opts = if opts.is_object() { opts.clone() } else { json!({}) };
            opts["style"] = style;
            opts["$theme"] = theme;
            all += &bvis::layout_json(kind, &data, &opts, w, h).to_string();
        }
        out.insert(format!("bvis/{name}"), fnv(&all));
    }
    for (name, sp, data, w, h) in crate::spec_visual_tests::cases() {
        let data = spec::SpecData::from_json(&data);
        let mut all = String::new();
        for (style, theme) in variants(&sp["style"], "preset", None) {
            let mut sp = sp.clone();
            sp["style"] = style;
            match spec::parse(&sp) {
                Ok(s) => {
                    for p in spec::layout_themed(&s, &data, w, h, &theme) {
                        all += &p.json().to_string();
                    }
                }
                Err(e) => all += &e,
            }
        }
        out.insert(format!("spec/{name}"), fnv(&all));
    }
    out
}

#[test]
fn an_earlier_version_draws_as_it_did() {
    let got = hashes();
    let path = Path::new(crate::ENGINE).join("tests/report/look_earlier.json");
    if bicraft_env::var_os("BICRAFT_BLESS_EARLIER").is_some() {
        let text = serde_json::to_string_pretty(&got).unwrap();
        std::fs::write(&path, text + "\n").unwrap();
    }
    let want: BTreeMap<String, String> =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    // (a case added since has no hash: it draws something the earlier version did not know)
    let changed: Vec<&String> = want
        .iter()
        .filter(|(name, hash)| got.get(*name) != Some(hash))
        .map(|(name, _)| name)
        .collect();
    assert!(
        changed.is_empty(),
        "{} of {} changed: {changed:?}",
        changed.len(),
        want.len()
    );
}
