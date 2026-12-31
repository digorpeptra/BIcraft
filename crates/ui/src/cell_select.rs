//! A selection of cells on a table or matrix of the canvas (G190, docs/dev/interface.md "Right-click menus"): a
//! click on a cell selects it, Ctrl+click adds or removes one, Shift+click selects
//! the cells between the first one and it; from the keyboard, with a cell of the visual focused
//! (`crate::point_keys`), Shift and the arrows extend the selection from it. The selected cells
//! are outlined in the theme's `selection` token and named as selected cells in the
//! accessibility tree; Copy selection on the right-click menu and Ctrl+C put them on the
//! clipboard as tab-separated text, under their columns' headers when the selection covers
//! whole columns. The cells are the renderer's (`Hit::cell`); the selection is view state of
//! the app, never in the file, and it clears when the visual's data changes. A click keeps
//! doing what it did (the row's or the value's `view.interact` selection); Shift+click only
//! extends the cells. Ctrl+C copies the cells while they are selected (the visual otherwise).
//! The texts come from every row the renderer built from the data it drew (`Hit::cell`'s
//! drawing and `PageImage::grids`), and a copy over rows not among them (a Shift range over
//! rows scrolled past) reads those rows first (`visual.rows`, drawn off screen), so no
//! selected cell is left out.
//! Role: copy table (ui)

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};

use egui::accesskit::Role;
use egui::{
    Id, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use serde_json::Value;

use crate::App;
use bicraft_render::hits::{GridCell, Hit};

/// Most cells a selection holds (a range past it keeps its first ones).
const MAX_CELLS: usize = 20_000;
/// Most cell texts kept for a selection (the cells seen while it lasts).
const MAX_TEXTS: usize = 50_000;

/// The cells selected on one visual.
#[derive(Debug, Default, Clone)]
pub struct CellSel {
    pub visual: String,
    /// (row in the whole grid, grid column), in reading order.
    pub cells: BTreeSet<(usize, usize)>,
    /// Cells asked for past [`MAX_CELLS`], which it does not hold: of the last Shift range, and those
    /// added since.
    past: usize,
    /// Where a Shift range starts.
    anchor: Option<(usize, usize)>,
    /// Where the keyboard's Shift+arrows got to.
    cursor: Option<(usize, usize)>,
    /// The texts of the visual's cells drawn while the selection lasts, and the headers of
    /// their columns: rows scrolled out stay copyable once seen.
    texts: BTreeMap<(usize, usize), String>,
    heads: BTreeMap<usize, String>,
    /// The grid's body rows.
    rows: usize,
    /// The snapshot (`Loaded::seq`) and the visual's data it was made on.
    seq: u64,
    data: u64,
    /// The hit map last read for texts (its address) and the cells it was read for, so each
    /// drawing is read once per selection.
    read: (usize, u64),
    /// A copy waiting for rows not drawn ([`answer`]): the windows asked so far.
    fetching: Option<usize>,
}

impl CellSel {
    /// Adds the cell `at`, or takes it out.
    fn toggle(&mut self, at: (usize, usize)) {
        if self.cells.remove(&at) {
            return;
        }
        if self.cells.len() < MAX_CELLS {
            self.cells.insert(at);
        } else {
            self.past = self.past.saturating_add(1);
        }
    }
}

/// Most windows of rows a copy reads ([`answer`]): past them, the cells left are left out.
const MAX_FETCHES: usize = 25;

/// What an answer of `visual.rows` is for, when a copy reads rows not drawn ([`answer`]): the
/// visual, the first row asked and the visual's data it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetch {
    pub visual: String,
    pub offset: usize,
    data: u64,
}

/// The visual's data in the snapshot, hashed: the selection clears when it changes.
fn data_hash(app: &App, visual: &str) -> u64 {
    let page = app
        .page_names()
        .get(app.active_page())
        .map(|(n, ..)| n.clone())
        .unwrap_or_default();
    let data = crate::rich::snap_visual(app, &page, visual)
        .and_then(|v| v.get("data").cloned())
        .unwrap_or(Value::Null);
    crate::last_state::stamp(&data)
}

