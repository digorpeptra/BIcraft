//! The values a report names, as a caller under a server's model roles may be told them
//! (`docs/dev/auth.md`, "Values and sizes they are not told"). A report's author writes values
//! of the model into the report: a filter's items, a slicer's selection, a bookmark's, the points excluded, a member's colour,
//! the members expanded. The roles filter the rows of the model, not the text of the report, so
//! such a value may be one of a row the caller does not see.
//!
//! [`Told`] writes a phrase in place of each: a value of a column whose rows the roles restrict,
//! which no row they keep holds ([`Session::seen_values`]). Whether a hidden row holds it is not
//! told: a value no row holds reads the same. What is described changes, never what is evaluated:
//! the author's filters apply as written, and as no visible row holds the value, the phrase in its
//! place would keep the same rows.
//!
//! The values are found by the shapes the reports write them in: `In`, `Comparison` (and its
//! `Contains`, `StartsWith`, `EndsWith`, `Between`) over a column or a hierarchy's level, in
//! filters as in the selectors of the formatting; `expansionStates`' identities; and, in the
//! reader's state and a matrix's data, the lists of members by level. A bound (`>= 100`) on a
//! number or a date is the author's rule, not a row's value: it stays.
//! Role: filter report value (server)

use std::collections::HashMap;

use bicraft_report::{FieldRef, Report, Visual};
use bicraft_vertipaq::system::TextStorage;
use serde_json::{Map, Value, json};

use crate::preview::{Seen, number_bits};
use crate::{Interactions, Session};

/// Deepest JSON read; what is below is taken out.
const MAX_DEPTH: usize = 64;

/// A column, as (table, column).
type Column = (String, String);

/// How a literal is compared with the column.
#[derive(Clone, Copy, PartialEq)]
enum Test {
    /// It is one of the values.
    Equal,
    /// The values are on one side of it.
    Bound,
    /// It is a part of the values.
    Part,
}

/// What a caller under a server's model roles may be told of the values a report names.
pub(crate) struct Told<'a> {
    s: &'a Session,
    keys: TextStorage,
    /// What stands for a value the caller does not see.
    phrase: String,
    seen: HashMap<Column, Seen>,
}

impl<'a> Told<'a> {
    /// `None`: no server's model roles hold the current call, everything is told.
    pub(crate) fn of(s: &'a Session) -> Option<Told<'a>> {
        crate::call_scope::served_now()?;
        Some(Told {
            s,
            keys: crate::datasrc::member_keys(s.model.as_ref()),
            phrase: s.ui_language_now().unseen_value().to_string(),
            seen: HashMap::new(),
        })
    }

    fn seen(&mut self, column: &Column) -> Seen {
        let key = (column.0.to_lowercase(), column.1.to_lowercase());
        if let Some(s) = self.seen.get(&key) {
            return s.clone();
        }
        let seen = self.s.seen_values(&column.0, &column.1);
        self.seen.insert(key, seen.clone());
        seen
    }

    /// A value of `column`, one of numbers or of dates, that no row the caller sees holds; `None`: it holds texts.
    fn of_no_row(&mut self, column: &Column) -> Option<Value> {
        use bicraft_model::DataType as T;
        // (within what a fixed decimal number holds)
        const FAR: i64 = -922_337_203_685_477;
        let t = self.s.model.as_ref()?.table(&column.0)?;
        let c = t
            .columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(&column.1))?;
        let make: fn(i64) -> Value = match c.data_type {
            T::Int64 | T::Double | T::Decimal => |i| json!(FAR.saturating_add(i)),
            T::DateTime => |i| json!(format!("{:04}-12-30", 9_000_i64.saturating_add(i))),
            _ => return None,
        };
        (0..999).map(make).find(|v| !self.shows(column, v, Test::Equal))
    }

