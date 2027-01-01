//! Every fast path gives the answer of the general evaluator (G285): random small models with the
//! data that breaks assumptions (a snowflake, an inactive and a one-to-one relationship, sometimes
//! many-to-many ones, calculation groups and roles, a second fact, blanks, unmatched and duplicate keys, numbers past 2^53 and next to Currency's limits,
//! dates before 1900, texts equal but for case or trailing spaces, empty tables), and random
//! queries of the shapes the fast paths take and of their near misses.
//!
//! Each query is answered without the storage engine (the reference), with it from cold and from
//! warm caches, with each fast path that has a switch turned off, and by the same model saved and
//! opened again. A failure prints the seed, the query shrunk to its smallest variant that still
//! differs, and the rows of data left once those that do not matter are taken away.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use std::fmt::Write as _;
use std::sync::Arc;

use bicraft_vertipaq::{CellValue, CodedColumn, GrowingColumn, Rows, TextRows};
use serde_json::{Value, json};

use super::super::store::{Codes, ColData, LiteralTable, WaitingColumn};
use super::storage::aggs::set_test_aggregations;
use super::storage_fuzz::Rng;
use super::storage_tests::evaluate;
use crate::Session;
use crate::preview::{compress_again, set_lowered};
use crate::tempdir::TempDir;

#[path = "preview_eval_same_bodies_tests.rs"]
mod bodies;
#[path = "preview_eval_same_inside_tests.rs"]
mod inside;
#[path = "preview_eval_same_outside_tests.rs"]
mod outside;

// ---------------------------------------------------------------------------------------------
// models
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Column {
    name: &'static str,
    ty: &'static str,
    values: Vec<CellValue>,
}

#[derive(Debug, Clone)]
struct Table {
    name: &'static str,
    columns: Vec<Column>,
}

impl Table {
    fn rows(&self) -> usize {
        self.columns.first().map_or(0, |c| c.values.len())
    }
}

/// A model and its data, kept to be rebuilt with fewer rows.
#[derive(Debug, Clone)]
pub(super) struct Data {
    tables: Vec<Table>,
    /// Rows per segment of the packed columns; 0: plain codes.
    pub(super) seg: usize,
    both: bool,
    /// `Team` and `Plans` are related, many-to-many; filtering both ways when it holds `true`.
    many: Option<bool>,
    /// The model has calculation groups.
    calc: bool,
    /// The row filters of each role.
    pub(super) roles: Vec<Vec<(&'static str, &'static str)>>,
    /// The roles filter `Prod` from `Sales` too.
    secured_both: bool,
    /// How the calendar is told to be one.
    calendar: Told,
}

/// How a model tells its calendar.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Told {
    /// Marked as the date table.
    Marked,
    /// Related by its dates alone.
    Related,
    /// Neither: related by a whole number, `Day`.
    Numbered,
    /// Related many-to-many by its dates, which may be on several rows.
    Several,
}

impl Data {
    /// How many rows the sales have.
    pub(super) fn sales(&self) -> usize {
        self.tables
            .iter()
            .find(|t| t.name == "Sales")
            .map_or(0, Table::rows)
    }

    /// The values of a column, by row.
    pub(super) fn values(&self, table: &str, column: &str) -> &[CellValue] {
        let mut tables = self.tables.iter().filter(|t| t.name == table);
        let found = tables.find_map(|t| t.columns.iter().find(|c| c.name == column));
        found.map_or(&[], |c| &c.values)
    }
}

/// A generator that knows what the model has, so that its queries use it.
pub(super) struct Draw {
    pub(super) r: Rng,
    many: bool,
    calc: bool,
    /// The calendar has a relationship to the day of shipping.
    shipped: bool,
}

impl Draw {
    pub(super) fn of(r: Rng, d: &Data) -> Draw {
        Draw {
            r,
            many: d.many.is_some(),
            calc: d.calc,
            shipped: d.calendar != Told::Numbered,
        }
    }

    /// Whether the model has many-to-many relationships.
    pub(super) fn has_many(&self) -> bool {
        self.many
    }

    /// Whether the calendar has a relationship to the day of shipping.
    pub(super) fn ships(&self) -> bool {
        self.shipped
    }

    /// A column to group by.
    pub(super) fn group(&mut self) -> &'static str {
        if self.calc && self.r.chance(15) {
            return self.r.pick::<&str>(&["Calc[Name]", "Calc[Name]", "Sign[Name]"]);
        }
        if self.many && self.r.chance(20) {
            return self
                .r
                .pick::<&str>(&["Team[Squad]", "Team[Tag]", "Team[Size]", "Plans[Month]"]);
        }
        self.r.pick::<&str>(GROUPS)
    }

    /// A measure of the model.
    fn measure(&mut self) -> &'static str {
        if self.many && self.r.chance(12) {
            return "Aims";
        }
        self.r.pick(MEASURES).0
    }
}

impl std::ops::Deref for Draw {
    type Target = Rng;
    fn deref(&self) -> &Rng {
        &self.r
    }
}

impl std::ops::DerefMut for Draw {
    fn deref_mut(&mut self) -> &mut Rng {
        &mut self.r
    }
}

fn null() -> CellValue {
    CellValue::Null
}

pub(super) fn text(s: impl Into<String>) -> CellValue {
    CellValue::Text(s.into())
}

/// How wild the numbers of a model are. Their sums are exact in any order, but for thirds: an
/// order by a sum is then the same whichever way its rows are added.
#[derive(Clone, Copy, PartialEq)]
enum Numbers {
    Plain,
    Large,
    /// Whole numbers past 2^53, some past half of what 64 bits hold.
    Huge,
    Fractions,
    Thirds,
}

/// The first of the identifiers of 19 digits.
const BIG_ID: i64 = (1 << 60) + 1;

fn whole(r: &mut Rng, n: Numbers) -> i64 {
    match n {
        Numbers::Huge if r.chance(60) => *r.pick(&[
            9_007_199_254_740_993,
            -9_007_199_254_740_993,
            1_234_567_890_123_456_781,
            1_234_567_890_123_456_782,
            -1_234_567_890_123_456_783,
            8_999_999_999_999_999,
            9_000_000_000_000_001,
            (1 << 62) + 1,
        ]),
        Numbers::Large if r.chance(30) => *r.pick(&[1 << 33, -(1 << 33), 1_000_000_007, -999_999_937]),
        _ => r.below(13) as i64 - 4,
    }
}

fn currency(r: &mut Rng, n: Numbers) -> i64 {
    match n {
        // (the last ones add up past the most Currency holds, an error every way gives)
        Numbers::Large if r.chance(20) => *r.pick(&[
            45_035_996_273_704_971,
            -45_035_996_273_704_971,
            -7,
            -7,
            1,
            900_000_000_000_000_001,
            // (of the same double)
            900_000_000_000_000_002,
        ]),
        Numbers::Fractions | Numbers::Thirds => r.below(2_000_003) as i64 - 700_000,
        _ => (r.below(500) as i64 - 100) * 10_000,
    }
}

fn double(r: &mut Rng, n: Numbers) -> f64 {
    match n {
        Numbers::Plain | Numbers::Huge => r.below(40) as f64 - 8.0,
        Numbers::Large => *r.pick(&[1.073_741_824e9, -1.073_741_824e9, 0.0625, -0.0, 0.0, 2.0, 3.5]),
        Numbers::Fractions => (r.below(1 << 30) as f64) / 1024.0 - 5.0e5,
        Numbers::Thirds => (r.below(1 << 30) as f64) / 7.0 - 5.0e7,
    }
}

/// The spellings of a few texts, some equal but for case or trailing spaces.
const SPELLINGS: &[&str] = &[
    "Ab", "ab", "AB ", "é", "É", "straße", "strasse", "", " ", "x", "x ", "X", "Zz", "1", "01", "ﬁ", "fi",
];

fn data(r: &mut Rng, exact: bool) -> Data {
    let rows = match r.below(10) {
        0 => 0,
        1 => 1 + r.below(5),
        2 => 63 + r.below(3),
        _ => 70 + r.below(330),
    };
    // (`BICRAFT_FUZZ_ROWS`: every model has about so many, which cross the sizes of the program)
    let rows = match var("BICRAFT_FUZZ_ROWS", 0) {
        0 => rows,
        n => n + rows % 3,
    };
    data_of(r, exact, rows)
}

/// A random model.
pub(super) fn random(r: &mut Rng) -> Data {
    data(r, false)
}

/// [`plain`] with `rows` rows of sales.
pub(super) fn of_rows(r: &mut Rng, rows: u64) -> Data {
    Data {
        calc: false,
        roles: Vec::new(),
        ..data_of(r, false, rows)
    }
}

/// A random model without calculation groups nor roles.
pub(super) fn plain(r: &mut Rng) -> Data {
    Data {
        calc: false,
        roles: Vec::new(),
        ..data(r, false)
    }
}

/// A model of `rows` sales and more than ten products, without calculation groups nor roles: the first from `seed` on.
pub(super) fn with_products(seed: u64, rows: u64) -> Data {
    let of = |k: u64, rows: u64| Data {
        calc: false,
        roles: Vec::new(),
        ..data_of(&mut Rng(seed.wrapping_add(k)), false, rows)
    };
    let products = |d: &Data| {
        d.tables.iter().find(|t| t.name == "Prod").unwrap().columns[0]
            .values
            .len()
    };
    let k = (0..).find(|k| products(&of(*k, 1)) > 10).unwrap();
    of(k, rows)
}

/// The start of the texts a role hides in the models of [`several`].
pub(super) const HIDDEN: &str = "hidden";

/// A random model without calculation groups whose rows lead to several members in every way a model has: a
/// many-to-many relationship filtered one way or both, one filtered both ways, dates on several rows of the
/// calendar. `held`: its readers are held to roles, some by their name ([`view_as_reader`]).
pub(super) fn several(r: &mut Rng, held: bool) -> Data {
    let mut d = loop {
        let d = data(r, false);
        if d.roles.is_empty() != held {
            break d;
        }
    };
    d.calc = false;
    d.many = Some(r.chance(60));
    d.both |= r.chance(40);
    if r.chance(30) && !(held && d.both) {
        d.calendar = Told::Several;
        let cal = d.tables.iter_mut().find(|t| t.name == "Cal").unwrap();
        let dates = &mut cal.columns[0].values;
        for k in (1..dates.len()).filter(|_| r.chance(20)) {
            dates[k] = dates[k - 1].clone();
        }
    }
    if held && r.chance(40) {
        let by_name = [
            ("Team", "Team[Squad] = USERPRINCIPALNAME() || Team[Size] > 2"),
            ("Prod", "Prod[Name] <> USERNAME()"),
            ("Sales", "Sales[Tag] <> USERPRINCIPALNAME()"),
        ];
        d.secured_both = false;
        d.roles[0].push(*r.pick(&by_name));
    }
    d
}

/// The same, where texts that start by [`HIDDEN`] are on rows the one role hides, in three tables.
pub(super) fn hiding(r: &mut Rng) -> Data {
    let mut d = several(r, true);
    d.secured_both = false;
    for (table, column) in [("Prod", 2), ("Sales", 6), ("Team", 1)] {
        let t = d.tables.iter_mut().find(|t| t.name == table).unwrap();
        for v in &mut t.columns[column].values {
            if r.chance(30) {
                *v = text(format!("{HIDDEN} {}", r.below(4)));
            }
        }
    }
    let filters = [
        ("Prod", "LEFT(Prod[Name], 6) <> \"hidden\""),
        ("Sales", "LEFT(Sales[Tag], 6) <> \"hidden\""),
        ("Team", "LEFT(Team[Squad], LEN(USERNAME()) + 4) <> \"hidden\""),
    ];
    d.roles = vec![filters.to_vec()];
    d
}

/// `d` where the row `i` of `Sales` has the tag `of(i)`.
pub(super) fn tagged(mut d: Data, of: impl Fn(usize) -> String) -> Data {
    let sales = d.tables.iter_mut().find(|t| t.name == "Sales").unwrap();
    for (i, v) in sales.columns[6].values.iter_mut().enumerate() {
        *v = text(of(i));
    }
    d
}

/// `d` where the row `i` of `Sales` has the value `of(i)` in `column`.
pub(super) fn filled(mut d: Data, column: &str, of: impl Fn(usize) -> CellValue) -> Data {
    let sales = d.tables.iter_mut().find(|t| t.name == "Sales").unwrap();
    let c = sales.columns.iter_mut().find(|c| c.name == column).unwrap();
    for (i, v) in c.values.iter_mut().enumerate() {
        *v = of(i);
    }
    d
}

/// Gives `f` the values of each column of `d`, by its table, its name and its type; a table has as many rows as the
/// shortest of its columns then.
pub(super) fn each_column(d: &mut Data, mut f: impl FnMut(&str, &str, &str, &mut Vec<CellValue>)) {
    for t in &mut d.tables {
        for c in &mut t.columns {
            f(t.name, c.name, c.ty, &mut c.values);
        }
        let least = t.columns.iter().map(|c| c.values.len()).min().unwrap_or(0);
        t.columns.iter_mut().for_each(|c| c.values.truncate(least));
    }
}

/// Every evaluation of `s` from now on is of a reader named `ab`, held to the roles of `d` when it has some.
pub(super) fn view_as_reader(s: &mut Session, d: &Data) {
    if !d.roles.is_empty() {
        let roles: Vec<_> = ROLES.iter().take(d.roles.len()).collect();
        run(
            s,
            "view.interact",
            json!({"action": "view_as", "roles": roles, "user": "ab"}),
        );
    }
}

/// [`plain`] where, one time of two, more columns hold what a type or a value alone can spoil: whole numbers
/// past 2^53, amounts next to the most Currency holds, texts of which some are numbers.
pub(super) fn wider(r: &mut Rng) -> Data {
    let mut d = plain(r);
    if r.chance(50) {
        widen(r, &mut d);
    }
    d
}

/// [`wider`] with `rows` rows of sales, one time of three with rows that lead to several members.
pub(super) fn wider_of_rows(r: &mut Rng, rows: u64) -> Data {
    let mut d = of_rows(r, rows);
    if r.chance(33) {
        d.many = Some(r.chance(60));
    }
    if r.chance(50) {
        widen(r, &mut d);
    }
    d
}

/// A random model with what the others have apart: several members in every way, calculation groups, roles, large numbers.
pub(super) fn whole_of_them(r: &mut Rng) -> Data {
    let held = r.chance(45);
    let mut d = match r.chance(70) {
        true => several(r, held),
        false => random(r),
    };
    d.calc |= r.chance(40);
    if r.chance(35) {
        widen(r, &mut d);
    }
    d
}

/// Puts in columns of `d` what a type or a value alone can spoil ([`wider`]).
fn widen(r: &mut Rng, d: &mut Data) {
    let big = |r: &mut Rng| CellValue::Int(whole(r, Numbers::Huge));
    let amount = |r: &mut Rng| CellValue::Decimal(currency(r, Numbers::Large));
    let written = |r: &mut Rng| match r.chance(85) {
        true => text(*r.pick(&["1", "01", "2.5", "-3", "0", "12", "1e3"])),
        false => blank_text(r, 0),
    };
    type Change<'a> = (&'a str, &'a str, u64, &'a dyn Fn(&mut Rng) -> CellValue);
    let changes: [Change; 7] = [
        ("Sales", "Qty", 45, &big),
        ("Info", "Grade", 25, &big),
        ("Team", "Size", 25, &big),
        ("Sales", "Amount", 20, &amount),
        ("Prod", "Price", 20, &amount),
        ("Sales", "Tag", 30, &written),
        ("Prod", "Name", 30, &written),
    ];
    for (table, column, chance, of) in changes {
        if !r.chance(chance) {
            continue;
        }
        let t = d.tables.iter_mut().filter(|t| t.name == table);
        let c = t.flat_map(|t| &mut t.columns).filter(|c| c.name == column);
        for v in c.flat_map(|c| &mut c.values).filter(|v| **v != CellValue::Null) {
            *v = of(r);
        }
    }
}

/// A model of `rows` sales.
fn data_of(r: &mut Rng, exact: bool, rows: u64) -> Data {
    let last = if exact { Numbers::Plain } else { Numbers::Thirds };
    let numbers = *r.pick(&[
        Numbers::Plain,
        Numbers::Plain,
        Numbers::Fractions,
        Numbers::Large,
        Numbers::Huge,
        last,
    ]);
    // (large numbers in one column of the sales, so that no product of two loses its last digits)
    let large = r.below(3);
    let of = |k: u64| match numbers {
        Numbers::Large if k != large => Numbers::Plain,
        Numbers::Huge if k != 0 => Numbers::Plain,
        n => n,
    };
    // identifiers of 19 digits now and then, neighbours that share their double
    let (first, step) = *r.pick(&[(-6, 3), (-6, 3), (-6, 3), (BIG_ID, 1), (BIG_ID, 1_024)]);
    let id = |k: u64| CellValue::Int(first + k as i64 * step);
    let blanks = *r.pick(&[0u64, 0, 5, 30]);
    let orphans = *r.pick(&[0u64, 0, 4, 25]);
    let blank = |r: &mut Rng, v: CellValue| if r.chance(blanks) { CellValue::Null } else { v };

    // Cat: the far end of the snowflake
    let cats = r.below(5);
    let mut cat = [Vec::new(), Vec::new(), Vec::new()];
    for k in 0..cats {
        cat[0].push(text(["K0", "k1", "K2 b", "é", "K4"][k as usize]));
        cat[1].push(blank_text(r, blanks));
        let rank = CellValue::Int(r.below(3) as i64);
        cat[2].push(blank(r, rank));
    }
    // Prod
    let prods = match r.below(8) {
        0 => 0,
        _ => 1 + r.below(24),
    };
    // (`BICRAFT_FUZZ_MEMBERS`: up to so many products, and one time of two as many tags)
    let members = var("BICRAFT_FUZZ_MEMBERS", 0);
    let prods = if members > 0 { 1 + r.below(members) } else { prods };
    let tags = if members > 0 && r.chance(50) { members } else { 0 };
    let mut prod: [Vec<CellValue>; 5] = Default::default();
    for k in 0..prods {
        prod[0].push(id(k));
        let key = if r.chance(orphans) {
            text("none")
        } else {
            text(*r.pick(&["K0", "K1", "k0", "K2 B", "É", "é", "K4"]))
        };
        prod[1].push(blank(r, key));
        prod[2].push(blank_text(r, blanks));
        let price = currency(r, of(3));
        prod[3].push(blank(r, CellValue::Decimal(price)));
        let size = double(r, of(3));
        prod[4].push(blank(r, CellValue::Real(size)));
    }
    // Info: one row per product, some products without one and some rows without a product
    let mut info = [Vec::new(), Vec::new()];
    for k in 0..prods {
        if r.chance(80) {
            // (one without a product: between two identifiers, or past them all)
            let orphan = if step > 1 { 1 } else { 5_000 };
            info[0].push(CellValue::Int(
                first + k as i64 * step + if r.chance(orphans) { orphan } else { 0 },
            ));
            let grade = CellValue::Int(r.below(4) as i64);
            info[1].push(blank(r, grade));
        }
    }
    // Cal: every day of a stretch, sometimes from before 1900
    let from = *r.pick(&[44_180.0f64, 44_180.0, 43_880.0, -45.0, 20.0]);
    let days = 30 + r.below(120) * r.pick(&[1, 1, 1, 4]);
    let mut cal: [Vec<CellValue>; 3] = Default::default();
    for d in 0..days {
        let (y, m, _) = super::ymd(from as i64 + d as i64);
        cal[0].push(CellValue::DateTime(from + d as f64));
        cal[1].push(CellValue::Int(y));
        cal[2].push(CellValue::Int(m));
    }
    // Sales and Stock
    let sorted = r.chance(30);
    let hours = r.chance(15);
    let mut f: [Vec<CellValue>; 8] = Default::default();
    let product = |r: &mut Rng| {
        let k = if r.chance(orphans) {
            2_000 + r.below(2)
        } else {
            r.below(prods.max(1))
        };
        blank(r, id(k))
    };
    for k in 0..rows {
        let day = if sorted { k * days / rows } else { r.below(days) };
        let late = if r.chance(orphans) { 10_000.0 } else { 0.0 };
        let hour = if hours && r.chance(20) { 0.25 } else { 0.0 };
        let day = CellValue::DateTime(from + day as f64 + late + hour);
        f[0].push(blank(r, day));
        let ship = CellValue::DateTime(from + r.below(days) as f64);
        f[1].push(blank(r, ship));
        let p = product(r);
        f[2].push(p);
        let q = whole(r, of(0));
        f[3].push(blank(r, CellValue::Int(q)));
        let a = currency(r, of(1));
        f[4].push(blank(r, CellValue::Decimal(a)));
        let w = double(r, of(2));
        f[5].push(blank(r, CellValue::Real(w)));
        f[6].push(match tags {
            0 => blank_text(r, blanks),
            n => text(format!("t{}", r.below(n))),
        });
        let b = r.chance(50);
        f[7].push(blank(r, CellValue::Bool(b)));
    }
    let mut g: [Vec<CellValue>; 3] = Default::default();
    for _ in 0..r.below(120) {
        g[0].push(product(r));
        let d = CellValue::DateTime(from + r.below(days) as f64);
        g[1].push(blank(r, d));
        let v = whole(r, Numbers::Plain);
        g[2].push(blank(r, CellValue::Int(v)));
    }
    // Team: several rows per tag, some tags without one; Plans: several rows per month
    let mut team: [Vec<CellValue>; 3] = Default::default();
    for _ in 0..r.below(14) {
        team[0].push(blank_text(r, blanks));
        team[1].push(blank_text(r, blanks));
        let n = CellValue::Int(r.below(5) as i64);
        team[2].push(blank(r, n));
    }
    let mut goal: [Vec<CellValue>; 2] = Default::default();
    for _ in 0..r.below(20) {
        let m = CellValue::Int(1 + r.below(13) as i64);
        goal[0].push(blank(r, m));
        let aim = CellValue::Int(r.below(90) as i64);
        goal[1].push(blank(r, aim));
    }
    let many = r.chance(40).then(|| r.chance(40));
    let calc = r.chance(30);
    let roles: Vec<Vec<_>> = match r.below(10) {
        0..=5 => Vec::new(),
        n => (0..if n == 9 { 2 } else { 1 })
            .map(|_| (0..1 + r.below(2)).map(|_| *r.pick(ROLE_FILTERS)).collect())
            .collect(),
    };
    let both = r.chance(25);
    // (the engine refuses security both ways into a table a role filters)
    let secured_both = both && roles.iter().flatten().all(|(t, _)| *t != "Prod") && r.chance(50);
    let table = |name, cols: Vec<(&'static str, &'static str, Vec<CellValue>)>| Table {
        name,
        columns: cols
            .into_iter()
            .map(|(name, ty, values)| Column { name, ty, values })
            .collect(),
    };
    let [c0, c1, c2] = cat;
    let [p0, p1, p2, p3, p4] = prod;
    let [i0, i1] = info;
    let [d0, d1, d2] = cal;
    let [f0, f1, f2, f3, f4, f5, f6, f7] = f;
    let [g0, g1, g2] = g;
    let [t0, t1, t2] = team;
    let [m0, m1] = goal;
    Data {
        tables: vec![
            table(
                "Cat",
                vec![
                    ("Key", "string", c0),
                    ("Name", "string", c1),
                    ("Rank", "int64", c2),
                ],
            ),
            table(
                "Prod",
                vec![
                    ("Id", "int64", p0),
                    ("Cat", "string", p1),
                    ("Name", "string", p2),
                    ("Price", "decimal", p3),
                    ("Size", "double", p4),
                ],
            ),
            table("Info", vec![("Id", "int64", i0), ("Grade", "int64", i1)]),
            table(
                "Cal",
                vec![
                    ("Date", "dateTime", d0),
                    ("Year", "int64", d1),
                    ("Month", "int64", d2),
                ],
            ),
            table(
                "Sales",
                vec![
                    ("Date", "dateTime", f0),
                    ("Ship", "dateTime", f1),
                    ("Prod", "int64", f2),
                    ("Qty", "int64", f3),
                    ("Amount", "decimal", f4),
                    ("Weight", "double", f5),
                    ("Tag", "string", f6),
                    ("Paid", "boolean", f7),
                ],
            ),
            table(
                "Stock",
                vec![
                    ("Prod", "int64", g0),
                    ("Date", "dateTime", g1),
                    ("Level", "int64", g2),
                ],
            ),
            table(
                "Team",
                vec![
                    ("Tag", "string", t0),
                    ("Squad", "string", t1),
                    ("Size", "int64", t2),
                ],
            ),
            table("Plans", vec![("Month", "int64", m0), ("Aim", "int64", m1)]),
        ],
        seg: *r.pick(&[0usize, 7, 64, 257, 65_536]),
        both,
        many,
        calc,
        roles,
        secured_both,
        calendar: Told::Marked,
    }
}

/// Row filters of roles.
const ROLE_FILTERS: &[(&str, &str)] = &[
    ("Prod", "Prod[Name] = \"ab\" || Prod[Name] = \"x\""),
    ("Prod", "Prod[Id] > 10"),
    ("Prod", "Prod[Price] > 0 || ISBLANK(Prod[Price])"),
    ("Prod", "NOT ISBLANK(Prod[Cat])"),
    ("Cat", "Cat[Rank] <> 1"),
    ("Cat", "Cat[Name] = \"x\""),
    ("Sales", "Sales[Qty] > 0"),
    ("Sales", "Sales[Tag] <> \"x\""),
    ("Sales", "Sales[Paid]"),
    ("Sales", "FALSE()"),
    ("Cal", "Cal[Month] <= 3"),
    ("Cal", "Cal[Year] = 2021"),
    ("Info", "Info[Grade] >= 1"),
    ("Stock", "Stock[Level] > 0"),
    ("Team", "Team[Squad] <> \"ab\""),
    ("Plans", "Plans[Aim] > 20"),
];

/// The calculation items of the groups `Calc` and `Sign`.
const ITEMS: &[(&str, &str, &str)] = &[
    ("Calc", "Now", "SELECTEDMEASURE()"),
    (
        "Calc",
        "To date",
        "CALCULATE(SELECTEDMEASURE(), DATESYTD(Cal[Date]))",
    ),
    ("Calc", "Twice", "2 * SELECTEDMEASURE()"),
    (
        "Calc",
        "Part",
        "DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALL(Prod)))",
    ),
    (
        "Calc",
        "Units",
        "IF(ISSELECTEDMEASURE([Units]), SELECTEDMEASURE() + 1, LEN(SELECTEDMEASURENAME()))",
    ),
    ("Calc", "Large", "IF(SELECTEDMEASURE() > 10, SELECTEDMEASURE())"),
    (
        "Calc",
        "Tagged",
        "CALCULATE(SELECTEDMEASURE(), Sales[Tag] = \"ab\")",
    ),
    // (a measure of another table, and the selected one over rows)
    ("Calc", "With stock", "SELECTEDMEASURE() + [Held]"),
    ("Calc", "By tag", "SUMX(VALUES(Sales[Paid]), SELECTEDMEASURE())"),
    ("Sign", "Less", "-SELECTEDMEASURE()"),
    (
        "Sign",
        "Paid",
        "CALCULATE(SELECTEDMEASURE(), Sales[Paid] = TRUE())",
    ),
];

fn blank_text(r: &mut Rng, blanks: u64) -> CellValue {
    if r.chance(blanks) {
        null()
    } else {
        text(*r.pick(SPELLINGS))
    }
}

/// The measures of every model.
const MEASURES: &[(&str, &str)] = &[
    ("Amt", "SUM(Sales[Amount])"),
    ("Units", "SUM(Sales[Qty])"),
    ("Mass", "SUM(Sales[Weight])"),
    ("Lines", "COUNTROWS(Sales)"),
    ("Buyers", "DISTINCTCOUNT(Sales[Tag])"),
    ("Net", "[Amt] - 2 * [Units]"),
    ("Mean", "DIVIDE([Amt], [Units])"),
    ("Share", "DIVIDE([Units], CALCULATE([Units], ALL(Prod)))"),
    (
        "Shipped",
        "CALCULATE([Units], USERELATIONSHIP(Sales[Ship], Cal[Date]))",
    ),
    ("YTD", "TOTALYTD([Units], Cal[Date])"),
    (
        "Running",
        "CALCULATE([Amt], FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Cal[Date])))",
    ),
    ("Before", "CALCULATE([Units], SAMEPERIODLASTYEAR(Cal[Date]))"),
    ("Held", "SUM(Stock[Level])"),
    (
        "Place",
        "IF(HASONEVALUE(Prod[Name]), RANKX(ALL(Prod[Name]), [Units]))",
    ),
    ("Worth", "SUMX(Sales, Sales[Qty] * RELATED(Prod[Price]))"),
    ("Some", "COUNTROWS(FILTER(Sales, Sales[Qty] > 1))"),
    ("Rate", "VAR a = [Amt] VAR u = [Units] RETURN DIVIDE(a, u)"),
];

/// A measure that is never blank, which [`list`] filters by.
const ALWAYS: (&str, &str) = ("Always", "COUNTROWS(Sales) + 0");

/// The steps that make the model of `d`, its tables' data written in M when `literal`.
pub(super) fn steps(d: &Data, literal: bool) -> Vec<(&'static str, Value)> {
    let mut steps = vec![("model.new", json!({"name": "Same", "culture": "en-US"}))];
    for t in &d.tables {
        let m = if literal {
            m_table(t)
        } else {
            "#table({}, {})".to_string()
        };
        steps.push((
            "table.add",
            json!({"name": t.name, "partition": {"source_type": "m", "expression": m}}),
        ));
        for c in &t.columns {
            steps.push((
                "column.add",
                json!({"table": t.name, "name": c.name, "data_type": c.ty}),
            ));
        }
    }
    if d.calendar == Told::Marked {
        steps.push((
            "table.set",
            json!({"name": "Cal", "data_category": "Time", "key_column": "Date"}),
        ));
    }
    let both = if d.both { "both" } else { "single" };
    steps.extend([
        (
            "relationship.add",
            json!({"from": "Sales[Date]", "to": "Cal[Date]"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Ship]", "to": "Cal[Date]", "active": false}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Prod]", "to": "Prod[Id]", "cross_filter": both,
                   "security_filtering": if d.secured_both { "both" } else { "single" }}),
        ),
        (
            "relationship.add",
            json!({"from": "Stock[Prod]", "to": "Prod[Id]"}),
        ),
        (
            "relationship.add",
            json!({"from": "Stock[Date]", "to": "Cal[Date]"}),
        ),
        ("relationship.add", json!({"from": "Prod[Cat]", "to": "Cat[Key]"})),
        (
            "relationship.add",
            json!({"from": "Info[Id]", "to": "Prod[Id]", "from_cardinality": "one", "to_cardinality": "one"}),
        ),
    ]);
    if d.calendar == Told::Numbered {
        // (the dates of the calendar in no relationship: a filter on them is one on a column as any other)
        steps.retain(|(_, p)| p["from"] != "Sales[Ship]");
        for (_, p) in &mut steps {
            if p["to"] == "Cal[Date]" {
                p["from"] = json!(p["from"].as_str().unwrap().replace("[Date]", "[Day]"));
                p["to"] = json!("Cal[Day]");
            }
        }
    }
    if d.calendar == Told::Several {
        for (_, p) in steps.iter_mut().filter(|(_, p)| p["to"] == "Cal[Date]") {
            p["from_cardinality"] = json!("many");
            p["to_cardinality"] = json!("many");
            p["cross_filter"] = json!("single");
        }
    }
    for (name, dax) in MEASURES.iter().chain([&ALWAYS]) {
        if d.calendar == Told::Numbered && *name == "Shipped" {
            continue;
        }
        steps.push((
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax}),
        ));
    }
    if let Some(both) = d.many {
        let cross = if both { "both" } else { "single" };
        steps.extend([
            (
                "relationship.add",
                json!({"from": "Sales[Tag]", "to": "Team[Tag]", "from_cardinality": "many",
                       "to_cardinality": "many", "cross_filter": cross}),
            ),
            (
                "relationship.add",
                json!({"from": "Plans[Month]", "to": "Cal[Month]", "from_cardinality": "many",
                       "to_cardinality": "many", "cross_filter": "single"}),
            ),
            (
                "measure.add",
                json!({"table": "Plans", "name": "Aims", "expression": "SUM(Plans[Aim])"}),
            ),
        ]);
    }
    if d.calc {
        for g in ["Calc", "Sign"] {
            steps.push(("calculation_group.add", json!({"name": g})));
        }
        for (group, name, dax) in ITEMS {
            steps.push((
                "calculation_item.add",
                json!({"group": group, "name": name, "expression": dax}),
            ));
        }
        // what applies while nothing, or several items, are selected (half of the models: told
        // by their rows, so that the models of a seed stay what they were)
        let rows = d.tables.iter().find(|t| t.name == "Sales").map_or(0, Table::rows);
        if rows % 2 == 1 {
            steps.push((
                "calculation_group.set",
                json!({"name": "Sign",
                       "no_selection_expression": "CALCULATE(SELECTEDMEASURE(), Sales[Tag] <> \"x\") + 1",
                       "multiple_or_empty_selection_expression": "SELECTEDMEASURE() + [Held]"}),
            ));
        }
    }
    for (role, filters) in ROLES.iter().zip(&d.roles) {
        steps.push(("role.add", json!({"name": role})));
        for (table, dax) in filters {
            steps.push((
                "role.set_filter",
                json!({"role": role, "table": table, "filter_expression": dax}),
            ));
        }
    }
    steps
}

