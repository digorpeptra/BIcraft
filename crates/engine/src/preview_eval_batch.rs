//! A question evaluated by blocks, whatever its form (`docs/dev/engine.md`): on unless
//! `BICRAFT_BATCH` is `0`. The query is translated whole into a few operators (`plan`), each run once for all the
//! rows and cells that ask (`run`). It answers every question, or gives the question's error: none goes back to the evaluator.
//!
//! Role: evaluate dax-expression query (fast-path)

use bicraft_scan::pool::{self, Looking as _, Once as _};
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::{Define, Expr, OrderKey, Query};
use bicraft_model::DataType;
use bicraft_vertipaq::CellValue;
use bicraft_vertipaq::system::TextStorage;

use super::super::store::{Codes, ColData, Values};
use super::topn::Lazy;
use super::tuples::{Held, Tuples};
use super::{Bind, Engine, Env, Fail, Tab, V, convert_locale};

#[path = "preview_eval_batch_blocks.rs"]
mod blocks;
#[path = "preview_eval_batch_callers.rs"]
pub(super) mod callers;
#[path = "preview_eval_batch_cols.rs"]
mod cols;
#[path = "preview_eval_batch_fn.rs"]
mod func;
#[path = "preview_eval_batch_numbers.rs"]
mod numbers;
#[path = "preview_eval_batch_plan.rs"]
mod plan;
#[path = "preview_eval_batch_run.rs"]
mod run;
#[path = "preview_eval_batch_text.rs"]
mod text;

#[cfg(test)]
#[path = "preview_eval_batch_answered_tests.rs"]
mod answered_tests;
#[cfg(test)]
#[path = "preview_eval_batch_asked_tests.rs"]
mod asked_tests;
#[cfg(test)]
#[path = "preview_eval_batch_asread_tests.rs"]
mod asread_tests;
#[cfg(test)]
#[path = "preview_eval_batch_beside_tests.rs"]
mod beside_tests;
#[cfg(test)]
#[path = "preview_eval_batch_catalogue_tests.rs"]
mod catalogue_tests;
#[cfg(test)]
#[path = "preview_eval_batch_columns_tests.rs"]
mod columns_tests;
#[cfg(test)]
#[path = "preview_eval_batch_conditions_tests.rs"]
mod conditions_tests;
#[cfg(test)]
#[path = "preview_eval_batch_corrected_tests.rs"]
mod corrected_tests;
#[cfg(test)]
#[path = "preview_eval_batch_coverage_tests.rs"]
mod coverage_tests;
#[cfg(test)]
#[path = "preview_eval_batch_defined_tests.rs"]
pub(super) mod defined_tests;
#[cfg(test)]
#[path = "preview_eval_batch_documented_tests.rs"]
mod documented_tests;
#[cfg(test)]
#[path = "preview_eval_batch_finer_tests.rs"]
mod finer_tests;
#[cfg(test)]
#[path = "preview_eval_batch_fold_tests.rs"]
mod fold_tests;
#[cfg(test)]
#[path = "preview_eval_batch_iterated_tests.rs"]
mod iterated_tests;
#[cfg(test)]
#[path = "preview_eval_batch_join_tests.rs"]
mod join_tests;
#[cfg(test)]
#[path = "preview_eval_batch_shared_tests.rs"]
mod shared_tests;

#[cfg(test)]
#[path = "preview_eval_batch_functions_tests.rs"]
mod functions_tests;
#[cfg(test)]
#[path = "preview_eval_hidden_members_tests.rs"]
mod hidden_members_tests;
#[cfg(test)]
#[path = "preview_eval_batch_hostile_tests.rs"]
mod hostile_tests;
#[cfg(test)]
#[path = "preview_eval_batch_lasting_tests.rs"]
mod lasting_tests;
#[cfg(test)]
#[path = "preview_eval_batch_ordered_tests.rs"]
mod ordered_tests;
#[cfg(test)]
#[path = "preview_eval_batch_told_tests.rs"]
mod told_tests;
#[cfg(test)]
pub(in crate::preview) use beside_tests::{beside, slower};
#[cfg(test)]
#[path = "preview_eval_batch_between_tests.rs"]
mod between_tests;
#[cfg(test)]
pub(super) use between_tests::{members, pairs};
#[cfg(test)]
#[path = "preview_eval_batch_joined_tests.rs"]
mod joined_tests;
#[cfg(test)]
#[path = "preview_eval_batch_judged_tests.rs"]
mod judged_tests;
#[cfg(test)]
#[path = "preview_eval_batch_leading_tests.rs"]
mod leading_tests;
#[cfg(test)]
#[path = "preview_eval_batch_limits_tests.rs"]
mod limits_tests;
#[cfg(test)]
#[path = "preview_eval_batch_loose_tests.rs"]
mod loose_tests;
#[cfg(test)]
#[path = "preview_eval_batch_members_tests.rs"]
mod members_tests;
#[cfg(test)]
#[path = "preview_eval_batch_outlive_tests.rs"]
mod outlive_tests;
#[cfg(test)]
pub(in crate::preview) use outlive_tests::plan_differs;
#[cfg(test)]
#[path = "preview_eval_batch_refused_tests.rs"]
mod refused_tests;
#[cfg(test)]
#[path = "preview_eval_batch_regions_tests.rs"]
mod regions_tests;
#[cfg(test)]
#[path = "preview_eval_batch_reports_tests.rs"]
mod reports_tests;
#[cfg(test)]
#[path = "preview_eval_batch_review_tests.rs"]
mod review_tests;
#[cfg(test)]
#[path = "preview_eval_batch_seams_tests.rs"]
mod seams_tests;
#[cfg(test)]
#[path = "preview_eval_batch_standing_tests.rs"]
mod standing_tests;
#[cfg(test)]
#[path = "preview_eval_batch_stopped_tests.rs"]
mod stopped_tests;
#[cfg(test)]
#[path = "preview_eval_batch_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "preview_eval_batch_together_tests.rs"]
mod together_tests;
#[cfg(test)]
#[path = "preview_eval_two_answers_tests.rs"]
mod two_answers_tests;
#[cfg(test)]
#[path = "preview_eval_batch_types_tests.rs"]
mod types_tests;

