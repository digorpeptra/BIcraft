//! `table.set_storage_mode`: a table's storage mode (Import, DirectQuery, Dual), written as the
//! `mode` of each of its partitions (docs/formats/model-objects.md, "Storage mode"). The rules
//! come from Microsoft Learn ("Table storage mode in Power BI semantic models", "Use composite
//! models in Power BI Desktop", "Model relationships in Power BI Desktop"):
//!
//! - a calculated table (and a calculation group or field parameter, which are calculated
//!   tables) is computed from the model and is always Import;
//! - DirectQuery and Dual need a source that can be queried live: a Power Query partition that
//!   reaches a connector (an Enter data or `#table` table has none);
//! - a relationship between an Import table and a DirectQuery table is limited (the two are in
//!   different source groups), and so is one between DirectQuery tables of two sources; a Dual table
//!   belongs to both groups, so it keeps them regular;
//! - Dual is meant for dimension tables, the one side of relationships;
//! - Desktop changes only a DirectQuery table, to Import or Dual, and asks before switching to
//!   Import, offering to set the DirectQuery dimension tables it reaches (one side only) to Dual
//!   (`dual_related`).
//!
//! A DirectQuery table is read from its source live only when the session allows its connector
//! (`view.set_direct_query`, `direct_query.rs`); otherwise it shows "not evaluated: DirectQuery"
//! in visuals (`preview.rs`). A table with an incremental refresh policy keeps its partitions.

use bicraft_model::NameCase;
use std::collections::{BTreeSet, HashSet};

use bicraft_data::m::sources::{Arg, Form, ParamValue, Part, Role, parameter_info, source_calls};
use bicraft_model::{SemanticModel, Table};
use serde_json::{Value, json};

use crate::Session;
use crate::edit::{Edit, apply, dax_column, dax_table, table_index};
use crate::mquery::is_m;
use crate::params::{allow, opt_bool, str_param};

/// The modes `table.set_storage_mode` writes, as TMSL spells them.
pub(crate) const MODES: &[&str] = &["import", "directQuery", "dual"];
/// Most tables the Dual propagation visits.
const MAX_VISITED: usize = 10_000;

/// The model's default partition mode (`defaultMode`; Import when absent).
fn model_default(m: &SemanticModel) -> &str {
    m.extra
        .get("defaultMode")
        .and_then(Value::as_str)
        .filter(|v| !v.eq_ignore_ascii_case("default"))
        .unwrap_or("import")
}

/// The mode of a table queried from its source.
pub(crate) const DIRECT: &str = "directQuery";

/// A partition mode in TMSL's spelling (`None`: one BIcraft does not name).
fn canonical(mode: &str) -> Option<&'static str> {
    ["import", "directQuery", "dual", "directLake", "push", "default"]
        .into_iter()
        .find(|x| x.eq_ignore_ascii_case(mode))
}

/// A partition's storage mode (`default` or none is the model's default).
pub(crate) fn partition_mode(m: &SemanticModel, p: &bicraft_model::Partition) -> &'static str {
    match p.mode.as_deref().and_then(canonical) {
        None | Some("default") => canonical(model_default(m)).unwrap_or("import"),
        Some(x) => x,
    }
}

/// A table's storage mode: its partitions' mode (`default` or none is the model's default),
/// `hybrid` when they differ (an incremental refresh policy with real time), `import` for a
/// table without partitions.
pub(crate) fn table_mode(m: &SemanticModel, t: &Table) -> &'static str {
    let mut seen: Option<&'static str> = None;
    for p in &t.partitions {
        let mode = partition_mode(m, p);
        match seen {
            None => seen = Some(mode),
            Some(x) if x == mode => {}
            Some(_) => return "hybrid",
        }
    }
    seen.unwrap_or("import")
}

/// Whether a table holds no imported rows: every partition is DirectQuery.
pub(crate) fn is_direct_query(m: &SemanticModel, t: &Table) -> bool {
    !t.partitions.is_empty() && table_mode(m, t) == DIRECT
}

/// The reason a visual gives for a DirectQuery table the session cannot query (`why`, from
/// `crate::direct_query::runnable`).
pub(crate) fn direct_query_reason(table: &str, why: &str) -> String {
    format!(
        "not evaluated: DirectQuery (table '{table}' is queried from its source live, which this \
         session does not do: {why})"
    )
}

