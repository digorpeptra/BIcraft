//! File › Options and settings › Options: a modal dialog arranged as Power BI Desktop's
//! (docs/dev/interface.md, "Options and settings"): a list of pages on the left under GLOBAL and
//! CURRENT FILE, one page at a time on the right with its title and its sections, OK and Cancel at
//! the bottom right. Every page is drawn from one table, [`ITEMS`]: each row is an option with its
//! page, section, label, helper text and control; Desktop's options BIcraft does not apply are rows
//! too, shown as a note with the reason, never as a control that does nothing. A change is pending
//! view state until OK, which runs one command per target with every value changed
//! (`model.set`, `report.settings`, `report.query_reduction`, `source.firewall`) and saves the
//! window preferences (type detection, Save automatically); Cancel, Escape and the close button
//! drop it. The search box at the top of the list (BIcraft's own; Desktop's dialog has none)
//! finds options in the same table by any words of their page, section, label or helper text, in
//! the window's language and in English, ignoring case and accents.
//! Role: edit model report (ui)

use std::collections::BTreeMap;

use egui::{Align, Id, Key, Modifiers, Rect, Response, RichText, Sense, Ui, pos2, vec2};
use serde_json::{Map, Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::language;
use crate::logo::{self, Logo};
use crate::prefs::{AUTOSAVE_EVERY_SECS, AUTOSAVE_IDLE_SECS, AUTOSAVE_MAX_SECS, AUTOSAVE_MIN_SECS, Autosave};
use crate::theme::{self, Tokens};
use crate::widgets;

/// The commands OK runs (the coverage test reads them through the File view's commands).
pub const REPORT_SETTINGS: &str = "report.settings";
pub const MODEL_SET: &str = "model.set";
pub const QUERY_REDUCTION: &str = "report.query_reduction";
pub const FIREWALL: &str = "source.firewall";
/// The command the Network page opens the form of.
pub const NETWORK_PROXY: &str = "source.proxy";

/// Type scale (docs/dev/interface.md, "Fonts and text sizes"): the dialog's title is `Heading`, a page title and
/// a section
/// heading are semibold, the rest `Body` and `Small`.
const TITLE_PT: f32 = 18.0;
const PAGE_PT: f32 = 16.0;
const SECTION_PT: f32 = 14.0;
const BODY_PT: f32 = 13.0;
const SMALL_PT: f32 = 12.0;
/// The dialog's largest size; it shrinks with the window.
const MAX_W: f32 = 980.0;
const MAX_H: f32 = 832.0;
const MIN_W: f32 = 560.0;
const MIN_H: f32 = 320.0;
/// The page list's width, its rows' height and the header's and footer's heights.
const NAV_W: f32 = 236.0;
/// A page narrower than this may not hold its lists.
const PAGE_NARROW: f32 = 520.0;
const ROW_H: f32 = 24.0;
const HEAD_H: f32 = 46.0;
const FOOT_H: f32 = 52.0;
/// Helper text starts under a check box's label, not under its box.
const HELP_INDENT: i8 = 24;
/// How long a setting chosen in the search results stays marked (seconds).
const FLASH_SECS: f64 = 1.6;
/// Most results the list shows.
const MAX_RESULTS: usize = 200;
/// The parameter of `model.set` for several selected items of a calculation group.
const SEVERAL: &str = "selection_expression_behavior";
/// The most tables at once Custom offers.
const PARALLEL_MAX: [u64; 9] = [2, 3, 4, 6, 8, 12, 16, 32, 64];

/// A text in English and French.
pub type EnFr = (&'static str, &'static str);

/// GLOBAL or CURRENT FILE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
    File,
}

impl Scope {
    fn heading(self, l: Lang) -> &'static str {
        match self {
            Scope::Global => l.t("GLOBAL", "GLOBAL"),
            Scope::File => l.t("CURRENT FILE", "FICHIER ACTUEL"),
        }
    }

    fn name(self, l: Lang) -> &'static str {
        match self {
            Scope::Global => l.t("global", "global"),
            Scope::File => l.t("current file", "fichier actuel"),
        }
    }
}

/// A page of the dialog, in the list's order (Desktop 2.160's pages).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Page {
    #[default]
    GlobalDataLoad,
    Kept,
    PowerQueryEditor,
    DirectQuery,
    RScripting,
    PythonScripting,
    Security,
    Network,
    GlobalPrivacy,
    GlobalRegional,
    Appearance,
    Updates,
    UsageData,
    Diagnostics,
    PreviewFeatures,
    SaveRecover,
    GlobalReport,
    Assistant,
    FileDataLoad,
    FileRegional,
    FilePrivacy,
    AutoRecovery,
    SemanticModel,
    QueryReduction,
    ReportSettings,
}

impl Page {
    pub const ALL: [Page; 25] = [
        Page::GlobalDataLoad,
        Page::Kept,
        Page::PowerQueryEditor,
        Page::DirectQuery,
        Page::RScripting,
        Page::PythonScripting,
        Page::Security,
        Page::Network,
        Page::GlobalPrivacy,
        Page::GlobalRegional,
        Page::Appearance,
        Page::Updates,
        Page::UsageData,
        Page::Diagnostics,
        Page::PreviewFeatures,
        Page::SaveRecover,
        Page::GlobalReport,
        Page::Assistant,
        Page::FileDataLoad,
        Page::FileRegional,
        Page::FilePrivacy,
        Page::AutoRecovery,
        Page::SemanticModel,
        Page::QueryReduction,
        Page::ReportSettings,
    ];

    /// The page File › Options and Settings open on: the file's data load, or with no file the
    /// language.
    pub fn start(has_doc: bool) -> Page {
        if has_doc {
            Page::FileDataLoad
        } else {
            Page::GlobalRegional
        }
    }

    pub fn scope(self) -> Scope {
        if self >= Page::FileDataLoad {
            Scope::File
        } else {
            Scope::Global
        }
    }

    fn text(self) -> EnFr {
        match self {
            Page::GlobalDataLoad | Page::FileDataLoad => ("Data load", "Chargement des données"),
            Page::Kept => ("Kept on this computer", "Gardé sur cet ordinateur"),
            Page::PowerQueryEditor => ("Power Query editor", "Éditeur Power Query"),
            Page::DirectQuery => ("DirectQuery", "DirectQuery"),
            Page::RScripting => ("R scripting", "Scripts R"),
            Page::PythonScripting => ("Python scripting", "Scripts Python"),
            Page::Security => ("Security", "Sécurité"),
            Page::Network => ("Network", "Réseau"),
            Page::GlobalPrivacy | Page::FilePrivacy => ("Privacy", "Confidentialité"),
            Page::GlobalRegional | Page::FileRegional => ("Regional settings", "Paramètres régionaux"),
            Page::Appearance => ("Appearance", "Apparence"),
            Page::Updates => ("Updates", "Mises à jour"),
            Page::UsageData => ("Usage data", "Données d'utilisation"),
            Page::Diagnostics => ("Diagnostics", "Diagnostics"),
            Page::PreviewFeatures => ("Preview features", "Fonctionnalités en préversion"),
            Page::SaveRecover => ("Save and recover", "Enregistrement et récupération"),
            Page::GlobalReport | Page::ReportSettings => ("Report settings", "Paramètres du rapport"),
            Page::Assistant => ("AI assistant", "Assistant IA"),
            Page::AutoRecovery => ("Auto recovery", "Récupération automatique"),
            Page::SemanticModel => ("Semantic model settings", "Paramètres du modèle sémantique"),
            Page::QueryReduction => ("Query reduction", "Réduction des requêtes"),
        }
    }

    /// The page's name, as the list shows it.
    pub fn label(self, l: Lang) -> &'static str {
        let (en, fr) = self.text();
        l.t(en, fr)
    }

    /// The name a screen reader reads: the label, then its scope ("Data load, current file"),
    /// since both scopes have a Data load, a Privacy, Regional settings and Report settings page.
    pub fn accessible_name(self, l: Lang) -> String {
        format!("{}, {}", self.label(l), self.scope().name(l))
    }

    /// What a screen reader says when the page shows ("Report settings, current file page"),
    /// worded apart from the list row that has the page's name.
    fn announced(self, l: Lang) -> String {
        let page = self.label(l);
        match self.scope() {
            Scope::Global => crate::tr!(l, "{page}, global page", "{page}, page globale", page),
            Scope::File => crate::tr!(
                l,
                "{page}, current file page",
                "{page}, page du fichier actuel",
                page
            ),
        }
    }
}

/// A value a control writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V {
    B(bool),
    S(&'static str),
    N(u64),
}

impl V {
    fn json(self) -> Value {
        match self {
            V::B(b) => json!(b),
            V::S(s) => json!(s),
            V::N(n) => json!(n),
        }
    }
}

