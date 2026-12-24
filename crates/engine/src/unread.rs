//! What a reader of a foreign file did not use: the fields and parts it does not know, by their
//! place in the file, so `file.open` lists them instead of dropping them in silence.
//!
//! Role: describe error (import-mode)

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

/// Most distinct places listed.
const MAX_PLACES: usize = 500;
/// Longest field name shown.
const MAX_NAME: usize = 100;

/// The places not used, each with how many times it was met.
#[derive(Debug, Clone, Default)]
pub struct Unread {
    places: BTreeMap<String, usize>,
    more: usize,
}

/// Whether a value says nothing (a default a reader may leave out).
fn is_empty(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => true,
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => match o.get("$values") {
            Some(Value::Array(a)) => a.is_empty(),
            _ => o.is_empty(),
        },
        _ => false,
    }
}

impl Unread {
    /// Lists one place.
    pub(crate) fn add(&mut self, place: &str) {
        if let Some(n) = self.places.get_mut(place) {
            *n = n.saturating_add(1);
        } else if self.places.len() < MAX_PLACES {
            self.places.insert(place.to_string(), 1);
        } else {
            self.more = self.more.saturating_add(1);
        }
    }

    /// Lists the fields of `o` (at `at`) that are not among `known` and hold something.
    pub(crate) fn object(&mut self, at: &str, o: &Map<String, Value>, known: &[&str]) {
        for (k, v) in o {
            if known.iter().any(|x| x.eq_ignore_ascii_case(k)) || is_empty(v) {
                continue;
            }
            let short: String = k.chars().take(MAX_NAME).collect();
            if at.is_empty() {
                self.add(&short);
            } else {
                self.add(&format!("{at}.{short}"));
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// Adds the places of `other`.
    pub(crate) fn append(&mut self, other: Unread) {
        for (place, n) in other.places {
            self.add(&place);
            if let Some(count) = self.places.get_mut(&place) {
                *count = count.saturating_add(n.saturating_sub(1));
            }
        }
        self.more = self.more.saturating_add(other.more);
    }

    /// How many places were not used, those past [`MAX_PLACES`] included.
    pub(crate) fn len(&self) -> usize {
        self.places.len().saturating_add(self.more)
    }

    /// `[{place, count}]`.
    pub(crate) fn to_json(&self) -> Value {
        Value::Array(
            self.places
                .iter()
                .map(|(p, n)| json!({"place": p, "count": n}))
                .collect(),
        )
    }

    /// One sentence for the notes; `None` when everything was used.
    pub(crate) fn note(&self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let shown: Vec<&str> = self.places.keys().map(String::as_str).take(12).collect();
        let n = self.len();
        let rest = n.saturating_sub(shown.len());
        let more = if rest > 0 {
            format!(" and {rest} more")
        } else {
            String::new()
        };
        Some(format!(
            "not used, as BIcraft has no place for it: {}{more}",
            shown.join(", ")
        ))
    }
}
