//! Keyboard navigation of the app's chrome, after Microsoft Learn's "Keyboard shortcuts in
//! Power BI Desktop" (docs/desktop.md, "Keyboard navigation"):
//!
//! - **Sections.** Ctrl+F6 moves the focus to the next section of the window (the ribbon and
//!   title rows, the view rail, the formula bar, the view in the middle, each side pane, the
//!   page tabs, the status bar), Ctrl+Shift+F6 to the previous one; F6 activates the Selection
//!   pane when it is open, as in Desktop, and otherwise moves as Ctrl+F6 does (Shift+F6
//!   backwards). Each section is registered by the code that draws it ([`section`]) and the
//!   focus lands on its first focusable control.
//! - **Tab and Shift+Tab stay inside a section**: from the last control of a section Tab wraps
//!   to its first, Shift+Tab from the first to its last. In a frame of another page
//!   (docs/embedding.md) they go through every section instead, and out of the frame at its ends
//!   ([`leaves`]): a page's reader knows no other key, and must not be held in it.
//! - **Dialogs** (every `egui::Window`, the only areas of the `Middle` order) are modal for the
//!   keyboard and the pointer: the topmost one is egui's modal layer, so Tab cycles inside it.
//!   Opened from the keyboard, the focus moves to its first control; closed (Escape, Cancel,
//!   OK), the focus returns to the control that had it before (the ribbon button that opened
//!   it).
//! - **The focus ring**: while the focus moves by the keyboard (Tab, F6, the arrows) a 2 px ring
//!   in the theme's `focus` token is drawn around the focused control; a pointer press hides it.
//!
//! - **Context menus**: Shift+F10 or the Menu key opens the focused control's menu, the one a
//!   right click opens ([`context_menu`] in place of `Response::context_menu`); on the report
//!   page (focused, or nothing focused) or a focused visual of the canvas, the selected visual's.
//!   Its first item takes the focus; closed, the focus returns to the control.
//! - **Live region**: when Ctrl+F6 or F6 moves the focus into a section, the status bar, a
//!   polite live region ([`live_region`]), names it ("Focus: Data pane").
//! - **Data pane tables**: Alt+Shift+1 collapses every table, Alt+Shift+9 expands them all
//!   (Desktop's keys), in the Report view's Data pane, the Model view's and the DAX query view's;
//!   on a Model tab, every branch of its tree; the live region says so.
//! - **The canvas's visuals** take the focus one by one, in the report's tab order
//!   (`crate::visual_focus`).
//!
//! Arrow keys move the focus between neighbouring controls (egui's own focus directions), and
//! Enter or Space activates the focused one (egui's click from the keyboard). The ribbon's key
//! tips are `crate::key_tips`, the shortcuts list (Shift+?) `crate::shortcuts_list`. Pure view
//! state: nothing here runs a command.

use egui::{Context, Event, FocusDirection, Id, Key, LayerId, Order, Rect, Stroke, StrokeKind};

use crate::App;
use crate::theme::Tokens;

/// A part of the window that Ctrl+F6 moves to, in the order it cycles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    /// The title row, the document tabs and the ribbon (and the banners under it).
    Ribbon,
    /// The view rail at the window's left edge (`crate::view_rail`).
    Views,
    /// The DAX formula bar.
    Formula,
    /// The view in the middle: the report canvas, the table view, the model diagram, the DAX
    /// query view.
    Main,
    /// A side pane (the Selection pane is [`Section::Selection`]); panes cycle left to right.
    Pane,
    /// The Selection pane (F6 activates it).
    Selection,
    /// The page tabs under the canvas.
    PageTabs,
    /// The status bar.
    Status,
}

impl Section {
    /// The rank of the section in the Ctrl+F6 cycle (the panes share theirs, by position).
    fn rank(self) -> u8 {
        match self {
            Section::Ribbon => 0,
            Section::Views => 1,
            Section::Formula => 2,
            Section::Main => 3,
            Section::Pane | Section::Selection => 4,
            Section::PageTabs => 5,
            Section::Status => 6,
        }
    }
}

/// The keyboard navigation's state (view state only).
#[derive(Debug, Default)]
pub struct KeyboardUi {
    /// The sections drawn in this frame: kind, layer and rectangle.
    sections: Vec<(Section, LayerId, Rect)>,
    /// The focus moves by the keyboard: the ring is drawn.
    pub keyboard: bool,
    /// The open dialogs, bottom first, with the control focused before each opened.
    dialogs: Vec<(LayerId, Option<Id>)>,
    /// The control focused at the end of the previous frame.
    last_focus: Option<Id>,
    /// Tab or Shift+Tab was pressed in this section (index into the previous frame's
    /// sections is not stable, so its rectangle): wrap when the focus leaves it.
    tab_from: Option<(Rect, LayerId, bool, u8)>,
    /// Dialogs just opened that have not taken the focus yet, with the frames left to wait.
    settle: Vec<(LayerId, u8)>,
    /// The control the keyboard reached outside what its list shows: scrolled to in the next frame.
    reveal: Option<Id>,
    /// The ribbon's key tips (Alt, F10; `crate::key_tips`).
    pub tips: crate::key_tips::Tips,
    /// The shortcuts list, while it is open (Shift+?; `crate::shortcuts_list`).
    pub shortcuts: Option<crate::shortcuts_list::List>,
    /// The report page's widget drawn in this frame (Shift+F10 on it opens the selected
    /// visual's menu).
    pub(crate) page: Option<Id>,
    /// The report page's widget drawn in the last frame.
    pub(crate) page_prev: Option<Id>,
    /// The control Shift+F10 opened a menu for, to give the focus back when it closes, and the
    /// menu's popup.
    menu_owner: Option<(Id, Id)>,
    /// The canvas's visuals drawn in this frame, in keyboard order (`crate::visual_focus`).
    pub(crate) visuals: Vec<(Id, String)>,
    /// Those of the last frame.
    pub(crate) prev_visuals: Vec<(Id, String)>,
    /// Tab goes through the whole window from where the focus is ([`tab_through`]), and Shift+Tab
    /// and Tab leave it from there.
    through: bool,
    leaves: [bool; 2],
    /// The side panes drawn in this frame, by name (the live region says them).
    regions: Vec<(Region, LayerId, Rect)>,
}

