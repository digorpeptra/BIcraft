//! The DAX query view's editing tools (docs/gaps.md G81), pure view state like typing: they
//! change the tab's text, and a quick query runs through `dax.evaluate` as Run does. The TMDL
//! view shares the editing ones ([`Pad`], G106): Cut, Copy, Paste, Comment, Uncomment, Find and
//! replace and the command palette button ([`edit_buttons`]).
//!
//! - **Comment** (Ctrl+/): the lines the selection touches get `// ` at their common indent, or
//!   lose their line comment (`//` or `--`) when every non-blank one has one. The tool bar's
//!   Comment always adds one, its Uncomment removes one from each line that has one.
//! - **Cut, Copy, Paste**: the selected text to the clipboard (and out of the text), the
//!   clipboard's text at the cursor through the shell's clipboard reader (the browser answers
//!   later); Ctrl+X, Ctrl+C and Ctrl+V in the editor do the same.
//! - **Find and replace** (the tool bar's button, Ctrl+F, Ctrl+H for the replace field): a row
//!   above the editor with the match count, previous and next (Shift+Enter, Enter), Replace,
//!   Replace all, Match case and Whole word; the matches are marked in the editor, the current
//!   one selected and scrolled into view; Esc closes the row.
//! - **The Data pane** beside the editor: the model's tables with their columns and measures; a
//!   click on a column or a measure (Enter from the keyboard) inserts its reference at the
//!   editor's cursor; the right-click menu (Shift+F10) of a table, a column or a measure writes
//!   a quick query into a new tab and runs it: the table's first 100 rows, the column's distinct
//!   values and statistics, the measure's value, a table's measures (Define all measures) or a
//!   measure with the measures it references (Define with references), each written by an engine
//!   command (`daxq.quick_query`, `daxq.column_statistics`, G190), so the CLI and MCP write the
//!   same queries. The pane
//!   also lists hierarchies (their levels insert their column) and calculation items; every
//!   field row drags into the editor, inserted where it is dropped. Its **Model** tab shows the
//!   model's objects grouped by kind (calculation groups, cultures, data sources, functions,
//!   measures, perspectives, relationships, roles, shared expressions, tables with their
//!   fields and hierarchies), the Model view's own tree (`model_explorer.rs`): a measure, a
//!   column or a calculation item inserts its reference, Right / Left unroll and roll a branch,
//!   and every menu item runs its engine command as in the Model view.
//! - **The lenses' own line**: [`lift`] lays out the first blank of each DEFINE MEASURE line
//!   taller, so the view draws the Update model lens above the line's text.

use std::collections::BTreeSet;
use std::ops::Range;

use egui::text::{CCursor, CCursorRange};
use egui::{Id, Key, RichText, Ui};
use serde_json::Value;

use crate::App;
use crate::dax_text;
use crate::formula::take_key;
use crate::i18n::Lang;
use crate::icons::Icon;
use crate::theme::Tokens;
use crate::widgets::{self, Why};

/// Most rows the Data pane lists.
const MAX_ROWS: usize = 5000;
/// Longest search text.
const MAX_SEARCH: usize = 200;
/// Longest clipboard text Paste inserts, in bytes.
const MAX_PASTE: usize = 4 << 20;

// --- text ------------------------------------------------------------------------------------

/// The byte offsets where `text`'s lines start.
fn line_starts(text: &str) -> Vec<usize> {
    let mut v = vec![0];
    v.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    v
}

/// The line comment a line starts with after its indent (`//` or `--`), as (where, length with
/// the one space after it).
fn comment_at(line: &str) -> Option<(usize, usize)> {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = line.get(indent..)?;
    if !(rest.starts_with("//") || rest.starts_with("--")) {
        return None;
    }
    let space = usize::from(rest.get(2..3) == Some(" "));
    Some((indent, 2 + space))
}

/// Comments the lines `sel` (bytes) touches, `// ` at the smallest indent of their non-blank
/// ones, or uncomments them when every non-blank one is a line comment. A selection that ends
/// at the start of a line leaves that line out. Returns the new text and where `sel` lands;
/// `None` when the lines are all blank.
pub fn toggle_comment(text: &str, sel: Range<usize>) -> Option<(String, Range<usize>)> {
    comment_lines(text, sel, Comments::Toggle)
}

/// What [`comment_lines`] does to the lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comments {
    /// Uncomment when every non-blank line is a comment, else comment them all.
    Toggle,
    /// `// ` before every non-blank line, commented or not (the ribbon's Comment).
    Add,
    /// The line comment of every line that has one removed (the ribbon's Uncomment).
    Remove,
}

