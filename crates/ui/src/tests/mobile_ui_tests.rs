//! The mobile layout view (`mobile.rs`) on an engine session: View › Mobile layout shows the
//! phone canvas and the Page visuals pane; a visual dragged or double-clicked there lands on the
//! phone canvas; a drag moves it and a handle resizes it (on Desktop's 18 x 20 grid with Snap to
//! grid on), one undo step each,
//! the desktop layout untouched; Delete and the X take it off; the Format pane formats the phone
//! only; a narrow window reads the phone layout when its preference is on; a table's cells are
//! selected and copied there as on the report canvas.

use std::path::Path;

use egui::accesskit::Role;
use egui::{Key, Modifiers, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::canvas_ui_tests::{count, drag, drag_with, key, open, session, undo};
use super::harness;
use crate::App;
use crate::canvas::Handle;
use crate::mobile::{self, PHONE_W};
use crate::shell::Caps;

/// The canvas tests' page (a card, a chart, a slicer), the card on the phone canvas at
/// (0, 0, 200, 200) when `placed`.
fn app_with(placed: bool, size: (f32, f32)) -> Harness<'static, App> {
    let make = move || {
        let mut s = session(true);
        if placed {
            let page = s.report.as_ref().unwrap().pages[0].name.clone();
            let card = s.report.as_ref().unwrap().pages[0]
                .visuals
                .iter()
                .find(|v| v.visual_type.as_deref() == Some("card"))
                .unwrap()
                .name
                .clone();
            s.execute(
                "visual.mobile",
                &json!({"page": page, "visual": card, "x": 0, "y": 0, "width": 200, "height": 200}),
            )
            .unwrap();
            s.dirty = false;
            s.report_dirty = false;
        }
        s
    };
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, size);
    open(&mut h);
    h
}

/// The window with View › Mobile layout on (by its ribbon button).
fn mobile_app(placed: bool) -> Harness<'static, App> {
    let mut h = app_with(placed, (1400.0, 900.0));
    h.get_by_role_and_label(Role::Tab, "View").click();
    steps(&mut h, 3);
    h.get_by_role_and_label(Role::Button, "Mobile layout").click();
    steps(&mut h, 6);
    assert!(h.state().mobile.on);
    h
}

/// The real snapshot's entry of the visual of type `ty` on the first page.
fn entry(app: &App, ty: &str) -> Value {
    app.loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] == ty)
        .unwrap_or_else(|| panic!("no {ty}"))
        .clone()
}

fn name(app: &App, ty: &str) -> String {
    entry(app, ty)["name"].as_str().unwrap().to_string()
}

fn rect(v: &Value) -> Rect {
    let n = |k: &str| v[k].as_f64().unwrap() as f32;
    Rect::from_min_size(pos2(n("x"), n("y")), vec2(n("width"), n("height")))
}

/// The phone-canvas rectangle of the visual of type `ty` (`None`: not on it).
fn phone_rect(app: &App, ty: &str) -> Option<Rect> {
    let e = entry(app, ty);
    e.get("mobile").filter(|m| m.is_object()).map(rect)
}

/// The screen point of phone point `p`.
fn screen(app: &App, p: Pos2) -> Pos2 {
    let pl = app.placed.unwrap();
    pl.rect.min + p.to_vec2() * pl.zoom
}

#[test]
fn view_mobile_layout_shows_the_phone_canvas_and_the_page_visuals() {
    let mut h = mobile_app(true);
    assert!(mobile::drawn(h.state()));
    let pl = h.state().placed.unwrap();
    assert!(
        (pl.rect.width() / pl.zoom - 324.0).abs() < 0.5,
        "the canvas is Desktop's phone width, 324: {:?} at {}",
        pl.rect,
        pl.zoom
    );
    // Desktop's phone canvas scrolls to 3600 (Power BI Desktop 2.159.1231.0, docs/gaps.md G72)
    assert!(
        pl.rect.height() / pl.zoom >= 3600.0 - 0.5,
        "the phone canvas is 3600 high: {:?} at {}",
        pl.rect,
        pl.zoom
    );
    assert!(pl.rect.height() > pl.rect.width(), "portrait");
    // the Page visuals pane lists every visual with its appearance; the card is on the phone
    h.get_by_label("Page visuals");
    h.get_by_label("Card (shown, On phone)");
    h.get_by_label("Slicer (shown)");
    // off again: the page itself
    h.get_by_role_and_label(Role::Button, "Mobile layout").click();
    steps(&mut h, 4);
    assert!(!mobile::drawn(h.state()));
    let pl = h.state().placed.unwrap();
    assert!(pl.rect.width() > pl.rect.height(), "the desktop page again");
}

