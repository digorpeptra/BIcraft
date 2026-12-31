//! Moments between two steps where a test lets something else happen, so that a race with another program
//! comes at each run and not once in a while: nothing in a program. With the feature `test-pauses`, which only
//! tests turn on, [`then`] says what this thread does when it comes to the moment of that name.
//!
//! Role: schedule function (test)

/// The moment `at` has come.
#[cfg(not(feature = "test-pauses"))]
#[inline(always)]
pub fn here(_at: &'static str) {}

#[cfg(feature = "test-pauses")]
pub use set::{here, then};

#[cfg(feature = "test-pauses")]
mod set {
    use std::cell::RefCell;

    type Act = Box<dyn FnOnce()>;

    thread_local! {
        static THEN: RefCell<Option<(&'static str, Act)>> = const { RefCell::new(None) };
    }

    /// The moment `at` has come.
    pub fn here(at: &'static str) {
        let act = THEN.with(|t| t.borrow_mut().take_if(|(when, _)| *when == at));
        if let Some((_, act)) = act {
            act();
        }
    }

    /// This thread runs `act` the next time it comes to `at`, in place of what it was to do before.
    pub fn then(at: &'static str, act: impl FnOnce() + 'static) {
        THEN.with(|t| *t.borrow_mut() = Some((at, Box::new(act))));
    }
}
