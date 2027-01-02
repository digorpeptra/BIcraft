//! The Model view's right-most pane, as in Power BI Desktop (ROADMAP lot 18, docs/gaps.md G61):
//! two tabs at its top,
//!
//! - **Data**: the model's tables with their columns, hierarchies (with their levels) and
//!   measures;
//! - **Model**, the Model explorer: the semantic model's calculation groups with their items (in
//!   ordinal order), cultures, data sources, functions, measures, perspectives, relationships,
//!   roles, shared expressions (queries and parameters) and tables.
//!
//! A search box above the tree keeps the rows whose name holds its text (ignoring case), every
//! branch open. A click on a table, a column, a measure, a calculation group or item, a
//! hierarchy, a relationship, a role, a culture, a shared expression or a data source selects
//! it: the Properties pane (`props_pane.rs`) and the diagram follow; Ctrl+click adds a table, column or
//! measure to the selection (or takes it out), Shift+click selects the rows from the last one
//! picked. Right-click menus run the engine's
//! commands on the node (rename, delete, new calculation group or item, new role, culture,
//! query…); a calculation item dragged onto another takes its place (`calculation_item.set` with
//! the new `ordinal`, one undo step). Nothing here edits a file: every gesture is a command the
//! Model view hands to the app ([`Out`]).

use std::collections::{BTreeSet, HashMap, HashSet};

use egui::{Align2, CornerRadius, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::app::clip;
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::model_view::{Item, Sel};
use crate::registry;
use crate::theme::{self, Tokens};
use crate::widgets;

/// Height of a row.
const ROW_H: f32 = 22.0;
/// Indent of each level.
const INDENT: f32 = 14.0;
/// Rows laid out past each edge of what is seen: Tab and the arrows reach the next one there,
/// and the tree scrolls to it.
const SPARE: f32 = 3.0;
/// Longest name drawn (characters).
const MAX_LABEL: usize = 60;
/// Most rows a node lists (the snapshot caps its lists too).
const MAX_ROWS: usize = 2000;

/// The commands the pane's menus run (the coverage test reads them through `menus::ids`).
pub const COMMANDS: &[&str] = &[
    "calculation_group.add",
    "calculation_group.set",
    "calculation_group.remove",
    "calculation_item.add",
    "calculation_item.set",
    "calculation_item.remove",
    "culture.add",
    "culture.rename",
    "culture.remove",
    "relationship.add",
    "relationship.set",
    "relationship.remove",
    "relationship.autodetect",
    "role.add",
    "role.set_filter",
    "role.remove",
    "role.rename",
    "role.duplicate",
    "role.set",
    "role.set_permission",
    "perspective.add",
    "perspective.set",
    "perspective.remove",
    "expression.add",
    "expression.set",
    "expression.rename",
    "expression.remove",
    "function.add",
    "function.set",
    "function.rename",
    "function.references",
    "function.rename_parameter",
    "function.remove",
    crate::dax_query_tools::QUICK,
    "tmdl.script",
    "table.rename",
    "table.remove",
    "partition.add",
    "partition.set",
    "partition.remove",
    "column.rename",
    "column.remove",
    "hierarchy.add",
    "column.group",
    "column.set_value_styles",
    "measure.rename",
    "measure.remove",
    "diagram.move",
    "diagram.remove_tables",
    "hierarchy.set",
    "hierarchy.remove",
];

/// The pane's tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Data,
    Model,
}

/// The pane's view state (pure UI).
#[derive(Debug, Clone)]
pub struct Explorer {
    pub tab: Tab,
    /// The nodes expanded, by key (`m` the model, `cg` its calculation groups, `t:<table>`…).
    pub open: BTreeSet<String>,
    /// The Data tab's tables, columns and measures in the order last drawn (Shift+click
    /// selects a run of them).
    pub order: Vec<Sel>,
    /// The rows being drawn this frame.
    drawing: Vec<Sel>,
    /// The search box's text: only the rows whose name holds it (ignoring case) are drawn, with
    /// every branch open.
    pub query: String,
    /// `query` in lower case, for this frame.
    needle: String,
    laid: Laid,
}

/// Which rows of the tree are laid out this frame: those in view and [`SPARE`] more, the one with
/// the keyboard's focus and its neighbours wherever they are. The others only take their height
/// (and their id, so that a row keeps its own as the tree scrolls).
#[derive(Debug, Clone, Default)]
struct Laid {
    /// Rows passed so far this frame.
    n: usize,
    /// The row with the focus, this frame and the one before.
    focus: Option<usize>,
    was: Option<usize>,
    /// Every row: a menu is open on one of them or one is dragged, which ends with its row.
    all: bool,
}

impl Default for Explorer {
    fn default() -> Explorer {
        Explorer {
            tab: Tab::Data,
            open: ["m".to_string()].into_iter().collect(),
            order: Vec::new(),
            drawing: Vec::new(),
            query: String::new(),
            needle: String::new(),
            laid: Laid::default(),
        }
    }
}

/// Longest search text.
const MAX_QUERY: usize = 200;

/// How a menu item runs its command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Via {
    /// Through the app's invoke: sent when the values are all there, else its form.
    Invoke,
    /// Its form, with these values (the edits, whose values are all optional).
    Form,
    /// As it is, whatever optional values it could take.
    Send,
}

