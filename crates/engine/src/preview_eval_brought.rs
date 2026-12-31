//! The numbers that the rows of a table bring to a scan that adds up groups as it meets them (`docs/storage-engine.md`, "Every
//! group in one reading"): whole ones, units of Currency or doubles, by the code of their column or by row.
//!
//! Role: read number (fast-path)

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bicraft_scan::pool;

use super::super::super::ColData;
use super::super::{Agg, ColId, Engine, Fail};
use super::scan::{self, Added, Together};

/// What the numbers of a column are.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::preview::general) enum Of {
    Rows,
    Wholes,
    Units,
    Reals,
}

/// The numbers of a column, by code or by row.
pub(in crate::preview::general) enum Numbers {
    None,
    Whole(Arc<ColData>, Vec<i64>),
    Real(Arc<ColData>, Arc<scan::RealValues>),
}

/// The number of each row from one on, where they are held so.
pub(in crate::preview::general) fn by_row(numbers: &Numbers) -> impl Fn(usize, &mut [f64]) + Sync + '_ {
    let held = match numbers {
        Numbers::Real(_, v) => v.by_rows(),
        _ => &[],
    };
    move |from, out| {
        for (o, x) in out.iter_mut().zip(held.get(from..).unwrap_or(&[])) {
            *o = scan::RealValues::present(*x).unwrap_or(f64::from_bits(Added::NO_REAL));
        }
    }
}

/// `numbers` as a scan adds them, `fill` giving those held by row.
pub(in crate::preview::general) fn added<'a>(
    numbers: &'a Numbers,
    fill: Option<&'a (impl Fn(usize, &mut [f64]) + Sync)>,
) -> Option<Added<'a>> {
    match numbers {
        Numbers::None => None,
        Numbers::Whole(d, v) => Some(Added::whole(d.codes.col(), v.len(), |c| {
            v.get(c as usize).copied().unwrap_or(Added::NO_WHOLE)
        })),
        Numbers::Real(d, v) => Some(match (v.by_codes(), fill) {
            (None, Some(fill)) => Added::Made(fill),
            (codes, _) => {
                let codes = codes.unwrap_or(&[]);
                Added::real(d.codes.col(), codes.len(), |c| {
                    let x = codes.get(c as usize).copied().and_then(scan::RealValues::present);
                    x.unwrap_or(f64::from_bits(Added::NO_REAL))
                })
            }
        }),
    }
}

/// What several aggregations read of the rows of a table.
pub(in crate::preview::general) struct Brought {
    /// The numbers brought, and how those of a group make one.
    pub(in crate::preview::general) read: Vec<(Together, Numbers)>,
    /// For each aggregation, which of them it is made of (`None`: the rows are counted), and what these are.
    pub(in crate::preview::general) from: Vec<(Option<usize>, Of)>,
}

impl Engine<'_, '_> {
    /// What the aggregations `asked` of columns of one table read over its `n` rows, a column read for two of them brought once.
    /// `None`: other values than numbers of one kind.
    pub(in crate::preview::general) fn brought(
        &mut self,
        asked: &[(Agg, ColId)],
        n: usize,
    ) -> Result<Option<Brought>, Fail> {
        let mut out = Brought {
            read: Vec::with_capacity(asked.len()),
            from: Vec::with_capacity(asked.len()),
        };
        // (of each number brought: its column, unless only how many there are is known, and what it is)
        let mut known: Vec<(Option<ColId>, Of)> = Vec::with_capacity(asked.len());
        for (agg, c) in asked {
            let how = match agg {
                Agg::CountRows => {
                    out.from.push((None, Of::Rows));
                    continue;
                }
                Agg::Min => Together::Least,
                Agg::Max => Together::Most,
                Agg::Sum | Agg::Avg | Agg::Count => Together::Sum,
                _ => return Ok(None),
            };
            let same = |((of, _), (h, _)): (&(Option<ColId>, Of), &(Together, Numbers))| {
                *of == Some(*c) && (*h == how || *agg == Agg::Count)
            };
            if let Some(i) = known.iter().zip(&out.read).position(same) {
                out.from.push((Some(i), known.get(i).map_or(Of::Rows, |k| k.1)));
                continue;
            }
            let Some((kind, numbers)) = self.numbers_brought(*agg, *c, n)? else {
                return Ok(None);
            };
            out.from.push((Some(out.read.len()), kind));
            known.push(((*agg != Agg::Count).then_some(*c), kind));
            out.read.push((how, numbers));
        }
        Ok(Some(out))
    }

    /// The numbers of the column `c` that `agg` reads over `n` rows. `None`: other values than numbers of one kind.
    pub(in crate::preview::general) fn numbers_brought(
        &mut self,
        agg: Agg,
        c: ColId,
        n: usize,
    ) -> Result<Option<(Of, Numbers)>, Fail> {
        if agg == Agg::CountRows {
            return Ok(Some((Of::Rows, Numbers::None)));
        }
        let d = self.col_values(c)?;
        let len = d.values.len();
        let blank = d.blank_codes();
        if agg == Agg::Count {
            let mut all = vec![0i64; len];
            for b in blank {
                if let Some(x) = all.get_mut(b) {
                    *x = Added::NO_WHOLE;
                }
            }
            return Ok(Some((Of::Wholes, Numbers::Whole(d, all))));
        }
        let (some_units, units, whole) = d.kinds();
        if units || whole {
            let fine = AtomicBool::new(true);
            let mut all = pool::filled(len, |from, out: &mut [i64]| {
                if !d.values.numbers(from, out) {
                    fine.store(false, Ordering::Relaxed);
                }
            });
            if !fine.into_inner() || all.contains(&Added::NO_WHOLE) {
                return Ok(None);
            }
            for b in blank {
                if let Some(x) = all.get_mut(b) {
                    *x = Added::NO_WHOLE;
                }
            }
            let of = if units { Of::Units } else { Of::Wholes };
            return Ok(Some((of, Numbers::Whole(d, all))));
        }
        if some_units || !d.only_doubles() || d.holds_nan() {
            return Ok(None);
        }
        let nums = self.nums(c)?;
        let Some(values) = self.real_values(&d, &nums, n)? else {
            return Ok(None);
        };
        Ok(Some((Of::Reals, Numbers::Real(d, values))))
    }
}
