//! The visuals whose values change within the day because they read `NOW()` or `UTCNOW()`: a value kept
//! (`clock_key`) is then a minute's, where any other is the day's. Only the visuals that lead to such a
//! measure are evaluated again.
//!
//! Role: find measure date

use std::sync::{Arc, Mutex, PoisonError};

use bicraft_model::{Measure, SemanticModel};
use bicraft_report::{FieldBinding, FieldRef, Visual};
use serde_json::Value;

use super::PreviewLimits;
use crate::Session;

/// Which visuals of a model call some functions: by default those that read the time of day.
#[derive(Debug, Default)]
pub(crate) struct Moments {
    functions: &'static [&'static str],
    /// What every visual may read does: a role's filter, a function, a calculation item, a field parameter.
    every: bool,
    /// The measures that do, by themselves or through another, as their names are written in JSON, in
    /// lower case.
    measures: Vec<String>,
}

/// Nested deeper, a visual is taken to read the time.
const MAX_DEPTH: usize = 128;

/// The functions that read the time of day.
const THE_MOMENT: &[&str] = &["NOW", "UTCNOW"];

/// The function that reads the reader's language.
const THE_LANGUAGE: &[&str] = &["USERCULTURE"];

/// Whether some value of the session's model or report may differ from one reader's language to another's:
/// when none does, what was evaluated for one reader answers the others.
pub(super) fn by_language(s: &Session) -> bool {
    let mut kept = s
        .preview
        .by_language
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some((_, found)) = kept.filter(|(r, _)| *r == s.revision) {
        return found;
    }
    let own = crate::report_measures::beside(s);
    let calling = own
        .as_ref()
        .or(s.model.as_ref())
        .map(|m| Moments::of_model(m, THE_LANGUAGE, true))
        .unwrap_or_default();
    let found = calling.every
        || !calling.measures.is_empty()
        || s.report.as_ref().is_some_and(|r| {
            let own = serde_json::to_string(&r.extra).map_or(true, |text| calls(&text, THE_LANGUAGE));
            own || r.pages.iter().flat_map(|p| &p.visuals).any(|v| {
                Moments {
                    functions: THE_LANGUAGE,
                    ..Moments::default()
                }
                .reads(v)
            })
        });
    *kept = Some((s.revision, found));
    found
}

/// Whether DAX `text` calls one of `functions`. A name in a comment or a text counts: the values are then
/// evaluated more often than they need.
fn calls(text: &str, functions: &[&str]) -> bool {
    let word = |c: &u8| c.is_ascii_alphanumeric() || *c == b'_' || !c.is_ascii();
    let mut rest = text.as_bytes();
    while let Some(at) = rest.iter().position(word) {
        let from = rest.get(at..).unwrap_or_default();
        let len = from.iter().position(|c| !word(c)).unwrap_or(from.len());
        let (name, after) = from.split_at_checked(len).unwrap_or((from, &[]));
        if functions.iter().any(|f| name.eq_ignore_ascii_case(f.as_bytes()))
            && after.iter().find(|c| !c.is_ascii_whitespace()) == Some(&b'(')
        {
            return true;
        }
        rest = after;
    }
    false
}

/// Whether DAX `text` names one of `measures` (lower case) between brackets.
fn names_one(text: &str, measures: &[String]) -> bool {
    text.split('[').skip(1).any(|rest| {
        let name = rest.split(']').next().unwrap_or_default().to_lowercase();
        measures.contains(&name)
    })
}

/// What `m` evaluates: its expression, its dynamic format and its KPI's.
fn texts(m: &Measure) -> impl Iterator<Item = String> + '_ {
    let extra = ["formatStringDefinition", "kpi"]
        .into_iter()
        .filter_map(|k| m.extra.get(k).map(Value::to_string));
    std::iter::once(m.expression.clone()).chain(extra)
}

