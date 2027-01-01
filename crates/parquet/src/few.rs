//! Numbers of a column put in the fewest bytes they need as its pages are read ([`crate::Reader::keep_few`]): whole numbers,
//! days, exact decimals, moments of whole seconds and doubles of a few decimals, each as a whole number over the least of them,
//! in one, two or four bytes. They go there by blocks that stay in the processor's nearest cache: no vector of eight or sixteen
//! bytes a row is written and read again between. Numbers that do not go so are given back as they were, to the bit.
//!
//! Role: compress column (streaming)

use crate::column::TICKS_PER_MS;
use crate::encoding as enc;
use crate::{Error, Result};

/// The numbers looked at together (few in tests).
const BLOCK: usize = if cfg!(test) { 8 } else { 1 << 10 };

/// Added to a double nearer to zero than 2^51, it leaves in its low bits the whole number nearest to it: no function is called,
/// and the processor does several at once.
const TO_WHOLE: f64 = 6_755_399_441_055_744.0;
/// 2^51, as a double.
const MOST: f64 = 2_251_799_813_685_248.0;

/// The thousandths of a second that moments may all be a whole number of, the longest first: a day, a minute, a second.
const UNITS: [i64; 3] = [86_400_000, 60_000, 1_000];
/// The first numbers looked at, that say what the others may be.
const FIRST: usize = 64;

/// What is asked of a column whose numbers may be given so.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Few {
    /// The digits after the point that exact decimals are given with; `None`: those of the file.
    pub scale: Option<u32>,
    /// Those of the file, at most.
    pub most_scale: u32,
    /// The parts of one that doubles are looked at as whole numbers of.
    pub parts: &'static [f64],
}

/// What each number is of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Of {
    /// Itself.
    Whole,
    /// A day since 1970-01-01.
    Day,
    /// A decimal without its point, which is before `scale` digits; it was multiplied by `times`, a power of ten, to be so.
    Decimal { scale: u32, times: i64 },
    /// So many thousandths of a second, since 1970-01-01.
    Moment(i64),
    /// A double: the number divided by this.
    Part(f64),
}

/// Whole numbers, each over `least`, the greatest being `most`; both are 0 when there is none.
#[derive(Debug, Clone, PartialEq)]
pub struct Wholes {
    pub least: i64,
    pub most: i64,
    pub over: Over,
}

/// What some numbers are over the least of them.
#[derive(Debug, Clone, PartialEq)]
pub enum Over {
    One(Vec<u8>),
    Two(Vec<u16>),
    Four(Vec<u32>),
}

/// `$body` with `$o` the numbers of `$over`, whatever their bytes.
macro_rules! each_width {
    ($over:expr, $o:ident => $body:expr) => {
        match $over {
            Over::One($o) => $body,
            Over::Two($o) => $body,
            Over::Four($o) => $body,
        }
    };
}

/// A number of any of the widths.
fn wide(over: impl Into<u32>) -> u32 {
    over.into()
}

pub(crate) use each_width;

