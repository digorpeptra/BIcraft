//! The Power Query editor's Column from examples, Invoke custom function and session diagnostics
//! (Tools › Start diagnostics, Stop diagnostics): their forms, what they ask the engine
//! (`query.column_from_examples`, `query.functions`, `query.start_diagnostics`,
//! `query.stop_diagnostics`, `query.diagnostics`) and what they show. The formula of Column from
//! examples is always shown before its step is added, with what other formulas would give.
//!
//! Role: render query form

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::app::clip;
use crate::i18n::Lang;
use crate::pq_editor::{Editor, combo, field, names_combo, typed_value};
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

pub const EXAMPLES: &str = "query.column_from_examples";
pub const FUNCTIONS: &str = "query.functions";
pub const DIAGNOSTICS: &str = "query.diagnostics";
pub const DIAGNOSTICS_START: &str = "query.start_diagnostics";
pub const DIAGNOSTICS_STOP: &str = "query.stop_diagnostics";

/// Rows of the preview an example can be typed for.
const EXAMPLE_ROWS: usize = 30;

/// Column from examples: what is typed for each row, and the formula found.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Examples {
    /// The columns read (none: all).
    pub columns: Vec<String>,
    pub name: String,
    /// What is typed, by preview row.
    pub typed: Vec<String>,
    /// What was typed when the formula shown was asked for.
    pub asked: Vec<String>,
    /// The step whose rows the formula was looked for in.
    pub step: Option<String>,
    pub searching: bool,
    pub found: Option<Result<FoundFormula, String>>,
}

/// The formula that gives the examples.
#[derive(Debug, Clone, PartialEq)]
pub struct FoundFormula {
    pub formula: String,
    /// The `add_column` step that adds it.
    pub step: Value,
    /// The new column's values, by preview row.
    pub values: Vec<Value>,
    pub errors: u64,
    /// Another formula that fits gives other values.
    pub ambiguous: bool,
}

/// One parameter of a function query (`query.functions`).
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    pub name: String,
    pub ty: String,
    pub optional: bool,
}

/// A function query: its name and its parameters.
pub type Function = (String, Vec<Parameter>);

/// What an invoked function's parameter is given.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Argument {
    /// 0: a column, 1: a value.
    pub from: usize,
    pub column: String,
    pub value: String,
    /// The value the step had (the gear), kept as it is while its text is not changed.
    pub given: Option<(String, Value)>,
}

/// Invoke custom function.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Invoke {
    pub name: String,
    pub function: String,
    pub arguments: Vec<Argument>,
    /// The function queries; none while they are read.
    pub functions: Option<Result<Vec<Function>, String>>,
    /// The function the arguments are for.
    pub shown: String,
}

/// The diagnostics recorded over the session.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Recording {
    pub running: bool,
    /// Shown once stopped, until closed.
    pub shown: bool,
    pub elapsed_ms: u64,
    pub dropped: u64,
    pub evaluations: Vec<Evaluation>,
}

/// What a query was run for, beside the editor's own evaluations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Load {
    Refresh,
    Page,
}

impl Evaluation {
    /// The step evaluated, or what the whole query was run for.
    fn place(&self, l: Lang) -> String {
        let what = match self.load {
            Some(Load::Refresh) => l.t("refresh", "actualisation"),
            Some(Load::Page) => l.t("rows for a page", "lignes pour une page"),
            None if self.step.is_empty() => "—",
            None => return clip(&self.step, 60),
        };
        match &self.partition {
            Some(p) => format!("{} ({what})", clip(p, 60)),
            None => what.to_string(),
        }
    }
}

/// One evaluation of the recording.
#[derive(Debug, Clone, PartialEq)]
pub struct Evaluation {
    pub query: String,
    pub step: String,
    /// The partition read, of a table that has several.
    pub partition: Option<String>,
    /// Run by a refresh of the model, or for a page, not by the editor.
    pub load: Option<Load>,
    pub elapsed_ms: u64,
    pub rows: Option<u64>,
    pub error: Option<String>,
    /// (connector, text) of each request.
    pub requests: Vec<(String, String)>,
    pub requests_total: u64,
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn uint(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

fn items<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v.get(k).and_then(Value::as_array).into_iter().flatten()
}

impl Examples {
    /// The form for the picked columns.
    pub fn new(columns: Vec<String>) -> Self {
        Self {
            columns,
            ..Self::default()
        }
    }

