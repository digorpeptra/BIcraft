//! Report images for the live viewer (M8, `docs/dev/viewer.md`, "Images").
//!
//! The snapshot names each image by a content hash (`{id, mime, width, height}`); the bytes are
//! served apart by the viewer ([`Session::snapshot_assets`]), never inlined in the snapshot.
//!
//! Images come from:
//! - the page wallpaper (`objects.outspace`) and page background (`objects.background`):
//!   `image.image.{url, scaling}`, falling back to the theme's `visualStyles.page.*`;
//! - image visuals: `objects.general.imageUrl` and `objects.imageScaling.imageScalingType`;
//! - visual backgrounds: `visualContainerObjects.background.image.image.{url, scaling}`;
//! - buttons' fill images and custom icons per state: `objects.fill[].properties.image` and
//!   `objects.icon[].properties.image` (report theme schema `visual-actionButton`), each entry's
//!   `selector.id` the state (`default`, `hover`, `press`, `disabled`).
//!
//! A `url` is a `ResourcePackageItem` (a file under `StaticResources/<package>/`, found through
//! `report.json` `resourcePackages`) or a `data:` URL literal. Other URLs (web links) are not
//! fetched. The type comes from the bytes (PNG, JPEG, GIF, WebP, BMP, SVG), never from the name.
//!
//! Results are cached per session, keyed by `revision` and a fingerprint of the report.

use bicraft_model::NameCase;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use bicraft_report::{Page, Report, Visual};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::rich::resource_key;
use crate::theme::{self, Theme};

/// Largest image referenced (bigger ones are left out of the snapshot).
pub const MAX_IMAGE_BYTES: usize = 16 << 20;
/// Total bytes of the distinct images one snapshot references.
pub const MAX_IMAGES_TOTAL_BYTES: usize = 128 << 20;
/// Distinct images one snapshot references.
pub const MAX_IMAGES: usize = 1024;
/// Longest `data:` URL decoded.
const MAX_DATA_URL_CHARS: usize = 23 << 20;
/// Hex digits of the SHA-256 kept as the image id (128 bits).
const ID_HEX: usize = 32;

/// An image the current snapshot references, for the viewer to serve at `/api/asset/<id>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotAsset {
    /// The first 32 hex digits of the SHA-256 of `bytes`.
    pub id: String,
    /// `image/png`, `image/jpeg`, `image/gif`, `image/webp`, `image/bmp` or `image/svg+xml`.
    pub mime: &'static str,
    pub bytes: Arc<[u8]>,
}

/// One resolved image.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ImageInfo {
    pub id: String,
    pub mime: &'static str,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl ImageInfo {
    fn json(&self) -> Map<String, Value> {
        let mut o = Map::new();
        o.insert("id".into(), json!(self.id));
        o.insert("mime".into(), json!(self.mime));
        if let (Some(w), Some(h)) = (self.width, self.height) {
            o.insert("width".into(), json!(w));
            o.insert("height".into(), json!(h));
        }
        o
    }
}

/// An image placed somewhere, with its scaling (`normal`, `fit`, `fill`; lower case).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Placed {
    pub image: Arc<ImageInfo>,
    pub fit: Option<String>,
}

#[derive(Debug, Default)]
struct PageImages {
    wallpaper: Option<Placed>,
    background: Option<Placed>,
    /// What the background's picture was laid from: `{mosaic}` or `{motif}`, its settings.
    laid: Option<Value>,
}

#[derive(Debug, Default)]
struct VisualImages {
    image: Option<Placed>,
    /// The icon `image` is, when `icon.add` inserted it (`icons::icon_of`).
    icon: Option<Value>,
    background: Option<Placed>,
    /// Under the plot of a chart of Power BI's.
    plot: Option<Placed>,
    plot_laid: Option<Value>,
    /// A button's images: (state, `fill_image` or `icon_image`, the image).
    button: Vec<(&'static str, &'static str, Placed)>,
}

/// Every image the report references, resolved once per revision.
#[derive(Debug, Default)]
pub(crate) struct ReportImages {
    pages: HashMap<String, PageImages>,
    visuals: HashMap<(String, String), VisualImages>,
    /// The embedded custom visuals (`custom_visuals::gallery`) with their icon.
    custom: Vec<CustomVisual>,
    /// BIcraft's own visuals (`builtin_visuals::gallery`) with their icon.
    bicraft: Vec<BicraftVisual>,
    assets: Vec<SnapshotAsset>,
    /// The images the visuals' settings name (`crate::patterns`): `(name, {id, w, h, opaque})`.
    patterns: Vec<(String, Value)>,
}

/// The images the report keeps as fills and grounds, for the app: `[{name, id, w, h, opaque}]`.
pub(crate) fn patterns_json(images: Option<&ReportImages>) -> Vec<Value> {
    images
        .into_iter()
        .flat_map(|i| &i.patterns)
        .map(|(name, x)| {
            let mut x = x.clone();
            x["name"] = json!(name);
            x
        })
        .collect()
}

/// An embedded custom visual as the snapshot shows it.
#[derive(Debug)]
struct CustomVisual {
    name: String,
    display_name: Option<String>,
    icon: Option<Arc<ImageInfo>>,
    /// The data roles its package declares.
    roles: Option<crate::custom_visual_roles::CustomRoles>,
}

