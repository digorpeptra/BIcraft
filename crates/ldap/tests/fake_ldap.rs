//! The LDAP client and the Active Directory connector against the fake server
//! (`bicraft_ldap::fake`): LDAPS and StartTLS, the bind refused without TLS, paged searches,
//! the forest's domains, categories and objects, and credentials kept out of errors.

use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteRows, RemoteValue};
use bicraft_ldap::conn::{Conn, Target};
use bicraft_ldap::fake::{self, CHILD_NC, PERSON, ROOT_NC, Script};
use bicraft_ldap::message::{Filter, Limits, Scope, Search};
use bicraft_ldap::{ActiveDirectoryConnector, Credential, Password, Security, Settings};

const USER: &str = "CONTOSO\\reader";
const PASSWORD: &str = "fake-pw-31";

fn roots() -> Vec<Vec<u8>> {
    bicraft_ldap::tls::pem_certificates(fake::CA_PEM).unwrap()
}

fn tls() -> Arc<rustls::ClientConfig> {
    bicraft_data::wire::tls::Product {
        name: "Active Directory",
        env: "BICRAFT_ACTIVEDIRECTORY",
    }
    .config(&roots(), false)
    .unwrap()
}

fn connect(port: u16, security: Security) -> Result<Conn, bicraft_data::connect::ConnectError> {
    Conn::connect(&Target {
        host: "127.0.0.1",
        port,
        security,
        tls: tls(),
        connect_timeout: Duration::from_secs(10),
        command_timeout: Duration::from_secs(20),
        limits: Limits::default(),
    })
}

fn requests(l: &bicraft_data::wire::fake::Listener<fake::Seen>) -> Vec<String> {
    l.seen.lock().unwrap().requests.clone()
}

fn people() -> Search {
    Search {
        base: ROOT_NC.into(),
        scope: Scope::Subtree,
        filter: Filter::equal("objectCategory", PERSON),
        attributes: vec!["cn".into()],
    }
}

#[test]
fn a_paged_search_reads_every_page_over_ldaps() {
    let l = fake::start(Script::forest(USER, PASSWORD)).unwrap();
    let mut c = connect(l.port, Security::Ldaps).unwrap();
    assert!(c.is_tls());
    c.simple_bind(USER, &Password::new(PASSWORD)).unwrap();
    let mut names = Vec::new();
    let n = c
        .search(&people(), 500, 100, 1000, &mut |e| {
            names.push(e.text("cn").unwrap());
            Ok(())
        })
        .unwrap();
    c.unbind();
    // three people over two pages of two; the child domain's person is in another naming
    // context (a reference, skipped)
    assert_eq!(n, 3);
    assert_eq!(names, ["Ann Lee", "Bob", "Carol"]);
    let seen = requests(&l);
    let searches: Vec<&String> = seen.iter().filter(|r| r.starts_with("search")).collect();
    assert_eq!(
        searches,
        [
            &format!("search {ROOT_NC} sub from 0"),
            &format!("search {ROOT_NC} sub from 2")
        ]
    );
    assert!(seen.iter().all(|r| !r.starts_with("plain:")), "{seen:?}");
}

#[test]
fn searches_stop_at_their_caps() {
    let l = fake::start(Script::forest(USER, PASSWORD)).unwrap();
    let mut c = connect(l.port, Security::Ldaps).unwrap();
    c.simple_bind(USER, &Password::new(PASSWORD)).unwrap();
    let e = c.search(&people(), 500, 100, 2, &mut |_| Ok(())).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit);
    let mut c = connect(l.port, Security::Ldaps).unwrap();
    c.simple_bind(USER, &Password::new(PASSWORD)).unwrap();
    let e = c.search(&people(), 500, 1, 1000, &mut |_| Ok(())).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit);
}

