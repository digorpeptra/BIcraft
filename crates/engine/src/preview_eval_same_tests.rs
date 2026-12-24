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

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::{Codes, ColData};
use super::storage::aggs::set_test_aggregations;
use super::storage_fuzz::Rng;
use super::storage_tests::evaluate;
use crate::Session;
use crate::tempdir::TempDir;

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
    roles: Vec<Vec<(&'static str, &'static str)>>,
    /// The roles filter `Prod` from `Sales` too.
    secured_both: bool,
}

/// A generator that knows what the model has, so that its queries use it.
struct Draw {
    r: Rng,
    many: bool,
    calc: bool,
}

impl Draw {
    fn of(r: Rng, d: &Data) -> Draw {
        Draw {
            r,
            many: d.many.is_some(),
            calc: d.calc,
        }
    }

    /// A column to group by.
    fn group(&mut self) -> &'static str {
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
    data_of(r, exact, rows)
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
        f[6].push(blank_text(r, blanks));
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
];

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
    steps.push((
        "table.set",
        json!({"name": "Cal", "data_category": "Time", "key_column": "Date"}),
    ));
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
    for (name, dax) in MEASURES {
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
fn view(s: &mut Session, d: &Data, secured: bool) {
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
    inject(&s, d);
    s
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
struct Part {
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

    fn text(&self) -> String {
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

fn literal(r: &mut Rng) -> String {
    match r.below(11) {
        9 => format!("{}", BIG_ID + r.below(6) as i64),
        10 => (*r.pick(&["9007199254740993", "1234567890123456782", "-9007199254740993"])).into(),
        0 => "BLANK()".into(),
        1 => "0".into(),
        2 => "0.1".into(),
        3 => "-2.5".into(),
        4 => "9007199254740992".into(),
        5 => "CURRENCY(1.5)".into(),
        _ => format!("{}", r.below(12) as i64 - 4),
    }
}

fn text_literal(r: &mut Rng) -> String {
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
    match r.below(10) {
        0..=2 => Part::new(K, "$ * $", vec![atom(x), atom(y)]),
        3 | 4 => Part::new(K, "($ + $)", vec![x, y]),
        5 | 6 => Part::new(K, "($ - $)", vec![x, atom(y)]),
        7 => Part::new(K, "DIVIDE($, $)", vec![x, y]),
        8 => Part::new(K, "IF($, $, $)", vec![row_test(r, 1), x, y]),
        _ => Part::new(K, "-$", vec![atom(x)]),
    }
}

/// `p` in parentheses.
fn atom(p: Part) -> Part {
    Part::new(p.kind, "($)", vec![p])
}

/// A condition in a row context of `Sales`.
fn row_test(r: &mut Rng, depth: u32) -> Part {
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
        match r.below(15) {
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

fn filter(r: &mut Draw, depth: u32) -> Part {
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
    match r.below(22) {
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
                17 => format!("FILTER(ALL(Cal), Cal[Date] {op} MAX(Cal[Date]))"),
                18 => format!(
                    "FILTER(ALL(Cal[Date]), Cal[Date] {op} MIN(Sales[Date]) && Cal[Date] > MIN(Cal[Date]) - 40)"
                ),
                19 => r
                    .pick(&[
                        "DATESYTD(Cal[Date])",
                        "DATEADD(Cal[Date], -1, MONTH)",
                        "DATESINPERIOD(Cal[Date], MAX(Cal[Date]), -20, DAY)",
                        "PREVIOUSMONTH(Cal[Date])",
                    ])
                    .to_string(),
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
fn number(r: &mut Draw, depth: u32) -> Part {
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
    match r.below(43) {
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

fn item(i: usize, n: Part) -> Part {
    Part::new(Kind::Fixed, &format!("\"v{i}\", $"), vec![n])
}

fn query(r: &mut Draw) -> Part {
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
        Part::list(least, (0..n).map(|i| item(i, number(r, depth))).collect())
    };
    match r.below(19) {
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
        6 => Part::new(
            Q,
            &format!("EVALUATE SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({g}, \"sub\"), $) ORDER BY [sub], {g}"),
            vec![items(r, 1)],
        ),
        14 => Part::new(
            Q,
            &format!(
                "DEFINE VAR f = FILTER(ALL(Sales[Qty]), Sales[Qty] {} {}) MEASURE Sales[M] = $ \
                 EVALUATE SUMMARIZECOLUMNS({g}, f, \"v0\", [M], \"v1\", CALCULATE([M], ALL(Prod))) ORDER BY {g}",
                r.pick(COMPARE),
                literal(r)
            ),
            vec![number(r, depth)],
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

/// Whether two cells are one value. Doubles are added in another order by the storage engine:
/// they may differ by what rounding `size` (the largest number met) gives. Whole numbers may not.
fn cell(a: &Value, b: &Value, size: f64) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let past = |n: &serde_json::Number| {
                n.as_i64()
                    .is_some_and(|n| n.unsigned_abs() >= 9_000_000_000_000_000)
            };
            if past(x) || past(y) || x.is_i64() && y.is_i64() {
                return x == y;
            }
            let (x, y) = (x.as_f64().unwrap_or(f64::NAN), y.as_f64().unwrap_or(f64::NAN));
            x == y || (x - y).abs() <= 1e-12 * x.abs().max(y.abs()) || (x - y).abs() <= 1e-13 * size
        }
        _ => a == b,
    }
}

/// Whether two answers are one: the values, their types, the rows' order (when the query gives
/// one) and the errors.
fn agree(a: &Answer, b: &Answer, ordered: bool, size: f64) -> bool {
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
            v.sort_by_cached_key(|r| r.to_string());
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
}

/// Forgets every result kept, those of the roles' states too (`dax.clear_cache` keeps them).
fn fresh(s: &mut Session) {
    run(s, "dax.clear_cache", json!({}));
    s.preview.drop_secured();
}

fn answer(s: &mut Session, q: &str, way: Way) -> Answer {
    if way != Way::Warm {
        fresh(s);
    }
    super::factrows::set_facts_off(way == Way::NoFacts);
    super::storage::cells::set_cells_off(way == Way::NoCells);
    super::storage::iterx::set_iterx_off(way == Way::NoIterx);
    let a = evaluate(s, q, true);
    super::factrows::set_facts_off(false);
    super::storage::cells::set_cells_off(false);
    super::storage::iterx::set_iterx_off(false);
    a
}

/// The reference said it could not in the work it is allowed.
fn gave_up(a: &Answer) -> bool {
    matches!(a, Err(e) if e.contains("work limit") || e.contains("too many") || e.contains("not supported"))
}

/// What the ways of answering `q` differ in; `None`: nothing.
fn differs(s: &mut Session, q: &str, size: f64, tally: &mut Tally) -> Option<String> {
    let reference = evaluate(s, q, false);
    let ordered = q.contains("ORDER BY") || q.contains("EVALUATE ROW");
    match &reference {
        Ok(_) => tally.answered += 1,
        Err(e) => {
            tally.refused += 1;
            let e = e.chars().take(90).collect();
            *tally.errors.entry(e).or_default() += 1;
        }
    }
    for way in [Way::Warm, Way::Cold, Way::NoFacts, Way::NoCells, Way::NoIterx] {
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
fn apart(a: &Answer, b: &Answer, size: f64) -> (String, String) {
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

fn shown(a: &Answer) -> String {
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
fn size(d: &Data) -> f64 {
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
    let size = size(&d);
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
        "{text}\n  {why}\n  seg {} both {} many {:?} calc {}",
        d.seg, d.both, d.many, d.calc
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

fn var(name: &str, or: u64) -> u64 {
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
        let size = size(&d);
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

#[test]
fn every_fast_path_answers_as_the_general_evaluator() {
    let cases = var("BICRAFT_FUZZ_CASES", 240);
    let start = var("BICRAFT_FUZZ_SEED", 0x5A3E_0301);
    let most = var("BICRAFT_FUZZ_FAILURES", 3) as usize;
    let mut failures: Vec<String> = Vec::new();
    let mut tally = Tally::default();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = data(&mut r, false);
        let size = size(&d);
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
}

/// The model of `d` written as M, saved as a PBIX and opened again, whole or by ranges.
#[test]
fn a_saved_and_reopened_model_answers_as_before() {
    let cases = var("BICRAFT_FUZZ_CASES", 96);
    let start = var("BICRAFT_FUZZ_SEED", 0x5A3E_7001);
    let dir = TempDir::new("same-answers");
    let mut failures: Vec<String> = Vec::new();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = data(&mut r, false);
        let size = size(&d);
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
            let want = evaluate(&mut held, &q, false);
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
struct Shown {
    add: Value,
    then: Vec<(&'static str, Value)>,
    what: String,
    /// A measure filter keeps what has no value: the evaluators differ on such rows (G355).
    blanks_pass: bool,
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
    let mut blanks_pass = false;
    if r.chance(25) {
        then.push((
            "visual.filter",
            match r.below(3) {
                0 => {
                    blanks_pass = r.chance(50);
                    json!({"field": "[Units]", "op": if blanks_pass { "<=" } else { ">" }, "value": r.below(9)})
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
    Shown {
        add,
        then,
        what,
        blanks_pass,
    }
}

/// The windows of a visual's rows (a matrix's with its subtotals), whichever way they are made: from the evaluator
/// without the storage engine and every row written, from the storage engine, kept as columns, and
/// as the table's first rows alone.
#[test]
fn every_way_to_a_visuals_rows_gives_the_same_windows() {
    let cases = var("BICRAFT_FUZZ_CASES", 60);
    let start = var("BICRAFT_FUZZ_SEED", 0x5A3E_9501);
    let mut failures: Vec<String> = Vec::new();
    let (mut answered, mut aggregated) = (0u64, 0u64);
    let mut refused = std::collections::BTreeMap::<String, usize>::new();
    for m in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(m);
        let mut r = Rng(seed);
        let d = data(&mut r, true);
        let size = size(&d);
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
        for _ in 0..PER_MODEL {
            let Shown {
                add,
                then,
                what,
                blanks_pass,
            } = visual(&mut r);
            let v = run(&mut s, "visual.add", add)["visual"].clone();
            for (id, mut p) in then {
                p["page"] = json!("Main");
                p["visual"] = v.clone();
                run(&mut s, id, p);
            }
            visuals.push((v, what, blanks_pass));
        }
        inject(&s, &d);
        // (a matrix's rows made row by row hold such identifiers as they are, its subtotals as
        // doubles: G286)
        let long = d.tables.iter().filter(|t| t.name == "Prod").any(|t| {
            let first = t.columns.first().and_then(|c| c.values.first());
            matches!(first, Some(CellValue::Int(n)) if *n > 1 << 53)
        });
        for (k, (v, what, blanks_pass)) in visuals.into_iter().enumerate() {
            let secured = k % 3 != 0;
            view(&mut s, &d, secured);
            for (offset, limit) in [(0, 1_000), (3, 20)] {
                // (storage engine, kept as columns, first rows alone, the report's aggregations, the
                // row-by-row evaluator where it can)
                let mut ways = [
                    (false, false, Some(false), false, false),
                    (true, false, Some(false), false, false),
                    (true, true, None, false, false),
                    (true, true, Some(true), false, false),
                    (true, true, None, true, false),
                    (true, true, None, false, true),
                ]
                .into_iter()
                .map(|(storage, columns, first, aggregated, by_row)| {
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
                    let data = super::query::without_time_budget(|| s.execute("visual.rows", &p));
                    // (a chart of two columns of one category has no windows)
                    let data = data.unwrap_or_else(|e| json!({"data": {"status": "refused", "reason": e}}));
                    super::set_storage_engine(true);
                    super::super::columns::set_columns_off(false);
                    super::super::set_first_rows(None);
                    super::super::set_row_by_row_first(false);
                    set_test_aggregations(None, None, false);
                    data["data"].clone()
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
                for (way, mut got) in ways.enumerate() {
                    let by_row = way == 4;
                    if by_row && (blanks_pass || long && what.starts_with("pivotTable")) || stopped(&got) {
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
            let want = evaluate(&mut s, &q, false);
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
    println!("{answered} answered, {aggregated} scans read from aggregations, refused {refused:#?}");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    assert!(
        answered >= cases && aggregated >= cases,
        "{answered} answered, {aggregated} aggregated, {refused:?}"
    );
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
        let size = size(&d);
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

/// Whether a visual's data is what is left at the work or time an evaluation is allowed, which the ways
/// reach at different sizes: a refusal, or the visual without its filters, said so.
fn stopped(d: &Value) -> bool {
    ["reason", "filters_ignored_reason"].iter().any(|k| {
        d[*k].as_str().is_some_and(|r| {
            super::timed_out(r)
                || r.contains("need more work than")
                // (a matrix's subtotals past the same limits)
                || r.contains("subtotals could not be evaluated")
        })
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
                (Some(v @ Value::Object(_)), Some(w @ Value::Object(_))) => parted(v, w, size),
                _ => (
                    json!({"from": at, "is": from(x)}),
                    json!({"from": at, "is": from(y)}),
                ),
            }
        }
        _ => (a.clone(), b.clone()),
    }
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
    let mut all = vec![("reference".to_string(), evaluate(s, q, false))];
    for way in [Way::Cold, Way::Warm, Way::NoFacts, Way::NoCells, Way::NoIterx] {
        all.push((format!("{way:?}"), answer(s, q, way)));
    }
    all
}

/// The rows of `q`, whichever way it is answered.
fn all_ways(s: &mut Session, q: &str) -> Vec<Value> {
    let want = evaluate(s, q, false).unwrap();
    for way in [Way::Cold, Way::Warm, Way::NoFacts, Way::NoCells, Way::NoIterx] {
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