fn seq(app: &App) -> u64 {
    app.loaded.as_ref().map_or(0, |l| l.seq)
}

/// The hits of the page shown.
fn hits(app: &App) -> &[Hit] {
    match app.shown.as_ref() {
        Some((_, Ok(img))) => &img.hits,
        _ => &[],
    }
}

/// A body cell's hit: the cell and its visual.
fn body_cell(hit: &Hit) -> Option<(usize, &GridCell)> {
    let c = hit.cell.as_ref()?;
    Some((c.row?, c))
}

/// The selection of `visual`, when it has cells.
pub fn of<'a>(app: &'a App, visual: &str) -> Option<&'a CellSel> {
    app.cells
        .as_ref()
        .filter(|s| s.visual == visual && !s.cells.is_empty())
}

/// Starts a selection on `visual` at `cell`.
fn start(app: &App, visual: &str, cell: (usize, usize), rows: usize) -> CellSel {
    let mut s = CellSel {
        visual: visual.to_string(),
        anchor: Some(cell),
        rows,
        seq: seq(app),
        data: data_hash(app, visual),
        ..CellSel::default()
    };
    s.cells.insert(cell);
    s
}

/// The cells from `a` to `b` (a rectangle of rows and columns), the first [`MAX_CELLS`] of them, and
/// how many more there are.
fn range(a: (usize, usize), b: (usize, usize)) -> (BTreeSet<(usize, usize)>, usize) {
    let (r0, r1) = (a.0.min(b.0), a.0.max(b.0));
    let (c0, c1) = (a.1.min(b.1), a.1.max(b.1));
    let of = |from: usize, to: usize| to.saturating_sub(from).saturating_add(1);
    let cells: BTreeSet<_> = (r0..=r1)
        .flat_map(|r| (c0..=c1).map(move |c| (r, c)))
        .take(MAX_CELLS)
        .collect();
    let past = of(r0, r1).saturating_mul(of(c0, c1)).saturating_sub(cells.len());
    (cells, past)
}

/// A click at screen point `pos`: a cell selects it (Ctrl: adds or removes it; Shift: the cells
/// from the first one to it), anything else clears the selection. True when the click only
/// extended the selection (Shift), so it sends no `view.interact` action.
pub fn click(app: &mut App, pos: Pos2, ctrl: bool, shift: bool) -> bool {
    // (a cell of a page left since the press is nowhere to select)
    let hit = crate::press::clicked_hit(app, pos).filter(|_| !crate::press::page_left(app));
    let Some((row, cell)) = hit.as_ref().and_then(body_cell) else {
        app.cells = None;
        return false;
    };
    let visual = hit.as_ref().map(|h| h.visual.clone()).unwrap_or_default();
    let at = (row, cell.col);
    let mine = app.cells.as_ref().is_some_and(|s| s.visual == visual);
    match app.cells.as_mut().filter(|_| mine) {
        Some(s) if shift => {
            let from = s.anchor.unwrap_or(at);
            (s.cells, s.past) = range(from, at);
            s.anchor = Some(from);
            s.cursor = Some(at);
            return true;
        }
        Some(s) if ctrl => {
            s.toggle(at);
            s.anchor = Some(at);
            s.cursor = None;
        }
        _ => app.cells = Some(start(app, &visual, at, cell.rows)),
    }
    false
}

/// A right click (or Shift+F10) on `hit`: a cell outside the selection clears it, so the menu's
/// Copy selection does not copy cells the reader did not right-click.
pub fn menu_opened(app: &mut App, hit: Option<&Hit>) {
    let keep = hit.zip(app.cells.as_ref()).is_some_and(|(h, s)| {
        h.visual == s.visual && body_cell(h).is_some_and(|(r, c)| s.cells.contains(&(r, c.col)))
    });
    if !keep {
        app.cells = None;
    }
}

