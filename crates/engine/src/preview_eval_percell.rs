//! Members folded in the cells of a grouping (`docs/dev/engine.md`, "Measures computed for all the cells"):
//! `AVERAGEX(VALUES(Sales[Customer]), [Total])` by day, `MAXX`, `SUMX`, `COUNTX`, and
//! `COUNTROWS(FILTER(VALUES(…), [Total] > 100))`.
//! Role: evaluate measure (fast-path)
//!
//! [`super::over`] lists the members of each cell, then reads the measure of each. Here the scan
//! grouped by the cells' columns and the members' is the list: a member without a value counts for
//! nothing in these iterators, and one with a value has rows in the cell, so it is among the members
//! the cell sees. The groups are folded by cell, from a scan already kept when there is one, else from a
//! dense one, else, when most pairs would be empty, without holding them ([`scan::Members`]). Members with
//! a row each are the rows, read once and never listed ([`scan::Alone`]).
//!
//! What this takes: the values of columns (one, or several of a `SUMMARIZE` or `CROSSJOIN`), one
//! aggregation for each, conditions that compare it with a value the same in every cell, iterators
//! nested in one another. Anything else is left to [`super::over`], and so is a cell whose numbers a
//! double may not add up exactly.

use bicraft_env::seams::Seam;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::super::{NONE, compares, currency, hops_to, mean, need, reads_data, whole};
use super::super::fan::Through;
use super::super::numbered::{self, Work};
use super::super::{Acc, EntryKey, Lut, PredSet, Quick, rel_key, trace};
use super::{
    Agg, At, Cells, ColData, ColId, Done, Engine, FCtx, FKind, Halt, Node, Scope, TabId, V, VecPlan, scan,
};
use crate::preview::{bound, seam};

#[path = "preview_eval_percell_fold.rs"]
pub(in crate::preview::general) mod fold;

/// Most cells whose members are folded without holding the groups: each lane of the scan has a state
/// for every cell.
const MAX_CELLS: Seam = seam("percell::MAX_CELLS", 1 << 14, 1 << 10);
/// Pairs of a cell and a member up to which a scan has a place for each, whatever the rows.
const FEW_PAIRS: Seam = seam("percell::FEW_PAIRS", 1 << 18, 32);
/// Rows for each such place above it.
const ROWS_PER_PAIR: Seam = Seam::new("percell::ROWS_PER_PAIR", 4);
/// Groups folded by a task (fixed: sums of doubles then have the same bits on any number of threads).
const TASK: Seam = Seam::new("percell::TASK", 1 << 16);
/// Most groups whose values are made one by one.
const MAX_MADE: usize = 1 << 20;
/// Contexts of a `CALCULATE` from which their cells share scans the way of [`super::over`].
const MAX_PARTS: usize = 2;
/// Iterators in one another.
const MAX_NESTED: usize = 3;
/// Most folds kept, and most cells of one.
const MAX_KEPT: usize = 32;
const MAX_KEPT_CELLS: Seam = Seam::new("percell::MAX_KEPT_CELLS", 1 << 12);

/// An iterator over the values of columns.
struct Each {
    /// `SUMX`, `AVERAGEX`… or `COUNTROWS`.
    f: String,
    cols: Vec<ColId>,
    /// What the value of a member must be to count.
    tests: Vec<Test>,
    /// What is folded, made of that value; none: the value.
    made: Option<fold::Made>,
    /// What is folded is a decimal number by its type ([`Met::decimal`]).
    decimals: bool,
    /// What is made reads which member it is.
    codes: bool,
    /// The same of many members at once, where their aggregations are plain numbers.
    many: Option<fold::Many>,
}

/// `value op with`.
#[derive(Debug, Clone)]
pub(in crate::preview::general) struct Test {
    pub(in crate::preview::general) op: String,
    pub(in crate::preview::general) with: V,
}

/// Iterators in one another, the outer first, over an aggregation.
struct Shape {
    each: Vec<Each>,
    leaf: (Agg, ColId),
}

/// The values of a cell's members met so far, all of one type.
#[derive(Debug, Clone)]
pub(in crate::preview::general) struct Met {
    n: u64,
    units: i128,
    sum: scan::RealSum,
    /// The sum of their absolute values, as doubles.
    size: f64,
    least: f64,
    most: f64,
    least_units: i64,
    most_units: i64,
    currency: bool,
    /// The numbers are sums or averages of decimal ones: the evaluator adds them up as such, however large.
    decimals: bool,
    /// A value this does not add up as the evaluator does.
    refused: bool,
    /// The members met with a value, folded or not, where what is folded is made of it.
    seen: u64,
}

/// The cells by number, ascending, with what their members give.
pub(in crate::preview::general) type Folded = Vec<(u64, Met)>;

/// What the kept folds are kept under: the scan, how many of its columns are the cells', and the
/// conditions.
pub(in super::super) type FoldKey = (EntryKey, usize, String);

impl Met {
    const NONE: Met = Met {
        n: 0,
        units: 0,
        sum: scan::RealSum::NEW,
        size: 0.0,
        least: f64::INFINITY,
        most: f64::NEG_INFINITY,
        least_units: i64::MAX,
        most_units: i64::MIN,
        currency: false,
        decimals: false,
        refused: false,
        seen: 0,
    };

    #[inline]
    fn units(&mut self, x: i64) {
        self.n += 1;
        self.currency = true;
        self.units += i128::from(x);
        self.least_units = self.least_units.min(x);
        self.most_units = self.most_units.max(x);
    }

    #[inline]
    fn number(&mut self, x: f64) {
        self.n += 1;
        self.sum.add(x);
        self.size += x.abs();
        if x < self.least {
            self.least = x;
        }
        if x > self.most {
            self.most = x;
        }
    }

