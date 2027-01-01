//! The composed questions ([`compose`]) as SQL, for the other engines of `cargo xtask open-bench`: written from the
//! same pieces as the DAX, never from the DAX.
//!
//! A text is one statement: the rows, joined to the tables a piece reads and no other, grouped by the keys; beside
//! it what needs other groups (members folded, totals that do not add up), or windows over the groups; then the
//! arithmetic of the values, the groups kept, the order. Each question is written in every way of [`How`] that
//! applies, and the fastest right one counts for each engine (oracles/open-bench/METHOD.md, rule 2).
//!
//! Role: create query sql (test)

use super::super::compose::{
    self, Agg, Before, Composed, Expr, Fold, Folding, Ground, Key, Kind as Given, Making, Op, Part, Slicer,
    Test, Ty, Value,
};
use super::super::forms::Cut;
use super::{Dialect, Forms};

// ---------------------------------------------------------------------------------------------
// the texts
// ---------------------------------------------------------------------------------------------

/// A way to write the groups of a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// Joined, then grouped.
    Joined,
    /// The same with `FILTER (WHERE …)` in the place of `CASE`.
    Short,
    /// The same, exact numbers computed as floating-point ones.
    Doubles,
    /// The tables that filter alone are lists of keys: `key IN (SELECT …)`.
    Lists,
    /// The rows grouped by what the joins need, then joined and grouped again; the filters of other tables after.
    Early,
    /// The same, joined to the tables that filter first.
    EarlyFiltered,
}

/// The texts of a question for one engine, those that join before they group first.
pub fn texts(q: &Composed, g: &Ground, dialect: Dialect) -> Result<Forms, String> {
    let mut forms = Forms::default();
    // a distinct count as distinct rows then counted; members folded in one pass over the rows
    let ways = [
        (How::Joined, false),
        (How::Joined, true),
        (How::Short, false),
        (How::Doubles, false),
        (How::Lists, false),
        (How::Lists, true),
        (How::Early, false),
        (How::Early, true),
        (How::EarlyFiltered, false),
        (How::EarlyFiltered, true),
    ];
    // (equal numbers have equal ranks: floating-point sums of them may not be equal)
    let ranked = q
        .values
        .iter()
        .flat_map(Value::all)
        .any(|v| matches!(v, Value::Rank(_)))
        || q.slicers.iter().any(|s| matches!(s, Slicer::Best(..)));
    for (how, apart) in ways
        .into_iter()
        .filter(|(how, _)| *how != How::Doubles || !ranked)
    {
        let w = Composer {
            g,
            q,
            dialect,
            how,
            apart,
        };
        let t = w.text()?;
        if !forms.all.contains(&t) {
            forms.all.push(t);
            if !matches!(how, How::Early | How::EarlyFiltered) {
                forms.joined = forms.all.len();
            }
        }
    }
    Ok(forms)
}

struct Composer<'a> {
    g: &'a Ground,
    q: &'a Composed,
    dialect: Dialect,
    how: How,
    /// Distinct rows, then counted.
    apart: bool,
}

/// The parts of an aggregate, and the aggregate of these parts (`{0}` the first).
struct Parts {
    inner: Vec<String>,
    outer: String,
}

/// A source of values beside the groups: its keys are named after it.
struct Beside {
    text: String,
    /// The keys it has, by their places.
    keys: Vec<usize>,
    /// Every group of the question has its row there.
    whole: bool,
}

/// What the values of a question are made from.
#[derive(Default)]
struct Sources {
    /// The aggregates of the groups themselves: `p0`….
    own: Vec<Agg>,
    beside: Vec<Beside>,
    /// Windows over the groups: `w0`….
    windows: Vec<String>,
    /// Periods: (`own` place, to date).
    periods: Vec<(usize, bool)>,
}

/// An SQL value and what is known of it.
struct Made {
    text: String,
    kind: Given,
}

