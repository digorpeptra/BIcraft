//! The applied steps of a Power Query (M) query: the variables of its top-level `let`, as Power
//! Query's editor lists them, and text edits of one step that keep the rest of the user's text
//! byte for byte (comments, line breaks, indentation).
//!
//! A query `let A = …, B = …(A…) in B` has the steps `A` and `B`; its result is the `in`
//! expression, usually the last step's name. A query that is not a `let` (one expression) reads as
//! one step named `Source`; the first edit wraps it as `let Source = <text> in Source`.
//!
//! The split works on the lexer's tokens (with their byte ranges), so a step's text is exactly
//! what the user wrote between `=` and the `,` (or `in`) that ends it. Every edit is re-parsed:
//! an edit whose result does not parse is refused. References to a step are the identifier
//! references the parser records ([`super::parser::parse_with_idents`]); a nested function
//! parameter or `let` variable with the same name as a step is rewritten too (rare: Desktop's
//! step names are not parameter names).

use std::ops::Range;

use super::lexer::{Tok, Token, tokenize};
use super::parser::{parse, parse_with_idents};
use super::transform::ident;
use super::with_room;
use crate::Error;
use crate::Limits;

/// The step a query that is not a `let` reads as.
pub const SOURCE: &str = "Source";
/// Most steps one query lists.
pub const MAX_STEPS: usize = 2_000;
/// Longest step name, in characters.
pub const MAX_NAME: usize = 256;

/// One applied step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// The variable's name (a `#"quoted"` name unquoted).
    pub name: String,
    /// The step's M, as written.
    pub expression: String,
    /// The function the step calls first (`Table.SelectRows`), when it starts with a call.
    pub function: Option<String>,
    /// Byte range of the name in the query (`#"…"` included).
    pub name_span: Range<usize>,
    /// Byte range of the expression in the query.
    pub expr_span: Range<usize>,
    /// Where the `,` (or the `in`) after the step starts: a comment written between the
    /// expression and it stays with the step.
    pub end: usize,
    /// The step's description: the `//` lines right above its name (Power Query's step
    /// Properties), each without its `//` and the one space after it, joined by line breaks.
    pub description: Option<String>,
    /// Where the step's text starts: its description's first `//`, else its name. A step moved
    /// takes its description with it.
    pub head: usize,
}

/// The steps of a query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Steps {
    /// Whether the query is a `let` (else it is one expression, one step `Source`).
    pub is_let: bool,
    pub steps: Vec<Step>,
    /// The `in` expression, as written.
    pub result: String,
    pub result_span: Range<usize>,
    /// The step the result names, when the result is one step's name.
    pub result_step: Option<usize>,
}

