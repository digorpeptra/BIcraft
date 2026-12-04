//! Insert › Icons (G147, `docs/formats/icons.md`): `icon.add` puts an icon of the Lucide set
//! (`bicraft_lucide`) on a page as a standard image visual: its SVG, recoloured and sized, is
//! registered as an `Image` item of the `RegisteredResources` package, exactly as `image.add`
//! stores an SVG file, so Power BI Desktop opens it as any inserted image. `icon.search` lists
//! the icons whose names, tags or categories match words in English or French.
//!
//! The colour is written into the SVG: a theme colour is resolved under the report's theme when
//! the icon is inserted, and a later theme change does not recolour it.
//!
//! Role: create visual png

use bicraft_report::Visual;
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_str, str_param};
use crate::report::{opt_num, page_index, parts};
use crate::rich::{IMAGE_ITEM, check_color, insert, place, register_item, resource_file_of, set_image_props};

/// Default side of an inserted icon, in pixels.
const DEFAULT_SIZE: f64 = 64.0;
/// Lucide's own stroke width (on its 24-unit grid), and the range `stroke_width` takes.
const DEFAULT_STROKE: f64 = 2.0;
const MIN_STROKE: f64 = 0.25;
const MAX_STROKE: f64 = 6.0;
/// Longest alt text, and the most results `icon.search` returns.
const MAX_ALT: usize = 1000;
const MAX_LIMIT: usize = 5000;
const DEFAULT_LIMIT: usize = 50;
/// Longest icon name or query read.
const MAX_QUERY: usize = 200;

/// The icon `name` names, or an error with close matches.
pub(crate) fn icon_named(name: &str) -> Result<&'static bicraft_lucide::Icon, String> {
    let name = name.trim();
    if name.is_empty() || name.len() > MAX_QUERY {
        return Err(format!(
            "`icon` must be a Lucide icon name of 1 to {MAX_QUERY} characters"
        ));
    }
    if let Some(i) = bicraft_lucide::get(name) {
        return Ok(i);
    }
    let close: Vec<&str> = bicraft_lucide::search(name)
        .iter()
        .take(5)
        .map(|i| i.name.as_str())
        .collect();
    Err(if close.is_empty() {
        format!("no Lucide icon is named `{name}` (icon.search lists them)")
    } else {
        format!(
            "no Lucide icon is named `{name}`; close matches: {} (icon.search lists more)",
            close.join(", ")
        )
    })
}

/// `theme_color`: a theme swatch id (0 background, 1 foreground, 2… data colours).
fn theme_color_param(p: &Value) -> Result<Option<i64>, String> {
    match p.get("theme_color") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_i64() {
            Some(n) if (0..=1000).contains(&n) => Ok(Some(n)),
            _ => Err(
                "`theme_color` must be a theme colour number: 0 the background, 1 the \
                      foreground, 2 and up the data colours"
                    .into(),
            ),
        },
    }
}

/// `icon.add {page, icon, color? | theme_color?, size?, width?, height?, x?, y?, stroke_width?,
/// alt_text?}`.
pub(crate) fn icon_add(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "page",
            "icon",
            "color",
            "theme_color",
            "size",
            "width",
            "height",
            "x",
            "y",
            "stroke_width",
            "alt_text",
        ],
    )?;
    let key = str_param(p, "page")?;
    let icon = icon_named(str_param(p, "icon")?)?;
    let hex = opt_str(p, "color")?
        .map(|c| check_color("color", c.trim()))
        .transpose()?;
    let theme_color = theme_color_param(p)?;
    if hex.is_some() && theme_color.is_some() {
        return Err("give `color` or `theme_color`, not both".into());
    }
    let size = opt_num(p, "size")?
        .map(|v| crate::report::check_size("size", v))
        .transpose()?
        .unwrap_or(DEFAULT_SIZE);
    let stroke = match opt_num(p, "stroke_width")? {
        None => DEFAULT_STROKE,
        Some(w) if (MIN_STROKE..=MAX_STROKE).contains(&w) => w,
        Some(_) => {
            return Err(format!(
                "`stroke_width` must be between {MIN_STROKE} and {MAX_STROKE} (Lucide's is 2)"
            ));
        }
    };
    let alt = match opt_str(p, "alt_text")? {
        Some(a) if a.chars().count() > MAX_ALT => {
            return Err(format!("`alt_text` is longer than {MAX_ALT} characters"));
        }
        Some(a) => a.trim().to_string(),
        None => icon.name.replace('-', " "),
    };
    let (_, r) = parts(s)?;
    let pi = page_index(r, key)?;
    // the colour: given, else the theme swatch (default: the foreground), as Desktop shows it
    let color = match hex {
        Some(h) => h,
        None => {
            let id = theme_color.unwrap_or(1);
            let c = crate::theme::swatch(r, id)
                .ok_or_else(|| format!("the report's theme has no colour {id} (`theme_color`)"))?;
            check_color("theme_color", &c)?
        }
    };
    let page = r.pages.get(pi).ok_or("internal: page index out of range")?;
    let position = place(page, p, size, size)?;
    let px = |v: f64| v.round().clamp(1.0, f64::from(u32::MAX)) as u32;
    let svg = icon
        .styled(&color, stroke, Some((px(position.width), px(position.height))))
        .ok_or_else(|| format!("the icon `{}` cannot be read", icon.name))?
        .into_bytes();
    // the bytes go through the same checks as an inserted image file
    if crate::images::sniff(&svg).map(|m| m.0) != Some("image/svg+xml")
        || bicraft_render::image_size(&svg).is_none()
    {
        return Err(format!("the icon `{}` cannot be drawn", icon.name));
    }
    let file = resource_file_of(&icon.name, &svg, "svg", "icon");
    let item = register_item(r, file, svg, IMAGE_ITEM)?;
    let mut v = Visual {
        position,
        visual_type: Some("image".into()),
        ..Default::default()
    };
    set_image_props(&mut v, Some(&item), Some("Fit"))?;
    if !alt.is_empty() {
        let general = crate::rich::object_list(&mut v, "visualContainerObjects", "general")?;
        crate::rich::plain_props(general)?.insert("altText".into(), crate::rich::text_lit(&alt));
    }
    let mut out = insert(r, pi, v, Vec::new())?;
    if let Some(o) = out.as_object_mut() {
        o.insert("icon".into(), json!(icon.name));
        o.insert("color".into(), json!(color));
        o.insert("stroke_width".into(), json!(stroke));
        o.insert("resource".into(), json!(item));
        o.insert("alt_text".into(), json!(alt));
    }
    s.report_dirty = true;
    Ok(out)
}

/// `icon.search {query?, limit?}`: the matching icons, best first.
pub(crate) fn icon_search(_: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["query", "limit"])?;
    let query = opt_str(p, "query")?.unwrap_or("");
    if query.len() > MAX_QUERY {
        return Err(format!("`query` is longer than {MAX_QUERY} characters"));
    }
    let limit = match p.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| (1..=MAX_LIMIT).contains(n))
            .ok_or(format!("`limit` must be a whole number from 1 to {MAX_LIMIT}"))?,
    };
    let hits = bicraft_lucide::search(query);
    let icons: Vec<Value> = hits
        .iter()
        .take(limit)
        .map(|i| json!({"name": i.name, "categories": i.categories, "tags": i.tags}))
        .collect();
    Ok(json!({
        "release": bicraft_lucide::RELEASE,
        "total": hits.len(),
        "icons": icons,
    }))
}
