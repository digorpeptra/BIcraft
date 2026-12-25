//! A JSON text as a tree that keeps every number and string as written, so a file merged from two
//! versions gives back the digits and escapes of the values nobody changed.
//! Role: parse json
//!
//! `serde_json` reads the text first (its errors, its nesting limit); this reader then only cuts a
//! valid text into slices, and gives `None` rather than guess on anything else.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use serde_json::Value;

/// One value: its text and what it holds.
#[derive(Debug, Clone)]
pub(crate) struct Tree<'a> {
    pub raw: &'a str,
    pub kind: Kind<'a>,
}

#[derive(Debug, Clone)]
pub(crate) enum Kind<'a> {
    /// A string, a number, `true`, `false` or `null`.
    Scalar,
    Array(Vec<Tree<'a>>),
    Object(Vec<Member<'a>>),
}

#[derive(Debug, Clone)]
pub(crate) struct Member<'a> {
    /// The key with its quotes, as written.
    pub raw: &'a str,
    pub key: Cow<'a, str>,
    pub value: Tree<'a>,
}

/// Reads `text`, a whole JSON document.
pub(crate) fn read(text: &str) -> Result<Tree<'_>, String> {
    serde_json::from_str::<Value>(text).map_err(|e| e.to_string())?;
    let mut r = Reader { text, at: 0 };
    r.value().ok_or_else(|| "not a JSON document".to_string())
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Reader<'a> {
    fn peek(&mut self) -> Option<u8> {
        let bytes = self.text.as_bytes();
        while let Some(b' ' | b'\n' | b'\r' | b'\t') = bytes.get(self.at) {
            self.at = self.at.saturating_add(1);
        }
        bytes.get(self.at).copied()
    }

    fn step(&mut self) {
        self.at = self.at.saturating_add(1);
    }

    fn string(&mut self) -> Option<&'a str> {
        let start = self.at;
        if self.text.as_bytes().get(self.at) != Some(&b'"') {
            return None;
        }
        self.step();
        loop {
            match self.text.as_bytes().get(self.at)? {
                b'"' => {
                    self.step();
                    return self.text.get(start..self.at);
                }
                b'\\' => {
                    self.step();
                    self.step();
                }
                _ => self.step(),
            }
        }
    }

    /// The value at the cursor. The text was read by `serde_json`, which bounds its nesting.
    fn value(&mut self) -> Option<Tree<'a>> {
        let first = self.peek()?;
        let start = self.at;
        let kind = match first {
            b'{' => {
                self.step();
                let mut members: Vec<Member<'a>> = Vec::new();
                loop {
                    match self.peek()? {
                        b'}' => break,
                        b',' => self.step(),
                        _ => {
                            let raw = self.string()?;
                            if self.peek()? != b':' {
                                return None;
                            }
                            self.step();
                            let value = self.value()?;
                            members.push(Member {
                                raw,
                                key: unescape(raw),
                                value,
                            });
                        }
                    }
                }
                self.step();
                Kind::Object(last_of_each(members))
            }
            b'[' => {
                self.step();
                let mut items = Vec::new();
                loop {
                    match self.peek()? {
                        b']' => break,
                        b',' => self.step(),
                        _ => items.push(self.value()?),
                    }
                }
                self.step();
                Kind::Array(items)
            }
            b'"' => {
                self.string()?;
                Kind::Scalar
            }
            _ => {
                let bytes = self.text.as_bytes();
                while bytes
                    .get(self.at)
                    .is_some_and(|b| !matches!(b, b',' | b']' | b'}' | b' ' | b'\n' | b'\r' | b'\t'))
                {
                    self.step();
                }
                if self.at == start {
                    return None;
                }
                Kind::Scalar
            }
        };
        Some(Tree {
            raw: self.text.get(start..self.at)?,
            kind,
        })
    }
}

