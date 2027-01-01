//! The queries of the unseen-data bench (docs/dev/benches.md, "Data nobody tuned for"): what the
//! visuals of a report ask, drawn from a seed over what a model offers (a [`View`]), and written
//! as the DAX a visual sends.
//!
//! A drawn query ([`Ask`]) names its columns by their places in the view. [`like`] gives the same
//! question over another view, each column replaced by the one there that resembles it the most:
//! the sales star answers the same kinds of queries, over about as many groups.
//!
//! Role: create query (test)

use super::models::{FEW_ROWS, Rng};

/// Where a column is, from the facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reach {
    #[default]
    Fact,
    /// In a table the facts are related to.
    Near,
    /// Behind another dimension (a snowflake).
    Far,
    /// Several rows of its table go with one row of the facts, and several facts with one of them.
    Many,
}

/// A column to group or filter by, or to count the values of.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Field {
    /// As a query names it.
    pub name: String,
    pub distinct: u64,
    pub reach: Reach,
    /// Some of its values, as DAX writes them.
    pub samples: Vec<String>,
    /// The samples grow, so that two of them bound a range.
    pub ordered: bool,
    /// Letters that some of its texts hold.
    pub piece: Option<String>,
    pub blanks: bool,
    /// Each row has a value no other row has.
    pub unique: bool,
}

/// A column of numbers of the facts.
#[derive(Debug, Clone, Default)]
pub struct Num {
    pub column: String,
    /// The model's measure that adds it up, when there is one.
    pub measure: Option<String>,
    /// A value about the middle of its range.
    pub middle: String,
    /// One that few rows reach.
    pub high: String,
    /// Floating-point: an average of them depends on the order they are added in.
    pub real: bool,
}

impl Num {
    pub fn sum(&self) -> String {
        self.measure
            .clone()
            .unwrap_or_else(|| format!("SUM({})", self.column))
    }
}

/// The date table.
#[derive(Debug, Clone, Default)]
pub struct Days {
    pub date: Field,
    pub year: Field,
    pub month: Field,
    /// The Monday of each day, when the model was given it ([`super::models::with_weeks`]).
    pub week: Field,
    /// Columns of the facts with an inactive relationship to it.
    pub inactive: Vec<String>,
}

/// A second table of facts.
#[derive(Debug, Clone, Default)]
pub struct Other {
    pub sum: String,
    pub rows: u64,
    /// The places in `by` of the columns that filter both.
    pub shared: Vec<usize>,
}

/// Members counted through a relationship that filters both ways.
#[derive(Debug, Clone, Default)]
pub struct Crossed {
    pub count: String,
    pub by: Field,
}

/// A parent-child table, and a condition true for the members under one of them.
#[derive(Debug, Clone, Default)]
pub struct Tree {
    pub table: String,
    pub condition: String,
    /// The member of the condition, when the bench drew it.
    pub member: u64,
}

/// A dimension the facts reach by a second relationship, an inactive one.
#[derive(Debug, Clone, Default)]
pub struct Role {
    /// What both ways group by.
    pub by: Field,
    /// The columns of the inactive relationship.
    pub from: String,
    pub to: String,
}

/// What queries over one table of facts may read.
#[derive(Debug, Clone, Default)]
pub struct View {
    pub fact: String,
    pub rows: u64,
    pub by: Vec<Field>,
    pub ids: Vec<Field>,
    pub nums: Vec<Num>,
    /// Numbers of the tables the facts are related to.
    pub prices: Vec<String>,
    pub days: Option<Days>,
    pub other: Option<Other>,
    pub crossed: Option<Crossed>,
    pub tree: Option<Tree>,
    /// Two numbers of the facts that place them on a map.
    pub area: Option<(Field, Field)>,
    /// Read by the added forms alone ([`super::forms`]).
    pub roles: Vec<Role>,
}

/// What a visual asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Card,
    By1,
    By2,
    By3,
    By4,
    Totals,
    List,
    Between,
    Contains,
    Without,
    Filled,
    TwoFilters,
    BestOf,
    Above,
    Best501,
    Rank,
    YearToDate,
    LastYear,
    Rolling,
    Running,
    Closing,
    Distinct,
    DistinctBy,
    DistinctMonth,
    Ratio,
    Share,
    Product,
    Related,
    RowsWhere,
    RowCase,
    PerMember,
    Extremes,
    Middle,
    Spread,
    Blanks,
    Detail,
    Crossing,
    Inactive,
    TwoFacts,
    Crossed,
    Through,
    Tree,
    /// The rows of the facts with the largest numbers.
    TopRows,
    /// The same under a slicer.
    TopRowsOf,
    /// The rows of the facts past a number, by `FILTER` over the whole table.
    RowsOver,
    /// A rank among the members that pass a condition.
    RankAmong,
    /// A measure that calls a measure that calls a measure.
    Deep,
    /// A running total by month and its share of the whole.
    RunningMonths,
    /// A range on each of two numbers.
    Area,
    /// A piece of a text with a value for each row.
    Search,
    /// A measure over other days than the visual's; drawn apart ([`dated`]).
    Dated(Dated),
}

