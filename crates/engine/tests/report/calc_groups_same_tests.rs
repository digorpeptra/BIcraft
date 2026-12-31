//! Calculation groups, selection expressions, dynamic format strings, field parameters and
//! functions of the model give what the plain measures they stand for give. Random groups (from a
//! seed) go in one model; its twin has none: each measure is rewritten there by hand, as
//! learn.microsoft.com/analysis-services/tabular-models/calculation-groups describes it
//! (`SELECTEDMEASURE()` replaced by the group of the next precedence, then by the measure), for
//! what the visual selects. Both answer the same tables, matrices, charts, small multiples,
//! tooltips, conditional formats, sorts, top N, visual calculations, exports and DAX queries.
//!
//! `BICRAFT_FUZZ_CASES` and `BICRAFT_FUZZ_SEED` run more or others.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn pick<T: Copy>(&mut self, l: &[T]) -> T {
        l[self.below(l.len())]
    }
}

// ---------------------------------------------------------------------------------------------
// the model
// ---------------------------------------------------------------------------------------------

/// Name, expression, static format, format string expression. In every expression here `{…}` is a
/// hole [`Groups::fill`] fills: `{m}` the selected measure, `{n}` its name, `{f}` its format
/// string, `{is:A,B}` whether it is one of these, `{ref:A}` a measure, `{to:G:i}` the selected
/// measure under item `i` of group `G`, `{clear:G}` with nothing selected in it, `{all}` without
/// any filter, `{shown}` under what is selected (`ALLSELECTED()`), `{shown:A}` a measure so, `{row}`
/// nothing: what comes after it is in the rows of an iterator, past which `ALLSELECTED` goes back.
const MEASURES: &[(&str, &str, Option<&str>, Option<&str>)] = &[
    ("CA", "SUM(Sales[Amount])", Some("#,0"), None),
    (
        "Units",
        "SUM(Sales[Qty])",
        None,
        Some(r##"IF({m} < 40, "0 ""few""", "#,0 ""many""")"##),
    ),
    ("Price", "DIVIDE({ref:CA}, {ref:Units})", Some("0.00"), None),
    (
        "Lines",
        "COUNTROWS(Sales)",
        Some("0"),
        Some(r##""0 """ & SELECTEDVALUE(Sales[Unit], "mixed") & """""##),
    ),
    (
        "Share",
        "DIVIDE({ref:CA}, CALCULATE({ref:CA}, ALL(Sales[Region])))",
        Some("0.0%"),
        Some(r##"IF({ref:Lines} > 6, "0.0%", "0%")"##),
    ),
    ("Best", "MAXX(VALUES(Sales[Kind]), {row}{ref:CA})", None, None),
    ("Part", "DIVIDE({ref:CA}, {shown:CA})", Some("0.0%"), None),
];

/// The function the items call.
const FUNCTION: (&str, &str) = ("Bump", "(v, n) => v * n + 1");

/// Expressions of items; the ones after [`SIMPLE`] select other items.
const ITEMS: &[&str] = &[
    "{m}",
    "{m} * 2",
    "{m} + 3",
    "CALCULATE({m}, Sales[Kind] = \"A\")",
    "CALCULATE({m}, DATESYTD(Dates[Day]))",
    "CALCULATE({m}, DATEADD(Dates[Day], -1, MONTH))",
    "VAR x = {m} VAR y = CALCULATE({m}, ALL(Sales[Region])) RETURN DIVIDE(x, y)",
    "SUMX(VALUES(Sales[Kind]), {row}{m} + 1)",
    "IF({is:CA,Units}, -{m}, {m})",
    "{m} + {ref:Lines}",
    "Bump({m}, 2)",
    "IF({m} > 60, {m})",
    "LEN({n}) + {m}",
    "IF({f} = \"0\", 1, 2) * {m}",
    "DIVIDE({m}, {shown})",
    "{shown} - {m}",
    "SUMX(VALUES(Sales[Region]), {row}DIVIDE({m}, {shown}))",
    "DIVIDE({m}, CALCULATE({m}, ALLSELECTED(Sales)))",
    "DIVIDE({m}, CALCULATE({m}, ALLEXCEPT(Sales, Sales[Kind])))",
];
const SIDEWAYS: &[&str] = &[
    "{m} - {to:G:0}",
    "DIVIDE({to:G:1}, {to:G:2})",
    "{to:H:0} + 1",
    "{clear:G} + {m}",
    "{clear:H} * 2",
    "DIVIDE({m}, {all})",
    "DIVIDE({to:G:0}, {shown})",
];
const FORMATS: &[&str] = &[
    r##""0.0 ""x""""##,
    r##""0.00%""##,
    r##"{f} & " \x""##,
    r##"IF({m} < 100, "0.0 \s", "#,0 \l")"##,
    r##"IF(ISBLANK(SELECTEDVALUE(Sales[Region])), {f}, "0.00 \r")"##,
    r##"IF({is:CA}, "$#,0", {f})"##,
    r##"IF({shown} > 300, "0 \m", "0")"##,
];

/// The items' names, in the order of their ordinals (not the alphabet's).
const NAMES: &[&str] = &["Zero", "One", "Two", "Three", "Four"];

/// What applies: an expression and its format string expression.
#[derive(Clone, Debug)]
struct Item {
    expr: String,
    format: Option<String>,
}

#[derive(Clone, Debug)]
struct Group {
    name: &'static str,
    precedence: usize,
    items: Vec<Item>,
    several: Option<Item>,
    none: Option<Item>,
}

/// The items selected in a group.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    None,
    One(usize),
    /// Several items, or none that exists.
    Several(Vec<usize>),
}

#[derive(Clone, Debug)]
struct Groups {
    list: Vec<Group>,
    /// `selectionExpressionBehavior` is `visual`.
    visual: bool,
    /// An item written was within itself without end.
    endless: std::cell::Cell<bool>,
}

/// What is selected in each group, and the groups already applied.
#[derive(Clone, Debug)]
struct At {
    picks: Vec<Pick>,
    used: Vec<bool>,
    /// What each group applied last, until another selection is made in it.
    last: Vec<Option<Pick>>,
    /// What `ALLSELECTED` goes back to: the selection around the visual, and what a `CALCULATE` has set or taken away since.
    around: Vec<Pick>,
    /// The items being written, for one within itself.
    path: Vec<String>,
}

impl At {
    fn of(picks: &[Pick], around: &[Pick]) -> At {
        At {
            picks: picks.to_vec(),
            used: vec![false; picks.len()],
            last: vec![None; picks.len()],
            around: around.to_vec(),
            path: Vec::new(),
        }
    }

    fn apply(&mut self, g: usize) {
        self.used[g] = true;
        self.last[g] = Some(self.picks[g].clone());
    }

    /// `ALLSELECTED()`: the item being applied is not applied again within itself, another one is.
    fn go_back(&mut self) {
        self.picks.clone_from(&self.around);
        for (g, pick) in self.picks.iter().enumerate() {
            let same = |last: &Pick| match (last, pick) {
                (Pick::Several(_), Pick::Several(_)) => true,
                (a, b) => a == b,
            };
            self.used[g] = self.last[g].as_ref().is_some_and(same);
        }
    }
}

fn random_groups(r: &mut Rng) -> Groups {
    let names: &[&'static str] = if r.chance(65) { &["G", "H"] } else { &["G"] };
    let first = r.below(2);
    let item = |r: &mut Rng, pool: &[&str], group: &str| {
        let expr = r.pick(pool);
        let expr = if names.len() == 1 && (expr.contains(":H")) {
            "{m}"
        } else {
            expr
        };
        // (written for G: the other way round for H)
        let expr = if group == "H" {
            expr.replace(":G", ":?").replace(":H", ":G").replace(":?", ":H")
        } else {
            expr.to_string()
        };
        Item {
            expr,
            format: r.chance(45).then(|| r.pick(FORMATS).to_string()),
        }
    };
    let mut list = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let mut items: Vec<Item> = (0..3).map(|_| item(r, ITEMS, name)).collect();
        items.extend((0..2).map(|_| item(r, SIDEWAYS, name)));
        list.push(Group {
            name,
            precedence: 1 + (i + first) % 2,
            items,
            several: r.chance(60).then(|| item(r, ITEMS, name)),
            none: r.chance(50).then(|| item(r, ITEMS, name)),
        });
    }
    Groups {
        list,
        visual: r.chance(35),
        endless: std::cell::Cell::default(),
    }
}

/// `text` with each hole `{…}` replaced by `f`.
fn holes(text: &str, f: &mut dyn FnMut(&str) -> String) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(a) = rest.find('{') {
        let b = a + rest[a..].find('}').unwrap();
        out.push_str(&rest[..a]);
        out.push_str(&f(&rest[a + 1..b]));
        rest = &rest[b + 1..];
    }
    out + rest
}

/// `text` as the model with the groups writes it.
fn written(text: &str) -> String {
    holes(text, &mut |h| {
        let p: Vec<&str> = h.split(':').collect();
        match p[0] {
            "m" => "SELECTEDMEASURE()".into(),
            "n" => "SELECTEDMEASURENAME()".into(),
            "f" => "SELECTEDMEASUREFORMATSTRING()".into(),
            "is" => {
                let l: Vec<String> = p[1].split(',').map(|m| format!("[{m}]")).collect();
                format!("ISSELECTEDMEASURE({})", l.join(", "))
            }
            "ref" => format!("[{}]", p[1]),
            "to" => {
                let item = NAMES[p[2].parse::<usize>().unwrap()];
                format!("CALCULATE(SELECTEDMEASURE(), {}[Item] = \"{item}\")", p[1])
            }
            "clear" => format!("CALCULATE(SELECTEDMEASURE(), REMOVEFILTERS({}))", p[1]),
            "all" => "CALCULATE(SELECTEDMEASURE(), REMOVEFILTERS())".into(),
            "shown" => {
                let of = p.get(1).map_or("SELECTEDMEASURE()".into(), |m| format!("[{m}]"));
                format!("CALCULATE({of}, ALLSELECTED())")
            }
            "row" => String::new(),
            _ => panic!("{h}"),
        }
    })
}

impl Groups {
    fn index(&self, name: &str) -> usize {
        self.list.iter().position(|g| g.name == name).unwrap()
    }

    /// What group `g` applies.
    fn applies(&self, g: usize, at: &At) -> Option<Item> {
        if at.used[g] {
            return None;
        }
        let blank = Item {
            expr: "BLANK()".into(),
            format: None,
        };
        let g_ = &self.list[g];
        match &at.picks[g] {
            Pick::None => g_.none.clone(),
            Pick::One(i) => Some(g_.items[*i].clone()),
            Pick::Several(_) => g_.several.clone().or(self.visual.then_some(blank)),
        }
    }

    /// The groups by precedence, the highest first.
    fn order(&self) -> Vec<usize> {
        let mut o: Vec<usize> = (0..self.list.len()).collect();
        o.sort_by_key(|g| std::cmp::Reverse(self.list[*g].precedence));
        o
    }

    /// The value of measure `m` written without groups.
    fn value(&self, m: &str, at: &At) -> String {
        for g in self.order() {
            if let Some(i) = self.applies(g, at) {
                let mut at = at.clone();
                at.apply(g);
                let here = format!("{m} {g} {:?} {:?} {:?}", at.picks, at.used, at.around);
                if at.path.contains(&here) {
                    self.endless.set(true);
                    return "BLANK()".into();
                }
                at.path.push(here);
                return format!("CALCULATE({})", self.fill(&i.expr, m, &at));
            }
        }
        // (what goes back to the selection may find an item there)
        match MEASURES.iter().find(|x| x.0 == m && x.1.contains("{shown")) {
            Some(x) => format!("CALCULATE({})", self.fill(x.1, m, at)),
            None => format!("[{m} base]"),
        }
    }

    /// `text`, applied to measure `m`, written without groups.
    fn fill(&self, text: &str, m: &str, at: &At) -> String {
        holes(text, &mut |h| {
            let p: Vec<&str> = h.split(':').collect();
            match p[0] {
                "m" => self.value(m, at),
                // (the rows are of no group: what is selected around stays what it was)
                "row" => String::new(),
                "shown" => {
                    let mut at = at.clone();
                    at.go_back();
                    // (one group is kept as it is applied and another goes back to another item: refused)
                    let back = |g: &usize| at.last[*g].is_some();
                    let (kept, other): (Vec<usize>, Vec<usize>) =
                        (0..self.list.len()).filter(back).partition(|g| at.used[*g]);
                    if !kept.is_empty() && other.iter().any(|g| self.applies(*g, &at).is_some()) {
                        self.endless.set(true);
                    }
                    let of = self.value(p.get(1).unwrap_or(&m), &at);
                    format!("CALCULATE({of}, ALLSELECTED())")
                }
                "n" => format!("\"{m}\""),
                "f" => format!("({})", self.format(m, at)),
                "is" => if p[1].split(',').any(|x| x == m) {
                    "TRUE()"
                } else {
                    "FALSE()"
                }
                .into(),
                "ref" => self.value(p[1], at),
                "to" => {
                    let (g, mut at) = (self.index(p[1]), at.clone());
                    at.picks[g] = Pick::One(p[2].parse().unwrap());
                    // (what a `CALCULATE` sets, `ALLSELECTED` keeps)
                    at.around[g] = at.picks[g].clone();
                    (at.used[g], at.last[g]) = (false, None);
                    self.value(m, &at)
                }
                "clear" => {
                    let (g, mut at) = (self.index(p[1]), at.clone());
                    clear(&mut at, g);
                    self.value(m, &at)
                }
                "all" => {
                    let mut at = at.clone();
                    for g in 0..self.list.len() {
                        clear(&mut at, g);
                    }
                    format!("CALCULATE({}, REMOVEFILTERS())", self.value(m, &at))
                }
                _ => panic!("{h}"),
            }
        })
    }

    /// The format string of measure `m` written without groups.
    fn format(&self, m: &str, at: &At) -> String {
        let mut cur = at.clone();
        for g in self.order() {
            if let Some(i) = self.applies(g, at) {
                cur.apply(g);
                if let Some(f) = i.format {
                    return self.fill(&f, m, &cur);
                }
            }
        }
        let def = MEASURES.iter().find(|x| x.0 == m).unwrap();
        match (def.3, def.2) {
            (Some(f), _) => self.fill(f, m, at),
            (None, Some(f)) => format!("\"{}\"", f.replace('"', "\"\"")),
            (None, None) => "BLANK()".into(),
        }
    }
}

/// Nothing selected in `g` any more, nor for `ALLSELECTED`: it applies again when that changed something.
fn clear(at: &mut At, g: usize) {
    at.around[g] = Pick::None;
    if at.picks[g] != Pick::None {
        at.picks[g] = Pick::None;
        (at.used[g], at.last[g]) = (false, None);
    }
}

const DATA: &[&str] = &["North", "South", "East"];

fn base(r: &mut u64) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop", "culture": "en-US"}));
    let mut rng = Rng(*r);
    let mut csv = String::from("Region,Kind,Unit,Qty,Amount,Day\n");
    for _ in 0..40 {
        let region = rng.pick(DATA);
        let unit = if region == "East" {
            "kg"
        } else {
            rng.pick(&["kg", "L"])
        };
        csv.push_str(&format!(
            "{region},{},{unit},{},{},2024-{:02}-{:02}\n",
            rng.pick(&["A", "B", "C"]),
            1 + rng.below(9),
            5 * (1 + rng.below(40)),
            1 + rng.below(4),
            1 + rng.below(28),
        ));
    }
    // amounts are Currency in half of the models: what an item makes of one beside a whole number has a
    // type of its own
    let types = if *r % 2 == 1 {
        json!({"Amount": "currency"})
    } else {
        json!({})
    };
    *r = rng.0;
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "csv": csv, "types": types}),
    );
    let mut days = String::from("Day,Month\n");
    for m in 1..=12u32 {
        let first = chrono_days(m);
        for d in 1..=first {
            days.push_str(&format!("2024-{m:02}-{d:02},{m}\n"));
        }
    }
    run(&mut s, "table.import", json!({"name": "Dates", "csv": days}));
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Day]", "to": "Dates[Day]"}),
    );
    run(
        &mut s,
        "function.add",
        json!({"name": FUNCTION.0, "expression": FUNCTION.1}),
    );
    s
}

