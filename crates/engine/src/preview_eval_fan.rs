//! Groupings by columns that a row of the facts leads to several values of: through a many-to-many
//! relationship, a bridge table, or a relationship filtered both ways (`docs/dev/column-store.md`,
//! "Relationships and big dimensions").
//! Role: group relationship row (fast-path)
//!
//! A grouped scan needs one code per row, and a sale of a zone that three sellers cover has three. The
//! reference filters the facts once for each member (a combination of the codes of such columns).
//! Here the facts are scanned once:
//!
//! - **What a key leads to.** Filters flow from the grouping column to the facts, and the last
//!   relationship on the way ends on one column of the facts, whose code alone says which members a
//!   row is seen under. [`Engine::led`] follows the way the filters go
//!   ([`Engine::mask_from`], [`Engine::propagate_codes`]) with, for each row of a table, the
//!   *list* of its members where they have a yes or a no. The filters on the tables of the way
//!   are met there, on the same rows as the members: a filter on the bridge leaves out the
//!   members it links by the rows it drops.
//! - **Classes.** Keys that lead to the same members are one class, and the facts are grouped by
//!   it ([`Fan::lut`]): an ordinary scan, by the other grouping columns too, kept with the others.
//! - **Members.** Each group of that scan counts for each member of its class, once: a cell is the
//!   aggregation of its groups' rows together ([`Engine::fold`]), so a distinct count unites their values
//!   and a sum adds each row once. A total is never made of these cells.
//!
//! Two such columns on one way are one member (a row must lead to both by the same rows of the tables
//! between), on two ways they are independent, as two filters are.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use bicraft_dax::ast::Expr;
use bicraft_scan as scan;

use super::super::Mix;
use super::linear::{column_of, terms_agg};
use super::numbered::{Numbered, Work, every, product};
use super::{
    Acc, Agg, ColData, ColId, Combos, Dir, Engine, Entry, EntryKey, FCtx, FKind, Fail, Lut, MAX_ENTRY_BYTES,
    NONE, PAIR_BYTES, PredSet, RelKey, Scope, TabId, V, VecPlan, blocks, by_code, dense_distinct_limit,
    entry_bytes, internal, rel_key, trace,
};
use crate::preview::bound;

/// Most members in all the lists of a way: 4 bytes each.
const MAX_LISTED: usize = MAX_ENTRY_BYTES / 4;

/// What the steps take, in rows that a scan for each member reads meanwhile (about 1 ns each), measured
/// on 2026-12-24 with 4 threads on bridges of 1 to 10 M rows and on the models of `engine-bench unseen`
/// ([`worth`]). One member of a class listed:
const LISTED_ROWS: usize = 32;
/// One group counted for a member, added at once to one of few cells ([`Engine::added`]), or first
/// sorted by cell ([`Engine::spread_over`]).
const ADDED_ROWS: usize = 16;
const COUNTED_ROWS: usize = 48;
/// One row of a scan of more groups than [`FEW_GROUPS`], its rows sorted by group.
const SORTED_ROWS: usize = 9;
const FEW_GROUPS: usize = 1 << 16;
/// One cell that finds its value in the scan of its member, less than the 2 us seen.
const CELL_EACH: usize = 1 << 10;
/// One scan, whatever its table.
const CELL_ROWS: usize = 1 << 14;

/// A sixteenth of the keys tells whether the others lead to sets of members met before.
const SAMPLED_KEYS: usize = 16;
/// Rows from which they are asked first.
const SAMPLED_ROWS: usize = crate::preview::limit(1 << 14, 20);

/// Most groups counted for members where each is kept: 8 bytes each.
const MAX_PAIRS: usize = crate::preview::limit(MAX_ENTRY_BYTES / 8, 1 << 15);

/// Tasks the groups of a scan are given to their members by, and fewest groups of one.
const SPREAD_TASKS: usize = 32;
const SPREAD_GROUPS: usize = 1 << 12;

/// Rows the filters leave for each value of the key of a grouping's columns from which they are added up by the key
/// first: with fewer, making the sums of every key and dealing them out costs more than dealing out the rows. And
/// the share of the table's rows, its first ones, that tells how many are left: counting them all costs a good part of
/// what is saved.
const ROWS_PER_KEY: usize = crate::preview::limit(8, 1);
const LEFT_SAMPLE: usize = 16;

/// Most cells each thread adds sums for, 32 bytes each: whatever the groups, and where there are as many
/// groups as cells ([`adds_at_once`]).
const ADDED_CELLS: usize = crate::preview::limit(1 << 14, 1 << 5);
const MAX_ADDED: usize = crate::preview::limit(1 << 19, 1 << 14);

/// Fewest possible groups of a scan for each of its rows, as a fraction (one in so many), whose rows are
/// added to the cells of their members without the groups ([`Engine::rows_added`]).
const ROWS_PER_GROUP: usize = 2;
/// Classes whose members stay in a processor's cache: with more, the rows are first put together by class.
const NEAR_CLASSES: usize = crate::preview::limit(1 << 12, 1 << 6);

/// Most classes, and most cells, whose sums of an expression are made at once ([`Engine::fanned_totals`]).
const MAX_TOTALS: usize = 1 << 20;

/// Most ways kept between queries.
const MAX_FANS: usize = 64;

/// Lists joined one after the other, each pair once; more are sorted together, so that the lists on the
/// way to a long one are not kept.
const FEW_LISTS: usize = 8;

/// What a [`Fan`] is kept under: the table, the columns, the filters and the relationships.
pub(super) type FanKey = (TabId, Vec<ColId>, Vec<u64>, RelKey);

/// What marks the scan of [`Engine::fanned_plan`] in the cache: its groups share rows, so no total or
/// coarser grouping can be read from it.
const SHARED_ROWS: i64 = i64::MIN;

/// Sorted lists of members without repeats, each list once; list 0 is empty.
#[derive(Debug)]
struct Lists {
    /// List `i` is `items[offsets[i]..offsets[i + 1]]`.
    offsets: Vec<usize>,
    items: Vec<u32>,
    /// The list of a hash (the next hash when two lists share one).
    ids: HashMap<u64, u32>,
    /// The union of two lists, once made: many keys lead to the same ones.
    pairs: HashMap<u64, u32, BuildHasherDefault<Mix>>,
}

impl Lists {
    fn new() -> Lists {
        let mut l = Lists {
            offsets: vec![0],
            items: Vec::new(),
            ids: HashMap::new(),
            pairs: HashMap::default(),
        };
        l.id(&[]);
        l
    }

    fn get(&self, i: u32) -> &[u32] {
        let i = i as usize;
        match (self.offsets.get(i), self.offsets.get(i.saturating_add(1))) {
            (Some(a), Some(b)) => self.items.get(*a..*b).unwrap_or(&[]),
            _ => &[],
        }
    }

    fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    /// The number of `list` (sorted, no repeats); `None`: the lists hold too much.
    fn id(&mut self, list: &[u32]) -> Option<u32> {
        match self.find(list) {
            Ok(i) => Some(i),
            Err(h) => {
                let i = self.push(list)?;
                self.ids.insert(h, i);
                Some(i)
            }
        }
    }

    /// The number of `list`, else the hash to know it by.
    fn find(&self, list: &[u32]) -> Result<u32, u64> {
        let mut h = DefaultHasher::new();
        list.hash(&mut h);
        let mut h = h.finish();
        loop {
            match self.ids.get(&h) {
                Some(i) if self.get(*i) == list => return Ok(*i),
                Some(_) => h = h.wrapping_add(1),
                None => return Err(h),
            }
        }
    }

    /// Makes every list known by its members, as those made of several others are; each keeps its number.
    fn known(&mut self) {
        if self.ids.is_empty() {
            for i in (0..self.len()).map_while(|i| u32::try_from(i).ok()) {
                if let Err(h) = self.find(self.get(i)) {
                    self.ids.insert(h, i);
                }
            }
        }
    }

    /// Adds `list`, whether there is one like it or not; `None`: the lists hold too much.
    fn push(&mut self, list: &[u32]) -> Option<u32> {
        if self.items.len().saturating_add(list.len()) > MAX_LISTED {
            return None;
        }
        let i = u32::try_from(self.len()).ok()?;
        self.items.extend_from_slice(list);
        self.offsets.push(self.items.len());
        Some(i)
    }

    /// The members of any of the lists `of`.
    fn union(&mut self, of: &[u32]) -> Option<u32> {
        let (first, others) = match of {
            [] => return Some(0),
            [first, others @ ..] => (*first, others),
        };
        if others.len() > FEW_LISTS {
            return self.together(of);
        }
        let mut all = first;
        for next in others {
            let pair = (u64::from(all) << 32) | u64::from(*next);
            all = match self.pairs.get(&pair) {
                Some(both) => *both,
                None => {
                    let both = self.together(&[all, *next])?;
                    self.pairs.insert(pair, both);
                    both
                }
            };
        }
        Some(all)
    }

    fn together(&mut self, of: &[u32]) -> Option<u32> {
        let mut all = Vec::new();
        self.gather(of, &mut all);
        self.id(&all)
    }

    /// The members of any of the lists `of`, in order, into `all`.
    fn gather(&self, of: &[u32], all: &mut Vec<u32>) {
        all.clear();
        of.iter().for_each(|i| all.extend_from_slice(self.get(*i)));
        // (lists of one member each, in order)
        if !all.is_sorted_by(|a, b| a < b) {
            all.sort_unstable();
            all.dedup();
        }
    }
}

/// The members the rows of a table lead to.
#[derive(Debug)]
struct Led {
    /// The grouping columns a member is a combination of the codes of.
    cols: Vec<ColId>,
    /// Those codes, member after member.
    codes: Vec<u32>,
    lists: Lists,
    rows: Rows,
}

/// The list of each row of a table; one more: the virtual blank row's.
#[derive(Debug)]
enum Rows {
    Each(Vec<u32>),
    /// The list of the code each row has in one column, 0 where `mask` drops the row: read by the scans
    /// without being written out.
    By {
        col: Arc<ColData>,
        lists: Vec<u32>,
        blank: u32,
        mask: Option<Vec<bool>>,
    },
}

impl Rows {
    /// The rows of a table of `n` by the lists of the codes of `col`.
    fn by(col: Arc<ColData>, lists: Vec<u32>, blank: u32, n: usize) -> Rows {
        let by = Rows::By {
            col,
            lists,
            blank,
            mask: None,
        };
        match &by {
            Rows::By { col, .. } if col.codes.len() != n => {
                let mut each = by.each();
                each.pop();
                each.resize(n, 0);
                each.push(blank);
                Rows::Each(each)
            }
            _ => by,
        }
    }

    fn each(self) -> Vec<u32> {
        match self {
            Rows::Each(rows) => rows,
            Rows::By {
                col,
                lists,
                blank,
                mask,
            } => written(&col, &lists, blank, mask.as_deref()),
        }
    }

    /// The rows `mask` drops lead to no member.
    fn masked(self, mask: Vec<bool>) -> Rows {
        match self {
            Rows::By {
                col,
                lists,
                blank,
                mask: None,
            } => {
                let kept = mask.get(col.codes.len()).copied().unwrap_or(false);
                Rows::By {
                    col,
                    lists,
                    blank: if kept { blank } else { 0 },
                    mask: Some(mask),
                }
            }
            rows => Rows::Each(dropped(rows.each(), &mask)),
        }
    }

    /// [`Rows::each`] of rows read again.
    fn written(&self) -> std::borrow::Cow<'_, [u32]> {
        match self {
            Rows::Each(rows) => rows.into(),
            Rows::By {
                col,
                lists,
                blank,
                mask,
            } => written(col, lists, *blank, mask.as_deref()).into(),
        }
    }

    fn blank(&self) -> u32 {
        match self {
            Rows::Each(rows) => rows.last().copied().unwrap_or(0),
            Rows::By { blank, .. } => *blank,
        }
    }

    fn bytes(&self) -> usize {
        match self {
            Rows::Each(rows) => rows.len().saturating_mul(4),
            Rows::By { lists, mask, .. } => lists
                .len()
                .saturating_mul(4)
                .saturating_add(mask.as_ref().map_or(0, Vec::len)),
        }
    }
}

/// The list of each row by its code of `col`, then `blank`, the virtual blank row's; 0 where `mask` drops it.
fn written(col: &ColData, lists: &[u32], blank: u32, mask: Option<&[bool]>) -> Vec<u32> {
    let mut rows = scan::mapped(col.codes.col(), |c| lists.get(c as usize).copied().unwrap_or(0));
    rows.push(blank);
    match mask {
        Some(mask) => dropped(rows, mask),
        None => rows,
    }
}

