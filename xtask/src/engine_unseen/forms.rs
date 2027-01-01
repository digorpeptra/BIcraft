//! The forms of questions the public benches ask and the drawn ones ([`super::asks`]) lacked: a text
//! transformed before it groups, a page deep in a list, joins over every table, dozens of measures at once,
//! one identifier, groups kept by their count, and what TPC-H, TPC-DS and ClickBench have besides
//! (oracles/open-bench/FORMS.md). They are drawn apart, from words of their own, so that the older
//! questions stay what they were; so are the three questions a file is first asked ([`openings`]).
//!
//! The engine's comparison with the general evaluator (`preview_eval_unseen_tests.rs`) reads this file by its
//! path, as it does its neighbours.
//!
//! Role: create query (test)

use super::asks::{self, Ask, Field, Kind, Num, Reach, View, Where};
use super::models::Rng;

/// What is made of a value before it groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cut {
    /// So many first letters.
    Start(usize),
    Upper,
    /// What follows a mark: the domain of an address.
    After(String),
    /// What lies between two marks.
    Between(String, String),
    /// The hour of a moment.
    Hour,
}

/// What a question of the added ones asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Form {
    /// Grouped by a piece of a column, made in the query.
    Cut(Cut),
    /// Rows 10,001 to 10,100 of a list of the facts, ties settled by an identifier.
    PageOfRows,
    /// The same of a ranking of members.
    PageOfMembers,
    /// Every table around the facts, with a filter on most of them.
    Joins,
    /// A dimension reached by two relationships, one of them inactive, side by side.
    TwoWays,
    /// Thirty to ninety values over one scan.
    Measures,
    /// The rows of one identifier, added up.
    OneId,
    /// The same, listed.
    RowsOfId,
    /// A piece of text that must not be there.
    NotHolding,
    /// Groups of more than so many rows, the largest averages of them.
    Often,
    /// How many members have one row, two rows, three…
    Spectrum,
    /// Members of a dimension without a row under a condition.
    Absent,
    /// The three best members of each group.
    BestEach,
    /// A condition on one table or another on another table.
    Either,
    /// The rows above the average of their own group.
    OverMean,
    /// Members with rows in the facts and in the second ones, whose table is named, and with none there.
    InBoth(String),
    /// The rows of one identifier, every column of the facts.
    WholeRows,
    /// The least text of each group and the average length of its texts.
    Lengths,
}

impl Form {
    /// For the reader of a report.
    pub const fn title(&self) -> &'static str {
        match self {
            Form::Cut(Cut::Start(_)) => "by the first letters of a text",
            Form::Cut(Cut::Upper) => "by a text in upper case",
            Form::Cut(Cut::After(_)) => "by the domain of an address",
            Form::Cut(Cut::Between(..)) => "by a piece between two marks",
            Form::Cut(Cut::Hour) => "by the hour of a moment",
            Form::PageOfRows => "a page deep in a list of rows",
            Form::PageOfMembers => "a page deep in a ranking",
            Form::Joins => "every table joined, most of them filtered",
            Form::TwoWays => "a dimension reached by two ways",
            Form::Measures => "30 to 90 measures at once",
            Form::OneId => "one identifier, added up",
            Form::RowsOfId => "one identifier, its rows",
            Form::NotHolding => "text that does not contain",
            Form::Often => "groups kept by their count, the largest",
            Form::Spectrum => "how many members have n rows",
            Form::Absent => "members without a row",
            Form::BestEach => "the three best of each group",
            Form::Either => "a condition on one table or another",
            Form::OverMean => "rows above the average of their group",
            Form::InBoth(_) => "members of one fact that another has, or lacks",
            Form::WholeRows => "one identifier, every column of its rows",
            Form::Lengths => "the least text and the average length",
        }
    }

    /// Whether it lists rows of the facts themselves.
    pub fn lists(&self) -> bool {
        matches!(self, Form::PageOfRows | Form::RowsOfId | Form::WholeRows)
    }
}

/// A filter on one column.
#[derive(Debug, Clone, PartialEq)]
pub struct Slicer {
    /// How: [`Kind::Between`], [`Kind::Without`], [`Kind::Contains`] or [`Kind::List`].
    pub kind: Kind,
    pub on: Field,
    pub from: Where,
}

/// One of the values of [`Form::Measures`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// The sum, average, least, largest of the number at a place of the view.
    Sum(usize),
    Mean(usize),
    Least(usize),
    Most(usize),
    /// The sum of a number, or the rows, where a column (its place in `by`) has one of its samples.
    SumWhere(usize, usize, usize),
    RowsWhere(usize, usize),
}