const ROLES: &[&str] = &["First", "Second"];

/// Every evaluation of `s` from now on reads the rows the roles of `d` keep, or all of them.
pub(super) fn view(s: &mut Session, d: &Data, secured: bool) {
    if d.roles.is_empty() {
        return;
    }
    let roles = secured.then(|| ROLES.iter().take(d.roles.len()).collect::<Vec<_>>());
    run(s, "view.interact", json!({"action": "view_as", "roles": roles}));
}

pub(super) fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// The model of `d`, its columns put in memory.
pub(super) fn session(d: &Data) -> Session {
    let mut s = Session::new();
    for (id, p) in steps(d, false) {
        run(&mut s, id, p);
    }
    number_rows(&mut s);
    inject(&s, d);
    s
}

/// Puts a row number before the columns of each table, as in a stored model: a column without values.
fn number_rows(s: &mut Session) {
    for t in &mut s.model.as_mut().unwrap().tables {
        let mut rows = bicraft_model::Column {
            name: "RowNumber-2662979B".into(),
            data_type: bicraft_model::DataType::Int64,
            is_hidden: true,
            ..Default::default()
        };
        rows.extra.insert("type".into(), json!("rowNumber"));
        t.columns.insert(0, rows);
    }
}

/// Puts the data of `d` in `s`, texts as a refresh stores them.
pub(super) fn inject(s: &Session, d: &Data) {
    let model = s.model.clone().unwrap();
    for t in &d.tables {
        let cols = t
            .columns
            .iter()
            .map(|c| {
                let stored = crate::datasrc::stored_values(&model, true, &c.values);
                let mut col = ColData::from_stored(stored).unwrap();
                if d.seg > 0 {
                    col.codes = Codes::pack(&col, d.seg);
                }
                (c.name.to_string(), col)
            })
            .collect();
        super::super::inject_table(s, t.name, t.rows(), cols);
    }
}

/// Puts the data of `d` in `s` as an import leaves them: the rows of each column wait to be numbered, read in chunks.
/// The columns are given too, to be made ready by whoever wants them so. `chunk`: the rows of one, fewest.
pub(super) fn inject_waiting(s: &Session, d: &Data, r: &mut Rng, chunk: usize) -> Vec<Arc<WaitingColumn>> {
    let model = s.model.clone().unwrap();
    let storage = crate::datasrc::text_storage(&model, true);
    let mut all = Vec::new();
    for t in &d.tables {
        let mut table = LiteralTable::of(t.rows(), std::collections::HashMap::new());
        for c in &t.columns {
            let mut column = GrowingColumn::default();
            let mut rest = c.values.as_slice();
            while !rest.is_empty() {
                let (now, after) = {
                    // (a short one first: its rows are numbered as they come, those after them are not)
                    let chunk = if column.is_empty() {
                        chunk.div_ceil(4)
                    } else {
                        chunk
                    };
                    rest.split_at((chunk + r.below(200) as usize).min(rest.len()))
                };
                let run = &crate::pbix_struct::on_pool;
                match numbers_as_rows(c.ty, now) {
                    Some(rows) => column.append_later(rows, run).unwrap(),
                    None => {
                        let mut coded = CodedColumn::default();
                        now.iter().for_each(|v| coded.push(v.clone()).unwrap());
                        column.append_coded_later(coded, run).unwrap();
                    }
                }
                rest = after;
            }
            let waiting = Arc::new(WaitingColumn::new(column, storage));
            all.push(Arc::clone(&waiting));
            table.waiting.insert(c.name.to_lowercase(), waiting);
        }
        super::super::inject_literal(s, t.name, table);
    }
    all
}

thread_local! {
    /// Whether [`inject_waiting`] gives texts as a file's reader does, by row.
    pub(super) static TEXTS_AS_ROWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `values` as the rows of a column of numbers of the type `ty`; `None`: another type.
fn numbers_as_rows(ty: &str, values: &[CellValue]) -> Option<Rows> {
    if TEXTS_AS_ROWS.with(std::cell::Cell::get) && values.iter().any(|v| matches!(v, CellValue::Text(_))) {
        let mut rows = bicraft_vertipaq::TextRows::with_capacity(values.len());
        for v in values {
            match v {
                CellValue::Text(t) => assert!(rows.push(t)),
                _ => rows.push_blank(),
            }
        }
        return Some(Rows::Texts(rows));
    }
    let blank = || {
        values
            .iter()
            .map(|v| matches!(v, CellValue::Null))
            .collect::<Vec<bool>>()
    };
    let whole = || {
        let of = |v: &CellValue| match v {
            CellValue::Int(n) | CellValue::Decimal(n) => *n,
            _ => 0,
        };
        values.iter().map(of).collect::<Vec<i64>>()
    };
    let real = || {
        let of = |v: &CellValue| match v {
            CellValue::Real(x) | CellValue::DateTime(x) => *x,
            _ => 0.0,
        };
        values.iter().map(of).collect::<Vec<f64>>()
    };
    Some(match ty {
        "int64" => Rows::Int(whole(), blank()),
        "decimal" => Rows::Decimal(whole(), blank()),
        "double" => Rows::Real(real(), blank()),
        "dateTime" => Rows::DateTime(real(), blank()),
        // (as a page of a Parquet file has them: the length of each before it, which may be a letter or a digit)
        "string" => {
            let (mut bytes, mut ends, mut marks) = (String::new(), Vec::new(), 0u8);
            for v in values {
                let CellValue::Text(t) = v else { continue };
                bytes.push(char::from(t.len() as u8 + b'0' - 1));
                bytes.push_str("\0\0\0");
                bytes.push_str(t);
                ends.push(bytes.len() as u32);
                marks |= bicraft_vertipaq::text_marks(t.as_bytes());
            }
            let held = |row: usize| !matches!(values[row], CellValue::Null);
            Rows::Texts(TextRows::of_pages(bytes.into(), (ends, marks), (0, 4), values.len(), held).unwrap())
        }
        _ => return None,
    })
}

/// `t` written as an M table.
fn m_table(t: &Table) -> String {
    let types: Vec<String> = t
        .columns
        .iter()
        .map(|c| {
            let ty = match c.ty {
                "int64" => "Int64.Type",
                "decimal" => "Currency.Type",
                "double" => "Double.Type",
                "dateTime" => "datetime",
                "boolean" => "logical",
                _ => "text",
            };
            format!("{} = {ty}", c.name)
        })
        .collect();
    let mut m = format!("#table(type table [{}], {{", types.join(", "));
    for row in 0..t.rows() {
        let cells: Vec<String> = t.columns.iter().map(|c| m_value(&c.values[row])).collect();
        let _ = write!(m, "{}{{{}}}", if row == 0 { "" } else { ", " }, cells.join(", "));
    }
    m.push_str("})");
    m
}

fn m_value(v: &CellValue) -> String {
    match v {
        CellValue::Null => "null".into(),
        // (a number of M is a double: a whole number past 2^53 is read from text)
        CellValue::Int(n) => format!("Int64.From(\"{n}\")"),
        CellValue::Real(x) => format!("{x:e}"),
        CellValue::Decimal(n) => {
            let sign = if *n < 0 { "-" } else { "" };
            let u = n.unsigned_abs();
            format!(
                "Currency.From(\"{sign}{}.{:04}\", \"en-US\")",
                u / 10_000,
                u % 10_000
            )
        }
        CellValue::DateTime(x) => {
            let (y, m, d) = super::ymd(x.floor() as i64);
            let hour = ((x - x.floor()) * 24.0).round();
            format!("#datetime({y}, {m}, {d}, {hour}, 0, 0)")
        }
        CellValue::Bool(b) => b.to_string(),
        CellValue::Text(s) => format!("\"{}\"", s.replace('"', "\"\"")),
    }
}

// ---------------------------------------------------------------------------------------------
// queries
// ---------------------------------------------------------------------------------------------

/// What a part of a query gives: a part takes the place of another of its kind when a query is
/// shrunk.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Query,
    Number,
    /// A number written in a row context of `Sales`.
    RowNumber,
    /// A condition in a row context of `Sales`.
    RowTest,
    Filter,
    /// A list, whose members can be dropped down to the number.
    List(usize),
    /// Neither shrunk nor put elsewhere.
    Fixed,
}

/// A part of a query: texts around its own parts.
#[derive(Debug, Clone)]
pub(super) struct Part {
    kind: Kind,
    around: Vec<String>,
    parts: Vec<Part>,
}

impl Part {
    fn leaf(kind: Kind, t: impl Into<String>) -> Part {
        Part {
            kind,
            around: vec![t.into()],
            parts: Vec::new(),
        }
    }

    /// `pattern` with each `$` a part.
    fn new(kind: Kind, pattern: &str, parts: Vec<Part>) -> Part {
        let around: Vec<String> = pattern.split('$').map(str::to_string).collect();
        assert_eq!(around.len(), parts.len() + 1, "{pattern}");
        Part { kind, around, parts }
    }

    fn list(least: usize, parts: Vec<Part>) -> Part {
        Part {
            kind: Kind::List(least),
            around: Vec::new(),
            parts,
        }
    }

    pub(super) fn text(&self) -> String {
        if let Kind::List(_) = self.kind {
            let all: Vec<String> = self.parts.iter().map(Part::text).collect();
            return all.join(", ");
        }
        let mut out = String::new();
        for (i, a) in self.around.iter().enumerate() {
            out.push_str(a);
            if let Some(p) = self.parts.get(i) {
                out.push_str(&p.text());
            }
        }
        out
    }

    /// The parts below this one of kind `k`.
    fn below(&self, k: Kind, out: &mut Vec<Part>) {
        for p in &self.parts {
            if p.kind == k {
                out.push(p.clone());
            }
            p.below(k, out);
        }
    }

    /// This part with one thing simpler, the largest cuts first.
    fn simpler(&self) -> Vec<Part> {
        let mut out = Vec::new();
        if !matches!(self.kind, Kind::List(_) | Kind::Fixed | Kind::Query) {
            self.below(self.kind, &mut out);
            let least: &[&str] = match self.kind {
                Kind::Number => &["[Lines]", "[Units]", "[Amt]", "1"],
                Kind::RowNumber => &["1", "Sales[Qty]"],
                Kind::RowTest => &["TRUE()", "Sales[Qty] > 0"],
                Kind::Filter => &["ALL(Cal)", "Sales[Qty] > 0"],
                _ => &[],
            };
            let me = self.text();
            if !least.contains(&me.as_str()) {
                out.extend(least.iter().map(|t| Part::leaf(self.kind, *t)));
            }
        }
        if let Kind::List(least) = self.kind
            && self.parts.len() > least
        {
            for i in 0..self.parts.len() {
                let mut p = self.clone();
                p.parts.remove(i);
                out.push(p);
            }
        }
        for (i, p) in self.parts.iter().enumerate() {
            for s in p.simpler() {
                let mut me = self.clone();
                me.parts[i] = s;
                out.push(me);
            }
        }
        out
    }
}

const GROUPS: &[&str] = &[
    "Cat[Key]",
    "Cat[Name]",
    "Cat[Rank]",
    "Prod[Id]",
    "Prod[Name]",
    "Prod[Cat]",
    "Prod[Price]",
    "Info[Grade]",
    "Cal[Year]",
    "Cal[Month]",
    "Cal[Date]",
    "Sales[Tag]",
    "Sales[Qty]",
    "Sales[Paid]",
    "Sales[Prod]",
    "Sales[Ship]",
];

const FACT_COLUMNS: &[&str] = &[
    "Sales[Amount]",
    "Sales[Qty]",
    "Sales[Weight]",
    "Sales[Date]",
    "Sales[Prod]",
    "Sales[Tag]",
    "Sales[Ship]",
];

const NUMBER_COLUMNS: &[&str] = &["Sales[Amount]", "Sales[Qty]", "Sales[Weight]"];

const COMPARE: &[&str] = &["=", "<>", "<", "<=", ">", ">=", "=="];

pub(super) fn literal(r: &mut Rng) -> String {
    match r.below(11) {
        9 => format!("{}", BIG_ID + r.below(6) as i64),
        10 => (*r.pick(&["9007199254740993", "1234567890123456782", "-9007199254740993"])).into(),
        0 => "BLANK()".into(),
        1 => "0".into(),
        2 => "0.1".into(),
        3 => "-2.5".into(),
        // (a decimal number, though it has no fraction)
        4 => "2.0".into(),
        5 => "CURRENCY(1.5)".into(),
        _ => format!("{}", r.below(12) as i64 - 4),
    }
}

pub(super) fn text_literal(r: &mut Rng) -> String {
    format!("\"{}\"", r.pick(SPELLINGS))
}

/// A number in a row context of `Sales`.
fn row_number(r: &mut Rng, depth: u32) -> Part {
    use Kind::RowNumber as K;
    if depth == 0 || r.chance(40) {
        return Part::leaf(
            K,
            match r.below(6) {
                // (a tenth is not exact, nor are its sums)
                0 => literal(r).replace("0.1", "0.125"),
                1 => "RELATED(Prod[Price])".into(),
                2 => (*r.pick(&["RELATED(Prod[Size])", "RELATED(Cat[Rank])", "RELATED(Cal[Month])"])).into(),
                _ => r.pick(NUMBER_COLUMNS).to_string(),
            },
        );
    }
    let mut a = || row_number(r, depth - 1);
    let (x, y) = (a(), a());
    match r.below(16) {
        10 => Part::new(
            K,
            r.pick::<&str>(&[
                "POWER($, 2)",
                "SQRT(ABS($))",
                "EXP($ / 100)",
                "TRUNC($, 1)",
                "INT($ / 3)",
            ]),
            vec![x],
        ),
        11 => Part::new(K, "MOD($, $)", vec![x, y]),
        12 => Part::leaf(
            K,
            format!(
                "DATEDIFF(Sales[Date], Sales[Ship], {}) * Sales[Qty]",
                r.pick(&["DAY", "WEEK", "MONTH", "YEAR"])
            ),
        ),
        13 => Part::new(
            K,
            r.pick::<&str>(&[
                "LEN(Sales[Tag] & $)",
                "IF(IF($ > 1, \"ab\", Sales[Tag]) = \"AB\", 1, 2)",
                "LEN(SWITCH(TRUE(), $ > 2, \"high\", Sales[Paid], Sales[Tag], \"\"))",
            ]),
            vec![x],
        ),
        14 => Part::new(
            K,
            r.pick::<&str>(&[
                // (few digits: rounded to 62 digits before the point, any number is 0 or 10^15, and the
                // rounding of such terms hides what is left once they cancel out)
                "ROUNDUP($, MOD($, 3))",
                "QUOTIENT($, $)",
                "CEILING($, $)",
                "MROUND($, $)",
                "LOG($, $)",
            ]),
            vec![x, y],
        ),
        15 => Part::new(
            K,
            r.pick::<&str>(&[
                "YEAR(Sales[Date] + $)",
                "DAY(EDATE(Sales[Ship], $))",
                "HOUR(Sales[Date] + $ / 7)",
            ]),
            vec![x],
        ),
        0..=2 => Part::new(K, "$ * $", vec![atom(x), atom(y)]),
        3 | 4 => Part::new(K, "($ + $)", vec![x, y]),
        5 | 6 => Part::new(K, "($ - $)", vec![x, atom(y)]),
        7 => Part::new(K, "DIVIDE($, $)", vec![x, y]),
        8 if r.chance(70) => Part::new(K, "IF($, $, $)", vec![row_test(r, 1), x, y]),
        8 => Part::new(K, "SLN($, $, 4)", vec![x, y]),
        _ => Part::new(K, "-$", vec![atom(x)]),
    }
}

/// `p` in parentheses.
fn atom(p: Part) -> Part {
    Part::new(p.kind, "($)", vec![p])
}

/// A condition in a row context of `Sales`.
pub(super) fn row_test(r: &mut Rng, depth: u32) -> Part {
    use Kind::RowTest as K;
    if depth > 0 && r.chance(35) {
        let (a, b) = (row_test(r, depth - 1), row_test(r, depth - 1));
        return match r.below(5) {
            0..=2 => Part::new(K, "($ && $)", vec![a, b]),
            3 => Part::new(K, "($ || $)", vec![a, b]),
            _ => Part::new(K, "NOT($)", vec![a]),
        };
    }
    let op = *r.pick(COMPARE);
    Part::leaf(
        K,
        match r.below(19) {
            15 => sorted_from(r, "Sales[Tag]", "Sales[Qty]"),
            16 => format!(
                "COUNTROWS(FILTER(Sales, {} {op} EARLIER(Sales[Qty]))) > 3",
                r.pick(&["Sales[Qty]", "Sales[Weight]", "2 * Sales[Qty]"])
            ),
            17 => format!(
                "{}({})",
                r.pick(&["ISINT64", "ISDOUBLE", "ISCURRENCY", "ISDATETIME", "ISSTRING"]),
                r.pick(FACT_COLUMNS)
            ),
            18 => format!("NORM.S.DIST(Sales[Qty], TRUE()) {op} 0.5"),
            0..=2 => format!("{} {op} {}", r.pick(NUMBER_COLUMNS), literal(r)),
            3 | 4 => format!("Sales[Tag] {op} {}", text_literal(r)),
            5 => format!("Sales[Tag] IN {{{}, {}}}", text_literal(r), text_literal(r)),
            6 => format!("Sales[Qty] IN {{{}, {}}}", literal(r), literal(r)),
            7 => format!("ISBLANK({})", r.pick(FACT_COLUMNS)),
            8 => format!("RELATED(Prod[Price]) {op} {}", literal(r)),
            9 => format!(
                "RELATED({}) {op} {}",
                r.pick(&["Cat[Name]", "Prod[Name]"]),
                text_literal(r)
            ),
            10 => format!("Sales[Date] {op} {}(Cal[Date])", r.pick(&["MAX", "MIN"])),
            11 => format!("Sales[Qty] {op} Sales[Weight]"),
            12 => format!("Sales[Paid] = {}", r.pick(&["TRUE()", "FALSE()", "BLANK()"])),
            13 => format!("Sales[Ship] {op} Sales[Date] + 3"),
            _ => format!("Sales[Qty] * Sales[Amount] {op} {}", literal(r)),
        },
    )
}

/// The rows from a place of a sort order on: by a text, then by a number.
fn sorted_from(r: &mut Rng, word: &str, count: &str) -> String {
    let f = *r.pick(&["ISAFTER", "ISONORAFTER"]);
    let mut way = || *r.pick(&["ASC", "DESC"]);
    let (a, b) = (way(), way());
    let place = if r.chance(20) {
        "BLANK()".to_string()
    } else {
        text_literal(r)
    };
    match r.below(3) {
        0 => format!("{f}({word}, {place})"),
        1 => format!("{f}({count}, {}, {b})", literal(r)),
        _ => format!("{f}({word}, {place}, {a}, {count}, {}, {b})", literal(r)),
    }
}

