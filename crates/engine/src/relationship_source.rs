//! Relationships from the data sources on load (File › Options › Data load, G106): the foreign
//! keys a source's catalog holds among the model's tables, as `Tables.GetRelationships` reads them
//! (SQL Server, PostgreSQL, MySQL), become relationships when the tables load for the first time,
//! and a refresh updates or deletes the ones imported so (docs/formats/pbip.md, "Relationships
//! from the data sources").
//!
//! Role: import relationship connector
//!
//! A key becomes a many-to-one, single-direction relationship from the table that holds it to the
//! table it references, active unless that makes a filter path ambiguous. A key of several columns,
//! a key whose columns the model does not load, and a key between two tables already related are
//! passed over with why. The relationships imported so are recorded in the project's data snapshot
//! (BIcraft's own notes, [`NOTE`]), or for a PBIX, which has none, in a model annotation
//! ([`ANNOTATION`], saved with the model), so a later refresh touches only them: a key that no longer
//! starts at a recorded relationship's column deletes it, a key that now references another column
//! moves its one side there. Relationships the user made are never changed.

use bicraft_data::Limits;
use bicraft_data::connect::Connectors;
use bicraft_model::{Relationship, SemanticModel, Table};
use serde_json::{Value, json};

use crate::edit::{dax_column, new_guid};

/// The snapshot note of a relationship imported from a source.
pub(crate) const NOTE: &str = "source-relationship";
/// Separates the four names of a note.
const SEP: char = '\u{1f}';
/// The connector functions whose sources' catalogs BIcraft reads keys from.
const KEY_CONNECTORS: [&str; 3] = ["Sql.Database", "PostgreSQL.Database", "MySQL.Database"];
/// Most notes kept.
const MAX_RECORDED: usize = 10_000;

/// A key as a relationship of the model: the table holding the key (the many side) and its
/// column, the referenced table (the one side) and its column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Link {
    pub(crate) from_table: String,
    pub(crate) from_column: String,
    pub(crate) to_table: String,
    pub(crate) to_column: String,
}

impl Link {
    /// Its snapshot note.
    pub(crate) fn note(&self) -> (String, String) {
        let v = [
            &self.from_table,
            &self.from_column,
            &self.to_table,
            &self.to_column,
        ]
        .map(String::as_str)
        .join(&SEP.to_string());
        (NOTE.to_string(), v)
    }

    fn from_note(v: &str) -> Option<Link> {
        let mut parts = v.split(SEP);
        let link = Link {
            from_table: parts.next()?.to_string(),
            from_column: parts.next()?.to_string(),
            to_table: parts.next()?.to_string(),
            to_column: parts.next()?.to_string(),
        };
        parts.next().is_none().then_some(link)
    }

    pub(crate) fn json(&self) -> Value {
        json!({
            "from": dax_column(&self.from_table, &self.from_column),
            "to": dax_column(&self.to_table, &self.to_column),
        })
    }

    /// Whether `r` joins the same two columns, the same way.
    fn is(&self, r: &Relationship) -> bool {
        r.from_table.eq_ignore_ascii_case(&self.from_table)
            && r.from_column.eq_ignore_ascii_case(&self.from_column)
            && r.to_table.eq_ignore_ascii_case(&self.to_table)
            && r.to_column.eq_ignore_ascii_case(&self.to_column)
    }

    /// Whether `other` starts at the same column.
    fn same_from(&self, other: &Link) -> bool {
        self.from_table.eq_ignore_ascii_case(&other.from_table)
            && self.from_column.eq_ignore_ascii_case(&other.from_column)
    }
}

/// The relationships a snapshot's notes record as imported.
pub(crate) fn recorded(notes: &[(String, String)]) -> Vec<Link> {
    notes
        .iter()
        .filter(|(k, _)| k == NOTE)
        .filter_map(|(_, v)| Link::from_note(v))
        .collect()
}