#[test]
fn a_visual_dragged_from_page_visuals_lands_on_the_phone_on_the_grid() {
    let mut h = mobile_app(false);
    let slicer = name(h.state(), "slicer");
    let from = h.get_by_label("Slicer (shown)").rect().center();
    let to = screen(h.state(), pos2(37.0, 61.0));
    drag(&mut h, from, to, Modifiers::NONE);
    steps(&mut h, 4);
    assert_eq!(count(&h, "visual.mobile"), 1, "one command");
    let r = phone_rect(h.state(), "slicer").expect("placed");
    assert_eq!(r.min.x % 18.0, 0.0, "{r:?} on Desktop's 18-wide grid columns");
    assert_eq!(r.min.y % 20.0, 0.0, "{r:?} on Desktop's 20-high grid rows");
    assert_eq!(r.width() % 18.0, 0.0, "{r:?} a whole number of columns");
    assert!(r.width() <= PHONE_W);
    // the desktop layout is the visual's own still
    assert_eq!(
        rect(&entry(h.state(), "slicer")),
        Rect::from_min_size(pos2(100.0, 420.0), vec2(250.0, 200.0))
    );
    assert_eq!(
        h.state().cmd.visual.as_ref().map(|v| v.visual.clone()),
        Some(slicer)
    );
    // a double click places the next one under it
    let row = h.get_by_label("Card (shown)").rect().center();
    // a harness step is 0.25 s: a person's quick double click
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    h.hover_at(row);
    h.step();
    for _ in 0..2 {
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: row,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        h.step();
    }
    steps(&mut h, 4);
    let c = phone_rect(h.state(), "card").expect("the double-clicked card is placed");
    assert!(c.min.y >= r.max.y, "under the slicer: {c:?} {r:?}");
    undo(&mut h);
    assert!(phone_rect(h.state(), "card").is_none(), "one undo step");
}

