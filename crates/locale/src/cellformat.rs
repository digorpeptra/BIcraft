//! A Power BI format string as a spreadsheet's number format (ECMA-376 Part 1, §18.8.30 and
//! §18.8.31), so that a cell of an exported workbook keeps its number or date and shows it as the
//! report does.
//!
//! Role: convert format-string excel
//!
//! What a spreadsheet cannot say (the week, the quarter, the day of the year, a fourth section)
//! gives `None`, and the cell keeps its default format. The separators of digits and dates and the
//! names of months are the reader's, as for any cell.

use std::borrow::Cow;

use crate::vb::{is_date_format, split_sections};
use crate::{Affix, Locale};

/// Longest format string read, and longest written (a spreadsheet's own limit).
const MAX_FORMAT: usize = 255;

/// The short date, the date and time and the time every spreadsheet has, in the reader's own order.
pub const SHORT_DATE: &str = "mm-dd-yy";
pub const DATE_TIME: &str = "m/d/yy h:mm";
pub const TIME: &str = "h:mm:ss";
/// The reader's long date.
const LONG_DATE: &str = "[$-F800]dddd, mmmm dd, yyyy";

/// The cell format of format string `f` for a number (`date` false) or a date; `None` when there is
/// none that shows the same.
pub fn cell_format(f: &str, date: bool, loc: &Locale) -> Option<String> {
    let f = f.trim();
    if f.is_empty() || f.len() > MAX_FORMAT {
        return None;
    }
    let out = if date {
        match f.to_ascii_lowercase().as_str() {
            "general date" | "c" => DATE_TIME.to_string(),
            "short date" | "ddddd" => SHORT_DATE.to_string(),
            "long date" | "dddddd" => LONG_DATE.to_string(),
            "long time" | "ttttt" => TIME.to_string(),
            "short time" => "hh:mm".to_string(),
            "medium time" => "hh:mm AM/PM".to_string(),
            "medium date" => "dd-mmm-yy".to_string(),
            _ if is_date_format(f) => date_section(split_sections(f).first()?)?,
            _ => return None,
        }
    } else {
        match f.to_ascii_lowercase().as_str() {
            "currency" => currency(loc),
            "fixed" => "0.00".to_string(),
            "standard" => "#,##0.00".to_string(),
            "percent" => "0.00%".to_string(),
            "scientific" => "0.00E+00".to_string(),
            "general number" | "yes/no" | "true/false" | "on/off" => return None,
            _ if is_date_format(f) => return None,
            _ => {
                let sections = split_sections(f);
                if sections.len() > 3 {
                    return None;
                }
                sections
                    .iter()
                    .map(|s| number_section(s))
                    .collect::<Option<Vec<_>>>()?
                    .join(";")
            }
        }
    };
    (out.chars().count() <= MAX_FORMAT).then_some(out)
}

/// Whether cell format `f` ([`cell_format`]) shows a time and no date.
pub fn is_time_only(f: &str) -> bool {
    let mut quoted = false;
    let mut escaped = false;
    let (mut time, mut date) = (false, false);
    for c in f.chars() {
        if std::mem::take(&mut escaped) {
            continue;
        }
        match c {
            '\\' if !quoted => escaped = true,
            '"' => quoted = !quoted,
            'h' | 's' if !quoted => time = true,
            'd' | 'y' if !quoted => date = true,
            _ => {}
        }
    }
    time && !date
}

/// Whether a spreadsheet may read `s` as a formula: by its first character, a tab or a line break
/// included (some skip them), or a full-width sign, read as the ASCII one (OWASP, "CSV Injection").
pub fn starts_formula(s: &str) -> bool {
    s.starts_with([
        '=', '+', '-', '@', '\t', '\r', '\n', '\u{ff1d}', '\u{ff0b}', '\u{ff0d}', '\u{ff20}',
    ])
}

/// A text a spreadsheet that reads it from a CSV file or the clipboard would run as a formula, with a
/// `'` before it ([`starts_formula`]).
pub fn unrun(s: &str) -> Cow<'_, str> {
    if starts_formula(s) {
        Cow::Owned(format!("'{s}"))
    } else {
        Cow::Borrowed(s)
    }
}

