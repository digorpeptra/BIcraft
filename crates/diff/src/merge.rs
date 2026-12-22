//! Three-way merge of one JSON file by object (`docs/diff.md`, "Merging branches"): `model.bim`
//! and PBIR's `report.json`, `pages.json`, `page.json`, `visual.json` and bookmarks.
//! Role: merge json tmsl report
//!
//! - Objects merge key by key. A value changed on one side takes that side's; changed on both to
//!   different values is a [`Conflict`], and ours' value stays (JSON cannot hold conflict
//!   markers, so the report is where the conflict shows).
//! - Arrays whose items all have a `name` (tables, columns, measures, relationships, roles,
//!   annotations, filters, bookmarks…) merge item by item, matched by name and then by
//!   `lineageTag` (a rename on one side follows the item). `pageOrder` merges as a set of names.
//!   Other arrays of objects of one length on all three sides merge index by index; any other
//!   array is one value.
//! - Order changes alone are not changes: keys and items come in ours' order, and what theirs
//!   added follows what it follows in theirs.
//! - When the merge equals ours, ours' bytes come back unchanged; otherwise the file is written
//!   pretty-printed with ours' indentation, line endings and final newline.
//!
//! Bounded: each input is at most [`MAX_BYTES`], and below [`MAX_DEPTH`] levels values are
//! compared whole.

use std::collections::HashMap;

use serde_json::{Map, Value};

/// Largest input merged.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
/// Deepest level merged key by key; deeper values are compared whole.
pub const MAX_DEPTH: usize = 64;

/// One value both sides changed in different ways.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    /// The object, e.g. `model.tables[Sales].measures[Total]`; empty at the top level.
    pub path: String,
    /// The key, e.g. `expression`; `object` for an array item deleted on one side and changed on
    /// the other.
    pub property: String,
    pub base: Option<Value>,
    pub ours: Option<Value>,
    pub theirs: Option<Value>,
}

/// A merged file and the conflicts left in it (ours' values).
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    pub text: String,
    pub conflicts: Vec<Conflict>,
}

/// Merges `ours` and `theirs`, two versions of one JSON file derived from `base`.
pub fn merge_json(base: &str, ours: &str, theirs: &str) -> Result<Merged, String> {
    if [base, ours, theirs].iter().any(|t| t.len() > MAX_BYTES) {
        return Err(format!("a version is larger than {MAX_BYTES} bytes"));
    }
    if ours == theirs || base == theirs {
        return Ok(clean(ours));
    }
    if base == ours {
        return Ok(clean(theirs));
    }
    let read = |what: &str, text: &str| -> Result<Value, String> {
        serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text))
            .map_err(|e| format!("{what}: {e}"))
    };
    let (b, o, t) = (read("base", base)?, read("ours", ours)?, read("theirs", theirs)?);
    let mut conflicts = Vec::new();
    let merged = merge_value(&mut conflicts, "", "", Some(&b), Some(&o), Some(&t), 0).unwrap_or(Value::Null);
    if merged == o {
        return Ok(Merged {
            text: ours.to_string(),
            conflicts,
        });
    }
    Ok(Merged {
        text: write_like(&merged, ours)?,
        conflicts,
    })
}

fn clean(text: &str) -> Merged {
    Merged {
        text: text.to_string(),
        conflicts: Vec::new(),
    }
}

