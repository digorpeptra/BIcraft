//! Every kind of visual against the query that says the same (G1328): the registry of the visuals is walked, Power BI's
//! and BIcraft's own, so that a new one is compared by itself. Its rows, its totals, its subtotals and what it draws for a
//! wider group are each a question, written here from the rules of DAX and of Power BI Desktop (docs/dev/render.md).
//! Role: check visual query

use std::collections::BTreeSet;

use bicraft_visuals::{RoleKind, ValueKind, VisualType, visual, visual_types};
use serde_json::{Value, json};

use super::super::said_tests::fields;
use super::*;

/// What a visual shows: the role and the field of each of its groups and of its values.
#[derive(Clone, Debug)]
pub(super) struct Shown {
    pub(super) kind: String,
    pub(super) by: Vec<(String, String)>,
    pub(super) values: Vec<(String, String)>,
}

/// The kinds that take fields, those that nothing evaluates left out (`UNSUPPORTED_TYPES`).
pub(super) fn kinds() -> Vec<VisualType> {
    let known = visual_types().into_iter().filter_map(visual).cloned();
    let own = crate::builtin_visuals::VISUALS.iter().map(|b| b.visual_type());
    let drawn = |t: &VisualType| {
        !t.data_roles.is_empty()
            && !super::super::UNSUPPORTED_TYPES.contains(&t.name.as_str())
            // (a paginated report: its fields are the parameters of another file)
            && t.name != "rdlVisual"
    };
    known.chain(own).filter(drawn).collect()
}

/// A kind by its name, or by that of one of BIcraft's.
pub(super) fn kind(name: &str) -> VisualType {
    let own = || crate::builtin_visuals::find(name).map(|b| b.visual_type());
    visual(name).cloned().or_else(own).unwrap()
}

/// The ways `t` shows the groups `by` (one a role, in each choice of the roles that it accepts) and the values `of`.
pub(super) fn ways(t: &VisualType, by: &[&str], of: &[&str]) -> Vec<Shown> {
    // (an axis of numbers takes a measure, or levels to drill through)
    let groups = t.data_roles.iter();
    let groups: Vec<_> = groups
        .filter(|r| r.kind == RoleKind::Grouping || r.kind == RoleKind::GroupingOrMeasure && !r.drill)
        .collect();
    let mut takes: Vec<_> = t
        .data_roles
        .iter()
        .filter(|r| r.kind != RoleKind::Grouping)
        .collect();
    // (what it must have first: `X` and `Y` before `Tooltips`)
    takes.sort_by_key(|r| r.name == "Tooltips");
    let mut out = Vec::new();
    for chosen in 0_u32..1 << groups.len() {
        // (a role that takes several has two groups when nothing else has the second)
        let mut roles: Vec<&str> = Vec::new();
        for (i, r) in groups.iter().enumerate() {
            if chosen >> i & 1 == 1 {
                roles.push(&r.name);
            }
        }
        if let [alone] = roles[..]
            && let Some(r) = groups.iter().find(|r| r.name == alone)
            && r.max.is_none_or(|n| n > 1)
            && (!r.drill || is_grid(&t.name))
        {
            roles.push(alone);
        }
        if roles.len() > by.len() {
            continue;
        }
        for several in [false, true] {
            let n = if several { takes.len() } else { takes.len().min(1) };
            let mut s = Shown {
                kind: t.name.clone(),
                by: roles
                    .iter()
                    .zip(by)
                    .map(|(r, c)| (r.to_string(), c.to_string()))
                    .collect(),
                values: Vec::new(),
            };
            for (i, r) in takes.iter().take(n).enumerate() {
                let dated = r.types == [ValueKind::Date];
                let of = if dated { "[First]" } else { of[i % of.len()] };
                if !s.values.iter().any(|(_, x)| x == of) {
                    s.values.push((r.name.clone(), of.to_string()));
                }
            }
            let nothing = s.by.is_empty() && s.values.is_empty();
            if nothing || several && takes.len() < 2 || !accepted(t, &s) {
                continue;
            }
            out.push(s);
        }
    }
    out
}

/// Whether Power BI draws `t` with the fields of `s`.
fn accepted(t: &VisualType, s: &Shown) -> bool {
    let of = |role: &str| s.by.iter().chain(&s.values).filter(|(r, _)| r == role).count() as u32;
    let holds = |c: &bicraft_visuals::RoleCondition| {
        c.bounds
            .iter()
            .all(|b| of(&b.role) >= b.min && b.max.is_none_or(|m| of(&b.role) <= m))
    };
    (t.role_conditions.is_empty() || t.role_conditions.iter().any(holds))
        && t.required_roles.iter().all(|one| one.iter().any(|r| of(r) > 0))
}

