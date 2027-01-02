//! The M interpreter: environments, lazy `let`/record bindings, operators,
//! function invocation and the evaluation caps.

use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::time::Instant;

use super::SourceOptions;
use super::ast::{BinOp, Bindings, Expr, Handler, ListItem, Param, TypeExpr, UnOp};
use super::convert::CultureInfo;
use super::described::Meta;
use super::held::let_go;
use super::lib;
use super::value::{
    Flow, Func, Kind, MError, MType, Num, Packing, Record, Res, Table, Value, err, err_about, expr_err,
    fatal, matched_twice, missing_column, missing_field, not_enough, unsupported,
};
use crate::Error;

/// A list from this many values on is asked room for before it is made.
const LARGE_LIST: usize = 1 << 18;
/// A text from this many bytes on is counted as it is made.
const LARGE_TEXT: usize = 1 << 16;

pub(crate) mod blocks;
pub(crate) mod carried;
pub(crate) mod pieces;
mod prefix;
pub(crate) mod reuse;
mod shared;
mod step_keys;
mod stream;

/// The unit of M's dates, times and durations: 100 ns (the M specification's ticks).
pub(crate) const TICKS_PER_MS: i64 = 10_000;
pub(crate) const TICKS_PER_SECOND: i64 = 1_000 * TICKS_PER_MS;
pub(crate) const TICKS_PER_MINUTE: i64 = 60 * TICKS_PER_SECOND;
pub(crate) const TICKS_PER_HOUR: i64 = 60 * TICKS_PER_MINUTE;
pub(crate) const TICKS_PER_DAY: i64 = 24 * TICKS_PER_HOUR;

enum Slot {
    Pending(Rc<Expr>),
    Busy,
    /// The value, and what it carries for the privacy firewall (`super::firewall`).
    Done(Value, u64),
    /// A step whose table an earlier evaluation kept (`reuse`): read from it when first used.
    Kept(std::sync::Arc<reuse::Kept>),
}

/// One scope: a `let`, a record initializer, a function call or the shared queries.
pub(crate) struct Frame {
    names: Vec<Rc<str>>,
    slots: Vec<RefCell<Slot>>,
    parent: Env,
    /// The environment `Expression.Evaluate` was given (`shared`): a name it does not bind is
    /// not looked up further (no enclosing scope, shared query or library name).
    sealed: bool,
    /// A scope with no names of its own, over the frame whose binding `hides` is being
    /// initialized ([`Interp::initializer`]): a plain reference skips that binding.
    hides: Option<usize>,
}

impl Frame {
    /// The scope of a function called with `values`, `names` being those of its parameters.
    fn of_values(names: Vec<Rc<str>>, values: Vec<Value>, parent: Env) -> Self {
        Frame {
            names,
            slots: values
                .into_iter()
                .map(|v| RefCell::new(Slot::Done(v, 0)))
                .collect(),
            parent,
            sealed: false,
            hides: None,
        }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        let_go((std::mem::take(&mut self.slots), self.parent.take()));
    }
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frame").field("names", &self.names).finish()
    }
}

pub(crate) type Env = Option<Rc<Frame>>;

pub(crate) struct Interp {
    pub culture: CultureInfo,
    pub file_roots: Vec<std::path::PathBuf>,
    pub limits: crate::Limits,
    /// [`SourceOptions::moments`](crate::SourceOptions).
    pub moments: bool,
    /// The connectors the caller allowed (`crate::connect`); read through [`Self::connector`],
    /// which marks the evaluation volatile.
    connectors: crate::connect::Connectors,
    /// What the UTC clock functions return (ms since 1899-12-30); `None`: unsupported. Read
    /// through [`Self::clock_utc_ms`], which marks the evaluation volatile.
    clock_utc_ms: Option<i64>,
    /// Local time minus UTC (minutes) for the local clock functions; `None`: unsupported.
    clock_local_offset_minutes: Option<i32>,
    /// What the evaluation read (`crate::stamp`), when the caller keeps it.
    trace: Option<crate::stamp::Trace>,
    /// Folding indicators (`super::folding`): a remote table's rows are never read; the first
    /// read sets `probe_hit` and stops the evaluation.
    pub probe: bool,
    /// The connector whose rows a probe needed.
    pub probe_hit: Option<&'static str>,
    /// [`crate::SourceOptions::stored_text`].
    pub stored_text: bool,
    /// [`crate::SourceOptions::currencies`].
    pub currencies: Vec<String>,
    /// [`crate::SourceOptions::wider_text`].
    pub wider_text: bool,
    /// While a filter folds: whether its source may keep the texts of a list in any case.
    pub any_case: bool,
    /// While a filter folds: whether its source runs [`crate::connect::Pred::Not`].
    pub folds_not: bool,
    /// While a filter folds: whether its source compares moments ([`crate::connect::Source::folds_moments`]).
    pub folds_moments: bool,
    /// While a step folds: whether its source orders the texts it compares exactly
    /// ([`crate::connect::Source::folds_text_order`]).
    pub text_order: bool,
    /// While a grouping folds: the decimals among its rows' columns that hold whole numbers alone
    /// ([`crate::connect::Source::whole_decimals`]).
    pub whole_decimals: Vec<String>,
    /// Whether the columns of the condition being folded are those of the source's table itself, by their own names.
    pub own_columns: bool,
    /// The source requests of the evaluation (query diagnostics), when kept.
    pub requests: Option<Vec<super::folding::SourceRequest>>,
    /// The caller's record of the requests ([`crate::SourceOptions::requests`]).
    request_log: Option<super::folding::RequestLog>,
    rows_read: Option<crate::RowsRead>,
    /// How many unseeded `List.Random` lists this evaluation has drawn (each call differs).
    pub random_draws: u64,
    /// Rows the next `Csv.Document` or `Excel.Workbook` call may stop after (`prefix`): its
    /// first rows (a workbook: the first rows of each item) are wanted.
    pub row_hint: Option<usize>,
    /// With [`Self::row_hint`], the first rows are only looked at (the Navigator checks whether a
    /// sheet starts with headers): a workbook item may then have fewer columns than a full read.
    pub peek_rows: bool,
    /// The next added column is wanted for no row past those asked for: each may read a file
    /// (`prefix`).
    few_rows: bool,
    /// The data privacy firewall (`super::firewall`), when it runs.
    pub(crate) firewall: Option<Box<super::firewall::Firewall>>,
    /// The step tables read and kept (`reuse`), when the caller asked for it.
    reusing: Option<Box<reuse::Reusing>>,
    /// What stops the evaluation where its deadline is checked (`reuse::Cancel`).
    cancel: Option<reuse::Cancel>,
    /// The initializer of the binding being read for its first rows (`prefix`), and its whole
    /// value once evaluated in full there. Only compared by address, never read through.
    whole_of: Option<(*const Expr, Option<Value>)>,
    /// [`SourceOptions::by_rows`].
    pub(crate) by_rows: bool,
    /// Whether it runs a carried function on a worker (`carried`), which starts no other.
    worker: bool,
    /// Whether the functions of a step's rows are being called: what they look up is looked up again.
    in_rows: bool,
    /// The indexes of the tables joined, kept while the other side comes in pieces (`pieces`).
    pub(crate) indexed: Option<RefCell<Vec<Rc<lib::columns::Index>>>>,
    /// The columns made to look values up in (`lib::lookup`), the last one used last.
    pub(crate) made: Vec<lib::lookup::Made>,
    steps: u64,
    deadline: Option<Instant>,
    /// What the evaluation makes a server grow by.
    watch: RefCell<bicraft_mem::Watch>,
    depth: usize,
    /// The memory the database files read whole hold, until the evaluation ends.
    pub(crate) held: Vec<crate::csvscan::Budget>,
    /// Lazily bound frames; their slots are cleared at the end to break `Rc` cycles.
    lazy_frames: Vec<Weak<Frame>>,
    compact_at: usize,
    globals: Env,
    lib: &'static HashMap<&'static str, &'static lib::Builtin>,
    /// `#shared` and `#sections` once built (`shared`): their fields never change during an
    /// evaluation.
    shared_record: Option<Value>,
    /// Whether a value of this evaluation has been given metadata (`described`).
    pub(crate) describes: bool,
    sections_record: Option<Value>,
}

impl Drop for Interp {
    fn drop(&mut self) {
        for w in self.lazy_frames.drain(..) {
            if let Some(f) = w.upgrade() {
                for s in &f.slots {
                    if let Ok(mut s) = s.try_borrow_mut() {
                        *s = Slot::Busy;
                    }
                }
            }
        }
        if let Some(g) = self.globals.take() {
            for s in &g.slots {
                if let Ok(mut s) = s.try_borrow_mut() {
                    *s = Slot::Busy;
                }
            }
        }
    }
}

impl Interp {
    /// Marks the evaluation as reading something without a stamp (`crate::stamp`).
    pub(crate) fn mark_volatile(&self) {
        if let Some(t) = &self.trace {
            t.volatile();
        }
    }

    /// Notes what a service left out of its answer, when the caller keeps it.
    pub(crate) fn mark_cut(&self, said: String) {
        if let Some(t) = &self.trace {
            t.cut(said);
        }
    }

