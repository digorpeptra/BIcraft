//! `relationship.autodetect`: Manage relationships › Autodetect (docs/formats/model-objects.md,
//! "Autodetect relationships"). Microsoft Learn ("Create and manage relationships in Power BI Desktop",
//! Autodetect) describes the rules: Desktop looks at the column names of the tables, sets
//! cardinality, cross filter direction and activity from the data, and creates nothing it cannot
//! match with confidence. BIcraft's candidates, in model order:
//!
//! - two columns of two different tables with the same name (ignoring case and the digits that
//!   end it; not two texts named `Column1` by default) and the same data type, not a date/time, the tables not related yet (one candidate
//!   per pair of tables: the first match);
//! - the session holds both columns' data, they share at least one value, and at least one side
//!   holds unique, non-blank values: that side is the "one" side (many-to-one, single direction);
//!   both unique gives one-to-one, which cross filters in both directions; neither, no candidate
//!   (no many-to-many);
//! - the relationship, added active to the model with the candidates before it, makes no filter
//!   path ambiguous; one-to-one candidates are added before many-to-one ones, as Power BI
//!   Desktop 2.160.1233.0 kept a new table's one-to-one relationships over a many-to-one one that
//!   would have made a path ambiguous with them (docs/formats/pbip.md, "When Desktop autodetects
//!   relationships").
//!
//! The name, type and shared-value rules are those Power BI Desktop 2.160.1233.0 followed when it
//! autodetected the relationships of tables loaded by Get data and Close & Apply.
//!
//! Without `apply` the command only answers the candidates and the pairs it passed over (with
//! why); `apply: true` adds them (or those `only` names) in one undo step.

use std::collections::{HashMap, HashSet};

use bicraft_model::{DataType, Relationship, SemanticModel};
use serde_json::{Value, json};

use crate::Session;
use crate::commands::model;
use crate::edit::{Edit, apply, dax_column, new_guid};
use crate::params::{allow, opt_bool};
use crate::preview::Key;
use crate::relationship_set::ambiguous_pairs;

/// Rows read per column for the uniqueness test.
const MAX_ROWS: usize = 5_000_000;
/// Most column pairs looked at (a model of many wide tables).
const MAX_PAIRS: usize = 200_000;
/// Most candidates and skipped pairs answered.
const MAX_LISTED: usize = 500;

/// One proposed relationship.
#[derive(Debug, Clone)]
struct Candidate {
    from_table: String,
    from_column: String,
    to_table: String,
    to_column: String,
    one_to_one: bool,
}

impl Candidate {
    fn from(&self) -> String {
        dax_column(&self.from_table, &self.from_column)
    }
    fn to(&self) -> String {
        dax_column(&self.to_table, &self.to_column)
    }
    fn json(&self) -> Value {
        json!({
            "from": self.from(),
            "to": self.to(),
            "from_cardinality": if self.one_to_one { "one" } else { "many" },
            "to_cardinality": "one",
            "cross_filter": if self.one_to_one { "both" } else { "single" },
            "active": true,
        })
    }
    fn relationship(&self, name: String) -> Relationship {
        Relationship {
            name,
            from_table: self.from_table.clone(),
            from_column: self.from_column.clone(),
            to_table: self.to_table.clone(),
            to_column: self.to_column.clone(),
            is_active: true,
            cross_filtering_behavior: self.one_to_one.then(|| "bothDirections".to_string()),
            from_cardinality: self.one_to_one.then(|| "one".to_string()),
            to_cardinality: None,
            ..Default::default()
        }
    }
}

/// A column's values: whether they are unique and non-blank, and their distinct keys
/// ([`Key::related`]); `None` when the session has no data for it or it has no rows
/// (nothing to infer from).
type Values = Result<Option<std::rc::Rc<(bool, HashSet<Key>)>>, String>;

/// Whether two column names match: the same ignoring case and any digits that end them (`Pos2`
/// and `Pos`, `Omega7` and `Omega`, `Sx3` and `Sx2`), as Power BI Desktop 2.160.1233.0 matched
/// them (docs/formats/pbip.md, "When Desktop autodetects relationships"); a name of digits only
/// matches only itself.
fn names_match(a: &str, b: &str) -> bool {
    let stem = |n: &str| n.trim_end_matches(|c: char| c.is_ascii_digit()).to_lowercase();
    let (sa, sb) = (stem(a), stem(b));
    if sa.is_empty() || sb.is_empty() {
        return a.eq_ignore_ascii_case(b);
    }
    sa == sb
}

