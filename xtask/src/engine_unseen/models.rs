//! The models of the unseen-data bench (docs/dev/benches.md, "Data nobody tuned for"): seventeen
//! kinds of business data, each drawn from a seed. The seed draws the names, the order of the
//! rows, how many distinct values a column has, its blanks, its numbers, texts and dates, the
//! sizes of the tables and what their keys look like; the kind says how the tables are related.
//!
//! A cell is a function of the seed, the column and the row alone, and only whole-number
//! arithmetic decides it: any number of threads writes the same bytes on every platform.
//!
//! The engine's comparison with the general evaluator (`preview_eval_unseen_tests.rs`) reads this
//! file by its path, so it uses no other module of xtask than its neighbour `asks`.
//!
//! Role: create table (test)

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use bicraft_locale::calendar;
use serde_json::{Value, json};

use super::asks::{Crossed, Days, Field, Num, Other, Reach, Role, Tree, View};

/// The mixing step of splitmix64.
pub fn mix(x: u64) -> u64 {
    let mut x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Random words drawn from a seed.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    /// The words of `seed` for the use `what`: another use draws other words.
    pub fn of(seed: u64, what: &str) -> Rng {
        Rng(what.bytes().fold(mix(seed), |h, b| mix(h ^ u64::from(b))))
    }

    pub fn word(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix(self.0)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.word() % n.max(1)
    }

    /// A number of `lo..=hi`, as likely to have few digits as many.
    pub fn sized(&mut self, lo: u64, hi: u64) -> u64 {
        let (lo, hi) = (lo.max(1), hi.max(lo).max(1));
        let doublings = u64::from((hi / lo).max(1).ilog2()) + 1;
        let from = lo.saturating_mul(1 << self.below(doublings).min(40));
        from.saturating_add(self.below(from)).clamp(lo, hi)
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }

    pub fn pick<T: Copy, const N: usize>(&mut self, of: &[T; N]) -> T {
        const { assert!(N > 0) };
        of[usize::try_from(self.below(N as u64)).unwrap_or(0) % N]
    }

    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = usize::try_from(self.below(i as u64 + 1)).unwrap_or(0);
            v.swap(i, j);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// what a column holds
// ---------------------------------------------------------------------------------------------

/// Which of its values a column has on each row, as a code below the column's `card`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Codes {
    /// The row's own number: every value once.
    Row,
    /// Any value, in no order.
    Any,
    /// A few values hold most rows: a uniform draw to this power.
    Skewed(u32),
    /// Growing with the rows: the table is sorted by the column.
    Sorted,
    /// Growing, but each row lies up to this many thousandths of the table from its place.
    Nearly(u64),
    /// One value after the other, over and over.
    Round,
    /// One value for a few rows in a row, another for the next ones: a document and its lines.
    Run,
    /// A value drawn anew at each such run.
    Burst(u32),
    /// Another column's code over this many: the day of a moment, the parent of a member.
    Over(usize, u64),
    /// A value that goes with another column's.
    With(usize),
    /// One value in so many, any of these: a dimension most of whose members have no facts.
    Sparse(u64),
    /// Any value of the range another column's code has among so many: a reading beside what it measures.
    Within(usize, u64),
}

/// A stretch of a column's codes that nearly no row has, in rows that grow in number with the codes:
/// the first of them, and how many.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hole {
    pub from: u64,
    pub len: u64,
}

/// How a text is made from its number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Style {
    Short,
    /// Some hundred characters, the same but for the last ones.
    Long,
    Accented,
    /// Pairs equal but for their case, which are one value for the engine.
    Twins,
    /// 32 hexadecimal digits.
    Hex,
    /// Some forty characters, unlike in the middle alone: the name of a file.
    Middle,
    /// An address of mail, at one of [`DOMAINS`] domains.
    Mail,
    /// A reference in three parts between marks, the second one of [`LANES`]: `BK/017/00001234`.
    Marked,
}

/// The value of a code.
#[derive(Debug, Clone, PartialEq)]
pub enum Words {
    /// `first + code * step`.
    Whole {
        first: i64,
        step: i64,
    },
    /// The same in ten-thousandths, an exact decimal number.
    Money {
        first: i64,
        step: i64,
    },
    /// The same times `up` over `down`, a floating-point number.
    Real {
        first: i64,
        step: i64,
        up: f64,
        down: f64,
    },
    /// Days from a Unix day on, with or without the week-ends.
    Day {
        first: i64,
        weekdays: bool,
    },
    /// Moments, one every so many seconds from a Unix day on.
    Moment {
        first: i64,
        every: u64,
    },
    Text {
        style: Style,
        stem: &'static str,
    },
    Flag,
    /// Parts of the days of a calendar.
    Year(i64),
    YearMonth(i64),
    MonthOf(i64),
    /// The Monday of its week.
    Monday(i64),
    /// The path from the root of a tree whose members have this many children: `1|3|12`.
    Path(u64),
    /// The member's ancestor at a depth, blank above it.
    Ancestor {
        children: u64,
        depth: u32,
    },
}

/// What a query may do with a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// Joins tables; its distinct values are counted.
    Key,
    /// Almost only distinct values: counted, and listed in detail tables.
    Id,
    Group,
    Number,
    Day,
    /// Read by nothing but the queries written for it.
    Other,
}

#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub usage: Use,
    /// How many codes it draws from.
    pub card: u64,
    pub codes: Codes,
    pub words: Words,
    /// Blank rows, in thousandths.
    pub blanks: u64,
    /// The blanks go with this column's value: all the rows of one, some of another, none of a third.
    pub blanks_by: Option<usize>,
    /// The rows grow in number with the codes, but for a hole.
    pub grows: Option<Hole>,
    /// One row in so many has this number, far from all the others: a mark for what is not known.
    pub odd: Option<(u64, &'static str)>,
    salt: u64,
}

#[derive(Debug, Clone)]
pub struct Table {
    pub name: String,
    pub rows: u64,
    pub columns: Vec<Column>,
}

/// A relationship, from the table that holds many rows to the one that holds one.
#[derive(Debug, Clone, Copy)]
pub struct Link {
    pub from: (usize, usize),
    pub to: (usize, usize),
    pub active: bool,
    pub both: bool,
    /// Several rows on both sides.
    pub many: bool,
}

/// A drawn model.
#[derive(Debug, Clone)]
pub struct Model {
    /// Its kind, one of [`KINDS`].
    pub kind: &'static str,
    /// What the seed drew for it, for the reader of a report.
    pub traits: String,
    pub tables: Vec<Table>,
    pub links: Vec<Link>,
    pub calendar: Option<usize>,
    /// (table, name, expression).
    pub measures: Vec<(usize, String, String)>,
    /// The columns whose rare marks say a row of facts is not to be counted: the measures leave out
    /// the rows that have one.
    pub marks: Vec<(usize, usize)>,
    /// What the queries read, a view for each table of facts.
    pub views: Vec<View>,
}

/// Syllables that no other one starts like, so that two numbers never give one text.
const SYLLABLES: [&str; 16] = [
    "é", "ñu", "ü", "ça", "ô", "ïs", "ør", "å", "že", "ła", "ő", "ân", "ê", "ûr", "š", "ý",
];

const LONG: &str =
    "Règlement des prestations de maintenance préventive et corrective des installations du site";

/// The domains of the addresses, and the second parts of the references.
const DOMAINS: u64 = 130;
const LANES: u64 = 700;

/// What a source writes for a number it does not know.
const ODD: &str = "-9999";

/// Unix day of a Monday (1970-01-05).
const MONDAY: i64 = 4;

/// The day of a code: every day from `first`, or the days from Monday to Friday from its first Monday.
fn day_of(first: i64, weekdays: bool, code: u64) -> i64 {
    let code = i64::try_from(code).unwrap_or(0);
    if !weekdays {
        return first.saturating_add(code);
    }
    let monday = first + (MONDAY - first).rem_euclid(7);
    monday.saturating_add(code / 5 * 7 + code % 5)
}

/// The member `code`'s ancestors from the root on, itself last. The root is 0, and the parent of
/// `m` is `(m - 1) / children`.
fn ancestors(children: u64, code: u64) -> Vec<u64> {
    let mut path = vec![code];
    let mut at = code;
    while at > 0 && path.len() < 64 {
        at = (at - 1) / children.max(1);
        path.push(at);
    }
    path.reverse();
    path
}

