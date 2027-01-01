//! Playing a macro ([`crate::macro_file`]) on the open report: each step is run on what its target
//! stands for here (the selected visual, each table whose name matches), its places filled with
//! the answers given and with what the steps before it made. `macro.run` is one undo step, all or
//! nothing; `macro.check` plays the same steps on a copy of the model and the report and says what
//! would change and, step by step, what does not apply.
//!
//! Role: evaluate command

use std::collections::{BTreeMap, BTreeSet};

use bicraft_model::SemanticModel;
use bicraft_report::Report;
use serde_json::{Map, Value, json};

use crate::command_ui::Obj;
use crate::edit::{dax_column, dax_measure, dax_table, parse_column_ref};
use crate::macro_file::{
    Ask, AskKind, Form, MAX_STEPS, Macro, Piece, Place, Step, TARGET, Target, Where, allowed, check_answer,
    check_params, escape, key_of, matches, pieces, together,
};
use crate::params::opt_str;
use crate::{HistoryLimits, Session, find_command};

/// Most commands one run of a macro makes, all steps together.
const MAX_RUNS: usize = 5_000;
/// Most bytes of text the filled parameters of one run hold.
const MAX_FILLED: usize = 64 << 20;
/// Most objects a step's report names, and most changes a check lists.
const MAX_LISTED: usize = 200;

/// What fills a place.
#[derive(Debug, Clone, PartialEq)]
enum Held {
    Table(String),
    Column(String, String),
    /// Its table and its name.
    Measure(String, String),
    /// An answer that names nothing of the model.
    Value(Value),
    /// The name of a page, a visual or a bookmark.
    Name(String),
}

impl Held {
    fn fill(&self, p: &Place) -> Result<Value, String> {
        let text = match (self, p.form) {
            (Held::Table(t) | Held::Column(t, _) | Held::Measure(t, _), Form::Table) => t.clone(),
            (Held::Table(t), Form::Plain | Form::Name) => t.clone(),
            (Held::Table(t), Form::Dax) => dax_table(t),
            (Held::Column(t, c), Form::Plain | Form::Dax) => dax_column(t, c),
            (Held::Measure(_, m), Form::Plain | Form::Dax) => dax_measure(m),
            (Held::Column(_, n) | Held::Measure(_, n), Form::Name) => n.clone(),
            (Held::Value(v), Form::Plain) => return Ok(v.clone()),
            (Held::Value(Value::String(s)), Form::Dax) => bicraft_daxlang::text_literal(s),
            (Held::Value(v), Form::Dax) => v.to_string(),
            (Held::Name(n), Form::Plain | Form::Name) => n.clone(),
            _ => return Err(format!("`{}` is not a table, a column or a measure", p.id)),
        };
        Ok(Value::String(text))
    }
}

type Known = BTreeMap<String, Held>;

/// `v` with its places filled; `room`: the bytes of text it may still take.
fn fill(v: &Value, known: &Known, room: &mut usize) -> Result<Value, String> {
    let mut take = |s: &str| -> Result<(), String> {
        *room = room
            .checked_sub(s.len())
            .ok_or("the macro writes too much text: run it on fewer objects")?;
        Ok(())
    };
    Ok(match v {
        Value::String(s) => {
            let parts = pieces(s)?;
            let held = |p: &Place| {
                known
                    .get(&p.id)
                    .ok_or_else(|| format!("`{}` is made by a step that was left out or did not apply", p.id))
            };
            if let [Piece::Place(p)] = parts.as_slice() {
                let v = held(p)?.fill(p)?;
                take(v.as_str().unwrap_or_default())?;
                return Ok(v);
            }
            let mut out = String::new();
            for part in &parts {
                let text = match part {
                    Piece::Text(t) => t.clone(),
                    Piece::Place(p) => match held(p)?.fill(p)? {
                        Value::String(s) => s,
                        other => other.to_string(),
                    },
                };
                take(&text)?;
                out.push_str(&text);
            }
            Value::String(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| fill(x, known, room)).collect::<Result<_, _>>()?),
        Value::Object(o) => Value::Object(fill_all(o, known, room)?),
        other => other.clone(),
    })
}

