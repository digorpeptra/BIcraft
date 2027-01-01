//! Questions composed at random (gap G870): not forms drawn from a list ([`super::asks`], [`super::forms`]), but
//! pieces put together, so that what a seed asks was asked by none before it. A question has columns to group by,
//! as they are or made in the query, values, filters, then an order and a limit; each piece may hold others.
//! [`draw`] composes one over a [`Ground`], what a model offers, and [`text`] writes it as DAX, the way somebody
//! who writes measures and queries would; its SQL is written from the same pieces (`compose_sql.rs`).
//!
//! What is composed has to mean the same on both sides. The rules that see to it are in [`kind_of`] and
//! [`sound`], and a composition that breaks one is drawn again: no question is taken out by hand.
//!
//! The mix (how often a piece is drawn) is explained in oracles/open-bench/COMPOSED.md.
//!
//! Role: create query (test)

use super::forms::Cut;
use super::models::Rng;

/// What a column holds, or what an expression gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Whole,
    /// A decimal number of four exact digits.
    Fixed,
    Real,
    Text,
    Day,
    Moment,
    Flag,
}

impl Ty {
    pub fn number(self) -> bool {
        matches!(self, Ty::Whole | Ty::Fixed | Ty::Real)
    }
}

/// A value of a column.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub dax: String,
    pub sql: String,
    /// The number it is; past zero for what is no number.
    pub value: f64,
}

/// A column of the facts or of a table around them.
#[derive(Debug, Clone)]
pub struct Col {
    pub dax: String,
    pub sql: String,
    /// Its table, a place in [`Ground::tables`]: 0 is the facts.
    pub table: usize,
    pub ty: Ty,
    pub distinct: u64,
    /// Some of its own values are blank.
    pub blank: bool,
    pub samples: Vec<Sample>,
    /// The samples grow.
    pub ordered: bool,
    /// Letters some of its texts hold.
    pub piece: Option<String>,
    /// What can be made of its texts.
    pub cuts: Vec<Cut>,
    /// The range of its numbers, and how many decimals the fixed ones have.
    pub low: f64,
    pub high: f64,
    pub decimals: u8,
    /// Its moments have fractions of a second: the parts of its time are not asked, as before it was settled that they are cut
    /// (gap G871), so that a seed keeps its questions.
    pub fractions: bool,
}

/// A column of the facts that is added up.
#[derive(Debug, Clone)]
pub struct Number {
    pub column: usize,
    /// The model's measure that adds it up.
    pub measure: Option<String>,
    /// The column, in SQL, whose value takes the row out of that measure.
    pub mark: Option<String>,
}

/// The relationship by which a table filters the facts, or a table nearer to them.
#[derive(Debug, Clone, PartialEq)]
pub struct Hop {
    pub parent: usize,
    pub from: String,
    pub to: String,
    /// Every row of the parent has its row.
    pub whole: bool,
}

#[derive(Debug, Clone)]
pub struct Around {
    pub dax: String,
    pub sql: String,
    /// None for the facts.
    pub hop: Option<Hop>,
}

/// The calendar's columns: the day, the year and the month (`202403`).
#[derive(Debug, Clone, Copy)]
pub struct Calendar {
    pub date: usize,
    pub year: usize,
    pub month: usize,
}

/// What questions over one table of facts may read.
#[derive(Debug, Clone, Default)]
pub struct Ground {
    pub rows: u64,
    pub tables: Vec<Around>,
    pub columns: Vec<Col>,
    /// Places in `columns`: those to group and filter by, those with many values, days and moments, the numbers
    /// of the tables around.
    pub by: Vec<usize>,
    pub ids: Vec<usize>,
    pub times: Vec<usize>,
    pub prices: Vec<usize>,
    pub nums: Vec<Number>,
    pub calendar: Option<Calendar>,
}

impl Ground {
    pub fn col(&self, i: usize) -> Result<&Col, String> {
        self.columns.get(i).ok_or_else(|| format!("no column {i}"))
    }

    pub fn table(&self, i: usize) -> Result<&Around, String> {
        self.tables.get(i).ok_or_else(|| format!("no table {i}"))
    }

    pub fn fact(&self) -> &str {
        self.tables.first().map_or("", |t| t.dax.as_str())
    }

    /// Whether some row of the facts has no value of the column: blank, or its table has no row for it.
    pub fn may_miss(&self, i: usize) -> bool {
        let Ok(c) = self.col(i) else {
            return true;
        };
        let (mut at, mut missing) = (c.table, c.blank);
        while let Some(hop) = self.tables.get(at).and_then(|t| t.hop.as_ref()) {
            missing |= !hop.whole;
            at = hop.parent;
        }
        missing
    }

    fn of_calendar(&self, i: usize) -> bool {
        let table = |c: usize| self.columns.get(c).map(|c| c.table);
        self.calendar.is_some_and(|c| table(c.date) == table(i))
    }
}

/// A piece of a day or of a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Year,
    Quarter,
    Month,
    Day,
    Hour,
    Minute,
}

impl Part {
    pub const fn name(self) -> &'static str {
        match self {
            Part::Year => "YEAR",
            Part::Quarter => "QUARTER",
            Part::Month => "MONTH",
            Part::Day => "DAY",
            Part::Hour => "HOUR",
            Part::Minute => "MINUTE",
        }
    }
}

/// What a column to group by is made of.
#[derive(Debug, Clone, PartialEq)]
pub enum Making {
    Cut(Cut),
    Part(Part),
    /// Low, middle, high: the two bounds.
    Bands(Sample, Sample),
    /// So many wide each.
    Steps(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Plain(usize),
    Made(usize, Making),
}

impl Key {
    pub fn column(&self) -> usize {
        match self {
            Key::Plain(c) | Key::Made(c, _) => *c,
        }
    }
}

/// A condition on one column; the numbers are places among its samples.
#[derive(Debug, Clone, PartialEq)]
pub enum Test {
    In(usize, Vec<usize>),
    NotIn(usize, Vec<usize>),
    /// From one sample up to another, that one left out.
    Range(usize, usize, usize),
    Over(usize, usize),
    Under(usize, usize),
    Holds(usize),
    Lacks(usize),
    /// Its first letters are those of a sample.
    Starts(usize, usize),
    Filled(usize),
}

impl Test {
    pub fn column(&self) -> usize {
        match self {
            Test::In(c, _)
            | Test::NotIn(c, _)
            | Test::Range(c, ..)
            | Test::Over(c, _)
            | Test::Under(c, _)
            | Test::Holds(c)
            | Test::Lacks(c)
            | Test::Starts(c, _)
            | Test::Filled(c) => *c,
        }
    }

