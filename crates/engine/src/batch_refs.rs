//! References from one batch step to an earlier step's result (`{"$ref": "0.visual"}`, G208).
//! Role: resolve parameter command (mcp, cli)
//!
//! A parameter value that is an object whose only key is `$ref`, with a string value
//! `STEP[.PATH]`, stands for a value an earlier step of the same batch answered: `STEP` is the
//! step's index (from 0, as `failed_index` counts) or the `name` the step was given, and `PATH`
//! is a dotted path into its result (object keys, or array indexes). [`check`] refuses a batch
//! whose references name a missing step, a step that runs later, or a malformed reference,
//! before anything runs; [`Session::batch_with_refs`] replaces each reference just before its
//! step runs, and a path the earlier result does not have fails that step (an atomic batch then
//! rolls back as one).

use crate::Session;
use serde_json::{Map, Value};

/// The key of a reference object.
const REF: &str = "$ref";

/// A reference to the result of step `step`, at `path` inside it.
struct Ref<'a> {
    text: &'a str,
    step: usize,
    path: Vec<&'a str>,
}

/// The reference `v` holds, when it is one: an object with the single key `$ref`, a string.
fn as_ref_text(v: &Value) -> Option<&str> {
    let o = v.as_object()?;
    if o.len() != 1 {
        return None;
    }
    o.get(REF)?.as_str()
}

/// Checks the steps' names: unique, not empty, not a number, no dot (a reference could not
/// tell them from an index or a path).
fn check_names(names: &[Option<String>]) -> Result<(), (usize, String)> {
    for (i, n) in names.iter().enumerate() {
        let Some(n) = n else { continue };
        if n.is_empty() || n.contains('.') || n.bytes().all(|b| b.is_ascii_digit()) {
            return Err((
                i,
                format!("step name `{n}` must be non-empty, not a number, and have no dot"),
            ));
        }
        if names.iter().take(i).flatten().any(|m| m == n) {
            return Err((i, format!("step name `{n}` is used by an earlier step")));
        }
    }
    Ok(())
}

/// Parses `text` (`STEP[.PATH]`) used by step `at`: the step must exist and run before `at`.
fn parse<'a>(text: &'a str, at: usize, names: &[Option<String>], count: usize) -> Result<Ref<'a>, String> {
    let mut parts = text.split('.');
    let head = parts.next().unwrap_or("");
    let path: Vec<&str> = parts.collect();
    if path.iter().any(|p| p.is_empty()) {
        return Err(format!("reference `{text}` has an empty path segment"));
    }
    let step = if !head.is_empty() && head.bytes().all(|b| b.is_ascii_digit()) {
        let j = head
            .parse::<usize>()
            .map_err(|_| format!("reference `{text}`: step `{head}` is not a step index"))?;
        if j >= count {
            return Err(format!(
                "reference `{text}`: there is no step {j} (the batch has {count})"
            ));
        }
        j
    } else {
        names
            .iter()
            .position(|n| n.as_deref() == Some(head))
            .ok_or_else(|| format!("reference `{text}`: no step is named `{head}`"))?
    };
    if step >= at {
        return Err(format!(
            "reference `{text}`: step {step} runs after this one; a step can only use the results \
             of the steps before it"
        ));
    }
    Ok(Ref { text, step, path })
}

/// Calls `f` on every reference inside `v` (depth-first, iterative: params may be deep).
fn each_ref<'a>(v: &'a Value, mut f: impl FnMut(&'a str) -> Result<(), String>) -> Result<(), String> {
    let mut stack = vec![v];
    while let Some(v) = stack.pop() {
        if let Some(text) = as_ref_text(v) {
            f(text)?;
            continue;
        }
        match v {
            Value::Object(o) => stack.extend(o.values()),
            Value::Array(a) => stack.extend(a.iter()),
            _ => {}
        }
    }
    Ok(())
}

/// Checks the references of a batch before it runs: `Err((step, message))` names the first step
/// with a reference to a missing or later step, or a bad step name. `names` holds each step's
/// optional name (shorter than `steps` means the rest are unnamed).
pub fn check(steps: &[(String, Value)], names: &[Option<String>]) -> Result<(), (usize, String)> {
    check_names(names)?;
    for (i, (_, params)) in steps.iter().enumerate() {
        each_ref(params, |text| parse(text, i, names, steps.len()).map(|_| ())).map_err(|e| (i, e))?;
    }
    Ok(())
}

/// The value at `r`'s path inside the results so far.
fn lookup(r: &Ref<'_>, results: &[Value], commands: &[String]) -> Result<Value, String> {
    let command = commands.get(r.step).map_or("?", String::as_str);
    let mut v = results
        .get(r.step)
        .ok_or_else(|| format!("reference `{}`: step {} has no result", r.text, r.step))?;
    for (k, seg) in r.path.iter().enumerate() {
        let next = match v {
            Value::Object(o) => o.get(*seg),
            Value::Array(a) => seg.parse::<usize>().ok().and_then(|n| a.get(n)),
            _ => None,
        };
        v = next.ok_or_else(|| {
            let at = r.path.get(..=k).map(|p| p.join(".")).unwrap_or_default();
            format!(
                "reference `{}`: the result of step {} (`{command}`) has no `{at}`",
                r.text, r.step
            )
        })?;
    }
    Ok(v.clone())
}