    /// Adds the numbers `xs` as [`Met::add`] does, or as [`Met::decimal`], for what `f` asks of them.
    fn numbers(&mut self, xs: &[f64], decimals: bool, f: &str) {
        if xs.is_empty() {
            return;
        }
        self.decimals = decimals && (self.decimals || self.n == 0);
        self.n += xs.len() as u64;
        let (mut size, mut least, mut most) = (0f64, self.least, self.most);
        for x in xs {
            size += x.abs();
            least = if *x < least { *x } else { least };
            most = if *x > most { *x } else { most };
        }
        (self.size, self.least, self.most) = (self.size + size, least, most);
        if matches!(f, "SUMX" | "AVERAGEX") {
            let mut sums = scan::CellSums::new(1);
            sums.add(&vec![0u32; xs.len()], xs);
            self.sum.merge(&sums.sum(0).0);
        }
    }

    #[inline]
    fn add(&mut self, v: Quick) {
        match v {
            Quick::Blank => {}
            Quick::Cur(x) => self.units(x),
            Quick::Whole(x) if whole::is_small(x) => {
                self.decimals = false;
                self.number(x as f64);
            }
            Quick::Whole(_) => self.refused = true,
            Quick::Num(x) => {
                self.decimals = false;
                self.number(x);
            }
        }
    }

    /// Adds a value of a column of decimal numbers.
    #[inline]
    fn decimal(&mut self, x: f64) {
        self.decimals |= self.n == 0;
        self.number(x);
    }

    fn join(&mut self, o: &Met) {
        self.decimals = (self.decimals || self.n == 0) && (o.decimals || o.n == 0);
        self.units += o.units;
        self.sum.merge(&o.sum);
        self.size += o.size;
        self.least = self.least.min(o.least);
        self.most = self.most.max(o.most);
        self.least_units = self.least_units.min(o.least_units);
        self.most_units = self.most_units.max(o.most_units);
        // (amounts and other numbers together are added otherwise)
        self.refused |= o.refused || self.n > 0 && o.n > 0 && self.currency != o.currency;
        self.currency |= o.currency;
        self.n += o.n;
        self.seen += o.seen;
    }

    /// What `f` gives of them, as the evaluator's `iterate_agg` does; `None`: it must be asked.
    fn result(&self, f: &str) -> Option<Quick> {
        if self.refused {
            return None;
        }
        if self.n == 0 {
            return Some(Quick::Blank);
        }
        if matches!(f, "COUNTX" | "COUNTAX" | "COUNTROWS") {
            return Some(Quick::Num(self.n as f64));
        }
        if self.currency {
            return match f {
                "SUMX" => i64::try_from(self.units).ok(),
                "AVERAGEX" => currency::div_round(self.units, i128::from(self.n)),
                "MINX" => Some(self.least_units),
                "MAXX" => Some(self.most_units),
                _ => None,
            }
            .map(Quick::Cur);
        }
        let x = match f {
            "MINX" => self.least,
            "MAXX" => self.most,
            // (whole numbers there add up in 128 bits)
            _ if !self.decimals && whole::is_past(self.size) => return None,
            "SUMX" => self.sum.value(),
            "AVERAGEX" => mean(self.sum.value(), self.n),
            _ => return None,
        };
        (!x.is_nan()).then_some(Quick::Num(x))
    }
}

/// A value as the evaluator has it.
pub(in crate::preview::general) fn shown(q: Quick) -> V {
    match q {
        Quick::Blank => V::Blank,
        Quick::Cur(x) => V::Cur(x),
        Quick::Whole(x) => V::whole(x),
        Quick::Num(x) => V::Num(x),
    }
}

/// Joins the entries of one cell that follow each other, after putting them in order.
fn in_order(all: Folded) -> Folded {
    if all.is_sorted_by_key(|(k, _)| *k) {
        return joined(all.iter().map(|(k, m)| (*k, m)));
    }
    // (their places are sorted, not the entries, which are wide; the parts of a cell stay in the order they were met)
    let mut places: Vec<(u64, usize)> = (all.iter().enumerate()).map(|(at, (k, _))| (*k, at)).collect();
    scan::pool::sort(&mut places);
    joined((places.iter()).filter_map(|(k, at)| all.get(*at).map(|(_, m)| (*k, m))))
}

/// The entries `all`, by cell, with those of one cell joined.
fn joined<'m>(all: impl Iterator<Item = (u64, &'m Met)> + Clone) -> Folded {
    let mut last = None;
    let cells = (all.clone())
        .filter(|(k, _)| last.replace(*k) != Some(*k))
        .count();
    let mut out: Folded = Vec::with_capacity(cells);
    for (k, m) in all {
        match out.last_mut() {
            Some((last, met)) if *last == k => met.join(m),
            _ => out.push((k, m.clone())),
        }
    }
    out
}

/// Adds `v` to the last cell of `out`, or to a new one (`decimals`: [`Met::decimal`]).
#[inline]
fn push(out: &mut Folded, cell: u64, v: Quick, decimals: bool) {
    if out.last().is_none_or(|(last, _)| *last != cell) {
        out.push((cell, Met::NONE));
    }
    if let Some((_, met)) = out.last_mut() {
        match v {
            Quick::Num(x) if decimals => met.decimal(x),
            v => met.add(v),
        }
    }
}

/// The number of the cell of a group: each code times the cells that follow one of its column.
#[inline]
fn cell_of(codes: &[u32], strides: &[u64]) -> u64 {
    (codes.iter().zip(strides)).fold(0u64, |a, (c, s)| a.wrapping_add(u64::from(*c).wrapping_mul(*s)))
}

/// The columns of a scan: how its rows give the cells' codes, then the members'.
struct Pairs {
    t: TabId,
    rows: usize,
    keys: Vec<(ColId, Arc<Lut>)>,
    base: FCtx,
    /// How many of them are the cells'.
    cells: usize,
}

impl Pairs {
    fn cards(&self) -> Vec<usize> {
        self.keys.iter().map(|(_, l)| l.card.max(1)).collect()
    }
}