/// A drawn question.
#[derive(Debug, Clone)]
pub struct Added {
    pub form: Form,
    /// The columns it groups by or lists, or reads the pieces of.
    pub by: Vec<Field>,
    /// The number it adds up, by its place in the view.
    pub num: usize,
    pub slicers: Vec<Slicer>,
    /// Rows before the page, or the rows a group has to pass.
    pub past: u64,
    pub values: Vec<Value>,
}

/// Rows of a page.
pub const PAGE: u64 = 100;

/// Members listed for each group of [`Form::BestEach`].
pub const BEST: u64 = 3;

/// Groups [`Form::Often`] lists.
pub const LARGEST: u64 = 100;

/// Decimals of an average of floating-point numbers: one equal to a value but for its last digits would put
/// that value above it for one engine and not for another.
pub const MEAN_DECIMALS: usize = 6;

/// Most columns of facts whose whole rows are asked: everybody has to load every one of them for that question.
pub const WHOLE: usize = 12;

/// Most groups a question makes before it keeps some, as [`asks`] has.
const MOST_GROUPS: u64 = 400_000;

/// Fewest tables, the facts among them, for a question over every table.
const MANY_TABLES: usize = 5;

/// Whether a sample, as DAX writes it, is a moment: no number of a column equals it surely.
fn moment(f: &Field) -> bool {
    f.samples.iter().any(|s| s.contains("TIME("))
}

fn is_text(f: &Field) -> bool {
    f.samples.first().is_some_and(|s| s.starts_with('"'))
}

/// The table of a field, as DAX writes it.
pub fn table(f: &Field) -> &str {
    f.name.split('[').next().unwrap_or("")
}

/// The texts of the samples, as they are.
fn texts(f: &Field) -> Vec<String> {
    let bare = |s: &String| Some(s.strip_prefix('"')?.strip_suffix('"')?.replace("\"\"", "\""));
    f.samples.iter().filter_map(bare).collect()
}

/// Two letters more than those all the samples start with.
fn first_letters(f: &Field) -> usize {
    let all = texts(f);
    let Some((first, rest)) = all.split_first() else {
        return 1;
    };
    let alike = |other: &String| {
        let both = first.chars().zip(other.chars());
        both.take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count()
    };
    rest.iter().map(alike).min().unwrap_or(0).saturating_add(2)
}

/// The marks every sample has: an address's, or a pair of them.
fn marks(f: &Field) -> Option<Cut> {
    let all = texts(f);
    let every = |test: &dyn Fn(&String) -> bool| !all.is_empty() && all.iter().all(test);
    if every(&|t| t.contains('@')) {
        return Some(Cut::After("@".into()));
    }
    let between = |a: &str, b: &str| {
        every(&|t| {
            t.split_once(a)
                .is_some_and(|(_, after)| after.contains(b) && !after.starts_with(b))
        })
    };
    // (a long wording ends with `n° 00012/345`)
    [("n° ", "/"), ("/", "/")]
        .into_iter()
        .find(|(a, b)| between(a, b))
        .map(|(a, b)| Cut::Between(a.into(), b.into()))
}

/// What can be made of the texts of a column: their first letters, themselves in upper case, the piece their
/// marks set apart.
pub fn cuts(f: &Field) -> Vec<Cut> {
    if !is_text(f) {
        return Vec::new();
    }
    let mut all = vec![Cut::Start(first_letters(f)), Cut::Upper];
    all.extend(marks(f));
    all
}

fn one<'a>(r: &mut Rng, of: &[&'a Field]) -> Option<&'a Field> {
    let at = usize::try_from(r.below(of.len() as u64)).unwrap_or(0);
    of.get(at).copied()
}

/// The added questions of the model of a kind, over its `views`: (the place of the view, the question).
/// Every form its first facts offer, once.
pub fn queries(kind: &str, views: &[View], seed: u64) -> Vec<(usize, Added)> {
    let mut r = Rng::of(seed, &format!("{kind} forms"));
    let Some(v) = views.first() else {
        return Vec::new();
    };
    let mut all = draw(&mut r, v);
    if tables(v).len() >= 8 {
        // (the model made for joins is asked over them twice)
        all.extend(joins(&mut r, v));
    }
    // (words of their own, and the last places: the others keep theirs)
    all.extend(later(
        &mut Rng::of(seed, &format!("{kind} later forms")),
        v,
        views.get(1),
    ));
    all.into_iter().map(|a| (0, a)).collect()
}

/// The tables that filter the facts, each with its columns to group or filter by.
fn tables(v: &View) -> Vec<(&str, Vec<&Field>)> {
    let mut all: Vec<(&str, Vec<&Field>)> = Vec::new();
    for f in
        v.by.iter()
            .filter(|f| matches!(f.reach, Reach::Near | Reach::Far))
    {
        match all.iter_mut().find(|(t, _)| *t == table(f)) {
            Some((_, fields)) => fields.push(f),
            None => all.push((table(f), vec![f])),
        }
    }
    all
}