    /// Whether the caller sees `v`, a value a report compares with `column` by `test`.
    fn shows(&mut self, column: &Column, v: &Value, test: Test) -> bool {
        let seen = match self.seen(column) {
            Seen::Every => return true,
            Seen::Only(seen) => Some(seen),
            Seen::Nothing => None,
        };
        match v {
            Value::String(t) => {
                // (a date's literal has its time, midnight too)
                let date = t.strip_suffix("T00:00:00").unwrap_or(t);
                let is_date = date.len() >= 10
                    && date.bytes().take(4).all(|b| b.is_ascii_digit())
                    && date.as_bytes().get(4) == Some(&b'-');
                if test == Test::Bound && is_date {
                    return true;
                }
                seen.is_some_and(|seen| {
                    if test == Test::Part {
                        let part = t.to_lowercase();
                        return seen.lower.iter().any(|x| x.contains(&part));
                    }
                    seen.texts.contains(&self.keys.equivalence_key(t)) || seen.dates.contains(date)
                })
            }
            Value::Number(n) => {
                test == Test::Bound
                    || seen.is_some_and(|seen| {
                        n.as_f64().is_some_and(|x| seen.numbers.contains(&number_bits(x)))
                    })
            }
            // blank, true and false name no row
            _ => true,
        }
    }

    /// The column expression `e` reads, its `Source` aliases in `aliases`.
    fn column(&self, e: &Value, aliases: &Map<String, Value>) -> Option<Column> {
        if let Some(c) = e.get("Column") {
            let source = c.get("Expression")?.get("SourceRef")?;
            let table = match source.get("Entity").and_then(Value::as_str) {
                Some(t) => t,
                None => aliases.get(source.get("Source")?.as_str()?)?.as_str()?,
            };
            return Some((table.to_string(), c.get("Property")?.as_str()?.to_string()));
        }
        if let Some(g) = bicraft_report::query::group_ref(e) {
            return Some(g);
        }
        let hl = e.get("HierarchyLevel")?;
        let h = hl.get("Expression")?.get("Hierarchy")?;
        let source = h.get("Expression")?.get("SourceRef")?;
        let table = match source.get("Entity").and_then(Value::as_str) {
            Some(t) => t,
            None => aliases.get(source.get("Source")?.as_str()?)?.as_str()?,
        };
        let (hierarchy, level) = (h.get("Hierarchy")?.as_str()?, hl.get("Level")?.as_str()?);
        let t = self.s.model.as_ref()?.table(table)?;
        let named = |v: &Value, n: &str| {
            v.get("name")
                .and_then(Value::as_str)
                .is_some_and(|x| x.eq_ignore_ascii_case(n))
        };
        let column = t
            .extra
            .get("hierarchies")?
            .as_array()?
            .iter()
            .find(|x| named(x, hierarchy))?
            .get("levels")?
            .as_array()?
            .iter()
            .find(|x| named(x, level))?
            .get("column")?
            .as_str()?;
        Some((t.name.clone(), column.to_string()))
    }

    /// The columns of `v`'s fields of `role` (`None`: of every role), a field that is not a
    /// column as `None`.
    fn columns(&self, v: &Visual, role: Option<&str>) -> Vec<Option<Column>> {
        let none = Map::new();
        v.fields
            .iter()
            .filter(|b| role.is_none_or(|r| b.role.eq_ignore_ascii_case(r)))
            .map(|b| match &b.field {
                FieldRef::Column { table, column } => Some((table.clone(), column.clone())),
                FieldRef::Other { raw } => self.column(raw, &none),
                _ => None,
            })
            .collect()
    }

    /// Writes the phrase over literal `x` (`{"Literal": {"Value": …}}`) when the caller does not
    /// see its value in `column`.
    fn literal(&mut self, column: &Column, x: &mut Value, test: Test) {
        if x.get("Literal").is_none() {
            return;
        }
        let value = crate::preview::literal_value(x);
        if !self.shows(column, &value, test) {
            *x = json!({"Literal": {"Value": crate::visual_props::quote(&self.phrase)}});
        }
    }

    /// Writes the phrase over each value of `v`, report JSON, the caller does not see.
    pub(crate) fn json(&mut self, v: &mut Value) {
        self.walk(v, &Map::new(), 0);
    }

