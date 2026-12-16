//! Active Directory (G21, G58) through `Session::execute`, against the scripted LDAP server of
//! `bicraft-ldap` (feature `fake-server`): the user name and password kept in memory only and
//! out of every answer and error, the Navigator's domains and categories and the M it writes, a
//! category's objects previewed and loaded with `allow_connectors: ["activedirectory"]`, privacy
//! levels and Data source settings keyed by the domain, and the refusals (Windows sign-in, no
//! credentials, the connector not allowed).

use serde_json::{Value, json};

use bicraft_engine::{ActiveDirectorySettings, Session};
use bicraft_ldap::fake::{self, Script};

const USER: &str = "reader@contoso.test";
/// The fake server's password: a test value, no secret.
const PASSWORD: &str = "engine-fake-pw-8";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A session that trusts the fake server's CA and reaches the child domain at the same server.
fn session(port: u16) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Directory"}));
    s.activedirectory_settings = Some(ActiveDirectorySettings {
        extra_roots: bicraft_ldap::tls::pem_certificates(fake::CA_PEM).unwrap(),
        servers: vec![("emea.contoso.test".into(), format!("127.0.0.1:{port}"))],
        ..ActiveDirectorySettings::default()
    });
    s
}

fn requests(l: &bicraft_data::wire::fake::Listener<fake::Seen>) -> Vec<String> {
    l.seen.lock().unwrap().requests.clone()
}

#[test]
fn domains_and_categories_from_navigator_to_load() {
    let srv = fake::start(Script::forest(USER, PASSWORD)).unwrap();
    let domain = format!("127.0.0.1:{}", srv.port);
    let mut s = session(srv.port);
    let browse = json!({"kind": "activedirectory", "domain": domain});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    assert!(requests(&srv).is_empty());

    // the current user's Windows sign-in is refused with its reason
    let e = s
        .execute(
            "source.credentials",
            &json!({"kind": "activedirectory", "domain": domain, "authentication": "windows"}),
        )
        .unwrap_err();
    assert!(e.contains("Kerberos or NTLM"), "{e}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "activedirectory", "domain": domain, "user": USER, "password": PASSWORD}),
    );
    assert_eq!(
        (c["stored"].as_bool(), c["authentication"].as_str()),
        (Some(true), Some("alternate"))
    );
    assert!(!c.to_string().contains(PASSWORD), "{c}");
    assert!(!format!("{:?}", s.activedirectory_credentials).contains(PASSWORD));

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["activedirectory"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(
        names,
        [
            "contoso.test.computer",
            "contoso.test.group",
            "contoso.test.person",
            "emea.contoso.test.computer",
            "emea.contoso.test.group",
            "emea.contoso.test.person",
        ],
        "{nav}"
    );
    let m = items[2]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!("ActiveDirectory.Domains(\"{domain}\")")),
        "{m}"
    );
    assert!(m.contains("{[Name=\"person\"]}[Data]"), "{m}");

    // the objects' records expanded into columns, as the editor's expand step writes them
    let expanded = m.replace(
        "\nin\n    person",
        ",\n    Expanded = Table.ExpandRecordColumn(person, \"Attributes\", {\"sAMAccountName\"})\nin\n    Expanded",
    );
    assert_ne!(expanded, m, "{m}");
    let p = |c: &str| json!({"expression": expanded, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("cosmosdb")).is_err());
    let preview = run(&mut s, "query.preview", p("activedirectory"));
    let accounts: Vec<&Value> = preview["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r[2])
        .collect();
    assert_eq!(
        accounts,
        [&json!("ann"), &json!("bob"), &json!("carol")],
        "{preview}"
    );
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "People", "m": expanded}], "allow_connectors": ["activedirectory"]}),
    );
    let folding = run(&mut s, "query.folding", json!({"name": "People"}));
    assert_eq!(folding["connectors"], json!(["activedirectory"]));
    // the password went out inside TLS only, and never into the server's notes
    let seen = requests(&srv);
    assert!(
        seen.iter()
            .all(|r| !r.starts_with("plain:") && !r.contains(PASSWORD)),
        "{seen:?}"
    );

    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "activedirectory", "source": domain, "level": "organizational"}),
    );
    assert_eq!(level["kind"], "activedirectory", "{level}");
    let settings = run(&mut s, "source.settings", json!({}));
    let found: Vec<&Value> = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "activedirectory")
        .collect();
    let [source] = found.as_slice() else {
        panic!("{settings}")
    };
    assert_eq!(source["credential"], "alternate", "{source}");
    assert_eq!(source["privacy"], "organizational", "{source}");
    assert_eq!(
        source["functions"],
        json!(["ActiveDirectory.Domains"]),
        "{source}"
    );
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "activedirectory", "domain": domain, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(s.activedirectory_credentials.get(&domain).is_none());
}

#[test]
fn a_wrong_password_and_refusals_keep_credentials_out_of_errors() {
    let srv = fake::start(Script::forest(USER, PASSWORD)).unwrap();
    let domain = format!("127.0.0.1:{}", srv.port);
    let mut s = session(srv.port);
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "activedirectory", "domain": domain, "user": USER, "password": "wrong-pw-41"}),
    );
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "activedirectory", "domain": domain}),
        )
        .unwrap_err();
    assert!(e.contains("invalidCredentials"), "{e}");
    assert!(!e.contains("wrong-pw-41") && !e.contains(USER), "{e}");
    for bad in [
        json!({"kind": "activedirectory", "domain": domain, "user": USER}),
        json!({"kind": "activedirectory", "domain": domain, "user": "", "password": "x"}),
        json!({"kind": "activedirectory", "user": USER, "password": "secret-77"}),
        json!({"kind": "activedirectory", "domain": "a b", "user": USER, "password": "secret-77"}),
    ] {
        let e = s.execute("source.credentials", &bad).unwrap_err();
        assert!(!e.contains("secret-77"), "{e}");
    }
    assert!(
        s.execute("source.navigate", &json!({"kind": "sqlserver", "domain": domain}))
            .is_err()
    );
    // without the connector allowed, the query is refused before any request
    let before = requests(&srv).len();
    let e = s
        .execute(
            "query.preview",
            &json!({"expression": format!("ActiveDirectory.Domains(\"{domain}\")")}),
        )
        .unwrap_err();
    assert!(e.contains("ActiveDirectory.Domains"), "{e}");
    assert_eq!(requests(&srv).len(), before);
}