/// [`unrun`] of what a visual shows, a text or a number: a signed amount (`-1,234.50 €`) is left as it
/// is.
pub fn unrun_shown(s: &str) -> Cow<'_, str> {
    let t = s.trim_start_matches(['\t', '\r', '\n']);
    let amount = t.strip_prefix(['+', '-']).is_some_and(|rest| {
        !rest.starts_with(|c: char| c.is_alphabetic() || c == '\'' || c == '"')
            && !rest.contains(['(', '!', '|', '=', '+', '*', '/', '^'])
    });
    if amount { Cow::Borrowed(s) } else { unrun(s) }
}

/// Appends literal text: as it is where a format reads it so, else escaped or quoted.
fn literal(out: &mut String, text: &str) {
    let plain = |c: char| matches!(c, ' ' | '-' | '+' | '(' | ')' | '$');
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (None, _) => {}
        _ if text.chars().all(plain) => out.push_str(text),
        (Some(c), None) => out.extend(['\\', c]),
        // a quote cannot stand between quotes
        _ if text.contains('"') => out.extend(text.chars().flat_map(|c| ['\\', c])),
        _ => {
            out.push('"');
            out.push_str(text);
            out.push('"');
        }
    }
}

/// The literal that starts at `i` (a quoted text or an escaped character) and where it ends.
fn quoted_at(chars: &[char], i: usize) -> Option<(String, usize)> {
    match chars.get(i)? {
        '"' => {
            let from = i.checked_add(1)?;
            let len = chars.get(from..)?.iter().position(|c| *c == '"')?;
            let end = from.checked_add(len)?;
            Some((chars.get(from..end)?.iter().collect(), end.checked_add(1)?))
        }
        '\\' => {
            let at = i.checked_add(1)?;
            Some((chars.get(at)?.to_string(), at.checked_add(1)?))
        }
        _ => None,
    }
}

/// A section of a number format; an empty one shows nothing, as in the report.
fn number_section(f: &str) -> Option<String> {
    let chars: Vec<char> = f.chars().collect();
    let mut out = String::new();
    let mut lit = String::new();
    // whether a digit, then the decimal point, then the exponent were seen
    let (mut digit, mut point, mut exponent) = (false, false, false);
    let mut i = 0usize;
    let put = |out: &mut String, lit: &mut String, c: &str| {
        literal(out, &std::mem::take(lit));
        out.push_str(c);
    };
    while let Some(&c) = chars.get(i) {
        if let Some((text, end)) = quoted_at(&chars, i) {
            lit.push_str(&text);
            i = end;
            continue;
        }
        match c {
            '"' | '\\' => return None,
            '0' | '#' if !exponent => {
                put(&mut out, &mut lit, c.encode_utf8(&mut [0; 4]));
                digit = true;
            }
            '.' if !point && !exponent => {
                put(&mut out, &mut lit, ".");
                point = true;
            }
            ',' if digit && !point && !exponent => put(&mut out, &mut lit, ","),
            // after the point a comma neither groups nor scales
            ',' if point => {}
            '%' => put(&mut out, &mut lit, "%"),
            'e' | 'E' if (digit || point) && !exponent => {
                let sign = chars.get(i.checked_add(1)?).copied();
                if !matches!(sign, Some('+' | '-')) {
                    return None;
                }
                let from = i.checked_add(2)?;
                let n = chars
                    .get(from..)?
                    .iter()
                    .take_while(|c| matches!(c, '0' | '#'))
                    .count();
                if n == 0 {
                    return None;
                }
                put(&mut out, &mut lit, if sign == Some('+') { "E+" } else { "E-" });
                out.push_str(&"0".repeat(n));
                exponent = true;
                i = from.checked_add(n)?;
                continue;
            }
            c => lit.push(c),
        }
        i = i.checked_add(1)?;
    }
    literal(&mut out, &lit);
    if out.is_empty() {
        out.push_str("\"\"");
    }
    Some(out)
}

