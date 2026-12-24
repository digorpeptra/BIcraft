//! Insert › Icons (G147, `docs/formats/icons.md`): `icon.add` puts an icon of the Lucide set
//! (`bicraft_lucide`) on a page as a standard image visual: its SVG, recoloured and sized, is
//! registered as an `Image` item of the `RegisteredResources` package, exactly as `image.add`
//! stores an SVG file, so Power BI Desktop opens it as any inserted image. `icon.search` lists
//! the icons whose names, tags or categories match words in English or French.
//!
//! The colour is written into the SVG. An icon in a theme colour says so in its SVG's comment, and
//! the commands that change the theme write the new colour in ([`after_theme`]). `icon.set` changes
//! an inserted icon's drawing, colour or stroke width in place, read back from its SVG
//! ([`Inserted`]).
//!
//! Role: create visual png

use bicraft_report::{Report, Visual};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_str, str_param};
use crate::report::{opt_num, page_at_mut, page_index, parts, visual_index};
use crate::rich::{
    IMAGE_ITEM, check_color, drop_unreferenced_items, image_item, image_item_bytes, insert, place,
    register_item, resource_file_of, set_image_props,
};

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

/// What the comment `Icon::styled` writes in an icon's SVG starts and ends with, and what an icon in
/// a theme colour adds before its end.
const NOTE: &str = "<!-- Lucide icon \"";
const NOTE_END: &str = " -->";
const THEME_NOTE: &str = "; theme colour ";

/// An icon `icon.add` wrote, read back from its SVG.
struct Inserted {
    icon: String,
    /// `#RRGGBB`, as the SVG writes it.
    color: String,
    stroke: f64,
    /// The theme swatch its colour comes from.
    theme_color: Option<i64>,
}

/// Reads an icon's SVG back; `None` for any other image.
fn inserted(svg: &[u8]) -> Option<Inserted> {
    let svg = std::str::from_utf8(svg).ok()?;
    let (_, rest) = svg.split_once(NOTE)?;
    let (note, _) = rest.split_once(NOTE_END)?;
    let (icon, note) = note.split_once('"')?;
    let theme_color = note
        .split_once(THEME_NOTE)
        .and_then(|(_, n)| n.trim().parse::<i64>().ok())
        .filter(|n| (0..=1000).contains(n));
    let (_, root) = svg.split_once("<svg")?;
    let (root, _) = root.split_once('>')?;
    let attr = |name: &str| {
        let (_, v) = root.split_once(&format!(" {name}=\""))?;
        v.split_once('"').map(|(v, _)| v)
    };
    Some(Inserted {
        icon: icon.to_string(),
        color: check_color("color", attr("stroke")?).ok()?,
        stroke: attr("stroke-width")
            .and_then(|w| w.parse::<f64>().ok())
            .filter(|w| (MIN_STROKE..=MAX_STROKE).contains(w))
            .unwrap_or(DEFAULT_STROKE),
        theme_color,
    })
}

/// The icon the image visual `v` shows, for the snapshot: `{name, color, theme_color?,
/// stroke_width}`; `None` when its image is not an icon of the set.
pub(crate) fn icon_of(r: &Report, v: &Visual) -> Option<Value> {
    let item = image_item(v)?;
    let i = inserted(image_item_bytes(r, &item)?.1)?;
    let mut o = json!({"name": i.icon, "color": i.color, "stroke_width": i.stroke});
    if let Some(id) = i.theme_color {
        o["theme_color"] = json!(id);
    }
    Some(o)
}

/// `stroke_width`, checked.
fn stroke_param(p: &Value) -> Result<Option<f64>, String> {
    match opt_num(p, "stroke_width")? {
        Some(w) if !(MIN_STROKE..=MAX_STROKE).contains(&w) => Err(format!(
            "`stroke_width` must be between {MIN_STROKE} and {MAX_STROKE} (Lucide's is 2)"
        )),
        w => Ok(w),
    }
}

