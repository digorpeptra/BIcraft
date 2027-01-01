//! The part of `cargo xtask deploy controller-smoke` on who sees what: a reader held to a model role and a
//! report embedded in another site, both through the controller's gateway (docs/dev/kubernetes.md, "The gateway").
//!
//! Role: test role session

use std::time::Duration;

use serde_json::{Value, json};

use super::client::{self, Endpoint};
use super::controller_smoke::{Cluster, IDLE_SECS, step, wait_until};

/// The Secret of the embed tokens' key, and the site that may frame the reports.
pub(super) const EMBED_SECRET: &str = "embed";
pub(super) const SITE: &str = "https://portal.example.com";
const WORKSPACE: &str = "roles";
const FILE: &str = "roles.pbip";

/// The API tokens of the workspace's people.
pub(super) struct People<'a> {
    pub(super) owner: &'a str,
    pub(super) editor: &'a str,
    pub(super) reader: &'a str,
    pub(super) other: &'a str,
}

pub(super) fn readers(c: &Cluster<'_>, at: &Endpoint, who: &People<'_>) -> Result<(), String> {
    let ep = |token: &str| Endpoint {
        token: token.to_owned(),
        workspace: WORKSPACE.into(),
        ..at.clone()
    };
    let (owner, editor, reader) = (ep(who.owner), ep(who.editor), ep(who.reader));
    let object = json!({"apiVersion": "bicraft.dev/v1alpha1", "kind": "BicraftWorkspace",
        "metadata": {"name": WORKSPACE}, "spec": {"grants": ["token:agent"], "idleTimeoutSeconds": IDLE_SECS,
            "readers": [{"subject": "token:viewer", "modelRoles": ["East"]}],
            "volume": {"reclaimPolicy": "Delete"}}});
    let scratch = bicraft_env::scratch::Scratch::new("roles-workspace").map_err(|e| e.to_string())?;
    let file = scratch.path().join("workspace.json");
    std::fs::write(&file, object.to_string()).map_err(|e| e.to_string())?;
    (c.k)(&["apply", "-f", &file.to_string_lossy()])?;
    wait_until(Duration::from_secs(30), "the workspace of roles", || {
        (c.k_quiet)(&["get", "deploy", "bws-roles", "-o", "name"]).filter(|s| !s.is_empty())
    })?;

    // the editor makes a report of two regions, and a role for each
    let sales = r#"#table({"Region", "Amount"}, {{"East", 100}, {"East", 50}, {"West", 5}})"#;
    let run = |id: &str, p: Value| client::run_ok(&editor, id, p);
    run("model.new", json!({"name": "Roles"}))?;
    run(
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
    )?;
    for (name, ty) in [("Region", "string"), ("Amount", "double")] {
        run(
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        )?;
    }
    run(
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    )?;
    for role in ["East", "West"] {
        run("role.add", json!({"name": role}))?;
        run(
            "role.set_filter",
            json!({"role": role, "table": "Sales", "filter_expression": format!("[Region] = \"{role}\"")}),
        )?;
    }
    run("report.new", json!({}))?;
    run("page.add", json!({"display_name": "Main"}))?;
    let card = run(
        "visual.add",
        json!({"page": "Main", "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
               "fields": [{"role": "Values", "field": "[Total]"}]}),
    )?;
    let card = card.get("visual").and_then(Value::as_str).unwrap_or_default();
    run("file.save_as", json!({"path": FILE}))?;

    let total = |ep: &Endpoint| -> Result<Option<f64>, String> {
        let page = client::view_page(ep, &[], true)?;
        Ok(client::view_value(ep, &[], true, &page, card)?.0.as_f64())
    };
    let seen = (total(&editor)?, total(&reader)?);
    if seen != (Some(155.0), Some(150.0)) {
        return Err(format!(
            "the editor and the reader held to East read {seen:?}, not 155 and 150"
        ));
    }
    step("a reader held to a model role reads its rows alone through the gateway: 150 of 155");

    // the report in another site: the page for its origin, the token made by an owner alone
    let view = |p: &str| format!("/w/{WORKSPACE}/view/{p}");
    let ask = |ep: &Endpoint, path: &str, body: Value| {
        let kind = [("Content-Type", "application/json")];
        client::request(ep, "POST", &view(path), &kind, body.to_string().as_bytes(), true)
    };
    let page = client::request(&reader, "GET", &view("embed/"), &[], b"", false)?;
    let policy = page
        .header("content-security-policy")
        .unwrap_or_default()
        .to_owned();
    if page.status != 200 || !policy.contains(&format!("frame-ancestors {SITE}")) {
        return Err(format!("the embed page: HTTP {} {policy}", page.status));
    }
    let wanted = json!({"file": FILE, "model_roles": ["West"], "ttl_secs": 600});
    let refused =
        [&editor, &reader, &ep(who.other)].map(|ep| ask(ep, "embed-token", wanted.clone()).map(|r| r.status));
    for r in refused {
        let status = r?;
        if !matches!(status, 403 | 404) {
            return Err(format!(
                "somebody who is no owner asked for an embed token: HTTP {status}"
            ));
        }
    }
    let made = ask(&owner, "embed-token", wanted)?;
    if made.status != 200 {
        return Err(format!(
            "embed-token as an owner: HTTP {} {}",
            made.status,
            made.text()
        ));
    }
    let made: Value =
        serde_json::from_slice(&made.body).map_err(|_| format!("embed-token: {}", made.text()))?;
    let field = |k: &str| made.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    let frame = ep(&field("token"));
    let open = |frame: &Endpoint| -> Result<Option<f64>, String> {
        let r = ask(frame, "api/session", json!({}))?;
        if r.status != 200 {
            return Err(format!("the frame's view: HTTP {} {}", r.status, r.text()));
        }
        let v: Value = serde_json::from_slice(&r.body).map_err(|e| e.to_string())?;
        let page = client::Page::of(&v).ok_or("the frame's view has no id")?;
        Ok(client::view_value(frame, &[], true, &page, card)?.0.as_f64())
    };
    let west = open(&frame)?;
    if west != Some(5.0) {
        return Err(format!("the frame held to West reads {west:?}, not 5"));
    }
    step(
        "the embed page may be framed by its site alone, and its token, made by an owner alone, reads its role's rows: 5",
    );

    // asleep: the page alone wakes nothing, its token does
    let asleep = || (c.k_quiet)(&["get", "deploy", "bws-roles", "-o", "jsonpath={.status.replicas}"]);
    wait_until(
        Duration::from_secs(IDLE_SECS + 120),
        "the idle stop of roles",
        || asleep().filter(|r| r.is_empty() || r == "0"),
    )?;
    let waiting = client::request(&reader, "GET", &view("embed/"), &[], b"", false)?;
    std::thread::sleep(Duration::from_secs(4));
    if waiting.status != 200 || !asleep().is_some_and(|r| r.is_empty() || r == "0") {
        return Err(format!(
            "the embed page woke the workspace: HTTP {}",
            waiting.status
        ));
    }
    let west = open(&frame)?;
    if west != Some(5.0) {
        return Err(format!(
            "the frame of a workspace that slept reads {west:?}, not 5"
        ));
    }
    // ended by an owner, it stays so once the workspace has slept again
    let r = ask(&owner, "embed-revoke", json!({"id": field("id")}))?;
    if r.status != 200 || open(&frame).is_ok() {
        return Err(format!(
            "an embed token revoked: HTTP {}, and still good",
            r.status
        ));
    }
    (c.k)(&["delete", "pod", "-l", "app.kubernetes.io/instance=bws-roles"])?;
    if open(&frame).is_ok() {
        return Err("a revoked embed token is good again after its pod's restart".into());
    }
    step("the embed page wakes nothing, its token wakes the workspace; revoked, it stays so in another pod");
    (c.k)(&["delete", "bws", WORKSPACE])?;
    Ok(())
}