impl KeyboardUi {
    /// A dialog is open (the last frame's).
    pub fn in_dialog(&self) -> bool {
        !self.dialogs.is_empty()
    }
}

/// A side pane, named when Ctrl+F6 or F6 moves the focus into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Filters,
    Build,
    Data,
    Bookmarks,
    Sync,
    Properties,
}

impl Region {
    /// Its name in `l`.
    pub fn name(self, l: crate::i18n::Lang) -> &'static str {
        match self {
            Region::Filters => l.t("Filters pane", "Volet Filtres"),
            Region::Build => l.t("Visualizations pane", "Volet Visualisations"),
            Region::Data => l.t("Data pane", "Volet Données"),
            Region::Bookmarks => l.t("Bookmarks pane", "Volet Signets"),
            Region::Sync => l.t("Sync slicers pane", "Volet Synchroniser les segments"),
            Region::Properties => l.t("Properties pane", "Volet Propriétés"),
        }
    }
}

/// Registers side pane `region` drawn in `rect` of `ui`'s layer: a section of its own (Ctrl+F6)
/// named by the live region when the focus moves into it.
pub fn pane(app: &mut App, ui: &egui::Ui, region: Region, rect: Rect) {
    section(app, ui, Section::Pane, rect);
    if rect.is_positive() {
        app.keyboard.regions.push((region, ui.layer_id(), rect));
    }
}

/// The name of section `i`, said by the live region when the focus moves into it.
fn section_name(app: &App, i: usize) -> &'static str {
    let l = app.lang;
    let Some(&(s, layer, rect)) = app.keyboard.sections.get(i) else {
        return "";
    };
    match s {
        Section::Ribbon => l.t("Ribbon", "Ruban"),
        Section::Views => l.t("Views", "Vues"),
        Section::Formula => l.t("Formula bar", "Barre de formule"),
        Section::Main => match app.tab {
            crate::app::Tab::Report => l.t("Report canvas", "Canevas du rapport"),
            _ => l.t("View", "Vue"),
        },
        Section::Selection => l.t("Selection pane", "Volet Sélection"),
        Section::PageTabs => l.t("Page tabs", "Onglets de page"),
        Section::Status => l.t("Status bar", "Barre d'état"),
        Section::Pane => app
            .keyboard
            .regions
            .iter()
            .find(|(_, l, r)| *l == layer && *r == rect)
            .map_or(l.t("Side pane", "Volet latéral"), |(p, _, _)| p.name(l)),
    }
}

/// Says through the live region (the status bar) that the focus moved into section `i`.
fn announce_section(app: &mut App, i: usize) {
    let name = section_name(app, i);
    app.status = crate::tr!(app.lang, "Focus: {name}", "Focus : {name}", name);
}

/// Where Shift+F10 opens a menu in this frame, and where the menu it opened stays: kept in the
/// context's temporary data so every widget's menu code reads it without the app.
#[derive(Debug, Clone, Copy, Default)]
struct KeyMenu {
    /// The widget whose menu opens in this frame, at this global position.
    target: Option<(Id, egui::Pos2)>,
    /// The popup opened from the keyboard, at its position (the popup has no pointer position).
    open: Option<(Id, egui::Pos2)>,
}

fn key_menu_id() -> Id {
    Id::unique("bicraft-key-menu")
}

fn key_menu(ctx: &Context) -> KeyMenu {
    ctx.data(|d| d.get_temp::<KeyMenu>(key_menu_id()))
        .unwrap_or_default()
}

fn set_key_menu(ctx: &Context, m: KeyMenu) {
    ctx.data_mut(|d| d.insert_temp(key_menu_id(), m));
}

/// Where Shift+F10 (the context key) opens `resp`'s menu in this frame, if it targets `resp`:
/// what a right click at that position would do (the selection stays as it is).
pub fn menu_key(resp: &egui::Response) -> Option<egui::Pos2> {
    key_menu(&resp.ctx)
        .target
        .filter(|(id, _)| *id == resp.id)
        .map(|(_, p)| p)
}