/// Whether `n` is a name Power Query gives the columns of a file without headers (`Column1`). Desktop left two
/// text columns so named, of the same unique values, unrelated, and related two of whole numbers.
fn default_name(n: &str) -> bool {
    let number = n
        .get(..6)
        .filter(|p| p.eq_ignore_ascii_case("column"))
        .and(n.get(6..));
    number.is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

fn related(m: &SemanticModel, a: &str, b: &str) -> bool {
    m.relationships.iter().any(|r| {
        (r.from_table.eq_ignore_ascii_case(a) && r.to_table.eq_ignore_ascii_case(b))
            || (r.from_table.eq_ignore_ascii_case(b) && r.to_table.eq_ignore_ascii_case(a))
    })
}

/// The candidates and the skipped pairs (`{from, to, reason}`), for the model as it is now: the
/// column matches of each pair of tables not related yet (with one of `tables_of` at one end, when
/// given), in model order, then added one-to-one first, then many-to-one, each kept when it makes
/// no filter path ambiguous (one per pair of tables: its first match that is kept).
fn detect(s: &Session, tables_of: Option<&[String]>) -> Result<(Vec<Candidate>, Vec<Value>), String> {
    let m = model(s)?;
    let text = crate::datasrc::relationship_keys(m);
    let mut cache: HashMap<(String, String), Values> = HashMap::new();
    let mut values = |table: &str, column: &str| -> Values {
        let key = (table.to_lowercase(), column.to_lowercase());
        if let Some(u) = cache.get(&key) {
            return u.clone();
        }
        let u = match crate::preview::column_values(s, table, column, MAX_ROWS) {
            Ok(Some(v)) if v.is_empty() => Ok(None),
            Ok(Some(v)) => {
                let keys: HashSet<Key> = v.iter().filter_map(|x| Key::related(x, &text)).collect();
                Ok(Some(std::rc::Rc::new((keys.len() == v.len(), keys))))
            }
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        };
        cache.insert(key, u.clone());
        u
    };
    let mut skipped = Vec::new();
    let mut skip = |left: &str, right: &str, code: &str, reason: String| {
        if skipped.len() < MAX_LISTED {
            skipped.push(json!({"from": left, "to": right, "code": code, "reason": reason}));
        }
    };
    let mut pairs = 0usize;
    let tables: Vec<_> = m
        .tables
        .iter()
        .filter(|t| !t.extra.contains_key("calculationGroup"))
        .collect();
    let new = |t: &str| tables_of.is_none_or(|l| l.iter().any(|n| n.eq_ignore_ascii_case(t)));
    // the column matches of each pair of tables, in model order
    let mut groups: Vec<Vec<Candidate>> = Vec::new();
    for (i, a) in tables.iter().enumerate() {
        for b in tables.iter().skip(i.saturating_add(1)) {
            if related(m, &a.name, &b.name) || !(new(&a.name) || new(&b.name)) {
                continue;
            }
            let mut group = Vec::new();
            for ca in a.columns.iter().filter(|c| !c.is_row_number()) {
                for cb in b.columns.iter().filter(|c| !c.is_row_number()) {
                    pairs = pairs.saturating_add(1);
                    if pairs > MAX_PAIRS {
                        return Err(format!(
                            "the model has more than {MAX_PAIRS} column pairs to compare; autodetect stopped"
                        ));
                    }
                    // Desktop 2.160.1233.0 related no date/time keys, with or without auto date/time
                    if !names_match(&ca.name, &cb.name)
                        || ca.data_type != cb.data_type
                        || matches!(ca.data_type, DataType::Unknown | DataType::DateTime)
                        || (ca.data_type == DataType::String
                            && default_name(&ca.name)
                            && default_name(&cb.name))
                    {
                        continue;
                    }
                    let left = dax_column(&a.name, &ca.name);
                    let right = dax_column(&b.name, &cb.name);
                    let (va, vb) = match (values(&a.name, &ca.name), values(&b.name, &cb.name)) {
                        (Ok(Some(x)), Ok(Some(y))) => (x, y),
                        (Err(e), _) | (_, Err(e)) => {
                            skip(
                                &left,
                                &right,
                                "unreadable",
                                format!("the values could not be read: {e}"),
                            );
                            continue;
                        }
                        _ => {
                            skip(
                                &left,
                                &right,
                                "no_data",
                                "no data in the session to infer the cardinality from".into(),
                            );
                            continue;
                        }
                    };
                    if va.1.is_disjoint(&vb.1) {
                        skip(
                            &left,
                            &right,
                            "no_shared_value",
                            "the columns share no value".into(),
                        );
                        continue;
                    }
                    group.push(match (va.0, vb.0) {
                        (false, false) => {
                            skip(
                                &left,
                                &right,
                                "no_unique_side",
                                "neither column has unique values".into(),
                            );
                            continue;
                        }
                        // b is the one side, a's values repeat
                        (false, true) => Candidate {
                            from_table: a.name.clone(),
                            from_column: ca.name.clone(),
                            to_table: b.name.clone(),
                            to_column: cb.name.clone(),
                            one_to_one: false,
                        },
                        // a is the one side; both unique, the later table is the "from" end, as
                        // Desktop 2.160.1233.0 made the table it loaded the "from" end
                        (true, _) => Candidate {
                            from_table: b.name.clone(),
                            from_column: cb.name.clone(),
                            to_table: a.name.clone(),
                            to_column: ca.name.clone(),
                            one_to_one: vb.0,
                        },
                    });
                }
            }
            if !group.is_empty() {
                groups.push(group);
            }
        }
    }
    // one-to-one candidates first: Power BI Desktop 2.160.1233.0 kept a new table's one-to-one
    // relationships over a many-to-one one that would have made a path ambiguous with them
    // (docs/formats/pbip.md, "When Desktop autodetects relationships")
    let mut scratch = m.clone();
    let mut out = Vec::new();
    for one_to_one in [true, false] {
        for group in &groups {
            for c in group.iter().filter(|c| c.one_to_one == one_to_one) {
                if related(&scratch, &c.from_table, &c.to_table) {
                    break;
                }
                let before = ambiguous_pairs(&scratch);
                scratch.relationships.push(c.relationship(String::new()));
                match (before, ambiguous_pairs(&scratch)) {
                    (Some(old), Some(new)) if new.iter().all(|p| old.contains(p)) => {
                        if out.len() < MAX_LISTED {
                            out.push(c.clone());
                        }
                        break;
                    }
                    (Some(_), Some(_)) => {
                        scratch.relationships.pop();
                        skip(
                            &c.from(),
                            &c.to(),
                            "ambiguous",
                            "it would make filter paths ambiguous".into(),
                        );
                    }
                    _ => {
                        scratch.relationships.pop();
                        skip(
                            &c.from(),
                            &c.to(),
                            "too_many_paths",
                            "the model has too many relationship paths to check it".into(),
                        );
                    }
                }
            }
        }
    }
    Ok((out, skipped))
}

/// The `{from, to}` pairs of `only` (lower-cased), or `None` for every candidate.
fn only(p: &Value) -> Result<Option<Vec<(String, String)>>, String> {
    let Some(v) = p.get("only") else { return Ok(None) };
    if v.is_null() {
        return Ok(None);
    }
    let list = v
        .as_array()
        .ok_or("parameter `only` must be a list of {from, to}")?;
    let mut out = Vec::with_capacity(list.len().min(MAX_LISTED));
    for e in list.iter().take(MAX_LISTED.saturating_add(1)) {
        let text = |k: &str| {
            e.get(k)
                .and_then(Value::as_str)
                .map(|x| x.trim().to_lowercase())
                .ok_or_else(|| format!("each `only` entry needs a string `{k}` (\"Table[Column]\")"))
        };
        out.push((text("from")?, text("to")?));
    }
    if out.len() > MAX_LISTED {
        return Err(format!("`only` lists more than {MAX_LISTED} relationships"));
    }
    Ok(Some(out))
}

/// `relationship.autodetect`.
pub(crate) fn relationship_autodetect(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["apply", "only"])?;
    let go = opt_bool(p, "apply")?.unwrap_or(false);
    let only = only(p)?;
    let (found, skipped) = detect(s, None)?;
    let chosen: Vec<Candidate> = match &only {
        None => found.clone(),
        Some(list) => {
            let mut v = Vec::new();
            for (f, t) in list {
                let c = found
                    .iter()
                    .find(|c| c.from().to_lowercase() == *f && c.to().to_lowercase() == *t)
                    .ok_or_else(|| format!("`{f}` → `{t}` is not an autodetected relationship now"))?;
                v.push(c.clone());
            }
            v
        }
    };
    let candidates: Vec<Value> = found.iter().map(Candidate::json).collect();
    if !go {
        return Ok(json!({
            "candidates": candidates,
            "skipped": skipped,
            "applied": false,
        }));
    }
    if chosen.is_empty() {
        return Err("autodetect found no relationship to add".into());
    }
    add(s, p, chosen, skipped)
}

