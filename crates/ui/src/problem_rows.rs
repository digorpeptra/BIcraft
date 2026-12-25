//! The Problems pane's rows: the findings of `model.analyze` with what `model.validate` and
//! `report.validate` report, as findings of the same shape (severity, message, where it is), so
//! that every one is listed and a click leads to its object.
//! Role: validate model report (ui)

use serde_json::{Map, Value, json};

use crate::i18n::Lang;
use crate::problems_pane::Check;

/// What the answers of the checks give the pane.
#[derive(Debug, Default)]
pub struct Rows {
    /// Errors first.
    pub findings: Vec<Value>,
    /// Found and not listed.
    pub omitted: u64,
    /// Why a check failed.
    pub error: Option<String>,
}

/// Severity rank: errors first.
pub fn rank(f: &Value) -> u8 {
    match f.get("severity").and_then(Value::as_str) {
        Some("error") => 0,
        Some("warning") => 1,
        _ => 2,
    }
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn list<'a>(v: &'a Value, path: &str) -> impl Iterator<Item = &'a Value> {
    v.pointer(path).and_then(Value::as_array).into_iter().flatten()
}

fn row(severity: &str, message: &str, location: Map<String, Value>) -> Value {
    let severity = if severity.is_empty() { "error" } else { severity };
    json!({"severity": severity, "message": message, "location": location})
}

/// The findings of `answers`, at most `max`; `snap` is the snapshot they were asked about.
pub fn collect(
    answers: Vec<(Check, Result<Value, String>)>,
    snap: Option<&Value>,
    max: usize,
    l: Lang,
) -> Rows {
    let mut out = Rows::default();
    let mut found = Vec::new();
    let mut valid = Vec::new();
    let mut errors = Vec::new();
    for (check, answer) in answers {
        let v = match answer {
            Ok(v) => v,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        match check {
            Check::Analyze => {
                found.extend(list(&v, "/findings").cloned());
                let left = v.get("findings_omitted").and_then(Value::as_u64);
                out.omitted = out.omitted.saturating_add(left.unwrap_or(0));
            }
            Check::Model => model(&v, snap, &mut valid),
            Check::Report => {
                let left = report(&v, snap, &mut valid, l);
                out.omitted = out.omitted.saturating_add(left);
            }
        }
    }
    // a rule may say what a validation says: listed once
    valid.retain(|r| !found.iter().any(|f| says(f, r)));
    found.append(&mut valid);
    found.sort_by_key(rank);
    let over = found.len().saturating_sub(max);
    found.truncate(max);
    out.omitted = out
        .omitted
        .saturating_add(u64::try_from(over).unwrap_or(u64::MAX));
    out.findings = found;
    out.error = (!errors.is_empty()).then(|| errors.join("; "));
    out
}

/// Whether the finding `f` says what the validation row `r` does: the rule on a name that a query
/// does not find is built from `model.validate`'s diagnostic in words of its own; the others repeat
/// the message after naming the place.
fn says(f: &Value, r: &Value) -> bool {
    match r.pointer("/location/name") {
        Some(name) => {
            f.pointer("/location/name") == Some(name)
                && f.pointer("/location/query") == r.pointer("/location/query")
        }
        None => {
            same_place(f, r)
                && !text(r, "message").is_empty()
                && text(f, "message").ends_with(text(r, "message"))
        }
    }
}

fn same_place(a: &Value, b: &Value) -> bool {
    [
        "page_name",
        "visual",
        "table",
        "column",
        "measure",
        "relationship",
        "query",
    ]
    .iter()
    .all(|k| a.pointer(&format!("/location/{k}")) == b.pointer(&format!("/location/{k}")))
}

/// The name of the page shown as `display` in the snapshot: of two shown alike, the one that has
/// visual `visual`.
pub fn page_name<'a>(snap: Option<&'a Value>, display: &str, visual: &str) -> Option<&'a str> {
    let snap = snap?;
    let named = || list(snap, "/report/pages").filter(|p| text(p, "display_name") == display);
    named()
        .find(|p| list(p, "/visuals").any(|v| text(v, "name") == visual))
        .or_else(|| named().next())
        .map(|p| text(p, "name"))
}

/// The location of a report page (by display name) and visual; the report as a whole when the
/// page is not one of the snapshot's.
fn on_page(snap: Option<&Value>, page: &str, visual: &str) -> Map<String, Value> {
    let mut loc = Map::new();
    match page_name(snap, page, visual) {
        Some(name) => {
            loc.insert("page".into(), page.into());
            loc.insert("page_name".into(), name.into());
            if !visual.is_empty() {
                loc.insert("visual".into(), visual.into());
            }
        }
        None => {
            loc.insert("report".into(), true.into());
        }
    }
    loc
}