/// A key written twice counts once, with its last value, as every JSON reader takes it.
fn last_of_each(members: Vec<Member<'_>>) -> Vec<Member<'_>> {
    let mut seen = HashSet::new();
    if members.iter().all(|m| seen.insert(m.key.as_ref())) {
        return members;
    }
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Member<'_>> = Vec::new();
    for m in members {
        match at.get(m.key.as_ref()).copied().and_then(|i| out.get_mut(i)) {
            Some(slot) => slot.value = m.value,
            None => {
                at.insert(m.key.to_string(), out.len());
                out.push(m);
            }
        }
    }
    out
}

/// The text of a JSON string.
fn unescape(raw: &str) -> Cow<'_, str> {
    let inner = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw);
    if !inner.contains('\\') {
        return Cow::Borrowed(inner);
    }
    serde_json::from_str::<String>(raw).map_or(Cow::Borrowed(inner), Cow::Owned)
}

impl<'a> Tree<'a> {
    pub(crate) fn text(&self) -> Option<Cow<'a, str>> {
        (matches!(self.kind, Kind::Scalar) && self.raw.starts_with('"')).then(|| unescape(self.raw))
    }

    pub(crate) fn members(&self) -> Option<&[Member<'a>]> {
        match &self.kind {
            Kind::Object(m) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn items(&self) -> Option<&[Tree<'a>]> {
        match &self.kind {
            Kind::Array(a) => Some(a),
            _ => None,
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Tree<'a>> {
        self.members()?.iter().find(|m| m.key == key).map(|m| &m.value)
    }

    pub(crate) fn text_of(&self, key: &str) -> Option<Cow<'a, str>> {
        self.get(key)?.text()
    }

    pub(crate) fn value(&self) -> Value {
        serde_json::from_str(self.raw).unwrap_or(Value::Null)
    }
}

/// Whether two values mean the same: layout, key order, escapes and `1.0` for `1` aside.
pub(crate) fn same(a: &Tree<'_>, b: &Tree<'_>) -> bool {
    if a.raw == b.raw {
        return true;
    }
    match (&a.kind, &b.kind) {
        (Kind::Array(x), Kind::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y)),
        (Kind::Object(x), Kind::Object(y)) => {
            if x.len() != y.len() {
                return false;
            }
            if x.iter().zip(y).all(|(x, y)| x.key == y.key) {
                return x.iter().zip(y).all(|(x, y)| same(&x.value, &y.value));
            }
            let by_key: HashMap<&str, &Tree<'_>> = y.iter().map(|m| (m.key.as_ref(), &m.value)).collect();
            x.iter()
                .all(|m| by_key.get(m.key.as_ref()).is_some_and(|y| same(&m.value, y)))
        }
        (Kind::Scalar, Kind::Scalar) => match (a.text(), b.text()) {
            (Some(x), Some(y)) => x == y,
            (None, None) => {
                // whole numbers by their digits: a double does not tell long ones apart
                let whole = |s: &str| !s.contains(['.', 'e', 'E']);
                if whole(a.raw) && whole(b.raw) {
                    return false;
                }
                match (a.raw.parse::<f64>(), b.raw.parse::<f64>()) {
                    (Ok(x), Ok(y)) => x == y,
                    _ => false,
                }
            }
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_cut_as_serde_reads_it() {
        let text = r#" {"a": [1, 2.50, {"b\u0041": "x\"}{"}], "c": {}, "d": [], "a": null, "e": -1E3 } "#;
        let t = read(text).unwrap();
        assert_eq!(t.value(), serde_json::from_str::<Value>(text).unwrap());
        let keys: Vec<&str> = t.members().unwrap().iter().map(|m| m.key.as_ref()).collect();
        assert_eq!(keys, ["a", "c", "d", "e"]);
        assert_eq!(t.get("a").unwrap().raw, "null", "the last of a key written twice");
        assert_eq!(t.get("e").unwrap().raw, "-1E3");
        for bad in ["", "{", "[1,]", "{\"a\" 1}", "nul"] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn values_compare_by_what_they_mean() {
        let eq = |a: &str, b: &str| same(&read(a).unwrap(), &read(b).unwrap());
        assert!(eq(r#"{"a": 1, "b": [1.0]}"#, r#"{"b":[1],"a":1}"#));
        assert!(eq(r#""it's""#, r#""it\u0027s""#));
        assert!(!eq("9007199254740993", "9007199254740992"));
        assert!(!eq("[1, 2]", "[2, 1]"));
        assert!(!eq("1", "\"1\""));
        assert!(!eq(r#"{"a": 1}"#, r#"{"b": 1}"#));
    }
}