/// Adds `chosen` to the model in one edit; the result lists them with their names.
fn add(s: &mut Session, p: &Value, chosen: Vec<Candidate>, skipped: Vec<Value>) -> Result<Value, String> {
    apply(s, p, move |m| {
        let mut added = Vec::with_capacity(chosen.len());
        for c in &chosen {
            let mut name = new_guid();
            while m.relationships.iter().any(|r| r.name.eq_ignore_ascii_case(&name)) {
                name = new_guid();
            }
            let mut v = c.json();
            if let Value::Object(o) = &mut v {
                o.insert("name".into(), json!(name));
            }
            m.relationships.push(c.relationship(name));
            added.push(v);
        }
        Ok(Edit::new(json!({
            "added": added,
            "skipped": skipped,
            "applied": true,
        })))
    })
}

/// Autodetect after data is loaded (File › Options › Data load, `editor_settings.rs`): the
/// candidates with a table of `tables` at one end, added. `{added: []}` when there is none.
pub(crate) fn apply_for_tables(s: &mut Session, tables: &[String]) -> Result<Value, String> {
    let (chosen, _) = detect(s, Some(tables))?;
    if chosen.is_empty() {
        return Ok(json!({"added": []}));
    }
    let v = add(s, &json!({}), chosen, Vec::new())?;
    Ok(json!({"added": v.get("added").cloned().unwrap_or_else(|| json!([]))}))
}
