//! Measures made of several values, computed over the cells of a grouping from held grouped scans
//! (`docs/storage-engine.md`, "Composite measures"): `DIVIDE([CA], [Qte])`, `[CA] - [Coût]`,
//! last year's value beside this year's.
//! Role: evaluate measure value (fast-path)
//!
//! The reference builds a filter context per cell and evaluates the measure in it: each
//! aggregation finds its cached scan again (its filters fingerprinted, a cache looked up), which
//! costs microseconds per cell and aggregation. Here the measure becomes a small tree ([`Node`])
//! whose leaves hold what they read, and the tree is evaluated per cell with the evaluator's own
//! operators, in its order and as lazily (`IF`, `SWITCH`, `DIVIDE`'s alternate result, `&&`):
//!
//! - **An aggregation** is the grouped scan the grouping's own aggregations use
//!   ([`Engine::vector_plan`]).
//! - **`CALCULATE`** (`TOTALYTD`…) evaluates its filter arguments with the evaluator itself, once
//!   per different context they can see. A filter argument sees the cell through the tables it
//!   reads ([`Engine::reads`]), and a grouping column filters a table only when its own table
//!   reaches it ([`Engine::reach`]): the cells whose codes of those columns are equal (the
//!   *touched* columns) get the same filters. So the real [`Engine::calc_ctx`] runs on one cell
//!   of each, and the filters it leaves of the other grouping columns (found by address) are
//!   the columns the inner expression still varies by.
//! - **`RANKX`** among `ALL` of a table's columns finds what it ranks among
//!   ([`Engine::rank_values`]) once per different context: the filters on the ranked columns do
//!   not change it (but through a filter argument of a `CALCULATE`, [`Engine::ranks_by_outer`]),
//!   so the rows of a ranking by product share one. The value ranked is a tree.
//! - **`HASONEVALUE`** and **`SELECTEDVALUE`** of a grouping column: its value in the cell, where
//!   the count of its table's rows says that one is visible.
//! - **Anything else** is evaluated by the evaluator itself, once per different context it can
//!   see, by the same argument.
//!
//! The whole measure is computed this way or none of it: an expression this does not cover, an
//! evaluation error in any cell, a result or a scan too large give up ([`Halt::Leave`]) and the
//! cells are evaluated one by one, which reports what the reference reports. Only the time allowed
//! or a cancellation ends the evaluation.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use bicraft_dax::ast::Expr;

use super::super::{
    Bind, MAX_EXPR_DEPTH, MAX_MEASURE_DEPTH, arg, arith, compares, divide, keyword, mem, need, negate, num,
    place_of, rank_among, reads_data, strictly_equal, timed_out, to_date_args, truth, window,
};
#[path = "preview_eval_over.rs"]
pub(in crate::preview::general) mod over;

use super::{
    Agg, ColData, ColId, Combos, Engine, Entry, Env, FCtx, Fail, Lut, MAX_CACHE_BYTES, MAX_ENTRY_BYTES,
    MeasureDef, Ranked, Scope, TabId, V, VecPlan, entry_bytes, folds, pure_function, scan,
};

/// Fewest cells computed this way: below, the cells one by one read the same scans, and only
/// those they need.
#[cfg(not(test))]
const MIN_CELLS: usize = 64;
#[cfg(test)]
const MIN_CELLS: usize = 1;

/// An expression evaluated by the evaluator once per context it can see must be seen by this many
/// cells on average.
const CELLS_PER_CONTEXT: usize = 2;

/// Cells evaluated between two looks at the time allowed.
const STEP: usize = 1024;

/// Why the tree of a measure is not evaluated further.
enum Halt {
    /// The cells are evaluated one by one.
    Leave,
    /// The evaluation is stopped (time, cancellation).
    Stop(Fail),
}

impl From<Fail> for Halt {
    fn from(f: Fail) -> Halt {
        match f {
            Fail::Unsupported(r) if timed_out(&r) || r.ends_with(crate::CANCELLED) => {
                Halt::Stop(Fail::Unsupported(r))
            }
            _ => Halt::Leave,
        }
    }
}

type Done<T> = Result<T, Halt>;

/// What `RANKX` ranks among in each context it can see, once known.
type Lists = (Rc<Keys>, Vec<Option<Arc<Ranked>>>);

/// A filter context shared by cells: the filters they have in common, and the grouping columns
/// whose code each cell adds (with their position in a combination of the grouping).
struct Level {
    fc: FCtx,
    axes: Vec<(ColId, usize)>,
    /// How many such contexts the measure has here (one per context a `CALCULATE` can see).
    parts: usize,
}

/// The variables in scope. One whose value depends on the cell is a slot: its number, and the
/// positions of the grouping columns it can depend on; its binding in `env` is a placeholder.
#[derive(Clone, Default)]
struct Names {
    env: Env,
    slots: Vec<Option<(usize, Vec<usize>)>>,
}

impl Names {
    fn slot(&self, name: &str) -> Option<&(usize, Vec<usize>)> {
        let lower = name.to_lowercase();
        let i = self.env.iter().rposition(|(n, _)| *n == lower)?;
        self.slots.get(i)?.as_ref()
    }

    fn push(&mut self, name: String, b: Bind, slot: Option<(usize, Vec<usize>)>) {
        self.env.push((name, b));
        self.slots.push(slot);
    }

    /// The variables with the slots' values of the cell being evaluated.
    fn now(&self, slots: &[V]) -> Env {
        let mut env = self.env.clone();
        for ((_, b), slot) in env.iter_mut().zip(&self.slots) {
            if let Some((k, _)) = slot {
                *b = Bind::C(slots.get(*k).cloned().unwrap_or(V::Blank));
            }
        }
        env
    }

    /// Whether `e` names a slot.
    fn in_expr(&self, e: &Expr) -> bool {
        let any = |es: &[Expr]| es.iter().any(|x| self.in_expr(x));
        match e {
            Expr::Name { name, .. } => self.slot(name).is_some(),
            Expr::Unary { operand, .. } => self.in_expr(operand),
            Expr::Binary { lhs, rhs, .. } => self.in_expr(lhs) || self.in_expr(rhs),
            Expr::Call { args, .. } => args.iter().flatten().any(|x| self.in_expr(x)),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().any(|b| self.in_expr(&b.value)) || self.in_expr(body)
            }
            Expr::Chain { operands, .. } => any(operands),
            Expr::TableCtor { rows, .. } => any(rows),
            Expr::Tuple { items, .. } => any(items),
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } | Expr::Column { .. } => false,
        }
    }
}

/// Where an expression stands: what [`Scope`] says, for every cell.
#[derive(Clone)]
struct At {
    level: Rc<Level>,
    names: Rc<Names>,
    depth: usize,
    mdepth: usize,
    /// Inside a measure of the model ([`Engine::in_model_measure`]).
    in_model: bool,
    /// In the rows of a table iterated, not turned into filters yet: its columns whose values the
    /// codes give, with their positions ([`over`]). `level` is the context they would make.
    row: Option<Rc<Vec<(ColId, usize)>>>,
}

impl At {
    fn deeper(&self) -> At {
        At {
            depth: self.depth.saturating_add(1),
            ..self.clone()
        }
    }
}

