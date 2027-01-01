//! A macro's file (docs/macros.md): what the user did, as a list of engine commands and their
//! parameters, in a readable JSON the user keeps, passes on or writes by hand. It is data and never
//! code: only the commands of [`ALLOWED`] are read, none of which reads or writes a file, opens a
//! connection, refreshes, changes a role or a credential or starts a program, and a macro holds no
//! web address. A macro comes from anybody: its size, steps, depth and questions are bounded, and
//! what does not fit is an error that names the step.
//!
//! Role: parse command
//!
//! ```json
//! {"bicraft_macro": 1, "name": "House measures",
//!  "ask": [{"id": "amount", "kind": "column", "default": "Sales[Amount]"}],
//!  "steps": [{"command": "measure.add", "params": {"table": "{{amount:table}}", "name": "Total",
//!                                                  "expression": "SUM({{amount:dax}})"}},
//!            {"command": "visual.format", "params": {"header": false},
//!             "target": {"object": "visual", "which": "each", "type": "tableEx", "page": "current"}}]}
//! ```
//!
//! A text of the parameters holds places to fill, `{{id}}`: a question's answer, an object an
//! earlier step made (`makes`), or `{{target}}`, what the step is being run on. `{{id:dax}}` writes
//! a table, a column or a measure as DAX does, `{{id:table}}` and `{{id:name}}` give its parts. Two
//! braces that open no place are written `{{{{`.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::command_ui::{Kind, Obj};
use crate::params::{allow, opt_str, str_param};
use crate::{Command, Replay, find_command};

/// The key that says a JSON file is a macro, and its version.
pub(crate) const MARK: &str = "bicraft_macro";
const VERSION: u64 = 1;
/// Largest macro, in bytes of JSON.
pub(crate) const MAX_BYTES: usize = 1 << 20;
/// Most steps of a macro.
pub(crate) const MAX_STEPS: usize = 200;
/// Most questions a macro asks.
pub(crate) const MAX_ASKS: usize = 50;
/// Longest name of a macro, in characters.
const MAX_NAME: usize = 100;
/// Longest description, label or answer, in characters.
pub(crate) const MAX_TEXT: usize = 10_000;
/// Deepest parameters.
const MAX_DEPTH: usize = 60;
/// Most objects one step names for the next ones.
const MAX_MADE: usize = 100;
/// The place filled with what a step is being run on.
pub(crate) const TARGET: &str = "target";