#[test]
fn a_cookie_sent_twice_without_an_entry_is_an_error() {
    let mut script = Script::forest(USER, PASSWORD);
    script.page_max = 1;
    script.repeat_cookie = true;
    let l = fake::start(script).unwrap();
    let mut c = connect(l.port, Security::Ldaps).unwrap();
    c.simple_bind(USER, &Password::new(PASSWORD)).unwrap();
    let e = c.search(&people(), 500, 100, 1000, &mut |_| Ok(())).unwrap_err();
    assert!(e.message.contains("cookie twice"), "{}", e.message);
}

#[test]
fn one_cookie_for_every_page_reads_them_all() {
    let mut script = Script::forest(USER, PASSWORD);
    script.page_max = 1;
    script.one_cookie = true;
    let l = fake::start(script).unwrap();
    let mut c = connect(l.port, Security::Ldaps).unwrap();
    c.simple_bind(USER, &Password::new(PASSWORD)).unwrap();
    assert_eq!(c.search(&people(), 500, 100, 1000, &mut |_| Ok(())).unwrap(), 3);
}

#[test]
fn no_password_is_sent_without_tls() {
    let mut script = Script::forest(USER, PASSWORD);
    script.security = Security::Plain;
    let l = fake::start(script).unwrap();
    let mut c = connect(l.port, Security::Plain).unwrap();
    assert!(!c.is_tls());
    let e = c.simple_bind(USER, &Password::new(PASSWORD)).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported);
    assert!(e.message.contains("plain LDAP"), "{}", e.message);
    c.unbind();
    // the unbind has no answer, and nothing can follow it
    for _ in 0..3000 {
        if requests(&l).iter().any(|r| r.ends_with("unbind")) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    // the server saw the unbind and nothing else: no bind went out
    assert_eq!(requests(&l), ["plain: unbind"]);
}

#[test]
fn start_tls_secures_the_connection_before_the_bind() {
    let mut script = Script::forest(USER, PASSWORD);
    script.security = Security::StartTls;
    let l = fake::start(script).unwrap();
    let mut c = connect(l.port, Security::StartTls).unwrap();
    assert!(c.is_tls());
    c.simple_bind(USER, &Password::new(PASSWORD)).unwrap();
    let seen = requests(&l);
    assert_eq!(
        seen[..3],
        [
            "plain: starttls".to_string(),
            format!("bind {USER}"),
            "bind ok".into()
        ]
    );

    // a server that refuses StartTLS never gets the password
    let mut script = Script::forest(USER, PASSWORD);
    script.security = Security::StartTls;
    script.refuse_start_tls = true;
    let l = fake::start(script).unwrap();
    assert!(connect(l.port, Security::StartTls).is_err());
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(requests(&l), ["plain: starttls"]);
}

#[test]
fn a_refused_sign_in_names_neither_the_user_nor_the_password() {
    let l = fake::start(Script::forest(USER, PASSWORD)).unwrap();
    let mut c = connect(l.port, Security::Ldaps).unwrap();
    let e = c.simple_bind(USER, &Password::new("wrong-pw-77")).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert!(e.message.contains("invalidCredentials"), "{}", e.message);
    for secret in ["wrong-pw-77", "reader", PASSWORD] {
        assert!(!e.message.contains(secret), "{}", e.message);
    }
    // an empty password is an unauthenticated bind, refused before it is sent
    let mut c = connect(l.port, Security::Ldaps).unwrap();
    let e = c.simple_bind(USER, &Password::new("")).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    std::thread::sleep(Duration::from_millis(200));
    let binds = requests(&l)
        .iter()
        .filter(|r| r.starts_with(&format!("bind {USER}")))
        .count();
    assert_eq!(binds, 1, "{:?}", requests(&l));
}

fn connector(port: u16, password: &str) -> ActiveDirectoryConnector {
    let password = password.to_string();
    let settings = Settings {
        extra_roots: roots(),
        servers: vec![("emea.contoso.test".into(), format!("127.0.0.1:{port}"))],
        ..Settings::default()
    };
    ActiveDirectoryConnector::new(
        Arc::new(move |_: &str| {
            Ok(Credential {
                user: USER.into(),
                password: Password::new(&password),
            })
        }),
        settings,
    )
}

