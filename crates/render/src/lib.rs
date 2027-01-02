//! L4: renders report pages to PNG from a viewer snapshot (`docs/dev/viewer.md`, "The snapshot") in pure
//! Rust, so agents can look at a page without Power BI Desktop (`report.render`,
//! `bicraft-cli render`). The drawing is a port of the live viewer's (`crates/view/src/page.html`):
//! same layout, theme, evaluated data, slicer selections, images, text boxes, titles, conditional
//! formatting and backgrounds. Rasterization: tiny-skia; glyphs: skrifa over the system's
//! fonts (Segoe UI…) with the bundled Selawik (SIL OFL) as fallback. See `docs/dev/render.md`.
//!
//! The renderer only reads JSON: it knows neither the engine nor the formats, and depends only on the crates of words,
//! icons and outlines below it (`locale`, `visuals`, `lucide`, `parts`, `env`).
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]
// Drawing calls take positions, sizes and styles: long argument lists are the clearer form here.
#![allow(clippy::too_many_arguments, clippy::type_complexity)]

pub mod anomaly;
mod axes;
mod axis_rows;
pub mod bidi;
pub mod bmp;
mod bodies;
mod breaks;
pub mod bvis;
mod canvas;
pub mod chart_pack;
mod charts;
mod clear;
pub mod continents;
pub mod crowd;
pub mod cuts;
mod data;
pub mod decomp;
pub mod direction;
mod dots;
mod emoji;
mod error_text;
pub mod face_server;
pub mod fallback;
mod fmt;
pub mod font_mend;
mod fonts;
pub mod forecast;
pub mod further;
pub mod gantt;
pub mod geo;
pub mod geonames;
mod heat;
pub mod hits;
pub mod hover;
mod icc;
pub mod identity;
mod imgs;
pub mod inks;
mod item_scroll;
mod kept_grid;
mod kept_visuals;
mod keyinf;
mod lacks;
pub mod legends;
pub mod limits;
pub mod lines;
pub mod look;
mod map_layers;
mod maps;
pub mod motif;
pub mod named;
mod nothing;
pub mod own_hits;
mod own_words;
mod parts;
mod past;
mod pdf;
pub mod pdf_read;
pub mod phone;
pub mod phone_page;
pub mod photo;
pub mod pictures;
mod pie_labels;
pub mod places;
mod plot_ground;
mod readable;
pub mod recompose;
pub mod regions;
mod ribbon;
mod room;
pub mod row_set;
mod runs;
mod sampling;
mod shapes;
mod side_legend;
pub mod slicer_levels;
mod slicers;
pub mod spec;
mod state;
pub mod states;
mod strips;
mod tables;
pub mod text_lines;
mod timeaxis;
mod told;
pub mod towns;
mod ttf_subset;
pub mod value_icons;
pub mod visual_words;
pub mod whole;
pub mod without;
pub mod words;
pub mod zones;

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;

use bicraft_locale::collation::TextOrder;
use serde_json::Value;

pub use crate::canvas::TextRun;
use crate::canvas::{Anchor, Base, Canvas, Rgb, Text};
/// The steps of each category of a waterfall with a breakdown, from which the engine cuts a
/// window of them (`visual.rows`, #35).
pub use crate::chart_pack::gauge::scale_commas;
pub use crate::charts::waterfall_steps;
use crate::charts::{BarOpts, Bx, LineOpts};
use crate::data::{Ctx, Fmt, PT, arr, auto_title, clampf, fit_of, get, img_of, key_of, nk, opacity_of, sk};
/// The date labels of BIcraft's custom visuals (twin of their TypeScript `dateLabel`); a value's
/// text as a cell or a slicer's item shows it.
pub use crate::data::{clip, mark_texts, sort_keys_of};
pub use crate::fmt::{
    date_label, infinite_name, number_label, number_text_ungrouped, value_text, visual_date_format,
};
pub use crate::fonts::{
    BUNDLED_FALLBACKS, BUNDLED_SCRIPTS, CARLITO_BOLD, CARLITO_BOLD_ITALIC, CARLITO_ITALIC, CARLITO_REGULAR,
    Font, FontBook, NOTO_EMOJI, NOTO_SANS_BOLD, NOTO_SANS_MATH, NOTO_SANS_MONO, NOTO_SANS_REGULAR,
    NOTO_SANS_SYMBOLS, NOTO_SANS_SYMBOLS2, SELAWIK_BOLD, SELAWIK_LIGHT, SELAWIK_REGULAR, SELAWIK_SEMIBOLD,
    system_font_dirs,
};
/// The points a chart over a continuous axis draws, from which the engine cuts its rows
/// (`visual.rows`, #35).
pub use crate::sampling::{
    Kept, MAX_POINTS, continuous_keep, keep_numbered, keep_points, most_bins, place_of, point_columns,
};
pub use crate::state::{DataKind, DataState, data_state, data_state_of};
/// A matrix's body rows, from which the engine cuts a window of them (`visual.rows`, #35).
pub use crate::tables::{MAX_MATRIX_COLUMNS, RowKind, matrix_outline};

/// A conditional-formatting icon (`CircleHigh`, `TrafficLow`, `ColoredArrowUp`…) drawn as the
/// tables draw it, in a `px`×`px` RGBA image (not premultiplied, rows top to bottom): the
/// conditional-formatting dialog's icon lists and preview show the same icons. `None` for a
/// size outside 1–256.
pub fn icon_rgba(name: &str, px: u32) -> Option<Vec<u8>> {
    if !(1..=256).contains(&px) {
        return None;
    }
    let size = px as f32;
    let mut cv = canvas::Canvas::new(size, size, 1.0)?;
    tables::draw_icon(&mut cv, name, 0.0, 0.0, size);
    let mut out = Vec::with_capacity((px * px * 4) as usize);
    for p in cv.pm.pixels() {
        let c = p.demultiply();
        out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Some(out)
}

/// Image bytes (an SVG, a PNG…) drawn `px` × `px` as straight RGBA, through the renderer's own
/// decoder and its caps (`None` when they do not decode or `px` is outside 1 to 256).
pub fn image_rgba(bytes: &[u8], px: u32) -> Option<Vec<u8>> {
    if !(1..=256).contains(&px) {
        return None;
    }
    let pm = imgs::decode(bytes)?.pixmap(px, px)?;
    if pm.width() != px || pm.height() != px {
        return None;
    }
    let mut out = Vec::with_capacity((px * px * 4) as usize);
    for p in pm.pixels() {
        let c = p.demultiply();
        out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Some(out)
}

/// The colours the pages of snapshot `snap` draw their series and categories with, in order, as
/// `#RRGGBB`: the report theme's data colours, else the palette Desktop uses for that report (the
/// Format visual pane shows a series' colour with it before one is set).
pub fn data_colors(snap: &Value) -> Vec<String> {
    let theme = snap
        .get("report")
        .and_then(|r| r.get("theme"))
        .unwrap_or(&Value::Null);
    data::palette(theme)
        .iter()
        .map(|c| format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2))
        .collect()
}

/// Image bytes by snapshot image id.
pub trait Assets {
    fn get(&self, id: &str) -> Option<&[u8]>;
}
impl Assets for HashMap<String, Vec<u8>> {
    fn get(&self, id: &str) -> Option<&[u8]> {
        HashMap::get(self, id).map(Vec::as_slice)
    }
}
impl Assets for HashMap<String, Arc<[u8]>> {
    fn get(&self, id: &str) -> Option<&[u8]> {
        HashMap::get(self, id).map(|b| &b[..])
    }
}

/// Rendering options.
#[derive(Debug, Clone)]
pub struct RenderOptions {
    /// Says a sentence of the engine's in a language (the snapshot's own code for it), for the error drawn in
    /// place of a visual's values; `None`: as the engine wrote it, in English.
    pub engine_words: Option<fn(&str, &str) -> String>,
    /// Device pixels per report pixel (default 1).
    pub scale: f32,
    /// Keeps each visual's picture with the fonts, for the next drawing to take those that have not changed: for a
    /// window, which draws a page again at each click.
    pub keep: bool,
    /// Index the system's font directories (else only `font_dirs` and the bundled fallback).
    pub system_fonts: bool,
    /// More font directories.
    pub font_dirs: Vec<PathBuf>,
    /// Largest image (device pixels); the scale is lowered to fit.
    pub max_pixels: u64,
    /// Draw the "no data" / "filters ignored" badges.
    pub badges: bool,
    /// Formatting culture override (numbers, dates, automatic titles); `None` formats in the
    /// snapshot's model culture (`model.culture`, as Desktop and the live viewer do), en-US when
    /// the model has none. Not the translation culture (`display_culture`, M10.4).
    pub culture: Option<String>,
    /// Return every drawn text run in [`PageImage::texts`] (render oracle text check).
    pub text_dump: bool,
    /// Give a chart's values as a table that is read, not seen, in a PDF ([`render_pdf`]); off
    /// where its reader may not have them as data.
    pub data_tables: bool,
    /// Record the hit map in [`PageImage::hits`]: where clicks land and the `view.interact`
    /// action each sends (a native front end, `apps/bicraft-desktop`).
    pub hits: bool,
    /// Return the pixels in [`PageImage::rgba`] (premultiplied RGBA, row-major) instead of a PNG.
    pub raw: bool,
    /// Draw upright text with subpixel (LCD, RGB stripes) antialiasing where it lands on opaque
    /// pixels, for a page shown 1:1 on a screen of low DPI (the app's pages, `crates/ui`); off by
    /// default: files, goldens and PDF keep grayscale text (docs/dev/render.md, "Subpixel text").
    pub lcd_text: bool,
    /// Draw the page with the high-contrast palette (`Rgb::high_contrast`: black page, white
    /// text, bright series colours; images unchanged): the app's view-only option, never
    /// written to a file (docs/dev/render.md, "High contrast").
    pub high_contrast: bool,
    /// Where the reader's pointer is: that button, shape or navigator button is drawn in its
    /// hover (or press) state ([`states::Pointer`]); `None` for files and exports.
    pub pointer: Option<states::Pointer>,
    /// The reader's view of each Gantt on the page, by visual name: its first line shown and
    /// its time line's zoom ([`gantt::View`]); the app's view state, never written to a file.
    /// Empty: every Gantt from its first line over its whole time line.
    pub gantt: HashMap<String, gantt::View>,
    /// The reader's scroll position in each visual of the page whose items overflow it, by
    /// visual name: the first item shown (a table's or matrix's body row, a multi-row card's
    /// card, a chart's category or a waterfall's step), clamped so that the last item given
    /// ends the view; a grid's first column shown under [`hits::across_key`], a legend's first
    /// entry under [`hits::legend_key`]. The app's view state, never written to a file (#35). Empty: every visual from its first item.
    pub scroll: HashMap<String, usize>,
    /// Draw every tree of a BIcraft Org Chart whole, its boxes as small as that takes: for a front
    /// end where the reader cannot move one larger than its visual (the live viewer's page).
    pub whole_trees: bool,
    /// The visuals whose rows past those the snapshot gives the app reads as the reader scrolls
    /// (`visual.rows`, #35), by visual name: a table's scroll range then spans its whole result
    /// (`data.total_rows`), and the rows not given yet are left blank until they come
    /// ([`RenderOptions::windows`]). The app's view state; empty for files and exports.
    pub read_further: std::collections::HashSet<String>,
    /// A window of a visual's rows read past those the snapshot gives (the `data` of
    /// `visual.rows`, its `offset` the window's first row in the whole result), by visual name:
    /// drawn instead of the snapshot's `data`. The app's view state; empty for files and exports.
    pub windows: HashMap<String, std::sync::Arc<Value>>,
    /// The visuals whose rows past those the snapshot gives could not be read, by visual name, each
    /// with why (`visual.rows`'s refusal): drawn from the snapshot's rows, over a line that says so
    /// ([`further::Unread`]).
    pub unread: HashMap<String, String>,
    /// The reader's today (an OLE serial day, local date): the Gantts draw a today line where it
    /// falls on their time line. The app's view option; `None` (files, exports, goldens): no line.
    pub today: Option<f64>,
    /// The author's grid (the app's View › Gridlines): dots over the page background and image,
    /// under the visuals; `None` for files and exports, never written to a file.
    pub grid: Option<GridDots>,
    /// Only this part of the page (its left, top, width and height in report pixels): what a window shows of a
    /// page brought far nearer. The image is that part, and so are its hits' places; `None`: the whole page.
    pub part: Option<[f32; 4]>,
    /// The picture is not drawn again as the reader scrolls (BIcraft's visuals in the HTML viewer): with
    /// `hits`, a legend out of room then has its "+7" but no scroll bar.
    pub still: bool,
    /// Leave the page's wallpaper, colour and image out: the picture is transparent where no visual
    /// draws (a visual's picture laid over a page drawn by others, the HTML viewer's).
    pub clear: bool,
    /// The visuals of ours, by name, whose zones are told ([`PageImage::zones`]).
    pub zones_of: Vec<String>,
}

/// The dots of the author's grid ([`RenderOptions::grid`]), in report pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridDots {
    /// Distance between dots, across and down (at least 1).
    pub step: (f32, f32),
    /// Side of a dot.
    pub dot: f32,
    /// sRGB colour and alpha of the dots.
    pub rgba: [u8; 4],
}

/// Most grid dots drawn on a page; a finer grid is not drawn.
pub const MAX_GRID_DOTS: usize = 20_000;

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            keep: false,
            scale: 1.0,
            system_fonts: true,
            font_dirs: Vec::new(),
            max_pixels: 40_000_000,
            badges: true,
            culture: None,
            text_dump: false,
            data_tables: true,
            hits: false,
            raw: false,
            lcd_text: false,
            high_contrast: false,
            pointer: None,
            engine_words: None,
            gantt: HashMap::new(),
            scroll: HashMap::new(),
            whole_trees: false,
            read_further: std::collections::HashSet::new(),
            windows: HashMap::new(),
            unread: HashMap::new(),
            today: None,
            grid: None,
            part: None,
            still: false,
            clear: false,
            zones_of: Vec::new(),
        }
    }
}

/// How the note of a visual begins to say which of its filters could not be read.
const FILTERS_IGNORED: &str = "filters ignored: ";

/// Why visual `v` shows figures without some of its filters ([`VisualNote::unfiltered`]): in its data, in the
/// estimate of a key influencers visual, or in a text or a title that a measure gives.
fn unfiltered(v: &Value) -> Option<String> {
    let ignored = |d: &&Value| get(d, "filters_ignored") == &Value::Bool(true);
    [get(v, "data"), get(get(v, "key_influencers"), "estimate")]
        .into_iter()
        .filter(|d| sk(d, "status") == "ok")
        .chain([v])
        .find(ignored)
        .map(|d| match sk(d, "filters_ignored_reason") {
            "" => "filters not applied".into(),
            why => data::clip(why, 600),
        })
}

/// The note of a visual some of whose values are left without their dynamic format string
/// (`data.formats_reason`), with the filters left out when there are some.
fn no_format_note(reason: &str, ds: &data::Dataset) -> String {
    let filters = ds.note.as_ref().map(|n| format!("; {FILTERS_IGNORED}{n}"));
    format!(
        "dynamic format strings: not applied: {reason}{}",
        filters.unwrap_or_default()
    )
}