/// `resp`'s context menu (`Response::context_menu`): opened by a right click, or by Shift+F10
/// while `resp` has the focus, where its first item takes the focus.
pub fn context_menu<R>(
    resp: &egui::Response,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<egui::InnerResponse<R>> {
    let ctx = &resp.ctx;
    let popup_id = egui::Popup::default_response_id(resp);
    let mut m = key_menu(ctx);
    let mut popup = egui::Popup::context_menu(resp);
    if let Some(pos) = menu_key(resp) {
        popup = popup.open_memory(egui::SetOpenCommand::Bool(true));
        m.open = Some((popup_id, pos));
        set_key_menu(ctx, m);
    } else if resp.secondary_clicked() && m.open.is_some_and(|(id, _)| id == popup_id) {
        m.open = None;
        set_key_menu(ctx, m);
    }
    if let Some((id, pos)) = m.open
        && id == popup_id
    {
        popup = popup.at_position(pos);
    }
    popup.show(add)
}

/// Makes widget `id` (the status bar's message, showing `text`) a polite live region named by
/// its text: a screen reader reads the new text when it changes, wherever the focus is.
pub fn live_region(ctx: &Context, id: Id, text: &str) {
    ctx.accesskit_node_builder(id, |n| {
        n.set_role(egui::accesskit::Role::Status);
        n.set_live(egui::accesskit::Live::Polite);
        if text.is_empty() {
            n.clear_label();
        } else {
            n.set_label(text.to_string());
        }
    });
}

/// Notes the report page's widget (Shift+F10 on it, or with nothing focused, opens the selected
/// visual's menu).
pub fn canvas_page(app: &mut App, resp: &egui::Response) {
    app.keyboard.page = Some(resp.id);
    let name = crate::visual_focus::page_label(app);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Group, true, &name));
}

/// Shift+F10 or the Menu key: the focused control's menu opens in this frame (the report page's
/// at the selected visual, also from a focused visual of the canvas); nothing focused on the
/// report page with a visual selected, the visual's.
fn context_key(app: &mut App, ctx: &Context) {
    let mut m = key_menu(ctx);
    m.target = None;
    // a menu closed: forget it
    if let Some((id, _)) = m.open
        && !egui::Popup::is_id_open(ctx, id)
    {
        m.open = None;
    }
    // each press with the modifiers it came with: in a slow window (the browser's), Shift may be up
    // again by the end of the frame that reads it, whose `modifiers` are the last ones
    let pressed = |wanted: Key, shift: bool| {
        ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(e, Event::Key { key, pressed: true, modifiers: m, .. }
                    if *key == wanted && m.shift == shift && !m.ctrl && !m.command && !m.alt)
            })
        })
    };
    let shift_f10 = pressed(Key::F10, true);
    let menu_key = pressed(Key::Menu, false);
    // in a dialog (the Power Query editor's window), only the focused control's own menu
    let in_dialog = !app.keyboard.dialogs.is_empty();
    if (shift_f10 || menu_key) && (!in_dialog || ctx.memory(|mem| mem.focused()).is_some()) {
        ctx.input_mut(|i| {
            if shift_f10 {
                i.consume_key(egui::Modifiers::SHIFT, Key::F10);
            } else {
                i.consume_key(egui::Modifiers::NONE, Key::Menu);
            }
        });
        app.keyboard.keyboard = true;
        let focus = ctx.memory(|mem| mem.focused());
        let prev = |id: Id| {
            ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| (w.layer_id, w.interact_rect)))
                .map(|(layer, r)| ctx.layer_transform_to_global(layer).map_or(r, |t| t.mul_rect(r)))
        };
        let visual = app
            .cmd
            .visual
            .clone()
            .filter(|_| app.tab == crate::app::Tab::Report);
        let page = app.keyboard.page.filter(|_| !in_dialog);
        let on_visual = !in_dialog && focus.is_some_and(|f| crate::visual_focus::is_visual(app, f));
        let target = match (focus, page) {
            (Some(f), Some(p)) if f == p || on_visual => menu_at(app, ctx, visual.as_ref()).map(|c| (p, c)),
            (None, Some(p)) => menu_at(app, ctx, visual.as_ref()).map(|c| (p, c)),
            _ => None,
        }
        .or_else(|| {
            let f = focus?;
            let r = prev(f)?;
            Some((f, egui::pos2(r.left() + (r.width() / 2.0).min(24.0), r.bottom())))
        });
        if let Some((id, pos)) = target {
            m.target = Some((id, pos));
            // the focus comes back to the visual, not the page, when the menu closes
            let owner = focus.filter(|_| on_visual).unwrap_or(id);
            app.keyboard.menu_owner = Some((owner, id.with("popup")));
            app.keyboard.tips.menu = Some((id.with("popup"), crate::key_tips::MENU_FRAMES));
        }
    }
    set_key_menu(ctx, m);
}

/// Where Shift+F10 opens the selected visual's menu: at its data point focused from the keyboard
/// ([`crate::point_keys`]; a table's or matrix's value gets its copy items there, on the cell
/// its cell selection starts from, [`crate::cell_select::focused_centre`]), else at its centre.
fn menu_at(app: &App, ctx: &Context, sel: Option<&crate::ribbon::VisualSel>) -> Option<egui::Pos2> {
    let point = sel.and_then(|s| {
        let (visual, i) = crate::point_keys::focus(ctx).filter(|(v, _)| *v == s.visual)?;
        let (cx, cy) = match crate::cell_select::focused_centre(app, &visual, i) {
            Some(c) => c,
            None => {
                let (x, y, w, h) = crate::point_keys::targets(app, &visual).get(i)?.bounds;
                (x + w / 2.0, y + h / 2.0)
            }
        };
        let placed = app.placed?;
        Some(placed.rect.min + egui::vec2(cx, cy) * placed.zoom)
    });
    point.or_else(|| visual_center(app, sel))
}

