//! Steps over a table of a real server give folded what they give over its rows, read whole first: for the connectors whose
//! servers hold no table of `folding.rs` (a search engine, a clinical repository). Included by their live tests.

use bicraft_data::SourceOptions;
use bicraft_data::m::folding::RequestLog;
use bicraft_data::m::load_m_with;

/// Each of `steps` is an expression over `T`, the table `table` (an M expression) gives. Some of them bring fewer rows from the
/// server than the table has.
pub fn steps_answer_as_over_the_rows(table: &str, options: &SourceOptions, steps: &[&str]) {
    let run = |t: &str, step: &str| {
        let log = RequestLog::default();
        let options = SourceOptions {
            requests: Some(log.clone()),
            ..options.clone()
        };
        let answer = match load_m_with(&format!("let T = {t} in {step}"), &options) {
            Ok(t) => format!("{t:?}"),
            Err(e) => format!("error: {e}"),
        };
        let queries = log.take().0.into_iter().filter(|r| r.kind == "query");
        (answer, queries.map(|r| r.rows).sum::<usize>())
    };
    let (mut fewer, mut failed) = (0, Vec::new());
    for step in steps {
        let ((folded, sent), (whole, all)) = (run(table, step), run(&format!("Table.Buffer({table})"), step));
        fewer += usize::from(sent < all);
        if folded != whole || whole.starts_with("error") {
            failed.push(format!("{step}\n  folded: {folded}\n  rows:   {whole}"));
        }
    }
    eprintln!("{fewer} of {} steps bring fewer rows", steps.len());
    assert!(failed.is_empty(), "{}", failed.join("\n\n"));
    assert!(fewer > 0, "nothing folds");
}