#[test]
fn a_drag_moves_and_a_handle_resizes_on_the_phone_snapped_in_one_step() {
    let mut h = mobile_app(true);
    h.state_mut().prefs.snap_grid = true;
    let card = name(h.state(), "card");
    let desk = rect(&entry(h.state(), "card"));
    let r0 = phone_rect(h.state(), "card").unwrap();
    let z = h.state().placed.unwrap().zoom;
    let from = screen(h.state(), r0.center());
    drag(&mut h, from, from + vec2(13.0, 21.0) * z, Modifiers::NONE);
    assert_eq!(count(&h, "visual.mobile"), 1);
    let r = phone_rect(h.state(), "card").unwrap();
    assert_eq!(r.size(), r0.size());
    assert_eq!(
        (r.min.x % 18.0, r.min.y % 20.0),
        (0.0, 0.0),
        "{r:?} on the 18 x 20 grid"
    );
    assert_ne!(r, r0, "moved");
    assert_eq!(rect(&entry(h.state(), "card")), desk, "the desktop layout stays");
    assert_eq!(
        h.state().cmd.visual.as_ref().map(|v| v.visual.clone()),
        Some(card)
    );
    undo(&mut h);
    assert_eq!(phone_rect(h.state(), "card").unwrap(), r0, "one undo step");
    // the bottom-right handle; Alt: no snapping, the exact distance
    let from = screen(h.state(), Handle::SE.pos(r0));
    let mut ghost = None;
    drag_with(&mut h, from, from - vec2(40.0, 30.0) * z, Modifiers::ALT, |h| {
        ghost = h.state().canvas.gesture.as_ref().map(|g| g.now.clone());
    });
    assert!(ghost.is_some(), "the phone canvas's own gesture");
    let r = phone_rect(h.state(), "card").unwrap();
    assert_eq!(r, Rect::from_min_size(r0.min, r0.size() - vec2(40.0, 30.0)));
    assert_eq!(count(&h, "visual.move"), 0, "the desktop layout is never moved");
    // an arrow nudges on the phone
    key(&mut h, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(phone_rect(h.state(), "card").unwrap().min.x, r0.min.x + 1.0);
}

/// Power BI Desktop 2.160.1151.0's phone canvas (docs/dev/interface.md "Mobile layout", G72): moves
/// are free while View › Snap to grid is off; with it on, a move puts the corner on the nearest
/// grid lines and keeps the size, stopping at the last grid line that keeps the visual inside the
/// phone, and a resize puts the corner and the size on the grid.
#[test]
fn the_phone_canvas_follows_snap_to_grid_as_desktop_does() {
    let mut h = mobile_app(true);
    h.state_mut().prefs.hide_guides = true;
    h.state_mut().prefs.snap_grid = false;
    let z = h.state().placed.unwrap().zoom;
    let r0 = phone_rect(h.state(), "card").unwrap();
    assert_eq!(r0, Rect::from_min_size(Pos2::ZERO, vec2(200.0, 200.0)));
    let from = screen(h.state(), r0.center());
    drag(&mut h, from, from + vec2(13.0, 21.0) * z, Modifiers::NONE);
    let r = phone_rect(h.state(), "card").unwrap();
    assert_eq!(r.min, pos2(13.0, 21.0), "free while Snap to grid is off");
    // on the grid: the corner to the nearest lines, the size kept
    h.state_mut().prefs.snap_grid = true;
    let from = screen(h.state(), r.center());
    drag(&mut h, from, from + vec2(3.0, 28.0) * z, Modifiers::NONE);
    let r = phone_rect(h.state(), "card").unwrap();
    assert_eq!(r, Rect::from_min_size(pos2(18.0, 40.0), r0.size()));
    // past the right edge: the last grid line inside (324 - 200 = 124, so 108)
    let from = screen(h.state(), r.center());
    drag(&mut h, from, from + vec2(300.0, 0.0) * z, Modifiers::NONE);
    let r = phone_rect(h.state(), "card").unwrap();
    assert_eq!(r.min.x, 108.0, "{r:?}");
    assert!(r.max.x <= PHONE_W);
    // a resize from off the grid: the corner and the size go to the grid
    h.state_mut().prefs.snap_grid = false;
    let from = screen(h.state(), r.center());
    drag(&mut h, from, from - vec2(95.0, 0.0) * z, Modifiers::NONE);
    let r = phone_rect(h.state(), "card").unwrap();
    assert_eq!(r.min.x, 13.0);
    h.state_mut().prefs.snap_grid = true;
    let from = screen(h.state(), Handle::SE.pos(r));
    drag(&mut h, from, from + vec2(5.0, 7.0) * z, Modifiers::NONE);
    let r = phone_rect(h.state(), "card").unwrap();
    assert_eq!(
        r,
        Rect::from_min_size(pos2(18.0, 40.0), vec2(198.0, 200.0)),
        "{r:?}"
    );
}

#[test]
fn delete_and_the_x_take_a_visual_off_the_phone_only() {
    let mut h = mobile_app(true);
    let r0 = phone_rect(h.state(), "card").unwrap();
    let at = screen(h.state(), r0.center());
    super::canvas_ui_tests::click_with(&mut h, at, Modifiers::NONE);
    assert!(h.state().cmd.visual.is_some());
    key(&mut h, Key::Delete, Modifiers::NONE);
    steps(&mut h, 3);
    assert!(phone_rect(h.state(), "card").is_none(), "off the phone canvas");
    assert_eq!(count(&h, "visual.remove"), 0);
    entry(h.state(), "card");
    undo(&mut h);
    assert_eq!(phone_rect(h.state(), "card"), Some(r0));
    // the X at its top right
    let at = screen(h.state(), r0.center());
    super::canvas_ui_tests::click_with(&mut h, at, Modifiers::NONE);
    h.get_by_label("Remove from mobile layout").click();
    steps(&mut h, 4);
    assert!(phone_rect(h.state(), "card").is_none());
    entry(h.state(), "card");
}

#[test]
fn the_format_pane_formats_the_phone_only() {
    let mut h = mobile_app(true);
    let r0 = phone_rect(h.state(), "card").unwrap();
    let at = screen(h.state(), r0.center());
    super::canvas_ui_tests::click_with(&mut h, at, Modifiers::NONE);
    h.get_by_role_and_label(Role::Tab, "Format visual").click();
    steps(&mut h, 3);
    h.get_by_label("General cards").click();
    steps(&mut h, 6);
    h.get_by_label("Mobile layout: these settings apply to the phone only.");
    let read = h
        .state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == "visual.props")
        .expect("props read")
        .params
        .clone();
    assert_eq!(read["layout"], "mobile");
    h.get_by_role_and_label(Role::CheckBox, "Title").click();
    steps(&mut h, 6);
    let edits: Vec<_> = h
        .state()
        .sent
        .iter()
        .filter(|c| c.id != "visual.props")
        .map(|c| (c.id, c.params.clone()))
        .collect();
    assert_eq!(
        edits.last().map(|e| e.0),
        Some("visual.mobile_format"),
        "the phone's own formatting: {edits:?}"
    );
    assert_eq!(count(&h, "visual.set_title") + count(&h, "visual.format"), 0);
    let e = entry(h.state(), "card");
    assert_eq!(e["mobile"]["formatted"], true, "{e}");
    assert_ne!(
        e["mobile"]["format"]["title"]["show"], e["format"]["title"]["show"],
        "the phone's title differs from the desktop's: {e}"
    );
    // Clear mobile formatting puts it back
    h.get_by_label("Clear mobile formatting").click();
    steps(&mut h, 6);
    assert_eq!(entry(h.state(), "card")["mobile"]["formatted"], false);
}