impl CustomVisual {
    fn json(&self) -> Value {
        json!({
            "name": self.name,
            "display_name": self.display_name,
            "icon": self.icon.as_ref().map(|i| Value::Object(i.json())),
        })
    }
}

/// One of BIcraft's visuals as the snapshot shows it.
#[derive(Debug)]
struct BicraftVisual {
    name: &'static str,
    guid: &'static str,
    display_name: &'static str,
    version: &'static str,
    embedded: bool,
    /// The report holds a version that drew the earlier look (`builtin_visuals::draws_earlier`).
    earlier: bool,
    /// Its version, embedded or not, draws a visual identity (`builtin_visuals::draws_identity`).
    identity: bool,
    /// And small motifs over its colours (`builtin_visuals::draws_motifs`).
    pub motifs: bool,
    /// And icons beside its values (`builtin_visuals::draws_icons`).
    icons: bool,
    /// And the lit part of an area (`builtin_visuals::parts_areas`).
    parted: bool,
    /// The package the report holds, when its version is an earlier one: what it does not read is not drawn.
    older: Option<crate::visual_versions::Earlier>,
    icon: Option<Arc<ImageInfo>>,
}

/// The snapshot's `report.bicraft_visuals`: BIcraft's own visuals, which the Visualizations
/// pane lists after the built-in types whether the report embeds them or not,
/// `{name, guid, display_name, version, embedded, icon: {id, mime, width, height} | null}`.
pub(crate) fn bicraft_visuals_json(images: Option<&ReportImages>) -> Value {
    Value::Array(
        images
            .map(|i| {
                i.bicraft
                    .iter()
                    .map(|b| {
                        json!({
                            "name": b.name,
                            "guid": b.guid,
                            "display_name": b.display_name,
                            "version": b.version,
                            "embedded": b.embedded,
                            "icon": b.icon.as_ref().map(|i| Value::Object(i.json())),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// The snapshot's `report.custom_visuals`:the embedded custom visuals the Visualizations pane
/// lists, `{name, display_name, icon: {id, mime, width, height} | null}`.
pub(crate) fn custom_visuals_json(images: Option<&ReportImages>) -> Value {
    Value::Array(
        images
            .map(|i| i.custom.iter().map(CustomVisual::json).collect())
            .unwrap_or_default(),
    )
}

/// The per-session cache ([`Session::snapshot`] and [`Session::snapshot_assets`] share it).
#[derive(Default)]
pub(crate) struct ImageCache {
    state: Mutex<Option<(CacheKey, Arc<ReportImages>)>>,
}

impl std::fmt::Debug for ImageCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageCache").finish_non_exhaustive()
    }
}

/// Revision plus a cheap fingerprint of the report (guards against callers that reset
/// `revision`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CacheKey {
    revision: u64,
    resources: usize,
    resource_bytes: usize,
    pages: usize,
    visuals: usize,
}

impl ImageCache {
    fn lock(&self) -> MutexGuard<'_, Option<(CacheKey, Arc<ReportImages>)>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Session {
    /// The images the current [`Session::snapshot`] references (wallpaper, page backgrounds,
    /// image visuals, visual backgrounds), deduplicated, for the live viewer to serve. Never
    /// fails: unreadable or unsupported images are simply absent (and absent from the snapshot).
    pub fn snapshot_assets(&self) -> Vec<SnapshotAsset> {
        self.report_images().map(|i| i.assets.clone()).unwrap_or_default()
    }

    /// The resolved images of the open report, cached per revision.
    pub(crate) fn report_images(&self) -> Option<Arc<ReportImages>> {
        let r = self.report.as_ref()?;
        let key = CacheKey {
            revision: self.revision,
            resources: r.resources.len(),
            resource_bytes: r
                .resources
                .iter()
                .fold(0usize, |n, x| n.saturating_add(x.bytes.len())),
            pages: r.pages.len(),
            visuals: r
                .pages
                .iter()
                .fold(0usize, |n, p| n.saturating_add(p.visuals.len())),
        };
        let mut guard = self.images.lock();
        if let Some((k, images)) = guard.as_ref()
            && *k == key
        {
            return Some(Arc::clone(images));
        }
        let theme = theme::resolve(r);
        let images = Arc::new(collect(r, theme.as_ref()));
        *guard = Some((key, Arc::clone(&images)));
        Some(images)
    }
}

// ---------------------------------------------------------------------------------------------
// snapshot fields
// ---------------------------------------------------------------------------------------------

fn placed_json(p: &Placed) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("image".into(), Value::Object(p.image.json()));
    o.insert("fit".into(), json!(p.fit.as_deref().unwrap_or("normal")));
    o
}

/// An image as `{id, mime, width?, height?, fit}` (`fit`: `normal`, `fit` or `fill`).
fn placed_json_flat(p: &Placed) -> Map<String, Value> {
    let mut o = p.image.json();
    o.insert("fit".into(), json!(p.fit.as_deref().unwrap_or("normal")));
    o
}

/// Adds `wallpaper`, `background_transparency` and `background_image` to a page object.
pub(crate) fn page_fields(
    o: &mut Map<String, Value>,
    p: &Page,
    theme: Option<&Theme>,
    images: Option<&ReportImages>,
) {
    let found = images.and_then(|i| i.pages.get(&p.name));
    let (color, transparency) = theme::page_wallpaper(p, theme);
    let wallpaper_image = found.and_then(|f| f.wallpaper.as_ref());
    if color.is_some() || wallpaper_image.is_some() {
        let mut w = Map::new();
        w.insert("color".into(), json!(color));
        w.insert("transparency".into(), theme::number(transparency.unwrap_or(0.0)));
        match wallpaper_image {
            Some(img) => {
                w.extend(placed_json(img));
            }
            None => {
                w.insert("image".into(), Value::Null);
            }
        }
        o.insert("wallpaper".into(), Value::Object(w));
    }
    let bg_transparency = theme::page_background_transparency(p, theme);
    if let Some(t) = bg_transparency {
        o.insert("background_transparency".into(), theme::number(t));
    }
    if let Some(img) = found.and_then(|f| f.background.as_ref()) {
        let mut b = placed_json(img);
        b.insert(
            "transparency".into(),
            theme::number(bg_transparency.unwrap_or(0.0)),
        );
        if let Some(laid) = found.and_then(|f| f.laid.as_ref()) {
            b.insert("laid".into(), laid.clone());
        }
        o.insert("background_image".into(), Value::Object(b));
    }
}

/// The data roles of custom visual `v`, as its package declares them, named in the language `tag`
/// (the snapshot's `roles` of a visual).
pub(crate) fn custom_roles(v: &Visual, images: Option<&ReportImages>, tag: &str) -> Option<Value> {
    let ty = v.visual_type.as_deref()?;
    let c = images?.custom.iter().find(|c| c.name.same_name(ty))?;
    Some(c.roles.as_ref()?.json(tag))
}

/// Adds `image` (image visuals) and `format.background.image` / `image_fit` to a visual object.
pub(crate) fn visual_fields(
    o: &mut Map<String, Value>,
    page: &Page,
    v: &Visual,
    images: Option<&ReportImages>,
    theme: Option<&Theme>,
    today: f64,
) {
    // BIcraft's visuals read colours as literals: a colour Desktop saved from the theme's
    // swatches (`ThemeDataColor`) is read as the theme's colour, as Desktop draws it
    let own_visual = v
        .visual_type
        .as_deref()
        .is_some_and(|t| t.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("bicraft")));
    let themed = own_visual
        .then(|| v.visual_extra.get("objects"))
        .flatten()
        .and_then(|objects| theme::literal_theme_colors(objects, theme))
        .map(|objects| {
            let mut c = v.clone();
            c.visual_extra.insert("objects".into(), objects);
            c
        });
    let own = themed.as_ref().unwrap_or(v);
    // Power BI gives an earlier package no setting it does not declare: neither do we
    let older = v.visual_type.as_deref().filter(|_| own_visual).and_then(|ty| {
        let b = images?.bicraft.iter().find(|b| b.guid.eq_ignore_ascii_case(ty))?;
        Some((b.older.as_ref()?, crate::builtin_visuals::find(b.guid)?))
    });
    if let Some((held, b)) = older {
        o.insert(
            "earlier_version".into(),
            crate::visual_versions::snapshot(held, b, own),
        );
    }
    // what the report's theme sets for every visual is handed to ours too, as Power BI Desktop does (G1490)
    let styled = v
        .visual_type
        .as_deref()
        .filter(|_| own_visual)
        .and_then(crate::builtin_visuals::find)
        .and_then(|b| theme::with_styles(own, b, theme));
    let own = styled.as_ref().unwrap_or(own);
    let read = older.and_then(|(held, b)| held.as_read(b, own));
    let own = read.as_ref().unwrap_or(own);
    // the BIcraft Spec visual: its spec, drawn by the renderer (docs/formats/spec-visual.md)
    crate::spec_visual::snapshot_fields(o, own);
    // BIcraft's chart pack: its layout's kind and options (docs/formats/chart-pack.md)
    crate::chart_pack::snapshot_fields(o, own, today);
    // BIcraft's own chart visuals: their kind and options (docs/formats/bicraft-visuals.md)
    crate::bvis::snapshot_fields(o, own);
    // the report's own copy of the visual, when it draws the look of before 2.0.0.0
    // (docs/formats/visual-look.md "Reports saved with an earlier version")
    if let (Some(ty), Some(i)) = (v.visual_type.as_deref().filter(|_| own_visual), images)
        && i.bicraft
            .iter()
            .any(|b| b.earlier && b.guid.eq_ignore_ascii_case(ty))
    {
        o.insert("earlier_look".into(), json!(true));
    }
    // the visual identity it is drawn in (docs/formats/visual-identity.md), by a version that has it
    let without = |ty: &str, draws: fn(&BicraftVisual) -> bool| {
        images.is_some_and(|i| {
            i.bicraft
                .iter()
                .any(|b| !draws(b) && b.guid.eq_ignore_ascii_case(ty))
        })
    };
    if v.visual_type
        .as_deref()
        .is_some_and(|t| own_visual && without(t, |b| b.parted))
    {
        o.insert("whole_areas".into(), json!(true));
    }
    if let Some((ty, mut id)) = v
        .visual_type
        .as_deref()
        .filter(|t| own_visual && !without(t, |b| b.identity))
        .and_then(|t| Some((t, crate::identity::of_visual(own, theme)?)))
    {
        if without(ty, |b| b.icons)
            && let Some(sections) = id.as_object_mut()
        {
            sections.shift_remove("icons");
        }
        if without(ty, |b| b.motifs) {
            crate::motifs::take_out(&mut id);
        }
        let named = crate::patterns::names_of(&id);
        let held: Map<String, Value> = images
            .into_iter()
            .flat_map(|i| &i.patterns)
            .filter(|(name, _)| named.contains(name))
            .cloned()
            .collect();
        if !held.is_empty() {
            id["images"] = Value::Object(held);
        }
        if id.as_object().is_some_and(|s| !s.is_empty()) {
            o.insert("identity".into(), id);
        }
    }
    // a custom visual: drawn as a labelled placeholder with its own icon and name
    if let (Some(ty), Some(i)) = (v.visual_type.as_deref(), images)
        && let Some(c) = i.custom.iter().find(|c| c.name.same_name(ty))
    {
        o.insert("custom_visual".into(), c.json());
    }
    let Some(found) = images.and_then(|i| i.visuals.get(&(page.name.clone(), v.name.clone()))) else {
        return;
    };
    if let Some(img) = &found.image {
        let mut x = img.image.json();
        x.insert("scaling".into(), json!(img.fit.as_deref().unwrap_or("normal")));
        if let Some(icon) = &found.icon {
            x.insert("icon".into(), icon.clone());
        }
        o.insert("image".into(), Value::Object(x));
    }
    // a button's fill images and custom icons: the default state's on `button`, the others'
    // in `button.states.<state>`
    for (state, key, img) in &found.button {
        let button = o.entry("button").or_insert_with(|| Value::Object(Map::new()));
        let target = if *state == "default" {
            button.as_object_mut()
        } else {
            button
                .as_object_mut()
                .map(|b| b.entry("states").or_insert_with(|| Value::Object(Map::new())))
                .and_then(Value::as_object_mut)
                .map(|s| s.entry(*state).or_insert_with(|| Value::Object(Map::new())))
                .and_then(Value::as_object_mut)
        };
        if let Some(t) = target {
            t.insert((*key).into(), Value::Object(placed_json_flat(img)));
        }
    }
    for (key, img) in [("background", &found.background), ("plot_area", &found.plot)] {
        let Some(img) = img else { continue };
        let format = o.entry("format").or_insert_with(|| Value::Object(Map::new()));
        if !format.is_object() {
            *format = Value::Object(Map::new());
        }
        if let Some(format) = format.as_object_mut() {
            let bg = format.entry(key).or_insert_with(|| Value::Object(Map::new()));
            if let Some(bg) = bg.as_object_mut() {
                bg.insert("image".into(), Value::Object(img.image.json()));
                bg.insert("image_fit".into(), json!(img.fit.as_deref().unwrap_or("normal")));
                if let Some(laid) = found.plot_laid.as_ref().filter(|_| key == "plot_area") {
                    bg.insert("laid".into(), laid.clone());
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// collection
// ---------------------------------------------------------------------------------------------

/// Which `ResourcePackageItem`s of a report name a file it holds.
pub(crate) struct Lookup<'a>(Collector<'a>);

impl<'a> Lookup<'a> {
    pub(crate) fn new(report: &'a Report) -> Self {
        Self(Collector::new(report))
    }

    pub(crate) fn has(&self, package: &str, item: &str) -> bool {
        self.0.find_item(package, item).is_some()
    }
}

/// Where an image's bytes come from.
enum Source<'s> {
    Resource(usize),
    Data(&'s str),
}

struct Collector<'a> {
    report: &'a Report,
    /// Lower-cased, `/`-separated resource path → index in `report.resources`.
    by_path: HashMap<String, usize>,
    /// (package, item name), lower-cased → item path, from `resourcePackages`.
    items: HashMap<(String, String), String>,
    /// Resolved sources: resource index or `data:` URL fingerprint → image (or `None`).
    by_resource: HashMap<usize, Option<Arc<ImageInfo>>>,
    by_data: HashMap<(usize, u64), Option<Arc<ImageInfo>>>,
    by_id: HashMap<String, Arc<ImageInfo>>,
    assets: Vec<SnapshotAsset>,
    total: usize,
}

impl<'a> Collector<'a> {
    fn new(report: &'a Report) -> Self {
        let by_path = report
            .resources
            .iter()
            .enumerate()
            .map(|(i, r)| (resource_key(&r.path), i))
            .collect();
        let mut items = HashMap::new();
        for pkg in report
            .extra
            .get("resourcePackages")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .take(1000)
        {
            // PBIR shape `{name, items}`; tolerate the legacy wrapper `{resourcePackage: {…}}`.
            let pkg = pkg.get("resourcePackage").unwrap_or(pkg);
            let Some(name) = pkg.get("name").and_then(Value::as_str) else {
                continue;
            };
            for item in pkg
                .get("items")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .take(100_000)
            {
                let (Some(item_name), Some(path)) = (
                    item.get("name").and_then(Value::as_str),
                    item.get("path").and_then(Value::as_str),
                ) else {
                    continue;
                };
                items.insert(
                    (name.to_ascii_lowercase(), item_name.to_ascii_lowercase()),
                    path.to_string(),
                );
            }
        }
        Self {
            report,
            by_path,
            items,
            by_resource: HashMap::new(),
            by_data: HashMap::new(),
            by_id: HashMap::new(),
            assets: Vec::new(),
            total: 0,
        }
    }

    /// The resource a `ResourcePackageItem` names.
    fn find_item(&self, package: &str, item: &str) -> Option<usize> {
        if package.contains("..") || item.contains("..") {
            return None;
        }
        let pkg = package.to_ascii_lowercase();
        let path = self
            .items
            .get(&(pkg.clone(), item.to_ascii_lowercase()))
            .map_or(item, String::as_str);
        let candidates = [
            format!("staticresources/{pkg}/{}", resource_key(path)),
            format!("staticresources/{pkg}/{}", resource_key(item)),
        ];
        candidates.iter().find_map(|c| self.by_path.get(c).copied())
    }

    /// The image a url value names (`ResourcePackageItem`, a `data:` literal, or a theme string).
    fn url(&mut self, url: &Value) -> Option<Arc<ImageInfo>> {
        let expr = url.get("expr").unwrap_or(url);
        let source = if let Some(item) = expr.get("ResourcePackageItem") {
            let package = item.get("PackageName").and_then(Value::as_str)?;
            let name = item.get("ItemName").and_then(Value::as_str)?;
            Source::Resource(self.find_item(package, name)?)
        } else {
            let text = match expr.get("Literal").and_then(|l| l.get("Value")) {
                Some(v) => v.as_str()?,
                None => expr.as_str()?,
            };
            let text = text.trim();
            let text = text
                .strip_prefix('\'')
                .and_then(|t| t.strip_suffix('\''))
                .unwrap_or(text);
            if !text.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
                // Web links are never fetched.
                return None;
            }
            Source::Data(text)
        };
        self.resolve(source)
    }

    fn resolve(&mut self, source: Source<'_>) -> Option<Arc<ImageInfo>> {
        match source {
            Source::Resource(i) => {
                if let Some(found) = self.by_resource.get(&i) {
                    return found.clone();
                }
                let report = self.report;
                let found = report.resources.get(i).and_then(|r| self.register(&r.bytes));
                self.by_resource.insert(i, found.clone());
                found
            }
            Source::Data(text) => {
                let key = (text.len(), bicraft_env::files::fnv(text.as_bytes()));
                if let Some(found) = self.by_data.get(&key) {
                    return found.clone();
                }
                let found = decode_data_url(text).and_then(|bytes| self.register(&bytes));
                self.by_data.insert(key, found.clone());
                found
            }
        }
    }

    /// Hashes, sniffs and records an image; `None` past the caps or for an unsupported type.
    fn register(&mut self, bytes: &[u8]) -> Option<Arc<ImageInfo>> {
        let len = bytes.len();
        if len == 0 || len > MAX_IMAGE_BYTES {
            return None;
        }
        let (mime, size) = sniff(bytes)?;
        let digest = sha256(bytes);
        let id = bicraft_env::encode::hex(digest.get(..ID_HEX / 2)?);
        if let Some(found) = self.by_id.get(&id) {
            return Some(Arc::clone(found));
        }
        if self.assets.len() >= MAX_IMAGES {
            return None;
        }
        let total = self
            .total
            .checked_add(len)
            .filter(|t| *t <= MAX_IMAGES_TOTAL_BYTES)?;
        self.total = total;
        let info = Arc::new(ImageInfo {
            id: id.clone(),
            mime,
            width: size.map(|s| s.0),
            height: size.map(|s| s.1),
        });
        self.by_id.insert(id.clone(), Arc::clone(&info));
        self.assets.push(SnapshotAsset {
            id,
            mime,
            bytes: Arc::from(bytes),
        });
        Some(info)
    }

    /// An `image` property: `{image: {url, scaling}}` (report objects) or `{url, scaling}`
    /// (theme styles).
    fn image_prop(&mut self, entry: &Value, from_theme: bool) -> Option<Placed> {
        let prop = if from_theme {
            entry.get("image")?
        } else {
            entry.get("properties")?.get("image")?
        };
        let inner = prop.get("image").unwrap_or(prop);
        let image = self.url(inner.get("url")?)?;
        Some(Placed {
            image,
            fit: inner.get("scaling").and_then(text_value).and_then(fit_name),
        })
    }

    /// What the picture `b` was laid from, as the windows that lay one show it.
    fn laid(&self, b: &Placed) -> Option<Value> {
        let bytes = &self.assets.iter().find(|a| a.id == b.image.id)?.bytes;
        let laid = crate::page_ground::Laid::of(bytes)?;
        Some(json!({laid.param(): laid.settings}))
    }

    /// The highest-priority entry (entries are lowest priority first) that sets an image.
    fn first_image(&mut self, entries: &[(&Value, bool)]) -> Option<Placed> {
        entries
            .iter()
            .rev()
            .find_map(|(entry, from_theme)| self.image_prop(entry, *from_theme))
    }
}

/// A literal (`{"expr": {"Literal": {"Value": "'Fit'"}}}`) or a plain theme string.
fn text_value(v: &Value) -> Option<&str> {
    let s = match v
        .get("expr")
        .and_then(|e| e.get("Literal"))
        .and_then(|l| l.get("Value"))
    {
        Some(x) => x.as_str()?,
        None => v.as_str()?,
    };
    let s = s.trim();
    Some(
        s.strip_prefix('\'')
            .and_then(|t| t.strip_suffix('\''))
            .unwrap_or(s),
    )
}

/// `Normal` / `Fit` / `Fill` (as stored) → lower case; anything else is dropped.
fn fit_name(s: &str) -> Option<String> {
    ["normal", "fit", "fill"]
        .into_iter()
        .find(|n| n.eq_ignore_ascii_case(s))
        .map(str::to_string)
}

fn collect(r: &Report, theme: Option<&Theme>) -> ReportImages {
    let mut c = Collector::new(r);
    let mut out = ReportImages::default();
    for p in &r.pages {
        let wallpaper = c.first_image(&theme::page_entries(p, theme, "outspace"));
        let background = c.first_image(&theme::page_entries(p, theme, "background"));
        if wallpaper.is_some() || background.is_some() {
            let laid = background.as_ref().and_then(|b| c.laid(b));
            out.pages.insert(
                p.name.clone(),
                PageImages {
                    wallpaper,
                    background,
                    laid,
                },
            );
        }
        for v in &p.visuals {
            let image = if v
                .visual_type
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case("image"))
            {
                visual_image(&mut c, v, theme)
            } else {
                None
            };
            let background = c.first_image(&theme::visual_sources(v, theme, "background"));
            let button = if v
                .visual_type
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case("actionButton"))
            {
                button_images(&mut c, v)
            } else {
                Vec::new()
            };
            let plot = match v.visual_type.as_deref().is_some_and(crate::rich::has_plot_image) {
                true => c.first_image(&theme::visual_sources(v, theme, "plotArea")),
                false => None,
            };
            if image.is_some() || background.is_some() || plot.is_some() || !button.is_empty() {
                out.visuals.insert(
                    (p.name.clone(), v.name.clone()),
                    VisualImages {
                        icon: image.as_ref().and_then(|_| crate::icons::icon_of(r, v)),
                        image,
                        background,
                        plot_laid: plot.as_ref().and_then(|p| c.laid(p)),
                        plot,
                        button,
                    },
                );
            }
        }
    }
    for h in crate::patterns::held(r) {
        if let Some(i) = c.register(&h.png)
            && let (Some(w), Some(high)) = (i.width, i.height)
        {
            let opaque = bicraft_render::pictures::png_opaque(&h.png);
            let x = json!({"id": i.id, "w": w, "h": high, "opaque": opaque});
            out.patterns.push((h.name, x));
        }
    }
    for v in crate::custom_visuals::gallery(r) {
        let icon = v.icon.and_then(|url| c.resolve(Source::Data(&url)));
        out.custom.push(CustomVisual {
            name: v.name,
            display_name: v.display_name,
            icon,
            roles: v.roles,
        });
    }
    for (b, embedded) in crate::builtin_visuals::gallery(r) {
        let icon = (b.icon)(b.guid).ok().and_then(|png| c.register(&png));
        out.bicraft.push(BicraftVisual {
            name: b.name,
            guid: b.guid,
            display_name: b.display_name,
            version: b.version,
            embedded,
            earlier: embedded && crate::builtin_visuals::draws_earlier(r, b),
            identity: !embedded || crate::builtin_visuals::draws_identity(r, b),
            icons: !embedded || crate::builtin_visuals::draws_icons(r, b),
            motifs: !embedded || crate::builtin_visuals::draws_motifs(r, b),
            parted: !embedded || crate::builtin_visuals::parts_areas(r, b),
            older: embedded.then(|| crate::builtin_visuals::earlier(r, b)).flatten(),
            icon,
        });
    }
    out.assets = c.assets;
    out
}

/// A button's fill images and custom icons, per state: the `image` of its `fill` and `icon`
/// entries whose selector is the state (the `default` state also from the entry without one).
fn button_images(c: &mut Collector<'_>, v: &Visual) -> Vec<(&'static str, &'static str, Placed)> {
    let mut out = Vec::new();
    let objects = v.visual_extra.get("objects");
    for (object, key) in [("fill", "fill_image"), ("icon", "icon_image")] {
        let list = objects
            .and_then(|o| o.get(object))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for state in ["default", "hover", "press", "disabled"] {
            let id = |e: &&Value| {
                e.get("selector")
                    .and_then(|x| x.get("id"))
                    .and_then(Value::as_str)
                    == Some(state)
            };
            let found = list.iter().take(64).find(id).or_else(|| {
                (state == "default")
                    .then(|| {
                        list.iter()
                            .take(64)
                            .find(|e| e.get("selector").is_none_or(Value::is_null))
                    })
                    .flatten()
            });
            if let Some(placed) = found.and_then(|e| c.image_prop(e, false)) {
                out.push((state, key, placed));
            }
        }
    }
    out
}

/// An image visual's picture: `general.imageUrl`, scaled by `imageScaling.imageScalingType`.
fn visual_image(c: &mut Collector<'_>, v: &Visual, theme: Option<&Theme>) -> Option<Placed> {
    let url = theme::visual_sources(v, theme, "general")
        .into_iter()
        .rev()
        .find_map(|(entry, from_theme)| {
            if from_theme {
                entry.get("imageUrl")
            } else {
                entry.get("properties")?.get("imageUrl")
            }
        })?;
    let image = c.url(url)?;
    let fit = theme::visual_sources(v, theme, "imageScaling")
        .into_iter()
        .rev()
        .find_map(|(entry, from_theme)| {
            let x = if from_theme {
                entry.get("imageScalingType")
            } else {
                entry.get("properties")?.get("imageScalingType")
            }?;
            text_value(x).and_then(fit_name)
        });
    Some(Placed { image, fit })
}

// ---------------------------------------------------------------------------------------------
// bytes
// ---------------------------------------------------------------------------------------------

/// The image type from the bytes, and the pixel size when the header gives it.
pub(crate) fn sniff(b: &[u8]) -> Option<(&'static str, Option<(u32, u32)>)> {
    let be16 = |i: usize| -> Option<u32> { Some(u32::from(*b.get(i)?) << 8 | u32::from(*b.get(i + 1)?)) };
    let le16 = |i: usize| -> Option<u32> { Some(u32::from(*b.get(i)?) | u32::from(*b.get(i + 1)?) << 8) };
    let be32 = |i: usize| -> Option<u32> { Some(be16(i)? << 16 | be16(i + 2)?) };
    let le24 = |i: usize| -> Option<u32> { Some(le16(i)? | u32::from(*b.get(i + 2)?) << 16) };
    let sane = |w: u32, h: u32| (w > 0 && h > 0 && w <= 1 << 20 && h <= 1 << 20).then_some((w, h));
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let size = (b.get(12..16) == Some(b"IHDR"))
            .then(|| Some((be32(16)?, be32(20)?)))
            .flatten()
            .and_then(|(w, h)| sane(w, h));
        return Some(("image/png", size));
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return Some(("image/gif", le16(6).zip(le16(8)).and_then(|(w, h)| sane(w, h))));
    }
    if b.starts_with(b"\xFF\xD8\xFF") {
        let held = bicraft_render::photo::orientation(b);
        let size = jpeg_size(b).map(|(w, h)| {
            if bicraft_render::photo::on_its_side(held) {
                (h, w)
            } else {
                (w, h)
            }
        });
        return Some(("image/jpeg", size.and_then(|(w, h)| sane(w, h))));
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        let size = match b.get(12..16) {
            Some(b"VP8X") => le24(24)
                .zip(le24(27))
                .map(|(w, h)| (w.saturating_add(1), h.saturating_add(1))),
            Some(b"VP8 ") if b.get(23..26) == Some(b"\x9d\x01\x2a") => {
                le16(26).zip(le16(28)).map(|(w, h)| (w & 0x3fff, h & 0x3fff))
            }
            Some(b"VP8L") if b.get(20) == Some(&0x2f) => (|| {
                let (b0, b1, b2, b3) = (
                    u32::from(*b.get(21)?),
                    u32::from(*b.get(22)?),
                    u32::from(*b.get(23)?),
                    u32::from(*b.get(24)?),
                );
                Some((
                    1 + (b0 | (b1 & 0x3f) << 8),
                    1 + (b1 >> 6 | b2 << 2 | (b3 & 0x0f) << 10),
                ))
            })(),
            _ => None,
        };
        return Some(("image/webp", size.and_then(|(w, h)| sane(w, h))));
    }
    if let Some((w, h)) = bicraft_render::bmp::size(b) {
        return Some(("image/bmp", sane(w, h)));
    }
    is_svg(b).then_some(("image/svg+xml", None))
}

/// Width and height from the first JPEG start-of-frame segment.
fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2usize;
    for _ in 0..10_000 {
        if *b.get(i)? != 0xFF {
            return None;
        }
        let mut m = *b.get(i + 1)?;
        while m == 0xFF {
            i += 1;
            m = *b.get(i + 1)?;
        }
        if m == 0x01 || (0xD0..=0xD9).contains(&m) {
            i += 2;
            continue;
        }
        let len = usize::from(*b.get(i + 2)?) << 8 | usize::from(*b.get(i + 3)?);
        if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            let h = u32::from(*b.get(i + 5)?) << 8 | u32::from(*b.get(i + 6)?);
            let w = u32::from(*b.get(i + 7)?) << 8 | u32::from(*b.get(i + 8)?);
            return Some((w, h));
        }
        if len < 2 {
            return None;
        }
        i = i.checked_add(2)?.checked_add(len)?;
    }
    None
}

