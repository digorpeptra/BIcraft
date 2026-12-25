//! The questions of the unseen-data bench ([`super::asks`]) as SQL, for the other engines of
//! `cargo xtask open-bench`: written from the same drawn [`Ask`] as the DAX, never from the DAX.
//!
//! The answer has to be the one DAX defines, so the text says what DAX leaves unsaid: a key the
//! dimension lacks groups with its blanks, a blank counts as a value of a distinct count, compares as
//! zero and sorts before every value, a fixed decimal stays one through an average, a group whose every value is blank has no
//! row, and a fact reached through several rows counts once. An inner join stands wherever the
//! model's keys make it the same as the outer one, and a question that adds up reads its facts once.
//! Where two forms are natural, both are written.
//!
//! Tables are `t<place>` and columns `c<table>_<place>`: no name is quoted, none is ambiguous.
//!
//! Role: create query sql (test)

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::asks::{self, Ask, Dated, Grain, Kind, View, Where};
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

/// A column: its table and its place there.
type At = (usize, usize);

fn name((t, c): At) -> String {
    format!("c{t}_{c}")
}

/// A condition on a column, and whether a blank passes it.
struct Filter {
    on: At,
    text: String,
    blank: bool,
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

/// Writes the SQL of one model.
struct Writer<'a> {
    m: &'a Model,
    dialect: Dialect,
}

/// The SQL of the question `a` over view `at` of `m`, in each form somebody who knows the engine would
/// try: the bench keeps the faster one. An error says what has no text.
pub fn texts(m: &Model, at: usize, a: &Ask, dialect: Dialect) -> Result<Vec<String>, String> {
    let view = m.views.get(at).ok_or("no such view")?;
    let w = Writer { m, dialect };
    let mut all = vec![w.text(view, a)?];
    all.extend(w.other(view, a)?);
    if let Kind::Dated(d) = a.kind {
        all.extend(w.dated_by_range(view, a, d)?);
    }
    Ok(all)
}

