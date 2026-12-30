//! Fuzzy matching of G108 (2026-11-30): `Table.FuzzyJoin`, `Table.FuzzyNestedJoin`,
//! `Table.FuzzyGroup` and (2026-12-01) `Table.AddFuzzyClusterColumn`, with the options of the public Power Query M reference (`Threshold`,
//! `IgnoreCase`, `IgnoreSpace`, `NumberOfMatches`, `SimilarityColumnName`,
//! `TransformationTable`; `ConcurrentRequests` and `Culture` are accepted and change nothing).
//! The similarity is BIcraft's own set-overlap measure (`docs/formats/data-sources.md`, "Added in
//! G108"), so scores and borderline matches need not be the ones another engine finds.

use std::collections::HashMap;

use super::table::{
    aggregate, hash_key, index_of, join_kind, join_matched, key_cols, nested_join_matched, pairs,
};
use super::{Builtin, arg, b, conv_err, opt_number, record, tbl, text};
use crate::m::eval::Interp;
use crate::m::value::{MType, Res, Table, Value, expr_err, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Table.FuzzyJoin", 4, 6, fuzzy_join),
    b("Table.FuzzyNestedJoin", 5, 7, fuzzy_nested_join),
    b("Table.FuzzyGroup", 3, 4, fuzzy_group),
    b("Table.AddFuzzyClusterColumn", 3, 4, add_fuzzy_cluster_column),
];

/// The matching options.
struct Options {
    threshold: f64,
    ignore_case: bool,
    ignore_space: bool,
    matches: Option<usize>,
    similarity_column: Option<String>,
    /// `From` → `To` replacements, keyed by the normalized `From` text.
    transform: HashMap<String, String>,
}

fn logical_field(r: &crate::m::value::Record, name: &str, default: bool) -> Res<bool> {
    match r.get(name).map(|v| v.clone().check()).transpose()? {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Logical(b)) => Ok(b),
        Some(other) => conv_err(&other, "Logical"),
    }
}

fn options(v: &Value) -> Res<Options> {
    let mut o = Options {
        threshold: 0.8,
        ignore_case: true,
        ignore_space: true,
        matches: None,
        similarity_column: None,
        transform: HashMap::new(),
    };
    let r = match v {
        Value::Null => return Ok(o),
        v => record(v)?.clone(),
    };
    o.ignore_case = logical_field(&r, "IgnoreCase", true)?;
    o.ignore_space = logical_field(&r, "IgnoreSpace", true)?;
    if let Some(t) = opt_number(&field(&r, "Threshold")?)? {
        if !(0.0..=1.0).contains(&t) {
            return expr_err("The threshold must be a number from 0 to 1.");
        }
        o.threshold = t;
    }
    if let Some(n) = opt_number(&field(&r, "NumberOfMatches")?)? {
        match crate::m::eval::whole(n) {
            Some(i) if i >= 0 => o.matches = Some(usize::try_from(i).unwrap_or(usize::MAX)),
            _ => return expr_err("NumberOfMatches must be a non-negative whole number."),
        }
    }
    if let Some(c) = opt_number(&field(&r, "ConcurrentRequests")?)?
        && !(1.0..=8.0).contains(&c)
    {
        return expr_err("ConcurrentRequests must be a number from 1 to 8.");
    }
    match field(&r, "Culture")? {
        Value::Null | Value::Text(_) => {}
        other => return conv_err(&other, "Text"),
    }
    match field(&r, "SimilarityColumnName")? {
        Value::Null => {}
        v => o.similarity_column = Some(text(&v)?.to_string()),
    }
    match field(&r, "TransformationTable")? {
        Value::Null => {}
        v => {
            let t = tbl(&v)?.clone();
            let (from, to) = (index_of(&t, "From")?, index_of(&t, "To")?);
            for row in &t.rows {
                let get = |i: usize| row.get(i).cloned().unwrap_or(Value::Null).check();
                if let (Value::Text(f), Value::Text(to)) = (get(from)?, get(to)?) {
                    let key = fold(&f, o.ignore_case, false);
                    o.transform.insert(key, to.to_string());
                }
            }
        }
    }
    Ok(o)
}

