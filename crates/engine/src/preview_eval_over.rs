//! Tables iterated in the cells of a grouping (`docs/storage-engine.md`, "Tables iterated in the
//! cells"): `AVERAGEX(VALUES(Store[Name]), [Price])` by product, `RANKX(ALLSELECTED(…), [Price])`,
//! and the same measures over the rows of a table (`ADDCOLUMNS`, `TOPN`).
//! Role: evaluate measure row (fast-path)
//!
//! A row of values iterated in a cell sees a filter context like a cell's: the filters of the
//! cell, those on the iterated columns replaced by the row's own values. So the rows of every cell
//! are the combinations of a finer grouping, over which [`super`] computes a measure at once:
//!
//! - the table iterated is the evaluator's own, once per different context it can see;
//! - the expression's tree is made over (the cell's codes it can see, the row's codes);
//! - the values of each cell's rows, in their order, go through the evaluator's own `SUMX`,
//!   `AVERAGEX`… or are the values `RANKX` ranks among.
//!
//! In a row, only a measure or `CALCULATE` turns the row into filters: the operators and pure
//! functions around them are read as they are, anything else gives up ([`Halt::Leave`]).
//!
//! `SELECTEDVALUE(Customer[City])` by customer ([`Sole`]) is read off the customers' own rows.

use bicraft_env::seams::Seam;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use bicraft_dax::ast::Expr;

use super::super::super::once::inside;
use super::super::super::{MAX_EXPR_DEPTH, Tab, arg, joined_order, need, place_of, truth};
use super::super::pure_function;
use super::rowaxes::{Listed, RowAxis, mapped, unseen};
use super::{
    At, CellItem, Cells, ColId, Combos, Done, Engine, FCtx, Halt, KeyOf, Keys, Level, MAX_MEASURES,
    MIN_CELLS, Names, Node, Reads, Side,
};
use super::{Fail, Lists, Ranked, STEP, Scope, TabId, V, off};
use crate::preview::{bound, seam};

/// Rows evaluated at a time.
const BLOCK: Seam = Seam::new("over::BLOCK", 1 << 19);

/// Most rows the tables of the different contexts hold together.
pub(super) const MAX_ROWS: usize = 1 << 24;

/// Rows of a table iterated alone up to which its scans are grouped by its filters' columns too.
const SMALL: Seam = seam("over::SMALL", 1 << 12, 64);

/// Cells from which the values each lists are read from one scan of all of them: it costs two or three
/// scans of one cell.
const MIN_LISTED: Seam = Seam::new("over::MIN_LISTED", 4);

/// Groups past which the grouping columns the rows imply are left out ([`Engine::implied`]).
const MANY_GROUPS: Seam = seam("over::MANY_GROUPS", 1 << 20, 64);

/// A table a row of another leads to (or its own): its columns, and the relationship that leads to it, from
/// which table.
pub(super) type Reached = (TabId, Arc<Vec<ColId>>, Option<(usize, TabId)>);

/// The columns a table's rows filter.
#[derive(Default)]
pub(super) struct Source {
    /// Those whose codes tell a row.
    pub(super) cols: Vec<ColId>,
    /// Those whose filters a row replaces.
    pub(super) replaced: HashSet<ColId>,
    /// The rows are those of a model table: `cols` are its key and those of the tables it leads to.
    pub(super) table: Option<TabId>,
    /// For each of these tables: its columns, and the relationship that leads to it.
    pub(super) rows: Vec<Reached>,
    /// The columns of a row of a model table read besides.
    pub(super) own: Vec<ColId>,
    /// The names of the columns `SUMMARIZE` or `ADDCOLUMNS` added to rows of values.
    pub(super) added: Vec<String>,
    /// The rows' values are those of their codes.
    pub(super) held: bool,
}

/// What is done to the rows iterated before they are.
enum Step<'e> {
    /// `FILTER`: those that meet the condition stay.
    Keep(&'e Expr),
    /// `ADDCOLUMNS`: a column of this name.
    Add(String, &'e Expr),
}

impl<'e> Step<'e> {
    /// The table that `e` filters or adds columns to, and how.
    fn of(e: &'e Expr) -> Option<(&'e Expr, Vec<Step<'e>>)> {
        let Expr::Call { name, args, .. } = e else {
            return None;
        };
        let steps = match (name.to_ascii_uppercase().as_str(), args.as_slice()) {
            ("FILTER", [Some(_), Some(keep)]) => vec![Step::Keep(keep)],
            ("ADDCOLUMNS", [Some(_), more @ ..]) if !more.is_empty() => {
                let pair = |p: &'e [Option<Expr>]| match p {
                    [Some(Expr::Str { value, .. }), Some(e)] => Some(Step::Add(value.clone(), e)),
                    _ => None,
                };
                more.chunks(2).map(pair).collect::<Option<Vec<_>>>()?
            }
            _ => return None,
        };
        Some((arg(args, 0)?, steps))
    }

    fn exprs(&self) -> Option<&'e Expr> {
        match self {
            Step::Keep(e) | Step::Add(_, e) => Some(e),
        }
    }
}

/// A column of the rows iterated that is none of the model's.
#[derive(Clone)]
pub(super) struct Added {
    name: String,
    /// The position of its value's place, and the values.
    pos: usize,
    vals: Rc<Vec<V>>,
    /// What it was made of, over the rows' other columns, when it is known.
    made: Option<Rc<Expr>>,
}

/// What a row iterated gives.
#[derive(Clone)]
pub(super) struct Own {
    /// Its columns whose values the codes give, with their positions in a combination.
    values: Vec<(ColId, usize)>,
    /// Those it filters.
    filters: Vec<ColId>,
    added: Vec<Added>,
    /// Its texts are shown, never compared.
    texts: bool,
}

impl Own {
    /// A row of the values of `c`, the first column of a combination.
    pub(super) fn of_column(c: ColId) -> Own {
        Own {
            values: vec![(c, 0)],
            filters: vec![c],
            added: Vec::new(),
            texts: false,
        }
    }