/// A measure of a row of `Sales`: of the row alone, or of the rows that share some of its values.
fn measure_of_row(r: &mut Rng) -> String {
    let m = *r.pick(&[
        "[Amt]", "[Units]", "[Lines]", "[Mean]", "[Worth]", "[Some]", "[Rate]", "[Net]",
    ]);
    match r.below(12) {
        0 | 1 => m.into(),
        2..=5 => {
            let kept = [
                "Sales[Prod]",
                "Sales[Tag]",
                "Sales[Date]",
                "Sales[Prod], Sales[Paid]",
                "Prod[Cat]",
                "Prod",
                "Cat[Name]",
                "Cal[Year]",
                "Sales[Tag], Cal[Month]",
                "Cal",
            ];
            format!("CALCULATE({m}, ALLEXCEPT(Sales, {}))", r.pick(&kept))
        }
        6 => format!(
            "CALCULATE({m}, {})",
            r.pick(&[
                "ALL(Sales)",
                "ALL(Prod)",
                "REMOVEFILTERS(Cal)",
                "ALL(Sales[Qty])",
                "ALL(Sales), Sales[Qty] > 0",
                "ALLEXCEPT(Sales, Sales[Prod]), Sales[Qty] > 0",
            ])
        ),
        7 => format!(
            "CALCULATE({}(Sales, {}))",
            r.pick(&["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]),
            r.pick(&[
                "Sales[Qty] * Sales[Weight]",
                "Sales[Amount] - Sales[Qty]",
                "MAX(Sales[Amount], Sales[Qty])",
                "MIN(2, Sales[Amount])",
                "[Units]"
            ])
        ),
        8 => format!(
            "CALCULATE({}(FILTER(Sales, {}), Sales[Amount]))",
            r.pick(&["SUMX", "AVERAGEX", "COUNTX"]),
            row_test(r, 0).text()
        ),
        9 => format!("{m} * CALCULATE(SELECTEDVALUE(Prod[Price]))"),
        10 => "CALCULATE(MAX(Cal[Month])) + [Units]".into(),
        _ => format!("CALCULATE({m}, ALLEXCEPT(Sales, Sales[Prod])) / {m}"),
    }
}

/// A condition of the rows of `Sales` made of measures.
fn measure_test(r: &mut Rng) -> String {
    let op = *r.pick(COMPARE);
    let m = measure_of_row(r);
    match r.below(6) {
        0 => format!("VAR a = {m} RETURN a {op} {}", literal(r)),
        1 => format!("VAR q = MAX(Sales[Qty]) VAR a = {m} RETURN a {op} q * 10 && Sales[Qty] <= q"),
        2 => format!("{m} {op} {}", measure_of_row(r)),
        3 => format!("Sales[Qty] > 0 && {m} {op} {}", literal(r)),
        _ => format!("{m} {op} {}", literal(r)),
    }
}

/// A period of the days of a cell.
fn period(r: &mut Rng) -> String {
    if r.chance(35) {
        return r
            .pick::<&str>(&[
                "FILTER(ALL(Cal[Date]), Cal[Date] <= MAX(Cal[Date]))",
                "FILTER(ALL(Cal), Cal[Date] <= MAX(Cal[Date]))",
                "FILTER(ALLSELECTED(Cal), Cal[Date] >= MAX(Cal[Date]))",
            ])
            .to_string();
    }
    dates(r, 2)
}

/// A function of dates, over the days of the cell or over those another one gives.
pub(super) fn dates(r: &mut Rng, depth: u32) -> String {
    let of = match depth {
        0 => "Cal[Date]".to_string(),
        _ if r.chance(70) => "Cal[Date]".into(),
        d => dates(r, d - 1),
    };
    let k = r.below(5) as i64 - 3;
    let unit = *r.pick(&["DAY", "MONTH", "QUARTER", "YEAR"]);
    let bound = |r: &mut Rng| {
        let end = *r.pick(&[
            "MAX(Cal[Date])",
            "MIN(Cal[Date])",
            "LASTDATE(Cal[Date])",
            "BLANK()",
        ]);
        match r.below(4) {
            0 => format!("{end} - {}", r.below(70)),
            1 => format!("{end} + 9"),
            2 => "DATE(2024, 2, 29)".into(),
            _ => end.into(),
        }
    };
    match r.below(14) {
        0 => format!("DATESYTD({of})"),
        1 => format!("DATESYTD({of}, \"3/31\")"),
        2 => format!("{}({of})", r.pick(&["DATESQTD", "DATESMTD"])),
        3 => format!("SAMEPERIODLASTYEAR({of})"),
        4 | 5 => format!("DATEADD({of}, {k}, {unit})"),
        6 => format!("PARALLELPERIOD({of}, {k}, {unit})"),
        7 => format!("DATESINPERIOD(Cal[Date], {}, {}, {unit})", bound(r), k * 11),
        8 => format!("DATESBETWEEN(Cal[Date], {}, {})", bound(r), bound(r)),
        9 => format!(
            "{}{}({of})",
            r.pick(&["PREVIOUS", "NEXT", "STARTOF", "ENDOF"]),
            r.pick(&["MONTH", "QUARTER", "YEAR"])
        ),
        10 => format!(
            "{}({of})",
            r.pick(&["FIRSTDATE", "LASTDATE", "NEXTDAY", "PREVIOUSDAY"])
        ),
        _ => format!(
            "{}(Cal[Date], {})",
            r.pick(&["LASTNONBLANK", "LASTNONBLANK", "FIRSTNONBLANK"]),
            r.pick(&[
                "CALCULATE(COUNTROWS(Sales))",
                "CALCULATE(SUM(Sales[Qty]))",
                "COUNTROWS(Sales)"
            ])
        ),
    }
}

/// A measure over the days of other periods.
fn over_days(r: &mut Draw, depth: u32) -> Part {
    use Kind::Number as K;
    let of = |r: &mut Draw| {
        r.pick::<&str>(&[
            "[Units]",
            "[Lines]",
            "SUM(Sales[Amount])",
            "SUM(Sales[Weight])",
            "MAX(Sales[Qty])",
            "DISTINCTCOUNT(Sales[Tag])",
            "AVERAGE(Sales[Amount])",
            "STDEV.P(Sales[Qty])",
            "STDEV.P(Sales[Qty])",
            "DIVIDE([Units], [Lines])",
            "([Units] - SUM(Sales[Amount]) * 2)",
            "COUNTROWS(Cal)",
            "SUM(Stock[Level])",
        ])
        .to_string()
    };
    match r.below(13) {
        // the same sum over two periods
        10 => {
            let (of, one, other) = (of(r), dates(r, 1), dates(r, 1));
            Part::leaf(
                K,
                format!("(CALCULATE({of}, {one}) - 3 * CALCULATE({of}, {other}))"),
            )
        }
        // days that move with the cell
        11 => {
            let (of, n) = (of(r), 3 + r.below(60));
            Part::leaf(
                K,
                format!("CALCULATE({of}, DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -{n}, DAY))"),
            )
        }
        // a filter that is not the same for every cell
        12 => {
            let (of, dates) = (of(r), dates(r, 1));
            let kept = *r.pick(&[
                "FILTER(VALUES(Prod[Name]), [Units] > 2)",
                "FILTER(ALL(Sales[Qty]), Sales[Qty] <= MAX(Sales[Qty]))",
                "FILTER(ALL(Sales[Qty]), Sales[Qty] > MONTH(MAX(Cal[Date])))",
            ]);
            Part::leaf(K, format!("CALCULATE({of}, {dates}, {kept})"))
        }
        0 => Part::leaf(
            K,
            format!(
                "{}({}, Cal[Date])",
                r.pick(&["TOTALYTD", "TOTALQTD", "TOTALMTD"]),
                of(r)
            ),
        ),
        1 => Part::leaf(
            K,
            format!(
                "{}{}({}, {})",
                r.pick(&["OPENINGBALANCE", "CLOSINGBALANCE"]),
                r.pick(&["MONTH", "QUARTER", "YEAR"]),
                of(r),
                dates(r, 1)
            ),
        ),
        2 => Part::leaf(
            K,
            format!(
                "(VAR last = MAX(Cal[Date]) RETURN CALCULATE({}, DATESINPERIOD(Cal[Date], last, -{}, DAY)))",
                of(r),
                1 + r.below(90)
            ),
        ),
        3 => Part::leaf(
            K,
            format!(
                "TOTALYTD({}, Cal[Date], {})",
                of(r),
                r.pick(&["\"6/30\"", "Prod[Price] > 1", "ALL(Prod)", "Cal[Month] > 2"])
            ),
        ),
        4 if depth > 0 => Part::new(
            K,
            &format!("DIVIDE($ - CALCULATE({}, {}), 7)", of(r), dates(r, 2)),
            vec![over_days(r, depth - 1)],
        ),
        5 if depth > 0 => Part::new(
            K,
            &format!("CALCULATE($, {})", dates(r, 1)),
            vec![over_days(r, depth - 1)],
        ),
        6 => Part::new(
            K,
            &format!("CALCULATE({}, {}, $)", of(r), dates(r, 1)),
            vec![filter(r, 0)],
        ),
        7 => Part::leaf(
            K,
            format!("CALCULATE(CALCULATE({}, {}), ALL(Prod))", of(r), dates(r, 1)),
        ),
        _ => Part::leaf(K, format!("CALCULATE({}, {})", of(r), dates(r, 2))),
    }
}

/// A visual of such measures, by day, month or year and by another column.
fn query_over_days(r: &mut Draw) -> Part {
    let mut by = vec![*r.pick(&["Cal[Date]", "Cal[Date]", "Cal[Month]", "Cal[Year]", "Sales[Tag]"])];
    if r.chance(50) {
        let more = *r.pick(&[
            "Prod[Name]",
            "Sales[Tag]",
            "Cat[Name]",
            "Cal[Month]",
            "Sales[Qty]",
        ]);
        if !by.contains(&more) {
            by.push(more);
        }
    }
    let by = by.join(", ");
    let slicer = match r.below(6) {
        0 => "TREATAS({2021}, Cal[Year]), ".to_string(),
        1 => "FILTER(KEEPFILTERS(VALUES(Cal[Date])), Cal[Date] >= DATE(2021, 2, 1)), ".into(),
        2 => format!(
            "TREATAS({{{}, {}}}, Prod[Name]), ",
            text_literal(r),
            text_literal(r)
        ),
        _ => String::new(),
    };
    let values = Part::list(1, vec![item(0, over_days(r, 1)), item(1, over_days(r, 2))]);
    let first = by.split(", ").next().unwrap_or(&by);
    let of = format!("SUMMARIZECOLUMNS({by}, {slicer}$)");
    let (n, way) = (1 + r.below(12), *r.pick(&["ASC", "DESC"]));
    let query = match r.below(4) {
        // (the rows that tie on the column stay)
        0 => format!("EVALUATE TOPN({n}, {of}, {first}, {way}) ORDER BY {by}"),
        1 => format!(
            "DEFINE VAR core = {of} EVALUATE TOPN({n}, core, {first}, {way}, [v0], DESC) ORDER BY {by}"
        ),
        _ => format!("EVALUATE {of} ORDER BY {by}"),
    };
    Part::new(Kind::Query, &query, vec![values])
}

/// A filter that keeps the rows of the calendar, or of products, by values of the cell.
fn condition_of_the_cell(r: &mut Draw) -> (String, String) {
    let op = *r.pick(&["<=", "<=", "<", ">=", ">", "=", "=="]);
    let last = *r.pick(&[
        "MAX(Cal[Date])",
        "MAX(Cal[Date])",
        "MIN(Cal[Date])",
        "SELECTEDVALUE(Cal[Date])",
        "CALCULATE(MAX(Sales[Date]), ALL(Prod))",
        "MAX(Cal[Date]) - 40",
        "EDATE(MAX(Cal[Date]), -2)",
        "EOMONTH(MAX(Cal[Date]), -1)",
    ]);
    let among = *r.pick(&[
        "ALL(Cal)",
        "ALL(Cal)",
        "ALL(Cal[Date])",
        "ALLSELECTED(Cal)",
        "ALLSELECTED(Cal[Date])",
    ]);
    match r.below(9) {
        0 => (
            "VAR none = 0 ".into(),
            format!("FILTER({among}, Cal[Date] {op} MAX(Cal[Date]))"),
        ),
        1 => (format!("VAR last = {last} "), format!("Cal[Date] {op} last")),
        2 => (
            format!("VAR last = {last} "),
            format!(
                "FILTER({among}, Cal[Date] <= last && Cal[Date] > last - {})",
                1 + r.below(70)
            ),
        ),
        3 => (
            format!("VAR last = {last} VAR y = MAX(Cal[Year]) "),
            format!(
                "FILTER({}, Cal[Year] = y && Cal[Date] {op} last)",
                r.pick(&["ALL(Cal)", "ALLSELECTED(Cal)"])
            ),
        ),
        4 => (
            "VAR y = SELECTEDVALUE(Cal[Year]) VAR m = SELECTEDVALUE(Cal[Month]) ".into(),
            format!(
                "FILTER(ALL(Cal), Cal[Year] = y - {} && Cal[Month] {op} m)",
                r.below(2)
            ),
        ),
        5 => (
            "VAR m = MAX(Cal[Month]) ".into(),
            format!(
                "FILTER({}, Cal[Month] {op} m)",
                r.pick(&["ALL(Cal)", "ALL(Cal[Month])", "ALL(Cal[Year], Cal[Month])"])
            ),
        ),
        6 => (
            "VAR p = MAX(Prod[Price]) ".into(),
            format!(
                "FILTER({}, Prod[Price] {op} p)",
                r.pick(&["ALL(Prod)", "ALL(Prod[Price])", "ALLSELECTED(Prod)"])
            ),
        ),
        _ => (
            format!("VAR last = {last} "),
            format!("FILTER({among}, last {op} Cal[Date])"),
        ),
    }
}

/// A measure over the rows a condition keeps by values of the cell: a running total, a share of the end, what is
/// left of it, a year before.
fn upto(r: &mut Draw) -> String {
    let of = *r.pick(&[
        "[Units]",
        "[Lines]",
        "SUM(Sales[Amount])",
        "SUM(Sales[Weight])",
        "AVERAGE(Sales[Weight])",
        "MIN(Sales[Weight])",
        "MAX(Sales[Qty])",
        "DISTINCTCOUNT(Sales[Tag])",
        "STDEV.P(Sales[Qty])",
        "DIVIDE([Units], [Lines])",
        "([Units] - SUM(Sales[Amount]) * 2)",
        "COUNTROWS(Cal)",
        "SUM(Stock[Level])",
        "CALCULATE([Units], Cal[Year] = 2021)",
        "CALCULATE([Units], ALL(Cal[Date]))",
        "CALCULATE([Units], ALL(Prod))",
        "TOTALYTD([Units], Cal[Date])",
    ]);
    let (vars, filter) = condition_of_the_cell(r);
    let more = *r.pick(&[
        "",
        "",
        "",
        ", ALL(Prod)",
        ", Sales[Qty] > 0",
        ", Cal[Month] > 2",
        ", VALUES(Cal[Year])",
    ]);
    let kept = format!("CALCULATE({of}, {filter}{more})");
    let all = *r.pick(&["ALL(Cal)", "ALLSELECTED(Cal)", "ALLSELECTED()"]);
    // a running total read in another period, as a measure's own text is
    if r.chance(15) {
        let at = *r.pick(&[
            "PREVIOUSMONTH(Cal[Date])",
            "SAMEPERIODLASTYEAR(Cal[Date])",
            "DATEADD(Cal[Date], -1, MONTH)",
        ]);
        return format!("([Units] - CALCULATE({vars}RETURN {kept}, {at}))");
    }
    match r.below(6) {
        0 => format!("({vars}RETURN DIVIDE({kept}, CALCULATE({of}, {all})))"),
        1 => format!("({vars}RETURN IF([Lines] > 1, {kept}))"),
        2 => format!("({vars}VAR a = {kept} RETURN a - [Units])"),
        _ => format!("({vars}RETURN {kept})"),
    }
}

/// A rank among the members a condition keeps, or a count and a sum of those ahead (G240).
fn rank_among_kept(r: &mut Draw) -> String {
    let k = *r.pick(&[
        "Prod[Name]",
        "Prod[Id]",
        "Sales[Tag]",
        "Cal[Month]",
        "Cat[Name]",
        "Prod",
    ]);
    let of = *r.pick(&[
        "[Units]",
        "[Amt]",
        "CALCULATE(AVERAGE(Sales[Weight]) / 10, Sales[Qty] > 0)",
        "CALCULATE(AVERAGE(Sales[Weight]), ISBLANK(Sales[Tag]))",
        "DIVIDE([Units], [Lines])",
    ]);
    let all = *r.pick(&["ALL", "ALL", "ALLSELECTED"]);
    let kept = r
        .pick(&["NOT ISBLANK($)", "$ > 1", "[Lines] > 2", "$ <> 0 && [Lines] > 1"])
        .replace('$', of);
    let table = format!("FILTER({all}({k}), {kept})");
    let how = *r.pick(&["", ", , DESC, SKIP", ", , ASC, DENSE", ", , DESC, DENSE"]);
    let op = *r.pick(&[">", ">=", "<", "<="]);
    let sum = *r.pick(&[
        "[Units]",
        "SUM(Sales[Weight])",
        "CALCULATE(SUM(Sales[Weight]))",
        "[Amt]",
        "[Lines]",
    ]);
    let more = *r.pick(&["", "", " && [Lines] > 1"]);
    match r.below(8) {
        4 => format!("(VAR me = {of} RETURN SUMX(FILTER({all}({k}), {of} {op} me{more}), {sum}))"),
        5 => format!("(VAR me = {of} RETURN SUMX(FILTER({all}({k}), me {op} {of}), {of}))"),
        6 => format!("(VAR me = {of} RETURN COUNTROWS(FILTER({all}({k}), {of} {op} me{more})))"),
        0 => format!("(VAR t = {table} RETURN RANKX(t, {of}{how}))"),
        1 => format!("(VAR me = {of} RETURN COUNTROWS(FILTER({all}({k}), {of} > me)) + 1)"),
        2 => format!("IF(NOT ISBLANK({of}), RANKX({table}, {of}{how}))"),
        _ => format!("RANKX({table}, {of}{how})"),
    }
}

/// Ranks among kept members, by one of the columns or two.
fn query_ranks(r: &mut Draw) -> Part {
    let mut by = vec![*r.pick(&["Prod[Name]", "Prod[Id]", "Sales[Tag]", "Cal[Month]", "Cat[Name]"])];
    if r.chance(40) {
        let more = *r.pick(&["Cal[Year]", "Cat[Rank]", "Sales[Qty]"]);
        by.push(more);
    }
    let by = by.join(", ");
    let slicer = match r.below(5) {
        0 => "TREATAS({2021}, Cal[Year]), ".to_string(),
        1 => format!(
            "TREATAS({{{}, {}}}, Prod[Name]), ",
            text_literal(r),
            text_literal(r)
        ),
        _ => String::new(),
    };
    let one = |r: &mut Draw| Part::leaf(Kind::Number, rank_among_kept(r));
    let values = Part::list(1, vec![item(0, one(r)), item(1, one(r))]);
    Part::new(
        Kind::Query,
        &format!("EVALUATE SUMMARIZECOLUMNS({by}, {slicer}$) ORDER BY {by}"),
        vec![values],
    )
}

/// A visual of such measures, by month, year or day and by another column.
fn query_upto(r: &mut Draw) -> Part {
    let mut by = vec![*r.pick(&[
        "Cal[Month]",
        "Cal[Month]",
        "Cal[Year]",
        "Cal[Date]",
        "Prod[Name]",
        "Prod[Id]",
    ])];
    if r.chance(50) {
        let more = *r.pick(&[
            "Prod[Name]",
            "Sales[Tag]",
            "Cat[Name]",
            "Cal[Year]",
            "Prod[Price]",
        ]);
        if !by.contains(&more) {
            by.push(more);
        }
    }
    let by = by.join(", ");
    let slicer = match r.below(6) {
        0 => "TREATAS({2021}, Cal[Year]), ".to_string(),
        1 => "FILTER(KEEPFILTERS(VALUES(Cal[Date])), Cal[Date] >= DATE(2021, 2, 1)), ".into(),
        2 => format!(
            "TREATAS({{{}, {}}}, Prod[Name]), ",
            text_literal(r),
            text_literal(r)
        ),
        _ => String::new(),
    };
    let one = |r: &mut Draw| Part::leaf(Kind::Number, upto(r));
    let values = Part::list(
        1,
        vec![
            item(0, one(r)),
            item(1, one(r)),
            item(2, Part::leaf(Kind::Number, "[Units]")),
        ],
    );
    Part::new(
        Kind::Query,
        &format!("EVALUATE SUMMARIZECOLUMNS({by}, {slicer}$) ORDER BY {by}"),
        vec![values],
    )
}

pub(super) fn filter(r: &mut Draw, depth: u32) -> Part {
    use Kind::Filter as K;
    let op = *r.pick(COMPARE);
    if r.calc && r.chance(15) {
        return Part::leaf(
            K,
            r.pick(&[
                "Calc[Name] = \"To date\"",
                "Calc[Name] = \"Part\"",
                "Calc[Name] = \"Units\"",
                "KEEPFILTERS(Calc[Name] = \"Twice\")",
                "TREATAS({\"Tagged\"}, Calc[Name])",
                "Calc[Name] IN {\"Now\", \"Twice\"}",
                "ALL(Calc)",
                "Sign[Name] = \"Less\"",
                "Sign[Name] = \"Paid\"",
            ])
            .to_string(),
        );
    }
    if r.many && r.chance(20) {
        return Part::leaf(
            K,
            match r.below(9) {
                0 | 1 => format!("Team[Squad] {op} {}", text_literal(r)),
                2 => format!("Team[Size] {op} {}", literal(r)),
                3 => "FILTER(Team, Team[Size] > 1)".into(),
                4 => "ALL(Team)".into(),
                5 => "Team".into(),
                6 => format!(
                    "CROSSFILTER(Sales[Tag], Team[Tag], {})",
                    r.pick(&["BOTH", "NONE", "ONEWAY"])
                ),
                7 => format!("Plans[Aim] {op} 30"),
                _ => "VALUES(Team[Tag])".into(),
            },
        );
    }
    // (the reference evaluates a measure over every row for each row of each cell)
    if r.chance(6) {
        let of = *r.pick(&["Sales", "Sales", "ALL(Sales)"]);
        return Part::leaf(K, format!("FILTER({of}, {})", measure_test(r)));
    }
    match r.below(24) {
        0 | 1 => Part::new(K, "FILTER(Sales, $)", vec![row_test(r, 2)]),
        2 => Part::new(K, "FILTER(ALL(Sales), $)", vec![row_test(r, 2)]),
        3 => Part::new(K, "KEEPFILTERS(FILTER(Sales, $))", vec![row_test(r, 1)]),
        4 => Part::new(
            K,
            "FILTER(FILTER(Sales, $), $)",
            vec![row_test(r, 1), row_test(r, 1)],
        ),
        5 => Part::new(
            K,
            "FILTER(VALUES(Prod[Name]), $ > 3)",
            vec![number(r, depth.min(1))],
        ),
        6 => Part::new(K, "FILTER(ALL(Prod), $ > 3)", vec![number(r, depth.min(1))]),
        7 => Part::new(
            K,
            "FILTER(ALL(Sales[Qty], Sales[Tag]), $)",
            vec![Part::leaf(
                Kind::Fixed,
                format!(
                    "Sales[Qty] {op} {} || Sales[Tag] = {}",
                    literal(r),
                    text_literal(r)
                ),
            )],
        ),
        n => Part::leaf(
            K,
            match n {
                8 => format!("{} {op} {}", r.pick(NUMBER_COLUMNS), literal(r)),
                9 => format!("Cat[Name] {op} {}", text_literal(r)),
                10 => format!(
                    "KEEPFILTERS(Prod[Name] IN {{{}, {}}})",
                    text_literal(r),
                    text_literal(r)
                ),
                11 => format!("Prod[Price] {op} {}", literal(r)),
                12 => format!(
                    "ALL({})",
                    r.pick(&[
                        "Prod",
                        "Cat",
                        "Cal",
                        "Sales",
                        "Sales[Qty]",
                        "Prod[Name]",
                        "Cal[Year]"
                    ])
                ),
                13 => "ALLEXCEPT(Sales, Cat[Name])".into(),
                14 => "USERELATIONSHIP(Sales[Ship], Cal[Date])".into(),
                15 => format!(
                    "CROSSFILTER(Sales[Prod], Prod[Id], {})",
                    r.pick(&["BOTH", "NONE", "ONEWAY"])
                ),
                16 => format!(
                    "TREATAS({{{}, {}}}, Prod[Id])",
                    if r.chance(30) {
                        BIG_ID + r.below(8) as i64
                    } else {
                        r.below(8) as i64 * 3 - 6
                    },
                    literal(r)
                ),
                22 => format!(
                    "FILTER({}, {}(Cal[Date], {}(Cal[Date]), {}))",
                    r.pick(&["ALLSELECTED(Cal[Date])", "ALL(Cal)", "ALL(Cal[Date])"]),
                    r.pick(&["ISAFTER", "ISONORAFTER"]),
                    r.pick(&["MAX", "MIN"]),
                    r.pick(&["ASC", "DESC"])
                ),
                23 => sorted_from(r, "Prod[Name]", "Prod[Price]"),
                17 => format!("FILTER(ALL(Cal), Cal[Date] {op} MAX(Cal[Date]))"),
                18 => format!(
                    "FILTER(ALL(Cal[Date]), Cal[Date] {op} MIN(Sales[Date]) && Cal[Date] > MIN(Cal[Date]) - 40)"
                ),
                19 => dates(r, 1),
                20 => r
                    .pick(&[
                        "VALUES(Sales[Prod])",
                        "Sales",
                        "Prod",
                        "Info",
                        "VALUES(Cal[Month])",
                        "Stock",
                    ])
                    .to_string(),
                _ => format!("Info[Grade] {op} {}", literal(r)),
            },
        ),
    }
}

/// A number in a filter context.
pub(super) fn number(r: &mut Draw, depth: u32) -> Part {
    use Kind::Number as K;
    if depth == 0 || r.chance(15) {
        return Part::leaf(
            K,
            match r.below(10) {
                0..=4 => format!("[{}]", r.measure()),
                5 => format!(
                    "{}({})",
                    r.pick(&["COUNT", "COUNTBLANK", "DISTINCTCOUNT", "DISTINCTCOUNTNOBLANK"]),
                    r.pick(FACT_COLUMNS)
                ),
                6 => format!(
                    "{}({})",
                    r.pick(&["SUM", "AVERAGE", "MIN", "MAX"]),
                    r.pick(NUMBER_COLUMNS)
                ),
                7 => format!("COUNTROWS(VALUES({}))", r.group()),
                8 if r.many => format!("COUNTROWS({})", r.pick(&["Team", "Plans", "Prod"])),
                8 => format!("COUNTROWS({})", r.pick(&["Prod", "Cat", "Info", "Cal", "Stock"])),
                _ => format!(
                    "{}({})",
                    r.pick(&["SUM", "MIN", "MAX", "AVERAGE"]),
                    r.pick(&["Prod[Price]", "Prod[Size]", "Cat[Rank]", "Info[Grade]"])
                ),
            },
        );
    }
    let d = depth - 1;
    match r.below(55) {
        // a list of the cell, in a condition over the rows
        49 | 50 => Part::leaf(K, listed(r)),
        // an average of averages: iterators in contexts that differ by a few codes
        51 => Part::leaf(K, averages(r)),
        // the members of a cell folded
        52..=54 => Part::leaf(K, folded_members(r)),
        // the rows kept by a value of the cell
        46 | 47 => {
            let test = cell_test(r);
            let test = if r.chance(25) {
                format!("FILTER(FILTER(Sales, {}), {test})", cell_test(r))
            } else {
                format!("FILTER(Sales, {test})")
            };
            let of = *r.pick(&[
                "CALCULATE([Units], #)",
                "CALCULATE(DIVIDE([Units], [Lines]) - 1, #)",
                "CALCULATE(IF([Lines] > 1, DISTINCTCOUNT(Sales[Tag])), #)",
                "CALCULATE([Units], ALL(Cal), #)",
                "CALCULATE([Units] + COUNTROWS(Prod), #)",
                "CALCULATE(CALCULATE([Units], ALL(Prod)), #)",
                "COUNTROWS(#)",
                "SUMX(#, Sales[Qty])",
                "MAXX(#, Sales[Qty] * Sales[Weight])",
                "CALCULATE(SUMX(Sales, Sales[Qty] * 2), #)",
            ]);
            let of = of.replace('#', &test);
            if r.chance(20) {
                let c = *r.pick(&["Prod[Id]", "Sales[Qty]", "Cat[Rank]"]);
                let rows = format!("SUMX(VALUES({c}), VAR a = MOD({c}, 4) VAR b = [Lines] + 1 RETURN {of})");
                Part::leaf(K, rows)
            } else if r.chance(50) {
                Part::new(
                    K,
                    &format!("(VAR a = $ VAR b = a / 2 RETURN {of})"),
                    vec![number(r, d.min(1))],
                )
            } else {
                Part::leaf(
                    K,
                    of.replace("> a", "> AVERAGE(Sales[Qty])")
                        .replace("< b", "< MAX(Cal[Month])"),
                )
            }
        }
        // the values of a period, from one cell to the next
        42 => Part::leaf(
            K,
            format!(
                "CALCULATE({}, {})",
                r.pick(&[
                    "DISTINCTCOUNT(c)",
                    "DISTINCTCOUNTNOBLANK(c)",
                    "MEDIAN(c)",
                    "PERCENTILE.INC(c, 0.9)"
                ])
                .replace(
                    "(c",
                    &format!("({}", r.pick(&["Sales[Qty]", "Sales[Amount]", "Sales[Weight]"]))
                ),
                period(r)
            ),
        ),
        // each product under filters of its own
        43 | 44 => {
            let kept = |r: &mut Draw| match r.below(6) {
                0 => "KEEPFILTERS(Cal[Year] = 2021)".into(),
                1 => format!("KEEPFILTERS(Sales[Qty] {} {})", r.pick(COMPARE), literal(r)),
                2 => format!("Sales[Qty] > {} || Sales[Weight] < 3", r.below(5)),
                3 => "FILTER(Sales, Sales[Qty] > 1)".into(),
                4 => period(r),
                _ => filter(r, 0).text(),
            };
            let (f, g) = (kept(r), kept(r));
            Part::new(
                K,
                &format!(
                    "{}(VALUES({}), CALCULATE($, {}))",
                    r.pick(&["SUMX", "MAXX", "COUNTX"]),
                    r.pick(&["Prod[Id]", "Sales[Prod]", "Cat[Key]", "Sales[Tag]"]),
                    if r.chance(60) { f } else { format!("{f}, {g}") }
                ),
                vec![number(r, 0)],
            )
        }
        // the rows a measure keeps, iterated
        45 if r.chance(40) => {
            let test = measure_test(r);
            Part::leaf(
                K,
                match r.below(2) {
                    0 => format!("COUNTROWS(FILTER(Sales, {test}))"),
                    _ => format!("SUMX(FILTER(Sales, {test}), Sales[Qty])"),
                },
            )
        }
        0..=5 => {
            let filters = (0..1 + r.below(2)).map(|_| filter(r, d)).collect();
            Part::new(K, "CALCULATE($, $)", vec![number(r, d), Part::list(1, filters)])
        }
        6..=8 => {
            let f = *r.pick(&["SUMX", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]);
            Part::new(K, &format!("{f}(Sales, $)"), vec![row_number(r, 2)])
        }
        9 | 10 => {
            let f = *r.pick(&["SUMX", "SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]);
            Part::new(
                K,
                &format!("{f}(FILTER(Sales, $), $)"),
                vec![row_test(r, 1), row_number(r, 1)],
            )
        }
        11 => Part::new(
            K,
            &format!(
                "{}(VALUES({}), $)",
                r.pick(&["SUMX", "AVERAGEX", "MAXX"]),
                r.group()
            ),
            vec![number(r, d.min(1))],
        ),
        12 => Part::new(K, "DIVIDE($, $)", vec![number(r, d), number(r, d)]),
        13 | 14 => Part::new(
            K,
            r.pick::<&str>(&["($ - $)", "($ + $)", "($ * $)"]),
            vec![number(r, d), number(r, d)],
        ),
        15 => Part::new(
            K,
            &format!("IF($ {} {}, $, $)", r.pick(COMPARE), literal(r)),
            vec![number(r, d), number(r, d), number(r, 0)],
        ),
        16 => Part::new(
            K,
            "(VAR a = $ VAR b = $ RETURN IF(a > b, a, b - a))",
            vec![number(r, d), number(r, d)],
        ),
        17 => Part::new(K, "COALESCE($, $, 7)", vec![number(r, d), number(r, 0)]),
        18 | 19 => {
            let over = *r.pick(&[
                "ALL(Prod[Name])",
                "ALL(Prod)",
                "ALL(Cat[Name], Cat[Rank])",
                "ALL(Sales[Tag])",
                "VALUES(Prod[Id])",
                "ALLSELECTED(Prod[Name])",
                "ALLSELECTED(Prod)",
                "ALLSELECTED(Cal[Month], Cal[Year])",
                "VALUES(Cat[Name])",
                "FILTER(ALL(Prod[Name], Prod[Cat]), Prod[Cat] = SELECTEDVALUE(Prod[Cat]))",
                "CALCULATETABLE(VALUES(Prod[Name]), ALLSELECTED(Prod[Name]))",
            ]);
            let how = *r.pick(&["", ", , ASC", ", , DESC, DENSE", ", , ASC, DENSE"]);
            Part::new(K, &format!("RANKX({over}, ${how})"), vec![number(r, d.min(1))])
        }
        20 => Part::leaf(
            K,
            r.pick(&[
                "IF(HASONEVALUE(Prod[Name]), [Units], -1)",
                "SELECTEDVALUE(Cat[Rank], -5)",
                "SELECTEDVALUE(Cal[Year])",
                "IF(HASONEVALUE(Cal[Month]), SELECTEDVALUE(Cal[Month]) * [Lines])",
                "LEN(SELECTEDVALUE(Sales[Tag], \"many\"))",
            ])
            .to_string(),
        ),
        21 => Part::new(
            K,
            "COUNTROWS(CALCULATETABLE(SUMMARIZECOLUMNS(Sales[Tag], \"x\", $), $))",
            vec![number(r, 0), filter(r, 0)],
        ),
        22 => Part::new(K, "COUNTROWS(FILTER(Sales, $))", vec![row_test(r, 2)]),
        23 => Part::new(
            K,
            &format!(
                "SUMX({{1, 2, 4}}, VAR q = [Value] RETURN CALCULATE($, FILTER(Sales, Sales[Qty] {} q)))",
                r.pick(COMPARE)
            ),
            vec![number(r, 0)],
        ),
        24 => Part::leaf(
            K,
            format!(
                "{}({})",
                r.pick(&["MEDIAN", "STDEV.P", "VAR.S"]),
                r.pick(&["Sales[Qty]", "Prod[Id]"])
            ),
        ),
        25 => Part::new(
            K,
            &format!(
                "LEN(CONCATENATEX(VALUES({}), $ & \"\", \"-\", {}))",
                r.pick(&["Sales[Tag]", "Prod[Name]"]),
                r.pick(&["[Units], DESC", "[Lines]"])
            ),
            vec![number(r, 0)],
        ),
        26 => Part::new(
            K,
            "CALCULATE($, TOPN(3, ALL(Prod[Name]), $, DESC))",
            vec![number(r, 0), number(r, 0)],
        ),
        27 => Part::new(
            K,
            "SUMX(SUMMARIZE(Sales, Prod[Name], Cal[Year]), $)",
            vec![number(r, 0)],
        ),
        28 => Part::new(
            K,
            "MAXX(ADDCOLUMNS(SUMMARIZE(Sales, Cat[Name]), \"@x\", $), [@x])",
            vec![number(r, d.min(1))],
        ),
        29 => Part::new(
            K,
            r.pick::<&str>(&[
                "CALCULATE($, LASTNONBLANK(Cal[Date], [Lines]))",
                "LASTNONBLANKVALUE(Cal[Date], $)",
                "CALCULATE($, FILTER(ALL(Cal), Cal[Year] = MAX(Cal[Year]) && Cal[Date] <= MAX(Cal[Date])))",
                "IF(ISEMPTY(Sales), -3, $)",
                "CALCULATE($, EXCEPT(ALL(Prod[Name]), VALUES(Prod[Name])))",
                "CALCULATE($, INTERSECT(VALUES(Sales[Prod]), VALUES(Stock[Prod])))",
            ]),
            vec![number(r, 0)],
        ),
        30 => Part::leaf(
            K,
            format!(
                "CALCULATE([{}], Sales[Qty] {} {} {} Sales[Tag] = {})",
                r.pick(MEASURES).0,
                r.pick(COMPARE),
                literal(r),
                r.pick(&["&&", "||"]),
                text_literal(r)
            ),
        ),
        31 => Part::leaf(
            K,
            r.pick(&[
                "MAX(Sales[Date]) - MIN(Cal[Date])",
                "LEN(MAX(Sales[Tag]))",
                "LEN(MIN(Prod[Name]))",
                "MAXX(Sales, RELATED(Cal[Month]))",
                "COUNTROWS(DISTINCT(Sales[Tag]))",
                "CALCULATE(COUNTROWS(Cal), Sales)",
            ])
            .to_string(),
        ),
        32 => Part::new(
            K,
            "CALCULATE(CALCULATE($, $), $)",
            vec![number(r, 0), filter(r, 0), filter(r, 0)],
        ),
        // a table iterated in each cell
        33 | 34 => Part::new(
            K,
            &format!(
                "{}({}, $)",
                r.pick(&["SUMX", "AVERAGEX", "MINX", "MAXX", "COUNTX"]),
                r.pick(&[
                    "VALUES(Prod[Name])",
                    "VALUES(Cal[Month])",
                    "DISTINCT(Sales[Tag])",
                    "ALL(Cat[Name], Cat[Rank])",
                    "ALLSELECTED(Prod[Id])",
                    "ALLSELECTED(Cat)",
                    "VALUES(Cat)",
                    "Cal",
                    "CALCULATETABLE(VALUES(Prod[Id]), ALL(Cal))",
                ])
            ),
            vec![number(r, d.min(1))],
        ),
        35 => Part::new(
            K,
            &format!(
                "{}(FILTER({}, $ {} {}), $)",
                r.pick(&["SUMX", "MAXX", "COUNTX"]),
                r.pick(&[
                    "VALUES(Prod[Name])",
                    "ALLSELECTED(Prod[Id])",
                    "VALUES(Cal[Year])",
                    "Cat"
                ]),
                r.pick(COMPARE),
                literal(r)
            ),
            vec![number(r, 0), number(r, 0)],
        ),
        36 => Part::new(
            K,
            &format!(
                "COUNTROWS(FILTER({}, $ > $))",
                r.pick(&[
                    "VALUES(Prod[Name])",
                    "ALL(Cat[Name])",
                    "VALUES(Cal[Month])",
                    "Cat"
                ])
            ),
            vec![number(r, 0), number(r, 0)],
        ),
        37 => {
            let c = *r.pick(&["Cal[Month]", "Prod[Price]", "Cat[Rank]", "Sales[Qty]"]);
            Part::new(
                K,
                &format!("SUMX(VALUES({c}), IF({c} > 2, {c} * $, $))"),
                vec![number(r, 0), number(r, 0)],
            )
        }
        38 => Part::leaf(
            K,
            r.pick(&[
                "LEN(SELECTEDVALUE(Prod[Cat], \"many\"))",
                "SELECTEDVALUE(Prod[Price], [Units])",
                "IF(HASONEVALUE(Prod[Name]), [Mean], 0)",
                "CALCULATE(SELECTEDVALUE(Cal[Month], -1), Cal[Year] = 2021)",
                "IF(HASONEVALUE(Cat[Rank]), SELECTEDVALUE(Cat[Name]) & [Units], \"-\") = \"-\"",
                "SELECTEDVALUE(Cal[Year]) * [Lines]",
            ])
            .to_string(),
        ),
        39 => {
            let of = *r.pick(&["ALLSELECTED(Cal[Date])", "ALLSELECTED(Cal)", "ALL(Cal[Date])"]);
            let test = *r.pick(&[
                "Cal[Date] <= MAX(Cal[Date])",
                "VAR d = Cal[Date] VAR m = MAX(Cal[Date]) RETURN d <= m",
                "Cal[Date] <= MAX(Cal[Date]) && Cal[Date] > CALCULATE(MIN(Cal[Date]), ALLSELECTED(Cal))",
                "VAR m = CALCULATE(MIN(Cal[Date]), ALLSELECTED(Cal)) RETURN Cal[Date] > m + 9",
                "VAR d = Cal[Date] VAR m = CALCULATE(MAX(Cal[Date]), ALLSELECTED(Cal[Date])) RETURN d < m - 9",
            ]);
            Part::new(
                K,
                &format!("CALCULATE($, FILTER({of}, {test}))"),
                vec![number(r, 0)],
            )
        }
        40 => Part::new(
            K,
            &format!(
                "SUMX(TOPN(2, {}, $), $)",
                r.pick(&["VALUES(Prod[Id])", "ALL(Cat[Name])", "Cat", "VALUES(Cal[Month])"])
            ),
            vec![number(r, 0), number(r, 0)],
        ),
        // (more operands than a tree has levels: one flat node)
        41 => Part::new(K, &format!("($ + 1{})", " + 0".repeat(130)), vec![number(r, d)]),
        _ => Part::new(
            K,
            "SWITCH(TRUE(), $ > 0, $, $ < 0, $)",
            vec![number(r, 0), number(r, d), number(r, 0), number(r, 0)],
        ),
    }
}

/// A count or a sum of the sales whose column, or a function of it, is in a list: a table the cell sees, or
/// constants.
fn listed(r: &mut Draw) -> String {
    let (x, of) = *r.pick(&[
        ("VALUE(LEFT(ABS(Sales[Qty]) & \"\", 1))", "VALUES(Prod[Id])"),
        ("MOD(Sales[Qty], 4)", "VALUES(Cat[Rank])"),
        ("MONTH(Sales[Date])", "VALUES(Cal[Month])"),
        ("HOUR(Sales[Date])", "{0, 6}"),
        ("Sales[Tag]", "VALUES(Prod[Name])"),
        ("LEFT(Sales[Tag], 1)", "VALUES(Prod[Cat])"),
        ("Sales[Tag]", "{\"ab\", \"X\", \"\"}"),
        ("UPPER(Sales[Tag])", "{\"AB\", \"X\"}"),
        ("Sales[Qty]", "{1, 2, 3}"),
        ("Sales[Qty] * Sales[Weight]", "{0, 2, 4}"),
        ("Sales[Paid]", "{TRUE()}"),
        ("Sales[Prod]", "VALUES(Prod[Id])"),
        ("Sales[Amount]", "VALUES(Prod[Price])"),
    ]);
    let test = match r.below(4) {
        0 => format!("{x} IN #"),
        1 => format!("NOT ({x} IN #)"),
        2 => format!("NOT ISBLANK(Sales[Qty]) && {x} IN #"),
        _ => format!("Sales[Qty] > 2 || {x} IN #"),
    };
    let rows = format!(
        "FILTER({}, {test})",
        r.pick(&["Sales", "Sales", "Sales", "ALL(Sales)"])
    );
    let rows = rows.replace('#', if r.chance(75) { "L" } else { of });
    let m = r
        .pick(&[
            "COUNTROWS(#)",
            "COUNTROWS(#)",
            "SUMX(#, Sales[Qty] * 2)",
            "CALCULATE([Units], #)",
            "CALCULATE(COUNTROWS(#), USERELATIONSHIP(Sales[Ship], Cal[Date]))",
        ])
        .replace('#', &rows);
    format!("(VAR L = {of} RETURN {m})")
}

/// The average, for each value of a column, of a ratio of two iterators over the sales.
fn averages(r: &mut Draw) -> String {
    let body = |r: &mut Draw| {
        *r.pick(&[
            "Sales[Qty] * Sales[Weight]",
            "Sales[Weight] * RELATED(Prod[Price])",
            "Sales[Qty]",
            "IF(Sales[Paid], Sales[Qty], 1)",
            "MOD(Sales[Qty], 3)",
            "ABS(Sales[Qty]) + 1",
        ])
    };
    let f = *r.pick(&["SUMX", "SUMX", "AVERAGEX", "MAXX", "COUNTX"]);
    let src = *r.pick(&[
        "Sales",
        "FILTER(Sales, NOT ISBLANK(Sales[Weight]))",
        "FILTER(Sales, Sales[Qty] > 0 && Sales[Weight] < 9)",
    ]);
    let ratio = format!("DIVIDE({f}({src}, {}), SUMX(Sales, {}))", body(r), body(r));
    let columns = [
        "Sales[Tag]",
        "Prod[Name]",
        "Prod[Id]",
        "Cat[Name]",
        "Cal[Month]",
        "Sales[Qty]",
    ];
    let (c, by) = (*r.pick(&columns), *r.pick(&columns));
    let of = format!(
        "VAR S = FILTER(ADDCOLUMNS(VALUES({c}), \"@a\", CALCULATE({ratio})), NOT ISBLANK([@a])) RETURN SUMX(S, [@a])"
    );
    match r.below(3) {
        0 => format!("({of})"),
        1 => format!("SUMX(VALUES({by}), CALCULATE({of}))"),
        _ => format!("COUNTROWS(FILTER(SUMMARIZE(Sales, {by}), CALCULATE({of}) > 1))"),
    }
}

/// An iterator over the values of columns, over one aggregation, or a near miss of it.
pub(super) fn folded_members(r: &mut Rng) -> String {
    let tables = [
        "VALUES(Prod[Id])",
        "VALUES(Prod[Name])",
        "VALUES(Sales[Prod])",
        "VALUES(Sales[Tag])",
        "VALUES(Sales[Date])",
        "VALUES(Sales[Qty])",
        "VALUES(Cal[Month])",
        "VALUES(Cat[Name])",
        "DISTINCT(Sales[Ship])",
        "DISTINCT(Prod[Price])",
        "SUMMARIZE(Sales, Sales[Tag], Sales[Prod])",
        "SUMMARIZE(Sales, Prod[Name], Cal[Year])",
        "SUMMARIZE(Stock, Prod[Id])",
        "CROSSJOIN(VALUES(Cat[Name]), VALUES(Sales[Tag]))",
        "VALUES(Stock[Prod])",
    ];
    let bodies = [
        "[Amt]",
        "[Units]",
        "[Mass]",
        "[Lines]",
        "[Held]",
        "[Buyers]",
        "[Net]",
        "CALCULATE(SUM(Sales[Amount]))",
        "CALCULATE(AVERAGE(Sales[Amount]))",
        "CALCULATE(AVERAGE(Sales[Qty]))",
        "CALCULATE(AVERAGE(Sales[Weight]))",
        "CALCULATE(MAX(Sales[Qty]))",
        "SUM(Sales[Qty])",
    ];
    let each = [
        "SUMX", "AVERAGEX", "AVERAGEX", "MINX", "MAXX", "COUNTX", "COUNTAX",
    ];
    let (f, g) = (*r.pick(&each), *r.pick(&each));
    let (t, u) = (*r.pick(&tables), *r.pick(&tables));
    let x = *r.pick(&bodies);
    let mut test = |x: &str| {
        let op = *r.pick(COMPARE);
        let with = literal(r);
        match r.below(5) {
            0 => format!("{with} {op} {x}"),
            1 => format!("{x} {op} {with} && {x} < 40"),
            _ => format!("{x} {op} {with}"),
        }
    };
    let (one, other) = (test(x), test("[Units]"));
    match r.below(9) {
        // (in the rows of a table that leads to others, which filter each of its columns)
        8 => {
            let rows = *r.pick(&["Prod", "Cat", "Cal"]);
            format!("{f}({rows}, CALCULATE({g}({t}, {x})))")
        }
        0..=2 => format!("{f}({t}, {x})"),
        3 => format!("COUNTROWS(FILTER({t}, {one}))"),
        4 => format!("{f}(FILTER({t}, {one}), {x})"),
        5 => format!("{f}({t}, {g}({u}, {x}))"),
        6 => format!("{f}({t}, CALCULATE(COUNTROWS(FILTER({u}, {one}))))"),
        _ => format!("{f}(FILTER({t}, {other}), {x})"),
    }
}

/// A condition on a sale beside values of the filter context (`a` and `b`, two variables).
fn cell_test(r: &mut Rng) -> String {
    r.pick(&[
        "Sales[Qty] > a",
        "Sales[Qty] < b",
        "Sales[Qty] * Sales[Weight] > a",
        "Sales[Qty] > a || Sales[Weight] < b",
        "RELATED(Prod[Price]) > a - 1",
        "VAR m = MIN(Sales[Qty]) VAR q = Sales[Qty] RETURN q > m && q - m > a / 4",
        "Sales[Qty] >= MAX(Sales[Qty]) - 1 && Sales[Qty] > a - 9",
        "Sales[Date] = MAX(Sales[Date])",
        "Sales[Qty] > a * COUNTROWS(Sales) / COUNTROWS(ALL(Sales))",
        "[Units] > a",
        "Sales[Qty] IN {1, 2} && Sales[Weight] > a",
        "Sales[Tag] = MAX(Sales[Tag])",
    ])
    .to_string()
}

/// The first or the last of the texts a row makes.
fn least_text(r: &mut Rng) -> Part {
    let of = *r.pick(&[
        "Sales[Tag] & \"-\" & Sales[Qty]",
        "RELATED(Prod[Name]) & Sales[Tag] & Sales[Amount]",
        "IF(Sales[Qty] > 2, Sales[Tag] & RELATED(Cat[Name]), RELATED(Prod[Name]))",
        "Sales[Qty] & RELATED(Cat[Name])",
    ]);
    let f = *r.pick(&["MINX", "MAXX"]);
    if r.chance(50) {
        return Part::leaf(Kind::Number, format!("{f}(Sales, {of})"));
    }
    Part::new(
        Kind::Number,
        &format!("{f}(FILTER(Sales, $), {of})"),
        vec![row_test(r, 1)],
    )
}

fn item(i: usize, n: Part) -> Part {
    Part::new(Kind::Fixed, &format!("\"v{i}\", $"), vec![n])
}

pub(super) fn query(r: &mut Draw) -> Part {
    use Kind::Query as Q;
    let mut groups: Vec<&str> = Vec::new();
    // (two columns of many values make too many cells for the reference)
    let many = [
        "Cal[Date]",
        "Sales[Ship]",
        "Prod[Id]",
        "Prod[Price]",
        "Sales[Prod]",
    ];
    for _ in 0..1 + r.below(3) {
        let g = r.group();
        if !groups.contains(&g) && !(many.contains(&g) && groups.iter().any(|h| many.contains(h))) {
            groups.push(g);
        }
    }
    // (nor three with one of them)
    if groups.iter().any(|g| many.contains(g)) {
        groups.truncate(2);
    }
    let depth = if groups.len() > 1 {
        1 + r.below(2) as u32
    } else {
        1 + r.below(3) as u32
    };
    let g = groups[0];
    let way = *r.pick(&["ASC", "DESC"]);
    let items = |r: &mut Draw, least: usize| {
        let n = 1 + r.below(3) as usize;
        let mut one = |i: usize| {
            let of = if r.chance(6) {
                least_text(r)
            } else {
                number(r, depth)
            };
            item(i, of)
        };
        Part::list(least, (0..n).map(&mut one).collect())
    };
    match r.below(21) {
        0 => Part::new(Q, "EVALUATE ROW($)", vec![items(r, 1)]),
        1 => Part::new(
            Q,
            &format!("EVALUATE ADDCOLUMNS(VALUES({g}), $) ORDER BY {g} {way}"),
            vec![items(r, 1)],
        ),
        2 => Part::new(
            Q,
            &format!("EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES({g}), $), $) ORDER BY {g}"),
            vec![items(r, 1), filter(r, 1)],
        ),
        3 => Part::new(
            Q,
            &format!(
                "EVALUATE TOPN({}, SUMMARIZECOLUMNS({g}, \"v0\", $), [v0], {way}, {g}, ASC) ORDER BY [v0] {way}, {g}",
                1 + r.below(7)
            ),
            vec![number(r, depth)],
        ),
        4 => {
            // rows that tie on every key are the same rows in another order
            let n = 1 + r.below(30);
            Part::new(
                Q,
                &format!(
                    "EVALUATE TOPN({n}, SELECTCOLUMNS(FILTER(Sales, $), \"q\", Sales[Qty], \"t\", Sales[Tag], \"x\", $), \
                     [q], {way}, [t], ASC, [x], DESC) ORDER BY [q], [t], [x]"
                ),
                vec![row_test(r, 2), row_number(r, 1)],
            )
        }
        5 => {
            let g = *r.pick(&["Sales[Tag]", "Prod[Name]", "Cat[Name]", "Cal[Year]", "Sales[Qty]"]);
            Part::new(
                Q,
                &format!("EVALUATE ADDCOLUMNS(SUMMARIZE(Sales, {g}), $) ORDER BY {g}"),
                vec![items(r, 1)],
            )
        }
        6 if groups.len() > 1 => {
            let h = groups[1];
            let (rollup, order) = match r.below(3) {
                0 => (
                    format!("ROLLUPADDISSUBTOTAL({g}, \"sub\", {h}, \"below\")"),
                    "[sub], [below]",
                ),
                1 => (
                    format!("ROLLUPADDISSUBTOTAL(ROLLUPGROUP({g}, {h}), \"sub\")"),
                    "[sub]",
                ),
                _ => (format!("{h}, ROLLUPADDISSUBTOTAL({g}, \"sub\")"), "[sub]"),
            };
            Part::new(
                Q,
                &format!("EVALUATE SUMMARIZECOLUMNS({rollup}, $, $) ORDER BY {order}, {g}, {h}"),
                vec![
                    Part::leaf(
                        Kind::Fixed,
                        format!("TREATAS({{{}, {}}}, Cat[Name])", text_literal(r), text_literal(r)),
                    ),
                    items(r, 1),
                ],
            )
        }
        // groups of rows with expressions, and by a column the rows were given
        19 => Part::new(
            Q,
            &format!("EVALUATE SUMMARIZE(Sales, {g}, \"v0\", $, \"v1\", $) ORDER BY {g}"),
            vec![number(r, 0), number(r, 0)],
        ),
        20 => {
            let g = *r.pick(&["Sales[Tag]", "Cat[Name]", "Sales[Qty]"]);
            Part::new(
                Q,
                &format!(
                    "EVALUATE SUMMARIZE(ADDCOLUMNS(FILTER(Sales, $), \"x\", $), {g}, [x]) ORDER BY {g}, [x]"
                ),
                vec![row_test(r, 0), row_number(r, 1)],
            )
        }
        6 => Part::new(
            Q,
            &format!("EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({g}, \"sub\"), $) ORDER BY [sub], {g}"),
            vec![items(r, 1)],
        ),
        14 => Part::new(
            Q,
            &format!(
                "DEFINE VAR f = FILTER(ALL(Sales[Qty]), Sales[Qty] {} {}) MEASURE Sales[M] = $ \
                 EVALUATE SUMMARIZECOLUMNS({g}, f, \"v0\", [M], \"v1\", CALCULATE([M], ALL(Prod)), \
                 \"v2\", {}(VALUES({}), [M])) ORDER BY {g}",
                r.pick(COMPARE),
                literal(r),
                r.pick(&["SUMX", "MAXX", "COUNTX"]),
                r.pick(&["Prod[Id]", "Sales[Tag]", "Cat[Key]"]),
            ),
            // (often a `CALCULATE`, whose filters see the row the measure is evaluated in)
            vec![if r.chance(40) {
                let of = vec![number(r, 0), filter(r, 1)];
                Part::new(Kind::Number, "CALCULATE($, $)", of)
            } else {
                number(r, depth)
            }],
        ),
        15 => Part::new(
            Q,
            &format!("EVALUATE SUMMARIZECOLUMNS({g}, \"v0\", $) ORDER BY [v0] {way}, {g}"),
            vec![number(r, 1)],
        ),
        16 => Part::new(
            Q,
            &format!(
                "EVALUATE GROUPBY(ADDCOLUMNS(VALUES({g}), \"@x\", $), {g}, \"v0\", SUMX(CURRENTGROUP(), [@x])) ORDER BY {g}"
            ),
            vec![number(r, 1)],
        ),
        17 => Part::new(
            Q,
            "EVALUATE GENERATE(VALUES(Cat[Name]), ADDCOLUMNS(CALCULATETABLE(VALUES(Prod[Name])), \"v0\", $)) \
             ORDER BY Cat[Name], Prod[Name]",
            vec![number(r, 1)],
        ),
        18 => Part::new(
            Q,
            &format!("EVALUATE CALCULATETABLE(SUMMARIZECOLUMNS({g}, \"v0\", $), $, $) ORDER BY {g}"),
            vec![number(r, 1), filter(r, 0), filter(r, 1)],
        ),
        7 => Part::new(
            Q,
            &format!("EVALUATE FILTER(ADDCOLUMNS(VALUES({g}), \"v0\", $), [v0] > 1) ORDER BY {g} {way}"),
            vec![number(r, depth)],
        ),
        n => {
            let mut inside = Vec::new();
            if r.chance(40) {
                let c = *r.pick(&["Prod[Name]", "Cat[Name]", "Sales[Tag]"]);
                inside.push(Part::leaf(
                    Kind::Fixed,
                    format!("TREATAS({{{}, {}}}, {c})", text_literal(r), text_literal(r)),
                ));
            }
            if r.chance(20) {
                inside.push(Part::leaf(
                    Kind::Fixed,
                    format!(
                        "FILTER(ALL(Sales[Qty]), Sales[Qty] {} {})",
                        r.pick(COMPARE),
                        literal(r)
                    ),
                ));
            }
            let order = match n {
                8 | 9 => format!(" ORDER BY {} {way}", groups.join(", ")),
                // (the order of a query without one is each path's own: the rows are compared sorted)
                10 => String::new(),
                _ => format!(" ORDER BY {}", groups.join(", ")),
            };
            let filters = Part::new(
                Kind::Fixed,
                if inside.is_empty() { "$" } else { "$, " },
                vec![Part::list(usize::from(!inside.is_empty()), inside)],
            );
            Part::new(
                Q,
                &format!("EVALUATE SUMMARIZECOLUMNS({}, $$){order}", groups.join(", ")),
                vec![filters, items(r, 1)],
            )
        }
    }
}

// ---------------------------------------------------------------------------------------------
// the comparison
// ---------------------------------------------------------------------------------------------

pub(super) type Answer = Result<Value, String>;

fn rows_of(v: &Value) -> &[Value] {
    v["results"][0]["rows"].as_array().map_or(&[], Vec::as_slice)
}

/// Doubles to the last bit: every path adds them without an error, then rounds once.
pub(super) const EXACT: f64 = 0.0;

/// Whether two cells are one value. Doubles another program added (DirectQuery) may differ by what rounding
/// `size` (the largest number met) gives; whole numbers may not, nor any number where `size` is [`EXACT`].
fn cell(a: &Value, b: &Value, size: f64) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let past = |n: &serde_json::Number| {
                n.as_i64()
                    .is_some_and(|n| n.unsigned_abs() >= 9_000_000_000_000_000)
            };
            // (a double that is exactly that whole number is it, however it is written)
            let exactly = |n: &serde_json::Number| match n.as_i64() {
                Some(n) => Some(i128::from(n)),
                None => n.as_f64().filter(|x| x.fract() == 0.0).map(|x| x as i128),
            };
            if past(x) || past(y) || x.is_i64() && y.is_i64() {
                return x == y || exactly(x).is_some_and(|n| exactly(y) == Some(n));
            }
            let (x, y) = (x.as_f64().unwrap_or(f64::NAN), y.as_f64().unwrap_or(f64::NAN));
            let near = (x - y).abs() <= 1e-12 * x.abs().max(y.abs()) || (x - y).abs() <= 1e-13 * size;
            x == y || size != EXACT && near
        }
        _ => a == b,
    }
}

/// Whether two answers are one: the values, their types, the rows' order (when the query gives
/// one) and the errors.
pub(super) fn agree(a: &Answer, b: &Answer, ordered: bool, size: f64) -> bool {
    let (a, b) = match (a, b) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(a), Err(b)) => return a == b,
        _ => return false,
    };
    let (x, y) = (rows_of(a), rows_of(b));
    if a["results"][0]["columns"] != b["results"][0]["columns"] || x.len() != y.len() {
        return false;
    }
    let mut pairs: (Vec<&Value>, Vec<&Value>) = (x.iter().collect(), y.iter().collect());
    if !ordered {
        for v in [&mut pairs.0, &mut pairs.1] {
            // (zero and minus zero are one number, for `cell` too)
            v.sort_by_cached_key(|r| r.to_string().replace(":-0.0", ":0.0"));
        }
    }
    pairs.0.iter().zip(&pairs.1).all(|(a, b)| {
        let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
            return false;
        };
        a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| cell(v, w, size)))
    })
}

