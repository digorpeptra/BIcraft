//! A snapshot that changes nothing on the page shown (G271): the data of the other pages, or what the checks of
//! the file found, come after the page's own. The page drawn, and on a phone its layout and its sharp pieces, are
//! then those of the new snapshot too: nothing is drawn again, and the thread that draws, the window's own in the
//! browser, stays free.
//!
//! Role: compare report page (ui)

use serde_json::Value;

use crate::App;
use crate::source::Loaded;

/// What of a snapshot no page is drawn from: what the checks found, the last command, how the report opened.
const ASIDE: [&str; 4] = ["validation", "last_command", "last_state", "recovery"];

/// Whether `a` and `b` hold the same but for the members `same` answers for by name.
fn alike(a: &Value, b: &Value, same: &dyn Fn(&str, &Value, &Value) -> Option<bool>) -> bool {
    let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
        return a == b;
    };
    let nothing = Value::Null;
    a.iter()
        .map(|(k, x)| (k, x, b.get(k).unwrap_or(&nothing)))
        .chain(
            b.iter()
                .filter(|(k, _)| !a.contains_key(*k))
                .map(|(k, y)| (k, &nothing, y)),
        )
        .all(|(k, x, y)| same(k, x, y).unwrap_or_else(|| x == y))
}

/// Whether lists `a` and `b` are as long and hold the same by `same`, given the place of each.
fn each(a: &Value, b: &Value, same: &dyn Fn(usize, &Value, &Value) -> bool) -> bool {
    match (a.as_array(), b.as_array()) {
        (Some(a), Some(b)) => {
            a.len() == b.len() && a.iter().zip(b).enumerate().all(|(i, (x, y))| same(i, x, y))
        }
        _ => a == b,
    }
}

/// Whether models `a` and `b` are the same but for what the checks said of their objects (`valid`), of which no page
/// is drawn. `deep`: how much further it looks inside.
fn same_model(a: &Value, b: &Value, deep: u32) -> bool {
    let Some(deep) = deep.checked_sub(1) else {
        return a == b;
    };
    match (a, b) {
        (Value::Array(_), Value::Array(_)) => each(a, b, &|_, x, y| same_model(x, y, deep)),
        (Value::Object(_), Value::Object(_)) => {
            alike(a, b, &|k, x, y| Some(k == "valid" || same_model(x, y, deep)))
        }
        _ => a == b,
    }
}

/// Whether page `page` is drawn alike from `old` and from `new`.
fn drawn_alike(old: &Value, new: &Value, page: usize) -> bool {
    // (the marks of what the checks found are the window's, over the page)
    let visual = |_: usize, x: &Value, y: &Value| alike(x, y, &|k, _, _| (k == "issues").then_some(true));
    let of_page = |i: usize, x: &Value, y: &Value| {
        alike(x, y, &|k, x, y| match k {
            "issues" => Some(true),
            "visuals" if i != page => Some(true),
            "visuals" => Some(each(x, y, &visual)),
            _ => None,
        })
    };
    let report = |x: &Value, y: &Value| alike(x, y, &|k, x, y| (k == "pages").then(|| each(x, y, &of_page)));
    alike(old, new, &|k, x, y| match k {
        "report" => Some(report(x, y)),
        "model" => Some(same_model(x, y, 8)),
        k if ASIDE.contains(&k) => Some(true),
        _ => None,
    })
}

/// The snapshot `new` takes the place of the one loaded: what is drawn of the page shown becomes its own, when
/// the page is the same.
pub(crate) fn keep(app: &mut App, new: &Loaded) {
    let page = app.active_page();
    let Some(old) = &app.loaded else { return };
    let drawn = app
        .shown
        .as_ref()
        .is_some_and(|(k, r)| k.seq == old.seq && k.page == page && r.is_ok());
    if !drawn || app.playing() || app.shell.view_only || crate::canvas::moving(app) {
        return;
    }
    let images =
        old.assets.len() == new.assets.len() && old.assets.keys().all(|k| new.assets.contains_key(k));
    // (the page the new snapshot opens on is the one shown)
    let there = old.snap.pointer("/report/active_page") == new.snap.pointer("/report/active_page");
    if !images || !there || !drawn_alike(&old.snap, &new.snap, page) {
        return;
    }
    let (was, now) = (old.seq, new.seq);
    if let Some(p) = &mut app.pages {
        p.renumber(page, was, now);
    }
    for key in [
        app.shown.as_mut().map(|(k, _)| k),
        app.texture.as_mut().map(|(k, _)| k),
        app.phone.tiles.key_mut(),
        app.near.key_mut(),
    ]
    .into_iter()
    .flatten()
    .filter(|k| k.page == page && k.seq == was)
    {
        key.seq = now;
    }
    app.mobile.renumber(was, now);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_what_the_page_is_drawn_from_makes_it_another() {
        let visual = |data: u32| json!({"name": "v", "issues": [], "data": {"rows": [[data]]}});
        let snap = json!({
            "revision": 1,
            "model": {"culture": "fr-FR", "tables": [{"name": "T", "measures": [{"name": "M", "valid": null}]}]}, "validation": null,
            "report": {"theme": {"name": "t"}, "pages": [
                {"name": "a", "width": 10, "visuals": [visual(1)]},
                {"name": "b", "width": 10, "visuals": [visual(2)]}]}
        });
        let with = |at: &str, v: Value| {
            let mut s = snap.clone();
            *s.pointer_mut(at).unwrap() = v;
            s
        };
        for (at, v) in [
            ("/validation", json!({"report": {"errors": 3}})),
            ("/report/pages/1/visuals/0/data", json!({"rows": [[9]]})),
            ("/report/pages/0/visuals/0/issues", json!([{"text": "x"}])),
            ("/model/tables/0/measures/0/valid", json!(true)),
        ] {
            assert!(drawn_alike(&snap, &with(at, v), 0), "{at}");
        }
        for (at, v) in [
            ("/report/pages/0/visuals/0/data", json!({"rows": [[9]]})),
            ("/report/pages/1/name", json!("c")),
            ("/report/pages/0/width", json!(11)),
            ("/report/pages", json!([snap["report"]["pages"][0]])),
            ("/report/theme/name", json!("u")),
            ("/model/culture", json!("en-US")),
            ("/model/tables/0/measures/0/name", json!("N")),
            ("/revision", json!(2)),
        ] {
            assert!(!drawn_alike(&snap, &with(at, v), 0), "{at}");
        }
        // a member that comes or goes
        let mut more = snap.clone();
        more["report"]["pages"][0]["visuals"][0]["bound_pending"] = json!(true);
        assert!(!drawn_alike(&snap, &more, 0) && !drawn_alike(&more, &snap, 0));
    }
}
