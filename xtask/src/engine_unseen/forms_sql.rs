//! The added forms of questions ([`forms`]) as SQL, for the other engines of `cargo xtask open-bench`: written
//! from the drawn question, with the joins, filters and groupings of [`super::Writer`], in each form somebody who
//! knows the engine would try.
//!
//! Role: create query sql (test)

use super::super::forms::{self, Added, Cut, Form, Slicer, Value};
use super::{
    At, Dialect, Early, Filter, Forms, Kind, LISTED, Made, Model, SHOWN, View, Writer, by_keys, name,
};

/// The texts of the question `a` over view `at` of `m`.
pub fn texts(m: &Model, at: usize, a: &Added, dialect: Dialect) -> Result<Forms, String> {
    let view = m.views.get(at).ok_or("no such view")?;
    let mut forms = Forms::default();
    for early in Early::ALL {
        let w = Writer {
            m,
            dialect,
            early,
            listed: false,
        };
        for t in w.added(view, a)? {
            if !forms.all.contains(&t) {
                forms.all.push(t);
            }
        }
        if early == Early::Never {
            forms.joined = forms.all.len();
        }
    }
    Ok(forms)
}

/// The groups `g` in the order of their keys, the first a visual shows.
fn shown(g: &str, by: &[At]) -> String {
    if by.is_empty() {
        g.to_string()
    } else {
        format!("{g} ORDER BY {}{SHOWN}", by_keys(by))
    }
}

/// One page of `rows` in the order of their number, then of their key.
fn page(rows: &str, past: u64) -> String {
    // (the limit last: the bench reads there how many rows make a whole answer)
    format!(
        "{rows} ORDER BY a0 DESC NULLS LAST, g0 ASC NULLS FIRST OFFSET {past} LIMIT {}",
        forms::PAGE
    )
}