/// `color` and `theme_color`, of which at most one is given.
fn color_params(p: &Value) -> Result<(Option<String>, Option<i64>), String> {
    let hex = opt_str(p, "color")?
        .map(|c| check_color("color", c.trim()))
        .transpose()?;
    let theme_color = theme_color_param(p)?;
    if hex.is_some() && theme_color.is_some() {
        return Err("give `color` or `theme_color`, not both".into());
    }
    Ok((hex, theme_color))
}

/// The theme's colour `id`, as `#RRGGBB`.
fn theme_hex(r: &Report, id: i64) -> Result<String, String> {
    let c = crate::theme::swatch(r, id)
        .ok_or_else(|| format!("the report's theme has no colour {id} (`theme_color`)"))?;
    check_color("theme_color", &c)
}

/// The icon's SVG in `color`, `size` pixels, its theme swatch in the comment; checked as an
/// inserted image file is.
fn drawn(
    icon: &bicraft_lucide::Icon,
    color: &str,
    theme_color: Option<i64>,
    stroke: f64,
    size: (f64, f64),
) -> Result<Vec<u8>, String> {
    let px = |v: f64| v.round().clamp(1.0, f64::from(u32::MAX)) as u32;
    let mut svg = icon
        .styled(color, stroke, Some((px(size.0), px(size.1))))
        .ok_or_else(|| format!("the icon `{}` cannot be read", icon.name))?;
    if let Some(id) = theme_color {
        svg = svg.replacen(NOTE_END, &format!("{THEME_NOTE}{id}{NOTE_END}"), 1);
    }
    let svg = svg.into_bytes();
    if crate::images::sniff(&svg).map(|m| m.0) != Some("image/svg+xml")
        || bicraft_render::image_size(&svg).is_none()
    {
        return Err(format!("the icon `{}` cannot be drawn", icon.name));
    }
    Ok(svg)
}

