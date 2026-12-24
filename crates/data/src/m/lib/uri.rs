//! `Uri.Parts` and `Uri.Combine` (G108, 2026-11-30): an absolute URI cut into its parts, and a
//! relative reference resolved against a base URI by the steps of RFC 3986 section 5.2. The
//! behaviour is noted in `docs/formats/data-sources.md` ("Added in G108"); not compared with
//! Desktop.

use std::rc::Rc;

use super::{Builtin, arg, b, text};
use crate::m::eval::Interp;
use crate::m::value::{Record, Res, Value, expr_err};

pub(crate) static FUNCS: &[Builtin] = &[b("Uri.Parts", 1, 1, parts), b("Uri.Combine", 2, 2, combine)];

/// The five components of a URI reference (RFC 3986 section 3).
#[derive(Debug, Default, Clone)]
struct Ref {
    scheme: Option<String>,
    authority: Option<String>,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

fn split(s: &str) -> Ref {
    let mut r = Ref::default();
    let mut rest = s;
    if let Some(i) = rest.find(['#']) {
        r.fragment = rest.get(i + 1..).map(str::to_string);
        rest = rest.get(..i).unwrap_or("");
    }
    if let Some(i) = rest.find('?') {
        r.query = rest.get(i + 1..).map(str::to_string);
        rest = rest.get(..i).unwrap_or("");
    }
    if let Some(i) = rest.find(':') {
        let scheme = rest.get(..i).unwrap_or("");
        let valid = scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if valid {
            r.scheme = Some(scheme.to_ascii_lowercase());
            rest = rest.get(i + 1..).unwrap_or("");
        }
    }
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find('/').unwrap_or(after.len());
        r.authority = after.get(..end).map(str::to_string);
        rest = after.get(end..).unwrap_or("");
    }
    r.path = rest.to_string();
    r
}

/// RFC 3986 section 5.2.4.
fn remove_dot_segments(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let absolute = path.starts_with('/');
    let segments: Vec<&str> = path.split('/').collect();
    let last = segments.len().saturating_sub(1);
    let mut trailing = false;
    for (i, seg) in segments.iter().enumerate() {
        if i == 0 && absolute {
            continue;
        }
        match *seg {
            "." => trailing = i == last,
            ".." => {
                out.pop();
                trailing = i == last;
            }
            s => {
                out.push(s);
                trailing = false;
            }
        }
    }
    let mut s = String::new();
    if absolute {
        s.push('/');
    }
    s.push_str(&out.join("/"));
    if trailing && !s.ends_with('/') {
        s.push('/');
    }
    s
}

/// RFC 3986 section 5.2.3.
fn merge(base: &Ref, path: &str) -> String {
    if base.authority.is_some() && base.path.is_empty() {
        return format!("/{path}");
    }
    match base.path.rfind('/') {
        Some(i) => format!("{}{path}", base.path.get(..=i).unwrap_or("")),
        None => path.to_string(),
    }
}

fn resolve(base: &Ref, r: &Ref) -> Ref {
    if r.scheme.is_some() {
        return Ref {
            path: remove_dot_segments(&r.path),
            ..r.clone()
        };
    }
    let mut t = Ref {
        scheme: base.scheme.clone(),
        fragment: r.fragment.clone(),
        ..Ref::default()
    };
    if r.authority.is_some() {
        t.authority = r.authority.clone();
        t.path = remove_dot_segments(&r.path);
        t.query = r.query.clone();
    } else {
        t.authority = base.authority.clone();
        if r.path.is_empty() {
            t.path = base.path.clone();
            t.query = r.query.clone().or_else(|| base.query.clone());
        } else {
            t.path = if r.path.starts_with('/') {
                remove_dot_segments(&r.path)
            } else {
                remove_dot_segments(&merge(base, &r.path))
            };
            t.query = r.query.clone();
        }
    }
    t
}

fn join(r: &Ref) -> String {
    let mut s = String::new();
    if let Some(x) = &r.scheme {
        s.push_str(x);
        s.push(':');
    }
    if let Some(a) = &r.authority {
        s.push_str("//");
        s.push_str(a);
    }
    s.push_str(&r.path);
    if let Some(q) = &r.query {
        s.push('?');
        s.push_str(q);
    }
    if let Some(f) = &r.fragment {
        s.push('#');
        s.push_str(f);
    }
    s
}