    /// Records a local file or folder the evaluation reads (`crate::stamp`).
    pub(crate) fn mark_source(&self, kind: crate::stamp::SourceKind, path: &std::path::Path) {
        if let Some(t) = &self.trace {
            t.source(kind, path);
        }
    }

    /// Where the type step of the column `name` to `ty` notes the numbers it changes, when the caller keeps it.
    pub(crate) fn losing(&self, name: &str, ty: &MType) -> Option<crate::stamp::Losing> {
        super::convert::losing(self.trace.as_ref(), name, ty)
    }

    /// The UTC clock the caller gave; reading it makes the evaluation volatile.
    pub(crate) fn clock_utc_ms(&self) -> Option<i64> {
        self.mark_volatile();
        self.clock_utc_ms
    }

    /// The local offset of the clock functions; reading it makes the evaluation volatile.
    pub(crate) fn clock_local_offset_minutes(&self) -> Option<i32> {
        self.mark_volatile();
        self.clock_local_offset_minutes
    }

    /// The connector that runs `function`; finding one makes the evaluation volatile.
    pub(crate) fn connector(&self, function: &str) -> Option<&std::sync::Arc<dyn crate::connect::Connector>> {
        let c = self.connectors.find(function);
        if c.is_some() {
            self.mark_volatile();
        }
        c
    }

    /// The time left before the evaluation's deadline (zero once past it); `None`: no deadline.
    pub(crate) fn time_left(&self) -> Option<std::time::Duration> {
        self.deadline.map(|d| d.saturating_duration_since(Instant::now()))
    }

    /// Whether rows are found by the values of a column (`lib::lookup`) rather than one after the other.
    pub(crate) fn looks_up(&self) -> bool {
        self.worker || (self.in_rows && !self.by_rows)
    }

    /// Whether it is a worker's evaluator.
    pub(crate) fn is_worker(&self) -> bool {
        self.worker
    }

