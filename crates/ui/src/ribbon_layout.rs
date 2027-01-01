//! What each ribbon tab shows, in order: its groups, and in each group the big buttons, the
//! columns of small ones and the menu buttons (docs/dev/interface.md, "The window's layout"). The order follows
//! Power BI
//! Desktop's organisation; the engine's registry ([`crate::registry`]) gives every command its
//! text, icon and first place, and this table may show a command on a second tab, or in the menu
//! of a neighbour. [`crate::ribbon::show`] draws it, the key tips take their letters from it.
//!
//! Role: sort command button (ui)

use crate::app::App;
use crate::i18n::Lang;
use crate::icons::Icon;
use crate::registry::{self, Tab};

/// One button, or a column of buttons, of a group.
#[derive(Debug, Clone, Copy)]
pub enum Item {
    /// A large button.
    Big(&'static str),
    /// A large button with an arrow under which more commands are (the first is its own).
    Split(&'static str, &'static [&'static str]),
    /// Small buttons, three to a column.
    Small(&'static [&'static str]),
    /// A large button that opens a menu of commands.
    Menu(&'static MenuButton),
    /// What the app draws itself ([`crate::ribbon::own`]), with the commands it runs.
    Own(Own, &'static [&'static str]),
}

/// A button that opens a menu of commands.
#[derive(Debug)]
pub struct MenuButton {
    /// Its name among the key tips (not a command's id).
    pub key: &'static str,
    pub en: &'static str,
    pub fr: &'static str,
    pub icon: Icon,
    pub ids: &'static [&'static str],
}

impl MenuButton {
    pub fn text(&self, l: Lang) -> &'static str {
        l.t(self.en, self.fr)
    }
}

/// The parts of a tab that are not one command's button: view state, toggles, a selection's
/// controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Own {
    MarkDateTable,
    ViewAs,
    Check,
    Mobile,
    PageOptions,
    ShowPanes,
    Contrast,
    Reading,
    ShowAsTable,
    Drill,
    DataGroups,
    /// Record macro, Stop recording while one is recorded.
    RecordMacro,
    MeasureName,
    MeasureFormat,
    /// The Layout mode of a visual of ours.
    Zones,
}

/// When a group shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Always,
    /// The file has a report.
    Report,
    /// It has none yet.
    NoReport,
    /// Its report reads a model that is elsewhere (a live connection).
    NoModel,
    /// The page's mobile layout is shown.
    Mobile,
}

/// A named group of a tab.
#[derive(Debug)]
pub struct Group {
    /// Its English name ([`registry::group_text`] translates it).
    pub name: &'static str,
    pub items: &'static [Item],
    pub when: When,
    /// In a window too narrow for the tab, the group becomes one button with this icon, which
    /// shows its items below ([`crate::ribbon::show`]). For groups whose items open no menu.
    pub fold: Option<Icon>,
}

const fn g(name: &'static str, items: &'static [Item]) -> Group {
    Group {
        name,
        items,
        when: When::Always,
        fold: None,
    }
}

const fn when(name: &'static str, when: When, items: &'static [Item]) -> Group {
    Group {
        name,
        items,
        when,
        fold: None,
    }
}

impl Group {
    const fn folds(mut self, icon: Icon) -> Group {
        self.fold = Some(icon);
        self
    }
}

/// The commands of Transform data's menu.
pub const TRANSFORM_MENU: &[&str] = &["query.list", "source.settings", "parameter.set", "sources.rebase"];

const NEW_MEASURE: Item = Item::Split(
    "measure.add",
    &["measure.add", "measure.from_template", "model.replace_dax"],
);

const HOME: &[Group] = &[
    g(
        "Clipboard",
        &[
            Item::Big("visual.paste"),
            Item::Small(&["visual.cut", "visual.copy", "visual.copy_format"]),
        ],
    )
    .folds(Icon::Paste),
    g(
        "Data",
        &[
            Item::Split("source.navigate", &["source.navigate", "table.import"]),
            Item::Big("table.enter_data"),
        ],
    ),
    g(
        "Queries",
        &[
            Item::Split("query.list", TRANSFORM_MENU),
            Item::Split("model.refresh", &["model.refresh", "model.refresh_schema"]),
        ],
    ),
    g("Insert", &[Item::Big("visual.add"), Item::Big("textbox.add")]).folds(Icon::Chart),
    g(
        "Calculations",
        &[Item::Big("measure.add"), Item::Big("measure.quick")],
    )
    .folds(Icon::Measure),
    g("Share", &[Item::Big("file.open_in_desktop")]),
];

