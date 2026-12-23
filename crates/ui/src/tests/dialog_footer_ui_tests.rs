//! Every dialog of the app ends in the same footer (docs/design.md §7): its buttons in sight under
//! the body, at the right, the primary button then Cancel (a manager's plain Close), in every
//! language, in a large and a small window.
//! Role: check dialog footer (ui)

use std::collections::BTreeSet;
use std::path::Path;

use egui::{Rect, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::{fixed, shop_snapshot};
use crate::App;
use crate::i18n::Lang;
use crate::ribbon::VisualSel;
use crate::shell::Caps;
use crate::source::Loaded;

/// A dialog: how to open it over the shop report, its primary button (`None`: a manager, whose
/// Close is its only footer button) and its Cancel.
struct Dlg {
    name: &'static str,
    open: fn(&mut App),
    primary: Option<fn(Lang) -> String>,
    cancel: fn(Lang) -> String,
}

fn cancel(l: Lang) -> String {
    l.t("Cancel", "Annuler").into()
}

fn close(l: Lang) -> String {
    l.t("Close", "Fermer").into()
}

fn ok(l: Lang) -> String {
    l.t("OK", "OK").into()
}

fn create(l: Lang) -> String {
    l.t("Create", "Créer").into()
}

/// The first visual of the first page, of type `ty`.
fn visual(app: &App, ty: &str) -> (VisualSel, Value) {
    let snap = &app.loaded.as_ref().unwrap().snap;
    let page = &snap["report"]["pages"][0];
    let v = page["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] == ty)
        .unwrap();
    let sel = VisualSel {
        page: page["name"].as_str().unwrap().into(),
        visual: v["name"].as_str().unwrap().into(),
    };
    (sel, v.clone())
}

fn select_chart(app: &mut App) -> VisualSel {
    let (sel, _) = visual(app, "clusteredColumnChart");
    app.cmd.visual = Some(sel.clone());
    sel
}

/// `snap` patched by `f`.
fn patch(app: &mut App, f: impl FnOnce(&mut Value)) {
    let mut snap = (*app.loaded.as_ref().unwrap().snap).clone();
    f(&mut snap);
    let assets = app.loaded.as_ref().unwrap().assets.clone();
    app.loaded = Some(Loaded {
        snap: std::sync::Arc::new(snap),
        assets,
        seq: 2,
    });
}

fn rich_page(app: &App) -> String {
    app.loaded.as_ref().unwrap().snap["report"]["pages"][0]["name"]
        .as_str()
        .unwrap()
        .into()
}

fn dialogs() -> Vec<Dlg> {
    let d = |name, open, primary: Option<fn(Lang) -> String>, cancel| Dlg {
        name,
        open,
        primary,
        cancel,
    };
    vec![
        d(
            "New date table",
            crate::date_table_dialog::open,
            Some(create),
            cancel,
        ),
        d(
            "Icons",
            |a| crate::icon_gallery::open(a, ""),
            Some(|l| l.t("Insert", "Insérer").into()),
            cancel,
        ),
        d(
            "Quick measures",
            |a| crate::quick_dialog::open(a, None),
            Some(ok),
            cancel,
        ),
        d(
            "New numeric range parameter",
            |a| crate::param_dialog::open(a, crate::param_dialog::Kind::WhatIf),
            Some(create),
            cancel,
        ),
        d(
            "New field parameter",
            |a| crate::param_dialog::open(a, crate::param_dialog::Kind::Fields),
            Some(create),
            cancel,
        ),
        d(
            "New folder",
            |a| {
                crate::folder_menu::run(
                    a,
                    crate::folder_menu::FolderAct::NewFolder("Sales".into(), "".into()),
                )
            },
            Some(create),
            cancel,
        ),
        d(
            "Visual calculations",
            |a| {
                let sel = select_chart(a);
                crate::viscalc_dialog::open(a, sel.page, sel.visual, None);
            },
            Some(|l| l.t("Apply", "Appliquer").into()),
            |l| l.t("Back to report", "Retour au rapport").into(),
        ),
        d(
            "Groups",
            |a| crate::group_dialog::open(a, "Sales", "Category"),
            Some(ok),
            cancel,
        ),
        d(
            "Find and replace in DAX",
            crate::bulk_dialog::open_replace,
            Some(|l| l.t("Apply", "Appliquer").into()),
            close,
        ),
        d(
            "New measures from a template",
            |a| crate::ribbon::invoke(a, crate::bulk_dialog::TEMPLATE, json!({})),
            Some(create),
            close,
        ),
        d(
            "Export translations",
            |a| crate::ribbon::invoke(a, crate::translations_dialog::EXPORT, json!({})),
            Some(|l| l.t("Export", "Exporter").into()),
            cancel,
        ),
        d(
            "Import translations",
            |a| crate::ribbon::invoke(a, crate::translations_dialog::IMPORT, json!({})),
            Some(|l| l.t("Apply", "Appliquer").into()),
            close,
        ),
        d(
            "Value styles",
            |a| crate::value_styles_dialog::open(a, "Sales", "Category"),
            Some(ok),
            cancel,
        ),
        d("View as roles", crate::view_as::open, Some(ok), cancel),
        d(
            "Embed tokens",
            |a| {
                patch(a, |s| {
                    s["view"]["embed_tokens"] = json!(true);
                    s["source"]["path"] = json!("reports/shop.pbip");
                });
                crate::embed_tokens::open(a);
            },
            Some(|l| l.t("Make a token", "Créer un jeton").into()),
            close,
        ),
        d(
            "Manage relationships",
            crate::relationships_dialog::open,
            None,
            close,
        ),
        d(
            "New relationship",
            |a| crate::ribbon::invoke(a, "relationship.add", json!({})),
            Some(ok),
            cancel,
        ),
        d(
            "Autodetect relationships",
            crate::autodetect::open,
            Some(|l| crate::tr!(l, "Add ({n})", "Ajouter ({n})", n = 0)),
            cancel,
        ),
        d("Edit parameters, none read", crate::param_edit::open, None, close),
        d(
            "Edit parameters",
            |a| {
                crate::param_edit::open(a);
                crate::param_edit::answer(
                    a,
                    Ok(json!({"parameters": (0..30).map(|i| json!({
                        "name": format!("Parameter {i}"), "type": "Text", "value": "x", "editable": true
                    })).collect::<Vec<_>>()})),
                );
            },
            Some(ok),
            cancel,
        ),
        d(
            "Manage security roles",
            |a| crate::roles_dialog::open(a, None),
            None,
            close,
        ),
        d(
            "Perspectives",
            |a| crate::perspective_dialog::open(a, None),
            Some(|l| l.t("Save the perspective", "Enregistrer la perspective").into()),
            close,
        ),
        d(
            "Customize theme",
            crate::theme_dialog::open,
            Some(|l| l.t("Apply", "Appliquer").into()),
            cancel,
        ),
        d(
            "Remove a custom visual",
            |a| crate::ribbon::invoke(a, crate::custom_visuals::REMOVE, json!({})),
            None,
            close,
        ),
        d(
            "Storage mode",
            |a| {
                a.cmd.storage = Some(crate::storage_ui::Confirm {
                    table: "Sales".into(),
                    candidates: (0..40).map(|i| format!("Table {i}")).collect(),
                    dual: true,
                });
            },
            Some(ok),
            cancel,
        ),
        d(
            "Incremental refresh",
            |a| crate::refresh_policy_dialog::open(a, "Sales"),
            Some(|l| l.t("Apply", "Appliquer").into()),
            cancel,
        ),
        d(
            "Manage aggregations",
            |a| crate::aggs_dialog::open(a, "Sales"),
            Some(|l| l.t("Apply all", "Tout appliquer").into()),
            cancel,
        ),
        d(
            "Get data",
            crate::get_data::open,
            Some(|l| l.t("Connect", "Se connecter").into()),
            cancel,
        ),
        d(
            "Get data, Navigator",
            |a| {
                crate::get_data::open(a);
                a.cmd.get_data.as_mut().unwrap().nav = Some(crate::get_data::Nav {
                    path: "sales.xlsx".into(),
                    data_root: String::new(),
                    items: Vec::new(),
                    checked: BTreeSet::new(),
                    selected: None,
                    preview: None,
                    search: String::new(),
                    connectors: Vec::new(),
                    expanded: BTreeSet::new(),
                    cube_source: Value::Null,
                    cubes: Default::default(),
                    focus_first: false,
                });
            },
            Some(|l| l.t("Load", "Charger").into()),
            cancel,
        ),
        d(
            "Options",
            |a| crate::options_dialog::open(a, crate::options_dialog::Page::GlobalDataLoad),
            Some(ok),
            cancel,
        ),
        d("Data source settings", crate::source_settings::open, None, close),
        d(
            "Enter data",
            crate::enter_data::open,
            Some(|l| l.t("Load", "Charger").into()),
            cancel,
        ),
        d(
            "Command form",
            |a| crate::form::open(a, "table.import", json!({})),
            Some(|l| l.t("Import", "Importer").into()),
            cancel,
        ),
        d(
            "Command answer",
            |a| {
                a.cmd.result = Some((
                    "about.licenses",
                    Some(Ok(json!({"lines": (0..200).collect::<Vec<_>>()}))),
                ))
            },
            None,
            close,
        ),
        d(
            "Connect to a server",
            |a| a.connect = Some(Default::default()),
            Some(|l| l.t("Connect", "Se connecter").into()),
            cancel,
        ),
        d(
            "Delete page",
            |a| {
                a.confirm = Some(crate::app::Confirm::DeletePage {
                    name: "p".into(),
                    label: "Page 1".into(),
                });
            },
            Some(|l| l.t("Delete", "Supprimer").into()),
            cancel,
        ),
        d(
            "Recover unsaved changes",
            |a| {
                patch(a, |s| {
                    s["recovery"] = json!({"offers": [{"id": "j1", "label": "shop.pbip", "edits": 3}]});
                });
            },
            Some(|l| l.t("Recover", "Récupérer").into()),
            |l| l.t("Later", "Plus tard").into(),
        ),
        d(
            "New project",
            |a| {
                let mut bs = crate::backstage::Backstage::new(crate::backstage::Page::Home);
                bs.new_name = Some("Report".into());
                a.backstage = Some(bs);
            },
            Some(create),
            cancel,
        ),
        d(
            "Keyboard shortcuts",
            |a| a.keyboard.shortcuts = Some(Default::default()),
            None,
            close,
        ),
        d("Insert a button", |a| a.cmd.rich.buttons = true, None, cancel),
        d(
            "Choose an image",
            |a| a.cmd.rich.choose_image = Some(crate::rich::ImageTarget::Insert),
            None,
            cancel,
        ),
        d(
            "Image",
            |a| {
                let sel = select_chart(a);
                a.cmd.rich.image = Some(crate::rich::ImageForm {
                    sel,
                    scaling: "normal".into(),
                });
            },
            Some(|l| l.t("Apply scaling", "Appliquer la mise à l'échelle").into()),
            cancel,
        ),
        d(
            "Action",
            |a| {
                let sel = select_chart(a);
                a.cmd.rich.action = Some(crate::rich::ActionForm {
                    sel,
                    visual_type: "actionButton".into(),
                    kind: "drillthrough".into(),
                    destination: String::new(),
                    bookmark: String::new(),
                    url: String::new(),
                    tooltip: String::new(),
                    fx: false,
                    field: String::new(),
                    enabled_tooltip: String::new(),
                    disabled_tooltip: String::new(),
                    state: "default".into(),
                    text: String::new(),
                    font_color: [0; 3],
                    fill: [255; 3],
                    fill_transparency: 0.0,
                    outline: true,
                    outline_color: [0; 3],
                    outline_weight: 1.0,
                });
            },
            Some(|l| l.t("Apply action", "Appliquer l'action").into()),
            close,
        ),
        d(
            "Page format",
            |a| {
                a.cmd.rich.page_format = Some(crate::rich::PageForm {
                    page: rich_page(a),
                    bg: None,
                    bg_transparency: 0.0,
                    bg_scaling: "normal".into(),
                    wp: None,
                    wp_transparency: 0.0,
                    wp_scaling: "normal".into(),
                    size: "custom".into(),
                    width: 1280.0,
                    height: 720.0,
                    valign: "top".into(),
                    start: Box::new(None),
                });
            },
            Some(|l| l.t("Apply page format", "Appliquer le format").into()),
            cancel,
        ),
        d(
            "Export data",
            |a| {
                select_chart(a);
                crate::export_dialog::open(a);
            },
            Some(|l| l.t("Export", "Exporter").into()),
            cancel,
        ),
        d(
            "Conditional formatting",
            |a| {
                let (sel, v) = visual(a, "clusteredColumnChart");
                a.cmd.visual = Some(sel.clone());
                crate::conditional_dialog::open(a, &sel, &v, "background", "Values background".into());
                a.panes.format.tab = crate::format_pane::Tab::Format;
            },
            Some(ok),
            cancel,
        ),
        d(
            "Custom filter",
            |a| {
                a.cmd.data.custom = Some(crate::data_filter::Custom {
                    column: "Category".into(),
                    kind: crate::data_filter::Kind::Text,
                    first: ("contains".into(), String::new()),
                    second: (String::new(), String::new()),
                    or: false,
                });
                a.tab = crate::app::Tab::Data;
            },
            Some(ok),
            cancel,
        ),
    ]
}

/// The lowest button named `label`: a dialog's footer is under everything else of that name.
fn lowest(h: &Harness<'_, App>, label: &str) -> Option<Rect> {
    h.query_all_by_role_and_label(Role::Button, label)
        .map(|n| n.rect())
        .max_by(|a, b| a.bottom().total_cmp(&b.bottom()))
}

/// What is wrong with the footer of the dialog open in `h`.
fn footer(h: &Harness<'_, App>, d: &Dlg, l: Lang) -> Result<(), String> {
    let cancel = (d.cancel)(l);
    let c = lowest(h, &cancel).ok_or_else(|| format!("no {cancel:?} button"))?;
    let screen = h.ctx.content_rect();
    if !screen.contains_rect(c.shrink(0.5)) {
        return Err(format!("{cancel:?} is out of sight: {c:?} on {screen:?}"));
    }
    let layer = h
        .ctx
        .layer_id_at(c.center())
        .filter(|x| x.order != egui::Order::Background)
        .ok_or_else(|| format!("{cancel:?} is in no window: {c:?}"))?;
    let w = h
        .ctx
        .memory(|m| m.area_rect(layer.id))
        .ok_or_else(|| "no window rectangle".to_string())?;
    if !w.expand(0.5).contains_rect(c) {
        return Err(format!("{cancel:?} is outside its window: {c:?} in {w:?}"));
    }
    if w.right() - c.right() > 24.0 {
        return Err(format!("{cancel:?} is not at the right: {c:?} in {w:?}"));
    }
    if w.bottom() - c.bottom() > 24.0 {
        return Err(format!("{cancel:?} is not at the bottom: {c:?} in {w:?}"));
    }
    if let Some(primary) = d.primary {
        let label = primary(l);
        let p = lowest(h, &label).ok_or_else(|| format!("no {label:?} button"))?;
        if !w.expand(0.5).contains_rect(p) {
            return Err(format!("{label:?} is outside its window: {p:?} in {w:?}"));
        }
        if (p.center().y - c.center().y).abs() > 3.0 {
            return Err(format!(
                "{label:?} and {cancel:?} are not on one row: {p:?} {c:?}"
            ));
        }
        if p.right() > c.left() + 0.5 {
            return Err(format!("{label:?} does not come before {cancel:?}: {p:?} {c:?}"));
        }
    }
    Ok(())
}

/// The app showing the shop report, with no source that answers.
fn shop(lang: &str, loaded: &Loaded, size: (f32, f32)) -> Harness<'static, App> {
    let mut app = App::new(lang, fixed(Caps::DESKTOP, Some(loaded.clone()))).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    // Japanese and Chinese letters have no bundled font: boxes, about as wide
    let mut h = Harness::builder()
        .with_size(egui::vec2(size.0, size.1))
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut App| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.ctx.set_os(egui::os::OperatingSystem::Windows);
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    assert!(h.state().shown.is_some(), "the page was never drawn");
    h
}

/// Closes whatever dialog is open and restores the snapshot.
fn reset(h: &mut Harness<'_, App>, loaded: &Loaded) {
    let app = h.state_mut();
    app.cmd = Default::default();
    app.form = None;
    app.connect = None;
    app.confirm = None;
    app.backstage = None;
    app.keyboard.shortcuts = None;
    app.panes.folder_dialog = None;
    app.panes.format.cf = None;
    app.loaded = Some(loaded.clone());
    app.tab = crate::app::Tab::Report;
    h.step();
    h.step();
}

fn open_and_check(h: &mut Harness<'_, App>, d: &Dlg) -> Result<(), String> {
    (d.open)(h.state_mut());
    // a window sizes itself over a few frames
    for _ in 0..6 {
        h.step();
    }
    let l = h.state().lang;
    footer(h, d, l)
}

#[test]
fn every_dialog_ends_in_the_footer() {
    let loaded = shop_snapshot();
    let mut wrong = Vec::new();
    for l in Lang::all().into_iter().chain([Lang::Pseudo]) {
        for size in [(1440.0, 860.0), (1100.0, 700.0)] {
            let mut h = shop(l.tag(), &loaded, size);
            for d in dialogs() {
                if let Err(e) = open_and_check(&mut h, &d) {
                    wrong.push(format!("{} {}x{} · {}: {e}", l.tag(), size.0, size.1, d.name));
                }
                reset(&mut h, &loaded);
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong footers:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Every text on screen.
fn texts(h: &Harness<'_, App>) -> Vec<String> {
    h.root()
        .children_recursive()
        .filter_map(|n| n.accesskit_node().label().or_else(|| n.accesskit_node().value()))
        .collect()
}

/// A primary button that cannot run says why when hovered.
#[test]
fn a_disabled_primary_button_says_why() {
    let loaded = shop_snapshot();
    let mut h = shop("en-US", &loaded, (1440.0, 860.0));
    let l = Lang::En;
    let mut silent = Vec::new();
    let mut disabled = 0;
    for d in dialogs() {
        let Some(primary) = d.primary else { continue };
        (d.open)(h.state_mut());
        for _ in 0..6 {
            h.step();
        }
        let label = primary(l);
        let off = h
            .query_all_by_role_and_label(Role::Button, &label)
            .max_by(|a, b| a.rect().bottom().total_cmp(&b.rect().bottom()))
            .filter(|n| n.accesskit_node().is_disabled())
            .map(|n| n.rect());
        if let Some(r) = off {
            disabled += 1;
            let before = texts(&h);
            h.hover_at(r.center());
            for _ in 0..8 {
                h.step();
            }
            // the reason may also be written in the dialog: the tooltip adds one more of it
            let after = texts(&h);
            let count = |all: &[String], t: &String| all.iter().filter(|x| *x == t).count();
            if !after
                .iter()
                .any(|t| t.len() > 8 && count(&after, t) > count(&before, t))
            {
                silent.push(d.name);
            }
            h.hover_at(egui::pos2(1.0, 1.0));
            for _ in 0..4 {
                h.step();
            }
        }
        reset(&mut h, &loaded);
    }
    assert!(disabled > 5, "only {disabled} disabled primary buttons were met");
    assert!(silent.is_empty(), "no reason given by: {silent:?}");
}