/// What happened to one visual.
#[derive(Debug, Clone, PartialEq)]
pub struct VisualNote {
    pub name: String,
    pub visual_type: String,
    /// `drawn`, `error` (it says why it can't show its data), `pending` (its data is not read yet),
    /// `no_data` (the report has none yet), `preview` (drawn without a format or a bound value the
    /// engine could not compute), `placeholder` (a type the renderer does not draw), `blank` (a data visual with no field bound: the empty-visual prompt)
    /// `estimate` (a key influencers visual drawn from BIcraft's own estimate, never Power BI's result) or `skipped` (outside the page, too large). A visual drawn from an empty dataset is still
    /// `drawn`: see [`VisualNote::data`].
    pub status: &'static str,
    pub note: Option<String>,
    /// Its figures are shown without some of their filters, whose conditions could not be read, and why
    /// (`filters_ignored_reason`): also in `note`, among the rest.
    pub unfiltered: Option<String>,
    /// The series of a bar, column or combo chart whose labels lie inside their bars with a
    /// contrast under 4.5:1, with their lowest ratio.
    pub faint_labels: Vec<(String, f32)>,
    /// What the evaluated dataset holds, independent of what was drawn ([`data_state`]).
    pub data: DataState,
    /// How long drawing it took, in milliseconds (a monotonic clock, the browser's too; `None` for a
    /// visual not drawn): the app's Performance analyzer reports it as BIcraft's render time.
    pub render_ms: Option<f64>,
    /// The runs of [`PageImage::texts`] this visual drew (empty without
    /// [`RenderOptions::text_dump`]).
    pub texts: std::ops::Range<usize>,
}

/// The monotonic clock of [`VisualNote::render_ms`]: `std::time::Instant`, and in the browser
/// (wasm32, where `std`'s panics) `web-time`'s, over the page's `performance.now()`.
mod clock {
    #[cfg(not(target_arch = "wasm32"))]
    use std::time::Instant;
    #[cfg(target_arch = "wasm32")]
    use web_time::Instant;

    pub fn start() -> Instant {
        Instant::now()
    }

    pub fn elapsed_ms(s: Instant) -> f64 {
        (s.elapsed().as_secs_f64() * 1_000_000.0).round() / 1000.0
    }
}

/// A rendered page.
#[derive(Debug, Clone)]
pub struct PageImage {
    pub page: String,
    pub display_name: String,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub png: Vec<u8>,
    pub visuals: Vec<VisualNote>,
    /// The drawn text runs, when [`RenderOptions::text_dump`] is set.
    pub texts: Vec<TextRun>,
    /// The hit map, when [`RenderOptions::hits`] is set (back to front).
    pub hits: Vec<hits::Hit>,
    /// The line charts' plot areas, with their categories' tooltips ([`hover`]).
    pub plots: Vec<hover::Plot>,
    /// Where the zones of the visuals asked for ([`RenderOptions::zones_of`]) stand on the page.
    pub zones: Vec<zones::Zones>,
    /// Where the hits are, for a lookup at each move of the pointer ([`PageImage::hover`]).
    pub index: hover::Index,
    /// The tables' and matrices' body rows, drawn or scrolled out, when [`RenderOptions::hits`]
    /// is set ([`hits::GridRows`]).
    pub grids: Vec<hits::GridRows>,
    /// Premultiplied RGBA pixels (`width` × `height`), when [`RenderOptions::raw`] is set; `png` is
    /// then empty.
    pub rgba: Vec<u8>,
}

impl PageImage {
    /// The topmost hit under a point of the page (report pixels): what a click acts on.
    pub fn hit_at(&self, x: f32, y: f32) -> Option<&hits::Hit> {
        self.index.hit_at(&self.hits, x, y)
    }

    /// What the pointer reads there: more than what is right under it ([`hover::Index::hover`]).
    pub fn hover(&self, x: f32, y: f32) -> Option<hover::Hover<'_>> {
        self.index.hover(&self.hits, &self.plots, x, y)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenderError {
    NoReport,
    PageNotFound(String),
    TooLarge,
    Encode(String),
    Internal,
    /// The time a server gives a command is over (`bicraft_env::deadline`).
    OutOfTime,
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RenderError::NoReport => write!(f, "the snapshot has no report"),
            RenderError::PageNotFound(p) => write!(
                f,
                "no page `{p}` (use a page name, display name or 0-based index)"
            ),
            RenderError::TooLarge => write!(f, "the page is too large to render"),
            RenderError::Encode(e) => write!(f, "cannot encode the PNG: {e}"),
            RenderError::Internal => write!(f, "internal error while rendering"),
            RenderError::OutOfTime => write!(f, "the time this server gives a command is over"),
        }
    }
}
impl std::error::Error for RenderError {}

/// Most bubbles or areas a map draws.
pub const MAX_MAP_MARKS: usize = maps::MAX_MARKS;

/// Decodes image bytes as the renderer draws them (PNG, JPEG, GIF, WebP, SVG; sniffed by
/// content, size-capped, under `catch_unwind`, SVG references outside the bytes ignored) and
/// returns the natural size in CSS pixels. `None`: the renderer would not draw them.
pub fn image_size(bytes: &[u8]) -> Option<(f32, f32)> {
    let img = imgs::decode(bytes)?;
    let (w, h) = img.size();
    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some((w, h))
}

/// The index of a page by name, display name (case-insensitive) or 0-based index.
pub fn find_page(snapshot: &Value, sel: &str) -> Option<usize> {
    let pages = arr(get(get(snapshot, "report"), "pages"));
    if let Some(i) = pages.iter().position(|p| sk(p, "name") == sel) {
        return Some(i);
    }
    if let Some(i) = pages.iter().position(|p| sk(p, "display_name") == sel) {
        return Some(i);
    }
    if let Some(i) = pages
        .iter()
        .position(|p| sk(p, "display_name").eq_ignore_ascii_case(sel))
    {
        return Some(i);
    }
    sel.trim().parse::<usize>().ok().filter(|i| *i < pages.len())
}

/// The high-contrast report palette ([`RenderOptions::high_contrast`]) as `#rrggbb`, for pages
/// that style themselves with it (the HTML viewer's high-contrast tokens, crates/view).
pub fn high_contrast_palette() -> Vec<String> {
    canvas::HIGH_CONTRAST_COLORS
        .iter()
        .map(|c| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2))
        .collect()
}

/// Number of pages in the snapshot.
pub fn page_count(snapshot: &Value) -> usize {
    arr(get(get(snapshot, "report"), "pages")).len()
}

/// Renders page `index` of `snapshot` to PNG.
pub fn render_page(
    snapshot: &Value,
    index: usize,
    assets: &dyn Assets,
    fonts: &FontBook,
    opts: &RenderOptions,
) -> Result<PageImage, RenderError> {
    match catch_unwind(AssertUnwindSafe(|| {
        render_inner(snapshot, index, assets, fonts, opts)
    })) {
        Ok(r) => r,
        Err(_) => Err(RenderError::Internal),
    }
}

pub use crate::pdf::{PdfConformance, PdfFont};

/// One page of a PDF ([`render_pdf`]).
#[derive(Debug, Clone)]
pub struct PdfPageNote {
    pub index: usize,
    pub page: String,
    pub display_name: String,
    /// The PDF page's size in points (report pixels × 0.75).
    pub width_pt: f32,
    pub height_pt: f32,
    pub visuals: Vec<VisualNote>,
    /// Parts placed as images because their drawing is too large to record as vectors (a visual
    /// at a time; the whole page when the page itself is too large).
    pub raster_parts: usize,
}

/// A PDF of report pages.
#[derive(Debug, Clone)]
pub struct PdfDocument {
    pub bytes: Vec<u8>,
    pub pages: Vec<PdfPageNote>,
    pub fonts: Vec<PdfFont>,
}

/// Renders pages `pages` (indexes, in order) of `snapshot` to one PDF titled `title`: one PDF
/// page per report page at its size, vector paths and real text with embedded font subsets
/// (`docs/dev/render.md`, "PDF and printing"). `opts.scale` is the resolution of the images and of the parts
/// placed as images (2 when 1 or less is given; at most 4).
pub fn render_pdf(
    snapshot: &Value,
    pages: &[usize],
    assets: &dyn Assets,
    fonts: &FontBook,
    opts: &RenderOptions,
    title: &str,
) -> Result<PdfDocument, RenderError> {
    render_pdf_as(
        snapshot,
        pages,
        assets,
        fonts,
        opts,
        title,
        PdfConformance::default(),
    )
}

/// [`render_pdf`], identified as `conf` says (PDF/UA-1, PDF/A-2b).
pub fn render_pdf_as(
    snapshot: &Value,
    pages: &[usize],
    assets: &dyn Assets,
    fonts: &FontBook,
    opts: &RenderOptions,
    title: &str,
    conf: PdfConformance,
) -> Result<PdfDocument, RenderError> {
    pdf_with_cap(
        snapshot,
        pages,
        assets,
        fonts,
        opts,
        &PdfJob {
            title,
            cap: canvas::MAX_VECTOR_OPS,
            conf,
        },
    )
}

/// What a PDF is written as: its title, the most vector operations per canvas, what it
/// claims to conform to.
struct PdfJob<'a> {
    title: &'a str,
    cap: usize,
    conf: PdfConformance,
}

/// A page's drawing and its operations. Its pixels are painted only when something reads them:
/// a part with more operations than a canvas records, which the PDF holds as an image (known once
/// it is recorded, so the page is drawn again), and a high-contrast text, whose colour is chosen by
/// what lies under it.
fn record_page(
    snap: &Value,
    index: usize,
    assets: &dyn Assets,
    fonts: &FontBook,
    opts: &RenderOptions,
) -> Result<(Drawn, Option<(canvas::LayerBody, usize)>), RenderError> {
    if !opts.high_contrast {
        let unread = canvas::RecordOnly::new();
        let d = draw_page(snap, index, assets, fonts, opts)?;
        let body = d.cv.take_ops();
        if !unread.missed() {
            return Ok((d, body));
        }
    }
    let d = draw_page(snap, index, assets, fonts, opts)?;
    let body = d.cv.take_ops();
    Ok((d, body))
}

/// [`render_pdf`] as `job` says.
fn pdf_with_cap(
    snap: &Value,
    pages: &[usize],
    assets: &dyn Assets,
    fonts: &FontBook,
    opts: &RenderOptions,
    job: &PdfJob<'_>,
) -> Result<PdfDocument, RenderError> {
    match catch_unwind(AssertUnwindSafe(|| {
        pdf_inner(snap, pages, assets, fonts, opts, job)
    })) {
        Ok(r) => r,
        Err(_) => Err(RenderError::Internal),
    }
}

fn pdf_inner(
    snap: &Value,
    pages: &[usize],
    assets: &dyn Assets,
    fonts: &FontBook,
    opts: &RenderOptions,
    job: &PdfJob<'_>,
) -> Result<PdfDocument, RenderError> {
    let _vector = canvas::VectorScope::with_cap(job.cap);
    // high contrast: the colours recorded are the ones painted (`RenderOptions::high_contrast`)
    let _contrast = canvas::ContrastScope::new(opts.high_contrast);
    let scale = if opts.scale <= 1.0 {
        2.0
    } else {
        opts.scale.min(4.0)
    };
    let po = RenderOptions {
        scale,
        hits: false,
        text_dump: false,
        raw: true,
        // a file: grayscale text
        lcd_text: false,
        ..opts.clone()
    };
    let name = |i: &usize| {
        let page = arr(get(get(snap, "report"), "pages")).get(*i);
        page.map(|p| sk(p, "name").to_string()).unwrap_or_default()
    };
    let mut w = pdf::Writer::new(fonts, pages.iter().map(name).collect());
    let mut notes = Vec::new();
    for &i in pages {
        // a canvas side stays under the raster's limit (the page is still drawn in full)
        let page = arr(get(get(snap, "report"), "pages")).get(i);
        let side = page.map_or(1280.0, |p| {
            clampf(nk(p, "width", 1280.0) as f32, 1.0, 20_000.0).max(clampf(
                nk(p, "height", 720.0) as f32,
                1.0,
                20_000.0,
            ))
        });
        let po = RenderOptions {
            scale: po.scale.min(16_000.0 / side),
            ..po.clone()
        };
        let (d, body) = record_page(snap, i, assets, fonts, &po)?;
        let (lw, lh) = (d.cv.w, d.cv.h);
        let (ops, raster_parts) = match body {
            Some((canvas::LayerBody::Vector(ops), _)) => {
                let n = ops
                    .iter()
                    .filter(|o| {
                        matches!(
                            o,
                            canvas::Op::Layer {
                                body: canvas::LayerBody::Raster(..),
                                ..
                            }
                        )
                    })
                    .count();
                (ops, n)
            }
            Some((canvas::LayerBody::Raster(pm, links), _)) => {
                let mut ops = vec![canvas::Op::Image {
                    img: pm,
                    x: 0.0,
                    y: 0.0,
                    w: lw,
                    h: lh,
                    opacity: 1.0,
                }];
                for (to, rect) in links {
                    ops.push(canvas::Op::Begin(canvas::Part::Link { to, rect }));
                    ops.push(canvas::Op::End);
                }
                (ops, 1)
            }
            None => (Vec::new(), 0),
        };
        // the page's outline entry and structure element: its display name, else its name
        let label = if d.display_name.trim().is_empty() {
            d.page.clone()
        } else {
            d.display_name.clone()
        };
        w.page(&ops, lw, lh, &label);
        drop(ops);
        notes.push(PdfPageNote {
            index: i,
            page: d.page,
            display_name: d.display_name,
            width_pt: lw * pdf::PT_PER_PX,
            height_pt: lh * pdf::PT_PER_PX,
            visuals: d.notes,
            raster_parts,
        });
    }
    // the document's language: the formatting culture, else the model's (as the text is formatted)
    let lang = opts
        .culture
        .clone()
        .or_else(|| {
            get(snap, "model")
                .get("culture")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .filter(|c| !c.trim().is_empty())
        .unwrap_or_else(|| "en-US".to_string());
    let (bytes, fonts) = w.finish(job.title, &lang, job.conf);
    Ok(PdfDocument {
        bytes,
        pages: notes,
        fonts,
    })
}

/// Visual types drawn; anything else becomes a labelled placeholder.
fn render_kind(t: &str) -> Option<&'static str> {
    Some(match t.to_lowercase().as_str() {
        "card" => "card",
        "cardvisual" => "cardNew",
        "multirowcard" => "multiRow",
        "clusteredcolumnchart" => "col",
        "columnchart" | "stackedcolumnchart" => "colS",
        "ribbonchart" => "ribbon",
        "hundredpercentstackedcolumnchart" => "colP",
        "clusteredbarchart" => "bar",
        "barchart" | "stackedbarchart" => "barS",
        "hundredpercentstackedbarchart" => "barP",
        "linechart" => "line",
        "areachart" => "area",
        "stackedareachart" => "areaS",
        "hundredpercentstackedareachart" => "areaP",
        "lineclusteredcolumncombochart" => "combo",
        "linestackedcolumncombochart" => "comboS",
        "funnel" => "funnel",
        "pagenavigator" => "nav",
        "bookmarknavigator" => "bmnav",
        "treemap" => "treemap",
        "scatterchart" => "scatter",
        "waterfallchart" => "waterfall",
        "listslicer" => "slicerList",
        "advancedslicervisual" => "slicerTiles",
        "textslicer" => "slicerText",
        "piechart" => "pie",
        "donutchart" => "donut",
        "tableex" => "table",
        "pivottable" => "matrix",
        "slicer" => "slicer",
        "textbox" => "text",
        "shape" | "basicshape" => "shape",
        "image" => "image",
        "actionbutton" => "button",
        "gauge" => "gauge",
        "kpi" => "kpi",
        "keydriversvisual" => "keyInf",
        "decompositiontreevisual" => "decomp",
        "ganttchart" => "gantt",
        "map" => "mapBubble",
        "filledmap" => "mapFilled",
        "azuremap" => "mapAzure",
        "shapemap" => "mapShape",
        _ => return None,
    })
}

const CHARTS: [&str; 25] = [
    "mapBubble",
    "mapFilled",
    "mapAzure",
    "mapShape",
    "ribbon",
    "col",
    "colS",
    "colP",
    "bar",
    "barS",
    "barP",
    "line",
    "area",
    "areaS",
    "areaP",
    "combo",
    "comboS",
    "pie",
    "donut",
    "gauge",
    "kpi",
    "funnel",
    "treemap",
    "scatter",
    "waterfall",
];
/// The start of the note of a text box whose text is taller than it.
pub const TEXT_TOO_LOW: &str = "the text of this box needs ";

/// What a text box has over its lines (pixels) before Power BI Desktop leaves its scroll bar out: of the showcase reports seen
/// there on 2027-01-01 (2.161.851.0, G1493), those with a scroll bar had less, those without more.
const TEXT_SPARE: f32 = 2.0;

/// Whether `v` is one of BIcraft's own visuals, drawn by its layout.
fn is_ours(v: &Value) -> bool {
    ["spec", "chart_pack", "bicraft_visual"]
        .iter()
        .any(|k| get(v, k).is_object())
}

/// Kinds whose body keeps its left and right in a visual that reads from right to left: a map's
/// places, a picture, a shape or button with its own direction.
/// Their container (title, subtitle, padding) is turned all the same, and a text box aligns its
/// paragraphs from the other side (docs/dev/right-to-left.md).
const UNTURNED: [&str; 8] = [
    "mapBubble",
    "mapFilled",
    "mapAzure",
    "mapShape",
    "image",
    "shape",
    "button",
    "text",
];
const SM_KINDS: [&str; 12] = [
    "col", "colS", "colP", "bar", "barS", "barP", "line", "area", "areaS", "areaP", "combo", "comboS",
];

struct Images<'a> {
    assets: &'a dyn Assets,
    cache: HashMap<String, Option<Arc<imgs::Image>>>,
}