/// The commands a macro may hold: edits of the report, and of the model's measures, columns'
/// presentation, hierarchies, calculation groups and tables written in DAX. Left out on purpose:
/// what reads or writes files, Power Query and its sources, refreshes, storage, roles and
/// relationships (they carry the security filters), custom visuals (they are programs), and what
/// removes tables or columns.
pub(crate) const ALLOWED: &[&str] = &[
    "measure.add",
    "measure.quick",
    "measure.from_template",
    "measure.set",
    "measure.rename",
    "measure.remove",
    "measure.move",
    "column.add",
    "column.set",
    "column.rename",
    "column.group",
    "column.set_value_styles",
    "model.apply_value_styles",
    "table.set",
    "table.rename",
    "model.add_date_table",
    "hierarchy.add",
    "hierarchy.set",
    "hierarchy.remove",
    "calculation_group.add",
    "calculation_group.set",
    "calculation_group.remove",
    "calculation_item.add",
    "calculation_item.set",
    "calculation_item.remove",
    "function.add",
    "function.set",
    "parameter.what_if",
    "parameter.fields",
    "perspective.add",
    "perspective.set",
    "perspective.remove",
    "culture.add",
    "translation.set",
    "report_measure.add",
    "report_measure.set",
    "report_measure.remove",
    "report.apply",
    "report.rebind",
    "report.filter",
    "report.clear_filters",
    "report.settings",
    "report.query_reduction",
    "report.add_apply_all_slicers",
    "filter.order",
    "filter.move",
    "page.add",
    "page.remove",
    "page.rename",
    "page.move",
    "page.set_active",
    "page.set_landing",
    "page.set_display_option",
    "page.set_direction",
    "report.live_refresh",
    "page.arrange",
    "page.format",
    "page.format_filter_pane",
    "page.filter",
    "page.clear_filters",
    "page.set_type",
    "page.interactions",
    "visual.add",
    "visual.set_position",
    "visual.place",
    "visual.bind",
    "visual.unbind",
    "visual.move_field",
    "visual.set_aggregation",
    "visual.set_type",
    "visual.rename_field",
    "visual.show_value_as",
    "visual.show_items_no_data",
    "visual.set_data_format",
    "visual.add_sparkline",
    "visual.edit_sparkline",
    "visual.calculation.add",
    "visual.calculation.set",
    "visual.calculation.remove",
    "visual.bind_hierarchy",
    "textbox.add",
    "textbox.set",
    "image.add",
    "image.set",
    "shape_map.set_map",
    "button.add",
    "shape.add",
    "icon.add",
    "icon.set",
    "visual.set_action",
    "visual.remove",
    "visual.set_title",
    "visual.set_sort",
    "visual.filter",
    "visual.clear_filters",
    "visual.format",
    "visual.axis",
    "visual.analytics",
    "visual.small_multiples",
    "visual.tooltip_page",
    "visual.drill_filter",
    "visual.order",
    "visual.set_hidden",
    "visual.rename_group",
    "visual.tab_order",
    "visual.cut",
    "visual.paste",
    "visual.replace_fields",
    "visual.copy_format",
    "visual.duplicate",
    "visual.move",
    "visual.align",
    "visual.group",
    "visual.ungroup",
    "visual.mobile",
    "visual.mobile_format",
    "visual.mobile_auto",
    "visual.mobile_remove_all",
    "visual.series",
    "visual.conditional",
    "slicer.set_sync",
    "bookmark.capture",
    "bookmark.update",
    "bookmark.set",
    "bookmark.remove",
    "bookmark.group",
    "bookmark.ungroup",
    "bookmark.rename_group",
    "theme.set",
    "theme.remove",
    "theme.set_colors",
    "theme.set_text_classes",
    "theme.set_visual_style",
    "theme.customize",
    "theme.from_visual",
    "identity.apply",
    "identity.save",
    "identity.delete",
    "zones.same",
    "zones.align",
    "visual.icons",
];

/// Commands that work on several visuals at once, not on each: a step gives them the whole list.
const TOGETHER: &[&str] = &[
    "visual.align",
    "zones.align",
    "visual.group",
    "visual.order",
    "visual.tab_order",
    "page.set_direction",
];

/// The command `id` of a macro, or why a macro may not hold it.
pub(crate) fn allowed(id: &str) -> Result<&'static Command, String> {
    let Some(cmd) = find_command(id) else {
        return Err(crate::repair_hints::unknown_command(id));
    };
    if ALLOWED.contains(&id) && cmd.replay == Replay::Exact {
        return Ok(cmd);
    }
    Err(format!(
        "a macro cannot hold `{id}`: it holds edits of the report and of the model's measures and columns only, \
         nothing that reads or writes files, reaches a source, changes who sees what or runs a program"
    ))
}

/// Refuses parameters a macro may not give `cmd`: a file's path, a web address, too deep a value.
pub(crate) fn check_params(cmd: &Command, params: &Value) -> Result<(), String> {
    let Value::Object(o) = params else {
        return Err("`params` is the object of the command's parameters".into());
    };
    let given = |k: &str| o.get(k).is_some_and(|v| !v.is_null());
    if let Some(p) = cmd.server.paths.iter().find(|p| given(p.name)) {
        return Err(format!("`{}` names a file: a macro reads none", p.name));
    }
    if cmd.id == "visual.set_action"
        && let Some(k) = o.keys().find(|k| k.starts_with("url") && given(k))
    {
        return Err(format!("`{k}` opens a web address: a macro holds none"));
    }
    if let Some(c) = o.get("data_category").and_then(Value::as_str)
        && ["weburl", "imageurl"].contains(&c.to_ascii_lowercase().as_str())
    {
        return Err("`data_category` makes web addresses of the values: a macro does not".into());
    }
    check_values(params, 0)
}