/// An SVG document: after an optional BOM, whitespace, XML declaration, comments and doctype,
/// the root element is `<svg`.
fn is_svg(b: &[u8]) -> bool {
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b);
    let mut rest = b.get(..b.len().min(64 * 1024)).unwrap_or(b);
    for _ in 0..64 {
        while let Some((first, tail)) = rest.split_first() {
            if first.is_ascii_whitespace() {
                rest = tail;
            } else {
                break;
            }
        }
        let skip_to = |rest: &[u8], end: &[u8]| -> Option<usize> {
            rest.windows(end.len())
                .position(|w| w == end)
                .map(|p| p + end.len())
        };
        let next = if rest.starts_with(b"<?") {
            skip_to(rest, b"?>")
        } else if rest.starts_with(b"<!--") {
            skip_to(rest, b"-->")
        } else if rest.starts_with(b"<!") {
            skip_to(rest, b">")
        } else {
            return rest.len() > 4
                && rest.get(..4).is_some_and(|p| p.eq_ignore_ascii_case(b"<svg"))
                && rest
                    .get(4)
                    .is_some_and(|c| c.is_ascii_whitespace() || *c == b'>' || *c == b'/');
        };
        match next.and_then(|n| rest.get(n..)) {
            Some(r) => rest = r,
            None => return false,
        }
    }
    false
}