impl Steps {
    /// The index of step `name` (exact, else ignoring case when only one step matches).
    pub fn find(&self, name: &str) -> Option<usize> {
        if let Some(i) = self.steps.iter().position(|s| s.name == name) {
            return Some(i);
        }
        let mut it = self
            .steps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.name.eq_ignore_ascii_case(name));
        match (it.next(), it.next()) {
            (Some((i, _)), None) => Some(i),
            _ => None,
        }
    }

    fn get(&self, name: &str) -> Result<(usize, &Step), String> {
        let i = self.find(name).ok_or_else(|| {
            format!(
                "the query has no step `{name}` (its steps: {})",
                self.steps
                    .iter()
                    .take(20)
                    .map(|s| s.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
        let s = self.steps.get(i).ok_or("internal: step index out of range")?;
        Ok((i, s))
    }

    /// The last step shown: the one the result names, else the last one.
    pub fn last(&self) -> Option<&Step> {
        self.result_step
            .and_then(|i| self.steps.get(i))
            .or_else(|| self.steps.last())
    }

    /// `base`, else `base1`, `base2`… the first name no step has (ignoring case), as Power Query
    /// names a second "Changed Type" step "Changed Type1".
    pub fn free_name(&self, base: &str) -> String {
        let base = if base.trim().is_empty() {
            "Custom"
        } else {
            base.trim()
        };
        let taken = |n: &str| self.steps.iter().any(|s| s.name.eq_ignore_ascii_case(n));
        if !taken(base) {
            return base.to_string();
        }
        (1..100_000)
            .map(|i| format!("{base}{i}"))
            .find(|n| !taken(n))
            .unwrap_or_else(|| format!("{base}_"))
    }
}

fn syntax(e: Error) -> String {
    e.to_string()
}

fn is_kw(t: &Tok, kw: &str) -> bool {
    matches!(t, Tok::Ident(s) if s == kw)
}

fn tok(toks: &[Token], i: usize) -> Result<&Token, String> {
    toks.get(i)
        .ok_or_else(|| "internal: token index out of range".to_string())
}

/// Whether `src` is M.
fn parses(src: &str, limits: &Limits) -> Result<(), Error> {
    with_room(src, || parse(src, limits).map(drop))
}

/// The identifiers `src` refers to, each with where it is written.
fn identifiers(src: &str, limits: &Limits) -> Result<Vec<(String, Range<usize>)>, Error> {
    with_room(src, || {
        let (_, idents) = parse_with_idents(src, limits)?;
        Ok(idents
            .into_iter()
            .map(|i| (i.name.to_string(), i.start..i.end))
            .collect())
    })
}

/// The steps of query `src`.
pub fn steps(src: &str, limits: &Limits) -> Result<Steps, String> {
    limits.check_bytes(src.len(), "M expression").map_err(syntax)?;
    // the whole text must be M
    parses(src, limits).map_err(syntax)?;
    let toks = tokenize(src, limits).map_err(syntax)?;
    let first = tok(&toks, 0)?;
    if !is_kw(&first.tok, "let") {
        let last_end = toks
            .iter()
            .rev()
            .find(|t| t.tok != Tok::Eof)
            .map_or(first.start, |t| t.end);
        let span = first.start..last_end;
        let text = src.get(span.clone()).unwrap_or_default().to_string();
        return Ok(Steps {
            is_let: false,
            steps: vec![Step {
                name: SOURCE.into(),
                function: leading_call(&toks, 0),
                expression: text.clone(),
                name_span: span.start..span.start,
                end: span.end,
                expr_span: span.clone(),
                description: None,
                head: span.start,
            }],
            result: text,
            result_span: span,
            result_step: Some(0),
        });
    }
    let mut steps = Vec::new();
    let mut i = 1usize;
    loop {
        // a binding: name `=` expression
        let n = tok(&toks, i)?;
        let name = match &n.tok {
            Tok::Ident(s) => s.clone(),
            Tok::Quoted(s) => s.clone(),
            _ => return Err("this `let` does not read as steps (a variable name was expected)".into()),
        };
        let eq = tok(&toks, i + 1)?;
        if eq.tok != Tok::Punct("=") {
            return Err(format!("step `{name}`: `=` was expected after its name"));
        }
        let start = i + 2;
        let (end, stop) = binding_end(&toks, start)?;
        let first_tok = tok(&toks, start)?;
        let last_tok = tok(&toks, end.checked_sub(1).ok_or("internal: empty step")?)?;
        if end <= start {
            return Err(format!("step `{name}` has no expression"));
        }
        let expr_span = first_tok.start..last_tok.end;
        // the comments between the `let` (or the `,` before) and the name
        let gap_start = tok(&toks, i.checked_sub(1).ok_or("internal: token index")?)?.end;
        let (description, head) = description_above(src, gap_start, n.start);
        steps.push(Step {
            name,
            expression: src.get(expr_span.clone()).unwrap_or_default().to_string(),
            function: leading_call(&toks, start),
            name_span: n.start..n.end,
            expr_span,
            end: tok(&toks, end)?.start,
            description,
            head,
        });
        if steps.len() > MAX_STEPS {
            return Err(format!("the query has more than {MAX_STEPS} steps"));
        }
        if stop {
            // `in`: the result runs to the end
            let r0 = tok(&toks, end + 1)?;
            let last_end = toks
                .iter()
                .rev()
                .find(|t| t.tok != Tok::Eof)
                .map_or(r0.start, |t| t.end);
            if r0.tok == Tok::Eof {
                return Err("the query's `in` has no result".into());
            }
            let result_span = r0.start..last_end;
            let result_step = match (&r0.tok, toks.get(end + 2).map(|t| &t.tok)) {
                (Tok::Ident(x) | Tok::Quoted(x), Some(Tok::Eof)) => {
                    steps.iter().rposition(|st| &st.name == x)
                }
                _ => None,
            };
            return Ok(Steps {
                is_let: true,
                steps,
                result: src.get(result_span.clone()).unwrap_or_default().to_string(),
                result_span,
                result_step,
            });
        }
        i = end + 1;
    }
}

/// The description written above a step whose name starts at `name` (the `//` lines between
/// `gap_start`, the end of the `let` or `,` before it, and the name, with nothing but white
/// space between them and the name's line) and where it starts (`name` without one).
fn description_above(src: &str, gap_start: usize, name: usize) -> (Option<String>, usize) {
    let Some(gap) = src.get(gap_start..name) else {
        return (None, name);
    };
    // the name starts its line
    let Some(line_start) = gap.rfind('\n') else {
        return (None, name);
    };
    if !gap.get(line_start..).unwrap_or_default().trim().is_empty() {
        return (None, name);
    }
    let mut lines: Vec<String> = Vec::new();
    let mut head = name;
    let mut end = line_start;
    // a line from the gap's start shares its line with the `let` or the `,`: not a
    // description (a comment after the step before)
    while let Some(start) = gap.get(..end).and_then(|h| h.rfind('\n')).map(|k| k + 1) {
        let line = gap.get(start..end).unwrap_or_default();
        let text = line.trim_start();
        let Some(rest) = text.strip_prefix("//") else {
            break;
        };
        let rest = rest.strip_suffix('\r').unwrap_or(rest);
        lines.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
        head = gap_start + start + (line.len() - text.len());
        end = start.saturating_sub(1);
    }
    if lines.is_empty() {
        return (None, name);
    }
    lines.reverse();
    (Some(lines.join("\n")), head)
}

/// The index of the token that ends the binding starting at `start` (a `,` or the `in` of the
/// top-level `let`), and whether it is the `in`.
fn binding_end(toks: &[Token], start: usize) -> Result<(usize, bool), String> {
    let mut brackets = 0usize;
    let mut lets = 0usize;
    for (i, t) in toks.iter().enumerate().skip(start) {
        match &t.tok {
            Tok::Punct("(" | "[" | "{") => brackets = brackets.saturating_add(1),
            Tok::Punct(")" | "]" | "}") => brackets = brackets.saturating_sub(1),
            Tok::Ident(s) if s == "let" => lets = lets.saturating_add(1),
            Tok::Ident(s) if s == "in" => {
                if lets > 0 {
                    lets -= 1;
                } else if brackets == 0 {
                    return Ok((i, true));
                }
            }
            Tok::Punct(",") if brackets == 0 && lets == 0 => return Ok((i, false)),
            Tok::Eof => return Err("the query's `let` has no `in`".into()),
            _ => {}
        }
    }
    Err("the query's `let` has no `in`".into())
}

/// `Table.SelectRows` for a step that starts `Table.SelectRows(`.
fn leading_call(toks: &[Token], start: usize) -> Option<String> {
    match (
        toks.get(start).map(|t| &t.tok),
        toks.get(start + 1).map(|t| &t.tok),
    ) {
        (Some(Tok::Ident(f)), Some(Tok::Punct("("))) if f.contains('.') => Some(f.clone()),
        _ => None,
    }
}

/// The line break the query uses (`\r\n` when it has one).
fn newline(src: &str) -> &'static str {
    if src.contains("\r\n") { "\r\n" } else { "\n" }
}

/// The spaces and tabs before byte `at` on its line.
fn indent_before(src: &str, at: usize) -> String {
    let head = src.get(..at).unwrap_or_default();
    let line = head.rsplit('\n').next().unwrap_or_default();
    line.chars().take_while(|c| *c == ' ' || *c == '\t').collect()
}

/// Checks a step name.
pub fn check_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("a step name cannot be empty".into());
    }
    if name.chars().count() > MAX_NAME {
        return Err(format!("a step name has at most {MAX_NAME} characters"));
    }
    if name.chars().any(char::is_control) {
        return Err("a step name cannot hold control characters".into());
    }
    Ok(())
}

