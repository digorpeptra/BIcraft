//! Measures several others read (G540): in one filter context a measure has one value, so it is
//! evaluated once there, however many of the measures being evaluated reach it. Without this,
//! `[c] = [a] + [b]`, `[b] = [a] * 2` evaluates `[a]` once per path that leads to it, and measures
//! that call the two before them take twice as long with every one or two levels.
//!
//! Role: reuse measure value
//!
//! The values live as long as the measure that opened the filter context is being evaluated
//! ([`Engine::measure_once`]): that context is borrowed all along, so its address names it. A value
//! is kept only when nothing but the filter context made it: not when a random number was drawn,
//! nor read where `ALLSELECTED`, `SELECTEDMEASURE`, `ISSUBTOTAL` or the hidden blank rows see
//! something else than when the context was opened. An error is never kept.
//!
//! Measures that call others through `CALCULATE`, an iterator or a calculation item (G541) make a
//! filter context of their own at each reference, and the same filters come back by as many paths as
//! there are. So from [`DEEP`] levels down, a value is also kept by what its filter context holds
//! ([`Met`]), and [`Told`] says what else the measure reads.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bicraft_dax::ast::Expr;

use super::once::inside;
use super::storage::RelKey;
use super::{ColId, Engine, FCtx, Fail, MeasureDef, V, window};

/// How many measures deep values are kept by what their filter context holds. Above it, everyday
/// measures pay nothing for it, and paths are few.
const DEEP: usize = 4;
/// Most values kept so: past that they are forgotten, and evaluated again.
const MAX_MET: usize = 1 << 15;
/// Bytes of the longest text kept so.
const MAX_MET_TEXT: usize = 256;

/// What the expression of a measure, those of the measures it reads and those of the calculation
/// items read besides the filter context.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Told {
    /// Other measures.
    measures: bool,
    /// The filters `ALLSELECTED` restores.
    outer: bool,
    /// Something a value cannot be kept by: the subtotal being made, the measure selected.
    around: bool,
    /// The columns of the grouping (`ISINSCOPE`).
    scope: bool,
}

impl Told {
    fn or(self, o: Told) -> Told {
        Told {
            measures: self.measures || o.measures,
            outer: self.outer || o.outer,
            around: self.around || o.around,
            scope: self.scope || o.scope,
        }
    }
}

/// A measure and all that its value depends on.
#[derive(Debug, PartialEq, Eq, Hash)]
pub(super) struct Met {
    /// The definition's address (held beside the value, so that it stays its own).
    def: usize,
    in_model: bool,
    hidden_blank: bool,
    /// Whether a visual is around, which `ALLSELECTED` goes back to.
    visual: bool,
    /// The calculation groups already applied.
    applied: super::calc::Spent,
    /// The filters' fingerprints and the relationships' changes.
    filters: (Vec<u64>, RelKey),
    /// The same for the filters `ALLSELECTED` restores, when it reads them.
    outer: Option<(Vec<u64>, RelKey)>,
    /// The grouping columns (`ISINSCOPE`).
    groups: Vec<ColId>,
}

/// What a measure's value depends on besides its filter context.
#[derive(Debug, Clone, PartialEq)]
struct Around {
    /// The filters `ALLSELECTED` restores: where they are, how many, the relationships' too.
    outer: (usize, usize, usize, usize, usize),
    /// How many measures are selected (`SELECTEDMEASURE`), and the last one.
    selected: (usize, usize),
    rolled: usize,
    hidden_blank: bool,
    visual: bool,
}

/// The values of the measures read in one filter context.
pub(super) struct Shared {
    fc: *const FCtx,
    around: Around,
    /// By definition (held, so that its address stays its own) and whether a measure of the model
    /// reads it: `INFO` functions fail inside one.
    values: HashMap<(usize, bool), (Rc<MeasureDef>, V)>,
}

impl Engine<'_, '_> {
    fn around(&self) -> Around {
        Around {
            outer: (
                self.outer.filters.as_ptr().addr(),
                self.outer.filters.len(),
                self.outer.rels.as_ptr().addr(),
                self.outer.rels.len(),
                self.outer.untold.len(),
            ),
            selected: (
                self.selected.len(),
                self.selected.last().map_or(0, |d| Rc::as_ptr(d).addr()),
            ),
            rolled: self.rolled.len(),
            hidden_blank: self.show_hidden_blank,
            visual: self.outer.visual,
        }
    }

