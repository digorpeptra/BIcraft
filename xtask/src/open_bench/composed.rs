//! What a set of composed questions says of an engine: not whether it is fast on a form, but how far its worst
//! question is from its usual one, and what the slow ones are made of (oracles/open-bench/COMPOSED.md).
//!
//! Role: format table (cli)

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde_json::Value;

use super::unseen::time_text;
use super::{BICRAFT, label};
use crate::engine_bench::str_of;

/// Times the fastest other engine past which a question of BIcraft is looked at.
const FAR: f64 = 10.0;

/// Less than this lost is a fixed cost on a few rows, in seconds: said, and counted apart.
const LOST: f64 = 0.05;

/// The time at a share of sorted times: the smallest one that so many of them do not pass.
fn at_share(sorted: &[f64], share: f64) -> f64 {
    let place = (sorted.len() as f64 * share).ceil() as usize;
    sorted.get(place.saturating_sub(1)).copied().unwrap_or(f64::NAN)
}

/// A question every engine has a time for, a stop or a refusal being `limit`.
struct Asked<'a> {
    q: &'a Value,
    times: Vec<f64>,
}

impl Asked<'_> {
    fn own(&self) -> f64 {
        self.times.first().copied().unwrap_or(f64::NAN)
    }

    fn fastest_other(&self) -> f64 {
        self.times.iter().skip(1).copied().fold(f64::INFINITY, f64::min)
    }

    fn factor(&self) -> f64 {
        self.own() / self.fastest_other().max(1e-9)
    }

    fn made_of(&self) -> impl Iterator<Item = &str> {
        str_of(self.q, "kind").split("; ")
    }
}

/// Whether the number of a question is that of a composed one.
pub fn numbered(id: &str) -> bool {
    id.split(' ').next_back().is_some_and(|n| n.starts_with('C'))
}