/// The selected visual's centre on the screen, when it is on the page shown.
fn visual_center(app: &App, sel: Option<&crate::ribbon::VisualSel>) -> Option<egui::Pos2> {
    let placed = app.placed?;
    let r = crate::menus::visual_rect(app, sel?)?;
    Some(placed.rect.min + r.center().to_vec2() * placed.zoom)
}

/// A menu opened from the keyboard (Shift+F10, a menu button's key tip): its first item takes
/// the focus once it is drawn; closed, the focus goes back to the control it was opened from.
fn menu_focus(app: &mut App, ctx: &Context) {
    if let Some((popup, left)) = app.keyboard.tips.menu.take() {
        let layer = LayerId::new(Order::Foreground, popup);
        let focus_in = ctx
            .memory(|m| m.focused())
            .and_then(|id| widget(ctx, id))
            .is_some_and(|(l, _)| l == layer);
        if !focus_in {
            match focusable(ctx, layer).first() {
                Some(&(id, _)) => ctx.memory_mut(|m| m.request_focus(id)),
                None if left > 0 => app.keyboard.tips.menu = Some((popup, left - 1)),
                None => {}
            }
        }
    }
    if let Some((owner, popup)) = app.keyboard.menu_owner
        && !egui::Popup::is_id_open(ctx, popup)
        && app.keyboard.tips.menu.is_none()
    {
        app.keyboard.menu_owner = None;
        let lost = ctx
            .memory(|m| m.focused())
            .is_none_or(|id| widget(ctx, id).is_none());
        if lost && widget(ctx, owner).is_some() {
            ctx.memory_mut(|m| m.request_focus(owner));
        }
    }
}

/// Frames a new dialog waits for a focusable control before giving up.
const SETTLE_FRAMES: u8 = 4;

/// Registers section `s` drawn in `rect` of `ui`'s layer in this frame (the rows of one kind,
/// as the title row, the document tabs and the ribbon, make one section; each pane is its own).
pub fn section(app: &mut App, ui: &egui::Ui, s: Section, rect: Rect) {
    if !rect.is_positive() {
        return;
    }
    let layer = ui.layer_id();
    let merge = !matches!(s, Section::Pane);
    if merge
        && let Some(e) = app
            .keyboard
            .sections
            .iter_mut()
            .find(|(k, l, _)| *k == s && *l == layer)
    {
        e.2 = e.2.union(rect);
        return;
    }
    app.keyboard.sections.push((s, layer, rect));
}

/// The start of a frame: forgets the sections drawn, notes whether the focus moves by the
/// keyboard (a navigation key) or the pointer (a button press).
pub fn begin(app: &mut App, ctx: &Context) {
    let popup = egui::Popup::is_any_open(ctx);
    ctx.data_mut(|d| d.insert_temp(popup_id(), popup));
    app.keyboard.sections.clear();
    app.keyboard.regions.clear();
    app.keyboard.prev_visuals = std::mem::take(&mut app.keyboard.visuals);
    if let Some(id) = app.keyboard.reveal.take() {
        // egui scrolls to a widget for a screen reader's request alone: the same one
        let ask = egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::ScrollIntoView,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: id.accesskit_id(),
            data: None,
        };
        ctx.input_mut(|i| i.events.push(Event::AccessKitActionRequest(ask)));
    }
    crate::key_tips::input(app, ctx);
    crate::shortcuts_list::keys(app, ctx);
    // the page of the last frame: this frame's registers itself again
    context_key(app, ctx);
    if app.keyboard.through && tab_pressed(ctx).is_some() {
        // [`tab_through`] moves the focus, not egui, whose order is the drawing's
        ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
    }
    app.keyboard.page_prev = app.keyboard.page.take();
    ctx.input(|i| {
        for e in &i.events {
            match e {
                Event::Key {
                    key:
                        Key::Tab | Key::F6 | Key::ArrowDown | Key::ArrowUp | Key::ArrowLeft | Key::ArrowRight,
                    pressed: true,
                    ..
                } => app.keyboard.keyboard = true,
                Event::PointerButton { pressed: true, .. } => app.keyboard.keyboard = false,
                _ => {}
            }
        }
    });
}

/// The end of a frame, after every panel and dialog was drawn: the dialogs' focus trap and
/// return, Ctrl+F6 and F6, Tab kept inside a section, the focus ring.
pub fn finish(app: &mut App, ctx: &Context) {
    crate::shortcuts_list::show(app, ctx);
    crate::key_tips::finish(app, ctx);
    dialogs(app, ctx);
    menu_focus(app, ctx);
    if app.keyboard.dialogs.is_empty() {
        tables_keys(app, ctx);
        sections_keys(app, ctx);
        if in_a_frame(app) {
            tab_through(app, ctx);
        } else {
            tab_wrap(app, ctx);
        }
    } else {
        app.keyboard.tab_from = None;
        (app.keyboard.through, app.keyboard.leaves) = (false, [false; 2]);
    }
    in_sight(app, ctx);
    ring(app, ctx);
    app.keyboard.last_focus = ctx.memory(|m| m.focused());
}

