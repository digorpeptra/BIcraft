//! The questions of [`mixed`] as SQL, for the other engines of `cargo xtask open-bench`: written from the same pieces
//! as the DAX, with the joins, filters and groupings of [`super::Writer`].
//!
//! Role: create query sql (test)

use super::super::mixed::{Mixed, Piece, Second};
use super::{At, Dialect, Early, Filter, Forms, Made, Model, SHOWN, View, Writer, by_keys, name};

/// The texts of the question `q` over the first view of `m`.
pub fn texts(m: &Model, q: &Mixed, dialect: Dialect) -> Result<Forms, String> {
    let v = m.views.first().ok_or("no view")?;
    let mut forms = Forms::default();
    for early in Early::ALL {
        let w = Writer {
            m,
            dialect,
            early,
            listed: false,
        };
        for t in w.mixed(v, q)? {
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

impl Writer<'_> {
    fn mixed(&self, v: &View, q: &Mixed) -> Result<Vec<String>, String> {
        let fact = self.fact(v)?;
        let by = q.by.iter().map(|f| self.place(&f.name));
        let by: Vec<At> = by.collect::<Result<_, _>>()?;
        let filters = self.slicers(&q.slicers)?;
        if q.listed > 0 {
            return self.list(v, q, fact, &by, &filters);
        }
        let values: Vec<Made> = q
            .values
            .iter()
            .map(|p| self.piece_of(v, p))
            .collect::<Result<_, _>>()?;
        let keys: Vec<String> = (0..by.len()).map(|i| format!("g{i}")).collect();
        if q.subtotals {
            return self.subtotals(fact, &by, &values, &filters);
        }
        let own = self.groups(fact, &by, &values, &filters)?;
        let count = values.len() + usize::from(q.second.is_some());
        let order = format!("ORDER BY {}{SHOWN}", by_keys(&by));
        let Some(second) = &q.second else {
            // (a group whose values are all blank has no row)
            return Ok(vec![format!(
                "SELECT {} FROM ({own}) AS g WHERE {} {order}",
                columns(&keys, count),
                some(count)
            )]);
        };
        let (there, of) = self.beside(v, second, fact, &by, &filters)?;
        let mut kinds = q
            .values
            .iter()
            .map(|p| self.type_of(v, p))
            .collect::<Result<Vec<_>, _>>()?;
        kinds.push(self.sum_type(of)?.to_string());
        let side = |has: &dyn Fn(usize) -> Option<String>| {
            let all = kinds.iter().enumerate().map(|(i, t)| match has(i) {
                Some(a) => format!("{a} AS a{i}"),
                None => format!("CAST(NULL AS {t}) AS a{i}"),
            });
            [keys.clone(), all.collect()].concat().join(", ")
        };
        let last = count - 1;
        let one = side(&|i| (i < last).then(|| format!("a{i}")));
        let other = side(&|i| (i == last).then(|| "a0".to_string()));
        let most = (0..count).map(|i| format!("MAX(a{i}) AS a{i}"));
        let most: Vec<String> = [keys.clone(), most.collect()].concat();
        Ok(vec![format!(
            "SELECT {} FROM (SELECT {} FROM (SELECT {one} FROM ({own}) AS l UNION ALL SELECT {other} FROM ({there}) AS r) \
             AS u GROUP BY {}) AS m WHERE {} {order}",
            columns(&keys, count),
            most.join(", "),
            keys.join(", "),
            some(count)
        )])
    }

    /// The groups of the sum beside the others, and the column it adds up.
    fn beside(
        &self,
        v: &View,
        second: &Second,
        fact: usize,
        by: &[At],
        filters: &[Filter],
    ) -> Result<(String, At), String> {
        match second {
            Second::Facts => {
                let other = self.m.views.get(1).and_then(|v| v.nums.first());
                let x = self.place(&other.ok_or("no second facts")?.column)?;
                Ok((self.groups(x.0, by, &[Made::sum(&name(x))], filters)?, x))
            }
            Second::Way { from, to } => {
                let (from, to) = (self.place(from)?, self.place(to)?);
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
                let x = self.place(&v.nums.first().ok_or("no numbers")?.column)?;
                Ok((w.groups(fact, by, &[w.measured(v, 0)?.2], filters)?, x))
            }
        }
    }

    /// The largest rows by their number, then by their identifier.
    fn list(
        &self,
        v: &View,
        q: &Mixed,
        fact: usize,
        by: &[At],
        filters: &[Filter],
    ) -> Result<Vec<String>, String> {
        let Some(Piece::Sum(n)) = q.values.first() else {
            return Err("a list of no number".into());
        };
        let x = self.place(&v.nums.get(*n).ok_or("no such number")?.column)?;
        let filters: Vec<&Filter> = filters.iter().collect();
        let shown = by
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{} AS g{i}, ", name(*c)));
        Ok(vec![format!(
            "SELECT {}{} AS a0 FROM {} ORDER BY a0 DESC NULLS LAST, g0 ASC NULLS FIRST LIMIT {}",
            shown.collect::<String>(),
            name(x),
            self.rows(fact, by, &filters)?,
            q.listed
        )])
    }

    fn piece_of(&self, v: &View, p: &Piece) -> Result<Made, String> {
        let place = |n: usize| self.place(&v.nums.get(n).ok_or("no such number")?.column);
        Ok(match p {
            Piece::Sum(n) => self.measured(v, *n)?.2,
            Piece::Rows => Made::rows(),
            Piece::Mean(n) => self.average(place(*n)?)?,
            Piece::Least(n) => Made::extreme("MIN", &name(place(*n)?)),
            Piece::Most(n) => Made::extreme("MAX", &name(place(*n)?)),
            Piece::Median(n) => {
                let x = place(*n)?;
                Made::alone(self.fixed(format!("MEDIAN({})", self.real(x)?), x)?)
            }
            Piece::Percentile(n, p) => {
                let x = self.real(place(*n)?)?;
                let p = f64::from(*p) / 100.0;
                Made::alone(if self.dialect == Dialect::DuckDb {
                    format!("QUANTILE_CONT({x}, {p})")
                } else {
                    format!("PERCENTILE_CONT({p}) WITHIN GROUP (ORDER BY {x})")
                })
            }
        })
    }

    /// The SQL type of a value, for its blank.
    fn type_of(&self, v: &View, p: &Piece) -> Result<String, String> {
        let place = |n: usize| self.place(&v.nums.get(n).ok_or("no such number")?.column);
        Ok(match p {
            Piece::Sum(n) => self.sum_type(place(*n)?)?.to_string(),
            Piece::Rows => "BIGINT".into(),
            Piece::Least(n) | Piece::Most(n) => {
                let none = self.none(place(*n)?)?;
                let kind = none
                    .strip_prefix("CAST(NULL AS ")
                    .and_then(|k| k.strip_suffix(')'));
                kind.ok_or("a blank of no type")?.to_string()
            }
            Piece::Mean(_) | Piece::Median(_) | Piece::Percentile(..) => "DOUBLE".into(),
        })
    }

    /// Two columns with a total of each group of the first one, and of all: in one statement where every row has one
    /// group, and level by level, the only right way where a fact counts in several groups.
    fn subtotals(
        &self,
        fact: usize,
        by: &[At],
        values: &[Made],
        filters: &[Filter],
    ) -> Result<Vec<String>, String> {
        let order: Vec<String> = (0..by.len())
            .map(|i| format!("s{i} DESC, g{i} ASC NULLS FIRST"))
            .collect();
        let order = format!("ORDER BY {}{SHOWN}", order.join(", "));
        // (the answer has the columns first, then whether each is totalled)
        let heads = ["g", "s"]
            .iter()
            .flat_map(|k| (0..by.len()).map(move |i| format!("{k}{i}")));
        let heads: Vec<String> = heads.collect();
        let wrapped = |rows: &str| {
            format!(
                "SELECT {} FROM ({rows}) AS u WHERE {} {order}",
                columns(&heads, values.len()),
                some(values.len())
            )
        };
        let mut all = Vec::new();
        if self.early == Early::Never && by.iter().all(|c| self.path(fact, c.0).is_some()) {
            let names: Vec<String> = by.iter().map(|c| name(*c)).collect();
            let keys = names.iter().enumerate();
            let keys: Vec<String> = keys
                .map(|(i, n)| format!("{n} AS g{i}, GROUPING({n}) AS s{i}"))
                .collect();
            let made: Vec<String> = values
                .iter()
                .enumerate()
                .map(|(i, v)| format!("{} AS a{i}", v.text))
                .collect();
            let filters: Vec<&Filter> = filters.iter().collect();
            all.push(wrapped(&format!(
                "SELECT {}, {} FROM {} GROUP BY ROLLUP ({})",
                keys.join(", "),
                made.join(", "),
                self.rows(fact, by, &filters)?,
                names.join(", ")
            )));
        }
        let mut levels = Vec::new();
        for kept in (0..=by.len()).rev() {
            let g = self.groups(fact, by.get(..kept).unwrap_or(by), values, filters)?;
            let mut out = Vec::new();
            for (i, c) in by.iter().enumerate() {
                out.push(if i < kept {
                    format!("g{i} AS g{i}, 0 AS s{i}")
                } else {
                    format!("{} AS g{i}, 1 AS s{i}", self.none(*c)?)
                });
            }
            out.extend((0..values.len()).map(|i| format!("a{i}")));
            levels.push(format!("SELECT {} FROM ({g}) AS l{kept}", out.join(", ")));
        }
        all.push(wrapped(&levels.join(" UNION ALL ")));
        Ok(all)
    }
}

/// The keys, then so many values, each under its own name.
fn columns(keys: &[String], values: usize) -> String {
    let named = keys
        .iter()
        .flat_map(|k| k.split(", "))
        .map(|k| format!("{k} AS {k}"));
    let all: Vec<String> = named.chain((0..values).map(|i| format!("a{i}"))).collect();
    all.join(", ")
}

/// Some value of a group is there.
fn some(values: usize) -> String {
    let all: Vec<String> = (0..values).map(|i| format!("a{i} IS NOT NULL")).collect();
    format!("({})", all.join(" OR "))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::engine_unseen::{mixed, models};

    /// Any seed asks each piece of some model, and every engine has a text that ends with its limit and names its keys.
    #[test]
    fn any_seed_mixes_every_piece_and_every_engine_has_its_text() {
        for seed in [1, 2, 3, 77] {
            let mut met = BTreeSet::new();
            for m in models::KINDS
                .iter()
                .filter_map(|k| models::model(k, seed, 100_000))
            {
                for q in mixed::draw(m.kind, &m.views, seed) {
                    met.extend(mixed::pieces(&q));
                    for d in Dialect::ALL {
                        let all = texts(&m, &q, d).unwrap_or_else(|e| panic!("{seed} {} {q:?}: {e}", m.kind));
                        assert!(all.joined > 0);
                        for t in all.all {
                            let limit = t.rsplit(" LIMIT ").next().unwrap();
                            assert!(limit.parse::<u64>().is_ok(), "{t}");
                            let keys = (0..4).filter(|i| t.contains(&format!(" AS g{i}"))).count();
                            assert_eq!(keys, q.by.len(), "{t}");
                        }
                    }
                }
            }
            for wanted in [
                "rows listed",
                "a table behind several rows",
                "median or percentile",
                "a second relationship",
                "a second table of facts",
                "subtotals",
                "filtered",
            ] {
                assert!(met.contains(wanted), "seed {seed}: no {wanted}");
            }
        }
    }

    /// A blank of a fixed decimal has its whole type: two sides put one under the other are of one type.
    #[test]
    fn the_blank_of_a_least_value_has_the_type_of_its_column() {
        let mut met = 0;
        for m in models::KINDS.iter().filter_map(|k| models::model(k, 5, 100_000)) {
            let w = Writer {
                m: &m,
                dialect: Dialect::DuckDb,
                early: Early::Never,
                listed: false,
            };
            for n in 0..m.views[0].nums.len() {
                let of = w.type_of(&m.views[0], &Piece::Least(n)).unwrap();
                assert_eq!(of.matches('(').count(), of.matches(')').count(), "{of}");
                met += usize::from(of.contains('('));
            }
        }
        assert!(met > 0);
    }

    /// A fact that several rows of a table go with counts once in each total: no total of such groups is added up from them.
    #[test]
    fn a_total_over_several_rows_is_read_again() {
        let m = models::model("zones", 5, 100_000).unwrap();
        let v = &m.views[0];
        let many =
            v.by.iter()
                .find(|f| f.reach == crate::engine_unseen::asks::Reach::Many)
                .unwrap();
        let other =
            v.by.iter()
                .find(|f| f.reach != crate::engine_unseen::asks::Reach::Many)
                .unwrap();
        let q = Mixed {
            by: vec![many.clone(), other.clone()],
            values: vec![Piece::Rows],
            slicers: Vec::new(),
            second: None,
            subtotals: true,
            listed: 0,
        };
        for t in texts(&m, &q, Dialect::DuckDb).unwrap().all {
            assert!(!t.contains("ROLLUP"), "{t}");
            let total = t.split(" UNION ALL ").last().unwrap();
            assert!(!total.contains("JOIN"), "{total}");
            assert!(
                t.starts_with("SELECT g0 AS g0, g1 AS g1, s0 AS s0, s1 AS s1, a0 "),
                "{t}"
            );
        }
    }
}