fn field(r: &crate::m::value::Record, name: &str) -> Res<Value> {
    r.get(name).cloned().unwrap_or(Value::Null).check()
}

fn fold(s: &str, ignore_case: bool, ignore_space: bool) -> String {
    let s: String = if ignore_space {
        s.chars().filter(|c| !c.is_whitespace()).collect()
    } else {
        s.to_string()
    };
    if ignore_case { s.to_lowercase() } else { s }
}

/// A text as it is compared: replaced by the transformation table, then folded.
fn prepare(s: &str, o: &Options) -> Vec<char> {
    let replaced = o
        .transform
        .get(&fold(s, o.ignore_case, false))
        .map_or(s, String::as_str);
    fold(replaced, o.ignore_case, o.ignore_space).chars().collect()
}

/// The pairs of adjacent characters of a text (the character itself for a one-character
/// text), counted.
fn pairs_of(s: &[char]) -> HashMap<(char, char), usize> {
    let mut m = HashMap::new();
    match s {
        [] => {}
        [c] => *m.entry((*c, '\0')).or_insert(0) += 1,
        _ => {
            for w in s.windows(2) {
                if let [a, b] = w {
                    *m.entry((*a, *b)).or_insert(0) += 1;
                }
            }
        }
    }
    m
}

/// BIcraft's similarity of two prepared texts, from 0 to 1: twice the number of character pairs
/// they share over the number of pairs both have (each pair counted as often as it occurs); 1
/// for equal texts.
fn similarity(
    a: &[char],
    pa: &HashMap<(char, char), usize>,
    b: &[char],
    pb: &HashMap<(char, char), usize>,
) -> f64 {
    if a == b {
        return 1.0;
    }
    let total: usize = pa.values().sum::<usize>() + pb.values().sum::<usize>();
    if total == 0 {
        return 0.0;
    }
    let shared: usize = pa
        .iter()
        .map(|(k, n)| (*n).min(pb.get(k).copied().unwrap_or(0)))
        .sum();
    (2 * shared) as f64 / total as f64
}

/// A key: the prepared text of each key column, `None` when one is null.
type Key = Option<Vec<(Vec<char>, HashMap<(char, char), usize>)>>;

fn keys(t: &Table, cols: &[usize], o: &Options) -> Res<Vec<Key>> {
    let mut out = Vec::with_capacity(t.rows.len());
    for row in &t.rows {
        let mut k = Vec::with_capacity(cols.len());
        let mut null = false;
        for &c in cols {
            match row.get(c).cloned().unwrap_or(Value::Null).check()? {
                Value::Null => null = true,
                Value::Text(s) => {
                    let p = prepare(&s, o);
                    let pp = pairs_of(&p);
                    k.push((p, pp));
                }
                other => {
                    let name = t.columns.get(c).map_or("", |c| &c.name);
                    return expr_err(format!(
                        "Fuzzy matching compares texts; the column '{name}' holds a value of type {}.",
                        other.type_name()
                    ));
                }
            }
        }
        out.push((!null).then_some(k));
    }
    Ok(out)
}

/// The mean similarity of two keys over their columns (0 when either has a null).
fn key_similarity(a: &Key, b: &Key) -> f64 {
    let (Some(a), Some(b)) = (a, b) else { return 0.0 };
    if a.is_empty() {
        return 0.0;
    }
    let sum: f64 = a
        .iter()
        .zip(b.iter())
        .map(|((ta, pa), (tb, pb))| similarity(ta, pa, tb, pb))
        .sum();
    sum / a.len() as f64
}

/// Each left row's matching right rows, and their scores.
type Matches = (Vec<Vec<usize>>, Vec<Vec<f64>>);

