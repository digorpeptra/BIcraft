//! File › Options and settings (the File view's Options page): the current file's Regional
//! settings (the model culture, `model.set {culture}`), Data load (type detection for Get data,
//! a window preference; the file's auto date/time, `model.set {auto_date_time}`; its relationship
//! options, `model.set {relationship_import, relationship_refresh, autodetect_relationships}`; its
//! parallel loading of tables, `model.set {parallel_loading}`), Privacy (the Data
//! source settings dialog; the firewall applies the levels), Semantic model (discourage
//! implicit measures, `model.set`), its Report settings, as in Desktop's Options › Current file ›
//! Report settings, its Query reduction, then Save automatically and auto-recovery, and the
//! global pages. Each control runs its command with the one value it changes; the page reads the
//! values back from the snapshot (`model.culture`, `model.auto_date_time`, the relationship options,
//! `model.discourage_implicit_measures`, `report.settings`, docs/view-snapshot.md), so it always
//! shows the file's state. Options BIcraft does not apply are listed as such with the reason,
//! never as controls. Save automatically is a window preference
//! ([`crate::recovery::info_section`]).

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::app::{App, Then};
use crate::i18n::Lang;
use crate::theme::{self, Tokens};

/// The command every Report settings control runs.
pub const COMMAND: &str = "report.settings";
/// The command of the model culture (Regional settings).
pub const MODEL_SET: &str = "model.set";

/// The id of the page's output ([`Then::Output`]).
const OUTPUT: &str = "options";

/// One boolean of `report.settings`: its parameter, its label, and whether the checkbox shows the
/// opposite of the value (Desktop's "Don't allow…" for persistent filters).
struct Flag {
    param: &'static str,
    label: (&'static str, &'static str),
    inverted: bool,
}

const FILTERS: [Flag; 1] = [Flag {
    param: "persistent_filters",
    label: (
        "Don't allow end users to save filters on this file in the Power BI service",
        "Ne pas autoriser les utilisateurs finaux à enregistrer les filtres de ce fichier dans le service Power BI",
    ),
    inverted: true,
}];

const VISUALS: [Flag; 9] = [
    Flag {
        param: "hide_visual_header",
        label: (
            "Hide the visual header from report readers",
            "Masquer l'en-tête des visuels aux lecteurs du rapport",
        ),
        inverted: false,
    },
    Flag {
        param: "modern_visual_header",
        label: (
            "Use the modern visual header and its formatting options",
            "Utiliser l'en-tête de visuel moderne et ses options de mise en forme",
        ),
        inverted: false,
    },
    Flag {
        param: "enhanced_tooltips",
        label: ("Use the enhanced tooltips", "Utiliser les info-bulles enrichies"),
        inverted: false,
    },
    Flag {
        param: "scaled_tooltips",
        label: (
            "Scale tooltips with the canvas zoom",
            "Adapter les info-bulles au zoom du canevas",
        ),
        inverted: false,
    },
    Flag {
        param: "default_aggregate_names",
        label: (
            "Show the default summarization in field names",
            "Afficher l'agrégation par défaut dans le nom des champs",
        ),
        inverted: false,
    },
    Flag {
        param: "display_units_none",
        label: (
            "Show values without display units by default",
            "Afficher les valeurs sans unité d'affichage par défaut",
        ),
        inverted: false,
    },
    Flag {
        param: "personalize_visuals",
        label: ("Personalize visuals", "Personnaliser les visuels"),
        inverted: false,
    },
    Flag {
        param: "drill_filters_other_visuals",
        label: (
            "Drilling filters other visuals",
            "L'exploration filtre les autres visuels",
        ),
        inverted: false,
    },
    Flag {
        param: "cross_report_drillthrough",
        label: ("Cross-report drillthrough", "Extraction entre rapports"),
        inverted: false,
    },
];

const FILTERING: [Flag; 3] = [
    Flag {
        param: "allow_change_filter_types",
        label: (
            "Allow users to change filter types",
            "Autoriser les utilisateurs à changer les types de filtre",
        ),
        inverted: false,
    },
    Flag {
        param: "filter_pane_visible",
        label: (
            "Show the Filters pane to report readers",
            "Afficher le volet Filtres aux lecteurs du rapport",
        ),
        inverted: false,
    },
    Flag {
        param: "filter_pane_search",
        label: (
            "Show a search box in the Filters pane",
            "Afficher une zone de recherche dans le volet Filtres",
        ),
        inverted: false,
    },
];

