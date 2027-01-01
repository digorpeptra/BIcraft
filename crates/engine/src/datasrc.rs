//! What the engine passes to `bicraft-data` when it loads a partition's data (gap G21): the
//! model's culture, the M queries and parameters a partition references by name, and the
//! session's opt-in data root (`data_root`, the only folder Power Query `File.Contents` may
//! read). Also how text values come out of a load: as Analysis Services stores them
//! (`bicraft_vertipaq::system::TextStorage`), so the viewer and the structural save see the
//! values Desktop would.
//!
//! The data root is never inferred: it is `None` (no file access) until a command is given
//! `data_root` (`file.open`, `file.save`, `file.save_as`, `table.import`, `table.set_data`, `model.refresh`, or
//! `bicraft-cli view --data-root`).

use bicraft_model::NameCase;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use bicraft_data::{Limits, SourceOptions};
use bicraft_model::SemanticModel;
use bicraft_vertipaq::CellValue;
use bicraft_vertipaq::system::TextStorage;
use serde_json::Value;

/// Most shared queries considered for one partition.
const MAX_SHARED: usize = 4096;

/// A `data_root` parameter: absent → `None` (unchanged), `null` → `Some(None)` (no file access),
/// a path → `Some(Some(dir))`, which must be an existing folder (returned absolute).
pub(crate) fn data_root_param(p: &Value) -> Result<Option<Option<PathBuf>>, String> {
    match p.get("data_root") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(Some(None)),
        Some(Value::String(s)) => {
            let dir = std::path::absolute(s).map_err(|e| format!("data_root `{s}`: {e}"))?;
            if !dir.is_dir() {
                return Err(format!("data_root `{s}` is not an existing folder"));
            }
            Ok(Some(Some(dir)))
        }
        Some(_) => Err("parameter `data_root` must be a folder path (or null)".into()),
    }
}

/// The parameters without `data_root` (for code that checks its own allowed keys).
pub(crate) fn without_data_root(p: &Value) -> Value {
    crate::params::without(p, "data_root")
}

/// The root a command uses: its own `data_root` when given, else the session's.
pub(crate) fn effective_root(given: &Option<Option<PathBuf>>, session: Option<&Path>) -> Option<PathBuf> {
    match given {
        Some(r) => r.clone(),
        None => session.map(Path::to_path_buf),
    }
}

/// The culture M conversions use: the model's `sourceQueryCulture`, else its `culture`.
pub(crate) fn query_culture(m: &SemanticModel) -> Option<String> {
    m.extra
        .get("sourceQueryCulture")
        .and_then(Value::as_str)
        .filter(|c| !c.trim().is_empty())
        .map(str::to_string)
        .or_else(|| m.culture.clone())
}

/// Characters of an M regular identifier (dotted names such as `Sales.Region` included).
fn ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.'
}

/// Whether M text `expr` mentions the query `name`: as `#"name"` or as a whole identifier.
pub(crate) fn mentions(expr: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    if expr.contains(&bicraft_mlang::quoted_identifier(name)) {
        return true;
    }
    if !name.chars().all(ident_char) {
        return false;
    }
    let mut from = 0;
    while let Some(at) = expr.get(from..).and_then(|rest| rest.find(name)) {
        let start = from.saturating_add(at);
        let end = start.saturating_add(name.len());
        let before = expr.get(..start).and_then(|s| s.chars().next_back());
        let after = expr.get(end..).and_then(|s| s.chars().next());
        if !before.is_some_and(|c| ident_char(c) || c == '"' || c == '#')
            && !after.is_some_and(|c| ident_char(c) || c == '"')
        {
            return true;
        }
        from = end;
    }
    false
}

/// What M text `expr` may mention a query by ([`mentions`]), as written: its whole identifiers, and its quoted
/// ones with their `#"…"`.
fn names_in(expr: &str) -> HashSet<&str> {
    let mut out: HashSet<&str> = HashSet::new();
    let mut before = None;
    let mut rest = expr;
    while let Some(c) = rest.chars().next() {
        if ident_char(c) {
            let end = rest.find(|c| !ident_char(c)).unwrap_or(rest.len());
            let (word, after) = rest.split_at(end);
            if !matches!(before, Some('"' | '#')) && !after.starts_with('"') {
                out.insert(word);
            }
            before = word.chars().next_back();
            rest = after;
            continue;
        }
        if let Some(quoted) = rest.strip_prefix("#\"") {
            // (`""` inside is one quote)
            let mut end = 0usize;
            while let Some(at) = quoted.get(end..).and_then(|q| q.find('"')) {
                end = end.saturating_add(at);
                if !quoted.get(end..).is_some_and(|q| q.starts_with("\"\"")) {
                    break;
                }
                end = end.saturating_add(2);
            }
            // (with the `#"` before it and the quote after it)
            if let Some(name) = rest.get(..end.saturating_add(3)) {
                out.insert(name);
            }
            // (what is inside is read too, as text that looks like code is)
        }
        before = Some(c);
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
    }
    out
}