    /// The library function `name` itself.
    pub(crate) fn builtin(&self, name: &str) -> Option<&'static lib::Builtin> {
        self.lib.get(name).copied()
    }

    /// Whether the requests sent to the sources are recorded.
    pub(crate) fn logs_requests(&self) -> bool {
        self.requests.is_some() || self.request_log.is_some()
    }

    /// Records a request sent to a source, where one is asked for.
    pub(crate) fn log_request(&mut self, r: super::folding::SourceRequest) {
        if let Some(log) = &self.request_log {
            log.push(r.clone());
        }
        if let Some(log) = self.requests.as_mut() {
            log.push(r);
        }
    }

    pub fn new(opts: &SourceOptions, shared: Vec<(Rc<str>, Rc<Expr>)>) -> Self {
        let millis = opts.limits.max_millis;
        let mut me = Self {
            culture: CultureInfo {
                local_offset: opts.clock_local_offset_minutes,
                zone: opts.local_zone.clone(),
                ..CultureInfo::from_name(opts.culture.as_deref().unwrap_or("en-US"))
            },
            file_roots: opts.file_roots.clone(),
            limits: opts.limits,
            moments: opts.moments,
            connectors: opts.connectors.clone(),
            clock_utc_ms: opts.clock_utc_ms,
            clock_local_offset_minutes: opts.clock_local_offset_minutes,
            // kept step tables need the stamps of the sources read
            trace: opts
                .trace
                .clone()
                .or_else(|| opts.reuse.as_ref().map(|_| crate::stamp::Trace::new())),
            probe: false,
            probe_hit: None,
            stored_text: opts.stored_text,
            currencies: opts.currencies.clone(),
            wider_text: opts.wider_text,
            any_case: false,
            folds_not: false,
            folds_moments: false,
            text_order: false,
            whole_decimals: Vec::new(),
            own_columns: false,
            random_draws: 0,
            row_hint: None,
            peek_rows: false,
            few_rows: false,
            firewall: super::firewall::Firewall::new(&opts.privacy),
            requests: None,
            request_log: opts.requests.clone(),
            rows_read: opts.rows_read.clone(),
            reusing: None,
            cancel: Some(
                opts.cancel
                    .clone()
                    .unwrap_or_else(|| reuse::Cancel::new(Vec::new())),
            ),
            whole_of: None,
            by_rows: opts.by_rows,
            worker: false,
            in_rows: false,
            indexed: None,
            made: Vec::new(),
            steps: 0,
            watch: RefCell::new(bicraft_mem::Watch::start(bicraft_mem::Class::Io)),
            deadline: (millis > 0)
                .then(|| Instant::now() + std::time::Duration::from_millis(millis))
                .into_iter()
                .chain(bicraft_env::deadline::until())
                .min(),
            depth: 0,
            held: Vec::new(),
            lazy_frames: Vec::new(),
            compact_at: 1024,
            globals: None,
            lib: lib::table(),
            shared_record: None,
            describes: false,
            sections_record: None,
        };
        if !shared.is_empty() {
            let (names, exprs): (Vec<_>, Vec<_>) = shared.into_iter().unzip();
            let frame = Rc::new(Frame {
                names,
                slots: exprs
                    .into_iter()
                    .map(|e| RefCell::new(Slot::Pending(e)))
                    .collect(),
                parent: None,
                sealed: false,
                hides: None,
            });
            me.globals = Some(frame);
        }
        me
    }

    /// Tells that `rows` more were read of a source ([`crate::SourceOptions::rows_read`]).
    pub(crate) fn read_rows(&self, rows: usize) {
        if let Some(told) = &self.rows_read {
            told.add(rows);
        }
    }

    /// Counts `n` units of work against the step budget and checks the deadline.
    pub fn tick(&mut self, n: u64) -> Res<()> {
        let before = self.steps;
        self.steps = self.steps.saturating_add(n);
        if self.steps > self.limits.max_steps {
            return fatal(Error::LimitExceeded(format!(
                "M evaluation took more than {} steps",
                self.limits.max_steps
            )));
        }
        if before >> 12 != self.steps >> 12 {
            self.check_stop()?;
        }
        Ok(())
    }

    /// Fails when the evaluation is past its deadline or cancelled.
    pub(crate) fn check_stop(&self) -> Res<()> {
        if let Some(d) = self.deadline
            && Instant::now() > d
        {
            return fatal(Error::LimitExceeded(format!(
                "M evaluation took longer than {} ms",
                self.limits.max_millis
            )));
        }
        if self.cancel.as_ref().is_some_and(reuse::Cancel::is_raised) {
            return fatal(Error::LimitExceeded(reuse::CANCELLED.into()));
        }
        self.check_memory()
    }

    /// Fails when the evaluation takes more memory than a server gives it.
    fn check_memory(&self) -> Res<()> {
        self.watch
            .try_borrow_mut()
            .map_or(Ok(()), |mut w| w.check())
            .or_else(|e| fatal(Error::LimitExceeded(format!("M evaluation is {e}"))))
    }

    /// [`Interp::check_stop`] in a loop whose step `i` goes over `each` values without counting
    /// them: often enough whatever `each` is, seldom enough to cost nothing.
    pub(crate) fn check_pace(&self, i: usize, each: usize) -> Res<()> {
        if i.is_multiple_of((1usize << 20).checked_div(each).unwrap_or(1 << 20).max(1)) {
            self.check_stop()?;
        }
        Ok(())
    }

    /// Checks a produced row/item count against `max_rows`, and the memory a list of them takes.
    pub fn check_rows(&self, n: usize) -> Res<()> {
        if n > self.limits.max_rows {
            return fatal(Error::LimitExceeded(format!(
                "more than {} rows",
                self.limits.max_rows
            )));
        }
        // rows that are not held have no cap, and take no room
        if n >= LARGE_LIST && self.limits.max_rows != usize::MAX {
            let bytes = n.saturating_mul(std::mem::size_of::<Value>());
            return self
                .watch
                .try_borrow_mut()
                .map_or(Ok(()), |mut w| w.room(bytes))
                .or_else(|e| fatal(Error::LimitExceeded(format!("a list of {n} values is {e}"))));
        }
        Ok(())
    }

    /// Fails when `bytes` about to be held by columns do not fit in the memory given.
    pub(crate) fn check_room(&self, bytes: usize) -> Res<()> {
        self.watch
            .try_borrow_mut()
            .map_or(Ok(()), |mut w| w.room(bytes))
            .or_else(|e| fatal(Error::LimitExceeded(format!("a table of {bytes} bytes is {e}"))))
    }

    pub fn check_text(&self, n: usize) -> Res<()> {
        if n > self.limits.max_cell_bytes {
            return fatal(Error::LimitExceeded(format!(
                "a text value is longer than {} bytes",
                self.limits.max_cell_bytes
            )));
        }
        // thousands of these fit between two checks of the steps
        if n >= LARGE_TEXT {
            self.check_memory()?;
        }
        Ok(())
    }

    fn enter(&mut self) -> Res<()> {
        self.depth += 1;
        if self.depth > self.limits.max_eval_depth {
            return fatal(Error::LimitExceeded(format!(
                "M evaluation nested deeper than {} (recursion?)",
                self.limits.max_eval_depth
            )));
        }
        Ok(())
    }

    pub(crate) fn lazy_frame(&mut self, bindings: &Bindings, parent: &Env) -> Rc<Frame> {
        let frame = Rc::new(Frame {
            names: bindings.iter().map(|(n, _)| n.clone()).collect(),
            slots: bindings
                .iter()
                .map(|(_, e)| RefCell::new(Slot::Pending(e.clone())))
                .collect(),
            parent: parent.clone(),
            sealed: false,
            hides: None,
        });
        if self.lazy_frames.len() >= self.compact_at {
            self.lazy_frames.retain(|w| w.strong_count() > 0);
            self.compact_at = self.lazy_frames.len().saturating_mul(2).max(1024);
        }
        self.lazy_frames.push(Rc::downgrade(&frame));
        self.seed_steps(bindings, &frame);
        frame
    }

    fn force(&mut self, frame: &Rc<Frame>, i: usize) -> Res<Value> {
        if let Some(e) = self.firewall.as_ref().and_then(|f| f.refused()) {
            return fatal(e);
        }
        let Some(cell) = frame.slots.get(i) else {
            return expr_err("bad binding");
        };
        let expr = {
            let Ok(mut slot) = cell.try_borrow_mut() else {
                return expr_err("A cyclic reference was encountered during evaluation.");
            };
            if let Slot::Kept(k) = &*slot {
                let k = std::sync::Arc::clone(k);
                *slot = Slot::Busy;
                drop(slot);
                return self.unkeep(frame, i, &k);
            }
            match &*slot {
                Slot::Kept(_) => return expr_err("A cyclic reference was encountered during evaluation."),
                Slot::Done(v, carried) => {
                    if *carried != 0
                        && let Some(f) = self.firewall.as_mut()
                    {
                        f.inherit(*carried);
                    }
                    let v = v.clone();
                    drop(slot);
                    return self.resolve(v)?.check();
                }
                Slot::Busy => return expr_err("A cyclic reference was encountered during evaluation."),
                Slot::Pending(e) => {
                    let e = e.clone();
                    *slot = Slot::Busy;
                    e
                }
            }
        };
        // each binding is a step of the privacy firewall; a shared binding is a query
        if let Some(f) = self.firewall.as_mut()
            && let Some(name) = frame.names.get(i)
        {
            let shared = self.globals.as_ref().is_some_and(|g| Rc::ptr_eq(g, frame));
            f.enter(shared.then_some(name), name);
        }
        self.note_step(frame, i);
        let (expr, env) = Self::initializer(frame, i, &expr);
        let r = self.eval_whole(expr, &env);
        let carried = self.firewall.as_mut().map_or(0, |f| f.leave());
        let stored = Value::store(r)?;
        if let Ok(mut slot) = cell.try_borrow_mut() {
            *slot = Slot::Done(stored.clone(), carried);
        }
        stored.check()
    }

    /// A list or record just made, the metadata of its items beside it (`described`).
    fn gather(&self, made: Value) -> Value {
        if self.describes { made.gathered() } else { made }
    }

    /// Binding `i` of `frame`'s initializer `expr`, and the scope it is evaluated in: the
    /// frame, or for [`Expr::HidesOwnName`] a scope over it that hides binding `i` from plain
    /// references (the M specification's exclusive identifier references).
    fn initializer<'e>(frame: &Rc<Frame>, i: usize, expr: &'e Expr) -> (&'e Expr, Env) {
        match expr {
            Expr::HidesOwnName(inner) => {
                let hiding = Frame {
                    names: Vec::new(),
                    slots: Vec::new(),
                    parent: Some(Rc::clone(frame)),
                    sealed: false,
                    hides: Some(i),
                };
                (inner, Some(Rc::new(hiding)))
            }
            e => (e, Some(Rc::clone(frame))),
        }
    }

    /// The binding a reference to `name` from `env` reaches among the enclosing scopes (`@name`
    /// when `inclusive`, which sees a binding being initialized): `Err(true)` when the search
    /// stopped at Expression.Evaluate's environment, `Err(false)` when no scope binds it.
    fn bound(env: &Env, name: &str, inclusive: bool) -> Result<(Rc<Frame>, usize), bool> {
        let mut cur = env.clone();
        let mut hidden = None;
        while let Some(f) = cur {
            if let Some(i) = f.names.iter().position(|n| &**n == name)
                && (inclusive || hidden != Some(i))
            {
                return Ok((f, i));
            }
            if f.sealed {
                return Err(true);
            }
            hidden = f.hides;
            cur = f.parent.clone();
        }
        Err(false)
    }

    /// The steps counted so far, for [`Interp::set_counted`].
    pub(crate) fn counted(&self) -> u64 {
        self.steps
    }

    /// Counts `steps` in all: for work whose result is thrown away and which is done again another way,
    /// counted once.
    pub(crate) fn set_counted(&mut self, steps: u64) {
        self.steps = steps;
    }

    /// The value of the name `name` where it is bound, or of the library, when it is evaluated already.
    pub(crate) fn known(&self, env: &Env, name: &str) -> Option<Value> {
        let shared = |g: &Rc<Frame>| Some((Rc::clone(g), g.names.iter().position(|n| &**n == name)?));
        let at = match Self::bound(env, name, true) {
            Ok(at) => Some(at),
            Err(_) => self.globals.as_ref().and_then(shared),
        };
        match at {
            Some((f, i)) => match &*f.slots.get(i)?.try_borrow().ok()? {
                Slot::Done(v, _) => Some(v.clone()),
                _ => None,
            },
            None => self
                .lib
                .get(name)
                .map(|b| Value::Function(Rc::new(Func::Builtin(b)))),
        }
    }

    /// Whether the value of the name `name`, evaluated already, has metadata, or an item of it.
    pub(crate) fn is_described(&self, env: &Env, name: &str) -> bool {
        matches!(self.known(env, name), Some(Value::Described(_)))
    }

    fn lookup(&mut self, env: &Env, name: &str, inclusive: bool) -> Res<Value> {
        match Self::bound(env, name, inclusive) {
            Ok((f, i)) => return self.force(&f, i),
            Err(true) if !name.starts_with('#') => return shared::not_in_environment(name),
            Err(_) => {}
        }
        // a query may be named `#shared` too, read as `#"#shared"`
        if let Some(g) = self.globals.clone()
            && let Some(i) = g.names.iter().position(|n| &**n == name)
        {
            return self.force(&g, i);
        }
        match name {
            "#shared" => return self.shared_record(),
            "#sections" => return self.sections_record(),
            _ => {}
        }
        if let Some(v) = lib::constant(name, self) {
            return Ok(v);
        }
        if let Some(b) = self.lib.get(name) {
            return Ok(Value::Function(Rc::new(Func::Builtin(b))));
        }
        if self.connector(name).is_some() {
            return Ok(Value::Function(Rc::new(Func::Connector(Rc::from(name)))));
        }
        if name.contains('.')
            && let Some(what) = lib::files::external(name)
        {
            return fatal(lib::files::external_error(name, what));
        }
        if name.contains('.') || name.starts_with('#') {
            unsupported(format!("M function `{name}` is not supported by bicraft"))
        } else {
            // Power BI Desktop 2.160.1233.0: a name nothing binds is an Expression.Error raised
            // where it is read, so `try` catches it and a step that never reads it is fine
            // (docs/formats/data-sources.md, *Names and scopes in Power BI Desktop*)
            expr_err(format!(
                "The import {name} matches no exports. Did you miss a module reference?"
            ))
        }
    }

    /// The value of `e` without its metadata: what an operator reads.
    pub fn eval(&mut self, e: &Expr, env: &Env) -> Res<Value> {
        // written where the caller reads it, not moved: every expression passes here
        let mut r = self.eval_whole(e, env);
        if self.describes {
            bare_result(&mut r);
        }
        r
    }

    /// The value of `e` with its metadata (`described`): where it is only passed on.
    #[inline]
    pub(crate) fn eval_whole(&mut self, e: &Expr, env: &Env) -> Res<Value> {
        self.enter()?;
        let r = self.eval_inner(e, env);
        self.depth = self.depth.saturating_sub(1);
        // a query read through `#shared` or `#sections` (`Record.Field(#shared, "Q")`)
        match r {
            Ok(v @ Value::QueryRef(_)) => self.resolve(v),
            r => r,
        }
    }

    fn eval_inner(&mut self, e: &Expr, env: &Env) -> Res<Value> {
        self.tick(1)?;
        match e {
            Expr::Const(v) => Ok(v.clone()),
            Expr::Ident(name) => self.lookup(env, name, false),
            Expr::Inclusive(name) => self.lookup(env, name, true),
            // a binding's own initializer is evaluated by `force`; anywhere else it is its value
            Expr::HidesOwnName(e) => self.eval_whole(e, env),
            Expr::Let(bindings, body) => {
                let frame = self.lazy_frame(bindings, env);
                self.eval_whole(body, &Some(frame))
            }
            Expr::If(c, t, f) => match self.eval(c, env)? {
                Value::Logical(true) => self.eval_whole(t, env),
                Value::Logical(false) => self.eval_whole(f, env),
                v => lib::conv_err(&v, "Logical"),
            },
            Expr::Func(params, body) => Ok(Value::Function(Rc::new(Func::Closure {
                params: params.clone(),
                body: body.clone(),
                env: env.clone(),
            }))),
            Expr::Call(f, args) => {
                let f = self.eval(f, env)?;
                if self.prefix_ok()
                    && let Some(n) = Self::literal_count(&f, args)
                    && let Some(t) = args.first()
                {
                    let (t, _) = self.eval_first_rows(t, env, n)?;
                    let count = match args.get(1) {
                        Some(Expr::Const(c)) => c.clone(),
                        _ => Value::num(n as f64),
                    };
                    return self.call(&f, vec![t, count]);
                }
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval_whole(a, env)?);
                }
                self.call_whole(&f, vals)
            }
            Expr::Field(target, name, opt) => {
                let v = self.eval_whole(target, env)?;
                if !v.has_described_items() {
                    return self.field(v.plain(), name, *opt);
                }
                self.described_field(&v, name, *opt)
            }
            Expr::Project(target, names, opt) => {
                let v = self.eval_whole(target, env)?;
                if !v.has_described_items() {
                    return self.project(v.plain(), names, *opt);
                }
                self.described_project(&v, names, *opt)
            }
            Expr::Item(target, index, opt) => {
                let v = self.eval_whole(target, env)?;
                let i = self.eval(index, env)?;
                if !v.has_described_items() {
                    return self.item(v.plain(), &i, *opt);
                }
                self.described_item(&v, &i, *opt)
            }
            Expr::List(items) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    match it {
                        ListItem::One(e) => {
                            let v = self.eval_whole(e, env);
                            out.push(Value::store(v)?);
                        }
                        ListItem::Range(a, b) => {
                            let a = self.eval(a, env)?;
                            let b = self.eval(b, env)?;
                            self.range(&a, &b, &mut out)?;
                        }
                    }
                    self.check_rows(out.len())?;
                }
                Ok(self.gather(Value::list(out)))
            }
            Expr::Record(fields) => {
                let frame = self.lazy_frame(fields, env);
                let mut values = Vec::with_capacity(fields.len());
                for i in 0..fields.len() {
                    let v = self.force(&frame, i);
                    values.push(Value::store(v)?);
                }
                let names: Vec<Rc<str>> = fields.iter().map(|(n, _)| n.clone()).collect();
                let mut seen: HashSet<&str> = HashSet::with_capacity(names.len());
                for n in &names {
                    if !seen.insert(n) {
                        return expr_err(format!("The field '{n}' already exists in the record."));
                    }
                }
                Ok(self.gather(Value::Record(Rc::new(Record {
                    names: Rc::new(names),
                    view_error: false,
                    ty: None,
                    values: values.into(),
                }))))
            }
            Expr::Unary(op, x) => {
                let v = self.eval(x, env)?;
                self.unary(*op, v)
            }
            Expr::Binary(BinOp::And, a, b) => {
                let a = self.eval(a, env)?;
                match a {
                    Value::Logical(false) => Ok(Value::Logical(false)),
                    Value::Logical(true) | Value::Null => {
                        let b = self.eval(b, env)?;
                        match (a, b) {
                            (_, Value::Logical(false)) => Ok(Value::Logical(false)),
                            (Value::Logical(true), Value::Logical(true)) => Ok(Value::Logical(true)),
                            (_, Value::Logical(_) | Value::Null) => Ok(Value::Null),
                            (_, b) => lib::conv_err(&b, "Logical"),
                        }
                    }
                    a => lib::conv_err(&a, "Logical"),
                }
            }
            Expr::Binary(BinOp::Or, a, b) => {
                let a = self.eval(a, env)?;
                match a {
                    Value::Logical(true) => Ok(Value::Logical(true)),
                    Value::Logical(false) | Value::Null => {
                        let b = self.eval(b, env)?;
                        match (a, b) {
                            (_, Value::Logical(true)) => Ok(Value::Logical(true)),
                            (Value::Logical(false), Value::Logical(false)) => Ok(Value::Logical(false)),
                            (_, Value::Logical(_) | Value::Null) => Ok(Value::Null),
                            (_, b) => lib::conv_err(&b, "Logical"),
                        }
                    }
                    a => lib::conv_err(&a, "Logical"),
                }
            }
            Expr::Binary(BinOp::Coalesce, a, b) => match self.eval(a, env).and_then(|v| self.read(v))? {
                Value::Null => self.eval(b, env),
                v => Ok(v),
            },
            // the items of joined lists and records are the operands': they keep their metadata
            Expr::Binary(BinOp::Concat, a, b) => {
                let a = self.eval_whole(a, env)?;
                let b = self.eval_whole(b, env)?;
                if !self.describes {
                    return self.binary(BinOp::Concat, a, b);
                }
                self.binary(BinOp::Concat, a.woven(), b.woven())
                    .map(Value::gathered)
            }
            Expr::Binary(op, a, b) => {
                let a = self.eval(a, env)?;
                let b = self.eval(b, env)?;
                self.binary(*op, a, b)
            }
            Expr::Is(x, t) => {
                let v = self.eval(x, env)?;
                let t = self.eval_type(t, env)?;
                Ok(Value::Logical(conforms(&v, &t)))
            }
            Expr::As(x, t) => {
                let v = self.eval(x, env)?;
                let t = self.eval_type(t, env)?;
                if conforms(&v, &t) {
                    Ok(v)
                } else {
                    lib::conv_err(&v, lib::kind_title(t.kind))
                }
            }
            Expr::Meta(x, m) => {
                let v = self.eval_whole(x, env)?;
                let m = self.eval_whole(m, env)?;
                self.describe(v, &m)
            }
            Expr::Type(t) => Ok(Value::type_part(self.eval_type(t, env)?).bare()),
            Expr::Error(x) => {
                let v = self.eval(x, env)?;
                Err(Flow::Err(Rc::new(self.error_from_value(v)?)))
            }
            Expr::Try(x, handler) => {
                // a lazy table is read here, so `try` catches the error of reading it
                let r = match self.eval_whole(x, env) {
                    Ok(v) => match v.plain() {
                        Value::Lazy(l) => l.force(self).map(|t| Value::Table(t).with_metadata(v.metadata())),
                        // and deflated data of a file is unpacked here
                        Value::Binary(b)
                            if b.unread()
                                .is_some_and(|f| f.packings().contains(&Packing::Deflate)) =>
                        {
                            b.get().map(|_| v)
                        }
                        _ => Ok(v),
                    },
                    r => r,
                };
                match (r, handler) {
                    (Err(Flow::Fatal(f)), _) => Err(Flow::Fatal(f)),
                    (Ok(v), Handler::None) => {
                        Ok(Value::record(vec![("HasError", Value::Logical(false)), ("Value", v)]).gathered())
                    }
                    (Ok(v), _) => Ok(v),
                    (Err(Flow::Err(e)), Handler::None) => Ok(Value::record(vec![
                        ("HasError", Value::Logical(true)),
                        ("Error", error_record(&e)),
                    ])),
                    (Err(Flow::Err(_)), Handler::Otherwise(o)) => self.eval_whole(o, env),
                    (Err(Flow::Err(e)), Handler::Catch(params, body)) => {
                        let f = Value::Function(Rc::new(Func::Closure {
                            params: params.clone(),
                            body: body.clone(),
                            env: env.clone(),
                        }));
                        let args = if params.is_empty() {
                            vec![]
                        } else {
                            vec![error_record(&e)]
                        };
                        self.call_whole(&f, args)
                    }
                }
            }
            Expr::NotImplemented => expr_err("Not Implemented"),
            Expr::StepCycle => fatal(Error::Evaluation {
                reason: "Expression.Error".into(),
                message: "A cyclic reference was encountered during evaluation.".into(),
            }),
        }
    }

    /// [`Interp::field`] of a value whose items have metadata (`described`), the field's kept. These
    /// are apart from `eval_inner`, whose frame every nested expression pays for.
    #[cold]
    fn described_field(&mut self, v: &Value, name: &str, opt: bool) -> Res<Value> {
        let got = self.field(v.plain(), name, opt)?;
        Ok(match v.plain() {
            Value::Record(r) => v.described_item(r.index(name), got),
            // the column's cells, row by row
            Value::Table(t) => {
                let (width, column) = (t.columns.len().max(1), t.index(name));
                v.described_items(got, |at| (Some(at % width) == column).then_some(at / width))
            }
            _ => got,
        })
    }

    /// [`Interp::project`] of a value whose items have metadata, that of the kept ones with them.
    #[cold]
    fn described_project(&mut self, v: &Value, names: &[Rc<str>], opt: bool) -> Res<Value> {
        let got = self.project(v.plain(), names, opt)?;
        Ok(match v.plain() {
            Value::Record(r) => v.described_items(got, |at| {
                let name = r.names.get(at)?;
                names.iter().position(|n| n == name)
            }),
            Value::Table(t) => {
                let width = t.columns.len().max(1);
                v.described_items(got, |at| {
                    let name = &t.columns.get(at % width)?.name;
                    let column = names.iter().position(|n| n == name)?;
                    Some((at / width) * names.len() + column)
                })
            }
            _ => got,
        })
    }

    /// [`Interp::item`] of a value whose items have metadata, the item's kept.
    #[cold]
    fn described_item(&mut self, v: &Value, i: &Value, opt: bool) -> Res<Value> {
        let got = self.item(v.plain(), i, opt)?;
        Ok(match (v.plain(), i) {
            (Value::List(_), Value::Number(n)) => v.described_item(index_of(n.f())?, got),
            (Value::Table(t), i) => {
                let row = match i {
                    Value::Number(n) => index_of(n.f())?,
                    Value::Record(key) => self.row_of_key(t, key)?,
                    _ => None,
                };
                let width = t.columns.len().max(1);
                v.described_items(got, |at| (Some(at / width) == row).then_some(at % width))
            }
            _ => got,
        })
    }

    /// `v meta m`: the value with `m` merged into the metadata it has.
    #[cold]
    fn describe(&mut self, v: Value, m: &Value) -> Res<Value> {
        if !matches!(m.plain(), Value::Record(_)) {
            return lib::conv_err(m.plain(), "Record");
        }
        self.describes = true;
        let merged = self.binary(BinOp::Concat, v.metadata().woven(), m.woven())?;
        Ok(v.with_metadata(merged.gathered()))
    }

    fn error_from_value(&mut self, v: Value) -> Res<MError> {
        match v {
            Value::Text(t) => Ok(MError {
                reason: "Expression.Error".into(),
                message: t.to_string(),
                detail: Value::Null,
                parameters: Value::Null,
                code: Value::Null,
                view: false,
                file: None,
                described: false,
            }),
            Value::Record(r) => {
                let text = |v: Option<&Value>| match v {
                    Some(Value::Text(t)) => Some(t.to_string()),
                    _ => None,
                };
                Ok(MError {
                    reason: text(r.get("Reason")).unwrap_or_else(|| "Expression.Error".into()),
                    message: text(r.get("Message")).unwrap_or_default(),
                    detail: r.get("Detail").cloned().unwrap_or(Value::Null),
                    parameters: r.get("Message.Parameters").cloned().unwrap_or(Value::Null),
                    code: r.get("ErrorCode").cloned().unwrap_or(Value::Null),
                    view: r.view_error,
                    file: None,
                    described: r.index("Message.Format").is_some(),
                })
            }
            other => lib::conv_err(&other, "Record"),
        }
    }

    pub fn eval_type(&mut self, t: &TypeExpr, env: &Env) -> Res<MType> {
        self.enter()?;
        let r = self.eval_type_inner(t, env);
        self.depth = self.depth.saturating_sub(1);
        r
    }

    fn eval_type_inner(&mut self, t: &TypeExpr, env: &Env) -> Res<MType> {
        Ok(match t {
            TypeExpr::Prim(t) => t.clone(),
            TypeExpr::Nullable(t) => self.eval_type(t, env)?.nullable(),
            TypeExpr::List(t) => {
                let item = self.eval_type(t, env)?;
                MType::prim(Kind::List).with_ext(|e| e.item = Some(item))
            }
            TypeExpr::Record(fields, open) => {
                let mut out = Vec::with_capacity(fields.len());
                let mut optional = Vec::new();
                for (n, t, opt) in fields {
                    out.push((n.clone(), self.eval_type(t, env)?));
                    if *opt {
                        optional.push(n.clone());
                    }
                }
                let t = MType {
                    fields: Some(Rc::new(out.into())),
                    ..MType::prim(Kind::Record)
                };
                if optional.is_empty() && !open {
                    t
                } else {
                    t.with_ext(|e| {
                        e.optional = optional;
                        e.open = *open;
                    })
                }
            }
            TypeExpr::Table(row) => {
                let row = self.eval_type(row, env)?;
                match (row.kind, row.fields) {
                    (Kind::Record, Some(f)) => MType::table(f.to_vec()),
                    (Kind::Table, Some(f)) => MType::table(f.to_vec()),
                    _ => return expr_err("A table type needs a record type for its rows."),
                }
            }
            TypeExpr::Function(params, returns) => {
                let params = self.eval_type(params, env)?;
                let optional = params.ext().optional;
                let named = params.fields.as_deref().into_iter().flatten();
                MType::function(super::value::FnSig {
                    params: named
                        .map(|(n, t)| (n.clone(), t.clone(), optional.contains(n)))
                        .collect(),
                    returns: self.eval_type(returns, env)?,
                })
            }
            // (`type table [A = (type text meta [a = 1])]`)
            TypeExpr::Expr(e) => {
                let v = self.eval_whole(e, env)?;
                match v.as_type_part() {
                    Some(t) => t,
                    None => return lib::conv_err(v.plain(), "Type"),
                }
            }
        })
    }

    /// Invokes a function value; its result without its metadata.
    pub fn call(&mut self, f: &Value, args: Vec<Value>) -> Res<Value> {
        let mut r = self.call_whole(f, args);
        if self.describes {
            bare_result(&mut r);
        }
        r
    }

    /// Invokes a function value; its result with its metadata (`described`).
    #[inline]
    pub(crate) fn call_whole(&mut self, f: &Value, args: Vec<Value>) -> Res<Value> {
        let Value::Function(func) = f.plain() else {
            return lib::conv_err(f.plain(), "Function");
        };
        self.enter()?;
        let r = self.call_inner(func, args);
        self.depth = self.depth.saturating_sub(1);
        r
    }

    /// Leaves in `args` what `meta` gives a library function of their metadata; the argument whose
    /// items' the table it makes will have ([`Meta::Rows`]).
    #[cold]
    fn give(meta: Meta, args: &mut [Value]) -> Option<Value> {
        let mut rows = None;
        for (i, a) in args.iter_mut().enumerate() {
            if let Value::Described(_) = a {
                let v = match meta {
                    Meta::Whole => continue,
                    Meta::Items(passed) if passed.contains(&i) => continue,
                    Meta::Items(_) => a.woven(),
                    Meta::First(passed) if passed.contains(&i) => continue,
                    Meta::First(_) if i == 0 => a.woven(),
                    Meta::Given if a.given_type().is_some() => continue,
                    Meta::Cells if i == 0 => a.own_dropped(),
                    Meta::Nested if i == 0 => a.woven_twice(),
                    _ => a.plain().clone(),
                };
                let whole = std::mem::replace(a, v);
                if meta == Meta::Rows(i) {
                    rows = Some(whole);
                }
            }
        }
        rows
    }

    fn call_inner(&mut self, func: &Func, mut args: Vec<Value>) -> Res<Value> {
        self.tick(1)?;
        // a library function called back with a query read through `#shared` (`List.Transform`
        // over its values): the function gets the query's value. A connector's deferred record (an
        // OData navigation column) is read for a library function; a closure gets it unread, read
        // where its body uses it as a record (`[Name]`, an operator, a library call), so a step
        // that only tests its type (`v is record`) sends no request
        let closure = matches!(func, Func::Closure { .. });
        let unread =
            |v: &Value| matches!(v, Value::QueryRef(_)) || (!closure && matches!(v, Value::Deferred(_)));
        let mut described = None;
        if args.iter().any(unread) {
            for a in &mut args {
                if unread(a) {
                    let r = match std::mem::replace(a, Value::Null) {
                        v @ Value::QueryRef(_) => self.resolve(v),
                        v => self.read(v),
                    };
                    *a = Value::store(r)?;
                }
            }
        }
        if self.describes {
            described = match func {
                Func::Closure { .. } | Func::Library(_) => None,
                Func::Builtin(b) => Self::give(b.meta, &mut args),
                _ => Self::give(Meta::Dropped, &mut args),
            };
        }
        match func {
            Func::Closure { params, body, env } => {
                let required = params.iter().filter(|p| !p.optional).count();
                if args.len() < required || args.len() > params.len() {
                    return expr_err(format!(
                        "{} arguments were passed to a function which expects {}.",
                        args.len(),
                        arity_text(required, params.len())
                    ));
                }
                args.resize(params.len(), Value::Null);
                for (p, v) in params.iter().zip(&args) {
                    if let Some(t) = &p.ty
                        && !(matches!(v, Value::Error(_))
                            || (p.optional && v.plain().is_null())
                            || conforms(v, t))
                    {
                        return lib::conv_err(v.plain(), lib::kind_title(t.kind));
                    }
                }
                let names = params.iter().map(|p: &Param| p.name.clone()).collect();
                let frame = Rc::new(Frame::of_values(names, args, env.clone()));
                self.eval_whole(body, &Some(frame))
            }
            Func::Builtin(b) => {
                if args.len() < b.min || args.len() > b.max {
                    return expr_err(format!(
                        "{} arguments were passed to {}, which expects {}.",
                        args.len(),
                        b.name,
                        arity_text(b.min, b.max)
                    ));
                }
                args.resize(b.max, Value::Null);
                if super::remote::has_remote(b.name, &args) {
                    if let Some(v) = super::remote::fold(self, b.name, &args)? {
                        return Ok(v);
                    }
                    super::remote::force_args(self, &mut args)?;
                }
                lib::check_args(b, &args)?;
                let mut made = (b.f)(self, &args);
                // (a function it called may have been the first to describe a value)
                if self.describes
                    && let Ok(v) = &mut made
                {
                    let plain = std::mem::replace(v, Value::Null);
                    *v = match (&described, b.meta) {
                        (Some(rows), _) => Value::describing_cells_of(rows, plain),
                        (None, Meta::Items(_) | Meta::First(_) | Meta::Nested | Meta::Cells) => {
                            plain.gathered()
                        }
                        _ => plain,
                    };
                }
                made
            }
            Func::Native(n) => {
                super::remote::force_args(self, &mut args)?;
                lib::call_native(self, n, args)
            }
            Func::Connector(name) => super::remote::open(self, name, &args),
            Func::Library(name) => {
                let f = self.lookup(&None, name, false)?;
                if let Value::Function(g) = &f
                    && let Func::Library(_) = &**g
                {
                    return unsupported(format!("M function `{name}` is not supported by bicraft"));
                }
                self.call_whole(&f, args)
            }
        }
    }

    /// Number of parameters a function value takes (for `Table.Sort` comparers and the like).
    pub fn arity(f: &Value) -> usize {
        match f {
            Value::Function(func) => match &**func {
                Func::Closure { params, .. } => params.len(),
                Func::Builtin(b) => b.max,
                Func::Native(super::value::Native::Comparer { .. }) => 2,
                Func::Native(
                    super::value::Native::Typed(t, _) | super::value::Native::ScalarVector(t, _),
                ) => t.ext().sig.map_or(0, |s| s.params.len()),
                Func::Native(super::value::Native::Remote(f)) => f.ty.ext().sig.map_or(0, |s| s.params.len()),
                Func::Native(_) => 1,
                Func::Connector(_) => 3,
                Func::Library(_) => 0,
            },
            _ => 0,
        }
    }

    pub fn field(&mut self, v: &Value, name: &str, opt: bool) -> Res<Value> {
        if let Value::Remote(_) | Value::Lazy(_) = v {
            let t = super::remote::force_value(self, v.clone())?;
            return self.field(&t, name, opt);
        }
        if let Value::Deferred(d) = v {
            let r = d.force(self)?;
            return self.field(&r, name, opt);
        }
        match v {
            Value::Record(r) => match r.get(name) {
                Some(v) => v.clone().check(),
                None if opt => Ok(Value::Null),
                None => missing_field(name, v),
            },
            Value::Table(t) => match t.index(name) {
                Some(i) => {
                    self.tick(t.rows.len() as u64)?;
                    Ok(Value::list(
                        (0..t.rows.len()).map(|r| t.rows.value(r, i)).collect(),
                    ))
                }
                None if opt => Ok(Value::Null),
                None => missing_column(name),
            },
            other => no_fields(other, Value::text(name)),
        }
    }

    fn project(&mut self, v: &Value, names: &[Rc<str>], opt: bool) -> Res<Value> {
        if let Value::Remote(_) | Value::Lazy(_) = v {
            let t = super::remote::force_value(self, v.clone())?;
            return self.project(&t, names, opt);
        }
        if let Value::Deferred(d) = v {
            let r = d.force(self)?;
            return self.project(&r, names, opt);
        }
        match v {
            Value::Record(r) => {
                let mut out = Vec::with_capacity(names.len());
                for n in names {
                    match r.get(n) {
                        Some(v) => out.push((n.clone(), v.clone())),
                        None if opt => out.push((n.clone(), Value::Null)),
                        None => return missing_field(n, v),
                    }
                }
                Ok(Value::Record(Rc::new(Record::new(out))))
            }
            Value::Table(t) => {
                let names: Vec<Value> = names.iter().map(|n| Value::Text(n.clone())).collect();
                let missing = if opt { 2.0 } else { 0.0 };
                lib::table::select_columns(self, t, &Value::list(names), &Value::num(missing))
            }
            other => no_fields(
                other,
                Value::list(names.iter().map(|n| Value::Text(n.clone())).collect()),
            ),
        }
    }

    pub fn item(&mut self, v: &Value, i: &Value, opt: bool) -> Res<Value> {
        if let Value::Remote(r) = v {
            if let Value::Record(key) = i
                && let Some(row) = super::remote::lookup(self, r, key)?
            {
                return Ok(row);
            }
            let t = Value::Table(super::remote::force(self, r)?);
            return self.item(&t, i, opt);
        }
        if let Value::Lazy(l) = v {
            let t = Value::Table(l.force(self)?);
            return self.item(&t, i, opt);
        }
        match (v, i) {
            (Value::List(l), Value::Number(n)) => {
                let idx = index_of(n.f())?;
                match idx.and_then(|k| l.get(k)) {
                    Some(v) => v.clone().check(),
                    None if opt => Ok(Value::Null),
                    None => not_enough(v),
                }
            }
            (Value::Table(t), Value::Number(n)) => {
                let idx = index_of(n.f())?;
                match idx.filter(|k| *k < t.rows.len()) {
                    Some(k) => Ok(row_record(t, &t.rows.row(k))),
                    None if opt => Ok(Value::Null),
                    None => not_enough(v),
                }
            }
            (Value::Table(t), Value::Record(key)) => match self.row_of_key(t, key)? {
                Some(k) => Ok(row_record(t, &t.rows.row(k))),
                None if opt => Ok(Value::Null),
                None => {
                    let detail = Value::record(vec![("Key", i.clone()), ("Table", v.clone())]);
                    let message = "The key didn't match any rows in the table.";
                    err_about("Expression.Error", message, detail)
                }
            },
            (a, b) => expr_err(format!(
                "We cannot apply operator {{}} to types {} and {}.",
                lib::kind_title(a.kind()),
                lib::kind_title(b.kind())
            )),
        }
    }

    /// The row of `t` whose cells are the fields of `key`; `None` when there is none, an error when
    /// there are several.
    fn row_of_key(&mut self, t: &Table, key: &Record) -> Res<Option<usize>> {
        let mut cols = Vec::with_capacity(key.names.len());
        for n in key.names.iter() {
            match t.index(n) {
                Some(c) => cols.push(c),
                None => return missing_column(n),
            }
        }
        // the column whose value the fewest rows have
        let mut few = None;
        for (c, v) in cols.iter().zip(&key.values) {
            let Some(rows) = self.rows_equal(t, *c, v)? else {
                few = None;
                break;
            };
            if few.as_ref().is_none_or(|f: &Cow<'_, [u32]>| rows.len() < f.len()) {
                few = Some(rows);
            }
        }
        if let Some(rows) = few {
            self.tick((rows.len() as u64).saturating_add(1))?;
            let is = |row: usize| {
                let mut on = cols.iter().zip(&key.values);
                on.all(|(c, v)| values_equal(&t.rows.value(row, *c), v))
            };
            let mut hits = rows.iter().map(|&row| row as usize).filter(|&row| is(row));
            let hit = hits.next();
            if hits.next().is_some() {
                return matched_twice(t, key);
            }
            return Ok(hit);
        }
        let mut hit = None;
        for (i, r) in t.rows.iter().enumerate() {
            self.tick(1)?;
            let matches = cols
                .iter()
                .zip(key.values.iter())
                .all(|(c, kv)| r.get(*c).is_some_and(|cell| values_equal(cell, kv)));
            if matches && hit.replace(i).is_some() {
                return matched_twice(t, key);
            }
        }
        Ok(hit)
    }

    fn range(&mut self, a: &Value, b: &Value, out: &mut Vec<Value>) -> Res<()> {
        // A range of single characters (`{"a".."z"}`, as in Learn's `Text.Select` example).
        if let (Value::Text(x), Value::Text(y)) = (a, b) {
            let one = |t: &str| {
                let mut it = t.chars();
                it.next().filter(|_| it.next().is_none())
            };
            let (Some(x), Some(y)) = (one(x), one(y)) else {
                return expr_err("A list range of texts needs single characters.");
            };
            let n = (u32::from(y).saturating_sub(u32::from(x)) as usize).saturating_add(1);
            if y < x {
                return Ok(());
            }
            self.check_rows(out.len().saturating_add(n))?;
            self.tick(n as u64)?;
            out.extend((x..=y).map(|c| Value::text(c.to_string())));
            return Ok(());
        }
        let (Value::Number(a), Value::Number(b)) = (a, b) else {
            return expr_err("A list range needs whole numbers.");
        };
        let (Some(a), Some(b)) = (whole(a.f()), whole(b.f())) else {
            return expr_err("A list range needs whole numbers.");
        };
        if b < a {
            return Ok(());
        }
        let n = usize::try_from(b.saturating_sub(a).saturating_add(1)).unwrap_or(usize::MAX);
        self.check_rows(out.len().saturating_add(n))?;
        self.tick(n as u64)?;
        let mut k = a;
        while k <= b {
            out.push(Value::Number(Num::int(i128::from(k))));
            k += 1;
        }
        Ok(())
    }

    fn unary(&mut self, op: UnOp, v: Value) -> Res<Value> {
        match (op, v) {
            (_, Value::Null) => Ok(Value::Null),
            (UnOp::Plus, v @ (Value::Number(_) | Value::Duration(_))) => Ok(v),
            // Negation keeps a decimal a decimal.
            (UnOp::Neg, Value::Number(n)) => Ok(Value::Number(n.neg())),
            (UnOp::Neg, Value::Duration(d)) => Ok(Value::Duration(d.saturating_neg())),
            (UnOp::Not, Value::Logical(b)) => Ok(Value::Logical(!b)),
            (UnOp::Not, v) => expr_err(format!(
                "We cannot apply operator not to type {}.",
                lib::kind_title(v.kind())
            )),
            (op, v) => {
                let sign = if op == UnOp::Neg { "-" } else { "+" };
                let message = format!(
                    "We cannot apply operator {sign} to type {}.",
                    lib::kind_title(v.kind())
                );
                let detail = Value::record(vec![
                    ("Operator", Value::text(sign)),
                    ("Value", v.plain().clone()),
                ]);
                err_about("Expression.Error", message, detail)
            }
        }
    }

    pub(crate) fn op_error<T>(&self, op: &str, a: &Value, b: &Value) -> Res<T> {
        let message = format!(
            "We cannot apply operator {op} to types {} and {}.",
            lib::kind_title(a.kind()),
            lib::kind_title(b.kind())
        );
        let detail = Value::record(vec![
            ("Operator", Value::text(op)),
            ("Left", a.clone()),
            ("Right", b.clone()),
        ]);
        err_about("Expression.Error", message, detail)
    }

    pub fn binary(&mut self, op: BinOp, a: Value, b: Value) -> Res<Value> {
        use Value as V;
        let a = super::remote::force_value(self, a).and_then(|v| self.read(v))?;
        let b = super::remote::force_value(self, b).and_then(|v| self.read(v))?;
        let sym = match op {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Concat => "&",
            BinOp::Eq => "=",
            BinOp::Ne => "<>",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "and",
            BinOp::Or => "or",
            BinOp::Coalesce => "??",
        };
        match op {
            BinOp::Eq => return Ok(V::Logical(values_equal(&a, &b))),
            BinOp::Ne => return Ok(V::Logical(!values_equal(&a, &b))),
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                if a.is_null() || b.is_null() {
                    return Ok(V::Null);
                }
                if let (V::Number(x), V::Number(y)) = (&a, &b)
                    && (x.f().is_nan() || y.f().is_nan())
                {
                    return Ok(V::Logical(false));
                }
                let Some(o) = compare_same(&a, &b) else {
                    return self.op_error(sym, &a, &b);
                };
                return Ok(V::Logical(match op {
                    BinOp::Lt => o == Ordering::Less,
                    BinOp::Le => o != Ordering::Greater,
                    BinOp::Gt => o == Ordering::Greater,
                    _ => o != Ordering::Less,
                }));
            }
            _ => {}
        }
        if a.is_null() || b.is_null() {
            // Operators propagate null; `&` on lists/records with null is an error in M,
            // but null & text is null.
            return Ok(V::Null);
        }
        let r = match (op, &a, &b) {
            // The arithmetic operators compute in double precision (M specification).
            (BinOp::Add, V::Number(x), V::Number(y)) => V::num(x.f() + y.f()),
            (BinOp::Sub, V::Number(x), V::Number(y)) => V::num(x.f() - y.f()),
            (BinOp::Mul, V::Number(x), V::Number(y)) => V::num(x.f() * y.f()),
            (BinOp::Div, V::Number(x), V::Number(y)) => V::num(x.f() / y.f()),
            (BinOp::Concat, V::Text(x), V::Text(y)) => {
                self.check_text(x.len().saturating_add(y.len()))?;
                let mut s = String::with_capacity(x.len() + y.len());
                s.push_str(x);
                s.push_str(y);
                V::text(s)
            }
            (BinOp::Concat, V::List(x), V::List(y)) => {
                self.check_rows(x.len().saturating_add(y.len()))?;
                self.tick((x.len() + y.len()) as u64)?;
                let mut v = Vec::with_capacity(x.len() + y.len());
                v.extend(x.iter().cloned());
                v.extend(y.iter().cloned());
                V::list(v)
            }
            (BinOp::Concat, V::Record(x), V::Record(y)) => {
                let mut fields: Vec<(Rc<str>, Value)> =
                    x.names.iter().cloned().zip(x.values.iter().cloned()).collect();
                for (n, v) in y.names.iter().zip(y.values.iter()) {
                    match fields.iter_mut().find(|(m, _)| m == n) {
                        Some(slot) => slot.1 = v.clone(),
                        None => fields.push((n.clone(), v.clone())),
                    }
                }
                V::Record(Rc::new(Record::new(fields)))
            }
            (BinOp::Concat, V::Table(x), V::Table(y)) => lib::table::combine(self, &[x.clone(), y.clone()])?,
            (BinOp::Concat, V::Date(d), V::Time(t)) => V::DateTime(date_ticks(*d)?.saturating_add(*t)),
            (BinOp::Add, V::Date(d), V::Duration(x)) | (BinOp::Add, V::Duration(x), V::Date(d)) => {
                V::Date(d.saturating_add(x.div_euclid(TICKS_PER_DAY)))
            }
            (BinOp::Sub, V::Date(d), V::Duration(x)) => {
                V::Date(d.saturating_sub(x.div_euclid(TICKS_PER_DAY)))
            }
            (BinOp::Add, V::DateTime(d), V::Duration(x)) | (BinOp::Add, V::Duration(x), V::DateTime(d)) => {
                V::DateTime(d.saturating_add(*x))
            }
            (BinOp::Sub, V::DateTime(d), V::Duration(x)) => V::DateTime(d.saturating_sub(*x)),
            (BinOp::Add, V::DateTimeZone(d, o), V::Duration(x))
            | (BinOp::Add, V::Duration(x), V::DateTimeZone(d, o)) => {
                V::DateTimeZone(d.saturating_add(*x), *o)
            }
            (BinOp::Sub, V::DateTimeZone(d, o), V::Duration(x)) => V::DateTimeZone(d.saturating_sub(*x), *o),
            (BinOp::Add, V::Time(t), V::Duration(x)) | (BinOp::Add, V::Duration(x), V::Time(t)) => {
                V::Time(t.saturating_add(*x).rem_euclid(TICKS_PER_DAY))
            }
            (BinOp::Sub, V::Time(t), V::Duration(x)) => {
                V::Time(t.saturating_sub(*x).rem_euclid(TICKS_PER_DAY))
            }
            (BinOp::Add, V::Duration(x), V::Duration(y)) => duration(x.checked_add(*y))?,
            (BinOp::Sub, V::Duration(x), V::Duration(y)) => duration(x.checked_sub(*y))?,
            (BinOp::Sub, V::Date(x), V::Date(y)) => {
                V::Duration(x.saturating_sub(*y).saturating_mul(TICKS_PER_DAY))
            }
            (BinOp::Sub, V::DateTime(x), V::DateTime(y)) => V::Duration(x.saturating_sub(*y)),
            (BinOp::Sub, V::Time(x), V::Time(y)) => V::Duration(x.saturating_sub(*y)),
            (BinOp::Sub, V::DateTimeZone(x, ox), V::DateTimeZone(y, oy)) => {
                let ux = x.saturating_sub(i64::from(*ox) * TICKS_PER_MINUTE);
                let uy = y.saturating_sub(i64::from(*oy) * TICKS_PER_MINUTE);
                V::Duration(ux.saturating_sub(uy))
            }
            (BinOp::Mul, V::Duration(x), V::Number(n)) | (BinOp::Mul, V::Number(n), V::Duration(x)) => {
                V::Duration(ticks_from_f64(*x as f64 * n.f())?)
            }
            (BinOp::Div, V::Duration(x), V::Number(n)) => V::Duration(ticks_from_f64(*x as f64 / n.f())?),
            (BinOp::Div, V::Duration(x), V::Duration(y)) => V::num(*x as f64 / *y as f64),
            _ => return self.op_error(sym, &a, &b),
        };
        in_range(r)
    }
}

