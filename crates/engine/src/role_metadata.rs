//! The model's metadata as a caller under roles may see it (`docs/dev/auth.md`, "Names they are not told"): the
//! viewer snapshot's model and report parts under a server's model roles, and the DAX `INFO`
//! functions under those roles or View as.
//!
//! What the roles hide ([`Hidden`]) starts from their object-level security
//! (`metadataPermission: none`, the rule of `preview_rls.rs`: hidden when every role hides it)
//! and grows with what is computed from a hidden object, directly or through another such
//! object: Microsoft Learn ("Object-level security", Restrictions) restricts measures, KPIs and
//! detail rows expressions that reference a secured table or column; BIcraft treats calculated
//! columns, calculated tables, calculation items and user-defined functions the same way (Learn
//! is silent on them, and each would show data or text computed from the hidden object). Under
//! the roles a derived measure or calculated column is computed from the hidden one and fails as
//! it does; a calculated table keeps its rows as stored, so the secured state hides the derived
//! ones as well ([`derived_data`], `preview_rls.rs`).
//!
//! The model is copied without those objects: the hidden and derived tables (with their
//! columns, measures and partitions), columns, measures, calculation items and functions; the
//! KPI, detail rows and format string expressions of a kept measure, the default detail rows
//! expression of a kept table, the selection expressions and item format strings of a kept
//! calculation group, when they read a hidden object; the relationships, hierarchies, sort-by
//! columns and perspective members that name a hidden object; the translations of every object
//! no longer listed and the linguistic metadata (Learn: Q&A is not supported on a model with
//! object-level security); the shared expressions and partitions' M text that refer to a hidden
//! table or column, read through the M parser ([`m_leaks`]: a comment naming one, a hidden table
//! read as a query or named in a text literal, a hidden column as a field, a step, a parameter or
//! in a text literal of the queries linked to its table), and the
//! annotations whose value names one ([`names_word`]: annotation values are not DAX, so a
//! hidden name as a whole word counts); and any role definition, row filters included. The report's own measures
//! over a hidden object are hidden as the model's are. When the
//! roles cannot be applied (a role the model lacks, row-level and object-level security from
//! different roles), the copy has no table and no relationship: the metadata fails closed, as the data do.
//!
//! Under a server's model roles the copy also loses the texts that can hold rows as stored
//! ([`drop_row_texts`]): M, calculated tables' DAX, the values of data groups.
//!
//! The viewer's interaction state a reader receives ([`Session::conceal_state`]) and the
//! snapshot's drill and interaction details ([`conceal_annotations`]) leave out what names a
//! hidden object too: a bookmark applied by such a reader still applies whole (its filter on a
//! hidden column makes the visuals it reaches fail, as a report filter does), but its saved
//! filters, slicer, selection, drill and sort state naming one are not sent back.
//! Role: filter model role (server)

use std::collections::{HashMap, HashSet};

use bicraft_dax::deps::ObjectRef;
use bicraft_dax::rename::Renamer;
use bicraft_model::{Annotation, Role, SemanticModel};
use bicraft_report::{FieldRef, Report, Visual};
use serde_json::{Map, Value};

use crate::interact::ViewAs;
use crate::{Interactions, Session};

/// Lower-cased (table, name) pairs.
type Pairs = HashSet<(String, String)>;

/// Deepest JSON a field reference is searched to ([`Hidden::mentioned_in`]).
const MAX_DEPTH: usize = 64;

/// What the roles may not see, every name lower-cased.
#[derive(Debug, Default)]
pub(crate) struct Hidden {
    /// Tables hidden by object-level security, and calculated tables computed from a hidden
    /// object.
    tables: HashSet<String>,
    /// (table, column) hidden by object-level security, and calculated columns computed from a
    /// hidden object.
    columns: Pairs,
    /// (table, measure) reading a hidden object.
    measures: Pairs,
    /// (table, hierarchy) with a level on a hidden column.
    hierarchies: Pairs,
    /// (table, calculation item) reading a hidden object.
    items: Pairs,
    /// User-defined functions reading a hidden object.
    functions: HashSet<String>,
    /// The expressions of kept objects that read a hidden object: (kind as
    /// [`crate::dax_rename::DaxSite::kind`] names it, table, owner: the measure or the
    /// calculation item; empty for a table's).
    expressions: HashSet<(&'static str, String, String)>,
}

fn lower(s: &str) -> String {
    s.to_lowercase()
}

impl Hidden {
    fn is_empty(&self) -> bool {
        self.tables.is_empty() && self.columns.is_empty()
    }

    fn column(&self, table: &str, column: &str) -> bool {
        let t = lower(table);
        self.tables.contains(&t) || self.columns.contains(&(t, lower(column)))
    }

    pub(crate) fn measure(&self, table: &str, measure: &str) -> bool {
        let t = lower(table);
        self.tables.contains(&t) || self.measures.contains(&(t, lower(measure)))
    }

    fn hierarchy(&self, table: &str, hierarchy: &str) -> bool {
        let t = lower(table);
        self.tables.contains(&t) || self.hierarchies.contains(&(t, lower(hierarchy)))
    }

    fn reads(&self, o: &ObjectRef) -> bool {
        match o {
            ObjectRef::Table { name } => self.tables.contains(&lower(name)),
            ObjectRef::Column { table, name } => self.column(table, name),
            ObjectRef::Measure { table, name } => self.measure(table, name),
            ObjectRef::RowFilter { .. } => false,
        }
    }

    /// Whether a report field names a hidden object.
    pub(crate) fn field(&self, f: &FieldRef) -> bool {
        match f {
            FieldRef::Column { table, column } | FieldRef::Aggregation { table, column, .. } => {
                self.column(table, column)
            }
            FieldRef::Measure { table, measure } => self.measure(table, measure),
            FieldRef::Other { raw } => self.mentioned_in(raw),
        }
    }