fn check_values(v: &Value, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("the parameters are more than {MAX_DEPTH} levels deep"));
    }
    match v {
        Value::String(s) if s.contains("://") || s.trim_start().starts_with("\\\\") => {
            let shown = crate::not_found::quoted(s);
            Err(format!("{shown} holds an address: a macro holds none"))
        }
        Value::Array(a) => a
            .iter()
            .try_for_each(|x| check_values(x, depth.saturating_add(1))),
        Value::Object(o) => o
            .iter()
            // the address of a document's published schema: nothing opens it
            .filter(|(k, _)| k.as_str() != "$schema")
            .try_for_each(|(_, x)| check_values(x, depth.saturating_add(1))),
        _ => Ok(()),
    }
}

/// What a question asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AskKind {
    Table,
    /// `Table[Column]`.
    Column,
    /// `[Measure]`.
    Measure,
    /// `Table[Hierarchy]`.
    Hierarchy,
    Text,
    Number,
    Color,
}

pub(crate) const ASK_KINDS: &[(&str, AskKind)] = &[
    ("table", AskKind::Table),
    ("column", AskKind::Column),
    ("measure", AskKind::Measure),
    ("hierarchy", AskKind::Hierarchy),
    ("text", AskKind::Text),
    ("number", AskKind::Number),
    ("color", AskKind::Color),
];

impl AskKind {
    pub fn name(self) -> &'static str {
        ASK_KINDS
            .iter()
            .find(|(_, k)| *k == self)
            .map_or("text", |(n, _)| n)
    }

    fn named(name: &str) -> Result<Self, String> {
        let names = || ASK_KINDS.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ");
        ASK_KINDS
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, k)| *k)
            .ok_or_else(|| format!("a question's `kind` is one of {}, not `{name}`", names()))
    }
}

/// A value asked when the macro starts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ask {
    pub id: String,
    pub kind: AskKind,
    pub label: Option<String>,
    /// What was recorded: the answer when the report has it too.
    pub default: Option<Value>,
}

/// Where a visual's step looks for its visuals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Where {
    CurrentPage,
    EveryPage,
}

/// What a step is run on, in place of the object it was recorded on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Target {
    /// The one selected visual.
    Selected,
    /// Each of the selected visuals.
    EachSelected,
    /// Each visual, of one type or of all.
    Visuals {
        of: Option<String>,
        on: Where,
    },
    CurrentPage,
    EachPage,
    /// Each table whose name matches.
    Tables {
        name: String,
    },
    /// Each column, or each measure, whose name and table match.
    Fields {
        measures: bool,
        table: String,
        name: String,
    },
}

const TARGET_SHAPE: &str = "a `target` is {object: \"visual\", which: \"selected\"|\"each_selected\"|\"each\", type?, \
     page?: \"current\"|\"all\"}, {object: \"page\", which: \"current\"|\"each\"}, {object: \"table\", which: \
     \"each\", name} or {object: \"column\"|\"measure\", which: \"each\", table?, name}";

impl Target {
    pub fn parse(v: &Value) -> Result<Target, String> {
        allow(v, &["object", "which", "type", "page", "table", "name"])?;
        let text = |k: &str| -> Result<Option<String>, String> {
            match opt_str(v, k)? {
                Some(s) if s.chars().count() > MAX_NAME.saturating_mul(4) => {
                    Err(format!("`{k}` is too long"))
                }
                s => Ok(s.filter(|s| !s.is_empty()).map(str::to_string)),
            }
        };
        let any = |k: &str| text(k).map(|t| t.unwrap_or_else(|| "*".into()));
        match (str_param(v, "object")?, str_param(v, "which")?) {
            ("visual", "selected") => Ok(Target::Selected),
            ("visual", "each_selected") => Ok(Target::EachSelected),
            ("visual", "each") => Ok(Target::Visuals {
                of: text("type")?,
                on: match opt_str(v, "page")? {
                    None | Some("current") => Where::CurrentPage,
                    Some("all") => Where::EveryPage,
                    Some(_) => return Err(TARGET_SHAPE.into()),
                },
            }),
            ("page", "current") => Ok(Target::CurrentPage),
            ("page", "each") => Ok(Target::EachPage),
            ("table", "each") => Ok(Target::Tables { name: any("name")? }),
            (object @ ("column" | "measure"), "each") => Ok(Target::Fields {
                measures: object == "measure",
                table: any("table")?,
                name: any("name")?,
            }),
            _ => Err(TARGET_SHAPE.into()),
        }
    }

