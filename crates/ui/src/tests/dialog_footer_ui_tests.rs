//! Every dialog of the app ends in the same footer (docs/dev/interface.md, "Widgets and dialogs"): its buttons in
//! sight under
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
pub(super) struct Dlg {
    pub(super) name: &'static str,
    pub(super) open: fn(&mut App),
    primary: Option<fn(Lang) -> String>,
    pub(super) cancel: fn(Lang) -> String,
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

pub(super) fn select_chart(app: &mut App) -> VisualSel {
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

pub(super) fn dialogs() -> Vec<Dlg> {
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
            "Mark as date table",
            |a| crate::mark_date_dialog::open(a, Some("Sales")),
            Some(|l| l.t("Mark", "Marquer").into()),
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
            "Choose the fields",
            |a| {
                let sel = select_chart(a);
                crate::ribbon::invoke(
                    a,
                    crate::fields_dialog::REPLACE,
                    json!({"page": sel.page, "visual": sel.visual}),
                );
            },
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
        d(
            "Macros",
            |a| {
                use crate::macros_dialog::{Step, answer, open};
                open(a);
                let each = json!({"object": "table", "which": "each", "name": "Dim*"});
                let line = json!({"name": "Notes", "description": "Says what a table is", "steps": 2, "given": false});
                let step = json!({"command": "table.set", "label": "Table", "target": each, "targets": [{"target": each}],
                                  "details": [{"name": "description", "value": "A list"}]});
                let ask = json!({"id": "t", "kind": "table", "default": "Sales", "fits": true});
                answer(
                    a,
                    Step::List,
                    Ok(json!({"macros": [line], "unread": [], "folder": "macros"})),
                );
                answer(
                    a,
                    Step::Show,
                    Ok(json!({"name": "Notes", "steps": [step, step], "ask": [ask]})),
                );
            },
            Some(|l| l.t("Run", "Exécuter").into()),
            close,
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
                    expand_records: false,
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
                    // (over unsaved edits the prompt waits for a save)
                    s["dirty"] = json!({"model": false, "report": false});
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
                    button: None,
                    laid: Default::default(),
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
                    laid: serde_json::Value::Null,
                    start: Box::new(None),
                });
            },
            Some(|l| l.t("Apply page format", "Appliquer le format de page").into()),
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
pub(super) fn shop(lang: &str, loaded: &Loaded, size: (f32, f32)) -> Harness<'static, App> {
    let mut shell = fixed(Caps::DESKTOP, Some(loaded.clone()));
    // Japanese and Chinese letters have no bundled font: a stand-in, one em wide as theirs are
    let found = Lang::from_tag(lang).needs_face();
    shell.find_faces = found.then(super::ribbon_tests::em_wide);
    let mut app = App::new(lang, shell).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = Harness::builder()
        .with_size(egui::vec2(size.0, size.1))
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut App| {
                // (once: a plugin already there is left as it is)
                ui.ctx().add_plugin(super::every_surface_ui_tests::Kept);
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
    for _ in 0..if found { 20 } else { 0 } {
        h.step();
    }
    h
}

/// Closes whatever dialog is open and restores the snapshot.
pub(super) fn reset(h: &mut Harness<'_, App>, loaded: &Loaded) {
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

/// The window the box `r` is in.
fn window_of(h: &Harness<'_, App>, r: Rect) -> Option<Rect> {
    let layer = h.ctx.layer_id_at(r.center())?;
    (layer.order != egui::Order::Background).then_some(())?;
    h.ctx.memory(|m| m.area_rect(layer.id))
}

/// The controls of the dialogs open, by role and name, with where they are.
fn controls(h: &Harness<'_, App>) -> Vec<(String, Rect)> {
    let roles = [
        Role::Button,
        Role::TextInput,
        Role::MultilineTextInput,
        Role::CheckBox,
        Role::ComboBox,
        Role::RadioButton,
        Role::SpinButton,
    ];
    h.root()
        .children_recursive()
        .filter(|n| {
            let a = n.accesskit_node();
            let mut up = a.parent();
            let mut inside = false;
            while let Some(p) = up {
                up = p.parent();
                // the root is a window too
                inside |= p.role() == Role::Window && up.is_some();
            }
            inside && roles.contains(&a.role())
        })
        .map(|n| {
            let a = n.accesskit_node();
            (
                format!("{:?} {}", a.role(), a.label().unwrap_or_default()),
                n.rect(),
            )
        })
        .collect()
}

/// A long text typed in every field of every dialog: the field keeps its width and scrolls, the
/// window keeps its own, and what stands beside the field stays in it.
#[test]
fn a_long_text_stays_in_its_field() {
    let loaded = shop_snapshot();
    let mut h = shop("en-US", &loaded, (1100.0, 700.0));
    let long = "Quarterly revenue by region and channel ".repeat(12);
    let mut wrong = Vec::new();
    let mut typed = 0;
    for d in dialogs() {
        (d.open)(h.state_mut());
        for _ in 0..6 {
            h.step();
        }
        let l = h.state().lang;
        let Some(window) = lowest(&h, &(d.cancel)(l)).and_then(|r| window_of(&h, r)) else {
            reset(&mut h, &loaded);
            continue;
        };
        let inputs = |h: &Harness<'_, App>| {
            h.root()
                .children_recursive()
                .filter(|n| {
                    let a = n.accesskit_node();
                    matches!(a.role(), Role::TextInput | Role::MultilineTextInput)
                        && !a.is_disabled()
                        && window.contains(n.rect().center())
                })
                .map(|n| (n.accesskit_node().label().unwrap_or_default(), n.rect().width()))
                .collect::<Vec<_>>()
        };
        let before = inputs(&h);
        for n in h.root().children_recursive() {
            let a = n.accesskit_node();
            if matches!(a.role(), Role::TextInput | Role::MultilineTextInput) && !a.is_disabled() {
                n.set_text_value_accesskit(&long);
            }
        }
        typed += before.len();
        for _ in 0..4 {
            h.step();
        }
        for (name, w) in inputs(&h) {
            if let Some((_, was)) = before.iter().find(|(n, _)| *n == name)
                && w > was + 1.0
            {
                wrong.push(format!("{}: {name:?} grew from {was} to {w}", d.name));
            }
        }
        let now = lowest(&h, &(d.cancel)(l)).and_then(|r| window_of(&h, r));
        if now.is_none_or(|w| w.width() > window.width() + 1.0) {
            wrong.push(format!("{}: the window went from {window:?} to {now:?}", d.name));
        }
        reset(&mut h, &loaded);
    }
    assert!(typed > 20, "only {typed} fields were typed in");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A model whose names are long: every dialog stays in the window, its controls with it.
#[test]
fn long_names_keep_the_dialogs_in_the_window() {
    fn longer(v: &mut Value) {
        match v {
            Value::String(s) => {
                for n in ["Sales", "Category", "Amount", "Total"] {
                    if s.contains(n) {
                        let tail = " of every region and every channel since the beginning".repeat(4);
                        *s = s.replace(n, &format!("{n}{tail}"));
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(longer),
            Value::Object(o) => o.values_mut().for_each(longer),
            _ => {}
        }
    }
    let mut loaded = shop_snapshot();
    let mut snap = (*loaded.snap).clone();
    longer(&mut snap["model"]);
    longer(&mut snap["report"]);
    loaded.snap = std::sync::Arc::new(snap);
    let mut h = shop("en-US", &loaded, (1100.0, 700.0));
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100.0, 700.0));
    let mut wrong = Vec::new();
    let mut unopened = 0;
    for d in dialogs() {
        (d.open)(h.state_mut());
        for _ in 0..6 {
            h.step();
        }
        let l = h.state().lang;
        match lowest(&h, &(d.cancel)(l)).and_then(|r| window_of(&h, r)) {
            Some(w) if screen.expand(0.5).contains_rect(w) => {
                for (name, r) in controls(&h) {
                    if w.contains(r.center()) && (r.right() > w.right() + 0.5 || r.left() < w.left() - 0.5) {
                        wrong.push(format!("{}: {name} is cut by its window: {r:?} in {w:?}", d.name));
                    }
                }
            }
            Some(w) => wrong.push(format!("{} is out of the window: {w:?}", d.name)),
            // a dialog on the table `Sales`, which has another name here
            None => unopened += 1,
        }
        reset(&mut h, &loaded);
    }
    assert!(unopened <= 3, "{unopened} dialogs did not open");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Where the state of the open dialog named `name` keeps its data; `None` for the dialogs that
/// hold little.
fn state_at(app: &App, name: &str) -> Option<usize> {
    let c = &app.cmd;
    let at = |p: *const u8| Some(p as usize);
    match name {
        "Get data" => at(c.get_data.as_ref()?.path.as_ptr()),
        "Get data, Navigator" => at(c.get_data.as_ref()?.nav.as_ref()?.path.as_ptr()),
        "Enter data" => at(c.enter_data.as_ref()?.rows.first()?.as_ptr().cast()),
        "Import translations" => at(c.translations_import.as_ref()?.name.as_ptr()),
        "Groups" => at(c.group.as_ref()?.column.as_ptr()),
        "Value styles" => at(c.value_styles.as_ref()?.column.as_ptr()),
        "Customize theme" => at(c.theme.as_ref()?.colors.as_ptr().cast()),
        "Edit parameters" => at(c.param_edit.as_ref()?.rows.as_ref()?.as_ptr().cast()),
        "Storage mode" => at(c.storage.as_ref()?.candidates.as_ptr().cast()),
        "New date table" => at(c.date_table.as_ref()?.name.as_ptr()),
        "Manage aggregations" => at(c.aggs.as_ref()?.table.as_ptr()),
        "Incremental refresh" => at(c.refresh_policy.as_ref()?.table.as_ptr()),
        "Embed tokens" => at(c.embed.as_ref()?.roles.as_ptr().cast()),
        _ => None,
    }
}

/// A frame draws a dialog from its state, not from a copy: what it holds (the rows typed, the
/// previews read) stays where it is.
#[test]
fn a_frame_copies_no_dialogs_state() {
    let loaded = shop_snapshot();
    let mut h = shop("en-US", &loaded, (1100.0, 700.0));
    let mut copied = Vec::new();
    let mut seen = 0;
    for d in dialogs() {
        (d.open)(h.state_mut());
        if let Some(d) = h.state_mut().cmd.get_data.as_mut() {
            d.path = "sales.xlsx".into();
        }
        if let Some(d) = h.state_mut().cmd.translations_import.as_mut() {
            d.name = "words.csv".into();
        }
        for _ in 0..3 {
            h.step();
        }
        if let Some(at) = state_at(h.state(), d.name) {
            seen += 1;
            h.step();
            if state_at(h.state(), d.name) != Some(at) {
                copied.push(d.name);
            }
        }
        reset(&mut h, &loaded);
    }
    assert_eq!(seen, 13, "the dialogs looked at");
    assert!(copied.is_empty(), "copied in a frame: {copied:?}");
}