/// `rows` with list 0 where `mask` drops the row.
fn dropped(mut rows: Vec<u32>, mask: &[bool]) -> Vec<u32> {
    for (list, row) in rows.iter_mut().zip(0usize..) {
        if !mask.get(row).copied().unwrap_or(false) {
            *list = 0;
        }
    }
    rows
}

impl Led {
    fn members(&self) -> usize {
        self.codes.len() / self.cols.len().max(1)
    }

    fn member(&self, m: u32) -> &[u32] {
        let w = self.cols.len();
        let at = (m as usize).saturating_mul(w);
        self.codes.get(at..at.saturating_add(w)).unwrap_or(&[])
    }

    fn take_rows(&mut self) -> Rows {
        std::mem::replace(&mut self.rows, Rows::Each(Vec::new()))
    }

    /// The members of both `self` and `other`, for the same rows of a table: a row leads to every pair
    /// of one of each. `None`: too many.
    fn with(mut self, mut other: Led) -> Option<Led> {
        let mut out = Led {
            cols: self.cols.iter().chain(&other.cols).copied().collect(),
            codes: Vec::new(),
            lists: Lists::new(),
            rows: Rows::Each(Vec::new()),
        };
        let (own, others) = (self.take_rows().each(), other.take_rows().each());
        let mut rows = Vec::with_capacity(own.len());
        let mut lists: HashMap<(u32, u32), u32> = HashMap::new();
        let mut members: HashMap<(u32, u32), u32> = HashMap::new();
        for at in own.into_iter().zip(others) {
            let id = match lists.get(&at) {
                Some(id) => *id,
                None => {
                    let (a, b) = (self.lists.get(at.0), other.lists.get(at.1));
                    if a.len().saturating_mul(b.len()) > MAX_LISTED {
                        return None;
                    }
                    let mut list = Vec::with_capacity(a.len().saturating_mul(b.len()));
                    for pair in a.iter().flat_map(|x| b.iter().map(|y| (*x, *y))) {
                        let next = u32::try_from(members.len()).ok()?;
                        let m = *members.entry(pair).or_insert(next);
                        if m == next {
                            out.codes.extend_from_slice(self.member(pair.0));
                            out.codes.extend_from_slice(other.member(pair.1));
                        }
                        list.push(m);
                    }
                    list.sort_unstable();
                    let id = out.lists.id(&list)?;
                    lists.insert(at, id);
                    id
                }
            };
            rows.push(id);
        }
        out.rows = Rows::Each(rows);
        Some(out)
    }
}

/// How the rows of a table lead to the members of some grouping columns, by one of its columns.
#[derive(Debug)]
pub(in crate::preview::general) struct Fan {
    /// The table's column → the class of each of its codes, 0 without a member.
    lut: Arc<Lut>,
    /// Members of each class, and the codes of each member.
    led: Led,
    /// The members the table's virtual blank row is seen under.
    blank: Vec<u32>,
    /// Rows of the table and of those on the way.
    rows: usize,
}

/// The lists of members the rows of each key of a table have.
enum Met {
    /// The lists of each key as bits, 64 at most ([`Engine::lists_across`]).
    Across(Vec<u64>),
    Marked(scan::Distinct),
    Listed(scan::SparseDistinct),
}

impl Met {
    /// Those of key `code`, into `out`, in order; list 0, rows that lead to nobody, is left out.
    fn lists(&self, code: usize, out: &mut Vec<u32>) {
        out.clear();
        let words = match self {
            Met::Across(met) => met.get(code..=code),
            Met::Marked(d) => {
                let at = code.saturating_mul(d.words());
                d.bits.get(at..at.saturating_add(d.words()))
            }
            Met::Listed(l) => {
                out.extend_from_slice(l.group(code));
                None
            }
        };
        for (base, word) in (0u32..).step_by(64).zip(words.unwrap_or(&[])) {
            let mut left = *word;
            while left != 0 {
                out.push(base.saturating_add(left.trailing_zeros()));
                left &= left.wrapping_sub(1);
            }
        }
        if out.first() == Some(&0) {
            out.remove(0);
        }
    }

    /// Those of key `code` as one word, when they fit.
    fn word(&self, code: usize) -> Option<u64> {
        match self {
            // (a row that leads to nobody tells nothing)
            Met::Across(met) => met.get(code).map(|w| w & !1),
            Met::Marked(d) if d.words() == 1 => d.bits.get(code).copied(),
            _ => None,
        }
    }

    /// What the first `sample` keys tell of all of them.
    fn told(&self, sample: usize, lists: &Lists) -> Told {
        let mut distinct = std::collections::HashSet::new();
        let (mut listed, mut several, mut last) = (0usize, 0usize, None);
        let mut met = Vec::new();
        for code in 0..sample {
            let word = self.word(code);
            if word.is_some() && word == last {
                continue;
            }
            last = word;
            self.lists(code, &mut met);
            several = several.saturating_add(usize::from(met.len() > 1));
            let mut h = DefaultHasher::new();
            met.hash(&mut h);
            if distinct.insert(h.finish()) {
                listed = met
                    .iter()
                    .fold(listed, |sum, l| sum.saturating_add(lists.get(*l).len()));
            }
        }
        Told {
            listed: listed.saturating_mul(SAMPLED_KEYS),
            own: several > sample / 2 && distinct.len() > several / 2,
        }
    }
}

/// What some keys tell of the lists of all ([`Met::told`]).
struct Told {
    /// Members to list, each set of lists counted once.
    listed: usize,
    /// Whether most keys have a set of several lists of their own: looking for each among the others costs
    /// more than listing the few that come back again.
    own: bool,
}

impl Told {
    /// Whether listing the members costs more than the `most` that are worth it: a group or more for each
    /// class comes with them ([`worth`]).
    fn too_many(&self, most: usize) -> bool {
        self.listed / 2 > most / 3
    }
}

/// The length of the range of numbers a compressed column stands for, when it is longer than its rows
/// (keys far apart).
fn range(d: &ColData) -> Option<usize> {
    let packed = d.codes.col_packed()?;
    Some(packed.places()).filter(|n| *n > packed.rows())
}

/// Unpacks the codes of such a column: each scan of it would make a table of that length.
fn settle(d: &ColData) {
    if range(d).is_some() {
        d.codes.plain();
    }
}

/// Most members listed that cost no more than a scan for each of `members`, of `rows` rows each.
fn most_listed(members: usize, rows: usize) -> usize {
    members.saturating_mul(rows.saturating_add(CELL_ROWS)) / LISTED_ROWS
}

/// Whether the sums of `groups` groups are added to a table of all the `cells` cells as they are met
/// ([`Engine::added`]): a table for each thread costs no more than the groups.
fn adds_at_once(cells: usize, groups: usize) -> bool {
    cells <= ADDED_CELLS || cells <= MAX_ADDED && cells <= groups
}

/// What a scan for each member would read ([`worth`]).
struct Apart {
    /// Rows of the table, and the numbers its scans make tables of ([`Engine::ranges`]).
    rows: usize,
    /// Combinations of the other columns of the grouping.
    outer: usize,
}

/// Whether one scan by `keys` and the classes of `fans`, then each group counted for its members, costs
/// less than a scan for each member.
fn worth(keys: &[(ColId, Arc<Lut>)], fans: &[Fan], n: usize, apart: &Apart) -> bool {
    let (mut scans, mut rows, mut listed) = (1usize, apart.rows, 0usize);
    let mut groups = apart.outer;
    // members a group counts for
    let mut each = 1.0;
    for f in fans {
        let (classes, items) = (f.led.lists.len().max(1), f.led.lists.items.len());
        scans = scans.saturating_mul(f.led.members());
        rows = rows.saturating_add(f.rows.saturating_sub(n));
        listed = listed.saturating_add(items);
        each *= (items as f64 / classes as f64).max(1.0);
        groups = groups.saturating_mul(classes);
        // (what one column tells makes no more groups than it has values)
        if keys.iter().all(|(_, l)| l.col == f.lut.col) {
            groups = groups.min(f.lut.map.as_ref().map_or(1, |m| m.len()));
        }
    }
    groups = groups.min(n);
    // (a number past `usize` is its largest)
    let counted = (groups as f64 * each) as usize;
    let grid = scans.saturating_mul(apart.outer);
    let weight = match adds_at_once(grid, groups) {
        true => ADDED_ROWS,
        false => COUNTED_ROWS,
    };
    let scan = match groups <= bound(FEW_GROUPS, 2) {
        true => n,
        false => n.saturating_mul(SORTED_ROWS),
    };
    let own = listed
        .saturating_mul(LISTED_ROWS)
        .saturating_add(counted.saturating_mul(weight))
        .saturating_add(scan);
    let each_apart = scans
        .saturating_mul(rows.saturating_add(CELL_ROWS))
        .saturating_add(counted.min(grid).saturating_mul(CELL_EACH));
    own <= each_apart
}

impl Fan {
    /// The column of the table that tells the class of a row.
    pub(in crate::preview::general) fn reads(&self) -> ColId {
        self.lut.reads()
    }

    /// The class of each code of that column; `None`: the same number.
    pub(in crate::preview::general) fn classes_of_codes(&self) -> Option<&[u32]> {
        self.lut.map_codes()
    }

    /// How many classes there are, 0 being that of the rows without a member.
    pub(in crate::preview::general) fn classes(&self) -> usize {
        self.led.lists.len()
    }

    /// The members of a class.
    pub(in crate::preview::general) fn list(&self, class: usize) -> &[u32] {
        self.led.lists.get(u32::try_from(class).unwrap_or(NONE))
    }

    /// Members in all the classes together.
    pub(in crate::preview::general) fn listed(&self) -> usize {
        self.led.lists.items.len()
    }

    /// The columns a member is a combination of the codes of.
    pub(in crate::preview::general) fn cols(&self) -> &[ColId] {
        &self.led.cols
    }

    pub(in crate::preview::general) fn members(&self) -> usize {
        self.led.members()
    }

    /// The codes of a member, in the order of [`Fan::cols`].
    pub(in crate::preview::general) fn member(&self, m: u32) -> &[u32] {
        self.led.member(m)
    }

    pub(in crate::preview::general) fn blank(&self) -> &[u32] {
        &self.blank
    }

    fn bytes(&self) -> usize {
        let l = &self.led;
        let lut = self.lut.map.as_ref().map_or(0, |m| m.len());
        let codes = lut
            .saturating_add(l.codes.len())
            .saturating_add(l.lists.items.len())
            .saturating_add(self.blank.len());
        codes
            .saturating_mul(4)
            .saturating_add(l.lists.len().saturating_mul(24))
    }
}

/// A grouping column whose filters reach the table by one way: the relationships from the table
/// asked for to the column's.
type Way = (ColId, Vec<usize>);

/// The cells of a grouping where rows count for several members, as groups of the scan by classes.
pub(super) struct Spread {
    /// The codes of each grouping column, in the order of the grouping.
    cards: Vec<usize>,
    by: Option<Arc<Numbered>>,
    /// The groups of cell `i` are `groups[offsets[i]..offsets[i + 1]]`.
    offsets: Vec<usize>,
    groups: Vec<u32>,
}

impl Spread {
    /// The groups of each cell.
    fn cells(&self) -> impl Iterator<Item = &[u32]> + '_ {
        self.offsets.windows(2).map(|at| match at {
            [a, b] => self.groups.get(*a..*b).unwrap_or(&[]),
            _ => &[],
        })
    }

    fn bytes(&self) -> usize {
        let own = self.offsets.len().saturating_add(self.groups.len() / 2);
        let by = self.by.as_ref().map_or(0, |by| by.bytes());
        own.saturating_mul(8).saturating_add(by)
    }
}

/// The columns of a grouping as a table reads them ([`Engine::read_through`]).
pub(in crate::preview::general) struct Through {
    /// Those with one code per row, and their positions in the grouping.
    pub(in crate::preview::general) keys: Vec<(ColId, Arc<Lut>)>,
    pub(in crate::preview::general) pos: Vec<usize>,
    /// Those a row leads to several codes of, with their positions.
    pub(in crate::preview::general) fanned: Vec<(usize, ColId)>,
    /// The filters that reach the table.
    pub(in crate::preview::general) base: FCtx,
}

/// A grouping some columns of which lead a row to several codes, for a scan that adds up what no code tells ([`Engine::by_classes`]).
pub(in crate::preview::general) struct ByClasses {
    /// The columns of that scan: one code per row each.
    pub(in crate::preview::general) scanned: Vec<(ColId, Arc<Lut>)>,
    /// The columns of a cell, by their places in the grouping, and how many codes each has.
    pub(in crate::preview::general) cards: Vec<(usize, usize)>,
    fans: Arc<Vec<Fan>>,
    all: Vec<(usize, ColId)>,
    pos: Vec<usize>,
}

