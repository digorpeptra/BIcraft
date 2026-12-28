//! Report pages rendered by `bicraft-render` off the window's thread, at the size and DPI they
//! are shown at, with their hit maps. Results are cached by snapshot, page and scale (a new
//! selection or slicer state is a new snapshot), and only the latest request is drawn when
//! several queue up (a window being resized).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use bicraft_env::timings;
use bicraft_render::fallback::Fallback;
use bicraft_render::gantt::View as GanttView;
use bicraft_render::states::Pointer;
use bicraft_render::{FontBook, GridDots, PageImage, RenderOptions};
use serde_json::Value;

use crate::source::{Assets, Loaded, Notify};
use crate::visual_rows::Further;

/// Rendered pages kept.
const CACHE: usize = 8;
/// Largest page drawn, in device pixels (the scale is lowered to fit).
const MAX_PIXELS: u64 = 40_000_000;

/// What a rendered page is: the snapshot, the page, the scale (per mille), the view of it
/// (0: the page itself; else a focus mode's layout, [`crate::focus::Focus::view_key`]) and
/// whether it is drawn in high contrast (View › High-contrast colours, never in the file), and
/// where the reader's pointer is (a hash of the [`Pointer`]: 0 for none; a button under it is
/// drawn in its hover or press state), and the reader's view of the Gantts (a hash of their
/// [`GanttView`]s: 0 for none; scrolled lines and zoomed time lines), and the reader's scroll
/// position in the visuals whose items overflow (a hash of their [`Scrolls`]: 0 for none), and
/// the author's grid drawn under the visuals (View › Gridlines: its step and dot side in
/// thousandths of a report pixel and its colour; `None` for none), and the reader's today (a
/// serial day: a Gantt's today line; `None` without a clock), and the tables' rows read past the
/// snapshot's (`crate::visual_rows::Further::key`: 0 for none), and the faces found for the
/// characters the bundled ones lack (`Fallback::generation`: 0 for none), and the parts of the
/// browser app that have come (`bicraft_parts::answered`: a map drawn before its details).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub seq: u64,
    pub page: usize,
    pub scale_milli: u32,
    pub view: u64,
    pub high_contrast: bool,
    pub pointer: u64,
    pub gantt: u64,
    pub scroll: u64,
    pub rows: u64,
    pub grid: Option<(u32, u32, u32, [u8; 4])>,
    pub today: Option<i64>,
    pub faces: u64,
    pub parts: usize,
}

/// The reader's view of each Gantt, by visual name: the app's view state
/// ([`bicraft_render::RenderOptions::gantt`]).
pub type GanttViews = HashMap<String, GanttView>;

/// The first item the reader scrolled each visual to, by visual name (a grid's first column by
/// `bicraft_render::hits::across_key`, a legend's first entry under `legend_key`): the app's view state
/// ([`bicraft_render::RenderOptions::scroll`], #35).
pub type Scrolls = HashMap<String, usize>;