fn popup_id() -> Id {
    Id::unique("bicraft-popup-was-open")
}

/// Whether Escape closes the dialog asking: pressed, with no list or menu open over the dialog
/// when the frame began (Escape closes that one alone, and egui has already done it by the time
/// the dialog looks).
pub fn escape(ctx: &Context) -> bool {
    ctx.input(|i| i.key_pressed(Key::Escape))
        && !ctx.data(|d| d.get_temp::<bool>(popup_id()).unwrap_or(false))
}

/// Whether a text box had the focus at the end of the previous frame (egui drops it on Escape
/// before this frame's widgets run, so a key handler cannot ask the focus of this frame).
pub fn text_had_focus(app: &App, ctx: &Context) -> bool {
    app.keyboard
        .last_focus
        .is_some_and(|id| egui::text_edit::TextEditState::load(ctx, id).is_some())
}

/// The rectangle and layer of widget `id` drawn in this frame.
fn widget(ctx: &Context, id: Id) -> Option<(LayerId, Rect)> {
    ctx.viewport(|v| v.this_pass.widgets.get(id).map(|w| (w.layer_id, w.interact_rect)))
}

/// Thinner than this, a focusable widget is a panel's resize handle, not a control.
const MIN_CONTROL: f32 = 11.0;

/// The focusable, enabled controls of layer `layer` drawn in this frame, in drawing order
/// (panel resize handles left out).
fn focusable(ctx: &Context, layer: LayerId) -> Vec<(Id, Rect)> {
    ctx.viewport(|v| {
        v.this_pass
            .widgets
            .get_layer(layer)
            .filter(|w| {
                let r = w.interact_rect;
                w.enabled && w.sense.is_focusable() && r.width().min(r.height()) >= MIN_CONTROL
            })
            .map(|w| (w.id, w.interact_rect))
            .collect()
    })
}

/// Height of a dialog's title bar: its close button is not the control focused on opening.
const TITLE_BAND: f32 = 34.0;

/// The control a dialog on `layer` focuses when it opens: its first one under the title bar.
fn first_in_dialog(ctx: &Context, layer: LayerId) -> Option<Id> {
    let all = focusable(ctx, layer);
    let top = ctx.viewport(|v| {
        v.this_pass
            .widgets
            .get_layer(layer)
            .map(|w| w.rect.min.y)
            .fold(f32::INFINITY, f32::min)
    });
    all.iter()
        .find(|(_, r)| r.center().y > top + TITLE_BAND)
        .or(all.first())
        .map(|(id, _)| *id)
}

/// The index of the smallest section holding `p` on `layer`.
fn section_at(app: &App, layer: LayerId, p: egui::Pos2) -> Option<usize> {
    app.keyboard
        .sections
        .iter()
        .enumerate()
        .filter(|(_, (_, l, r))| *l == layer && r.contains(p))
        .min_by(|(_, a), (_, b)| a.2.area().total_cmp(&b.2.area()))
        .map(|(i, _)| i)
}

/// The controls of section `i`, in drawing order (those of a smaller section inside it, as a
/// pane in the model view, are that section's).
fn controls(app: &App, ctx: &Context, i: usize) -> Vec<Id> {
    let Some(&(_, layer, _)) = app.keyboard.sections.get(i) else {
        return Vec::new();
    };
    focusable(ctx, layer)
        .into_iter()
        .filter(|(_, r)| section_at(app, layer, r.center()) == Some(i))
        .map(|(id, _)| id)
        .collect()
}

/// The sections in the Ctrl+F6 order: by rank, then left to right, then top to bottom.
fn cycle(app: &App) -> Vec<usize> {
    let mut order: Vec<usize> = (0..app.keyboard.sections.len()).collect();
    order.sort_by(|&a, &b| {
        let (sa, _, ra) = app.keyboard.sections[a];
        let (sb, _, rb) = app.keyboard.sections[b];
        sa.rank()
            .cmp(&sb.rank())
            .then(ra.min.x.total_cmp(&rb.min.x))
            .then(ra.min.y.total_cmp(&rb.min.y))
    });
    order
}

/// The parts of the window drawn in this frame, by name, in the order they are read, and the part
/// each of its widgets is in: the topmost dialog alone (its name left to its title), else the
/// sections of the Ctrl+F6 cycle; an open menu before them.
pub(crate) fn places(
    app: &App,
    ctx: &Context,
) -> (
    Vec<String>,
    std::collections::HashMap<egui::accesskit::NodeId, usize>,
) {
    let l = app.lang;
    let dialog = app.keyboard.dialogs.last().map(|(d, _)| *d);
    let order = cycle(app);
    let mut names = vec![l.t("Menu", "Menu").to_string()];
    match dialog {
        Some(_) => names.push(String::new()),
        None => {
            names.extend(order.iter().map(|&i| section_name(app, i).to_string()));
            names.push(l.t("Other controls", "Autres commandes").to_string());
        }
    }
    let part = |layer: LayerId, r: Rect| {
        if Some(layer) == dialog {
            return Some(1);
        }
        if layer.order == Order::Foreground {
            return Some(0);
        }
        if dialog.is_some() || layer.order == Order::Tooltip {
            return None;
        }
        let at = section_at(app, layer, r.center()).and_then(|s| order.iter().position(|&i| i == s));
        Some(at.map_or(names.len() - 1, |p| p + 1))
    };
    let place = ctx.viewport(|v| {
        let layers = v.this_pass.widgets.layers();
        layers
            .flat_map(|(layer, w)| w.iter().map(move |w| (*layer, w)))
            .filter_map(|(layer, w)| Some((w.id.accesskit_id(), part(layer, w.rect)?)))
            .collect()
    });
    (names, place)
}

