//! What a database said of itself while one question is answered: its tables, and the columns of each (BIcraft's own
//! design). A question over live tables runs several evaluations (whether the source runs a grouping, its keys, each
//! statement), each with a connector of its own, some at once; each asked the server again for the same description.
//!
//! A [`Told`] is made for a question and goes with it: the next one asks the server again, so a table changed
//! meanwhile is seen as before. An answer that failed, or that a stopped call never got, is not kept: whoever asks
//! next asks the server. Two that ask at once send one statement, and the second waits for it.
//!
//! Role: cache schema

use std::any::Any;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, RandomState};
use std::sync::{Arc, Mutex, PoisonError};

use crate::connect::Arg;

/// Most answers kept: past them the server is asked, as without a [`Told`].
const MOST: usize = 10_000;

/// One answer, once it is there; locked while the server is asked for it.
type Slot = Arc<Mutex<Option<Arc<dyn Any + Send + Sync>>>>;

/// What the servers told during one question; cloning shares it.
#[derive(Clone, Default)]
pub struct Told(Arc<Inner>);

#[derive(Default)]
struct Inner {
    /// Hashes who asks; its random seed is this question's own.
    hasher: RandomState,
    answers: Mutex<HashMap<(u64, String), Slot>>,
}

impl std::fmt::Debug for Told {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.answers.lock().map_or(0, |a| a.len());
        write!(f, "Told({n} answers)")
    }
}

impl Told {
    /// Who asks: the server, the database, the account and every setting the answers depend on. Only a hash is kept.
    pub fn key(&self, parts: &impl Hash) -> u64 {
        self.0.hasher.hash_one(parts)
    }

    /// The answer to `what` for `key`: the one already given, else that of `ask`, kept unless it is an error.
    pub fn ask<T: Clone + Send + Sync + 'static, E>(
        &self,
        key: u64,
        what: &str,
        ask: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let slot = {
            let mut answers = self.0.answers.lock().unwrap_or_else(PoisonError::into_inner);
            let at = (key, what.to_string());
            match answers.get(&at) {
                Some(slot) => Some(Arc::clone(slot)),
                None if answers.len() < MOST => Some(Arc::clone(answers.entry(at).or_default())),
                None => None,
            }
        };
        let Some(slot) = slot else {
            return ask();
        };
        let mut told = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(answer) = told.as_ref().and_then(|t| t.downcast_ref::<T>()) {
            return Ok(answer.clone());
        }
        let answer = ask()?;
        *told = Some(Arc::new(answer.clone()));
        Ok(answer)
    }
}

/// A [`Told`] for the source that one call of a connector opened.
#[derive(Clone, Debug)]
pub struct Asks {
    told: Told,
    call: u64,
}

impl Told {
    /// For the source of `function` called with `args`: they name the server, the database, the options and the native
    /// query. Two connectors of one question have the same settings.
    pub fn of_call(&self, function: &str, args: &[Arg]) -> Asks {
        // (an argument is no key: a double has no hash but its text's)
        let call = self.key(&(function, format!("{args:?}")));
        Asks {
            told: self.clone(),
            call,
        }
    }
}

impl Asks {
    /// [`Told::ask`] for `account`, which signs the source in: its name and its secret, of which only a hash is kept.
    pub fn ask<T: Clone + Send + Sync + 'static, E>(
        &self,
        account: &impl Hash,
        what: &str,
        ask: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        self.told.ask(self.told.key(&(self.call, account)), what, ask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn an_answer_is_asked_once_by_all_who_ask_at_once_and_an_error_again() {
        let told = Told::default();
        let me = told.key(&("server", "me"));
        assert_eq!(told.ask(me, "t", || Err::<u32, _>("no")), Err("no"));
        let asked = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    let answer = told.ask(me, "t", || {
                        asked.fetch_add(1, Ordering::Relaxed);
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        Ok::<_, ()>(7u32)
                    });
                    assert_eq!(answer, Ok(7));
                });
            }
        });
        assert_eq!(asked.load(Ordering::Relaxed), 1);
        // another account, and another table, are asked for
        let other = told.key(&("server", "somebody else"));
        assert_eq!(told.ask(other, "t", || Ok::<_, ()>(8u32)), Ok(8));
        assert_eq!(told.ask(me, "u", || Ok::<_, ()>(9u32)), Ok(9));
    }
}