/// `v` pretty-printed the way `like` is: indentation, line endings, final newline, BOM.
fn write_like(v: &Value, like: &str) -> Result<String, String> {
    let body = like.strip_prefix('\u{feff}').unwrap_or(like);
    let indent: String = body
        .lines()
        .skip(1)
        .find(|l| !l.trim().is_empty())
        .map(|l| l.chars().take_while(|c| *c == ' ' || *c == '\t').collect())
        .filter(|s: &String| !s.is_empty())
        .unwrap_or_else(|| "  ".to_string());
    let mut buf = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(indent.as_bytes());
    let mut ser = serde_json::Serializer::with_formatter(&mut buf, fmt);
    serde::Serialize::serialize(v, &mut ser).map_err(|e| e.to_string())?;
    let mut text = String::from_utf8(buf).map_err(|e| e.to_string())?;
    if like.contains("\r\n") {
        text = text.replace('\n', "\r\n");
    }
    if body.ends_with('\n') {
        text.push_str(if like.contains("\r\n") { "\r\n" } else { "\n" });
    }
    if like.starts_with('\u{feff}') {
        text.insert(0, '\u{feff}');
    }
    Ok(text)
}

fn child(path: &str, prop: &str) -> String {
    match (path.is_empty(), prop.is_empty()) {
        (_, true) => path.to_string(),
        (true, false) => prop.to_string(),
        (false, false) => format!("{path}.{prop}"),
    }
}

/// The 3-way merge of one value under `path`, key `prop`. `None`: absent in the result.
fn merge_value(
    out: &mut Vec<Conflict>,
    path: &str,
    prop: &str,
    b: Option<&Value>,
    o: Option<&Value>,
    t: Option<&Value>,
    depth: usize,
) -> Option<Value> {
    if o == t || b == t {
        return o.cloned();
    }
    if b == o {
        return t.cloned();
    }
    if depth < MAX_DEPTH {
        let here = child(path, prop);
        let empty_map = Map::new();
        let empty_vec = Vec::new();
        match (b, o, t) {
            (None | Some(Value::Object(_)), Some(Value::Object(om)), Some(Value::Object(tm))) => {
                let bm = match b {
                    Some(Value::Object(m)) => m,
                    _ => &empty_map,
                };
                return Some(Value::Object(merge_object(out, &here, bm, om, tm, depth)));
            }
            (None | Some(Value::Array(_)), Some(Value::Array(oa)), Some(Value::Array(ta))) => {
                let ba = match b {
                    Some(Value::Array(a)) => a,
                    _ => &empty_vec,
                };
                if let Some(merged) = merge_array(out, &here, prop, ba, oa, ta, depth) {
                    return Some(Value::Array(merged));
                }
            }
            _ => {}
        }
    }
    if !crate::json::NOISE.contains(&prop) {
        out.push(Conflict {
            path: path.to_string(),
            property: prop.to_string(),
            base: b.map(crate::json::clip),
            ours: o.map(crate::json::clip),
            theirs: t.map(crate::json::clip),
        });
    }
    o.cloned()
}

/// Positions of theirs' additions: for each, the index of the ours item it follows (0: first).
fn anchors(
    theirs_len: usize,
    in_ours: impl Fn(usize) -> Option<usize>,
    added: impl Fn(usize) -> bool,
    ours_len: usize,
) -> Vec<Vec<usize>> {
    let mut after = vec![Vec::new(); ours_len.saturating_add(1)];
    let mut anchor = 0usize;
    for ti in 0..theirs_len {
        if let Some(oi) = in_ours(ti) {
            anchor = oi.saturating_add(1);
        } else if added(ti)
            && let Some(group) = after.get_mut(anchor)
        {
            group.push(ti);
        }
    }
    after
}

