//! The last words of a command that fails, the same in the app, on the command line and over MCP: the
//! system's errors in words (`bicraft_env::files::plain`), and a fault of BIcraft's own said as one, with
//! what became of the document and what to do.
//!
//! Role: describe error

/// How a fault of BIcraft's own starts.
const FAULT: &str = "internal error in `";

/// A fault of BIcraft's own in what a page shows, told in the visual's place.
pub(crate) const FAULT_IN_VIEW: &str = "internal error while computing this: a fault of BIcraft, not of your \
    report; if it comes back after a refresh, report it with what File \u{203a} About, Copy diagnostics gives";

/// The error `e` of command `id` as its caller reads it.
pub(crate) fn said(id: &str, e: String) -> String {
    let e = match bicraft_env::files::plain(&e) {
        std::borrow::Cow::Borrowed(_) => e,
        std::borrow::Cow::Owned(plain) => plain,
    };
    // an error starts with the file it is about: here, no name was given
    let e = match e.strip_prefix(": ") {
        Some(rest) => format!("the path given is empty: {rest}"),
        None => e,
    };
    if let Some(e) = unknown_parameter(id, &e) {
        return e;
    }
    let own = ["internal error: ", "internal: ", "internal check failed: "];
    let what = own.iter().find_map(|p| e.strip_prefix(p));
    // (not any text that starts so: a file or an object may be called `internal…`)
    if what.is_none() && !e.starts_with("internal error") || e.starts_with(FAULT) {
        return e;
    }
    fault(id, what.unwrap_or_default())
}

/// The commands whose parameters depend on another one (`kind`, `action`): their message lists those
/// that go together.
fn by_kind(id: &str) -> bool {
    id.starts_with("source.") || id == "view.interact"
}

/// [`crate::params::allow`]'s refusal of a parameter of command `id`, with the closest one, and with
/// those the command takes apart from the others (`sort_by_column` of `column.set`).
fn unknown_parameter(id: &str, e: &str) -> Option<String> {
    let (name, list) = e
        .strip_prefix("unknown parameter `")?
        .split_once("` (expected: ")?;
    let mut names: Vec<&str> = list
        .strip_suffix(')')?
        .split(", ")
        .filter(|n| *n != "none")
        .collect();
    if !by_kind(id) {
        for p in crate::find_command(id)?.form {
            if !names.contains(&p.name) {
                names.push(p.name);
            }
        }
    }
    let near = bicraft_visuals::suggest(name, names.iter().copied())
        .map(|n| format!("; did you mean `{n}`?"))
        .unwrap_or_default();
    let names = if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    };
    Some(format!(
        "unknown parameter {}{near} (expected: {names})",
        crate::not_found::quoted(name)
    ))
}

/// `file`, which `e` is about, could not be opened; the file is named once. `what`: what it is.
pub(crate) fn not_opened(what: &str, file: &str, e: &str) -> String {
    match e.strip_prefix(file) {
        Some(rest) if !file.is_empty() => format!("cannot open {what}{file}{rest}"),
        _ => format!("cannot open {what}{file}: {e}"),
    }
}

/// BIcraft's own fault in command `id`; `what`: what is known of it.
pub(crate) fn fault(id: &str, what: &str) -> String {
    let what = if what.is_empty() {
        String::new()
    } else {
        format!(" ({what})")
    };
    format!(
        "{FAULT}{id}`{what}: a fault of BIcraft, not of your file; the open document is as it was before, so \
         save it, then report this with what `about.diagnostics` gives (in the app: File \u{203a} About, Copy \
         diagnostics)"
    )
}

#[cfg(test)]
mod tests {
    use super::said;

    #[test]
    fn an_unknown_parameter_is_told_with_the_closest_one() {
        let refused = |id: &str, p: serde_json::Value| crate::Session::new().execute(id, &p).unwrap_err();
        let e = refused("column.set", serde_json::json!({"sort_by_colum": "Rank"}));
        assert!(e.contains("did you mean `sort_by_column`?"), "{e}");
        let e = refused("about.diagnostics", serde_json::json!({"x": 1}));
        assert!(e.ends_with("(expected: none)"), "{e}");
    }

    #[test]
    fn a_fault_of_our_own_says_so_once() {
        for e in [
            "internal: page index out of range",
            "internal error: lost",
            "internal error",
        ] {
            let once = said("page.add", e.into());
            assert!(
                once.contains("`page.add`") && once.contains("about.diagnostics"),
                "{once}"
            );
            assert_eq!(said("batch", once.clone()), once);
        }
        assert_eq!(said("page.add", "no page named `x`".into()), "no page named `x`");
        assert!(said("file.open", ": expected a .pbix".into()).starts_with("the path given is empty"));
        // a file or an object may be called so
        for named in ["internal.pbix: no such file", "internal sales is not a table"] {
            assert_eq!(said("file.open", named.into()), named);
        }
        let twice = super::not_opened("the source ", "a.pbix", "a.pbix: it is damaged");
        assert_eq!(twice.matches("a.pbix").count(), 1, "{twice}");
    }
}
