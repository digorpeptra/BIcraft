//! What a reader and a frame are told besides their report (docs/dev/auth.md, "What a reader's snapshot
//! leaves out"; docs/dev/embedding.md,
//! "Security model"): nothing an editor has not saved, nothing other callers of the session did, no
//! text of a hidden filter or of a formula behind See records, and of the workspace's other reports
//! nothing in a frame.

use super::embed::{ask_token, embed_config, embed_view};
use super::*;

/// The server of [`embed_config`] with [`roles_shop`] saved: its address, the owner's token and the
/// card of `[Total]`.
fn shop_server(name: &str, t: &Tokens) -> (TempDir, HttpServer, String, String) {
    let ow = tokens::generate().unwrap();
    let dir = workspace(name);
    let server = start(&dir, embed_config(t, &ow, true));
    let card = roles_shop(server.addr(), &t.editor);
    (dir, server, ow, card)
}

/// A frame on `roles.pbip` with `roles`: its header and its view.
fn frame(a: SocketAddr, ow: &str, roles: &[&str]) -> (String, Page) {
    let r = ask_token(
        a,
        &bearer(ow),
        &json!({"file": "roles.pbip", "model_roles": roles}),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    let token = r.json()["token"].as_str().unwrap().to_string();
    (bearer(&token), embed_view(a, &token))
}

/// Query and script tabs an editor typed and has not saved are unsaved edits, though the model and
/// the report are clean.
#[test]
fn tabs_an_editor_has_not_saved_stay_with_the_editor() {
    let t = tokens();
    let (_dir, server, ow, _) = shop_server("told-tabs", &t);
    let a = server.addr();
    let tab = |text: &str| json!({"tabs": [{"name": "Scratch", "text": text}]});
    run(
        a,
        &t.editor,
        "dax.set_queries",
        tab("EVALUATE { \"saved-note\" }"),
    );
    run(a, &t.editor, "file.save", json!({}));
    let rd = bearer(&t.reader);
    let p = page(a, &rd);
    assert!(state(a, &rd, &p).to_string().contains("saved-note"));

    run(
        a,
        &t.editor,
        "dax.set_queries",
        tab("EVALUATE { \"draft-note\" }"),
    );
    run(a, &t.editor, "tmdl.set_scripts", tab("/// draft-note"));
    let (fauth, fp) = frame(a, &ow, &[]);
    for (who, view) in [(&rd, &p), (&fauth, &fp)] {
        let snap = state(a, who, view).to_string();
        assert!(!snap.contains("draft-note"), "{snap}");
    }
    for command in ["dax.queries", "tmdl.scripts"] {
        let v = run(a, &t.reader, command, json!({})).to_string();
        assert!(!v.contains("draft-note"), "{command}: {v}");
    }
    // the reader still reads the saved ones, the editor its own
    assert!(
        run(a, &t.reader, "dax.queries", json!({}))
            .to_string()
            .contains("saved-note")
    );
    assert!(
        run(a, &t.editor, "dax.queries", json!({}))
            .to_string()
            .contains("draft-note")
    );
}

/// The session a reader shares with the editors tells it nothing of their work, and stops none of
/// it: neither alone, nor as a step of a batch, nor in the list of commands.
#[test]
fn a_reader_is_not_told_what_the_sessions_editors_did() {
    let t = tokens();
    let (_dir, server, _, _) = shop_server("told-others", &t);
    let a = server.addr();
    run(
        a,
        &t.editor,
        "measure.add",
        json!({"table": "Sales", "name": "Layoffs", "expression": "1"}),
    );
    run(a, &t.editor, "edit.undo", json!({}));
    run(a, &t.editor, "file.save", json!({}));
    let ids = |token: &str| ok(a, token, "list_commands", json!({})).to_string();
    let (reader, editor) = (ids(&t.reader), ids(&t.editor));
    for command in ["edit.history", "recovery.list", "view.interactions"] {
        let alone = json!({"command": command, "params": {}});
        let r = call(a, &t.reader, "run_command", alone.clone());
        assert_eq!(r["isError"], true, "{command}: {r}");
        let r = call(a, &t.reader, "batch", json!({"commands": [alone]}));
        assert_eq!(r["isError"], true, "{command} in a batch: {r}");
        let named = format!("\"{command}\"");
        assert!(!reader.contains(&named) && editor.contains(&named), "{command}");
        run(a, &t.editor, command, json!({}));
    }
    // a step of a batch runs on the session, whose queries are everyone's
    let step = json!({"commands": [{"command": "dax.cancel"}]});
    assert_eq!(call(a, &t.reader, "batch", step.clone())["isError"], true);
    ok(a, &t.editor, "batch", step);
    assert!(reader.contains("\"dax.evaluate\""));
}

/// See records says how many filters it applied, not what they are: a filter card hidden from
/// readers keeps its condition, and a formula of the model its text.
#[test]
fn records_keep_the_text_of_hidden_filters_and_formulas() {
    let t = tokens();
    let (_dir, server, ow, card) = shop_server("told-records", &t);
    let a = server.addr();
    for (id, p) in [
        (
            "page.filter",
            json!({"page": "Main", "field": "Sales[Region]", "not_in": ["Zephyr-North"], "hidden": true}),
        ),
        (
            "tmdl.apply",
            json!({"script": "createOrReplace\n\tref table Sales\n\t\tmeasure Total = SUM(Sales[Amount])\n\t\t\tdetailRowsDefinition = SELECTCOLUMNS(FILTER(Sales, Sales[Region] <> \"formula-note\"), \"R\", Sales[Region])\n"}),
        ),
        ("file.save", json!({})),
    ] {
        run(a, &t.editor, id, p);
    }
    let ask = json!({"action": "records", "page": "Main", "visual": card});
    let ed = bearer(&t.editor);
    let whole = interact(a, &ed, &page(a, &ed), &ask);
    assert_eq!(whole.status, 200, "{}", whole.text());
    let whole = whole.json()["result"]["records"].clone();
    for text in ["Zephyr-North", "formula-note"] {
        assert!(whole.to_string().contains(text), "the editor reads it: {whole}");
    }
    let rd = bearer(&t.reader);
    let (fauth, fp) = frame(a, &ow, &["East"]);
    for (who, view, rows) in [(&rd, page(a, &rd), 4), (&fauth, fp, 2)] {
        let r = interact(a, who, &view, &ask);
        assert_eq!(r.status, 200, "{}", r.text());
        for text in ["Zephyr-North", "formula-note"] {
            assert!(!r.text().contains(text), "{text}: {}", r.text());
        }
        let records = &r.json()["result"]["records"];
        assert_eq!(records["rows"].as_array().map(Vec::len), Some(rows), "{records}");
        // the app says that filters applied from this list's length
        assert_eq!(
            records["filters"].as_array().map(Vec::len),
            whole["filters"].as_array().map(Vec::len)
        );
    }
}

/// A frame's token opens one file: its reader is neither told of the workspace's other reports nor
/// able to ask about them, while a signed-in reader still drills through to one.
#[test]
fn a_frame_reaches_no_other_report() {
    let t = tokens();
    let (dir, server, ow, _) = shop_server("told-cross", &t);
    let a = server.addr();
    // another report whose page takes drillthroughs from any report
    run(
        a,
        &t.editor,
        "page.set_type",
        json!({"page": "Main", "type": "drillthrough", "fields": ["Sales[Region]"], "cross_report": true}),
    );
    run(
        a,
        &t.editor,
        "page.rename",
        json!({"page": "Main", "display_name": "Payroll"}),
    );
    run(a, &t.editor, "file.save_as", json!({"path": "hr.pbip"}));
    std::fs::write(dir.path().join("a").join("notes.txt"), "x").unwrap();
    run(a, &t.editor, "file.open", json!({"path": "roles.pbip"}));
    run(
        a,
        &t.editor,
        "report.settings",
        json!({"cross_report_drillthrough": true}),
    );
    let chart = run(
        a,
        &t.editor,
        "visual.add",
        json!({"page": "Main", "visual_type": "clusteredColumnChart", "x": 0, "y": 0, "width": 300,
               "height": 200, "fields": [{"role": "Category", "field": "Sales[Region]"},
                                         {"role": "Y", "field": "[Total]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    run(a, &t.editor, "file.save", json!({}));

    let rd = bearer(&t.reader);
    let p = page(a, &rd);
    let target = state(a, &rd, &p).to_string();
    assert!(
        target.contains("hr.pbip") && target.contains("Payroll"),
        "{target}"
    );
    let drill = |report: &str| {
        json!({"action": "drillthrough", "page": "Main", "visual": chart, "report": report,
               "point": [{"c": 0, "v": "East"}], "target": "Payroll"})
    };
    let r = interact(a, &rd, &p, &drill("hr.pbip"));
    assert_eq!(r.status, 200, "{}", r.text());

    let (auth, fp) = frame(a, &ow, &[]);
    let snap = state(a, &auth, &fp).to_string();
    assert!(!snap.contains("hr.pbip") && !snap.contains("Payroll"), "{snap}");
    // the same refusal whether the file exists or not
    let answers: Vec<(u16, String)> = ["hr.pbip", "notes.txt", "none.pbip"]
        .iter()
        .map(|f| {
            let r = interact(a, &auth, &fp, &drill(f));
            (r.status, r.text())
        })
        .collect();
    assert!(
        answers.iter().all(|x| x.0 == 403 && *x == answers[0]),
        "{answers:?}"
    );
    let apply = json!({"action": "drillthrough_apply", "target": "Main", "values": []});
    assert_eq!(interact(a, &auth, &fp, &apply).status, 403);
}

/// Under model roles a reader names the file it reads, and nothing else its data could come from.
#[test]
fn a_reader_under_model_roles_reads_a_file_with_its_own_data_only() {
    let t = tokens();
    let (rme, rg) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let dir = workspace("told-other-data");
    let server = start(&dir, roles_config(&t, &rme, &rg));
    let a = server.addr();
    roles_shop(a, &t.editor);
    std::fs::write(dir.path().join("a").join("other.abf"), b"x").unwrap();
    ok(a, &t.reader, "open_file", json!({"path": "roles.pbip"}));
    for extra in [
        json!({"path": "roles.pbip", "cache_abf": "other.abf"}),
        json!({"path": "roles.pbip", "data_root": "."}),
    ] {
        let r = call(a, &t.reader, "open_file", extra.clone());
        assert_eq!(r["isError"], true, "{r}");
        assert!(r.to_string().contains("model roles"), "{r}");
        let mut body = extra.clone();
        let file = body.as_object_mut().unwrap().remove("path").unwrap();
        body["file"] = file;
        let r = request(
            a,
            "POST",
            "/w/a/view/api/session",
            &format!("{}Content-Type: application/json\r\n", bearer(&t.reader)),
            body.to_string().as_bytes(),
        );
        assert_eq!(r.status, 403, "{}", r.text());
    }
    let q = json!({"query": "EVALUATE ROW(\"v\", [Total])", "cache_abf": "other.abf"});
    let r = call(a, &t.reader, "evaluate_dax_query", q);
    assert_eq!(r["isError"], true, "{r}");
    assert!(r.to_string().contains("model roles"), "{r}");
    assert_eq!(measure(a, &t.reader, "Total"), 150.0);
}
