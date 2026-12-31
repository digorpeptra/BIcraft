//! The page a viewer that cannot click shows ([`crate::shell::Shell::view_only`]): the session's
//! active page, which an agent or an editor moves, until the reader turns the pages; then their
//! own page, kept in the window, and Follow active page goes back to the session's.
//! Role: navigate page (ui)

use std::sync::Arc;

use egui::Ui;
use serde_json::Value;

use crate::App;
use crate::i18n::Lang;
use crate::source::Loaded;
use crate::widgets;

/// The reader's own page in a document.
#[derive(Debug, Default)]
pub struct Follow {
    /// The page the reader turned to; `None`: the session's active page is followed.
    own: Option<String>,
    /// The session's active page.
    active: Option<Value>,
}

/// The session's active page in `snap`.
pub(crate) const ACTIVE: &str = "/report/active_page";

/// Before snapshot `l` is shown: the reader's own page stays, while the report has it.
pub fn keep(app: &mut App, l: &mut Loaded) {
    if !app.shell.view_only {
        return;
    }
    let f = &mut app.cmd.follow;
    f.active = l.snap.pointer(ACTIVE).cloned();
    let Some(own) = f.own.clone() else { return };
    if has(&l.snap, &own) {
        show(l, Value::from(own));
    } else {
        f.own = None;
    }
}

/// Whether the report of `snap` has page `name`.
pub(crate) fn has(snap: &Value, name: &str) -> bool {
    let pages = snap.pointer("/report/pages").and_then(Value::as_array);
    let is = |p: &Value| p.get("name").and_then(Value::as_str) == Some(name);
    pages.is_some_and(|a| a.iter().any(is))
}

/// Shows `page` in the window, whatever the session shows.
pub(crate) fn show(l: &mut Loaded, page: Value) {
    if l.snap.pointer(ACTIVE) != Some(&page)
        && let Some(at) = Arc::make_mut(&mut l.snap).pointer_mut(ACTIVE)
    {
        *at = page;
    }
}

/// An action of the page of a viewer that sends none: a page is turned in the window; anything
/// else is said not to be possible.
pub fn act(app: &mut App, action: &Value) {
    let page = action
        .get("page")
        .filter(|p| p.is_string() && action.get("action").and_then(Value::as_str) == Some("page"));
    match page {
        Some(p) => {
            let p = p.clone();
            let f = &mut app.cmd.follow;
            f.own = (f.active.as_ref() != Some(&p))
                .then(|| p.as_str().map(str::to_string))
                .flatten();
            if let Some(l) = &mut app.loaded {
                show(l, p);
            }
        }
        None => app.status = reason(app.lang).to_string(),
    }
}

/// Why nothing on the page can be clicked.
pub fn reason(l: Lang) -> &'static str {
    l.t(
        "This viewer only shows the report (it was started with --read-only)",
        "Cette visionneuse ne fait que montrer le rapport (lancée avec --read-only)",
    )
}

/// Follow active page, while the reader is on a page of their own.
pub fn button(app: &mut App, ui: &mut Ui) {
    if app.cmd.follow.own.is_none() {
        return;
    }
    let l = app.lang;
    let r = widgets::small_button(
        ui,
        crate::icons::Icon::Link,
        l.t("Follow active page", "Suivre la page active"),
        true,
        false,
    )
    .on_hover_text(l.t(
        "Show the page the session is on, and the next ones it goes to",
        "Afficher la page où en est la session, puis celles où elle ira",
    ));
    if r.clicked() {
        app.cmd.follow.own = None;
        if let (Some(l), Some(p)) = (&mut app.loaded, app.cmd.follow.active.clone()) {
            show(l, p);
        }
    }
}