impl Engine<'_, '_> {
    /// `f(args)` in each cell, its members' values read from one grouped scan.
    pub(super) fn per_cell(
        &mut self,
        f: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        if at.row.is_some() || at.level.parts > MAX_PARTS || self.mem.on() && self.mem.room() < 1 << 20 {
            return Err(Halt::Leave);
        }
        let shape = self.shape(f, args, at)?;
        let mut axes = Vec::new();
        let t = self.col_table(shape.leaf.1)?;
        let lean = self.lean_level(&at.level, t)?;
        let level = lean.as_ref().unwrap_or(&at.level);
        let reach = self.reach(&level.fc, t)?;
        for (c, p) in &level.axes {
            if reach.get(self.col_table(*c)?).copied().unwrap_or(true) {
                axes.push((*c, *p));
            }
        }
        let cols: Vec<ColId> = axes.iter().map(|(c, _)| *c).collect();
        let (cards, folded) = self.folded_members(&shape, &[], &level.fc, &cols)?;
        let mut seen: Vec<usize> = axes.iter().map(|(_, p)| *p).collect();
        seen.sort_unstable();
        let keys = self.keys(&seen, cells)?;
        self.tick(keys.count)?;
        let mut out = Vec::with_capacity(keys.count);
        for k in 0..keys.count {
            let i = keys.a_cell(k).ok_or(Halt::Leave)?;
            let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
            let mut cell = Some(0u64);
            for ((_, p), card) in axes.iter().zip(&cards) {
                let code = combo.get(*p).copied().unwrap_or(0) as usize;
                cell = cell
                    .filter(|_| code < *card)
                    .and_then(|c| c.checked_mul(*card as u64)?.checked_add(code as u64));
            }
            out.push(self.member_result(f, &folded, cell)?);
        }
        hit();
        Ok(Node::Values(out, Some(Rc::clone(&keys))))
    }

    /// [`Engine::per_cell`] in the one filter context of `s`. `None`: the members are listed.
    pub(in crate::preview::general) fn per_context(
        &mut self,
        f: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Option<V>, super::Fail> {
        // (a filter on one value is that of a cell or of a row: its likes share a scan elsewhere)
        let one = |k: &FKind| matches!(k, FKind::Code(_) | FKind::Row(..));
        if super::off()
            || self.store.is_none()
            || !self.groups.is_empty()
            || !s.rc.is_empty()
            || s.fc.filters.iter().any(|f| one(&f.kind))
            || self.reads_a_source()
        {
            return Ok(None);
        }
        let at = At {
            level: Rc::new(super::Level {
                fc: s.fc.child(),
                axes: Vec::new(),
                rows: Vec::new(),
                parts: 1,
            }),
            names: Rc::new(super::Names {
                env: s.env.clone(),
                slots: vec![None; s.env.len()],
            }),
            depth: s.depth,
            mdepth: s.mdepth,
            in_model: false,
            row: None,
            own: Rc::default(),
        };
        let (work, refused) = (self.work, self.mem.refused);
        let mut run = || {
            let shape = self.shape(f, args, &at)?;
            let (_, folded) = self.folded_members(&shape, &[], s.fc, &[])?;
            self.member_result(f, &folded, Some(0))
        };
        match run() {
            Ok(v) => {
                hit();
                Ok(Some(v))
            }
            Err(Halt::Stop(f)) => Err(f),
            Err(Halt::Leave) => {
                self.work = work;
                self.mem.refused = refused;
                Ok(None)
            }
        }
    }

    fn member_result(&self, f: &str, folded: &Folded, cell: Option<u64>) -> Done<V> {
        let met = cell.and_then(|c| folded.binary_search_by_key(&c, |(k, _)| *k).ok());
        match met.and_then(|i| folded.get(i)) {
            None => Ok(V::Blank),
            Some((_, m)) => m.result(f).map(shown).ok_or(Halt::Leave),
        }
    }

    // --- the shape ----------------------------------------------------------------------------

    /// The iterators of `f(args)` and the aggregation under them.
    fn shape(&mut self, f: &str, args: &[Option<Expr>], at: &At) -> Done<Shape> {
        let mut each: Vec<Each> = Vec::new();
        let (mut f, mut args) = (f.to_string(), args.to_vec());
        loop {
            if each.len() >= MAX_NESTED {
                return Err(Halt::Leave);
            }
            let src = need(&args, 0, &f)?.clone();
            let body = match f.as_str() {
                "COUNTROWS" => None,
                _ => Some(need(&args, 1, &f)?.clone()),
            };
            let (table, keep) = match &src {
                Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("FILTER") => {
                    (need(args, 0, "FILTER")?, Some(need(args, 1, "FILTER")?))
                }
                x => (x, None),
            };
            let (cols, of) = self.members_of(table, at)?;
            let mut tests = Vec::new();
            let mut tested = None;
            if let Some(keep) = keep {
                self.tests_of(keep, at, &mut tests, &mut tested)?;
            }
            // (a member without a value must not count)
            if body.is_none()
                && !tests
                    .iter()
                    .any(|t| compares(self.lang, &t.op, &V::Blank, &t.with) == Some(false))
            {
                return Err(Halt::Leave);
            }
            let known = |c: &ColId| each.iter().any(|e: &Each| e.cols.contains(c));
            if cols.iter().any(known) || at.level.axes.iter().any(|(c, _)| cols.contains(c)) {
                return Err(Halt::Leave);
            }
            let leaf = match &body {
                None => tested,
                Some(b) => self.moved_agg(b, at),
            };
            if let Some(leaf) = leaf {
                if tested.is_some_and(|t| t != leaf) {
                    return Err(Halt::Leave);
                }
                each.push(Each {
                    f,
                    cols,
                    tests,
                    made: None,
                    decimals: false,
                    codes: false,
                    many: None,
                });
                let shape = Shape { each, leaf };
                if of.is_some_and(|x| x != self.col_table(leaf.1).unwrap_or(x)) {
                    return Err(Halt::Leave);
                }
                self.members_seen(&shape, &at.level.fc)?;
                return Ok(shape);
            }
            // an iterator in the rows of this one
            if keep.is_some() || of.is_some() {
                return Err(Halt::Leave);
            }
            let (inner, inner_args) = self.iterator_in(&body.ok_or(Halt::Leave)?, at)?;
            each.push(Each {
                f,
                cols,
                tests,
                made: None,
                decimals: false,
                codes: false,
                many: None,
            });
            (f, args) = (inner, inner_args);
        }
    }

    /// The columns whose values `e` lists, and the table whose rows must hold them (none: the values
    /// of each column, with a blank row's).
    fn members_of(&mut self, e: &Expr, at: &At) -> Done<(Vec<ColId>, Option<TabId>)> {
        let Expr::Call { name, args, .. } = e else {
            return Err(Halt::Leave);
        };
        let up = name.to_ascii_uppercase();
        let mut cols = Vec::new();
        let mut of = None;
        match (up.as_str(), args.as_slice()) {
            ("VALUES", [Some(c)]) => cols.push(self.col_ref(c).ok_or(Halt::Leave)?),
            // (without the blank row: the facts' own column has none)
            ("DISTINCT", [Some(c)]) => {
                let c = self.col_ref(c).ok_or(Halt::Leave)?;
                of = Some(self.col_table(c)?);
                cols.push(c);
            }
            ("SUMMARIZE", [Some(Expr::Name { name, .. }), by @ ..]) if !by.is_empty() => {
                if at.names.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
                    return Err(Halt::Leave);
                }
                of = Some(self.table_id(name).ok_or(Halt::Leave)?);
                for c in by {
                    let c = c.as_ref().and_then(|c| self.col_ref(c)).ok_or(Halt::Leave)?;
                    if cols.contains(&c) {
                        return Err(Halt::Leave);
                    }
                    cols.push(c);
                }
            }
            ("CROSSJOIN", tables) if tables.len() > 1 => {
                for t in tables {
                    let Some(Expr::Call { name, args, .. }) = t else {
                        return Err(Halt::Leave);
                    };
                    let [Some(c)] = args.as_slice() else {
                        return Err(Halt::Leave);
                    };
                    let c = self.col_ref(c).ok_or(Halt::Leave)?;
                    if !name.eq_ignore_ascii_case("VALUES") || cols.contains(&c) {
                        return Err(Halt::Leave);
                    }
                    cols.push(c);
                }
            }
            _ => return Err(Halt::Leave),
        }
        Ok((cols, of))
    }

