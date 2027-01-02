//! G141: iterators over row expressions the source computes as DAX does are sent to the fake
//! PostgreSQL, MySQL, Snowflake, SQL Server, Databricks, SAP HANA, Informix, Spark, Impala, ClickHouse, BigQuery and Trino servers in the `GROUP BY` query: sums
//! and differences with constants (DAX's blanks), `RELATED` columns of a dimension joined
//! many-to-one, `FILTER` conditions of comparisons, `IN` lists, `&&`, `||` and `NOT`, `IF` and
//! `SWITCH` bodies, `DIVIDE` and `/` by a constant. Each visual gets the values of the rows
//! (blanks, negatives, fractions, Currency, divisions by 0 and by a blank); a `RELATED` across a
//! relationship the join cannot follow, a Currency quotient and a division by a column read the
//! rows.
//!
//! The fakes answer with a small SQL evaluator of their own (`Sql`): it runs the statements the
//! connectors write (`SELECT [TOP (n)] … FROM t [LEFT | INNER JOIN (SELECT …) AS j ON …] [WHERE …]
//! [GROUP BY …]` with `CASE`, `COALESCE`, `NULLIF`, `CAST`, `IN`, `IS NULL`, `AND`, `OR`, `NOT`,
//! `/`, `SIGN`, `FLOOR`, `ABS`, `SUM`, `MIN`, `MAX`, `COUNT`, `COUNT_BIG`) over the rows below,
//! with SQL's own rules: NULL propagates (three-valued `AND`, `OR`, `NOT`), a division by 0
//! fails, whole numbers are exact 64-bit integers, decimals (a literal such as `0.0001` too)
//! exact, doubles IEEE; ClickHouse's literal `0.0001` is a double instead, its
//! `toDecimal128('0.0001', 4)` the exact decimal (GoogleSQL's `NUMERIC '0.0001'` too), its arithmetic between a decimal and a
//! double fails, and its function names are read only as documented (`sum`, `nullIf`, …);
//! with a narrow dialect (SQL Server, Databricks,
//! PostgreSQL's `integer`), the whole-number columns and constants are 32-bit `int`s whose sums
//! and products fail (SQL Server, PostgreSQL) or wrap (Spark without ANSI mode) past 2^31.
//! The REGION columns (Sales, Product, Category) may carry a collation of their own ([`Coll`]:
//! one deaf to trailing spaces, or one deaf to case, accents and trailing spaces) that their
//! comparisons and groupings follow, as the sources' do, unless an explicit `COLLATE` (binary,
//! padded on MySQL and SQL Server) is on one side, also in a join's `ON` (REGION as a key, the
//! joined select's alias of it keeping its collation); a joined REGION, under its new name,
//! compares byte for byte elsewhere, so the tests check that its lists carry the explicit
//! `COLLATE`. Sales[REGION] is also a text key (`text_keyed`).

use super::*;
use bicraft_scan::pool::Once as _;

/// Sales: ID, GRP, QTY, PRICE (a double), AMOUNT (a decimal in ten-thousandths) and PK (the
/// product): blanks, negatives, fractions, a product the dimension does not hold (30), one whose
/// price is blank (40), a blank product.
type Sale = (
    i64,
    Option<i64>,
    Option<i64>,
    Option<f64>,
    Option<i64>,
    Option<i64>,
);
const SALES: &[Sale] = &[
    (1, Some(1), Some(4), Some(2.5), Some(123_400), Some(10)),
    (2, Some(1), None, Some(3.0), Some(10_000), Some(20)),
    (3, Some(2), Some(7), Some(-1.25), Some(-55_001), Some(10)),
    (4, None, Some(1), Some(0.125), Some(3), Some(30)),
    (5, Some(2), Some(-2), Some(0.375), None, None),
    (6, Some(3), None, None, Some(7), Some(20)),
    (7, Some(3), Some(5), None, None, Some(10)),
    (8, Some(1), Some(3), Some(0.75), Some(99_999), Some(20)),
    (9, Some(2), Some(2), Some(0.5), Some(32_500), Some(40)),
];
const SALE_COLS: [(&str, Ty); 7] = [
    ("ID", Ty::I),
    ("GRP", Ty::I),
    ("QTY", Ty::I),
    ("PRICE", Ty::F),
    ("AMOUNT", Ty::D),
    ("PK", Ty::I),
    ("REGION", Ty::T),
];

/// Sales[REGION] by row: values differing by case only (`East`, `east`), by an accent (`é`,
/// `e`, `É`), by a trailing space (`East `), and a blank.
const REGIONS: [Option<&str>; 9] = [
    Some("East"),
    Some("east"),
    Some("West"),
    Some("é"),
    None,
    Some("e"),
    Some("East "),
    Some("É"),
    Some("west"),
];

/// The texts the fakes know first, each a [`V::T`] by its position ([`text_id`]).
const TEXTS: [&str; 8] = ["East", "east", "West", "é", "e", "East ", "É", "west"];

/// The texts the fakes have met ([`TEXTS`] first, then the generated REGION values and the
/// statements' literals), each [`V::T`] a position, and for each collation the position of the
/// first text of each of its keys ([`keyed`]).
#[derive(Default)]
struct Interned {
    texts: Vec<String>,
    ids: HashMap<String, usize>,
    keys: HashMap<(u8, String), usize>,
}

fn interned() -> std::sync::MutexGuard<'static, Interned> {
    static ALL: std::sync::OnceLock<std::sync::Mutex<Interned>> = std::sync::OnceLock::new();
    let all = ALL.once(|| {
        let mut all = Interned::default();
        for t in TEXTS {
            all.id(t);
        }
        std::sync::Mutex::new(all)
    });
    all.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Interned {
    fn id(&mut self, t: &str) -> usize {
        if let Some(i) = self.ids.get(t) {
            return *i;
        }
        let i = self.texts.len();
        self.texts.push(t.to_string());
        self.ids.insert(t.to_string(), i);
        for c in [Coll::Pad, Coll::Ci] {
            self.keys.entry((c as u8, coll_key(t, c))).or_insert(i);
        }
        i
    }
}

/// The [`V::T`] of text `t`.
fn text_id(t: &str) -> usize {
    interned().id(t)
}

/// The text of [`V::T`] `i`.
fn text_at(i: usize) -> Option<String> {
    interned().texts.get(i).cloned()
}

/// Sales[REGION]'s generated values ([`Dialect::many`]): every text of four letters among `a`,
/// `A`, `n`, `N`, `z` and `Z` (1 296, each in its case variants), an empty text and two spaces.
fn generated() -> Vec<String> {
    const LETTERS: [char; 6] = ['a', 'A', 'n', 'N', 'z', 'Z'];
    let mut out = vec![String::new(), "  ".to_string()];
    for i in 0..LETTERS.len().pow(4) {
        out.push(
            (0..4)
                .map(|p| LETTERS[(i / LETTERS.len().pow(p)) % LETTERS.len()])
                .collect(),
        );
    }
    out
}

/// Product: PK, LIST (a decimal in ten-thousandths), WEIGHT (a double), CAT, REGION (a text of
/// [`TEXTS`]: two values differing by case and a trailing space, an accented capital).
type Product = (i64, Option<i64>, Option<f64>, Option<i64>, &'static str);
const PRODUCTS: &[Product] = &[
    (10, Some(199_900), Some(1.5), Some(1), "east"),
    (20, Some(50_000), Some(0.25), Some(2), "East "),
    (40, None, None, Some(2), "É"),
];
const PRODUCT_COLS: [(&str, Ty); 5] = [
    ("PK", Ty::I),
    ("LIST", Ty::D),
    ("WEIGHT", Ty::F),
    ("CAT", Ty::I),
    ("REGION", Ty::T),
];

/// Category: CAT, RATE (a double), FACTOR, SEG (the segment), REGION (`é`, and `e` for the
/// category no product names), reached from Sales through Product (Product[CAT]); the category 2
/// of products 20 and 40 is missing, so their `RELATED` values are blank.
type Category = (i64, Option<f64>, Option<i64>, Option<i64>, &'static str);
const CATEGORIES: &[Category] = &[
    (1, Some(0.5), Some(3), Some(7), "é"),
    (3, Some(2.0), None, Some(8), "e"),
];
const CATEGORY_COLS: [(&str, Ty); 5] = [
    ("CAT", Ty::I),
    ("RATE", Ty::F),
    ("FACTOR", Ty::I),
    ("SEG", Ty::I),
    ("REGION", Ty::T),
];

/// Segment: SEG, BONUS (a double), TIER, reached from Sales through Product and Category
/// (Category[SEG]); a sale whose product or category is missing reads blanks.
type Segment = (i64, Option<f64>, Option<i64>);
const SEGMENTS: &[Segment] = &[(7, Some(1.5), Some(2)), (8, Some(-3.0), None)];
const SEGMENT_COLS: [(&str, Ty); 3] = [("SEG", Ty::I), ("BONUS", Ty::F), ("TIER", Ty::I)];

/// Word: ID, GRP and REGION, a text key beyond ASCII (G10): `ß` beside `SS` (`straße`, which
/// Unicode upper-cases to `STRASSE`, beside `STRASSE` and `strasse`), the Turkish dotted and
/// dotless `i` (`İzmir`, `izmir`, `ızmir`, `Izmir`, the last in two groups), `é` beside `É`, and a
/// blank.
type Word = (i64, Option<i64>, Option<&'static str>);
const WORDS: &[Word] = &[
    (1, Some(1), Some("straße")),
    (2, Some(1), Some("STRASSE")),
    (3, Some(2), Some("strasse")),
    (4, Some(2), Some("İzmir")),
    (5, Some(3), Some("izmir")),
    (6, Some(3), Some("ızmir")),
    (7, Some(1), None),
    (8, Some(2), Some("Izmir")),
    (9, Some(3), Some("é")),
    (10, Some(1), Some("É")),
    (11, Some(3), Some("Izmir")),
];
const WORD_COLS: [(&str, Ty); 3] = [("ID", Ty::I), ("GRP", Ty::I), ("REGION", Ty::T)];

/// Kanji: ID, GRP and REGION, a text key in Japanese and Chinese (G10): `東京` with and without a
/// trailing space, its hiragana, katakana and half-width katakana spellings, `北京`, `上海` in two
/// groups, `tokyo` and a blank. Its columns are [`WORD_COLS`].
const KANJI: &[Word] = &[
    (1, Some(1), Some("東京")),
    (2, Some(1), Some("東京 ")),
    (3, Some(2), Some("とうきょう")),
    (4, Some(2), Some("トウキョウ")),
    (5, Some(3), Some("ﾄｳｷｮｳ")),
    (6, Some(3), Some("北京")),
    (7, Some(1), None),
    (8, Some(2), Some("上海")),
    (9, Some(3), Some("上海")),
    (10, Some(2), Some("tokyo")),
];

/// A column's type: a whole number, a double, a decimal; a 32-bit `int` of a narrow dialect;
/// text; a day and a logical (of the tables served from outside, [`Served`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ty {
    I,
    F,
    D,
    N,
    T,
    Day,
    B,
}

/// A SQL value of the fakes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum V {
    Null,
    I(i64),
    F(f64),
    /// A decimal in ten-thousandths.
    D(i128),
    B(bool),
    /// A 32-bit `int` of a narrow dialect.
    N(i64),
    /// A text, by its position among the texts met ([`text_id`]).
    T(usize),
    /// A day, by its serial.
    Day(i64),
}

impl V {
    /// A 32-bit `int` as a 64-bit one (the wider type wins in SQL).
    fn wide(self) -> V {
        match self {
            V::N(i) => V::I(i),
            v => v,
        }
    }
    fn f(self) -> Option<f64> {
        match self {
            V::I(i) | V::N(i) => Some(i as f64),
            V::F(x) => Some(x),
            V::D(d) => Some(d as f64 / 10_000.0),
            V::Null | V::B(_) | V::T(_) | V::Day(_) => None,
        }
    }
    fn text(self) -> Option<String> {
        match self {
            V::Null => None,
            V::I(i) | V::N(i) => Some(i.to_string()),
            V::F(x) => Some(format!("{x}")),
            V::D(d) => Some(format!(
                "{}{}.{:04}",
                if d < 0 { "-" } else { "" },
                d.abs() / 10_000,
                d.abs() % 10_000
            )),
            V::B(b) => Some(b.to_string()),
            V::T(i) => text_at(i),
            V::Day(n) => {
                let (y, m, d) = bicraft_locale::calendar::civil_from_serial(n);
                Some(format!("{y:04}-{m:02}-{d:02}"))
            }
        }
    }
    fn ty(self) -> Option<Ty> {
        match self {
            V::I(_) => Some(Ty::I),
            V::F(_) => Some(Ty::F),
            V::D(_) => Some(Ty::D),
            V::N(_) => Some(Ty::N),
            V::T(_) => Some(Ty::T),
            V::Day(_) => Some(Ty::Day),
            V::B(_) => Some(Ty::B),
            V::Null => None,
        }
    }
}

/// `a op b` with SQL's rules: NULL for a NULL, exact whole numbers and decimals, else doubles;
/// two `int`s give an `int`, past 2^31 an error or, with `wrap`, the low 32 bits. `/` divides
/// whole numbers into a whole number (PostgreSQL's and SQL Server's rule), a double by anything
/// into a double, fails on a decimal by a decimal or a whole number (the connectors divide only
/// doubles) and on a division by 0.
fn arith(op: char, a: V, b: V, wrap: bool) -> Result<V, String> {
    if op == '/' {
        return match (a.wide(), b.wide()) {
            (V::Null, _) | (_, V::Null) => Ok(V::Null),
            (V::I(_), V::I(0)) => Err("division by zero".into()),
            (V::I(x), V::I(y)) => Ok(V::I(x / y)),
            (x, y) if !matches!(x, V::F(_)) && !matches!(y, V::F(_)) => {
                Err("the fake divides decimals only by doubles".into())
            }
            (x, y) => {
                let (x, y) = (x.f().ok_or("not a number")?, y.f().ok_or("not a number")?);
                if y == 0.0 {
                    return Err("division by zero".into());
                }
                Ok(V::F(x / y))
            }
        };
    }
    if let (V::N(x), V::N(y)) = (a, b) {
        let r = match op {
            '+' => x + y,
            '-' => x - y,
            _ => x * y,
        };
        return match i32::try_from(r) {
            Ok(r) => Ok(V::N(i64::from(r))),
            // Spark without ANSI mode keeps the low 32 bits
            Err(_) if wrap => Ok(V::N(i64::from(r as i32))),
            Err(_) => Err("Arithmetic overflow error converting expression to data type int.".into()),
        };
    }
    let (a, b) = (a.wide(), b.wide());
    let wide = |v: V| match v {
        V::I(i) => Some(i128::from(i) * 10_000),
        V::D(d) => Some(d),
        _ => None,
    };
    Ok(match (a, b) {
        (V::Null, _) | (_, V::Null) => V::Null,
        (V::I(x), V::I(y)) => V::I(match op {
            '+' if served().is_some_and(|s| s.saturates) => x.saturating_add(y),
            '+' => x.checked_add(y).ok_or("bigint out of range")?,
            '-' => x.checked_sub(y).ok_or("bigint out of range")?,
            _ => x.checked_mul(y).ok_or("bigint out of range")?,
        }),
        (V::F(_), _) | (_, V::F(_)) => {
            let (x, y) = (a.f().ok_or("not a number")?, b.f().ok_or("not a number")?);
            V::F(match op {
                '+' => x + y,
                '-' => x - y,
                _ => x * y,
            })
        }
        // a whole number cast to a decimal by a decimal: exact in ten-thousandths
        (V::D(x), V::D(y)) if op == '*' => {
            let p = x.checked_mul(y).ok_or("decimal overflow")?;
            if p % 10_000 != 0 {
                return Err("the fake multiplies decimals only to 4 places".into());
            }
            V::D(p / 10_000)
        }
        (V::D(d), V::I(i)) | (V::I(i), V::D(d)) if op == '*' => V::D(d * i128::from(i)),
        _ => {
            let (x, y) = (wide(a).ok_or("not a number")?, wide(b).ok_or("not a number")?);
            V::D(if op == '+' { x + y } else { x - y })
        }
    })
}

/// How the fakes compare texts: byte for byte, up to trailing spaces (a `PAD SPACE` binary
/// collation), or deaf to case, accents and trailing spaces (a `_ci` collation).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Coll {
    Exact,
    Pad,
    Ci,
}

/// The text `t` as collation `c` compares it.
fn coll_key(t: &str, c: Coll) -> String {
    match c {
        Coll::Exact => t.to_string(),
        Coll::Pad => t.trim_end_matches(' ').to_string(),
        Coll::Ci => t.trim_end_matches(' ').to_lowercase().replace('é', "e"),
    }
}

/// `v` as collation `c` compares it: a text as the first text met that it compares equal to.
fn keyed(v: V, c: Coll) -> V {
    match (v, c) {
        (V::T(i), Coll::Pad | Coll::Ci) => {
            let all = interned();
            let Some(t) = all.texts.get(i) else {
                return v;
            };
            V::T(all.keys.get(&(c as u8, coll_key(t, c))).copied().unwrap_or(i))
        }
        _ => v,
    }
}

/// Two texts in collation `c`'s order: their bytes, padded with spaces (`Pad`), or their keys.
fn text_order(a: &str, b: &str, c: Coll) -> std::cmp::Ordering {
    match c {
        Coll::Exact => a.as_bytes().cmp(b.as_bytes()),
        Coll::Pad => {
            let n = a.len().max(b.len());
            let pad = |t: &str| {
                t.bytes()
                    .chain(std::iter::repeat(b' '))
                    .take(n)
                    .collect::<Vec<u8>>()
            };
            pad(a).cmp(&pad(b))
        }
        Coll::Ci => coll_key(a, c).cmp(&coll_key(b, c)),
    }
}

/// The collation of `e` with its precedence (0: an explicit `COLLATE`, 1: the column's own),
/// `None` for one without (byte for byte).
fn coll_of(e: &E, d: &Dialect) -> Option<(u8, Coll)> {
    match e {
        E::Collate(..) => Some((0, if d.pad { Coll::Pad } else { Coll::Exact })),
        E::Col(c) if c == "REGION" && d.region != Coll::Exact => Some((1, d.region)),
        E::Cast(x, _) | E::Text(_, x) | E::Filled(x) => coll_of(x, d),
        _ => None,
    }
}

/// The collation a comparison of `es` follows: the explicit one, else a column's, else bytes.
fn coll_among(es: &[&E], d: &Dialect) -> Coll {
    es.iter()
        .filter_map(|e| coll_of(e, d))
        .min_by_key(|(rank, _)| *rank)
        .map_or(Coll::Exact, |(_, c)| c)
}

/// Whether `e` is REGION in its own character set or code page (not converted to Unicode by a
/// `CAST(… AS nvarchar(…))` or `CONVERT(… USING utf8mb4)`), or an `UPPER` or `RTRIM` of it.
fn raw_region(e: &E) -> bool {
    match e {
        E::Col(c) => c == "REGION",
        E::Text(_, x) => raw_region(x),
        _ => false,
    }
}

/// Whether `e`'s collation is Turkish: an explicit Turkish one, or REGION's own in a Turkish
/// code page, which a cast to `nvarchar` keeps.
fn turkish(e: &E, d: &Dialect) -> bool {
    match e {
        E::Collate(_, name) => name.contains("TURKISH"),
        E::Col(c) => c == "REGION" && d.charset == Some("TURKISH"),
        E::Cast(x, _) | E::Text(_, x) => turkish(x, d),
        _ => false,
    }
}

/// Whether `e` is an aggregate, cast or not.
fn aggregates(e: &E) -> bool {
    match e {
        E::Agg(..) => true,
        E::Cast(x, _) | E::Filled(x) => aggregates(x),
        // a sum bounded to 64 bits, a maximum that gives NaN
        E::Case(_, Some(x)) => aggregates(x),
        _ => false,
    }
}

fn compare(a: V, b: V) -> Option<std::cmp::Ordering> {
    match (a.wide(), b.wide()) {
        (V::Null, _) | (_, V::Null) => None,
        (V::I(x), V::I(y)) => Some(x.cmp(&y)),
        (V::D(x), V::D(y)) => Some(x.cmp(&y)),
        (V::Day(x), V::Day(y)) => Some(x.cmp(&y)),
        (V::B(x), V::B(y)) => Some(x.cmp(&y)),
        // texts byte for byte (a binary collation)
        (V::T(x), V::T(y)) => Some(text_order(&text_at(x)?, &text_at(y)?, Coll::Exact)),
        _ => {
            let (x, y) = (a.f()?, b.f()?);
            // (a NaN equals another and comes after every number, as PostgreSQL has it)
            x.partial_cmp(&y).or(Some(x.is_nan().cmp(&y.is_nan())))
        }
    }
}

/// An expression of the statements the connectors write.
#[derive(Debug, Clone)]
enum E {
    Col(String),
    Lit(V),
    Neg(Box<E>),
    Bin(char, Box<E>, Box<E>),
    Cmp(String, Box<E>, Box<E>),
    And(Vec<E>),
    Or(Vec<E>),
    Not(Box<E>),
    NullIf(Box<E>, Box<E>),
    IsNull(Box<E>, bool),
    In(Box<E>, Vec<E>),
    /// `e IN (SELECT c FROM …)`: the values the select gives, asked once a statement ([`settled`]).
    Among(Box<E>, Arc<Select>),
    /// The same once the select is answered (the bits of a number, a day).
    OneOf(Box<E>, Arc<std::collections::HashSet<i64>>),
    Case(Vec<(E, E)>, Option<Box<E>>),
    Coalesce(Vec<E>),
    Cast(Box<E>, Ty),
    /// The value of a `CAST` to a ClickHouse type that is not `Nullable`: never null.
    Filled(Box<E>),
    /// `e COLLATE c` or `COLLATE(e, 'c')`: `e` under the explicit binary collation `c` (its
    /// name in capitals).
    Collate(Box<E>, String),
    /// `SIGN`, `FLOOR` or `ABS` of a double, ClickHouse's `isNaN` (1 or 0) and Trino's `is_nan`.
    Fn(String, Box<E>),
    /// `UPPER` (every letter, as a Unicode-aware source does; ASCII letters only of an operand
    /// under an explicit collation, PostgreSQL's `COLLATE "C"`) or `RTRIM` (trailing spaces) of a
    /// text, under its operand's collation.
    Text(String, Box<E>),
    /// Whether a text holds a character that is not printable ASCII (PostgreSQL's `x ~ '[^ -~]'`).
    Odd(Box<E>),
    Agg(String, Option<Box<E>>),
}

/// A statement: its items, table (or the `UNION ALL` of statements), joins (select of a table,
/// alias, ON left = right, each side with its `COLLATE` if any), filter, group keys and whether
/// it has `HAVING COUNT(*) > 0`.
#[derive(Debug, Clone)]
struct Select {
    items: Vec<(E, Option<String>)>,
    /// `TOP (n)`.
    top: Option<usize>,
    table: String,
    /// `FROM (SELECT … UNION ALL SELECT …) AS u`: the statements whose rows the table holds.
    union: Vec<Select>,
    /// (true: `INNER`, the rows without a match left out)
    joins: Vec<(Select, E, E, bool)>,
    filter: Option<E>,
    group: Vec<E>,
    /// `ORDER BY`: each key, and whether it is descending (nulls first ascending, last
    /// descending).
    order: Vec<(E, bool)>,
    limit: Option<usize>,
}

/// The tokens of a statement.
#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Word(String),
    Num(String),
    Sym(String),
    /// `'…'`, `''` inside standing for `'`.
    Str(String),
}

/// The functions the fakes know, in capitals and as ClickHouse's documentation spells them.
const CLICKHOUSE_FUNCTIONS: [(&str, &str); 13] = [
    ("COALESCE", "coalesce"),
    ("NULLIF", "nullIf"),
    ("SIGN", "sign"),
    ("FLOOR", "floor"),
    ("ABS", "abs"),
    ("SUM", "sum"),
    ("MIN", "min"),
    ("MAX", "max"),
    ("COUNT", "count"),
    ("TODECIMAL128", "toDecimal128"),
    ("TODECIMAL256", "toDecimal256"),
    ("ISNAN", "isNaN"),
    ("TODATE32", "toDate32"),
];

struct Sql {
    toks: Vec<Tok>,
    at: usize,
    /// Whole-number literals are 32-bit `int`s (when they fit).
    narrow: bool,
    /// Literals with a fraction are doubles ([`Dialect::clickhouse`]).
    floats: bool,
}

impl Sql {
    fn new(q: &str, d: &Dialect) -> Option<Self> {
        let mut toks = Vec::new();
        let cs: Vec<char> = q.chars().collect();
        let mut i = 0;
        while let Some(&c) = cs.get(i) {
            if c.is_whitespace() {
                i += 1;
            } else if c == '\'' {
                let mut s = String::new();
                i += 1;
                loop {
                    let c = *cs.get(i)?;
                    i += 1;
                    if c == '\'' {
                        if cs.get(i) == Some(&'\'') {
                            s.push(c);
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    s.push(c);
                }
                toks.push(Tok::Str(s));
            } else if c == d.open {
                let mut s = String::new();
                i += 1;
                loop {
                    let c = *cs.get(i)?;
                    if c == d.close {
                        if cs.get(i + 1) == Some(&d.close) {
                            s.push(c);
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    s.push(c);
                    i += 1;
                }
                toks.push(Tok::Ident(s));
            } else if c.is_ascii_digit() {
                let start = i;
                // digits, a fraction and an exponent (`5e-1`)
                while cs.get(i).is_some_and(|c| {
                    c.is_ascii_alphanumeric()
                        || *c == '.'
                        || (matches!(c, '-' | '+') && matches!(cs.get(i - 1), Some('e' | 'E')))
                }) {
                    i += 1;
                }
                toks.push(Tok::Num(cs[start..i].iter().collect()));
            } else if c.is_ascii_alphabetic() || c == '_' {
                let start = i;
                while cs.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_') {
                    i += 1;
                }
                let w: String = cs[start..i].iter().collect();
                // ClickHouse reads a function only in its documented spelling
                let called = cs[i..].iter().find(|c| !c.is_whitespace()) == Some(&'(');
                if d.clickhouse && called {
                    let upper = w.to_uppercase();
                    if let Some((_, spelled)) = CLICKHOUSE_FUNCTIONS.iter().find(|(u, _)| *u == upper)
                        && *spelled != w
                    {
                        return None;
                    }
                }
                // Informix's unquoted names are lower case; its keywords are written in capitals
                if d.bare
                    && w.chars().any(|c| c.is_ascii_lowercase())
                    && !w.chars().any(|c| c.is_ascii_uppercase())
                {
                    toks.push(Tok::Ident(w));
                } else {
                    toks.push(Tok::Word(w.to_uppercase()));
                }
            } else {
                let two: String = cs[i..(i + 2).min(cs.len())].iter().collect();
                if ["<>", "<=", ">="].contains(&two.as_str()) {
                    toks.push(Tok::Sym(two));
                    i += 2;
                } else {
                    toks.push(Tok::Sym(c.to_string()));
                    i += 1;
                }
            }
        }
        Some(Self {
            toks,
            at: 0,
            narrow: d.narrow.is_some(),
            floats: d.clickhouse,
        })
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }
    fn word(&mut self, w: &str) -> bool {
        if self.peek() == Some(&Tok::Word(w.into())) {
            self.at += 1;
            return true;
        }
        false
    }
    fn sym(&mut self, s: &str) -> bool {
        if self.peek() == Some(&Tok::Sym(s.into())) {
            self.at += 1;
            return true;
        }
        false
    }
    fn ident(&mut self) -> Option<String> {
        match self.peek()?.clone() {
            Tok::Ident(s) => {
                self.at += 1;
                Some(s)
            }
            _ => None,
        }
    }

    fn select(&mut self) -> Option<Select> {
        if !self.word("SELECT") {
            return None;
        }
        let mut top = None;
        // Informix's `SELECT FIRST n`
        if self.word("FIRST") {
            let Some(Tok::Num(n)) = self.peek().cloned() else {
                return None;
            };
            self.at += 1;
            top = Some(n.parse().ok()?);
        }
        if self.word("TOP") {
            let Some(Tok::Num(n)) = (self.sym("(")).then(|| self.peek().cloned()).flatten() else {
                return None;
            };
            self.at += 1;
            top = Some(n.parse().ok()?);
            if !self.sym(")") {
                return None;
            }
        }
        let mut items = Vec::new();
        if !self.sym("*") {
            loop {
                let e = self.expr()?;
                let alias = if self.word("AS") {
                    Some(self.ident()?)
                } else {
                    None
                };
                items.push((e, alias));
                if !self.sym(",") {
                    break;
                }
            }
        }
        if !self.word("FROM") {
            return None;
        }
        let mut union = Vec::new();
        let mut table = String::new();
        if self.sym("(") {
            union.push(self.select()?);
            while self.word("UNION") {
                if !self.word("ALL") {
                    return None;
                }
                union.push(self.select()?);
            }
            if !(self.sym(")") && self.word("AS")) {
                return None;
            }
            self.ident()?;
        } else {
            table = self.ident()?;
            while self.sym(".") {
                table = self.ident()?;
            }
        }
        let mut joins = Vec::new();
        loop {
            let inner_join = self.word("INNER");
            if !inner_join && !self.word("LEFT") {
                break;
            }
            if !(self.word("JOIN") && self.sym("(")) {
                return None;
            }
            let inner = self.select()?;
            if !(self.sym(")") && self.word("AS")) {
                return None;
            }
            self.ident()?;
            if !self.word("ON") {
                return None;
            }
            let left = self.collated()?;
            if !self.sym("=") {
                return None;
            }
            let right = self.collated()?;
            joins.push((inner, left, right, inner_join));
        }
        let filter = if self.word("WHERE") {
            Some(self.expr()?)
        } else {
            None
        };
        let mut group = Vec::new();
        if self.word("GROUP") {
            if !self.word("BY") {
                return None;
            }
            loop {
                group.push(self.expr()?);
                if !self.sym(",") {
                    break;
                }
            }
        }
        if self.word("HAVING") {
            // `HAVING COUNT(*) > 0`: no group for no rows, as without keys anyway
            self.expr()?;
        }
        let mut order = Vec::new();
        if self.word("ORDER") {
            if !self.word("BY") {
                return None;
            }
            loop {
                let e = self.expr()?;
                let desc = self.word("DESC");
                if !desc {
                    self.word("ASC");
                }
                // PostgreSQL's nulls, where the others put them by default
                if self.word("NULLS") && !self.word(if desc { "LAST" } else { "FIRST" }) {
                    return None;
                }
                order.push((e, desc));
                if !self.sym(",") {
                    break;
                }
            }
        }
        let mut limit = None;
        if self.word("LIMIT") {
            let Some(Tok::Num(n)) = self.peek().cloned() else {
                return None;
            };
            self.at += 1;
            limit = Some(n.parse().ok()?);
        }
        Some(Select {
            items,
            top,
            table,
            union,
            joins,
            filter,
            group,
            order,
            limit,
        })
    }

    fn expr(&mut self) -> Option<E> {
        let mut parts = vec![self.and()?];
        while self.word("OR") {
            parts.push(self.and()?);
        }
        Some(if parts.len() == 1 {
            parts.pop()?
        } else {
            E::Or(parts)
        })
    }

    fn and(&mut self) -> Option<E> {
        let mut parts = vec![self.not()?];
        while self.word("AND") {
            parts.push(self.not()?);
        }
        Some(if parts.len() == 1 {
            parts.pop()?
        } else {
            E::And(parts)
        })
    }

    fn not(&mut self) -> Option<E> {
        if self.word("NOT") {
            return Some(E::Not(Box::new(self.not()?)));
        }
        self.not_and()
    }

    /// An operand and the `COLLATE "C"`, `COLLATE utf8mb4_bin`, … after it: a binary collation.
    fn collated(&mut self) -> Option<E> {
        let a = self.additive()?;
        if self.word("COLLATE") {
            let name = match self.peek()? {
                Tok::Ident(n) | Tok::Word(n) => n.to_uppercase(),
                _ => return None,
            };
            self.at += 1;
            return Some(E::Collate(Box::new(a), name));
        }
        Some(a)
    }

    fn not_and(&mut self) -> Option<E> {
        let a = self.collated()?;
        if self.word("IS") {
            let not = self.word("NOT");
            return self.word("NULL").then(|| E::IsNull(Box::new(a), !not));
        }
        if self.word("IN") {
            if !self.sym("(") {
                return None;
            }
            if self.peek() == Some(&Tok::Word("SELECT".into())) {
                let of = Arc::new(self.select()?);
                return self.sym(")").then(|| E::Among(Box::new(a), of));
            }
            let mut list = vec![self.additive()?];
            while self.sym(",") {
                list.push(self.additive()?);
            }
            return self.sym(")").then(|| E::In(Box::new(a), list));
        }
        if self.sym("~") {
            let odd = matches!(self.peek(), Some(Tok::Str(t)) if t == "[^ -~]");
            self.at += 1;
            return odd.then(|| E::Odd(Box::new(a)));
        }
        for op in ["=", "<>", "<=", ">=", "<", ">"] {
            if self.sym(op) {
                return Some(E::Cmp(op.into(), Box::new(a), Box::new(self.additive()?)));
            }
        }
        Some(a)
    }

    fn additive(&mut self) -> Option<E> {
        let mut a = self.term()?;
        loop {
            let op = if self.sym("+") {
                '+'
            } else if self.sym("-") {
                '-'
            } else {
                return Some(a);
            };
            a = E::Bin(op, Box::new(a), Box::new(self.term()?));
        }
    }

    fn term(&mut self) -> Option<E> {
        let mut a = self.unary()?;
        loop {
            let op = if self.sym("*") {
                '*'
            } else if self.sym("/") {
                '/'
            } else {
                return Some(a);
            };
            a = E::Bin(op, Box::new(a), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Option<E> {
        if self.sym("-") {
            return Some(E::Neg(Box::new(self.unary()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Option<E> {
        let t = self.peek()?.clone();
        self.at += 1;
        Some(match t {
            Tok::Ident(c) => E::Col(c),
            // a decimal literal of up to 4 places is an exact decimal
            Tok::Num(n)
                if !self.floats
                    && n.contains('.')
                    && !n.contains(['e', 'E'])
                    && n.split('.').nth(1)?.len() <= 4 =>
            {
                E::Lit(V::D(decimal_units(&n)?))
            }
            Tok::Num(n) if n.contains(['.', 'e', 'E']) => E::Lit(V::F(n.parse().ok()?)),
            Tok::Num(n) => {
                let n: i64 = n.parse().ok()?;
                E::Lit(if self.narrow && i32::try_from(n).is_ok() {
                    V::N(n)
                } else {
                    V::I(n)
                })
            }
            Tok::Sym(s) if s == "(" => {
                let e = self.expr()?;
                self.sym(")").then_some(e)?
            }
            Tok::Word(w) if w == "NULL" => E::Lit(V::Null),
            Tok::Word(w) if w == "TRUE" || w == "FALSE" => E::Lit(V::B(w == "TRUE")),
            // PostgreSQL's `make_date(y, m, d)`
            Tok::Word(w) if w == "MAKE_DATE" => {
                let mut parts = Vec::new();
                for sym in ["(", ",", ","] {
                    let (true, Some(Tok::Num(n))) = (self.sym(sym), self.peek().cloned()) else {
                        return None;
                    };
                    self.at += 1;
                    parts.push(n.parse::<i64>().ok()?);
                }
                let day = bicraft_locale::calendar::serial_from_civil(parts[0], parts[1], parts[2]);
                self.sym(")").then_some(E::Lit(V::Day(day)))?
            }
            // a text, or SQL Server's `N'…'`
            Tok::Str(t) => {
                // PostgreSQL's `'2.5'::float8`
                if self.sym(":") {
                    let float = self.sym(":") && self.word("FLOAT8");
                    return float.then(|| t.parse().ok().map(|x| E::Lit(V::F(x))))?;
                }
                E::Lit(V::T(text_id(&t)))
            }
            Tok::Word(w) if w == "N" && matches!(self.peek(), Some(Tok::Str(_))) => return self.primary(),
            // PostgreSQL's `E'…'`, whose only escape here is a backslash's own
            Tok::Word(w) if w == "E" && matches!(self.peek(), Some(Tok::Str(_))) => {
                let Some(Tok::Str(t)) = self.peek().cloned() else {
                    return None;
                };
                self.at += 1;
                E::Lit(V::T(text_id(&t.replace("\\\\", "\\"))))
            }
            // MySQL's `_utf8mb4 X'…'`: the text's UTF-8 bytes in hexadecimal
            Tok::Word(w) if w == "_UTF8MB4" => {
                if !self.word("X") {
                    return None;
                }
                let Some(Tok::Str(hex)) = self.peek().cloned() else {
                    return None;
                };
                self.at += 1;
                let bytes = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
                    .collect::<Option<Vec<u8>>>()?;
                let t = String::from_utf8(bytes).ok()?;
                E::Lit(V::T(text_id(&t)))
            }
            Tok::Word(w) if w == "CASE" => {
                let mut arms = Vec::new();
                while self.word("WHEN") {
                    let c = self.expr()?;
                    if !self.word("THEN") {
                        return None;
                    }
                    arms.push((c, self.expr()?));
                }
                let other = if self.word("ELSE") {
                    Some(Box::new(self.expr()?))
                } else {
                    None
                };
                self.word("END").then_some(E::Case(arms, other))?
            }
            // MySQL's `CONVERT(e USING utf8mb4)`: the same text, in utf8mb4
            Tok::Word(w) if w == "CONVERT" => {
                if !self.sym("(") {
                    return None;
                }
                let e = self.expr()?;
                if !(self.word("USING") && self.word("UTF8MB4") && self.sym(")")) {
                    return None;
                }
                E::Cast(Box::new(e), Ty::T)
            }
            Tok::Word(w) if w == "CAST" => {
                if !self.sym("(") {
                    return None;
                }
                let e = self.expr()?;
                if !self.word("AS") {
                    return None;
                }
                // ClickHouse's types hold no null but a `Nullable` one
                let nullable = self.word("NULLABLE");
                if nullable && !self.sym("(") {
                    return None;
                }
                let filled = self.floats && !nullable;
                let ty = if self.word("BIGINT") || self.word("SIGNED") || self.word("INT64") {
                    Ty::I
                } else if self.word("INT256") {
                    // (its whole numbers past 64 bits are held as decimals are)
                    Ty::D
                } else if self.word("DOUBLE") {
                    self.word("PRECISION");
                    Ty::F
                } else if self.word("FLOAT") || self.word("FLOAT64") {
                    Ty::F
                } else if self.word("NVARCHAR") {
                    // SQL Server's `nvarchar(n)` / `nvarchar(max)` of a code page's text: the
                    // same text, under the same collation
                    let (true, Some(Tok::Num(_) | Tok::Word(_))) = (self.sym("("), self.peek().cloned())
                    else {
                        return None;
                    };
                    self.at += 1;
                    if !self.sym(")") {
                        return None;
                    }
                    Ty::T
                } else if self.word("DECIMAL") {
                    // `DECIMAL(38,0)`: the fake keeps 4 places, enough for whole numbers
                    let (true, Some(Tok::Num(_))) = (self.sym("("), self.peek().cloned()) else {
                        return None;
                    };
                    self.at += 1;
                    let (true, Some(Tok::Num(_))) = (self.sym(","), self.peek().cloned()) else {
                        return None;
                    };
                    self.at += 1;
                    if !self.sym(")") {
                        return None;
                    }
                    Ty::D
                } else {
                    return None;
                };
                if nullable && !self.sym(")") {
                    return None;
                }
                let e = self.sym(")").then(|| E::Cast(Box::new(e), ty))?;
                if filled { E::Filled(Box::new(e)) } else { e }
            }
            // GoogleSQL's `NUMERIC '0.0001'`: the exact decimal of the text
            Tok::Word(w) if w == "NUMERIC" && matches!(self.peek(), Some(Tok::Str(_))) => {
                let Some(Tok::Str(t)) = self.peek().cloned() else {
                    return None;
                };
                self.at += 1;
                E::Lit(V::D(decimal_units(&t)?))
            }
            // ClickHouse's `toDecimal128('0.0001', 4)`: the exact decimal of the text
            Tok::Word(w) if w == "TODECIMAL128" => {
                let (true, Some(Tok::Str(t))) = (self.sym("("), self.peek().cloned()) else {
                    return None;
                };
                self.at += 1;
                let (true, Some(Tok::Num(scale))) = (self.sym(","), self.peek().cloned()) else {
                    return None;
                };
                self.at += 1;
                (scale == "4" && self.sym(")")).then_some(E::Lit(V::D(decimal_units(&t)?)))?
            }
            // ClickHouse's `toDecimal256(1, 0)` and `toDecimal256(c, 38)`: the same number, of more digits
            Tok::Word(w) if w == "TODECIMAL256" => {
                if !self.sym("(") {
                    return None;
                }
                let e = self.expr()?;
                let (true, Some(Tok::Num(scale))) = (self.sym(","), self.peek().cloned()) else {
                    return None;
                };
                self.at += 1;
                (["0", "38"].contains(&scale.as_str()) && self.sym(")")).then_some(e)?
            }
            // ClickHouse's `nan`, Trino's `nan()`
            Tok::Word(w) if w == "NAN" => {
                if self.sym("(") && !self.sym(")") {
                    return None;
                }
                E::Lit(V::F(f64::NAN))
            }
            // Snowflake's `COLLATE(e, 'utf8')`
            Tok::Word(w) if w == "COLLATE" => {
                if !self.sym("(") {
                    return None;
                }
                let e = self.expr()?;
                let (true, Some(Tok::Str(name))) = (self.sym(","), self.peek().cloned()) else {
                    return None;
                };
                self.at += 1;
                self.sym(")")
                    .then(|| E::Collate(Box::new(e), name.to_uppercase()))?
            }
            Tok::Word(w) if ["SIGN", "FLOOR", "ABS", "ISNAN", "IS_NAN"].contains(&w.as_str()) => {
                if !self.sym("(") {
                    return None;
                }
                let x = self.expr()?;
                self.sym(")").then(|| E::Fn(w, Box::new(x)))?
            }
            Tok::Word(w) if ["UPPER", "RTRIM"].contains(&w.as_str()) => {
                if !self.sym("(") {
                    return None;
                }
                let x = self.expr()?;
                self.sym(")").then(|| E::Text(w, Box::new(x)))?
            }
            Tok::Word(w) if w == "NULLIF" => {
                if !self.sym("(") {
                    return None;
                }
                let a = self.expr()?;
                if !self.sym(",") {
                    return None;
                }
                let b = self.expr()?;
                self.sym(")").then(|| E::NullIf(Box::new(a), Box::new(b)))?
            }
            Tok::Word(w) if w == "COALESCE" => {
                if !self.sym("(") {
                    return None;
                }
                let mut v = vec![self.expr()?];
                while self.sym(",") {
                    v.push(self.expr()?);
                }
                self.sym(")").then_some(E::Coalesce(v))?
            }
            Tok::Word(w) if ["SUM", "MIN", "MAX", "COUNT", "COUNT_BIG", "BOOL_OR"].contains(&w.as_str()) => {
                if !self.sym("(") {
                    return None;
                }
                let arg = if self.sym("*") {
                    None
                } else {
                    Some(Box::new(self.expr()?))
                };
                self.sym(")").then_some(E::Agg(w, arg))?
            }
            _ => return None,
        })
    }
}

/// The ten-thousandths of a decimal text of up to 4 places (`-0.5`, `0.0001`).
fn decimal_units(t: &str) -> Option<i128> {
    let (whole, frac) = t.split_once('.')?;
    if frac.len() > 4 {
        return None;
    }
    format!("{whole}{frac:0<4}").parse::<i128>().ok()
}

/// A row: its columns' values by name.
type Env = Vec<(String, V)>;
/// A table or answer: its columns with their types, and its rows.
type Rows = (Vec<(String, Ty)>, Vec<Env>);

fn get(env: &Env, c: &str) -> Result<V, String> {
    env.iter()
        .find(|(n, _)| n == c)
        .map(|(_, v)| *v)
        .ok_or_else(|| format!("no column {c}"))
}

fn eval(e: &E, env: &Env, group: &[Env], d: &Dialect) -> Result<V, String> {
    let wrap = d.narrow == Some(Overflow::Wrap);
    Ok(match e {
        E::Col(c) => get(env, c)?,
        E::Lit(v) => *v,
        E::Collate(x, name) => {
            // a code-page column under a collation of another character set or code page: MySQL
            // refuses it, SQL Server converts its characters
            if raw_region(x) && d.charset.is_some_and(|cs| !name.contains(cs)) {
                return Err(format!("COLLATE {name} of a column in another character set"));
            }
            eval(x, env, group, d)?
        }
        E::Neg(x) => {
            let x = eval(x, env, group, d)?;
            let zero = if matches!(x, V::N(_)) { V::N(0) } else { V::I(0) };
            arith('-', zero, x, wrap)?
        }
        E::Bin(op, a, b) => {
            let (a, b) = (eval(a, env, group, d)?, eval(b, env, group, d)?);
            floats_apart(d, a, b)?;
            arith(*op, a, b, wrap)?
        }
        E::Cmp(op, a, b) => {
            let c = coll_among(&[a, b], d);
            let order = match (eval(a, env, group, d)?, eval(b, env, group, d)?) {
                // texts in the collation's order
                (V::T(x), V::T(y)) => Some(text_order(
                    &text_at(x).ok_or("no such text")?,
                    &text_at(y).ok_or("no such text")?,
                    c,
                )),
                // PostgreSQL's `x <> 'NaN'` of a number, where it is equal to itself and over every other
                (x, V::T(y)) if x.f().is_some() && text_at(y).is_some_and(|t| *t == *"NaN") => {
                    Some(match x.f().is_some_and(f64::is_nan) {
                        true => std::cmp::Ordering::Equal,
                        false => std::cmp::Ordering::Less,
                    })
                }
                (x, y) => compare(keyed(x, c), keyed(y, c)),
            };
            match order {
                None => V::Null,
                Some(o) => V::B(match op.as_str() {
                    "=" => o.is_eq(),
                    "<>" => o.is_ne(),
                    "<" => o.is_lt(),
                    "<=" => o.is_le(),
                    ">" => o.is_gt(),
                    _ => o.is_ge(),
                }),
            }
        }
        E::And(v) => {
            let mut out = V::B(true);
            for x in v {
                match eval(x, env, group, d)? {
                    V::B(false) => return Ok(V::B(false)),
                    V::B(true) => {}
                    _ => out = V::Null,
                }
            }
            out
        }
        E::Or(v) => {
            let mut out = V::B(false);
            for x in v {
                match eval(x, env, group, d)? {
                    V::B(true) => return Ok(V::B(true)),
                    V::B(false) => {}
                    _ => out = V::Null,
                }
            }
            out
        }
        E::Not(x) => match eval(x, env, group, d)? {
            V::B(b) => V::B(!b),
            _ => V::Null,
        },
        E::NullIf(a, b) => {
            let c = coll_among(&[a, b], d);
            let a = eval(a, env, group, d)?;
            if compare(keyed(a, c), keyed(eval(b, env, group, d)?, c)).is_some_and(|o| o.is_eq()) {
                V::Null
            } else {
                a
            }
        }
        E::IsNull(x, null) => V::B((eval(x, env, group, d)? == V::Null) == *null),
        E::In(x, list) => {
            let all: Vec<&E> = std::iter::once(&**x).chain(list).collect();
            let c = coll_among(&all, d);
            let x = keyed(eval(x, env, group, d)?, c);
            if x == V::Null {
                return Ok(V::Null);
            }
            let mut found = false;
            for l in list {
                found |= compare(x, keyed(eval(l, env, group, d)?, c)).is_some_and(|o| o.is_eq());
            }
            V::B(found)
        }
        E::Among(..) => return Err("a select within a condition of no filter".into()),
        E::OneOf(x, of) => match whole_key(eval(x, env, group, d)?)? {
            None => V::Null,
            Some(k) => V::B(of.contains(&k)),
        },
        E::Case(arms, other) => {
            for (c, v) in arms {
                if eval(c, env, group, d)? == V::B(true) {
                    return eval(v, env, group, d);
                }
            }
            match other {
                Some(o) => eval(o, env, group, d)?,
                None => V::Null,
            }
        }
        E::Coalesce(v) => {
            for x in v {
                let x = eval(x, env, group, d)?;
                if x != V::Null {
                    return Ok(x);
                }
            }
            V::Null
        }
        E::Cast(x, ty) => match (eval(x, env, group, d)?.wide(), ty) {
            (V::Null, _) => V::Null,
            (v @ V::T(_), Ty::T) => v,
            (_, Ty::T) => return Err("the fake casts only texts to nvarchar".into()),
            (v, Ty::F) => V::F(v.f().ok_or("not a number")?),
            (V::I(i), Ty::D) => V::D(i128::from(i) * 10_000),
            (V::D(x), Ty::D) => V::D(x),
            (_, Ty::D) => return Err("the fake casts only numbers without a fraction to a decimal".into()),
            (V::I(i), _) => V::I(i),
            (v, _) => {
                let x = v.f().ok_or("not a number")?;
                if x.is_nan() {
                    return Err("bigint out of range".into());
                }
                V::I(x.round() as i64)
            }
        },
        E::Filled(x) => match eval(x, env, group, d)? {
            V::Null => return Err("Cannot convert NULL value to non-Nullable type".into()),
            v => v,
        },
        E::Fn(f, x) => match eval(x, env, group, d)? {
            V::Null => V::Null,
            v => {
                let x = v.f().ok_or("not a number")?;
                match f.as_str() {
                    "ISNAN" => return Ok(V::I(i64::from(x.is_nan()))),
                    "IS_NAN" => return Ok(V::B(x.is_nan())),
                    _ => {}
                }
                V::F(match f.as_str() {
                    "SIGN" => {
                        if x == 0.0 {
                            0.0
                        } else {
                            x.signum()
                        }
                    }
                    "FLOOR" => x.floor(),
                    _ => x.abs(),
                })
            }
        },
        E::Odd(x) => match eval(x, env, group, d)? {
            V::Null => V::Null,
            V::T(i) => V::B(
                text_at(i)
                    .ok_or("no such text")?
                    .chars()
                    .any(|c| !(' '..='~').contains(&c)),
            ),
            _ => return Err("~ of a value that is not a text".into()),
        },
        E::Text(f, x) => match eval(x, env, group, d)? {
            V::Null => V::Null,
            V::T(i) => {
                let t = text_at(i).ok_or("no such text")?;
                V::T(text_id(&if f == "UPPER" && matches!(**x, E::Collate(..)) {
                    // PostgreSQL's `UPPER(x COLLATE "C")` (no other dialect writes `UPPER` of a
                    // collated operand): the C collation's case mapping, ASCII letters only
                    t.to_ascii_uppercase()
                } else if f == "UPPER" && turkish(x, d) {
                    // a Turkish collation's: `i` to `İ`, `ı` to `I`
                    t.chars()
                        .map(|c| match c {
                            'i' => "İ".to_string(),
                            'ı' => "I".to_string(),
                            c => c.to_uppercase().collect(),
                        })
                        .collect()
                } else if f == "UPPER" {
                    t.to_uppercase()
                } else {
                    t.trim_end_matches(' ').to_string()
                }))
            }
            _ => return Err(format!("{f} of a value that is not a text")),
        },
        E::Agg(f, arg) => {
            let Some(arg) = arg else {
                return Ok(V::I(group.len() as i64));
            };
            let mut vals = Vec::new();
            for r in group {
                let v = eval(arg, r, &[], d)?;
                if v != V::Null {
                    vals.push(v);
                }
            }
            match f.as_str() {
                "COUNT" | "COUNT_BIG" => V::I(vals.len() as i64),
                "BOOL_OR" => vals
                    .iter()
                    .find(|v| **v == V::B(true))
                    .or(vals.first())
                    .map_or(V::Null, |v| *v),
                "SUM" => {
                    let mut acc = V::Null;
                    for v in vals {
                        acc = if acc == V::Null {
                            v
                        } else {
                            floats_apart(d, acc, v)?;
                            arith('+', acc, v, wrap)?
                        };
                    }
                    acc
                }
                _ => {
                    let mut acc = V::Null;
                    for v in vals {
                        let better =
                            compare(v, acc).is_none_or(|o| if f == "MIN" { o.is_lt() } else { o.is_gt() });
                        if acc == V::Null || better {
                            acc = v;
                        }
                    }
                    acc
                }
            }
        }
    })
}

/// An error for a decimal with a double in a dialect whose decimals never meet doubles
/// ([`Dialect::clickhouse`]).
fn floats_apart(d: &Dialect, a: V, b: V) -> Result<(), String> {
    if d.clickhouse && matches!((a, b), (V::D(_), V::F(_)) | (V::F(_), V::D(_))) {
        return Err("Illegal types of arguments: a decimal and a double".into());
    }
    Ok(())
}

/// The type of an expression's values (for a column of NULLs too); `None` for `NULL`.
fn ty_of(e: &E, cols: &[(String, Ty)]) -> Option<Ty> {
    let t = |x: &E| ty_of(x, cols);
    // the widest of the parts that have a type
    let widest = |v: &mut dyn Iterator<Item = Option<Ty>>| {
        v.flatten().reduce(|a, b| match (a, b) {
            (Ty::F, _) | (_, Ty::F) => Ty::F,
            (Ty::D, _) | (_, Ty::D) => Ty::D,
            (Ty::N, Ty::N) => Ty::N,
            _ => Ty::I,
        })
    };
    match e {
        E::Col(c) => cols.iter().find(|(n, _)| n == c).map(|(_, t)| *t),
        E::Lit(v) => v.ty(),
        E::Neg(x) | E::NullIf(x, _) | E::Collate(x, _) | E::Filled(x) => t(x),
        E::Bin(_, a, b) => widest(&mut [t(a), t(b)].into_iter()),
        E::Case(arms, other) => widest(&mut arms.iter().map(|(_, v)| t(v)).chain(other.iter().map(|o| t(o)))),
        E::Coalesce(v) => widest(&mut v.iter().map(t)),
        E::Cast(_, ty) => Some(*ty),
        E::Fn(..) => Some(Ty::F),
        E::Text(..) => Some(Ty::T),
        E::Odd(..) => Some(Ty::B),
        E::Agg(f, Some(x)) if f != "COUNT" && f != "COUNT_BIG" => t(x),
        _ => Some(Ty::I),
    }
}

/// Tables given from outside, in place of the ones above, to one fake server.
#[derive(Default)]
struct Served {
    tables: HashMap<String, Rows>,
    /// A sum past 64 bits is their bound (MySQL's `CAST(SUM(…) AS SIGNED)`).
    saturates: bool,
}

thread_local! {
    /// What the statement this thread of a fake server answers is asked of.
    static SERVED: std::cell::RefCell<Option<Arc<Served>>> = const { std::cell::RefCell::new(None) };
}

fn served() -> Option<Arc<Served>> {
    SERVED.with(|s| s.borrow().clone())
}

/// A table's rows and columns; with `narrow`, its whole numbers but `ID` are 32-bit `int`s.
fn table(name: &str, narrow: bool, many: bool) -> Option<Rows> {
    let int = |v: Option<i64>| v.map_or(V::Null, if narrow { V::N } else { V::I });
    let text = |t: &str| V::T(text_id(t));
    let ty = |n: &str, t: Ty| {
        (
            n.to_string(),
            if narrow && t == Ty::I && n != "ID" {
                Ty::N
            } else {
                t
            },
        )
    };
    if let Some(s) = served() {
        return s.tables.get(name).cloned();
    }
    match name {
        "sales" => Some((
            SALE_COLS.iter().map(|(n, t)| ty(n, *t)).collect(),
            SALES
                .iter()
                .map(|r| {
                    let vals = [
                        V::I(r.0),
                        int(r.1),
                        int(r.2),
                        r.3.map_or(V::Null, V::F),
                        r.4.map_or(V::Null, |d| V::D(i128::from(d))),
                        int(r.5),
                        REGIONS
                            .get(usize::try_from(r.0 - 1).unwrap_or(usize::MAX))
                            .copied()
                            .flatten()
                            .map_or(V::Null, text),
                    ];
                    SALE_COLS.iter().map(|(n, _)| n.to_string()).zip(vals).collect()
                })
                // with `many`, a sale for each generated REGION value: groups 1 to 3, no product
                .chain(generated().iter().enumerate().filter(|_| many).map(|(k, t)| {
                    let k = i64::try_from(k).unwrap();
                    let vals = [
                        V::I(100 + k),
                        int(Some(k % 3 + 1)),
                        int(Some(k % 7 - 2)),
                        V::Null,
                        V::Null,
                        V::Null,
                        text(t),
                    ];
                    SALE_COLS.iter().map(|(n, _)| n.to_string()).zip(vals).collect()
                }))
                .collect(),
        )),
        "product" => Some((
            PRODUCT_COLS.iter().map(|(n, t)| ty(n, *t)).collect(),
            PRODUCTS
                .iter()
                .map(|r| {
                    let vals = [
                        V::I(r.0),
                        r.1.map_or(V::Null, |d| V::D(i128::from(d))),
                        r.2.map_or(V::Null, V::F),
                        int(r.3),
                        text(r.4),
                    ];
                    PRODUCT_COLS
                        .iter()
                        .map(|(n, _)| n.to_string())
                        .zip(vals)
                        .collect()
                })
                .collect(),
        )),
        "category" => Some((
            CATEGORY_COLS.iter().map(|(n, t)| ty(n, *t)).collect(),
            CATEGORIES
                .iter()
                .map(|r| {
                    let vals = [
                        V::I(r.0),
                        r.1.map_or(V::Null, V::F),
                        int(r.2),
                        int(r.3),
                        text(r.4),
                    ];
                    CATEGORY_COLS
                        .iter()
                        .map(|(n, _)| n.to_string())
                        .zip(vals)
                        .collect()
                })
                .collect(),
        )),
        "segment" => Some((
            SEGMENT_COLS.iter().map(|(n, t)| ty(n, *t)).collect(),
            SEGMENTS
                .iter()
                .map(|r| {
                    let vals = [V::I(r.0), r.1.map_or(V::Null, V::F), int(r.2)];
                    SEGMENT_COLS
                        .iter()
                        .map(|(n, _)| n.to_string())
                        .zip(vals)
                        .collect()
                })
                .collect(),
        )),
        "word" | "kanji" => Some((
            WORD_COLS.iter().map(|(n, t)| ty(n, *t)).collect(),
            if name == "word" { WORDS } else { KANJI }
                .iter()
                .map(|r| {
                    let vals = [V::I(r.0), int(r.1), r.2.map_or(V::Null, text)];
                    WORD_COLS.iter().map(|(n, _)| n.to_string()).zip(vals).collect()
                })
                .collect(),
        )),
        _ => None,
    }
}

/// A whole number or a day as a key; `None`: null.
fn whole_key(v: V) -> Result<Option<i64>, String> {
    match v.wide() {
        V::Null => Ok(None),
        V::I(n) | V::Day(n) => Ok(Some(n)),
        _ => Err("the fake looks whole numbers and days up in a select".into()),
    }
}

/// The condition `e` with each select within it answered.
fn settled(e: &E, d: &Dialect) -> Result<E, String> {
    let all = |v: &[E]| v.iter().map(|x| settled(x, d)).collect::<Result<Vec<_>, _>>();
    let one = |x: &E| settled(x, d).map(Box::new);
    Ok(match e {
        E::Among(x, of) => {
            let (cols, rows) = answer_select(of, d)?;
            let mut keys = std::collections::HashSet::new();
            if cols.len() != 1 {
                return Err("subquery has too many columns".into());
            }
            for r in rows {
                // (one null among them and nothing is out of the list: none is sent)
                let k = whole_key(r.first().ok_or("no column")?.1)?;
                keys.insert(k.ok_or("a null key in the select within")?);
            }
            E::OneOf(x.clone(), Arc::new(keys))
        }
        E::And(v) => E::And(all(v)?),
        E::Or(v) => E::Or(all(v)?),
        E::Not(x) => E::Not(one(x)?),
        E::Cmp(op, a, b) => E::Cmp(op.clone(), one(a)?, one(b)?),
        E::Case(arms, other) => E::Case(
            (arms.iter())
                .map(|(c, v)| Ok((settled(c, d)?, settled(v, d)?)))
                .collect::<Result<_, String>>()?,
            other.as_deref().map(one).transpose()?,
        ),
        e => e.clone(),
    })
}

/// The rows and columns of `q` (the joined columns after the table's).
fn rows_of(q: &Select, d: &Dialect) -> Result<Rows, String> {
    if (!q.order.is_empty() || q.limit.is_some()) && !q.group.is_empty() {
        return Err("the fake sorts and cuts no grouping, only a select from one".into());
    }
    let (mut cols, mut rows) = if q.union.is_empty() {
        table(&q.table, d.narrow.is_some(), d.many).ok_or("no such table")?
    } else {
        // the branches' rows one after the other, under the first one's columns
        let mut all: Option<Rows> = None;
        for b in &q.union {
            let (bcols, brows) = answer_select(b, d)?;
            match &mut all {
                None => all = Some((bcols, brows)),
                Some((cols, rows)) => {
                    if bcols.len() != cols.len() {
                        return Err("the parts of a UNION ALL have different columns".into());
                    }
                    let names: Vec<String> = cols.iter().map(|(n, _)| n.clone()).collect();
                    rows.extend(
                        brows
                            .into_iter()
                            .map(|r| names.iter().cloned().zip(r.into_iter().map(|(_, v)| v)).collect()),
                    );
                }
            }
        }
        all.ok_or("an empty UNION ALL")?
    };
    for (inner, left, right, inner_join) in &q.joins {
        let (icols, irows) = answer_select(inner, d)?;
        // the keys compare under an explicit `COLLATE`, else under the collation of REGION
        // (the right key keeps the one of the column its select renames), else byte for byte
        let renamed = match right {
            E::Col(alias) => inner
                .items
                .iter()
                .find(|(_, a)| a.as_deref() == Some(alias.as_str()))
                .map_or_else(|| right.clone(), |(e, _)| e.clone()),
            other => other.clone(),
        };
        let coll = coll_among(&[left, &renamed], d);
        let equal = |a: V, b: V| match (a, b) {
            (V::T(x), V::T(y)) => match (text_at(x), text_at(y)) {
                (Some(x), Some(y)) => text_order(&x, &y, coll).is_eq(),
                _ => false,
            },
            _ => compare(a, b).is_some_and(|o| o.is_eq()),
        };
        let mut joined = Vec::with_capacity(rows.len());
        for mut r in rows {
            let key = eval(left, &r, &[], d)?;
            let hit: Vec<&Env> = irows
                .iter()
                .filter(|ir| equal(key, eval(right, ir, &[], d).unwrap_or(V::Null)))
                .collect();
            if hit.len() > 1 {
                return Err("the fake joins at most one row".into());
            }
            if *inner_join && hit.is_empty() {
                continue;
            }
            for (n, _) in &icols {
                let v = hit.first().map_or(Ok(V::Null), |ir| get(ir, n))?;
                r.push((n.clone(), v));
            }
            joined.push(r);
        }
        rows = joined;
        cols.extend(icols);
    }
    if let Some(f) = &q.filter {
        let f = &settled(f, d)?;
        let mut kept = Vec::new();
        for r in rows {
            if eval(f, &r, &[], d)? == V::B(true) {
                kept.push(r);
            }
        }
        rows = kept;
    }
    for (e, desc) in q.order.iter().rev() {
        let mut keyed = rows
            .into_iter()
            .map(|r| Ok((eval(e, &r, &[], d)?, r)))
            .collect::<Result<Vec<_>, String>>()?;
        keyed.sort_by(|(a, _), (b, _)| {
            let o = match (a, b) {
                (V::Null, V::Null) => std::cmp::Ordering::Equal,
                (V::Null, _) => std::cmp::Ordering::Less,
                (_, V::Null) => std::cmp::Ordering::Greater,
                _ => compare(*a, *b).unwrap(),
            };
            if *desc { o.reverse() } else { o }
        });
        rows = keyed.into_iter().map(|(_, r)| r).collect();
    }
    rows.truncate(q.limit.unwrap_or(usize::MAX));
    Ok((cols, rows))
}

/// The columns and rows `q` returns.
fn answer_select(q: &Select, d: &Dialect) -> Result<Rows, String> {
    let (cols, rows) = rows_of(q, d)?;
    if q.items.is_empty() {
        return Ok((cols, rows));
    }
    let name = |i: usize, e: &E, alias: &Option<String>| match (alias, e) {
        (Some(a), _) => a.clone(),
        (None, E::Col(c)) => c.clone(),
        _ => format!("c{i}"),
    };
    let out_cols: Vec<(String, Ty)> = q
        .items
        .iter()
        .enumerate()
        .map(|(i, (e, a))| (name(i, e, a), ty_of(e, &cols).unwrap_or(Ty::I)))
        .collect();
    let grouped = !q.group.is_empty() || q.items.iter().any(|(e, _)| aggregates(e));
    let groups: Vec<Vec<Env>> = if !grouped {
        rows.into_iter().map(|r| vec![r]).collect()
    } else {
        let mut groups: Vec<(Vec<V>, Vec<Env>)> = Vec::new();
        for r in rows {
            let k: Vec<V> = q
                .group
                .iter()
                .map(|g| Ok(keyed(eval(g, &r, &[], d)?, coll_among(&[g], d))))
                .collect::<Result<_, String>>()?;
            match groups.iter_mut().find(|(g, _)| *g == k) {
                Some((_, m)) => m.push(r),
                None => groups.push((k, vec![r])),
            }
        }
        groups.into_iter().map(|(_, m)| m).collect()
    };
    let mut out = Vec::new();
    for g in &groups {
        let first = g.first().ok_or("an empty group")?;
        let mut row = Env::new();
        for ((e, _), (n, _)) in q.items.iter().zip(&out_cols) {
            row.push((n.clone(), eval(e, first, g, d)?));
        }
        out.push(row);
    }
    Ok((out_cols, out))
}

/// What a narrow dialect's `int` does past 2^31.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Overflow {
    /// Fails the statement (SQL Server).
    Error,
    /// Keeps the low 32 bits (Spark without ANSI mode).
    Wrap,
}

/// How a fake quotes names (`open` … `close`), whether its whole numbers are 32-bit `int`s, how
/// Sales[REGION] compares (its collation), whether an explicit binary `COLLATE` ignores
/// trailing spaces (MySQL's `utf8mb4_bin`, SQL Server's `BIN2`), whether lower-case words are
/// names (Informix's unquoted ones), whether Sales holds the generated REGION values too
/// ([`generated`]) and whether ClickHouse's rules hold (`clickhouse`): a literal with a fraction
/// is a double that no decimal meets in arithmetic, and a function name is read only as its
/// documentation spells it ([`CLICKHOUSE_FUNCTIONS`]), as its names are case-sensitive.
struct Dialect {
    open: char,
    close: char,
    narrow: Option<Overflow>,
    region: Coll,
    pad: bool,
    bare: bool,
    many: bool,
    clickhouse: bool,
    /// REGION's character set or code page when it is not Unicode, as a word of the names of
    /// its collations (`LATIN1`, `TURKISH`, `JAPANESE`, …): an explicit `COLLATE` of another
    /// one on it fails ([`raw_region`]), a Turkish one upper-cases `i` to `İ` ([`turkish`]).
    charset: Option<&'static str>,
}

const PG: Dialect = Dialect {
    open: '"',
    close: '"',
    narrow: None,
    region: Coll::Exact,
    pad: false,
    bare: false,
    many: false,
    clickhouse: false,
    charset: None,
};
/// PostgreSQL over `integer` columns, whose products and sums fail past 2^31.
const PG_INT: Dialect = Dialect {
    open: '"',
    close: '"',
    narrow: Some(Overflow::Error),
    region: Coll::Exact,
    pad: false,
    bare: false,
    many: false,
    clickhouse: false,
    charset: None,
};
const MY: Dialect = Dialect {
    open: '`',
    close: '`',
    narrow: None,
    region: Coll::Exact,
    pad: true,
    bare: false,
    many: false,
    clickhouse: false,
    charset: None,
};
const SF: Dialect = PG;
const MS: Dialect = Dialect {
    open: '[',
    close: ']',
    narrow: Some(Overflow::Error),
    region: Coll::Exact,
    pad: true,
    bare: false,
    many: false,
    clickhouse: false,
    charset: None,
};
const DBX: Dialect = Dialect {
    open: '`',
    close: '`',
    narrow: Some(Overflow::Wrap),
    region: Coll::Exact,
    pad: false,
    bare: false,
    many: false,
    clickhouse: false,
    charset: None,
};

/// A fake's answer: its columns with their types and whether each is a `SUM`, and its rows as
/// text.
type Answer = (Vec<(String, Ty, bool)>, Vec<Vec<Option<String>>>);

/// A fake's answer to statement `q`: the columns and their types, the rows as text.
fn answer(d: &Dialect, q: &str) -> Result<Answer, String> {
    let mut sql = Sql::new(q, d).ok_or("cannot read the statement")?;
    let select = sql.select().ok_or("cannot read the statement")?;
    let limit = select.top;
    let (cols, rows) = answer_select(&select, d)?;
    let sums = select
        .items
        .iter()
        .map(|(e, _)| matches!(e, E::Agg(f, Some(_)) if f == "SUM"));
    let cols = cols
        .into_iter()
        .zip(sums.chain(std::iter::repeat(false)))
        .map(|((n, t), sum)| (n, t, sum))
        .collect();
    let rows = rows
        .iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(|r| r.iter().map(|(_, v)| v.text()).collect())
        .collect();
    Ok((cols, rows))
}

/// Measures the source now computes: sums and differences with constants and blanks, `RELATED`
/// columns (a Currency by a whole number, a double), `FILTER` conditions, a negation.
const MEASURES: &[(&str, &str)] = &[
    ("Plus", "SUMX(Sales, Sales[QTY] + Sales[PRICE])"),
    ("Net", "SUMX(Sales, Sales[AMOUNT] - Sales[QTY])"),
    ("Scaled", "MINX(Sales, Sales[PRICE] * 2 - 1)"),
    ("Fees", "AVERAGEX(Sales, Sales[AMOUNT] * 3 + Sales[AMOUNT])"),
    ("Back", "MAXX(Sales, -Sales[QTY] + 1)"),
    ("Listed", "SUMX(Sales, Sales[QTY] * RELATED(Product[LIST]))"),
    (
        "Heavy",
        "AVERAGEX(Sales, Sales[QTY] * RELATED(Product[WEIGHT]) + 0.5)",
    ),
    (
        "Big",
        "SUMX(FILTER(Sales, Sales[QTY] >= 2 && Sales[GRP] IN {1, 3}), Sales[QTY] * Sales[PRICE])",
    ),
    ("Small", "COUNTX(FILTER(Sales, Sales[QTY] < 5), Sales[PRICE])"),
    ("NotOne", "SUMX(FILTER(Sales, Sales[QTY] <> 1), Sales[AMOUNT])"),
    (
        "Cat2",
        "SUMX(FILTER(Sales, RELATED(Product[CAT]) = 2), Sales[AMOUNT] + 1)",
    ),
];

/// Measures whose values pass 2^31 (a product, a sum, a product in a condition): a 32-bit `int`
/// of the source would fail or wrap.
const WIDE: &[(&str, &str)] = &[
    ("Huge", "SUMX(Sales, Sales[QTY] * 1000000000)"),
    ("Edge", "MAXX(Sales, Sales[QTY] + 2147483647)"),
    (
        "HugeIf",
        "COUNTX(FILTER(Sales, Sales[QTY] * 1000000000 > 3000000000), Sales[ID])",
    ),
];

/// Measures of `||` and `NOT` conditions (a blank in a list under `NOT`), `IF` and `SWITCH`
/// bodies (no else, whole numbers with doubles, Currency branches, a blank subject),
/// and divisions: `DIVIDE` by 0 and by a blank (blank, or the alternate result), `/` by
/// constants, a `RELATED` divisor, a quotient in a condition.
const MORE: &[(&str, &str)] = &[
    (
        "Either",
        "SUMX(FILTER(Sales, Sales[QTY] > 3 || Sales[GRP] = 3), Sales[PRICE])",
    ),
    (
        "NotIn",
        "COUNTX(FILTER(Sales, NOT(Sales[GRP] IN {1, 2})), Sales[ID])",
    ),
    (
        "NotBoth",
        "SUMX(FILTER(Sales, NOT (Sales[QTY] >= 2 && Sales[QTY] <= 4) || RELATED(Product[CAT]) IN {2}), \
         Sales[AMOUNT])",
    ),
    (
        "Clipped",
        "SUMX(Sales, IF(Sales[QTY] > 0, Sales[QTY] * Sales[PRICE], 0))",
    ),
    ("Cheap", "SUMX(Sales, IF(Sales[PRICE] < 1, Sales[AMOUNT]))"),
    (
        "Mixed",
        "MINX(Sales, IF(Sales[GRP] = 2, Sales[QTY], Sales[PRICE]))",
    ),
    (
        "Floor",
        "AVERAGEX(Sales, IF(NOT(Sales[QTY] IN {4, 7}), Sales[AMOUNT], Sales[AMOUNT] * -2))",
    ),
    (
        "Banded",
        "SUMX(Sales, SWITCH(Sales[GRP], 1, Sales[QTY], 2, Sales[QTY] * 10, -1))",
    ),
    (
        "Sign",
        "MAXX(Sales, SWITCH(TRUE(), Sales[PRICE] > 1, 1, Sales[PRICE] < 0, -1, 0))",
    ),
    ("Unit", "SUMX(Sales, DIVIDE(Sales[PRICE], Sales[QTY] - 4))"),
    ("UnitOr", "SUMX(Sales, DIVIDE(Sales[QTY], Sales[QTY] - 4, 100))"),
    ("Quarter", "AVERAGEX(Sales, Sales[QTY] / 4 - Sales[PRICE] / -0.5)"),
    (
        "PerKg",
        "SUMX(Sales, DIVIDE(Sales[QTY], RELATED(Product[WEIGHT])))",
    ),
    (
        "Ratio",
        "COUNTX(FILTER(Sales, DIVIDE(Sales[QTY], Sales[GRP]) > 1), Sales[ID])",
    ),
];

/// Statements the sources get for [`MORE`]: a list under `NOT` is never NULL, a division starts
/// from the double 1 and divides by `NULLIF(y, 0)` (by a constant as it is).
const WANT_PG: &[&str] = &[
    "(NOT (CAST(\"GRP\" AS bigint) IS NOT NULL AND CAST(\"GRP\" AS bigint) IN (1, 2)))",
    " OR ",
    "ELSE CAST(0 AS bigint) END",
    "(CAST(1 AS double precision) * (CAST(\"PRICE\" AS double precision)) / NULLIF(",
    "/ CAST(4 AS bigint))",
];
const WANT_MY: &[&str] = &[
    "(NOT (`GRP` IS NOT NULL AND `GRP` IN (1, 2)))",
    " OR ",
    "(1e0 * (`PRICE`) / NULLIF(",
];
const WANT_SF: &[&str] = &[
    "(NOT (\"GRP\" IS NOT NULL AND \"GRP\" IN (1, 2)))",
    " OR ",
    "(CAST(1e0 AS DOUBLE) * (CAST(\"PRICE\" AS DOUBLE)) / NULLIF(",
];
const WANT_MS: &[&str] = &[
    "(NOT (CAST([GRP] AS bigint) IS NOT NULL AND CAST([GRP] AS bigint) IN (1, 2)))",
    " OR ",
    "(CAST(1e0 AS float) * (CAST([PRICE] AS float)) / NULLIF(",
];
const WANT_DBX: &[&str] = &[
    "(NOT (CAST(`GRP` AS DECIMAL(38,0)) IS NOT NULL AND CAST(`GRP` AS DECIMAL(38,0)) IN (1, 2)))",
    " OR ",
    "(CAST(1e0 AS DOUBLE) * (CAST(`PRICE` AS DOUBLE)) / NULLIF(",
];

/// Divisions by a column where no row divides a value by a blank or 0 (a `FILTER`, an `IF`, a
/// `SWITCH` arm keeps those out; a blank divided by a blank is blank), and Currency arithmetic:
/// quotients and products by whole numbers and doubles rounded half away from zero (ties at half
/// a ten-thousandth, negative ones too: -5.5001 / 2, 0.0007 / -2), a number divided by a
/// Currency, Currency by Currency.
const DIVS: &[(&str, &str)] = &[
    (
        "PerQty",
        "SUMX(FILTER(Sales, Sales[QTY] <> 0), Sales[PRICE] / Sales[QTY])",
    ),
    (
        "Blanks",
        "SUMX(FILTER(Sales, Sales[GRP] <> 1), Sales[PRICE] / Sales[QTY])",
    ),
    (
        "Guarded",
        "SUMX(Sales, IF(Sales[QTY] <> 0, Sales[AMOUNT] / Sales[QTY]))",
    ),
    (
        "Arm",
        "AVERAGEX(Sales, SWITCH(TRUE(), Sales[QTY] = 0, 0, Sales[PRICE] / Sales[QTY]))",
    ),
    ("Half", "SUMX(Sales, Sales[AMOUNT] / 2)"),
    ("HalfNeg", "AVERAGEX(Sales, Sales[AMOUNT] / -2)"),
    ("Share", "MINX(Sales, DIVIDE(Sales[AMOUNT], Sales[QTY] - 2))"),
    ("Disc", "SUMX(Sales, Sales[AMOUNT] * Sales[PRICE])"),
    ("HalfOff", "AVERAGEX(Sales, Sales[AMOUNT] * 0.5)"),
    ("Vat", "MAXX(Sales, 1.2 * Sales[AMOUNT])"),
    (
        "PerAmt",
        "SUMX(FILTER(Sales, Sales[AMOUNT] <> 0), Sales[QTY] / Sales[AMOUNT])",
    ),
    ("Sq", "SUMX(Sales, Sales[AMOUNT] * RELATED(Product[LIST]))"),
    (
        "OfList",
        "AVERAGEX(Sales, DIVIDE(Sales[AMOUNT], RELATED(Product[LIST])))",
    ),
];

/// Statements the sources get for [`DIVS`]: a Currency's ten-thousandths as an exact double, a
/// rounding half away from zero in exact steps, and the count of the rows to keep off the
/// source (a value divided by a blank or 0).
const WANT_DIVS: &[&str] = &[
    "FLOOR(ABS(",
    " THEN 1 ELSE 0 END) AS ",
    " * 0.0001)",
    " IS NOT NULL AND COALESCE(",
];
const UNITS_PG: &str = "CAST(CAST((\"AMOUNT\") * 10000 AS bigint) AS double precision)";
const UNITS_MY: &str = "(1e0 * CAST((`AMOUNT`) * 10000 AS SIGNED))";
const UNITS_SF: &str = "CAST(CAST((\"AMOUNT\") * 10000 AS BIGINT) AS DOUBLE)";
const UNITS_MS: &str = "CAST(CAST(CAST(([AMOUNT]) AS decimal(38,4)) * 10000 AS bigint) AS float)";
const UNITS_DBX: &str = "CAST(CAST((`AMOUNT`) * 10000 AS BIGINT) AS DOUBLE)";

/// Each of [`WANT_DIVS`] and `units` among the statements `queries`.
fn sent_divs(queries: &[String], units: &str) {
    for want in WANT_DIVS.iter().chain([&units]) {
        assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
    }
}

/// Measures whose rows mix a Currency with another kind: `IF` and `SWITCH` branches and `DIVIDE`
/// alternates of a Currency (a column, a Currency by a double rounded, a Currency quotient)
/// beside a double, a whole number or a constant, nested, under a `FILTER`, within a part of the value, negated and in
/// a minimum; a Currency and a double added. An `IF` or a `SWITCH` has one type, told by its branches: a Currency
/// with whole numbers, a double beside one. A `DIVIDE` with an alternate is of the type of its quotient (`AltCur`: a double).
const MIXES: &[(&str, &str)] = &[
    (
        "Either",
        "SUMX(Sales, IF(Sales[QTY] > 0, Sales[AMOUNT], Sales[PRICE]))",
    ),
    (
        "Ones",
        "AVERAGEX(Sales, IF(NOT(Sales[QTY] IN {4, 7}), Sales[AMOUNT], 1))",
    ),
    (
        "AltCur",
        "AVERAGEX(Sales, DIVIDE(Sales[PRICE], Sales[GRP] - 1, Sales[AMOUNT]))",
    ),
    ("QuotAlt", "AVERAGEX(Sales, DIVIDE(Sales[AMOUNT], Sales[QTY], 0))"),
    (
        "DiscMix",
        "SUMX(Sales, IF(Sales[GRP] = 2, Sales[AMOUNT] * Sales[PRICE], Sales[QTY]))",
    ),
    (
        "CurAvg",
        "AVERAGEX(Sales, IF(Sales[GRP] = 2, Sales[AMOUNT] * Sales[PRICE], IF(Sales[GRP] = 3, Sales[AMOUNT], Sales[PRICE])))",
    ),
    (
        "Tiered",
        "AVERAGEX(Sales, SWITCH(Sales[GRP], 1, Sales[AMOUNT], 2, Sales[PRICE], 3, Sales[AMOUNT] / 2))",
    ),
    (
        "FiltMix",
        "AVERAGEX(FILTER(Sales, Sales[QTY] <> 1), IF(Sales[PRICE] < 1, Sales[AMOUNT], Sales[QTY]))",
    ),
    (
        "MixCount",
        "COUNTX(Sales, IF(Sales[QTY] > 0, Sales[AMOUNT], Sales[PRICE]))",
    ),
    // (one type, a decimal number, in every group: G656)
    (
        "MixLeast",
        "MINX(Sales, IF(Sales[QTY] > 0, Sales[AMOUNT], Sales[PRICE]))",
    ),
    (
        "MixMin",
        "MINX(Sales, IF(Sales[QTY] > 0, Sales[AMOUNT], Sales[QTY]))",
    ),
    (
        "MixPart",
        "SUMX(Sales, IF(Sales[QTY] > 0, Sales[AMOUNT], Sales[PRICE]) + 1)",
    ),
    (
        "WholePart",
        "AVERAGEX(Sales, (IF(Sales[QTY] > 0, Sales[AMOUNT], 1) + 1) * Sales[QTY])",
    ),
    (
        "MixNeg",
        "SUMX(Sales, -IF(Sales[QTY] > 0, Sales[AMOUNT], Sales[PRICE]))",
    ),
    ("Added", "SUMX(Sales, Sales[AMOUNT] + Sales[PRICE])"),
    (
        "Less",
        "AVERAGEX(Sales, Sales[PRICE] - Sales[AMOUNT] + Sales[QTY])",
    ),
];

/// A grouped statement among `queries` with the Currency column's ten-thousandths as a double
/// (`units`) and a count of rows by condition (the Currency rows'; SQL Server's `COUNT_BIG`,
/// ClickHouse's `count`).
fn sent_mixes(queries: &[String], units: &str) {
    assert!(
        queries.iter().any(|q| q.contains(" GROUP BY ")
            && q.contains(units)
            && ["COUNT(CASE WHEN ", "COUNT_BIG(CASE WHEN ", "count(CASE WHEN "]
                .iter()
                .any(|c| q.contains(c))),
        "{units}\n{queries:#?}"
    );
}

/// Measures with a row the source would not compute as DAX does: a value divided by a blank (an
/// infinity in DAX) over the table, within a `FILTER` and within an `IF` branch, a Currency
/// whose ten-thousandths pass 2^53 (its double would not be exact), a Currency product whose
/// ten-thousandths pass 2^52. The grouped query counts those rows, and the visual reads the rows.
const GUARDED: &[(&str, &str)] = &[
    // a double divisor (its 0 may be -0), a quotient that is a part of the value, a Currency
    // dividend (DAX refuses to divide it by 0), a negated divisor (its 0 is -0), a NaN in a
    // maximum
    ("ByDouble", "SUMX(Sales, Sales[QTY] / Sales[PRICE])"),
    ("InPart", "SUMX(Sales, Sales[PRICE] / Sales[QTY] + 1)"),
    ("CurInf", "SUMX(Sales, Sales[AMOUNT] / Sales[QTY])"),
    ("NegZero", "SUMX(Sales, Sales[PRICE] / -Sales[QTY])"),
    ("MaxNan", "MAXX(Sales, (Sales[QTY] - 4) / (Sales[GRP] - 1))"),
    ("Vast", "SUMX(Sales, Sales[AMOUNT] * 1000000000000 / 3)"),
    (
        "Scaled",
        "SUMX(Sales, Sales[AMOUNT] * (Sales[PRICE] * 100000000000))",
    ),
];

/// Measures whose rows' values are a value divided by a blank or 0: DAX's +∞ (3.0 / blank in
/// group 1), -∞ (-4 / 0), NaN (0 / 0 in group 1; +∞ with -∞ in group 2), over the table, in a
/// `FILTER`, an `IF` branch, a `SWITCH` arm, negated, counted, a minimum and a maximum. The
/// grouped query counts those rows by sign, and every visual gets the rows' values from it.
const INFINITE: &[(&str, &str)] = &[
    ("Inf", "SUMX(Sales, Sales[PRICE] / Sales[QTY])"),
    (
        "InfIn",
        "SUMX(FILTER(Sales, Sales[GRP] = 1), Sales[PRICE] / Sales[QTY])",
    ),
    (
        "InfIf",
        "SUMX(Sales, IF(Sales[GRP] = 1, Sales[PRICE] / Sales[QTY], 0))",
    ),
    ("Opposed", "SUMX(Sales, Sales[QTY] / (Sales[GRP] - 2))"),
    ("Nan", "AVERAGEX(Sales, (Sales[QTY] - 4) / (Sales[GRP] - 1))"),
    ("Neg", "SUMX(Sales, -(Sales[QTY] / (Sales[GRP] - 3)))"),
    ("Counted", "COUNTX(Sales, Sales[PRICE] / Sales[QTY])"),
    ("Lowest", "MINX(Sales, Sales[QTY] / (Sales[GRP] - 1))"),
    (
        "Highest",
        "MAXX(Sales, SWITCH(TRUE(), Sales[GRP] = 2, -Sales[QTY] / (Sales[GRP] - 2), 1))",
    ),
];

/// Measures reading Category through Product (two many-to-one relationships): a double and a
/// whole number of it, in a product, a sum, a condition and a division, beside a column of
/// Product. Sales whose product or category is missing, or whose product is blank, read blanks.
const HOPS: &[(&str, &str)] = &[
    ("Rated", "SUMX(Sales, Sales[QTY] * RELATED(Category[RATE]))"),
    (
        "Factored",
        "AVERAGEX(Sales, Sales[QTY] + RELATED(Category[FACTOR]))",
    ),
    (
        "Cat1",
        "COUNTX(FILTER(Sales, RELATED(Category[FACTOR]) >= 3), Sales[ID])",
    ),
    (
        "Both",
        "SUMX(Sales, RELATED(Product[WEIGHT]) * RELATED(Category[RATE]))",
    ),
    (
        "PerRate",
        "MAXX(Sales, DIVIDE(Sales[PRICE], RELATED(Category[RATE])))",
    ),
];

/// The second step filtering both ways (Product → Category) is joined as one filtering one way,
/// with the same values (G10). Relationships the second join does not follow (many-to-many,
/// inactive), and a path made ambiguous by a direct relationship from Sales to Category
/// (inactive): the visual of [`HOPS`] by group reads the rows, and no grouped joined query is
/// sent.
fn hostile_hops(s: &mut Session, visual: &str, joined: &dyn Fn() -> usize) {
    both_joined(s, visual, "Product[CAT]", "Category[CAT]");
    for change in [
        json!({"cross_filter": "single", "to_cardinality": "many"}),
        json!({"to_cardinality": "one", "active": false}),
    ] {
        let mut p = json!({"from": "Product[CAT]", "to": "Category[CAT]"});
        for (k, v) in change.as_object().unwrap() {
            p[k] = v.clone();
        }
        run(s, "relationship.set", p);
        let before = joined();
        let d = data(s, visual);
        assert_ne!(path(&d), "aggregate", "{change}: {d}");
        assert_eq!(joined(), before, "{change}");
    }
    run(
        s,
        "relationship.set",
        json!({"from": "Product[CAT]", "to": "Category[CAT]", "active": true}),
    );
    assert_eq!(path(&data(s, visual)), "aggregate");
    run(
        s,
        "relationship.add",
        json!({"from": "Sales[GRP]", "to": "Category[CAT]", "active": false}),
    );
    let before = joined();
    let d = data(s, visual);
    assert_ne!(path(&d), "aggregate", "ambiguous: {d}");
    assert_eq!(joined(), before, "ambiguous");
}

/// The second join of [`HOPS`] in a source's quoting (`open`, `close`): its left key is the first
/// join's column of Product[CAT], a `RELATED` value by group and a group key by category.
fn second_joins(queries: &[String], open: char, close: char) {
    let q = |n: &str| format!("{open}{n}{close}");
    for left in ["bicraft_dq_d0_v0", "bicraft_dq_d0_0"] {
        let want = format!(
            " AS {} ON {} = {}",
            q("bicraft_join1"),
            q(left),
            q("bicraft_join1_key0")
        );
        assert!(queries.iter().any(|x| x.contains(&want)), "{want}\n{queries:#?}");
    }
}

/// Measures reading Segment through Product and Category (three many-to-one relationships): a
/// double and a whole number of it, in a product, a sum, a condition and a division, beside a
/// column of Category. Sales whose product or category is missing, or whose product is blank,
/// read blanks.
const HOPS3: &[(&str, &str)] = &[
    ("Bonus", "SUMX(Sales, Sales[QTY] * RELATED(Segment[BONUS]))"),
    ("Tiered", "AVERAGEX(Sales, Sales[QTY] + RELATED(Segment[TIER]))"),
    (
        "Tier2",
        "COUNTX(FILTER(Sales, RELATED(Segment[TIER]) >= 2), Sales[ID])",
    ),
    (
        "Mixed",
        "SUMX(Sales, RELATED(Category[RATE]) * RELATED(Segment[BONUS]))",
    ),
    (
        "PerBonus",
        "MAXX(Sales, DIVIDE(Sales[PRICE], RELATED(Segment[BONUS])))",
    ),
];

/// The third step filtering both ways (Category → Segment) is joined as one filtering one way,
/// with the same values (G10). A third step the join does not follow (many-to-many, inactive), and
/// a path made ambiguous by a relationship from Sales to Category (inactive, a path of two steps
/// beside the chain of three): the visual of [`HOPS3`]'s first measure by group reads the rows,
/// and no grouped joined query is sent.
fn hostile_hops3(s: &mut Session, visual: &str, joined: &dyn Fn() -> usize) {
    both_joined(s, visual, "Category[SEG]", "Segment[SEG]");
    for change in [
        json!({"cross_filter": "single", "to_cardinality": "many"}),
        json!({"to_cardinality": "one", "active": false}),
    ] {
        let mut p = json!({"from": "Category[SEG]", "to": "Segment[SEG]"});
        for (k, v) in change.as_object().unwrap() {
            p[k] = v.clone();
        }
        run(s, "relationship.set", p);
        let before = joined();
        let d = data(s, visual);
        assert_ne!(path(&d), "aggregate", "{change}: {d}");
        assert_eq!(joined(), before, "{change}");
    }
    run(
        s,
        "relationship.set",
        json!({"from": "Category[SEG]", "to": "Segment[SEG]", "active": true}),
    );
    assert_eq!(path(&data(s, visual)), "aggregate");
    run(
        s,
        "relationship.add",
        json!({"from": "Sales[ID]", "to": "Category[CAT]", "active": false}),
    );
    let before = joined();
    let d = data(s, visual);
    assert_ne!(path(&d), "aggregate", "ambiguous: {d}");
    assert_eq!(joined(), before, "ambiguous");
}

/// The third join of [`HOPS3`] in a source's quoting (`open`, `close`): its left key is the second
/// join's column of Category[SEG], and the second join's left key the first join's column of
/// Product[CAT] (a `RELATED` value by group, a group key by category).
fn third_joins(queries: &[String], open: char, close: char) {
    let q = |n: &str| format!("{open}{n}{close}");
    for (join, left) in [
        ("bicraft_join1", "bicraft_dq_d0_v0"),
        ("bicraft_join1", "bicraft_dq_d0_0"),
        ("bicraft_join2", "bicraft_dq_d1_v0"),
    ] {
        let want = format!(" AS {} ON {} = {}", q(join), q(left), q(&format!("{join}_key0")));
        assert!(queries.iter().any(|x| x.contains(&want)), "{want}\n{queries:#?}");
    }
}

/// The counts by sign of `Inf`'s rows divided by a blank or 0 (`price` the source's PRICE, `zero`
/// its 0): positive (a source that takes NaN for one is told not to), negative and 0 dividends.
fn sent_signs(queries: &[String], price: &str, zero: &str) {
    for op in [">", "<", "="] {
        let want = format!("COALESCE({price}, {zero}) {op} {zero}) THEN ");
        let nan = format!("COALESCE({price}, {zero}) {op} {zero} AND (COALESCE({price}, {zero})) <> 'NaN')");
        let sent = |x: &String| x.contains(&want) || op == ">" && x.contains(&nan);
        assert!(queries.iter().any(sent), "{want}\n{queries:#?}");
    }
}

/// Every visual of a session over one of [`INFINITE`] takes the grouped path with the rows'
/// values: alone in its visuals, a measure blank in a group drops the group's row and an infinite
/// one keeps it, so the counts keep DAX's infinities apart from blanks.
fn alone(s: &mut Session, connector: &str, visuals: &[String]) {
    for d in compare_paths(s, connector, visuals) {
        assert_eq!(path(&d), "aggregate", "{d}");
    }
}

/// Measures whose row expressions the sources would not compute as DAX does: a Currency rounding within
/// another, a quotient and its alternate of two types within a part of the value, a number whose type is not that of
/// its value beside a Currency, a double in a condition.
const KEPT: &[(&str, &str)] = &[
    ("Nested", "SUMX(Sales, Sales[AMOUNT] / 2 * Sales[PRICE])"),
    (
        "AltPart",
        "SUMX(Sales, DIVIDE(Sales[AMOUNT], Sales[GRP] - 1, Sales[PRICE]))",
    ),
    ("Typed", "SUMX(Sales, IF(Sales[QTY] > 0, Sales[AMOUNT], 1.0))"),
    (
        "Halves",
        "SUMX(FILTER(Sales, Sales[QTY] > 1 || Sales[PRICE] > 0.5), Sales[ID])",
    ),
];

/// [`MEASURES`] and [`WIDE`].
fn all_measures() -> Vec<(&'static str, &'static str)> {
    MEASURES.iter().chain(WIDE).copied().collect()
}

/// A session over Sales, Product, Category and Segment of the fake server (`query(table,
/// database)` gives a table's M), related many-to-one on Sales[PK] → Product[PK] → Category[CAT]
/// → Segment[SEG], with `measures`, and its visuals:
/// the measures by group, as totals, and by the product's category.
fn session(
    dir: &TempDir,
    connector: &str,
    query: &dyn Fn(&str, &str) -> String,
    product_db: &str,
    measures: &[(&str, &str)],
    setup: impl FnOnce(&mut Session),
) -> (Session, Vec<String>) {
    let mut s = joining();
    run(&mut s, "model.new", json!({"name": "Fold"}));
    setup(&mut s);
    for (name, remote, db, cols) in [
        ("Sales", "sales", "shop", &SALE_COLS[..]),
        ("Product", "product", product_db, &PRODUCT_COLS[..]),
        ("Category", "category", product_db, &CATEGORY_COLS[..]),
        ("Segment", "segment", product_db, &SEGMENT_COLS[..]),
    ] {
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": query(remote, db)}}),
        );
        for (c, ty) in cols {
            let ty = match ty {
                Ty::I | Ty::N => "int64",
                Ty::F => "double",
                Ty::D => "decimal",
                Ty::T | Ty::Day | Ty::B => "string",
            };
            run(
                &mut s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty, "source_column": c}),
            );
        }
        run(
            &mut s,
            "table.set_storage_mode",
            json!({"table": name, "mode": "directQuery"}),
        );
    }
    for (name, expr) in measures {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": expr}),
        );
    }
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[PK]", "to": "Product[PK]"}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Product[CAT]", "to": "Category[CAT]"}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Category[SEG]", "to": "Segment[SEG]"}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let measures: Vec<Value> = measures
        .iter()
        .map(|(n, _)| json!({"role": "Values", "field": format!("[{n}]")}))
        .collect();
    let by = |field: &str| {
        let mut v = vec![json!({"role": "Values", "field": field})];
        v.extend(measures.iter().cloned());
        Value::Array(v)
    };
    let mut visuals = Vec::new();
    for fields in [
        by("Sales[GRP]"),
        Value::Array(measures.clone()),
        by("Product[CAT]"),
    ] {
        visuals.push(
            run(
                &mut s,
                "visual.add",
                json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                       "height": 300, "fields": fields}),
            )["visual"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Fold"}));
    run(
        &mut s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    (s, visuals)
}

/// Every visual takes the grouped path with the rows' values.
fn check(s: &mut Session, connector: &str, visuals: &[String]) {
    let grouped = compare_paths(s, connector, visuals);
    for d in &grouped {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(d), "aggregate", "{d}");
    }
    // groups 1, 2, 3 and the blank group; categories 1, 2 and the blank one
    assert_eq!(grouped[0]["rows"].as_array().unwrap().len(), 4, "{}", grouped[0]);
    assert_eq!(grouped[2]["rows"].as_array().unwrap().len(), 3, "{}", grouped[2]);
}

/// Sales read from two partitions of its source query, its rows up to ID 5 and from ID 4 (IDs 4
/// and 5 in both, which `Table.Combine` and `UNION ALL` both keep), then every visual: each
/// takes the grouped path with the rows' values, every statement that reads Sales (named
/// `sales` as the dialect quotes it) reads both partitions in one `UNION ALL` with each
/// partition's condition in its own branch, and the notes say so.
fn partitioned(
    s: &mut Session,
    connector: &str,
    visuals: &[String],
    statements: &dyn Fn() -> Vec<String>,
    sales: &str,
) {
    let expr = s
        .model
        .as_ref()
        .and_then(|m| m.tables.iter().find(|t| t.name == "Sales"))
        .and_then(|t| t.partitions.first())
        .and_then(|p| p.expression.clone())
        .unwrap();
    run(
        s,
        "partition.set",
        json!({"table": "Sales", "expression": format!("Table.SelectRows(\n{expr}\n, each [ID] <= 5)")}),
    );
    run(
        s,
        "partition.add",
        json!({"table": "Sales", "name": "Sales-new", "mode": "directQuery",
               "expression": format!("Table.SelectRows(\n{expr}\n, each [ID] >= 4)")}),
    );
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let before = statements().len();
    let grouped = compare_paths(s, connector, visuals);
    for d in &grouped {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(d), "aggregate", "{d}");
        let sales_entry = d["direct_query"]["tables"]
            .as_array()
            .and_then(|t| t.iter().find(|e| e["table"] == "Sales"))
            .unwrap();
        assert_eq!(sales_entry["partitions"], 2, "{d}");
        assert_eq!(
            sales_entry["partitions_combined"], "at the source (UNION ALL)",
            "{d}"
        );
    }
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    // every read of Sales's rows (not the connector's description of its columns)
    let describes = |q: &str| {
        (q.starts_with("SELECT * FROM ") && q.ends_with(" LIMIT 0"))
            || q.starts_with("SELECT TOP (0) * FROM ")
    };
    let reads: Vec<&String> = sent
        .iter()
        .filter(|q| q.contains(sales) && !describes(q))
        .collect();
    assert!(!reads.is_empty(), "{sent:#?}");
    for q in reads {
        assert_eq!(q.matches(" UNION ALL ").count(), 1, "{q}");
        assert_eq!(q.matches(sales).count(), 2, "{q}");
    }
    // the rows of IDs 4 and 5 counted twice: groups 1, 2, 3 and the blank group
    assert_eq!(grouped[0]["rows"].as_array().unwrap().len(), 4, "{}", grouped[0]);
}

/// Visuals grouped by a column of a dimension of a dimension (a snowflake: Category through
/// Product, Segment through Product and Category) with [`MEASURES`]. Over every sale, some reach
/// no category (product 20, 30, none), which go to the group of the blank value (Category 3's
/// blank FACTOR, Segment 8's blank TIER, rows no group names): each visual takes the grouped path
/// with the rows' values, Sales from one statement joining each table of the chain after the one
/// before it, the tables of the chain read whole. Over Sales's partition of the sales of product
/// 10, whose chain is complete, each takes the grouped path with the rows' values and reads no
/// dimension whole; with the Product → Category relationship filtering both ways too (G10).
fn snowflaked(s: &mut Session, connector: &str, statements: &dyn Fn() -> Vec<String>) {
    let mut visuals = Vec::new();
    for field in ["Category[FACTOR]", "Segment[TIER]"] {
        let mut fields = vec![json!({"role": "Values", "field": field})];
        fields.extend(
            MEASURES
                .iter()
                .map(|(n, _)| json!({"role": "Values", "field": format!("[{n}]")})),
        );
        visuals.push(
            run(
                s,
                "visual.add",
                json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300,
                       "height": 300, "fields": fields}),
            )["visual"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let before = statements().len();
    for d in compare_paths(s, connector, &visuals) {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(sales_path(&d), "aggregate", "{d}");
        assert!(
            d["rows"].as_array().unwrap().iter().any(|r| r[0].is_null()),
            "the blank group: {d}"
        );
        for t in d["direct_query"]["tables"].as_array().unwrap() {
            if t["table"] != "Sales" {
                assert_eq!(t["path"], "rows", "{d}");
            }
        }
    }
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    for joins in [2, 3] {
        assert!(
            sent.iter()
                .any(|q| q.matches(" LEFT JOIN ").count() == joins && q.contains(" GROUP BY ")),
            "{joins} joins\n{sent:#?}"
        );
    }
    let expr = s
        .model
        .as_ref()
        .and_then(|m| m.tables.iter().find(|t| t.name == "Sales"))
        .and_then(|t| t.partitions.first())
        .and_then(|p| p.expression.clone())
        .unwrap();
    run(
        s,
        "partition.set",
        json!({"table": "Sales", "expression": format!("Table.SelectRows(\n{expr}\n, each [PK] = 10)")}),
    );
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let before = statements().len();
    let grouped = compare_paths(s, connector, &visuals);
    for d in &grouped {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(d), "aggregate", "{d}");
        // the category (or segment) of product 10, every table from the grouped statement
        assert_eq!(d["rows"].as_array().unwrap().len(), 1, "{d}");
        for t in d["direct_query"]["tables"].as_array().unwrap() {
            assert_eq!(t["path"], "aggregate", "{d}");
        }
    }
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    for joins in [2, 3] {
        assert!(
            sent.iter()
                .any(|q| q.matches(" LEFT JOIN ").count() == joins && q.contains(" GROUP BY ")),
            "{joins} joins\n{sent:#?}"
        );
    }
    run(
        s,
        "relationship.set",
        json!({"from": "Product[CAT]", "to": "Category[CAT]", "cross_filter": "both"}),
    );
    for d in compare_paths(s, connector, &visuals) {
        assert_eq!(path(&d), "aggregate", "{d}");
    }
}

/// A table related to Sales three times (Code, over the source's category table: CAT 1 and 3), on
/// GRP (active), on QTY and on ID (inactive), and measures that activate the second
/// (`USERELATIONSHIP`, its columns in either order) or the third: the visual of the first ones by
/// Code[CAT] takes the grouped path with the rows' values, from one statement joining Code on QTY.
/// Visuals mixing them with a measure of the active relationship, or with one activating ID, take
/// it too, one statement per relationship (joining Code on GRP, QTY and ID), also under a filter
/// on Sales[PK] that leaves CAT 1 with no sale by QTY (blank there, as with the rows); a
/// visual mixing them with a distinct count reads the rows. `quote` quotes a name as the dialect
/// does.
fn activated(
    s: &mut Session,
    connector: &str,
    statements: &dyn Fn() -> Vec<String>,
    quote: &dyn Fn(&str) -> String,
) {
    let expr = s
        .model
        .as_ref()
        .and_then(|m| m.tables.iter().find(|t| t.name == "Category"))
        .and_then(|t| t.partitions.first())
        .and_then(|p| p.expression.clone())
        .unwrap();
    run(
        s,
        "table.add",
        json!({"name": "Code", "partition": {"source_type": "m", "expression": expr}}),
    );
    for c in ["CAT", "FACTOR"] {
        run(
            s,
            "column.add",
            json!({"table": "Code", "name": c, "data_type": "int64", "source_column": c}),
        );
    }
    run(
        s,
        "table.set_storage_mode",
        json!({"table": "Code", "mode": "directQuery"}),
    );
    run(
        s,
        "relationship.add",
        json!({"from": "Sales[GRP]", "to": "Code[CAT]"}),
    );
    for from in ["Sales[QTY]", "Sales[ID]"] {
        run(
            s,
            "relationship.add",
            json!({"from": from, "to": "Code[CAT]", "active": false}),
        );
    }
    for (name, e) in [
        (
            "ByQty",
            "CALCULATE(SUM(Sales[AMOUNT]), USERELATIONSHIP(Sales[QTY], Code[CAT]))",
        ),
        (
            "RowsByQty",
            "CALCULATE(COUNTROWS(Sales), USERELATIONSHIP(Code[CAT], Sales[QTY]))",
        ),
        (
            "PlusByQty",
            "CALCULATE(SUMX(Sales, Sales[GRP] + Sales[PRICE]), USERELATIONSHIP(Sales[QTY], Code[CAT]))",
        ),
        ("Total amount", "SUM(Sales[AMOUNT])"),
        (
            "ById",
            "CALCULATE(SUM(Sales[PRICE]), USERELATIONSHIP(Sales[ID], Code[CAT]))",
        ),
        ("Prices", "DISTINCTCOUNT(Sales[PRICE])"),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    let visual = |s: &mut Session, measures: &[&str]| {
        let mut fields = vec![json!({"role": "Values", "field": "Code[CAT]"})];
        fields.extend(
            measures
                .iter()
                .map(|n| json!({"role": "Values", "field": format!("[{n}]")})),
        );
        run(
            s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300,
                   "height": 300, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let by_qty = visual(s, &["ByQty", "RowsByQty", "PlusByQty"]);
    let mixed = visual(s, &["ByQty", "Total amount"]);
    let three = visual(s, &["RowsByQty", "Total amount", "ById", "PlusByQty"]);
    let filtered = visual(s, &["ByQty", "Total amount"]);
    run(
        s,
        "visual.filter",
        json!({"page": "Main", "visual": filtered, "field": "Sales[PK]", "op": "=", "value": 10}),
    );
    let distinct = visual(s, &["ByQty", "Prices"]);
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let before = statements().len();
    let grouped = compare_paths(s, connector, &[by_qty, mixed, three, filtered]);
    for d in &grouped {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(d), "aggregate", "{d}");
    }
    // CAT 1 (QTY 1), CAT 3 (QTY 3) and the blank row (every other QTY)
    assert_eq!(grouped[0]["rows"].as_array().unwrap().len(), 3, "{}", grouped[0]);
    // CAT 1 and 3 by GRP and by QTY, and the blank row
    assert_eq!(grouped[1]["rows"].as_array().unwrap().len(), 3, "{}", grouped[1]);
    // the sales of product 10 (IDs 1, 3, 7: GRP 1, 2, 3; QTY 4, 7, 5; ID 7 without an amount):
    // CAT 1 by GRP alone, blank for ByQty, and the blank row of both
    let rows = grouped[3]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{}", grouped[3]);
    assert!(
        rows.iter()
            .any(|r| r[0] == 1 && r[1].is_null() && !r[2].is_null()),
        "ByQty blank for CAT 1: {}",
        grouped[3]
    );
    let d = data(s, &distinct);
    assert_eq!(path(&d), "rows", "{d}");
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    for column in ["QTY", "GRP", "ID"] {
        let on = format!(" ON {} = ", quote(column));
        assert!(
            sent.iter()
                .any(|q| q.contains(" LEFT JOIN ") && q.contains(&on) && q.contains(" GROUP BY ")),
            "{on}\n{sent:#?}"
        );
    }
    // the mixed visual's note lists both statements
    let d = &grouped[1];
    let sales = d["direct_query"]["tables"]
        .as_array()
        .and_then(|t| t.iter().find(|e| e["table"] == "Sales"))
        .unwrap();
    assert_eq!(sales["queries"].as_array().unwrap().len(), 2, "{d}");
}

/// Two tables related to Sales on text keys: Sales[REGION] → Zone[REGION] (Zone over the
/// source's category table: `é` and `e`, spelt one way in Sales too, whose `É` the model keeps
/// apart from `é`) and Sales[REGION] → Area[REGION] (Area over the source's product of PK 10:
/// `east`, which the model also finds in Sales as `East`, `east` and `East `). A visual by
/// Zone[REGION] of measures of Sales (one through `RELATED` of Product) takes the grouped path
/// with the rows' values, from one statement joining Zone on REGION, whose condition starts
/// with `left` and ends with `right` as the dialect writes it (an explicit binary collation on
/// both sides when the column has a case-insensitive one); the same visual by Area[REGION],
/// where the source's binary match would miss two of the three spellings the model relates to
/// `east`, is joined upper-cased beside Sales's values outside ASCII (G10: the source's own
/// upper-casing, read back, meets `east` with exactly those three, and `é` and `É` with no key,
/// whether it upper-cases `é` or not), with the rows' values.
fn text_keyed(
    s: &mut Session,
    connector: &str,
    statements: &dyn Fn() -> Vec<String>,
    (left, right): (&str, &str),
) {
    let expr_of = |s: &Session, table: &str| {
        s.model
            .as_ref()
            .and_then(|m| m.tables.iter().find(|t| t.name == table))
            .and_then(|t| t.partitions.first())
            .and_then(|p| p.expression.clone())
            .unwrap()
    };
    let zone = expr_of(s, "Category");
    let area = format!("Table.SelectRows(\n{}\n, each [PK] = 10)", expr_of(s, "Product"));
    for (name, expr, other) in [("Zone", zone, "RATE"), ("Area", area, "WEIGHT")] {
        run(
            s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": expr}}),
        );
        for (c, ty) in [("REGION", "string"), (other, "double")] {
            run(
                s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty, "source_column": c}),
            );
        }
        run(
            s,
            "table.set_storage_mode",
            json!({"table": name, "mode": "directQuery"}),
        );
        run(
            s,
            "relationship.add",
            json!({"from": "Sales[REGION]", "to": format!("{name}[REGION]")}),
        );
    }
    for (name, e) in [
        ("KeyAmount", "SUM(Sales[AMOUNT])"),
        ("KeyRows", "COUNTROWS(Sales)"),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    let visual = |s: &mut Session, by: &str| {
        let fields: Vec<Value> = [by, "[KeyAmount]", "[KeyRows]", "[Plus]", "[Listed]"]
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        run(
            s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300,
                   "height": 300, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let by_zone = visual(s, "Zone[REGION]");
    let by_area = visual(s, "Area[REGION]");
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let before = statements().len();
    let got = compare_paths(s, connector, &[by_zone, by_area]);
    assert_eq!(got[0]["status"], "ok", "{}", got[0]);
    assert_eq!(path(&got[0]), "aggregate", "{}", got[0]);
    // `é` (sale 4), `e` (sale 6) and the blank row (every other sale)
    assert_eq!(got[0]["rows"].as_array().unwrap().len(), 3, "{}", got[0]);
    assert_eq!(path(&got[1]), "aggregate", "{}", got[1]);
    // `east` and the blank row
    assert_eq!(got[1]["rows"].as_array().unwrap().len(), 2, "{}", got[1]);
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    let conditions = join_conditions;
    assert!(
        sent.iter().any(|q| q.contains(" GROUP BY ")
            && conditions(q)
                .iter()
                .any(|c| c.starts_with(left) && c.ends_with(right))),
        "{left} … {right}\n{sent:#?}"
    );
}

/// Each join condition of statement `q`: what follows ` ON ` up to the next clause.
fn join_conditions(q: &str) -> Vec<String> {
    q.split(" ON ")
        .skip(1)
        .map(|c| {
            [" LEFT JOIN ", " WHERE ", " GROUP BY "]
                .iter()
                .fold(c, |c, end| c.split(end).next().unwrap_or(c))
                .to_string()
        })
        .collect()
}

/// A text key spelt several ways (G10): Spelt holds the sales of ASCII regions (`East`, `east`,
/// `West`, a blank, `e`, `East `, `west`: every sale but 4 and 8) and Dir the regions of sales 2
/// and 3 (`east`, `West`), related on REGION. The model relates `East`, `east` and `East ` to
/// `east` and `west` to `West`, so the visual by Dir[REGION] is answered by a `GROUP BY` joined on
/// both keys upper-cased without trailing spaces (an `ON` starting with `on`), with the rows'
/// values: `east`, `West` and the blank row (`e` and the blank sale).
fn text_spelt(s: &mut Session, connector: &str, statements: &dyn Fn() -> Vec<String>, on: &str) {
    let v = spelt_visual(s);
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let before = statements().len();
    let got = compare_paths(s, connector, &[v]);
    assert_eq!(got[0]["status"], "ok", "{}", got[0]);
    assert_eq!(path(&got[0]), "aggregate", "{}", got[0]);
    assert_eq!(got[0]["rows"].as_array().unwrap().len(), 3, "{}", got[0]);
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    assert!(
        sent.iter()
            .any(|q| q.contains(" GROUP BY ") && join_conditions(q).iter().any(|c| c.starts_with(on))),
        "{on}\n{sent:#?}"
    );
}

/// [`text_spelt`]'s tables, relationship and measures, and its visual: its name.
fn spelt_visual(s: &mut Session) -> String {
    let sales = s
        .model
        .as_ref()
        .and_then(|m| m.tables.iter().find(|t| t.name == "Sales"))
        .and_then(|t| t.partitions.first())
        .and_then(|p| p.expression.clone())
        .unwrap();
    for (name, rows, cols) in [
        (
            "Spelt",
            "[ID] <> 4 and [ID] <> 8",
            [("REGION", "string"), ("AMOUNT", "decimal"), ("QTY", "int64")].as_slice(),
        ),
        (
            "Dir",
            "[ID] = 2 or [ID] = 3",
            [("REGION", "string"), ("PRICE", "double")].as_slice(),
        ),
    ] {
        let expr = format!("Table.SelectRows(\n{sales}\n, each {rows})");
        run(
            s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": expr}}),
        );
        for (c, ty) in cols {
            run(
                s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty, "source_column": c}),
            );
        }
        run(
            s,
            "table.set_storage_mode",
            json!({"table": name, "mode": "directQuery"}),
        );
    }
    run(
        s,
        "relationship.add",
        json!({"from": "Spelt[REGION]", "to": "Dir[REGION]"}),
    );
    for (name, e) in [
        ("SpeltAmount", "SUM(Spelt[AMOUNT])"),
        ("SpeltRows", "COUNTROWS(Spelt)"),
        ("SpeltQty", "SUM(Spelt[QTY])"),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Spelt", "name": name, "expression": e}),
        );
    }
    let fields: Vec<Value> = [
        "Dir[REGION]",
        "Dir[PRICE]",
        "[SpeltAmount]",
        "[SpeltRows]",
        "[SpeltQty]",
    ]
    .iter()
    .map(|f| json!({"role": "Values", "field": f}))
    .collect();
    run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300,
               "height": 300, "fields": fields}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Text keys spelt several ways beside values outside ASCII (G10), where the source's own
/// upper-casing is read back before the join is sent. Uni (the sales 1, 2, 3, 7 and 8: `East`,
/// `east`, `West`, `East `, `É`) related on REGION to UniDir (the sales 2 and 8: `east`, `É`): every
/// source upper-cases `É` to itself, so the visual by UniDir[REGION] is answered by a `GROUP BY`
/// joined upper-cased with the rows' values (`east`, `É` and the blank row of `West`). Acc (the
/// sales 1, 2, 4 and 6: `East`, `east`, `é`, `e`) related to AccDir (the sales 2 and 8: `east`,
/// `É`): the model keeps `é` apart from `É`, as PostgreSQL's `UPPER` under `COLLATE "C"` does
/// (ASCII letters only, `unicode` false), so there the visual by AccDir[REGION] is joined too
/// (`east` and the blank row of `é` and `e`); a source upper-casing `é` to `É` would meet AccDir's
/// `É` with it, so there AccDir is read whole and Acc grouped by REGION as stored, with the rows'
/// values (G10). PZone (the sales 1 and 8:
/// `East`, `É`) related on REGION from Product (`east`, `East `, `É`): the visual by PZone[REGION]
/// joins it upper-cased after Product, with the rows' values (`East`, `É` and the blank row of the
/// sales whose product is missing, carried down from Product's blank row as the engine does, G204).
fn text_beyond_ascii(s: &mut Session, connector: &str, statements: &dyn Fn() -> Vec<String>, unicode: bool) {
    for (name, rows, cols) in [
        (
            "Uni",
            "[ID] = 1 or [ID] = 2 or [ID] = 3 or [ID] = 7 or [ID] = 8",
            &[("REGION", "string"), ("AMOUNT", "decimal"), ("QTY", "int64")][..],
        ),
        (
            "UniDir",
            "[ID] = 2 or [ID] = 8",
            &[("REGION", "string"), ("PRICE", "double")],
        ),
        (
            "Acc",
            "[ID] = 1 or [ID] = 2 or [ID] = 4 or [ID] = 6",
            &[("REGION", "string"), ("AMOUNT", "decimal"), ("QTY", "int64")],
        ),
        (
            "AccDir",
            "[ID] = 2 or [ID] = 8",
            &[("REGION", "string"), ("PRICE", "double")],
        ),
        (
            "PZone",
            "[ID] = 1 or [ID] = 8",
            &[("REGION", "string"), ("PRICE", "double")],
        ),
    ] {
        derived(s, name, rows, cols);
    }
    for (from, to) in [
        ("Uni[REGION]", "UniDir[REGION]"),
        ("Acc[REGION]", "AccDir[REGION]"),
        ("Product[REGION]", "PZone[REGION]"),
    ] {
        run(s, "relationship.add", json!({"from": from, "to": to}));
    }
    for (table, name, e) in [
        ("Uni", "UniAmount", "SUM(Uni[AMOUNT])"),
        ("Uni", "UniRows", "COUNTROWS(Uni)"),
        ("Acc", "AccAmount", "SUM(Acc[AMOUNT])"),
        ("Acc", "AccRows", "COUNTROWS(Acc)"),
        ("Sales", "ZoneAmount", "SUM(Sales[AMOUNT])"),
        ("Sales", "ZoneRows", "COUNTROWS(Sales)"),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": table, "name": name, "expression": e}),
        );
    }
    let mut visuals = Vec::new();
    for fields in [
        ["UniDir[REGION]", "UniDir[PRICE]", "[UniAmount]", "[UniRows]"],
        ["AccDir[REGION]", "AccDir[PRICE]", "[AccAmount]", "[AccRows]"],
        ["PZone[REGION]", "PZone[PRICE]", "[ZoneAmount]", "[ZoneRows]"],
    ] {
        let fields: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        visuals.push(
            run(
                s,
                "visual.add",
                json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300,
                       "height": 300, "fields": fields}),
            )["visual"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let before = statements().len();
    let got = compare_paths(s, connector, &visuals);
    for (d, n) in got.iter().zip([3, 2, 3]) {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(d["rows"].as_array().unwrap().len(), n, "{d}");
    }
    assert_eq!(path(&got[0]), "aggregate", "{}", got[0]);
    assert_eq!(sales_path(&got[2]), "aggregate", "{}", got[2]);
    assert_eq!(path_of(&got[1], "Acc"), "aggregate", "{}", got[1]);
    // AccDir read whole where no join gives the model's matches
    let acc_dir = if unicode { "rows" } else { "aggregate" };
    assert_eq!(path_of(&got[1], "AccDir"), acc_dir, "{}", got[1]);
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    // both statements joining PZone upper-cased: the pairs read back, then the visual's groups
    let upper_joins = sent
        .iter()
        .filter(|q| {
            q.contains(" GROUP BY ")
                && q.matches(" LEFT JOIN ").count() == 1
                && join_conditions(q).iter().any(|c| c.contains("UPPER("))
        })
        .count();
    assert!(upper_joins >= 2, "{sent:#?}");
}

/// A DirectQuery table `name` of the sales rows `rows` (an M condition), with columns `cols`
/// (name, type) of Sales's source.
fn derived(s: &mut Session, name: &str, rows: &str, cols: &[(&str, &str)]) {
    let sales = s
        .model
        .as_ref()
        .and_then(|m| m.tables.iter().find(|t| t.name == "Sales"))
        .and_then(|t| t.partitions.first())
        .and_then(|p| p.expression.clone())
        .unwrap();
    let expr = format!("Table.SelectRows(\n{sales}\n, each {rows})");
    run(
        s,
        "table.add",
        json!({"name": name, "partition": {"source_type": "m", "expression": expr}}),
    );
    for (c, ty) in cols {
        run(
            s,
            "column.add",
            json!({"table": name, "name": c, "data_type": ty, "source_column": c}),
        );
    }
    run(
        s,
        "table.set_storage_mode",
        json!({"table": name, "mode": "directQuery"}),
    );
}

/// A relationship filtering both ways (Sales → Product): the visual by Product[CAT] filtered on
/// the fact's own column (Sales[GRP] in 1, 2) is answered by a joined `GROUP BY` with the rows'
/// values (categories 1, 2 and the blank row); filtered on Product[CAT] itself (category 2), and on
/// Category[FACTOR] (category 1, reached through Product), it is too (G10). Filtered on another
/// dimension, Grp (the sales 1, 3 and 6: GRP 1, 2, 3 with QTY 4, 7 and a blank, related one way on
/// Sales[GRP]), whose filter reaches Product through the fact (Grp[QTY] = 7: the sales 3, 5 and 9
/// of products 10, none and 40), it is joined too, with the rows' values (categories 1, 2 and the
/// blank row); and by Product[CAT] and Grp[GRP] with a measure activating the inactive
/// relationship Sales[ID] → Grp[ID] beside one of the active ones (two statements, G10).
fn both_ways(s: &mut Session, connector: &str, statements: &dyn Fn() -> Vec<String>) {
    derived(
        s,
        "Grp",
        "[ID] = 1 or [ID] = 3 or [ID] = 6",
        &[("GRP", "int64"), ("QTY", "int64"), ("ID", "int64")],
    );
    run(
        s,
        "relationship.add",
        json!({"from": "Sales[GRP]", "to": "Grp[GRP]"}),
    );
    run(
        s,
        "relationship.add",
        json!({"from": "Sales[ID]", "to": "Grp[ID]", "active": false}),
    );
    for (name, e) in [
        ("BothAmount", "SUM(Sales[AMOUNT])"),
        ("BothRows", "COUNTROWS(Sales)"),
        (
            "BothById",
            "CALCULATE(SUM(Sales[PRICE]), USERELATIONSHIP(Sales[ID], Grp[ID]))",
        ),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    run(
        s,
        "relationship.set",
        json!({"from": "Sales[PK]", "to": "Product[PK]", "cross_filter": "both"}),
    );
    let mut visuals = Vec::new();
    for filter in [
        json!({"field": "Sales[GRP]", "in": [1, 2]}),
        json!({"field": "Product[CAT]", "in": [2]}),
        json!({"field": "Grp[QTY]", "in": [7]}),
        json!({"field": "Category[FACTOR]", "in": [3]}),
    ] {
        let fields = json!([{"role": "Values", "field": "Product[CAT]"},
                            {"role": "Values", "field": "[BothAmount]"},
                            {"role": "Values", "field": "[BothRows]"}]);
        let v = run(
            s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300,
                   "height": 300, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        let mut f = filter;
        f["page"] = json!("Main");
        f["visual"] = json!(v);
        run(s, "visual.filter", f);
        visuals.push(v);
    }
    let fields = json!([{"role": "Values", "field": "Product[CAT]"},
                        {"role": "Values", "field": "Grp[GRP]"},
                        {"role": "Values", "field": "[BothAmount]"},
                        {"role": "Values", "field": "[BothById]"}]);
    visuals.push(
        run(
            s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300,
                   "height": 300, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string(),
    );
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let before = statements().len();
    let got = compare_paths(s, connector, &visuals);
    for d in &got {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(sales_path(d), "aggregate", "{d}");
    }
    // categories 1, 2 and the blank row; category 2; categories 1, 2 and the blank row; category 1
    for (d, n) in got.iter().zip([3, 1, 3, 1]) {
        assert_eq!(d["rows"].as_array().unwrap().len(), n, "{d}");
    }
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    assert!(sent.iter().any(|q| is_joined_group(q)), "{sent:#?}");
}

/// A many-to-many relationship (a limited one) from Sales[PK] to Tag[PK], Tag holding the sales
/// 1, 3 and 6 (product 10 in groups 1 and 2, product 20 in group 3): the visual by Tag[GRP], also
/// filtered on Tag[GRP] in 2, 3, is answered from the sales grouped by their product with Tag
/// read whole, no statement joining, with the rows' values, a distinct count and an average
/// included: groups 1 and 2 count the sales of product 10 each (the same values), group 3 those
/// of product 20, and no blank group takes the sales of products 30, 40 and none, which only the
/// total counts, each sale once.
fn many_to_many(s: &mut Session, connector: &str, statements: &dyn Fn() -> Vec<String>) {
    derived(
        s,
        "Tag",
        "[ID] = 1 or [ID] = 3 or [ID] = 6",
        &[("PK", "int64"), ("GRP", "int64")],
    );
    run(
        s,
        "relationship.add",
        json!({"from": "Sales[PK]", "to": "Tag[PK]", "to_cardinality": "many"}),
    );
    for (name, e) in [
        ("TagAmount", "SUM(Sales[AMOUNT])"),
        ("TagRows", "COUNTROWS(Sales)"),
        ("TagQtys", "DISTINCTCOUNT(Sales[QTY])"),
        ("TagPrice", "AVERAGE(Sales[PRICE])"),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    let mut visuals = Vec::new();
    for filter in [None, Some(json!({"field": "Tag[GRP]", "in": [2, 3]}))] {
        let fields = json!([{"role": "Values", "field": "Tag[GRP]"},
                            {"role": "Values", "field": "[TagAmount]"},
                            {"role": "Values", "field": "[TagRows]"},
                            {"role": "Values", "field": "[TagQtys]"},
                            {"role": "Values", "field": "[TagPrice]"}]);
        let v = run(
            s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300,
                   "height": 300, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        if let Some(mut f) = filter {
            f["page"] = json!("Main");
            f["visual"] = json!(v);
            run(s, "visual.filter", f);
        }
        visuals.push(v);
    }
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let before = statements().len();
    let got = compare_paths(s, connector, &visuals);
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    for (d, groups) in got.iter().zip([3, 2]) {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(sales_path(d), "aggregate", "{d}");
        let rows = d["rows"].as_array().unwrap();
        // no blank group
        assert_eq!(rows.len(), groups, "{d}");
        assert!(rows.iter().all(|r| !r[0].is_null()), "{d}");
    }
    // product 10's sales in group 1 and in group 2
    let rows = got[0]["rows"].as_array().unwrap();
    let by = |g: i64| {
        rows.iter()
            .find(|r| r[0] == g)
            .map(|r| r.as_array().unwrap()[1..].to_vec())
    };
    assert_eq!(by(1), by(2), "{}", got[0]);
    assert!(by(1).is_some(), "{}", got[0]);
    // the total counts every sale once, those of no group too
    assert_eq!(
        got[0]["totals"][2].as_f64(),
        Some(SALES.len() as f64),
        "{}",
        got[0]
    );
    // the sales grouped by product (and the quantities counted), Tag (its sales 1, 3 and 6)
    // never joined
    assert!(
        sent.iter().any(|q| q.contains(" GROUP BY ")
            && !q.contains(" JOIN ")
            && q.contains("PK")
            && q.contains("QTY")),
        "{sent:#?}"
    );
    assert!(
        !sent.iter().any(|q| q.contains(" JOIN ") && q.contains("= 6")),
        "{sent:#?}"
    );
}

/// Many-to-many relationships past the fact's own dimensions and beside another pass (G10):
/// Kind (the sales 1, 3 and 8: GRP 1, 2, 1, QTY 4, 7, 3) related many-to-many from Product[CAT]
/// (category 1 in the kinds of QTY 4 and 3, category 2 in that of QTY 7, the sales of product 30
/// or none in no kind); Tag (the sales 1, 3 and 6: product 10 in GRP 1 and 2, product 20 in GRP 3)
/// related many-to-many from Sales[PK], and TagGrp (the sales 2 and 3: GRP 1 with a blank QTY, GRP
/// 2 with QTY 7) related one way from Tag[GRP], so product 20's tag reaches TagGrp's blank row;
/// Code (the categories) related from Sales[GRP], and inactive from Sales[QTY] for a measure
/// activating it. Each visual, by Kind[QTY] (a snowflake ending many-to-many), by TagGrp[QTY] (a
/// snowflake through one: product 10's GRP 1 and product 20's blank row in one blank group), and
/// by Tag[GRP] and Code[CAT] with a measure of each pass, is answered from groups with the rows'
/// values, Kind, Tag and TagGrp read whole (`path: rows` in the note), never joined.
fn many_to_many_chained(s: &mut Session, connector: &str) {
    derived(
        s,
        "Kind",
        "[ID] = 1 or [ID] = 3 or [ID] = 8",
        &[("GRP", "int64"), ("QTY", "int64")],
    );
    derived(
        s,
        "Tag",
        "[ID] = 1 or [ID] = 3 or [ID] = 6",
        &[("PK", "int64"), ("GRP", "int64")],
    );
    derived(
        s,
        "TagGrp",
        "[ID] = 2 or [ID] = 3",
        &[("GRP", "int64"), ("QTY", "int64")],
    );
    let expr = s
        .model
        .as_ref()
        .and_then(|m| m.tables.iter().find(|t| t.name == "Category"))
        .and_then(|t| t.partitions.first())
        .and_then(|p| p.expression.clone())
        .unwrap();
    run(
        s,
        "table.add",
        json!({"name": "Code", "partition": {"source_type": "m", "expression": expr}}),
    );
    run(
        s,
        "column.add",
        json!({"table": "Code", "name": "CAT", "data_type": "int64", "source_column": "CAT"}),
    );
    run(
        s,
        "table.set_storage_mode",
        json!({"table": "Code", "mode": "directQuery"}),
    );
    for r in [
        json!({"from": "Product[CAT]", "to": "Kind[GRP]", "to_cardinality": "many"}),
        json!({"from": "Sales[PK]", "to": "Tag[PK]", "to_cardinality": "many"}),
        json!({"from": "Tag[GRP]", "to": "TagGrp[GRP]"}),
        json!({"from": "Sales[GRP]", "to": "Code[CAT]"}),
        json!({"from": "Sales[QTY]", "to": "Code[CAT]", "active": false}),
    ] {
        run(s, "relationship.add", r);
    }
    for (name, e) in [
        ("ChainAmount", "SUM(Sales[AMOUNT])"),
        ("ChainRows", "COUNTROWS(Sales)"),
        ("ChainPrice", "AVERAGE(Sales[PRICE])"),
        (
            "ChainByQty",
            "CALCULATE(SUM(Sales[PRICE]), USERELATIONSHIP(Sales[QTY], Code[CAT]))",
        ),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    let mut visuals = Vec::new();
    for fields in [
        &["Kind[QTY]", "[ChainAmount]", "[ChainRows]", "[ChainPrice]"][..],
        &["TagGrp[QTY]", "[ChainAmount]", "[ChainRows]", "[ChainPrice]"],
        &["Tag[GRP]", "Code[CAT]", "[ChainAmount]", "[ChainByQty]"],
    ] {
        let fields: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        visuals.push(
            run(
                s,
                "visual.add",
                json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300,
                       "height": 300, "fields": fields}),
            )["visual"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let got = compare_paths(s, connector, &visuals);
    for (d, whole) in got.iter().zip([&["Kind"][..], &["Tag", "TagGrp"], &["Tag"]]) {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(sales_path(d), "aggregate", "{d}");
        let tables = d["direct_query"]["tables"].as_array().unwrap();
        for name in whole {
            assert!(
                tables.iter().any(|t| t["table"] == *name && t["path"] == "rows"),
                "{name}: {d}"
            );
        }
    }
    // kinds of QTY 3, 4 and 7, no blank group; a blank QTY and 7
    assert_eq!(got[0]["rows"].as_array().unwrap().len(), 3, "{}", got[0]);
    assert_eq!(got[1]["rows"].as_array().unwrap().len(), 2, "{}", got[1]);
}

/// A fact column both joined to a dimension and held by the groups as it is (G10): Sales[PK]
/// related to Product many-to-one and to Tag (the sales 1, 3 and 6: product 10 in GRP 1 and 2,
/// product 20 in GRP 3) many-to-many. The visual by Product[CAT] and Tag[GRP] (category 1 in GRP 1
/// and 2, category 2 in GRP 3, the sales of products 30, 40 and none in no tag) and the visual by
/// Sales[PK] and Product[CAT] (product 30, which Product lacks, and the blank product in its blank
/// row) are answered from groups by Sales[PK] with the rows' values, Product read whole as Tag
/// is, neither joined.
fn joined_and_many(s: &mut Session, connector: &str) {
    derived(
        s,
        "Tag",
        "[ID] = 1 or [ID] = 3 or [ID] = 6",
        &[("PK", "int64"), ("GRP", "int64")],
    );
    run(
        s,
        "relationship.add",
        json!({"from": "Sales[PK]", "to": "Tag[PK]", "to_cardinality": "many"}),
    );
    for (name, e) in [
        ("BothAmount", "SUM(Sales[AMOUNT])"),
        ("BothRows", "COUNTROWS(Sales)"),
        ("BothQtys", "DISTINCTCOUNT(Sales[QTY])"),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    let mut visuals = Vec::new();
    for fields in [
        [
            "Product[CAT]",
            "Tag[GRP]",
            "[BothAmount]",
            "[BothRows]",
            "[BothQtys]",
        ],
        [
            "Sales[PK]",
            "Product[CAT]",
            "[BothAmount]",
            "[BothRows]",
            "[BothQtys]",
        ],
    ] {
        let fields: Vec<Value> = fields
            .iter()
            .map(|f| json!({"role": "Values", "field": f}))
            .collect();
        visuals.push(
            run(
                s,
                "visual.add",
                json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300,
                       "height": 300, "fields": fields}),
            )["visual"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let got = compare_paths(s, connector, &visuals);
    for (d, whole) in got.iter().zip([&["Product", "Tag"][..], &["Product"]]) {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(sales_path(d), "aggregate", "{d}");
        let tables = d["direct_query"]["tables"].as_array().unwrap();
        for name in whole {
            assert!(
                tables.iter().any(|t| t["table"] == *name && t["path"] == "rows"),
                "{name}: {d}"
            );
        }
    }
    // categories 1 (GRP 1 and 2) and 2 (GRP 3); products 10, 20, 30, 40 and the blank one
    assert_eq!(got[0]["rows"].as_array().unwrap().len(), 3, "{}", got[0]);
    assert_eq!(got[1]["rows"].as_array().unwrap().len(), 5, "{}", got[1]);
}

/// Measures made of several aggregates (G10): arithmetic, references, conditions, values where no
/// row is, `CALCULATE` with a condition or without filters, iterators over a dimension and over
/// values, each in several visuals.
const COMPOSED: &[(&str, &str)] = &[
    ("Sum", "SUM(Sales[QTY])"),
    ("Per", "DIVIDE(SUM(Sales[AMOUNT]), [Sum])"),
    ("Diff", "[Sum] - SUMX(Sales, Sales[QTY] * Sales[PRICE])"),
    ("Zero", "[Sum] + 0"),
    ("Alt", "DIVIDE([Sum], COUNT(Sales[PRICE]), -1)"),
    ("Tier", "IF([Sum] > 3, \"high\", \"low\")"),
    ("Vars", "VAR a = [Sum] VAR n = COUNTROWS(Sales) RETURN a * n"),
    ("Kept", "COUNTROWS(FILTER(Sales, Sales[QTY] >= 3))"),
    ("East", "CALCULATE([Sum], Sales[REGION] = \"EAST\")"),
    ("First", "CALCULATE([Sum], Product[CAT] = 1)"),
    ("Share", "DIVIDE([Sum], CALCULATE([Sum], ALL(Product)))"),
    ("Total", "CALCULATE([Sum], ALL(Sales))"),
    ("Whole", "CALCULATE([Sum], REMOVEFILTERS(Product[CAT]))"),
    ("Weighed", "SUMX(Product, [Sum] * Product[WEIGHT])"),
    ("Regions", "SUMX(VALUES(Sales[REGION]), IF([Sum] > 2, [Sum]))"),
    ("Products", "COUNTROWS(Product) + 0 * [Sum]"),
    ("Rank", "RANKX(ALL(Product[CAT]), [Sum])"),
    ("Best", "MAX(Product[WEIGHT]) * [Sum]"),
];

/// [`COMPOSED`] by group, by a column of the product, by both and as totals, with no filter,
/// one on the product, one that keeps its blanks (the sales of unknown products too) and one on
/// the sales: every visual takes the grouped path with the rows' values. A visual of `[Per]` by
/// category alone is grouped by the category, not by the product's key; the same measures beside
/// one the groups cannot give read the rows.
fn composed(s: &mut Session, connector: &str, statements: &dyn Fn() -> Vec<String>) {
    let under = |s: &mut Session, fields: &[&str], filter: Value| {
        let v = table_visual(s, fields);
        let mut f = filter;
        f["page"] = json!("Main");
        f["visual"] = json!(v);
        run(s, "visual.filter", f);
        v
    };
    let measures: Vec<String> = COMPOSED.iter().map(|(n, _)| format!("[{n}]")).collect();
    let filters = [
        None,
        Some(json!({"field": "Product[CAT]", "op": "=", "value": 1})),
        Some(json!({"field": "Product[REGION]", "op": "<>", "value": "East"})),
        Some(json!({"field": "Sales[QTY]", "op": ">=", "value": 2})),
    ];
    let mut visuals = Vec::new();
    for by in [
        &[][..],
        &["Sales[GRP]"],
        &["Product[CAT]"],
        &["Product[REGION]", "Sales[GRP]"],
    ] {
        for f in &filters {
            let fields: Vec<&str> = by
                .iter()
                .copied()
                .chain(measures.iter().map(String::as_str))
                .collect();
            let v = table_visual(s, &fields);
            if let Some(f) = f {
                let mut f = f.clone();
                f["page"] = json!("Main");
                f["visual"] = json!(v);
                run(s, "visual.filter", f);
            }
            visuals.push(v);
            // measures that count no product: grouped without its key, its rows read whole
            if by.iter().any(|f| f.starts_with("Product")) {
                let mut uncounted = by.to_vec();
                uncounted.extend([
                    "[Zero]", "[Alt]", "[Tier]", "[First]", "[Share]", "[Rank]", "[Best]",
                ]);
                visuals.push(match f {
                    Some(f) => under(s, &uncounted, f.clone()),
                    None => table_visual(s, &uncounted),
                });
            }
        }
    }
    // measures that change no filter, so the visuals' are sent: a product with no sale among
    // those kept has its row
    let group = json!({"field": "Sales[GRP]", "op": "=", "value": 3});
    let alone = under(s, &["Product[REGION]", "[Zero]"], group);
    let d = data(s, &alone);
    let zero = |r: &Value| r[0] == "É" && r[1] == 0;
    assert!(d["rows"].as_array().unwrap().iter().any(zero), "{d}");
    visuals.push(alone);
    // a filter on the product that keeps its blanks keeps the sales of no product and drops the
    // others': read from the groups and from the rows
    let other = json!({"field": "Product[REGION]", "op": "<>", "value": "East"});
    let kept = under(s, &["[Sum]"], other);
    let all = table_visual(s, &["Product[REGION]", "[Sum]"]);
    for rows_only in [false, true] {
        s.direct_query.rows_only = rows_only;
        run(
            s,
            "view.set_direct_query",
            json!({"allow_connectors": [connector]}),
        );
        let (kept, all) = (data(s, &kept), data(s, &all));
        let east = |r: &&Value| !r[0].as_str().is_some_and(|t| t.eq_ignore_ascii_case("east"));
        let want: f64 = all["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(east)
            .filter_map(|r| r[1].as_f64())
            .sum();
        assert!(same(&kept["rows"][0][0], &json!(want)), "{kept}\n{all}");
    }
    s.direct_query.rows_only = false;
    visuals.extend([kept, all]);
    let slim = table_visual(s, &["Product[CAT]", "[Per]"]);
    let before = statements().len();
    let d = data(s, &slim);
    assert_eq!(path_of(&d, "Sales"), "aggregate", "{d}");
    visuals.push(slim);
    // joined at the source, then the sales grouped by their product and the products read whole
    for joined in [true, false] {
        s.direct_query.joined = joined;
        run(
            s,
            "view.set_direct_query",
            json!({"allow_connectors": [connector]}),
        );
        let from = statements().len();
        for d in compare_paths(s, connector, &visuals) {
            assert_eq!(d["status"], "ok", "{d}");
            assert_eq!(path_of(&d, "Sales"), "aggregate", "{d}");
        }
        let joins = |q: &String| q.contains(" LEFT JOIN ") && q.contains(" GROUP BY ");
        assert_eq!(statements().iter().skip(from).any(joins), joined);
    }
    let grouped: Vec<String> = statements()
        .into_iter()
        .skip(before)
        .filter(|q| q.contains(" LEFT JOIN ") && q.contains(" GROUP BY "))
        .collect();
    assert!(
        grouped.iter().any(|q| !q.contains("bicraft_dq_d0_key")),
        "{grouped:#?}"
    );
    run(
        s,
        "measure.add",
        json!({"table": "Sales", "name": "Mid", "expression": "[Sum] + MEDIAN(Sales[QTY])"}),
    );
    let mid = table_visual(s, &["Product[CAT]", "[Per]", "[Mid]"]);
    assert_eq!(path_of(&data(s, &mid), "Sales"), "rows");
}

/// Filters on measures and aggregations and top N filters (G10), against the rows. With `sent`,
/// the source filters, sorts and cuts the groups that are rows of the visual; its answers are
/// those of the rows whether it does or not.
fn on_values(s: &mut Session, connector: &str, statements: &dyn Fn() -> Vec<String>, sent: bool) {
    s.direct_query.sent = true;
    let by = |field: &str, op: &str, value: Value| json!({"field": field, "op": op, "value": value});
    let top = |field: &str, n: usize, by: &str, to: &str| json!({"field": field, "top": n, "by": by, "direction": to});
    // (fields, filters, whether the source filters the groups, whether it answers the top N)
    let cases: Vec<(&[&str], Vec<Value>, bool, bool)> = vec![
        // GRP: 2, 1 and 3 sum to 7; blank to 1
        (
            &["Sales[GRP]", "[Sum]"],
            vec![by("[Sum]", ">", json!(6.5))],
            true,
            false,
        ),
        (
            &["Sales[GRP]"],
            vec![by("Sum(Sales[QTY])", "<=", json!(5))],
            false,
            false,
        ),
        (
            &["Sales[GRP]", "[Zero]"],
            vec![by("[Sum]", "<", json!(-2))],
            false,
            false,
        ),
        // the largest shown, the sum under a bound
        (
            &["Sales[GRP]", "Max(Sales[QTY])"],
            vec![by("Sum(Sales[QTY])", ">", json!(5))],
            true,
            false,
        ),
        // an average, a measure of two aggregates: here
        (
            &["Sales[GRP]", "[Sum]"],
            vec![by("Avg(Sales[PRICE])", ">", json!(0))],
            false,
            false,
        ),
        (
            &["Sales[GRP]", "[Sum]"],
            vec![by("[Per]", ">", json!(1))],
            false,
            false,
        ),
        // a dimension's column, and one more a filter keeps one value of
        (
            &["Product[CAT]", "[Sum]"],
            vec![by("[Kept]", ">=", json!(1))],
            true,
            false,
        ),
        (
            &["Product[CAT]", "[Sum]"],
            vec![by("[Sum]", ">=", json!(2)), by("Sales[GRP]", "=", json!(1))],
            true,
            false,
        ),
        // two values of GRP: two groups for a row
        (
            &["Product[CAT]", "[Sum]"],
            vec![
                by("[Sum]", ">=", json!(8)),
                json!({"field": "Sales[GRP]", "in": [1, 2, 3]}),
            ],
            false,
            false,
        ),
        // a text spelt several ways: each spelling's sum is under the bound, the value's is not
        (
            &["Sales[REGION]", "[Sum]"],
            vec![by("[Sum]", ">", json!(5))],
            false,
            false,
        ),
        (
            &["Sales[GRP]", "[Sum]"],
            vec![top("Sales[ID]", 3, "[Sum]", "top")],
            false,
            true,
        ),
        (
            &["Product[CAT]", "[Sum]"],
            vec![top("Sales[ID]", 2, "[Sum]", "bottom")],
            false,
            true,
        ),
        (
            &["Sales[GRP]", "[Sum]"],
            vec![top("Product[PK]", 1, "Max(Sales[AMOUNT])", "top")],
            false,
            true,
        ),
        // ties for the last place are kept: more values than asked, still the source's to tell
        (
            &["Sales[ID]", "[Sum]"],
            vec![top("Sales[GRP]", 1, "[Sum]", "top")],
            false,
            true,
        ),
        // under a filter that keeps several values of another column, here
        (
            &["Sales[GRP]", "[Sum]"],
            vec![
                top("Sales[ID]", 3, "[Sum]", "top"),
                by("Sales[QTY]", ">=", json!(2)),
            ],
            false,
            false,
        ),
        (
            &["Sales[ID]", "[Sum]"],
            vec![
                top("Sales[ID]", 1, "[Sum]", "top"),
                by("Product[CAT]", "=", json!(1)),
            ],
            false,
            true,
        ),
    ];
    for joined in [true, false] {
        s.direct_query.joined = joined;
        for (fields, filters, having, cut) in &cases {
            let v = table_visual(s, fields);
            for f in filters {
                let mut f = f.clone();
                f["page"] = json!("Main");
                f["visual"] = json!(v);
                run(s, "visual.filter", f);
            }
            let from = statements().len();
            run(
                s,
                "view.set_direct_query",
                json!({"allow_connectors": [connector]}),
            );
            let d = data(s, &v);
            let ran: Vec<String> = statements().into_iter().skip(from).collect();
            assert_eq!(path_of(&d, "Sales"), "aggregate", "{fields:?} {filters:?} {d}");
            let of_groups = |q: &&String| q.contains("bicraft_groups");
            let limited = ran.iter().filter(of_groups).filter(|q| q.contains(" ORDER BY "));
            assert_eq!(
                limited.count(),
                usize::from(sent && *cut),
                "{fields:?} {filters:?} {ran:#?}"
            );
            // the first of a column the visual does not show are told before it, here where the source does not
            let told = filters
                .iter()
                .any(|f| !f["top"].is_null() && !fields.contains(&f["field"].as_str().unwrap()));
            assert_eq!(!d["direct_query"]["top_n"].is_null(), told || sent && *cut, "{d}");
            if joined {
                let kept = ran.iter().filter(of_groups).any(|q| !q.contains(" ORDER BY "));
                assert_eq!(kept, sent && *having, "{fields:?} {filters:?} {ran:#?}");
            }
            compare_paths(s, connector, std::slice::from_ref(&v));
            run(s, "visual.remove", json!({"page": "Main", "visual": v}));
        }
    }
}

/// A top N whose last place is tied by more values than the source is asked for (`PG_MANY`'s 1,296
/// more sales, of quantities -2 to 4): evaluated here over the groups of the sales, which the visual shows, or which are
/// asked before it where it does not.
fn long_ties(s: &mut Session, connector: &str) {
    s.direct_query.sent = true;
    for (field, shown) in [("Sales[ID]", true), ("Sales[GRP]", false)] {
        let v = table_visual(s, &[field, "[Sum]"]);
        run(
            s,
            "visual.filter",
            json!({"page": "Main", "visual": v, "field": "Sales[ID]", "top": 4, "by": "[Sum]"}),
        );
        let d = compare_paths(s, connector, &[v]).remove(0);
        assert_eq!(path_of(&d, "Sales"), "aggregate", "{d}");
        assert_eq!(d["direct_query"]["top_n"].is_null(), shown, "{d}");
    }
}

/// Two visuals whose statements are the same text, one reading the sum as a measure and the other
/// as the column's own aggregation: each reads its own column of the answer kept.
fn one_statement_two_names(s: &mut Session, connector: &str) {
    let visuals: Vec<String> = ["[Quantity]", "Sum(Sales[QTY])"]
        .iter()
        .map(|sum| table_visual(s, &["Sales[GRP]", sum, "[Kept]"]))
        .collect();
    let sent: Vec<Value> = compare_paths(s, connector, &visuals)
        .iter()
        .map(|d| {
            let tables = d["direct_query"]["tables"].as_array().unwrap();
            tables.iter().find(|t| t["table"] == "Sales").unwrap()["queries"].clone()
        })
        .collect();
    assert_eq!(sent[0], sent[1]);
}

/// Measures of two facts (G10): Sales and Returns (the source's sales of GRP 1 or 2), both
/// related to Product and only Sales to Code (the source's categories, on GRP). By a column of
/// each table, under filters on each, measures of one, the other and both have the rows' values,
/// each fact read by a `GROUP BY` of its own.
fn two_facts(s: &mut Session, connector: &str) {
    let whole = [
        ("ID", "int64"),
        ("GRP", "int64"),
        ("QTY", "int64"),
        ("PK", "int64"),
    ];
    over_source(s, ("Returns", "Sales", "sales"), Some("[GRP] <= 2"), &whole);
    over_source(
        s,
        ("Code", "Category", "category"),
        None,
        &[("CAT", "int64"), ("SEG", "int64")],
    );
    for (from, to) in [("Returns[PK]", "Product[PK]"), ("Sales[GRP]", "Code[CAT]")] {
        run(s, "relationship.add", json!({"from": from, "to": to}));
    }
    for (name, e) in [
        ("Back", "SUM(Returns[QTY])"),
        ("Net", "SUM(Sales[QTY]) - [Back]"),
        ("Rate", "DIVIDE(COUNTROWS(Returns), COUNTROWS(Sales))"),
        ("Rest", "CALCULATE([Back], ALL(Product)) - SUM(Sales[QTY])"),
        ("Kinds", "DISTINCTCOUNT(Returns[QTY]) + DISTINCTCOUNT(Sales[QTY])"),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Returns", "name": name, "expression": e}),
        );
    }
    let measures = [
        "[Sum]",
        "[Back]",
        "[Net]",
        "[Rate]",
        "[Rest]",
        "[Kinds]",
        "Avg(Returns[QTY])",
        "Max(Sales[ID])",
    ];
    let filters = [
        json!(null),
        json!({"field": "Product[CAT]", "op": "=", "value": 1}),
        json!({"field": "Sales[QTY]", "op": ">=", "value": 2}),
        json!({"field": "Returns[GRP]", "op": "=", "value": 2}),
        json!({"field": "Code[SEG]", "op": "=", "value": 7}),
        json!({"field": "[Net]", "op": ">", "value": 0}),
        json!({"field": "Product[PK]", "top": 2, "by": "[Back]"}),
    ];
    let mut visuals = Vec::new();
    for by in [
        "Product[CAT]",
        "Product[PK]",
        "Product[REGION]",
        "Sales[GRP]",
        "Code[SEG]",
        "",
    ] {
        for f in &filters {
            let fields: Vec<&str> = Some(by)
                .filter(|b| !b.is_empty())
                .into_iter()
                .chain(measures)
                .collect();
            let v = table_visual(s, &fields);
            if !f.is_null() {
                let mut f = f.clone();
                f["page"] = json!("Main");
                f["visual"] = json!(v);
                run(s, "visual.filter", f);
            }
            visuals.push(v);
        }
    }
    for joined in [true, false] {
        s.direct_query.joined = joined;
        run(
            s,
            "view.set_direct_query",
            json!({"allow_connectors": [connector]}),
        );
        for d in compare_paths(s, connector, &visuals) {
            assert_eq!(path_of(&d, "Sales"), "aggregate", "{d}");
            assert_eq!(path_of(&d, "Returns"), "aggregate", "{d}");
        }
    }
    // a relationship filtering both ways would take a filter of one fact to the other: the rows
    run(
        s,
        "relationship.set",
        json!({"from": "Sales[PK]", "to": "Product[PK]", "cross_filter": "both"}),
    );
    let d = compare_paths(s, connector, &visuals[..3]);
    assert_eq!(path_of(&d[0], "Sales"), "rows", "{}", d[0]);
    run(
        s,
        "relationship.set",
        json!({"from": "Sales[PK]", "to": "Product[PK]", "cross_filter": "single"}),
    );
    // one fact beside the other: a product the returns name and `product` lacks, or a blank key,
    // gives Product a blank row, the keys of Kept none; neither table is read for it
    over_source(s, ("Kept", "Sales", "sales"), Some("[PK] = 10"), &whole);
    run(
        s,
        "relationship.add",
        json!({"from": "Kept[PK]", "to": "Product[PK]"}),
    );
    run(
        s,
        "relationship.add",
        json!({"from": "Kept[ID]", "to": "Code[CAT]"}),
    );
    // dimensions that hold every sale's key: the returns' keys are all of Line's, not all of Other's
    let line = [("ID", "int64"), ("GRP", "int64")];
    for (name, back) in [("Line", "Returns[ID]"), ("Other", "Returns[QTY]")] {
        over_source(s, (name, "Sales", "sales"), None, &line);
        for from in ["Sales[ID]", back] {
            let to = format!("{name}[ID]");
            run(s, "relationship.add", json!({"from": from, "to": to}));
        }
    }
    let mut alone: Vec<String> = Vec::new();
    for by in [
        "Product[CAT]",
        "Product[PK]",
        "Code[SEG]",
        "Code[CAT]",
        "Line[GRP]",
        "Other[GRP]",
        "Line[ID]",
        "Other[ID]",
    ] {
        for measure in ["[Sum]", "[Zero]", "[Tier]"] {
            alone.push(table_visual(s, &[by, measure]));
        }
    }
    for joined in [true, false] {
        s.direct_query.joined = joined;
        run(
            s,
            "view.set_direct_query",
            json!({"allow_connectors": [connector]}),
        );
        for d in compare_paths(s, connector, &alone) {
            assert_eq!(path_of(&d, "Sales"), "aggregate", "{d}");
            let read = d["direct_query"]["tables"].as_array().unwrap();
            assert!(
                !read
                    .iter()
                    .any(|t| t["table"] == "Returns" || t["table"] == "Kept"),
                "{d}"
            );
        }
    }
    // inactive, they give the same blank rows (G687): every visual shows what it showed
    let shown = |answers: &[Value]| answers.iter().map(|d| d["rows"].clone()).collect::<Vec<_>>();
    let before = shown(&compare_paths(s, connector, &alone));
    for (from, to) in [
        ("Returns[PK]", "Product[PK]"),
        ("Kept[PK]", "Product[PK]"),
        ("Kept[ID]", "Code[CAT]"),
        ("Returns[ID]", "Line[ID]"),
        ("Returns[QTY]", "Other[ID]"),
    ] {
        run(
            s,
            "relationship.set",
            json!({"from": from, "to": to, "active": false}),
        );
    }
    let after = compare_paths(s, connector, &alone);
    assert_eq!(shown(&after), before);
    for d in &after {
        assert_eq!(path_of(d, "Sales"), "aggregate", "{d}");
        assert!(
            ["Returns", "Kept"].iter().all(|t| path_of(d, t).is_empty()),
            "{d}"
        );
    }
    // one of the fact the visual reads: every group of the returns is a key of Line, some quantity is none
    let line = |s: &mut Session, from: &str, active: bool| {
        let p = json!({"from": from, "to": "Line[ID]", "active": active});
        let known = from == "Returns[ID]";
        run(
            s,
            if known {
                "relationship.set"
            } else {
                "relationship.add"
            },
            p,
        );
    };
    line(s, "Returns[ID]", true);
    run(
        s,
        "measure.add",
        json!({"table": "Returns", "name": "Had", "expression": "COALESCE(SUM(Returns[QTY]), 0)"}),
    );
    let had = [table_visual(s, &["Line[ID]", "[Had]"])];
    let blank = |s: &mut Session| {
        let d = compare_paths(s, connector, &had).remove(0);
        assert_eq!(path_of(&d, "Returns"), "aggregate", "{d}");
        d["rows"].as_array().unwrap().iter().any(|r| r[0].is_null())
    };
    line(s, "Returns[GRP]", false);
    assert!(!blank(s));
    line(s, "Returns[QTY]", false);
    assert!(blank(s));
    // a filter that leaves only returns with a match is not sent: the blank row is there whatever it keeps
    run(
        s,
        "visual.filter",
        json!({"page": "Main", "visual": &had[0], "field": "Returns[QTY]", "op": "=", "value": 4}),
    );
    assert!(blank(s));
}

/// The path of table `name` in a visual's note.
fn path_of<'a>(d: &'a Value, name: &str) -> &'a str {
    d["direct_query"]["tables"]
        .as_array()
        .and_then(|t| t.iter().find(|t| t["table"] == name))
        .and_then(|t| t["path"].as_str())
        .unwrap_or_default()
}

/// A table visual of `fields` on the page: its name.
fn table_visual(s: &mut Session, fields: &[&str]) -> String {
    let fields: Vec<Value> = fields
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300,
               "height": 300, "fields": fields}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A DirectQuery table `name` over the source table of `table`'s query (its first partition)
/// named `remote` instead, its rows those of the M condition `rows` (none: every row), with
/// columns `cols` (name, type).
fn over_source(
    s: &mut Session,
    (name, table, remote): (&str, &str, &str),
    rows: Option<&str>,
    cols: &[(&str, &str)],
) {
    let expr = s
        .model
        .as_ref()
        .and_then(|m| m.tables.iter().find(|t| t.name == table))
        .and_then(|t| t.partitions.first())
        .and_then(|p| p.expression.clone())
        .unwrap();
    let source = table.to_lowercase();
    assert_eq!(expr.matches(&format!("\"{source}\"")).count(), 1, "{expr}");
    let expr = expr.replace(&format!("\"{source}\""), &format!("\"{remote}\""));
    let expr = match rows {
        Some(rows) => format!("Table.SelectRows(\n{expr}\n, each {rows})"),
        None => expr,
    };
    run(
        s,
        "table.add",
        json!({"name": name, "partition": {"source_type": "m", "expression": expr}}),
    );
    for (c, ty) in cols {
        run(
            s,
            "column.add",
            json!({"table": name, "name": c, "data_type": ty, "source_column": c}),
        );
    }
    run(
        s,
        "table.set_storage_mode",
        json!({"table": name, "mode": "directQuery"}),
    );
}

/// Snowflakes beside another pass (G10). Code (the source's categories: CAT 1 of SEG 7, CAT 3 of
/// SEG 8) is related to Sales on GRP (active) and on QTY (inactive), and Tier (the source's
/// segments: SEG 7 of TIER 2, SEG 8 of a blank TIER) to Code on SEG. Measures activating Sales[QTY]
/// → Code[CAT] (`USERELATIONSHIP`) beside measures of the active relationships, by Tier[TIER] (a
/// snowflake through Code in both passes, joined on QTY in one and on GRP in the other; the sales
/// of GRP 2 or blank, and every QTY but 1 and 3, reach no Code: chains broken, the dimensions read
/// whole) and by Category[FACTOR] (a snowflake through Product in both passes), alone by
/// Tier[TIER] (one pass through the activated relationship), and by Tier[TIER] and Code[CAT], also
/// over sale 8 alone (GRP 1, QTY 3: complete chains, every table from the grouped statements):
/// each is answered from groups with the rows' values, a statement joining Code on QTY and Tier
/// after it.
/// `quote` quotes a name as the dialect does.
fn snowflake_beside_pass(
    s: &mut Session,
    connector: &str,
    statements: &dyn Fn() -> Vec<String>,
    quote: &dyn Fn(&str) -> String,
) {
    over_source(
        s,
        ("Code", "Category", "category"),
        None,
        &[("CAT", "int64"), ("SEG", "int64")],
    );
    over_source(
        s,
        ("Tier", "Segment", "segment"),
        None,
        &[("SEG", "int64"), ("TIER", "int64")],
    );
    for r in [
        json!({"from": "Sales[GRP]", "to": "Code[CAT]"}),
        json!({"from": "Sales[QTY]", "to": "Code[CAT]", "active": false}),
        json!({"from": "Code[SEG]", "to": "Tier[SEG]"}),
    ] {
        run(s, "relationship.add", r);
    }
    for (name, e) in [
        (
            "TierByQty",
            "CALCULATE(SUM(Sales[AMOUNT]), USERELATIONSHIP(Sales[QTY], Code[CAT]))",
        ),
        (
            "TierRowsByQty",
            "CALCULATE(COUNTROWS(Sales), USERELATIONSHIP(Code[CAT], Sales[QTY]))",
        ),
        ("TierAmount", "SUM(Sales[AMOUNT])"),
        ("TierRows", "COUNTROWS(Sales)"),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    let visuals = [
        table_visual(
            s,
            &[
                "Tier[TIER]",
                "[TierByQty]",
                "[TierRowsByQty]",
                "[TierAmount]",
                "[TierRows]",
            ],
        ),
        table_visual(s, &["Category[FACTOR]", "[TierByQty]", "[TierAmount]"]),
        table_visual(s, &["Tier[TIER]", "[TierByQty]", "[TierRowsByQty]"]),
        table_visual(s, &["Tier[TIER]", "Code[CAT]", "[TierByQty]", "[TierAmount]"]),
    ];
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let before = statements().len();
    let got = compare_paths(s, connector, &visuals);
    for d in &got {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(sales_path(d), "aggregate", "{d}");
    }
    // TIER 2 and the blank TIER; a factor of 3 and the blank one; CAT 1 of TIER 2, CAT 3 and the
    // blank CAT of the blank TIER
    for (d, n) in got.iter().zip([2, 2, 2, 3]) {
        assert_eq!(d["rows"].as_array().unwrap().len(), n, "{d}");
    }
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    let on = format!(" ON {} = ", quote("QTY"));
    assert!(
        sent.iter()
            .any(|q| is_joined_group(q) && q.matches(" LEFT JOIN ").count() == 2 && q.contains(&on)),
        "{on}\n{sent:#?}"
    );
    // over sale 8 alone, every chain complete: Code and Tier from the grouped statements
    let expr = s
        .model
        .as_ref()
        .and_then(|m| m.tables.iter().find(|t| t.name == "Sales"))
        .and_then(|t| t.partitions.first())
        .and_then(|p| p.expression.clone())
        .unwrap();
    run(
        s,
        "partition.set",
        json!({"table": "Sales", "expression": format!("Table.SelectRows(\n{expr}\n, each [ID] = 8)")}),
    );
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let got = compare_paths(s, connector, &visuals[3..]);
    let d = &got[0];
    assert_eq!(d["rows"].as_array().unwrap().len(), 2, "{d}");
    for t in ["Sales", "Code", "Tier"] {
        assert_eq!(path_of(d, t), "aggregate", "{t}: {d}");
    }
}

/// A `RELATED` through a middle table in the pass of an activated relationship (G204). Code and
/// Tier as in [`snowflake_beside_pass`]; measures adding `RELATED(Tier[TIER])` to each sale's
/// amount over Sales[QTY] → Code[CAT] (`USERELATIONSHIP`) and over the active Sales[GRP], by
/// Category[FACTOR] and by Tier[TIER]: answered from groups, a statement joining Code on QTY and
/// Tier after it, with the rows' values (whose `RELATED` follows QTY in that pass).
fn related_through_middle_in_pass(
    s: &mut Session,
    connector: &str,
    statements: &dyn Fn() -> Vec<String>,
    quote: &dyn Fn(&str) -> String,
) {
    over_source(
        s,
        ("Code", "Category", "category"),
        None,
        &[("CAT", "int64"), ("SEG", "int64")],
    );
    over_source(
        s,
        ("Tier", "Segment", "segment"),
        None,
        &[("SEG", "int64"), ("TIER", "int64")],
    );
    for r in [
        json!({"from": "Sales[GRP]", "to": "Code[CAT]"}),
        json!({"from": "Sales[QTY]", "to": "Code[CAT]", "active": false}),
        json!({"from": "Code[SEG]", "to": "Tier[SEG]"}),
    ] {
        run(s, "relationship.add", r);
    }
    for (name, e) in [
        (
            "TierPlusByQty",
            "CALCULATE(SUMX(Sales, Sales[AMOUNT] + RELATED(Tier[TIER])), USERELATIONSHIP(Sales[QTY], Code[CAT]))",
        ),
        ("TierPlus", "SUMX(Sales, Sales[AMOUNT] + RELATED(Tier[TIER]))"),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    let visuals = [
        table_visual(s, &["Category[FACTOR]", "[TierPlusByQty]", "[TierPlus]"]),
        table_visual(s, &["Tier[TIER]", "[TierPlusByQty]"]),
    ];
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let before = statements().len();
    let got = compare_paths(s, connector, &visuals);
    for d in &got {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(sales_path(d), "aggregate", "{d}");
    }
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    let on = format!(" ON {} = ", quote("QTY"));
    assert!(
        sent.iter()
            .any(|q| is_joined_group(q) && q.matches(" LEFT JOIN ").count() >= 2 && q.contains(&on)),
        "{on}\n{sent:#?}"
    );
}

/// Relationships activated by `USERELATIONSHIP` that filter both ways or are many-to-many (G10).
/// Code (the source's categories: CAT 1 and 3) is related to Sales on GRP (active) and on QTY
/// (inactive, both ways); Tag (the sales 1, 3 and 6: product 10 in GRP 1 and 2, product 20 in GRP
/// 3) on PK (inactive, many-to-many). Visuals by Code[CAT] of measures activating QTY, alone, beside
/// a measure of the active relationship, and so under a filter on Product[CAT] (category 1:
/// product 10), and by Tag[GRP] of measures activating PK (product 10 counted in two groups, the
/// sales of products 30, 40 and none in none) are answered from groups with the rows' values, Tag
/// read whole.
fn activated_both_and_many(s: &mut Session, connector: &str) {
    over_source(
        s,
        ("Code", "Category", "category"),
        None,
        &[("CAT", "int64"), ("FACTOR", "int64")],
    );
    derived(
        s,
        "Tag",
        "[ID] = 1 or [ID] = 3 or [ID] = 6",
        &[("PK", "int64"), ("GRP", "int64")],
    );
    for r in [
        json!({"from": "Sales[GRP]", "to": "Code[CAT]"}),
        json!({"from": "Sales[QTY]", "to": "Code[CAT]", "active": false, "cross_filter": "both"}),
        json!({"from": "Sales[PK]", "to": "Tag[PK]", "active": false, "to_cardinality": "many"}),
    ] {
        run(s, "relationship.add", r);
    }
    for (name, e) in [
        (
            "BothQty",
            "CALCULATE(SUM(Sales[AMOUNT]), USERELATIONSHIP(Sales[QTY], Code[CAT]))",
        ),
        (
            "BothQtyRows",
            "CALCULATE(COUNTROWS(Sales), USERELATIONSHIP(Code[CAT], Sales[QTY]))",
        ),
        ("BothTotal", "SUM(Sales[AMOUNT])"),
        (
            "TagAmount",
            "CALCULATE(SUM(Sales[AMOUNT]), USERELATIONSHIP(Sales[PK], Tag[PK]))",
        ),
        (
            "TagRows",
            "CALCULATE(COUNTROWS(Sales), USERELATIONSHIP(Tag[PK], Sales[PK]))",
        ),
        (
            "TagPrice",
            "CALCULATE(AVERAGE(Sales[PRICE]), USERELATIONSHIP(Sales[PK], Tag[PK]))",
        ),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": e}),
        );
    }
    let filtered = table_visual(s, &["Code[CAT]", "[BothQty]", "[BothTotal]"]);
    run(
        s,
        "visual.filter",
        json!({"page": "Main", "visual": filtered, "field": "Product[CAT]", "op": "=", "value": 1}),
    );
    let visuals = [
        table_visual(s, &["Code[CAT]", "[BothQty]", "[BothQtyRows]"]),
        table_visual(s, &["Code[CAT]", "[BothQty]", "[BothTotal]"]),
        filtered,
        table_visual(s, &["Tag[GRP]", "[TagAmount]", "[TagRows]", "[TagPrice]"]),
    ];
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let got = compare_paths(s, connector, &visuals);
    for d in &got {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(sales_path(d), "aggregate", "{d}");
    }
    // CAT 1 (QTY 1), CAT 3 (QTY 3) and the blank row; GRP 1, 2 and 3 of Tag
    assert_eq!(got[0]["rows"].as_array().unwrap().len(), 3, "{}", got[0]);
    assert_eq!(got[3]["rows"].as_array().unwrap().len(), 3, "{}", got[3]);
    assert_eq!(path_of(&got[3], "Tag"), "rows", "{}", got[3]);
}

/// A text key the source upper-cases otherwise than the model (G10). Word (the source's words:
/// `straße`, `STRASSE`, `strasse`, `İzmir`, `izmir`, `ızmir`, a blank, `Izmir` in GRP 2 and 3, `é`,
/// `É`) related on REGION to WordKey (its words 3, 8 and 10: `strasse`, `Izmir`, `É`). The model
/// relates `STRASSE` and `strasse` to `strasse`, `izmir` and `Izmir` to `Izmir`, `É` to `É`, and
/// nothing to `straße`, `İzmir`, `ızmir` or `é`, which a source upper-casing every letter
/// (`unicode`) meets with `strasse`, `Izmir` and `É`: there no join gives the model's answer, so
/// WordKey is read whole and Word grouped by REGION as stored (the note gives WordKey `path:
/// rows`); PostgreSQL's `UPPER` under `COLLATE "C"` (ASCII letters only) meets them as the model
/// does, so it joins upper-cased. Either way the visuals by WordKey[REGION], alone and with
/// Word[GRP], are answered from groups with the rows' values.
fn text_whole(s: &mut Session, connector: &str, unicode: bool) {
    over_source(
        s,
        ("Word", "Sales", "word"),
        None,
        &[("ID", "int64"), ("GRP", "int64"), ("REGION", "string")],
    );
    over_source(
        s,
        ("WordKey", "Sales", "word"),
        Some("[ID] = 3 or [ID] = 8 or [ID] = 10"),
        &[("REGION", "string"), ("ID", "int64")],
    );
    run(
        s,
        "relationship.add",
        json!({"from": "Word[REGION]", "to": "WordKey[REGION]"}),
    );
    for (name, e) in [
        ("WordRows", "COUNTROWS(Word)"),
        ("WordIds", "SUM(Word[ID])"),
        ("WordGrps", "DISTINCTCOUNT(Word[GRP])"),
    ] {
        run(
            s,
            "measure.add",
            json!({"table": "Word", "name": name, "expression": e}),
        );
    }
    let visuals = [
        table_visual(
            s,
            &[
                "WordKey[REGION]",
                "WordKey[ID]",
                "[WordRows]",
                "[WordIds]",
                "[WordGrps]",
            ],
        ),
        table_visual(s, &["WordKey[REGION]", "Word[GRP]", "[WordRows]", "[WordIds]"]),
    ];
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let got = compare_paths(s, connector, &visuals);
    for d in &got {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path_of(d, "Word"), "aggregate", "{d}");
        let key = if unicode { "rows" } else { "aggregate" };
        assert_eq!(path_of(d, "WordKey"), key, "{d}");
    }
    // `strasse`, `Izmir`, `É` and the blank row; `strasse` in GRP 1 and 2, `Izmir` in 2 and 3,
    // `É` in 1, the blank row in 1, 2 and 3
    assert_eq!(got[0]["rows"].as_array().unwrap().len(), 4, "{}", got[0]);
    assert_eq!(got[1]["rows"].as_array().unwrap().len(), 8, "{}", got[1]);
}

/// A text key of a collation BIcraft does not know (G10): the visual of [`text_spelt`]'s tables
/// reads the rows, its note naming the collation, and no grouped joined statement is sent.
fn text_unknown(s: &mut Session, connector: &str, statements: &dyn Fn() -> Vec<String>) {
    let v = spelt_visual(s);
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let before = statements().len();
    let d = data(s, &v);
    assert_eq!(d["status"], "ok", "{d}");
    assert_eq!(path(&d), "rows", "{d}");
    let why = d["direct_query"]["rows_because"].as_str().unwrap_or_default();
    assert!(why.contains("collation"), "{d}");
    // (the page's other visuals may be read meanwhile)
    let sent: Vec<String> = statements().into_iter().skip(before).collect();
    assert!(
        !sent
            .iter()
            .any(|q| is_joined_group(q) && join_conditions(q).iter().any(|c| c.contains("REGION"))),
        "{sent:#?}"
    );
}

/// Keys spelt several ways in ASCII with an `i` (G10): Word's ASCII words (`STRASSE`,
/// `strasse`, `izmir`, `Izmir` in GRP 2 and 3, a blank) related on REGION to WordI (its words 3
/// and 8: `strasse`, `Izmir`). The model relates `STRASSE` to `strasse` and `izmir` to `Izmir`,
/// which a source upper-casing `i` to `İ` (a Turkish collation) would not meet. The visuals by
/// WordI[REGION], alone and with Word[GRP], are answered from groups joined upper-cased, with
/// the rows' values.
fn text_ascii_i(s: &mut Session, connector: &str) {
    over_source(
        s,
        ("WordA", "Sales", "word"),
        Some("[ID] = 2 or [ID] = 3 or [ID] = 5 or [ID] = 7 or [ID] = 8 or [ID] = 11"),
        &[("ID", "int64"), ("GRP", "int64"), ("REGION", "string")],
    );
    over_source(
        s,
        ("WordI", "Sales", "word"),
        Some("[ID] = 3 or [ID] = 8"),
        &[("REGION", "string"), ("ID", "int64")],
    );
    run(
        s,
        "relationship.add",
        json!({"from": "WordA[REGION]", "to": "WordI[REGION]"}),
    );
    for (name, e) in [("ARows", "COUNTROWS(WordA)"), ("AIds", "SUM(WordA[ID])")] {
        run(
            s,
            "measure.add",
            json!({"table": "WordA", "name": name, "expression": e}),
        );
    }
    let visuals = [
        table_visual(s, &["WordI[REGION]", "[ARows]", "[AIds]"]),
        table_visual(s, &["WordI[REGION]", "WordA[GRP]", "[ARows]"]),
    ];
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let got = compare_paths(s, connector, &visuals);
    for d in &got {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path_of(d, "WordA"), "aggregate", "{d}");
        assert_eq!(path_of(d, "WordI"), "aggregate", "{d}");
    }
    // `strasse` (2 and 3), `Izmir` (5, 8 and 11) and the blank row (7)
    assert_eq!(got[0]["rows"].as_array().unwrap().len(), 3, "{}", got[0]);
    // `strasse` in GRP 1 and 2, `Izmir` in 3, 2 and 3, the blank row in 1
    assert_eq!(got[1]["rows"].as_array().unwrap().len(), 5, "{}", got[1]);
}

/// Keys in Japanese and Chinese (G10): Kanji (`東京`, `東京 `, `とうきょう`, `トウキョウ`, `ﾄｳｷｮｳ`,
/// `北京`, a blank, `上海` twice, `tokyo`) related on REGION to KanjiKey (its rows 1, 4, 6 and
/// 10: `東京`, `トウキョウ`, `北京`, `tokyo`). The model relates `東京 ` to `東京` and nothing to
/// the hiragana, the half-width katakana or `上海`, which a collation deaf to kana or width would
/// meet with `トウキョウ`. The visuals by KanjiKey[REGION], alone and with Kanji[GRP], are answered
/// from Kanji's groups with the rows' values.
fn text_cjk(s: &mut Session, connector: &str) {
    over_source(
        s,
        ("Kanji", "Sales", "kanji"),
        None,
        &[("ID", "int64"), ("GRP", "int64"), ("REGION", "string")],
    );
    over_source(
        s,
        ("KanjiKey", "Sales", "kanji"),
        Some("[ID] = 1 or [ID] = 4 or [ID] = 6 or [ID] = 10"),
        &[("REGION", "string"), ("ID", "int64")],
    );
    run(
        s,
        "relationship.add",
        json!({"from": "Kanji[REGION]", "to": "KanjiKey[REGION]"}),
    );
    for (name, e) in [("KRows", "COUNTROWS(Kanji)"), ("KIds", "SUM(Kanji[ID])")] {
        run(
            s,
            "measure.add",
            json!({"table": "Kanji", "name": name, "expression": e}),
        );
    }
    let visuals = [
        table_visual(s, &["KanjiKey[REGION]", "KanjiKey[ID]", "[KRows]", "[KIds]"]),
        table_visual(s, &["KanjiKey[REGION]", "Kanji[GRP]", "[KRows]"]),
    ];
    run(
        s,
        "view.set_direct_query",
        json!({"allow_connectors": [connector]}),
    );
    let got = compare_paths(s, connector, &visuals);
    for d in &got {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path_of(d, "Kanji"), "aggregate", "{d}");
    }
    // `東京`, `トウキョウ`, `北京`, `tokyo` and the blank row
    assert_eq!(got[0]["rows"].as_array().unwrap().len(), 5, "{}", got[0]);
}

/// The relationship to a dimension only `RELATED` reads filtering both ways is joined as one
/// filtering one way, with the same values (G10). Relationships a join does not follow
/// (many-to-many, inactive): the visual of a `RELATED` measure by group is not answered from
/// groups, its note says why, and no grouped joined query is sent.
fn hostile(s: &mut Session, visual: &str, joined: &dyn Fn() -> usize) {
    both_joined(s, visual, "Sales[PK]", "Product[PK]");
    for change in [
        json!({"cross_filter": "single", "to_cardinality": "many"}),
        json!({"to_cardinality": "one", "active": false}),
    ] {
        let mut p = json!({"from": "Sales[PK]", "to": "Product[PK]"});
        for (k, v) in change.as_object().unwrap() {
            p[k] = v.clone();
        }
        run(s, "relationship.set", p);
        let before = joined();
        let d = data(s, visual);
        assert_ne!(sales_path(&d), "aggregate", "{change}: {d}");
        // the note says why (`RELATED` across a many-to-many relationship is an error instead)
        if d["status"] == "ok" {
            let why = d["direct_query"]["rows_because"].as_str().unwrap_or_default();
            assert!(why.contains("RELATED"), "{change}: {d}");
        }
        assert_eq!(joined(), before, "{change}");
    }
}

/// With the relationship `from` → `to` filtering both ways, `visual` (answered from groups) is
/// still answered from groups, with the same values: the direction changes neither the `RELATED`
/// values nor the filters of a visual by the fact's own column.
fn both_joined(s: &mut Session, visual: &str, from: &str, to: &str) {
    // a change of the model: the visual is evaluated again
    run(
        s,
        "relationship.set",
        json!({"from": from, "to": to, "cross_filter": "single"}),
    );
    let single = data(s, visual);
    assert_eq!(sales_path(&single), "aggregate", "{single}");
    run(
        s,
        "relationship.set",
        json!({"from": from, "to": to, "cross_filter": "both"}),
    );
    let both = data(s, visual);
    assert_eq!(sales_path(&both), "aggregate", "{both}");
    assert!(same(&values(&single), &values(&both)), "{single}\n{both}");
}

/// Whether a statement is a grouped query with a join.
fn is_joined_group(q: &str) -> bool {
    q.contains(" LEFT JOIN ") && (q.contains(" GROUP BY ") || q.contains(" HAVING "))
}

/// A bound value as the fakes read it in a statement: a number as it is, a text quoted.
fn quoted(v: &str) -> String {
    if v.parse::<f64>().is_ok() {
        v.to_string()
    } else {
        format!("'{}'", v.replace('\'', "''"))
    }
}

/// Measures whose conditions compare Sales[REGION] with texts (DAX's comparison ignores case,
/// keeps accents, and the model drops trailing spaces): `=` matching `East`, `east` and `East `
/// but not `e` beside `é`; `<>` keeping the blank; a strict `IN`; `==` in an `||`; an order with
/// the column on the right.
const TEXT_CONDS: &[(&str, &str)] = &[
    (
        "East",
        "SUMX(FILTER(Sales, Sales[REGION] = \"east\"), Sales[QTY])",
    ),
    (
        "Plain",
        "SUMX(FILTER(Sales, Sales[REGION] = \"e\"), Sales[AMOUNT])",
    ),
    (
        "NotWest",
        "SUMX(Sales, IF(Sales[REGION] <> \"West\", Sales[QTY]))",
    ),
    (
        "InList",
        "COUNTX(FILTER(Sales, Sales[REGION] IN {\"é\", \"EAST\"}), Sales[ID])",
    ),
    (
        "Strict",
        "SUMX(FILTER(Sales, Sales[REGION] == \"WEST\" || Sales[QTY] > 4), Sales[PRICE])",
    ),
    (
        "After",
        "SUMX(FILTER(Sales, \"W\" <= Sales[REGION]), Sales[AMOUNT])",
    ),
];

/// Every visual of [`TEXT_CONDS`] reads the rows, and no grouped statement reads REGION: the
/// source does not compare the column's texts exactly.
fn text_kept(s: &Session, visuals: &[String], statements: &dyn Fn() -> Vec<String>) {
    for v in visuals {
        let d = data(s, v);
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(path(&d), "rows", "{d}");
    }
    let grouped: Vec<String> = statements()
        .into_iter()
        .filter(|q| q.contains("REGION") && q.contains(" GROUP BY "))
        .collect();
    assert!(grouped.is_empty(), "{grouped:#?}");
}

/// Measures of the visuals filtered on Sales[REGION].
const FILTERED: &[(&str, &str)] = &[("Units", "SUM(Sales[QTY])"), ("Rows", "COUNTROWS(Sales)")];

/// Two visuals of [`FILTERED`] filtered on Sales[REGION], whose values the model compares
/// ignoring case and keeping accents (trailing spaces dropped): by group under the list
/// `{"EAST"}` (the rows `East`, `east`, `East `) and as totals under `= "é"` (`é` and `É`, not
/// `e`). Their names.
fn region_filtered(s: &mut Session) -> Vec<String> {
    let by_group = json!([{"role": "Values", "field": "Sales[GRP]"}, {"role": "Values", "field": "[Units]"},
                          {"role": "Values", "field": "[Rows]"}]);
    let totals = json!([{"role": "Values", "field": "[Units]"}, {"role": "Values", "field": "[Rows]"}]);
    let mut names = Vec::new();
    for (fields, filter) in [
        (by_group, json!({"field": "Sales[REGION]", "in": ["EAST"]})),
        (totals, json!({"field": "Sales[REGION]", "op": "=", "value": "é"})),
    ] {
        let v = run(
            s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                   "height": 300, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        let mut f = filter;
        f["page"] = json!("Main");
        f["visual"] = json!(v);
        run(s, "visual.filter", f);
        names.push(v);
    }
    names
}

/// How Sales was read for an answer (the dimensions, read for the relationships, come first).
fn sales_path(d: &Value) -> &str {
    d["direct_query"]["tables"]
        .as_array()
        .and_then(|t| t.iter().find(|t| t["table"] == "Sales"))
        .and_then(|t| t["path"].as_str())
        .unwrap_or_default()
}

/// The rows of an answer as numbers (a blank as NaN), sorted.
fn numbers(d: &Value) -> Vec<Vec<f64>> {
    let mut rows: Vec<Vec<f64>> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            r.as_array()
                .unwrap()
                .iter()
                .map(|c| c.as_f64().unwrap_or(f64::NAN))
                .collect()
        })
        .collect();
    rows.sort_by(|a, b| a.partial_cmp(b).unwrap());
    rows
}

/// The values the model's comparison gives the visuals of [`region_filtered`]: group 1 (QTY 4
/// and a blank) and group 3 (QTY 5) under `{"EAST"}`, the rows 4 and 8 under `= "é"`.
fn region_values(answers: &[Value]) {
    assert_eq!(
        numbers(&answers[0]),
        [[1.0, 4.0, 2.0], [3.0, 5.0, 1.0]],
        "{}",
        answers[0]
    );
    assert_eq!(numbers(&answers[1]), [[4.0, 2.0]], "{}", answers[1]);
}

/// The visuals of [`region_filtered`] are answered from the source's groups under `WHERE
/// <collated REGION> IN (…)`, the list holding every source variant of the model's value
/// (`lists`: how many each filter sends, the source's distinct values under the binary
/// collation), with the rows' values.
fn region_sent(
    s: &mut Session,
    connector: &str,
    statements: &dyn Fn() -> Vec<String>,
    collated: &str,
    lists: [usize; 2],
) {
    let visuals = region_filtered(s);
    let grouped = compare_paths(s, connector, &visuals);
    for d in &grouped {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(sales_path(d), "aggregate", "{d}");
    }
    region_values(&grouped);
    let prefix = format!(" WHERE {collated} IN (");
    let sent: Vec<usize> = statements()
        .iter()
        .filter_map(|q| {
            let list = q.split_once(&prefix)?.1.split_once(')')?.0;
            Some(list.split(", ").count())
        })
        .collect();
    for n in lists {
        assert!(sent.contains(&n), "{n} values in {sent:?}\n{:#?}", statements());
    }
}

/// The visuals of [`region_filtered`] when the source's variants of the model's value cannot be
/// listed (more than a list holds, their ranges not exact in every order the source may use, or
/// the distinct values cannot be read): no list or range is sent on REGION, and the values are
/// the model's.
fn region_unlisted(s: &mut Session, statements: &dyn Fn() -> Vec<String>, collated: &str) {
    let visuals = region_filtered(s);
    let answers: Vec<Value> = visuals.iter().map(|v| data(s, v)).collect();
    for d in &answers {
        assert_eq!(d["status"], "ok", "{d}");
    }
    region_values(&answers);
    let sent: Vec<String> = statements()
        .into_iter()
        .filter(|q| q.contains(&format!(" WHERE {collated} IN (")) || q.contains(&format!("{collated} >= ")))
        .collect();
    assert!(sent.is_empty(), "{sent:#?}");
}

/// Measures whose conditions compare Sales[REGION] with texts when it also holds the generated
/// values ([`generated`]: 1 296 texts and their case variants, an empty text and spaces): `>`
/// keeping all but the 16 variants of `aaaa` and the blanks, sent as the values it drops; `<`
/// keeping the texts before `N` in DAX's order, sent as a few ranges of the source's order;
/// `<>` keeping the blank, sent as the values it drops as before.
const LONG_TEXTS: &[(&str, &str)] = &[
    (
        "Above",
        "SUMX(FILTER(Sales, Sales[REGION] > \"aaaa\"), Sales[QTY])",
    ),
    ("Before", "SUMX(FILTER(Sales, Sales[REGION] < \"N\"), Sales[QTY])"),
    (
        "NotEast",
        "SUMX(FILTER(Sales, Sales[REGION] <> \"East\"), Sales[QTY])",
    ),
];

/// A condition keeping the texts before `aaN` in DAX's order: the case variants of the first
/// three letters scatter them in the source's order, past the ranges a row expression holds. They are listed.
const SCATTERED: &[(&str, &str)] = &[(
    "Scattered",
    "SUMX(FILTER(Sales, Sales[REGION] < \"aaN\"), Sales[QTY])",
)];

/// How many values the first list sent on `collated` holds (`collated IN (…)`), in `statements`.
fn listed_on(statements: &[String], collated: &str) -> Option<usize> {
    statements.iter().find_map(|q| {
        let list = q.split_once(&format!("{collated} IN ("))?.1.split_once(')')?.0;
        Some(list.split(", ").count())
    })
}

/// The visuals of [`LONG_TEXTS`] take the grouped path with the rows' values; `Above` sends the
/// `dropped` values it drops (18, or 17 where padding makes the empty text and two spaces one),
/// `Before` the two runs of its dropped values in the source's order (`É` and `é` sort with `e`,
/// before `N`, in DAX's order, so they are kept; `on`: the column as the lists compare it and a
/// text literal), and the
/// visuals of `scattered` (a session of [`SCATTERED`]) too.
fn long_texts_sent(
    s: &mut Session,
    connector: &str,
    visuals: &[String],
    statements: &dyn Fn() -> Vec<String>,
    on: (&str, &dyn Fn(&str) -> String),
    dropped: usize,
    scattered: (&mut Session, &[String]),
) {
    let (collated, lit) = on;
    check(s, connector, visuals);
    let sent = statements();
    assert_eq!(listed_on(&sent, collated), Some(dropped), "{sent:#?}");
    for (lo, hi) in [("NAAA", "Zzzz"), ("nAAA", "zzzz")] {
        let range = format!("({collated} >= {} AND {collated} <= {})", lit(lo), lit(hi));
        assert!(sent.iter().any(|q| q.contains(&range)), "{range}\n{sent:#?}");
    }
    alone(scattered.0, connector, scattered.1);
}

/// Two visuals of [`FILTERED`] filtered on Sales[REGION] when it also holds the generated values
/// ([`generated`]): by group under `>= "aN"` (more than 1 000 values kept, 146 dropped, sent as
/// the 4 runs of the values it keeps) and as totals under `<> "East"` (keeping the blanks, sent as
/// the 3 values it drops), with the rows' values (`collated` the column as the filters compare
/// it, `lit` a text literal).
fn long_filters_sent(
    s: &mut Session,
    connector: &str,
    statements: &dyn Fn() -> Vec<String>,
    collated: &str,
    lit: &dyn Fn(&str) -> String,
) {
    let by_group = json!([{"role": "Values", "field": "Sales[GRP]"}, {"role": "Values", "field": "[Units]"},
                          {"role": "Values", "field": "[Rows]"}]);
    let totals = json!([{"role": "Values", "field": "[Units]"}, {"role": "Values", "field": "[Rows]"}]);
    let mut visuals = Vec::new();
    for (fields, filter) in [
        (
            by_group,
            json!({"field": "Sales[REGION]", "op": ">=", "value": "aN"}),
        ),
        (
            totals,
            json!({"field": "Sales[REGION]", "op": "<>", "value": "East"}),
        ),
    ] {
        let v = run(
            s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300,
                   "height": 300, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        let mut f = filter;
        f["page"] = json!("Main");
        f["visual"] = json!(v);
        run(s, "visual.filter", f);
        visuals.push(v);
    }
    for d in compare_paths(s, connector, &visuals) {
        assert_eq!(d["status"], "ok", "{d}");
        assert_eq!(sales_path(&d), "aggregate", "{d}");
    }
    let sent = statements();
    for want in [
        format!(
            "({collated} >= {} AND {collated} <= {})",
            lit("ANAA"),
            lit("AZzz")
        ),
        format!("({collated} >= {} AND {collated} <= {})", lit("anAA"), lit("é")),
        format!("{collated} <> {}", lit("east")),
    ] {
        assert!(sent.iter().any(|q| q.contains(&want)), "{want}\n{sent:#?}");
    }
}

/// Measures whose conditions compare `RELATED` text columns with texts: Product[REGION] one join
/// away (`east` and `East ` stored as one, `É`), Category[REGION] through Product (`é`, beside
/// the `e` of a category no product names), and Sales[REGION] in the same condition. Sales whose
/// product is missing or blank read a blank, which `<>` keeps.
const RELATED_TEXTS: &[(&str, &str)] = &[
    (
        "RelEast",
        "SUMX(FILTER(Sales, RELATED(Product[REGION]) = \"EAST\"), Sales[QTY])",
    ),
    (
        "RelAccent",
        "SUMX(FILTER(Sales, RELATED(Product[REGION]) = \"é\"), Sales[AMOUNT])",
    ),
    (
        "RelNot",
        "SUMX(Sales, IF(RELATED(Product[REGION]) <> \"east\", Sales[QTY]))",
    ),
    (
        "RelIn",
        "COUNTX(FILTER(Sales, RELATED(Product[REGION]) IN {\"É\", \"EAST\"}), Sales[ID])",
    ),
    (
        "RelChain",
        "SUMX(FILTER(Sales, \"É\" = RELATED(Category[REGION])), Sales[PRICE])",
    ),
    (
        "RelBoth",
        "SUMX(FILTER(Sales, RELATED(Product[REGION]) = \"east\" && Sales[REGION] <> \"West\"), \
         Sales[AMOUNT])",
    ),
];

/// Measures comparing two text columns with each other, which DAX compares ignoring case:
/// Sales[REGION] with Product[REGION] (`East`, `east` and `East ` equal to `east` and `East `,
/// `É` and `é` to `É`), Category[REGION] with Product[REGION] (`é` equal to `É`, `e` to
/// nothing); `=`, `<>`, `==`, each order, the columns on either side, under a `NOT`. A sale
/// without a product or a category reads a blank there, which equals a blank and is below every
/// text.
const TWO_TEXTS: &[(&str, &str)] = &[
    (
        "Same",
        "SUMX(FILTER(Sales, Sales[REGION] = RELATED(Product[REGION])), Sales[QTY])",
    ),
    (
        "Apart",
        "SUMX(Sales, IF(RELATED(Category[REGION]) <> RELATED(Product[REGION]), Sales[QTY]))",
    ),
    (
        "Below",
        "COUNTX(FILTER(Sales, RELATED(Category[REGION]) < RELATED(Product[REGION])), Sales[ID])",
    ),
    (
        "AtMost",
        "SUMX(FILTER(Sales, RELATED(Product[REGION]) <= RELATED(Category[REGION])), Sales[AMOUNT])",
    ),
    (
        "Above",
        "SUMX(FILTER(Sales, RELATED(Product[REGION]) > RELATED(Category[REGION])), Sales[PRICE])",
    ),
    (
        "AtLeast",
        "COUNTX(FILTER(Sales, RELATED(Category[REGION]) >= RELATED(Product[REGION])), Sales[ID])",
    ),
    (
        "Strict",
        "COUNTX(FILTER(Sales, RELATED(Category[REGION]) == RELATED(Product[REGION])), Sales[ID])",
    ),
    (
        "NotApart",
        "SUMX(FILTER(Sales, NOT(Sales[REGION] <> RELATED(Product[REGION]))), Sales[PRICE])",
    ),
];

/// Sales[REGION] compared with itself: ranks of eight values on both sides.
const TWO_TEXTS_ALIKE: &[(&str, &str)] = &[(
    "Itself",
    "COUNTX(FILTER(Sales, Sales[REGION] == Sales[REGION]), Sales[ID])",
)];

/// The visuals of [`TWO_TEXTS`] are answered from the source's groups with the rows' values, each
/// column's rank a `CASE` of its lists (`listed`, how the source writes a joined Product[REGION]
/// listed), and so are those of `alike`, a session of [`TWO_TEXTS_ALIKE`].
fn two_texts_sent(
    s: &mut Session,
    connector: &str,
    visuals: &[String],
    queries: &dyn Fn() -> Vec<String>,
    listed: &str,
    alike: (&mut Session, &[String]),
) {
    check(s, connector, visuals);
    let ranked: Vec<String> = queries()
        .into_iter()
        .filter(|q| q.contains(" THEN ") && q.contains(" ELSE ") && q.contains(listed))
        .collect();
    assert!(!ranked.is_empty(), "{listed}\n{:#?}", queries());
    check(alike.0, connector, alike.1);
}

/// The lists of [`RELATED_TEXTS`] in the statements `queries`, `on(alias)` writing a joined
/// column as the source compares it and `list(values)` a list: Product[REGION] (the first join's
/// `RELATED` column, `bicraft_dq_d0_v0`) with `east` and `East ` for `= "EAST"` and through `NOT`
/// for `<> "east"`, `É` alone for `= "é"`; Category[REGION] (the second join's,
/// `bicraft_dq_d1_v0`) with `é` alone, not `e`.
fn related_lists(
    queries: &[String],
    on: &dyn Fn(&str) -> String,
    ident: &dyn Fn(&str) -> String,
    list: &dyn Fn(&[&str]) -> String,
) {
    let product = on("bicraft_dq_d0_v0");
    let east = format!("{product} IN ({})", list(&["east", "East "]));
    for want in [
        east.clone(),
        format!("{product} IN ({})", list(&["É"])),
        format!("(NOT ({} IS NOT NULL AND {east}))", ident("bicraft_dq_d0_v0")),
        format!("{} IN ({})", on("bicraft_dq_d1_v0"), list(&["é"])),
    ] {
        assert!(queries.iter().any(|q| q.contains(&want)), "{want}\n{queries:#?}");
    }
}

pub(crate) mod postgres {
    use super::*;
    use bicraft_data::CellValue;
    use bicraft_postgres::fake::{self, Reply, Script};
    use bicraft_postgres::tls;
    use bicraft_postgres::types::oid;

    const USER: &str = "reader";
    const PASSWORD: &str = "fold-pg-s3cret";

    /// A column of a table given to a [`Source`]: its name, its type in the model, its values.
    pub(crate) type Given<'a> = (&'a str, &'a str, &'a [CellValue]);

    /// A statement a [`Source`] answered: the connection that sent it (each has its thread), its text, its rows.
    type Received = (std::thread::ThreadId, String, usize);

    /// A fake PostgreSQL server of the tables given to it, for the comparisons of random models.
    pub(crate) struct Source {
        server: fake::FakeServer,
        tables: Arc<std::sync::Mutex<Arc<Served>>>,
        asked: Arc<std::sync::Mutex<Vec<Received>>>,
        /// The network to it.
        pub(crate) network: fake::Network,
    }

    impl Source {
        pub(crate) fn start() -> Source {
            let tables: Arc<std::sync::Mutex<Arc<Served>>> = Arc::default();
            let held = Arc::clone(&tables);
            let asked: Arc<std::sync::Mutex<Vec<Received>>> = Arc::default();
            let told = Arc::clone(&asked);
            let answer = move |q: &str| {
                let now = Arc::clone(&held.lock().unwrap());
                if q == bicraft_postgres::sql::OBJECTS {
                    let names: Vec<[Option<&str>; 3]> = now
                        .tables
                        .keys()
                        .map(|n| [Some("public"), Some(n.as_str()), Some("r")])
                        .collect();
                    let rows: Vec<&[Option<&str>]> = names.iter().map(|r| &r[..]).collect();
                    let columns = [
                        ("nspname", oid::NAME),
                        ("relname", oid::NAME),
                        ("relkind", oid::TEXT),
                    ];
                    return Reply::rows(&columns, &rows);
                }
                SERVED.with(|s| *s.borrow_mut() = Some(now));
                let r = reply_in(&PG, q);
                SERVED.with(|s| *s.borrow_mut() = None);
                let rows = match &r {
                    Reply::Rows { rows, .. } => rows.len(),
                    _ => 0,
                };
                let by = std::thread::current().id();
                told.lock().unwrap().push((by, q.to_string(), rows));
                r
            };
            let script = Script::new(USER, PASSWORD, Arc::new(answer));
            let network = script.network.clone();
            Source {
                server: fake::start(script).unwrap(),
                tables,
                asked,
                network,
            }
        }

        /// The statements it answered since this was last asked, each with its number of rows.
        pub(crate) fn asked(&self) -> Vec<(String, usize)> {
            let asked = std::mem::take(&mut *self.asked.lock().unwrap());
            asked.into_iter().map(|(_, q, n)| (q, n)).collect()
        }

        /// [`Source::asked`], a statement described then run told once. Several connections are answered at once: what
        /// follows a statement is what follows it on its own.
        pub(crate) fn sent(&self) -> Vec<(String, usize)> {
            let mut asked = std::mem::take(&mut *self.asked.lock().unwrap());
            let mut last = std::collections::HashMap::new();
            asked.retain(|(by, q, n)| {
                let now = Some((q.clone(), *n));
                last.insert(*by, now.clone()) != Some(now)
            });
            asked.into_iter().map(|(_, q, n)| (q, n)).collect()
        }

        /// `host:port`.
        pub(crate) fn server(&self) -> String {
            self.server.server()
        }

        /// The tables it holds from now on, by name; `saturates`: see [`Served`].
        pub(crate) fn hold(&self, tables: &[(&str, Vec<Given<'_>>)], saturates: bool) {
            let cell = |v: &CellValue| match v {
                CellValue::Null => V::Null,
                CellValue::Int(n) => V::I(*n),
                CellValue::Real(x) => V::F(*x),
                CellValue::Decimal(n) => V::D(i128::from(*n)),
                CellValue::DateTime(x) => V::Day(x.floor() as i64),
                CellValue::Bool(b) => V::B(*b),
                CellValue::Text(t) => V::T(text_id(t)),
            };
            let ty = |t: &str| match t {
                "int64" => Ty::I,
                "double" => Ty::F,
                "decimal" => Ty::D,
                "dateTime" => Ty::Day,
                "boolean" => Ty::B,
                _ => Ty::T,
            };
            let tables = tables.iter().map(|(name, columns)| {
                let types = columns.iter().map(|(n, t, _)| (n.to_string(), ty(t)));
                let rows = columns.first().map_or(0, |c| c.2.len());
                let row = |r: usize| columns.iter().map(|c| (c.0.to_string(), cell(&c.2[r]))).collect();
                (name.to_string(), (types.collect(), (0..rows).map(row).collect()))
            });
            let tables = tables.collect();
            *self.tables.lock().unwrap() = Arc::new(Served { tables, saturates });
        }

        /// Lets `s` read it.
        pub(crate) fn allow(&self, s: &mut Session) {
            s.pg_settings = Some(crate::PgSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::PgSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "postgresql", "server": self.server(), "user": USER, "password": PASSWORD}),
            );
        }
    }

    /// The fake's answer in dialect `d`: 32-bit whole numbers are `integer` (`int4`) columns.
    fn reply(d: &'static Dialect) -> impl Fn(&str) -> Reply {
        move |q| reply_in(d, q)
    }

    fn reply_in(d: &Dialect, q: &str) -> Reply {
        if q == bicraft_postgres::sql::OBJECTS {
            return Reply::rows(
                &[
                    ("nspname", oid::NAME),
                    ("relname", oid::NAME),
                    ("relkind", oid::TEXT),
                ],
                &[
                    &[Some("public"), Some("category"), Some("r")],
                    &[Some("public"), Some("product"), Some("r")],
                    &[Some("public"), Some("sales"), Some("r")],
                    &[Some("public"), Some("segment"), Some("r")],
                    &[Some("public"), Some("word"), Some("r")],
                ],
            );
        }
        let (cols, out) = match answer(d, q) {
            Ok(a) => a,
            Err(e) => return Reply::Error("42601".into(), format!("the fake cannot run `{q}`: {e}")),
        };
        let cols: Vec<(&str, u32)> = cols
            .iter()
            .map(|(n, t, _)| {
                let o = match t {
                    Ty::I => oid::INT8,
                    Ty::N => oid::INT4,
                    Ty::F => oid::FLOAT8,
                    Ty::D => oid::NUMERIC,
                    Ty::T => oid::TEXT,
                    Ty::Day => oid::DATE,
                    Ty::B => oid::BOOL,
                };
                (n.as_str(), o)
            })
            .collect();
        // A server writes a boolean `t` or `f`.
        let text = |v: &Option<String>, ty: u32| match v.as_deref() {
            Some("true") if ty == oid::BOOL => Some("t".to_owned()),
            Some("false") if ty == oid::BOOL => Some("f".to_owned()),
            v => v.map(str::to_owned),
        };
        let out: Vec<Vec<Option<String>>> = out
            .iter()
            .map(|r| r.iter().zip(&cols).map(|(v, c)| text(v, c.1)).collect())
            .collect();
        let cells: Vec<Vec<Option<&str>>> = out
            .iter()
            .map(|r| r.iter().map(Option::as_deref).collect())
            .collect();
        let refs: Vec<&[Option<&str>]> = cells.iter().map(Vec::as_slice).collect();
        Reply::rows(&cols, &refs)
    }

    fn start(
        product_db: &str,
        d: &'static Dialect,
        measures: &[(&str, &str)],
    ) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        start_as(product_db, reply(d), measures)
    }

    fn start_as(
        product_db: &str,
        reply: impl Fn(&str) -> Reply + Send + Sync + 'static,
        measures: &[(&str, &str)],
    ) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(reply))).unwrap();
        let server = srv.server();
        let query = |t: &str, db: &str| {
            format!(
                "let\n    Source = PostgreSQL.Database(\"{server}\", \"{db}\"),\n    \
                 t = Source{{[Schema=\"public\",Item=\"{t}\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-postgres");
        let (s, visuals) = session(&dir, "postgresql", &query, product_db, measures, |s| {
            s.pg_settings = Some(crate::PgSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::PgSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "postgresql", "server": server, "user": USER, "password": PASSWORD}),
            );
        });
        (srv, dir, s, visuals)
    }

    /// A relationship on dates (G10): the source's 32-bit columns sent as `date` ones, days after
    /// 2000-01-01, Sales[PK] and Product[PK] dates of the model. The join is the source's, a
    /// visual by a column of Product, by its key and under a filter on it giving the rows'
    /// values; where they are time stamps each table is grouped or read on its own, and related here.
    #[test]
    fn postgresql_date_keys_are_joined_in_the_group_by() {
        for stamped in [false, true] {
            let path = "aggregate";
            let dates = move |q: &str| match reply_in(&PG_INT, q) {
                Reply::Rows {
                    mut columns,
                    mut rows,
                } => {
                    for (i, (name, ty)) in columns.iter_mut().enumerate() {
                        if *ty != oid::INT4 {
                            continue;
                        }
                        let stamp = stamped && *name == "PK";
                        *ty = if stamp { oid::TIMESTAMP } else { oid::DATE };
                        for v in rows.iter_mut().filter_map(|r| r.get_mut(i)).flatten() {
                            let day: i64 = v.parse().unwrap();
                            let (y, m, d) = bicraft_locale::calendar::civil_from_serial(36_526 + day);
                            *v = format!("{y:04}-{m:02}-{d:02}{}", if stamp { " 00:00:00" } else { "" });
                        }
                    }
                    Reply::Rows { columns, rows }
                }
                other => other,
            };
            let measures = [
                ("Paid", "SUM(Sales[AMOUNT])"),
                ("Mean", "DIVIDE([Paid], COUNTROWS(Sales))"),
                ("Share", "DIVIDE([Paid], CALCULATE([Paid], ALL(Product)))"),
            ];
            let (srv, _dir, mut s, _) = start_as("shop", dates, &measures);
            // (a small table is not worth it)
            s.direct_query.counted = stamped;
            for (table, columns) in [
                ("Sales", &["PK", "GRP", "QTY"][..]),
                ("Product", &["PK", "CAT"]),
                ("Category", &["CAT", "FACTOR", "SEG"]),
                ("Segment", &["SEG", "TIER"]),
            ] {
                for c in columns {
                    run(
                        &mut s,
                        "column.set",
                        json!({"table": table, "name": c, "data_type": "dateTime"}),
                    );
                }
            }
            let visuals: Vec<String> = [
                &["Product[REGION]", "[Paid]", "[Mean]"][..],
                &["Product[REGION]", "[Share]"],
                &["Product[PK]", "[Paid]"],
            ]
            .iter()
            .map(|f| table_visual(&mut s, f))
            .collect();
            run(
                &mut s,
                "view.set_direct_query",
                json!({"allow_connectors": ["postgresql"]}),
            );
            for d in compare_paths(&mut s, "postgresql", &visuals) {
                assert_eq!(d["status"], "ok", "{d}");
                assert_eq!(path_of(&d, "Sales"), path, "{d}");
            }
            let joined = srv
                .seen()
                .prepared
                .iter()
                .any(|q| q.contains(" LEFT JOIN ") && q.contains(" GROUP BY "));
            assert_eq!(joined, !stamped);
        }
    }

    /// A list of a live table's rows asks the source for the first ones and for how many there are: under filters on its columns
    /// and on those of a table it leads to, in no order or in that of a number. What the source cannot tell alone is read as
    /// before. The rows, their order and their number are those of the table read whole (G1114).
    #[test]
    fn first_rows_of_a_list_are_asked_of_the_source() {
        let (_srv, _dir, mut s, _) = start("shop", &PG, &[]);
        let (_srv2, _dir2, mut whole, _) = start("shop", &PG, &[]);
        s.direct_query.counted = true;
        whole.direct_query.rows_only = true;
        for (q, first) in [
            ("Sales", true),
            ("Sales ORDER BY Sales[ID] DESC", true),
            // (blanks before the numbers below zero)
            ("Sales ORDER BY Sales[AMOUNT]", true),
            ("Sales ORDER BY Sales[PRICE] DESC", true),
            (
                "CALCULATETABLE(Sales, Sales[QTY] > 1) ORDER BY Sales[QTY] DESC",
                true,
            ),
            (
                "CALCULATETABLE(Sales, FILTER(ALL(Sales[GRP]), Sales[GRP] >= 1 && Sales[GRP] < 3)) ORDER BY Sales[ID]",
                true,
            ),
            (
                "CALCULATETABLE(Sales, TREATAS({\"East\", \"e\"}, Sales[REGION]))",
                true,
            ),
            (
                "CALCULATETABLE(Sales, Product[CAT] = 1, Sales[ID] IN {1, 2, 3, 5, 7, 8})",
                true,
            ),
            ("CALCULATETABLE(Sales, Segment[SEG] = 7) ORDER BY Sales[ID]", true),
            (
                "CALCULATETABLE(Sales, Product[CAT] < 2, Product[CAT] > 0) ORDER BY Sales[ID]",
                true,
            ),
            (
                "CALCULATETABLE(Sales, FILTER(ALL(Sales[ID]), Sales[ID] < 7), Sales[ID] > 2)",
                true,
            ),
            // (rows that lead to no product, a text compared by `=`, an order of texts, a value of a measure)
            (
                "CALCULATETABLE(Sales, ISBLANK(Product[CAT])) ORDER BY Sales[ID]",
                false,
            ),
            (
                "CALCULATETABLE(Sales, Product[CAT] < 2) ORDER BY Sales[ID]",
                false,
            ),
            (
                "CALCULATETABLE(Sales, Sales[REGION] = \"East\") ORDER BY Sales[ID]",
                false,
            ),
            ("CALCULATETABLE(Sales, Sales[QTY] < 3) ORDER BY Sales[ID]", false),
            ("Sales ORDER BY Sales[REGION], Sales[ID]", false),
            (
                "CALCULATETABLE(Sales, FILTER(Sales, Sales[QTY] > 1)) ORDER BY Sales[ID]",
                false,
            ),
        ] {
            // (each from its source again: a table read whole answers what follows)
            for s in [&mut s, &mut whole] {
                run(
                    s,
                    "view.set_direct_query",
                    json!({"allow_connectors": ["postgresql"]}),
                );
            }
            s.direct_query.counted = true;
            whole.direct_query.rows_only = true;
            let p = json!({"query": format!("EVALUATE {q}"), "max_rows": 2});
            let got = run(&mut s, "dax.evaluate", p.clone());
            let want = run(&mut whole, "dax.evaluate", p);
            // (a text that the source holds under several spellings is the first of those read)
            let told = |d: &Value| d["results"].to_string().to_lowercase();
            assert_eq!(told(&got), told(&want), "{q}");
            let read = |d: &Value| {
                let tables = d["direct_query"]["tables"].as_array().unwrap();
                let sales = tables.iter().find(|t| t["table"] == "Sales").unwrap();
                sales["rows"].as_u64().unwrap()
            };
            assert_eq!(read(&want), 9, "{q}: {want}");
            assert_eq!(read(&got), if first { 2 } else { 9 }, "{q}: {got}");
        }
    }

    /// The first rows of a live visual exported come from the first groups, which its source orders and cuts: those before the last
    /// value sent, whose other groups may not have come. They are the rows of an export whose source sends every group. Values that
    /// read other rows, and an order that few values tell, have every group sent (G1114).
    #[test]
    fn an_export_asks_its_source_for_the_first_groups() {
        let measures = [
            ("Sum", "SUM(Sales[QTY])"),
            ("Mean", "DIVIDE(SUM(Sales[QTY]), COUNTROWS(Sales))"),
            (
                "Share",
                "DIVIDE(SUM(Sales[QTY]), CALCULATE(SUM(Sales[QTY]), ALL(Sales)))",
            ),
            ("Ids", "SUM(Sales[ID])"),
            ("Weight", "SUMX(Sales, Sales[ID] * Sales[QTY])"),
        ];
        let (srv, _dir, mut s, _) = start("shop", &PG_MANY, &measures);
        let (_srv2, _dir2, mut whole, _) = start("shop", &PG_MANY, &measures);
        whole.direct_query.rows_only = true;
        let under = json!({"field": "Sales[ID]", "op": ">", "value": 4});
        for (fields, sort, filter, cut) in [
            (
                &["Sales[ID]", "Sales[GRP]", "[Sum]"][..],
                ("Sales[ID]", "asc"),
                None,
                true,
            ),
            (
                &["Sales[GRP]", "Sales[ID]", "[Mean]"],
                ("Sales[ID]", "desc"),
                None,
                true,
            ),
            (
                &["Product[CAT]", "Sales[ID]", "[Sum]"],
                ("Sales[ID]", "asc"),
                Some(&under),
                true,
            ),
            (&["Sales[ID]", "[Share]"], ("Sales[ID]", "asc"), None, false),
            (
                &["Sales[ID]", "Sales[GRP]", "[Sum]"],
                ("Sales[GRP]", "asc"),
                None,
                false,
            ),
            // (few values, the smallest first, a value of two aggregates)
            (&["Sales[ID]", "[Sum]"], ("[Sum]", "desc"), None, false),
            (&["Sales[ID]", "[Ids]"], ("[Ids]", "asc"), None, false),
            (&["Sales[ID]", "[Mean]"], ("[Mean]", "desc"), None, false),
            // (the largest first)
            (&["Sales[ID]", "[Ids]", "[Sum]"], ("[Ids]", "desc"), None, true),
            (
                &["Product[CAT]", "Sales[ID]", "[Weight]"],
                ("[Weight]", "desc"),
                Some(&under),
                true,
            ),
        ] {
            let mut told = Vec::new();
            let from = srv.seen().prepared.len();
            for s in [&mut s, &mut whole] {
                run(
                    s,
                    "view.set_direct_query",
                    json!({"allow_connectors": ["postgresql"]}),
                );
                let v = table_visual(s, fields);
                let p = json!({"page": "Main", "visual": v, "field": sort.0, "direction": sort.1});
                run(s, "visual.set_sort", p);
                if let Some(f) = filter {
                    let mut f = f.clone();
                    f["page"] = json!("Main");
                    f["visual"] = json!(v);
                    run(s, "visual.filter", f);
                }
                let report = s.report.as_ref().unwrap();
                let holds = |p: &&bicraft_report::Page| p.visuals.iter().any(|x| x.name == v);
                let page = report.pages.iter().find(holds).unwrap();
                let visual = page.visuals.iter().find(|x| x.name == v).unwrap();
                let d = crate::preview::export_rows(s, report, page, visual, false, 7);
                assert_eq!(d["status"], "ok", "{fields:?}: {d}");
                told.push(d["rows"].clone());
                assert_eq!(
                    (&d["truncated"], d["rows"].as_array().unwrap().len()),
                    (&json!(true), 7)
                );
                run(s, "visual.remove", json!({"page": "Main", "visual": v}));
            }
            assert_eq!(told[0], told[1], "{fields:?} by {sort:?}");
            let sent = srv.seen().prepared.split_off(from);
            let of_groups = sent
                .iter()
                .filter(|q| q.contains("bicraft_groups") && q.contains(" LIMIT "));
            assert_eq!(of_groups.count() > 0, cut, "{fields:?} by {sort:?}: {sent:#?}");
        }
    }

    #[test]
    fn postgresql_partitions_are_read_in_one_union_all() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, MEASURES);
        partitioned(
            &mut s,
            "postgresql",
            &visuals,
            &|| srv.seen().prepared,
            "\"sales\"",
        );
    }

    /// A Dual table read alone (no DirectQuery table in the visual): with no imported rows
    /// stored, from its source, as Desktop does on a cache miss; once a refresh has stored them,
    /// from those rows, with no statement on it sent, as Desktop does on a cache hit.
    #[test]
    fn postgresql_a_dual_table_read_alone_is_read_from_its_source_until_it_has_imported_rows() {
        let (srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        run(
            &mut s,
            "table.set_storage_mode",
            json!({"table": "Product", "mode": "dual"}),
        );
        run(
            &mut s,
            "measure.add",
            json!({"table": "Product", "name": "Total weight", "expression": "SUM(Product[WEIGHT])"}),
        );
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 400, "width": 300, "height": 300,
                   "fields": [{"role": "Values", "field": "Product[CAT]"}, {"role": "Values", "field": "[Total weight]"}]}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string();
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["postgresql"]}),
        );
        let live = data(&s, &v);
        assert_eq!(live["status"], "ok", "{live}");
        // categories 1 and 2
        assert_eq!(live["rows"].as_array().unwrap().len(), 2, "{live}");
        assert_eq!(live["direct_query"]["tables"][0]["table"], "Product", "{live}");
        run(
            &mut s,
            "model.refresh",
            json!({"allow_connectors": ["postgresql"]}),
        );
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["postgresql"]}),
        );
        let before = srv.seen().prepared.len();
        let cached = data(&s, &v);
        assert_eq!(cached["status"], "ok", "{cached}");
        // the fact's keys are still read (whether Product has a blank row), Product no longer;
        // the page's other visuals join it with the DirectQuery fact, at the source (Dual)
        let tables = cached["direct_query"]["tables"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        assert!(tables.iter().all(|t| t["table"] != "Product"), "{cached}");
        let sent = srv.seen().prepared;
        let reads_product = |q: &String| {
            q.contains("FROM \"public\".\"product\"")
                && !["LIMIT 0", "COUNT(", "GROUP BY", "JOIN"]
                    .iter()
                    .any(|w| q.contains(w))
        };
        assert!(sent[..before].iter().any(reads_product), "{sent:#?}");
        assert!(!sent[before..].iter().any(reads_product), "{sent:#?}");
        assert!(same(&values(&live), &values(&cached)), "{live}\n{cached}");
    }

    #[test]
    fn postgresql_snowflaked_dimensions_are_joined_in_the_group_by() {
        let (srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        snowflaked(&mut s, "postgresql", &|| srv.seen().prepared);
    }

    #[test]
    fn postgresql_measures_activating_an_inactive_relationship_are_joined_on_it() {
        let (srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        activated(&mut s, "postgresql", &|| srv.seen().prepared, &|n| {
            format!("\"{n}\"")
        });
    }

    /// `text` columns compare exactly: Zone is joined on them as they are.
    #[test]
    fn postgresql_text_keys_are_joined_where_each_value_is_spelt_one_way() {
        let (srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        text_keyed(
            &mut s,
            "postgresql",
            &|| srv.seen().prepared,
            ("\"REGION\" = \"bicraft_join", "\""),
        );
    }

    /// Keys spelt several ways in ASCII: joined on `UPPER(RTRIM(…) COLLATE "C")` of both sides.
    #[test]
    fn postgresql_text_keys_spelt_several_ways_are_joined_upper_cased() {
        let (srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        text_spelt(
            &mut s,
            "postgresql",
            &|| srv.seen().prepared,
            "UPPER(RTRIM(\"REGION\") COLLATE \"C\") = \"bicraft_join",
        );
    }

    /// Keys spelt several ways beside values outside ASCII: joined where the source's own
    /// upper-casing, read back, meets the keys the model relates.
    #[test]
    fn postgresql_text_keys_beyond_ascii_are_joined_where_the_source_upper_cases_as_the_model() {
        let (srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        text_beyond_ascii(&mut s, "postgresql", &|| srv.seen().prepared, false);
    }

    /// A snowflake beside another pass, and in the pass of an activated relationship (G10).
    #[test]
    fn postgresql_snowflakes_beside_another_pass_are_joined_in_the_group_by() {
        let (srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        snowflake_beside_pass(&mut s, "postgresql", &|| srv.seen().prepared, &|n| {
            format!("\"{n}\"")
        });
    }

    /// A `RELATED` through a middle table in the pass of an activated relationship (G204).
    #[test]
    fn postgresql_related_through_a_middle_table_in_an_activated_pass_is_joined() {
        let (srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        related_through_middle_in_pass(&mut s, "postgresql", &|| srv.seen().prepared, &|n| {
            format!("\"{n}\"")
        });
    }

    /// Relationships activated by `USERELATIONSHIP` that filter both ways or are many-to-many (G10).
    #[test]
    fn postgresql_activated_relationships_filtering_both_ways_or_many_to_many_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        activated_both_and_many(&mut s, "postgresql");
    }

    /// A text key the source upper-cases otherwise than the model: the dimension read whole (G10).
    #[test]
    fn postgresql_text_keys_upper_cased_otherwise_than_the_model_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        text_whole(&mut s, "postgresql", false);
    }

    /// Measures made of several aggregates (G10).
    #[test]
    fn postgresql_measures_made_of_several_aggregates_are_answered_from_groups() {
        let (srv, _dir, mut s, _) = start("shop", &PG, COMPOSED);
        composed(&mut s, "postgresql", &|| srv.seen().prepared);
    }

    #[test]
    fn postgresql_filters_on_values_are_applied_to_the_groups_at_the_source() {
        let (srv, _dir, mut s, _) = start("shop", &PG, COMPOSED);
        on_values(&mut s, "postgresql", &|| srv.seen().prepared, true);
    }

    #[test]
    fn postgresql_measures_of_two_facts_are_answered_from_the_groups_of_each() {
        let (_srv, _dir, mut s, _) = start("shop", &PG, COMPOSED);
        two_facts(&mut s, "postgresql");
    }

    #[test]
    fn postgresql_a_top_n_tied_past_the_values_asked_for_is_evaluated_here() {
        let (_srv, _dir, mut s, _) = start("shop", &PG_MANY, COMPOSED);
        long_ties(&mut s, "postgresql");
    }

    /// The distinct count of a field is the source's own, as that of a measure.
    #[test]
    fn postgresql_distinct_counts_of_a_field_and_of_a_measure_are_the_source_s() {
        for count in ["[Kinds]", "Count(Sales[QTY])"] {
            let (_srv, _dir, mut s, _) = start("shop", &PG, &[("Kinds", "DISTINCTCOUNT(Sales[QTY])")]);
            let v = table_visual(&mut s, &["Sales[GRP]", count, "Sum(Sales[AMOUNT])"]);
            let want = compare_paths(&mut s, "postgresql", std::slice::from_ref(&v)).remove(0);
            s.direct_query.counted = true;
            run(
                &mut s,
                "view.set_direct_query",
                json!({"allow_connectors": ["postgresql"]}),
            );
            let d = data(&s, &v);
            assert_eq!(
                (&d["rows"], &d["totals"], &d["columns"]),
                (&want["rows"], &want["totals"], &want["columns"]),
                "{count}"
            );
            assert_eq!(path_of(&d, "Sales"), "aggregate", "{count} {d}");
            let sales = d["direct_query"]["tables"].as_array().unwrap();
            let sales = sales.iter().find(|t| t["table"] == "Sales").unwrap();
            let ran: Vec<&str> = sales["queries"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let counted = |q: &str| q.contains("COUNT(*) AS \"bicraft_dq_count\"");
            // by group, and the total
            for by in [true, false] {
                let one = |q: &&str| counted(q) && q.contains("\"GRP\"") == by;
                assert!(ran.iter().any(one), "{count} {ran:#?}");
            }
        }
    }

    #[test]
    fn postgresql_one_statement_is_read_by_the_names_each_visual_gives_its_columns() {
        let (_srv, _dir, mut s, _) = start(
            "shop",
            &PG,
            &[
                ("Quantity", "SUM(Sales[QTY])"),
                ("Kept", "COUNTROWS(FILTER(Sales, Sales[QTY] >= 3))"),
            ],
        );
        one_statement_two_names(&mut s, "postgresql");
    }

    /// A relationship filtering both ways: joined for a filter on the fact, the rows for one on
    /// the dimension.
    #[test]
    fn postgresql_relationships_filtering_both_ways_are_joined_for_filters_on_the_fact() {
        let (srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        both_ways(&mut s, "postgresql", &|| srv.seen().prepared);
    }

    /// A many-to-many relationship: the fact grouped by its key, the dimension read whole.
    #[test]
    fn postgresql_many_to_many_relationships_are_answered_from_groups() {
        let (srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        many_to_many(&mut s, "postgresql", &|| srv.seen().prepared);
    }

    /// Many-to-many relationships in snowflakes and beside another pass: read whole.
    #[test]
    fn postgresql_many_to_many_relationships_in_snowflakes_and_beside_passes_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        many_to_many_chained(&mut s, "postgresql");
    }

    /// A fact column joined to one dimension and grouped for a many-to-many one: both read whole.
    #[test]
    fn postgresql_a_column_joined_and_grouped_for_a_many_to_many_dimension_is_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start("shop", &PG, MEASURES);
        joined_and_many(&mut s, "postgresql");
    }

    #[test]
    fn postgresql_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, MEASURES);
        check(&mut s, "postgresql", &visuals);
        let queries = srv.seen().prepared;
        for want in [
            // a sum keeps DAX's blanks
            "SUM(CASE WHEN CAST(\"QTY\" AS double precision) IS NULL AND CAST(\"PRICE\" AS double precision) \
             IS NULL THEN NULL ELSE COALESCE(CAST(\"QTY\" AS double precision), 0) + \
             COALESCE(CAST(\"PRICE\" AS double precision), 0) END) AS ",
            // a Currency by a whole number of the joined dimension, exact
            "SUM(CAST(\"QTY\" AS bigint) * \"bicraft_dq_d0_v0\") AS ",
            // a filter's comparisons count a blank as 0
            "COUNT(CASE WHEN COALESCE(CAST(\"QTY\" AS bigint), CAST(0 AS bigint)) < CAST(5 AS bigint) \
             THEN CAST(\"PRICE\" AS double precision) END) AS ",
            // `IN` matches a blank with nothing
            "(COALESCE(CAST(\"QTY\" AS bigint), CAST(0 AS bigint)) >= CAST(2 AS bigint) AND \
             CAST(\"GRP\" AS bigint) IN (1, 3))",
            "\"CAT\" AS \"bicraft_dq_d0_v2\" FROM \"public\".\"product\" WHERE \"PK\" IS NOT NULL) AS \"bicraft_join0\" \
             ON \"PK\" = \"bicraft_join0_key0\"",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        // by group, the dimension only `RELATED` reads is not a group key
        assert!(
            queries
                .iter()
                .any(|q| is_joined_group(q) && q.ends_with(" GROUP BY \"GRP\"")),
            "{queries:#?}"
        );
        let count = || srv.seen().prepared.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }

    /// Over `integer` columns, measures past 2^31 (a product of two columns in a condition among
    /// them) are answered by the grouped query: no part of a row expression, conditions
    /// included, is computed in `integer`.
    #[test]
    fn postgresql_integer_columns_past_2_31_are_sent_in_the_group_by() {
        let mut measures = all_measures();
        measures.push((
            "PairIf",
            "COUNTX(FILTER(Sales, Sales[QTY] * Sales[GRP] * 1000000000 > 3000000000), Sales[ID])",
        ));
        let (srv, _dir, mut s, visuals) = start("shop", &PG_INT, &measures);
        check(&mut s, "postgresql", &visuals);
        let queries = srv.seen().prepared;
        let want = "COUNT(CASE WHEN COALESCE(CAST(\"QTY\" AS bigint) * CAST(\"GRP\" AS bigint) * \
                    CAST(1000000000 AS bigint), CAST(0 AS bigint)) > CAST(3000000000 AS bigint) \
                    THEN CAST(\"ID\" AS bigint) END) AS ";
        assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
    }

    #[test]
    fn postgresql_iterators_of_conditions_ifs_and_divisions_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, MORE);
        check(&mut s, "postgresql", &visuals);
        let queries = srv.seen().prepared;
        for want in WANT_PG {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
    }

    #[test]
    fn postgresql_divisions_by_columns_and_currency_arithmetic_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, DIVS);
        check(&mut s, "postgresql", &visuals);
        sent_divs(&srv.seen().prepared, UNITS_PG);
    }

    #[test]
    fn postgresql_iterators_mixing_currency_with_other_kinds_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, MIXES);
        check(&mut s, "postgresql", &visuals);
        sent_mixes(&srv.seen().prepared, UNITS_PG);
    }

    /// Each of [`GUARDED`] sends the grouped query, whose count of the rows the source would not
    /// compute as DAX does takes every visual to the rows.
    #[test]
    fn postgresql_rows_the_source_would_not_compute_as_dax_take_the_visual_to_the_rows() {
        let mut folded = Vec::new();
        for m in GUARDED {
            let (srv, _dir, s, visuals) = start("shop", &PG, &[*m]);
            for v in &visuals {
                let d = data(&s, v);
                // (a Currency divided by a quantity of 0 is DAX's error, found in the rows)
                if m.0 == "CurInf" {
                    assert_eq!(d["error"]["why"], "division by zero", "{d}");
                } else if path(&d) != "rows" {
                    folded.push((m.0, path(&d).to_string()));
                }
            }
            let queries = srv.seen().prepared;
            assert!(
                queries
                    .iter()
                    .any(|q| q.contains(" GROUP BY ") && q.contains("COUNT(CASE WHEN ")),
                "{m:?}: {queries:#?}"
            );
        }
        assert!(folded.is_empty(), "{folded:?}");
    }

    /// Each of [`KEPT`] reads the rows, with their values.
    #[test]
    fn postgresql_iterators_the_source_would_not_compute_as_dax_read_the_rows() {
        let mut folded = Vec::new();
        for m in KEPT {
            let (_srv, _dir, s, visuals) = start("shop", &PG, &[*m]);
            for v in &visuals {
                let d = data(&s, v);
                assert_eq!(d["status"], "ok", "{m:?}: {d}");
                if path(&d) != "rows" {
                    folded.push((m.0, path(&d).to_string()));
                }
            }
        }
        assert!(folded.is_empty(), "{folded:?}");
    }

    #[test]
    fn postgresql_related_columns_through_two_relationships_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, HOPS);
        check(&mut s, "postgresql", &visuals);
        second_joins(&srv.seen().prepared, '"', '"');
        let count = || srv.seen().prepared.iter().filter(|q| is_joined_group(q)).count();
        hostile_hops(&mut s, &visuals[0], &count);
    }

    #[test]
    fn postgresql_related_columns_through_three_relationships_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, HOPS3);
        check(&mut s, "postgresql", &visuals);
        third_joins(&srv.seen().prepared, '"', '"');
        let (srv, _dir, mut s, visuals) = start("shop", &PG, &HOPS3[..1]);
        let count = || srv.seen().prepared.iter().filter(|q| is_joined_group(q)).count();
        hostile_hops3(&mut s, &visuals[0], &count);
    }

    #[test]
    fn postgresql_rows_divided_by_a_blank_or_0_are_counted_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, INFINITE);
        check(&mut s, "postgresql", &visuals);
        sent_signs(
            &srv.seen().prepared,
            "CAST(\"PRICE\" AS double precision)",
            "CAST(0 AS bigint)",
        );
        for m in INFINITE {
            let (_srv, _dir, mut s, visuals) = start("shop", &PG, &[*m]);
            alone(&mut s, "postgresql", &visuals);
        }
    }

    /// Text conditions are sent as lists of the source's values the evaluator's comparison
    /// keeps, compared byte for byte: case variants and a trailing space listed, `é` apart
    /// from `e`, the blank kept by `<>` through a `NOT`.
    #[test]
    fn postgresql_iterators_of_text_conditions_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, TEXT_CONDS);
        check(&mut s, "postgresql", &visuals);
        let queries = srv.seen().prepared;
        for want in [
            "\"REGION\" COLLATE \"C\" IN ('East', 'east', 'East ')",
            "\"REGION\" COLLATE \"C\" IN ('e')",
            "(NOT (\"REGION\" IS NOT NULL AND \"REGION\" COLLATE \"C\" IN ('West', 'west')))",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
    }

    /// Text conditions on `RELATED` columns, one join away and through a second one, are sent as
    /// lists of the dimension's values on the joined column under `COLLATE "C"`, with the rows'
    /// values; a relationship the join does not follow, or an ambiguous path, reads the rows.
    #[test]
    fn postgresql_related_text_conditions_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, RELATED_TEXTS);
        check(&mut s, "postgresql", &visuals);
        related_lists(
            &srv.seen().prepared,
            &|c| format!("\"{c}\" COLLATE \"C\""),
            &|c| format!("\"{c}\""),
            &|v| v.iter().map(|t| format!("'{t}'")).collect::<Vec<_>>().join(", "),
        );
        let count = || srv.seen().prepared.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
        let (srv, _dir, mut s, visuals) = start("shop", &PG, &RELATED_TEXTS[4..5]);
        let count = || srv.seen().prepared.iter().filter(|q| is_joined_group(q)).count();
        hostile_hops(&mut s, &visuals[0], &count);
    }

    /// Two text columns compared with each other are sent as a comparison of their ranks, each
    /// a `CASE` of lists under `COLLATE "C"`, with the rows' values (case variants equal, blanks
    /// equal and below every text); past the cap of nodes they read the rows.
    #[test]
    fn postgresql_two_text_columns_compared_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG, TWO_TEXTS);
        let (_kept, _kept_dir, mut kept, past) = start("shop", &PG, TWO_TEXTS_ALIKE);
        two_texts_sent(
            &mut s,
            "postgresql",
            &visuals,
            &|| srv.seen().prepared,
            "\"bicraft_dq_d0_v0\" COLLATE \"C\" IN (",
            (&mut kept, &past),
        );
    }

    /// PostgreSQL with Sales holding the generated REGION values ([`generated`]).
    const PG_MANY: Dialect = Dialect { many: true, ..PG };

    /// A text literal as the PostgreSQL connector writes one without a backslash.
    fn pg_text(t: &str) -> String {
        format!("'{t}'")
    }

    /// Text conditions over more than 1 000 distinct values are sent as the values they drop
    /// and as ranges under `COLLATE "C"`; scattered ones read the rows.
    #[test]
    fn postgresql_text_conditions_past_a_list_are_sent_as_the_values_dropped_or_as_ranges() {
        let (srv, _dir, mut s, visuals) = start("shop", &PG_MANY, LONG_TEXTS);
        let (_kept, _kept_dir, mut kept, past) = start("shop", &PG_MANY, SCATTERED);
        long_texts_sent(
            &mut s,
            "postgresql",
            &visuals,
            &|| srv.seen().prepared,
            ("\"REGION\" COLLATE \"C\"", &pg_text),
            18,
            (&mut kept, &past),
        );
    }

    /// Visual filters keeping more than 1 000 values, or the blanks, are sent as ranges and as
    /// the values they drop.
    #[test]
    fn postgresql_visual_text_filters_past_a_list_are_sent_as_ranges_or_the_values_dropped() {
        let (srv, _dir, mut s, _) = start("shop", &PG_MANY, FILTERED);
        long_filters_sent(
            &mut s,
            "postgresql",
            &|| srv.seen().prepared,
            "\"REGION\" COLLATE \"C\"",
            &pg_text,
        );
    }

    /// The relationship between tables of two databases is limited: the products are listed with their sales, those of no
    /// product under none, and `RELATED` says that it does not follow it.
    #[test]
    fn postgresql_related_columns_of_another_connection_are_not_joined() {
        let (srv, _dir, mut s, visuals) = start("other", &PG, MEASURES);
        let d = data(&s, &visuals[0]);
        assert_eq!(d["status"], "error", "{d}");
        assert!(
            d["reason"].to_string().contains("the relationship is limited"),
            "{d}"
        );
        let by_product = table_visual(&mut s, &["Product[PK]", "Sum(Sales[QTY])"]);
        let d = data(&s, &by_product);
        assert_eq!(d["status"], "ok", "{d}");
        assert!(
            d["rows"].as_array().unwrap().iter().all(|r| !r[0].is_null()),
            "{d}"
        );
        assert!(srv.seen().prepared.iter().all(|q| !is_joined_group(q)));
    }

    /// The fake in its Vertica mode: Vertica's catalog listing, then the answers of dialect `d`
    /// (Vertica's default collation compares texts byte for byte, as `Coll::Exact` does).
    fn vertica_reply(d: &'static Dialect) -> impl Fn(&str) -> Reply {
        move |q| {
            if q == bicraft_postgres::sql::VERTICA_OBJECTS {
                let rows: Vec<[Option<&str>; 3]> = ["category", "product", "sales", "segment"]
                    .iter()
                    .map(|t| [Some("public"), Some(*t), Some("TABLE")])
                    .collect();
                let refs: Vec<&[Option<&str>]> = rows.iter().map(|r| &r[..]).collect();
                return Reply::rows(
                    &[
                        ("table_schema", oid::VARCHAR),
                        ("table_name", oid::VARCHAR),
                        ("?column?", oid::VARCHAR),
                    ],
                    &refs,
                );
            }
            reply_in(d, q)
        }
    }

    fn start_vertica(measures: &[(&str, &str)]) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        let srv = fake::start(Script {
            method: fake::Method::Sha512,
            vertica: true,
            ..Script::new(USER, PASSWORD, Arc::new(vertica_reply(&PG)))
        })
        .unwrap();
        let server = srv.server();
        let query = |t: &str, db: &str| {
            format!(
                "let\n    Source = Vertica.Database(\"{server}\", \"{db}\"),\n    \
                 s = Source{{[Name=\"public\",Kind=\"Schema\"]}}[Data],\n    \
                 t = s{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-vertica");
        let (s, visuals) = session(&dir, "vertica", &query, "shop", measures, |s| {
            s.pg_settings = Some(crate::PgSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::PgSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "vertica", "server": server, "user": USER, "password": PASSWORD}),
            );
        });
        (srv, dir, s, visuals)
    }

    /// Vertica's grouped queries (simple queries, values written in the statement) answer every
    /// visual with the rows' values: sums, `RELATED` columns through a join, filters, and text
    /// conditions as lists of the source's values compared without a `COLLATE`.
    #[test]
    fn vertica_iterators_related_columns_and_text_conditions_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start_vertica(MEASURES);
        check(&mut s, "vertica", &visuals);
        let queries = srv.seen().queries;
        for want in [
            "SUM(CAST(\"QTY\" AS bigint) * \"bicraft_dq_d0_v0\") AS ",
            "FROM \"public\".\"product\" WHERE \"PK\" IS NOT NULL) AS \"bicraft_join0\"",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        assert!(srv.seen().prepared.is_empty());
        let count = || srv.seen().queries.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);

        let (srv, _dir, mut s, visuals) = start_vertica(TEXT_CONDS);
        check(&mut s, "vertica", &visuals);
        let queries = srv.seen().queries;
        for want in [
            "\"REGION\" IN ('East', 'east', 'East ')",
            "(NOT (\"REGION\" IS NOT NULL AND \"REGION\" IN ('West', 'west')))",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        assert!(queries.iter().all(|q| !q.contains("COLLATE")), "{queries:#?}");
    }
}

mod clickhouse {
    use super::*;
    use bicraft_clickhouse::fake::{self, Reply, Script};

    const USER: &str = "reader";
    const PASSWORD: &str = "fold-ch-s3cret";

    /// ClickHouse's names in backticks; its `String` compares byte for byte (`Coll::Exact`); its
    /// `0.0001` is a double that no decimal meets in arithmetic, and its function names are
    /// case-sensitive (`clickhouse`).
    const CH: Dialect = Dialect {
        open: '`',
        close: '`',
        narrow: None,
        region: Coll::Exact,
        pad: false,
        bare: false,
        many: false,
        clickhouse: true,
        charset: None,
    };

    /// The fake's answer: the databases, the tables of `shop`, then the answers of [`CH`], every
    /// value as JSON text (64-bit integers and decimals are quoted by the real server too).
    fn reply(q: &str) -> Reply {
        if q == bicraft_clickhouse::sql::DATABASES {
            return Reply::rows(&[("name", "String")], &[vec![json!("shop")]]);
        }
        if q.starts_with("SELECT name, engine FROM system.tables WHERE database = 'shop'") {
            let rows: Vec<Vec<Value>> = ["category", "product", "sales", "segment"]
                .iter()
                .map(|t| vec![json!(t), json!("MergeTree")])
                .collect();
            return Reply::rows(&[("name", "String"), ("engine", "String")], &rows);
        }
        let (cols, out) = match answer(&CH, q) {
            Ok(a) => a,
            Err(e) => return Reply::error(62, "SYNTAX_ERROR", &format!("the fake cannot run `{q}`: {e}")),
        };
        let cols: Vec<(&str, &str)> = cols
            .iter()
            .map(|(n, t, _)| {
                let ty = match t {
                    Ty::I => "Nullable(Int64)",
                    Ty::N => "Nullable(Int32)",
                    Ty::F => "Nullable(Float64)",
                    Ty::D => "Nullable(Decimal(38, 4))",
                    Ty::T | Ty::Day | Ty::B => "Nullable(String)",
                };
                (n.as_str(), ty)
            })
            .collect();
        let rows: Vec<Vec<Value>> = out
            .iter()
            .map(|r| {
                r.iter()
                    .map(|v| v.as_ref().map_or(Value::Null, |t| json!(t)))
                    .collect()
            })
            .collect();
        Reply::rows(&cols, &rows)
    }

    fn start(measures: &[(&str, &str)]) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(reply))).unwrap();
        let port = srv.port();
        let query = |t: &str, db: &str| {
            format!(
                "let\n    Source = ClickHouse.Database(\"127.0.0.1\", {port}),\n    \
                 d = Source{{[Name=\"{db}\",Kind=\"Database\"]}}[Data],\n    \
                 t = d{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-clickhouse");
        let (s, visuals) = session(&dir, "clickhouse", &query, "shop", measures, |s| {
            s.clickhouse_settings = Some(crate::ClickHouseSettings {
                encrypt: false,
                ..crate::ClickHouseSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "clickhouse", "server": "127.0.0.1", "user": USER, "password": PASSWORD}),
            );
        });
        (srv, dir, s, visuals)
    }

    #[test]
    fn clickhouse_filters_on_values_are_applied_to_the_groups_at_the_source() {
        let (srv, _dir, mut s, _) = start(COMPOSED);
        on_values(&mut s, "clickhouse", &|| srv.seen().queries, true);
    }

    /// ClickHouse's grouped queries answer every visual with the rows' values: sums, `RELATED`
    /// columns through a join, filters, and text conditions as lists of the source's values
    /// compared without a `COLLATE`.
    #[test]
    fn clickhouse_iterators_related_columns_and_text_conditions_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(MEASURES);
        check(&mut s, "clickhouse", &visuals);
        let queries = srv.seen().queries;
        for want in [
            "sum((CAST(`QTY` AS Nullable(Int64)) * `bicraft_dq_d0_v0`) * toDecimal256(1, 0)) AS ",
            "FROM `shop`.`product` WHERE `PK` IS NOT NULL) AS `bicraft_join0`",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let count = || srv.seen().queries.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);

        let (srv, _dir, mut s, visuals) = start(TEXT_CONDS);
        check(&mut s, "clickhouse", &visuals);
        let queries = srv.seen().queries;
        for want in [
            "`REGION` IN ('East', 'east', 'East ')",
            "(NOT (`REGION` IS NOT NULL AND `REGION` IN ('West', 'west')))",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        assert!(queries.iter().all(|q| !q.contains("COLLATE")), "{queries:#?}");
    }

    /// Currency roundings added to a Currency, in a part of the value and across `IF` branches
    /// (summed with the other branch's Currency values): with the double `0.0001`, ClickHouse
    /// would add a `Float64` to a `Decimal`, which it refuses.
    const ROUNDED_PLUS: &[(&str, &str)] = &[
        (
            "DiscPlus",
            "SUMX(Sales, Sales[AMOUNT] * Sales[PRICE] + Sales[AMOUNT])",
        ),
        (
            "DiscOr",
            "SUMX(Sales, IF(Sales[GRP] = 2, Sales[AMOUNT] * Sales[PRICE], Sales[AMOUNT]))",
        ),
    ];

    /// A Currency's ten-thousandths as an exact `Float64`.
    const UNITS_CH: &str = "CAST(CAST((`AMOUNT`) * 10000 AS Nullable(Int64)) AS Nullable(Float64))";

    /// DAX's Currency rounding (a Currency by a double, in [`DIVS`], [`ROUNDED_PLUS`] and
    /// [`MIXES`]) is sent in the grouped query and gives the values of the rows: the rounded
    /// double's whole number of ten-thousandths by the exact `toDecimal128('0.0001', 4)`, never by
    /// the double `0.0001`.
    #[test]
    fn clickhouse_currency_rounding_and_divisions_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(&[DIVS, ROUNDED_PLUS].concat());
        check(&mut s, "clickhouse", &visuals);
        let queries = srv.seen().queries;
        let tail = " AS Nullable(Int64)) * toDecimal128('0.0001', 4))";
        for want in ["floor(abs(", " THEN 1 ELSE 0 END", tail, UNITS_CH] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        assert!(queries.iter().all(|q| !q.contains("* 0.0001")), "{queries:#?}");

        let (srv, _dir, mut s, visuals) = start(MIXES);
        check(&mut s, "clickhouse", &visuals);
        let queries = srv.seen().queries;
        sent_mixes(&queries, UNITS_CH);
        assert!(queries.iter().any(|q| q.contains(tail)), "{queries:#?}");
    }

    /// A Currency product whose ten-thousandths pass 2^52 is counted by the grouped query, and
    /// the visual reads the rows.
    #[test]
    fn clickhouse_currency_rounding_past_its_guard_reads_the_rows() {
        let scaled: Vec<(&str, &str)> = GUARDED.iter().copied().filter(|m| m.0 == "Scaled").collect();
        let (srv, _dir, s, visuals) = start(&scaled);
        for v in &visuals {
            assert_eq!(path(&data(&s, v)), "rows", "{v}");
        }
        let queries = srv.seen().queries;
        assert!(
            queries.iter().any(|q| q.contains(" GROUP BY ")
                && q.contains("count(CASE WHEN ")
                && q.contains("toDecimal128(")),
            "{queries:#?}"
        );
    }
}

mod bigquery {
    use super::*;
    use bicraft_bigquery::fake::{self, Reply, Script, Table};

    const TOKEN: &str = "fold-bq-token";
    const PROJECT: &str = "fold-proj";

    /// GoogleSQL's names in backticks; its `STRING` compares byte for byte (`Coll::Exact`).
    const BQ: Dialect = Dialect {
        open: '`',
        close: '`',
        narrow: None,
        region: Coll::Exact,
        pad: false,
        bare: false,
        many: false,
        clickhouse: false,
        charset: None,
    };

    /// A fake column type as BigQuery's REST API names it.
    fn bq_type(t: &Ty) -> &'static str {
        match t {
            Ty::I | Ty::N => "INT64",
            Ty::F => "FLOAT64",
            Ty::D => "NUMERIC",
            Ty::T | Ty::Day | Ty::B => "STRING",
        }
    }

    /// A value as the REST API writes it: infinities are `Infinity` and `-Infinity`.
    fn bq_text(t: &str) -> &str {
        match t {
            "inf" => "Infinity",
            "-inf" => "-Infinity",
            other => other,
        }
    }

    /// The answers of [`BQ`], every value as text, as the REST API sends them.
    fn reply(q: &str) -> Reply {
        let (cols, out) = match answer(&BQ, q) {
            Ok(a) => a,
            Err(e) => return Reply::error(400, "invalidQuery", &format!("the fake cannot run `{q}`: {e}")),
        };
        let cols: Vec<(&str, &str)> = cols.iter().map(|(n, t, _)| (n.as_str(), bq_type(t))).collect();
        let rows: Vec<Vec<Option<&str>>> = out
            .iter()
            .map(|r| r.iter().map(|v| v.as_deref().map(bq_text)).collect())
            .collect();
        Reply::rows(&cols, &rows)
    }

    fn start(measures: &[(&str, &str)]) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        let tables = ["sales", "product", "category", "segment"]
            .iter()
            .map(|t| {
                let (cols, _) = table(t, false, false).unwrap();
                let cols: Vec<(&str, &str)> = cols.iter().map(|(n, ty)| (n.as_str(), bq_type(ty))).collect();
                Table::new(PROJECT, "shop", t, &cols)
            })
            .collect();
        let srv = fake::start(Script::new(TOKEN, &[PROJECT], tables, Arc::new(reply))).unwrap();
        let query = |t: &str, db: &str| {
            format!(
                "let\n    Source = GoogleBigQuery.Database(),\n    \
                 p = Source{{[Name=\"{PROJECT}\"]}}[Data],\n    \
                 d = p{{[Name=\"{db}\",Kind=\"Schema\"]}}[Data],\n    \
                 t = d{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-bigquery");
        let root = srv.root();
        let (s, visuals) = session(&dir, "bigquery", &query, "shop", measures, |s| {
            s.bigquery_settings = Some(crate::BigQuerySettings {
                api_root: root,
                ..crate::BigQuerySettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "bigquery", "token": TOKEN}),
            );
        });
        (srv, dir, s, visuals)
    }

    #[test]
    fn bigquery_filters_on_values_are_applied_to_the_groups_at_the_source() {
        let (srv, _dir, mut s, _) = start(COMPOSED);
        on_values(&mut s, "bigquery", &|| srv.seen().sql(), true);
    }

    /// BigQuery's grouped queries answer every visual with the rows' values: sums, `RELATED`
    /// columns through a join on the dataset's table, filters, and text conditions as lists of
    /// the source's values compared without a `COLLATE`.
    #[test]
    fn bigquery_iterators_related_columns_and_text_conditions_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(MEASURES);
        check(&mut s, "bigquery", &visuals);
        let queries = srv.seen().sql();
        for want in [
            "FROM `fold-proj`.`shop`.`sales`",
            "FROM `fold-proj`.`shop`.`product` WHERE `PK` IS NOT NULL) AS `bicraft_join0`",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let count = || srv.seen().sql().iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);

        let (srv, _dir, mut s, visuals) = start(TEXT_CONDS);
        check(&mut s, "bigquery", &visuals);
        let queries = srv.seen().sql();
        assert!(
            queries
                .iter()
                .any(|q| q.contains("`REGION` IN ('East', 'east', 'East ')")),
            "{queries:#?}"
        );
        assert!(queries.iter().all(|q| !q.contains("COLLATE")), "{queries:#?}");
    }

    /// DAX's Currency rounding is sent in the grouped query and gives the values of the rows:
    /// the rounded double's whole number of ten-thousandths by the exact `NUMERIC '0.0001'`, never
    /// by `0.0001`, which GoogleSQL reads as a `FLOAT64`.
    #[test]
    fn bigquery_currency_rounding_and_divisions_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(DIVS);
        check(&mut s, "bigquery", &visuals);
        let queries = srv.seen().sql();
        let tail = " AS INT64) * NUMERIC '0.0001')";
        for want in ["FLOOR(ABS(", " THEN 1 ELSE 0 END", tail] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        assert!(queries.iter().all(|q| !q.contains("* 0.0001")), "{queries:#?}");
    }
}

mod mysql {
    use super::*;
    use bicraft_mysql::fake::{self, Col, Reply, Script};
    use bicraft_mysql::tls;
    use bicraft_mysql::types::field;

    const USER: &str = "reader";
    const PASSWORD: &str = "fold-my-s3cret";

    /// The REGION columns' character set and collation (Sales, Product, Category) as
    /// `information_schema.COLUMNS` gives them (`None`: that query fails), the fake comparing the
    /// columns as that collation does.
    type Collation = Option<(&'static str, &'static str)>;

    /// With `many`, Sales holds the generated REGION values ([`generated`]).
    fn reply(collation: Collation, many: bool) -> impl Fn(&str) -> Reply {
        move |q| reply_in(collation, many, q)
    }

    fn reply_in(collation: Collation, many: bool, q: &str) -> Reply {
        if let Some((charset, name)) = collation
            && ["sales", "product", "category", "word"]
                .iter()
                .any(|t| q == bicraft_mysql::sql::collations("shop", t))
        {
            return Reply::rows(
                &[
                    Col::new("COLUMN_NAME", field::VAR_STRING),
                    Col::new("CHARACTER_SET_NAME", field::VAR_STRING),
                    Col::new("COLLATION_NAME", field::VAR_STRING),
                ],
                &[&[Some("REGION"), Some(charset), Some(name)]],
            );
        }
        let d = Dialect {
            region: match collation {
                Some((_, c)) if c.ends_with("_ci") => Coll::Ci,
                Some((_, c)) if c.ends_with("_bin") && !c.contains("0900") => Coll::Pad,
                _ => Coll::Exact,
            },
            many,
            charset: collation.and_then(|(cs, _)| (cs == "latin1").then_some("LATIN1")),
            ..MY
        };
        // MariaDB.Contents with a database lists that database's (OBJECTS_ONE)
        if q == bicraft_mysql::sql::OBJECTS || q == bicraft_mysql::sql::OBJECTS_ONE {
            return Reply::rows(
                &[
                    Col::new("TABLE_SCHEMA", field::VAR_STRING),
                    Col::new("TABLE_NAME", field::VAR_STRING),
                    Col::new("TABLE_TYPE", field::VAR_STRING),
                ],
                &[
                    &[Some("shop"), Some("category"), Some("BASE TABLE")],
                    &[Some("shop"), Some("product"), Some("BASE TABLE")],
                    &[Some("shop"), Some("sales"), Some("BASE TABLE")],
                    &[Some("shop"), Some("segment"), Some("BASE TABLE")],
                    &[Some("shop"), Some("word"), Some("BASE TABLE")],
                ],
            );
        }
        let (cols, out) = match answer(&d, q) {
            Ok(a) => a,
            Err(e) => return Reply::error(1064, "42000", &format!("the fake cannot run `{q}`: {e}")),
        };
        let cols: Vec<Col> = cols
            .iter()
            .map(|(n, t, _)| {
                let f = match t {
                    Ty::I | Ty::N => field::LONGLONG,
                    Ty::F => field::DOUBLE,
                    Ty::D => field::NEWDECIMAL,
                    Ty::T | Ty::Day | Ty::B => field::VAR_STRING,
                };
                Col::new(n, f)
            })
            .collect();
        let cells: Vec<Vec<Option<&str>>> = out
            .iter()
            .map(|r| r.iter().map(Option::as_deref).collect())
            .collect();
        let refs: Vec<&[Option<&str>]> = cells.iter().map(Vec::as_slice).collect();
        Reply::rows(&cols, &refs)
    }

    fn start(measures: &[(&str, &str)]) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        start_with(measures, None)
    }

    fn start_with(
        measures: &[(&str, &str)],
        collation: Collation,
    ) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        start_many(measures, collation, false)
    }

    fn start_many(
        measures: &[(&str, &str)],
        collation: Collation,
        many: bool,
    ) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        start_answering(measures, reply(collation, many))
    }

    fn start_answering(
        measures: &[(&str, &str)],
        reply: impl Fn(&str) -> Reply + Send + Sync + 'static,
    ) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(reply))).unwrap();
        let server = srv.server();
        let query = |t: &str, _: &str| {
            format!(
                "let\n    Source = MySQL.Database(\"{server}\", \"shop\"),\n    \
                 t = Source{{[Schema=\"shop\",Item=\"{t}\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-mysql");
        let (s, visuals) = session(&dir, "mysql", &query, "shop", measures, |s| {
            s.mysql_settings = Some(crate::MySqlSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::MySqlSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "mysql", "server": server, "user": USER, "password": PASSWORD}),
            );
        });
        (srv, dir, s, visuals)
    }

    #[test]
    fn mysql_partitions_are_read_in_one_union_all() {
        let (srv, _dir, mut s, visuals) = start(MEASURES);
        partitioned(&mut s, "mysql", &visuals, &|| srv.seen().queries, "`sales`");
    }

    #[test]
    fn mysql_snowflaked_dimensions_are_joined_in_the_group_by() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        snowflaked(&mut s, "mysql", &|| srv.seen().queries);
    }

    #[test]
    fn mysql_measures_activating_an_inactive_relationship_are_joined_on_it() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        activated(&mut s, "mysql", &|| srv.seen().queries, &|n| format!("`{n}`"));
    }

    /// A case- and accent-insensitive collation: Zone is joined under `COLLATE utf8mb4_bin` on
    /// both sides (the fake matching `É` with `e` and `é` without it).
    #[test]
    fn mysql_text_keys_are_joined_under_a_binary_collation() {
        let (srv, _dir, mut s, _) = start_with(MEASURES, Some(("utf8mb4", "utf8mb4_0900_ai_ci")));
        text_keyed(
            &mut s,
            "mysql",
            &|| srv.seen().queries,
            (
                "`REGION` COLLATE utf8mb4_bin = `bicraft_join",
                "` COLLATE utf8mb4_bin",
            ),
        );
    }

    /// Keys spelt several ways in ASCII: joined on `UPPER(RTRIM(… COLLATE utf8mb4_bin))` of both
    /// sides.
    #[test]
    fn mysql_text_keys_spelt_several_ways_are_joined_upper_cased() {
        let (srv, _dir, mut s, _) = start_with(MEASURES, Some(("utf8mb4", "utf8mb4_0900_ai_ci")));
        text_spelt(
            &mut s,
            "mysql",
            &|| srv.seen().queries,
            "UPPER(RTRIM(`REGION` COLLATE utf8mb4_bin)) COLLATE utf8mb4_bin = `bicraft_join",
        );
    }

    /// Keys spelt several ways beside values outside ASCII: joined where the source's own
    /// upper-casing, read back, meets the keys the model relates.
    #[test]
    fn mysql_text_keys_beyond_ascii_are_joined_where_the_source_upper_cases_as_the_model() {
        let (srv, _dir, mut s, _) = start_with(MEASURES, Some(("utf8mb4", "utf8mb4_0900_ai_ci")));
        text_beyond_ascii(&mut s, "mysql", &|| srv.seen().queries, true);
    }

    /// A snowflake beside another pass, and in the pass of an activated relationship (G10).
    #[test]
    fn mysql_snowflakes_beside_another_pass_are_joined_in_the_group_by() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        snowflake_beside_pass(&mut s, "mysql", &|| srv.seen().queries, &|n| format!("`{n}`"));
    }

    /// A `RELATED` through a middle table in the pass of an activated relationship (G204).
    #[test]
    fn mysql_related_through_a_middle_table_in_an_activated_pass_is_joined() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        related_through_middle_in_pass(&mut s, "mysql", &|| srv.seen().queries, &|n| format!("`{n}`"));
    }

    /// Relationships activated by `USERELATIONSHIP` that filter both ways or are many-to-many (G10).
    #[test]
    fn mysql_activated_relationships_filtering_both_ways_or_many_to_many_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        activated_both_and_many(&mut s, "mysql");
    }

    /// A text key the source upper-cases otherwise than the model: the dimension read whole (G10).
    #[test]
    fn mysql_text_keys_upper_cased_otherwise_than_the_model_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start_with(MEASURES, Some(("utf8mb4", "utf8mb4_0900_ai_ci")));
        text_whole(&mut s, "mysql", true);
    }

    /// A text key whose collation is unknown (its `information_schema.COLUMNS` query fails): the
    /// rows, the note naming the collation (G10).
    #[test]
    fn mysql_text_keys_of_an_unknown_collation_read_the_rows_and_say_why() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        text_unknown(&mut s, "mysql", &|| srv.seen().queries);
    }

    /// Text keys in latin1 (G10), compared converted to utf8mb4 under `utf8mb4_bin`: joined as
    /// stored, joined upper-cased when spelt several ways in ASCII, and answered from the fact's
    /// groups beside the dimension read whole where the source upper-cases otherwise than the
    /// model (`é` in the fact beside `É` among the keys, keys the dimension lacks), with the
    /// rows' values.
    #[test]
    fn mysql_text_keys_in_latin1_are_answered_from_groups() {
        let latin1 = Some(("latin1", "latin1_swedish_ci"));
        let (srv, _dir, mut s, _) = start_with(MEASURES, latin1);
        text_keyed(
            &mut s,
            "mysql",
            &|| srv.seen().queries,
            (
                "CONVERT(`REGION` USING utf8mb4) COLLATE utf8mb4_bin = CONVERT(`bicraft_join",
                "` USING utf8mb4) COLLATE utf8mb4_bin",
            ),
        );
        let (srv, _dir, mut s, _) = start_with(MEASURES, latin1);
        text_spelt(
            &mut s,
            "mysql",
            &|| srv.seen().queries,
            "CONVERT(UPPER(RTRIM(CONVERT(`REGION` USING utf8mb4) COLLATE utf8mb4_bin)) USING utf8mb4) \
             COLLATE utf8mb4_bin = CONVERT(`bicraft_join",
        );
        let (_srv, _dir, mut s, _) = start_with(MEASURES, Some(("latin1", "latin1_bin")));
        text_whole(&mut s, "mysql", true);
    }

    /// Measures made of several aggregates (G10).
    #[test]
    fn mysql_measures_made_of_several_aggregates_are_answered_from_groups() {
        let (srv, _dir, mut s, _) = start_with(COMPOSED, Some(("utf8mb4", "utf8mb4_general_ci")));
        composed(&mut s, "mysql", &|| srv.seen().queries);
    }

    /// Filters on values, and each small dimension joined as a table of its own, cut to its first
    /// rows (G281).
    #[test]
    fn mysql_filters_on_values_are_applied_to_the_groups_at_the_source() {
        let (srv, _dir, mut s, _) = start_with(COMPOSED, Some(("utf8mb4", "utf8mb4_general_ci")));
        let from = srv.seen().queries.len();
        on_values(&mut s, "mysql", &|| srv.seen().queries, true);
        let ran = srv.seen().queries.split_off(from);
        let joins: Vec<&String> = ran.iter().filter(|q| q.contains(" LEFT JOIN ")).collect();
        assert!(!joins.is_empty());
        for q in joins {
            assert!(q.contains(" LIMIT 1000000) AS `bicraft_join0`"), "{q}");
        }
    }

    #[test]
    fn mysql_measures_of_two_facts_are_answered_from_the_groups_of_each() {
        let (_srv, _dir, mut s, _) = start_with(COMPOSED, Some(("utf8mb4", "utf8mb4_general_ci")));
        two_facts(&mut s, "mysql");
    }

    #[test]
    fn mysql_relationships_filtering_both_ways_are_joined_for_filters_on_the_fact() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        both_ways(&mut s, "mysql", &|| srv.seen().queries);
    }

    /// A many-to-many relationship: the fact grouped by its key, the dimension read whole.
    #[test]
    fn mysql_many_to_many_relationships_are_answered_from_groups() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        many_to_many(&mut s, "mysql", &|| srv.seen().queries);
    }

    /// Many-to-many relationships in snowflakes and beside another pass: read whole.
    #[test]
    fn mysql_many_to_many_relationships_in_snowflakes_and_beside_passes_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        many_to_many_chained(&mut s, "mysql");
    }

    /// A fact column joined to one dimension and grouped for a many-to-many one: both read whole.
    #[test]
    fn mysql_a_column_joined_and_grouped_for_a_many_to_many_dimension_is_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        joined_and_many(&mut s, "mysql");
    }

    #[test]
    fn mysql_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(MEASURES);
        check(&mut s, "mysql", &visuals);
        let queries = srv.seen().queries;
        for want in [
            "SUM(CASE WHEN CAST(`QTY` AS SIGNED) IS NULL AND `PRICE` IS NULL THEN NULL ELSE \
             COALESCE(CAST(`QTY` AS SIGNED), 0) + COALESCE(`PRICE`, 0) END) AS ",
            "SUM(CAST(`QTY` AS SIGNED) * `bicraft_dq_d0_v0`) AS ",
            "1e0 * CAST(`QTY` AS SIGNED) * `bicraft_dq_d0_v1`",
            "0.5e0",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let count = || srv.seen().queries.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }

    #[test]
    fn mysql_iterators_of_conditions_ifs_and_divisions_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(MORE);
        check(&mut s, "mysql", &visuals);
        let queries = srv.seen().queries;
        for want in WANT_MY {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
    }

    #[test]
    fn mysql_related_columns_through_two_relationships_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(HOPS);
        check(&mut s, "mysql", &visuals);
        second_joins(&srv.seen().queries, '`', '`');
    }

    #[test]
    fn mysql_related_columns_through_three_relationships_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(HOPS3);
        check(&mut s, "mysql", &visuals);
        third_joins(&srv.seen().queries, '`', '`');
    }

    #[test]
    fn mysql_rows_divided_by_a_blank_or_0_are_counted_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(INFINITE);
        check(&mut s, "mysql", &visuals);
        sent_signs(&srv.seen().queries, "`PRICE`", "(0)");
    }

    #[test]
    fn mysql_divisions_by_columns_and_currency_arithmetic_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(DIVS);
        check(&mut s, "mysql", &visuals);
        sent_divs(&srv.seen().queries, UNITS_MY);
    }

    /// A text column's collation unknown (its `information_schema.COLUMNS` query fails): text
    /// conditions read the rows.
    #[test]
    fn mysql_text_conditions_read_the_rows() {
        let (srv, _dir, s, visuals) = start(TEXT_CONDS);
        text_kept(&s, &visuals, &|| srv.seen().queries);
    }

    /// Under a collation that finds `East` and `East ` equal, a text condition names one of them. Beside
    /// a condition that does not fold (a `TINYINT(1)` column, which may hold a 2) it is still the
    /// source's to apply: evaluated here it would drop the sales of the other (G482).
    #[test]
    fn mysql_a_text_condition_beside_one_that_does_not_fold_keeps_every_spelling() {
        let answer = reply(Some(("utf8mb4", "utf8mb4_bin")), false);
        let (srv, _dir, mut s, _) = start_answering(&[], move |q| match answer(q) {
            Reply::Rows { mut columns, rows } => {
                for c in columns.iter_mut().filter(|c| c.name == "ID") {
                    (c.ty, c.length) = (field::TINY, 1);
                }
                Reply::Rows { columns, rows }
            }
            other => other,
        });
        let cols = [("ID", "boolean"), ("REGION", "string"), ("PK", "int64")];
        over_source(&mut s, ("Flagged", "Sales", "sales"), None, &cols);
        run(
            &mut s,
            "measure.add",
            json!({"table": "Flagged", "name": "Flags", "expression": "COUNTROWS(Flagged)"}),
        );
        let visual = table_visual(&mut s, &["[Flags]"]);
        for f in [
            json!({"field": "Flagged[ID]", "op": "=", "value": true}),
            json!({"field": "Flagged[REGION]", "in": ["East"]}),
        ] {
            let mut f = f;
            (f["page"], f["visual"]) = (json!("Main"), json!(visual));
            run(&mut s, "visual.filter", f);
        }
        // `East`, `east` and `East `
        assert_eq!(data(&s, &visual)["rows"], json!([[3]]));
        let queries = srv.seen().queries;
        let sent = |q: &String| q.contains(" WHERE `REGION` IN (") && !q.contains("GROUP BY");
        assert!(queries.iter().any(sent), "{queries:#?}");
    }

    /// A binary collation read from `information_schema.COLUMNS` (`utf8mb4_0900_bin`, exact;
    /// `utf8mb4_bin`, up to trailing spaces): text conditions are sent, the column as it is.
    #[test]
    fn mysql_text_conditions_on_binary_collations_are_sent_in_the_group_by() {
        for collation in ["utf8mb4_0900_bin", "utf8mb4_bin"] {
            let (srv, _dir, mut s, visuals) = start_with(TEXT_CONDS, Some(("utf8mb4", collation)));
            check(&mut s, "mysql", &visuals);
            let queries = srv.seen().queries;
            assert!(
                queries.iter().any(|q| q.contains("`REGION` IN (_utf8mb4 X'")),
                "{collation}: {queries:#?}"
            );
            assert!(
                queries.iter().all(|q| !q.contains("COLLATE")),
                "{collation}: {queries:#?}"
            );
        }
    }

    /// A case- and accent-insensitive collation (the fake's REGION merges `East`, `east`,
    /// `East ` and `é`, `e`, `É`): the values are read and the list compared under an explicit
    /// `COLLATE utf8mb4_bin`, with the rows' values.
    #[test]
    fn mysql_text_conditions_on_case_insensitive_collations_are_sent_under_a_binary_collation() {
        for collation in ["utf8mb4_0900_ai_ci", "utf8mb4_general_ci"] {
            let (srv, _dir, mut s, visuals) = start_with(TEXT_CONDS, Some(("utf8mb4", collation)));
            check(&mut s, "mysql", &visuals);
            let queries = srv.seen().queries;
            for want in [
                "GROUP BY `REGION` COLLATE utf8mb4_bin",
                "`REGION` COLLATE utf8mb4_bin IN (_utf8mb4 X'",
            ] {
                assert!(
                    queries.iter().any(|q| q.contains(want)),
                    "{collation}: {want}\n{queries:#?}"
                );
            }
        }
    }

    /// A column in latin1, whatever its collation (G10): text conditions are sent on the column
    /// converted to utf8mb4 under `utf8mb4_bin` (an explicit `COLLATE utf8mb4_bin` of the
    /// column itself fails in the fake as in MySQL), with the rows' values.
    #[test]
    fn mysql_text_conditions_in_latin1_are_sent_converted_to_utf8mb4() {
        for collation in ["latin1_swedish_ci", "latin1_bin"] {
            let (srv, _dir, mut s, visuals) = start_with(TEXT_CONDS, Some(("latin1", collation)));
            check(&mut s, "mysql", &visuals);
            let queries = srv.seen().queries;
            for want in [
                "GROUP BY CONVERT(`REGION` USING utf8mb4) COLLATE utf8mb4_bin",
                "CONVERT(`REGION` USING utf8mb4) COLLATE utf8mb4_bin IN (_utf8mb4 X'",
            ] {
                assert!(
                    queries.iter().any(|q| q.contains(want)),
                    "{collation}: {want}\n{queries:#?}"
                );
            }
        }
    }

    /// Text conditions on `RELATED` columns (collations read from `information_schema.COLUMNS`
    /// for each joined table) are sent on the joined columns: as they are under
    /// `utf8mb4_0900_bin`, under `COLLATE utf8mb4_bin` for a `_ci` collation, with the rows'
    /// values.
    #[test]
    fn mysql_related_text_conditions_are_sent_in_the_group_by() {
        let hex = |v: &[&str]| {
            v.iter()
                .map(|t| {
                    let h: String = t.bytes().map(|b| format!("{b:02X}")).collect();
                    format!("_utf8mb4 X'{h}'")
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        for (collation, collate) in [
            ("utf8mb4_0900_bin", ""),
            ("utf8mb4_0900_ai_ci", " COLLATE utf8mb4_bin"),
        ] {
            let (srv, _dir, mut s, visuals) = start_with(RELATED_TEXTS, Some(("utf8mb4", collation)));
            check(&mut s, "mysql", &visuals);
            related_lists(
                &srv.seen().queries,
                &|c| format!("`{c}`{collate}"),
                &|c| format!("`{c}`"),
                &hex,
            );
        }
    }

    /// Two text columns compared with each other are sent as a comparison of their ranks, each
    /// a `CASE` of lists: as they are under `utf8mb4_0900_bin`, under `COLLATE utf8mb4_bin` for
    /// a `_ci` collation, converted to utf8mb4 under it for latin1 columns, with the rows'
    /// values; past the cap of nodes, they read the rows.
    #[test]
    fn mysql_two_text_columns_compared_are_sent_in_the_group_by() {
        for (charset, collation, listed) in [
            ("utf8mb4", "utf8mb4_0900_bin", "`bicraft_dq_d0_v0`"),
            (
                "utf8mb4",
                "utf8mb4_0900_ai_ci",
                "`bicraft_dq_d0_v0` COLLATE utf8mb4_bin",
            ),
            (
                "latin1",
                "latin1_swedish_ci",
                "CONVERT(`bicraft_dq_d0_v0` USING utf8mb4) COLLATE utf8mb4_bin",
            ),
        ] {
            let on = Some((charset, collation));
            let (srv, _dir, mut s, visuals) = start_with(TWO_TEXTS, on);
            let (_kept, _kept_dir, mut kept, past) = start_with(TWO_TEXTS_ALIKE, on);
            two_texts_sent(
                &mut s,
                "mysql",
                &visuals,
                &|| srv.seen().queries,
                &format!("{listed} IN (_utf8mb4 X'"),
                (&mut kept, &past),
            );
        }
    }

    /// Visual filters on a `_ci` column are sent under `COLLATE utf8mb4_bin`, listing every
    /// source variant of the model's value (`East` and `east`; `East ` is `East` under the padded
    /// binary collation), with the rows' values.
    #[test]
    fn mysql_visual_text_filters_on_a_case_insensitive_column_are_sent_under_a_binary_collation() {
        let (srv, _dir, mut s, _) = start_with(FILTERED, Some(("utf8mb4", "utf8mb4_0900_ai_ci")));
        region_sent(
            &mut s,
            "mysql",
            &|| srv.seen().queries,
            "`REGION` COLLATE utf8mb4_bin",
            [2, 2],
        );
    }

    /// MySQL's text literal: `_utf8mb4 X'…'` of its UTF-8 bytes.
    fn my_text(t: &str) -> String {
        let h: String = t.bytes().map(|b| format!("{b:02X}")).collect();
        format!("_utf8mb4 X'{h}'")
    }

    /// Text conditions over more than 1 000 distinct values of a `_ci` column are sent as the
    /// values they drop and as ranges under `COLLATE utf8mb4_bin` (padded); scattered ones read
    /// the rows.
    #[test]
    fn mysql_text_conditions_past_a_list_are_sent_as_the_values_dropped_or_as_ranges() {
        let ci = Some(("utf8mb4", "utf8mb4_0900_ai_ci"));
        let (srv, _dir, mut s, visuals) = start_many(LONG_TEXTS, ci, true);
        let (_kept, _kept_dir, mut kept, past) = start_many(SCATTERED, ci, true);
        long_texts_sent(
            &mut s,
            "mysql",
            &visuals,
            &|| srv.seen().queries,
            ("`REGION` COLLATE utf8mb4_bin", &my_text),
            17,
            (&mut kept, &past),
        );
    }

    /// Visual filters keeping more than 1 000 values, or the blanks, are sent as ranges and as
    /// the values they drop, under `COLLATE utf8mb4_bin`.
    #[test]
    fn mysql_visual_text_filters_past_a_list_are_sent_as_ranges_or_the_values_dropped() {
        let (srv, _dir, mut s, _) = start_many(FILTERED, Some(("utf8mb4", "utf8mb4_0900_ai_ci")), true);
        long_filters_sent(
            &mut s,
            "mysql",
            &|| srv.seen().queries,
            "`REGION` COLLATE utf8mb4_bin",
            &my_text,
        );
    }

    #[test]
    fn mysql_iterators_mixing_currency_with_other_kinds_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(MIXES);
        check(&mut s, "mysql", &visuals);
        sent_mixes(&srv.seen().queries, UNITS_MY);
    }

    /// MariaDB (G21): `MariaDB.Contents(server, "shop")` navigated by `Name` and `Kind` sends
    /// DirectQuery's grouped queries through the MySQL client (the fake's MariaDB mode) in MySQL's
    /// SQL, each visual getting the values of the rows; a text column under MariaDB 11's default
    /// collation, `utf8mb4_uca1400_ai_ci`, is grouped and compared under `COLLATE utf8mb4_bin`.
    #[test]
    fn mariadb_iterators_and_text_conditions_are_sent_in_the_group_by() {
        for measures in [MEASURES, TEXT_CONDS] {
            let collation = Some(("utf8mb4", "utf8mb4_uca1400_ai_ci"));
            let srv = fake::start(Script {
                method: fake::Method::Native,
                mariadb: true,
                ..Script::new(USER, PASSWORD, Arc::new(reply(collation, false)))
            })
            .unwrap();
            let server = srv.server();
            let query = |t: &str, _: &str| {
                format!(
                    "let\n    Source = MariaDB.Contents(\"{server}\", \"shop\"),\n    \
                     t = Source{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]\nin\n    t"
                )
            };
            let dir = TempDir::new("engine-dq-fold-mariadb");
            let (mut s, visuals) = session(&dir, "mariadb", &query, "shop", measures, |s| {
                s.mysql_settings = Some(crate::MySqlSettings {
                    extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                    ..crate::MySqlSettings::default()
                });
                run(
                    s,
                    "source.credentials",
                    json!({"kind": "mariadb", "server": server, "user": USER, "password": PASSWORD}),
                );
            });
            check(&mut s, "mariadb", &visuals);
            let queries = srv.seen().queries;
            assert!(queries.iter().any(|q| is_joined_group(q)), "{queries:#?}");
            if measures == TEXT_CONDS {
                assert!(
                    queries
                        .iter()
                        .any(|q| q.contains("GROUP BY `REGION` COLLATE utf8mb4_bin")),
                    "{queries:#?}"
                );
            }
        }
    }
}

mod snowflake {
    use super::*;
    use crate::refresh::snowflake_tests::fake_snowflake::{Col, SqlAnswer};

    /// `sql` with each `?` replaced by its bind value, in order.
    fn bound(sql: &str, binds: &[String]) -> String {
        let mut values = binds.iter();
        sql.chars()
            .map(|c| match c {
                '?' => values.next().map_or_else(|| "?".into(), |v| quoted(v)),
                c => c.to_string(),
            })
            .collect()
    }

    /// The fake's answer with Snowflake's types: whole numbers `NUMBER(18, 0)` (their sums
    /// `NUMBER(38, 0)`), decimals `NUMBER(19, 4)`, doubles `FLOAT`.
    /// A statement's columns and rows.
    type Answered = (Vec<Col>, Vec<Vec<Value>>);

    /// Texts are of type `text` (`text en-ci`: with that collation).
    fn reply(text: &'static str) -> impl Fn(&str, &[String]) -> Result<Answered, String> {
        move |sql, binds| reply_in(text, sql, binds)
    }

    fn reply_in(text: &str, sql: &str, binds: &[String]) -> Result<Answered, String> {
        let d = Dialect {
            region: if text.contains("en-ci") {
                Coll::Ci
            } else {
                Coll::Exact
            },
            ..SF
        };
        let (cols, rows) = answer(&d, &bound(sql, binds))?;
        let cols = cols
            .into_iter()
            .map(|(n, t, sum)| {
                let (ty, p, scale) = match (t, sum) {
                    (Ty::T, _) => (text, None, None),
                    (Ty::F, _) => ("real", None, None),
                    (Ty::D, _) => ("fixed", Some(if sum { 38 } else { 19 }), Some(4)),
                    (_, _) => ("fixed", Some(if sum { 38 } else { 18 }), Some(0)),
                };
                (n, ty.to_string(), p, scale)
            })
            .collect();
        let rows = rows
            .into_iter()
            .map(|r| {
                r.into_iter()
                    .map(|v| v.map_or(Value::Null, Value::String))
                    .collect()
            })
            .collect();
        Ok((cols, rows))
    }

    fn start(measures: &[(&str, &str)]) -> (FakeServer, TempDir, Session, Vec<String>) {
        start_with(measures, "text")
    }

    fn start_with(
        measures: &[(&str, &str)],
        text: &'static str,
    ) -> (FakeServer, TempDir, Session, Vec<String>) {
        start_answering(measures, reply(text))
    }

    fn start_answering(
        measures: &[(&str, &str)],
        reply: impl Fn(&str, &[String]) -> Result<Answered, String> + Send + Sync + 'static,
    ) -> (FakeServer, TempDir, Session, Vec<String>) {
        let mut tables = HashMap::new();
        for t in ["sales", "product", "category", "segment", "word"] {
            tables.insert(
                format!("SHOP.PUBLIC.{t}"),
                FakeTable::new(&[("PK", "fixed", Some(18), Some(0))], Vec::new()),
            );
        }
        let server = FakeServer::start(Account {
            token: TOKEN.into(),
            warehouse: "COMPUTE_WH".into(),
            tables,
            answer: Some(SqlAnswer(Arc::new(reply))),
            ..Account::default()
        });
        let query = |t: &str, db: &str| {
            format!(
                "let\n    Source = Snowflake.Databases(\"{HOST}\", \"COMPUTE_WH\", [Implementation = \"2.0\"]),\n    \
                 D = Source{{[Name = \"{db}\", Kind = \"Database\"]}}[Data],\n    \
                 S = D{{[Name = \"PUBLIC\", Kind = \"Schema\"]}}[Data],\n    \
                 T = S{{[Name = \"{t}\", Kind = \"Table\"]}}[Data]\nin\n    T"
            )
        };
        let dir = TempDir::new("engine-dq-fold-snowflake");
        let (s, visuals) = session(&dir, "snowflake", &query, "SHOP", measures, |s| {
            snowflake(s, &server)
        });
        (server, dir, s, visuals)
    }

    /// Whole numbers held as `NUMBER(38, 0)`, Snowflake's `INTEGER`, are multiplied in the grouped query.
    #[test]
    fn snowflake_products_of_wide_whole_numbers_are_sent_in_the_group_by() {
        let wide = |sql: &str, binds: &[String]| {
            let (mut cols, rows) = reply_in("text", sql, binds)?;
            for (_, _, precision, scale) in &mut cols {
                if *scale == Some(0) {
                    *precision = Some(38);
                }
            }
            Ok((cols, rows))
        };
        let measures = [
            ("Pair", "SUMX(Sales, Sales[QTY] * Sales[GRP])"),
            ("ByPrice", "SUMX(Sales, Sales[QTY] * Sales[PRICE])"),
            ("Fee", "SUMX(Sales, Sales[QTY] * Sales[AMOUNT] + 1)"),
        ];
        let (server, _dir, mut s, visuals) = start_answering(&measures, wide);
        check(&mut s, "snowflake", &visuals);
        let sent = server.statements();
        let want = "SUM(\"QTY\" * \"GRP\") AS ";
        assert!(sent.iter().any(|q| q.contains(want)), "{want}\n{sent:#?}");
    }

    #[test]
    fn snowflake_partitions_are_read_in_one_union_all() {
        let (server, _dir, mut s, visuals) = start(MEASURES);
        partitioned(
            &mut s,
            "snowflake",
            &visuals,
            &|| server.statements(),
            "\"sales\"",
        );
    }

    #[test]
    fn snowflake_snowflaked_dimensions_are_joined_in_the_group_by() {
        let (server, _dir, mut s, _) = start(MEASURES);
        snowflaked(&mut s, "snowflake", &|| server.statements());
    }

    #[test]
    fn snowflake_measures_activating_an_inactive_relationship_are_joined_on_it() {
        let (server, _dir, mut s, _) = start(MEASURES);
        activated(&mut s, "snowflake", &|| server.statements(), &|n| {
            format!("\"{n}\"")
        });
    }

    /// A case-insensitive collation (`en-ci`): Zone is joined under `COLLATE(…, 'utf8')` on both
    /// sides.
    #[test]
    fn snowflake_text_keys_are_joined_under_a_binary_collation() {
        let (server, _dir, mut s, _) = start_with(MEASURES, "text en-ci");
        text_keyed(
            &mut s,
            "snowflake",
            &|| server.statements(),
            (
                "COLLATE(\"REGION\", 'utf8') = COLLATE(\"bicraft_join",
                "\", 'utf8')",
            ),
        );
    }

    /// Keys spelt several ways in ASCII: joined on `UPPER(RTRIM(COLLATE(…, 'utf8')))` of both
    /// sides.
    #[test]
    fn snowflake_text_keys_spelt_several_ways_are_joined_upper_cased() {
        let (server, _dir, mut s, _) = start_with(MEASURES, "text en-ci");
        text_spelt(
            &mut s,
            "snowflake",
            &|| server.statements(),
            "COLLATE(UPPER(RTRIM(COLLATE(\"REGION\", 'utf8'))), 'utf8') = COLLATE(\"bicraft_join",
        );
    }

    /// Keys spelt several ways beside values outside ASCII: joined where the source's own
    /// upper-casing, read back, meets the keys the model relates.
    #[test]
    fn snowflake_text_keys_beyond_ascii_are_joined_where_the_source_upper_cases_as_the_model() {
        let (server, _dir, mut s, _) = start(MEASURES);
        text_beyond_ascii(&mut s, "snowflake", &|| server.statements(), true);
    }

    /// A snowflake beside another pass, and in the pass of an activated relationship (G10).
    #[test]
    fn snowflake_snowflakes_beside_another_pass_are_joined_in_the_group_by() {
        let (server, _dir, mut s, _) = start(MEASURES);
        snowflake_beside_pass(&mut s, "snowflake", &|| server.statements(), &|n| {
            format!("\"{n}\"")
        });
    }

    /// A `RELATED` through a middle table in the pass of an activated relationship (G204).
    #[test]
    fn snowflake_related_through_a_middle_table_in_an_activated_pass_is_joined() {
        let (server, _dir, mut s, _) = start(MEASURES);
        related_through_middle_in_pass(&mut s, "snowflake", &|| server.statements(), &|n| {
            format!("\"{n}\"")
        });
    }

    /// Relationships activated by `USERELATIONSHIP` that filter both ways or are many-to-many (G10).
    #[test]
    fn snowflake_activated_relationships_filtering_both_ways_or_many_to_many_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        activated_both_and_many(&mut s, "snowflake");
    }

    /// A text key the source upper-cases otherwise than the model: the dimension read whole (G10).
    #[test]
    fn snowflake_text_keys_upper_cased_otherwise_than_the_model_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        text_whole(&mut s, "snowflake", true);
    }

    /// Measures made of several aggregates (G10).
    #[test]
    fn snowflake_measures_made_of_several_aggregates_are_answered_from_groups() {
        let (server, _dir, mut s, _) = start(COMPOSED);
        composed(&mut s, "snowflake", &|| server.statements());
    }

    #[test]
    fn snowflake_filters_on_values_are_applied_to_the_groups_at_the_source() {
        let (server, _dir, mut s, _) = start(COMPOSED);
        on_values(&mut s, "snowflake", &|| server.statements(), true);
    }

    #[test]
    fn snowflake_relationships_filtering_both_ways_are_joined_for_filters_on_the_fact() {
        let (server, _dir, mut s, _) = start(MEASURES);
        both_ways(&mut s, "snowflake", &|| server.statements());
    }

    /// A many-to-many relationship: the fact grouped by its key, the dimension read whole.
    #[test]
    fn snowflake_many_to_many_relationships_are_answered_from_groups() {
        let (server, _dir, mut s, _) = start(MEASURES);
        many_to_many(&mut s, "snowflake", &|| server.statements());
    }

    /// Many-to-many relationships in snowflakes and beside another pass: read whole.
    #[test]
    fn snowflake_many_to_many_relationships_in_snowflakes_and_beside_passes_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        many_to_many_chained(&mut s, "snowflake");
    }

    /// A fact column joined to one dimension and grouped for a many-to-many one: both read whole.
    #[test]
    fn snowflake_a_column_joined_and_grouped_for_a_many_to_many_dimension_is_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        joined_and_many(&mut s, "snowflake");
    }

    #[test]
    fn snowflake_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(&all_measures());
        check(&mut s, "snowflake", &visuals);
        let queries = server.statements();
        for want in [
            // exact NUMBER arithmetic, a double as DOUBLE
            "SUM(CASE WHEN CAST(\"QTY\" AS DOUBLE) IS NULL AND CAST(\"PRICE\" AS DOUBLE) IS NULL THEN NULL \
             ELSE COALESCE(CAST(\"QTY\" AS DOUBLE), 0) + COALESCE(CAST(\"PRICE\" AS DOUBLE), 0) END) AS ",
            "SUM(\"QTY\" * \"bicraft_dq_d0_v0\") AS ",
            "SUM(\"QTY\" * (1000000000)) AS ",
            "CAST(5e-1 AS DOUBLE)",
            "COUNT(CASE WHEN COALESCE(\"QTY\", (0)) < (5) THEN CAST(\"PRICE\" AS DOUBLE) END) AS ",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let count = || server.statements().iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }

    #[test]
    fn snowflake_iterators_of_conditions_ifs_and_divisions_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(MORE);
        check(&mut s, "snowflake", &visuals);
        let queries = server.statements();
        for want in WANT_SF {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
    }

    #[test]
    fn snowflake_related_columns_through_two_relationships_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(HOPS);
        check(&mut s, "snowflake", &visuals);
        second_joins(&server.statements(), '"', '"');
    }

    #[test]
    fn snowflake_related_columns_through_three_relationships_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(HOPS3);
        check(&mut s, "snowflake", &visuals);
        third_joins(&server.statements(), '"', '"');
    }

    #[test]
    fn snowflake_rows_divided_by_a_blank_or_0_are_counted_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(INFINITE);
        check(&mut s, "snowflake", &visuals);
        sent_signs(&server.statements(), "\"PRICE\"", "(0)");
    }

    #[test]
    fn snowflake_divisions_by_columns_and_currency_arithmetic_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(DIVS);
        check(&mut s, "snowflake", &visuals);
        sent_divs(&server.statements(), UNITS_SF);
    }

    /// Text conditions on a column without a collation are sent, their texts bound; on a column
    /// with a case-insensitive collation, under `COLLATE(…, 'utf8')`, with the rows' values.
    #[test]
    fn snowflake_iterators_of_text_conditions_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(TEXT_CONDS);
        check(&mut s, "snowflake", &visuals);
        let queries = server.statements();
        for want in [
            "\"REGION\" IN (?, ?, ?)",
            "\"REGION\" IN (?)",
            "(NOT (\"REGION\" IS NOT NULL AND \"REGION\" IN (?, ?)))",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let (server, _dir, mut s, visuals) = start_with(TEXT_CONDS, "text en-ci");
        check(&mut s, "snowflake", &visuals);
        let queries = server.statements();
        for want in [
            "GROUP BY COLLATE(\"REGION\", 'utf8')",
            "COLLATE(\"REGION\", 'utf8') IN (?",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
    }

    /// Text conditions on `RELATED` columns are sent on the joined columns, their texts bound: as
    /// they are on texts without a collation, under `COLLATE(…, 'utf8')` on `en-ci` ones, with
    /// the rows' values.
    #[test]
    fn snowflake_related_text_conditions_are_sent_in_the_group_by() {
        let marks = |v: &[&str]| vec!["?"; v.len()].join(", ");
        let (server, _dir, mut s, visuals) = start(RELATED_TEXTS);
        check(&mut s, "snowflake", &visuals);
        related_lists(
            &server.statements(),
            &|c| format!("\"{c}\""),
            &|c| format!("\"{c}\""),
            &marks,
        );
        let (server, _dir, mut s, visuals) = start_with(RELATED_TEXTS, "text en-ci");
        check(&mut s, "snowflake", &visuals);
        related_lists(
            &server.statements(),
            &|c| format!("COLLATE(\"{c}\", 'utf8')"),
            &|c| format!("\"{c}\""),
            &marks,
        );
    }

    /// Two text columns compared with each other are sent as a comparison of their ranks, each
    /// a `CASE` of bound lists, as they are and under `COLLATE(…, 'utf8')` on `en-ci` columns,
    /// with the rows' values; past the cap of nodes they read the rows.
    #[test]
    fn snowflake_two_text_columns_compared_are_sent_in_the_group_by() {
        for (text, listed) in [
            ("text", "\"bicraft_dq_d0_v0\" IN (?"),
            ("text en-ci", "COLLATE(\"bicraft_dq_d0_v0\", 'utf8') IN (?"),
        ] {
            let (server, _dir, mut s, visuals) = start_with(TWO_TEXTS, text);
            let (_kept, _kept_dir, mut kept, past) = start_with(TWO_TEXTS_ALIKE, text);
            two_texts_sent(
                &mut s,
                "snowflake",
                &visuals,
                &|| server.statements(),
                listed,
                (&mut kept, &past),
            );
        }
    }

    /// Visual filters on an `en-ci` column are sent under `COLLATE(…, 'utf8')`, listing every
    /// source variant of the model's value (`East`, `east`, `East `), with the rows' values.
    #[test]
    fn snowflake_visual_text_filters_on_a_case_insensitive_column_are_sent_under_a_binary_collation() {
        let (server, _dir, mut s, _) = start_with(FILTERED, "text en-ci");
        region_sent(
            &mut s,
            "snowflake",
            &|| server.statements(),
            "COLLATE(\"REGION\", 'utf8')",
            [3, 2],
        );
    }

    #[test]
    fn snowflake_iterators_mixing_currency_with_other_kinds_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(MIXES);
        check(&mut s, "snowflake", &visuals);
        sent_mixes(&server.statements(), UNITS_SF);
    }
}

mod sqlserver {
    use super::*;
    use bicraft_sqlserver::fake::{self, Script, tok};
    use bicraft_sqlserver::tls;

    const USER: &str = "reader";
    const PASSWORD: &str = "fold-ms-s3cret";
    /// `decimal(38, 4)` and `money`.
    const DECIMAL: &[u8] = &[0x6A, 17, 38, 4];
    const MONEY: &[u8] = &[0x6E, 8];

    /// A decimal's text (`-12.3400`, `0`) in ten-thousandths.
    fn units(t: &str) -> i128 {
        let (neg, t) = t.strip_prefix('-').map_or((false, t), |t| (true, t));
        let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
        let frac = format!("{frac:0<4}");
        let v = whole.parse::<i128>().unwrap() * 10_000 + frac[..4].parse::<i128>().unwrap();
        if neg { -v } else { v }
    }

    /// The fake's answer as TDS tokens: `int`, `bigint`, `float`, `decimal(38, 4)`, and `money`
    /// for the Sales column AMOUNT.
    /// `nvarchar` of a binary collation (`Latin1_General_BIN2`) and of a case-insensitive,
    /// accent-sensitive one (`Latin1_General_CI_AS`).
    const NV_BIN2: &[u8] = &[0xE7, 200, 0, 0x09, 0x04, 0x00, 0x02, 0x00];
    const NV_CI_AS: &[u8] = &[0xE7, 200, 0, 0x09, 0x04, 0xD0, 0x00, 0x00];
    /// `varchar` of a case-insensitive collation in Windows-1251 (`Cyrillic_General_CI_AS`, LCID
    /// 0x0419) and in Windows-1254 (`Turkish_CI_AS`, LCID 0x041F), which the connector reads cast
    /// to `nvarchar`.
    const VC_CYRILLIC_CI_AS: &[u8] = &[0xA7, 200, 0, 0x19, 0x04, 0xD0, 0x00, 0x00];
    const VC_TURKISH_CI_AS: &[u8] = &[0xA7, 200, 0, 0x1F, 0x04, 0xD0, 0x00, 0x00];
    /// `varchar` under `Turkish_BIN2`, whose `UPPER` of `i` is `İ` too.
    const VC_TURKISH_BIN2: &[u8] = &[0xA7, 200, 0, 0x1F, 0x04, 0x00, 0x02, 0x00];
    /// `varchar` of a case-insensitive collation in the double-byte code pages 932
    /// (`Japanese_CI_AS`, LCID 0x0411) and 936 (`Chinese_PRC_CI_AS`, LCID 0x0804).
    const VC_JAPANESE_CI_AS: &[u8] = &[0xA7, 200, 0, 0x11, 0x04, 0xD0, 0x00, 0x00];
    const VC_CHINESE_CI_AS: &[u8] = &[0xA7, 200, 0, 0x04, 0x08, 0xD0, 0x00, 0x00];

    /// How the fake answers the read of Sales[REGION]'s distinct values: from the rows, with
    /// more variants of `East` and of `é` than a list holds (trailing blanks the model drops), or
    /// with an error; or from the rows of a Sales that holds the generated values too
    /// ([`generated`]).
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Distinct {
        Read,
        Many,
        Fails,
        Generated,
    }

    /// Texts are of type `text`.
    fn reply(text: &'static [u8], distinct: Distinct) -> impl Fn(&str) -> Option<Vec<u8>> {
        move |q| reply_in(text, distinct, q)
    }

    fn reply_in(text: &'static [u8], distinct: Distinct, q: &str) -> Option<Vec<u8>> {
        // the distinct values: REGION grouped alone, no aggregate
        if matches!(distinct, Distinct::Many | Distinct::Fails)
            && q.contains(" GROUP BY [REGION]")
            && !q.contains("COUNT")
            && !q.contains("SUM(")
        {
            if distinct == Distinct::Fails {
                return Some(tok::error(8115, 16, "the fake cannot read the distinct values"));
            }
            let mut t = tok::columns(&[("REGION", text)]);
            // 1001 suffixes of five blanks the model drops (space, tab, line feed, return)
            for base in ["East", "é"] {
                for n in 0..=1000usize {
                    let blanks: String = (0..5)
                        .map(|i| [' ', '\t', '\n', '\r'][(n >> (2 * i)) & 3])
                        .collect();
                    let v = format!("{base}{blanks}");
                    t.extend_from_slice(&tok::row(&[&tok::nvarchar(Some(&v))]));
                }
            }
            return Some(t);
        }
        if q == bicraft_sqlserver::sql::objects(None) {
            let mut t = tok::columns(&[
                ("name", tok::NVARCHAR),
                ("name", tok::NVARCHAR),
                ("type", tok::NVARCHAR),
            ]);
            for name in ["category", "kanji", "product", "sales", "segment", "word"] {
                t.extend_from_slice(&tok::row(&[
                    &tok::nvarchar(Some("dbo")),
                    &tok::nvarchar(Some(name)),
                    &tok::nvarchar(Some("U ")),
                ]));
            }
            return Some(t);
        }
        let code_pages = [
            (VC_CYRILLIC_CI_AS, "CYRILLIC"),
            (VC_TURKISH_CI_AS, "TURKISH"),
            (VC_TURKISH_BIN2, "TURKISH"),
            (VC_JAPANESE_CI_AS, "JAPANESE"),
            (VC_CHINESE_CI_AS, "CHINESE"),
        ];
        let charset = code_pages.iter().find(|(t, _)| *t == text).map(|(_, cs)| *cs);
        let d = Dialect {
            region: if text == VC_TURKISH_BIN2 {
                Coll::Exact
            } else if text == NV_CI_AS || charset.is_some() {
                Coll::Ci
            } else {
                Coll::Exact
            },
            many: distinct == Distinct::Generated,
            charset,
            ..MS
        };
        let (cols, out) = match answer(&d, q) {
            Ok(a) => a,
            Err(e) => return Some(tok::error(8115, 16, &format!("the fake cannot run `{q}`: {e}"))),
        };
        // a `varchar` is described as it is (`SELECT TOP (0) *`) and read as the connector casts
        // it, an `nvarchar` under the same collation
        let cast: Vec<u8> = match text {
            [0xA7, rest @ ..] if !q.starts_with("SELECT TOP (0) * ") => [&[0xE7][..], rest].concat(),
            _ => text.to_vec(),
        };
        let text: &[u8] = &cast;
        let types: Vec<&[u8]> = cols
            .iter()
            .map(|(n, t, _)| match t {
                Ty::N => tok::INT,
                Ty::I => tok::BIGINT,
                Ty::F => tok::FLOAT,
                Ty::D if n == "AMOUNT" => MONEY,
                Ty::D => DECIMAL,
                Ty::T | Ty::Day | Ty::B => text,
            })
            .collect();
        let names: Vec<(&str, &[u8])> = cols
            .iter()
            .zip(&types)
            .map(|((n, ..), t)| (n.as_str(), *t))
            .collect();
        let mut t = tok::columns(&names);
        for r in &out {
            let vals: Vec<Vec<u8>> = r
                .iter()
                .zip(&types)
                .map(|(v, ty)| match (v, *ty) {
                    (v, t) if t == text => tok::nvarchar(v.as_deref()),
                    (None, _) => vec![0],
                    (Some(v), tok::INT) => tok::int(Some(v.parse().unwrap())),
                    (Some(v), tok::BIGINT) => tok::bigint(v.parse().unwrap()),
                    (Some(v), tok::FLOAT) => tok::float(v.parse().unwrap()),
                    (Some(v), MONEY) => {
                        let u = i64::try_from(units(v)).unwrap();
                        [
                            &[8u8][..],
                            &((u >> 32) as i32).to_le_bytes(),
                            &(u as u32).to_le_bytes(),
                        ]
                        .concat()
                    }
                    (Some(v), _) => {
                        let u = units(v);
                        [&[17u8, u8::from(u >= 0)][..], &u.unsigned_abs().to_le_bytes()].concat()
                    }
                })
                .collect();
            let refs: Vec<&[u8]> = vals.iter().map(Vec::as_slice).collect();
            t.extend_from_slice(&tok::row(&refs));
        }
        Some(t)
    }

    fn start(measures: &[(&str, &str)]) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        start_with(measures, NV_BIN2)
    }

    fn start_with(
        measures: &[(&str, &str)],
        text: &'static [u8],
    ) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        start_distinct(measures, text, Distinct::Read)
    }

    fn start_distinct(
        measures: &[(&str, &str)],
        text: &'static [u8],
        distinct: Distinct,
    ) -> (fake::FakeServer, TempDir, Session, Vec<String>) {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(reply(text, distinct)))).unwrap();
        let server = srv.server();
        let query = |t: &str, db: &str| {
            format!(
                "let\n    Source = Sql.Database(\"{server}\", \"{db}\"),\n    \
                 t = Source{{[Schema=\"dbo\",Item=\"{t}\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-sqlserver");
        let (s, visuals) = session(&dir, "sqlserver", &query, "shop", measures, |s| {
            s.sql_settings = Some(crate::SqlSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::SqlSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"server": server, "user": USER, "password": PASSWORD}),
            );
        });
        (srv, dir, s, visuals)
    }

    #[test]
    fn sql_server_partitions_are_read_in_one_union_all() {
        let (srv, _dir, mut s, visuals) = start(MEASURES);
        partitioned(&mut s, "sqlserver", &visuals, &|| srv.seen().batches, "[sales]");
    }

    #[test]
    fn sql_server_snowflaked_dimensions_are_joined_in_the_group_by() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        snowflaked(&mut s, "sqlserver", &|| srv.seen().batches);
    }

    #[test]
    fn sql_server_measures_activating_an_inactive_relationship_are_joined_on_it() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        activated(&mut s, "sqlserver", &|| srv.seen().batches, &|n| format!("[{n}]"));
    }

    /// A `BIN2` column compares exactly up to trailing spaces: Zone is joined on it as it is; a
    /// `CI_AS` one under `COLLATE Latin1_General_100_BIN2` on both sides.
    #[test]
    fn sql_server_text_keys_are_joined_under_a_binary_collation() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        text_keyed(
            &mut s,
            "sqlserver",
            &|| srv.seen().batches,
            ("[REGION] = [bicraft_join", "]"),
        );
        let (srv, _dir, mut s, _) = start_with(MEASURES, NV_CI_AS);
        text_keyed(
            &mut s,
            "sqlserver",
            &|| srv.seen().batches,
            (
                "[REGION] COLLATE Latin1_General_100_BIN2 = [bicraft_join",
                "] COLLATE Latin1_General_100_BIN2",
            ),
        );
    }

    /// Keys spelt several ways in ASCII: joined on `UPPER(RTRIM(…))` of both sides (a `BIN2`
    /// column), under `COLLATE Latin1_General_100_BIN2` (a `CI_AS` one).
    #[test]
    fn sql_server_text_keys_spelt_several_ways_are_joined_upper_cased() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        text_spelt(
            &mut s,
            "sqlserver",
            &|| srv.seen().batches,
            "UPPER(RTRIM([REGION])) = [bicraft_join",
        );
        let (srv, _dir, mut s, _) = start_with(MEASURES, NV_CI_AS);
        text_spelt(
            &mut s,
            "sqlserver",
            &|| srv.seen().batches,
            "UPPER(RTRIM([REGION] COLLATE Latin1_General_100_BIN2)) COLLATE Latin1_General_100_BIN2 = [bicraft_join",
        );
    }

    /// Keys spelt several ways beside values outside ASCII: joined where the source's own
    /// upper-casing, read back, meets the keys the model relates.
    #[test]
    fn sql_server_text_keys_beyond_ascii_are_joined_where_the_source_upper_cases_as_the_model() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        text_beyond_ascii(&mut s, "sqlserver", &|| srv.seen().batches, true);
    }

    /// A snowflake beside another pass, and in the pass of an activated relationship (G10).
    #[test]
    fn sql_server_snowflakes_beside_another_pass_are_joined_in_the_group_by() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        snowflake_beside_pass(&mut s, "sqlserver", &|| srv.seen().batches, &|n| format!("[{n}]"));
    }

    /// A `RELATED` through a middle table in the pass of an activated relationship (G204).
    #[test]
    fn sql_server_related_through_a_middle_table_in_an_activated_pass_is_joined() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        related_through_middle_in_pass(&mut s, "sqlserver", &|| srv.seen().batches, &|n| format!("[{n}]"));
    }

    /// Relationships activated by `USERELATIONSHIP` that filter both ways or are many-to-many (G10).
    #[test]
    fn sql_server_activated_relationships_filtering_both_ways_or_many_to_many_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        activated_both_and_many(&mut s, "sqlserver");
    }

    /// A text key the source upper-cases otherwise than the model: the dimension read whole (G10).
    #[test]
    fn sql_server_text_keys_upper_cased_otherwise_than_the_model_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        text_whole(&mut s, "sqlserver", true);
    }

    /// `varchar` in Windows-1251 under `Cyrillic_General_CI_AS` (ASCII values): keys spelt several
    /// ways are joined upper-cased under `COLLATE Cyrillic_General_100_BIN2`, the binary collation
    /// of the same code page (G10).
    #[test]
    fn sql_server_varchar_text_keys_of_other_code_pages_are_joined_under_their_binary_collation() {
        let (srv, _dir, mut s, _) = start_with(MEASURES, VC_CYRILLIC_CI_AS);
        text_spelt(
            &mut s,
            "sqlserver",
            &|| srv.seen().batches,
            "UPPER(RTRIM([REGION] COLLATE Cyrillic_General_100_BIN2)) COLLATE Cyrillic_General_100_BIN2 = [bicraft_join",
        );
    }

    /// `varchar` in Windows-1254 under `Turkish_CI_AS`, whose `UPPER` of `i` is `İ` (the fake's
    /// too): compared as the Unicode text it is read as, `CAST(… AS nvarchar(max))` under
    /// `Latin1_General_100_BIN2` (G10). ASCII keys spelt several ways, `izmir` beside `Izmir`
    /// among them, are joined upper-cased; the dotted and dotless `i` (`İzmir`, `ızmir`) are
    /// answered from the fact's groups beside the dimension read whole; with the rows' values.
    #[test]
    fn sql_server_turkish_varchar_text_keys_are_compared_as_unicode() {
        let (srv, _dir, mut s, _) = start_with(MEASURES, VC_TURKISH_CI_AS);
        text_spelt(
            &mut s,
            "sqlserver",
            &|| srv.seen().batches,
            "CAST(UPPER(RTRIM(CAST([REGION] AS nvarchar(max)) COLLATE Latin1_General_100_BIN2)) AS \
             nvarchar(max)) COLLATE Latin1_General_100_BIN2 = CAST([bicraft_join",
        );
        let (_srv, _dir, mut s, _) = start_with(MEASURES, VC_TURKISH_CI_AS);
        text_ascii_i(&mut s, "sqlserver");
        let (_srv, _dir, mut s, _) = start_with(MEASURES, VC_TURKISH_CI_AS);
        text_whole(&mut s, "sqlserver", true);
    }

    /// A binary Turkish collation compares exactly and upper-cases `i` to `İ` all the same: `izmir` met no `Izmir`.
    #[test]
    fn sql_server_keys_of_a_binary_turkish_collation_meet_whatever_the_case_of_i() {
        let (_srv, _dir, mut s, _) = start_with(MEASURES, VC_TURKISH_BIN2);
        text_ascii_i(&mut s, "sqlserver");
    }

    /// `varchar` in the double-byte code pages 932 (`Japanese_CI_AS`) and 936
    /// (`Chinese_PRC_CI_AS`): Japanese and Chinese keys compared as the Unicode text they are read
    /// as, with the rows' values (G10).
    #[test]
    fn sql_server_double_byte_varchar_text_keys_are_answered_from_groups() {
        for text in [VC_JAPANESE_CI_AS, VC_CHINESE_CI_AS] {
            let (srv, _dir, mut s, _) = start_with(MEASURES, text);
            text_cjk(&mut s, "sqlserver");
            assert!(
                srv.seen()
                    .batches
                    .iter()
                    .any(|q| q.contains("CAST([REGION] AS nvarchar(max)) COLLATE Latin1_General_100_BIN2")),
                "{:#?}",
                srv.seen().batches
            );
        }
    }

    /// Measures made of several aggregates (G10).
    #[test]
    fn sql_server_measures_made_of_several_aggregates_are_answered_from_groups() {
        let (srv, _dir, mut s, _) = start(COMPOSED);
        composed(&mut s, "sqlserver", &|| srv.seen().batches);
    }

    /// Answered from the groups, the source not asked to filter or cut them.
    #[test]
    fn sql_server_filters_on_values_are_applied_to_the_groups_at_the_source() {
        let (srv, _dir, mut s, _) = start(COMPOSED);
        on_values(&mut s, "sqlserver", &|| srv.seen().batches, true);
    }

    #[test]
    fn sql_server_relationships_filtering_both_ways_are_joined_for_filters_on_the_fact() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        both_ways(&mut s, "sqlserver", &|| srv.seen().batches);
    }

    /// A many-to-many relationship: the fact grouped by its key, the dimension read whole.
    #[test]
    fn sql_server_many_to_many_relationships_are_answered_from_groups() {
        let (srv, _dir, mut s, _) = start(MEASURES);
        many_to_many(&mut s, "sqlserver", &|| srv.seen().batches);
    }

    /// Many-to-many relationships in snowflakes and beside another pass: read whole.
    #[test]
    fn sql_server_many_to_many_relationships_in_snowflakes_and_beside_passes_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        many_to_many_chained(&mut s, "sqlserver");
    }

    /// A fact column joined to one dimension and grouped for a many-to-many one: both read whole.
    #[test]
    fn sql_server_a_column_joined_and_grouped_for_a_many_to_many_dimension_is_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        joined_and_many(&mut s, "sqlserver");
    }

    #[test]
    fn sql_server_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(&all_measures());
        check(&mut s, "sqlserver", &visuals);
        let queries = srv.seen().batches;
        for want in [
            // never an `int` product or sum: past 2^31 it fails
            "SUM(CAST([QTY] AS bigint) * CAST(1000000000 AS bigint)) AS ",
            "MAX(CASE WHEN CAST([QTY] AS bigint) IS NULL AND CAST(2147483647 AS bigint) IS NULL THEN NULL ",
            "COUNT_BIG(CASE WHEN COALESCE(CAST([QTY] AS bigint) * CAST(1000000000 AS bigint), \
             CAST(0 AS bigint)) > CAST(3000000000 AS bigint) THEN CAST([ID] AS bigint) END) AS ",
            // a Currency (money, decimal) by a whole number, exact
            "SUM(CAST([QTY] AS bigint) * [bicraft_dq_d0_v0]) AS ",
            "CAST(5e-1 AS float)",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let count = || srv.seen().batches.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }

    #[test]
    fn sql_server_iterators_of_conditions_ifs_and_divisions_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(MORE);
        check(&mut s, "sqlserver", &visuals);
        let queries = srv.seen().batches;
        for want in WANT_MS {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
    }

    #[test]
    fn sql_server_related_columns_through_two_relationships_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(HOPS);
        check(&mut s, "sqlserver", &visuals);
        second_joins(&srv.seen().batches, '[', ']');
        let count = || srv.seen().batches.iter().filter(|q| is_joined_group(q)).count();
        hostile_hops(&mut s, &visuals[0], &count);
    }

    #[test]
    fn sql_server_related_columns_through_three_relationships_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(HOPS3);
        check(&mut s, "sqlserver", &visuals);
        third_joins(&srv.seen().batches, '[', ']');
        let (srv, _dir, mut s, visuals) = start(&HOPS3[..1]);
        let count = || srv.seen().batches.iter().filter(|q| is_joined_group(q)).count();
        hostile_hops3(&mut s, &visuals[0], &count);
    }

    /// Text conditions on a `BIN2` column are sent; on a `CI_AS` one (case-insensitive and
    /// accent-sensitive like DAX, but deaf to trailing spaces and widths, and grouping case
    /// variants as one) they are sent under its binary twin `Latin1_General_100_BIN2`, in the
    /// values' grouping and in the list, with the rows' values.
    #[test]
    fn sql_server_iterators_of_text_conditions_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(TEXT_CONDS);
        check(&mut s, "sqlserver", &visuals);
        let queries = srv.seen().batches;
        for want in [
            "[REGION] IN (N'East', N'east', N'East ')",
            "[REGION] IN (N'e')",
            "(NOT ([REGION] IS NOT NULL AND [REGION] IN (N'West', N'west')))",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let (srv, _dir, mut s, visuals) = start_with(TEXT_CONDS, NV_CI_AS);
        check(&mut s, "sqlserver", &visuals);
        let queries = srv.seen().batches;
        for want in [
            "GROUP BY [REGION] COLLATE Latin1_General_100_BIN2",
            "[REGION] COLLATE Latin1_General_100_BIN2 IN (N'East', N'east')",
            "(NOT ([REGION] IS NOT NULL AND [REGION] COLLATE Latin1_General_100_BIN2 IN (N'West', N'west')))",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
    }

    /// Text conditions on `RELATED` columns are sent on the joined columns: as they are on
    /// `BIN2` columns, under `COLLATE Latin1_General_100_BIN2` on `CI_AS` ones, with the rows'
    /// values; a relationship the join does not follow, or an ambiguous path, reads the rows.
    #[test]
    fn sql_server_related_text_conditions_are_sent_in_the_group_by() {
        let list = |v: &[&str]| v.iter().map(|t| format!("N'{t}'")).collect::<Vec<_>>().join(", ");
        for (text, collate) in [(NV_BIN2, ""), (NV_CI_AS, " COLLATE Latin1_General_100_BIN2")] {
            let (srv, _dir, mut s, visuals) = start_with(RELATED_TEXTS, text);
            check(&mut s, "sqlserver", &visuals);
            related_lists(
                &srv.seen().batches,
                &|c| format!("[{c}]{collate}"),
                &|c| format!("[{c}]"),
                &list,
            );
        }
        let (srv, _dir, mut s, visuals) = start(RELATED_TEXTS);
        let count = || srv.seen().batches.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
        let (srv, _dir, mut s, visuals) = start(&RELATED_TEXTS[4..5]);
        let count = || srv.seen().batches.iter().filter(|q| is_joined_group(q)).count();
        hostile_hops(&mut s, &visuals[0], &count);
    }

    /// Two text columns compared with each other are sent as a comparison of their ranks, each
    /// a `CASE` of lists, as they are on `BIN2` columns and under `COLLATE
    /// Latin1_General_100_BIN2` on `CI_AS` ones, with the rows' values; past the cap of nodes they
    /// read the rows.
    #[test]
    fn sql_server_two_text_columns_compared_are_sent_in_the_group_by() {
        for (text, collate) in [(NV_BIN2, ""), (NV_CI_AS, " COLLATE Latin1_General_100_BIN2")] {
            let (srv, _dir, mut s, visuals) = start_with(TWO_TEXTS, text);
            let (_kept, _kept_dir, mut kept, past) = start_with(TWO_TEXTS_ALIKE, text);
            two_texts_sent(
                &mut s,
                "sqlserver",
                &visuals,
                &|| srv.seen().batches,
                &format!("[bicraft_dq_d0_v0]{collate} IN (N'"),
                (&mut kept, &past),
            );
        }
    }

    /// Visual filters on a `CI_AS` column are sent under the binary twin, listing every source
    /// variant of the model's value (`East` and `east`; `East ` is `East` under the padded
    /// `BIN2`), with the rows' values; a filter whose variants cannot be listed sends none.
    #[test]
    fn sql_server_visual_text_filters_on_a_case_insensitive_column_are_sent_under_a_binary_collation() {
        const COLLATED: &str = "[REGION] COLLATE Latin1_General_100_BIN2";
        let (srv, _dir, mut s, _) = start_with(FILTERED, NV_CI_AS);
        region_sent(&mut s, "sqlserver", &|| srv.seen().batches, COLLATED, [2, 2]);
        for distinct in [Distinct::Many, Distinct::Fails] {
            let (srv, _dir, mut s, _) = start_distinct(FILTERED, NV_CI_AS, distinct);
            region_unlisted(&mut s, &|| srv.seen().batches, COLLATED);
        }
    }

    /// SQL Server's text literal.
    fn ms_text(t: &str) -> String {
        format!("N'{t}'")
    }

    /// Text conditions over more than 1 000 distinct values of a `CI_AS` column are sent as the
    /// values they drop and as ranges under `COLLATE Latin1_General_100_BIN2` (padded); scattered
    /// ones read the rows.
    #[test]
    fn sql_server_text_conditions_past_a_list_are_sent_as_the_values_dropped_or_as_ranges() {
        let (srv, _dir, mut s, visuals) = start_distinct(LONG_TEXTS, NV_CI_AS, Distinct::Generated);
        let (_kept, _kept_dir, mut kept, past) = start_distinct(SCATTERED, NV_CI_AS, Distinct::Generated);
        long_texts_sent(
            &mut s,
            "sqlserver",
            &visuals,
            &|| srv.seen().batches,
            ("[REGION] COLLATE Latin1_General_100_BIN2", &ms_text),
            17,
            (&mut kept, &past),
        );
    }

    /// Visual filters keeping more than 1 000 values, or the blanks, are sent as ranges and as
    /// the values they drop, under `COLLATE Latin1_General_100_BIN2`.
    #[test]
    fn sql_server_visual_text_filters_past_a_list_are_sent_as_ranges_or_the_values_dropped() {
        let (srv, _dir, mut s, _) = start_distinct(FILTERED, NV_CI_AS, Distinct::Generated);
        long_filters_sent(
            &mut s,
            "sqlserver",
            &|| srv.seen().batches,
            "[REGION] COLLATE Latin1_General_100_BIN2",
            &ms_text,
        );
    }

    #[test]
    fn sql_server_rows_divided_by_a_blank_or_0_are_counted_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(INFINITE);
        check(&mut s, "sqlserver", &visuals);
        sent_signs(&srv.seen().batches, "CAST([PRICE] AS float)", "CAST(0 AS bigint)");
        for m in INFINITE {
            let (_srv, _dir, mut s, visuals) = start(&[*m]);
            alone(&mut s, "sqlserver", &visuals);
        }
    }

    #[test]
    fn sql_server_divisions_by_columns_and_currency_arithmetic_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(DIVS);
        check(&mut s, "sqlserver", &visuals);
        sent_divs(&srv.seen().batches, UNITS_MS);
    }

    #[test]
    fn sql_server_iterators_mixing_currency_with_other_kinds_are_sent_in_the_group_by() {
        let (srv, _dir, mut s, visuals) = start(MIXES);
        check(&mut s, "sqlserver", &visuals);
        sent_mixes(&srv.seen().batches, UNITS_MS);
    }
}

mod databricks {
    use super::*;
    use crate::refresh::tests::fake_databricks::{FakeServer, FakeTable, SqlAnswer, Warehouse};

    const DB_HOST: &str = "dbc-fold.cloud.databricks.com";
    const DB_TOKEN: &str = "fold-databricks-token-0000";

    /// `sql` with each `:pN` replaced by its parameter's value.
    fn bound(sql: &str, params: &[String]) -> String {
        let mut out = sql.to_string();
        for (i, v) in params.iter().enumerate().rev() {
            out = out.replace(&format!(":p{i}"), &quoted(v));
        }
        out
    }

    /// A statement's columns `(name, type_name, type_text)` and rows.
    type Answered = (Vec<(String, String, String)>, Vec<Vec<Value>>);

    /// The fake's answer with Spark's types: `INT`, `BIGINT`, `DOUBLE`, `DECIMAL(38,4)`, and
    /// `STRING` whose type text is `string_text` (`string collate UTF8_LCASE`: that collation).
    fn reply(string_text: &'static str) -> impl Fn(&str, &[String]) -> Result<Answered, String> {
        move |sql, params| reply_in(string_text, sql, params)
    }

    fn reply_in(string_text: &str, sql: &str, params: &[String]) -> Result<Answered, String> {
        let d = Dialect {
            region: if string_text.to_ascii_lowercase().contains("utf8_lcase") {
                Coll::Ci
            } else if string_text.to_ascii_lowercase().contains("rtrim") {
                Coll::Pad
            } else {
                Coll::Exact
            },
            ..DBX
        };
        let (cols, rows) = answer(&d, &bound(sql, params))?;
        let cols = cols
            .into_iter()
            .map(|(n, t, _)| {
                let (ty, text) = match t {
                    Ty::T | Ty::Day | Ty::B => ("STRING", string_text),
                    Ty::N => ("INT", "int"),
                    Ty::I => ("LONG", "bigint"),
                    Ty::F => ("DOUBLE", "double"),
                    Ty::D => ("DECIMAL", "decimal(38,4)"),
                };
                (n, ty.to_string(), text.to_string())
            })
            .collect();
        let rows = rows
            .into_iter()
            .map(|r| {
                r.into_iter()
                    .map(|v| v.map_or(Value::Null, Value::String))
                    .collect()
            })
            .collect();
        Ok((cols, rows))
    }

    fn start(measures: &[(&str, &str)]) -> (FakeServer, TempDir, Session, Vec<String>) {
        start_with(measures, "string")
    }

    fn start_with(
        measures: &[(&str, &str)],
        text: &'static str,
    ) -> (FakeServer, TempDir, Session, Vec<String>) {
        let mut tables = HashMap::new();
        for t in ["sales", "product", "category", "segment", "word"] {
            tables.insert(
                format!("main.shop.{t}"),
                FakeTable::new(&[("PK", "INT", "int")], Vec::new()),
            );
        }
        let server = FakeServer::start(Warehouse {
            token: DB_TOKEN.into(),
            warehouse_id: "0123abcd".into(),
            tables,
            answer: Some(SqlAnswer(Arc::new(reply(text)))),
            ..Warehouse::default()
        });
        let query = |t: &str, db: &str| {
            format!(
                "let\n    Source = DatabricksMultiCloud.Catalogs(\"{DB_HOST}\", \"/sql/1.0/warehouses/0123abcd\", \
                 [Catalog = null, Database = null, EnableAutomaticProxyDiscovery = null]),\n    \
                 main_Database = Source{{[Name = \"main\", Kind = \"Database\"]}}[Data],\n    \
                 S = main_Database{{[Name = \"{db}\", Kind = \"Schema\"]}}[Data],\n    \
                 T = Table.SelectRows(S, each [Name] = \"{t}\"){{0}}[Data]\nin\n    T"
            )
        };
        let dir = TempDir::new("engine-dq-fold-databricks");
        let (s, visuals) = session(&dir, "databricks", &query, "shop", measures, |s| {
            s.test_endpoint = Some(TestEndpoint {
                host: DB_HOST.into(),
                base: server.base.clone(),
                settings: bicraft_databricks::Settings {
                    poll_initial: Duration::from_millis(5),
                    poll_max: Duration::from_millis(20),
                    retry_delay: Duration::from_millis(1),
                    ..bicraft_databricks::Settings::default()
                },
            });
            s.token_source = Some(TokenSource(Arc::new(|| {
                bicraft_databricks::Token::new(DB_TOKEN).ok_or_else(|| "no token".to_string())
            })));
        });
        (server, dir, s, visuals)
    }

    #[test]
    fn databricks_partitions_are_read_in_one_union_all() {
        let (server, _dir, mut s, visuals) = start(MEASURES);
        partitioned(&mut s, "databricks", &visuals, &|| server.statements(), "`sales`");
    }

    #[test]
    fn databricks_snowflaked_dimensions_are_joined_in_the_group_by() {
        let (server, _dir, mut s, _) = start(MEASURES);
        snowflaked(&mut s, "databricks", &|| server.statements());
    }

    #[test]
    fn databricks_measures_activating_an_inactive_relationship_are_joined_on_it() {
        let (server, _dir, mut s, _) = start(MEASURES);
        activated(&mut s, "databricks", &|| server.statements(), &|n| {
            format!("`{n}`")
        });
    }

    /// A case-insensitive collation (`UTF8_LCASE`): Zone is joined under `COLLATE UTF8_BINARY` on
    /// both sides.
    #[test]
    fn databricks_text_keys_are_joined_under_a_binary_collation() {
        let (server, _dir, mut s, _) = start_with(MEASURES, "string collate UTF8_LCASE");
        text_keyed(
            &mut s,
            "databricks",
            &|| server.statements(),
            (
                "`REGION` COLLATE UTF8_BINARY = `bicraft_join",
                "` COLLATE UTF8_BINARY",
            ),
        );
    }

    /// Keys spelt several ways in ASCII: joined on `UPPER(RTRIM(… COLLATE UTF8_BINARY))` of both
    /// sides.
    #[test]
    fn databricks_text_keys_spelt_several_ways_are_joined_upper_cased() {
        let (server, _dir, mut s, _) = start_with(MEASURES, "string collate UTF8_LCASE");
        text_spelt(
            &mut s,
            "databricks",
            &|| server.statements(),
            "UPPER(RTRIM(`REGION` COLLATE UTF8_BINARY)) COLLATE UTF8_BINARY = `bicraft_join",
        );
    }

    /// Keys spelt several ways beside values outside ASCII: joined where the source's own
    /// upper-casing, read back, meets the keys the model relates.
    #[test]
    fn databricks_text_keys_beyond_ascii_are_joined_where_the_source_upper_cases_as_the_model() {
        let (server, _dir, mut s, _) = start(MEASURES);
        text_beyond_ascii(&mut s, "databricks", &|| server.statements(), true);
    }

    /// A snowflake beside another pass, and in the pass of an activated relationship (G10).
    #[test]
    fn databricks_snowflakes_beside_another_pass_are_joined_in_the_group_by() {
        let (server, _dir, mut s, _) = start(MEASURES);
        snowflake_beside_pass(&mut s, "databricks", &|| server.statements(), &|n| {
            format!("`{n}`")
        });
    }

    /// A `RELATED` through a middle table in the pass of an activated relationship (G204).
    #[test]
    fn databricks_related_through_a_middle_table_in_an_activated_pass_is_joined() {
        let (server, _dir, mut s, _) = start(MEASURES);
        related_through_middle_in_pass(&mut s, "databricks", &|| server.statements(), &|n| {
            format!("`{n}`")
        });
    }

    /// Relationships activated by `USERELATIONSHIP` that filter both ways or are many-to-many (G10).
    #[test]
    fn databricks_activated_relationships_filtering_both_ways_or_many_to_many_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        activated_both_and_many(&mut s, "databricks");
    }

    /// A text key the source upper-cases otherwise than the model: the dimension read whole (G10).
    #[test]
    fn databricks_text_keys_upper_cased_otherwise_than_the_model_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        text_whole(&mut s, "databricks", true);
    }

    /// Measures made of several aggregates (G10).
    #[test]
    fn databricks_measures_made_of_several_aggregates_are_answered_from_groups() {
        let (server, _dir, mut s, _) = start(COMPOSED);
        composed(&mut s, "databricks", &|| server.statements());
    }

    #[test]
    fn databricks_filters_on_values_are_applied_to_the_groups_at_the_source() {
        let (server, _dir, mut s, _) = start(COMPOSED);
        on_values(&mut s, "databricks", &|| server.statements(), true);
    }

    #[test]
    fn databricks_relationships_filtering_both_ways_are_joined_for_filters_on_the_fact() {
        let (server, _dir, mut s, _) = start(MEASURES);
        both_ways(&mut s, "databricks", &|| server.statements());
    }

    /// A many-to-many relationship: the fact grouped by its key, the dimension read whole.
    #[test]
    fn databricks_many_to_many_relationships_are_answered_from_groups() {
        let (server, _dir, mut s, _) = start(MEASURES);
        many_to_many(&mut s, "databricks", &|| server.statements());
    }

    /// Many-to-many relationships in snowflakes and beside another pass: read whole.
    #[test]
    fn databricks_many_to_many_relationships_in_snowflakes_and_beside_passes_are_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        many_to_many_chained(&mut s, "databricks");
    }

    /// A fact column joined to one dimension and grouped for a many-to-many one: both read whole.
    #[test]
    fn databricks_a_column_joined_and_grouped_for_a_many_to_many_dimension_is_answered_from_groups() {
        let (_srv, _dir, mut s, _) = start(MEASURES);
        joined_and_many(&mut s, "databricks");
    }

    #[test]
    fn databricks_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(&all_measures());
        check(&mut s, "databricks", &visuals);
        let queries = server.statements();
        for want in [
            // never Spark's `INT` or `BIGINT` arithmetic, which wraps without ANSI mode
            "SUM(CAST(`QTY` AS DECIMAL(38,0)) * CAST(1000000000 AS DECIMAL(38,0))) AS ",
            "SUM(CAST(`QTY` AS DECIMAL(38,0)) * `bicraft_dq_d0_v0`) AS ",
            "COALESCE(CAST(`QTY` AS DECIMAL(38,0)) * CAST(1000000000 AS DECIMAL(38,0)), CAST(0 AS DECIMAL(38,0))) \
             > CAST(3000000000 AS DECIMAL(38,0))",
            "CAST(5e-1 AS DOUBLE)",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let count = || server.statements().iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }

    #[test]
    fn databricks_iterators_of_conditions_ifs_and_divisions_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(MORE);
        check(&mut s, "databricks", &visuals);
        let queries = server.statements();
        for want in WANT_DBX {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
    }

    #[test]
    fn databricks_related_columns_through_two_relationships_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(HOPS);
        check(&mut s, "databricks", &visuals);
        second_joins(&server.statements(), '`', '`');
    }

    #[test]
    fn databricks_related_columns_through_three_relationships_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(HOPS3);
        check(&mut s, "databricks", &visuals);
        third_joins(&server.statements(), '`', '`');
    }

    #[test]
    fn databricks_rows_divided_by_a_blank_or_0_are_counted_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(INFINITE);
        check(&mut s, "databricks", &visuals);
        sent_signs(
            &server.statements(),
            "CAST(`PRICE` AS DOUBLE)",
            "CAST(0 AS DECIMAL(38,0))",
        );
    }

    #[test]
    fn databricks_divisions_by_columns_and_currency_arithmetic_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(DIVS);
        check(&mut s, "databricks", &visuals);
        sent_divs(&server.statements(), UNITS_DBX);
    }

    /// Text conditions on a `UTF8_BINARY` column are sent, their texts bound; on a `UTF8_LCASE`
    /// one, under `COLLATE UTF8_BINARY`, with the rows' values.
    #[test]
    fn databricks_iterators_of_text_conditions_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(TEXT_CONDS);
        check(&mut s, "databricks", &visuals);
        let queries = server.statements();
        for want in [
            "`REGION` IN (:p",
            "(NOT (`REGION` IS NOT NULL AND `REGION` IN (:p",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let (server, _dir, mut s, visuals) = start_with(TEXT_CONDS, "string collate UTF8_LCASE");
        check(&mut s, "databricks", &visuals);
        let queries = server.statements();
        for want in [
            "GROUP BY `REGION` COLLATE UTF8_BINARY",
            "`REGION` COLLATE UTF8_BINARY IN (:p",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
    }

    /// Text conditions on `RELATED` columns are sent on the joined columns, their texts bound: as
    /// they are on `UTF8_BINARY` columns, under `COLLATE UTF8_BINARY` on `UTF8_LCASE` ones, with
    /// the rows' values.
    #[test]
    fn databricks_related_text_conditions_are_sent_in_the_group_by() {
        for (text, collate) in [
            ("string", ""),
            ("string collate UTF8_LCASE", " COLLATE UTF8_BINARY"),
        ] {
            let (server, _dir, mut s, visuals) = start_with(RELATED_TEXTS, text);
            check(&mut s, "databricks", &visuals);
            let queries = server.statements();
            for want in [
                format!("`bicraft_dq_d0_v0`{collate} IN (:p"),
                format!("(NOT (`bicraft_dq_d0_v0` IS NOT NULL AND `bicraft_dq_d0_v0`{collate} IN (:p"),
                format!("`bicraft_dq_d1_v0`{collate} IN (:p"),
            ] {
                assert!(queries.iter().any(|q| q.contains(&want)), "{want}\n{queries:#?}");
            }
        }
    }

    /// Two text columns compared with each other are sent as a comparison of their ranks, each
    /// a `CASE` of bound lists, as they are on `UTF8_BINARY` columns and under `COLLATE
    /// UTF8_BINARY` on `UTF8_LCASE` ones, with the rows' values; past the cap of nodes they read
    /// the rows.
    #[test]
    fn databricks_two_text_columns_compared_are_sent_in_the_group_by() {
        for (text, collate) in [
            ("string", ""),
            ("string collate UTF8_LCASE", " COLLATE UTF8_BINARY"),
        ] {
            let (server, _dir, mut s, visuals) = start_with(TWO_TEXTS, text);
            let (_kept, _kept_dir, mut kept, past) = start_with(TWO_TEXTS_ALIKE, text);
            two_texts_sent(
                &mut s,
                "databricks",
                &visuals,
                &|| server.statements(),
                &format!("`bicraft_dq_d0_v0`{collate} IN (:p"),
                (&mut kept, &past),
            );
        }
    }

    /// Visual filters on a `UTF8_LCASE` column are sent under `COLLATE UTF8_BINARY`, listing
    /// every source variant of the model's value (`East`, `east`, `East `), with the rows' values.
    #[test]
    fn databricks_visual_text_filters_on_a_case_insensitive_column_are_sent_under_a_binary_collation() {
        let (server, _dir, mut s, _) = start_with(FILTERED, "string collate UTF8_LCASE");
        region_sent(
            &mut s,
            "databricks",
            &|| server.statements(),
            "`REGION` COLLATE UTF8_BINARY",
            [3, 2],
        );
    }

    /// `UTF8_BINARY_RTRIM` ignores trailing spaces (`East ` is `East`), which the model drops
    /// too: text conditions and visual filters are sent on the column as it is, with the rows'
    /// values.
    #[test]
    fn databricks_text_conditions_and_filters_on_a_trimming_binary_collation_are_sent() {
        let (server, _dir, mut s, visuals) = start_with(TEXT_CONDS, "string collate UTF8_BINARY_RTRIM");
        check(&mut s, "databricks", &visuals);
        let (server2, _dir2, mut s2, _) = start_with(FILTERED, "string collate UTF8_BINARY_RTRIM");
        region_sent(
            &mut s2,
            "databricks",
            &|| server2.statements(),
            "`REGION`",
            [2, 2],
        );
        let queries: Vec<String> = server
            .statements()
            .into_iter()
            .chain(server2.statements())
            .collect();
        assert!(
            queries.iter().any(|q| q.contains("`REGION` IN (")),
            "{queries:#?}"
        );
        assert!(queries.iter().all(|q| !q.contains("COLLATE")), "{queries:#?}");
    }

    #[test]
    fn databricks_iterators_mixing_currency_with_other_kinds_are_sent_in_the_group_by() {
        let (server, _dir, mut s, visuals) = start(MIXES);
        check(&mut s, "databricks", &visuals);
        sent_mixes(&server.statements(), UNITS_DBX);
    }
}

mod hana {
    use super::*;
    use bicraft_hana::fake::{self, Col, Reply, Script};
    use bicraft_hana::tls;
    use bicraft_hana::types::code;

    const USER: &str = "READER";
    const PASSWORD: &str = "fold-hana-s3cret";

    /// The fake's answer with SAP HANA's types: whole numbers `BIGINT`, decimals
    /// `DECIMAL(38, 4)`, doubles `DOUBLE`, texts `NVARCHAR`.
    fn reply(q: &str) -> Reply {
        if q == bicraft_hana::sql::OBJECTS {
            return Reply::rows(
                &[
                    Col::new("SCHEMA_NAME", code::NVARCHAR),
                    Col::new("OBJECT_NAME", code::NVARCHAR),
                    Col::new("KIND", code::VARCHAR),
                ],
                &[
                    &[Some("shop"), Some("category"), Some("TABLE")],
                    &[Some("shop"), Some("product"), Some("TABLE")],
                    &[Some("shop"), Some("sales"), Some("TABLE")],
                    &[Some("shop"), Some("segment"), Some("TABLE")],
                ],
            );
        }
        let (cols, out) = match answer(&PG, q) {
            Ok(a) => a,
            Err(e) => return Reply::error(257, "42000", &format!("the fake cannot run `{q}`: {e}")),
        };
        let columns = cols
            .iter()
            .map(|(n, t, _)| match t {
                Ty::I => Col::new(n, code::BIGINT),
                Ty::N => Col::new(n, code::INT),
                Ty::F => Col::new(n, code::DOUBLE),
                Ty::D => Col::decimal(n, 38, 4),
                Ty::T | Ty::Day | Ty::B => Col::new(n, code::NVARCHAR),
            })
            .collect();
        Reply::Rows { columns, rows: out }
    }

    #[test]
    fn sap_hana_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(reply))).unwrap();
        let server = srv.server();
        let query = |t: &str, schema: &str| {
            format!(
                "let\n    Source = SapHana.Database(\"{server}\", [Implementation=\"2.0\"]),\n    \
                 t = Source{{[Schema=\"{schema}\",Item=\"{t}\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-hana");
        let (mut s, visuals) = session(&dir, "saphana", &query, "shop", MEASURES, |s| {
            s.hana_settings = Some(crate::HanaSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::HanaSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "saphana", "server": server, "user": USER, "password": PASSWORD}),
            );
        });
        check(&mut s, "saphana", &visuals);
        let queries = srv.seen().queries;
        for want in [
            // a Currency by a whole number of the joined dimension, exact
            "SUM(CAST(\"QTY\" AS BIGINT) * \"bicraft_dq_d0_v0\") AS ",
            "FROM \"shop\".\"product\" WHERE \"PK\" IS NOT NULL) AS \"bicraft_join0\"",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        assert!(
            queries
                .iter()
                .any(|q| is_joined_group(q) && q.ends_with(" GROUP BY \"GRP\"")),
            "{queries:#?}"
        );
        let count = || srv.seen().queries.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }
}

mod exasol {
    use super::*;
    use bicraft_exasol::fake::{self, Col, Reply, Script};
    use bicraft_exasol::{json, tls};

    const USER: &str = "reader";
    const PASSWORD: &str = "fold-exasol-s3cret";

    /// The fake's answer with Exasol's types: whole numbers `DECIMAL(18, 0)` (narrow ones
    /// `DECIMAL(9, 0)`), decimals `DECIMAL(36, 4)`, doubles `DOUBLE`, texts `VARCHAR`; every
    /// value a JSON string, as Exasol may send its numbers.
    fn reply(q: &str) -> Reply {
        if q == bicraft_exasol::sql::OBJECTS {
            return Reply::rows(
                &[
                    Col::varchar("TABLE_SCHEMA"),
                    Col::varchar("TABLE_NAME"),
                    Col::varchar("KIND"),
                ],
                &[
                    &["\"shop\"", "\"category\"", "\"TABLE\""],
                    &["\"shop\"", "\"product\"", "\"TABLE\""],
                    &["\"shop\"", "\"sales\"", "\"TABLE\""],
                    &["\"shop\"", "\"segment\"", "\"TABLE\""],
                ],
            );
        }
        let (cols, out) = match answer(&PG, q) {
            Ok(a) => a,
            Err(e) => return Reply::error("42000", &format!("the fake cannot run `{q}`: {e}")),
        };
        let columns = cols
            .iter()
            .map(|(n, t, _)| match t {
                Ty::I => Col::decimal(n, 18, 0),
                Ty::N => Col::decimal(n, 9, 0),
                Ty::F => Col::of(n, "DOUBLE"),
                Ty::D => Col::decimal(n, 36, 4),
                Ty::T | Ty::Day | Ty::B => Col::varchar(n),
            })
            .collect();
        let rows = out
            .into_iter()
            .map(|r| {
                r.into_iter()
                    .map(|v| v.map_or_else(|| "null".to_string(), |v| json::string(&v)))
                    .collect()
            })
            .collect();
        Reply::Rows { columns, rows }
    }

    #[test]
    fn exasol_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(reply))).unwrap();
        let server = srv.server();
        let query = |t: &str, schema: &str| {
            format!(
                "let\n    Source = Exasol.Database(\"{server}\", \"Yes\"),\n    \
                 s = Source{{[Name=\"{schema}\",Kind=\"Schema\"]}}[Data],\n    \
                 t = s{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-exasol");
        let (mut s, visuals) = session(&dir, "exasol", &query, "shop", MEASURES, |s| {
            s.exasol_settings = Some(crate::ExasolSettings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::ExasolSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "exasol", "server": server, "user": USER, "password": PASSWORD}),
            );
        });
        check(&mut s, "exasol", &visuals);
        let queries = srv.seen().queries;
        for want in [
            // a Currency by a whole number of the joined dimension, exact, and no widening cast
            // around the SUM: Exasol's sums are DECIMAL(36, s) already
            "SUM(CAST(\"QTY\" AS BIGINT) * \"bicraft_dq_d0_v0\") AS ",
            "FROM \"shop\".\"product\" WHERE \"PK\" IS NOT NULL) AS \"bicraft_join0\"",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        assert!(
            queries
                .iter()
                .any(|q| is_joined_group(q) && q.ends_with(" GROUP BY \"GRP\"")),
            "{queries:#?}"
        );
        let count = || srv.seen().queries.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);
    }
}

mod trino {
    use super::*;
    use bicraft_trino::fake::{self, Reply, Script};

    const USER: &str = "reader";
    const PASSWORD: &str = "fold-trino-s3cret";

    /// The columns of a table as Trino's `information_schema.columns` gives them: whole numbers
    /// `bigint` (narrow ones `integer`), decimals `decimal(38,4)`, doubles `double`, texts
    /// `varchar`.
    fn trino_type(t: &Ty) -> &'static str {
        match t {
            Ty::I => "bigint",
            Ty::N => "integer",
            Ty::F => "double",
            Ty::D => "decimal(38,4)",
            Ty::T | Ty::Day | Ty::B => "varchar",
        }
    }

    /// The fake's answer: each table's columns, then the answers of [`PG`] (Trino quotes names
    /// in double quotes, as PostgreSQL), every value as Trino's JSON writes it (decimals as
    /// text, other numbers as numbers).
    fn reply(q: &str) -> Reply {
        let two = [("column_name", "varchar"), ("data_type", "varchar")];
        if q.starts_with("SELECT column_name, data_type FROM \"tpch\".\"information_schema\".\"columns\"") {
            for (t, cols) in [
                ("sales", &SALE_COLS[..]),
                ("product", &PRODUCT_COLS[..]),
                ("category", &CATEGORY_COLS[..]),
                ("segment", &SEGMENT_COLS[..]),
            ] {
                if q.contains(&format!("table_name = '{t}'")) {
                    let rows: Vec<Vec<Value>> = cols
                        .iter()
                        .map(|(n, ty)| vec![json!(n), json!(trino_type(ty))])
                        .collect();
                    return Reply::rows(&two, &rows);
                }
            }
            return Reply::rows(&two, &[]);
        }
        let (cols, out) = match answer(&PG, q) {
            Ok(a) => a,
            Err(e) => return Reply::error("SYNTAX_ERROR", &format!("the fake cannot run `{q}`: {e}")),
        };
        let columns: Vec<(&str, &str)> = cols.iter().map(|(n, t, _)| (n.as_str(), trino_type(t))).collect();
        let rows: Vec<Vec<Value>> = out
            .iter()
            .map(|r| {
                r.iter()
                    .zip(&cols)
                    .map(|(v, (_, t, _))| match (v, t) {
                        (None, _) => Value::Null,
                        (Some(v), Ty::D | Ty::T) => json!(v),
                        (Some(v), _) => serde_json::from_str::<Value>(v).unwrap_or_else(|_| json!(v)),
                    })
                    .collect()
            })
            .collect();
        Reply::rows(&columns, &rows)
    }

    /// Trino's grouped queries answer every visual with the rows' values: sums, `RELATED`
    /// columns through a join, filters; a Currency rounding by the exact `DECIMAL` 0.0001.
    #[test]
    fn trino_iterators_related_columns_and_currency_rounding_are_sent_in_the_group_by() {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(reply))).unwrap();
        let port = srv.port();
        let query = |t: &str, schema: &str| {
            format!(
                "let\n    Source = StarburstPresto.Contents(\"127.0.0.1\", {port}),\n    \
                 c = Source{{[Name=\"tpch\",Kind=\"Database\"]}}[Data],\n    \
                 s = c{{[Name=\"{schema}\",Kind=\"Schema\"]}}[Data],\n    \
                 t = s{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]\nin\n    t"
            )
        };
        let start = |measures: &[(&str, &str)], name: &str| {
            let dir = TempDir::new(name);
            let (s, visuals) = session(&dir, "starburst", &query, "shop", measures, |s| {
                s.starburst_settings = Some(crate::StarburstSettings {
                    encrypt: false,
                    password_over_http: true,
                    ..crate::StarburstSettings::default()
                });
                run(
                    s,
                    "source.credentials",
                    json!({"kind": "starburst", "server": "127.0.0.1", "user": USER, "password": PASSWORD}),
                );
            });
            (dir, s, visuals)
        };
        let (_dir, mut s, visuals) = start(MEASURES, "engine-dq-fold-trino");
        check(&mut s, "starburst", &visuals);
        let queries = srv.seen().queries;
        for want in [
            "SUM(CAST(\"QTY\" AS bigint) * \"bicraft_dq_d0_v0\") AS ",
            "FROM \"tpch\".\"shop\".\"product\" WHERE \"PK\" IS NOT NULL) AS \"bicraft_join0\"",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        let count = || srv.seen().queries.iter().filter(|q| is_joined_group(q)).count();
        hostile(&mut s, &visuals[0], &count);

        let (_dir, mut s, _) = start(COMPOSED, "engine-dq-fold-trino-values");
        on_values(&mut s, "starburst", &|| srv.seen().queries, true);

        let (_dir, mut s, visuals) = start(DIVS, "engine-dq-fold-trino-divs");
        check(&mut s, "starburst", &visuals);
        let queries = srv.seen().queries;
        let units = "CAST(CAST((\"AMOUNT\") * 10000 AS bigint) AS double)";
        for want in [units, " * 0.0001)", "CAST(\"PRICE\" AS double)"] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        assert!(queries.iter().all(|q| !q.contains("COLLATE")), "{queries:#?}");
    }
}

mod informix {
    use super::*;
    use bicraft_db2::fake::{self, Col, Reply, Script};
    use bicraft_db2::tls;
    use bicraft_db2::types::sqltype;

    const USER: &str = "ifxreader";
    const PASSWORD: &str = "fold-informix-s3cret";

    /// PostgreSQL's evaluator reading Informix's unquoted lower-case names.
    const IFX: Dialect = Dialect { bare: true, ..PG };

    /// The fake's answer with Informix's types over DRDA: whole numbers `BIGINT`, decimals
    /// `DECIMAL(31, 4)`, doubles `FLOAT`, texts `VARCHAR`.
    fn reply(q: &str) -> Reply {
        if q == bicraft_db2::sql::OBJECTS_INFORMIX {
            let c = |n: &str| Col::new(n, sqltype::CHAR).length(32);
            return Reply::rows(
                &[
                    c("owner"),
                    c("tabname"),
                    Col::new("tabtype", sqltype::CHAR).length(1),
                ],
                &[
                    &[Some("shop"), Some("category"), Some("T")],
                    &[Some("shop"), Some("product"), Some("T")],
                    &[Some("shop"), Some("sales"), Some("T")],
                    &[Some("shop"), Some("segment"), Some("T")],
                ],
            );
        }
        let (cols, out) = match answer(&IFX, q) {
            Ok(a) => a,
            Err(e) => return Reply::error(-201, "42000", &format!("the fake cannot run `{q}`: {e}")),
        };
        let columns = cols
            .iter()
            .map(|(n, t, _)| match t {
                Ty::I => Col::new(n, sqltype::BIGINT),
                Ty::N => Col::new(n, sqltype::INTEGER),
                Ty::F => Col::new(n, sqltype::FLOAT),
                Ty::D => Col::decimal(n, 31, 4),
                Ty::T | Ty::Day | Ty::B => Col::new(n, sqltype::VARCHAR),
            })
            .collect();
        Reply::Rows { columns, rows: out }
    }

    #[test]
    fn informix_iterators_are_sent_in_its_sql_and_equal_the_rows() {
        let srv = fake::start(Script::informix(USER, PASSWORD, "stores", Arc::new(reply))).unwrap();
        let server = srv.server();
        let query = |t: &str, schema: &str| {
            format!(
                "let\n    Source = Informix.Database(\"{server}\", \"stores\"),\n    \
                 t = Source{{[Schema=\"{schema}\",Item=\"{t}\"]}}[Data]\nin\n    t"
            )
        };
        let dir = TempDir::new("engine-dq-fold-informix");
        let (mut s, visuals) = session(&dir, "informix", &query, "shop", MEASURES, |s| {
            s.db2_settings = Some(crate::Db2Settings {
                extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::Db2Settings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": "informix", "server": server, "user": USER, "password": PASSWORD}),
            );
        });
        // the grouped path's values equal the rows' (the fake refuses Db2's constructs)
        check(&mut s, "informix", &visuals);
        let queries = srv.seen().queries;
        for want in [
            // Informix's double, its unquoted lower-case names
            "CAST(\"PRICE\" AS FLOAT)",
            "FROM shop.product WHERE \"PK\" IS NOT NULL) AS bicraft_join0",
        ] {
            assert!(queries.iter().any(|q| q.contains(want)), "{want}\n{queries:#?}");
        }
        assert!(
            queries
                .iter()
                .any(|q| is_joined_group(q) && q.ends_with(" GROUP BY \"GRP\"")),
            "{queries:#?}"
        );
        assert!(!queries.iter().any(|q| fake::not_informix(q)), "{queries:#?}");
    }
}

mod hive {
    use super::*;
    use bicraft_hive::fake::{self, Col, Mode, Reply, Script};
    use bicraft_hive::types::id;

    const USER: &str = "reader";
    const PASSWORD: &str = "fold-hive-s3cret";

    /// The fake's answer with HiveServer2's types: whole numbers `BIGINT` (`INT` for the narrow
    /// ones), decimals `DECIMAL(38, 4)`, doubles `DOUBLE`, texts `STRING`; Spark's and Impala's
    /// `INT` arithmetic wraps past 2^31.
    fn reply(q: &str) -> Reply {
        let (cols, out) = match answer(&DBX, q) {
            Ok(a) => a,
            Err(e) => return Reply::error(40000, "42000", &format!("the fake cannot run `{q}`: {e}")),
        };
        let columns = cols
            .iter()
            .map(|(n, t, _)| match t {
                Ty::I => Col::new(n, id::BIGINT),
                Ty::N => Col::new(n, id::INT),
                Ty::F => Col::new(n, id::DOUBLE),
                Ty::D => Col::decimal(n, 38, 4),
                Ty::T | Ty::Day | Ty::B => Col::new(n, id::STRING),
            })
            .collect();
        Reply::Rows { columns, rows: out }
    }

    /// The visuals of `connector` (`spark`, `impala`, `hivellap`, `azurehivellap`) over the fake
    /// server speaking `mode`, `query(t, server)` the M of table `t`: the grouped, joined query
    /// is sent, and relationships a join cannot follow read the rows.
    fn grouped(connector: &str, mode: Mode, query: &dyn Fn(&str, &str) -> String) {
        let mut script = Script::new(mode, USER, PASSWORD, Arc::new(reply)).tables(&[
            ("shop", "category", "TABLE"),
            ("shop", "product", "TABLE"),
            ("shop", "sales", "TABLE"),
            ("shop", "segment", "TABLE"),
        ]);
        script.polls = 0;
        let srv = fake::start(script).unwrap();
        let server = srv.server();
        let dir = TempDir::new(&format!("engine-dq-fold-{connector}"));
        let query = |t: &str, _db: &str| query(t, &server);
        let (mut s, visuals) = session(&dir, connector, &query, "shop", MEASURES, |s| {
            s.hive_settings = Some(crate::HiveSettings {
                extra_roots: bicraft_hive::pem_certificates(fake::CA_PEM).unwrap(),
                ..crate::HiveSettings::default()
            });
            run(
                s,
                "source.credentials",
                json!({"kind": connector, "server": server, "user": USER, "password": PASSWORD}),
            );
        });
        check(&mut s, connector, &visuals);
        let statements = srv.seen().statements;
        assert!(
            statements.iter().any(|q| is_joined_group(q)
                && q.contains("FROM `shop`.`product`")
                && q.ends_with(" GROUP BY `GRP`")),
            "{statements:#?}"
        );
        let count = || {
            srv.seen()
                .statements
                .iter()
                .filter(|q| is_joined_group(q))
                .count()
        };
        hostile(&mut s, &visuals[0], &count);
    }

    #[test]
    fn spark_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        grouped("spark", Mode::Sasl, &|t, server| {
            format!(
                "let\n    Source = ApacheSpark.Tables(\"{server}\", SparkProtocol.Standard),\n    \
                 t = Source{{[Schema=\"shop\",Item=\"{t}\"]}}[Data]\nin\n    t"
            )
        });
    }

    #[test]
    fn impala_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        grouped("impala", Mode::Sasl, &|t, server| {
            format!(
                "let\n    Source = Impala.Database(\"{server}\", [Implementation=\"2.0\"]),\n    \
                 shop = Source{{[Name=\"shop\",Kind=\"Database\"]}}[Data],\n    \
                 t = shop{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]\nin\n    t"
            )
        });
    }

    #[test]
    fn hive_llap_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        grouped("hivellap", Mode::Sasl, &|t, server| {
            format!(
                "let\n    Source = ApacheHiveLLAP.Database(\"{server}\", \"shop\", HiveProtocol.Standard),\n    \
                 t = Source{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]\nin\n    t"
            )
        });
    }

    #[test]
    fn azure_hive_llap_iterators_of_sums_related_columns_and_filters_are_sent_in_the_group_by() {
        grouped("azurehivellap", Mode::Http, &|t, server| {
            format!(
                "let\n    Source = AzureHiveLLAP.Database(\"{server}\", \"shop\"),\n    \
                 t = Source{{[Name=\"{t}\",Kind=\"Table\"]}}[Data]\nin\n    t"
            )
        });
    }
}