/// Whether a kind is a matrix, Power BI's or BIcraft's.
fn is_grid(kind: &str) -> bool {
    let of = super::super::Visual {
        visual_type: Some(kind.into()),
        ..Default::default()
    };
    super::super::is_matrix(&of)
}

/// A filter given to a visual: what it is given, and what its query has for it.
#[derive(Clone)]
pub(super) struct Given {
    pub(super) name: &'static str,
    pub(super) cards: Vec<Value>,
    /// The filters on columns, as arguments of the query.
    pub(super) sets: Vec<String>,
    /// The two lands that sell the most: of what the filters on columns leave.
    pub(super) first: bool,
    /// The least that `[Total]` is over, if the visual is filtered by it.
    pub(super) over: Option<u32>,
}

pub(super) fn given() -> Vec<Given> {
    let south = json!({"field": "Land[Zone]", "in": ["South"]});
    let above = json!({"field": "[Total]", "op": ">", "value": 30});
    let of = |name, cards, sets: &[&str], over| Given {
        name,
        cards,
        sets: sets.iter().map(|s| s.to_string()).collect(),
        first: false,
        over,
    };
    let (zone, kinds) = (
        "TREATAS({\"South\"}, Land[Zone])",
        "TREATAS({\"A\", \"B\"}, Sales[Kind])",
    );
    vec![
        of("none", vec![], &[], None),
        of("column", vec![south.clone()], &[zone], None),
        of("measure", vec![above.clone()], &[], Some(30)),
        of("both", vec![south, above], &[zone], Some(30)),
        Given {
            first: true,
            ..of(
                "top",
                vec![json!({"field": "Land[Land]", "top": 2, "by": "[Total]"})],
                &[],
                None,
            )
        },
        of(
            "fact",
            vec![json!({"field": "Sales[Kind]", "in": ["A", "B"]})],
            &[kinds],
            None,
        ),
    ]
}

/// `SUMMARIZECOLUMNS` of `by` under `sets`, with `values`.
pub(super) fn grouped(by: &[&str], sets: &[String], values: &[(String, String)]) -> String {
    let mut all: Vec<String> = by.iter().map(|c| c.to_string()).collect();
    all.extend(sets.iter().cloned());
    all.extend(values.iter().map(|(n, e)| format!("\"{n}\", {e}")));
    format!("SUMMARIZECOLUMNS({})", all.join(", "))
}

/// The rows of a query, its columns in order.
pub(super) fn answer(s: &mut Session, q: &str) -> Vec<Vec<Value>> {
    answered(s, q).unwrap_or_else(|e| panic!("{q}: {e}"))
}

/// [`answer`], or the error that the query has.
fn answered(s: &mut Session, q: &str) -> Result<Vec<Vec<Value>>, String> {
    let r = s.execute("dax.evaluate", &json!({"query": format!("EVALUATE {q}")}))?;
    let rows = r["results"][0]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{q}: {r}"));
    let cells = |r: &Value| r.as_object().unwrap().values().cloned().collect();
    Ok(rows.iter().map(cells).collect())
}