/// [`toggle_comment`], or only comment or only uncomment (`how`). `None` when the lines are
/// all blank, or none has a comment to remove.
pub fn comment_lines(text: &str, sel: Range<usize>, how: Comments) -> Option<(String, Range<usize>)> {
    let a = sel.start.min(sel.end).min(text.len());
    let b = sel.start.max(sel.end).min(text.len());
    let starts = line_starts(text);
    let line_of = |p: usize| starts.partition_point(|&s| s <= p).saturating_sub(1);
    let first = line_of(a);
    let mut last = line_of(b);
    if b > a && last > first && starts.get(last) == Some(&b) {
        last -= 1;
    }
    let line = |k: usize| -> (usize, &str) {
        let s = starts.get(k).copied().unwrap_or(text.len());
        let e = starts.get(k + 1).map_or(text.len(), |n| n - 1);
        (s, text.get(s..e).unwrap_or(""))
    };
    let lines: Vec<(usize, &str)> = (first..=last)
        .map(line)
        .filter(|(_, s)| !s.trim().is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }
    // (at, removed bytes, inserted text), in text order
    let remove = match how {
        Comments::Toggle => lines.iter().all(|(_, s)| comment_at(s).is_some()),
        Comments::Add => false,
        Comments::Remove => true,
    };
    let edits: Vec<(usize, usize, &str)> = if remove {
        let e: Vec<(usize, usize, &str)> = lines
            .iter()
            .filter_map(|(s, l)| comment_at(l).map(|(at, n)| (s + at, n, "")))
            .collect();
        if e.is_empty() {
            return None;
        }
        e
    } else {
        let indent = lines
            .iter()
            .map(|(_, s)| s.len() - s.trim_start_matches([' ', '\t']).len())
            .min()
            .unwrap_or(0);
        lines.iter().map(|(s, _)| (s + indent, 0, "// ")).collect()
    };
    let mut out = String::with_capacity(text.len() + edits.len() * 3);
    let mut from = 0;
    for (at, n, ins) in &edits {
        out.push_str(text.get(from..*at)?);
        out.push_str(ins);
        from = at + n;
    }
    out.push_str(text.get(from..)?);
    // `left`: a selection's start stays before a comment inserted where it is
    let shift = |p: usize, left: bool| -> usize {
        let mut q = p;
        for (at, n, ins) in &edits {
            if *n > 0 {
                if p >= at + n {
                    q = q.saturating_sub(*n);
                } else if p > *at {
                    q = q.saturating_sub(p - at);
                }
            } else if p > *at || (p == *at && !left) {
                q += ins.len();
            }
        }
        q.min(out.len())
    };
    let (s, e) = (shift(a, a < b), shift(b, false));
    let moved = if sel.start <= sel.end { s..e } else { e..s };
    Some((out, moved))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The matches of `needle` in `text` (see [`dax_text::find_all`]); with `whole`, only those not
/// inside a longer word (letters, digits, `_`) where the needle starts or ends with one.
pub fn find_matches(text: &str, needle: &str, case: bool, whole: bool) -> Vec<Range<usize>> {
    let all = dax_text::find_all(text, needle, case);
    if !whole {
        return all;
    }
    let starts_word = needle.chars().next().is_some_and(is_word);
    let ends_word = needle.chars().next_back().is_some_and(is_word);
    all.into_iter()
        .filter(|r| {
            let before = text.get(..r.start).and_then(|s| s.chars().next_back());
            let after = text.get(r.end..).and_then(|s| s.chars().next());
            !(starts_word && before.is_some_and(is_word)) && !(ends_word && after.is_some_and(is_word))
        })
        .collect()
}

/// `'Sales'[Amount]`.
pub fn column_ref(table: &str, column: &str) -> String {
    format!("{}{}", dax_text::quote_table(table), dax_text::bracket(column))
}

/// What a calculation item inserts: the filter that picks it, `'Time'[Name] = "YTD"` (the group's
/// first column, the one that lists the items), or the item's name as a text without a column.
pub fn calc_item_ref(table: &str, column: Option<&str>, item: &str) -> String {
    let text = format!("\"{}\"", item.replace('"', "\"\""));
    match column {
        Some(c) => format!("{} = {text}", column_ref(table, c)),
        None => text,
    }
}

// --- the lenses' own line --------------------------------------------------------------------

/// The space the lenses take above their line, in points.
pub const LENS_GAP: f32 = 20.0;

/// The white space of the line holding byte `at` that makes room for that line's lens: its
/// first run of spaces or tabs. A section taller than the others is centred in its line and the
/// others sit at its bottom, so a tall blank leaves the room above the line's text. `None` when
/// the line has no blank (the lens then sits at the line's right end).
pub fn lift_range(text: &str, at: usize) -> Option<Range<usize>> {
    let at = at.min(text.len());
    let start = text.get(..at)?.rfind('\n').map_or(0, |i| i + 1);
    let end = text.get(start..)?.find('\n').map_or(text.len(), |i| start + i);
    let line = text.get(start..end)?;
    let a = line.find([' ', '\t'])?;
    let n = line.get(a..)?.len() - line.get(a..)?.trim_start_matches([' ', '\t']).len();
    Some(start + a..start + a + n)
}

/// Gives the bytes `ranges` of `job`'s text sections of their own, `line_height` tall.
pub fn lift(job: &mut egui::text::LayoutJob, ranges: &[Range<usize>], line_height: f32) {
    use egui::epaint::text::{ByteIndex, LayoutSection};
    if ranges.is_empty() {
        return;
    }
    let old = std::mem::take(&mut job.sections);
    for sec in old {
        let (a, b) = (sec.byte_range.start.0, sec.byte_range.end.0);
        let mut cuts = vec![a, b];
        for r in ranges {
            for p in [r.start, r.end] {
                if p > a && p < b {
                    cuts.push(p);
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        for (k, w) in cuts.windows(2).enumerate() {
            let (s, e) = (w[0], w[1]);
            let mut format = sec.format.clone();
            if ranges.iter().any(|r| s >= r.start && e <= r.end) {
                format.line_height = Some(line_height);
            }
            job.sections.push(LayoutSection {
                leading_space: if k == 0 { sec.leading_space } else { 0.0 },
                wrap_indent: sec.wrap_indent,
                byte_range: ByteIndex(s)..ByteIndex(e),
                format,
            });
        }
    }
}

/// A Data pane field dragged into the editor: the reference it inserts where it is dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDrag(pub String);

// --- state -----------------------------------------------------------------------------------

/// The find and replace row.
#[derive(Debug, Clone, Default, PartialEq, Hash)]
pub struct Find {
    pub needle: String,
    pub replacement: String,
    /// Letter case must match.
    pub case: bool,
    /// Whole words only.
    pub whole: bool,
    /// The current match (an index into the matches).
    pub current: usize,
    /// The field that takes the keyboard on the next frame.
    focus: Option<Field>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    Find,
    Replace,
}

impl Find {
    pub fn matches(&self, text: &str) -> Vec<Range<usize>> {
        find_matches(text, &self.needle, self.case, self.whole)
    }
}

/// The Data pane's view state.
#[derive(Debug, Clone, Default)]
pub struct DataPane {
    pub hidden: bool,
    /// The tables unrolled.
    pub open: BTreeSet<String>,
    /// The hierarchies unrolled (table, hierarchy).
    pub open_hierarchies: BTreeSet<(String, String)>,
    pub search: String,
    /// The tab shown: Data (the tree above) or Model (the Model explorer's tree).
    pub tab: crate::model_explorer::Tab,
    /// The Model tab: the model's objects grouped by kind, as the Model view's Model tab.
    pub model: crate::model_explorer::Explorer,
}

/// The code editor a tool acts on: the DAX query view's or the TMDL view's. Both have the same
/// editing tools (comment, find and replace, cut, copy, paste); each keeps its own find row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pad {
    Dax,
    Tmdl,
}

/// The find field's id (tests).
pub fn find_id() -> Id {
    field_id(Pad::Dax, Field::Find)
}

/// The replace field's id (tests).
pub fn replace_id() -> Id {
    field_id(Pad::Dax, Field::Replace)
}

/// The find or replace field of `pad`'s find row.
pub fn field_id(pad: Pad, field: Field) -> Id {
    match (pad, field) {
        (Pad::Dax, Field::Find) => Id::unique("bicraft-dax-query-find"),
        (Pad::Dax, Field::Replace) => Id::unique("bicraft-dax-query-replace"),
        (Pad::Tmdl, Field::Find) => Id::unique("bicraft-tmdl-find"),
        (Pad::Tmdl, Field::Replace) => Id::unique("bicraft-tmdl-replace"),
    }
}

/// What the tools read and change in one editor: the tab shown and the view's tool state.
pub(crate) struct Parts<'a> {
    pub tab: u64,
    pub text: &'a mut String,
    pub find: &'a mut Option<Find>,
    pub sel: &'a mut Option<(u64, Range<usize>)>,
    pub reveal: &'a mut Option<usize>,
    pub focus: &'a mut bool,
    pub paste: &'a mut Option<(u64, crate::canvas::ClipSlot)>,
}

/// The tab shown in `pad` (a first one made on demand) with its view's tool state.
pub(crate) fn parts(app: &mut App, pad: Pad) -> Option<Parts<'_>> {
    let l = app.lang;
    match pad {
        Pad::Dax => {
            let v = &mut app.cmd.dax_query;
            v.ensure(l);
            let crate::dax_query::QueryView {
                tabs,
                active,
                find,
                sel,
                reveal,
                focus,
                paste,
                ..
            } = v;
            let tab = tabs.get_mut(*active)?;
            Some(Parts {
                tab: tab.id,
                text: &mut tab.text,
                find,
                sel,
                reveal,
                focus,
                paste,
            })
        }
        Pad::Tmdl => {
            let v = &mut app.cmd.tmdl;
            v.ensure(l);
            let crate::tmdl_view::TmdlView {
                tabs,
                active,
                find,
                sel,
                reveal,
                focus,
                paste,
                ..
            } = v;
            let tab = tabs.get_mut(*active)?;
            Some(Parts {
                tab: tab.id,
                text: &mut tab.text,
                find,
                sel,
                reveal,
                focus,
                paste,
            })
        }
    }
}

// --- actions ---------------------------------------------------------------------------------

/// The editor's selection in tab `tab_id` (bytes of `text`), as the view last saw it
/// ([`crate::dax_query::QueryView::sel`]); the end of the text when there is none. egui drops a
/// text field's selection when it loses the keyboard, so a button or a Data pane row reads this.
fn selection(saved: Option<&(u64, Range<usize>)>, tab_id: u64, text: &str) -> Range<usize> {
    saved
        .filter(|(id, _)| *id == tab_id)
        .map_or(text.len()..text.len(), |(_, r)| {
            dax_text::byte_of_char(text, r.start)..dax_text::byte_of_char(text, r.end)
        })
}

/// `r` (bytes of `text`) in characters.
fn chars(text: &str, r: &Range<usize>) -> Range<usize> {
    dax_text::char_of_byte(text, r.start)..dax_text::char_of_byte(text, r.end)
}

/// Gives the editor `r` (characters) as its selection.
pub fn select(ctx: &egui::Context, id: Id, r: Range<usize>) {
    let mut st = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    st.cursor.set_char_range(Some(CCursorRange::two(
        CCursor::new(r.start),
        CCursor::new(r.end),
    )));
    st.store(ctx, id);
}

/// Comment (Ctrl+/ toggles), Comment and Uncomment: the shown tab's selected lines.
pub fn comment(app: &mut App, pad: Pad, how: Comments) {
    let l = app.lang;
    let Some(p) = parts(app, pad) else { return };
    let sel = selection(p.sel.as_ref(), p.tab, p.text);
    let Some((text, moved)) = comment_lines(p.text, sel, how) else {
        app.status = match how {
            Comments::Remove => l.t(
                "The selected lines have no comment to remove.",
                "Les lignes sélectionnées n'ont pas de commentaire à retirer.",
            ),
            _ => l.t(
                "Put the cursor on the lines to comment first.",
                "Placez d'abord le curseur sur les lignes à commenter.",
            ),
        }
        .to_string();
        return;
    };
    let r = chars(&text, &moved);
    *p.text = text;
    *p.sel = Some((p.tab, r));
    *p.focus = true;
}

/// Inserts `text` at `pad`'s cursor (over its selection), the cursor after it.
pub fn insert_at(app: &mut App, pad: Pad, text: &str) {
    let Some(p) = parts(app, pad) else { return };
    let sel = selection(p.sel.as_ref(), p.tab, p.text);
    let (a, b) = (sel.start.min(sel.end), sel.start.max(sel.end));
    if !(p.text.is_char_boundary(a) && p.text.is_char_boundary(b)) {
        return;
    }
    p.text.replace_range(a..b, text);
    let c = dax_text::char_of_byte(p.text, a + text.len());
    *p.sel = Some((p.tab, c..c));
    *p.focus = true;
}

/// Inserts `text` at the DAX editor's cursor (over its selection), the cursor after it.
pub fn insert(app: &mut App, text: &str) {
    insert_at(app, Pad::Dax, text);
}

/// Copy (`cut`: Cut): the selected text to the clipboard, and with `cut` out of the text.
pub fn copy(app: &mut App, pad: Pad, ctx: &egui::Context, cut: bool) {
    let l = app.lang;
    let Some(p) = parts(app, pad) else { return };
    let sel = selection(p.sel.as_ref(), p.tab, p.text);
    let (a, b) = (sel.start.min(sel.end), sel.start.max(sel.end));
    let Some(picked) = p.text.get(a..b).filter(|s| !s.is_empty()).map(str::to_string) else {
        app.status = l
            .t("Select some text first.", "Sélectionnez d'abord du texte.")
            .to_string();
        return;
    };
    ctx.copy_text(picked);
    if cut {
        p.text.replace_range(a..b, "");
        let c = dax_text::char_of_byte(p.text, a);
        *p.sel = Some((p.tab, c..c));
    }
    *p.focus = true;
}

/// Paste: the system clipboard's text where the shell reads it (the desktop now, the browser
/// when it answers; [`poll_paste`] inserts it at the cursor), else a word that Ctrl+V pastes.
pub fn paste(app: &mut App, pad: Pad) {
    let l = app.lang;
    let slot: crate::canvas::ClipSlot = std::rc::Rc::new(std::cell::RefCell::new(None));
    match &app.shell.read_clipboard {
        Some(read) => read(slot.clone()),
        None => {
            app.status = crate::chord_label::label(
                l.t(
                    "This window cannot read the clipboard: paste with Ctrl+V in the editor.",
                    "Cette fenêtre ne peut pas lire le presse-papiers : collez avec Ctrl+V dans l'éditeur.",
                ),
                app.os,
            );
            return;
        }
    }
    if let Some(p) = parts(app, pad) {
        *p.paste = Some((p.tab, slot));
    }
    poll_paste(app, pad);
}

/// Inserts a finished clipboard read of Paste at the cursor of the tab it was asked in.
pub fn poll_paste(app: &mut App, pad: Pad) {
    let l = app.lang;
    let Some(p) = parts(app, pad) else { return };
    let Some((tab, slot)) = p.paste.as_ref() else {
        return;
    };
    let got = slot.borrow_mut().take();
    let Some(r) = got else { return };
    let same = *tab == p.tab;
    *p.paste = None;
    match r {
        Ok(text) if same && !text.is_empty() && text.len() <= MAX_PASTE => insert_at(app, pad, &text),
        Ok(text) if text.len() > MAX_PASTE => {
            app.status = l
                .t(
                    "The clipboard's text is too long to paste here.",
                    "Le texte du presse-papiers est trop long pour être collé ici.",
                )
                .to_string();
        }
        Ok(_) => {}
        Err(e) => {
            app.status = crate::tr!(l, "Paste: {error}", "Coller : {error}", error = e);
        }
    }
}

/// A quick query: `text` in a new tab, run.
pub fn quick(app: &mut App, text: String) {
    let l = app.lang;
    if !app.cmd.dax_query.add(l, text) {
        app.status = l
            .t(
                "Close a query tab first: a document keeps at most 64.",
                "Fermez d'abord un onglet de requête : un document en garde 64 au plus.",
            )
            .to_string();
        return;
    }
    if crate::ribbon::state(app, crate::dax_query::RUN).is_ok() {
        crate::dax_query::run(app);
    }
}

/// A Define quick query: `dax.define_query` writes it from the model, and its answer goes to a
/// new tab, run ([`quick`]).
pub fn define(app: &mut App, params: Value) {
    query_command(app, crate::dax_query::DEFINE, params);
}

/// A quick query of the Data pane's menus (G190): command `id` (`daxq.quick_query`,
/// `daxq.column_statistics`, `dax.define_query`) writes it from the model, and its answer goes to
/// a new tab, run ([`quick`]).
pub fn query_command(app: &mut App, id: &'static str, params: Value) {
    if let Err(why) = crate::ribbon::state(app, id) {
        app.status = why;
        return;
    }
    app.run(
        crate::actions::Call { id, params },
        crate::app::Then::DaxQuery(crate::dax_query::Step::Define),
    );
}

/// The command of the Data pane's quick queries (G190).
pub const QUICK: &str = "daxq.quick_query";
/// The command of a column's Column statistics (G190).
pub const STATISTICS: &str = "daxq.column_statistics";

/// The Data pane's quick query of `kind` ([`QUICK`]) on `params`.
fn quick_act(kind: &str, mut params: Value) -> Act {
    if let Some(o) = params.as_object_mut() {
        o.insert("kind".into(), Value::from(kind));
    }
    Act::Command(QUICK, params)
}

/// A column's menu: Show distinct values and Column statistics.
fn column_menu(l: Lang, table: &str, column: &str) -> Vec<(&'static str, Act)> {
    let p = serde_json::json!({"table": table, "column": column});
    vec![
        (
            l.t("Show distinct values", "Afficher les valeurs distinctes"),
            quick_act("distinct_values", p.clone()),
        ),
        (
            l.t("Column statistics", "Statistiques de colonne"),
            Act::Command(STATISTICS, p),
        ),
    ]
}

/// Opens `pad`'s find row (`replace`: its replace field takes the keyboard), the selected text
/// (one line of it) to find.
pub fn open_find(app: &mut App, pad: Pad, replace: bool) {
    let Some(p) = parts(app, pad) else { return };
    let r = selection(p.sel.as_ref(), p.tab, p.text);
    let picked = p
        .text
        .get(r.start.min(r.end)..r.start.max(r.end))
        .filter(|s| !s.is_empty() && !s.contains('\n'))
        .map(str::to_string);
    let f = p.find.get_or_insert_with(Find::default);
    if let Some(s) = picked {
        f.needle = s;
        f.current = 0;
    }
    f.focus = Some(if replace { Field::Replace } else { Field::Find });
}

/// Moves to the next (or previous) match: it becomes the editor's selection, scrolled into view.
fn step(app: &mut App, pad: Pad, forward: bool) {
    let Some(p) = parts(app, pad) else { return };
    let Some(f) = p.find.as_mut() else { return };
    let found = f.matches(p.text);
    let n = found.len();
    if n == 0 {
        return;
    }
    f.current = if forward {
        (f.current + 1) % n
    } else {
        (f.current + n - 1) % n
    };
    if let Some(r) = found.get(f.current) {
        let r = chars(p.text, r);
        *p.reveal = Some(r.start);
        *p.sel = Some((p.tab, r));
    }
}

/// Replaces the current match (`all`: every match), as typing would.
fn replace(app: &mut App, pad: Pad, all: bool) {
    let l = app.lang;
    let Some(p) = parts(app, pad) else { return };
    let Some(f) = p.find.as_mut() else { return };
    let text = p.text;
    let found = f.matches(text);
    let picked: Vec<Range<usize>> = if all {
        found
    } else {
        found.get(f.current).cloned().into_iter().collect()
    };
    if picked.is_empty() {
        return;
    }
    for r in picked.iter().rev() {
        if r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end) {
            text.replace_range(r.clone(), &f.replacement);
        }
    }
    let n = f.matches(text).len();
    f.current = if n == 0 { 0 } else { f.current.min(n - 1) };
    let k = picked.len();
    app.status = crate::trn!(
        l,
        k,
        ["{n} match replaced.", "{n} matches replaced."],
        ["{n} correspondance remplacée.", "{n} correspondances remplacées."]
    );
}