impl Composer<'_> {
    fn sql(&self, c: usize) -> Result<&str, String> {
        Ok(&self.g.col(c)?.sql)
    }

    // --- rows --------------------------------------------------------------------------------

    /// Whether the text of a filter lets no blank of the tables it reads pass.
    fn strict(&self, s: &Slicer) -> bool {
        match s {
            Slicer::Test(t) => !t.blank_passes(self.g),
            Slicer::Either(..) => false,
            Slicer::Over(..) | Slicer::Best(..) => true,
        }
    }

    fn tables_of(&self, columns: &[usize]) -> Result<Vec<usize>, String> {
        let mut all: Vec<usize> = columns
            .iter()
            .map(|c| Ok::<_, String>(self.g.col(*c)?.table))
            .collect::<Result<_, _>>()?;
        all.sort_unstable();
        all.dedup();
        Ok(all)
    }

    fn sliced(s: &Slicer) -> Vec<usize> {
        match s {
            Slicer::Test(t) => vec![t.column()],
            Slicer::Either(a, b) => vec![a.column(), b.column()],
            Slicer::Over(c, ..) | Slicer::Best(c, ..) => vec![*c],
        }
    }

    /// The tables between `root` and a table, the nearest first, the table itself last.
    fn way(&self, table: usize, root: usize) -> Result<Vec<usize>, String> {
        let (mut all, mut at) = (Vec::new(), table);
        while at != root {
            all.push(at);
            at = match &self.g.table(at)?.hop {
                Some(h) => h.parent,
                None => return Err("no way to the table".into()),
            };
        }
        all.reverse();
        Ok(all)
    }

    /// `source`, which has the columns of the table `root`, joined to `tables` and filtered.
    fn rows(
        &self,
        source: &str,
        root: usize,
        tables: &[usize],
        filters: &[&Slicer],
    ) -> Result<String, String> {
        let mut inner: Vec<usize> = Vec::new();
        let mut needed = tables.to_vec();
        for s in filters {
            for t in self.tables_of(&Self::sliced(s))? {
                needed.push(t);
                if self.strict(s) {
                    inner.extend(self.way(t, root)?);
                }
            }
        }
        let mut joined = Vec::new();
        let mut out = source.to_string();
        for t in needed {
            for step in self.way(t, root)? {
                if joined.contains(&step) {
                    continue;
                }
                joined.push(step);
                let t = self.g.table(step)?;
                let hop = t.hop.as_ref().ok_or("no way to the table")?;
                let how = if hop.whole || inner.contains(&step) {
                    ""
                } else {
                    " LEFT"
                };
                out += &format!("{how} JOIN {} ON {} = {}", t.sql, hop.from, hop.to);
            }
        }
        let texts: Vec<String> = filters.iter().map(|s| self.slicer(s)).collect::<Result<_, _>>()?;
        if !texts.is_empty() {
            out += &format!(" WHERE {}", texts.join(" AND "));
        }
        Ok(out)
    }

    /// A text column where a function of texts takes it (Polars holds its few texts as categories).
    fn as_text(&self, x: &str) -> String {
        if self.dialect == Dialect::Polars {
            format!("CAST({x} AS VARCHAR)")
        } else {
            x.to_string()
        }
    }

    fn test(&self, t: &Test) -> Result<String, String> {
        let c = t.column();
        let (x, col) = (self.sql(c)?, self.g.col(c)?);
        let sample = |i: &usize| {
            col.samples
                .get(*i)
                .map(|s| s.sql.as_str())
                .ok_or("no such sample")
        };
        let list = |some: &[usize]| -> Result<String, String> {
            let all: Vec<&str> = some.iter().map(sample).collect::<Result<_, _>>()?;
            Ok(all.join(", "))
        };
        let piece = || col.piece.clone().unwrap_or_default();
        let text = match t {
            Test::In(_, some) if col.ty == Ty::Flag => format!("{x} = {}", list(some)?),
            Test::In(_, some) => format!("{x} IN ({})", list(some)?),
            Test::NotIn(_, some) => format!("{x} NOT IN ({})", list(some)?),
            Test::Range(_, a, b) => format!("{x} >= {} AND {x} < {}", sample(a)?, sample(b)?),
            Test::Over(_, a) => format!("{x} > {}", sample(a)?),
            Test::Under(_, a) => format!("{x} < {}", sample(a)?),
            Test::Holds(_) => format!("{} LIKE '%{}%'", self.as_text(x), piece()),
            Test::Lacks(_) => format!("{} NOT LIKE '%{}%'", self.as_text(x), piece()),
            Test::Starts(_, i) => {
                // (the file holds the texts that differ by their case alone in small letters)
                let start = compose::starts(self.g, c, *i).ok_or("no first letters")?;
                let small = sample(i)?.chars().all(|c| !c.is_ascii_uppercase());
                let start = if small { start.to_ascii_lowercase() } else { start };
                let start = start.replace("\"\"", "\"").replace('\'', "''");
                format!("{} LIKE '{start}%'", self.as_text(x))
            }
            Test::Filled(_) => format!("{x} IS NOT NULL"),
        };
        Ok(if t.blank_passes(self.g) && self.g.may_miss(c) {
            format!("({text} OR {x} IS NULL)")
        } else if matches!(t, Test::Range(..)) {
            format!("({text})")
        } else {
            text
        })
    }

    fn slicer(&self, s: &Slicer) -> Result<String, String> {
        Ok(match s {
            Slicer::Test(t) => self.test(t)?,
            Slicer::Either(a, b) => format!("({} OR {})", self.test(a)?, self.test(b)?),
            Slicer::Over(c, a, k, not) => {
                let members = self.grouped(&[], Some(*c), std::slice::from_ref(a), &[])?;
                let p = if a.kind(self.g, false)?.blank {
                    "COALESCE(p0, 0)"
                } else {
                    "p0"
                };
                let test = if *not {
                    format!("NOT ({p} > {k})")
                } else {
                    format!("{p} > {k}")
                };
                format!(
                    "{} IN (SELECT m0 FROM ({members}) AS y WHERE {test} AND m0 IS NOT NULL)",
                    self.sql(*c)?
                )
            }
            Slicer::Best(c, a, n) => {
                let members = self.grouped(&[], Some(*c), std::slice::from_ref(a), &[])?;
                format!(
                    "{} IN (SELECT m0 FROM (SELECT m0, RANK() OVER (ORDER BY p0 DESC) AS o0 FROM ({members}) AS y \
                     WHERE m0 IS NOT NULL AND p0 IS NOT NULL) AS z WHERE o0 <= {n})",
                    self.sql(*c)?
                )
            }
        })
    }

    // --- values of rows ----------------------------------------------------------------------

    fn double(&self, m: &Made) -> String {
        if m.kind.ty == Ty::Real {
            m.text.clone()
        } else {
            format!("CAST({} AS DOUBLE)", m.text)
        }
    }

    /// `a op b` with the blanks of DAX: one is nothing in a sum, and makes nothing of a product.
    fn op(&self, op: Op, a: &Made, b: &Made) -> Result<Made, String> {
        let kind = compose::kind_of(op, &a.kind, &b.kind)?;
        let whole = |m: &Made| {
            if m.kind.blank {
                format!("COALESCE({}, 0)", m.text)
            } else {
                m.text.clone()
            }
        };
        let sign = if op == Op::Add { "+" } else { "-" };
        let text = match op {
            Op::Add | Op::Sub => {
                let sum = format!("({} {sign} {})", whole(a), whole(b));
                if kind.blank {
                    format!(
                        "CASE WHEN {} IS NULL AND {} IS NULL THEN NULL ELSE {sum} END",
                        a.text, b.text
                    )
                } else {
                    sum
                }
            }
            // (two fixed decimals give a real number)
            Op::Mul if a.kind.ty == Ty::Fixed && b.kind.ty == Ty::Fixed => {
                format!("({} * {})", self.double(a), b.text)
            }
            Op::Mul => format!("({} * {})", a.text, b.text),
            Op::Div => {
                let ratio = format!("{} / NULLIF({}, 0)", self.double(a), b.text);
                if kind.rounded {
                    format!("ROUND({ratio}, 4)")
                } else {
                    format!("({ratio})")
                }
            }
        };
        Ok(Made { text, kind })
    }

    fn expr(&self, e: &Expr) -> Result<Made, String> {
        let kind = e.kind(self.g)?;
        let text = match e {
            Expr::Column(c) => {
                let (x, ty) = (self.sql(*c)?, self.g.col(*c)?.ty);
                if self.how == How::Doubles && ty != Ty::Real {
                    format!("CAST({x} AS DOUBLE)")
                } else {
                    x.to_string()
                }
            }
            Expr::Number(n) => (*n).to_string(),
            Expr::Op(op, a, b) => self.op(*op, &self.expr(a)?, &self.expr(b)?)?.text,
            Expr::Case(t, a, b) => {
                let other = match b {
                    Some(b) => format!(" ELSE {}", self.expr(b)?.text),
                    None => String::new(),
                };
                format!(
                    "CASE WHEN {} THEN {}{other} END",
                    self.test(t)?,
                    self.expr(a)?.text
                )
            }
            Expr::Abs(a) => format!("ABS({})", self.expr(a)?.text),
        };
        Ok(Made { text, kind })
    }

    /// The aggregate over the rows where `tests` pass; `one`: there may be no row at all.
    fn agg(&self, a: &Agg, tests: &[&Test], one: bool) -> Result<String, String> {
        let texts: Vec<String> = tests.iter().map(|t| self.test(t)).collect::<Result<_, _>>()?;
        let when = texts.join(" AND ");
        let some = |function: &str, x: &str| match (when.is_empty(), self.how == How::Short) {
            (true, _) => format!("{function}({x})"),
            (_, true) => format!("{function}({x}) FILTER (WHERE {when})"),
            _ => format!("{function}(CASE WHEN {when} THEN {x} END)"),
        };
        let fixed = |x: String, ty: Ty| {
            if ty == Ty::Fixed {
                format!("ROUND({x}, 4)")
            } else {
                x
            }
        };
        let none = one || !when.is_empty();
        let counted = |x: String| if none { format!("NULLIF({x}, 0)") } else { x };
        Ok(match a {
            Agg::Sum(n) => {
                let n = self.g.nums.get(*n).ok_or("no such number")?;
                let x = self.sql(n.column)?;
                match &n.mark {
                    Some(mark) => some("SUM", &format!("CASE WHEN {mark} IS NULL THEN {x} END")),
                    None => some("SUM", x),
                }
            }
            Agg::Rows if when.is_empty() || self.how == How::Short => counted(some("COUNT", "*")),
            Agg::Rows => counted(some("COUNT", "1")),
            Agg::Mean(c) => fixed(some("AVG", self.sql(*c)?), self.g.col(*c)?.ty),
            Agg::Least(c) => some("MIN", self.sql(*c)?),
            Agg::Most(c) => some("MAX", self.sql(*c)?),
            Agg::Kinds(c) => {
                let x = self.sql(*c)?;
                let count = match (when.is_empty(), self.how == How::Short) {
                    (true, _) => format!("COUNT(DISTINCT {x})"),
                    (_, true) => format!("COUNT(DISTINCT {x}) FILTER (WHERE {when})"),
                    _ => format!("COUNT(DISTINCT CASE WHEN {when} THEN {x} END)"),
                };
                if self.g.may_miss(*c) {
                    let there = if when.is_empty() {
                        String::new()
                    } else {
                        format!("{when} AND ")
                    };
                    let blank = format!("MAX(CASE WHEN {there}{x} IS NULL THEN 1 ELSE 0 END)");
                    // (over no row at all the second one is nothing)
                    let blank = if one {
                        format!("COALESCE({blank}, 0)")
                    } else {
                        blank
                    };
                    counted(format!("({count} + {blank})"))
                } else {
                    counted(count)
                }
            }
            Agg::SumOf(e) => some("SUM", &self.expr(e)?.text),
            Agg::MeanOf(e) => {
                let e = self.expr(e)?;
                fixed(some("AVG", &e.text), e.kind.ty)
            }
            Agg::Where(a, more, _) => {
                let mut all = tests.to_vec();
                all.extend(more);
                self.agg(a, &all, one)?
            }
        })
    }

    /// An aggregate from parts of a group, whose conditions on the facts are tested in the parts and the others after.
    fn parts(&self, a: &Agg, one: bool) -> Result<Option<Parts>, String> {
        let on_facts = |columns: &[usize]| {
            let mut all = columns.iter().map(|c| self.g.columns.get(*c));
            all.all(|c| c.is_some_and(|c| c.table == 0))
        };
        let (mut inner_tests, mut outer_tests) = (Vec::new(), Vec::new());
        let mut base = a;
        while let Agg::Where(more, tests, _) = base {
            for t in tests {
                if on_facts(&[t.column()]) {
                    inner_tests.push(t);
                } else {
                    outer_tests.push(t);
                }
            }
            base = more;
        }
        let when: Vec<String> = outer_tests
            .iter()
            .map(|t| self.test(t))
            .collect::<Result<_, _>>()?;
        let when = when.join(" AND ");
        let whole = |function: &str, x: &str| {
            if when.is_empty() {
                format!("{function}({x})")
            } else {
                format!("{function}(CASE WHEN {when} THEN {x} END)")
            }
        };
        if !on_facts(&base.columns(self.g)) {
            return Ok(None);
        }
        let of = |a: &Agg| self.agg(a, &inner_tests, false);
        Ok(match base {
            Agg::Sum(_) | Agg::SumOf(_) => Some(Parts {
                inner: vec![of(base)?],
                outer: whole("SUM", "{0}"),
            }),
            Agg::Rows => {
                let sum = whole("SUM", "{0}");
                let none = one || !inner_tests.is_empty() || !when.is_empty();
                Some(Parts {
                    inner: vec![of(base)?],
                    outer: if none { format!("NULLIF({sum}, 0)") } else { sum },
                })
            }
            Agg::Least(_) => Some(Parts {
                inner: vec![of(base)?],
                outer: whole("MIN", "{0}"),
            }),
            Agg::Most(_) => Some(Parts {
                inner: vec![of(base)?],
                outer: whole("MAX", "{0}"),
            }),
            Agg::Mean(_) | Agg::MeanOf(_) => {
                let (x, ty) = match base {
                    Agg::MeanOf(e) => {
                        let e = self.expr(e)?;
                        (e.text, e.kind.ty)
                    }
                    Agg::Mean(c) => (self.sql(*c)?.to_string(), self.g.col(*c)?.ty),
                    _ => return Ok(None),
                };
                let tests: Vec<String> = inner_tests
                    .iter()
                    .map(|t| self.test(t))
                    .collect::<Result<_, _>>()?;
                let x = if tests.is_empty() {
                    x
                } else {
                    format!("CASE WHEN {} THEN {x} END", tests.join(" AND "))
                };
                let mean = format!(
                    "CAST({} AS DOUBLE) / NULLIF({}, 0)",
                    whole("SUM", "{0}"),
                    whole("SUM", "{1}")
                );
                Some(Parts {
                    inner: vec![format!("SUM({x})"), format!("COUNT({x})")],
                    outer: if ty == Ty::Fixed {
                        format!("ROUND({mean}, 4)")
                    } else {
                        mean
                    },
                })
            }
            Agg::Kinds(_) | Agg::Where(..) => None,
        })
    }

    // --- groups ------------------------------------------------------------------------------

    /// A key, made of its column under the name `x`.
    fn key(&self, k: &Key, x: &str) -> Result<String, String> {
        let Key::Made(c, making) = k else {
            return Ok(x.to_string());
        };
        let c = self.g.col(*c)?;
        Ok(match making {
            Making::Cut(cut) => {
                let text = self.as_text(x);
                match cut {
                    Cut::Start(n) => format!("LEFT({text}, {n})"),
                    Cut::Upper => format!("UPPER({text})"),
                    Cut::After(mark) => format!("SPLIT_PART({text}, '{mark}', 2)"),
                    Cut::Between(a, b) if a == b => format!("SPLIT_PART({text}, '{a}', 2)"),
                    Cut::Between(a, b) => format!("SPLIT_PART(SPLIT_PART({text}, '{a}', 2), '{b}', 1)"),
                    Cut::Hour => return Err("the hour of a text".into()),
                }
            }
            Making::Part(p) => format!("CAST(EXTRACT({} FROM {x}) AS BIGINT)", Part::name(*p)),
            Making::Bands(a, b) => {
                let blank = if self.g.may_miss(k.column()) {
                    format!("WHEN {x} IS NULL THEN NULL ")
                } else {
                    String::new()
                };
                format!(
                    "CASE {blank}WHEN {x} < {} THEN 'low' WHEN {x} < {} THEN 'middle' ELSE 'high' END",
                    a.sql, b.sql
                )
            }
            Making::Steps(n) => {
                let x = if c.ty == Ty::Real {
                    x.to_string()
                } else {
                    format!("CAST({x} AS DOUBLE)")
                };
                format!("CAST(FLOOR({x} / {n}) AS BIGINT)")
            }
        })
    }

    /// `SELECT` the keys as `k0`…, a member as `m0`, the aggregates as `p0`…, under the filters.
    fn grouped(
        &self,
        keys: &[&Key],
        member: Option<usize>,
        aggs: &[Agg],
        filters: &[&Slicer],
    ) -> Result<String, String> {
        if matches!(self.how, How::Early | How::EarlyFiltered)
            && let Some(text) = self.early(keys, member, aggs, filters)?
        {
            return Ok(text);
        }
        let one = keys.is_empty() && member.is_none();
        let mut read: Vec<usize> = keys.iter().map(|k| k.column()).chain(member).collect();
        read.extend(aggs.iter().flat_map(|a| a.columns(self.g)));
        let mut columns: Vec<(String, String)> = Vec::new();
        for (i, k) in keys.iter().enumerate() {
            columns.push((self.key(k, self.sql(k.column())?)?, format!("k{i}")));
        }
        if let Some(m) = member {
            columns.push((self.sql(m)?.to_string(), "m0".into()));
        }
        let by: Vec<String> = columns.iter().map(|(t, _)| t.clone()).collect();
        for (i, a) in aggs.iter().enumerate() {
            columns.push((self.agg(a, &[], one)?, format!("p{i}")));
        }
        let needed = self.tables_of(&read)?;
        // the tables that filter and nothing else, as lists of the keys of the facts
        let (mut lists, mut rest) = (Vec::new(), Vec::new());
        for s in filters {
            let tables = self.tables_of(&Self::sliced(s))?;
            match tables.as_slice() {
                [t] if self.how == How::Lists && self.strict(s) && *t != 0 => {
                    let first = self.way(*t, 0)?.first().copied().ok_or("no way to the table")?;
                    if needed.contains(t) || needed.contains(&first) {
                        rest.push(*s);
                        continue;
                    }
                    let near = self.g.table(first)?;
                    let hop = near.hop.as_ref().ok_or("no way to the table")?;
                    let own = self.rows(&near.sql, first, &[], &[s])?;
                    lists.push(format!("{} IN (SELECT {} FROM {own})", hop.from, hop.to));
                }
                _ => rest.push(*s),
            }
        }
        let fact = self.g.table(0)?;
        let mut rows = self.rows(&fact.sql, 0, &needed, &rest)?;
        if !lists.is_empty() {
            rows += if rest.is_empty() { " WHERE " } else { " AND " };
            rows += &lists.join(" AND ");
        }
        Ok(selected(&columns, &rows, &by))
    }

    /// The same from rows grouped by what the joins need first ([`How::Early`]). None where that changes nothing, or
    /// an aggregate is not made from parts.
    fn early(
        &self,
        keys: &[&Key],
        member: Option<usize>,
        aggs: &[Agg],
        filters: &[&Slicer],
    ) -> Result<Option<String>, String> {
        let one = keys.is_empty() && member.is_none();
        let mut parts = Vec::new();
        for a in aggs {
            let Some(p) = self.parts(a, one)? else {
                return Ok(None);
            };
            parts.push(p);
        }
        let mut within = vec![0];
        let (mut first, mut last) = (Vec::new(), Vec::new());
        for s in filters {
            let tables = self.tables_of(&Self::sliced(s))?;
            if tables == [0] || self.how == How::EarlyFiltered {
                for t in &tables {
                    within.extend(self.way(*t, 0)?);
                }
                first.push(*s);
            } else if tables.contains(&0) {
                return Ok(None);
            } else {
                last.push(*s);
            }
        }
        // what the inner groups are made by: (what it is, its name)
        let mut inner: Vec<(String, String)> = Vec::new();
        let mut add = |text: &str, name: &str| {
            if !inner.iter().any(|(_, n)| n == name) {
                inner.push((text.to_string(), name.to_string()));
            }
        };
        let mut outer: Vec<(String, String)> = Vec::new();
        let mut after: Vec<usize> = Vec::new();
        let mut again = false;
        let named: Vec<(Option<&Key>, usize, String)> = keys
            .iter()
            .enumerate()
            .map(|(i, k)| (Some(*k), k.column(), format!("k{i}")))
            .chain(member.map(|m| (None, m, "m0".to_string())))
            .collect();
        for (i, (key, c, name)) in named.iter().enumerate() {
            let col = self.g.col(*c)?;
            let x = col.sql.as_str();
            let made = matches!(key, Some(Key::Made(..)));
            if !within.contains(&col.table) {
                after.push(col.table);
                let text = key.map_or(Ok(x.to_string()), |k| self.key(k, x))?;
                outer.push((text, name.clone()));
            } else if made && col.distinct.saturating_mul(4) <= self.g.rows {
                // few values: grouped as they are, and made of the few that are left
                again = true;
                add(x, x);
                let text = key.map_or(Ok(x.to_string()), |k| self.key(k, x))?;
                outer.push((text, name.clone()));
            } else {
                let text = key.map_or(Ok(x.to_string()), |k| self.key(k, x))?;
                add(&text, &format!("e{i}"));
                outer.push((format!("e{i}"), name.clone()));
            }
        }
        for a in aggs {
            for t in self.tables_of(&a.columns(self.g))? {
                if t != 0 {
                    after.push(t);
                }
            }
        }
        for s in &last {
            after.extend(self.tables_of(&Self::sliced(s))?);
        }
        for t in &after {
            let near = self.way(*t, 0)?.first().copied().ok_or("no way to the table")?;
            let hop = self.g.table(near)?.hop.as_ref().ok_or("no way to the table")?;
            add(&hop.from, &hop.from);
        }
        if after.is_empty() && !again {
            return Ok(None);
        }
        let by: Vec<String> = inner.iter().map(|(t, _)| t.clone()).collect();
        for (i, p) in parts.iter().enumerate() {
            for (j, text) in p.inner.iter().enumerate() {
                inner.push((text.clone(), format!("q{i}_{j}")));
            }
        }
        let fact = self.g.table(0)?;
        let rows = self.rows(&fact.sql, 0, &[], &first)?;
        let source = format!("({}) AS f", selected(&inner, &rows, &by));
        let rows = self.rows(&source, 0, &after, &last)?;
        let by: Vec<String> = outer.iter().map(|(t, _)| t.clone()).collect();
        for (i, p) in parts.iter().enumerate() {
            let names = 0..p.inner.len();
            let text = names.fold(p.outer.clone(), |t, j| {
                t.replace(&format!("{{{j}}}"), &format!("q{i}_{j}"))
            });
            outer.push((text, format!("p{i}")));
        }
        Ok(Some(selected(&outer, &rows, &by)))
    }

    // --- the question ------------------------------------------------------------------------

    fn filters(&self) -> Vec<&Slicer> {
        self.q.slicers.iter().collect()
    }

    fn keys(&self) -> Vec<&Key> {
        self.q.keys.iter().collect()
    }

    /// The name of an aggregate of the groups, added to them when it is new. A distinct count is made apart from
    /// distinct rows in one of the ways.
    fn own(&self, s: &mut Sources, a: &Agg) -> Result<String, String> {
        if self.apart
            && let Some((c, tests)) = kinds(a)
        {
            let filters: Vec<Slicer> = tests.iter().map(|t| Slicer::Test((*t).clone())).collect();
            let mut all = self.filters();
            all.extend(&filters);
            // (a filter of the question on the same column stands beside)
            let rows = self.grouped(&self.keys(), Some(c), &[], &all)?;
            return Ok(self.beside(s, &rows, "NULLIF(COUNT(*), 0)", tests.is_empty()));
        }
        Ok(format!("p{}", place(s, a)))
    }

    /// A value `text` of the groups of `rows`, by every key: its name.
    fn beside(&self, s: &mut Sources, rows: &str, text: &str, whole: bool) -> String {
        let at = s.beside.len();
        let keys: Vec<usize> = (0..self.q.keys.len()).collect();
        let columns = (0..keys.len()).map(|j| (format!("k{j}"), format!("b{at}k{j}")));
        let mut columns: Vec<(String, String)> = columns.collect();
        let by: Vec<String> = columns.iter().map(|(t, _)| t.clone()).collect();
        columns.push((text.to_string(), format!("b{at}")));
        let text = selected(&columns, &format!("({rows}) AS x"), &by);
        s.beside.push(Beside { text, keys, whole });
        format!("b{at}")
    }

    fn fold(&self, s: &mut Sources, f: &Fold) -> Result<String, String> {
        let rows = self.grouped(
            &self.keys(),
            Some(f.member),
            std::slice::from_ref(&f.of),
            &self.filters(),
        )?;
        let fixed = f.of.kind(self.g, false)?.ty == Ty::Fixed;
        let text = match f.how {
            Folding::Mean if fixed => "ROUND(AVG(p0), 4)".to_string(),
            Folding::Mean => "AVG(p0)".into(),
            Folding::Least => "MIN(p0)".into(),
            Folding::Most => "MAX(p0)".into(),
            Folding::CountOver(k) => format!("NULLIF(COUNT(CASE WHEN p0 > {k} THEN 1 END), 0)"),
            Folding::SumOver(k) => format!("SUM(CASE WHEN p0 > {k} THEN p0 END)"),
        };
        Ok(self.beside(s, &rows, &text, true))
    }

    /// The total of an aggregate over the keys at `left`.
    fn total(&self, s: &mut Sources, a: &Agg, left: &[usize]) -> Result<String, String> {
        let kept: Vec<usize> = (0..self.q.keys.len()).filter(|i| !left.contains(i)).collect();
        if a.adds_up() {
            let own = self.own(s, a)?;
            let names: Vec<String> = kept.iter().map(|i| format!("k{i}")).collect();
            let over = if names.is_empty() {
                String::new()
            } else {
                format!("PARTITION BY {}", names.join(", "))
            };
            return Ok(window(s, format!("SUM({own}) OVER ({over})")));
        }
        let keys: Vec<&Key> = kept.iter().filter_map(|i| self.q.keys.get(*i)).collect();
        let g = self.grouped(&keys, None, std::slice::from_ref(a), &self.filters())?;
        let at = s.beside.len();
        let mut names: Vec<String> = (0..kept.len()).map(|j| format!("k{j} AS b{at}k{j}")).collect();
        names.push(format!("p0 AS b{at}"));
        s.beside.push(Beside {
            text: format!("SELECT {} FROM ({g}) AS x", names.join(", ")),
            keys: kept,
            whole: false,
        });
        Ok(format!("b{at}"))
    }

    fn value(&self, s: &mut Sources, v: &Value) -> Result<Made, String> {
        let one = self.q.keys.is_empty();
        let kind = v.kind(self.g, one)?;
        let text = match v {
            Value::Agg(a) => self.own(s, a)?,
            Value::Fold(f) => self.fold(s, f)?,
            Value::Share(a, left) => {
                let (own, all) = (self.own(s, a)?, self.total(s, a, left)?);
                format!("CAST({own} AS DOUBLE) / NULLIF({all}, 0)")
            }
            Value::Beside(a, left) => {
                let (own, all) = (self.own(s, a)?, self.total(s, a, left)?);
                format!("({own} - {all})")
            }
            Value::Rank(a) => {
                let own = self.own(s, a)?;
                let last = self.q.keys.len().saturating_sub(1);
                let names: Vec<String> = (0..last).map(|i| format!("k{i}")).collect();
                let within = if names.is_empty() {
                    String::new()
                } else {
                    format!("PARTITION BY {} ", names.join(", "))
                };
                let rank = window(s, format!("RANK() OVER ({within}ORDER BY {own} DESC NULLS LAST)"));
                if a.kind(self.g, false)?.blank {
                    format!("CASE WHEN {own} IS NOT NULL THEN {rank} END")
                } else {
                    rank
                }
            }
            Value::LastYear(a, _) | Value::ToDate(a) => {
                let place = place(s, a);
                let to_date = matches!(v, Value::ToDate(_));
                let at = match s.periods.iter().position(|p| *p == (place, to_date)) {
                    Some(at) => at,
                    None => {
                        s.periods.push((place, to_date));
                        s.periods.len() - 1
                    }
                };
                let before = format!("d{at}");
                let Value::LastYear(a, what) = v else {
                    return Ok(Made { text: before, kind });
                };
                let k = a.kind(self.g, false)?;
                let side = |text: String| Made {
                    text,
                    // (a row of one year may have none of the other)
                    kind: Given { blank: true, ..k },
                };
                let (own, before) = (side(format!("p{place}")), side(before));
                match what {
                    Before::Plain => before.text,
                    Before::Change => self.op(Op::Sub, &own, &before)?.text,
                    Before::Growth => {
                        let change = self.op(Op::Sub, &own, &before)?;
                        self.op(Op::Div, &change, &before)?.text
                    }
                }
            }
            Value::Op(op, a, b) => {
                let (a, b) = (self.value(s, a)?, self.value(s, b)?);
                self.op(*op, &a, &b)?.text
            }
            Value::If(a, k, b) => {
                let (a, b) = (self.value(s, a)?, self.value(s, b)?);
                format!("CASE WHEN {} > {k} THEN {} END", a.text, b.text)
            }
        };
        Ok(Made { text, kind })
    }

    /// The groups beside those of another year, or of the year up to each month: a row where either has one.
    fn periods(&self, s: &Sources, groups: &str) -> Result<String, String> {
        let c = self.g.calendar.ok_or("no calendar")?;
        let (year, month) = (self.g.col(c.year)?, self.g.col(c.month)?);
        let calendar = &self.g.table(year.table)?.sql;
        let by_month = self.q.keys.first() == Some(&Key::Plain(c.month));
        let (period, later) = if by_month { (month, 100) } else { (year, 1) };
        let kind = |a: &Agg| -> Result<&str, String> {
            Ok(match a.kind(self.g, false)?.ty {
                Ty::Whole => "BIGINT",
                Ty::Fixed => "DECIMAL(38, 4)",
                _ => "DOUBLE",
            })
        };
        let rest: Vec<String> = (1..self.q.keys.len()).map(|i| format!("k{i}")).collect();
        let rest = |of: &str| -> String { rest.iter().map(|k| format!(", {of}{k}")).collect() };
        // a source of rows: its first key, and the one value that is its own
        let row = |first: &str, own: Option<(&str, &str)>, of: &str| -> Result<String, String> {
            let mut all = vec![format!("{first} AS k0")];
            all.extend((1..self.q.keys.len()).map(|i| format!("{of}k{i} AS k{i}")));
            for (i, a) in s.own.iter().enumerate() {
                all.push(match own {
                    None => format!("p{i}"),
                    Some(_) => format!("CAST(NULL AS {}) AS p{i}", kind(a)?),
                });
            }
            for (i, (at, _)) in s.periods.iter().enumerate() {
                let name = format!("d{i}");
                all.push(match own {
                    Some((n, text)) if n == name => format!("{text} AS {name}"),
                    _ => format!(
                        "CAST(NULL AS {}) AS {name}",
                        kind(s.own.get(*at).ok_or("a period of nothing")?)?
                    ),
                });
            }
            Ok(all.join(", "))
        };
        let mut all = vec![format!("SELECT {} FROM g", row("k0", None, "")?)];
        for (i, (at, to_date)) in s.periods.iter().enumerate() {
            let name = format!("d{i}");
            all.push(if *to_date {
                let text = format!("SUM(g.p{at})");
                format!(
                    "SELECT {} FROM (SELECT DISTINCT {} AS cm, {} AS cy FROM {calendar}) AS c JOIN g \
                     ON g.k0 <= cm AND g.k0 > cy * 100 GROUP BY cm{}",
                    row("cm", Some((&name, &text)), "g.")?,
                    month.sql,
                    year.sql,
                    rest("g.")
                )
            } else {
                let text = format!("p{at}");
                format!(
                    "SELECT {} FROM g WHERE k0 + {later} <= (SELECT MAX({}) FROM {calendar})",
                    row(&format!("k0 + {later}"), Some((&name, &text)), "")?,
                    period.sql
                )
            });
        }
        let values = (0..s.own.len())
            .map(|i| format!("p{i}"))
            .chain((0..s.periods.len()).map(|i| format!("d{i}")));
        let values: String = values.map(|v| format!(", SUM({v}) AS {v}")).collect();
        Ok(format!(
            "WITH g AS ({groups}) SELECT k0{}{values} FROM ({}) AS u GROUP BY k0{}",
            rest(""),
            all.join(" UNION ALL "),
            rest("")
        ))
    }

    fn text(&self) -> Result<String, String> {
        let mut s = Sources::default();
        let q = self.q;
        let values: Vec<Made> = q
            .values
            .iter()
            .map(|v| self.value(&mut s, v))
            .collect::<Result<_, _>>()?;
        let blank = |i: usize| {
            let c = q.keys.get(i).map(Key::column);
            c.is_none_or(|c| self.g.may_miss(c))
        };
        // (distinct rows under a condition of their own lack the groups that have none)
        let several = s.beside.iter().filter(|b| b.keys.len() == q.keys.len()).count() > 1;
        if s.own.is_empty() && !s.beside.iter().any(|b| b.whole) && several {
            s.own.push(Agg::Rows);
        }
        let mut from = None;
        if !s.own.is_empty() {
            let g = self.grouped(&self.keys(), None, &s.own, &self.filters())?;
            let g = if s.periods.is_empty() {
                g
            } else {
                self.periods(&s, &g)?
            };
            from = Some(format!("({g}) AS g"));
        }
        // the others beside the groups: the first one is them where the question has no aggregate of its own
        let whole = q.keys.len();
        let base = s.beside.iter().position(|b| b.whole);
        let base = base.or_else(|| s.beside.iter().position(|b| b.keys.len() == whole));
        let base = if from.is_none() { base } else { None };
        let key = |i: usize| base.map_or(format!("k{i}"), |b| format!("b{b}k{i}"));
        let mut rows = match (from, base.and_then(|b| s.beside.get(b))) {
            (Some(g), _) => g,
            (None, Some(b)) => format!("({}) AS b", b.text),
            _ => return Err("a question of nothing".into()),
        };
        for (at, b) in s.beside.iter().enumerate().filter(|(at, _)| Some(*at) != base) {
            let on = b.keys.iter().enumerate().map(|(j, i)| {
                let same = if blank(*i) { "IS NOT DISTINCT FROM" } else { "=" };
                format!("{} {same} b{at}k{j}", key(*i))
            });
            let on: Vec<String> = on.collect();
            rows += &if on.is_empty() {
                format!(" CROSS JOIN ({}) AS x{at}", b.text)
            } else {
                format!(" LEFT JOIN ({}) AS x{at} ON {}", b.text, on.join(" AND "))
            };
        }
        if !s.windows.is_empty() {
            let mut columns: Vec<String> = (0..whole)
                .map(|i| {
                    if base.is_some() {
                        format!("{} AS k{i}", key(i))
                    } else {
                        key(i)
                    }
                })
                .collect();
            columns.extend((0..s.own.len()).map(|i| format!("p{i}")));
            columns.extend((0..s.beside.len()).map(|i| format!("b{i}")));
            let windows = s.windows.iter().enumerate();
            // (a window reads the keys by the names they have there)
            columns.extend(windows.map(|(i, w)| {
                let w = (0..whole).fold(w.clone(), |w, i| {
                    if base.is_some() {
                        w.replace(&format!("k{i}"), &key(i))
                    } else {
                        w
                    }
                });
                format!("{w} AS w{i}")
            }));
            rows = format!("(SELECT {} FROM {rows}) AS w", columns.join(", "));
        }
        let named = |i: usize| {
            if s.windows.is_empty() {
                key(i)
            } else {
                format!("k{i}")
            }
        };
        let mut columns: Vec<String> = (0..whole).map(|i| format!("{} AS g{i}", named(i))).collect();
        columns.extend(
            values
                .iter()
                .enumerate()
                .map(|(i, v)| format!("{} AS a{i}", v.text)),
        );
        let shown = format!("SELECT {} FROM {rows}", columns.join(", "));
        if whole == 0 {
            return Ok(shown);
        }
        let mut conditions = Vec::new();
        // a group whose every value is blank has no row; a group that only another year has lacks even its count
        if !s.periods.is_empty() || values.iter().all(|v| v.kind.blank) {
            let some: Vec<String> = (0..values.len()).map(|i| format!("a{i} IS NOT NULL")).collect();
            conditions.push(if some.len() == 1 {
                some.concat()
            } else {
                format!("({})", some.join(" OR "))
            });
        }
        if let Some((i, k)) = q.kept {
            conditions.push(format!("a{i} > {k}"));
        }
        let mut order: Vec<String> = Vec::new();
        if q.largest {
            order.push("a0 DESC NULLS LAST".into());
        }
        order.extend((0..whole).map(|i| format!("g{i} ASC NULLS FIRST")));
        let mut names: Vec<String> = (0..whole).map(|i| format!("g{i}")).collect();
        names.extend((0..values.len()).map(|i| format!("a{i}")));
        let shown = if conditions.is_empty() {
            shown
        } else {
            format!(
                "SELECT {} FROM ({shown}) AS s WHERE {}",
                names.join(", "),
                conditions.join(" AND ")
            )
        };
        Ok(format!("{shown} ORDER BY {} LIMIT {}", order.join(", "), q.limit))
    }
}