impl Shown {
    fn groups(&self, keep: impl Fn(&str) -> bool) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for (r, c) in &self.by {
            if keep(r) && !out.contains(&c.as_str()) {
                out.push(c);
            }
        }
        out
    }

    pub(super) fn all(&self) -> Vec<&str> {
        self.groups(|_| true)
    }

    /// The values, named `v0`, `v1`…
    fn named(&self) -> Vec<(String, String)> {
        let of = self.values.iter().enumerate();
        of.map(|(i, (_, m))| (format!("v{i}"), m.clone())).collect()
    }

    fn has(&self, role: &str) -> bool {
        self.by.iter().chain(&self.values).any(|(r, _)| r == role)
    }

    fn shows(&self, measure: &str) -> bool {
        self.values.iter().any(|(_, m)| m == measure)
    }

    /// The filters of its query: a condition on a measure is the list of the groups it keeps, those of the rows of a matrix
    /// (G1130, G1181), of the points that have a column in a combo with a legend, and of those that show a value elsewhere (G1181).
    pub(super) fn sets(&self, g: &Given) -> Vec<String> {
        let mut sets = g.sets.clone();
        if g.first {
            // (ranked by a query of their own, grouped by land: one without a sale is not among them)
            let of = grouped(&["Land[Land]"], &sets, &[("t".into(), "[Total]".into())]);
            sets.push(format!("SELECTCOLUMNS(TOPN(2, {of}, [t]), \"l\", Land[Land])"));
        }
        let Some(least) = g.over else { return sets };
        let total = |also: &[(String, String)]| {
            let mut v = vec![("t".to_string(), "[Total]".to_string())];
            v.extend(also.iter().cloned());
            v
        };
        let (by, across) = (
            self.all(),
            self.by.iter().any(|(r, _)| r == "Columns") && self.has("Rows"),
        );
        let combo = self.kind.ends_with("ComboChart") && self.has("Series") && self.has("Y");
        if is_grid(&self.kind) && across {
            let lines = self.groups(|r| r != "Columns");
            let mut under = sets.clone();
            if !self.shows("[Total]") {
                let cells = grouped(&by, &sets, &self.named());
                under.push(format!("SUMMARIZE({cells}, {})", by.join(", ")));
            }
            let of = grouped(&lines, &under, &total(&[]));
            sets.push(format!("FILTER(KEEPFILTERS({of}), [t] > {least})"));
        } else if combo && !self.shows("[Total]") {
            let columns: Vec<(String, String)> = self
                .values
                .iter()
                .filter(|(r, _)| r == "Y")
                .enumerate()
                .map(|(i, (_, m))| (format!("y{i}"), m.clone()))
                .collect();
            let of = grouped(&by, &sets, &total(&columns));
            sets.push(format!(
                "FILTER(KEEPFILTERS({of}), [t] > {least} && NOT ISBLANK([y0]))"
            ));
        } else if !by.is_empty() {
            // (a group where the visual shows nothing is not one of those kept, whatever the filter's measure says of it)
            let mut values = self.named();
            if self.kind == "decompositionTreeVisual" {
                // (the measure it analyses alone: whether a tooltip's value has a say is for Desktop, G1479)
                values.truncate(1);
            }
            match values.is_empty() {
                true => values = total(&[]),
                false => values.push(("t".into(), "IGNORE([Total])".into())),
            }
            let of = grouped(&by, &sets, &values);
            sets.push(format!("FILTER(KEEPFILTERS({of}), [t] > {least})"));
        }
        sets
    }

    /// The query of its rows.
    fn rows(&self, g: &Given, sets: &[String]) -> String {
        let (by, mut values) = (self.all(), self.named());
        if by.is_empty() {
            // (one row: it is there or not)
            if let Some(least) = g.over {
                let names: Vec<String> = values.iter().map(|(n, _)| format!("\"{n}\", [{n}]")).collect();
                values.push(("t".into(), "[Total]".into()));
                let one = grouped(&[], sets, &values);
                return format!(
                    "SELECTCOLUMNS(FILTER({one}, [t] > {least}), {})",
                    names.join(", ")
                );
            }
            return grouped(&[], sets, &values);
        }
        if values.is_empty() {
            return self.listed(g, sets);
        }
        let of = grouped(&by, sets, &values);
        // a combo with a legend has the points of its columns (G1180)
        let columns = self.values.iter().position(|(r, _)| r == "Y");
        match columns {
            Some(y) if self.kind.ends_with("ComboChart") && self.has("Series") && self.has("Y2") => {
                format!("FILTER({of}, NOT ISBLANK([v{y}]))")
            }
            _ => of,
        }
    }

    /// The query of a visual of columns alone: what a slicer may choose is what the filters leave (rule 3); the columns of
    /// several tables are shown where the facts have them together.
    fn listed(&self, g: &Given, sets: &[String]) -> String {
        let by = self.all();
        if let [one] = by[..] {
            let all = [&[format!("VALUES({one})")][..], sets].concat();
            let all = format!("CALCULATETABLE({})", all.join(", "));
            // (beside a filter on a measure, the member of the rows without a match is not listed: G778)
            return match g.over.is_some() && one.starts_with("Land") {
                true => format!("FILTER({all}, NOT ISBLANK({one}))"),
                false => all,
            };
        }
        let of = grouped(&by, sets, &[("n".into(), "COUNTROWS(Sales)".into())]);
        let columns: Vec<String> = by.iter().map(|c| format!("\"{c}\", {c}")).collect();
        format!("SELECTCOLUMNS({of}, {})", columns.join(", "))
    }

    /// The fields of `visual.add`.
    pub(super) fn bound(&self) -> Value {
        let all = self.by.iter().chain(&self.values);
        fields(&all.map(|(r, f)| (r.as_str(), f.as_str())).collect::<Vec<_>>())
    }

    /// Adds it to the page `Main`, filtered.
    pub(super) fn add(&self, s: &mut Session, g: &Given) -> String {
        let v = add(s, "Main", &self.kind, self.bound());
        for card in &g.cards {
            let mut card = card.clone();
            card["page"] = json!("Main");
            card["visual"] = json!(v);
            run(s, "visual.filter", card);
        }
        if is_grid(&self.kind) {
            for role in ["Rows", "Columns"] {
                if self.by.iter().filter(|(r, _)| r == role).count() > 1 {
                    let all = json!({"page": "Main", "visual": v, "role": role, "all": true});
                    run(s, "visual.expand", all);
                }
            }
        }
        v
    }

    /// What `d`, the data of the visual under `g`, says otherwise than its queries.
    pub(super) fn compared(&self, s: &mut Session, g: &Given, d: &Value) -> Vec<String> {
        let mut wrong = Vec::new();
        let sets = self.sets(g);
        if self.kind == "decompositionTreeVisual" {
            // (its root alone is shown, until a level is added to it: the total of the groups of all its columns)
            let of = [("v0".to_string(), self.values[0].1.clone())];
            let got = d["rows"].get(0).map(|r| vec![r[self.by.len()].clone()]);
            let mut want = match self.by.is_empty() {
                true => answered(s, &self.rows(g, &sets)).unwrap_or_default(),
                false => answered(s, &grouped(&[], &sets, &of)).unwrap_or_default(),
            };
            want.iter_mut().for_each(|r| r.truncate(1));
            let of = |rows: &[Vec<Value>]| {
                let some = rows.iter().filter(|r| !r[0].is_null());
                told(some.map(|r| r.iter().collect()))
            };
            let (got, want) = (of(got.as_slice()), of(&want));
            return match got == want {
                true => wrong,
                false => vec![format!("the root: {got:?} is not {want:?}")],
            };
        }
        if d["status"] != "ok" {
            // (a measure that fails is an error of both, in the rows, in the total or beside a legend)
            let beside = self.groups(|r| !["Series", "Legend", "Breakdown"].contains(&r));
            let by_all = self.all();
            let mut all = vec![self.rows(g, &sets), grouped(&[], &sets, &self.named())];
            all.push(grouped(&beside, &sets, &self.named()));
            // (one that fails in a group that the filter leaves out: what Desktop says is not known, G1479)
            all.push(grouped(&by_all, &g.sets, &self.named()));
            let fails = d["status"] == "error" && all.iter().any(|q| answered(s, q).is_err());
            return match fails {
                true => wrong,
                false => vec![format!("no data: {d}")],
            };
        }
        let n = self.by.len();
        // the places of the groups, each once, then those of the values
        let of = |cols: &[&str]| -> Vec<usize> {
            let at = |c: &&str| self.by.iter().position(|(_, x)| x == c).unwrap();
            cols.iter().map(at).collect()
        };
        let cells = |rows: &Value, at: &[usize]| -> Vec<Vec<Value>> {
            let rows = rows.as_array().into_iter().flatten();
            rows.map(|r| at.iter().map(|i| r[*i].clone()).collect()).collect()
        };
        let mut differ = |what: &str, q: &str, got: Vec<Vec<Value>>, want: Vec<Vec<Value>>, groups: usize| {
            // (a group without a value may be written, or not, in what is not a row of the visual)
            let valued =
                |r: &&Vec<Value>| what == "rows" && groups > 0 || r[groups..].iter().any(|x| !x.is_null());
            let of =
                |rows: &[Vec<Value>]| told(rows.iter().filter(valued).map(|r| r.iter().collect::<Vec<_>>()));
            let (got, want) = (of(&got), of(&want));
            if got != want {
                wrong.push(format!("{what}: {got:?}\n   is not {want:?}\n   of {q}"));
            }
        };
        let values: Vec<usize> = (n..n + self.values.len()).collect();
        let by = self.all();
        let q = self.rows(g, &sets);
        let want = answer(s, &q);
        let at: Vec<usize> = of(&by).into_iter().chain(values.iter().copied()).collect();
        differ("rows", &q, cells(&d["rows"], &at), want, by.len());
        if self.kind == "tableEx" && n > 0 {
            let q = grouped(&[], &sets, &self.named());
            let want = answer(s, &q);
            differ("total", &q, cells(&json!([d["totals"]]), &values), want, 0);
        }
        for l in d["subtotals"].as_array().into_iter().flatten() {
            let (r, c) = (
                l["rows"].as_u64().unwrap() as usize,
                l["columns"].as_u64().unwrap() as usize,
            );
            let (kept, drawn): (Vec<&str>, &[&str]) = if is_grid(&self.kind) {
                let first = |role: &str, n: usize| {
                    let of = self.by.iter().filter(|(x, _)| x == role).take(n);
                    of.map(|(_, c)| c.as_str()).collect::<Vec<_>>()
                };
                ([first("Rows", r), first("Columns", c)].concat(), &[])
            } else if self.kind == "ganttChart" {
                let of = self.by.iter().filter(|(x, _)| x == "Category").take(r);
                (of.map(|(_, c)| c.as_str()).collect(), &["Columns"])
            } else if self.kind == "donutChart" {
                (Vec::new(), &["Y"])
            } else {
                let drawn: &[&str] = if self.kind == "waterfallChart" {
                    &["Y"]
                } else {
                    &["Y2"]
                };
                (
                    self.groups(|r| !["Series", "Legend", "Breakdown"].contains(&r)),
                    drawn,
                )
            };
            let asked: Vec<usize> = (0..self.values.len())
                .filter(|i| drawn.is_empty() || drawn.contains(&self.values[*i].0.as_str()))
                .collect();
            let named = self.named();
            let q = grouped(
                &kept,
                &sets,
                &asked.iter().map(|i| named[*i].clone()).collect::<Vec<_>>(),
            );
            let mut want = answer(s, &q);
            let at: Vec<usize> = of(&kept).into_iter().chain(asked.iter().map(|i| n + i)).collect();
            let mut got = cells(&l["data"], &at);
            if !is_grid(&self.kind) {
                // (a category without a column, a step or a bar is not on the axis)
                let group = |r: &[Value]| told([r[..kept.len()].iter().collect()].into_iter());
                let there: BTreeSet<_> = cells(&d["rows"], &at).iter().map(|r| group(r)).collect();
                want.retain(|r| there.contains(&group(r)));
                got.retain(|r| there.contains(&group(r)));
            }
            differ(&format!("the level ({r}, {c})"), &q, got, want, kept.len());
        }
        wrong
    }
}