/// Where an option's value lives: the command OK runs with it and where the snapshot shows it,
/// or a window preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Target {
    /// `report.settings {param}`, shown at `/report/settings/param`.
    Report(&'static str),
    /// `report.settings {export_data}`, shown at `/report/export_data_mode`.
    ExportData,
    /// `report.query_reduction {param}`, shown at `/report/settings/query_reduction/param`.
    QueryReduction(&'static str),
    /// `model.set {param}`, shown at `/model/param`.
    Model(&'static str),
    /// `source.firewall {ignore_privacy_levels}`: the file's option once confirmed.
    Firewall,
    /// The window preference Get data sends as `source.navigate {detect_types}`.
    TypeDetection,
    /// `Prefs::format_on_commit`.
    FormatDax,
    /// The window preference that shows command ids and revision numbers.
    Developer,
    /// `view.kept {kind, keep}`: this user's setting, for every file.
    Kept(&'static str),
    /// `view.kept {limit_mb}`: the same.
    KeptLimit,
}

impl Target {
    /// The command and its parameter.
    fn command(self) -> Option<(&'static str, &'static str)> {
        match self {
            Target::Report(p) => Some((REPORT_SETTINGS, p)),
            Target::ExportData => Some((REPORT_SETTINGS, "export_data")),
            Target::QueryReduction(p) => Some((QUERY_REDUCTION, p)),
            Target::Model(p) => Some((MODEL_SET, p)),
            Target::Firewall => Some((FIREWALL, "ignore_privacy_levels")),
            Target::Kept(_) => Some((KEPT, "keep")),
            Target::KeptLimit => Some((KEPT, "limit_mb")),
            Target::TypeDetection | Target::FormatDax | Target::Developer => None,
        }
    }
}

/// How an option is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// A check box: checked writes `on`, unchecked `off`.
    Check { target: Target, on: V, off: V },
    /// One choice of a group of radio buttons.
    Radio { target: Target, value: V },
    /// A list of the cultures BIcraft formats with; `empty` names the choice of none.
    Culture { target: Target, empty: Option<EnFr> },
    /// The most tables loaded at once, when Parallel loading is Custom.
    ParallelCount,
    /// The interface's language (a window preference).
    Language,
    /// The logo's style (a window preference), shown on the window while it is being chosen.
    Logo,
    /// Save automatically (a window preference).
    Autosave,
    /// What the auto-recovery journal holds for this file.
    RecoveryStatus,
    /// The file asks to ignore the privacy levels and the user has not confirmed it.
    FirewallAsk,
    /// Opens the Data source settings dialog.
    SourceSettings,
    /// Opens the form of the network's proxy.
    NetworkProxy,
    /// A check box for a kind of things kept, with the room it takes and its button ([`Target::Kept`]).
    Kept(&'static str),
    /// The most they take together ([`Target::KeptLimit`]).
    KeptLimit,
    /// Removes all that is kept.
    ForgetKept,
    /// A paragraph of the section (searched with the section's options).
    Text,
    /// One of Desktop's options BIcraft does not apply; the helper text says why.
    NotApplied,
}

/// One row of the table: an option, a note or a paragraph of a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub page: Page,
    pub section: EnFr,
    pub label: EnFr,
    pub help: Option<EnFr>,
    pub control: Control,
}

impl Item {
    /// Whether it is a control or a note the search lists (paragraphs are searched with them).
    pub fn listed(&self) -> bool {
        !matches!(self.control, Control::Text)
    }
}

const fn it(page: Page, section: EnFr, label: EnFr, help: Option<EnFr>, control: Control) -> Item {
    Item {
        page,
        section,
        label,
        help,
        control,
    }
}

const fn check(target: Target) -> Control {
    Control::Check {
        target,
        on: V::B(true),
        off: V::B(false),
    }
}

const fn radio(target: Target, value: V) -> Control {
    Control::Radio { target, value }
}

const fn note(page: Page, section: EnFr, label: EnFr, why: EnFr) -> Item {
    it(page, section, label, Some(why), Control::NotApplied)
}

const fn text(page: Page, section: EnFr, words: EnFr) -> Item {
    it(page, section, words, None, Control::Text)
}

use crate::kept_page::{self, KEPT};
use crate::widgets::Why;
use Page as P;

const FORMULAS: EnFr = ("Formulas", "Formules");
const DEVELOPERS: EnFr = ("Developers", "Développeurs");
const TYPE_DETECTION: EnFr = ("Type detection", "Détection des types");
const BETWEEN: EnFr = ("Between two sessions", "D'une session à l'autre");
const ROOM: EnFr = ("Room on the disk", "Place sur le disque");
const OTHER_LOAD: EnFr = ("Other data load options", "Autres options de chargement");
const RELATIONSHIPS: EnFr = ("Relationships", "Relations");
const TIME_INTEL: EnFr = ("Time intelligence", "Intelligence temporelle");
const PARALLEL: EnFr = ("Parallel loading of tables", "Chargement parallèle des tables");
const LANGUAGE: EnFr = ("Application language", "Langue de l'application");
const LOGO: EnFr = ("Logo", "Logo");
const NOT_HERE: EnFr = (
    "Options BIcraft does not apply",
    "Options que BIcraft n'applique pas",
);
const MODEL_CULTURE: EnFr = ("Model culture", "Culture du modèle");
const FORMATS: EnFr = ("Format strings", "Chaînes de format");
const PRIVACY_LEVELS: EnFr = ("Privacy levels", "Niveaux de confidentialité");
const AUTOSAVE: EnFr = ("Save automatically", "Enregistrer automatiquement");
const RECOVERY: EnFr = ("Auto recovery", "Récupération automatique");
const IMPLICIT: EnFr = ("Implicit measures", "Mesures implicites");
const SEVERAL_ITEMS: EnFr = (
    "Several items of a calculation group selected",
    "Plusieurs éléments d'un groupe de calcul sélectionnés",
);
const REDUCE: EnFr = ("Reduce the queries sent by", "Réduire les requêtes envoyées par");
const SLICERS: EnFr = ("Slicers", "Segments");
const FILTERS: EnFr = ("Filters", "Filtres");
const PERSISTENT: EnFr = ("Persistent filters", "Filtres persistants");
const VISUALS: EnFr = ("Visual options", "Options des visuels");
const EXPORT: EnFr = ("Export data", "Exporter les données");
const FILTERING: EnFr = ("Filtering experience", "Expérience de filtrage");
const DRILLTHROUGH: EnFr = ("Cross-report drillthrough", "Extraction entre rapports");
const PERSONALIZE: EnFr = ("Personalize visuals", "Personnaliser les visuels");
const DEVELOP: EnFr = ("Develop a visual", "Développer un visuel");
const TOOLTIPS: EnFr = ("Tooltips", "Info-bulles");
const FIELDS: EnFr = ("Field names and parameters", "Noms et paramètres de champ");
const PROXY: EnFr = ("Proxy", "Proxy");
const SERVICE: EnFr = ("Power BI service", "Service Power BI");
const VIEWER: EnFr = ("What BIcraft applies", "Ce que BIcraft applique");

/// Every option of every page, in page order then drawing order: the pages and the search read
/// this one table.
pub const ITEMS: &[Item] = &[
    // ---------------------------------------------------------------- Global › Data load
    it(
        P::GlobalDataLoad,
        TYPE_DETECTION,
        (
            "Detect column types and headers when reading files and web data",
            "Détecter les types et les en-têtes de colonnes à la lecture des fichiers et des données web",
        ),
        Some((
            "Saved in BIcraft's settings for every file: Get data reads the next sources with it.",
            "Enregistré dans les paramètres de BIcraft pour tous les fichiers : Obtenir des données lit ainsi les prochaines sources.",
        )),
        check(Target::TypeDetection),
    ),
    note(
        P::GlobalDataLoad,
        OTHER_LOAD,
        ("Background data", "Données en arrière-plan"),
        (
            "BIcraft reads a preview only when you open a query or the Navigator.",
            "BIcraft ne lit un aperçu qu'à l'ouverture d'une requête ou du Navigateur.",
        ),
    ),
    note(
        P::GlobalDataLoad,
        OTHER_LOAD,
        (
            "Simultaneous evaluations and memory per evaluation",
            "Évaluations simultanées et mémoire par évaluation",
        ),
        (
            "each file's parallel loading is set in Current file › Data load; BIcraft follows the memory that the other programs leave.",
            "le chargement parallèle de chaque fichier se règle dans Fichier actuel › Chargement des données ; BIcraft suit la mémoire que les autres programmes laissent.",
        ),
    ),
    note(
        P::GlobalDataLoad,
        OTHER_LOAD,
        (
            "Auto date/time for new files",
            "Date/heure automatique pour les nouveaux fichiers",
        ),
        (
            "a new model starts without it; turn it on for a file in Current file › Data load.",
            "un nouveau modèle démarre sans elle ; activez-la pour un fichier dans Fichier actuel › Chargement des données.",
        ),
    ),
    note(
        P::GlobalDataLoad,
        OTHER_LOAD,
        (
            "Value filter behavior for new files",
            "Comportement des filtres de valeurs pour les nouveaux fichiers",
        ),
        (
            "New models have no default to set.",
            "les nouveaux modèles n'ont pas de valeur par défaut à régler.",
        ),
    ),
    note(
        P::GlobalDataLoad,
        OTHER_LOAD,
        ("Data cache and Q&A cache", "Cache des données et cache de Q&A"),
        ("See Kept on this computer.", "voir Gardé sur cet ordinateur."),
    ),
    // ---------------------------------------------------------------- Global › Kept on this computer
    text(
        P::Kept,
        BETWEEN,
        (
            "In your own cache folder, never in a report. A file goes 30 days after its last use, or once its source is deleted or closed to you.",
            "Dans votre propre dossier de cache, jamais dans un rapport. Un fichier disparaît 30 jours après sa dernière utilisation, ou dès que sa source est supprimée ou ne vous est plus accessible.",
        ),
    ),
    it(
        P::Kept,
        BETWEEN,
        ("Rows of loaded tables", "Lignes des tables chargées"),
        Some((
            "Opens a project again without loading its local files again.",
            "Rouvre un projet sans recharger ses fichiers locaux.",
        )),
        Control::Kept("tables"),
    ),
    it(
        P::Kept,
        BETWEEN,
        ("Sums and counts", "Sommes et comptages"),
        Some((
            "Shows the visuals of large reports sooner.",
            "Affiche plus tôt les visuels des grands rapports.",
        )),
        Control::Kept("aggregations"),
    ),
    it(
        P::Kept,
        BETWEEN,
        ("What reports last showed", "Dernier affichage des rapports"),
        Some((
            "Opens a report on its last page, slicers and values while its data loads.",
            "Ouvre un rapport sur sa dernière page, ses segments et ses valeurs pendant le chargement de ses données.",
        )),
        Control::Kept("last_state"),
    ),
    it(
        P::Kept,
        BETWEEN,
        ("Files already checked", "Fichiers déjà vérifiés"),
        Some((
            "Answers before a large file is read whole again. Checksums only.",
            "Répond avant de relire un grand fichier en entier. Sommes de contrôle seulement.",
        )),
        Control::Kept("checked_files"),
    ),
    it(
        P::Kept,
        BETWEEN,
        ("What refreshes read", "Ce que les actualisations ont lu"),
        Some((
            "Refreshes only the tables of a report whose files changed. File paths only, no rows.",
            "N'actualise que les tables d'un rapport dont les fichiers ont changé. Chemins de fichiers seulement, aucune ligne.",
        )),
        Control::Kept("refreshes"),
    ),
    it(
        P::Kept,
        ROOM,
        ("At most, all together", "Au plus, en tout"),
        Some((
            "Beyond it, what was used longest ago is removed first.",
            "Au-delà, ce qui a servi il y a le plus longtemps est supprimé d'abord.",
        )),
        Control::KeptLimit,
    ),
    it(
        P::Kept,
        ROOM,
        ("Remove all", "Tout supprimer"),
        None,
        Control::ForgetKept,
    ),
    // ---------------------------------------------------------------- Global › other pages
    note(
        P::PowerQueryEditor,
        NOT_HERE,
        (
            "Query settings pane, formula bar, monospaced font, whitespace, parameters, M IntelliSense",
            "Volet des paramètres de requête, barre de formule, police à chasse fixe, espaces, paramètres, IntelliSense M",
        ),
        (
            "BIcraft's Power Query editor sets them in its own View tab.",
            "l'éditeur Power Query de BIcraft les règle dans son propre onglet Affichage.",
        ),
    ),
    note(
        P::DirectQuery,
        NOT_HERE,
        (
            "Treat SAP HANA as a relational source",
            "Traiter SAP HANA comme une source relationnelle",
        ),
        (
            "each table's storage mode is set on the table (Properties).",
            "le mode de stockage se règle sur chaque table (Propriétés).",
        ),
    ),
    note(
        P::RScripting,
        NOT_HERE,
        (
            "R home directory and R IDE",
            "Répertoire de base et environnement de R",
        ),
        (
            "BIcraft runs R scripts in Power Query only when the caller allows them, with the interpreter BICRAFT_R_HOME or the PATH names; there is no setting here yet.",
            "BIcraft n'exécute de script R dans Power Query que si l'appelant l'autorise, avec l'interpréteur que nomment BICRAFT_R_HOME ou le PATH ; il n'y a pas encore de réglage ici.",
        ),
    ),
    note(
        P::PythonScripting,
        NOT_HERE,
        (
            "Python home directory and Python IDE",
            "Répertoire de base et environnement de Python",
        ),
        (
            "BIcraft runs Python scripts in Power Query only when the caller allows them, with the interpreter BICRAFT_PYTHON_HOME or the PATH names; there is no setting here yet.",
            "BIcraft n'exécute de script Python dans Power Query que si l'appelant l'autorise, avec l'interpréteur que nomment BICRAFT_PYTHON_HOME ou le PATH ; il n'y a pas encore de réglage ici.",
        ),
    ),
    note(
        P::Security,
        NOT_HERE,
        (
            "Native database queries, certificate revocation, data extensions, map visuals",
            "Requêtes de base de données natives, révocation des certificats, extensions de données, visuels de carte",
        ),
        (
            "these options concern Power BI Desktop's own components.",
            "ces options concernent les composants de Power BI Desktop.",
        ),
    ),
    text(
        P::Network,
        PROXY,
        (
            "Web pages, web services, storage and sign-ins go through this proxy. Databases are reached directly.",
            "Les pages web, les services web, le stockage et les connexions passent par ce proxy. Les bases de données sont jointes directement.",
        ),
    ),
    it(
        P::Network,
        PROXY,
        ("Set the proxy…", "Définir le proxy…"),
        Some((
            "Without a choice here, BIcraft follows the variables HTTPS_PROXY, HTTP_PROXY, ALL_PROXY and NO_PROXY, then the proxy set in Windows or macOS. The password is kept with your sign-ins.",
            "Sans choix ici, BIcraft suit les variables HTTPS_PROXY, HTTP_PROXY, ALL_PROXY et NO_PROXY, puis le proxy réglé dans Windows ou macOS. Le mot de passe est gardé avec vos connexions.",
        )),
        Control::NetworkProxy,
    ),
    note(
        P::GlobalPrivacy,
        PRIVACY_LEVELS,
        (
            "Always combine, combine according to each file, always ignore",
            "Toujours combiner, combiner selon chaque fichier, toujours ignorer",
        ),
        (
            "BIcraft follows each file's choice (Current file › Privacy); the level you give a source in Data source settings is kept for every file.",
            "BIcraft suit le choix de chaque fichier (Fichier actuel › Confidentialité) ; le niveau donné à une source dans Paramètres de source de données vaut pour tous les fichiers.",
        ),
    ),
    it(
        P::GlobalRegional,
        LANGUAGE,
        LANGUAGE,
        Some((
            "The menus, panes and dialogs, and the text Power BI generates in visuals. Saved in BIcraft's settings; the --lang option names another one for a single window.",
            "Les menus, les volets et les boîtes de dialogue, et le texte que Power BI génère dans les visuels. Enregistré dans les paramètres de BIcraft ; l'option --lang en nomme une autre pour une seule fenêtre.",
        )),
        Control::Language,
    ),
    it(
        P::Appearance,
        LOGO,
        LOGO,
        Some((
            "Shown in the app and as the icon of its window or browser tab. The taskbar or the Dock may take it at the next start; shortcuts and menus keep the Modern logo.",
            "Affiché dans l'application et comme icône de sa fenêtre ou de l'onglet du navigateur. La barre des tâches ou le Dock peuvent ne le prendre qu'au prochain démarrage ; les raccourcis et les menus gardent le logo Moderne.",
        )),
        Control::Logo,
    ),
    note(
        P::GlobalRegional,
        NOT_HERE,
        (
            "Model language, query step names, DAX separators",
            "Langue du modèle, noms des étapes de requête, séparateurs DAX",
        ),
        (
            "each file has its model culture (Current file › Regional settings); BIcraft reads and writes DAX as the file saves it.",
            "chaque fichier a sa culture de modèle (Fichier actuel › Paramètres régionaux) ; BIcraft lit et écrit le DAX tel que le fichier l'enregistre.",
        ),
    ),
    note(
        P::Updates,
        NOT_HERE,
        ("Update notifications", "Notifications de mise à jour"),
        (
            "New versions are installed by hand.",
            "les nouvelles versions s'installent à la main.",
        ),
    ),
    note(
        P::UsageData,
        NOT_HERE,
        ("Send usage data", "Envoyer des données d'utilisation"),
        (
            "No usage data is sent.",
            "aucune donnée d'utilisation n'est envoyée.",
        ),
    ),
    note(
        P::Diagnostics,
        NOT_HERE,
        (
            "Tracing, crash dumps, query diagnostics options",
            "Traçage, vidages sur incident, options des diagnostics de requête",
        ),
        (
            "BIcraft's Performance analyzer (Optimize) times the visuals instead.",
            "l'Analyseur de performances de BIcraft (Optimiser) mesure plutôt les visuels.",
        ),
    ),
    it(
        P::Diagnostics,
        DEVELOPERS,
        (
            "Show command ids and revision numbers",
            "Afficher les identifiants de commande et les numéros de révision",
        ),
        Some((
            "For scripts and agents: the title row, the status bar and the tooltips add them. The command palette always shows the ids.",
            "Pour les scripts et les agents : la barre de titre, la barre d'état et les info-bulles les ajoutent. La palette de commandes montre toujours les identifiants.",
        )),
        check(Target::Developer),
    ),
    note(
        P::PreviewFeatures,
        NOT_HERE,
        (
            "Preview feature switches",
            "Activation des fonctionnalités en préversion",
        ),
        ("There is nothing to switch on.", "il n'y a rien à activer."),
    ),
    it(
        P::SaveRecover,
        AUTOSAVE,
        AUTOSAVE,
        Some((
            "Saves every open PBIP project, each on its own clock; PBIX and PBIT files are not offered (each save repacks the whole file). Saved in BIcraft's settings.",
            "Enregistre chaque projet PBIP ouvert, chacun à son rythme ; les fichiers PBIX et PBIT ne sont pas proposés (chaque enregistrement réécrit tout le fichier). Enregistré dans les paramètres de BIcraft.",
        )),
        Control::Autosave,
    ),
    note(
        P::SaveRecover,
        RECOVERY,
        (
            "Store auto-recovery information every N minutes",
            "Stocker les informations de récupération toutes les N minutes",
        ),
        (
            "Each unsaved edit is kept as it is made (Current file › Auto recovery).",
            "chaque modification non enregistrée est gardée au moment où elle est faite (Fichier actuel › Récupération automatique).",
        ),
    ),
    note(
        P::SaveRecover,
        NOT_HERE,
        (
            "Default local file location, report backup folder",
            "Emplacement local par défaut, dossier de sauvegarde des rapports",
        ),
        (
            "Save As asks for the folder each time.",
            "Enregistrer sous demande le dossier à chaque fois.",
        ),
    ),
    it(
        P::GlobalReport,
        FORMULAS,
        (
            "Format each formula when it is saved",
            "Mettre en forme chaque formule à l'enregistrement",
        ),
        Some((
            "The formula bar lays out the DAX of a measure, a column or a table as its Format DAX button does. A formula with an error stays as you typed it.",
            "La barre de formule met en forme le DAX d'une mesure, d'une colonne ou d'une table comme son bouton Mettre en forme le DAX. Une formule qui contient une erreur reste telle que vous l'avez saisie.",
        )),
        check(Target::FormatDax),
    ),
    note(
        P::GlobalReport,
        NOT_HERE,
        (
            "Smart guides, page alignment, format pane subcategories, start screen",
            "Repères intelligents, alignement de la page, sous-catégories du volet Format, écran de démarrage",
        ),
        (
            "The window preferences (theme, panes, saving) are always kept.",
            "les préférences de fenêtre (thème, volets, enregistrement) sont toujours gardées.",
        ),
    ),
    note(
        P::Assistant,
        NOT_HERE,
        ("AI assistant", "Assistant IA"),
        (
            "AI agents work through bicraft-cli mcp.",
            "les agents IA passent par bicraft-cli mcp.",
        ),
    ),
    // ---------------------------------------------------------------- Current file › Data load
    it(
        P::FileDataLoad,
        RELATIONSHIPS,
        (
            "Import relationships from data sources on first load",
            "Importer les relations des sources de données au premier chargement",
        ),
        Some((
            "On, a refresh makes the foreign keys of SQL Server, PostgreSQL and MySQL sources relationships between the tables it loads for the first time.",
            "Activée, une actualisation fait des clés étrangères des sources SQL Server, PostgreSQL et MySQL des relations entre les tables chargées pour la première fois.",
        )),
        check(Target::Model("relationship_import")),
    ),
    it(
        P::FileDataLoad,
        RELATIONSHIPS,
        (
            "Update or delete relationships when refreshing data",
            "Mettre à jour ou supprimer les relations à l'actualisation",
        ),
        Some((
            "On, a refresh updates or deletes the relationships imported from the sources as their keys change; the ones you made stay.",
            "Activée, une actualisation met à jour ou supprime les relations importées des sources quand leurs clés changent ; celles que vous avez créées restent.",
        )),
        check(Target::Model("relationship_refresh")),
    ),
    it(
        P::FileDataLoad,
        RELATIONSHIPS,
        (
            "Autodetect new relationships after data is loaded",
            "Détecter les nouvelles relations après le chargement",
        ),
        Some((
            "On, a refresh adds the relationships Autodetect finds for the tables it loads for the first time.",
            "Activée, une actualisation ajoute les relations que la détection trouve pour les tables chargées pour la première fois.",
        )),
        check(Target::Model("autodetect_relationships")),
    ),
    text(
        P::FileDataLoad,
        RELATIONSHIPS,
        (
            "A PBIP project saves these options in its editor settings, a PBIX file in its Settings part.",
            "Un projet PBIP enregistre ces options dans ses paramètres d'éditeur, un fichier PBIX dans sa partie Settings.",
        ),
    ),
    it(
        P::FileDataLoad,
        TIME_INTEL,
        (
            "Auto date/time for this file",
            "Date/heure automatique pour ce fichier",
        ),
        Some((
            "On, each date column of an imported table gets a hidden date table (Year, Quarter, Month, Day), now and when data is loaded; off removes them.",
            "Activée, chaque colonne de date d'une table importée reçoit une table de dates masquée (Année, Trimestre, Mois, Jour), maintenant et au chargement des données ; désactivée, elles sont supprimées.",
        )),
        check(Target::Model("auto_date_time")),
    ),
    text(
        P::FileDataLoad,
        PARALLEL,
        (
            "How many import tables a refresh loads at once; Default uses the machine's cores, at most 8. Saved in the model.",
            "Nombre de tables importées qu'une actualisation charge à la fois ; Par défaut utilise les cœurs de la machine, 8 au plus. Enregistré dans le modèle.",
        ),
    ),
    it(
        P::FileDataLoad,
        PARALLEL,
        ("Default", "Par défaut"),
        None,
        radio(Target::Model("parallel_loading"), V::N(0)),
    ),
    it(
        P::FileDataLoad,
        PARALLEL,
        ("One table at a time", "Une table à la fois"),
        None,
        radio(Target::Model("parallel_loading"), V::N(1)),
    ),
    it(
        P::FileDataLoad,
        PARALLEL,
        ("Custom", "Personnalisé"),
        None,
        radio(Target::Model("parallel_loading"), V::N(4)),
    ),
    it(
        P::FileDataLoad,
        PARALLEL,
        (
            "Most tables loaded at once",
            "Nombre maximal de tables chargées à la fois",
        ),
        None,
        Control::ParallelCount,
    ),
    note(
        P::FileDataLoad,
        OTHER_LOAD,
        (
            "Type detection for this file",
            "Détection des types pour ce fichier",
        ),
        (
            "BIcraft applies the choice of Global › Data load to every file.",
            "BIcraft applique à tous les fichiers le choix de Global › Chargement des données.",
        ),
    ),
    note(
        P::FileDataLoad,
        OTHER_LOAD,
        ("Background data", "Données en arrière-plan"),
        (
            "BIcraft reads a preview only when you open a query or the Navigator.",
            "BIcraft ne lit un aperçu qu'à l'ouverture d'une requête ou du Navigateur.",
        ),
    ),
    note(
        P::FileDataLoad,
        OTHER_LOAD,
        (
            "Questions in natural language (Q&A) and shared synonyms",
            "Questions en langage naturel (Q&A) et synonymes partagés",
        ),
        ("There is no question box.", "il n'y a pas de zone de questions."),
    ),
    // ---------------------------------------------------------------- Current file › Regional
    text(
        P::FileRegional,
        MODEL_CULTURE,
        (
            "The model's culture: how its numbers and dates are written and read, and the language of its own names.",
            "La culture du modèle : comment ses nombres et ses dates s'écrivent et se lisent, et la langue de ses propres noms.",
        ),
    ),
    it(
        P::FileRegional,
        MODEL_CULTURE,
        MODEL_CULTURE,
        None,
        Control::Culture {
            target: Target::Model("culture"),
            empty: None,
        },
    ),
    it(
        P::FileRegional,
        FORMATS,
        (
            "Default locale for format strings",
            "Paramètres régionaux par défaut des chaînes de format",
        ),
        Some((
            "Saved with the report: the culture of the dates and numbers its format strings write; Automatic follows each reader's language.",
            "Enregistré avec le rapport : la culture des dates et des nombres qu'écrivent ses chaînes de format ; Automatique suit la langue de chaque lecteur.",
        )),
        Control::Culture {
            target: Target::Report("locale"),
            empty: Some(("Automatic", "Automatique")),
        },
    ),
    it(
        P::FileRegional,
        FORMATS,
        (
            "Show values without display units by default",
            "Afficher les valeurs sans unité d'affichage par défaut",
        ),
        None,
        check(Target::Report("display_units_none")),
    ),
    // ---------------------------------------------------------------- Current file › Privacy
    text(
        P::FilePrivacy,
        PRIVACY_LEVELS,
        (
            "How this file's queries combine data from sources with different privacy levels. Saved with the file; a file that ignores the levels does so only once you choose it here.",
            "Comment les requêtes de ce fichier combinent des données de sources de niveaux de confidentialité différents. Enregistré avec le fichier ; un fichier qui ignore les niveaux ne le fait qu'une fois ce choix fait ici.",
        ),
    ),
    it(
        P::FilePrivacy,
        PRIVACY_LEVELS,
        (
            "Combine data according to each source's privacy level",
            "Combiner les données selon le niveau de confidentialité de chaque source",
        ),
        None,
        radio(Target::Firewall, V::B(false)),
    ),
    it(
        P::FilePrivacy,
        PRIVACY_LEVELS,
        (
            "Ignore the privacy levels: data of any source may be sent to another source",
            "Ignorer les niveaux de confidentialité : les données d'une source peuvent être envoyées à une autre source",
        ),
        None,
        radio(Target::Firewall, V::B(true)),
    ),
    it(
        P::FilePrivacy,
        PRIVACY_LEVELS,
        (
            "⚠ This file asks to ignore the privacy levels. They are still enforced: choose Ignore to confirm it for this session.",
            "⚠ Ce fichier demande d'ignorer les niveaux de confidentialité. Ils restent appliqués : choisissez Ignorer pour le confirmer pour cette session.",
        ),
        None,
        Control::FirewallAsk,
    ),
    it(
        P::FilePrivacy,
        PRIVACY_LEVELS,
        ("Data source settings", "Paramètres de source de données"),
        Some((
            "Each data source's privacy level is set in Data source settings; when queries combine sources, the privacy firewall applies the levels unless this file ignores them.",
            "Le niveau de confidentialité de chaque source de données se règle dans Paramètres de source de données ; quand des requêtes combinent des sources, le pare-feu de confidentialité applique ces niveaux, sauf si ce fichier les ignore.",
        )),
        Control::SourceSettings,
    ),
    // ---------------------------------------------------------------- Current file › Auto recovery
    it(
        P::AutoRecovery,
        RECOVERY,
        (
            "Auto-recovery for this file",
            "Récupération automatique de ce fichier",
        ),
        None,
        Control::RecoveryStatus,
    ),
    note(
        P::AutoRecovery,
        RECOVERY,
        (
            "Turn off auto recovery for this file",
            "Désactiver la récupération automatique pour ce fichier",
        ),
        (
            "The unsaved edits of every file are kept; Close without saving discards them.",
            "Les modifications non enregistrées de chaque fichier sont gardées ; Fermer sans enregistrer les abandonne.",
        ),
    ),
    // ---------------------------------------------------------------- Current file › Semantic model
    it(
        P::SemanticModel,
        IMPLICIT,
        (
            "Discourage implicit measures",
            "Déconseiller les mesures implicites",
        ),
        Some((
            "Saved with the model: Power BI Desktop then adds a column to a visual's values only through a measure; BIcraft's Build pane does not enforce it yet.",
            "Enregistré avec le modèle : Power BI Desktop n'ajoute alors une colonne aux valeurs d'un visuel que par une mesure ; le volet Générer de BIcraft ne l'impose pas encore.",
        )),
        check(Target::Model("discourage_implicit_measures")),
    ),
    text(
        P::SemanticModel,
        SEVERAL_ITEMS,
        (
            "What a measure gives then, for a group that has no expression of its own for it. Saved in the model.",
            "Ce que donne alors une mesure, pour un groupe qui n'a pas d'expression à lui pour ce cas. Enregistré dans le modèle.",
        ),
    ),
    it(
        P::SemanticModel,
        SEVERAL_ITEMS,
        (
            "The measure, as without the group",
            "La mesure, comme sans le groupe",
        ),
        None,
        radio(Target::Model(SEVERAL), V::S("automatic")),
    ),
    it(
        P::SemanticModel,
        SEVERAL_ITEMS,
        ("A blank", "Un vide"),
        None,
        radio(Target::Model(SEVERAL), V::S("visual")),
    ),
    note(
        P::SemanticModel,
        NOT_HERE,
        (
            "SAP variables, prevent DirectQuery connections",
            "Variables SAP, empêcher les connexions DirectQuery",
        ),
        (
            "each table's storage mode is set on the table (Properties); BIcraft has no setting for SAP variables.",
            "le mode de stockage se règle sur chaque table (Propriétés) ; BIcraft n'a pas de réglage pour les variables SAP.",
        ),
    ),
    // ---------------------------------------------------------------- Current file › Query reduction
    text(
        P::QueryReduction,
        REDUCE,
        (
            "Fewer queries while readers select: what the Optimize ribbon's presets set.",
            "Moins de requêtes pendant les sélections des lecteurs : ce que règlent les préréglages du ruban Optimiser.",
        ),
    ),
    it(
        P::QueryReduction,
        REDUCE,
        (
            "Disable cross highlighting/filtering by default",
            "Désactiver par défaut la sélection et le filtrage croisés",
        ),
        None,
        check(Target::QueryReduction("disable_cross_highlighting")),
    ),
    it(
        P::QueryReduction,
        SLICERS,
        (
            "Instantly apply slicer changes",
            "Appliquer immédiatement les changements des segments",
        ),
        None,
        radio(Target::QueryReduction("slicers"), V::S("instantly")),
    ),
    it(
        P::QueryReduction,
        SLICERS,
        (
            "Add an Apply button to each slicer",
            "Ajouter un bouton Appliquer à chaque segment",
        ),
        None,
        radio(Target::QueryReduction("slicers"), V::S("apply_button")),
    ),
    it(
        P::QueryReduction,
        FILTERS,
        (
            "Instantly apply basic filter changes",
            "Appliquer immédiatement les changements des filtres de base",
        ),
        None,
        radio(Target::QueryReduction("filters"), V::S("instantly")),
    ),
    it(
        P::QueryReduction,
        FILTERS,
        (
            "Add an Apply button to each basic filter",
            "Ajouter un bouton Appliquer à chaque filtre de base",
        ),
        None,
        radio(Target::QueryReduction("filters"), V::S("apply_buttons")),
    ),
    it(
        P::QueryReduction,
        FILTERS,
        (
            "Add a single Apply button to the filter pane to apply changes at once",
            "Ajouter un seul bouton Appliquer au volet Filtres pour appliquer les changements en une fois",
        ),
        None,
        radio(Target::QueryReduction("filters"), V::S("single_button")),
    ),
    // ---------------------------------------------------------------- Current file › Report settings
    text(
        P::ReportSettings,
        PERSISTENT,
        (
            "Settings of the current file, saved with its report.",
            "Paramètres du fichier actif, enregistrés avec son rapport.",
        ),
    ),
    it(
        P::ReportSettings,
        PERSISTENT,
        (
            "Don't allow end users to save filters on this file in the Power BI service",
            "Ne pas autoriser les utilisateurs finaux à enregistrer les filtres de ce fichier dans le service Power BI",
        ),
        None,
        Control::Check {
            target: Target::Report("persistent_filters"),
            on: V::B(false),
            off: V::B(true),
        },
    ),
    it(
        P::ReportSettings,
        VISUALS,
        (
            "Hide the visual header from report readers",
            "Masquer l'en-tête des visuels aux lecteurs du rapport",
        ),
        None,
        check(Target::Report("hide_visual_header")),
    ),
    it(
        P::ReportSettings,
        VISUALS,
        (
            "Use the modern visual header and its formatting options",
            "Utiliser l'en-tête de visuel moderne et ses options de mise en forme",
        ),
        None,
        check(Target::Report("modern_visual_header")),
    ),
    it(
        P::ReportSettings,
        VISUALS,
        (
            "Change default visual interaction from cross highlighting to cross filtering",
            "Remplacer l'interaction par défaut des visuels (sélection croisée) par le filtrage croisé",
        ),
        None,
        Control::Check {
            target: Target::Report("default_interaction"),
            on: V::S("filter"),
            off: V::S("highlight"),
        },
    ),
    it(
        P::ReportSettings,
        VISUALS,
        (
            "Drilling filters other visuals",
            "L'exploration filtre les autres visuels",
        ),
        None,
        check(Target::Report("drill_filters_other_visuals")),
    ),
    it(
        P::ReportSettings,
        EXPORT,
        (
            "Allow summarized data only",
            "Autoriser les données résumées seulement",
        ),
        None,
        radio(Target::ExportData, V::S("AllowSummarized")),
    ),
    it(
        P::ReportSettings,
        EXPORT,
        (
            "Allow summarized and underlying data",
            "Autoriser les données résumées et sous-jacentes",
        ),
        None,
        radio(Target::ExportData, V::S("AllowSummarizedAndUnderlying")),
    ),
    it(
        P::ReportSettings,
        EXPORT,
        (
            "Don't allow exporting data",
            "Ne pas autoriser l'export des données",
        ),
        None,
        radio(Target::ExportData, V::S("None")),
    ),
    it(
        P::ReportSettings,
        FILTERING,
        (
            "Allow users to change filter types",
            "Autoriser les utilisateurs à changer les types de filtre",
        ),
        None,
        check(Target::Report("allow_change_filter_types")),
    ),
    it(
        P::ReportSettings,
        FILTERING,
        (
            "Show the Filters pane to report readers",
            "Afficher le volet Filtres aux lecteurs du rapport",
        ),
        None,
        check(Target::Report("filter_pane_visible")),
    ),
    it(
        P::ReportSettings,
        FILTERING,
        (
            "Show a search box in the Filters pane",
            "Afficher une zone de recherche dans le volet Filtres",
        ),
        None,
        check(Target::Report("filter_pane_search")),
    ),
    it(
        P::ReportSettings,
        DRILLTHROUGH,
        (
            "Let visuals drill through to pages of other reports",
            "Permettre aux visuels d'extraire vers les pages d'autres rapports",
        ),
        None,
        check(Target::Report("cross_report_drillthrough")),
    ),
    it(
        P::ReportSettings,
        PERSONALIZE,
        (
            "Let report readers personalize the visuals",
            "Permettre aux lecteurs du rapport de personnaliser les visuels",
        ),
        None,
        check(Target::Report("personalize_visuals")),
    ),
    it(
        P::ReportSettings,
        DEVELOP,
        (
            "Developer mode, to test custom visuals being written",
            "Mode développeur, pour tester les visuels personnalisés en cours d'écriture",
        ),
        None,
        check(Target::Report("developer_mode")),
    ),
    it(
        P::ReportSettings,
        TOOLTIPS,
        ("Use the enhanced tooltips", "Utiliser les info-bulles enrichies"),
        None,
        check(Target::Report("enhanced_tooltips")),
    ),
    it(
        P::ReportSettings,
        TOOLTIPS,
        (
            "Scale tooltips with the canvas zoom",
            "Adapter les info-bulles au zoom du canevas",
        ),
        None,
        check(Target::Report("scaled_tooltips")),
    ),
    it(
        P::ReportSettings,
        FIELDS,
        (
            "Show the default summarization in field names",
            "Afficher l'agrégation par défaut dans le nom des champs",
        ),
        None,
        check(Target::Report("default_aggregate_names")),
    ),
    it(
        P::ReportSettings,
        FIELDS,
        (
            "Field parameters: don't keep the level and expanded state of hierarchies",
            "Paramètres de champ : ne pas conserver le niveau et l'état développé des hiérarchies",
        ),
        None,
        check(Target::Report("field_parameter_skip_levels")),
    ),
    it(
        P::ReportSettings,
        SERVICE,
        (
            "Allow comments on this report in the Power BI service",
            "Autoriser les commentaires sur ce rapport dans le service Power BI",
        ),
        None,
        check(Target::Report("comments")),
    ),
    it(
        P::ReportSettings,
        SERVICE,
        (
            "Allow insights to be computed in the background after a refresh",
            "Autoriser le calcul d'analyses en arrière-plan après une actualisation",
        ),
        None,
        check(Target::Report("automated_insights")),
    ),
    text(
        P::ReportSettings,
        VIEWER,
        (
            "BIcraft's viewer applies the interactions, the visual header, the Filters pane's visibility, search and filter types, and what readers may export; the other settings are saved with the report for the Power BI service and Desktop.",
            "La visionneuse de BIcraft applique les interactions, l'en-tête des visuels, la visibilité, la recherche et les types de filtre du volet Filtres, et ce que les lecteurs peuvent exporter ; les autres paramètres sont enregistrés avec le rapport pour le service Power BI et Desktop.",
        ),
    ),
];

/// The dialog while it is open (pure view state; nothing runs before OK).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dialog {
    pub page: Page,
    /// The values changed, by where they go.
    pub pending: BTreeMap<Target, Value>,
    /// Save automatically, when changed.
    pub autosave: Option<Autosave>,
    /// The interface's language, when changed: its tag, empty for the system's.
    pub language: Option<String>,
    /// The logo's style, when changed: shown at once, kept by OK.
    pub logo: Option<Logo>,
    /// The search box's words.
    pub query: String,
    /// The setting to scroll to and focus at the next frame (an index of [`ITEMS`]).
    pub reveal: Option<usize>,
    /// The setting marked, until when (egui time).
    pub flash: Option<(usize, f64)>,
    /// Focus the search box at the next frame (Ctrl+F).
    pub focus_search: bool,
    /// Focus the first result at the next frame (Down arrow in the box).
    focus_result: bool,
    /// Whether the search box had the focus at the last frame (Escape then clears it).
    search_had_focus: bool,
    /// Focus the page's row at the first frame, as Desktop opens with the list focused.
    opened: bool,
}

impl Dialog {
    /// How many changes OK applies.
    pub fn changes(&self) -> usize {
        self.pending.len()
            + usize::from(self.autosave.is_some())
            + usize::from(self.language.is_some())
            + usize::from(self.logo.is_some())
    }
}

/// Opens the dialog on `page` (File › Options and settings › Options and the Settings button open
/// [`Page::start`]; Optimize › Customize opens Query reduction).
pub fn open(app: &mut App, page: Page) {
    app.cmd.options = Some(Dialog {
        page,
        opened: true,
        ..Dialog::default()
    });
    kept_page::ask(app);
}

/// The search box's id (Ctrl+F gives it the focus).
fn search_id() -> Id {
    Id::unique("bicraft-options-search")
}

fn row_id(page: Page) -> Id {
    Id::unique(("bicraft-options-page", page))
}

fn result_id(i: usize) -> Id {
    Id::unique(("bicraft-options-result", i))
}

// ---------------------------------------------------------------- values

fn snap(app: &App) -> Option<&Value> {
    app.loaded.as_ref().map(|l| l.snap.as_ref())
}

fn has_report(s: &Value) -> bool {
    s.get("report").is_some_and(|r| !r.is_null())
}

/// The file's (or the window's) value of `target`; `None` when the file has no such thing (no
/// model, no report).
fn read(app: &App, target: Target) -> Option<Value> {
    match target {
        Target::TypeDetection => return Some(json!(!app.prefs.no_type_detection)),
        Target::FormatDax => return Some(json!(app.prefs.format_on_commit)),
        Target::Developer => return Some(json!(app.prefs.developer)),
        Target::Kept(kind) => return kept_page::keeps(app, kind),
        Target::KeptLimit => return kept_page::limit(app),
        _ => {}
    }
    let s = snap(app)?;
    match target {
        Target::Report(p) => has_report(s).then(|| {
            s.pointer(&format!("/report/settings/{p}"))
                .cloned()
                .unwrap_or(Value::Null)
        }),
        Target::ExportData => has_report(s).then(|| json!(crate::export_dialog::mode(app))),
        Target::QueryReduction(p) => has_report(s).then(|| {
            let v = s.pointer(&format!("/report/settings/query_reduction/{p}"));
            match (p, v) {
                (_, Some(v)) if !v.is_null() => v.clone(),
                ("disable_cross_highlighting", _) => json!(false),
                _ => json!("instantly"),
            }
        }),
        Target::Model(p) => s
            .get("model")
            .filter(|m| m.is_object())
            .map(|m| m.get(p).cloned().unwrap_or(Value::Null)),
        Target::Firewall => {
            let asked = s.pointer("/model/ignore_privacy_levels")?.as_bool() == Some(true);
            let confirmed = s
                .pointer("/model/ignore_privacy_levels_confirmed")
                .and_then(Value::as_bool)
                == Some(true);
            Some(json!(asked && confirmed))
        }
        Target::Kept(_)
        | Target::KeptLimit
        | Target::TypeDetection
        | Target::FormatDax
        | Target::Developer => None,
    }
}

/// What the control shows: the pending value, else the file's.
fn value(app: &App, d: &Dialog, target: Target) -> Option<Value> {
    d.pending.get(&target).cloned().or_else(|| read(app, target))
}

/// A change: pending, unless it takes the value back to the file's.
fn set(app: &App, d: &mut Dialog, target: Target, v: Value) {
    if read(app, target).as_ref() == Some(&v) {
        d.pending.remove(&target);
    } else {
        d.pending.insert(target, v);
    }
}

/// Whether the radio `value` of `target` is the one chosen in `cur` (Custom parallel loading is
/// any count of two or more).
fn radio_on(target: Target, cur: &Value, value: V) -> bool {
    match (target, value) {
        (Target::Model("parallel_loading"), V::N(n)) if n >= 2 => cur.as_u64().is_some_and(|c| c >= 2),
        (Target::Model("parallel_loading"), V::N(0)) => cur.as_u64().unwrap_or(0) == 0,
        // (what is not set, and `nonVisual`, are the default's behaviour)
        (Target::Model(SEVERAL), V::S("automatic")) => *cur != json!("visual"),
        _ => *cur == value.json(),
    }
}

/// The commands OK runs: one per command (and kind of things kept) with every parameter changed, in a stable
/// order.
pub fn calls(d: &Dialog) -> Vec<Call> {
    let mut by: BTreeMap<(&'static str, Option<&'static str>), Map<String, Value>> = BTreeMap::new();
    for (target, v) in &d.pending {
        if let Some((id, param)) = target.command() {
            let kind = match target {
                Target::Kept(kind) => Some(*kind),
                _ => None,
            };
            let p = by.entry((id, kind)).or_default();
            p.insert(param.to_string(), v.clone());
            if let Some(kind) = kind {
                p.insert("kind".into(), json!(kind));
            }
        }
    }
    by.into_iter()
        .map(|((id, _), p)| Call {
            id,
            params: Value::Object(p),
        })
        .collect()
}

/// OK: the window preferences, then the commands.
fn apply(app: &mut App, d: &Dialog) {
    let mut prefs = false;
    if let Some(on) = d.pending.get(&Target::TypeDetection).and_then(Value::as_bool) {
        app.prefs.no_type_detection = !on;
        prefs = true;
    }
    if let Some(on) = d.pending.get(&Target::FormatDax).and_then(Value::as_bool) {
        app.prefs.format_on_commit = on;
        prefs = true;
    }
    if let Some(on) = d.pending.get(&Target::Developer).and_then(Value::as_bool) {
        app.prefs.developer = on;
        prefs = true;
    }
    if let Some(a) = d.autosave.filter(|a| *a != app.prefs.autosave) {
        app.prefs.autosave = a;
        prefs = true;
    }
    if prefs {
        app.save_prefs();
    }
    if let Some(tag) = &d.language {
        app.set_language(tag);
    }
    if let Some(logo) = d.logo {
        app.set_logo(logo);
    }
    for c in calls(d) {
        app.run(c, Then::Nothing);
    }
}

// ---------------------------------------------------------------- search

/// Lower case without accents, so "Detection" finds "Détection" and "CROISE" "croisé".
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => out.push('a'),
            'ç' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' => out.push('i'),
            'ñ' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            '’' => out.push('\''),
            c => out.push(c),
        }
    }
    out
}