/// The column whose values an aggregate counts, and the conditions on its rows.
fn kinds(a: &Agg) -> Option<(usize, Vec<&Test>)> {
    match a {
        Agg::Kinds(c) => Some((*c, Vec::new())),
        Agg::Where(a, more, _) => {
            let (c, mut tests) = kinds(a)?;
            tests.extend(more);
            Some((c, tests))
        }
        _ => None,
    }
}

/// The place of an aggregate among those of the groups.
fn place(s: &mut Sources, a: &Agg) -> usize {
    if let Some(at) = s.own.iter().position(|o| o == a) {
        return at;
    }
    s.own.push(a.clone());
    s.own.len() - 1
}

/// The name of a window over the groups.
fn window(s: &mut Sources, text: String) -> String {
    let at = match s.windows.iter().position(|w| *w == text) {
        Some(at) => at,
        None => {
            s.windows.push(text);
            s.windows.len() - 1
        }
    };
    format!("w{at}")
}

/// `SELECT` the columns (text and name) of `rows`, grouped by `by`; no column of its own is named again.
fn selected(columns: &[(String, String)], rows: &str, by: &[String]) -> String {
    let named = columns.iter().map(|(text, name)| {
        if text == name {
            text.clone()
        } else {
            format!("{text} AS {name}")
        }
    });
    let named: Vec<String> = named.collect();
    let group = if by.is_empty() {
        String::new()
    } else {
        format!(" GROUP BY {}", by.join(", "))
    };
    format!("SELECT {} FROM {rows}{group}", named.join(", "))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::engine_unseen::compose::{QUESTIONS, draw, pieces, sound, text};
    use crate::engine_unseen::ground::ground;
    use crate::engine_unseen::models;

    fn grounds(seed: u64) -> Vec<(&'static str, Ground)> {
        let all = models::KINDS.iter();
        all.map(|k| (*k, ground(&models::model(k, seed, 100_000).unwrap()).unwrap()))
            .collect()
    }

    /// A question of one value by the first column to group by, with nothing else.
    fn plain(g: &Ground, v: Value) -> Composed {
        Composed {
            keys: vec![Key::Plain(g.by[0])],
            values: vec![v],
            slicers: Vec::new(),
            kept: None,
            largest: false,
            limit: 502,
            regrouped: false,
            named: false,
        }
    }

    /// Every model gets its whole number of questions, each with a text for every engine; two seeds ask
    /// others, one seed the same ones.
    #[test]
    fn a_seed_always_composes_the_same_questions_and_another_one_others() {
        let of = |seed: u64| -> BTreeSet<String> {
            let mut all = BTreeSet::new();
            for (kind, g) in grounds(7) {
                let asked = draw(kind, &g, seed, QUESTIONS);
                assert_eq!(asked.len(), QUESTIONS, "{kind}, seed {seed}");
                for q in asked {
                    for d in Dialect::ALL {
                        let t = texts(&q, &g, d).unwrap_or_else(|e| panic!("{kind} {q:?}: {e}"));
                        assert!(t.joined > 0, "{kind} {q:?}");
                    }
                    all.insert(format!("{kind} {}", text(&q, &g).unwrap()));
                }
            }
            all
        };
        let (one, again, other) = (of(1), of(1), of(2));
        assert_eq!(one, again);
        let both = one.intersection(&other).count();
        assert!(both * 20 < one.len(), "{both} of {} questions in both", one.len());
    }

    /// No seed judges less: between its models it asks every kind of piece.
    #[test]
    fn any_seed_puts_every_kind_of_piece_somewhere() {
        for seed in [1, 2, 3, 77] {
            let mut met = BTreeSet::new();
            for (kind, g) in grounds(seed) {
                for q in draw(kind, &g, seed, QUESTIONS) {
                    met.extend(pieces(&q, &g));
                }
            }
            for wanted in [
                "no group",
                "three keys",
                "key made of a text",
                "key made of a date",
                "key of bands",
                "key of many values",
                "a value for each member, folded",
                "beside a total",
                "rank",
                "last year",
                "conditional value",
                "distinct count",
                "deep expression",
                "filter on a piece of text",
                "members kept by their value",
                "the first members alone",
                "groups kept by their value",
            ] {
                assert!(met.contains(wanted), "seed {seed}: no {wanted}: {met:?}");
            }
        }
    }

    /// What two engines may answer unlike for no fault of theirs is refused.
    #[test]
    fn a_composition_that_does_not_mean_the_same_is_refused() {
        let mut met = BTreeSet::new();
        for (_, g) in grounds(1) {
            for (i, n) in g.nums.iter().enumerate() {
                let (sum, mean) = (Agg::Sum(i), Agg::Mean(n.column));
                let ty = g.columns[n.column].ty;
                met.insert(format!("{ty:?}"));
                // the last digits of a sum of floating-point numbers decide no rank
                assert_eq!(
                    sound(&plain(&g, Value::Rank(sum.clone())), &g).is_ok(),
                    ty != Ty::Real
                );
                // a rounded average is the end of what is computed
                let share = sound(&plain(&g, Value::Share(mean.clone(), vec![0])), &g);
                assert!(ty != Ty::Fixed || share.is_err());
                // an amount or nothing at all: the average of both types
                let zero = Expr::Case(
                    Test::Over(n.column, 0),
                    Expr::Column(n.column).into(),
                    Some(Expr::Number("0").into()),
                );
                assert!(sound(&plain(&g, Value::Agg(Agg::SumOf(zero.clone()))), &g).is_ok());
                assert_eq!(
                    sound(&plain(&g, Value::Agg(Agg::MeanOf(zero))), &g).is_ok(),
                    ty != Ty::Fixed
                );
                // a slicer on the key whose filter the total takes off
                let mut q = plain(&g, Value::Share(Agg::Rows, vec![0]));
                assert!(sound(&q, &g).is_ok());
                q.slicers.push(Slicer::Test(Test::In(g.by[0], vec![0])));
                assert!(sound(&q, &g).is_err());
            }
        }
        assert_eq!(met.len(), 3, "{met:?}");
    }

    /// A value for each member of a column that a filter pairs with another one: DAX and the SQL give two numbers.
    #[test]
    fn members_of_a_paired_filter_are_not_folded() {
        let mut met = 0;
        for (_, g) in grounds(1) {
            let [key, member, other] = g.by[..3] else {
                continue;
            };
            let fold = Fold {
                how: Folding::SumOver(3),
                member,
                of: Agg::Rows,
                by_rows: true,
            };
            let mut q = plain(&g, Value::Fold(fold));
            assert_eq!(q.keys, [Key::Plain(key)]);
            q.slicers.push(Slicer::Test(Test::In(member, vec![0])));
            if sound(&q, &g).is_err() {
                continue;
            }
            q.slicers = vec![Slicer::Either(
                Test::In(member, vec![0]),
                Test::In(other, vec![0]),
            )];
            assert!(sound(&q, &g).is_err());
            met += 1;
        }
        assert!(met > 0);
    }

    /// A blank is nothing in a sum and makes nothing of a product, and passes the conditions a zero does.
    #[test]
    fn the_sql_says_what_dax_does_with_a_blank() {
        let mut met = (false, false);
        for (_, g) in grounds(1) {
            let blank = g.nums.iter().find(|n| g.columns[n.column].blank);
            let Some(x) = blank.map(|n| n.column) else {
                continue;
            };
            let name = g.columns[x].sql.clone();
            let of = |e: Expr| {
                texts(&plain(&g, Value::Agg(Agg::SumOf(e))), &g, Dialect::DuckDb)
                    .unwrap()
                    .all[0]
                    .clone()
            };
            let one = || Box::new(Expr::Number("1"));
            let sum = of(Expr::Op(Op::Add, Expr::Column(x).into(), one()));
            assert!(sum.contains(&format!("COALESCE({name}, 0) + 1")), "{sum}");
            let product = of(Expr::Op(Op::Mul, Expr::Column(x).into(), one()));
            assert!(!product.contains("COALESCE"), "{product}");
            for (i, s) in g.columns[x].samples.iter().enumerate() {
                let mut q = plain(&g, Value::Agg(Agg::Rows));
                q.slicers.push(Slicer::Test(Test::Under(x, i)));
                let t = texts(&q, &g, Dialect::DuckDb).unwrap().all.remove(0);
                assert_eq!(t.contains(&format!("OR {name} IS NULL")), s.value > 0.0, "{t}");
                if s.value > 0.0 { met.0 = true } else { met.1 = true }
            }
        }
        assert_eq!(met, (true, true));
    }

    /// A month that only the year before has is a row of the periods with no value of its own, a count neither.
    #[test]
    fn a_group_of_another_year_alone_has_no_row_when_its_values_are_blank() {
        let mut met = 0;
        for (_, g) in grounds(1) {
            let Some(c) = g.calendar else {
                continue;
            };
            let last = Value::LastYear(Agg::Rows, Before::Plain);
            let growing = Value::If(Box::new(Value::Agg(Agg::Rows)), 1, last.clone().into());
            for (second, blank) in [(last, true), (growing, true), (Value::Agg(Agg::Rows), false)] {
                let mut q = plain(&g, Value::Agg(Agg::Rows));
                q.keys = vec![Key::Plain(c.month)];
                q.values.push(second);
                for d in Dialect::ALL {
                    for t in texts(&q, &g, d).unwrap().all {
                        assert_eq!(t.contains("(a0 IS NOT NULL OR a1 IS NOT NULL)"), blank, "{t}");
                        met += 1;
                    }
                }
            }
        }
        assert!(met > 0);
    }

    /// Two members of equal amounts have one rank: no text ranks them by floating-point sums, which others may use.
    #[test]
    fn a_rank_is_made_from_exact_numbers() {
        let mut met = 0;
        for (_, g) in grounds(1) {
            for n in g.nums.iter().filter(|n| g.columns[n.column].ty != Ty::Real) {
                let sum = Agg::SumOf(Expr::Abs(Expr::Column(n.column).into()));
                let cast = |v: Value| {
                    let t = texts(&plain(&g, v), &g, Dialect::DuckDb).unwrap();
                    t.all.iter().any(|t| t.contains("AS DOUBLE)"))
                };
                assert!(cast(Value::Agg(sum.clone())) && !cast(Value::Rank(sum)));
                met += 1;
            }
        }
        assert!(met > 0);
    }

    /// The bench reads the limit after the last `LIMIT` and the keys from `AS g0`…: no text inside may be taken
    /// for them.
    #[test]
    fn a_text_ends_with_its_limit_and_names_its_keys_alone() {
        for (kind, g) in grounds(3) {
            for q in draw(kind, &g, 3, QUESTIONS) {
                for t in texts(&q, &g, Dialect::DuckDb).unwrap().all {
                    let named = (0..4).filter(|i| t.contains(&format!("AS g{i}"))).count();
                    assert_eq!(named, q.keys.len(), "{t}");
                    if !q.keys.is_empty() {
                        assert_eq!(
                            t.rsplit(" LIMIT ").next(),
                            Some(q.limit.to_string().as_str()),
                            "{t}"
                        );
                    }
                }
            }
        }
    }
}
