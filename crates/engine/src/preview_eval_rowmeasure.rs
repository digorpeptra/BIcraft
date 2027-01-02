//! A measure in a condition over the rows of a fact table (`FILTER(Sales, [Amount] > 1000)`), as
//! an expression over the row's own columns (`docs/dev/engine.md`, "Conditions over the rows of a fact"; G239).
//! Role: convert dax-expression row
//!
//! In a row of `Sales` the measure sees that row alone: the context transition filters every
//! column of the expanded table to the row's values, and so replaces every filter there was on
//! them. An aggregation of a column of `Sales` is then the row's own value, or as many times that
//! value as the table holds rows equal to it ([`Engine::equal_rows`]), and an iterator over `Sales`
//! its body in that row. The reference compares the row with every other one, for each row: no fact
//! of a million rows is answered so.
//!
//! [`Engine::over_row`] writes the condition with each aggregation as that value, through variables,
//! operators and pure functions. A part whose `CALCULATE` leaves only some of the row's filters is
//! its value by key ([`Engine::by_key`]). It gives up on anything else, and the general path runs.

use bicraft_env::seams::Seam;
use bicraft_model::NameCase;
use std::sync::Arc;

use bicraft_dax::Span;
use bicraft_dax::ast::{Binding, Expr};
use bicraft_vertipaq::CellValue;

use super::once::inside;
use super::storage::keyed::{Seen, own_function};
use super::storage::{pure_function, word_argument};
use super::{Agg, Bind, ColId, Engine, Env, Fail, MAX_EXPR_DEPTH, Scope, Tab, TabId};

/// Rows hashed by a task.
const CHUNK: Seam = Seam::new("rowmeasure::CHUNK", 1 << 16);

/// Parts the hashes of the rows are sorted by.
const PARTS: Seam = Seam::new("rowmeasure::PARTS", 256);

/// Most different numbers of equal rows a condition is evaluated for.
const MAX_TIMES: usize = 8;

/// Values a double holds whatever they are multiplied by here.
const EXACT: u64 = 1 << 52;

/// The rows of a table that have equal rows.
#[derive(Debug, Default)]
pub(super) struct EqualRows {
    /// Each such row, with how many rows are equal to it (itself among them).
    pub(super) rows: Vec<(u32, u32)>,
    /// The different numbers of `rows`.
    pub(super) times: Vec<u32>,
}

/// Where a part of the condition is.
#[derive(Clone, Copy)]
struct At<'c> {
    /// A column is the row's: in the row itself, or in an iterator over the rows equal to it.
    row: bool,
    /// The filter context the row made; `None`: that of `FILTER`, in the row itself.
    seen: Option<&'c Seen>,
    /// In a measure's expression, which sees no variable of the condition.
    measure: bool,
}

/// Most measures written over a row in one condition: a program holds fewer operations.
const MAX_WRITTEN: usize = 256;

impl Engine<'_, '_> {
    /// Whether the row turns into filters in the condition `e`: it holds a measure or `CALCULATE`.
    pub(super) fn turns_row(&mut self, e: &Expr, depth: usize) -> bool {
        let d = depth.saturating_add(1);
        depth > MAX_EXPR_DEPTH
            || match e {
                Expr::Column { table, name, .. } => self.measure_def(table.as_deref(), name).is_some(),
                Expr::Call { name, .. } if name.eq_ignore_ascii_case("CALCULATE") => true,
                _ => inside(e).into_iter().any(|x| self.turns_row(x, d)),
            }
    }

    /// The condition `e` over the rows of `t` with its measures as expressions over the row, for
    /// a row that `times` rows are equal to; `None`: it holds one that is not. `s`: the filter
    /// context around the row, turned into filters with it. `equal`: `times` counts.
    pub(super) fn over_row(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        times: u32,
        equal: &mut bool,
    ) -> Result<Option<Expr>, Fail> {
        let at = At {
            row: true,
            seen: None,
            measure: false,
        };
        self.facts.written = 0;
        self.over_row_at(e, t, s, at, times, equal, 0)
    }

    /// `e`, whose value no row context decides, in the context `seen` of a row of `t`.
    #[allow(clippy::too_many_arguments)]
    fn in_context(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        (seen, measure): (&Seen, bool),
        times: u32,
        equal: &mut bool,
        depth: usize,
    ) -> Result<Option<Expr>, Fail> {
        if !seen.alone {
            return self.by_key(e, t, s, seen);
        }
        let at = At {
            row: false,
            seen: Some(seen),
            measure,
        };
        self.over_row_at(e, t, s, at, times, equal, depth)
    }