/// The rows of `model.validate`: DAX diagnostics, M diagnostics, relationships Power BI
/// refuses, references to nothing, what is valid but gives wrong totals, and visuals' date formats.
fn model(v: &Value, snap: Option<&Value>, out: &mut Vec<Value>) {
    for o in list(v, "/objects_with_diagnostics") {
        let (kind, table, name) = (text(o, "kind"), text(o, "table"), text(o, "name"));
        let mut loc = Map::new();
        if !table.is_empty() {
            loc.insert("table".into(), table.into());
            match kind {
                "measure" | "measure format string" | "KPI target" | "KPI status" | "KPI trend" => {
                    loc.insert("measure".into(), name.into())
                }
                "calculated column" => loc.insert("column".into(), name.into()),
                _ => None,
            };
        }
        let object = if table.is_empty() || table == name {
            name.to_string()
        } else {
            format!("{table}[{name}]")
        };
        for d in list(o, "/diagnostics") {
            let mut r = row(text(d, "severity"), text(d, "message"), loc.clone());
            r["rule_id"] = text(d, "code").into();
            r["object_type"] = kind.into();
            r["object"] = object.clone().into();
            out.push(r);
        }
    }
    for o in list(v, "/m/objects_with_diagnostics") {
        let query = match text(o, "table") {
            "" => text(o, "name"),
            t => t,
        };
        for d in list(o, "/diagnostics") {
            let mut loc = Map::new();
            loc.insert("query".into(), query.into());
            if let Some(name) = d.get("name") {
                loc.insert("name".into(), name.clone());
            }
            let mut r = row(text(d, "severity"), text(d, "message"), loc);
            r["rule_id"] = text(d, "code").into();
            out.push(r);
        }
    }
    for x in list(v, "/relationships/invalid") {
        let mut loc = Map::new();
        loc.insert("relationship".into(), text(x, "name").into());
        let mut r = row("error", text(x, "message"), loc);
        r["object_type"] = "relationship".into();
        r["object"] = format!("{} → {}", text(x, "from"), text(x, "to")).into();
        out.push(r);
    }
    for x in list(v, "/references/invalid") {
        let mut loc = Map::new();
        if text(x, "kind") == "relationship" {
            loc.insert("relationship".into(), text(x, "name").into());
        } else if let Some(t) = x.get("table") {
            loc.insert("table".into(), t.clone());
        }
        let mut r = row(text(x, "severity"), text(x, "message"), loc);
        r["object_type"] = text(x, "kind").into();
        r["object"] = text(x, "name").into();
        out.push(r);
    }
    for x in list(v, "/warnings") {
        let mut loc = Map::new();
        for k in ["measure", "relationship"] {
            if let Some(n) = x.get(k) {
                loc.insert(k.into(), n.clone());
            }
        }
        out.push(row("warning", text(x, "message"), loc));
    }
    for x in list(v, "/format_strings") {
        let loc = on_page(snap, text(x, "page"), text(x, "visual"));
        out.push(row(text(x, "severity"), text(x, "message"), loc));
    }
}