/// The marks of the find row's matches in `text`, the current one stronger.
pub(crate) fn marks(find: Option<&Find>, text: &str, t: &Tokens) -> Vec<crate::formula::Mark> {
    let Some(f) = find.filter(|f| !f.needle.is_empty()) else {
        return Vec::new();
    };
    f.matches(text)
        .into_iter()
        .enumerate()
        .map(|(i, range)| {
            let current = i == f.current;
            crate::formula::Mark {
                range,
                background: if current { t.text_selection } else { t.accent_soft },
                line: if current { t.text } else { t.text_dim },
            }
        })
        .collect()
}

// --- drawing ---------------------------------------------------------------------------------

/// The editing buttons both editors' tool bars share: Cut, Copy and Paste (icons), Comment,
/// Uncomment, Find and replace, and the command palette (an icon). Each acts at once on the
/// tab's text, pure view state as typing is.
pub fn edit_buttons(app: &mut App, ui: &mut Ui, pad: Pad) {
    let l = app.lang;
    let ctx = ui.ctx().clone();
    let open = match pad {
        Pad::Dax => app.cmd.dax_query.find.is_some(),
        Pad::Tmdl => app.cmd.tmdl.find.is_some(),
    };
    // the tips name their keys in the platform's names
    let os = ctx.os();
    let icon = |ui: &mut Ui, icon: Icon, tip: &str, on: bool| {
        widgets::icon_toggle(ui, icon, &crate::chord_label::label(tip, os), true, on).clicked()
    };
    let labelled = |ui: &mut Ui, icon: Icon, label: &str, tip: &str, on: bool| {
        widgets::small_button(ui, icon, label, true, on)
            .on_hover_text(crate::chord_label::label(tip, os))
            .clicked()
    };
    if icon(
        ui,
        Icon::Cut,
        l.t(
            "Cut the selected text (Ctrl+X)",
            "Couper le texte sélectionné (Ctrl+X)",
        ),
        false,
    ) {
        copy(app, pad, &ctx, true);
    }
    if icon(
        ui,
        Icon::Copy,
        l.t(
            "Copy the selected text (Ctrl+C)",
            "Copier le texte sélectionné (Ctrl+C)",
        ),
        false,
    ) {
        copy(app, pad, &ctx, false);
    }
    if icon(
        ui,
        Icon::Paste,
        l.t(
            "Paste the clipboard's text at the cursor (Ctrl+V)",
            "Coller le texte du presse-papiers au curseur (Ctrl+V)",
        ),
        false,
    ) {
        paste(app, pad);
    }
    if labelled(
        ui,
        Icon::Edit,
        l.t("Comment", "Commenter"),
        l.t(
            "Comment out the selected lines (Ctrl+/ comments or uncomments them)",
            "Mettre en commentaire les lignes sélectionnées (Ctrl+/ les commente ou les décommente)",
        ),
        false,
    ) {
        comment(app, pad, Comments::Add);
    }
    if labelled(
        ui,
        Icon::Undo,
        l.t("Uncomment", "Décommenter"),
        l.t(
            "Remove the line comments of the selected lines",
            "Retirer les commentaires de ligne des lignes sélectionnées",
        ),
        false,
    ) {
        comment(app, pad, Comments::Remove);
    }
    if labelled(
        ui,
        Icon::Search,
        l.t("Find and replace", "Rechercher et remplacer"),
        l.t(
            "Find and replace in the text (Ctrl+F, Ctrl+H)",
            "Rechercher et remplacer dans le texte (Ctrl+F, Ctrl+H)",
        ),
        open,
    ) {
        if open {
            close_find(app, pad);
        } else {
            open_find(app, pad, false);
        }
    }
    if icon(
        ui,
        Icon::List,
        l.t(
            "Command palette: every command, searched by name (Ctrl+Shift+P)",
            "Palette de commandes : toutes les commandes, recherchées par leur nom (Ctrl+Maj+P)",
        ),
        app.palette.is_some(),
    ) {
        crate::palette::toggle(app);
    }
}