    /// The value of `def`, read `depth` measures deep, in `fc`, computed by `body` unless the
    /// measures being evaluated already read it there.
    pub(super) fn measure_once(
        &mut self,
        def: &Rc<MeasureDef>,
        fc: &FCtx,
        depth: usize,
        body: impl FnOnce(&mut Self) -> Result<V, Fail>,
    ) -> Result<V, Fail> {
        let around = self.around();
        let here = std::ptr::from_ref(fc);
        let at = self.shared.iter().rposition(|s| std::ptr::eq(s.fc, here));
        let key = (Rc::as_ptr(def).addr(), self.in_model_measure > 0);
        let same = |s: &&mut Shared| s.around == around;
        if let Some((_, v)) = at
            .and_then(|at| self.shared.get_mut(at))
            .filter(same)
            .and_then(|s| s.values.get(&key))
        {
            return Ok(v.clone());
        }
        let met = match depth >= DEEP {
            true => self.met_key(def, fc)?,
            false => None,
        };
        let known = met.as_ref().and_then(|m| self.met.get(m));
        if let Some((_, v)) = known {
            return Ok(v.clone());
        }
        let drawn = self.drawn;
        let v = match at {
            Some(_) => body(self)?,
            None => {
                self.shared.push(Shared {
                    fc: here,
                    around: around.clone(),
                    values: HashMap::new(),
                });
                let v = body(self);
                self.shared.pop();
                v?
            }
        };
        if self.drawn != drawn {
            return Ok(v);
        }
        if let Some(s) = at.and_then(|at| self.shared.get_mut(at)).filter(same) {
            s.values.insert(key, (Rc::clone(def), v.clone()));
        }
        if let Some(m) = met
            && !matches!(&v, V::Text(t) if t.len() > MAX_MET_TEXT)
        {
            if self.met.len() >= MAX_MET {
                self.met.clear();
            }
            self.met.insert(m, (Rc::clone(def), v.clone()));
        }
        Ok(v)
    }

    /// What the value of `def` in `fc` is kept by; `None`: it is not, or not worth it (a measure that
    /// reads no other is as quick to evaluate: its scans are kept).
    fn met_key(&mut self, def: &Rc<MeasureDef>, fc: &FCtx) -> Result<Option<Met>, Fail> {
        if self.store.is_none() || !self.rolled.is_empty() {
            return Ok(None);
        }
        let told = self.told(def);
        if told.around || !told.measures {
            return Ok(None);
        }
        let back = told.outer.then(|| self.back_of(fc));
        if back.as_ref().is_some_and(|b| !b.untold.is_empty()) {
            return Ok(None);
        }
        // (`KEEPFILTERS` adds a filter at each level: one twice keeps what it keeps once)
        let mut filters = self.context_fps(fc)?;
        filters.0.dedup();
        let outer = back.map(|b| self.context_fps(&b)).transpose()?;
        Ok(Some(Met {
            def: Rc::as_ptr(def).addr(),
            in_model: self.in_model_measure > 0,
            hidden_blank: self.show_hidden_blank,
            visual: told.outer && self.outer.visual,
            applied: fc.applied.clone(),
            filters,
            outer,
            groups: self.group_cols.clone(),
        }))
    }

    /// What the value of `def` under the filters `fc` is known by, with the columns of the grouping it is told by when it
    /// reads them, and whether it reads the filters `ALLSELECTED` restores, those around an iterator being the caller's to
    /// tell; `None`: it depends on more than these, or it reads no other measure.
    pub(super) fn known_by(
        &mut self,
        def: &Rc<MeasureDef>,
        fc: &FCtx,
        scope: &[ColId],
    ) -> Result<Option<(Met, bool)>, Fail> {
        let told = self.told(def);
        let Some(mut met) = self.met_key(def, fc)? else {
            return Ok(None);
        };
        if told.scope {
            met.groups = scope.to_vec();
        }
        Ok(Some((met, told.outer)))
    }

    /// Whether the expression of `def` reads other measures.
    pub(super) fn reads_measures(&mut self, def: &Rc<MeasureDef>) -> bool {
        self.told(def).measures
    }