/// What a measure over a period reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Dated {
    ToDate,
    LastYear,
    Growth,
    MonthBefore,
    /// A moving average of so many days.
    Average(u16),
    Between,
    QuarterBefore,
    ToDateGrowth,
    Opening,
    Stock,
}

impl Dated {
    pub const ALL: [Dated; 12] = [
        Dated::ToDate,
        Dated::LastYear,
        Dated::Growth,
        Dated::MonthBefore,
        Dated::Average(7),
        Dated::Average(30),
        Dated::Average(365),
        Dated::Between,
        Dated::QuarterBefore,
        Dated::ToDateGrowth,
        Dated::Opening,
        Dated::Stock,
    ];

    const fn title(self) -> &'static str {
        match self {
            Dated::ToDate => "dates: TOTALYTD",
            Dated::LastYear => "dates: SAMEPERIODLASTYEAR",
            Dated::Growth => "dates: growth on last year",
            Dated::MonthBefore => "dates: DATEADD of a month",
            Dated::Average(7) => "dates: average of 7 days",
            Dated::Average(30) => "dates: average of 30 days",
            Dated::Average(_) => "dates: average of 365 days",
            Dated::Between => "dates: DATESBETWEEN",
            Dated::QuarterBefore => "dates: PARALLELPERIOD of a quarter",
            Dated::ToDateGrowth => "dates: year to date on last year's",
            Dated::Opening => "dates: OPENINGBALANCEMONTH",
            Dated::Stock => "dates: LASTNONBLANK of a stock",
        }
    }

    /// The DAX of the measure: `sum` over other days of `date`, `rows` the rows of the facts.
    fn text(self, sum: &str, date: &str, rows: &str) -> String {
        let last_year = format!("CALCULATE({sum}, SAMEPERIODLASTYEAR({date}))");
        let to_date = format!("TOTALYTD({sum}, {date})");
        match self {
            Dated::ToDate => to_date,
            Dated::LastYear => last_year,
            Dated::Growth => format!("DIVIDE({sum} - {last_year}, {last_year})"),
            Dated::MonthBefore => format!("CALCULATE({sum}, DATEADD({date}, -1, MONTH))"),
            Dated::Average(n) => {
                format!("DIVIDE(CALCULATE({sum}, DATESINPERIOD({date}, MAX({date}), -{n}, DAY)), {n})")
            }
            Dated::Between => {
                format!("CALCULATE({sum}, DATESBETWEEN({date}, MAX({date}) - 89, MAX({date})))")
            }
            Dated::QuarterBefore => format!("CALCULATE({sum}, PARALLELPERIOD({date}, -1, QUARTER))"),
            Dated::ToDateGrowth => {
                format!("DIVIDE({to_date}, CALCULATE({to_date}, SAMEPERIODLASTYEAR({date})))")
            }
            Dated::Opening => format!("OPENINGBALANCEMONTH({sum}, {date})"),
            Dated::Stock => format!("CALCULATE({sum}, LASTNONBLANK({date}, CALCULATE({rows})))"),
        }
    }
}

/// The days a question of dates is grouped by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Grain {
    #[default]
    Day,
    Week,
    Month,
}

impl Kind {
    pub const ALL: [Kind; 50] = [
        Kind::Card,
        Kind::By1,
        Kind::By2,
        Kind::By3,
        Kind::By4,
        Kind::Totals,
        Kind::List,
        Kind::Between,
        Kind::Contains,
        Kind::Without,
        Kind::Filled,
        Kind::TwoFilters,
        Kind::BestOf,
        Kind::Above,
        Kind::Best501,
        Kind::Rank,
        Kind::YearToDate,
        Kind::LastYear,
        Kind::Rolling,
        Kind::Running,
        Kind::Closing,
        Kind::Distinct,
        Kind::DistinctBy,
        Kind::DistinctMonth,
        Kind::Ratio,
        Kind::Share,
        Kind::Product,
        Kind::Related,
        Kind::RowsWhere,
        Kind::RowCase,
        Kind::PerMember,
        Kind::Extremes,
        Kind::Middle,
        Kind::Spread,
        Kind::Blanks,
        Kind::Detail,
        Kind::Crossing,
        Kind::Inactive,
        Kind::TwoFacts,
        Kind::Crossed,
        Kind::Through,
        Kind::Tree,
        Kind::TopRows,
        Kind::TopRowsOf,
        Kind::RowsOver,
        Kind::RankAmong,
        Kind::Deep,
        Kind::RunningMonths,
        Kind::Area,
        Kind::Search,
    ];

