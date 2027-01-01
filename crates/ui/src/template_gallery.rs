//! File › New's report templates (docs/dev/templates.md): a gallery of cards, one per built-in
//! template (`bicraft_templates`, read here so it shows with no file open), with its first page,
//! its name and a short description, in the window's language; the category buttons above it
//! narrow it. Tab reaches the cards, the arrow keys move between them (the focus moves, with
//! `request_focus`), Enter or Space picks one. The desktop opens the template picked in a new tab
//! of its own ([`Origin::Template`]) and leaves the open report as it is; the browser, whose
//! session is the server's, runs `template.new` on the open document, after asking when it has
//! unsaved changes.
//!
//! Role: create report (ui)

use egui::{CornerRadius, Key, Modifiers, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::json;

use crate::App;
use crate::actions::Call;
use crate::app::{Confirm, Then, clip};
use crate::i18n::Lang;
use crate::source::Origin;
use crate::theme::{self, Tokens};

/// The command a card runs.
pub const COMMAND: &str = "template.new";
/// A card's size, and its thumbnail's (the 16:9 first page).
const CARD_W: f32 = 212.0;
const CARD_H: f32 = 196.0;
const THUMB_W: f32 = 196.0;
const THUMB_H: f32 = 110.0;
const GAP: f32 = 12.0;

/// The templates' names, and below what each says of itself, by id: the texts of their `meta.json`
/// once more, for the catalogue of the other languages. The reports themselves are in English or
/// French.
const NAMES: &[(&str, &str, &str)] = &[
    (
        "annual-letter",
        "Letter to shareholders",
        "Lettre aux actionnaires",
    ),
    ("city-air", "City air", "L’air de la ville"),
    ("coffee", "From the farm to the cup", "De la ferme à la tasse"),
    ("marathon", "Marathon", "Marathon"),
    ("museum", "A museum’s season", "La saison d’un musée"),
    ("care", "Hospital operations", "Activité hospitalière"),
    ("cash-flow", "Cash and receivables", "Trésorerie et créances"),
    ("charity", "Donations and grants", "Dons et subventions"),
    ("energy", "Energy and utilities", "Énergie et fluides"),
    ("finance-pnl", "Finance P&L", "Compte de résultat"),
    ("inspiration", "Inspiration", "Inspiration"),
    (
        "marketing-campaigns",
        "Marketing campaigns",
        "Campagnes marketing",
    ),
    ("people-analytics", "People analytics", "Analyse RH"),
    ("plant", "Plant performance", "Performance de l'usine"),
    (
        "project-portfolio",
        "Project portfolio",
        "Portefeuille de projets",
    ),
    ("retail", "Retail executive", "Direction retail"),
    ("saas-metrics", "SaaS metrics", "Indicateurs SaaS"),
    ("sales-pipeline", "Sales pipeline", "Pipeline commercial"),
    ("supply-chain", "Supply chain", "Chaîne d'approvisionnement"),
    ("support", "Customer support", "Support client"),
];
const DESCRIPTIONS: &[(&str, &str, &str)] = &[
    (
        "annual-letter",
        "The year of a company told to those who own it: the result step by step, the regions, the dividend.",
        "L’année d’une entreprise racontée à ses propriétaires : le résultat étape par étape, les régions, le dividende.",
    ),
    (
        "city-air",
        "A year of a city’s air: the good days, the bad ones, and what the wind and the cold do to it.",
        "Un an d’air d’une ville : les bons jours, les mauvais, et ce qu’y font le vent et le froid.",
    ),
    (
        "coffee",
        "Coffee from eight countries: where it comes from, what is lost on the way and what it tastes of.",
        "Le café de huit pays : d’où il vient, ce qui se perd en chemin et le goût qu’il a.",
    ),
    (
        "marathon",
        "Forty thousand runners in one morning: the finish minute by minute, the wall and the districts.",
        "Quarante mille coureurs en une matinée : l’arrivée minute par minute, le mur et les quartiers.",
    ),
    (
        "museum",
        "Four exhibitions of a museum: who came, for which one, who came back, and the people behind.",
        "Quatre expositions d’un musée : qui est venu, pour laquelle, qui est revenu, et l’équipe derrière.",
    ),
    (
        "care",
        "Emergency arrivals and waits against the four-hour standard, bed occupancy and discharges.",
        "Arrivées et attentes aux urgences face à la norme de quatre heures, occupation des lits et sorties.",
    ),
    (
        "cash-flow",
        "Bank balance and its thirteen-week forecast, late invoices and who to call first.",
        "Solde en banque et prévision à treize semaines, factures en retard et clients à relancer.",
    ),
    (
        "charity",
        "Gifts and donors by channel, grants in the pipeline and income by fund.",
        "Dons et donateurs par canal, subventions en cours et ressources par fonds.",
    ),
    (
        "energy",
        "Electricity and gas use by site against forecast and weather, peaks, cost and carbon.",
        "Consommation d'électricité et de gaz par site face à la prévision et à la météo, pointes, coûts et carbone.",
    ),
    (
        "finance-pnl",
        "Profit and loss by account and department, with budget against actual to date.",
        "Compte de résultat par compte et service, avec le budget face au réalisé à date.",
    ),
    (
        "inspiration",
        "Every visual in its variants, by the question it answers: copy the one you like into your report.",
        "Chaque visuel et ses variantes, selon la question posée : copiez celle qui vous plaît dans votre rapport.",
    ),
    (
        "marketing-campaigns",
        "Spend, leads, pipeline and revenue by campaign and channel, year on year.",
        "Dépenses, prospects, pipeline et revenu par campagne et canal, d'une année sur l'autre.",
    ),
    (
        "people-analytics",
        "Headcount, hires and leavers by team, attrition and why people leave.",
        "Effectif, arrivées et départs par équipe, taux de départ et leurs raisons.",
    ),
    (
        "plant",
        "Overall equipment effectiveness by line and shift, downtime causes, scrap and yield.",
        "Rendement des lignes par équipe, causes d'arrêt, rebuts et qualité du premier coup.",
    ),
    (
        "project-portfolio",
        "Project schedule and milestones, budget against cost, performance indices and risks.",
        "Planning et jalons des projets, budget face aux coûts, indices de performance et risques.",
    ),
    (
        "retail",
        "Sales, margin and tickets by month, store and channel, against last year.",
        "Ventes, marge et tickets par mois, magasin et canal, face à l'an dernier.",
    ),
    (
        "saas-metrics",
        "Recurring revenue, its movements and net retention by signup cohort.",
        "Revenu récurrent, ses mouvements et la rétention nette par cohorte d'inscription.",
    ),
    (
        "sales-pipeline",
        "Open pipeline by stage, coverage and attainment by rep, and the quarter's forecast.",
        "Pipeline ouvert par étape, couverture et atteinte par commercial, et prévision du trimestre.",
    ),
    (
        "supply-chain",
        "Weekly on time in full, stock cover and stock-outs, and supplier delays and scores.",
        "Service à l'heure et complet par semaine, couverture et ruptures, retards et notes des fournisseurs.",
    ),
    (
        "support",
        "Service levels by priority and channel, the open queue and each agent's workload.",
        "Niveaux de service par priorité et canal, la file ouverte et la charge de chaque agent.",
    ),
];
/// The names of [`bicraft_templates::CATEGORIES`], for the same reason.
const CATEGORIES: &[(&str, &str, &str)] = &[
    ("showcase", "Showcase", "Vitrine"),
    ("sales", "Sales and marketing", "Ventes et marketing"),
    ("finance", "Finance", "Finance"),
    ("operations", "Operations", "Opérations"),
    ("people", "People", "Ressources humaines"),
    ("public", "Public and non-profit", "Public et associatif"),
    ("ideas", "Ideas", "Idées"),
];

/// The text of `id` in one of the lists above.
fn said(list: &[(&'static str, &'static str, &'static str)], id: &str, l: Lang) -> Option<&'static str> {
    list.iter().find(|x| x.0 == id).map(|(_, en, fr)| l.t(en, fr))
}

fn tlang(l: Lang) -> bicraft_templates::Lang {
    match l {
        Lang::Fr => bicraft_templates::Lang::Fr,
        _ => bicraft_templates::Lang::En,
    }
}

/// The templates shown for `category` (`None`: all).
pub fn shown(l: Lang, category: Option<&str>) -> Vec<bicraft_templates::Template> {
    bicraft_templates::list(tlang(l))
        .into_iter()
        .filter(|t| category.is_none_or(|c| t.category == c))
        .map(|mut t| {
            if let Some(name) = said(NAMES, &t.id, l) {
                t.name = name.to_string();
            }
            if let Some(text) = said(DESCRIPTIONS, &t.id, l) {
                t.description = text.to_string();
            }
            t
        })
        .collect()
}

/// Draws the section: its heading, the category buttons and the cards. `category` is the
/// category chosen (UI state of the File view).
pub fn section(app: &mut App, ui: &mut Ui, category: &mut Option<&'static str>) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    ui.label(
        RichText::new(l.t("Report templates", "Modèles de rapport"))
            .font(theme::bold(16.0))
            .color(t.text),
    );
    ui.add_space(2.0);
    ui.label(
        RichText::new(l.t(
            "A model with sample data, its measures and a finished report, dated to the last complete month.",
            "Un modèle avec des données d'exemple, ses mesures et un rapport fini, daté du dernier mois complet.",
        ))
        .small()
        .color(t.text_dim),
    );
    ui.add_space(6.0);
    if !crate::parts::ready(ui, l, bicraft_parts::TEMPLATES) {
        ui.add_space(14.0);
        return;
    }
    let before = *category;
    ui.horizontal_wrapped(|ui| {
        if ui
            .selectable_label(category.is_none(), l.t("All", "Tous"))
            .clicked()
        {
            *category = None;
        }
        for (id, en, fr) in CATEGORIES {
            let name = l.t(en, fr);
            if ui.selectable_label(*category == Some(*id), name).clicked() {
                *category = Some(id);
            }
        }
    });
    let list = shown(l, *category);
    if *category != before {
        // the status bar is the polite live region
        app.status = crate::trn!(
            l,
            list.len(),
            ["{n} template", "{n} templates"],
            ["{n} modèle", "{n} modèles"]
        );
    }
    ui.add_space(8.0);
    let cols = ((ui.available_width() + GAP) / (CARD_W + GAP)).floor().max(1.0) as usize;
    let mut cards = Vec::with_capacity(list.len());
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        for tpl in &list {
            let r = card(ui, tpl, &t, tlang(l));
            if r.clicked() {
                picked = Some(tpl.clone());
            }
            cards.push(r);
        }
    });
    // the arrow keys move the focus from card to card
    if let Some(at) = cards.iter().position(egui::Response::has_focus) {
        let n = cards.len();
        let step = ui.input_mut(|i| {
            if i.consume_key(Modifiers::NONE, Key::ArrowRight) {
                Some(1isize)
            } else if i.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                Some(-1)
            } else if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                Some(cols as isize)
            } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                Some(-(cols as isize))
            } else {
                None
            }
        });
        if let Some(d) = step {
            let to = (at as isize + d).clamp(0, n as isize - 1) as usize;
            if let Some(r) = cards.get(to) {
                r.request_focus();
                // in reading order, not egui's nearest neighbour, which would move it once more
                ui.ctx().memory_mut(|m| m.move_focus(egui::FocusDirection::None));
            }
        }
    }
    ui.add_space(14.0);
    if let Some(tpl) = picked {
        pick(app, &tpl.id, &tpl.name);
    }
}

