//! Numbers and dates, Power BI style: auto display units (K/M/bn, per locale), the parts of a
//! format string that matter for display (%, decimals, grouping, currency), per-culture
//! separators. A port of the live viewer's formatting (`crates/view/src/page.html`), which uses
//! the browser's `Intl`; here the culture data come from `bicraft-locale`.
//!
//! Role: format number date (locale)

use serde_json::Value;

const NB: char = '\u{a0}';

/// Separators and unit suffixes of a culture, from `bicraft-locale`'s display data (CLDR, with
/// Power BI's display-unit suffixes).
#[derive(Debug, Clone, PartialEq)]
pub struct Locale {
    pub tag: String,
    pub decimal: char,
    pub group: Option<char>,
    /// Smallest integer part (digits) that gets grouping (es: 5).
    pub min_group_digits: usize,
    /// Text before and after a percentage's number (`%` included): `%` right after the number in
    /// every culture, as Desktop 2.158 draws a `0.0%` format with a French model ("38,0%"); a
    /// format string's own space before `%` is kept ([`FmtParts::pct_sp`]).
    pub pct: (&'static str, &'static str),
    /// Display-unit suffixes: K, M, bn, T in every culture (Desktop 2.158 with a French model and
    /// a French UI: "912K", "0M").
    pub units: [String; 4],
    /// Date order and separator: 'm' month first (US), 'd' day first, 'y' year first.
    pub date_order: char,
    pub date_sep: char,
    pub h12: bool,
    /// The culture's full data (month names, AM/PM designators…).
    pub culture: &'static bicraft_locale::Locale,
    /// The word for an infinite value, in the language of the page's words ([`crate::data::Ctx`]).
    pub infinity: String,
}

/// How an infinite value is named among the values of a visual, as JSON has no number for it: the
/// names the answers of queries have.
pub fn infinite_name(x: f64) -> Option<&'static str> {
    x.is_infinite()
        .then_some(if x > 0.0 { "Infinity" } else { "-Infinity" })
}

/// The infinite value `v` names ([`infinite_name`]).
pub fn infinite(v: &Value) -> Option<f64> {
    match v.as_str()? {
        "Infinity" => Some(f64::INFINITY),
        "-Infinity" => Some(f64::NEG_INFINITY),
        _ => None,
    }
}

impl Locale {
    /// The culture `culture` (`fr-FR`, `fr`; empty or unknown: en-US).
    pub fn new(culture: &str) -> Locale {
        let c = if culture.trim().is_empty() {
            bicraft_locale::Locale::en_us()
        } else {
            bicraft_locale::Locale::find(culture)
                .filter(|l| !l.is_invariant())
                .unwrap_or_else(bicraft_locale::Locale::en_us)
        };
        let d = &c.display;
        Locale {
            tag: if culture.trim().is_empty() {
                c.name.to_string()
            } else {
                culture.trim().chars().take(32).collect()
            },
            decimal: d.decimal,
            group: Some(d.group),
            min_group_digits: if d.min_grouping >= 2 { 5 } else { 4 },
            pct: ("", "%"),
            units: bicraft_locale::Locale::en_us().display.units.map(String::from),
            date_order: if c.year_first() {
                'y'
            } else if c.day_first() {
                'd'
            } else {
                'm'
            },
            date_sep: c.date_separator.chars().next().unwrap_or('/'),
            h12: c.hour12(),
            culture: c,
            infinity: "Infinity".into(),
        }
    }

    /// An infinite value in words, a minus before a negative one; `None` for another value.
    /// Power BI Desktop 2.161.851.0 writes one in a card, a cell and a total (2026-12-29), whatever
    /// the format string.
    pub fn infinite(&self, n: f64) -> Option<String> {
        n.is_infinite()
            .then(|| format!("{}{}", if n < 0.0 { "-" } else { "" }, self.infinity))
    }

    /// `n` with between `min` and `max` fraction digits (round half away from zero).
    pub fn number(&self, n: f64, min: usize, max: usize, grouping: bool) -> String {
        if !n.is_finite() {
            return if n.is_nan() {
                "NaN".into()
            } else if n > 0.0 {
                "∞".into()
            } else {
                "-∞".into()
            };
        }
        let max = max.min(15);
        let min = min.min(max);
        let digits = round_digits(n.abs(), max);
        let (int, mut frac) = match digits.split_once('.') {
            Some((a, b)) => (a.to_string(), b.to_string()),
            None => (digits.clone(), String::new()),
        };
        while frac.len() > min && frac.ends_with('0') {
            frac.pop();
        }
        let neg = n < 0.0 && (int.chars().any(|c| c != '0') || frac.chars().any(|c| c != '0'));
        let mut out = String::new();
        if neg {
            out.push('-');
        }
        match self.group {
            Some(g) if grouping && int.len() >= self.min_group_digits => {
                let len = int.len();
                for (i, c) in int.chars().enumerate() {
                    if i > 0 && (len - i) % 3 == 0 {
                        out.push(g);
                    }
                    out.push(c);
                }
            }
            _ => out.push_str(&int),
        }
        if !frac.is_empty() {
            out.push(self.decimal);
            out.push_str(&frac);
        }
        out
    }

    pub fn percent(&self, n: f64, min: usize, max: usize) -> String {
        let (pre, suf) = self.pct;
        format!("{pre}{}{suf}", self.number(n * 100.0, min, max, true))
    }
}

/// `x` (≥ 0) with exactly `d` decimals, rounded half away from zero on its shortest decimal form.
fn round_digits(x: f64, d: usize) -> String {
    // the shortest decimal that reads back as `x` ("0.125", "371160.4999999999"), rounded once:
    // 0.125 rounds up like Intl does, and a sum just under a half stays under it, as Power BI
    // Desktop 2.160.1151.0 draws it (formatting to a few more digits first rounded it twice)
    let wide = format!("{x}");
    let (int, frac) = wide.split_once('.').unwrap_or((wide.as_str(), ""));
    let mut digits: Vec<u8> = int
        .bytes()
        .chain(frac.bytes())
        .chain(std::iter::repeat_n(b'0', (d + 1).saturating_sub(frac.len())))
        .map(|b| b.wrapping_sub(b'0'))
        .collect();
    let keep = int.len() + d;
    let round_up = digits.get(keep).is_some_and(|&x| x >= 5);
    digits.truncate(keep);
    if round_up {
        let mut i = digits.len();
        let mut carry = true;
        while carry && i > 0 {
            i -= 1;
            if let Some(dg) = digits.get_mut(i) {
                if *dg == 9 {
                    *dg = 0;
                } else {
                    *dg += 1;
                    carry = false;
                }
            }
        }
        if carry {
            digits.insert(0, 1);
        }
    }
    let int_len = digits.len().saturating_sub(d);
    let mut s: String = digits
        .iter()
        .take(int_len)
        .map(|x| char::from(b'0' + x.min(&9)))
        .collect();
    if s.is_empty() {
        s.push('0');
    }
    if d > 0 {
        s.push('.');
        s.extend(digits.iter().skip(int_len).map(|x| char::from(b'0' + x.min(&9))));
    }
    s
}

/// Where the currency sign of the section `raw` of a number format string starts, and the sign: one of
/// the cultures' alone before or after the digits (`\"kr\"`), else a sign no word holds, wherever it is.
fn currency_sign(raw: &str) -> Option<(usize, &str)> {
    let signs = bicraft_locale::Locale::currency_signs();
    let (before, after) = literal_ends(raw);
    let alone = signs.iter().find(|s| **s == before || **s == after);
    let anywhere = || {
        let at = ["€", "$", "£", "¥", "₹", "CHF"].into_iter();
        let at = at.filter_map(|c| raw.find(c).map(|i| (i, c.len())));
        // (the block of the currency signs)
        let others = raw
            .char_indices()
            .filter(|(_, c)| matches!(c, '\u{20a0}'..='\u{20cf}' | '฿'));
        at.chain(others.map(|(i, c)| (i, c.len_utf8()))).min()
    };
    let (i, len) = alone
        .and_then(|s| Some((raw.find(s)?, s.len())))
        .or_else(anywhere)?;
    Some((i, raw.get(i..)?.get(..len)?))
}

/// What a format string says about display.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FmtParts {
    pub pct: bool,
    /// The positive section writes a `+` before the number ("+0.0%;-0.0%").
    pub plus: bool,
    pub group: bool,
    pub min: Option<usize>,
    pub max: Option<usize>,
    pub cur: String,
    pub pre: bool,
    pub sp: bool,
    /// A space before the `%` ("0.0 %"): kept, as a no-break space.
    pub pct_sp: bool,
}