impl Images<'_> {
    fn get(&mut self, id: &str) -> Option<Arc<imgs::Image>> {
        if let Some(x) = self.cache.get(id) {
            return x.clone();
        }
        let img = self.assets.get(id).and_then(imgs::decode).map(Arc::new);
        if self.cache.len() < 256 {
            self.cache.insert(id.to_string(), img.clone());
        }
        img
    }
}

/// Draws an image layer the way Desktop draws backgrounds: `normal` = natural size centred,
/// `fit` = stretched, `fill` = full width centred.
#[allow(clippy::too_many_arguments)]
fn image_layer(
    cv: &mut Canvas,
    img: &imgs::Image,
    nat: (f32, f32),
    fit: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    alpha: f32,
) {
    let (iw, ih) = if nat.0 > 0.0 && nat.1 > 0.0 {
        nat
    } else {
        img.size()
    };
    if iw <= 0.0 || ih <= 0.0 {
        return;
    }
    let (dw, dh) = match fit {
        "fit" => (w, h),
        "fill" => (w, w * ih / iw),
        _ => (iw, ih),
    };
    let (dx, dy) = (x + (w - dw) / 2.0, y + (h - dh) / 2.0);
    draw_image(cv, img, dx, dy, dw, dh, alpha, Some((x, y, w, h)));
}

/// Draws `img` into the rectangle, clipped to `clip`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_image(
    cv: &mut Canvas,
    img: &imgs::Image,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    alpha: f32,
    clip: Option<(f32, f32, f32, f32)>,
) {
    let s = cv.scale;
    let Some(pm) = img.pixmap((w * s).ceil().max(1.0) as u32, (h * s).ceil().max(1.0) as u32) else {
        return;
    };
    match clip {
        Some((cx, cy, cw, ch)) if x < cx || y < cy || x + w > cx + cw || y + h > cy + ch => {
            // draw on a clipped layer
            let Some(mut layer) = Canvas::new(cw, ch, s) else {
                return;
            };
            layer.image(&pm, x - cx, y - cy, w, h, alpha);
            cv.draw(&layer, cx, cy, 1.0);
        }
        _ => cv.image(&pm, x, y, w, h, alpha),
    }
}

/// A page drawn on its canvas, before encoding.
struct Drawn {
    cv: Canvas,
    page: String,
    display_name: String,
    scale: f32,
    notes: Vec<VisualNote>,
    grids: Vec<hits::GridRows>,
}

/// The page's wallpaper, background colour and image, under its visuals.
fn page_ground(cv: &mut Canvas, page: &Value, ctx: &Ctx<'_>, images: &mut Images<'_>, of: &OfPage) {
    let ((x0, y0), (pw, ph)) = ((-of.from.0, -of.from.1), of.whole);
    cv.fill(Rgb::WHITE, 1.0);
    // high contrast: a black page under every visual. Its own colour could come out bright, and marks
    // over the light cards of a picture would not show
    if canvas::high_contrast_on() {
        return;
    }
    let wp = get(page, "wallpaper");
    let wp_alpha = opacity_of(get(wp, "transparency"));
    if let Some(c) = Rgb::from_value(get(wp, "color")) {
        cv.fill(c.mix(Rgb::WHITE, 1.0 - wp_alpha), 1.0);
    }
    let mut layer = |cv: &mut Canvas, v: &Value, alpha: f32| {
        if let Some(r) = img_of(get(v, "image"))
            && let Some(img) = images.get(&r.id)
        {
            let fit = fit_of(sk(v, "fit"));
            image_layer(cv, &img, (r.w, r.h), fit, x0, y0, pw, ph, alpha);
        }
    };
    layer(cv, wp, wp_alpha);
    let page_bg = Rgb::from_value(get(page, "background")).unwrap_or(ctx.bg);
    cv.rect(
        x0,
        y0,
        pw,
        ph,
        page_bg,
        opacity_of(get(page, "background_transparency")),
    );
    let bi = get(page, "background_image");
    layer(cv, bi, opacity_of(get(bi, "transparency")));
}

/// Rows of premultiplied RGBA pixels (a part of [`PageImage::rgba`]) as a PNG `width` pixels wide; `None` when
/// they are not whole rows.
pub fn png_of(width: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let row = usize::try_from(width).ok()?.checked_mul(4)?;
    let rows = rgba.len().checked_div(row)?;
    let size = tiny_skia::IntSize::from_wh(width, u32::try_from(rows).ok()?)?;
    let pixels = tiny_skia::Pixmap::from_vec(rgba.to_vec(), size)?;
    pixels.encode_png().ok()
}

fn render_inner(
    snap: &Value,
    index: usize,
    assets: &dyn Assets,
    fonts: &FontBook,
    opts: &RenderOptions,
) -> Result<PageImage, RenderError> {
    let _contrast = canvas::ContrastScope::new(opts.high_contrast);
    let Drawn {
        mut cv,
        page,
        display_name,
        scale,
        notes,
        grids,
    } = draw_page(snap, index, assets, fonts, opts)?;
    let (png, rgba) = if opts.raw {
        (Vec::new(), cv.pm.data().to_vec())
    } else {
        let png = cv
            .pm
            .encode_png()
            .map_err(|e| RenderError::Encode(e.to_string()))?;
        (png, Vec::new())
    };
    Ok(PageImage {
        page,
        display_name,
        width: cv.pm.width(),
        height: cv.pm.height(),
        scale,
        png,
        visuals: notes,
        texts: if opts.text_dump {
            std::mem::take(&mut cv.texts)
        } else {
            Vec::new()
        },
        index: hover::Index::new(&cv.hits, cv.w, cv.h),
        hits: std::mem::take(&mut cv.hits),
        plots: std::mem::take(&mut cv.plots),
        zones: std::mem::take(&mut cv.told_zones),
        grids,
        rgba,
    })
}

/// The author's grid over a `pw` × `ph` page: a dot centred on every step, none when more than
/// [`MAX_GRID_DOTS`] would be drawn.
fn grid_dots(cv: &mut Canvas, g: &GridDots, pw: f32, ph: f32) {
    let (sx, sy) = g.step;
    if !(sx.is_finite() && sy.is_finite() && g.dot.is_finite()) || sx < 1.0 || sy < 1.0 {
        return;
    }
    let (nx, ny) = ((pw / sx) as usize, (ph / sy) as usize);
    if nx.saturating_add(1).saturating_mul(ny.saturating_add(1)) > MAX_GRID_DOTS {
        return;
    }
    let [r, gr, b, a] = g.rgba;
    let (c, alpha) = (Rgb(r, gr, b), f32::from(a) / 255.0);
    let d = g.dot.clamp(0.01, sx.min(sy));
    for i in 0..=nx {
        for j in 0..=ny {
            let (x, y) = (i as f32 * sx, j as f32 * sy);
            cv.rect(x - d / 2.0, y - d / 2.0, d, d, c, alpha);
        }
    }
}

/// Opacity of the visuals a spotlight dims: Microsoft Learn says the page's other visuals "fade
/// to near transparency" ("Add spotlights to Power BI reports"); the amount is BIcraft's choice,
/// not measured against Power BI.
pub const SPOTLIGHT_OPACITY: f32 = 0.15;

/// Opacity of a disabled button that sets no disabled look of its own (BIcraft's choice).
pub const DISABLED_ALPHA: f32 = 0.45;

/// How far below its container's top a BIcraft visual's drawing ends when the container is
/// shorter: Desktop 2.160.1151.0 pushed a Spec visual 10, 12, 14 and 16 px tall down by this less
/// its height and cut it at the container's bottom, so an 8 px one showed nothing
/// (docs/formats/spec-visual.md).
const OWN_VISUAL_REACH: f32 = 17.3;

/// Visual `v` with `data` instead of its own (a window of its rows, [`RenderOptions::windows`]).
fn with_data(v: &Value, data: &Value) -> Value {
    let mut o: serde_json::Map<String, Value> = v
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, _)| k.as_str() != "data")
                .map(|(k, x)| (k.clone(), x.clone()))
                .collect()
        })
        .unwrap_or_default();
    o.insert("data".into(), data.clone());
    Value::Object(o)
}

/// What a canvas holds of its page.
struct OfPage {
    /// The page's size, and the place of it that is the canvas's corner.
    whole: (f32, f32),
    from: (f32, f32),
}

impl OfPage {
    /// The page `whole`, or the `part` asked of it, and the size of its canvas.
    fn new(whole: (f32, f32), part: Option<[f32; 4]>) -> (OfPage, (f32, f32)) {
        let all = (
            OfPage {
                whole,
                from: (0.0, 0.0),
            },
            whole,
        );
        let Some([x, y, w, h]) = part.filter(|p| p.iter().all(|n| n.is_finite())) else {
            return all;
        };
        let from = (x.clamp(0.0, whole.0), y.clamp(0.0, whole.1));
        let size = (w.min(whole.0 - from.0), h.min(whole.1 - from.1));
        if size.0 < 1.0 || size.1 < 1.0 {
            return all;
        }
        (OfPage { whole, from }, size)
    }
}