fn domains(
    c: &ActiveDirectoryConnector,
    port: u16,
) -> Result<RemoteRows, bicraft_data::connect::ConnectError> {
    let mut source = c
        .open(
            "ActiveDirectory.Domains",
            &[Arg::Text(format!("127.0.0.1:{port}"))],
        )
        .unwrap();
    assert!(source.root_is_table());
    source.fetch(&RemoteQuery::default(), 1000)
}

fn text(v: &RemoteValue) -> &str {
    match v {
        RemoteValue::Text(t) => t,
        other => panic!("{other:?}"),
    }
}

fn nested(v: &RemoteValue) -> RemoteRows {
    match v {
        RemoteValue::Rows(l) => l.0.rows(1000).unwrap(),
        other => panic!("{other:?}"),
    }
}

fn row<'a>(rows: &'a RemoteRows, name: &str) -> &'a [RemoteValue] {
    rows.rows.iter().find(|r| text(&r[0]) == name).unwrap()
}

#[test]
fn the_connector_lists_domains_categories_and_objects() {
    let l = fake::start(Script::forest(USER, PASSWORD)).unwrap();
    let c = connector(l.port, PASSWORD);
    let d = domains(&c, l.port).unwrap();
    let names: Vec<&str> = d.rows.iter().map(|r| text(&r[0])).collect();
    // the configuration, schema and application partitions are not domains
    assert_eq!(names, ["contoso.test", "emea.contoso.test"]);
    assert_eq!(text(&row(&d, "contoso.test")[2]), "Domain");

    let categories = nested(&row(&d, "contoso.test")[1]);
    let names: Vec<&str> = categories.rows.iter().map(|r| text(&r[0])).collect();
    // `user` objects are in the person category, which is listed once
    assert_eq!(names, ["computer", "group", "person"]);

    let people = nested(&row(&categories, "person")[1]);
    assert_eq!(
        people.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["distinguishedName", "objectClass", "Attributes"]
    );
    assert_eq!(people.rows.len(), 3);
    let ann = &people.rows[0];
    assert_eq!(text(&ann[0]), format!("CN=Ann Lee,CN=Users,{ROOT_NC}"));
    let RemoteValue::Record(attrs) = &ann[2] else {
        panic!("{ann:?}")
    };
    let attr = |n: &str| &attrs.iter().find(|(a, _)| a == n).unwrap().1;
    assert_eq!(attr("sAMAccountName"), &RemoteValue::Text("ann".into()));
    assert!(matches!(attr("memberOf"), RemoteValue::List(v) if v.len() == 2));
    assert!(matches!(attr("objectGUID"), RemoteValue::Binary(_)));

    // the child domain is read at its own server, its objects only
    let child = nested(&row(&d, "emea.contoso.test")[1]);
    let dora = nested(&row(&child, "person")[1]);
    assert_eq!(dora.rows.len(), 1);
    assert_eq!(text(&dora.rows[0][0]), format!("CN=Dora,CN=Users,{CHILD_NC}"));
    assert!(
        requests(&l)
            .iter()
            .any(|r| r == &format!("search {CHILD_NC} sub from 0"))
    );
}

#[test]
fn the_connector_keeps_credentials_out_of_its_errors() {
    let l = fake::start(Script::forest(USER, PASSWORD)).unwrap();
    let c = connector(l.port, "not-the-pw-5");
    let e = domains(&c, l.port).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert!(
        !e.message.contains("not-the-pw-5") && !e.message.contains("reader"),
        "{}",
        e.message
    );
    // a call without a domain is refused before any connection
    assert!(c.open("ActiveDirectory.Domains", &[]).is_err());
}
