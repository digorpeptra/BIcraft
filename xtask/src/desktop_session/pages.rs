//! The report pages of the Desktop session and what is to be looked at on them: each look has its
//! choices, the one BIcraft draws and what each would mean.
//! Role: create report (oracle)

use serde_json::{Value, json};

use super::Needed;
use crate::oracles::{Cmds, merged, stable_name};

/// One thing to look at, answered by a letter.
pub struct Look {
    pub id: &'static str,
    pub needed: Needed,
    pub what: &'static str,
    /// The first is what BIcraft shows.
    pub choices: &'static [(char, &'static str, &'static str)],
}

/// The page a look is on, its title there and how the visual is made.
struct Visual {
    page: &'static str,
    title: &'static str,
    ty: &'static str,
    /// Column and row in a page of 4 by 2 visuals, and columns taken.
    at: (i64, i64, i64),
    fields: &'static [(&'static str, &'static str)],
    more: Vec<(&'static str, Value)>,
}

pub const BLANKS: &str = "Blank members";
pub const FILTERS: &str = "Filters and errors";
pub const ROLE: &str = "Under a role";
pub const OWN: &str = "Own visuals";

const OK: (char, &str, &str) = ('A', "yes", "as expected");
const NO: (char, &str, &str) = (
    'B',
    "no",
    "a fault to correct before the release: note what is seen",
);

/// What is looked at, in the order of the sitting.
pub fn looks() -> Vec<Look> {
    use Needed::{Good, Release};
    let look = |id, needed, what, choices| Look {
        id,
        needed,
        what,
        choices,
    };
    vec![
        look(
            "open-1",
            Release,
            "File 1 opens without a message, and its table visuals have values before any refresh (G950: the cache of a project)",
            &[OK, NO],
        ),
        look(
            "G742-V1",
            Release,
            "Page Blank members, V1: a row without a month, with 2",
            &[
                ('A', "yes", "as BIcraft: the inactive relationship gives the row"),
                ('B', "no", "the visual leaves the row out"),
            ],
        ),
        look(
            "G742-V2",
            Release,
            "V2: a row without a month, the measure always having a value",
            &[
                ('A', "yes", "as BIcraft"),
                (
                    'B',
                    "no",
                    "a member of an inactive relationship is not listed for itself",
                ),
            ],
        ),
        look(
            "G742-V3",
            Release,
            "V3, the slicer: an item (Blank)",
            &[
                ('A', "yes", "as BIcraft"),
                ('B', "no", "the slicer does not list it: undo it there"),
            ],
        ),
        look(
            "G778-V4",
            Release,
            "V4: a blank grade is listed",
            &[
                ('A', "yes", "a table of columns alone lists it: undo G778"),
                ('B', "no", "as BIcraft"),
            ],
        ),
        look(
            "G355-V5",
            Good,
            "Page Filters and errors, V5 (months where Units is at most 4): how many months",
            &[
                ('A', "2", "a month without a sale is left out: undo G355"),
                ('B', "8 or more", "as BIcraft: a blank counts as 0"),
            ],
        ),
        look(
            "G355-V6",
            Good,
            "V6 (the same with Units shown): how many months",
            &[
                ('A', "2", "as BIcraft"),
                ('B', "8 or more", "a blank counts as 0: correct G355"),
            ],
        ),
        look(
            "G355-V7",
            Good,
            "V7 (months where Units is blank): how many months",
            &[
                ('A', "none", "a month without a value is left out: undo G355"),
                ('B', "6 or more", "as BIcraft"),
            ],
        ),
        look(
            "G597-V8",
            Good,
            "V8, whose total is past the largest amount",
            &[
                (
                    'A',
                    "an error on the whole visual",
                    "BIcraft shows the true total, with a note (G820)",
                ),
                (
                    'B',
                    "the two rows, without a total",
                    "BIcraft shows the true total, with a note (G820)",
                ),
                (
                    'C',
                    "the two rows and a total",
                    "as BIcraft, whose total is the true one (G820)",
                ),
            ],
        ),
        look(
            "G334-V9",
            Good,
            "V9 and V10: the longest bar has the same length in both",
            &[
                (
                    'A',
                    "no, V9's is longer",
                    "as BIcraft: the axis ends on a round number",
                ),
                ('B', "yes", "the axis ends where the data ends: correct G334"),
            ],
        ),
        look(
            "own",
            Good,
            "Page Own visuals: each one draws something",
            &[OK, ('B', "no", "note the titles of those that do not")],
        ),
        look(
            "refresh-1",
            Release,
            "Home, Refresh: ends without an error, the values unchanged",
            &[OK, NO],
        ),
        look(
            "open-2",
            Release,
            "File 2 opens without a message, its card and chart have values (G950)",
            &[OK, NO],
        ),
        look(
            "refresh-2",
            Release,
            "File 2 refreshed: ends without an error, the values unchanged",
            &[OK, NO],
        ),
        look(
            "publish-2",
            Good,
            "File 2 published to the service: opens there with the same values",
            &[OK, NO],
        ),
        look(
            "open-3",
            Release,
            "File 3 opens without a message; the card shows the same number twice (G50, G950)",
            &[OK, NO],
        ),
        look(
            "app-first",
            Release,
            "In BIcraft: file 2 opened, page 2 shown, closed, opened again: page 2 and its values are there at once (G936)",
            &[OK, NO],
        ),
    ]
}

fn visuals() -> Vec<Visual> {
    let table = |page, title, at, fields, more| Visual {
        page,
        title,
        ty: "tableEx",
        at,
        fields,
        more,
    };
    let bars = |title, at, fields| Visual {
        page: FILTERS,
        title,
        ty: "clusteredBarChart",
        at,
        fields,
        more: vec![("visual.format", json!({"data_labels": true, "legend": false}))],
    };
    let units = |op: &str, value: Value| {
        (
            "visual.filter",
            json!({"field": "[Units]", "op": op, "value": value}),
        )
    };
    vec![
        table(
            BLANKS,
            "V1",
            (0, 0, 1),
            &[("Values", "Cal[Month]"), ("Values", "[Left]")],
            vec![],
        ),
        table(
            BLANKS,
            "V2",
            (1, 0, 1),
            &[("Values", "Cal[Month]"), ("Values", "[Left or 0]")],
            vec![],
        ),
        Visual {
            page: BLANKS,
            title: "V3",
            ty: "slicer",
            at: (2, 0, 1),
            fields: &[("Values", "Cal[Month]")],
            more: vec![],
        },
        table(
            BLANKS,
            "V4",
            (3, 0, 1),
            &[("Values", "Info[Grade]")],
            vec![units(">", json!(2))],
        ),
        table(
            FILTERS,
            "V5",
            (0, 0, 1),
            &[("Values", "Cal[Month]")],
            vec![units("<=", json!(4))],
        ),
        table(
            FILTERS,
            "V6",
            (1, 0, 1),
            &[("Values", "Cal[Month]"), ("Values", "[Units]")],
            vec![units("<=", json!(4))],
        ),
        table(
            FILTERS,
            "V7",
            (2, 0, 1),
            &[("Values", "Cal[Month]")],
            vec![units("=", Value::Null)],
        ),
        table(
            FILTERS,
            "V8",
            (3, 0, 1),
            &[("Values", "Big[Id]"), ("Values", "[Too large]")],
            vec![],
        ),
        bars(
            "V9 Bars, 30,000 the longest",
            (0, 1, 2),
            &[("Category", "Bars[Item]"), ("Y", "[Even value]")],
        ),
        bars(
            "V10 Bars, 25,100 the longest",
            (2, 1, 2),
            &[("Category", "Bars[Item]"), ("Y", "[Uneven value]")],
        ),
        table(
            ROLE,
            "Answers",
            (0, 0, 4),
            &[("Values", "Ask[Id]"), ("Values", "[Answer]")],
            vec![],
        ),
    ]
}

/// BIcraft's own visuals, each with the fewest fields that draw it.
const OWN_VISUALS: &[(&str, &[(&str, &str)])] = &[
    (
        "bicraftSpec",
        &[("category", "Bars[Item]"), ("values", "[Even value]")],
    ),
    ("bicraftHistogram", &[("values", "Sales[Qty]")]),
    (
        "bicraftBullet",
        &[
            ("category", "Bars[Item]"),
            ("value", "[Uneven value]"),
            ("target", "[Even value]"),
        ],
    ),
    (
        "bicraftBoxPlot",
        &[
            ("category", "Prod[Cat]"),
            ("sample", "Sales[Day]"),
            ("value", "[Units]"),
        ],
    ),
    (
        "bicraftDumbbell",
        &[
            ("category", "Bars[Item]"),
            ("start", "[Uneven value]"),
            ("end", "[Even value]"),
        ],
    ),
    (
        "bicraftOrgChart",
        &[("id", "Bars[Item]"), ("parent", "Bars[Parent]")],
    ),
    (
        "bicraftVenn",
        &[("item", "Answers[Resp]"), ("set", "Answers[Channel]")],
    ),
    (
        "bicraftMarimekko",
        &[
            ("category", "Cat[Name]"),
            ("series", "Prod[Name]"),
            ("value", "[Units]"),
        ],
    ),
    (
        "bicraftCalendarHeatmap",
        &[("date", "Cal[Day]"), ("value", "[Units]")],
    ),
    (
        "bicraftSankey",
        &[
            ("source", "Prod[Cat]"),
            ("destination", "Prod[Name]"),
            ("weight", "[Units]"),
        ],
    ),
    (
        "bicraftScatterPlus",
        &[
            ("details", "Bars[Item]"),
            ("x", "[Even value]"),
            ("y", "[Uneven value]"),
        ],
    ),
    (
        "bicraftLineAreaPlus",
        &[("axis", "Cal[Month]"), ("value", "[Units]")],
    ),
    (
        "bicraftWaterfallPlus",
        &[("category", "Bars[Item]"), ("values", "[Even value]")],
    ),
    (
        "bicraftGaugeKpi",
        &[("value", "[Uneven value]"), ("target", "[Even value]")],
    ),
    ("bicraftCard", &[("values", "[Units]")]),
    ("bicraftListSlicer", &[("field", "Bars[Item]")]),
    (
        "bicraftMatrix",
        &[("Rows", "Bars[Item]"), ("Values", "[Even value]")],
    ),
    (
        "bicraftMap",
        &[("location", "Bars[Town]"), ("value", "[Even value]")],
    ),
    (
        "bicraftRing",
        &[("category", "Bars[Item]"), ("value", "[Even value]")],
    ),
];

/// The commands that make the report of the project.
pub fn questions() -> Cmds {
    let mut c = Cmds::default();
    pages(&mut c, &[BLANKS, FILTERS, ROLE, OWN]);
    let mut last = "";
    let mut n = 0;
    for v in visuals() {
        n = if v.page == last { n + 1 } else { 0 };
        last = v.page;
        add(&mut c, &v, n);
    }
    for (i, (ty, fields)) in (0i64..).zip(OWN_VISUALS) {
        c.c(
            "visual.add",
            json!({"page": OWN, "visual_type": ty, "x": 8 + i % 5 * 254, "y": 8 + i / 5 * 178, "width": 246,
                   "height": 170, "title": ty.trim_start_matches("bicraft"), "fields": crate::oracles::fields(fields)}),
        );
    }
    c
}

/// The report of the large file: a page the file opens on, and another to come back to.
pub fn large() -> Cmds {
    let mut c = Cmds::default();
    pages(&mut c, &["Totals", "By year"]);
    let by_year: &[(&str, &str)] = &[("Category", "Calendar[Year]"), ("Y", "[Codes]")];
    for (n, (page, title, ty, fields)) in [
        (
            "Totals",
            "Lines",
            "card",
            &[("Values", "[Lines]")] as &[(&str, &str)],
        ),
        (
            "Totals",
            "New customers",
            "card",
            &[("Values", "[New customers]")],
        ),
        ("By year", "Codes by year", "clusteredColumnChart", by_year),
    ]
    .into_iter()
    .enumerate()
    {
        let v = Visual {
            page,
            title,
            ty,
            at: (n as i64 % 2, 0, 1),
            fields: &[],
            more: vec![],
        };
        add_with(&mut c, &v, n, fields);
    }
    c
}

/// A blank report with these pages, each named after its title.
fn pages(c: &mut Cmds, titles: &[&str]) {
    c.c("report.new", json!({"pages": ["First"]}));
    for t in titles {
        c.c("page.add", json!({"display_name": t, "key": t}));
    }
    c.c("page.remove", json!({"page": "First"}));
}

fn add(c: &mut Cmds, v: &Visual, n: usize) {
    add_with(c, v, n, v.fields);
}

fn add_with(c: &mut Cmds, v: &Visual, n: usize, fields: &[(&str, &str)]) {
    let (col, row, wide) = v.at;
    let key = format!("v{n}");
    c.c(
        "visual.add",
        json!({"page": v.page, "visual_type": v.ty, "x": 16 + col * 312, "y": 16 + row * 352,
               "width": wide * 312 - 16, "height": 336, "title": v.title, "key": key,
               "fields": crate::oracles::fields(fields)}),
    );
    for (cmd, params) in &v.more {
        let name = stable_name(&format!("{}/{key}", stable_name(v.page)));
        c.c(
            cmd,
            merged(json!({"page": v.page, "visual": name}), params.clone()),
        );
    }
}