pub fn fmt_parts(f: &str) -> FmtParts {
    let raw = f.split(';').next().unwrap_or("");
    // the section without quoted text and escaped characters
    let mut sec = String::new();
    let mut quoted = false;
    let mut esc = false;
    for c in raw.chars() {
        if esc {
            esc = false;
            continue;
        }
        match c {
            '"' => quoted = !quoted,
            '\\' if !quoted => esc = true,
            _ if !quoted => sec.push(c),
            _ => {}
        }
    }
    let first = sec.find(['0', '#']);
    let dm: Option<String> = sec.find('.').and_then(|i| {
        let tail: String = sec
            .get(i + 1..)?
            .chars()
            .take_while(|c| *c == '0' || *c == '#')
            .collect();
        (!tail.is_empty()).then_some(tail)
    });
    let cm = currency_sign(raw);
    let fi = raw.find(['0', '#']);
    let group = sec.is_empty() || {
        let b: Vec<char> = sec.chars().collect();
        b.windows(3)
            .any(|w| matches!(w, [a, ',', c] if "#0".contains(*a) && "#0".contains(*c)))
    };
    let (min, max) = match (&dm, first) {
        (Some(d), _) => (Some(d.matches('0').count().min(15)), Some(d.len().min(15))),
        (None, Some(_)) => (Some(0), Some(0)),
        (None, None) => (None, None),
    };
    let (cur, pre, sp) = match cm {
        Some((ci, c)) => {
            let pre = fi.is_none_or(|fi| ci < fi);
            // the character beside the symbol, past its quotes: `"€"#,0` has no space,
            // `#,0 "€"` has one
            let probe = if pre {
                raw.get(ci + c.len()..)
                    .and_then(|s| s.chars().find(|ch| *ch != '"'))
            } else {
                raw.get(..ci).and_then(|s| s.chars().rev().find(|ch| *ch != '"'))
            };
            (c.to_string(), pre, probe.is_some_and(char::is_whitespace))
        }
        None => (String::new(), false, false),
    };
    FmtParts {
        plus: sec.split(['0', '#']).next().is_some_and(|pre| pre.contains('+')),
        pct: sec.contains('%'),
        pct_sp: sec
            .find('%')
            .and_then(|i| sec.get(..i))
            .and_then(|h| h.chars().last())
            .is_some_and(|c| c.is_whitespace()),
        group,
        min,
        max,
        cur,
        pre,
        sp,
    }
}

/// A percentage with the format string's spacing.
fn pct_text(loc: &Locale, n: f64, min: usize, max: usize, p: &FmtParts) -> String {
    // grouped only when the format groups ("0.0%" of 950.5 is "95050,0%", Desktop 2.158)
    let (pre, suf) = loc.pct;
    let s = format!("{pre}{}{suf}", loc.number(n * 100.0, min, max, p.group));
    if p.pct_sp && !s.contains(&format!("{NB}%")) {
        s.replacen('%', &format!("{NB}%"), 1)
    } else {
        s
    }
}

fn with_cur(s: String, p: &FmtParts) -> String {
    if p.cur.is_empty() {
        return s;
    }
    let sp = if p.sp { NB.to_string() } else { String::new() };
    if p.pre {
        // the sign goes before a leading currency: "-$40.00", as the VB `FORMAT` rules write it
        match s.strip_prefix('-') {
            Some(rest) => format!("-{}{sp}{rest}", p.cur),
            None => format!("{}{sp}{s}", p.cur),
        }
    } else {
        format!("{s}{sp}{}", p.cur)
    }
}

fn unit_of(a: f64) -> usize {
    if a >= 1e12 {
        4
    } else if a >= 1e9 {
        3
    } else if a >= 1e6 {
        2
    } else if a >= 1e3 {
        1
    } else {
        0
    }
}
const DIV: [f64; 5] = [1.0, 1e3, 1e6, 1e9, 1e12];

/// How a column displays (from the model and the data).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColFmt {
    pub fmt: String,
    pub kind: String,
    pub data_type: String,
}

/// What the first section of a number format writes around the digits: `$#,0.00` and `$0` both
/// `$`, a named format its name. `None`: it writes no digit of the value.
pub(crate) fn around(f: &str) -> Option<String> {
    let (mut out, mut digits, mut quoted, mut esc) = (String::new(), false, false, false);
    for c in f.chars() {
        let literal = esc || quoted;
        match c {
            _ if esc => esc = false,
            '\\' => {
                esc = true;
                continue;
            }
            '"' => {
                quoted = !quoted;
                continue;
            }
            ';' if !literal => break,
            _ => {}
        }
        match c {
            '0' | '#' if !literal => digits = true,
            ',' | '.' if !literal => {}
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    let named = !out.is_empty() && f.trim().chars().all(char::is_alphabetic);
    (digits || out.is_empty() || named).then_some(out)
}

/// The text of `n` under a format that writes quoted text and no digit of the value (`"2.0 h"`, a
/// duration a dynamic format string wrote out): no display unit applies to it.
fn written_out(n: f64, col: Option<&ColFmt>, loc: &Locale) -> Option<String> {
    let f = col.map(|c| c.fmt.as_str()).filter(|f| f.contains('"'))?;
    if around(f).is_some() || bicraft_locale::vb::is_date_format(f) {
        return None;
    }
    crate::chart_pack::gauge::full_format(n, f, loc)
}

/// A number, Power BI style (`abbrev`: display units for |n| ≥ 1000).
pub fn fmt_val(n: f64, col: Option<&ColFmt>, loc: &Locale, abbrev: bool) -> String {
    if let Some(t) = loc.infinite(n) {
        return t;
    }
    let s = fmt_val_whole(n, col, loc, abbrev);
    match col.filter(|c| c.fmt.contains(".#")) {
        Some(c) => bicraft_locale::cellformat::without_bare_point(s, &c.fmt, loc.decimal),
        None => s,
    }
}

/// [`fmt_val`], a decimal point kept that no decimal follows.
fn fmt_val_whole(n: f64, col: Option<&ColFmt>, loc: &Locale, abbrev: bool) -> String {
    if let Some(s) = written_out(n, col, loc) {
        return s;
    }
    // scaling commas or literal text (`#,0.0,"K"`, `0 "units"`): the whole format string, as the
    // Gauge / KPI+ and Waterfall+ labels write it; display units scale nothing under 1,000
    if (!abbrev || n.abs() < 1000.0)
        && let Some(f) = col.map(|c| c.fmt.as_str()).filter(|f| wants_full_format(f))
        && let Some(s) = crate::chart_pack::gauge::full_format(n, f, loc)
    {
        return s;
    }
    // a negative value under a format with its own negative section (Desktop's dollar currency
    // `\$#,0.00;(\$#,0.00);\$#,0.00` draws -5 as "($5.00)"), or one that may show as zero under a
    // format with a section for it: the VB `FORMAT` rules
    if !abbrev
        && let Some(f) = col.map(|c| c.fmt.as_str()).filter(|f| by_its_section(n, f))
        && let Some(s) = crate::chart_pack::gauge::full_format(n, f, loc)
    {
        return s;
    }
    let s = fmt_val_unsigned(n, col, loc, abbrev);
    if n > 0.0 && !s.is_empty() && fmt_parts(col.map_or("", |c| c.fmt.as_str())).plus {
        format!("+{s}")
    } else {
        s
    }
}

/// Whether number format string `f` needs the whole format-string rules: a section with scaling
/// commas (right after the last digit placeholder before the decimal point, or after the last
/// decimal) or with literal text other than a currency symbol and spaces (quoted or escaped).
fn wants_full_format(f: &str) -> bool {
    const CURS: [&str; 6] = ["€", "$", "£", "¥", "₹", "CHF"];
    let f: String = f.chars().take(200).collect();
    if f.trim().is_empty() || bicraft_locale::vb::is_date_format(&f) {
        return false;
    }
    let literal = |s: &str| {
        let rest = CURS.iter().fold(s.to_string(), |s, c| s.replace(c, ""));
        rest.chars().any(|c| !c.is_whitespace())
    };
    for sec in crate::chart_pack::gauge::scale_commas(&f).split(';') {
        // the section's characters outside quotes and escapes, and its literal text
        let (mut plain, mut text) = (Vec::new(), String::new());
        let (mut quoted, mut esc) = (false, false);
        for c in sec.chars() {
            if esc {
                esc = false;
                text.push(c);
            } else if c == '"' {
                quoted = !quoted;
            } else if quoted {
                text.push(c);
            } else if c == '\\' {
                esc = true;
            } else {
                plain.push(c);
            }
        }
        if literal(&text) {
            return true;
        }
        let int = plain.iter().position(|c| *c == '.').unwrap_or(plain.len());
        let last = plain
            .get(..int)
            .and_then(|p| p.iter().rposition(|c| *c == '0' || *c == '#'));
        if last.is_some_and(|l| plain.get(l + 1) == Some(&',')) {
            return true;
        }
    }
    false
}

/// Whether format string `f` has a non-empty second (negative) section, outside quoted text.
fn has_negative_section(f: &str) -> bool {
    let (mut quoted, mut esc) = (false, false);
    for (i, c) in f.char_indices() {
        if esc {
            esc = false;
            continue;
        }
        match c {
            '\\' if !quoted => esc = true,
            '"' => quoted = !quoted,
            ';' if !quoted => {
                let rest = f.get(i.saturating_add(1)..).unwrap_or("");
                return !rest.split(';').next().unwrap_or("").trim().is_empty();
            }
            _ => {}
        }
    }
    false
}

/// Whether a format string is one the renderer leaves to the VB `FORMAT` rules: a scientific
/// format (`0.00E+00`) or a named general one (`General`, `General Number`, `Scientific`), as a
/// visual's Data format writes them.
fn vb_number_format(f: &str) -> Option<&str> {
    let t = f.trim();
    match t.to_ascii_lowercase().as_str() {
        // `G`: General as Power BI Desktop 2.159.1231.0's Data format card writes it
        "g" | "general" | "general number" => return Some("General Number"),
        "scientific" => return Some(t),
        _ => {}
    }
    let sec = t.split(';').next().unwrap_or("");
    let (mut quoted, mut prev) = (false, ' ');
    let mut chars = sec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            'E' | 'e' if !quoted && matches!(prev, '0' | '#') && matches!(chars.peek(), Some('+' | '-')) => {
                return Some(t);
            }
            _ => {}
        }
        prev = c;
    }
    None
}

