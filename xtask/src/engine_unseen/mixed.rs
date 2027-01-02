//! Questions put together at random from what [`super::compose`] leaves out: medians and percentiles, tables behind
//! several rows, a second table of facts, a second relationship to a table, subtotals, lists of rows. They are drawn
//! over the views of a model, with words of their own, and come after the composed ones, which stay what they were.
//! [`text`] writes the DAX; the SQL is written from the same pieces by `mixed_sql.rs`.
//!
//! Role: create query (test)

use super::asks::{Field, Num, Reach, View};
use super::forms::{self, Slicer};
use super::models::Rng;

/// A value of the rows of a group; the numbers are places in the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece {
    Sum(usize),
    Rows,
    Mean(usize),
    Least(usize),
    Most(usize),
    Median(usize),
    /// So many hundredths.
    Percentile(usize, u8),
}

impl Piece {
    fn middle(self) -> bool {
        matches!(self, Piece::Median(_) | Piece::Percentile(..))
    }
}

/// A sum beside the others, over other rows than theirs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Second {
    /// The same facts, by another relationship: its columns.
    Way { from: String, to: String },
    /// The facts of the second view.
    Facts,
}

/// What a question is built around; the rest of it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Theme {
    Middle,
    Many,
    Way,
    Facts,
    Subtotals,
    Rows,
}

const THEMES: [Theme; 6] = [
    Theme::Middle,
    Theme::Many,
    Theme::Way,
    Theme::Facts,
    Theme::Subtotals,
    Theme::Rows,
];

#[derive(Debug, Clone, PartialEq)]
pub struct Mixed {
    /// What it groups by, or the columns of its list, an identifier first.
    pub by: Vec<Field>,
    pub values: Vec<Piece>,
    pub slicers: Vec<Slicer>,
    pub second: Option<Second>,
    /// With a total of each group of its first column, and of all.
    pub subtotals: bool,
    /// So many rows of the facts, the largest first value first; 0: groups.
    pub listed: u64,
}

/// Most groups before the first ones are kept.
const MOST_GROUPS: u64 = 100_000;

/// The questions of a model over its first facts: one around each theme it offers.
pub fn draw(kind: &str, views: &[View], seed: u64) -> Vec<Mixed> {
    let mut r = Rng::of(seed, &format!("{kind} mixed"));
    let Some(v) = views.first().filter(|v| !v.nums.is_empty()) else {
        return Vec::new();
    };
    let of = |t: &Theme| one(&mut r, v, *t);
    THEMES.iter().filter_map(of).collect()
}

fn pick(r: &mut Rng, of: &[Field]) -> Option<Field> {
    let at = usize::try_from(r.below(of.len().max(1) as u64)).unwrap_or(0);
    of.get(at).cloned()
}

fn one(r: &mut Rng, v: &View, theme: Theme) -> Option<Mixed> {
    let nums = v.nums.len() as u64;
    let num = |r: &mut Rng| usize::try_from(r.below(nums)).unwrap_or(0);
    let fields = |test: &dyn Fn(&Field) -> bool| -> Vec<Field> {
        let some = v.by.iter().filter(|f| f.distinct >= 2 && test(f));
        some.cloned().collect()
    };
    let months = v.days.as_ref().map(|d| vec![d.month.clone(), d.year.clone()]);
    let shared: Vec<Field> = v
        .other
        .iter()
        .flat_map(|o| &o.shared)
        .filter_map(|i| v.by.get(*i).cloned())
        .collect();
    // what the question may group and filter by, and what its first column has to be one of
    let (mut second, near) = (None, fields(&|f| f.reach != Reach::Many));
    let (first, all) = match theme {
        Theme::Many => (fields(&|f| f.reach == Reach::Many), near),
        Theme::Facts => {
            second = v.other.as_ref().map(|_| Second::Facts);
            (shared.clone(), shared)
        }
        Theme::Way => {
            let day = v
                .days
                .as_ref()
                .and_then(|d| Some((d.inactive.first()?, &d.date.name)));
            match (day, v.roles.first()) {
                (Some((from, to)), _) => {
                    let (from, to) = (from.clone(), to.clone());
                    second = Some(Second::Way { from, to });
                    (months.unwrap_or_default(), near)
                }
                (None, Some(role)) => {
                    let (from, to) = (role.from.clone(), role.to.clone());
                    second = Some(Second::Way { from, to });
                    (vec![role.by.clone()], near)
                }
                _ => return None,
            }
        }
        Theme::Middle | Theme::Subtotals | Theme::Rows => (near.clone(), near),
    };
    let listed = if theme == Theme::Rows {
        [20, 100, 502].get(usize::try_from(r.below(3)).ok()?).copied()?
    } else {
        0
    };
    let mut by = Vec::new();
    let mut groups = 1u64;
    if listed > 0 {
        // (equal numbers are settled by it)
        by.push(v.ids.iter().find(|f| f.unique)?.clone());
    } else {
        let f = pick(r, &first)?;
        groups = f.distinct;
        by.push(f);
    }
    let more = if theme == Theme::Subtotals { 1 } else { r.below(3) };
    for _ in 0..more {
        if let Some(f) = pick(r, &all)
            && by.iter().all(|b| b.name != f.name)
            && (listed > 0 || groups.saturating_mul(f.distinct) <= MOST_GROUPS)
        {
            groups = groups.saturating_mul(f.distinct);
            by.push(f);
        }
    }
    let mut values = Vec::new();
    if listed > 0 {
        values.push(Piece::Sum(num(r)));
    } else {
        for i in 0..1 + r.below(3) {
            let n = num(r);
            let piece = match r.below(6) {
                _ if i == 0 && theme == Theme::Middle => Piece::Median(n),
                0 => Piece::Sum(n),
                1 => Piece::Rows,
                2 => Piece::Mean(n),
                3 => Piece::Least(n),
                4 => Piece::Most(n),
                _ => Piece::Percentile(
                    n,
                    [10, 25, 75, 90].get(usize::try_from(r.below(4)).ok()?).copied()?,
                ),
            };
            if !values.contains(&piece) {
                values.push(piece);
            }
        }
    }
    let mut slicers: Vec<Slicer> = Vec::new();
    for _ in 0..r.below(3) {
        if let Some(f) = pick(r, &all)
            && by.iter().all(|b| b.name != f.name)
            && slicers.iter().all(|s| s.on.name != f.name)
        {
            slicers.extend(forms::slicer(r, &f));
        }
    }
    Some(Mixed {
        by,
        values,
        slicers,
        second,
        subtotals: theme == Theme::Subtotals,
        listed,
    })
}