/// The named M expressions `expr` (the partition of table `table`) may reference: the model's M
/// expressions (queries, parameters) and the single M partition of every other table, keeping
/// only those `expr` mentions, directly or through each other. Unrelated queries are left out,
/// so one the evaluator cannot parse never blocks another table. A query that reads `#shared`
/// or `#sections` (itself or through a query it mentions) gets them all, its own included.
pub(crate) fn shared_for(m: &SemanticModel, table: &str, expr: &str) -> Vec<(String, String)> {
    shared_with_drafts(m, table, expr, &[])
}

/// [`shared_for`] with the Power Query editor's `drafts` (name, M) in place of the model's
/// queries of the same names, and added when new: a preview reads the other queries as the
/// editor has them.
pub(crate) fn shared_with_drafts(
    m: &SemanticModel,
    table: &str,
    expr: &str,
    drafts: &[(String, String)],
) -> Vec<(String, String)> {
    let drafted = |n: &str| drafts.iter().any(|(d, _)| d.eq_ignore_ascii_case(n));
    let mut candidates: Vec<(&str, &str)> = drafts
        .iter()
        .filter(|(n, _)| !n.eq_ignore_ascii_case(table))
        .map(|(n, e)| (n.as_str(), e.as_str()))
        .collect();
    candidates.extend(
        m.expressions
            .iter()
            .filter(|e| (e.kind.is_empty() || e.kind.eq_ignore_ascii_case("m")) && !drafted(&e.name))
            .map(|e| (e.name.as_str(), e.expression.as_str())),
    );
    let mut names: HashSet<&str> = candidates.iter().map(|(n, _)| *n).collect();
    // where the table's own query stands among the model's queries (`#sections` lists it there)
    let mut own_at = None;
    for t in &m.tables {
        if t.name.same_name(table) {
            own_at = Some(candidates.len());
            continue;
        }
        if drafted(&t.name) || names.contains(t.name.as_str()) {
            continue;
        }
        if let [p] = t.partitions.as_slice()
            && p.source_type.eq_ignore_ascii_case("m")
            && let Some(e) = &p.expression
        {
            names.insert(&t.name);
            candidates.push((&t.name, e));
        }
    }
    candidates.truncate(MAX_SHARED);
    // (looked up by name: a model of a thousand tables asks this for each of them)
    let mut places: HashMap<std::borrow::Cow<'_, str>, Vec<usize>> = HashMap::with_capacity(candidates.len());
    for (i, (name, _)) in candidates.iter().enumerate() {
        places
            .entry(bicraft_mlang::quoted_identifier(name).into())
            .or_default()
            .push(i);
        if name.chars().all(ident_char) {
            places.entry((*name).into()).or_default().push(i);
        }
    }
    let mut used: HashSet<usize> = HashSet::new();
    let mut pending: Vec<&str> = vec![expr];
    while let Some(text) = pending.pop() {
        for name in names_in(text) {
            for i in places.get(name).into_iter().flatten() {
                if used.insert(*i)
                    && let Some((_, e)) = candidates.get(*i)
                {
                    pending.push(e);
                }
            }
        }
    }
    let owned = |(n, e): (&str, &str)| (n.to_string(), e.to_string());
    // `#shared` and `#sections` reach any query by a name computed at run time (G108): every
    // query is given, the table's own one too (reading itself there is a cyclic reference), in
    // the model's order: the shared expressions, then the tables, as Power BI Desktop
    // 2.160.1233.0's `#sections` lists them
    let dynamic = |text: &str| text.contains("#shared") || text.contains("#sections");
    if dynamic(expr)
        || used
            .iter()
            .any(|&i| candidates.get(i).is_some_and(|(_, e)| dynamic(e)))
    {
        if !table.is_empty() && !candidates.iter().any(|(n, _)| n.eq_ignore_ascii_case(table)) {
            let at = own_at.unwrap_or(candidates.len()).min(candidates.len());
            candidates.insert(at, (table, expr));
        }
        return candidates.into_iter().map(owned).collect();
    }
    candidates
        .into_iter()
        .enumerate()
        .filter(|(i, _)| used.contains(i))
        .map(|(_, c)| owned(c))
        .collect()
}