/// The source groups a mode belongs to: Import, DirectQuery, or both (Dual).
fn groups(mode: &str) -> (bool, bool) {
    match mode {
        "directQuery" => (false, true),
        "dual" | "hybrid" => (true, true),
        _ => (true, false),
    }
}

/// Whether a relationship between tables of these modes is limited (no source group in common).
pub(crate) fn limited(a: &str, b: &str) -> bool {
    let (ai, ad) = groups(a);
    let (bi, bd) = groups(b);
    !((ai && bi) || (ad && bd))
}

/// What a limited relationship changes in the answers (Learn, "Model relationships in Power BI Desktop",
/// *Limited relationships*).
pub(crate) const LIMITED: &str = "a limited relationship (its tables are of two sources, or one is Import and the other \
                                  DirectQuery) gives no blank member: rows without a match are in the totals and under no member, and \
                                  RELATED does not follow it";

/// The property of a relationship of a copy ([`settle`]); no model file holds one of this name.
const SETTLED: &str = "\u{1}limited";

/// Notes on each relationship of `copy`, a copy of a model made to answer a question, whether it is limited: its tables are
/// given other modes and other queries next, which change nothing of it.
pub(crate) fn settle(copy: &mut SemanticModel) {
    let told: Vec<bool> = copy.relationships.iter().map(|r| is_limited(copy, r)).collect();
    for (r, told) in copy.relationships.iter_mut().zip(told) {
        r.extra.insert(SETTLED.into(), serde_json::Value::Bool(told));
    }
}

/// Whether the relationship `r` of `m` is limited though its cardinality has a one side: its tables are of two source
/// groups, one of them imported and the other not ([`limited`]), or both queried live from two sources.
pub(crate) fn is_limited(m: &SemanticModel, r: &bicraft_model::Relationship) -> bool {
    if let Some(told) = r.extra.get(SETTLED).and_then(serde_json::Value::as_bool) {
        return told;
    }
    let table = |name: &str| m.tables.iter().find(|t| t.name.same_name(name));
    let (Some(from), Some(to)) = (table(&r.from_table), table(&r.to_table)) else {
        return false;
    };
    let (a, b) = (table_mode(m, from), table_mode(m, to));
    if limited(a, b) {
        return true;
    }
    // (both of the imported group: regular whatever their sources)
    if groups(a).0 && groups(b).0 {
        return false;
    }
    matches!((sources_of(m, from), sources_of(m, to)), (Some(x), Some(y)) if x != y)
}