/// What a question is made of, for the reader of a report.
pub fn pieces(q: &Mixed) -> Vec<&'static str> {
    let many = |f: &Field| f.reach == Reach::Many;
    let all = [
        (q.listed > 0, "rows listed"),
        (q.by.iter().any(many), "a table behind several rows"),
        (q.values.iter().any(|p| p.middle()), "median or percentile"),
        (
            matches!(q.second, Some(Second::Way { .. })),
            "a second relationship",
        ),
        (q.second == Some(Second::Facts), "a second table of facts"),
        (q.subtotals, "subtotals"),
        (q.by.len() == 1, "one column"),
        (q.by.len() == 2, "two columns"),
        (q.by.len() > 2, "three columns"),
        (!q.slicers.is_empty(), "filtered"),
    ];
    all.into_iter()
        .filter(|(is, _)| *is)
        .map(|(_, what)| what)
        .collect()
}

/// The DAX of a question over the view `v`.
pub fn text(q: &Mixed, v: &View) -> String {
    let fact = &v.fact;
    let none = Num::default();
    let num = |i: usize| v.nums.get(i).unwrap_or(&none);
    let names: Vec<&str> = q.by.iter().map(|f| f.name.as_str()).collect();
    let filters: Vec<String> = q.slicers.iter().map(forms::filter_text).collect();
    if q.listed > 0 {
        let column = |(i, f): (usize, &Field)| match f.reach {
            Reach::Near | Reach::Far => format!("\"g{i}\", RELATED({}), ", f.name),
            _ => format!("\"g{i}\", {}, ", f.name),
        };
        let columns: String = q.by.iter().enumerate().map(column).collect();
        let x = q.values.first().map_or("", |p| match p {
            Piece::Sum(n) => num(*n).column.as_str(),
            _ => "",
        });
        let rows = if filters.is_empty() {
            fact.clone()
        } else {
            format!("CALCULATETABLE({fact}, {})", filters.join(", "))
        };
        let order = [("[a0]".to_string(), "DESC"), ("[g0]".to_string(), "ASC")];
        return forms::first_rows(
            q.listed,
            &format!("SELECTCOLUMNS({rows}, {columns}\"a0\", {x})"),
            &order,
        );
    }
    let value = |p: &Piece| match p {
        Piece::Sum(n) => num(*n).sum(),
        Piece::Rows => format!("COUNTROWS({fact})"),
        Piece::Mean(n) => format!("AVERAGE({})", num(*n).column),
        Piece::Least(n) => format!("MIN({})", num(*n).column),
        Piece::Most(n) => format!("MAX({})", num(*n).column),
        Piece::Median(n) => format!("MEDIAN({})", num(*n).column),
        Piece::Percentile(n, p) => {
            format!("PERCENTILE.INC({}, {})", num(*n).column, f64::from(*p) / 100.0)
        }
    };
    let mut values: Vec<String> = q.values.iter().map(value).collect();
    values.extend(q.second.as_ref().map(|s| match s {
        Second::Way { from, to } => format!("CALCULATE({}, USERELATIONSHIP({from}, {to}))", num(0).sum()),
        Second::Facts => v.other.as_ref().map(|o| o.sum.clone()).unwrap_or_default(),
    }));
    let defined: String = filters
        .iter()
        .enumerate()
        .map(|(i, f)| format!("VAR __F{i} = {f} "))
        .collect();
    let define = if defined.is_empty() { "" } else { "DEFINE " };
    let mut order = Vec::new();
    let mut args: Vec<String> = Vec::new();
    for (i, n) in names.iter().enumerate() {
        if q.subtotals {
            order.push((format!("[T{i}]"), "DESC"));
        } else {
            args.push((*n).to_string());
        }
        order.push(((*n).to_string(), "ASC"));
    }
    if q.subtotals {
        let each = names.iter().enumerate().map(|(i, n)| format!("{n}, \"T{i}\""));
        args.push(format!(
            "ROLLUPADDISSUBTOTAL({})",
            each.collect::<Vec<_>>().join(", ")
        ));
    }
    args.extend((0..filters.len()).map(|i| format!("__F{i}")));
    args.extend(values.iter().enumerate().map(|(i, e)| format!("\"a{i}\", {e}")));
    let table = format!("SUMMARIZECOLUMNS({})", args.join(", "));
    format!("{define}{defined}{}", forms::first_rows(502, &table, &order))
}