    /// Whether report JSON (a visual's query and formatting, a filter) names a hidden object
    /// in a field reference: a `SourceRef` entity, a column, measure or hierarchy of one (a
    /// `Source` alias resolves through the `From` list of the filter it is in).
    pub(crate) fn mentioned_in(&self, v: &Value) -> bool {
        self.mentions(v, &Map::new(), 0)
    }

    fn mentions(&self, v: &Value, aliases: &Map<String, Value>, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            // too deep to read: fail closed
            return true;
        }
        match v {
            Value::Array(list) => list
                .iter()
                .any(|x| self.mentions(x, aliases, depth.saturating_add(1))),
            Value::Object(o) => {
                let own = aliases_of(o, aliases);
                let aliases = own.as_ref().unwrap_or(aliases);
                let entity = |x: Option<&Value>| -> Option<String> {
                    let r = x?.get("SourceRef")?;
                    let e = match r.get("Entity").and_then(Value::as_str) {
                        Some(e) => e,
                        None => aliases.get(r.get("Source")?.as_str()?)?.as_str()?,
                    };
                    Some(e.to_string())
                };
                if let Some(e) = o.get("Entity").and_then(Value::as_str)
                    && self.tables.contains(&lower(e))
                {
                    return true;
                }
                if let Some(e) = entity(o.get("Expression")) {
                    let named = |k: &str| o.get(k).and_then(Value::as_str);
                    if named("Property").is_some_and(|p| self.column(&e, p) || self.measure(&e, p))
                        || named("Hierarchy").is_some_and(|h| self.hierarchy(&e, h))
                    {
                        return true;
                    }
                }
                o.values()
                    .any(|x| self.mentions(x, aliases, depth.saturating_add(1)))
            }
            _ => false,
        }
    }
}

/// The aliases inside `o`, report JSON under the aliases `outer`, when `o` is a query or a filter
/// with a `From` list (`{"Name": "s", "Entity": "Sales"}`): alias → entity. Two filters of one
/// visual may give one alias to two tables.
pub(crate) fn aliases_of(o: &Map<String, Value>, outer: &Map<String, Value>) -> Option<Map<String, Value>> {
    let from = o.get("From")?.as_array()?;
    let mut out = outer.clone();
    for f in from {
        if let (Some(n), Some(e)) = (f.get("Name").and_then(Value::as_str), f.get("Entity")) {
            out.insert(n.to_string(), e.clone());
        }
    }
    Some(out)
}

/// What the roles of `security` hide in `m` (`Err`: they cannot be applied).
fn hidden_for(m: &SemanticModel, security: &Result<ViewAs, String>) -> Result<Hidden, String> {
    let v = security.as_ref().map_err(Clone::clone)?;
    let mut roles = Vec::with_capacity(v.roles.len());
    for name in &v.roles {
        let role = m
            .roles
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("the model has no role `{name}`"))?;
        roles.push(role);
    }
    let mut h = hidden_of(m, &roles)?;
    if crate::call_scope::served_now().is_some() {
        let before = h.tables.len();
        h.tables.extend(aggregation_tables(m));
        if h.tables.len() > before {
            derive(m, &mut h);
        }
    }
    Ok(h)
}

/// The user-defined aggregation tables of `m`, lower-cased. A server's model roles hide them:
/// they hold sums over every row of their detail table, which a role's filter on that table does
/// not reach. Microsoft Learn ("User-defined aggregations", Security) has them closed to users
/// with read-only access for that reason.
pub(crate) fn aggregation_tables(m: &SemanticModel) -> HashSet<String> {
    m.tables
        .iter()
        .filter(|t| t.columns.iter().any(|c| c.extra.contains_key("alternateOf")))
        .map(|t| lower(&t.name))
        .collect()
}

/// What the members of `roles` may not see in `m`: their object-level security and what is
/// computed from it (`Err`: row-level and object-level security from different roles).
fn hidden_of(m: &SemanticModel, roles: &[&Role]) -> Result<Hidden, String> {
    let (tables, columns) = crate::preview::object_security(roles)?;
    let mut h = Hidden {
        tables,
        columns,
        ..Hidden::default()
    };
    if !h.is_empty() {
        derive(m, &mut h);
    }
    Ok(h)
}

/// The hidden `tables` and `columns` with the calculated tables and columns of `m` computed from
/// them, directly or not (lower-cased).
pub(crate) fn derived_data(
    m: &SemanticModel,
    tables: HashSet<String>,
    columns: Pairs,
) -> (HashSet<String>, Pairs) {
    let mut h = Hidden {
        tables,
        columns,
        ..Hidden::default()
    };
    if !h.is_empty() {
        derive(m, &mut h);
    }
    (h.tables, h.columns)
}