fn merge_object(
    out: &mut Vec<Conflict>,
    path: &str,
    b: &Map<String, Value>,
    o: &Map<String, Value>,
    t: &Map<String, Value>,
    depth: usize,
) -> Map<String, Value> {
    let okeys: Vec<&String> = o.keys().collect();
    let tkeys: Vec<&String> = t.keys().collect();
    let opos: HashMap<&str, usize> = okeys.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
    let after = anchors(
        tkeys.len(),
        |ti| tkeys.get(ti).and_then(|k| opos.get(k.as_str()).copied()),
        |_| true,
        okeys.len(),
    );
    let mut res = Map::new();
    let put = |res: &mut Map<String, Value>, out: &mut Vec<Conflict>, k: &String| {
        if let Some(v) = merge_value(
            out,
            path,
            k,
            b.get(k),
            o.get(k),
            t.get(k),
            depth.saturating_add(1),
        ) {
            res.insert(k.clone(), v);
        }
    };
    let theirs_group = |res: &mut Map<String, Value>, out: &mut Vec<Conflict>, group: Option<&Vec<usize>>| {
        for k in group.into_iter().flatten().filter_map(|&ti| tkeys.get(ti)) {
            put(res, out, k);
        }
    };
    theirs_group(&mut res, out, after.first());
    for (oi, k) in okeys.iter().enumerate() {
        put(&mut res, out, k);
        theirs_group(&mut res, out, after.get(oi.saturating_add(1)));
    }
    res
}

/// An array item's identity: its `name`.
fn name_of(v: &Value) -> Option<&str> {
    v.get("name").and_then(Value::as_str)
}

fn lineage_of(v: &Value) -> Option<&str> {
    v.get("lineageTag").and_then(Value::as_str)
}

/// The identities of an array's items, if every item has one and none repeats.
fn identities<'v>(prop: &str, a: &'v [Value]) -> Option<Vec<&'v str>> {
    let ids: Vec<&str> = if prop == "pageOrder" {
        a.iter().map(Value::as_str).collect::<Option<_>>()?
    } else {
        a.iter().map(name_of).collect::<Option<_>>()?
    };
    let mut seen = std::collections::HashSet::new();
    ids.iter().all(|id| seen.insert(*id)).then_some(ids)
}

/// Pairs items of `a` with items of `b`: same identity, then the same unique `lineageTag`.
fn pair(a: &[Value], aid: &[&str], b: &[Value], bid: &[&str]) -> Vec<Option<usize>> {
    let by_id: HashMap<&str, usize> = bid.iter().enumerate().map(|(i, k)| (*k, i)).collect();
    let mut res: Vec<Option<usize>> = aid.iter().map(|k| by_id.get(k).copied()).collect();
    let mut used = vec![false; b.len()];
    for j in res.iter().flatten() {
        if let Some(u) = used.get_mut(*j) {
            *u = true;
        }
    }
    let tags = |items: &[Value], skip: &dyn Fn(usize) -> bool| {
        let mut m: HashMap<String, Option<usize>> = HashMap::new();
        for (i, v) in items.iter().enumerate() {
            if let (false, Some(tag)) = (skip(i), lineage_of(v)) {
                m.entry(tag.to_string())
                    .and_modify(|e| *e = None)
                    .or_insert(Some(i));
            }
        }
        m
    };
    let unpaired: Vec<bool> = res.iter().map(Option::is_none).collect();
    let ta = tags(a, &|i| !unpaired.get(i).copied().unwrap_or(false));
    let tb = tags(b, &|j| used.get(j).copied().unwrap_or(true));
    for (tag, i) in ta {
        if let (Some(i), Some(Some(j))) = (i, tb.get(&tag))
            && let Some(slot) = res.get_mut(i)
        {
            *slot = Some(*j);
        }
    }
    res
}