fn combine(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let base = split(text(arg(a, 0))?);
    if base.scheme.is_none() {
        return expr_err("The base URI must be absolute.");
    }
    let s = join(&resolve(&base, &split(text(arg(a, 1))?)));
    interp.check_text(s.len())?;
    Ok(Value::text(s))
}

/// `%XX` escapes decoded (invalid ones kept), `+` read as a space.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        let hex = |j: usize| b.get(j).and_then(|h| char::from(*h).to_digit(16));
        match c {
            b'%' => match (hex(i + 1), hex(i + 2)) {
                (Some(h), Some(l)) => {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                    continue;
                }
                _ => out.push(c),
            },
            b'+' => out.push(b' '),
            _ => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn default_port(scheme: &str) -> f64 {
    match scheme {
        "http" | "ws" => 80.0,
        "https" | "wss" => 443.0,
        "ftp" => 21.0,
        _ => -1.0,
    }
}

/// `Uri.Parts(uri)`: `Scheme`, `Host`, `Port`, `Path`, `Query` (a record of the decoded query
/// fields; a name given more than once holds a list), `Fragment`, `UserName`, `Password`.
fn parts(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let uri = text(arg(a, 0))?;
    let mut r = split(uri);
    // a host written without a scheme is a web address, as the reference page's example shows
    if r.scheme.is_none()
        && r.authority.is_none()
        && !r.path.is_empty()
        && !r.path.starts_with('/')
        && !uri.contains(char::is_whitespace)
    {
        r = split(&format!("http://{uri}"));
    }
    let (Some(scheme), Some(authority)) = (&r.scheme, &r.authority) else {
        return expr_err("The URI must be absolute, with a scheme and a host.");
    };
    let (user_info, host_port) = match authority.rfind('@') {
        Some(i) => (
            authority.get(..i).unwrap_or(""),
            authority.get(i + 1..).unwrap_or(""),
        ),
        None => ("", authority.as_str()),
    };
    let (user, password) = user_info.split_once(':').unwrap_or((user_info, ""));
    // the port follows the last colon, outside an IPv6 literal's brackets
    let (host, port) = match host_port.rfind(':') {
        Some(i) if !host_port.get(i..).is_some_and(|p| p.contains(']')) => {
            let p = host_port.get(i + 1..).unwrap_or("");
            let port = match p.parse::<u16>() {
                Ok(n) => f64::from(n),
                Err(_) if p.is_empty() => default_port(scheme),
                Err(_) => return expr_err(format!("The port '{p}' is not a number.")),
            };
            (host_port.get(..i).unwrap_or(""), port)
        }
        _ => (host_port, default_port(scheme)),
    };
    let mut query: Vec<(Rc<str>, Value)> = Vec::new();
    for pair in r
        .query
        .as_deref()
        .unwrap_or("")
        .split('&')
        .filter(|p| !p.is_empty())
    {
        let (n, v) = pair.split_once('=').unwrap_or((pair, ""));
        let (n, v): (Rc<str>, Value) = (unescape(n).into(), Value::text(unescape(v)));
        match query.iter_mut().find(|(m, _)| *m == n) {
            Some((_, Value::List(l))) => Rc::make_mut(l).push(v),
            Some((_, old)) => *old = Value::list(vec![old.clone(), v]),
            None => query.push((n, v)),
        }
    }
    let path = if r.path.is_empty() {
        "/".to_string()
    } else {
        r.path.clone()
    };
    Ok(Value::record(vec![
        ("Scheme", Value::text(scheme.as_str())),
        ("Host", Value::text(host.to_ascii_lowercase())),
        ("Port", Value::num(port)),
        ("Path", Value::text(path)),
        ("Query", Value::Record(Rc::new(Record::new(query)))),
        ("Fragment", Value::text(r.fragment.clone().unwrap_or_default())),
        ("UserName", Value::text(user)),
        ("Password", Value::text(password)),
    ]))
}