/// The error of fields read in a value that has none.
fn no_fields<T>(v: &Value, key: Value) -> Res<T> {
    let message = format!(
        "We cannot apply field access to the type {}.",
        lib::kind_title(v.kind())
    );
    let detail = Value::record(vec![("Value", v.clone()), ("Key", key)]);
    err_about("Expression.Error", message, detail)
}

/// Drops the metadata of a result ([`Value::bare`]).
#[cold]
fn bare_result(r: &mut Res<Value>) {
    if let Ok(v @ Value::Described(_)) = r {
        *v = std::mem::replace(v, Value::Null).bare();
    }
}

/// OLE day numbers of 0100-01-01, the first day an OLE Automation date holds, and 9999-12-31.
pub(crate) const MIN_DAY: i64 = -657_434;
pub(crate) const MAX_DAY: i64 = 2_958_465;

/// Rejects dates and datetimes outside years 100–9999 (so later arithmetic on
/// them cannot overflow).
pub(crate) fn in_range(v: Value) -> Res<Value> {
    let ok = match &v {
        Value::Date(d) => (MIN_DAY..=MAX_DAY).contains(d),
        Value::DateTime(ms) | Value::DateTimeZone(ms, _) => {
            (MIN_DAY * TICKS_PER_DAY..(MAX_DAY + 1) * TICKS_PER_DAY).contains(ms)
        }
        _ => true,
    };
    if ok {
        Ok(v)
    } else {
        err("Expression.Error", "The resulting date or time is out of range.")
    }
}