    #[allow(clippy::too_many_arguments)]
    fn over_row_at(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        at: At<'_>,
        times: u32,
        equal: &mut bool,
        depth: usize,
    ) -> Result<Option<Expr>, Fail> {
        if depth > 32 {
            return Ok(None);
        }
        let d = depth.saturating_add(1);
        Ok(match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => Some(e.clone()),
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                (!at.measure || s.env.iter().any(|(n, _)| *n == lower)).then(|| e.clone())
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => match self.measure_def(table.as_deref(), name) {
                None => at.row.then(|| e.clone()),
                Some(def) => {
                    let Some(body) = def.expr.as_ref() else {
                        return Ok(None);
                    };
                    // (one is written each time it is read: measures that read others twice, a few
                    // levels down, would be millions)
                    self.facts.written = self.facts.written.saturating_add(1);
                    if self.facts.written > MAX_WRITTEN {
                        return Ok(None);
                    }
                    let env = Env::new();
                    let own = Scope { env: &env, ..*s };
                    let made;
                    let seen = match at.seen {
                        Some(seen) if !at.row => seen,
                        around => {
                            made = self.seen_by_row(t, around.map_or(s.fc, |a| &a.fc))?;
                            &made
                        }
                    };
                    self.in_context(body, t, &own, (seen, true), times, equal, d)?
                }
            },
            Expr::Unary { op, operand, span } => {
                self.over_row_at(operand, t, s, at, times, equal, d)?
                    .map(|x| Expr::Unary {
                        op: op.clone(),
                        operand: Box::new(x),
                        span: *span,
                    })
            }
            Expr::Binary { op, lhs, rhs, span } if !op.eq_ignore_ascii_case("IN") => {
                let a = self.over_row_at(lhs, t, s, at, times, equal, d)?;
                let b = self.over_row_at(rhs, t, s, at, times, equal, d)?;
                a.zip(b).map(|(a, b)| Expr::Binary {
                    op: op.clone(),
                    lhs: Box::new(a),
                    rhs: Box::new(b),
                    span: *span,
                })
            }
            Expr::Chain { operands, ops, span } if !ops.contains(&"IN") => {
                let mut over = Vec::with_capacity(operands.len());
                for x in operands {
                    match self.over_row_at(x, t, s, at, times, equal, d)? {
                        Some(x) => over.push(x),
                        None => return Ok(None),
                    }
                }
                Some(Expr::Chain {
                    operands: over,
                    ops: ops.clone(),
                    span: *span,
                })
            }
            Expr::Var { bindings, body, span } => {
                let mut env = s.env.clone();
                let mut over = Vec::with_capacity(bindings.len());
                for b in bindings {
                    let inner = Scope { env: &env, ..*s };
                    // (a table is the general path's)
                    if self.is_table_expr(&b.value, &env) {
                        return Ok((at.row && at.seen.is_none()).then(|| e.clone()));
                    }
                    let Some(value) = self.over_row_at(&b.value, t, &inner, at, times, equal, d)? else {
                        return Ok(None);
                    };
                    // (another value in each row: bound to a table, no expression takes it for one
                    // of the filter context)
                    env.push((b.name.to_lowercase(), Bind::T(Tab::rows_of(t, Vec::new()))));
                    over.push(Binding { value, ..b.clone() });
                }
                let inner = Scope { env: &env, ..*s };
                self.over_row_at(body, t, &inner, at, times, equal, d)?
                    .map(|body| Expr::Var {
                        bindings: over,
                        body: Box::new(body),
                        span: *span,
                    })
            }
            Expr::Call {
                name,
                name_span,
                args,
                span,
            } => {
                let up = name.to_ascii_uppercase();
                if up == "CALCULATE" {
                    let Some(Some(of)) = args.first() else {
                        return Ok(None);
                    };
                    let made;
                    let mut seen = match at.seen {
                        Some(seen) if !at.row => seen,
                        around => {
                            made = self.seen_by_row(t, around.map_or(s.fc, |a| &a.fc))?;
                            &made
                        }
                    };
                    let changed;
                    if args.len() > 1 {
                        changed = match self.seen_in(seen, t, args, s)? {
                            Some(c) => c,
                            None => return Ok(None),
                        };
                        seen = &changed;
                    }
                    return self.in_context(of, t, s, (seen, at.measure), times, equal, d);
                }
                if let Some(seen) = at.seen {
                    if seen.alone
                        && let Some((agg, c)) = self.direct_agg(e, s.env, 0)
                        && self.col_table(c)? == t
                    {
                        *equal = true;
                        return self.of_row(agg, c, t, times);
                    }
                    if seen.alone
                        && let Some(over) =
                            self.over_equal_rows(&up, args, t, s, (seen, at.measure), times, equal, d)?
                    {
                        return Ok(Some(over));
                    }
                    if !pure_function(&up, args.len()) && !(at.row && up == "RELATED") {
                        return self.by_key(e, t, s, seen);
                    }
                }
                if !pure_function(&up, args.len()) {
                    // (an aggregation in the row itself reads the filter context of `FILTER`)
                    return Ok(at.row.then(|| e.clone()));
                }
                let mut out = Vec::with_capacity(args.len());
                for (i, a) in args.iter().enumerate() {
                    out.push(match a {
                        a if word_argument(&up, i) => a.clone(),
                        None => None,
                        Some(a) => match self.over_row_at(a, t, s, at, times, equal, d)? {
                            Some(x) => Some(x),
                            None => return Ok(None),
                        },
                    });
                }
                Some(Expr::Call {
                    name: name.clone(),
                    name_span: *name_span,
                    args: out,
                    span: *span,
                })
            }
            _ => (at.row && at.seen.is_none()).then(|| e.clone()),
        })
    }

    /// `SUMX`, `AVERAGEX`… or `COUNTROWS(FILTER(…))` (`f`) over `t`, of which the context `seen`
    /// shows the row and those equal to it: its body in the row, as many times; `None`: another table
    /// or function.
    #[allow(clippy::too_many_arguments)]
    fn over_equal_rows(
        &mut self,
        f: &str,
        args: &[Option<Expr>],
        t: TabId,
        s: &Scope,
        (seen, measure): (&Seen, bool),
        times: u32,
        equal: &mut bool,
        depth: usize,
    ) -> Result<Option<Expr>, Fail> {
        let (mut src, body) = match (f, args) {
            ("SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX", [Some(src), Some(body)]) => {
                (src, Some(body))
            }
            ("COUNTROWS", [Some(src)]) => (src, None),
            _ => return Ok(None),
        };
        let mut keep = None;
        if let Expr::Call { name, args, .. } = src
            && name.eq_ignore_ascii_case("FILTER")
            && let [Some(of), Some(test)] = args.as_slice()
        {
            (src, keep) = (of, Some(test));
        }
        let Expr::Name { name, .. } = src else {
            return Ok(None);
        };
        if self.table_id(name) != Some(t) || s.env.iter().any(|(n, _)| n.same_name(name)) {
            return Ok(None);
        }
        let at = At {
            row: true,
            seen: Some(seen),
            measure,
        };
        *equal = true;
        let span = Span::default();
        let call = |name: String, args: Vec<Expr>| Expr::Call {
            name,
            name_span: span,
            args: args.into_iter().map(Some).collect(),
            span,
        };
        let number = Expr::Number {
            text: times.to_string(),
            span,
        };
        let value = match body {
            None => number,
            Some(body) => match self.over_row_at(body, t, s, at, times, equal, depth)? {
                Some(x) => call(own_function(f), vec![x, number]),
                None => return Ok(None),
            },
        };
        Ok(match keep {
            None => Some(value),
            Some(test) => self
                .over_row_at(test, t, s, at, times, equal, depth)?
                .map(|test| call("IF".into(), vec![test, value])),
        })
    }

    /// `agg(c)` over the `times` rows of `t` equal to one, as an expression over that row; `None`:
    /// a column of another table, or a value this does not surely give to the last digit.
    fn of_row(&mut self, agg: Agg, c: ColId, t: TabId, times: u32) -> Result<Option<Expr>, Fail> {
        if self.col_table(c)? != t {
            return Ok(None);
        }
        let d = self.col(c)?;
        let (any_cur, all_cur, all_int) = d.kinds();
        let most = u64::from(times);
        // sums of the values are exact: whole numbers, Currency, or one double
        let summed = d.values.cells().all(|v| match v.as_ref() {
            CellValue::Null => true,
            CellValue::Int(n) | CellValue::Decimal(n) => n.unsigned_abs().saturating_mul(most) < EXACT,
            CellValue::Real(x) => times == 1 && x.is_finite() && !(*x == 0.0 && x.is_sign_negative()),
            _ => false,
        }) && (all_int || all_cur || !any_cur);
        let compared = d
            .values
            .cells()
            .all(|v| !matches!(v.as_ref(), CellValue::Text(_) | CellValue::Bool(_)));
        let span = Span::default();
        let column = Expr::Column {
            table: self.tabs.get(t).map(|i| i.name.clone()),
            table_span: None,
            name: self.cols.get(c).map(|i| i.name.clone()).unwrap_or_default(),
            variation: None,
            span,
        };
        // (its name must not be a measure's too)
        if self.own_column(&column, t) != Some(c) {
            return Ok(None);
        }
        let number = |n: u32| Expr::Number {
            text: n.to_string(),
            span,
        };
        let call = |name: &str, args: Vec<Expr>| Expr::Call {
            name: name.into(),
            name_span: span,
            args: args.into_iter().map(Some).collect(),
            span,
        };
        let blank = || call("BLANK", Vec::new());
        let unless_blank = |a: Expr, b: Expr| call("IF", vec![call("ISBLANK", vec![column.clone()]), a, b]);
        Ok(Some(match agg {
            Agg::Sum if summed && times == 1 => column,
            Agg::Sum if summed => Expr::Binary {
                op: "*".into(),
                lhs: Box::new(column),
                rhs: Box::new(number(times)),
                span,
            },
            Agg::Avg if summed => column,
            Agg::Min | Agg::Max if compared => column,
            Agg::CountRows => number(times),
            Agg::Count => unless_blank(blank(), number(times)),
            Agg::CountBlank => unless_blank(number(times), blank()),
            Agg::Distinct => number(1),
            Agg::DistinctNoBlank => unless_blank(blank(), number(1)),
            _ => return Ok(None),
        }))
    }

    /// The rows of `t` equal to another in every column, found once and kept with the storage
    /// engine's results; `None`: rows whose hash is one but not their values, or too many
    /// different numbers of equal rows.
    pub(super) fn equal_rows(&mut self, t: TabId) -> Result<Option<Arc<EqualRows>>, Fail> {
        if let Some(e) = self.kept_equal_rows(t)? {
            return Ok(e);
        }
        let e = if self.unique_col(t)?.is_some() {
            Some(EqualRows::default())
        } else {
            self.find_equal_rows(t)?
        };
        let e = e.map(Arc::new);
        self.keep_equal_rows(t, e.clone())?;
        Ok(e)
    }

    fn find_equal_rows(&mut self, t: TabId) -> Result<Option<EqualRows>, Fail> {
        let n = self.rows(t)?;
        if u32::try_from(n).is_err() {
            return Ok(None);
        }
        let mut datas = Vec::new();
        for c in self.table_cols(t) {
            // (the columns a context transition filters by: a calculated one not computed yet tells no more rows apart)
            if !self.not_computed(c)
                && let Ok(d) = self.col(c)
            {
                datas.push(d);
            }
        }
        self.tick(n.saturating_mul(datas.len().max(1)))?;
        let _held = self.charge_bytes(&move || format!("the hashes of {n} rows"), n.saturating_mul(24))?;
        // the rows of each task by the part of their hash
        let hashed = |task: usize| -> Vec<Vec<(u64, u32)>> {
            let from = task.saturating_mul(CHUNK.get());
            let len = CHUNK.get().min(n.saturating_sub(from));
            let mut hashes = vec![0u64; len];
            let mut unpacked = Vec::new();
            for d in &datas {
                let col = d.codes.col();
                for (h, code) in hashes.iter_mut().zip(col.block(from, len, &mut unpacked)) {
                    *h = mix(*h ^ u64::from(*code));
                }
            }
            let mut parts = vec![Vec::new(); PARTS.get()];
            for (i, h) in hashes.into_iter().enumerate() {
                let row = u32::try_from(from.saturating_add(i)).unwrap_or(u32::MAX);
                if let Some(p) = parts.get_mut((h >> 56) as usize) {
                    p.push((h, row));
                }
            }
            parts
        };
        let Some(tasks) = bicraft_scan::pool::map(n.div_ceil(CHUNK.get()), hashed) else {
            return super::internal();
        };
        self.tick(n)?;
        let equal = |a: u32, b: u32| {
            datas
                .iter()
                .all(|d| d.codes.get(a as usize) == d.codes.get(b as usize))
        };
        let found = bicraft_scan::pool::map(PARTS.get(), |part| -> Option<Vec<(u32, u32)>> {
            let mut of: Vec<(u64, u32)> = Vec::new();
            for t in &tasks {
                of.extend(t.get(part).into_iter().flatten());
            }
            of.sort_unstable();
            let mut out = Vec::new();
            for same in of.chunk_by(|a, b| a.0 == b.0) {
                let [(_, first), rest @ ..] = same else { continue };
                if rest.is_empty() {
                    continue;
                }
                if !rest.iter().all(|(_, r)| equal(*first, *r)) {
                    return None;
                }
                let times = u32::try_from(same.len()).ok()?;
                out.extend(same.iter().map(|(_, r)| (*r, times)));
            }
            Some(out)
        });
        let Some(found) = found else {
            return super::internal();
        };
        let mut rows = Vec::new();
        for part in found {
            match part {
                Some(mut p) => rows.append(&mut p),
                None => return Ok(None),
            }
        }
        rows.sort_unstable();
        let mut times: Vec<u32> = rows.iter().map(|(_, n)| *n).collect();
        times.sort_unstable();
        times.dedup();
        Ok((times.len() <= MAX_TIMES).then_some(EqualRows { rows, times }))
    }
}

/// A 64-bit mix (splitmix64's finalizer).
fn mix(x: u64) -> u64 {
    let x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}
