//! The order in which a query's definitions are evaluated: each after those it reads, wherever they are written. The
//! expression of a definition "can use any of the defined entities" (<https://learn.microsoft.com/dax/define-statement-dax>).
//!
//! Role: sort dax-query

use std::collections::HashMap;

use bicraft_model::SemanticModel;

use crate::ast::{Define, Expr, Query};
use crate::query::push_children;

/// What a definition is named by: a variable or a table, a column of a table, a measure.
#[derive(PartialEq, Eq, Hash)]
enum Key {
    Name(String),
    Column(String, String),
    Measure(String),
}

fn up(s: &str) -> String {
    s.to_uppercase()
}

/// Puts the definitions of `query` in the order they are evaluated in: as written, but one that reads a later one comes
/// after it. A table or a variable named like a table of `model` is read only after its definition, as where it is written:
/// before it the name is the model's. Definitions that read each other in a circle stay as they are written.
pub fn put_definitions_in_order(query: &mut Query, model: &SemanticModel) {
    let mut places: HashMap<Key, usize> = HashMap::new();
    for (i, d) in query.defines.iter().enumerate() {
        let key = match d {
            Define::Var { name, .. } | Define::Table { name, .. } => Key::Name(up(name)),
            Define::Column { table, name, .. } => Key::Column(up(table), up(name)),
            Define::Measure { name, .. } => Key::Measure(up(name)),
            Define::Function { .. } => continue,
        };
        places.entry(key).or_insert(i);
    }
    let known = |k: &Key| matches!(k, Key::Name(n) if model.table(n).is_some());
    let reads: Vec<Vec<usize>> = query
        .defines
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let mut out = Vec::new();
            for k in read_by(d) {
                if let Some(&j) = places.get(&k)
                    && j != i
                    && (j < i || !known(&k))
                {
                    out.push(j);
                }
            }
            out.sort_unstable();
            out.dedup();
            out
        })
        .collect();
    if reads.iter().enumerate().all(|(i, of)| of.iter().all(|j| *j < i)) {
        return;
    }
    let Some(order) = sorted(&reads) else { return };
    let mut held: Vec<Option<Define>> = std::mem::take(&mut query.defines).into_iter().map(Some).collect();
    query.defines = order
        .into_iter()
        .filter_map(|i| held.get_mut(i).and_then(Option::take))
        .collect();
}

/// The names that the expression of `d` may read.
fn read_by(d: &Define) -> Vec<Key> {
    let (expr, home) = match d {
        Define::Measure { table, expr, .. } | Define::Column { table, expr, .. } => (expr, Some(table)),
        Define::Var { expr, .. } | Define::Table { expr, .. } => (expr, None),
        Define::Function { .. } => return Vec::new(),
    };
    let mut out: Vec<Key> = home.map(|t| Key::Name(up(t))).into_iter().collect();
    let mut stack = vec![expr];
    while let Some(e) = stack.pop() {
        match e {
            Expr::Name { name, .. } => out.push(Key::Name(up(name))),
            Expr::Column { table, name, .. } => {
                out.push(Key::Measure(up(name)));
                if let Some(t) = table.as_ref().or(home) {
                    out.push(Key::Column(up(t), up(name)));
                }
                out.extend(table.as_ref().map(|t| Key::Name(up(t))));
            }
            _ => {}
        }
        push_children(e, &mut stack);
    }
    out
}

/// The places of `reads`, each after those it reads, else in their order; `None`: some read each other in a circle.
fn sorted(reads: &[Vec<usize>]) -> Option<Vec<usize>> {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        New,
        Open,
        Done,
    }
    let mut state = vec![State::New; reads.len()];
    let mut out = Vec::with_capacity(reads.len());
    for root in 0..reads.len() {
        if state.get(root) != Some(&State::New) {
            continue;
        }
        let mut stack = vec![(root, 0usize)];
        while let Some((at, next)) = stack.pop() {
            *state.get_mut(at)? = State::Open;
            match reads.get(at)?.get(next) {
                Some(&j) => {
                    stack.push((at, next.saturating_add(1)));
                    match state.get(j)? {
                        State::New => stack.push((j, 0)),
                        State::Open => return None,
                        State::Done => {}
                    }
                }
                None => {
                    *state.get_mut(at)? = State::Done;
                    out.push(at);
                }
            }
        }
    }
    Some(out)
}