fn push(h: &mut String, l: Lang, t: EnFr) {
    h.push_str(l.t(t.0, t.1));
    h.push(' ');
    if l != Lang::En {
        h.push_str(t.0);
        h.push(' ');
    }
}

/// The words item `i` is found by: its page, section, label and helper text, the paragraphs of
/// its section, and for a note "not applied", in the window's language and in English.
fn haystack(i: usize, l: Lang) -> String {
    let Some(item) = ITEMS.get(i) else {
        return String::new();
    };
    let mut h = String::new();
    push(&mut h, l, item.page.text());
    push(&mut h, l, item.section);
    push(&mut h, l, item.label);
    if let Some(help) = item.help {
        push(&mut h, l, help);
    }
    for t in ITEMS
        .iter()
        .filter(|t| matches!(t.control, Control::Text) && t.page == item.page && t.section == item.section)
    {
        push(&mut h, l, t.label);
    }
    if item.control == Control::NotApplied {
        push(&mut h, l, ("Not applied by BIcraft", "Non appliqué par BIcraft"));
    }
    fold(&h)
}

/// The options (indexes of [`ITEMS`]) whose words hold every word of `query`, in page order.
pub fn search(l: Lang, query: &str) -> Vec<usize> {
    let words: Vec<String> = fold(query).split_whitespace().map(str::to_string).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<usize> = (0..ITEMS.len())
        .filter(|&i| ITEMS.get(i).is_some_and(Item::listed))
        .filter(|&i| {
            let h = haystack(i, l);
            words.iter().all(|w| h.contains(w.as_str()))
        })
        .collect();
    out.sort_by_key(|&i| ITEMS.get(i).map(|t| t.page));
    out.truncate(MAX_RESULTS);
    out
}