    /// For the reader of a report.
    pub const fn title(self) -> &'static str {
        match self {
            Kind::Card => "card: sum, average, rows",
            Kind::By1 => "by one column",
            Kind::By2 => "by two columns",
            Kind::By3 => "by three columns",
            Kind::By4 => "by four columns",
            Kind::Totals => "matrix with its totals",
            Kind::List => "list slicer",
            Kind::Between => "range slicer",
            Kind::Contains => "text that contains",
            Kind::Without => "all but some values",
            Kind::Filled => "not blank",
            Kind::TwoFilters => "two slicers",
            Kind::BestOf => "top 10 filter",
            Kind::Above => "filter on a measure",
            Kind::Best501 => "table by many values, largest first",
            Kind::Rank => "rank",
            Kind::YearToDate => "year to date",
            Kind::LastYear => "last year",
            Kind::Rolling => "rolling 28 days",
            Kind::Running => "running total",
            Kind::Closing => "last value of the month",
            Kind::Distinct => "distinct count",
            Kind::DistinctBy => "distinct count by a column",
            Kind::DistinctMonth => "distinct count by month",
            Kind::Ratio => "ratio of two sums",
            Kind::Share => "share of the total",
            Kind::Product => "SUMX of a product",
            Kind::Related => "SUMX with RELATED",
            Kind::RowsWhere => "SUMX of a FILTER",
            Kind::RowCase => "SUMX of an IF",
            Kind::PerMember => "average per member",
            Kind::Extremes => "least, largest, average",
            Kind::Middle => "median, percentile",
            Kind::Spread => "standard deviation",
            Kind::Blanks => "blanks counted",
            Kind::Detail => "detail rows",
            Kind::Crossing => "table of columns of many values",
            Kind::Inactive => "inactive relationship",
            Kind::TwoFacts => "two facts",
            Kind::Crossed => "members through both directions",
            Kind::Through => "many to many",
            Kind::Tree => "under a parent",
            Kind::TopRows => "largest rows",
            Kind::TopRowsOf => "largest rows under a slicer",
            Kind::RowsOver => "rows past a number",
            Kind::RankAmong => "rank among some members",
            Kind::Deep => "measures three deep",
            Kind::RunningMonths => "running total by month and its share",
            Kind::Area => "two ranges, a box on a map",
            Kind::Search => "text looked for in an identifier",
            Kind::Dated(d) => d.title(),
        }
    }

    /// Whether only a few models offer it.
    fn special(self) -> bool {
        matches!(
            self,
            Kind::Inactive
                | Kind::TwoFacts
                | Kind::Crossed
                | Kind::Through
                | Kind::Tree
                | Kind::Area
                | Kind::Search
        )
    }

    /// Whether a view has what it reads.
    fn fits(self, v: &View) -> bool {
        let days = v.days.is_some();
        match self {
            Kind::By4 => v.by.len() >= 4,
            Kind::By3 | Kind::Detail => v.by.len() >= 3,
            // drawn apart, two for each model ([`queries`])
            Kind::Crossing | Kind::Dated(_) => false,
            Kind::Between => v.by.iter().any(|f| f.ordered) || days,
            Kind::Contains => v.by.iter().any(|f| f.piece.is_some()),
            Kind::Filled | Kind::Blanks => v.by.iter().any(|f| f.blanks),
            Kind::YearToDate
            | Kind::LastYear
            | Kind::Rolling
            | Kind::Running
            | Kind::Closing
            | Kind::DistinctMonth => days && !(self == Kind::DistinctMonth && v.ids.is_empty()),
            Kind::Distinct | Kind::DistinctBy | Kind::PerMember => !v.ids.is_empty(),
            Kind::Related => !v.prices.is_empty(),
            Kind::Inactive => v.days.as_ref().is_some_and(|d| !d.inactive.is_empty()),
            Kind::TwoFacts => v.other.as_ref().is_some_and(|o| !o.shared.is_empty()),
            Kind::Crossed => v.crossed.is_some(),
            Kind::Through => v.by.iter().any(|f| f.reach == Reach::Many),
            Kind::Tree => v.tree.is_some(),
            Kind::TopRows | Kind::TopRowsOf | Kind::RowsOver => {
                !shown_with(v, 0).is_empty() && v.nums.iter().all(|n| !n.high.is_empty())
            }
            Kind::RunningMonths => days,
            Kind::Area => v.area.is_some(),
            Kind::Search => v.ids.iter().any(|f| f.piece.is_some()),
            _ => v.by.len() >= 2,
        }
    }
}

/// A filter: a place in the view, and the samples it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Where {
    pub on: usize,
    pub from: usize,
    pub to: usize,
}

/// A drawn query; the columns are places in the lists of its view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub kind: Kind,
    pub by: Vec<usize>,
    pub num: usize,
    pub second: usize,
    pub id: usize,
    pub price: usize,
    pub filter: Where,
    pub also: Where,
    /// For [`Kind::Dated`]; `by` then holds the second column, when there is one.
    pub grain: Grain,
}

/// Most groups a query of the bench asks for, as the visuals of a report do.
const MOST_GROUPS: u64 = 400_000;

/// A place among `n`.
fn place(r: &mut Rng, n: usize) -> usize {
    usize::try_from(r.below(n as u64)).unwrap_or(0)
}

/// The places of the fields `of` accepts.
fn places(v: &View, of: impl Fn(&Field) -> bool) -> Vec<usize> {
    let all = v.by.iter().enumerate();
    all.filter(|(_, f)| of(f)).map(|(i, _)| i).collect()
}

/// Rows of a list of the largest.
pub const LARGEST: usize = 100;