fn draw(r: &mut Rng, v: &View) -> Vec<Added> {
    let nums = v.nums.len().max(1) as u64;
    let new = |r: &mut Rng, form: Form, by: Vec<Field>| Added {
        form,
        by,
        num: usize::try_from(r.below(nums)).unwrap_or(0),
        slicers: Vec::new(),
        past: 0,
        values: Vec::new(),
    };
    let mut all = Vec::new();
    let plain: Vec<&Field> = v.by.iter().filter(|f| f.reach != Reach::Many).collect();
    let few = |most: u64| -> Vec<&Field> {
        let some = plain.iter().copied();
        some.filter(|f| (2..=most).contains(&f.distinct)).collect()
    };
    // the identifiers of the facts, those with the most values first
    let mut ids: Vec<&Field> = v.ids.iter().filter(|f| !moment(f)).collect();
    ids.sort_by_key(|f| std::cmp::Reverse(f.distinct));
    let whole = |f: &&&Field| !f.blanks;
    let shared = |f: &&&Field| f.distinct.saturating_mul(3) <= v.rows;

    // a text, transformed, then grouped by
    let mut written: Vec<&Field> = plain
        .iter()
        .copied()
        .filter(|f| is_text(f) && f.distinct > 8)
        .collect();
    written.extend(v.ids.iter().filter(|f| is_text(f)));
    r.shuffle(&mut written);
    let marked: Vec<&Field> = written.iter().copied().filter(|f| marks(f).is_some()).collect();
    // (an address before any other text with marks)
    let address = marked.iter().find(|f| matches!(marks(f), Some(Cut::After(_))));
    let other = marked.iter().find(|f| matches!(marks(f), Some(Cut::Between(..))));
    for f in address.into_iter().chain(other) {
        if let Some(cut) = marks(f) {
            all.push(new(r, Form::Cut(cut), vec![(*f).clone()]));
        }
    }
    if let Some(f) = written.first() {
        all.push(new(
            r,
            Form::Cut(Cut::Start(first_letters(f))),
            vec![(*f).clone()],
        ));
    }
    if let Some(f) = written.get(1).or(written.first()) {
        all.push(new(r, Form::Cut(Cut::Upper), vec![(*f).clone()]));
    }
    if let Some(f) = v.ids.iter().find(|f| moment(f)) {
        all.push(new(r, Form::Cut(Cut::Hour), vec![f.clone()]));
    }

    // a page deep in a list
    if let Some(f) = ids.iter().find(|f| f.unique) {
        // (a number may be blank on nineteen rows of twenty: the page stays among those that are not)
        let past = (v.rows / 40).min(10_000);
        let shown = plain.iter().find(|g| g.reach == Reach::Fact);
        let by = std::iter::once(*f).chain(shown.copied()).cloned().collect();
        all.push(Added {
            past,
            ..new(r, Form::PageOfRows, by)
        });
    }
    // (`TOPN` of a `TOPN` gives other rows than an offset where there are fewer than both: four pages at least)
    let ranked = ids.iter().find(|f| shared(f) && f.distinct >= 4 * PAGE);
    if let Some(f) = ranked {
        all.push(Added {
            past: (f.distinct / 4).min(10_000),
            ..new(r, Form::PageOfMembers, vec![(*f).clone()])
        });
    }

    all.extend(joins(r, v));
    if let Some(role) = v.roles.first() {
        let far: Vec<&Field> = few(200).into_iter().filter(|f| f.reach == Reach::Far).collect();
        let far: Vec<&Field> = far.into_iter().filter(|f| table(f) != table(&role.by)).collect();
        let slicers = one(r, &far).and_then(|f| slicer(r, f)).into_iter().collect();
        all.push(Added {
            slicers,
            ..new(r, Form::TwoWays, vec![role.by.clone()])
        });
    }
    all.push(measures(r, v, &few(400)));

    // a handful of rows, and a text that is not there
    if let Some(f) = ids.iter().find(whole) {
        let by: Vec<Field> = one(r, &few(5_000)).into_iter().cloned().collect();
        let at = usize::try_from(r.below(f.samples.len() as u64)).unwrap_or(0);
        let slicers = vec![Slicer {
            kind: Kind::List,
            on: (*f).clone(),
            from: Where {
                on: 0,
                from: at,
                to: at,
            },
        }];
        all.push(Added {
            slicers: slicers.clone(),
            ..new(r, Form::OneId, by)
        });
        let by: Vec<Field> = asks::shown_with(v, 0).into_iter().cloned().collect();
        all.push(Added {
            slicers,
            ..new(r, Form::RowsOfId, by)
        });
    }
    let pieces: Vec<&Field> = plain.iter().copied().filter(|f| f.piece.is_some()).collect();
    let pieces: Vec<&Field> = if pieces.is_empty() {
        v.ids.iter().filter(|f| f.piece.is_some()).collect()
    } else {
        pieces
    };
    if let (Some(f), Some(by)) = (one(r, &pieces), one(r, &few(5_000))) {
        all.push(Added {
            slicers: vec![Slicer {
                kind: Kind::Contains,
                on: f.clone(),
                from: Where::default(),
            }],
            ..new(r, Form::NotHolding, vec![by.clone()])
        });
    }

    // groups of groups
    let mut grouped: Vec<&Field> = plain.iter().copied().filter(|f| f.distinct >= 50).collect();
    grouped.extend(ids.iter().filter(shared));
    if let Some(f) = one(r, &grouped) {
        all.push(Added {
            past: v.rows / f.distinct.max(1),
            ..new(r, Form::Often, vec![f.clone()])
        });
    }
    if let Some(f) = ids.iter().find(shared) {
        all.push(new(r, Form::Spectrum, vec![(*f).clone()]));
    }
    all.extend(absent(r, v, &few(400)));
    let outer: Vec<&Field> = few(300).into_iter().filter(|f| f.distinct >= 3).collect();
    if let Some(o) = one(r, &outer) {
        let fits = |f: &&Field| {
            f.name != o.name && f.distinct >= 10 && f.distinct.saturating_mul(o.distinct) <= MOST_GROUPS
        };
        let inner: Vec<&Field> = plain.iter().copied().filter(fits).collect();
        if let Some(i) = one(r, &inner) {
            all.push(new(r, Form::BestEach, vec![o.clone(), i.clone()]));
        }
    }
    let around = tables(v);
    let sides: Vec<&Field> = around
        .iter()
        .filter_map(|(_, fields)| {
            let able = fields
                .iter()
                .filter(|f| f.distinct >= 3 && f.samples.len() > 2 && !moment(f));
            able.min_by_key(|f| f.distinct).copied()
        })
        .collect();
    if let (Some(a), Some(b), Some(by)) = (sides.first(), sides.last(), one(r, &few(5_000)))
        && a.name != b.name
    {
        let side = |r: &mut Rng, f: &Field| Slicer {
            kind: Kind::List,
            on: f.clone(),
            from: two(r, f),
        };
        let slicers = vec![side(r, a), side(r, b)];
        all.push(Added {
            slicers,
            ..new(r, Form::Either, vec![by.clone()])
        });
    }
    if let Some(f) = ids
        .iter()
        .filter(whole)
        .find(|f| f.distinct.saturating_mul(4) <= v.rows)
    {
        let mut over = new(r, Form::OverMean, vec![(*f).clone()]);
        // whole numbers or fixed decimals where there are some: their averages are the same for everybody
        over.num = (0..v.nums.len())
            .find(|i| v.nums.get((over.num + i) % v.nums.len()).is_some_and(|n| !n.real))
            .map_or(over.num, |i| (over.num + i) % v.nums.len());
        all.push(over);
    }
    all
}