const INSERT: &[Group] = &[
    when("Pages", When::Report, &[Item::Big("page.add")]),
    when("Pages", When::NoReport, &[Item::Big("report.new")]),
    g(
        "Visuals",
        &[
            Item::Big("visual.add"),
            Item::Menu(&MenuButton {
                key: "menu:more-visuals",
                en: "More visuals",
                fr: "Plus de visuels",
                icon: Icon::More,
                ids: &[
                    "visual.import_custom",
                    "report.custom_visuals",
                    "report.update_visuals",
                    "visual.remove_custom",
                ],
            }),
        ],
    ),
    g(
        "Elements",
        &[
            Item::Big("textbox.add"),
            Item::Big("button.add"),
            Item::Big("shape.add"),
            Item::Big("image.add"),
            Item::Big("icon.add"),
        ],
    ),
    g("Sparklines", &[Item::Big("visual.add_sparkline")]),
    g(
        "Custom visuals",
        &[Item::Menu(&MenuButton {
            key: "menu:visual-projects",
            en: "Visual projects",
            fr: "Projets de visuel",
            icon: Icon::Edit,
            ids: &[
                "visual.scaffold",
                "visual.build",
                "visual.pack",
                "visual.export_bicraft_visual",
            ],
        })],
    ),
];

const MODELING: &[Group] = &[
    g("Relationships", &[Item::Big("relationship.list")]),
    g(
        "Calculations",
        &[
            NEW_MEASURE,
            Item::Big("measure.quick"),
            Item::Big("column.add"),
            Item::Split("table.add", &["table.add", "table.add_refresh_info"]),
            Item::Big("calculation_group.add"),
        ],
    ),
    g(
        "Calendars",
        &[
            Item::Own(Own::MarkDateTable, &["table.set"]),
            Item::Big("model.add_date_table"),
        ],
    )
    .folds(Icon::Calendar),
    g(
        "Parameters",
        &[Item::Menu(&MenuButton {
            key: "menu:new-parameter",
            en: "New parameter",
            fr: "Nouveau paramètre",
            icon: Icon::Calculator,
            ids: &["parameter.what_if", "parameter.fields", "parameter.fix_field"],
        })],
    ),
    g(
        "Security",
        &[Item::Big("role.set_permission"), Item::Own(Own::ViewAs, &[])],
    )
    .folds(Icon::Lock),
    when(
        "Report measures",
        When::NoModel,
        &[Item::Small(&[
            "report_measure.add",
            "report_measure.set",
            "report_measure.remove",
        ])],
    )
    .folds(Icon::Measure),
    g(
        "Translations",
        &[Item::Menu(&MenuButton {
            key: "menu:translations",
            en: "Translations",
            fr: "Traductions",
            icon: Icon::Language,
            ids: &[
                "culture.add",
                "translation.set",
                "translations.export",
                "translations.import",
            ],
        })],
    ),
    g(
        "Value styles",
        &[Item::Menu(&MenuButton {
            key: "menu:value-styles",
            en: "Value styles",
            fr: "Styles des valeurs",
            icon: Icon::Palette,
            ids: &["column.set_value_styles", "model.apply_value_styles"],
        })],
    ),
];

const DESIGN: &[Group] = &[
    g(
        "Themes",
        &[
            Item::Big("theme.set"),
            Item::Small(&["theme.import", "theme.export", "theme.remove"]),
            Item::Big("theme.customize"),
            Item::Small(&["theme.from_visual"]),
        ],
    ),
    g(
        "Identity",
        &[
            Item::Big("identity.apply"),
            Item::Small(&["identity.save", "identity.import", "identity.export"]),
        ],
    ),
    g("Customize page", &[Item::Big("page.format")]),
];

