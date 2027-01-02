//! Many values looked for in a text at once (`file.redact`): a file may hold thousands of addresses,
//! and each of its texts is read once, whatever their number.
//!
//! Role: find token (vocabulary)

use std::collections::HashMap;

/// Bytes a value is known by; shorter ones are not looked for.
const HEAD: usize = 4;

type Head = [u8; HEAD];

/// Values by their first bytes, each with what is known of it.
#[derive(Debug, Default)]
pub(crate) struct Values<T> {
    /// In the order of their bytes.
    by_head: HashMap<Head, Vec<(Vec<u8>, T)>>,
    /// The first two bytes some value starts with.
    starts: Vec<bool>,
}

fn pair(a: u8, b: u8) -> usize {
    usize::from(a) << 8 | usize::from(b)
}

impl<T> Values<T> {
    /// The first of two equal values counts.
    pub(crate) fn new(values: impl IntoIterator<Item = (Vec<u8>, T)>) -> Self {
        let mut by_head: HashMap<Head, Vec<(Vec<u8>, T)>> = HashMap::new();
        let mut starts = vec![false; 1 << 16];
        for (v, t) in values {
            let Some(head) = v.first_chunk::<HEAD>().copied() else {
                continue;
            };
            let [a, b, ..] = head;
            if let Some(s) = starts.get_mut(pair(a, b)) {
                *s = true;
            }
            by_head.entry(head).or_default().push((v, t));
        }
        for list in by_head.values_mut() {
            list.sort_by(|a, b| a.0.cmp(&b.0));
            list.dedup_by(|b, a| a.0 == b.0);
        }
        Self { by_head, starts }
    }

    /// The bytes of the longest of them.
    pub(crate) fn longest(&self) -> usize {
        let all = self.by_head.values().flatten();
        all.map(|(v, _)| v.len()).max().unwrap_or(0)
    }

    /// The longest value that starts `tail`: its length and what is known of it.
    fn starting(&self, tail: &[u8]) -> Option<(usize, &T)> {
        let [a, b, ..] = tail else { return None };
        if !self.starts.get(pair(*a, *b)).is_some_and(|s| *s) {
            return None;
        }
        let list = self.by_head.get(tail.first_chunk::<HEAD>()?)?;
        let mut t = tail;
        loop {
            // the last value not after `t`: when it does not start it, one that does is no longer
            // than what the two share
            let at = list.partition_point(|(v, _)| v.as_slice() <= t);
            let (v, known) = list.get(at.checked_sub(1)?)?;
            if t.starts_with(v) {
                return Some((v.len(), known));
            }
            let same = v.iter().zip(t).take_while(|(a, b)| a == b).count();
            t = t.get(..same)?;
        }
    }

    /// The first value met in `bytes` from `from` on: where it starts, where it ends and what is known
    /// of it. Of two that overlap, the longer.
    pub(crate) fn next(&self, bytes: &[u8], from: usize) -> Option<(usize, usize, &T)> {
        if self.by_head.is_empty() {
            return None;
        }
        let mut found: Option<(usize, usize, &T)> = None;
        let mut at = from;
        while let Some(tail) = bytes.get(at..).filter(|t| t.len() >= HEAD) {
            if found.is_some_and(|(_, end, _)| at >= end) {
                break;
            }
            if let Some((len, known)) = self.starting(tail)
                && found.is_none_or(|(a, b, _)| len > b.saturating_sub(a))
            {
                found = Some((at, at.saturating_add(len), known));
            }
            at = at.saturating_add(1);
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(values: &[&str], text: &str) -> Vec<String> {
        let v = Values::new(values.iter().map(|v| (v.as_bytes().to_vec(), ())));
        let (mut out, mut at) = (Vec::new(), 0);
        while let Some((a, b, ())) = v.next(text.as_bytes(), at) {
            out.push(text[a..b].to_string());
            at = b;
        }
        out
    }

    /// The longest value wins, at one place and where two overlap; what only starts as one is none.
    #[test]
    fn the_longest_value_is_met() {
        let values = [
            "host",
            "host.corp",
            "host.corp.example/a",
            "corp.example/abcdef",
            "abc",
        ];
        assert_eq!(all(&values, "host.corp.ex host"), ["host.corp", "host"]);
        assert_eq!(all(&values, "x host.corp.example/b"), ["host.corp"]);
        assert_eq!(all(&values, "host.corp.example/a"), ["host.corp.example/a"]);
        assert_eq!(
            all(&values, "my host.corp.example/abcdef"),
            ["host.corp.example/a"]
        );
        assert_eq!(
            all(&["aaa host", "hostname-long"], "aaa hostname-long"),
            ["hostname-long"]
        );
        assert_eq!(all(&values, "abc hos"), Vec::<String>::new());
        assert_eq!(all(&[], "abc hos"), Vec::<String>::new());
    }
}
