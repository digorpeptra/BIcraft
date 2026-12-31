//! `model.analyze`: best-practice rules over the open model (crate `bicraft-bpa`).
//!
//! The default rule set (Microsoft's `BPARules.json`, embedded) runs unless `default_rules` is
//! false; `rules` adds rule files (paths) or inline rules in the same JSON format. The report
//! rules (`crate::report_lint`: references to the model that no longer resolve) run too unless
//! `report_rules` is false, and so do BIcraft's model, Power Query and report-layout rules
//! (`crate::model_lint`) unless `model_rules` (the model and query ones) or `report_rules` (the
//! layout ones) is false. With a report open, the measures and columns it uses are no finding of the
//! rules on unnecessary ones (`UNNECESSARY_MEASURES`, `UNNECESSARY_COLUMNS`), as they are used for
//! `model.unused`.

use bicraft_bpa::{Options, Rule, RuleSet};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::commands::model;
use crate::params::{allow, opt_bool};

/// Largest rule file read, in bytes.
const MAX_RULE_FILE: u64 = 16 * 1024 * 1024;

/// Info findings past which the answer says how to leave them out.
const MANY_INFO: u64 = 10;

fn read_file(path: &str) -> Result<RuleSet, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("rules: cannot read {path}: {e}"))?;
    if meta.len() > MAX_RULE_FILE {
        return Err(format!("rules: {path} is larger than {MAX_RULE_FILE} bytes"));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("rules: cannot read {path}: {e}"))?;
    bicraft_bpa::parse_rules(&text, path).map_err(|e| format!("rules: {path}: {e}"))
}

/// The rule sets named by the `rules` parameter.
fn rule_sets(v: Option<&Value>) -> Result<Vec<RuleSet>, String> {
    let inline = |v: &Value| bicraft_bpa::parse_rules_value(v, "inline").map_err(|e| format!("rules: {e}"));
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(p)) => Ok(vec![read_file(p)?]),
        Some(Value::Array(items)) if items.iter().all(Value::is_string) => {
            items.iter().filter_map(Value::as_str).map(read_file).collect()
        }
        Some(v @ (Value::Array(_) | Value::Object(_))) => Ok(vec![inline(v)?]),
        Some(_) => Err("parameter `rules` must be a path, a list of paths, or inline rules".into()),
    }
}

/// `findings` under their rules, in order: what a rule says of itself once, then what each finding says.
fn by_rule(findings: Vec<Value>) -> Vec<Value> {
    const RULE: [&str; 5] = ["rule_id", "rule_name", "category", "severity", "severity_level"];
    let mut out: Vec<Value> = Vec::new();
    for mut f in findings {
        let Some(o) = f.as_object_mut() else { continue };
        let rule: Map<String, Value> = RULE
            .iter()
            .filter_map(|k| Some((k.to_string(), o.remove(*k)?)))
            .collect();
        let of = |g: &&mut Value| g.get("rule_id") == rule.get("rule_id");
        let at = match out.iter_mut().find(of) {
            Some(g) => g,
            None => {
                let mut g = Value::Object(rule);
                g["objects"] = json!([]);
                out.push(g);
                let Some(g) = out.last_mut() else { continue };
                g
            }
        };
        if let Some(list) = at.get_mut("objects").and_then(Value::as_array_mut) {
            list.push(f);
        }
    }
    out
}