fn fill_all(o: &Map<String, Value>, known: &Known, room: &mut usize) -> Result<Map<String, Value>, String> {
    o.iter()
        .map(|(k, v)| Ok((k.clone(), fill(v, known, room)?)))
        .collect()
}

/// What the caller says of a run: `macro.run`'s parameters.
#[derive(Debug, Clone, Default)]
pub(crate) struct Given {
    /// The page shown (`None`: the report's active one) and the visuals selected on it.
    page: Option<String>,
    visuals: Vec<String>,
    values: Map<String, Value>,
    /// Steps to leave out, counted from 1.
    without: BTreeSet<usize>,
}

impl Given {
    pub fn of(p: &Value) -> Result<Given, String> {
        let list = |k: &str| match p.get(k) {
            None | Some(Value::Null) => Ok(&[][..]),
            Some(Value::Array(a)) if a.len() <= MAX_RUNS => Ok(a.as_slice()),
            Some(Value::Array(_)) => Err(format!("`{k}` holds more than {MAX_RUNS} items")),
            Some(_) => Err(format!("`{k}` must be a list")),
        };
        let visuals = list("visuals")?
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .ok_or("`visuals` lists names of visuals")
            })
            .collect::<Result<_, _>>()?;
        let without = list("without")?
            .iter()
            .map(|v| {
                v.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .filter(|n| (1..=MAX_STEPS).contains(n))
                    .ok_or("`without` lists numbers of steps, from 1")
            })
            .collect::<Result<_, _>>()?;
        Ok(Given {
            page: opt_str(p, "page")?.map(str::to_string),
            visuals,
            values: match p.get("values") {
                None | Some(Value::Null) => Map::new(),
                Some(Value::Object(o)) => o.clone(),
                Some(_) => return Err("`values` is an object: each question's id and its answer".into()),
            },
            without,
        })
    }

    /// The page shown.
    fn page_of(&self, r: &Report) -> Result<usize, String> {
        if let Some(p) = &self.page {
            return crate::report::page_index(r, p);
        }
        if r.pages.is_empty() {
            return Err("the report has no page".into());
        }
        let active = r.active_page.as_ref();
        Ok(active
            .and_then(|p| crate::report::page_index(r, p).ok())
            .unwrap_or(0))
    }
}

/// The object of the model `v` names, for a question of `kind`.
fn answer(m: Option<&SemanticModel>, kind: AskKind, v: &Value) -> Result<Held, String> {
    check_answer(kind, v)?;
    let text = v.as_str().unwrap_or_default().trim();
    let model = || m.ok_or("there is no model: open a file or start a new model");
    match kind {
        AskKind::Table => {
            let m = model()?;
            let t = m.table(text).ok_or_else(|| crate::not_found::table(m, text))?;
            Ok(Held::Table(t.name.clone()))
        }
        // (a level of a hierarchy stands where a column does)
        AskKind::Column if crate::report_fix::parse_level(text).is_some() => {
            let level = crate::report_fix::parse_level(text)
                .and_then(|l| crate::report_fix::model_level(model().ok()?, &l))
                .ok_or_else(|| format!("the model has no hierarchy level {text}"))?;
            Ok(Held::Value(json!(crate::report_fix::level_text(&level))))
        }
        AskKind::Hierarchy => {
            let m = model()?;
            let (t, h) = parse_column_ref(text)?;
            let t = m.table(&t).ok_or_else(|| crate::not_found::table(m, &t))?;
            let (h, _) = crate::report_fix::hierarchies(t)
                .into_iter()
                .find(|(x, _)| x.eq_ignore_ascii_case(&h))
                .ok_or_else(|| format!("table `{}` has no hierarchy named `{h}`", t.name))?;
            Ok(Held::Column(t.name.clone(), h.to_string()))
        }
        AskKind::Column => {
            let m = model()?;
            let (t, c) = parse_column_ref(text)?;
            let t = m.table(&t).ok_or_else(|| crate::not_found::table(m, &t))?;
            let c = t.column(&c).ok_or_else(|| crate::not_found::column(t, &c))?;
            Ok(Held::Column(t.name.clone(), c.name.clone()))
        }
        AskKind::Measure => {
            let m = model()?;
            let name = match text.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
                Some(n) => n.replace("]]", "]"),
                None => match parse_column_ref(text) {
                    Ok((_, n)) => n,
                    Err(_) => text.to_string(),
                },
            };
            let (t, x) = m
                .measure(&name)
                .ok_or_else(|| crate::not_found::measure(m, &name))?;
            Ok(Held::Measure(t.name.clone(), x.name.clone()))
        }
        AskKind::Text | AskKind::Number | AskKind::Color => Ok(Held::Value(v.clone())),
    }
}