const ANALYZE: &[Group] = &[
    g(
        "Validate",
        &[
            Item::Own(Own::Check, &[]),
            Item::Big("model.analyze"),
            Item::Big("report.repair"),
        ],
    ),
    g(
        "Usage",
        &[Item::Small(&[
            "model.usage",
            "model.unused",
            "model.remove_unused",
        ])],
    ),
    g(
        "Storage",
        &[Item::Big("model.storage_stats"), Item::Big("model.export_vpax")],
    ),
    g("Tests", &[Item::Big("project.test")]),
    g(
        "BIcraft deployment",
        &[Item::Small(&["env.apply", "env.check", "file.set_cache_abf"])],
    ),
];

const VIEW: &[Group] = &[
    g("Page view", &[Item::Big("page.set_display_option")]),
    g("Mobile layout", &[Item::Own(Own::Mobile, &[])]).folds(Icon::Mobile),
    when(
        "Phone page",
        When::Mobile,
        &[Item::Small(&["visual.mobile_auto", "visual.mobile_remove_all"])],
    )
    .folds(Icon::Mobile),
    g("Page options", &[Item::Own(Own::PageOptions, &[])]).folds(Icon::Page),
    g("Show panes", &[Item::Own(Own::ShowPanes, &[])]).folds(Icon::Layers),
    g("Display", &[Item::Own(Own::Contrast, &[])]),
    g("Reading", &[Item::Own(Own::Reading, &[])]).folds(Icon::Eye),
    g(
        "Language",
        &[Item::Menu(&MenuButton {
            key: "menu:language",
            en: "Language",
            fr: "Langue",
            icon: Icon::Language,
            ids: &["view.set_language", "view.set_culture"],
        })],
    ),
    g(
        "Preview",
        &[Item::Menu(&MenuButton {
            key: "menu:preview",
            en: "Preview",
            fr: "Aperçu",
            icon: Icon::Calendar,
            ids: &["view.set_as_of", "view.set_direct_query", "report.live_refresh"],
        })],
    ),
    g(
        "Macros",
        &[
            Item::Own(Own::RecordMacro, &["macro.record", "macro.stop"]),
            Item::Big("macro.list"),
        ],
    )
    .folds(Icon::Play),
];

const OPTIMIZE: &[Group] = &[
    g(
        "Pause visuals",
        &[
            Item::Big("report.pause_visuals"),
            Item::Big("report.refresh_visuals"),
        ],
    ),
    g("Optimization presets", &[Item::Big("report.query_reduction")]),
    g("Apply", &[Item::Big("report.add_apply_all_slicers")]),
    g("Performance", &[Item::Big("perf.results")]),
    g(
        "DAX engine",
        &[Item::Small(&[
            "dax.clear_cache",
            "dax.aggregations",
            "dax.memory",
        ])],
    ),
];

const FORMAT: &[Group] = &[
    g(
        "Interactions",
        &[Item::Big("page.interactions"), Item::Big("visual.drill_filter")],
    ),
    g(
        "Arrange",
        &[
            Item::Big("visual.order"),
            Item::Big("visual.align"),
            Item::Split("visual.group", &["visual.group", "visual.ungroup"]),
            Item::Small(&["page.arrange", "visual.place"]),
        ],
    ),
    g(
        "Zones",
        &[
            Item::Own(Own::Zones, &[]),
            Item::Small(&["zones.same", "zones.align"]),
        ],
    ),
    g("Style", &[Item::Big("visual.icons")]),
];

const VISUAL: &[Group] = &[
    g(
        "Type",
        &[
            Item::Big("visual.set_type"),
            Item::Menu(&MenuButton {
                key: "menu:bicraft-charts",
                en: "BIcraft charts",
                fr: "Graphiques BIcraft",
                icon: Icon::Shapes,
                ids: &["visual.set_spec", "visual.set_bicraft_visual"],
            }),
        ],
    ),
    g(
        "Format",
        &[Item::Big("visual.format"), Item::Big("visual.analytics")],
    ),
    g(
        "Show",
        &[Item::Own(Own::ShowAsTable, &[]), Item::Big("visual.records")],
    ),
    g("Drill actions", &[Item::Own(Own::Drill, &[])]),
    g("Data groups", &[Item::Own(Own::DataGroups, &["column.group"])]),
];