/// Why a plan gives no answer.
#[derive(Debug)]
pub(super) enum Stop {
    /// The question is not made of its operators, or its values ask more of them than they do: told as the question's error.
    Refused(&'static str),
    Failed(Fail),
}

type Out<R> = Result<R, Stop>;

/// The answer of a query: what each of its statements gives, or the error it is.
pub(super) type Answers = Vec<Result<Answered, Fail>>;

/// The table of a statement, and what orders its rows.
pub(super) struct Answered {
    pub(super) tab: Tab,
    /// The keys of `ORDER BY` that are none of its columns, each in its rows.
    pub(super) keys: Vec<Vec<Result<V, cols::Wrong>>>,
    /// The values of `START AT`.
    pub(super) start: Vec<Result<V, cols::Wrong>>,
    /// How many rows there are, where those that are shown alone are held.
    pub(super) all: Option<usize>,
    /// The values of its one column, each once, and that of each row, where they are held so and the rows were not asked
    /// for: `tab` is then empty.
    coded: Option<(cols::Dict, cols::Codes)>,
}

impl Answered {
    /// The one column of `cols` alone, each of its values once and that of each row.
    fn numbered(cols: Vec<super::TCol>, coded: (cols::Dict, cols::Codes)) -> Answered {
        Answered {
            tab: Tab::Tuples {
                cols: Arc::new(cols),
                rows: Tuples::of_cols(vec![Held::Vals(Arc::default())]),
                levels: None,
            },
            keys: Vec::new(),
            start: Vec::new(),
            all: None,
            coded: Some(coded),
        }
    }
}

/// A table asked for, and what orders its rows.
struct Asked<'e> {
    table: &'e Expr,
    order: &'e [OrderKey],
    start: &'e [Expr],
    /// Its one column is asked for, not its rows.
    column: bool,
    /// How many of its first rows are shown, where the others are only counted.
    shown: usize,
}