/// A date format's first section: `n` is a spreadsheet's `m` next to hours or seconds.
fn date_section(f: &str) -> Option<String> {
    let chars: Vec<char> = f.chars().collect();
    let mut out = String::new();
    let mut lit = String::new();
    let mut after_hour = false;
    let mut i = 0usize;
    while let Some(&c) = chars.get(i) {
        if let Some((text, end)) = quoted_at(&chars, i) {
            lit.push_str(&text);
            i = end;
            continue;
        }
        let l = c.to_ascii_lowercase();
        let rest = chars.get(i..)?;
        let run = rest.iter().take_while(|x| x.eq_ignore_ascii_case(&c)).count();
        let starts = |w: &str| {
            rest.len() >= w.len()
                && rest
                    .iter()
                    .zip(w.chars())
                    .all(|(a, b)| a.eq_ignore_ascii_case(&b))
        };
        let (token, used) = match l {
            'd' | 'm' if run <= 4 => (l.to_string().repeat(run), run),
            'y' if run == 2 || run == 4 => ("y".repeat(run), run),
            'h' | 's' if run <= 2 => (l.to_string().repeat(run), run),
            'n' if run <= 2 => {
                let next = rest.get(run..)?.iter().find(|c| c.is_ascii_alphabetic());
                if !after_hour && !next.is_some_and(|c| c.eq_ignore_ascii_case(&'s')) {
                    return None;
                }
                ("m".repeat(run), run)
            }
            'a' if starts("am/pm") => ("AM/PM".to_string(), 5),
            'a' if starts("ampm") => ("AM/PM".to_string(), 4),
            'a' if starts("a/p") => ("A/P".to_string(), 3),
            '/' | ':' => (c.to_string(), 1),
            // the day of the year, the quarter, the week, a fifth letter, a stray digit or quote
            'd' | 'm' | 'y' | 'h' | 's' | 'n' | 'q' | 'w' | 'c' | '0' | '#' | '"' | '\\' => return None,
            't' if run >= 5 => return None,
            _ => {
                lit.push(c);
                i = i.checked_add(1)?;
                continue;
            }
        };
        literal(&mut out, &std::mem::take(&mut lit));
        out.push_str(&token);
        if l != '/' && l != ':' {
            after_hour = l == 'h';
        }
        i = i.checked_add(used)?;
    }
    literal(&mut out, &lit);
    Some(out)
}

/// The custom format string a named number format stands for (`Currency`, `Fixed`, `Standard`,
/// `Percent`: Microsoft Learn, "FORMAT", predefined numeric formats), the currency's in culture `loc`;
/// `None` for any other format string.
pub fn named_number(f: &str, loc: &Locale) -> Option<String> {
    Some(match f.trim().to_ascii_lowercase().as_str() {
        "currency" => currency(loc),
        "fixed" => "0.00".to_string(),
        "standard" => "#,0.00".to_string(),
        "percent" => "0.00%".to_string(),
        _ => return None,
    })
}

/// Text `t` of a number under format string `f` without a decimal point no decimal follows: `FORMAT`
/// gives `18.` for 18 under `#,0.###`, a visual shows `18`.
pub fn without_bare_point(t: String, f: &str, decimal: char) -> String {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let bare = t.char_indices().find(|(i, c)| {
        *c == decimal
            && digit(t.get(..*i).and_then(|s| s.chars().next_back()))
            && !digit(
                t.get(i.saturating_add(c.len_utf8())..)
                    .and_then(|s| s.chars().next()),
            )
    });
    match bare.filter(|_| f.contains(".#")) {
        Some((i, c)) => {
            let (a, b) = t.split_at(i);
            format!("{a}{}", b.strip_prefix(c).unwrap_or(b))
        }
        None => t,
    }
}

/// How many sections format string `f` has.
pub fn sections(f: &str) -> usize {
    if f.contains(';') {
        split_sections(f).len()
    } else {
        1
    }
}

