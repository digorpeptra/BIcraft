//! What the answer of a visual lacks for want of time, rows or memory, when it is given all the same
//! (`data.cut_short`): `[{what, why}]`, `what` the thing that is missing or in another order and `why` the
//! reason, in English. The renderer and the viewer's page say it under the drawing in the reader's
//! language, an export and `visual.rows` give it to their caller (docs/dev/render.md "What was cut short").
//!
//! Role: format visual warning

use bicraft_report::{FieldRef, Visual};
use serde_json::{Map, Value, json};

use super::filters::{Cond, Item, Operand};
use super::store::Miss;
use super::{Ctx, Fail, Out, State, general};

/// The key of a visual's data that says what it lacks.
pub(crate) const CUT_SHORT: &str = "cut_short";

/// Most characters of a reason.
const MAX_WHY: usize = 400;

/// What an answer lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lacks {
    /// The order asked: the rows are in another.
    Order,
    /// Its total row, or its subtotals.
    Totals,
    /// "Show value as": the values are given, not their share.
    Shares,
    /// Items without data, or the blank one.
    Items,
    /// Points of its sparklines.
    Sparklines,
    /// What its visual calculations read.
    Calculations,
    /// The part of its values that a selection highlights.
    Highlight,
    /// The formatting that measures decide: colours, a title, a background.
    Formatting,
    /// Words of a text box.
    Text,
}

impl Lacks {
    const ALL: [Lacks; 9] = [
        Lacks::Order,
        Lacks::Totals,
        Lacks::Shares,
        Lacks::Items,
        Lacks::Sparklines,
        Lacks::Calculations,
        Lacks::Highlight,
        Lacks::Formatting,
        Lacks::Text,
    ];

    /// Its name in the data (`crates/render/src/lacks.rs` and the page read it).
    fn key(self) -> &'static str {
        match self {
            Lacks::Order => "order",
            Lacks::Totals => "totals",
            Lacks::Shares => "shares",
            Lacks::Items => "items",
            Lacks::Sparklines => "sparklines",
            Lacks::Calculations => "calculations",
            Lacks::Highlight => "highlight",
            Lacks::Formatting => "formatting",
            Lacks::Text => "text",
        }
    }

    /// What a caller is told, before the reason.
    fn told(self) -> &'static str {
        match self {
            Lacks::Order => "the rows are not in the order asked",
            Lacks::Totals => "the totals could not be computed",
            Lacks::Shares => "the values are given, not their share of the total",
            Lacks::Items => "the items with no data are not all listed",
            Lacks::Sparklines => "the sparklines are not whole",
            Lacks::Calculations => "the visual calculations did not read everything",
            Lacks::Highlight => "what the selection highlights is not whole",
            Lacks::Formatting => "the formatting that measures decide is not applied",
            Lacks::Text => "the text is not whole",
        }
    }
}

impl State {
    /// Says that the answer of the visual being evaluated lacks `what`: the first reason is kept.
    pub(super) fn note_lack(&mut self, what: Lacks, why: impl Into<String>) {
        if !self.lacks.iter().any(|(w, _)| *w == what) {
            let mut why = why.into();
            // (what a role hides has no name in an answer, for the author who views as the role either)
            if why.ends_with(crate::snapshot::BY_OLS) {
                why = crate::snapshot::CONCEALED.into();
            }
            self.lacks.push((what, why));
        }
    }
}

impl Ctx<'_> {
    /// A column of `table` that gives the order asked could not be read, or computed in time: the rows are
    /// in another. (Those of a table asked of its source are not in the session: there is nothing to say.)
    pub(super) fn note_unordered(&mut self, table: &str, miss: Miss) {
        let asked = super::model_table(self.model, table);
        if asked.is_some_and(|t| crate::storage_mode::is_direct_query(self.model, t)) {
            return;
        }
        let (Miss::Error(why) | Miss::Unavailable(why)) = miss;
        // (a reader the roles hide it from has a column in its own order: neither its order nor its name is told)
        if super::rls::is_hidden_said_in(&why) {
            return;
        }
        self.st.note_lack(Lacks::Order, why);
    }
}

/// `f`, why visual `v` is refused, with the measures that make it so when it has too many combinations: those that
/// have a value where there is no row, which gives the visual a row for each combination of its columns.
pub(super) fn everywhere(ctx: &mut Ctx<'_>, v: &Visual, filters: &[Item], f: Fail) -> Fail {
    let Fail::Unsupported(why) = &f else { return f };
    if !why.ends_with(general::CANDIDATES_CAP) {
        return f;
    }
    // (a column of each table grouped by empties it)
    let mut columns = Vec::new();
    let mut tables: Vec<&str> = Vec::new();
    let mut measures = Vec::new();
    for b in &v.fields {
        match &b.field {
            FieldRef::Column { table, column } if !tables.contains(&table.as_str()) => {
                tables.push(table);
                columns.push(Item::Cond(Cond::In {
                    exprs: vec![Operand::Col {
                        table: table.clone(),
                        column: column.clone(),
                    }],
                    rows: Vec::new(),
                }));
            }
            m @ FieldRef::Measure { .. } => measures.push(m.clone()),
            _ => {}
        }
    }
    if columns.is_empty() || measures.is_empty() {
        return f;
    }
    // no row of any of the tables grouped by
    let none: Vec<Item> = filters.iter().cloned().chain(columns).collect();
    let mut names: Vec<String> = Vec::new();
    for m in &measures {
        let one = general::values_in(ctx, std::slice::from_ref(m), &none);
        if let (Ok(got), FieldRef::Measure { measure, .. }) = (one, m)
            && got.first().is_some_and(|x| !matches!(x, Out::Blank))
        {
            names.push(format!("[{measure}]"));
        }
    }
    if names.is_empty() {
        return f;
    }
    let (have, them) = match names.len() {
        1 => ("has", "it"),
        _ => ("have", "them"),
    };
    Fail::Unsupported(format!(
        "{} {have} a value where there is no row, so the visual has a row for every combination of its columns: make \
         {them} blank there (AVERAGEX(T, T[x] + 1), not AVERAGE(T[x]) + 1): {why}",
        names.join(", ")
    ))
}

/// Says in `o`, the data of a visual, that it lacks `what`: the first reason is kept.
pub(crate) fn put(o: &mut Map<String, Value>, what: Lacks, why: &str) {
    let list = o.entry(CUT_SHORT).or_insert_with(|| Value::Array(Vec::new()));
    let Some(list) = list.as_array_mut() else { return };
    if list
        .iter()
        .any(|l| l.get("what").and_then(Value::as_str) == Some(what.key()))
    {
        return;
    }
    let why: String = why.chars().take(MAX_WHY).collect();
    list.push(json!({"what": what.key(), "why": why}));
}

/// What data `d` says it lacks, in sentences, but for `except`.
pub(crate) fn told(d: &Value, except: &[Lacks]) -> Vec<String> {
    let list = d.get(CUT_SHORT).and_then(Value::as_array);
    list.into_iter()
        .flatten()
        .filter_map(|l| {
            let key = l.get("what").and_then(Value::as_str)?;
            let what = Lacks::ALL.into_iter().find(|w| w.key() == key)?;
            let why = l.get("why").and_then(Value::as_str).unwrap_or_default();
            (!except.contains(&what)).then(|| format!("{}: {why}", what.told()))
        })
        .collect()
}