pub(crate) fn arity_text(min: usize, max: usize) -> String {
    if min == max {
        format!("{min}")
    } else {
        format!("between {min} and {max}")
    }
}

/// The record `try` shows for an error. One raised from an `Error.Record` also shows
/// `Message.Format` (its message, null without parameters or a code), `Message.Parameters` and
/// `ErrorCode`, as the examples of `Error.Record`'s page do.
pub(crate) fn error_record(e: &MError) -> Value {
    let mut fields = vec![
        ("Reason", Value::text(e.reason.as_str())),
        ("Message", Value::text(e.message.as_str())),
        ("Detail", e.detail.clone()),
    ];
    if e.described {
        let format = if e.parameters.is_null() && e.code.is_null() {
            Value::Null
        } else {
            Value::text(e.message.as_str())
        };
        fields.push(("Message.Format", format));
        fields.push(("Message.Parameters", e.parameters.clone()));
        fields.push(("ErrorCode", e.code.clone()));
    }
    Value::record(fields)
}

pub(crate) fn row_record(t: &Table, row: &[Value]) -> Value {
    Value::Record(Rc::new(Record {
        names: t.names(),
        view_error: false,
        ty: None,
        values: row.to_vec().into(),
    }))
}

fn index_of(n: f64) -> Res<Option<usize>> {
    if n.fract() != 0.0 || n.is_nan() {
        return expr_err("An index must be a whole number.");
    }
    if n < 0.0 {
        return expr_err("An index cannot be negative.");
    }
    Ok(if n < 1e15 { Some(n as usize) } else { None })
}