/// The forms added last: two facts beside each other member by member, whole rows, texts measured. `second`: the
/// view of the other facts.
fn later(r: &mut Rng, v: &View, second: Option<&View>) -> Vec<Added> {
    let new = |form: Form, by: Vec<Field>| Added {
        form,
        by,
        num: 0,
        slicers: Vec::new(),
        past: 0,
        values: Vec::new(),
    };
    let mut all = Vec::new();
    let shared = v.other.iter().flat_map(|o| &o.shared);
    let shared = shared.filter_map(|i| v.by.get(*i));
    if let (Some(f), Some(second)) = (shared.max_by_key(|f| f.distinct), second) {
        all.push(new(Form::InBoth(second.fact.clone()), vec![f.clone()]));
    }
    // (the number comes after the others: it stands beside them already)
    let num = v.nums.len().saturating_sub(1);
    let own = v.ids.iter().chain(v.by.iter().filter(|f| f.reach == Reach::Fact));
    let mut columns: Vec<Field> = own.cloned().collect();
    columns.extend(v.nums.iter().take(num).map(|n| Field {
        name: n.column.clone(),
        ..Field::default()
    }));
    let mut ids: Vec<&Field> = v.ids.iter().filter(|f| !moment(f) && !f.blanks).collect();
    ids.sort_by_key(|f| std::cmp::Reverse(f.distinct));
    if let Some(id) = ids.first()
        && columns.len() < WHOLE
        && !v.nums.is_empty()
    {
        let at = usize::try_from(r.below(id.samples.len() as u64)).unwrap_or(0);
        let on = Where {
            on: 0,
            from: at,
            to: at,
        };
        all.push(Added {
            num,
            slicers: vec![Slicer {
                kind: Kind::List,
                on: (*id).clone(),
                from: on,
            }],
            ..new(Form::WholeRows, columns)
        });
    }
    // (letters and digits alone: engines put marks and accents in orders of their own)
    let plain = |f: &&Field| {
        let bare = texts(f);
        !bare.is_empty() && bare.iter().all(|t| t.chars().all(|c| c.is_ascii_alphanumeric()))
    };
    let own = v.ids.iter().chain(v.by.iter().filter(|f| f.reach == Reach::Fact));
    let measured: Vec<&Field> = own.filter(plain).collect();
    let few = |f: &&Field| f.reach != Reach::Many && (2..=5_000).contains(&f.distinct);
    if let Some(text) = one(r, &measured) {
        let by: Vec<&Field> = v.by.iter().filter(few).filter(|f| f.name != text.name).collect();
        if let Some(by) = one(r, &by) {
            all.push(new(Form::Lengths, vec![by.clone(), text.clone()]));
        }
    }
    all
}