#[test]
fn a_narrow_window_reads_the_phone_layout_when_asked() {
    let mut h = app_with(true, (560.0, 900.0));
    {
        let p = &mut h.state_mut().prefs.panes;
        p.data = false;
        p.build = false;
        p.filters = false;
    }
    steps(&mut h, 4);
    assert!(!mobile::drawn(h.state()), "off by default");
    h.state_mut().prefs.mobile_narrow = true;
    steps(&mut h, 4);
    assert!(mobile::drawn(h.state()), "a narrow window reads the phone layout");
    assert!(!mobile::editing(h.state()));
    let pl = h.state().placed.unwrap();
    assert!(pl.rect.width() > PHONE_W, "it fills the width: {:?}", pl.rect);
    // nothing is edited there: a drag moves nothing
    let from = pl.rect.min + vec2(100.0, 100.0);
    drag(&mut h, from, from + vec2(40.0, 40.0), Modifiers::ALT);
    assert_eq!(count(&h, "visual.mobile") + count(&h, "visual.move"), 0);
}

/// The phone rectangles of every visual on the phone canvas, by name.
fn placed(app: &App) -> Vec<(String, Rect)> {
    app.loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| {
            let m = v.get("mobile").filter(|m| m.is_object())?;
            Some((v["name"].as_str()?.to_string(), rect(m)))
        })
        .collect()
}

#[test]
fn auto_create_and_remove_all_lay_out_and_empty_the_phone_in_one_step_each() {
    let mut h = mobile_app(true);
    let before = placed(h.state());
    h.get_by_role_and_label(Role::Button, "Auto-create").click();
    steps(&mut h, 6);
    assert_eq!(count(&h, "visual.mobile_auto"), 1, "one command");
    let all = placed(h.state());
    assert_eq!(all.len(), 3, "the card, the chart and the slicer: {all:?}");
    for (i, (a, ra)) in all.iter().enumerate() {
        assert!(
            ra.min.x >= 0.0 && ra.max.x <= PHONE_W,
            "{a} inside the phone: {ra:?}"
        );
        for (b, rb) in all.iter().skip(i + 1) {
            assert!(!ra.intersects(rb.shrink(0.01)), "{a} {ra:?} overlaps {b} {rb:?}");
        }
    }
    undo(&mut h);
    assert_eq!(placed(h.state()), before, "one undo step");
    // Remove all, next to it; the visuals stay on the page
    h.get_by_role_and_label(Role::Button, "Auto-create").click();
    steps(&mut h, 6);
    h.get_by_role_and_label(Role::Button, "Remove all").click();
    steps(&mut h, 6);
    assert_eq!(count(&h, "visual.mobile_remove_all"), 1);
    assert!(placed(h.state()).is_empty(), "the layout is empty");
    entry(h.state(), "slicer");
    undo(&mut h);
    assert_eq!(placed(h.state()).len(), 3, "one undo step");
}