/// What a gesture in the pane asks for.
#[derive(Debug, Default)]
pub struct Out {
    /// A new selection (`Some(None)`: none).
    pub sel: Option<Option<Sel>>,
    /// A command through the app's invoke (its form when a value is missing).
    pub picked: Option<(&'static str, Value)>,
    /// Unhide all or Properties (`object_menus::Extra`).
    pub extra: Option<crate::object_menus::Extra>,
    /// A command's form with these values.
    pub form: Option<(&'static str, Value)>,
    /// A command sent as it is (a calculation item dropped on another).
    pub run: Option<(&'static str, Value)>,
    /// Ctrl+click: this object joins the selection or leaves it.
    pub toggle: Option<Sel>,
    /// Shift+click: the rows from the last one picked to this one.
    pub range: Option<Sel>,
    /// Select columns or Select measures: all of them.
    pub many: Option<Vec<Sel>>,
}

/// What the pane reads.
pub struct Cx<'a> {
    pub model: &'a Value,
    pub sel: Option<&'a Sel>,
    /// Every selected object (`sel` alone, or a multi-selection).
    pub picked: &'a [Sel],
    pub states: &'a HashMap<&'static str, Result<(), String>>,
    pub editable: bool,
    pub l: Lang,
    /// The layout tab shown when it is not the one of all tables: its name, where a table added
    /// to it goes, and the tables it has.
    pub layout: Option<(&'a str, (f64, f64), &'a HashSet<String>)>,
}

impl Cx<'_> {
    /// Whether `x` is selected (alone or with others).
    fn on(&self, x: &Sel) -> bool {
        self.sel == Some(x) || self.picked.contains(x)
    }
}

/// A click on a table, column or measure row: alone, Ctrl (joins or leaves the selection) or
/// Shift (a run of rows); whether it was a plain click.
fn pick(ui: &Ui, out: &mut Out, sel: Sel) -> bool {
    let m = ui.input(|i| i.modifiers);
    if m.command {
        out.toggle = Some(sel);
        false
    } else if m.shift {
        out.range = Some(sel);
        false
    } else {
        out.sel = Some(Some(sel));
        true
    }
}

/// A calculation item being dragged.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ItemDrag {
    group: String,
    name: String,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn yes(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool) == Some(true)
}

fn strings(v: Option<&Value>) -> Vec<&str> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(MAX_ROWS)
        .collect()
}

fn objects<'a>(v: &'a Value, k: &str) -> Vec<(usize, &'a Value)> {
    crate::diagram::objects(v, k).take(MAX_ROWS).collect()
}

/// `tmdl.script`'s objects for every function listed.
fn function_refs(functions: &[(usize, &Value)]) -> Value {
    functions
        .iter()
        .map(|(_, f)| json!({"kind": "function", "name": s(f, "name")}))
        .collect()
}

/// A relationship's text: `From[Column] → To[Column]`.
pub fn rel_text(r: &Value) -> String {
    format!(
        "{}[{}] → {}[{}]",
        s(r, "from_table"),
        s(r, "from_column"),
        s(r, "to_table"),
        s(r, "to_column")
    )
}

impl Explorer {
    /// The pane: its tabs, then the tab's tree.
    pub fn ui(&mut self, ui: &mut Ui, cx: &Cx<'_>, out: &mut Out) {
        let l = cx.l;
        ui.horizontal(|ui| {
            for (tab, text) in [
                (Tab::Data, l.t("Data", "Données")),
                (Tab::Model, l.t("Model", "Modèle")),
            ] {
                if widgets::tab(ui, text, self.tab == tab, false).clicked() {
                    self.tab = tab;
                }
            }
        });
        ui.add_space(4.0);
        self.tree_ui(ui, cx, out);
    }

    /// The tab's search box and tree, without the tabs (the DAX query view's Data pane draws its
    /// own tabs and shows the Model tab through this).
    pub fn tree_ui(&mut self, ui: &mut Ui, cx: &Cx<'_>, out: &mut Out) {
        let l = cx.l;
        self.drawing.clear();
        self.laid = Laid {
            was: self.laid.focus,
            all: egui::Popup::is_any_open(ui.ctx()) || ui.ctx().dragged_id().is_some(),
            ..Laid::default()
        };
        let name = l.t("Search the model", "Rechercher dans le modèle");
        ui.add(
            crate::text_box::TextEdit::singleline(&mut self.query)
                .char_limit(MAX_QUERY)
                .hint_text(l.t("Search", "Rechercher"))
                .desired_width(ui.available_width()),
        )
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
        self.needle = bicraft_env::letters::searched(self.query.trim());
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .id_salt("bicraft-model-explorer-tree")
            .auto_shrink([false, false])
            .show(ui, |ui| match self.tab {
                Tab::Data => {
                    for (_, t) in objects(cx.model, "tables") {
                        self.table_ui(ui, cx, out, t, 0);
                    }
                    self.order = std::mem::take(&mut self.drawing);
                }
                Tab::Model => self.model_ui(ui, cx, out),
            });
    }

    /// Alt+Shift+1 (`open` false) and Alt+Shift+9: on the Data tab every table rolled up or
    /// unrolled (their hierarchies keep their state); on the Model tab every branch of the tree,
    /// the model's own row staying open so its groups show when rolled up.
    pub fn set_all(&mut self, open: bool, model: &Value) {
        let tables = objects(model, "tables");
        let table_keys = tables.iter().map(|(_, t)| format!("t:{}", s(t, "name")));
        match self.tab {
            Tab::Data => {
                self.open.retain(|k| !k.starts_with("t:"));
                if open {
                    self.open.extend(table_keys);
                }
            }
            Tab::Model if !open => self.open = ["m".to_string()].into_iter().collect(),
            Tab::Model => {
                let groups = [
                    "m", "cg", "cul", "ds", "fun", "mea", "per", "rel", "rol", "exp", "tab",
                ];
                self.open.extend(groups.into_iter().map(str::to_string));
                self.open.extend(table_keys);
                for (_, t) in &tables {
                    let name = s(t, "name");
                    if t.get("calculation_items").is_some_and(Value::is_array) {
                        self.open.insert(format!("cg:{name}"));
                    }
                    for (_, h) in objects(t, "hierarchy_levels") {
                        self.open.insert(format!("h:{name}:{}", s(h, "name")));
                    }
                }
            }
        }
    }

    fn toggle(&mut self, key: &str) {
        if !self.open.remove(key) {
            self.open.insert(key.to_string());
        }
    }