/// Text edits applied from the end (they must not overlap).
fn splice(src: &str, mut edits: Vec<(Range<usize>, String)>) -> Result<String, String> {
    edits.sort_by_key(|e| std::cmp::Reverse(e.0.start));
    let mut out = src.to_string();
    let mut floor = usize::MAX;
    for (r, text) in edits {
        if r.end > floor || r.start > r.end || r.end > out.len() {
            return Err("internal: overlapping edits".into());
        }
        if !out.is_char_boundary(r.start) || !out.is_char_boundary(r.end) {
            return Err("internal: edit inside a character".into());
        }
        out.replace_range(r.clone(), &text);
        floor = r.start;
    }
    Ok(out)
}

/// The references to step `name` inside `within` (byte range of the query).
fn references(
    src: &str,
    name: &str,
    within: &Range<usize>,
    limits: &Limits,
) -> Result<Vec<Range<usize>>, String> {
    let idents = identifiers(src, limits).map_err(syntax)?;
    Ok(idents
        .into_iter()
        .filter(|(n, at)| n == name && at.start >= within.start && at.end <= within.end)
        .map(|(_, at)| at)
        .collect())
}

/// The query as a `let` (a one-expression query becomes `let Source = <text> in Source`).
pub fn as_let(src: &str, limits: &Limits) -> Result<String, String> {
    let s = steps(src, limits)?;
    if s.is_let {
        return Ok(src.to_string());
    }
    let nl = newline(src);
    let text = s.steps.first().map_or("", |x| x.expression.as_str());
    Ok(format!("let{nl}    {SOURCE} = {text}{nl}in{nl}    {SOURCE}"))
}

