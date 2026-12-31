//! The total of several groups of a scan, one added after another: what an aggregation over a period
//! holds, and what a running total carries from a day to the next (`preview_eval_sweep.rs`).
//! Role: aggregate number

use super::super::{Scale, V, currency, deviation, spread};
use super::{Acc, Agg, ColData, ColId, Engine, Fail, scan};

/// The groups added so far.
#[derive(Debug, Clone)]
pub(super) enum Total {
    /// Rows, or values (`COUNT`, `COUNTBLANK`).
    Rows(u64),
    /// The exact sum of Currency (`true`) or whole numbers, and how many.
    Exact(bool, i128, u64),
    /// The exact sum of doubles, in the unit of their grid, and how many.
    Real(scan::Grid, i128, u64),
    /// How many numbers, their exact sum and that of their squares ([`Acc::Moments`]): apart, for a total is kept for
    /// every cell and nearly none is of these.
    Moments(Scale, Box<scan::Moments>),
    /// The least or largest rank.
    Rank(Option<u32>),
    /// The rows of each code.
    Values(Vec<u64>),
}

impl Total {
    /// Whether the groups of `acc` give `agg` by adding them one after another.
    pub(super) fn carries(agg: Agg, acc: &Acc) -> bool {
        match acc {
            Acc::Rows(_)
            | Acc::Blanks(_)
            | Acc::Cur(_)
            | Acc::Int(_)
            | Acc::Real(..)
            | Acc::Moments(..)
            | Acc::Ranks { .. } => true,
            // (a median and a percentile keep the values in their order: [`super::running`])
            Acc::Hist(..) | Acc::Counts(..) => !matches!(agg, Agg::Median | Agg::Percentile(_)),
            Acc::Distinct(_) | Acc::Sparse(_) | Acc::Numbers(..) | Acc::Value(_) | Acc::Values(_) => false,
        }
    }

    /// No group of `acc`.
    pub(super) fn new(acc: &Acc) -> Total {
        match acc {
            Acc::Cur(_) => Total::Exact(true, 0, 0),
            Acc::Int(_) => Total::Exact(false, 0, 0),
            Acc::Real(grid, _) => Total::Real(*grid, 0, 0),
            Acc::Moments(grid, _) => Total::Moments(*grid, Box::default()),
            Acc::Ranks { .. } => Total::Rank(None),
            Acc::Hist(h, _) => Total::Values(vec![0; h.card]),
            Acc::Counts(k, _) => Total::Values(vec![0; k.card()]),
            _ => Total::Rows(0),
        }
    }

    /// Adds the group `g` of `acc`.
    #[inline]
    pub(super) fn add(&mut self, agg: Agg, acc: &Acc, g: usize) {
        let at = |v: &[u64]| v.get(g).copied().unwrap_or(0);
        match (self, acc) {
            (Total::Rows(n), Acc::Rows(v)) => *n = n.saturating_add(at(v)),
            (Total::Rows(n), Acc::Blanks(b)) => {
                let of = if agg == Agg::CountBlank {
                    &b.blank
                } else {
                    &b.nonblank
                };
                *n = n.saturating_add(at(of));
            }
            (Total::Exact(_, sum, n), Acc::Cur(v) | Acc::Int(v))
            | (Total::Real(_, sum, n), Acc::Real(_, v)) => {
                let (x, k) = v.get(g);
                *sum = sum.saturating_add(x);
                *n = n.saturating_add(k);
            }
            (Total::Moments(_, all), Acc::Moments(_, v)) => {
                if let Some(own) = v.get(g) {
                    all.merge(own);
                }
            }
            (Total::Rank(best), Acc::Ranks { min, max, seen, .. }) => {
                if seen.get(g).copied().unwrap_or(false) {
                    let of = if agg == Agg::Min { min.get(g) } else { max.get(g) };
                    if let Some(r) = of.copied() {
                        *best = Some(match *best {
                            Some(b) if agg == Agg::Min => b.min(r),
                            Some(b) => b.max(r),
                            None => r,
                        });
                    }
                }
            }
            (Total::Values(all), Acc::Hist(h, _)) => {
                for (a, b) in all.iter_mut().zip(h.group(g)) {
                    *a = a.saturating_add(*b);
                }
            }
            (Total::Values(all), Acc::Counts(k, _)) => {
                for (code, n) in k.group(g) {
                    if let Some(a) = all.get_mut(code as usize) {
                        *a = a.saturating_add(n);
                    }
                }
            }
            _ => {}
        }
    }

    /// Adds what the running total `b` has more than `a`, which it went on from: exact sums and counts alone.
    pub(super) fn add_between(&mut self, a: &Total, b: &Total) {
        match (self, a, b) {
            (Total::Rows(n), Total::Rows(a), Total::Rows(b)) => {
                *n = n.saturating_add(b.saturating_sub(*a));
            }
            (Total::Exact(_, sum, n), Total::Exact(_, x, k), Total::Exact(_, y, m))
            | (Total::Real(_, sum, n), Total::Real(_, x, k), Total::Real(_, y, m)) => {
                *sum = sum.saturating_add(y.saturating_sub(*x));
                *n = n.saturating_add(m.saturating_sub(*k));
            }
            _ => {}
        }
    }
}

impl Engine<'_, '_> {
    /// The value of `agg(c)` over the groups added to `total`.
    pub(super) fn total_value(
        &mut self,
        total: &Total,
        agg: Agg,
        c: ColId,
        d: &ColData,
        acc: &Acc,
    ) -> Result<V, Fail> {
        Ok(match total {
            Total::Rows(0) | Total::Exact(_, _, 0) | Total::Real(_, _, 0) | Total::Rank(None) => V::Blank,
            Total::Rows(n) => V::Num(*n as f64),
            Total::Exact(true, sum, n) => {
                return Ok(V::amount_of(match agg {
                    Agg::Avg => currency::div_wide(*sum, i128::from(*n)),
                    _ => Some(*sum),
                })?);
            }
            Total::Exact(false, sum, n) => match agg {
                Agg::Avg => V::Num(*sum as f64 / *n as f64),
                _ => V::whole_result(*sum),
            },
            Total::Real(grid, sum, count) => {
                let total = grid.value(*sum);
                match agg {
                    Agg::Avg => V::Num(total / *count as f64),
                    _ => V::Num(total),
                }
            }
            Total::Moments(grid, all) => return deviation(agg, all, *grid),
            Total::Rank(Some(r)) => {
                let order = match acc {
                    Acc::Ranks { order, .. } => order.as_ref(),
                    _ => None,
                };
                V::of_code(&d.values, self.code_of_rank(d, order, *r))
            }
            Total::Values(counts) => {
                self.tick(counts.len())?;
                let nums = self.spread_nums(agg, c, d)?;
                let nums = nums.as_deref().map(Vec::as_slice);
                return spread(agg, d, nums, super::super::held_codes(counts));
            }
        })
    }
}
