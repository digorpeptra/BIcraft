//! The engine's messages told in the command line's words: its parameters as options, and the
//! closest table, measure, column or page to a name the file does not have.
//! Role: convert error text (cli)

use bicraft_engine::Session;
use bicraft_visuals::suggest;

use crate::cli_args::options;
use crate::cli_spec::Sub;

/// `text` with the parameters it tells to pass named as `sub`'s options (`pass "overwrite": true`
/// becomes ``pass `--overwrite` ``). `run` passes parameters as they are and keeps their names.
pub(crate) fn in_options(sub: &Sub, text: &str) -> String {
    let mut text = text.to_string();
    if sub.name == "run" {
        return text;
    }
    for option in options(sub).iter().map(|o| o.name()) {
        let key = option.trim_start_matches('-').replace('-', "_");
        for pass in ["pass ", "Pass "] {
            for form in [
                format!("`{key}: true`"),
                format!("\"{key}\": true"),
                format!("{key}: true"),
                format!("`{key}`"),
            ] {
                text = text.replace(&format!("{pass}{form}"), &format!("{pass}`{option}`"));
            }
        }
        if let Some(rest) = text.strip_prefix(&format!("`{key}` ")) {
            text = format!("`{option}` {rest}");
        }
        // a name of several words is the parameter's; `table` alone may be the model's
        if key.contains('_') {
            text = text.replace(&format!("unknown {key} `"), &format!("unknown {option} `"));
            text = text.replace(&format!("parameter `{key}`"), &format!("`{option}`"));
        }
    }
    text
}

/// `error` with the name of `session`'s model or report closest to `word`, when the error is
/// about `word`.
pub(crate) fn closest_name(session: &Session, word: &str, error: String) -> String {
    let quoted = error.contains(&format!("`{word}`")) || error.contains(&format!("'{word}'"));
    if !quoted || error.contains("did you mean") {
        return error;
    }
    let mut names: Vec<String> = Vec::new();
    for t in session.model.iter().flat_map(|m| &m.tables) {
        names.push(t.name.clone());
        names.extend(
            t.measures
                .iter()
                .flat_map(|m| [m.name.clone(), format!("[{}]", m.name)]),
        );
        names.extend(t.columns.iter().map(|c| format!("{}[{}]", t.name, c.name)));
    }
    for p in session.report.iter().flat_map(|r| &r.pages) {
        names.push(p.display_name.clone());
    }
    match suggest(word, names.iter().map(String::as_str)) {
        Some(s) if s != word => format!("{error}; did you mean `{s}`?"),
        _ => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli_spec::SUBS;

    #[test]
    fn parameters_are_named_as_options() {
        let sub = |n: &str| SUBS.iter().find(|s| s.name == n).unwrap();
        for (name, text, expected) in [
            (
                "convert",
                "x exists; pass \"overwrite\": true to",
                "x exists; pass `--overwrite` to",
            ),
            (
                "convert",
                "Pass `empty_tables: true` to write",
                "Pass `--empty-tables` to write",
            ),
            (
                "convert",
                "unknown report_format `x`",
                "unknown --report-format `x`",
            ),
            ("dax-query", "`as_of` must be a date", "`--as-of` must be a date"),
            ("validate-dax", "unknown table `table`", "unknown table `table`"),
            ("run", "pass `file`", "pass `file`"),
        ] {
            assert_eq!(in_options(sub(name), text), expected, "{name}");
        }
    }
}