/// Report-level options BIcraft's viewer has nothing to do with: saved for the Power BI
/// service and Desktop.
const OTHER: [Flag; 4] = [
    Flag {
        param: "comments",
        label: (
            "Allow comments on this report in the Power BI service",
            "Autoriser les commentaires sur ce rapport dans le service Power BI",
        ),
        inverted: false,
    },
    Flag {
        param: "automated_insights",
        label: (
            "Allow insights to be computed in the background after a refresh",
            "Autoriser le calcul d'analyses en arrière-plan après une actualisation",
        ),
        inverted: false,
    },
    Flag {
        param: "developer_mode",
        label: (
            "Developer mode, to test custom visuals being written",
            "Mode développeur, pour tester les visuels personnalisés en cours d'écriture",
        ),
        inverted: false,
    },
    Flag {
        param: "field_parameter_skip_levels",
        label: (
            "Field parameters: don't keep the level and expanded state of hierarchies",
            "Paramètres de champ : ne pas conserver le niveau et l'état développé des hiérarchies",
        ),
        inverted: false,
    },
];

/// The snapshot's `report.settings`.
fn settings(app: &App) -> Value {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/settings"))
        .cloned()
        .unwrap_or(Value::Null)
}

fn section(ui: &mut Ui, text: &str) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(10.0);
    ui.label(RichText::new(text).font(theme::bold(14.0)).color(t.text));
    ui.add_space(4.0);
}

fn dim(ui: &mut Ui, text: &str) {
    let t = Tokens::get(ui.ctx());
    ui.label(RichText::new(text).font(theme::font(12.5)).color(t.text_dim));
}

/// The checkboxes of `flags`; the parameters of the one clicked.
fn flags(ui: &mut Ui, l: Lang, st: &Value, flags: &[Flag], enabled: bool) -> Option<Value> {
    let mut out = None;
    for f in flags {
        let value = st.get(f.param).and_then(Value::as_bool).unwrap_or(false);
        let mut checked = value != f.inverted;
        let r = ui.add_enabled(
            enabled,
            egui::Checkbox::new(&mut checked, l.t(f.label.0, f.label.1)),
        );
        if r.changed() {
            out = Some(json!({ f.param: checked != f.inverted }));
        }
    }
    out
}

/// Current file › Regional settings: the model's culture (`model.set {culture}`), which formats
/// and parses its values; the list holds the cultures BIcraft formats with.
fn regional(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let Some(culture) = app
        .loaded
        .as_ref()
        .and_then(|x| x.snap.pointer("/model/culture"))
        .map(|c| c.as_str().unwrap_or_default().to_string())
    else {
        return;
    };
    ui.label(
        RichText::new(l.t("Regional settings", "Paramètres régionaux"))
            .font(theme::bold(16.0))
            .color(t.text),
    );
    dim(
        ui,
        l.t(
            "The model's culture: how its numbers and dates are written and read, and the language of its own names.",
            "La culture du modèle : comment ses nombres et ses dates s'écrivent et se lisent, et la langue de ses propres noms.",
        ),
    );
    let can = crate::ribbon::state(app, MODEL_SET);
    let shown = if culture.is_empty() {
        l.t("(not set)", "(non définie)").to_string()
    } else {
        culture.clone()
    };
    let mut picked: Option<&'static str> = None;
    ui.add_space(4.0);
    ui.add_enabled_ui(can.is_ok(), |ui| {
        ui.horizontal(|ui| {
            let label = ui.label(RichText::new(l.t("Model culture", "Culture du modèle")).color(t.text));
            egui::ComboBox::from_id_salt("bicraft-options-culture")
                .selected_text(shown)
                .height(320.0)
                .show_ui(ui, |ui| {
                    for loc in bicraft_locale::Locale::all() {
                        let on = loc.name.eq_ignore_ascii_case(&culture);
                        if ui.selectable_label(on, loc.name).clicked() && !on {
                            picked = Some(loc.name);
                        }
                    }
                })
                .response
                .labelled_by(label.id);
        });
    });
    if let Err(why) = &can {
        dim(ui, &format!("{} {why}", l.t("Unavailable:", "Indisponible :")));
    }
    if let Some(c) = picked {
        app.run(
            crate::actions::Call {
                id: MODEL_SET,
                params: json!({ "culture": c }),
            },
            Then::Output(OUTPUT),
        );
    }
    ui.add_space(18.0);
}

