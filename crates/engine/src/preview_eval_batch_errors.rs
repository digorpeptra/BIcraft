//! Errors carried beside the values of a column (`docs/dev/engine.md`, "Errors"): which rows have one, and each
//! different error once. One that no expression asks for goes away with its rows; one that reaches the answer is
//! told in the evaluator's words, that of the first row it would have read.
//!
//! Role: evaluate dax-expression column

use bicraft_env::seams::Seam;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use bicraft_scan::pool;

use super::super::super::super::Culprit;
use super::super::super::Fail;
use super::super::super::storage::blocks::stops;
use super::{Codes, Failing, gathered};
use crate::preview::seam;

/// Why a row has no value.
pub(in super::super::super) type Wrong = Arc<Fail>;

/// The errors of some rows.
#[derive(Clone, Debug)]
pub(in super::super) struct Errors {
    /// For each row its place in the list, from 1; 0: the row has a value.
    pub(in super::super) of: Codes,
    pub(in super::super) list: Arc<Vec<Wrong>>,
}

/// Different errors, numbered as they are met.
#[derive(Default)]
pub(in super::super) struct Listing {
    list: Vec<Wrong>,
    /// Those of each hash of a text.
    by: HashMap<u64, Vec<u32>>,
    /// Most of them that are kept; `None`: all.
    most: Option<usize>,
}

/// Rows of a column whose errors are all kept; of those after them, each task keeps [`KEPT`]. A column may have as
/// many errors as texts, each as long: the first rows are those an answer tells.
const FIRST_ROWS: Seam = seam("batch::errors::FIRST_ROWS", 1 << 18, 64);
const KEPT: Seam = Seam::new("batch::errors::KEPT", 64);

/// The text two errors must share to be one.
fn words(f: &Fail) -> &str {
    use super::super::super::super::store::Miss;
    match f {
        Fail::Unsupported(r) | Fail::Miss(Miss::Unavailable(r) | Miss::Error(r)) => r,
        Fail::Dax(e) => &e.why,
    }
}

/// Bytes an error takes.
fn held(e: &Wrong) -> usize {
    words(e).len().saturating_add(96)
}

impl Listing {
    /// That of the rows from `row` on, those of one task.
    pub(in super::super) fn from(row: usize) -> Listing {
        Listing {
            most: (row >= FIRST_ROWS.get()).then_some(KEPT.get()),
            ..Listing::default()
        }
    }

    /// The number of `e` among them, from 1.
    pub(in super::super) fn number(&mut self, e: &Wrong) -> u32 {
        let next = u32::try_from(self.list.len())
            .unwrap_or(u32::MAX - 1)
            .saturating_add(1);
        if self.list.last().is_some_and(|l| Arc::ptr_eq(l, e)) {
            return next.saturating_sub(1);
        }
        let mut h = DefaultHasher::new();
        words(e).hash(&mut h);
        let same = self.by.entry(h.finish()).or_default();
        let at = |k: &u32| self.list.get((*k as usize).saturating_sub(1));
        if let Some(k) = same
            .iter()
            .find(|k| at(k).is_some_and(|x| Arc::ptr_eq(x, e) || **x == **e))
        {
            return *k;
        }
        if self.most.is_some_and(|most| self.list.len() >= most) {
            let other = Arc::new(Fail::dax(
                "a value is an error, one of too many different ones for its text to be kept",
            ));
            self.most = None;
            let k = self.number(&other);
            self.most = Some(0);
            return k;
        }
        same.push(next);
        self.list.push(Arc::clone(e));
        next
    }

    /// Bytes it holds.
    pub(in super::super) fn bytes(&self) -> usize {
        self.list.iter().map(held).sum()
    }

    pub(in super::super) fn errors(self, of: Vec<u32>) -> Option<Errors> {
        (!self.list.is_empty()).then(|| Errors {
            of: Arc::new(of),
            list: Arc::new(self.list),
        })
    }
}

/// The failure of the engine as the error of a value, or as the end of the question: its time, its work or its
/// memory is over, or its data are not there.
pub(in super::super::super) fn carried(f: Fail) -> Result<Wrong, Fail> {
    match f {
        Fail::Miss(_) => Err(f),
        f if stops(&f) => Err(f),
        f => Ok(Arc::new(f)),
    }
}

/// Whether `IFERROR` catches it.
pub(in super::super) fn caught(e: &Wrong) -> bool {
    matches!(**e, Fail::Dax(_))
}