/// The ways a query is answered besides the reference.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Cold,
    Warm,
    NoFacts,
    NoCells,
    NoIterx,
    /// Groupings of more than a few combinations numbered by those that exist, where they can be.
    Fused,
    /// The ways that many members, groups or combinations take: lists for bitmaps, sorts for tables.
    Large,
}

/// Forgets every result kept, those of the roles' states too (`dax.clear_cache` keeps them).
pub(super) fn fresh(s: &mut Session) {
    run(s, "dax.clear_cache", json!({}));
    s.preview.drop_secured();
}

fn answer(s: &mut Session, q: &str, way: Way) -> Answer {
    // (warm: the columns too are as the ways before left them)
    if way != Way::Warm {
        compress_again(s);
        fresh(s);
    }
    super::factrows::set_facts_off(way == Way::NoFacts);
    super::storage::cells::set_cells_off(way == Way::NoCells);
    super::storage::iterx::set_iterx_off(way == Way::NoIterx);
    // (the combinations of values of every cell sorted instead of counted, for one query of two)
    super::storage::iterx::set_tally_few(way == Way::Cold && q.len().is_multiple_of(2));
    super::storage::fused::set_most_groups((way == Way::Fused).then_some(6));
    set_lowered(way == Way::Large);
    let a = evaluate(s, q, true);
    set_lowered(false);
    super::storage::iterx::set_tally_few(false);
    super::factrows::set_facts_off(false);
    super::storage::cells::set_cells_off(false);
    super::storage::iterx::set_iterx_off(false);
    super::storage::fused::set_most_groups(None);
    a
}

/// Rows the reference may visit for one query. The time a query may take is its only other limit but the
/// billions of rows it is allowed, and these comparisons have none: a running total for each tag of
/// each day of each cell took over half an hour.
const REFERENCE_WORK: u64 = 200_000_000;

/// The answer of the general evaluator, or that it needs more than [`REFERENCE_WORK`].
pub(super) fn reference(s: &mut Session, q: &str) -> Answer {
    super::query::with_work_budget(REFERENCE_WORK, || evaluate(s, q, false))
}

/// Whether [`reference`] stopped at its work.
pub(super) fn unanswered(a: &Answer) -> bool {
    matches!(a, Err(e) if e.contains(super::query::OVER_BUDGET))
}

/// The reference said it could not in the work it is allowed.
pub(super) fn gave_up(a: &Answer) -> bool {
    unanswered(a)
        || matches!(a, Err(e) if e.contains("work limit") || e.contains("too many") || e.contains("not supported"))
}

/// What the ways of answering `q` differ in; `None`: nothing.
fn differs(s: &mut Session, q: &str, size: f64, tally: &mut Tally) -> Option<String> {
    // (a variable read by its first rows alone is evaluated there, and its error does not name it)
    let reference = reference(s, q).map_err(|e| match e.strip_prefix("VAR core: ") {
        Some(rest) => rest.to_string(),
        None => e,
    });
    let ordered = q.contains("ORDER BY") || q.contains("EVALUATE ROW");
    match &reference {
        Ok(_) => tally.answered += 1,
        Err(e) => {
            tally.refused += 1;
            let e = e.chars().take(90).collect();
            *tally.errors.entry(e).or_default() += 1;
        }
    }
    // (nothing to compare with, and the other ways may take as long)
    if unanswered(&reference) {
        return None;
    }
    if let Some(why) = super::batch::plan_differs(s, q, &reference, size) {
        return Some(why);
    }
    for way in [
        Way::Warm,
        Way::Cold,
        Way::NoFacts,
        Way::NoCells,
        Way::NoIterx,
        Way::Fused,
        Way::Large,
    ] {
        let got = answer(s, q, way);
        if gave_up(&reference) && got.is_ok() {
            continue;
        }
        if !agree(&reference, &got, ordered, size) {
            let (want, got) = apart(&reference, &got, size);
            return Some(format!("{way:?}\n  reference {want}\n  got       {got}"));
        }
    }
    None
}

/// The rows of `a` and `b` from the first that differs on.
pub(super) fn apart(a: &Answer, b: &Answer, size: f64) -> (String, String) {
    let same = |(x, y): &(&Value, &Value)| {
        x.as_object()
            .zip(y.as_object())
            .is_some_and(|(x, y)| x.iter().all(|(k, v)| y.get(k).is_some_and(|w| cell(v, w, size))))
    };
    let (Ok(x), Ok(y)) = (a, b) else {
        return (shown(a), shown(b));
    };
    let from = rows_of(x).iter().zip(rows_of(y)).take_while(same).count();
    let rest = |v: &Value| {
        let rows = rows_of(v);
        let t = Value::from(rows.get(from..).unwrap_or_default()).to_string();
        format!(
            "{} rows, from {from}: {}",
            rows.len(),
            t.chars().take(700).collect::<String>()
        )
    };
    (rest(x), rest(y))
}

pub(super) fn shown(a: &Answer) -> String {
    let t = match a {
        Ok(v) => Value::from(rows_of(v)).to_string(),
        Err(e) => format!("error: {e}"),
    };
    t.chars().take(1_500).collect()
}

#[derive(Debug, Default)]
struct Tally {
    answered: usize,
    refused: usize,
    errors: std::collections::BTreeMap<String, usize>,
}

/// The largest number a product of the columns of `d` can reach: what rounding its sums is
/// relative to.
pub(super) fn size(d: &Data) -> f64 {
    let most = |table: &str, column: &str| {
        let t = d.tables.iter().filter(|t| t.name == table);
        let c = t.flat_map(|t| &t.columns).filter(|c| c.name == column);
        c.flat_map(|c| &c.values)
            .map(|v| match v {
                CellValue::Int(n) => *n as f64,
                CellValue::Decimal(n) => *n as f64 / 10_000.0,
                CellValue::Real(x) => *x,
                _ => 0.0,
            })
            .fold(1.0, |a: f64, x| a.max(x.abs()))
    };
    most("Sales", "Qty") * most("Sales", "Weight") * most("Prod", "Price").max(most("Prod", "Size"))
}

/// `q` made simpler, then the data smaller, while something differs.
fn shrink(d: &Data, q: Part, secured: bool) -> String {
    let mut t = Tally::default();
    let (mut q, mut d) = (q, d.clone());
    let size = EXACT;
    let mut s = session(&d);
    view(&mut s, &d, secured);
    let mut why = differs(&mut s, &q.text(), size, &mut t).unwrap_or_default();
    let mut tries = 0;
    'smaller: while tries < 1_500 {
        for p in q.simpler() {
            tries += 1;
            if p.text().len() >= q.text().len() {
                continue;
            }
            if let Some(w) = differs(&mut s, &p.text(), size, &mut t) {
                (q, why) = (p, w);
                continue 'smaller;
            }
        }
        break;
    }
    let text = q.text();
    for t_ix in 0..d.tables.len() {
        let mut cut = d.tables[t_ix].rows().div_ceil(2);
        while cut > 0 {
            let mut at = 0;
            while at < d.tables[t_ix].rows() {
                let mut less = d.clone();
                for c in &mut less.tables[t_ix].columns {
                    let end = (at + cut).min(c.values.len());
                    c.values.drain(at..end);
                }
                let mut s = session(&less);
                view(&mut s, &less, secured);
                match differs(&mut s, &text, size, &mut t) {
                    Some(w) => (d, why) = (less, w),
                    None => at += cut,
                }
            }
            cut /= 2;
        }
    }
    let mut out = format!(
        "{text}\n  {why}\n  seg {} both {} many {:?} calc {} calendar {:?}",
        d.seg, d.both, d.many, d.calc, d.calendar
    );
    if secured {
        let _ = write!(out, "\n  roles {:?}, both ways {}", d.roles, d.secured_both);
    }
    for t in d.tables.iter().filter(|t| t.rows() > 0) {
        let _ = write!(out, "\n  {} ({} rows)", t.name, t.rows());
        for row in 0..t.rows().min(8) {
            let cells: Vec<String> = t
                .columns
                .iter()
                .map(|c| format!("{}={:?}", c.name, c.values[row]))
                .collect();
            let _ = write!(out, "\n    {}", cells.join(" "));
        }
    }
    out
}

pub(super) fn var(name: &str, or: u64) -> u64 {
    bicraft_env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(or)
}

/// A number over the query's own table `T` ([`own_tables`]).
fn own_number(r: &mut Rng) -> String {
    let c = *r.pick(&["T[q]", "T[a]", "T[w]", "T[Units]", "T[x]"]);
    let one = |r: &mut Rng| match r.below(7) {
        0..=2 => format!(
            "{}({c})",
            r.pick(&["SUM", "MIN", "MAX", "AVERAGE", "COUNT", "DISTINCTCOUNT"])
        ),
        3 => format!(
            "COUNTROWS({})",
            r.pick(&["T", "VALUES(T[g])", "DISTINCT(T[k])", "ALL(T[g], T[q])"])
        ),
        4 => format!("SUMX(FILTER(T, {}), {c} * T[q])", own_test(r)),
        5 => "SUMX(VALUES(T[k]), CALCULATE(MAX(T[q])))".to_string(),
        _ => "[Lines]".to_string(),
    };
    match r.below(3) {
        0 => one(r),
        1 => format!("CALCULATE({}, {})", one(r), own_test(r)),
        _ => format!(
            "CALCULATE({}, {})",
            one(r),
            r.pick(&[
                "ALL(T)",
                "ALL(T[g])",
                "FILTER(ALL(T[q]), T[q] > 1)",
                "TREATAS(VALUES(Prod[Id]), T[k])",
                "ALLEXCEPT(T, T[g])",
                "VALUES(T[g])",
            ])
        ),
    }
}

fn own_test(r: &mut Rng) -> String {
    let op = *r.pick(COMPARE);
    match r.below(3) {
        0 => format!("T[g] {op} {}", text_literal(r)),
        1 => format!("T[g] IN {{{}, {}}}", text_literal(r), text_literal(r)),
        _ => format!("T[q] {op} {}", literal(r)),
    }
}

/// A query with a table of its own (G347), one of whose columns has the name of a measure.
fn own_tables(r: &mut Rng) -> String {
    let from = if r.chance(50) {
        "Sales".to_string()
    } else {
        format!("FILTER(Sales, {})", row_test(r, 1).text())
    };
    let define = format!(
        "DEFINE TABLE T = SELECTCOLUMNS({from}, \"k\", Sales[Prod], \"g\", Sales[Tag], \"q\", Sales[Qty], \
         \"a\", Sales[Amount], \"w\", Sales[Weight], \"Units\", Sales[Qty] + 1) COLUMN T[x] = T[q] * 2"
    );
    let (a, b) = (own_number(r), own_number(r));
    let g = *r.pick(&["T[g]", "T[k]", "T[q]"]);
    let body = match r.below(11) {
        0 => format!("ROW(\"v0\", {a}, \"v1\", {b})"),
        1 | 2 => format!("SUMMARIZECOLUMNS({g}, \"v0\", {a}, \"v1\", {b}) ORDER BY {g}"),
        3 => format!("ADDCOLUMNS(VALUES({g}), \"v0\", {a}, \"v1\", CALCULATE({b})) ORDER BY {g}"),
        4 => format!("ADDCOLUMNS(SUMMARIZE(T, T[g], T[k]), \"v0\", {a}) ORDER BY T[g], T[k]"),
        5 => format!(
            "SUMMARIZECOLUMNS(Cat[Name], T[g], \"v0\", {a}, \"v1\", [Units]) ORDER BY Cat[Name], T[g]"
        ),
        6 => format!(
            "SELECTCOLUMNS(FILTER(T, {}), \"v0\", [Units] * 2, \"v1\", T[x], \"v2\", [g])",
            own_test(r)
        ),
        7 => format!(
            "ADDCOLUMNS({}, \"v0\", [Units])",
            r.pick(&["T", "VALUES(T[Units])", "VALUES(T[g])"])
        ),
        8 => "ADDCOLUMNS(T, \"v0\", RANKX(T, [Units]), \"v1\", RANKX(ALL(T[Units]), [Units]))".to_string(),
        9 => "TOPN(5, SUMMARIZE(T, T[Units], T[q]), [Units], DESC, T[q])".to_string(),
        _ => "ROW(\"v0\", SUMX(T, [Units]), \"v1\", MAXX(FILTER(T, [Units] > 2), [Units] - T[q]), \"v2\", \
             CALCULATE(COUNTROWS(T), FILTER(T, [Units] > 2)))"
            .to_string(),
    };
    let mut q = format!("{define} EVALUATE {body}");
    if r.chance(50) {
        q = q.replace(" COLUMN T[x] = T[q] * 2", "").replace("T[x]", "T[q]");
    }
    if r.chance(20) {
        // the column with the measure's name is added to the table, and read by a measure
        q = q
            .replace(", \"Units\", Sales[Qty] + 1)", ") COLUMN T[Units] = T[q] + 1")
            .replace("[Lines]", "[Mine]")
            .replace("DEFINE", "DEFINE MEASURE Sales[Mine] = SUMX(T, [Units])");
    }
    if r.chance(50) {
        // the measure is the query's, over the table itself
        q = q
            .replace("Units", "Own")
            .replace("DEFINE", "DEFINE MEASURE Sales[Own] = SUM(T[a])");
    }
    q
}

/// Queries over one model.
const PER_MODEL: u64 = 12;

/// A query's own table is one more table to every path, and its columns hold what the model's do:
/// aggregated by one of them they give the model's rows.
#[test]
fn a_querys_own_tables_answer_as_the_general_evaluator() {
    let cases = var("BICRAFT_FUZZ_CASES", 360);
    let start = var("BICRAFT_FUZZ_SEED", 0x0347_0001);
    let mut tally = Tally::default();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = data(&mut r, false);
        let size = EXACT;
        let mut s = session(&d);
        for k in 0..PER_MODEL {
            let q = own_tables(&mut r);
            if differs(&mut s, &q, size, &mut tally).is_some() {
                panic!(
                    "seed {seed} query {k}: {}",
                    shrink(&d, Part::leaf(Kind::Query, q), false)
                );
            }
        }
        for agg in [
            "SUM(#[Qty])",
            "COUNTROWS(#)",
            "DISTINCTCOUNT(#[Prod])",
            "MAX(#[Weight])",
        ] {
            let of = |t: &str| {
                let v = agg.replace('#', t);
                format!("EVALUATE SUMMARIZECOLUMNS({t}[Tag], \"v\", {v}) ORDER BY {t}[Tag]")
            };
            let own = evaluate(&mut s, &format!("DEFINE TABLE T = Sales {}", of("T")), true).unwrap();
            let model = evaluate(&mut s, &of("Sales"), true).unwrap();
            let named = Value::from(rows_of(&own)).to_string().replace("\"T[", "\"Sales[");
            assert_eq!(
                named,
                Value::from(rows_of(&model)).to_string(),
                "seed {seed} {agg}"
            );
        }
    }
    println!(
        "{} answered, {} refused: {:#?}",
        tally.answered, tally.refused, tally.errors
    );
    assert!(tally.answered > tally.refused * 4, "{tally:?}");
}