/// The model annotation recording the relationships imported from the sources where there is no
/// data snapshot (a PBIX): a JSON list of `[from table, from column, to table, to column]`.
pub(crate) const ANNOTATION: &str = "BIcraft_SourceRelationships";

/// The relationships `m`'s [`ANNOTATION`] records as imported (none when it does not read).
pub(crate) fn annotated(m: &SemanticModel) -> Vec<Link> {
    m.annotations
        .iter()
        .find(|a| a.name == ANNOTATION)
        .and_then(|a| serde_json::from_str::<Vec<[String; 4]>>(&a.value).ok())
        .unwrap_or_default()
        .into_iter()
        .take(MAX_RECORDED)
        .map(|[from_table, from_column, to_table, to_column]| Link {
            from_table,
            from_column,
            to_table,
            to_column,
        })
        .collect()
}

/// Records `links` in `m`'s [`ANNOTATION`] (removed when there are none).
pub(crate) fn annotate(m: &mut SemanticModel, links: &[Link]) {
    m.annotations.retain(|a| a.name != ANNOTATION);
    if links.is_empty() {
        return;
    }
    let list: Vec<[&str; 4]> = links
        .iter()
        .map(|l| [&l.from_table, &l.from_column, &l.to_table, &l.to_column].map(String::as_str))
        .collect();
    if let Ok(value) = serde_json::to_string(&list) {
        m.annotations.push(bicraft_model::Annotation {
            name: ANNOTATION.into(),
            value,
        });
    }
}

/// The query of a table whose source may hold its keys: an import table of one M partition.
fn query(t: &Table) -> Option<&str> {
    match t.partitions.as_slice() {
        [p] if p.source_type.eq_ignore_ascii_case("m")
            && !p
                .mode
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case("directQuery")) =>
        {
            p.expression.as_deref()
        }
        _ => None,
    }
}

/// The model column a source column loads into.
fn model_column(t: &Table, source: &str) -> Option<String> {
    let loads = |c: &&bicraft_model::Column| {
        c.expression.is_none() && c.source_column.as_deref().unwrap_or(&c.name) == source
    };
    t.columns
        .iter()
        .find(loads)
        .or_else(|| {
            t.columns.iter().find(|c| {
                c.expression.is_none()
                    && c.source_column
                        .as_deref()
                        .unwrap_or(&c.name)
                        .eq_ignore_ascii_case(source)
            })
        })
        .map(|c| c.name.clone())
}

/// Where and how a load reads the keys: its connectors, privacy levels, data root and clock.
pub(crate) struct Reader<'a> {
    pub(crate) connectors: &'a Connectors,
    pub(crate) privacy: &'a crate::source_settings::UserPrivacy,
    pub(crate) root: Option<&'a std::path::Path>,
    pub(crate) clock: i64,
    pub(crate) offset_minutes: i32,
}