/// The ends of the comparisons of every kind, `part` of `parts`.
fn every_kind(part: usize, parts: usize) {
    let mut s = sold();
    let m = json!({"table": "Sales", "name": "First", "expression": "MIN(Sales[Day])"});
    run(&mut s, "measure.add", m);
    let measures: Vec<String> = MEASURES.iter().map(|(n, _)| format!("[{n}]")).collect();
    let given = given();
    let (mut wrong, mut asked_of) = (BTreeMap::new(), 0);
    let mut turn = 0_usize;
    for (k, t) in kinds().iter().enumerate() {
        if k % parts != part {
            continue;
        }
        let pools: [&[&str]; 3] = [
            &["Cal[Month]", "Land[Land]", "Sales[Kind]"],
            &["Sales[Kind]", "Cal[Month]", "Land[Zone]"],
            &["Land[Zone]", "Sales[Kind]", "Cal[Month]"],
        ];
        for (p, by) in pools.iter().enumerate() {
            for (g, filter) in given.iter().enumerate() {
                for m in 0..measures.len() {
                    // (the quick check has each measure and each filter with each kind, not each of their crossings)
                    if !is_drawn(m + g * 3 + p * 5 + k, 9) {
                        continue;
                    }
                    let of = [0, 5, 11, 7].map(|i| measures[(m + i) % measures.len()].as_str());
                    let ways = ways(t, by, &of);
                    turn += 1;
                    for (w, shown) in ways.iter().enumerate() {
                        if !is_drawn(w + turn, 7) {
                            continue;
                        }
                        let v = shown.add(&mut s, filter);
                        let d = asked(&s, &v);
                        asked_of += 1;
                        let of = shown.compared(&mut s, filter, &d);
                        if !of.is_empty() {
                            wrong.insert(format!("{shown:?}, filter {}", filter.name), of);
                        }
                        run(&mut s, "visual.remove", json!({"page": "Main", "visual": v}));
                    }
                }
            }
        }
    }
    super::clicks::end(wrong, asked_of);
}

#[test]
fn every_kind_of_visual_has_the_figures_of_its_queries_1() {
    every_kind(0, 4);
}

#[test]
fn every_kind_of_visual_has_the_figures_of_its_queries_2() {
    every_kind(1, 4);
}

#[test]
fn every_kind_of_visual_has_the_figures_of_its_queries_3() {
    every_kind(2, 4);
}

#[test]
fn every_kind_of_visual_has_the_figures_of_its_queries_4() {
    every_kind(3, 4);
}