/// `TOPN` over a grouping in the order of its columns, as a table visual asks for its first rows, and
/// near misses of it: a grand total beside, a condition on a value, values that read other rows.
pub(super) fn first_rows_query(r: &mut Draw) -> String {
    let mut groups: Vec<&'static str> = Vec::new();
    for _ in 0..1 + r.below(3) {
        let g = r.group();
        if !groups.contains(&g) {
            groups.push(g);
        }
    }
    let way = |r: &mut Draw| *r.pick(&["ASC", "ASC", "DESC"]);
    let value = |r: &mut Draw| match r.below(8) {
        0 => format!("[{}]", r.measure()),
        1 => format!("IGNORE({})", r.pick(&["[Units]", "[Amt]"])),
        2 => format!("MAX({})", r.pick(FACT_COLUMNS)),
        3 => format!("DIVIDE([Amt], [Units]) - {}", literal(r)),
        _ => (*r.pick(&[
            "[Units]", "[Amt]", "[Mass]", "[Lines]", "[Net]", "[Mean]", "[Rate]", "[Held]", "[Buyers]",
        ]))
        .to_string(),
    };
    let mut items = format!("\"v0\", {}", value(r));
    if r.chance(40) {
        let _ = write!(items, ", \"v1\", {}", value(r));
    }
    let columns = groups.join(", ");
    let total = r.chance(35);
    let by = match total {
        true => format!("ROLLUPADDISSUBTOTAL(ROLLUPGROUP({columns}), \"sub\")"),
        false => columns,
    };
    let kept = match r.chance(35) {
        true => {
            let of = *r.pick(&[
                "TREATAS({#, #}, Sales[Tag])",
                "TREATAS({#, #}, Cat[Name])",
                "FILTER(KEEPFILTERS(VALUES(Prod[Name])), Prod[Name] <> #)",
                "FILTER(KEEPFILTERS(VALUES(Sales[Qty])), Sales[Qty] > 0)",
                "FILTER(VALUES(Cal[Month]), Cal[Month] <> 2)",
                "FILTER(Sales, Sales[Qty] < 7)",
                "FILTER(ALL(Prod), Prod[Id] > 0)",
                "FILTER(KEEPFILTERS(SUMMARIZECOLUMNS(Prod[Name], \"m\", [Lines])), [m] > 2)",
            ]);
            let mut kept = of.to_string();
            while kept.contains('#') {
                kept = kept.replacen('#', &text_literal(r), 1);
            }
            format!("{kept}, ")
        }
        false => String::new(),
    };
    let mut from = format!("SUMMARIZECOLUMNS({by}, {kept}{items})");
    if r.chance(25) {
        from = format!("FILTER({from}, [v0] {} {})", r.pick(COMPARE), literal(r));
    }
    let mut keys = Vec::new();
    if total {
        keys.push(("[sub]", way(r)));
    }
    // (the order of all of them, so that no two rows tie)
    keys.extend(groups.iter().map(|g| (*g, way(r))));
    let keys = |between: &str| {
        let one = keys.iter().map(|(k, w)| format!("{k}{between}{w}"));
        one.collect::<Vec<_>>().join(", ")
    };
    let n = r.pick(&[1u64, 2, 3, 5, 9, 30]);
    let top = |from: &str| format!("TOPN({n}, {from}, {})", keys(", "));
    match r.chance(30) {
        true => format!(
            "DEFINE VAR c = {from} VAR w = {} EVALUATE w ORDER BY {}",
            top("c"),
            keys(" ")
        ),
        false => format!("EVALUATE {} ORDER BY {}", top(&from), keys(" ")),
    }
}

/// The first rows of a grouping, read from the first values of its columns
/// (`preview_eval_leading.rs`), are those of the whole grouping.
#[test]
fn the_first_rows_of_a_grouping_are_those_of_the_whole() {
    let _evaluator = crate::preview::by_evaluator();
    let cases = var("BICRAFT_FUZZ_CASES", 180);
    let start = var("BICRAFT_FUZZ_SEED", 0x0746_0001);
    let count = |of: &'static std::thread::LocalKey<std::cell::Cell<usize>>| of.with(std::cell::Cell::get);
    let (n0, p0) = (count(&super::leading::LEADING), count(&super::leading::PARTS));
    let mut tally = Tally::default();
    // (first a model whose blank name comes before an empty text of many rows, then one whose role takes away the
    // blank row that every sale is under: G920)
    let seeds = [100_003, 10_907_815]
        .into_iter()
        .chain((0..cases.div_ceil(PER_MODEL)).map(|m| start.wrapping_add(m)));
    for seed in seeds {
        let mut r = Rng(seed);
        let rows = 60 + r.below(300);
        let d = data_of(&mut r, false, rows);
        let size = size(&d);
        let mut s = session(&d);
        let mut r = Draw::of(r, &d);
        for k in 0..PER_MODEL {
            let q = first_rows_query(&mut r);
            let secured = !d.roles.is_empty() && k % 3 == 0;
            view(&mut s, &d, secured);
            // (a variable evaluated where it is first read names its error by the one that reads it)
            if q.starts_with("DEFINE") && evaluate(&mut s, &q, false).is_err() {
                continue;
            }
            if differs(&mut s, &q, size, &mut tally).is_some() {
                panic!(
                    "seed {seed} query {k}: {}",
                    shrink(&d, Part::leaf(Kind::Query, q), secured)
                );
            }
        }
    }
    let n = count(&super::leading::LEADING) - n0;
    let parts = count(&super::leading::PARTS) - p0;
    println!(
        "{} answered, {} refused, {n} by their first values in {parts} parts: {:#?}",
        tally.answered, tally.refused, tally.errors
    );
    // (each query is asked several times; `preview_eval_leading_tests.rs` has the kinds of parts)
    assert!(n as u64 >= cases / 4, "{n} in {parts} parts, {tally:?}");
}

#[test]
fn every_fast_path_answers_as_the_general_evaluator() {
    compare_drawn(query);
}

/// `TOTALYTD`, last year, moving averages, balances, the last day with rows, one over another, under filters
/// and by columns that read the calendar or not.
#[test]
fn measures_over_other_days_answer_as_the_general_evaluator() {
    let _evaluator = crate::preview::by_evaluator();
    use super::storage::cells::periods::period_hits;
    let firsts = || super::topn::FIRST_ROWS.with(std::cell::Cell::get);
    let (before, cut) = (period_hits(), firsts());
    let compared = compare_drawn(query_over_days);

    // (some data has no day the path takes, or the calculation groups turn it off)
    let hits = period_hits() - before;
    println!("{hits} measures in one pass, over {compared} queries");
    // (a few queries alone may all be of data the path leaves)
    if compared < 100 {
        return;
    }
    assert!(firsts() > cut);
    assert!(hits * 2 > compared, "{hits} of {compared}");
}

/// Running totals by month, years to date and years before written by hand: conditions on the rows of a table
/// against values of the cell (G804).
#[test]
fn conditions_up_to_a_value_of_the_cell_answer_as_the_general_evaluator() {
    let _evaluator = crate::preview::by_evaluator();
    use super::storage::cells::periods::upto::upto_hits;
    let before = upto_hits();
    let compared = compare_drawn_over(&[8_202_060], |_, _| {}, query_upto);
    let hits = upto_hits() - before;
    println!("{hits} measures in one pass, over {compared} queries");
    // (a few queries alone may all be of data the path leaves)
    assert!(compared < 100 || hits * 4 > compared, "{hits} of {compared}");
}

/// Ranks among the members that a condition on a measure keeps.
#[test]
fn ranks_among_kept_members_answer_as_the_general_evaluator() {
    let _evaluator = crate::preview::by_evaluator();
    use super::storage::cells::ahead::ahead_hits;
    let before = ahead_hits();
    let compared = compare_drawn(query_ranks);
    let hits = ahead_hits() - before;
    println!("{hits} counts and sums of the members ahead, over {compared} queries");
    // (a few queries alone may hold none)
    assert!(compared < 100 || hits * 8 > compared, "{hits} of {compared}");
}

/// Queries of `query` on every path; how many were answered.
fn compare_drawn(query: fn(&mut Draw) -> Part) -> usize {
    compare_drawn_over(&[], |_, _| {}, query)
}

/// [`compare_drawn`] over models that `change` changes, the first ones from the seeds `kept`: they showed a wrong
/// answer once.
fn compare_drawn_over(kept: &[u64], change: fn(&mut Rng, &mut Data), query: fn(&mut Draw) -> Part) -> usize {
    let _own = super::batch::own_types();
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x5A3E_0301);
    let most = var("BICRAFT_FUZZ_FAILURES", 3) as usize;
    let mut failures: Vec<String> = Vec::new();
    let mut tally = Tally::default();
    let drawn = (0..cases.div_ceil(PER_MODEL)).map(|m| start.wrapping_add(m));
    for seed in kept.iter().copied().chain(drawn) {
        let mut r = Rng(seed);
        let mut d = data(&mut r, false);
        change(&mut r, &mut d);
        let size = EXACT;
        let mut s = session(&d);
        let mut r = Draw::of(r, &d);
        for k in 0..PER_MODEL {
            let q = query(&mut r);
            // (what is kept for the roles' rows is not to serve the whole data, nor the reverse)
            let secured = !d.roles.is_empty() && k % 3 != 0;
            view(&mut s, &d, secured);
            if differs(&mut s, &q.text(), size, &mut tally).is_some() {
                failures.push(format!("seed {seed} query {k}: {}", shrink(&d, q, secured)));
                break;
            }
        }
        if failures.len() >= most {
            break;
        }
    }
    println!(
        "{} answered, {} refused: {:#?}",
        tally.answered, tally.refused, tally.errors
    );
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    assert!(
        tally.answered * 10 >= (tally.answered + tally.refused) * 7,
        "{tally:?}"
    );
    tally.answered
}

/// The model of `d` written as M, saved as a PBIX and opened again, whole or by ranges.
#[test]
fn a_saved_and_reopened_model_answers_as_before() {
    let _own = super::batch::own_types();
    let cases = var("BICRAFT_FUZZ_CASES", 96);
    let start = var("BICRAFT_FUZZ_SEED", 0x5A3E_7001);
    let dir = TempDir::new("same-answers");
    let mut failures: Vec<String> = Vec::new();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = data(&mut r, false);
        let size = EXACT;
        let mut held = session(&d);
        let mut written = Session::new();
        for (id, p) in steps(&d, true) {
            run(&mut written, id, p);
        }
        let path = dir.join(format!("{m}.pbix"));
        run(&mut written, "file.save_as", json!({"path": path}));
        let opened: Vec<Session> = [super::super::RANGED_FROM, 0]
            .into_iter()
            .map(|min| {
                super::super::set_ranged_min(min);
                let mut s = Session::new();
                run(&mut s, "file.open", json!({"path": path}));
                super::super::set_ranged_min(super::super::RANGED_FROM);
                s
            })
            .collect();
        let mut all = vec![("before saving", written)];
        all.extend(["opened", "opened by ranges"].into_iter().zip(opened));
        let mut r = Draw::of(r, &d);
        'queries: for k in 0..PER_MODEL {
            let q = query(&mut r).text();
            let secured = k % 3 != 0;
            view(&mut held, &d, secured);
            for (_, s) in &mut all {
                view(s, &d, secured);
            }
            let ordered = q.contains("ORDER BY") || q.contains("EVALUATE ROW");
            let want = reference(&mut held, &q);
            for (what, s) in &mut all {
                for storage in [false, true] {
                    let got = evaluate(s, &q, storage);
                    if gave_up(&want) && got.is_ok() {
                        continue;
                    }
                    if !agree(&want, &got, ordered, size) {
                        let (want, got) = apart(&want, &got, size);
                        failures.push(format!(
                            "seed {seed} query {k}, {what}, storage {storage}: {q}\n  in memory {want}\n  got       {got}"
                        ));
                        break 'queries;
                    }
                }
            }
        }
        if failures.len() >= 4 {
            break;
        }
    }
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
}

/// A visual of a page and what is done to it: the command that adds it, those that follow (each
/// given the visual's name), and what it is, for a failure.
#[derive(Clone)]
struct Shown {
    add: Value,
    then: Vec<(&'static str, Value)>,
    what: String,
}

/// A value of a visual.
fn shown_value(r: &mut Draw) -> String {
    // (a model with calculation groups takes measures alone)
    if !r.calc && r.chance(33) {
        return format!(
            "{}({})",
            r.pick(&["Sum", "Avg", "Min", "Max", "Count"]),
            r.pick(NUMBER_COLUMNS)
        );
    }
    format!("[{}]", r.measure())
}

/// A visual of random fields: a table or a slicer (its fields in a random order), a matrix, a
/// chart; with or without a sort and a filter.
fn visual(r: &mut Draw) -> Shown {
    let mut fields: Vec<(&str, String)> = Vec::new();
    let kind = match r.below(12) {
        0..=4 => {
            for _ in 0..1 + r.below(3) {
                fields.push(("Values", r.group().to_string()));
            }
            for _ in 0..r.below(4) {
                fields.push(("Values", shown_value(r)));
            }
            "tableEx"
        }
        5..=8 => {
            for _ in 0..1 + r.below(3) {
                fields.push(("Rows", r.group().to_string()));
            }
            for _ in 0..r.below(3) {
                fields.push(("Columns", r.group().to_string()));
            }
            for _ in 0..1 + r.below(3) {
                fields.push(("Values", shown_value(r)));
            }
            "pivotTable"
        }
        _ => {
            fields.push(("Category", r.group().to_string()));
            if r.chance(40) {
                fields.push(("Series", r.group().to_string()));
                fields.push(("Y", shown_value(r)));
            } else {
                for _ in 0..1 + r.below(3) {
                    fields.push(("Y", shown_value(r)));
                }
            }
            r.pick::<&str>(&["lineChart", "columnChart", "barChart", "areaChart"])
        }
    };
    let mut seen = Vec::new();
    fields.retain(|(_, f)| {
        !seen.contains(f) && {
            seen.push(f.clone());
            true
        }
    });
    let kind = match fields.len() {
        1 => "listSlicer",
        _ => kind,
    };
    let list: Vec<Value> = fields
        .iter()
        .map(|(role, field)| json!({"role": role, "field": field}))
        .collect();
    let mut then = Vec::new();
    // (a matrix is sorted by its rows, or by a value)
    let sorted: Vec<&String> = fields
        .iter()
        .filter(|(role, _)| !matches!(*role, "Columns" | "Series"))
        .map(|(_, f)| f)
        .collect();
    if r.chance(if kind == "tableEx" { 70 } else { 40 }) {
        let field = *r.pick(&sorted);
        then.push((
            "visual.set_sort",
            json!({"field": field, "direction": r.pick(&["asc", "desc"])}),
        ));
    }
    if r.chance(50) {
        then.push((
            "visual.filter",
            match r.below(5) {
                0 => json!({"field": "Sales[Tag]", "in": ["ab", "x", null]}),
                1 => json!({"field": "Sales[Qty]", "op": ">", "value": r.below(6)}),
                2 => json!({"field": "Prod[Name]", "in": ["AB", "é", ""]}),
                3 if r.calc => json!({"field": "Calc[Name]", "in": [r.pick(&["To date", "Part", "Large"])]}),
                3 if r.many => json!({"field": "Team[Squad]", "in": ["ab", "x", null]}),
                _ => json!({"field": "Cal[Year]", "op": "<=", "value": 2021}),
            },
        ));
    }
    if r.chance(25) {
        then.push((
            "visual.filter",
            match r.below(3) {
                0 => {
                    // (a blank passes the first)
                    let op = if r.chance(50) { "<=" } else { ">" };
                    json!({"field": "[Units]", "op": op, "value": r.below(9)})
                }
                1 => json!({"field": "[Lines]", "op": ">", "value": 2}),
                _ => json!({"field": fields[0].1, "top": 1 + r.below(4), "by": format!("[{}]", r.pick(&["Units", "Lines", "Held"])),
                            "direction": r.pick(&["top", "bottom"])}),
            },
        ));
    }
    if r.chance(12) && kind != "listSlicer" {
        then.push((
            "visual.show_items_no_data",
            json!({"role": fields[0].0, "show": true}),
        ));
    }
    if kind == "pivotTable" {
        for role in ["Rows", "Columns"] {
            if fields.iter().filter(|(f, _)| *f == role).count() > 1 && r.chance(75) {
                then.push(("visual.expand", json!({"role": role, "all": true})));
            }
        }
    }
    let what = format!("{kind} {fields:?} then {then:?}");
    let add = json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": list});
    Shown { add, then, what }
}

/// What sets the draw of the lists of a model apart from that of its other questions.
const LISTS: u64 = 0x0593_0000_0000;
/// And that of its visuals of [`summarized`].
const SUMMARIZED: u64 = 0x0628_0000_0000;

/// A list of columns without a value: a table or a slicer of one column or several, of one table or
/// several, sorted or not, under filters on columns and on measures (some that a blank passes, one that is
/// never blank), a top N, with the items that have no data now and then.
fn list(r: &mut Draw) -> Shown {
    let mut fields: Vec<&str> = Vec::new();
    // (two dimensions, whose rows are some fact's, under a top N by any fact)
    let apart = r.chance(35);
    if apart {
        fields.push(r.pick::<&str>(&["Prod[Name]", "Prod[Id]", "Cat[Key]", "Cat[Name]", "Info[Grade]"]));
        fields.push(r.pick::<&str>(&["Cal[Month]", "Cal[Year]", "Cal[Date]"]));
    }
    let one = r.chance(50);
    for _ in 0..if apart { 0 } else { 1 + r.below(3) } {
        let f = r.group();
        let table = |f: &str| f.split('[').next().unwrap_or_default().to_string();
        let other = one && fields.first().is_some_and(|x| table(x) != table(f));
        if !other && !fields.contains(&f) {
            fields.push(f);
        }
    }
    let kind = match fields.len() {
        1 => *r.pick(&["listSlicer", "listSlicer", "slicer", "tableEx"]),
        _ => "tableEx",
    };
    let list: Vec<Value> = fields
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let mut then = Vec::new();
    if r.chance(40) {
        let field = *r.pick(&fields);
        then.push((
            "visual.set_sort",
            json!({"field": field, "direction": r.pick(&["asc", "desc"])}),
        ));
    }
    if r.chance(if apart { 10 } else { 35 }) {
        then.push((
            "visual.filter",
            match r.below(6) {
                0 => json!({"field": "Sales[Tag]", "in": ["ab", "x", null]}),
                1 => json!({"field": "Sales[Qty]", "op": ">", "value": r.below(6)}),
                2 => json!({"field": "Prod[Name]", "in": ["AB", "é", "", null]}),
                3 => json!({"field": "Cat[Rank]", "in": [0, 1, null]}),
                4 if r.many => json!({"field": "Team[Squad]", "in": ["ab", "x", null]}),
                _ => json!({"field": "Cal[Year]", "op": "<=", "value": 2021}),
            },
        ));
    }
    if apart || r.chance(55) {
        let op = *r.pick(&["<=", "<", ">", ">=", "=", "<>"]);
        then.push((
            "visual.filter",
            match if apart { 5 } else { r.below(6) } {
                0 | 1 => json!({"field": "[Units]", "op": op, "value": r.below(9)}),
                2 => json!({"field": "[Always]", "op": op, "value": r.below(4)}),
                3 => json!({"field": "[Held]", "op": op, "value": r.below(9)}),
                _ => json!({"field": fields[0], "top": 1 + r.below(4),
                            "by": format!("[{}]", r.pick(&["Units", "Lines", "Held", "Always"])),
                            "direction": r.pick(&["top", "bottom"])}),
            },
        ));
    }
    if r.chance(15) && kind == "tableEx" {
        then.push((
            "visual.show_items_no_data",
            json!({"role": "Values", "show": true}),
        ));
    }
    Shown {
        what: format!("{kind} {fields:?} then {then:?}"),
        add: json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
        then,
    }
}

/// The windows of a visual's rows (a matrix's with its subtotals), whichever way they are made: from the evaluator
/// without the storage engine and every row written, from the storage engine, kept as columns, and
/// as the table's first rows alone.
#[test]
fn every_way_to_a_visuals_rows_gives_the_same_windows() {
    // (a chosen value keeps its own type, as in the evaluator, G656)
    let _own = super::batch::own_types();
    let cases = var("BICRAFT_FUZZ_CASES", 60);
    let start = var("BICRAFT_FUZZ_SEED", 0x5A3E_9501);
    let mut failures: Vec<String> = Vec::new();
    let (mut answered, mut aggregated, mut drawn) = (0u64, 0u64, 0u64);
    let mut planned = 0u64;
    let mut refused = std::collections::BTreeMap::<String, usize>::new();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = data(&mut r, true);
        let size = EXACT;
        let mut s = Session::new();
        for (id, p) in steps(&d, false) {
            run(&mut s, id, p);
        }
        run(&mut s, "report.new", json!({}));
        let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
        run(
            &mut s,
            "page.rename",
            json!({"page": page, "display_name": "Main"}),
        );
        let mut visuals = Vec::new();
        let mut r = Draw::of(r, &d);
        // (the lists by a draw of their own: what a seed asks besides them stays the same)
        let mut l = Draw::of(Rng(seed ^ LISTS), &d);
        let mut w = Draw::of(Rng(seed ^ SUMMARIZED), &d);
        let asked: Vec<Shown> = (0..PER_MODEL / 3)
            .map(|_| list(&mut l))
            .chain((0..PER_MODEL).map(|_| visual(&mut r)))
            .chain((0..PER_MODEL / 3).map(|_| summarized(&mut w)))
            .collect();
        for Shown { add, then, what } in asked {
            let v = run(&mut s, "visual.add", add)["visual"].clone();
            for (id, mut p) in then {
                p["page"] = json!("Main");
                p["visual"] = v.clone();
                run(&mut s, id, p);
            }
            visuals.push((v, what));
        }
        inject(&s, &d);
        // (a matrix's rows made row by row hold such identifiers as they are, its subtotals as
        // doubles: G286)
        let long = d.tables.iter().filter(|t| t.name == "Prod").any(|t| {
            let first = t.columns.first().and_then(|c| c.values.first());
            matches!(first, Some(CellValue::Int(n)) if *n > 1 << 53)
        });
        for (k, (v, what)) in visuals.into_iter().enumerate() {
            let secured = k % 3 != 0;
            view(&mut s, &d, secured);
            for (offset, limit) in [(0, 1_000), (3, 20)] {
                // (storage engine, kept as columns, first rows alone, the report's aggregations, the
                // row-by-row evaluator where it can, the plan by blocks)
                let mut ways = [
                    (false, false, Some(false), false, false, false),
                    (true, false, Some(false), false, false, false),
                    (true, true, None, false, false, false),
                    (true, true, Some(true), false, false, false),
                    (true, true, None, true, false, false),
                    (true, true, None, false, true, false),
                    (true, false, Some(false), false, false, true),
                ]
                .into_iter()
                .map(|(storage, columns, first, aggregated, by_row, by_plan)| {
                    super::super::set_row_by_row_first(by_row);
                    set_test_aggregations(Some(aggregated), Some(1), true);
                    fresh(&mut s);
                    super::set_storage_engine(storage);
                    super::super::columns::set_columns_off(!columns);
                    super::super::set_first_rows(first);
                    if aggregated {
                        run(&mut s, "dax.aggregations", json!({"build": true}));
                    }
                    let p = json!({"page": "Main", "visual": v, "offset": offset, "limit": limit});
                    let mut rows = || super::query::without_time_budget(|| s.execute("visual.rows", &p));
                    let data = match by_plan {
                        true => {
                            let before = super::batch::answers();
                            let data = super::batch::by_plan(rows).0;
                            planned += u64::from(super::batch::answers() > before);
                            data
                        }
                        false => rows(),
                    };
                    // (a chart of two columns of one category has no windows)
                    let data = data.unwrap_or_else(|e| json!({"data": {"status": "refused", "reason": e}}));
                    if aggregated {
                        let hits = run(&mut s, "dax.aggregations", json!({}))["hits"].as_u64();
                        drawn += u64::from(hits > Some(0));
                    }
                    super::set_storage_engine(true);
                    super::super::columns::set_columns_off(false);
                    super::super::set_first_rows(None);
                    super::super::set_row_by_row_first(false);
                    set_test_aggregations(None, None, false);
                    data["data"].clone()
                })
                .enumerate();
                // (the first that no limit stopped)
                let want = ways.next().map(|(_, w)| w).unwrap_or_default();
                let want = match stopped(&want) {
                    true => ways
                        .by_ref()
                        .map(|(_, w)| w)
                        .find(|w| !stopped(w))
                        .unwrap_or(want),
                    false => want,
                };
                if want["status"] != "ok" || stopped(&want) {
                    let why = want["reason"]
                        .as_str()
                        .unwrap_or_default()
                        .chars()
                        .take(90)
                        .collect();
                    *refused.entry(why).or_default() += 1;
                    continue;
                }
                answered += 1;
                for (way, mut got) in ways {
                    let by_row = way == 5;
                    if by_row && long && what.starts_with("pivotTable") || stopped(&got) {
                        continue;
                    }
                    // the first rows alone may only say how many rows there are more than
                    if got["total_rows"].is_null()
                        && got["total_rows_over"].as_u64() < want["total_rows"].as_u64()
                        && got["truncated"] == true
                        && let Some(o) = got.as_object_mut()
                    {
                        o.remove("total_rows_over");
                        o.insert("total_rows".into(), want["total_rows"].clone());
                    }
                    if !close(&want, &got, size) {
                        let (want, got) = parted(&want, &got, size);
                        let cut = |v: &Value| v.to_string().chars().take(1_600).collect::<String>();
                        failures.push(format!(
                            "seed {seed} from {offset}, way {way}, roles {:?}: {what}\n  want {}\n  got  {}",
                            secured.then_some(&d.roles),
                            cut(&want),
                            cut(&got)
                        ));
                        break;
                    }
                }
            }
        }
        // the queries of the report's aggregations, whatever they ask
        for k in 0..PER_MODEL {
            let q = query(&mut r).text();
            view(&mut s, &d, k % 3 != 0);
            let want = reference(&mut s, &q);
            set_test_aggregations(Some(true), Some(1), true);
            fresh(&mut s);
            run(&mut s, "dax.aggregations", json!({"build": true}));
            let got = evaluate(&mut s, &q, true);
            let hits = run(&mut s, "dax.aggregations", json!({}));
            aggregated += hits["hits"].as_u64().unwrap_or(0);
            set_test_aggregations(None, None, false);
            let ordered = q.contains("ORDER BY") || q.contains("EVALUATE ROW");
            if !agree(&want, &got, ordered, size) && !gave_up(&want) {
                let (want, got) = apart(&want, &got, size);
                failures.push(format!(
                    "seed {seed} aggregated query {k}: {q}\n  reference {want}\n  got       {got}"
                ));
                break;
            }
        }
        if failures.len() >= 6 {
            break;
        }
    }
    println!(
        "{answered} answered, {planned} of them by blocks, {drawn} from aggregations, {aggregated} scans read from aggregations, refused {refused:#?}"
    );
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    assert!(
        answered >= cases && aggregated >= cases && drawn * 8 >= answered,
        "{answered} answered, {drawn} and {aggregated} aggregated, {refused:?}"
    );
    assert!(planned * 4 >= answered, "{planned} of {answered} by blocks");
}

/// Models of enough sales to fill a continuous axis past its points.
const LINE_ROWS: std::ops::Range<u64> = 700..2_600;

/// A chart's whole range over a continuous axis: its points chosen from the column store's codes,
/// from the evaluated rows, and once every row is written, with and without the storage engine.
#[test]
fn every_way_to_a_continuous_axis_draws_the_same_points() {
    let cases = var("BICRAFT_FUZZ_CASES", 48);
    let start = var("BICRAFT_FUZZ_SEED", 0x5A3E_B001);
    let mut failures: Vec<String> = Vec::new();
    let (mut answered, mut reduced) = (0u64, 0u64);
    let mut refused = std::collections::BTreeMap::<String, usize>::new();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let rows = LINE_ROWS.start + r.below(LINE_ROWS.end - LINE_ROWS.start);
        let mut d = data_of(&mut r, true, rows);
        // implicit aggregations, which the codes are read for, need a model without groups
        d.calc = false;
        // an axis of as many values as rows, now and then with ties, blanks and far ones
        let weight = |r: &mut Rng, k: u64| match r.below(40) {
            0 => null(),
            1 => CellValue::Real(3.0),
            2 => CellValue::Real(1.0e7),
            3 => CellValue::Real(f64::INFINITY),
            _ => CellValue::Real((k * 7 % rows) as f64 / 8.0 - 50.0),
        };
        let far = r.chance(20);
        for t in d.tables.iter_mut().filter(|t| t.name == "Sales") {
            for c in t.columns.iter_mut().filter(|c| c.name == "Weight") {
                c.values = (0..rows)
                    .map(|k| match weight(&mut r, k) {
                        CellValue::Real(x) if !far && x > 1.0e6 => CellValue::Real(x.min(9.0)),
                        v => v,
                    })
                    .collect();
            }
        }
        let size = EXACT;
        let mut s = Session::new();
        for (id, p) in steps(&d, false) {
            run(&mut s, id, p);
        }
        run(&mut s, "report.new", json!({}));
        let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
        run(
            &mut s,
            "page.rename",
            json!({"page": page, "display_name": "Main"}),
        );
        let mut r = Draw::of(r, &d);
        let mut visuals = Vec::new();
        for _ in 0..PER_MODEL {
            let axis = *r.pick(&[
                "Sales[Weight]",
                "Sales[Weight]",
                "Sales[Date]",
                "Cal[Date]",
                "Sales[Amount]",
            ]);
            let mut fields = vec![json!({"role": "Category", "field": axis})];
            let legend = r.chance(75);
            if legend {
                let by = *r.pick(&[
                    "Sales[Tag]",
                    "Sales[Qty]",
                    "Prod[Name]",
                    "Cat[Name]",
                    "Prod[Id]",
                    "Sales[Paid]",
                ]);
                fields.push(json!({"role": "Series", "field": by}));
            }
            for _ in 0..if legend { 1 } else { 1 + r.below(4) } {
                let field = shown_value(&mut r);
                if !fields.iter().any(|f| f["field"] == field) {
                    fields.push(json!({"role": "Y", "field": field}));
                }
            }
            let mut what = format!("{fields:?}");
            let kind = r.pick::<&str>(&["lineChart", "areaChart"]);
            let v = run(
                &mut s,
                "visual.add",
                json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
            )["visual"]
                .clone();
            if r.chance(40) {
                let direction = r.pick(&["asc", "desc"]);
                run(
                    &mut s,
                    "visual.set_sort",
                    json!({"page": "Main", "visual": v, "field": axis, "direction": direction}),
                );
                let _ = write!(what, " {direction}");
            }
            if r.chance(30) {
                run(
                    &mut s,
                    "visual.filter",
                    json!({"page": "Main", "visual": v, "field": "Sales[Qty]", "op": ">", "value": 1}),
                );
                what.push_str(" filtered");
            }
            visuals.push((v, what));
        }
        inject(&s, &d);
        for (k, (v, what)) in visuals.into_iter().enumerate() {
            let secured = k % 3 != 0;
            view(&mut s, &d, secured);
            // (storage engine, points once every row is written, points from the codes)
            let mut ways = [
                (false, true, false),
                (false, false, false),
                (true, true, false),
                (true, false, false),
                (true, false, true),
            ]
            .into_iter()
            .map(|(storage, written, codes)| {
                fresh(&mut s);
                super::set_storage_engine(storage);
                super::super::set_reduce_once_written(written);
                super::super::set_reduce_by_codes(codes);
                let p = json!({"page": "Main", "visual": v});
                let data = super::query::without_time_budget(|| s.execute("visual.rows", &p));
                super::set_storage_engine(true);
                super::super::set_reduce_once_written(false);
                super::super::set_reduce_by_codes(true);
                data.map_or_else(
                    |e| json!({"status": "refused", "reason": e}),
                    |d| d["data"].clone(),
                )
            });
            let want = ways.next().unwrap_or_default();
            if want["status"] != "ok" || stopped(&want) {
                let why = want["reason"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(90)
                    .collect();
                *refused.entry(why).or_default() += 1;
                continue;
            }
            answered += 1;
            reduced += u64::from(!want["categories"]["sampled"].is_null());
            for (way, got) in ways.enumerate() {
                if stopped(&got) {
                    continue;
                }
                if !close(&want, &got, size) {
                    let (want, got) = parted(&want, &got, size);
                    let cut = |v: &Value| v.to_string().chars().take(1_600).collect::<String>();
                    failures.push(format!(
                        "seed {seed} way {way}, roles {:?}, both {} many {:?}: {what}\n  want {}\n  got  {}",
                        secured.then_some(&d.roles),
                        d.both,
                        d.many,
                        cut(&want),
                        cut(&got)
                    ));
                    break;
                }
            }
        }
        if failures.len() >= 6 {
            break;
        }
    }
    println!("{answered} answered, {reduced} of points alone, refused {refused:#?}");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    assert!(reduced * 4 >= cases, "{reduced} of {cases} reduced, {refused:?}");
}

/// Whether a visual's data is what is left at the work an evaluation is allowed, which the ways reach at
/// different sizes: a refusal, never the visual without its filters (G1109). (Never at a time limit, which
/// depends on the machine: `without_time_budget` lifts it.)
fn stopped(d: &Value) -> bool {
    assert!(d["filters_ignored"].is_null(), "shown without its filters: {d}");
    d["reason"].as_str().is_some_and(|r| {
        r.contains("need more work than")
            || r.contains("combinations of grouping values to evaluate")
            // (a matrix's subtotals past the same limits)
            || r.contains("subtotals could not be evaluated")
    })
}