/// The days of month `m` of 2024.
fn chrono_days(m: u32) -> u32 {
    match m {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn measure(s: &mut Session, name: &str, expr: String, format: Option<&str>, by: Option<String>) {
    let mut p = json!({"table": "Sales", "name": name, "expression": expr, "force": true});
    if let Some(f) = format {
        p["format_string"] = json!(f);
    }
    run(s, "measure.add", p);
    if let Some(f) = by {
        run(
            s,
            "measure.set",
            json!({"name": name, "format_string_definition": f, "force": true}),
        );
    }
}

fn finish(s: &mut Session) {
    for (name, fields) in [
        ("Choice", vec!["Sales[Region]", "[CA]", "[Units]"]),
        ("Value", vec!["[Units]", "[Share]", "[Lines]"]),
        ("Axis", vec!["Sales[Region]", "Dates[Month]"]),
    ] {
        run(
            s,
            "parameter.fields",
            json!({"name": name, "fields": fields, "add_slicer": false}),
        );
    }
    run(s, "report.new", json!({}));
}

/// The model with its groups.
fn grouped(g: &Groups, mut seed: u64) -> Session {
    let mut s = base(&mut seed);
    for (name, expr, format, by) in MEASURES {
        measure(&mut s, name, written(expr), *format, by.map(written));
    }
    for x in &g.list {
        run(
            &mut s,
            "calculation_group.add",
            json!({"name": x.name, "column": "Item", "precedence": x.precedence}),
        );
        for (i, it) in x.items.iter().enumerate() {
            let mut p =
                json!({"group": x.name, "name": NAMES[i], "expression": written(&it.expr), "force": true});
            if let Some(f) = &it.format {
                p["format_string_expression"] = json!(written(f));
            }
            run(&mut s, "calculation_item.add", p);
        }
    }
    let m = s.model.as_mut().unwrap();
    if g.visual {
        m.extra
            .insert("selectionExpressionBehavior".into(), json!("visual"));
    }
    for x in &g.list {
        let t = m.tables.iter_mut().find(|t| t.name == x.name).unwrap();
        for (key, it) in [
            ("multipleOrEmptySelectionExpression", &x.several),
            ("noSelectionExpression", &x.none),
        ] {
            let Some(it) = it else { continue };
            let mut d = json!({"expression": written(&it.expr)});
            if let Some(f) = &it.format {
                d["formatStringDefinition"] = json!({"expression": written(f)});
            }
            t.extra.get_mut("calculationGroup").unwrap()[key] = d;
        }
    }
    finish(&mut s);
    s
}

/// The model without groups whose measures are what `picks` makes of them, `around` being selected
/// around the visual; `None`: an item is within itself without end.
fn plain(g: &Groups, picks: &[Pick], around: &[Pick], mut seed: u64) -> Option<Session> {
    g.endless.set(false);
    let mut s = base(&mut seed);
    for (name, expr, _, _) in MEASURES {
        let expr = holes(expr, &mut |h| match h.split_once(':') {
            Some(("shown", m)) => format!("CALCULATE([{m} base], ALLSELECTED())"),
            Some((_, m)) => format!("[{m} base]"),
            None => String::new(),
        });
        measure(&mut s, &format!("{name} base"), expr, None, None);
    }
    let at = At::of(picks, around);
    for (name, _, format, by) in MEASURES {
        measure(&mut s, name, g.value(name, &at), None, Some(g.format(name, &at)));
        // (the format string expression replaced the static one, which its values are told by)
        let t = s.model.as_mut().unwrap().tables.iter_mut();
        let m = t.flat_map(|t| &mut t.measures).find(|m| m.name == *name).unwrap();
        m.format_string = format.filter(|_| by.is_none()).map(str::to_string);
    }
    finish(&mut s);
    (!g.endless.get()).then_some(s)
}

// ---------------------------------------------------------------------------------------------
// the visuals
// ---------------------------------------------------------------------------------------------

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

/// A visual and what is done to it, each command given its page and name.
#[derive(Clone, Debug)]
struct Shown {
    kind: &'static str,
    fields: Vec<(&'static str, String)>,
    then: Vec<(&'static str, Value)>,
}

fn random_visual(r: &mut Rng) -> Shown {
    const DIMS: &[&str] = &["Sales[Region]", "Sales[Kind]", "Sales[Unit]", "Dates[Month]"];
    let mut dims = DIMS.to_vec();
    let mut dim = |r: &mut Rng| dims.remove(r.below(dims.len())).to_string();
    let m = |r: &mut Rng| format!("[{}]", r.pick(MEASURES).0);
    let mut fields: Vec<(&'static str, String)> = Vec::new();
    let mut then: Vec<(&'static str, Value)> = Vec::new();
    let kind = match r.below(10) {
        0..=2 => {
            for _ in 0..1 + r.below(2) {
                fields.push(("Values", dim(r)));
            }
            for _ in 0..1 + r.below(3) {
                fields.push(("Values", m(r)));
            }
            "tableEx"
        }
        3..=5 => {
            for _ in 0..1 + r.below(2) {
                fields.push(("Rows", dim(r)));
            }
            for _ in 0..r.below(2) {
                fields.push(("Columns", dim(r)));
            }
            for _ in 0..1 + r.below(2) {
                fields.push(("Values", m(r)));
            }
            if fields.iter().filter(|f| f.0 == "Rows").count() > 1 {
                then.push(("visual.expand", json!({"role": "Rows", "all": true})));
            }
            "pivotTable"
        }
        6 => {
            fields.push(("Values", m(r)));
            "card"
        }
        _ => {
            fields.push(("Category", dim(r)));
            match r.below(3) {
                0 => fields.push(("Series", dim(r))),
                // (the well of the small multiples)
                1 => fields.push(("Rows", dim(r))),
                _ => {}
            }
            fields.push(("Y", m(r)));
            if r.chance(40) {
                fields.push(("Tooltips", m(r)));
            }
            r.pick(&["clusteredColumnChart", "lineChart", "barChart"])
        }
    };
    let mut seen = Vec::new();
    fields.retain(|(_, f)| {
        !seen.contains(f) && {
            seen.push(f.clone());
            true
        }
    });
    // field parameters in place of a value and of a grouping column, with some fields chosen
    if r.chance(25) {
        if kind == "tableEx" && r.chance(30) {
            fields = vec![
                ("Values", "Sales[Kind]".into()),
                ("Values", "Choice[Choice]".into()),
            ];
        } else {
            let at = fields.iter().position(|f| f.1.starts_with('[')).unwrap();
            fields[at].1 = "Value[Value]".into();
            fields.truncate(at + 1);
            if kind != "card" && r.chance(50) {
                fields.retain(|f| !matches!(f.1.as_str(), "Sales[Region]" | "Dates[Month]"));
                if !fields
                    .iter()
                    .any(|f| f.0 == "Category" || f.0 == "Rows" && kind == "pivotTable")
                {
                    let role = if kind == "tableEx" {
                        "Values"
                    } else if kind == "pivotTable" {
                        "Rows"
                    } else {
                        "Category"
                    };
                    fields.insert(0, (role, "Axis[Axis]".into()));
                }
            }
            let chosen = match r.below(3) {
                0 => vec!["Share"],
                1 => vec!["Lines", "Units"],
                _ => vec!["Units", "Share", "Lines"],
            };
            then.push(("visual.filter", json!({"field": "Value[Value]", "in": chosen})));
        }
        then.retain(|t| t.0 == "visual.filter");
    }
    let value = fields
        .iter()
        .rev()
        .find(|f| f.1.starts_with('['))
        .map(|f| f.1.clone());
    let own = fields
        .iter()
        .any(|f| ["Choice", "Value", "Axis"].iter().any(|p| f.1.starts_with(p)));
    if let Some(value) = value.filter(|_| !own && kind != "card") {
        if r.chance(50) {
            then.push((
                "visual.set_sort",
                json!({"field": value, "direction": r.pick(&["asc", "desc"])}),
            ));
        }
        match r.below(5) {
            0 => then.push((
                "visual.filter",
                json!({"field": fields[0].1, "top": 2, "by": m(r), "direction": r.pick(&["top", "bottom"])}),
            )),
            1 => then.push(("visual.filter", json!({"field": m(r), "op": ">", "value": 20}))),
            2 => then.push(("visual.filter", json!({"field": "Sales[Kind]", "in": ["A", "C"]}))),
            _ => {}
        }
        if kind == "tableEx" || kind == "pivotTable" {
            if r.chance(35) {
                then.push((
                    "visual.conditional",
                    json!({"target": "background", "series": value, "apply_to": "values_and_totals",
                           "rule": {"rules": {"field": m(r), "cases": [{"op": ">", "value": 50, "color": "#ff0000"}], "else": "#00ff00"}}}),
                ));
            }
            if r.chance(35) {
                then.push((
                    "visual.calculation.add",
                    json!({"name": "Running", "expression": format!("RUNNINGSUM({value}) + 1")}),
                ));
            }
        }
    }
    Shown { kind, fields, then }
}

/// Everything `v` shows: its data, its texts, its tooltips, its CSV file.
fn shows(s: &mut Session, v: &Shown, picks: Option<(&Groups, &[Pick])>, dir: &std::path::Path) -> Value {
    let on = page(s);
    let fields: Vec<Value> = v
        .fields
        .iter()
        .map(|(role, field)| json!({"role": role, "field": field}))
        .collect();
    let p = json!({"page": on, "visual_type": v.kind, "x": 0, "y": 0, "width": 1000, "height": 640, "fields": fields});
    let name = run(s, "visual.add", p)["visual"].as_str().unwrap().to_string();
    if v.kind == "keyDriversVisual" {
        run(
            s,
            "view.interact",
            json!({"action": "key_influencers", "mode": "estimate"}),
        );
    }
    if v.kind == "decompositionTreeVisual" {
        // (every level open)
        let level = |(_, f): &(&str, String)| json!({"queryRefs": [f.replace('[', ".").replace(']', "")], "isPinned": true});
        let levels: Vec<Value> = v
            .fields
            .iter()
            .filter(|f| f.0 == "ExplainBy")
            .map(level)
            .collect();
        let open = json!([{"roles": ["ExplainBy"], "levels": levels, "root": {}}]);
        let visuals = &mut s.report.as_mut().unwrap().pages[0].visuals;
        let visual = visuals.iter_mut().find(|x| x.name == name).unwrap();
        visual.visual_extra.insert("expansionStates".into(), open);
    }
    for (id, p) in &v.then {
        let mut p = p.clone();
        p["page"] = json!(on);
        p["visual"] = json!(name);
        run(s, id, p);
    }
    if let Some((g, picks)) = picks {
        for (x, p) in g.list.iter().zip(picks) {
            let list = match p {
                Pick::None => continue,
                Pick::One(i) => vec![NAMES[*i]],
                Pick::Several(l) if l.is_empty() => vec!["nothing"],
                Pick::Several(l) => l.iter().map(|i| NAMES[*i]).collect(),
            };
            run(
                s,
                "page.filter",
                json!({"page": on, "field": format!("{}[Item]", x.name), "in": list}),
            );
        }
    }
    let snap = s.snapshot();
    let mut data = snap["report"]["pages"][0]["visuals"][0]["data"].clone();
    let mut visual = snap["report"]["pages"][0]["visuals"][0].clone();
    if let Some(o) = visual.as_object_mut() {
        for k in ["data", "name", "id", "filters", "filters_applied"] {
            o.remove(k);
        }
    }
    let rendered = run(
        s,
        "report.render",
        json!({"page": 0, "system_fonts": false, "text_dump": true}),
    );
    let texts: Vec<String> = rendered["pages"][0]["texts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["t"].as_str().unwrap().to_string())
        .collect();
    let fonts = bicraft_render::FontBook::bundled_only();
    let assets = std::collections::HashMap::<String, Vec<u8>>::new();
    let opts = bicraft_render::RenderOptions {
        hits: true,
        raw: true,
        ..Default::default()
    };
    let tips: Vec<String> = bicraft_render::render_page(&snap, 0, &assets, &fonts, &opts)
        .unwrap()
        .hits
        .iter()
        .flat_map(|h| h.tip.iter().map(|(a, b)| format!("{a}: {b}")))
        .collect();
    let out = dir.join("out.csv");
    let csv = s
        .execute(
            "visual.export_data",
            &json!({"visual": name, "out": out.display().to_string()}),
        )
        .map(|_| std::fs::read_to_string(&out).unwrap())
        .unwrap_or_else(|e| format!("refused: {}", e.replace(&name, "it")));
    let on = page(s);
    run(s, "visual.remove", json!({"page": on, "visual": name}));
    run(s, "page.clear_filters", json!({"page": on}));
    if let Some(o) = data.as_object_mut() {
        // (the filters on the groups are the difference asked for)
        o.remove("filters_applied");
        inline_formats(o);
    }
    json!({"data": data, "visual": visual, "svg": rendered["pages"][0]["svg"], "texts": texts, "tips": tips, "csv": csv})
}

/// The formats' texts in place of their numbers, whichever order they were met in.
fn inline_formats(o: &mut serde_json::Map<String, Value>) {
    let Some(f) = o.remove("formats") else { return };
    let mut f = f;
    let Some(texts) = f
        .get("texts")
        .or(f.get("strings"))
        .and_then(Value::as_array)
        .cloned()
    else {
        o.insert("formats".into(), f);
        return;
    };
    fn put(v: &mut Value, texts: &[Value]) {
        match v {
            Value::Number(n) => {
                if let Some(t) = n.as_u64().and_then(|i| texts.get(i as usize)) {
                    *v = t.clone();
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| put(x, texts)),
            Value::Object(o) => o.values_mut().for_each(|x| put(x, texts)),
            _ => {}
        }
    }
    if let Some(f) = f.as_object_mut() {
        f.remove("texts");
        f.remove("strings");
    }
    put(&mut f, &texts);
    o.insert("formats".into(), f);
}

/// Whether two answers are the same but for the last digits of their numbers; the first place
/// they are not.
fn unlike(a: &Value, b: &Value, at: &str) -> Option<String> {
    let differ = || Some(format!("{at}: want {b}\n    got {a}"));
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64()?, y.as_f64()?);
            ((x - y).abs() > 1e-9 * (1.0 + x.abs().max(y.abs()))).then(differ)?
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return differ();
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (x, y))| unlike(x, y, &format!("{at}[{i}]")))
        }
        (Value::Object(x), Value::Object(y)) => {
            let keys: std::collections::BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            keys.into_iter().find_map(|k| {
                unlike(
                    x.get(k).unwrap_or(&Value::Null),
                    y.get(k).unwrap_or(&Value::Null),
                    &format!("{at}.{k}"),
                )
            })
        }
        _ => (a != b).then(differ)?,
    }
}

fn var(name: &str, or: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(or)
}

fn random_pick(r: &mut Rng, g: &Group) -> Pick {
    match r.below(10) {
        0..=2 => Pick::None,
        3..=7 => Pick::One(r.below(g.items.len())),
        8 => Pick::Several(Vec::new()),
        _ => Pick::Several(vec![0, 1 + r.below(g.items.len() - 1)]),
    }
}

/// Items drawn in each group, and the model without groups they make; drawn again where one is within itself without end.
fn picked(r: &mut Rng, g: &Groups, seed: u64) -> (Vec<Pick>, Session) {
    (0..40)
        .find_map(|_| {
            let picks: Vec<Pick> = g.list.iter().map(|x| random_pick(r, x)).collect();
            let made = plain(g, &picks, &picks, seed)?;
            Some((picks, made))
        })
        .expect("every choice of items is without end")
}

const PER_MODEL: u64 = 5;

/// A table or a matrix with a sparkline, a decomposition tree, or key influencers.
fn random_other(r: &mut Rng) -> Shown {
    let m = |r: &mut Rng| format!("[{}]", r.pick(MEASURES).0);
    let mut dims = vec!["Sales[Region]", "Sales[Kind]", "Sales[Unit]"];
    let mut dim = |r: &mut Rng| dims.remove(r.below(dims.len())).to_string();
    let mut then: Vec<(&'static str, Value)> = Vec::new();
    let (kind, fields) = match r.below(4) {
        0 | 1 => {
            let kind = r.pick(&["tableEx", "pivotTable"]);
            let of = if kind == "tableEx" { "Values" } else { "Rows" };
            let mut lines = vec![m(r), m(r)];
            lines.dedup();
            for y in lines.iter().take(1 + r.below(2)) {
                then.push(("visual.add_sparkline", json!({"y": y, "x": "Dates[Month]"})));
            }
            (kind, vec![(of, dim(r)), ("Values", m(r))])
        }
        2 => {
            let mut fields = vec![("Analyze", m(r)), ("ExplainBy", dim(r))];
            if r.chance(60) {
                fields.push(("ExplainBy", dim(r)));
            }
            ("decompositionTreeVisual", fields)
        }
        _ => {
            let fields = vec![
                ("Target", m(r)),
                ("ExplainBy", dim(r)),
                ("ExplainBy", dim(r)),
                ("Details", "Dates[Month]".into()),
            ];
            ("keyDriversVisual", fields)
        }
    };
    if r.chance(30) {
        then.push(("visual.filter", json!({"field": "Sales[Kind]", "in": ["A", "C"]})));
    }
    Shown { kind, fields, then }
}

/// A visual under any selection of the groups shows what it shows over the measures rewritten.
#[test]
fn a_visual_under_calculation_groups_is_the_one_of_the_measures_rewritten() {
    compare_visuals(var("BICRAFT_FUZZ_SEED", 0xCA1C_0001), random_visual);
}

/// The same of the lines in the cells, of the trees and of the influencers, whose questions are their own.
#[test]
fn sparklines_trees_and_influencers_under_calculation_groups_are_those_of_the_measures_rewritten() {
    compare_visuals(var("BICRAFT_FUZZ_SEED", 0xCA1C_7001), random_other);
}

fn compare_visuals(start: u64, drawn: fn(&mut Rng) -> Shown) {
    let cases = var("BICRAFT_FUZZ_CASES", 40);
    let dir = crate::tempdir::TempDir::new("calc-groups-same");
    let mut failures = Vec::new();
    let mut seen = BTreeMap::<String, u64>::new();
    for k in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(k);
        let mut r = Rng(seed);
        let g = random_groups(&mut r);
        let mut with = grouped(&g, seed);
        let (picks, mut without) = picked(&mut r, &g, seed);
        for _ in 0..PER_MODEL {
            let v = drawn(&mut r);
            let got = shows(&mut with, &v, Some((&g, &picks)), dir.path());
            let want = shows(&mut without, &v, None, dir.path());
            // (key influencers have an answer of their own)
            let own = &want["visual"]["key_influencers"]["estimate"]["status"];
            let status = own.as_str().or(want["data"]["status"].as_str());
            let status = status.unwrap_or("none").to_string();
            *seen.entry(status).or_default() += 1;
            if let Some(why) = unlike(&got, &want, "") {
                let cut: String = why.chars().take(700).collect();
                let groups: Vec<String> = g.list.iter().map(|x| format!("{x:?}")).collect();
                failures.push(format!(
                    "seed {seed:#x} {v:?}\n  {picks:?}, visual {}\n  {}\n  {cut}",
                    g.visual,
                    groups.join("\n  ")
                ));
            }
        }
        if failures.len() >= 6 {
            break;
        }
    }
    println!("{seen:?}");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    assert!(seen.get("ok").copied().unwrap_or(0) * 10 >= cases * 9, "{seen:?}");
}

/// The rows of a query's result, each a list in the order of its columns.
fn listed(result: &Value) -> Value {
    let columns = result["columns"].as_array().unwrap();
    let row = |r: &Value| -> Value {
        columns
            .iter()
            .map(|c| r[c["name"].as_str().unwrap()].clone())
            .collect()
    };
    result["rows"].as_array().unwrap().iter().map(row).collect()
}

/// The rows of `data` by their grouping values, those of `at` alone.
fn by_key(rows: &Value, at: &[usize]) -> BTreeMap<String, Vec<Value>> {
    let mut out = BTreeMap::new();
    for row in rows.as_array().into_iter().flatten() {
        let row = row.as_array().unwrap();
        let key: Vec<String> = at.iter().map(|i| row[*i].to_string()).collect();
        let values: Vec<Value> = row
            .iter()
            .enumerate()
            .filter(|(i, _)| *i >= 2)
            .map(|(_, v)| v.clone())
            .collect();
        if values.iter().any(|v| !v.is_null()) {
            let before = out.insert(key.join("|"), values);
            assert!(before.is_none(), "{key:?} twice in {rows}");
        }
    }
    out
}

/// Items on the columns or rows of a matrix, in a table, in a legend, on small multiples: each
/// shows the measures its item rewrites, and the totals those that several items, or none, do.
#[test]
fn each_item_grouped_by_shows_its_own_measures() {
    let cases = var("BICRAFT_FUZZ_CASES", 40) / 4;
    let start = var("BICRAFT_FUZZ_SEED", 0xCA1C_8001);
    let (mut failures, mut compared) = (Vec::new(), 0u64);
    for k in 0..cases {
        let seed = start.wrapping_add(k);
        let mut r = Rng(seed);
        let g = random_groups(&mut r);
        let mut with = grouped(&g, seed);
        // the items kept by a filter: all of them, or two
        let kept: Vec<usize> = if r.chance(50) {
            (0..NAMES.len()).collect()
        } else {
            vec![1, 3]
        };
        let filtered = kept.len() < NAMES.len();
        let mut others: Vec<Pick> = g.list.iter().map(|x| random_pick(&mut r, x)).collect();
        let dim = r.pick(&["Sales[Region]", "Sales[Kind]", "Dates[Month]"]);
        let (a, b) = (r.below(MEASURES.len()), r.below(MEASURES.len() - 1));
        let b = if b >= a { b + 1 } else { b };
        let measures = [format!("[{}]", MEASURES[a].0), format!("[{}]", MEASURES[b].0)];
        // rows of the matrix of `picks`, without the group: its cells and its total
        let cells = |picks: &[Pick], around: &[Pick]| -> Option<(BTreeMap<String, Vec<Value>>, Value)> {
            let mut s = plain(&g, picks, around, seed)?;
            let q: Vec<String> = measures.iter().map(|m| format!("\"{m}\", {m}")).collect();
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS({dim}, \"none\", BLANK(), {})\nEVALUATE SUMMARIZECOLUMNS({})",
                q.join(", "),
                q.join(", ")
            );
            let out = run(&mut s, "dax.evaluate", json!({"query": q}));
            Some((
                by_key(&listed(&out["results"][0]), &[0]),
                // (no row where every measure is blank)
                match &listed(&out["results"][1])[0] {
                    Value::Null => json!([null, null]),
                    row => row.clone(),
                },
            ))
        };
        let mut want = BTreeMap::new();
        let mut totals = BTreeMap::new();
        others[0] = if filtered {
            Pick::Several(kept.clone())
        } else {
            Pick::None
        };
        let mut each = Vec::new();
        for i in &kept {
            let mut picks = others.clone();
            picks[0] = Pick::One(*i);
            each.push((NAMES[*i], cells(&picks, &others)));
        }
        let Some((across, grand)) = cells(&others, &others) else {
            continue;
        };
        if each.iter().any(|(_, c)| c.is_none()) {
            continue;
        }
        compared += 1;
        for (name, (rows, total)) in each.into_iter().filter_map(|(n, c)| Some((n, c?))) {
            for (key, v) in rows {
                want.insert(format!("{key}|\"{name}\""), v);
            }
            totals.insert(format!("\"{name}\""), total);
        }
        for (kind, roles) in [
            ("tableEx", ["Values", "Values", "Values"]),
            ("pivotTable", ["Rows", "Columns", "Values"]),
            ("clusteredColumnChart", ["Category", "Series", "Y"]),
            ("lineChart", ["Category", "Rows", "Y"]),
        ] {
            // (a chart split by a legend takes one value)
            let n = if roles[1] == "Series" { 1 } else { 2 };
            let on = page(&with);
            let mut fields = vec![
                json!({"role": roles[0], "field": dim}),
                json!({"role": roles[1], "field": "G[Item]"}),
            ];
            fields.extend(
                measures
                    .iter()
                    .take(n)
                    .map(|m| json!({"role": roles[2], "field": m})),
            );
            let v = run(
                &mut with,
                "visual.add",
                json!({"page": on, "visual_type": kind, "x": 0, "y": 0, "width": 1000, "height": 640, "fields": fields}),
            )["visual"].clone();
            for (x, p) in g.list.iter().zip(&others) {
                let list: Vec<&str> = match p {
                    Pick::None => continue,
                    Pick::One(i) => vec![NAMES[*i]],
                    Pick::Several(l) if l.is_empty() => vec!["nothing"],
                    Pick::Several(l) => l.iter().map(|i| NAMES[*i]).collect(),
                };
                run(
                    &mut with,
                    "page.filter",
                    json!({"page": on, "field": format!("{}[Item]", x.name), "in": list}),
                );
            }
            let data = with.snapshot()["report"]["pages"][0]["visuals"][0]["data"].clone();
            run(&mut with, "visual.remove", json!({"page": on, "visual": v}));
            run(&mut with, "page.clear_filters", json!({"page": on}));
            let cut = |m: &BTreeMap<String, Vec<Value>>| -> Value {
                let of = |v: &Vec<Value>| v[..n].to_vec();
                json!(
                    m.iter()
                        .map(|(k, v)| (k.clone(), of(v)))
                        .filter(|(_, v)| v.iter().any(|x| !x.is_null()))
                        .collect::<BTreeMap<_, _>>()
                )
            };
            let mut unlikes = vec![unlike(
                &cut(&by_key(&data["rows"], &[0, 1])),
                &cut(&want),
                "cells",
            )];
            let values = |row: &Value| json!(row.as_array().map(|r| r[r.len() - n..].to_vec()));
            if kind == "tableEx" {
                unlikes.push(unlike(&values(&data["totals"]), &grand, "total"));
            }
            if kind == "pivotTable" {
                let level = |rows: u64, columns: u64| {
                    let mut l = data["subtotals"].as_array().into_iter().flatten();
                    l.find(|l| l["rows"] == rows && l["columns"] == columns)
                        .map(|l| l["data"].clone())
                        .unwrap_or(json!([]))
                };
                unlikes.push(unlike(
                    &cut(&by_key(&level(1, 0), &[0])),
                    &cut(&across),
                    "row totals",
                ));
                let by_item: BTreeMap<String, Vec<Value>> = totals
                    .iter()
                    .map(|(k, v)| (k.clone(), v.as_array().unwrap().clone()))
                    .collect();
                unlikes.push(unlike(
                    &cut(&by_key(&level(0, 1), &[1])),
                    &cut(&by_item),
                    "column totals",
                ));
                unlikes.push(unlike(&values(&level(0, 0)[0]), &grand, "grand total"));
                // the items follow their ordinals
                let mut order: Vec<usize> = Vec::new();
                for row in data["rows"].as_array().unwrap() {
                    if row[0] == data["rows"][0][0] {
                        order.push(NAMES.iter().position(|n| row[1] == *n).unwrap_or(99));
                    }
                }
                if !order.is_sorted() {
                    unlikes.push(Some(format!("order {order:?}")));
                }
            }
            if data["status"] != "ok" {
                unlikes.push(Some(data["reason"].to_string()));
            }
            for why in unlikes.into_iter().flatten() {
                let cut: String = why.chars().take(700).collect();
                let groups: Vec<String> = g.list.iter().map(|x| format!("{x:?}")).collect();
                failures.push(format!(
                    "seed {seed:#x} {kind} {dim} {measures:?} {others:?}, visual {}\n  {}\n  {cut}\n {data}",
                    g.visual,
                    groups.join("\n  ")
                ));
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
    assert!(compared * 2 >= cases, "{compared} of {cases}");
}

/// Queries: groups selected by `CALCULATE`, under iterators, in filters and in `TOPN`.
#[test]
fn a_query_under_calculation_groups_is_the_one_of_the_measures_rewritten() {
    let cases = var("BICRAFT_FUZZ_CASES", 40);
    let start = var("BICRAFT_FUZZ_SEED", 0xCA1C_F001);
    let mut failures = Vec::new();
    let mut answered = 0u64;
    for k in 0..cases.div_ceil(PER_MODEL) {
        let seed = start.wrapping_add(k);
        let mut r = Rng(seed);
        let g = random_groups(&mut r);
        let mut with = grouped(&g, seed);
        for _ in 0..PER_MODEL {
            let dim = r.pick(&["Sales[Region]", "Sales[Kind]", "Dates[Month]"]);
            let (m, o) = (r.pick(MEASURES).0, r.pick(MEASURES).0);
            let q = match r.below(8) {
                0 => format!("SUMMARIZECOLUMNS({dim}, \"a\", [{m}], \"b\", [{o}])"),
                1 => format!("ADDCOLUMNS(VALUES({dim}), \"a\", [{m}], \"b\", [{o}] + 1)"),
                2 => format!("FILTER(ADDCOLUMNS(VALUES({dim}), \"a\", [{m}]), [{o}] > 30)"),
                3 => format!("ADDCOLUMNS(TOPN(2, VALUES({dim}), [{m}]), \"a\", [{o}])"),
                4 => format!("ROW(\"a\", SUMX(VALUES({dim}), [{m}]), \"b\", MAXX(Sales, [{o}]))"),
                // (a row around both: `ALLSELECTED` has nothing to go back to otherwise)
                5 => format!(
                    "ADDCOLUMNS(VALUES(Sales[Unit]), \"a\", CALCULATE([{m}], FILTER(VALUES({dim}), [{o}] > 30)))"
                ),
                6 => format!(
                    "ADDCOLUMNS(VALUES({dim}), \"a\", RANKX(ALL({dim}), [{m}]), \"b\", CALCULATE([{m}], ALL({dim})))"
                ),
                _ => format!(
                    "SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL({dim}, \"t\"), TREATAS({{\"A\", \"B\"}}, Sales[Kind]), \"a\", [{m}], \"b\", [{o}])"
                ),
            };
            let (picks, mut without) = picked(&mut r, &g, seed);
            let selected: Vec<String> = g
                .list
                .iter()
                .zip(&picks)
                .filter_map(|(x, p)| {
                    let c = format!("{}[Item]", x.name);
                    Some(match p {
                        Pick::None => return None,
                        Pick::One(i) if i % 2 == 0 => format!("TREATAS({{\"{}\"}}, {c})", NAMES[*i]),
                        Pick::One(i) => format!("{c} = \"{}\"", NAMES[*i]),
                        Pick::Several(l) if l.is_empty() => format!("{c} = \"nothing\""),
                        Pick::Several(l) => {
                            let l: Vec<String> = l.iter().map(|i| format!("\"{}\"", NAMES[*i])).collect();
                            format!("{c} IN {{{}}}", l.join(", "))
                        }
                    })
                })
                .collect();
            let under = |sel: &[String]| match sel {
                [] => format!("EVALUATE {q}"),
                l => format!("EVALUATE CALCULATETABLE({q}, {})", l.join(", ")),
            };
            let ask = |s: &mut Session, q: String| {
                s.execute("dax.evaluate", &json!({"query": q}))
                    .map(|v| {
                        let mut rows = listed(&v["results"][0]).as_array().unwrap().clone();
                        rows.sort_by_key(|r| r[0].to_string());
                        json!(rows)
                    })
                    .unwrap_or_else(|e| json!({"error": e}))
            };
            let got = ask(&mut with, under(&selected));
            let want = ask(&mut without, under(&[]));
            answered += u64::from(want.is_array());
            if let Some(why) = unlike(&got, &want, "") {
                let cut: String = why.chars().take(700).collect();
                let groups: Vec<String> = g.list.iter().map(|x| format!("{x:?}")).collect();
                failures.push(format!(
                    "seed {seed:#x} {} visual {}\n  {}\n  {cut}",
                    under(&selected),
                    g.visual,
                    groups.join("\n  ")
                ));
            }
        }
        if failures.len() >= 6 {
            break;
        }
    }
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n\n")
    );
    assert!(answered * 10 >= cases * 9, "{answered} of {cases}");
}

/// The items, and the values of any column sorted by another, are drawn in that order: rows,
/// headers, axis, legend, small multiples and slicer.
#[test]
fn items_are_drawn_in_the_order_of_their_ordinals() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Order"}));
    let csv = "Region,Size,Rank,Amount\nN,Zero,1,5\nS,One,2,7\nE,Two,3,9\nN,Three,4,5\nN,Four,5,5\n";
    run(&mut s, "table.import", json!({"name": "Sales", "csv": csv}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "CA", "expression": "SUM(Sales[Amount])"}),
    );
    run(
        &mut s,
        "calculation_group.add",
        json!({"name": "G", "column": "Item"}),
    );
    for n in NAMES {
        run(
            &mut s,
            "calculation_item.add",
            json!({"group": "G", "name": n, "expression": "SELECTEDMEASURE() + 1"}),
        );
    }
    run(
        &mut s,
        "column.set",
        json!({"table": "Sales", "name": "Size", "sort_by_column": "Rank"}),
    );
    run(&mut s, "report.new", json!({}));
    let on = page(&s);
    let mut unordered = Vec::new();
    for f in ["G[Item]", "Sales[Size]"] {
        for (kind, roles) in [
            ("tableEx", vec![("Values", f), ("Values", "[CA]")]),
            (
                "pivotTable",
                vec![("Rows", "Sales[Region]"), ("Columns", f), ("Values", "[CA]")],
            ),
            ("pivotTable", vec![("Rows", f), ("Values", "[CA]")]),
            ("lineChart", vec![("Category", f), ("Y", "[CA]")]),
            (
                "lineChart",
                vec![("Category", "Sales[Region]"), ("Series", f), ("Y", "[CA]")],
            ),
            (
                "lineChart",
                vec![("Category", "Sales[Region]"), ("Rows", f), ("Y", "[CA]")],
            ),
            ("slicer", vec![("Values", f)]),
        ] {
            let fields: Vec<Value> = roles
                .iter()
                .map(|(r, f)| json!({"role": r, "field": f}))
                .collect();
            let p = json!({"page": on, "visual_type": kind, "x": 0, "y": 0, "width": 1000, "height": 600, "fields": fields});
            let v = run(&mut s, "visual.add", p)["visual"].clone();
            let r = run(
                &mut s,
                "report.render",
                json!({"page": 0, "system_fonts": false, "text_dump": true}),
            );
            let drawn: Vec<&str> = r["pages"][0]["texts"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|t| t["t"].as_str().filter(|t| NAMES.contains(t)))
                .collect();
            if drawn != NAMES {
                unordered.push(format!("{kind} {roles:?}: {drawn:?}"));
            }
            run(&mut s, "visual.remove", json!({"page": on, "visual": v}));
        }
    }
    assert!(unordered.is_empty(), "{unordered:#?}");
}

/// An expression and an item that select each other end in an error, not in a crash.
#[test]
fn selections_that_call_each_other_end() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Loop"}));
    run(&mut s, "table.import", json!({"name": "T", "csv": "A\n1\n2\n"}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "M", "expression": "SUM(T[A])"}),
    );
    run(
        &mut s,
        "calculation_group.add",
        json!({"name": "G", "column": "Item"}),
    );
    run(
        &mut s,
        "calculation_item.add",
        json!({"group": "G", "name": "I", "expression": "CALCULATE(SELECTEDMEASURE(), REMOVEFILTERS(G))"}),
    );
    run(
        &mut s,
        "calculation_group.set",
        json!({"name": "G", "no_selection_expression": "CALCULATE(SELECTEDMEASURE(), G[Item] = \"I\")"}),
    );
    let e = s
        .execute("dax.evaluate", &json!({"query": "EVALUATE ROW(\"v\", [M])"}))
        .unwrap_err();
    assert!(e.contains("is applied within itself"), "{e}");
}
