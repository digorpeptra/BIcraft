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

use std::collections::{HashMap, HashSet};
use std::hash::{Hash as _, Hasher as _};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use bicraft_dax::ast::Expr;

use super::super::super::once::inside;
use super::super::super::{MAX_EXPR_DEPTH, MAX_MEASURE_DEPTH, Tab, arg, need, place_of, truth};
use super::super::pure_function;
use super::{
    At, CellItem, Cells, ColId, Combos, Done, Engine, FCtx, Halt, KeyOf, Keys, Level, MIN_CELLS, Names, Node,
};
use super::{Fail, Lists, Ranked, STEP, Scope, TabId, V, off};

/// Rows evaluated at a time.
const BLOCK: usize = 1 << 19;

/// Most rows the tables of the different contexts hold together.
const MAX_ROWS: usize = 1 << 24;

/// Rows of a table iterated alone up to which its scans are grouped by its filters' columns too.
const SMALL: usize = 1 << 12;

/// Groups past which the grouping columns the rows imply are left out ([`Engine::implied`]).
#[cfg(not(test))]
const MANY_GROUPS: usize = 1 << 20;
#[cfg(test)]
const MANY_GROUPS: usize = 64;

/// The columns a table's rows filter.
struct Source {
    /// Those whose codes tell a row.
    cols: Vec<ColId>,
    /// Those whose filters a row replaces.
    replaced: HashSet<ColId>,
    /// The rows are those of a model table, `cols` its key.
    table: Option<TabId>,
    /// The rows' values are those of their codes.
    held: bool,
}

/// The rows of a table: their codes in each of its columns.
struct Rows {
    len: usize,
    codes: Vec<Arc<Vec<u32>>>,
}

