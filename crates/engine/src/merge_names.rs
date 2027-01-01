//! The names a side of a merge changed, given to the other versions before they are merged (`file.merge`,
//! `docs/dev/diff.md`, "Names one side changed"): what one side renamed or moved, the base and the other
//! side rename and move too, with every formula, field and query that names it.
//! Role: rename measure column table
//!
//! The renames run as the commands do, on each version read whole; what they change in its documents is then
//! merged into its files by object, so that everything else in them stays as it was written.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use bicraft_diff::{How, Input, Kind, Options};
use bicraft_model::{SemanticModel, Table};
use serde_json::{Value, json};

use crate::Session;
use crate::merge::{Bytes, merge_texts};
use crate::merge_check::{Content, session};
use crate::refs::{ModelChange, apply_change};

/// Most names followed.
const MAX_NAMES: usize = 1_000;
/// Passes over the names that wait for another to be free (`A` to `B`, `B` to `C`).
const PASSES: usize = 3;

/// The files of a version, by their path.
pub(crate) type Files = BTreeMap<String, Bytes>;

/// Where a version keeps its model and its report.
pub(crate) struct Places<'a> {
    /// The folder of the TMDL documents, with its final `/`, or the `model.bim`.
    pub model: Option<&'a str>,
    /// The report's folder, with its final `/`.
    pub report: Option<&'a str>,
}

/// One version: what it holds, and its files.
pub(crate) struct Side<'a> {
    pub content: &'a Content,
    pub files: &'a Files,
}

/// The versions with the names followed, and the names: `[{from, to, by}]`.
pub(crate) struct Followed {
    pub base: Files,
    pub ours: Files,
    pub theirs: Files,
    pub names: Vec<Value>,
}

/// A name one side changed, in the words of the base.
#[derive(Debug, Clone)]
struct Change {
    kind: &'static str,
    /// The table of a column or a measure in the base, and where it now is.
    table: String,
    to_table: String,
    old: String,
    new: String,
    ids: [String; 2],
}

impl Change {
    /// What the base calls the object.
    fn object(&self) -> (&'static str, String, String) {
        (self.kind, self.table.to_lowercase(), self.old.to_lowercase())
    }
}

fn unquoted(id: &str) -> Option<String> {
    let name = id.strip_prefix('\'')?.strip_suffix('\'')?;
    Some(name.replace("''", "'"))
}

/// What `side` renamed or moved of the base, recognised by its lineage tag.
fn changes(base: &SemanticModel, side: &SemanticModel) -> Vec<Change> {
    let input = |m| Input {
        model: Some(m),
        ..Input::default()
    };
    let found = bicraft_diff::diff(&input(base), &input(side), &Options::default());
    let named = found.changes.into_iter().filter(|c| {
        matches!(c.change, Kind::Renamed | Kind::Moved) && matches!(c.how, Some(How::LineageTag | How::Name))
    });
    named
        .filter_map(|c| {
            let from = c.from?;
            let of = |id: &str| -> Option<(String, String)> {
                let rest = id.strip_prefix(c.object)?.trim_start();
                match c.object {
                    "table" | "expression" | "parameter" => Some((String::new(), unquoted(rest)?)),
                    _ => crate::edit::parse_column_ref(rest).ok(),
                }
            };
            let kinds = ["table", "column", "measure", "expression", "parameter"];
            let kind = kinds.into_iter().find(|k| *k == c.object)?;
            let ((table, old), (to_table, new)) = (of(&from)?, of(&c.id)?);
            Some(Change {
                kind,
                table,
                to_table,
                old,
                new,
                ids: [from, c.id],
            })
        })
        .take(MAX_NAMES)
        .collect()
}

/// Runs `edits` on `s`, all of them or none. A measure may move into a table its side added: `into`, which the
/// other versions then have too, without its measures.
fn runs(s: &mut Session, edits: &[(&str, Value)], into: Option<&Table>) -> bool {
    let before = (s.model.clone(), s.report.clone());
    if let (Some(m), Some(t)) = (&mut s.model, into)
        && edits.iter().any(|(id, _)| *id == "measure.move")
        && m.table(&t.name).is_none()
    {
        m.tables.push(Table {
            measures: Vec::new(),
            ..t.clone()
        });
    }
    let done = edits.iter().all(|(id, p)| s.execute(id, p).is_ok());
    if !done {
        (s.model, s.report) = before;
    }
    done
}

