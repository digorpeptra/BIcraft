//! The language BIcraft's words are written in for each reader of a server (docs/server/server-mode.md, "The
//! reader's language"): the host site's (the embed token's, or the page address's), else what the reader
//! chose in the page, else the browser's, else the server's (`--lang`), else English.
//!
//! Role: resolve locale (server)

use bicraft_engine::UiLanguage;
use bicraft_http::Head;

/// The header the page says its reader's language in, on every request: the address's or the one chosen
/// in the page.
pub(super) const HEADER: &str = "X-Bicraft-Language";
/// The page address's query parameter.
const QUERY: &str = "lang";
/// Entries of an `Accept-Language` header read at most.
const MAX_ENTRIES: usize = 32;

/// The language `tag` asks for; English for one that is not a language tag.
fn asked(tag: &str) -> UiLanguage {
    UiLanguage::parse(tag).map(with_country).unwrap_or_default()
}

/// `language` with the country its culture has by default when the tag gives none (`fr` is `fr-FR`):
/// `USERCULTURE()` has both.
fn with_country(language: UiLanguage) -> UiLanguage {
    if language.tag().contains('-') {
        return language;
    }
    let culture = bicraft_locale::Locale::get(language.tag()).name;
    let same = culture.split('-').next() == Some(language.tag());
    match UiLanguage::parse(culture) {
        Ok(full) if same => full,
        _ => language,
    }
}

/// The language an `Accept-Language` header prefers: the first BIcraft has the phrases of, else, on a
/// server without a language of its own (`server`), the first named, whose words are then in English.
fn preferred(header: &str, server: bool) -> Option<UiLanguage> {
    let mut wanted: Vec<(f32, UiLanguage)> = header
        .split(',')
        .take(MAX_ENTRIES)
        .filter_map(|item| {
            let mut parts = item.split(';');
            let language = UiLanguage::parse(parts.next()?).ok()?;
            let q = parts
                .find_map(|p| p.trim().strip_prefix("q="))
                .map_or(Some(1.0), |q| q.trim().parse::<f32>().ok())?;
            (q > 0.0).then_some((q, language))
        })
        .collect();
    // (stable: equal ones stay as the browser wrote them)
    wanted.sort_by(|a, b| b.0.total_cmp(&a.0));
    let known = wanted.iter().position(|(_, l)| l.not_translated().is_none());
    let at = known.or_else(|| (!server && !wanted.is_empty()).then_some(0))?;
    wanted.into_iter().nth(at).map(|(_, l)| with_country(l))
}

/// The browser's language ([`preferred`]).
fn of_browser(head: &Head, server: bool) -> Option<UiLanguage> {
    head.header("accept-language").and_then(|h| preferred(h, server))
}

/// The language of the answer to a request of the viewer: `token`, the embed token's; else the page's
/// ([`HEADER`]); else the browser's. `None`: nobody says, the session's, which is the server's unless
/// its editor changed it.
pub(super) fn of_request(
    head: &Head,
    token: Option<&str>,
    server: Option<&UiLanguage>,
) -> Option<UiLanguage> {
    match token.or_else(|| head.header(HEADER)) {
        Some(tag) => Some(asked(tag)),
        None => of_browser(head, server.is_some()),
    }
}

/// The language the page of a command's caller says ([`HEADER`]): an agent says none.
pub(super) fn of_page(head: &Head) -> Option<UiLanguage> {
    head.header(HEADER).map(asked)
}

/// The language a page opens in, and whether its address gives it: that one goes before what the
/// reader chose on an earlier visit.
pub(super) fn of_address(head: &Head, server: Option<&UiLanguage>) -> (Option<UiLanguage>, bool) {
    match head.query_param(QUERY) {
        Some(tag) => (Some(asked(tag)), true),
        None => {
            let browser = of_browser(head, server.is_some());
            (browser.or_else(|| server.cloned()), false)
        }
    }
}

/// `path` with the language its request's address gives, for a redirection to keep it.
pub(super) fn kept_in(path: &str, head: &Head) -> String {
    match head.query_param(QUERY) {
        Some(tag) => format!("{path}?{QUERY}={}", asked(tag).tag()),
        None => path.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(header: &str, server: bool) -> Option<String> {
        preferred(header, server).map(|l| l.tag().to_string())
    }

    #[test]
    fn a_browser_gets_the_first_of_its_languages_with_phrases() {
        assert_eq!(tag("fr-CA,fr;q=0.9,en;q=0.8", false).as_deref(), Some("fr-CA"));
        assert_eq!(tag("en;q=0.2, ja;q=0.9", false).as_deref(), Some("ja-JP"));
        assert_eq!(tag("sv-SE, fr;q=0.5, en;q=0.4", false).as_deref(), Some("fr-FR"));
        assert_eq!(tag("de;q=0, es", false).as_deref(), Some("es-ES"));
        // none: the server's language when it has one, else its own tag, whose words are English
        assert_eq!(tag("sv-SE", true), None);
        assert_eq!(tag("sv-SE", false).as_deref(), Some("sv-SE"));
        assert_eq!(tag("*", false), None);
    }

    #[test]
    fn hostile_languages_are_english_or_nothing() {
        let long = "fr,".repeat(100_000);
        for bad in [
            "",
            ";;;",
            ",,,",
            "fr;q=NaN",
            "fr;q=x",
            "q=1",
            "\u{0}",
            "é",
            "fr-\r\nX: y",
        ] {
            assert_eq!(tag(bad, false), None, "{bad:?}");
            if !bad.starts_with("fr;") {
                assert_eq!(asked(bad), UiLanguage::default(), "{bad:?}");
            }
        }
        assert_eq!(tag(&long, false).as_deref(), Some("fr-FR"));
        assert_eq!(asked(&long), UiLanguage::default());
    }
}