/// The cells by their codes at some positions: which of the different ones each has.
struct Keys {
    count: usize,
    of: KeyOf,
    /// A cell of each.
    first: Vec<usize>,
    _charge: mem::Charge,
}

enum KeyOf {
    /// Every cell has the one key.
    One,
    /// Each cell has its own.
    Each,
    Listed(Vec<u32>),
}

impl Keys {
    fn at(&self, i: usize) -> usize {
        match &self.of {
            KeyOf::One => 0,
            KeyOf::Each => i,
            KeyOf::Listed(v) => v.get(i).map_or(usize::MAX, |k| *k as usize),
        }
    }
}

/// What the evaluation of one measure holds.
struct Cells<'c> {
    combos: &'c Combos,
    /// The values of the variables that depend on the cell, for the cell being evaluated.
    slots: Vec<V>,
    keys: HashMap<Vec<usize>, Rc<Keys>>,
    /// The grouped scans held, by address, and their bytes.
    entries: HashSet<usize>,
    held: usize,
    /// Groups folded since the time allowed was last looked at.
    folded: usize,
    /// Bytes reserved for what the tree holds.
    charges: Vec<mem::Charge>,
}

impl<'c> Cells<'c> {
    fn of(combos: &'c Combos) -> Cells<'c> {
        Cells {
            combos,
            slots: Vec::new(),
            keys: HashMap::new(),
            entries: HashSet::new(),
            held: 0,
            folded: 0,
            charges: Vec::new(),
        }
    }
}

/// One aggregation read from a scan shared by the contexts of a `CALCULATE`: grouped by the
/// columns their filters differ on, then by the grouping columns the cells vary by.
struct Folded {
    agg: Agg,
    c: ColId,
    d: Arc<ColData>,
    entry: Arc<Entry>,
    /// The groups its filters allow, for the first group of the cells' columns.
    groups: Vec<usize>,
    /// The cells' columns: their codes' number and their position in a combination.
    axes: Vec<(usize, usize)>,
    buf: Vec<usize>,
}

/// An expression the evaluator itself evaluates, once per context it can see.
struct PerKey {
    e: Rc<Expr>,
    at: At,
    keys: Rc<Keys>,
    known: Vec<Option<V>>,
}

/// A `CALCULATE`: its inner expression in each context its filter arguments can see.
struct Calc {
    /// The `CALCULATE(…)` call.
    e: Rc<Expr>,
    at: At,
    /// The positions its filter arguments can see.
    touched: Vec<usize>,
    keys: Rc<Keys>,
    parts: Vec<Option<Node>>,
}

/// `RANKX(ALL(…), measure, …)`: what it ranks among in each context it can see, and the value
/// ranked.
struct Rank {
    args: Vec<Option<Expr>>,
    at: At,
    keys: Rc<Keys>,
    known: Vec<Option<Arc<Ranked>>>,
    value: Node,
    asc: bool,
    dense: bool,
}

/// `HASONEVALUE(c)` or `SELECTEDVALUE(c, …)`, `c` a grouping column of the cells.
struct One {
    /// The visible rows of the column's table.
    rows: Node,
    /// The call, for a cell without any (the blank row, or no value).
    e: Rc<Expr>,
    at: At,
    /// `SELECTEDVALUE`'s column and its position in a combination.
    value: Option<(ColId, usize)>,
}

/// A pure function called on the values of its arguments.
struct Pure {
    /// The call, each argument that is not a literal named after its place.
    e: Rc<Expr>,
    env: Env,
    args: Vec<Node>,
    depth: usize,
    mdepth: usize,
}

/// Whether a side of an operator is a whole number ([`Engine::is_whole`]).
enum Side {
    /// Not asked yet, of this expression.
    Of(Box<Expr>),
    Known(Option<bool>),
}

/// A measure's expression over the cells (see the module's notes).
enum Node {
    Const(V),
    Slot(usize),
    Scan(VecPlan),
    Fold(Box<Folded>),
    /// A value per cell, or per key of the cells.
    Values(Vec<V>, Option<Rc<Keys>>),
    PerKey(Box<PerKey>),
    Calc(Box<Calc>),
    Rank(Box<Rank>),
    One(Box<One>),
    Sole(Box<over::Sole>),
    /// The value of the row's own column (its position in a combination).
    Own(ColId, usize),
    /// An expression a cell may not need, made into a tree by the first that does.
    Later(Box<(Rc<Expr>, At)>),
    /// `-`, `+` or `NOT`.
    Unary(String, Box<Node>),
    /// An operator, its sides, and whether they are whole numbers.
    Arith(String, Box<Node>, Box<Node>, Box<(Side, Side)>),
    Compare(String, Box<Node>, Box<Node>),
    /// `&&` (`true`) or `||`.
    Logic(bool, Box<Node>, Box<Node>),
    Divide(Box<Node>, Box<Node>, Option<Box<Node>>),
    If(Box<Node>, Box<Node>, Option<Box<Node>>),
    Switch(Box<Node>, Vec<(Node, Node)>, Option<Box<Node>>),
    Coalesce(Vec<Node>),
    IsBlank(Box<Node>),
    Pure(Box<Pure>),
    /// `VAR`s that depend on the cell (slot, value), then the expression.
    Let(Vec<(usize, Node)>, Box<Node>),
}

/// What an expression reads: tables, slots, and the measures already looked into.
#[derive(Default)]
struct Reads {
    tables: Vec<TabId>,
    positions: Vec<usize>,
    seen: HashSet<String>,
}

/// What a measure is computed from.
#[derive(Clone, Copy)]
pub(in crate::preview::general) enum CellItem<'e> {
    Expr(&'e Expr),
    Measure(&'e MeasureDef),
    Agg(Agg, ColId),
}

impl Engine<'_, '_> {
    /// Whether [`Engine::cell_form`] computes measures over these cells.
    pub(in crate::preview::general) fn cells_apply(
        &self,
        s: &Scope,
        groups: &[ColId],
        combos: &Combos,
    ) -> bool {
        combos.len() >= MIN_CELLS && self.cells_can(s, groups)
    }

    fn cells_can(&self, s: &Scope, groups: &[ColId]) -> bool {
        !off()
            && self.store.is_some()
            && self.groups.is_empty()
            && s.rc.is_empty()
            && !groups.is_empty()
            && !self.reads_a_source()
    }

    /// Whether a table's rows come from a DirectQuery source, or are the groups it sent back: this
    /// form may read a table the cells one by one do not (one related to a filtered table, which
    /// turns out to hold no filter), and there a table read is a statement sent. Not when the cells
    /// one by one were too many (`State::dq_groups`).
    pub(super) fn reads_a_source(&self) -> bool {
        let m = self.model;
        if self.ctx.st.dq_groups {
            return false;
        }
        self.ctx.st.dq_model.is_some()
            || m.tables
                .iter()
                .any(|t| crate::storage_mode::is_direct_query(m, t))
    }

    /// The values of `item` for each of `combos`, combinations of the codes of `groups`, each in
    /// `fc` plus one filter per grouping column (`s`: the rest of the scope); `None`: the cells are
    /// evaluated one by one. See the module's notes.
    pub(in crate::preview::general) fn cell_form(
        &mut self,
        item: CellItem<'_>,
        s: &Scope,
        fc: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<(Vec<V>, mem::Charge)>, Fail> {
        // (each cell of a table iterated is as many as its rows)
        let few = combos.len() < MIN_CELLS
            && (combos.len() < 2 || !self.iterates_values(item, &mut HashSet::new(), 0));
        if few || !self.cells_can(s, groups) {
            return Ok(None);
        }
        let (work, refused, began) = (self.work, self.mem.refused, Instant::now());
        match self.cell_values(item, s, fc, groups, combos) {
            Ok(v) => {
                hit(true);
                Ok(Some(v))
            }
            Err(Halt::Stop(f)) => Err(f),
            // as if it had not been tried
            Err(Halt::Leave) => {
                self.work = work;
                self.mem.refused = refused;
                self.start = self.start.checked_add(began.elapsed()).unwrap_or(self.start);
                Ok(None)
            }
        }
    }

    fn cell_values(
        &mut self,
        item: CellItem<'_>,
        s: &Scope,
        fc: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Done<(Vec<V>, mem::Charge)> {
        let n = combos.len();
        let charge = self.charge_bytes(
            &|| format!("the values of a measure over {n} combinations"),
            n.saturating_mul(std::mem::size_of::<V>()),
        )?;
        let mut cells = Cells::of(combos);
        let at = At {
            level: Rc::new(Level {
                fc: fc.child(),
                axes: groups.iter().copied().zip(0..).collect(),
                parts: 1,
            }),
            names: Rc::new(Names {
                env: s.env.clone(),
                slots: vec![None; s.env.len()],
            }),
            depth: s.depth,
            mdepth: s.mdepth,
            in_model: false,
            row: None,
        };
        let mut node = match item {
            CellItem::Expr(e) => self.node(e, &at, &mut cells)?,
            CellItem::Measure(def) => self.measure_node(def, &at, &mut cells)?,
            CellItem::Agg(agg, c) => self.leaf(agg, c, &at, &mut cells)?,
        };
        Ok((self.cell_all(&mut node, &mut cells)?, charge))
    }

    /// The aggregations [`Engine::cell_form`] of `item` reads in the cells' own contexts, for one
    /// pass over their columns ([`Engine::prefetch_sums`]).
    pub(in crate::preview::general) fn cell_sums(
        &mut self,
        item: CellItem<'_>,
        env: &Env,
        out: &mut Vec<(Agg, ColId)>,
        depth: usize,
    ) {
        if depth > MAX_MEASURE_DEPTH {
            return;
        }
        let d = depth.saturating_add(1);
        let e = match item {
            CellItem::Expr(e) => e,
            CellItem::Measure(def) => {
                if let Some(e) = &def.expr {
                    self.cell_sums(CellItem::Expr(e), &Env::new(), out, d);
                }
                return;
            }
            CellItem::Agg(agg, c) => {
                if !out.contains(&(agg, c)) {
                    out.push((agg, c));
                }
                return;
            }
        };
        if let Some(a) = self.direct_agg(e, env, 0) {
            if !out.contains(&a) {
                out.push(a);
            }
            return;
        }
        match e {
            Expr::Column { table, name, .. } => {
                if let Some(def) = self.measure_def(table.as_deref(), name) {
                    self.cell_sums(CellItem::Measure(&def), env, out, d);
                }
            }
            Expr::Unary { operand, .. } => self.cell_sums(CellItem::Expr(operand), env, out, d),
            Expr::Binary { lhs, rhs, .. } => {
                self.cell_sums(CellItem::Expr(lhs), env, out, d);
                self.cell_sums(CellItem::Expr(rhs), env, out, d);
            }
            Expr::Chain { operands, .. } => {
                for x in operands {
                    self.cell_sums(CellItem::Expr(x), env, out, d);
                }
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("DIVIDE") => {
                for a in args.iter().take(2).flatten() {
                    self.cell_sums(CellItem::Expr(a), env, out, d);
                }
            }
            _ => {}
        }
    }

    // --- the tree ----------------------------------------------------------------------------

    /// `e` as a tree; what no other node covers, evaluated once per context it can see.
    fn node(&mut self, e: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        if at.depth >= MAX_EXPR_DEPTH {
            return Err(Halt::Leave);
        }
        if at.row.is_some() {
            return self.row_node(e, at, cells);
        }
        match self.shaped(e, at, cells) {
            Err(Halt::Leave) => self.per_key(e, at, cells),
            r => r,
        }
    }

    fn boxed(&mut self, e: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Box<Node>> {
        self.node(e, at, cells).map(Box::new)
    }

    /// `e`, which a cell may not need.
    fn later(&mut self, e: &Expr, at: &At) -> Node {
        match literal(e) {
            Some(v) => Node::Const(v),
            None => Node::Later(Box::new((Rc::new(e.clone()), at.clone()))),
        }
    }

    fn measure_node(&mut self, def: &MeasureDef, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        let (Some(body), true) = (&def.expr, at.mdepth < MAX_MEASURE_DEPTH) else {
            return Err(Halt::Leave);
        };
        // a measure's expression sees no variable
        let inner = At {
            level: Rc::clone(&at.level),
            names: Rc::default(),
            depth: at.depth.saturating_add(1),
            mdepth: at.mdepth.saturating_add(1),
            in_model: at.in_model || def.in_model,
            row: None,
        };
        self.node(body, &inner, cells)
    }

    /// The node made for the form of `e`, as [`Engine::scalar`], [`Engine::binary`] and
    /// [`Engine::call`] read it.
    fn shaped(&mut self, e: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        if at.row.is_none()
            && let Some((agg, c)) = self.direct_agg(e, &at.names.env, 0)
        {
            return self.leaf(agg, c, at, cells);
        }
        let d = at.deeper();
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } => {
                literal(e).map(Node::Const).ok_or(Halt::Leave)
            }
            Expr::Name { name, .. } => {
                if let Some((k, _)) = at.names.slot(name) {
                    return Ok(Node::Slot(*k));
                }
                let lower = name.to_lowercase();
                match at.names.env.iter().rev().find(|(n, _)| *n == lower) {
                    Some((_, Bind::S(v) | Bind::C(v))) => Ok(Node::Const(v.clone())),
                    _ => Err(Halt::Leave),
                }
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => match self.measure_def(table.as_deref(), name) {
                Some(def) => self.measure_node(&def, &d, cells),
                None => Err(Halt::Leave),
            },
            Expr::Unary { op, operand, .. } => {
                let x = self.boxed(operand, &d, cells)?;
                Ok(Node::Unary(op.to_ascii_uppercase(), x))
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let op = op.to_ascii_uppercase();
                match op.as_str() {
                    "&&" | "||" => {
                        let a = self.boxed(lhs, &d, cells)?;
                        Ok(Node::Logic(op == "&&", a, Box::new(self.later(rhs, &d))))
                    }
                    // (neither side is a column's own value, which only a row context gives, so
                    // two texts are compared as values: `Engine::column_against_constant`)
                    "=" | "==" | "<>" | "<" | "<=" | ">" | ">=" => {
                        let a = self.boxed(lhs, &d, cells)?;
                        Ok(Node::Compare(op, a, self.boxed(rhs, &d, cells)?))
                    }
                    "+" | "-" | "*" | "/" | "^" | "&" => {
                        let a = self.boxed(lhs, &d, cells)?;
                        let b = self.boxed(rhs, &d, cells)?;
                        let sides = (Side::Of(lhs.clone()), Side::Of(rhs.clone()));
                        Ok(Node::Arith(op, a, b, Box::new(sides)))
                    }
                    _ => Err(Halt::Leave),
                }
            }
            Expr::Var { bindings, body, .. } => {
                let mut names = (*at.names).clone();
                let mut slots = Vec::new();
                for b in bindings {
                    if self.is_table_expr(&b.value, &names.env) {
                        return Err(Halt::Leave);
                    }
                    let here = At {
                        names: Rc::new(names.clone()),
                        ..d.clone()
                    };
                    let name = b.name.to_lowercase();
                    if !reads_data(&b.value, &names.env, 0) {
                        // the same value in every cell, and a constant beside a column
                        let s = Scope {
                            fc: &d.level.fc,
                            rc: &[],
                            env: &names.env,
                            depth: d.depth,
                            mdepth: d.mdepth,
                        };
                        let v = self.scalar(&b.value, &s)?;
                        names.push(name, Bind::S(v), None);
                        continue;
                    }
                    let x = self.node(&b.value, &here, cells)?;
                    let seen = match at.row {
                        // (the value of the row's own column is not one a table gives)
                        Some(_) => at.level.axes.iter().map(|(_, p)| *p).collect(),
                        None => self.touched(&b.value, false, &here)?,
                    };
                    let k = cells.slots.len();
                    cells.slots.push(V::Blank);
                    names.push(name, Bind::C(V::Blank), Some((k, seen)));
                    slots.push((k, x));
                }
                let inner = At {
                    names: Rc::new(names),
                    ..d
                };
                Ok(Node::Let(slots, self.boxed(body, &inner, cells)?))
            }
            Expr::Call { name, args, .. } => self.call_node(e, name, args, at, cells),
            // (a long sum is evaluated operand by operand in each context)
            Expr::Column { .. } | Expr::Chain { .. } | Expr::TableCtor { .. } | Expr::Tuple { .. } => {
                Err(Halt::Leave)
            }
        }
    }

    fn call_node(
        &mut self,
        e: &Expr,
        name: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let up = name.to_ascii_uppercase();
        let d = at.deeper();
        match up.as_str() {
            "DIVIDE" => {
                let a = self.boxed(need(args, 0, &up)?, &d, cells)?;
                let b = self.boxed(need(args, 1, &up)?, &d, cells)?;
                let alt = arg(args, 2).map(|x| Box::new(self.later(x, &d)));
                Ok(Node::Divide(a, b, alt))
            }
            "IF" | "IF.EAGER" => {
                let c = self.boxed(need(args, 0, &up)?, &d, cells)?;
                let yes = Box::new(self.later(need(args, 1, &up)?, &d));
                let no = arg(args, 2).map(|x| Box::new(self.later(x, &d)));
                Ok(Node::If(c, yes, no))
            }
            "SWITCH" => {
                let v = self.boxed(need(args, 0, &up)?, &d, cells)?;
                let mut cases = Vec::new();
                let mut i = 1usize;
                while i.saturating_add(1) < args.len() {
                    let w = self.later(need(args, i, &up)?, &d);
                    cases.push((w, self.later(need(args, i.saturating_add(1), &up)?, &d)));
                    i = i.saturating_add(2);
                }
                let other = arg(args, i).map(|x| Box::new(self.later(x, &d)));
                Ok(Node::Switch(v, cases, other))
            }
            "COALESCE" => Ok(Node::Coalesce(
                args.iter().flatten().map(|a| self.later(a, &d)).collect(),
            )),
            "ISBLANK" => Ok(Node::IsBlank(self.boxed(need(args, 0, &up)?, &d, cells)?)),
            "BLANK" => Ok(Node::Const(V::Blank)),
            "TRUE" | "FALSE" => Ok(Node::Const(V::Bool(up == "TRUE"))),
            "CALCULATE" => self.calc_node(e.clone(), at, cells),
            "TOTALYTD" | "TOTALQTD" | "TOTALMTD" => {
                if arg(args, 1).and_then(|a| self.calendar_of(a)).is_some() {
                    return Err(Halt::Leave);
                }
                self.refuse_nested_calendar(&up, arg(args, 1))?;
                let span = e.span();
                let calc = Expr::Call {
                    name: "CALCULATE".to_string(),
                    name_span: span,
                    args: to_date_args(e, &up, args)?,
                    span,
                };
                self.calc_node(calc, at, cells)
            }
            "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" => {
                match self.iterated(e, &d, cells) {
                    Err(Halt::Leave) => self.over_node(&up, args, &d, cells),
                    r => r,
                }
            }
            "COUNTROWS" => self.over_node(&up, args, &d, cells),
            "RANKX" => self.rank_node(args, d, cells),
            "HASONEVALUE" | "SELECTEDVALUE" => match self.per_key(e, at, cells) {
                Err(Halt::Leave) => match self.one_node(e, &up, args, at, cells) {
                    Err(Halt::Leave) => self.sole_node(e, &up, args, at, cells),
                    r => r,
                },
                r => r,
            },
            _ if pure_function(&up, args.len()) => self.pure_node(e, name, args, at, cells),
            _ => Err(Halt::Leave),
        }
    }

    /// A pure function of values: each argument its own tree, the function the evaluator's.
    fn pure_node(
        &mut self,
        e: &Expr,
        name: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let d = at.deeper();
        let mut nodes = Vec::new();
        let mut env = Env::new();
        let mut named = Vec::with_capacity(args.len());
        for a in args {
            named.push(match a {
                // (an omitted argument, a literal, a word such as `INTEGER`)
                None | Some(Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. }) => a.clone(),
                Some(Expr::Name { name, .. })
                    if !at.names.env.iter().any(|(n, _)| *n == name.to_lowercase()) =>
                {
                    a.clone()
                }
                Some(x) => {
                    if self.is_table_expr(x, &at.names.env) {
                        return Err(Halt::Leave);
                    }
                    let own = format!("\u{1}{}", nodes.len());
                    nodes.push(self.node(x, &d, cells)?);
                    env.push((own.clone(), Bind::C(V::Blank)));
                    Some(Expr::Name {
                        name: own,
                        quoted: false,
                        span: x.span(),
                    })
                }
            });
        }
        let span = e.span();
        let call = Rc::new(Expr::Call {
            name: name.to_string(),
            name_span: span,
            args: named,
            span,
        });
        Ok(Node::Pure(Box::new(Pure {
            e: call,
            env,
            args: nodes,
            depth: at.depth,
            mdepth: at.mdepth,
        })))
    }

    /// `agg(c)` in the cells' context.
    fn leaf(&mut self, agg: Agg, c: ColId, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        let level = &at.level;
        if level.parts > 1
            && let Some(f) = self.folded(agg, c, level, cells)?
        {
            self.hold(&f.entry, cells)?;
            hit(false);
            return Ok(Node::Fold(Box::new(f)));
        }
        let cols: Vec<ColId> = level.axes.iter().map(|(c, _)| *c).collect();
        let Some(mut plan) = self.vector_plan(agg, c, &level.fc, &cols)? else {
            return Err(Halt::Leave);
        };
        for p in &mut plan.pos {
            *p = level.axes.get(*p).map(|(_, p)| *p).ok_or(Halt::Leave)?;
        }
        self.hold(&plan.entry, cells)?;
        Ok(Node::Scan(plan))
    }

    /// Counts a grouped scan held until the measure is computed: at most what the scan cache
    /// keeps.
    fn hold(&mut self, e: &Arc<Entry>, cells: &mut Cells<'_>) -> Done<()> {
        if cells.entries.insert(Arc::as_ptr(e) as usize) {
            cells.held = cells.held.saturating_add(entry_bytes(e));
        }
        if cells.held > MAX_CACHE_BYTES {
            return Err(Halt::Leave);
        }
        Ok(())
    }

    /// `agg(c)` in one of several contexts of a `CALCULATE`, from a scan they share: grouped by the
    /// columns their filters are on ([`Engine::split_filters`]) and by the cells' own. `None`
    /// where a scan per context is needed or costs less.
    fn folded(&mut self, agg: Agg, c: ColId, level: &Level, cells: &Cells<'_>) -> Done<Option<Folded>> {
        let fc = &level.fc;
        let t = self.col_table(c)?;
        let n = self.rows(t)?;
        let d = self.col(c)?;
        let reach = self.reach(fc, t)?;
        let mut own: Vec<(ColId, Arc<Lut>)> = Vec::new();
        let mut axes = Vec::new();
        let mut own_groups = 1usize;
        for (g, p) in &level.axes {
            if !reach.get(self.col_table(*g)?).copied().unwrap_or(true) {
                continue;
            }
            let Some(l) = self.group_lut(fc, t, *g)? else {
                return Ok(None);
            };
            let card = l.card.max(1);
            own_groups = own_groups.checked_mul(card).ok_or(Halt::Leave)?;
            axes.push((card, *p));
            own.push((*g, l));
        }
        let (keys, mut base) = self.split_filters(fc, t, Self::fold_bytes(agg, d.values.len()))?;
        // a filter on a column the cells vary by stays a filter
        let (same, mut keys): (Vec<_>, Vec<_>) = keys
            .into_iter()
            .partition(|(g, _, _, _)| own.iter().any(|(o, _)| o == g));
        base.extend(same.into_iter().flat_map(|(_, _, _, fs)| fs));
        let per_group = Self::group_bytes(agg, d.values.len());
        loop {
            let groups = keys
                .iter()
                .try_fold(own_groups, |a, (_, _, l, _)| a.checked_mul(l.card.max(1)));
            if groups.is_some_and(|g| {
                g <= scan::MAX_GROUPS && g.saturating_mul(per_group) <= MAX_ENTRY_BYTES && folds(&keys)
            }) {
                break;
            }
            if !self.drop_largest(&mut keys, &mut base) {
                return Ok(None);
            }
        }
        // the groups its filters allow, the last column's codes varying fastest
        let mut groups = vec![0usize];
        for (_, set, l, _) in &keys {
            let card = l.card.max(1);
            let mut next = Vec::with_capacity(groups.len().saturating_mul(set.len()));
            for g in &groups {
                for code in set.iter().map(|x| *x as usize).filter(|x| *x < card) {
                    next.push(g.saturating_mul(card).saturating_add(code));
                }
            }
            groups = next;
        }
        for g in &mut groups {
            *g = g.saturating_mul(own_groups);
        }
        let per_context = cells.combos.len() / level.parts.max(1);
        if keys.is_empty() || groups.len().saturating_mul(per_context) > n {
            return Ok(None);
        }
        let mut luts: Vec<(ColId, Arc<Lut>)> = keys.into_iter().map(|(g, _, l, _)| (g, l)).collect();
        luts.extend(own);
        let Some(entry) = self.entry(agg, c, &d, t, n, fc, base, &luts)? else {
            return Ok(None);
        };
        Ok(Some(Folded {
            agg,
            c,
            d,
            entry,
            groups,
            axes,
            buf: Vec::new(),
        }))
    }

    /// A row iterator over a fact ([`Engine::vector_iter`]) in the cells' context.
    fn iterated(&mut self, e: &Expr, d: &At, cells: &mut Cells<'_>) -> Done<Node> {
        if d.names.in_expr(e) {
            return Err(Halt::Leave);
        }
        let level = &d.level;
        let (cols, pos): (Vec<ColId>, Vec<usize>) = level.axes.iter().copied().unzip();
        let keys = self.keys(&pos, cells)?;
        let s = Scope {
            fc: &level.fc,
            rc: &[],
            env: &d.names.env,
            depth: d.depth,
            mdepth: d.mdepth,
        };
        if matches!(keys.of, KeyOf::Each) {
            let v = self.vector_iter(e, &s, &level.fc, &cols, cells.combos, 0)?;
            return v.map(|v| Node::Values(v, None)).ok_or(Halt::Leave);
        }
        let mut own = Combos::with_capacity(pos.len(), keys.count);
        let mut codes = Vec::with_capacity(pos.len());
        for i in &keys.first {
            let combo = cells.combos.get(*i).ok_or(Halt::Leave)?;
            codes.clear();
            codes.extend(pos.iter().map(|p| combo.get(*p).copied().unwrap_or(0)));
            own.push(&codes);
        }
        let v = self.vector_iter(e, &s, &level.fc, &cols, &own, 0)?;
        v.map(|v| Node::Values(v, Some(keys))).ok_or(Halt::Leave)
    }

    // --- once per context --------------------------------------------------------------------

    /// The cells by their codes at the positions `pos` (ascending).
    fn keys(&mut self, pos: &[usize], cells: &mut Cells<'_>) -> Done<Rc<Keys>> {
        if let Some(k) = cells.keys.get(pos) {
            return Ok(Rc::clone(k));
        }
        let n = cells.combos.len();
        let k = if pos.is_empty() {
            Keys {
                count: 1,
                of: KeyOf::One,
                first: vec![0],
                _charge: mem::Charge::default(),
            }
        } else if pos.len() == cells.combos.width {
            Keys {
                count: n,
                of: KeyOf::Each,
                first: Vec::new(),
                _charge: mem::Charge::default(),
            }
        } else {
            self.tick(n)?;
            let charge = self.charge_bytes(
                &|| format!("the contexts of {n} combinations"),
                n.saturating_mul(4),
            )?;
            // numbered by the first position's code, then by (number so far, next code)
            let mut of = vec![0u32; n];
            let mut first = Vec::new();
            for p in pos {
                first.clear();
                let mut ids: HashMap<(u32, u32), u32> = HashMap::new();
                for (i, (slot, combo)) in of.iter_mut().zip(cells.combos.iter()).enumerate() {
                    let next = u32::try_from(first.len()).map_err(|_| Halt::Leave)?;
                    let code = combo.get(*p).copied().unwrap_or(0);
                    let id = *ids.entry((*slot, code)).or_insert(next);
                    if id == next {
                        first.push(i);
                    }
                    *slot = id;
                }
            }
            Keys {
                count: first.len(),
                of: KeyOf::Listed(of),
                first,
                _charge: charge,
            }
        };
        let k = Rc::new(k);
        cells.keys.insert(pos.to_vec(), Rc::clone(&k));
        Ok(k)
    }

    /// The keys of `pos` when evaluating something once for each is less work than doing it for
    /// each cell.
    fn few_keys(&mut self, pos: &[usize], level: &Level, cells: &mut Cells<'_>) -> Done<Rc<Keys>> {
        let k = self.keys(pos, cells)?;
        let contexts = k.count.saturating_mul(level.parts);
        if k.count > 1 && contexts.saturating_mul(CELLS_PER_CONTEXT) > cells.combos.len() {
            return Err(Halt::Leave);
        }
        Ok(k)
    }

    /// `e` evaluated by the evaluator, once per context it can see.
    fn per_key(&mut self, e: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        let seen = self.touched(e, false, at)?;
        let keys = self.few_keys(&seen, &at.level, cells)?;
        Ok(Node::PerKey(Box::new(PerKey {
            e: Rc::new(e.clone()),
            at: at.clone(),
            known: vec![None; keys.count],
            keys,
        })))
    }

    /// `CALCULATE(…)` (`calc`).
    fn calc_node(&mut self, calc: Expr, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        let Expr::Call { args, .. } = &calc else {
            return Err(Halt::Leave);
        };
        let mut touched = Vec::new();
        for a in args.iter().skip(1).flatten() {
            touched.extend(self.touched(a, true, at)?);
        }
        touched.sort_unstable();
        touched.dedup();
        let keys = self.few_keys(&touched, &at.level, cells)?;
        Ok(Node::Calc(Box::new(Calc {
            e: Rc::new(calc),
            at: at.clone(),
            touched,
            parts: std::iter::repeat_with(|| None).take(keys.count).collect(),
            keys,
        })))
    }

    /// `RANKX` with these arguments, as [`Engine::rankx`] reads them.
    fn rank_node(&mut self, args: &[Option<Expr>], at: At, cells: &mut Cells<'_>) -> Done<Node> {
        let (src, body) = (need(args, 0, "RANKX")?, need(args, 1, "RANKX")?);
        let asc = match arg(args, 3).map(keyword) {
            None => false,
            Some(Some(k)) if k == "ASC" || k == "DESC" => k == "ASC",
            Some(_) => return Err(Halt::Leave),
        };
        let dense = match arg(args, 4).map(keyword) {
            None => false,
            Some(Some(k)) if k == "SKIP" || k == "DENSE" => k == "DENSE",
            Some(_) => return Err(Halt::Leave),
        };
        let (keys, known) = match self.ranked_once(src, body, &at, cells) {
            Err(Halt::Leave) => self.over_ranked(src, body, &at, cells)?,
            r => r?,
        };
        let value = self.node(arg(args, 2).unwrap_or(body), &at, cells)?;
        Ok(Node::Rank(Box::new(Rank {
            args: args.to_vec(),
            known,
            at,
            keys,
            value,
            asc,
            dense,
        })))
    }

    /// The contexts of `RANKX` among `ALL` of columns, each looked up when a cell needs it.
    fn ranked_once(&mut self, src: &Expr, body: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Lists> {
        let ranked = self.all_columns(src).ok_or(Halt::Leave)?;
        // each row ranked replaces the filters on the ranked columns by its own, but in the filter
        // arguments
        let mut seen = self.touched(body, false, at)?;
        if !self.ranks_by_outer(body, &at.names.env) {
            let axes = &at.level.axes;
            seen.retain(|p| !axes.iter().any(|(c, q)| q == p && ranked.contains(c)));
        }
        let keys = self.few_keys(&seen, &at.level, cells)?;
        if keys.count > 1 && self.direct_agg(body, &at.names.env, 0).is_none() {
            return Err(Halt::Leave);
        }
        Ok((Rc::clone(&keys), vec![None; keys.count]))
    }

    /// `HASONEVALUE` or `SELECTEDVALUE` (`up`) of a column each cell has one value of: that one,
    /// where a row of the column's table is visible.
    fn one_node(
        &mut self,
        e: &Expr,
        up: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let c = self.col_arg(need(args, 0, up)?, &[], up)?;
        let axis = at.level.axes.iter().find(|(a, _)| *a == c).copied();
        let axis = axis.ok_or(Halt::Leave)?;
        let t = self.col_table(c)?;
        let counted = self.value_cols(t).first().copied().ok_or(Halt::Leave)?;
        Ok(Node::One(Box::new(One {
            rows: self.leaf(Agg::CountRows, counted, at, cells)?,
            e: Rc::new(e.clone()),
            at: at.clone(),
            value: (up == "SELECTEDVALUE").then_some(axis),
        })))
    }

    /// Runs `f` in the context of cell `i` at `at`: its shared filters, then the cell's codes.
    fn in_cell<R>(
        &mut self,
        at: &At,
        cells: &Cells<'_>,
        i: usize,
        f: impl FnOnce(&mut Self, &Scope, &[Arc<Vec<ColId>>]) -> Result<R, Fail>,
    ) -> Done<R> {
        let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
        let mut fc = at.level.fc.child();
        let mut own = Vec::with_capacity(at.level.axes.len());
        for (c, p) in &at.level.axes {
            let filter = self.codes_filter(*c, &[combo.get(*p).copied().ok_or(Halt::Leave)?])?;
            own.push(Arc::clone(&filter.cols));
            fc.filters.push(filter);
        }
        let env = at.names.now(&cells.slots);
        let s = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: at.depth,
            mdepth: at.mdepth,
        };
        let model = u32::from(at.in_model);
        self.in_model_measure = self.in_model_measure.saturating_add(model);
        let r = f(self, &s, &own);
        self.in_model_measure = self.in_model_measure.saturating_sub(model);
        Ok(r?)
    }

    /// The inner expression of `calc` for the cells that see its filter arguments as cell `i`
    /// does.
    fn calc_part(&mut self, calc: &Calc, cells: &mut Cells<'_>, i: usize) -> Done<Node> {
        let Expr::Call { args, .. } = &*calc.e else {
            return Err(Halt::Leave);
        };
        let body = need(args, 0, "CALCULATE")?;
        let at = calc.at.deeper();
        let (mut fc, own) = self.in_cell(&at, cells, i, |eng, s, own| {
            Ok((eng.calc_ctx(args, s)?, own.to_vec()))
        })?;
        // the cell's own filters left, except those its filter arguments saw
        let mut axes = Vec::new();
        for ((c, p), cols) in at.level.axes.iter().zip(&own) {
            if calc.touched.contains(p) {
                continue;
            }
            if let Some(k) = fc.filters.iter().position(|f| Arc::ptr_eq(&f.cols, cols)) {
                fc.filters.remove(k);
                axes.push((*c, *p));
            }
        }
        let inner = At {
            level: Rc::new(Level {
                fc,
                axes,
                parts: at.level.parts.saturating_mul(calc.keys.count),
            }),
            ..at
        };
        self.node(body, &inner, cells)
    }

    /// The positions of the grouping columns the value of `e` can depend on at `at` (`filter`: the
    /// filters it sets as an argument of `CALCULATE`), ascending: those whose filters reach a
    /// table it reads, and those a variable it names depends on.
    fn touched(&mut self, e: &Expr, filter: bool, at: &At) -> Done<Vec<usize>> {
        let mut reads = Reads::default();
        let known = match filter {
            true => self.filter_reads(e, &at.names, &mut reads, 0),
            false => self.reads(e, &at.names, &mut reads, 0),
        };
        if !known {
            return Err(Halt::Leave);
        }
        let mut out = reads.positions;
        for t in reads.tables {
            let reach = self.reach(&at.level.fc, t)?;
            for (c, p) in &at.level.axes {
                if reach.get(self.col_table(*c)?).copied().unwrap_or(true) {
                    out.push(*p);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    /// [`Engine::reads`] of an argument of `CALCULATE`, as [`Engine::filter_arg`] reads it.
    fn filter_reads(&mut self, e: &Expr, names: &Names, out: &mut Reads, depth: usize) -> bool {
        if let Expr::Call { name, args, .. } = e {
            match name.to_ascii_uppercase().as_str() {
                "KEEPFILTERS" => {
                    return depth < MAX_EXPR_DEPTH
                        && arg(args, 0)
                            .is_some_and(|x| self.filter_reads(x, names, out, depth.saturating_add(1)));
                }
                // they name what they remove or restore, or a relationship
                "ALL" | "REMOVEFILTERS" | "ALLSELECTED" | "ALLNOBLANKROW" | "ALLCROSSFILTERED"
                | "ALLEXCEPT" | "USERELATIONSHIP" | "CROSSFILTER" => return true,
                _ => {}
            }
        }
        self.reads(e, names, out, depth)
    }

    /// Adds to `out` every table whose rows the value of `e` can depend on, and the variables it
    /// names; `false`: it reads something this does not follow. The tables are those it names (a
    /// function's table, the table of a function's column) and those the measures it names do:
    /// more than it reads (`CALCULATE([CA], ALL(Client))` still names `Client`), never less.
    /// A column that is not a function's argument is the value of a row and reads nothing.
    fn reads(&mut self, e: &Expr, names: &Names, out: &mut Reads, depth: usize) -> bool {
        if depth > MAX_EXPR_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        let table = |out: &mut Reads, t: TabId| {
            if !out.tables.contains(&t) {
                out.tables.push(t);
            }
        };
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } => true,
            Expr::Name { name, .. } => {
                if let Some((_, pos)) = names.slot(name) {
                    out.positions.extend(pos);
                    return true;
                }
                let lower = name.to_lowercase();
                // a variable of the query holds its value
                if names.env.iter().any(|(n, _)| *n == lower) {
                    return true;
                }
                if self.calendar_of(e).is_some() {
                    return false;
                }
                // (a table, a variable of the expression, whose own expression is read, or a word)
                if let Some(t) = self.table_id(name) {
                    table(out, t);
                }
                true
            }
            Expr::Column {
                table: tn,
                name,
                variation,
                ..
            } => {
                if variation.is_some() {
                    return false;
                }
                if let Some(def) = self.measure_def(tn.as_deref(), name) {
                    let Some(body) = &def.expr else {
                        return false;
                    };
                    return !out.seen.insert(def.name.to_lowercase())
                        || self.reads(body, &Names::default(), out, d);
                }
                match tn {
                    Some(t) => self.col_id(t, name).is_some(),
                    None => bicraft_dax::format_string_ref(name).is_none(),
                }
            }
            Expr::Unary { operand, .. } => self.reads(operand, names, out, d),
            Expr::Binary { lhs, rhs, .. } => self.reads(lhs, names, out, d) && self.reads(rhs, names, out, d),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().all(|b| self.reads(&b.value, names, out, d))
                    && self.reads(body, names, out, d)
            }
            Expr::TableCtor { rows: items, .. }
            | Expr::Tuple { items, .. }
            | Expr::Chain { operands: items, .. } => items.iter().all(|x| self.reads(x, names, out, d)),
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                match up.as_str() {
                    // every row, whatever the context; a constant of the grouping
                    "ALL" | "ALLNOBLANKROW" | "ALLEXCEPT" | "REMOVEFILTERS" | "ISINSCOPE" => return true,
                    // the relationships followed change; the rows or groups around a row; a value of
                    // its own each time; the model's description
                    "USERELATIONSHIP"
                    | "CROSSFILTER"
                    | "OFFSET"
                    | "INDEX"
                    | "WINDOW"
                    | "ISSUBTOTAL"
                    | "DETAILROWS"
                    | "RAND"
                    | "RANDBETWEEN"
                    | "SELECTEDMEASURE"
                    | "SELECTEDMEASURENAME"
                    | "ISSELECTEDMEASURE"
                    | "SELECTEDMEASUREFORMATSTRING" => return false,
                    _ if window::handles_scalar(&up) || up.starts_with("INFO.") => return false,
                    _ => {}
                }
                let pure = pure_function(&up, args.len());
                for a in args.iter().flatten() {
                    if let (false, Expr::Column { table: tn, name, .. }) = (pure, a)
                        && self.measure_def(tn.as_deref(), name).is_none()
                    {
                        match tn.as_deref().map(|t| self.table_id(t)) {
                            Some(Some(t)) => table(out, t),
                            // `[c]` of the rows iterated, whose table is named
                            None if iterates(&up) => {}
                            _ => return false,
                        }
                    }
                    if !self.reads(a, names, out, d) {
                        return false;
                    }
                }
                true
            }
        }
    }

    // --- a cell -------------------------------------------------------------------------------

    /// The value of `n` in cell `i`.
    fn cell(&mut self, n: &mut Node, cells: &mut Cells<'_>, i: usize) -> Done<V> {
        Ok(match n {
            Node::Const(v) => v.clone(),
            Node::Slot(k) => cells.slots.get(*k).cloned().ok_or(Halt::Leave)?,
            Node::Scan(plan) => {
                let g = cells.combos.get(i).and_then(|c| plan.group_of(c));
                self.plan_value(plan, g)?
            }
            Node::Fold(f) => {
                let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
                let mut own = 0usize;
                for (card, p) in &f.axes {
                    let code = combo.get(*p).copied().unwrap_or(0) as usize;
                    if code >= *card {
                        return Ok(V::Blank);
                    }
                    own = own.saturating_mul(*card).saturating_add(code);
                }
                f.buf.clear();
                f.buf.extend(f.groups.iter().map(|g| g.saturating_add(own)));
                cells.folded = cells.folded.saturating_add(f.buf.len());
                self.fold(f.agg, f.c, &f.d, &f.entry, &f.buf)?
            }
            Node::Values(v, keys) => {
                let k = keys.as_ref().map_or(i, |k| k.at(i));
                v.get(k).cloned().ok_or(Halt::Leave)?
            }
            Node::PerKey(p) => {
                let k = p.keys.at(i);
                if let Some(Some(v)) = p.known.get(k) {
                    return Ok(v.clone());
                }
                let v = self.in_cell(&p.at, cells, i, |eng, s, _| eng.scalar(&p.e, s))?;
                *p.known.get_mut(k).ok_or(Halt::Leave)? = Some(v.clone());
                v
            }
            Node::Calc(c) => {
                let k = c.keys.at(i);
                if let Some(None) = c.parts.get(k) {
                    let part = self.calc_part(c, cells, i)?;
                    *c.parts.get_mut(k).ok_or(Halt::Leave)? = Some(part);
                }
                match c.parts.get_mut(k) {
                    Some(Some(part)) => self.cell(part, cells, i)?,
                    _ => return Err(Halt::Leave),
                }
            }
            Node::One(o) => {
                let rows = self.cell(&mut o.rows, cells, i)?;
                if num(&rows)?.is_some_and(|n| n > 0.0) {
                    match o.value {
                        None => V::Bool(true),
                        Some((c, p)) => {
                            let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
                            self.value_of_code(c, combo.get(p).copied().ok_or(Halt::Leave)?)?
                        }
                    }
                } else {
                    self.in_cell(&o.at, cells, i, |eng, s, _| eng.scalar(&o.e, s))?
                }
            }
            Node::Sole(o) => self.sole_value(o, cells, i)?,
            Node::Own(c, p) => {
                let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
                self.value_of_code(*c, combo.get(*p).copied().ok_or(Halt::Leave)?)?
            }
            Node::Rank(r) => {
                let x = place_of(&self.cell(&mut r.value, cells, i)?)?;
                let k = r.keys.at(i);
                if let Some(None) = r.known.get(k) {
                    let among = self.in_cell(&r.at, cells, i, |eng, s, _| eng.rank_values(&r.args, s))?;
                    *r.known.get_mut(k).ok_or(Halt::Leave)? = Some(among.ok_or(Halt::Leave)?);
                }
                match r.known.get(k) {
                    Some(Some(among)) if !x.0.is_nan() => rank_among(among, x, r.asc, r.dense),
                    _ => return Err(Halt::Leave),
                }
            }
            Node::Later(l) => {
                let (e, at) = (Rc::clone(&l.0), l.1.clone());
                *n = self.node(&e, &at, cells)?;
                self.cell(n, cells, i)?
            }
            Node::Unary(op, x) => {
                let v = self.cell(x, cells, i)?;
                match op.as_str() {
                    "-" => negate(&v)?,
                    "+" => v,
                    "NOT" => V::Bool(!truth(&v)?),
                    _ => return Err(Halt::Leave),
                }
            }
            Node::Arith(op, a, b, sides) => {
                let a = self.cell(a, cells, i)?;
                let b = self.cell(b, cells, i)?;
                arith(op, &a, &b, |left| {
                    let (l, r) = &mut **sides;
                    let side = if left { l } else { r };
                    match side {
                        Side::Of(e) => {
                            let t = self.is_whole(e, &[]);
                            *side = Side::Known(t);
                            t
                        }
                        Side::Known(t) => *t,
                    }
                })?
            }
            Node::Compare(op, a, b) => {
                let a = self.cell(a, cells, i)?;
                let b = self.cell(b, cells, i)?;
                V::Bool(compares(self.lang, op, &a, &b).ok_or(Halt::Leave)?)
            }
            Node::Logic(and, a, b) => {
                let a = truth(&self.cell(a, cells, i)?)?;
                V::Bool(if a == *and {
                    truth(&self.cell(b, cells, i)?)?
                } else {
                    a
                })
            }
            Node::Divide(a, b, alt) => {
                let a = self.cell(a, cells, i)?;
                let b = self.cell(b, cells, i)?;
                match (divide(&a, &b)?, alt) {
                    (Some(v), _) => v,
                    (None, Some(alt)) => self.cell(alt, cells, i)?,
                    (None, None) => V::Blank,
                }
            }
            Node::If(c, yes, no) => match (truth(&self.cell(c, cells, i)?)?, no) {
                (true, _) => self.cell(yes, cells, i)?,
                (false, Some(no)) => self.cell(no, cells, i)?,
                (false, None) => V::Blank,
            },
            Node::Switch(v, cases, other) => {
                let v = self.cell(v, cells, i)?;
                for (w, x) in cases {
                    if strictly_equal(&v, &self.cell(w, cells, i)?)? {
                        return self.cell(x, cells, i);
                    }
                }
                match other {
                    Some(x) => self.cell(x, cells, i)?,
                    None => V::Blank,
                }
            }
            Node::Coalesce(xs) => {
                for x in xs {
                    let v = self.cell(x, cells, i)?;
                    if !v.is_blank() {
                        return Ok(v);
                    }
                }
                V::Blank
            }
            Node::IsBlank(x) => V::Bool(self.cell(x, cells, i)?.is_blank()),
            Node::Pure(p) => {
                for (x, (_, b)) in p.args.iter_mut().zip(&mut p.env) {
                    *b = Bind::C(self.cell(x, cells, i)?);
                }
                let s = Scope {
                    fc: &FCtx::default(),
                    rc: &[],
                    env: &p.env,
                    depth: p.depth,
                    mdepth: p.mdepth,
                };
                self.scalar(&p.e, &s)?
            }
            Node::Let(slots, body) => {
                for (k, x) in slots {
                    let v = self.cell(x, cells, i)?;
                    *cells.slots.get_mut(*k).ok_or(Halt::Leave)? = v;
                }
                self.cell(body, cells, i)?
            }
        })
    }
}

/// Whether the function evaluates its scalar arguments in the rows of its table.
fn iterates(up: &str) -> bool {
    matches!(
        up,
        "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" | "FILTER" | "ADDCOLUMNS"
    )
}

/// The value of a literal.
fn literal(e: &Expr) -> Option<V> {
    match e {
        Expr::Number { text, .. } => V::literal(text),
        Expr::Str { value, .. } => Some(V::Text(value.clone())),
        Expr::Bool { value, .. } => Some(V::Bool(*value)),
        _ => None,
    }
}

#[cfg(test)]
thread_local! {
    /// The path turned off (the cells one by one), and the results it gave (measures, scans shared
    /// by the contexts of a `CALCULATE`), for the tests.
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HITS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// Turns the path off (`true`) or on, on this thread (tests).
#[cfg(test)]
pub(in crate::preview) fn set_cells_off(off: bool) {
    OFF.with(|o| o.set(off));
}

/// Measures computed this way so far on this thread, and scans shared by contexts.
#[cfg(test)]
pub(in crate::preview::general) fn cells_hits() -> (usize, usize) {
    HITS.with(std::cell::Cell::get)
}

/// One more measure (`true`) or shared scan.
fn hit(_measure: bool) {
    #[cfg(test)]
    HITS.with(|h| {
        let (a, b) = h.get();
        h.set(if _measure { (a + 1, b) } else { (a, b + 1) });
    });
}

fn off() -> bool {
    #[cfg(test)]
    {
        OFF.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}