/// The parts of two answers that differ: each key of theirs that does, an array from where it
/// does.
fn parted(a: &Value, b: &Value, size: f64) -> (Value, Value) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let (mut p, mut q) = (serde_json::Map::new(), serde_json::Map::new());
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                let (v, w) = (&a[k.as_str()], &b[k.as_str()]);
                if !close(v, w, size) {
                    let (v, w) = parted(v, w, size);
                    p.insert(k.clone(), v);
                    q.insert(k.clone(), w);
                }
            }
            (p.into(), q.into())
        }
        (Value::Array(x), Value::Array(y)) => {
            let at = x.iter().zip(y).take_while(|(a, b)| close(a, b, size)).count();
            let from = |v: &[Value]| v.get(at..).unwrap_or_default().to_vec();
            match (x.get(at), y.get(at)) {
                (Some(v @ Value::Object(_)), Some(w @ Value::Object(_))) => {
                    // (which of them it is)
                    let (p, q) = parted(v, w, size);
                    let named = |p: Value| json!({"at": at, "name": v["name"], "parted": p});
                    (named(p), named(q))
                }
                _ => (
                    json!({"from": at, "is": from(x)}),
                    json!({"from": at, "is": from(y)}),
                ),
            }
        }
        _ => (a.clone(), b.clone()),
    }
}

// ---------------------------------------------------------------------------------------------
// user-defined aggregations
// ---------------------------------------------------------------------------------------------

/// The aggregation tables of `Sales` in [`with_aggregations`]: name, precedence, the columns of
/// `Sales` they group by, whether those are mapped as Group by columns, and whether the table is
/// related to `Cal` and `Prod` by its day and product.
const AGGREGATIONS: &[(&str, i64, &[&str], bool, bool)] = &[
    ("ByProd", 40, &["Prod"], false, true),
    ("ByTag", 30, &["Tag", "Paid"], true, false),
    ("ByDay", 20, &["Date", "Prod"], false, true),
    ("ByAll", 10, &["Date", "Prod", "Tag"], true, true),
];

/// Which of [`AGGREGATIONS`] a model has when it is not said: those three of the four that a first test had.
const MOST: &[&str] = &["ByTag", "ByDay", "ByAll"];

/// A summary of `Sales`: its column, the summarization, the detail column.
type Summary = (&'static str, &'static str, Option<&'static str>);

const SUMMARIES: &[Summary] = &[
    ("SumAmount", "sum", Some("Amount")),
    ("CountAmount", "count", Some("Amount")),
    ("SumQty", "sum", Some("Qty")),
    ("CountQty", "count", Some("Qty")),
    ("MinQty", "min", Some("Qty")),
    ("MaxQty", "max", Some("Qty")),
    ("SumWeight", "sum", Some("Weight")),
    ("FirstDate", "min", Some("Date")),
    ("LastDate", "max", Some("Date")),
    ("Rows", "countTableRows", None),
];

/// Measures of several aggregates whose own filters an aggregation table may not know.
const COMPOSED: &[(&str, &str)] = &[
    ("Few", "[Units] - CALCULATE([Amt], Sales[Qty] > 2)"),
    ("Tagged", "DIVIDE([Amt], CALCULATE([Lines], Sales[Tag] = \"x\"))"),
    ("Walked", "SUMX(Sales, Sales[Qty] * 2) + [Lines]"),
    ("Named", "[Mass] + SUMX(VALUES(Prod[Name]), [Units])"),
    (
        "Kept",
        "VAR n = [Units] RETURN n + CALCULATE([Units], KEEPFILTERS(Sales[Paid] = TRUE()))",
    ),
];

/// `Sales` of `d` summarized by `keys`; `None` when its numbers may add up past 64 bits (Currency's
/// limit too: an average made of a sum and a count is refused there, where `AVERAGE` is not).
fn summary(d: &Data, name: &'static str, keys: &[&str]) -> Option<Table> {
    let sales = d.tables.iter().find(|t| t.name == "Sales")?;
    let of = |n: &str| sales.columns.iter().find(|c| c.name == n);
    for c in ["Qty", "Amount"].into_iter().filter_map(of) {
        c.values.iter().try_fold(0i64, |sum, v| match v {
            CellValue::Int(n) | CellValue::Decimal(n) => {
                sum.checked_add(n.checked_abs()?).filter(|n| *n < i64::MAX / 2)
            }
            _ => Some(sum),
        })?;
    }
    let keys: Vec<&Column> = keys.iter().filter_map(|k| of(k)).collect();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut at = std::collections::HashMap::<String, usize>::new();
    for row in 0..sales.rows() {
        let key = format!("{:?}", keys.iter().map(|c| &c.values[row]).collect::<Vec<_>>());
        let g = *at.entry(key).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[g].push(row);
    }
    let mut columns: Vec<Column> = keys
        .iter()
        .map(|c| Column {
            name: c.name,
            ty: c.ty,
            values: groups.iter().map(|g| c.values[g[0]].clone()).collect(),
        })
        .collect();
    for (name, how, detail) in SUMMARIES {
        let from = detail.and_then(of);
        let mut values = Vec::new();
        for g in &groups {
            let held: Vec<&CellValue> = from
                .iter()
                .flat_map(|c| g.iter().map(|r| &c.values[*r]))
                .filter(|v| !matches!(v, CellValue::Null))
                .collect();
            let whole = |v: &&CellValue| match v {
                CellValue::Int(n) | CellValue::Decimal(n) => *n,
                _ => 0,
            };
            values.push(match (*how, held.first()) {
                ("countTableRows", _) => CellValue::Int(g.len() as i64),
                ("count", _) => CellValue::Int(held.len() as i64),
                (_, None) => CellValue::Null,
                ("min" | "max", Some(CellValue::DateTime(_))) => {
                    let days = held.iter().filter_map(|v| match v {
                        CellValue::DateTime(x) => Some(*x),
                        _ => None,
                    });
                    CellValue::DateTime(if *how == "min" {
                        days.fold(f64::INFINITY, f64::min)
                    } else {
                        days.fold(f64::NEG_INFINITY, f64::max)
                    })
                }
                ("min", _) => CellValue::Int(held.iter().map(whole).min()?),
                ("max", _) => CellValue::Int(held.iter().map(whole).max()?),
                (_, Some(CellValue::Real(_))) => CellValue::Real(
                    held.iter()
                        .map(|v| if let CellValue::Real(x) = v { *x } else { 0.0 })
                        .sum(),
                ),
                (_, Some(first)) => {
                    let n = held.iter().map(whole).try_fold(0i64, i64::checked_add)?;
                    match first {
                        CellValue::Decimal(_) => CellValue::Decimal(n),
                        _ => CellValue::Int(n),
                    }
                }
            });
        }
        columns.push(Column {
            name,
            ty: from.filter(|_| *how != "count").map_or("int64", |c| c.ty),
            values,
        });
    }
    Some(Table { name, columns })
}

/// `s`, the session of `d`, with [`AGGREGATIONS`] mapped to `Sales` (the mapping written in the
/// model: the command takes no Import detail table). Whether every sum could be made.
fn with_aggregations(s: &mut Session, d: &Data) -> bool {
    with_these_aggregations(s, d, MOST)
}

/// [`with_aggregations`] of the tables `these` alone.
fn with_these_aggregations(s: &mut Session, d: &Data, these: &[&str]) -> bool {
    let mut more = Data {
        tables: Vec::new(),
        ..d.clone()
    };
    let mine = || AGGREGATIONS.iter().filter(|(name, ..)| these.contains(name));
    for (name, _, keys, _, related) in mine() {
        let Some(t) = summary(d, name, keys) else {
            return false;
        };
        run(
            s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": "#table({}, {})"}}),
        );
        for c in &t.columns {
            run(
                s,
                "column.add",
                json!({"table": name, "name": c.name, "data_type": c.ty}),
            );
        }
        if *related {
            let ends = [("Date", "Cal[Date]"), ("Prod", "Prod[Id]")];
            for (c, to) in ends.into_iter().filter(|(c, _)| keys.contains(c)) {
                run(
                    s,
                    "relationship.add",
                    json!({"from": format!("{name}[{c}]"), "to": to}),
                );
            }
        }
        more.tables.push(t);
    }
    map_aggregations(s, these);
    inject(s, d);
    inject(s, &more);
    true
}

/// Writes in the model that the tables `these` of [`AGGREGATIONS`] summarize `Sales`.
fn map_aggregations(s: &mut Session, these: &[&str]) {
    let mine = AGGREGATIONS.iter().filter(|(name, ..)| these.contains(name));
    let model = s.model.as_mut().unwrap();
    for (name, precedence, keys, mapped, _) in mine {
        let t = model.tables.iter_mut().find(|t| t.name == *name).unwrap();
        t.extra
            .insert("alternateSourcePrecedence".into(), json!(precedence));
        for c in &mut t.columns {
            let how = match SUMMARIES.iter().find(|(n, _, _)| *n == c.name) {
                Some((_, "countTableRows", _)) => json!({"summarization": "count", "baseTable": "Sales"}),
                Some((_, how, detail)) => {
                    json!({"summarization": how, "baseColumn": {"table": "Sales", "column": detail}})
                }
                None if *mapped && keys.contains(&c.name.as_str()) => {
                    json!({"summarization": "groupBy", "baseColumn": {"table": "Sales", "column": c.name}})
                }
                None => continue,
            };
            c.extra.insert("alternateOf".into(), how);
        }
    }
    s.revision += 1;
}

/// A number aggregations may answer: aggregates of `Sales` under filters they may know.
fn covered(r: &mut Rng, depth: u32) -> Part {
    use Kind::Number as K;
    if depth == 0 || r.chance(25) {
        return Part::leaf(
            K,
            match r.below(9) {
                0..=4 => format!("[{}]", r.pick(MEASURES).0),
                5 => "COUNTROWS(Sales)".into(),
                6 => "DISTINCTCOUNT(Sales[Tag])".into(),
                7 => format!("COUNTROWS(VALUES({}))", r.pick(GROUPS)),
                _ => format!(
                    "{}({})",
                    r.pick(&["SUM", "MIN", "MAX", "COUNT", "AVERAGE"]),
                    r.pick(NUMBER_COLUMNS)
                ),
            },
        );
    }
    let d = depth - 1;
    let known = |r: &mut Rng| {
        let op = *r.pick(COMPARE);
        Part::leaf(
            Kind::Fixed,
            match r.below(8) {
                0 => format!("Sales[Tag] {op} {}", text_literal(r)),
                1 => format!(
                    "KEEPFILTERS(Sales[Tag] IN {{{}, {}}})",
                    text_literal(r),
                    text_literal(r)
                ),
                2 => format!("Prod[Name] {op} {}", text_literal(r)),
                3 => "ALL(Prod)".into(),
                4 => "ALL(Sales[Tag])".into(),
                5 => "DATEADD(Cal[Date], -1, MONTH)".into(),
                6 => format!("FILTER(ALL(Cal), Cal[Date] {op} MAX(Cal[Date]))"),
                _ => format!("Sales[Qty] {op} {}", literal(r)),
            },
        )
    };
    match r.below(8) {
        0 | 1 => Part::new(
            K,
            r.pick::<&str>(&["($ - $)", "($ + $)", "DIVIDE($, $)", "COALESCE($, $)"]),
            vec![covered(r, d), covered(r, d)],
        ),
        2 => Part::new(
            K,
            &format!("IF($ {} {}, $, $)", r.pick(COMPARE), literal(r)),
            vec![covered(r, d), covered(r, d), covered(r, 0)],
        ),
        3 => Part::new(
            K,
            "(VAR a = $ VAR b = $ RETURN IF(a > b, a, b - a))",
            vec![covered(r, d), covered(r, d)],
        ),
        4 | 5 => {
            let f = known(r);
            Part::new(K, "CALCULATE($, $)", vec![covered(r, d), f])
        }
        6 => Part::new(
            K,
            &format!(
                "{}(VALUES({}), $)",
                r.pick(&["SUMX", "MAXX", "AVERAGEX"]),
                r.pick(&["Prod[Name]", "Cat[Name]", "Cal[Month]", "Sales[Tag]"])
            ),
            vec![covered(r, d)],
        ),
        _ => Part::new(
            K,
            &format!("RANKX(ALL({}), $)", r.pick(&["Prod[Name]", "Sales[Tag]"])),
            vec![covered(r, d)],
        ),
    }
}

/// A query aggregations may answer.
fn covered_query(r: &mut Rng) -> Part {
    use Kind::Query as Q;
    let groups = &[
        "Cat[Name]",
        "Prod[Name]",
        "Cal[Year]",
        "Cal[Month]",
        "Sales[Tag]",
        "Sales[Paid]",
        "Prod[Id]",
        "Sales[Qty]",
    ];
    let (g, h) = (*r.pick(groups), *r.pick(groups));
    let two = if g == h {
        g.to_string()
    } else {
        format!("{g}, {h}")
    };
    let depth = r.below(3) as u32;
    match r.below(6) {
        0 => Part::new(Q, "EVALUATE ROW(\"v0\", $)", vec![covered(r, depth)]),
        1 => Part::new(
            Q,
            &format!("EVALUATE ADDCOLUMNS(VALUES({g}), \"v0\", $) ORDER BY {g}"),
            vec![covered(r, depth)],
        ),
        2 => Part::new(
            Q,
            &format!(
                "DEFINE MEASURE Sales[M] = $ VAR t = {} \
                 EVALUATE SUMMARIZECOLUMNS({two}, \"v0\", [M], \"v1\", [M] - t) ORDER BY {two}",
                r.pick(&["[Units]", "[Amt]", "3"])
            ),
            vec![covered(r, depth)],
        ),
        3 => Part::new(
            Q,
            &format!(
                "EVALUATE FILTER(SUMMARIZECOLUMNS({two}, TREATAS({{{}, {}}}, Prod[Name]), \"v0\", $), [v0] > 1) ORDER BY {two}",
                text_literal(r),
                text_literal(r)
            ),
            vec![covered(r, depth)],
        ),
        _ => Part::new(
            Q,
            &format!("EVALUATE SUMMARIZECOLUMNS({two}, \"v0\", $, \"v1\", $) ORDER BY {two}"),
            vec![covered(r, depth), covered(r, depth)],
        ),
    }
}

/// What dresses a visual whose values are `values`: conditional formats, error bars, a share of the total or a
/// calculation, which read values the visual may not show.
fn dress(r: &mut Draw, kind: &str, role: &str, values: &[String]) -> Option<(&'static str, Value)> {
    let ways = if r.calc { 1 } else { 3 };
    let read = |r: &mut Draw| match r.below(ways) {
        0 => format!("[{}]", r.pick(&["Units", "Lines", "Held", "Mean"])),
        1 => shown_value(r),
        _ => r
            .pick::<&str>(&["Sum(Sales[Amount])", "Max(Sales[Qty])", "Count(Sales[Tag])"])
            .to_string(),
    };
    let value = r.pick(values).clone();
    let by = read(r);
    let gradient = json!({"gradient": {"field": by, "min": "#FF0000", "max": "#00FF00"}});
    Some(match (kind, r.below(4)) {
        (_, 0) => (
            "visual.conditional",
            json!({"target": "title_color", "rule": gradient}),
        ),
        ("columnChart", 1) => (
            "visual.analytics",
            json!({"lines": [{"kind": "constant", "value_measure": r.pick(&["[Units]", "[Lines]"])}]}),
        ),
        ("columnChart", _) => (
            "visual.analytics",
            json!({"lines": [{"kind": "error_bars", "measure": value, "upper": by}]}),
        ),
        (_, 1) => (
            "visual.show_value_as",
            json!({"role": role, "field": value, "as": "percent_of_grand_total"}),
        ),
        _ => (
            "visual.conditional",
            json!({"target": "background", "series": value, "rule": gradient}),
        ),
    })
}

/// A visual whose groups, values and filters aggregation tables mostly know: tables, matrices with their
/// subtotals, charts, slicers and lists, under filters on columns (blank keys among their items), on values (some that a
/// blank passes) and a top N of any column, with the items that have no data.
fn summarized(r: &mut Draw) -> Shown {
    const KNOWN: &[&str] = &[
        "Cat[Key]",
        "Cat[Name]",
        "Cat[Rank]",
        "Prod[Id]",
        "Prod[Name]",
        "Prod[Cat]",
        "Info[Grade]",
        "Cal[Year]",
        "Cal[Month]",
        "Cal[Date]",
        "Sales[Tag]",
        "Sales[Paid]",
        "Sales[Prod]",
        "Sales[Date]",
    ];
    let group = |r: &mut Draw| match r.below(12) {
        0 => r.group(),
        _ => *r.pick(KNOWN),
    };
    let mut fields: Vec<(&str, String)> = Vec::new();
    let kind = match r.below(7) {
        6 => "columnChart",
        0 => *r.pick(&["listSlicer", "slicer"]),
        1 | 2 => "pivotTable",
        _ => "tableEx",
    };
    let (role, value_role, most) = match kind {
        "pivotTable" => ("Rows", "Values", 2),
        "columnChart" => ("Category", "Y", 1),
        _ => ("Values", "Values", 3),
    };
    for _ in 0..1 + r.below(most) {
        fields.push((role, group(r).to_string()));
    }
    if kind == "pivotTable" && r.chance(50) {
        fields.push(("Columns", group(r).to_string()));
    }
    if kind.ends_with("licer") {
        fields.truncate(1);
    }
    let at_least = u64::from(role != "Values");
    // (a model with calculation groups takes measures alone)
    let kinds = if r.calc { 2 } else { 4 };
    for _ in 0..if kind.ends_with("licer") {
        0
    } else {
        at_least + r.below(3)
    } {
        fields.push((
            value_role,
            match r.below(kinds) {
                0 => format!("[{}]", r.pick(&["Units", "Amt", "Lines", "Buyers", "Always"])),
                1 => format!("[{}]", r.measure()),
                2 => r
                    .pick::<&str>(&[
                        "Count(Sales[Tag])",
                        "Count(Sales[Prod])",
                        "Min(Sales[Date])",
                        "Max(Sales[Date])",
                    ])
                    .to_string(),
                _ => shown_value(r),
            },
        ));
    }
    let mut seen = Vec::new();
    fields.retain(|(_, f)| {
        !seen.contains(f) && {
            seen.push(f.clone());
            true
        }
    });
    let mut then = Vec::new();
    if r.chance(35) {
        let sorted: Vec<&String> = fields
            .iter()
            .filter(|(x, _)| *x != "Columns")
            .map(|(_, f)| f)
            .collect();
        let field = *r.pick(&sorted);
        then.push((
            "visual.set_sort",
            json!({"field": field, "direction": r.pick(&["asc", "desc"])}),
        ));
    }
    if r.chance(40) {
        then.push((
            "visual.filter",
            match r.below(6) {
                0 => json!({"field": "Sales[Tag]", "in": ["ab", "x", null]}),
                1 => json!({"field": "Prod[Name]", "in": ["AB", "é", "", null]}),
                2 => json!({"field": "Cat[Key]", "in": ["K0", null]}),
                3 => json!({"field": "Cal[Month]", "in": [1, 3, null]}),
                4 if r.calc => json!({"field": "Calc[Name]", "in": [r.pick(&["To date", "Part", "Twice"])]}),
                _ => json!({"field": "Cal[Year]", "op": "<=", "value": 2021}),
            },
        ));
    }
    if r.chance(45) {
        let op = *r.pick(&["<=", "<", ">", ">=", "=", "<>"]);
        let by = format!("[{}]", r.pick(&["Units", "Lines", "Held", "Always", "Buyers"]));
        then.push((
            "visual.filter",
            match r.below(2) {
                0 => json!({"field": by, "op": op, "value": r.below(9)}),
                _ => json!({"field": if r.chance(70) { fields[0].1.clone() } else { group(r).to_string() },
                            "top": 1 + r.below(4), "by": by, "direction": r.pick(&["top", "bottom"])}),
            },
        ));
    }
    if r.chance(20) && !kind.ends_with("licer") {
        then.push((
            "visual.show_items_no_data",
            json!({"role": fields[0].0, "show": true}),
        ));
    }
    if fields.iter().filter(|(f, _)| *f == "Rows").count() > 1 && r.chance(75) {
        then.push(("visual.expand", json!({"role": "Rows", "all": true})));
    }
    let valued = |f: &str| f.starts_with('[') || f.contains('(');
    let values: Vec<String> = fields
        .iter()
        .map(|(_, f)| f.clone())
        .filter(|f| valued(f))
        .collect();
    if !values.is_empty() && r.chance(40) {
        then.extend(dress(r, kind, value_role, &values));
    }
    let list: Vec<Value> = fields
        .iter()
        .map(|(role, field)| json!({"role": role, "field": field}))
        .collect();
    Shown {
        what: format!("{kind} {fields:?} then {then:?}"),
        add: json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": list}),
        then,
    }
}

/// What a calculation group applies while nothing is selected in it reads columns an aggregation
/// table does not have (`Sales[Tag]` here): the detail table answers.
#[test]
fn no_aggregation_table_answers_under_a_no_selection_expression() {
    let mut r = Rng(0x0592_0001);
    let mut d = data_of(&mut r, true, 201);
    d.calc = true;
    d.roles.clear();
    let mut all: Vec<Value> = Vec::new();
    for aggregated in [false, true] {
        let mut s = session(&d);
        assert!(!aggregated || with_aggregations(&mut s, &d));
        let q = "EVALUATE SUMMARIZECOLUMNS(Cal[Month], \"v\", [Lines]) ORDER BY Cal[Month]";
        let v = evaluate(&mut s, q, true).unwrap();
        assert!(!aggregated || v["aggregations"]["hit"] == false, "{v}");
        all.push(v["results"].clone());
    }
    assert_eq!(all.first(), all.last());
}

/// A list of the names and years sold, under a top 1 by a measure the aggregation tables answer, is still that
/// of the sales: without them it was that of the next table related to both, the stock.
#[test]
fn a_list_of_two_tables_under_an_aggregated_top_n_is_that_of_the_detail_table() {
    let d = direct_query::stocked();
    let mut s = session(&d.0);
    run(&mut s, "report.new", json!({}));
    let page = json!(s.report.as_ref().map(|r| r.pages[0].name.clone()));
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Values", "field": "Prod[Name]"}, {"role": "Values", "field": "Cal[Year]"}]}),
    )["visual"]
        .clone();
    let top = json!({"page": page, "visual": v, "field": "Prod[Name]", "top": 1, "by": "[Lines]"});
    run(&mut s, "visual.filter", top);
    inject(&s, &d.0);
    assert!(with_aggregations(&mut s, &d.0));
    let p = json!({"page": page, "visual": v, "offset": 0, "limit": 100});
    let got = run(&mut s, "visual.rows", p)["data"].clone();
    assert_eq!(got["rows"], json!([["b", 2022]]), "{got}");
    assert_eq!(got["aggregations"]["hit"], true, "{got}");
}

/// A condition on a value that is never blank over more combinations than are asked one by one: what is
/// refused over the aggregation tables is asked of the detail table, not shown without the condition.
#[test]
fn a_condition_the_aggregations_cannot_apply_is_applied_to_the_detail_table() {
    let mut d = Few::new();
    for k in 0..60 {
        d.row(
            "Prod",
            &[("Id", CellValue::Int(k)), ("Price", CellValue::Decimal(k))],
        );
        d.row("Cal", &[("Date", CellValue::DateTime(44_180.0 + k as f64))]);
        d.row(
            "Sales",
            &[
                ("Date", CellValue::DateTime(44_180.0 + k as f64)),
                ("Prod", CellValue::Int(k)),
                ("Tag", text(format!("t{}", k % 30))),
            ],
        );
    }
    let mut told = Vec::new();
    for aggregated in [false, true] {
        let mut s = session(&d.0);
        run(&mut s, "report.new", json!({}));
        let page = json!(s.report.as_ref().map(|r| r.pages[0].name.clone()));
        let fields =
            ["Prod[Price]", "Sales[Tag]", "Cal[Date]"].map(|f| json!({"role": "Values", "field": f}));
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
        )["visual"]
            .clone();
        let filter = json!({"page": page, "visual": v, "field": "[Always]", "op": "<>", "value": 3});
        run(&mut s, "visual.filter", filter);
        inject(&s, &d.0);
        assert!(!aggregated || with_aggregations(&mut s, &d.0));
        let p = json!({"page": page, "visual": v, "offset": 0, "limit": 5});
        let mut got = super::query::without_time_budget(|| run(&mut s, "visual.rows", p))["data"].clone();
        got.as_object_mut().unwrap().remove("aggregations");
        told.push(got);
    }
    // (every row passes: those the visual lists without the condition, not every combination of the columns' values)
    assert_eq!(told[0]["total_rows"], json!(60), "{}", told[0]);
    assert_eq!(told[0]["filters_applied"], json!(1), "{}", told[0]);
    assert_eq!(told[0]["filters_ignored"], Value::Null, "{}", told[0]);
    assert_eq!(told[0], told[1]);
}

/// The data of a visual of `fields` over `d`, dressed by `then`, from the detail table and from the aggregation
/// tables `these`, once `change` was made to the model; whether they answered.
fn both_answers(
    d: &Data,
    these: &[&str],
    (kind, fields): (&str, Value),
    then: Option<(&str, Value)>,
    change: &dyn Fn(&mut Session),
) -> (Value, Value, bool) {
    let mut told = Vec::new();
    for aggregated in [false, true] {
        let mut s = session(d);
        run(&mut s, "report.new", json!({}));
        let page = json!(s.report.as_ref().map(|r| r.pages[0].name.clone()));
        let add = json!({"page": page, "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields});
        let v = run(&mut s, "visual.add", add)["visual"].clone();
        if let Some((id, p)) = &then {
            let mut p = p.clone();
            p["page"] = page.clone();
            p["visual"] = v.clone();
            run(&mut s, id, p);
        }
        inject(&s, d);
        assert!(!aggregated || with_these_aggregations(&mut s, d, these));
        change(&mut s);
        inject(&s, d);
        let p = json!({"page": page, "visual": v, "offset": 0, "limit": 100});
        told.push(run(&mut s, "visual.rows", p)["data"].clone());
    }
    let mut got = told.pop().unwrap();
    let note = got.as_object_mut().and_then(|o| o.remove("aggregations"));
    let hit = note.is_some_and(|n| n["hit"] == true);
    (told.pop().unwrap(), got, hit)
}

/// Sales of two products on two days, shipped in other months than they are sold.
fn shipped() -> Few {
    let mut d = Few::new();
    for (id, name) in [(1, "a"), (2, "b")] {
        d.row("Prod", &[("Id", CellValue::Int(id)), ("Name", text(name))]);
    }
    for (day, month) in [(44_200.0, 1), (44_240.0, 2)] {
        d.row(
            "Cal",
            &[
                ("Date", CellValue::DateTime(day)),
                ("Month", CellValue::Int(month)),
            ],
        );
    }
    for (sold, ship, prod, qty, amount) in [
        (44_200.0, 44_240.0, 1, 5, 10_000),
        (44_200.0, 44_240.0, 2, 3, 90_000),
        (44_240.0, 44_200.0, 2, 1, 50_000),
    ] {
        d.row(
            "Sales",
            &[
                ("Date", CellValue::DateTime(sold)),
                ("Ship", CellValue::DateTime(ship)),
                ("Prod", CellValue::Int(prod)),
                ("Qty", CellValue::Int(qty)),
                ("Amount", CellValue::Decimal(amount)),
                ("Tag", text("x")),
            ],
        );
    }
    d
}

/// The colours, error bars and shares of a visual answered by aggregation tables are those of the detail table's
/// rows, those that read an aggregation the visual does not show or a value the tables give another name too; the
/// rows a collapsed matrix hides leave no colour behind.
#[test]
fn a_dressed_visual_reads_the_same_from_aggregation_tables() {
    let d = shipped();
    let table = |group: &str| {
        let fields = [group, "Sum(Sales[Qty])"].map(|f| json!({"role": "Values", "field": f}));
        ("tableEx", json!(fields))
    };
    let chart =
        json!([{"role": "Category", "field": "Prod[Name]"}, {"role": "Y", "field": "Sum(Sales[Qty])"}]);
    let matrix = json!([{"role": "Rows", "field": "Prod[Name]"}, {"role": "Rows", "field": "Cal[Month]"},
                        {"role": "Values", "field": "Sum(Sales[Qty])"}]);
    let by_amount = json!({"gradient": {"field": "Sum(Sales[Amount])", "min": "#FF0000", "max": "#00FF00"}});
    let colours = json!({"target": "background", "series": "Sum(Sales[Qty])", "rule": by_amount});
    let share = json!({"role": "Values", "field": "Sum(Sales[Qty])", "as": "percent_of_grand_total"});
    let bars = json!({"lines": [{"kind": "error_bars", "measure": "Sum(Sales[Qty])", "upper": "Sum(Sales[Amount])"}]});
    for (visual, then) in [
        (table("Prod[Name]"), ("visual.conditional", colours.clone())),
        (table("Sales[Tag]"), ("visual.conditional", colours.clone())),
        (("pivotTable", matrix), ("visual.conditional", colours)),
        (table("Prod[Name]"), ("visual.show_value_as", share)),
        (("columnChart", chart), ("visual.analytics", bars)),
    ] {
        let what = format!("{visual:?} {then:?}");
        let (want, got, hit) = both_answers(&d.0, MOST, visual, Some(then), &|_| {});
        assert_eq!(want["status"], "ok", "{what}: {want}");
        assert_eq!(got, want, "{what}");
        assert!(hit, "{what}");
    }
}

/// An aggregation table of order dates does not answer by month once the sales are related to the calendar by
/// their ship date.
#[test]
fn an_aggregation_table_related_by_another_date_does_not_answer() {
    let d = shipped();
    let fields = ["Cal[Month]", "[Units]"].map(|f| json!({"role": "Values", "field": f}));
    let by = |date: &'static str| {
        move |s: &mut Session| {
            for from in ["Sales[Date]", "Sales[Ship]"] {
                let p = json!({"from": from, "to": "Cal[Date]", "active": false});
                run(s, "relationship.set", p);
            }
            let p = json!({"from": date, "to": "Cal[Date]", "active": true});
            run(s, "relationship.set", p);
        }
    };
    for (date, answers) in [("Sales[Date]", true), ("Sales[Ship]", false)] {
        let visual = ("tableEx", json!(fields));
        let (want, got, hit) = both_answers(&d.0, &["ByAll"], visual, None, &by(date));
        assert_eq!(got, want, "{date}");
        assert_eq!(hit, answers, "{date}");
    }
}

/// Queries and visuals answered from user-defined aggregations have the detail table's values
/// (G190, G628): random models, aggregation tables built from their sales, and random questions,
/// most of a kind the aggregations may answer.
#[test]
fn user_defined_aggregations_answer_as_the_detail_table() {
    let cases = var("BICRAFT_FUZZ_CASES", 480);
    let start = var("BICRAFT_FUZZ_SEED", 0x5A3E_B001);
    let mut failures: Vec<String> = Vec::new();
    let (mut hits, mut answered, mut seen, mut partly) = (0u64, 0u64, 0u64, 0u64);
    for m in 0..cases.div_ceil(2 * PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = data(&mut r, true);
        let size = EXACT;
        let mut r = Draw::of(r, &d);
        let mut l = Draw::of(Rng(seed ^ LISTS), &d);
        let mut w = Draw::of(Rng(seed ^ SUMMARIZED), &d);
        // (the tables of half of the models are some of them)
        let some: Vec<&str> = AGGREGATIONS
            .iter()
            .map(|a| a.0)
            .filter(|_| w.chance(50))
            .collect();
        let these = if w.chance(50) || some.is_empty() {
            MOST
        } else {
            some.as_slice()
        };
        // (the visuals first: adding one drops what is held in memory)
        let visuals: Vec<Shown> = (0..PER_MODEL)
            .map(|_| {
                let mut v = visual(&mut r);
                let m = r.pick(COMPOSED).0;
                let role = match v.add["visual_type"].as_str() {
                    Some("listSlicer") => {
                        v.add["visual_type"] = json!("tableEx");
                        v.add["fields"][0]["role"] = json!("Values");
                        "Values"
                    }
                    Some("tableEx" | "pivotTable") => "Values",
                    _ => "Y",
                };
                let fields = v.add["fields"].as_array_mut().unwrap();
                // (a chart takes a legend or several values)
                if r.chance(60) && fields.iter().all(|f| f["role"] != "Series") {
                    fields.push(json!({"role": role, "field": format!("[{m}]")}));
                    let _ = write!(v.what, " and [{m}]");
                }
                v
            })
            .chain((0..PER_MODEL / 3).map(|_| list(&mut l)))
            .chain((0..PER_MODEL).map(|_| summarized(&mut w)))
            .collect();
        let mut all: Vec<(Session, Vec<Value>)> = Vec::new();
        for aggregated in [false, true] {
            let mut s = session(&d);
            for (name, dax) in COMPOSED {
                let p = json!({"table": "Sales", "name": name, "expression": dax});
                run(&mut s, "measure.add", p);
            }
            run(&mut s, "report.new", json!({}));
            let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
            run(
                &mut s,
                "page.rename",
                json!({"page": page, "display_name": "Main"}),
            );
            let mut names = Vec::new();
            for shown in &visuals {
                let v = run(&mut s, "visual.add", shown.add.clone())["visual"].clone();
                for (id, mut p) in shown.then.clone() {
                    p["page"] = json!("Main");
                    p["visual"] = v.clone();
                    run(&mut s, id, p);
                }
                names.push(v);
            }
            inject(&s, &d);
            if aggregated && !with_these_aggregations(&mut s, &d, these) {
                break;
            }
            all.push((s, names));
        }
        let [(plain, plain_names), (mapped, mapped_names)] = all.as_mut_slice() else {
            continue;
        };
        for k in 0..2 * PER_MODEL {
            let mut q = if k % 4 == 0 {
                query(&mut r)
            } else {
                covered_query(&mut r)
            };
            let mut differ = |q: &Part| {
                let q = q.text();
                let ordered = q.contains("ORDER BY") || q.contains("EVALUATE ROW");
                let want = evaluate(plain, &q, true);
                let got = evaluate(mapped, &q, true);
                let hit = got.as_ref().is_ok_and(|g| g["aggregations"]["hit"] == true);
                let same = agree(&want, &got, ordered, size) || gave_up(&want);
                (want.is_ok(), hit, (!same).then(|| apart(&want, &got, size)))
            };
            let (ok, hit, mut why) = differ(&q);
            answered += u64::from(ok);
            hits += u64::from(ok && hit);
            // its smallest variant that still differs
            let mut tries = 0;
            while why.is_some() && tries < 400 {
                let smaller = q.simpler().into_iter().find_map(|p| {
                    tries += 1;
                    let w = (p.text().len() < q.text().len())
                        .then(|| differ(&p).2)
                        .flatten()?;
                    Some((p, w))
                });
                match smaller {
                    Some((p, w)) => (q, why) = (p, Some(w)),
                    None => break,
                }
            }
            if let Some((want, got)) = why {
                failures.push(format!(
                    "seed {seed} query {k}: {}\n  detail {want}\n  aggregations {got}",
                    q.text()
                ));
                break;
            }
        }
        for (k, ((a, b), Shown { what, .. })) in plain_names
            .iter()
            .zip(mapped_names.iter())
            .zip(&visuals)
            .enumerate()
        {
            // (some under the roles of the model)
            for s in [&mut *plain, &mut *mapped] {
                view(s, &d, k % 5 == 4);
            }
            let rows = |s: &mut Session, v: &Value| {
                let p = json!({"page": "Main", "visual": v, "offset": 0, "limit": 1_000});
                super::query::without_time_budget(|| run(s, "visual.rows", p))["data"].clone()
            };
            let want = rows(plain, a);
            let mut got = rows(mapped, b);
            let note = got.as_object_mut().and_then(|o| o.remove("aggregations"));
            if let Some(n) = note.filter(|n| n["hit"] == true) {
                seen += 1;
                partly += u64::from(n["values"].to_string().contains("missed"));
            }
            // (totals refused on both sides: the detail's rows, kept apart for its windows, do not tell the values that add up to
            // one, where those of the aggregations do, `untotalled::mark`; the other way round is a fault)
            let mut want = want;
            if want["totals_reason"].is_string() && want["totals_reason"] == got["totals_reason"] {
                as_sure_of_totals(&mut want, &got);
            }
            if want["status"] == "ok" && !close(&want, &got, size) {
                let cut = |v: &Value| v.to_string().chars().take(1_200).collect::<String>();
                let (want, got) = parted(&want, &got, size);
                failures.push(format!(
                    "seed {seed}, {these:?}, visual {k}: {what}\n  detail {}\n  aggregations {}",
                    cut(&want),
                    cut(&got)
                ));
                break;
            }
        }
        if failures.len() >= 4 {
            break;
        }
    }
    println!("{answered} queries answered, {hits} from aggregations; {seen} visuals, {partly} in part");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    assert!(
        hits * 16 >= answered && seen > 0 && partly > 0,
        "{answered} queries, {hits} hits, {seen} visuals, {partly} in part"
    );
}

/// [`cell`] of any JSON.
fn close(a: &Value, b: &Value, size: f64) -> bool {
    match (a, b) {
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| close(a, b, size))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, a)| y.get(k).is_some_and(|b| close(a, b, size)))
        }
        _ => cell(a, b, size),
    }
}