    /// The examples typed, as `query.column_from_examples` takes them.
    pub fn examples(&self) -> Vec<Value> {
        self.typed
            .iter()
            .enumerate()
            .filter(|(_, t)| !t.is_empty())
            .map(|(i, t)| json!({"row": i, "value": t}))
            .collect()
    }

    /// The formula found for what is typed now.
    pub fn current(&self) -> Option<&FoundFormula> {
        match &self.found {
            Some(Ok(f)) if self.asked == self.typed && !self.searching => Some(f),
            _ => None,
        }
    }

    /// The answer for the examples `asked`.
    pub fn answer(&mut self, r: Result<Value, String>) {
        self.searching = false;
        self.found = Some(match r {
            Ok(v) if v.get("found").and_then(Value::as_bool) == Some(true) => {
                if self.name.trim().is_empty() {
                    self.name = text(&v, "new_name");
                }
                Ok(FoundFormula {
                    formula: text(&v, "formula"),
                    step: v.get("apply").cloned().unwrap_or(Value::Null),
                    values: items(&v, "values").cloned().collect(),
                    errors: uint(&v, "errors"),
                    ambiguous: v.get("ambiguous").and_then(Value::as_bool).unwrap_or(false),
                })
            }
            Ok(_) => Err(String::new()),
            Err(e) => Err(clip(&e, 600)),
        });
    }

    /// The step of the formula found, under the name typed.
    pub fn add_step(&self) -> Result<Value, String> {
        let mut step = self.current().ok_or("formula")?.step.clone();
        step["name"] = json!(self.name);
        Ok(step)
    }
}

impl Invoke {
    /// The step's settings in the form (the gear).
    pub fn of(v: &Value) -> Option<Self> {
        let arguments = v
            .get("arguments")?
            .as_array()?
            .iter()
            .map(|a| match a.get("column").and_then(Value::as_str) {
                Some(c) => Argument {
                    column: c.to_string(),
                    ..Argument::default()
                },
                None => {
                    let x = a.get("value").cloned().unwrap_or(Value::Null);
                    let shown = match &x {
                        Value::Null => String::new(),
                        Value::String(t) => t.clone(),
                        Value::Object(o) => o
                            .values()
                            .next()
                            .map(|d| d.as_str().map_or_else(|| d.to_string(), str::to_string))
                            .unwrap_or_default(),
                        other => other.to_string(),
                    };
                    Argument {
                        from: 1,
                        value: shown.clone(),
                        given: Some((shown, x)),
                        ..Argument::default()
                    }
                }
            })
            .collect();
        let function = text(v, "function");
        Some(Self {
            name: text(v, "name"),
            shown: function.clone(),
            function,
            arguments,
            functions: None,
        })
    }

    /// The parameters of the function picked; none while the functions are read, and for one that is
    /// no query of the window.
    fn listed(&self) -> Option<&[Parameter]> {
        let Some(Ok(list)) = &self.functions else {
            return None;
        };
        let function = list.iter().find(|(n, _)| *n == self.function);
        function.map(|(_, p)| p.as_slice())
    }

    /// Whether the step can be written: its function's parameters are known.
    pub fn ready(&self) -> bool {
        self.listed().is_some()
    }

    /// The function queries read; the first one is picked when none is.
    pub fn answer(&mut self, r: Result<Value, String>) {
        self.functions = Some(match r {
            Ok(v) => Ok(items(&v, "functions")
                .map(|f| {
                    let parameters = items(f, "parameters")
                        .map(|p| Parameter {
                            name: text(p, "name"),
                            ty: text(p, "type"),
                            optional: p.get("optional").and_then(Value::as_bool).unwrap_or(false),
                        })
                        .collect();
                    (text(f, "name"), parameters)
                })
                .collect()),
            Err(e) => Err(clip(&e, 600)),
        });
        if self.function.is_empty()
            && let Some(Ok(list)) = &self.functions
            && let Some((n, _)) = list.first()
        {
            self.function.clone_from(n);
        }
    }

    /// One argument per parameter of the function picked, a column named like it first.
    fn fit(&mut self, columns: &[String]) {
        let Some(parameters) = self.listed() else { return };
        let names: Vec<(String, bool)> = parameters.iter().map(|p| (p.name.clone(), p.optional)).collect();
        if self.shown != self.function {
            self.shown.clone_from(&self.function);
            self.arguments.clear();
        }
        self.arguments.truncate(names.len());
        for (name, optional) in names.iter().skip(self.arguments.len()) {
            let same = columns.iter().find(|c| c.eq_ignore_ascii_case(name));
            self.arguments.push(Argument {
                from: usize::from(*optional && same.is_none()),
                column: same.or(columns.first()).cloned().unwrap_or_default(),
                ..Argument::default()
            });
        }
    }

