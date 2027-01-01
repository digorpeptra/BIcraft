//! The language of the model beside BIcraft's visuals that find a value by its name (a line's series in colour, a
//! list slicer's choice, an organization chart's folded boxes, the nodes two columns of a Sankey share).
//!
//! Two texts are one value in the model's language (docs/dev/text-order.md), and Power BI tells a visual the
//! language of its reader only: a Turkish model holds `ILIK` and `ilik` apart. So BIcraft writes
//! it in the visual's hidden setting `model.language`, which its TypeScript reads (`modelLanguage`), with the edit
//! that changes the report or the language, in its undo step: a save writes what the session holds.
//! Role: write visual

use bicraft_report::Visual;
use serde_json::{Value, json};

use crate::Session;
use crate::builtin_visuals::{self as own, Held};

/// The kinds that read it.
const KINDS: &[&str] = &["org", "linearea", "sankey", "slicer"];
pub(crate) const OBJECT: &str = "model";
const PROPERTY: &str = "language";

/// Declares the setting in the capabilities `caps` of a visual of kind `kind` (no pane lists it:
/// `crate::chart_pack::cards_of_capabilities`).
pub(crate) fn capabilities(kind: &str, caps: &mut Value) {
    if KINDS.contains(&kind)
        && let Some(objects) = caps.get_mut("objects").and_then(Value::as_object_mut)
    {
        objects.insert(
            OBJECT.into(),
            json!({"displayName": "Model", "properties": {PROPERTY: {"displayName": "Language of the texts", "type": {"text": true}}}}),
        );
    }
}

/// Writes the language of the session's model in the visuals of its report that read it, where the report holds
/// the package of this build (an earlier one does not read it); answers whether one changed. A report without its
/// model keeps what it has.
pub(crate) fn write(s: &mut Session) -> bool {
    let (Some(model), Some(r)) = (s.model.as_ref(), s.report.as_mut()) else {
        return false;
    };
    let language = model.culture.as_deref().map_or("en-US", str::trim);
    let value = json!({"expr": {"Literal": {"Value": crate::visual_props::quote(language)}}});
    let entry = json!([{"properties": {PROPERTY: value}}]);
    let mut changed = false;
    for kind in KINDS {
        let Some(b) = crate::chart_pack::find(kind).and_then(|d| own::find(d.guid)) else {
            continue;
        };
        let lacks = |v: &Visual| {
            let ours = v
                .visual_type
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(b.guid));
            ours && v.visual_extra.get("objects").and_then(|o| o.get(OBJECT)) != Some(&entry)
        };
        if !r.pages.iter().flat_map(|p| &p.visuals).any(lacks)
            || !matches!(own::held(r, b), Ok(Held::Current))
        {
            continue;
        }
        for v in r
            .pages
            .iter_mut()
            .flat_map(|p| &mut p.visuals)
            .filter(|v| lacks(v))
        {
            let objects = v.visual_extra.entry("objects").or_insert_with(|| json!({}));
            if let Some(objects) = objects.as_object_mut() {
                objects.insert(OBJECT.into(), entry.clone());
                changed = true;
            }
        }
    }
    changed
}