/// What a cell reads off its rows, for each different context it can see.
struct Over<R> {
    keys: Rc<Keys>,
    of: Vec<R>,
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
    fn a_cell(&self, k: usize) -> Option<usize> {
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
                self.node(e, &filtered(), cells)
            }
            Expr::Column { .. } => {
                let c = self.col_ref(e).ok_or(Halt::Leave)?;
                let own = own.iter().find(|(x, _)| *x == c).copied().ok_or(Halt::Leave)?;
                // (a text beside a constant is compared as its column stores it)
                let d = self.col(c)?;
                if d.values.iter().any(|v| matches!(V::of_cell(v), V::Text(_))) {
                    return Err(Halt::Leave);
                }
                Ok(Node::Own(own.0, own.1))
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                if up == "CALCULATE" {
                    // the filter arguments see the row, not its filters
                    let alike = args
                        .iter()
                        .skip(1)
                        .flatten()
                        .all(|f| self.rowless_filter(f, &at.names.env));
                    return match alike {
                        true => self.node(e, &filtered(), cells),
                        false => Err(Halt::Leave),
                    };
                }
                if up == "IF.EAGER" || pure_function(&up, args.len()) {
                    return self.call_node(e, name, args, at, cells);
                }
                Err(Halt::Leave)
            }
            _ => self.shaped(e, at, cells),
        }
    }

    /// The values of `e` in the rows `combos` (codes of the axes of `level`), each a row of the
    /// columns `own`.
    fn row_values(
        &mut self,
        e: &Expr,
        level: &Rc<Level>,
        own: &Rc<Vec<(ColId, usize)>>,
        around: &At,
        combos: &Combos,
    ) -> Done<Vec<V>> {
        let at = At {
            level: Rc::clone(level),
            row: Some(Rc::clone(own)),
            ..around.clone()
        };
        let mut cells = Cells::of(combos);
        let mut node = self.node(e, &at, &mut cells)?;
        self.cell_all(&mut node, &mut cells)
    }

    /// The columns and codes of the rows of `t`, iterated in `fc`; `None`: a table with other
    /// columns than those of the model, or whose rows no codes tell.
    fn source_of(&mut self, t: &Tab, fc: &FCtx) -> Done<(Source, Rows)> {
        match t {
            Tab::Tuples {
                cols,
                rows,
                levels: None,
            } => {
                let mut source = Source {
                    cols: Vec::with_capacity(cols.len()),
                    replaced: HashSet::new(),
                    table: None,
                    held: true,
                };
                let mut codes = Vec::with_capacity(cols.len());
                for (i, col) in cols.iter().enumerate() {
                    let c = col.lin.ok_or(Halt::Leave)?;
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
                let len = rows.len();
                Ok((source, Rows { len, codes }))
            }
            // a row of a table without related tables on its one side filters what its key does
            Tab::Rows {
                table,
                rows,
                ext: None,
            } => {
                if !self.keyed(fc, *table)? {
                    return Err(Halt::Leave);
                }
                let key = self.unique_col(*table)?.ok_or(Halt::Leave)?;
                let (n, d) = (self.rows(*table)?, self.col(key)?);
                let mut codes = Vec::with_capacity(rows.len());
                for r in rows.iter().map(|r| *r as usize) {
                    codes.push(d.codes.get(r).filter(|_| r < n).ok_or(Halt::Leave)?);
                }
                let source = Source {
                    cols: vec![key],
                    replaced: self.table_cols(*table).into_iter().collect(),
                    table: Some(*table),
                    held: false,
                };
                let len = codes.len();
                let codes = vec![Arc::new(codes)];
                Ok((source, Rows { len, codes }))
            }
            _ => Err(Halt::Leave),
        }
    }

    /// Whether a key tells each row of `t`, and a row filters no other table directly.
    fn keyed(&mut self, fc: &FCtx, t: TabId) -> Result<bool, Fail> {
        Ok(self.expanded_in(fc, t).len() == 1 && self.unique_col(t)?.is_some())
    }

    /// Whether the rows of `src` can be told by codes, as far as its form says: not the rows of a
    /// fact table, which are not even listed.
    fn may_tell(&mut self, src: &Expr, fc: &FCtx) -> Result<bool, Fail> {
        let mut e = src;
        for _ in 0..MAX_EXPR_DEPTH {
            match e {
                Expr::Name { name, .. } => {
                    return match self.table_id(name) {
                        Some(t) => self.keyed(fc, t),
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
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } => false,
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

    /// Whether the rows of `source` can be told by its codes for `es`: a filter on the key of a
    /// table is not one on its other columns, which `ALL(T[c])` or `ISFILTERED` would tell.
    fn rows_told(&mut self, source: &Source, es: &[&Expr]) -> bool {
        source
            .table
            .is_none_or(|t| es.iter().all(|e| !self.names_table(e, t, &mut HashSet::new(), 0)))
    }

    // --- the rows of a table ----------------------------------------------------------------------

    /// `body` for each row of `t` in `s` (context transition), computed over the rows at once;
    /// `None`: the rows are evaluated one by one.
    pub(in crate::preview::general) fn each_cells(
        &mut self,
        t: &Tab,
        body: &Expr,
        s: &Scope,
    ) -> Result<Option<Vec<V>>, Fail> {
        if off()
            || self.store.is_none()
            || !self.groups.is_empty()
            || !s.rc.is_empty()
            || t.len() < MIN_CELLS
            || t.len() == 0
            || self.reads_a_source()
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
            && !self.keyed(s.fc, *table)?
        {
            return Err(Halt::Leave);
        }
        let (source, rows) = self.source_of(t, s.fc)?;
        if !self.rows_told(&source, &[body]) {
            return Err(Halt::Leave);
        }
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
            // a small table is often iterated again in the next cell, under another filter: a scan
            // grouped by the filter's column serves them all ([`Engine::folded`])
            parts: if rows.len <= SMALL { 2 } else { 1 },
        });
        let own = Rc::new(match source.held {
            true => level.axes.clone(),
            false => Vec::new(),
        });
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
        };
        let width = source.cols.len();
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
        let shadow = if self.shadow {
            let mut sc = s.fc.child();
            sc.filters.extend(self.tab_filters(s.fc, t)?);
            Some(std::mem::replace(&mut self.outer, sc))
        } else {
            None
        };
        let v = self.row_values(body, &level, &own, &around, &combos);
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
        if depth > MAX_MEASURE_DEPTH {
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
                src.is_some_and(|x| !matches!(x, Expr::Name { .. }))
            }
            _ => inside(e)
                .into_iter()
                .any(|x| self.iterates_values(CellItem::Expr(x), seen, d)),
        }
    }

    // --- a table in each cell -----------------------------------------------------------------------

    /// `body` for each row of `src` that passes `keep`, in each different context the cells see
    /// there, given to `fold` in the rows' order.
    fn over<R: Clone>(
        &mut self,
        src: &Expr,
        keep: Option<&Expr>,
        body: Option<&Expr>,
        at: &At,
        cells: &mut Cells<'_>,
        fold: &mut Fold<'_, Self, R>,
    ) -> Done<Over<R>> {
        let exprs: Vec<&Expr> = keep.into_iter().chain(body).collect();
        if at.row.is_some()
            || at.names.in_expr(src)
            || exprs.iter().any(|e| at.names.in_expr(e))
            // `ALLSELECTED` in a row restores the context of the iteration, another in each cell
            || self.shadow && !self.pure_exprs(&exprs)
            || !self.may_tell(src, &at.level.fc)?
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
        for k in 0..of_tables.count {
            let i = of_tables.a_cell(k).ok_or(Halt::Leave)?;
            let t = self.in_cell(at, cells, i, |eng, s, _| eng.table(src, s))?;
            let (got, rows) = self.source_of(&t, &at.level.fc)?;
            match &mut source {
                None => source = Some(got),
                Some(s) if s.cols == got.cols && s.table == got.table => s.held &= got.held,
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
            if held > MAX_ROWS {
                return Err(Halt::Leave);
            }
        }
        let source = source.ok_or(Halt::Leave)?;
        if !self.rows_told(&source, &exprs) {
            return Err(Halt::Leave);
        }
        // the context of a row: the cell's, its filters on the iterated columns replaced
        let mut fc = at.level.fc.child();
        self.remove_cols(&mut fc.filters, &source.replaced)?;
        let kept = at.level.axes.iter().filter(|(c, _)| !source.replaced.contains(c));
        let mut level = Level {
            fc,
            axes: kept.copied().collect(),
            parts: 1,
        };
        let inner = At {
            level: Rc::new(Level {
                fc: level.fc.child(),
                axes: level.axes.clone(),
                parts: 1,
            }),
            ..at.clone()
        };
        let mut sees = Vec::new();
        for e in &exprs {
            sees.extend(self.touched(e, false, &inner)?);
        }
        level.axes.retain(|(_, p)| sees.contains(p));
        // the different (codes seen, table)
        let mut all: Vec<usize> = level.axes.iter().map(|(_, p)| *p).chain(seen).collect();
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
            let codes: Vec<u32> = level
                .axes
                .iter()
                .map(|(_, p)| combo.get(*p).copied().unwrap_or(0))
                .collect();
            let id = *ids.entry((table, codes)).or_insert_with_key(|key| {
                groups.push(key.clone());
                groups.len().saturating_sub(1)
            });
            group_of.push(id);
        }
        drop(ids);
        self.implied(&mut level, &source, &tables, &mut groups, &exprs)?;
        // their rows, a block of groups at a time
        let ahead = level.axes.len();
        let width = ahead.saturating_add(source.cols.len());
        level.axes = (level.axes.iter().map(|(c, _)| *c))
            .chain(source.cols.iter().copied())
            .zip(0..)
            .collect();
        let own = Rc::new(match source.held {
            true => level.axes.iter().skip(ahead).copied().collect(),
            false => Vec::new(),
        });
        let level = Rc::new(level);
        let mut out = Vec::with_capacity(groups.len());
        let mut from = 0usize;
        while from < groups.len() {
            let mut lens = Vec::new();
            let mut total = 0usize;
            for (t, _) in groups.iter().skip(from) {
                let len = tables.get(*t).map_or(0, |t| t.len);
                if !lens.is_empty() && total.saturating_add(len) > BLOCK {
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
            let mut combos = Combos::with_capacity(width, total);
            let mut combo = Vec::with_capacity(width);
            for (t, codes) in groups.iter().skip(from).take(lens.len()) {
                let rows = tables.get(*t).ok_or(Halt::Leave)?;
                for i in 0..rows.len {
                    combo.extend_from_slice(codes);
                    rows.push_to(i, &mut combo);
                    combos.push(&combo);
                    combo.clear();
                }
            }
            if let Some(keep) = keep.filter(|_| total > 0) {
                let passes = self.row_values(keep, &level, &own, at, &combos)?;
                let mut left = Combos::with_capacity(width, total);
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
            let mut values = match body {
                Some(body) if combos.len() > 0 => self.row_values(body, &level, &own, at, &combos)?,
                _ => Vec::new(),
            }
            .into_iter();
            for len in &lens {
                let vals = values.by_ref().take(*len).collect();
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
        if size <= MANY_GROUPS {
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
        let src = need(args, 0, f)?;
        let body = match f {
            "COUNTROWS" => None,
            _ => Some(need(args, 1, f)?),
        };
        let mut fold = |eng: &mut Self, vals: Vec<V>, len: usize| -> Done<V> {
            Ok(match body {
                None if len == 0 => V::Blank,
                None => V::Num(len as f64),
                Some(body) => eng.iterate_agg(f, vals, src, body)?,
            })
        };
        // the condition of a `FILTER` in the rows too, when it is one of their measures
        if let Expr::Call { name, args: fa, .. } = src
            && name.eq_ignore_ascii_case("FILTER")
            && let (Some(t), Some(keep)) = (arg(fa, 0), arg(fa, 1))
        {
            match self.over(t, Some(keep), body, at, cells, &mut fold) {
                Err(Halt::Leave) => {}
                r => return r.map(|o| Node::Values(o.of, Some(o.keys))),
            }
        }
        if body.is_none() {
            return Err(Halt::Leave);
        }
        let o = self.over(src, None, body, at, cells, &mut fold)?;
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
        let o = self.over(src, None, Some(body), at, cells, &mut fold)?;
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
        }
        Ok(out)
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