/// Where step `st`'s text ends: its expression and the comments after it, before the `,` or
/// `in` (and the white space before that).
fn tail(src: &str, st: &Step) -> usize {
    src.get(..st.end)
        .map_or(st.expr_span.end, |h| h.trim_end().len())
        .max(st.expr_span.end)
}

fn checked(out: String, limits: &Limits) -> Result<String, String> {
    parses(&out, limits).map_err(|e| format!("the edited query does not parse: {e}"))?;
    Ok(out)
}

/// The query evaluated at step `name`: the steps up to it, and `in <name>`.
pub fn at_step(src: &str, name: &str, limits: &Limits) -> Result<String, String> {
    let s = steps(src, limits)?;
    let (_, st) = s.get(name)?;
    if !s.is_let {
        return Ok(src.to_string());
    }
    let nl = newline(src);
    let head = src.get(..tail(src, st)).ok_or("internal: step span")?;
    checked(format!("{head}{nl}in{nl}    {}", ident(&st.name)), limits)
}

/// Inserts step `name = expression` after step `after` (default: the last step shown). The new
/// step takes the place of `after` where the next step (or the result) used it, so it applies
/// to what follows. `expression` should read `after` (the transforms of [`super::transform`] do).
pub fn insert_step(
    src: &str,
    after: Option<&str>,
    name: &str,
    expression: &str,
    limits: &Limits,
) -> Result<String, String> {
    check_name(name)?;
    if expression.trim().is_empty() {
        return Err("the new step has no expression".into());
    }
    let src = as_let(src, limits)?;
    let s = steps(&src, limits)?;
    let (i, prev) = match after {
        Some(a) => s.get(a)?,
        None => {
            let i = match s.result_step {
                Some(i) => i,
                None => s.steps.len().checked_sub(1).ok_or("the query has no steps")?,
            };
            (i, s.steps.get(i).ok_or("internal: step index out of range")?)
        }
    };
    if s.steps.iter().any(|x| x.name == name) {
        return Err(format!("the query already has a step `{name}`"));
    }
    let nl = newline(&src);
    let indent = indent_before(&src, prev.name_span.start);
    let new_ref = ident(name);
    let at = tail(&src, prev);
    let mut edits = vec![(at..at, format!(",{nl}{indent}{new_ref} = {}", expression.trim()))];
    // what used `after` next now uses the new step
    let next_span = match s.steps.get(i + 1) {
        Some(n) => Some(n.expr_span.clone()),
        None if s.result_step == Some(i) || s.result_step.is_none() => Some(s.result_span.clone()),
        None => None,
    };
    if let Some(span) = next_span {
        for r in references(&src, &prev.name, &span, limits)? {
            edits.push((r, new_ref.clone()));
        }
    }
    checked(splice(&src, edits)?, limits)
}