/// "3 settings match", or the empty state with the words.
fn count_text(l: Lang, n: usize, query: &str) -> String {
    if n == 0 {
        crate::tr!(
            l,
            "No setting matches “{query}”",
            "Aucun paramètre ne correspond à « {query} »",
            query = query.trim()
        )
    } else {
        crate::trn!(
            l,
            n,
            ["{n} setting matches", "{n} settings match"],
            ["{n} paramètre correspond", "{n} paramètres correspondent"]
        )
    }
}

// ---------------------------------------------------------------- drawing

#[derive(Clone, Copy, PartialEq, Eq)]
enum Out {
    Stay,
    Ok,
    Cancel,
}

/// Draws the dialog while it is open; OK applies the changes, Cancel and Escape drop them.
pub fn show(app: &mut App, ctx: &egui::Context) {
    // the proxy's form, opened from here, is alone until it closes
    if app.form.is_some() {
        return;
    }
    let Some(mut d) = app.cmd.options.take() else {
        return;
    };
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let now = ctx.input(|i| i.time);
    // keys read before the widgets act on them
    let popup = egui::Popup::is_any_open(ctx);
    let esc = !popup && ctx.input(|i| i.key_pressed(Key::Escape));
    let enter = !popup && ctx.input(|i| i.key_pressed(Key::Enter));
    let down = ctx.input(|i| i.key_pressed(Key::ArrowDown));
    if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
        d.focus_search = true;
    }
    let focused = ctx.memory(|m| m.focused());
    let mut out = Out::Stay;
    // with no file, the pages of the current file are not there
    let has_doc = app.has_doc();
    if !has_doc && d.page.scope() == Scope::File {
        d.page = Page::start(false);
    }
    let mut results = search(l, &d.query);
    results.retain(|&i| has_doc || ITEMS.get(i).is_some_and(|it| it.page.scope() == Scope::Global));
    if esc {
        if d.search_had_focus && !d.query.is_empty() {
            d.query.clear();
            d.focus_search = true;
        } else {
            out = Out::Cancel;
        }
    } else if enter && d.search_had_focus && !d.query.trim().is_empty() {
        if let Some(&i) = results.first() {
            choose(&mut d, i, now);
        }
    } else if enter && focused.is_none() {
        out = Out::Ok;
    }
    if down && d.search_had_focus && !results.is_empty() {
        d.focus_result = true;
    }
    let area = ctx.content_rect();
    let w = (area.width() - 48.0).clamp(MIN_W, MAX_W);
    let h = (area.height() - 64.0).clamp(MIN_H, MAX_H);
    let nav_w = NAV_W.min(w * 0.36);
    let mut open_sources = false;
    let title = l.t("Options", "Options");
    egui::Window::new(title)
        .id(Id::unique("bicraft-options-dialog"))
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .fixed_size(vec2(w, h))
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, -12.0))
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
            // the title and the close button
            ui.horizontal(|ui| {
                ui.set_height(HEAD_H - 8.0);
                ui.label(RichText::new(title).font(theme::bold(TITLE_PT)).color(t.text));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let (rect, r) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
                    let close = l.t("Close", "Fermer");
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, close));
                    if r.hovered() {
                        ui.painter().rect_filled(rect, 4.0, t.hover);
                    }
                    icons::paint(ui.painter(), rect.shrink(5.0), Icon::Close, t.text_dim, false);
                    if r.on_hover_text(l.t("Cancel (Esc)", "Annuler (Échap)")).clicked() {
                        out = Out::Cancel;
                    }
                });
            });
            let body_h = (h - HEAD_H - FOOT_H).max(120.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(nav_w);
                    ui.set_height(body_h);
                    nav(ui, &mut d, l, &t, &results, has_doc, now, body_h);
                });
                let (rect, _) = ui.allocate_exact_size(vec2(13.0, body_h), Sense::hover());
                ui.painter().vline(
                    rect.center().x,
                    rect.y_range(),
                    egui::Stroke::new(1.0, t.separator),
                );
                ui.vertical(|ui| {
                    ui.set_height(body_h);
                    page(app, ui, &mut d, l, &t, now, body_h, &mut open_sources);
                });
            });
            // OK and Cancel at the bottom right; the number of changes at the left
            let primary = widgets::Primary {
                label: l.t("OK", "OK"),
                enabled: true,
                why: "",
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |ui| {
                let n = d.changes();
                if n > 0 {
                    let words = crate::trn!(
                        l,
                        n,
                        ["{n} change, applied by OK", "{n} changes, applied by OK"],
                        [
                            "{n} modification, appliquée par OK",
                            "{n} modifications, appliquées par OK"
                        ]
                    );
                    ui.label(RichText::new(words).font(theme::font(SMALL_PT)).color(t.text_dim));
                }
            });
            if footer.cancel.clicked() {
                out = Out::Cancel;
            }
            if footer.ok() {
                out = Out::Ok;
            }
        });
    d.search_had_focus = ctx.memory(|m| m.has_focus(search_id()));
    if d.flash.is_some_and(|(_, until)| until > now) {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    match out {
        Out::Ok => apply(app, &d),
        Out::Cancel => {}
        Out::Stay => app.cmd.options = Some(d),
    }
    if open_sources {
        crate::source_settings::open(app);
    }
}