    pub fn json(&self) -> Value {
        match self {
            Target::Selected => json!({"object": "visual", "which": "selected"}),
            Target::EachSelected => json!({"object": "visual", "which": "each_selected"}),
            Target::Visuals { of, on } => {
                let page = if *on == Where::EveryPage { "all" } else { "current" };
                let mut v = json!({"object": "visual", "which": "each", "page": page});
                if let (Some(of), Some(o)) = (of, v.as_object_mut()) {
                    o.insert("type".into(), json!(of));
                }
                v
            }
            Target::CurrentPage => json!({"object": "page", "which": "current"}),
            Target::EachPage => json!({"object": "page", "which": "each"}),
            Target::Tables { name } => json!({"object": "table", "which": "each", "name": name}),
            Target::Fields {
                measures,
                table,
                name,
            } => json!({
                "object": if *measures { "measure" } else { "column" },
                "which": "each", "table": table, "name": name,
            }),
        }
    }

    /// Whether it may stand for several objects.
    pub fn many(&self) -> bool {
        !matches!(self, Target::Selected | Target::CurrentPage)
    }

    fn object(&self) -> Obj {
        match self {
            Target::Selected | Target::EachSelected | Target::Visuals { .. } => Obj::Visual,
            Target::CurrentPage | Target::EachPage => Obj::Page,
            Target::Tables { .. } => Obj::Table,
            Target::Fields { measures: true, .. } => Obj::Measure,
            Target::Fields { .. } => Obj::Column,
        }
    }

    /// In English, for the sentences.
    pub fn say(&self) -> String {
        let pattern = |name: &str| {
            if name == "*" {
                String::new()
            } else {
                format!(" named {name}")
            }
        };
        match self {
            Target::Selected => "the selected visual".into(),
            Target::EachSelected => "each selected visual".into(),
            Target::Visuals { of, on } => format!(
                "each {}visual {}",
                of.as_ref().map(|t| format!("{t} ")).unwrap_or_default(),
                if *on == Where::EveryPage {
                    "of the report"
                } else {
                    "of this page"
                }
            ),
            Target::CurrentPage => "this page".into(),
            Target::EachPage => "each page".into(),
            Target::Tables { name } => format!("each table{}", pattern(name)),
            Target::Fields {
                measures,
                table,
                name,
            } => format!(
                "each {}{}{}",
                if *measures { "measure" } else { "column" },
                pattern(name),
                if table == "*" {
                    String::new()
                } else {
                    format!(" of the tables named {table}")
                }
            ),
        }
    }
}

/// The parameter of `cmd` that names a `what`.
pub(crate) fn key_of(cmd: &Command, what: Obj) -> Option<&'static str> {
    cmd.form
        .iter()
        .find(|p| p.kind == Kind::Name(what))
        .map(|p| p.name)
}

pub(crate) fn has_key(cmd: &Command, name: &str) -> bool {
    cmd.form.iter().any(|p| p.name == name)
}

pub(crate) fn together(cmd: &Command) -> bool {
    TOGETHER.contains(&cmd.id)
}

/// Whether `cmd` can be run on `t`.
pub(crate) fn fits(cmd: &Command, t: &Target) -> bool {
    match t.object() {
        Obj::Visual => {
            let named = has_key(cmd, "visual") || (together(cmd) && has_key(cmd, "visuals"));
            named && has_key(cmd, "page") && !(together(cmd) && *t == Target::Selected)
        }
        Obj::Page => has_key(cmd, "page"),
        o @ (Obj::Column | Obj::Measure) => key_of(cmd, o).is_some() && has_key(cmd, "table"),
        o => key_of(cmd, o).is_some(),
    }
}