impl Errors {
    /// The same error in each of `n` rows.
    pub(in super::super) fn everywhere(e: Wrong, n: usize) -> Errors {
        Errors {
            of: Arc::new(vec![1; n]),
            list: Arc::new(vec![e]),
        }
    }

    pub(in super::super) fn get(&self, i: usize) -> Option<&Wrong> {
        let k = self.of.get(i).copied().unwrap_or(0) as usize;
        self.list.get(k.checked_sub(1)?)
    }

    /// Those of the rows `rows`; `None`: they have none.
    pub(in super::super) fn at(&self, rows: &[u32]) -> Option<Errors> {
        Errors {
            of: Arc::new(gathered(&self.of, rows)),
            list: Arc::clone(&self.list),
        }
        .some()
    }

    /// Those of `n` rows of which these are the rows `rows`.
    pub(in super::super) fn spread(&self, rows: &[u32], n: usize) -> Errors {
        let mut of = vec![0u32; n];
        for (r, k) in rows.iter().zip(self.of.iter()) {
            if let Some(slot) = of.get_mut(*r as usize) {
                *slot = *k;
            }
        }
        Errors {
            of: Arc::new(of),
            list: Arc::clone(&self.list),
        }
    }

    /// Itself when some row has an error.
    pub(in super::super) fn some(self) -> Option<Errors> {
        self.of.iter().any(|k| *k != 0).then_some(self)
    }

    /// Bytes they hold.
    pub(in super::super) fn bytes(&self) -> usize {
        let texts: usize = self.list.iter().map(held).sum();
        self.of.len().saturating_mul(4).saturating_add(texts)
    }

    /// `f` of each different error.
    pub(in super::super) fn each(self, f: impl Fn(&Fail) -> Fail) -> Errors {
        Errors {
            list: Arc::new(self.list.iter().map(|e| Arc::new(f(e))).collect()),
            ..self
        }
    }
}

/// The error of each row, that of `a` first.
pub(in super::super) fn either(a: Option<Errors>, b: Option<Errors>) -> Option<Errors> {
    let (a, b) = match (a, b) {
        (a, None) => return a,
        (None, b) => return b,
        (Some(a), Some(b)) => (a, b),
    };
    if Arc::ptr_eq(&a.of, &b.of) && Arc::ptr_eq(&a.list, &b.list) {
        return Some(a);
    }
    // (the errors of both, each once: expressions repeat those of the columns they share)
    let mut listing = Listing::default();
    let own: Vec<u32> = a.list.iter().map(|e| listing.number(e)).collect();
    let more: Vec<u32> = b.list.iter().map(|e| listing.number(e)).collect();
    let to = |map: &[u32], k: u32| match (k as usize).checked_sub(1) {
        None => 0,
        Some(k) => map.get(k).copied().unwrap_or(0),
    };
    let at = |of: &Codes, i: usize| of.get(i).copied().unwrap_or(0);
    let n = a.of.len().max(b.of.len());
    let of = pool::table(n, |i| match at(&a.of, i) {
        0 => to(&more, at(&b.of, i)),
        k => to(&own, k),
    });
    listing.errors(of)
}

/// The errors of the tasks of a column, one after the other: each its rows' (none: empty), and its length.
pub(in super::super) fn joined(n: usize, parts: Vec<Failing>) -> Option<Errors> {
    if parts.iter().all(|(_, l, _)| l.list.is_empty()) {
        return None;
    }
    let mut listing = Listing::default();
    let mut of = Vec::with_capacity(n);
    for (own, list, len) in parts {
        let to: Vec<u32> = list.list.iter().map(|e| listing.number(e)).collect();
        let end = of.len().saturating_add(len);
        of.extend(own.into_iter().map(|k| match (k as usize).checked_sub(1) {
            None => 0,
            Some(k) => to.get(k).copied().unwrap_or(0),
        }));
        of.resize(end, 0);
    }
    listing.errors(of)
}

/// The error as one of the measure `name`, in the words of the evaluator.
pub(in super::super) fn of_measure(f: &Fail, name: &str) -> Fail {
    match f.clone() {
        Fail::Unsupported(r) if !r.starts_with("measure [") => {
            Fail::Unsupported(format!("measure [{name}]: {r}"))
        }
        Fail::Dax(e) => Fail::Dax(e.within(Culprit::Measure, name)),
        other => other,
    }
}
