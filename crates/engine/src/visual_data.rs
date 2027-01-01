//! `report.validate`: visuals whose data say that something is wrong.
//!
//! - A visual whose values give an error: a measure that fails for some of its rows.
//! - A visual that shows nothing although its tables have rows: its filters, the page's and the
//!   report's together, keep none, or its measure is blank everywhere.
//! - A value no field of the visual filters: the same total is repeated for every group.
//!
//! The values are those the page shows, evaluated by [`crate::preview`]. By default only what is
//! evaluated already is judged, so that the check loads no table (the Problems pane runs it after each
//! edit); asked for the values, it evaluates the others within [`DATA_BUDGET`]. The visuals not
//! reached are counted.
//! - A measure that fails on its own, which the visuals cannot say when none shows it
//!   ([`measures_alone`], `model.validate {values: true}`).
//!
//! Warnings: the file opens, and other data may give other values.
//!
//! Role: validate visual value filter

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use bicraft_dax::ModelIndex;
use bicraft_dax::deps::{DependencyGraph, ObjectRef, dependencies};
use bicraft_model::{Relationship, SemanticModel};
use bicraft_report::{FieldRef, Report, Visual};
use serde_json::{Value, json};

use crate::Session;
use crate::edit::{dax_column, dax_measure};
use crate::preview::{self, PreviewLimits};
use crate::relationship_review::{cards, is_both};
use crate::snapshot::SnapshotLimits;

/// Time spent evaluating the visuals' values.
const DATA_BUDGET: Duration = Duration::from_secs(10);
/// Time given to one measure evaluated alone.
const MEASURE_BUDGET: Duration = Duration::from_secs(2);
/// Longest table read to see whether it has rows.
const MAX_ROWS: usize = 100_000_000;
/// Most objects followed from one measure.
const MAX_FOLLOWED: usize = 10_000;

/// What the check found.
#[derive(Default)]
pub(crate) struct Found {
    /// A place (`page`, `visual`) and a message.
    pub warnings: Vec<(Value, String)>,
    /// The visuals whose values were not evaluated in time.
    pub unchecked: usize,
}

pub(crate) fn check(s: &Session, r: &Report, evaluate: bool) -> Found {
    let mut out = Found::default();
    let Some(m) = s.model.as_ref() else {
        return out;
    };
    let bound = |v: &Visual| !v.is_hidden && !v.fields.is_empty();
    if !r.pages.iter().flat_map(|p| &p.visuals).any(bound) {
        return out;
    }
    let shown = SnapshotLimits::default();
    let limits = PreviewLimits {
        rows_per_visual: shown.data_rows_per_visual,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: preview::STORAGE_TABLE_ROWS,
        fallback_rows: shown.data_table_rows,
        budget: if evaluate { DATA_BUDGET } else { Duration::ZERO },
        now: preview::filters::clock(s),
        utc_offset: preview::filters::utc_offset(s),
    };
    let pause = preview::Pause {
        on: false,
        main: false,
        only: &HashSet::new(),
        pages: preview::PagesAsked::Every,
        cause: crate::perf::Cause::View,
        last: None,
    };
    // (a visual without its data was not reached)
    let mut data = preview::report_data(s, r, shown.pages, shown.visuals_per_page, &limits, pause);
    let mut rows = Rows {
        s,
        names: ModelIndex::new(m),
        known: HashMap::new(),
    };
    let mut reach = Reach::new(m);
    for page in &r.pages {
        for v in page.visuals.iter().filter(|v| bound(v)) {
            let at = json!({"page": page.display_name, "visual": v.name});
            let d = data.remove(&(page.name.clone(), v.name.clone()));
            let d = d.as_ref();
            match d.and_then(|d| d.get("status")?.as_str()) {
                Some("error") => {
                    let why = d
                        .and_then(|d| d.get("reason")?.as_str())
                        .unwrap_or("unknown error");
                    // (what this machine has no memory for now says nothing of the report)
                    if bicraft_mem::Refused::is_said_in(why) {
                        out.unchecked = out.unchecked.saturating_add(1);
                    } else {
                        out.warnings
                            .push((at.clone(), format!("its values give an error: {why}")));
                    }
                }
                Some("ok") if d.is_some_and(is_empty) && rows.all_have(v) => {
                    let filters = d.and_then(|d| d.get("filters_applied")?.as_u64()).unwrap_or(0);
                    let why = if filters > 0 {
                        "it shows nothing: its filters, with the page's and the report's, keep no value"
                    } else {
                        "it shows nothing: its fields give no value, although their tables have rows"
                    };
                    out.warnings.push((at.clone(), why.into()));
                }
                Some("pending") | None => out.unchecked = out.unchecked.saturating_add(1),
                _ => {}
            }
            if let Some(message) = reach.unfiltered(v) {
                out.warnings.push((at, message));
            }
        }
    }
    out
}