/// One template's card: its first page, its name and description; its accessible name is its
/// name then its description.
fn card(
    ui: &mut Ui,
    tpl: &bicraft_templates::Template,
    t: &Tokens,
    lang: bicraft_templates::Lang,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(CARD_W, CARD_H), Sense::click());
    let label = format!("{}. {}", tpl.name, tpl.description);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    // a card out of view has its place and its name; its picture is read once it is scrolled to
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter_at(rect.expand(3.0));
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(rect, CornerRadius::same(6), t.hover);
    }
    let thumb = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(THUMB_W, THUMB_H));
    match texture(ui.ctx(), &tpl.id, lang) {
        Some(tex) => {
            p.image(
                tex.id(),
                thumb,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        None => {
            p.rect_filled(thumb, CornerRadius::same(2), t.chrome);
        }
    }
    p.rect_stroke(
        thumb,
        CornerRadius::same(2),
        Stroke::new(1.0, t.border),
        StrokeKind::Inside,
    );
    let w = rect.width() - 16.0;
    let name = p.layout(clip(&tpl.name, 60), theme::bold(13.0), t.text, w);
    let name_y = thumb.bottom() + 8.0;
    let name_h = name.size().y;
    p.galley(pos2(rect.left() + 8.0, name_y), name, t.text);
    let desc = p.layout(clip(&tpl.description, 110), theme::font(11.0), t.text_dim, w);
    p.galley(pos2(rect.left() + 8.0, name_y + name_h + 3.0), desc, t.text_dim);
    if resp.has_focus() {
        p.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(2.0, t.ring),
            StrokeKind::Inside,
        );
    }
    resp.on_hover_text(tpl.pages.join(" · "))
}