/// The Options page: the current file's Regional settings, Report settings and Query reduction,
/// then saving automatically and auto-recovery (as File › Info shows them).
pub fn show(app: &mut App, ui: &mut Ui) {
    let Some(_) = app.loaded.as_ref() else {
        ui.spinner();
        return;
    };
    regional(app, ui);
    crate::privacy_options::section(app, ui);
    report_part(app, ui);
    crate::recovery::info_section(app, ui);
    data_load(app, ui);
    privacy(app, ui);
    semantic_model(app, ui);
    global(app, ui);
}

/// A page title of the Options page.
fn page_title(ui: &mut Ui, text: &str) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(18.0);
    ui.label(RichText::new(text).font(theme::bold(16.0)).color(t.text));
}

/// A text in English and French.
type EnFr = (&'static str, &'static str);

/// Options BIcraft does not apply, each with its reason: shown as such, never as a setting.
fn not_applied(ui: &mut Ui, l: Lang, items: &[(EnFr, EnFr)]) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(4.0);
    ui.label(
        RichText::new(l.t("Not applied by BIcraft:", "Non appliqué par BIcraft :"))
            .font(theme::font(12.5))
            .color(t.text),
    );
    for (name, why) in items {
        ui.label(
            RichText::new(format!("• {} — {}", l.t(name.0, name.1), l.t(why.0, why.1)))
                .font(theme::font(12.5))
                .color(t.text_dim),
        );
    }
}

/// Data load: type detection for Get data (a window preference, `source.navigate
/// {detect_types}`), the file's auto date/time (`model.set {auto_date_time}`, which adds or
/// removes the hidden date tables), its relationship options ([`relationships`]) and its parallel
/// loading of tables ([`parallel_loading`]).
fn data_load(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    page_title(ui, l.t("Data load", "Chargement des données"));
    let mut detect = !app.prefs.no_type_detection;
    let r = ui.checkbox(
        &mut detect,
        l.t(
            "Detect column types and headers when reading files and web data",
            "Détecter les types et les en-têtes de colonnes à la lecture des fichiers et des données web",
        ),
    );
    if r.changed() {
        app.prefs.no_type_detection = !detect;
        app.save_prefs();
    }
    dim(
        ui,
        l.t(
            "Kept for this window: Get data reads the next sources with it.",
            "Conservé pour cette fenêtre : Obtenir des données lit les prochaines sources ainsi.",
        ),
    );
    let auto = app
        .loaded
        .as_ref()
        .and_then(|x| x.snap.pointer("/model/auto_date_time"))
        .cloned();
    if let Some(auto) = auto {
        let can = crate::ribbon::state(app, MODEL_SET);
        // an absent annotation: Power BI Desktop applies its own option (on for a new file)
        let mut on = auto.as_bool().unwrap_or(false);
        let r = ui.add_enabled(
            can.is_ok(),
            egui::Checkbox::new(
                &mut on,
                l.t(
                    "Auto date/time for this file",
                    "Date/heure automatique pour ce fichier",
                ),
            ),
        );
        if r.changed() {
            app.run(
                crate::actions::Call {
                    id: MODEL_SET,
                    params: json!({ "auto_date_time": on }),
                },
                Then::Output(OUTPUT),
            );
        }
        dim(
            ui,
            l.t(
                "On, each date column of an imported table gets a hidden date table (Year, Quarter, Month, Day), now and when data is loaded; off removes them.",
                "Activée, chaque colonne de date d'une table importée reçoit une table de dates masquée (Année, Trimestre, Mois, Jour), maintenant et au chargement des données ; désactivée, elles sont supprimées.",
            ),
        );
        if let Err(why) = &can {
            dim(ui, &format!("{} {why}", l.t("Unavailable:", "Indisponible :")));
        }
    }
    relationships(app, ui);
    parallel_loading(app, ui);
}

/// The most tables at once Custom offers.
const PARALLEL_MAX: [u64; 9] = [2, 3, 4, 6, 8, 12, 16, 32, 64];