/// Each frame: drops the selection when the visual's data changed or another visual is
/// selected, and keeps the texts of its visual's cells drawn.
pub fn frame(app: &mut App) {
    let Some(s) = app.cells.as_ref() else {
        return;
    };
    // a Ctrl+click on a cell may take its visual out of the visuals selected: kept then
    let picked = crate::canvas::selection(app);
    if !picked.is_empty() && !picked.contains(&s.visual) {
        app.cells = None;
        return;
    }
    let now = seq(app);
    if now != s.seq {
        let (visual, data) = (s.visual.clone(), s.data);
        let still = data_hash(app, &visual) == data;
        match app.cells.as_mut() {
            Some(s) if still => s.seq = now,
            _ => {
                app.cells = None;
                return;
            }
        }
    }
    let Some(s) = app.cells.as_ref() else {
        return;
    };
    let (read, grid) = match app.shown.as_ref() {
        Some((_, Ok(img))) => (
            (std::sync::Arc::as_ptr(img) as usize, cells_key(s)),
            img.grids.iter().rev().find(|g| g.visual == s.visual).cloned(),
        ),
        _ => return,
    };
    if s.read == read {
        return;
    }
    let found: Vec<(usize, usize, String, String, usize)> = {
        let Some(s) = app.cells.as_ref() else { return };
        hits(app)
            .iter()
            .filter(|h| h.visual == s.visual)
            .filter_map(|h| {
                let (r, c) = body_cell(h)?;
                let text = bicraft_render::hits::whole_text(&c.text, c.value.as_deref());
                Some((r, c.col, text.to_string(), c.head.clone(), c.rows))
            })
            .take(MAX_TEXTS)
            .collect()
    };
    if let Some(s) = app.cells.as_mut() {
        s.read = read;
        for (r, c, text, head, rows) in found {
            s.rows = rows;
            s.heads.insert(c, head);
            if s.texts.len() < MAX_TEXTS || s.texts.contains_key(&(r, c)) {
                s.texts.insert((r, c), text);
            }
        }
        if let Some(g) = grid {
            take_grid(s, &g);
        }
    }
}

/// What identifies the cells of `s`: a new selection reads the drawing again.
fn cells_key(s: &CellSel) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (s.cells.len(), s.cells.first(), s.cells.last()).hash(&mut h);
    h.finish()
}

/// Keeps the texts of the selected cells among the body rows `g` the renderer built (every row
/// of the data it drew, in view or not), and its columns' headers.
fn take_grid(s: &mut CellSel, g: &bicraft_render::hits::GridRows) {
    if g.total > 0 {
        s.rows = g.total;
    }
    let last = g.offset.saturating_add(g.rows.len());
    let wanted: Vec<(usize, usize)> = s
        .cells
        .range((g.offset, 0)..(last, 0))
        .copied()
        .filter(|k| !s.texts.contains_key(k))
        .collect();
    for (r, c) in wanted {
        let text = g
            .rows
            .get(r.saturating_sub(g.offset))
            .and_then(|row| row.iter().find(|(i, ..)| *i == c))
            .map(|(_, t, v)| bicraft_render::hits::whole_text(t, v.as_deref()).to_string());
        if let Some(t) = text
            && s.texts.len() < MAX_TEXTS
        {
            s.texts.insert((r, c), t);
        }
    }
    for c in s.cells.iter().map(|(_, c)| *c).collect::<BTreeSet<_>>() {
        if let Some(h) = g.heads.get(c) {
            s.heads.entry(c).or_insert_with(|| h.clone());
        }
    }
}

/// The first selected cell's row whose text is not known yet.
fn first_missing(s: &CellSel) -> Option<usize> {
    s.cells.iter().find(|k| !s.texts.contains_key(k)).map(|(r, _)| *r)
}

/// Asks for the visual's rows from `offset` (`visual.rows`), for a copy of `s`. False when the
/// request could not be sent.
fn ask(app: &mut App, visual: &str, offset: usize, data: u64) -> bool {
    let page = app
        .page_names()
        .get(app.active_page())
        .map(|(n, ..)| n.clone())
        .unwrap_or_default();
    let call = crate::actions::Call {
        id: crate::visual_rows::COMMAND,
        params: serde_json::json!({
            "page": page, "visual": visual, "offset": offset, "limit": crate::visual_rows::WINDOW
        }),
    };
    let step = Fetch {
        visual: visual.to_string(),
        offset,
        data,
    };
    app.run(call, crate::app::Then::CopyCells(step))
}