/// For each left row, the right rows at or above the threshold (at most `NumberOfMatches`, the
/// most similar first, ties in the right table's order), kept in the right table's order, with
/// their scores.
fn fuzzy_matches(
    interp: &mut Interp,
    left: &Table,
    lk: &[usize],
    right: &Table,
    rk: &[usize],
    o: &Options,
) -> Res<Matches> {
    if lk.len() != rk.len() {
        return expr_err("The number of keys in the two tables must be the same.");
    }
    let lkeys = keys(left, lk, o)?;
    let rkeys = keys(right, rk, o)?;
    let mut matches = Vec::with_capacity(lkeys.len());
    let mut scores = Vec::with_capacity(lkeys.len());
    for l in &lkeys {
        interp.tick(rkeys.len() as u64 + 1)?;
        let mut hits: Vec<(usize, f64)> = rkeys
            .iter()
            .enumerate()
            .map(|(i, r)| (i, key_similarity(l, r)))
            .filter(|(_, s)| *s >= o.threshold && *s > 0.0)
            .collect();
        if let Some(n) = o.matches
            && hits.len() > n
        {
            hits.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            hits.truncate(n);
            hits.sort_by_key(|h| h.0);
        }
        matches.push(hits.iter().map(|h| h.0).collect());
        scores.push(hits.iter().map(|h| h.1).collect());
    }
    Ok((matches, scores))
}

/// `Table.FuzzyJoin(table1, key1, table2, key2, joinKind, options)`: `Table.Join` (inner by
/// default) with rows matched by similarity; `SimilarityColumnName` adds each pair's score.
fn fuzzy_join(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let left = tbl(arg(a, 0))?.clone();
    let lk = key_cols(&left, arg(a, 1))?;
    let right = tbl(arg(a, 2))?.clone();
    let rk = key_cols(&right, arg(a, 3))?;
    let kind = match arg(a, 4) {
        Value::Null => 0,
        v => join_kind(v)?,
    };
    let o = options(arg(a, 5))?;
    let (matches, scores) = fuzzy_matches(interp, &left, &lk, &right, &rk, &o)?;
    let column = o.similarity_column.as_deref().map(|n| (n, scores.as_slice()));
    join_matched(interp, &left, &right, kind, &matches, column)
}

/// `Table.FuzzyNestedJoin(table1, key1, table2, key2, newColumnName, joinKind, options)`:
/// `Table.NestedJoin` (left outer by default) with rows matched by similarity;
/// `SimilarityColumnName` adds each nested row's score.
fn fuzzy_nested_join(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let left = tbl(arg(a, 0))?.clone();
    let lk = key_cols(&left, arg(a, 1))?;
    let right = tbl(arg(a, 2))?.clone();
    let rk = key_cols(&right, arg(a, 3))?;
    let name = text(arg(a, 4))?.to_string();
    let kind = join_kind(arg(a, 5))?;
    let o = options(arg(a, 6))?;
    let (matches, scores) = fuzzy_matches(interp, &left, &lk, &right, &rk, &o)?;
    let column = o.similarity_column.as_deref().map(|n| (n, scores.as_slice()));
    nested_join_matched(interp, &left, &right, &rk, &name, kind, (&matches, column))
}

/// `Table.FuzzyGroup(table, key, aggregatedColumns, options)`: rows whose keys are similar form
/// one group. The distinct keys are taken in order of first appearance, each joining the first
/// group whose first key it is similar enough to, else starting a group; a group's key is its
/// most frequent key (the first one on a tie). Groups come in order of first appearance.
fn fuzzy_group(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let kc = key_cols(&t, arg(a, 1))?;
    let aggs: Vec<Vec<Value>> = match arg(a, 2) {
        Value::List(l) if l.is_empty() => Vec::new(),
        v => pairs(v)?,
    };
    let o = options(arg(a, 3))?;
    if o.similarity_column.is_some() {
        return unsupported("`Table.FuzzyGroup` with SimilarityColumnName");
    }
    let (groups, key_values, _) = clusters(interp, &t, &kc, &o)?;
    aggregate(interp, arg(a, 0), &kc, &aggs, &groups, key_values)
}

/// The groups of `Table.FuzzyGroup`: the rows of each, its key values, and the row they come from.
type Clusters = (Vec<Vec<usize>>, Vec<Vec<Value>>, Vec<usize>);