/// The answer of a question, given or recorded, and why it does not do here.
fn answered(m: Option<&SemanticModel>, a: &Ask, given: &Given) -> Result<Held, String> {
    let v = given
        .values
        .get(&a.id)
        .filter(|v| !v.is_null())
        .or(a.default.as_ref());
    match v {
        Some(v) => answer(m, a.kind, v),
        None => Err("no answer is given".into()),
    }
}

/// Whether what was recorded for the question exists in the open model.
pub(crate) fn default_fits(s: &Session, a: &Ask) -> Result<(), String> {
    answered(s.model.as_ref(), a, &Given::default()).map(|_| ())
}

fn answers(s: &Session, m: &Macro, given: &Given) -> Result<(Known, Vec<(String, String)>), String> {
    if let Some(k) = given.values.keys().find(|k| !m.ask.iter().any(|a| a.id == **k)) {
        let ids: Vec<&str> = m.ask.iter().map(|a| a.id.as_str()).collect();
        return Err(format!(
            "the macro asks no `{k}` (it asks: {})",
            if ids.is_empty() {
                "nothing".into()
            } else {
                ids.join(", ")
            }
        ));
    }
    let (mut known, mut wrong) = (Known::new(), Vec::new());
    for a in &m.ask {
        match answered(s.model.as_ref(), a, given) {
            Ok(h) => {
                known.insert(a.id.clone(), h);
            }
            Err(e) => wrong.push((a.id.clone(), e)),
        }
    }
    Ok((known, wrong))
}

/// One thing a step is run on.
#[derive(Debug, Clone, Default)]
struct On {
    /// The parameters it gives.
    params: Map<String, Value>,
    /// What to call it.
    label: String,
    held: Option<Held>,
}

fn map(items: &[(&str, Value)]) -> Map<String, Value> {
    items.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect()
}

/// The visuals of a target, as (page, visual) indices.
fn visuals_of(r: &Report, t: &Target, given: &Given) -> Result<Vec<(usize, usize)>, String> {
    let here = given.page_of(r)?;
    let Target::Visuals { of, on } = t else {
        let page = r.pages.get(here).ok_or("the report has no page")?;
        let mut picked = Vec::new();
        for v in &given.visuals {
            let i = crate::report::visual_index(page, v)?;
            if !picked.contains(&(here, i)) {
                picked.push((here, i));
            }
        }
        return match (picked.as_slice(), t) {
            ([], _) => Err("no visual is selected: select one first (`visuals`)".into()),
            ([_, _, ..], Target::Selected) => {
                Err("several visuals are selected: this step takes one, or change its target to each selected visual".into())
            }
            _ => Ok(picked),
        };
    };
    Ok(r.pages
        .iter()
        .enumerate()
        .filter(|(i, _)| *on == Where::EveryPage || *i == here)
        .flat_map(|(i, p)| p.visuals.iter().enumerate().map(move |(j, v)| (i, j, v)))
        // (a group is no visual of its own)
        .filter(|(_, _, v)| match (&v.visual_type, of) {
            (Some(have), Some(want)) => have.eq_ignore_ascii_case(want),
            (have, None) => have.is_some(),
            (None, Some(_)) => false,
        })
        .map(|(i, j, _)| (i, j))
        .collect())
}