/// The columns of the facts a list of rows shows beside the number, four at most: identifiers first, from
/// the place `id` on. Those that are no texts come first: they settle the order of equal numbers.
pub fn shown_with(v: &View, id: usize) -> Vec<&Field> {
    let ids = v
        .ids
        .iter()
        .cycle()
        .skip(id % v.ids.len().max(1))
        .take(v.ids.len().min(3));
    let own = v.by.iter().filter(|f| f.reach == Reach::Fact);
    let mut all: Vec<&Field> = ids.chain(own).take(4).collect();
    all.sort_by_key(|f| is_text(f));
    all
}

fn is_text(f: &Field) -> bool {
    f.samples.first().is_some_and(|s| s.starts_with('"'))
}

/// Queries drawn for each model, and those that cross columns of many values after them.
pub const QUERIES: usize = 28;
pub const CROSSINGS: usize = 2;

/// The queries of the model of a kind, over its `views`: (the place of the view, the query). The
/// first facts get most of them.
pub fn queries(kind: &str, views: &[View], seed: u64) -> Vec<(usize, Ask)> {
    let mut r = Rng::of(seed, &format!("{kind} queries"));
    let others = views.len().saturating_sub(1) * 4;
    let mut all = Vec::with_capacity(QUERIES);
    for (i, v) in views.iter().enumerate() {
        let want = if i == 0 { QUERIES.saturating_sub(others) } else { 4 };
        all.extend(draw(&mut r, v, want).into_iter().map(|a| (i, a)));
    }
    let mut r = Rng::of(seed, &format!("{kind} crossings"));
    if let Some(v) = views.first().filter(|v| v.by.len() >= 3) {
        all.extend((0..CROSSINGS).map(|_| (0, ask(&mut r, v, Kind::Crossing))));
    }
    all
}

/// `want` queries over `v`: those only few models offer first, then every other kind once in an
/// order the seed draws, then again with other columns.
fn draw(r: &mut Rng, v: &View, want: usize) -> Vec<Ask> {
    let fit = |special: bool| -> Vec<Kind> {
        let all = Kind::ALL.iter().copied();
        all.filter(|k| k.special() == special && k.fits(v)).collect()
    };
    let mut asks = Vec::with_capacity(want);
    let mut kinds = fit(true);
    let mut rest = fit(false);
    if kinds.is_empty() && rest.is_empty() {
        return asks;
    }
    while asks.len() < want {
        r.shuffle(&mut rest);
        kinds.extend(&rest);
        for k in kinds.drain(..) {
            if asks.len() < want {
                asks.push(ask(r, v, k));
            }
        }
    }
    asks
}

pub(super) fn ask(r: &mut Rng, v: &View, kind: Kind) -> Ask {
    let choose = |r: &mut Rng, of: &[usize]| of.get(place(r, of.len())).copied();
    let distinct = |i: usize| v.by.get(i).map_or(1, |f| f.distinct);
    // columns a chart or a table groups by, the blanks and the many-to-many ones included
    let few = places(v, |f| f.distinct <= 5_000);
    let few = if few.is_empty() { places(v, |_| true) } else { few };
    let first = match kind {
        Kind::Best501 | Kind::Crossing => {
            let most = v.by.iter().map(|f| f.distinct).max().unwrap_or(1);
            let many = places(v, |f| f.distinct >= most.min(1_000));
            choose(r, &many)
        }
        Kind::Rank | Kind::RankAmong | Kind::BestOf | Kind::Share => {
            let some = places(v, |f| (3..=3_000).contains(&f.distinct));
            choose(r, &some).or_else(|| choose(r, &few))
        }
        Kind::Through => choose(r, &places(v, |f| f.reach == Reach::Many)),
        Kind::TwoFacts => v.other.as_ref().and_then(|o| choose(r, &o.shared)),
        Kind::Detail => choose(r, &places(v, |f| f.reach == Reach::Fact)).or_else(|| choose(r, &few)),
        _ => choose(r, &few),
    };
    let mut by: Vec<usize> = first.into_iter().collect();
    let columns = match kind {
        Kind::By2 | Kind::Totals | Kind::Above => 2,
        Kind::By3 | Kind::Detail => 3,
        Kind::By4 => 4,
        Kind::Crossing => 2 + place(r, 2),
        Kind::Ratio | Kind::Through if r.chance(50) => 2,
        _ => 1,
    };
    let mut groups = by.iter().fold(1, |n: u64, i| n.saturating_mul(distinct(*i)));
    let mut others = places(v, |f| kind != Kind::Detail || f.reach == Reach::Fact);
    r.shuffle(&mut others);
    // the first that fit; when none does, the ones of fewest values
    others.sort_by_key(|i| (groups.saturating_mul(distinct(*i)) > MOST_GROUPS) != (kind == Kind::Crossing));
    for i in others {
        let more = groups.saturating_mul(distinct(i));
        // (the table of a customer's products: few of the pairs its columns could make exist)
        let fits = more <= MOST_GROUPS || by.len() < 2 || kind == Kind::Crossing;
        if by.len() < columns && !by.contains(&i) && fits {
            by.push(i);
            groups = more;
        }
    }
    let filter = |r: &mut Rng, of: &dyn Fn(&Field) -> bool| {
        let able = places(v, |f| of(f) && f.samples.len() > 1);
        let on = choose(r, &able).unwrap_or(0);
        let n = v.by.get(on).map_or(1, |f| f.samples.len()).max(2);
        let from = place(r, n - 1);
        Where {
            on,
            from,
            to: from + 1 + place(r, n - 1 - from),
        }
    };
    // one part in eight of each side of the map
    let side = |r: &mut Rng, on: usize| {
        let from = 2 + place(r, 4);
        Where {
            on,
            from,
            to: from + 1,
        }
    };
    let main = match kind {
        Kind::Between => filter(r, &|f| f.ordered),
        Kind::Contains => filter(r, &|f| f.piece.is_some()),
        Kind::Filled | Kind::Blanks => filter(r, &|f| f.blanks),
        Kind::RowsOver => filter(r, &|f| f.reach == Reach::Fact),
        Kind::Area => side(r, 0),
        _ => filter(r, &|_| true),
    };
    let num = place(r, v.nums.len());
    Ask {
        kind,
        by,
        num,
        second: num + 1 + place(r, v.nums.len().saturating_sub(1)),
        id: match kind {
            Kind::Search => {
                let able = v.ids.iter().enumerate().filter(|(_, f)| f.piece.is_some());
                let able: Vec<usize> = able.map(|(i, _)| i).collect();
                choose(r, &able).unwrap_or(0)
            }
            _ => place(r, v.ids.len()),
        },
        price: place(r, v.prices.len()),
        filter: main,
        also: if kind == Kind::Area {
            side(r, 1)
        } else {
            filter(r, &|f| f.ordered)
        },
        grain: Grain::Day,
    }
}