/// Two samples of a field, the first before the second.
fn two(r: &mut Rng, f: &Field) -> Where {
    let n = (f.samples.len() as u64).max(2);
    let from = r.below(n - 1);
    let to = from + 1 + r.below(n - 1 - from);
    let at = |i: u64| usize::try_from(i).unwrap_or(0);
    Where {
        on: 0,
        from: at(from),
        to: at(to),
    }
}

/// A filter that leaves a good share of the rows, so that several of them leave some.
pub(super) fn slicer(r: &mut Rng, f: &Field) -> Option<Slicer> {
    if f.samples.len() < 3 {
        return None;
    }
    let last = f.samples.len() - 1;
    let (kind, from) = if f.ordered {
        // half of the range or more
        let from = usize::try_from(r.below(last as u64 / 2 + 1)).unwrap_or(0);
        let to = from + last.div_ceil(2);
        (
            Kind::Between,
            Where {
                on: 0,
                from,
                to: to.min(last),
            },
        )
    } else if f.distinct <= 30 || f.piece.is_none() {
        (Kind::Without, two(r, f))
    } else {
        (Kind::Contains, Where::default())
    };
    Some(Slicer {
        kind,
        on: f.clone(),
        from,
    })
}

/// A question over every table around the facts: two columns to group by, a filter on each other table.
fn joins(r: &mut Rng, v: &View) -> Option<Added> {
    let mut around = tables(v);
    if around.len() + 1 < MANY_TABLES {
        return None;
    }
    r.shuffle(&mut around);
    // the farthest tables are shown, those between and the others filter
    around.sort_by_key(|(_, fields)| fields.iter().all(|f| f.reach != Reach::Far));
    let mut by: Vec<Field> = Vec::new();
    let mut slicers = Vec::new();
    for (_, fields) in &around {
        let small: Vec<&Field> = fields.iter().copied().filter(|f| f.distinct <= 300).collect();
        match one(r, &small) {
            Some(f) if by.len() < 2 => by.push(f.clone()),
            _ => {
                let able: Vec<&Field> = fields.iter().copied().filter(|f| f.samples.len() > 2).collect();
                slicers.extend(one(r, &able).and_then(|f| slicer(r, f)));
            }
        }
    }
    Some(Added {
        form: Form::Joins,
        by,
        num: usize::try_from(r.below(v.nums.len().max(1) as u64)).unwrap_or(0),
        slicers,
        past: 0,
        values: Vec::new(),
    })
}

/// Thirty to ninety values over the numbers and a few columns of the view, for all the rows or by a column.
fn measures(r: &mut Rng, v: &View, few: &[&Field]) -> Added {
    let want = usize::try_from(30 + r.below(61)).unwrap_or(30);
    let mut values = Vec::new();
    // (a table of two hundred columns is loaded for its questions: a dozen of its numbers say as much)
    let nums = v.nums.len().min(12);
    for n in 0..nums {
        values.extend([Value::Sum(n), Value::Mean(n), Value::Least(n), Value::Most(n)]);
    }
    values.truncate(want / 2);
    let mut places: Vec<usize> = (0..v.by.len())
        .filter(|i| {
            v.by.get(*i)
                .is_some_and(|f| few.iter().any(|g| g.name == f.name) && !moment(f))
        })
        .collect();
    r.shuffle(&mut places);
    let mut whens = Vec::new();
    for (i, p) in places.iter().take(6).enumerate() {
        for s in 0..v.by.get(*p).map_or(0, |f| f.samples.len()) {
            whens.push(Value::SumWhere((i + s) % nums.max(1), *p, s));
            whens.push(Value::RowsWhere(*p, s));
        }
    }
    r.shuffle(&mut whens);
    whens.truncate(want.saturating_sub(values.len()));
    values.extend(whens);
    let by = if r.chance(50) { one(r, few) } else { None };
    Added {
        form: Form::Measures,
        by: by.into_iter().cloned().collect(),
        num: 0,
        slicers: Vec::new(),
        past: 0,
        values,
    }
}