/// What `step` is run on here, in the order of the report or of the model.
fn targets(s: &Session, step: &Step, given: &Given) -> Result<Vec<On>, String> {
    let Some(t) = &step.target else {
        return Ok(vec![On::default()]);
    };
    let cmd = allowed(&step.command)?;
    let report = || crate::report::report_ref(s);
    let model = || {
        s.model
            .as_ref()
            .ok_or("there is no model: open a file or start a new model")
    };
    let page_on = |p: &bicraft_report::Page| On {
        params: map(&[("page", json!(p.name))]),
        label: p.display_name.clone(),
        held: Some(Held::Name(p.name.clone())),
    };
    Ok(match t {
        Target::CurrentPage => {
            let r = report()?;
            let i = given.page_of(r)?;
            r.pages.get(i).map(page_on).into_iter().collect()
        }
        Target::EachPage => report()?.pages.iter().map(page_on).collect(),
        Target::Selected | Target::EachSelected | Target::Visuals { .. } => {
            let r = report()?;
            let found = visuals_of(r, t, given)?;
            let named = |(i, j): &(usize, usize)| {
                let p = r.pages.get(*i)?;
                Some((p, p.visuals.get(*j)?))
            };
            if together(cmd) {
                let mut by_page: BTreeMap<usize, Vec<Value>> = BTreeMap::new();
                for at in &found {
                    if let Some((_, v)) = named(at) {
                        by_page.entry(at.0).or_default().push(json!(v.name));
                    }
                }
                by_page
                    .into_iter()
                    .filter_map(|(i, names)| {
                        let p = r.pages.get(i)?;
                        Some(On {
                            label: format!("{} ({} visuals)", p.display_name, names.len()),
                            params: map(&[("page", json!(p.name)), ("visuals", Value::Array(names))]),
                            held: None,
                        })
                    })
                    .collect()
            } else {
                found
                    .iter()
                    .filter_map(named)
                    .map(|(p, v)| On {
                        params: map(&[("page", json!(p.name)), ("visual", json!(v.name))]),
                        label: format!(
                            "{} {} ({})",
                            v.visual_type.as_deref().unwrap_or("group"),
                            v.name,
                            p.display_name
                        ),
                        held: Some(Held::Name(v.name.clone())),
                    })
                    .collect()
            }
        }
        Target::Tables { name } => {
            let key = key_of(cmd, Obj::Table).ok_or("the command names no table")?;
            shown_tables(model()?)
                .filter(|t| matches(name, &t.name))
                .map(|t| On {
                    params: map(&[(key, json!(t.name))]),
                    label: t.name.clone(),
                    held: Some(Held::Table(t.name.clone())),
                })
                .collect()
        }
        Target::Fields {
            measures,
            table,
            name,
        } => {
            let what = if *measures { Obj::Measure } else { Obj::Column };
            let key = key_of(cmd, what).ok_or("the command names no column or measure")?;
            let mut out = Vec::new();
            for t in shown_tables(model()?).filter(|t| matches(table, &t.name)) {
                let mut add = |n: &str, held: Held| {
                    out.push(On {
                        params: map(&[("table", json!(t.name)), (key, json!(n))]),
                        label: dax_column(&t.name, n),
                        held: Some(held),
                    });
                };
                if *measures {
                    for x in t.measures.iter().filter(|x| matches(name, &x.name)) {
                        add(&x.name, Held::Measure(t.name.clone(), x.name.clone()));
                    }
                } else {
                    for c in t
                        .columns
                        .iter()
                        .filter(|c| !c.is_row_number() && matches(name, &c.name))
                    {
                        add(&c.name, Held::Column(t.name.clone(), c.name.clone()));
                    }
                }
            }
            out
        }
    })
}

/// The tables but the hidden calendars Power BI makes for its automatic dates.
fn shown_tables(m: &SemanticModel) -> impl Iterator<Item = &bicraft_model::Table> {
    m.tables
        .iter()
        .filter(|t| !crate::model_props::is_auto_date_table(t))
}