/// The questions of dates over the first facts of a model with weeks: every measure of [`Dated`] twice,
/// by day, week or month, alone and with a second column.
pub fn dated(kind: &str, views: &[View], seed: u64) -> Vec<(usize, Ask)> {
    let mut r = Rng::of(seed, &format!("{kind} dates"));
    let Some((v, days)) = views.first().and_then(|v| Some((v, v.days.as_ref()?))) else {
        return Vec::new();
    };
    let table = |name: &str| name.split('[').next().map(str::to_string);
    let own = table(&days.date.name);
    // (over few rows, few members for each day: most of the cells would be empty, and the general
    // evaluator visits every row for each)
    let most = if v.rows < FEW_ROWS { 25 } else { 300 };
    let seconds = places(v, |f| {
        (2..=most).contains(&f.distinct) && f.reach != Reach::Many && table(&f.name) != own
    });
    let mut all = Vec::new();
    for turn in 0..2 {
        let first = place(&mut r, 3);
        for (i, d) in Dated::ALL.into_iter().enumerate() {
            let mut a = ask(&mut r, v, Kind::Dated(d));
            a.by.clear();
            if (i + turn) % 2 == 1 && !seconds.is_empty() {
                a.by.extend(seconds.get(place(&mut r, seconds.len())));
            }
            a.grain = match (first + turn + i / 2) % 3 {
                0 => Grain::Day,
                // (the same days of last year or of last month are no whole weeks)
                1 if !matches!(
                    d,
                    Dated::LastYear | Dated::Growth | Dated::MonthBefore | Dated::ToDateGrowth
                ) =>
                {
                    Grain::Week
                }
                1 => Grain::Day,
                _ => Grain::Month,
            };
            all.push((0, a));
        }
    }
    all
}

/// How far `b` is from `a`: their numbers of values first, then where they are.
fn distance(a: &Field, b: &Field) -> f64 {
    let size = |f: &Field| (f.distinct.max(1) as f64).ln();
    let fact = |f: &Field| f.reach == Reach::Fact;
    (size(a) - size(b)).abs() + if fact(a) == fact(b) { 0.0 } else { 0.7 }
}

/// The question `a` asked of `from`, over `to`.
pub fn like(a: &Ask, from: &View, to: &View) -> Ask {
    let near = |f: &Field, taken: &[usize], of: &dyn Fn(&Field) -> bool| {
        let able = places(to, |g| of(g));
        let free = able.iter().copied().filter(|i| !taken.contains(i));
        free.min_by(|a, b| {
            let far = |i: usize| to.by.get(i).map_or(f64::MAX, |g| distance(f, g));
            far(*a).total_cmp(&far(*b))
        })
    };
    let mut by = Vec::new();
    for f in a.by.iter().filter_map(|i| from.by.get(*i)) {
        let fact = |g: &Field| a.kind != Kind::Detail || g.reach == Reach::Fact;
        by.extend(near(f, &by, &fact));
    }
    let filter = |w: Where, of: &dyn Fn(&Field) -> bool| {
        let f = from.by.get(w.on).cloned().unwrap_or_default();
        let on = near(&f, &[], of).unwrap_or(0);
        // the same share of the values
        let n = |v: &View, i: usize| v.by.get(i).map_or(2, |f| f.samples.len()).max(2) - 1;
        let (had, has) = (n(from, w.on), n(to, on));
        let start = (w.from * has / had).min(has - 1);
        Where {
            on,
            from: start,
            to: (w.to * has / had).clamp(start + 1, has),
        }
    };
    Ask {
        kind: a.kind,
        by,
        num: a.num,
        second: a.second,
        id: {
            // the identifier with about as many values
            let f = from.ids.get(a.id % from.ids.len().max(1));
            let ids = to.ids.iter().enumerate();
            ids.min_by(|(_, x), (_, y)| {
                let far = |g: &Field| f.map_or(0.0, |f| distance(f, g));
                far(x).total_cmp(&far(y))
            })
            .map_or(0, |(i, _)| i)
        },
        price: a.price,
        filter: match a.kind {
            Kind::Area => a.filter,
            Kind::RowsOver => filter(a.filter, &|f| f.reach == Reach::Fact),
            Kind::Between => filter(a.filter, &|f| f.ordered),
            Kind::Contains => filter(a.filter, &|f| f.piece.is_some()),
            _ => filter(a.filter, &|_| true),
        },
        also: if a.kind == Kind::Area {
            a.also
        } else {
            filter(a.also, &|f| f.ordered)
        },
        grain: a.grain,
    }
}