    /// What `def` reads besides the filter context, each measure looked into once.
    fn told(&mut self, def: &Rc<MeasureDef>) -> Told {
        if let Some(t) = def.told.get() {
            return t;
        }
        let items = self.items_told();
        // each measure being looked into, those it reads and how many of them are done: not by
        // recursion, as they nest as deep as people write them
        let mut open: HashSet<usize> = HashSet::from([Rc::as_ptr(def).addr()]);
        let (own, reads) = self.reads_of_body(def);
        let mut stack = vec![(Rc::clone(def), own.or(items), reads)];
        while let Some((at, told, reads)) = stack.last_mut() {
            let Some(next) = reads.pop() else {
                at.told.set(Some(*told));
                let told = *told;
                stack.pop();
                if let Some((_, t, _)) = stack.last_mut() {
                    *t = t.or(told);
                }
                continue;
            };
            told.measures = true;
            match next.told.get() {
                Some(t) => *told = told.or(t),
                None if open.insert(Rc::as_ptr(&next).addr()) => {
                    let (own, reads) = self.reads_of_body(&next);
                    stack.push((next, own.or(items), reads));
                }
                // (it reads itself: the evaluation says so)
                None => told.around = true,
            }
        }
        def.told.get().unwrap_or(Told {
            around: true,
            ..Told::default()
        })
    }

    /// What the expression of `def` reads itself, and the measures it reads.
    fn reads_of_body(&mut self, def: &MeasureDef) -> (Told, Vec<Rc<MeasureDef>>) {
        let mut reads = Vec::new();
        let told = def
            .expr
            .as_ref()
            .map_or(Told::default(), |e| self.told_of(e, false, &mut reads));
        (told, reads)
    }

    /// What `exprs` read besides the filters and the relationships of `fc` and their variables, for the key of
    /// a result kept by their text: the columns grouped by, the filters `ALLSELECTED` restores, the subtotal
    /// being made, the calculation groups already applied. Empty for most.
    pub(super) fn around_text(&mut self, exprs: &[&Expr], fc: &FCtx) -> Result<String, Fail> {
        let mut out = String::new();
        if !fc.applied.is_empty() {
            out.push_str(&format!("\u{0}applied {:?}", fc.applied));
        }
        let mut reads = Vec::new();
        let mut told = Told::default();
        for e in exprs {
            told = told.or(self.told_of(e, false, &mut reads));
        }
        for def in reads {
            told = told.or(self.told(&def));
        }
        if told.scope && !self.group_cols.is_empty() {
            out.push_str(&format!("\u{0}in {:?}", self.group_cols));
        }
        if told.outer {
            let outer = self.back_of(fc);
            let of = self.context_fps(&outer)?;
            out.push_str(&format!("\u{0}outer {of:?} {:?}", outer.untold));
        }
        if told.around {
            for (_, rolled) in &self.rolled {
                out.push_str(&format!("\u{0}rolled {rolled:?}"));
            }
        }
        Ok(out)
    }

    /// The measures the expression of `def` reads.
    pub(super) fn measures_read(&mut self, def: &MeasureDef) -> Vec<Rc<MeasureDef>> {
        self.reads_of_body(def).1
    }

    /// What the calculation items read besides the measure selected; a measure one names is not
    /// looked into.
    fn items_told(&mut self) -> Told {
        if let Some(told) = self.items_told {
            return told;
        }
        let items: Vec<Rc<Expr>> = self.groups.iter().flat_map(|g| g.expressions()).collect();
        let (mut out, mut reads) = (Told::default(), Vec::new());
        for e in &items {
            out = out.or(self.told_of(e, true, &mut reads));
        }
        // (what an item reads, the measures under it depend on: the measures it names, and those these read)
        let mut seen: HashSet<usize> = HashSet::new();
        while let Some(def) = reads.pop() {
            if seen.insert(Rc::as_ptr(&def).addr()) {
                let (own, more) = self.reads_of_body(&def);
                out = out.or(own);
                reads.extend(more);
            }
        }
        self.items_told = Some(out);
        out
    }

    fn told_of(&mut self, e: &Expr, item: bool, reads: &mut Vec<Rc<MeasureDef>>) -> Told {
        let mut out = Told::default();
        let mut left = vec![e];
        while let Some(e) = left.pop() {
            match e {
                Expr::Column { table, name, .. } => {
                    if let Some(def) = self.measure_def(table.as_deref(), name) {
                        reads.push(def);
                    } else if bicraft_dax::format_string_ref(name).is_some() {
                        out.around = true;
                    }
                }
                Expr::Call { name, .. } => {
                    let up = name.to_ascii_uppercase();
                    match up.as_str() {
                        "ISSUBTOTAL" | "DETAILROWS" => out.around = true,
                        "SELECTEDMEASURE"
                        | "SELECTEDMEASURENAME"
                        | "ISSELECTEDMEASURE"
                        | "SELECTEDMEASUREFORMATSTRING" => out.around |= !item,
                        "ALLSELECTED" => out.outer = true,
                        "ISINSCOPE" => out.scope = true,
                        // (the rows a window function moves among are those `ALLSELECTED` leaves,
                        // when it names none)
                        up => out.outer |= window::handles_scalar(up) || window::handles_table(up),
                    }
                }
                _ => {}
            }
            left.extend(inside(e));
        }
        out
    }