/// The members of the largest dimension without a row under a condition, by an attribute of theirs.
fn absent(r: &mut Rng, v: &View, few: &[&Field]) -> Option<Added> {
    let days = v.days.as_ref().map(|d| table(&d.date));
    let near =
        v.by.iter()
            .filter(|f| f.reach == Reach::Near && Some(table(f)) != days);
    let largest = near.max_by_key(|f| f.distinct)?;
    let own = v.by.iter().filter(|f| table(f) == table(largest));
    let by = own.min_by_key(|f| f.distinct)?;
    let year = v.days.as_ref().map(|d| &d.year);
    let on = match year {
        Some(y) => y.clone(),
        None => {
            let facts = few.iter().copied();
            let facts: Vec<&Field> = facts.filter(|f| f.reach == Reach::Fact && !moment(f)).collect();
            one(r, &facts)?.clone()
        }
    };
    let at = usize::try_from(r.below(on.samples.len() as u64)).unwrap_or(0);
    Some(Added {
        form: Form::Absent,
        by: vec![by.clone()],
        num: 0,
        slicers: vec![Slicer {
            kind: Kind::List,
            on,
            from: Where {
                on: 0,
                from: at,
                to: at,
            },
        }],
        past: 0,
        values: Vec::new(),
    })
}

/// The three questions a file is first asked, drawn like the others: a card, a chart by month under a
/// slicer (by another column that grows where there is no calendar), a list of rows.
pub fn openings(kind: &str, views: &[View], seed: u64) -> Vec<(usize, Ask)> {
    let mut r = Rng::of(seed, &format!("{kind} openings"));
    let Some(v) = views.first() else {
        return Vec::new();
    };
    let card = asks::ask(&mut r, v, Kind::Card);
    let mut chart = asks::ask(&mut r, v, Kind::List);
    let month = v.days.as_ref().map(|d| d.month.name.as_str());
    let axis = match month {
        Some(m) => v.by.iter().position(|f| f.name == m),
        None => {
            v.by.iter()
                .position(|f| f.ordered && f.distinct >= 12 && f.reach != Reach::Many)
        }
    };
    if let Some(axis) = axis {
        chart.by = vec![axis];
    }
    // another number than the card's, when there is one
    chart.num = card.num + 1;
    let mut list = asks::ask(&mut r, v, Kind::TopRows);
    list.num = card.num;
    vec![(0, card), (0, chart), (0, list)]
}

/// The DAX of a filter.
pub(super) fn filter_text(s: &Slicer) -> String {
    asks::table_of(s.kind, s.from, &s.on)
}

/// One sample of a slicer's column.
fn sample(s: &Slicer) -> &str {
    s.on.samples.get(s.from.from).map_or("BLANK()", String::as_str)
}

/// `TOPN(count, rows, order) ORDER BY order`.
pub(super) fn first_rows(count: u64, rows: &str, order: &[(String, &str)]) -> String {
    let keys = |between: &str| {
        let all: Vec<String> = order
            .iter()
            .map(|(c, way)| format!("{c}{between}{way}"))
            .collect();
        all.join(", ")
    };
    format!(
        "EVALUATE TOPN({count}, {rows}, {}) ORDER BY {}",
        keys(", "),
        keys(" ")
    )
}

/// The piece of the column `c`, in DAX.
pub fn cut_text(cut: &Cut, c: &str) -> String {
    match cut {
        Cut::Start(n) => format!("LEFT({c}, {n})"),
        Cut::Upper => format!("UPPER({c})"),
        Cut::After(mark) => format!("MID({c}, SEARCH(\"{mark}\", {c}) + 1, 100)"),
        Cut::Between(a, b) => format!(
            "VAR __from = SEARCH(\"{a}\", {c}) + {} RETURN MID({c}, __from, SEARCH(\"{b}\", {c}, __from) - __from)",
            a.chars().count()
        ),
        Cut::Hour => format!("HOUR({c})"),
    }
}

/// Whether a column has a value of its own on so many rows that the pieces are made row by row.
pub fn by_row(f: &Field, v: &View) -> bool {
    f.reach == Reach::Fact && f.distinct.saturating_mul(4) > v.rows
}