/// Removes step `name`. What used it reads the step before it instead (the first step cannot be
/// removed while another step uses it); the result names the step before when it named this one.
pub fn remove_step(src: &str, name: &str, limits: &Limits) -> Result<String, String> {
    let s = steps(src, limits)?;
    if !s.is_let || s.steps.len() < 2 {
        return Err("a query keeps at least one step".into());
    }
    let (i, st) = s.get(name)?;
    let after = st.expr_span.end..src.len();
    let users = references(src, &st.name, &after, limits)?;
    let mut edits = Vec::new();
    match i.checked_sub(1).and_then(|p| s.steps.get(p)) {
        Some(prev) => {
            let r = ident(&prev.name);
            for u in users {
                edits.push((u, r.clone()));
            }
            // `, name = expression` goes, from the end of the step before
            edits.push((tail(src, prev)..tail(src, st), String::new()));
        }
        None => {
            if !users.is_empty() {
                return Err(format!(
                    "step `{}` is the first step and the next steps use it: edit them first",
                    st.name
                ));
            }
            let next = s.steps.get(1).ok_or("internal: step index out of range")?;
            edits.push((st.head..next.head, String::new()));
        }
    }
    checked(splice(src, edits)?, limits)
}

/// Removes step `name` and every step after it (Delete until end): the step before becomes the
/// query's result. Refused for the first step (a query keeps one step) and when a step kept
/// reads a step removed.
pub fn remove_until_end(src: &str, name: &str, limits: &Limits) -> Result<String, String> {
    let s = steps(src, limits)?;
    let (i, _) = s.get(name)?;
    let prev = match i.checked_sub(1).and_then(|p| s.steps.get(p)) {
        Some(p) if s.is_let => p,
        _ => return Err("a query keeps at least one step".into()),
    };
    let last = s.steps.last().ok_or("the query has no steps")?;
    let reads = reads(src, &s, limits)?;
    for (k, kept) in s.steps.iter().enumerate().take(i) {
        let gone = reads.get(k).and_then(|r| r.iter().find(|j| **j >= i));
        if let Some(st) = gone.and_then(|j| s.steps.get(*j)) {
            return Err(format!(
                "step `{}` reads `{}`, which would be deleted",
                kept.name, st.name
            ));
        }
    }
    let edits = vec![
        (tail(src, prev)..tail(src, last), String::new()),
        (s.result_span.clone(), ident(&prev.name)),
    ];
    checked(splice(src, edits)?, limits)
}

/// Extract previous: the steps before step `name` become a query of their own, and this query
/// starts from a reference to query `query`. Returns (the new query's M: the steps before, `in`
/// the step just before `name`; this query's M: a first step `Source = query`, then `name` and
/// the steps after it). The new first step keeps the extracted step's name when a step kept is
/// already named `Source`. Refused for the first step, and when a step kept (or the result)
/// reads an extracted step other than the one just before `name`.
pub fn extract_previous(
    src: &str,
    name: &str,
    query: &str,
    limits: &Limits,
) -> Result<(String, String), String> {
    let s = steps(src, limits)?;
    let (i, st) = s.get(name)?;
    let prev = match i.checked_sub(1).and_then(|p| s.steps.get(p)) {
        Some(p) if s.is_let => p,
        _ => {
            return Err(format!(
                "step `{}` is the first step: no step comes before it",
                st.name
            ));
        }
    };
    let first = s.steps.first().ok_or("the query has no steps")?;
    let kept = st.name_span.start..src.len();
    for gone in s.steps.iter().take(i.saturating_sub(1)) {
        if !references(src, &gone.name, &kept, limits)?.is_empty() {
            return Err(format!(
                "step `{}` or a step after it reads `{}`, which would go to the new query",
                st.name, gone.name
            ));
        }
    }
    let extracted = at_step(src, &prev.name, limits)?;
    let source_taken = s
        .steps
        .iter()
        .skip(i)
        .any(|x| x.name.eq_ignore_ascii_case(SOURCE));
    let new_name = if source_taken { prev.name.as_str() } else { SOURCE };
    let new_ref = ident(new_name);
    let mut edits = vec![(
        first.name_span.start..tail(src, prev),
        format!("{new_ref} = {}", ident(query)),
    )];
    if new_name != prev.name {
        for u in references(src, &prev.name, &kept, limits)? {
            edits.push((u, new_ref.clone()));
        }
    }
    Ok((extracted, checked(splice(src, edits)?, limits)?))
}