/// A result chosen: its page opens, the setting scrolls into view, takes the focus and is marked.
fn choose(d: &mut Dialog, i: usize, now: f64) {
    if let Some(item) = ITEMS.get(i) {
        d.page = item.page;
        d.reveal = Some(i);
        d.flash = Some((i, now + FLASH_SECS));
    }
}

/// A row of the page list or of the results: painted as Desktop's list (a fill and an accent bar
/// at the left when selected), a tab of the dialog for a screen reader.
fn row(ui: &mut Ui, id: Id, label: &str, name: &str, selected: bool, t: &Tokens) -> Response {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::hover());
    let r = ui.interact(rect, id, Sense::click());
    crate::widgets::is_tab(&r, selected, name);
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 3.0, t.selected);
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(3.0, rect.height())),
            1.5,
            t.accent,
        );
    } else if r.hovered() {
        p.rect_filled(rect, 3.0, t.hover);
    }
    let font = if selected {
        theme::bold(BODY_PT)
    } else {
        theme::font(BODY_PT)
    };
    p.with_clip_rect(rect.shrink2(vec2(4.0, 0.0))).text(
        pos2(rect.left() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        t.text,
    );
    r
}

/// The left column: the search box, then the pages under GLOBAL and CURRENT FILE, or the results
/// grouped by page while words are typed.
#[allow(clippy::too_many_arguments)]
fn nav(ui: &mut Ui, d: &mut Dialog, l: Lang, t: &Tokens, results: &[usize], has_doc: bool, now: f64, h: f32) {
    ui.spacing_mut().item_spacing.y = 1.0;
    let name = l.t("Search settings", "Rechercher un paramètre");
    let r = ui.add(
        crate::text_box::TextEdit::singleline(&mut d.query)
            .id(search_id())
            .char_limit(200)
            .hint_text(format!("🔍 {name}"))
            .desired_width(ui.available_width()),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
    if std::mem::take(&mut d.focus_search) {
        r.request_focus();
    }
    let searching = !d.query.trim().is_empty();
    if searching {
        // the count, a polite live region a screen reader reads as it changes
        let said = count_text(l, results.len(), &d.query);
        let c = ui.label(RichText::new(&said).font(theme::font(SMALL_PT)).color(t.text_dim));
        crate::keyboard::live_region(ui.ctx(), c.id, &said);
    }
    ui.add_space(6.0);
    egui::ScrollArea::vertical()
        .id_salt("bicraft-options-nav")
        .auto_shrink([false, false])
        .max_height((h - 40.0).max(60.0))
        .show(ui, |ui| {
            if searching {
                let mut last: Option<Page> = None;
                for (n, &i) in results.iter().enumerate() {
                    let Some(item) = ITEMS.get(i) else { continue };
                    if last != Some(item.page) {
                        last = Some(item.page);
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(item.page.accessible_name(l))
                                .font(theme::bold(SMALL_PT))
                                .color(t.text_dim),
                        );
                    }
                    let label = l.t(item.label.0, item.label.1);
                    let chosen =
                        d.reveal == Some(i) || d.flash.is_some_and(|(f, until)| f == i && until > now);
                    // the page in the name too: both scopes have pages of the same name
                    let name = format!("{label}, {}", item.page.accessible_name(l));
                    let r = row(ui, result_id(i), label, &name, chosen, t);
                    if n == 0 && std::mem::take(&mut d.focus_result) {
                        r.request_focus();
                    }
                    if r.clicked() {
                        choose(d, i, now);
                    }
                }
                return;
            }
            let scopes = if has_doc {
                &[Scope::Global, Scope::File][..]
            } else {
                &[Scope::Global][..]
            };
            for &scope in scopes {
                ui.add_space(if scope == Scope::Global { 2.0 } else { 11.0 });
                ui.label(
                    RichText::new(scope.heading(l))
                        .font(theme::bold(SMALL_PT))
                        .color(t.text),
                );
                ui.add_space(2.0);
                for p in Page::ALL.iter().copied().filter(|p| p.scope() == scope) {
                    let on = d.page == p;
                    let r = row(ui, row_id(p), p.label(l), &p.accessible_name(l), on, t);
                    if on && std::mem::take(&mut d.opened) {
                        r.request_focus();
                    }
                    if r.clicked() && !on {
                        d.page = p;
                        d.reveal = None;
                    }
                }
            }
        });
}