fn draw_page(
    snap: &Value,
    index: usize,
    assets: &dyn Assets,
    fonts: &FontBook,
    opts: &RenderOptions,
) -> Result<Drawn, RenderError> {
    let report = get(snap, "report");
    if !report.is_object() {
        return Err(RenderError::NoReport);
    }
    let page = arr(get(report, "pages"))
        .get(index)
        .ok_or_else(|| RenderError::PageNotFound(index.to_string()))?;
    let pw = clampf(nk(page, "width", 1280.0) as f32, 1.0, 20_000.0);
    let ph = clampf(nk(page, "height", 720.0) as f32, 1.0, 20_000.0);
    let mut scale = clampf(opts.scale, 0.05, 8.0);
    let max_px = opts.max_pixels.clamp(1, 200_000_000) as f32;
    let (of, (cw, ch)) = OfPage::new((pw, ph), opts.part);
    if cw * ch * scale * scale > max_px {
        // a little under the cap: the canvas rounds its size up
        scale = (max_px / (cw * ch)).sqrt() * 0.995;
    }
    let mut cv = Canvas::new(cw, ch, scale).ok_or(RenderError::TooLarge)?;
    cv.set_lcd_text(opts.lcd_text);
    let mut ctx = Ctx::new(snap, fonts, opts.culture.as_deref());
    ctx.styled = get(get(get(snap, "report"), "identity"), "current").is_string();
    if ctx.styled {
        // the texts of Power BI's own visuals follow the names' fonts (the theme's own entry has
        // the first alone, which a machine may lack)
        let face = sk(get(get(snap, "report"), "identity"), "font");
        if !face.trim().is_empty() {
            ctx.font = data::safe_font(face);
        }
    }
    ctx.assets = Some(assets);
    ctx.pointer = opts.pointer.clone();
    ctx.gantt = opts.gantt.clone();
    ctx.engine_words = opts.engine_words;
    ctx.scroll = opts.scroll.clone();
    ctx.zones_of.clone_from(&opts.zones_of);
    ctx.whole_trees = opts.whole_trees;
    ctx.read_further = opts.read_further.clone();
    ctx.still = opts.still;
    ctx.unread = opts.unread.clone();
    ctx.today = opts.today.filter(|t| t.is_finite());
    let ctx = ctx;
    ctx.ix.scope.borrow_mut().on = opts.hits;
    let mut images = Images {
        assets,
        cache: HashMap::new(),
    };

    if !opts.clear {
        page_ground(&mut cv, page, &ctx, &mut images, &of);
    }
    if let Some(g) = &opts.grid {
        grid_dots(&mut cv, g, pw, ph);
    }

    // visuals, back to front
    let visuals: Vec<&Value> = arr(get(page, "visuals"))
        .iter()
        .filter(|v| v.is_object())
        .collect();
    let groups: std::collections::HashSet<&str> = visuals
        .iter()
        .map(|v| sk(v, "parent_group"))
        .filter(|s| !s.is_empty())
        .collect();
    // A hidden group hides its members: the visuals under it are not drawn either.
    let parents: std::collections::HashMap<&str, &str> = visuals
        .iter()
        .filter_map(|v| {
            let p = sk(v, "parent_group");
            (!p.is_empty()).then_some((sk(v, "name"), p))
        })
        .collect();
    let hidden_groups: std::collections::HashSet<&str> = visuals
        .iter()
        .filter(|v| get(v, "hidden") == &Value::Bool(true) && groups.contains(sk(v, "name")))
        .map(|v| sk(v, "name"))
        .collect();
    let hidden_by_group = |v: &Value| {
        let mut cur = parents.get(sk(v, "name")).copied();
        for _ in 0..32 {
            let Some(p) = cur else { return false };
            if hidden_groups.contains(p) {
                return true;
            }
            cur = parents.get(p).copied();
        }
        false
    };
    let mut order: Vec<(usize, &Value)> = visuals.iter().copied().enumerate().collect();
    order.sort_by(|a, b| {
        nk(a.1, "z", 0.0)
            .partial_cmp(&nk(b.1, "z", 0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.0.cmp(&b.0))
    });
    let skip = order.len().saturating_sub(500);
    let shown = |v: &Value| {
        let is_group = (v.get("type").is_some_and(Value::is_null)) || groups.contains(sk(v, "name"));
        !(is_group || get(v, "hidden") == &Value::Bool(true) || hidden_by_group(v))
    };
    // Spotlight (the reader's `interaction.spotlight`): the page's other visuals fade, when the
    // spotlight visual is drawn on this page
    let spot = get(get(snap, "interaction"), "spotlight");
    let spotlight = (sk(spot, "page") == sk(page, "name") && !sk(spot, "visual").is_empty())
        .then(|| sk(spot, "visual"))
        .filter(|name| visuals.iter().any(|v| sk(v, "name") == *name && shown(v)));
    let mut notes = Vec::new();
    // what every visual is drawn from, when their pictures are kept
    let keeps = opts.keep && !cv.recording() && !canvas::high_contrast_on();
    let world = keeps.then(|| {
        fonts.follow();
        kept_visuals::world(snap, opts, of.whole)
    });
    for (_, v) in order.into_iter().skip(skip) {
        if bicraft_env::deadline::passed() {
            return Err(RenderError::OutOfTime);
        }
        if !shown(v) {
            continue;
        }
        // a window of its rows read past the snapshot's (#35): drawn instead of its data
        let windowed = opts.windows.get(sk(v, "name")).map(|w| with_data(v, w));
        let v = windowed.as_ref().unwrap_or(v);
        let opacity = match spotlight {
            Some(name) if sk(v, "name") != name => SPOTLIGHT_OPACITY,
            _ => 1.0,
        };
        let start = clock::start();
        // the visual's part of the PDF's structure tree: its title (or automatic title, or type)
        // and its alt text
        let title = [sk(v, "title"), sk(v, "auto_title"), sk(v, "type")]
            .into_iter()
            .find(|t| !t.trim().is_empty())
            .unwrap_or("");
        let author = Some(sk(v, "alt_text")).filter(|a| !a.trim().is_empty());
        let kind = render_kind(sk(v, "type")).unwrap_or("other");
        // text boxes, tables, slicers and cards are read as their text, after the alt text their
        // author wrote; for buttons and shapes that text stands for all they draw
        let read = matches!(
            kind,
            "text"
                | "table"
                | "matrix"
                | "slicer"
                | "slicerList"
                | "slicerTiles"
                | "slicerText"
                | "card"
                | "cardNew"
                | "multiRow"
        );
        let textual = read || matches!(kind, "nav" | "bmnav" | "button" | "shape");
        let label = [sk(v, "title"), sk(v, "auto_title")]
            .into_iter()
            .find(|t| !t.trim().is_empty())
            .unwrap_or("");
        // a chart or another picture says what it shows, and gives its values as a table: its
        // labels are then part of the figure
        let told = (cv.recording() && !textual)
            .then(|| told::tell(v, kind, label, &ctx, opts.data_tables))
            .flatten()
            .unwrap_or_default();
        let (alt, label, lang) = match author {
            Some(a) => ((!read).then(|| a.to_string()), None, None),
            None if told.whole => (Some(told.alt), None, told.lang),
            None => (None, Some(told.alt).filter(|t| !t.is_empty()), told.lang),
        };
        // the reading order: the visuals' tab order (the keyboard's), else top to bottom
        // and left to right (right to left on a page that reads so)
        let across = nk(v, "x", 0.0) as f32;
        let across = if reads_rtl(page) { -across } else { across };
        let order = match get(v, "tab_order").as_f64() {
            Some(t) => (0.0, t as f32, 0.0),
            None => (1.0, nk(v, "y", 0.0) as f32, across),
        };
        cv.begin_part(canvas::Part::Visual {
            title: title.to_string(),
            alt,
            label,
            lang,
            order,
        });
        if read && cv.recording() {
            cv.say(author.unwrap_or(""), None);
            if let Some((t, lang)) = told::selected(v, &ctx) {
                cv.say(&t, lang);
            }
        }
        let first_text = cv.texts.len();
        let mut note = draw_visual(
            &mut cv,
            v,
            &ctx,
            &mut images,
            opts,
            (sk(page, "name"), &of),
            opacity,
            world,
        );
        if let Some(values) = told.values {
            cv.values(values);
        }
        cv.end_part();
        note.texts = first_text..cv.texts.len();
        note.render_ms = Some(clock::elapsed_ms(start));
        notes.push(note);
    }
    hover::set_guides(&mut cv, &ctx);
    Ok(Drawn {
        cv,
        page: sk(page, "name").to_string(),
        display_name: sk(page, "display_name").to_string(),
        scale,
        notes,
        grids: ctx.ix.take_grids(),
    })
}

/// Whether the snapshot's page or visual `o` reads from right to left (its `rtl`: the direction
/// the engine resolved, `crates/engine/src/direction.rs`).
pub(crate) fn reads_rtl(o: &Value) -> bool {
    get(o, "rtl") == &Value::Bool(true)
}

fn font_from(spec: &data::FontSpec, ctx: &Ctx<'_>, size: f32, default_weight: u16) -> Font {
    Font::new(spec.family.as_deref().unwrap_or(&ctx.font), size)
        .weight(spec.weight.unwrap_or(default_weight))
        .italic(spec.italic)
}

/// A KPI's title line box under the Fluent 2 base theme, by its text size: Power BI Desktop
/// 2.161.732.0 drew 12, 16, 20, 24 and 32 px KPI titles on 14, 18, 22, 26.66 and 34.66 px lines
/// (docs/dev/render.md, *Titles, subtitles and dividers*), where other visuals' titles keep 1.42 times their size.
/// Between two measured sizes the line is interpolated, beyond them it keeps the nearest one's
/// extra height.
const FLUENT2_KPI_TITLE_LINES: [(f32, f32); 5] = [
    (12.0, 14.0),
    (16.0, 18.0),
    (20.0, 22.0),
    (24.0, 26.66),
    (32.0, 34.66),
];

fn fluent2_kpi_title_line(size: f32) -> f32 {
    let mut prev: Option<(f32, f32)> = None;
    for (s, l) in FLUENT2_KPI_TITLE_LINES {
        if size <= s {
            return match prev {
                Some((s0, l0)) if s > s0 => l0 + (l - l0) * (size - s0) / (s - s0),
                _ => size + (l - s),
            };
        }
        prev = Some((s, l));
    }
    prev.map_or(size, |(s, l)| size + (l - s))
}

/// A link to page `to` from page `from`, when it is another one.
pub(crate) fn other_page(to: &str, from: &str) -> Option<canvas::LinkTo> {
    (!to.is_empty() && to != from).then(|| canvas::LinkTo::Page(to.to_string()))
}

/// The lines of a title or a subtitle as wide as `w`: one, unless its text goes on under it (`titleWrap`); no more
/// than `most`, the last of them cut short.
fn header_lines(
    ctx: &Ctx<'_>,
    t: &data::TitleF,
    text: &str,
    w: f32,
    most: usize,
    weight: u16,
) -> Vec<String> {
    let whole = || vec![text.to_string()];
    let f = font_from(&t.font, ctx, t.size, weight);
    if !t.wrap || most < 2 || w < t.size || ctx.fonts.measure(&f, text) <= w {
        return whole();
    }
    let mut lines = keyinf::wrap(ctx, &f, text, w);
    if lines.len() > most {
        let rest = lines.split_off(most - 1).join(" ");
        lines.push(ctx.fonts.fit(&f, &rest, w));
    }
    if lines.is_empty() { whole() } else { lines }
}

/// Draws the `lines` of a visual's title or subtitle, each `h` high, from `y`; in language `lang` when it is not the
/// document's.
#[allow(clippy::too_many_arguments)]
fn draw_header_lines(
    cv: &mut Canvas,
    ctx: &Ctx<'_>,
    t: &data::TitleF,
    lines: &[String],
    y: f32,
    h: f32,
    left: f32,
    right: f32,
    default_weight: u16,
    lang: Option<&'static str>,
) {
    let f = font_from(&t.font, ctx, t.size, default_weight);
    let (x, a) = match t.align {
        data::Align::Left => (left, Anchor::Start),
        data::Align::Center => ((left + right) / 2.0, Anchor::Middle),
        data::Align::Right => (right, Anchor::End),
    };
    // the title is the heavier of the two
    cv.begin_part(canvas::Part::Header {
        title: default_weight >= 600,
        lang,
    });
    for (i, text) in lines.iter().enumerate() {
        let s = ctx.fonts.fit(&f, text, (right - left).max(0.0));
        cv.text(
            ctx.fonts,
            &Text::new(&s, f.clone(), t.color)
                .anchor(a)
                .base(Base::Central)
                .underline(t.font.underline)
                .cut_from(text),
            x,
            y + h * (i as f32 + 0.5),
        );
    }
    cv.end_part();
}

/// Most lines of a title, then of a subtitle, `h` high each, in a visual `high` high: they leave it half of its height.
fn most_lines(high: f32, h: f32) -> usize {
    ((high / 2.0 / h.max(1.0)) as usize).clamp(1, 4)
}

fn draw_visual(
    page: &mut Canvas,
    v: &Value,
    ctx: &Ctx<'_>,
    images: &mut Images<'_>,
    opts: &RenderOptions,
    (page_name, of): (&str, &OfPage),
    opacity: f32,
    world: Option<u64>,
) -> VisualNote {
    let typ = sk(v, "type").to_string();
    let mut note = VisualNote {
        name: sk(v, "name").to_string(),
        visual_type: typ.clone(),
        status: "drawn",
        note: None,
        unfiltered: unfiltered(v),
        faint_labels: Vec::new(),
        data: data_state(v),
        render_ms: None,
        texts: 0..0,
    };
    let (pw, ph) = of.whole;
    let w = clampf(nk(v, "width", 1.0) as f32, 1.0, (pw * 4.0).max(1.0));
    let h = clampf(nk(v, "height", 1.0) as f32, 1.0, (ph * 4.0).max(1.0));
    let x = nk(v, "x", 0.0) as f32 - of.from.0;
    let y = nk(v, "y", 0.0) as f32 - of.from.1;
    if x >= page.w || y >= page.h || x + w <= 0.0 || y + h <= 0.0 {
        note.status = "skipped";
        note.note = Some("outside the page".into());
        return note;
    }
    let Some(mut cv) = page.layer(x, y, w, h) else {
        note.status = "skipped";
        note.note = Some("too large".into());
        return note;
    };
    // the same as it was drawn last (a button's shadow is drawn on the page itself: it is not kept)
    let key = world
        .filter(|_| !matches!(render_kind(&typ), Some("button" | "nav" | "bmnav")))
        .map(|world| kept_visuals::key(world, page_name, v, opts, cv.under()));
    let found = key.and_then(|k| ctx.fonts.visuals.borrow_mut().get(k));
    if let Some(d) = found {
        page.draw(&d.canvas, x, y, opacity);
        ctx.ix.put_grids(&d.grids);
        return d.note.clone();
    }
    let grids = ctx.ix.grids_held();
    let rtl = reads_rtl(v);
    cv.set_mirrored(rtl);
    if !rtl {
        cv.set_unturned();
    }
    // high contrast: this visual's data colours, told apart by hatching, shape and dash
    let _marks = inks::MarkScope::new();
    ctx.ix.enter(page_name, v, ctx.identity);
    background_hit(&mut cv, ctx, v, w, h);
    let kind = render_kind(&typ);
    let kname = kind.unwrap_or("other");
    let mut f = data::vis_format(v, kname, ctx);
    if kind.is_none() && !is_ours(v) {
        // not drawn: the container (background, border, title) and a labelled box; BIcraft's
        // own visuals are drawn and keep their default title (seen in Desktop 2.159.1231.0 over
        // all nine, 2026-11-24)
        f.title.show = false;
    }
    if kind == Some("keyInf") && sk(v, "title").is_empty() {
        // Desktop draws no title over a key influencers visual unless it has one
        f.title.show = false;
    }
    // shadow, background, border
    let radius = f.border.2;
    if let Some((dx, dy, blur, ink, opacity)) = f.shadow
        && !canvas::high_contrast_on()
    {
        let steps = if blur > 0.0 { 8 } else { 1 };
        for k in 1..=steps {
            let grow = if blur > 0.0 { blur * k as f32 / 8.0 } else { 0.0 };
            page.round_rect(
                x + dx - grow,
                y + dy - grow,
                w + 2.0 * grow,
                h + 2.0 * grow,
                radius + grow,
                Some((ink, opacity / steps as f32)),
                None,
            );
        }
    }
    if f.bg_show {
        cv.round_rect(0.0, 0.0, w, h, radius, Some((f.bg, f.bg_alpha)), None);
        if let Some(r) = &f.bg_img
            && let Some(img) = images.get(&r.id)
        {
            image_layer(&mut cv, &img, (r.w, r.h), f.bg_fit, 0.0, 0.0, w, h, f.bg_alpha);
        }
    }
    if f.border.0 {
        let line = f.border_width;
        cv.round_rect(
            line / 2.0,
            line / 2.0,
            w - line,
            h - line,
            radius,
            None,
            Some((f.border.1, line, None)),
        );
    }
    // container padding: the report's (or theme's), else the viewer's defaults
    let (pt, pb, pl, pr) = f.padding.unwrap_or_else(|| {
        let p = if CHARTS.contains(&kname) {
            if ctx.classic { 5.0 } else { 8.0 }
        } else if matches!(kname, "shape" | "image" | "button") {
            0.0
        } else {
            5.0
        };
        (if f.title.show { 0.0 } else { p }, p, p, p)
    });
    let mut top = 0.0f32;
    let mut hy = pt;
    // an automatic title over an empty subtitle, on a chart: the title keeps the values and the
    // subtitle takes "by Region", as Power BI Desktop 2.160.1233.0 drew its Fluent 2 base theme's
    // charts (docs/dev/render.md, "Titles, subtitles and dividers")
    let auto = f.title.text.is_empty() && sk(v, "title").is_empty();
    let own_words = told::written_in(ctx);
    // (BIcraft's own visuals too: Power BI writes the title and subtitle of every visual, custom ones included, G1490)
    let charted = CHARTS.contains(&kname) || (kind.is_none() && is_ours(v));
    let parts = (f.title.show && auto && f.sub.show && f.sub.text.is_empty() && charted)
        .then(|| data::auto_title_parts(v, &ctx.loc));
    // an automatic title without a "by" part ("Margin %", "Total and Goal" on a gauge) keeps no
    // subtitle: Power BI Desktop 2.161.732.0 drew none on gauges and a filled map under its
    // Fluent 2 base theme (docs/dev/render.md, "Titles, subtitles and dividers")
    let bare = parts.as_ref().is_some_and(|(_, by)| by.is_empty());
    let split = parts.filter(|(head, by)| !head.is_empty() && !by.is_empty());
    // a Fluent 2 table or matrix: its title shares the line of the action buttons, which keep
    // their place, and the grid does not move (Power BI Desktop 2.161.732.0, docs/dev/render.md "Titles, subtitles
    // and dividers"); a subtitle or divider keeps the usual stacked header
    let band = ctx.fluent2 && !ctx.classic && matches!(kname, "table" | "matrix");
    let band_title = band && (!f.sub.show || f.sub.text.is_empty()) && !f.divider.0;
    if f.title.show && band_title {
        let t = if f.title.text.is_empty() {
            sk(v, "title").to_string()
        } else {
            f.title.text.clone()
        };
        if !t.is_empty() {
            let th = (f.title.size * 1.42).round();
            let buttons = tables::action_buttons_width(ctx, &f, kname == "table");
            let at = pt + tables::ACTION_BUTTON_CENTRE - th / 2.0;
            if let Some(c) = f.title.background {
                cv.rect(pl, at, (w - pr - buttons - pl).max(0.0), th, c, 1.0);
            }
            draw_header_lines(
                &mut cv,
                ctx,
                &f.title,
                &[data::clip(&t, 300)],
                at,
                th,
                pl,
                (w - pr - buttons).max(pl),
                600,
                own_words.filter(|_| auto),
            );
        }
    } else if f.title.show {
        // a title from a field (conditional formatting) comes first
        let t = if !f.title.text.is_empty() {
            f.title.text.clone()
        } else if let Some((head, _)) = &split {
            head.clone()
        } else if sk(v, "title").is_empty() {
            auto_title(v, &ctx.loc)
        } else {
            sk(v, "title").to_string()
        };
        if !t.is_empty() {
            // a Fluent 2 KPI's title line is Desktop's (22 px for its 20 px title)
            let th = if ctx.fluent2 && !ctx.classic && kname == "kpi" {
                fluent2_kpi_title_line(f.title.size)
            } else {
                (f.title.size * 1.42).round()
            };
            let lines = header_lines(
                ctx,
                &f.title,
                &data::clip(&t, 300),
                w - pr - pl,
                most_lines(h, th),
                600,
            );
            let high = th * lines.len() as f32;
            if let Some(c) = f.title.background {
                cv.rect(pl, hy, (w - pl - pr).max(0.0), high, c, 1.0);
            }
            draw_header_lines(
                &mut cv,
                ctx,
                &f.title,
                &lines,
                hy,
                th,
                pl,
                w - pr,
                600,
                own_words.filter(|_| auto),
            );
            hy += high;
            top = hy;
        }
    }
    // the subtitle belongs to the title: with the title off, neither is drawn (a base theme that
    // shows subtitles must not put "Total by Region" over a sparkline whose title is off)
    if f.title.show && f.sub.show {
        // an empty subtitle shows the automatic title ("Sales by Region") on charts, as Desktop
        // does; tables, cards and slicers have none
        let text = if let Some((_, by)) = &split {
            by.clone()
        } else if bare {
            String::new()
        } else if f.sub.text.is_empty() && charted {
            auto_title(v, &ctx.loc)
        } else if f.sub.text.is_empty() {
            String::new()
        } else {
            f.sub.text.clone()
        };
        // a visual too low for the subtitle's line leaves it out rather than cut it
        let sh = (f.sub.size * 1.4 + 2.0).round();
        if !text.is_empty() && hy + sh <= h {
            let sub = f.sub.clone();
            let most = most_lines(h - hy, sh);
            let lines = header_lines(ctx, &sub, &data::clip(&text, 300), w - pr - pl, most, 400);
            draw_header_lines(
                &mut cv,
                ctx,
                &sub,
                &lines,
                hy,
                sh,
                pl,
                w - pr,
                400,
                own_words.filter(|_| f.sub.text.is_empty()),
            );
            hy += sh * lines.len() as f32;
            top = hy;
        }
    }
    if f.divider.0 && top > 0.0 {
        let (_, c, width, style) = &f.divider;
        let dash = match style.as_str() {
            "dashed" => Some((width * 3.0, width * 3.0)),
            "dotted" => Some((*width, *width)),
            _ => None,
        };
        // Fluent 2: across the whole visual inside its border (Desktop 2.161.732.0)
        let (x0, x1) = if ctx.fluent2 && !ctx.classic {
            let e = if f.border.0 { 1.0 } else { 0.0 };
            (e, w - e)
        } else {
            (pl, w - pr)
        };
        cv.line(x0, top + width / 2.0, x1, top + width / 2.0, *c, *width, dash);
        top += width + 2.0;
    }
    // the body starts under the header (with Desktop's gap) or at the top padding
    // (classic charts: Desktop 2.158 starts the plot area 4 px under a 17 px title)
    // BIcraft's own visuals: Desktop 2.159.1231.0 places their frame 21 px down under a classic
    // title, as a classic chart's plot (2026-11-24)
    let own = is_ours(v);
    let gap = if ctx.classic && (CHARTS.contains(&kname) || own) {
        4.0
    } else {
        8.0
    };
    let by = if top > 0.0 { top + gap } else { pt };
    let b = Bx {
        w: w - pl - pr,
        h: h - by - pb,
    };
    f.titled = top > 0.0;
    let mut body_alpha = 1.0;
    let mut empty_prompt = false;
    // a button or shape in its hover, press or disabled state: the state's formatting over the
    // default one; a disabled button without a look of its own is dimmed
    let state = matches!(kind, Some("button" | "shape"))
        .then(|| states::visual_state(v, ctx))
        .flatten();
    let staged = state.and_then(|st| {
        let key = if kind == Some("shape") { "shape" } else { "button" };
        states::with_state(v, key, st)
    });
    if state == Some("disabled") && !states::has_disabled_look(v) {
        body_alpha = DISABLED_ALPHA;
    }
    let v = staged.as_ref().unwrap_or(v);
    // a BIcraft visual shorter than Desktop's custom-visual reach is pushed down and cut at the
    // container's bottom, as Desktop 2.160 shows it (docs/formats/spec-visual.md)
    let drop = if own {
        (OWN_VISUAL_REACH - b.h).max(0.0)
    } else {
        0.0
    };
    let (ly, lh) = (by + drop, b.h - drop);
    let lacks = (own || kind.is_some_and(takes_data))
        .then(|| without::why(v))
        .flatten();
    // (a body too small to be drawn, too)
    if let Some(l) = &lacks {
        note.status = l.status;
        note.note = Some(l.reason.clone());
    }
    if b.w >= 4.0
        && b.h >= 4.0
        && lh >= 1.0
        && let Some(mut body) = cv.layer(pl, ly, b.w, lh)
    {
        // BIcraft's own visuals turn their layout themselves, their Style card's way or their page's
        if UNTURNED.contains(&kname) || own {
            body.set_mirrored(false);
        }
        // the amounts past the largest one
        let (b, past) = past::line(&mut body, ctx, b, v);
        // the order, the totals or the rows it lacks for want of time, rows or memory
        let (b, cut) = lacks::line(&mut body, ctx, b, v);
        *ctx.plot_image.borrow_mut() =
            plot_ground::image_of(get(v, "format")).and_then(|r| images.get(&r.id));
        match kind {
            // a visual whose query fails as a whole (a measure or a visual calculation with an error
            // in a cell, a legend with a second value, a calculation group over whole sparklines): its
            // error state, as Power BI Desktop 2.160.1233.0 shows the whole visual in error
            // (docs/formats/visual-calculations.md, docs/formats/sparklines.md)
            _ if visual_error(v).is_some() => {
                visual_error_state(&mut body, ctx, b, &visual_error(v).unwrap_or_default());
                note.status = "error";
                note.note = Some(data::clip(sk(get(get(v, "data"), "error"), "reason"), 600));
            }
            // a visual whose fields the reader may not see (`concealed_visual` of the engine's
            // snapshot): it holds none, and none can be added
            _ if hidden_fields(v) => {
                let lacks = without::why(v).unwrap_or_default();
                without_state(&mut body, ctx, b, v, &lacks);
                note.status = "error";
                note.note = Some(lacks.reason);
            }
            // one of BIcraft's own without a field, as the others
            None if own && no_field(v) && sk(get(v, "data"), "status") != "ok" => {
                charts::blank_visual(&mut body, ctx, b, charts::ICON_BAR);
                note.status = "blank";
                empty_prompt = true;
            }
            // no values: why, never one made up
            _ if lacks.is_some() => {
                let lacks = lacks.clone().unwrap_or_default();
                without_state(&mut body, ctx, b, v, &lacks);
                note.status = lacks.status;
                note.note = Some(lacks.reason);
            }
            // the BIcraft Spec visual: its declarative spec drawn as its TypeScript draws it in
            // Power BI (docs/formats/spec-visual.md)
            None if get(v, "spec").is_object() => {
                let ds = data::dataset(v, ctx);
                let draw = |cv: &mut Canvas, b: Bx| spec::spec_body(cv, v, &ds, b, ctx);
                match identity::within(&mut body, v, b, ctx, draw) {
                    // what it leaves out past its limits, as it says itself
                    Ok(left) => note.note = left,
                    Err(e) => {
                        bodies::placeholder(&mut body, v, b, ctx);
                        note.status = "placeholder";
                        note.note = Some(format!("BIcraft Spec visual: {}", data::clip(&e, 300)));
                    }
                }
            }
            // BIcraft's chart pack (organization chart, Venn, Marimekko, calendar heatmap): drawn
            // as their TypeScript draws them in Power BI (docs/formats/chart-pack.md)
            None if get(v, "chart_pack").is_object() => {
                let ds = data::dataset(v, ctx);
                let draw = |cv: &mut Canvas, b: Bx| chart_pack::body(cv, v, &ds, b, ctx);
                match identity::within(&mut body, v, b, ctx, draw) {
                    // what it leaves out past its limits, as it says itself
                    Ok(left) => note.note = left,
                    Err(e) => {
                        bodies::placeholder(&mut body, v, b, ctx);
                        note.status = "placeholder";
                        note.note = Some(format!("BIcraft visual: {}", data::clip(&e, 300)));
                    }
                }
            }
            // BIcraft's own chart visuals (histogram, bullet, box plot, dumbbell and slope;
            // docs/formats/bicraft-visuals.md), laid out as their TypeScript lays them out
            None if get(v, "bicraft_visual").is_object() => {
                let ds = data::dataset(v, ctx);
                let draw = |cv: &mut Canvas, b: Bx| bvis::body(cv, v, &ds, b, ctx);
                match identity::within(&mut body, v, b, ctx, draw) {
                    // what it leaves out past its limits, as it says itself
                    Ok(left) => note.note = left,
                    Err(e) => {
                        bodies::placeholder(&mut body, v, b, ctx);
                        note.status = "placeholder";
                        note.note = Some(format!("BIcraft visual: {}", data::clip(&e, 300)));
                    }
                }
            }
            None if get(v, "custom_visual").is_object() => {
                let cvis = get(v, "custom_visual");
                let icon = img_of(get(cvis, "icon")).and_then(|r| images.get(&r.id));
                custom_visual_placeholder(&mut body, v, cvis, icon.as_deref(), b, ctx);
                note.status = "placeholder";
                note.note = Some(format!(
                    "custom visual `{typ}`: BIcraft never runs its code; drawn as its icon, its name and the fields it holds"
                ));
            }
            None => {
                bodies::placeholder(&mut body, v, b, ctx);
                note.status = "placeholder";
                note.note = Some(format!("`{typ}` is drawn as a labelled box"));
            }
            Some("text") => {
                let needs = bodies::text_body(&mut body, v, b, ctx);
                let short = (needs + TEXT_SPARE - b.h).ceil();
                if needs > 0.0 && short > 0.0 {
                    note.note = Some(format!(
                        "{TEXT_TOO_LOW}{short:.0} px more: Power BI Desktop shows a scroll bar"
                    ));
                }
            }
            Some("button") if get(v, "button").is_object() => {
                // the state's fill image and custom icon (snapshot `button.fill_image`,
                // `button.icon_image`)
                let bt = get(v, "button");
                let fill = img_of(get(bt, "fill_image")).and_then(|r| images.get(&r.id));
                let icon = img_of(get(bt, "icon_image")).and_then(|r| images.get(&r.id));
                let imgs = bodies::ButtonImages {
                    fill: fill.as_deref(),
                    icon: icon.as_deref(),
                };
                bodies::button_body(&mut body, v, b, ctx, imgs);
                // its shadow and glow, under the visual on the page: they reach past its box
                bodies::button_effects(page, v, x + if rtl { pr } else { pl }, y + by, b, ctx);
            }
            Some("button") => button_fallback(&mut body, v, b, ctx),
            Some("image") => match img_of(get(v, "image")).and_then(|r| images.get(&r.id).map(|i| (r, i))) {
                Some((_, img)) => draw_image_visual(&mut body, &img, sk(get(v, "image"), "scaling"), b),
                None => bodies::image_placeholder(&mut body, b, ctx),
            },
            Some("nav") => bodies::nav_body(&mut body, v, b, ctx, page_name),
            Some("bmnav") => bodies::bookmark_nav_body(&mut body, v, b, ctx, page_name),
            Some("keyInf") => {
                if keyinf::key_influencers_body(&mut body, v, b, ctx) {
                    note.status = "estimate";
                    note.note = Some(
                        "BIcraft's own estimate, not Power BI's result (docs/dev/key-influencers.md)".into(),
                    );
                } else {
                    note.status = "placeholder";
                    note.note = Some("key influencers are computed by Power BI: not reproduced".into());
                }
            }
            Some("shape") => shapes::shape_body(&mut body, v, b, ctx),
            // the Gantt (docs/formats/gantt.md): the task list and its time line
            Some("gantt") => {
                let ds = data::dataset(v, ctx);
                if ds.empty {
                    charts::blank_visual(&mut body, ctx, b, charts::ICON_BAR);
                    note.status = "blank";
                    empty_prompt = true;
                } else {
                    if let Some(r) = &ds.unformatted_values {
                        // a dynamic format string the engine could not evaluate
                        note.status = "preview";
                        note.note = Some(no_format_note(r, &ds));
                    } else if ds.note.is_some() {
                        note.note = ds.note.clone().map(|n| format!("{FILTERS_IGNORED}{n}"));
                    }
                    let b = say_unread(&mut body, v, &ds, b, ctx, &mut note.note);
                    let why = nothing::why("gantt", &ds, false);
                    match gantt::gantt_body(&mut body, v, &ds, b, ctx) {
                        None => {
                            bodies::placeholder(&mut body, v, b, ctx);
                            note.status = "placeholder";
                            note.note = Some("a Gantt needs a field in Task".into());
                        }
                        Some(cut) if cut > 0 && note.note.is_none() => {
                            note.note = Some(format!(
                                "{cut} rows outside the visual are not drawn (the reader scrolls to them)"
                            ));
                        }
                        Some(_) => {
                            if let Some(why) = why {
                                nothing::under(&mut body, ctx, b, UNDER_HEADERS, why);
                            }
                        }
                    }
                }
            }
            // maps, drawn offline (docs/formats/maps.md): bubbles at their latitude and
            // longitude, a shape map's custom areas, else a placeholder saying why
            Some(k) if maps::MAP_KINDS.contains(&k) => {
                let ds = data::dataset(v, ctx);
                let mut unread = None;
                let b = say_unread(&mut body, v, &ds, b, ctx, &mut unread);
                let b = heat::line(&mut body, &ds, b, &f, ctx, false);
                let out = if k == "mapShape" {
                    maps::shape_map(&mut body, v, &ds, b, &f, ctx)
                } else {
                    maps::bubble_map(&mut body, v, &ds, b, &f, ctx, k)
                };
                if let Some(why) = nothing::why(k, &ds, false).filter(|_| out.status == "drawn") {
                    nothing::over(&mut body, ctx, b, why);
                }
                note.status = out.status;
                note.note = out.note;
                add_note(&mut note.note, unread);
                if out.status == "blank" {
                    empty_prompt = v
                        .get("fields")
                        .and_then(Value::as_array)
                        .is_none_or(Vec::is_empty);
                }
            }
            Some(k) => {
                let ds = data::dataset(v, ctx);
                if ds.empty {
                    charts::blank_visual(&mut body, ctx, b, charts::ICON_BAR);
                    note.status = "blank";
                    empty_prompt = v
                        .get("fields")
                        .and_then(Value::as_array)
                        .is_none_or(Vec::is_empty);
                } else {
                    if let Some(u) = &ds.unformatted {
                        // conditional formatting reading a measure the engine could not compute
                        note.status = "preview";
                        note.note = Some(format!("conditional formatting not applied: {u}"));
                    } else if let Some(r) = &ds.unformatted_values {
                        // a dynamic format string the engine could not evaluate
                        note.status = "preview";
                        note.note = Some(no_format_note(r, &ds));
                    } else if ds.note.is_some() {
                        note.note = ds.note.clone().map(|n| format!("{FILTERS_IGNORED}{n}"));
                    } else {
                        note.note = analytics_note(&ds, &f, k);
                    }
                    // a part of a whole is not negative: how many values that leaves out
                    let mut b = b;
                    if matches!(k, "pie" | "donut" | "funnel" | "treemap") {
                        let n = parts::negatives(&ds, &f, ctx);
                        b = parts::negatives_line(&mut body, ctx, b, n);
                        if n > 0 && note.note.is_none() {
                            note.note = Some(format!("negative values not drawn: {n}"));
                        }
                    }
                    // what its visual calculations do not take into account
                    for n in data::arr(get(get(v, "data"), "visual_calculations_notes"))
                        .iter()
                        .take(8)
                    {
                        let n = data::clip(n.as_str().unwrap_or_default(), 600);
                        note.note = Some(match note.note.take() {
                            Some(before) => format!("{before}; {n}"),
                            None => n,
                        });
                    }
                    // the rows the engine does not read: never a part shown as the whole
                    let shown = !k.starts_with("slicer") || slicers::lists(v, k, &ds, ctx, b);
                    if shown {
                        b = say_unread(&mut body, v, &ds, b, ctx, &mut note.note);
                    }
                    // the series and the columns past the limits
                    let pie = matches!(k, "pie" | "donut");
                    if pie || SERIES_KINDS.contains(&k) {
                        let most = if pie { data::MAX_DETAILS } else { data::MAX_SERIES };
                        let n = data::series_left(&ds, most);
                        b = parts::series_line(&mut body, ctx, b, n);
                        add_note(&mut note.note, (n > 0).then(|| format!("series not drawn: {n}")));
                    }
                    if matches!(k, "table" | "matrix") {
                        let members = if k == "matrix" {
                            tables::columns_left(&ds)
                        } else {
                            0
                        };
                        let n = members.saturating_add(data::fields_left(v));
                        b = parts::columns_line(&mut body, ctx, b, n);
                        add_note(&mut note.note, (n > 0).then(|| format!("columns not drawn: {n}")));
                    }
                    let why = nothing::why(k, &ds, shown);
                    match f.sm {
                        _ if why.is_some() && nothing::instead(k) => {
                            nothing::draw(&mut body, ctx, b, k, why.unwrap_or(nothing::Why::Values));
                        }
                        Some(_) if SM_KINDS.contains(&k) => {
                            small_multiples(&mut body, &ds, b, &f, ctx, k);
                        }
                        _ => {
                            draw_body(&mut body, &ds, b, &f, ctx, v, k);
                            if let Some(why) = why {
                                nothing::under(&mut body, ctx, b, UNDER_HEADERS, why);
                            }
                        }
                    }
                }
            }
        }
        if past.is_some() {
            past::tips(&mut body, ctx, v);
            add_note(&mut note.note, past);
        }
        add_note(&mut note.note, cut);
        // a button, image or shape with an action the reader runs (navigation, Back, drill through,
        // web URL, Apply / Clear all slicers…)
        let ib = get(get(v, "interaction"), "button");
        if matches!(kind, Some("button" | "image" | "shape")) && !sk(ib, "kind").is_empty() {
            let mut a = serde_json::json!({"action": "button", "page": page_name, "visual": sk(v, "name")});
            // a conditional (fx) destination: the value the snapshot evaluated
            if get(ib, "conditional") == &Value::Bool(true) && !sk(ib, "destination").is_empty() {
                a["destination"] = serde_json::json!(sk(ib, "destination"));
            }
            // a disabled button (a drillthrough button without a selection) takes no click
            let action = if get(ib, "enabled") == &Value::Bool(false) {
                hits::HitAction::None
            } else {
                ctx.ix.plain(a)
            };
            let tip: Vec<(String, String)> = Some(sk(ib, "tooltip"))
                .filter(|t| !t.is_empty())
                .map(|t| vec![(String::new(), data::clip(t, 500))])
                .unwrap_or_default();
            if action != hits::HitAction::None || !tip.is_empty() {
                body.hit(ctx.ix.hit(
                    hits::HitShape::Rect {
                        x: 0.0,
                        y: 0.0,
                        w: b.w,
                        h: b.h,
                    },
                    action,
                    tip,
                ));
            }
        }
        // where a click on it goes, for a file, which has no reader's state: a web address, a page
        let to = Some(ib)
            .filter(|b| get(b, "enabled") != &Value::Bool(false))
            .filter(|_| matches!(kind, Some("button" | "image" | "shape")))
            .and_then(|b| match sk(b, "kind") {
                "WebUrl" => canvas::LinkTo::web(sk(b, "url")),
                "PageNavigation" => Some(sk(b, "page"))
                    .filter(|p| !p.is_empty())
                    .map(|p| canvas::LinkTo::Page(p.to_string())),
                // a file has no reader's state: the page where the bookmark or the details are, when it is another
                "Drillthrough" => Some(sk(b, "page")).and_then(|p| other_page(p, page_name)),
                "Bookmark" => {
                    let named = sk(b, "bookmark");
                    let to = ctx
                        .bookmarks
                        .iter()
                        .find(|x| !named.is_empty() && x.name == named);
                    to.and_then(|x| other_page(&x.page, page_name))
                }
                _ => None,
            });
        let (bw, bh) = (body.w, body.h);
        cv.link(to, (pl, ly, bw, bh), |cv| cv.draw_once(body, pl, ly, body_alpha));
    } else if let Some(l) = &lacks {
        // (a visual no taller than its title: why it has no values is in its tooltip)
        told_over(&mut cv, ctx, Bx { w, h }, without_said(ctx, v, l));
    }
    if empty_prompt {
        // under the title when there is one
        empty_visual_prompt(&mut cv, ctx, (w, h), top);
    }
    // a measure-bound text, fill or title the engine could not compute: not what Desktop shows
    let unbound = sk(v, "preview_reason");
    if note.status == "drawn" && !unbound.is_empty() {
        note.status = "preview";
        note.note = Some(data::clip(unbound, 600));
    }
    // (the figures are others: said before what only dresses them)
    if let Some(why) = &note.unfiltered
        && !note.note.as_deref().is_some_and(|n| n.contains(FILTERS_IGNORED))
    {
        let rest = note.note.take();
        note.note = Some(format!("{FILTERS_IGNORED}{why}"));
        add_note(&mut note.note, rest);
    }
    if opts.badges && (note.status == "preview" || note.unfiltered.is_some()) {
        let words = if note.unfiltered.is_some() {
            ctx.t("badge_filters", "filters ignored")
        } else {
            ctx.t("badge_preview", "partly computed")
        };
        let f = Font::new(&ctx.font, 9.0 * PT * 0.8);
        // a mark where the words have no room
        let label = if ctx.fonts.measure(&f, &words) + 13.0 < w {
            words.as_str()
        } else {
            "?"
        };
        let tw = ctx.fonts.measure(&f, label);
        let (bw, bh) = (tw + 10.0, 14.0);
        let (bx, by) = (w - bw - 3.0, h - bh - 3.0);
        if bx > 0.0 && by > 0.0 {
            cv.round_rect(bx, by, bw, bh, 7.0, Some((Rgb(0x60, 0x5e, 0x5c), 0.85)), None);
            cv.text(
                ctx.fonts,
                &Text::new(label, f, Rgb::WHITE)
                    .anchor(Anchor::Middle)
                    .base(Base::Central),
                bx + bw / 2.0,
                by + bh / 2.0,
            );
        }
    }
    note.faint_labels.clone_from(&cv.faint);
    let Some(key) = key.filter(|_| !bicraft_env::deadline::passed()) else {
        page.draw_once(cv, x, y, opacity);
        return note;
    };
    page.draw(&cv, x, y, opacity);
    cv.forget_under();
    let drawn = std::rc::Rc::new(kept_visuals::Drawn {
        canvas: cv,
        note: note.clone(),
        grids: ctx.ix.grids_since(grids),
    });
    ctx.fonts.visuals.borrow_mut().keep(key, &drawn);
    note
}

/// Where what a grid, a list or a Gantt without a row says begins, under its headers.
const UNDER_HEADERS: f32 = 38.0;

/// Whether visual `v` holds no field.
fn no_field(v: &Value) -> bool {
    get(v, "fields").as_array().is_none_or(Vec::is_empty)
}

/// Whether the snapshot gives visual `v` without its fields, only with the error of a reader who may
/// not see one of them.
fn hidden_fields(v: &Value) -> bool {
    no_field(v) && sk(get(v, "data"), "status") == "error"
}

/// The kinds of the charts whose series the renderer caps ([`data::series_left`]).
const SERIES_KINDS: &[&str] = &[
    "col", "colS", "colP", "bar", "barS", "barP", "line", "area", "areaS", "areaP", "combo", "comboS",
    "ribbon",
];

/// Adds `more` to what `note` says.
fn add_note(note: &mut Option<String>, more: Option<String>) {
    let Some(more) = more else { return };
    *note = Some(match note.take() {
        Some(n) => format!("{n}; {more}"),
        None => more,
    });
}

/// Says under visual `v`, and in its `note`, which rows of its result are not read, when some are
/// not; returns the box left to it.
fn say_unread(
    body: &mut Canvas,
    v: &Value,
    ds: &data::Dataset,
    b: Bx,
    ctx: &Ctx<'_>,
    note: &mut Option<String>,
) -> Bx {
    add_note(note, ds.crowd.as_ref().and_then(heat::note));
    // (the others are one of its parts)
    let cut = ds.truncated && ds.rest.is_none();
    let why = ctx.unread_of().or_else(|| further::first_only(v, cut));
    let Some(u) = further::Unread::of(get(v, "data"), why) else {
        return b;
    };
    add_note(note, Some(u.note()));
    parts::unread_line(body, ctx, b, &u)
}

/// The visual's own area in the hit map: it catches clicks like the viewer's visual box (a
/// click there reaches no visual below); a click on a visual that is the source of a selection
/// clears it (Desktop; the viewer's background click).
fn background_hit(cv: &mut Canvas, ctx: &Ctx<'_>, v: &Value, w: f32, h: f32) {
    if !ctx.ix.on() {
        return;
    }
    let (page, visual) = ctx.ix.page_visual();
    let action = if get(get(v, "interaction"), "selected").is_object() {
        hits::HitAction::Send {
            action: serde_json::json!({"action": "select", "page": page, "visual": visual, "point": null})
                .into(),
            ctrl: false,
        }
    } else {
        hits::HitAction::None
    };
    cv.hit(Some(hits::Hit {
        visual,
        shape: hits::HitShape::Rect { x: 0.0, y: 0.0, w, h },
        action,
        tip: Vec::new(),
        tip_head: None,
        tip_marks: Vec::new(),
        item: None,
        check: None,
        cell: None,
        stop: None,
    }));
}

fn draw_body(cv: &mut Canvas, ds: &data::Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>, v: &Value, k: &str) {
    let bar = |horiz, stacked, pct| BarOpts { horiz, stacked, pct };
    let line = |area, stacked, pct, combo| LineOpts {
        area,
        stacked,
        pct,
        combo,
    };
    match k {
        "card" => bodies::card_body(cv, ds, b, f, ctx),
        "cardNew" => bodies::card_new_body(cv, ds, b, f, ctx),
        "multiRow" => bodies::multi_row_body(cv, ds, b, ctx),
        "table" => tables::table_body(cv, ds, b, f, ctx),
        "matrix" => tables::matrix_body(cv, ds, b, f, ctx),
        "slicer" => slicers::slicer_v2(cv, ds, b, f, ctx, v, "slicer"),
        "slicerList" => slicers::slicer_v2(cv, ds, b, f, ctx, v, "list"),
        "slicerTiles" => slicers::slicer_v2(cv, ds, b, f, ctx, v, "tiles"),
        "slicerText" => slicers::slicer_v2(cv, ds, b, f, ctx, v, "text"),
        "col" => charts::bar_chart(cv, ds, b, f, ctx, bar(false, false, false)),
        "colS" => charts::bar_chart(cv, ds, b, f, ctx, bar(false, true, false)),
        "colP" => charts::bar_chart(cv, ds, b, f, ctx, bar(false, true, true)),
        "bar" => charts::bar_chart(cv, ds, b, f, ctx, bar(true, false, false)),
        "barS" => charts::bar_chart(cv, ds, b, f, ctx, bar(true, true, false)),
        "barP" => charts::bar_chart(cv, ds, b, f, ctx, bar(true, true, true)),
        "line" => charts::line_chart(cv, ds, b, f, ctx, line(false, false, false, false)),
        "area" => charts::line_chart(cv, ds, b, f, ctx, line(true, false, false, false)),
        "areaS" => charts::line_chart(cv, ds, b, f, ctx, line(true, true, false, false)),
        "areaP" => charts::line_chart(cv, ds, b, f, ctx, line(true, true, true, false)),
        "combo" => charts::line_chart(cv, ds, b, f, ctx, line(false, false, false, true)),
        "comboS" => charts::line_chart(cv, ds, b, f, ctx, line(false, true, false, true)),
        "pie" => parts::pie_chart(cv, ds, b, f, ctx, false),
        "donut" => parts::pie_chart(cv, ds, b, f, ctx, true),
        "gauge" => parts::gauge_chart(cv, ds, b, f, ctx),
        "kpi" => parts::kpi_chart(cv, ds, b, f, ctx),
        "funnel" => parts::funnel_chart(cv, ds, b, f, ctx),
        "waterfall" => charts::waterfall_chart(cv, ds, b, f, ctx),
        "ribbon" => ribbon::ribbon_chart(cv, ds, b, f, ctx),
        "treemap" => parts::treemap_chart(cv, ds, b, f, ctx),
        "scatter" => {
            let b = heat::line(cv, ds, b, f, ctx, true);
            charts::scatter_chart(cv, ds, b, f, ctx)
        }
        "decomp" => decomp::decomp_body(cv, v, ds, b, ctx),
        _ => bodies::placeholder(cv, v, b, ctx),
    }
}

/// A custom visual (the snapshot's `custom_visual`): BIcraft never runs a visual's JavaScript,
/// so it draws the labelled box of [`bodies::placeholder`] with the package's icon above its
/// display name, then a line per data role with the fields it holds (docs/dev/render.md, "Custom visuals").
fn custom_visual_placeholder(
    cv: &mut Canvas,
    v: &Value,
    cvis: &Value,
    icon: Option<&imgs::Image>,
    b: Bx,
    ctx: &Ctx<'_>,
) {
    let name = match sk(cvis, "display_name") {
        "" => sk(cvis, "name"),
        d => d,
    };
    let mut lines = vec![name.to_string(), sk(v, "title").to_string()];
    bodies::placeholder_frame(cv, b, ctx);
    // the icon at most 32 px, when the box has room for it above the lines
    let k = (b.w.min(b.h) * 0.3).min(32.0);
    let mut text_h = ctx.px * 3.2;
    let icon = icon.filter(|img| {
        let (iw, ih) = img.size();
        iw > 0.0 && ih > 0.0 && k >= 8.0 && b.h >= k + text_h + 4.0
    });
    // the fields under them, as many lines as the box has room for
    let above = if icon.is_some() { k } else { 0.0 };
    let line_h = ctx.px * bodies::PLACEHOLDER_LINE;
    let room = ((b.h - above - text_h - 4.0) / line_h).floor().clamp(0.0, 64.0) as usize;
    let mut held = held_fields(v);
    if held.len() > room {
        held.truncate(room);
        if let Some(last) = held.last_mut() {
            *last = "…".into();
        }
    }
    text_h += held.len() as f32 * line_h;
    lines.extend(held);
    let Some(img) = icon else {
        bodies::placeholder_lines(cv, &lines, b, ctx);
        return;
    };
    let (iw, ih) = img.size();
    let s = (k / iw).min(k / ih);
    let (w, h) = (iw * s, ih * s);
    let top = (b.h - k - text_h) / 2.0;
    draw_image(
        cv,
        img,
        (b.w - w) / 2.0,
        top + (k - h) / 2.0,
        w,
        h,
        1.0,
        Some((0.0, 0.0, b.w, b.h)),
    );
    let rest_h = (b.h - top - k).max(0.0);
    if let Some(mut rest) = cv.layer(0.0, top + k, b.w, rest_h) {
        let rb = Bx {
            w: b.w,
            h: text_h.min(rest_h),
        };
        bodies::placeholder_lines(&mut rest, &lines, rb, ctx);
        cv.draw(&rest, 0.0, top + k, 1.0);
    }
}

/// The fields visual `v` holds, a line per data role that holds some, in the roles' order: the
/// role's name and its fields' (`Category: Region, Year`).
fn held_fields(v: &Value) -> Vec<String> {
    let mut lines: Vec<(String, String, Vec<String>)> = Vec::new();
    for r in get(v, "roles").as_array().into_iter().flatten().take(64) {
        let caption = match sk(r, "display_name") {
            "" => sk(r, "name"),
            d => d,
        };
        lines.push((sk(r, "name").to_string(), caption.to_string(), Vec::new()));
    }
    for f in get(v, "fields").as_array().into_iter().flatten().take(200) {
        let role = sk(f, "role");
        let Some(field) = ["label", "name", "text"]
            .iter()
            .map(|k| sk(f, k))
            .find(|t| !t.is_empty())
        else {
            continue;
        };
        match lines.iter_mut().find(|l| l.0.eq_ignore_ascii_case(role)) {
            Some(l) => l.2.push(field.to_string()),
            None => lines.push((role.to_string(), role.to_string(), vec![field.to_string()])),
        }
    }
    lines
        .into_iter()
        .filter(|(_, _, fields)| !fields.is_empty())
        .map(|(_, caption, fields)| format!("{caption}: {}", fields.join(", ")))
        .collect()
}

/// Image visuals: `normal` keeps the aspect ratio inside the box (Desktop's "Fit"), `fit`
/// stretches ("Stretch"), `fill` covers.
fn draw_image_visual(cv: &mut Canvas, img: &imgs::Image, scaling: &str, b: Bx) {
    draw_image_in(cv, img, scaling, 0.0, 0.0, b.w, b.h);
}

/// Draws `img` in the `bw` × `bh` box at (`bx`, `by`) as the image visual scales it: `fit`
/// stretched, `fill` covering the box (cut to it), else (`normal`) whole and centred.
fn draw_image_in(cv: &mut Canvas, img: &imgs::Image, scaling: &str, bx: f32, by: f32, bw: f32, bh: f32) {
    let (iw, ih) = img.size();
    if iw <= 0.0 || ih <= 0.0 || bw <= 0.0 || bh <= 0.0 {
        return;
    }
    let (w, h) = match fit_of(scaling) {
        "fit" => (bw, bh),
        "fill" => {
            let k = (bw / iw).max(bh / ih);
            (iw * k, ih * k)
        }
        _ => {
            let k = (bw / iw).min(bh / ih);
            (iw * k, ih * k)
        }
    };
    draw_image(
        cv,
        img,
        bx + (bw - w) / 2.0,
        by + (bh - h) / 2.0,
        w,
        h,
        1.0,
        Some((bx, by, bw, bh)),
    );
}

/// A button without button details: Desktop's blank button (a 2 px grey outline) and the
/// visual's title, if any.
fn button_fallback(cv: &mut Canvas, v: &Value, b: Bx, ctx: &Ctx<'_>) {
    cv.round_rect(
        1.0,
        1.0,
        (b.w - 2.0).max(0.0),
        (b.h - 2.0).max(0.0),
        0.0,
        None,
        Some((Rgb(0x66, 0x66, 0x66), 2.0, None)),
    );
    let t = data::clip(sk(v, "title"), 60);
    if !t.is_empty() {
        let px = ctx.px;
        let s = charts::fit(ctx, &t, b.w - px, px);
        charts::tx(cv, ctx, b.w / 2.0, b.h / 2.0, &s, px, ctx.fg2, Anchor::Middle);
    }
}

/// Small multiples under the Fluent 2 base theme, as Power BI Desktop 2.161.732.0 drew them
/// (docs/dev/render.md "Small multiples"): 25 px between two panels' plots, parted by a 1 px #D1D1D1
/// rule 12 px after the first, from 11 px above the panel titles to 11 px under the plots; the
/// panel titles 12 px, 5 px into the panel.
const SM_FLUENT2_GAP: f32 = 25.0;
const SM_FLUENT2_RULE_OVER: f32 = 11.0;
const SM_FLUENT2_RULE: Rgb = Rgb(0xD1, 0xD1, 0xD1);
const SM_FLUENT2_RULE_AFTER: f32 = 12.0;
const SM_FLUENT2_TITLE: (f32, f32) = (12.0, 5.0);

/// Most small-multiple panels a grid shows at once; past them it scrolls (#35).
const SM_MAX_PANELS: usize = 36;

/// The small multiple of each of `values` (the rows' split values) as the grid orders them: its
/// rank among the distinct values (`key_of`), and how many distinct values there are. They are in
/// the order of the column's model sort-by `keys` ([`sort_keys_of`]), then of the values
/// (`cmp_raw`), then of their keys. The engine numbers the multiples of its windows
/// (`visual.rows`, #35) with it too, so a window's multiples take their place in the grid.
pub fn multiple_ranks<'a>(
    lang: TextOrder,
    keys: Option<&HashMap<String, Value>>,
    values: impl IntoIterator<Item = &'a Value>,
) -> (Vec<usize>, usize) {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut firsts: Vec<(&Value, String)> = Vec::new();
    let of: Vec<usize> = values
        .into_iter()
        .map(|x| {
            let key = key_of(x);
            let n = at.len();
            *at.entry(key.clone()).or_insert_with(|| {
                firsts.push((x, key));
                n
            })
        })
        .collect();
    let mut order: Vec<usize> = (0..firsts.len()).collect();
    order.sort_by(|a, b| match (firsts.get(*a), firsts.get(*b)) {
        (Some(x), Some(y)) => data::cmp_by(lang, keys, x.0, y.0).then_with(|| x.1.cmp(&y.1)),
        _ => std::cmp::Ordering::Equal,
    });
    let mut rank = vec![0usize; firsts.len()];
    for (r, g) in order.iter().enumerate() {
        if let Some(x) = rank.get_mut(*g) {
            *x = r;
        }
    }
    let ranks = of.iter().map(|g| rank.get(*g).copied().unwrap_or(0)).collect();
    (ranks, firsts.len())
}