    /// The comparisons of one aggregation (`of`) with constants that `e` asks for together.
    fn tests_of(
        &mut self,
        e: &Expr,
        at: &At,
        out: &mut Vec<Test>,
        of: &mut Option<(Agg, ColId)>,
    ) -> Done<()> {
        let Expr::Binary { op, lhs, rhs, .. } = e else {
            return Err(Halt::Leave);
        };
        if op == "&&" {
            self.tests_of(lhs, at, out, of)?;
            return self.tests_of(rhs, at, out, of);
        }
        let turned = match op.as_str() {
            "=" | "==" | "<>" => op.as_str(),
            "<" => ">",
            "<=" => ">=",
            ">" => "<",
            ">=" => "<=",
            _ => return Err(Halt::Leave),
        };
        let (leaf, op, with) = match (self.moved_agg(lhs, at), self.moved_agg(rhs, at)) {
            (Some(l), None) => (l, op.as_str(), rhs),
            (None, Some(l)) => (l, turned, lhs),
            _ => return Err(Halt::Leave),
        };
        if of.is_some_and(|o| o != leaf) || at.names.in_expr(with) || reads_data(with, &at.names.env, 0) {
            return Err(Halt::Leave);
        }
        *of = Some(leaf);
        let s = Scope {
            fc: &at.level.fc,
            rc: &[],
            env: &at.names.env,
            depth: at.depth,
            mdepth: at.mdepth,
        };
        let with = self.scalar(with, &s)?;
        // (a text or a truth value is another comparison, or an error)
        if !matches!(with, V::Num(_) | V::Cur(_) | V::Whole(_) | V::Blank) {
            return Err(Halt::Leave);
        }
        out.push(Test {
            op: op.to_string(),
            with,
        });
        Ok(())
    }

    /// `e` as an aggregation in the context a row makes: a measure, or a `CALCULATE` without filters.
    fn moved_agg(&mut self, e: &Expr, at: &At) -> Option<(Agg, ColId)> {
        let e = match e {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("CALCULATE") => {
                match args.as_slice() {
                    [Some(x)] => x,
                    _ => return None,
                }
            }
            Expr::Column { .. } => e,
            _ => return None,
        };
        if at.names.in_expr(e) {
            return None;
        }
        self.direct_agg(e, &at.names.env, 0)
    }