/// Adds to `h` the objects computed from a hidden one, directly or not, and the expressions of
/// kept objects that read one.
fn derive(m: &SemanticModel, h: &mut Hidden) {
    let sites = crate::dax_rename::model_sites(m);
    let renamer = Renamer::new(m);
    // each site's references and the functions it calls; `None`: its text does not parse
    let refs: Vec<(Option<Vec<ObjectRef>>, Vec<String>)> = sites
        .iter()
        .map(|s| {
            let calls = bicraft_dax::udf::called_functions(m, s.text());
            (
                renamer.references_as_used(s.text(), s.site()),
                calls.iter().map(|f| lower(f)).collect(),
            )
        })
        .collect();
    let reads = |h: &Hidden, i: usize| {
        let Some((objects, calls)) = refs.get(i) else {
            return false;
        };
        calls.iter().any(|f| h.functions.contains(f))
            || match objects {
                Some(objects) => objects.iter().any(|o| h.reads(o)),
                // unparsable text naming a hidden object: fail closed
                None => sites.get(i).is_some_and(|s| names_hidden(h, s.text())),
            }
    };
    // each pass hides at least one more object, or stops
    for _ in 0..=sites.len() {
        let mut changed = false;
        for (i, s) in sites.iter().enumerate() {
            let (t, n) = (lower(s.table()), lower(s.name()));
            let set_has = match s.kind() {
                "measure" => h.measures.contains(&(t.clone(), n.clone())),
                "calculated column" => h.columns.contains(&(t.clone(), n.clone())),
                "calculated table" => h.tables.contains(&t),
                "function" => h.functions.contains(&n),
                "calculation item" => h.items.contains(&(t.clone(), n.clone())),
                _ => continue,
            };
            if set_has || !reads(h, i) {
                continue;
            }
            match s.kind() {
                "measure" => h.measures.insert((t, n)),
                "calculated column" => h.columns.insert((t, n)),
                "calculated table" => h.tables.insert(t),
                "function" => h.functions.insert(n),
                _ => h.items.insert((t, n)),
            };
            changed = true;
        }
        if !changed {
            break;
        }
    }
    for (i, s) in sites.iter().enumerate() {
        let owner = match s.kind() {
            "measure" | "calculated column" | "calculated table" | "function" | "calculation item"
            | "row filter" => continue,
            "calculation item format string" => s.name(),
            _ => s.measure().unwrap_or_default(),
        };
        if reads(h, i) {
            h.expressions.insert((s.kind(), lower(s.table()), lower(owner)));
        }
    }
    for t in &m.tables {
        for hier in t
            .extra
            .get("hierarchies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let hides = hier
                .get("levels")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|l| l.get("column").and_then(Value::as_str))
                .any(|c| h.column(&t.name, c));
            if hides && let Some(n) = hier.get("name").and_then(Value::as_str) {
                h.hierarchies.insert((lower(&t.name), lower(n)));
            }
        }
    }
}

/// Whether `text` names a hidden table or column, ignoring case (for text that does not parse).
fn names_hidden(h: &Hidden, text: &str) -> bool {
    let text = lower(text);
    h.tables.iter().any(|t| text.contains(t.as_str()))
        || h.columns.iter().any(|(_, c)| text.contains(&format!("[{c}]")))
}

/// Whether `text`, an annotation's value or text [`m_leaks`] cannot read (not DAX), names a
/// hidden table or column: its name as a whole word, ignoring case (no letter, digit or
/// underscore next to it). Conservative: a kept object or a string that has a hidden object's
/// name counts too.
fn names_word(h: &Hidden, text: &str) -> bool {
    let text = lower(text);
    h.tables
        .iter()
        .chain(h.columns.iter().map(|(_, c)| c))
        .any(|n| has_word(&text, n))
}

/// Whether `word` occurs in `text` with no letter, digit or underscore on either side.
fn has_word(text: &str, word: &str) -> bool {
    if word.is_empty() {
        return false;
    }
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(word).any(|(i, _)| {
        let before = text.get(..i).and_then(|x| x.chars().next_back());
        let after = i
            .checked_add(word.len())
            .and_then(|e| text.get(e..))
            .and_then(|x| x.chars().next());
        !before.is_some_and(ident) && !after.is_some_and(ident)
    })
}

/// The M texts of a model that refer to a hidden object ([`m_leaks`]).
#[derive(Debug, Default)]
struct MLeaks {
    /// By index in the model's shared expressions.
    expressions: Vec<bool>,
    /// (lower-cased table, partition index).
    partitions: HashSet<(String, usize)>,
}

/// Names through which M reaches queries by text, not by reference: a text using them may read
/// any query, so it is judged by the whole-word rule.
const M_DYNAMIC: [&str; 3] = ["#shared", "#sections", "Expression.Evaluate"];