/// The parameters a target of this kind gives, which the step does not hold itself.
pub(crate) fn given_by(cmd: &Command, t: &Target) -> Vec<&'static str> {
    match t.object() {
        Obj::Visual => vec!["page", "visual", "visuals"],
        Obj::Page => vec!["page"],
        o @ (Obj::Column | Obj::Measure) => key_of(cmd, o).into_iter().chain(["table"]).collect(),
        o => key_of(cmd, o).into_iter().collect(),
    }
}

/// One step: a command, what it is run on, and what it leaves for the next steps.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Step {
    pub command: String,
    pub params: Map<String, Value>,
    /// `None`: what the parameters name.
    pub target: Option<Target>,
    /// The parameters the target stands for as they were recorded, to go back to them.
    pub recorded: Map<String, Value>,
    /// The pages, visuals and bookmarks the step makes, in their order: names for the next steps.
    pub makes: Vec<String>,
}

/// A macro.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Macro {
    pub name: String,
    pub description: Option<String>,
    pub ask: Vec<Ask>,
    pub steps: Vec<Step>,
}

pub(crate) fn check_name(name: &str) -> Result<&str, String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > MAX_NAME || n.chars().any(char::is_control) {
        return Err(format!(
            "a macro's name has 1 to {MAX_NAME} characters, on one line"
        ));
    }
    Ok(n)
}

pub(crate) fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id != TARGET
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn list<'v>(v: &'v Value, key: &str, max: usize) -> Result<&'v [Value], String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) if a.len() <= max => Ok(a),
        Some(Value::Array(_)) => Err(format!("`{key}` holds more than {max} items")),
        Some(_) => Err(format!("`{key}` must be a list")),
    }
}

fn long_text(v: &Value, key: &str) -> Result<Option<String>, String> {
    match opt_str(v, key)? {
        Some(s) if s.chars().count() > MAX_TEXT => {
            Err(format!("`{key}` is longer than {MAX_TEXT} characters"))
        }
        s => Ok(s.filter(|s| !s.is_empty()).map(str::to_string)),
    }
}