impl Key {
    pub fn new(seq: u64, page: usize, scale: f32) -> Key {
        let s = if scale.is_finite() {
            scale.clamp(0.05, 8.0)
        } else {
            1.0
        };
        Key {
            seq,
            page,
            scale_milli: (s * 1000.0).round() as u32,
            view: 0,
            high_contrast: false,
            pointer: 0,
            gantt: 0,
            scroll: 0,
            rows: 0,
            grid: None,
            today: None,
            faces: 0,
            parts: 0,
        }
    }
    /// The same page with the Gantts in the reader's views `g`.
    pub fn with_gantt(self, g: &GanttViews) -> Key {
        use std::hash::{Hash, Hasher};
        let mut list: Vec<(&String, &GanttView)> =
            g.iter().filter(|(_, v)| **v != GanttView::default()).collect();
        if list.is_empty() {
            return Key { gantt: 0, ..self };
        }
        list.sort_by(|a, b| a.0.cmp(b.0));
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for (name, v) in list {
            name.hash(&mut h);
            v.first.hash(&mut h);
            v.zoom.to_bits().hash(&mut h);
            v.at.to_bits().hash(&mut h);
        }
        Key {
            gantt: h.finish() | 1,
            ..self
        }
    }
    /// The same page with its visuals scrolled to the reader's items `t`.
    pub fn with_scroll(self, t: &Scrolls) -> Key {
        use std::hash::{Hash, Hasher};
        let mut list: Vec<(&String, &usize)> = t.iter().filter(|(_, first)| **first > 0).collect();
        if list.is_empty() {
            return Key { scroll: 0, ..self };
        }
        list.sort();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        list.hash(&mut h);
        Key {
            scroll: h.finish() | 1,
            ..self
        }
    }
    /// The same page with the tables' rows read past the snapshot's `f`.
    pub fn with_rows(self, f: &Further) -> Key {
        Key { rows: f.key, ..self }
    }
    /// The same page on the reader's day `today` (a serial day; `None`: no today line).
    pub fn with_today(self, today: Option<i64>) -> Key {
        Key { today, ..self }
    }
    /// The same page with the faces of generation `faces` found.
    pub fn with_faces(self, faces: u64) -> Key {
        Key { faces, ..self }
    }
    /// The same page with `parts` parts of the browser app come.
    pub fn with_parts(self, parts: usize) -> Key {
        Key { parts, ..self }
    }
    /// The same page with the pointer at `p` (`None`: away from every button).
    pub fn with_pointer(self, p: Option<&Pointer>) -> Key {
        let pointer = p.map_or(0, |p| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            p.hash(&mut h);
            h.finish() | 1
        });
        Key { pointer, ..self }
    }
    /// The same page with the author's grid `g` under its visuals (`None`: no grid).
    pub fn with_grid(self, g: Option<GridDots>) -> Key {
        let milli = |v: f32| (v.clamp(0.0, 100_000.0) * 1000.0).round() as u32;
        let grid = g.map(|g| (milli(g.step.0), milli(g.step.1), milli(g.dot), g.rgba));
        Key { grid, ..self }
    }
    /// The author's grid of this page, as the renderer takes it.
    pub fn grid(&self) -> Option<GridDots> {
        self.grid.map(|(x, y, d, rgba)| GridDots {
            step: (x as f32 / 1000.0, y as f32 / 1000.0),
            dot: d as f32 / 1000.0,
            rgba,
        })
    }
    /// The same page drawn as view `view` (a focus mode's layout).
    pub fn with_view(self, view: u64) -> Key {
        Key { view, ..self }
    }
    /// The same page drawn with the high-contrast palette, or not.
    pub fn with_contrast(self, high_contrast: bool) -> Key {
        Key {
            high_contrast,
            ..self
        }
    }
    pub fn scale(&self) -> f32 {
        self.scale_milli as f32 / 1000.0
    }
}

/// A rendered page, or why it could not be.
pub type Rendered = (Key, Result<Arc<PageImage>, String>);

struct Job {
    key: Key,
    turn: u64,
    snap: Arc<serde_json::Value>,
    assets: Arc<Assets>,
    pointer: Option<Pointer>,
    gantt: GanttViews,
    scroll: Scrolls,
    further: Further,
}

/// The pages' fonts: the bundled faces (Selawik), in every shell, so the desktop draws the
/// pixels the browser draws (decision of 2026-11-04, docs/design.md §3). `bicraft-cli render`
/// keeps the system's fonts, for comparisons with Power BI Desktop.
pub fn font_book() -> FontBook {
    FontBook::bundled_only()
}

/// [`font_book`], then `faces` for the characters the bundled faces lack ([`crate::faces`]).
pub fn font_book_with(faces: Option<Arc<Fallback>>) -> FontBook {
    match faces {
        Some(f) => font_book().with_fallback(f),
        None => font_book(),
    }
}

/// Device pixels per report pixel under which the window's pages draw subpixel (LCD) text:
/// below it a report's small text is a few device pixels tall and the subpixels triple its
/// horizontal resolution, as Power BI Desktop's ClearType text does; above it (high-DPI
/// screens) grayscale is sharp enough and colour fringes would only show.
pub const LCD_TEXT_BELOW: f32 = 1.75;

/// Whether a page rendered at `scale` device pixels per report pixel draws subpixel text.
pub fn lcd_text(scale: f32) -> bool {
    scale.is_finite() && scale < LCD_TEXT_BELOW
}