/// The body rows the renderer builds from `data` (a window of `visual.rows`) for `visual` of
/// the page shown, drawn off screen.
fn rows_of(app: &App, visual: &str, data: Value) -> Option<bicraft_render::hits::GridRows> {
    let l = app.loaded.as_ref()?;
    let page = app
        .shown
        .as_ref()
        .map_or_else(|| app.active_page(), |(k, _)| k.page);
    let further = crate::visual_rows::Further {
        visuals: std::iter::once(visual.to_string()).collect(),
        windows: std::iter::once((visual.to_string(), std::sync::Arc::new(data))).collect(),
        key: 1,
        ..Default::default()
    };
    let img = crate::pages::render_at(
        &l.snap,
        &l.assets,
        &crate::pages::font_book_with(app.faces.shared()),
        crate::pages::Key::new(l.seq, page, 0.05),
        None,
        &crate::pages::GanttViews::new(),
        &crate::pages::Scrolls::new(),
        &further,
    )
    .ok()?;
    img.grids.into_iter().rev().find(|g| g.visual == visual)
}

/// The answer of `visual.rows` for a copy waiting for rows not drawn: their texts are kept, the
/// next rows still missing are asked for, and once none is left (or they cannot be read) the
/// selection goes to the clipboard, the status bar saying so.
pub fn answer(app: &mut App, step: Fetch, r: Result<Value, String>) {
    let live = app
        .cells
        .as_ref()
        .is_some_and(|s| s.visual == step.visual && s.data == step.data && s.fetching.is_some());
    if !live {
        return;
    }
    let data = r
        .ok()
        .and_then(|v| v.get("data").cloned())
        .filter(|d| d.get("status").and_then(Value::as_str) == Some("ok"));
    let grid = data.and_then(|d| rows_of(app, &step.visual, d));
    let mut more = None;
    if let Some(s) = app.cells.as_mut() {
        let before = s.texts.len();
        if let Some(g) = &grid {
            take_grid(s, g);
        }
        let asked = s.fetching.unwrap_or(0);
        // a window that added nothing ends the reads (the cells left are left out)
        if s.texts.len() > before && asked < MAX_FETCHES {
            more = first_missing(s).map(|r| (r, asked.saturating_add(1)));
        }
    }
    if let Some((row, asked)) = more
        && ask(app, &step.visual, row, step.data)
    {
        if let Some(s) = app.cells.as_mut() {
            s.fetching = Some(asked);
        }
        return;
    }
    if let Some(s) = app.cells.as_mut() {
        s.fetching = None;
    }
    let Some((t, missing, past)) = app.cells.as_ref().map(copied) else {
        return;
    };
    app.copy_out = Some(t);
    app.status = copied_status(app.lang, missing, past);
}

/// The text of selection `s`, how many of its cells are left out ([`text`]), and how many of the range
/// asked for it does not hold.
fn copied(s: &CellSel) -> (String, usize, usize) {
    let (t, missing) = text(s);
    (t, missing, s.past)
}

/// The status bar's line once a selection is copied (`missing` cells left out, `past` cells of the
/// range past the most a selection holds).
fn copied_status(l: crate::i18n::Lang, missing: usize, past: usize) -> String {
    if past > 0 {
        let past = missing.saturating_add(past);
        crate::tr!(
            l,
            "Copied the first cells only; cells left out: {past}. Export data gives every row.",
            "Seules les premières cellules sont copiées ; cellules laissées de côté : {past}. Exporter les données donne toutes les lignes.",
            past
        )
    } else if missing == 0 {
        l.t("Copied", "Copié").to_string()
    } else {
        crate::tr!(
            l,
            "Copied; cells whose rows could not be read were left out: {missing}",
            "Copié ; cellules dont les lignes n'ont pas pu être lues laissées de côté : {missing}",
            missing
        )
    }
}