const TABLE: &[Group] = &[
    g("Properties", &[Item::Big("table.set"), Item::Big("column.set")]).folds(Icon::Table),
    g("Calculations", &[NEW_MEASURE, Item::Big("column.add")]),
    g(
        "Columns",
        &[Item::Small(&[
            "column.group",
            "column.set_value_styles",
            "column.remove_variation",
        ])],
    )
    .folds(Icon::Column),
];

const MEASURE: &[Group] = &[
    g("Structure", &[Item::Own(Own::MeasureName, &["measure.move"])]),
    g("Format", &[Item::Own(Own::MeasureFormat, &[])]),
    g("Properties", &[Item::Big("measure.set")]),
    g("Calculations", &[NEW_MEASURE, Item::Big("measure.quick")]),
];

/// The groups of `tab`, in order (none for File: the File view, `crate::backstage`).
pub fn groups(tab: Tab) -> &'static [Group] {
    match tab {
        Tab::File => &[],
        Tab::Home => HOME,
        Tab::Insert => INSERT,
        Tab::Model => MODELING,
        Tab::Design => DESIGN,
        Tab::Analyze => ANALYZE,
        Tab::View => VIEW,
        Tab::Optimize => OPTIMIZE,
        Tab::Format => FORMAT,
        Tab::Visual => VISUAL,
        Tab::Table => TABLE,
        Tab::Measure => MEASURE,
    }
}

impl Group {
    /// Whether the group shows now.
    pub fn shows(&self, app: &App) -> bool {
        let has = |k: &str| {
            app.loaded
                .as_ref()
                .is_some_and(|x| x.snap.get(k).is_some_and(serde_json::Value::is_object))
        };
        match self.when {
            When::Always => true,
            When::Report => has("report") || app.loaded.is_none(),
            When::NoReport => !has("report") && app.loaded.is_some(),
            When::NoModel => has("report") && !has("model"),
            When::Mobile => crate::mobile::editing(app),
        }
    }
}

/// The buttons of `tab` that have a key tip, in order: (a command's id or a menu's key, its
/// text), each once; then the groups that can fold (their English names), so that a letter is
/// the same whether its group is folded or not.
pub fn tipped(tab: Tab, l: Lang) -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<(&'static str, &'static str)> = Vec::new();
    let mut add = |id: &'static str, text: Option<&'static str>| {
        if let Some(text) = text
            && !out.iter().any(|(k, _)| *k == id)
        {
            out.push((id, text));
        }
    };
    let text = |id: &str| registry::find(id).map(|c| c.text(l));
    for item in groups(tab).iter().flat_map(|g| g.items) {
        match item {
            Item::Big(id) | Item::Split(id, _) => add(id, text(id)),
            Item::Small(ids) => ids.iter().for_each(|id| add(id, text(id))),
            Item::Menu(m) => add(m.key, Some(m.text(l))),
            Item::Own(..) => {}
        }
    }
    for g in groups(tab).iter().filter(|g| g.fold.is_some()) {
        add(g.name, Some(registry::group_text(g.name, l)));
    }
    out
}

/// The buttons of `tab`'s group `group` (its English name) that have a key tip.
pub fn group_tipped(tab: Tab, group: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    for item in groups(tab)
        .iter()
        .filter(|g| g.name == group)
        .flat_map(|g| g.items)
    {
        match item {
            Item::Big(id) | Item::Split(id, _) => out.push(*id),
            Item::Small(ids) => out.extend_from_slice(ids),
            Item::Menu(m) => out.push(m.key),
            Item::Own(..) => {}
        }
    }
    out
}

/// Every command the ribbon runs from `tab`, its menus' included.
pub fn commands(tab: Tab) -> Vec<&'static str> {
    let mut out = Vec::new();
    for item in groups(tab).iter().flat_map(|g| g.items) {
        match item {
            Item::Big(id) => out.push(*id),
            Item::Split(id, ids) => {
                out.push(id);
                out.extend_from_slice(ids);
            }
            Item::Small(ids) | Item::Own(_, ids) => out.extend_from_slice(ids),
            Item::Menu(m) => out.extend_from_slice(m.ids),
        }
    }
    out
}