/// Closes `pad`'s find row and gives the keyboard back to its editor.
fn close_find(app: &mut App, pad: Pad) {
    if let Some(p) = parts(app, pad) {
        *p.find = None;
        *p.focus = true;
    }
}

/// The find and replace row: Find, the count, previous and next, Match case, Whole word, Replace
/// with, Replace, Replace all, Close. Enter finds the next match, Shift+Enter the previous, Esc
/// closes the row and gives the keyboard back to the editor.
pub fn find_row(app: &mut App, ui: &mut Ui, pad: Pad) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let ctx = ui.ctx().clone();
    let (find_id, replace_id) = (field_id(pad, Field::Find), field_id(pad, Field::Replace));
    let in_find = ctx.memory(|m| m.has_focus(find_id) || m.has_focus(replace_id));
    let (mut close, mut next, mut prev, mut one, mut all) = (false, false, false, false, false);
    if in_find {
        close |= take_key(ui, Key::Escape, |_| true);
        prev |= take_key(ui, Key::Enter, |m| m.shift);
        next |= take_key(ui, Key::Enter, |m| m.is_none());
    }
    let Some(p) = parts(app, pad) else { return };
    let text = p.text.clone();
    let Some(f) = p.find.as_mut() else { return };
    let n = f.matches(&text).len();
    if f.current >= n {
        f.current = 0;
    }
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let label = ui.label(RichText::new(l.t("Find", "Rechercher")).size(12.0).color(t.text));
        let r = ui
            .add(
                crate::text_box::TextEdit::singleline(&mut f.needle)
                    .id(find_id)
                    .desired_width(150.0)
                    .font(crate::formula::mono())
                    .code(crate::bidi_code::Code::Dax),
            )
            .labelled_by(label.id);
        crate::formula::keep_escape(&ctx, &r);
        if f.focus == Some(Field::Find) {
            r.request_focus();
            f.focus = None;
        }
        if r.changed() {
            f.current = 0;
        }
        let count = if f.needle.is_empty() {
            String::new()
        } else if n == 0 {
            l.t("No match", "Aucune correspondance").to_string()
        } else {
            crate::tr!(
                l,
                "{current} of {n}",
                "{current} sur {n}",
                current = f.current + 1,
                n
            )
        };
        ui.label(RichText::new(count).size(12.0).color(t.text_dim));
        prev |= widgets::icon_toggle(
            ui,
            Icon::ChevronUp,
            l.t(
                "Previous match (Shift+Enter)",
                "Correspondance précédente (Maj+Entrée)",
            ),
            n > 0,
            false,
        )
        .why(n > 0, l.t("Nothing matches.", "Aucune correspondance."))
        .clicked();
        next |= widgets::icon_toggle(
            ui,
            Icon::ChevronDown,
            l.t("Next match (Enter)", "Correspondance suivante (Entrée)"),
            n > 0,
            false,
        )
        .why(n > 0, l.t("Nothing matches.", "Aucune correspondance."))
        .clicked();
        ui.checkbox(&mut f.case, l.t("Match case", "Respecter la casse"));
        ui.checkbox(&mut f.whole, l.t("Whole word", "Mot entier"));
        ui.add_space(6.0);
        let label = ui.label(
            RichText::new(l.t("Replace with", "Remplacer par"))
                .size(12.0)
                .color(t.text),
        );
        let r = ui
            .add(
                crate::text_box::TextEdit::singleline(&mut f.replacement)
                    .id(replace_id)
                    .desired_width(130.0)
                    .font(crate::formula::mono())
                    .code(crate::bidi_code::Code::Dax),
            )
            .labelled_by(label.id);
        crate::formula::keep_escape(&ctx, &r);
        if f.focus == Some(Field::Replace) {
            r.request_focus();
            f.focus = None;
        }
        one = ui
            .add_enabled(n > 0, egui::Button::new(l.t("Replace", "Remplacer")))
            .why(n > 0, l.t("Nothing matches.", "Aucune correspondance."))
            .clicked();
        all = ui
            .add_enabled(n > 0, egui::Button::new(l.t("Replace all", "Tout remplacer")))
            .why(n > 0, l.t("Nothing matches.", "Aucune correspondance."))
            .clicked();
        close |= widgets::icon_toggle(
            ui,
            Icon::Close,
            l.t("Close find (Esc)", "Fermer la recherche (Échap)"),
            true,
            false,
        )
        .clicked();
    });
    if prev || next {
        step(app, pad, next && !prev);
    }
    if one || all {
        replace(app, pad, all);
    }
    if close {
        close_find(app, pad);
    }
}