    fn walk(&mut self, v: &mut Value, aliases: &Map<String, Value>, depth: usize) {
        if depth > MAX_DEPTH {
            // too deep to read: fail closed
            *v = Value::Null;
            return;
        }
        let next = depth.saturating_add(1);
        match v {
            Value::Array(list) => list.iter_mut().for_each(|x| self.walk(x, aliases, next)),
            Value::Object(o) => {
                let own = crate::role_metadata::aliases_of(o, aliases);
                let aliases = own.as_ref().unwrap_or(aliases);
                if let Some(x) = o.get_mut("In") {
                    self.list(x, aliases);
                }
                if let Some(x) = o.get_mut("Comparison") {
                    let equal = x.get("ComparisonKind").and_then(Value::as_u64).unwrap_or(0) == 0;
                    self.sides(x, aliases, if equal { Test::Equal } else { Test::Bound });
                }
                for k in ["Contains", "StartsWith", "EndsWith"] {
                    if let Some(x) = o.get_mut(k) {
                        self.sides(x, aliases, Test::Part);
                    }
                }
                if let Some(x) = o.get_mut("Between")
                    && let Some(c) = x.get("Expression").and_then(|e| self.column(e, aliases))
                {
                    for k in ["LowerBound", "UpperBound"] {
                        if let Some(b) = x.get_mut(k) {
                            self.literal(&c, b, Test::Bound);
                        }
                    }
                }
                o.values_mut().for_each(|x| self.walk(x, aliases, next));
            }
            _ => {}
        }
    }