/// Renders one page (on the calling thread), with subpixel text below [`LCD_TEXT_BELOW`]: the
/// page is shown at its own size on whole device pixels (`app.rs`, `texel_rect`).
pub fn render(
    snap: &serde_json::Value,
    assets: &Assets,
    fonts: &FontBook,
    key: Key,
) -> Result<PageImage, String> {
    render_at(
        snap,
        assets,
        fonts,
        key,
        None,
        &GanttViews::new(),
        &Scrolls::new(),
        &Further::default(),
    )
}

/// [`render`] with the reader's pointer at `pointer` (`key` made with [`Key::with_pointer`])
/// and the Gantts in the reader's views `gantt` (`key` made with [`Key::with_gantt`]), the
/// visuals scrolled to the items `scroll` ([`Key::with_scroll`]), the tables' rows read past the
/// snapshot's `further` ([`Key::with_rows`]).
#[allow(clippy::too_many_arguments)]
pub fn render_at(
    snap: &serde_json::Value,
    assets: &Assets,
    fonts: &FontBook,
    key: Key,
    pointer: Option<&Pointer>,
    gantt: &GanttViews,
    scroll: &Scrolls,
    further: &Further,
) -> Result<PageImage, String> {
    let opts = RenderOptions {
        pointer: pointer.cloned(),
        gantt: gantt.clone(),
        scroll: scroll.clone(),
        read_further: further.visuals.clone(),
        windows: further.windows.clone(),
        unread: further.unread.clone(),
        scale: key.scale(),
        hits: true,
        raw: true,
        max_pixels: MAX_PIXELS,
        lcd_text: lcd_text(key.scale()),
        high_contrast: key.high_contrast,
        grid: key.grid(),
        today: key.today.map(|d| d as f64),
        ..RenderOptions::default()
    };
    let img = bicraft_render::render_page(snap, key.page, assets, fonts, &opts).map_err(|e| e.to_string())?;
    let expected = (img.width as usize)
        .checked_mul(img.height as usize)
        .and_then(|n| n.checked_mul(4));
    if expected != Some(img.rgba.len()) {
        return Err("the renderer returned a malformed image".into());
    }
    Ok(img)
}

/// The render thread and its cache.
pub struct Pages {
    tx: Option<Sender<Job>>,
    rx: Option<Receiver<(u64, Rendered)>>,
    /// The pages kept, each with the turn it was last asked for in: what stands in for a page
    /// being drawn is the page asked for last (the one shown, or one drawn since on the way
    /// there), not the one drawn last.
    cache: Vec<(u64, Rendered)>,
    /// The pictures in use, freed off the window's thread.
    pub(crate) kept: crate::discard::Kept,
    /// The turn of the page asked for now: one more each time another page is asked for.
    turn: u64,
    asked: Option<Key>,
    in_flight: Option<Key>,
    /// Renders on the window's thread (tests: deterministic frames).
    sync: Option<FontBook>,
    /// Tests: no page is drawn, as while a slow one renders.
    #[cfg(test)]
    pub(crate) held: bool,
}