/// A whole number that fits comfortably in i64.
pub(crate) fn whole(n: f64) -> Option<i64> {
    (n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15).then_some(n as i64)
}

pub(crate) fn ticks_from_f64(x: f64) -> Res<i64> {
    let r = x.round();
    if r.is_finite() && r.abs() < 9.2e18 {
        Ok(r as i64)
    } else {
        err("Expression.Error", "The duration is out of range.")
    }
}

/// A duration of the ticks computed; `None`: more than it holds.
fn duration(ticks: Option<i64>) -> Res<Value> {
    match ticks {
        Some(t) => Ok(Value::Duration(t)),
        None => err("Expression.Error", "The duration is out of range."),
    }
}

pub(crate) fn date_ticks(d: i64) -> Res<i64> {
    d.checked_mul(TICKS_PER_DAY)
        .map_or_else(|| err("Expression.Error", "The date is out of range."), Ok)
}

/// M equality (`=`): structural for lists and records, exact for text.
pub(crate) fn values_equal(a: &Value, b: &Value) -> bool {
    // (the values that hold others wait here: a call for each would fill the stack on lists nested a million deep)
    let mut left = Vec::new();
    let mut at = (a, b);
    loop {
        if !equal_apart(at.0, at.1, &mut left) {
            return false;
        }
        match left.pop() {
            Some(next) => at = next,
            None => return true,
        }
    }
}