    /// An `In`: each row of values, the rows that read alike once.
    fn list(&mut self, x: &mut Value, aliases: &Map<String, Value>) {
        let columns: Vec<Option<Column>> = x
            .get("Expressions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|e| self.column(e, aliases))
            .collect();
        let Some(Value::Array(rows)) = x.get_mut("Values") else {
            return;
        };
        let mut changed: Vec<Value> = Vec::new();
        rows.retain_mut(|row| {
            let before = row.clone();
            for (value, column) in row.as_array_mut().into_iter().flatten().zip(&columns) {
                if let Some(c) = column {
                    self.literal(c, value, Test::Equal);
                }
            }
            if *row == before {
                return true;
            }
            let first = !changed.contains(row);
            if first {
                changed.push(row.clone());
            }
            first
        });
    }

    /// The `Left` and `Right` of a condition: a column and a literal, either way round.
    fn sides(&mut self, x: &mut Value, aliases: &Map<String, Value>, test: Test) {
        for (column, literal) in [("Left", "Right"), ("Right", "Left")] {
            if let Some(c) = x.get(column).and_then(|e| self.column(e, aliases))
                && let Some(l) = x.get_mut(literal)
            {
                self.literal(&c, l, test);
            }
        }
    }

    /// Member `x` of level `level` of `columns`; a level that names no column is judged by all of
    /// them ([`Told::loose`]).
    fn member(&mut self, columns: &[Option<Column>], level: usize, x: &mut Value) {
        match columns.get(level) {
            Some(Some(c)) => {
                let c = c.clone();
                if !self.shows(&c, x, Test::Equal) {
                    *x = json!(self.phrase);
                }
            }
            _ => self.loose(columns, x),
        }
    }

    /// A value of one of `columns`, which is not said: told when a column the roles restrict
    /// shows it, or when they restrict none.
    fn loose(&mut self, columns: &[Option<Column>], x: &mut Value) {
        let mut restricted = false;
        for c in columns.iter().flatten() {
            if matches!(self.seen(c), Seen::Every) {
                continue;
            }
            restricted = true;
            if self.shows(c, x, Test::Equal) {
                return;
            }
        }
        if restricted {
            *x = json!(self.phrase);
        }
    }

    /// The members of `paths`, lists of values from level `top` of `columns` on; the paths that
    /// read alike once.
    fn paths(&mut self, columns: &[Option<Column>], top: usize, paths: Option<&mut Value>) {
        let Some(Value::Array(paths)) = paths else {
            return;
        };
        let mut kept: Vec<Value> = Vec::new();
        paths.retain_mut(|path| {
            for (i, x) in path.as_array_mut().into_iter().flatten().enumerate() {
                self.member(columns, top.saturating_add(i), x);
            }
            let first = !kept.contains(path);
            if first {
                kept.push(path.clone());
            }
            first
        });
    }

    /// The `expansionStates` of `v`: the identities of the members expanded or collapsed.
    fn expansions(&mut self, v: &mut Visual) {
        let Some(mut states) = v.visual_extra.remove("expansionStates") else {
            return;
        };
        for state in states.as_array_mut().into_iter().flatten() {
            let role = state
                .get("roles")
                .and_then(|r| r.get(0))
                .and_then(Value::as_str)
                .map(str::to_string);
            let columns = self.columns(v, role.as_deref());
            if let Some(root) = state.get_mut("root") {
                self.identities(&columns, 0, root);
            }
        }
        v.visual_extra.insert("expansionStates".into(), states);
    }

    fn identities(&mut self, columns: &[Option<Column>], level: usize, node: &mut Value) {
        if level > MAX_DEPTH {
            *node = Value::Null;
            return;
        }
        for child in node
            .get_mut("children")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            for x in child
                .get_mut("identityValues")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let mut value = crate::preview::literal_value(x);
                let before = value.clone();
                self.member(columns, level, &mut value);
                if value != before {
                    *x = json!({"Literal": {"Value": crate::visual_props::quote(&self.phrase)}});
                }
            }
            self.identities(columns, level.saturating_add(1), child);
        }
    }

    /// `r` as the caller may be told it: its filters, and its visuals' queries and formatting.
    pub(crate) fn report(&mut self, r: &Report) -> Report {
        let mut out = r.clone();
        if let Some(f) = out.filter_config.as_mut() {
            self.json(f);
        }
        for p in &mut out.pages {
            if let Some(f) = p.filter_config.as_mut() {
                self.json(f);
            }
            p.extra.values_mut().for_each(|x| self.json(x));
            for v in &mut p.visuals {
                self.visual(v);
            }
        }
        // the phone layout's formatting
        out.extra.values_mut().for_each(|x| self.json(x));
        out
    }

    fn visual(&mut self, v: &mut Visual) {
        if let Some(f) = v.filter_config.as_mut() {
            self.json(f);
        }
        v.visual_extra.values_mut().for_each(|x| self.json(x));
        v.extra.values_mut().for_each(|x| self.json(x));
        self.expansions(v);
        // an organization chart's collapsed nodes, by their ids
        let nodes = crate::chart_pack::stored_toggled(v);
        if !nodes.is_empty() {
            let columns = self.columns(v, None);
            let told: Vec<String> = nodes
                .iter()
                .filter(|n| {
                    let mut x = json!(n);
                    self.loose(&columns, &mut x);
                    x == json!(n)
                })
                .cloned()
                .collect();
            if told.len() != nodes.len() {
                crate::chart_pack::put_toggled(v, &told);
            }
        }
        let categories = self.columns(v, Some("Category"));
        for row in v
            .visual_extra
            .get_mut(crate::interact::reader::GANTT_STATE)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            for (i, x) in row
                .get_mut("path")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
                .enumerate()
            {
                self.member(&categories, i, x);
            }
        }
    }

    /// The members a matrix's data say are expanded (`row_expansion`, `column_expansion`).
    pub(crate) fn data(&mut self, v: &Visual, data: &mut Value) {
        for (key, role) in [("row_expansion", "Rows"), ("column_expansion", "Columns")] {
            if data.get(key).is_some_and(Value::is_object) {
                let columns = self.columns(v, Some(role));
                self.paths(&columns, 0, data.pointer_mut(&format!("/{key}/toggled")));
            }
        }
    }

    /// The drill state of `v` (`path`: the members drilled into; the members expanded).
    pub(crate) fn drill(&mut self, v: &Visual, d: &mut Value) {
        let role = d.get("role").and_then(Value::as_str).map(str::to_string);
        let columns = self.columns(v, role.as_deref());
        let level = |x: &Value, k: &str| {
            x.get(k)
                .and_then(Value::as_u64)
                .and_then(|l| usize::try_from(l).ok())
                .unwrap_or(0)
        };
        let top = level(d, "top");
        for step in d
            .get_mut("path")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let at = level(step, "level");
            if let Some(x) = step.get_mut("value") {
                self.member(&columns, at, x);
            }
        }
        self.paths(&columns, top, d.pointer_mut("/expansion/toggled"));
    }

    /// The reader's state ([`Interactions::state_json`]): what a bookmark of the report put in it.
    pub(crate) fn state(&mut self, state: &mut Value) {
        let visual = |s: &'a Session, x: &Value| -> Option<&'a Visual> {
            let name = |k: &str| x.get(k).and_then(Value::as_str);
            let (page, visual) = (name("page")?, name("visual")?);
            let pages = &s.report.as_ref()?.pages;
            let p = pages.iter().find(|p| p.name == page)?;
            p.visuals.iter().find(|v| v.name == visual)
        };
        let list = |state: &mut Value, key: &str| -> Vec<Value> {
            match state.get_mut(key) {
                Some(Value::Array(l)) => std::mem::take(l),
                _ => Vec::new(),
            }
        };
        for key in ["slicers", "pending", "drills", "trees", "gantt", "selections"] {
            let mut entries = list(state, key);
            if entries.is_empty() {
                continue;
            }
            for x in &mut entries {
                let Some(v) = visual(self.s, x) else { continue };
                let columns = self.columns(v, None);
                match key {
                    "slicers" | "pending" => {
                        if let Some(values) = x.get_mut("values") {
                            self.values(&columns, values);
                        }
                    }
                    "drills" => {
                        if let Some(d) = x.get_mut("drill") {
                            self.drill(v, d);
                        }
                    }
                    "trees" => {
                        for value in x
                            .pointer_mut("/state/path")
                            .and_then(Value::as_array_mut)
                            .into_iter()
                            .flatten()
                        {
                            self.loose(&columns, value);
                        }
                    }
                    "gantt" => {
                        let categories = self.columns(v, Some("Category"));
                        for row in x
                            .get_mut("rows")
                            .and_then(Value::as_array_mut)
                            .into_iter()
                            .flatten()
                        {
                            for (i, value) in row
                                .get_mut("path")
                                .and_then(Value::as_array_mut)
                                .into_iter()
                                .flatten()
                                .enumerate()
                            {
                                self.member(&categories, i, value);
                            }
                        }
                    }
                    _ => self.points(x.get_mut("points")),
                }
            }
            state[key] = Value::Array(entries);
        }
        self.json(state);
    }

    /// The values of `list`, those that read alike once.
    fn values(&mut self, columns: &[Option<Column>], list: &mut Value) {
        let Value::Array(list) = list else { return };
        let mut told = false;
        list.retain_mut(|x| {
            let before = x.clone();
            // (an item of a hierarchy slicer is the list of its members)
            if let Value::Array(path) = x {
                for (i, m) in path.iter_mut().enumerate() {
                    self.member(columns, i, m);
                }
            } else {
                self.loose(columns, x);
            }
            *x == before || !std::mem::replace(&mut told, true)
        });
    }

    /// Selected points, `[[{table, column, v}]]`.
    fn points(&mut self, points: Option<&mut Value>) {
        for x in points
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .filter_map(Value::as_array_mut)
            .flatten()
        {
            let name = |k: &str| x.get(k).and_then(Value::as_str).map(str::to_string);
            if let (Some(t), Some(c)) = (name("table"), name("column"))
                && let Some(v) = x.get_mut("v")
            {
                self.member(&[Some((t, c))], 0, v);
            }
        }
    }

    /// The visuals of a snapshot of `r`, the report whose data it shows: the members expanded,
    /// drilled into and selected.
    pub(crate) fn snapshot(&mut self, r: &Report, snap: &mut Value) {
        for p in snap
            .pointer_mut("/report/pages")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let page = p
                .get("name")
                .and_then(Value::as_str)
                .and_then(|n| r.pages.iter().find(|x| x.name == n));
            let Some(page) = page else { continue };
            for x in p
                .get_mut("visuals")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                let v = x
                    .get("name")
                    .and_then(Value::as_str)
                    .and_then(|n| page.visuals.iter().find(|v| v.name == n));
                let Some(v) = v else { continue };
                if let Some(d) = x.get_mut("data") {
                    self.data(v, d);
                }
                if let Some(d) = x.get_mut("drill") {
                    self.drill(v, d);
                }
                // the points a bookmark selected, by the visual's data columns
                let columns = self.columns(v, None);
                for value in x
                    .pointer_mut("/interaction/selected/points")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_array_mut)
                    .flatten()
                {
                    let c = value.get("c").and_then(Value::as_u64);
                    let c = c.and_then(|c| usize::try_from(c).ok()).unwrap_or(usize::MAX);
                    if let Some(value) = value.get_mut("v") {
                        self.member(&columns, c, value);
                    }
                }
            }
        }
    }
}