/// The keys among the model's tables whose query can hold them; each key a [`Link`], or passed
/// over with why. Reading the keys never fails the load: an error is passed over too.
pub(crate) fn read(model: &SemanticModel, r: &Reader<'_>) -> (Vec<Link>, Vec<Value>) {
    // only the queries that reach a connector reading keys are evaluated (a file's query would
    // read its file again for nothing)
    let reaches = |t: &Table, q: &str| {
        let named = |text: &str| KEY_CONNECTORS.iter().any(|f| text.contains(f));
        named(q)
            || crate::datasrc::shared_for(model, &t.name, q)
                .iter()
                .any(|(_, e)| named(e))
    };
    let tables: Vec<(&Table, &str)> = model
        .tables
        .iter()
        .filter_map(|t| query(t).map(|q| (t, q)))
        .filter(|(t, q)| reaches(t, q))
        .collect();
    let mut passed = Vec::new();
    let Some((first, _)) = tables.first() else {
        return (Vec::new(), passed);
    };
    let exprs: Vec<String> = tables.iter().map(|(_, q)| (*q).to_string()).collect();
    let mut opts = crate::datasrc::source_options(
        Some(model),
        r.privacy,
        &first.name,
        &exprs.join("\n"),
        r.root,
        Limits::default(),
    );
    opts.connectors = r.connectors.clone();
    opts.clock_utc_ms = Some(r.clock);
    opts.clock_local_offset_minutes = Some(r.offset_minutes);
    let (keys, skipped) = match bicraft_data::m::source_keys(&exprs, &opts) {
        Ok(r) => r,
        Err(e) => {
            passed.push(json!({"reason": format!("the sources' keys could not be read: {e}")}));
            return (Vec::new(), passed);
        }
    };
    let name = |i: usize| tables.get(i).map(|(t, _)| *t);
    for (i, why) in skipped {
        if let Some(t) = name(i) {
            passed.push(json!({"table": t.name, "reason": why}));
        }
    }
    let mut out: Vec<Link> = Vec::new();
    for k in keys {
        let (Some(from), Some(to)) = (name(k.from), name(k.to)) else {
            continue;
        };
        let (Some(fc), Some(tc), [_]) = (
            k.columns.first().and_then(|c| model_column(from, c)),
            k.to_columns.first().and_then(|c| model_column(to, c)),
            k.columns.as_slice(),
        ) else {
            passed.push(json!({
                "table": from.name,
                "to_table": to.name,
                "reason": if k.columns.len() > 1 {
                    format!("a key of {} columns (a relationship joins one column)", k.columns.len())
                } else {
                    "the model does not load the key's columns".to_string()
                },
            }));
            continue;
        };
        let link = Link {
            from_table: from.name.clone(),
            from_column: fc,
            to_table: to.name.clone(),
            to_column: tc,
        };
        if from.name.eq_ignore_ascii_case(&to.name) {
            passed.push(json!({"table": from.name, "reason": "a key of a table to itself"}));
        } else if !out.contains(&link) {
            out.push(link);
        }
    }
    (out, passed)
}

/// What a load changes in the model's relationships.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub(crate) add: Vec<Link>,
    pub(crate) remove: Vec<Link>,
    /// A recorded relationship and where its one side moves.
    pub(crate) update: Vec<(Link, Link)>,
    pub(crate) passed: Vec<Value>,
}

impl Plan {
    pub(crate) fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty() && self.update.is_empty()
    }

    /// The links recorded after it: those of `before` the model still has, changed by the plan.
    pub(crate) fn recorded_after(&self, before: &[Link], model: &SemanticModel) -> Vec<Link> {
        let mut out: Vec<Link> = before
            .iter()
            .filter(|l| model.relationships.iter().any(|r| l.is(r)))
            .filter(|l| !self.remove.contains(l))
            .map(|l| match self.update.iter().find(|(old, _)| old == l) {
                Some((_, new)) => new.clone(),
                None => l.clone(),
            })
            .collect();
        out.extend(self.add.iter().cloned());
        out.truncate(MAX_RECORDED);
        out
    }

    /// Keeps the relationships added or moved whose two tables are among `tables`; the others are
    /// passed over with why (a PBIX refresh stores a relationship's ends only in the tables it
    /// writes again). Deletions are kept.
    pub(crate) fn keep_between(&mut self, tables: &[String]) {
        let within = |l: &Link| {
            let has = |t: &str| tables.iter().any(|n| n.eq_ignore_ascii_case(t));
            has(&l.from_table) && has(&l.to_table)
        };
        let reason = "one of its tables is not refreshed, so its columns cannot be stored for it";
        let mut passed = Vec::new();
        self.add.retain(|l| {
            let keep = within(l);
            if !keep {
                passed.push(json!({"table": l.from_table, "to_table": l.to_table, "reason": reason}));
            }
            keep
        });
        self.update.retain(|(_, new)| {
            let keep = within(new);
            if !keep {
                passed.push(json!({"table": new.from_table, "to_table": new.to_table, "reason": reason}));
            }
            keep
        });
        self.passed.extend(passed);
    }

    /// The result's `source_relationships`.
    pub(crate) fn json(&self) -> Value {
        json!({
            "added": self.add.iter().map(Link::json).collect::<Vec<_>>(),
            "removed": self.remove.iter().map(Link::json).collect::<Vec<_>>(),
            "updated": self.update.iter().map(|(old, new)| json!({"before": old.json(), "after": new.json()})).collect::<Vec<_>>(),
            "passed": self.passed,
        })
    }
}

