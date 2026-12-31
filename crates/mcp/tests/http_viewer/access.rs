//! What a caller held to one report or to model roles reads through the viewer's routes beyond
//! its own view (docs/server/auth.md, "Model roles"; docs/server/embedding.md, "Security model"): the texts of
//! the model that hold rows or name other tenants, and what other callers of the same session did.

use super::*;
use bicraft_auth::embed::{self, EmbedKey, EmbedRequest};

const SECRET: &[u8] = b"the access tests' embed secret, long enough to sign";
/// A value of the rows the East role does not keep.
const OTHER: &str = "Zephyr-West";

/// [`roles_config`] with embed tokens on.
fn access_config(t: &Tokens) -> HttpConfig {
    let mut c = AuthConfig::default();
    let entries: Vec<Value> = [("ed", &t.editor), ("re", &t.reader), ("rw", &t.reader2)]
        .iter()
        .map(|(name, token)| entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]))
        .collect();
    c.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    c.merge_json(
        &json!({"acl": [
            {"subject": "token:ed", "workspaces": ["a"], "access": "editor"},
            {"subject": "token:re", "workspaces": ["a"], "access": "reader", "model_roles": ["East"]},
            {"subject": "token:rw", "workspaces": ["a"], "access": "reader"},
        ]}),
        std::path::Path::new("."),
    )
    .unwrap();
    c.embed_key = Some(EmbedKey::new(SECRET).unwrap());
    HttpConfig {
        auth: Some(Arc::new(Authenticator::new(c).unwrap())),
        ..HttpConfig::default()
    }
}

/// The header and the document view of an embed token on `roles.pbip` with `roles`.
fn frame(a: SocketAddr, roles: &[&str]) -> (String, Page) {
    let r = EmbedRequest {
        workspace: "a".into(),
        file: "roles.pbip".into(),
        roles: roles.iter().map(|r| r.to_string()).collect(),
        user: None,
        custom_data: None,
        exports: Default::default(),
        lang: None,
        ttl_secs: 600,
    };
    let token = embed::issue(&EmbedKey::new(SECRET).unwrap(), &r).unwrap().token;
    let auth = bearer(&token);
    let j = session(a, &auth).json();
    let page = Page {
        vid: j["view"].as_str().unwrap().to_string(),
        token: j["token"].as_str().unwrap().to_string(),
    };
    (auth, page)
}

