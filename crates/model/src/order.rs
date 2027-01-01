//! Three-way merge of the order of a list whose items are already merged: a report's pages, a
//! table visual's columns, the levels of a hierarchy, the queries of the editor.
//! Role: merge sort-order
//!
//! Shared by the merges of the two formats (`bicraft-tmdl`, `bicraft-diff`; `docs/dev/diff.md`,
//! "Merging branches"), which name the items by numbers of their own.

use std::collections::{HashMap, HashSet};

/// A merged order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    /// Every item of the two sides, once.
    pub items: Vec<usize>,
    /// The two sides ordered the same items in two ways: `items` follows ours, this one theirs.
    pub theirs: Option<Vec<usize>>,
}

/// Merges two orders derived from `base`. `ours` and `theirs` list the items each side has, without
/// those that are gone from the result.
///
/// - The items both sides have come in the order of the side that changed it, in ours when neither
///   did or when `ordered` is false (a list whose order says nothing).
/// - An item only one side has follows the item it follows there. Where both sides have such items
///   at one place, the run whose first name (`name`) sorts first comes first, so that swapping
///   the sides gives the same list.
pub fn merge_order(
    base: &[usize],
    ours: &[usize],
    theirs: &[usize],
    ordered: bool,
    name: &dyn Fn(usize) -> String,
) -> Order {
    let (in_ours, in_theirs): (HashSet<usize>, HashSet<usize>) =
        (ours.iter().copied().collect(), theirs.iter().copied().collect());
    let common = |list: &[usize]| -> Vec<usize> {
        list.iter()
            .copied()
            .filter(|i| in_ours.contains(i) && in_theirs.contains(i))
            .collect()
    };
    let (co, ct) = (common(ours), common(theirs));
    let of_ours = follow(ours, &in_theirs);
    let of_theirs = follow(theirs, &in_ours);
    let along = |spine: &[usize]| -> Vec<usize> {
        let mut out = Vec::with_capacity(ours.len().saturating_add(theirs.len()));
        let gap = |out: &mut Vec<usize>, after: Option<usize>| {
            let empty = Vec::new();
            let (a, b) = (
                of_ours.get(&after).unwrap_or(&empty),
                of_theirs.get(&after).unwrap_or(&empty),
            );
            let swap = match (a.first(), b.first()) {
                (Some(&x), Some(&y)) => name(y) < name(x),
                _ => false,
            };
            let (first, second) = if swap { (b, a) } else { (a, b) };
            out.extend(first);
            out.extend(second);
        };
        gap(&mut out, None);
        for &i in spine {
            out.push(i);
            gap(&mut out, Some(i));
        }
        out
    };
    if co == ct || !ordered {
        return Order {
            items: along(&co),
            theirs: None,
        };
    }
    let in_base: HashSet<usize> = base.iter().copied().collect();
    let old =
        |list: &[usize]| -> Vec<usize> { list.iter().copied().filter(|i| in_base.contains(i)).collect() };
    let (cb, bo, bt) = (common(base), old(&co), old(&ct));
    if bo == bt || (bo != cb && bt == cb) {
        Order {
            items: along(&co),
            theirs: None,
        }
    } else if bo == cb {
        Order {
            items: along(&ct),
            theirs: None,
        }
    } else {
        Order {
            items: along(&co),
            theirs: Some(along(&ct)),
        }
    }
}

/// The items of `list` the other side lacks, by the item they follow (`None`: at the start).
fn follow(list: &[usize], other: &HashSet<usize>) -> HashMap<Option<usize>, Vec<usize>> {
    let mut out: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    let mut after = None;
    for &i in list {
        if other.contains(&i) {
            after = Some(i);
        } else {
            out.entry(after).or_default().push(i);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters as items, the letter itself as the name.
    fn run(base: &str, ours: &str, theirs: &str) -> (String, Option<String>) {
        let ids = |s: &str| s.bytes().map(usize::from).collect::<Vec<_>>();
        let text =
            |v: &[usize]| -> String { v.iter().map(|&i| char::from(u8::try_from(i).unwrap())).collect() };
        let name = |i: usize| char::from(u8::try_from(i).unwrap()).to_string();
        let m = merge_order(&ids(base), &ids(ours), &ids(theirs), true, &name);
        (text(&m.items), m.theirs.as_deref().map(text))
    }

    #[test]
    fn additions_follow_their_neighbour_whichever_side_is_ours() {
        assert_eq!(run("abc", "abxc", "abc"), ("abxc".into(), None));
        for (o, t) in [("abcx", "abcy"), ("abcy", "abcx")] {
            assert_eq!(run("abc", o, t), ("abcxy".into(), None));
        }
        assert_eq!(run("", "xy", "ab"), ("abxy".into(), None));
    }

    #[test]
    fn the_side_that_reordered_gives_the_order() {
        for (o, t) in [("cab", "abcd"), ("abcd", "cab")] {
            assert_eq!(run("abc", o, t), ("cdab".into(), None));
        }
        assert_eq!(run("abc", "cab", "cab"), ("cab".into(), None));
        assert_eq!(run("abc", "cab", "bac"), ("cab".into(), Some("bac".into())));
    }
}
