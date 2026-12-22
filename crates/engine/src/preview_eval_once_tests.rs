//! What the randomized evaluator tests share: a seeded generator, and a query run with the
//! reference evaluator and with the storage engine, cold and warm, which must agree.

use serde_json::{Value, json};

use super::storage_tests::{evaluate, same};
use crate::Session;

pub(super) struct Rng(pub(super) u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    }
    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    pub(super) fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len() as u64) as usize]
    }
}

/// The reference's answer, then the storage engine's cold and warm: all the same, errors too.
pub(super) fn check(s: &mut Session, q: &str) -> Result<Value, String> {
    let want = evaluate(s, q, false);
    s.execute("dax.clear_cache", &json!({})).unwrap();
    for what in ["cold", "warm"] {
        let got = evaluate(s, q, true);
        match (&want, &got) {
            (Ok(a), Ok(b)) => assert!(same(a, b), "{what} {q}\nreference {a}\nstorage {b}"),
            (Err(a), Err(b)) => assert_eq!(a, b, "{what} {q}"),
            (a, b) => panic!("{what} {q}\nreference {a:?}\nstorage {b:?}"),
        }
    }
    want
}

pub(super) fn env(name: &str, default: u64) -> u64 {
    bicraft_env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}
