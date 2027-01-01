//! What the sources of one question ask a server between them (`bicraft_data::told`), the same for every connector that
//! shares what the server said: included by the tests of each.

use bicraft_data::connect::{RemoteQuery, Source};
use bicraft_data::told::Told;

/// Each source `open` gives has a connector of its own, which the password (or the token) of its second argument, right or
/// wrong, signs in. The columns and the rows of `table` are read by several: those of one question describe the table once,
/// the next question again, and another account asks for itself. `asked` counts what the server was sent.
pub fn a_question_describes_a_table_once(
    open: &dyn Fn(Option<Told>, bool) -> Box<dyn Source>,
    table: &[&str],
    asked: &dyn Fn() -> usize,
) {
    let path: Vec<String> = table.iter().map(|s| s.to_string()).collect();
    let q = RemoteQuery {
        table: path.clone(),
        ..RemoteQuery::default()
    };
    let read = |told: Option<&Told>, right: bool| {
        let mut source = open(told.cloned(), right);
        let columns = source.columns(&path)?;
        // (told as text: NaN is not equal to itself)
        source.fetch(&q, 1000).map(|r| format!("{columns:?} {r:?}"))
    };
    let want = read(None, true).unwrap();
    let sent = |told: Option<&Told>| {
        let before = asked();
        assert_eq!(read(told, true).unwrap(), want);
        asked() - before
    };
    let alone = sent(None);
    let (question, next) = (Told::default(), Told::default());
    assert_eq!(sent(Some(&question)), alone);
    assert_eq!(sent(Some(&question)), 1, "the rows alone, of {alone}");
    assert_eq!(sent(Some(&next)), alone);
    assert!(read(Some(&question), false).is_err(), "signed in by nobody");
}