#[test]
fn copy_paste_and_duplicate_on_the_phone_keep_the_visual_on_its_page() {
    let mut h = mobile_app(true);
    let card = name(h.state(), "card");
    let r0 = phone_rect(h.state(), "card").unwrap();
    let at = screen(h.state(), r0.center());
    super::canvas_ui_tests::click_with(&mut h, at, Modifiers::NONE);
    h.event(egui::Event::Copy);
    steps(&mut h, 4);
    assert_eq!(count(&h, "visual.copy"), 1);
    // Ctrl+V with no paste event: the in-app clipboard, onto the phone canvas too
    key(&mut h, Key::V, Modifiers::COMMAND);
    steps(&mut h, 6);
    let paste = h
        .state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == "visual.paste")
        .expect("pasted");
    assert_eq!(paste.params["mobile"], true);
    let after = placed(h.state());
    assert_eq!(after.len(), 2, "the copy is on the phone too: {after:?}");
    let (copy, rc) = after.iter().find(|(n, _)| *n != card).cloned().unwrap();
    assert_ne!(rc.min, r0.min, "not on top of the original");
    assert!(rc.max.x <= PHONE_W);
    // Ctrl+D duplicates the selected copy on the phone canvas
    key(&mut h, Key::D, Modifiers::COMMAND);
    steps(&mut h, 4);
    let dup = h
        .state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == "visual.duplicate")
        .expect("duplicated");
    assert_eq!(dup.params["mobile"], true);
    assert_eq!(placed(h.state()).len(), 3);
    undo(&mut h);
    assert_eq!(placed(h.state()).len(), 2, "one undo step");
    assert!(placed(h.state()).iter().any(|(n, _)| *n == copy));
    // Ctrl+G is the desktop layout's: a note, nothing sent
    key(&mut h, Key::G, Modifiers::COMMAND);
    assert!(h.state().status.contains("stands alone"), "{}", h.state().status);
    assert_eq!(count(&h, "visual.group"), 0);
}

/// G72: Ctrl+X takes a visual off the phone, not off the page; Ctrl+V puts it back where it was.
#[test]
fn a_visual_cut_from_the_phone_stays_on_the_page_and_is_pasted_back() {
    let mut h = mobile_app(true);
    let card = name(h.state(), "card");
    let r0 = phone_rect(h.state(), "card").unwrap();
    let visuals = |h: &Harness<'_, App>| {
        let snap = &h.state().loaded.as_ref().unwrap().snap;
        snap["report"]["pages"][0]["visuals"].as_array().unwrap().len()
    };
    let before = visuals(&h);
    let at = screen(h.state(), r0.center());
    super::canvas_ui_tests::click_with(&mut h, at, Modifiers::NONE);
    h.event(egui::Event::Cut);
    steps(&mut h, 6);
    assert!(placed(h.state()).is_empty(), "off the phone");
    assert_eq!(
        (visuals(&h), count(&h, "visual.cut")),
        (before, 0),
        "still on the page"
    );
    key(&mut h, Key::V, Modifiers::COMMAND);
    steps(&mut h, 6);
    assert_eq!(
        placed(h.state()),
        vec![(card, r0)],
        "where it was, and no copy of it"
    );
    assert_eq!((visuals(&h), count(&h, "visual.paste")), (before, 0));
    // once back, the same clipboard makes a copy
    key(&mut h, Key::V, Modifiers::COMMAND);
    steps(&mut h, 6);
    assert_eq!((visuals(&h), placed(h.state()).len()), (before + 1, 2));
}