impl Macro {
    /// Reads a macro file.
    pub fn from_bytes(bytes: &[u8]) -> Result<Macro, String> {
        if bytes.len() > MAX_BYTES {
            return Err(format!(
                "larger than {} KB, the most a macro takes",
                MAX_BYTES / 1024
            ));
        }
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("not a macro: {e}"))?;
        Macro::parse(&v)
    }

    /// Reads a macro, whole or not at all.
    pub fn parse(v: &Value) -> Result<Macro, String> {
        match v.get(MARK).and_then(Value::as_u64) {
            Some(VERSION) => {}
            Some(n) => {
                return Err(format!(
                    "a macro of version {n}: this BIcraft reads version {VERSION}"
                ));
            }
            None => return Err(format!("not a macro: `{MARK}` is missing")),
        }
        allow(v, &[MARK, "name", "description", "ask", "steps"])?;
        let name = check_name(str_param(v, "name")?)?.to_string();
        let mut ask = Vec::new();
        for (i, a) in list(v, "ask", MAX_ASKS)?.iter().enumerate() {
            ask.push(Self::parse_ask(a).map_err(|e| format!("question {}: {e}", i.saturating_add(1)))?);
        }
        let mut steps = Vec::new();
        for (i, s) in list(v, "steps", MAX_STEPS)?.iter().enumerate() {
            steps.push(Self::parse_step(s).map_err(|e| format!("step {}: {e}", i.saturating_add(1)))?);
        }
        let m = Macro {
            name,
            description: long_text(v, "description")?,
            ask,
            steps,
        };
        m.check()?;
        Ok(m)
    }

    fn parse_ask(v: &Value) -> Result<Ask, String> {
        allow(v, &["id", "kind", "label", "default"])?;
        let id = str_param(v, "id")?;
        if !is_id(id) {
            return Err("`id` is made of small letters, digits and `_` (and is not `target`)".into());
        }
        let kind = AskKind::named(str_param(v, "kind")?)?;
        let default = v.get("default").filter(|d| !d.is_null()).cloned();
        if let Some(d) = &default {
            check_answer(kind, d).map_err(|e| format!("`default`: {e}"))?;
        }
        Ok(Ask {
            id: id.to_string(),
            kind,
            label: long_text(v, "label")?,
            default,
        })
    }

    fn parse_step(v: &Value) -> Result<Step, String> {
        allow(v, &["command", "params", "target", "recorded", "makes"])?;
        let command = str_param(v, "command")?;
        let cmd = allowed(command)?;
        let object = |k: &str| match v.get(k) {
            None | Some(Value::Null) => Ok(Map::new()),
            Some(Value::Object(o)) => Ok(o.clone()),
            Some(_) => Err(format!("`{k}` must be an object")),
        };
        let mut makes = Vec::new();
        for m in list(v, "makes", MAX_MADE)? {
            match m.as_str() {
                Some(m) if is_id(m) => makes.push(m.to_string()),
                _ => return Err("`makes` lists names of small letters, digits and `_`".into()),
            }
        }
        let step = Step {
            command: command.to_string(),
            params: object("params")?,
            target: match v.get("target") {
                None | Some(Value::Null) => None,
                Some(t) => Some(Target::parse(t)?),
            },
            recorded: object("recorded")?,
            makes,
        };
        check_params(cmd, &Value::Object(step.params.clone()))?;
        check_values(&Value::Object(step.recorded.clone()), 0)?;
        if let Some(t) = &step.target {
            if !fits(cmd, t) {
                return Err(format!("`{command}` cannot be run on {}", t.say()));
            }
            if let Some(k) = given_by(cmd, t).iter().find(|k| step.params.contains_key(**k)) {
                return Err(format!("`{k}` is given by the target: leave it out of `params`"));
            }
            if t.many() && !step.makes.is_empty() {
                return Err("a step run on several objects names none of what it makes (`makes`)".into());
            }
        }
        Ok(step)
    }

    /// The places of the texts are all filled by something: a question, or a step before.
    pub fn check(&self) -> Result<(), String> {
        let mut known: BTreeSet<&str> = BTreeSet::new();
        for a in &self.ask {
            if !known.insert(&a.id) {
                return Err(format!("two questions are called `{}`", a.id));
            }
        }
        for (i, s) in self.steps.iter().enumerate() {
            let at = |e: String| format!("step {}: {e}", i.saturating_add(1));
            for p in s.places().map_err(at)? {
                if p.id == TARGET {
                    if s.target.is_none() {
                        return Err(at("`{{target}}` needs a `target`".into()));
                    }
                } else if !known.contains(p.id.as_str()) {
                    return Err(at(format!(
                        "it uses `{}`, which no question asks for and no step before it makes",
                        p.id
                    )));
                }
            }
            for m in &s.makes {
                if !known.insert(m) {
                    return Err(at(format!("`{m}` is already the name of something else")));
                }
            }
        }
        Ok(())
    }

    pub fn json(&self) -> Value {
        let steps: Vec<Value> = self.steps.iter().map(Step::json).collect();
        let mut v = json!({MARK: VERSION, "name": self.name});
        if let Some(o) = v.as_object_mut() {
            if let Some(d) = &self.description {
                o.insert("description".into(), json!(d));
            }
            if !self.ask.is_empty() {
                o.insert("ask".into(), self.ask.iter().map(Ask::json).collect());
            }
            o.insert("steps".into(), json!(steps));
        }
        v
    }

    /// The file's bytes.
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        let mut b = serde_json::to_vec_pretty(&self.json()).map_err(|e| e.to_string())?;
        b.push(b'\n');
        if b.len() > MAX_BYTES {
            return Err(format!("the macro is larger than {} KB", MAX_BYTES / 1024));
        }
        Ok(b)
    }
}