/// The composed questions of `models`: each engine's spread, then BIcraft's questions far behind the fastest other
/// and what they have in common. `time` is none for a stop or a refusal, an error where no time counts.
pub fn tables<'a>(
    md: &mut String,
    engines: &[&str],
    models: impl Iterator<Item = &'a Value>,
    time: impl Fn(&Value, &str) -> Result<Option<f64>, String>,
    limit: f64,
) {
    let mut asked: Vec<Asked> = Vec::new();
    let (mut stopped, mut apart) = (vec![0usize; engines.len()], 0usize);
    let every = models.flat_map(|m| m["queries"].as_array().into_iter().flatten());
    for q in every.filter(|q| numbered(str_of(q, "id"))) {
        let times: Result<Vec<Option<f64>>, String> =
            engines.iter().map(|n| time(&q["systems"], n)).collect();
        let Ok(times) = times else {
            apart += 1;
            continue;
        };
        for (n, t) in stopped.iter_mut().zip(&times) {
            *n += usize::from(t.is_none());
        }
        let times = times.iter().map(|t| t.unwrap_or(limit)).collect();
        asked.push(Asked { q, times });
    }
    if asked.is_empty() {
        return;
    }
    let _ = writeln!(
        md,
        "The composed questions: {} with a time for every engine, {apart} left out for nobody's time (named with the sets). \
         A question stopped or refused counts {limit:.0} s.\n\n\
         | Engine | Total | Median | 95th percentile | Worst | Worst / median | 95th / median | Stopped or refused |\n|---|{}",
        asked.len(),
        "---:|".repeat(7)
    );
    for (i, name) in engines.iter().enumerate() {
        let mut all: Vec<f64> = asked.iter().filter_map(|a| a.times.get(i).copied()).collect();
        all.sort_by(f64::total_cmp);
        let (middle, high, worst) = (at_share(&all, 0.5), at_share(&all, 0.95), at_share(&all, 1.0));
        let lost = stopped.get(i).copied().unwrap_or(0);
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} | {} | ×{:.0} | ×{:.1} | {lost} ({:.1} %) |",
            label(name),
            time_text(all.iter().sum()),
            time_text(middle),
            time_text(high),
            time_text(worst),
            worst / middle,
            high / middle,
            100.0 * lost as f64 / all.len() as f64
        );
    }
    let mut far: Vec<&Asked> = asked.iter().filter(|a| a.factor() > FAR).collect();
    let lost = |a: &Asked| a.own() - a.fastest_other();
    far.sort_by(|a, b| lost(b).total_cmp(&lost(a)));
    let _ = writeln!(
        md,
        "\n{} questions of {} take {} over {FAR:.0} times the fastest other engine, {} of them for more than {:.0} ms.\n",
        far.len(),
        asked.len(),
        label(BICRAFT),
        far.iter().filter(|a| lost(a) > LOST).count(),
        LOST * 1e3
    );
    if !far.is_empty() {
        let _ = writeln!(
            md,
            "| Question | {} | The fastest other | Times | Made of |\n|---|---:|---:|---:|---|",
            label(BICRAFT)
        );
        for a in &far {
            let _ = writeln!(
                md,
                "| {} | {} | {} | ×{:.0} | {} |",
                str_of(a.q, "id"),
                time_text(a.own()),
                time_text(a.fastest_other()),
                a.factor(),
                str_of(a.q, "kind")
            );
        }
        md.push('\n');
    }
    // a piece that is no more frequent among the far ones than among all explains nothing
    let mut pieces: BTreeMap<&str, (usize, usize, f64)> = BTreeMap::new();
    for a in &asked {
        for p in a.made_of() {
            let of = pieces.entry(p).or_default();
            of.0 += 1;
            of.1 += usize::from(a.factor() > FAR);
            of.2 += lost(a).max(0.0);
        }
    }
    let mut pieces: Vec<(&str, (usize, usize, f64))> = pieces.into_iter().collect();
    pieces.sort_by(|a, b| {
        let share = |p: &(usize, usize, f64)| p.1 as f64 / p.0.max(1) as f64;
        share(&b.1).total_cmp(&share(&a.1)).then(b.1.2.total_cmp(&a.1.2))
    });
    let share = |of: usize, all: usize| 100.0 * of as f64 / all.max(1) as f64;
    let _ = writeln!(
        md,
        "What the questions are made of, those most often far behind first (of all of them, {:.0} % are). A question counts under each of \
         its pieces: the seconds do not add up.\n\n\
         | Piece | Questions | Over {FAR:.0} times | Share | Lost to the fastest other |\n|---|---:|---:|---:|---:|",
        share(far.len(), asked.len())
    );
    for (p, (n, over, seconds)) in pieces {
        let _ = writeln!(
            md,
            "| {p} | {n} | {over} | {:.0} % | {} |",
            share(over, n),
            time_text(seconds)
        );
    }
    md.push('\n');
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn question(id: &str, kind: &str, own: Option<f64>, other: f64) -> Value {
        json!({"id": id, "kind": kind, "systems": {"bicraft": own, "duckdb": other}})
    }

    fn written(questions: &[Value]) -> String {
        let models = [json!({"queries": questions})];
        let mut md = String::new();
        let time = |s: &Value, n: &str| match &s[n] {
            Value::String(why) => Err(why.clone()),
            t => Ok(t.as_f64()),
        };
        tables(&mut md, &["bicraft", "duckdb"], models.iter(), time, 30.0);
        md
    }

    /// The one that loses the most time comes first, a stop counts the limit, and a question of another form or
    /// without everybody's time is in no line.
    #[test]
    fn what_is_far_behind_is_told_with_its_pieces() {
        let mut wrong = question("a C04", "rank", Some(1.0), 1.0);
        wrong["systems"]["duckdb"] = json!("another answer");
        let md = written(&[
            question("a C01", "one key", Some(0.02), 0.01),
            question("a C02", "one key; rank", Some(0.5), 0.01),
            question("a C03", "rank", None, 0.02),
            question("a 05", "older", Some(9.0), 0.001),
            wrong,
        ]);
        assert!(md.contains("3 with a time for every engine, 1 left out"), "{md}");
        assert!(md.contains("2 questions of 3"), "{md}");
        assert!(md.find("| a C03 |") < md.find("| a C02 |"), "{md}");
        assert!(!md.contains("a C01 |") && !md.contains("older"), "{md}");
        assert!(md.contains("| 1 (33.3 %) |"), "{md}");
        // both ranks are far behind, one of the two with one key
        assert!(
            md.find("| rank | 2 | 2 | 100 %") < md.find("| one key | 2 | 1 | 50 %"),
            "{md}"
        );
    }

    #[test]
    fn a_percentile_is_a_time_that_was_measured() {
        let all: Vec<f64> = (1..=40).map(f64::from).collect();
        assert_eq!((at_share(&all, 0.95), at_share(&all, 1.0)), (38.0, 40.0));
        assert_eq!(at_share(&[7.0], 0.5), 7.0);
    }
}