/// What a Data pane gesture asks for (done after drawing).
#[derive(Clone)]
enum Act {
    Toggle(String),
    ToggleHierarchy(String, String),
    Insert(String),
    /// A quick query written by an engine command ([`query_command`]).
    Command(&'static str, Value),
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn hidden(v: &Value) -> bool {
    v.get("hidden").and_then(Value::as_bool) == Some(true)
}

fn named<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v.get(k)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|x| !s(x, "name").is_empty())
}

/// A field row of the Data pane.
struct FieldRow<'a> {
    depth: usize,
    icon: Icon,
    name: &'a str,
    dim: bool,
    /// What a click (Enter) inserts at the editor's cursor, and a drag where it is dropped.
    reference: String,
    /// The menu's quick queries, before Insert into the query.
    menu: Vec<(&'static str, Act)>,
}

fn field_row(ui: &mut Ui, l: Lang, f: FieldRow<'_>, acts: &mut Vec<Act>) {
    let r = crate::model_explorer::row(ui, l, f.depth, f.icon, f.name, None, false, f.dim, true);
    r.dnd_set_drag_payload(FieldDrag(f.reference.clone()));
    let tip = l.t(
        "Click to insert, or drag into the query",
        "Cliquer pour insérer, ou glisser dans la requête",
    );
    let r = r.on_hover_text(format!("{tip}: {}", f.reference));
    if r.clicked() {
        acts.push(Act::Insert(f.reference.clone()));
    }
    crate::keyboard::context_menu(&r, |ui| {
        for (text, act) in &f.menu {
            if ui.button(*text).clicked() {
                acts.push(act.clone());
                ui.close();
            }
        }
        if ui
            .button(l.t("Insert into the query", "Insérer dans la requête"))
            .clicked()
        {
            acts.push(Act::Insert(f.reference.clone()));
            ui.close();
        }
    });
}