/// The rows of facts the answer is made from.
pub fn rows_read(a: &Ask, v: &View) -> u64 {
    match (&v.other, a.kind) {
        (Some(o), Kind::TwoFacts) => v.rows.saturating_add(o.rows),
        _ => v.rows,
    }
}

/// The DAX of a filter table over `f`.
pub(super) fn table_of(kind: Kind, w: Where, f: &Field) -> String {
    let name = &f.name;
    let at = |i: usize| f.samples.get(i).map_or("BLANK()", String::as_str);
    let where_ = |test: String| format!("FILTER(KEEPFILTERS(VALUES({name})), {test})");
    match kind {
        Kind::Between | Kind::Area => where_(format!("AND({name} >= {}, {name} < {})", at(w.from), at(w.to))),
        Kind::Contains | Kind::Search => where_(format!(
            "SEARCH(\"{}\", {name}, 1, 0) >= 1",
            f.piece.as_deref().unwrap_or("1")
        )),
        Kind::Without => where_(format!("NOT({name} IN {{{}, {}}})", at(w.from), at(w.to))),
        Kind::Filled => where_(format!("NOT(ISBLANK({name}))")),
        _ => format!("TREATAS({{{}, {}}}, {name})", at(w.from), at(w.to)),
    }
}

/// The rows a combination must pass for [`Kind::Above`]: what one has on average, over both columns.
pub fn least_rows(a: &Ask, v: &View) -> u64 {
    let distinct = |i: &usize| v.by.get(*i).map_or(1, |f| f.distinct.max(1));
    let groups = a.by.iter().take(2).map(distinct);
    let groups = groups.fold(1u64, u64::saturating_mul).clamp(1, v.rows.max(1));
    v.rows / groups
}

/// The DAX of a list of rows of the facts.
fn rows_text(a: &Ask, v: &View, num: &Num) -> String {
    let (fact, x) = (&v.fact, &num.column);
    let no_field = Field::default();
    let on = v.by.get(a.filter.on).unwrap_or(&no_field);
    let at = |i: usize| on.samples.get(i).map_or("BLANK()", String::as_str);
    let some = format!("{} IN {{{}, {}}}", on.name, at(a.filter.from), at(a.filter.to));
    let (rows, count) = match a.kind {
        Kind::TopRowsOf => (format!("CALCULATETABLE({fact}, {some})"), LARGEST),
        Kind::RowsOver => {
            let slicer = if on.reach == Reach::Fact {
                format!(" && {some}")
            } else {
                String::new()
            };
            (format!("FILTER({fact}, {x} >= {}{slicer})", num.high), 502)
        }
        _ => (fact.clone(), LARGEST),
    };
    let shown = shown_with(v, a.id);
    let columns = shown
        .iter()
        .enumerate()
        .map(|(i, f)| format!("\"g{i}\", {}, ", f.name));
    let columns: String = columns.collect();
    let order = |between: &str| {
        let keys = (0..shown.len()).map(|i| format!(", [g{i}]{between}ASC"));
        format!("[a0]{between}DESC{}", keys.collect::<String>())
    };
    format!(
        "EVALUATE TOPN({count}, SELECTCOLUMNS({rows}, {columns}\"a0\", {x}), {}) ORDER BY {}",
        order(", "),
        order(" ")
    )
}

