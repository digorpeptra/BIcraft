//! `List.Random` (G108, 2026-11-30): numbers from BIcraft's own generator, seeded by the caller
//! or, without a seed, per evaluation from the caller's clock (`docs/formats/data-sources.md`,
//! "Added in G108").

use super::{Builtin, arg, b, count, opt_number};
use crate::m::eval::{Interp, whole};
use crate::m::value::{Res, Value, expr_err, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[b("List.Random", 1, 2, random)];

/// `List.Random(count, seed)`: `count` numbers from 0 (included) to 1 (excluded), drawn by
/// BIcraft's own generator (SplitMix64), so the numbers are not those another engine draws. A
/// seed gives the same list every time. Without one, the list is seeded from the caller's clock
/// and the number of unseeded lists the evaluation already drew, so each call differs; without
/// the caller's clock it is unsupported, as `Number.Random` is.
fn random(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let n = count(arg(a, 0))?;
    interp.check_rows(n)?;
    let mut state = match opt_number(arg(a, 1))? {
        Some(seed) => match whole(seed) {
            Some(s) => s as u64,
            None => return expr_err(format!("The seed {seed} must be a whole number.")),
        },
        None => {
            let Some(clock) = interp.clock_utc_ms() else {
                return unsupported("`List.Random` without a seed (no clock was given)");
            };
            interp.random_draws = interp.random_draws.wrapping_add(1);
            (clock as u64) ^ interp.random_draws.wrapping_mul(0xA076_1D64_78BD_642F)
        }
    };
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        interp.tick(1)?;
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        // the top 53 bits as a fraction of 2^53
        out.push(Value::num((z >> 11) as f64 / (1u64 << 53) as f64));
    }
    Ok(Value::list(out))
}