/// The selection as tab-separated text: one line per row, one field per column (a cell left
/// out of a Ctrl selection is an empty field), under the columns' headers when every row of its
/// columns is selected; and the number of selected cells whose text was never drawn (left out). In a
/// table, a text a spreadsheet would run as a formula gets a `'`; one cell alone is copied as it is.
pub fn text(s: &CellSel) -> (String, usize) {
    let one = s.cells.len() == 1;
    let clean = |t: &str| {
        let t = if one {
            t.into()
        } else {
            bicraft_locale::cellformat::unrun_shown(t)
        };
        t.replace(['\t', '\n', '\r'], " ")
    };
    let rows: BTreeSet<usize> = s.cells.iter().map(|(r, _)| *r).collect();
    let cols: BTreeSet<usize> = s.cells.iter().map(|(_, c)| *c).collect();
    let whole = s.rows > 0
        && rows.len() == s.rows
        && cols
            .iter()
            .all(|c| (0..s.rows).all(|r| s.cells.contains(&(r, *c))));
    let mut lines = Vec::new();
    if whole {
        lines.push(
            cols.iter()
                .map(|c| clean(s.heads.get(c).map_or("", String::as_str)))
                .collect::<Vec<_>>()
                .join("\t"),
        );
    }
    let mut missing = 0usize;
    for r in &rows {
        let line: Vec<String> = cols
            .iter()
            .map(|c| {
                if !s.cells.contains(&(*r, *c)) {
                    return String::new();
                }
                match s.texts.get(&(*r, *c)) {
                    Some(t) => clean(t),
                    None => {
                        missing = missing.saturating_add(1);
                        String::new()
                    }
                }
            })
            .collect();
        lines.push(line.join("\t"));
    }
    (lines.join("\n"), missing)
}

/// Puts the selection of `visual` on the clipboard and says so in the status bar (a live
/// region); when some selected cells' rows were never built (scrolled past), reads them first
/// ([`answer`]) and copies once they are in. False when `visual` has no cell selected.
pub fn copy(app: &mut App, ctx: &egui::Context, visual: &str) -> bool {
    let Some(s) = of(app, visual) else {
        return false;
    };
    let (row, data) = (first_missing(s), s.data);
    if let Some(row) = row
        && ask(app, visual, row, data)
    {
        if let Some(s) = app.cells.as_mut() {
            s.fetching = Some(1);
        }
        app.status = app
            .lang
            .t(
                "Reading the selected rows not shown…",
                "Lecture des lignes sélectionnées non affichées…",
            )
            .to_string();
        return true;
    }
    let Some((t, missing, past)) = of(app, visual).map(copied) else {
        return false;
    };
    ctx.copy_text(t);
    app.status = copied_status(app.lang, missing, past);
    true
}

/// The cell hit of the keyboard's focused data point `at` in `visual` (`crate::point_keys`):
/// the cell at the start of its region (a table's row: its first cell drawn, at the right in a table
/// read from right to left).
fn focused_hit<'a>(app: &'a App, visual: &str, at: usize) -> Option<&'a Hit> {
    let t = crate::point_keys::targets(app, visual).into_iter().nth(at)?;
    let (x, y, w, h) = t.bounds;
    let start = if app.reads_rtl(visual) {
        x + w - 1.0
    } else {
        x + 1.0
    };
    let hit = bicraft_render::hits::hit_at(hits(app), start, y + h / 2.0)?;
    (hit.visual == visual && body_cell(hit).is_some()).then_some(hit)
}

fn focused_cell(app: &App, visual: &str, at: usize) -> Option<(usize, usize, usize)> {
    let (r, c) = body_cell(focused_hit(app, visual, at)?)?;
    Some((r, c.col, c.rows))
}

/// The header and the text of the cell of the focused data point `at` of a table or matrix.
pub fn focused_text(app: &App, visual: &str, at: usize) -> Option<(String, String)> {
    let cell = focused_hit(app, visual, at)?.cell.as_ref()?;
    Some((cell.head.clone(), cell.text.clone()))
}

