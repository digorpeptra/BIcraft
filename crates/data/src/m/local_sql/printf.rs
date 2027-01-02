//! SQLite's `printf` (`format`): the conversions reports use, `%d`, `%s`, `%f`, `%x` and `%%` with their flags, width
//! and precision, from SQLite's *Built-in printf()* page (docs/formats/local-sql.md, *Functions*). Any other is
//! refused by name.
//!
//! Role: evaluate value sql

use super::funcs::{MAX_TEXT_BYTES, too_long};
use super::val::{VRes, Val, sqlite_prefix, sqlite_text};

#[derive(Default)]
struct Spec {
    left: bool,
    zero: bool,
    plus: bool,
    space: bool,
    comma: bool,
    width: usize,
    precision: Option<usize>,
}

fn refused(what: &str) -> String {
    format!("BIcraft's SQL subset does not run the printf conversion {what} of SQLite.")
}

/// A value as an integer, as SQLite reads one: the number a text starts with, a real cut toward zero.
fn integer(v: &Val) -> VRes<i64> {
    Ok(match v {
        Val::Null => 0,
        Val::Int(i, ..) => i64::try_from(*i).unwrap_or_default(),
        // (the cast holds at the ends of the range, as SQLite's does)
        Val::Real(f) => *f as i64,
        Val::Text(t) => return integer(&sqlite_prefix(t).0),
        _ => return Err(refused("of a BLOB")),
    })
}

fn real(v: &Val) -> VRes<f64> {
    Ok(match v {
        Val::Null => 0.0,
        Val::Int(i, ..) => *i as f64,
        Val::Real(f) => *f,
        Val::Text(t) => return real(&sqlite_prefix(t).0),
        _ => return Err(refused("of a BLOB")),
    })
}

/// `x` with `places` digits after the point: SQLite keeps 16 significant digits at most, and rounds a half up, once.
fn fixed(x: f64, places: usize) -> String {
    /// Significant digits SQLite prints without its `!` flag.
    const MOST: usize = 16;
    let (digits, exp) = match format!("{x:.25e}").split_once('e') {
        Some((m, e)) => (m.replace('.', ""), e.parse::<i64>().unwrap_or(0)),
        None => return String::new(),
    };
    let mut digits: Vec<u8> = digits.bytes().collect();
    // how many of the digits stand before the last place
    let places_i = i64::try_from(places).unwrap_or(i64::MAX);
    let kept = exp.saturating_add(1).saturating_add(places_i);
    let mut point = exp.saturating_add(1);
    if let Ok(kept) = usize::try_from(kept).map(|n| n.min(MOST)) {
        let up = digits.get(kept).is_some_and(|d| *d >= b'5');
        digits.truncate(kept);
        if up {
            let mut carry = true;
            for d in digits.iter_mut().rev() {
                if *d == b'9' {
                    *d = b'0';
                } else {
                    *d += 1;
                    carry = false;
                    break;
                }
            }
            if carry {
                digits.insert(0, b'1');
                point = point.saturating_add(1);
            }
        }
    } else {
        digits.clear();
    }
    let at = |place: i64| -> char {
        usize::try_from(place)
            .ok()
            .and_then(|i| digits.get(i))
            .map_or('0', |d| char::from(*d))
    };
    let mut out = String::new();
    match point {
        1.. => (0..point).for_each(|i| out.push(at(i))),
        _ => out.push('0'),
    }
    if places > 0 {
        out.push('.');
        (0..places_i).for_each(|i| out.push(at(point.saturating_add(i))));
    }
    out
}

/// Commas between the thousands of a number without its sign.
fn with_commas(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() * 4 / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Spec {
    /// A number, its sign apart, in its width.
    fn number(&self, sign: &str, body: String) -> String {
        let width = self.width.saturating_sub(sign.len());
        match (self.left, self.zero) {
            (true, _) => format!("{sign}{body}{}", " ".repeat(width.saturating_sub(body.len()))),
            (_, true) => format!("{sign}{}{body}", "0".repeat(width.saturating_sub(body.len()))),
            _ => format!("{}{sign}{body}", " ".repeat(width.saturating_sub(body.len()))),
        }
    }

    fn sign(&self, negative: bool) -> &'static str {
        match (negative, self.plus, self.space) {
            (true, ..) => "-",
            (_, true, _) => "+",
            (_, _, true) => " ",
            _ => "",
        }
    }
}