/// G72: the Tab order view of the Selection pane is the phone's while its layout is edited, and a
/// conditional format chosen there goes to the phone's formatting.
#[test]
fn the_phone_has_its_own_tab_order_and_conditional_formats() {
    let mut h = mobile_app(true);
    let (card, slicer) = (name(h.state(), "card"), name(h.state(), "slicer"));
    let page = h.state().page_names()[0].0.clone();
    mobile::send(
        h.state_mut(),
        json!({"page": page, "visual": slicer, "x": 0, "y": 300, "width": 200, "height": 100}),
    );
    steps(&mut h, 6);
    let order = |h: &Harness<'_, App>| -> Vec<String> {
        mobile::names(h.state())
            .unwrap()
            .into_iter()
            .map(str::to_string)
            .collect()
    };
    assert_eq!(order(&h), [card.clone(), slicer.clone()], "from top to bottom");
    crate::canvas::select(h.state_mut(), &page, std::slice::from_ref(&card));
    h.state_mut().prefs.panes.selection = true;
    h.state_mut().selection.tab_order = true;
    steps(&mut h, 4);
    h.get_by_label("Later in the tab order").click();
    steps(&mut h, 6);
    let sent = h
        .state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == "visual.tab_order")
        .unwrap();
    assert_eq!(sent.params["layout"], "mobile", "{}", sent.params);
    assert_eq!(
        sent.params["visuals"],
        json!([slicer, card]),
        "those on the phone alone"
    );
    assert_eq!(order(&h), [slicer, card.clone()], "as the Tab key goes there");

    let sel = h.state().cmd.visual.clone().unwrap();
    let rule = json!({"page": page, "visual": card, "target": "font_color",
                      "rule": {"rules": {"field": "[Total]", "cases": [{"op": ">", "value": 0, "color": "#FF0000"}]}}});
    crate::format_pane::send(
        h.state_mut(),
        &sel,
        None,
        Value::Null,
        crate::conditional_dialog::COMMAND,
        rule,
    );
    steps(&mut h, 6);
    assert_eq!(
        count(&h, crate::conditional_dialog::COMMAND),
        0,
        "{}",
        h.state().status
    );
    assert_eq!(count(&h, "visual.mobile_format"), 1, "{}", h.state().status);
    assert_eq!(
        entry(h.state(), "card")["mobile"]["formatted"],
        true,
        "{}",
        h.state().status
    );
}

/// The canvas tests' page with a table of Sales[Category] and [Total] (two rows) placed alone on
/// the phone canvas, View › Mobile layout on: the window and the table's name.
fn phone_table() -> (Harness<'static, App>, String) {
    let make = || {
        let mut s = session(true);
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let v = s
            .execute(
                "visual.add",
                &json!({"page": page, "visual_type": "tableEx", "x": 100, "y": 300, "width": 300, "height": 200,
                        "fields": [{"role": "Values", "field": "Sales[Category]"}, {"role": "Values", "field": "[Total]"}]}),
            )
            .unwrap()["visual"]
            .as_str()
            .unwrap()
            .to_string();
        s.execute(
            "visual.mobile",
            &json!({"page": page, "visual": v, "x": 0, "y": 0, "width": 288, "height": 200}),
        )
        .unwrap();
        s.dirty = false;
        s.report_dirty = false;
        s
    };
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    open(&mut h);
    h.get_by_role_and_label(Role::Tab, "View").click();
    steps(&mut h, 3);
    h.get_by_role_and_label(Role::Button, "Mobile layout").click();
    steps(&mut h, 6);
    assert!(mobile::drawn(h.state()));
    let table = name(h.state(), "tableEx");
    (h, table)
}

/// The screen centre of the phone table's body cell at `row`, `col`, as drawn.
fn cell_at(h: &Harness<'_, App>, table: &str, row: usize, col: usize) -> Pos2 {
    let (_, Ok(img)) = h.state().shown.as_ref().expect("a page is drawn") else {
        panic!("the page did not render");
    };
    let hit = img
        .hits
        .iter()
        .rev()
        .find(|x| {
            x.visual == table
                && x.cell
                    .as_ref()
                    .is_some_and(|c| c.row == Some(row) && c.col == col)
        })
        .unwrap_or_else(|| panic!("cell {row}, {col} is not drawn"));
    let (x, y, w, hh) = hit.shape.bounds();
    screen(h.state(), pos2(x + w / 2.0, y + hh / 2.0))
}