/// The names of the pages, the visuals and the bookmarks, in their order.
pub(crate) fn names(r: Option<&Report>) -> Vec<String> {
    let Some(r) = r else { return Vec::new() };
    let pages = r.pages.iter().map(|p| p.name.clone());
    let visuals = r
        .pages
        .iter()
        .flat_map(|p| p.visuals.iter().map(|v| v.name.clone()));
    let marks = r.bookmarks.iter().map(|b| b.name.clone());
    pages.chain(visuals).chain(marks).collect()
}

/// Those of `after` that were not in `before`: what a command made, once each.
pub(crate) fn made(before: &[String], after: Vec<String>) -> Vec<String> {
    let mut seen: BTreeSet<&str> = before.iter().map(String::as_str).collect();
    let mut out = Vec::new();
    for n in &after {
        if seen.insert(n) {
            out.push(n.clone());
        }
    }
    out
}

/// How a step went.
struct Outcome {
    index: usize,
    on: Vec<String>,
    count: usize,
    left_out: bool,
    error: Option<String>,
}

impl Outcome {
    fn json(&self, step: &Step, ask: &[Ask]) -> Value {
        let mut v = json!({
            "step": self.index, "command": step.command, "sentence": step.say(ask),
            "count": self.count, "ok": self.error.is_none(),
        });
        if let Some(o) = v.as_object_mut() {
            let on: Vec<&String> = self.on.iter().filter(|l| !l.is_empty()).collect();
            if !on.is_empty() {
                o.insert("on".into(), json!(on));
            }
            if self.left_out {
                o.insert("left_out".into(), json!(true));
            } else if self.count == 0 && self.error.is_none() {
                o.insert(
                    "note".into(),
                    json!("nothing here matches: the step changes nothing"),
                );
            }
            if let Some(e) = &self.error {
                o.insert("error".into(), json!(e));
            }
        }
        v
    }
}

/// Plays the steps in order. `go_on`: past a step that does not apply, to say it of all of them.
fn play(
    s: &mut Session,
    m: &Macro,
    given: &Given,
    mut known: Known,
    go_on: bool,
    run: fn(&mut Session, &str, &Value) -> Result<Value, String>,
) -> Vec<Outcome> {
    let mut out = Vec::new();
    let (mut runs, mut room) = (0usize, MAX_FILLED);
    for (i, step) in m.steps.iter().enumerate() {
        let mut o = Outcome {
            index: i.saturating_add(1),
            on: Vec::new(),
            count: 0,
            left_out: given.without.contains(&i.saturating_add(1)),
            error: None,
        };
        if !o.left_out {
            let went = targets(s, step, given).and_then(|all| {
                for on in all {
                    runs = runs.saturating_add(1);
                    if runs > MAX_RUNS {
                        return Err(format!("the macro would run more than {MAX_RUNS} commands"));
                    }
                    if s.is_cancelled() {
                        return Err(crate::CANCELLED.into());
                    }
                    crate::server_limits::still_time()?;
                    one(s, step, &on, &mut known, &mut room, run).map_err(|e| {
                        if on.label.is_empty() {
                            e
                        } else {
                            format!("{}: {e}", on.label)
                        }
                    })?;
                    o.count = o.count.saturating_add(1);
                    if o.on.len() < MAX_LISTED {
                        o.on.push(on.label);
                    }
                }
                Ok(())
            });
            o.error = went.err();
        }
        let failed = o.error.is_some();
        out.push(o);
        if failed && (!go_on || s.is_cancelled() || runs > MAX_RUNS) {
            break;
        }
    }
    out
}