/// Which M texts of `m` (shared expressions, M partitions) refer to an object `h` hides, read
/// through the M parser (`bicraft_data::m::analyze_all`):
///
/// - a comment naming a hidden table or column as a whole word counts in every text: it is the
///   author's free text, usually about that object;
/// - a hidden table counts where the text reads it as a query (a free name, `Secret` or
///   `#"Secret"`) or a text literal has its name as a whole word (SQL text naming it), not as a
///   field name or a step of that name;
/// - a hidden column of table `T` counts only in the texts whose queries reach `T` or are reached
///   by it through query references (its own partitions, the queries it reads, the queries
///   reading it): there as a field name (`[Email]`, `x[[Email]]`, `[Email = …]`,
///   `type [Email = text]`), a step or a function parameter of its name (which almost always
///   carries the column there) or a whole word in a text literal (`{"Email"}`, SQL text), not as
///   another query's name. Elsewhere its name is a field of another table, a step or a word, and
///   stays.
///
/// What the parser cannot decide keeps the whole-word rule ([`names_word`]): a text that does not
/// parse, one reading queries dynamically ([`M_DYNAMIC`]), and the texts that are not M (a
/// calculated table's DAX, a native query partition).
fn m_leaks(m: &SemanticModel, h: &Hidden) -> MLeaks {
    let is_m = |kind: &str| kind.eq_ignore_ascii_case("m");
    // every M text: (its query, lower-cased; where it is; the text)
    enum At {
        Expression(usize),
        Partition(String, usize),
    }
    let mut texts: Vec<(String, At, &str)> = Vec::new();
    let mut out = MLeaks {
        expressions: vec![false; m.expressions.len()],
        ..MLeaks::default()
    };
    for (i, e) in m.expressions.iter().enumerate() {
        if is_m(&e.kind) {
            texts.push((lower(&e.name), At::Expression(i), &e.expression));
        } else if let Some(x) = out.expressions.get_mut(i) {
            *x = names_word(h, &e.expression);
        }
    }
    for t in &m.tables {
        for (j, p) in t.partitions.iter().enumerate() {
            let Some(x) = p.expression.as_deref() else {
                continue;
            };
            if is_m(&p.source_type) {
                texts.push((lower(&t.name), At::Partition(lower(&t.name), j), x));
            } else if names_word(h, x) {
                out.partitions.insert((lower(&t.name), j));
            }
        }
    }
    let analyses = bicraft_data::m::analyze_all(
        texts.iter().map(|(_, _, x)| (*x).to_string()).collect(),
        &bicraft_data::Limits::default(),
    );
    // the model's queries: its tables (whatever their partitions) and shared expressions
    let queries: HashSet<String> = m
        .tables
        .iter()
        .map(|t| lower(&t.name))
        .chain(m.expressions.iter().map(|e| lower(&e.name)))
        .collect();
    // the queries each text reads; `None`: it cannot be told (judged by the whole-word rule)
    let reads: Vec<Option<HashSet<String>>> = (0..texts.len())
        .map(|i| match analyses.get(i) {
            Some(a)
                if a.syntax.is_none()
                    && !a.references.iter().any(|r| M_DYNAMIC.contains(&r.name.as_str())) =>
            {
                Some(a.references.iter().map(|r| lower(&r.name)).collect())
            }
            _ => None,
        })
        .collect();
    // query -> the queries it reads (an undecided text: every query it names as a word)
    let mut edges: HashMap<&str, HashSet<String>> = HashMap::new();
    for (i, (q, _, text)) in texts.iter().enumerate() {
        let to = edges.entry(q.as_str()).or_default();
        match reads.get(i).and_then(Option::as_ref) {
            Some(r) => to.extend(r.iter().filter(|n| queries.contains(*n)).cloned()),
            None => {
                let text = lower(text);
                to.extend(queries.iter().filter(|n| has_word(&text, n)).cloned());
            }
        }
    }
    let reach = |from: &str| -> HashSet<String> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut todo = vec![from.to_string()];
        while let Some(q) = todo.pop() {
            for n in edges.get(q.as_str()).into_iter().flatten() {
                if seen.insert(n.clone()) {
                    todo.push(n.clone());
                }
            }
        }
        seen
    };
    // each table with a hidden column: the queries it reads
    let mut from_table: HashMap<&str, HashSet<String>> = HashMap::new();
    for (t, _) in &h.columns {
        from_table.entry(t.as_str()).or_insert_with(|| reach(t));
    }
    for (i, (q, at, text)) in texts.iter().enumerate() {
        let leaks = match (reads.get(i).and_then(Option::as_ref), analyses.get(i)) {
            (Some(r), Some(a)) => {
                let read = reach(q);
                let texts: Vec<String> = a.texts.iter().map(|x| lower(x)).collect();
                // a comment is the author's free text: any hidden name in it counts
                a.comments.iter().any(|x| names_word(h, x))
                    || r.iter().any(|n| h.tables.contains(n))
                    || texts.iter().any(|x| h.tables.iter().any(|t| has_word(x, t)))
                    || h.columns.iter().any(|(t, c)| {
                        let touches = q == t
                            || read.contains(t)
                            || from_table.get(t.as_str()).is_some_and(|f| f.contains(q));
                        touches
                            && (a.fields.iter().chain(&a.names).any(|f| lower(f) == *c)
                                || texts.iter().any(|x| has_word(x, c)))
                    })
            }
            _ => names_word(h, text),
        };
        if !leaks {
            continue;
        }
        match at {
            At::Expression(i) => {
                if let Some(x) = out.expressions.get_mut(*i) {
                    *x = true;
                }
            }
            At::Partition(t, j) => {
                out.partitions.insert((t.clone(), *j));
            }
        }
    }
    out
}

/// Removes the annotations whose name or value names a hidden object ([`names_word`]).
fn prune_annotations(list: &mut Vec<Annotation>, h: &Hidden) {
    list.retain(|a| !names_word(h, &a.name) && !names_word(h, &a.value));
}

/// Whether a caller under model roles sees visual `v` only as an error: a field, its query or
/// its formatting names an object the roles hide, or the roles cannot be applied and it has
/// fields.
pub(crate) fn concealed(v: &Visual, hidden: &Result<Hidden, String>) -> bool {
    match hidden {
        Err(_) => !v.fields.is_empty(),
        Ok(h) => {
            v.fields.iter().any(|b| h.field(&b.field)) || v.visual_extra.values().any(|x| h.mentioned_in(x))
        }
    }
}

/// Whether report `r` has visual `visual` on page `page` and it is [`concealed`].
fn concealed_at(r: Option<&Report>, page: &str, visual: &str, hidden: &Result<Hidden, String>) -> bool {
    r.and_then(|r| r.pages.iter().find(|p| p.name == page))
        .and_then(|p| p.visuals.iter().find(|v| v.name == visual))
        .is_some_and(|v| concealed(v, hidden))
}

/// Whether JSON names a hidden column as `{"table": …, "column": …}` (a selected point).
fn names_column(h: &Hidden, v: &Value, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    match v {
        Value::Array(list) => list.iter().any(|x| names_column(h, x, depth.saturating_add(1))),
        Value::Object(o) => {
            let text = |k: &str| o.get(k).and_then(Value::as_str);
            if let (Some(t), Some(c)) = (text("table"), text("column"))
                && h.column(t, c)
            {
                return true;
            }
            o.values().any(|x| names_column(h, x, depth.saturating_add(1)))
        }
        _ => false,
    }
}

