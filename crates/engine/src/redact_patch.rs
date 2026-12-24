//! Texts rewritten value by value, every other byte kept (`file.redact`): the string values of
//! a JSON text, and the entries of a TMDL document.
//!
//! Role: edit json (desktop-compatible)

use std::collections::HashMap;

use serde_json::Value;

/// The string values of `v` in document order.
fn strings<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
    let mut stack = vec![v];
    while let Some(v) = stack.pop() {
        match v {
            Value::String(s) => out.push(s),
            Value::Array(a) => stack.extend(a.iter().rev()),
            Value::Object(o) => stack.extend(o.values().rev()),
            _ => {}
        }
    }
}

/// The JSON `text` of `old` with the string values that differ in `new` replaced, and nothing
/// else changed. `None` when the two do not have the same shape, or the text does not hold the
/// strings of `old` in order (a key written twice).
pub(crate) fn json(text: &str, old: &Value, new: &Value) -> Option<String> {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    strings(old, &mut a);
    strings(new, &mut b);
    if a.len() != b.len() {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut kept = 0usize;
    let mut next = 0usize;
    let mut i = 0usize;
    while let Some(c) = bytes.get(i) {
        if *c != b'"' {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        loop {
            match bytes.get(i)? {
                b'\\' => i += 2,
                b'"' => break,
                _ => i += 1,
            }
        }
        i += 1;
        let key = bytes
            .get(i..)?
            .iter()
            .find(|c| !c.is_ascii_whitespace())
            .is_some_and(|c| *c == b':');
        if key {
            continue;
        }
        let (was, now) = (a.get(next)?, b.get(next)?);
        next += 1;
        if was == now {
            continue;
        }
        let token = text.get(start..i)?;
        if serde_json::from_str::<String>(token).ok()?.as_str() != *was {
            return None;
        }
        out.push_str(text.get(kept..start)?);
        out.push_str(&serde_json::to_string(now).ok()?);
        kept = i;
    }
    if next != a.len() {
        return None;
    }
    out.push_str(text.get(kept..)?);
    Some(out)
}

/// An expression's lines.
type Lines<'a> = Vec<&'a str>;

/// Most `=` tried on a line for where its expression starts.
const MAX_EQUALS: usize = 16;

/// A TMDL document with its expressions replaced by `expressions` (old text → new text, line for
/// line) and every other line passed to `line` (its number, its text). Indentation, line ends and
/// everything else stay as written. An expression whose lines are not found as such is left to
/// `line`: the caller reads the document again to check it.
pub(crate) fn tmdl(
    text: &str,
    expressions: &HashMap<String, String>,
    line: &mut dyn FnMut(usize, &str) -> String,
) -> String {
    // the expressions by their first line; one whose number of lines changed cannot be placed
    let mut by_first: HashMap<&str, Vec<(Lines<'_>, Lines<'_>)>> = HashMap::new();
    for (old, new) in expressions {
        let (old, new): (Lines<'_>, Lines<'_>) = (old.trim().lines().collect(), new.trim().lines().collect());
        if let Some(first) = old.first().filter(|_| old.len() == new.len()) {
            by_first.entry(first.trim()).or_default().push((old, new));
        }
    }
    // the longest first: a text that starts like another one is not taken for it
    for list in by_first.values_mut() {
        list.sort_by_key(|(old, _)| std::cmp::Reverse(old.len()));
    }
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let body = |i: usize| lines.get(i).map(|l| l.trim_end_matches(['\n', '\r']));
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while let Some(raw) = body(i) {
        // the whole line, or what follows an `=`
        let mut starts = vec![raw.trim()];
        starts.extend(
            raw.match_indices('=')
                .take(MAX_EQUALS)
                .filter_map(|(at, _)| raw.get(at + 1..))
                .map(|r| r.trim().trim_start_matches("```").trim_end_matches("```")),
        );
        let found = starts.iter().filter(|s| !s.is_empty()).find_map(|s| {
            by_first.get(s)?.iter().find(|(old, _)| {
                old.iter()
                    .enumerate()
                    .skip(1)
                    .all(|(k, o)| body(i + k).is_some_and(|r| r.trim() == o.trim()))
            })
        });
        let Some((old, new)) = found else {
            out.push_str(&line(i + 1, raw));
            out.push_str(lines.get(i).and_then(|l| l.get(raw.len()..)).unwrap_or_default());
            i += 1;
            continue;
        };
        for (o, n) in old.iter().zip(new) {
            let full = lines.get(i).copied().unwrap_or_default();
            // the last occurrence: the entry's own name may hold the same text before the `=`
            match full.rfind(o.trim()).filter(|_| !o.trim().is_empty()) {
                Some(at) => {
                    out.push_str(full.get(..at).unwrap_or_default());
                    out.push_str(n.trim());
                    out.push_str(full.get(at + o.trim().len()..).unwrap_or_default());
                }
                None => out.push_str(full),
            }
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_changed_strings_change() {
        let text = "{ \"a\" : \"x\\u0041\",\r\n\t\"b\": [1.50, \"y\\\"z\", {\"x\": \"keep\\/me\"}] }\n";
        let old: Value = serde_json::from_str(text).unwrap();
        let mut new = old.clone();
        new["b"][1] = json!("n\"w");
        assert_eq!(
            json(text, &old, &new).unwrap(),
            text.replace("\"y\\\"z\"", "\"n\\\"w\"")
        );
        assert_eq!(json(text, &old, &old).unwrap(), text);
        // a key written twice, another shape
        let twice = r#"{"a": "1", "a": "2"}"#;
        let v: Value = serde_json::from_str(twice).unwrap();
        assert_eq!(json(twice, &v, &v), None);
        assert_eq!(json(text, &old, &json!(["x"])), None);
    }

    #[test]
    fn a_tmdl_expression_changes_in_place() {
        let text = "/// from srv\r\nexpression Q =\r\n\t\tlet  // odd   spacing\r\n\t\t    S = Sql.Database(\"srv\", \"d\")\r\n\t\tin S\r\n\tlineageTag: 1\r\n\r\nexpression P = \"srv\" meta [A=1]\r\n";
        let old = "let  // odd   spacing\n    S = Sql.Database(\"srv\", \"d\")\nin S";
        let map = HashMap::from([
            (old.to_string(), old.replace("srv", "server_1")),
            (
                "\"srv\" meta [A=1]".to_string(),
                "\"server_1\" meta [A=1]".to_string(),
            ),
        ]);
        let mut seen = Vec::new();
        let got = tmdl(text, &map, &mut |n, l| {
            seen.push(n);
            l.replace("srv", "server_1")
        });
        assert_eq!(got, text.replace("srv", "server_1"));
        assert_eq!(seen, [1, 2, 6, 7]);
    }
}