/// The section of the focused control, if any.
fn current(app: &App, ctx: &Context) -> Option<usize> {
    let id = ctx.memory(|m| m.focused())?;
    let (layer, r) = widget(ctx, id)?;
    section_at(app, layer, r.center())
}

/// Moves the focus to the next (or previous) section that has a control.
fn move_section(app: &mut App, ctx: &Context, back: bool) -> bool {
    let order = cycle(app);
    let n = order.len();
    if n == 0 {
        return false;
    }
    let at = current(app, ctx).and_then(|c| order.iter().position(|&i| i == c));
    for step in 1..=n {
        let k = match (at, back) {
            (Some(p), false) => (p + step) % n,
            (Some(p), true) => (p + n - step % n) % n,
            (None, false) => step - 1,
            (None, true) => n - step,
        };
        let Some(&i) = order.get(k) else { continue };
        if let Some(&first) = controls(app, ctx, i).first() {
            ctx.memory_mut(|m| m.request_focus(first));
            announce_section(app, i);
            return true;
        }
    }
    false
}

/// Ctrl+F6 and Ctrl+Shift+F6 cycle the sections; F6 activates the Selection pane when it is
/// open (Shift+F6 and F6 without it move as Ctrl+F6).
fn sections_keys(app: &mut App, ctx: &Context) {
    let Some((ctrl, shift)) = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            Event::Key {
                key: Key::F6,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.alt => Some((modifiers.command || modifiers.ctrl, modifiers.shift)),
            _ => None,
        })
    }) else {
        return;
    };
    app.keyboard.keyboard = true;
    if !ctrl && !shift {
        let selection = app
            .keyboard
            .sections
            .iter()
            .position(|(s, _, _)| *s == Section::Selection);
        if let Some(i) = selection
            && current(app, ctx) != Some(i)
            && let Some(&first) = controls(app, ctx, i).first()
        {
            ctx.memory_mut(|m| m.request_focus(first));
            announce_section(app, i);
            return;
        }
    }
    move_section(app, ctx, shift);
}

/// Alt+Shift+1 collapses every table of the Data pane, Alt+Shift+9 expands them all (Desktop's
/// keys; the Report view's Data pane, the Model view's and the DAX query view's), wherever the
/// focus is; on a Model tab, every branch of its tree. The live region says so. The digit is
/// read from the physical key, so a layout where Shift+1 types another character (US `!`) or
/// the digit (AZERTY) works alike.
fn tables_keys(app: &mut App, ctx: &Context) {
    let hit = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            Event::Key {
                key,
                physical_key,
                pressed: true,
                modifiers,
                ..
            } if modifiers.alt && modifiers.shift && !modifiers.ctrl && !modifiers.command => {
                [(Key::Num1, false), (Key::Num9, true)]
                    .into_iter()
                    .find(|(d, _)| physical_key.map_or(d == key, |p| p == *d))
                    .map(|(_, open)| open)
            }
            _ => None,
        })
    });
    let Some(open) = hit else { return };
    app.keyboard.keyboard = true;
    let l = app.lang;
    let tables: Vec<String> = app
        .loaded
        .as_ref()
        .and_then(|d| d.snap.pointer("/model/tables"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| t.get("name")?.as_str().map(|n| format!("t:{n}")))
        .take(10_000)
        .collect();
    use crate::model_explorer::Tab as Pane;
    let model = app.loaded.as_ref().and_then(|d| d.snap.get("model").cloned());
    let model = model.unwrap_or(serde_json::Value::Null);
    // a Model tab rolls up or unrolls every branch of its tree
    let mut branches = false;
    match app.tab {
        crate::app::Tab::Report if app.prefs.panes.data => {
            let set = &mut app.panes.open;
            set.retain(|k| !k.starts_with("t:"));
            if open {
                set.extend(tables);
            }
        }
        crate::app::Tab::Model => {
            let e = &mut app.model_view.explorer;
            branches = e.tab == Pane::Model;
            e.set_all(open, &model);
        }
        crate::app::Tab::Tmdl if !app.cmd.tmdl.tree_hidden => {
            let e = &mut app.cmd.tmdl.tree.explorer;
            branches = e.tab == Pane::Model;
            e.set_all(open, &model);
        }
        // the DAX query view's Data pane: its own tree, or its Model tab
        crate::app::Tab::Query if !app.cmd.dax_query.data.hidden => {
            let d = &mut app.cmd.dax_query.data;
            if d.tab == Pane::Model {
                branches = true;
                d.model.tab = Pane::Model;
                d.model.set_all(open, &model);
            } else {
                d.open.clear();
                d.open_hierarchies.clear();
                if open {
                    d.open.extend(
                        tables
                            .iter()
                            .filter_map(|t| t.strip_prefix("t:"))
                            .map(str::to_string),
                    );
                }
            }
        }
        _ => {
            app.status = l
                .t("No Data pane in this view", "Pas de volet Données dans cette vue")
                .to_string();
            return;
        }
    }
    app.status = if branches {
        if open {
            l.t("All branches expanded", "Toutes les branches développées")
        } else {
            l.t("All branches collapsed", "Toutes les branches réduites")
        }
    } else if open {
        l.t("All tables expanded", "Toutes les tables développées")
    } else {
        l.t("All tables collapsed", "Toutes les tables réduites")
    }
    .to_string();
}