/// Whether one entry of an interaction state names a hidden object or belongs to a concealed
/// visual (its own `page` and `visual`, or a drillthrough's `source`); every entry when the
/// roles cannot be applied.
fn state_entry_leaks(x: &Value, r: Option<&Report>, hidden: &Result<Hidden, String>) -> bool {
    let Ok(h) = hidden else {
        return true;
    };
    let at = |v: &Value| {
        let text = |k: &str| v.get(k).and_then(Value::as_str);
        matches!((text("page"), text("visual")), (Some(p), Some(n)) if concealed_at(r, p, n, hidden))
    };
    at(x) || x.get("source").is_some_and(at) || h.mentioned_in(x) || names_column(h, x, 0)
}

/// [`Session::conceal_state`] on the state's JSON.
fn conceal_state_json(state: &mut Value, r: Option<&Report>, hidden: &Result<Hidden, String>) {
    let Some(o) = state.as_object_mut() else {
        return;
    };
    for (k, v) in o.iter_mut() {
        match (k.as_str(), v) {
            // pages and visuals' visibility: no field
            ("back" | "hidden", _) => {}
            // a bookmark's restored filters, by container: the filters naming a hidden object
            ("bookmark_filters", Value::Array(scopes)) => {
                for scope in scopes.iter_mut() {
                    if let Some(Value::Array(list)) = scope.get_mut("filters") {
                        list.retain(|f| match hidden {
                            Ok(h) => !h.mentioned_in(f),
                            Err(_) => false,
                        });
                    }
                }
            }
            (_, Value::Array(list)) => list.retain(|x| !state_entry_leaks(x, r, hidden)),
            ("tooltip", x @ Value::Object(_)) if state_entry_leaks(x, r, hidden) => *x = Value::Null,
            _ => {}
        }
    }
}

/// Under model roles (`hidden`), removes from a snapshot's visuals the drill and interaction
/// details ([`Interactions::annotate`], `annotate_drill`) of the [`concealed`] ones, which are
/// read from the report's visual, and the top-level tooltip when it names a hidden object.
pub(crate) fn conceal_annotations(snap: &mut Value, r: &Report, hidden: &Result<Hidden, String>) {
    if let Some(tip) = snap.pointer_mut("/interaction/tooltip")
        && tip.is_object()
        && state_entry_leaks(tip, Some(r), hidden)
    {
        *tip = Value::Null;
    }
    let Some(pages) = snap.pointer_mut("/report/pages").and_then(Value::as_array_mut) else {
        return;
    };
    for p in pages {
        let Some(page) = p.get("name").and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        for v in p
            .get_mut("visuals")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let name = v.get("name").and_then(Value::as_str).unwrap_or_default();
            if concealed_at(Some(r), &page, name, hidden)
                && let Some(o) = v.as_object_mut()
            {
                o.remove("drill");
                o.remove("interaction");
            }
        }
    }
}

impl Session {
    /// The model and what its roles hide for the current call under a server's model roles
    /// ([`crate::served_roles`]); `None` (the model as it is) otherwise.
    pub(crate) fn served_view(&self) -> Option<(SemanticModel, Result<Hidden, String>)> {
        let hidden = self.served_hidden()?;
        let m = self.model.as_ref()?;
        let mut shown = visible(m, &hidden);
        drop_row_texts(&mut shown);
        Some((shown, hidden))
    }

    /// What the roles hide for the current call under a server's model roles; `None` otherwise.
    fn served_hidden(&self) -> Option<Result<Hidden, String>> {
        crate::call_scope::served_now()?;
        let m = self.model.as_ref()?;
        // (with the report's own measures: one that reads a hidden object is hidden as a model's is)
        let own = self.report.as_ref().map(crate::report_measures::report_measures);
        let whole = own
            .filter(|own| !own.is_empty())
            .map(|own| crate::report_measures::extended_model(m, &own));
        Some(hidden_for(whole.as_ref().unwrap_or(m), &self.security_now()?))
    }

    /// Whether a server's model roles hide `of`, a measure of the report, from the current call's caller.
    pub(crate) fn served_hides(&self, of: &crate::report_measures::ReportMeasure) -> bool {
        match self.served_hidden() {
            None => false,
            Some(Ok(h)) => h.measure(&of.entity, &of.name),
            Some(Err(_)) => true,
        }
    }

    /// Whether the current call's caller, under a server's model roles, sees `v` only as an
    /// error ([`concealed`]).
    pub(crate) fn conceals(&self, v: &Visual) -> bool {
        self.served_hidden().is_some_and(|h| concealed(v, &h))
    }

    /// Under a server's model roles (and `view`'s View as), takes out of `state`, a viewer's
    /// interaction state ([`Interactions::state_json`]), what names an object the roles hide or
    /// belongs to a [`concealed`] visual: slicer, selection, drill, drillthrough, tooltip, sort
    /// and tree entries, and a bookmark's restored filters. The view itself keeps them.
    pub(crate) fn conceal_state(&self, view: &Interactions, state: &mut Value) {
        if crate::call_scope::served_now().is_none() {
            return;
        }
        let _view_as = crate::call_scope::view_as(view.view_as().cloned());
        if let Some(hidden) = self.served_hidden() {
            conceal_state_json(state, self.report.as_ref(), &hidden);
        }
    }