/// Runs `step` on one thing.
fn one(
    s: &mut Session,
    step: &Step,
    on: &On,
    known: &mut Known,
    room: &mut usize,
    run: fn(&mut Session, &str, &Value) -> Result<Value, String>,
) -> Result<(), String> {
    let cmd = allowed(&step.command)?;
    match &on.held {
        Some(h) => known.insert(TARGET.into(), h.clone()),
        None => known.remove(TARGET),
    };
    let mut params = fill_all(&step.params, known, room)?;
    params.extend(on.params.clone());
    let params = Value::Object(params);
    // an answer is held to what the file is
    check_params(cmd, &params)?;
    if step.makes.is_empty() {
        return run(s, cmd.id, &params).map(|_| ());
    }
    let before = names(s.report.as_ref());
    run(s, cmd.id, &params)?;
    let now = made(&before, names(s.report.as_ref()));
    for (id, name) in step.makes.iter().zip(now) {
        known.insert(id.clone(), Held::Name(name));
    }
    Ok(())
}

/// The first thing that stops the run, in words.
fn stopped(m: &Macro, wrong: &[(String, String)], outcomes: &[Outcome]) -> Option<String> {
    if let Some((id, e)) = wrong.first() {
        let was = m
            .ask
            .iter()
            .find(|a| a.id == *id)
            .and_then(|a| a.default.as_ref())
            .and_then(Value::as_str)
            .map(|d| format!(" (recorded with {d})"))
            .unwrap_or_default();
        return Some(format!(
            "the macro asks for `{id}`{was}: {e}; give it in `values`"
        ));
    }
    let o = outcomes.iter().find(|o| o.error.is_some())?;
    let sentence = m
        .steps
        .get(o.index.saturating_sub(1))
        .map(|s| find_command(&s.command).map_or(s.command.as_str(), |c| c.place.label))
        .unwrap_or_default();
    Some(format!(
        "step {} ({sentence}) does not apply: {}",
        o.index,
        o.error.as_deref().unwrap_or_default()
    ))
}

/// `macro.run`: the macro played on the open report, in one undo step.
pub(crate) fn run(s: &mut Session, m: &Macro, p: &Value) -> Result<Value, String> {
    let given = Given::of(p)?;
    m.check()?;
    let (known, wrong) = answers(s, m, &given)?;
    if let Some(e) = stopped(m, &wrong, &[]) {
        return Err(e);
    }
    let outcomes = s.as_one_step(&format!("Macro: {}", m.name), |s, exec| {
        let outcomes = play(s, m, &given, known, false, exec);
        match stopped(m, &[], &outcomes) {
            Some(e) => Err(format!("{e}; nothing was changed")),
            None => Ok(outcomes),
        }
    })?;
    Ok(json!({"name": m.name, "ran": ran(&outcomes), "steps": steps_json(m, &outcomes)}))
}

fn ran(outcomes: &[Outcome]) -> usize {
    outcomes.iter().fold(0usize, |n, o| n.saturating_add(o.count))
}

fn steps_json(m: &Macro, outcomes: &[Outcome]) -> Vec<Value> {
    outcomes
        .iter()
        .filter_map(|o| Some(o.json(m.steps.get(o.index.checked_sub(1)?)?, &m.ask)))
        .collect()
}

/// `macro.check`: what `macro.run` with the same parameters would change, and what does not apply.
/// Played on a copy: the session is not touched.
pub(crate) fn check(s: &mut Session, m: &Macro, p: &Value) -> Result<Value, String> {
    let given = Given::of(p)?;
    m.check()?;
    let (known, wrong) = answers(s, m, &given)?;
    let mut copy = s.private();
    copy.set_history_limits(HistoryLimits {
        max_steps: 0,
        ..HistoryLimits::default()
    });
    copy.cancel.clone_from(&s.cancel);
    copy.model.clone_from(&s.model);
    copy.report.clone_from(&s.report);
    copy.data_root.clone_from(&s.data_root);
    // the file's rows are lent to the copy while it plays: a step that reads them finds them
    copy.source = s.source.take();
    // a step that needs a missing answer says so itself
    let played = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        play(&mut copy, m, &given, known, true, Session::execute)
    }));
    s.source = copy.source.take();
    let outcomes = played.map_err(|_| crate::refusal::fault("", ""))?;
    if s.is_cancelled() {
        return Err(crate::CANCELLED.into());
    }
    let d = bicraft_diff::diff(
        &bicraft_diff::Input {
            model: s.model.as_ref(),
            report: s.report.as_ref(),
            data: None,
        },
        &bicraft_diff::Input {
            model: copy.model.as_ref(),
            report: copy.report.as_ref(),
            data: None,
        },
        &bicraft_diff::Options::default(),
    );
    let changes: Vec<Value> = d
        .changes
        .iter()
        .take(MAX_LISTED)
        .map(|c| json!({"change": c.change, "object": c.object, "id": c.id, "label": c.label}))
        .collect();
    let questions: Vec<Value> = wrong
        .iter()
        .map(|(id, e)| json!({"id": id, "problem": e}))
        .collect();
    Ok(json!({
        "name": m.name,
        "applies": wrong.is_empty() && outcomes.iter().all(|o| o.error.is_none()),
        "problem": stopped(m, &wrong, &outcomes),
        "questions": questions,
        "ran": ran(&outcomes),
        "steps": steps_json(m, &outcomes),
        "changes": changes,
        "change_count": d.changes.len(),
        "summary": d.summary,
    }))
}

