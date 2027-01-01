//! Fuzz smoke test: mutated LDAP messages (answers the client reads and requests the test server
//! reads) must give `Err` or a message, never a panic, a hang or an unbounded allocation, and
//! every entry read must convert to a row. Mirrors the `ldap_messages` cargo-fuzz target
//! (docs/dev/checks.md, "The smoke tests").

use bicraft_ldap::message::{self, Entry, Filter, LdapResult, Limits, Paging, Scope, Search};

/// The readers over one input (shared logic with the fuzz target).
fn exercise(data: &[u8]) {
    let limits = Limits {
        max_message: 1 << 20,
        max_attributes: 1000,
        max_values: 10_000,
    };
    let _ = bicraft_ldap::ber::element_len(data, limits.max_message);
    if let Ok((_, message::Response::Entry(e))) = message::read_response(data, &limits) {
        let _ = bicraft_ldap::entry_row(e);
    }
    let _ = message::read_request(data, &limits);
}

fn seeds() -> Vec<Vec<u8>> {
    let entry = Entry {
        dn: "CN=Ann,CN=Users,DC=contoso,DC=test".into(),
        attributes: vec![
            ("objectClass".into(), vec![b"top".to_vec(), b"user".to_vec()]),
            ("objectGUID".into(), vec![vec![0, 0xFF, 0x41]]),
            ("cn".into(), vec![b"Ann".to_vec()]),
        ],
    };
    let search = Search {
        base: "DC=contoso,DC=test".into(),
        scope: Scope::Subtree,
        filter: Filter::And(vec![
            Filter::equal(
                "objectCategory",
                "CN=Person,CN=Schema,CN=Configuration,DC=contoso,DC=test",
            ),
            Filter::Not(Box::new(Filter::Present("isDeleted".into()))),
        ]),
        attributes: vec!["cn".into()],
    };
    let paging = Paging {
        size: 500,
        cookie: b"12".to_vec(),
    };
    vec![
        message::entry_response(2, &entry),
        message::done_response(2, &LdapResult::success(), Some(&paging)),
        message::bind_response(1, &LdapResult::error(49, "refused")),
        message::reference_response(2, "ldap://dc.contoso.test/DC=emea,DC=contoso,DC=test"),
        message::extended_response(
            0,
            &LdapResult::error(52, "bye"),
            Some(message::NOTICE_OF_DISCONNECTION),
        ),
        message::bind_request(1, "CONTOSO\\ann", b"pw"),
        message::search_request(3, &search, Some(&paging)),
        message::start_tls_request(1),
        message::unbind_request(4),
    ]
}

#[test]
fn ldap_messages() {
    let seeds = seeds();
    let limits = Limits::default();
    assert!(matches!(
        message::read_response(&seeds[0], &limits),
        Ok((2, message::Response::Entry(_)))
    ));
    assert!(message::read_request(&seeds[6], &limits).is_ok());
    let dict: &[&[u8]] = &[
        b"\x30\x84\x7f\xff\xff\xff",
        b"\x30\x80",
        b"\x02\x09\x01\x02\x03\x04\x05\x06\x07\x08\x09",
        b"\x64\x82\xff\xff",
        b"\xa2\x03\xa2\x01\x87",
        b"\xa0\x00",
        b"\x31\x00",
        b"\x04\x00",
        b"\x1f\x1f",
        b"1.2.840.113556.1.4.319",
    ];
    smoke::run("ldap_messages", &seeds, dict, 50000, exercise);
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