/// Where Shift+F10 opens the menu of the focused data point `at` of a table or matrix: its
/// cell's centre (report pixels), the cell the keyboard's selection starts from.
pub fn focused_centre(app: &App, visual: &str, at: usize) -> Option<(f32, f32)> {
    let (x, y, w, h) = focused_hit(app, visual, at)?.shape.bounds();
    Some((x + w / 2.0, y + h / 2.0))
}

/// Shift and an arrow, with a cell of a table or matrix focused from the keyboard, or one clicked
/// while no visual is selected: the selection grows from that cell to the next one drawn that way. True when a key was taken.
/// Escape clears the selection (and goes on to the data points' own Escape).
pub fn keys(app: &mut App, ui: &Ui) -> bool {
    if app.cells.is_some() && ui.input(|i| i.key_pressed(Key::Escape)) {
        app.cells = None;
    }
    let focus = crate::point_keys::focus(ui.ctx());
    let step = [
        (Key::ArrowLeft, (0i64, -1i64)),
        (Key::ArrowRight, (0, 1)),
        (Key::ArrowUp, (-1, 0)),
        (Key::ArrowDown, (1, 0)),
    ]
    .into_iter()
    .find(|(k, _)| {
        ui.input(|i| {
            i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key, pressed: true, modifiers, .. }
                    if key == k && modifiers.shift && !modifiers.command && !modifiers.alt)
            })
        })
    });
    let Some((key, (dr, dc))) = step else {
        return false;
    };
    let start_at = match focus {
        Some((visual, at)) => focused_cell(app, &visual, at).map(|cell| (visual, cell)),
        // no visual selected (the phone layout read on a narrow window): from the cell clicked
        None if crate::canvas::selection(app).is_empty() => app
            .cells
            .as_ref()
            .and_then(|s| s.anchor.map(|(r, c)| (s.visual.clone(), (r, c, s.rows)))),
        None => None,
    };
    let Some((visual, (r, c, rows))) = start_at else {
        return false;
    };
    let dc = if app.reads_rtl(&visual) { -dc } else { dc };
    ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, key));
    let mine = app.cells.as_ref().is_some_and(|s| s.visual == visual);
    if !mine || app.cells.as_ref().is_some_and(|s| s.anchor.is_none()) {
        app.cells = Some(start(app, &visual, (r, c), rows));
    }
    let from = app
        .cells
        .as_ref()
        .and_then(|s| s.cursor.or(s.anchor))
        .unwrap_or((r, c));
    let next = (
        i64::try_from(from.0).unwrap_or(0).saturating_add(dr),
        i64::try_from(from.1).unwrap_or(0).saturating_add(dc),
    );
    let (Ok(nr), Ok(nc)) = (usize::try_from(next.0), usize::try_from(next.1)) else {
        return true;
    };
    // only a cell the drawing holds (the grid's edge stops the move)
    let drawn = hits(app)
        .iter()
        .any(|h| h.visual == visual && body_cell(h).is_some_and(|(hr, hc)| hr == nr && hc.col == nc));
    if !drawn {
        return true;
    }
    if let Some(s) = app.cells.as_mut() {
        let anchor = s.anchor.unwrap_or((r, c));
        (s.cells, s.past) = range(anchor, (nr, nc));
        s.cursor = Some((nr, nc));
    }
    ui.ctx().request_repaint();
    true
}

