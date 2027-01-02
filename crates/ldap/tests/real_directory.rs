//! Checks against a real directory (Samba as the domain controller of `corp.test`), only when
//! `BICRAFT_ACTIVEDIRECTORY_TEST_SERVER` (`host:port`), `BICRAFT_ACTIVEDIRECTORY_USER` and
//! `BICRAFT_ACTIVEDIRECTORY_PASSWORD` are set, with the connector's own variables for the
//! certificate and StartTLS (`oracles/real-servers/samba.sh`, which also makes the people and the
//! groups; docs/formats/active-directory.md).

use std::sync::Arc;

use bicraft_data::connect::{Arg, Connector, RemoteQuery, RemoteRows, RemoteValue};
use bicraft_ldap::{
    ActiveDirectoryConnector, Credential, FUNCTION, PASSWORD_ENV, Password, Settings, USER_ENV,
};

/// The people `samba.sh` adds, `person0001` and on, all members of the group `everyone-here`.
const PEOPLE: usize = 1700;

fn text(v: &RemoteValue) -> &str {
    match v {
        RemoteValue::Text(t) => t,
        other => panic!("not text: {other:?}"),
    }
}

/// The table in `Data` of the row named `name`.
fn nested(rows: &RemoteRows, name: &str) -> RemoteRows {
    let row = rows
        .rows
        .iter()
        .find(|r| text(&r[0]) == name)
        .unwrap_or_else(|| panic!("no {name}"));
    match &row[1] {
        RemoteValue::Rows(l) => l.0.rows(100_000).unwrap(),
        other => panic!("not a table: {other:?}"),
    }
}

fn attribute<'r>(row: &'r [RemoteValue], name: &str) -> Option<&'r RemoteValue> {
    let RemoteValue::Record(fields) = &row[2] else {
        panic!("not a record")
    };
    fields.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

#[test]
fn the_people_and_groups_of_a_real_directory_are_read() {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_ACTIVEDIRECTORY_TEST_SERVER"),
        var(USER_ENV),
        var(PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_ACTIVEDIRECTORY_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return;
    };
    let credential = move |_: &str| {
        Ok(Credential {
            user: user.clone(),
            password: Password::new(&password),
        })
    };
    let c = ActiveDirectoryConnector::new(Arc::new(credential), Settings::from_env().unwrap());
    let mut source = c.open(FUNCTION, &[Arg::Text(server)]).unwrap();
    let domains = source.fetch(&RemoteQuery::default(), 1000).unwrap();
    let names: Vec<&str> = domains.rows.iter().map(|r| text(&r[0])).collect();
    assert_eq!(names, ["corp.test"]);
    let categories = nested(&domains, "corp.test");
    for wanted in ["person", "group", "organizationalUnit", "computer"] {
        assert!(
            categories.rows.iter().any(|r| text(&r[0]) == wanted),
            "no {wanted}"
        );
    }
    // four pages of 500
    let people = nested(&categories, "person");
    let ours: Vec<_> = people
        .rows
        .iter()
        .filter(|r| text(&r[0]).starts_with("CN=person"))
        .collect();
    assert_eq!(ours.len(), PEOPLE);
    let first = ours
        .iter()
        .find(|r| text(&r[0]).starts_with("CN=person0001"))
        .unwrap();
    eprintln!("{first:?}");
    assert!(
        matches!(&first[1], RemoteValue::List(l) if l.len() == 4),
        "{:?}",
        first[1]
    );
    assert_eq!(attribute(first, "description").map(text), Some("Zoë, n° 1"));
    for binary in ["objectSid", "objectGUID"] {
        assert!(
            matches!(attribute(first, binary), Some(RemoteValue::Binary(_))),
            "{binary}"
        );
    }
    let groups = nested(&categories, "group");
    let all = groups
        .rows
        .iter()
        .find(|r| text(&r[0]).starts_with("CN=everyone-here"))
        .unwrap();
    // more members than a server gives of one attribute at a time
    match attribute(all, "member") {
        Some(RemoteValue::List(l)) => assert_eq!(l.len(), PEOPLE),
        other => panic!("member: {other:?} in {:?}", all[2]),
    }
}