/// Tab (`false`) or Shift+Tab (`true`), pressed in this frame.
fn tab_pressed(ctx: &Context) -> Option<bool> {
    ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            Event::Key {
                key: Key::Tab,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.ctrl && !modifiers.command && !modifiers.alt => Some(modifiers.shift),
            _ => None,
        })
    })
}

/// The window is the report alone, as a page's address asked for it: the frame of another site.
fn in_a_frame(app: &App) -> bool {
    matches!(app.chrome, crate::reading::Chrome::Report { fixed: true, .. })
}

/// Whether Tab (Shift+Tab: `back`) leaves the window from where the focus is: the page's shell then
/// lets the browser have the key, and says so with [`left`]. Never but in a frame.
pub fn leaves(app: &App, back: bool) -> bool {
    in_a_frame(app) && app.keyboard.leaves[usize::from(!back)]
}

/// The keyboard's focus left the window: coming back, it starts again.
pub fn left(app: &mut App, ctx: &Context) {
    if let Some(f) = ctx.memory(|m| m.focused()) {
        ctx.memory_mut(|m| m.surrender_focus(f));
    }
    app.keyboard.last_focus = None;
    app.keyboard.leaves = [true, false];
}

/// Tab and Shift+Tab in a frame: to the next control of the window, section after section, without
/// going round. With the focus nowhere (the keyboard just entered the frame), Tab goes to the
/// first. A control outside the sections (an open menu's) keeps egui's order.
fn tab_through(app: &mut App, ctx: &Context) {
    let stops: Vec<Id> = cycle(app)
        .into_iter()
        .flat_map(|i| controls(app, ctx, i))
        .collect();
    let place = |id: Option<Id>| id.and_then(|id| stops.iter().position(|s| *s == id));
    let was = app.keyboard.last_focus;
    if app.keyboard.through
        && let Some(back) = tab_pressed(ctx)
    {
        let to = match (place(was), back) {
            (Some(i), true) => i.checked_sub(1),
            (Some(i), false) => i.checked_add(1),
            (None, true) => None,
            (None, false) => Some(0),
        };
        if let Some(&to) = to.and_then(|i| stops.get(i)) {
            ctx.memory_mut(|m| m.request_focus(to));
        }
    }
    let now = ctx.memory(|m| m.focused());
    let at = place(now);
    app.keyboard.through = !egui::Popup::is_any_open(ctx) && (now.is_none() || at.is_some());
    app.keyboard.leaves = match at {
        _ if !app.keyboard.through => [false; 2],
        Some(i) => [i == 0, i.checked_add(1) == Some(stops.len())],
        None => [true, stops.is_empty()],
    };
}

/// Tab and Shift+Tab stay in the section: when the focus leaves the section Tab was pressed
/// in, it wraps to the section's first (Shift+Tab: last) control.
fn tab_wrap(app: &mut App, ctx: &Context) {
    let tab = tab_pressed(ctx);
    if let Some(back) = tab
        && let Some(last) = app.keyboard.last_focus
        && let Some((layer, r)) = widget(ctx, last)
        && let Some(i) = section_at(app, layer, r.center())
        && let Some(&(_, _, rect)) = app.keyboard.sections.get(i)
    {
        app.keyboard.tab_from = Some((rect, layer, back, 3));
    }
    let Some((rect, layer, back, left)) = app.keyboard.tab_from else {
        return;
    };
    let Some(now) = ctx.memory(|m| m.focused()) else {
        // egui gives the focus to the next control in the next frame
        app.keyboard.tab_from = left.checked_sub(1).map(|l| (rect, layer, back, l));
        return;
    };
    if tab.is_some() && Some(now) == app.keyboard.last_focus {
        // the focus moves in the next frame (Shift+Tab)
        app.keyboard.tab_from = left.checked_sub(1).map(|l| (rect, layer, back, l));
        return;
    }
    app.keyboard.tab_from = None;
    let inside = widget(ctx, now).is_some_and(|(l, r)| l == layer && rect.contains(r.center()));
    if inside {
        return;
    }
    let Some(i) = app
        .keyboard
        .sections
        .iter()
        .position(|&(_, l, r)| l == layer && r == rect)
    else {
        return;
    };
    let ids = controls(app, ctx, i);
    let to = if back { ids.last() } else { ids.first() };
    if let Some(&to) = to {
        ctx.memory_mut(|m| m.request_focus(to));
    }
}