/// [`values_equal`] but for the values inside `a` and `b` that hold others: they are added to `left`, to be compared.
fn equal_apart<'v>(a: &'v Value, b: &'v Value, left: &mut Vec<(&'v Value, &'v Value)>) -> bool {
    use Value as V;
    let mut both = |p: &'v Value, q: &'v Value| match (p, q) {
        (V::List(_), V::List(_)) | (V::Record(_), V::Record(_)) | (V::Table(_), V::Table(_)) => {
            left.push((p, q));
            true
        }
        _ => equal_alone(p, q),
    };
    match (a, b) {
        (V::List(x), V::List(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| both(p, q)),
        (V::Record(x), V::Record(y)) => {
            x.names.len() == y.names.len()
                && x.names
                    .iter()
                    .zip(x.values.iter())
                    .all(|(n, v)| y.get(n).is_some_and(|w| both(v, w)))
        }
        (V::Table(x), V::Table(y)) => {
            x.columns.len() == y.columns.len()
                && x.rows.len() == y.rows.len()
                && x.columns
                    .iter()
                    .zip(y.columns.iter())
                    .all(|(p, q)| p.name == q.name)
                && x.rows
                    .iter()
                    .zip(y.rows.iter())
                    .all(|(p, q)| p.iter().zip(q.iter()).all(|(c, d)| both(c, d)))
        }
        _ => equal_alone(a, b),
    }
}