/// [`roles_shop`] whose model holds rows of the other region in its texts: a staging query, the
/// table's own query, a calculated table's literal rows and a group column's members.
fn texts_shop(a: SocketAddr, ed: &str) {
    roles_shop(a, ed);
    let rows = format!(r##"#table({{"Region", "Amount"}}, {{{{"{OTHER}", 7}}}})"##);
    for (id, p) in [
        ("expression.add", json!({"name": "Staging", "expression": rows})),
        (
            "table.add",
            json!({"name": "Typed", "partition": {"source_type": "m", "expression": rows}}),
        ),
        (
            "column.add",
            json!({"table": "Typed", "name": "Region", "data_type": "string"}),
        ),
        (
            "table.add",
            json!({"name": "Listed", "partition": {"source_type": "calculated",
                   "expression": format!("DATATABLE(\"Region\", STRING, {{{{\"{OTHER}\"}}}})")}}),
        ),
        (
            "column.group",
            json!({"table": "Sales", "column": "Region", "name": "Zones",
                   "groups": [{"name": "Z", "values": [OTHER]}]}),
        ),
        ("file.save", json!({})),
    ] {
        run(a, ed, id, p);
    }
}

#[test]
fn model_texts_holding_rows_stay_with_who_may_read_every_row() {
    let t = tokens();
    let dir = workspace("viewer-access-texts");
    let server = start(&dir, access_config(&t));
    let a = server.addr();
    texts_shop(a, &t.editor);

    let (auth, p) = frame(a, &["East"]);
    let text = state(a, &auth, &p).to_string();
    assert!(!text.contains(OTHER), "a frame held to East: {text}");
    let east = bearer(&t.reader);
    let text = state(a, &east, &page(a, &east)).to_string();
    assert!(!text.contains(OTHER), "a reader held to East: {text}");
    // the names stay: the reader's lists are those of the model it reads
    assert!(text.contains("Staging") && text.contains("Zones"), "{text}");
    for f in ["PARTITIONS", "COLUMNS", "VIEW.COLUMNS", "VIEW.TABLES"] {
        let q = json!({"query": format!("EVALUATE INFO.{f}()")});
        let r = call_as(a, &east, "evaluate_dax_query", q).to_string();
        assert!(!r.contains(OTHER), "INFO.{f}: {r}");
        assert!(r.contains("Zones") || r.contains("Typed"), "INFO.{f}: {r}");
    }

    // an editor still reads them
    let ed = bearer(&t.editor);
    assert!(state(a, &ed, &page(a, &ed)).to_string().contains(OTHER));
}

#[test]
fn a_frame_gets_its_report_and_no_text_of_the_model() {
    let t = tokens();
    let dir = workspace("viewer-access-frame");
    let server = start(&dir, access_config(&t));
    let a = server.addr();
    texts_shop(a, &t.editor);
    let query = json!({"tabs": [{"name": "Scratch", "text": "EVALUATE { \"scratch-note\" }"}]});
    run(a, &t.editor, "dax.set_queries", query);
    run(a, &t.editor, "file.save", json!({}));

    // without roles the frame shows every row of its report, and still nothing of how it is made
    let (auth, p) = frame(a, &[]);
    let snap = state(a, &auth, &p);
    let text = snap.to_string();
    for leak in [OTHER, "scratch-note", "USERPRINCIPALNAME", "SUM(Sales[Amount])"] {
        assert!(!text.contains(leak), "{leak} in a frame's snapshot: {text}");
    }
    let (_, columns, measures) = model_names(&snap, "Sales");
    assert!(columns.contains(&"Region".to_string()), "{columns:?}");
    assert_eq!(measures, ["Total"]);
}

#[test]
fn a_readers_snapshot_tells_nothing_of_other_callers() {
    let t = tokens();
    let dir = workspace("viewer-access-others");
    let server = start(&dir, access_config(&t));
    let a = server.addr();
    roles_shop(a, &t.editor);
    let (auth, p) = frame(a, &["East"]);
    let east = bearer(&t.reader);
    let pe = page(a, &east);
    let every = bearer(&t.reader2);
    let pr = page(a, &every);
    // views with their data: the next snapshots are the kept ones
    for (who, view) in [(&auth, &p), (&east, &pe), (&every, &pr)] {
        for _ in 0..3 {
            state(a, who, view);
        }
    }
    // another caller of the same session makes an error that names what it asked about
    let q = json!({"query": format!("EVALUATE ROW(\"x\", [{OTHER}])")});
    let r = call_as(a, &bearer(&t.editor), "evaluate_dax_query", q);
    assert_eq!(r["isError"], true, "{r}");
    for (who, view) in [(&auth, &p), (&east, &pe), (&every, &pr)] {
        let snap = state(a, who, view);
        assert!(!snap.to_string().contains(OTHER), "{}", snap["last_command"]);
        assert_eq!(snap["last_command"], Value::Null);
        // nor a page drawn afresh
        let r = interact(a, who, view, &json!({"action": "reset"}));
        assert_eq!(r.status, 200, "{}", r.text());
        assert_eq!(state(a, who, view)["last_command"], Value::Null);
    }
}

#[test]
fn a_filter_hidden_from_readers_keeps_its_values_from_them() {
    let t = tokens();
    let dir = workspace("viewer-access-hidden-filter");
    let server = start(&dir, access_config(&t));
    let a = server.addr();
    roles_shop(a, &t.editor);
    for (id, p) in [
        (
            "page.filter",
            json!({"page": "Main", "field": "Sales[Region]", "not_in": [OTHER], "hidden": true}),
        ),
        (
            "page.filter",
            json!({"page": "Main", "field": "Sales[Email]", "not_in": ["nobody"]}),
        ),
        ("file.save", json!({})),
    ] {
        run(a, &t.editor, id, p);
    }
    let every = bearer(&t.reader2);
    let (auth, p) = frame(a, &[]);
    for (who, view) in [(&auth, p), (&every, page(a, &every))] {
        let snap = state(a, who, &view);
        assert!(!snap.to_string().contains(OTHER), "{snap}");
        // the card itself stays, said to be hidden, and the other one whole
        let cards = snap["report"]["pages"].to_string();
        assert!(
            cards.contains("Sales[Region]") && cards.contains("nobody"),
            "{cards}"
        );
        // nor does the answer to a change of the other card on that page
        let change = json!({"action": "filter", "page": "Main", "field": "Sales[Email]", "not_in": ["x"]});
        let r = interact(a, who, &view, &change);
        assert_eq!(r.status, 200, "{}", r.text());
        assert!(!r.text().contains(OTHER), "{}", r.text());
    }
    let ed = bearer(&t.editor);
    assert!(state(a, &ed, &page(a, &ed)).to_string().contains(OTHER));
}