/// The DAX of a query, as a visual sends it: its filters as tables, one `SUMMARIZECOLUMNS`, the
/// first 502 rows in order.
pub fn text(a: &Ask, v: &View) -> String {
    let fact = &v.fact;
    let nums = v.nums.len().max(1);
    let none = Num::default();
    let num = v.nums.get(a.num % nums).unwrap_or(&none);
    let second = v.nums.get(a.second % nums).unwrap_or(num);
    let no_field = Field::default();
    let id = v.ids.get(a.id % v.ids.len().max(1)).unwrap_or(&no_field);
    let field = |i: usize| v.by.get(i).unwrap_or(&no_field);
    let mut by: Vec<&str> = a.by.iter().map(|i| field(*i).name.as_str()).collect();
    let first = by.first().copied().unwrap_or("");
    if matches!(a.kind, Kind::TopRows | Kind::TopRowsOf | Kind::RowsOver) {
        return rows_text(a, v, num);
    }
    let sum = num.sum();
    let (x, y) = (&num.column, &second.column);
    let no_days = Days::default();
    let days = v.days.as_ref().unwrap_or(&no_days);
    let date = &days.date.name;
    let rows = format!("COUNTROWS({fact})");
    let mut defined: Vec<String> = Vec::new();
    let mut values: Vec<String> = vec![sum.clone()];
    let mut measures = String::new();
    match a.kind {
        Kind::Card => {
            by.clear();
            values.extend([format!("AVERAGE({y})"), rows]);
        }
        Kind::By1 | Kind::Best501 => values.push(rows),
        Kind::By2 | Kind::By3 | Kind::By4 | Kind::Crossing | Kind::Totals | Kind::Through => {}
        Kind::List | Kind::Between | Kind::Contains | Kind::Without | Kind::Filled => {
            defined.push(table_of(a.kind, a.filter, field(a.filter.on)));
        }
        Kind::TwoFilters => {
            defined.push(table_of(Kind::List, a.filter, field(a.filter.on)));
            if a.also.on != a.filter.on {
                defined.push(table_of(Kind::Between, a.also, field(a.also.on)));
            }
        }
        Kind::BestOf => {
            defined.push(format!(
                "TREATAS(SELECTCOLUMNS(TOPN(10, SUMMARIZECOLUMNS({first}, \"v\", {sum}), [v], DESC, {first}, \
                 ASC), \"k\", {first}), {first})"
            ));
            if let Some(month) = v.days.as_ref().map(|d| d.month.name.as_str()) {
                by.push(month);
                by.dedup();
            }
        }
        Kind::Above => {
            // the filter of a visual that a measure filters
            defined.push(format!(
                "FILTER(KEEPFILTERS(SUMMARIZECOLUMNS({}, \"v\", {rows})), [v] > {})",
                by.join(", "),
                least_rows(a, v)
            ));
        }
        Kind::Rank => values.push(format!("RANKX(ALLSELECTED({first}), CALCULATE({sum}))")),
        Kind::YearToDate => {
            by = vec![days.month.name.as_str()];
            values.push(format!("TOTALYTD({sum}, {date})"));
        }
        Kind::LastYear => {
            let yearly = a.second.is_multiple_of(2);
            by = vec![if yearly { &days.year } else { &days.month }.name.as_str()];
            values.push(format!("CALCULATE({sum}, SAMEPERIODLASTYEAR({date}))"));
        }
        Kind::Rolling => {
            by = vec![date.as_str()];
            values.push(format!(
                "CALCULATE({sum}, DATESINPERIOD({date}, MAX({date}), -28, DAY))"
            ));
        }
        Kind::Running => {
            by = vec![date.as_str()];
            values.push(format!(
                "CALCULATE({sum}, FILTER(ALLSELECTED({date}), {date} <= MAX({date})))"
            ));
        }
        Kind::Closing => {
            by = vec![days.month.name.as_str()];
            values = vec![format!(
                "CALCULATE({sum}, LASTNONBLANK({date}, CALCULATE({rows})))"
            )];
        }
        Kind::Distinct => {
            by.clear();
            values = vec![format!("DISTINCTCOUNT({})", id.name)];
        }
        Kind::DistinctBy => values = vec![format!("DISTINCTCOUNT({})", id.name)],
        Kind::DistinctMonth => {
            by = vec![days.month.name.as_str()];
            values = vec![format!("DISTINCTCOUNT({})", id.name)];
        }
        Kind::Ratio => values = vec![format!("DIVIDE({sum}, {})", second.sum())],
        Kind::Share => values.push(format!("DIVIDE({sum}, CALCULATE({sum}, ALLSELECTED({first})))")),
        Kind::Product => values = vec![format!("SUMX({fact}, {x} * {y})")],
        Kind::Related => {
            let price = v.prices.get(a.price % v.prices.len().max(1));
            let price = price.map_or("", String::as_str);
            values = vec![format!("SUMX({fact}, {x} * RELATED({price}))")];
        }
        Kind::RowsWhere => {
            values = vec![format!("SUMX(FILTER({fact}, {y} > {}), {x})", second.middle)];
        }
        Kind::RowCase => {
            values = vec![format!("SUMX({fact}, IF({y} > {}, {x}, 0))", second.middle)];
        }
        Kind::PerMember => {
            values = vec![format!("AVERAGEX(VALUES({}), CALCULATE({sum}))", id.name)];
        }
        Kind::Extremes => {
            values = vec![format!("MIN({x})"), format!("MAX({x})"), format!("AVERAGE({x})")];
        }
        Kind::Middle => values = vec![format!("MEDIAN({x})"), format!("PERCENTILE.INC({x}, 0.9)")],
        Kind::Spread => values = vec![format!("STDEV.P({x})")],
        Kind::Blanks => {
            let on = field(a.filter.on);
            values = vec![if on.reach == Reach::Fact {
                format!("COUNTBLANK({})", on.name)
            } else {
                format!("CALCULATE({rows}, ISBLANK({}))", on.name)
            }];
        }
        Kind::Detail => values.clear(),
        Kind::Inactive => {
            by = vec![days.month.name.as_str()];
            values.push(match days.inactive.get(a.second % days.inactive.len().max(1)) {
                Some(c) => format!("CALCULATE({sum}, USERELATIONSHIP({c}, {date}))"),
                None => second.sum(),
            });
        }
        Kind::Dated(d) => {
            let grain = match a.grain {
                Grain::Day => &days.date,
                Grain::Week if !days.week.name.is_empty() => &days.week,
                Grain::Week | Grain::Month => &days.month,
            };
            by.insert(0, grain.name.as_str());
            values.push(d.text(&sum, date, &rows));
        }
        Kind::TwoFacts => values.extend(v.other.as_ref().map(|o| o.sum.clone())),
        Kind::Crossed => {
            if let Some(c) = &v.crossed {
                by = vec![c.by.name.as_str()];
                values = vec![c.count.clone()];
            }
        }
        Kind::Tree => {
            if let Some(t) = &v.tree {
                values.push(format!("CALCULATE({sum}, FILTER({}, {}))", t.table, t.condition));
            }
        }
        // answered above
        Kind::TopRows | Kind::TopRowsOf | Kind::RowsOver => {}
        Kind::RankAmong => {
            let least = least_rows(a, v);
            values = vec![
                format!("AVERAGE({x})"),
                format!(
                    "IF({rows} > {least}, RANKX(FILTER(ALLSELECTED({first}), CALCULATE({rows}) > {least}), \
                     CALCULATE(AVERAGE({x}))))"
                ),
            ];
        }
        Kind::Deep => {
            measures = format!(
                "MEASURE {fact}[Own mean] = DIVIDE({sum}, {rows}) \
                 MEASURE {fact}[Mean of all] = CALCULATE([Own mean], ALLSELECTED({first})) \
                 MEASURE {fact}[Beside all] = VAR __all = [Mean of all] RETURN \
                 IF(NOT ISBLANK([Own mean]), DIVIDE([Own mean] - __all, __all)) "
            );
            values = vec!["[Own mean]".into(), "[Beside all]".into()];
        }
        Kind::RunningMonths => {
            by = vec![days.month.name.as_str()];
            let table = date.split('[').next().unwrap_or("");
            let so_far = format!(
                "VAR __last = MAX({date}) RETURN CALCULATE({sum}, FILTER(ALL({table}), {date} <= __last))"
            );
            measures = format!(
                "MEASURE {fact}[So far] = {so_far} \
                 MEASURE {fact}[Of the whole] = DIVIDE([So far], CALCULATE({sum}, ALL({table}))) "
            );
            values.extend(["[So far]".into(), "[Of the whole]".into()]);
        }
        Kind::Area => {
            if let Some((one, other)) = &v.area {
                defined.push(table_of(a.kind, a.filter, one));
                defined.push(table_of(a.kind, a.also, other));
            }
            values.push(rows);
        }
        Kind::Search => {
            defined.push(table_of(a.kind, a.filter, id));
            values.push(rows);
        }
    }

    let mut q = if defined.is_empty() && measures.is_empty() {
        String::new()
    } else {
        format!("DEFINE {measures}")
    };
    for (i, f) in defined.iter().enumerate() {
        q += &format!("VAR __F{i} = {f} ");
    }
    let mut args: Vec<String> = Vec::new();
    let (mut order, mut last) = (Vec::new(), Vec::new());
    if a.kind == Kind::Totals {
        let levels: Vec<String> = by
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c}, \"T{i}\""))
            .collect();
        args.push(format!("ROLLUPADDISSUBTOTAL({})", levels.join(", ")));
        for (i, c) in by.iter().enumerate() {
            order.extend([(format!("[T{i}]"), "DESC"), ((*c).to_string(), "ASC")]);
        }
    } else {
        args.extend(by.iter().map(|c| (*c).to_string()));
        last.extend(by.iter().map(|c| ((*c).to_string(), "ASC")));
        if matches!(a.kind, Kind::Best501 | Kind::Rank | Kind::Through) {
            order.push(("[a0]".to_string(), "DESC"));
        }
        order.append(&mut last);
    }
    args.extend((0..defined.len()).map(|i| format!("__F{i}")));
    args.extend(values.iter().enumerate().map(|(i, e)| format!("\"a{i}\", {e}")));
    let table = format!("SUMMARIZECOLUMNS({})", args.join(", "));
    if order.is_empty() {
        return format!("{q}EVALUATE {table}");
    }
    let keys = |between: &str| {
        let all: Vec<String> = order
            .iter()
            .map(|(c, way)| format!("{c}{between}{way}"))
            .collect();
        all.join(", ")
    };
    format!(
        "{q}EVALUATE TOPN(502, {table}, {}) ORDER BY {}",
        keys(", "),
        keys(" ")
    )
}
