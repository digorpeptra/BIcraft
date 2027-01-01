//! The questions `cargo xtask open-bench set` asks of a drawn model: the older ones, those of the forms added
//! since ([`forms`]), or both; the three a file is first asked; and the added forms in one table, by kind.
//!
//! Role: create query (cli)

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::Value;

use super::label;
use super::unseen::{self, Question, time_text};
use crate::engine_bench::str_of;
use crate::engine_unseen::sql::{self, Dialect};
use crate::engine_unseen::{asks, compose, forms, ground, mixed, models};

/// Which questions are asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    All,
    /// Those of before the added forms, of the models of then.
    Older,
    /// The added forms alone.
    New,
    /// Questions composed at random ([`compose`], then [`mixed`]), and none of the others.
    Composed,
}

impl Asked {
    pub fn parse(name: &str) -> Result<Asked, String> {
        match name {
            "all" => Ok(Asked::All),
            "older" => Ok(Asked::Older),
            "new" => Ok(Asked::New),
            "composed" => Ok(Asked::Composed),
            _ => Err(format!("--questions {name}: all, older, new or composed")),
        }
    }

    /// What the name of a set ends with, and what its results say.
    pub fn name(self) -> &'static str {
        match self {
            Asked::All => "all",
            Asked::Older => "older",
            Asked::New => "new",
            Asked::Composed => "composed",
        }
    }

    /// The models a seed draws for these questions.
    pub fn kinds(self) -> &'static [&'static str] {
        match self {
            Asked::Older => models::KINDS.get(..models::OLDER).unwrap_or(&models::KINDS),
            Asked::All | Asked::New | Asked::Composed => &models::KINDS,
        }
    }
}

/// The questions of a drawn model.
pub fn questions(m: &models::Model, seed: u64, asked: Asked) -> Vec<Question> {
    if asked == Asked::Composed {
        let mut all = match ground::ground(m) {
            Ok(g) => composed(m.kind, &g, seed),
            Err(_) => Vec::new(),
        };
        all.extend(mixed(m, seed));
        return all;
    }
    let mut all = Vec::new();
    if asked != Asked::New {
        all.extend(unseen::questions(m, seed, false));
    }
    if asked != Asked::Older {
        let drawn = forms::queries(m.kind, &m.views, seed);
        let written = drawn.iter().enumerate().filter_map(|(i, (at, a))| {
            let v = m.views.get(*at)?;
            let texts = Dialect::ALL.map(|d| (d, sql::added::texts(m, *at, a, d)));
            Some(Question {
                // (numbers of their own: the older ones keep theirs)
                id: format!("{} N{:02}", m.kind, i + 1),
                kind: a.form.title().to_string(),
                dax: forms::text(a, v),
                sql: BTreeMap::from(texts),
                rows_read: v.rows,
            })
        });
        all.extend(written);
    }
    all
}

/// The questions composed over what a model offers. Their kind is what they are made of.
pub fn composed(kind: &str, g: &compose::Ground, seed: u64) -> Vec<Question> {
    let drawn = compose::draw(kind, g, seed, compose::QUESTIONS);
    let written = drawn.iter().enumerate().filter_map(|(i, q)| {
        Some(Question {
            id: format!("{kind} C{:02}", i + 1),
            kind: compose::pieces(q, g).join("; "),
            dax: compose::text(q, g).ok()?,
            sql: Dialect::ALL.map(|d| (d, sql::composed::texts(q, g, d))).into(),
            rows_read: g.rows,
        })
    });
    written.collect()
}

/// The questions of what [`compose`] leaves out, under the numbers that follow its own.
fn mixed(m: &models::Model, seed: u64) -> Vec<Question> {
    let Some(v) = m.views.first() else {
        return Vec::new();
    };
    let drawn = mixed::draw(m.kind, &m.views, seed);
    let written = drawn.iter().enumerate().map(|(i, q)| Question {
        id: format!("{} C{:02}", m.kind, compose::QUESTIONS + i + 1),
        kind: mixed::pieces(q).join("; "),
        dax: mixed::text(q, v),
        sql: Dialect::ALL.map(|d| (d, sql::mixed::texts(m, q, d))).into(),
        rows_read: v.rows,
    });
    written.collect()
}