/// Runs `edits` on both versions, or on neither.
fn on_both(a: &mut Session, b: &mut Session, edits: &[(&str, Value)], into: Option<&Table>) -> bool {
    if edits.is_empty() {
        return true;
    }
    let before = (a.model.clone(), a.report.clone());
    let done = runs(a, edits, into) && runs(b, edits, into);
    if !done {
        (a.model, a.report) = before;
    }
    done
}

/// Gives the new name of `c` to what the report of the side that made the change still shows under the former one,
/// unless something else has that name there. `table`, `to`: the table it was in and the one it is in, as now named.
fn shown_by(s: &mut Session, c: &Change, table: &str, to: &str) {
    let (Some(m), Some(report)) = (&s.model, &mut s.report) else {
        return;
    };
    let (old, new) = (c.old.clone(), c.new.clone());
    let (table, to) = (table.to_string(), to.to_string());
    let moved = !to.eq_ignore_ascii_case(&table);
    let mut changes = Vec::new();
    match c.kind {
        "table" if m.table(&old).is_none() => changes.push(ModelChange::TableRenamed { old, new }),
        "column" if m.table(&table).is_some_and(|t| t.column(&old).is_none()) => {
            changes.push(ModelChange::ColumnRenamed { table, old, new });
        }
        "measure" => {
            let renamed = old != new;
            if renamed && m.measure(&old).is_some() {
                return;
            }
            if renamed {
                changes.push(ModelChange::MeasureRenamed {
                    table: table.clone(),
                    old,
                    new: new.clone(),
                });
            }
            if moved {
                changes.push(ModelChange::MeasureMoved {
                    measure: new,
                    from: table,
                    to,
                });
            }
        }
        _ => {}
    }
    for change in &changes {
        apply_change(report, change, true);
    }
}

/// The names each side changed, followed in the two other versions; `None` when there is nothing to follow, or a
/// version cannot take it.
pub(crate) fn follow(
    at: &Places<'_>,
    base: &Side<'_>,
    ours: &Side<'_>,
    theirs: &Side<'_>,
) -> Option<Followed> {
    let from = base.content.model.as_ref()?;
    let by_ours = changes(from, ours.content.model.as_ref()?);
    let by_theirs = changes(from, theirs.content.model.as_ref()?);
    if by_ours.is_empty() && by_theirs.is_empty() {
        return None;
    }
    // both changed one name: the merge says so, or takes the one they both gave
    let objects = |l: &[Change]| l.iter().map(Change::object).collect::<HashSet<_>>();
    let (in_ours, in_theirs) = (objects(&by_ours), objects(&by_theirs));
    let mut b = session(base.content.clone());
    let mut o = session(ours.content.clone());
    let mut t = session(theirs.content.clone());
    let mut waiting: Vec<(&Change, bool)> = Vec::new();
    waiting.extend(
        by_ours
            .iter()
            .filter(|c| !in_theirs.contains(&c.object()))
            .map(|c| (c, true)),
    );
    waiting.extend(
        by_theirs
            .iter()
            .filter(|c| !in_ours.contains(&c.object()))
            .map(|c| (c, false)),
    );
    // tables first: a column or a measure is then under the name its table has everywhere
    waiting.sort_by_key(|(c, _)| c.kind != "table");
    let mut tables: HashMap<String, String> = HashMap::new();
    let mut names = Vec::new();
    for _ in 0..PASSES {
        let before = waiting.len();
        waiting.retain(|(c, is_ours)| {
            let now = |t: &String| tables.get(t).unwrap_or(t).clone();
            let mut edits: Vec<(&str, Value)> = Vec::new();
            let (table, renamed) = (now(&c.table), c.old != c.new);
            match c.kind {
                "table" => edits.push((
                    "table.rename",
                    json!({"name": c.old, "new_name": c.new, "update_report": true}),
                )),
                "column" => edits.push((
                    "column.rename",
                    json!({"table": table, "name": c.old, "new_name": c.new, "update_report": true}),
                )),
                "expression" | "parameter" => {
                    edits.push(("expression.rename", json!({"name": c.old, "new_name": c.new})))
                }
                _ => {
                    let to = now(&c.to_table);
                    if renamed {
                        edits.push((
                            "measure.rename",
                            json!({"table": table, "name": c.old, "new_name": c.new, "update_report": true}),
                        ));
                    }
                    if !to.eq_ignore_ascii_case(&table) {
                        edits.push((
                            "measure.move",
                            json!({"name": c.new, "to_table": to, "update_report": true}),
                        ));
                    }
                }
            }
            let (other, renamer, whose) = if *is_ours {
                (&mut t, &mut o, ours)
            } else {
                (&mut o, &mut t, theirs)
            };
            let target = whose.content.model.as_ref().and_then(|m| m.table(&c.to_table));
            if !on_both(&mut b, other, &edits, target) {
                return true;
            }
            // (a rename may have left its own side's report with the former name: the base now has the new one)
            shown_by(renamer, c, &table, &now(&c.to_table));
            if c.kind == "table" {
                tables.insert(c.old.clone(), c.new.clone());
            }
            if !edits.is_empty() {
                let by = if *is_ours { "ours" } else { "theirs" };
                let [from, to] = &c.ids;
                names.push(json!({"from": from, "to": to, "by": by}));
            }
            false
        });
        if waiting.is_empty() || waiting.len() == before {
            break;
        }
    }
    if names.is_empty() {
        return None;
    }
    Some(Followed {
        base: rewritten(at, base, &b)?,
        ours: rewritten(at, ours, &o)?,
        theirs: rewritten(at, theirs, &t)?,
        names,
    })
}