impl Ask {
    pub fn json(&self) -> Value {
        let mut v = json!({"id": self.id, "kind": self.kind.name()});
        if let Some(o) = v.as_object_mut() {
            if let Some(l) = &self.label {
                o.insert("label".into(), json!(l));
            }
            if let Some(d) = &self.default {
                o.insert("default".into(), d.clone());
            }
        }
        v
    }
}

impl Step {
    pub fn json(&self) -> Value {
        let mut v = json!({"command": self.command, "params": self.params});
        if let Some(o) = v.as_object_mut() {
            if let Some(t) = &self.target {
                o.insert("target".into(), t.json());
            }
            if !self.recorded.is_empty() {
                o.insert("recorded".into(), json!(self.recorded));
            }
            if !self.makes.is_empty() {
                o.insert("makes".into(), json!(self.makes));
            }
        }
        v
    }

    /// The places its texts hold.
    pub fn places(&self) -> Result<Vec<Place>, String> {
        fn of(v: &Value, out: &mut Vec<Place>) -> Result<(), String> {
            match v {
                Value::String(s) => out.extend(pieces(s)?.into_iter().filter_map(|p| match p {
                    Piece::Place(p) => Some(p),
                    Piece::Text(_) => None,
                })),
                Value::Array(a) => a.iter().try_for_each(|x| of(x, out))?,
                Value::Object(o) => o.values().try_for_each(|x| of(x, out))?,
                _ => {}
            }
            Ok(())
        }
        // (the depth was checked when it was read)
        let mut out = Vec::new();
        self.params.values().try_for_each(|v| of(v, &mut out))?;
        Ok(out)
    }

    /// The step in one English sentence.
    pub fn say(&self, ask: &[Ask]) -> String {
        let label = find_command(&self.command).map_or(self.command.as_str(), |c| c.place.label);
        let on = self
            .target
            .as_ref()
            .map(|t| format!(", on {}", t.say()))
            .unwrap_or_default();
        let details = details(&self.params, ask);
        let told: Vec<String> = details.iter().map(|(k, v)| format!("{k} {v}")).collect();
        let sep = if told.is_empty() { "" } else { ": " };
        format!("{label}{on}{sep}{}", told.join(", "))
    }
}

/// Most parameters a sentence tells, and the longest value of one, in characters.
const TOLD: usize = 6;
const TOLD_CHARS: usize = 60;

/// The parameters of a step to tell in its sentence: their names, and their values cut short.
pub(crate) fn details(params: &Map<String, Value>, ask: &[Ask]) -> Vec<(String, String)> {
    params
        .iter()
        .take(TOLD)
        .map(|(k, v)| {
            let text = match v {
                Value::String(s) => readable(s, ask).split_whitespace().collect::<Vec<_>>().join(" "),
                other => other.to_string(),
            };
            let cut: String = text.chars().take(TOLD_CHARS).collect();
            let more = if cut.len() < text.len() { "…" } else { "" };
            (k.replace('_', " "), format!("{cut}{more}"))
        })
        .collect()
}

/// `text` as a reader wants it: what was recorded in the place of each question, and the name of
/// what a step made.
fn readable(text: &str, ask: &[Ask]) -> String {
    let Ok(parts) = pieces(text) else {
        return text.to_string();
    };
    let said = |p: &Place| {
        let was = ask.iter().find(|a| a.id == p.id).and_then(|a| a.default.as_ref());
        let was = match was {
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => return p.id.replace('_', " "),
        };
        match (p.form, crate::edit::parse_column_ref(&was)) {
            (Form::Table, Ok((table, _))) => table,
            (Form::Name, Ok((_, name))) => name,
            _ => was,
        }
    };
    parts
        .iter()
        .map(|p| match p {
            Piece::Text(t) => t.clone(),
            Piece::Place(p) => said(p),
        })
        .collect()
}