/// The alt text an icon gets by default: its name in words.
fn default_alt(icon: &str) -> String {
    icon.replace('-', " ")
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
    let (hex, theme_color) = color_params(p)?;
    let size = opt_num(p, "size")?
        .map(|v| crate::report::check_size("size", v))
        .transpose()?
        .unwrap_or(DEFAULT_SIZE);
    let stroke = stroke_param(p)?.unwrap_or(DEFAULT_STROKE);
    let alt = match opt_str(p, "alt_text")? {
        Some(a) if a.chars().count() > MAX_ALT => {
            return Err(format!("`alt_text` is longer than {MAX_ALT} characters"));
        }
        Some(a) => a.trim().to_string(),
        None => default_alt(&icon.name),
    };
    let (_, r) = parts(s)?;
    let pi = page_index(r, key)?;
    // the colour: given, else the theme swatch (default: the foreground), as Desktop shows it
    let (color, theme_color) = match hex {
        Some(h) => (h, None),
        None => {
            let id = theme_color.unwrap_or(1);
            (theme_hex(r, id)?, Some(id))
        }
    };
    let page = r.pages.get(pi).ok_or("internal: page index out of range")?;
    let position = place(page, p, size, size)?;
    let svg = drawn(
        icon,
        &color,
        theme_color,
        stroke,
        (position.width, position.height),
    )?;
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

/// `icon.set {page, visual, icon?, color? | theme_color?, stroke_width?}`: changes an inserted icon
/// in place; what is not given stays. Its size, place and action are the visual's own.
pub(crate) fn icon_set(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["page", "visual", "icon", "color", "theme_color", "stroke_width"],
    )?;
    let key = str_param(p, "page")?;
    let visual = str_param(p, "visual")?;
    let named = opt_str(p, "icon")?.map(icon_named).transpose()?;
    let (hex, theme_color) = color_params(p)?;
    let stroke = stroke_param(p)?;
    if named.is_none() && hex.is_none() && theme_color.is_none() && stroke.is_none() {
        return Err("icon.set needs `icon`, `color`, `theme_color` or `stroke_width`".into());
    }
    let (_, r) = parts(s)?;
    let pi = page_index(r, key)?;
    let page = r.pages.get(pi).ok_or("internal: page index out of range")?;
    let vi = visual_index(page, visual)?;
    let v = page
        .visuals
        .get(vi)
        .ok_or("internal: visual index out of range")?;
    let size = (v.position.width, v.position.height);
    let (old_item, old) = v
        .visual_type
        .as_deref()
        .filter(|t| t.eq_ignore_ascii_case("image"))
        .and_then(|_| image_item(v))
        .and_then(|item| {
            let old = inserted(image_item_bytes(r, &item)?.1)?;
            Some((item, old))
        })
        .ok_or_else(|| format!("visual `{visual}` is not an icon inserted by icon.add"))?;
    let icon = match named {
        Some(i) => i,
        None => icon_named(&old.icon)?,
    };
    let (color, theme_color) = match (hex, theme_color.or(old.theme_color)) {
        (Some(h), _) => (h, None),
        (None, Some(id)) => (theme_hex(r, id)?, Some(id)),
        (None, None) => (old.color, None),
    };
    let stroke = stroke.unwrap_or(old.stroke);
    let svg = drawn(icon, &color, theme_color, stroke, size)?;
    let before = r.clone();
    let file = resource_file_of(&icon.name, &svg, "svg", "icon");
    let item = register_item(r, file, svg, IMAGE_ITEM)?;
    let v = page_at_mut(r, pi)?
        .visuals
        .get_mut(vi)
        .ok_or("internal: visual index out of range")?;
    set_image_props(v, Some(&item), None)?;
    // an alt text that named the old icon names the new one; the author's own stays
    if icon.name != old.icon {
        let general = crate::rich::object_list(v, "visualContainerObjects", "general")?;
        let props = crate::rich::plain_props(general)?;
        if props.get("altText") == Some(&crate::rich::text_lit(&default_alt(&old.icon))) {
            props.insert("altText".into(), crate::rich::text_lit(&default_alt(&icon.name)));
        }
    }
    if !item.eq_ignore_ascii_case(&old_item) {
        drop_unreferenced_items(r, &[old_item], IMAGE_ITEM);
    }
    let changed = *r != before;
    if changed {
        s.report_dirty = true;
    }
    Ok(json!({
        "visual": visual,
        "icon": icon.name,
        "color": color,
        "theme_color": theme_color,
        "stroke_width": stroke,
        "resource": item,
        "changed": changed,
    }))
}

/// After a command that changed the theme, in its undo step: the icons in a theme colour take the
/// new theme's. Only the colour is written over, in the image's own file, so everything that shows
/// it follows. Returns how many images changed.
pub(crate) fn after_theme(s: &mut Session, id: &str) -> Option<Value> {
    if !id.starts_with("theme.") || !crate::is_mutating(id) {
        return None;
    }
    let r = s.report.as_mut()?;
    let mut recoloured: Vec<(usize, Vec<u8>)> = Vec::new();
    for (i, x) in r.resources.iter().enumerate() {
        if !x.path.to_ascii_lowercase().ends_with(".svg") {
            continue;
        }
        let Some(old) = inserted(&x.bytes) else {
            continue;
        };
        // a theme without that colour leaves the icon as it is
        let Some(color) = old.theme_color.and_then(|id| theme_hex(r, id).ok()) else {
            continue;
        };
        if !color.eq_ignore_ascii_case(&old.color)
            && let Ok(svg) = std::str::from_utf8(&x.bytes)
        {
            recoloured.push((i, svg.replace(&old.color, &color).into_bytes()));
        }
    }
    let n = recoloured.len();
    if n == 0 {
        return None;
    }
    for (i, bytes) in recoloured {
        if let Some(x) = r.resources.get_mut(i) {
            x.bytes = bytes;
        }
    }
    s.report_dirty = true;
    Some(json!(n))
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