/// `SourceOptions` for the M partition `expr` of table `table`.
pub(crate) fn source_options(
    model: Option<&SemanticModel>,
    privacy: &crate::source_settings::UserPrivacy,
    table: &str,
    expr: &str,
    root: Option<&Path>,
    limits: Limits,
) -> SourceOptions {
    let now = crate::refresh::now().0;
    SourceOptions {
        limits,
        file_roots: root.map(Path::to_path_buf).into_iter().collect(),
        culture: model.and_then(query_culture),
        shared: model.map(|m| shared_for(m, table, expr)).unwrap_or_default(),
        strict_errors: false,
        connectors: Default::default(),
        // the clock functions read the time of the evaluation (an import, a preview load, a save
        // that materializes the data; `model.refresh` sets its start time); local time is the
        // process's local clock at that instant: UTC by default and on a server, as in the Power
        // BI service, the machine's time zone in the desktop app and the CLI (crate::clock)
        clock_utc_ms: Some(now),
        clock_local_offset_minutes: Some(crate::clock::offset_at_serial_ms(now)),
        local_zone: crate::clock::local_clock().zone(),
        stored_text: false,
        currencies: Vec::new(),
        wider_text: false,
        // the privacy firewall, with the user's levels; the file's option to ignore them only
        // once the user confirmed it
        privacy: crate::source_settings::privacy_of(model, privacy, table),
        trace: None,
        reuse: None,
        cancel: None,
        requests: None,
        rows_read: None,
        by_rows: false,
        later: false,
        moments: false,
    }
}

/// What to add when the file a refused query reads has a Windows path and this machine has none:
/// allowing it would not find it.
fn moved_drive(text: &str) -> &'static str {
    let mut chars = text.split_once("(\"").map_or("", |(_, p)| p).chars();
    let drive = chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.next() == Some(':');
    if drive && !cfg!(windows) {
        "; a Windows path is not found on this machine: sources.rebase {from, to} moves the queries to \
         the folder the files are in now"
    } else {
        ""
    }
}

/// The source columns that a table of `columns` holds as a currency ([`SourceOptions::currencies`]).
pub(crate) fn currencies(columns: &[bicraft_model::Column]) -> Vec<String> {
    columns
        .iter()
        .filter(|c| c.expression.is_none() && c.data_type == bicraft_model::DataType::Decimal)
        .map(|c| c.source_column.clone().unwrap_or_else(|| c.name.clone()))
        .collect()
}

/// A load error, with what to do when the query needs files and no data root was given.
pub(crate) fn describe(e: &bicraft_data::Error, root: Option<&Path>) -> String {
    let text = e.to_string();
    if root.is_none() && text.contains("file access is disabled") {
        format!(
            "{text}; this query reads local files: pass `data_root` (the folder they are in, or a parent) \
             to allow it (`--data-root DIR` on the command line){}",
            moved_drive(&text)
        )
    } else {
        text
    }
}

/// Values as Analysis Services stores them in a column of `model`: texts deduplicated per the
/// model's culture (the first spelling wins), imported texts without trailing blanks.
pub(crate) fn stored_values(model: &SemanticModel, imported: bool, values: &[CellValue]) -> Vec<CellValue> {
    if !values.iter().any(|v| matches!(v, CellValue::Text(_))) {
        return values.to_vec();
    }
    let looks = bicraft_scan::pool::Looks::default();
    text_storage(model, imported).canonicalize_by(values, || looks.step())
}

/// How a column of `model` stores its texts; `imported`: they come from an import partition.
pub(crate) fn text_storage(model: &SemanticModel, imported: bool) -> TextStorage {
    TextStorage::for_culture(model.culture.as_deref().unwrap_or("en-US"), imported)
}

/// How relationship ends of `model` match text keys: the stored-text identity of its culture,
/// applied to stored values (so without import trimming, already done).
pub(crate) fn relationship_keys(model: &SemanticModel) -> TextStorage {
    text_storage(model, false)
}