    /// Whether the next row is laid out ([`Laid`]); else its place is taken here.
    fn seen(&mut self, ui: &mut Ui) -> bool {
        let at = self.laid.n;
        self.laid.n = at.saturating_add(1);
        if ui.memory(egui::Memory::focused) == Some(ui.next_auto_id()) {
            self.laid.focus = Some(at);
        }
        let near = |f: Option<usize>| f.is_some_and(|f| f.abs_diff(at) <= 1);
        let size = row_size(ui);
        let rect = Rect::from_min_size(ui.cursor().min, size);
        let in_view = ui.clip_rect().expand2(vec2(0.0, SPARE * ROW_H)).intersects(rect);
        if self.laid.all || in_view || near(self.laid.focus) || near(self.laid.was) {
            return true;
        }
        ui.allocate_space(size);
        false
    }

    /// Whether a row named `text` matches the search (every row without one).
    fn hit(&self, text: &str) -> bool {
        self.needle.is_empty() || bicraft_env::letters::searched(text).contains(&self.needle)
    }

    /// Whether branch `key` shows its children: opened, or a search is on.
    fn is_open(&self, key: &str) -> bool {
        self.open.contains(key) || !self.needle.is_empty()
    }

    /// A leaf row for a Model explorer object the diagram does not draw: a click selects it (the
    /// Properties pane shows it), its menu runs `menu`. Nothing when it does not match the search.
    #[allow(clippy::too_many_arguments)]
    fn item_row(
        &mut self,
        ui: &mut Ui,
        cx: &Cx<'_>,
        out: &mut Out,
        depth: usize,
        icon: Icon,
        text: &str,
        item: Item,
        drag: bool,
        menu: &[(&'static str, Value, Via)],
    ) -> Option<egui::Response> {
        if !self.hit(text) || !self.seen(ui) {
            return None;
        }
        let sel = Sel::Item(item);
        let resp = row(
            ui,
            cx.l,
            depth,
            icon,
            text,
            None,
            cx.sel == Some(&sel),
            false,
            drag,
        );
        if resp.clicked() {
            out.sel = Some(Some(sel));
        }
        menu_on(&resp, cx, out, menu);
        Some(resp)
    }

    /// A branch: its row (a click opens or closes it), its menu; `body` draws its children.
    #[allow(clippy::too_many_arguments)]
    fn branch(
        &mut self,
        ui: &mut Ui,
        cx: &Cx<'_>,
        out: &mut Out,
        key: &str,
        depth: usize,
        icon: Icon,
        text: &str,
        menu: &[(&'static str, Value, Via)],
        sel: Option<Sel>,
        body: impl FnOnce(&mut Self, &mut Ui, &mut Out),
    ) {
        let open = self.is_open(key);
        if !self.seen(ui) {
            if open {
                body(self, ui, out);
            }
            return;
        }
        let selected = sel.as_ref().is_some_and(|x| cx.on(x));
        let r = row(ui, cx.l, depth, icon, text, Some(open), selected, false, false);
        if r.clicked() || crate::keyboard::tree_toggle(ui, &r, open) {
            self.toggle(key);
            if let Some(sel) = sel {
                out.sel = Some(Some(sel));
            }
        }
        if self.tab == Tab::Model {
            crate::keyboard::context_menu(&r, |ui| {
                ui.set_min_width(200.0);
                items(ui, cx, out, menu);
                if !menu.is_empty() {
                    ui.separator();
                }
                for (all, text) in [
                    (true, cx.l.t("Expand all", "Tout développer")),
                    (false, cx.l.t("Collapse all", "Tout réduire")),
                ] {
                    if ui.button(text).clicked() {
                        self.set_all(all, cx.model);
                        ui.close();
                    }
                }
            });
        } else {
            menu_on(&r, cx, out, menu);
        }
        if open {
            body(self, ui, out);
        }
    }

    fn model_ui(&mut self, ui: &mut Ui, cx: &Cx<'_>, out: &mut Out) {
        let l = cx.l;
        let m = cx.model;
        let tables = objects(m, "tables");
        let name = s(m, "name");
        let title = if name.is_empty() {
            l.t("Semantic model", "Modèle sémantique").to_string()
        } else {
            name.to_string()
        };
        self.branch(
            ui,
            cx,
            out,
            "m",
            0,
            Icon::Model,
            &title,
            &[("tmdl.script", json!({}), Via::Invoke)],
            None,
            |me, ui, out| {
                // calculation groups: the tables that list calculation items
                let groups: Vec<&Value> = tables
                    .iter()
                    .map(|x| x.1)
                    .filter(|t| t.get("calculation_items").is_some_and(Value::is_array))
                    .collect();
                let text = count_text(l.t("Calculation groups", "Groupes de calcul"), groups.len());
                let menu = [("calculation_group.add", json!({}), Via::Invoke)];
                me.branch(
                    ui,
                    cx,
                    out,
                    "cg",
                    1,
                    Icon::Calculator,
                    &text,
                    &menu,
                    None,
                    |me, ui, out| {
                        for g in &groups {
                            me.group_ui(ui, cx, out, g);
                        }
                    },
                );
                // cultures
                let cultures = strings(m.get("cultures"));
                let text = count_text(l.t("Cultures", "Cultures"), cultures.len());
                let menu = [("culture.add", json!({}), Via::Invoke)];
                me.branch(
                    ui,
                    cx,
                    out,
                    "cul",
                    1,
                    Icon::Language,
                    &text,
                    &menu,
                    None,
                    |me, ui, out| {
                        for c in &cultures {
                            me.item_row(
                                ui,
                                cx,
                                out,
                                2,
                                Icon::Language,
                                c,
                                Item::Culture(c.to_string()),
                                false,
                                &[
                                    ("culture.rename", json!({"name": c}), Via::Form),
                                    ("culture.remove", json!({"name": c}), Via::Invoke),
                                ],
                            );
                        }
                    },
                );
                // data sources: the model's legacy and structured sources (TMSL dataSources)
                let sources = objects(m, "data_sources");
                let text = count_text(l.t("Data sources", "Sources de données"), sources.len());
                me.branch(
                    ui,
                    cx,
                    out,
                    "ds",
                    1,
                    Icon::Server,
                    &text,
                    &[],
                    None,
                    |me, ui, out| {
                        for (_, d) in &sources {
                            let name = s(d, "name");
                            me.item_row(
                                ui,
                                cx,
                                out,
                                2,
                                Icon::Server,
                                name,
                                Item::DataSource(name.to_string()),
                                false,
                                &[],
                            );
                        }
                    },
                );
                // functions: the DAX user-defined functions
                let functions = objects(m, "functions");
                let text = count_text(l.t("Functions", "Fonctions"), functions.len());
                let mut menu = vec![("function.add", json!({}), Via::Form)];
                if !functions.is_empty() {
                    menu.push((
                        "tmdl.script",
                        json!({"objects": function_refs(&functions)}),
                        Via::Invoke,
                    ));
                }
                me.branch(
                    ui,
                    cx,
                    out,
                    "fun",
                    1,
                    Icon::Calculator,
                    &text,
                    &menu,
                    None,
                    |me, ui, out| {
                        for (_, f) in &functions {
                            let name = s(f, "name");
                            if !me.hit(name) || !me.seen(ui) {
                                continue;
                            }
                            let resp = row(
                                ui,
                                cx.l,
                                2,
                                Icon::Calculator,
                                name,
                                None,
                                false,
                                yes(f, "hidden"),
                                false,
                            );
                            let edit = json!({
                                "name": name,
                                "expression": s(f, "expression"),
                                "description": s(f, "description"),
                            });
                            if resp.double_clicked() && cx.editable {
                                out.form = Some(("function.set", edit.clone()));
                            }
                            let menu = [
                                ("function.set", edit, Via::Form),
                                ("function.rename", json!({"name": name}), Via::Invoke),
                                ("function.rename_parameter", json!({"name": name}), Via::Invoke),
                                ("function.references", json!({"name": name}), Via::Send),
                                ("function.remove", json!({"name": name}), Via::Invoke),
                                (
                                    "tmdl.script",
                                    json!({"objects": [{"kind": "function", "name": name}]}),
                                    Via::Invoke,
                                ),
                            ];
                            crate::keyboard::context_menu(&resp, |ui| {
                                ui.set_min_width(200.0);
                                function_queries(ui, cx, out, Some(name));
                                items(ui, cx, out, &menu);
                            });
                        }
                    },
                );
                // measures, every table's
                let measures: Vec<(&str, &Value)> = tables
                    .iter()
                    .flat_map(|(_, t)| {
                        objects(t, "measures")
                            .into_iter()
                            .map(move |(_, x)| (s(t, "name"), x))
                    })
                    .take(MAX_ROWS)
                    .collect();
                let text = count_text(l.t("Measures", "Mesures"), measures.len());
                me.branch(
                    ui,
                    cx,
                    out,
                    "mea",
                    1,
                    Icon::Measure,
                    &text,
                    &[],
                    None,
                    |me, ui, out| {
                        for (table, x) in &measures {
                            if me.hit(s(x, "name")) && me.seen(ui) {
                                measure_row(ui, cx, out, table, x, 2);
                            }
                        }
                    },
                );
                // perspectives
                let perspectives = strings(m.get("perspectives"));
                let text = count_text(l.t("Perspectives", "Perspectives"), perspectives.len());
                let menu = [
                    ("perspective.add", json!({}), Via::Invoke),
                    ("perspective.set", json!({}), Via::Invoke),
                ];
                me.branch(
                    ui,
                    cx,
                    out,
                    "per",
                    1,
                    Icon::Eye,
                    &text,
                    &menu,
                    None,
                    |me, ui, out| {
                        for p in &perspectives {
                            if !me.hit(p) || !me.seen(ui) {
                                continue;
                            }
                            let resp = row(ui, cx.l, 2, Icon::Eye, p, None, false, false, false);
                            menu_on(
                                &resp,
                                cx,
                                out,
                                &[
                                    ("perspective.set", json!({"name": p}), Via::Invoke),
                                    ("perspective.remove", json!({"name": p}), Via::Invoke),
                                ],
                            );
                        }
                    },
                );
                // relationships
                let rels = objects(m, "relationships");
                let text = count_text(l.t("Relationships", "Relations"), rels.len());
                let menu = [
                    ("relationship.add", json!({}), Via::Invoke),
                    ("relationship.autodetect", json!({}), Via::Invoke),
                ];
                me.branch(
                    ui,
                    cx,
                    out,
                    "rel",
                    1,
                    Icon::Relationship,
                    &text,
                    &menu,
                    None,
                    |me, ui, out| {
                        for (i, r) in &rels {
                            if !me.hit(&rel_text(r)) || !me.seen(ui) {
                                continue;
                            }
                            let sel = Sel::Rel(*i);
                            let on = cx.sel == Some(&sel);
                            let dim = r.get("active").and_then(Value::as_bool) == Some(false);
                            let resp = row(
                                ui,
                                cx.l,
                                2,
                                Icon::Relationship,
                                &rel_text(r),
                                None,
                                on,
                                dim,
                                false,
                            );
                            if resp.clicked() {
                                out.sel = Some(Some(sel));
                            }
                            if resp.double_clicked() && cx.editable {
                                out.form = Some(("relationship.set", crate::model_view::rel_values(r)));
                            }
                            let id = crate::model_view::rel_ref(r);
                            menu_on(
                                &resp,
                                cx,
                                out,
                                &[
                                    ("relationship.set", crate::model_view::rel_values(r), Via::Form),
                                    ("relationship.remove", id, Via::Invoke),
                                ],
                            );
                        }
                    },
                );
                // roles
                let roles = strings(m.get("roles"));
                let text = count_text(l.t("Roles", "Rôles"), roles.len());
                let menu = [
                    ("role.add", json!({}), Via::Invoke),
                    ("role.set_permission", json!({}), Via::Invoke),
                ];
                me.branch(
                    ui,
                    cx,
                    out,
                    "rol",
                    1,
                    Icon::Lock,
                    &text,
                    &menu,
                    None,
                    |me, ui, out| {
                        for r in &roles {
                            me.item_row(
                                ui,
                                cx,
                                out,
                                2,
                                Icon::Lock,
                                r,
                                Item::Role(r.to_string()),
                                false,
                                &[
                                    ("role.set_filter", json!({"role": r}), Via::Form),
                                    ("role.set_permission", json!({"role": r}), Via::Invoke),
                                    ("role.set", json!({"name": r}), Via::Form),
                                    ("role.rename", json!({"name": r}), Via::Form),
                                    ("role.duplicate", json!({"name": r}), Via::Send),
                                    ("role.remove", json!({"name": r}), Via::Invoke),
                                ],
                            );
                        }
                    },
                );
                // shared expressions: the queries and parameters of the model
                let exprs = strings(m.get("expressions"));
                let text = count_text(l.t("Shared expressions", "Expressions partagées"), exprs.len());
                let menu = [("expression.add", json!({}), Via::Invoke)];
                me.branch(
                    ui,
                    cx,
                    out,
                    "exp",
                    1,
                    Icon::File,
                    &text,
                    &menu,
                    None,
                    |me, ui, out| {
                        for e in &exprs {
                            me.item_row(
                                ui,
                                cx,
                                out,
                                2,
                                Icon::File,
                                e,
                                Item::Expression(e.to_string()),
                                false,
                                &[
                                    ("expression.set", json!({"name": e}), Via::Form),
                                    ("expression.rename", json!({"name": e}), Via::Invoke),
                                    ("expression.remove", json!({"name": e}), Via::Invoke),
                                ],
                            );
                        }
                    },
                );
                // tables
                let text = count_text(l.t("Tables", "Tables"), tables.len());
                me.branch(
                    ui,
                    cx,
                    out,
                    "tab",
                    1,
                    Icon::Table,
                    &text,
                    &[],
                    None,
                    |me, ui, out| {
                        for (_, t) in &tables {
                            me.table_ui(ui, cx, out, t, 2);
                        }
                    },
                );
            },
        );
    }

    /// A calculation group and its items (drag an item onto another to move it there).
    fn group_ui(&mut self, ui: &mut Ui, cx: &Cx<'_>, out: &mut Out, g: &Value) {
        let group = s(g, "name").to_string();
        let items: Vec<String> = strings(g.get("calculation_items"))
            .into_iter()
            .map(str::to_string)
            .collect();
        let menu = [
            ("calculation_item.add", json!({"group": group}), Via::Invoke),
            ("calculation_group.set", json!({"name": group}), Via::Form),
            ("calculation_group.remove", json!({"name": group}), Via::Invoke),
        ];
        let key = format!("cg:{group}");
        let sel = Some(Sel::Table(group.clone()));
        self.branch(
            ui,
            cx,
            out,
            &key,
            2,
            Icon::Calculator,
            &group,
            &menu,
            sel,
            |me, ui, out| {
                for (k, name) in items.iter().enumerate() {
                    let item = Item::CalcItem {
                        group: group.clone(),
                        name: name.clone(),
                    };
                    let menu = [
                        (
                            "calculation_item.set",
                            json!({"group": group, "name": name}),
                            Via::Form,
                        ),
                        (
                            "calculation_item.remove",
                            json!({"group": group, "name": name}),
                            Via::Invoke,
                        ),
                    ];
                    let Some(resp) =
                        me.item_row(ui, cx, out, 3, Icon::Calculator, name, item, cx.editable, &menu)
                    else {
                        continue;
                    };
                    resp.dnd_set_drag_payload(ItemDrag {
                        group: group.clone(),
                        name: name.clone(),
                    });
                    // the drop target: a line above the row the item goes to
                    if let Some(d) = resp.dnd_hover_payload::<ItemDrag>()
                        && d.group == group
                        && d.name != *name
                    {
                        let t = Tokens::get(ui.ctx());
                        let y = resp.rect.top();
                        ui.painter().line_segment(
                            [pos2(resp.rect.left(), y), pos2(resp.rect.right(), y)],
                            Stroke::new(2.0, t.ring),
                        );
                    }
                    if let Some(d) = resp.dnd_release_payload::<ItemDrag>()
                        && d.group == group
                        && d.name != *name
                        && cx.editable
                    {
                        out.run = Some((
                            "calculation_item.set",
                            json!({"group": group, "name": d.name, "ordinal": k}),
                        ));
                    }
                }
            },
        );
    }

    /// A table with its columns and measures.
    fn table_ui(&mut self, ui: &mut Ui, cx: &Cx<'_>, out: &mut Out, t: &Value, depth: usize) {
        let name = s(t, "name").to_string();
        // the search: the table when its name or one of its fields holds the text
        let all = self.hit(&name);
        let fields = || {
            ["columns", "measures"]
                .into_iter()
                .flat_map(|k| objects(t, k).into_iter().map(|(_, x)| s(x, "name")))
                .chain(strings(t.get("hierarchies")))
        };
        if !all && !fields().any(|n| self.hit(n)) {
            return;
        }
        let open = self.is_open(&format!("t:{name}"));
        self.drawing.push(Sel::Table(name.clone()));
        if self.seen(ui) {
            self.table_row(ui, cx, out, t, depth, open);
        }
        if !open {
            return;
        }
        // the display folders, each with its menu and, open, its fields (G190), then the fields
        // at the table's root
        for (path, d) in crate::folder_menu::folders(t, false) {
            let parts: Vec<&str> = path.split('\\').collect();
            let above_open = (1..parts.len()).all(|n| {
                parts
                    .get(..n)
                    .is_some_and(|p| self.is_open(&format!("f:{name}:{}", p.join("\\"))))
            });
            if !above_open {
                continue;
            }
            let key = format!("f:{name}:{path}");
            let fopen = self.is_open(&key);
            if !self.seen(ui) {
                if fopen {
                    self.fields_ui(ui, cx, out, t, all, depth + 1 + d, &path);
                }
                continue;
            }
            let leaf = parts.last().copied().unwrap_or_default();
            let r = row(
                ui,
                cx.l,
                depth + 1 + d,
                Icon::Folder,
                leaf,
                Some(fopen),
                false,
                false,
                false,
            );
            if r.clicked() || crate::keyboard::tree_toggle(ui, &r, fopen) {
                self.toggle(&key);
            }
            crate::keyboard::context_menu(&r, |ui| {
                if let Some(x) = crate::folder_menu::items(ui, t, &path, |id| state(cx, id), cx.l) {
                    out.extra = Some(crate::object_menus::Extra::Folder(x));
                }
            });
            if fopen {
                self.fields_ui(ui, cx, out, t, all, depth + 1 + d, &path);
            }
        }
        self.fields_ui(ui, cx, out, t, all, depth, "");
    }

    /// The row of table `t`, which shows its fields when `open`, and its menu.
    fn table_row(&mut self, ui: &mut Ui, cx: &Cx<'_>, out: &mut Out, t: &Value, depth: usize, open: bool) {
        let name = s(t, "name").to_string();
        let menu = [
            ("table.rename", json!({"name": name}), Via::Invoke),
            ("table.remove", json!({"name": name}), Via::Invoke),
            // BIcraft's own: Desktop shows no partitions (G127)
            ("partition.add", json!({"table": name}), Via::Invoke),
            ("partition.set", json!({"table": name}), Via::Invoke),
            ("partition.remove", json!({"table": name}), Via::Invoke),
            (
                "tmdl.script",
                json!({"objects": [{"kind": "table", "name": name}]}),
                Via::Invoke,
            ),
        ];
        // a layout other than the one of all tables: Add to layout, or Add related tables and
        // Remove from layout for a table it shows
        let place = cx
            .layout
            .map(|x| layout_items(cx.model, &name, x))
            .unwrap_or_default();
        let mut menu = menu.to_vec();
        if let Some((id, p)) = place.remove {
            menu.insert(0, (id, p, Via::Invoke));
        }
        let sel = Sel::Table(name.clone());
        let selected = cx.on(&sel);
        let r = row(
            ui,
            cx.l,
            depth,
            Icon::Table,
            &name,
            Some(open),
            selected,
            yes(t, "hidden"),
            false,
        );
        // a plain click opens or closes it too, as Right / Left on the focused row
        let clicked = r.clicked() && pick(ui, out, sel);
        if clicked || crate::keyboard::tree_toggle(ui, &r, open) {
            self.toggle(&format!("t:{name}"));
        }
        let l = cx.l;
        crate::keyboard::context_menu(&r, |ui| {
            ui.set_min_width(200.0);
            if let Some(run) = place_items(ui, &place.add, &place.related, |id| state(cx, id), l) {
                out.run = Some(run);
            }
            items(ui, cx, out, &menu);
            ui.separator();
            if let Some(all) = crate::object_menus::select_items(ui, cx.model, &name, l) {
                out.many = Some(all);
            }
            let more = crate::object_menus::table_model_items(&name, yes(t, "hidden"), l);
            if let Some(p) = crate::object_menus::show(ui, &more, |id| state(cx, id), l) {
                out.picked = Some(p);
            }
            let unhide = crate::object_menus::unhide_all_item(ui, cx.model, &name, |id| state(cx, id), l);
            let props = crate::object_menus::properties_item(ui, Sel::Table(name.clone()), l);
            if let Some(x) = props.or(unhide) {
                out.extra = Some(x);
            }
        });
    }

    /// The columns, hierarchies and measures of table `t` directly in display folder `folder`
    /// (empty: the table's root), one level under `depth`.
    #[allow(clippy::too_many_arguments)]
    fn fields_ui(
        &mut self,
        ui: &mut Ui,
        cx: &Cx<'_>,
        out: &mut Out,
        t: &Value,
        all: bool,
        depth: usize,
        folder: &str,
    ) {
        let name = s(t, "name").to_string();
        let here = |x: &&(usize, &Value)| crate::folder_menu::in_folder(x.1, folder);
        for (_, c) in objects(t, "columns").iter().filter(here) {
            let c = *c;
            let cname = s(c, "name");
            if !all && !self.hit(cname) {
                continue;
            }
            let sel = Sel::Column {
                table: name.clone(),
                name: cname.to_string(),
            };
            self.drawing.push(sel.clone());
            if !self.seen(ui) {
                continue;
            }
            let icon = if yes(c, "calculated") {
                Icon::Calculator
            } else {
                Icon::Column
            };
            let resp = row(
                ui,
                cx.l,
                depth + 1,
                icon,
                cname,
                None,
                cx.on(&sel),
                yes(c, "hidden"),
                false,
            );
            if resp.clicked() {
                pick(ui, out, sel.clone());
            }
            let menu = [
                (
                    "column.rename",
                    json!({"table": name, "name": cname}),
                    Via::Invoke,
                ),
                (
                    "column.remove",
                    json!({"table": name, "name": cname}),
                    Via::Invoke,
                ),
                // also on the Table tab; Desktop's column menu has them (G127)
                (
                    "hierarchy.add",
                    json!({"table": name, "levels": [cname]}),
                    Via::Invoke,
                ),
                (
                    "column.group",
                    json!({"table": name, "column": cname}),
                    Via::Invoke,
                ),
                // the Value styles dialog (G152)
                (
                    "column.set_value_styles",
                    json!({"table": name, "column": cname}),
                    Via::Invoke,
                ),
            ];
            // and Hide or Unhide (New group is in the list above)
            let hide = crate::object_menus::column_items(&name, cname, yes(c, "hidden"), false, cx.l);
            let hide = hide.get(..1).unwrap_or_default();
            crate::keyboard::context_menu(&resp, |ui| {
                ui.set_min_width(200.0);
                items(ui, cx, out, &menu);
                if let Some(p) = crate::object_menus::show(ui, hide, |id| state(cx, id), cx.l) {
                    out.picked = Some(p);
                }
                if let Some(x) = crate::object_menus::properties_item(ui, sel.clone(), cx.l) {
                    out.extra = Some(x);
                }
            });
        }
        // hierarchies, each with its levels
        for (_, h) in objects(t, "hierarchy_levels").iter().filter(here) {
            let h = *h;
            let hname = s(h, "name");
            if !all && !self.hit(hname) {
                continue;
            }
            let hkey = format!("h:{name}:{hname}");
            let hopen = self.open.contains(&hkey);
            if !self.seen(ui) {
                if hopen {
                    self.levels_ui(ui, cx, h, depth + 2);
                }
                continue;
            }
            let sel = Sel::Item(Item::Hierarchy {
                table: name.clone(),
                name: hname.to_string(),
            });
            let resp = row(
                ui,
                cx.l,
                depth + 1,
                Icon::Hierarchy,
                hname,
                Some(hopen),
                cx.sel == Some(&sel),
                yes(h, "hidden"),
                false,
            );
            if resp.clicked() || crate::keyboard::tree_toggle(ui, &resp, hopen) {
                self.toggle(&hkey);
                out.sel = Some(Some(sel));
            }
            menu_on(
                &resp,
                cx,
                out,
                &[
                    ("hierarchy.set", json!({"table": name, "name": hname}), Via::Form),
                    (
                        "hierarchy.remove",
                        json!({"table": name, "name": hname}),
                        Via::Invoke,
                    ),
                ],
            );
            if hopen {
                self.levels_ui(ui, cx, h, depth + 2);
            }
        }
        for (_, x) in objects(t, "measures").iter().filter(here) {
            let x = *x;
            if !all && !self.hit(s(x, "name")) {
                continue;
            }
            self.drawing.push(Sel::Measure {
                table: name.clone(),
                name: s(x, "name").to_string(),
            });
            if self.seen(ui) {
                measure_row(ui, cx, out, &name, x, depth + 1);
            }
        }
    }

    /// The levels of hierarchy `h`.
    fn levels_ui(&mut self, ui: &mut Ui, cx: &Cx<'_>, h: &Value, depth: usize) {
        for (_, level) in objects(h, "levels") {
            if self.seen(ui) {
                let name = s(level, "name");
                row(ui, cx.l, depth, Icon::Column, name, None, false, false, false);
            }
        }
    }
}

/// How far apart Add related tables puts the cards (diagram pixels).
const RELATED_GAP: f64 = 280.0;

/// A command and its parameters.
type Run = (&'static str, Value);

/// What a table's menu does in the layout tab shown, when that is not the one of all tables.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LayoutItems {
    /// The table is not in the layout: Add to layout.
    pub add: Option<Run>,
    /// It is, and tables it is related to are not: Add related tables.
    pub related: Option<Run>,
    /// It is: Remove from layout.
    pub remove: Option<Run>,
}

/// The layout items of table `name`: `layout` is the tab's name, where a table added goes and the tables it has.
pub(crate) fn layout_items(
    model: &Value,
    name: &str,
    (layout, (x, y), has): (&str, (f64, f64), &HashSet<String>),
) -> LayoutItems {
    if !has.contains(name) {
        let p = json!({"table": name, "x": x, "y": y, "diagram": layout});
        return LayoutItems {
            add: Some(("diagram.move", p)),
            ..LayoutItems::default()
        };
    }
    let mut others: Vec<&str> = Vec::new();
    for (_, r) in objects(model, "relationships") {
        let (a, b) = (s(r, "from_table"), s(r, "to_table"));
        let other = if a == name {
            b
        } else if b == name {
            a
        } else {
            continue;
        };
        if !other.is_empty() && !has.contains(other) && !others.contains(&other) {
            others.push(other);
        }
    }
    let places: Vec<Value> = others
        .iter()
        .enumerate()
        .map(|(k, o)| json!({"table": o, "x": x + k as f64 * RELATED_GAP, "y": y}))
        .collect();
    LayoutItems {
        add: None,
        related: (!places.is_empty()).then(|| ("diagram.move", json!({"tables": places, "diagram": layout}))),
        remove: Some((
            "diagram.remove_tables",
            json!({"tables": [name], "diagram": layout}),
        )),
    }
}

/// Add to layout and Add related tables, those there are; the one clicked.
pub(crate) fn place_items(
    ui: &mut Ui,
    add: &Option<Run>,
    related: &Option<Run>,
    state: impl Fn(&str) -> Result<(), String>,
    l: Lang,
) -> Option<Run> {
    let mut picked = None;
    for (text, cmd) in [
        (l.t("Add to layout", "Ajouter à la disposition"), add),
        (l.t("Add related tables", "Ajouter les tables associées"), related),
    ] {
        if let Some((id, p)) = cmd
            && crate::menus::item(ui, text, &state(id), l)
        {
            picked = Some((*id, p.clone()));
            ui.close();
        }
    }
    picked
}

/// A section's text with its count: `Roles (2)`.
fn count_text(text: &str, n: usize) -> String {
    format!("{text} ({n})")
}

fn measure_row(ui: &mut Ui, cx: &Cx<'_>, out: &mut Out, table: &str, x: &Value, depth: usize) {
    let name = s(x, "name");
    let sel = Sel::Measure {
        table: table.to_string(),
        name: name.to_string(),
    };
    let resp = row(
        ui,
        cx.l,
        depth,
        Icon::Measure,
        name,
        None,
        cx.on(&sel),
        yes(x, "hidden"),
        false,
    );
    // New measures from a template: on the selected measures when this one is among them
    let bases: Vec<&str> = if cx.picked.contains(&sel) {
        cx.picked
            .iter()
            .filter_map(|x| match x {
                Sel::Measure { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect()
    } else {
        vec![name]
    };
    let bases = json!({"measures": bases});
    if resp.clicked() {
        pick(ui, out, sel.clone());
    }
    let menu = [
        (crate::bulk_dialog::TEMPLATE, bases, Via::Invoke),
        (
            "measure.rename",
            json!({"table": table, "name": name}),
            Via::Invoke,
        ),
        (
            "measure.remove",
            json!({"table": table, "name": name}),
            Via::Invoke,
        ),
        (
            "tmdl.script",
            json!({"objects": [{"kind": "measure", "table": table, "name": name}]}),
            Via::Invoke,
        ),
    ];
    // and Hide or Unhide
    let hide = crate::object_menus::measure_items(table, name, yes(x, "hidden"), cx.l);
    crate::keyboard::context_menu(&resp, |ui| {
        ui.set_min_width(200.0);
        items(ui, cx, out, &menu);
        if let Some(p) = crate::object_menus::show(ui, &hide, |id| state(cx, id), cx.l) {
            out.picked = Some(p);
        }
        if let Some(x) = crate::object_menus::properties_item(ui, sel, cx.l) {
            out.extra = Some(x);
        }
    });
}

fn state(cx: &Cx<'_>, id: &str) -> Result<(), String> {
    cx.states
        .get(id)
        .cloned()
        .unwrap_or_else(|| Err("not available".into()))
}

/// The right-click menu of a row (nothing when it has no items).
fn menu_on(r: &egui::Response, cx: &Cx<'_>, out: &mut Out, menu: &[(&'static str, Value, Via)]) {
    if menu.is_empty() {
        return;
    }
    crate::keyboard::context_menu(r, |ui| {
        ui.set_min_width(200.0);
        items(ui, cx, out, menu);
    });
}

/// Quick queries: the queries on a user-defined function that the DAX query view runs in a new
/// tab (`function` `None`: those of the Functions node).
fn function_queries(ui: &mut Ui, cx: &Cx<'_>, out: &mut Out, function: Option<&str>) {
    let l = cx.l;
    let st = state(cx, crate::dax_query_tools::QUICK);
    let kinds = [
        ("evaluate_function", true, l.t("Evaluate", "Évaluer")),
        (
            "define_function",
            true,
            l.t("Define and evaluate", "Définir et évaluer"),
        ),
        (
            "define_function_with_references",
            true,
            l.t(
                "Define with references and evaluate",
                "Définir avec les références et évaluer",
            ),
        ),
        (
            "define_new_function",
            false,
            l.t("Define new function", "Définir une nouvelle fonction"),
        ),
        (
            "define_functions",
            false,
            l.t(
                "Define all functions in this model",
                "Définir toutes les fonctions de ce modèle",
            ),
        ),
    ];
    ui.menu_button(l.t("Quick queries", "Requêtes rapides"), |ui| {
        for (kind, on_function, text) in kinds {
            let mut p = json!({"kind": kind});
            if on_function {
                let Some(f) = function else { continue };
                p["function"] = json!(f);
            }
            if crate::menus::item(ui, text, &st, l) {
                out.picked = Some((crate::dax_query_tools::QUICK, p));
                ui.close();
            }
        }
    });
}

/// The menu's items: the registry's button text, greyed with the reason when unavailable.
fn items(ui: &mut Ui, cx: &Cx<'_>, out: &mut Out, menu: &[(&'static str, Value, Via)]) {
    for (id, p, via) in menu {
        let Some(c) = registry::find(id) else { continue };
        let st = state(cx, id);
        if crate::menus::item(ui, c.text(cx.l), &st, cx.l) {
            match via {
                Via::Invoke => out.picked = Some((c.id, p.clone())),
                Via::Form => out.form = Some((c.id, p.clone())),
                Via::Send => out.run = Some((c.id, p.clone())),
            }
            ui.close();
        }
        // the script on the clipboard rather than in a tab
        if *id == crate::tmdl_view::SCRIPT
            && crate::menus::item(ui, cx.l.t("Copy TMDL script", "Copier le script TMDL"), &st, cx.l)
        {
            out.extra = Some(crate::object_menus::Extra::CopyTmdl(p.clone()));
            ui.close();
        }
    }
}

/// The room a row takes.
fn row_size(ui: &Ui) -> egui::Vec2 {
    vec2(ui.available_width().max(60.0), ROW_H)
}

/// One row: a chevron for a branch (`open`), the icon, the name; selected rows are lit, hidden
/// or inactive objects dimmed. Its accessible label is its text (a generic name when empty).
#[allow(clippy::too_many_arguments)]
pub(crate) fn row(
    ui: &mut Ui,
    l: Lang,
    depth: usize,
    icon: Icon,
    text: &str,
    open: Option<bool>,
    selected: bool,
    dim: bool,
    drag: bool,
) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let sense = if drag {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let (rect, resp) = ui.allocate_exact_size(row_size(ui), sense);
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(4), t.selected);
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(4), t.hover);
    }
    let x = rect.min.x + depth as f32 * INDENT;
    let c = pos2(x + 7.0, rect.center().y);
    let ink = if dim { t.text_faint } else { t.text };
    match open {
        Some(true) => widgets::chevron(p, c, 3.5, ink),
        Some(false) => {
            p.line_segment(
                [pos2(c.x - 2.0, c.y - 4.0), pos2(c.x + 2.0, c.y)],
                Stroke::new(1.2, ink),
            );
            p.line_segment(
                [pos2(c.x + 2.0, c.y), pos2(c.x - 2.0, c.y + 4.0)],
                Stroke::new(1.2, ink),
            );
        }
        None => {}
    }
    let ir = Rect::from_center_size(pos2(x + 24.0, rect.center().y), vec2(16.0, 16.0));
    icons::paint(p, ir, icon, ink, dim);
    p.text(
        pos2(x + 36.0, rect.center().y),
        Align2::LEFT_CENTER,
        clip(text, MAX_LABEL),
        theme::font(13.0),
        ink,
    );
    // a nameless object (a damaged snapshot) still has an accessible name
    let label = if text.trim().is_empty() {
        l.t("Object without a name", "Objet sans nom").to_string()
    } else {
        text.to_string()
    };
    resp.widget_info(|| match open {
        Some(open) => egui::WidgetInfo::selected(egui::Role::Button, true, open, &label),
        None => egui::WidgetInfo::selected(egui::Role::Button, true, selected, &label),
    });
    if drag && resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    resp
}