impl Words {
    /// The name of its type for `Table.TransformColumnTypes`.
    pub fn m_type(&self) -> &'static str {
        match self {
            Words::Whole { .. } | Words::Year(_) | Words::YearMonth(_) | Words::MonthOf(_) => "Int64.Type",
            Words::Money { .. } => "Currency.Type",
            Words::Real { .. } => "type number",
            Words::Day { .. } | Words::Monday(_) => "type date",
            Words::Moment { .. } => "type datetime",
            Words::Text { .. } | Words::Path(_) | Words::Ancestor { .. } => "type text",
            Words::Flag => "type logical",
        }
    }

    pub fn is_text(&self) -> bool {
        self.m_type() == "type text"
    }

    /// Whether the values grow with their codes.
    fn ordered(&self) -> bool {
        !self.is_text() && !matches!(self, Words::Flag | Words::MonthOf(_))
    }

    /// Adds the value of `code` as a CSV cell; nothing for a blank.
    pub fn write(&self, code: u64, out: &mut String) {
        let line = |first: i64, step: i64| {
            i64::try_from(code)
                .unwrap_or(i64::MAX)
                .saturating_mul(step)
                .saturating_add(first)
        };
        let _ = match self {
            Words::Whole { first, step } => write!(out, "{}", line(*first, *step)),
            Words::Money { first, step } => {
                let n = line(*first, *step);
                let (sign, n) = (if n < 0 { "-" } else { "" }, n.unsigned_abs());
                match n % 10_000 {
                    0 => write!(out, "{sign}{}", n / 10_000),
                    f if f % 100 == 0 => write!(out, "{sign}{}.{:02}", n / 10_000, f / 100),
                    f => write!(out, "{sign}{}.{f:04}", n / 10_000),
                }
            }
            Words::Real {
                first,
                step,
                up,
                down,
            } => {
                write!(out, "{}", line(*first, *step) as f64 * up / down)
            }
            Words::Day { first, weekdays } => {
                let (y, m, d) = calendar::civil_from_days(day_of(*first, *weekdays, code));
                write!(out, "{y:04}-{m:02}-{d:02}")
            }
            Words::Moment { first, every } => {
                let s = code.saturating_mul(*every);
                let (y, m, d) = calendar::civil_from_days(day_of(*first, false, s / 86_400));
                let s = s % 86_400;
                write!(
                    out,
                    "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}",
                    s / 3600,
                    s / 60 % 60,
                    s % 60
                )
            }
            Words::Text { style, stem } => match style {
                Style::Short => write!(out, "{stem}{code}"),
                Style::Long => write!(out, "{stem} – {LONG} n° {:05}/{:03}", code / 1000, code % 1000),
                Style::Accented => {
                    out.push_str(stem);
                    out.push(' ');
                    let mut n = code + 1;
                    while n > 0 {
                        out.push_str(SYLLABLES[usize::try_from(n % 16).unwrap_or(0) % 16]);
                        n /= 16;
                    }
                    Ok(())
                }
                Style::Twins if code % 2 == 1 => write!(out, "{} {:05}", stem.to_uppercase(), code / 2),
                Style::Twins => write!(out, "{stem} {:05}", code / 2),
                Style::Middle => write!(out, "{stem}{code:09}_T1_L1TP_archive.tar"),
                Style::Hex => write!(out, "{:016x}{:016x}", mix(code), mix(code ^ 0xA5A5)),
                // (a few domains have most of the addresses)
                Style::Mail => {
                    let domain = skewed(mix(code), 2, DOMAINS);
                    write!(out, "{stem}{code}@maison{domain}.example")
                }
                Style::Marked => write!(out, "{stem}/{:03}/{code:08}", mix(code) % LANES),
            },
            Words::Flag => write!(out, "{}", code % 2 == 1),
            Words::Year(first) => {
                let (y, _, _) = calendar::civil_from_days(day_of(*first, false, code));
                write!(out, "{y}")
            }
            Words::YearMonth(first) => {
                let (y, m, _) = calendar::civil_from_days(day_of(*first, false, code));
                write!(out, "{}", y * 100 + m)
            }
            Words::MonthOf(first) => {
                let (_, m, _) = calendar::civil_from_days(day_of(*first, false, code));
                write!(out, "{m}")
            }
            Words::Monday(first) => {
                let day = day_of(*first, false, code);
                let (y, m, d) = calendar::civil_from_days(day - (day - MONDAY).rem_euclid(7));
                write!(out, "{y:04}-{m:02}-{d:02}")
            }
            Words::Path(children) => {
                for (i, m) in ancestors(*children, code).into_iter().enumerate() {
                    let _ = write!(out, "{}{}", if i > 0 { "|" } else { "" }, m + 1);
                }
                Ok(())
            }
            Words::Ancestor { children, depth } => {
                let path = ancestors(*children, code);
                match path.get(usize::try_from(*depth).unwrap_or(usize::MAX)) {
                    Some(m) => write!(out, "N{depth} {:04}", m + 1),
                    None => Ok(()),
                }
            }
        };
    }

    /// The value of `code` as DAX writes it.
    fn literal(&self, code: u64) -> String {
        let mut cell = String::new();
        self.write(code, &mut cell);
        match self {
            Words::Day { .. } | Words::Monday(_) | Words::Moment { .. } => {
                let n: Vec<&str> = cell.split(['-', 'T', ':']).collect();
                let part = |i: usize| n.get(i).map_or("0", |x| x.trim_start_matches('0'));
                let part = |i: usize| if part(i).is_empty() { "0" } else { part(i) };
                let day = format!("DATE({}, {}, {})", part(0), part(1), part(2));
                if n.len() > 3 {
                    format!("{day} + TIME({}, {}, {})", part(3), part(4), part(5))
                } else {
                    day
                }
            }
            Words::Flag => format!("{}()", cell.to_uppercase()),
            _ if self.is_text() => format!("\"{}\"", cell.replace('"', "\"\"")),
            _ => cell,
        }
    }

    /// Distinct values of `card` codes.
    pub fn distinct(&self, card: u64) -> u64 {
        match self {
            Words::Text {
                style: Style::Twins, ..
            } => card.div_ceil(2),
            Words::Flag => card.min(2),
            Words::Year(_) => card.div_ceil(366),
            Words::YearMonth(_) => card.div_ceil(31),
            Words::MonthOf(_) => 12,
            Words::Monday(_) => card.div_ceil(7),
            Words::Ancestor { children, depth } => children.saturating_pow(*depth).min(card),
            _ => card,
        }
        .max(1)
    }
}

/// `x` of `0..of` to the power `n`, over `card` values: small ones much more often.
fn skewed(word: u64, power: u32, card: u64) -> u64 {
    let x = u128::from(word >> 32);
    let mut y = x;
    for _ in 1..power.clamp(1, 8) {
        y = (y * x) >> 32;
    }
    u64::try_from((y * u128::from(card)) >> 32).unwrap_or(0)
}

/// `x` of 2^32 brought to `0..card`, the last codes much more often, those of the hole never. It
/// grows with `x`.
fn grown(x: u64, card: u64, hole: Hole) -> u64 {
    let top = u64::from(u32::MAX);
    let left = top - x.min(top);
    let y = top - ((left * left) >> 32);
    let some = card.saturating_sub(hole.len).max(1);
    let code = u64::try_from((u128::from(y) * u128::from(some)) >> 32).unwrap_or(0);
    let code = if code >= hole.from { code + hole.len } else { code };
    code.min(card.saturating_sub(1))
}

/// The first row of the run that holds row `k`: runs of 1 to 16 rows, some three on average.
fn run_start(k: u64, salt: u64) -> u64 {
    let (block, at) = (k / 16, k % 16);
    let w = mix(block ^ salt);
    let starts = (w & (w >> 20)) | 1;
    let before = starts & ((2u64 << at) - 1);
    block * 16 + u64::from(before.max(1).ilog2())
}

/// `k` of `rows`, brought to `0..card`.
fn scaled(k: u64, rows: u64, card: u64) -> u64 {
    let n = u128::from(k) * u128::from(card) / u128::from(rows.max(1));
    u64::try_from(n).unwrap_or(0).min(card.saturating_sub(1))
}

impl Table {
    fn code(&self, c: &Column, k: u64) -> u64 {
        let card = c.card.max(1);
        let w = mix(k ^ c.salt);
        if let Some(hole) = c.grows {
            let share = |at: u64| scaled(at, self.rows, 1 << 32);
            match c.codes {
                // (a few rows fall in the hole all the same)
                Codes::Any if w.is_multiple_of(2_000) => {
                    return (hole.from + (w >> 32) % hole.len.max(1)).min(card - 1);
                }
                Codes::Any => return grown(w >> 32, card, hole),
                Codes::Sorted => return grown(share(k), card, hole),
                Codes::Nearly(thousandths) => {
                    return grown(share(self.moved(k, w, thousandths)), card, hole);
                }
                _ => {}
            }
        }
        match c.codes {
            Codes::Row => k,
            Codes::Any => w % card,
            Codes::Skewed(p) => skewed(w, p, card),
            Codes::Sorted => scaled(k, self.rows, card),
            Codes::Nearly(share) => scaled(self.moved(k, w, share), self.rows, card),
            Codes::Round => k % card,
            Codes::Run => run_start(k, c.salt),
            Codes::Burst(p) => skewed(mix(run_start(k, c.salt) ^ c.salt), p, card),
            Codes::Over(of, n) => self.earlier(of, k) / n.max(1),
            Codes::With(of) => mix(self.earlier(of, k) ^ c.salt) % card,
            Codes::Sparse(n) => (w % (card / n.max(1)).max(1))
                .saturating_mul(n.max(1))
                .min(card - 1),
            Codes::Within(of, parts) => {
                let part = self.earlier(of, k) % parts.max(1);
                let width = (card / parts.max(1)).max(1);
                // (some measures vary less than others)
                let own = (width >> (mix(part ^ c.salt) % 4)).max(1);
                (part * width + w % own).min(card - 1)
            }
        }
    }

    /// The place of row `k` in a table nearly sorted, up to so many thousandths of it away.
    fn moved(&self, k: u64, w: u64, thousandths: u64) -> u64 {
        let reach = (self.rows / 1000).saturating_mul(thousandths).max(2);
        let at = (k + w % reach).saturating_sub(reach / 2);
        at.min(self.rows.saturating_sub(1))
    }

    /// Whether row `k` has no value in `c`.
    fn is_blank(&self, c: &Column, k: u64) -> bool {
        let share = match c.blanks_by {
            None => c.blanks,
            Some(of) => match mix(self.earlier(of, k) ^ c.salt) % 6 {
                0 | 1 => 1000,
                2 => 650,
                3 => 20,
                _ => 0,
            },
        };
        mix(k ^ c.salt.rotate_left(17)) % 1000 < share
    }

    /// The code of column `of`, one that follows no other.
    fn earlier(&self, of: usize, k: u64) -> u64 {
        match self.columns.get(of) {
            Some(c) if !matches!(c.codes, Codes::Over(..) | Codes::With(_) | Codes::Within(..)) => {
                self.code(c, k)
            }
            _ => k,
        }
    }

    /// Adds row `k` (from 0) as a CSV line.
    pub fn write_row(&self, k: u64, out: &mut String) {
        for (i, c) in self.columns.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            if self.is_blank(c, k) {
                continue;
            }
            match c.odd {
                Some((every, text)) if mix(k ^ c.salt.rotate_left(31)).is_multiple_of(every.max(1)) => {
                    out.push_str(text);
                }
                _ => c.words.write(self.code(c, k), out),
            }
        }
    }

    /// How a query names a column.
    pub fn field_name(&self, c: &Column) -> String {
        format!("{}[{}]", quoted(&self.name), c.name.replace(']', "]]"))
    }

    /// The files its rows are written in: consecutive rows, at most 4 M of them and some 150 MB (a
    /// query whose steps are not all read in packed columns takes files of at most 256 MB).
    pub fn parts(&self) -> u64 {
        let mut some = String::new();
        let sampled = self.rows.min(256);
        (0..sampled).for_each(|k| self.write_row(k * (self.rows / sampled.max(1)), &mut some));
        let bytes = (some.len() as u64 + sampled).saturating_mul(self.rows / sampled.max(1));
        self.rows
            .div_ceil(4_000_000)
            .max(bytes.div_ceil(150_000_000))
            .max(1)
    }
}

/// A table's name as DAX writes it.
fn quoted(name: &str) -> String {
    format!("'{}'", name.replace('\'', "''"))
}

// ---------------------------------------------------------------------------------------------
// what the seed deals to the models
// ---------------------------------------------------------------------------------------------

/// The order of a fact's rows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Order {
    None,
    /// By day, but for rows that came late or early.
    Nearly,
    ByDay,
    /// By another column than the day.
    ByOther,
}

/// The numbers a model adds up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Size {
    Small,
    /// Below zero as often as above.
    Signed,
    Tiny,
    Huge,
    /// Four exact decimals.
    Exact,
}

/// How a key looks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Keys {
    Dense,
    /// Whole numbers far apart.
    Sparse,
    Text,
}

/// What the seed deals to one model, so that the models of a run hold every case between them.
#[derive(Debug, Clone, Copy)]
pub struct Deal {
    pub order: Order,
    /// Blank rows of its attributes and numbers, in thousandths.
    pub blanks: u64,
    pub style: Style,
    pub size: Size,
    pub keys: Keys,
}