/// The Data pane: its title, a search box and the model's tables with their columns, measures,
/// hierarchies (their levels) and calculation items.
pub fn data_pane(app: &mut App, ui: &mut Ui, snap: Option<&Value>) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let mut acts = Vec::new();
    {
        use crate::model_explorer::Tab;
        let pane = &mut app.cmd.dax_query.data;
        ui.horizontal(|ui| {
            for (tab, text) in [
                (Tab::Data, l.t("Data", "Données")),
                (Tab::Model, l.t("Model", "Modèle")),
            ] {
                if widgets::tab(ui, text, pane.tab == tab, false).clicked() {
                    pane.tab = tab;
                }
            }
        });
        ui.add_space(4.0);
        if pane.tab == Tab::Model {
            model_tab(app, ui, snap);
            return;
        }
    }
    let pane = &mut app.cmd.dax_query.data;
    let name = l.t("Search the fields", "Rechercher dans les champs");
    ui.add(
        crate::text_box::TextEdit::singleline(&mut pane.search)
            .char_limit(MAX_SEARCH)
            .hint_text(l.t("Search", "Rechercher"))
            .desired_width(ui.available_width()),
    )
    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
    ui.add_space(4.0);
    let needle = bicraft_env::letters::searched(pane.search.trim());
    let hit = |n: &str| needle.is_empty() || bicraft_env::letters::searched(n).contains(&needle);
    let tables: Vec<&Value> = snap
        .and_then(|s| s.get("model"))
        .map(|m| named(m, "tables").collect())
        .unwrap_or_default();
    if tables.is_empty() {
        ui.label(
            RichText::new(l.t("The model has no table.", "Le modèle n'a aucune table.")).color(t.text_dim),
        );
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("bicraft-dax-query-data")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut rows = 0usize;
            for tbl in tables {
                let table = s(tbl, "name");
                let hierarchies: Vec<&Value> = named(tbl, "hierarchy_levels").collect();
                let items: Vec<&str> = tbl
                    .get("calculation_items")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let fields: Vec<(&Value, bool)> = named(tbl, "columns")
                    .map(|c| (c, false))
                    .chain(named(tbl, "measures").map(|m| (m, true)))
                    .collect();
                let all = hit(table);
                let any = fields.iter().any(|(x, _)| hit(s(x, "name")))
                    || hierarchies
                        .iter()
                        .any(|h| hit(s(h, "name")) || named(h, "levels").any(|lv| hit(s(lv, "name"))))
                    || items.iter().any(|i| hit(i));
                if !all && !any {
                    continue;
                }
                rows += 1;
                if rows > MAX_ROWS {
                    break;
                }
                let open = pane.open.contains(table) || !needle.is_empty();
                let icon = if items.is_empty() {
                    Icon::Table
                } else {
                    Icon::Calculator
                };
                let r =
                    crate::model_explorer::row(ui, l, 0, icon, table, Some(open), false, hidden(tbl), false);
                if r.clicked() || crate::keyboard::tree_toggle(ui, &r, open) {
                    acts.push(Act::Toggle(table.to_string()));
                }
                let quoted = dax_text::quote_table(table);
                let has_measures = named(tbl, "measures").next().is_some();
                crate::keyboard::context_menu(&r, |ui| {
                    if ui
                        .button(l.t("Evaluate top 100 rows", "Évaluer les 100 premières lignes"))
                        .clicked()
                    {
                        acts.push(quick_act("top_rows", serde_json::json!({"table": table})));
                        ui.close();
                    }
                    if has_measures
                        && ui
                            .button(l.t("Define all measures", "Définir toutes les mesures"))
                            .clicked()
                    {
                        acts.push(quick_act("define_measures", serde_json::json!({"table": table})));
                        ui.close();
                    }
                    if ui
                        .button(l.t("Insert into the query", "Insérer dans la requête"))
                        .clicked()
                    {
                        acts.push(Act::Insert(quoted.clone()));
                        ui.close();
                    }
                });
                if !open {
                    continue;
                }
                for (x, measure) in &fields {
                    let field = s(x, "name");
                    if !all && !hit(field) {
                        continue;
                    }
                    rows += 1;
                    if rows > MAX_ROWS {
                        break;
                    }
                    let f = if *measure {
                        FieldRow {
                            depth: 1,
                            icon: Icon::Measure,
                            name: field,
                            dim: hidden(x),
                            reference: dax_text::bracket(field),
                            menu: vec![
                                (
                                    l.t("Evaluate measure", "Évaluer la mesure"),
                                    quick_act("evaluate_measure", serde_json::json!({"measure": field})),
                                ),
                                (
                                    l.t("Define with references", "Définir avec les références"),
                                    quick_act(
                                        "define_with_references",
                                        serde_json::json!({"measure": field}),
                                    ),
                                ),
                            ],
                        }
                    } else {
                        FieldRow {
                            depth: 1,
                            icon: Icon::Column,
                            name: field,
                            dim: hidden(x),
                            reference: column_ref(table, field),
                            menu: column_menu(l, table, field),
                        }
                    };
                    field_row(ui, l, f, &mut acts);
                }
                // hierarchies, unrolled to their levels (each level is a column reference)
                for h in hierarchies {
                    let hname = s(h, "name");
                    let levels: Vec<&Value> = named(h, "levels").collect();
                    let whole = all || hit(hname);
                    if !whole && !levels.iter().any(|lv| hit(s(lv, "name"))) {
                        continue;
                    }
                    rows += 1;
                    if rows > MAX_ROWS {
                        break;
                    }
                    let key = (table.to_string(), hname.to_string());
                    let hopen = pane.open_hierarchies.contains(&key) || !needle.is_empty();
                    let r = crate::model_explorer::row(
                        ui,
                        l,
                        1,
                        Icon::Hierarchy,
                        hname,
                        Some(hopen),
                        false,
                        hidden(h),
                        false,
                    );
                    if r.clicked() || crate::keyboard::tree_toggle(ui, &r, hopen) {
                        acts.push(Act::ToggleHierarchy(key.0, key.1));
                    }
                    if !hopen {
                        continue;
                    }
                    for lv in levels {
                        let level = s(lv, "name");
                        if !whole && !hit(level) {
                            continue;
                        }
                        rows += 1;
                        if rows > MAX_ROWS {
                            break;
                        }
                        let column = lv.get("column").and_then(Value::as_str).unwrap_or(level);
                        let f = FieldRow {
                            depth: 2,
                            icon: Icon::Column,
                            name: level,
                            dim: hidden(h),
                            reference: column_ref(table, column),
                            menu: column_menu(l, table, column),
                        };
                        field_row(ui, l, f, &mut acts);
                    }
                }
                // a calculation group's items: each inserts the filter that picks it
                let column = named(tbl, "columns").find(|c| !hidden(c)).map(|c| s(c, "name"));
                for item in items {
                    if !all && !hit(item) {
                        continue;
                    }
                    rows += 1;
                    if rows > MAX_ROWS {
                        break;
                    }
                    let f = FieldRow {
                        depth: 1,
                        icon: Icon::Calculator,
                        name: item,
                        dim: false,
                        reference: calc_item_ref(table, column, item),
                        menu: Vec::new(),
                    };
                    field_row(ui, l, f, &mut acts);
                }
            }
        });
    for a in acts {
        match a {
            Act::Toggle(table) => {
                let open = &mut app.cmd.dax_query.data.open;
                if !open.remove(&table) {
                    open.insert(table);
                }
            }
            Act::ToggleHierarchy(table, h) => {
                let open = &mut app.cmd.dax_query.data.open_hierarchies;
                let key = (table, h);
                if !open.remove(&key) {
                    open.insert(key);
                }
            }
            Act::Insert(text) => insert(app, &text),
            Act::Command(id, p) => query_command(app, id, p),
        }
    }
}