impl Moments {
    /// Those of the session's model.
    pub(crate) fn of(s: &Session) -> Arc<Moments> {
        let mut kept = s.preview.moments.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, m)) = kept.as_ref().filter(|(r, _)| *r == s.revision) {
            return m.clone();
        }
        let own = crate::report_measures::beside(s);
        let m = Arc::new(
            own.as_ref()
                .or(s.model.as_ref())
                .map(|m| Moments::of_model(m, THE_MOMENT, true))
                .unwrap_or_default(),
        );
        *kept = Some((s.revision, m.clone()));
        m
    }

    /// The visuals of `model` that call one of `functions`; `roles`: the roles' filters count for every visual.
    pub(super) fn of_model(
        model: &SemanticModel,
        functions: &'static [&'static str],
        roles: bool,
    ) -> Moments {
        let mut left: Vec<&Measure> = Vec::new();
        let mut found: Vec<String> = Vec::new();
        for m in model.tables.iter().flat_map(|t| &t.measures) {
            match texts(m).any(|t| calls(&t, functions)) {
                true => found.push(m.name.to_lowercase()),
                false => left.push(m),
            }
        }
        // those that name one found, until there is no other
        while !found.is_empty() {
            let (more, rest): (Vec<_>, Vec<_>) = left
                .into_iter()
                .partition(|m| texts(m).any(|t| names_one(&t, &found)));
            left = rest;
            if more.is_empty() {
                break;
            }
            found.extend(more.iter().map(|m| m.name.to_lowercase()));
        }
        let shared = |text: &str| calls(text, functions) || names_one(text, &found);
        let defined = model.extra.get("functions").map(Value::to_string);
        let groups = model
            .tables
            .iter()
            .filter_map(|t| t.extra.get("calculationGroup"));
        let filters = roles.then(|| serde_json::to_string(&model.roles).unwrap_or_default());
        let parameters = model
            .tables
            .iter()
            .flat_map(|t| &t.partitions)
            .filter(|p| p.source_type.eq_ignore_ascii_case("calculated"))
            .filter_map(|p| p.expression.as_deref())
            .any(|e| names_one(e, &found));
        let every = defined.is_some_and(|f| shared(&f))
            || groups.map(Value::to_string).any(|g| shared(&g))
            || filters.is_some_and(|f| shared(&f))
            || parameters;
        let as_json = |n: &String| {
            let text = Value::String(n.clone()).to_string();
            text.trim_matches('"').to_string()
        };
        Moments {
            functions,
            every,
            measures: found.iter().map(as_json).collect(),
        }
    }

    /// Whether some value of the report may change within the day; `visuals`: the report's.
    pub(crate) fn any<'a>(&self, mut visuals: impl Iterator<Item = &'a Visual>) -> bool {
        self.every || visuals.any(|v| self.reads(v))
    }

    /// Whether visual `v` reads the time of day: a measure it shows, sorts, filters or formats by, or a
    /// calculation of its own.
    pub(super) fn reads(&self, v: &Visual) -> bool {
        if self.every {
            return true;
        }
        let field = |b: &FieldBinding| match &b.field {
            FieldRef::Measure { measure, .. } => self.in_text(measure),
            FieldRef::Other { raw } => self.in_value(raw, 0),
            _ => false,
        };
        // (read where they are: a snapshot asks this of every visual of the report)
        v.fields.iter().any(field)
            || v.visual_extra
                .iter()
                .any(|(k, x)| self.in_text(k) || self.in_value(x, 0))
            || v.filter_config.as_ref().is_some_and(|f| self.in_value(f, 0))
    }

    /// Whether a text of `v` calls the functions or names a measure that does.
    fn in_value(&self, v: &Value, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return true;
        }
        let depth = depth.saturating_add(1);
        match v {
            Value::String(t) => self.in_text(t),
            Value::Array(l) => l.iter().any(|x| self.in_value(x, depth)),
            Value::Object(o) => o.iter().any(|(k, x)| self.in_text(k) || self.in_value(x, depth)),
            _ => false,
        }
    }

    fn in_text(&self, text: &str) -> bool {
        if self.measures.is_empty() {
            return calls(text, self.functions);
        }
        let lower = text.to_lowercase();
        // (the names are kept as JSON writes them)
        match lower.contains(|c: char| matches!(c, '"' | '\\') || c.is_control()) {
            true => self.named_in(&Value::String(lower).to_string()),
            false => self.named_in(&lower),
        }
    }

    /// Whether `text`, in lower case, calls the functions or names a measure that does.
    pub(super) fn named_in(&self, text: &str) -> bool {
        calls(text, self.functions) || self.measures.iter().any(|m| text.contains(m.as_str()))
    }

    /// The clock visual `v`'s kept values go by: `clock` ([`super::clock_key`]), and the minute when it
    /// reads one. A caller's own time is in `clock` whole.
    pub(super) fn clock(&self, s: &Session, v: &Visual, clock: u64, limits: &PreviewLimits) -> u64 {
        match s.as_of_now().is_none() && self.reads(v) {
            true => super::hash_of(&[&clock.to_le_bytes(), &minute(limits.now).to_le_bytes()]),
            false => clock,
        }
    }

    /// The same for what every visual reads: the rows the roles keep.
    pub(super) fn shared_clock(&self, s: &Session, clock: u64, limits: &PreviewLimits) -> u64 {
        match s.as_of_now().is_none() && self.every {
            true => super::hash_of(&[&clock.to_le_bytes(), &minute(limits.now).to_le_bytes()]),
            false => clock,
        }
    }
}

