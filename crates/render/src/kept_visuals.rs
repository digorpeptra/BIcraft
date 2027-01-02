//! The visuals drawn last, kept from one drawing of a page to the next: a click or a setting that changes one of ten
//! draws that one. A visual is found again by all it is drawn from, its data, its settings, what the reader does with
//! it, what the report and its model say around it, and the pixels under it where its text is drawn over them; never
//! by its name or its place alone.
//!
//! Role: cache visual

use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use serde_json::Value;

use crate::canvas::Canvas;
use crate::data::{arr, get, sk};
use crate::hits::GridRows;
use crate::{RenderOptions, VisualNote};

/// Most pixels kept in all: about three screens of visuals at twice their size.
const MAX_PIXELS: usize = 24_000_000;
/// Most visuals kept.
const MAX_VISUALS: usize = 120;
/// Most click areas kept with a visual: past them it is drawn again.
const MAX_HITS: usize = 30_000;

/// A visual as it was drawn, before it is laid on its page.
pub(crate) struct Drawn {
    pub canvas: Canvas,
    pub note: VisualNote,
    pub grids: Vec<GridRows>,
}

/// The visuals kept, the one used just now at the end.
#[derive(Default)]
pub(crate) struct Visuals(Vec<(u64, Rc<Drawn>)>, pub Count);

/// How many pictures were taken again (the tests read it).
#[derive(Debug, Default)]
pub(crate) struct Count {
    pub reused: usize,
}

impl Visuals {
    pub fn get(&mut self, key: u64) -> Option<Rc<Drawn>> {
        let at = self.0.iter().position(|(k, _)| *k == key)?;
        let found = self.0.remove(at);
        let drawn = Rc::clone(&found.1);
        self.0.push(found);
        self.1.reused = self.1.reused.saturating_add(1);
        Some(drawn)
    }

    /// Keeps `drawn`, and no longer those used longest ago, past what may be kept.
    pub fn keep(&mut self, key: u64, drawn: &Rc<Drawn>) {
        let pixels = |d: &Drawn| d.canvas.pm.pixels().len();
        if pixels(drawn) > MAX_PIXELS / 2 || drawn.canvas.hits.len() > MAX_HITS {
            return;
        }
        self.0.push((key, Rc::clone(drawn)));
        while self.0.len() > MAX_VISUALS || self.0.iter().map(|(_, d)| pixels(d)).sum::<usize>() > MAX_PIXELS
        {
            self.0.remove(0);
        }
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// What a report and its pages say of their filters and of what a click does: the panes show it, a visual shows
/// it by its data alone. So a filter draws again the visuals whose figures it changes, and no other.
const AROUND: [&str; 4] = ["filters", "filter_sort", "filter_pane_format", "interactions"];

/// What a theme says that no visual is drawn from: its name, and the styles by type of visual, which the format of
/// each visual has already. So a theme that gives the bar charts another style draws the bar charts again.
const OF_THE_THEME: [&str; 2] = ["name", "styles"];

/// The mark of all that a page's visuals are drawn from beside their own part of the snapshot `snap`: the report
/// without its visuals, the model, the words, the bookmarks, and the options that are of the whole page.
pub(crate) fn world(snap: &Value, opts: &RenderOptions, whole: (f32, f32)) -> u64 {
    let mut h = DefaultHasher::new();
    for (k, v) in get(snap, "report").as_object().into_iter().flatten() {
        if AROUND.contains(&k.as_str()) {
            continue;
        }
        k.hash(&mut h);
        if let ("theme", Some(theme)) = (k.as_str(), v.as_object()) {
            for said in theme.iter().filter(|(k, _)| !OF_THE_THEME.contains(&k.as_str())) {
                said.hash(&mut h);
            }
            continue;
        }
        if k != "pages" {
            v.hash(&mut h);
            continue;
        }
        for (k, v) in arr(v).iter().filter_map(Value::as_object).flatten() {
            if AROUND.contains(&k.as_str()) {
                continue;
            }
            k.hash(&mut h);
            if k != "visuals" {
                v.hash(&mut h);
            }
        }
    }
    for k in ["model", "ui", "bookmarks"] {
        get(snap, k).hash(&mut h);
    }
    get(get(snap, "interaction"), "bookmark").hash(&mut h);
    let bits = |x: f32| x.to_bits();
    let sides = [opts.scale, whole.0, whole.1].map(bits);
    let switches = [
        opts.badges,
        opts.text_dump,
        opts.data_tables,
        opts.hits,
        opts.lcd_text,
        opts.whole_trees,
        opts.still,
        opts.clear,
    ];
    (sides, switches, &opts.culture).hash(&mut h);
    opts.today.map(f64::to_bits).hash(&mut h);
    opts.engine_words.is_some().hash(&mut h);
    h.finish()
}

/// The mark of visual `v` of page `page` in the `world` given, over the pixels `under`.
pub(crate) fn key(world: u64, page: &str, v: &Value, opts: &RenderOptions, under: Option<&[u8]>) -> u64 {
    let mut h = DefaultHasher::new();
    let name = sk(v, "name");
    (world, page).hash(&mut h);
    v.hash(&mut h);
    under.hash(&mut h);
    opts.pointer.as_ref().filter(|p| p.visual == name).hash(&mut h);
    if let Some(g) = opts.gantt.get(name) {
        (g.first, [g.zoom, g.at, g.across].map(f32::to_bits)).hash(&mut h);
    }
    // (the keys of what the reader scrolled begin with the visual's name)
    let mut scrolled: Vec<(&String, &usize)> =
        opts.scroll.iter().filter(|(k, _)| k.starts_with(name)).collect();
    scrolled.sort_unstable();
    scrolled.hash(&mut h);
    opts.read_further.contains(name).hash(&mut h);
    opts.unread.get(name).hash(&mut h);
    opts.zones_of.iter().any(|z| z == name).hash(&mut h);
    h.finish()
}

#[cfg(test)]
#[path = "kept_visuals_tests.rs"]
mod tests;
