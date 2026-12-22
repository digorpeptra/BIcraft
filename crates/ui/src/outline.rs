//! The report shown, in words, for a reading view whose window gives screen readers no
//! accessibility tree: the browser's, where eframe drops the one egui builds. The browser shell
//! (`apps/bicraft-web`) keeps a visually hidden HTML copy of this outline beside the canvas:
//! the page's name, its visuals in keyboard order with their names, alt texts, texts and values,
//! and the window's message in a live region (docs/webui.md, "Screen readers"). It says what the
//! page draws and no more: nothing once the reader's access has ended.
//! Role: describe report accessibility

use std::sync::Arc;

use bicraft_render::FontBook;
use bicraft_render::words::{TextTable, text_tables};
use serde_json::Value;

use crate::App;
use crate::i18n::Lang;

/// Most visuals described on a page, and most rows of each one's values.
const MAX_VISUALS: usize = 200;
const MAX_ROWS: usize = 50;
/// Most characters of a text box.
const MAX_TEXT: usize = 5_000;

/// The page shown, in words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outline {
    /// The language of the app's words (`en`, `fr`).
    pub lang: &'static str,
    /// "Report page: Overview", or the sentence that the access has ended.
    pub title: String,
    pub visuals: Vec<Described>,
    /// What the live region says: the window's error, or that the access has ended.
    pub message: String,
}

/// One visual, in words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Described {
    /// Its accessible name (its title and its type).
    pub label: String,
    pub alt: Option<String>,
    /// A text box's text.
    pub text: Option<String>,
    pub values: Option<TextTable>,
    /// "The first 50 of 1,200 rows", when `values` was cut.
    pub cut: Option<String>,
}

/// What an outline is made from: made again only when one of these changes.
#[derive(Clone)]
struct Source {
    snap: Option<Arc<Value>>,
    page: usize,
    lang: Lang,
    ended: bool,
    reading: bool,
    error: Option<String>,
}

impl Source {
    fn of(app: &App) -> Source {
        Source {
            snap: app.loaded.as_ref().map(|l| Arc::clone(&l.snap)),
            page: app.active_page(),
            lang: app.lang,
            ended: app.ended,
            reading: app.chrome.reading(),
            error: app.error.clone(),
        }
    }

    fn same(&self, o: &Source) -> bool {
        let snap = match (&self.snap, &o.snap) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        snap && self.page == o.page
            && self.lang == o.lang
            && self.ended == o.ended
            && self.reading == o.reading
            && self.error == o.error
    }
}

/// Follows the window: gives its outline each time it changes.
#[derive(Default)]
pub struct Follower {
    last: Option<Source>,
    fonts: Option<FontBook>,
}

impl Follower {
    /// The outline of what the window shows, when it is not the one given last.
    pub fn changed(&mut self, app: &App) -> Option<Outline> {
        let now = Source::of(app);
        if self.last.as_ref().is_some_and(|l| l.same(&now)) {
            return None;
        }
        self.last = Some(now);
        let fonts = self
            .fonts
            .get_or_insert_with(|| crate::pages::font_book_with(app.faces.shared()));
        Some(outline(app, fonts))
    }
}

/// The page shown in a reading view (`crate::reading`), in words; empty in the editing app.
pub fn outline(app: &App, fonts: &FontBook) -> Outline {
    let l = app.lang;
    let mut out = Outline {
        lang: l.t("en", "fr"),
        ..Outline::default()
    };
    if app.ended {
        let (title, what) = crate::reading::ended_words(l);
        out.title = title.to_string();
        out.message = format!("{title}. {what}");
        return out;
    }
    if !app.chrome.reading() {
        return out;
    }
    out.message = app.error.clone().unwrap_or_default();
    let Some(loaded) = &app.loaded else {
        return out;
    };
    out.title = crate::visual_focus::page_label(app);
    let page = app.active_page();
    let mut tables = text_tables(&loaded.snap, page, fonts, None, MAX_ROWS);
    let visuals = loaded
        .snap
        .pointer(&format!("/report/pages/{page}/visuals"))
        .and_then(Value::as_array);
    let (_, stops) = crate::visual_focus::order(app).unwrap_or_default();
    for s in stops.into_iter().take(MAX_VISUALS) {
        let v = visuals
            .into_iter()
            .flatten()
            .find(|v| v.get("name").and_then(Value::as_str) == Some(s.name.as_str()));
        let values = tables.remove(&s.name);
        out.visuals.push(Described {
            label: s.label,
            alt: s.alt,
            text: v.and_then(text_of),
            cut: values.as_ref().filter(|t| t.total > t.rows.len()).map(|t| {
                let shown = t.rows.len();
                if t.more {
                    crate::tr!(l, "The first {shown} rows", "Les {shown} premières lignes", shown)
                } else {
                    crate::tr!(
                        l,
                        "The first {shown} of {total} rows",
                        "Les {shown} premières lignes sur {total}",
                        shown,
                        total = t.total
                    )
                }
            }),
            values,
        });
    }
    out
}

/// A text box's text, a line per paragraph.
fn text_of(v: &Value) -> Option<String> {
    let lines: Vec<String> = v
        .pointer("/text/paragraphs")?
        .as_array()?
        .iter()
        .map(|p| {
            p.get("runs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|r| r.get("text").and_then(Value::as_str))
                .collect()
        })
        .collect();
    let text: String = lines.join("\n").chars().take(MAX_TEXT).collect();
    (!text.trim().is_empty()).then_some(text)
}