/// The combinations [`Engine::fanned_combos`] lists.
pub(in crate::preview::general) struct Listed {
    pub(in crate::preview::general) codes: Combos,
    /// The group of each in the scans numbered by `by`.
    pub(in crate::preview::general) groups: Vec<u32>,
    pub(in crate::preview::general) by: Option<Arc<Numbered>>,
}

/// Groups each counted for a member, with the place of its cell, or the codes of the cell column after
/// column.
struct Pairs {
    groups: Vec<u32>,
    cells: Vec<u32>,
    codes: Vec<Vec<u32>>,
}

/// The place of a cell among every combination of `cards` codes, the last varying fastest.
fn place(cell: &[u32], cards: &[usize]) -> usize {
    cell.iter().zip(cards).fold(0usize, |at, (code, card)| {
        at.saturating_mul((*card).max(1)).saturating_add(*code as usize)
    })
}

/// The groups of a scan by classes, given to the cells of the members of their classes.
struct Cells<'a> {
    fine: &'a Entry,
    fans: &'a [Fan],
    groups: usize,
    /// Columns of a cell.
    width: usize,
    /// Where each column of the scan that is no class, and of the members of each way, is in a cell.
    own: Vec<usize>,
    led: Vec<Vec<usize>>,
    /// Groups given so far, once for each member, and the most of them.
    made: AtomicUsize,
    most: usize,
}

impl<'a> Cells<'a> {
    /// The cells of a grouping by the columns `at.0` (with their positions) of `cards` codes; `at.1`: the
    /// positions of the scan's columns before the classes of `fans`.
    fn of(fine: &'a Entry, fans: &'a [Fan], at: (&[(usize, ColId)], &[usize]), cards: &[usize]) -> Cells<'a> {
        let place = |is: &dyn Fn(&(usize, ColId)) -> bool| at.0.iter().position(is).unwrap_or(usize::MAX);
        let of_column = |c: &ColId| place(&|(_, x)| x == c);
        Cells {
            fine,
            fans,
            groups: match &fine.by {
                Some(by) => by.groups(),
                None => product(&fine.cards).unwrap_or(0),
            },
            width: cards.len(),
            own: at.1.iter().map(|p| place(&|(x, _)| x == p)).collect(),
            led: fans
                .iter()
                .map(|f| f.led.cols.iter().map(of_column).collect())
                .collect(),
            made: AtomicUsize::new(0),
            most: MAX_PAIRS,
        }
    }

    /// Groups of a task: the same whatever the threads, so that sums of doubles are too.
    fn step(&self) -> usize {
        self.groups.div_ceil(SPREAD_TASKS).max(SPREAD_GROUPS)
    }

    fn tasks(&self) -> usize {
        self.groups.div_ceil(self.step())
    }

    /// Whether the groups given to the members of their classes are more than `most`: counted, where there may be as many, before
    /// any is given.
    fn too_many(&self) -> bool {
        let longest = |f: &Fan| (0..f.led.lists.len()).filter_map(|i| u32::try_from(i).ok());
        let longest = |f: &Fan| longest(f).map(|i| f.led.lists.get(i).len()).max().unwrap_or(0);
        let bound = self
            .fans
            .iter()
            .map(longest)
            .fold(self.groups, usize::saturating_mul);
        if bound <= self.most {
            return false;
        }
        let made = AtomicUsize::new(0);
        let task = |task: usize| {
            if made.load(Ordering::Relaxed) > self.most {
                return;
            }
            let mut read = vec![0u32; self.own.len().saturating_add(self.fans.len())];
            let (mut w, mut own) = (Work::default(), 0usize);
            let from = task.saturating_mul(self.step());
            for g in from..from.saturating_add(self.step()).min(self.groups) {
                if self.fine.by.is_none() && !holds_row(&self.fine.acc, g) {
                    continue;
                }
                self.fine.codes(g, &mut w, &mut read);
                let classes = self.fans.iter().zip(read.iter().skip(self.own.len()));
                let members = classes.map(|(f, c)| f.led.lists.get(*c).len());
                own = own.saturating_add(members.fold(1, usize::saturating_mul));
            }
            made.fetch_add(own, Ordering::Relaxed);
        };
        if scan::pool::map(self.tasks(), task).is_none() {
            return false;
        }
        made.into_inner() > self.most
    }

    /// `f` of each group of `task` that holds rows and of the codes of each cell it counts in; `None`
    /// when `f` gives it, or past `most`.
    fn each(&self, task: usize, mut f: impl FnMut(usize, &[u32]) -> Option<()>) -> Option<()> {
        let mut read = vec![0u32; self.own.len().saturating_add(self.fans.len())];
        let mut cell = vec![0u32; self.width];
        let mut w = Work::default();
        let mut turn = vec![0usize; self.fans.len()];
        let mut given = 0usize;
        let mut lists: Vec<&[u32]> = Vec::with_capacity(self.fans.len());
        let from = task.saturating_mul(self.step());
        for g in from..from.saturating_add(self.step()).min(self.groups) {
            if self.fine.by.is_none() && !holds_row(&self.fine.acc, g) {
                continue;
            }
            self.fine.codes(g, &mut w, &mut read);
            for (p, code) in self.own.iter().zip(&read) {
                if let Some(slot) = cell.get_mut(*p) {
                    *slot = *code;
                }
            }
            lists.clear();
            let classes = read.iter().skip(self.own.len());
            lists.extend(self.fans.iter().zip(classes).map(|(f, c)| f.led.lists.get(*c)));
            let members = lists.iter().fold(1usize, |a, l| a.saturating_mul(l.len()));
            // (told to the other tasks now and then: they all write there)
            given = given.saturating_add(members);
            if given >= SPREAD_GROUPS {
                self.give(&mut given)?;
            }
            turn.fill(0);
            for _ in 0..members {
                for (((f, l), at), i) in self.fans.iter().zip(&lists).zip(&self.led).zip(&turn) {
                    let member = l.get(*i).map_or(&[][..], |m| f.led.member(*m));
                    for (p, code) in at.iter().zip(member) {
                        if let Some(slot) = cell.get_mut(*p) {
                            *slot = *code;
                        }
                    }
                }
                f(g, &cell)?;
                // the next member of each way, the last one's first
                for (i, l) in turn.iter_mut().zip(&lists).rev() {
                    *i = i.saturating_add(1);
                    if *i < l.len() {
                        break;
                    }
                    *i = 0;
                }
            }
        }
        self.give(&mut given)
    }

    /// Adds `given` groups to those given by every task, and counts from 0 again; `None`: past
    /// `most`.
    fn give(&self, given: &mut usize) -> Option<()> {
        let more = std::mem::take(given);
        let all = self.made.fetch_add(more, Ordering::Relaxed).saturating_add(more);
        (all <= self.most).then_some(())
    }
}

/// The exact sums and the counts of the cells that rows are added to one by one, a class of members at a
/// time ([`Engine::rows_added`]).
struct ToMembers<'a> {
    /// The place in the grouping of the combinations of the other columns, the group of a row being its class
    /// and then its combination.
    own: &'a [usize],
    /// The members of each class, by their places in the grouping.
    offsets: &'a [usize],
    members: &'a [u32],
    /// What each code adds; `None`: the rows are counted.
    per_code: Option<&'a [Option<i64>]>,
    cells: Vec<(i128, u64)>,
}

impl ToMembers<'_> {
    /// Adds a sum and the rows it is of to the cells of the members of `class`, under the combination `own` of the
    /// other columns.
    fn add_total(&mut self, class: usize, own: usize, (x, n): (i128, u64)) {
        let (Some(own), Some(from), Some(to)) = (
            self.own.get(own),
            self.offsets.get(class),
            self.offsets.get(class.wrapping_add(1)),
        ) else {
            return;
        };
        for m in self.members.get(*from..*to).unwrap_or(&[]) {
            if let Some((sum, rows)) = self.cells.get_mut(own.wrapping_add(*m as usize)) {
                *sum = sum.saturating_add(x);
                *rows = rows.wrapping_add(n);
            }
        }
    }
}

impl scan::Sink for ToMembers<'_> {
    #[inline]
    fn add(&mut self, group: usize, value: u32, _row: usize) {
        let x = match self.per_code {
            None => 0,
            Some(v) => match v.get(value as usize) {
                Some(Some(x)) => *x,
                _ => return,
            },
        };
        let (class, own) = (group / self.own.len().max(1), group % self.own.len().max(1));
        let (Some(own), Some(from), Some(to)) = (
            self.own.get(own),
            self.offsets.get(class),
            self.offsets.get(class.wrapping_add(1)),
        ) else {
            return;
        };
        for m in self.members.get(*from..*to).unwrap_or(&[]) {
            if let Some((sum, rows)) = self.cells.get_mut(own.wrapping_add(*m as usize)) {
                *sum = sum.saturating_add(i128::from(x));
                *rows = rows.wrapping_add(1);
            }
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        scan::pool::parts(&mut self.cells, others.len(), |from, cells| {
            for other in others {
                let more = other.cells.get(from..).unwrap_or(&[]);
                for ((sum, rows), (x, n)) in cells.iter_mut().zip(more) {
                    *sum = sum.saturating_add(*x);
                    *rows = rows.wrapping_add(*n);
                }
            }
        })
    }
}

/// The place of each combination of the codes of some columns of a grouping, the last varying fastest:
/// `strides` holds the codes of each and what one more code of it adds.
fn places(strides: &[(usize, usize)]) -> Vec<usize> {
    let mut out = vec![0usize];
    for (card, stride) in strides {
        let next = out
            .iter()
            .flat_map(|at| (0..*card).map(move |c| at.saturating_add(c.saturating_mul(*stride))));
        out = next.collect();
    }
    out
}

fn ways_bytes(way: &Option<Arc<Vec<Fan>>>) -> usize {
    way.iter().flat_map(|f| f.iter()).map(Fan::bytes).sum()
}

/// The kept [`Fan`]s and [`Spread`]s (`None`: a way that is not followed), and their bytes.
#[derive(Default)]
pub(super) struct Fans {
    fans: HashMap<FanKey, Option<Arc<Vec<Fan>>>>,
    /// By the numbers of the groups they are made of (kept alive) and the grouping's fingerprint.
    spreads: HashMap<(usize, u64), (Arc<Numbered>, Arc<Spread>)>,
    pub(super) bytes: usize,
    /// The aggregations whose cells, of so many filters, are not read from one scan
    /// ([`Engine::fanned_cell`]), in this evaluation.
    pub(super) apart: Vec<(Agg, ColId, usize)>,
}

impl Fans {
    /// The ways kept, for the evaluations beside this one.
    pub(super) fn sharing(&self) -> Fans {
        Fans {
            bytes: self.fans.values().map(ways_bytes).sum(),
            fans: self.fans.clone(),
            ..Fans::default()
        }
    }

    pub(super) fn len(&self) -> usize {
        self.fans.len()
    }

    /// Takes from `other` the ways it lacks, those that fit under `cap` bytes in all.
    pub(super) fn take_from(&mut self, other: Fans, cap: usize) {
        for (key, way) in other.fans {
            let bytes = self.bytes.saturating_add(ways_bytes(&way));
            if self.fans.len() < MAX_FANS && bytes <= cap && !self.fans.contains_key(&key) {
                self.bytes = bytes;
                self.fans.insert(key, way);
            }
        }
    }

    /// Makes room for `bytes` more, of `cap` in all.
    fn grow(&mut self, bytes: usize, cap: usize) {
        if self.fans.len() >= MAX_FANS || self.bytes.saturating_add(bytes) > cap {
            *self = Fans {
                apart: std::mem::take(&mut self.apart),
                ..Fans::default()
            };
        }
        self.bytes = self.bytes.saturating_add(bytes);
    }
}

/// Whether group `g` of a scan holds a row that its aggregation reads.
fn holds_row(acc: &Acc, g: usize) -> bool {
    let some = |v: &[u64]| v.get(g).is_some_and(|n| *n > 0);
    match acc {
        Acc::Rows(v) => some(v),
        Acc::Blanks(b) => some(&b.nonblank) || some(&b.blank),
        Acc::Distinct(s) => s.count(g).0 > 0,
        Acc::Sparse(s) => s.count(g).0 > 0,
        Acc::Ranks { seen, .. } => seen.get(g).copied().unwrap_or(false),
        Acc::Cur(s) | Acc::Int(s) | Acc::Real(_, s) => s.get(g).1 > 0,
        Acc::Moments(_, v) => v.get(g).is_some_and(|m| m.count() > 0),
        Acc::Hist(h, _) => h.group(g).iter().any(|n| *n > 0),
        Acc::Counts(k, _) => k.held(g) > 0,
        Acc::Numbers(x, _) => x.held(g) > 0,
        Acc::Value(_) | Acc::Values(_) => true,
    }
}