/// Column `c` of a visual in its small-multiple panels, whose data leaves out split column `ci`.
fn panel_col(ci: usize, c: usize) -> usize {
    if c > ci { c - 1 } else { c }
}

/// A panel's format: the visual's, its settings by data column moved with the columns.
fn panel_format(f: &Fmt, ci: usize) -> Fmt {
    let shift = |c: usize| panel_col(ci, c);
    let mut sub = f.clone();
    sub.sm = None;
    sub.legend_show = Some(false);
    sub.colors.by_col = f
        .colors
        .by_col
        .iter()
        .filter(|(c, _)| **c != ci)
        .map(|(c, x)| (shift(*c), *x))
        .collect();
    sub.col_styles = f
        .col_styles
        .iter()
        .filter(|(c, _)| **c != ci)
        .map(|(c, x)| (shift(*c), *x))
        .collect();
    sub.lines = f
        .lines
        .iter()
        .map(|l| {
            let mut l = l.clone();
            if let Some(c) = l.get("column").and_then(Value::as_u64)
                && let Some(o) = l.as_object_mut()
            {
                o.insert("column".into(), Value::from(shift(c as usize) as u64));
            }
            l
        })
        .collect();
    // per-series label and line settings follow their data column too (the split one dropped)
    for key in ["series_labels", "series_lines"] {
        if let Some(list) = sub.raw.get_mut(key).and_then(Value::as_array_mut) {
            list.retain(|e| e.get("column").and_then(Value::as_u64) != Some(ci as u64));
            for e in list.iter_mut() {
                if let Some(c) = e.get("column").and_then(Value::as_u64)
                    && let Some(o) = e.as_object_mut()
                {
                    o.insert("column".into(), Value::from(shift(c as usize) as u64));
                }
            }
        }
    }
    sub
}