/// Replaces every reference in `params` (step `at`) by the value it names.
fn resolve(
    params: &mut Value,
    at: usize,
    names: &[Option<String>],
    results: &[Value],
    commands: &[String],
) -> Result<(), String> {
    let mut stack = vec![params];
    while let Some(v) = stack.pop() {
        if let Some(text) = as_ref_text(v) {
            let r = parse(text, at, names, commands.len())?;
            *v = lookup(&r, results, commands)?;
            continue;
        }
        match v {
            Value::Object(o) => stack.extend(o.values_mut()),
            Value::Array(a) => stack.extend(a.iter_mut()),
            _ => {}
        }
    }
    Ok(())
}

impl Session {
    /// Runs a batch whose params may refer to earlier steps' results (module docs): atomic as
    /// [`Session::batch_atomic`], else as [`Session::batch`]. Call [`check`] first to refuse bad
    /// references before anything runs; a reference this finds bad fails its step.
    pub fn batch_with_refs(
        &mut self,
        steps: Vec<(String, Value)>,
        names: &[Option<String>],
        atomic: bool,
    ) -> Result<Vec<Value>, (usize, String, Vec<Value>)> {
        self.batch_by(steps, names, atomic, |s, _, id, params| match atomic {
            true => s.execute_step(id, params),
            false => s.execute(id, params),
        })
    }

    /// [`Session::batch_with_refs`] for a caller that sends the results as compact JSON: the text of their array,
    /// the bytes `serde_json` writes for them. The rows of a query are written without a value per row, unless a
    /// later step refers to its answer.
    pub fn batch_text(
        &mut self,
        steps: Vec<(String, Value)>,
        names: &[Option<String>],
        atomic: bool,
    ) -> Result<String, (usize, String, Vec<Value>)> {
        let mut read = vec![false; steps.len()];
        for (at, (_, params)) in steps.iter().enumerate() {
            // (a reference that is wrong fails its step, below)
            let _ = each_ref(params, |text| {
                if let Some(r) = read.get_mut(parse(text, at, names, steps.len())?.step) {
                    *r = true;
                }
                Ok(())
            });
        }
        let mut apart: Vec<Vec<Vec<u8>>> = vec![Vec::new(); steps.len()];
        let done = self.batch_by(steps, names, atomic, |s, at, id, params| {
            if read.get(at) != Some(&false) {
                return match atomic {
                    true => s.execute_step(id, params),
                    false => s.execute(id, params),
                };
            }
            let (value, rows) = s.execute_apart(id, params, atomic)?;
            if let Some(a) = apart.get_mut(at) {
                *a = rows;
            }
            Ok(value)
        });
        let whole = |values: Vec<Value>| {
            let each = values.into_iter().zip(&apart);
            each.map(|(v, rows)| crate::preview::with_rows(v, rows)).collect()
        };
        let values = done.map_err(|(at, why, values)| (at, why, whole(values)))?;
        let mut out = String::from("[");
        for (at, (value, rows)) in values.iter().zip(&mut apart).enumerate() {
            if at > 0 {
                out.push(',');
            }
            let rows = std::mem::take(rows);
            out.push_str(&crate::preview::text_of(value, &rows).map_err(|e| (at, e, Vec::new()))?);
        }
        out.push(']');
        Ok(out)
    }

    /// Runs a batch, each step (its place, its command, its params once its references are replaced) by `run`.
    fn batch_by(
        &mut self,
        steps: Vec<(String, Value)>,
        names: &[Option<String>],
        atomic: bool,
        mut run: impl FnMut(&mut Session, usize, &str, &Value) -> Result<Value, String>,
    ) -> Result<Vec<Value>, (usize, String, Vec<Value>)> {
        let commands: Vec<String> = steps.iter().map(|(id, _)| id.clone()).collect();
        // each step runs with the results of the steps before it, so its index is their count
        let fix =
            |params: &mut Value, results: &[Value]| resolve(params, results.len(), names, results, &commands);
        if atomic {
            return self.batch_atomic_by(steps, fix, run);
        }
        let _within = self.within_limits(commands.iter().map(String::as_str));
        let mut out = Vec::with_capacity(steps.len());
        for (i, (id, mut params)) in steps.into_iter().enumerate() {
            let ran = match fix(&mut params, &out) {
                Ok(()) if self.is_cancelled() => Err(crate::CANCELLED.to_string()),
                Ok(()) => run(self, i, &id, &params),
                Err(e) => Err(e),
            };
            match ran {
                Ok(v) => out.push(v),
                Err(e) => return Err((i, e, out)),
            }
        }
        Ok(out)
    }
}

/// A step's `name` from its JSON entry: `Ok(None)` when absent or null.
pub fn step_name(entry: &Map<String, Value>) -> Result<Option<String>, String> {
    match entry.get("name") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err("`name` must be a string".into()),
    }
}