    /// The iterator `e` is, alone or as the expression of a measure.
    fn iterator_in(&mut self, e: &Expr, at: &At) -> Done<(String, Vec<Option<Expr>>)> {
        let of_measure;
        let mut e = e;
        if let Expr::Call { name, args, .. } = e
            && name.eq_ignore_ascii_case("CALCULATE")
            && let [Some(x)] = args.as_slice()
        {
            e = x;
        }
        if let Expr::Column { table, name, .. } = e {
            let def = self.measure_def(table.as_deref(), name).ok_or(Halt::Leave)?;
            of_measure = def.expr.clone().ok_or(Halt::Leave)?;
            // (it sees no variable, and one would hide a table)
            if !at.names.env.is_empty() {
                return Err(Halt::Leave);
            }
            e = &of_measure;
        }
        match e {
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                match up.as_str() {
                    "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" | "COUNTROWS" => {
                        Ok((up, args.clone()))
                    }
                    _ => Err(Halt::Leave),
                }
            }
            _ => Err(Halt::Leave),
        }
    }

    /// Whether each member with a value in a cell is one the cell's table lists, and its row makes the
    /// context the scan's groups are.
    fn members_seen(&mut self, shape: &Shape, fc: &FCtx) -> Done<()> {
        let t = self.col_table(shape.leaf.1)?;
        if !fc.rels.is_empty() {
            return Err(Halt::Leave);
        }
        let reach = self.reach(fc, t)?;
        for c in shape.each.iter().flat_map(|e| &e.cols) {
            let own = self.col_table(*c)?;
            if own != t {
                if self.unlisted_blank(fc, t, own)? || self.alone_across_a_pair(fc, t, own)? {
                    return Err(Halt::Leave);
                }
                // (a fact whose member a role hides is of no member that the column lists)
                if self.ctx.st.security.is_some() && self.under_a_hidden_blank(fc, t, *c)? {
                    return Err(Halt::Leave);
                }
                if !reach.get(own).copied().unwrap_or(false) || !self.own_keys(*c)? {
                    return Err(Halt::Leave);
                }
                // what filters the members' table filters the facts through it
                let theirs = self.reach(fc, own)?;
                if theirs.iter().zip(reach.iter()).any(|(a, b)| *a && !*b) {
                    return Err(Halt::Leave);
                }
            }
            // a filter on the column itself says which members there are, and each row's is one of
            // them; one on several columns loses this one in a row (not a row of the cells: it has one
            // value of each)
            let whole = |f: &super::super::super::Filter| f.cols.as_slice() == [*c];
            if fc.filters.iter().any(|f| f.cols.contains(c) && !whole(f)) {
                return Err(Halt::Leave);
            }
            if fc
                .filters
                .iter()
                .any(|f| matches!(f.kind, FKind::Link(_) | FKind::Fact(..)))
            {
                return Err(Halt::Leave);
            }
        }
        Ok(())
    }

    /// Whether rows of `t` may reach no row of `own` across a one-to-one relationship: a filter on the table without a
    /// partner for them does not list the blank member they are of (Desktop 2.161.851.0, G893).
    fn alone_across_a_pair(&mut self, fc: &FCtx, t: TabId, own: TabId) -> Done<bool> {
        let path = self.expanded_in(fc, t);
        let hops = hops_to(&path, own).unwrap_or_default();
        let pair = |r: &usize| self.rels.get(*r).is_some_and(|r| r.from_one && r.to_one);
        Ok(hops.iter().any(pair) && self.leads(t, hops)?.contains(&NONE))
    }

    /// Whether rows of `t` may reach no row of `own` where it lists no blank row for them: under several
    /// roles a blank row is hidden, on `own` or on a table that leads to it, and takes them all the same.
    fn unlisted_blank(&mut self, fc: &FCtx, t: TabId, own: TabId) -> Done<bool> {
        if self.has_blank_row(own)? {
            return Ok(false);
        }
        let path = self.expanded_in(fc, t);
        let place = |t: TabId| path.iter().position(|(x, _)| *x == t);
        let mut at = place(own);
        if at.is_none() {
            return Ok(self.tabs.iter().any(|x| x.hidden_blank));
        }
        while let Some((x, Some((_, from)))) = at.and_then(|i| path.get(i)) {
            if self.hides_blank(*x) || self.has_blank_row(*x)? {
                return Ok(true);
            }
            at = place(*from);
        }
        Ok(false)
    }

    // --- the folds ----------------------------------------------------------------------------

    /// The members of `shape` folded by the columns `axes` in `fc`, with the codes of each of them; `leaves`: what
    /// is made of a member's value is made of these, where they are not the shape's own aggregation alone.
    fn folded_members(
        &mut self,
        shape: &Shape,
        leaves: &[fold::Leaf],
        fc: &FCtx,
        axes: &[ColId],
    ) -> Done<(Vec<usize>, Arc<Folded>)> {
        let (agg, c) = shape.leaf;
        let t = self.col_table(c)?;
        let mut cols = axes.to_vec();
        cols.extend(shape.each.iter().flat_map(|e| &e.cols));
        let inner = shape.each.last().ok_or(Halt::Leave)?;
        let cells = cols.len().saturating_sub(inner.cols.len());
        let Through {
            keys,
            pos,
            fanned,
            base,
        } = self.read_through(fc, t, &cols)?;
        let (mut cards, mut folded);
        if !leaves.is_empty() {
            let (of, by) = self.fold_several(leaves, fc, &cols, cells, inner)?;
            (cards, folded) = (of, Arc::new(by));
        } else if fanned.is_empty() {
            if pos.len() != cols.len() {
                return Err(Halt::Leave);
            }
            let pairs = Pairs {
                t,
                rows: self.rows(t)?,
                keys,
                base,
                cells,
            };
            cards = pairs.cards();
            folded = self.fold_pairs((agg, c), &pairs, inner, fc, &cols)?;
        } else {
            // (a row of the facts leads to several cells, never to several members)
            if fanned.iter().any(|(i, _)| *i >= axes.len()) {
                return Err(Halt::Leave);
            }
            let plan = self.vector_plan(agg, c, fc, &cols)?.ok_or(Halt::Leave)?;
            cards = Vec::with_capacity(cols.len());
            for c in &cols {
                cards.push(self.col(*c)?.values.len().max(1));
            }
            folded = Arc::new(self.fold_groups(&plan, &cards, cells, inner)?);
        }
        // the iterators around: each cell's result is a member's value of the next
        for (i, e) in shape.each.iter().enumerate().rev().skip(1) {
            let f = shape.each.get(i.saturating_add(1)).map_or("", |e| e.f.as_str());
            let from: usize = axes
                .len()
                .saturating_add(shape.each.iter().take(i).map(|e| e.cols.len()).sum());
            let of = cards
                .get(from..from.saturating_add(e.cols.len()))
                .ok_or(Halt::Leave)?;
            let of = of.iter().fold(1u64, |a, c| a.saturating_mul(*c as u64)).max(1);
            self.tick(folded.len())?;
            let mut next = Folded::new();
            for (cell, met) in folded.iter() {
                let v = met.result(f).ok_or(Halt::Leave)?;
                match &e.made {
                    None => fold::push_result(&mut next, cell / of, v, e.decimals),
                    Some(made) => fold::push_made(&mut next, cell / of, &[v], &[], (made, e.decimals))
                        .ok_or(Halt::Leave)?,
                }
            }
            folded = Arc::new(in_order(next));
        }
        Ok((cards, folded))
    }

    /// The pairs of `pairs` folded by their first columns: from the scan that has the fewest places for
    /// them.
    fn fold_pairs(
        &mut self,
        (agg, c): (Agg, ColId),
        pairs: &Pairs,
        inner: &Each,
        fc: &FCtx,
        cols: &[ColId],
    ) -> Done<Arc<Folded>> {
        let mut fps = Vec::with_capacity(pairs.base.filters.len());
        for f in &pairs.base.filters {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let key = EntryKey {
            agg,
            col: c,
            groups: cols.to_vec(),
            base: fps,
            rels: rel_key(&pairs.base),
            wanted: self.wanted_fps(&pairs.keys),
            terms: Vec::new(),
        };
        let held = self.store_mut()?.entries.contains_key(&key);
        let key: FoldKey = (key, pairs.cells, format!("{:?}", inner.tests));
        if inner.made.is_none()
            && let Some(f) = self.store_mut()?.folds.get(&key)
        {
            return Ok(Arc::clone(f));
        }
        let cards = pairs.cards();
        let places = numbered::product(&cards);
        let few = fold::few(places, pairs.rows);
        let mut folded = None;
        // (one row for each member: what is held of them is as long as the table)
        let alone = !few && self.a_row_each(pairs)?;
        if alone || !held && !few {
            folded = self.met_pairs((agg, c), pairs, inner, alone)?;
        }
        // (more pairs than 32 bits tell)
        if folded.is_none() && !alone && !held && !few {
            let keys = (pairs.t, &pairs.keys, &pairs.base);
            folded = self.fold_as_met(&[(agg, c)], keys, None, (cards.as_slice(), pairs.cells), inner)?;
        }
        let folded = Arc::new(match folded {
            Some(f) => f,
            None => {
                let plan = self.vector_plan(agg, c, fc, cols)?.ok_or(Halt::Leave)?;
                self.fold_groups(&plan, &cards, pairs.cells, inner)?
            }
        });
        if inner.made.is_none() && folded.len() <= MAX_KEPT_CELLS.get() {
            let store = self.store_mut()?;
            if store.folds.len() >= MAX_KEPT {
                store.folds.clear();
            }
            store.folds.insert(key, Arc::clone(&folded));
        }
        Ok(folded)
    }

    /// The groups of `plan`, by columns of `cards` codes, folded by the first `cells` of them.
    fn fold_groups(&mut self, plan: &VecPlan, cards: &[usize], cells: usize, inner: &Each) -> Done<Folded> {
        let entry = &plan.entry;
        let groups = match (&entry.by, &entry.acc) {
            (Some(by), _) => by.groups(),
            (None, Acc::Value(_)) => return Err(Halt::Leave),
            (None, _) => numbered::product(&entry.cards).ok_or(Halt::Leave)?,
        };
        self.tick(groups)?;
        // a group's cell: the codes of the scan's columns, each times the cells its column's next has
        let mut strides = vec![0u64; plan.pos.len()];
        for (slot, p) in strides.iter_mut().zip(&plan.pos) {
            let after = cards.get(p.saturating_add(1)..cells).unwrap_or(&[]);
            if *p < cells {
                *slot = (after.iter())
                    .try_fold(1u64, |a, c| a.checked_mul(*c as u64))
                    .ok_or(Halt::Leave)?;
            }
        }
        let lang = self.lang;
        let extremes = self.extremes(plan, groups)?;
        if extremes.is_none()
            && !matches!(
                entry.acc,
                Acc::Rows(_) | Acc::Cur(_) | Acc::Int(_) | Acc::Real(..)
            )
        {
            // each group's value is made from what the scan holds of it
            if groups > bound(MAX_MADE, 4) {
                return Err(Halt::Leave);
            }
            let mut out = Folded::new();
            let mut codes = vec![0u32; plan.pos.len()];
            let mut w = Work::default();
            for g in 0..groups {
                let v = match self.plan_value(plan, Some(g))? {
                    V::Blank => continue,
                    V::Num(x) if !x.is_nan() => Quick::Num(x),
                    V::Whole(x) => Quick::Whole(x),
                    V::Cur(x) => Quick::Cur(x),
                    _ => return Err(Halt::Leave),
                };
                if keeps(lang, &inner.tests, v).ok_or(Halt::Leave)? {
                    entry.codes(g, &mut w, &mut codes);
                    let cell = cell_of(&codes, &strides);
                    match &inner.made {
                        None => push(&mut out, cell, v, false),
                        Some(made) => fold::push_made(&mut out, cell, &[v], &[], (made, inner.decimals))
                            .ok_or(Halt::Leave)?,
                    }
                }
            }
            return Ok(in_order(out));
        }
        let keeps = |v: Quick| keeps(lang, &inner.tests, v);
        let decimals = matches!(entry.acc, Acc::Real(..));
        let one = |task: usize| -> Option<Folded> {
            let first = task.checked_mul(TASK.get())?;
            let mut out = Folded::new();
            let mut codes = vec![0u32; plan.pos.len()];
            let mut w = Work::default();
            for g in first..first.saturating_add(TASK.get()).min(groups) {
                let v = match &extremes {
                    Some(e) => e.at(plan, g)?,
                    None => plan.quick(Some(g))?,
                };
                if matches!(v, Quick::Blank) || !keeps(v)? {
                    continue;
                }
                entry.codes(g, &mut w, &mut codes);
                let cell = cell_of(&codes, &strides);
                match &inner.made {
                    None => push(&mut out, cell, v, decimals),
                    Some(made) => fold::push_made(&mut out, cell, &[v], &[], (made, inner.decimals))?,
                }
            }
            Some(out)
        };
        let tasks = groups.div_ceil(TASK.get());
        let parts: Option<Vec<Folded>> = match scan::configured_threads() > 1 && tasks > 2 {
            true => scan::pool::map(tasks, one).and_then(|p| p.into_iter().collect()),
            false => (0..tasks).map(one).collect(),
        };
        Ok(in_order(parts.ok_or(Halt::Leave)?.concat()))
    }

    /// Whether no two rows have the same members: one of their columns is the facts' own and has a value for
    /// each row.
    fn a_row_each(&mut self, pairs: &Pairs) -> Done<bool> {
        for (c, l) in pairs.keys.get(pairs.cells..).unwrap_or(&[]) {
            if self.col_table(*c)? == pairs.t && l.col == *c && self.row_each(*c)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The pairs of `pairs` met and folded without being held; `alone`: each is one row
    /// ([`Engine::a_row_each`]). `None`: not this way.
    fn met_pairs(
        &mut self,
        (agg, c): (Agg, ColId),
        pairs: &Pairs,
        inner: &Each,
        alone: bool,
    ) -> Done<Option<Folded>> {
        let (n, t) = (pairs.rows, pairs.t);
        let cards = pairs.cards();
        let (of_cells, of_members) = pairs.keys.split_at_checked(pairs.cells).ok_or(Halt::Leave)?;
        let cells = numbered::product(cards.get(..pairs.cells).unwrap_or(&[]));
        let Some(cells) = cells.filter(|c| *c <= MAX_CELLS.get()) else {
            return Ok(None);
        };
        // (whose groups another request numbered: that scan has no more of them than the rows hold)
        if !alone && self.numbers_known(t, &pairs.base, &pairs.keys, numbered::product(&cards))? {
            return Ok(None);
        }
        let d = self.col(c)?;
        let Some(read) = self.member_values(agg, c, &d, n)? else {
            return Ok(None);
        };
        let p = self.pred(&pairs.base, t)?;
        let kept = self.selected(n, p.as_ref())?;
        let p = p.unwrap_or_else(|| PredSet::all(n));
        let mut datas = Vec::with_capacity(pairs.keys.len());
        for (_, l) in &pairs.keys {
            datas.push(self.col(l.col)?);
        }
        let sel = p.selection();
        let (first, last) = datas.split_at_checked(of_cells.len()).ok_or(Halt::Leave)?;
        let by_cell: Vec<scan::KeyPart<'_>> =
            of_cells.iter().zip(first).map(|((_, l), d)| l.part(d)).collect();
        let by_member: Vec<scan::KeyPart<'_>> =
            of_members.iter().zip(last).map(|((_, l), d)| l.part(d)).collect();
        let met = match alone {
            true => scan::Alone::new(&sel, by_cell).map(Pass::Rows),
            false => scan::Members::new(&sel, by_cell, by_member, kept).map(Pass::Pairs),
        };
        let Some(members) = met else {
            return Ok(None);
        };
        let states = cells
            .saturating_mul(scan::Members::lanes())
            .saturating_mul(std::mem::size_of::<Met>());
        let what = || format!("the members of {cells} cells over {kept} rows");
        let routed = if alone { 0 } else { scan::Members::bytes(kept) };
        let Some(_held) = self.room_for(&what, routed.saturating_add(states)) else {
            return Ok(None);
        };
        if self.tracing() {
            let groups: Vec<ColId> = pairs.keys.iter().map(|(g, _)| *g).collect();
            self.trace_begin(trace::Kind::Aggregate(agg), t, &[c], &groups, &pairs.base.filters);
        }
        self.tick(n)?;
        self.trace_scanned(n);
        let lang = self.lang;
        let make = || vec![Met::NONE; cells];
        let add = |s: &mut Vec<Met>, cell: usize, v: Option<Quick>| {
            if let Some(m) = s.get_mut(cell) {
                if let Some(made) = &inner.made {
                    return m.made(cell as u64, v, (made, inner.decimals));
                }
                match v.and_then(|v| Some((v, keeps(lang, &inner.tests, v)?))) {
                    Some((v, true)) => m.add(v),
                    Some((_, false)) => {}
                    None => m.refused = true,
                }
            }
        };
        let average = agg == Agg::Avg;
        // (whether the greatest value of each is asked for, or the least)
        let end = match agg {
            Agg::Min => Some(false),
            Agg::Max => Some(true),
            _ => None,
        };
        let col = d.codes.col();
        let lanes = match &read {
            Read::Rows => members.whole(scan::MemberValues::Rows, None, make, |s, cell, _, k| {
                add(s, cell, Some(Quick::Num(k as f64)));
            }),
            Read::Affine { base, step, currency } => match col {
                scan::Col::Packed(packed) => {
                    let values = scan::MemberValues::Affine {
                        col: packed,
                        first: bicraft_vertipaq::FIRST_DATA_ID,
                        base: *base,
                        step: *step,
                    };
                    members.whole(values, end, make, |s, cell, x, k| {
                        add(s, cell, whole_value(x, k, *currency, average));
                    })
                }
                scan::Col::Plain(_) => return Ok(None),
            },
            Read::Whole { values, currency } => {
                let values = scan::MemberValues::Whole { col, values };
                members.whole(values, end, make, |s, cell, x, k| {
                    add(s, cell, whole_value(x, k, *currency, average));
                })
            }
            Read::Ends(values) => members.real_ends(col, values, end == Some(true), make, |s, cell, x| {
                add(s, cell, Some(Quick::Num(x)));
            }),
            Read::Real(values, grid) => members.real(col, (values, *grid), make, |s, cell, x, k| {
                let x = if average { x / k as f64 } else { x };
                let kept = (!x.is_nan())
                    .then(|| keeps(lang, &inner.tests, Quick::Num(x)))
                    .flatten();
                if let Some(m) = s.get_mut(cell) {
                    if let Some(made) = &inner.made {
                        return m.made(
                            cell as u64,
                            (!x.is_nan()).then_some(Quick::Num(x)),
                            (made, inner.decimals),
                        );
                    }
                    match kept {
                        Some(true) => m.decimal(x),
                        Some(false) => {}
                        None => m.refused = true,
                    }
                }
            }),
        };
        self.trace_end(lanes.is_some(), Some(cells));
        let mut lanes = lanes.ok_or(Halt::Leave)?.into_iter();
        let mut all = lanes.next().unwrap_or_default();
        for lane in lanes {
            for (a, b) in all.iter_mut().zip(&lane) {
                a.join(b);
            }
        }
        let met = |(_, m): &(u64, Met)| m.n > 0 || m.refused || m.seen > 0;
        #[cfg(test)]
        MET.with(|n| n.set(n.get().saturating_add(1)));
        #[cfg(test)]
        ALONE.with(|n| n.set(n.get().saturating_add(usize::from(alone))));
        Ok(Some((0u64..).zip(all).filter(met).collect()))
    }

    /// How the rows' values of `agg(c)` are read, when `n` of them add up in 64 bits.
    fn member_values(&mut self, agg: Agg, c: ColId, d: &ColData, n: usize) -> Done<Option<Read>> {
        match agg {
            Agg::CountRows => return Ok(Some(Read::Rows)),
            Agg::Sum | Agg::Avg => {}
            // (a least date or text is no number)
            Agg::Min | Agg::Max if d.only_numbers() => {}
            _ => return Ok(None),
        }
        let end = matches!(agg, Agg::Min | Agg::Max);
        let currency = d.kinds().0;
        let whole = match currency {
            true => match self.cur_codes(d) {
                Some(v) => Some(v),
                None => return Ok(None),
            },
            false => match self.int_codes(c, d)? {
                None if d.kinds().2 => Some(self.whole_codes(d)?),
                v => v,
            },
        };
        // (the values by place: worth it for a column of fewer values than rows)
        let places = match d.codes.col() {
            scan::Col::Packed(p) => p.lut(),
            scan::Col::Plain(_) => &[],
        };
        let table = places.len().max(d.values.len());
        let Some(whole) = whole else {
            let nums = self.nums(c)?;
            if table > n.max(1 << 16) {
                return Ok(None);
            }
            // (values too far apart to add up without an error in 128 bits, or one that is no finite number)
            let grid = scan::RealValues::grid(&nums, n);
            if grid.is_none() && !end {
                return Ok(None);
            }
            let of = |code: usize| nums.get(code).copied().flatten().unwrap_or(f64::NAN);
            let values = match d.codes.col() {
                scan::Col::Packed(p) => {
                    let lut = p.lut();
                    scan::pool::table(lut.len(), |i| of(lut.get(i).map_or(0, |c| *c as usize)))
                }
                scan::Col::Plain(_) => scan::pool::table(nums.len(), of),
            };
            return Ok(Some(match grid.filter(|_| !end) {
                Some(grid) => Read::Real(values, grid),
                None => Read::Ends(values),
            }));
        };
        let largest = whole
            .iter()
            .flatten()
            .map(|x| x.unsigned_abs())
            .max()
            .unwrap_or(0);
        let added = if end { 1 } else { n.max(1) as u64 };
        if largest.checked_mul(added).is_none_or(|x| x >= i64::MAX as u64) {
            return Ok(None);
        }
        if let Some((_, base, step)) = d.codes.affine() {
            return Ok(Some(Read::Affine { base, step, currency }));
        }
        if table > n.max(1 << 16) {
            return Ok(None);
        }
        let of = |code: usize| {
            whole
                .get(code)
                .copied()
                .flatten()
                .unwrap_or(scan::NO_MEMBER_VALUE)
        };
        let values = match d.codes.col() {
            scan::Col::Packed(p) => {
                let lut = p.lut();
                scan::pool::table(lut.len(), |i| of(lut.get(i).map_or(0, |c| *c as usize)))
            }
            scan::Col::Plain(_) => scan::pool::table(whole.len(), of),
        };
        Ok(Some(Read::Whole { values, currency }))
    }
}

/// The scan that meets the pairs.
enum Pass<'s, 'a> {
    Pairs(scan::Members<'s, 'a>),
    /// Each row is one.
    Rows(scan::Alone<'s, 'a>),
}

impl Pass<'_, '_> {
    fn whole<L: Send>(
        &self,
        values: scan::MemberValues<'_>,
        end: Option<bool>,
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, i64, u64) + Sync,
    ) -> Option<Vec<L>> {
        match (self, end) {
            (Pass::Pairs(m), None) => m.whole(values, make, f),
            (Pass::Pairs(m), Some(greatest)) => m.ends(values, greatest, make, f),
            // (the one row of a member has its least and its greatest value)
            (Pass::Rows(m), _) => m.whole(values, make, f),
        }
    }

    fn real_ends<L: Send>(
        &self,
        col: scan::Col<'_>,
        values: &[f64],
        greatest: bool,
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, f64) + Sync,
    ) -> Option<Vec<L>> {
        let f = |l: &mut L, cell: usize, x: f64, _: u64| f(l, cell, x);
        match self {
            Pass::Pairs(m) => m.real_ends(col, values, greatest, make, f),
            Pass::Rows(m) => m.real(col, values, make, f),
        }
    }

    fn real<L: Send>(
        &self,
        col: scan::Col<'_>,
        (values, grid): (&[f64], scan::Grid),
        make: impl Fn() -> L + Sync,
        f: impl Fn(&mut L, usize, f64, u64) + Sync,
    ) -> Option<Vec<L>> {
        match self {
            Pass::Pairs(m) => m.real(col, values, grid, make, f),
            Pass::Rows(m) => m.real(col, values, make, f),
        }
    }
}