impl Writer<'_> {
    /// The texts this writer has for a question.
    fn added(&self, v: &View, a: &Added) -> Result<Vec<String>, String> {
        let fact = self.fact(v)?;
        let by: Vec<At> =
            a.by.iter()
                .map(|f| self.place(&f.name))
                .collect::<Result<_, _>>()?;
        let first = || by.first().copied().ok_or("no column");
        let xc = self.place(
            &v.nums
                .get(a.num % v.nums.len().max(1))
                .ok_or("no numbers")?
                .column,
        )?;
        let x = name(xc);
        let (_, sum_blank, sum) = self.measured(v, a.num)?;
        let rows = Made::rows();
        let plain = self.early == Early::Never;
        Ok(match &a.form {
            Form::Cut(cut) => {
                let c = first()?;
                let own = a.by.first().is_some_and(|f| forms::by_row(f, v));
                let there = Filter {
                    on: c,
                    text: format!("{} IS NOT NULL", name(c)),
                    blank: false,
                };
                let order = format!("ORDER BY a0 DESC NULLS LAST, g0 ASC NULLS FIRST{SHOWN}");
                let mut all = Vec::new();
                if plain {
                    // (where the pieces are made row by row the number is added up as it is)
                    let sum = if own { Made::sum(&x) } else { sum.clone() };
                    let piece = self.piece(cut, &name(c), c)?;
                    all.push(format!(
                        "SELECT {piece} AS g0, COUNT(*) AS a0, {} AS a1 FROM {} GROUP BY {piece} {order}",
                        sum.text,
                        self.rows(fact, &[c], &[&there])?
                    ));
                }
                let sum = if own { Made::sum(&x) } else { sum };
                let g = self.groups(fact, &[c], &[rows, sum], &[there])?;
                let piece = self.piece(cut, "g0", c)?;
                all.push(format!(
                    "SELECT {piece} AS g0, SUM(a0) AS a0, SUM(a1) AS a1 FROM ({g}) AS g GROUP BY {piece} {order}"
                ));
                all
            }
            Form::PageOfRows => {
                let columns: Vec<String> = by
                    .iter()
                    .enumerate()
                    .map(|(i, c)| format!("{} AS g{i}, ", name(*c)))
                    .collect();
                let columns = columns.concat();
                let id = name(first()?);
                vec![
                    page(&format!("SELECT {columns}{x} AS a0 FROM t{fact}"), a.past),
                    // the page's identifiers, then their rows
                    format!(
                        "SELECT {columns}{x} AS a0 FROM t{fact} JOIN (SELECT k FROM ({}) AS o) AS p ON {id} = k \
                         ORDER BY a0 DESC NULLS LAST, g0 ASC NULLS FIRST LIMIT {}",
                        page(
                            &format!("SELECT {id} AS g0, {id} AS k, {x} AS a0 FROM t{fact}"),
                            a.past
                        ),
                        forms::PAGE
                    ),
                ]
            }
            Form::PageOfMembers => {
                vec![page(&self.groups(fact, &by, &[rows, sum], &[])?, a.past)]
            }
            Form::Joins | Form::OneId => {
                let filters = self.slicers(&a.slicers)?;
                let mut all = vec![shown(
                    &self.groups(fact, &by, &[sum.clone(), rows.clone()], &filters)?,
                    &by,
                )];
                if let Some(kept) = self.keys_kept(fact, &by, &filters)? {
                    all.push(shown(&self.groups(fact, &by, &[sum, rows], &kept)?, &by));
                }
                all
            }
            Form::NotHolding => {
                let s = a.slicers.first().ok_or("no text")?;
                let on = self.place(&s.on.name)?;
                let (n, like) = (name(on), self.holding(s, &name(on)));
                let mut tests = vec![format!("({n} IS NULL OR NOT ({like}))")];
                let c = self.column(on)?;
                if c.words.distinct(c.card) <= LISTED {
                    let own = format!("SELECT DISTINCT {n} AS v FROM t{}", on.0);
                    let held = self.holding(s, "v");
                    tests.push(format!(
                        "({n} IS NULL OR {n} NOT IN (SELECT v FROM ({own}) AS l WHERE {held}))"
                    ));
                }
                let of = |text: String| {
                    let blank = true;
                    let filter = Filter { on, text, blank };
                    let g = self.groups(fact, &by, &[sum.clone(), rows.clone()], &[filter])?;
                    Ok::<_, String>(shown(&g, &by))
                };
                tests.into_iter().map(of).collect::<Result<_, _>>()?
            }
            Form::TwoWays => {
                let role = v.roles.first().ok_or("no second way")?;
                let (from, to) = (self.place(&role.from)?, self.place(&role.to)?);
                let filters = self.slicers(&a.slicers)?;
                let g = self.groups(fact, &by, std::slice::from_ref(&sum), &filters)?;
                // the model with the other relationship on
                let mut other = self.m.clone();
                for l in &mut other.links {
                    if l.from.0 == from.0 && l.to == to {
                        l.active = l.from == from;
                    }
                }
                let w = Writer {
                    m: &other,
                    dialect: self.dialect,
                    early: self.early,
                    listed: self.listed,
                };
                let there = w.groups(fact, &by, &[sum], &filters)?;
                vec![self.side_by_side(&by, (&g, xc), (&there, xc))?]
            }
            Form::Measures => {
                let of = |short: bool| {
                    let mut read = Vec::new();
                    let mut values = vec![Made::rows()];
                    for value in &a.values {
                        values.push(self.value(v, fact, value, short, &mut read)?);
                    }
                    let g = self.grouped(fact, &by, &read, &values, &[], false)?;
                    Ok::<_, String>(shown(&g, &by))
                };
                vec![of(false)?, of(true)?]
            }
            Form::RowsOfId | Form::WholeRows => {
                let filters = self.slicers(&a.slicers)?;
                let filters: Vec<&Filter> = filters.iter().collect();
                let columns = by.iter().enumerate();
                let columns: Vec<String> = columns.map(|(i, c)| format!("{} AS g{i}, ", name(*c))).collect();
                vec![format!(
                    "SELECT {}{x} AS a0 FROM {} ORDER BY {}, a0 ASC NULLS FIRST",
                    columns.concat(),
                    self.rows(fact, &[], &filters)?,
                    by_keys(&by)
                )]
            }
            Form::Often => {
                let g = self.groups(fact, &by, &[self.average(xc)?, rows], &[])?;
                vec![format!(
                    "SELECT g0, a0, a1 FROM ({g}) AS g WHERE a1 > {} ORDER BY a0 DESC NULLS LAST, g0 ASC NULLS FIRST LIMIT {}",
                    a.past,
                    forms::LARGEST
                )]
            }
            Form::Spectrum => {
                let n = name(first()?);
                vec![format!(
                    "SELECT n AS g0, COUNT(*) AS a0 FROM (SELECT {n}, COUNT(*) AS n FROM t{fact} GROUP BY {n}) AS m \
                     GROUP BY n ORDER BY g0 ASC NULLS FIRST{SHOWN}"
                )]
            }
            Form::Absent => self.absent(fact, first()?, &self.slicers(&a.slicers)?)?,
            Form::BestEach => {
                let g = self.grouped(fact, &by, &[], &[sum], &[], sum_blank)?;
                vec![format!(
                    "SELECT g0, g1, a0, a1 FROM (SELECT g0, g1, a0, RANK() OVER (PARTITION BY g0 ORDER BY a0 DESC) AS a1 \
                     FROM ({g}) AS g) AS r WHERE a1 <= {} ORDER BY g0 ASC NULLS FIRST, a1 ASC, g1 ASC NULLS FIRST{SHOWN}",
                    forms::BEST
                )]
            }
            Form::Either => {
                if self.early == Early::Filtered {
                    // (its test reads two tables: neither can be joined alone before the rest)
                    return Ok(Vec::new());
                }
                let sides = self.slicers(&a.slicers)?;
                let [one, other] = sides.as_slice() else {
                    return Err("a choice of other than two tables".into());
                };
                let either = Filter {
                    on: one.on,
                    text: format!("({} OR {})", one.text, other.text),
                    blank: true,
                };
                let g = self.grouped(fact, &by, &[other.on], &[sum, rows], &[either], false)?;
                vec![shown(&g, &by)]
            }
            Form::InBoth(second) => {
                let other = self.m.views.iter().find(|v| v.fact == *second);
                let other = self.fact(other.ok_or("no second facts")?)?;
                let (here, there) = (
                    self.groups(fact, &by, &[], &[])?,
                    self.groups(other, &by, &[], &[])?,
                );
                let count =
                    |how: &str| format!("(SELECT NULLIF(COUNT(*), 0) FROM (({here}) {how} ({there})) AS m)");
                let side = |g: &str, a: u8, b: u8| format!("SELECT g0, {a} AS a, {b} AS b FROM ({g}) AS g");
                let only = |b: u8| format!("NULLIF(SUM(CASE WHEN a = 1 AND b = {b} THEN 1 ELSE 0 END), 0)");
                vec![
                    format!(
                        "SELECT {} AS a0, {} AS a1 FROM (SELECT g0, MAX(a) AS a, MAX(b) AS b FROM ({} UNION ALL {}) \
                         AS u GROUP BY g0) AS m",
                        only(1),
                        only(0),
                        side(&here, 1, 0),
                        side(&there, 0, 1)
                    ),
                    format!("SELECT {} AS a0, {} AS a1", count("INTERSECT"), count("EXCEPT")),
                ]
            }
            Form::Lengths => {
                let (g, t) = (first()?, *by.get(1).ok_or("no text")?);
                let n = name(t);
                let text = if self.dialect == Dialect::Polars {
                    format!("CAST({n} AS VARCHAR)")
                } else {
                    n
                };
                // (`LEN` of a blank is a blank, which the average leaves out)
                let length = format!("LENGTH({text})");
                let mean = Made::new(
                    format!("AVG({length})"),
                    &[format!("SUM({length})"), format!("COUNT({length})")],
                    "CAST(SUM({0}) AS DOUBLE) / NULLIF(SUM({1}), 0)",
                );
                let values = [Made::extreme("MIN", &text), mean];
                let keys = [g];
                vec![shown(
                    &self.grouped(fact, &keys, &[], &values, &[], false)?,
                    &keys,
                )]
            }
            Form::OverMean => {
                let k = name(first()?);
                let real = v.nums.get(a.num % v.nums.len().max(1)).is_some_and(|n| n.real);
                let mean = |of: String| {
                    if real {
                        Ok(format!("ROUND({of}, {})", forms::MEAN_DECIMALS))
                    } else {
                        self.fixed(of, xc)
                    }
                };
                vec![
                    format!(
                        "SELECT SUM({x}) AS a0 FROM t{fact} JOIN (SELECT {k} AS k, {} AS m FROM t{fact} GROUP BY {k}) \
                         AS g ON {k} = k WHERE {x} > m",
                        mean(format!("AVG({x})"))?
                    ),
                    format!(
                        "SELECT SUM(x) AS a0 FROM (SELECT {x} AS x, AVG({x}) OVER (PARTITION BY {k}) AS m FROM t{fact}) \
                         AS w WHERE x > {}",
                        mean("m".into())?
                    ),
                ]
            }
        })
    }

    /// The filters of a question.
    pub(super) fn slicers(&self, all: &[Slicer]) -> Result<Vec<Filter>, String> {
        let of = |s: &Slicer| {
            if s.kind == Kind::List && s.from.from == s.from.to {
                let on = self.place(&s.on.name)?;
                return Ok(Filter {
                    on,
                    text: self.equal(on, s.from.from)?,
                    blank: false,
                });
            }
            self.filter_on(s.kind, s.from, &s.on)
        };
        all.iter().map(of).collect()
    }

    /// `column = sample`: a blank is no value (`==` in DAX).
    fn equal(&self, on: At, sample: usize) -> Result<String, String> {
        let c = self.column(on)?;
        let samples = Model::samples(self.table(on.0)?, c);
        let code = samples.get(sample).ok_or("too few values to filter by")?.0;
        Ok(format!("{} = {}", name(on), super::ground::literal(c, code)))
    }

    /// Whether the text `column` holds the slicer's piece.
    fn holding(&self, s: &Slicer, column: &str) -> String {
        let piece = s.on.piece.as_deref().unwrap_or("1");
        if self.dialect == Dialect::Polars {
            format!("CAST({column} AS VARCHAR) LIKE '%{piece}%'")
        } else {
            format!("{column} LIKE '%{piece}%'")
        }
    }

    /// The piece of the text `n`, of the column `c`.
    fn piece(&self, cut: &Cut, n: &str, c: At) -> Result<String, String> {
        // (Polars holds its few texts as categories, which its functions of texts do not take)
        let text = if self.dialect == Dialect::Polars && self.column(c)?.words.is_text() {
            format!("CAST({n} AS VARCHAR)")
        } else {
            n.to_string()
        };
        Ok(match cut {
            Cut::Start(k) => format!("LEFT({text}, {k})"),
            Cut::Upper => format!("UPPER({text})"),
            Cut::After(mark) => format!("SPLIT_PART({text}, '{mark}', 2)"),
            Cut::Between(a, b) if a == b => format!("SPLIT_PART({text}, '{a}', 2)"),
            Cut::Between(a, b) => format!("SPLIT_PART(SPLIT_PART({text}, '{a}', 2), '{b}', 1)"),
            Cut::Hour => format!("CAST(EXTRACT(HOUR FROM {text}) AS BIGINT)"),
        })
    }

    /// The filters with those of the tables no answer shows made of their keys first: `key IN (SELECT …)`. None
    /// when there is no such table, or when facts without a member would pass.
    fn keys_kept(&self, fact: usize, by: &[At], filters: &[Filter]) -> Result<Option<Vec<Filter>>, String> {
        if self.early == Early::Filtered {
            return Ok(None);
        }
        let first = |at: &At| self.path(fact, at.0).and_then(|p| p.first().copied());
        let needed: Vec<(At, At)> = by.iter().filter_map(first).collect();
        let mut kept: Vec<Filter> = Vec::new();
        let mut hops: Vec<((At, At), Vec<&Filter>)> = Vec::new();
        for f in filters {
            match first(&f.on).filter(|hop| !needed.contains(hop)) {
                None => kept.push(f.clone()),
                Some(hop) => match hops.iter_mut().find(|(h, _)| *h == hop) {
                    Some((_, all)) => all.push(f),
                    None => hops.push((hop, vec![f])),
                },
            }
        }
        if hops.is_empty() {
            return Ok(None);
        }
        for ((from, to), filters) in hops {
            for f in &filters {
                if f.blank && self.orphans(fact, f.on)? {
                    return Ok(None);
                }
            }
            let rows = self.rows_of(&format!("t{}", to.0), to.0, &[], &filters)?;
            kept.push(Filter {
                on: from,
                text: format!("{} IN (SELECT {} FROM {rows})", name(from), name(to)),
                blank: false,
            });
        }
        Ok(Some(kept))
    }

    /// One of many values; the columns of the dimensions it reads go into `read`. `short`: `FILTER (WHERE …)` in the
    /// place of `CASE`.
    fn value(
        &self,
        v: &View,
        fact: usize,
        value: &Value,
        short: bool,
        read: &mut Vec<At>,
    ) -> Result<Made, String> {
        let num = |i: usize| self.place(&v.nums.get(i).ok_or("no such number")?.column);
        let mut when = |x: Option<String>, field: usize, sample: usize| -> Result<Made, String> {
            let on = self.place(&v.by.get(field).ok_or("no such column")?.name)?;
            let test = self.equal(on, sample)?;
            let some = |x: &str, function: &str| match (short, x) {
                (true, x) => format!("{function}({x}) FILTER (WHERE {test})"),
                (false, "*") => format!("COUNT(CASE WHEN {test} THEN 1 END)"),
                (false, x) => format!("{function}(CASE WHEN {test} THEN {x} END)"),
            };
            let (text, whole_part) = match &x {
                Some(x) => (some(x, "SUM"), format!("SUM({x})")),
                None => (some("*", "COUNT"), "COUNT(*)".to_string()),
            };
            // (no row at all is a blank in DAX)
            let (text, outer) = if x.is_none() {
                (format!("NULLIF({text}, 0)"), "NULLIF(SUM({0}), 0)")
            } else {
                (text, "SUM({0})")
            };
            if on.0 == fact {
                let part = match &x {
                    Some(x) => some(x, "SUM"),
                    None => some("*", "COUNT"),
                };
                return Ok(Made::new(text, &[part], outer));
            }
            read.push(on);
            Ok(Made::new(text, &[whole_part], &some("{0}", "SUM")))
        };
        Ok(match value {
            Value::Sum(n) => {
                let (own, ..) = self.measured(v, *n)?;
                Made::sum(&own)
            }
            Value::Mean(n) => self.average(num(*n)?)?,
            Value::Least(n) => Made::extreme("MIN", &name(num(*n)?)),
            Value::Most(n) => Made::extreme("MAX", &name(num(*n)?)),
            Value::SumWhere(n, field, sample) => when(Some(self.measured(v, *n)?.0), *field, *sample)?,
            Value::RowsWhere(field, sample) => when(None, *field, *sample)?,
        })
    }

    /// The members of the table of `by` without a fact that passes the filters, counted by it.
    fn absent(&self, fact: usize, by: At, filters: &[Filter]) -> Result<Vec<String>, String> {
        if self.early != Early::Never {
            return Ok(Vec::new());
        }
        let path = self
            .path(fact, by.0)
            .ok_or("no way from the facts to the members")?;
        let [(from, to)] = path.as_slice() else {
            return Err("members behind another table".into());
        };
        let (key, id) = (name(*from), name(*to));
        let filters: Vec<&Filter> = filters.iter().collect();
        let rows = self.rows(fact, &[], &filters)?;
        let own = format!("SELECT {} AS g0, COUNT(*) AS a0 FROM t{}", name(by), by.0);
        let end = format!("GROUP BY {} ORDER BY g0 ASC NULLS FIRST{SHOWN}", name(by));
        Ok(vec![
            format!("{own} WHERE NOT EXISTS (SELECT 1 FROM {rows} AND {key} = {id}) {end}"),
            format!(
                "{own} LEFT JOIN (SELECT DISTINCT {key} AS k FROM {rows}) AS f ON {id} = k WHERE k IS NULL {end}"
            ),
            format!("{own} WHERE {id} NOT IN (SELECT {key} FROM {rows} AND {key} IS NOT NULL) {end}"),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine_unseen::models;

    /// A seed, a model of it and its added questions.
    type Drawn = (u64, Model, Vec<(usize, Added)>);

    fn drawn() -> Vec<Drawn> {
        let mut all = Vec::new();
        for seed in [1, 2, 3, 77] {
            for m in models::KINDS
                .iter()
                .filter_map(|k| models::model(k, seed, 100_000))
            {
                let asked = forms::queries(m.kind, &m.views, seed);
                all.push((seed, m, asked));
            }
        }
        all
    }

    /// Any seed asks each form of some model, and each has a text for every engine, but for a rare one that
    /// says why.
    #[test]
    fn any_seed_asks_every_added_form_of_every_engine() {
        let titles = |forms: &mut dyn Iterator<Item = &Form>| -> std::collections::BTreeSet<&'static str> {
            forms.map(Form::title).collect()
        };
        let all = drawn();
        let every = titles(&mut all.iter().flat_map(|(_, _, q)| q.iter().map(|(_, a)| &a.form)));
        assert_eq!(every.len(), 22, "{every:?}");
        for seed in [1, 2, 3, 77] {
            let mut has = std::collections::BTreeSet::new();
            for (_, m, asked) in all.iter().filter(|(s, ..)| *s == seed) {
                assert!(asked.len() >= 7, "{seed} {}: {}", m.kind, asked.len());
                for (at, a) in asked {
                    for d in Dialect::ALL {
                        let t =
                            texts(m, *at, a, d).unwrap_or_else(|e| panic!("{seed} {} {a:?}: {e}", m.kind));
                        assert!(!t.all.is_empty() && t.joined > 0, "{seed} {} {a:?}", m.kind);
                    }
                    has.insert(a.form.title());
                }
            }
            assert_eq!(has, every, "seed {seed}");
        }
    }

    /// The question over every table joins them all: nine tables of the model made for it, some behind others,
    /// and filters on most.
    #[test]
    fn a_question_over_every_table_joins_and_filters_them() {
        for (seed, m, asked) in drawn().iter().filter(|(_, m, _)| m.kind == "freight") {
            let every = asked.iter().filter(|(_, a)| a.form == Form::Joins);
            let mut met = 0;
            for (at, a) in every {
                let t = texts(m, *at, a, Dialect::DuckDb).unwrap();
                let joins = t.all[0].matches(" JOIN ").count();
                assert!((7..=9).contains(&joins), "{seed}: {}", t.all[0]);
                assert!(a.slicers.len() >= 4, "{seed}: {a:?}");
                assert!(t.all.iter().any(|t| t.contains(" IN (SELECT ")), "{seed}: {t:?}");
                met += 1;
            }
            assert_eq!(met, 2);
        }
    }

    /// The second way goes through the other key of the facts, to the same table.
    #[test]
    fn the_two_ways_join_by_two_keys() {
        let (_, m, asked) = drawn().into_iter().find(|(_, m, _)| m.kind == "freight").unwrap();
        let (at, a) = asked.iter().find(|(_, a)| a.form == Form::TwoWays).unwrap();
        let sql = texts(&m, *at, a, Dialect::DuckDb).unwrap().all.remove(0);
        let dax = forms::text(a, &m.views[*at]);
        let fact = m.links.iter().find(|l| !l.active).unwrap();
        let active = m.links.iter().find(|l| l.active && l.to == fact.to).unwrap();
        for l in [fact, active] {
            assert!(
                sql.contains(&format!("{} = {}", name(l.from), name(l.to))),
                "{sql}"
            );
        }
        assert!(
            dax.contains("USERELATIONSHIP") && dax.contains("[To port]"),
            "{dax}"
        );
    }

    /// The bench reads how many rows make a whole answer after the last `LIMIT`: a page has as many as asked. No two
    /// rows share the identifier that settles equal numbers.
    #[test]
    fn a_page_has_its_number_of_rows_and_an_identifier_settles_it() {
        let mut met = 0;
        for (_, m, asked) in drawn() {
            for (at, a) in &asked {
                if a.form == Form::PageOfRows {
                    // (equal numbers are settled by it: the lines of a document share its number)
                    let w = Writer {
                        m: &m,
                        dialect: Dialect::DuckDb,
                        early: Early::Never,
                        listed: false,
                    };
                    let id = w.place(&a.by[0].name).unwrap();
                    let t = &m.tables[id.0];
                    let mut seen = std::collections::HashSet::new();
                    for k in 0..t.rows {
                        let mut line = String::new();
                        t.write_row(k, &mut line);
                        let cell = line.split(',').nth(id.1).unwrap().to_string();
                        assert!(seen.insert(cell), "{} row {k}", a.by[0].name);
                    }
                }
                if matches!(a.form, Form::PageOfRows | Form::PageOfMembers) {
                    for t in texts(&m, *at, a, Dialect::DuckDb).unwrap().all {
                        let last = t.rsplit(" LIMIT ").next().unwrap();
                        assert_eq!(last.parse::<u64>(), Ok(forms::PAGE), "{t}");
                        assert!(t.contains(&format!("OFFSET {} ", a.past)) && a.past > 0, "{t}");
                        met += 1;
                    }
                }
            }
        }
        assert!(met > 0);
    }

    /// A ranking shorter than a page and what comes before it would be another question in DAX than in SQL.
    #[test]
    fn a_ranking_is_longer_than_the_page_asked_of_it() {
        let mut met = 0;
        for (_, m, asked) in drawn() {
            for (_, a) in asked.iter().filter(|(_, a)| a.form == Form::PageOfMembers) {
                let members = a.by[0].distinct;
                assert!(members >= 2 * (a.past + forms::PAGE), "{}: {members}", m.kind);
                met += 1;
            }
        }
        assert!(met > 0);
    }

    /// An average of floating-point numbers is rounded, in DAX and in SQL, before a value is set beside it;
    /// whole numbers and fixed decimals are preferred and need none.
    #[test]
    fn a_value_is_not_beside_an_average_that_the_order_of_a_sum_decides() {
        let (mut rounded, mut plain) = (0, 0);
        for (_, m, asked) in drawn() {
            for (at, a) in asked.iter().filter(|(_, a)| a.form == Form::OverMean) {
                let v = &m.views[*at];
                let real = v.nums[a.num].real;
                assert!(!real || v.nums.iter().all(|n| n.real), "{}", m.kind);
                let dax = forms::text(a, v);
                assert_eq!(dax.contains("ROUND("), real, "{dax}");
                for t in texts(&m, *at, a, Dialect::DuckDb).unwrap().all {
                    assert!(!real || t.contains(", 6)"), "{t}");
                }
                if real { rounded += 1 } else { plain += 1 }
            }
        }
        assert!(rounded > 0 && plain > 0, "{rounded} {plain}");
    }
}