/// Leaves out of `want`, the data of a visual, the words that a total is missing where `got` does not have them.
fn as_sure_of_totals(want: &mut Value, got: &Value) {
    let columns = got["columns"].as_array().into_iter().flatten();
    let sure: Vec<bool> = columns.map(|c| c["total_missing"].is_null()).collect();
    let of = want["columns"].as_array_mut().into_iter().flatten().zip(sure);
    for (c, _) in of.filter(|(_, sure)| *sure) {
        c.as_object_mut().map(|c| c.remove("total_missing"));
    }
    if got["cut_short"].is_null() {
        let cut = want.get_mut("cut_short").and_then(Value::as_array_mut);
        let cut = cut.is_some_and(|cut| {
            cut.retain(|c| c["what"] != "totals");
            cut.is_empty()
        });
        if cut {
            want.as_object_mut().map(|d| d.remove("cut_short"));
        }
    }
}

/// A model of no rows, to be given the few a test needs.
pub(super) struct Few(pub(super) Data);

impl Few {
    pub(super) fn new() -> Few {
        let mut d = data(&mut Rng(1), true);
        for c in d.tables.iter_mut().flat_map(|t| &mut t.columns) {
            c.values.clear();
        }
        d.seg = 0;
        d.both = false;
        d.many = None;
        d.calc = false;
        d.roles.clear();
        d.secured_both = false;
        Few(d)
    }

    /// Reads as several roles do, each a filter on the sales, whose filters go both ways to the products.
    pub(super) fn secure(&mut self, sales: &[&'static str]) {
        self.0.both = true;
        self.0.secured_both = true;
        self.0.roles = sales.iter().map(|dax| vec![("Sales", *dax)]).collect();
    }

    /// The values of `table[column]`, by row.
    pub(super) fn cells(&mut self, table: &str, column: &str) -> &mut [CellValue] {
        let t = self.0.tables.iter_mut().find(|t| t.name == table).unwrap();
        &mut t.columns.iter_mut().find(|c| c.name == column).unwrap().values
    }

    /// Adds a row to `table`: the columns named, the others blank.
    pub(super) fn row(&mut self, table: &str, cells: &[(&str, CellValue)]) {
        let t = self.0.tables.iter_mut().find(|t| t.name == table).unwrap();
        for c in &mut t.columns {
            let v = cells.iter().find(|(n, _)| *n == c.name);
            c.values.push(v.map_or(CellValue::Null, |(_, v)| v.clone()));
        }
    }
}

/// The answers of `q`, the reference first, with the way each is made.
pub(super) fn all_answers(s: &mut Session, q: &str) -> Vec<(String, Answer)> {
    let mut all = most_answers(s, q);
    all.push((format!("{:?}", Way::Fused), answer(s, q, Way::Fused)));
    all
}

/// The same without [`Way::Fused`]: under iterators in one another its few groups make a scan for each of tens
/// of thousands of contexts, a quarter of a minute for one query.
pub(super) fn most_answers(s: &mut Session, q: &str) -> Vec<(String, Answer)> {
    let mut all = vec![("reference".to_string(), evaluate(s, q, false))];
    if let Some(why) = super::batch::plan_differs(s, q, &all[0].1, 1.0) {
        panic!("{why}");
    }
    for way in [
        Way::Cold,
        Way::Warm,
        Way::NoFacts,
        Way::NoCells,
        Way::NoIterx,
        Way::Large,
    ] {
        all.push((format!("{way:?}"), answer(s, q, way)));
    }
    all
}

/// The rows of `q`, whichever way it is answered.
fn all_ways(s: &mut Session, q: &str) -> Vec<Value> {
    let want = evaluate(s, q, false).unwrap();
    for way in [
        Way::Cold,
        Way::Warm,
        Way::NoFacts,
        Way::NoCells,
        Way::NoIterx,
        Way::Fused,
        Way::Large,
    ] {
        let got = answer(s, q, way).unwrap();
        assert_eq!(rows_of(&got), rows_of(&want), "{way:?} {q}");
    }
    rows_of(&want).to_vec()
}

/// Identifiers of 19 digits next to one another have the same nearest double: they are still two
/// keys and two values, as Analysis Services holds a whole number in 64 bits.
#[test]
fn neighbouring_identifiers_past_2_53_are_two_keys() {
    let id = |k: i64| CellValue::Int(1_234_567_890_123_456_780 + k);
    let mut d = Few::new();
    for (k, name) in [(1, "one"), (2, "two")] {
        d.row("Prod", &[("Id", id(k)), ("Name", text(name))]);
    }
    for (k, n) in [(1, 10), (2, 200), (2, 3_000)] {
        d.row("Sales", &[("Prod", id(k)), ("Qty", CellValue::Int(n))]);
    }
    let q = "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"n\", [Units], \"d\", DISTINCTCOUNT(Sales[Prod])) ORDER BY Prod[Name]";
    assert_eq!(
        all_ways(&mut session(&d.0), q),
        [
            json!({"Prod[Name]": "one", "[n]": 10, "[d]": 1}),
            json!({"Prod[Name]": "two", "[n]": 3_200, "[d]": 1})
        ]
    );
}

/// The filter arguments of a ranked `CALCULATE` are evaluated in the context `RANKX` is in, before
/// the context transition (<https://learn.microsoft.com/dax/calculate-function-dax>): the rows of
/// `Sales` seen by a product of category K1 are kept for every product ranked, which gives them all
/// one value. The values ranked among were kept without the filter on the category.
#[test]
fn a_ranked_calculate_reads_the_outer_filters_in_its_filter_arguments() {
    let mut d = Few::new();
    for (k, cat) in [(1, "K0"), (2, "K1"), (3, "K1")] {
        d.row("Prod", &[("Id", CellValue::Int(k)), ("Cat", text(cat))]);
        d.row("Info", &[("Id", CellValue::Int(k))]);
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(k))],
        );
    }
    let q = "EVALUATE SUMMARIZECOLUMNS(Prod[Cat], \"r\", RANKX(ALL(Prod), CALCULATE([Units], FILTER(Sales, TRUE())), , ASC, DENSE)) \
             ORDER BY Prod[Cat]";
    assert_eq!(
        all_ways(&mut session(&d.0), q),
        [
            json!({"Prod[Cat]": "K0", "[r]": 1}),
            json!({"Prod[Cat]": "K1", "[r]": 1})
        ]
    );
}

/// The average of a decimal constant is the one of a column that holds it: the exact sum, rounded once, by the count (as Power
/// BI Desktop has it of a column, docs/formats/dax-functions.md, "Averages of decimal numbers"), in every cell and whichever way
/// it is made. Added up one by one, it was 0.09999999999999999 over ten rows.
#[test]
fn a_constants_average_is_its_sum_by_the_count() {
    let mut d = Few::new();
    for k in 1..=12i64 {
        let name = text(format!("P{k:02}"));
        d.row("Prod", &[("Id", CellValue::Int(k)), ("Name", name)]);
        for q in 0..k {
            let cells = [("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(1 + q % 2))];
            d.row("Sales", &cells);
        }
    }
    let mut s = session(&d.0);
    for (body, value) in [("0.1", 0.1), ("-(0.1)", -0.1), ("0.5 * 0.5 - 0.15", 0.1)] {
        for of in [
            format!("AVERAGEX(Sales, {body})"),
            format!("AVERAGEX(FILTER(Sales, Sales[Qty] >= 1), {body})"),
            format!("CALCULATE(AVERAGEX(Sales, {body}), Sales[Qty] < 3)"),
            format!("AVERAGEX(FILTER(Sales, Sales[Qty] * Sales[Prod] > 0), {body})"),
            format!("AVERAGEX(CROSSJOIN(VALUES(Sales[Qty]), ALL(Prod[Name])), {body})"),
            format!("MAXX(Sales, CALCULATE(AVERAGEX(Sales, {body}), ALLEXCEPT(Sales, Sales[Prod])))"),
        ] {
            let count = of.replace("AVERAGEX", "COUNTX");
            for q in [
                format!(
                    "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"a\", {of}, \"n\", {count}) ORDER BY Prod[Name]"
                ),
                format!(
                    "EVALUATE ADDCOLUMNS(DISTINCT(Prod[Name]), \"a\", CALCULATE({of}), \"n\", CALCULATE({count})) \
                     ORDER BY Prod[Name]"
                ),
            ] {
                let rows = all_ways(&mut s, &q);
                assert_eq!(rows.len(), 12, "{q}");
                // (one product is rounded once, as the exact sum is)
                let mean = |n: f64| value * n / n;
                for r in &rows {
                    let n = r["[n]"].as_f64().unwrap();
                    assert!(n > 0.0 && r["[a]"] == json!(mean(n)), "{q}: {r}");
                }
            }
        }
    }
    let q = "EVALUATE TOPN(3, SUMMARIZECOLUMNS(Prod[Name], \"a\", AVERAGEX(Sales, 0.1)), [a], DESC, Prod[Name], ASC) ORDER BY Prod[Name]";
    let names: Vec<Value> = all_ways(&mut s, q)
        .iter()
        .map(|r| r["Prod[Name]"].clone())
        .collect();
    // (the sums of 3, 6 and 12 of them are rounded up)
    assert_eq!(names, ["P03", "P06", "P12"]);
}

/// Where a grouping has far more cells than rows, each row holds the number of its cell. A total kept
/// for each date, then an aggregation of the report, took these numbers for the codes of the dates: the
/// sums of products of a cell were another cell's, or none.
#[test]
fn numbered_cells_are_no_codes_of_a_grouping_column() {
    let day = |k: i64| CellValue::DateTime(44_200.0 + k as f64);
    let mut d = Few::new();
    for k in 0..20 {
        d.row("Cal", &[("Date", day(k))]);
    }
    for k in 0..300 {
        d.row("Prod", &[("Id", CellValue::Int(k))]);
    }
    for i in 0..600 {
        let (prod, qty) = (CellValue::Int(i * 7 % 300), CellValue::Int(1 + i % 50));
        d.row("Sales", &[("Date", day(i % 20)), ("Prod", prod), ("Qty", qty)]);
    }
    let mut s = session(&d.0);
    let by_date = "EVALUATE SUMMARIZECOLUMNS(Cal[Date], \"u\", [Units])";
    let cells = "EVALUATE SUMMARIZECOLUMNS(Cal[Date], Prod[Id], \"u\", 2 * [Units], \"w\", SUMX(Sales, Sales[Qty] * 2)) \
                 ORDER BY Cal[Date], Prod[Id]";
    let same = |s: &mut Session, what: &str| {
        let got = evaluate(s, cells, true).unwrap();
        let rows = rows_of(&got);
        assert!(rows.len() > 250, "{what}: {} rows", rows.len());
        let wrong = rows.iter().find(|r| r["[u]"] != r["[w]"]);
        assert!(wrong.is_none(), "{what}: {wrong:?}");
    };
    set_test_aggregations(Some(false), None, false);
    fresh(&mut s);
    evaluate(&mut s, by_date, true).unwrap();
    same(&mut s, "after the totals by date");
    // the aggregation the report's table asks for
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let fields = ["Cal[Date]", "Prod[Id]", "[Units]"].map(|f| json!({"role": "Values", "field": f}));
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
    );
    inject(&s, &d.0);
    set_test_aggregations(Some(true), Some(1), true);
    fresh(&mut s);
    run(&mut s, "dax.aggregations", json!({"build": true}));
    same(&mut s, "beside an aggregation");
    let hits = run(&mut s, "dax.aggregations", json!({}))["hits"].clone();
    set_test_aggregations(None, None, false);
    assert!(hits.as_u64() > Some(0), "no aggregation was read");
}

/// A sum past the largest double is infinite, as adding the values gives: the correction of its
/// rounding, infinity minus itself, made it NaN.
#[test]
fn a_sum_past_the_largest_double_is_infinite() {
    let mut d = Few::new();
    for _ in 0..3 {
        d.row(
            "Sales",
            &[("Qty", CellValue::Int(1)), ("Weight", CellValue::Real(1.5e308))],
        );
    }
    let q = "EVALUATE ROW(\"s\", [Mass], \"x\", SUMX(Sales, Sales[Qty] * Sales[Weight]), \"a\", AVERAGEX(Sales, Sales[Weight] / Sales[Qty]))";
    let rows = all_ways(&mut session(&d.0), q);
    assert_eq!(
        rows,
        [json!({"[s]": "Infinity", "[x]": "Infinity", "[a]": "Infinity"})]
    );
}

/// The whole numbers of a query's own table add up exactly past what a double holds, as the model's do:
/// a column of small ones was held as decimal numbers, and lost the last digit of its sum.
#[test]
fn the_whole_numbers_of_a_querys_table_add_up_exactly() {
    let mut d = Few::new();
    for n in [8_999_999_999_999_999, 8_999_999_999_999_998] {
        d.row("Sales", &[("Tag", text("x")), ("Qty", CellValue::Int(n))]);
    }
    let mut s = session(&d.0);
    for table in [
        "Sales",
        "SELECTCOLUMNS(Sales, \"Tag\", Sales[Tag], \"Qty\", Sales[Qty])",
    ] {
        let q = format!(
            "DEFINE TABLE T = {table} COLUMN T[Same] = T[Qty] \
             EVALUATE SUMMARIZECOLUMNS(T[Tag], \"q\", SUM(T[Qty]), \"s\", SUM(T[Same]))"
        );
        let sum = 17_999_999_999_999_997_i64;
        assert_eq!(
            all_ways(&mut s, &q),
            [json!({"T[Tag]": "x", "[q]": sum, "[s]": sum})],
            "{table}"
        );
    }
}

/// The average of equal values is their exact sum by their count on every path, a last bit aside for some counts as Power BI
/// Desktop's is (G560): products are then ranked apart, but alike by the storage engine and the reference (G319).
#[test]
fn the_average_of_equal_values_is_their_sum_by_their_count() {
    let mut d = Few::new();
    for id in 1..=30 {
        d.row("Prod", &[("Id", CellValue::Int(id))]);
        for k in 0..id {
            d.row(
                "Sales",
                &[
                    ("Prod", CellValue::Int(id)),
                    ("Qty", CellValue::Int(k % 7)),
                    ("Weight", CellValue::Real(0.1)),
                ],
            );
        }
    }
    let mut s = session(&d.0);
    // (the rows averaged of the product `id`)
    let every = |id: i64| id;
    for (average, value, rows) in [
        (
            "AVERAGEX(FILTER(Sales, Sales[Qty] >= 0), -(0.1))",
            -0.1,
            every as fn(i64) -> i64,
        ),
        ("AVERAGEX(Sales, -Sales[Weight])", -0.1, every),
        ("AVERAGEX(Sales, IF(Sales[Qty] > 2, 0.7, 0.7))", 0.7, every),
        (
            "AVERAGEX(VALUES(Sales[Qty]), CALCULATE(MAX(Sales[Weight])))",
            0.1,
            |id| id.min(7),
        ),
    ] {
        let means: Vec<f64> = (1..=30)
            .map(|id| {
                let n = rows(id) as f64;
                value * n / n
            })
            .collect();
        let most = means.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let least = means.iter().copied().fold(f64::INFINITY, f64::min);
        assert!(least < most, "{average}");
        let first = means.iter().filter(|x| **x == most).count();
        // the last rank: those that are above the least
        let last = 1 + means.iter().filter(|x| **x > least).count();
        let q = format!(
            "EVALUATE ROW(\"n\", COUNTROWS(TOPN(1, ADDCOLUMNS(VALUES(Prod[Id]), \"a\", CALCULATE({average})), [a])), \
             \"r\", MAXX(Prod, RANKX(ALLNOBLANKROW(Prod[Id]), CALCULATE({average}))))"
        );
        let rows = all_ways(&mut s, &q);
        assert_eq!(rows, [json!({"[n]": first, "[r]": last})], "{average}");
        // and in a grouping, computed for all the products at once
        let q = format!(
            "EVALUATE ROW(\"n\", COUNTROWS(TOPN(1, SUMMARIZECOLUMNS(Prod[Id], \"a\", {average}), [a])))"
        );
        assert_eq!(
            all_ways(&mut s, &q),
            [json!({"[n]": first})],
            "{average} by product"
        );
    }
}

/// A product without its one-to-one partner shows its sales on the partner's blank row, under a
/// filter on the products too: a visual's combinations were narrowed by that filter, which leaves
/// the partner no blank row, and the sales were in the total alone.
#[test]
fn a_visual_keeps_the_blank_row_of_a_one_to_one_partner_under_a_filter() {
    let mut d = Few::new();
    for (k, name) in [(1, "x"), (2, "y"), (3, "z")] {
        d.row("Prod", &[("Id", CellValue::Int(k)), ("Name", text(name))]);
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(10 * k))],
        );
    }
    d.row("Info", &[("Id", CellValue::Int(1)), ("Grade", CellValue::Int(7))]);
    let mut s = Session::new();
    for (id, p) in steps(&d.0, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let fields = json!([{"role": "Values", "field": "Info[Grade]"}, {"role": "Values", "field": "[Units]"}]);
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
    )["visual"]
        .clone();
    run(
        &mut s,
        "visual.filter",
        json!({"page": page, "visual": v, "field": "Prod[Name]", "in": ["x", "y"]}),
    );
    inject(&s, &d.0);
    let shown = run(&mut s, "visual.rows", json!({"page": page, "visual": v}))["data"].clone();
    assert_eq!(shown["rows"], json!([[null, 20], [7, 10]]), "{shown}");
    let q = "EVALUATE SUMMARIZECOLUMNS(Info[Grade], TREATAS({\"x\", \"y\"}, Prod[Name]), \"n\", [Units]) ORDER BY Info[Grade]";
    assert_eq!(
        all_ways(&mut s, q),
        [
            json!({"Info[Grade]": null, "[n]": 20}),
            json!({"Info[Grade]": 7, "[n]": 10})
        ]
    );
}

/// A role's filter that leaves a dimension without its blank row leaves the facts under it out of the
/// visuals grouped by the dimension. A continuous axis' points read from the codes, and the
/// row-by-row evaluator, drew them under a blank legend.
#[test]
fn a_blank_row_the_roles_hide_groups_nothing_on_any_path() {
    let mut d = Few::new();
    // (sales of no product, over a category the role leaves out)
    d.row("Cat", &[("Key", text("K0")), ("Name", text("y"))]);
    for k in 0..4_000 {
        d.row(
            "Sales",
            &[
                ("Weight", CellValue::Real(f64::from(k))),
                ("Qty", CellValue::Int(1)),
            ],
        );
    }
    d.0.roles = vec![vec![("Cat", "Cat[Name] = \"x\"")]];
    let mut s = Session::new();
    for (id, p) in steps(&d.0, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let fields = json!([{"role": "Category", "field": "Sales[Weight]"}, {"role": "Series", "field": "Cat[Name]"},
                        {"role": "Y", "field": "Sum(Sales[Qty])"}]);
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "lineChart", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
    )["visual"]
        .clone();
    inject(&s, &d.0);
    view(&mut s, &d.0, true);
    for (codes, by_row) in [(false, false), (true, false), (false, true)] {
        fresh(&mut s);
        super::super::set_reduce_by_codes(codes);
        super::super::set_row_by_row_first(by_row);
        let shown = run(&mut s, "visual.rows", json!({"page": page, "visual": v}))["data"].clone();
        super::super::set_reduce_by_codes(true);
        super::super::set_row_by_row_first(false);
        assert_eq!(
            shown["total_rows"], 0,
            "codes {codes} by row {by_row}: {}",
            shown["status"]
        );
    }
}

/// "Show items with no data" lists an identifier of 19 digits once, beside short ones too: with a value
/// and as the double the evaluation gave (G286), it was listed again, blank, as the whole number it is;
/// then, once the evaluation gave it whole, as a double beside a short one.
#[test]
fn an_item_of_19_digits_with_a_value_has_no_second_row_without_data() {
    let long = |k: i64| 1_234_567_890_123_456_781 + 1_024 * k;
    for first in [long(0), 5] {
        let mut d = Few::new();
        for id in [first, long(1), long(2)] {
            d.row("Prod", &[("Id", CellValue::Int(id))]);
        }
        for id in [first, long(1)] {
            d.row(
                "Sales",
                &[("Prod", CellValue::Int(id)), ("Qty", CellValue::Int(5))],
            );
        }
        let mut s = Session::new();
        for (step, p) in steps(&d.0, false) {
            run(&mut s, step, p);
        }
        run(&mut s, "report.new", json!({}));
        let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
        let fields = json!([{"role": "Category", "field": "Prod[Id]"}, {"role": "Y", "field": "[Units]"}]);
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "columnChart", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
        )["visual"]
            .clone();
        run(
            &mut s,
            "visual.show_items_no_data",
            json!({"page": page, "visual": v, "role": "Category", "show": true}),
        );
        inject(&s, &d.0);
        let shown = run(&mut s, "visual.rows", json!({"page": page, "visual": v}))["data"].clone();
        assert_eq!(
            shown["rows"],
            json!([[first, 5], [long(1), 5], [long(2), null]]),
            "{shown}"
        );
    }
}

/// The same beside small numbers, which every way holds as doubles: the long ones keep their digits.
#[test]
fn long_and_small_items_have_no_second_row_without_data() {
    let long = 1_234_567_890_123_456_781;
    let mut d = Few::new();
    for (qty, mass) in [(4, 1), (long, 9), (-long, 3)] {
        d.row(
            "Sales",
            &[
                ("Qty", CellValue::Int(qty)),
                ("Paid", CellValue::Bool(true)),
                ("Weight", CellValue::Int(mass)),
            ],
        );
    }
    let mut s = Session::new();
    for (step, p) in steps(&d.0, false) {
        run(&mut s, step, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let fields = json!([{"role": "Values", "field": "Sales[Qty]"}, {"role": "Values", "field": "[Mass]"}]);
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
    )["visual"]
        .clone();
    run(
        &mut s,
        "visual.show_items_no_data",
        json!({"page": page, "visual": v, "role": "Values", "show": true}),
    );
    inject(&s, &d.0);
    let shown = run(&mut s, "visual.rows", json!({"page": page, "visual": v}))["data"].clone();
    let mut ids: Vec<&Value> = shown["rows"].as_array().unwrap().iter().map(|r| &r[0]).collect();
    ids.sort_by_key(|x| x.as_i64());
    assert_eq!(ids, [&json!(-long), &json!(4), &json!(long)], "{shown}");
}

/// With several roles, sales whose key matches no product group under blank for a value, though the
/// products list no blank row (Desktop 2.160, `tests/dax_rls`): `SUMMARIZECOLUMNS` had that group, a
/// visual, the first rows of a table and `TOPN` over the same grouping left it out of their total.
#[test]
fn a_blank_group_several_roles_hide_is_in_every_grouping_of_a_value() {
    let mut d = Few::new();
    // (a product without its one-to-one partner goes with the hidden blank row)
    for (k, name) in [(1, "x"), (2, "y")] {
        d.row("Prod", &[("Id", CellValue::Int(k)), ("Name", text(name))]);
        d.row("Info", &[("Id", CellValue::Int(k))]);
    }
    for (k, n) in [(1, 10), (2, 200), (9, 3_000)] {
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(n))],
        );
    }
    d.0.both = true;
    d.0.secured_both = true;
    d.0.roles = vec![
        vec![("Sales", "Sales[Qty] > 100")],
        vec![("Sales", "Sales[Qty] > 1000")],
    ];
    let mut s = Session::new();
    for (id, p) in steps(&d.0, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let fields = json!([{"role": "Values", "field": "Prod[Name]"}, {"role": "Values", "field": "[Units]"}]);
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
    )["visual"]
        .clone();
    inject(&s, &d.0);
    view(&mut s, &d.0, true);
    let grouping = "SUMMARIZECOLUMNS(Prod[Name], \"n\", [Units])";
    let want = [
        json!({"Prod[Name]": null, "[n]": 3_000}),
        json!({"Prod[Name]": "y", "[n]": 200}),
    ];
    assert_eq!(
        all_ways(&mut s, &format!("EVALUATE {grouping} ORDER BY Prod[Name]")),
        want
    );
    let top = format!("EVALUATE TOPN(5, {grouping}, [n], DESC) ORDER BY Prod[Name]");
    assert_eq!(all_ways(&mut s, &top), want);
    for first in [None, Some(true)] {
        fresh(&mut s);
        super::super::set_first_rows(first);
        let shown = run(&mut s, "visual.rows", json!({"page": page, "visual": v}))["data"].clone();
        super::super::set_first_rows(None);
        assert_eq!(
            shown["rows"],
            json!([[null, 3_000], ["y", 200]]),
            "{first:?} {shown}"
        );
    }
}

/// More items with no data than are listed leave the visual as it is, not with the first ones added.
#[test]
fn too_many_items_with_no_data_add_none() {
    let day = |k: i64| CellValue::DateTime(44_180.0 + k as f64);
    let mut d = Few::new();
    for k in 0..300 {
        d.row("Prod", &[("Id", CellValue::Int(k))]);
        d.row("Cal", &[("Date", day(k))]);
    }
    for (k, tag) in [(1, "a"), (2, "b")] {
        d.row(
            "Sales",
            &[
                ("Prod", CellValue::Int(k)),
                ("Date", day(k)),
                ("Tag", text(tag)),
                ("Qty", CellValue::Int(k)),
            ],
        );
    }
    let mut s = Session::new();
    for (id, p) in steps(&d.0, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().map(|r| r.pages[0].name.clone());
    let fields = json!([{"role": "Rows", "field": "Prod[Id]"}, {"role": "Rows", "field": "Cal[Date]"},
                        {"role": "Columns", "field": "Sales[Tag]"}, {"role": "Values", "field": "[Units]"}]);
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "pivotTable", "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
    )["visual"]
        .clone();
    run(
        &mut s,
        "visual.show_items_no_data",
        json!({"page": page, "visual": v, "role": "Rows", "show": true}),
    );
    run(
        &mut s,
        "visual.expand",
        json!({"page": page, "visual": v, "all": true}),
    );
    inject(&s, &d.0);
    // 90,000 pairs of a product and a day, for each of the two tags
    let shown = run(&mut s, "visual.rows", json!({"page": page, "visual": v}))["data"].clone();
    let rows = shown["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{:?}", rows.first());
}

/// Tables iterated in the cells of a grouping, where a row's context is not the cell's: the rows
/// `ALLSELECTED` restores are those iterated in the cell, a row of a small table filters its every
/// column, and the blank row unmatched sales have is one of a blank name's products.
#[test]
fn the_rows_iterated_in_a_cell_keep_their_own_context() {
    let mut d = Few::new();
    for (k, name, rank) in [("K0", "x", 1), ("K1", "y", 1), ("K2", "y", 2)] {
        d.row(
            "Cat",
            &[
                ("Key", text(k)),
                ("Name", text(name)),
                ("Rank", CellValue::Int(rank)),
            ],
        );
    }
    for (k, name, cat) in [
        (1, Some("a"), "K0"),
        (2, Some("b"), "K1"),
        (3, Some("c"), "K1"),
        (4, None, "K2"),
    ] {
        let name = name.map_or(CellValue::Null, text);
        d.row(
            "Prod",
            &[("Id", CellValue::Int(k)), ("Name", name), ("Cat", text(cat))],
        );
    }
    // (product 9 is unknown)
    for (k, n) in [(1, 10), (2, 200), (3, 3_000), (4, 40_000), (9, 500_000)] {
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(n))],
        );
    }
    let mut s = session(&d.0);
    let column = |s: &mut Session, q: &str| -> Vec<Value> {
        let rows = all_ways(s, q);
        rows.iter().map(|r| r["[v]"].clone()).collect()
    };
    // two products of K1, each seeing both: twice 3,200
    let q = "DEFINE MEASURE Sales[Seen] = CALCULATE([Units], ALLSELECTED(Prod)) \
             EVALUATE SUMMARIZECOLUMNS(Prod[Cat], TREATAS({\"K0\", \"K1\"}, Prod[Cat]), \
             \"v\", SUMX(VALUES(Prod[Id]), [Seen])) ORDER BY Prod[Cat]";
    assert_eq!(column(&mut s, q), [json!(10), json!(6_400)]);
    // without the filter on its key, a category is still one of its name and rank
    let q = "DEFINE MEASURE Sales[Alike] = CALCULATE([Units], ALL(Cat[Key])) \
             EVALUATE SUMMARIZECOLUMNS(Cat[Name], TREATAS({\"x\", \"y\"}, Cat[Name]), \
             \"v\", SUMX(Cat, [Alike])) ORDER BY Cat[Name]";
    assert_eq!(column(&mut s, q), [json!(10), json!(43_200)]);
    let q = "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"v\", IF(HASONEVALUE(Prod[Id]), 0, [Units])) ORDER BY Prod[Name]";
    assert_eq!(column(&mut s, q), [json!(540_000), json!(0), json!(0), json!(0)]);
}