    /// Under a server's model roles, takes out of `handoff`, what a drillthrough gives another report
    /// (`interact_cross.rs`), the filters that name an object the roles hide: the caller carries it from one report to
    /// the other, and could read them. The other report is read through its own roles all the same.
    pub(crate) fn conceal_handoff(&self, view: &Interactions, handoff: &mut Value) {
        let _view_as = crate::call_scope::view_as(view.view_as().cloned());
        let Some(hidden) = self.served_hidden() else {
            return;
        };
        for key in ["values", "point", "context"] {
            if let Some(Value::Array(list)) = handoff.get_mut(key) {
                list.retain(|x| !state_entry_leaks(x, None, &hidden));
            }
        }
    }

    /// The model whose names the current call may use, when a server's model roles hide objects:
    /// what they hide is then not found, as if the model did not have it. `None`: the session's
    /// (also when the roles cannot be applied: every read says so).
    pub(crate) fn named_model(&self) -> Option<SemanticModel> {
        match self.served_hidden()? {
            Ok(h) if !h.is_empty() => Some(visible(self.model.as_ref()?, &Ok(h))),
            _ => None,
        }
    }

    /// The model the `INFO` functions list for the current call: under View as or a server's
    /// model roles ([`Session::security_now`]) the copy those roles may see; `None` otherwise.
    pub(crate) fn secured_model(&self) -> Option<SemanticModel> {
        let m = self.model.as_ref()?;
        let security = self.security_now()?;
        let mut shown = visible(m, &hidden_for(m, &security));
        if crate::call_scope::served_now().is_some() {
            drop_row_texts(&mut shown);
        }
        Some(shown)
    }
}

/// Takes out of a copy for a server's model roles the texts that can hold rows as stored, which
/// no row filter reaches: the M of the shared expressions and partitions (typed-in tables, a
/// source's address or query), a calculated table's DAX, a data group's lists of values. The
/// objects stay, their text empty.
fn drop_row_texts(m: &mut SemanticModel) {
    for e in &mut m.expressions {
        e.expression = String::new();
    }
    for t in &mut m.tables {
        for p in &mut t.partitions {
            p.expression = p.expression.as_ref().map(|_| String::new());
        }
        for c in &mut t.columns {
            if crate::groups::column_definition(c).is_some() {
                c.expression = c.expression.as_ref().map(|_| String::new());
                c.annotations.clear();
                c.extra.remove("extendedProperties");
            }
        }
    }
}

/// What `m` shows to roles hiding `hidden` (`Err`: no table, no relationship).
pub(crate) fn visible(m: &SemanticModel, hidden: &Result<Hidden, String>) -> SemanticModel {
    let mut out = m.clone();
    out.roles.clear();
    let Ok(h) = hidden else {
        out.tables.clear();
        out.relationships.clear();
        out.extra.remove("perspectives");
        out.extra.remove("functions");
        out.extra.remove("cultures");
        return out;
    };
    if h.is_empty() {
        crate::translations::drop_dangling(&mut out);
        return out;
    }
    let expr =
        |kind: &'static str, t: &str, owner: &str| h.expressions.contains(&(kind, lower(t), lower(owner)));
    out.tables.retain(|t| !h.tables.contains(&lower(&t.name)));
    for t in &mut out.tables {
        let name = t.name.clone();
        t.columns.retain(|c| !h.column(&name, &c.name));
        for c in &mut t.columns {
            if c.sort_by_column.as_deref().is_some_and(|s| h.column(&name, s)) {
                c.sort_by_column = None;
            }
        }
        t.measures.retain(|x| !h.measure(&name, &x.name));
        for x in &mut t.measures {
            for (kind, key) in [
                ("kpi target", "kpi"),
                ("kpi status", "kpi"),
                ("kpi trend", "kpi"),
                ("format string expression", "formatStringDefinition"),
                ("detail rows expression", "detailRowsDefinition"),
            ] {
                if expr(kind, &name, &x.name) {
                    x.extra.remove(key);
                }
            }
        }
        if expr("default detail rows expression", &name, "") {
            t.extra.remove("defaultDetailRowsDefinition");
        }
        if let Some(Value::Array(list)) = t.extra.get_mut("hierarchies") {
            list.retain(|x| {
                x.get("name")
                    .and_then(Value::as_str)
                    .is_none_or(|n| !h.hierarchy(&name, n))
            });
        }
        if let Some(Value::Object(g)) = t.extra.get_mut("calculationGroup") {
            for (kind, format, key) in [
                (
                    "multiple or empty selection expression",
                    "multiple or empty selection format string",
                    "multipleOrEmptySelectionExpression",
                ),
                (
                    "no selection expression",
                    "no selection format string",
                    "noSelectionExpression",
                ),
            ] {
                if expr(kind, &name, "") {
                    g.remove(key);
                } else if expr(format, &name, "")
                    && let Some(o) = g.get_mut(key).and_then(Value::as_object_mut)
                {
                    o.remove("formatStringDefinition");
                }
            }
            if let Some(Value::Array(items)) = g.get_mut("calculationItems") {
                let item = |x: &Value| x.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                items.retain(|x| !h.items.contains(&(lower(&name), lower(&item(x)))));
                for x in items.iter_mut() {
                    let n = item(x);
                    if expr("calculation item format string", &name, &n)
                        && let Some(o) = x.as_object_mut()
                    {
                        o.remove("formatStringDefinition");
                    }
                }
            }
        }
    }
    out.relationships
        .retain(|r| !h.column(&r.from_table, &r.from_column) && !h.column(&r.to_table, &r.to_column));
    if let Some(Value::Array(list)) = out.extra.get_mut("functions") {
        list.retain(|f| {
            f.get("name")
                .and_then(Value::as_str)
                .is_none_or(|n| !h.functions.contains(&lower(n)))
        });
    }
    if let Some(Value::Array(list)) = out.extra.get_mut("perspectives") {
        for p in list.iter_mut() {
            prune_perspective(p, h);
        }
    }
    // M text that refers to a hidden object ([`m_leaks`]); annotations, which are not DAX: a
    // hidden name as a whole word
    let leaks = m_leaks(m, h);
    let mut i = 0usize;
    out.expressions.retain(|_| {
        let keep = !leaks.expressions.get(i).copied().unwrap_or(true);
        i = i.saturating_add(1);
        keep
    });
    for e in &mut out.expressions {
        prune_annotations(&mut e.annotations, h);
    }
    for t in &mut out.tables {
        let table = lower(&t.name);
        for (j, p) in t.partitions.iter_mut().enumerate() {
            if leaks.partitions.contains(&(table.clone(), j)) {
                p.expression = None;
            }
        }
        prune_annotations(&mut t.annotations, h);
        for c in &mut t.columns {
            prune_annotations(&mut c.annotations, h);
        }
        for x in &mut t.measures {
            prune_annotations(&mut x.annotations, h);
        }
    }
    for r in &mut out.relationships {
        prune_annotations(&mut r.annotations, h);
    }
    prune_annotations(&mut out.annotations, h);
    // the translations of what is gone, and the Q&A schema, which names every object
    crate::translations::drop_dangling(&mut out);
    for c in out
        .extra
        .get_mut("cultures")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(o) = c.as_object_mut() {
            o.remove("linguisticMetadata");
        }
    }
    out
}