impl Over {
    pub fn len(&self) -> usize {
        each_width!(self, o => o.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// In four bytes each.
    pub fn to_wide(&self) -> Vec<u32> {
        each_width!(self, o => o.iter().map(|o| wide(*o)).collect())
    }
}

/// The greatest of some codes, 0 of none.
pub(crate) fn greatest(codes: &[u32]) -> u32 {
    // (the order of signed numbers, which every processor compares several at once, the greatest half after the least)
    let most = |codes: &[u32], half: u32| {
        let each = codes.iter().map(|code| (code ^ half).cast_signed());
        each.fold(i32::MIN, |most, code| if code > most { code } else { most })
    };
    most(codes, 1 << 31).cast_unsigned() ^ (1 << 31)
}

impl Wholes {
    pub fn len(&self) -> usize {
        self.over.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `of` each number.
    pub fn map<T>(&self, of: impl Fn(i64) -> T) -> Vec<T> {
        let v = |over: u32| of(self.least.wrapping_add(i64::from(over)));
        each_width!(&self.over, o => o.iter().map(|o| v(wide(*o))).collect())
    }
}

/// Whole numbers being put together, block after block.
#[derive(Debug)]
struct Narrowing {
    /// The first of them: the others are looked at by how far from it they are, which is less than 2^31.
    first: Option<i64>,
    least: i32,
    most: i32,
    /// What those of `over` are over, from the first.
    floor: i32,
    over: Over,
    /// The numbers there may be.
    room: usize,
    /// `least` and `most` may be past what they are the ends of.
    loose: bool,
}

impl Narrowing {
    fn new(room: usize) -> Self {
        Self {
            first: None,
            least: 0,
            most: 0,
            floor: 0,
            over: Over::One(Vec::with_capacity(room)),
            room,
            loose: false,
        }
    }

    /// Adds some numbers, [`BLOCK`] at most; `false`, with nothing done, when they are too far apart. Sums and comparisons of four
    /// bytes alone: the processor does several at once.
    fn add(&mut self, some: &[i64]) -> bool {
        const HALF: u64 = 1 << 31;
        let Some(first) = self.first.or_else(|| some.first().copied()) else {
            return true;
        };
        let mut away = [0i32; BLOCK];
        let mut far = 0u64;
        for (d, v) in away.iter_mut().zip(some) {
            let over = v.wrapping_sub(first);
            far |= (over as u64).wrapping_add(HALF) >> 32;
            *d = over as i32;
        }
        let away = away.get(..some.len()).unwrap_or_default();
        if far != 0 || away.len() != some.len() {
            return false;
        }
        let (mut least, mut most) = (self.least, self.most);
        for d in away {
            least = if *d < least { *d } else { least };
            most = if *d > most { *d } else { most };
        }
        self.first = Some(first);
        if least < self.least || most > self.most {
            (self.least, self.most) = (least, most);
            self.make_room();
        }
        let floor = self.floor;
        match &mut self.over {
            Over::One(o) => o.extend(away.iter().map(|d| d.wrapping_sub(floor) as u8)),
            Over::Two(o) => o.extend(away.iter().map(|d| d.wrapping_sub(floor) as u16)),
            Over::Four(o) => o.extend(away.iter().map(|d| d.wrapping_sub(floor) as u32)),
        }
        true
    }

    /// Adds those of `entries` whose places `read` gives, which it does by what it is given to make of each: `None` of a place that is not
    /// there. `false`, with nothing done, when they are too far from the others.
    fn add_placed(&mut self, entries: &Wholes, read: impl Placed) -> Result<bool> {
        let first = self.first.unwrap_or(entries.least);
        let away = |n: i64| i32::try_from(n.checked_sub(first)?).ok();
        let (Some(least), Some(most)) = (away(entries.least), away(entries.most)) else {
            return Ok(false);
        };
        self.first = Some(first);
        (self.least, self.most) = (self.least.min(least), self.most.max(most));
        self.loose = true;
        self.make_room();
        let by = least.wrapping_sub(self.floor) as u32;
        macro_rules! place {
            ($o:expr, $t:ty) => {{
                let over: Vec<$t> = each_width!(&entries.over, all => {
                    all.iter().map(|over| wide(*over).wrapping_add(by) as $t).collect()
                });
                read.read($o, &over)
            }};
        }
        match &mut self.over {
            Over::One(o) => place!(o, u8),
            Over::Two(o) => place!(o, u16),
            Over::Four(o) => place!(o, u32),
        }?;
        Ok(true)
    }

    /// Finds the ends again.
    fn tighten(&mut self) {
        let floor = self.floor;
        let ends = each_width!(&self.over, o => {
            let ends = o.iter().fold(None, |ends, over| match ends {
                None => Some((*over, *over)),
                Some((least, most)) => Some((if *over < least { *over } else { least }, if *over > most { *over } else { most })),
            });
            ends.map(|(least, most)| (wide(least), wide(most)))
        });
        let (least, most) = ends.unwrap_or_default();
        let away = |over: u32| floor.wrapping_add(over as i32);
        let range = most.saturating_sub(least);
        let narrower = match &self.over {
            Over::One(_) => false,
            Over::Two(_) => range <= 0xff,
            Over::Four(_) => range <= 0xffff,
        };
        (self.least, self.most, self.loose) = (away(least), away(most), false);
        if ends.is_none() {
            (self.least, self.most) = (0, 0);
        } else if narrower {
            *self = self.part(0, usize::MAX);
        }
    }

    /// Makes the numbers from the least to the greatest go in the bytes each has, or in more. What is left of these is shared between
    /// lesser and greater ones, so that numbers that grow or fall move those before them a few times at most.
    fn make_room(&mut self) {
        let holds = match &self.over {
            Over::One(_) => u32::from(u8::MAX),
            Over::Two(_) => u32::from(u16::MAX),
            Over::Four(_) => u32::MAX,
        };
        let over = |floor: i32, at: i32| at >= floor && at.abs_diff(floor) <= holds;
        if over(self.floor, self.least) && over(self.floor, self.most) {
            return;
        }
        let range = self.most.abs_diff(self.least);
        let holds = match range {
            0..=0xff => u32::from(u8::MAX),
            0x100..=0xffff => u32::from(u16::MAX),
            _ => u32::MAX,
        }
        .max(holds);
        let floor = match holds {
            // (every one is over it)
            u32::MAX => i32::MIN,
            _ => self
                .least
                .saturating_sub_unsigned(holds.saturating_sub(range) / 2),
        };
        // (one that is over the least there may be is over less than what is held)
        self.move_to(floor, holds);
    }

    /// The same numbers over `floor`, each in as many bytes as `holds` takes.
    fn move_to(&mut self, floor: i32, holds: u32) {
        let by = self.floor.wrapping_sub(floor) as u32;
        let room = self.room.max(self.over.len());
        fn wider<A: Copy + Into<u32>, B>(from: &[A], room: usize, of: impl Fn(u32) -> B) -> Vec<B> {
            let mut to = Vec::with_capacity(room);
            to.extend(from.iter().map(|o| of((*o).into())));
            to
        }
        let two = |o: u32| o.wrapping_add(by) as u16;
        let four = |o: u32| o.wrapping_add(by);
        let wider = match &mut self.over {
            Over::One(o) if holds > 0xffff => Some(Over::Four(wider(o, room, four))),
            Over::One(o) if holds > 0xff => Some(Over::Two(wider(o, room, two))),
            Over::Two(o) if holds > 0xffff => Some(Over::Four(wider(o, room, four))),
            _ if by == 0 => None,
            Over::One(o) => {
                o.iter_mut().for_each(|o| *o = o.wrapping_add(by as u8));
                None
            }
            Over::Two(o) => {
                o.iter_mut().for_each(|o| *o = o.wrapping_add(by as u16));
                None
            }
            Over::Four(o) => {
                o.iter_mut().for_each(|o| *o = o.wrapping_add(by));
                None
            }
        };
        if let Some(wider) = wider {
            self.over = wider;
        }
        self.floor = floor;
    }

    fn len(&self) -> usize {
        self.over.len()
    }

    /// `of` each of the first `n` numbers.
    fn map<T>(&self, n: usize, of: impl Fn(i64) -> T) -> Vec<T> {
        let floor = self.first.unwrap_or(0).wrapping_add(i64::from(self.floor));
        let v = |over: u32| of(floor.wrapping_add(i64::from(over)));
        each_width!(&self.over, o => o.iter().take(n).map(|o| v(wide(*o))).collect())
    }

    /// The same numbers but for the first `skip`, `take` of them at most.
    fn part(&self, skip: usize, take: usize) -> Self {
        let mut part = Self::new(self.len().saturating_sub(skip).min(take));
        let all = self.map(skip.saturating_add(take), |v| v);
        let own = all.get(skip..).unwrap_or_default();
        let first = self.first.unwrap_or(0);
        let away = own.iter().map(|v| v.wrapping_sub(first));
        if let Some((least, most)) = away.clone().min().zip(away.max()) {
            // (they are less than 2^32 apart, which may be too far from any of them, not from halfway)
            let range = most.saturating_sub(least);
            part.first = Some(first.wrapping_add(most).wrapping_sub(range / 2));
        }
        for some in own.chunks(BLOCK) {
            part.add(some);
        }
        part
    }

    /// The numbers over the least of them, none being left; `None`, with nothing done, when these are at the two ends of what 64 bits
    /// hold, near one another by their bits alone.
    fn finish(&mut self) -> Option<Wholes> {
        if self.loose {
            self.tighten();
        }
        let first = self.first.unwrap_or(0);
        let end = |d: i32| first.checked_add(i64::from(d));
        let (least, most) = (end(self.least)?, end(self.most)?);
        let holds = match &self.over {
            Over::One(_) => 0xff,
            Over::Two(_) => 0xffff,
            Over::Four(_) => u32::MAX,
        };
        self.move_to(self.least, holds);
        Some(Wholes {
            least,
            most,
            over: std::mem::replace(&mut self.over, Over::One(Vec::new())),
        })
    }
}

/// What reads places among the entries of a dictionary, and puts at the end of some rows what `over` has at each.
pub(crate) trait Placed {
    fn read<T: Copy + Default>(self, rows: &mut Vec<T>, over: &[T]) -> Result<()>;
}

/// The numbers of a column being put in few bytes, and what they are.
#[derive(Debug)]
pub(crate) struct Kept {
    asked: Few,
    /// Told by the first of them.
    of: Option<Of>,
    numbers: Narrowing,
    /// What a decimal of the file is multiplied by.
    times: i64,
}

/// The values a page gives, before they are looked at.
pub(crate) enum Raw {
    /// Whole numbers, days or decimals.
    Whole(Of),
    /// Moments, so many of which make a thousandth of a second.
    Moment(i64),
}

impl Kept {
    /// Room for `room` numbers of a column of decimals with `scale` decimals, or of another one.
    pub(crate) fn new(asked: Few, room: usize, scale: Option<u32>) -> Self {
        let more = asked.scale.zip(scale).and_then(|(to, of)| to.checked_sub(of));
        let times = more.and_then(|more| 10i64.checked_pow(more)).unwrap_or(1);
        Self {
            asked,
            of: None,
            numbers: Narrowing::new(room),
            times,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.numbers.len()
    }

    /// Adds the whole numbers that `get` makes of `values`; `false`, with nothing done, when some do not go in few bytes.
    pub(crate) fn wholes<T>(&mut self, values: &[T], raw: &Raw, get: impl Fn(&T) -> i64) -> bool {
        self.each(values, |kept, some| {
            let mut made = [0i64; BLOCK];
            let made = made.get_mut(..some.len()).unwrap_or_default();
            made.iter_mut().zip(some).for_each(|(to, v)| *to = get(v));
            kept.add(made, raw)
        })
    }

    /// Adds those of `entries`, of what `of` says, whose places `read` gives; `false`, with nothing done, when they do not go with the others.
    pub(crate) fn placed(&mut self, entries: &Wholes, of: Of, read: impl Placed) -> Result<bool> {
        if self.of.is_some_and(|own| own != of) && self.len() > 0 {
            return Ok(false);
        }
        let added = self.numbers.add_placed(entries, read)?;
        if added {
            self.of = Some(of);
        }
        Ok(added)
    }

    /// The same as this, with no number yet, for `room` of them.
    pub(crate) fn of_room(&self, room: usize) -> Self {
        Self {
            of: None,
            numbers: Narrowing::new(room),
            ..*self
        }
    }

    /// The same of doubles, that `get` makes of each value.
    pub(crate) fn reals<T>(&mut self, values: &[T], get: impl Fn(&T) -> f64) -> bool {
        self.each(values, |kept, some| {
            let mut made = [0f64; BLOCK];
            let made = made.get_mut(..some.len()).unwrap_or_default();
            made.iter_mut().zip(some).for_each(|(to, v)| *to = get(v));
            kept.add_reals(made)
        })
    }

    /// Adds `values`, some at a time, all or none.
    fn each<T>(&mut self, values: &[T], mut add: impl FnMut(&mut Self, &[T]) -> bool) -> bool {
        let before = self.len();
        if values.chunks(BLOCK).all(|some| add(self, some)) {
            return true;
        }
        self.numbers = self.numbers.part(0, before);
        false
    }

    /// [`Kept::wholes`] of a block, which is written over.
    fn add(&mut self, some: &mut [i64], raw: &Raw) -> bool {
        match raw {
            Raw::Whole(of) => {
                let times = match of {
                    Of::Decimal { .. } => self.times,
                    _ => 1,
                };
                if times > 1 {
                    // (a number that [`is_near`] times this is in 64 bits)
                    let mut near = times <= 1_000;
                    some.iter().for_each(|v| near &= is_near(*v));
                    if near {
                        some.iter_mut().for_each(|v| *v = v.wrapping_mul(times));
                    } else {
                        let all = some.iter_mut().try_for_each(|v| {
                            *v = v.checked_mul(times)?;
                            Some(())
                        });
                        if all.is_none() {
                            return false;
                        }
                    }
                }
                self.of = Some(match of {
                    Of::Decimal { scale, .. } => Of::Decimal {
                        scale: scale.saturating_add(times.checked_ilog10().unwrap_or(0)),
                        times,
                    },
                    of => *of,
                });
                self.numbers.add(some)
            }
            Raw::Moment(each) => {
                let of = |unit: i64| unit.checked_mul(*each).filter(|all| *all > 0);
                let unit = match self.of {
                    Some(Of::Moment(unit)) => Some(unit),
                    _ => UNITS.into_iter().find(|unit| {
                        let mut first = some.iter().take(FIRST);
                        of(*unit).is_some_and(|all| first.all(|v| v % all == 0))
                    }),
                };
                let Some((unit, all)) = unit.and_then(|unit| Some((unit, of(unit)?))) else {
                    return false;
                };
                // (by how far they are from one of them: those of many years are too many millionths of a second for a double)
                let near = match (self.numbers.first, some.first()) {
                    (Some(n), _) => n.checked_mul(all).map(|from| (n, from)),
                    (None, Some(v)) if v % all == 0 => Some((v / all, *v)),
                    _ => None,
                };
                let Some((first, from)) = near else {
                    return false;
                };
                let (one, all) = (1.0 / all as f64, all as f64);
                let mut fine = true;
                for v in some.iter_mut() {
                    let d = v.wrapping_sub(from);
                    fine &= is_near(d);
                    let d = real(d);
                    // (when it is a whole number of them this is the one, however the product was rounded)
                    let n = (d * one + TO_WHOLE) - TO_WHOLE;
                    fine &= n * all == d;
                    *v = first.wrapping_add(whole(n));
                }
                self.of = Some(Of::Moment(unit));
                fine && self.numbers.add(some)
            }
        }
    }

    /// [`Kept::reals`] of a block: whole numbers of a part of one that, divided by it, are these doubles to the bit.
    fn add_reals(&mut self, some: &[f64]) -> bool {
        let nearest = |x: f64, parts: f64| (x * parts + TO_WHOLE) - TO_WHOLE;
        let same = |x: f64, n: f64, parts: f64| (n.abs() < MOST) & ((n / parts).to_bits() == x.to_bits());
        let parts = match self.of {
            Some(Of::Part(parts)) => Some(parts),
            _ => {
                let halves = || halvings(some.iter().take(FIRST));
                let mut parts =
                    (self.asked.parts.iter().copied()).chain(std::iter::once_with(halves).flatten());
                parts.find(|parts| {
                    let mut first = some.iter().take(FIRST);
                    first.all(|x| same(*x, nearest(*x, *parts), *parts))
                })
            }
        };
        let Some(parts) = parts else {
            return false;
        };
        let mut made = [0i64; BLOCK];
        let made = made.get_mut(..some.len()).unwrap_or_default();
        let mut fine = true;
        for (to, x) in made.iter_mut().zip(some) {
            let n = nearest(*x, parts);
            fine &= same(*x, n, parts);
            *to = whole(n);
        }
        self.of = Some(Of::Part(parts));
        fine && self.numbers.add(made)
    }

    /// Forgets the first `skip` numbers.
    pub(crate) fn skip(&mut self, skip: usize) {
        self.numbers = self.numbers.part(skip, usize::MAX);
    }

    /// Keeps the first `take` numbers.
    pub(crate) fn truncate(&mut self, take: usize) {
        if take < self.len() {
            self.numbers = self.numbers.part(0, take);
        }
    }

    /// The numbers and what they are, none being left; `None`, with nothing done, when they do not go in few bytes after all.
    pub(crate) fn finish(&mut self) -> Option<(Wholes, Of)> {
        Some((self.numbers.finish()?, self.of.unwrap_or(Of::Whole)))
    }

    /// The numbers as the file's column has them ([`Of::whole`]).
    pub(crate) fn values(&self) -> Vec<i64> {
        let of = self.of.unwrap_or(Of::Whole);
        self.numbers.map(usize::MAX, |n| of.whole(n))
    }

    /// The doubles.
    pub(crate) fn doubles(&self) -> Vec<f64> {
        let of = self.of.unwrap_or(Of::Whole);
        self.numbers.map(usize::MAX, |n| of.double(n))
    }
}

impl Of {
    /// What the file's column has for `n`: a whole number, a day, a decimal without its point, ticks of 100 ns.
    pub(crate) fn whole(self, n: i64) -> i64 {
        match self {
            Of::Moment(unit) => n.saturating_mul(unit).saturating_mul(TICKS_PER_MS),
            Of::Decimal { times, .. } => n.checked_div(times).unwrap_or(n),
            Of::Whole | Of::Day | Of::Part(_) => n,
        }
    }

    /// The double of `n`.
    pub(crate) fn double(self, n: i64) -> f64 {
        match self {
            Of::Part(parts) => n as f64 / parts,
            _ => n as f64,
        }
    }
}

/// The least power of two that makes whole numbers of all of `some`: numbers that were of four bytes, or that a device gives in steps
/// of a half, a quarter and so on, have one that is not large. `None`: it would leave them no room.
fn halvings<'a>(some: impl Iterator<Item = &'a f64>) -> Option<f64> {
    const DIGITS: u32 = f64::MANTISSA_DIGITS - 1;
    let halves = |x: &f64| {
        // (what is no number, or is too small to have a first digit, is refused by who divides it)
        let digits = x.to_bits() & ((1 << DIGITS) - 1) | 1 << DIGITS;
        let power = (x.to_bits() >> DIGITS & 0x7ff) as i32;
        match *x == 0.0 {
            true => 0,
            false => 1_023 + DIGITS as i32 - power - digits.trailing_zeros() as i32,
        }
    };
    let most = some.map(halves).max()?;
    (1..=60).contains(&most).then(|| 2f64.powi(most))
}

/// Whether a whole number is nearer to zero than [`MOST`], of which every one is a double.
fn is_near(n: i64) -> bool {
    const HALF: u64 = MOST as u64;
    (n as u64).wrapping_add(HALF) < 2 * HALF
}

/// A whole number that [`is_near`] as a double, in steps the processor does several of at once.
fn real(n: i64) -> f64 {
    f64::from_bits(n.wrapping_add(TO_WHOLE.to_bits() as i64) as u64) - TO_WHOLE
}

/// The reverse of [`real`].
fn whole(n: f64) -> i64 {
    ((n + TO_WHOLE).to_bits() as i64).wrapping_sub(TO_WHOLE.to_bits() as i64)
}

/// The `n` values of `N` bytes each at the start of a page.
pub(crate) fn fixed<'a, const N: usize>(cur: &enc::Cur<'a>, n: usize) -> Result<&'a [[u8; N]]> {
    let short = || Error::Malformed("a page holds fewer values than it says".into());
    let size = n.checked_mul(N).ok_or_else(short)?;
    let end = cur.pos.checked_add(size).ok_or_else(short)?;
    Ok(cur.buf.get(cur.pos..end).ok_or_else(short)?.as_chunks::<N>().0)
}

/// Whether a big-endian whole number goes in 64 bits.
pub(crate) fn is_one_word<const N: usize>(b: &[u8; N]) -> bool {
    let Some(more) = N.checked_sub(8).filter(|more| *more > 0) else {
        return true;
    };
    // (the bytes before its last eight have the sign of these)
    let sign = b.get(more).map_or(0, |b| (b.cast_signed() >> 7).cast_unsigned());
    b.iter().take(more).all(|b| *b == sign)
}

/// A big-endian whole number that [`is_one_word`].
pub(crate) fn big_endian<const N: usize>(b: &[u8; N]) -> i64 {
    if let Some(word) = b.last_chunk::<8>() {
        return i64::from_be_bytes(*word);
    }
    let mut word = [0u8; 8];
    word.iter_mut().zip(b).for_each(|(to, b)| *to = *b);
    i64::from_be_bytes(word) >> 8usize.saturating_sub(N).saturating_mul(8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn few(parts: &'static [f64]) -> Few {
        Few {
            scale: None,
            most_scale: 4,
            parts,
        }
    }

    /// Whole numbers put together page after page, `None` when they are too far apart.
    fn put(pages: &[&[i64]]) -> Option<Wholes> {
        let mut kept = Kept::new(few(&[]), 100, None);
        for page in pages {
            if !kept.wholes(page, &Raw::Whole(Of::Whole), |v| *v) {
                // (what came before is as it was)
                let before: Vec<i64> = pages.concat().into_iter().take(kept.len()).collect();
                assert_eq!(kept.values(), before);
                return None;
            }
        }
        let all = kept.values();
        assert_eq!(all, pages.concat());
        let made = kept.finish()?.0;
        assert_eq!(made.map(|v| v), all);
        assert_eq!(made.least, all.iter().copied().min().unwrap_or(0));
        assert_eq!(made.most, all.iter().copied().max().unwrap_or(0));
        // (the least of them is over nothing)
        assert!(all.is_empty() || each_width!(&made.over, o => o.contains(&0)));
        Some(made)
    }

    /// Numbers that grow, fall, or go both ways are kept over the least of them, in the fewest bytes they need.
    #[test]
    fn numbers_come_back_whichever_way_they_go() {
        let up: Vec<i64> = (0..400).map(|i| 1_000_000 + i * 700).collect();
        let down: Vec<i64> = up.iter().rev().copied().collect();
        let both: Vec<i64> = (0..400i64)
            .map(|i| if i % 2 == 0 { i * 90 } else { -i * 90 })
            .collect();
        for all in [&up, &down, &both] {
            assert!(matches!(put(&[all]).unwrap().over, Over::Four(_)));
            assert!(matches!(put(&[&all[..90]]).unwrap().over, Over::Two(_)));
            let some: Vec<&[i64]> = all.chunks(37).collect();
            assert_eq!(put(&some), put(&[all]));
        }
        assert!(matches!(put(&[&[-3, 252], &[-3]]).unwrap().over, Over::One(_)));
        assert!(matches!(put(&[&[-3, 253], &[-3]]).unwrap().over, Over::Two(_)));
        assert_eq!(put(&[]).unwrap().len(), 0);
        let (least, most) = (i64::MIN, i64::MAX);
        assert!(put(&[&[most, most - 9], &[most - 70_000]]).is_some());
        assert!(put(&[&[least, least + 9]]).is_some());
        assert!(put(&[&[0, 1, 2, 3, 4, 5, 6, 7, 1 << 31, 9]]).is_none());
        assert!(put(&[&[5, 6], &[7, 1 << 40]]).is_none());
        // (one after the other by their bits alone)
        assert!(put(&[&[most, least]]).is_none());
    }

    /// Moments are kept by the longest of the units that all are whole numbers of, from any of the files' own; one that is not
    /// leaves them all as they were.
    #[test]
    fn moments_and_doubles_are_kept_when_every_one_comes_back() {
        for (each, unit) in [(1, 86_400_000), (1_000, 60_000), (1_000, 1_000)] {
            // (more millionths of a second than a double has whole numbers)
            let from = 4_102_444_800_000 / unit * unit * each;
            let mut all: Vec<i64> = (0..90).map(|i| from - i * 7 % 60 * unit * each).collect();
            let mut kept = Kept::new(few(&[]), 90, None);
            assert!(kept.wholes(&all, &Raw::Moment(each), |v| *v));
            assert_eq!(
                kept.values(),
                all.iter().map(|v| v / each * TICKS_PER_MS).collect::<Vec<_>>()
            );
            assert_eq!(kept.of, Some(Of::Moment(unit)));
            for odd in [1, unit * each / 2] {
                all[80] += odd;
                assert!(!kept.wholes(&all, &Raw::Moment(each), |v| *v));
                assert_eq!(kept.len(), 90);
                all[80] -= odd;
            }
        }
        let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let all: Vec<f64> = (0..90).map(|i| f64::from(i * 37 - 900) / 100.0).collect();
        let mut kept = Kept::new(few(&[1.0, 100.0]), 90, None);
        assert!(kept.reals(&all, |x| *x));
        assert_eq!(bits(&kept.doubles()), bits(&all));
        // (steps of a power of two, that no power of ten makes whole)
        let steps: Vec<f64> = (0..90).map(|i| f64::from(0.1f32) * f64::from(i % 7)).collect();
        let mut stepped = Kept::new(few(&[1.0, 100.0]), 90, None);
        assert!(stepped.reals(&steps, |x| *x));
        assert_eq!(bits(&stepped.doubles()), bits(&steps));
        for odd in [
            -0.0,
            f64::NAN,
            f64::INFINITY,
            0.001,
            1.0 / 3.0,
            1e300,
            0.07 + f64::EPSILON,
        ] {
            let mut some = all.clone();
            some[77] = odd;
            assert!(!kept.reals(&some, |x| *x), "{odd}");
            assert_eq!(bits(&kept.doubles()), bits(&all));
        }
    }

    /// Decimals are given with the digits asked for, and come back with those of the file.
    #[test]
    fn decimals_are_given_with_the_digits_asked_for() {
        let asked = Few {
            scale: Some(4),
            ..few(&[])
        };
        let raw = Raw::Whole(Of::Decimal { scale: 2, times: 1 });
        let mut kept = Kept::new(asked, 9, Some(2));
        assert!(kept.wholes(&[-150i64, 0, 275], &raw, |v| *v));
        assert_eq!(kept.values(), [-150, 0, 275]);
        for far in [i64::MAX, i64::MAX / 100 + 1, i64::MIN / 100 - 1] {
            assert!(!kept.wholes(&[far], &raw, |v| *v));
        }
        let (made, of) = kept.finish().unwrap();
        assert_eq!((made.least, made.most), (-15_000, 27_500));
        assert_eq!(of, Of::Decimal { scale: 4, times: 100 });
    }

    #[test]
    fn big_endian_numbers_are_read_when_they_go_in_one_word() {
        for v in [0i64, 1, -1, 32_767, -32_768] {
            assert_eq!(big_endian(&v.to_be_bytes()), v);
            assert_eq!(big_endian(&(v as i16).to_be_bytes()), v);
            assert_eq!(big_endian(&i128::from(v).to_be_bytes()), v);
            assert!(is_one_word(&i128::from(v).to_be_bytes()));
        }
        for v in [
            i128::from(i64::MAX) + 1,
            i128::from(i64::MIN) - 1,
            i128::MAX,
            i128::MIN,
        ] {
            assert!(!is_one_word(&v.to_be_bytes()));
        }
    }

    /// A part of some numbers has every one of its own, those furthest from its first one too.
    #[test]
    fn a_part_of_numbers_far_apart_has_them_all() {
        const FAR: i64 = 1 << 31;
        for from in [0, i64::MAX - FAR + 1, i64::MIN + FAR] {
            let mut all = vec![from];
            all.extend((0..3 * BLOCK as i64).map(|i| match i % 3 {
                0 => from.wrapping_sub(FAR).wrapping_add(i),
                1 => from.wrapping_add(FAR - 1 - i),
                _ => from.wrapping_add(i),
            }));
            let mut numbers = Narrowing::new(all.len());
            assert!(all.chunks(BLOCK).all(|some| numbers.add(some)));
            for (skip, take) in [(0, all.len()), (1, all.len()), (2, BLOCK), (BLOCK + 1, 7)] {
                let want: Vec<i64> = all.iter().skip(skip).take(take).copied().collect();
                let mut part = numbers.part(skip, take);
                assert_eq!(part.map(usize::MAX, |v| v), want, "from {from}, {skip} left out");
                let made = part.finish().unwrap();
                assert_eq!(made.map(|v| v), want);
                let ends = (*want.iter().min().unwrap(), *want.iter().max().unwrap());
                assert_eq!((made.least, made.most), ends);
            }
        }
    }
}