/// A sum of more operands than a tree has levels is one flat node, whose operands count as those of
/// a short one: a row's variable in it was not found, and the filters it removes, or restores with
/// `ALLSELECTED`, were not seen.
#[test]
fn a_long_sum_reads_what_a_short_one_does() {
    let mut d = Few::new();
    for (k, name) in [("K0", "x"), ("K1", "y"), ("K2", "y")] {
        d.row("Cat", &[("Key", text(k)), ("Name", text(name))]);
    }
    for (k, cat) in [(1, "K0"), (2, "K1"), (3, "K2")] {
        d.row("Prod", &[("Id", CellValue::Int(k)), ("Cat", text(cat))]);
    }
    for (k, n) in [(1, 10), (2, 200), (3, 3_000)] {
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(n))],
        );
    }
    let mut s = session(&d.0);
    let long = " + 0".repeat(200);
    for (q, want) in [
        (
            "EVALUATE ROW(\"v\", COUNTROWS(FILTER(Sales, VAR q = Sales[Qty] RETURN q# > 100)))",
            json!([{"[v]": 2}]),
        ),
        // (a category without the filter on its key is still one of its name)
        (
            "DEFINE MEASURE Sales[Alike] = CALCULATE([Units], ALL(Cat[Key]))# \
             EVALUATE SUMMARIZECOLUMNS(Cat[Name], TREATAS({\"x\", \"y\"}, Cat[Name]), \"v\", SUMX(Cat, [Alike])) \
             ORDER BY Cat[Name]",
            json!([{"Cat[Name]": "x", "[v]": 10}, {"Cat[Name]": "y", "[v]": 6_400}]),
        ),
    ] {
        for sum in ["", long.as_str()] {
            assert_eq!(json!(all_ways(&mut s, &q.replace('#', sum))), want, "{q}");
        }
    }
}

/// Three months, one of them in two years, whose sales are of the first two and of no date.
fn months() -> Few {
    let mut d = Few::new();
    let days = [(1, 2020, 1), (40, 2020, 2), (400, 2021, 2), (70, 2020, 3)];
    for (day, year, month) in days {
        d.row(
            "Cal",
            &[
                ("Date", CellValue::DateTime(43_830.0 + f64::from(day))),
                ("Year", CellValue::Int(year)),
                ("Month", CellValue::Int(month)),
            ],
        );
    }
    for (day, n) in [(1, 10), (40, 200), (400, 3_000), (70, 40_000), (9_000, 500_000)] {
        d.row(
            "Sales",
            &[
                ("Date", CellValue::DateTime(43_830.0 + f64::from(day))),
                ("Qty", CellValue::Int(n)),
            ],
        );
    }
    d
}

/// `ALLSELECTED` of several columns as a table is their combinations the visual's filters leave, as of one
/// column and of the table, beside `ALL`, which reads no filter (G458).
#[test]
fn allselected_of_several_columns_is_what_the_filters_leave() {
    let d = months();
    // (Month <= 2, a blank among them: three rows of dates and the unmatched one)
    let measures = [
        ("one", "COUNTROWS(ALLSELECTED(Cal[Month]))", json!(3)),
        ("table", "COUNTROWS(ALLSELECTED(Cal))", json!(4)),
        ("two", "COUNTROWS(ALLSELECTED(Cal[Month], Cal[Year]))", json!(4)),
        (
            "turned",
            "COUNTROWS(ALLSELECTED(Cal[Year], Cal[Month]))",
            json!(4),
        ),
        (
            "every",
            "COUNTROWS(ALLSELECTED(Cal[Date], Cal[Year], Cal[Month]))",
            json!(4),
        ),
        (
            "sum",
            "SUMX(ALLSELECTED(Cal[Month], Cal[Year]), [Units])",
            json!(503_210),
        ),
        (
            "restored",
            "CALCULATE([Units], ALLSELECTED(Cal[Month], Cal[Year]))",
            json!(503_210),
        ),
        ("all one", "COUNTROWS(ALL(Cal[Month]))", json!(4)),
        ("all two", "COUNTROWS(ALL(Cal[Month], Cal[Year]))", json!(5)),
        ("all table", "COUNTROWS(ALL(Cal))", json!(5)),
        (
            "matched",
            "COUNTROWS(ALLNOBLANKROW(Cal[Month], Cal[Year]))",
            json!(4),
        ),
        (
            "removed",
            "CALCULATE([Units], REMOVEFILTERS(Cal[Month], Cal[Year]))",
            json!(543_210),
        ),
        (
            "kept",
            "CALCULATE([Units], ALLEXCEPT(Cal, Cal[Month]))",
            Value::Null,
        ),
        (
            "ranked",
            "RANKX(ALLSELECTED(Cal[Month], Cal[Year]), [Units], , ASC)",
            Value::Null,
        ),
    ];
    let mut s = Session::new();
    for (id, p) in steps(&d.0, false) {
        run(&mut s, id, p);
    }
    for (name, dax, _) in &measures {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": dax}),
        );
    }
    run(&mut s, "report.new", json!({}));
    let page = json!(s.report.as_ref().map(|r| r.pages[0].name.clone()));
    let fields: Vec<Value> = ["Cal[Year]".to_string(), "Cal[Month]".into()]
        .into_iter()
        .chain(measures.iter().map(|m| format!("[{}]", m.0)))
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
               "fields": fields}),
    )["visual"]
        .clone();
    run(
        &mut s,
        "visual.filter",
        json!({"page": page, "visual": v, "field": "Cal[Month]", "op": "<=", "value": 2}),
    );
    inject(&s, &d.0);
    for storage in [true, false] {
        fresh(&mut s);
        super::set_storage_engine(storage);
        let got = run(
            &mut s,
            "visual.rows",
            json!({"page": page, "visual": v, "offset": 0, "limit": 100}),
        );
        super::set_storage_engine(true);
        let rows = got["data"]["rows"].as_array().unwrap().clone();
        assert_eq!(rows.len(), 4, "{rows:?}");
        for row in &rows {
            for (k, (name, _, want)) in measures.iter().enumerate() {
                if !want.is_null() {
                    assert_eq!(row[k + 2], *want, "{name}, storage {storage}: {row}");
                }
            }
        }
        // the months without the year they are in, and ranks among the months shown
        let of = |name: &str| {
            let k = measures.iter().position(|m| m.0 == name).unwrap() + 2;
            rows.iter()
                .map(|r| (r[0].clone(), r[1].clone(), r[k].clone()))
                .collect::<Vec<_>>()
        };
        for (year, month, kept) in of("kept") {
            let want = match month.as_i64() {
                Some(1) => 10,
                Some(2) => 3_200,
                _ => 500_000,
            };
            assert_eq!(kept, want, "{year} {month}, storage {storage}");
        }
        let mut ranks: Vec<i64> = of("ranked").iter().map(|r| r.2.as_i64().unwrap()).collect();
        ranks.sort_unstable();
        assert_eq!(ranks, [1, 2, 3, 4], "storage {storage}");
    }
}

/// `ALLNOBLANKROW` leaves out the blank row of unmatched rows, not a blank its table holds
/// (<https://learn.microsoft.com/dax/allnoblankrow-function-dax>), of one column, of several and of
/// the table; `REMOVEFILTERS` is no table.
#[test]
fn allnoblankrow_keeps_the_blanks_of_its_own_table() {
    let mut d = months();
    let q = |t: &str| format!("EVALUATE ROW(\"n\", COUNTROWS({t}))");
    let counts = |d: &Few, of: &[(&str, i64)]| {
        let mut s = session(&d.0);
        for (t, want) in of {
            assert_eq!(all_ways(&mut s, &q(t)), [json!({"[n]": want})], "{t}");
        }
    };
    counts(
        &d,
        &[
            ("ALL(Cal[Month])", 4),
            ("ALLNOBLANKROW(Cal[Month])", 3),
            ("ALLNOBLANKROW(Cal[Month], Cal[Year])", 4),
            ("ALLNOBLANKROW(Cal)", 4),
        ],
    );
    // a date of no month and no year
    d.row("Cal", &[("Date", CellValue::DateTime(50_000.0))]);
    counts(
        &d,
        &[
            ("ALL(Cal[Month])", 4),
            ("ALLNOBLANKROW(Cal[Month])", 4),
            ("ALLNOBLANKROW(Cal[Month], Cal[Year])", 5),
            ("ALLNOBLANKROW(Cal)", 5),
        ],
    );
    let mut s = session(&d.0);
    for (_, got) in all_answers(&mut s, &q("REMOVEFILTERS(Cal)")) {
        assert!(got.is_err());
    }
}

/// A table of columns alone under a filter on a measure that a blank passes shows the rows without a value, whichever
/// evaluator answers, as Power BI Desktop 2.161.851.0 does (G355).
#[test]
fn a_measure_filter_alone_that_a_blank_passes_keeps_rows_without_a_value() {
    let mut d = Few::new();
    for (k, n) in [(1, Some(3)), (2, Some(9)), (3, None), (4, None)] {
        let name = format!("p{k}");
        d.row("Prod", &[("Id", CellValue::Int(k)), ("Name", text(&name))]);
        d.row("Info", &[("Id", CellValue::Int(k))]);
        if let Some(n) = n {
            d.row(
                "Sales",
                &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(n))],
            );
        }
    }
    let mut s = Session::new();
    for (id, p) in steps(&d.0, false) {
        run(&mut s, id, p);
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Zero", "expression": "SUM(Sales[Qty]) + 0"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = json!(s.report.as_ref().map(|r| r.pages[0].name.clone()));
    for (measure, (op, value), all, want) in [
        (
            "[Units]",
            ("<=", json!(4)),
            false,
            json!([["p1"], ["p3"], ["p4"]]),
        ),
        ("[Units]", ("<=", json!(4)), true, json!([["p1"], ["p3"], ["p4"]])),
        ("[Zero]", ("<=", json!(4)), false, json!([["p1"], ["p3"], ["p4"]])),
        // (is blank)
        ("[Units]", ("=", json!(null)), false, json!([["p3"], ["p4"]])),
        ("[Units]", (">", json!(4)), false, json!([["p2"]])),
    ] {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                   "fields": [{"role": "Values", "field": "Prod[Name]"}]}),
        )["visual"]
            .clone();
        run(
            &mut s,
            "visual.filter",
            json!({"page": page, "visual": v, "field": measure, "op": op, "value": value}),
        );
        if all {
            run(
                &mut s,
                "visual.show_items_no_data",
                json!({"page": page, "visual": v, "role": "Values", "show": true}),
            );
        }
        inject(&s, &d.0);
        for by_row in [false, true] {
            fresh(&mut s);
            super::super::set_row_by_row_first(by_row);
            let got = run(
                &mut s,
                "visual.rows",
                json!({"page": page, "visual": v, "offset": 0, "limit": 100}),
            );
            super::super::set_row_by_row_first(false);
            assert_eq!(
                got["data"]["rows"], want,
                "{measure} {op} {value}, all {all}, by row {by_row}"
            );
        }
    }
}

/// A table of columns alone does not list the blank member of a one-to-one partner, though a filter on a measure keeps it
/// and a table that shows the measure lists it: the sales of a product without a row in `Info` have no grade, and are more
/// than 2, under a filter on `Prod` too. Power BI Desktop 2.161.851.0 (G778).
#[test]
fn a_measure_filter_alone_lists_no_blank_member_of_a_partner() {
    let mut d = Few::new();
    for (k, n) in [(1, 3), (2, 9), (3, 1)] {
        let name = text(format!("p{k}"));
        d.row("Prod", &[("Id", CellValue::Int(k)), ("Name", name)]);
        let cells = [("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(n))];
        d.row("Sales", &cells);
    }
    for (k, grade) in [(1, 5), (3, 6)] {
        let cells = [("Id", CellValue::Int(k)), ("Grade", CellValue::Int(grade))];
        d.row("Info", &cells);
    }
    let mut s = Session::new();
    for (id, p) in steps(&d.0, false) {
        run(&mut s, id, p);
    }
    run(&mut s, "report.new", json!({}));
    let page = json!(s.report.as_ref().map(|r| r.pages[0].name.clone()));
    let table = json!({"page": page, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 200,
                       "fields": [{"role": "Values", "field": "Info[Grade]"}]});
    let v = run(&mut s, "visual.add", table)["visual"].clone();
    for mut filter in [
        json!({"field": "Prod[Name]", "in": ["p1", "p2", "p3"]}),
        json!({"field": "[Units]", "op": ">", "value": 2}),
    ] {
        filter["page"] = page.clone();
        filter["visual"] = v.clone();
        run(&mut s, "visual.filter", filter);
    }
    inject(&s, &d.0);
    for by_row in [false, true] {
        fresh(&mut s);
        super::super::set_row_by_row_first(by_row);
        let all = json!({"page": page, "visual": v, "offset": 0, "limit": 100});
        let got = run(&mut s, "visual.rows", all);
        super::super::set_row_by_row_first(false);
        assert_eq!(got["data"]["rows"], json!([[5]]), "by row {by_row}");
    }
}

/// `ALLSELECTED` in a condition restores the rows of its `FILTER` alike in place and in a variable,
/// the first or after one that is the row's column: read once in a variable, it restored what is
/// around the `FILTER`.
#[test]
fn allselected_in_a_variable_restores_the_rows_of_the_condition() {
    let mut d = Few::new();
    for k in 0..60 {
        d.row(
            "Cal",
            &[
                ("Date", CellValue::DateTime(44_180.0 + k as f64)),
                ("Month", CellValue::Int(1 + k / 20)),
            ],
        );
    }
    let mut s = session(&d.0);
    let first = "CALCULATE(MIN(Cal[Date]), ALLSELECTED(Cal))";
    for test in [
        format!("Cal[Date] > {first} + 5"),
        format!("VAR m = {first} RETURN Cal[Date] > m + 5"),
        format!("VAR d = Cal[Date] VAR m = {first} RETURN d > m + 5"),
    ] {
        for of in ["Cal", "VALUES(Cal[Date])"] {
            let q = format!(
                "EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES(Cal[Month]), \"v\", CALCULATE(COUNTROWS(FILTER({of}, {test})))), \
                 Cal[Date] > 44192) ORDER BY Cal[Month]"
            );
            let rows = all_ways(&mut s, &q);
            let v: Vec<&Value> = rows.iter().map(|r| &r["[v]"]).collect();
            // (the first month has 7 days left)
            assert_eq!(v, [1, 14, 14], "{q}");
        }
    }
}

/// The rows iterated in the cells of a grouping add up whole numbers as such.
#[test]
fn whole_numbers_past_2_53_iterated_in_a_cell_keep_their_digits() {
    let big = 1_234_567_890_123_456_781;
    let mut d = Few::new();
    for (k, name) in [(1, "a"), (2, "a"), (3, "b")] {
        d.row("Prod", &[("Id", CellValue::Int(k)), ("Name", text(name))]);
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(big + k))],
        );
    }
    let mut s = session(&d.0);
    for src in ["VALUES(Prod[Id])", "FILTER(VALUES(Prod[Id]), [Units] > 0)"] {
        let q =
            format!("EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"v\", SUMX({src}, [Units])) ORDER BY Prod[Name]");
        assert_eq!(
            all_ways(&mut s, &q),
            [
                json!({"Prod[Name]": "a", "[v]": 2 * big + 3}),
                json!({"Prod[Name]": "b", "[v]": big + 3}),
            ]
        );
    }
}

/// `[Units]` in a row of the query's own table is its column, not the measure of that name, in a
/// measure of the query too, and when a `COLUMN` adds it.
#[test]
fn a_query_tables_column_with_a_measures_name_is_the_column_in_every_expression() {
    let mut d = Few::new();
    for k in 1..=4 {
        d.row("Prod", &[("Id", CellValue::Int(k))]);
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(1_000))],
        );
    }
    let mut s = session(&d.0);
    for q in [
        "DEFINE TABLE T = SELECTCOLUMNS(Prod, \"Units\", Prod[Id] * 2) MEASURE Sales[M] = SUMX(T, [Units]) \
         EVALUATE ROW(\"v\", [M])",
        "DEFINE TABLE T = SELECTCOLUMNS(Prod, \"k\", Prod[Id]) COLUMN T[Units] = T[k] * 2 \
         EVALUATE ROW(\"v\", SUMX(T, [Units]))",
    ] {
        assert_eq!(all_ways(&mut s, q), [json!({"[v]": 20})], "{q}");
    }
}

/// What random rows seldom show of the conditions made of measures and the row expressions: rows equal
/// to one another, a blank value beside the blank row, a filter the measure adds, a value that fails
/// for one key alone, two texts of a row compared, rows alike but for one in the middle.
#[test]
fn rare_rows_answer_as_the_general_evaluator() {
    let mut d = Few::new();
    for (id, name, cat) in [
        (1, "a", Some("K1")),
        (2, "B", Some("K1")),
        (3, "x", Some("K2")),
        (4, "a", None),
    ] {
        let cat = cat.map_or(CellValue::Null, text);
        d.row(
            "Prod",
            &[("Id", CellValue::Int(id)), ("Name", text(name)), ("Cat", cat)],
        );
    }
    for (k, rank) in [("K1", 1), ("K2", 2)] {
        d.row(
            "Cat",
            &[
                ("Key", text(k)),
                ("Name", text(k)),
                ("Rank", CellValue::Int(rank)),
            ],
        );
    }
    // sixteen equal sales of each product and tag, 0 and 5 being unknown
    for i in 0..192i64 {
        d.row(
            "Sales",
            &[
                ("Prod", CellValue::Int(i % 6)),
                ("Qty", CellValue::Int(i % 6 + 1)),
                ("Amount", CellValue::Decimal(10_000 * (1 + i % 6))),
                ("Tag", text(if i % 12 < 6 { "A" } else { "b" })),
            ],
        );
    }
    let mut s = session(&d.0);
    let conditions = [
        // (a row sees those equal to it)
        "CALCULATE(SUMX(Sales, Sales[Qty] * 2)) > 100",
        "[Units] > 40 && Sales[Tag] = \"A\"",
        "CALCULATE([Units], ALLEXCEPT(Sales, Prod[Cat])) > 250",
        "CALCULATE([Units], ALLEXCEPT(Sales, Sales[Prod]), Sales[Qty] > 2) > 0",
        "CALCULATE([Amt] / ([Units] - 64), ALLEXCEPT(Sales, Sales[Prod])) > 0",
        "Sales[Tag] = RELATED(Prod[Name])",
        "Sales[Tag] & \"\" >= RELATED(Prod[Name]) && Sales[Qty] < 5",
        "Sales[Qty] > AVERAGE(Sales[Qty]) - 1",
    ];
    let mut queries: Vec<String> = Vec::new();
    for c in conditions {
        for m in ["CALCULATE([Units], #)", "COUNTROWS(#)", "SUMX(#, Sales[Qty] * 3)"] {
            let m = m.replace('#', &format!("FILTER(Sales, {c})"));
            queries.push(format!("EVALUATE ROW(\"v\", {m})"));
            for g in ["Prod[Id]", "Sales[Tag]"] {
                queries.push(format!("EVALUATE SUMMARIZECOLUMNS({g}, \"v\", {m}) ORDER BY {g}"));
            }
        }
    }
    queries.extend(
        [
            "EVALUATE CALCULATETABLE(SUMMARIZE(Sales, Sales[Prod], \"q\", SUM(Sales[Qty]), \"n\", COUNTROWS(Sales)), \
             Sales[Tag] = \"b\", Sales[Qty] > 2) ORDER BY Sales[Prod]",
            "EVALUATE ADDCOLUMNS(VALUES(Sales[Prod]), \"x\", CALCULATE([Units], \
             FILTER(ALL(Sales[Qty]), Sales[Qty] > IF(Sales[Prod] = 2, 9, 1)))) ORDER BY Sales[Prod]",
            "EVALUATE SUMMARIZECOLUMNS(Sales[Tag], \"a\", CALCULATE([Units], FILTER(Sales, Sales[Qty] > AVERAGE(Sales[Qty]))), \
             \"b\", CALCULATE([Units], FILTER(FILTER(Sales, Sales[Prod] > 0), Sales[Qty] < AVERAGE(Sales[Qty])))) ORDER BY Sales[Tag]",
        ]
        .map(String::from),
    );
    let mut wrong = Vec::new();
    let mut refused = 0;
    for q in &queries {
        let mut answers = all_answers(&mut s, q).into_iter();
        let Some((_, want)) = answers.next() else { continue };
        refused += usize::from(want.is_err());
        for (way, got) in answers {
            if !agree(&want, &got, true, EXACT) {
                wrong.push(format!("{q}\n  {way}: {}\n  want {}", shown(&got), shown(&want)));
            }
        }
    }
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
    // (the division by zero alone)
    assert!((1..=9).contains(&refused), "{refused} refused");
}

/// `SUMMARIZE` groups rows by a column they were given as by one of the table, a blank and the case
/// of a text included, and a sum it adds for each group is one scan for all of them.
#[test]
fn groups_of_rows_and_their_sums_are_read_at_once() {
    let _evaluator = crate::preview::by_evaluator();
    let mut d = Few::new();
    for i in 0..60i64 {
        let tag = [text("a"), text("A"), CellValue::Null, text("b")][i as usize % 4].clone();
        d.row(
            "Sales",
            &[
                ("Prod", CellValue::Int(i % 30)),
                ("Qty", CellValue::Int(i % 3)),
                ("Tag", tag),
            ],
        );
    }
    let mut s = session(&d.0);
    let before = super::groupcodes::added_hits();
    let rows = all_ways(
        &mut s,
        "EVALUATE SUMMARIZE(ADDCOLUMNS(Sales, \"x\", IF(Sales[Qty] > 0, Sales[Tag] & Sales[Qty])), Sales[Qty], [x]) \
         ORDER BY Sales[Qty], [x]",
    );
    let x: Vec<Value> = rows.iter().map(|r| r["[x]"].clone()).collect();
    assert_eq!(
        x,
        [
            json!(null),
            json!("1"),
            json!("a1"),
            json!("b1"),
            json!("2"),
            json!("a2"),
            json!("b2")
        ]
    );
    assert!(super::groupcodes::added_hits() > before);
    let q = "EVALUATE SUMMARIZE(Sales, Sales[Prod], \"q\", SUM(Sales[Qty]), \"n\", COUNTROWS(Sales)) ORDER BY Sales[Prod]";
    let rows = all_ways(&mut s, q);
    assert_eq!(
        (rows.len(), &rows[1]["[q]"], &rows[1]["[n]"]),
        (30, &json!(2), &json!(2))
    );
    s.execute("dax.clear_cache", &json!({})).unwrap();
    let r = s
        .execute("dax.evaluate", &json!({"query": q, "detail": true}))
        .unwrap();
    let n = r["detail"]["requests"].as_array().map_or(0, Vec::len);
    assert!((1..10).contains(&n), "{n} requests for 30 groups");
}

#[path = "preview_eval_dq_same_tests.rs"]
mod direct_query;
#[path = "preview_eval_exported_tests.rs"]
mod exported;
#[path = "preview_eval_page_tests.rs"]
mod page;
#[path = "preview_eval_sequence_tests.rs"]
mod sequence;

/// A decimal number that a condition reads by the row's key, over the rows equal to one or for the
/// whole cell stays one whatever its value: beside a Currency it makes a decimal number, not a Currency
/// cut to four decimals.
#[test]
fn a_decimal_number_read_by_key_stays_one_beside_a_currency() {
    let mut d = Few::new();
    for p in 1..=6i64 {
        d.row(
            "Prod",
            &[("Id", CellValue::Int(p)), ("Name", text(format!("P{p}")))],
        );
    }
    // (each row twice)
    for i in 0..240i64 {
        let cells = [
            ("Prod", CellValue::Int(1 + i / 2 % 6)),
            ("Qty", CellValue::Int(1 + i / 2 % 5)),
            ("Amount", CellValue::Decimal(10_000 * (1 + i / 2 % 3))),
        ];
        d.row("Sales", &cells);
    }
    let mut s = session(&d.0);
    for decimal in [
        "CALCULATE(SUMX(Sales, Sales[Qty] * 1.0), ALLEXCEPT(Sales, Sales[Prod]))",
        "CALCULATE(SUMX(Sales, Sales[Qty] * 1.0))",
        "MAXX(Sales, Sales[Qty] * 1.0)",
    ] {
        let kept = format!("FILTER(Sales, ({decimal} + Sales[Amount]) * 0.000001 > 0)");
        let q = format!(
            "EVALUATE SUMMARIZECOLUMNS(Prod[Name], \"n\", COUNTROWS({kept}), \"u\", CALCULATE([Units], {kept})) \
             ORDER BY Prod[Name]"
        );
        let rows = all_ways(&mut s, &q);
        assert_eq!(rows.len(), 6, "{decimal}");
        assert!(rows.iter().all(|r| r["[n]"] == json!(40)), "{decimal}: {rows:?}");
    }
}

/// Few rows of columns of many values: a scan numbers the combinations the rows hold, not every one. A
/// cell evaluated alone, whose columns are read as one, and combinations counted for it find their groups
/// among those numbers. A running total over a DirectQuery source lost every row but one.
#[test]
fn cells_find_their_groups_among_the_combinations_rows_hold() {
    let _evaluator = crate::preview::by_evaluator();
    let day = |k: i64| CellValue::DateTime(44_200.0 + k as f64);
    let mut d = Few::new();
    for k in 0..90 {
        d.row("Cal", &[("Date", day(k))]);
    }
    for p in 0..30i64 {
        d.row(
            "Prod",
            &[("Id", CellValue::Int(p)), ("Name", text(format!("P{}", p / 2)))],
        );
    }
    for i in 0..120i64 {
        let cells = [
            ("Date", day(i * 7 % 90)),
            ("Ship", day(i * 11 % 85)),
            ("Prod", CellValue::Int(i * 13 % 30)),
            ("Qty", CellValue::Int(1 + i % 40)),
            ("Amount", CellValue::Decimal(10_000 * (1 + i % 9))),
        ];
        d.row("Sales", &cells);
    }
    let mut s = session(&d.0);
    let by = "SUMMARIZE(Sales, Prod[Id], Prod[Name], Sales[Prod], Sales[Ship])";
    let kept = super::storage::fused::fused_groupings();
    let counted = super::storage::combined::combined_counts();
    for (m, groups) in [
        ("[Running]", by),
        ("[Units]", by),
        ("[Units] + CALCULATE([Units], Sales[Qty] > 5)", by),
        (
            "COUNTROWS(SUMMARIZE(Sales, Sales[Qty], Sales[Ship]))",
            "VALUES(Prod[Name])",
        ),
        (
            "COUNTROWS(SUMMARIZE(Sales, Sales[Qty], Sales[Ship], Sales[Date]))",
            "VALUES(Prod[Id])",
        ),
    ] {
        let q = format!("EVALUATE ADDCOLUMNS({groups}, \"v\", CALCULATE({m}))");
        let want = evaluate(&mut s, &q, false);
        assert!(want.is_ok(), "{q}: {want:?}");
        for most in [6, 100, 3_000, 100_000] {
            for cells_off in [false, true] {
                fresh(&mut s);
                super::storage::fused::set_most_groups(Some(most));
                super::storage::cells::set_cells_off(cells_off);
                let got = evaluate(&mut s, &q, true);
                super::storage::cells::set_cells_off(false);
                super::storage::fused::set_most_groups(None);
                let same = agree(&want, &got, false, EXACT);
                assert!(same, "{q}, {most} groups, cells off {cells_off}\n{}", shown(&got));
            }
        }
    }
    assert!(super::storage::fused::fused_groupings() > kept);
    assert!(super::storage::combined::combined_counts() > counted);
}

/// Measures that each read the one below twice, forty deep: a condition over the rows that reads the
/// top one, a value of each cell, and the rows behind a grouping read each once, not 2^40 times.
#[test]
fn measures_read_twice_at_each_level_are_followed_once() {
    let mut d = Few::new();
    for p in 0..40i64 {
        d.row(
            "Prod",
            &[("Id", CellValue::Int(p)), ("Name", text(format!("P{p}")))],
        );
    }
    for i in 0..160i64 {
        let cells = [
            ("Prod", CellValue::Int(i * 7 % 40)),
            ("Qty", CellValue::Int(1 + i % 5)),
            ("Ship", CellValue::DateTime(44_200.0 + (i % 50) as f64)),
        ];
        d.row("Sales", &cells);
    }
    let mut s = session(&d.0);
    for k in 0..40 {
        let below = match k {
            0 => "SUM(Sales[Qty])".to_string(),
            k => format!("DIVIDE([Deep{0}] + [Deep{0}], 2)", k - 1),
        };
        let m = json!({"table": "Sales", "name": format!("Deep{k}"), "expression": below});
        s.execute("measure.add", &m).unwrap();
    }
    for q in [
        "SUMMARIZECOLUMNS(Prod[Name], \"v\", COUNTROWS(FILTER(Sales, [Deep39] > 2)))",
        "SUMMARIZECOLUMNS(Prod[Name], \"v\", COUNTROWS(FILTER(Sales, Sales[Qty] * 4 > [Deep39] + MAX(Sales[Qty]))))",
        "SUMMARIZECOLUMNS(Prod[Name], \"v\", CALCULATE([Units], FILTER(Sales, CALCULATE([Deep39], ALLEXCEPT(Sales, Sales[Prod])) > 9)))",
        "SUMMARIZECOLUMNS(Prod[Name], Sales[Ship], \"v\", [Deep39])",
    ] {
        let q = format!("EVALUATE {q}");
        let mut answers = all_answers(&mut s, &q).into_iter();
        let (_, want) = answers.next().unwrap();
        assert!(want.is_ok(), "{q}: {want:?}");
        for (way, got) in answers {
            assert!(agree(&want, &got, false, EXACT), "{way} {q}\n{}", shown(&got));
        }
    }
}

#[path = "preview_eval_comboset_tests.rs"]
mod comboset;
#[path = "preview_eval_subtotals_tests.rs"]
mod subtotals;

/// `MINX` and `MAXX` of true and false are refused on every path, as Desktop refuses them (G285).
#[test]
fn the_least_of_true_and_false_is_refused_on_every_path() {
    let mut d = Few::new();
    for (k, n) in [(1, 5), (1, -5), (2, 7), (2, 7)] {
        d.row(
            "Sales",
            &[("Prod", CellValue::Int(k)), ("Qty", CellValue::Int(n))],
        );
    }
    let mut s = session(&d.0);
    for of in [
        "MINX(Sales, Sales[Qty] > 0)",
        "MAXX(VALUES(Sales[Qty]), [Units] > 0)",
        "MAXX(Sales, Sales[Paid] = TRUE())",
    ] {
        for q in [
            format!("EVALUATE SUMMARIZECOLUMNS(Sales[Prod], \"v\", {of})"),
            format!("EVALUATE ROW(\"v\", {of})"),
        ] {
            for (way, a) in all_answers(&mut s, &q) {
                let refused = matches!(&a, Err(e) if e.contains("values of type Boolean"));
                assert!(refused, "{way} {q}: {}", shown(&a));
            }
        }
    }
}

/// The texts of a query's own column are stored as a model's are: two spellings are the first one met (G404).
#[test]
fn a_querys_column_holds_one_spelling_of_a_text() {
    let mut d = Few::new();
    for n in [1, 2, 3] {
        d.row("Sales", &[("Qty", CellValue::Int(n))]);
    }
    let mut s = session(&d.0);
    let q = "DEFINE COLUMN Sales[Word] = SWITCH(Sales[Qty], 1, \"ab\", 2, \"AB\", \"b\") \
             EVALUATE SUMMARIZECOLUMNS(Sales[Word], \"v\", [Units]) ORDER BY Sales[Word]";
    assert_eq!(
        json!(all_ways(&mut s, q)),
        json!([{"Sales[Word]": "ab", "[v]": 3}, {"Sales[Word]": "b", "[v]": 3}])
    );
}