/// Small multiples with their one legend, for all the panels.
fn small_multiples(cv: &mut Canvas, ds: &data::Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>, k: &str) {
    // (what is drawn of a scatter chart's points is said once, under its panels)
    let b = match k {
        "scatter" => heat::line(cv, ds, b, f, ctx, false),
        _ => b,
    };
    let split = f.sm.map(|s| s.0).filter(|ci| *ci < ds.cols.len());
    let Some(ci) = split else {
        return multiples_grid(cv, ds, b, f, ctx, k);
    };
    // the visual without its split column: the series of every panel
    let whole = data::Dataset {
        cols: without(&ds.cols, ci),
        rows: ds.rows.iter().map(|r| without(r, ci)).collect(),
        multiples: ds.multiples.clone(),
        ..data::Dataset::default()
    };
    let cd = data::chart_data(
        &whole,
        ctx,
        Some(&panel_format(f, ci)),
        charts::MAX_SCROLLED_CATEGORIES,
    );
    let mut ds = ds.clone();
    if !cd.legend_name.is_empty() {
        ds.legend = cd
            .series
            .iter()
            .filter(|s| !s.y2)
            .map(|s| s.raw.clone())
            .collect();
    }
    let ds = &ds;
    if !charts::want_legend(f, &cd) {
        return multiples_grid(cv, ds, b, f, ctx, k);
    }
    let items = charts::items(&cd.series);
    if charts::side_legend(cv, ctx, f, &items, &cd.legend_name, b, false, |cv, b, f| {
        multiples_grid(cv, ds, b, f, ctx, k)
    }) {
        return;
    }
    let (lt, lb) = charts::place_legend(cv, ctx, f, &items, &cd.legend_name, b);
    let rest = Bx {
        w: b.w,
        h: (b.h - lt - lb).max(1.0),
    };
    if let Some(mut layer) = cv.layer(0.0, lt, rest.w, rest.h) {
        multiples_grid(&mut layer, ds, rest, f, ctx, k);
        cv.draw(&layer, 0.0, lt, 1.0);
    }
}