fn fmt_val_unsigned(n: f64, col: Option<&ColFmt>, loc: &Locale, abbrev: bool) -> String {
    if !n.is_finite() {
        return String::new();
    }
    if let Some(f) = vb_number_format(col.map_or("", |c| c.fmt.as_str()))
        && let Some(s) = bicraft_locale::vb::format(bicraft_locale::vb::Value::Number(n), f, loc.culture)
    {
        return s;
    }
    // (the culture's own currency, whose sign the name does not hold)
    if (!abbrev || n.abs() < 1000.0)
        && let Some(c) = col.filter(|c| c.fmt.trim().eq_ignore_ascii_case("currency"))
        && let Some(s) = bicraft_locale::vb::format(bicraft_locale::vb::Value::Number(n), &c.fmt, loc.culture)
    {
        return s;
    }
    let p = fmt_parts(col.map_or("", |c| c.fmt.as_str()));
    if p.pct {
        let min = p.min.unwrap_or(0);
        let max = p.max.map_or(1, |m| m.max(min));
        return pct_text(loc, n, min, max, &p);
    }
    if let Some(c) = col
        && c.kind == "column"
        && c.fmt.is_empty()
        && c.data_type.to_ascii_lowercase().contains("int")
    {
        return format!("{}", n.round());
    }
    let a = n.abs();
    let s = if abbrev && a >= 1000.0 {
        let u = unit_of(a);
        let d = DIV.get(u).copied().unwrap_or(1.0);
        let suf = loc.units.get(u.saturating_sub(1)).cloned().unwrap_or_default();
        // the format string's decimals apply to the scaled value (Desktop: "#,0" → "910K")
        format!("{}{suf}", loc.number(n / d, 0, p.max.unwrap_or(2), true))
    } else if let Some(max) = p.max {
        let min = p.min.unwrap_or(0);
        loc.number(n, min, min.max(max), p.group)
    } else if col.is_some_and(|c| {
        c.fmt.is_empty()
            && (c.kind == "column" || c.kind == "aggregation")
            && c.data_type.to_ascii_lowercase().contains("double")
    }) {
        // a decimal column (or its Sum, Average…) without a format string: Desktop 2.158 shows
        // two decimals ("3 081,30", "1 839,80")
        loc.number(n, 2, 2, true)
    } else {
        loc.number(n, 0, if n.fract() == 0.0 { 0 } else { 2 }, true)
    };
    with_cur(s, &p)
}

/// A data label: the format string, with the label's display units (`None`/0 auto, 1 none, 1000…
/// that unit) and precision (decimals) when the report sets them.
pub fn fmt_label(
    n: f64,
    col: Option<&ColFmt>,
    loc: &Locale,
    units: Option<f64>,
    precision: Option<usize>,
) -> String {
    if let Some(s) = loc.infinite(n).or_else(|| written_out(n, col, loc)) {
        return s;
    }
    let p = fmt_parts(col.map_or("", |c| c.fmt.as_str()));
    let Some(prec) = precision.map(|x| x.min(10)) else {
        return match units {
            Some(u) if (1.0..1000.0).contains(&u) => fmt_val(n, col, loc, false),
            Some(u) if u >= 1000.0 => scaled(n, u, p.max.unwrap_or(0), p.max.unwrap_or(2), &p, loc),
            _ => fmt_val(n, col, loc, true),
        };
    };
    if !n.is_finite() {
        return String::new();
    }
    if p.pct {
        return pct_text(loc, n, prec, prec, &p);
    }
    // display units "none" (or auto, under 1000) with a format of its own (scaling commas, literal text, signed
    // sections): the whole format string, with the label's decimals
    // (auto units under 1000 scale nothing either)
    let unscaled = match units {
        Some(u) => (1.0..1000.0).contains(&u),
        None => n.abs() < 1000.0,
    };
    if unscaled
        && let Some(c) = col
            .filter(|c| wants_full_format(&c.fmt) || has_negative_section(&c.fmt) || fmt_parts(&c.fmt).plus)
    {
        let c = ColFmt {
            fmt: with_decimals(&c.fmt, prec),
            ..c.clone()
        };
        return fmt_val(n, Some(&c), loc, false);
    }
    match units {
        Some(u) if u >= 1000.0 => scaled(n, u, prec, prec, &p, loc),
        Some(u) if u >= 1.0 => with_cur(loc.number(n, prec, prec, true), &p),
        _ if n.abs() >= 1000.0 => {
            let u = DIV.get(unit_of(n.abs())).copied().unwrap_or(1.0);
            scaled(n, u, prec, prec, &p, loc)
        }
        _ => with_cur(loc.number(n, prec, prec, true), &p),
    }
}

/// [`fmt_label`] for one of a visual's labels whose auto display unit is chosen once, from the
/// visual's largest value `most`: a smaller value is written in that unit too. Power BI Desktop
/// 2.161.851.0 wrote a pie's labels 2 001, 200 and 10 as `2K`, `0,2K` and `0,01K` (docs/dev/render.md
/// "Highlights and selections").
pub fn fmt_label_in(
    n: f64,
    col: Option<&ColFmt>,
    loc: &Locale,
    units: Option<f64>,
    precision: Option<usize>,
    most: f64,
) -> String {
    let u = unit_of(most.abs());
    let p = fmt_parts(col.map_or("", |c| c.fmt.as_str()));
    let auto = units.is_none_or(|x| x < 1.0);
    let keep = p.pct || vb_number_format(col.map_or("", |c| c.fmt.as_str())).is_some();
    if !auto || keep || u == 0 || !n.is_finite() || unit_of(n.abs()) >= u {
        return fmt_label(n, col, loc, units, precision);
    }
    let d = DIV.get(u).copied().unwrap_or(1.0);
    match precision {
        Some(_) => fmt_label(n, col, loc, Some(d), precision),
        // the decimals of an auto unit ([`fmt_val`])
        None => scaled(n, d, 0, p.max.unwrap_or(2), &p, loc),
    }
}

/// Format string `f` with `d` decimals in each section: its decimal placeholders replaced by
/// `d` zeros (none: no decimal point), or added after the last digit placeholder of a section
/// without them. Quoted and escaped text is kept.
fn with_decimals(f: &str, d: usize) -> String {
    let zeros = "0".repeat(d.min(10));
    let mut out = String::new();
    for (k, sec) in f.split(';').enumerate() {
        if k > 0 {
            out.push(';');
        }
        // (char, plain: outside quotes and escapes)
        let mut cs: Vec<(char, bool)> = Vec::new();
        let (mut quoted, mut esc) = (false, false);
        for c in sec.chars() {
            let plain = !quoted && !esc && c != '"' && c != '\\';
            if esc {
                esc = false;
            } else if c == '"' {
                quoted = !quoted;
            } else if c == '\\' && !quoted {
                esc = true;
            }
            cs.push((c, plain));
        }
        let ph = |c: char| c == '0' || c == '#';
        let dot = cs.iter().position(|&(c, p)| p && c == '.');
        let mut s = String::new();
        match dot {
            Some(i) => {
                let end = cs
                    .iter()
                    .skip(i + 1)
                    .position(|&(c, p)| !(p && ph(c)))
                    .map_or(cs.len(), |j| i + 1 + j);
                s.extend(cs.iter().take(i).map(|x| x.0));
                if d > 0 {
                    s.push('.');
                    s.push_str(&zeros);
                }
                s.extend(cs.iter().skip(end).map(|x| x.0));
            }
            None => match cs.iter().rposition(|&(c, p)| p && ph(c)) {
                Some(l) if d > 0 => {
                    s.extend(cs.iter().take(l + 1).map(|x| x.0));
                    s.push('.');
                    s.push_str(&zeros);
                    s.extend(cs.iter().skip(l + 1).map(|x| x.0));
                }
                _ => s.extend(cs.iter().map(|x| x.0)),
            },
        }
        out.push_str(&s);
    }
    out
}

/// The literal text before the first and after the last digit placeholder of a format
/// string's first section (quotes and escapes removed, outer spaces trimmed): `$` of
/// `\$#,0.0`, `€` of `#,0.00 €`, `u` of `#,0.00 "u"`.
fn literal_ends(f: &str) -> (String, String) {
    let sec = f.split(';').next().unwrap_or("");
    let mut chars: Vec<(char, bool)> = Vec::new(); // (char, literal)
    let (mut quoted, mut esc) = (false, false);
    for c in sec.chars() {
        if esc {
            chars.push((c, true));
            esc = false;
            continue;
        }
        match c {
            '"' => quoted = !quoted,
            '\\' if !quoted => esc = true,
            _ => chars.push((c, quoted)),
        }
    }
    let is_ph = |(c, lit): &(char, bool)| !*lit && matches!(c, '0' | '#');
    let (Some(a), Some(b)) = (chars.iter().position(is_ph), chars.iter().rposition(is_ph)) else {
        return (String::new(), String::new());
    };
    let text = |s: &[(char, bool)]| s.iter().map(|x| x.0).collect::<String>().trim().to_string();
    (
        text(chars.get(..a).unwrap_or(&[])),
        text(chars.get(b + 1..).unwrap_or(&[])),
    )
}