    /// The measures `def` reads that lead back to it, each before the one it reads (`[A] -> [B] ->
    /// [A]`), when it reads itself whatever the filters. Those a calculation item reads are not
    /// among them: an item may stop by itself.
    pub(super) fn measure_cycle(&mut self, def: &Rc<MeasureDef>) -> Option<String> {
        let mut seen: HashSet<usize> = HashSet::new();
        let mut path = vec![(Rc::clone(def), self.measures_read(def))];
        while let Some((_, reads)) = path.last_mut() {
            let Some(next) = reads.pop() else {
                path.pop();
                continue;
            };
            if Rc::ptr_eq(&next, def) {
                let mut names: Vec<String> = path.iter().map(|(d, _)| format!("[{}]", d.name)).collect();
                names.push(format!("[{}]", def.name));
                return Some(shortened(&names));
            }
            if seen.insert(Rc::as_ptr(&next).addr()) {
                let reads = self.measures_read(&next);
                path.push((next, reads));
            }
        }
        None
    }
}

/// The names of a cycle, the middle of a long one left out.
fn shortened(names: &[String]) -> String {
    const ENDS: usize = 10;
    match (names.get(..ENDS), names.len().checked_sub(ENDS)) {
        (Some(first), Some(from)) if from > ENDS => format!(
            "{} -> … ({} more) -> {}",
            first.join(" -> "),
            from.saturating_sub(ENDS),
            names.get(from..).unwrap_or_default().join(" -> ")
        ),
        _ => names.join(" -> "),
    }
}