    fn added(&self, e: &Expr) -> Option<&Added> {
        let Expr::Column {
            table: None, name, ..
        } = e
        else {
            return None;
        };
        self.added
            .iter()
            .rev()
            .find(|a| a.name.eq_ignore_ascii_case(name))
    }

    /// `e` with the added columns written as what they are made of: what tells its type.
    fn written(&self, e: &Expr) -> Expr {
        mapped(e, &|x| Some(self.added(x)?.made.as_ref()?.as_ref().clone()))
    }
}

/// The rows of a table: their codes in each of its columns (those that tell a row, those read besides,
/// those added).
pub(super) struct Rows {
    pub(super) len: usize,
    pub(super) codes: Vec<Arc<Vec<u32>>>,
}

/// What a cell reads off its rows, for each different context it can see.
pub(super) struct Over<R> {
    pub(super) keys: Rc<Keys>,
    pub(super) of: Vec<R>,
}

/// Makes the values of a cell's rows, in their order, and how many rows there are into what it reads.
type Fold<'f, E, R> = dyn FnMut(&mut E, Vec<V>, usize) -> Done<R> + 'f;

/// `HASONEVALUE(c)` or `SELECTEDVALUE(c, …)`, `c` a column of the table of grouping columns.
pub(super) struct Sole {
    /// The call, for the cells this does not tell (the blank row, no row).
    e: Rc<Expr>,
    at: At,
    c: ColId,
    /// `SELECTEDVALUE`, with its alternate result.
    value: bool,
    alt: Option<Box<Node>>,
    /// The positions of the grouping columns of the table.
    axes: Vec<usize>,
    /// The code of `c` in the visible rows of each combination of their codes, or [`MANY`].
    of: HashMap<Vec<u32>, u32>,
}

const MANY: u32 = u32::MAX;

impl Keys {
    /// A cell of key `k`.
    pub(super) fn a_cell(&self, k: usize) -> Option<usize> {
        match self.of {
            KeyOf::Each => Some(k),
            _ => self.first.get(k).copied(),
        }
    }
}

impl Engine<'_, '_> {
    // --- an expression in a row -----------------------------------------------------------------

    /// `e` in the rows iterated (`at.row`): what does not turn the row into filters is read in the
    /// context around the rows, which only values, operators and pure functions do not see.
    pub(super) fn row_node(&mut self, e: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        let Some(own) = &at.row else {
            return Err(Halt::Leave);
        };
        let filtered = || At {
            row: None,
            ..at.clone()
        };
        match e {
            Expr::Column { table, name, .. } if self.measure_def(table.as_deref(), name).is_some() => {
                // (a measure and a column added of one name)
                if own.added(e).is_some() {
                    return Err(Halt::Leave);
                }
                self.node(e, &filtered(), cells)
            }
            Expr::Column { .. } if own.added(e).is_some() => {
                let a = own.added(e).ok_or(Halt::Leave)?;
                Ok(Node::Lookup(Rc::clone(&a.vals), a.pos))
            }
            Expr::Column { .. } => {
                let c = self.col_ref(e).ok_or(Halt::Leave)?;
                let own_texts = own.texts;
                let own = own
                    .values
                    .iter()
                    .find(|(x, _)| *x == c)
                    .copied()
                    .ok_or(Halt::Leave)?;
                // (a text beside a constant is compared as its column stores it)
                let d = self.col(c)?;
                if d.values.texts() && !own_texts {
                    return Err(Halt::Leave);
                }
                Ok(Node::Own(own.0, own.1))
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                if let Some(calc) = self.of_related(e) {
                    return self.node(&calc, at, cells);
                }
                if let ("ISBLANK" | "RELATED", [Some(x @ Expr::Column { .. })]) =
                    (up.as_str(), args.as_slice())
                    && let Some(c) = self.col_ref(x)
                    && let Some((c, p)) = own.values.iter().find(|(o, _)| *o == c).copied()
                {
                    if up == "ISBLANK" {
                        return Ok(Node::IsBlank(Box::new(Node::Own(c, p))));
                    }
                    if self.col(c)?.values.texts() {
                        return Err(Halt::Leave);
                    }
                    return Ok(Node::Own(c, p));
                }
                if up == "CALCULATE" {
                    // the filter arguments see the row, not its filters
                    let own = Rc::clone(own);
                    for f in args.iter().skip(1).flatten() {
                        if !self.rowless_filter(f, &at.names.env)
                            && !self.sees_values(f)
                            && !self.sees_no_row(f, &own, at)?
                        {
                            return Err(Halt::Leave);
                        }
                    }
                    return self.node(e, &filtered(), cells);
                }
                if up == "IF.EAGER" || pure_function(&up, args.len()) {
                    return match self.call_node(e, name, args, at, cells) {
                        Err(Halt::Leave) => self.told_node(e, &own.filters, at),
                        r => r,
                    };
                }
                self.told_node(e, &own.filters, at)
            }
            // (the type of an added column's numbers is that of what it is made of)
            Expr::Binary { op, lhs, rhs, .. }
                if matches!(op.as_str(), "+" | "-" | "*" | "/")
                    && [lhs, rhs].iter().any(|x| names_added(x, own, 0)) =>
            {
                let known = [lhs, rhs].map(|x| {
                    let of = own.written(x);
                    (!names_added(&of, own, 0)).then_some(of)
                });
                let [Some(l), Some(r)] = known else {
                    return Err(Halt::Leave);
                };
                let mut node = self.shaped(e, at, cells)?;
                if let Node::Arith(_, _, _, sides) = &mut node {
                    let of = |e: Expr| Side::Of(Box::new(e), Rc::clone(&at.names));
                    **sides = (of(l), of(r));
                }
                Ok(node)
            }
            _ => self.shaped(e, at, cells),
        }
    }

