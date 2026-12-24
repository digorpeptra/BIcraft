//! `List.Random`, `Number.Random`, `Number.RandomBetween` and `Text.NewGuid` (G108): numbers from
//! BIcraft's own generator, seeded by the caller or, without a seed, per evaluation from the
//! caller's clock (`docs/formats/data-sources.md`, "Added in G108").

use super::{Builtin, arg, b, count, number, opt_number};
use crate::m::eval::{Interp, whole};
use crate::m::value::{Res, Value, expr_err, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[
    b("List.Random", 1, 2, random),
    b("Number.Random", 0, 0, number_random),
    b("Number.RandomBetween", 2, 2, number_random_between),
    b("Text.NewGuid", 0, 0, new_guid),
];

/// The generator (SplitMix64): its state moves on, and gives 64 bits.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A number from 0 (included) to 1 (excluded): the top 53 bits as a fraction of 2^53.
fn fraction(state: &mut u64) -> f64 {
    (next(state) >> 11) as f64 / (1u64 << 53) as f64
}

/// A state no other call of this evaluation has, from the caller's clock and the number of draws
/// so far. Without the caller's clock, `function` is unsupported.
fn unseeded(interp: &mut Interp, function: &str) -> Res<u64> {
    let Some(clock) = interp.clock_utc_ms() else {
        return unsupported(format!("`{function}` without a seed (no clock was given)"));
    };
    interp.random_draws = interp.random_draws.wrapping_add(1);
    Ok((clock as u64) ^ interp.random_draws.wrapping_mul(0xA076_1D64_78BD_642F))
}

fn number_random(interp: &mut Interp, _: &[Value]) -> Res<Value> {
    Ok(Value::num(fraction(&mut unseeded(interp, "Number.Random")?)))
}

fn number_random_between(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let (bottom, top) = (number(arg(a, 0))?, number(arg(a, 1))?);
    let f = fraction(&mut unseeded(interp, "Number.RandomBetween")?);
    Ok(Value::num(bottom + (top - bottom) * f))
}

/// `Text.NewGuid()`: a random identifier (RFC 9562, version 4), in lower case.
fn new_guid(interp: &mut Interp, _: &[Value]) -> Res<Value> {
    let mut state = unseeded(interp, "Text.NewGuid")?;
    let (a, b) = (next(&mut state), next(&mut state));
    // the version (4) and the variant (binary 10) take the place of six random bits
    let (a, b) = ((a & !0xF000) | 0x4000, (b & !(0b11 << 62)) | (0b10 << 62));
    Ok(Value::text(format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xFFFF,
        a & 0xFFFF,
        b >> 48,
        b & 0xFFFF_FFFF_FFFF
    )))
}

/// `List.Random(count, seed)`: `count` numbers from 0 (included) to 1 (excluded), drawn by
/// BIcraft's own generator (SplitMix64), so the numbers are not those another engine draws. A
/// seed gives the same list every time. Without one, the list is seeded from the caller's clock
/// and the number of unseeded lists the evaluation already drew, so each call differs; without
/// the caller's clock it is unsupported.
fn random(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let n = count(arg(a, 0))?;
    interp.check_rows(n)?;
    let mut state = match opt_number(arg(a, 1))? {
        Some(seed) => match whole(seed) {
            Some(s) => s as u64,
            None => return expr_err(format!("The seed {seed} must be a whole number.")),
        },
        None => unseeded(interp, "List.Random")?,
    };
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        interp.tick(1)?;
        out.push(Value::num(fraction(&mut state)));
    }
    Ok(Value::list(out))
}
