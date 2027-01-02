//! The questions of the unseen-data bench ([`super::asks`]) as SQL, for the other engines of
//! `cargo xtask open-bench`: written from the same drawn [`Ask`] as the DAX, never from the DAX.
//!
//! The answer has to be the one DAX defines, so the text says what DAX leaves unsaid: a key the
//! dimension lacks groups with its blanks, a blank counts as a value of a distinct count, compares as
//! zero and sorts before every value, a fixed decimal stays one through an average, a group whose every value is blank has no
//! row, and a fact reached through several rows counts once. An inner join stands wherever the
//! model's keys make it the same as the outer one, and a question that adds up reads its facts once.
//! Where two forms are natural, both are written. So is, for every question that adds up over a join, the
//! text that groups the facts by their keys first and joins the few rows that are left ([`Early`]):
//! which one is faster depends on the engine and on the data, so the bench asks them all.
//!
//! Tables are `t<place>` and columns `c<table>_<place>`: no name is quoted, none is ambiguous.
//!
//! Role: create query sql (test)

#[path = "forms_sql.rs"]
pub mod added;
#[path = "compose_sql.rs"]
pub mod composed;
#[path = "mixed_sql.rs"]
pub mod mixed;

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::asks::{self, Ask, Dated, Grain, Kind, View, Where};
use super::ground::{self, low};
pub use super::ground::{At, name};
use super::models::{Codes, Column, Model, Style, Table, Use, Words};

/// Whose SQL a text is: most texts are the same for all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Dialect {
    DuckDb,
    DataFusion,
    Polars,
}

impl Dialect {
    pub const ALL: [Dialect; 3] = [Dialect::DuckDb, Dialect::DataFusion, Dialect::Polars];

    pub fn name(self) -> &'static str {
        match self {
            Dialect::DuckDb => "duckdb",
            Dialect::DataFusion => "datafusion",
            Dialect::Polars => "polars",
        }
    }
}

/// Rows a visual shows.
const SHOWN: &str = " LIMIT 502";

/// Most distinct values worth listing before the rows are read.
const LISTED: u64 = 100_000;

/// A condition on a column, and whether a blank passes it.
#[derive(Clone)]
struct Filter {
    on: At,
    text: String,
    blank: bool,
}

/// What a grouping reads: the rows, the keys of its groups and their values.
struct Joined {
    rows: String,
    keys: Vec<String>,
    values: Vec<String>,
}

/// The pieces of a question of dates: `g`, the facts by day (and second column), and `c`, the
/// calendar's days with their year, month and period.
struct Dates {
    g: String,
    c: String,
    x: At,
    second: bool,
    /// The second column may be blank.
    nullable: bool,
    /// A blank sum.
    none: String,
}

/// Whether the facts are grouped by their keys before they are joined to what the answer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Early {
    /// Joined, then grouped.
    Never,
    /// Grouped by every key the joins need, then joined, filtered and grouped again.
    Whole,
    /// The same, but joined first to the tables that filter them: fewer rows to group.
    Filtered,
}

impl Early {
    const ALL: [Early; 3] = [Early::Never, Early::Whole, Early::Filtered];
}

/// Writes the SQL of one model.
struct Writer<'a> {
    m: &'a Model,
    dialect: Dialect,
    early: Early,
    /// A piece of text is looked for among a column's distinct values, then these values among the rows.
    listed: bool,
}

/// A value of each group, and how it is made from parts of the group.
#[derive(Clone)]
struct Made {
    text: String,
    /// The aggregates of a part; none when the value cannot be made from parts.
    parts: Vec<String>,
    /// The value from its parts, `{0}` the first aggregate of a part.
    whole: String,
    /// For a sum over the rows without a mark: what it adds, and the column of marks.
    unmarked: Option<(String, At)>,
}

impl Made {
    fn new(text: String, parts: &[String], whole: &str) -> Made {
        Made {
            text,
            parts: parts.to_vec(),
            whole: whole.into(),
            unmarked: None,
        }
    }

    fn sum(of: &str) -> Made {
        let text = format!("SUM({of})");
        Made::new(text.clone(), &[text], "SUM({0})")
    }

    fn rows() -> Made {
        let text = "COUNT(*)".to_string();
        Made::new(text.clone(), &[text], "SUM({0})")
    }

    /// `MIN` or `MAX`.
    fn extreme(function: &str, of: &str) -> Made {
        let text = format!("{function}({of})");
        Made::new(text.clone(), &[text], &format!("{function}({{0}})"))
    }

    /// One that needs all its rows at once.
    fn alone(text: String) -> Made {
        Made::new(text, &[], "")
    }

    /// The value from parts called `p<at>_0`….
    fn of_parts(&self, at: usize) -> String {
        let names = 0..self.parts.len();
        names.fold(self.whole.clone(), |w, i| {
            w.replace(&format!("{{{i}}}"), &format!("p{at}_{i}"))
        })
    }
}

/// The texts of a question for one engine.
#[derive(Debug, Clone, Default)]
pub struct Forms {
    /// Those that join before they group first.
    pub all: Vec<String>,
    /// How many of them join before they group.
    pub joined: usize,
}

/// The SQL of the question `a` over view `at` of `m`, in each form somebody who knows the engine would
/// try: the bench keeps the faster one. An error says what has no text.
pub fn texts(m: &Model, at: usize, a: &Ask, dialect: Dialect) -> Result<Forms, String> {
    let view = m.views.get(at).ok_or("no such view")?;
    let mut forms = Forms::default();
    for listed in [false, true] {
        for early in Early::ALL {
            if listed && !matches!(a.kind, Kind::Contains | Kind::Search) {
                continue;
            }
            let w = Writer {
                m,
                dialect,
                early,
                listed,
            };
            let mut some = vec![w.text(view, a)?];
            some.extend(w.other(view, a)?);
            if let Kind::Dated(d) = a.kind {
                some.extend(w.dated_by_range(view, a, d)?);
            }
            for t in some {
                if !forms.all.contains(&t) {
                    forms.all.push(t);
                }
            }
            if early == Early::Never && !listed {
                forms.joined = forms.all.len();
            }
        }
    }
    Ok(forms)
}

/// The tables of `m` for a reader of its files: names, files, and what each column holds.
pub fn tables(m: &Model) -> Value {
    let column = |t: usize, table: &Table, (i, c): (usize, &Column)| {
        json!({
            "name": name((t, i)),
            "title": c.name,
            "dax": table.field_name(c),
            "type": c.words.m_type(),
            // pairs equal but for the case of ASCII letters are one value of the model
            "fold": matches!(c.words, Words::Text { style: Style::Twins, .. }),
            // a relationship joins by it
            "key": c.usage == Use::Key,
            "distinct": Model::distinct_of(table, c),
        })
    };
    let all = m.tables.iter().enumerate().map(|(i, t)| {
        let columns: Vec<Value> = t.columns.iter().enumerate().map(|c| column(i, t, c)).collect();
        json!({"name": format!("t{i}"), "rows": t.rows, "parts": t.parts(), "columns": columns})
    });
    Value::Array(all.collect())
}