impl Session {
    /// `report` as the caller of a server's model roles may be told it ([`Told::report`]);
    /// `None`: as it is.
    pub(crate) fn told_report(&self, report: &Report) -> Option<Report> {
        Some(Told::of(self)?.report(report))
    }

    /// Under a server's model roles, a filter `p` whose items are those the reader was told,
    /// without the phrase that stands for the values it does not see: no row it sees has one. Where the
    /// phrase is all there is, a column of numbers or dates, which no text can be compared with, is given one
    /// that no row the reader sees holds ([`Told::of_no_row`]). `None`: as it is.
    pub(crate) fn given_back(&self, p: &Value) -> Option<Value> {
        if p.get("action").and_then(Value::as_str) != Some("filter") {
            return None;
        }
        let mut told = Told::of(self)?;
        let phrase = json!(told.phrase);
        let mut out = p.clone();
        for k in ["in", "not_in"] {
            if let Some(Value::Array(list)) = out.get_mut(k)
                && list.iter().any(|x| *x != phrase)
            {
                list.retain(|x| *x != phrase);
            }
        }
        let conditions = out.get("conditions").and_then(Value::as_array);
        let named = conditions
            .into_iter()
            .flatten()
            .filter_map(|c| c.get("value"))
            .chain(out.get("value"))
            .chain(["in", "not_in"].iter().filter_map(|k| out.get(*k)?.get(0)))
            .any(|x| *x == phrase);
        if named
            && let Some(field) = p.get("field").and_then(Value::as_str)
            && let Ok(field) = crate::refs::resolve_field(self.model.as_ref(), field)
            && let FieldRef::Column { table, column } = field.field
            && let Some(other) = told.of_no_row(&(table, column))
        {
            let put = |x: &mut Value| {
                if *x == phrase {
                    *x = other.clone();
                }
            };
            for k in ["in", "not_in"] {
                if let Some(x) = out.get_mut(k).and_then(|l| l.get_mut(0)) {
                    put(x);
                }
            }
            if let Some(x) = out.get_mut("value") {
                put(x);
            }
            for c in out
                .get_mut("conditions")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if let Some(x) = c.get_mut("value") {
                    put(x);
                }
            }
        }
        Some(out)
    }

    /// Under a server's model roles (and `view`'s View as), writes over the values the caller
    /// does not see in `out`, the answer of a reader's action: its state, the filters it hands to
    /// another report.
    pub(crate) fn tell_answer(&self, view: &Interactions, out: &mut Value) {
        let _view_as = crate::call_scope::view_as(view.view_as().cloned());
        let Some(mut told) = Told::of(self) else {
            return;
        };
        if let Some(state) = out.get_mut("state") {
            told.state(state);
        }
        if let Some(handoff) = out.get_mut("cross_report") {
            told.json(handoff);
        }
    }
}

#[cfg(test)]
#[path = "role_values_tests.rs"]
mod tests;