/// A KPI's indicator value (Desktop 2.158, measured on `oracle-gen kpis`): with automatic
/// display units (`units` `None`/0) a value of 1000 and more is scaled to K, M, bn… only when
/// the format string has at least two decimals (`#,0.00` "78,27K", `#,0.###` "7,827M") or
/// there is none (two decimals, "950,50" below 1000); `#,0`, `0.0`, percentages keep the
/// format ("78 270", "78 270,3"). Set units (1000…) scale whatever the format, with its
/// decimals when it has two or more, else two ("78,27K" for `#,0`); 1 shows none. The precision
/// applies only to a scaled value. A scaled value keeps the format's literal ends without their
/// spaces ("78,27K€", "78,27Ku").
pub fn fmt_kpi(
    n: f64,
    col: Option<&ColFmt>,
    loc: &Locale,
    units: Option<f64>,
    precision: Option<usize>,
) -> String {
    if !n.is_finite() {
        return loc.infinite(n).unwrap_or_default();
    }
    let fs = col.map_or("", |c| c.fmt.as_str());
    let p = fmt_parts(fs);
    let general = fs.trim().is_empty();
    let unit = if p.pct {
        None
    } else {
        match units.filter(|u| *u >= 1.0) {
            Some(u) if u >= 1000.0 => Some(u),
            Some(_) => None,
            None => (n.abs() >= 1000.0 && (general || p.max.unwrap_or(0) >= 2))
                .then(|| DIV.get(unit_of(n.abs())).copied().unwrap_or(1.0)),
        }
    };
    let Some(u) = unit else {
        if general && n.fract() != 0.0 {
            return loc.number(n, 2, 2, true);
        }
        return fmt_val(n, col, loc, false);
    };
    let (min, max) = match precision.map(|x| x.min(10)) {
        Some(d) => (d, d),
        None if !general && p.max.unwrap_or(0) >= 2 => (p.min.unwrap_or(0), p.max.unwrap_or(2)),
        None => (2, 2),
    };
    let i = unit_of(u).max(1);
    let d = DIV.get(i).copied().unwrap_or(1.0);
    let suf = loc.units.get(i - 1).cloned().unwrap_or_default();
    let (pre, post) = literal_ends(fs);
    let num = loc.number(n / d, min, max.max(min), general || p.group);
    // the sign before the literal text, as in the other visuals ([`with_cur`]): "-$1.23M"
    match num.strip_prefix('-').filter(|_| !pre.is_empty()) {
        Some(rest) => format!("-{pre}{rest}{suf}{post}"),
        None => format!("{pre}{num}{suf}{post}"),
    }
}

fn scaled(n: f64, u: f64, min: usize, max: usize, p: &FmtParts, loc: &Locale) -> String {
    let i = if u >= 1e12 {
        4
    } else if u >= 1e9 {
        3
    } else if u >= 1e6 {
        2
    } else {
        1
    };
    let d = DIV.get(i).copied().unwrap_or(1.0);
    let suf = loc.units.get(i - 1).cloned().unwrap_or_default();
    with_cur(format!("{}{suf}", loc.number(n / d, min, max.max(min), true)), p)
}

/// The label formatter of an axis with ticks `lo..hi` every `step` (one display unit for all).
#[cfg(test)]
pub fn axis_fmt(
    lo: f64,
    hi: f64,
    step: f64,
    col: Option<&ColFmt>,
    loc: &Locale,
) -> impl Fn(f64) -> String + use<> {
    axis_fmt_units(lo, hi, step, col, loc, None)
}

/// [`axis_fmt`] with the axis' display units (`labelDisplayUnits`: 0 or absent = auto, 1 = none,
/// 1000… = that unit).
pub fn axis_fmt_units(
    lo: f64,
    hi: f64,
    step: f64,
    col: Option<&ColFmt>,
    loc: &Locale,
    units: Option<f64>,
) -> impl Fn(f64) -> String + use<> {
    let p = fmt_parts(col.map_or("", |c| c.fmt.as_str()));
    let loc = loc.clone();
    let m = lo.abs().max(hi.abs());
    let u = match units {
        Some(x) if x >= 1e12 => 4,
        Some(x) if x >= 1e9 => 3,
        Some(x) if x >= 1e6 => 2,
        Some(x) if x >= 1e3 => 1,
        Some(x) if x >= 1.0 => 0,
        // "auto" on an axis (Desktop 2.158): millions from 100 000…; thousands past 2 000
        // (Desktop 2.160.1233.0: plain up to an axis of 2 000, "0K" … "2K" from 2 500 on)
        _ if m >= 1e11 => 4,
        _ if m >= 1e8 => 3,
        _ if m >= 1e5 => 2,
        _ if m > 2e3 => 1,
        _ => 0,
    };
    let d = DIV.get(u).copied().unwrap_or(1.0);
    let st = step / d;
    let dec = if p.pct {
        if step < 0.01 { 1 } else { 0 }
    } else if st <= 0.0 || !st.is_finite() {
        0
    } else {
        // the fewest decimals that write every tick exactly (at most 3)
        (0..=3usize)
            .find(|d| {
                let k = st * 10f64.powi(*d as i32);
                (k - k.round()).abs() < 1e-6 * k.abs().max(1.0)
            })
            .unwrap_or(3)
    };
    let suf = if u > 0 {
        loc.units.get(u - 1).cloned().unwrap_or_default()
    } else {
        String::new()
    };
    move |x: f64| {
        let s = if p.pct {
            pct_text(&loc, x, 0, dec, &p)
        } else {
            with_cur(format!("{}{suf}", loc.number(x / d, dec, dec, true)), &p)
        };
        // a format whose positive section starts with "+" signs the positive ticks too
        // (Desktop 2.160 drew "+50" and "+€100K" on such axes)
        if p.plus && x > 0.0 && !s.is_empty() {
            format!("+{s}")
        } else {
            s
        }
    }
}

/// A date "YYYY-MM-DD[THH:MM]" as the culture writes it.
pub fn fmt_date(s: &str, loc: &Locale) -> Option<String> {
    let b = s.as_bytes();
    let num = |a: usize, n: usize| -> Option<u32> {
        let t = s.get(a..a + n)?;
        if t.bytes().all(|c| c.is_ascii_digit()) {
            t.parse().ok()
        } else {
            None
        }
    };
    let (y, m, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') || !(1..=12).contains(&m) || !(1..=31).contains(&d)
    {
        return None;
    }
    let (hh, mm) = if matches!(b.get(10), Some(b'T' | b' ')) {
        (num(11, 2).unwrap_or(0), num(14, 2).unwrap_or(0))
    } else {
        (0, 0)
    };
    let sep = loc.date_sep;
    let y = i64::from(y) + loc.culture.year_offset();
    let date = match loc.date_order {
        'm' => format!("{m:02}{sep}{d:02}{sep}{y}"),
        'y' => format!("{y}{sep}{m:02}{sep}{d:02}"),
        _ => format!("{d:02}{sep}{m:02}{sep}{y}"),
    };
    if hh == 0 && mm == 0 {
        return Some(date);
    }
    Some(if loc.h12 {
        let am = Some(loc.culture.am).filter(|s| !s.is_empty()).unwrap_or("AM");
        let pm = Some(loc.culture.pm).filter(|s| !s.is_empty()).unwrap_or("PM");
        let (h, ap) = match hh {
            0 => (12, am),
            1..=11 => (hh, am),
            12 => (12, pm),
            _ => (hh - 12, pm),
        };
        format!("{date}, {h:02}:{mm:02} {ap}")
    } else {
        format!("{date} {hh:02}:{mm:02}")
    })
}

/// Whether `s` starts like an ISO date.
pub fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 10
        && b.get(4) == Some(&b'-')
        && b.get(7) == Some(&b'-')
        && [0, 1, 2, 3, 5, 6, 8, 9]
            .iter()
            .all(|i| b.get(*i).is_some_and(u8::is_ascii_digit))
}