impl Pages {
    /// A render thread that wakes the window with `notify` when a page is ready, drawing with
    /// [`font_book_with`] `faces`.
    pub fn threaded(notify: Notify, faces: Option<Arc<Fallback>>) -> Pages {
        let own = faces.clone();
        let (tx, jobs) = channel::<Job>();
        let (done, rx) = channel::<(u64, Rendered)>();
        let spawned = std::thread::Builder::new()
            .name("bicraft-render".into())
            .spawn(move || {
                let fonts = font_book_with(own);
                timings::mark("page fonts read");
                while let Ok(mut job) = jobs.recv() {
                    // only the latest request matters
                    loop {
                        match jobs.try_recv() {
                            Ok(j) => job = j,
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => return,
                        }
                    }
                    timings::mark("page render starts");
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        render_at(
                            &job.snap,
                            &job.assets,
                            &fonts,
                            job.key,
                            job.pointer.as_ref(),
                            &job.gantt,
                            &job.scroll,
                            &job.further,
                        )
                    }))
                    .unwrap_or_else(|_| Err("internal error while drawing this page: a fault of BIcraft; if it comes back, report it with \
                             what File \u{203a} About, Copy diagnostics gives".into()));
                    timings::mark("page rendered");
                    if done.send((job.turn, (job.key, r.map(Arc::new)))).is_err() {
                        return;
                    }
                    notify();
                }
            })
            .is_ok();
        Pages {
            tx: spawned.then_some(tx),
            rx: spawned.then_some(rx),
            cache: Vec::new(),
            kept: crate::discard::Kept::default(),
            turn: 0,
            asked: None,
            in_flight: None,
            sync: (!spawned).then(|| font_book_with(faces)),
            #[cfg(test)]
            held: false,
        }
    }

    /// Renders on the caller's thread with `fonts`.
    pub fn synchronous(fonts: FontBook) -> Pages {
        Pages {
            tx: None,
            rx: None,
            cache: Vec::new(),
            kept: crate::discard::Kept::default(),
            turn: 0,
            asked: None,
            in_flight: None,
            sync: Some(fonts),
            #[cfg(test)]
            held: false,
        }
    }

    /// Takes in the pages drawn. The window does it at each frame, whatever view it shows: a page
    /// asked for as the reader left the report was waited for without end, its spinner turning.
    pub(crate) fn receive(&mut self) {
        let got: Vec<(u64, Rendered)> = match &self.rx {
            Some(rx) => rx.try_iter().collect(),
            None => return,
        };
        for (turn, r) in got {
            if self.in_flight == Some(r.0) {
                self.in_flight = None;
            }
            self.store(turn, r);
        }
    }

    /// Keeps page `r`, asked for in turn `turn`; past [`CACHE`] pages the one asked for longest
    /// ago goes.
    fn store(&mut self, turn: u64, r: Rendered) {
        self.cache.retain(|(_, c)| c.0 != r.0);
        if let Ok(img) = &r.1 {
            self.kept.keep(img);
        }
        self.cache.push((turn, r));
        if self.cache.len() > CACHE
            && let Some(oldest) = (0..self.cache.len()).min_by_key(|i| self.cache.get(*i).map(|c| c.0))
        {
            let _ = self.cache.remove(oldest);
        }
    }

    /// Lets go of the pages of every snapshot but `seqs`, those of the documents still open.
    pub(crate) fn keep_only(&mut self, seqs: &[u64]) {
        self.cache.retain(|(_, c)| seqs.contains(&c.0.seq));
    }

    /// The page asked for last among those kept that `of` takes.
    fn last_asked(&self, of: impl Fn(&Key) -> bool) -> Option<Rendered> {
        self.cache
            .iter()
            .filter(|(_, c)| of(&c.0) && c.1.is_ok())
            .max_by_key(|(turn, _)| *turn)
            .map(|(_, c)| c.clone())
    }

    /// The page for `key`, rendering it when missing; while it renders, the page asked for last of
    /// the same snapshot (or an older one of the same page) stands in, scaled.
    pub fn get(&mut self, loaded: &Loaded, key: Key) -> Option<Rendered> {
        self.get_at(
            loaded,
            key,
            None,
            &GanttViews::new(),
            &Scrolls::new(),
            &Further::default(),
        )
    }

    /// [`Pages::get`] with the reader's pointer at `pointer` (`key` made with
    /// [`Key::with_pointer`]), the Gantts in the views `gantt` ([`Key::with_gantt`]) and the
    /// visuals at the items `scroll` ([`Key::with_scroll`]) and the tables' rows read past the
    /// snapshot's `further` ([`Key::with_rows`]).
    pub fn get_at(
        &mut self,
        loaded: &Loaded,
        key: Key,
        pointer: Option<&Pointer>,
        gantt: &GanttViews,
        scroll: &Scrolls,
        further: &Further,
    ) -> Option<Rendered> {
        self.receive();
        if self.asked != Some(key) {
            self.asked = Some(key);
            self.turn = self.turn.saturating_add(1);
        }
        let turn = self.turn;
        if let Some((t, r)) = self.cache.iter_mut().find(|(_, c)| c.0 == key) {
            *t = turn;
            return Some(r.clone());
        }
        #[cfg(test)]
        if self.held {
            return self.stand_in(key);
        }
        if let Some(fonts) = &self.sync {
            let r = render_at(
                &loaded.snap,
                &loaded.assets,
                fonts,
                key,
                pointer,
                gantt,
                scroll,
                further,
            )
            .map(Arc::new);
            self.store(turn, (key, r.clone()));
            return Some((key, r));
        }
        if self.in_flight != Some(key)
            && let Some(tx) = &self.tx
        {
            let job = Job {
                key,
                turn,
                snap: Arc::clone(&loaded.snap),
                assets: Arc::clone(&loaded.assets),
                pointer: pointer.cloned(),
                gantt: gantt.clone(),
                scroll: scroll.clone(),
                further: further.clone(),
            };
            if tx.send(job).is_ok() {
                self.in_flight = Some(key);
            }
        }
        self.stand_in(key)
    }

    /// The page that stands in for `key` while it is drawn.
    fn stand_in(&self, key: Key) -> Option<Rendered> {
        let same = |k: &Key| k.page == key.page && k.view == key.view;
        self.last_asked(|k| same(k) && k.seq == key.seq)
            .or_else(|| self.last_asked(same))
    }

    /// Drops the drawings of page `page` (every snapshot and scale), so it is drawn again: the
    /// Performance analyzer's Refresh visuals measures that drawing.
    pub fn forget(&mut self, page: usize) {
        self.receive();
        self.cache.retain(|(_, c)| c.0.page != page);
        if self.in_flight.is_some_and(|k| k.page == page) {
            self.in_flight = None;
        }
    }

    /// Whether a page is being rendered.
    pub fn busy(&self) -> bool {
        self.in_flight.is_some()
    }

    /// Pages rendered and kept (tests).
    pub fn cached(&self) -> usize {
        self.cache.len()
    }
}

