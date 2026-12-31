//! The data privacy firewall through `Session::execute` (G46): the user's privacy levels, kept by
//! the session (`source.privacy`), the per-file option (`source.firewall`), and queries combining two
//! in-process test HTTP servers (`bicraft-webdata`'s `fake-server`; never the internet) at each
//! pair of levels. A refused request never reaches its server: the servers' request logs are
//! checked.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;
use bicraft_webdata::fake::{self, FakeHttp};

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s
}

/// The server's origin: its privacy level covers every URL below it.
fn origin(srv: &FakeHttp) -> String {
    srv.url("/")
}

/// A name read from `from`, sent to `to` in a URL built by the step `Got`.
fn combining(from: &FakeHttp, to: &FakeHttp) -> String {
    format!(
        "let Rows = Json.Document(Web.Contents(\"{}\")), Key = Rows{{0}}[name], \
         Got = Web.Contents(\"{}?who=\" & Key) in #table({{\"n\"}}, {{{{Binary.Length(Got)}}}})",
        from.url("/data.json"),
        to.url("/data.csv")
    )
}

fn preview(s: &mut Session, m: &str) -> Result<Value, String> {
    s.execute(
        "query.preview",
        &json!({"expression": m, "allow_connectors": ["web", "odata"]}),
    )
}

/// Whether `srv` was sent the private name.
fn leaked(srv: &FakeHttp) -> bool {
    srv.seen().iter().any(|r| r.decoded().contains("Ann"))
}

fn set_level(s: &mut Session, srv: &FakeHttp, level: Option<&str>) {
    let p = match level {
        Some(l) => json!({"source": origin(srv), "level": l}),
        None => json!({"source": origin(srv), "clear": true}),
    };
    run(s, "source.privacy", p);
}

const LEVELS: [Option<&str>; 5] = [
    None,
    Some("none"),
    Some("public"),
    Some("organizational"),
    Some("private"),
];

/// Learn's rules; a source without a level sends its data nowhere else
/// (docs/formats/data-sources.md). The steps of one query are one partition: two sources with a level each must let data
/// go both ways.
fn allowed(from: Option<&str>, to: Option<&str>) -> bool {
    if one_partition(from, to) {
        return from == to && from != Some("private");
    }
    match from {
        None => false,
        Some("none") | Some("public") => true,
        Some("organizational") => matches!(to, Some("organizational" | "private")),
        _ => false,
    }
}

/// Whether both have a level that says who may have their data.
fn one_partition(from: Option<&str>, to: Option<&str>) -> bool {
    [from, to].iter().all(|l| !matches!(l, None | Some("none")))
}

#[test]
fn each_pair_of_levels_is_allowed_or_refused_and_refused_requests_are_never_sent() {
    for from in LEVELS {
        for to in LEVELS {
            let a = fake::start_shop().unwrap();
            let b = fake::start_shop().unwrap();
            let mut s = session();
            set_level(&mut s, &a, from);
            set_level(&mut s, &b, to);
            let r = preview(&mut s, &combining(&a, &b));
            if allowed(from, to) {
                let v = r.unwrap_or_else(|e| panic!("{from:?} -> {to:?}: {e}"));
                assert_eq!(v["rows"], json!([[23]]), "{from:?} -> {to:?}: {v}");
                assert!(leaked(&b), "{from:?} -> {to:?}: the request was sent");
            } else {
                let e = r.expect_err("refused");
                let why = if from.is_none() {
                    "(step 'Got') combines data sources, and information about data privacy is required"
                } else if one_partition(from, to) {
                    "(step 'Got') is accessing data sources that have privacy levels which cannot be used together"
                } else {
                    "(step 'Got') references other queries or steps"
                };
                assert!(
                    e.contains("Formula.Firewall") && e.contains(why),
                    "{from:?} -> {to:?}: {e}"
                );
                assert!(
                    !leaked(&b),
                    "{from:?} -> {to:?}: a refused request reached the server"
                );
            }
        }
    }
}

#[test]
fn ignoring_the_levels_is_a_per_file_option_the_user_confirms() {
    let a = fake::start_shop().unwrap();
    let b = fake::start_shop().unwrap();
    let mut s = session();
    let v = run(&mut s, "source.settings", json!({}));
    assert_eq!(v["firewall"], true, "the firewall always runs");
    set_level(&mut s, &a, Some("private"));
    set_level(&mut s, &b, Some("public"));
    assert!(preview(&mut s, &combining(&a, &b)).is_err());
    assert!(!leaked(&b));

    let r = run(&mut s, "source.firewall", json!({"ignore_privacy_levels": true}));
    assert_eq!(r["firewall"], false, "{r}");
    preview(&mut s, &combining(&a, &b)).unwrap();
    assert!(
        leaked(&b),
        "with the levels ignored the value goes to the public server"
    );
    let snap = s.snapshot();
    assert_eq!(snap["model"]["ignore_privacy_levels"], true);
    assert_eq!(snap["model"]["ignore_privacy_levels_confirmed"], true);

    // the option is a model edit, undone in one step; the levels are the user's, not undone
    run(&mut s, "edit.undo", json!({}));
    let v = run(&mut s, "source.settings", json!({}));
    assert_eq!(
        (v["firewall"].clone(), v["ignore_privacy_levels"].clone()),
        (json!(true), json!(false))
    );
    let levels = v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| !x["privacy"].is_null())
        .count();
    assert_eq!(levels, 2, "{v}");
    run(&mut s, "edit.redo", json!({}));

    // the option is saved with the project; the levels are not
    let dir = TempDir::new("engine-privacy-pbip");
    let path = dir.join("shop.pbip");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path}));
    let v = run(&mut again, "source.settings", json!({}));
    assert_eq!(v["file_ignores_privacy_levels"], true, "{v}");
    assert_eq!(v["ignore_privacy_levels"], false, "not confirmed yet: {v}");
    assert!(
        v["note"].as_str().is_some_and(|n| n.contains("source.firewall")),
        "{v}"
    );
    assert!(
        v["sources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["privacy"].is_null()),
        "{v}"
    );
    assert!(preview(&mut again, &combining(&a, &b)).is_err());
    // opening a file forgets a confirmation given for another one
    run(&mut s, "file.open", json!({"path": path}));
    assert!(preview(&mut s, &combining(&a, &b)).is_err());
}