/// The selected cells drawn on the page (at `page`, `zoom` screen points per report pixel):
/// outlined in the theme's `selection` token, and each one a cell named after its text and
/// marked selected in the accessibility tree, in a group under the visual's node.
pub fn paint(app: &App, ui: &Ui, page: Rect, zoom: f32) {
    let Some(s) = app.cells.as_ref().filter(|s| !s.cells.is_empty()) else {
        return;
    };
    let mut shown: Vec<(Rect, String)> = Vec::new();
    for h in hits(app).iter().filter(|h| h.visual == s.visual) {
        let Some((r, c)) = body_cell(h) else {
            continue;
        };
        if !s.cells.contains(&(r, c.col)) || shown.len() >= MAX_CELLS {
            continue;
        }
        let (x, y, w, hh) = h.shape.bounds();
        let rect = Rect::from_min_size(pos2(x, y), vec2(w, hh));
        // a table's cell has its row's hit under it: one outline per cell
        if shown.iter().any(|(r, _)| *r == rect) {
            continue;
        }
        shown.push((rect, c.text.clone()));
    }
    if shown.is_empty() {
        return;
    }
    let tok = crate::theme::Tokens::get(ui.ctx());
    let span = shown.iter().fold(Rect::NOTHING, |a, (r, _)| {
        a.union(crate::canvas::to_screen(page, zoom, *r))
    });
    let l = app.lang;
    let group = Ui::new(
        ui.ctx().clone(),
        Id::unique("bicraft-cell-selection").with(&s.visual),
        UiBuilder::new()
            .layer_id(ui.layer_id())
            .max_rect(span)
            .accessibility_parent(crate::visual_focus::id(&s.visual))
            .accessibility_role(Role::Group)
            .accessibility_label(l.t("Selected cells", "Cellules sélectionnées")),
    );
    for (i, (r, text)) in shown.iter().enumerate() {
        let sr = crate::canvas::to_screen(page, zoom, *r);
        ui.painter().rect_stroke(
            sr.shrink(1.0),
            0.0,
            Stroke::new(2.0, tok.selection),
            StrokeKind::Inside,
        );
        let id = Id::unique("bicraft-cell").with((&s.visual, i));
        let resp = group.interact(sr, id, Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Cell, true, text));
        ui.ctx()
            .accesskit_node_builder(id, |node| node.set_selected(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_table_runs_nothing_in_a_spreadsheet() {
        let mut s = CellSel {
            cells: [(0, 0), (0, 1)].into(),
            texts: [((0, 0), "=1+1".to_string()), ((0, 1), "-2.5 €".to_string())].into(),
            rows: 9,
            ..CellSel::default()
        };
        assert_eq!(text(&s).0, "'=1+1\t-2.5 €");
        // one cell alone is its text
        s.cells = [(0, 0)].into();
        assert_eq!(text(&s).0, "=1+1");
    }

    #[test]
    fn a_copy_of_more_cells_than_a_selection_holds_says_how_many_are_left_out() {
        let all = 3 * (MAX_CELLS + 1);
        let (cells, past) = range((MAX_CELLS, 2), (0, 0));
        assert_eq!(cells.len() + past, all);
        let l = crate::i18n::Lang::En;
        let said = copied_status(l, 0, past);
        assert!(said.contains(&past.to_string()), "{said}");
        assert_ne!(copied_status(l, 0, range((0, 0), (5, 2)).1), said);
    }

    /// Ctrl+click after a range that a selection does not hold whole: the copy said nothing was left out.
    #[test]
    fn a_cell_added_to_a_range_cut_short_keeps_what_is_left_out() {
        let (cells, past) = range((0, 0), (MAX_CELLS + 4, 0));
        let mut s = CellSel {
            cells,
            past,
            ..CellSel::default()
        };
        assert_eq!(copied(&s).2, 5);
        s.toggle((0, 1));
        assert_eq!(copied(&s).2, 6, "the cell added is not held");
        s.toggle((3, 0));
        s.toggle((3, 0));
        assert_eq!((s.cells.len(), copied(&s).2), (MAX_CELLS, 6));
    }

    #[test]
    fn a_long_text_is_copied_whole() {
        let long = "word ".repeat(100);
        let drawn: String = long.chars().take(bicraft_render::hits::CELL_CHARS).collect();
        let mut s = CellSel {
            cells: [(0, 0), (0, 1)].into(),
            ..CellSel::default()
        };
        take_grid(
            &mut s,
            &bicraft_render::hits::GridRows {
                total: 9,
                rows: vec![vec![
                    (0, drawn, Some(long.clone())),
                    (1, "2.5".into(), Some("2.54".into())),
                ]],
                ..Default::default()
            },
        );
        assert_eq!(text(&s).0, format!("{long}\t2.5"));
    }
}