/// The command `target` runs and whether it can run now.
fn state(app: &App, target: Target) -> Result<(), String> {
    match target {
        Target::Kept(kind) => kept_page::refusal(app, kind)?,
        Target::KeptLimit => kept_page::limit_refusal(app)?,
        _ => {}
    }
    match target.command() {
        Some((id, _)) => crate::ribbon::state(app, id),
        None => Ok(()),
    }
}

fn item_target(item: &Item) -> Option<Target> {
    match item.control {
        Control::Check { target, .. } | Control::Radio { target, .. } | Control::Culture { target, .. } => {
            Some(target)
        }
        Control::ParallelCount => Some(Target::Model("parallel_loading")),
        Control::FirewallAsk => Some(Target::Firewall),
        Control::Kept(kind) => Some(Target::Kept(kind)),
        Control::KeptLimit | Control::ForgetKept => Some(Target::KeptLimit),
        _ => None,
    }
}

/// The right column: the page's title, then its sections, scrolling inside when longer.
#[allow(clippy::too_many_arguments)]
fn page(
    app: &mut App,
    ui: &mut Ui,
    d: &mut Dialog,
    l: Lang,
    t: &Tokens,
    now: f64,
    h: f32,
    open_sources: &mut bool,
) {
    let pg = d.page;
    let title = ui.label(
        RichText::new(pg.label(l))
            .font(theme::bold(PAGE_PT))
            .color(t.text),
    );
    // a page change is read out wherever the focus is
    crate::keyboard::live_region(ui.ctx(), title.id, &pg.announced(l));
    let items: Vec<(usize, &Item)> = ITEMS.iter().enumerate().filter(|(_, i)| i.page == pg).collect();
    // why a command of the page cannot run
    let mut why: Vec<String> = Vec::new();
    for (_, item) in &items {
        if let Some(target) = item_target(item)
            && read(app, target).is_some()
            && let Err(e) = state(app, target)
            && !why.contains(&e)
        {
            why.push(e);
        }
    }
    let no_report =
        matches!(pg, Page::ReportSettings | Page::QueryReduction) && !snap(app).is_some_and(has_report);
    ui.add_space(4.0);
    // in a narrow window what cannot wrap scrolls sideways
    let w = ui.available_width();
    let narrow = w < PAGE_NARROW;
    egui::ScrollArea::new([narrow, true])
        .id_salt(("bicraft-options-page", pg))
        .auto_shrink([false, false])
        .max_height((h - 36.0).max(60.0))
        .show(ui, |ui| {
            if narrow {
                ui.set_max_width(w - 12.0);
            }
            ui.spacing_mut().item_spacing.y = 6.0;
            if no_report {
                dim(
                    ui,
                    t,
                    l.t("This file has no report.", "Ce fichier n'a pas de rapport."),
                );
                return;
            }
            if pg == Page::Kept
                && let Some(why) = kept_page::missing(app)
            {
                dim(ui, t, &why);
                return;
            }
            for e in &why {
                dim(
                    ui,
                    t,
                    &crate::tr!(l, "Unavailable: {error}", "Indisponible : {error}", error = e),
                );
            }
            let (notes, applied): (Vec<_>, Vec<_>) = items
                .into_iter()
                .partition(|(_, i)| i.control == Control::NotApplied);
            items_ui(app, ui, d, &applied, None, l, t, now, open_sources);
            if pg == Page::Kept {
                kept_page::elsewhere(app, ui);
            }
            if !notes.is_empty() {
                let n = notes.len();
                let title = crate::trn!(
                    l,
                    n,
                    [
                        "{n} option BIcraft does not apply",
                        "{n} options BIcraft does not apply"
                    ],
                    [
                        "{n} option que BIcraft n'applique pas",
                        "{n} options que BIcraft n'applique pas"
                    ]
                );
                // the search opens it on the option it found
                let found = d.reveal.is_some_and(|r| notes.iter().any(|(i, _)| *i == r));
                ui.add_space(12.0);
                egui::CollapsingHeader::new(RichText::new(title).color(t.text_dim))
                    .id_salt(("bicraft-options-not-applied", pg))
                    .open(found.then_some(true))
                    .show(ui, |ui| {
                        items_ui(app, ui, d, &notes, Some(NOT_HERE), l, t, now, open_sources);
                    });
            }
            ui.add_space(12.0);
        });
}