/// Deals the models of `seed` their traits: each deck is shuffled, then dealt over and over.
pub fn deal(seed: u64) -> Vec<Deal> {
    let mut r = Rng::of(seed, "deal");
    let mut orders = [
        Order::None,
        Order::None,
        Order::Nearly,
        Order::ByDay,
        Order::ByOther,
    ];
    let mut blanks = [0, 20, 300, 950];
    let mut styles = [
        Style::Short,
        Style::Long,
        Style::Accented,
        Style::Twins,
        Style::Hex,
    ];
    let mut sizes = [Size::Small, Size::Signed, Size::Tiny, Size::Huge, Size::Exact];
    let mut keys = [Keys::Dense, Keys::Sparse, Keys::Text];
    r.shuffle(&mut orders);
    r.shuffle(&mut blanks);
    r.shuffle(&mut styles);
    r.shuffle(&mut sizes);
    r.shuffle(&mut keys);
    let every = orders
        .iter()
        .cycle()
        .zip(blanks.iter().cycle())
        .zip(styles.iter().cycle())
        .zip(sizes.iter().cycle())
        .zip(keys.iter().cycle());
    let mut deals: Vec<Deal> = every
        .take(OLDER)
        .map(|((((order, blanks), style), size), keys)| Deal {
            order: *order,
            blanks: *blanks,
            style: *style,
            size: *size,
            keys: *keys,
        })
        .collect();
    r.shuffle(&mut deals);
    // the models added since have words of their own: those before them stay what they were
    let mut r = Rng::of(seed, "deal of the added");
    for _ in OLDER..KINDS.len() {
        deals.push(Deal {
            order: r.pick(&orders),
            blanks: r.pick(&[0, 20, 300]),
            style: r.pick(&styles),
            size: r.pick(&sizes),
            keys: r.pick(&keys),
        });
    }
    deals
}

/// Below so many rows a model is only checked against the general evaluator, never timed: its calendar
/// is short, and few cells are asked of it ([`super::asks::dated`]).
pub const FEW_ROWS: u64 = 1_000;

/// The kinds of models, those the bench had before the added forms ([`super::forms`]) first.
pub const KINDS: [&str; 17] = [
    "ledger", "sensors", "events", "stock", "survey", "wide", "orders", "tasks", "members", "staff", "zones",
    "claims", "calls", "meters", "captures", "gauges", "freight",
];

/// How many of them: what a seed draws for these is what it drew then.
pub const OLDER: usize = 16;

/// The model of a kind that `seed` draws, its largest table of about `rows` rows.
pub fn model(kind: &str, seed: u64, rows: u64) -> Option<Model> {
    let at = KINDS.iter().position(|k| *k == kind)?;
    let deal = *deal(seed).get(at)?;
    let mut d = Draft {
        r: Rng::of(seed, kind),
        rows: rows.max(40),
        deal,
        model: Model {
            kind: KINDS.get(at)?,
            traits: format!(
                "rows {:?}, {} ‰ blanks, {:?} texts, {:?} numbers, {:?} keys",
                deal.order, deal.blanks, deal.style, deal.size, deal.keys
            ),
            tables: Vec::new(),
            links: Vec::new(),
            calendar: None,
            measures: Vec::new(),
            marks: Vec::new(),
            views: Vec::new(),
        },
        grows: None,
    };
    match kind {
        "ledger" => d.ledger(),
        "sensors" => d.sensors(),
        "events" => d.events(),
        "stock" => d.stock(),
        "survey" => d.survey(),
        "wide" => d.wide(),
        "orders" => d.orders(),
        "tasks" => d.tasks(),
        "members" => d.members(),
        "staff" => d.staff(),
        "zones" => d.zones(),
        "claims" => d.claims(),
        "calls" => d.calls(),
        "captures" => d.captures(),
        "gauges" => d.gauges(),
        "freight" => d.freight(),
        _ => d.meters(),
    }
    Some(d.model)
}

/// `m` with the week of each day in its calendar, for the questions of dates
/// ([`super::asks::dated`]). The models of the other questions stay what they were.
pub fn with_weeks(mut m: Model) -> Model {
    let Some(at) = m.calendar else {
        return m;
    };
    let Some(t) = m.tables.get_mut(at) else {
        return m;
    };
    let Some(first) = t.columns.iter().find_map(|c| match c.words {
        Words::Day { first, .. } => Some(first),
        _ => None,
    }) else {
        return m;
    };
    t.columns.push(Column {
        name: "Week".into(),
        usage: Use::Group,
        card: t.rows,
        codes: Codes::Row,
        words: Words::Monday(first),
        blanks: 0,
        blanks_by: None,
        grows: None,
        odd: None,
        salt: 0,
    });
    let place = t.columns.len() - 1;
    let week = m.field(at, place, Reach::Near).unwrap_or_default();
    for d in m.views.iter_mut().filter_map(|v| v.days.as_mut()) {
        d.week = week.clone();
    }
    m
}

/// A model being drawn.
struct Draft {
    r: Rng,
    rows: u64,
    deal: Deal,
    model: Model,
    /// The hole of a calendar of thirty to fifty years, whose facts grow in number, and its days.
    grows: Option<(Hole, u64)>,
}

fn text(style: Style, stem: &'static str) -> Words {
    Words::Text { style, stem }
}

impl Draft {
    /// A column; its rows are its own by the salt drawn here.
    fn col(&mut self, name: &str, usage: Use, card: u64, codes: Codes, words: Words) -> Column {
        Column {
            name: name.into(),
            usage,
            card: card.max(1),
            codes,
            words,
            blanks: 0,
            blanks_by: None,
            grows: None,
            odd: None,
            salt: self.r.word(),
        }
    }

    fn table(&mut self, name: &str, rows: u64, columns: Vec<Column>) -> usize {
        self.model.tables.push(Table {
            name: name.into(),
            rows: rows.max(1),
            columns,
        });
        self.model.tables.len() - 1
    }

    /// Sizes of tables and columns, never more than half the rows.
    fn count(&mut self, lo: u64, hi: u64) -> u64 {
        let most = (self.rows / 2).max(3);
        self.r.sized(lo.min(most), hi.min(most))
    }

    /// The codes of the day column of the facts, for the order dealt.
    fn day_codes(&self) -> Codes {
        match self.deal.order {
            Order::None | Order::ByOther => Codes::Any,
            Order::Nearly => Codes::Nearly(30),
            Order::ByDay => Codes::Sorted,
        }
    }

    /// The codes of the column the facts are sorted by when it is not the day, `else_` otherwise.
    fn other_codes(&self, else_: Codes) -> Codes {
        if self.deal.order == Order::ByOther {
            Codes::Sorted
        } else {
            else_
        }
    }

    /// A key: the values both sides of a relationship draw from.
    fn key(&mut self) -> Words {
        match self.deal.keys {
            Keys::Dense => Words::Whole {
                first: i64::try_from(self.r.below(5_000)).unwrap_or(1),
                step: 1,
            },
            Keys::Sparse => Words::Whole {
                first: 1_000_000 + i64::try_from(self.r.below(5_000)).unwrap_or(1),
                step: 7 + i64::try_from(self.r.below(9_000)).unwrap_or(1),
            },
            Keys::Text => {
                let stem = self.r.pick(&["AX-", "ref/", "Zk", "n°"]);
                text(Style::Short, stem)
            }
        }
    }

    /// Numbers of the size dealt, or `size`; `rows` of them add up below what 64 bits hold.
    fn number(&mut self, name: &str, size: Option<Size>) -> Column {
        let size = size.unwrap_or(self.deal.size);
        let rows = i64::try_from(self.rows).unwrap_or(i64::MAX);
        let most = (4_000_000_000_000_000 / rows).max(1_000);
        let card = match self.r.below(3) {
            0 => self.r.sized(4, 60),
            1 => self.r.sized(1_000, 60_000),
            _ => self.r.sized(200_000, 4_000_000),
        };
        let wide = i64::try_from(card).unwrap_or(1);
        let step = |of: i64| (of / wide).max(1);
        let whole = self.r.chance(35);
        let real = self.r.chance(45);
        let words = match size {
            Size::Small if whole => Words::Whole { first: 0, step: 1 },
            Size::Small => Words::Money {
                first: 500,
                step: 100 * self.r.pick(&[1, 5, 25]),
            },
            Size::Signed if whole => Words::Whole {
                first: -wide / 2,
                step: 1,
            },
            Size::Signed if real => Words::Real {
                first: -wide / 2,
                step: 1,
                up: 1.0,
                down: 100.0,
            },
            Size::Signed => Words::Money {
                first: -wide / 2 * 100,
                step: 100,
            },
            Size::Tiny => Words::Real {
                first: 1,
                step: 3,
                up: 1.0,
                down: self.r.pick(&[1e6, 1e9, 1_073_741_824.0]),
            },
            Size::Huge if whole => Words::Whole {
                first: most / 3,
                step: step(most),
            },
            Size::Huge if real => Words::Real {
                first: 17,
                step: 1,
                up: 1.048_576e9,
                down: 1.0,
            },
            Size::Huge => Words::Money {
                first: most / 3,
                step: step(most),
            },
            Size::Exact => Words::Money {
                first: -7,
                step: 1 + 2 * self.r.pick(&[1, 16, 617]),
            },
        };
        let codes = self.r.pick(&[Codes::Any, Codes::Skewed(2), Codes::Skewed(4)]);
        let mut c = self.col(name, Use::Number, card, codes, words);
        // (a column of numbers that is almost only blank says little about sums: half of them)
        c.blanks = if self.r.chance(50) { self.deal.blanks } else { 0 };
        // (beside numbers it does not drown)
        if matches!(size, Size::Small | Size::Signed | Size::Exact) && self.r.chance(20) {
            c.odd = Some((self.r.pick(&[10, 100, 1_000]), ODD));
        }
        c
    }

    /// An attribute of `card` values, blank as often as dealt.
    fn group(&mut self, name: &str, stem: &'static str, card: u64) -> Column {
        let codes = self
            .r
            .pick(&[Codes::Any, Codes::Any, Codes::Skewed(2), Codes::Skewed(3)]);
        let style = self.deal.style;
        let mut c = self.col(name, Use::Group, card, codes, text(style, stem));
        c.blanks = self.deal.blanks;
        c
    }

