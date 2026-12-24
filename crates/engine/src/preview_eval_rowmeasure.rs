//! A measure in a condition over the rows of a fact table (`FILTER(Sales, [Amount] > 1000)`), as
//! an expression over the row's own columns (`docs/storage-engine.md`, "Filters over the fact
//! table"; G239).
//! Role: convert dax-expression row
//!
//! In a row of `Sales` the measure sees that row alone: the context transition filters every
//! column of the expanded table to the row's values, and so replaces every filter there was on
//! them. An aggregation of a column of `Sales` is then the row's own value, or as many times that
//! value as the table holds rows equal to it ([`Engine::equal_rows`]). The reference compares the
//! row with every other one, for each row: no fact of a million rows is answered so.
//!
//! [`Engine::over_row`] writes the condition with each aggregation as that value. It gives up on
//! anything whose value is not the row's (another table's column, a filter argument of
//! `CALCULATE`, a variable in the measure), and the general path runs.

use std::sync::Arc;

use bicraft_dax::Span;
use bicraft_dax::ast::Expr;
use bicraft_vertipaq::CellValue;

use super::storage::pure_function;
use super::{Agg, ColId, Engine, Env, Fail, TabId};

/// Rows hashed by a task.
const CHUNK: usize = 1 << 16;

/// Parts the hashes of the rows are sorted by.
const PARTS: usize = 256;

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
#[derive(Clone, Copy, PartialEq)]
enum At {
    /// In the row.
    Row,
    /// In `CALCULATE(…)`: an aggregation is the row's.
    Calculate,
    /// In a measure's expression, which sees no variable of the condition either.
    Measure,
}

impl Engine<'_, '_> {
    /// The condition `e` over the rows of `t` with its measures as expressions over the row, for
    /// a row that `times` rows are equal to; `None`: it holds one that is not. `found`: it holds
    /// a measure.
    pub(super) fn over_row(
        &mut self,
        e: &Expr,
        t: TabId,
        env: &Env,
        times: u32,
        found: &mut bool,
    ) -> Result<Option<Expr>, Fail> {
        self.over_row_at(e, t, env, times, At::Row, found, 0)
    }

    #[allow(clippy::too_many_arguments)]
    fn over_row_at(
        &mut self,
        e: &Expr,
        t: TabId,
        env: &Env,
        times: u32,
        at: At,
        found: &mut bool,
        depth: usize,
    ) -> Result<Option<Expr>, Fail> {
        if depth > 32 {
            return Ok(None);
        }
        let d = depth.saturating_add(1);
        Ok(match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } => Some(e.clone()),
            Expr::Name { .. } => (at != At::Measure).then(|| e.clone()),
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => match self.measure_def(table.as_deref(), name) {
                None => (at == At::Row).then(|| e.clone()),
                Some(def) => {
                    *found = true;
                    let Some(body) = def.expr.as_ref() else {
                        return Ok(None);
                    };
                    self.over_row_at(body, t, &Env::new(), times, At::Measure, found, d)?
                }
            },
            Expr::Unary { op, operand, span } => {
                self.over_row_at(operand, t, env, times, at, found, d)?
                    .map(|x| Expr::Unary {
                        op: op.clone(),
                        operand: Box::new(x),
                        span: *span,
                    })
            }
            Expr::Binary { op, lhs, rhs, span } if !op.eq_ignore_ascii_case("IN") => {
                let a = self.over_row_at(lhs, t, env, times, at, found, d)?;
                let b = self.over_row_at(rhs, t, env, times, at, found, d)?;
                a.zip(b).map(|(a, b)| Expr::Binary {
                    op: op.clone(),
                    lhs: Box::new(a),
                    rhs: Box::new(b),
                    span: *span,
                })
            }
            Expr::Chain { operands, ops, span } => {
                let mut over = Vec::with_capacity(operands.len());
                for x in operands {
                    match self.over_row_at(x, t, env, times, at, found, d)? {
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
            Expr::Call {
                name,
                name_span,
                args,
                span,
            } => {
                let up = name.to_ascii_uppercase();
                if up == "CALCULATE" {
                    *found = true;
                    let [Some(of)] = args.as_slice() else {
                        return Ok(None);
                    };
                    let at = if at == At::Row { At::Calculate } else { at };
                    return self.over_row_at(of, t, env, times, at, found, d);
                }
                if at != At::Row
                    && let Some((agg, c)) = self.direct_agg(e, env, 0)
                {
                    return self.of_row(agg, c, t, times);
                }
                if !pure_function(&up, args.len()) {
                    // (an aggregation in the row itself reads the filter context of `FILTER`)
                    return Ok((at == At::Row).then(|| e.clone()));
                }
                let mut out = Vec::with_capacity(args.len());
                for a in args {
                    out.push(match a {
                        None => None,
                        Some(a) => match self.over_row_at(a, t, env, times, at, found, d)? {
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
            _ => (at == At::Row).then(|| e.clone()),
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
        let summed = d.values.iter().all(|v| match v {
            CellValue::Null => true,
            CellValue::Int(n) | CellValue::Decimal(n) => n.unsigned_abs().saturating_mul(most) < EXACT,
            CellValue::Real(x) => times == 1 && x.is_finite() && !(*x == 0.0 && x.is_sign_negative()),
            _ => false,
        }) && (all_int || all_cur || !any_cur);
        let compared = d
            .values
            .iter()
            .all(|v| !matches!(v, CellValue::Text(_) | CellValue::Bool(_)));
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
            // (the columns a context transition filters by)
            if let Ok(d) = self.col(c) {
                datas.push(d);
            }
        }
        self.tick(n.saturating_mul(datas.len().max(1)))?;
        let _held = self.charge_bytes(&move || format!("the hashes of {n} rows"), n.saturating_mul(24))?;
        // the rows of each task by the part of their hash
        let hashed = |task: usize| -> Vec<Vec<(u64, u32)>> {
            let from = task.saturating_mul(CHUNK);
            let len = CHUNK.min(n.saturating_sub(from));
            let mut hashes = vec![0u64; len];
            let mut unpacked = Vec::new();
            for d in &datas {
                let col = d.codes.col();
                for (h, code) in hashes.iter_mut().zip(col.block(from, len, &mut unpacked)) {
                    *h = mix(*h ^ u64::from(*code));
                }
            }
            let mut parts = vec![Vec::new(); PARTS];
            for (i, h) in hashes.into_iter().enumerate() {
                let row = u32::try_from(from.saturating_add(i)).unwrap_or(u32::MAX);
                if let Some(p) = parts.get_mut((h >> 56) as usize) {
                    p.push((h, row));
                }
            }
            parts
        };
        let Some(tasks) = bicraft_scan::pool::map(n.div_ceil(CHUNK), hashed) else {
            return super::internal();
        };
        self.tick(n)?;
        let equal = |a: u32, b: u32| {
            datas
                .iter()
                .all(|d| d.codes.get(a as usize) == d.codes.get(b as usize))
        };
        let found = bicraft_scan::pool::map(PARTS, |part| -> Option<Vec<(u32, u32)>> {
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
