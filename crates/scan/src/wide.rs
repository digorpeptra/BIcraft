//! The kernels' inner loops compiled for the vectors the processor has: the program is built for the
//! oldest 64-bit x86, whose vectors hold four data ids; those of AVX2 hold eight, those of AVX-512
//! sixteen. [`wide`] compiles a loop once for each and runs the one for this processor (detected
//! once). The loops themselves are plain safe Rust the compiler turns into vectors: every version
//! gives the same numbers. `fearless_simd` holds the one call from a common function to one compiled
//! for more instructions, which the language cannot check. Other processors have one set of vectors,
//! which the program is built for.
//!
//! Role: schedule function (fast-path)

#[cfg(target_arch = "x86_64")]
use bicraft_env::seams::{Seam, is_drawn};

/// The most bits of the vectors of a loop, where the tests draw them.
#[cfg(target_arch = "x86_64")]
const BITS: Seam = Seam::new("scan::wide::BITS", usize::MAX).among(&[128, 256, 512]);

/// Which vectors a loop runs on.
#[cfg(target_arch = "x86_64")]
fn level() -> fearless_simd::Level {
    static LEVEL: std::sync::OnceLock<fearless_simd::Level> = std::sync::OnceLock::new();
    #[cfg(test)]
    if let Some(bits) = tests::BITS.get() {
        return at_most(bits);
    }
    if is_drawn() {
        return at_most(BITS.get());
    }
    // (measures: at most so many bits)
    *crate::pool::Once::once(&LEVEL, || {
        at_most(super::env_rows("BICRAFT_SCAN_VECTOR_BITS").unwrap_or(usize::MAX))
    })
}

/// The widest vectors of this processor, of at most `bits` bits.
#[cfg(target_arch = "x86_64")]
fn at_most(bits: usize) -> fearless_simd::Level {
    use fearless_simd::Level;
    let level = Level::new();
    match bits {
        ..256 => Level::baseline(),
        256..512 => level.as_avx2().map_or(level, Level::Avx2),
        _ => level,
    }
}

/// Runs `f`, compiled for this processor's vectors: a closure marked `#[inline(always)]`, as is what
/// it calls.
#[inline(always)]
pub fn wide<R>(f: impl FnOnce() -> R) -> R {
    wide_or(
        #[inline(always)]
        |_| f(),
    )
}

/// [`wide`], `f` told how many bits the vectors have: a constant where it is compiled.
#[inline(always)]
pub(crate) fn wide_or<R>(f: impl FnOnce(usize) -> R) -> R {
    wide_within::<512, R>(f)
}

/// [`wide_or`] on vectors of at most `MOST` bits, for a loop the compiler makes slower on wider ones.
#[inline(always)]
pub(crate) fn wide_within<const MOST: usize, R>(f: impl FnOnce(usize) -> R) -> R {
    #[cfg(target_arch = "x86_64")]
    {
        use fearless_simd::{Level, Simd};
        let level = match level().as_avx2() {
            Some(v) if MOST < 512 => Level::Avx2(v),
            _ => level(),
        };
        match level {
            Level::Avx512(v) => {
                return v.vectorize(
                    #[inline(always)]
                    || f(512),
                );
            }
            Level::Avx2(v) => {
                return v.vectorize(
                    #[inline(always)]
                    || f(256),
                );
            }
            _ => {}
        }
    }
    f(128)
}

/// The bits of a block of booleans, 64 to a word, the first the lowest (as [`word_of`](super::word_of)),
/// read a vector at a time.
pub(crate) fn words_of(ok: &[bool], out: &mut [u64]) {
    #[cfg(target_arch = "x86_64")]
    {
        use fearless_simd::prelude::*;
        use fearless_simd::{Level, u8x64};
        #[inline(always)]
        fn each<S: fearless_simd::Simd>(simd: S, ok: &[bool], out: &mut [u64]) {
            for (o, ok) in out.iter_mut().zip(ok.chunks(64)) {
                *o = match ok.first_chunk::<64>() {
                    Some(ok) => {
                        // (a loop: `map` of an array is a call here, a value at a time)
                        let mut bytes = [0u8; 64];
                        for (b, o) in bytes.iter_mut().zip(ok) {
                            *b = u8::from(*o);
                        }
                        u8x64::simd_from(simd, bytes).simd_gt(0u8).to_bitmask()
                    }
                    None => super::word_of(ok),
                };
            }
        }
        match level() {
            Level::Avx512(v) => {
                return v.vectorize(
                    #[inline(always)]
                    || each(v, ok, out),
                );
            }
            Level::Avx2(v) => {
                return v.vectorize(
                    #[inline(always)]
                    || each(v, ok, out),
                );
            }
            _ => {}
        }
    }
    for (o, ok) in out.iter_mut().zip(ok.chunks(64)) {
        *o = super::word_of(ok);
    }
}

#[cfg(test)]
#[path = "wide_tests.rs"]
pub(crate) mod tests;