/// Data load › Parallel loading of tables: `model.set {parallel_loading}` (0: BIcraft's default,
/// 1: one table at a time, more: at most that many), kept in the model.
fn parallel_loading(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let Some(n) = app
        .loaded
        .as_ref()
        .and_then(|x| x.snap.pointer("/model/parallel_loading"))
        .and_then(Value::as_u64)
    else {
        return;
    };
    let t = Tokens::get(ui.ctx());
    ui.add_space(8.0);
    ui.label(
        RichText::new(l.t("Parallel loading of tables", "Chargement parallèle des tables"))
            .font(theme::bold(13.5))
            .color(t.text),
    );
    let can = crate::ribbon::state(app, MODEL_SET);
    let mut pick: Option<u64> = None;
    ui.add_enabled_ui(can.is_ok(), |ui| {
        if ui.radio(n == 0, l.t("Default", "Par défaut")).clicked() && n != 0 {
            pick = Some(0);
        }
        if ui
            .radio(n == 1, l.t("One table at a time", "Une table à la fois"))
            .clicked()
            && n != 1
        {
            pick = Some(1);
        }
        if ui.radio(n >= 2, l.t("Custom", "Personnalisé")).clicked() && n < 2 {
            pick = Some(4);
        }
        if n >= 2 {
            ui.horizontal(|ui| {
                let label = ui.label(
                    RichText::new(l.t(
                        "Most tables loaded at once",
                        "Nombre maximal de tables chargées à la fois",
                    ))
                    .color(t.text),
                );
                egui::ComboBox::from_id_salt("bicraft-options-parallel")
                    .selected_text(n.to_string())
                    .show_ui(ui, |ui| {
                        for v in PARALLEL_MAX {
                            if ui.selectable_label(v == n, v.to_string()).clicked() && v != n {
                                pick = Some(v);
                            }
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
        }
    });
    dim(
        ui,
        l.t(
            "How many import tables a refresh of a PBIP project loads at once; Default uses the machine's cores, at most 8. Saved in the model.",
            "Nombre de tables importées qu'une actualisation d'un projet PBIP charge à la fois ; Par défaut utilise les cœurs de la machine, 8 au plus. Enregistré dans le modèle.",
        ),
    );
    if let Err(why) = &can {
        dim(ui, &format!("{} {why}", l.t("Unavailable:", "Indisponible :")));
    }
    if let Some(v) = pick {
        app.run(
            crate::actions::Call {
                id: MODEL_SET,
                params: json!({ "parallel_loading": v }),
            },
            Then::Output(OUTPUT),
        );
    }
}

/// One relationship option of Data load: its `model.set` parameter, its label and what BIcraft
/// does with it.
struct RelOption {
    param: &'static str,
    label: EnFr,
    note: EnFr,
}

const REL_OPTIONS: [RelOption; 3] = [
    RelOption {
        param: "relationship_import",
        label: (
            "Import relationships from data sources on first load",
            "Importer les relations des sources de données au premier chargement",
        ),
        note: (
            "On, a refresh makes the foreign keys of SQL Server, PostgreSQL and MySQL sources relationships between the tables it loads for the first time.",
            "Activée, une actualisation fait des clés étrangères des sources SQL Server, PostgreSQL et MySQL des relations entre les tables chargées pour la première fois.",
        ),
    },
    RelOption {
        param: "relationship_refresh",
        label: (
            "Update or delete relationships when refreshing data",
            "Mettre à jour ou supprimer les relations à l'actualisation",
        ),
        note: (
            "On, a refresh updates or deletes the relationships imported from the sources as their keys change; the ones you made stay.",
            "Activée, une actualisation met à jour ou supprime les relations importées des sources quand leurs clés changent ; celles que vous avez créées restent.",
        ),
    },
    RelOption {
        param: "autodetect_relationships",
        label: (
            "Autodetect new relationships after data is loaded",
            "Détecter les nouvelles relations après le chargement",
        ),
        note: (
            "On, a refresh adds the relationships Autodetect finds for the tables it loads for the first time.",
            "Activée, une actualisation ajoute les relations que la détection trouve pour les tables chargées pour la première fois.",
        ),
    },
];

/// Data load › Relationships: the three options of the model's editor settings, each through
/// `model.set` (a PBIP project saves them in `.pbi/editorSettings.json`, a PBIX in its `Settings`
/// part).
fn relationships(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let Some(model) = app.loaded.as_ref().and_then(|x| x.snap.get("model")).cloned() else {
        return;
    };
    let t = Tokens::get(ui.ctx());
    ui.add_space(8.0);
    ui.label(
        RichText::new(l.t("Relationships", "Relations"))
            .font(theme::bold(13.5))
            .color(t.text),
    );
    let can = crate::ribbon::state(app, MODEL_SET);
    for o in &REL_OPTIONS {
        // not set: unchecked (BIcraft applies nothing it was not asked to)
        let mut on = model.get(o.param).and_then(Value::as_bool).unwrap_or(false);
        let r = ui.add_enabled(
            can.is_ok(),
            egui::Checkbox::new(&mut on, l.t(o.label.0, o.label.1)),
        );
        if r.changed() {
            app.run(
                crate::actions::Call {
                    id: MODEL_SET,
                    params: json!({ o.param: on }),
                },
                Then::Output(OUTPUT),
            );
        }
        dim(ui, l.t(o.note.0, o.note.1));
    }
    dim(
        ui,
        l.t(
            "A PBIP project saves these options in its editor settings, a PBIX file in its Settings part.",
            "Un projet PBIP enregistre ces options dans ses paramètres d'éditeur, un fichier PBIX dans sa partie Settings.",
        ),
    );
    if let Err(why) = &can {
        dim(ui, &format!("{} {why}", l.t("Unavailable:", "Indisponible :")));
    }
}

/// Privacy: each source's privacy level, set in the Data source settings dialog, which the
/// privacy firewall applies unless the file ignores the levels ([`crate::privacy_options`]).
fn privacy(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    page_title(ui, l.t("Privacy", "Confidentialité"));
    dim(
        ui,
        l.t(
            "Each data source's privacy level is set in Data source settings; when queries combine sources, the privacy firewall applies the levels unless this file ignores them.",
            "Le niveau de confidentialité de chaque source de données se règle dans Paramètres de source de données ; quand des requêtes combinent des sources, le pare-feu de confidentialité applique ces niveaux, sauf si ce fichier les ignore.",
        ),
    );
    let can = crate::ribbon::state(app, crate::source_settings::LIST);
    ui.add_space(4.0);
    if ui
        .add_enabled(
            can.is_ok(),
            egui::Button::new(l.t("Data source settings", "Paramètres de source de données")),
        )
        .clicked()
    {
        // the dialog shows over the document: the File view closes
        app.close_backstage_now = true;
        crate::source_settings::open(app);
    }
}

/// Semantic model: discourage implicit measures (`model.set`).
fn semantic_model(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let Some(discourage) = app
        .loaded
        .as_ref()
        .and_then(|x| x.snap.pointer("/model/discourage_implicit_measures"))
        .and_then(Value::as_bool)
    else {
        return;
    };
    page_title(ui, l.t("Semantic model", "Modèle sémantique"));
    let can = crate::ribbon::state(app, MODEL_SET);
    let mut on = discourage;
    let r = ui.add_enabled(
        can.is_ok(),
        egui::Checkbox::new(
            &mut on,
            l.t(
                "Discourage implicit measures",
                "Déconseiller les mesures implicites",
            ),
        ),
    );
    if r.changed() {
        app.run(
            crate::actions::Call {
                id: MODEL_SET,
                params: json!({ "discourage_implicit_measures": on }),
            },
            Then::Output(OUTPUT),
        );
    }
    dim(
        ui,
        l.t(
            "Saved with the model: Power BI Desktop then adds a column to a visual's values only through a measure; BIcraft's Build pane does not enforce it yet.",
            "Enregistré avec le modèle : Power BI Desktop n'ajoute alors une colonne aux valeurs d'un visuel que par une mesure ; le volet Générer de BIcraft ne l'impose pas encore.",
        ),
    );
    if let Err(why) = &can {
        dim(ui, &format!("{} {why}", l.t("Unavailable:", "Indisponible :")));
    }
}

/// The global pages of Desktop's Options: none maps to anything BIcraft has, so each is listed
/// with the reason.
fn global(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    page_title(ui, l.t("Global options", "Options globales"));
    dim(
        ui,
        l.t(
            "Power BI Desktop's options for all files. BIcraft keeps its window preferences (theme, panes, saving) itself.",
            "Les options de Power BI Desktop pour tous les fichiers. BIcraft garde lui-même ses préférences de fenêtre (thème, volets, enregistrement).",
        ),
    );
    not_applied(
        ui,
        l,
        &[
            (
                ("Power Query editor", "Éditeur Power Query"),
                (
                    "BIcraft's query editor has its own layout, with no setting here.",
                    "l'éditeur de requêtes de BIcraft a sa propre disposition, sans réglage ici.",
                ),
            ),
            (
                ("DirectQuery", "DirectQuery"),
                (
                    "each table's storage mode is set on the table (Properties).",
                    "le mode de stockage se règle sur chaque table (Propriétés).",
                ),
            ),
            (
                ("R and Python scripting", "Scripts R et Python"),
                (
                    "BIcraft never runs R or Python scripts.",
                    "BIcraft n'exécute jamais de script R ou Python.",
                ),
            ),
            (
                ("Security", "Sécurité"),
                (
                    "these options concern Power BI Desktop's own components; BIcraft has no setting for them.",
                    "ces options concernent les composants de Power BI Desktop ; BIcraft n'a pas de réglage pour elles.",
                ),
            ),
            (
                ("Updates", "Mises à jour"),
                (
                    "BIcraft does not update itself.",
                    "BIcraft ne se met pas à jour lui-même.",
                ),
            ),
            (
                ("Usage data", "Données d'utilisation"),
                (
                    "BIcraft sends no usage data.",
                    "BIcraft n'envoie aucune donnée d'utilisation.",
                ),
            ),
            (
                ("Diagnostics", "Diagnostics"),
                (
                    "BIcraft's Performance analyzer (Optimize) times the visuals instead.",
                    "l'Analyseur de performances de BIcraft (Optimiser) mesure plutôt les visuels.",
                ),
            ),
            (
                ("Preview features", "Fonctionnalités en préversion"),
                (
                    "BIcraft has no features to switch on.",
                    "BIcraft n'a pas de fonctionnalité à activer.",
                ),
            ),
            (
                ("DAX query view", "Vue de requête DAX"),
                (
                    "its Format button lays queries out in BIcraft's own style.",
                    "son bouton Mettre en forme met les requêtes en page dans le style de BIcraft.",
                ),
            ),
        ],
    );
}

/// Report settings and Query reduction, when the file has a report.
fn report_part(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    if app
        .loaded
        .as_ref()
        .and_then(|x| x.snap.get("report"))
        .is_none_or(Value::is_null)
    {
        dim(
            ui,
            l.t("This file has no report.", "Ce fichier n'a pas de rapport."),
        );
        return;
    }
    ui.label(
        RichText::new(l.t("Report settings", "Paramètres du rapport"))
            .font(theme::bold(16.0))
            .color(t.text),
    );
    dim(
        ui,
        l.t(
            "Settings of the current file, saved with its report.",
            "Paramètres du fichier actif, enregistrés avec son rapport.",
        ),
    );
    let can = crate::ribbon::state(app, COMMAND);
    let on = can.is_ok();
    let st = settings(app);
    let mut run: Option<Value> = None;
    section(ui, l.t("Persistent filters", "Filtres persistants"));
    run = run.or(flags(ui, l, &st, &FILTERS, on));
    section(ui, l.t("Visual options", "Options des visuels"));
    // the default interaction is a choice of two, shown as Desktop's checkbox
    let mut cross = st.get("default_interaction").and_then(Value::as_str) == Some("filter");
    let r = ui.add_enabled(
        on,
        egui::Checkbox::new(
            &mut cross,
            l.t(
                "Change default visual interaction from cross highlighting to cross filtering",
                "Remplacer l'interaction par défaut des visuels (sélection croisée) par le filtrage croisé",
            ),
        ),
    );
    if r.changed() {
        run = Some(json!({"default_interaction": if cross { "filter" } else { "highlight" }}));
    }
    run = run.or(flags(ui, l, &st, &VISUALS, on));
    section(ui, l.t("Filtering experience", "Expérience de filtrage"));
    run = run.or(flags(ui, l, &st, &FILTERING, on));
    section(ui, l.t("Other report options", "Autres options du rapport"));
    run = run.or(flags(ui, l, &st, &OTHER, on));
    ui.add_space(4.0);
    dim(
        ui,
        l.t(
            "BIcraft's viewer applies the interactions, the visual header, the Filters pane's visibility, search and filter types, and what readers may export; the other settings are saved with the report for the Power BI service and Desktop.",
            "La visionneuse de BIcraft applique les interactions, l'en-tête des visuels, la visibilité, la recherche et les types de filtre du volet Filtres, et ce que les lecteurs peuvent exporter ; les autres paramètres sont enregistrés avec le rapport pour le service Power BI et Desktop.",
        ),
    );
    if let Err(why) = &can {
        ui.add_space(6.0);
        dim(ui, &format!("{} {why}", l.t("Unavailable:", "Indisponible :")));
    }
    if let Some(p) = run {
        app.run(crate::actions::report_settings(p), Then::Output(OUTPUT));
    }
    // the Optimize ribbon's Customize: the query reduction options
    crate::optimize_ui::query_reduction_section(app, ui);
}