/// The open dialogs: each `Middle` layer drawn in this frame, and the Create / Edit relationship
/// window (`Foreground`, over Manage relationships). The topmost is egui's modal layer
/// (Tab stays inside it, the window under it does not take clicks); a new one takes the focus
/// (its first control when opened from the keyboard); a closed one gives the focus back.
fn dialogs(app: &mut App, ctx: &Context) {
    let editor = Id::unique("bicraft-edit-relationship");
    let mut open: Vec<LayerId> = ctx.viewport(|v| {
        // a layer drawn before keeps an empty list: only those with widgets are open
        v.this_pass
            .widgets
            .layers()
            .filter(|(l, w)| (l.order == Order::Middle || l.id == editor) && !w.is_empty())
            .map(|(l, _)| *l)
            .collect()
    });
    open.sort_by_key(|l| l.id.value());
    // closed ones, from the top: the focus goes back to what had it before
    let mut back_to = None;
    while let Some(pos) = app.keyboard.dialogs.iter().rposition(|(l, _)| !open.contains(l)) {
        let (_, before) = app.keyboard.dialogs.remove(pos);
        back_to = before;
    }
    for l in open {
        if !app.keyboard.dialogs.iter().any(|(d, _)| *d == l) {
            let before = app
                .keyboard
                .last_focus
                .filter(|id| widget(ctx, *id).is_none_or(|(layer, _)| layer != l));
            app.keyboard.dialogs.push((l, before));
            app.keyboard.settle.push((l, SETTLE_FRAMES));
            back_to = None;
        }
    }
    // a new dialog takes the focus once its controls are laid out (a window's first frame
    // only measures them)
    let settle = std::mem::take(&mut app.keyboard.settle);
    for (l, left) in settle {
        if !app.keyboard.dialogs.iter().any(|(d, _)| *d == l) {
            continue;
        }
        let focus_in = ctx
            .memory(|m| m.focused())
            .and_then(|id| widget(ctx, id))
            .is_some_and(|(layer, _)| layer == l);
        if focus_in {
            continue;
        }
        match first_in_dialog(ctx, l) {
            Some(id) if app.keyboard.keyboard => ctx.memory_mut(|m| m.request_focus(id)),
            None if left > 0 => app.keyboard.settle.push((l, left - 1)),
            _ => {
                if let Some(f) = ctx.memory(|m| m.focused()) {
                    ctx.memory_mut(|m| m.surrender_focus(f));
                }
            }
        }
    }
    if let Some(&(top, _)) = app.keyboard.dialogs.last() {
        ctx.memory_mut(|m| m.set_modal_layer(top));
    } else if let Some(id) = back_to
        && widget(ctx, id).is_some()
    {
        ctx.memory_mut(|m| {
            m.request_focus(id);
            m.move_focus(FocusDirection::None);
        });
    }
}

/// Right arrow expands the focused tree row when it is collapsed, Left arrow collapses it when
/// it is open (Desktop's pane navigation); true when the row toggles. The arrow does not also
/// move the focus.
pub fn tree_toggle(ui: &egui::Ui, resp: &egui::Response, open: bool) -> bool {
    if !resp.has_focus() {
        return false;
    }
    let key = if open { Key::ArrowLeft } else { Key::ArrowRight };
    let hit = ui.input(|i| i.modifiers.is_none() && i.key_pressed(key));
    if hit {
        ui.ctx().memory_mut(|m| m.move_focus(FocusDirection::None));
    }
    hit
}

/// The focus moved by the keyboard to a control its list or its dialog has scrolled past: the next
/// frame scrolls to it, so that the ring is in sight.
fn in_sight(app: &mut App, ctx: &Context) {
    let now = ctx.memory(|m| m.focused());
    if !app.keyboard.keyboard || now == app.keyboard.last_focus {
        return;
    }
    let cut = now
        .and_then(|id| ctx.viewport(|v| v.this_pass.widgets.get(id).map(|w| (w.rect, w.interact_rect))))
        .is_some_and(|(all, shown)| shown.height() < all.height() - 1.0 || shown.width() < all.width() - 1.0);
    if cut {
        app.keyboard.reveal = now;
        ctx.request_repaint();
    }
}

/// The focus ring: 2 px in the `focus` token around the control focused from the keyboard.
fn ring(app: &App, ctx: &Context) {
    if !app.keyboard.keyboard {
        return;
    }
    let Some(id) = ctx.memory(|m| m.focused()) else {
        return;
    };
    let Some((layer, r)) = widget(ctx, id) else {
        return;
    };
    let r = ctx.layer_transform_to_global(layer).map_or(r, |t| t.mul_rect(r));
    let t = Tokens::of(app.prefs.theme);
    let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("bicraft-focus-ring")));
    painter.rect_stroke(
        r.expand(1.0),
        egui::CornerRadius::same(4),
        Stroke::new(2.0, t.focus),
        StrokeKind::Outside,
    );
}

/// The control focused after the last frame, for tests: its layer and rectangle.
#[cfg(test)]
pub(crate) fn focused(ctx: &Context) -> Option<(LayerId, Rect)> {
    let id = ctx.memory(|m| m.focused())?;
    ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| (w.layer_id, w.interact_rect)))
}

/// The sections drawn in the last frame, for tests.
#[cfg(test)]
pub(crate) fn sections(app: &App) -> Vec<(Section, Rect)> {
    app.keyboard.sections.iter().map(|&(s, _, r)| (s, r)).collect()
}