/// The steps each step's expression names, as indexes into `s.steps` (a nested variable named
/// as a step counts, as in [`references`]).
fn reads(src: &str, s: &Steps, limits: &Limits) -> Result<Vec<Vec<usize>>, String> {
    let mut out = vec![Vec::new(); s.steps.len()];
    if !s.is_let {
        return Ok(out);
    }
    let by_name: std::collections::HashMap<&str, usize> = s
        .steps
        .iter()
        .enumerate()
        .map(|(i, st)| (st.name.as_str(), i))
        .collect();
    for (name, r) in identifiers(src, limits).map_err(syntax)? {
        // the steps' spans are in order: the first one ending at or after the reference
        let k = s.steps.partition_point(|st| st.expr_span.end < r.end);
        let inside = s.steps.get(k).is_some_and(|st| st.expr_span.start <= r.start);
        let Some(&j) = by_name.get(name.as_str()) else {
            continue;
        };
        if let Some(v) = out.get_mut(k).filter(|_| inside)
            && !v.contains(&j)
        {
            v.push(j);
        }
    }
    Ok(out)
}

/// Why step `i + 1` cannot move above step `i` (`None`: it can). A step that reads the step
/// above it takes that step's input: it moves only when that step reads the step before it.
fn swap_refusal(s: &Steps, reads: &[Vec<usize>], i: usize) -> Option<String> {
    let (x, y) = match (s.steps.get(i), s.steps.get(i.saturating_add(1))) {
        (Some(x), Some(y)) if s.is_let => (x, y),
        _ => return Some("there is no step to swap it with".into()),
    };
    let chained = reads.get(i + 1).is_some_and(|r| r.contains(&i));
    if !chained {
        return None;
    }
    let input = i
        .checked_sub(1)
        .filter(|p| reads.get(i).is_some_and(|r| r.contains(p)));
    match input {
        Some(_) => None,
        None => Some(format!(
            "step `{}` reads `{}`, which reads no step before it: `{}` cannot go before it",
            y.name, x.name, y.name
        )),
    }
}

/// Whether each step can move up and down one place ([`move_step`] refuses the others).
pub fn movable(src: &str, limits: &Limits) -> Result<Vec<(bool, bool)>, String> {
    let s = steps(src, limits)?;
    let reads = reads(src, &s, limits)?;
    let n = s.steps.len();
    Ok((0..n)
        .map(|k| {
            let up = k > 0 && swap_refusal(&s, &reads, k - 1).is_none();
            let down = k + 1 < n && swap_refusal(&s, &reads, k).is_none();
            (up, down)
        })
        .collect())
}

/// Swaps steps `i` and `i + 1`. When the lower step reads the upper one, the chain follows, as
/// the editor's Move up and Move down do: the lower step reads what the upper one read, the
/// upper one reads the lower one, and what read the lower step next reads the upper one.
fn swap(src: &str, i: usize, limits: &Limits) -> Result<String, String> {
    let s = steps(src, limits)?;
    let reads = reads(src, &s, limits)?;
    if let Some(why) = swap_refusal(&s, &reads, i) {
        return Err(why);
    }
    let (Some(x), Some(y)) = (s.steps.get(i), s.steps.get(i + 1)) else {
        return Err("internal: step index out of range".into());
    };
    // a step goes with its description
    let x_seg = x.head..tail(src, x);
    let y_seg = y.head..tail(src, y);
    let mut x_edits = Vec::new();
    let mut y_edits = Vec::new();
    let mut edits = Vec::new();
    let shift = |r: Range<usize>, by: usize| r.start.saturating_sub(by)..r.end.saturating_sub(by);
    let chained = reads.get(i + 1).is_some_and(|r| r.contains(&i));
    if let Some(p) = i.checked_sub(1).and_then(|p| s.steps.get(p)).filter(|_| chained) {
        for u in references(src, &x.name, &y.expr_span, limits)? {
            y_edits.push((shift(u, y_seg.start), ident(&p.name)));
        }
        for u in references(src, &p.name, &x.expr_span, limits)? {
            x_edits.push((shift(u, x_seg.start), ident(&y.name)));
        }
        let next = match s.steps.get(i + 2) {
            Some(n) => Some(n.expr_span.clone()),
            None if s.result_step == Some(i + 1) || s.result_step.is_none() => Some(s.result_span.clone()),
            None => None,
        };
        if let Some(span) = next {
            for u in references(src, &y.name, &span, limits)? {
                edits.push((u, ident(&x.name)));
            }
        }
    }
    let x_text = splice(src.get(x_seg.clone()).ok_or("internal: step span")?, x_edits)?;
    let y_text = splice(src.get(y_seg.clone()).ok_or("internal: step span")?, y_edits)?;
    edits.push((x_seg, y_text));
    edits.push((y_seg, x_text));
    checked(splice(src, edits)?, limits)
}

