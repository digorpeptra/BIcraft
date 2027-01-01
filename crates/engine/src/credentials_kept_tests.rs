use serde_json::json;

use super::*;

struct Two;

impl KeptBy for Two {
    type Held = String;
    const NAME: &'static str = "TwoCredentials";
    const SOURCES: &'static str = "doors";
    const MOST: usize = 2;

    fn key(source: &str) -> String {
        source.trim().to_ascii_lowercase()
    }
}

#[test]
fn a_store_keeps_one_credential_a_source_and_no_more_sources_than_it_may() {
    let kept = Kept::<Two>::default();
    let same = kept.clone();
    kept.set("Front", "a".into()).unwrap();
    kept.set("back", "b".into()).unwrap();
    // one more is refused, and a new credential of a source it has is not
    let e = kept.set("side", "c".into()).unwrap_err();
    assert!(e.contains("2 doors"), "{e}");
    kept.set(" FRONT ", "hunter2".into()).unwrap();
    assert_eq!(same.get("front").as_deref(), Some("hunter2"));
    assert_eq!(same.sources(), ["back", "front"]);
    let shown = format!("{same:?}");
    assert!(shown.contains("2 doors") && !shown.contains("hunter2"), "{shown}");
    // what is forgotten makes room
    assert!(same.clear("Back") && !same.clear("back"));
    kept.set("side", "c".into()).unwrap();
}

#[test]
fn a_user_name_and_a_password_are_checked_in_the_unit_their_server_counts() {
    let takes = |user, password, in_header| UserAndPassword {
        product: "A",
        user_is: "user name",
        user,
        password,
        required: false,
        in_header,
    };
    let p = json!({"user": "éé", "password": "pässé\t"});
    // two letters are four bytes
    assert!(takes(Most::Chars(2), Most::Chars(6), false).read(&p).is_ok());
    assert!(takes(Most::Bytes(3), Most::Chars(6), false).read(&p).is_err());
    assert!(takes(Most::Chars(2), Most::Bytes(6), false).read(&p).is_err());
    // a tab cannot travel in a header
    let e = takes(Most::Chars(2), Most::Chars(6), true).read(&p).unwrap_err();
    assert!(e.contains("control") && !e.contains("pässé"), "{e}");
    // no password: asked for where the server takes none empty
    let p = json!({"user": "u"});
    let mut t = takes(Most::Chars(2), Most::Chars(6), false);
    assert_eq!(t.read(&p), Ok(("u", "")));
    t.required = true;
    assert!(t.read(&p).is_err());
}
