//! A question evaluated by blocks, whatever its form (`docs/batch-evaluation.md`): a prototype, off unless
//! `BICRAFT_BATCH` is set. The query is translated whole into a few operators (`plan`), each run once for all the
//! rows and cells that ask (`run`); one that is not made of them is left to the evaluator, whole.
//!
//! Role: evaluate dax-expression query (fast-path)

use bicraft_scan::pool::Once as _;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::{Define, Query};

use super::super::store::{Codes, ColData, Values};
use super::topn::Lazy;
use super::tuples::{Held, Tuples};
use super::{Bind, Engine, Env, Fail, Tab, convert_locale};

#[path = "preview_eval_batch_blocks.rs"]
mod blocks;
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
#[path = "preview_eval_batch_asread_tests.rs"]
mod asread_tests;
#[cfg(test)]
#[path = "preview_eval_batch_conditions_tests.rs"]
mod conditions_tests;
#[cfg(test)]
#[path = "preview_eval_batch_coverage_tests.rs"]
mod coverage_tests;
#[cfg(test)]
#[path = "preview_eval_batch_fold_tests.rs"]
mod fold_tests;
#[cfg(test)]
#[path = "preview_eval_batch_refused_tests.rs"]
mod refused_tests;
#[cfg(test)]
#[path = "preview_eval_batch_reports_tests.rs"]
mod reports_tests;
#[cfg(test)]
#[path = "preview_eval_batch_tests.rs"]
mod tests;

/// Why a plan gives no answer.
#[derive(Debug)]
pub(super) enum Stop {
    /// The question is not made of its operators, or its values ask more of them: the evaluator answers.
    Refused(&'static str),
    Failed(Fail),
}

type Out<R> = Result<R, Stop>;

/// The answer of a query: the table of each of its statements, or the error it is.
pub(super) type Answers = Vec<Result<Tab, Fail>>;

/// Why a query has no answer: the variable whose value is an error, when it is one, and the error.
pub(super) type Failure = (Option<String>, Fail);

impl From<Fail> for Stop {
    fn from(f: Fail) -> Stop {
        Stop::Failed(f)
    }
}

fn refuse<R>(why: &'static str) -> Out<R> {
    Err(Stop::Refused(why))
}

#[cfg(test)]
thread_local! {
    static ON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether the last question that was translated went on to read data.
    static LATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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

/// Whether questions are evaluated so.
pub(super) fn on() -> bool {
    #[cfg(test)]
    if ON.with(std::cell::Cell::get) {
        return true;
    }
    static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SET.once(|| bicraft_env::var("BICRAFT_BATCH").is_ok_and(|v| v == "1"))
}

/// Tells why the question was left (`None`: it was not), and the time since `from` that this cost.
fn told(why: Option<String>, from: std::time::Instant) {
    if let Some(why) = &why
        && bicraft_env::var_os("BICRAFT_TIMINGS").is_some()
    {
        let ms = from.elapsed().as_secs_f64() * 1e3;
        eprintln!("by blocks: left to the evaluator after {ms:.2} ms: {why}");
    }
    #[cfg(test)]
    LAST.with(|l| *l.borrow_mut() = why);
}

impl Engine<'_, '_> {
    /// The tables of the statements of `q`, evaluated by blocks; `None`: the evaluator answers.
    pub(super) fn by_blocks(&mut self, q: &Query) -> Result<Option<Answers>, Failure> {
        if !on() {
            return Ok(None);
        }
        let from = std::time::Instant::now();
        #[cfg(test)]
        LATE.with(|l| l.set(false));
        // (what is noted of the query's variables is noted again by the evaluator)
        let types = self.type_tables.len();
        let outer = self.outer.child();
        let r = self.planned(q);
        self.type_tables.truncate(types);
        self.type_defined = types;
        self.measure_types.clear();
        self.var_types.clear();
        self.outer = outer;
        match r {
            Ok(answers) => {
                told(None, from);
                answers.map(Some)
            }
            // (what the question says is an error, read or not)
            Err(Stop::Failed(f)) => {
                told(None, from);
                Err((None, f))
            }
            Err(Stop::Refused(why)) => {
                told(Some(why.to_string()), from);
                self.ready_put_off();
                Ok(None)
            }
        }
    }

    fn planned(&mut self, q: &Query) -> Out<Result<Answers, Failure>> {
        if self.store.is_none() || self.reads_a_source() {
            return refuse("a model the plan does not read");
        }
        let known = func::Known {
            lang: self.lang,
            culture: self.culture(None).ok(),
            convert: convert_locale(),
            keys: Arc::new(self.text_keys()),
        };
        // the query's variables: for the plan, and as the evaluator reads them in a filter
        let mut env = Env::new();
        let mut planner = plan::Planner::new(self, known.clone(), Env::new());
        let mut defined = Vec::new();
        for d in &q.defines {
            match d {
                Define::Measure { .. } => {}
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
                        }))),
                    };
                    env.extend(held.map(|b| (name.to_lowercase(), b)));
                    planner.see(&env);
                    // (as the evaluator does: some tables wait to be read)
                    defined.push((name, slot, bound, super::topn::waits(expr)));
                }
                _ => return refuse("a query that defines tables or columns"),
            }
        }
        let mut made: Vec<(plan::T, plan::Shape)> = Vec::new();
        for s in &q.statements {
            made.push(planner.table(&s.expr)?);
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
        let foreseen = values.and_then(|()| made.iter().try_for_each(|(t, _)| run.foresee_table(t)));
        #[cfg(test)]
        LATE.with(|l| l.set(foreseen.is_ok()));
        foreseen?;
        let top = run.top();
        for (name, slot, bound, waits) in defined {
            if let Some(e) = run.define(slot, bound, waits, &top)? {
                return Ok(Err((Some(name.clone()), Fail::clone(&e))));
            }
        }
        let mut out = Vec::with_capacity(made.len());
        for (t, shape) in made {
            let tab = |rel| Tab::Tuples {
                cols: Arc::new(shape.cols),
                rows: answer(rel),
                levels: None,
            };
            let made = run.answer(&t, &top)?;
            out.push(made.map(tab).map_err(|e| Fail::clone(&e)));
        }
        Ok(Ok(out))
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