/// What evaluating the measures alone says.
#[derive(Default)]
pub(crate) struct Alone {
    /// The table, the name and the error of each measure that fails at its grand total.
    pub failing: Vec<(String, String, String)>,
    pub evaluated: usize,
    /// Not reached in time, stopped by their own limit, or without their data here.
    pub unchecked: usize,
}

/// Each measure of the model evaluated alone, within [`DATA_BUDGET`] in all: one that fails is said
/// though no visual shows it.
pub(crate) fn measures_alone(s: &Session) -> Alone {
    let mut out = Alone::default();
    let started = Instant::now();
    let measures = s.model.iter().flat_map(|m| &m.tables);
    for (t, x) in measures.flat_map(|t| t.measures.iter().map(move |x| (t, x))) {
        let left = DATA_BUDGET.saturating_sub(started.elapsed());
        if left.is_zero() || s.is_cancelled() {
            out.unchecked = out.unchecked.saturating_add(1);
            continue;
        }
        match measure_alone(s, &x.name, left.min(MEASURE_BUDGET)) {
            Ok(_) => out.evaluated = out.evaluated.saturating_add(1),
            // (what this machine has no data, time or memory for says nothing of the measure)
            Err(why)
                if why.contains(preview::DATA_UNAVAILABLE)
                    || why.contains(preview::OVER_BUDGET)
                    || bicraft_mem::Refused::is_said_in(&why) =>
            {
                out.unchecked = out.unchecked.saturating_add(1);
            }
            Err(why) => {
                out.evaluated = out.evaluated.saturating_add(1);
                out.failing.push((t.name.clone(), x.name.clone(), why));
            }
        }
    }
    out
}

/// The measure `name` evaluated alone, at its grand total.
pub(crate) fn measure_alone(s: &Session, name: &str, most: Duration) -> Result<Value, String> {
    let most = u64::try_from(most.as_millis()).unwrap_or(u64::MAX);
    // (a server's own limit on a query holds here too)
    let cap = s.server_config().and_then(crate::ServerConfig::dax_timeout_cap);
    let most = cap.map_or(most, |c| most.min(c)).max(1);
    let query = format!("EVALUATE ROW(\"v\", {})", dax_measure(name));
    preview::dax_evaluate(s, &json!({"query": query, "timeout_ms": most, "max_rows": 1}))
}

/// Whether a visual's data hold no value at all.
fn is_empty(d: &Value) -> bool {
    let Some(rows) = d.get("rows").and_then(Value::as_array) else {
        return false;
    };
    rows.iter()
        .all(|r| r.as_array().is_some_and(|cells| cells.iter().all(Value::is_null)))
}

/// Which tables have rows in the session.
struct Rows<'s> {
    s: &'s Session,
    names: ModelIndex<'s>,
    known: HashMap<String, bool>,
}