fn clusters(interp: &mut Interp, t: &Table, kc: &[usize], o: &Options) -> Res<Clusters> {
    let row_keys = keys(t, kc, o)?;
    // groups of rows: (first key's row, rows); rows whose key is null group together
    let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
    // the group of each key already seen as written (null keys group together)
    let mut seen: HashMap<Option<String>, usize> = HashMap::new();
    let written = |r: usize| -> Option<String> {
        let row = t.rows.get(r)?;
        let vals: Vec<&Value> = kc.iter().map(|&c| row.get(c).unwrap_or(&Value::Null)).collect();
        hash_key(&vals, false)
    };
    for (i, k) in row_keys.iter().enumerate() {
        let w = k.as_ref().and_then(|_| written(i));
        let found = match seen.get(&w) {
            Some(g) => Some(*g),
            None if k.is_none() => None,
            None => {
                interp.tick(groups.len() as u64 + 1)?;
                groups.iter().position(|(first, _)| {
                    row_keys
                        .get(*first)
                        .is_some_and(|f| f.is_some() && key_similarity(f, k) >= o.threshold)
                })
            }
        };
        let g = match found {
            Some(g) => g,
            None => {
                groups.push((i, Vec::new()));
                interp.check_rows(groups.len())?;
                groups.len() - 1
            }
        };
        seen.insert(w, g);
        if let Some((_, rows)) = groups.get_mut(g) {
            rows.push(i);
        }
    }
    let mut key_values = Vec::with_capacity(groups.len());
    let mut reps = Vec::with_capacity(groups.len());
    for (_, rows) in &groups {
        // the most frequent key as written in the group (the first one on a tie)
        let mut counts: HashMap<Option<String>, (usize, usize)> = HashMap::new();
        for &r in rows {
            let e = counts.entry(written(r)).or_insert((0, r));
            e.0 += 1;
        }
        let best = counts
            .values()
            .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)))
            .map_or(0, |e| e.1);
        reps.push(best);
        key_values.push(
            kc.iter()
                .map(|&c| {
                    t.rows
                        .get(best)
                        .and_then(|row| row.get(c))
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect(),
        );
    }
    Ok((groups.into_iter().map(|(_, r)| r).collect(), key_values, reps))
}

/// `Table.AddFuzzyClusterColumn(table, columnName, newColumnName, options)`: a new last column
/// holding, for each row, the representative value of the column's cluster: the column's values
/// are grouped as `Table.FuzzyGroup` groups its keys, and each group's value is its most frequent
/// one as written (the first on a tie); null stays null. `SimilarityColumnName` adds each value's
/// similarity to its representative.
fn add_fuzzy_cluster_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let c = index_of(&t, text(arg(a, 1))?)?;
    let name = text(arg(a, 2))?.to_string();
    let o = options(arg(a, 3))?;
    let (groups, key_values, reps) = clusters(interp, &t, &[c], &o)?;
    let row_keys = keys(&t, &[c], &o)?;
    // per row: its cluster's value and its similarity to it
    let mut cluster = vec![(Value::Null, Value::Null); t.rows.len()];
    for ((rows, key), rep) in groups.iter().zip(key_values).zip(reps) {
        let v = key.into_iter().next().unwrap_or(Value::Null);
        for &r in rows {
            let (Some(slot), Some(k)) = (cluster.get_mut(r), row_keys.get(r)) else {
                continue;
            };
            let score = match (k, row_keys.get(rep)) {
                (Some(_), Some(rk @ Some(_))) => Value::num(key_similarity(k, rk)),
                _ => Value::Null,
            };
            *slot = (v.clone(), score);
        }
    }
    let mut columns = t.columns.clone();
    let ty = t.columns.get(c).map(|c| c.ty.clone()).unwrap_or_else(MType::any);
    columns.push(super::table::col(name.as_str(), ty));
    if let Some(s) = &o.similarity_column {
        columns.push(super::table::col(
            s.as_str(),
            MType::prim(crate::m::value::Kind::Number).nullable(),
        ));
    }
    let similar = o.similarity_column.is_some();
    let rows = t
        .rows
        .iter()
        .zip(cluster)
        .map(|(r, (v, score))| {
            let mut r = r.clone();
            r.push(v);
            if similar {
                r.push(score);
            }
            r
        })
        .collect();
    super::table::make(interp, columns, rows)
}