fn click_at(h: &mut Harness<'static, App>, pos: Pos2, button: egui::PointerButton, modifiers: Modifiers) {
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event_modifiers(
            egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            },
            modifiers,
        );
        h.step();
    }
    steps(h, 3);
}

/// The text the last frame put on the clipboard.
fn copied(h: &Harness<'_, App>) -> Option<String> {
    h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    })
}

/// The phone canvas's tables select cells as the report canvas's do (G190): a click and a
/// Shift+click select the cells between, the right-click menu's Copy selection and Copy value
/// copy them, and Shift and the arrows extend the selection from the cell focused from the
/// keyboard.
#[test]
fn the_phone_canvas_selects_and_copies_a_tables_cells() {
    let (mut h, table) = phone_table();
    let first = cell_at(&h, &table, 0, 0);
    click_at(&mut h, first, egui::PointerButton::Primary, Modifiers::NONE);
    let second = cell_at(&h, &table, 1, 1);
    click_at(&mut h, second, egui::PointerButton::Primary, Modifiers::SHIFT);
    assert_eq!(
        h.state().cells.as_ref().map(|s| s.cells.len()),
        Some(4),
        "two rows of two cells"
    );
    // the menu's Copy selection: both rows under the headers
    click_at(&mut h, second, egui::PointerButton::Secondary, Modifiers::NONE);
    h.get_by_label("Copy selection").click();
    h.step();
    let text = copied(&h).expect("the selection was copied");
    assert_eq!(text.lines().count(), 3, "{text:?}");
    assert!(text.contains('\t'), "{text:?}");
    steps(&mut h, 2);
    // Copy value: the cell right-clicked
    click_at(&mut h, first, egui::PointerButton::Secondary, Modifiers::NONE);
    h.get_by_label("Copy value").click();
    h.step();
    let value = copied(&h).expect("the value was copied");
    assert!(!value.is_empty() && !value.contains('\t'), "{value:?}");
    steps(&mut h, 2);
    // the keyboard: the table's first cell focused (Ctrl+Right), Shift+Down takes the next row
    click_at(&mut h, first, egui::PointerButton::Primary, Modifiers::NONE);
    key(&mut h, Key::ArrowRight, Modifiers::COMMAND);
    key(&mut h, Key::ArrowDown, Modifiers::SHIFT);
    let sel = h.state().cells.as_ref().expect("a selection from the keyboard");
    assert_eq!(sel.visual, table);
    assert_eq!(sel.cells.len(), 2, "{:?}", sel.cells);
    assert_eq!(
        phone_rect(h.state(), "tableEx").map(|r| r.min),
        Some(pos2(0.0, 0.0)),
        "not nudged"
    );
}

/// The phone layout read on a narrow window selects no visual: Shift and the arrows extend the
/// selection from the cell clicked.
#[test]
fn a_narrow_windows_table_extends_its_cells_from_the_keyboard() {
    let (mut h, table) = phone_table();
    h.state_mut().mobile.on = false;
    h.state_mut().prefs.mobile_narrow = true;
    {
        let p = &mut h.state_mut().prefs.panes;
        (p.data, p.build, p.filters) = (false, false, false);
    }
    h.set_size(vec2(560.0, 900.0));
    steps(&mut h, 6);
    assert!(mobile::drawn(h.state()) && !mobile::editing(h.state()));
    let first = cell_at(&h, &table, 0, 0);
    click_at(&mut h, first, egui::PointerButton::Primary, Modifiers::NONE);
    assert!(
        crate::canvas::selection(h.state()).is_empty(),
        "no visual selected"
    );
    key(&mut h, Key::ArrowDown, Modifiers::SHIFT);
    key(&mut h, Key::ArrowRight, Modifiers::SHIFT);
    let sel = h.state().cells.as_ref().expect("the selection");
    assert_eq!((sel.visual.as_str(), sel.cells.len()), (table.as_str(), 4));
}
