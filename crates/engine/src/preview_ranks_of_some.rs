//! The places of a column's values in a visual's order, of all of them or of those that its first rows hold: putting the ten
//! million different texts of a table of its own rows in order takes seconds, and the first rows, in the order of a number, read
//! a few hundred of them (`docs/dev/engine.md`, "The first rows of many groups").
//! Role: sort column value (fast-path)

use bicraft_model::NameCase;
use std::sync::Arc;

use super::{
    Ctx, Ranked, SortKey, cell_sort_key_in, compare_keys, model_table, place_codes, rank_classes, sort,
};
use super::{limit, values_tie};
use crate::preview::store::{ColData, Head};

/// A grouping column: its table, its name, its values, whether the greatest comes first.
pub(super) type Column = (String, String, Arc<ColData>, bool);

/// Values of a column up to which all are put in order, once for every question.
const FEW: usize = limit(1 << 17, 8);

/// Values of a column for each one of the rows read, from which these alone are put in order.
const TIMES: usize = limit(8, 1);

/// The ranks of the values of a column in a visual's order; those that sort as equal share one.
#[derive(Clone)]
pub(super) enum Ranks {
    All(Ranked),
    /// Of these codes alone (in their order), among themselves; whether two of them, blanks but for, share a rank.
    Some {
        codes: Vec<u32>,
        ranks: Vec<u32>,
        tie: bool,
    },
}

#[cfg(test)]
thread_local! {
    /// The values that were put in order on this thread, some of a column's or all.
    pub(in crate::preview) static ORDERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The columns whose values were all read for the first ones on this thread.
    pub(in crate::preview) static LOOKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Ranks {
    /// Every value of `column`; `None`: they are too many for a rank.
    pub(super) fn all(ctx: &mut Ctx<'_>, column: &Column) -> Option<Ranks> {
        let (mut ranked, _) = rank_classes(ctx, std::slice::from_ref(column))?;
        ranked.pop().map(Ranks::All)
    }

    /// The values `codes` of `column`, or all of them where that costs little more; `None`: as [`Ranks::all`].
    pub(super) fn among(ctx: &mut Ctx<'_>, column: &Column, mut codes: Vec<u32>) -> Option<Ranks> {
        if !dear(ctx, column) {
            return Ranks::all(ctx, column);
        }
        bicraft_scan::pool::sort(&mut codes);
        codes.dedup();
        if codes.len().saturating_mul(TIMES) >= column.2.values.len() {
            return Ranks::all(ctx, column);
        }
        some(ctx, column, codes).or_else(|| Ranks::all(ctx, column))
    }

    /// The `take` first values of `column`, a text, in its order, with those that tie with the last; `None`: all are to be put
    /// in order.
    pub(super) fn first(ctx: &mut Ctx<'_>, column: &Column, take: usize) -> Option<Ranks> {
        let (.., data, desc) = column;
        let card = data.values.len();
        if !dear(ctx, column) || take.saturating_mul(TIMES) >= card || !data.values.ready() {
            return None;
        }
        let lang = ctx.text_order();
        let kept = data.derived.get();
        let kept = if *desc {
            &kept.shown_heads.1
        } else {
            &kept.shown_heads.0
        };
        if let Some(head) = kept.get().filter(|h| h.lang == lang && h.asked >= take) {
            let mut codes: Vec<u32> = head.codes.iter().map(|(code, _)| *code).collect();
            codes.sort_unstable();
            return some(ctx, column, codes);
        }
        #[cfg(test)]
        LOOKED.with(|n| n.set(n.get().saturating_add(1)));
        let key = |code: usize| data.values.with(code, |v| cell_sort_key_in(lang, v, None));
        let order = |a: &SortKey, b: &SortKey| match desc {
            true => compare_keys(b, a),
            false => compare_keys(a, b),
        };
        let first = sort::first(card, take, key, order)?;
        let codes = first.into_iter().map(u32::try_from).collect::<Result<_, _>>();
        let codes: Vec<u32> = codes.ok()?;
        let head = Head {
            lang,
            asked: take,
            codes: codes.iter().map(|code| (*code, true)).collect(),
        };
        data.derived.set_shown_head(*desc, Arc::new(head));
        some(ctx, column, codes)
    }

    /// The rank of a code; `None`: it is not among those that have one.
    pub(super) fn of(&self, code: u32) -> Option<u32> {
        match self {
            Ranks::All((places, _)) => places.0.get(code as usize).copied(),
            Ranks::Some { codes, ranks, .. } => ranks.get(codes.binary_search(&code).ok()?).copied(),
        }
    }

    /// More than any rank.
    pub(super) fn span(&self) -> usize {
        match self {
            Ranks::All((places, _)) => places.0.len().max(1),
            Ranks::Some { codes, .. } => codes.len().max(1),
        }
    }

    /// The last rank.
    pub(super) fn last(&self) -> usize {
        let ranks = match self {
            Ranks::All((places, _)) => &places.0,
            Ranks::Some { ranks, .. } => ranks,
        };
        ranks.iter().max().map_or(0, |last| *last as usize)
    }

    /// Each code that has a rank, with it.
    pub(super) fn each(&self) -> Box<dyn Iterator<Item = (u32, u32)> + '_> {
        match self {
            Ranks::All((places, _)) => Box::new((0u32..).zip(places.0.iter().copied())),
            Ranks::Some { codes, ranks, .. } => Box::new(codes.iter().copied().zip(ranks.iter().copied())),
        }
    }

    /// Whether two of the values, blanks but for, share a rank.
    pub(super) fn tie(&self) -> bool {
        match self {
            Ranks::All((places, data)) => values_tie(&places.0, data),
            Ranks::Some { tie, .. } => *tie,
        }
    }
}