/// Items under their sections' headings; `said` is a heading already on screen.
#[allow(clippy::too_many_arguments)]
fn items_ui(
    app: &mut App,
    ui: &mut Ui,
    d: &mut Dialog,
    items: &[(usize, &Item)],
    said: Option<EnFr>,
    l: Lang,
    t: &Tokens,
    now: f64,
    open_sources: &mut bool,
) {
    let mut section: Option<EnFr> = None;
    for &(i, item) in items {
        if section != Some(item.section) {
            if item_shown(app, item) {
                if said != Some(item.section) {
                    ui.add_space(if section.is_none() { 4.0 } else { 14.0 });
                    ui.label(
                        RichText::new(l.t(item.section.0, item.section.1))
                            .font(theme::bold(SECTION_PT))
                            .color(t.text),
                    );
                }
                section = Some(item.section);
            } else {
                continue;
            }
        }
        // a placeholder under the setting, filled when it is marked
        let mark = ui.painter().add(egui::Shape::Noop);
        let inner = ui.vertical(|ui| item_ui(app, ui, d, item, l, t, open_sources));
        let rect = inner.response.rect.expand2(vec2(6.0, 3.0));
        if d.flash.is_some_and(|(f, until)| f == i && until > now) {
            ui.painter()
                .set(mark, egui::Shape::rect_filled(rect, 4.0, t.accent_soft));
        }
        if d.reveal == Some(i) {
            d.reveal = None;
            match inner.inner {
                Some(r) => {
                    r.scroll_to_me(Some(Align::Center));
                    r.request_focus();
                }
                None => ui.scroll_to_rect(rect, Some(Align::Center)),
            }
        }
    }
}

/// Whether the file has what the item shows (a model, a report).
fn item_shown(app: &App, item: &Item) -> bool {
    match item_target(item) {
        Some(target) => read(app, target).is_some(),
        None => match item.control {
            Control::SourceSettings | Control::RecoveryStatus => snap(app).is_some(),
            _ => true,
        },
    }
}

fn dim(ui: &mut Ui, t: &Tokens, text: &str) -> Response {
    ui.add(egui::Label::new(RichText::new(text).font(theme::font(SMALL_PT)).color(t.text_dim)).wrap())
}

/// Helper text under a control, aligned with its label.
fn help(ui: &mut Ui, t: &Tokens, l: Lang, help: Option<EnFr>) {
    if let Some((en, fr)) = help {
        egui::Frame::NONE
            .inner_margin(egui::Margin {
                left: HELP_INDENT,
                right: 0,
                top: 0,
                bottom: 2,
            })
            .show(ui, |ui| dim(ui, t, l.t(en, fr)));
    }
}