/// Merges arrays of named items (or `pageOrder`), or arrays of objects of one length index by
/// index. `None`: the arrays are compared whole.
fn merge_array(
    out: &mut Vec<Conflict>,
    path: &str,
    prop: &str,
    b: &[Value],
    o: &[Value],
    t: &[Value],
    depth: usize,
) -> Option<Vec<Value>> {
    let ids = (identities(prop, b), identities(prop, o), identities(prop, t));
    let (Some(bid), Some(oid), Some(tid)) = ids else {
        let objects = |a: &[Value]| a.iter().all(Value::is_object);
        if b.len() == o.len() && o.len() == t.len() && objects(b) && objects(o) && objects(t) {
            return Some(
                o.iter()
                    .zip(b)
                    .zip(t)
                    .enumerate()
                    .filter_map(|(i, ((ov, bv), tv))| {
                        let here = format!("{path}[{i}]");
                        merge_value(
                            out,
                            &here,
                            "",
                            Some(bv),
                            Some(ov),
                            Some(tv),
                            depth.saturating_add(1),
                        )
                    })
                    .collect(),
            );
        }
        return None;
    };
    let b2o = pair(b, &bid, o, &oid);
    let b2t = pair(b, &bid, t, &tid);
    let invert = |m: &[Option<usize>], len: usize| {
        let mut inv: Vec<Option<usize>> = vec![None; len];
        for (bi, x) in m.iter().enumerate() {
            if let Some(slot) = x.and_then(|x| inv.get_mut(x)) {
                *slot = Some(bi);
            }
        }
        inv
    };
    let (o2b, t2b) = (invert(&b2o, o.len()), invert(&b2t, t.len()));
    let added_theirs: HashMap<&str, usize> = tid
        .iter()
        .enumerate()
        .filter(|(ti, _)| t2b.get(*ti).is_some_and(Option::is_none))
        .map(|(ti, k)| (*k, ti))
        .collect();
    let o2t: Vec<Option<usize>> = oid
        .iter()
        .enumerate()
        .map(|(oi, k)| match o2b.get(oi).copied().flatten() {
            Some(bi) => b2t.get(bi).copied().flatten(),
            None => added_theirs.get(k).copied(),
        })
        .collect();
    let t2o = invert(&o2t, t.len());
    let after = anchors(
        t.len(),
        |ti| t2o.get(ti).copied().flatten(),
        |ti| t2b.get(ti).is_some_and(Option::is_none),
        o.len(),
    );
    let item_path = |id: &str| format!("{path}[{id}]");
    let mut res = Vec::new();
    let add_theirs = |res: &mut Vec<Value>, group: Option<&Vec<usize>>| {
        res.extend(group.into_iter().flatten().filter_map(|&ti| t.get(ti).cloned()));
    };
    add_theirs(&mut res, after.first());
    for (oi, ov) in o.iter().enumerate() {
        let bi = o2b.get(oi).copied().flatten();
        let ti = o2t.get(oi).copied().flatten();
        let id = oid.get(oi).copied().unwrap_or_default();
        let (bv, tv) = (bi.and_then(|i| b.get(i)), ti.and_then(|i| t.get(i)));
        let merged = match (bv, tv) {
            (None, None) => Some(ov.clone()),
            (Some(bv), None) if bv == ov => None,
            (Some(bv), None) => {
                item_conflict(out, path, id, Some(bv), Some(ov), None);
                Some(ov.clone())
            }
            (bv, Some(tv)) => merge_value(
                out,
                &item_path(id),
                "",
                bv,
                Some(ov),
                Some(tv),
                depth.saturating_add(1),
            ),
        };
        res.extend(merged);
        add_theirs(&mut res, after.get(oi.saturating_add(1)));
    }
    // deleted on ours, changed on theirs
    for (ti, tv) in t.iter().enumerate() {
        if t2o.get(ti).copied().flatten().is_none()
            && let Some(bv) = t2b.get(ti).copied().flatten().and_then(|bi| b.get(bi))
            && bv != tv
        {
            let id = tid.get(ti).copied().unwrap_or_default();
            item_conflict(out, path, id, Some(bv), None, Some(tv));
        }
    }
    Some(res)
}

fn item_conflict(
    out: &mut Vec<Conflict>,
    path: &str,
    id: &str,
    b: Option<&Value>,
    o: Option<&Value>,
    t: Option<&Value>,
) {
    out.push(Conflict {
        path: format!("{path}[{id}]"),
        property: "object".to_string(),
        base: b.map(crate::json::clip),
        ours: o.map(crate::json::clip),
        theirs: t.map(crate::json::clip),
    });
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