/// The DAX of a question, as somebody who writes measures and queries for a report would.
pub fn text(a: &Added, v: &View) -> String {
    let fact = &v.fact;
    let none = Num::default();
    let num = v.nums.get(a.num % v.nums.len().max(1)).unwrap_or(&none);
    let (sum, x) = (num.sum(), &num.column);
    let rows = format!("COUNTROWS({fact})");
    let no_field = Field::default();
    let first = a.by.first().unwrap_or(&no_field);
    let g = first.name.as_str();
    let names: Vec<&str> = a.by.iter().map(|f| f.name.as_str()).collect();
    let slicers: Vec<String> = a.slicers.iter().map(filter_text).collect();
    let by_name = |ways: &[&str]| -> Vec<(String, &'static str)> {
        ways.iter().map(|n| ((*n).to_string(), "ASC")).collect()
    };
    let largest = |column: &str, then: &[&str]| {
        let mut order = vec![(column.to_string(), "DESC")];
        order.extend(by_name(then));
        order
    };
    // `SUMMARIZECOLUMNS` under the slicers, the first 502 rows by the columns it groups by
    let grouped = |filters: &[String], values: &[String]| {
        let defined: String = filters
            .iter()
            .enumerate()
            .map(|(i, f)| format!("VAR __F{i} = {f} "))
            .collect();
        let define = if defined.is_empty() { "" } else { "DEFINE " };
        let mut args: Vec<String> = names.iter().map(|n| (*n).to_string()).collect();
        args.extend((0..filters.len()).map(|i| format!("__F{i}")));
        args.extend(values.iter().enumerate().map(|(i, e)| format!("\"a{i}\", {e}")));
        let table = format!("SUMMARIZECOLUMNS({})", args.join(", "));
        if names.is_empty() {
            return format!("{define}{defined}EVALUATE {table}");
        }
        format!("{define}{defined}{}", first_rows(502, &table, &by_name(&names)))
    };
    // the last page of the first pages
    let page = |rows: &str, key: &str| {
        let many = a.past + PAGE;
        format!(
            "DEFINE VAR __rows = {rows} VAR __upto = TOPN({many}, __rows, [a0], DESC, {key}, ASC) \
             EVALUATE TOPN({PAGE}, __upto, [a0], ASC, {key}, DESC) ORDER BY [a0] DESC, {key} ASC"
        )
    };
    match &a.form {
        Form::Cut(cut) => {
            let piece = cut_text(cut, g);
            let pieces = if by_row(first, v) {
                format!(
                    "SELECTCOLUMNS(FILTER({fact}, NOT(ISBLANK({g}))), \"g0\", {piece}, \"n\", 1, \"v\", {x})"
                )
            } else {
                format!(
                    "ADDCOLUMNS(SUMMARIZECOLUMNS({g}, FILTER(KEEPFILTERS(VALUES({g})), NOT(ISBLANK({g}))), \
                     \"n\", {rows}, \"v\", {sum}), \"g0\", {piece})"
                )
            };
            let groups = "GROUPBY(__pieces, [g0], \"a0\", SUMX(CURRENTGROUP(), [n]), \"a1\", SUMX(CURRENTGROUP(), [v]))";
            format!(
                "DEFINE VAR __pieces = {pieces} {}",
                first_rows(502, groups, &largest("[a0]", &["[g0]"]))
            )
        }
        Form::PageOfRows => {
            let columns: String = names
                .iter()
                .enumerate()
                .map(|(i, n)| format!("\"g{i}\", {n}, "))
                .collect();
            page(&format!("SELECTCOLUMNS({fact}, {columns}\"a0\", {x})"), "[g0]")
        }
        Form::PageOfMembers => page(
            &format!("SUMMARIZECOLUMNS({g}, \"a0\", {rows}, \"a1\", {sum})"),
            g,
        ),
        Form::Joins | Form::OneId => grouped(&slicers, &[sum, rows]),
        Form::NotHolding => {
            let not = |s: &Slicer| {
                let (c, piece) = (&s.on.name, s.on.piece.as_deref().unwrap_or("1"));
                format!("FILTER(KEEPFILTERS(VALUES({c})), NOT(CONTAINSSTRING({c}, \"{piece}\")))")
            };
            let filters: Vec<String> = a.slicers.iter().map(not).collect();
            grouped(&filters, &[sum, rows])
        }
        Form::TwoWays => {
            let other = v.roles.first().map_or(sum.clone(), |r| {
                format!("CALCULATE({sum}, USERELATIONSHIP({}, {}))", r.from, r.to)
            });
            grouped(&slicers, &[sum, other])
        }
        Form::Measures => {
            let no_num = Num::default();
            let of = |i: &usize| v.nums.get(*i).unwrap_or(&no_num);
            let when = |f: &usize, s: &usize| {
                let f = v.by.get(*f).unwrap_or(&no_field);
                let sample = f.samples.get(*s).map_or("BLANK()", String::as_str);
                format!("KEEPFILTERS({} == {sample})", f.name)
            };
            let mut values = vec![rows.clone()];
            values.extend(a.values.iter().map(|value| match value {
                Value::Sum(n) => of(n).sum(),
                Value::Mean(n) => format!("AVERAGE({})", of(n).column),
                Value::Least(n) => format!("MIN({})", of(n).column),
                Value::Most(n) => format!("MAX({})", of(n).column),
                Value::SumWhere(n, f, s) => format!("CALCULATE({}, {})", of(n).sum(), when(f, s)),
                Value::RowsWhere(f, s) => format!("CALCULATE({rows}, {})", when(f, s)),
            }));
            grouped(&[], &values)
        }
        Form::RowsOfId | Form::WholeRows => {
            let columns: String = names
                .iter()
                .enumerate()
                .map(|(i, n)| format!("\"g{i}\", {n}, "))
                .collect();
            let only = a
                .slicers
                .first()
                .map_or(String::new(), |s| format!("{} = {}", s.on.name, sample(s)));
            let keys: Vec<String> = (0..names.len()).map(|i| format!("[g{i}] ASC")).collect();
            format!(
                "EVALUATE SELECTCOLUMNS(CALCULATETABLE({fact}, {only}), {columns}\"a0\", {x}) ORDER BY {}, [a0] ASC",
                keys.join(", ")
            )
        }
        Form::Often => format!(
            "DEFINE VAR __groups = SUMMARIZECOLUMNS({g}, \"a0\", AVERAGE({x}), \"a1\", {rows}) {}",
            first_rows(
                LARGEST,
                &format!("FILTER(__groups, [a1] > {})", a.past),
                &largest("[a0]", &[g])
            )
        ),
        Form::Spectrum => format!(
            "DEFINE VAR __members = SUMMARIZECOLUMNS({g}, \"n\", {rows}) {}",
            first_rows(
                502,
                "GROUPBY(__members, [n], \"a0\", COUNTX(CURRENTGROUP(), [n]))",
                &by_name(&["[n]"])
            )
        ),
        Form::Absent => {
            let only = a
                .slicers
                .first()
                .map_or(String::new(), |s| format!("{} == {}", s.on.name, sample(s)));
            let own = table(first);
            grouped(
                &[],
                &[format!(
                    "COUNTROWS(FILTER({own}, ISBLANK(CALCULATE({rows}, {only}))))"
                )],
            )
        }
        Form::BestEach => {
            let inner = a.by.get(1).map_or("", |f| f.name.as_str());
            format!(
                "DEFINE VAR __pairs = SUMMARIZECOLUMNS({g}, {inner}, \"a0\", {sum}) VAR __ranked = ADDCOLUMNS(__pairs, \
                 \"a1\", RANK(SKIP, __pairs, ORDERBY([a0], DESC), PARTITIONBY({g}))) {}",
                first_rows(
                    502,
                    &format!("FILTER(__ranked, [a1] <= {BEST})"),
                    &[
                        (g.to_string(), "ASC"),
                        ("[a1]".to_string(), "ASC"),
                        (inner.to_string(), "ASC")
                    ]
                )
            )
        }
        Form::Either => {
            let any = |s: &Slicer| {
                let at = |i: usize| s.on.samples.get(i).map_or("BLANK()", String::as_str);
                format!("{} IN {{{}, {}}}", s.on.name, at(s.from.from), at(s.from.to))
            };
            let tests: Vec<String> = a.slicers.iter().map(any).collect();
            let all: Vec<String> = a.slicers.iter().map(|s| format!("ALL({})", s.on.name)).collect();
            let filter = format!("FILTER(CROSSJOIN({}), {})", all.join(", "), tests.join(" || "));
            grouped(&[filter], &[sum, rows])
        }
        Form::InBoth(second) => format!(
            "DEFINE VAR __here = SUMMARIZE({fact}, {g}) VAR __there = SUMMARIZE({second}, {g}) \
             EVALUATE ROW(\"a0\", COUNTROWS(INTERSECT(__here, __there)), \"a1\", COUNTROWS(EXCEPT(__here, __there)))"
        ),
        Form::Lengths => {
            let t = a.by.get(1).map_or("", |f| f.name.as_str());
            let table =
                format!("SUMMARIZECOLUMNS({g}, \"a0\", MIN({t}), \"a1\", AVERAGEX({fact}, LEN({t})))");
            first_rows(502, &table, &by_name(&[g]))
        }
        Form::OverMean => {
            let mean = format!("CALCULATE(AVERAGE({x}))");
            let mean = if num.real {
                format!("ROUND({mean}, {MEAN_DECIMALS})")
            } else {
                mean
            };
            format!(
                "EVALUATE ROW(\"a0\", SUMX(VALUES({g}), VAR __mean = {mean} RETURN \
                 CALCULATE(SUM({x}), KEEPFILTERS({x} > __mean))))"
            )
        }
    }
}