/// Writes the recorded answer of question `a` in the steps, which ask it no more.
pub(crate) fn fix(m: &mut Macro, a: &Ask) -> Result<(), String> {
    let v = a
        .default
        .as_ref()
        .ok_or("nothing was recorded for this question: it stays one")?;
    let text = v.as_str().unwrap_or_default().trim();
    // (its names as they are written, whatever report is open)
    let held = match a.kind {
        AskKind::Table => Held::Table(text.to_string()),
        AskKind::Column if crate::report_fix::parse_level(text).is_some() => Held::Value(v.clone()),
        AskKind::Column | AskKind::Hierarchy => {
            let (t, c) = parse_column_ref(text)?;
            Held::Column(t, c)
        }
        AskKind::Measure => return fix_measure(m, a, text),
        AskKind::Text | AskKind::Number | AskKind::Color => Held::Value(v.clone()),
    };
    fix_with(m, a, &|p| held.fill(p))
}

/// A measure's table is not in its answer: a step that uses it goes on asking.
fn fix_measure(m: &mut Macro, a: &Ask, text: &str) -> Result<(), String> {
    let name = text.strip_prefix('[').and_then(|x| x.strip_suffix(']'));
    let held = Held::Measure(
        String::new(),
        name.map_or_else(|| text.to_string(), |n| n.replace("]]", "]")),
    );
    fix_with(m, a, &|p| match p.form {
        Form::Table => Err("a step uses the measure's table: the question stays".into()),
        _ => held.fill(p),
    })
}

fn fix_with(m: &mut Macro, a: &Ask, by: &dyn Fn(&Place) -> Result<Value, String>) -> Result<(), String> {
    fn put(v: &Value, id: &str, by: &dyn Fn(&Place) -> Result<Value, String>) -> Result<Value, String> {
        Ok(match v {
            Value::String(s) => {
                let parts = pieces(s)?;
                if let [Piece::Place(p)] = parts.as_slice()
                    && p.id == id
                {
                    return Ok(match by(p)? {
                        Value::String(s) => Value::String(escape(&s)),
                        other => other,
                    });
                }
                let mut out = String::new();
                for part in &parts {
                    match part {
                        Piece::Text(t) => out.push_str(&escape(t)),
                        Piece::Place(p) if p.id == id => match by(p)? {
                            Value::String(s) => out.push_str(&escape(&s)),
                            other => out.push_str(&other.to_string()),
                        },
                        Piece::Place(p) => out.push_str(&p.text()),
                    }
                }
                Value::String(out)
            }
            Value::Array(a) => Value::Array(a.iter().map(|x| put(x, id, by)).collect::<Result<_, _>>()?),
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, v)| Ok((k.clone(), put(v, id, by)?)))
                    .collect::<Result<_, String>>()?,
            ),
            other => other.clone(),
        })
    }
    let mut steps = m.steps.clone();
    for s in &mut steps {
        for v in s.params.values_mut().chain(s.recorded.values_mut()) {
            *v = put(v, &a.id, by)?;
        }
    }
    m.steps = steps;
    Ok(())
}