impl<'e> Asked<'e> {
    fn table(table: &'e Expr) -> Asked<'e> {
        Asked {
            table,
            order: &[],
            start: &[],
            column: false,
            shown: usize::MAX,
        }
    }
}

/// Why a query has no answer: the definition that is an error, when it is one, and the error.
pub(super) type Failure = (Option<String>, Fail);

impl From<Fail> for Stop {
    fn from(f: Fail) -> Stop {
        Stop::Failed(f)
    }
}

fn refuse<R>(why: &'static str) -> Out<R> {
    Err(Stop::Refused(why))
}

/// What the evaluation does not do, an error where it is read.
fn undone<R>(why: impl Into<String>) -> Out<R> {
    Err(Stop::Failed(Fail::Unsupported(why.into())))
}

#[cfg(test)]
thread_local! {
    static ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether the evaluator answers whatever `BICRAFT_BATCH` says.
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether the last question that was translated went on to read data.
    static LATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many looks a question may take before it is told to stop (`preview_eval_batch_stopped_tests.rs`).
    static STOP_AT: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    /// When a question is told to stop.
    static STOP_ON: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
    /// The questions still answered before the others of this thread are refused, and how these are ([`refuse_after`]).
    static REFUSED: std::cell::RefCell<Option<(u64, Fail)>> = const { std::cell::RefCell::new(None) };
    /// Whether one question alone is refused so ([`refuse_one`]).
    static REFUSED_ONCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The rows read again by halves on this thread, for want of memory.
    static READ_AGAIN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The filters that iterated rows are, asked for by rows alone on this thread that `ALLSELECTED` goes back from, and those made.
    static ASKED_ALONE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static MADE_ALONE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Questions answered on this thread.
    static ANSWERS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// What became of the last question: why it was refused.
    static LAST: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f`, the questions of this thread evaluated so.
#[cfg(test)]
pub(crate) fn by_blocks(f: impl FnOnce()) {
    ON.with(|o| o.set(true));
    f();
    ON.with(|o| o.set(false));
}

/// Tests: has the questions of this thread evaluated so.
#[cfg(test)]
pub(in crate::preview) fn set_by_blocks(on: bool) {
    ON.with(|o| o.set(on));
}

/// How many questions this thread had answered by blocks.
#[cfg(test)]
pub(super) fn answers() -> u64 {
    ANSWERS.with(std::cell::Cell::get)
}

/// `f` with questions evaluated by blocks, and why the last one was left when it was.
#[cfg(test)]
pub(in crate::preview) fn by_plan<R>(f: impl FnOnce() -> R) -> (R, Option<String>) {
    ON.with(|o| o.set(true));
    LAST.with(|l| *l.borrow_mut() = Some("not asked".into()));
    let r = f();
    ON.with(|o| o.set(false));
    (r, LAST.with(|l| l.borrow().clone()))
}

#[cfg(test)]
pub(super) use run::ranges::ranges_read;

/// Parts of groups made for want of memory, so far on this thread.
#[cfg(test)]
pub(in crate::preview) fn parts_made() -> usize {
    run::parts_made()
}

/// How many times rows alone asked this thread's questions for the filters that iterated rows are, and how many were made.
#[cfg(test)]
pub(in crate::preview) fn gone_through_alone() -> (usize, usize) {
    (
        ASKED_ALONE.with(std::cell::Cell::get),
        MADE_ALONE.with(std::cell::Cell::get),
    )
}

#[cfg(test)]
thread_local! {
    /// Each result of a function that chooses keeps its own type, as in the evaluator.
    static OWN_TYPES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Until it is dropped the results of the functions that choose keep their own types in the plan of this thread's questions, as the
/// evaluator, which is not changed, has them (G656): what still differs from it is no matter of types. The types are judged by
/// `preview_eval_batch_types_tests.rs`, which asks no evaluator.
#[cfg(test)]
pub(in crate::preview) struct OwnTypes(());

#[cfg(test)]
pub(in crate::preview) fn own_types() -> OwnTypes {
    OWN_TYPES.with(|o| o.set(true));
    OwnTypes(())
}

#[cfg(test)]
impl Drop for OwnTypes {
    fn drop(&mut self) {
        OWN_TYPES.with(|o| o.set(false));
    }
}

/// The rows that questions of this thread read again by halves so far, for want of memory.
#[cfg(test)]
pub(in crate::preview) fn read_again() -> usize {
    READ_AGAIN.with(std::cell::Cell::get)
}

/// The things noted one by one of what questions of this thread held.
#[cfg(test)]
pub(super) fn noted() -> usize {
    run::NOTED.with(std::cell::Cell::get)
}

/// Until it is dropped the evaluator answers this thread's questions, whatever `BICRAFT_BATCH` says: for the tests of the
/// evaluator itself (which of its ways answers, what each reads).
#[cfg(test)]
pub(crate) struct ByEvaluator(());

#[cfg(test)]
pub(crate) fn by_evaluator() -> ByEvaluator {
    OFF.with(|o| o.set(true));
    ByEvaluator(())
}

#[cfg(test)]
impl Drop for ByEvaluator {
    fn drop(&mut self) {
        OFF.with(|o| o.set(false));
    }
}

/// `made` for the statement at the place `at` of the `all` there are: a failure is told with which one it is.
fn named<R>((at, all): (usize, usize), made: Out<R>) -> Out<Result<R, Failure>> {
    match made {
        Err(Stop::Failed(f)) if all > 1 => Ok(Err((Some(format!("EVALUATE {}", at.saturating_add(1))), f))),
        made => made.map(Ok),
    }
}

/// Whether there was no room for it: fewer rows at a time may do with less.
fn wants_memory(f: &Fail) -> bool {
    matches!(f, Fail::Miss(super::super::store::Miss::Error(why))
        if why.contains("memory") && !super::stack::is_of_the_stack(why))
}

/// Has this thread's questions refused with an error once so many were answered, or no longer: gives how many of the last
/// such order were left to answer, `None` once it refused one.
#[cfg(test)]
pub(in crate::preview) fn refuse_after(order: Option<(u64, Fail)>) -> Option<u64> {
    REFUSED_ONCE.with(|o| o.set(false));
    let left = REFUSED.with(|c| c.replace(order.map(|(n, f)| (n.saturating_add(1), f))));
    left.and_then(|(n, _)| n.checked_sub(1))
}

/// [`refuse_after`], those that come after it answered: what a visual asks once a question is refused is not.
#[cfg(test)]
pub(in crate::preview) fn refuse_one(n: u64, why: Fail) {
    refuse_after(Some((n, why)));
    REFUSED_ONCE.with(|o| o.set(true));
}

/// The error the question that begins is refused with, when it is one of those ([`refuse_after`]).
#[cfg(test)]
fn refused_here() -> Option<Fail> {
    REFUSED.with(|c| {
        let mut order = c.borrow_mut();
        let (left, why) = order.as_mut()?;
        if *left > 1 {
            *left -= 1;
            return None;
        }
        if *left == 0 && REFUSED_ONCE.with(std::cell::Cell::get) {
            return None;
        }
        *left = 0;
        Some(why.clone())
    })
}

/// Whether questions are evaluated so.
pub(super) fn on() -> bool {
    #[cfg(test)]
    if ON.with(std::cell::Cell::get) {
        return true;
    }
    #[cfg(test)]
    if OFF.with(std::cell::Cell::get) {
        return false;
    }
    on_by_default()
}

/// What `BICRAFT_BATCH` says: on, unless it is `0`.
pub(super) fn on_by_default() -> bool {
    static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SET.once(|| bicraft_env::var("BICRAFT_BATCH").map_or(true, |v| v != "0"))
}

/// Tells why the question was not answered (`None`: it was), and the time since `from` that this cost.
fn told(why: Option<String>, from: std::time::Instant) {
    if let Some(why) = &why
        && bicraft_env::var_os("BICRAFT_TIMINGS").is_some()
    {
        let ms = from.elapsed().as_secs_f64() * 1e3;
        eprintln!("by blocks: not answered after {ms:.2} ms: {why}");
    }
    #[cfg(test)]
    {
        ANSWERS.with(|n| n.set(n.get() + u64::from(why.is_none())));
        LAST.with(|l| *l.borrow_mut() = why);
    }
}

impl Engine<'_, '_> {
    /// The tables of the statements of `q`, evaluated by blocks; `None`: the evaluator answers.
    pub(super) fn by_blocks(&mut self, q: &Query, text: &str) -> Result<Option<Answers>, Failure> {
        if !on() || self.store.is_none() {
            return Ok(None);
        }
        let from = std::time::Instant::now();
        #[cfg(test)]
        LATE.with(|l| l.set(false));
        // (what is noted of the query's variables is noted again by the evaluator)
        let types = self.type_tables.len();
        let outer = self.outer.child();
        let before = Defined::of(self);
        let r = self.in_time(|eng| eng.planned(q, text));
        if r.is_err() {
            before.back(self);
        }
        self.type_tables.truncate(types);
        self.type_defined = types;
        self.measure_types.clear();
        self.var_types.clear();
        self.outer = outer;
        match r {
            Ok(answers) => {
                self.entered.left(None);
                told(None, from);
                answers.map(Some)
            }
            Err(stop) => Err((None, self.stopped(stop, from))),
        }
    }

    /// `f`, whose loops end once the caller is gone or the time is over (`docs/dev/engine.md`, "Stopping a
    /// question"): what it made is dropped with its [`run::Run`], and what the session keeps is put there
    /// whole or not at all.
    fn in_time<R>(&mut self, f: impl FnOnce(&mut Self) -> Out<R>) -> Out<R> {
        #[cfg(test)]
        if let Some(why) = refused_here() {
            return Err(Stop::Failed(why));
        }
        let hidden = self.show_hidden_blank;
        let around = self.in_measure.take();
        let stop = self.ctx.s.stop_at(self.start.checked_add(self.max_time));
        #[cfg(test)]
        let stop = STOP_AT.with(std::cell::Cell::get).map_or(stop, |n| {
            let looks = std::sync::atomic::AtomicU64::new(0);
            pool::Stop::when(move || looks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= n)
        });
        #[cfg(test)]
        let stop = STOP_ON
            .with(std::cell::Cell::get)
            .map_or(stop, |at| pool::Stop::when(move || stopped_tests::over(at)));
        let made = pool::stoppable(stop, || f(&mut *self)).unwrap_or_else(|pool::Stopped| {
            self.show_hidden_blank = hidden;
            // (whichever it was; the clock may be read as it strikes)
            let why = self.tick(0).err();
            let why = why.unwrap_or_else(|| Fail::Unsupported(super::TIME_CAP.into()));
            Err(Stop::Failed(why))
        });
        let measure = std::mem::replace(&mut self.in_measure, around);
        match (made, measure) {
            (Err(Stop::Failed(Fail::Unsupported(r))), Some(name))
                if super::timed_out(&r) || r.ends_with(super::WORK_CAP) =>
            {
                Err(Stop::Failed(cols::of_measure(&Fail::Unsupported(r), &name)))
            }
            (made, _) => made,
        }
    }

    /// The error of a question that ended with `stop`: its own, or that the plan has no way for it. No question that was
    /// drawn, and none of the suites, ends with the second: the draws fail on one.
    fn stopped(&mut self, stop: Stop, from: std::time::Instant) -> Fail {
        match stop {
            Stop::Failed(f) => {
                self.entered.left(None);
                told(None, from);
                f
            }
            Stop::Refused(why) => {
                self.entered.left(Some(why));
                told(Some(why.to_string()), from);
                Fail::Unsupported(why.to_string())
            }
        }
    }

    /// The answer of `q`, its own tables and columns made first, each by a plan of its own that has the variables before it.
    fn planned(&mut self, q: &Query, text: &str) -> Out<Result<Answers, Failure>> {
        self.query_turns = super::rels::turns(text);
        for (i, d) in q.defines.iter().enumerate() {
            // (a table that hides one of the model which a definition before it reads was refused with the query)
            let before = q.defines.get(..i).unwrap_or_default();
            let made = match d {
                Define::Table {
                    name, expr, shape, ..
                } => {
                    let r = self.defined_table(before, expr)?;
                    let made = r.and_then(|t| {
                        let t = match shape {
                            None => t,
                            Some(shape) => super::query::shape_over(self, name, &t, shape, &q.defines, text)?,
                        };
                        self.add_query_table(name, &t)
                    });
                    made.map_err(|f| (format!("TABLE {name}"), f))
                }
                // (evaluated with its table)
                Define::Column { table, .. } if super::query::shaped(&q.defines, table) => Ok(()),
                Define::Column {
                    table, name, expr, ..
                } => {
                    let r = self.defined_column(before, table, name, expr)?;
                    r.map_err(|f| (format!("COLUMN {table}[{name}]"), f))
                }
                Define::Var { .. } | Define::Measure { .. } | Define::Function { .. } => Ok(()),
            };
            if let Err((of, f)) = made {
                return Ok(Err((Some(of), f)));
            }
        }
        let shown = self.ctx.limits.rows_per_visual;
        let of = q.statements.iter().map(|s| Asked {
            table: &s.expr,
            order: &s.order_by,
            start: &s.start_at,
            column: false,
            shown,
        });
        let of: Vec<Asked<'_>> = of.collect();
        self.answered(&q.defines, &of)
    }

    fn known(&mut self) -> func::Known {
        func::Known {
            lang: self.lang,
            culture: self.culture(None).ok(),
            convert: convert_locale(),
            int: func::int(convert_locale()),
            keys: Arc::new(self.text_keys()),
        }
    }

    /// The rows of the expression of a table of the query, after the definitions `before`.
    fn defined_table(&mut self, before: &[Define], e: &Expr) -> Out<Result<Tab, Fail>> {
        Ok(match self.answered(before, &[Asked::table(e)])? {
            Ok(mut made) => match made.pop() {
                Some(made) => made.map(|m| m.tab),
                None => return refuse("a table without rows"),
            },
            Err((_, f)) => Err(f),
        })
    }

    /// Adds the column `table[name]` of the query, computed in each row of its table.
    fn defined_column(
        &mut self,
        before: &[Define],
        table: &str,
        name: &str,
        e: &Expr,
    ) -> Out<Result<(), Fail>> {
        let opened = match super::query::open_column(self, table, name, e) {
            Ok(opened) => opened,
            Err(f) => return Ok(Err(f)),
        };
        let span = e.span();
        let call = |name: &str, args: Vec<Expr>| Expr::Call {
            name: name.to_string(),
            name_span: span,
            args: args.into_iter().map(Some).collect(),
            span,
        };
        let home = Expr::Name {
            name: self
                .tabs
                .get(opened.table)
                .map_or_else(String::new, |t| t.name.clone()),
            quoted: true,
            span,
        };
        let named = Expr::Str {
            value: "v".to_string(),
            span,
        };
        let rows = call("ALLNOBLANKROW", vec![home]);
        let of = call("SELECTCOLUMNS", vec![rows, named, opened.expr.clone()]);
        let asked = Asked {
            column: true,
            ..Asked::table(&of)
        };
        let made = match self.answered(before, &[asked])? {
            Ok(mut made) => match made.pop() {
                Some(made) => made,
                None => return refuse("a table without rows"),
            },
            Err((_, f)) => Err(f),
        };
        Ok(made.and_then(|made| {
            // (values that come again are read once each, not written out for every row)
            if let Some((dict, codes)) = made.coded {
                let bytes = codes.len().saturating_mul(12);
                let _writing = self.charge_bytes(&|| format!("the values of the column [{name}]"), bytes)?;
                // (different texts numbered as the rows meet them are the column already)
                if let Some(texts) = texts_in_order(&dict, &codes) {
                    super::query::close_texts(self, &opened, Arc::unwrap_or_clone(codes), texts);
                    return Ok(());
                }
                let (values, place) = met(&dict, &codes)?;
                return super::query::close_column(self, &opened, values, Some((codes, &place)));
            }
            let bytes = made
                .tab
                .len()
                .saturating_mul(std::mem::size_of::<V>().saturating_mul(3));
            let _writing = self.charge_bytes(&|| format!("the values of the column [{name}]"), bytes)?;
            let values = self.tab_column(&made.tab, 0)?;
            let values = values
                .iter()
                .looking()
                .map(V::stored)
                .collect::<Result<_, Fail>>()?;
            super::query::close_column(self, &opened, values, None)
        }))
    }

    /// The tables `of`, after the variables among `defines`.
    fn answered(&mut self, defines: &[Define], of: &[Asked<'_>]) -> Out<Result<Answers, Failure>> {
        let known = self.known();
        // the query's variables: for the plan, and as the evaluator reads them in a filter
        let mut env = Env::new();
        let mut planner = plan::Planner::new(self, known.clone(), Env::new());
        let mut defined = Vec::new();
        for d in defines {
            match d {
                Define::Var { name, expr, .. } => {
                    let (slot, bound) = planner.define(name, expr)?;
                    let held = match &bound {
                        plan::Bound::X(plan::X::Const(v)) => Some(Bind::S(v.clone())),
                        plan::Bound::X(_) => None,
                        plan::Bound::T(_) => Some(Bind::L(Rc::new(Lazy {
                            expr: expr.clone(),
                            env: env.clone(),
                            cell: std::cell::OnceCell::new(),
                            fact: None,
                            rels: Vec::new(),
                        }))),
                    };
                    env.extend(held.map(|b| (name.to_lowercase(), b)));
                    planner.see(&env);
                    // (as the evaluator does: some tables wait to be read)
                    defined.push((name, slot, bound, super::topn::waits(expr)));
                }
                // (a table and its columns are there already)
                Define::Measure { .. } | Define::Function { .. } => {}
                Define::Table { .. } | Define::Column { .. } => {}
            }
        }
        let mut made: Vec<Planned> = Vec::new();
        for (i, a) in of.iter().enumerate() {
            let (table, shape) = match named((i, of.len()), planner.table(a.table))? {
                Ok(made) => made,
                Err(f) => return Ok(Err(f)),
            };
            // (a key that is a column of the answer is read there)
            let mut keys = Vec::new();
            let mut by = Vec::with_capacity(a.order.len());
            for k in a.order {
                match super::query::result_column_key(planner.eng, &shape.cols, &k.expr) {
                    None => keys.push(&k.expr),
                    Some(i) => by.push((i, k.descending)),
                }
            }
            // (which rows of an answer cut by `max_rows` are shown, told by its own columns; their types are known without
            // the others)
            let typed = |eng: &Engine<'_, '_>, c: &super::TCol| {
                let ty = c.ty.or_else(|| c.lin.and_then(|l| eng.col_type(l)));
                ty.is_some_and(|t| t != super::DataType::Unknown)
            };
            let mut shown = None;
            if keys.is_empty()
                && !a.order.is_empty()
                && a.start.is_empty()
                && planner.eng.mem.on()
                && let Some(most) = planner.eng.most_rows
                && shape.cols.iter().all(|c| typed(planner.eng, c))
            {
                let mut by = Vec::with_capacity(a.order.len());
                for k in a.order {
                    let at = super::query::result_column_key(planner.eng, &shape.cols, &k.expr);
                    let of_model = at
                        .and_then(|i| shape.cols.get(i))
                        .is_some_and(|c| c.lin.is_some());
                    by.extend(at.map(|i| (i, k.descending, of_model)));
                }
                shown = Some((by, most));
            }
            let first = (keys.is_empty() && a.start.is_empty()).then_some((by, a.shown));
            let keys = match keys.is_empty() {
                true => (0, Vec::new()),
                false => planner.in_rows_with(&shape.cols, &keys)?,
            };
            let start = match super::query::startable(a.order, a.start) {
                true => a
                    .start
                    .iter()
                    .map(|e| planner.alone_value(e))
                    .collect::<Out<_>>()?,
                // (told where it is read)
                false => Vec::new(),
            };
            made.push(Planned {
                table,
                shape,
                keys,
                start,
                shown,
                column: a.column,
                first,
            });
        }
        let items = planner.finish()?;
        let iterated = (std::mem::take(&mut planner.iterated), planner.goes_back);
        let slots = planner.made_of();
        let mut run = run::Run::new(self, known, env, slots, Rc::new(items), iterated);
        // (what cannot be answered is told before any data is read)
        let values = defined.iter().try_for_each(|(_, _, bound, _)| match bound {
            plan::Bound::X(x) => run.foresee_value(x),
            plan::Bound::T(t) => run.foresee_table(t),
        });
        let foreseen = values.and_then(|()| {
            made.iter().try_for_each(|m| {
                run.foresee_table(&m.table)?;
                m.keys
                    .1
                    .iter()
                    .chain(&m.start)
                    .try_for_each(|x| run.foresee_value(x))
            })
        });
        #[cfg(test)]
        LATE.with(|l| l.set(foreseen.is_ok()));
        foreseen?;
        let top = run.top();
        for (name, slot, bound, waits) in defined {
            if let Some(e) = run.define(slot, bound, waits, &top)? {
                return Ok(Err((Some(format!("VAR {name}")), Fail::clone(&e))));
            }
        }
        let mut out = Vec::with_capacity(made.len());
        for (i, m) in made.into_iter().enumerate() {
            if m.column
                && let Some(coded) = run.numbered_column(&m.table, &top)?
            {
                out.push(Ok(Answered::numbered(m.shape.cols, coded)));
                continue;
            }
            let asked = match &m.shown {
                Some((by, most)) => run.answer_shown(&m.table, (by, *most), &top),
                None => run.answer(&m.table, &top).map(|r| r.map(|rel| (rel, None))),
            };
            let told = match named((i, of.len()), asked)? {
                Ok(told) => told,
                Err(f) => return Ok(Err(f)),
            };
            let (mut rel, mut all) = match told {
                Ok(rel) => rel,
                Err(e) => {
                    out.push(Err(Fail::clone(&e)));
                    continue;
                }
            };
            let n = rel.n;
            if m.column
                && let [one] = rel.cols.as_slice()
                && let Some(coded) = numbered(one, n, &run.known().keys)
            {
                out.push(Ok(Answered::numbered(m.shape.cols, coded)));
                continue;
            }
            // (the rows shown are chosen by their columns, before a value of the others is written out)
            if let Some((by, shown)) = &m.first
                && *shown < n
            {
                let told = |i: usize| {
                    let of = m.shape.cols.get(i);
                    of.is_some_and(|c| {
                        c.ty.or_else(|| run.type_of(c.lin?))
                            .is_some_and(|t| t != DataType::Unknown)
                    })
                };
                let typed: Vec<bool> = (0..rel.cols.len()).map(told).collect();
                if let Some(few) = run.shown_of(&rel, by, *shown, &typed)? {
                    (all, rel) = (all.or(Some(n)), few);
                }
            }
            let n = rel.n;
            let bytes = listed_bytes(&rel);
            let listed = run.meanwhile(&move || format!("the {n} rows of an answer, listed,"), bytes)?;
            if bytes >= LISTED_LOOKED_AT {
                bicraft_mem::fits_in_fact(bytes).map_err(|e| {
                    Fail::Miss(super::super::store::Miss::Error(format!(
                        "{}: {e}",
                        super::MORE_MEMORY
                    )))
                })?;
            }
            let keys = match m.keys.1.is_empty() {
                true => Vec::new(),
                false => run.in_rows_given(rel.clone(), m.keys.0, &m.keys.1, &top)?,
            };
            let start = m.start.iter().map(|x| run.value(x, &top)).collect::<Out<_>>()?;
            out.push(Ok(Answered {
                tab: Tab::Tuples {
                    cols: Arc::new(m.shape.cols),
                    rows: answer(rel),
                    levels: None,
                },
                keys: keys.iter().map(|c| callers::values(c, n)).collect(),
                start,
                all,
                coded: None,
            }));
            drop(listed);
        }
        Ok(Ok(out))
    }
}

/// The different values of the `n` rows of `c`, and which one each row has; `None`: one of them is an error.
fn numbered(c: &cols::Column, n: usize, keys: &TextStorage) -> Option<(cols::Dict, cols::Codes)> {
    use cols::Data;
    if c.err.is_some() {
        return None;
    }
    if let Data::Coded(dict, codes) = &c.data {
        return Some((dict.clone(), Arc::clone(codes)));
    }
    let (codes, card) = match &c.data {
        Data::Const(_) => (Arc::new(vec![0; n]), 1),
        _ => cols::numbers(c, n, keys)?,
    };
    let mut values: Vec<Option<V>> = vec![None; card];
    for (i, k) in codes.iter().looking().enumerate() {
        if let Some(v) = values.get_mut(*k as usize).filter(|v| v.is_none()) {
            *v = Some(c.get(i).into_owned());
        }
    }
    // (one that no row has is read by none)
    let values = values.into_iter().map(|v| v.unwrap_or(V::Blank)).collect();
    let values = cols::Column::of(Data::Vals(Arc::new(values)));
    Some((cols::Dict::Own(Arc::new(values), card, false), codes))
}

/// Rows looked at by one thread for the values they are the first to have, and most values that are then told by bits.
const LOOKED: usize = super::super::limit(1 << 15, 16);
const IN_BITS: usize = 64;

/// The different values of rows of the codes `codes` of `dict`, in the order the rows meet them, and the place among them
/// of each code that a row has.
fn met(dict: &cols::Dict, codes: &[u32]) -> Result<(Vec<CellValue>, Vec<u32>), Fail> {
    let mut place = vec![u32::MAX; dict.len()];
    let mut values = Vec::new();
    let mut meet = |k: u32| -> Result<(), Fail> {
        if let Some(at) = place.get_mut(k as usize)
            && *at == u32::MAX
        {
            *at = u32::try_from(values.len()).unwrap_or(u32::MAX);
            values.push(dict.get(k).stored()?);
        }
        Ok(())
    };
    if dict.len() <= IN_BITS {
        // (few values are nearly all met by the first rows of a part: what its others have is told by one bit each)
        let part = |p: usize| -> Vec<u32> {
            let from = p.saturating_mul(LOOKED);
            let rows = codes.get(from..from.saturating_add(LOOKED).min(codes.len()));
            let (mut seen, mut own) = (0u64, Vec::new());
            for rows in rows.unwrap_or(&[]).chunks(1 << 10) {
                let bits = rows.iter().fold(0u64, |all, k| all | 1u64.wrapping_shl(*k));
                if bits & !seen == 0 {
                    continue;
                }
                for k in rows {
                    let bit = 1u64.wrapping_shl(*k);
                    if seen & bit == 0 {
                        seen |= bit;
                        own.push(*k);
                    }
                }
            }
            own
        };
        let parts = codes.len().div_ceil(LOOKED);
        let parts = pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect());
        parts.into_iter().flatten().try_for_each(&mut meet)?;
    } else {
        codes.iter().looking().copied().try_for_each(&mut meet)?;
    }
    Ok((values, place))
}

/// The values of `dict`, when they are texts of which no two are one value and the rows of the codes `codes` are numbered
/// as they meet them: nothing is left to tell apart.
fn texts_in_order(dict: &cols::Dict, codes: &[u32]) -> Option<Values> {
    match dict {
        cols::Dict::Own(texts, len, true) => match &texts.data {
            cols::Data::Texts(texts) if in_order(codes, *len) => Some(Values::pooled(texts)),
            _ => None,
        },
        _ => None,
    }
}

/// Whether the rows of the codes `codes`, below `len`, meet each of them but 0, the blank's, for the first time in their own
/// order: they are numbered as a column that is read row by row.
fn in_order(codes: &[u32], len: usize) -> bool {
    let part = |p: usize| {
        let from = p.saturating_mul(LOOKED);
        codes
            .get(from..from.saturating_add(LOOKED).min(codes.len()))
            .unwrap_or(&[])
    };
    let parts = codes.len().div_ceil(LOOKED);
    let most = |p: usize| part(p).iter().copied().max().unwrap_or(0);
    let most = pool::map(parts, most).unwrap_or_else(|| (0..parts).map(most).collect());
    let mut before = Vec::with_capacity(parts);
    let last = most.iter().fold(0u32, |all, m| {
        before.push(all);
        all.max(*m)
    });
    let fine = |p: usize| {
        let mut last = before.get(p).copied().unwrap_or(0);
        part(p).iter().fold(true, |fine, k| {
            let next = *k <= last.saturating_add(1);
            last = last.max(*k);
            fine & next
        })
    };
    let fine = pool::map(parts, fine).unwrap_or_else(|| (0..parts).map(fine).collect());
    (last as usize).saturating_add(1) == len && fine.into_iter().all(|f| f)
}

/// An order by columns of an answer: which, from the largest where `true`, and whether it is a column of the model.
type ByColumns = Vec<(usize, bool, bool)>;

/// A statement translated: its table, the keys that order its rows, and where they start.
struct Planned {
    table: plan::T,
    shape: plan::Shape,
    keys: (plan::Rows, Vec<plan::X>),
    start: Vec<plan::X>,
    /// The order of its rows by its own columns, and how many are shown.
    shown: Option<(ByColumns, usize)>,
    column: bool,
    /// Its columns that order its rows, and how many are shown; `None`: something else tells which.
    first: Option<(Vec<(usize, bool)>, usize)>,
}

/// The tables and columns there were before a query's own.
struct Defined {
    tabs: usize,
    cols: usize,
    tab_ix: Arc<std::collections::HashMap<String, super::TabId>>,
    col_ix: Arc<std::collections::HashMap<(String, String), super::ColId>>,
}

impl Defined {
    fn of(eng: &Engine<'_, '_>) -> Defined {
        Defined {
            tabs: eng.tabs.len(),
            cols: eng.cols.len(),
            tab_ix: Arc::clone(&eng.tab_ix),
            col_ix: Arc::clone(&eng.col_ix),
        }
    }

    /// Takes away what was added since.
    fn back(self, eng: &mut Engine<'_, '_>) {
        if eng.tabs.len() == self.tabs && eng.cols.len() == self.cols {
            return;
        }
        eng.tabs.truncate(self.tabs);
        eng.cols.truncate(self.cols);
        for t in &mut eng.tabs {
            t.cols.retain(|c| *c < self.cols);
        }
        eng.col_types.retain(|c, _| *c < self.cols);
        (eng.tab_ix, eng.col_ix) = (self.tab_ix, self.col_ix);
        eng.refs.clear();
        eng.facts = super::factrows::Facts::default();
    }
}

/// Bytes of values listed from which the memory there really is is looked at.
const LISTED_LOOKED_AT: usize = 64 << 20;

/// Whether [`answer`] holds the codes of `c`, or lists its values.
fn is_held(c: &cols::Column) -> bool {
    match &c.data {
        cols::Data::Coded(cols::Dict::Model(..), _) => true,
        cols::Data::Coded(cols::Dict::Own(v, ..), _) => matches!(v.data, cols::Data::Texts(_)),
        _ => false,
    }
}

/// What [`answer`] takes for the columns whose values it lists: a value for each row, the last ones put together from the
/// parts that the workers made.
fn listed_bytes(rel: &run::Rel) -> usize {
    let listed = rel.cols.iter().filter(|c| !is_held(c)).count();
    let one = rel.n.saturating_mul(size_of::<V>());
    match listed {
        0 => 0,
        n => one.saturating_mul(n.saturating_add(1)),
    }
}

/// The rows of an answer, held by column.
fn answer(rel: run::Rel) -> Tuples {
    let n = rel.n;
    let held = rel.cols.into_iter().map(|c| match &c.data {
        cols::Data::Coded(cols::Dict::Model(col, data, _), codes) => Held::Codes {
            col: *col,
            data: Arc::clone(data),
            codes: Arc::clone(codes),
        },
        cols::Data::Coded(cols::Dict::Own(v, ..), codes) if matches!(v.data, cols::Data::Texts(_)) => {
            Held::Made {
                data: made_of(v),
                codes: Arc::clone(codes),
            }
        }
        _ => Held::Vals(Arc::new(cols::collected(n, |i| c.get(i).into_owned()))),
    });
    Tuples::of_cols(held.collect::<Vec<Held>>())
}

/// The texts `v` of a dictionary, as those of a column that is loaded.
fn made_of(v: &cols::Column) -> Arc<ColData> {
    Arc::new(ColData {
        codes: Codes::Plain(Vec::new()),
        values: match &v.data {
            cols::Data::Texts(texts) => Values::pooled(texts),
            _ => Vec::new().into(),
        },
        derived: Default::default(),
    })
}