/// Whether `v` can answer a question of `kind`, whatever the report.
pub(crate) fn check_answer(kind: AskKind, v: &Value) -> Result<(), String> {
    match (kind, v) {
        (AskKind::Number, Value::Number(_)) => Ok(()),
        (AskKind::Number, _) => Err("a number is expected".into()),
        (_, Value::String(s)) if s.chars().count() > MAX_TEXT => {
            Err(format!("longer than {MAX_TEXT} characters"))
        }
        (AskKind::Color, Value::String(s)) if !crate::visual_props::is_color(s) => {
            Err("a colour #RRGGBB is expected".into())
        }
        (AskKind::Table | AskKind::Column | AskKind::Measure | AskKind::Hierarchy, Value::String(s))
            if s.trim().is_empty() =>
        {
            Err(format!("the name of a {} is expected", kind.name()))
        }
        (_, Value::String(_)) => Ok(()),
        (_, _) => Err("a text is expected".into()),
    }
}

/// How a place writes what fills it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    Plain,
    Dax,
    Table,
    Name,
}

/// `{{id}}` or `{{id:form}}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub id: String,
    pub form: Form,
}

impl Place {
    /// As it is written.
    pub fn text(&self) -> String {
        let form = match self.form {
            Form::Plain => "",
            Form::Dax => ":dax",
            Form::Table => ":table",
            Form::Name => ":name",
        };
        format!("{{{{{}{form}}}}}", self.id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Piece {
    Text(String),
    Place(Place),
}

/// A text of the parameters cut at its places.
pub(crate) fn pieces(text: &str) -> Result<Vec<Piece>, String> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("{{") {
        plain.push_str(rest.get(..at).unwrap_or_default());
        let after = rest.get(at.saturating_add(2)..).unwrap_or_default();
        if let Some(next) = after.strip_prefix("{{") {
            plain.push_str("{{");
            rest = next;
            continue;
        }
        let (inside, next) = after
            .split_once("}}")
            .ok_or("`{{` opens a place that `}}` does not close (write `{{{{` for two braces)")?;
        let (id, form) = match inside.split_once(':') {
            None => (inside, Form::Plain),
            Some((id, "dax")) => (id, Form::Dax),
            Some((id, "table")) => (id, Form::Table),
            Some((id, "name")) => (id, Form::Name),
            Some(_) => return Err(bad_place(inside)),
        };
        if !(is_id(id) || id == TARGET) {
            return Err(bad_place(inside));
        }
        if !plain.is_empty() {
            out.push(Piece::Text(std::mem::take(&mut plain)));
        }
        out.push(Piece::Place(Place {
            id: id.to_string(),
            form,
        }));
        rest = next;
    }
    plain.push_str(rest);
    if !plain.is_empty() {
        out.push(Piece::Text(plain));
    }
    Ok(out)
}

fn bad_place(inside: &str) -> String {
    format!(
        "{} is no place of a macro: {{{{id}}}}, {{{{id:dax}}}}, {{{{id:table}}}} or {{{{id:name}}}}",
        crate::not_found::quoted(inside)
    )
}

/// `text` as a macro writes it, with nothing in it read as a place.
pub(crate) fn escape(text: &str) -> String {
    text.replace("{{", "{{{{")
}

/// Whether `name` matches `pattern`, where `*` stands for any text and `?` for one character;
/// capitals do not count.
pub(crate) fn matches(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let n: Vec<char> = name.to_lowercase().chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    // the last `*` met, and where the name was then
    let mut star: Option<(usize, usize)> = None;
    while let Some(c) = n.get(j) {
        match p.get(i) {
            Some('*') => {
                star = Some((i, j));
                i = i.saturating_add(1);
            }
            Some(x) if *x == '?' || x == c => {
                i = i.saturating_add(1);
                j = j.saturating_add(1);
            }
            _ => match star {
                Some((at, from)) => {
                    let from = from.saturating_add(1);
                    star = Some((at, from));
                    i = at.saturating_add(1);
                    j = from;
                }
                None => return false,
            },
        }
    }
    p.get(i..).unwrap_or_default().iter().all(|c| *c == '*')
}