    /// A table of members with a key, a name for each, and attributes. Returns its place; its key is
    /// column 0.
    fn members_of(
        &mut self,
        name: &str,
        rows: u64,
        key: &Words,
        stem: &'static str,
        attributes: &[(&str, &'static str, u64)],
    ) -> usize {
        let style = self.deal.style;
        let label = if style == Style::Twins {
            Style::Accented
        } else {
            style
        };
        let mut columns = vec![
            self.col("Id", Use::Key, rows, Codes::Row, key.clone()),
            self.col("Label", Use::Group, rows, Codes::Row, text(label, stem)),
        ];
        for (name, stem, card) in attributes {
            let c = self.group(name, stem, (*card).min(rows));
            columns.push(c);
        }
        self.table(name, rows, columns)
    }

    /// A calendar of whole years and what the facts' days are drawn from: (table, first day, days).
    fn calendar(&mut self) -> (usize, i64, u64) {
        let long = self.r.chance(25);
        self.calendar_of(long)
    }

    /// The same, of two to eight years or, a `long` one, of thirty to fifty: its facts then grow in number
    /// and miss most of a year ([`Draft::day`]).
    fn calendar_of(&mut self, long: bool) -> (usize, i64, u64) {
        let (year, years) = if long {
            (1972 + self.r.below(5), 30 + self.r.below(21))
        } else {
            (2009 + self.r.below(12), 2 + self.r.below(7))
        };
        // (the general evaluator visits every day for each day it compares with each day: a running total
        // over eight years takes it minutes, however few the facts)
        let years = if self.rows < FEW_ROWS { years.min(3) } else { years };
        let year = i64::try_from(year).unwrap_or(2009);
        let years = i64::try_from(years).unwrap_or(2);
        let first = calendar::days_from_civil(year, 1, 1);
        let days = u64::try_from(calendar::days_from_civil(year + years, 1, 1) - first).unwrap_or(365);
        let names = self.r.pick(&[
            ["Calendar", "Day", "Year", "Month", "Month number"],
            ["Dates", "Date", "Année", "Mois", "N° mois"],
            ["Kalender", "Tag", "Jahr", "Monat", "Monatsnummer"],
        ]);
        let words = [
            Words::Day {
                first,
                weekdays: false,
            },
            Words::Year(first),
            Words::YearMonth(first),
            Words::MonthOf(first),
        ];
        let columns = names
            .iter()
            .skip(1)
            .zip(words)
            .enumerate()
            .map(|(i, (n, w))| self.col(n, if i == 0 { Use::Day } else { Use::Group }, days, Codes::Row, w))
            .collect();
        let t = self.table(names.first().copied().unwrap_or("Calendar"), days, columns);
        self.model.calendar = Some(t);
        self.grows = long.then(|| {
            let from = days * (30 + self.r.below(40)) / 100;
            (Hole { from, len: 365 }, days)
        });
        (t, first, days)
    }

    /// The day of the facts, in the order dealt, with or without week-ends.
    fn day(&mut self, name: &str, first: i64, days: u64) -> Column {
        let weekdays = self.r.chance(50);
        // (the last week may lack its Friday)
        let card = if weekdays {
            (days / 7).saturating_sub(1).max(1) * 5
        } else {
            days
        };
        let codes = self.day_codes();
        let mut c = self.col(name, Use::Day, card, codes, Words::Day { first, weekdays });
        c.grows = self.grows.map(|(hole, of)| Hole {
            from: hole.from * card / of.max(1),
            len: hole.len * card / of.max(1),
        });
        c
    }

    /// A column of the facts that holds keys of table `to`, `orphans` thousandths of which it lacks.
    fn foreign(&mut self, name: &str, to: usize, codes: Codes, orphans: u64) -> Column {
        let (rows, words) = self
            .model
            .tables
            .get(to)
            .and_then(|t| Some((t.rows, t.columns.first()?.words.clone())))
            .unwrap_or((1, Words::Flag));
        let card = rows + (rows.saturating_mul(orphans) / 1000).max(u64::from(orphans > 0));
        self.col(name, Use::Key, card, codes, words)
    }

    fn link(&mut self, from: (usize, usize), to: (usize, usize)) {
        self.model.links.push(Link {
            from,
            to,
            active: true,
            both: false,
            many: false,
        });
    }

    fn last_link(&mut self, change: impl FnOnce(&mut Link)) {
        if let Some(l) = self.model.links.last_mut() {
            change(l);
        }
    }

    /// A text almost every row has its own of, or a few rows in a row share.
    fn id(&mut self, name: &str, stem: &'static str, codes: Codes) -> Column {
        let style = if self.r.chance(40) {
            Style::Hex
        } else {
            Style::Short
        };
        let rows = self.rows;
        self.col(name, Use::Id, rows, codes, text(style, stem))
    }

    // --- the kinds ---------------------------------------------------------------------------

    /// Accounting entries: signed amounts, documents of a few lines, accounts under classes.
    fn ledger(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let classes = self.members_of("Class", 9, &key, "Classe", &[]);
        let count = self.count(300, 2_500);
        let accounts = self.members_of(
            "Chart of accounts",
            count,
            &key,
            "Compte",
            &[("Nature", "nat ", 6)],
        );
        let up = self.foreign("Class id", classes, Codes::Skewed(2), 0);
        self.add_column(accounts, up, Some(classes));
        let count = self.count(8, 60);
        let entities = self.members_of("Entité", count, &key, "Société", &[("Pays", "p", 7)]);
        let name = self
            .r
            .pick(&["Écritures", "GL entries", "Journal d'écritures", "Buchungen"]);
        let labels = self.count(2_000, 80_000);
        let day = self.day("Posting date", first, days);
        let other = self.other_codes(Codes::Skewed(3));
        let columns = vec![
            day,
            self.foreign("Account", accounts, other, 0),
            self.foreign("Entity", entities, Codes::Burst(2), 0),
            self.id("Piece", "PC", Codes::Run),
            self.col(
                "Journal",
                Use::Group,
                8,
                Codes::Skewed(2),
                text(Style::Short, "JN"),
            ),
            self.number("Amount", Some(Size::Signed)),
            self.number("Amount in currency", None),
            self.col(
                "Rate",
                Use::Group,
                5,
                Codes::Skewed(2),
                Words::Money {
                    first: 0,
                    step: 5_500,
                },
            ),
            self.col(
                "Wording",
                Use::Other,
                labels,
                Codes::Any,
                text(Style::Long, "Facture"),
            ),
            self.col(
                "Cost centre",
                Use::Group,
                140,
                Codes::Any,
                text(Style::Twins, "Cc"),
            )
            .blank(700),
            self.col("Reversed", Use::Group, 2, Codes::Skewed(3), Words::Flag),
        ];
        let f = self.table(name, n, columns);
        self.link((f, 0), (cal, 0));
        self.link((f, 1), (accounts, 0));
        self.link((f, 2), (entities, 0));
        self.finish(&[f]);
    }

    /// Sensor readings: a moment on each row, devices in turn, small and large floating-point numbers.
    fn sensors(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let count = self.count(12, 90);
        let sites = self.members_of("Site", count, &key, "Station", &[("Region", "r", 9)]);
        let count = self.count(400, 5_000);
        let devices = self.members_of("Device", count, &key, "Sonde", &[("Model", "mod", 14)]);
        let up = self.foreign("Site id", sites, Codes::Any, 0);
        self.add_column(devices, up, Some(sites));
        // the moments fill the calendar
        let every = (days * 86_400 / n).max(1);
        let moments = days * 86_400 / every;
        let codes = match self.deal.order {
            Order::None | Order::ByOther => Codes::Any,
            Order::Nearly => Codes::Nearly(5),
            Order::ByDay => Codes::Sorted,
        };
        let other = self.other_codes(Codes::Round);
        let columns = vec![
            self.col("Read at", Use::Id, moments, codes, Words::Moment { first, every }),
            self.col(
                "Read on",
                Use::Day,
                days,
                Codes::Over(0, (86_400 / every).max(1)),
                Words::Day {
                    first,
                    weekdays: false,
                },
            ),
            self.foreign("Device", devices, other, 0),
            self.col(
                "Temperature",
                Use::Number,
                9_000,
                Codes::Any,
                Words::Real {
                    first: -3_000,
                    step: 1,
                    up: 1.0,
                    down: 100.0,
                },
            ),
            self.number("Pressure", Some(Size::Huge)),
            self.number("Drift", Some(Size::Tiny)),
            self.col(
                "Quality",
                Use::Group,
                12,
                Codes::Any,
                Words::Whole { first: -3, step: 1 },
            )
            .blank(950),
            self.col(
                "Alarm",
                Use::Group,
                60,
                Codes::Any,
                text(Style::Accented, "Alarme"),
            )
            .blank(950),
        ];
        let name = self.r.pick(&["Readings", "Relevés", "Messwerte"]);
        let f = self.table(name, n, columns);
        self.link((f, 1), (cal, 0));
        self.link((f, 2), (devices, 0));
        self.finish(&[f]);
    }

    /// An event log: distinct identifiers, sessions, long pages, no date table.
    fn events(&mut self) {
        let n = self.rows;
        let key = self.key();
        let count = self.count(n / 12, 1_200_000);
        let users = self.members_of(
            "User",
            count,
            &key,
            "user",
            &[("Country", "c", 60), ("Plan", "plan", 4)],
        );
        let days = 90 + self.r.below(600);
        let first = calendar::days_from_civil(2019 + i64::try_from(self.r.below(5)).unwrap_or(0), 3, 1);
        let every = (days * 86_400 / n).max(1);
        let pages = self.count(1_000, 30_000);
        let moment = match self.deal.order {
            Order::None => Codes::Any,
            Order::ByDay => Codes::Sorted,
            _ => Codes::Nearly(2),
        };
        let columns = vec![
            self.col(
                "Event id",
                Use::Id,
                n,
                Codes::Row,
                Words::Whole {
                    first: 7_000_000_000,
                    step: 3,
                },
            ),
            self.id("Session", "s-", Codes::Run),
            self.foreign("User id", users, Codes::Burst(2), 0),
            self.col(
                "At",
                Use::Id,
                days * 86_400 / every,
                moment,
                Words::Moment { first, every },
            ),
            self.col(
                "On",
                Use::Group,
                days,
                Codes::Over(3, (86_400 / every).max(1)),
                Words::Day {
                    first,
                    weekdays: false,
                },
            ),
            self.col(
                "Action",
                Use::Group,
                14,
                Codes::Skewed(3),
                text(Style::Short, "act_"),
            ),
            self.col(
                "Page",
                Use::Group,
                pages,
                Codes::Skewed(3),
                text(Style::Long, "/page"),
            ),
            self.col(
                "Duration",
                Use::Number,
                600_000,
                Codes::Skewed(4),
                Words::Whole { first: 0, step: 1 },
            )
            .blank(300),
            self.number("Revenue", None).blank(950),
        ];
        let name = self.r.pick(&["Events", "Journal web", "Klicks"]);
        let f = self.table(name, n, columns);
        self.link((f, 2), (users, 0));
        self.finish(&[f]);
    }

    /// Stock levels and movements: two facts, items under families under departments.
    fn stock(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let departments = self.members_of("Rayon", 8, &key, "Rayon", &[]);
        let count = self.count(40, 200);
        let families = self.members_of("Famille", count, &key, "Famille", &[("Saison", "S", 3)]);
        let up = self.foreign("Rayon id", departments, Codes::Any, 0);
        self.add_column(families, up, Some(departments));
        let count = self.count(1_500, 20_000);
        let items = self.members_of("Article", count, &key, "Article", &[("Marque", "mq", 90)]);
        let up = self.foreign("Famille id", families, Codes::Skewed(2), 0);
        self.add_column(items, up, Some(families));
        let price = self.number("Coût", Some(Size::Small));
        self.add_column(items, price, None);
        let count = self.count(6, 40);
        let depots = self.members_of("Dépôt", count, &key, "Dépôt", &[]);
        let day = self.day("Jour", first, days);
        let other = self.other_codes(Codes::Round);
        let columns = vec![
            day,
            self.foreign("Article", items, other, 0),
            self.foreign("Dépôt", depots, Codes::Any, 0),
            self.number("En stock", Some(Size::Signed)),
            self.number("Valeur", None),
        ];
        let levels = self.table("Niveaux de stock", n, columns);
        let day = self.day("Jour", first, days);
        let columns = vec![
            day,
            self.foreign("Article", items, Codes::Skewed(2), 0),
            self.foreign("Dépôt", depots, Codes::Skewed(2), 0),
            self.number("Quantité", Some(Size::Small)),
            self.col("Sens", Use::Group, 2, Codes::Any, Words::Flag),
        ];
        let moves = self.table("Mouvements", n / 3, columns);
        for f in [levels, moves] {
            self.link((f, 0), (cal, 0));
            self.link((f, 1), (items, 0));
            self.link((f, 2), (depots, 0));
        }
        self.finish(&[levels, moves]);
    }

    /// Survey answers: respondents in several panels, through a table between them.
    fn survey(&mut self) {
        let n = self.rows;
        let key = self.key();
        let count = self.count(n / 30, 400_000);
        let people = self.members_of(
            "Respondent",
            count,
            &key,
            "Répondant",
            &[("Age band", "a", 9), ("Town", "ville ", 3_000)],
        );
        let count = self.count(60, 300);
        let questions = self.members_of(
            "Question",
            count,
            &key,
            "Question",
            &[("Theme", "Thème", 11), ("Wave", "v", 5)],
        );
        let count = self.count(8, 45);
        let panels = self.members_of("Panel", count, &key, "Panel", &[]);
        let person = self.foreign("Respondent id", people, Codes::Any, 0);
        let panel = self.foreign("Panel id", panels, Codes::Skewed(2), 0);
        let between = self.table("Panel membership", n / 15, vec![person, panel]);
        let other = self.other_codes(Codes::Burst(1));
        let columns = vec![
            self.foreign("Respondent id", people, other, 0),
            self.foreign("Question id", questions, Codes::Any, 0),
            self.col(
                "Score",
                Use::Number,
                10,
                Codes::Skewed(1),
                Words::Whole { first: 1, step: 1 },
            )
            .blank(300),
            self.number("Weight", Some(Size::Tiny)),
            self.col(
                "Comment",
                Use::Id,
                n,
                Codes::Any,
                text(Style::Accented, "Très bien"),
            )
            .blank(950),
            self.col(
                "Answered on",
                Use::Group,
                400,
                self.day_codes(),
                Words::Day {
                    first: calendar::days_from_civil(2022, 9, 5),
                    weekdays: true,
                },
            ),
            self.col(
                "Channel",
                Use::Group,
                4,
                Codes::Skewed(2),
                text(Style::Twins, "Web"),
            ),
        ];
        let f = self.table("Answers", n, columns);
        self.link((f, 0), (people, 0));
        self.link((f, 1), (questions, 0));
        self.link((between, 0), (people, 0));
        self.last_link(|l| l.both = true);
        self.link((between, 1), (panels, 0));
        self.finish(&[f]);
        self.add_through(0, panels, 1);
        self.set_crossed(0, people, 1, panels);
    }

    /// One table of 200 columns, no dimension.
    fn wide(&mut self) {
        let n = self.rows;
        let first = calendar::days_from_civil(2015 + i64::try_from(self.r.below(8)).unwrap_or(0), 1, 1);
        let mut columns = Vec::new();
        for i in 0..200u64 {
            let name = format!("{} {i:03}", self.r.pick(&["Champ", "Field", "Merkmal", "x"]));
            // blanks from none to 95 %, whatever the model was dealt
            let blanks = self.r.pick(&[0, 0, 10, 120, 500, 950]);
            let c = match self.r.below(10) {
                0..=2 => {
                    let size = self
                        .r
                        .pick(&[Size::Small, Size::Signed, Size::Tiny, Size::Huge, Size::Exact]);
                    self.number(&name, Some(size))
                }
                3..=5 => {
                    let style = self
                        .r
                        .pick(&[Style::Short, Style::Accented, Style::Twins, Style::Long]);
                    let card = self.count(2, 3_000);
                    let codes = self.r.pick(&[Codes::Any, Codes::Skewed(3), Codes::Burst(2)]);
                    self.col(&name, Use::Group, card, codes, text(style, "val"))
                }
                6 | 7 => {
                    let card = self.count(2, 500);
                    self.col(
                        &name,
                        Use::Group,
                        card,
                        Codes::Any,
                        Words::Whole { first: -5, step: 1 },
                    )
                }
                8 => {
                    let codes = self.day_codes();
                    let day = Words::Day {
                        first,
                        weekdays: self.r.chance(50),
                    };
                    self.col(&name, Use::Group, 700, codes, day)
                }
                _ => self.col(&name, Use::Group, 2, Codes::Any, Words::Flag),
            };
            columns.push(c.blank(blanks));
        }
        // one identifier: 200 columns of them would be a table of texts
        let id = self.id("Reference", "R", Codes::Row);
        columns.push(id);
        let f = self.table("Export", n, columns);
        self.finish(&[f]);
    }

    /// Orders, shipments and returns: three facts that share a calendar, products and customers.
    fn orders(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let count = self.count(3_000, 40_000);
        let products = self.members_of(
            "Product",
            count,
            &key,
            "Produit",
            &[("Range", "gamme ", 25), ("Brand", "b", 300)],
        );
        let cost = self.number("Unit cost", Some(Size::Exact));
        self.add_column(products, cost, None);
        let count = self.count(n / 40, 500_000);
        let customers = self.members_of(
            "Customer",
            count,
            &key,
            "Client",
            &[("City", "City ", 4_000), ("Segment", "seg", 5)],
        );
        let mut facts = Vec::new();
        for (name, rows, what) in [
            ("Order lines", n, "Units"),
            ("Shipments", n / 2, "Parcels"),
            ("Returns", n / 12, "Returned"),
        ] {
            let day = self.day("Day", first, days);
            let other = self.other_codes(Codes::Skewed(3));
            let columns = vec![
                day,
                self.foreign("Product id", products, other, 0),
                self.foreign("Customer id", customers, Codes::Skewed(2), 0),
                self.number(what, Some(Size::Small)),
                self.number("Value", None),
                self.col("Mode", Use::Group, 6, Codes::Any, text(Style::Short, "m")),
            ];
            let f = self.table(name, rows, columns);
            self.link((f, 0), (cal, 0));
            self.link((f, 1), (products, 0));
            self.link((f, 2), (customers, 0));
            facts.push(f);
        }
        self.finish(&facts);
    }

    /// Tasks with three dates on one calendar, two of them inactive.
    fn tasks(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let count = self.count(20, 120);
        let teams = self.members_of("Team", count, &key, "Équipe", &[("Division", "d", 6)]);
        let other = self.other_codes(Codes::Skewed(2));
        let opened = self.day("Opened", first, days);
        let whole = Words::Day {
            first,
            weekdays: false,
        };
        let columns = vec![
            opened,
            self.col("Due", Use::Other, days, Codes::Any, whole.clone()),
            self.col("Closed", Use::Other, days, Codes::Any, whole).blank(400),
            self.foreign("Team id", teams, other, 0),
            self.col(
                "Priority",
                Use::Group,
                4,
                Codes::Skewed(2),
                text(Style::Short, "P"),
            ),
            self.id("Task", "T-", Codes::Row),
            self.col(
                "Effort",
                Use::Number,
                160,
                Codes::Skewed(3),
                Words::Real {
                    first: 1,
                    step: 1,
                    up: 1.0,
                    down: 4.0,
                },
            ),
            self.number("Budget", None),
        ];
        let name = self.r.pick(&["Tasks", "Tickets", "Aufgaben"]);
        let f = self.table(name, n, columns);
        self.link((f, 0), (cal, 0));
        for c in [1, 2] {
            self.link((f, c), (cal, 0));
            self.last_link(|l| l.active = false);
        }
        self.link((f, 3), (teams, 0));
        self.finish(&[f]);
    }

    /// Contributions of members: the dimension has four times the rows of the facts.
    fn members(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let members = self.members_of(
            "Member",
            n,
            &key,
            "Adhérent",
            &[("Town", "Ville ", 6_000), ("Status", "st", 5)],
        );
        let born = self.col(
            "Born on",
            Use::Group,
            25_000,
            Codes::Any,
            Words::Day {
                first: calendar::days_from_civil(1931, 1, 1),
                weekdays: false,
            },
        );
        self.add_column(members, born, None);
        let day = self.day("Paid on", first, days);
        let other = self.other_codes(Codes::Any);
        let columns = vec![
            day,
            self.foreign("Member id", members, other, 30),
            self.number("Contribution", None),
            self.col("Means", Use::Group, 5, Codes::Skewed(2), text(Style::Short, "mp")),
        ];
        let f = self.table("Contributions", n / 4, columns);
        self.link((f, 0), (cal, 0));
        self.link((f, 1), (members, 0));
        self.finish(&[f]);
    }

    /// Hours of a staff that is a tree: each member has a manager.
    fn staff(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let count = self.count(900, 9_000);
        let children = 4 + self.r.below(5);
        let key = Words::Whole { first: 1, step: 1 };
        let staff = self.members_of("Staff", count, &key, "Salarié", &[("Grade", "g", 12)]);
        let path = self.col("Path", Use::Other, count, Codes::Row, Words::Path(children));
        self.add_column(staff, path, None);
        for depth in 1..=4 {
            let c = self.col(
                &format!("Level {depth}"),
                Use::Group,
                count,
                Codes::Row,
                Words::Ancestor { children, depth },
            );
            self.add_column(staff, c, None);
        }
        let day = self.day("Worked on", first, days);
        let other = self.other_codes(Codes::Any);
        let columns = vec![
            day,
            self.foreign("Staff id", staff, other, 0),
            self.col(
                "Hours",
                Use::Number,
                48,
                Codes::Any,
                Words::Real {
                    first: 1,
                    step: 1,
                    up: 1.0,
                    down: 4.0,
                },
            ),
            self.number("Cost", None),
            self.group("Project", "Projet ", 700),
        ];
        let f = self.table("Timesheets", n, columns);
        self.link((f, 0), (cal, 0));
        self.link((f, 1), (staff, 0));
        self.finish(&[f]);
        let member = 2 + self.r.below(children);
        if let Some(v) = self.model.views.first_mut() {
            v.tree = Some(Tree {
                table: "'Staff'".into(),
                condition: format!("PATHCONTAINS('Staff'[Path], {member})"),
                member,
            });
        }
    }

    /// Sales by zone and the people who cover the zones, several on both sides.
    fn zones(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let zones = self.count(40, 900);
        let people = self.count(15, 200);
        let cover = zones * 3;
        let zone = self.col("Zone", Use::Key, zones, Codes::Any, key.clone());
        let mut person = self.group("Seller", "Vendeur ", people);
        person.blanks = 0;
        let columns = vec![
            zone,
            person,
            self.col("Office", Use::Group, 12, Codes::With(1), text(Style::Short, "o")),
        ];
        let coverage = self.table("Coverage", cover, columns);
        let day = self.day("Sold on", first, days);
        let other = self.other_codes(Codes::Skewed(2));
        let columns = vec![
            day,
            // (one zone in thirty has nobody)
            self.col("Zone", Use::Key, zones + zones / 30 + 1, other, key),
            self.number("Turnover", None),
            self.number("Visits", Some(Size::Small)),
            self.group("Product line", "ligne", 35),
        ];
        let name = self.r.pick(&["Zone sales", "Ventes par zone"]);
        let f = self.table(name, n, columns);
        self.link((f, 0), (cal, 0));
        self.link((f, 1), (coverage, 0));
        self.last_link(|l| l.many = true);
        self.finish(&[f]);
        self.add_through(0, coverage, 1);
        self.add_through(0, coverage, 2);
    }

    /// Claims whose policy or provider is often missing from its table, or not given.
    fn claims(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let count = self.count(n / 10, 900_000);
        let policies = self.members_of(
            "Policy",
            count,
            &key,
            "Contrat",
            &[("Cover", "garantie ", 18), ("Broker", "courtier ", 700)],
        );
        let count = self.count(500, 6_000);
        let providers = self.members_of("Provider", count, &key, "Prestataire", &[("Trade", "tr", 22)]);
        let day = self.day("Declared on", first, days);
        let other = self.other_codes(Codes::Any);
        let columns = vec![
            day,
            self.foreign("Policy id", policies, other, 200),
            self.foreign("Provider id", providers, Codes::Skewed(2), 40)
                .blank(100),
            self.number("Claimed", Some(Size::Exact)),
            self.number("Settled", None),
            self.id("Claim", "SIN", Codes::Row),
            self.group("Cause", "cause ", 45),
        ];
        let f = self.table("Sinistres", n, columns);
        self.link((f, 0), (cal, 0));
        self.link((f, 1), (policies, 0));
        self.link((f, 2), (providers, 0));
        self.finish(&[f]);
    }

    /// Calls between cells and plans, the cells filtered by their calls too.
    fn calls(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let count = self.count(20, 80);
        let areas = self.members_of("Area", count, &key, "Zone", &[]);
        let count = self.count(300, 4_000);
        let cells = self.members_of("Cell", count, &key, "Antenne", &[("Band", "MHz ", 7)]);
        let up = self.foreign("Area id", areas, Codes::Any, 0);
        self.add_column(cells, up, Some(areas));
        let plans = self.members_of("Tariff", 30, &key, "Forfait", &[("Family", "f", 4)]);
        let day = self.day("Day", first, days);
        let other = self.other_codes(Codes::Skewed(2));
        let callers = n / 2 + 1;
        let columns = vec![
            day,
            self.foreign("Cell id", cells, other, 0),
            self.foreign("Tariff id", plans, Codes::Burst(2), 0),
            self.col(
                "Caller",
                Use::Id,
                callers,
                Codes::Any,
                Words::Whole {
                    first: 33_600_000_000,
                    step: 11,
                },
            ),
            self.col(
                "Seconds",
                Use::Number,
                7_200,
                Codes::Skewed(4),
                Words::Whole { first: 0, step: 1 },
            ),
            self.number("Charge", None),
            self.col("Roaming", Use::Group, 2, Codes::Skewed(4), Words::Flag),
        ];
        let f = self.table("Appels", n, columns);
        self.link((f, 0), (cal, 0));
        self.link((f, 1), (cells, 0));
        self.last_link(|l| l.both = true);
        self.link((f, 2), (plans, 0));
        self.finish(&[f]);
        self.set_crossed(0, cells, 1, plans);
    }

    /// Meters read every half-hour, an index that only grows, and the weather beside them.
    fn meters(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let count = self.count(200, 3_000);
        let meters = self.members_of(
            "Meter",
            count,
            &key,
            "Compteur",
            &[("Usage", "u", 8), ("Town", "Commune ", 400)],
        );
        // half-hours of the calendar; the rows of a meter follow each other
        let slots = days * 48;
        let other = self.other_codes(Codes::Sorted);
        let columns = vec![
            self.col(
                "Slot",
                Use::Other,
                slots,
                Codes::Any,
                Words::Moment { first, every: 1_800 },
            ),
            self.col(
                "Day",
                Use::Day,
                days,
                Codes::Over(0, 48),
                Words::Day {
                    first,
                    weekdays: false,
                },
            ),
            self.foreign("Meter id", meters, other, 0),
            self.col(
                "Index",
                Use::Number,
                n,
                Codes::Sorted,
                Words::Whole {
                    first: 100_000_000,
                    step: 17,
                },
            ),
            self.number("Consumed", Some(Size::Tiny)),
            self.number("Billed", None),
            self.col("Peak", Use::Group, 2, Codes::Over(0, 7), Words::Flag),
        ];
        let f = self.table("Relevés de compteurs", n, columns);
        let columns = vec![
            self.col(
                "Day",
                Use::Day,
                days,
                Codes::Row,
                Words::Day {
                    first,
                    weekdays: false,
                },
            ),
            self.col(
                "Degrees",
                Use::Number,
                500,
                Codes::Any,
                Words::Real {
                    first: -120,
                    step: 1,
                    up: 1.0,
                    down: 10.0,
                },
            ),
            self.col("Sky", Use::Group, 5, Codes::Any, text(Style::Short, "ciel ")),
        ];
        let weather = self.table("Weather", days, columns);
        self.link((f, 1), (cal, 0));
        self.link((f, 2), (meters, 0));
        self.link((weather, 0), (cal, 0));
        self.finish(&[f, weather]);
    }

    /// The register of what a few satellites took: thirty to fifty years that grow, two coordinates with nearly
    /// a value for each row, names made from one another, a mark for what nobody measured.
    fn captures(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar_of(true);
        let key = self.key();
        let count = self.count(2_000, 40_000);
        let places = self.members_of("Place", count, &key, "Lieu", &[("Orbit", "o", 230)]);
        let crafts = self.members_of("Craft", 7, &key, "Engin", &[]);
        let day = self.day("Taken on", first, days);
        let other = self.other_codes(Codes::Skewed(2));
        let stem = self.r.pick(&["LC08_", "s2a/", "Obj-"]);
        // degrees over the whole range, whatever the number of values
        let degrees = |card: u64, most: i64| Words::Real {
            first: -most * 1_000_000,
            step: (2 * most * 1_000_000 / i64::try_from(card.max(1)).unwrap_or(1)).max(1),
            up: 1.0,
            down: 1e6,
        };
        let (many, more) = ((n / 6).max(3), (n / 2).max(3));
        let mut cloud = self.col(
            "Cloud",
            Use::Number,
            101,
            Codes::Skewed(2),
            Words::Real {
                first: 0,
                step: 1,
                up: 1.0,
                down: 1.0,
            },
        );
        cloud.odd = Some((12, "-1"));
        let columns = vec![
            day,
            self.foreign("Place id", places, other, 0),
            self.foreign("Craft id", crafts, Codes::Skewed(2), 0),
            self.col("Scene", Use::Id, n, Codes::Row, text(Style::Short, stem)),
            self.col(
                "Product",
                Use::Id,
                n,
                Codes::Over(3, 1),
                text(Style::Middle, stem),
            ),
            self.col(
                "Address",
                Use::Id,
                n,
                Codes::Over(3, 1),
                text(Style::Middle, "store://archive/collection-01/scenes/of-the-day/"),
            ),
            self.col("North", Use::Other, many, Codes::Any, degrees(many, 80)),
            self.col("West", Use::Other, more, Codes::Any, degrees(more, 180)),
            cloud,
            self.col(
                "Bytes",
                Use::Number,
                4_000_000,
                Codes::Skewed(2),
                Words::Whole {
                    first: 1_000_000,
                    step: 977,
                },
            ),
            self.col("Level", Use::Group, 3, Codes::Skewed(3), text(Style::Short, "L")),
        ];
        let f = self.table("Captures", n, columns);
        self.link((f, 0), (cal, 0));
        self.link((f, 1), (places, 0));
        self.link((f, 2), (crafts, 0));
        self.finish(&[f]);
        let field = |c: usize| self.model.field(f, c, Reach::Fact);
        let area = field(6).zip(field(7));
        if let Some(v) = self.model.views.first_mut() {
            v.area = area;
        }
    }

    /// Readings of all kinds in one column of values, most stations silent, no hour from some sources, and a
    /// rare mark on the readings that failed, which every measure leaves out.
    fn gauges(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let count = self.count(2_000, 130_000);
        let stations = self.members_of(
            "Gauge",
            count,
            &key,
            "Poste",
            &[("Country", "pays ", 200), ("State", "e", 70)],
        );
        const ELEMENTS: u64 = 44;
        let elements = self.members_of("Element", ELEMENTS, &key, "Mesure", &[("Family", "fam", 5)]);
        let day = self.day("Day", first, days);
        let other = self.other_codes(Codes::Sparse(5));
        let mut value = self.col(
            "Reading",
            Use::Number,
            ELEMENTS * 1_000,
            Codes::Within(2, ELEMENTS),
            Words::Whole {
                first: -5_000,
                step: 1,
            },
        );
        value.odd = Some((1_000, ODD));
        let mut hour = self
            .col(
                "Hour",
                Use::Group,
                24,
                Codes::Any,
                Words::Whole { first: 0, step: 1 },
            )
            .blank(500);
        hour.blanks_by = Some(5);
        let columns = vec![
            day,
            self.foreign("Gauge id", stations, other, 0),
            self.foreign("Element id", elements, Codes::Skewed(2), 0),
            value,
            self.col("Mark", Use::Group, 14, Codes::Any, text(Style::Short, "q"))
                .blank(998),
            self.col(
                "Source",
                Use::Group,
                13,
                Codes::Skewed(2),
                text(Style::Short, "src"),
            ),
            hour,
            self.number("Charge", None),
        ];
        let f = self.table("Observations", n, columns);
        self.link((f, 0), (cal, 0));
        self.link((f, 1), (stations, 0));
        self.link((f, 2), (elements, 0));
        self.model.marks.push((f, 4));
        self.finish(&[f]);
    }

    /// Bookings of freight: nine tables, three of them behind others, and ports reached by where a booking
    /// leaves from and, inactive, by where it goes.
    fn freight(&mut self) {
        let n = self.rows;
        let (cal, first, days) = self.calendar();
        let key = self.key();
        let count = self.count(40, 180);
        let countries = self.members_of("Country", count, &key, "Pays", &[("Continent", "cont", 6)]);
        let count = self.count(300, 3_000);
        let ports = self.members_of("Port", count, &key, "Port", &[("Class", "cl", 5)]);
        let up = self.foreign("Country id", countries, Codes::Skewed(2), 0);
        self.add_column(ports, up, Some(countries));
        let count = self.count(30, 200);
        let owners = self.members_of("Owner", count, &key, "Armateur", &[("Alliance", "al", 5)]);
        let count = self.count(300, 5_000);
        let ships = self.members_of("Ship", count, &key, "Navire", &[("Type", "ty", 8)]);
        let up = self.foreign("Owner id", owners, Codes::Skewed(2), 0);
        self.add_column(ships, up, Some(owners));
        let count = self.count(20, 97);
        let chapters = self.members_of("Chapter", count, &key, "Chapitre", &[("Section", "sec", 12)]);
        let count = self.count(1_000, 8_000);
        let goods = self.members_of("Goods", count, &key, "Marchandise", &[("Hazard", "h", 4)]);
        let up = self.foreign("Chapter id", chapters, Codes::Any, 0);
        self.add_column(goods, up, Some(chapters));
        let count = self.count(n / 50, 300_000);
        let shippers = self.members_of("Shipper", count, &key, "Chargeur", &[("Sector", "sect", 25)]);
        let mail = self.col(
            "Contact",
            Use::Group,
            count,
            Codes::Row,
            text(Style::Mail, "contact"),
        );
        self.add_column(shippers, mail, None);
        let day = self.day("Booked on", first, days);
        let other = self.other_codes(Codes::Skewed(2));
        let columns = vec![
            day,
            self.foreign("Ship id", ships, Codes::Burst(2), 0),
            self.foreign("Goods id", goods, other, 0),
            self.foreign("Shipper id", shippers, Codes::Skewed(2), 0),
            self.foreign("From port", ports, Codes::Skewed(2), 0),
            self.foreign("To port", ports, Codes::Any, 0),
            self.col("Booking", Use::Id, n, Codes::Row, text(Style::Marked, "BK")),
            self.number("Weight", Some(Size::Small)),
            self.number("Charge", None),
            self.col("Terms", Use::Group, 11, Codes::Skewed(2), text(Style::Short, "T")),
        ];
        let name = self.r.pick(&["Bookings", "Expéditions", "Frachten"]);
        let f = self.table(name, n, columns);
        for (c, to) in [
            (0, cal),
            (1, ships),
            (2, goods),
            (3, shippers),
            (4, ports),
            (5, ports),
        ] {
            self.link((f, c), (to, 0));
        }
        self.last_link(|l| l.active = false);
        self.finish(&[f]);
        let named = |t: usize, c: usize| {
            let t = self.model.tables.get(t)?;
            Some(t.field_name(t.columns.get(c)?))
        };
        let by = self.model.field(countries, 1, Reach::Far);
        if let (Some(by), Some(from), Some(to)) = (by, named(f, 5), named(ports, 0))
            && let Some(v) = self.model.views.first_mut()
        {
            v.roles.push(Role { by, from, to });
        }
    }

    // --- the views ---------------------------------------------------------------------------

    /// Adds a column to a table, and its relationship when it is a key of `to`.
    fn add_column(&mut self, table: usize, c: Column, to: Option<usize>) {
        let Some(t) = self.model.tables.get_mut(table) else {
            return;
        };
        t.columns.push(c);
        let at = t.columns.len() - 1;
        if let Some(to) = to {
            self.link((table, at), (to, 0));
        }
    }

    /// The model's measures, and the view of each table of `facts`.
    fn finish(&mut self, facts: &[usize]) {
        for &f in facts {
            let Some(t) = self.model.tables.get(f) else {
                continue;
            };
            let marks = self.model.marks.iter().filter(|m| m.0 == f);
            let mark = marks.filter_map(|m| t.columns.get(m.1)).next();
            let sum = |c: &Column| {
                let sum = format!("SUM({})", t.field_name(c));
                match mark {
                    Some(m) => format!("CALCULATE({sum}, KEEPFILTERS(ISBLANK({})))", t.field_name(m)),
                    None => sum,
                }
            };
            let sums: Vec<_> = t
                .columns
                .iter()
                .filter(|c| c.usage == Use::Number)
                .take(3)
                .map(|c| (f, format!("Total {} {f}", c.name), sum(c)))
                .collect();
            self.model.measures.extend(sums);
        }
        for &f in facts {
            let view = self.model.view(f);
            self.model.views.push(view);
        }
        // two facts in one visual: the first ones, by what filters both
        let (Some(first), Some(second)) = (self.model.views.first(), self.model.views.get(1)) else {
            return;
        };
        let shared = (0..first.by.len())
            .filter(|i| {
                let name = first.by.get(*i).map(|f| &f.name);
                second.by.iter().any(|g| Some(&g.name) == name)
            })
            .collect();
        let other = second.nums.first().map(|n| Other {
            sum: n.sum(),
            rows: second.rows,
            shared,
        });
        if let Some(v) = self.model.views.first_mut() {
            v.other = other;
        }
    }

    /// Lets the queries of view `view` group by a column that reaches the facts through several rows.
    fn add_through(&mut self, view: usize, table: usize, column: usize) {
        let field = self.model.field(table, column, Reach::Many);
        if let (Some(v), Some(f)) = (self.model.views.get_mut(view), field) {
            v.by.push(f);
        }
    }

    /// Lets them count the members of a table that a relationship both ways filters, by the
    /// attributes of table `by`.
    fn set_crossed(&mut self, view: usize, table: usize, column: usize, by: usize) {
        let Some(count) = self.model.field(table, column, Reach::Many) else {
            return;
        };
        let by = self.model.field(by, 1, Reach::Many);
        if let (Some(v), Some(by)) = (self.model.views.get_mut(view), by) {
            v.crossed = Some(Crossed {
                count: format!("DISTINCTCOUNT({})", count.name),
                by,
            });
        }
    }
}

impl Column {
    fn blank(mut self, thousandths: u64) -> Column {
        self.blanks = thousandths.min(1000);
        self
    }
}

// ---------------------------------------------------------------------------------------------
// what the queries read
// ---------------------------------------------------------------------------------------------

/// How many values of a column the filters choose from.
const SAMPLES: u64 = 9;

impl Model {
    /// How many codes the rows of `t` give column `c`.
    pub fn codes_of(t: &Table, c: &Column) -> u64 {
        match c.codes {
            Codes::Row | Codes::Run => t.rows,
            _ => c.card,
        }
    }

    /// The values of a column the filters choose from: their codes, and how DAX writes them.
    pub fn samples(t: &Table, c: &Column) -> Vec<(u64, String)> {
        let last = Self::codes_of(t, c).saturating_sub(1);
        // (an ancestor is blank above its depth: the deepest members have one)
        let from = if matches!(c.words, Words::Ancestor { .. }) {
            last / 2
        } else {
            0
        };
        let mut samples: Vec<(u64, String)> = Vec::new();
        for i in 0..SAMPLES {
            let code = from + (last - from) * i / (SAMPLES - 1);
            let code = if c.codes == Codes::Run {
                run_start(code, c.salt)
            } else {
                code
            };
            let code = match c.codes {
                Codes::Sparse(n) => code - code % n.max(1),
                _ => code,
            };
            let l = c.words.literal(code);
            if !samples.iter().any(|(_, known)| *known == l) {
                samples.push((code, l));
            }
        }
        samples
    }

    /// A value one row in some two thousand reaches, or fewer: its code, and how DAX writes it.
    pub fn high(t: &Table, c: &Column) -> (u64, String) {
        let last = Self::codes_of(t, c).saturating_sub(1);
        let code = last - last / 2_000;
        (code, c.words.literal(code))
    }

    /// How many values the rows of `t` give column `c`.
    pub fn distinct_of(t: &Table, c: &Column) -> u64 {
        let codes = Self::codes_of(t, c);
        let codes = match c.codes {
            Codes::Sparse(n) => codes / n.max(1),
            _ => codes,
        };
        c.words.distinct(codes.max(1)).min(t.rows)
    }

    pub fn field(&self, table: usize, column: usize, reach: Reach) -> Option<Field> {
        let t = self.tables.get(table)?;
        let c = t.columns.get(column)?;
        let samples = Self::samples(t, c)
            .into_iter()
            .map(|(_, l)| l)
            .collect::<Vec<_>>();
        let piece = match c.words {
            Words::Text {
                style: Style::Accented,
                ..
            } => Some("ñu".to_string()),
            // (a few rows in ten thousand: what somebody types to find one)
            Words::Text { style, .. } if c.usage == Use::Id => {
                Some(if style == Style::Hex { "a7c" } else { "4217" }.to_string())
            }
            Words::Text { .. } | Words::Ancestor { .. } => Some("3".to_string()),
            _ => None,
        };
        // no more values than rows
        let distinct = Self::distinct_of(t, c);
        Some(Field {
            name: t.field_name(c),
            distinct,
            reach,
            ordered: c.words.ordered() && samples.len() > 2,
            samples,
            piece,
            blanks: c.blanks > 0,
            // (a run gives a document's lines one value, though there are as many codes as rows)
            unique: c.blanks == 0 && c.codes == Codes::Row,
        })
    }

    /// What the queries over the facts of table `f` may read.
    fn view(&self, f: usize) -> View {
        let mut v = View {
            fact: self.tables.get(f).map(|t| quoted(&t.name)).unwrap_or_default(),
            rows: self.tables.get(f).map_or(0, |t| t.rows),
            ..View::default()
        };
        // the tables that filter the facts, with how they reach them
        let mut near = vec![(f, Reach::Fact)];
        let mut at = 0;
        while let Some(&(t, reach)) = near.get(at) {
            at += 1;
            for l in &self.links {
                if l.from.0 == t && l.active && !l.many && !near.iter().any(|(n, _)| *n == l.to.0) {
                    let next = if reach == Reach::Fact {
                        Reach::Near
                    } else {
                        Reach::Far
                    };
                    near.push((l.to.0, next));
                }
            }
        }
        for (table, reach) in near {
            let Some(t) = self.tables.get(table) else {
                continue;
            };
            for (i, c) in t.columns.iter().enumerate() {
                let Some(field) = self.field(table, i, reach) else {
                    continue;
                };
                let calendar = Some(table) == self.calendar;
                match (c.usage, reach) {
                    (Use::Group, _) => v.by.push(field),
                    (Use::Key | Use::Id, Reach::Fact) => v.ids.push(field),
                    (Use::Number, Reach::Fact) => v.nums.push(Num {
                        column: field.name.clone(),
                        measure: self
                            .measures
                            .iter()
                            .find(|(at, name, _)| *at == f && *name == format!("Total {} {f}", c.name))
                            .map(|(_, name, _)| format!("[{name}]")),
                        middle: field
                            .samples
                            .get(field.samples.len() / 2)
                            .cloned()
                            .unwrap_or_default(),
                        high: Self::high(t, c).1,
                        real: c.words.m_type() == "type number",
                    }),
                    (Use::Number, _) => v.prices.push(field.name),
                    (Use::Day, _) if calendar => {
                        v.days = Some(Days {
                            date: field,
                            year: self.field(table, 1, reach).unwrap_or_default(),
                            month: self.field(table, 2, reach).unwrap_or_default(),
                            week: Field::default(),
                            inactive: self.inactive(f, table),
                        });
                    }
                    _ => {}
                }
            }
        }
        v
    }

    /// The columns of `f` with an inactive relationship to the calendar.
    fn inactive(&self, f: usize, calendar: usize) -> Vec<String> {
        self.links
            .iter()
            .filter(|l| !l.active && l.from.0 == f && l.to.0 == calendar)
            .filter_map(|l| {
                let t = self.tables.get(f)?;
                Some(t.field_name(t.columns.get(l.from.1)?))
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// files
// ---------------------------------------------------------------------------------------------

/// The file of part `part` of table `table`.
pub fn part_file(dir: &Path, table: usize, part: u64) -> PathBuf {
    dir.join(format!("t{table}_{part}.csv"))
}

/// Writes the tables of `m` as CSV files in `dir`, on `threads` threads.
pub fn write_csv(m: &Model, dir: &Path, threads: usize) -> Result<(), String> {
    let jobs: Vec<(usize, u64)> = m
        .tables
        .iter()
        .enumerate()
        .flat_map(|(i, t)| (0..t.parts()).map(move |p| (i, p)))
        .collect();
    let next = AtomicUsize::new(0);
    let work = || -> Result<(), String> {
        while let Some(&(table, part)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
            let Some(t) = m.tables.get(table) else {
                continue;
            };
            let path = part_file(dir, table, part);
            write_part(t, part, &path).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    };
    std::thread::scope(|s| {
        let all: Vec<_> = (0..threads.max(1)).map(|_| s.spawn(work)).collect();
        all.into_iter().try_for_each(|h| {
            h.join()
                .unwrap_or_else(|_| Err("a thread writing the data stopped".into()))
        })
    })
}

/// Writes part `part` of a table as a CSV file.
pub fn write_part(t: &Table, part: u64, path: &Path) -> std::io::Result<()> {
    let per = t.rows.div_ceil(t.parts());
    let from = part.saturating_mul(per);
    let mut w = BufWriter::with_capacity(1 << 20, std::fs::File::create(path)?);
    let names: Vec<&str> = t.columns.iter().map(|c| c.name.as_str()).collect();
    writeln!(w, "{}", names.join(","))?;
    let mut line = String::with_capacity(256);
    for k in from..from.saturating_add(per).min(t.rows) {
        line.clear();
        t.write_row(k, &mut line);
        line.push('\n');
        w.write_all(line.as_bytes())?;
    }
    w.flush()
}

/// The Power Query expression that reads the columns `kept` of a table's Parquet file, whose columns have the
/// model's names and types: a fixed decimal alone is a plain number to Power Query until its type is set.
fn parquet_text(t: &Table, kept: &[usize], path: &Path) -> String {
    let columns: Vec<&Column> = kept.iter().filter_map(|c| t.columns.get(*c)).collect();
    let file = path.display().to_string().replace('"', "\"\"");
    let mut steps = vec![format!("Source = Parquet.Document(File.Contents(\"{file}\"))")];
    let mut last = "Source";
    if columns.len() < t.columns.len() {
        let names: Vec<String> = columns.iter().map(|c| format!("\"{}\"", c.name)).collect();
        steps.push(format!(
            "Kept = Table.SelectColumns({last}, {{{}}})",
            names.join(", ")
        ));
        last = "Kept";
    }
    let fixed = columns.iter().filter(|c| c.words.m_type() == "Currency.Type");
    let fixed: Vec<String> = fixed
        .map(|c| format!("{{\"{}\", Currency.Type}}", c.name))
        .collect();
    if !fixed.is_empty() {
        steps.push(format!(
            "Typed = Table.TransformColumnTypes({last}, {{{}}}, \"en-US\")",
            fixed.join(", ")
        ));
        last = "Typed";
    }
    format!("let\n    {}\nin\n    {last}", steps.join(",\n    "))
}

/// The Power Query expression that reads part `part`.
fn m_text(t: &Table, path: &Path) -> String {
    let list = |f: &dyn Fn(&Column) -> String, of: &dyn Fn(&Column) -> bool| {
        let all: Vec<String> = t.columns.iter().filter(|c| of(c)).map(f).collect();
        all.join(", ")
    };
    let types = list(&|c| format!("{{\"{}\", {}}}", c.name, c.words.m_type()), &|_| {
        true
    });
    let texts = list(&|c| format!("\"{}\"", c.name), &|c| {
        c.words.is_text() && (c.blanks > 0 || matches!(c.words, Words::Ancestor { .. }))
    });
    // (an empty cell of a text column is an empty text, not a blank)
    let (step, last) = if texts.is_empty() {
        (String::new(), "Typed")
    } else {
        (
            format!(
                ",\n    Blank = Table.ReplaceValue(Typed, \"\", null, Replacer.ReplaceValue, {{{texts}}})"
            ),
            "Blank",
        )
    };
    format!(
        "let\n    Source = Csv.Document(File.Contents(\"{}\"), [Delimiter = \",\", Encoding = 65001, \
         QuoteStyle = QuoteStyle.None]),\n    Headers = Table.PromoteHeaders(Source, [PromoteAllScalars = \
         true]),\n    Typed = Table.TransformColumnTypes(Headers, {{{types}}}, \"en-US\"){step}\nin\n    {last}",
        path.display().to_string().replace('"', "\"\""),
    )
}

/// The commands that make `m` from its files in `dir` and save it as `pbix`.
pub fn build_commands(m: &Model, dir: &Path, pbix: &Path) -> Vec<Value> {
    let root = dir.display().to_string();
    let mut c = Vec::new();
    for (i, t) in m.tables.iter().enumerate() {
        for part in 0..t.parts() {
            let text = m_text(t, &part_file(dir, i, part));
            c.push(if part == 0 {
                json!({"command": "table.import", "params": {"name": t.name, "m": text, "data_root": root}})
            } else {
                json!({"command": "partition.add", "params": {"table": t.name, "expression": text}})
            });
        }
    }
    let mut c = around(m, c);
    c.extend(save_commands(dir, pbix));
    c
}

/// The commands that make `m` from the typed Parquet files the other engines read, not saved: every column of
/// it, or those of `only` (a table's place and a column's).
pub fn load_commands(m: &Model, dir: &Path, only: Option<&BTreeSet<(usize, usize)>>) -> Vec<Value> {
    let root = dir.display().to_string();
    let tables = m.tables.iter().enumerate().filter_map(|(i, t)| {
        let kept = |c: &usize| only.is_none_or(|o| o.contains(&(i, *c)));
        let kept: Vec<usize> = (0..t.columns.len()).filter(kept).collect();
        if kept.is_empty() {
            return None;
        }
        let text = parquet_text(t, &kept, &dir.join(format!("t{i}.parquet")));
        Some(json!({"command": "table.import", "params": {"name": t.name, "m": text, "data_root": root}}))
    });
    around(m, tables.collect())
}

/// The columns `m` cannot do without when it is asked `questions` (texts of DAX): those they name, those
/// its measures name, the keys of its relationships and its calendar's.
pub fn needed(m: &Model, questions: &[&str]) -> BTreeSet<(usize, usize)> {
    let mut all: BTreeSet<(usize, usize)> = m.links.iter().flat_map(|l| [l.from, l.to]).collect();
    all.extend(m.marks.iter().copied());
    all.extend(m.calendar.map(|t| (t, 0)));
    let measures = m.measures.iter().map(|(_, _, dax)| dax.as_str());
    let texts: Vec<&str> = measures.chain(questions.iter().copied()).collect();
    for (i, t) in m.tables.iter().enumerate() {
        for (j, c) in t.columns.iter().enumerate() {
            let named = t.field_name(c);
            if texts.iter().any(|x| x.contains(&named)) {
                all.insert((i, j));
            }
        }
    }
    all
}

/// The commands that save the open model as `pbix`.
pub fn save_commands(dir: &Path, pbix: &Path) -> [Value; 2] {
    [
        json!({"command": "report.new", "params": {}}),
        json!({"command": "file.save_as", "params": {"path": pbix.display().to_string(), "overwrite": true,
            "data_root": dir.display().to_string()}}),
    ]
}

/// The new model, the commands that import its tables, then its calendar, relationships and measures.
fn around(m: &Model, tables: Vec<Value>) -> Vec<Value> {
    let mut c = vec![json!({"command": "model.new", "params": {"name": m.kind, "culture": "en-US"}})];
    c.extend(tables);
    if let Some(t) = m.calendar.and_then(|t| m.tables.get(t)) {
        let key = t.columns.first().map(|c| c.name.as_str());
        c.push(json!({"command": "table.set", "params": {"name": t.name, "data_category": "Time", "key_column": key}}));
    }
    let name = |(t, c): (usize, usize)| {
        let t = m.tables.get(t);
        t.and_then(|t| Some(format!("{}[{}]", t.name, t.columns.get(c)?.name)))
    };
    for l in &m.links {
        let many = if l.many { "many" } else { "one" };
        let both = if l.both { "both" } else { "single" };
        c.push(
            json!({"command": "relationship.add", "params": {"from": name(l.from), "to": name(l.to),
            "active": l.active, "cross_filter": both, "from_cardinality": "many", "to_cardinality": many}}),
        );
    }
    for (t, name, dax) in &m.measures {
        let table = m.tables.get(*t).map(|t| t.name.as_str());
        c.push(
            json!({"command": "measure.add", "params": {"table": table, "name": name, "expression": dax}}),
        );
    }
    c
}