#[test]
fn a_private_value_is_not_folded_into_a_public_feed() {
    let a = fake::start_shop().unwrap();
    let b = fake::start_shop().unwrap();
    let m = format!(
        "let Rows = Json.Document(Web.Contents(\"{}\")), Key = Rows{{1}}[id] + 2, \
         Feed = OData.Feed(\"{}\"), Products = Feed{{[Name = \"Products\", Signature = \"table\"]}}[Data], \
         Picked = Table.SelectRows(Products, each [ID] = Key) in Table.SelectColumns(Picked, {{\"Name\"}})",
        a.url("/data.json"),
        b.url("/odata/")
    );
    let filtered = |srv: &FakeHttp| {
        srv.seen()
            .iter()
            .any(|r| r.decoded().contains("$filter") && r.decoded().contains("ID eq 4"))
    };
    let mut s = session();
    // levels that allow it: the filter is folded into the feed's request
    set_level(&mut s, &a, Some("organizational"));
    set_level(&mut s, &b, Some("organizational"));
    let v = preview(&mut s, &m).unwrap();
    assert_eq!(v["rows"], json!([["Tofu"]]), "{v}");
    assert!(filtered(&b), "{:?}", b.seen());
    // a private source's value never reaches the public feed
    let b2 = fake::start_shop().unwrap();
    let m2 = m.replace(&b.url("/odata/"), &b2.url("/odata/"));
    set_level(&mut s, &a, Some("private"));
    set_level(&mut s, &b2, Some("public"));
    let e = preview(&mut s, &m2).unwrap_err();
    assert!(e.contains("Formula.Firewall"), "{e}");
    assert!(!filtered(&b2), "{:?}", b2.seen());
}

/// Puts the model annotation earlier versions kept the levels in, marking `servers` public.
fn levels_in_file(s: &mut Session, servers: &[&FakeHttp]) {
    let items: Vec<Value> = servers
        .iter()
        .map(|srv| json!({"kind": "web", "source": origin(srv), "level": "public"}))
        .collect();
    let m = s.model.as_mut().unwrap();
    m.annotations.push(bicraft_model::Annotation {
        name: "BIcraft_PrivacyLevels".into(),
        value: Value::Array(items).to_string(),
    });
}

#[test]
fn levels_written_in_a_file_do_not_apply() {
    let a = fake::start_shop().unwrap();
    let b = fake::start_shop().unwrap();
    let mut s = session();
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "web", "url": origin(&a), "authentication": "basic", "user": "u", "password": "p"}),
    );
    levels_in_file(&mut s, &[&a, &b]);
    let e = preview(&mut s, &combining(&a, &b)).expect_err("refused");
    assert!(e.contains("Formula.Firewall"), "{e}");
    assert!(!leaked(&b), "a refused request reached the server");
    let v = run(&mut s, "source.settings", json!({}));
    assert!(
        v["sources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["privacy"].is_null()),
        "{v}"
    );
}

#[test]
fn sources_without_a_level_are_not_combined_and_the_error_names_them() {
    let a = fake::start_shop().unwrap();
    let b = fake::start_shop().unwrap();
    let mut s = session();
    let e = preview(&mut s, &combining(&a, &b)).expect_err("refused");
    assert!(e.contains("Formula.Firewall"), "{e}");
    let name = |srv: &FakeHttp| origin(srv).trim_end_matches('/').to_string();
    assert!(e.contains(&name(&a)), "names the source read: {e}");
    assert!(e.contains("source.privacy"), "says how to set a level: {e}");
    assert!(!leaked(&b));
    // once the user sets both levels, the combination follows them
    set_level(&mut s, &a, Some("public"));
    set_level(&mut s, &b, Some("public"));
    preview(&mut s, &combining(&a, &b)).unwrap();
    assert!(leaked(&b));
}

#[test]
fn a_files_option_to_ignore_the_levels_needs_the_users_confirmation() {
    let a = fake::start_shop().unwrap();
    let b = fake::start_shop().unwrap();
    let mut s = session();
    set_level(&mut s, &a, Some("private"));
    set_level(&mut s, &b, Some("public"));
    s.model
        .as_mut()
        .unwrap()
        .extra
        .insert("dataAccessOptions".into(), json!({"fastCombine": true}));
    let v = run(&mut s, "source.settings", json!({}));
    assert_eq!(v["firewall"], true, "{v}");
    assert_eq!(v["file_ignores_privacy_levels"], true, "{v}");
    assert_eq!(v["ignore_privacy_levels"], false, "not confirmed: {v}");
    assert!(preview(&mut s, &combining(&a, &b)).is_err());
    assert!(!leaked(&b));
    run(&mut s, "source.firewall", json!({"ignore_privacy_levels": true}));
    let v = run(&mut s, "source.settings", json!({}));
    assert_eq!(v["firewall"], false, "{v}");
    preview(&mut s, &combining(&a, &b)).unwrap();
    assert!(leaked(&b), "confirmed: the levels are ignored");
}