/// `printf(format, …)`; a value that is not given is zero, or an empty text.
pub(crate) fn printf(format: &str, args: &[Val]) -> VRes<String> {
    /// Widest field: SQLite's own limit is the longest text.
    const MAX_WIDTH: usize = 10_000;
    let mut out = String::new();
    let mut args = args.iter();
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut s = Spec::default();
        while let Some(f) = chars.next_if(|c| matches!(c, '-' | '0' | '+' | ' ' | ',')) {
            match f {
                '-' => s.left = true,
                '0' => s.zero = true,
                '+' => s.plus = true,
                ' ' => s.space = true,
                _ => s.comma = true,
            }
        }
        let number = |chars: &mut std::iter::Peekable<std::str::Chars<'_>>| -> VRes<Option<usize>> {
            let mut n: Option<usize> = None;
            while let Some(d) = chars.next_if(char::is_ascii_digit) {
                let d = usize::from(d as u8 - b'0');
                n = Some(n.unwrap_or(0).saturating_mul(10).saturating_add(d));
            }
            match n {
                Some(n) if n > MAX_WIDTH => Err(refused(&format!("with a width of {n}"))),
                n => Ok(n),
            }
        };
        s.width = number(&mut chars)?.unwrap_or(0);
        if chars.next_if_eq(&'.').is_some() {
            s.precision = Some(number(&mut chars)?.unwrap_or(0));
        }
        let Some(kind) = chars.next() else {
            return Err(refused("% at the end"));
        };
        let null = Val::Null;
        match kind {
            '%' => out.push('%'),
            'd' | 'i' => {
                if s.precision.is_some() {
                    return Err(refused("%.Nd"));
                }
                if s.comma && s.zero {
                    return Err(refused("%0,d"));
                }
                let n = integer(args.next().unwrap_or(&null))?;
                let digits = n.unsigned_abs().to_string();
                let body = if s.comma { with_commas(&digits) } else { digits };
                out.push_str(&s.number(s.sign(n < 0), body));
            }
            'x' | 'X' if s.precision.is_none() && !s.comma => {
                let n = integer(args.next().unwrap_or(&null))?;
                let body = if kind == 'x' {
                    format!("{n:x}")
                } else {
                    format!("{n:X}")
                };
                out.push_str(&s.number("", body));
            }
            'f' if !s.comma => {
                let x = real(args.next().unwrap_or(&null))?;
                if !x.is_finite() {
                    return Err(refused("%f of an infinite value"));
                }
                let body = fixed(x.abs(), s.precision.unwrap_or(6).min(MAX_WIDTH));
                out.push_str(&s.number(s.sign(x < 0.0), body));
            }
            's' => {
                let t = match args.next() {
                    None | Some(Val::Null) => None,
                    Some(v) => sqlite_text(v)?,
                };
                let t = t.as_deref().unwrap_or("");
                if !t.is_ascii() && (s.width > 0 || s.precision.is_some()) {
                    return Err(refused("%s with a width, of a text that is not ASCII,"));
                }
                let t = t.get(..s.precision.unwrap_or(t.len()).min(t.len())).unwrap_or(t);
                let pad = " ".repeat(s.width.saturating_sub(t.len()));
                let (before, after) = if s.left {
                    ("", pad.as_str())
                } else {
                    (pad.as_str(), "")
                };
                out.push_str(before);
                out.push_str(t);
                out.push_str(after);
            }
            k => return Err(refused(&format!("%{k}"))),
        }
        if out.len() > MAX_TEXT_BYTES {
            return too_long();
        }
    }
    Ok(out)
}