/// [`values_equal`] of values that hold no other.
fn equal_alone(a: &Value, b: &Value) -> bool {
    use Value as V;
    match (a, b) {
        (V::Null, V::Null) => true,
        (V::Logical(x), V::Logical(y)) => x == y,
        // Numbers compare as doubles: 123456789012345678 = 123456789012345679.
        (V::Number(x), V::Number(y)) => x.f() == y.f(),
        (V::Text(x), V::Text(y)) => x == y,
        (V::Date(x), V::Date(y)) | (V::DateTime(x), V::DateTime(y)) => x == y,
        (V::Time(x), V::Time(y)) | (V::Duration(x), V::Duration(y)) => x == y,
        (V::DateTimeZone(x, ox), V::DateTimeZone(y, oy)) => {
            x.saturating_sub(i64::from(*ox) * TICKS_PER_MINUTE)
                == y.saturating_sub(i64::from(*oy) * TICKS_PER_MINUTE)
        }
        (V::Binary(x), V::Binary(y)) => match (x.get(), y.get()) {
            (Ok(p), Ok(q)) => p == q,
            _ => false,
        },
        // a library function equals itself however it was reached (`Text.Upper = #shared[Text.Upper]`)
        (V::Function(x), V::Function(y)) => {
            Rc::ptr_eq(x, y)
                || match (&**x, &**y) {
                    (Func::Builtin(a), Func::Builtin(b)) => std::ptr::eq(*a, *b),
                    (Func::Library(a), Func::Library(b)) | (Func::Connector(a), Func::Connector(b)) => a == b,
                    _ => false,
                }
        }
        (V::Type(x), V::Type(y)) => types_equal(x, y),
        _ => false,
    }
}

/// Type equality as Power BI Desktop 2.160.1233.0 answered it: primitive types are equal when
/// their kind, nullability and facet are (`type text = type text`, `Value.Type(1) =
/// Value.Type(2)`); a function's type equals the type of the same function only
/// (`Value.Type(Text.Upper) = Value.Type(Text.Upper)`, not `Value.Type(Text.Lower)` nor a second
/// function type written the same); other types are never equal (not compared with Desktop).
fn types_equal(a: &MType, b: &MType) -> bool {
    match (&a.ext, &b.ext, &a.fields, &b.fields) {
        (None, None, None, None) => a.kind == b.kind && a.nullable == b.nullable && a.facet == b.facet,
        (Some(x), Some(y), None, None) => {
            a.kind == Kind::Function && b.kind == Kind::Function && x.sig.is_some() && Rc::ptr_eq(x, y)
        }
        _ => false,
    }
}

/// Ordinal comparison by UTF-16 code units (the .NET ordinal order).
pub(crate) fn cmp_text(a: &str, b: &str, ignore_case: bool) -> Ordering {
    if ignore_case {
        let a = a.to_uppercase();
        let b = b.to_uppercase();
        a.encode_utf16().cmp(b.encode_utf16())
    } else {
        lib::sorting::cmp_units(a, b)
    }
}

/// Comparison of two values of the same kind (relational operators).
pub(crate) fn compare_same(a: &Value, b: &Value) -> Option<Ordering> {
    use Value as V;
    Some(match (a, b) {
        (V::Number(x), V::Number(y)) => x.f().partial_cmp(&y.f())?,
        (V::Text(x), V::Text(y)) => cmp_text(x, y, false),
        (V::Logical(x), V::Logical(y)) => x.cmp(y),
        (V::Date(x), V::Date(y)) | (V::DateTime(x), V::DateTime(y)) => x.cmp(y),
        (V::Time(x), V::Time(y)) | (V::Duration(x), V::Duration(y)) => x.cmp(y),
        (V::DateTimeZone(x, ox), V::DateTimeZone(y, oy)) => x
            .saturating_sub(i64::from(*ox) * TICKS_PER_MINUTE)
            .cmp(&y.saturating_sub(i64::from(*oy) * TICKS_PER_MINUTE)),
        _ => return None,
    })
}

/// Two numbers in order, `NaN` among them; -0 and 0 are one number.
pub(crate) fn cmp_number(x: f64, y: f64) -> Ordering {
    (x + 0.0).total_cmp(&(y + 0.0))
}

/// Total order used by sorting, `List.Min`/`Max` and grouping: null first,
/// then values of the same kind; different kinds order by kind.
pub(crate) fn compare_values(a: &Value, b: &Value, ignore_case: bool) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Less,
        (_, Value::Null) => Ordering::Greater,
        (Value::Text(x), Value::Text(y)) if ignore_case => cmp_text(x, y, true),
        (Value::Number(x), Value::Number(y)) => cmp_number(x.f(), y.f()),
        _ => compare_same(a, b).unwrap_or_else(|| (a.kind() as u8).cmp(&(b.kind() as u8))),
    }
}

/// Whether a value is compatible with a type (`is`, `as`).
pub(crate) fn conforms(v: &Value, t: &MType) -> bool {
    kind_conforms(v.kind(), t.kind, t.nullable)
}

/// Whether a value of kind `kind` is compatible with the type of kind `of`.
pub(crate) fn kind_conforms(kind: Kind, of: Kind, nullable: bool) -> bool {
    if kind == Kind::Null {
        return nullable || matches!(of, Kind::Any | Kind::Null);
    }
    match of {
        Kind::Any | Kind::AnyNonNull => true,
        Kind::None | Kind::Null => false,
        k => kind == k,
    }
}