    /// The `invoke_function` step of the form.
    pub fn step(&self) -> Result<Value, String> {
        let parameters = self.listed().ok_or("function")?;
        let mut arguments: Vec<(Value, bool)> = Vec::with_capacity(self.arguments.len());
        for (a, p) in self.arguments.iter().zip(parameters) {
            if a.from == 0 {
                if a.column.is_empty() {
                    return Err(p.name.clone());
                }
                arguments.push((json!({"column": a.column}), false));
                continue;
            }
            let v = match &a.given {
                Some((shown, v)) if *shown == a.value => v.clone(),
                _ => argument_value(&a.value, &p.ty).ok_or_else(|| p.name.clone())?,
            };
            let left_out = v.is_null() && p.optional;
            arguments.push((json!({"value": v}), left_out));
        }
        // the optional parameters at the end left empty are not given
        while arguments.last().is_some_and(|(_, left_out)| *left_out) {
            arguments.pop();
        }
        let arguments: Vec<Value> = arguments.into_iter().map(|(v, _)| v).collect();
        let mut step = json!({"kind": "invoke_function", "function": self.function, "arguments": arguments});
        if !self.name.trim().is_empty() {
            step["name"] = json!(self.name.trim());
        }
        Ok(step)
    }
}

/// A value typed for a parameter of M type `ty`: none when it is not one.
fn argument_value(typed: &str, ty: &str) -> Option<Value> {
    if typed.is_empty() {
        return Some(Value::Null);
    }
    Some(match ty {
        "number" => Some(typed_value(typed, "double")).filter(Value::is_number)?,
        "logical" => Some(typed_value(typed, "boolean")).filter(Value::is_boolean)?,
        "date" => json!({"date": typed.trim()}),
        "datetime" => json!({"datetime": typed.trim()}),
        "text" => json!(typed),
        // no declared type: a number or true/false when it reads as one
        _ => match (typed_value(typed, "double"), typed_value(typed, "boolean")) {
            (n, _) if n.is_number() => n,
            (_, b) if b.is_boolean() => b,
            _ => json!(typed),
        },
    })
}

impl Recording {
    /// A `query.diagnostics` answer; `shown`: its evaluations are shown, once it is stopped (never
    /// started, it has none).
    pub fn of(v: &Value, shown: bool) -> Self {
        let running = v.get("recording").and_then(Value::as_bool).unwrap_or(false);
        let made = v.get("elapsed_ms").is_some_and(Value::is_u64);
        Self {
            running,
            shown: shown && made && !running,
            elapsed_ms: uint(v, "elapsed_ms"),
            dropped: uint(v, "dropped"),
            evaluations: items(v, "evaluations")
                .map(|x| Evaluation {
                    query: text(x, "query"),
                    step: text(x, "step"),
                    partition: x.get("partition").and_then(Value::as_str).map(str::to_string),
                    load: match text(x, "for").as_str() {
                        "refresh" => Some(Load::Refresh),
                        "page" => Some(Load::Page),
                        _ => None,
                    },
                    elapsed_ms: uint(x, "elapsed_ms"),
                    rows: x.get("rows").and_then(Value::as_u64),
                    error: x.get("error").and_then(Value::as_str).map(str::to_string),
                    requests: items(x, "requests")
                        .map(|r| (text(r, "connector"), text(r, "text")))
                        .collect(),
                    requests_total: uint(x, "requests_total"),
                })
                .collect(),
        }
    }
}

/// The preview's columns and rows.
fn preview(e: &Editor) -> (Vec<String>, &[Vec<Value>]) {
    match &e.preview {
        Some(Ok(p)) => (p.columns.iter().map(|(n, _)| n.clone()).collect(), &p.rows),
        _ => (Vec::new(), &[]),
    }
}

/// Column from examples' form; `true`: look for the formula of what is typed.
pub fn examples_ui(ui: &mut Ui, e: &Editor, f: &mut Examples, l: Lang, t: &Tokens) -> bool {
    let (columns, rows) = preview(e);
    let mut search = false;
    ui.vertical(|ui| {
        ui.label(
            RichText::new(l.t("Column from examples", "Colonne à partir d'exemples")).font(theme::bold(13.0)),
        );
        let from = if f.columns.is_empty() {
            l.t("every column", "toutes les colonnes").to_string()
        } else {
            clip(&f.columns.join(", "), 80)
        };
        ui.label(
            RichText::new(crate::tr!(
                l,
                "Type what the new column should hold for a row or two; the formula is looked for in: {from}.",
                "Tapez ce que la nouvelle colonne doit contenir pour une ou deux lignes ; la formule est cherchée dans : {from}.",
                from
            ))
            .color(t.text_dim),
        );
        let read: Vec<usize> = columns
            .iter()
            .enumerate()
            .filter(|(_, c)| f.columns.is_empty() || f.columns.contains(c))
            .map(|(i, _)| i)
            .take(4)
            .collect();
        // (what is typed stays while the preview is read again)
        if matches!(e.preview, Some(Ok(_))) {
            f.typed.resize(rows.len().min(EXAMPLE_ROWS), String::new());
        }
        // a formula found after another step may read columns this one does not have
        if f.found.is_some() && f.step != e.step {
            f.found = None;
        }
        let hints: Vec<String> = f
            .current()
            .map(|x| x.values.iter().map(|v| crate::pq_editor::cell(v, l)).collect())
            .unwrap_or_default();
        egui::ScrollArea::vertical()
            .id_salt("bicraft-pq-examples")
            .max_height(150.0)
            .min_scrolled_height(150.0)
            .show(ui, |ui| {
                egui::Grid::new("bicraft-pq-examples-grid").show(ui, |ui| {
                    for (i, (typed, row)) in f.typed.iter_mut().zip(rows).enumerate() {
                        let label = crate::tr!(l, "Row {n}", "Ligne {n}", n = i.saturating_add(1));
                        let name = ui.label(&label);
                        let r = ui
                            .add_sized(
                                // a grid's column else starts at egui's least width
                                egui::vec2(200.0, ui.spacing().interact_size.y),
                                crate::text_box::TextEdit::singleline(typed)
                                    .char_limit(500)
                                    .desired_width(200.0)
                                    .hint_text(hints.get(i).cloned().unwrap_or_default()),
                            )
                            .labelled_by(name.id);
                        search |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let shown: Vec<String> = read
                            .iter()
                            .filter_map(|c| row.get(*c))
                            .map(|v| clip(&crate::pq_editor::cell(v, l), 30))
                            .collect();
                        ui.label(RichText::new(shown.join(" · ")).color(t.text_dim));
                        ui.end_row();
                    }
                });
            });
        ui.horizontal(|ui| {
            let typed = f.typed.iter().any(|x| !x.is_empty());
            let ok = typed && !f.searching;
            let why = if typed {
                l.t("Looking for a formula…", "Recherche d'une formule…")
            } else {
                l.t("Type an example first.", "Tapez d'abord un exemple.")
            };
            let r = ui
                .add_enabled(ok, egui::Button::new(l.t("Find the formula", "Chercher la formule")))
                .why_disabled(why);
            search |= r.clicked();
            search &= ok;
            field(
                ui,
                l.t("New column name", "Nom de la nouvelle colonne"),
                &mut f.name,
                160.0,
            );
        });
        let said = found_text(f, l);
        if let Some((said, warn)) = said {
            let r = ui.label(RichText::new(&said).color(if warn { t.warn } else { t.text }));
            // read out wherever the focus is
            crate::keyboard::live_region(ui.ctx(), r.id, &said);
        }
    });
    search
}

/// What the form says of its formula, and whether it is a warning.
fn found_text(f: &Examples, l: Lang) -> Option<(String, bool)> {
    if f.searching {
        return Some((
            l.t("Looking for a formula…", "Recherche d'une formule…").into(),
            false,
        ));
    }
    match &f.found {
        None => None,
        _ if f.asked != f.typed => Some((
            l.t(
                "The examples changed: find the formula again.",
                "Les exemples ont changé : cherchez à nouveau la formule.",
            )
            .into(),
            false,
        )),
        Some(Err(why)) if why.is_empty() => Some((
            format!(
                "⚠ {}",
                l.t(
                    "No formula BIcraft tries gives these examples (parts of a text, cases, joins, parts of dates, ranges and simple sums of numbers). Change an example, or write the formula with Custom column.",
                    "Aucune formule essayée par BIcraft ne donne ces exemples (parties d'un texte, casse, jonctions, parties de dates, tranches et calculs simples de nombres). Changez un exemple, ou écrivez la formule avec Colonne personnalisée."
                )
            ),
            true,
        )),
        Some(Err(why)) => Some((format!("⚠ {why}"), true)),
        Some(Ok(x)) => {
            let formula = clip(&x.formula, 400);
            let mut said = crate::tr!(l, "Formula found: {formula}", "Formule trouvée : {formula}", formula);
            if x.ambiguous {
                said.push(' ');
                said.push_str(l.t(
                    "⚠ Other formulas also give these examples but not the same column: check the values, or type one more example.",
                    "⚠ D'autres formules donnent aussi ces exemples, mais pas la même colonne : vérifiez les valeurs, ou tapez un exemple de plus.",
                ));
            }
            if x.errors > 0 {
                said.push(' ');
                said.push_str(&crate::trn!(
                    l,
                    x.errors,
                    ["⚠ It fails on {n} row.", "⚠ It fails on {n} rows."],
                    ["⚠ Elle échoue sur {n} ligne.", "⚠ Elle échoue sur {n} lignes."]
                ));
            }
            Some((said, x.ambiguous || x.errors > 0))
        }
    }
}

/// Invoke custom function's form.
pub fn invoke_ui(ui: &mut Ui, e: &Editor, f: &mut Invoke, l: Lang, t: &Tokens) {
    let (columns, _) = preview(e);
    f.fit(&columns);
    ui.label(
        RichText::new(l.t("Invoke custom function", "Appeler une fonction personnalisée"))
            .font(theme::bold(13.0)),
    );
    let names: Vec<String> = match &f.functions {
        None => {
            ui.spinner();
            ui.label(l.t("Reading the functions…", "Lecture des fonctions…"));
            return;
        }
        Some(Err(why)) => {
            ui.label(RichText::new(format!("⚠ {why}")).color(t.warn));
            return;
        }
        Some(Ok(list)) => list.iter().map(|(n, _)| n.clone()).collect(),
    };
    if names.is_empty() {
        ui.label(
            RichText::new(l.t(
                "No query is a function: make one with Create function in a query's menu, or write one in a blank query.",
                "Aucune requête n'est une fonction : créez-en une avec Créer une fonction dans le menu d'une requête, ou écrivez-la dans une requête vide.",
            ))
            .color(t.text_dim),
        );
        return;
    }
    field(
        ui,
        l.t("New column name", "Nom de la nouvelle colonne"),
        &mut f.name,
        140.0,
    );
    names_combo(
        ui,
        "pq-invoke-function",
        l.t("Function query", "Requête de fonction"),
        &names,
        &mut f.function,
    );
    let kinds = [l.t("Column", "Colonne"), l.t("Value", "Valeur")];
    if !f.ready() {
        let name = clip(&f.function, 60);
        let said = crate::tr!(
            l,
            "⚠ {name} is not a function query: change this step in the formula bar, or pick a function query.",
            "⚠ {name} n'est pas une requête de fonction : modifiez cette étape dans la barre de formule, ou choisissez une requête de fonction.",
            name
        );
        ui.end_row();
        ui.label(RichText::new(said).color(t.warn));
    }
    let parameters = f.listed().unwrap_or_default().to_vec();
    for (i, (a, p)) in f.arguments.iter_mut().zip(&parameters).enumerate() {
        ui.end_row();
        let what = if p.optional {
            crate::tr!(
                l,
                "{name} ({ty}, optional)",
                "{name} ({ty}, facultatif)",
                name = clip(&p.name, 60),
                ty = p.ty
            )
        } else {
            format!("{} ({})", clip(&p.name, 60), p.ty)
        };
        combo(ui, &format!("pq-invoke-kind-{i}"), &what, &kinds, &mut a.from);
        if a.from == 0 {
            names_combo(
                ui,
                &format!("pq-invoke-column-{i}"),
                &crate::tr!(
                    l,
                    "Column for {name}",
                    "Colonne pour {name}",
                    name = clip(&p.name, 60)
                ),
                &columns,
                &mut a.column,
            );
        } else {
            field(
                ui,
                &crate::tr!(l, "Value of {name}", "Valeur de {name}", name = clip(&p.name, 60)),
                &mut a.value,
                140.0,
            );
        }
    }
    ui.end_row();
}

/// The recording stopped: each evaluation with BIcraft's own time; `true`: close it.
pub fn recording_ui(ui: &mut Ui, r: &Recording, l: Lang, t: &Tokens) -> bool {
    let mut close = false;
    widgets::card(t).show(ui, |ui| {
        ui.label(RichText::new(l.t("Query diagnostics", "Diagnostics de requête")).font(theme::bold(13.0)));
        let requests: u64 = r.evaluations.iter().map(|x| x.requests_total).sum();
        ui.label(crate::tr!(
            l,
            "Recorded for {ms} ms · evaluations: {n} · source requests: {requests} · times are BIcraft's own",
            "Enregistré pendant {ms} ms · évaluations : {n} · requêtes à la source : {requests} · les temps sont ceux de BIcraft",
            ms = r.elapsed_ms,
            n = r.evaluations.len(),
            requests
        ));
        if r.dropped > 0 {
            ui.label(
                RichText::new(crate::tr!(
                    l,
                    "⚠ The first evaluations were dropped: {n}",
                    "⚠ Les premières évaluations ont été abandonnées : {n}",
                    n = r.dropped
                ))
                .color(t.warn),
            );
        }
        egui::ScrollArea::vertical()
            .id_salt("bicraft-pq-recording")
            .max_height(160.0)
            .min_scrolled_height(160.0)
            .show(ui, |ui| {
                for x in &r.evaluations {
                    let rows = x.rows.map_or_else(|| "—".to_string(), |n| n.to_string());
                    ui.label(crate::tr!(
                        l,
                        "{query} › {step} · {ms} ms · rows: {rows} · source requests: {requests}",
                        "{query} › {step} · {ms} ms · lignes : {rows} · requêtes à la source : {requests}",
                        query = clip(&x.query, 60),
                        step = x.place(l),
                        ms = x.elapsed_ms,
                        rows,
                        requests = x.requests_total
                    ));
                    if let Some(err) = &x.error {
                        ui.label(RichText::new(format!("⚠ {}", clip(err, 300))).color(t.warn));
                    }
                    for (connector, text) in &x.requests {
                        ui.label(RichText::new(format!("{connector} — {}", clip(text, 300))).monospace());
                    }
                }
            });
        close = ui
            .button(l.t("Close diagnostics", "Fermer les diagnostics"))
            .clicked();
    });
    close
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value typed for a parameter is of its type or refused, and one read back by the gear
    /// goes back as it was while its text is left alone.
    #[test]
    fn arguments_take_their_parameters_types() {
        assert_eq!(argument_value("2,5", "number"), Some(json!(2.5)));
        assert_eq!(argument_value("abc", "number"), None);
        assert_eq!(argument_value("5", "text"), Some(json!("5")));
        assert_eq!(argument_value("5", "any"), Some(json!(5.0)));
        assert_eq!(argument_value("", "date"), Some(Value::Null));
        let step = json!({"kind": "invoke_function", "function": "F", "name": "N",
            "arguments": [{"value": "5"}, {"value": {"date": "2024-01-31"}}, {"column": "A"}]});
        let mut f = Invoke::of(&step).unwrap();
        f.answer(Ok(json!({"functions": [{"name": "F", "parameters": [
            {"name": "a", "type": "any"}, {"name": "b", "type": "any"}, {"name": "c", "type": "any"},
            {"name": "d", "type": "any", "optional": true}]}]})));
        f.fit(&["A".to_string()]);
        assert_eq!(f.step(), Ok(step));
    }

    /// The gear on a call of a function that is no query (a step of its own query, a query removed
    /// since): its arguments stay, and OK never writes the call without them.
    #[test]
    fn a_call_of_an_unlisted_function_keeps_its_arguments() {
        let step = json!({"kind": "invoke_function", "function": "Gone", "name": "N",
            "arguments": [{"value": 5}, {"column": "A"}]});
        let mut f = Invoke::of(&step).unwrap();
        f.answer(Ok(
            json!({"functions": [{"name": "F", "parameters": [{"name": "a", "type": "any"}]}]}),
        ));
        f.fit(&["A".to_string()]);
        assert_eq!(f.arguments.len(), 2);
        assert!(f.step().is_err());
        // another function picked asks its own
        f.function = "F".into();
        f.fit(&["A".to_string()]);
        assert_eq!(f.arguments.len(), 1);
        assert!(f.step().is_ok());
    }
}