/// Moves step `name` to place `to` (0 is the first), one place at a time ([`swap`]); refused,
/// naming the step, when a step would go before the step it reads.
pub fn move_step(src: &str, name: &str, to: usize, limits: &Limits) -> Result<String, String> {
    let s = steps(src, limits)?;
    let (mut at, _) = s.get(name)?;
    if to >= s.steps.len() {
        return Err(format!(
            "`to` is past the last step (the query has {} steps)",
            s.steps.len()
        ));
    }
    let mut out = src.to_string();
    while at != to {
        if to < at {
            at -= 1;
            out = swap(&out, at, limits)?;
        } else {
            out = swap(&out, at, limits)?;
            at += 1;
        }
    }
    Ok(out)
}

/// Renames step `name` to `new_name`, and the references to it.
pub fn rename_step(src: &str, name: &str, new_name: &str, limits: &Limits) -> Result<String, String> {
    check_name(new_name)?;
    let src = as_let(src, limits)?;
    let s = steps(&src, limits)?;
    let (_, st) = s.get(name)?;
    if st.name == new_name {
        return Ok(src);
    }
    if s.steps.iter().any(|x| x.name == new_name) {
        return Err(format!("the query already has a step `{new_name}`"));
    }
    let new_ref = ident(new_name);
    let after = st.expr_span.end..src.len();
    let mut edits = vec![(st.name_span.clone(), new_ref.clone())];
    for u in references(&src, &st.name, &after, limits)? {
        edits.push((u, new_ref.clone()));
    }
    checked(splice(&src, edits)?, limits)
}

/// Longest step description, in characters.
pub const MAX_DESCRIPTION: usize = 10_000;

/// Sets step `name`'s description (Power Query's step Properties): `//` lines right above its
/// name, indented as the name, one per line of `description`; `None` or a blank text removes
/// it. The rest of the text is kept.
pub fn set_description(
    src: &str,
    name: &str,
    description: Option<&str>,
    limits: &Limits,
) -> Result<String, String> {
    let text = description.map(str::trim).filter(|d| !d.is_empty());
    if let Some(d) = text {
        if d.chars().count() > MAX_DESCRIPTION {
            return Err(format!(
                "a step description has at most {MAX_DESCRIPTION} characters"
            ));
        }
        if d.chars()
            .any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t')
        {
            return Err("a step description cannot hold control characters".into());
        }
    }
    let src = as_let(src, limits)?;
    let s = steps(&src, limits)?;
    let (_, st) = s.get(name)?;
    if st.description.as_deref().map(str::trim) == text {
        return Ok(src);
    }
    let nl = newline(&src);
    let indent = indent_before(&src, st.name_span.start);
    let lines: String = text
        .into_iter()
        .flat_map(str::lines)
        .map(|l| {
            let l = l.trim_end();
            if l.is_empty() {
                format!("//{nl}{indent}")
            } else {
                format!("// {l}{nl}{indent}")
            }
        })
        .collect();
    checked(splice(&src, vec![(st.head..st.name_span.start, lines)])?, limits)
}

/// Replaces step `name`'s expression (a leading `=`, as the formula bar shows it, is dropped).
pub fn set_step(src: &str, name: &str, expression: &str, limits: &Limits) -> Result<String, String> {
    let text = expression.trim();
    let text = text.strip_prefix('=').map_or(text, str::trim_start);
    if text.is_empty() {
        return Err("the step's expression cannot be empty".into());
    }
    let s = steps(src, limits)?;
    let (_, st) = s.get(name)?;
    if st.expression == text {
        return Ok(src.to_string());
    }
    checked(
        splice(src, vec![(st.expr_span.clone(), text.to_string())])?,
        limits,
    )
}
