//! Makes a style sheet smaller: its comments go (those that state a licence stay) and each run of
//! spaces and line ends becomes one space, or none beside a brace or a semicolon. Strings and
//! `url(…)` are copied as they are, by the token rules of CSS Syntax Level 3 §4.
//!
//! Role: compress text

/// `css` without what a browser does not read.
pub fn minify_css(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    // a space was passed, and is written only if what follows needs it
    let mut space = false;
    // the last token is a brace or a semicolon: no space is needed after it
    let mut ended = true;
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_whitespace() {
            space = true;
            rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
            continue;
        }
        if let Some(body) = rest.strip_prefix("/*") {
            let (text, after) = body.split_once("*/").unwrap_or((body, ""));
            if crate::states_licence(text) {
                if space && !ended {
                    out.push(' ');
                }
                out.push_str(&format!("/*{text}*/"));
                (space, ended) = (false, false);
            } else if !space && !after.starts_with(|c: char| c.is_ascii_whitespace()) {
                // it stands between two tokens that would otherwise run into one
                let glued =
                    |c: char| c.is_ascii_alphanumeric() || !c.is_ascii() || "-_#.@%\\+*/(".contains(c);
                if out.ends_with(glued) && after.starts_with(glued) {
                    out.push_str("/**/");
                }
            }
            rest = after;
            continue;
        }
        let ends = matches!(c, '{' | '}' | ';');
        if space && !ended && !ends {
            out.push(' ');
        }
        (space, ended) = (false, ends);
        let len = if c == '"' || c == '\'' {
            string_len(rest, c)
        } else if rest.get(..4).is_some_and(|u| u.eq_ignore_ascii_case("url(")) {
            url_len(rest)
        } else if c == '\\' {
            // an escape: the character after it is text
            1 + rest.chars().nth(1).map_or(0, char::len_utf8)
        } else {
            c.len_utf8()
        };
        let (token, after) = rest.split_at_checked(len).unwrap_or((rest, ""));
        out.push_str(token);
        rest = after;
    }
    out
}

/// The length of the string that starts `text`, its quotes included.
fn string_len(text: &str, quote: char) -> usize {
    let mut escaped = false;
    for (i, c) in text.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == quote || c == '\n' {
            return i.saturating_add(c.len_utf8());
        }
    }
    text.len()
}

/// The length of the `url(…)` that starts `text`.
fn url_len(text: &str) -> usize {
    let inner = text.get(4..).unwrap_or_default();
    let start = inner.trim_start_matches(|c: char| c.is_ascii_whitespace());
    // a quoted address is a string: the text goes on from it as usual
    if start.starts_with(['"', '\'']) {
        return 4;
    }
    let mut escaped = false;
    for (i, c) in text.char_indices().skip(4) {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if c == ')' {
            return i.saturating_add(1);
        }
    }
    text.len()
}