/// The OLE serial (days since 1899-12-30, time as the fraction) of an ISO date or date-time.
pub(crate) fn iso_serial(s: &str) -> Option<f64> {
    let days = iso_days(s)?;
    let b = s.as_bytes();
    let part = |a: usize| -> f64 {
        s.get(a..a + 2)
            .filter(|t| t.bytes().all(|c| c.is_ascii_digit()))
            .and_then(|t| t.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    let secs = if matches!(b.get(10), Some(b'T' | b' ')) {
        if let Some(day) = s.get(11..).and_then(bicraft_locale::calendar::day_part) {
            return Some(days + 25_569.0 + day);
        }
        part(11) * 3600.0 + part(14) * 60.0 + part(17)
    } else {
        0.0
    };
    Some(days + 25_569.0 + secs / 86_400.0)
}

/// Days since 1970-01-01 of an ISO date (for slider positions).
pub fn iso_days(s: &str) -> Option<f64> {
    if !is_iso_date(s) {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let m: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    Some(bicraft_locale::calendar::days_from_civil(y, m, d) as f64)
}

/// A data cell's value without its formatting, for a table's or matrix's Copy value (G190,
/// docs/dev/interface.md "Right-click menus"): a number as its shortest decimal with the culture's
/// decimal separator and no grouping, units, currency or percent sign; a date or date/time as
/// ISO 8601 (`2024-01-31`, with ` 13:45:00` when it has a time of day); text as it is; True or
/// False; a blank as nothing.
pub fn plain_cell(x: &Value, loc: &Locale) -> String {
    match x {
        Value::Null => String::new(),
        Value::Number(n) => match n.as_f64().filter(|f| f.is_finite()) {
            Some(f) => {
                let s = f.to_string();
                if loc.decimal == '.' {
                    s
                } else {
                    s.replace('.', &loc.decimal.to_string())
                }
            }
            None => n.to_string(),
        },
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::String(s) if is_iso_date(s) => {
            let day = s.get(0..10).unwrap_or(s);
            // (with the fraction of a second it has)
            let time = s
                .get(11..)
                .map(|t| t.trim_end_matches('Z'))
                .filter(|t| t.len() >= 8);
            match time.filter(|t| matches!(s.as_bytes().get(10), Some(b'T' | b' ')) && *t != "00:00:00") {
                Some(t) => format!("{day} {t}"),
                None => day.to_string(),
            }
        }
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Format string `f` as the renderer reads it: a named number format (`Currency`, `Percent`…) is the
/// custom one it stands for.
pub fn plain_format(f: String, loc: &Locale) -> String {
    bicraft_locale::cellformat::named_number(&f, loc.culture).unwrap_or(f)
}

/// The text of `n` under number format string `f`, drawn but for its groups of digits, when the renderer
/// rounds and writes it itself; `None` where it leaves the format string to `FORMAT`'s rules
/// ([`bicraft_locale::vb`]).
pub fn number_text_ungrouped(n: f64, f: &str, culture: &str) -> Option<String> {
    let loc = Locale {
        group: None,
        ..Locale::new(culture)
    };
    let col = ColFmt {
        fmt: plain_format(f.to_string(), &loc),
        kind: "measure".to_string(),
        data_type: "double".to_string(),
    };
    let f = col.fmt.as_str();
    let by_format = vb_number_format(f).is_some()
        || wants_full_format(f)
        || written_out(n, Some(&col), &loc).is_some()
        || by_its_section(n, f)
        || bicraft_locale::vb::is_date_format(f);
    (!by_format).then(|| fmt_val(n, Some(&col), &loc, false).replace(NB, " "))
}

/// Whether `n` is written by a section of its own of format string `f`: a negative value's, or that of
/// a value that may show as zero.
fn by_its_section(n: f64, f: &str) -> bool {
    (n < 0.0 || n < 1.0 && bicraft_locale::cellformat::sections(f) == 3) && has_negative_section(f)
}

/// The text value `x` of a field shows (a blank: empty), as a table's cell or a slicer's item
/// draws it: under format string `format`, of kind `kind` (`column`, `measure`, `aggregation`)
/// and data type `data_type` (TMSL's name), in culture `culture`. What the engine's search of a
/// slicer's values matches past those the snapshot gives (#35).
pub fn value_text(x: &Value, format: &str, kind: &str, data_type: &str, culture: &str) -> String {
    let loc = Locale::new(culture);
    let cf = ColFmt {
        fmt: plain_format(format.to_string(), &loc),
        kind: kind.to_string(),
        data_type: data_type.to_string(),
    };
    fmt_cell(x, Some(&cf), &loc, false)
}

/// Whole numbers from this one on are written digit by digit: a double's text has 15 of them, and past
/// 2^53 a double no longer holds them all.
pub const LONG_WHOLE: u64 = 1_000_000_000_000_000;

/// The text of a long whole number (an identifier of 16 to 19 digits, [`LONG_WHOLE`]), with all its
/// digits; `None` for a smaller one, or a format string `FORMAT` refuses.
fn fmt_big(n: i64, col: Option<&ColFmt>, loc: &Locale) -> Option<String> {
    use bicraft_locale::{number, vb};
    if n.unsigned_abs() < LONG_WHOLE {
        return None;
    }
    let f = col.map_or("", |c| c.fmt.trim());
    if !f.is_empty() {
        let f = &crate::chart_pack::gauge::scale_commas(f);
        let s = vb::format(vb::Value::Whole(n), f, loc.culture)?;
        let s = bicraft_locale::cellformat::without_bare_point(s, f, loc.culture.decimal);
        let own = loc.culture.group;
        return Some(match loc.group {
            Some(g) if g != own => s.replace(own, &g.to_string()),
            _ => s,
        });
    }
    // as a smaller number of the same column is written
    let int = col.is_some_and(|c| c.kind == "column" && c.data_type.to_ascii_lowercase().contains("int"));
    match loc.group {
        Some(g) if !int => {
            let sign = if n < 0 { "-" } else { "" };
            Some(format!(
                "{sign}{}",
                number::group(&n.unsigned_abs().to_string(), g)
            ))
        }
        _ => Some(n.to_string()),
    }
}

/// Most characters of a text drawn in a cell.
pub const CELL_CHARS: usize = 200;

/// A data cell as text.
pub fn fmt_cell(x: &Value, col: Option<&ColFmt>, loc: &Locale, abbrev: bool) -> String {
    if !abbrev && let Some(t) = x.as_i64().and_then(|n| fmt_big(n, col, loc)) {
        return t;
    }
    match x {
        Value::Null => String::new(),
        Value::Number(n) => n
            .as_f64()
            .map(|f| fmt_val(f, col, loc, abbrev))
            .unwrap_or_default(),
        Value::Bool(b) => {
            if *b {
                "True".into()
            } else {
                "False".into()
            }
        }
        Value::String(s) => {
            let typ = col.map_or("", |c| c.data_type.as_str()).to_ascii_lowercase();
            // a text is no day, whatever it reads as (a measure's moments may come as texts)
            if (typ == "string" || typ == "text") && s.len() <= 10 {
                return s.chars().take(CELL_CHARS).collect();
            }
            if let Some(t) = infinite(x).and_then(|x| loc.infinite(x)) {
                return t;
            }
            // a named date format (`Long Date`, `General Date`…), as the report's visuals write it
            if let Some(f) = col.map(|c| c.fmt.as_str())
                && let Some(x) = iso_serial(s)
                && let Some(d) = named_date(x, f, loc)
            {
                return d;
            }
            // a date/time with a date format string (a measure's `dd/MM/yyyy HH:mm`): that format
            // in the culture, as Desktop draws it
            if let Some(f) = col
                .map(|c| c.fmt.as_str())
                .filter(|f| bicraft_locale::vb::is_date_format(f))
                && let Some(x) = iso_serial(s)
                && let Some(d) = bicraft_locale::vb::format_date(x, f, loc.culture)
            {
                return d;
            }
            if is_iso_date(s)
                && (typ.is_empty() || typ.contains("date") || typ.contains("time"))
                && let Some(d) = fmt_date(s, loc)
            {
                return d;
            }
            s.chars().take(CELL_CHARS).collect()
        }
        _ => String::new(),
    }
}

/// A visual-scoped date format string (a projection's `format`, Desktop's Format pane › General ›
/// Data format) as Power BI's report visuals read it: a lowercase `m` is minutes wherever it
/// stands, an uppercase `M` the month. Power BI Desktop 2.160.1151.0 drew such a `d mmm yy` as
/// "31 000 26" and `dd/mm/yyyy` as "31/00/2026", while the same `dd/mm/yyyy` as the model's
/// format string gave "27/11/2026" (docs/formats/locales.md, "Visuals: a field's own date
/// format"). The result is for [`bicraft_locale::vb::format_date`], whose `n` is minutes: each
/// lowercase `m` outside quotes, escapes and `AM/PM` / `A/P` / `AMPM` becomes `n`.
pub fn visual_date_format(f: &str) -> std::borrow::Cow<'_, str> {
    const NAMED: [&str; 8] = [
        "general number",
        "general date",
        "long date",
        "medium date",
        "short date",
        "long time",
        "medium time",
        "short time",
    ];
    if !f.contains('m') || NAMED.contains(&f.trim().to_ascii_lowercase().as_str()) {
        return std::borrow::Cow::Borrowed(f);
    }
    let chars: Vec<char> = f.chars().collect();
    let mut out = String::with_capacity(f.len());
    let (mut i, mut quoted) = (0usize, false);
    while let Some(&c) = chars.get(i) {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && c == '\\' {
            out.push(c);
            if let Some(&n) = chars.get(i + 1) {
                out.push(n);
            }
            i += 2;
            continue;
        } else if !quoted {
            let rest: String = chars
                .get(i..)
                .unwrap_or_default()
                .iter()
                .take(5)
                .collect::<String>()
                .to_ascii_lowercase();
            if let Some(w) = ["am/pm", "ampm", "a/p"].iter().find(|w| rest.starts_with(**w)) {
                out.extend(chars.get(i..i + w.len()).unwrap_or_default());
                i += w.len();
                continue;
            }
            if c == 'm' {
                out.push('n');
                i += 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    std::borrow::Cow::Owned(out)
}

/// A named date / time format string as Desktop's visuals draw it: `General Date` is the short
/// date and the long time, midnight included ("01/12/2025 00:00:00" in fr-FR, Desktop 2.158),
/// unlike DAX `FORMAT`, which drops a midnight time.
/// Power BI Desktop 2.159.1231.0's Data format card writes .NET standard letters: `d` for Short
/// Date, `D`, `G`, `T`, `t` (docs/formats/sparklines.md).
fn named_date(x: f64, f: &str, loc: &Locale) -> Option<String> {
    let f = match f.trim() {
        "d" => "Short Date",
        "D" => "Long Date",
        "G" => "General Date",
        "T" => "Long Time",
        "t" => "Short Time",
        other => other,
    };
    let pattern = match f.to_ascii_lowercase().as_str() {
        "general date" => "ddddd ttttt",
        "long date" | "medium date" | "short date" | "long time" | "medium time" | "short time" => {
            return bicraft_locale::vb::format(bicraft_locale::vb::Value::Date(x), f, loc.culture);
        }
        _ => return None,
    };
    bicraft_locale::vb::format_date(x, pattern, loc.culture)
}

/// An OLE serial written with a named (`Short Date`, `d`…) or custom date format string, as the
/// report's visuals draw it; `None` when `f` is no date format.
pub(crate) fn serial_text(x: f64, f: &str, loc: &Locale) -> Option<String> {
    named_date(x, f, loc).or_else(|| {
        bicraft_locale::vb::is_date_format(f)
            .then(|| bicraft_locale::vb::format_date(x, f, loc.culture))
            .flatten()
    })
}

/// Whether a date format string writes a time of day (`General Date`, `Long Time`, `HH:mm`…).
pub(crate) fn has_time(f: &str) -> bool {
    let l = f.trim().to_ascii_lowercase();
    matches!(
        l.as_str(),
        "general date" | "g" | "long time" | "medium time" | "short time" | "t"
    ) || (!l.ends_with(" date") && (l.contains('h') || l.contains(':')))
}

/// What a measure's format string says of a number that one of BIcraft's own visuals writes short or on an axis:
/// its currency or its short unit, before or after it, and whether it is a percentage or a number of thousands.
/// The twin of `FormatUnit` in `crates/engine/src/spec_visual/spec.ts`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct FormatUnit {
    before: String,
    after: String,
    percent: bool,
    thousands: i32,
}

/// Most letters of a unit written at each tick of an axis: a longer text stays with the whole figures.
const UNIT: usize = 4;

/// The unit in `s`, a text of a format string, without the signs of a growth (`+0%;-0%`); `None` when it is none.
fn unit_in(s: &str) -> Option<String> {
    let s: String = s.chars().filter(|c| !matches!(c, '+' | '-')).collect();
    let known = |c: char| {
        c.is_alphabetic()
            || c.is_whitespace()
            || "%°./²³'’$¢£¤¥฿".contains(c)
            || ('\u{20a0}'..='\u{20cf}').contains(&c)
    };
    (s.trim().chars().count() <= UNIT && s.chars().all(known)).then_some(s)
}

impl FormatUnit {
    /// What format string `f` says in the culture of `lang`.
    pub fn of(f: &str, lang: &str) -> FormatUnit {
        let f: String = f.chars().take(200).collect();
        let shape = match f.trim().to_ascii_lowercase().as_str() {
            "" | "g" | "general" | "general number" | "scientific" => None,
            "currency" => {
                let c = &crate::visual_words::culture_of(lang).currency.positive;
                Some(bicraft_locale::vb::Shape {
                    before: c.prefix.to_string(),
                    after: c.suffix.to_string(),
                    ..Default::default()
                })
            }
            "percent" | "p" => bicraft_locale::vb::shape("0%"),
            _ => bicraft_locale::vb::shape(&crate::chart_pack::gauge::scale_commas(&mended(f.trim()))),
        };
        let Some(shape) = shape else {
            return FormatUnit::default();
        };
        let (before, after) = (unit_in(&shape.before), unit_in(&shape.after));
        // (a number of thousands whose unit is left out would be another number)
        if shape.thousands > 0 && (before.is_none() || after.is_none()) {
            return FormatUnit::default();
        }
        FormatUnit {
            before: before.unwrap_or_default(),
            after: after.unwrap_or_default(),
            percent: shape.percent,
            thousands: i32::try_from(shape.thousands).unwrap_or(0).min(5),
        }
    }

    /// One that writes `after` after each number.
    pub fn after(after: String) -> FormatUnit {
        FormatUnit {
            after,
            ..FormatUnit::default()
        }
    }

    /// Whether the format counts otherwise than the number: in percent, in thousands. Display units do not go with it.
    pub fn counts(&self) -> bool {
        self.percent || self.thousands > 0
    }

    /// Whether its unit is a word (`GWh`).
    pub fn worded(&self) -> bool {
        let letters = |u: &str| u.chars().any(char::is_alphabetic);
        letters(&self.before) || letters(&self.after)
    }

    /// `v` as the format counts it: in percent, in thousands.
    pub fn count(&self, v: f64) -> f64 {
        let v = if self.percent { v * 100.0 } else { v };
        v / 1000f64.powi(self.thousands)
    }

    /// `s`, a number, with its unit; the sign of a negative one comes first.
    pub fn wrap(&self, s: &str) -> String {
        match s.strip_prefix('-') {
            Some(rest) => format!("-{}{rest}{}", self.before, self.after),
            None => format!("{}{s}{}", self.before, self.after),
        }
    }

    /// `v` written short, as the labels of a line are: a percentage or a number of thousands with its format `f`.
    pub fn short(&self, v: f64, f: &str, lang: &str) -> String {
        if self.percent || self.thousands > 0 {
            return number_label(v, f, lang);
        }
        self.wrap(&crate::chart_pack::compact(v, None, lang))
    }

    /// `v` in the display units and decimals of `t` when they are set, else `whole`, as its format writes it.
    pub fn label(&self, t: &crate::spec::TextOpts, v: f64, most: f64, lang: &str, whole: String) -> String {
        use crate::spec::{fmt_fixed, local_num, unit_text};
        if t.units.is_none() && t.decimals.is_none() {
            return whole;
        }
        if self.percent || (self.thousands > 0 && t.units.is_none()) {
            // (a share of a million is no share)
            return match t.decimals {
                Some(d) => self.wrap(&local_num(&fmt_fixed(self.count(v), d), lang)),
                None => whole,
            };
        }
        let s = unit_text(t, v, most, lang, String::new());
        // (without display units the number is alone but for its currency: that is how one drops `GWh`)
        let alone = t.units == Some(1.0) && self.worded();
        if alone || self.thousands > 0 {
            s
        } else {
            self.wrap(&s)
        }
    }

    /// Tick `v` of an axis whose ticks are `step` apart, in the units and decimals of `t`; `short`: in
    /// thousands or millions when it is large.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &self,
        t: &crate::spec::TextOpts,
        v: f64,
        step: f64,
        most: f64,
        lang: &str,
        short: bool,
    ) -> String {
        use crate::spec::{fmt_fixed, local_num, tick_decimals};
        let (x, d) = (self.count(v), tick_decimals(self.count(step)));
        let s = if short && self.thousands == 0 {
            crate::chart_pack::compact(x, Some(d), lang)
        } else {
            local_num(&fmt_fixed(x, d), lang)
        };
        self.label(t, v, most, lang, self.wrap(&s))
    }
}

/// A number as BIcraft's own visuals write it under format string `format` (scaling commas, quoted and
/// escaped text, sections, names: [`crate::chart_pack::gauge::full_format`]) in the culture of `lang`. The twin of the
/// runtime's `formatNumber` (`crates/engine/src/visual_runtime/format.ts`), held equal by the engine's tests.
pub fn number_label(v: f64, format: &str, lang: &str) -> String {
    let loc = Locale::new(crate::visual_words::culture_of(lang).name);
    let f: String = format.chars().take(200).collect();
    let f = match f.trim().to_ascii_lowercase().as_str() {
        "" | "g" | "general" => "General Number".to_string(),
        "f" => "0.00".to_string(),
        "n" => "#,0.00".to_string(),
        "p" => "0.00%".to_string(),
        _ => mended(f.trim()),
    };
    use crate::chart_pack::gauge::{scale_commas, written};
    if bicraft_locale::vb::writes_moment(&f) {
        // (a number that is no date is written as a number)
        let moment = written(v, &f, &loc);
        return moment.or_else(|| written(v, "", &loc)).unwrap_or_default();
    }
    let text = written(v, &scale_commas(&f), &loc).unwrap_or_default();
    bicraft_locale::cellformat::without_bare_point(text, &f, loc.culture.decimal)
}

/// Format string `f` without what `FORMAT` refuses: a quote is closed, a last `\` left out, an
/// exponent without digits is text, and what comes after the third section is left out.
fn mended(f: &str) -> String {
    let (mut out, mut quoted, mut digit, mut parts) = (String::new(), false, false, 1);
    let mut chars = f.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            _ if quoted => {}
            '\\' => {
                if let Some(next) = chars.next() {
                    out.extend([c, next]);
                }
                continue;
            }
            ';' => {
                parts += 1;
                digit = false;
                if parts > 3 {
                    break;
                }
            }
            '0' | '#' | '.' => digit = true,
            'E' | 'e'
                if digit
                    && matches!(chars.peek(), Some('+' | '-'))
                    && !matches!(chars.clone().nth(1), Some('0' | '#')) =>
            {
                out.push('\\');
            }
            _ => {}
        }
        out.push(c);
    }
    if quoted {
        out.push('"');
    }
    out
}

/// A date label of BIcraft's custom visuals: milliseconds since 1970-01-01 (the value's own
/// clock) written with its column's format string in the culture of the visuals' language, a named
/// format as the report's visuals draw it, else a date/time format string by the DAX `FORMAT`
/// rules. `None` when the format is empty or not a date one, or the date is outside years
/// 100–9999 (the layout keeps its own text). The TypeScript twin is `dateLabel` in
/// `crates/engine/src/visual_runtime/format.ts`; the engine's tests hold both equal.
pub fn date_label(ms: f64, format: &str, lang: &str) -> Option<String> {
    let f = format.trim();
    if f.is_empty() || !ms.is_finite() {
        return None;
    }
    let loc = Locale::new(crate::visual_words::culture_of(lang).name);
    let x = ms / 86_400_000.0 + 25_569.0;
    bicraft_locale::datefmt::DateParts::from_serial(x)?;
    named_date(x, f, &loc).or_else(|| {
        bicraft_locale::vb::is_date_format(f)
            .then(|| bicraft_locale::vb::format_date(x, f, loc.culture))
            .flatten()
    })
}

/// Short month name (fake data only).
pub fn month_name(i: usize, loc: &Locale) -> &'static str {
    loc.culture.months_abbr.get(i % 12).copied().unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(fmt: &str) -> ColFmt {
        ColFmt {
            fmt: fmt.into(),
            kind: "measure".into(),
            data_type: "double".into(),
        }
    }

    /// A measure whose format is the named `Currency` is drawn with the sign of its culture (G517).
    #[test]
    fn the_named_currency_format_draws_its_sign() {
        for (culture, sign) in [("fr-FR", "€"), ("en-US", "$"), ("ja-JP", "¥")] {
            let loc = Locale::new(culture);
            for n in [1234.5, -7.25, 0.0] {
                let s = fmt_val(n, Some(&col("Currency")), &loc, false);
                assert!(
                    s.contains(sign) && s.contains(|c: char| c.is_ascii_digit()),
                    "{culture} {s}"
                );
            }
        }
    }

    /// An amount keeps the sign of its currency under display units, whichever the culture writes: a word
    /// (`kr`, `zł`), several characters (`R$`) or a sign of another script.
    #[test]
    fn an_amount_keeps_its_sign_under_display_units() {
        for l in bicraft_locale::Locale::all() {
            let loc = Locale::new(l.name);
            let sign = l.currency.symbol;
            let c = col(&plain_format("Currency".into(), &loc));
            for n in [1_234_567.0, -1_234_567.0] {
                let units = Some(1000.0);
                for s in [
                    fmt_val(n, Some(&c), &loc, true),
                    fmt_label(n, Some(&c), &loc, units, None),
                    fmt_label(n, Some(&c), &loc, units, Some(1)),
                    fmt_kpi(n, Some(&c), &loc, units, None),
                    axis_fmt(0.0, n, n / 4.0, Some(&c), &loc)(n),
                ] {
                    assert_eq!(s.matches(sign).count(), 1, "{} {sign}: {s}", l.name);
                    assert!(s.contains('K') || s.contains('M'), "{} {s}", l.name);
                }
            }
        }
        // a word that is no currency is still left out
        let en = Locale::new("en-US");
        assert_eq!(fmt_val(1500.0, Some(&col("0 \"units\"")), &en, true), "2K");
    }

    #[test]
    fn kpi_indicator_units_follow_desktop() {
        // Desktop 2.158 on `oracle-gen kpis` (fr-FR); U+00A0 groups as the renderer writes them
        let fr = Locale::new("fr-FR");
        let k = |f: &str, n: f64, u: Option<f64>, p: Option<usize>| {
            fmt_kpi(n, Some(&col(f)), &fr, u, p).replace('\u{a0}', " ")
        };
        // auto units only with two decimals or more, or no format string
        assert_eq!(k("#,0", 78_270.25, None, None), "78 270");
        assert_eq!(k("#,0.0", 7_827_025.0, None, None), "7 827 025,0");
        assert_eq!(k("#,0.00", 78_270.25, None, None), "78,27K");
        assert_eq!(k("#,0.00", 950.5, None, None), "950,50");
        assert_eq!(k("#,0.000", 7_827_025.0, None, None), "7,827M");
        assert_eq!(k("#,0.###", 78_270.25, None, None), "78,27K");
        assert_eq!(k("", 950.5, None, None), "950,50");
        assert_eq!(k("", 7_827.4, None, None), "7,83K");
        assert_eq!(k("0.0%", 950.5, None, None), "95050,0%");
        // literal ends lose their spaces when scaled
        assert_eq!(k("#,0.00 €", 78_270.25, None, None), "78,27K€");
        assert_eq!(k("#,0.00 \"u\"", 7_827_025.0, None, None), "7,83Mu");
        // set units and precision
        assert_eq!(k("#,0", 78_270.25, Some(1000.0), None), "78,27K");
        assert_eq!(k("#,0", 78_270.25, Some(0.0), None), "78 270");
        assert_eq!(k("#,0", 78_270.25, None, Some(2)), "78 270");
        assert_eq!(k("#,0.00", 78_270.25, Some(1.0), None), "78 270,25");
        assert_eq!(k("#,0.00", 78_270.25, None, Some(0)), "78K");
        assert_eq!(k("#,0.00", 7_827_025.0, None, Some(1)), "7,8M");
        assert_eq!(k("#,0", 7_827_025.0, Some(1000.0), Some(1)), "7 827,0K");
        assert!(fmt_kpi(f64::NAN, None, &fr, None, None).is_empty());
    }

    #[test]
    fn a_negative_amount_puts_its_sign_before_a_leading_currency() {
        // the VB `FORMAT` rules (and Power BI's visuals) write -40 under `$#,0.00` as "-$40.00",
        // with the sign before the currency symbol, not "$-40.00"
        let en = Locale::new("en-US");
        assert_eq!(fmt_val(-40.0, Some(&col("\\$#,0.00")), &en, false), "-$40.00");
        assert_eq!(fmt_val(40.0, Some(&col("\\$#,0.00")), &en, false), "$40.00");
        assert_eq!(fmt_val(-1_500.0, Some(&col("\\$#,0")), &en, true), "-$2K");
        assert_eq!(
            fmt_label(-40.0, Some(&col("\\$#,0.00")), &en, Some(1.0), Some(1)),
            "-$40.0"
        );
        // a trailing currency keeps the sign at the front already
        let fr = Locale::new("fr-FR");
        assert_eq!(
            fmt_val(-40.0, Some(&col("#,0.00 €")), &fr, false).replace('\u{a0}', " "),
            "-40,00 €"
        );
    }

    #[test]
    fn numbers_by_culture() {
        let en = Locale::new("en-US");
        assert_eq!(en.number(1234567.891, 0, 2, true), "1,234,567.89");
        assert_eq!(en.number(0.125, 0, 2, true), "0.13");
        assert_eq!(en.number(-0.001, 0, 2, true), "0");
        assert_eq!(en.number(999.996, 0, 2, true), "1,000");
        let fr = Locale::new("fr-FR");
        // a sum just under a half rounds down (Power BI Desktop 2.160.1151.0 drew the retail
        // template's 371160.4999999999 € under `#,0 €` one unit lower than a rounding of
        // "371160.500" would); a value whose shortest decimal form is a half rounds up
        assert_eq!(en.number(371160.4999999999, 0, 0, true), "371,160");
        assert_eq!(en.number(220429.49999999988, 0, 0, true), "220,429");
        assert_eq!(en.number(2.5, 0, 0, true), "3");
        assert_eq!(en.number(2.675, 0, 2, true), "2.68");
        assert_eq!(en.number(1e20, 0, 1, true), "100,000,000,000,000,000,000");
        // Desktop's visuals group French numbers with U+00A0 (its DOM text)
        assert_eq!(fr.number(1234.5, 2, 2, true), "1\u{a0}234,50");
        // percent sign and display units as Desktop 2.158 draws them for a French model
        assert_eq!(fr.percent(0.256, 1, 1), "25,6%");
        assert_eq!(fr.units[1], "M");
        let pc = |f: &str, n: f64| {
            let c = ColFmt {
                fmt: f.into(),
                ..ColFmt::default()
            };
            fmt_val(n, Some(&c), &fr, true)
        };
        assert_eq!(pc("0.0%", 0.38), "38,0%");
        assert_eq!(pc("+#,0.0 %;-#,0.0 %;0.0 %", 0.304), "+30,4\u{a0}%");
        assert_eq!(pc("#,0", 912_000.0), "912K");
        // a date-time measure with its date format string (pea, item a)
        let dt = ColFmt {
            fmt: "dd/MM/yyyy HH:mm".into(),
            kind: "measure".into(),
            data_type: "string".into(),
        };
        assert_eq!(
            fmt_cell(&Value::String("2026-09-25T16:31:22".into()), Some(&dt), &fr, true),
            "25/09/2026 16:31"
        );
        let de = Locale::new("de-DE");
        assert_eq!(de.units[1], "M");
        assert_eq!(month_name(2, &de), Locale::new("de").culture.months_abbr[2]);
        // unknown and empty cultures are en-US, never the invariant one
        assert_eq!(Locale::new("").culture.name, "en-US");
        assert_eq!(Locale::new("xx-YY").number(1234.5, 1, 1, true), "1,234.5");
        assert_eq!(Locale::new("invariant").culture.name, "en-US");
        assert_eq!(Locale::new(&"x".repeat(10_000)).culture.name, "en-US");
        let es = Locale::new("es-ES");
        assert_eq!(es.number(1234.0, 0, 0, true), "1234");
        assert_eq!(es.number(12345.0, 0, 0, true), "12.345");
    }

    #[test]
    fn values_and_axes() {
        let en = Locale::new("en-US");
        assert_eq!(fmt_val(1234.0, None, &en, true), "1.23K");
        assert_eq!(fmt_val(1234.0, None, &en, false), "1,234");
        assert_eq!(fmt_val(0.256, Some(&col("0.0%")), &en, false), "25.6%");
        assert_eq!(fmt_val(12.5, Some(&col("\\$#,0.00")), &en, false), "$12.50");
        assert_eq!(fmt_val(0.064, Some(&col("+0.0%;-0.0%")), &en, false), "+6.4%");
        assert_eq!(
            fmt_label(417_736.0, Some(&col("#,0")), &en, Some(1.0), None),
            "417,736"
        );
        assert_eq!(
            fmt_label(417_736.0, Some(&col("#,0")), &en, Some(1e6), Some(2)),
            "0.42M"
        );
        assert_eq!(fmt_label(417_736.0, Some(&col("#,0")), &en, None, None), "418K");
        assert_eq!(fmt_val(-0.037, Some(&col("+0.0%;-0.0%")), &en, false), "-3.7%");
        // axis display units: thousands from 10 000, millions from 100 000, uniform decimals
        assert_eq!(axis_fmt(0.0, 300_000.0, 100_000.0, None, &en)(0.0), "0.0M");
        assert_eq!(axis_fmt(0.0, 80_000.0, 10_000.0, None, &en)(50_000.0), "50K");
        assert_eq!(
            fmt_val(12.5, Some(&col("#,0.00 €")), &Locale::new("fr-FR"), false),
            "12,50\u{a0}€"
        );
        let f = axis_fmt(0.0, 40000.0, 10000.0, None, &en);
        assert_eq!(f(20000.0), "20K");
        let f = axis_fmt(0.0, 1.0, 0.25, None, &en);
        assert_eq!(f(0.25), "0.25");
    }

    /// R6, R7: labels with display units "none" keep the whole format string (scaling commas,
    /// signed sections); a quoted currency symbol takes no space it does not have.
    #[test]
    fn labels_keep_the_format_string() {
        let en = Locale::new("en-US");
        let col = |f: &str| ColFmt {
            fmt: f.into(),
            kind: "measure".into(),
            data_type: "double".into(),
        };
        let signed = "+0;\u{2212}0;0";
        assert_eq!(
            fmt_label(13_463_014.0, Some(&col("#,0,")), &en, Some(1.0), None),
            "13,463"
        );
        assert_eq!(
            fmt_label(13_463_014.0, Some(&col("#,0,")), &en, Some(1.0), Some(0)),
            "13,463"
        );
        assert_eq!(fmt_label(30.0, Some(&col(signed)), &en, Some(1.0), None), "+30");
        assert_eq!(
            fmt_label(-12.0, Some(&col(signed)), &en, Some(1.0), None),
            "\u{2212}12"
        );
        assert_eq!(
            fmt_label(30.0, Some(&col(signed)), &en, Some(1.0), Some(0)),
            "+30"
        );
        assert_eq!(fmt_val(371_161.0, Some(&col("\"€\"#,0")), &en, false), "€371,161");
        assert_eq!(
            fmt_val(371_161.0, Some(&col("#,0 \"€\"")), &en, false),
            "371,161\u{a0}€"
        );
        assert_eq!(
            fmt_label(371_161.0, Some(&col("\"€\"#,0")), &en, None, None),
            "€371K"
        );
    }

    #[test]
    fn dates() {
        assert_eq!(
            fmt_date("2025-01-31", &Locale::new("en-US")).as_deref(),
            Some("01/31/2025")
        );
        assert_eq!(
            fmt_date("2025-01-31T14:05:00", &Locale::new("fr-FR")).as_deref(),
            Some("31/01/2025 14:05")
        );
        assert_eq!(fmt_date("2025-13-01", &Locale::new("en-US")), None);
        // a Thai year is of the Buddhist era
        assert_eq!(
            fmt_date("2025-01-31", &Locale::new("th-TH")).as_deref(),
            Some("31/01/2568")
        );
        assert_eq!(
            fmt_date("2025-01-31", &Locale::new("ja-JP")).as_deref(),
            Some("2025/01/31")
        );
        assert_eq!(
            fmt_date("2025-01-31T14:05", &Locale::new("en-US")).as_deref(),
            Some("01/31/2025, 02:05 PM")
        );
        assert_eq!(iso_days("1970-01-02"), Some(1.0));
        assert_eq!(
            fmt_cell(&Value::from("2025-02-03"), None, &Locale::new("de-DE"), false),
            "03.02.2025"
        );
    }

    /// Power BI Desktop 2.160.1151.0: a field's own (visual-scoped) date format reads a lowercase
    /// `m` as minutes ("31 000 26" for `d mmm yy`, "31/00/2026" for `dd/mm/yyyy`); the model's
    /// format string keeps the month ("27/11/2026" for `dd/mm/yyyy`).
    #[test]
    fn lowercase_m_is_minutes_in_a_visuals_own_format() {
        let date = |f: &str, tag: &str| {
            let c = ColFmt {
                fmt: f.into(),
                kind: "column".into(),
                data_type: "dateTime".into(),
            };
            fmt_cell(
                &Value::from("2026-10-31T00:00:00"),
                Some(&c),
                &Locale::new(tag),
                false,
            )
        };
        assert_eq!(date(&visual_date_format("d mmm yy"), "en-US"), "31 000 26");
        assert_eq!(date(&visual_date_format("dd/mm/yyyy"), "fr-FR"), "31/00/2026");
        assert_eq!(date(&visual_date_format("dd/MM/yyyy"), "fr-FR"), "31/10/2026");
        assert_eq!(date("dd/mm/yyyy", "fr-FR"), "31/10/2026");
        // named formats, AM/PM and quoted text keep their letters
        assert_eq!(visual_date_format("Short Time"), "Short Time");
        assert_eq!(visual_date_format("h:mm AM/PM \"m\""), "h:nn AM/PM \"m\"");
    }

    /// The Data format card's scientific and General formats go through the VB `FORMAT` rules;
    /// the others keep the renderer's own formatting.
    #[test]
    fn scientific_and_general_formats() {
        let en = Locale::new("en-US");
        assert_eq!(fmt_val(12345.0, Some(&col("0.00E+00")), &en, false), "1.23E+04");
        assert_eq!(fmt_val(-0.5, Some(&col("0.0E+00")), &en, false), "-5.0E-01");
        assert_eq!(fmt_val(1234.5, Some(&col("General")), &en, false), "1234.5");
        assert_eq!(vb_number_format("\"E+\"0"), None);
        assert_eq!(vb_number_format("#,0.00"), None);
        assert_eq!(fmt_val(1234.5, Some(&col("#,0.0")), &en, false), "1,234.5");
    }

    /// A cell or tooltip value under a format string with scaling commas (before the decimal
    /// point or right after the last decimal) or literal text takes the whole format string.
    #[test]
    fn cells_take_scaling_commas_and_literal_text() {
        let en = Locale::new("en-US");
        let fr = Locale::new("fr-FR");
        let cell = |n: f64, f: &str, l: &Locale| fmt_cell(&json_num(n), Some(&col(f)), l, false);
        assert_eq!(cell(1_234_567.0, "#,0.0,\"K\"", &en), "1,234.6K");
        assert_eq!(cell(1_234_567.0, "#,##0,\"K\"", &en), "1,235K");
        assert_eq!(cell(7_500_000.0, "0,,\"M\"", &en), "8M");
        assert_eq!(cell(-7_433_915.0, "$#,0.00,,\"M\"", &en), "-$7.43M");
        assert_eq!(cell(1_234_567.0, "#,0.0,\"K\"", &fr), "1\u{a0}234,6K");
        assert_eq!(cell(1234.0, "#,0 \"units\"", &en), "1,234 units");
        assert_eq!(cell(12.0, "0\\h", &en), "12h");
        // a currency or a grouping comma alone keeps the renderer's own path
        assert_eq!(cell(1234.5, "#,0.00", &en), "1,234.50");
        assert_eq!(cell(12.5, "#,0.00 \"€\"", &fr), "12,50\u{a0}€");
        assert_eq!(cell(-40.0, "\\$#,0.00", &en), "-$40.00");
    }

    fn json_num(n: f64) -> Value {
        serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number)
    }

    /// The format strings Power BI Desktop 2.159.1231.0's Data format card writes
    /// (docs/formats/sparklines.md): `G` (General), `0.00E+000` (Scientific), `d` (a date's Short
    /// Date), and three-section currencies.
    #[test]
    fn desktop_data_format_strings() {
        let en = Locale::new("en-US");
        let fr = Locale::new("fr-FR");
        assert_eq!(fmt_val(1234.5, Some(&col("G")), &en, false), "1234.5");
        assert_eq!(fmt_val(12345.0, Some(&col("0.00E+000")), &en, false), "1.23E+004");
        let usd = col("\\$#,0.00;(\\$#,0.00);\\$#,0.00");
        assert_eq!(fmt_val(1234.5, Some(&usd), &en, false), "$1,234.50");
        assert_eq!(fmt_val(-5.0, Some(&usd), &en, false), "($5.00)");
        let eur = col("#,0.0 \"€\";-#,0.0 \"€\";#,0.0 \"€\"");
        // the renderer keeps the space before a symbol unbreakable
        assert_eq!(fmt_val(10.0, Some(&eur), &fr, false), "10,0\u{a0}€");
        let day = |f: &str, l: &Locale| {
            let mut c = col(f);
            c.data_type = "dateTime".into();
            fmt_cell(&Value::from("2025-01-15T00:00:00"), Some(&c), l, false)
        };
        assert_eq!(day("d", &fr), "15/01/2025");
        assert_eq!(day("d", &en), "1/15/2025");
    }

    /// An identifier of 19 digits in a table or a slicer is written with all of them.
    #[test]
    fn a_cell_keeps_the_digits_of_a_large_whole_number() {
        let en = Locale::new("en-US");
        let id = Value::from(1_234_567_890_123_456_789i64);
        let mut c = col("");
        c.kind = "column".into();
        c.data_type = "int64".into();
        assert_eq!(fmt_cell(&id, Some(&c), &en, false), "1234567890123456789");
        c.fmt = "0".into();
        assert_eq!(fmt_cell(&id, Some(&c), &en, false), "1234567890123456789");
        let sum = |f: &str, l: &str| fmt_cell(&id, Some(&col(f)), &Locale::new(l), false);
        assert_eq!(sum("#,0", "en-US"), "1,234,567,890,123,456,789");
        assert_eq!(sum("", "de-DE"), "1.234.567.890.123.456.789");
        assert_eq!(sum("#,0", "de-DE"), "1.234.567.890.123.456.789");
    }
}