/// The rows of `report.validate` (issues, schema issues and its note); returns how many it
/// counted and did not list.
fn report(v: &Value, snap: Option<&Value>, out: &mut Vec<Value>, l: Lang) -> u64 {
    let mut listed = 0u64;
    for i in list(v, "/issues") {
        listed = listed.saturating_add(1);
        let page = text(i, "page");
        let mut loc = if page.is_empty() {
            Map::from_iter([("report".to_string(), Value::Bool(true))])
        } else {
            on_page(snap, page, text(i, "visual"))
        };
        for k in ["field", "path"] {
            if let Some(x) = i.get(k) {
                loc.insert(k.into(), x.clone());
            }
        }
        out.push(row(text(i, "severity"), text(i, "message"), loc));
    }
    for i in list(v, "/schema_issues") {
        listed = listed.saturating_add(1);
        // `definition/pages/<page>/visuals/<visual>/visual.json` names the page and the visual
        let path = text(i, "path");
        let mut parts = path.split('/');
        let mut loc = Map::new();
        if parts.by_ref().nth(1) == Some("pages")
            && let Some(page) = parts.next()
            && let Some(p) =
                list(snap.unwrap_or(&Value::Null), "/report/pages").find(|p| text(p, "name") == page)
        {
            loc = on_page(snap, text(p, "display_name"), "");
            if parts.next() == Some("visuals")
                && let Some(visual) = parts.next()
            {
                loc.insert("visual".into(), visual.into());
            }
        } else {
            loc.insert("report".into(), true.into());
        }
        loc.insert("path".into(), format!("{path}{}", text(i, "pointer")).into());
        out.push(row("error", text(i, "message"), loc));
    }
    if let Some(note) = v.get("note").and_then(Value::as_str) {
        let loc = Map::from_iter([("report".to_string(), Value::Bool(true))]);
        out.push(row("info", note, loc));
    }
    let count = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
    let unchecked = count("labels_not_checked");
    if unchecked > 0 {
        let loc = Map::from_iter([("report".to_string(), Value::Bool(true))]);
        let words = crate::trn!(
            l,
            unchecked,
            [
                "The contrast of the labels of {n} chart was not checked: its values took too long",
                "The contrast of the labels of {n} charts was not checked: their values took too long"
            ],
            [
                "Contraste des étiquettes non vérifié pour {n} graphique : ses valeurs prennent trop de temps",
                "Contraste des étiquettes non vérifié pour {n} graphiques : leurs valeurs prennent trop de temps"
            ]
        );
        out.push(row("info", &words, loc));
    }
    count("error_count")
        .saturating_add(count("warning_count"))
        .saturating_sub(listed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_check_is_listed_with_its_place() {
        let snap = json!({"report": {"pages": [{"name": "p1", "display_name": "Overview"}]}});
        let analyze = json!({"findings": [{"severity": "warning", "message": "page \"Overview\", visual `v1`: too far",
            "location": {"page": "Overview", "page_name": "p1", "visual": "v1"}},
            {"severity": "error", "message": "query `Q` names `Gone`", "location": {"query": "Q", "name": "Gone"}}],
            "findings_omitted": 2});
        let model = json!({
            "objects_with_diagnostics": [{"kind": "measure", "table": "T", "name": "M",
                "diagnostics": [{"severity": "error", "code": "c", "message": "bad DAX"}]}],
            "m": {"objects_with_diagnostics": [{"kind": "expression", "table": null, "name": "Q",
                "diagnostics": [{"severity": "error", "message": "bad M"},
                    {"severity": "error", "name": "Gone", "message": "`Gone` is not defined"}]}]},
            "relationships": {"invalid": [{"name": "r", "from": "A[x]", "to": "B[y]", "message": "one to one"}]},
            "references": {"invalid": [
                {"severity": "error", "kind": "relationship", "name": "gone", "message": "no such column"},
                {"severity": "warning", "kind": "table", "table": "D", "name": "D", "message": "no key"}]},
            "warnings": [{"kind": "many_to_many", "relationship": "m", "message": "totals repeat"}],
            "format_strings": [{"severity": "warning", "page": "Overview", "visual": "v2", "message": "minutes"}],
        });
        let report = json!({"error_count": 4, "warning_count": 1, "note": "no model",
            "issues": [
                {"severity": "warning", "message": "too far", "page": "Overview", "visual": "v1"},
                {"severity": "error", "message": "no page"}],
            "schema_issues": [{"path": "definition/pages/p1/visuals/v3/visual.json", "pointer": "/x", "message": "bad schema"}]});
        let rows = collect(
            vec![
                (Check::Analyze, Ok(analyze)),
                (Check::Model, Ok(model)),
                (Check::Report, Ok(report)),
            ],
            Some(&snap),
            100,
            Lang::En,
        );
        let at = |message: &str| {
            rows.findings
                .iter()
                .find(|f| text(f, "message") == message)
                .map(|f| f["location"].clone())
        };
        assert_eq!(at("bad DAX"), Some(json!({"table": "T", "measure": "M"})));
        assert_eq!(at("bad M"), Some(json!({"query": "Q"})));
        assert_eq!(at("one to one"), Some(json!({"relationship": "r"})));
        assert_eq!(at("no such column"), Some(json!({"relationship": "gone"})));
        assert_eq!(at("no key"), Some(json!({"table": "D"})));
        assert_eq!(at("totals repeat"), Some(json!({"relationship": "m"})));
        assert_eq!(at("minutes").map(|l| l["visual"].clone()), Some(json!("v2")));
        assert_eq!(at("no page"), Some(json!({"report": true})));
        assert_eq!(at("no model"), Some(json!({"report": true})));
        let schema = at("bad schema").unwrap_or_default();
        assert_eq!(
            (&schema["page_name"], &schema["visual"]),
            (&json!("p1"), &json!("v3"))
        );
        // the lint already says "too far" of that visual: one row, not two
        assert!(at("too far").is_none());
        assert!(at("`Gone` is not defined").is_none());
        // errors first; 2 the lint left out and 2 the report counted and did not send
        assert_eq!(rank(&rows.findings[0]), 0);
        assert_eq!(rank(&rows.findings[rows.findings.len() - 1]), 2);
        assert_eq!(rows.omitted, 4);
        assert!(rows.error.is_none());
    }

    /// Two pages may show one name in a file opened: a problem goes to the one that has its visual.
    #[test]
    fn a_problem_goes_to_the_page_that_has_its_visual() {
        let snap = json!({"report": {"pages": [
            {"name": "p1", "display_name": "Page 1", "visuals": [{"name": "v1"}]},
            {"name": "p2", "display_name": "Page 1", "visuals": [{"name": "v9"}]}]}});
        let report = json!({"error_count": 1, "issues":
            [{"severity": "error", "message": "x", "page": "Page 1", "visual": "v9"}]});
        let rows = collect(vec![(Check::Report, Ok(report))], Some(&snap), 10, Lang::En);
        assert_eq!(rows.findings[0]["location"]["page_name"], "p2");
    }

    /// Charts whose labels were not checked are said.
    #[test]
    fn labels_not_checked_are_listed() {
        let report = json!({"error_count": 0, "issues": [], "labels_not_checked": 3});
        let rows = collect(vec![(Check::Report, Ok(report))], None, 10, Lang::En);
        assert_eq!(rows.findings.len(), 1);
        assert_eq!(rank(&rows.findings[0]), 2);
        assert!(text(&rows.findings[0], "message").contains('3'), "{rows:?}");
    }
}