impl Rows<'_> {
    /// Whether the visual's fields name tables, all with rows. Those of a DirectQuery table are not
    /// asked for: its source would send them all.
    fn all_have(&mut self, v: &Visual) -> bool {
        let mut any = false;
        for b in &v.fields {
            let t = match &b.field {
                FieldRef::Column { table, .. }
                | FieldRef::Aggregation { table, .. }
                | FieldRef::Measure { table, .. } => table,
                FieldRef::Other { .. } => continue,
            };
            any = true;
            if !self.has(t) {
                return false;
            }
        }
        any
    }

    fn has(&mut self, table: &str) -> bool {
        let key = table.to_lowercase();
        if let Some(known) = self.known.get(&key) {
            return *known;
        }
        let column = self
            .names
            .table(table)
            .and_then(|t| t.columns.iter().find(|c| !c.is_row_number()));
        // a table of measures has no column
        let has = !preview::read_from_source(self.s, table)
            && column.is_none_or(|c| {
                let any = crate::preview::check_column(self.s, table, &c.name, MAX_ROWS, |v| !v.is_empty());
                any.ok().flatten().unwrap_or(false)
            });
        self.known.insert(key, has);
        has
    }
}

/// Which tables a filter on a table reaches, and which tables a measure reads.
struct Reach<'m> {
    names: ModelIndex<'m>,
    graph: DependencyGraph,
    edges: HashMap<String, Vec<String>>,
    /// The model's functions, upper-cased: the graph does not follow their bodies.
    functions: Vec<String>,
    /// What [`Reach::from`] and [`Reach::read_by`] gave, by table and by measure.
    reached: HashMap<String, Rc<HashSet<String>>>,
    read: HashMap<(String, String), Option<Rc<HashSet<String>>>>,
}

impl<'m> Reach<'m> {
    fn new(m: &'m SemanticModel) -> Self {
        let mut edges: HashMap<String, Vec<String>> = HashMap::new();
        // an inactive relationship counts: a measure may activate it
        for r in &m.relationships {
            for (from, to) in filters(r) {
                edges.entry(from).or_default().push(to);
            }
        }
        Self {
            names: ModelIndex::new(m),
            graph: dependencies(m),
            edges,
            functions: bicraft_dax::udf::model_function_names(m)
                .iter()
                .map(|n| n.to_ascii_uppercase())
                .collect(),
            reached: HashMap::new(),
            read: HashMap::new(),
        }
    }

    /// The tables a filter on `table` reaches, itself included (lower-cased).
    fn from(&mut self, table: &str) -> Rc<HashSet<String>> {
        if let Some(known) = self.reached.get(&table.to_lowercase()) {
            return Rc::clone(known);
        }
        let mut seen = HashSet::from([table.to_lowercase()]);
        let mut todo = vec![table.to_lowercase()];
        while let Some(t) = todo.pop() {
            for n in self.edges.get(&t).into_iter().flatten() {
                if seen.insert(n.clone()) {
                    todo.push(n.clone());
                }
            }
        }
        let seen = Rc::new(seen);
        self.reached.insert(table.to_lowercase(), Rc::clone(&seen));
        seen
    }

    /// The tables `field`'s value is read from, through the measures it calls (lower-cased).
    /// `None`: not known, or more than this check says something of (a calculation group, a field
    /// parameter, DAX that sets its own relationships or calls a function of the model).
    fn read_by(&mut self, field: &FieldRef) -> Option<Rc<HashSet<String>>> {
        match field {
            FieldRef::Aggregation { table, .. } => Some(Rc::new(HashSet::from([table.to_lowercase()]))),
            FieldRef::Measure { table, measure } => {
                let key = (table.to_lowercase(), measure.to_lowercase());
                if let Some(known) = self.read.get(&key) {
                    return known.clone();
                }
                let found = self.read_by_measure(table, measure).map(Rc::new);
                self.read.insert(key, found.clone());
                found
            }
            _ => None,
        }
    }