/// The sources the queries of `t` read, each by its function and the arguments that name it: a server whatever its case,
/// a database. `None`: one that the text does not tell, or no source.
fn sources_of(m: &SemanticModel, t: &Table) -> Option<BTreeSet<(String, Vec<String>)>> {
    let mut out = BTreeSet::new();
    for p in &t.partitions {
        if !is_m(&p.source_type) {
            return None;
        }
        for text in crate::partition::texts_reached(m, p.expression.as_deref()?) {
            for call in source_calls(&text).ok()? {
                let args = call
                    .args
                    .iter()
                    .map(|a| named(m, a))
                    .collect::<Option<Vec<_>>>()?;
                out.insert((call.function, args));
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Whether the queries of `t` read nothing outside of their text, as the rows typed in BIcraft; `false` where the text does
/// not tell.
pub(crate) fn reads_no_source(m: &SemanticModel, t: &Table) -> bool {
    t.partitions.iter().all(|p| {
        let texts = (p.expression.as_deref()).map(|e| crate::partition::texts_reached(m, e));
        is_m(&p.source_type)
            && texts.is_some_and(|all| {
                all.iter()
                    .all(|text| source_calls(text).is_ok_and(|c| c.is_empty()))
            })
    })
}

/// What the argument `a` of a source is, a parameter of `m` read as its value.
fn named(m: &SemanticModel, a: &Arg) -> Option<String> {
    let parameter = |name: &str| {
        let of = m.expressions.iter().find(|e| e.name == name)?;
        match parameter_info(&of.expression)?.value {
            ParamValue::Text(t) => Some(t),
            _ => None,
        }
    };
    let text = match &a.form {
        Form::Text(t) | Form::StepText(_, t) => t.value.clone(),
        Form::Name { name, step: false } => parameter(name)?,
        Form::Concat(parts) => {
            let part = |p: &Part| match p {
                Part::Text(t) => Some(t.value.clone()),
                Part::Name(n, ..) => parameter(n),
            };
            parts.iter().map(part).collect::<Option<String>>()?
        }
        _ => return None,
    };
    Some(match a.role {
        Role::Server | Role::Host => text.to_lowercase(),
        _ => text,
    })
}

/// Whether the relationship has `table` on its one side (`toCardinality` defaults to one).
fn one_side_is(r: &bicraft_model::Relationship, table: &str) -> Option<String> {
    let many_to_one = r
        .from_cardinality
        .as_deref()
        .is_none_or(|c| c.eq_ignore_ascii_case("many"))
        && r.to_cardinality
            .as_deref()
            .is_none_or(|c| c.eq_ignore_ascii_case("one"));
    if !many_to_one {
        return None;
    }
    r.from_table
        .eq_ignore_ascii_case(table)
        .then(|| r.to_table.clone())
}

/// The DirectQuery tables Desktop sets to Dual when `table` turns to Import: the tables reached
/// from it through the one side of one-to-many relationships, in visiting order.
pub(crate) fn dual_candidates(m: &SemanticModel, table: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(table.to_lowercase());
    let mut todo = vec![table.to_string()];
    while let Some(cur) = todo.pop() {
        if seen.len() > MAX_VISITED {
            break;
        }
        for r in &m.relationships {
            let Some(one) = one_side_is(r, &cur) else {
                continue;
            };
            if !seen.insert(one.to_lowercase()) {
                continue;
            }
            if let Some(t) = m.tables.iter().find(|t| t.name.same_name(&one))
                && table_mode(m, t) == DIRECT
            {
                out.push(t.name.clone());
            }
            todo.push(one);
        }
    }
    out
}

fn parse_mode(p: &Value) -> Result<&'static str, String> {
    let m = str_param(p, "mode")?;
    MODES
        .iter()
        .copied()
        .find(|x| x.eq_ignore_ascii_case(m))
        .ok_or_else(|| format!("unknown mode `{m}` (expected import, directQuery or dual)"))
}

/// Why `t` cannot take `mode` (`None`: it can).
fn refusal(m: &SemanticModel, t: &Table, mode: &str, pbix: bool) -> Option<String> {
    let name = dax_table(&t.name);
    let calculated = bicraft_dax::deps::calculated_table_expression(t).is_some()
        || t.extra.contains_key("calculationGroup")
        || t.partitions
            .iter()
            .any(|p| p.source_type.eq_ignore_ascii_case("calculationGroup"));
    if calculated && mode != "import" {
        return Some(format!(
            "{name} is a calculated table: it is computed from the model's data, so it is always \
             Import"
        ));
    }
    if t.partitions.is_empty() {
        return Some(format!("{name} has no partition to set a storage mode on"));
    }
    if t.extra.contains_key("refreshPolicy") {
        return Some(format!(
            "{name} has an incremental refresh policy, which manages its partitions (an Import \
             table, with a DirectQuery partition for real time): remove the policy first \
             (table.remove_refresh_policy)"
        ));
    }
    if mode == "import" {
        return None;
    }
    if let Some(p) = t
        .partitions
        .iter()
        .find(|p| !is_m(&p.source_type) && !p.source_type.eq_ignore_ascii_case("query"))
    {
        return Some(format!(
            "{name} has a `{}` partition: only Power Query (M) and query partitions can be \
             DirectQuery or Dual",
            p.source_type
        ));
    }
    let live = t.partitions.iter().any(|p| {
        !is_m(&p.source_type)
            || p.expression
                .as_deref()
                .is_some_and(|e| !crate::partition::connectors(m, e).is_empty())
    });
    if !live {
        return Some(format!(
            "{name} has no data source to query live: its rows are entered or computed in Power \
             Query (Enter data, #table), which only Import supports"
        ));
    }
    if pbix && table_mode(m, t) == "import" {
        return Some(format!(
            "{name} is an Import table whose rows this PBIX stores; Power BI Desktop changes only \
             a DirectQuery table's mode: save it as a PBIP project (file.save_as {{path: \
             \"out/Name.pbip\"}}) and change the mode there"
        ));
    }
    None
}

/// `table.set_storage_mode`.
pub(crate) fn table_set_storage_mode(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["table", "mode", "dual_related"])?;
    let table = str_param(p, "table")?;
    let mode = parse_mode(p)?;
    let dual_related = opt_bool(p, "dual_related")?.unwrap_or(false);
    // (a table added since the last save has no rows there)
    let added = crate::history::saved_model(s)
        .is_some_and(|saved| !saved.get().tables.iter().any(|t| t.name.same_name(table)));
    let pbix = crate::partition::pbix_with_data(s) && !added;
    apply(s, p, |m| {
        let ti = table_index(m, table)?;
        let t = m.tables.get(ti).ok_or("internal: table index out of range")?;
        let name = t.name.clone();
        let before = table_mode(m, t);
        if let Some(why) = refusal(m, t, mode, pbix) {
            return Err(why);
        }
        let mut notes = Vec::new();
        let duals = if mode == "import" && dual_related {
            dual_candidates(m, &name)
        } else {
            Vec::new()
        };
        if before == "import" && mode != "import" {
            notes.push(format!(
                "Power BI Desktop changes only a DirectQuery table's mode: it cannot turn the Import \
                 table {} into {mode} itself; BIcraft writes the mode, and Desktop queries the \
                 source when it opens the model",
                dax_table(&name)
            ));
        }
        if before == "directQuery" && mode != "directQuery" {
            notes.push(format!(
                "{} now keeps a copy of its rows: refresh it to load them (Power BI Desktop does not \
                 switch it back to DirectQuery)",
                dax_table(&name)
            ));
        }
        for d in std::iter::once(&name).chain(duals.iter()) {
            let i = table_index(m, d)?;
            let to = if *d == name { mode } else { "dual" };
            if let Some(t) = m.tables.get_mut(i) {
                for part in &mut t.partitions {
                    part.mode = Some(to.to_string());
                }
            }
        }
        // what the change means for relationships and for Dual
        let mode_of = |n: &str| {
            m.tables
                .iter()
                .find(|t| t.name.same_name(n))
                .map_or("import", |t| table_mode(m, t))
        };
        let mut limited_rels = Vec::new();
        let mut many_side = 0usize;
        for r in &m.relationships {
            let touches = r.from_table.eq_ignore_ascii_case(&name) || r.to_table.eq_ignore_ascii_case(&name);
            if !touches {
                continue;
            }
            if r.from_table.eq_ignore_ascii_case(&name) {
                many_side = many_side.saturating_add(1);
            }
            if is_limited(m, r) {
                let text = format!(
                    "{} → {}",
                    dax_column(&r.from_table, &r.from_column),
                    dax_column(&r.to_table, &r.to_column)
                );
                notes.push(format!(
                    "the relationship {text} is limited: {}",
                    if limited(mode_of(&r.from_table), mode_of(&r.to_table)) {
                        "Import and DirectQuery tables are in different source groups (set the one \
                         side to Dual to keep it regular)"
                    } else {
                        "its two DirectQuery tables are queried from different sources"
                    }
                ));
                limited_rels.push(json!(text));
            }
        }
        if !limited_rels.is_empty() {
            notes.push(LIMITED.to_string());
        }
        if mode == "dual" && many_side > 0 {
            notes.push(format!(
                "Dual is meant for dimension tables (the one side of relationships): {} is on the \
                 many side of {many_side} relationship{}",
                dax_table(&name),
                if many_side == 1 { "" } else { "s" }
            ));
        }
        let suggested: Vec<String> = if mode == "import" && !dual_related {
            dual_candidates(m, &name)
        } else {
            Vec::new()
        };
        if !suggested.is_empty() {
            notes.push(format!(
                "these DirectQuery dimension tables could be Dual to keep their relationships \
                 regular: {} (pass dual_related: true)",
                suggested.join(", ")
            ));
        }
        let mut edit = Edit::new(json!({
            "table": name,
            "mode": mode,
            "previous_mode": before,
            "set_to_dual": duals,
            "dual_candidates": suggested,
            "limited_relationships": limited_rels,
        }));
        edit.notes = notes;
        Ok(edit)
    })
}