/// Removes from perspective `p` the hidden tables and, in the others, the hidden columns,
/// measures and hierarchies.
fn prune_perspective(p: &mut Value, h: &Hidden) {
    let Some(Value::Array(list)) = p.get_mut("tables") else {
        return;
    };
    let name_of = |v: &Value| v.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    list.retain(|t| !h.tables.contains(&lower(&name_of(t))));
    for t in list.iter_mut() {
        let tn = name_of(t);
        for key in ["columns", "measures", "hierarchies"] {
            if let Some(Value::Array(items)) = t.get_mut(key) {
                items.retain(|x| {
                    let n = name_of(x);
                    match key {
                        "columns" => !h.column(&tn, &n),
                        "measures" => !h.measure(&tn, &n),
                        _ => !h.hierarchy(&tn, &n),
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bicraft_model::{Column, NamedExpression, Partition, Table};
    use serde_json::json;

    use super::*;

    fn note(name: &str, value: &str) -> Annotation {
        Annotation {
            name: name.into(),
            value: value.into(),
        }
    }

    /// M text and annotations are not DAX: the copy drops those naming a hidden table or column
    /// as a whole word, and keeps the others (`Emails` is not `Email`).
    #[test]
    fn the_copy_drops_m_text_and_annotations_naming_a_hidden_object() {
        let mut sales = Table {
            name: "Sales".into(),
            ..Default::default()
        };
        for (c, notes) in [("Region", vec![note("From", "secret.code")]), ("Email", vec![])] {
            sales.columns.push(Column {
                name: c.into(),
                annotations: notes,
                ..Default::default()
            });
        }
        sales.partitions.push(Partition {
            name: "p".into(),
            source_type: "m".into(),
            expression: Some(r#"#table({"Region", "Email"}, {})"#.into()),
            ..Default::default()
        });
        sales.annotations = vec![note("Keyed", "on Email"), note("Count", "Emails sent")];
        let mut m = SemanticModel {
            name: "M".into(),
            tables: vec![sales],
            annotations: vec![note("Audit", "Secret loaded"), note("Plain", "1")],
            ..Default::default()
        };
        m.expressions = vec![
            NamedExpression {
                name: "Contacts".into(),
                kind: "m".into(),
                expression: r#"Table.SelectColumns(Sales, {"EMAIL"})"#.into(),
                ..Default::default()
            },
            NamedExpression {
                name: "Threshold".into(),
                kind: "m".into(),
                expression: "5 meta [IsParameterQuery=true]".into(),
                ..Default::default()
            },
        ];
        let h = Hidden {
            tables: HashSet::from(["secret".to_string()]),
            columns: HashSet::from([("sales".to_string(), "email".to_string())]),
            ..Hidden::default()
        };
        let out = visible(&m, &Ok(h));
        let names = |l: &[Annotation]| l.iter().map(|a| a.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&out.annotations), ["Plain"]);
        let sales = out.tables.first().cloned().unwrap_or_default();
        assert_eq!(names(&sales.annotations), ["Count"]);
        assert!(sales.columns.iter().all(|c| c.annotations.is_empty()));
        assert!(sales.partitions.iter().all(|p| p.expression.is_none()));
        let exprs: Vec<&str> = out.expressions.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(exprs, ["Threshold"]);
        // the model as stored keeps them all
        assert_eq!(m.annotations.len(), 2);
        assert_eq!(m.expressions.len(), 2);
    }

    /// Two filters of one visual may give one alias to two tables: each names its own table's
    /// column, so the hidden column of the first is seen whatever the second's alias stands for.
    #[test]
    fn an_alias_stands_for_the_table_of_its_own_filter() {
        let filter = |entity: &str, column: &str| {
            json!({"From": [{"Name": "t", "Entity": entity, "Type": 0}],
                   "Where": [{"Condition": {"In": {"Expressions": [{"Column": {
                       "Expression": {"SourceRef": {"Source": "t"}}, "Property": column}}]}}}]})
        };
        let h = Hidden {
            columns: HashSet::from([("sales".to_string(), "email".to_string())]),
            ..Hidden::default()
        };
        assert!(h.mentioned_in(&json!([filter("Sales", "Email"), filter("Mail", "Sent")])));
        assert!(!h.mentioned_in(&json!([filter("Mail", "Email"), filter("Sales", "Region")])));
    }

    /// A calculation group's selection expressions leave with the hidden object they read, or
    /// their format strings alone when those alone read it.
    #[test]
    fn selection_expressions_of_a_group_do_not_name_a_hidden_column() {
        let doc = json!({"name": "M", "compatibilityLevel": 1702, "model": {"tables": [
            {"name": "T", "columns": [{"name": "Code", "dataType": "string", "sourceColumn": "Code"},
                                      {"name": "A", "dataType": "int64", "sourceColumn": "A"}]},
            {"name": "G", "calculationGroup": {"calculationItems": [],
                "noSelectionExpression": {"expression": "SELECTEDMEASURE() + 1",
                    "formatStringDefinition": {"expression": "MAX(T[Code])"}},
                "multipleOrEmptySelectionExpression": {"expression": "COUNTROWS(VALUES(T[Code]))"}}}],
            "roles": [{"name": "R", "modelPermission": "read", "tablePermissions": [{"name": "T",
                "columnPermissions": [{"name": "Code", "metadataPermission": "none"}]}]}]}});
        let m = bicraft_tmsl::read(&doc.to_string()).unwrap_or_default();
        let roles: Vec<&Role> = m.roles.iter().collect();
        let out = visible(&m, &hidden_of(&m, &roles));
        let group = out.table("G").and_then(|t| t.extra.get("calculationGroup"));
        assert_eq!(
            group,
            Some(
                &json!({"calculationItems": [], "noSelectionExpression": {"expression": "SELECTEDMEASURE() + 1"}})
            )
        );
    }

    fn m_table(name: &str, m: &str) -> Table {
        Table {
            name: name.into(),
            partitions: vec![Partition {
                name: name.into(),
                source_type: "m".into(),
                expression: Some(m.into()),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn m_query(name: &str, m: &str) -> NamedExpression {
        NamedExpression {
            name: name.into(),
            kind: "m".into(),
            expression: m.into(),
            ..Default::default()
        }
    }

    /// M text is read through the parser. Dropped: a comment naming a hidden table or column
    /// (anywhere), a hidden table read as a query or named in a text literal, and in the queries
    /// linked to a hidden column's table, that column as a field, a step, a parameter or a literal
    /// word. Kept: a step named like the hidden table, another table's field or step named like
    /// the hidden column, a query reading that table without the column, a comment naming nothing
    /// hidden. Text the parser cannot read keeps the whole-word rule.
    #[test]
    fn m_text_keeps_what_only_shares_a_hidden_name() {
        let mut m = SemanticModel {
            name: "M".into(),
            tables: vec![
                // a step named like the hidden column, in its own table: dropped
                m_table(
                    "Sales",
                    "let Source = Staging, Email = Table.SelectColumns(Source, {\"Region\"}) in Email",
                ),
                // another table's step and field of that name, a comment naming nothing hidden: kept
                m_table(
                    "Mail",
                    "let Email = Table.FromRecords({[Email = \"a\", Sent = 1]}) // sent mail\nin Email",
                ),
            ],
            ..Default::default()
        };
        m.expressions = vec![
            // feeds Sales: its literal is the hidden column's name
            m_query(
                "Staging",
                "#table({\"Region\", \"Email\"}, {{\"West\", \"a@x\"}})",
            ),
            // a step named like the hidden table: kept
            m_query("Note", "let Secret = 1, Label = \"Total\" in Label"),
            // SQL text naming the hidden table
            m_query(
                "SqlText",
                "Sql.Database(\"srv\", \"db\", [Query = \"select Code from dbo.Secret\"])",
            ),
            // reads the hidden table as a query
            m_query("Leak", "Table.RowCount(#\"Secret\")"),
            // reads the hidden column of Sales as a field
            m_query(
                "Reader",
                "Table.AddColumn(Sales, \"Domain\", each Text.AfterDelimiter([Email], \"@\"))",
            ),
            // reads Sales, not the hidden column: kept
            m_query("Reader2", "Table.SelectColumns(Sales, {\"Region\"})"),
            // reads Sales, with a parameter named like the hidden column
            m_query(
                "ParamReader",
                "Table.TransformColumns(Sales, {{\"Region\", (Email) => Text.Upper(Email)}})",
            ),
            // comments naming the hidden column, and the hidden table
            m_query(
                "ColumnNote",
                "// Email is masked for readers\nTable.SelectColumns(Sales, {\"Region\"})",
            ),
            m_query("TableNote", "/* loaded from Secret */ 1"),
            // cannot be read: the whole-word rule
            m_query("Broken", "Table.SelectColumns(Mail, {\"Email\""),
            m_query("Dynamic", "Expression.Evaluate(\"Mail\", #shared)[Email]"),
        ];
        let h = Hidden {
            tables: HashSet::from(["secret".to_string()]),
            columns: HashSet::from([("sales".to_string(), "email".to_string())]),
            ..Hidden::default()
        };
        let out = visible(&m, &Ok(h));
        // what keeps its M text: the shared expressions, then the tables
        let kept: Vec<&str> = out
            .expressions
            .iter()
            .map(|e| e.name.as_str())
            .chain(
                out.tables
                    .iter()
                    .filter(|t| t.partitions.iter().all(|p| p.expression.is_some()))
                    .map(|t| t.name.as_str()),
            )
            .collect();
        assert_eq!(kept, ["Note", "Reader2", "Mail"]);
        // where the name was a reference, a reader never gets it
        for e in &out.expressions {
            assert!(!e.expression.contains("#\"Secret\"") && !e.expression.contains("[Email]"));
        }
    }
}