/// The day snapshot `snap` was asked as of (`view.set_as_of`), which the visuals' `TODAY()` reads: a Gantt's
/// today line is there, not at the reader's today. `None`: the clock's.
pub(crate) fn reference_day(snap: &Value) -> Option<i64> {
    let day = snap.get("as_of")?.as_f64().filter(|d| d.is_finite())?;
    // `as` saturates
    Some(day.floor() as i64)
}

#[cfg(test)]
mod stand_in_tests {
    use super::*;

    /// The today line stood at the reader's today while every value went by the day set.
    #[test]
    fn the_today_line_follows_the_day_set() {
        let mut s = bicraft_engine::Session::new();
        assert_eq!(reference_day(&s.snapshot()), None);
        s.execute(
            "view.set_as_of",
            &serde_json::json!({"as_of": "2026-01-15T10:30:00"}),
        )
        .unwrap();
        assert_eq!(reference_day(&s.snapshot()), Some(46_037));
    }

    /// G246: what stands in for a page being drawn is the page asked for last, not the one drawn
    /// last: a page on the way to a position left since does not come back when it is done.
    #[test]
    fn a_page_drawn_late_does_not_replace_the_one_shown_since() {
        let at = |first: usize| Key::new(1, 0, 1.0).with_scroll(&Scrolls::from([("t".to_string(), first)]));
        let img = || {
            Ok(Arc::new(PageImage {
                page: String::new(),
                display_name: String::new(),
                width: 1,
                height: 1,
                scale: 1.0,
                png: Vec::new(),
                visuals: Vec::new(),
                texts: Vec::new(),
                hits: Vec::new(),
                plots: Vec::new(),
                index: bicraft_render::hover::Index::default(),
                grids: Vec::new(),
                rgba: vec![0; 4],
            }))
        };
        let mut p = Pages::synchronous(FontBook::bundled_only());
        p.store(1, (at(0), img()));
        // asked for in turn 2, drawn after the reader went back to the first position (turn 3)
        for (turn, first) in [(3, 0), (2, 500)] {
            p.store(turn, (at(first), img()));
        }
        assert_eq!(p.stand_in(at(3)).map(|r| r.0), Some(at(0)));
        // drawn on the way to the position asked for now: shown
        p.store(4, (at(600), img()));
        assert_eq!(p.stand_in(at(900)).map(|r| r.0), Some(at(600)));
    }
}