/// The questions a drawn model's file is first asked ([`super::cold`]).
pub fn openings(m: &models::Model, seed: u64) -> Vec<Question> {
    let drawn = forms::openings(m.kind, &m.views, seed);
    let written = drawn.iter().enumerate().filter_map(|(i, (at, a))| {
        let v = m.views.get(*at)?;
        let texts = Dialect::ALL.map(|d| (d, sql::texts(m, *at, a, d)));
        Some(Question {
            id: format!("{} O{}", m.kind, i + 1),
            kind: a.kind.title().to_string(),
            dax: asks::text(a, v),
            sql: BTreeMap::from(texts),
            rows_read: v.rows,
        })
    });
    written.collect()
}

/// Whether a kind of question is one of the added ones that list rows of the facts.
pub fn lists(kind: &str) -> bool {
    let of = |f: &forms::Form| f.lists() && f.title() == kind;
    let all = [
        forms::Form::PageOfRows,
        forms::Form::RowsOfId,
        forms::Form::WholeRows,
    ];
    all.iter().any(of)
}

/// The added forms of `models`, by kind: the seconds of each engine over the questions that count for all.
pub fn by_kind<'a>(
    md: &mut String,
    engines: &[&str],
    models: impl Iterator<Item = &'a Value>,
    time: impl Fn(&Value, &str) -> Result<Option<f64>, String>,
    limit: f64,
) {
    // the questions of a kind, and for each engine its seconds and how many of them are the limit
    let mut counted: BTreeMap<&str, usize> = BTreeMap::new();
    let mut kinds: BTreeMap<&str, Vec<(f64, usize)>> = BTreeMap::new();
    for m in models {
        for q in m["queries"].as_array().into_iter().flatten() {
            let id = str_of(q, "id");
            let new = id.split(' ').next_back().is_some_and(|n| n.starts_with('N'));
            let times: Result<Vec<Option<f64>>, String> =
                engines.iter().map(|n| time(&q["systems"], n)).collect();
            let (true, Ok(times)) = (new, times) else {
                continue;
            };
            let kind = str_of(q, "kind");
            *counted.entry(kind).or_default() += 1;
            let sums = kinds.entry(kind).or_default();
            sums.resize(engines.len(), (0.0, 0));
            for ((s, lost), t) in sums.iter_mut().zip(times) {
                *s += t.unwrap_or(limit);
                *lost += usize::from(t.is_none());
            }
        }
    }
    if kinds.is_empty() {
        return;
    }
    let names: Vec<&str> = engines.iter().map(|n| label(n)).collect();
    let _ = writeln!(
        md,
        "The added forms, all sets together, in the lines above too:\n\n| Asks | Questions | {} | Fastest other / BIcraft |\n|---|{}",
        names.join(" | "),
        "---:|".repeat(engines.len() + 2)
    );
    for (kind, sums) in kinds {
        let n = counted.get(kind).copied().unwrap_or(0);
        let cells = sums.iter().map(|(s, lost)| match lost {
            0 => time_text(*s),
            _ => format!("{} ({lost} at {limit:.0} s)", time_text(*s)),
        });
        let cells: Vec<String> = cells.collect();
        let own = sums.first().map_or(f64::NAN, |s| s.0);
        let best = sums.iter().skip(1).map(|s| s.0).fold(f64::INFINITY, f64::min);
        let _ = writeln!(
            md,
            "| {kind} | {n} | {} | ×{:.2} |",
            cells.join(" | "),
            best / own
        );
    }
    md.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The older questions are still asked as they were: the added ones come after them, under numbers of
    /// their own, and the model added with them is not among the older.
    #[test]
    fn the_older_questions_can_still_be_asked() {
        let m = models::model("stock", 5, 100_000).unwrap();
        let of = |asked| -> Vec<(String, String)> {
            let all = questions(&m, 5, asked);
            all.into_iter().map(|q| (q.id, q.dax)).collect()
        };
        let (all, older, new) = (of(Asked::All), of(Asked::Older), of(Asked::New));
        assert_eq!(all, [older.clone(), new.clone()].concat());
        assert!(older.len() == 30 && new.len() >= 10);
        assert!(new.iter().all(|(id, _)| older.iter().all(|(o, _)| o != id)));
        let kinds = Asked::Older.kinds();
        assert!(kinds.len() == 16 && !kinds.contains(&"freight") && Asked::All.kinds().contains(&"freight"));
    }

    /// The questions of before the composed ones are the same to the letter, in DAX and in every text of SQL: this is
    /// their checksum on the commit before them. One text has grown since, by what keeps the blank rows among the
    /// largest: it is read without it. Three forms came after all the others, which keep their numbers.
    #[test]
    fn no_older_question_has_changed() {
        let mut sum = 0xcbf2_9ce4_8422_2325u64;
        let mut add = |text: &str| {
            for b in text.bytes() {
                sum = (sum ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        let later = [
            forms::Form::InBoth(String::new()),
            forms::Form::WholeRows,
            forms::Form::Lengths,
        ];
        let later = later.map(|f| f.title());
        for seed in [5, 609_665] {
            for m in models::KINDS
                .iter()
                .filter_map(|k| models::model(k, seed, 100_000))
            {
                let asked = questions(&m, seed, Asked::All).into_iter();
                let asked = asked.filter(|q| !later.contains(&q.kind.as_str()));
                for q in asked.chain(openings(&m, seed)) {
                    add(&q.id);
                    add(&q.kind);
                    add(&q.dax);
                    for t in q.sql.values() {
                        let texts = t.iter().flat_map(|t| &t.all);
                        texts.for_each(|t| add(&t.replace(" OR (SELECT COUNT(a0) FROM f) < 100", "")));
                    }
                }
            }
        }
        assert_eq!(sum, 10_954_216_570_873_202_796);
    }

    /// The public report (docs/comparison/run/report.py) puts every kind of question in a family of its tables, and stops
    /// at one it does not know.
    #[test]
    fn the_public_report_knows_every_kind_of_question() {
        let report = crate::root().join("docs/comparison/run/report.py");
        let report = std::fs::read_to_string(report).unwrap();
        let known: std::collections::BTreeSet<&str> = report.split(['"', '|']).collect();
        for m in models::KINDS.iter().filter_map(|k| models::model(k, 5, 100_000)) {
            for q in questions(&m, 5, Asked::All) {
                assert!(known.contains(q.kind.as_str()), "{}: {}", q.id, q.kind);
            }
        }
    }

    /// The question asked after each first one reads a column that one did not: the third
    /// time of a file opened cold is that of columns not read yet.
    #[test]
    fn the_first_questions_read_unlike_columns() {
        for kind in models::KINDS {
            let m = models::model(kind, 5, 100_000).unwrap();
            let all = openings(&m, 5);
            assert_eq!(all.len(), 3, "{kind}");
            let read = |q: &Question| -> std::collections::BTreeSet<String> {
                let text = q.sql[&Dialect::DuckDb].as_ref().unwrap().all[0].clone();
                let words = text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
                words
                    .filter(|w| w.starts_with('c') && w.contains('_'))
                    .map(str::to_string)
                    .collect()
            };
            for (i, q) in all.iter().enumerate() {
                let next = &all[super::super::cold::after(i, 3)];
                assert!(
                    !read(next).is_subset(&read(q)),
                    "{kind}: {} then {}",
                    q.id,
                    next.id
                );
            }
        }
    }
}