/// How values a view names (a selected point, a slicer's items) match the ones it shows: as the
/// model stores texts (en-US: ASCII case only, so `Ωmega` and `ωmega` are two items).
pub(crate) fn member_keys(model: Option<&SemanticModel>) -> TextStorage {
    model.map_or_else(TextStorage::default, relationship_keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_model::{NamedExpression, Partition, Table};

    /// A table whose one partition is the M query `expr`.
    fn m_table(name: &str, expr: &str) -> Table {
        Table {
            name: name.into(),
            partitions: vec![Partition {
                source_type: "m".into(),
                expression: Some(expr.into()),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn mentions_whole_names_only() {
        assert!(mentions("let a = Param in a", "Param"));
        assert!(mentions("Source = #\"My Query\"", "My Query"));
        assert!(mentions("Source = #\"Say \"\"hi\"\"\"", "Say \"hi\""));
        assert!(!mentions("let a = Params in a", "Param"));
        assert!(!mentions("let a = X.Param in a", "Param"));
        assert!(!mentions("\"Param\"", "Param"));
        assert!(!mentions("let My Query = 1 in 1", "My Query"));
        assert!(!mentions("", "x"));
    }

    /// The names read once from a text are those each name is found by when looked for alone.
    #[test]
    fn the_names_of_a_text_are_those_it_mentions() {
        let names = [
            "Param",
            "Params",
            "X.Param",
            "My Query",
            "Say \"hi\"",
            "é1",
            "a",
            "My",
            "in",
        ];
        for text in [
            "let a = Param in a",
            "Source = #\"My Query\"",
            "Source = #\"Say \"\"hi\"\"\"",
            "let a = Params in X.Param",
            "\"Param\" & #\"é1\"",
            "let My Query = 1 in é1",
            "#shared, #\"Param",
            "",
        ] {
            let found = names_in(text);
            for name in names {
                let quoted = bicraft_mlang::quoted_identifier(name);
                let there =
                    found.contains(quoted.as_str()) || name.chars().all(ident_char) && found.contains(name);
                assert_eq!(there, mentions(text, name), "{name} in {text}");
            }
        }
    }

    #[test]
    fn shared_queries_are_the_referenced_ones() {
        let m = SemanticModel {
            culture: Some("fr-FR".into()),
            expressions: vec![
                NamedExpression {
                    name: "Rate".into(),
                    kind: "m".into(),
                    expression: "2 meta [IsParameterQuery = true]".into(),
                    ..Default::default()
                },
                NamedExpression {
                    name: "Broken".into(),
                    kind: "m".into(),
                    expression: "let in".into(),
                    ..Default::default()
                },
                NamedExpression {
                    name: "Base".into(),
                    kind: "m".into(),
                    expression: "#table({\"A\"}, {{Rate}})".into(),
                    ..Default::default()
                },
            ],
            tables: vec![Table {
                name: "Other".into(),
                partitions: vec![Partition {
                    source_type: "m".into(),
                    expression: Some("Base".into()),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let names = |v: Vec<(String, String)>| v.into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(names(shared_for(&m, "T", "Other")), ["Rate", "Base", "Other"]);
        assert_eq!(names(shared_for(&m, "Other", "Base")), ["Rate", "Base"]);
        assert!(shared_for(&m, "T", "#table({}, {})").is_empty());
        // a name lookup at run time reaches every query, the table's own one too (G108)
        let all = ["Rate", "Broken", "Base", "Other", "T"];
        assert_eq!(names(shared_for(&m, "T", "Record.Field(#shared, \"Base\")")), all);
        assert_eq!(names(shared_for(&m, "T", "#sections[Section1]")), all);
        // a table of the model reading them stands at its own place, after the expressions
        let mut m2 = m.clone();
        m2.tables.insert(0, m_table("T", "1"));
        m2.tables.push(m_table("Last", "2"));
        assert_eq!(
            names(shared_for(&m2, "T", "#sections[Section1]")),
            ["Rate", "Broken", "Base", "T", "Other", "Last"]
        );
        let o = source_options(
            Some(&m),
            &Default::default(),
            "T",
            "Rate",
            None,
            Limits::default(),
        );
        assert_eq!(o.culture.as_deref(), Some("fr-FR"));
        assert!(o.file_roots.is_empty());
        assert_eq!(names(o.shared), ["Rate"]);
    }

    #[test]
    fn data_root_parameter() {
        assert_eq!(data_root_param(&serde_json::json!({})).unwrap(), None);
        assert_eq!(
            data_root_param(&serde_json::json!({"data_root": null})).unwrap(),
            Some(None)
        );
        assert!(data_root_param(&serde_json::json!({"data_root": 3})).is_err());
        let dir = crate::tempdir::TempDir::new("data-root");
        let got = data_root_param(&serde_json::json!({"data_root": dir.path()})).unwrap();
        assert!(matches!(got, Some(Some(p)) if p.is_dir()));
        let missing = dir.join("bicraft-no-such-folder-for-data-root");
        assert!(data_root_param(&serde_json::json!({"data_root": missing})).is_err());
        let v = without_data_root(&serde_json::json!({"data_root": "x", "a": 1}));
        assert_eq!(v, serde_json::json!({"a": 1}));
    }
}