impl Engine<'_, '_> {
    /// How the rows of `t` in `fc` lead to the members of the columns `cols`, none of which has one
    /// code per row; `None`: not by one way each, or too many (`must`: whatever they cost).
    /// `fc` holds the filters that reach `t` alone, `fps` their fingerprints, sorted.
    fn fans(
        &mut self,
        t: TabId,
        fc: &FCtx,
        fps: &[u64],
        cols: &[ColId],
        must: bool,
    ) -> Result<Option<Arc<Vec<Fan>>>, Fail> {
        let key: FanKey = (t, cols.to_vec(), fps.to_vec(), rel_key(fc));
        if let Some(kept) = self.store_mut()?.fans.fans.get(&key)
            && (kept.is_some() || !must)
        {
            return Ok(kept.clone());
        }
        let made = self.make_fans(t, fc, fps, cols, must)?.map(Arc::new);
        let bytes = ways_bytes(&made);
        if self.keep_soft_result(&|| "the members a grouping's rows lead to".into(), bytes) {
            let store = self.store_mut()?;
            let cap = store.cap() / 4;
            store.fans.grow(bytes, cap);
            store.fans.fans.insert(key, made.clone());
        }
        Ok(made)
    }

    /// The members the rows of `t` in `fc` lead to in the columns `cols`, each of which leads a row to several
    /// ([`Engine::fans`]).
    pub(in crate::preview::general) fn led_members(
        &mut self,
        fc: &FCtx,
        t: TabId,
        cols: &[ColId],
        must: bool,
    ) -> Result<Option<Arc<Vec<Fan>>>, Fail> {
        let base = self.read_unmade(fc, t, &[])?.base;
        let (fps, _) = self.context_fps(&base)?;
        self.fans(t, &base, &fps, cols, must)
    }