/// One item of the page; the response that takes the focus when the search chooses it.
fn item_ui(
    app: &mut App,
    ui: &mut Ui,
    d: &mut Dialog,
    item: &Item,
    l: Lang,
    t: &Tokens,
    open_sources: &mut bool,
) -> Option<Response> {
    let label = l.t(item.label.0, item.label.1);
    let st = item_target(item).map_or(Ok(()), |tg| state(app, tg));
    let enabled = st.is_ok();
    let why = |r: Response| crate::panes::reason(r, l, &st);
    let r = match item.control {
        Control::Check { target, on, off } => {
            let cur = value(app, d, target)?;
            // a flag the file does not set is off
            let cur = match (cur.is_null(), on) {
                (true, V::B(_)) => json!(false),
                _ => cur,
            };
            let mut checked = cur == on.json();
            let r = ui.add_enabled(enabled, egui::Checkbox::new(&mut checked, label));
            let r = why(r);
            if r.changed() {
                let v = if checked { on } else { off };
                set(app, d, target, v.json());
            }
            Some(r)
        }
        Control::Radio { target, value: v } => {
            let cur = value(app, d, target)?;
            let on = radio_on(target, &cur, v);
            let r = why(ui.add_enabled(enabled, egui::RadioButton::new(on, label)));
            if r.clicked() && !on {
                set(app, d, target, v.json());
            }
            Some(r)
        }
        Control::Culture { target, empty } => {
            let cur = value(app, d, target)?;
            let cur = cur.as_str().unwrap_or_default().to_string();
            let shown = match (cur.is_empty(), empty) {
                (false, _) => cur.clone(),
                (true, Some((en, fr))) => l.t(en, fr).to_string(),
                (true, None) => l.t("(not set)", "(non définie)").to_string(),
            };
            let mut picked: Option<Value> = None;
            let r = ui
                .horizontal(|ui| {
                    let name = ui.label(RichText::new(label).color(t.text));
                    ui.add_enabled_ui(enabled, |ui| {
                        egui::ComboBox::from_id_salt(("bicraft-options-culture", target))
                            .selected_text(shown)
                            .width(220.0)
                            .height(320.0)
                            .show_ui(ui, |ui| {
                                if let Some((en, fr)) = empty
                                    && ui.selectable_label(cur.is_empty(), l.t(en, fr)).clicked()
                                    && !cur.is_empty()
                                {
                                    picked = Some(Value::Null);
                                }
                                for loc in bicraft_locale::Locale::all() {
                                    let on = loc.name.eq_ignore_ascii_case(&cur);
                                    if ui.selectable_label(on, loc.name).clicked() && !on {
                                        picked = Some(json!(loc.name));
                                    }
                                }
                            })
                            .response
                            .labelled_by(name.id)
                    })
                    .inner
                })
                .inner;
            let r = why(r);
            if let Some(v) = picked {
                set(app, d, target, v);
            }
            Some(r)
        }
        Control::ParallelCount => {
            let target = Target::Model("parallel_loading");
            let n = value(app, d, target)?.as_u64().unwrap_or(0);
            let custom = n >= 2;
            let mut pick: Option<u64> = None;
            let r = ui
                .horizontal(|ui| {
                    ui.add_space(f32::from(HELP_INDENT));
                    let name = ui.label(RichText::new(label).color(if custom { t.text } else { t.text_dim }));
                    ui.add_enabled_ui(enabled && custom, |ui| {
                        egui::ComboBox::from_id_salt("bicraft-options-parallel")
                            .selected_text(if custom { n.to_string() } else { "—".into() })
                            .width(72.0)
                            .show_ui(ui, |ui| {
                                for v in PARALLEL_MAX {
                                    if ui.selectable_label(v == n, v.to_string()).clicked() && v != n {
                                        pick = Some(v);
                                    }
                                }
                            })
                            .response
                            .labelled_by(name.id)
                    })
                    .inner
                })
                .inner;
            let r = if enabled {
                r.why(
                    custom,
                    l.t("Choose Custom first.", "Choisissez d'abord Personnalisé."),
                )
            } else {
                why(r)
            };
            if let Some(v) = pick {
                set(app, d, target, json!(v));
            }
            Some(r)
        }
        Control::Language => {
            let kept = app.prefs.language.as_str();
            let chosen = d.language.as_deref().unwrap_or(kept);
            let system = Lang::from_tag(&app.system_tag);
            let name = ui.label(RichText::new(label).color(t.text));
            let (r, picked) = language::picker(ui, "bicraft-options-language", &name, l, chosen, system);
            language::improve_link(ui, Lang::find(chosen).unwrap_or(system));
            if let Some(tag) = picked {
                d.language = (tag != kept).then_some(tag);
            }
            Some(r)
        }
        Control::Logo => {
            let kept = app.prefs.logo;
            let (r, picked) = logo::picker(ui, label, d.logo.unwrap_or(kept), l);
            if let Some(logo) = picked {
                d.logo = (logo != kept).then_some(logo);
            }
            r
        }
        Control::Autosave => Some(autosave(app, ui, d, l, t, label)),
        Control::RecoveryStatus => {
            let r = ui.label(RichText::new(label).color(t.text));
            dim(ui, t, &crate::recovery::journal_text(app));
            if let Some(line) = crate::backstage::placement_line(&app.shell.placement, l) {
                dim(ui, t, &line);
            }
            Some(r)
        }
        Control::FirewallAsk => {
            let s = snap(app)?;
            let asked = s.pointer("/model/ignore_privacy_levels").and_then(Value::as_bool) == Some(true);
            let confirmed = s
                .pointer("/model/ignore_privacy_levels_confirmed")
                .and_then(Value::as_bool)
                == Some(true);
            if !asked || confirmed {
                return None;
            }
            Some(ui.add(egui::Label::new(RichText::new(label).color(t.text)).wrap()))
        }
        Control::SourceSettings => {
            let can = crate::ribbon::state(app, crate::source_settings::LIST);
            let r = ui.add_enabled(can.is_ok(), egui::Button::new(label));
            let r = crate::panes::reason(r, l, &can);
            if r.clicked() {
                *open_sources = true;
            }
            Some(r)
        }
        Control::Kept(_) => {
            let target = item_target(item)?;
            let mut on = value(app, d, target)?.as_bool().unwrap_or(false);
            let r = why(ui.add_enabled(enabled, egui::Checkbox::new(&mut on, label)));
            if r.changed() {
                set(app, d, target, json!(on));
            }
            Some(r)
        }
        Control::KeptLimit => {
            let target = Target::KeptLimit;
            let now = value(app, d, target)?.as_u64().unwrap_or(0);
            let (r, picked) = kept_page::limits(ui, l, t, label, now, enabled);
            if let Some(mb) = picked {
                set(app, d, target, json!(mb));
            }
            Some(why(r))
        }
        Control::ForgetKept => kept_page::all(app, ui, label),
        Control::NetworkProxy => {
            let can = crate::ribbon::state(app, NETWORK_PROXY);
            let r = ui.add_enabled(can.is_ok(), egui::Button::new(label));
            let r = crate::panes::reason(r, l, &can);
            if r.clicked() {
                crate::form::open(app, NETWORK_PROXY, json!({}));
            }
            Some(r)
        }
        Control::Text => {
            dim(ui, t, label);
            None
        }
        Control::NotApplied => Some(not_applied(ui, item, l, t)),
    };
    if !matches!(item.control, Control::NotApplied) {
        help(ui, t, l, item.help);
    }
    if let Control::Kept(kind) = item.control {
        ui.horizontal(|ui| {
            ui.add_space(f32::from(HELP_INDENT));
            kept_page::room(app, ui, kind, label);
        });
    }
    r
}

/// One of Desktop's options BIcraft does not apply: an info icon, its name, and why, readable and
/// focusable as one text.
fn not_applied(ui: &mut Ui, item: &Item, l: Lang, t: &Tokens) -> Response {
    let label = l.t(item.label.0, item.label.1);
    let why = item.help.map(|(en, fr)| l.t(en, fr)).unwrap_or_default();
    let said = crate::tr!(
        l,
        "Not applied by BIcraft: {why}",
        "Non appliqué par BIcraft : {why}",
        why
    );
    let inner = ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(16.0, 18.0), Sense::hover());
        icons::paint(
            ui.painter(),
            Rect::from_center_size(rect.center(), vec2(14.0, 14.0)),
            Icon::Info,
            t.text_dim,
            false,
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(egui::Label::new(RichText::new(label).color(t.text)).wrap());
            // painted: the note's own node below says it once
            painted(ui, &said, theme::font(SMALL_PT), t.text_dim);
        });
    });
    let rect = inner.response.rect;
    let r = ui.interact(
        rect,
        Id::unique(("bicraft-options-note", item.label.0)),
        Sense::focusable_noninteractive(),
    );
    let name = format!("{label}. {said}");
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Note, true, &name));
    r
}

/// Wrapped text with no accessibility node of its own.
fn painted(ui: &mut Ui, text: &str, font: egui::FontId, color: egui::Color32) {
    let galley = ui
        .painter()
        .layout(text.to_owned(), font, color, ui.available_width());
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, color);
}

/// Save automatically: off, every N minutes, or N seconds after the last edit (pending until OK).
fn autosave(app: &App, ui: &mut Ui, d: &mut Dialog, l: Lang, t: &Tokens, label: &str) -> Response {
    let mut mode = d.autosave.unwrap_or(app.prefs.autosave);
    let (mut every, mut idle) = (AUTOSAVE_EVERY_SECS / 60, AUTOSAVE_IDLE_SECS);
    let [(every_word, min), (after_word, idle_words)] = crate::recovery::autosave_words(l);
    match mode {
        Autosave::Every(s) => every = (s / 60).max(1),
        Autosave::Idle(s) => idle = s,
        Autosave::Off => {}
    }
    let name = ui.label(RichText::new(label).color(t.text));
    let first = ui
        .horizontal_wrapped(|ui| {
            let off = ui.radio(matches!(mode, Autosave::Off), l.t("Off", "Non"));
            if off.clicked() {
                mode = Autosave::Off;
            }
            if ui.radio(matches!(mode, Autosave::Every(_)), every_word).clicked() {
                mode = Autosave::Every(every.saturating_mul(60));
            }
            let max_min = AUTOSAVE_MAX_SECS / 60;
            if ui
                .add(egui::DragValue::new(&mut every).range(1..=max_min).suffix(min))
                .changed()
                && matches!(mode, Autosave::Every(_))
            {
                mode = Autosave::Every(every.saturating_mul(60));
            }
            if ui.radio(matches!(mode, Autosave::Idle(_)), after_word).clicked() {
                mode = Autosave::Idle(idle);
            }
            if ui
                .add(
                    egui::DragValue::new(&mut idle)
                        .range(AUTOSAVE_MIN_SECS..=AUTOSAVE_MAX_SECS)
                        .suffix(idle_words),
                )
                .changed()
                && matches!(mode, Autosave::Idle(_))
            {
                mode = Autosave::Idle(idle);
            }
            off
        })
        .inner;
    d.autosave = (mode != app.prefs.autosave).then_some(mode);
    if let Some(why) = crate::recovery::autosave_refusal(app) {
        dim(ui, t, why);
    }
    first.labelled_by(name.id)
}
