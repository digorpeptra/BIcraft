//! What a value holds is let go of without a call for each value inside another: a list in a list, a
//! record in a record, a function that keeps the one before it, as many times over as an evaluation
//! has the time to make them (`List.Accumulate({1..5000000}, null, (s, _) => {s})`). The compiler's
//! own way calls itself for each and fills the stack, which ends the program.
//!
//! Role: remove m-expression memory
//!
//! Each kind of value that can hold another of its kind gives what it holds to [`let_go`] when it is
//! dropped, by [`Held`] or by a `Drop` of its own. The plan by blocks of the engine does it for the rows it evaluates for.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::ops::{Deref, DerefMut};

/// How many are let go of one within another before the next ones wait.
const DEEPEST: usize = 32;

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
    /// What waits for the ones around it to be gone.
    static WAITING: RefCell<Vec<Box<dyn Any>>> = const { RefCell::new(Vec::new()) };
}

/// Drops `held`: now, or once those it is within are gone when they are many.
pub fn let_go<T: 'static>(held: T) {
    let Ok(depth) = DEPTH.try_with(Cell::get) else {
        return;
    };
    let to = |n: usize| DEPTH.with(|d| d.set(n));
    if depth >= DEEPEST {
        let held: Box<dyn Any> = Box::new(held);
        // (nothing else borrows it: a value is pushed or popped, never dropped, meanwhile)
        let _ = WAITING.try_with(|w| w.borrow_mut().push(held));
        return;
    }
    to(depth.saturating_add(1));
    drop(held);
    if depth == 0 {
        while let Ok(Some(next)) = WAITING.try_with(|w| w.borrow_mut().pop()) {
            drop(next);
        }
    }
    to(depth);
}

/// A `T` that [`let_go`] drops.
#[derive(Debug, Clone, Default)]
pub(crate) struct Held<T: Default + 'static>(T);

impl<T: Default + 'static> Drop for Held<T> {
    fn drop(&mut self) {
        let_go(std::mem::take(&mut self.0));
    }
}

impl<T: Default + 'static> From<T> for Held<T> {
    fn from(held: T) -> Self {
        Self(held)
    }
}

impl<T: Default + 'static> Deref for Held<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Default + 'static> DerefMut for Held<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<'h, T: 'static> IntoIterator for &'h Held<Vec<T>> {
    type Item = &'h T;
    type IntoIter = std::slice::Iter<'h, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<T: 'static> FromIterator<T> for Held<Vec<T>> {
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        Self(items.into_iter().collect())
    }
}