    /// The scan of `agg(c)` by `groups`, some of which a row leads to several codes of, whatever listing their
    /// members costs. `None`: by more ways than one, or too many.
    pub(in crate::preview::general) fn fanned_agg(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<Option<VecPlan>, Fail> {
        let t = self.col_table(c)?;
        let through = self.read_through(fc, t, groups)?;
        if through.fanned.is_empty() {
            return Ok(None);
        }
        let Through {
            keys,
            pos,
            fanned,
            base,
        } = through;
        self.fanned_plan((agg, c), t, base, &keys, &pos, &fanned, true)
    }

    /// What a scan of the `n` rows of a table for each member would read, grouped by `keys`: columns read
    /// through one column of the table make the combinations its values hold (the months and the years of
    /// its dates).
    fn apart(&mut self, keys: &[(ColId, Arc<Lut>)], n: usize) -> Result<Apart, Fail> {
        let rows = n.saturating_add(self.ranges(keys.iter().map(|(_, l)| l.col))?);
        let mut outer = 1usize;
        for (i, (_, l)) in keys.iter().enumerate() {
            let same = |(_, k): &&(ColId, Arc<Lut>)| k.col == l.col;
            if keys.iter().take(i).any(|k| same(&k)) {
                continue;
            }
            let of: Vec<&Lut> = keys.iter().filter(same).map(|(_, k)| k.as_ref()).collect();
            let every = of.iter().fold(1usize, |a, k| a.saturating_mul(k.card.max(1)));
            let codes = self.col(l.col)?.values.len();
            outer = outer.saturating_mul(match of.len() {
                1 => every,
                _ if codes > bound(FEW_GROUPS, 2) => every.min(codes),
                _ => {
                    let of: Vec<_> = of.iter().map(|k| k.coded()).collect();
                    let held = (0..codes).map(|x| of.iter().map(|k| k.code(x)).collect::<Vec<_>>());
                    held.collect::<std::collections::HashSet<_>>().len()
                }
            });
        }
        Ok(Apart { rows, outer })
    }

    /// The numbers between the first and the last key of each of `cols` whose compressed form stands for
    /// more of them than it has rows: a scan by it makes a table of them all.
    fn ranges(&mut self, cols: impl Iterator<Item = ColId>) -> Result<usize, Fail> {
        let mut sum = 0usize;
        for c in cols {
            let d = self.col(c)?;
            sum = sum.saturating_add(range(&d).unwrap_or(0));
        }
        Ok(sum)
    }

    fn make_fans(
        &mut self,
        t: TabId,
        fc: &FCtx,
        fps: &[u64],
        cols: &[ColId],
        must: bool,
    ) -> Result<Option<Vec<Fan>>, Fail> {
        // the ways, by their first relationship
        let mut firsts: Vec<(usize, Vec<Way>)> = Vec::new();
        for c in cols {
            let mut paths = Vec::new();
            let (mut visited, mut seen) = (vec![false; self.tabs.len()], vec![false; self.tabs.len()]);
            let to = Some(self.col_table(*c)?);
            self.walk(
                fc,
                t,
                None,
                &mut visited,
                0,
                to,
                &mut Vec::new(),
                &mut paths,
                &mut seen,
            );
            let [path] = paths.as_slice() else {
                return Ok(None);
            };
            let Some(((first, _), rest)) = path.split_first() else {
                return Ok(None);
            };
            let way = (*c, rest.iter().map(|(r, _)| *r).collect());
            match firsts.iter_mut().find(|(r, _)| r == first) {
                Some((_, ways)) => ways.push(way),
                None => firsts.push((*first, vec![way])),
            }
        }
        let mut out = Vec::with_capacity(firsts.len());
        for (r, ways) in firsts {
            let mut visited = vec![false; self.tabs.len()];
            if let Some(v) = visited.get_mut(t) {
                *v = true;
            }
            let Some((other, other_is_from)) = self.beyond(r, t) else {
                return internal();
            };
            // the rows a cell of its own reads: the table's, and those of the tables on the way
            let end = self.rels.get(r).map(|rel| match rel.from_t == t {
                true => rel.from,
                false => rel.to,
            });
            let mut rows = self.rows(t)?.saturating_add(self.ranges(end.into_iter())?);
            let mut met = vec![t];
            for (_, way) in &ways {
                let mut x = t;
                for hop in std::iter::once(&r).chain(way) {
                    let Some((next, _)) = self.beyond(*hop, x) else {
                        return internal();
                    };
                    x = next;
                    if !met.contains(&x) {
                        met.push(x);
                        rows = rows.saturating_add(self.rows(x)?);
                    }
                }
            }
            if must {
                rows = usize::MAX;
            }
            let Some(led) = self.led(fc, (other, r), &mut visited, 1, &ways, rows)? else {
                return Ok(None);
            };
            let Some((col, classes, blank, mut led)) = self.led_codes(r, other_is_from, led, rows)? else {
                return Ok(None);
            };
            // the lists some code has, numbered in the order the codes meet them
            let mut own = Lists::new();
            let mut map = Vec::with_capacity(classes.len());
            let mut number = vec![NONE; led.lists.len()];
            if let Some(n) = number.first_mut() {
                *n = 0;
            }
            for c in classes {
                let Some(number) = number.get_mut(c as usize) else {
                    return internal();
                };
                if *number == NONE {
                    match own.push(led.lists.get(c)) {
                        Some(new) => *number = new,
                        None => return Ok(None),
                    }
                }
                map.push(*number);
            }
            let blank = led.lists.get(blank).to_vec();
            led.lists = own;
            led.take_rows();
            // (what the lists are made of; the store holds them for one state of the data)
            let mut h = DefaultHasher::new();
            (t, cols, r, fps, rel_key(fc)).hash(&mut h);
            settle(self.col(col)?.as_ref());
            let lut = Arc::new(Lut {
                col,
                map: Some(map.into()),
                card: led.lists.len(),
                ids: None,
                fp: h.finish() | 1,
                one_each: Default::default(),
            });
            out.push(Fan {
                lut,
                led,
                blank,
                rows,
            });
        }
        Ok(Some(out))
    }

    /// The table at the other end of relationship `r` from `t`, and whether it is its from side.
    fn beyond(&self, r: usize, t: TabId) -> Option<(TabId, bool)> {
        let rel = self.rels.get(r)?;
        match rel.from_t == t {
            true => Some((rel.to_t, false)),
            false => (rel.to_t == t).then_some((rel.from_t, true)),
        }
    }

    /// The members each row of `x` visible in `fc` leads to, for the columns at the end of `ways` from
    /// there, as [`Engine::mask_from`] finds the rows visible under one of them, where a cell reads `read`
    /// rows; `None`: too many.
    fn led(
        &mut self,
        fc: &FCtx,
        (x, via): (TabId, usize),
        visited: &mut [bool],
        depth: usize,
        ways: &[Way],
        read: usize,
    ) -> Result<Option<Led>, Fail> {
        let n = self.rows(x)?;
        let mask = self.mask_from(fc, x, Some(via), visited, depth)?;
        let was = visited.get_mut(x).map(|v| std::mem::replace(v, true));
        let mut all: Option<Led> = None;
        let mut firsts: Vec<(usize, Vec<Way>)> = Vec::new();
        for (c, way) in ways {
            let Some((first, rest)) = way.split_first() else {
                // (its own column: a row leads to its code, the blank row to the blank)
                let d = self.col(*c)?;
                settle(&d);
                let card = u32::try_from(d.values.len().max(1)).unwrap_or(NONE);
                self.tick(n)?;
                let rows = Rows::by(d, (1..=card).collect(), 1, n);
                let own = Led {
                    cols: vec![*c],
                    codes: (0..card).collect(),
                    lists: Lists {
                        offsets: std::iter::once(0).chain(0..=card as usize).collect(),
                        items: (0..card).collect(),
                        ids: HashMap::new(),
                        pairs: HashMap::default(),
                    },
                    rows,
                };
                let Some(both) = joined(all, own) else {
                    return Ok(None);
                };
                all = Some(both);
                continue;
            };
            let way = (*c, rest.to_vec());
            match firsts.iter_mut().find(|(r, _)| r == first) {
                Some((_, ways)) => ways.push(way),
                None => firsts.push((*first, vec![way])),
            }
        }
        for (r, ways) in firsts {
            let Some((other, other_is_from)) = self.beyond(r, x) else {
                return internal();
            };
            let Some(led) = self.led(fc, (other, r), visited, depth.saturating_add(1), &ways, read)? else {
                return Ok(None);
            };
            let Some((col, classes, blank, mut led)) = self.led_codes(r, other_is_from, led, read)? else {
                return Ok(None);
            };
            let d = self.col(col)?;
            settle(&d);
            self.tick(n)?;
            led.rows = Rows::by(d, classes, blank, n);
            let Some(both) = joined(all, led) else {
                return Ok(None);
            };
            all = Some(both);
        }
        if let (Some(v), Some(was)) = (visited.get_mut(x), was) {
            *v = was;
        }
        let Some(mut all) = all else {
            return internal();
        };
        if let Some(mask) = mask {
            all.rows = all.take_rows().masked(mask);
        }
        let held = all.lists.items.len().saturating_add(all.codes.len());
        let bytes = held.saturating_mul(4).saturating_add(all.rows.bytes());
        let held = self.room_for(&|| "the members of a many-to-many relationship".into(), bytes);
        Ok(held.map(|_| all))
    }

    /// [`Engine::propagate_codes`] with the members `led` of the rows at the other end of `r` in
    /// place of whether they are visible: the column at this end, the list of each of its codes, the
    /// virtual blank row's, and the lists. `None`: too many members.
    #[allow(clippy::type_complexity)]
    fn led_codes(
        &mut self,
        r: usize,
        other_is_from: bool,
        mut led: Led,
        read: usize,
    ) -> Result<Option<(ColId, Vec<u32>, u32, Led)>, Fail> {
        let Some(rel) = self.rels.get(r) else {
            return internal();
        };
        let (oc, tc, other_one, t_one, other) = match other_is_from {
            true => (rel.from, rel.to, rel.from_one, rel.to_one, rel.from_t),
            false => (rel.to, rel.from, rel.to_one, rel.from_one, rel.to_t),
        };
        let ocd = self.col(oc)?;
        let n = ocd.codes.len();
        self.tick(n)?;
        let mut o_blank = led.rows.blank();
        if o_blank != 0 && t_one && !other_one && !self.may_show_blank_row(other)? {
            o_blank = 0;
        }
        let rows = led.take_rows();
        // the list of each key: its rows' together
        let mut of = vec![0u32; ocd.values.len()];
        if ocd.one_each() {
            // (a value per row, numbered as the rows come)
            of.iter_mut()
                .skip(1)
                .zip(rows.each())
                .for_each(|(slot, list)| *slot = list);
        } else if !self.lists_of_keys(&ocd, &rows, &mut led, read, &mut of)? {
            return Ok(None);
        }
        let t2o = self.rel_map(r, !other_is_from)?;
        let own: Vec<u32> = t2o
            .iter()
            .map(|to| match *to {
                NONE if other_one => o_blank,
                NONE => 0,
                to => of.get(to as usize).copied().unwrap_or(0),
            })
            .collect();
        // (the rule of the blank rows is that of `propagate_codes`)
        let blank = if t_one && other_one {
            o_blank
        } else if t_one {
            let o2t = self.rel_map(r, other_is_from)?;
            let lost = of.iter().zip(o2t.iter()).filter(|(_, to)| **to == NONE);
            let mut lists: Vec<u32> = lost
                .map(|(l, _)| *l)
                .chain([o_blank])
                .filter(|l| *l != 0)
                .collect();
            lists.sort_unstable();
            lists.dedup();
            // (a list there is already may get a second number: only the lists' members are read)
            led.lists.union(&lists).unwrap_or(NONE)
        } else {
            own.first().copied().unwrap_or(0)
        };
        if blank == NONE {
            return Ok(None);
        }
        Ok(Some((tc, own, blank, led)))
    }

    /// `of`: the list of each value of the column `d` of a table, the members its rows lead to together,
    /// where a cell reads `read` rows. `false`: too many members, or the memory does not hold them.
    fn lists_of_keys(
        &mut self,
        d: &Arc<ColData>,
        rows: &Rows,
        led: &mut Led,
        read: usize,
        of: &mut [u32],
    ) -> Result<bool, Fail> {
        let (n, keys, card) = (d.codes.len(), of.len(), led.lists.len());
        // keys that each lead to a set of members of their own are told from the first ones: listing
        // them would cost more than a scan for each member
        let most = most_listed(led.members(), read);
        let sample = match n >= SAMPLED_ROWS {
            true => keys / SAMPLED_KEYS,
            false => 0,
        };
        let few = card <= 64;
        let mut told = None;
        let met = if few {
            // (one scan tells both)
            self.lists_across(d, rows, card)?
        } else {
            let rows = rows.written();
            let rows = rows.get(..n).unwrap_or(&[]);
            if sample > 0 {
                let mut some = PredSet::all(n);
                let first = (0..keys).map(|code| code < sample).collect();
                some.codes.push((Arc::clone(d), Arc::new(first)));
                let Some(met) = self.members_met(d, rows, card, &some)? else {
                    return Ok(false);
                };
                let first = told.insert(met.told(sample, &led.lists));
                if first.too_many(most) {
                    return Ok(false);
                }
            }
            self.members_met(d, rows, card, &PredSet::all(n))?
        };
        let Some(met) = met else {
            return Ok(false);
        };
        let told = told.unwrap_or_else(|| met.told(sample, &led.lists));
        if told.too_many(most) {
            return Ok(false);
        }
        scanned(!few);
        let held = led.lists.items.len();
        let mut lists: Vec<u32> = Vec::new();
        // (keys that lead to the same lists, told by a bitmap of one word)
        let mut known: HashMap<u64, u32, BuildHasherDefault<Mix>> = HashMap::default();
        let mut together: Vec<u32> = Vec::new();
        for (code, slot) in of.iter_mut().enumerate() {
            if led.lists.items.len().saturating_sub(held) > most {
                return Ok(false);
            }
            if told.own {
                met.lists(code, &mut lists);
                *slot = match lists.as_slice() {
                    [] => 0,
                    [one] => *one,
                    several => {
                        led.lists.gather(several, &mut together);
                        match led.lists.push(&together) {
                            Some(id) => id,
                            None => return Ok(false),
                        }
                    }
                };
                continue;
            }
            let word = met.word(code);
            if let Some(id) = word.and_then(|w| known.get(&w)) {
                *slot = *id;
                continue;
            }
            met.lists(code, &mut lists);
            if lists.len() > 1 {
                led.lists.known();
            }
            match led.lists.union(&lists) {
                Some(id) => *slot = id,
                None => return Ok(false),
            }
            if let Some(w) = word {
                known.insert(w, *slot);
            }
        }
        Ok(true)
    }

    /// Which of the `card` lists (64 at most) the rows of each value of the column `d` have: the values
    /// each list meets are marked, then read across. `None`: the memory does not hold them.
    fn lists_across(&mut self, d: &ColData, rows: &Rows, card: usize) -> Result<Option<Met>, Fail> {
        settle(d);
        let (n, keys) = (d.codes.len(), d.values.len());
        let (codes, lut, mask) = match rows {
            Rows::Each(rows) => (scan::Col::Plain(rows.get(..n).unwrap_or(&[])), None, None),
            Rows::By { col, lists, mask, .. } => (col.codes.col(), Some(lists.as_slice()), mask.as_ref()),
        };
        let sel = scan::Selection {
            rows: n,
            masks: mask.map(Vec::as_slice).into_iter().collect(),
            ..scan::Selection::default()
        };
        let Some(key) = scan::Key::new(vec![scan::KeyPart { codes, lut, card }]) else {
            return Ok(None);
        };
        let bytes = scan::distinct_bits_bytes(&sel, card, keys).saturating_add(keys.saturating_mul(8));
        let Some(_held) = self.room_for(&|| "the members of the keys of a relationship".into(), bytes) else {
            return Ok(None);
        };
        self.tick(n)?;
        let met = scan::distinct_bits(&sel, &key, d.codes.col(), keys);
        match met.and_then(|met| by_code(d, met).groups_of_codes()) {
            Some(met) => Ok(Some(Met::Across(met))),
            None => internal(),
        }
    }

    /// The lists `rows` of the rows `some` selects of a table, of `card` lists, that each value of its column
    /// `d` has. `None`: the memory does not hold them.
    fn members_met(
        &mut self,
        d: &ColData,
        rows: &[u32],
        card: usize,
        some: &PredSet,
    ) -> Result<Option<Met>, Fail> {
        settle(d);
        let keys = d.values.len();
        let key = scan::Key::new(vec![scan::KeyPart {
            codes: d.codes.col(),
            lut: None,
            card: keys,
        }]);
        let Some(key) = key else {
            return Ok(None);
        };
        let bits = keys.saturating_mul(card.div_ceil(64)).saturating_mul(8);
        let dense = bits <= dense_distinct_limit();
        let sel = some.selection();
        let bytes = match dense {
            true => scan::distinct_bits_bytes(&sel, keys, card),
            false => rows.len().saturating_mul(PAIR_BYTES),
        };
        let Some(_held) = self.room_for(&|| "the members of the keys of a relationship".into(), bytes) else {
            return Ok(None);
        };
        self.tick(rows.len())?;
        let rows = scan::Col::Plain(rows);
        let met = match dense {
            true => scan::distinct_bits(&sel, &key, rows, card).map(Met::Marked),
            false => scan::distinct_lists(&sel, &key, rows, card).map(Met::Listed),
        };
        match met {
            Some(met) => Ok(Some(met)),
            None => internal(),
        }
    }

    /// `agg(c)` in one cell, `fc` holding one code of a column that leads rows to several, read from the
    /// scan of every cell when others asked for other codes of it before ([`Engine::many_filters`]).
    /// `None`: a scan of its own.
    pub(super) fn fanned_cell(
        &mut self,
        (agg, c): (Agg, ColId),
        (t, n): (TabId, usize),
        fc: &FCtx,
    ) -> Result<Option<V>, Fail> {
        let one_way = |r: &super::super::Rel| r.to_one && r.dir != Dir::Both;
        if off() || fc.rels.is_empty() && self.rels.iter().all(|r| !r.active || one_way(r)) {
            return Ok(None);
        }
        // (what other cells were refused: each would find it again)
        let cell = (agg, c, fc.filters.len());
        if self.store_mut()?.fans.apart.contains(&cell) {
            return Ok(None);
        }
        let reach = self.reach(fc, t)?;
        let (mut groups, mut codes, mut several) = (Vec::new(), Vec::new(), Vec::new());
        let mut base = fc.child();
        base.filters.clear();
        for f in fc
            .filters
            .iter()
            .filter(|f| reach.get(f.table).copied().unwrap_or(true))
        {
            match (&f.kind, f.cols.as_slice()) {
                (FKind::Code(x), [g]) if !groups.contains(g) => {
                    if self.group_lut(fc, t, *g)?.is_none() {
                        several.push((f, *g));
                    }
                    groups.push(*g);
                    codes.push(*x);
                }
                // (made in each cell of what it is seen under)
                (FKind::Fact(..) | FKind::Link(_) | FKind::Cond(_), _) => return Ok(None),
                _ => base.filters.push(f.clone()),
            }
        }
        let mut others = false;
        for (f, g) in several {
            let card = self.col(g)?.values.len();
            others |= self.many_filters(f, Some(g), card, n)?;
        }
        if !others {
            return Ok(None);
        }
        let Some(plan) = self.vector_plan(agg, c, &base, &groups)? else {
            self.store_mut()?.fans.apart.push(cell);
            return Ok(None);
        };
        let g = plan.group_of(&codes);
        self.plan_value(&plan, g).map(Some)
    }

    /// Whether classes ([`Fan`]) are read through the same column as another of `keys`, and make more
    /// combinations with it than the column has values: the panels of a respondent and their town. A
    /// scan by both then has a group for each combination some value makes.
    pub(super) fn classes_share(&mut self, keys: &[(ColId, Arc<Lut>)]) -> Result<bool, Fail> {
        for (_, l) in keys.iter().filter(|(_, l)| l.fp != 0 && l.ids.is_none()) {
            let same = || keys.iter().filter(|(_, k)| k.col == l.col && k.ids.is_none());
            let made = same().fold(1usize, |a, (_, k)| a.saturating_mul(k.card.max(1)));
            if same().count() > 1 && made > self.col(l.col)?.values.len() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The scan that serves [`Engine::vector_plan`] when some of the grouping columns lead a row to
    /// several codes: `fanned`, by position in `groups`, beside the others in `keys`, at `pos`.
    /// `None`: the cells are evaluated one by one.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn fanned_plan(
        &mut self,
        (agg, c): (Agg, ColId),
        t: TabId,
        base: FCtx,
        keys: &[(ColId, Arc<Lut>)],
        pos: &[usize],
        fanned: &[(usize, ColId)],
        must: bool,
    ) -> Result<Option<VecPlan>, Fail> {
        if off() {
            return Ok(None);
        }
        let (fps, rels) = self.context_fps(&base)?;
        let mut all: Vec<(usize, ColId)> = pos.iter().copied().zip(keys.iter().map(|(g, _)| *g)).collect();
        all.extend(fanned);
        all.sort_unstable();
        let own_pos: Vec<usize> = all.iter().map(|(p, _)| *p).collect();
        let key = EntryKey {
            agg,
            col: c,
            groups: all.iter().map(|(_, g)| *g).collect(),
            base: fps.clone(),
            rels,
            wanted: vec![0; all.len()],
            terms: vec![(SHARED_ROWS, false, fanned.iter().map(|(_, g)| *g).collect())],
        };
        let d = self.col(c)?;
        if let Some(e) = self.store_mut()?.entries.get(&key) {
            return Ok(Some(VecPlan {
                agg,
                c,
                d,
                entry: Arc::clone(e),
                pos: own_pos,
            }));
        }
        let Some(fans) = self.fans(
            t,
            &base,
            &fps,
            &fanned.iter().map(|(_, g)| *g).collect::<Vec<_>>(),
            must,
        )?
        else {
            return Ok(None);
        };
        let n = self.rows(t)?;
        let apart = self.apart(keys, n)?;
        if !must && !worth(keys, &fans, n, &apart) {
            return Ok(None);
        }
        let scanned = with_classes(keys, &fans);
        let rels = base.rels.clone();
        let fc = FCtx {
            rels,
            applied: base.applied.clone(),
            ..FCtx::default()
        };
        let e = match self.rows_added((agg, c), (t, n), &base, &scanned, &fans, (&all, pos))? {
            Some(e) => e,
            None => {
                let Some(fine) = self.entry(agg, c, &d, t, n, &fc, base.filters, &scanned)? else {
                    return Ok(None);
                };
                let Some(e) = self.fanned_values((agg, c), &fine, &scanned, &fans, (&all, pos), n)? else {
                    return Ok(None);
                };
                e
            }
        };
        let e = Arc::new(e);
        let bytes = entry_bytes(&e);
        self.keep_result(bytes)?;
        self.store_mut()?.keep_entry(key, Arc::clone(&e), bytes);
        Ok(Some(VecPlan {
            agg,
            c,
            d,
            entry: e,
            pos: own_pos,
        }))
    }

    /// What a scan of `t` by the classes of the columns that lead a row to several codes takes, and what gives its groups to their
    /// members ([`Engine::dealt`]). `None`: the cells are few enough, or too many, to be evaluated otherwise.
    pub(in crate::preview::general) fn by_classes(
        &mut self,
        t: TabId,
        through: &Through,
    ) -> Result<Option<ByClasses>, Fail> {
        if off() {
            return Ok(None);
        }
        let (fps, _) = self.context_fps(&through.base)?;
        let cols: Vec<ColId> = through.fanned.iter().map(|(_, g)| *g).collect();
        let Some(fans) = self.fans(t, &through.base, &fps, &cols, false)? else {
            return Ok(None);
        };
        let n = self.rows(t)?;
        let apart = self.apart(&through.keys, n)?;
        let scanned = with_classes(&through.keys, &fans);
        let groups = product(&scanned.iter().map(|(_, l)| l.card).collect::<Vec<_>>());
        let own = through
            .pos
            .iter()
            .copied()
            .zip(through.keys.iter().map(|(g, _)| *g));
        let mut all: Vec<(usize, ColId)> = own.chain(through.fanned.iter().copied()).collect();
        all.sort_unstable();
        let mut cards = Vec::with_capacity(all.len());
        for (at, g) in &all {
            cards.push((*at, self.col(*g)?.values.len()));
        }
        let cells = product(&cards.iter().map(|(_, card)| *card).collect::<Vec<_>>());
        let few = cells
            .zip(groups)
            .is_some_and(|(cells, groups)| adds_at_once(cells, groups));
        if !few || !worth(&through.keys, &fans, n, &apart) {
            return Ok(None);
        }
        Ok(Some(ByClasses {
            scanned,
            cards,
            fans,
            all,
            pos: through.pos.clone(),
        }))
    }

    /// What the groups `made` of a scan by `by` add up to for each cell, whose place is that of its codes as digits, the first one highest.
    /// `None`: they hold too much.
    pub(in crate::preview::general) fn dealt(
        &mut self,
        by: &ByClasses,
        made: Vec<scan::Cell>,
    ) -> Result<Option<Vec<scan::Total>>, Fail> {
        let cards: Vec<usize> = by.cards.iter().map(|(_, card)| *card).collect();
        let scanned: Vec<usize> = by.scanned.iter().map(|(_, l)| l.card).collect();
        let (Some(count), Some(groups)) = (product(&cards), product(&scanned)) else {
            return Ok(None);
        };
        let bytes = size_of::<scan::Total>().saturating_mul(count.saturating_add(groups));
        let Some(_held) = self.room_for(&|| format!("the sums of {count} cells"), bytes) else {
            return Ok(None);
        };
        let (mut totals, mut rows) = (vec![scan::Total::None; groups], vec![0u64; groups]);
        for cell in made {
            let slot = totals.get_mut(cell.cell).zip(rows.get_mut(cell.cell));
            if let (Some((total, rows)), Some(sum)) = (slot, cell.totals.into_iter().next()) {
                (*total, *rows) = (sum, cell.rows);
            }
        }
        let fine = Entry {
            cards: scanned,
            by: None,
            acc: Acc::Rows(rows),
        };
        let cells = Cells {
            most: usize::MAX,
            ..Cells::of(&fine, &by.fans, (&by.all, &by.pos), &cards)
        };
        let mut out = vec![scan::Total::None; count];
        // (sums of doubles are exact until they are read: the order does not matter)
        for task in 0..cells.tasks() {
            let given = cells.each(task, |g, cell| {
                out.get_mut(place(cell, &cards))?.merge(totals.get(g)?);
                Some(())
            });
            if given.is_none() {
                return internal();
            }
            self.tick(cells.step())?;
        }
        hit();
        Ok(Some(out))
    }

    /// The exact sums or the counts of a grouping whose scan by classes would have about a group for each
    /// row (a set of members a key, by month): each row is added to the cells of its members as it is
    /// read. `None`: the groups cost less, or another aggregation.
    fn rows_added(
        &mut self,
        (agg, c): (Agg, ColId),
        (t, n): (TabId, usize),
        base: &FCtx,
        scanned: &[(ColId, Arc<Lut>)],
        fans: &[Fan],
        at: (&[(usize, ColId)], &[usize]),
    ) -> Result<Option<Entry>, Fail> {
        let [fan] = fans else {
            return Ok(None);
        };
        let mut cards = Vec::with_capacity(at.0.len());
        for (_, g) in at.0 {
            cards.push(self.col(*g)?.values.len());
        }
        let groups = product(&scanned.iter().map(|(_, l)| l.card).collect::<Vec<_>>());
        let Some(count) = product(&cards).filter(|k| *k <= MAX_ADDED && *k <= n) else {
            return Ok(None);
        };
        if n < SAMPLED_ROWS || groups.is_none_or(|g| g < n / ROWS_PER_GROUP) {
            return Ok(None);
        }
        let d = self.col(c)?;
        let sums = match agg {
            Agg::CountRows => None,
            Agg::Sum | Agg::Avg => {
                let exact = if d.kinds().0 {
                    self.cur_codes(&d)
                } else {
                    match self.int_codes(c, &d)? {
                        None if d.kinds().2 => Some(self.whole_codes(&d)?),
                        v => v,
                    }
                };
                if exact.is_none() {
                    return Ok(None);
                }
                exact
            }
            _ => return Ok(None),
        };
        // what one more code of each column of the grouping adds to the place of a cell
        let mut strides = vec![1usize; cards.len()];
        for i in (0..cards.len().saturating_sub(1)).rev() {
            let next = strides.get(i.saturating_add(1)).copied().unwrap_or(1);
            let card = cards.get(i.saturating_add(1)).copied().unwrap_or(1).max(1);
            if let Some(s) = strides.get_mut(i) {
                *s = next.saturating_mul(card);
            }
        }
        let stride = |is: &dyn Fn(&(usize, ColId)) -> bool| {
            at.0.iter().position(is).and_then(|i| strides.get(i)).copied()
        };
        let mut of_keys = Vec::with_capacity(at.1.len());
        for (p, (_, l)) in at.1.iter().zip(scanned) {
            let Some(s) = stride(&|(x, _)| x == p) else {
                return internal();
            };
            of_keys.push((l.card.max(1), s));
        }
        let mut of_members = Vec::with_capacity(fan.led.cols.len());
        for col in &fan.led.cols {
            let Some(s) = stride(&|(_, x)| x == col) else {
                return internal();
            };
            of_members.push(s);
        }
        let lists = &fan.led.lists;
        let threads = scan::threads_for(n, count.saturating_mul(32));
        let bytes = threads
            .saturating_mul(count)
            .saturating_mul(32)
            .saturating_add(lists.items.len().saturating_mul(4))
            .saturating_add(scan::scan_routed_bytes(n));
        let Some(_held) = self.room_for(&|| format!("the sums of {count} cells"), bytes) else {
            return Ok(None);
        };
        let own = places(&of_keys);
        // (each below `count`)
        let members: Vec<u32> = lists
            .items
            .iter()
            .map(|m| {
                let codes = fan.led.member(*m).iter().zip(&of_members);
                let place = codes.fold(0usize, |at, (code, s)| {
                    at.saturating_add((*code as usize).saturating_mul(*s))
                });
                u32::try_from(place).unwrap_or(u32::MAX)
            })
            .collect();
        let entry = |cells: Vec<(i128, u64)>| {
            let (sums, counts): (Vec<i128>, Vec<u64>) = cells.into_iter().unzip();
            let acc = match agg {
                Agg::CountRows => Acc::Rows(counts),
                _ if d.kinds().0 => Acc::Cur(scan::Sums::new(sums, counts)),
                _ => Acc::Int(scan::Sums::new(sums, counts)),
            };
            hit();
            Entry {
                cards: cards.clone(),
                by: None,
                acc,
            }
        };
        let to = ToMembers {
            own: &own,
            offsets: &lists.offsets,
            members: &members,
            per_code: None,
            cells: Vec::new(),
        };
        if let Some(cells) = self.added_by_key((agg, c), (t, n), base, scanned, (&to, count))? {
            return Ok(Some(entry(cells)));
        }
        let mut datas = Vec::with_capacity(scanned.len());
        for (_, l) in scanned {
            datas.push(self.col(l.col)?);
        }
        // the class first, so that the rows of near classes go together
        let mut parts: Vec<scan::KeyPart<'_>> =
            scanned.iter().zip(&datas).map(|((_, l), d)| l.part(d)).collect();
        parts.rotate_right(1);
        let Some(key) = scan::Key::new(parts) else {
            return Ok(None);
        };
        if self.tracing() {
            let groups: Vec<ColId> = scanned.iter().map(|(g, _)| *g).collect();
            self.trace_begin(trace::Kind::Aggregate(agg), t, &[c], &groups, &base.filters);
        }
        let made = self.pred(base, t).and_then(|p| {
            let p = p.unwrap_or_else(|| PredSet::all(n));
            self.tick_scan(n)?;
            self.trace_scanned(n);
            let make = || ToMembers {
                own: &own,
                offsets: &lists.offsets,
                members: &members,
                per_code: sums.as_ref().map(|v| v.as_slice()),
                cells: vec![(0i128, 0u64); count],
            };
            let values = sums.as_ref().map(|_| d.codes.col());
            let sel = p.selection();
            let all = match lists.len() > NEAR_CLASSES {
                true => {
                    let per = NEAR_CLASSES.saturating_mul(own.len());
                    scan::scan_routed(&sel, &key, values, per, threads, make)
                }
                false => scan::scan(&sel, &key, values, threads, make),
            };
            match all {
                Some(all) => Ok(all.cells),
                None => internal(),
            }
        });
        self.trace_end(made.is_ok(), made.is_ok().then_some(count));
        added_rows();
        Ok(Some(entry(made?)))
    }

    /// The cells of [`Engine::rows_added`] where every column is read through one key of the table that has far
    /// fewer values than the rows left (a respondent's town, age band and panels): these are added up by the key, as any
    /// grouping, then each key's sum and count to the cells of its members, which `to` tells, among `count`. `None`:
    /// another grouping, or a scan that gives neither.
    fn added_by_key(
        &mut self,
        (agg, c): (Agg, ColId),
        (t, n): (TabId, usize),
        base: &FCtx,
        scanned: &[(ColId, Arc<Lut>)],
        (to, count): (&ToMembers<'_>, usize),
    ) -> Result<Option<Vec<(i128, u64)>>, Fail> {
        let Some(((_, class), others)) = scanned.split_last() else {
            return Ok(None);
        };
        let key = class.col;
        let through = |l: &Lut| l.col == key && l.ids.is_none();
        let codes = self.col(key)?.values.len();
        if !scanned.iter().all(|(_, l)| through(l)) || codes > n / ROWS_PER_KEY {
            return Ok(None);
        }
        if let Some(p) = self.pred(base, t)? {
            let mut first = p.selection();
            first.rows = n.div_ceil(LEFT_SAMPLE);
            if codes > self.count_left(&first)?.saturating_mul(LEFT_SAMPLE) / ROWS_PER_KEY {
                return Ok(None);
            }
        }
        let Some(own) = self.group_lut(base, t, key)?.filter(|l| through(l)) else {
            return Ok(None);
        };
        let fc = FCtx {
            rels: base.rels.clone(),
            applied: base.applied.clone(),
            ..FCtx::default()
        };
        let d = self.col(c)?;
        let Some(by_key) = self.entry(agg, c, &d, t, n, &fc, base.filters.clone(), &[(key, own)])? else {
            return Ok(None);
        };
        let of = |g: usize| match &by_key.acc {
            Acc::Rows(v) => (0i128, v.get(g).copied().unwrap_or(0)),
            Acc::Int(v) | Acc::Cur(v) => v.get(g),
            _ => (0, 0),
        };
        if !matches!(by_key.acc, Acc::Rows(_) | Acc::Int(_) | Acc::Cur(_)) {
            return Ok(None);
        }
        self.tick(codes)?;
        let code_of = |l: &Lut, code: u32| l.map.as_ref().map_or(code, |m| m.at(code)) as usize;
        let tasks = scan::threads_for(codes, count.saturating_mul(16)).max(1);
        let share = codes.div_ceil(tasks).max(1);
        let made = scan::pool::map(tasks, |task| {
            let mut own = ToMembers {
                cells: vec![(0i128, 0u64); count],
                ..*to
            };
            let from = task.saturating_mul(share);
            for code in from..from.saturating_add(share).min(codes) {
                let Ok(code) = u32::try_from(code) else {
                    break;
                };
                let (sum, rows) = by_key.group(&[code]).map_or((0, 0), of);
                if rows > 0 {
                    let place = others.iter().fold(0usize, |at, (_, l)| {
                        at.saturating_mul(l.card.max(1)).saturating_add(code_of(l, code))
                    });
                    own.add_total(code_of(class, code), place, (sum, rows));
                }
            }
            own
        });
        // (one task, most often: its cells are the answer)
        let mut made = made.unwrap_or_default().into_iter();
        let Some(mut all) = made.next() else {
            return internal();
        };
        let others: Vec<ToMembers<'_>> = made.collect();
        if !others.is_empty() && scan::Sink::merge(&mut all, &others).is_none() {
            return internal();
        }
        #[cfg(test)]
        BY_KEY.with(|k| k.set(k.get().saturating_add(1)));
        Ok(Some(all.cells))
    }

    /// The value of each cell of the grouping `at.0` (its columns with their positions) from `fine`,
    /// the scan of `n` rows by `scanned`: the columns at `at.1`, then the classes of `fans`.
    fn fanned_values(
        &mut self,
        (agg, c): (Agg, ColId),
        fine: &Arc<Entry>,
        scanned: &[(ColId, Arc<Lut>)],
        fans: &[Fan],
        at: (&[(usize, ColId)], &[usize]),
        n: usize,
    ) -> Result<Option<Entry>, Fail> {
        let d = self.col(c)?;
        // (a deviation adds three numbers of each group, not the rows of its values)
        let squared = match agg.is_deviation() {
            true => self.moments_of(&fine.acc, (c, &d), n)?,
            false => None,
        };
        let squared = squared.map(|acc| {
            Arc::new(Entry {
                cards: fine.cards.clone(),
                by: fine.by.clone(),
                acc,
            })
        });
        let fine = squared.as_ref().unwrap_or(fine);
        let mut cards = Vec::with_capacity(at.0.len());
        for (_, g) in at.0 {
            cards.push(self.col(*g)?.values.len());
        }
        if let Some(acc) = self.added(fine, fans, at, &cards)? {
            hit();
            return Ok(Some(Entry { cards, by: None, acc }));
        }
        let Some(spread) = self.spread_over(fine, scanned, fans, at, cards, n)? else {
            return Ok(None);
        };
        let cells = spread.offsets.len().saturating_sub(1);
        self.tick(cells.saturating_add(spread.groups.len()))?;
        let bytes = cells.saturating_mul(size_of::<V>());
        let Some(_held) = self.room_for(&|| format!("the values of {cells} cells"), bytes) else {
            return Ok(None);
        };
        let entry = |acc: Acc| {
            hit();
            Ok(Some(Entry {
                cards: spread.cards.clone(),
                by: spread.by.clone(),
                acc,
            }))
        };
        // exact sums and counts stay what they are, read without making a value of each
        let sums = |v: &scan::Sums| {
            let each = spread.cells().map(|groups| {
                groups.iter().fold((0i128, 0u64), |(sum, n), g| {
                    let (x, k) = v.get(*g as usize);
                    (sum.saturating_add(x), n.saturating_add(k))
                })
            });
            let (sums, counts) = each.unzip();
            scan::Sums::new(sums, counts)
        };
        let counts = |v: &[u64]| -> Vec<u64> {
            let of = |g: &u32| v.get(*g as usize).copied().unwrap_or(0);
            let each = spread.cells().map(|groups| groups.iter().map(of).sum());
            each.collect()
        };
        match &fine.acc {
            Acc::Cur(v) => return entry(Acc::Cur(sums(v))),
            Acc::Int(v) => return entry(Acc::Int(sums(v))),
            Acc::Real(grid, v) => return entry(Acc::Real(*grid, sums(v))),
            Acc::Rows(v) => return entry(Acc::Rows(counts(v))),
            Acc::Moments(grid, v) => {
                let each = spread.cells().map(|groups| {
                    let mut all = scan::Moments::default();
                    let own = groups.iter().filter_map(|g| v.get(*g as usize));
                    own.for_each(|m| all.merge(m));
                    all
                });
                return entry(Acc::Moments(*grid, each.collect()));
            }
            _ => {}
        }
        let mut values = Vec::with_capacity(cells);
        let mut groups: Vec<usize> = Vec::new();
        for of in spread.cells() {
            groups.clear();
            groups.extend(of.iter().map(|g| *g as usize));
            // (an error is told by the cell that meets it)
            match self.fold(agg, c, &d, fine, &groups) {
                Ok(v) => values.push(v),
                Err(f) if blocks::stops(&f) => return Err(f),
                Err(_) => return Ok(None),
            }
        }
        entry(Acc::Values(values))
    }

    /// The exact sums or the counts `fine` of a grouping of few cells, each group's added to the cells of
    /// its members as they are met. `None`: another aggregation, or too many cells.
    fn added(
        &mut self,
        fine: &Entry,
        fans: &[Fan],
        at: (&[(usize, ColId)], &[usize]),
        cards: &[usize],
    ) -> Result<Option<Acc>, Fail> {
        // (a group given to a cell is added and not kept, however many there are)
        let cells = Cells {
            most: usize::MAX,
            ..Cells::of(fine, fans, at, cards)
        };
        let Some(count) = product(cards).filter(|c| adds_at_once(*c, cells.groups)) else {
            return Ok(None);
        };
        let of = |g: usize| match &fine.acc {
            Acc::Cur(v) | Acc::Int(v) | Acc::Real(_, v) => Some(v.get(g)),
            Acc::Rows(v) => Some((0, v.get(g).copied().unwrap_or(0))),
            _ => None,
        };
        if of(0).is_none() {
            return Ok(None);
        }
        self.tick(cells.groups)?;
        let threads = scan::configured_threads().clamp(1, cells.tasks().max(1));
        let bytes = threads.saturating_mul(count).saturating_mul(32);
        let Some(_held) = self.room_for(&|| format!("the sums of {count} cells"), bytes) else {
            return Ok(None);
        };
        // (exact sums: whatever thread adds a group, they are the same)
        let next = AtomicUsize::new(0);
        let parts = scan::pool::map(threads, |_| {
            let mut sums = vec![(0i128, 0u64); count];
            loop {
                let task = next.fetch_add(1, Ordering::Relaxed);
                if task >= cells.tasks() {
                    return Some(sums);
                }
                cells.each(task, |g, cell| {
                    let (x, n) = of(g)?;
                    let (sum, rows) = sums.get_mut(place(cell, cards))?;
                    *sum = sum.saturating_add(x);
                    *rows = rows.saturating_add(n);
                    Some(())
                })?;
            }
        });
        let Some(parts) = parts else {
            return internal();
        };
        self.tick(cells.made.load(Ordering::Relaxed))?;
        let (mut sums, mut counts) = (vec![0i128; count], vec![0u64; count]);
        for part in parts {
            let Some(part) = part else {
                return Ok(None);
            };
            for ((sum, rows), (x, n)) in sums.iter_mut().zip(&mut counts).zip(part) {
                *sum = sum.saturating_add(x);
                *rows = rows.saturating_add(n);
            }
        }
        Ok(match &fine.acc {
            Acc::Cur(_) => Some(Acc::Cur(scan::Sums::new(sums, counts))),
            Acc::Int(_) => Some(Acc::Int(scan::Sums::new(sums, counts))),
            Acc::Real(grid, _) => Some(Acc::Real(*grid, scan::Sums::new(sums, counts))),
            Acc::Rows(_) => Some(Acc::Rows(counts)),
            _ => None,
        })
    }

    /// How the rows of `t` give the codes of those of `groups` that reach it, and the filters of `fc` that do.
    pub(super) fn read_through(&mut self, fc: &FCtx, t: TabId, groups: &[ColId]) -> Result<Through, Fail> {
        let out = self.read_unmade(fc, t, groups)?;
        out.keys.iter().for_each(|(_, l)| l.make());
        Ok(out)
    }

    /// Whether the rows of `t` lead to the codes of each of `groups`, to one or to several.
    pub(in crate::preview::general) fn leads_to(
        &mut self,
        t: TabId,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<bool, Fail> {
        let through = self.read_unmade(fc, t, groups)?;
        Ok(through.keys.len().saturating_add(through.fanned.len()) == groups.len())
    }

    /// [`Engine::read_through`], its lookup tables as [`Engine::lut_unmade`] gives them: a scan that is kept is
    /// found without them.
    pub(in crate::preview::general) fn read_unmade(
        &mut self,
        fc: &FCtx,
        t: TabId,
        groups: &[ColId],
    ) -> Result<Through, Fail> {
        let reach = self.reach(fc, t)?;
        let filters = fc
            .filters
            .iter()
            .filter(|f| reach.get(f.table).copied().unwrap_or(true));
        let mut out = Through {
            base: FCtx {
                filters: filters.cloned().collect(),
                rels: fc.rels.clone(),
                applied: fc.applied.clone(),
                ..FCtx::default()
            },
            keys: Vec::new(),
            pos: Vec::new(),
            fanned: Vec::new(),
        };
        for (i, g) in groups.iter().enumerate() {
            if !reach.get(self.col_table(*g)?).copied().unwrap_or(true) {
                continue;
            }
            match self.lut_unmade(fc, t, *g)? {
                Some(l) => {
                    out.keys.push((*g, l));
                    out.pos.push(i);
                }
                None => out.fanned.push((i, *g)),
            }
        }
        Ok(out)
    }

    /// The combinations of `groups` that the rows of `t` visible in `fc` lead to, when a row leads to
    /// several: the codes of each, its group, and how the scans of `t` number the groups (`must`: whatever
    /// it costs). `None`: not this way.
    pub(in crate::preview::general) fn fanned_combos(
        &mut self,
        t: TabId,
        fc: &FCtx,
        groups: &[ColId],
        must: bool,
    ) -> Result<Option<Listed>, Fail> {
        let through = self.read_through(fc, t, groups)?;
        // (each column reaches the table)
        if through.fanned.is_empty() || through.fanned.len().saturating_add(through.keys.len()) < groups.len()
        {
            return Ok(None);
        }
        let Some(any) = self.counted_col(t) else {
            return Ok(None);
        };
        let Through {
            keys,
            pos,
            fanned,
            base,
        } = through;
        let plan = self.fanned_plan((Agg::CountRows, any), t, base, &keys, &pos, &fanned, must)?;
        let Some(plan) = plan else {
            return Ok(None);
        };
        let Acc::Rows(rows) = &plan.entry.acc else {
            return Ok(None);
        };
        self.tick(rows.len())?;
        let held = || rows.iter().zip(0u32..).filter(|(n, _)| **n > 0);
        let count = held().count();
        let mut out = Listed {
            codes: Combos::with_capacity(groups.len(), count),
            groups: Vec::with_capacity(count),
            by: plan.entry.by.clone(),
        };
        let mut codes = vec![0u32; groups.len()];
        let mut w = Work::default();
        for (_, g) in held() {
            plan.entry.codes(g as usize, &mut w, &mut codes);
            out.codes.push(&codes);
            out.groups.push(g);
        }
        Ok(Some(out))
    }

    /// `f(src, body)` for each of `combos`, `body` a sum of exact products over the rows of a table that
    /// lead to several codes of some of `groups` ([`Engine::terms_entry`]). `None`: not this way.
    pub(super) fn fanned_terms(
        &mut self,
        f: &str,
        (src, body): (&Expr, &Expr),
        (s, fc, groups): (&Scope, &FCtx, &[ColId]),
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Some(agg) = terms_agg(f).filter(|_| !off()) else {
            return Ok(None);
        };
        let table = match src {
            Expr::Call { args, .. } => super::super::arg(args, 0),
            x => Some(x),
        };
        let Some(Expr::Name { name, .. }) = table else {
            return Ok(None);
        };
        let Some(t) = self.table_id(name) else {
            return Ok(None);
        };
        let Through {
            keys, pos, fanned, ..
        } = self.read_through(fc, t, groups)?;
        if fanned.is_empty() {
            return Ok(None);
        }
        let plain: Vec<ColId> = keys.iter().map(|(g, _)| *g).collect();
        let Some(st) = self.iter_setup(src, body, s, fc, &plain)? else {
            return Ok(None);
        };
        let Some(terms) = self.linear_terms(body, t, s, fc, 0)? else {
            return Ok(None);
        };
        let Some(c) = column_of(&terms) else {
            return Ok(None);
        };
        let base = FCtx {
            filters: st.rows.base.clone(),
            rels: fc.rels.clone(),
            applied: fc.applied.clone(),
            ..FCtx::default()
        };
        let (fps, _) = self.context_fps(&base)?;
        let cols: Vec<ColId> = fanned.iter().map(|(_, g)| *g).collect();
        let Some(fans) = self.fans(t, &base, &fps, &cols, false)? else {
            return Ok(None);
        };
        let apart = self.apart(&keys, st.rows.n)?;
        if !worth(&keys, &fans, st.rows.n, &apart) {
            return Ok(None);
        }
        let scanned = with_classes(&keys, &fans);
        let Some(fine) = self.terms_entry(agg, &terms, &st.rows, fc, &scanned)? else {
            return Ok(None);
        };
        let mut all: Vec<(usize, ColId)> = pos.iter().copied().zip(plain).collect();
        all.extend(fanned);
        all.sort_unstable();
        let Some(e) = self.fanned_values((agg, c), &fine, &scanned, &fans, (&all, &pos), st.rows.n)? else {
            return Ok(None);
        };
        self.tick(combos.len())?;
        let d = self.col(c)?;
        let mut codes = vec![0u32; all.len()];
        let mut out = Vec::with_capacity(combos.len());
        for combo in combos.iter() {
            for (slot, (p, _)) in codes.iter_mut().zip(&all) {
                *slot = combo.get(*p).copied().unwrap_or(0);
            }
            out.push(match e.group(&codes) {
                // (an error is told by the cell that meets it)
                Some(g) => match self.value_of(agg, c, &d, &e, g) {
                    Ok(v) => v,
                    Err(_) => return Ok(None),
                },
                None => V::Blank,
            });
        }
        Ok(Some(out))
    }

    /// `f(src, body)` for each of `combos`, over the rows of a table that lead to several codes of some of
    /// `groups`: the values added up once by class (`preview_eval_vectors.rs`), then each class given to
    /// its members. `None`: not this way.
    pub(super) fn fanned_totals(
        &mut self,
        f: &str,
        (src, body): (&Expr, &Expr),
        (s, fc, groups): (&Scope, &FCtx, &[ColId]),
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Some(agg) = terms_agg(f).filter(|_| !off()) else {
            return Ok(None);
        };
        let table = match src {
            Expr::Call { args, .. } => super::super::arg(args, 0),
            x => Some(x),
        };
        let Some(Expr::Name { name, .. }) = table else {
            return Ok(None);
        };
        let Some(t) = self.table_id(name) else {
            return Ok(None);
        };
        let Through {
            keys,
            pos,
            fanned,
            base,
        } = self.read_through(fc, t, groups)?;
        if fanned.is_empty() {
            return Ok(None);
        }
        let inner = Scope { fc, rc: &[], ..*s };
        let Some(it) = self.block_iterator((src, body), (agg, None), &inner)? else {
            return Ok(None);
        };
        if it.contextual() {
            return Ok(None);
        }
        let n = self.rows(t)?;
        let (fps, _) = self.context_fps(&base)?;
        let cols: Vec<ColId> = fanned.iter().map(|(_, g)| *g).collect();
        let Some(fans) = self.fans(t, &base, &fps, &cols, false)? else {
            return Ok(None);
        };
        let apart = self.apart(&keys, n)?;
        if !worth(&keys, &fans, n, &apart) {
            return Ok(None);
        }
        let mut all: Vec<(usize, ColId)> = pos.iter().copied().zip(keys.iter().map(|(g, _)| *g)).collect();
        all.extend(fanned);
        all.sort_unstable();
        let mut cards = Vec::with_capacity(all.len());
        for (_, g) in &all {
            cards.push(self.col(*g)?.values.len().max(1));
        }
        let scanned = with_classes(&keys, &fans);
        let classes: Vec<usize> = scanned.iter().map(|(_, l)| l.card).collect();
        let few = |cards: &[usize]| product(cards).filter(|c| *c <= bound(MAX_TOTALS, 8));
        let (Some(count), Some(cells)) = (few(&classes), few(&cards)) else {
            return Ok(None);
        };
        let p = self.pred(&base, t)?;
        let made = self.totals_by_vectors(agg, &it, p.as_ref(), (&scanned, count))?;
        let Some(made) = made else {
            return Ok(None);
        };
        self.trace_scanned(n);
        let fine = Entry {
            cards: classes,
            by: None,
            acc: Acc::Rows((0..count).map(|c| made.cell(c).count).collect()),
        };
        let _held = self.charge_bytes(
            &move || format!("the sums of an expression for {cells} cells"),
            cells.saturating_mul(size_of::<blocks::vectors::Total>()),
        )?;
        let mut out = vec![blocks::vectors::Total::NEW; cells];
        let given = Cells::of(&fine, &fans, (&all, &pos), &cards);
        for task in 0..given.tasks() {
            self.tick(given.step())?;
            let done = given.each(task, |g, cell| {
                out.get_mut(place(cell, &cards))?.merge(&made.cell(g));
                Some(())
            });
            if done.is_none() {
                return Ok(None);
            }
        }
        self.tick(combos.len())?;
        let mut codes = vec![0u32; all.len()];
        let mut values = Vec::with_capacity(combos.len());
        for combo in combos.iter() {
            for (slot, (p, _)) in codes.iter_mut().zip(&all) {
                *slot = combo.get(*p).copied().unwrap_or(0);
            }
            let v = match out.get(place(&codes, &cards)) {
                Some(t) => made.value(t, agg),
                None => Some(V::Blank),
            };
            // (an error is told by the cell that meets it)
            match v {
                Some(v) => values.push(v),
                None => return Ok(None),
            }
        }
        hit();
        Ok(Some(values))
    }

    /// The cells of a grouping of `cards` codes, its columns with their positions `at.0`, as groups of
    /// `fine`, the scan of `n` rows by `scanned`: the columns at `at.1`, then the classes of `fans`.
    /// `None`: too many.
    fn spread_over(
        &mut self,
        fine: &Entry,
        scanned: &[(ColId, Arc<Lut>)],
        fans: &[Fan],
        at: (&[(usize, ColId)], &[usize]),
        cards: Vec<usize>,
        n: usize,
    ) -> Result<Option<Arc<Spread>>, Fail> {
        // (the numbers of the combinations the rows hold serve every aggregation over them)
        let kept = fine.by.as_ref().map(|by| {
            let mut h = DefaultHasher::new();
            let fps: Vec<u64> = scanned.iter().map(|(_, l)| l.fp).collect();
            (fps, at, &cards).hash(&mut h);
            (Arc::clone(by), (Arc::as_ptr(by) as usize, h.finish()))
        });
        if let Some((_, key)) = &kept
            && let Some((_, s)) = self.store_mut()?.fans.spreads.get(key)
        {
            return Ok(Some(Arc::clone(s)));
        }
        let cells = Cells::of(fine, fans, at, &cards);
        let groups = cells.groups;
        self.tick(groups)?;
        if cells.too_many() {
            return Ok(None);
        }
        // each group once for each member, and the cell of each: its codes, column after column
        let every_cell = every(product(&cards), size_of::<V>(), n);
        let part = |task: usize| -> Option<Pairs> {
            let mut out = Pairs {
                groups: Vec::new(),
                cells: Vec::new(),
                codes: vec![Vec::new(); if every_cell { 0 } else { cards.len() }],
            };
            cells.each(task, |g, cell| {
                out.groups.push(u32::try_from(g).ok()?);
                if every_cell {
                    out.cells.push(u32::try_from(place(cell, &cards)).ok()?);
                } else {
                    let columns = out.codes.iter_mut().zip(cell);
                    columns.for_each(|(v, code)| v.push(*code));
                }
                Some(())
            })?;
            Some(out)
        };
        let Some(parts) = scan::pool::map(cells.tasks(), part) else {
            return internal();
        };
        // (too many)
        let Some(parts) = parts.into_iter().collect::<Option<Vec<Pairs>>>() else {
            #[cfg(test)]
            GIVEN_UP.with(|n| n.set(n.get().saturating_add(1)));
            return Ok(None);
        };
        let pairs = parts.iter().map(|p| p.groups.len()).sum();
        self.tick(pairs)?;
        let bytes = scan::Combined::bytes_for(pairs, pairs).saturating_add(pairs.saturating_mul(16));
        let what = || format!("{groups} groups counted for {pairs} members");
        let Some(_held) = self.room_for(&what, bytes) else {
            return Ok(None);
        };
        let mut of: Vec<u32> = Vec::with_capacity(pairs);
        let mut cells: Vec<u32> = Vec::with_capacity(if every_cell { pairs } else { 0 });
        let mut codes: Vec<Vec<u32>> = vec![Vec::new(); if every_cell { 0 } else { cards.len() }];
        for p in parts {
            of.extend_from_slice(&p.groups);
            cells.extend_from_slice(&p.cells);
            codes
                .iter_mut()
                .zip(&p.codes)
                .for_each(|(v, more)| v.extend_from_slice(more));
        }
        let mut by = None;
        let mut count = product(&cards).unwrap_or(0);
        if !every_cell {
            let parts: Vec<scan::KeyPart<'_>> = codes
                .iter()
                .zip(&cards)
                .map(|(codes, card)| scan::KeyPart {
                    codes: scan::Col::Plain(codes),
                    lut: None,
                    card: *card,
                })
                .collect();
            if !scan::Combined::fits(&cards) {
                return Ok(None);
            }
            let Some(held) = scan::Combined::of(&scan::Selection::all(pairs), &parts) else {
                return internal();
            };
            cells = held.ids().to_vec();
            count = held.len();
            by = Some(Arc::new(Numbered::of_combinations(held.without_ids(), &cards)));
        }
        // the groups by cell
        let mut offsets = vec![0usize; count.saturating_add(1)];
        for c in &cells {
            if let Some(o) = offsets.get_mut((*c as usize).saturating_add(1)) {
                *o = o.saturating_add(1);
            }
        }
        let mut sum = 0usize;
        for o in &mut offsets {
            sum = sum.saturating_add(*o);
            *o = sum;
        }
        let mut next = offsets.clone();
        let mut by_cell = vec![0u32; pairs];
        for (g, c) in of.iter().zip(&cells) {
            if let Some(at) = next.get_mut(*c as usize) {
                if let Some(slot) = by_cell.get_mut(*at) {
                    *slot = *g;
                }
                *at = at.saturating_add(1);
            }
        }
        let s = Arc::new(Spread {
            cards,
            by,
            offsets,
            groups: by_cell,
        });
        let bytes = s.bytes();
        if let Some((by, key)) = kept
            && self.keep_soft_result(&|| "the cells of a grouping's members".into(), bytes)
        {
            let store = self.store_mut()?;
            let cap = store.cap() / 4;
            store.fans.grow(bytes, cap);
            store.fans.spreads.insert(key, (by, Arc::clone(&s)));
        }
        Ok(Some(s))
    }
}

/// The keys of the scan: the columns with a code per row, then the classes of each way.
fn with_classes(keys: &[(ColId, Arc<Lut>)], fans: &[Fan]) -> Vec<(ColId, Arc<Lut>)> {
    let classes = fans.iter().map(|f| {
        let c = f.led.cols.first().copied().unwrap_or_default();
        (c, Arc::clone(&f.lut))
    });
    keys.iter().cloned().chain(classes).collect()
}

/// [`Led::with`], of the first there is.
fn joined(all: Option<Led>, own: Led) -> Option<Led> {
    match all {
        Some(all) => all.with(own),
        None => Some(own),
    }
}

/// Whether a test turned this path off.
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

fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get().saturating_add(1)));
}

fn scanned(_many: bool) {
    #[cfg(test)]
    SCANNED.with(|s| {
        let [bits, lists] = s.get();
        s.set([bits + usize::from(!_many), lists + usize::from(_many)]);
    });
}

fn added_rows() {
    #[cfg(test)]
    ADDED.with(|a| a.set(a.get().saturating_add(1)));
}

#[cfg(test)]
thread_local! {
    static ADDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Groupings whose rows were added up by the key of their columns first ([`Engine::added_by_key`]).
    pub(in crate::preview::general) static BY_KEY: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Groupings whose pairs of a group and a member were made, then given up for being too many.
    pub(in crate::preview::general) static GIVEN_UP: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SCANNED: std::cell::Cell<[usize; 2]> = const { std::cell::Cell::new([0; 2]) };
}

/// The keys whose lists were found by a scan so far on this thread: as bits, and more than 64 lists.
#[cfg(test)]
pub(in crate::preview::general) fn scans() -> [usize; 2] {
    SCANNED.with(std::cell::Cell::get)
}

/// The groupings whose rows were added to the cells of their members so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn rows_added() -> usize {
    ADDED.with(std::cell::Cell::get)
}

/// Turns the path off on this thread, for the tests.
#[cfg(test)]
pub(in crate::preview::general) fn set_off(off: bool) {
    OFF.with(|o| o.set(off));
}

/// The groupings computed this way so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn hits() -> usize {
    HITS.with(std::cell::Cell::get)
}