/// Template `id`'s thumbnail in `lang` as a texture (made once, kept in the context's memory).
fn texture(ctx: &egui::Context, id: &str, lang: bicraft_templates::Lang) -> Option<egui::TextureHandle> {
    let key = egui::Id::unique(("bicraft-template-thumb", id, lang.code()));
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        return Some(t);
    }
    let png = bicraft_templates::thumbnail(id, lang)?;
    let pm = tiny_skia::Pixmap::decode_png(&png).ok()?;
    if pm.width() > 2048 || pm.height() > 2048 {
        return None;
    }
    let img =
        egui::ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data());
    let t = ctx.load_texture(
        format!("bicraft-template-{id}-{}", lang.code()),
        img,
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|d| d.insert_temp(key, t.clone()));
    Some(t)
}

/// A card picked: the template opens in a new tab where the shell runs sessions of its own; it
/// replaces the open document elsewhere (asked first when it has unsaved changes).
pub fn pick(app: &mut App, id: &str, name: &str) {
    if app.shell.pick_folder.is_some() {
        let lang = app.ui_tag.clone();
        let name = free_name(app, name);
        app.open_origin(Origin::Template {
            id: id.to_string(),
            name,
            lang,
        });
        return;
    }
    if !app.has_doc() {
        app.error = Some(
            app.lang
                .t("Open a file first.", "Ouvrez d'abord un fichier.")
                .to_string(),
        );
        return;
    }
    let dirty = app.doc_tabs().0.get(app.active_doc()).is_some_and(|d| d.1);
    if dirty {
        app.confirm = Some(Confirm::Template {
            id: id.to_string(),
            name: name.to_string(),
        });
    } else {
        create(app, id);
    }
}