#[cfg(test)]
thread_local! {
    /// How many measures' expressions were evaluated on this thread.
    pub(super) static RUN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::RUN;
    use crate::Session;

    /// A model of one row whose measures `Mn` call the two before them.
    fn chain(depth: usize) -> Session {
        let mut s = Session::new();
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap();
        run("model.new", json!({"name": "M"}));
        run(
            "table.enter_data",
            json!({"name": "T", "columns": [{"name": "k", "type": "int64"}], "rows": [[1], [2]]}),
        );
        run(
            "measure.add",
            json!({"table": "T", "name": "M0", "expression": "SUM(T[k])"}),
        );
        run(
            "measure.add",
            json!({"table": "T", "name": "M1", "expression": "[M0] + 1"}),
        );
        for i in 2..=depth {
            let e = format!("[M{}] - [M{}] + {i}", i - 1, i - 2);
            run(
                "measure.add",
                json!({"table": "T", "name": format!("M{i}"), "expression": e}),
            );
        }
        s
    }

    fn row(s: &mut Session, query: &str) -> Value {
        s.execute("dax.evaluate", &json!({"query": query})).unwrap()["results"][0]["rows"][0].clone()
    }

    #[test]
    fn a_measure_many_read_is_evaluated_once() {
        let _evaluator = crate::preview::by_evaluator();
        const DEPTH: usize = 20;
        let mut s = chain(DEPTH);
        // the same recurrence, by hand
        let (mut before, mut last) = (3i64, 4i64);
        for i in 2..=DEPTH {
            (before, last) = (last, last - before + i as i64);
        }
        RUN.with(|n| n.set(0));
        let got = row(&mut s, &format!("EVALUATE ROW(\"x\", [M{DEPTH}])"));
        assert!(got.to_string().contains(&last.to_string()), "{got} is not {last}");
        let run = RUN.with(std::cell::Cell::get);
        assert!(
            run > 0 && run <= 3 * DEPTH as u64,
            "{run} evaluations for {DEPTH} measures"
        );
    }

    #[test]
    fn a_measure_many_read_in_the_same_filters_is_evaluated_once() {
        let _evaluator = crate::preview::by_evaluator();
        // every reference makes a filter context of its own, with one of three filters
        let add = |s: &mut Session, name: &str, e: &str| {
            s.execute(
                "measure.add",
                &json!({"table": "T", "name": name, "expression": e}),
            )
            .unwrap();
        };
        let evaluated = |depth: usize| {
            let mut s = chain(1);
            add(&mut s, "C1", "[M0]");
            add(&mut s, "F1", "[M0]");
            for i in 2..=depth {
                let (a, b, k) = (i - 1, i.saturating_sub(2).max(1), i % 3);
                let c = format!("CALCULATE([C{a}], T[k] = {k}) - CALCULATE([C{b}], T[k] <= {k}) + {i}");
                let f = format!(
                    "MAXX(FILTER(ALL(T[k]), [F{a}] > 0), [F{b}]) + CALCULATE([F{a}], KEEPFILTERS(T[k] > {k}))"
                );
                add(&mut s, &format!("C{i}"), &c);
                add(&mut s, &format!("F{i}"), &f);
            }
            RUN.with(|n| n.set(0));
            let q = format!("EVALUATE ROW(\"x\", [C{depth}] + [F{depth}])");
            let value = row(&mut s, &q);
            let run = RUN.with(std::cell::Cell::get);
            // (the plan by blocks keeps them as well: it would not end otherwise)
            let (planned, left) = super::super::batch::by_plan(|| row(&mut s, &q));
            assert_eq!((planned, left), (value, None), "{depth}");
            run
        };
        let (short, long) = (evaluated(60), evaluated(240));
        assert!(
            long < 8 * short,
            "{short} evaluations for 60 levels, {long} for 240"
        );
    }

    #[test]
    fn a_kept_value_is_not_read_in_another_context() {
        let mut s = chain(3);
        for (name, e) in [
            ("One", "CALCULATE([M1], T[k] = 1)"),
            ("Both", "[M1] * 100 + [One] * 10 + [M1]"),
            ("Dice", "RAND()"),
            ("Same dice", "IF([Dice] = [Dice], 1, 0)"),
        ] {
            s.execute(
                "measure.add",
                &json!({"table": "T", "name": name, "expression": e}),
            )
            .unwrap();
        }
        let got = row(&mut s, "EVALUATE ROW(\"x\", [Both])").to_string();
        assert!(got.contains("424"), "{got}");
        // two draws stay two draws
        let got = row(&mut s, "EVALUATE ROW(\"x\", [Same dice])").to_string();
        assert!(got.contains('0') && !got.contains('1'), "{got}");
    }

    /// What a calculation group gives when several of its items are selected reads the filters
    /// `ALLSELECTED` restores: a value kept under others is not read, however deep.
    #[test]
    fn a_deep_value_follows_what_a_selection_expression_reads() {
        let mut s = chain(1);
        let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap();
        run("calculation_group.add", json!({"name": "Calc"}));
        for item in ["a", "b"] {
            run(
                "calculation_item.add",
                json!({"group": "Calc", "name": item, "expression": "SELECTEDMEASURE()"}),
            );
        }
        run(
            "calculation_group.set",
            json!({"name": "Calc",
                   "multiple_or_empty_selection_expression": "CALCULATE(SELECTEDMEASURE(), ALLSELECTED(T))"}),
        );
        let mut add = |name: String, e: String| {
            run(
                "measure.add",
                json!({"table": "T", "name": name, "expression": e}),
            );
        };
        add(
            "D0".into(),
            "CALCULATE([M0], Calc[Name] IN {\"a\", \"b\"})".into(),
        );
        for i in 1..=super::DEEP + 1 {
            add(format!("D{i}"), format!("[D{}]", i - 1));
        }
        // the largest value over the groups, for a row that is one of them or that a filter names: the same filters, of which
        // `ALLSELECTED` takes the first away and leaves the second
        let mut ask = |d: usize| {
            let top = |of: &str| format!("MAXX(SUMMARIZECOLUMNS(T[k], \"v\", {of}), [v])");
            let all = top(&format!("[D{d}]"));
            let one = top(&format!("CALCULATE([D{d}], T[k] = 1)"));
            row(&mut s, &format!("EVALUATE ROW(\"all\", {all}, \"one\", {one})"))
        };
        let shallow = ask(0);
        assert_eq!(shallow, json!({"[all]": 3, "[one]": 1}));
        assert_eq!(ask(super::DEEP + 1), shallow);
    }

    /// A measure deep in others that goes back to what is selected, asked for the same rows under the same filters where that is
    /// not the same: the rows iterated, two of them, or each row alone, which an iterator in another leaves.
    #[test]
    fn a_deep_measure_is_kept_by_what_allselected_goes_back_to() {
        for group in [false, true] {
            let mut s = chain(1);
            let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap();
            if group {
                run("calculation_group.add", json!({"name": "Calc"}));
                let item = json!({"group": "Calc", "name": "a", "expression": "SELECTEDMEASURE()"});
                run("calculation_item.add", item);
            }
            for i in 0..=12 {
                let e = match i {
                    0 => "COUNTROWS(ALLSELECTED(T))".to_string(),
                    i => format!("[S{}]", i - 1),
                };
                run(
                    "measure.add",
                    json!({"table": "T", "name": format!("S{i}"), "expression": e}),
                );
            }
            // (two rows of two selected; then one of one, twice)
            let q = "EVALUATE ROW(\"x\", SUMX(VALUES(T[k]), [S12]), \"y\", SUMX(VALUES(T[k]), CALCULATE(SUMX(VALUES(T[k]), [S12]))))";
            let mut ask =
                || s.execute("dax.evaluate", &json!({"query": q})).unwrap()["results"][0]["rows"].clone();
            let (got, left) = super::super::batch::by_plan(&mut ask);
            assert_eq!(left, None);
            assert_eq!(got, json!([{"[x]": 4, "[y]": 2}]), "{group}");
        }
    }

    /// Measures that each read the one before twice, under an item: a value is made once, whatever else than the filters it
    /// reads, by the plan and by the evaluator.
    #[test]
    fn measures_that_read_twice_under_an_item_are_evaluated_once() {
        let evaluated = |item: &str, read: &str, depth: usize| {
            let mut s = chain(1);
            let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap();
            run(
                "measure.add",
                json!({"table": "T", "name": "All", "expression": "COUNTROWS(ALL(T))"}),
            );
            run("calculation_group.add", json!({"name": "Calc"}));
            run(
                "calculation_item.add",
                json!({"group": "Calc", "name": "a", "expression": item}),
            );
            run(
                "measure.add",
                json!({"table": "T", "name": "D0", "expression": "[M0]"}),
            );
            for i in 1..=depth {
                let of = read.replace("[D]", &format!("[D{}]", i - 1));
                // (each reference is in filters of its own, one of two)
                let e = format!(
                    "CALCULATE({of}, T[k] <= {}) - CALCULATE({of}, T[k] >= 1) / 2",
                    i % 2 + 1
                );
                run(
                    "measure.add",
                    json!({"table": "T", "name": format!("D{i}"), "expression": e}),
                );
            }
            let q = format!(
                "EVALUATE SUMMARIZECOLUMNS(T[k], TREATAS({{\"a\"}}, Calc[Name]), \"x\", [D{depth}]) ORDER BY T[k]"
            );
            let mut ask = || {
                RUN.with(|n| n.set(0));
                let v =
                    s.execute("dax.evaluate", &json!({"query": q})).unwrap()["results"][0]["rows"].clone();
                (v, RUN.with(std::cell::Cell::get))
            };
            let ((planned, by_plan), left) = super::super::batch::by_plan(&mut ask);
            let _evaluator = crate::preview::by_evaluator();
            let (value, by_evaluator) = ask();
            assert_eq!(left, None);
            assert_eq!(planned, value, "{item}, {read}, {depth}");
            [by_plan, by_evaluator]
        };
        for (item, read) in [
            ("SELECTEDMEASURE() + 1", "[D]"),
            // what `ALLSELECTED` goes back to: the question's own filters, and those around an iterator
            ("SELECTEDMEASURE() + COUNTROWS(ALLSELECTED(T))", "[D]"),
            (
                "SELECTEDMEASURE() + COUNTROWS(ALLSELECTED(T))",
                "SUMX(VALUES(T[k]), [D])",
            ),
            ("SELECTEDMEASURE() + [All]", "[D]"),
            ("SELECTEDMEASURE() + IF(ISINSCOPE(T[k]), 1, 2)", "[D]"),
        ] {
            let (short, long) = (evaluated(item, read, 8), evaluated(item, read, 14));
            for (way, (short, long)) in ["plan", "evaluator"].iter().zip(short.iter().zip(&long)) {
                assert!(
                    *short > 0 && *long < 4 * short,
                    "{item}, {read}, {way}: {short} for 8 levels, {long} for 14"
                );
            }
        }
    }
}