/// The tables of `m` for a reader of its files: names, files, and what each column holds.
pub fn tables(m: &Model) -> Value {
    let column = |t: usize, table: &Table, (i, c): (usize, &Column)| {
        json!({
            "name": name((t, i)),
            "dax": table.field_name(c),
            "type": c.words.m_type(),
            // pairs equal but for the case of ASCII letters are one value of the model
            "fold": matches!(c.words, Words::Text { style: Style::Twins, .. }),
            // a relationship joins by it
            "key": c.usage == Use::Key,
            "distinct": c.words.distinct(Model::codes_of(table, c)).min(table.rows),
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

    /// Whether every key of `from` is one of `to`'s: the inner join keeps every row.
    fn whole(&self, from: At, to: At) -> Result<bool, String> {
        let (key, rows) = (self.column(from)?, self.table(to.0)?.rows);
        let known = match key.codes {
            Codes::With(_) | Codes::Run | Codes::Row => false,
            // the day of a moment: the last one may fall past the calendar
            Codes::Over(of, n) => {
                let moments = self.column((from.0, of))?.card;
                moments.saturating_sub(1) / n.max(1) < rows
            }
            _ => key.card <= rows,
        };
        Ok(known && key.blanks == 0)
    }

    /// The rows of the facts, joined to what `columns` and `filters` read, once the filters pass:
    /// `t0 JOIN t1 ON … WHERE …`.
    fn rows(&self, fact: usize, columns: &[At], filters: &[Filter]) -> Result<String, String> {
        let mut joins = String::new();
        let mut wheres: Vec<&str> = Vec::new();
        let mut joined = vec![fact];
        // (key of the facts, the rows between, columns, conditions) of the tables behind several rows
        let mut bridges: BTreeMap<usize, (Vec<At>, Vec<&str>)> = BTreeMap::new();
        let read = columns.iter().map(|c| (*c, None));
        for (at, filter) in read.chain(filters.iter().map(|f| (f.on, Some(f)))) {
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
                let strict = |f: &Filter| {
                    let on = self.path(fact, f.on.0).unwrap_or_default();
                    !f.blank && on.iter().any(|(_, t)| t.0 == to.0)
                };
                let inner = self.whole(from, to)? || filters.iter().any(strict);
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
        Ok(format!("t{fact}{joins}{}", clause(" WHERE ", &wheres)))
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
    fn groups(
        &self,
        fact: usize,
        by: &[At],
        values: &[String],
        filters: &[Filter],
    ) -> Result<String, String> {
        let rows = self.rows(fact, by, filters)?;
        let keys: Vec<String> = by.iter().map(|c| name(*c)).collect();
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
        Ok(format!("SELECT {} FROM {rows}{group}", out.join(", ")))
    }

    /// A value as SQL writes it.
    fn literal(c: &Column, code: u64) -> String {
        let mut cell = String::new();
        c.words.write(code, &mut cell);
        match &c.words {
            Words::Day { .. } | Words::Monday(_) => format!("DATE '{cell}'"),
            Words::Moment { .. } => format!("TIMESTAMP '{}'", cell.replace('T', " ")),
            Words::Text {
                style: Style::Twins, ..
            } => quoted(&cell.to_ascii_lowercase()),
            Words::Flag => cell.to_uppercase(),
            // (compared as the exact number it is)
            Words::Money { .. } => format!("CAST({cell} AS DECIMAL(18, 4))"),
            // (as a floating-point number, not an exact decimal of many digits)
            Words::Real { .. } => format!("{:e}", cell.parse::<f64>().unwrap_or(0.0)),
            w if w.is_text() => quoted(&cell),
            _ => cell,
        }
    }

    /// The filter a drawn query puts on a column.
    fn filter(&self, kind: Kind, w: Where, v: &View) -> Result<Filter, String> {
        let field = v.by.get(w.on).ok_or("no column to filter")?;
        let on = self.place(&field.name)?;
        let c = self.column(on)?;
        let samples = Model::samples(self.table(on.0)?, c);
        let at = |i: usize| {
            let code = samples.get(i).ok_or("too few values to filter by")?.0;
            Ok::<_, String>((code, Self::literal(c, code)))
        };
        let n = name(on);
        let or_blank = |text: String| format!("({text} OR {n} IS NULL)");
        let (text, blank) = match kind {
            Kind::Between => {
                let (from, to) = (at(w.from)?, at(w.to)?);
                let range = format!("{n} >= {} AND {n} < {}", from.1, to.1);
                // a blank compares as zero
                if low(c, from.0) <= 0.0 && low(c, to.0) > 0.0 {
                    (or_blank(range), true)
                } else {
                    (format!("({range})"), false)
                }
            }
            Kind::Contains => {
                let piece = field.piece.as_deref().unwrap_or("1");
                // (its categories are no texts)
                let text = if self.dialect == Dialect::Polars {
                    format!("CAST({n} AS VARCHAR)")
                } else {
                    n.clone()
                };
                (format!("{text} LIKE '%{piece}%'"), false)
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
            Ok(low(c, 0).abs().max(low(c, last).abs()))
        };
        Ok(most(x)? * most(y)? * self.table(x.0)?.rows as f64 > i64::MAX as f64)
    }

    /// `SUM(x) / SUM(y)`, blank over zero: a fixed decimal over another kind of number is one too.
    fn ratio(&self, x: At, y: At) -> Result<String, String> {
        let ratio = format!("CAST(SUM({}) AS DOUBLE) / NULLIF(SUM({}), 0)", name(x), name(y));
        if self.column(y)?.words.m_type() == "Currency.Type" {
            return Ok(ratio);
        }
        self.fixed(ratio, x)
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
                _ => !self.whole(l.from, l.to)?,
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
            if !self.whole(from, to)? {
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
        let sum = format!("SUM({x})");
        let rows = "COUNT(*)".to_string();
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
        let plain = |by: &[At], values: &[String], filters: &[Filter], may_miss: bool| {
            let having = match values {
                [one] if may_miss => format!(" HAVING {one} IS NOT NULL"),
                _ => String::new(),
            };
            let order = if by.is_empty() {
                String::new()
            } else {
                format!(" ORDER BY {}{SHOWN}", by_keys(by))
            };
            let groups = self.groups(fact, by, values, filters)?;
            Ok::<_, String>(format!("{groups}{having}{order}"))
        };

        match a.kind {
            Kind::Card => plain(
                &[],
                &[sum, self.fixed(format!("AVG({y})"), yc)?, rows],
                &[],
                false,
            ),
            Kind::By1 => plain(&by, &[sum, rows], &[], false),
            Kind::By2 | Kind::By3 | Kind::By4 | Kind::Crossing => plain(&by, &[sum], &[], blank(xc)?),
            Kind::List | Kind::Between | Kind::Contains | Kind::Without | Kind::Filled => {
                plain(&by, &[sum], &[self.filter(a.kind, a.filter, v)?], blank(xc)?)
            }
            Kind::TwoFilters => {
                let mut both = vec![self.filter(Kind::List, a.filter, v)?];
                if a.also.on != a.filter.on {
                    both.push(self.filter(Kind::Between, a.also, v)?);
                }
                plain(&by, &[sum], &both, blank(xc)?)
            }
            Kind::Best501 | Kind::Through => {
                let values = if a.kind == Kind::Through {
                    vec![sum]
                } else {
                    vec![sum, rows]
                };
                let groups = self.groups(fact, &by, &values, &[])?;
                let having = if a.kind == Kind::Through && blank(xc)? {
                    format!(" HAVING SUM({x}) IS NOT NULL")
                } else {
                    String::new()
                };
                Ok(format!(
                    "{groups}{having} ORDER BY a0 DESC NULLS LAST, {}{SHOWN}",
                    by_keys(&by)
                ))
            }
            Kind::Totals => self.totals(fact, &by, xc),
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
                let mut g = self.groups(fact, &[first], &[sum], &[])?;
                if first.0 != fact {
                    let members = self.members(first)?;
                    g = format!(
                        "SELECT g0, SUM(a0) AS a0 FROM ({g} UNION ALL SELECT g0, CAST(NULL AS {}) AS a0 \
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
                let g = self.groups(fact, &[month, date], &[sum], &[])?;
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
                plain(&by, &[count], &[], false)
            }
            Kind::Ratio => plain(&by, &[self.ratio(xc, yc)?], &[], true),
            Kind::Share => {
                let first = some()?;
                let total = if behind(&first) {
                    format!("(SELECT {sum} FROM t{fact})")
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
                &[format!("SUM({})", self.product(xc, yc)?)],
                &[],
                blank(xc)? || blank(yc)?,
            ),
            Kind::Related => {
                let price = v.prices.get(a.price % v.prices.len().max(1)).ok_or("no price")?;
                let price = self.place(price)?;
                let mut read = by.clone();
                read.push(price);
                let from = self.rows(fact, &read, &[])?;
                let first = some()?;
                let value = format!("SUM({})", self.product(xc, price)?);
                Ok(format!(
                    "SELECT {} AS g0, {value} AS a0 FROM {from} GROUP BY {} \
                     HAVING {value} IS NOT NULL ORDER BY {}{SHOWN}",
                    name(first),
                    name(first),
                    by_keys(&[first])
                ))
            }
            Kind::RowsWhere | Kind::RowCase => {
                let c = self.column(yc)?;
                let samples = Model::samples(self.table(yc.0)?, c);
                let middle = samples.get(samples.len() / 2).ok_or("no middle value")?.0;
                let mut test = format!("{y} > {}", Self::literal(c, middle));
                // a blank compares as zero
                let blanks = c.blanks > 0 && low(c, middle) < 0.0;
                if blanks {
                    test = format!("({test} OR {y} IS NULL)");
                }
                if a.kind == Kind::RowCase {
                    return plain(
                        &by,
                        &[format!("SUM(CASE WHEN {test} THEN {x} ELSE 0 END)")],
                        &[],
                        blank(xc)?,
                    );
                }
                let where_ = Filter {
                    on: yc,
                    text: test,
                    blank: blanks,
                };
                plain(&by, &[sum], &[where_], blank(xc)?)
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
                    format!("MIN({x})"),
                    format!("MAX({x})"),
                    self.fixed(format!("AVG({x})"), xc)?,
                ];
                let g = self.groups(fact, &by, &least, &[])?;
                let having = if blank(xc)? {
                    format!(" HAVING COUNT({x}) > 0")
                } else {
                    String::new()
                };
                Ok(format!("{g}{having} ORDER BY {}{SHOWN}", by_keys(&by)))
            }
            Kind::Middle => {
                let x = self.real(xc)?;
                let most = if self.dialect == Dialect::DuckDb {
                    format!("QUANTILE_CONT({x}, 0.9)")
                } else {
                    format!("PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY {x})")
                };
                let g = self.groups(fact, &by, &[self.fixed(format!("MEDIAN({x})"), xc)?, most], &[])?;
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
                plain(&by, &[self.fixed(spread, xc)?], &[], blank(xc)?)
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
                let other = format!(
                    "SELECT {} AS g0, SUM({x}) AS a0 FROM t{fact} LEFT JOIN t{} ON {} = {} GROUP BY {}",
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
                let other = self.groups(z.0, &by, &[format!("SUM({})", name(z))], &[])?;
                self.side_by_side(&by, (&g, xc), (&other, z))
            }
            Kind::Crossed => self.crossed(v),
            Kind::Dated(d) => self.dated(v, a, d),
            Kind::Tree => {
                let t = v.tree.as_ref().ok_or("no tree")?;
                let mut tables = self.m.tables.iter().enumerate();
                let path = tables.find_map(|(i, t)| {
                    let c = t.columns.iter().position(|c| matches!(c.words, Words::Path(_)))?;
                    Some((i, c))
                });
                let path = path.ok_or("no path")?;
                let mut read = by.clone();
                read.push(path);
                let from = self.rows(fact, &read, &[])?;
                let first = some()?;
                Ok(format!(
                    "SELECT {} AS g0, {sum} AS a0, SUM(CASE WHEN '|' || {} || '|' LIKE '%|{}|%' THEN {x} END) \
                     AS a1 FROM {from} GROUP BY {} HAVING {sum} IS NOT NULL ORDER BY {}{SHOWN}",
                    name(first),
                    name(path),
                    t.member,
                    name(first),
                    by_keys(&by)
                ))
            }
        }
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
                let x = &v
                    .nums
                    .get(a.num % v.nums.len().max(1))
                    .ok_or("no numbers")?
                    .column;
                let sum = format!("SUM({})", name(self.place(x)?));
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
    fn totals(&self, fact: usize, by: &[At], x: At) -> Result<String, String> {
        let [first, second] = by else {
            return Err("a matrix of other than two columns".into());
        };
        let sum = format!("SUM({})", name(x));
        let having = if self.column(x)?.blanks > 0 {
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
        let rows = self.rows(fact, &read, &[])?;
        let (s, by) = match second {
            Some(c) => (format!(", {} AS s", name(c)), format!(", {}", name(c))),
            None => (String::new(), String::new()),
        };
        let own = name(*own);
        let g = format!(
            "g AS (SELECT {own} AS d{s}, SUM({}) AS v FROM {rows} GROUP BY {own}{by})",
            name(x)
        );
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
            let count = format!("SELECT COUNT(*) AS n FROM {}", self.rows(fact, &[], &[f])?);
            let on = by.first().copied().ok_or("no column")?;
            return Ok(format!(
                "SELECT g0, n AS a0 FROM ({}) AS m CROSS JOIN ({count}) AS c WHERE n > 0 \
                 ORDER BY {order}{SHOWN}",
                self.members(on)?
            ));
        }
        let g = self.groups(fact, by, &["COUNT(*)".to_string()], &[f])?;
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
        Ok(format!(
            "SELECT {key} AS g0, COUNT(DISTINCT {counted}) AS a0 FROM t{} JOIN t{} ON {} = {} \
             JOIN t{} ON {} = {} GROUP BY {key} ORDER BY {}{SHOWN}",
            both.from.0,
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

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

fn number(c: &Column) -> bool {
    matches!(c.words.m_type(), "Int64.Type" | "Currency.Type" | "type number")
}

/// The number of a code, to know on which side of zero it lies; past zero for what is no number.
fn low(c: &Column, code: u64) -> f64 {
    let mut cell = String::new();
    c.words.write(code, &mut cell);
    if number(c) {
        cell.parse().unwrap_or(1.0)
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_unseen::{asks, models};

    /// Every text of some seeds: (question, dialect, SQL or why there is none).
    fn drawn() -> Vec<(Kind, Dialect, Result<Vec<String>, String>)> {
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
                let sql = texts(&m, at, &a, Dialect::DuckDb).unwrap().remove(0);
                assert!(sql.contains(&format!("a1 > {least} AND")), "{dax}\n{sql}");
                assert!(!sql.contains("PARTITION BY"), "{sql}");
                seen += 1;
            }
        }
        assert!(seen > 0);
    }

    /// The facts of a member its table lacks have to stay, under the blank: only an outer join keeps
    /// them; where every key is known, the engines get the inner join.
    /// The filter of the DAX is one on both columns: the SQL counts the rows of each of their combinations.
    #[test]
    fn a_filter_on_a_measure_counts_the_rows_of_each_combination() {
        let mut met = 0;
        for (_, _, texts) in drawn().into_iter().filter(|(k, ..)| *k == Kind::Above) {
            for t in texts.unwrap() {
                assert!(t.contains("WHERE a1 > ") && !t.contains("PARTITION BY"), "{t}");
                met += 1;
            }
        }
        assert!(met > 0);
    }

    #[test]
    fn facts_without_a_member_stay_in_the_answer() {
        let from = |kind: &str, table: &str, filters: &[Filter]| {
            let m = models::model(kind, 5, 100_000).unwrap();
            let w = Writer {
                m: &m,
                dialect: Dialect::DuckDb,
            };
            let of = |n: &str| m.tables.iter().position(|t| t.name == n).unwrap();
            let fact = w.fact(&m.views[0]).unwrap();
            w.rows(fact, &[(of(table), 2)], filters).unwrap()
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
            Writer { m, dialect }.members((days, 0)).unwrap()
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