/// The analysis lines of the small multiple of `value`, their columns without the split one
/// (`ci`).
fn panel_lines(all: &[lines::Lines], value: &Value, ci: usize) -> Vec<lines::Lines> {
    let key = data::key_of(value);
    all.iter()
        .filter(|l| l.column != ci && l.panel.as_ref().is_some_and(|p| data::key_of(p) == key))
        .map(|l| l.clone().at_column(panel_col(ci, l.column)))
        .collect()
}

/// `row` without its cell `ci`.
fn without<T: Clone>(row: &[T], ci: usize) -> Vec<T> {
    row.iter()
        .enumerate()
        .filter(|(i, _)| *i != ci)
        .map(|(_, c)| c.clone())
        .collect()
}

/// One panel per value of the split column, each drawn by the chart's renderer.
fn multiples_grid(cv: &mut Canvas, ds: &data::Dataset, b: Bx, f: &Fmt, ctx: &Ctx<'_>, k: &str) {
    let Some((ci, sm_rows, sm_cols)) = f.sm else {
        return;
    };
    if ci >= ds.cols.len() {
        return draw_body(cv, ds, b, f, ctx, &Value::Null, k);
    }
    // the multiples held, in the grid's order; a window of them (`data.multiples`, #35) lies
    // from multiple `base` of the `all` the whole result has
    let (ranks, held) = multiple_ranks(
        ctx.order,
        ds.cols.get(ci).and_then(|c| c.sort_keys.as_deref()),
        ds.rows.iter().map(|r| r.get(ci).unwrap_or(&Value::Null)),
    );
    let mut groups: Vec<(Value, Vec<Vec<Value>>, Vec<usize>)> =
        vec![(Value::Null, Vec::new(), Vec::new()); held];
    for (ri, (r, g)) in ds.rows.iter().zip(&ranks).enumerate() {
        if let Some(g) = groups.get_mut(*g) {
            if g.2.is_empty() {
                g.0 = r.get(ci).cloned().unwrap_or(Value::Null);
            }
            g.1.push(
                r.iter()
                    .enumerate()
                    .filter(|(i, _)| *i != ci)
                    .map(|(_, c)| c.clone())
                    .collect(),
            );
            g.2.push(ri);
        }
    }
    let base = ds.multiples.as_ref().map_or(0, |w| w.offset);
    let all = ds
        .multiples
        .as_ref()
        .map_or(held, |w| w.all)
        .max(base.saturating_add(held));
    let n = all.clamp(1, SM_MAX_PANELS);
    let mut cols = if sm_cols > 0 {
        sm_cols
    } else {
        ((n as f32 * b.w / b.h.max(1.0)).sqrt().ceil() as usize).max(1)
    };
    cols = cols.clamp(1, n);
    let rows_n = if sm_rows > 0 {
        sm_rows.min(n.div_ceil(cols))
    } else {
        n.div_ceil(cols)
    };
    // past the panels the grid shows, it scrolls by rows of panels from the reader's (#35): a
    // scroll bar at its right
    let shown = cols.saturating_mul(rows_n.max(1));
    let scrolls = all > shown && b.w > axes::SCROLL * 4.0;
    let last = all.saturating_sub(shown).div_ceil(cols).saturating_mul(cols);
    let first = if scrolls {
        ctx.scrolled_to().min(last) / cols * cols
    } else {
        0
    };
    let end = all.min(first.saturating_add(shown));
    let gw = if scrolls { b.w - axes::SCROLL } else { b.w };
    // Fluent 2: Desktop 2.161.732.0's 25 px between two panels, a rule in it (below)
    let fluent2 = charts::fluent2_bars(ctx);
    let gap = if fluent2 { SM_FLUENT2_GAP } else { 6.0 };
    let px = ctx.px;
    let pw = (gw - gap * (cols - 1) as f32) / cols as f32;
    let ph = (b.h - gap * (rows_n.max(1) - 1) as f32) / rows_n.max(1) as f32;
    if scrolls {
        let track = b.h.max(0.0);
        let len = (shown as f32 / all as f32 * track).clamp(20.0_f32.min(track), track);
        let at = hits::ScrollView::thumb_at(track, len, first, all, shown);
        cv.rect(gw, 0.0, axes::SCROLL, track, ctx.scroll_track, 1.0);
        cv.rect(gw, at, axes::SCROLL, len, ctx.scroll_thumb, 1.0);
        let v = hits::ScrollView {
            unit: "multiples",
            across: false,
            second: false,
            first,
            shown,
            count: all,
            all,
            step: ph + gap,
            per: cols,
            bar: (gw, 0.0, axes::SCROLL, track),
            thumb: (at, len),
            track: (0.0, track),
        };
        hits::scroll_view(cv, ctx, (0.0, 0.0, b.w, b.h), v);
    }
    // the panels in view, those of the window held (the others blank until they come)
    let view: Vec<(usize, &(Value, Vec<Vec<Value>>, Vec<usize>))> = (first..end)
        .enumerate()
        .filter_map(|(i, g)| Some((i, groups.get(g.checked_sub(base)?)?)))
        .collect();
    let th = px * 1.5;
    let cols2 = without(&ds.cols, ci);
    let shift = |c: usize| panel_col(ci, c);
    let mut sub = panel_format(f, ci);
    // the panels share one value scale and draw its labels once: beside each row's first panel,
    // or under the last row for bars (Power BI Desktop 2.161.732.0, docs/dev/render.md "Small multiples")
    let n_shown = end.saturating_sub(first);
    // a panel's error bars: the bounds of its own rows; none on a stacked chart, whose panels
    // would lose their one scale (`limits`: `error_multiples`)
    let panel_errs = |errs: &[data::ErrRows], at_rows: &[usize]| -> Vec<data::ErrRows> {
        if !ds.analytics.draws("error_bars") || matches!(k, "colS" | "barS" | "colP" | "barP") {
            return Vec::new();
        }
        let of = |a: &[Option<f64>]| at_rows.iter().map(|r| a.get(*r).copied().flatten()).collect();
        errs.iter()
            .filter(|e| e.column != ci)
            .map(|e| data::ErrRows {
                column: shift(e.column),
                upper: of(&e.upper),
                lower: of(&e.lower),
            })
            .collect()
    };
    // the lit values of the whole categories of a panel
    let panel_lit = |value: &Value| -> Option<Vec<Vec<Value>>> {
        let key = data::key_of(value);
        let of = |r: &&Vec<Value>| data::key_of(r.get(ci).unwrap_or(&Value::Null)) == key;
        let rows = ds.line_hl.as_ref()?.iter().filter(of);
        Some(rows.map(|r| without(r, ci)).collect())
    };
    // what the engine evaluated of the whole categories of a panel, by its value (a line beside a legend)
    let panel_wider = |value: &Value| -> Vec<data::Level> {
        let Some(l) = ds.wider() else {
            return Vec::new();
        };
        let key = data::key_of(value);
        let of = |r: &Vec<Value>| data::key_of(r.get(ci).unwrap_or(&Value::Null)) == key;
        let (at, rows): (Vec<usize>, Vec<&Vec<Value>>) =
            l.data.iter().enumerate().filter(|(_, r)| of(r)).unzip();
        vec![data::Level {
            rows: l.rows,
            cols: l.cols,
            data: rows.into_iter().map(|r| without(r, ci)).collect(),
            fmts: l.fmts.moved(|c| (c != ci).then(|| shift(c))).of_rows(&at),
            errs: panel_errs(&l.errs, &at),
        }]
    };
    sub.y.shared = view
        .iter()
        .filter_map(|(_, (value, rows, at_rows))| {
            let pds = data::Dataset {
                cols: cols2.clone(),
                rows: rows.clone(),
                errs: panel_errs(&ds.errs, at_rows),
                subtotals: panel_wider(value),
                ..data::Dataset::default()
            };
            charts::panel_range(&pds, &sub, ctx, k)
        })
        .reduce(|a, z| (a.0.min(z.0), a.1.max(z.1)));
    // Fluent 2 column panels turn their category labels upright, all alike (Desktop 2.161.732.0)
    sub.x.upright = fluent2 && matches!(k, "col" | "colS" | "colP" | "combo" | "comboS");
    // 100 % panels end alike, unless a negative share stretches one of them under zero
    let negative = || {
        ds.rows
            .iter()
            .flatten()
            .any(|x| data::fin(x).is_some_and(|x| x < 0.0))
    };
    let one_axis = sub.y.shared.is_some() || (matches!(k, "colP" | "barP" | "areaP") && !negative());
    let horiz = matches!(k, "bar" | "barS" | "barP");
    let ccol = ds.cols.get(ci).map(|c| c.cf());
    for (i, (value, rows, at_rows)) in view.iter().copied() {
        let (gx, gy) = ((i % cols) as f32 * (pw + gap), (i / cols) as f32 * (ph + gap));
        let label = crate::fmt::fmt_cell(value, ccol.as_ref(), &ctx.loc, false);
        let label = if label.is_empty() { ctx.blank() } else { label };
        if fluent2 {
            // Fluent 2: the title 12 px in the text colour, 5 px into the panel
            let (tpx, inset) = SM_FLUENT2_TITLE;
            let t = charts::fit(ctx, &label, (pw - inset).max(0.0), tpx);
            charts::tx(cv, ctx, gx + inset, gy + th / 2.0, &t, tpx, ctx.fg, Anchor::Start);
        } else {
            let t = charts::fit(ctx, &label, pw, px);
            charts::tx(
                cv,
                ctx,
                gx + pw / 2.0,
                gy + th / 2.0,
                &t,
                px,
                ctx.fg2,
                Anchor::Middle,
            );
        }
        // Fluent 2: a rule in the gap after the panel, beside it and under it, on whole pixels
        // so that it stays one crisp pixel wide; the one beside it runs from 11 px above the
        // panel's title (its line box) to 11 px under its plot (drawn below)
        let mut side_rule = None;
        if fluent2 {
            let (rule, after) = (SM_FLUENT2_RULE, SM_FLUENT2_RULE_AFTER);
            if i % cols + 1 < cols && i + 1 < n_shown {
                let title_top = gy + th / 2.0 - axes::line_h(SM_FLUENT2_TITLE.0) / 2.0;
                side_rule = Some((
                    (gx + pw + after).round(),
                    (title_top - SM_FLUENT2_RULE_OVER).max(gy - gap / 2.0),
                ));
            }
            if i + cols < n_shown {
                let w = pw + if i % cols + 1 < cols { gap } else { 0.0 };
                cv.rect(gx, (gy + ph + after).round(), w, 1.0, rule, 1.0);
            }
        }
        let pb = Bx {
            w: pw.max(4.0),
            h: (ph - th).max(4.0),
        };
        let mut styles = HashMap::new();
        for (r, k0) in at_rows.iter().enumerate() {
            for c in 0..ds.cols.len() {
                if c != ci
                    && let Some(s) = ds.styles.get(&(*k0, c))
                {
                    styles.insert((r, shift(c)), s.clone());
                }
            }
        }
        // a highlighted visual: each panel highlights its own rows
        let hl = ds.hl.as_ref().map(|h| {
            at_rows
                .iter()
                .map(|r| {
                    h.get(*r)
                        .map(|x| {
                            x.iter()
                                .enumerate()
                                .filter(|(i, _)| *i != ci)
                                .map(|(_, c)| c.clone())
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .collect()
        });
        let pds = data::Dataset {
            errs: panel_errs(&ds.errs, at_rows),
            subtotals: panel_wider(value),
            analytics: data::Analytics {
                limits: ds.analytics.limits.clone(),
                lines: panel_lines(&ds.analytics.lines, value, ci),
                ..data::Analytics::default()
            },
            cols: cols2.clone(),
            rows: rows.clone(),
            truncated: ds.truncated,
            styles,
            fmts: ds.fmts.moved(|c| (c != ci).then(|| shift(c))).of_rows(at_rows),
            hl,
            line_hl: panel_lit(value),
            legend: ds.legend.clone(),
            ..data::Dataset::default()
        };
        let mut psub = sub.clone();
        psub.y.bare = one_axis
            && if horiz {
                i.saturating_add(cols) < n_shown
            } else {
                i % cols != 0
            };
        let mut plot_bottom = None;
        if let Some(mut panel) = cv.layer(gx, gy + th, pb.w, pb.h) {
            // the panel's points are the visual's, with the panel's value
            ctx.ix.set_panel(Some((ci, value.clone())));
            draw_body(&mut panel, &pds, pb, &psub, ctx, &Value::Null, k);
            ctx.ix.set_panel(None);
            cv.draw(&panel, gx, gy + th, 1.0);
            plot_bottom = panel.plot_bottom;
        }
        if let Some((x, top)) = side_rule {
            // without a plot (a panel too small for one), down the panel's height
            let top = top.max(0.0).round();
            let end = plot_bottom
                .map_or(gy + ph, |p| gy + th + p + SM_FLUENT2_RULE_OVER)
                .min(gy + ph)
                .round();
            cv.rect(x, top, 1.0, (end - top).max(0.0), SM_FLUENT2_RULE, 1.0);
        }
    }
}

/// What the note of a drawn chart says of its analytics: what is BIcraft's own estimate, then what
/// is not drawn, and why ([`limits`]).
fn analytics_note(ds: &data::Dataset, f: &Fmt, k: &str) -> Option<String> {
    let mut said: Vec<&str> = Vec::new();
    let on =
        |kind: &str| k == "line" && f.lines.iter().any(|l| sk(l, "kind") == kind) && ds.analytics.draws(kind);
    if on("anomaly_detection") {
        said.push("anomalies and their expected range are BIcraft's own estimate, not Power BI's result.");
    }
    if on("forecast") && ds.analytics.forecast.is_some() {
        said.push("the forecast and its interval are BIcraft's own estimate, not Power BI's result.");
    }
    for l in &ds.analytics.limits {
        // one sentence can be about several kinds of lines
        if !said.contains(&l.text(false)) {
            said.push(l.text(false));
        }
    }
    (!said.is_empty()).then(|| said.join(" "))
}

#[cfg(test)]
mod analytics_tests;
#[cfg(test)]
mod bar_label_tests;
#[cfg(test)]
mod cuts_tests;
#[cfg(test)]
mod empty_box_tests;
#[cfg(test)]
#[path = "../../../testsupport/empty_cases.rs"]
mod empty_cases;
#[cfg(test)]
mod lacks_tests;
#[cfg(test)]
mod maps_tests;
#[cfg(test)]
mod mirror_tests;
#[cfg(test)]
mod numaxis_tests;
#[cfg(test)]
mod own_data_tests;
#[cfg(test)]
#[path = "../../../testsupport/own_sizes.rs"]
mod own_sizes;
#[cfg(test)]
mod own_sizes_tests;
#[cfg(test)]
mod past_tests;
#[cfg(test)]
mod pdf_tests;
#[cfg(test)]
mod plot_room_tests;
#[cfg(test)]
mod rest_tests;
#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod short_tests;
#[cfg(test)]
mod spread_tests;
#[cfg(test)]
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod timeaxis_tests;
#[cfg(test)]
mod viewer_tests;
#[cfg(test)]
mod without_tests;

/// What a visual whose query fails as a whole says of it (`data.error`; the data the preview kept
/// beside it is not drawn).
#[derive(Default)]
struct VisualError {
    kind: String,
    /// The calculation, measure or value that fails.
    name: String,
    /// DAX's error, of a measure or a value.
    why: String,
    /// The error, when the UI strings word it.
    cause: String,
}

/// The error of a visual whose query fails as a whole.
fn visual_error(v: &Value) -> Option<VisualError> {
    let e = get(get(v, "data"), "error");
    let kind = sk(e, "kind");
    if kind.is_empty() {
        return None;
    }
    Some(VisualError {
        kind: kind.to_string(),
        name: data::clip(sk(e, "name"), 200),
        why: data::clip(sk(e, "why"), 400),
        cause: sk(e, "cause").to_string(),
    })
}

/// Whether a visual of `kind` shows values: neither a decoration, nor key influencers, which has its
/// own words.
fn takes_data(kind: &str) -> bool {
    !matches!(
        kind,
        "text" | "button" | "image" | "nav" | "bmnav" | "shape" | "keyInf"
    )
}

/// What visual `v` without values says: that it cannot show them and why, or that they are not read
/// or not there yet, over the names of its fields.
fn without_state(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, v: &Value, lacks: &without::Without) {
    let (headline, detail) = without_said(ctx, v, lacks);
    state_words(cv, ctx, b, &headline, &detail, lacks.status == "error");
}

/// What [`without_state`] says, and what it says under it.
fn without_said(ctx: &Ctx<'_>, v: &Value, lacks: &without::Without) -> (String, String) {
    let words = lacks.words(ctx);
    match lacks.status {
        "error" => (ctx.t(without::CANNOT_SHOW.0, without::CANNOT_SHOW.1), words),
        _ => (words, without::fields(v)),
    }
}

/// A tooltip over the whole of `b`.
fn told_over(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, tip: (String, String)) {
    let at = hits::HitShape::Rect {
        x: 0.0,
        y: 0.0,
        w: b.w,
        h: b.h,
    };
    cv.hit(ctx.ix.hit(at, hits::HitAction::None, vec![tip]));
}

/// A visual's error state: a crossed circle and the headline over the detail, centred, in the
/// theme's foreground and muted inks; nothing of the visual's data.
fn visual_error_state(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, error: &VisualError) {
    let name = error.name.as_str();
    let headline = ctx.t(without::CANNOT_SHOW.0, without::CANNOT_SHOW.1);
    let why = || match error.cause.as_str() {
        "too_large" => ctx.t(
            "visual_error_too_large",
            "a Currency result is too large or too small.",
        ),
        "by_zero" => ctx.t("visual_error_by_zero", "a Currency is divided by zero."),
        _ => error.why.clone(),
    };
    let detail = match error.kind.as_str() {
        "measure" => ctx
            .t("visual_error_measure", "The measure {0} has an error: {1}")
            .replacen("{1}", &why(), 1)
            .replacen("{0}", name, 1),
        "value" if name.is_empty() => why(),
        "value" => ctx
            .t("visual_error_value", "{0} has an error: {1}")
            .replacen("{1}", &why(), 1)
            .replacen("{0}", name, 1),
        "visual_calculation" => ctx
            .t(
                "visual_error_calculation",
                "The visual calculation {0} has an error.",
            )
            .replace("{0}", name),
        "legend_values" => ctx.t(
            "visual_error_legend",
            "With a legend, this chart takes a single value: remove the other values or the legend.",
        ),
        "sparkline_calculation_group" => ctx.t(
            "visual_error_sparkline_group",
            "A calculation group applies to these sparklines as a whole: apply it to each point instead.",
        ),
        _ => String::new(),
    };
    state_words(cv, ctx, b, &headline, &detail, true);
}

/// `headline` over `detail` in the middle of `b`, under a crossed circle when `crossed` and there is
/// room for it. Where not every word has room, the tooltip says them all; where none has, a warning sign stands for them.
fn state_words(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, headline: &str, detail: &str, crossed: bool) {
    let whole = |cv: &mut Canvas| told_over(cv, ctx, b, (headline.to_string(), detail.to_string()));
    if !without::has_room(b) {
        let size = b.w.min(b.h).min(12.0);
        past::sign(cv, ctx, ((b.w - size) / 2.0, (b.h - size) / 2.0), size);
        return whole(cv);
    }
    let (cx, r) = (b.w / 2.0, 9.0f32);
    let f = Font::new(&ctx.font, 12.0);
    let width = (b.w - 16.0).max(10.0);
    let mut lines = nothing::lines(ctx, &f, headline, width);
    let detail_lines = if detail.is_empty() {
        Vec::new()
    } else {
        nothing::lines(ctx, &f, detail, width)
    };
    let heads = lines.len();
    lines.extend(detail_lines);
    // the circle goes where the headline has no room under it
    let circled = crossed && b.h - r * 2.0 - 12.0 >= heads as f32 * 16.0;
    let over = if circled { r * 2.0 + 8.0 } else { 0.0 };
    let room = ((b.h - over - 4.0) / 16.0).floor().max(1.0) as usize;
    if lines.len() > room {
        lines.truncate(room);
        // the rest is not said
        if let Some(last) = lines.last_mut() {
            *last = ctx.fonts.fit(&f, &format!("{last} …"), width);
        }
        whole(cv);
    }
    let total = over + lines.len() as f32 * 16.0;
    let top = ((b.h - total) / 2.0).max(2.0);
    if circled {
        let cy = top + r;
        cv.circle(cx, cy, r, None, Some((ctx.fg, 1.5)));
        let k = r * 0.45;
        cv.line(cx - k, cy - k, cx + k, cy + k, ctx.fg, 1.5, None);
        cv.line(cx - k, cy + k, cx + k, cy - k, ctx.fg, 1.5, None);
    }
    for (i, line) in lines.iter().enumerate() {
        let ink = if i < heads { ctx.fg } else { ctx.muted };
        cv.text(
            ctx.fonts,
            &Text::new(line, f.clone(), ink)
                .anchor(Anchor::Middle)
                .base(Base::Alphabetic),
            cx,
            top + over + 12.0 + i as f32 * 16.0,
        );
    }
}

/// The prompt on a visual that binds no field: an info icon and the `empty_visual` text (UI
/// language) at the top left, 12 px #252423, where Desktop 2.158 draws its own prompt.
fn empty_visual_prompt(cv: &mut Canvas, ctx: &Ctx<'_>, (w, h): (f32, f32), top: f32) {
    if w < 60.0 {
        return;
    }
    let ink = Rgb(0x25, 0x24, 0x23);
    cv.circle(16.0, top + 17.0, 6.5, None, Some((ink, 1.0)));
    // the "i": a dot over a stem
    cv.circle(16.0, top + 14.0, 0.7, Some((ink, 1.0)), None);
    cv.line(16.0, top + 16.0, 16.0, top + 20.5, ink, 1.0, None);
    let text = ctx.t("empty_visual", "Add fields to show data in this visual");
    let f = Font::new(&ctx.font, 12.0);
    let room = (w - 40.0).max(10.0);
    // on several lines in a narrow visual, as many as it has room for
    let mut lines = nothing::lines(ctx, &f, &text, room);
    let most = ((h - top - 10.0) / 16.0).floor().max(1.0) as usize;
    if lines.len() > most {
        let rest = lines.split_off(most - 1).join(" ");
        lines.push(ctx.fonts.fit(&f, &rest, room));
    }
    for (i, t) in lines.iter().enumerate() {
        cv.text(
            ctx.fonts,
            &Text::new(t, f.clone(), ink)
                .anchor(Anchor::Start)
                .base(Base::Alphabetic),
            34.0,
            top + 22.0 + i as f32 * 16.0,
        );
    }
}

#[cfg(test)]
mod keyinf_tests;

#[cfg(test)]
mod gantt_tests;
