//! Every dialog from the keyboard: opened with the focus on a ribbon button, it takes the focus;
//! Tab visits its controls in reading order, reaches each of them and comes round without leaving
//! it; Escape closes it and the button has the focus again.
//! Role: check dialog keyboard (ui)

use egui::{Event, Id, Key, Modifiers, Order, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::backstage_tests::steps;
use super::dialog_footer_ui_tests::{dialogs, reset, shop};
use super::shop_snapshot;
use crate::App;

fn press(h: &mut Harness<'_, App>, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        h.event_modifiers(
            Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            },
            modifiers,
        );
    }
    steps(h, 3);
}

/// The focused control, its rectangle, and whether it is in a dialog.
fn focus(h: &Harness<'_, App>) -> Option<(Id, Rect, bool)> {
    let id = h.ctx.memory(|m| m.focused())?;
    h.ctx.viewport(|v| {
        v.prev_pass
            .widgets
            .get(id)
            .map(|w| (w.id, w.rect, w.layer_id.order != Order::Background))
    })
}

/// Escape with a list open in a dialog closes the list alone.
#[test]
fn escape_closes_the_top_layer_first() {
    let mut h = shop("en-US", &shop_snapshot(), (1440.0, 860.0));
    let d = dialogs().into_iter().find(|d| d.name == "Page format").unwrap();
    (d.open)(h.state_mut());
    steps(&mut h, 8);
    let list = h
        .get_by_role_and_label(egui::Role::ComboBox, "Vertical alignment")
        .rect();
    super::click(&mut h, list.center());
    steps(&mut h, 3);
    assert!(egui::Popup::is_any_open(&h.ctx), "the list is open");
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert!(!egui::Popup::is_any_open(&h.ctx), "Escape closes the list");
    assert!(h.state().cmd.rich.page_format.is_some(), "the dialog stays");
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().cmd.rich.page_format.is_none(), "then the dialog");
}

/// Where control `id` is now: a list may have scrolled to show it.
fn rect_of(h: &Harness<'_, App>, id: Id) -> Option<Rect> {
    h.ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.rect))
}

/// Whether `r` is in a dialog's title bar: its close button, after the footer in the Tab order.
fn in_title(h: &Harness<'_, App>, r: Rect) -> bool {
    h.ctx
        .layer_id_at(r.center())
        .and_then(|l| h.ctx.memory(|m| m.area_rect(l.id)))
        .is_some_and(|w| r.center().y < w.top() + 34.0)
}

/// What is wrong with the way from `a` to `b`: back up in the same column, or back along a row.
fn backwards(a: Rect, b: Rect) -> bool {
    let row = a.y_range().intersection(b.y_range()).span() > 0.5 * a.height().min(b.height());
    let column = a.x_range().intersection(b.x_range()).span() > 0.0;
    if row {
        b.right() <= a.left() + 1.0
    } else {
        b.bottom() <= a.top() + 1.0 && (column || b.right() <= a.left())
    }
}

#[test]
fn every_dialog_works_from_the_keyboard() {
    let loaded = shop_snapshot();
    let mut h = shop("en-US", &loaded, (1440.0, 860.0));
    let mut wrong = Vec::new();
    let mut visited = 0;
    for d in dialogs() {
        // the focus on a control of the window, as when a ribbon button opens the dialog
        press(&mut h, Key::F6, Modifiers::CTRL);
        let Some((opener, _, false)) = focus(&h) else {
            panic!("no control focused before {}", d.name);
        };
        (d.open)(h.state_mut());
        steps(&mut h, 8);
        let Some((first, _, true)) = focus(&h) else {
            wrong.push(format!("{}: opened without the focus", d.name));
            reset(&mut h, &loaded);
            continue;
        };
        let mut prev = first;
        let mut round = false;
        for _ in 0..200 {
            press(&mut h, Key::Tab, Modifiers::NONE);
            // where it is now: the list may have scrolled to show the next one
            let before = rect_of(&h, prev);
            match focus(&h) {
                Some((id, _, true)) if id == first => {
                    round = true;
                    break;
                }
                Some((id, r, true)) => {
                    visited += 1;
                    let shown = h
                        .ctx
                        .viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.interact_rect.height()));
                    if shown.is_some_and(|x| x < r.height().min(200.0) - 2.0) {
                        wrong.push(format!("{}: the focus is out of sight at {r:?}", d.name));
                    }
                    if let Some(b) = before.filter(|b| backwards(*b, r) && !in_title(&h, r)) {
                        wrong.push(format!("{}: Tab goes back from {b:?} to {r:?}", d.name));
                    }
                    prev = id;
                }
                other => {
                    wrong.push(format!("{}: Tab left the dialog: {other:?}", d.name));
                    break;
                }
            }
        }
        if !round {
            wrong.push(format!("{}: Tab never came round", d.name));
        }
        // a list or a tip Tab opened takes the first Escape
        for _ in 0..2 {
            if h.state().keyboard.in_dialog() {
                press(&mut h, Key::Escape, Modifiers::NONE);
                steps(&mut h, 2);
            }
        }
        if h.state().keyboard.in_dialog() {
            wrong.push(format!("{}: Escape does not close it", d.name));
        } else if rect_of(&h, opener).is_some() && focus(&h).map(|f| f.0) != Some(opener) {
            wrong.push(format!("{}: closed, the focus is on {:?}", d.name, focus(&h)));
        }
        reset(&mut h, &loaded);
    }
    assert!(visited > 200, "only {visited} controls visited");
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}