/// How the values of a column's rows are read.
enum Read {
    Rows,
    Affine {
        base: i64,
        step: i64,
        currency: bool,
    },
    Whole {
        values: Vec<i64>,
        currency: bool,
    },
    Real(Vec<f64>, scan::Grid),
    /// Doubles of which the least or the greatest is looked for.
    Ends(Vec<f64>),
}

/// The value of a member whose `k` rows add up to `x`, as [`VecPlan::quick`] gives it.
#[inline]
fn whole_value(x: i64, k: u64, currency: bool, average: bool) -> Option<Quick> {
    match (currency, average) {
        (true, false) => Some(Quick::Cur(x)),
        (true, true) => currency::div_round(i128::from(x), i128::from(k)).map(Quick::Cur),
        (false, false) => Some(Quick::Whole(x)),
        (false, true) => Some(Quick::Num(x as f64 / k as f64)),
    }
}

/// Whether the value `v` passes every test; `None`: the evaluator would not compare them.
#[inline]
fn keeps(lang: super::super::super::TextOrder, tests: &[Test], v: Quick) -> Option<bool> {
    for t in tests {
        if !compares(lang, &t.op, &shown(v), &t.with)? {
            return Some(false);
        }
    }
    Some(true)
}

#[cfg(test)]
thread_local! {
    /// Iterators folded so far on this thread, and those whose groups were not held.
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static MET: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Those of [`MET`] whose members were the rows.
    static ALONE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Iterators folded so far on this thread whose members were the rows.
#[cfg(test)]
pub(in crate::preview::general) fn alone_hits() -> usize {
    ALONE.with(std::cell::Cell::get)
}

/// Iterators folded so far on this thread, and those whose groups were not held.
#[cfg(test)]
pub(in crate::preview::general) fn per_cell_hits() -> (usize, usize) {
    (HITS.with(std::cell::Cell::get), MET.with(std::cell::Cell::get))
}

/// One more iterator.
fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get().saturating_add(1)));
}
