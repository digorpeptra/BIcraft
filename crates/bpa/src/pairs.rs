//! Finds the predicates that compare each object with every other of a collection.
//!
//! Role: find measure column
//!
//! `Model.AllMeasures.Any(Expression = outerIt.Expression and it <> outerIt)`, run on each measure,
//! reads every measure each time: the square of the model's size. When the predicate starts with
//! an equality between something of the element alone and something of the outer object alone,
//! the elements can be indexed by their side once, and only those equal to the other side need the
//! predicate; the others make it false at its first condition. The same goes for a predicate that
//! starts with `RegEx.IsMatch(Expression, "USERELATIONSHIP..." + current.Name)`: only the elements
//! whose text holds the word the pattern starts with can match.

use std::collections::HashMap;

use crate::eval::{V, is_enum_type, is_static_type};
use crate::linq::{BinOp, Ex};
use crate::tokens;

/// The two sides of the comparison a predicate starts with.
pub(crate) struct Sides<'e> {
    /// `RegEx.IsMatch(element, outer)`, else `element = outer`.
    pub(crate) regex: bool,
    /// Reads the element only.
    pub(crate) element: &'e Ex,
    /// Reads anything but the element.
    pub(crate) outer: &'e Ex,
}

/// Elements by the hash of their key.
pub(crate) type ByKey = HashMap<u64, Vec<V>>;

const ELEMENT: u8 = 1;
const OUTER: u8 = 2;
/// Neither can be told apart: an inner predicate, where `it` and `outerIt` change meaning.
const UNKNOWN: u8 = 4;

/// Methods for which an element the predicate refuses changes nothing.
pub(crate) fn narrows(method: &str) -> bool {
    matches!(
        method,
        "any" | "count" | "longcount" | "where" | "first" | "firstordefault" | "last" | "lastordefault"
    )
}

/// Whether `ex` is a property path from the model (`Model.AllMeasures`): the same collection
/// whatever the object the rule runs on. `is_param`: a lambda parameter of that name is in reach.
pub(crate) fn of_the_model(ex: &Ex, is_param: impl Fn(&str) -> bool) -> bool {
    let mut at = ex;
    while let Ex::Member(base, _) = at {
        at = base;
    }
    !std::ptr::eq(at, ex) && matches!(at, Ex::Name(n) if n.eq_ignore_ascii_case("model") && !is_param(n))
}

/// The comparison predicate `f` starts with, when its sides can be told apart.
pub(crate) fn sides(f: &Ex, is_param: impl Fn(&str) -> bool) -> Option<Sides<'_>> {
    let (lambda, mut at) = match f {
        Ex::Lambda(p, body) => (Some(p.as_str()), body.as_ref()),
        _ => (None, f),
    };
    while let Ex::Binary(BinOp::And, l, _) = at {
        at = l;
    }
    let (l, r, regex) = match at {
        Ex::Binary(BinOp::Eq, l, r) => (l.as_ref(), r.as_ref(), false),
        Ex::Call(Some(t), name, args) if name.eq_ignore_ascii_case("ismatch") => {
            let (Ex::Name(t), [input, pattern]) = (t.as_ref(), args.as_slice()) else {
                return None;
            };
            if !t.eq_ignore_ascii_case("regex") || lambda == Some(t) || is_param(t) {
                return None;
            }
            (input, pattern, true)
        }
        _ => return None,
    };
    let is_param = &is_param as &dyn Fn(&str) -> bool;
    let (a, b) = (reads(l, lambda, is_param), reads(r, lambda, is_param));
    if regex && a != ELEMENT {
        return None;
    }
    let (element, outer) = if a == ELEMENT { (l, (r, b)) } else { (r, (l, a)) };
    if (a != ELEMENT && b != ELEMENT) || outer.1 & (ELEMENT | UNKNOWN) != 0 {
        return None;
    }
    Some(Sides {
        regex,
        element,
        outer: outer.0,
    })
}

/// The word every text that `pattern` matches holds, in lowercase: its first letters, when
/// nothing makes them optional. `pattern` is without its inline options.
pub(crate) fn first_word(pattern: &str) -> Option<String> {
    let end = pattern
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(pattern.len());
    let (word, rest) = pattern.split_at(end);
    // `ab*`: the last letter belongs to what follows
    let word = match rest.chars().next() {
        Some('*' | '?' | '+' | '{') => word.get(..word.len().checked_sub(1)?)?,
        _ => word,
    };
    (!word.is_empty() && !rest.contains('|')).then(|| word.to_ascii_lowercase())
}

/// Whether `text` may hold `word` (lowercase ASCII) for a pattern that may ignore case: a text
/// with other letters than ASCII ones may, since some of them fold to ASCII.
pub(crate) fn may_hold(text: &str, word: &str) -> bool {
    !text.is_ascii()
        || text
            .as_bytes()
            .windows(word.len())
            .any(|w| w.eq_ignore_ascii_case(word.as_bytes()))
}

/// What `ex` reads, in the scope of a predicate.
fn reads(ex: &Ex, lambda: Option<&str>, is_param: &dyn Fn(&str) -> bool) -> u8 {
    let sub = |x: &Ex| reads(x, lambda, is_param);
    let free = |n: &str| lambda != Some(n) && !is_param(n);
    match ex {
        Ex::Null | Ex::Bool(_) | Ex::Num(_) | Ex::Str(_) => 0,
        Ex::It => ELEMENT,
        Ex::OuterIt | Ex::Current => OUTER,
        Ex::Lambda(..) => UNKNOWN,
        Ex::Name(n) => {
            if lambda == Some(n) {
                ELEMENT
            } else if is_param(n) {
                OUTER
            } else if tokens::is_type_name(n) {
                0
            } else {
                ELEMENT
            }
        }
        Ex::Member(base, _) => match base.as_ref() {
            Ex::Name(t) if is_enum_type(t) && free(t) => 0,
            base => sub(base),
        },
        Ex::Index(a, b) | Ex::Binary(_, a, b) => sub(a) | sub(b),
        Ex::Unary(_, a) => sub(a),
        Ex::Cond(a, b, c) => sub(a) | sub(b) | sub(c),
        Ex::Call(target, name, args) => {
            let on = match target.as_deref() {
                None => ELEMENT,
                Some(Ex::Name(t)) if is_static_type(t) && free(t) => 0,
                Some(t) => sub(t),
            };
            let scoped = !args.is_empty()
                && !matches!(
                    name.to_ascii_lowercase().as_str(),
                    "replace"
                        | "contains"
                        | "startswith"
                        | "endswith"
                        | "substring"
                        | "indexof"
                        | "lastindexof"
                        | "trim"
                        | "trimstart"
                        | "trimend"
                        | "getannotation"
                        | "tostring"
                        | "concat"
                );
            args.iter()
                .fold(on | if scoped { UNKNOWN } else { 0 }, |all, a| all | sub(a))
        }
    }
}