/// The Data pane's Model tab: the Model explorer's tree over the snapshot's model. A measure, a
/// column or a calculation item inserts its reference at the editor's cursor; a menu item runs
/// its engine command through the app, as in the Model view.
fn model_tab(app: &mut App, ui: &mut Ui, snap: Option<&Value>) {
    use crate::model_view::{Item, Sel};
    let l = app.lang;
    let Some(model) = snap.and_then(|s| s.get("model")) else {
        let t = Tokens::of(app.prefs.theme);
        ui.label(RichText::new(l.t("Nothing open", "Rien d'ouvert")).color(t.text_dim));
        return;
    };
    let states = crate::menus::model_states(app);
    let editable = crate::ribbon::state(app, "diagram.move").is_ok();
    let cx = crate::model_explorer::Cx {
        model,
        sel: None,
        picked: &[],
        states: &states,
        editable,
        l,
        layout: None,
    };
    let mut out = crate::model_explorer::Out::default();
    let explorer = &mut app.cmd.dax_query.data.model;
    explorer.tab = crate::model_explorer::Tab::Model;
    explorer.tree_ui(ui, &cx, &mut out);
    let reference = match out.sel {
        Some(Some(Sel::Measure { name, .. })) => Some(dax_text::bracket(&name)),
        Some(Some(Sel::Column { table, name })) => Some(column_ref(&table, &name)),
        Some(Some(Sel::Item(Item::CalcItem { group, name }))) => {
            let column = named(model, "tables")
                .find(|t| s(t, "name") == group)
                .and_then(|t| named(t, "columns").find(|c| !hidden(c)))
                .map(|c| s(c, "name"));
            Some(calc_item_ref(&group, column, &name))
        }
        _ => None,
    };
    if let Some(text) = reference {
        insert(app, &text);
    }
    app.explorer_run(out.run);
    app.explorer_form(out.form, out.picked);
    if let Some(x) = out.extra {
        crate::object_menus::run_extra(app, x);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comment_takes_the_lines_the_selection_touches_and_keeps_it_on_them() {
        let text = "DEFINE\n\tMEASURE T[M] = 1\n\n\t\tVAR x = 2\nEVALUATE T";
        // from inside line 2 to the start of line 5: lines 2 to 4, the blank one left alone
        let a = text.find("MEAS").unwrap() + 2;
        let b = text.find("EVALUATE").unwrap();
        let (out, sel) = toggle_comment(text, a..b).unwrap();
        assert_eq!(
            out,
            "DEFINE\n\t// MEASURE T[M] = 1\n\n\t// \tVAR x = 2\nEVALUATE T"
        );
        assert_eq!(out.get(sel.clone()).map(|s| s.starts_with("ASURE")), Some(true));
        assert_eq!(sel.end, out.find("EVALUATE").unwrap());
        // and back, `--` comments too
        let (back, _) = toggle_comment(&out, sel).unwrap();
        assert_eq!(back, text);
        let (out, _) = toggle_comment("--x\n  //  y", 0..6).unwrap();
        assert_eq!(out, "x\n   y");
        // one line commented and one not: both get a comment
        let (out, _) = toggle_comment("// a\nb", 0..6).unwrap();
        assert_eq!(out, "// // a\n// b");
        assert!(toggle_comment("a\n\n  \nb", 2..4).is_none());
    }

    #[test]
    fn whole_word_keeps_matches_outside_longer_names() {
        let t = "Sales[Amount] AmountX _Amount amount [Amount]";
        assert_eq!(find_matches(t, "amount", false, false).len(), 5);
        let whole: Vec<&str> = find_matches(t, "amount", false, true)
            .into_iter()
            .filter_map(|r| t.get(r))
            .collect();
        assert_eq!(whole, ["Amount", "amount", "Amount"]);
        // a needle with brackets: its bracket edges need no word boundary
        assert_eq!(find_matches(t, "[Amount]", true, true).len(), 2);
        assert_eq!(find_matches("é1 1", "1", true, true).len(), 1);
    }

    #[test]
    fn a_lifted_line_keeps_its_text_and_drops_below_the_room_for_its_lens() {
        let text = "DEFINE\n    MEASURE T[M] = 1\nEVALUATE ROW(\"m\", [M])";
        let at = text.find("MEASURE").unwrap();
        // the line's first blank: its indent; a line without one is not lifted
        assert_eq!(lift_range(text, at), Some(7..11));
        assert_eq!(lift_range("DEFINE\nMEASURE\nX", 7), None);
        let ctx = egui::Context::default();
        let mut tops = Vec::new();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let t = Tokens::get(ui.ctx());
            let row = ui.fonts_mut(|f| f.row_height(&crate::formula::mono()));
            for lifted in [false, true] {
                let mut job = crate::formula::job_marked(text, &t, None, f32::INFINITY, &[]);
                if lifted {
                    let indent = lift_range(text, at).unwrap();
                    lift(&mut job, std::slice::from_ref(&indent), row + LENS_GAP);
                }
                assert_eq!(job.text, text);
                let g = ui.fonts_mut(|f| f.layout_job(job));
                assert_eq!(g.rows.len(), 3);
                // where MEASURE's first letter is drawn, and the last line
                let m = g.rows[1].glyphs.iter().find(|x| x.chr == 'M').map(|x| x.pos.y);
                tops.push((m.unwrap(), g.rows[2].min_y(), row));
            }
        });
        out.textures_delta.clear();
        let [(m0, last0, row), (m1, last1, _)] = tops[..] else {
            panic!("{tops:?}")
        };
        // the text sits at the bottom of the taller line: the room is above it
        assert!(m1 - m0 > LENS_GAP - 1.0, "{m0} {m1} (row {row})");
        assert!(last1 - last0 > LENS_GAP - 1.0, "{last0} {last1}");
    }
}