/// The culture's currency format.
fn currency(loc: &Locale) -> String {
    let c = &loc.currency;
    let mut digits = String::from("#,##0");
    if c.digits > 0 {
        digits.push('.');
        digits.push_str(&"0".repeat(usize::from(c.digits)));
    }
    let side = |a: Affix| {
        let mut out = String::new();
        literal(&mut out, a.prefix);
        out.push_str(&digits);
        literal(&mut out, a.suffix);
        out
    };
    format!("{};{}", side(c.positive), side(c.negative))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(f: &str) -> Option<String> {
        cell_format(f, false, Locale::en_us())
    }

    fn date(f: &str) -> Option<String> {
        cell_format(f, true, Locale::en_us())
    }

    /// The formats below were read back by LibreOffice 24.2 and openpyxl 3.1.5
    /// (docs/formats/export-data.md).
    #[test]
    fn number_formats_keep_their_digits_and_quote_their_words() {
        for (f, cell) in [
            ("#,0.00", "#,0.00"),
            ("0.0%", "0.0%"),
            ("\\$#,0.00;(\\$#,0.00);\\$#,0.00", "$#,0.00;($#,0.00);$#,0.00"),
            ("#,0.00 €", "#,0.00\" €\""),
            ("#,0,,.0 \"mil\"", "#,0,,.0\" mil\""),
            ("0,K", "0,\\K"),
            ("0.0,,", "0.0"),
            ("0.00e+00", "0.00E+00"),
            // a section left empty shows nothing
            ("0;;", "0;\"\";\"\""),
            // a word with date letters after a digit is text
            ("0 days", "0\" days\""),
            ("0 \\\"", "0\\ \\\""),
        ] {
            assert_eq!(number(f).as_deref(), Some(cell), "{f}");
        }
        for f in [
            "",
            "General Number",
            "0;0;0;0",
            "0 \"open",
            "0E",
            "dd/mm/yyyy",
            "0\\",
        ] {
            assert_eq!(number(f), None, "{f}");
        }
        let fr = Locale::find("fr-FR").unwrap();
        let euros = cell_format("Currency", false, fr).unwrap();
        assert!(euros.ends_with("€\"") && euros.contains("#,##0.00"), "{euros}");
    }

    #[test]
    fn a_text_that_would_run_is_told_from_an_amount() {
        for s in [
            "=1+1",
            "+A1",
            "@SUM(A1)",
            "-cmd|x",
            "\t=1",
            "\t1",
            "\u{ff1d}1+1",
            "-2+3",
            "-(1)",
        ] {
            assert_eq!(unrun_shown(s), format!("'{s}"));
            assert_eq!(unrun(s), format!("'{s}"));
        }
        for s in ["-1,234.50 €", "-$0.50", "+33 6 12", "-25.0%", "a=1", "(1)", ""] {
            assert_eq!(unrun_shown(s), s);
        }
    }

    #[test]
    fn date_formats_tell_minutes_from_months() {
        for (f, cell) in [
            ("dd/MM/yyyy", "dd/mm/yyyy"),
            ("dd mmm yyyy hh:nn", "dd mmm yyyy hh:mm"),
            ("nn:ss", "mm:ss"),
            ("h:mm AM/PM", "h:mm AM/PM"),
            ("yyyy\"年\"m\"月\"", "yyyy\\年m\\月"),
            ("d.m.yy", "d\\.m\\.yy"),
        ] {
            assert_eq!(date(f).as_deref(), Some(cell), "{f}");
        }
        // what a spreadsheet has no token for
        for f in [
            "y",
            "\"Q\"q yyyy",
            "ww",
            "nn",
            "hh:nn:ss.000",
            "0.00",
            "dddddd yyyy",
        ] {
            assert_eq!(date(f), None, "{f}");
        }
        assert!(is_time_only(&date("hh:nn:ss").unwrap()));
        assert!(!is_time_only(&date("dd/mm hh:nn").unwrap()));
        assert!(!is_time_only(&date("mmm \"h\"").unwrap()));
    }
}