/// The documents of a model and a report as their writers put them, by path.
fn documents(
    at: &Places<'_>,
    files: &Files,
    model: Option<&SemanticModel>,
    report: Option<&bicraft_report::Report>,
) -> Option<BTreeMap<String, Vec<u8>>> {
    let mut out = BTreeMap::new();
    if let (Some(place), Some(m)) = (at.model, model) {
        if place.ends_with('/') {
            let docs = bicraft_tmdl::write_documents(m).into_iter();
            out.extend(docs.map(|(p, text)| (format!("{place}{p}"), text.into_bytes())));
        } else {
            out.insert(place.to_string(), bicraft_tmsl::write(m).into_bytes());
        }
    }
    if let (Some(place), Some(r)) = (at.report, report) {
        let legacy = format!("{place}report.json");
        if let Some(original) = files.get(&legacy) {
            let original = std::str::from_utf8(original).ok()?;
            let text = bicraft_layout::write_layout(original.trim_start_matches('\u{feff}'), r).ok()?;
            out.insert(legacy, text.into_bytes());
        } else {
            let docs = bicraft_pbir::write_documents(r).into_iter();
            out.extend(docs.map(|(p, bytes)| (format!("{place}{p}"), bytes)));
        }
    }
    Some(out)
}

/// The files of `side` with what `now` changes in them; `None` when one of them cannot take it.
fn rewritten(at: &Places<'_>, side: &Side<'_>, now: &Session) -> Option<Files> {
    let mut files = side.files.clone();
    let (model, report) = (side.content.model.as_ref(), side.content.report.as_ref());
    let model_same = model == now.model.as_ref();
    let report_same = report == now.report.as_ref();
    if model_same && report_same {
        return Some(files);
    }
    // (a half nothing changed in is not written)
    let places = Places {
        model: at.model.filter(|_| !model_same),
        report: at.report.filter(|_| !report_same),
    };
    let before = documents(&places, side.files, model, report)?;
    let after = documents(&places, side.files, now.model.as_ref(), now.report.as_ref())?;
    let mut done = HashMap::new();
    for (path, new) in &after {
        // a table's file is named after it
        let from = match before.contains_key(path) {
            true => path.clone(),
            false => match renamed_file(new, &before, &after) {
                Some(from) => from,
                // a table the other side added
                None => {
                    done.insert(path.clone(), Arc::new(new.clone()));
                    continue;
                }
            },
        };
        let old = before.get(&from)?;
        if old == new && from == *path {
            continue;
        }
        let was = side.files.get(&from)?;
        let new = if old == new || was.as_slice() == old.as_slice() {
            Arc::new(new.clone())
        } else {
            let (old, new) = (Arc::new(old.clone()), Arc::new(new.clone()));
            let (ways, conflicts) = merge_texts(path, Some(&old), was, &new, [None; 3]).ok()?;
            ways.marked.filter(|_| conflicts.is_empty())?
        };
        files.remove(&from);
        done.insert(path.clone(), new);
    }
    files.extend(done);
    Some(files)
}

/// The document of `before` that holds the object `text` declares under another name.
fn renamed_file(
    text: &[u8],
    before: &BTreeMap<String, Vec<u8>>,
    after: &BTreeMap<String, Vec<u8>>,
) -> Option<String> {
    let declared = |b: &[u8]| {
        let d = bicraft_tmdl::declared(std::str::from_utf8(b).ok()?)
            .into_iter()
            .next()?;
        Some((d.kind, d.lineage_tag?))
    };
    let wanted = declared(text)?;
    before
        .iter()
        .find(|(p, b)| !after.contains_key(*p) && declared(b).as_ref() == Some(&wanted))
        .map(|(p, _)| p.clone())
}