pub(crate) fn model_analyze(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "rules",
            "default_rules",
            "rule_ids",
            "severity_min",
            "max_findings",
            "by_rule",
            "report_rules",
            "model_rules",
            "all_rules",
        ],
    )?;
    let m = model(s)?;
    let mut sets = Vec::new();
    if opt_bool(p, "default_rules")?.unwrap_or(true) {
        sets.push(bicraft_bpa::default_rules());
    }
    sets.extend(rule_sets(p.get("rules"))?);
    let rule_ids = match p.get("rule_ids") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(
            a.iter()
                .map(|x| {
                    x.as_str()
                        .map(str::to_string)
                        .ok_or("parameter `rule_ids` must be a list of strings")
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Some(_) => return Err("parameter `rule_ids` must be a list of strings".into()),
    };
    let severity_min = match p.get("severity_min") {
        None | Some(Value::Null) => 1,
        Some(Value::Number(n)) => n
            .as_u64()
            .filter(|x| (1..=5).contains(x))
            .map(|x| x as u8)
            .ok_or("parameter `severity_min` must be 1 to 5")?,
        Some(Value::String(t)) => bicraft_bpa::severity_from_text(t)
            .ok_or("parameter `severity_min` must be 1-5, info, warning or error")?,
        Some(_) => return Err("parameter `severity_min` must be 1-5, info, warning or error".into()),
    };
    let max_findings = match p.get("max_findings") {
        None | Some(Value::Null) => bicraft_bpa::DEFAULT_MAX_FINDINGS,
        Some(v) => v
            .as_u64()
            .and_then(|x| usize::try_from(x).ok())
            .ok_or("parameter `max_findings` must be a non-negative integer")?,
    };
    let mut invalid = Vec::new();
    let mut rules: Vec<Rule> = Vec::new();
    for set in sets {
        let source = set.rules.first().map(|r| r.source.clone()).unwrap_or_default();
        for (i, why) in set.invalid {
            invalid.push(json!({"source": source, "index": i, "reason": why}));
        }
        rules.extend(set.rules);
    }
    let opts = Options {
        rule_ids,
        severity_min,
        max_findings,
        report_fields: s
            .report
            .as_ref()
            .map(|r| crate::usage::fields_used_by_report(m, r))
            .unwrap_or_default(),
    };
    let report_rules = opt_bool(p, "report_rules")?.unwrap_or(true);
    let model_rules = opt_bool(p, "model_rules")?.unwrap_or(true);
    let wanted = |id: &str| {
        opts.rule_ids
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|x| x.eq_ignore_ascii_case(id)))
    };
    let mut a = bicraft_bpa::analyze(m, &rules, &opts);
    let mut outcomes: Vec<Value> = a
        .rules
        .iter()
        .filter_map(|r| serde_json::to_value(r).ok())
        .collect();
    let mut findings: Vec<Value> = a
        .findings
        .iter()
        .filter_map(|f| serde_json::to_value(f).ok())
        .collect();
    // the report rules run with a report open (a model alone has no report references)
    if report_rules && let Some(report) = s.report.as_ref() {
        let found = crate::report_lint::findings(m, report);
        for r in crate::report_lint::RULES {
            if !wanted(r.id) || r.severity < opts.severity_min.clamp(1, 5) {
                continue;
            }
            let mine: Vec<&Value> = found
                .iter()
                .filter(|f| f.get("rule_id").and_then(Value::as_str) == Some(r.id))
                .collect();
            outcomes.push(json!({
                "rule_id": r.id,
                "rule_name": r.name,
                "category": crate::report_lint::CATEGORY,
                "severity": bicraft_bpa::severity_name(r.severity),
                "source": crate::report_lint::SOURCE,
                "status": "evaluated",
                "findings": mine.len(),
            }));
            for f in mine {
                if findings.len() < opts.max_findings {
                    findings.push(f.clone());
                } else {
                    a.findings_omitted = a.findings_omitted.saturating_add(1);
                }
            }
        }
    }
    // BIcraft's model and query rules (with a model), and its layout rules (with a report)
    let mut lint = crate::model_lint::Lint::default();
    let wants = |category: &str| {
        crate::model_lint::RULES
            .iter()
            .any(|r| r.category == category && wanted(r.id))
    };
    let model_side =
        model_rules && (wants(crate::model_lint::MODEL) || wants(crate::model_lint::POWER_QUERY));
    if model_side {
        lint = crate::model_lint::model_findings(s, m);
    }
    let layout_side = report_rules && s.report.is_some() && wants(crate::model_lint::LAYOUT);
    if layout_side && let Some(report) = s.report.as_ref() {
        let more = crate::model_lint::report_findings(report);
        lint.findings.extend(more.findings);
        lint.partial.extend(more.partial);
    }
    // the best-practice rule on relationship key types finds what MODEL_RELATIONSHIP_KEY_TYPES
    // finds: only one of them runs
    let key_types_done = outcomes.iter().any(|o| {
        o.get("rule_id").and_then(Value::as_str) == Some("RELATIONSHIP_COLUMNS_SAME_DATA_TYPE")
            && o.get("status").and_then(Value::as_str) == Some("evaluated")
    });
    for r in crate::model_lint::RULES {
        if key_types_done && r.id == crate::model_lint::KEY_TYPES {
            continue;
        }
        let runs = if r.category == crate::model_lint::LAYOUT {
            layout_side
        } else {
            model_side
        };
        if !runs || !wanted(r.id) || r.severity < opts.severity_min.clamp(1, 5) {
            continue;
        }
        let mine: Vec<&Value> = lint
            .findings
            .iter()
            .filter(|f| f.get("rule_id").and_then(Value::as_str) == Some(r.id))
            .collect();
        let partial = lint
            .partial
            .iter()
            .find(|(id, _)| *id == r.id)
            .map(|(_, why)| why);
        let mut outcome = json!({
            "rule_id": r.id,
            "rule_name": r.name,
            "category": r.category,
            "severity": bicraft_bpa::severity_name(r.severity),
            "source": crate::model_lint::SOURCE,
            "status": if partial.is_some() { "partial" } else { "evaluated" },
            "findings": mine.len(),
        });
        if let Some(why) = partial {
            outcome["reason"] = json!(why);
        }
        outcomes.push(outcome);
        for f in mine {
            if findings.len() < opts.max_findings {
                findings.push(f.clone());
            } else {
                a.findings_omitted = a.findings_omitted.saturating_add(1);
            }
        }
    }
    // a fix that changes a result says so beside it: no caller runs one unaware
    for f in &mut findings {
        if let Some(changes) = f.get("fix").and_then(crate::report_fix::fix_changes)
            && let Some(o) = f.as_object_mut()
        {
            o.insert("fix_changes".into(), json!(changes));
        }
    }
    let count = |status: &str| {
        outcomes
            .iter()
            .filter(|r| r.get("status").and_then(Value::as_str) == Some(status))
            .count()
    };
    let by_severity = |sev: &str| {
        findings
            .iter()
            .filter(|f| f.get("severity").and_then(Value::as_str) == Some(sev))
            .count()
    };
    let total = findings.len().saturating_add(a.findings_omitted);
    let severities = ["error", "warning", "info"].map(by_severity);
    if opt_bool(p, "by_rule")?.unwrap_or(false) {
        findings = by_rule(findings);
    }
    let mut out = json!({
        "summary": {
            "rules": outcomes.len(),
            "evaluated": count("evaluated"),
            "partial": count("partial"),
            "not_evaluated": count("not_evaluated"),
            "skipped": count("skipped"),
            "findings": total,
            "errors": severities[0],
            "warnings": severities[1],
            "info": severities[2],
        },
        "findings": findings,
        "findings_omitted": a.findings_omitted,
        "invalid_rules": invalid,
    });
    // a rule that ran and found nothing is an id: the list of all is longer than most findings
    let passed = |r: &Value| {
        r.get("status").and_then(Value::as_str) == Some("evaluated")
            && r.get("findings").and_then(Value::as_u64) == Some(0)
    };
    let (quiet, listed): (Vec<Value>, Vec<Value>) = if opt_bool(p, "all_rules")?.unwrap_or(false) {
        (Vec::new(), outcomes)
    } else {
        outcomes.into_iter().partition(passed)
    };
    let quiet: Vec<&Value> = quiet.iter().filter_map(|r| r.get("rule_id")).collect();
    let info = out.pointer("/summary/info").and_then(Value::as_u64).unwrap_or(0);
    if let Some(o) = out.as_object_mut() {
        o.insert("rules".into(), json!(listed));
        o.insert("rules_without_findings".into(), json!(quiet));
        if info > MANY_INFO {
            o.insert(
                "next".into(),
                json!(format!(
                    "severity_min: \"warning\" leaves the {info} info findings out"
                )),
            );
        }
    }
    Ok(out)
}