/// The minute of `now`, days since 1899-12-30.
pub(crate) fn minute(now: f64) -> i64 {
    // `as` saturates
    (now * 1440.0) as i64
}

/// The time an evaluation is asked at.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct At {
    /// Days since 1899-12-30, local time.
    pub(super) now: f64,
    /// Local time minus UTC, in days.
    pub(super) utc_offset: f64,
    /// The caller gave it (`as_of`): it is exact, where a clock's is of the minute.
    pub(super) set: bool,
}

impl At {
    /// The session's.
    pub(super) fn of(s: &Session) -> At {
        At {
            now: super::filters::clock(s),
            utc_offset: super::filters::utc_offset(s),
            set: s.as_of_now().is_some(),
        }
    }

    /// Whether what read the day, or the time of day (`moment`), at `other` reads the same now.
    pub(super) fn same(&self, other: &At, moment: bool) -> bool {
        let days = |a: &At| (a.now.floor(), (a.now - a.utc_offset).floor());
        let time = || match self.set || other.set {
            true => self.now == other.now,
            false => minute(self.now) == minute(other.now),
        };
        days(self) == days(other) && (!moment || self.utc_offset == other.utc_offset && time())
    }
}

/// What the columns and the tables computed in the session (`Ctx::computed`, `Ctx::computed_table`) read of the clock.
#[derive(Debug, Clone, Copy, Default)]
enum Read {
    #[default]
    Nothing,
    Day(At),
    Moment(At),
    /// Two evaluations that ran at once read two different times.
    Several,
}

/// The clock that what a state holds was computed at, shared with the states made from it: when it is another one, what
/// was computed goes, and what was made of it (`State::follow_clock`).
#[derive(Debug, Default)]
pub(super) struct ReadClock(Mutex<Read>);

impl ReadClock {
    fn get(&self) -> Read {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Something computed here reads the day at `at`, or the time of day (`moment`).
    pub(super) fn note(&self, at: At, moment: bool) {
        let mut read = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (was, then) = match *read {
            Read::Nothing => (at, false),
            Read::Day(was) => (was, false),
            Read::Moment(was) => (was, true),
            Read::Several => return,
        };
        *read = match (at.same(&was, moment || then), moment || then) {
            (false, _) => Read::Several,
            (true, true) => Read::Moment(was),
            (true, false) => Read::Day(was),
        };
    }

    /// Whether what was computed is what it would be at `at`.
    pub(super) fn holds(&self, at: &At) -> bool {
        match self.get() {
            Read::Nothing => true,
            Read::Day(was) => at.same(&was, false),
            Read::Moment(was) => at.same(&was, true),
            Read::Several => false,
        }
    }

    /// Whether something computed here may change within the day.
    pub(super) fn of_a_moment(&self) -> bool {
        matches!(self.get(), Read::Moment(_) | Read::Several)
    }
}