    /// Whether the filter argument `f` is the same in the context around the rows and in that a row
    /// makes: it reads no row, and no table the filters of a row reach.
    fn sees_no_row(&mut self, f: &Expr, own: &Own, at: &At) -> Done<bool> {
        if !self.alike_filter(f, &own.filters, 0) {
            return Ok(false);
        }
        let mut reads = Reads::default();
        if !self.filter_reads(f, &at.names, &mut reads, 0) {
            return Ok(false);
        }
        for t in reads.tables {
            let reach = self.reach(&at.level.fc, t)?;
            for c in &own.filters {
                if reach.get(self.col_table(*c)?).copied().unwrap_or(true) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// The values of `e` in the rows `combos` (codes of the axes of `level`), each a row of the
    /// columns `own`.
    fn row_values(
        &mut self,
        e: &Expr,
        level: &Rc<Level>,
        own: &Rc<Own>,
        around: &At,
        given: &[(Rc<Vec<V>>, usize)],
        combos: &Combos,
    ) -> Done<Vec<V>> {
        let at = At {
            level: Rc::clone(level),
            row: Some(Rc::clone(own)),
            ..around.clone()
        };
        let mut cells = Cells::of(combos);
        // the variables of the cell around the rows, by their place among its values
        let mut slots = Vec::with_capacity(given.len());
        for (k, (vals, p)) in given.iter().enumerate() {
            cells.slots.push(V::Blank);
            cells.given.push((Rc::new(e.clone()), at.clone()));
            cells.fixed.insert(k, (Rc::clone(vals), *p));
            slots.push((k, Node::Lookup(Rc::clone(vals), *p)));
        }
        let mut node = self.node(e, &at, &mut cells)?;
        if !slots.is_empty() {
            node = Node::Let(slots, Box::new(node));
        }
        self.cell_all(&mut node, &mut cells)
    }

    /// The columns and codes of the rows of `t`, iterated in `fc`; `None`: a table with other
    /// columns than those of the model, or whose rows no codes tell. `exprs`: what is evaluated in them;
    /// `values`: the values of the added columns met so far.
    fn source_of(
        &mut self,
        t: &Tab,
        fc: &FCtx,
        exprs: &[&Expr],
        values: &mut Vec<Listed>,
    ) -> Done<(Source, Rows)> {
        match t {
            Tab::Tuples {
                cols,
                rows,
                levels: None,
            } => {
                let mut source = Source {
                    held: true,
                    ..Source::default()
                };
                let mut added = Vec::new();
                let mut codes = Vec::with_capacity(cols.len());
                for (i, col) in cols.iter().enumerate() {
                    let Some(c) = col.lin else {
                        source.added.push(col.name.clone().ok_or(Halt::Leave)?);
                        added.push(i);
                        continue;
                    };
                    if !source.replaced.insert(c) || !self.own_keys(c)? {
                        return Err(Halt::Leave);
                    }
                    source.cols.push(c);
                    if let Some(known) = rows.codes_of(i, c) {
                        codes.push(Arc::clone(known));
                        continue;
                    }
                    source.held = false;
                    let mut found = Vec::with_capacity(rows.len());
                    for r in rows.iter() {
                        let code = self.code_of(c, r.get(i).unwrap_or(&V::Blank))?;
                        found.push(code.ok_or(Halt::Leave)?);
                    }
                    codes.push(Arc::new(found));
                }
                if source.cols.is_empty() {
                    return Err(Halt::Leave);
                }
                values.resize_with(added.len(), Listed::default);
                codes.extend(self.listed_codes(t, &added, values)?);
                let len = rows.len();
                Ok((source, Rows { len, codes }))
            }
            Tab::Rows {
                table,
                rows,
                ext: None,
            } => self.source_of_rows(*table, rows, fc, exprs),
            _ => Err(Halt::Leave),
        }
    }

    /// Whether a key tells each row of `t`, and of each table it leads to.
    pub(super) fn keyed(&mut self, fc: &FCtx, t: TabId) -> Result<bool, Fail> {
        for (d, _) in self.expanded_in(fc, t) {
            if self.unique_col(d)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether the rows of `src` can be told by codes, as far as its form says: those of a model table only
    /// for an expression of `exprs` that turns a row into filters.
    fn may_tell(&mut self, src: &Expr, fc: &FCtx, exprs: &[&Expr]) -> Result<bool, Fail> {
        let mut e = src;
        for _ in 0..MAX_EXPR_DEPTH {
            match e {
                Expr::Name { name, .. } => {
                    return match self.table_id(name) {
                        Some(t) => Ok(self.rows(t)? <= bound(MAX_ROWS, 64)
                            && exprs.iter().any(|e| self.filters_by_row(e, 0))
                            && self.keyed(fc, t)?),
                        None => Ok(true),
                    };
                }
                Expr::Call { name, args, .. }
                    if [
                        "FILTER",
                        "VALUES",
                        "DISTINCT",
                        "ALL",
                        "ALLSELECTED",
                        "CALCULATETABLE",
                    ]
                    .iter()
                    .any(|f| name.eq_ignore_ascii_case(f)) =>
                {
                    match arg(args, 0) {
                        Some(x) => e = x,
                        None => return Ok(false),
                    }
                }
                _ => return Ok(true),
            }
        }
        Ok(false)
    }

    /// Whether `e`, or a measure it uses, names the table `t` or a column of it.
    fn names_table(&mut self, e: &Expr, t: TabId, seen: &mut HashSet<String>, depth: usize) -> bool {
        if depth > MAX_EXPR_DEPTH {
            return true;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => false,
            Expr::Name { name, .. } => self.table_id(name) == Some(t),
            Expr::Column { table, name, .. } => match self.measure_def(table.as_deref(), name) {
                Some(def) => {
                    let new = seen.insert(def.name.to_lowercase());
                    new && def.expr.as_ref().is_none_or(|b| self.names_table(b, t, seen, d))
                }
                None => table.as_deref().is_none_or(|n| self.table_id(n) == Some(t)),
            },
            _ => inside(e).into_iter().any(|x| self.names_table(x, t, seen, d)),
        }
    }

    // --- the rows of a table ----------------------------------------------------------------------

    /// `body` for each row of `t` in `s` (context transition), computed over the rows at once;
    /// `None`: the rows are evaluated one by one.
    #[track_caller]
    pub(in crate::preview::general) fn each_cells(
        &mut self,
        t: &Tab,
        body: &Expr,
        s: &Scope,
    ) -> Result<Option<Vec<V>>, Fail> {
        let door = self.enter();
        let r = self.each_cells_inside(t, body, s);
        self.leave(door);
        r
    }

    fn each_cells_inside(&mut self, t: &Tab, body: &Expr, s: &Scope) -> Result<Option<Vec<V>>, Fail> {
        if off()
            || self.store.is_none()
            || !self.groups.is_empty()
            || !s.rc.is_empty()
            || t.len() < MIN_CELLS
            || t.len() == 0
            || self.reads_a_source()
            // (a column of the rows needs no filter)
            || matches!(body, Expr::Column { table, name, .. }
                if self.measure_def(table.as_deref(), name).is_none())
        {
            return Ok(None);
        }
        let (work, refused, began) = (self.work, self.mem.refused, Instant::now());
        match self.each_told(t, body, s) {
            Ok(v) => {
                hit(0);
                Ok(Some(v))
            }
            Err(Halt::Stop(f)) => Err(f),
            Err(Halt::Leave) => {
                self.work = work;
                self.mem.refused = refused;
                self.start = self.start.checked_add(began.elapsed()).unwrap_or(self.start);
                Ok(None)
            }
        }
    }

    fn each_told(&mut self, t: &Tab, body: &Expr, s: &Scope) -> Done<Vec<V>> {
        if let Tab::Rows { table, .. } = t
            && (!self.filters_by_row(body, 0) || !self.keyed(s.fc, *table)?)
        {
            return Err(Halt::Leave);
        }
        let mut values = Vec::new();
        let (source, rows) = self.source_of(t, s.fc, &[body], &mut values)?;
        let mut fc = s.fc.child();
        self.remove_cols(&mut fc.filters, &source.replaced)?;
        if let [key] = source.cols.as_slice()
            && !self.names_table(body, self.col_table(*key)?, &mut HashSet::new(), 0)
        {
            self.drop_implied_filters(t, *key, &mut fc)?;
        }
        let level = Rc::new(Level {
            fc,
            axes: source.cols.iter().copied().zip(0..).collect(),
            rows: source.axes(0),
            // a small table is often iterated again in the next cell, under another filter: a scan
            // grouped by the filter's column serves them all ([`Engine::folded`])
            parts: if rows.len <= SMALL.get() { 2 } else { 1 },
        });
        let own = Rc::new(source.own(0, values));
        let around = At {
            level: Rc::clone(&level),
            names: Rc::new(Names {
                env: s.env.clone(),
                slots: vec![None; s.env.len()],
            }),
            depth: s.depth,
            mdepth: s.mdepth,
            in_model: false,
            row: None,
            own: Rc::new(own.values.clone()),
        };
        let width = rows.codes.len();
        let charge = self.charge_bytes(
            &|| format!("the values of a measure over {} rows", rows.len),
            rows.len
                .saturating_mul(width.saturating_mul(4).saturating_add(std::mem::size_of::<V>())),
        )?;
        self.tick(rows.len)?;
        let mut combos = Combos::with_capacity(width, rows.len);
        let mut combo = Vec::with_capacity(width);
        for i in 0..rows.len {
            rows.push_to(i, &mut combo);
            combos.push(&combo);
            combo.clear();
        }
        // what `ALLSELECTED` restores in the rows ([`Engine::each_with`])
        let shadow = if self.shadow && self.reads_shown(body, 0, &mut HashSet::new()) {
            let sc = self.shadow_of(s.fc, t)?;
            Some(std::mem::replace(&mut self.outer, sc))
        } else {
            None
        };
        let v = self.row_values(body, &level, &own, &around, &[], &combos);
        if let Some(o) = shadow {
            self.outer = o;
        }
        drop(charge);
        v
    }

    /// Whether `item` iterates another table than the rows of one of the model, through the
    /// measures it uses, each looked into once (`seen`).
    pub(in crate::preview::general) fn iterates_values(
        &mut self,
        item: CellItem<'_>,
        seen: &mut HashSet<String>,
        depth: usize,
    ) -> bool {
        let d = depth.saturating_add(1);
        let e = match item {
            CellItem::Expr(e) => e,
            CellItem::Measure(def) => {
                return seen.insert(def.name.to_lowercase())
                    && def
                        .expr
                        .as_ref()
                        .is_some_and(|e| self.iterates_values(CellItem::Expr(e), seen, d));
            }
            CellItem::Agg(..) => return false,
        };
        if depth > MAX_MEASURES {
            return false;
        }
        match e {
            Expr::Column { table, name, .. } => self
                .measure_def(table.as_deref(), name)
                .is_some_and(|def| self.iterates_values(CellItem::Measure(&def), seen, d)),
            Expr::Call { name, args, .. }
                if [
                    "SUMX",
                    "AVERAGEX",
                    "MINX",
                    "MAXX",
                    "COUNTX",
                    "COUNTAX",
                    "COUNTROWS",
                    "RANKX",
                    "CONCATENATEX",
                ]
                .iter()
                .any(|f| name.eq_ignore_ascii_case(f)) =>
            {
                let mut src = arg(args, 0);
                while let Some(Expr::Call { name, args, .. }) = src
                    && name.eq_ignore_ascii_case("FILTER")
                {
                    src = arg(args, 0);
                }
                src.is_some_and(|x| !matches!(x, Expr::Name { .. })) || self.keeps_by_value(e)
            }
            _ => {
                self.keeps_by_value(e)
                    || inside(e)
                        .into_iter()
                        .any(|x| self.iterates_values(CellItem::Expr(x), seen, d))
            }
        }
    }

    // --- a table in each cell -----------------------------------------------------------------------

    /// Each of `bodies` for each row of `src` after `steps`, in each different context the cells see there,
    /// given to `fold` one after the other, each in the rows' order.
    fn over<R: Clone>(
        &mut self,
        src: &Expr,
        steps: &[Step<'_>],
        bodies: &[&Expr],
        at: &At,
        cells: &mut Cells<'_>,
        fold: &mut Fold<'_, Self, R>,
    ) -> Done<Over<R>> {
        let exprs: Vec<&Expr> = (steps.iter().flat_map(Step::exprs))
            .chain(bodies.iter().copied())
            .collect();
        if at.row.is_some()
            || at.names.in_expr(src)
            // `ALLSELECTED` in a row restores the context of the iteration, another in each cell
            || self.shadow && !self.pure_exprs(&exprs)
            || !self.may_tell(src, &at.level.fc, &exprs)?
        {
            return Err(Halt::Leave);
        }
        // the tables, each once
        let seen = match src {
            // (what the query or the visual selects, whatever the cell)
            Expr::Call { name, .. } if name.eq_ignore_ascii_case("ALLSELECTED") => Vec::new(),
            _ => self.touched(src, false, at)?,
        };
        let of_tables = self.keys(&seen, cells)?;
        let mut source: Option<Source> = None;
        let mut tables: Vec<Rows> = Vec::new();
        let mut same: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut table_of = Vec::with_capacity(of_tables.count);
        let mut held = 0usize;
        let mut values = Vec::new();
        for k in 0..of_tables.count {
            let i = of_tables.a_cell(k).ok_or(Halt::Leave)?;
            let listed = std::mem::replace(&mut self.cells_listed, of_tables.count >= MIN_LISTED.get());
            let t = self.in_cell(at, cells, i, |eng, s, _| eng.table(src, s));
            self.cells_listed = listed;
            let t = t?;
            let (got, rows) = self.source_of(&t, &at.level.fc, &exprs, &mut values)?;
            match &mut source {
                None => source = Some(got),
                Some(s) if s.cols == got.cols && s.table == got.table && s.added == got.added => {
                    s.held &= got.held;
                }
                Some(_) => return Err(Halt::Leave),
            }
            self.tick(rows.len.saturating_add(1))?;
            let alike = same.entry(rows.hash()).or_default();
            let known = alike
                .iter()
                .copied()
                .find(|x| tables.get(*x).is_some_and(|t| t.codes == rows.codes));
            table_of.push(known.unwrap_or_else(|| {
                alike.push(tables.len());
                held = held.saturating_add(rows.len);
                tables.push(rows);
                tables.len().saturating_sub(1)
            }));
            if held > bound(MAX_ROWS, 64) {
                return Err(Halt::Leave);
            }
        }
        let source = source.ok_or(Halt::Leave)?;
        let handed = self.handed(&exprs, at, cells)?;
        // the context of a row: the cell's, its filters on the iterated columns replaced
        let mut fc = at.level.fc.child();
        self.remove_cols(&mut fc.filters, &source.replaced)?;
        let kept = at.level.axes.iter().filter(|(c, _)| !source.replaced.contains(c));
        let mut level = Level {
            fc,
            axes: kept.copied().collect(),
            rows: Vec::new(),
            parts: 1,
        };
        let inner = At {
            level: Rc::new(Level {
                fc: level.fc.child(),
                axes: level.axes.clone(),
                rows: Vec::new(),
                parts: 1,
            }),
            names: Rc::new(unseen(&at.names)),
            ..at.clone()
        };
        let mut sees = Vec::new();
        for e in &exprs {
            sees.extend(self.touched(e, false, &inner)?);
        }
        level.axes.retain(|(_, p)| sees.contains(p));
        // the rows around that stay, by their places among these axes, but for the columns replaced
        for r in &at.level.rows {
            let left: Vec<ColId> = (r.cols.iter().copied())
                .filter(|c| !source.replaced.contains(c))
                .collect();
            match level.axes.iter().position(|(_, p)| *p == r.pos) {
                Some(pos) => level.rows.push(RowAxis {
                    pos,
                    cols: match left.len() == r.cols.len() {
                        true => Arc::clone(&r.cols),
                        false => Arc::new(left),
                    },
                    ..r.clone()
                }),
                // (what is left of a row without its key is a filter on other columns)
                None if !left.is_empty() && source.replaced.contains(&r.key) => return Err(Halt::Leave),
                None => {}
            }
        }
        // the different (codes seen, values of variables, table)
        let codes_seen = level.axes.iter().map(|(_, p)| *p);
        let mut all: Vec<usize> = codes_seen
            .chain(seen)
            .chain(handed.seen.iter().copied())
            .collect();
        all.sort_unstable();
        all.dedup();
        let keys = self.keys(&all, cells)?;
        let mut ids: HashMap<(usize, Vec<u32>), usize> = HashMap::new();
        let mut group_of = Vec::with_capacity(keys.count);
        let mut groups: Vec<(usize, Vec<u32>)> = Vec::new();
        self.tick(keys.count)?;
        for k in 0..keys.count {
            let i = keys.a_cell(k).ok_or(Halt::Leave)?;
            let table = table_of.get(of_tables.at(i)).copied().ok_or(Halt::Leave)?;
            let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
            let mut codes: Vec<u32> = level
                .axes
                .iter()
                .map(|(_, p)| combo.get(*p).copied().unwrap_or(0))
                .collect();
            for (_, _, places) in &handed.vars {
                codes.push(places.get(handed.keys.at(i)).copied().ok_or(Halt::Leave)?);
            }
            let id = *ids.entry((table, codes)).or_insert_with_key(|key| {
                groups.push(key.clone());
                groups.len().saturating_sub(1)
            });
            group_of.push(id);
        }
        drop(ids);
        self.implied(&mut level, &source, &tables, &mut groups, &exprs)?;
        // (the places move when some are left out)
        let axes = &level.axes;
        level
            .rows
            .retain_mut(|r| match axes.iter().position(|(c, _)| *c == r.key) {
                Some(pos) => {
                    r.pos = pos;
                    true
                }
                None => false,
            });
        // their rows, a block of groups at a time
        let first = level.axes.len();
        let ahead = first.saturating_add(handed.vars.len());
        let told = ahead.saturating_add(tables.first().map_or(0, |t| t.codes.len()));
        let added = steps.iter().filter(|s| matches!(s, Step::Add(..))).count();
        let width = told.saturating_add(added);
        let before = level.axes.iter().map(|(c, _)| *c).zip(0..);
        level.axes = before.chain(source.cols.iter().copied().zip(ahead..)).collect();
        level.rows.extend(source.axes(ahead));
        let own = source.own(ahead, values);
        let level = Rc::new(level);
        let given: Vec<(Rc<Vec<V>>, usize)> = (handed.vars.iter())
            .map(|(_, vals, _)| Rc::clone(vals))
            .zip(first..)
            .collect();
        let at = &At {
            names: Rc::new(handed.names(&at.names, first)),
            own: Rc::new(own.values.clone()),
            ..at.clone()
        };
        let mut out = Vec::with_capacity(groups.len());
        let mut from = 0usize;
        while from < groups.len() {
            let mut lens = Vec::new();
            let mut total = 0usize;
            for (t, _) in groups.iter().skip(from) {
                let len = tables.get(*t).map_or(0, |t| t.len);
                if !lens.is_empty() && total.saturating_add(len) > BLOCK.get() {
                    break;
                }
                total = total.saturating_add(len);
                lens.push(len);
            }
            self.tick(total)?;
            let charge = self.charge_bytes(
                &|| format!("the values of a measure over {total} rows"),
                total.saturating_mul(width.saturating_mul(8).saturating_add(std::mem::size_of::<V>())),
            )?;
            let mut combos = Combos::with_capacity(told, total);
            let mut combo = Vec::with_capacity(told);
            for (t, codes) in groups.iter().skip(from).take(lens.len()) {
                let rows = tables.get(*t).ok_or(Halt::Leave)?;
                for i in 0..rows.len {
                    combo.extend_from_slice(codes);
                    rows.push_to(i, &mut combo);
                    combos.push(&combo);
                    combo.clear();
                }
            }
            let mut own = own.clone();
            for step in steps {
                if combos.len() == 0 {
                    break;
                }
                let here = Rc::new(own.clone());
                match step {
                    Step::Keep(keep) => {
                        let passes = self.row_values(keep, &level, &here, at, &given, &combos)?;
                        let mut left = Combos::with_capacity(combos.width, combos.len());
                        let mut passes = combos.iter().zip(passes);
                        for len in &mut lens {
                            let before = left.len();
                            for (combo, pass) in passes.by_ref().take(*len) {
                                if truth(&pass)? {
                                    left.push(combo);
                                }
                            }
                            *len = left.len().saturating_sub(before);
                        }
                        drop(passes);
                        combos = left;
                    }
                    Step::Add(name, value) => {
                        let vals = self.row_values(value, &level, &here, at, &given, &combos)?;
                        let mut listed = Listed::default();
                        let mut wider = Combos::with_capacity(combos.width.saturating_add(1), combos.len());
                        for (row, v) in combos.iter().zip(&vals) {
                            combo.extend_from_slice(row);
                            combo.push(listed.place(v)?);
                            wider.push(&combo);
                            combo.clear();
                        }
                        let made = Rc::new(own.written(value));
                        own.added.push(Added {
                            name: name.clone(),
                            pos: combos.width,
                            vals: listed.into_values(),
                            made: Some(made),
                        });
                        combos = wider;
                    }
                }
            }
            // (the conditions and the columns added compare texts, or may)
            own.texts = bodies.iter().all(|e| shows_texts(e));
            let own = Rc::new(own);
            let mut values = Vec::with_capacity(bodies.len());
            for body in bodies {
                values.push(
                    match combos.len() {
                        0 => Vec::new(),
                        _ => self.row_values(body, &level, &own, at, &given, &combos)?,
                    }
                    .into_iter(),
                );
            }
            for len in &lens {
                let vals = values.iter_mut().flat_map(|v| v.by_ref().take(*len)).collect();
                out.push(fold(self, vals, *len)?);
            }
            drop(charge);
            from = from.saturating_add(lens.len());
        }
        let of = group_of
            .into_iter()
            .map(|g| out.get(g).cloned().ok_or(Halt::Leave))
            .collect::<Done<Vec<R>>>()?;
        hit(1);
        Ok(Over { keys, of })
    }

    /// Leaves out of `level` the grouping columns of a table whose key the rows hold, when every row
    /// has the cell's own value there (the customers of a city, by city): the row's filter says
    /// as much, and customers by city are more groups than a scan has.
    fn implied(
        &mut self,
        level: &mut Level,
        source: &Source,
        tables: &[Rows],
        groups: &mut [(usize, Vec<u32>)],
        exprs: &[&Expr],
    ) -> Done<()> {
        let mut size = 1usize;
        for c in level.axes.iter().map(|(c, _)| c).chain(&source.cols) {
            size = size.saturating_mul(self.col(*c)?.values.len().max(1));
        }
        if size <= MANY_GROUPS.get() {
            return Ok(());
        }
        for (j, key) in source.cols.iter().enumerate() {
            let t = self.col_table(*key)?;
            if self.unique_col(t)? != Some(*key) {
                let (d, n) = (self.col(*key)?, self.rows(t)?);
                if d.values.len() != n.saturating_add(1) || self.blank_code_kept(&d)? {
                    continue;
                }
            }
            let d = self.col(*key)?;
            let Some(row_of) = d.rows_of_codes() else {
                continue;
            };
            let mut a = 0usize;
            while let Some((c, _)) = level.axes.get(a).copied() {
                let mut same = self.col_table(c)? == t;
                if same {
                    let of = self.col(c)?;
                    for (table, codes) in groups.iter() {
                        let rows = tables
                            .get(*table)
                            .and_then(|r| r.codes.get(j))
                            .ok_or(Halt::Leave)?;
                        self.tick(rows.len())?;
                        let code = codes.get(a).copied();
                        // (the blank row has no row of its own)
                        same = rows.iter().all(|k| {
                            let row = row_of.get(*k as usize).filter(|r| **r != u32::MAX);
                            *k != 0 && row.and_then(|r| of.codes.get(*r as usize)) == code
                        });
                        if !same {
                            break;
                        }
                    }
                }
                if same
                    && !exprs
                        .iter()
                        .any(|e| self.names_table(e, t, &mut HashSet::new(), 0))
                {
                    level.axes.remove(a);
                    for (_, codes) in groups.iter_mut() {
                        codes.remove(a);
                    }
                } else {
                    a = a.saturating_add(1);
                }
            }
        }
        Ok(())
    }

    /// `SUMX`, `AVERAGEX`… or `COUNTROWS(FILTER(…))` (`f`) of the rows of a table in each cell.
    pub(super) fn over_node(
        &mut self,
        f: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        match self.per_cell(f, args, at, cells) {
            Err(Halt::Leave) => {}
            r => return r,
        }
        let src = need(args, 0, f)?;
        let body = match f {
            "COUNTROWS" => None,
            _ => Some(need(args, 1, f)?),
        };
        let bodies: Vec<&Expr> = body.into_iter().collect();
        let mut fold = |eng: &mut Self, vals: Vec<V>, len: usize| -> Done<V> {
            Ok(match body {
                None if len == 0 => V::Blank,
                None => V::Num(len as f64),
                Some(body) => eng.iterate_agg(f, vals, (src, body), &at.names.env)?,
            })
        };
        let o = self.over_steps(src, &bodies, at, cells, &mut fold)?;
        Ok(Node::Values(o.of, Some(o.keys)))
    }

    /// [`Engine::over`] for the rows of `src`: the conditions of `FILTER` and the columns of `ADDCOLUMNS` in
    /// the rows too, when they are their measures (all of them, then the last one), else as its table has them.
    pub(super) fn over_steps<R: Clone>(
        &mut self,
        src: &Expr,
        bodies: &[&Expr],
        at: &At,
        cells: &mut Cells<'_>,
        fold: &mut Fold<'_, Self, R>,
    ) -> Done<Over<R>> {
        let written = self.groups_written(src, 0);
        let mut steps = Vec::new();
        let mut t = written.as_ref().unwrap_or(src);
        let mut last = None;
        while let Some((x, step)) = Step::of(t) {
            steps.splice(0..0, step);
            t = x;
            last.get_or_insert((x, steps.len()));
        }
        if let Some((x, n)) = last {
            match self.over(t, &steps, bodies, at, cells, fold) {
                Err(Halt::Leave) => {}
                r => return r,
            }
            if steps.len() > n {
                let own = steps.get(steps.len().saturating_sub(n)..).unwrap_or_default();
                match self.over(x, own, bodies, at, cells, fold) {
                    Err(Halt::Leave) => {}
                    r => return r,
                }
            }
        }
        if bodies.is_empty() {
            return Err(Halt::Leave);
        }
        self.over(src, &[], bodies, at, cells, fold)
    }

    /// `CONCATENATEX` of the rows of a table in each cell.
    pub(super) fn joined_node(
        &mut self,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let (src, body) = (need(args, 0, "CONCATENATEX")?, need(args, 1, "CONCATENATEX")?);
        let delim = match arg(args, 2) {
            None => String::new(),
            Some(Expr::Str { value, .. }) => value.clone(),
            Some(_) => return Err(Halt::Leave),
        };
        let keys = joined_order(args);
        let mut bodies = vec![body];
        bodies.extend(keys.iter().map(|(k, _)| *k));
        let descending: Vec<bool> = keys.iter().map(|(_, desc)| *desc).collect();
        let mut fold = |eng: &mut Self, vals: Vec<V>, len: usize| -> Done<V> {
            let mut vals = vals.into_iter();
            let mut rows: Vec<(V, Vec<V>)> = vals.by_ref().take(len).map(|v| (v, Vec::new())).collect();
            for _ in &descending {
                for ((_, of), k) in rows.iter_mut().zip(vals.by_ref().take(len)) {
                    of.push(k);
                }
            }
            Ok(eng.joined(&rows, &descending, &delim)?)
        };
        let o = self.over_steps(src, &bodies, at, cells, &mut fold)?;
        Ok(Node::Values(o.of, Some(o.keys)))
    }

    /// The values `RANKX(src, body)` ranks among in each cell ([`Engine::rank_values`]).
    pub(super) fn over_ranked(
        &mut self,
        src: &Expr,
        body: &Expr,
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Lists> {
        let mut fold = |_: &mut Self, vals: Vec<V>, _: usize| -> Done<Option<Arc<Ranked>>> {
            let mut ys = Vec::with_capacity(vals.len());
            for v in &vals {
                let y = place_of(v)?;
                if y.0.is_nan() {
                    return Err(Halt::Leave);
                }
                ys.push(y);
            }
            Ok(Some(Arc::new(Ranked::new(ys))))
        };
        // (the members a `FILTER` keeps by a measure are conditions of the rows, not asked for one by one)
        let o = self.over_steps(src, &[body], at, cells, &mut fold)?;
        Ok((o.keys, o.of))
    }

    // --- another column of the grouping's table ---------------------------------------------------

    /// `HASONEVALUE` or `SELECTEDVALUE` (`up`) of a column of the table of grouping columns, no
    /// other of which reaches it: the values in the table's rows with the cell's codes.
    pub(super) fn sole_node(
        &mut self,
        e: &Expr,
        up: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let c = self.col_arg(need(args, 0, up)?, &[], up)?;
        let t = self.col_table(c)?;
        let reach = self.reach(&at.level.fc, t)?;
        let mut axes = Vec::new();
        let mut datas = Vec::new();
        for (g, p) in &at.level.axes {
            let from = self.col_table(*g)?;
            if from == t {
                if !self.own_keys(*g)? {
                    return Err(Halt::Leave);
                }
                axes.push(*p);
                datas.push(self.col(*g)?);
            } else if reach.get(from).copied().unwrap_or(true) {
                return Err(Halt::Leave);
            }
        }
        if axes.is_empty() || !self.own_keys(c)? {
            return Err(Halt::Leave);
        }
        let rows = self.visible_rows(&at.level.fc, t)?;
        self.tick(rows.len())?;
        let d = self.col(c)?;
        let charge = self.charge_bytes(
            &|| format!("the values of a column in {} rows", rows.len()),
            rows.len().saturating_mul(64),
        )?;
        let mut of: HashMap<Vec<u32>, u32> = HashMap::new();
        for r in rows.iter().map(|r| *r as usize) {
            let key = datas.iter().map(|d| d.codes.get(r).unwrap_or(0)).collect();
            let code = d.codes.get(r).ok_or(Halt::Leave)?;
            let one = of.entry(key).or_insert(code);
            if *one != code {
                *one = MANY;
            }
        }
        cells.charges.push(charge);
        let value = up == "SELECTEDVALUE";
        let d = at.deeper();
        Ok(Node::Sole(Box::new(Sole {
            e: Rc::new(e.clone()),
            at: at.clone(),
            c,
            value,
            alt: arg(args, 1)
                .filter(|_| value)
                .map(|x| Box::new(self.later(x, &d))),
            axes,
            of,
        })))
    }

    /// The value of `o` in cell `i`.
    pub(super) fn sole_value(&mut self, o: &mut Sole, cells: &mut Cells<'_>, i: usize) -> Done<V> {
        let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
        let key: Vec<u32> = o
            .axes
            .iter()
            .map(|p| combo.get(*p).copied().unwrap_or(0))
            .collect();
        // (with a blank, the row unmatched facts have may be visible too)
        let one = o.of.get(&key).copied().filter(|_| !key.contains(&0));
        match (one, o.value, &mut o.alt) {
            (None, _, _) => self.in_cell(&o.at, cells, i, |eng, s, _| eng.scalar(&o.e, s)),
            (Some(code), false, _) => Ok(V::Bool(code != MANY)),
            (Some(MANY), true, Some(alt)) => self.cell(alt, cells, i),
            (Some(MANY), true, None) => Ok(V::Blank),
            (Some(code), true, _) => Ok(self.value_of_code(o.c, code)?),
        }
    }

    /// The values of `node` in every cell.
    pub(super) fn cell_all(&mut self, node: &mut Node, cells: &mut Cells<'_>) -> Done<Vec<V>> {
        if let Node::Const(v) = node {
            return Ok(vec![v.clone(); cells.combos.len()]);
        }
        let n = cells.combos.len();
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            if i % STEP == 0 {
                let folded = std::mem::take(&mut cells.folded);
                self.tick(n.saturating_sub(i).min(STEP).saturating_add(folded))?;
            }
            out.push(self.cell(node, cells, i)?);
            // (the first cell may have made the values of all of them)
            if i == 0
                && let Some(all) = super::within::all_told(node)
                && all.len() == n
            {
                self.tick(n)?;
                return Ok(all);
            }
        }
        Ok(out)
    }
}

/// Whether `e` reads a column added to the rows.
fn names_added(e: &Expr, own: &Own, depth: usize) -> bool {
    depth > MAX_EXPR_DEPTH
        || own.added(e).is_some()
        || inside(e)
            .into_iter()
            .any(|x| names_added(x, own, depth.saturating_add(1)))
}

impl Source {
    /// The axes that are whole rows, when the rows' codes are at `first` and after in a combination.
    fn axes(&self, first: usize) -> Vec<RowAxis> {
        let of = self.rows.iter().zip(&self.cols).zip(first..);
        of.map(|(((table, cols, led), key), pos)| RowAxis {
            pos,
            table: *table,
            key: *key,
            cols: Arc::clone(cols),
            led: *led,
        })
        .collect()
    }

    /// What a row gives, its codes at `first` and after; `values`: those of the added columns.
    fn own(&self, first: usize, values: Vec<Listed>) -> Own {
        let told = self.cols.iter().copied().zip(first..);
        let after = first.saturating_add(self.cols.len());
        let besides = self.own.iter().copied().zip(after..);
        let after = after.saturating_add(self.own.len());
        Own {
            values: told
                .take(match self.held {
                    true => self.cols.len(),
                    false => 0,
                })
                .chain(besides)
                .collect(),
            filters: self.replaced.iter().copied().collect(),
            added: (self.added.iter().cloned().zip(after..))
                .zip(values)
                .map(|((name, pos), vals)| Added {
                    name,
                    pos,
                    vals: vals.into_values(),
                    made: None,
                })
                .collect(),
            texts: false,
        }
    }
}

/// Whether a row's own texts are only joined to others in `e`, outside the measures it reads.
fn shows_texts(e: &Expr) -> bool {
    match e {
        Expr::Binary { op, lhs, rhs, .. } => {
            matches!(op.as_str(), "&" | "+" | "-" | "*" | "/") && shows_texts(lhs) && shows_texts(rhs)
        }
        Expr::Call { name, args, .. } => {
            name.eq_ignore_ascii_case("CALCULATE")
                || name.eq_ignore_ascii_case("FORMAT") && args.iter().flatten().all(shows_texts)
        }
        Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Column { .. } => true,
        _ => false,
    }
}

impl Rows {
    /// Adds the codes of row `i` to `out`.
    fn push_to(&self, i: usize, out: &mut Vec<u32>) {
        out.extend(self.codes.iter().map(|c| c.get(i).copied().unwrap_or(0)));
    }

    fn hash(&self) -> u64 {
        let mut h = std::hash::DefaultHasher::new();
        self.codes.hash(&mut h);
        h.finish()
    }
}

#[cfg(test)]
thread_local! {
    /// Tables whose rows were computed at once: iterated alone, and in the cells of a grouping.
    static HITS: std::cell::Cell<[usize; 2]> = const { std::cell::Cell::new([0; 2]) };
}

/// Tables computed at once so far on this thread: alone, and in the cells of a grouping.
#[cfg(test)]
pub(in crate::preview::general) fn over_hits() -> [usize; 2] {
    HITS.with(std::cell::Cell::get)
}

/// One more table.
fn hit(_kind: usize) {
    #[cfg(test)]
    HITS.with(|h| {
        let mut all = h.get();
        all[_kind] += 1;
        h.set(all);
    });
}