/// The plan of a load: with `import`, the keys with a table of `new_tables` at one end become
/// relationships, unless their two tables are related already; with `refresh`, each `recorded`
/// relationship the model still has follows its key, deleted when no key starts at its column.
pub(crate) fn plan(
    model: &SemanticModel,
    keys: Vec<Link>,
    passed: Vec<Value>,
    import: bool,
    refresh: bool,
    new_tables: &[String],
    recorded: &[Link],
) -> Plan {
    let mut p = Plan {
        passed,
        ..Plan::default()
    };
    if refresh {
        for l in recorded {
            if !model.relationships.iter().any(|r| l.is(r)) {
                continue;
            }
            match keys.iter().find(|k| k.same_from(l)) {
                None => p.remove.push(l.clone()),
                Some(k) if k == l => {}
                Some(k) => p.update.push((l.clone(), k.clone())),
            }
        }
    }
    if import {
        let new = |t: &str| new_tables.iter().any(|n| n.eq_ignore_ascii_case(t));
        let related = |a: &str, b: &str| {
            let pair = |x: &str, y: &str| x.eq_ignore_ascii_case(a) && y.eq_ignore_ascii_case(b);
            model
                .relationships
                .iter()
                .any(|r| pair(&r.from_table, &r.to_table) || pair(&r.to_table, &r.from_table))
        };
        for k in keys {
            if !(new(&k.from_table) || new(&k.to_table)) {
                continue;
            }
            if related(&k.from_table, &k.to_table)
                || p.add.iter().any(|a| {
                    a.from_table.eq_ignore_ascii_case(&k.from_table)
                        && a.to_table.eq_ignore_ascii_case(&k.to_table)
                })
            {
                p.passed.push(json!({
                    "table": k.from_table,
                    "to_table": k.to_table,
                    "reason": "the two tables are already related",
                }));
                continue;
            }
            p.add.push(k);
        }
    }
    p
}

/// Applies `p` to `m`; returns the names of the relationships added.
pub(crate) fn apply(m: &mut SemanticModel, p: &Plan) -> Vec<String> {
    m.relationships.retain(|r| !p.remove.iter().any(|l| l.is(r)));
    for (old, new) in &p.update {
        if let Some(r) = m.relationships.iter_mut().find(|r| old.is(r)) {
            r.to_table = new.to_table.clone();
            r.to_column = new.to_column.clone();
        }
    }
    let ambiguous =
        |m: &SemanticModel| crate::relationship_set::ambiguous_pairs(m).map_or(usize::MAX, |v| v.len());
    let mut names = Vec::with_capacity(p.add.len());
    for l in &p.add {
        let mut name = new_guid();
        while m.relationships.iter().any(|r| r.name.eq_ignore_ascii_case(&name)) {
            name = new_guid();
        }
        let before = ambiguous(m);
        m.relationships.push(Relationship {
            name: name.clone(),
            from_table: l.from_table.clone(),
            from_column: l.from_column.clone(),
            to_table: l.to_table.clone(),
            to_column: l.to_column.clone(),
            is_active: true,
            ..Default::default()
        });
        // active unless it makes a filter path ambiguous
        if ambiguous(m) > before
            && let Some(r) = m.relationships.last_mut()
        {
            r.is_active = false;
        }
        names.push(name);
    }
    names
}