impl Writer<'_> {
    fn table(&self, t: usize) -> Result<&Table, String> {
        self.m.tables.get(t).ok_or_else(|| format!("no table {t}"))
    }

    fn column(&self, (t, c): At) -> Result<&Column, String> {
        let table = self.table(t)?;
        table.columns.get(c).ok_or_else(|| format!("no column {c}"))
    }

    /// The column a view names.
    fn place(&self, named: &str) -> Result<At, String> {
        for (t, table) in self.m.tables.iter().enumerate() {
            let known = table.columns.iter().position(|c| table.field_name(c) == named);
            if let Some(c) = known {
                return Ok((t, c));
            }
        }
        Err(format!("no column {named}"))
    }

    fn fact(&self, v: &View) -> Result<usize, String> {
        let first = v.nums.first().map(|n| n.column.as_str());
        let any = first.or_else(|| v.ids.first().map(|f| f.name.as_str()));
        Ok(self.place(any.ok_or("the facts have no column")?)?.0)
    }

    // --- joins -------------------------------------------------------------------------------

    /// The relationships from the facts to a table that filters them, each with its keys.
    fn path(&self, fact: usize, to: usize) -> Option<Vec<(At, At)>> {
        let mut paths: Vec<(usize, Vec<(At, At)>)> = vec![(fact, Vec::new())];
        let mut at = 0;
        while let Some((t, path)) = paths.get(at).cloned() {
            if t == to {
                return Some(path);
            }
            at += 1;
            for l in &self.m.links {
                let new = !paths.iter().any(|(known, _)| *known == l.to.0);
                if l.from.0 == t && l.active && !l.many && new {
                    let mut longer = path.clone();
                    longer.push((l.from, l.to));
                    paths.push((l.to.0, longer));
                }
            }
        }
        None
    }

    /// The rows of the facts, joined to what `columns` and `filters` read, once the filters pass:
    /// `t0 JOIN t1 ON … WHERE …`.
    fn rows(&self, fact: usize, columns: &[At], filters: &[&Filter]) -> Result<String, String> {
        self.rows_of(&format!("t{fact}"), fact, columns, filters)
    }

    /// The same over `source`, which has the facts' keys by their names.
    fn rows_of(
        &self,
        source: &str,
        fact: usize,
        columns: &[At],
        filters: &[&Filter],
    ) -> Result<String, String> {
        let mut joins = String::new();
        let mut wheres: Vec<&str> = Vec::new();
        let mut joined = vec![fact];
        // (key of the facts, the rows between, columns, conditions) of the tables behind several rows
        let mut bridges: BTreeMap<usize, (Vec<At>, Vec<&str>)> = BTreeMap::new();
        let read = columns.iter().map(|c| (*c, None));
        for (at, filter) in read.chain(filters.iter().map(|f| (f.on, Some(*f)))) {
            let Some(path) = self.path(fact, at.0) else {
                let bridge = bridges.entry(at.0).or_default();
                match filter {
                    Some(f) => bridge.1.push(&f.text),
                    None if !bridge.0.contains(&at) => bridge.0.push(at),
                    None => {}
                }
                continue;
            };
            wheres.extend(filter.map(|f| f.text.as_str()));
            for (from, to) in path {
                if joined.contains(&to.0) {
                    continue;
                }
                joined.push(to.0);
                // a condition no blank passes drops the rows without a match anyway
                let strict = |f: &&Filter| {
                    let on = self.path(fact, f.on.0).unwrap_or_default();
                    !f.blank && on.iter().any(|(_, t)| t.0 == to.0)
                };
                let inner = ground::whole(self.m, from, to)? || filters.iter().any(strict);
                joins += &format!(
                    "{} JOIN t{} ON {} = {}",
                    if inner { "" } else { " LEFT" },
                    to.0,
                    name(from),
                    name(to)
                );
            }
        }
        for (table, (columns, conditions)) in bridges {
            let (key, from, near) = self.bridge(fact, table)?;
            let kept: String = columns.iter().map(|c| format!(", {}", name(*c))).collect();
            let where_ = clause(" WHERE ", &conditions);
            joins += &format!(
                " JOIN (SELECT DISTINCT {near} AS k{table}{kept} FROM {from}{where_}) AS b{table} \
                 ON {} = k{table}",
                name(key)
            );
        }
        Ok(format!("{source}{joins}{}", clause(" WHERE ", &wheres)))
    }

    /// How a table whose rows go with several facts, and several with one, reaches the facts: the
    /// facts' key, the rows between, their key.
    fn bridge(&self, fact: usize, table: usize) -> Result<(At, String, String), String> {
        let links = &self.m.links;
        if let Some(l) = links
            .iter()
            .find(|l| l.many && l.from.0 == fact && l.to.0 == table)
        {
            return Ok((l.from, format!("t{table}"), name(l.to)));
        }
        for up in links.iter().filter(|l| l.to.0 == table && l.active) {
            // from the table between, a relationship that filters both ways
            let both = links.iter().find(|l| l.both && l.from.0 == up.from.0);
            let near =
                both.and_then(|b| Some((b, links.iter().find(|l| l.from.0 == fact && l.to.0 == b.to.0)?)));
            if let Some((b, l)) = near {
                let from = format!(
                    "t{} JOIN t{table} ON {} = {}",
                    up.from.0,
                    name(up.from),
                    name(up.to)
                );
                return Ok((l.from, from, name(b.from)));
            }
        }
        Err(format!("no way from t{table} to the facts"))
    }

    // --- pieces ------------------------------------------------------------------------------

    /// `SELECT` the columns as `g0`…, the values as `a0`…, one row for each group.
    fn groups(&self, fact: usize, by: &[At], values: &[Made], filters: &[Filter]) -> Result<String, String> {
        self.grouped(fact, by, &[], values, filters, false)
    }

    /// The same; the values read the columns `read` of the dimensions too. `kept`: a group whose first
    /// value is blank has no row.
    fn grouped(
        &self,
        fact: usize,
        by: &[At],
        read: &[At],
        values: &[Made],
        filters: &[Filter],
        kept: bool,
    ) -> Result<String, String> {
        // sums that all leave out the marked rows: these rows are not read at all, and a group that has no
        // other has no row, which every caller takes as a blank sum
        let unmarked: Option<Vec<&(String, At)>> = values.iter().map(|v| v.unmarked.as_ref()).collect();
        if let Some([(_, mark), ..]) = unmarked.as_deref() {
            let sums: Vec<Made> = unmarked.iter().flatten().map(|(x, _)| Made::sum(x)).collect();
            let mut filters = filters.to_vec();
            filters.push(Filter {
                on: *mark,
                text: format!("{} IS NULL", name(*mark)),
                blank: true,
            });
            return self.grouped(fact, by, read, &sums, &filters, kept);
        }
        let made = self.early_rows(fact, by, read, values, filters)?;
        let Joined { rows, keys, values } = match made {
            Some(early) => early,
            None => {
                let filters: Vec<&Filter> = filters.iter().collect();
                Joined {
                    rows: self.rows(fact, &[by, read].concat(), &filters)?,
                    keys: by.iter().map(|c| name(*c)).collect(),
                    values: values.iter().map(|v| v.text.clone()).collect(),
                }
            }
        };
        let mut out: Vec<String> = keys
            .iter()
            .enumerate()
            .map(|(i, k)| format!("{k} AS g{i}"))
            .collect();
        out.extend(values.iter().enumerate().map(|(i, v)| format!("{v} AS a{i}")));
        let group = if keys.is_empty() {
            String::new()
        } else {
            format!(" GROUP BY {}", keys.join(", "))
        };
        let having = match values.first() {
            Some(v) if kept => format!(" HAVING {v} IS NOT NULL"),
            _ => String::new(),
        };
        Ok(format!("SELECT {} FROM {rows}{group}{having}", out.join(", ")))
    }

    /// The facts grouped by the keys the joins need, then joined ([`Early`]): the rows, the keys of the
    /// groups and their values. None when nothing is joined after, or a value cannot be made from parts.
    fn early_rows(
        &self,
        fact: usize,
        by: &[At],
        read: &[At],
        values: &[Made],
        filters: &[Filter],
    ) -> Result<Option<Joined>, String> {
        if self.early == Early::Never || values.iter().any(|v| v.parts.is_empty()) {
            return Ok(None);
        }
        let (first, last): (Vec<&Filter>, Vec<&Filter>) = filters.iter().partition(|f| {
            f.on.0 == fact || self.early == Early::Filtered && self.path(fact, f.on.0).is_some()
        });
        // the tables joined before the groups are made
        let mut within = vec![fact];
        for f in &first {
            let path = self.path(fact, f.on.0).unwrap_or_default();
            within.extend(path.iter().map(|(_, to)| to.0));
        }
        let (mut inner, mut grouped, mut keys) = (Vec::new(), Vec::new(), Vec::new());
        let mut add = |column: String, called: String| {
            if !grouped.contains(&column) {
                grouped.push(column.clone());
            }
            let one = if column == called {
                called
            } else {
                format!("{column} AS {called}")
            };
            if !inner.contains(&one) {
                inner.push(one);
            }
        };
        let mut after: Vec<At> = Vec::new();
        let (mut early, mut joined) = (Vec::new(), false);
        for (i, c) in by.iter().enumerate() {
            if within.contains(&c.0) {
                add(name(*c), format!("b{i}"));
                keys.push(format!("b{i}"));
                early.push(*c);
            } else {
                after.push(*c);
                keys.push(name(*c));
            }
        }
        after.extend(read);
        for t in after.iter().map(|c| c.0).chain(last.iter().map(|f| f.on.0)) {
            let key = match self.path(fact, t) {
                Some(path) => path.first().map(|(from, _)| *from),
                None => Some(self.bridge(fact, t)?.0),
            };
            if let Some(key) = key {
                joined = true;
                add(name(key), name(key));
            }
        }
        if !joined {
            return Ok(None);
        }
        let parts = values.iter().enumerate().flat_map(|(i, v)| {
            let each = v.parts.iter().enumerate();
            each.map(move |(j, p)| format!("{p} AS p{i}_{j}"))
        });
        inner.extend(parts);
        let source = format!(
            "(SELECT {} FROM {} GROUP BY {}) AS f",
            inner.join(", "),
            self.rows(fact, &early, &first)?,
            grouped.join(", ")
        );
        let rows = self.rows_of(&source, fact, &after, &last)?;
        let values = values.iter().enumerate().map(|(i, v)| v.of_parts(i)).collect();
        Ok(Some(Joined { rows, keys, values }))
    }

    /// What the model's measure of the number `i` adds up, whether its sum may be blank, and the sum.
    fn measured(&self, v: &View, i: usize) -> Result<(String, bool, Made), String> {
        let num = v.nums.get(i % v.nums.len().max(1)).ok_or("no numbers")?;
        let at = self.place(&num.column)?;
        let (x, blank) = (name(at), self.column(at)?.blanks > 0);
        let mark = self.m.marks.iter().find(|m| m.0 == at.0 && num.measure.is_some());
        Ok(match mark {
            None => (x.clone(), blank, Made::sum(&x)),
            Some(mark) => {
                let own = format!("CASE WHEN {} IS NULL THEN {x} END", name(*mark));
                let mut sum = Made::sum(&own);
                sum.unmarked = Some((x, *mark));
                (own, true, sum)
            }
        })
    }

    /// The filter a drawn query puts on a column.
    fn filter(&self, kind: Kind, w: Where, v: &View) -> Result<Filter, String> {
        self.filter_on(kind, w, v.by.get(w.on).ok_or("no column to filter")?)
    }

    fn filter_on(&self, kind: Kind, w: Where, field: &asks::Field) -> Result<Filter, String> {
        let on = self.place(&field.name)?;
        let c = self.column(on)?;
        let samples = Model::samples(self.table(on.0)?, c);
        let at = |i: usize| {
            let code = samples.get(i).ok_or("too few values to filter by")?.0;
            Ok::<_, String>((code, ground::literal(c, code)))
        };
        let n = name(on);
        let or_blank = |text: String| format!("({text} OR {n} IS NULL)");
        let (text, blank) = match kind {
            Kind::Between | Kind::Area => {
                let (from, to) = (at(w.from)?, at(w.to)?);
                let range = format!("{n} >= {} AND {n} < {}", from.1, to.1);
                // a blank compares as zero
                if low(c, from.0) <= 0.0 && low(c, to.0) > 0.0 {
                    (or_blank(range), true)
                } else {
                    (format!("({range})"), false)
                }
            }
            Kind::Contains | Kind::Search => {
                let piece = field.piece.as_deref().unwrap_or("1");
                // (its categories are no texts)
                let text = if self.dialect == Dialect::Polars {
                    format!("CAST({n} AS VARCHAR)")
                } else {
                    n.clone()
                };
                let like = |text: &str| format!("{text} LIKE '%{piece}%'");
                if self.listed && kind == Kind::Search {
                    (format!("STRPOS({text}, '{piece}') > 0"), false)
                } else if self.listed && c.words.distinct(c.card) <= LISTED {
                    let own = format!("SELECT DISTINCT {n} AS v FROM t{}", on.0);
                    let found = text.replace(&n, "v");
                    (
                        format!("{n} IN (SELECT v FROM ({own}) AS l WHERE {})", like(&found)),
                        false,
                    )
                } else {
                    (like(&text), false)
                }
            }
            Kind::Without => (
                or_blank(format!("{n} NOT IN ({}, {})", at(w.from)?.1, at(w.to)?.1)),
                true,
            ),
            Kind::Filled => (format!("{n} IS NOT NULL"), false),
            Kind::Blanks => (format!("{n} IS NULL"), true),
            _ => (format!("{n} IN ({}, {})", at(w.from)?.1, at(w.to)?.1), false),
        };
        Ok(Filter { on, text, blank })
    }

    /// `value` as DAX gives it when its numbers are fixed decimals: rounded to four of them.
    fn fixed(&self, value: String, of: At) -> Result<String, String> {
        Ok(if self.column(of)?.words.m_type() == "Currency.Type" {
            format!("ROUND({value}, 4)")
        } else {
            value
        })
    }

    /// `x * y` on each row: a fixed decimal times another kind of number is one too.
    fn product(&self, x: At, y: At) -> Result<String, String> {
        let kind = |at: At| Ok::<_, String>(self.column(at)?.words.m_type());
        let product = format!("{} * {}", name(x), name(y));
        Ok(match (kind(x)?, kind(y)?) {
            ("Currency.Type", "type number") | ("type number", "Currency.Type") => {
                format!("ROUND({product}, 4)")
            }
            ("Currency.Type", "Currency.Type") => format!("CAST({} AS DOUBLE) * {}", name(x), name(y)),
            // (some engines wrap a whole number past 64 bits, others refuse it)
            ("Int64.Type", "Int64.Type") if self.is_past(x, y)? => {
                format!("CAST({} AS DOUBLE) * {}", name(x), name(y))
            }
            _ => product,
        })
    }

    /// Whether the products of two whole numbers may add up past what 64 bits hold.
    fn is_past(&self, x: At, y: At) -> Result<bool, String> {
        let most = |at: At| -> Result<f64, String> {
            let c = self.column(at)?;
            let last = Model::codes_of(self.table(at.0)?, c).saturating_sub(1);
            let odd = c.odd.and_then(|(_, t)| t.parse::<f64>().ok()).unwrap_or(0.0);
            Ok(low(c, 0).abs().max(low(c, last).abs()).max(odd.abs()))
        };
        Ok(most(x)? * most(y)? * self.table(x.0)?.rows as f64 > i64::MAX as f64)
    }

    /// `SUM(x) / SUM(y)`, blank over zero: a fixed decimal over another kind of number is one too.
    fn ratio(&self, xc: At, yc: At, of: [&str; 2]) -> Result<Made, String> {
        let sums = of.map(|x| format!("SUM({x})"));
        let text = |x: &str, y: &str| {
            let ratio = format!("CAST({x} AS DOUBLE) / NULLIF({y}, 0)");
            if self.column(yc)?.words.m_type() == "Currency.Type" {
                return Ok::<_, String>(ratio);
            }
            self.fixed(ratio, xc)
        };
        let (one, whole) = (text(&sums[0], &sums[1])?, text("SUM({0})", "SUM({1})")?);
        Ok(Made::new(one, &sums, &whole))
    }

    /// `AVG(x)`.
    fn average(&self, x: At) -> Result<Made, String> {
        let n = name(x);
        let parts = [format!("SUM({n})"), format!("COUNT({n})")];
        let whole = "CAST(SUM({0}) AS DOUBLE) / NULLIF(SUM({1}), 0)".to_string();
        Ok(Made::new(
            self.fixed(format!("AVG({n})"), x)?,
            &parts,
            &self.fixed(whole, x)?,
        ))
    }

    /// `SUM(x * price)`, the price one of a dimension: the same as the price times the sum of `x` over the
    /// rows of a key, unless each product is rounded.
    fn priced(&self, x: At, price: At) -> Result<Made, String> {
        let product = self.product(x, price)?;
        let text = format!("SUM({product})");
        if product.starts_with("ROUND(") {
            return Ok(Made::alone(text));
        }
        let whole = format!("SUM({})", product.replace(&name(x), "{0}"));
        Ok(Made::new(text, &[format!("SUM({})", name(x))], &whole))
    }

    /// The values of a column of a dimension, as `g0`, with the blank of the rows it lacks.
    fn members(&self, at: At) -> Result<String, String> {
        let own = format!("SELECT DISTINCT {} AS g0 FROM t{}", name(at), at.0);
        Ok(if self.lacks(at.0, 0)? {
            format!("{own} UNION SELECT {} AS g0", self.none(at)?)
        } else {
            own
        })
    }

    /// A blank of a column's type.
    fn none(&self, at: At) -> Result<String, String> {
        let kind = match self.column(at)?.words.m_type() {
            "Int64.Type" => "BIGINT",
            "type text" => "VARCHAR",
            "type date" => "DATE",
            "type logical" => "BOOLEAN",
            "Currency.Type" => "DECIMAL(18, 4)",
            _ => "DOUBLE",
        };
        Ok(format!("CAST(NULL AS {kind})"))
    }

    /// Whether table `t` lacks a key of a table related to it, by a relationship active or not, or of one
    /// related to that one: it then has a blank member.
    fn lacks(&self, t: usize, depth: usize) -> Result<bool, String> {
        let rows = self.table(t)?.rows;
        for l in self.m.links.iter().filter(|l| l.to.0 == t && !l.many) {
            let key = self.column(l.from)?;
            // (`whole` is sure of a key that is there, not of one that is not)
            let short = match key.codes {
                Codes::Run | Codes::Row => self.table(l.from.0)?.rows > rows,
                Codes::With(_) => key.card > rows,
                _ => !ground::whole(self.m, l.from, l.to)?,
            };
            if short || key.blanks > 0 || depth < self.m.tables.len() && self.lacks(l.from.0, depth + 1)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether some facts have no row in the table of `at`.
    fn orphans(&self, fact: usize, at: At) -> Result<bool, String> {
        for (from, to) in self.path(fact, at.0).unwrap_or_default() {
            if !ground::whole(self.m, from, to)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `x` for a function that lies between two values: some engines keep the type of the column there.
    fn real(&self, x: At) -> Result<String, String> {
        let exact = self.column(x)?.words.m_type() != "type number";
        Ok(if exact && self.dialect != Dialect::Polars {
            format!("CAST({} AS DOUBLE)", name(x))
        } else {
            name(x)
        })
    }

    // --- the questions -----------------------------------------------------------------------

    fn text(&self, v: &View, a: &Ask) -> Result<String, String> {
        let fact = self.fact(v)?;
        let nums = v.nums.len().max(1);
        let num = |i: usize| self.place(&v.nums.get(i % nums).ok_or("no numbers")?.column);
        let (xc, yc) = (num(a.num)?, num(a.second)?);
        let (x, y) = (name(xc), name(yc));
        let (mx, sum_blank, sum) = self.measured(v, a.num)?;
        let rows = Made::rows();
        let by: Vec<At> =
            a.by.iter()
                .map(|i| self.place(&v.by.get(*i).ok_or("no such column")?.name))
                .collect::<Result<_, String>>()?;
        let first = by.first().copied();
        let some = || first.ok_or_else(|| "no column to group by".to_string());
        let calendar = || {
            let d = v.days.as_ref().ok_or("no calendar")?;
            let of = |f: &str| self.place(f);
            Ok::<_, String>((of(&d.date.name)?, of(&d.year.name)?, of(&d.month.name)?))
        };
        let id = || {
            let f = v.ids.get(a.id % v.ids.len().max(1)).ok_or("no identifier")?;
            self.place(&f.name)
        };
        let blank = |c: At| Ok::<_, String>(self.column(c)?.blanks > 0);
        let behind = |c: &At| self.path(fact, c.0).is_none();
        // the plain question: groups, those whose values are all blank left out, in order
        let plain = |by: &[At], values: &[Made], filters: &[Filter], may_miss: bool| {
            let order = if by.is_empty() {
                String::new()
            } else {
                format!(" ORDER BY {}{SHOWN}", by_keys(by))
            };
            let kept = may_miss && values.len() == 1;
            let groups = self.grouped(fact, by, &[], values, filters, kept)?;
            Ok::<_, String>(format!("{groups}{order}"))
        };

        match a.kind {
            Kind::Card => plain(&[], &[sum, self.average(yc)?, rows], &[], false),
            Kind::By1 => plain(&by, &[sum, rows], &[], false),
            Kind::By2 | Kind::By3 | Kind::By4 | Kind::Crossing => plain(&by, &[sum], &[], sum_blank),
            Kind::List | Kind::Between | Kind::Contains | Kind::Without | Kind::Filled => {
                plain(&by, &[sum], &[self.filter(a.kind, a.filter, v)?], sum_blank)
            }
            Kind::TwoFilters => {
                let mut both = vec![self.filter(Kind::List, a.filter, v)?];
                if a.also.on != a.filter.on {
                    both.push(self.filter(Kind::Between, a.also, v)?);
                }
                plain(&by, &[sum], &both, sum_blank)
            }
            Kind::Best501 | Kind::Through => {
                let values = if a.kind == Kind::Through {
                    vec![sum]
                } else {
                    vec![sum, rows]
                };
                let kept = a.kind == Kind::Through && sum_blank;
                let groups = self.grouped(fact, &by, &[], &values, &[], kept)?;
                Ok(format!(
                    "{groups} ORDER BY a0 DESC NULLS LAST, {}{SHOWN}",
                    by_keys(&by)
                ))
            }
            Kind::Totals => self.totals(fact, &by, &mx, sum_blank),
            Kind::BestOf => {
                let first = some()?;
                let mut by = vec![first];
                if v.days.is_some() {
                    by.push(calendar()?.2);
                    by.dedup();
                }
                let g = self.groups(fact, &by, std::slice::from_ref(&sum), &[])?;
                let (keys, order) = if by.len() > 1 {
                    ("g.g0 AS g0, g.g1 AS g1", by_keys(&by))
                } else {
                    ("g.g0 AS g0", by_keys(&by))
                };
                Ok(format!(
                    "WITH g AS ({g}), best AS (SELECT g0 AS k, SUM(a0) AS s FROM g GROUP BY g0 \
                     HAVING SUM(a0) IS NOT NULL ORDER BY s DESC, {} LIMIT 10) \
                     SELECT {keys}, g.a0 AS a0 FROM g JOIN best ON g.g0 IS NOT DISTINCT FROM best.k \
                     WHERE g.a0 IS NOT NULL ORDER BY {order}{SHOWN}",
                    "k ASC NULLS FIRST"
                ))
            }
            Kind::Above => {
                let g = self.groups(fact, &by, &[sum, rows], &[])?;
                let keys: Vec<String> = (0..by.len()).map(|i| format!("g{i}")).collect();
                Ok(format!(
                    "SELECT {}, a0 FROM ({g}) AS g WHERE a1 > {} AND a0 IS NOT NULL ORDER BY {}{SHOWN}",
                    keys.join(", "),
                    asks::least_rows(a, v),
                    by_keys(&by)
                ))
            }
            Kind::Rank => {
                // every member has a rank, those without facts too
                let first = some()?;
                // (the rows are counted so that a member whose every row is marked keeps its group)
                let mut g = self.groups(fact, &[first], &[sum, rows], &[])?;
                if first.0 != fact {
                    let members = self.members(first)?;
                    g = format!(
                        "SELECT g0, SUM(a0) AS a0 FROM (SELECT g0, a0 FROM ({g}) AS r UNION ALL SELECT g0, CAST(NULL AS {}) AS a0 \
                         FROM ({members}) AS m) AS u GROUP BY g0",
                        self.sum_type(xc)?
                    );
                }
                Ok(format!(
                    "SELECT g0, a0, RANK() OVER (ORDER BY COALESCE(a0, 0) DESC) AS a1 FROM ({g}) AS g \
                     ORDER BY a0 DESC NULLS LAST, {}{SHOWN}",
                    by_keys(&[first])
                ))
            }
            Kind::YearToDate => {
                let (_, year, month) = calendar()?;
                let m = self.groups(fact, &[month], &[sum], &[])?;
                Ok(format!(
                    "WITH m AS ({m}), c AS (SELECT DISTINCT {} AS k, {} AS y FROM t{}) \
                     SELECT g0, a0, a1 FROM (SELECT k AS g0, a0, SUM(a0) OVER (PARTITION BY y ORDER BY k) \
                     AS a1 FROM c LEFT JOIN m ON k = g0{}) AS w WHERE a0 IS NOT NULL OR a1 IS NOT NULL \
                     ORDER BY g0 ASC NULLS FIRST{SHOWN}",
                    name(month),
                    name(year),
                    month.0,
                    self.undated("m", fact, month, xc)?
                ))
            }
            Kind::LastYear => {
                let (_, year, month) = calendar()?;
                let (period, later) = if a.second.is_multiple_of(2) {
                    (year, 1)
                } else {
                    (month, 100)
                };
                let g = self.groups(fact, &[period], &[sum], &[])?;
                let none = format!("CAST(NULL AS {})", self.sum_type(xc)?);
                Ok(format!(
                    "WITH g AS ({g}) SELECT g0, SUM(a0) AS a0, SUM(a1) AS a1 FROM (SELECT g0, a0, {none} AS a1 \
                     FROM g UNION ALL SELECT g0 + {later} AS g0, {none} AS a0, a0 AS a1 FROM g WHERE g0 IS NOT NULL) AS u \
                     WHERE g0 IS NULL OR g0 <= (SELECT MAX({}) FROM t{}) GROUP BY g0 \
                     HAVING SUM(a0) IS NOT NULL OR SUM(a1) IS NOT NULL ORDER BY g0 ASC NULLS FIRST{SHOWN}",
                    name(period),
                    period.0
                ))
            }
            Kind::Rolling | Kind::Running => {
                let (date, ..) = calendar()?;
                let g = self.groups(fact, &[date], &[sum], &[])?;
                // (it rolls no exact decimals)
                let value = if a.kind == Kind::Rolling && self.dialect == Dialect::Polars {
                    "CAST(a0 AS DOUBLE)"
                } else {
                    "a0"
                };
                let frame = if a.kind == Kind::Rolling {
                    "27"
                } else {
                    "UNBOUNDED"
                };
                if a.kind == Kind::Running && self.orphans(fact, date)? {
                    // the facts without a day come before every day, and count in its total
                    return Ok(format!(
                        "WITH g AS ({g}), c AS ({}) SELECT g0, a0, a1 FROM (SELECT c.g0 AS g0, a0, SUM(a0) \
                         OVER (ORDER BY c.g0 ASC NULLS FIRST ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) \
                         AS a1 FROM c LEFT JOIN g ON c.g0 IS NOT DISTINCT FROM g.g0) AS w \
                         WHERE a1 IS NOT NULL ORDER BY g0 ASC NULLS FIRST{SHOWN}",
                        self.members(date)?
                    ));
                }
                Ok(format!(
                    "WITH g AS ({g}) SELECT g0, a0, a1 FROM (SELECT {} AS g0, a0, SUM({value}) OVER (ORDER BY {} \
                     ROWS BETWEEN {frame} PRECEDING AND CURRENT ROW) AS a1 FROM t{} LEFT JOIN g ON {} = g0{}) \
                     AS w WHERE a0 IS NOT NULL OR a1 IS NOT NULL ORDER BY g0 ASC NULLS FIRST{SHOWN}",
                    name(date),
                    name(date),
                    date.0,
                    name(date),
                    self.undated("g", fact, date, xc)?
                ))
            }
            Kind::Closing => {
                let (date, _, month) = calendar()?;
                // (the last day is that of the last row, marked or not)
                let g = self.groups(fact, &[month, date], &[sum, rows], &[])?;
                Ok(format!(
                    "SELECT g0, a0 FROM (SELECT g0, a0, ROW_NUMBER() OVER (PARTITION BY g0 ORDER BY g1 DESC) \
                     AS n FROM ({g}) AS d) AS w WHERE n = 1 AND a0 IS NOT NULL ORDER BY g0 ASC NULLS FIRST{SHOWN}"
                ))
            }
            Kind::Distinct | Kind::DistinctBy | Kind::DistinctMonth => {
                let id = id()?;
                let n = name(id);
                let mut count = format!("COUNT(DISTINCT {n})");
                if blank(id)? {
                    count += &format!(" + MAX(CASE WHEN {n} IS NULL THEN 1 ELSE 0 END)");
                }
                let by = match a.kind {
                    Kind::Distinct => Vec::new(),
                    Kind::DistinctBy => by,
                    _ => vec![calendar()?.2],
                };
                plain(&by, &[Made::alone(count)], &[], false)
            }
            Kind::Ratio => plain(
                &by,
                &[self.ratio(xc, yc, [&mx, &self.measured(v, a.second)?.0])?],
                &[],
                true,
            ),
            Kind::Share => {
                let first = some()?;
                let total = if behind(&first) {
                    format!("(SELECT SUM({mx}) FROM t{fact})")
                } else {
                    "SUM(a0) OVER ()".to_string()
                };
                let g = self.groups(fact, &[first], &[sum], &[])?;
                Ok(format!(
                    "SELECT g0, a0, a1 FROM (SELECT g0, a0, CAST(a0 AS DOUBLE) / NULLIF({total}, 0) AS a1 \
                     FROM ({g}) AS g) AS s WHERE a0 IS NOT NULL ORDER BY {}{SHOWN}",
                    by_keys(&[first])
                ))
            }
            Kind::Product => plain(
                &by,
                &[Made::sum(&self.product(xc, yc)?)],
                &[],
                blank(xc)? || blank(yc)?,
            ),
            Kind::Related => {
                let price = v.prices.get(a.price % v.prices.len().max(1)).ok_or("no price")?;
                let price = self.place(price)?;
                let g = self.grouped(fact, &by, &[price], &[self.priced(xc, price)?], &[], true)?;
                Ok(format!("{g} ORDER BY {}{SHOWN}", by_keys(&by)))
            }
            Kind::RowsWhere | Kind::RowCase => {
                let c = self.column(yc)?;
                let samples = Model::samples(self.table(yc.0)?, c);
                let middle = samples.get(samples.len() / 2).ok_or("no middle value")?.0;
                let mut test = format!("{y} > {}", ground::literal(c, middle));
                // a blank compares as zero
                let blanks = c.blanks > 0 && low(c, middle) < 0.0;
                if blanks {
                    test = format!("({test} OR {y} IS NULL)");
                }
                if a.kind == Kind::RowCase {
                    return plain(
                        &by,
                        &[Made::sum(&format!("CASE WHEN {test} THEN {x} ELSE 0 END"))],
                        &[],
                        blank(xc)?,
                    );
                }
                let where_ = Filter {
                    on: yc,
                    text: test,
                    blank: blanks,
                };
                plain(&by, &[Made::sum(&x)], &[where_], blank(xc)?)
            }
            Kind::PerMember => {
                let mut deep = by.clone();
                deep.push(id()?);
                let g = self.groups(fact, &deep, &[sum], &[])?;
                Ok(format!(
                    "SELECT g0, {} AS a0 FROM ({g}) AS g GROUP BY g0 HAVING AVG(a0) IS NOT NULL \
                     ORDER BY {}{SHOWN}",
                    self.fixed("AVG(a0)".into(), xc)?,
                    by_keys(&by)
                ))
            }
            Kind::Extremes => {
                let least = [
                    Made::extreme("MIN", &x),
                    Made::extreme("MAX", &x),
                    self.average(xc)?,
                ];
                let g = self.grouped(fact, &by, &[], &least, &[], blank(xc)?)?;
                Ok(format!("{g} ORDER BY {}{SHOWN}", by_keys(&by)))
            }
            Kind::Middle => {
                let x = self.real(xc)?;
                let most = if self.dialect == Dialect::DuckDb {
                    format!("QUANTILE_CONT({x}, 0.9)")
                } else {
                    format!("PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY {x})")
                };
                let values = [self.fixed(format!("MEDIAN({x})"), xc)?, most].map(Made::alone);
                let g = self.groups(fact, &by, &values, &[])?;
                let having = if blank(xc)? {
                    format!(" HAVING COUNT({}) > 0", name(xc))
                } else {
                    String::new()
                };
                Ok(format!("{g}{having} ORDER BY {}{SHOWN}", by_keys(&by)))
            }
            Kind::Spread => {
                let spread = if self.dialect == Dialect::Polars {
                    // it has the deviation of a sample only
                    format!(
                        "CASE WHEN COUNT({x}) = 1 THEN 0.0 ELSE STDDEV({x}) * SQRT(CAST(COUNT({x}) - 1 AS DOUBLE) / COUNT({x})) END"
                    )
                } else {
                    format!("STDDEV_POP({x})")
                };
                plain(&by, &[Made::alone(self.fixed(spread, xc)?)], &[], blank(xc)?)
            }
            Kind::Blanks => self.blanks(fact, v, a, &by),
            Kind::Detail => {
                let table = some()?.0;
                if by.iter().any(|c| c.0 != table) {
                    return Err("columns of several tables and no value".into());
                }
                let from = if table == fact {
                    let keys = by
                        .iter()
                        .enumerate()
                        .map(|(i, c)| format!("{} AS g{i}", name(*c)));
                    let keys: Vec<String> = keys.collect();
                    format!("SELECT DISTINCT {} FROM t{table}", keys.join(", "))
                } else if by.len() == 1 {
                    self.members(some()?)?
                } else {
                    return Err("several columns of a dimension and no value".into());
                };
                Ok(format!("{from} ORDER BY {}{SHOWN}", by_keys(&by)))
            }
            Kind::Inactive => {
                let (date, _, month) = calendar()?;
                let days = v.days.as_ref().ok_or("no calendar")?;
                let way = days.inactive.get(a.second % days.inactive.len().max(1));
                let way = self.place(way.ok_or("no inactive relationship")?)?;
                let g = self.groups(fact, &[month], &[sum], &[])?;
                let (source, value) = if self.early == Early::Never {
                    (format!("t{fact}"), mx.clone())
                } else {
                    let w = name(way);
                    let days = format!("SELECT {w}, SUM({mx}) AS p0 FROM t{fact} GROUP BY {w}");
                    (format!("({days}) AS f"), "p0".to_string())
                };
                let other = format!(
                    "SELECT {} AS g0, SUM({value}) AS a0 FROM {source} LEFT JOIN t{} ON {} = {} GROUP BY {}",
                    name(month),
                    date.0,
                    name(way),
                    name(date),
                    name(month)
                );
                self.side_by_side(&[month], (&g, xc), (&other, xc))
            }
            Kind::TwoFacts => {
                let second = self.m.views.get(1).ok_or("no second facts")?;
                let z = self.place(&second.nums.first().ok_or("no numbers")?.column)?;
                let g = self.groups(fact, &by, &[sum], &[])?;
                let other = self.groups(z.0, &by, &[Made::sum(&name(z))], &[])?;
                self.side_by_side(&by, (&g, xc), (&other, z))
            }
            Kind::Crossed => self.crossed(v),
            Kind::TopRows | Kind::TopRowsOf | Kind::RowsOver => self.listed_rows(fact, v, a, xc, false),
            Kind::RankAmong => {
                let first = some()?;
                let g = self.groups(fact, &[first], &[self.average(xc)?, rows], &[])?;
                Ok(format!(
                    "SELECT g0, a0, CASE WHEN o = 1 THEN RANK() OVER (PARTITION BY o ORDER BY COALESCE(a0, 0) DESC) \
                     END AS a1 FROM (SELECT g0, a0, CASE WHEN a1 > {} THEN 1 ELSE 0 END AS o FROM ({g}) AS g) AS w \
                     WHERE a0 IS NOT NULL OR o = 1 ORDER BY {}{SHOWN}",
                    asks::least_rows(a, v),
                    by_keys(&[first])
                ))
            }
            Kind::Deep => {
                let first = some()?;
                let (all, count) = if behind(&first) {
                    let whole = |x: &str| format!("(SELECT {x} FROM t{fact})");
                    (whole(&sum.text), whole("COUNT(*)"))
                } else {
                    ("SUM(a0) OVER ()".to_string(), "SUM(a1) OVER ()".to_string())
                };
                let mean = |s: &str, n: &str| self.fixed(format!("CAST({s} AS DOUBLE) / {n}"), xc);
                let g = self.groups(fact, &[first], &[sum, rows], &[])?;
                Ok(format!(
                    "SELECT g0, a0, (a0 - w) / NULLIF(w, 0) AS a1 FROM (SELECT g0, {} AS a0, {} AS w FROM ({g}) AS g) \
                     AS d WHERE a0 IS NOT NULL ORDER BY {}{SHOWN}",
                    mean("a0", "a1")?,
                    mean(&all, &count)?,
                    by_keys(&[first])
                ))
            }
            Kind::RunningMonths => {
                let (_, _, month) = calendar()?;
                let g = self.groups(fact, &[month], &[sum], &[])?;
                // the facts without a day come before every month, and count in its total
                Ok(format!(
                    "WITH g AS ({g}), c AS ({}) SELECT g0, a0, a1, CAST(a1 AS DOUBLE) / NULLIF(w, 0) AS a2 FROM \
                     (SELECT c.g0 AS g0, a0, SUM(a0) OVER (ORDER BY c.g0 ASC NULLS FIRST ROWS BETWEEN UNBOUNDED \
                     PRECEDING AND CURRENT ROW) AS a1, SUM(a0) OVER () AS w FROM c LEFT JOIN g ON c.g0 IS NOT \
                     DISTINCT FROM g.g0) AS r WHERE a1 IS NOT NULL ORDER BY g0 ASC NULLS FIRST{SHOWN}",
                    self.members(month)?
                ))
            }
            Kind::Area => {
                let (one, other) = v.area.as_ref().ok_or("no map")?;
                let sides = [
                    self.filter_on(a.kind, a.filter, one)?,
                    self.filter_on(a.kind, a.also, other)?,
                ];
                plain(&by, &[sum, rows], &sides, false)
            }
            Kind::Search => {
                let f = v.ids.get(a.id % v.ids.len().max(1)).ok_or("no identifier")?;
                plain(&by, &[sum, rows], &[self.filter_on(a.kind, a.filter, f)?], false)
            }
            Kind::Dated(d) => self.dated(v, a, d),
            Kind::Tree => {
                let t = v.tree.as_ref().ok_or("no tree")?;
                let mut tables = self.m.tables.iter().enumerate();
                let path = tables.find_map(|(i, t)| {
                    let c = t.columns.iter().position(|c| matches!(c.words, Words::Path(_)))?;
                    Some((i, c))
                });
                let path = path.ok_or("no path")?;
                let under = format!("'|' || {} || '|' LIKE '%|{}|%'", name(path), t.member);
                let under = Made::new(
                    format!("SUM(CASE WHEN {under} THEN {mx} END)"),
                    &sum.parts,
                    &format!("SUM(CASE WHEN {under} THEN {{0}} END)"),
                );
                let g = self.grouped(fact, &by, &[path], &[sum, under], &[], true)?;
                Ok(format!("{g} ORDER BY {}{SHOWN}", by_keys(&by)))
            }
        }
    }

    /// Rows of the facts, not added up: the largest of all, of a slicer's, or those past a number; `ranked`
    /// where equal rows are not expected too.
    fn listed_rows(&self, fact: usize, v: &View, a: &Ask, x: At, ranked: bool) -> Result<String, String> {
        let shown = asks::shown_with(v, a.id);
        let places = shown.iter().map(|f| self.place(&f.name));
        let shown: Vec<At> = places.collect::<Result<_, String>>()?;
        let on_facts =
            v.by.get(a.filter.on)
                .is_some_and(|f| f.reach == asks::Reach::Fact);
        let mut filters = Vec::new();
        if a.kind == Kind::TopRowsOf || (a.kind == Kind::RowsOver && on_facts) {
            filters.push(self.filter(Kind::List, a.filter, v)?);
        }
        if a.kind == Kind::RowsOver {
            let c = self.column(x)?;
            let high = Model::high(self.table(x.0)?, c).0;
            filters.push(Filter {
                on: x,
                text: format!("{} >= {}", name(x), ground::literal(c, high)),
                blank: false,
            });
        }
        let filters: Vec<&Filter> = filters.iter().collect();
        let columns = shown
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{} AS g{i}, ", name(*c)));
        let most = if a.kind == Kind::RowsOver {
            502
        } else {
            asks::LARGEST
        };
        let rows = format!(
            "SELECT {}{} AS a0 FROM {}",
            columns.collect::<String>(),
            name(x),
            self.rows(fact, &[], &filters)?
        );
        let order = format!("a0 DESC NULLS LAST, {}", by_keys(&shown));
        // `TOPN` keeps every row equal to its last one. Where the columns shown can tell the rows apart there is none;
        // elsewhere the rows down to the number of the last one are ranked, or all of them when that one is blank: a
        // filter can leave fewer numbers than rows asked for
        let mut kinds = 1u64;
        for c in shown.iter().chain([&x]) {
            kinds = kinds.saturating_mul(Model::distinct_of(self.table(c.0)?, self.column(*c)?));
        }
        if kinds / 100 > v.rows && !ranked {
            return Ok(format!("{rows} ORDER BY {order} LIMIT {most}"));
        }
        let keys: String = (0..shown.len()).map(|i| format!("g{i}, ")).collect();
        let c = self.column(x)?;
        let blank = if a.kind != Kind::RowsOver && (c.blanks > 0 || c.blanks_by.is_some()) {
            format!(" OR (SELECT COUNT(a0) FROM f) < {most}")
        } else {
            String::new()
        };
        Ok(format!(
            "WITH f AS ({rows}) SELECT {keys}a0 FROM (SELECT {keys}a0, RANK() OVER (ORDER BY {order}) AS n FROM f \
             WHERE a0 >= (SELECT MIN(a0) FROM (SELECT a0 FROM f ORDER BY a0 DESC NULLS LAST LIMIT {most}) AS t){blank}) \
             AS r WHERE n <= {most} ORDER BY {order}"
        ))
    }

    /// A second natural form of a question: distinct rows, then counted; a matrix's groups, then added
    /// up again for its totals.
    fn other(&self, v: &View, a: &Ask) -> Result<Option<String>, String> {
        let fact = self.fact(v)?;
        let places =
            a.by.iter()
                .map(|i| self.place(&v.by.get(*i).ok_or("no such column")?.name));
        let by: Vec<At> = places.collect::<Result<_, String>>()?;
        match a.kind {
            // blanks and a few frequent values may make equal rows all the same: the right text counts
            Kind::TopRows | Kind::TopRowsOf | Kind::RowsOver => {
                let x = v.nums.get(a.num % v.nums.len().max(1)).ok_or("no numbers")?;
                let x = self.place(&x.column)?;
                self.listed_rows(fact, v, a, x, true).map(Some)
            }
            Kind::Distinct | Kind::DistinctBy | Kind::DistinctMonth => {
                let by = match (a.kind, &v.days) {
                    (Kind::Distinct, _) => Vec::new(),
                    (Kind::DistinctMonth, Some(d)) => vec![self.place(&d.month.name)?],
                    _ => by,
                };
                let id = v.ids.get(a.id % v.ids.len().max(1)).ok_or("no identifier")?;
                let mut deep = by.clone();
                deep.push(self.place(&id.name)?);
                let g = self.groups(fact, &deep, &[], &[])?;
                Ok(Some(if by.is_empty() {
                    format!("SELECT COUNT(*) AS a0 FROM ({g}) AS g")
                } else {
                    let order = by_keys(&by);
                    format!("SELECT g0, COUNT(*) AS a0 FROM ({g}) AS g GROUP BY g0 ORDER BY {order}{SHOWN}")
                }))
            }
            Kind::Totals => {
                let [first, second] = by.as_slice() else {
                    return Ok(None);
                };
                if by.iter().any(|c| self.path(fact, c.0).is_none()) {
                    return Ok(None);
                }
                let sum = self.measured(v, a.num)?.2;
                let g = self.groups(fact, &by, &[sum], &[])?;
                let (no_a, no_b) = (self.none(*first)?, self.none(*second)?);
                Ok(Some(format!(
                    "WITH g AS ({g}) SELECT g0, g1, s0, s1, a0 FROM (\
                     SELECT g0, g1, 0 AS s0, 0 AS s1, a0 FROM g UNION ALL \
                     SELECT g0, {no_b} AS g1, 0 AS s0, 1 AS s1, SUM(a0) AS a0 FROM g GROUP BY g0 UNION ALL \
                     SELECT {no_a} AS g0, {no_b} AS g1, 1 AS s0, 1 AS s1, SUM(a0) AS a0 FROM g) AS u \
                     WHERE a0 IS NOT NULL ORDER BY s0 DESC, g0 ASC NULLS FIRST, s1 DESC, \
                     g1 ASC NULLS FIRST{SHOWN}"
                )))
            }
            _ => Ok(None),
        }
    }

    /// The facts whose day the calendar lacks, beside its own: no period holds them.
    fn undated(&self, groups: &str, fact: usize, period: At, x: At) -> Result<String, String> {
        Ok(if self.orphans(fact, period)? {
            let none = format!("CAST(NULL AS {})", self.sum_type(x)?);
            format!(" UNION ALL SELECT g0, a0, {none} AS a1 FROM {groups} WHERE g0 IS NULL")
        } else {
            String::new()
        })
    }

    /// The type a sum of `x` has, for the blanks beside it.
    fn sum_type(&self, x: At) -> Result<&'static str, String> {
        Ok(match self.column(x)?.words.m_type() {
            "Int64.Type" => "BIGINT",
            "Currency.Type" => "DECIMAL(38, 4)",
            _ => "DOUBLE",
        })
    }

    /// Two values by the same columns, a row where either has one.
    fn side_by_side(&self, by: &[At], a: (&str, At), b: (&str, At)) -> Result<String, String> {
        let none = |x: At| Ok::<_, String>(format!("CAST(NULL AS {})", self.sum_type(x)?));
        Ok(format!(
            "SELECT g0, SUM(a0) AS a0, SUM(a1) AS a1 FROM (SELECT g0, a0, {} AS a1 FROM ({}) AS l \
             UNION ALL SELECT g0, {} AS a0, a0 AS a1 FROM ({}) AS r) AS u GROUP BY g0 \
             HAVING SUM(a0) IS NOT NULL OR SUM(a1) IS NOT NULL ORDER BY {}{SHOWN}",
            none(b.1)?,
            a.0,
            none(a.1)?,
            b.0,
            by_keys(by)
        ))
    }

    /// A matrix with its subtotals and its total: (column, whether it is totalled) for each, the sum.
    fn totals(&self, fact: usize, by: &[At], x: &str, blank: bool) -> Result<String, String> {
        let [first, second] = by else {
            return Err("a matrix of other than two columns".into());
        };
        let sum = format!("SUM({x})");
        let having = if blank {
            format!(" HAVING {sum} IS NOT NULL")
        } else {
            String::new()
        };
        let order = format!(
            " ORDER BY s0 DESC, {}, s1 DESC, {}{SHOWN}",
            "g0 ASC NULLS FIRST", "g1 ASC NULLS FIRST"
        );
        let (a, b) = (name(*first), name(*second));
        if by.iter().all(|c| self.path(fact, c.0).is_some()) {
            let from = self.rows(fact, by, &[])?;
            return Ok(format!(
                "SELECT {a} AS g0, {b} AS g1, GROUPING({a}) AS s0, GROUPING({b}) AS s1, {sum} AS a0 \
                 FROM {from} GROUP BY ROLLUP ({a}, {b}){having}{order}"
            ));
        }
        // (a fact counts in several groups, and once in their total)
        let (no_a, no_b) = (self.none(*first)?, self.none(*second)?);
        let both = self.rows(fact, by, &[])?;
        let one = self.rows(fact, &[*first], &[])?;
        Ok(format!(
            "SELECT g0, g1, s0, s1, a0 FROM (\
             SELECT {a} AS g0, 0 AS s0, {b} AS g1, 0 AS s1, {sum} AS a0 FROM {both} GROUP BY {a}, {b} UNION ALL \
             SELECT {a} AS g0, 0 AS s0, {no_b} AS g1, 1 AS s1, {sum} AS a0 FROM {one} GROUP BY {a} UNION ALL \
             SELECT {no_a} AS g0, 1 AS s0, {no_b} AS g1, 1 AS s1, {sum} AS a0 FROM t{fact}) AS u \
             WHERE a0 IS NOT NULL{order}"
        ))
    }

    // --- measures over other days ------------------------------------------------------------

    /// What a question of dates starts from.
    fn dates(&self, v: &View, a: &Ask) -> Result<Dates, String> {
        let fact = self.fact(v)?;
        let days = v.days.as_ref().ok_or("no calendar")?;
        let date = self.place(&days.date.name)?;
        let year = self.place(&days.year.name)?;
        let month = self.place(&days.month.name)?;
        let period = match a.grain {
            Grain::Day => date,
            Grain::Week => self.place(&days.week.name)?,
            Grain::Month => month,
        };
        let path = self.path(fact, date.0).ok_or("no way to the calendar")?;
        let [(own, to)] = path.as_slice() else {
            return Err("a calendar behind another table".into());
        };
        if *to != date || self.orphans(fact, date)? {
            return Err("facts without a day of the calendar".into());
        }
        let num = |i: usize| self.place(&v.nums.get(i % v.nums.len().max(1)).ok_or("no numbers")?.column);
        let x = num(a.num)?;
        let second = a.by.first().and_then(|i| v.by.get(*i));
        let second = second.map(|f| self.place(&f.name)).transpose()?;
        // the facts have their day: they are grouped by it, and the calendar joined to the days
        let read: Vec<At> = second.into_iter().collect();
        let g = if self.early == Early::Never {
            let rows = self.rows(fact, &read, &[])?;
            let (s, by) = match second {
                Some(c) => (format!(", {} AS s", name(c)), format!(", {}", name(c))),
                None => (String::new(), String::new()),
            };
            let own = name(*own);
            format!(
                "g AS (SELECT {own} AS d{s}, SUM({}) AS v FROM {rows} GROUP BY {own}{by})",
                self.measured(v, a.num)?.0
            )
        } else {
            let by = [&[*own], read.as_slice()].concat();
            let g = self.groups(fact, &by, &[self.measured(v, a.num)?.2], &[])?;
            let s = if second.is_some() { ", g1 AS s" } else { "" };
            format!("g AS (SELECT g0 AS d{s}, a0 AS v FROM ({g}) AS e)")
        };
        let nullable = match second {
            Some(c) => {
                let of = self.column(c)?;
                // (a member above the depth of an ancestor has none)
                let above = matches!(of.words, Words::Ancestor { depth, .. } if depth > 0);
                above || of.blanks > 0 || (c.0 != fact && self.orphans(fact, c)?)
            }
            None => false,
        };
        let c = format!(
            "c AS (SELECT {} AS d, {} AS y, {} AS m, {} AS p FROM t{})",
            name(date),
            name(year),
            name(month),
            name(period),
            date.0
        );
        Ok(Dates {
            g,
            c,
            x,
            second: second.is_some(),
            nullable,
            none: format!("CAST(NULL AS {})", self.sum_type(x)?),
        })
    }

    /// The last `SELECT` of a question of dates: `w` has the keys, the plain sum and the other days'.
    fn dated_end(second: bool, value: &str) -> String {
        let (keys, order) = if second {
            ("p AS g0, s AS g1", "g0 ASC NULLS FIRST, g1 ASC NULLS FIRST")
        } else {
            ("p AS g0", "g0 ASC NULLS FIRST")
        };
        format!(
            "SELECT g0{}, a0, a1 FROM (SELECT {keys}, a0, {value} AS a1 FROM w) AS z \
             WHERE a0 IS NOT NULL OR a1 IS NOT NULL ORDER BY {order}{SHOWN}",
            if second { ", g1" } else { "" }
        )
    }

    /// A measure over other days: the facts by day, then windows over the days, or the days of
    /// another period joined.
    fn dated(&self, v: &View, a: &Ask, kind: Dated) -> Result<String, String> {
        let q = self.dates(v, a)?;
        let (g, c, none) = (&q.g, &q.c, &q.none);
        let s = if q.second { ", s" } else { "" };
        let end = |value: &str| Self::dated_end(q.second, value);
        let double = |x: &str| format!("CAST({x} AS DOUBLE)");
        // rows of two sources side by side, without a join on a key that may be blank
        let both = |plain: &str, other: &str| {
            format!(
                "w AS (SELECT p{s}, SUM(a0) AS a0, SUM(a1) AS a1 FROM (SELECT p{s}, a0, {none} AS a1 FROM ({plain}) AS l \
                 UNION ALL SELECT p{s}, {none} AS a0, a1 FROM ({other}) AS r) AS u GROUP BY p{s})"
            )
        };
        let plain = if a.grain == Grain::Day {
            format!("SELECT d AS p{s}, v AS a0 FROM g")
        } else {
            format!("SELECT p{s}, SUM(v) AS a0 FROM g JOIN c ON g.d = c.d GROUP BY p{s}")
        };
        // every day of every member, with its sum: what a window needs to have no holes
        let dense = if !q.second {
            "f AS (SELECT c.d, c.y, c.m, c.p, g.v FROM c LEFT JOIN g ON c.d = g.d)".to_string()
        } else if q.nullable {
            format!(
                "f AS (SELECT d, y, m, p, s, SUM(v) AS v FROM (SELECT d, y, m, p, s, {none} AS v FROM c CROSS JOIN \
                 (SELECT DISTINCT s FROM g) AS k UNION ALL SELECT c.d, y, m, p, s, v FROM g JOIN c ON g.d = c.d) AS u \
                 GROUP BY d, y, m, p, s)"
            )
        } else {
            "f AS (SELECT c.d, c.y, c.m, c.p, k.s, g.v FROM c CROSS JOIN (SELECT DISTINCT s FROM g) AS k \
             LEFT JOIN g ON c.d = g.d AND k.s = g.s)"
                .to_string()
        };
        // (it rolls no exact decimals)
        let value = if self.dialect == Dialect::Polars {
            double("v")
        } else {
            "v".into()
        };
        let part = |more: &str| match (q.second, more) {
            (true, "") => "PARTITION BY s ".to_string(),
            (true, m) => format!("PARTITION BY s, {m} "),
            (false, "") => String::new(),
            (false, m) => format!("PARTITION BY {m} "),
        };
        let window = |over: &str| {
            if a.grain == Grain::Day {
                format!("w AS (SELECT p{s}, v AS a0, SUM({value}) OVER ({over}) AS a1 FROM f)")
            } else {
                // the value of a period is that of its last day
                format!(
                    "w AS (SELECT p{s}, SUM(v) AS a0, MAX(CASE WHEN d = e THEN a1 END) AS a1 FROM \
                     (SELECT p{s}, d, v, MAX(d) OVER (PARTITION BY p) AS e, SUM({value}) OVER ({over}) AS a1 \
                     FROM f) AS i GROUP BY p{s})"
                )
            }
        };
        let to_date = format!(
            "{}ORDER BY d ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW",
            part("y")
        );
        let rolling = |n: u16| {
            format!(
                "{}ORDER BY d ROWS BETWEEN {} PRECEDING AND CURRENT ROW",
                part(""),
                n - 1
            )
        };
        // the days whose value is another day's, or the months another month's
        let from_before = |unit: &str| {
            let shifted = if a.grain == Grain::Day {
                format!(
                    "SELECT c.d AS p{s}, v AS a1 FROM c JOIN g ON g.d = {}",
                    Self::before("c.d", unit)
                )
            } else {
                let next = match unit {
                    "year" => "b.p + 100",
                    _ => "CASE WHEN b.p % 100 = 12 THEN b.p + 89 ELSE b.p + 1 END",
                };
                format!(
                    "SELECT {next} AS p{s}, a0 AS a1 FROM ({plain}) AS b WHERE {next} <= (SELECT MAX(p) FROM c)"
                )
            };
            both(&plain, &shifted)
        };
        Ok(match kind {
            Dated::ToDate => format!("WITH {g}, {c}, {dense}, {} {}", window(&to_date), end("a1")),
            Dated::Average(n) => format!(
                "WITH {g}, {c}, {dense}, {} {}",
                window(&rolling(n)),
                end(&self.fixed(format!("{} / {n}", double("a1")), q.x)?)
            ),
            Dated::Between => format!("WITH {g}, {c}, {dense}, {} {}", window(&rolling(90)), end("a1")),
            Dated::LastYear => format!("WITH {g}, {c}, {} {}", from_before("year"), end("a1")),
            Dated::MonthBefore => format!("WITH {g}, {c}, {} {}", from_before("month"), end("a1")),
            Dated::Growth => format!(
                "WITH {g}, {c}, {} {}",
                from_before("year"),
                end(&format!(
                    "({} - COALESCE({}, 0)) / NULLIF({}, 0)",
                    double("COALESCE(a0, 0)"),
                    double("a1"),
                    double("a1")
                ))
            ),
            Dated::QuarterBefore => {
                let quarter = "y * 4 + EXTRACT(QUARTER FROM d)";
                let other = format!(
                    "SELECT k.p{s}, SUM(b.v) AS a1 FROM (SELECT DISTINCT p, {quarter} AS q FROM c) AS k JOIN \
                     (SELECT {quarter} AS q{s}, SUM(v) AS v FROM (SELECT c.d AS d, y{s}, v FROM g JOIN c ON g.d = c.d) AS i \
                     GROUP BY {quarter}{s}) AS b ON b.q = k.q - 1 GROUP BY k.p{s}"
                );
                format!("WITH {g}, {c}, {} {}", both(&plain, &other), end("a1"))
            }
            Dated::Opening => {
                // the last day of the month before the one that holds the period's first day
                let other = format!(
                    "SELECT k.p{s}, v AS a1 FROM (SELECT p, MIN(d) AS d FROM c GROUP BY p) AS k JOIN g ON g.d = {}",
                    Self::before("DATE_TRUNC('month', k.d)", "day")
                );
                format!("WITH {g}, {c}, {} {}", both(&plain, &other), end("a1"))
            }
            Dated::ToDateGrowth => {
                let inner = window(&to_date);
                let earlier = if a.grain == Grain::Day {
                    format!(
                        "SELECT c.d AS p{s}, a1 FROM c JOIN t ON t.p = {}",
                        Self::before("c.d", "year")
                    )
                } else {
                    format!("SELECT p + 100 AS p{s}, a1 FROM t WHERE p + 100 <= (SELECT MAX(p) FROM c)")
                };
                let t = inner.replacen("w AS (", "t AS (", 1);
                format!(
                    "WITH {g}, {c}, {dense}, {t}, w AS (SELECT p{s}, SUM(a0) AS a0, SUM(a1) AS a1, SUM(a2) AS a2 FROM \
                     (SELECT p{s}, a0, a1, {none} AS a2 FROM t UNION ALL SELECT p{s}, {none} AS a0, {none} AS a1, a1 AS a2 \
                     FROM ({earlier}) AS b) AS u GROUP BY p{s}) {}",
                    end(&format!("{} / NULLIF({}, 0)", double("a1"), double("a2")))
                )
            }
            Dated::Stock => {
                let of = if q.second { "p, s" } else { "p" };
                format!(
                    "WITH {g}, {c}, w AS (SELECT p{s}, SUM(v) AS a0, MAX(CASE WHEN n = 1 THEN v END) AS a1 FROM \
                     (SELECT p{s}, v, ROW_NUMBER() OVER (PARTITION BY {of} ORDER BY g.d DESC) AS n FROM g JOIN c \
                     ON g.d = c.d) AS i GROUP BY p{s}) {}",
                    end("a1")
                )
            }
        })
    }

    /// The day a unit before, a month's last days kept within the month before.
    fn before(day: &str, unit: &str) -> String {
        format!("CAST({day} - INTERVAL '1 {unit}' AS DATE)")
    }

    /// The other natural form of a sum up to each period's last day: the days between two bounds
    /// joined to each period.
    fn dated_by_range(&self, v: &View, a: &Ask, kind: Dated) -> Result<Option<String>, String> {
        let q = self.dates(v, a)?;
        let (g, c) = (&q.g, &q.c);
        let s = if q.second { ", s" } else { "" };
        let (from, value) = match kind {
            Dated::ToDate => (String::new(), "a1".to_string()),
            Dated::Average(n) => (
                format!("CAST(MAX(c.d) - INTERVAL '{} day' AS DATE)", n - 1),
                self.fixed(format!("CAST(a1 AS DOUBLE) / {n}"), q.x)?,
            ),
            Dated::Between => ("CAST(MAX(c.d) - INTERVAL '89 day' AS DATE)".into(), "a1".into()),
            _ => return Ok(None),
        };
        let years = if kind == Dated::ToDate {
            // the year of the period's last day
            "k AS (SELECT e.p, MIN(o.d) AS b, MIN(e.e) AS e, MIN(e.b) AS f FROM (SELECT p, MAX(d) AS e, MIN(d) AS b, \
             MAX(y) AS y FROM c GROUP BY p) AS e JOIN c AS o ON o.y = e.y GROUP BY e.p)"
                .to_string()
        } else {
            format!("k AS (SELECT c.p, {from} AS b, MAX(c.d) AS e, MIN(c.d) AS f FROM c GROUP BY c.p)")
        };
        // (a week that ends in a new year has days before the first one it adds up)
        Ok(Some(format!(
            "WITH {g}, {c}, {years}, w AS (SELECT p{s}, SUM(CASE WHEN d >= f THEN v END) AS a0, \
             SUM(CASE WHEN d >= b THEN v END) AS a1 FROM k JOIN g ON g.d <= k.e AND g.d >= LEAST(k.b, k.f) GROUP BY p{s}) {}",
            Self::dated_end(q.second, &value)
        )))
    }

    /// Blank rows counted; one of the column grouped by replaces the group's own value.
    fn blanks(&self, fact: usize, v: &View, a: &Ask, by: &[At]) -> Result<String, String> {
        let f = self.filter(Kind::Blanks, a.filter, v)?;
        let order = by_keys(by);
        if f.on.0 != fact && by.first() == Some(&f.on) {
            let count = format!("SELECT COUNT(*) AS n FROM {}", self.rows(fact, &[], &[&f])?);
            let on = by.first().copied().ok_or("no column")?;
            return Ok(format!(
                "SELECT g0, n AS a0 FROM ({}) AS m CROSS JOIN ({count}) AS c WHERE n > 0 \
                 ORDER BY {order}{SHOWN}",
                self.members(on)?
            ));
        }
        let g = self.groups(fact, by, &[Made::rows()], &[f])?;
        Ok(format!("{g} ORDER BY {order}{SHOWN}"))
    }

    /// The members of a table that a relationship both ways filters, counted by another's attribute.
    fn crossed(&self, v: &View) -> Result<String, String> {
        let by = self.place(&v.crossed.as_ref().ok_or("nothing crossed")?.by.name)?;
        let links = &self.m.links;
        let both = links.iter().find(|l| l.both).ok_or("no relationship both ways")?;
        let up = links.iter().find(|l| l.from.0 == both.from.0 && l.to.0 == by.0);
        let up = up.ok_or("no way to the attribute")?;
        let label = self
            .table(both.to.0)?
            .columns
            .iter()
            .position(|c| c.usage == Use::Group);
        let counted = name((both.to.0, label.ok_or("nothing to count")?));
        let key = name(by);
        let source = if self.early == Early::Never {
            format!("t{}", both.from.0)
        } else {
            let pairs = format!("{}, {}", name(both.from), name(up.from));
            format!("(SELECT DISTINCT {pairs} FROM t{}) AS f", both.from.0)
        };
        Ok(format!(
            "SELECT {key} AS g0, COUNT(DISTINCT {counted}) AS a0 FROM {source} JOIN t{} ON {} = {} \
             JOIN t{} ON {} = {} GROUP BY {key} ORDER BY {}{SHOWN}",
            both.to.0,
            name(both.from),
            name(both.to),
            up.to.0,
            name(up.from),
            name(up.to),
            by_keys(&[by])
        ))
    }
}

/// The order of the keys, blanks first.
fn by_keys(by: &[At]) -> String {
    let keys = (0..by.len()).map(|i| format!("g{i} ASC NULLS FIRST"));
    keys.collect::<Vec<String>>().join(", ")
}

/// Conditions joined, after `word`; nothing for none.
fn clause(word: &str, conditions: &[&str]) -> String {
    if conditions.is_empty() {
        String::new()
    } else {
        format!("{word}{}", conditions.join(" AND "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_unseen::{asks, models};

    /// Every text of some seeds: (question, dialect, SQL or why there is none).
    fn drawn() -> Vec<(Kind, Dialect, Result<Forms, String>)> {
        let mut all = Vec::new();
        for seed in [1, 2, 3, 77] {
            for m in models::KINDS
                .iter()
                .filter_map(|k| models::model(k, seed, 100_000))
            {
                for (at, a) in asks::queries(m.kind, &m.views, seed) {
                    all.extend(Dialect::ALL.map(|d| (a.kind, d, texts(&m, at, &a, d))));
                }
            }
        }
        all
    }

    #[test]
    fn every_kind_of_question_has_a_text_for_every_engine() {
        let all = drawn();
        for kind in Kind::ALL {
            for d in Dialect::ALL {
                let has = all.iter().any(|(k, e, t)| (*k, *e) == (kind, d) && t.is_ok());
                assert!(has, "{kind:?} {d:?}");
            }
        }
        // what has none says why, and it is rare
        let none: Vec<_> = all
            .iter()
            .filter_map(|(k, _, t)| Some((k, t.as_ref().err()?)))
            .collect();
        assert!(none.len() * 50 < all.len(), "{none:?}");
    }

    /// Every measure over other days has a text for every engine, by day, by week and by month; a week is
    /// that of the calendar, and the models of the other questions have none.
    #[test]
    fn every_question_of_dates_has_a_text_for_every_engine() {
        let mut asked = std::collections::BTreeMap::new();
        for seed in [1, 2, 3, 77] {
            for m in models::KINDS
                .iter()
                .filter_map(|k| models::model(k, seed, 100_000))
            {
                let plain = asks::queries(m.kind, &m.views, seed);
                let m = models::with_weeks(m);
                assert_eq!(plain, asks::queries(m.kind, &m.views, seed), "{}", m.kind);
                for (at, a) in asks::dated(m.kind, &m.views, seed) {
                    let dax = asks::text(&a, &m.views[at]);
                    assert_eq!(a.grain == Grain::Week, dax.contains("[Week]"), "{dax}");
                    for d in Dialect::ALL {
                        let known: &mut (usize, usize) = asked.entry((a.kind, d)).or_default();
                        match texts(&m, at, &a, d) {
                            Ok(_) => known.0 += 1,
                            Err(_) => known.1 += 1,
                        }
                    }
                }
            }
        }
        assert_eq!(asked.len(), Dated::ALL.len() * Dialect::ALL.len());
        // (some facts have days the calendar lacks)
        assert!(asked.values().all(|(some, none)| some > none), "{asked:?}");
    }

    /// The DAX filters the combinations of both columns; so must the SQL, at the same number of rows.
    #[test]
    fn a_filter_on_a_measure_asks_the_same_in_dax_and_sql() {
        let mut seen = 0;
        for m in models::KINDS.iter().filter_map(|k| models::model(k, 5, 100_000)) {
            for (at, a) in asks::queries(m.kind, &m.views, 5) {
                if a.kind != Kind::Above {
                    continue;
                }
                let dax = asks::text(&a, &m.views[at]);
                let (_, after) = dax.split_once("[v] > ").unwrap();
                let least = after.split_once(')').unwrap().0;
                let sql = texts(&m, at, &a, Dialect::DuckDb).unwrap().all.remove(0);
                assert!(sql.contains(&format!("a1 > {least} AND")), "{dax}\n{sql}");
                assert!(!sql.contains("PARTITION BY"), "{sql}");
                seen += 1;
            }
        }
        assert!(seen > 0);
    }

    /// Whoever adds up facts by what a dimension says may group them by its key first; what reads the
    /// facts alone, or needs all the rows of a group at once, has no such text.
    #[test]
    fn a_question_over_a_join_is_also_asked_grouped_first() {
        let m = models::model("ledger", 5, 100_000).unwrap();
        let v = &m.views[0];
        let by = |far: bool| {
            let reach = if far { asks::Reach::Far } else { asks::Reach::Fact };
            v.by.iter().position(|f| f.reach == reach).unwrap()
        };
        let mut a = asks::queries(m.kind, &m.views, 5).remove(0).1;
        let mut of = |kind: Kind, far: bool| {
            (a.kind, a.by) = (kind, vec![by(far)]);
            texts(&m, 0, &a, Dialect::DuckDb).unwrap()
        };
        let far = of(Kind::By1, true);
        assert!(far.all.len() > far.joined, "{far:?}");
        // the facts are read under the first GROUP BY, the dimension after it
        let early = &far.all[far.joined];
        let (inner, after) = early.split_once(") AS f").unwrap();
        assert!(inner.contains("GROUP BY") && !inner.contains("JOIN"), "{early}");
        assert!(after.contains("JOIN") && after.contains("GROUP BY"), "{early}");
        assert_eq!(of(Kind::By1, false).all.len(), 1);
        assert_eq!(of(Kind::Middle, true).all.len(), 1);
    }

    /// A measure that leaves out the marked rows does so in SQL too, but the last day of a month is that of its
    /// last row, marked or not.
    #[test]
    fn a_measure_leaves_out_the_marked_rows() {
        let m = models::model("gauges", 5, 100_000).unwrap();
        let mark = format!("{} IS NULL", name(m.marks[0]));
        let v = &m.views[0];
        let mut a = asks::queries(m.kind, &m.views, 5).remove(0).1;
        a.by = vec![0, 1];
        a.num = v.nums.iter().position(|n| n.measure.is_some()).unwrap();
        let mut of = |kind: Kind| {
            a.kind = kind;
            assert!(
                !asks::text(&a, v).contains("SUM("),
                "the measure is asked by its name"
            );
            texts(&m, 0, &a, Dialect::DuckDb).unwrap().all.remove(0)
        };
        let (_, after) = of(Kind::By2)
            .split_once(" FROM ")
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .unwrap();
        assert!(after.contains(&mark), "{after}");
        let last = of(Kind::Closing);
        assert!(last.contains(&format!("CASE WHEN {mark}")), "{last}");
        assert!(!last.contains(&format!("WHERE {mark}")), "{last}");
        // a member with marked rows alone has a rank all the same
        let rank = of(Kind::Rank);
        assert!(!rank.contains(&format!("WHERE {mark}")), "{rank}");
        // the count that keeps it is no column of the union with the members: no engine would take the text
        a.kind = Kind::Rank;
        let mut joined = 0;
        for i in 0..v.by.len() {
            a.by = vec![i];
            let rank = texts(&m, 0, &a, Dialect::DuckDb).unwrap().all.remove(0);
            if let Some((groups, _)) = rank.split_once(" UNION ALL ") {
                joined += 1;
                assert!(groups.contains("COUNT(*) AS a1"), "{groups}");
                assert!(groups.contains("(SELECT g0, a0 FROM (SELECT"), "{groups}");
            }
        }
        assert!(joined > 0, "no column of another table");
    }

    /// `TOPN` keeps the rows equal to its last one: where the columns shown cannot tell the rows apart, the SQL
    /// ranks instead of cutting.
    #[test]
    fn the_largest_rows_keep_those_equal_to_the_last() {
        let text = |kind: &str| {
            let m = models::model(kind, 5, 10_000_000).unwrap();
            let mut a = asks::queries(m.kind, &m.views, 5).remove(0).1;
            (a.kind, a.id) = (Kind::TopRows, 0);
            texts(&m, 0, &a, Dialect::DuckDb).unwrap().all.remove(0)
        };
        // two columns of few values, then an identifier
        assert!(text("zones").contains("RANK()"));
        assert!(!text("events").contains("RANK()"));
        // blanks may make equal rows even there: the text that ranks is tried beside the one that cuts
        let m = models::model("events", 5, 10_000_000).unwrap();
        let mut a = asks::queries(m.kind, &m.views, 5).remove(0).1;
        (a.kind, a.id) = (Kind::TopRows, 0);
        let all = texts(&m, 0, &a, Dialect::DuckDb).unwrap().all;
        assert!(all.iter().any(|t| t.contains("RANK()")));
    }

    /// `TOPN` gives the rows without a number too when fewer have one than it is asked for: the text that ranks
    /// must not stop at the least number there.
    #[test]
    fn the_largest_rows_keep_the_blank_ones_when_numbers_are_few() {
        let mut seen = [0; 2];
        for m in models::KINDS.iter().filter_map(|k| models::model(k, 5, 100_000)) {
            for (at, v) in m.views.iter().enumerate() {
                for (num, n) in v.nums.iter().enumerate() {
                    let w = Writer {
                        m: &m,
                        dialect: Dialect::DuckDb,
                        early: Early::Never,
                        listed: false,
                    };
                    let c = w.column(w.place(&n.column).unwrap()).unwrap();
                    let blank = c.blanks > 0 || c.blanks_by.is_some();
                    let mut a = asks::queries(m.kind, &m.views, 5).remove(0).1;
                    (a.kind, a.num) = (Kind::TopRows, num);
                    for d in Dialect::ALL {
                        let all = texts(&m, at, &a, d).unwrap().all;
                        let ranked: Vec<_> = all.iter().filter(|t| t.contains("RANK()")).collect();
                        assert!(!ranked.is_empty(), "{all:?}");
                        for t in ranked {
                            assert_eq!(t.contains("COUNT(a0)"), blank, "{}: {t}", m.kind);
                            seen[usize::from(blank)] += 1;
                        }
                    }
                }
            }
        }
        assert!(seen.iter().all(|n| *n > 0), "{seen:?}");
    }

    /// The facts of a member its table lacks have to stay, under the blank: only an outer join keeps
    /// them; where every key is known, the engines get the inner join.
    /// The filter of the DAX is one on both columns: the SQL counts the rows of each of their combinations.
    #[test]
    fn a_filter_on_a_measure_counts_the_rows_of_each_combination() {
        let mut met = 0;
        for (_, _, texts) in drawn().into_iter().filter(|(k, ..)| *k == Kind::Above) {
            for t in texts.unwrap().all {
                assert!(t.contains("WHERE a1 > ") && !t.contains("PARTITION BY"), "{t}");
                met += 1;
            }
        }
        assert!(met > 0);
    }

    #[test]
    fn facts_without_a_member_stay_in_the_answer() {
        let from = |kind: &str, table: &str, filters: &[Filter]| {
            let filters: Vec<&Filter> = filters.iter().collect();
            let m = models::model(kind, 5, 100_000).unwrap();
            let w = Writer {
                m: &m,
                dialect: Dialect::DuckDb,
                early: Early::Never,
                listed: false,
            };
            let of = |n: &str| m.tables.iter().position(|t| t.name == n).unwrap();
            let fact = w.fact(&m.views[0]).unwrap();
            w.rows(fact, &[(of(table), 2)], &filters).unwrap()
        };
        assert!(from("claims", "Policy", &[]).contains(" LEFT JOIN "));
        assert!(!from("ledger", "Chart of accounts", &[]).contains("LEFT"));
        // a condition on the members that no blank passes drops those facts anyway
        let on = (1, 2);
        let strict = |blank| {
            [Filter {
                on,
                text: "c1_2 = 'x'".into(),
                blank,
            }]
        };
        assert!(!from("claims", "Policy", &strict(false)).contains("LEFT"));
        assert!(from("claims", "Policy", &strict(true)).contains("LEFT"));
    }

    /// The members of a calendar hold a blank when only an inactive relationship has rows without a day.
    #[test]
    fn an_inactive_relationship_gives_its_table_a_blank_member() {
        let mut m = models::model("tasks", 5, 100_000).unwrap();
        let days = m.calendar.unwrap();
        let members = |m: &Model| {
            let dialect = Dialect::DuckDb;
            let (early, listed) = (Early::Never, false);
            let w = Writer {
                m,
                dialect,
                early,
                listed,
            };
            w.members((days, 0)).unwrap()
        };
        assert!(members(&m).contains("UNION"));
        m.links.retain(|l| l.active);
        assert!(!members(&m).contains("UNION"));
    }

    /// A fact that several rows of a table go with counts once for each of its groups.
    #[test]
    fn a_fact_behind_several_rows_is_joined_to_distinct_ones() {
        let m = models::model("zones", 5, 100_000).unwrap();
        let w = Writer {
            m: &m,
            dialect: Dialect::DuckDb,
            early: Early::Never,
            listed: false,
        };
        let coverage = m.tables.iter().position(|t| t.name == "Coverage").unwrap();
        let fact = w.fact(&m.views[0]).unwrap();
        let from = w.rows(fact, &[(coverage, 1)], &[]).unwrap();
        assert!(from.contains("SELECT DISTINCT"), "{from}");
    }

    /// A blank compares as zero: a range around zero takes it, one above does not.
    #[test]
    fn a_range_that_holds_zero_takes_the_blanks() {
        let mut m = models::model("sensors", 5, 100_000).unwrap();
        let v = m.views.remove(0);
        let w = Writer {
            m: &m,
            dialect: Dialect::DuckDb,
            early: Early::Never,
            listed: false,
        };
        let quality = v.by.iter().position(|f| f.name.ends_with("[Quality]")).unwrap();
        let range = |from, to| {
            w.filter(
                Kind::Between,
                Where {
                    on: quality,
                    from,
                    to,
                },
                &v,
            )
            .unwrap()
        };
        // (its values go from -3 to 8)
        assert!(range(0, 8).blank);
        assert!(!range(5, 8).blank);
    }
}