    fn read_by_measure(&self, table: &str, name: &str) -> Option<HashSet<String>> {
        let mut out = HashSet::new();
        let mut seen: HashSet<ObjectRef> = HashSet::new();
        let mut todo = vec![ObjectRef::Measure {
            table: table.to_string(),
            name: name.to_string(),
        }];
        while let Some(o) = todo.pop() {
            if seen.len() > MAX_FOLLOWED {
                return None;
            }
            if !seen.insert(o.clone()) {
                continue;
            }
            match &o {
                ObjectRef::Measure { table, name } => {
                    let (_, x) = self.names.table_measure(table, name)?;
                    let dax = x.expression.to_ascii_uppercase();
                    if dax.contains("CROSSFILTER") || self.functions.iter().any(|f| dax.contains(f)) {
                        return None;
                    }
                    todo.extend(self.graph.dependencies_of(&o).into_iter().cloned());
                }
                ObjectRef::Column { table, .. } | ObjectRef::Table { name: table } => {
                    out.insert(table.to_lowercase());
                }
                ObjectRef::RowFilter { .. } => {}
            }
        }
        Some(out)
    }

    /// The first grouping column of `v` that filters none of its values.
    fn unfiltered(&mut self, v: &Visual) -> Option<String> {
        let mut values = Vec::new();
        for b in &v.fields {
            if matches!(b.field, FieldRef::Column { .. }) {
                continue;
            }
            let read = self.read_by(&b.field)?;
            // a measure that reads no table is the same for every group on purpose
            if read.is_empty() {
                return None;
            }
            values.push((&b.field, read));
        }
        let (first, _) = values.first()?;
        let label = match first {
            FieldRef::Measure { measure, .. } => dax_measure(measure),
            FieldRef::Aggregation { table, column, .. } => dax_column(table, column),
            _ => return None,
        };
        v.fields.iter().find_map(|b| {
            let FieldRef::Column { table, column } = &b.field else {
                return None;
            };
            let t = self.names.table(table)?;
            if t.extra.contains_key("calculationGroup") || parameter(t) {
                return None;
            }
            let reached = self.from(table);
            values
                .iter()
                .all(|(_, read)| read.is_disjoint(&reached))
                .then(|| {
                    format!(
                        "{} does not filter {label}: no relationship leads from its table to the values, so \
                         each group shows the same total",
                        dax_column(&t.name, column)
                    )
                })
        })
    }
}

/// Whether `t` lists fields (a field parameter): its column stands for them.
fn parameter(t: &bicraft_model::Table) -> bool {
    bicraft_dax::deps::calculated_table_expression(t)
        .is_some_and(|e| e.to_ascii_uppercase().contains("NAMEOF"))
}

/// The directions `r` filters in, as (table, table) lower-cased: the one side the many side, both
/// ways when it is set so.
fn filters(r: &Relationship) -> Vec<(String, String)> {
    let (f, t) = (r.from_table.to_lowercase(), r.to_table.to_lowercase());
    let (fc, tc) = cards(r);
    let forward = (t.clone(), f.clone());
    let back = (f, t);
    if is_both(r.cross_filtering_behavior.as_deref()) || fc == tc {
        vec![forward, back]
    } else if fc == "one" {
        vec![back]
    } else {
        vec![forward]
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::Session;

    /// A visual whose values the server had no memory for has nothing wrong: it was not checked.
    #[test]
    fn a_refusal_for_memory_is_no_fault_of_the_report() {
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        let mut s = Session::new();
        s.preview.set_memory_pool(pool);
        let mut run = |id: &str, p| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        run("model.new", json!({"name": "Shop"}));
        run("table.import", json!({"name": "T", "csv": "A,B\n1,2\n3,4\n"}));
        run("report.new", json!({"pages": ["One"]}));
        run(
            "visual.add",
            json!({"page": "One", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
                   "fields": [{"role": "Values", "field": "T[A]"}, {"role": "Values", "field": "Sum(T[B])"}]}),
        );
        pool.set_limit(Some(1));
        let v = run("report.validate", json!({"values": true}));
        assert!(!v.to_string().contains("its values give an error"), "{v}");
        assert_eq!(v["values_not_checked"], 1, "{v}");
        // nor is that page one to keep: the memory comes back
        let refused = s.snapshot();
        assert!(crate::watch::short_for_now(&refused), "{refused}");
        pool.set_limit(None);
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let snap = s.snapshot();
        assert!(!crate::watch::short_for_now(&snap), "{snap}");
    }
}