    /// Whether a blank passes: it compares as zero, before every day, and as an empty text.
    pub fn blank_passes(&self, g: &Ground) -> bool {
        let value = |c: usize, i: usize| {
            let col = g.columns.get(c);
            col.and_then(|c| c.samples.get(i)).map_or(0.0, |s| s.value)
        };
        match self {
            Test::NotIn(..) | Test::Lacks(_) => true,
            Test::In(..) | Test::Holds(_) | Test::Starts(..) | Test::Filled(_) => false,
            Test::Range(c, a, b) => value(*c, *a) <= 0.0 && value(*c, *b) > 0.0,
            Test::Over(c, a) => value(*c, *a) < 0.0,
            Test::Under(c, a) => value(*c, *a) > 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

/// What an iterator over the facts computes on each row.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Column(usize),
    /// A whole number, or one with one decimal, as both languages write it.
    Number(&'static str),
    Op(Op, Box<Expr>, Box<Expr>),
    Case(Test, Box<Expr>, Option<Box<Expr>>),
    Abs(Box<Expr>),
}

/// A value of the rows of a group.
#[derive(Debug, Clone, PartialEq)]
pub enum Agg {
    /// A place in [`Ground::nums`].
    Sum(usize),
    Rows,
    Mean(usize),
    Least(usize),
    Most(usize),
    /// How many values a column has.
    Kinds(usize),
    SumOf(Expr),
    MeanOf(Expr),
    /// The rows under conditions alone; whether they add to the filters of the same columns.
    Where(Box<Agg>, Vec<Test>, bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folding {
    Mean,
    Least,
    Most,
    /// How many members are over so much, or their sum.
    CountOver(u64),
    SumOver(u64),
}

/// A value for each member of a column, then one of them all.
#[derive(Debug, Clone, PartialEq)]
pub struct Fold {
    pub how: Folding,
    pub member: usize,
    pub of: Agg,
    /// The members are those of the rows (`SUMMARIZE`), not of the column (`VALUES`).
    pub by_rows: bool,
}

/// What stands beside the value of the year before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Before {
    Plain,
    Change,
    Growth,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Agg(Agg),
    Fold(Fold),
    /// The share of the total over some of the keys (all of them: of everything shown).
    Share(Agg, Vec<usize>),
    /// The difference from that total.
    Beside(Agg, Vec<usize>),
    /// The rank among the members of the last key, within the others.
    Rank(Agg),
    LastYear(Agg, Before),
    ToDate(Agg),
    Op(Op, Box<Value>, Box<Value>),
    /// Nothing where the first is not over so much.
    If(Box<Value>, u64, Box<Value>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Slicer {
    Test(Test),
    Either(Test, Test),
    /// Members whose own value over all the facts is over so much, or is not.
    Over(usize, Agg, u64, bool),
    /// The first members by that value.
    Best(usize, Agg, u64),
}

/// A composed question.
#[derive(Debug, Clone, PartialEq)]
pub struct Composed {
    pub keys: Vec<Key>,
    pub values: Vec<Value>,
    pub slicers: Vec<Slicer>,
    /// The groups whose value at a place is over so much.
    pub kept: Option<(usize, u64)>,
    /// By its first value, the largest first; else by its keys.
    pub largest: bool,
    pub limit: u64,
    /// The keys made are grouped again by `GROUPBY`, not columns of the query.
    pub regrouped: bool,
    /// Its aggregates are measures with names.
    pub named: bool,
}

// ---------------------------------------------------------------------------------------------
// what a piece gives
// ---------------------------------------------------------------------------------------------

/// The type of a value, and what the rules need to know of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Kind {
    pub ty: Ty,
    /// It may be blank.
    pub blank: bool,
    pub low: f64,
    pub high: f64,
    pub decimals: u8,
    /// Rounded to four decimals: an exact half goes one way or the other, so nothing is made from it.
    pub rounded: bool,
    /// Fixed decimals on some rows and whole numbers on others: whether their average is rounded is not written
    /// anywhere we know, so it is not asked.
    pub mixed: bool,
}

impl Kind {
    fn new(ty: Ty, blank: bool, low: f64, high: f64) -> Kind {
        Kind {
            ty,
            blank,
            low,
            high,
            decimals: 0,
            rounded: false,
            mixed: false,
        }
    }

    /// The type of an average of such values: a fixed decimal stays one, rounded.
    fn averaged(self) -> Result<Kind, String> {
        if self.rounded || self.mixed {
            return Err("an average of rounded numbers, or of two types".into());
        }
        let fixed = self.ty == Ty::Fixed;
        Ok(Kind {
            ty: if fixed { Ty::Fixed } else { Ty::Real },
            rounded: fixed,
            decimals: 0,
            ..self
        })
    }

    fn most(&self) -> f64 {
        self.low.abs().max(self.high.abs())
    }
}

/// The largest number a sum of whole numbers may reach, and a fixed decimal of a row.
const MOST_WHOLE: f64 = 4e18;
const MOST_FIXED: f64 = 4e14;
/// That of a sum of fixed decimals, a thousand times what the type holds in Power BI: the total is the true one there, as in a
/// decimal of 38 digits (docs/formats/dax-functions.md, "Past the largest amount").
const MOST_FIXED_SUM: f64 = 9e17;

/// The kind of `a op b`: the types DAX gives (its page on operators and types,
/// <https://learn.microsoft.com/en-us/dax/data-types-dax>), refused where two engines could round otherwise.
pub fn kind_of(op: Op, a: &Kind, b: &Kind) -> Result<Kind, String> {
    if a.rounded || b.rounded {
        return Err("made from a rounded number".into());
    }
    let either = |t: Ty| a.ty == t || b.ty == t;
    let ends = |f: fn(f64, f64) -> f64| {
        let all = [
            f(a.low, b.low),
            f(a.low, b.high),
            f(a.high, b.low),
            f(a.high, b.high),
        ];
        let low = all.iter().copied().fold(f64::INFINITY, f64::min);
        (low, all.iter().copied().fold(f64::NEG_INFINITY, f64::max))
    };
    let mut decimals = 0;
    let (ty, (mut low, mut high), blank) = match op {
        Op::Add | Op::Sub => {
            decimals = a.decimals.max(b.decimals);
            let ty = match (either(Ty::Real), either(Ty::Fixed)) {
                (true, _) => Ty::Real,
                (_, true) => Ty::Fixed,
                _ => Ty::Whole,
            };
            let range = if op == Op::Add {
                ends(|x, y| x + y)
            } else {
                ends(|x, y| x - y)
            };
            (ty, range, a.blank && b.blank)
        }
        Op::Mul => {
            let ty = match (a.ty, b.ty) {
                (Ty::Fixed, Ty::Fixed) => Ty::Real,
                (Ty::Fixed, Ty::Real) | (Ty::Real, Ty::Fixed) => {
                    // (a number of one decimal says so; any other real number has more than can be kept)
                    decimals = a.decimals.saturating_add(b.decimals);
                    let real = if a.ty == Ty::Real { a } else { b };
                    if real.decimals == 0 || decimals > 4 {
                        return Err("a product that is rounded on each row".into());
                    }
                    Ty::Fixed
                }
                (Ty::Whole, Ty::Whole) => Ty::Whole,
                (Ty::Fixed, _) | (_, Ty::Fixed) => {
                    decimals = a.decimals.max(b.decimals);
                    Ty::Fixed
                }
                _ => Ty::Real,
            };
            (ty, ends(|x, y| x * y), a.blank || b.blank)
        }
        Op::Div => {
            if b.ty == Ty::Real && b.low < 0.0 {
                // (a sum of both signs may be nothing but the rounding of its terms)
                return Err("over a real number of both signs".into());
            }
            let ty = if a.ty == Ty::Fixed && b.ty != Ty::Fixed {
                Ty::Fixed
            } else {
                Ty::Real
            };
            (ty, (-a.most(), a.most()), true)
        }
    };
    let mixed = a.mixed || b.mixed;
    if mixed && op == Op::Div {
        return Err("a ratio of two types".into());
    }
    if low == high {
        (low, high) = (low - 1.0, high + 1.0);
    }
    Ok(Kind {
        ty,
        blank,
        low,
        high,
        decimals,
        rounded: op == Op::Div && ty == Ty::Fixed,
        mixed,
    })
}

impl Expr {
    pub fn kind(&self, g: &Ground) -> Result<Kind, String> {
        match self {
            Expr::Column(c) => {
                let col = g.col(*c)?;
                if !col.ty.number() {
                    return Err("no number".into());
                }
                Ok(Kind {
                    decimals: if col.ty == Ty::Fixed { col.decimals } else { 0 },
                    ..Kind::new(col.ty, g.may_miss(*c), col.low, col.high)
                })
            }
            Expr::Number(n) => {
                let x: f64 = n.parse().map_err(|_| format!("{n}: no number"))?;
                let tenths = n.contains('.');
                Ok(Kind {
                    decimals: u8::from(tenths),
                    ..Kind::new(if tenths { Ty::Real } else { Ty::Whole }, false, x, x)
                })
            }
            Expr::Op(op, a, b) => {
                let k = kind_of(*op, &a.kind(g)?, &b.kind(g)?)?;
                if k.rounded {
                    return Err("rounded on each row".into());
                }
                if k.ty != Ty::Real && k.most() > MOST_FIXED {
                    return Err("a product past what is exact".into());
                }
                if a.columns().iter().any(|c| b.columns().contains(c)) {
                    return Err("a column with itself".into());
                }
                Ok(k)
            }
            Expr::Case(_, a, b) => {
                let a = a.kind(g)?;
                let Some(b) = b else {
                    return Ok(Kind { blank: true, ..a });
                };
                let zero = matches!(**b, Expr::Number(_));
                let b = b.kind(g)?;
                if a.ty != b.ty && !(zero && b.ty == Ty::Whole) {
                    return Err("a choice between two types".into());
                }
                Ok(Kind {
                    mixed: a.mixed || b.mixed || a.ty == Ty::Fixed && b.ty != Ty::Fixed,
                    blank: a.blank || b.blank,
                    low: a.low.min(b.low),
                    high: a.high.max(b.high),
                    decimals: a.decimals.max(b.decimals),
                    ..a
                })
            }
            Expr::Abs(a) => {
                let a = a.kind(g)?;
                Ok(Kind {
                    low: 0.0,
                    high: a.most(),
                    ..a
                })
            }
        }
    }

    pub fn columns(&self) -> Vec<usize> {
        match self {
            Expr::Column(c) => vec![*c],
            Expr::Number(_) => Vec::new(),
            Expr::Op(_, a, b) => [a.columns(), b.columns()].concat(),
            Expr::Case(t, a, b) => {
                let mut all = vec![t.column()];
                all.extend(a.columns());
                all.extend(b.iter().flat_map(|b| b.columns()));
                all
            }
            Expr::Abs(a) => a.columns(),
        }
    }

    pub fn depth(&self) -> usize {
        match self {
            Expr::Column(_) | Expr::Number(_) => 0,
            Expr::Op(_, a, b) => 1 + a.depth().max(b.depth()),
            Expr::Case(_, a, b) => 1 + a.depth().max(b.as_ref().map_or(0, |b| b.depth())),
            Expr::Abs(a) => 1 + a.depth(),
        }
    }
}

impl Agg {
    /// The kind of the value over the rows of a group, `one` when there may be no row at all.
    pub fn kind(&self, g: &Ground, one: bool) -> Result<Kind, String> {
        let rows = g.rows as f64;
        let sum = |k: Kind| {
            let most = k.most() * rows;
            if (k.ty == Ty::Whole && most > MOST_WHOLE) || (k.ty == Ty::Fixed && most > MOST_FIXED_SUM) {
                return Err("a sum past what its type holds".to_string());
            }
            Ok(Kind {
                low: if k.low < 0.0 { -most } else { 0.0 },
                high: most,
                blank: k.blank || one,
                ..k
            })
        };
        let mean = |k: Kind| {
            let blank = k.blank || one;
            k.averaged().map(|k| Kind { blank, ..k })
        };
        match self {
            Agg::Sum(n) => {
                let num = g.nums.get(*n).ok_or("no such number")?;
                let k = Expr::Column(num.column).kind(g)?;
                sum(Kind {
                    blank: k.blank || num.mark.is_some(),
                    ..k
                })
            }
            Agg::Rows => Ok(Kind::new(Ty::Whole, one, 0.0, rows)),
            Agg::Mean(c) => mean(Expr::Column(*c).kind(g)?),
            Agg::Least(c) | Agg::Most(c) => {
                let k = Expr::Column(*c).kind(g)?;
                Ok(Kind {
                    blank: k.blank || one,
                    ..k
                })
            }
            Agg::Kinds(c) => Ok(Kind::new(Ty::Whole, one, 0.0, g.col(*c)?.distinct as f64)),
            Agg::SumOf(e) => sum(e.kind(g)?),
            Agg::MeanOf(e) => mean(e.kind(g)?),
            Agg::Where(a, ..) => {
                let k = a.kind(g, one)?;
                Ok(Kind { blank: true, ..k })
            }
        }
    }

    /// The columns read besides the keys: those of the conditions too.
    pub fn columns(&self, g: &Ground) -> Vec<usize> {
        match self {
            Agg::Sum(n) => g.nums.get(*n).map(|n| n.column).into_iter().collect(),
            Agg::Rows => Vec::new(),
            Agg::Mean(c) | Agg::Least(c) | Agg::Most(c) | Agg::Kinds(c) => vec![*c],
            Agg::SumOf(e) | Agg::MeanOf(e) => e.columns(),
            Agg::Where(a, tests, _) => {
                let mut all = a.columns(g);
                all.extend(tests.iter().map(Test::column));
                all
            }
        }
    }

    /// The parts of its groups add up to the whole.
    pub fn adds_up(&self) -> bool {
        match self {
            Agg::Sum(_) | Agg::Rows | Agg::SumOf(_) => true,
            Agg::Where(a, ..) => a.adds_up(),
            _ => false,
        }
    }

    /// Two groups of the same rows give the same number to every engine: what a rank or a first member needs.
    fn exact(&self, g: &Ground) -> bool {
        let real = |c: usize| g.columns.get(c).is_none_or(|c| c.ty == Ty::Real);
        match self {
            Agg::Rows | Agg::Kinds(_) | Agg::Least(_) | Agg::Most(_) => true,
            Agg::Sum(n) => g.nums.get(*n).is_some_and(|n| !real(n.column)),
            Agg::SumOf(e) => e.kind(g).is_ok_and(|k| k.ty != Ty::Real),
            Agg::Mean(_) | Agg::MeanOf(_) => false,
            Agg::Where(a, ..) => a.exact(g),
        }
    }

    /// A number about what a group of so many rows gives, to compare it with.
    fn typical(&self, g: &Ground, rows: f64) -> f64 {
        let middle = |c: usize| {
            let col = g.columns.get(c);
            let sample = col.and_then(|c| c.samples.get(c.samples.len() / 2));
            sample.map_or(1.0, |s| s.value.abs())
        };
        match self {
            Agg::Sum(n) => g.nums.get(*n).map_or(1.0, |n| middle(n.column)) * rows,
            Agg::Rows => rows,
            Agg::Mean(c) | Agg::Least(c) | Agg::Most(c) => middle(*c),
            Agg::Kinds(c) => g.columns.get(*c).map_or(1.0, |c| c.distinct as f64).min(rows) / 2.0,
            Agg::SumOf(e) => e.kind(g).map_or(1.0, |k| k.high.abs() / 8.0) * rows,
            Agg::MeanOf(e) => e.kind(g).map_or(1.0, |k| k.high.abs() / 8.0),
            Agg::Where(a, ..) => a.typical(g, rows / 4.0),
        }
    }
}

impl Value {
    pub fn kind(&self, g: &Ground, one: bool) -> Result<Kind, String> {
        let real = |k: Kind| Kind {
            ty: Ty::Real,
            blank: true,
            ..k
        };
        match self {
            Value::Agg(a) => a.kind(g, one),
            Value::Fold(f) => {
                let k = f.of.kind(g, false)?;
                if k.rounded {
                    return Err("made from a rounded number".into());
                }
                Ok(match f.how {
                    Folding::Mean => Kind {
                        blank: true,
                        ..k.averaged()?
                    },
                    Folding::Least | Folding::Most | Folding::SumOver(_) => Kind { blank: true, ..k },
                    Folding::CountOver(_) => Kind::new(Ty::Whole, true, 0.0, g.rows as f64),
                })
            }
            Value::Share(a, _) => {
                let k = a.kind(g, false)?;
                if k.rounded || (k.ty == Ty::Real && k.low < 0.0) {
                    return Err("a share of a rounded number, or of one of both signs".into());
                }
                Ok(real(k))
            }
            Value::Beside(a, _) => {
                let k = a.kind(g, false)?;
                kind_of(Op::Sub, &k, &k).map(|d| Kind { blank: true, ..d })
            }
            Value::Rank(a) => {
                if !a.exact(g) {
                    return Err("a rank of numbers that the order of a sum decides".into());
                }
                a.kind(g, false)?;
                Ok(Kind::new(Ty::Whole, true, 1.0, g.rows as f64))
            }
            Value::LastYear(a, what) => {
                let k = a.kind(g, false)?;
                let change = kind_of(Op::Sub, &k, &k)?;
                if *what == Before::Growth {
                    return kind_of(Op::Div, &change, &k);
                }
                Ok(Kind {
                    blank: true,
                    ..if *what == Before::Plain { k } else { change }
                })
            }
            Value::ToDate(a) => {
                if !a.adds_up() {
                    return Err("to date, what does not add up".into());
                }
                Ok(Kind {
                    blank: true,
                    ..a.kind(g, false)?
                })
            }
            Value::Op(op, a, b) => kind_of(*op, &a.kind(g, one)?, &b.kind(g, one)?),
            Value::If(a, _, b) => {
                a.kind(g, one)?;
                Ok(Kind {
                    blank: true,
                    ..b.kind(g, one)?
                })
            }
        }
    }

    /// Itself and every value it is made of.
    pub fn all(&self) -> Vec<&Value> {
        let mut all = vec![self];
        if let Value::Op(_, a, b) | Value::If(a, _, b) = self {
            all.extend(a.all());
            all.extend(b.all());
        }
        all
    }

    /// The aggregates it holds.
    pub fn aggs(&self) -> Vec<&Agg> {
        match self {
            Value::Agg(a)
            | Value::Share(a, _)
            | Value::Beside(a, _)
            | Value::Rank(a)
            | Value::LastYear(a, _)
            | Value::ToDate(a) => vec![a],
            Value::Fold(_) => Vec::new(),
            Value::Op(_, a, b) | Value::If(a, _, b) => [a.aggs(), b.aggs()].concat(),
        }
    }
}

/// Most groups a question makes before it keeps some, as the drawn ones have.
const MOST_GROUPS: u64 = 400_000;

/// Whether the question means the same in both languages, and why not. What is refused here is refused for what it is,
/// before any engine has answered.
pub fn sound(q: &Composed, g: &Ground) -> Result<(), String> {
    let plain: Vec<usize> = q
        .keys
        .iter()
        .filter_map(|k| match k {
            Key::Plain(c) => Some(*c),
            Key::Made(..) => None,
        })
        .collect();
    for (i, k) in q.keys.iter().enumerate() {
        if q.keys.iter().skip(i + 1).any(|o| o == k) {
            return Err("a key twice".into());
        }
    }
    for k in &q.keys {
        if let Key::Made(c, Making::Part(Part::Hour | Part::Minute)) = k
            && g.col(*c)?.fractions
        {
            return Err("the hour of a moment that has fractions of a second".into());
        }
    }
    let one = q.keys.is_empty();
    let every: Vec<&Value> = q.values.iter().flat_map(Value::all).collect();
    let sliced: Vec<usize> = q
        .slicers
        .iter()
        .flat_map(|s| match s {
            Slicer::Test(t) => vec![t.column()],
            Slicer::Either(a, b) => vec![a.column(), b.column()],
            Slicer::Over(c, ..) | Slicer::Best(c, ..) => vec![*c],
        })
        .collect();
    let mut seen = sliced.clone();
    seen.sort_unstable();
    seen.dedup();
    if seen.len() != sliced.len() {
        return Err("two filters on a column".into());
    }
    // a value over other groups takes the filter off a key: a slicer of the same column would go with it
    let elsewhere = |v: &&Value| !matches!(v, Value::Agg(_) | Value::Fold(_) | Value::Op(..) | Value::If(..));
    if every.iter().any(&elsewhere) && plain.iter().any(|c| sliced.contains(c)) {
        return Err("a slicer on a key whose filter is taken off".into());
    }
    for v in &q.values {
        v.kind(g, one)?;
    }
    let periods = every
        .iter()
        .any(|v| matches!(v, Value::LastYear(..) | Value::ToDate(_)));
    if periods {
        let c = g.calendar.ok_or("no calendar")?;
        let first = plain.first() == Some(&c.year) || plain.first() == Some(&c.month);
        let by_month = plain.first() == Some(&c.month);
        let to_date = every.iter().any(|v| matches!(v, Value::ToDate(_)));
        if !first || (to_date && !by_month) || !matches!(q.keys.first(), Some(Key::Plain(_))) {
            return Err("a period that is no key".into());
        }
        let calendar = q.keys.iter().skip(1).map(Key::column);
        if calendar.chain(sliced.iter().copied()).any(|i| g.of_calendar(i)) {
            return Err("another filter on the calendar beside a period".into());
        }
        if every.iter().any(|v| {
            matches!(
                v,
                Value::Fold(_) | Value::Share(..) | Value::Beside(..) | Value::Rank(_)
            )
        }) {
            return Err("a period beside other groups".into());
        }
    }
    let over_keys = |v: &&Value| matches!(v, Value::Share(..) | Value::Beside(..) | Value::Rank(_));
    if one && every.iter().any(over_keys) {
        return Err("a total of no group".into());
    }
    for v in &every {
        if let Value::Fold(f) = v {
            if plain.contains(&f.member) {
                return Err("members of a key".into());
            }
            // (each member takes the place of its column in a filter of two: what the other column kept for another
            // member comes back, which no text of SQL says)
            let paired = |s: &Slicer| matches!(s, Slicer::Either(a, b) if [a, b].iter().any(|t| t.column() == f.member));
            if q.slicers.iter().any(paired) {
                return Err("members of a column filtered with another one".into());
            }
            if tests(&f.of).iter().any(|t| t.column() == f.member) {
                return Err("a condition on the members".into());
            }
        }
    }
    // a condition of a measure that adds nothing to the filter of its column takes that filter's place
    let mut aggs: Vec<&Agg> = q.values.iter().flat_map(Value::aggs).collect();
    aggs.extend(every.iter().filter_map(|v| match v {
        Value::Fold(f) => Some(&f.of),
        _ => None,
    }));
    for a in &aggs {
        if let Agg::Where(_, tests, false) = a {
            let taken = |t: &Test| plain.contains(&t.column()) || sliced.contains(&t.column());
            let date = |t: &Test| g.calendar.is_some_and(|c| c.date == t.column());
            if tests.iter().any(|t| taken(t) || date(t)) {
                return Err("a condition in the place of a filter".into());
            }
        }
    }
    let counted = |a: &Agg| match a {
        Agg::Kinds(c) => Some(*c),
        Agg::Where(a, ..) => match **a {
            Agg::Kinds(c) => Some(c),
            _ => None,
        },
        _ => None,
    };
    if aggs.iter().filter_map(|a| counted(a)).any(|c| plain.contains(&c)) {
        return Err("how many values a key has".into());
    }
    // the values a total or a period needs in each group have conditions of their own columns alone
    if every.iter().any(elsewhere)
        && aggs
            .iter()
            .any(|a| tests(a).iter().any(|t| plain.contains(&t.column())))
    {
        return Err("a condition on a key whose filter is taken off".into());
    }
    if q.regrouped {
        let made = q.keys.iter().any(|k| matches!(k, Key::Made(..)));
        let able = q
            .values
            .iter()
            .all(|v| matches!(v, Value::Agg(a) if a.adds_up() && !matches!(a, Agg::Where(..))));
        let raw = q.keys.iter().map(|k| g.col(k.column()).map_or(1, |c| c.distinct));
        let raw = raw.fold(1u64, u64::saturating_mul);
        if !made || !able || raw > MOST_GROUPS.min(g.rows / 4) || q.keys.len() > plain.len() + 1 {
            return Err("groups that cannot be made again".into());
        }
        // (two keys of one column would be one column of the rows that are grouped again)
        let mut columns: Vec<usize> = q.keys.iter().map(Key::column).collect();
        columns.sort_unstable();
        columns.dedup();
        if columns.len() != q.keys.len() {
            return Err("two keys of a column".into());
        }
    }
    if let Some((at, _)) = q.kept {
        let v = q.values.get(at).ok_or("no such value")?;
        if one || v.kind(g, one)?.rounded {
            return Err("groups kept by a rounded number".into());
        }
    }
    for s in &q.slicers {
        if let Slicer::Best(_, a, _) = s
            && !a.exact(g)
        {
            return Err("the first members by numbers that the order of a sum decides".into());
        }
        if let Slicer::Over(_, a, ..) | Slicer::Best(_, a, _) = s
            && a.kind(g, false)?.rounded
        {
            return Err("members kept by a rounded number".into());
        }
    }
    Ok(())
}

/// The conditions of an aggregate.
pub fn tests(a: &Agg) -> &[Test] {
    match a {
        Agg::Where(_, tests, _) => tests,
        _ => &[],
    }
}

// ---------------------------------------------------------------------------------------------
// drawing
// ---------------------------------------------------------------------------------------------

/// Questions composed for a model.
pub const QUESTIONS: usize = 20;

/// Rows the filters of a question leave, about: fewer of them and it is drawn again.
const FEWEST_LEFT: f64 = 200.0;

/// Drawn over a ground: its seed's words, and what the seed offers.
struct Draw<'a> {
    r: Rng,
    g: &'a Ground,
}

/// One of `of`, each as likely as its weight.
fn weighted<T: Copy>(r: &mut Rng, of: &[(u64, T)]) -> Option<T> {
    let all: u64 = of.iter().map(|(w, _)| w).sum();
    let mut at = r.below(all);
    for (w, t) in of {
        if at < *w {
            return Some(*t);
        }
        at -= w;
    }
    None
}

fn one(r: &mut Rng, of: &[usize]) -> Option<usize> {
    let at = usize::try_from(r.below(of.len() as u64)).ok()?;
    of.get(at).copied()
}

/// `count` questions of the model `kind`, each unlike the others. The words are the seed's for this use alone: the
/// older questions keep theirs.
pub fn draw(kind: &str, g: &Ground, seed: u64, count: usize) -> Vec<Composed> {
    let mut d = Draw {
        r: Rng::of(seed, &format!("{kind} composed")),
        g,
    };
    let mut all: Vec<Composed> = Vec::new();
    // (more than one drawn question of two is refused by a rule, or finds no column for a piece)
    for _ in 0..count.saturating_mul(400) {
        if all.len() == count {
            break;
        }
        if let Some(q) = d.question()
            && sound(&q, g).is_ok()
            && !all.contains(&q)
        {
            all.push(q);
        }
    }
    all
}

impl Draw<'_> {
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.r.below(n as u64)).unwrap_or(0)
    }

    fn places(&self, of: &[usize], able: impl Fn(&Col) -> bool) -> Vec<usize> {
        let able = |i: &&usize| self.g.columns.get(**i).is_some_and(&able);
        of.iter().filter(able).copied().collect()
    }

    fn question(&mut self) -> Option<Composed> {
        let g = self.g;
        let mut keys: Vec<Key> = Vec::new();
        let mut groups = 1u64;
        for _ in 0..weighted(&mut self.r, &[(8, 0), (45, 1), (34, 2), (13, 3)])? {
            let k = self.key()?;
            groups = groups.saturating_mul(self.distinct(&k));
            keys.push(k);
        }
        if groups > MOST_GROUPS && keys.len() > 1 {
            return None;
        }
        // a period is shown first
        let period = |k: &Key| {
            let c = g.calendar;
            matches!(k, Key::Plain(i) if c.is_some_and(|c| c.year == *i || c.month == *i))
        };
        keys.sort_by_key(|k| !period(k));
        let dated = keys.first().is_some_and(period);
        let rows = (g.rows as f64 / groups.max(1) as f64).max(1.0);
        let mut values = Vec::new();
        for _ in 0..weighted(&mut self.r, &[(45, 1), (35, 2), (20, 3)])? {
            let v = self.value(&keys, rows, dated)?;
            if !values.contains(&v) {
                values.push(v);
            }
        }
        let mut slicers = Vec::new();
        for _ in 0..weighted(&mut self.r, &[(35, 0), (35, 1), (20, 2), (10, 3)])? {
            slicers.push(self.slicer()?);
        }
        let largest = !keys.is_empty() && !dated && self.r.chance(45);
        // (an answer without a row says little: no more filters than leave some)
        let left: f64 = slicers.iter().map(|s| self.share(s)).product();
        if left * (g.rows as f64) < FEWEST_LEFT.min(g.rows as f64 / 5.0) {
            return None;
        }
        // a value whose size is known, for a bound that keeps some groups and leaves others
        let sized = values.iter().position(|v| matches!(v, Value::Agg(_)));
        let kept = match sized {
            Some(at) if !keys.is_empty() && self.r.chance(16) => {
                let aggs = values.get(at)?.aggs();
                let k = aggs.first().map_or(1.0, |a| a.typical(g, rows * left));
                Some((at, self.bound(k)))
            }
            _ => None,
        };
        let limit = if largest {
            self.r.pick(&[10, 20, 100, 502])
        } else {
            502
        };
        let regrouped = self.r.chance(70);
        let mut q = Composed {
            keys,
            values,
            slicers,
            kept,
            largest,
            limit,
            regrouped,
            named: self.r.chance(50),
        };
        // (where the groups cannot be made again in the query, the key is a column of it)
        if regrouped && sound(&q, g).is_err() {
            q.regrouped = false;
        }
        Some(q)
    }

    /// About which share of the rows a slicer leaves.
    fn share(&self, s: &Slicer) -> f64 {
        let col = |c: usize| self.g.columns.get(c);
        let distinct = |c: usize| col(c).map_or(1.0, |c| c.distinct.max(1) as f64);
        let steps = |c: usize| col(c).map_or(1.0, |c| c.samples.len().max(2) as f64 - 1.0);
        let of = |t: &Test| match t {
            Test::In(c, some) => (some.len() as f64 / distinct(*c)).min(1.0),
            Test::Range(c, a, b) => (*b as f64 - *a as f64) / steps(*c),
            Test::Over(c, a) => 1.0 - *a as f64 / steps(*c),
            Test::Under(c, a) => *a as f64 / steps(*c),
            Test::Holds(_) => 0.05,
            Test::Starts(..) => 0.1,
            Test::NotIn(..) | Test::Lacks(_) | Test::Filled(_) => 1.0,
        };
        match s {
            Slicer::Test(t) => of(t),
            Slicer::Either(a, b) => (of(a) + of(b)).min(1.0),
            Slicer::Over(..) => 0.5,
            Slicer::Best(c, _, n) => (*n as f64 / distinct(*c)).min(1.0),
        }
    }

    /// A round number about `x`, never under zero: a blank is not over it.
    fn bound(&mut self, x: f64) -> u64 {
        let x = x.abs() * self.r.pick(&[0.5, 0.8, 1.0, 1.2]);
        // (two digits: what somebody types)
        let unit = 10f64.powf((x.max(1.0).log10().floor() - 1.0).max(0.0));
        let x = if x < 1.0 { 0.0 } else { (x / unit).round() * unit };
        if x.is_finite() && x < 1e15 { x as u64 } else { 0 }
    }

    fn distinct(&self, k: &Key) -> u64 {
        let own = self.g.columns.get(k.column()).map_or(1, |c| c.distinct);
        let made = match k {
            Key::Plain(_) | Key::Made(_, Making::Cut(Cut::Upper)) => u64::MAX,
            Key::Made(_, Making::Cut(_)) => 1_000,
            Key::Made(_, Making::Part(Part::Minute)) => 60,
            Key::Made(_, Making::Part(_)) => 31,
            Key::Made(_, Making::Bands(..)) => 3,
            Key::Made(_, Making::Steps(_)) => 30,
        };
        own.min(made)
    }

    fn key(&mut self) -> Option<Key> {
        let g = self.g;
        let what = weighted(&mut self.r, &[(20, 0), (26, 1), (48, 2), (6, 3)])?;
        let few = self.places(&g.by, |c| (2..=5_000).contains(&c.distinct));
        Some(match (what, g.calendar) {
            (0, Some(c)) => Key::Plain(if self.r.chance(65) { c.month } else { c.year }),
            (1, _) => return self.made(),
            (3, _) => {
                let ids = self.places(&g.ids, |c| c.ty != Ty::Moment);
                Key::Plain(one(&mut self.r, &ids)?)
            }
            _ => Key::Plain(one(&mut self.r, &few)?),
        })
    }

    fn made(&mut self) -> Option<Key> {
        let g = self.g;
        Some(match weighted(&mut self.r, &[(40, 0), (30, 1), (30, 2)])? {
            0 => {
                let all = [g.by.as_slice(), g.ids.as_slice()].concat();
                let texts = self.places(&all, |c| !c.cuts.is_empty());
                let c = one(&mut self.r, &texts)?;
                let cuts = &g.columns.get(c)?.cuts;
                Key::Made(c, Making::Cut(cuts.get(self.below(cuts.len()))?.clone()))
            }
            1 => {
                let c = one(&mut self.r, &g.times)?;
                let part = if g.columns.get(c)?.ty == Ty::Moment && self.r.chance(60) {
                    self.r.pick(&[Part::Hour, Part::Hour, Part::Minute])
                } else {
                    self.r.pick(&[Part::Year, Part::Quarter, Part::Month, Part::Day])
                };
                Key::Made(c, Making::Part(part))
            }
            _ => {
                let nums: Vec<usize> = g.nums.iter().map(|n| n.column).collect();
                let c = one(&mut self.r, &nums)?;
                let col = g.columns.get(c)?;
                if self.r.chance(60) || col.ty == Ty::Fixed {
                    let n = col.samples.len();
                    let (a, b) = (col.samples.get(n / 3)?, col.samples.get(2 * n / 3)?);
                    if a == b {
                        return None;
                    }
                    Key::Made(c, Making::Bands(a.clone(), b.clone()))
                } else {
                    let wide = (col.high - col.low) / 12.0;
                    if wide < 2.0 {
                        return None;
                    }
                    let unit = 10f64.powf(wide.log10().floor());
                    Key::Made(c, Making::Steps(((wide / unit).ceil() * unit) as u64))
                }
            }
        })
    }

    fn num(&mut self) -> Option<usize> {
        (!self.g.nums.is_empty()).then(|| self.below(self.g.nums.len()))
    }

    fn number_column(&mut self) -> Option<usize> {
        let n = self.num()?;
        self.g.nums.get(n).map(|n| n.column)
    }

    fn agg(&mut self) -> Option<Agg> {
        let what = [
            (40, 0),
            (18, 1),
            (12, 2),
            (3, 3),
            (4, 4),
            (12, 5),
            (14, 6),
            (2, 7),
        ];
        Some(match weighted(&mut self.r, &what)? {
            0 => Agg::Sum(self.num()?),
            1 => Agg::Rows,
            2 => Agg::Mean(self.number_column()?),
            3 => Agg::Least(self.number_column()?),
            4 => Agg::Most(self.number_column()?),
            5 => {
                let ids = self.places(&self.g.ids, |c| c.ty != Ty::Moment);
                Agg::Kinds(one(&mut self.r, &ids)?)
            }
            n => {
                let deep = self.r.pick(&[1, 2, 2, 3, 3, 4]);
                let e = self.expr(deep)?;
                if n == 6 { Agg::SumOf(e) } else { Agg::MeanOf(e) }
            }
        })
    }

    fn where_(&mut self, a: Agg) -> Option<Agg> {
        let mut tests = vec![self.test(false)?];
        if self.r.chance(25) {
            let t = self.test(false)?;
            if t.column() != tests.first()?.column() {
                tests.push(t);
            }
        }
        Some(Agg::Where(Box::new(a), tests, self.r.chance(50)))
    }

    fn leaf(&mut self) -> Option<Expr> {
        Some(match weighted(&mut self.r, &[(72, 0), (13, 1), (15, 2)])? {
            1 if !self.g.prices.is_empty() => Expr::Column(one(&mut self.r, &self.g.prices)?),
            2 => Expr::Number(self.r.pick(&["1", "2", "10", "100", "0.5", "1.1", "0.9"])),
            _ => Expr::Column(self.number_column()?),
        })
    }

    /// An expression so many operations deep.
    fn expr(&mut self, deep: usize) -> Option<Expr> {
        if deep == 0 {
            return Some(Expr::Column(self.number_column()?));
        }
        let a = self.expr(deep - 1)?;
        let boxed = Box::new;
        let what = [(38, 0), (17, 1), (15, 2), (6, 3), (20, 4), (4, 5)];
        Some(match weighted(&mut self.r, &what)? {
            0 => Expr::Op(Op::Mul, boxed(a), boxed(self.leaf()?)),
            1 => Expr::Op(Op::Add, boxed(a), boxed(self.leaf()?)),
            2 => Expr::Op(Op::Sub, boxed(a), boxed(self.leaf()?)),
            3 => Expr::Op(Op::Div, boxed(a), boxed(self.leaf()?)),
            4 => {
                let t = self.test(true)?;
                let other = match self.below(3) {
                    0 => None,
                    1 => Some(boxed(Expr::Number("0"))),
                    _ => Some(boxed(self.expr(0)?)),
                };
                Expr::Case(t, boxed(a), other)
            }
            _ => Expr::Abs(boxed(a)),
        })
    }

    /// A condition on a column; `row`: one an expression tests on each row.
    fn test(&mut self, row: bool) -> Option<Test> {
        let g = self.g;
        let what = [(50, 0), (18, 1), (if row { 40 } else { 18 }, 2), (8, 3), (6, 4)];
        let c = match weighted(&mut self.r, &what)? {
            1 if g.calendar.is_some() => {
                let c = g.calendar?;
                self.r.pick(&[c.year, c.year, c.month, c.date])
            }
            2 => self.number_column()?,
            3 if !g.times.is_empty() => one(&mut self.r, &g.times)?,
            4 => one(&mut self.r, &g.ids)?,
            _ => one(&mut self.r, &g.by)?,
        };
        let col = g.columns.get(c)?;
        // (whether a blank is a zero of a list is not the question here)
        let sure = |i: &usize| {
            let zero = col.samples.get(*i).is_none_or(|s| s.value == 0.0);
            !(zero && g.may_miss(c))
        };
        let some: Vec<usize> = (0..col.samples.len()).filter(sure).collect();
        let (n, first) = (some.len(), one(&mut self.r, &some)?);
        let more = |d: &mut Self, most: usize| {
            let mut all = vec![first];
            for _ in 0..d.below(most) {
                if let Some(i) = one(&mut d.r, &some).filter(|i| !all.contains(i)) {
                    all.push(i);
                }
            }
            all.sort_unstable();
            all
        };
        let filled = if g.may_miss(c) { 8 } else { 0 };
        let two = |d: &mut Self| {
            let from = d.below(n - 1);
            let to = from + 1 + d.below(n - 1 - from);
            Some((*some.get(from)?, *some.get(to)?))
        };
        if col.ty == Ty::Flag {
            return Some(Test::In(c, vec![first]));
        }
        if col.ordered && n > 2 {
            // (no moment, and few numbers with decimals, equals what somebody types)
            // and an amount is asked for by its range
            let added_up = g.nums.iter().any(|n| n.column == c);
            let equal = match col.ty {
                Ty::Moment | Ty::Real => 0,
                _ if added_up => 6,
                _ => 25,
            };
            let what = [(equal, 0), (equal / 2, 1), (35, 2), (15, 3), (12, 4), (filled, 5)];
            return Some(match weighted(&mut self.r, &what)? {
                0 => Test::In(c, more(self, 4)),
                1 => Test::NotIn(c, more(self, 3)),
                2 => {
                    let (from, to) = two(self)?;
                    Test::Range(c, from, to)
                }
                // (nothing is over the last sample, nor under the first)
                3 => Test::Over(c, *some.iter().rev().skip(1).find(|i| **i <= first)?),
                4 => Test::Under(c, *some.iter().skip(1).find(|i| **i >= first)?),
                _ => Test::Filled(c),
            });
        }
        if col.ty != Ty::Text {
            return None;
        }
        let piece = if col.piece.is_some() { 20 } else { 0 };
        let what = [(38, 0), (15, 1), (piece, 2), (piece / 2, 3), (14, 4), (filled, 5)];
        Some(match weighted(&mut self.r, &what)? {
            0 => Test::In(c, more(self, 4)),
            1 => Test::NotIn(c, more(self, 3)),
            2 => Test::Holds(c),
            3 => Test::Lacks(c),
            4 => {
                let start = starts(g, c, first)?;
                // (a mark of `LIKE` would mean something else)
                if start.contains(['%', '_', '?', '*', '~', '\\']) {
                    return None;
                }
                Test::Starts(c, first)
            }
            _ => Test::Filled(c),
        })
    }

    fn member(&mut self) -> Option<usize> {
        let all = [self.g.by.as_slice(), self.g.ids.as_slice()].concat();
        let able = self.places(&all, |c| {
            c.distinct >= 3 && !matches!(c.ty, Ty::Moment | Ty::Real)
        });
        one(&mut self.r, &able)
    }

    fn slicer(&mut self) -> Option<Slicer> {
        Some(
            match weighted(&mut self.r, &[(78, 0), (5, 1), (10, 2), (7, 3)])? {
                0 => Slicer::Test(self.test(false)?),
                1 => {
                    let (a, b) = (self.test(false)?, self.test(false)?);
                    let few = |t: &Test| self.g.columns.get(t.column()).is_some_and(|c| c.distinct <= 400);
                    if !few(&a) || !few(&b) {
                        return None;
                    }
                    Slicer::Either(a, b)
                }
                n => {
                    let member = self.member()?;
                    let a = self.agg()?;
                    let members = self.g.columns.get(member)?.distinct.max(1) as f64;
                    let rows = (self.g.rows as f64 / members).max(1.0);
                    if n == 2 {
                        let k = self.bound(a.typical(self.g, rows));
                        Slicer::Over(member, a, k, self.r.chance(25))
                    } else {
                        Slicer::Best(member, a, self.r.pick(&[3, 5, 10, 10, 20]))
                    }
                }
            },
        )
    }

    fn value(&mut self, keys: &[Key], rows: f64, dated: bool) -> Option<Value> {
        let a = self.agg()?;
        let a = if self.r.chance(15) { self.where_(a)? } else { a };
        if dated && self.r.chance(22) {
            return Some(if self.r.chance(30) {
                Value::ToDate(a)
            } else {
                let what = self.r.pick(&[Before::Plain, Before::Change, Before::Growth]);
                Value::LastYear(a, what)
            });
        }
        // the keys a total leaves out: all of them, or one of several
        let left = |d: &mut Self| {
            if keys.len() < 2 || d.r.chance(50) {
                (0..keys.len()).collect()
            } else {
                vec![d.below(keys.len())]
            }
        };
        let boxed = Box::new;
        let what = [(66, 0), (10, 1), (8, 2), (2, 3), (5, 4), (7, 5), (2, 6)];
        Some(match weighted(&mut self.r, &what)? {
            0 => Value::Agg(a),
            1 => {
                let member = self.member()?;
                let members = self.g.columns.get(member)?.distinct.max(1) as f64;
                let k = self.bound(a.typical(self.g, (rows / members).max(1.0)));
                let how = self.r.pick(&[
                    Folding::Mean,
                    Folding::Mean,
                    Folding::Most,
                    Folding::Least,
                    Folding::CountOver(k),
                    Folding::SumOver(k),
                ]);
                Value::Fold(Fold {
                    how,
                    member,
                    of: a,
                    by_rows: self.r.chance(30),
                })
            }
            2 => Value::Share(a, left(self)),
            3 => Value::Beside(a, left(self)),
            4 => Value::Rank(a),
            5 => {
                let op = weighted(&mut self.r, &[(80, Op::Div), (20, Op::Sub)])?;
                Value::Op(op, boxed(Value::Agg(a)), boxed(Value::Agg(self.agg()?)))
            }
            _ => {
                let k = self.bound(a.typical(self.g, rows));
                Value::If(boxed(Value::Agg(a)), k, boxed(Value::Agg(self.agg()?)))
            }
        })
    }
}

/// The first letters of a sample that [`Test::Starts`] looks for.
pub fn starts(g: &Ground, c: usize, sample: usize) -> Option<String> {
    let col = g.columns.get(c)?;
    let letters = col.cuts.iter().find_map(|c| match c {
        Cut::Start(n) => Some(*n),
        _ => None,
    })?;
    let text = col
        .samples
        .get(sample)?
        .dax
        .strip_prefix('"')?
        .strip_suffix('"')?;
    Some(text.chars().take(letters).collect())
}

// ---------------------------------------------------------------------------------------------
// what a question is made of, in words
// ---------------------------------------------------------------------------------------------

/// The pieces of a question, for the reader of a report who looks for what the slow ones have in common.
pub fn pieces(q: &Composed, g: &Ground) -> Vec<String> {
    let mut all: Vec<&str> = Vec::new();
    all.push(match q.keys.len() {
        0 => "no group",
        1 => "one key",
        2 => "two keys",
        _ => "three keys",
    });
    let distinct = |c: usize| g.columns.get(c).map_or(1, |c| c.distinct);
    for k in &q.keys {
        all.push(match k {
            Key::Made(_, Making::Cut(_)) => "key made of a text",
            Key::Made(_, Making::Part(_)) => "key made of a date",
            Key::Made(..) => "key of bands",
            Key::Plain(c) if distinct(*c) > 5_000 => "key of many values",
            Key::Plain(_) => continue,
        });
    }
    if q.keys.iter().any(|k| matches!(k, Key::Made(..))) {
        all.push(if q.regrouped {
            "a key made by GROUPBY"
        } else {
            "a key that is a column of the query"
        });
    }
    let mut aggs: Vec<&Agg> = q.values.iter().flat_map(Value::aggs).collect();
    for v in q.values.iter().flat_map(Value::all) {
        all.push(match v {
            Value::Agg(_) => continue,
            Value::Fold(f) => {
                aggs.push(&f.of);
                "a value for each member, folded"
            }
            Value::Share(..) | Value::Beside(..) => "beside a total",
            Value::Rank(_) => "rank",
            Value::LastYear(..) => "last year",
            Value::ToDate(_) => "year to date",
            Value::Op(..) => "two values together",
            Value::If(..) => "a value under a condition on another",
        });
    }
    for s in &q.slicers {
        all.push(match s {
            Slicer::Test(Test::Holds(_) | Test::Lacks(_) | Test::Starts(..)) => "filter on a piece of text",
            Slicer::Test(t) if t.column() >= g.columns.len() => continue,
            Slicer::Test(t) if g.columns.get(t.column()).is_some_and(|c| c.table == 0) => {
                "filter on the facts"
            }
            Slicer::Test(_) => "filter on a table around",
            Slicer::Either(..) => "one filter or another",
            Slicer::Over(_, a, ..) => {
                aggs.push(a);
                "members kept by their value"
            }
            Slicer::Best(_, a, _) => {
                aggs.push(a);
                "the first members alone"
            }
        });
    }
    for a in aggs {
        let mut a = a;
        while let Agg::Where(inner, ..) = a {
            all.push("conditional value");
            a = inner;
        }
        all.push(match a {
            Agg::Kinds(_) => "distinct count",
            Agg::SumOf(e) | Agg::MeanOf(e) if e.depth() > 1 => "deep expression",
            Agg::SumOf(_) | Agg::MeanOf(_) => "expression on each row",
            _ => continue,
        });
    }
    if q.kept.is_some() {
        all.push("groups kept by their value");
    }
    if q.largest {
        all.push("the largest first");
    }
    let mut out: Vec<String> = Vec::new();
    for p in all {
        if !out.iter().any(|o| o == p) {
            out.push(p.to_string());
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// DAX
// ---------------------------------------------------------------------------------------------

/// Writes a question's DAX.
struct Text<'a> {
    g: &'a Ground,
    q: &'a Composed,
    /// The measures defined so far: name and expression.
    measures: Vec<(String, String)>,
}

impl Text<'_> {
    fn name(&self, c: usize) -> Result<&str, String> {
        Ok(&self.g.col(c)?.dax)
    }

    /// The column on a row of the facts.
    fn on_row(&self, c: usize) -> Result<String, String> {
        let col = self.g.col(c)?;
        Ok(if col.table == 0 {
            col.dax.clone()
        } else {
            format!("RELATED({})", col.dax)
        })
    }

    fn sample(&self, c: usize, i: usize) -> Result<&str, String> {
        let s = self.g.col(c)?.samples.get(i).ok_or("no such sample")?;
        Ok(&s.dax)
    }

    /// A condition on the value `x` of its column.
    fn test(&self, t: &Test, x: &str) -> Result<String, String> {
        let list = |c: usize, some: &[usize]| -> Result<String, String> {
            let all: Vec<&str> = some
                .iter()
                .map(|i| self.sample(c, *i))
                .collect::<Result<_, _>>()?;
            Ok(format!("{x} IN {{{}}}", all.join(", ")))
        };
        let piece = |c: usize| Ok::<_, String>(self.g.col(c)?.piece.clone().unwrap_or_default());
        Ok(match t {
            Test::In(c, some) => list(*c, some)?,
            Test::NotIn(c, some) => format!("NOT({})", list(*c, some)?),
            Test::Range(c, a, b) => {
                format!(
                    "AND({x} >= {}, {x} < {})",
                    self.sample(*c, *a)?,
                    self.sample(*c, *b)?
                )
            }
            Test::Over(c, a) => format!("{x} > {}", self.sample(*c, *a)?),
            Test::Under(c, a) => format!("{x} < {}", self.sample(*c, *a)?),
            Test::Holds(c) => format!("CONTAINSSTRING({x}, \"{}\")", piece(*c)?),
            Test::Lacks(c) => format!("NOT(CONTAINSSTRING({x}, \"{}\"))", piece(*c)?),
            Test::Starts(c, i) => {
                let start = starts(self.g, *c, *i).ok_or("no first letters")?;
                format!(
                    "LEFT({x}, {}) = \"{start}\"",
                    start.chars().filter(|c| *c != '"').count()
                )
            }
            Test::Filled(_) => format!("NOT(ISBLANK({x}))"),
        })
    }

    fn expr(&self, e: &Expr) -> Result<String, String> {
        Ok(match e {
            Expr::Column(c) => self.on_row(*c)?,
            Expr::Number(n) => (*n).to_string(),
            Expr::Op(op, a, b) => op_text(*op, &self.expr(a)?, &self.expr(b)?),
            Expr::Case(t, a, b) => {
                let test = self.test(t, &self.on_row(t.column())?)?;
                match b {
                    Some(b) => format!("IF({test}, {}, {})", self.expr(a)?, self.expr(b)?),
                    None => format!("IF({test}, {})", self.expr(a)?),
                }
            }
            Expr::Abs(a) => format!("ABS({})", self.expr(a)?),
        })
    }

    fn agg(&self, a: &Agg) -> Result<String, String> {
        let fact = self.g.fact();
        Ok(match a {
            Agg::Sum(n) => {
                let n = self.g.nums.get(*n).ok_or("no such number")?;
                match &n.measure {
                    Some(m) => m.clone(),
                    None => format!("SUM({})", self.name(n.column)?),
                }
            }
            Agg::Rows => format!("COUNTROWS({fact})"),
            Agg::Mean(c) => format!("AVERAGE({})", self.name(*c)?),
            Agg::Least(c) => format!("MIN({})", self.name(*c)?),
            Agg::Most(c) => format!("MAX({})", self.name(*c)?),
            Agg::Kinds(c) => format!("DISTINCTCOUNT({})", self.name(*c)?),
            Agg::SumOf(e) => format!("SUMX({fact}, {})", self.expr(e)?),
            Agg::MeanOf(e) => format!("AVERAGEX({fact}, {})", self.expr(e)?),
            Agg::Where(a, tests, keep) => {
                let mut all = vec![self.agg(a)?];
                for t in tests {
                    let t = self.test(t, self.name(t.column())?)?;
                    all.push(if *keep { format!("KEEPFILTERS({t})") } else { t });
                }
                format!("CALCULATE({})", all.join(", "))
            }
        })
    }

    /// The aggregate for whatever iterates or filters: a measure, or its expression in a `CALCULATE`.
    fn called(&mut self, a: &Agg) -> Result<String, String> {
        let text = self.agg(a)?;
        if text.starts_with('[') || (text.starts_with("CALCULATE(") && !self.q.named) {
            return Ok(text);
        }
        if !self.q.named {
            return Ok(format!("CALCULATE({text})"));
        }
        let known = self.measures.iter().find(|(_, t)| *t == text);
        if let Some((name, _)) = known {
            return Ok(format!("[{name}]"));
        }
        let name = format!("Own {}", self.measures.len());
        self.measures.push((name.clone(), text));
        Ok(format!("[{name}]"))
    }

    /// The name of a key: a column of the model, or one of the query.
    fn key(&self, i: usize) -> Result<String, String> {
        let k = self.q.keys.get(i).ok_or("no such key")?;
        let c = self.g.col(k.column())?;
        Ok(match k {
            Key::Plain(_) => c.dax.clone(),
            Key::Made(..) if self.q.regrouped => format!("[k{i}]"),
            Key::Made(..) => format!("{}[Key {i}]", self.g.table(c.table)?.dax),
        })
    }

    fn value(&mut self, v: &Value) -> Result<String, String> {
        let without = |t: &Self, left: &[usize]| -> Result<String, String> {
            if left.len() == t.q.keys.len() {
                return Ok("ALLSELECTED()".into());
            }
            let all: Vec<String> = left.iter().map(|i| t.key(*i)).collect::<Result<_, _>>()?;
            Ok(format!("REMOVEFILTERS({})", all.join(", ")))
        };
        Ok(match v {
            Value::Agg(a) => self.agg(a)?,
            Value::Fold(f) => {
                let (of, member) = (self.called(&f.of)?, self.name(f.member)?.to_string());
                let members = if f.by_rows {
                    format!("SUMMARIZE({}, {member})", self.g.fact())
                } else {
                    format!("VALUES({member})")
                };
                match f.how {
                    Folding::Mean => format!("AVERAGEX({members}, {of})"),
                    Folding::Least => format!("MINX({members}, {of})"),
                    Folding::Most => format!("MAXX({members}, {of})"),
                    Folding::CountOver(k) => format!("COUNTROWS(FILTER({members}, {of} > {k}))"),
                    Folding::SumOver(k) => {
                        format!("SUMX({members}, VAR __each = {of} RETURN IF(__each > {k}, __each))")
                    }
                }
            }
            Value::Share(a, left) => {
                let of = self.called(a)?;
                format!("DIVIDE({of}, CALCULATE({of}, {}))", without(self, left)?)
            }
            Value::Beside(a, left) => {
                let of = self.called(a)?;
                format!(
                    "VAR __own = {of} VAR __all = CALCULATE({of}, {}) RETURN IF(NOT(ISBLANK(__own)), __own - __all)",
                    without(self, left)?
                )
            }
            Value::Rank(a) => {
                let of = self.called(a)?;
                let last = self.key(self.q.keys.len().saturating_sub(1))?;
                format!(
                    "IF(NOT(ISBLANK({of})), RANKX(FILTER(ALLSELECTED({last}), NOT(ISBLANK({of}))), {of}))"
                )
            }
            Value::LastYear(a, what) => {
                let of = self.called(a)?;
                let date = self.name(self.g.calendar.ok_or("no calendar")?.date)?;
                let before = format!("CALCULATE({of}, SAMEPERIODLASTYEAR({date}))");
                match what {
                    Before::Plain => before,
                    Before::Change => format!("{of} - {before}"),
                    Before::Growth => {
                        format!("VAR __before = {before} RETURN DIVIDE({of} - __before, __before)")
                    }
                }
            }
            Value::ToDate(a) => {
                let of = self.called(a)?;
                let date = self.name(self.g.calendar.ok_or("no calendar")?.date)?;
                format!("TOTALYTD({of}, {date})")
            }
            Value::Op(op, a, b) => op_text(*op, &self.value(a)?, &self.value(b)?),
            Value::If(a, k, b) => {
                let (a, b) = (self.value(a)?, self.value(b)?);
                format!("IF({a} > {k}, {b})")
            }
        })
    }

    fn slicer(&mut self, s: &Slicer) -> Result<String, String> {
        let kept = |x: &str, test: &str| format!("FILTER(KEEPFILTERS(VALUES({x})), {test})");
        Ok(match s {
            Slicer::Test(t) => {
                let x = self.name(t.column())?;
                match t {
                    Test::In(c, some) => {
                        let all: Vec<&str> = some
                            .iter()
                            .map(|i| self.sample(*c, *i))
                            .collect::<Result<_, _>>()?;
                        format!("TREATAS({{{}}}, {x})", all.join(", "))
                    }
                    _ => kept(x, &self.test(t, x)?),
                }
            }
            Slicer::Either(a, b) => {
                let (x, y) = (self.name(a.column())?, self.name(b.column())?);
                format!(
                    "FILTER(CROSSJOIN(ALL({x}), ALL({y})), {} || {})",
                    self.test(a, x)?,
                    self.test(b, y)?
                )
            }
            Slicer::Over(c, a, k, not) => {
                let (of, x) = (self.called(a)?, self.name(*c)?);
                let over = if *not {
                    format!("NOT({of} > {k})")
                } else {
                    format!("{of} > {k}")
                };
                kept(x, &format!("NOT(ISBLANK({x})) && {over}"))
            }
            Slicer::Best(c, a, n) => {
                let (of, x) = (self.called(a)?, self.name(*c)?);
                format!("TOPN({n}, FILTER(VALUES({x}), NOT(ISBLANK({x})) && NOT(ISBLANK({of}))), {of}, DESC)")
            }
        })
    }

    /// What a key is made of, from its column `x`; `blank`: the column may hold none.
    fn made(&self, k: &Key) -> Result<Option<String>, String> {
        let Key::Made(c, making) = k else {
            return Ok(None);
        };
        let c = self.g.col(*c)?;
        let x = c.dax.as_str();
        let made = match making {
            Making::Cut(cut) => super::forms::cut_text(cut, x),
            Making::Part(p) => format!("{}({x})", p.name()),
            Making::Bands(a, b) => {
                format!(
                    "SWITCH(TRUE(), {x} < {}, \"low\", {x} < {}, \"middle\", \"high\")",
                    a.dax, b.dax
                )
            }
            Making::Steps(n) => format!("INT(DIVIDE({x}, {n}))"),
        };
        // (the first letters of a blank are an empty text, and its year is 1899)
        Ok(Some(if c.blank {
            format!("IF(NOT(ISBLANK({x})), {made})")
        } else {
            made
        }))
    }
}

fn op_text(op: Op, a: &str, b: &str) -> String {
    match op {
        Op::Add => format!("({a} + {b})"),
        Op::Sub => format!("({a} - {b})"),
        Op::Mul => format!("({a} * {b})"),
        Op::Div => format!("DIVIDE({a}, {b})"),
    }
}

/// The DAX of a question.
pub fn text(q: &Composed, g: &Ground) -> Result<String, String> {
    let mut t = Text {
        g,
        q,
        measures: Vec::new(),
    };
    let fact = g.fact().to_string();
    let slicers: Vec<String> = q.slicers.iter().map(|s| t.slicer(s)).collect::<Result<_, _>>()?;
    let values: Vec<String> = q.values.iter().map(|v| t.value(v)).collect::<Result<_, _>>()?;
    let keys: Vec<String> = (0..q.keys.len()).map(|i| t.key(i)).collect::<Result<_, _>>()?;
    let mut defined = String::new();
    if !q.regrouped {
        for (k, name) in q.keys.iter().zip(&keys) {
            if let Some(made) = t.made(k)? {
                defined += &format!("COLUMN {name} = {made} ");
            }
        }
    }
    for (name, of) in &t.measures {
        defined += &format!("MEASURE {fact}[{name}] = {of} ");
    }
    for (i, f) in slicers.iter().enumerate() {
        defined += &format!("VAR __F{i} = {f} ");
    }
    let filters: Vec<String> = (0..slicers.len()).map(|i| format!("__F{i}")).collect();
    let listed = |names: &str| -> Vec<String> {
        let all = values.iter().enumerate();
        all.map(|(i, v)| format!("\"{names}{i}\", {v}")).collect()
    };
    let define = |defined: &str| {
        if defined.is_empty() {
            String::new()
        } else {
            format!("DEFINE {defined}")
        }
    };
    if q.keys.is_empty() {
        let row = format!("ROW({})", listed("a").join(", "));
        let table = if filters.is_empty() {
            row
        } else {
            format!("CALCULATETABLE({row}, {})", filters.join(", "))
        };
        return Ok(format!("{}EVALUATE {table}", define(&defined)));
    }
    let table = if q.regrouped {
        let mut raw: Vec<String> = Vec::new();
        let mut made = Vec::new();
        for (i, k) in q.keys.iter().enumerate() {
            raw.push(t.name(k.column())?.to_string());
            if let Some(m) = t.made(k)? {
                made.push(format!("\"k{i}\", {m}"));
            }
        }
        let args = [raw, filters, listed("v")].concat();
        defined += &format!(
            "VAR __rows = ADDCOLUMNS(SUMMARIZECOLUMNS({}), {}) ",
            args.join(", "),
            made.join(", ")
        );
        let sums: Vec<String> = (0..values.len())
            .map(|i| format!("\"a{i}\", SUMX(CURRENTGROUP(), [v{i}])"))
            .collect();
        format!("GROUPBY(__rows, {}, {})", keys.join(", "), sums.join(", "))
    } else {
        let args = [keys.clone(), filters, listed("a")].concat();
        format!("SUMMARIZECOLUMNS({})", args.join(", "))
    };
    let table = match q.kept {
        Some((i, k)) => {
            defined += &format!("VAR __groups = {table} ");
            format!("FILTER(__groups, [a{i}] > {k})")
        }
        None => table,
    };
    let mut order: Vec<(String, &str)> = Vec::new();
    if q.largest {
        order.push(("[a0]".into(), "DESC"));
    }
    order.extend(keys.iter().map(|k| (k.clone(), "ASC")));
    let by = |between: &str| {
        let all: Vec<String> = order
            .iter()
            .map(|(c, way)| format!("{c}{between}{way}"))
            .collect();
        all.join(", ")
    };
    Ok(format!(
        "{}EVALUATE TOPN({}, {table}, {}) ORDER BY {}",
        define(&defined),
        q.limit,
        by(", "),
        by(" ")
    ))
}