/// `name`, or `name (2)`, `name (3)`… when a tab has it: a template picked twice is two reports.
fn free_name(app: &App, name: &str) -> String {
    let tabs = app.doc_tabs().0;
    let taken = |n: &str| tabs.iter().any(|t| t.0 == n);
    if !taken(name) {
        return name.to_string();
    }
    (2..=tabs.len().saturating_add(2))
        .map(|i| format!("{name} ({i})"))
        .find(|n| !taken(n))
        .unwrap_or_else(|| name.to_string())
}

/// Runs `template.new` on the open document, in the window's language.
pub fn create(app: &mut App, id: &str) {
    let lang = if app.lang == Lang::Fr { "fr" } else { "en" };
    let call = Call {
        id: COMMAND,
        params: json!({"id": id, "lang": lang}),
    };
    if app.run(call, Then::Nothing) {
        // the unsaved-changes question answers outside the File view, which then sees no flag
        app.backstage = None;
        app.close_backstage_now = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The texts written here for the translators are those of the templates themselves, and a
    /// gallery in German names each template in German.
    #[test]
    fn every_template_is_named_in_the_language() {
        for (l, code) in [
            (Lang::En, bicraft_templates::Lang::En),
            (Lang::Fr, bicraft_templates::Lang::Fr),
        ] {
            for t in bicraft_templates::list(code) {
                assert_eq!(said(NAMES, &t.id, l), Some(t.name.as_str()), "{}", t.id);
                assert_eq!(
                    said(DESCRIPTIONS, &t.id, l),
                    Some(t.description.as_str()),
                    "{}",
                    t.id
                );
            }
        }
        assert_eq!(CATEGORIES, bicraft_templates::CATEGORIES);
        let retail = |l| shown(l, None).into_iter().find(|t| t.id == "retail").unwrap();
        let (en, de) = (retail(Lang::En), retail(Lang::from_tag("de")));
        assert_ne!(en.name, de.name);
        assert_ne!(en.description, de.description);
    }
}