/// Whether putting every value of `column` in order costs much: they are many, it was not done yet, and they are in the order of
/// their own values.
pub(super) fn dear(ctx: &Ctx<'_>, (table, name, data, _): &Column) -> bool {
    let sorted_by_itself = || {
        let table = model_table(ctx.model, table);
        let column = table.and_then(|t| t.columns.iter().find(|c| c.name.same_name(name)));
        column.is_none_or(|c| c.sort_by_column.is_none())
    };
    let lang = ctx.text_order();
    data.values.len() > FEW
        && data.derived.get().ranks.get().is_none_or(|kept| kept.0 != lang)
        && sorted_by_itself()
}

/// The ranks of `codes`, in their order and each once, of a column in the order of its own values; `None`: they cannot be read.
fn some(ctx: &Ctx<'_>, (.., data, desc): &Column, codes: Vec<u32>) -> Option<Ranks> {
    let lang = ctx.text_order();
    let code = |i: usize| codes.get(i).map_or(0, |c| *c as usize);
    if !data.values.ready_for((0..codes.len()).map(code)) {
        return None;
    }
    #[cfg(test)]
    ORDERED.with(|n| n.set(n.get().saturating_add(codes.len())));
    let (places, _, shared) = place_codes(codes.len(), |i, spare| {
        data.values.with(code(i), |v| cell_sort_key_in(lang, v, spare))
    });
    let blanks = data.blank_codes();
    let (mut ranks, mut tie) = (places, false);
    if let Some(shared) = shared {
        let mut met = vec![false; codes.len()];
        for (code, rank) in codes.iter().zip(&shared) {
            if let Some(met) = met.get_mut(*rank as usize)
                && !blanks.contains(&(*code as usize))
            {
                tie |= std::mem::replace(met, true);
            }
        }
        ranks = shared;
    }
    if *desc {
        let last = ranks.iter().max().copied().unwrap_or(0);
        ranks.iter_mut().for_each(|r| *r = last.saturating_sub(*r));
    }
    Some(Ranks::Some { codes, ranks, tie })
}