/// The bytes of a `data:` URL (`;base64` or percent-encoded).
pub(crate) fn decode_data_url(url: &str) -> Option<Vec<u8>> {
    if url.len() > MAX_DATA_URL_CHARS {
        return None;
    }
    let (head, data) = url.get(5..)?.split_once(',')?;
    if head
        .rsplit(';')
        .next()
        .is_some_and(|p| p.trim().eq_ignore_ascii_case("base64"))
    {
        bicraft_env::encode::unbase64(data)
    } else {
        Some(bicraft_env::encode::unpercent(data))
    }
}

/// SHA-256 (FIPS 180-4).
/// The id an image is served under: the first 32 hex digits of its SHA-256.
pub(crate) fn asset_id(bytes: &[u8]) -> String {
    let mut id = String::with_capacity(ID_HEX);
    for b in sha256(bytes).iter().take(ID_HEX / 2) {
        id.push_str(&format!("{b:02x}"));
    }
    id
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut tail = Vec::with_capacity(128);
    let full = data.len() - data.len() % 64;
    tail.extend_from_slice(data.get(full..).unwrap_or_default());
    tail.push(0x80);
    while tail.len() % 64 != 56 {
        tail.push(0);
    }
    tail.extend_from_slice(&bit_len.to_be_bytes());
    let blocks = data
        .get(..full)
        .unwrap_or_default()
        .as_chunks::<64>()
        .0
        .iter()
        .chain(tail.as_chunks::<64>().0.iter());
    let mut w = [0u32; 64];
    for block in blocks {
        for (slot, word) in w.iter_mut().zip(block.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let at = |j: usize| w.get(j).copied().unwrap_or(0);
            let (w15, w2) = (at(i - 15), at(i - 2));
            let s0 = w15.rotate_right(7) ^ w15.rotate_right(18) ^ (w15 >> 3);
            let s1 = w2.rotate_right(17) ^ w2.rotate_right(19) ^ (w2 >> 10);
            let next = at(i - 16)
                .wrapping_add(s0)
                .wrapping_add(at(i - 7))
                .wrapping_add(s1);
            if let Some(slot) = w.get_mut(i) {
                *slot = next;
            }
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for (k, wi) in K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(*k)
                .wrapping_add(*wi);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 32];
    for (chunk, x) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        *chunk = x.to_be_bytes();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(d: &[u8]) -> String {
        d.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn sha256_vectors() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        let million = vec![b'a'; 1_000_000];
        assert_eq!(
            hex(&sha256(&million)),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn sniffing_and_sizes() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&[0, 0, 0, 7, 0, 0, 0, 3]);
        assert_eq!(sniff(&png), Some(("image/png", Some((7, 3)))));
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n"), Some(("image/png", None)));
        assert_eq!(
            sniff(b"GIF89a\x10\x00\x20\x00"),
            Some(("image/gif", Some((16, 32))))
        );
        // SOI, APP0 (len 4), SOF0 with height 0x0102 and width 0x0304
        let jpeg = b"\xFF\xD8\xFF\xE0\x00\x04ab\xFF\xC0\x00\x11\x08\x01\x02\x03\x04";
        assert_eq!(sniff(jpeg), Some(("image/jpeg", Some((0x0304, 0x0102)))));
        assert_eq!(sniff(b"\xFF\xD8\xFF\xE0\x00\x01"), Some(("image/jpeg", None)));
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X".to_vec();
        webp.extend_from_slice(&[0; 8]);
        webp.extend_from_slice(&[9, 0, 0, 4, 0, 0]);
        assert_eq!(sniff(&webp), Some(("image/webp", Some((10, 5)))));
        for svg in [
            &b"<svg xmlns='http://www.w3.org/2000/svg'/>"[..],
            b"\xEF\xBB\xBF<?xml version='1.0'?>\n<!-- c --><!DOCTYPE svg><SVG width='1'>",
        ] {
            assert_eq!(sniff(svg), Some(("image/svg+xml", None)));
        }
        for not in [
            &b"<html><svg></svg></html>"[..],
            b"<svgx>",
            b"<!-- never closed",
            b"",
            b"BM\0\0",
            b"{\"name\": \"theme\"}",
        ] {
            assert_eq!(sniff(not), None);
        }
    }

    #[test]
    fn data_urls() {
        assert_eq!(
            decode_data_url("data:image/png;base64,iVBORw0KGgo=").unwrap(),
            b"\x89PNG\r\n\x1a\n"
        );
        assert_eq!(decode_data_url("data:image/svg+xml,%3Csvg%3E").unwrap(), b"<svg>");
        assert_eq!(decode_data_url("data:;base64,@@"), None);
        assert_eq!(decode_data_url("data:nocomma"), None);
        assert_eq!(bicraft_env::encode::unpercent("%zz%4"), b"%zz%4");
    }
}

#[cfg(test)]
#[path = "images_tests.rs"]
mod session_tests;
