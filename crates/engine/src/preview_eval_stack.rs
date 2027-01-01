//! The stack an evaluation takes (G541): an expression is evaluated by functions that call one
//! another, a few of them for each of its levels and for each measure it reads, so measures nested a
//! thousand deep need more than a thread has (1 MiB for the main thread of a Windows program, 2 MiB
//! for a thread Rust starts).
//!
//! Role: cap dax-expression memory
//!
//! - An evaluation starts with [`START`] bytes at least ([`ample`]), so that everyday measures and
//!   the rows they iterate never look for more.
//! - Where less than [`LOW`] bytes are left ([`Engine::roomy`]), it goes on in another part of [`PART`] bytes,
//!   given back when that level returns; a half, a quarter or an eighth of one where the memory
//!   it may use has no room for more (G1040), twice [`LOW`] at least.
//! - Where the calls have a stack that no program can enlarge (WebAssembly: the browser's own, about 1 MB), the
//!   levels are counted instead, and past [`MAX_LEVELS`] the measure is refused (G962).
//! - An evaluation takes at most [`MOST`] bytes of them, counted in its memory; past that, or past
//!   the memory it may use, the measure is refused: no input overflows the stack.

use super::super::Fail;
use super::Engine;

/// The stack left under which an evaluation goes on in another part. What runs between two looks at
/// it fits: the frames of one level, and the walks over one expression, which have limits of their
/// own (`MAX_EXPR_DEPTH`). On Linux the measures of the tests, as deep as the parser takes, use some 130 KiB of it, and reading the
/// text of one takes 404 KiB at most: twice that fits, for the larger frames of Windows (G1194).
const LOW: usize = 1 << 20;
/// The least an evaluation starts with.
const START: usize = 4 << 20;
/// The bytes of a part.
const PART: usize = 16 << 20;
/// Most bytes of the parts of one evaluation, besides the one it starts in.
const MOST: usize = 16 * PART;
/// Most levels of one evaluation where its calls have a stack of a fixed size. A nested measure takes one level of the
/// evaluator, two to four of the plan by blocks. At 600, some shapes still filled the stack of a worker in Chromium.
const MAX_LEVELS: usize = 300;

/// Whether the calls have a stack of a fixed size, which nothing tells how much is left of.
#[cfg(not(test))]
pub(super) const fn fixed() -> bool {
    cfg!(target_family = "wasm")
}

#[cfg(test)]
thread_local! {
    static FIXED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) fn fixed() -> bool {
    FIXED.with(std::cell::Cell::get)
}

/// `f` as it runs where the calls have a stack of a fixed size.
#[cfg(test)]
pub(crate) fn with_fixed_calls<R>(f: impl FnOnce() -> R) -> R {
    FIXED.with(|x| x.set(true));
    let r = f();
    FIXED.with(|x| x.set(false));
    r
}

/// The sizes that hold: [`LOW`], [`PART`] and [`MOST`].
#[derive(Clone, Copy)]
struct Sizes {
    low: usize,
    part: usize,
    most: usize,
}

const SIZES: Sizes = Sizes {
    low: LOW,
    part: PART,
    most: MOST,
};

#[cfg(not(test))]
const fn sizes() -> Sizes {
    SIZES
}

#[cfg(test)]
thread_local! {
    static OTHER: std::cell::Cell<Sizes> = const { std::cell::Cell::new(SIZES) };
    static TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static UNWINDING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts a part taken now on this thread, and whether it is while a stopped question, or a panic, unwinds.
#[cfg(test)]
fn count_part() {
    TAKEN.with(|t| t.set(t.get() + 1));
    UNWINDING.with(|u| u.set(u.get() + usize::from(std::thread::panicking())));
}

/// `f`, and the parts taken on this thread meanwhile: all of them, and those taken while it unwound.
#[cfg(test)]
pub(super) fn parts_of<R>(f: impl FnOnce() -> R) -> (R, usize, usize) {
    TAKEN.with(|t| t.set(0));
    UNWINDING.with(|u| u.set(0));
    let r = f();
    (
        r,
        TAKEN.with(std::cell::Cell::get),
        UNWINDING.with(std::cell::Cell::get),
    )
}

#[cfg(test)]
fn sizes() -> Sizes {
    OTHER.with(std::cell::Cell::get)
}

/// Whether one more level goes on where it is: there is room, and nothing to count.
#[inline]
fn room() -> bool {
    !fixed() && stacker::remaining_stack().is_some_and(|left| left >= sizes().low)
}

/// Runs `f`, a command or what a page shows, with [`START`] bytes of stack at least.
pub(crate) fn ample<R>(f: impl FnOnce() -> R) -> R {
    // (a test of the ends of the parts begins in one of its own)
    #[cfg(test)]
    if sizes().part != PART {
        return f();
    }
    stacker::maybe_grow(START, PART, || bicraft_scan::pool::question(f))
}

impl Engine<'_, '_> {
    /// Runs `f`, one more level of an expression, where the stack has room for it.
    #[inline]
    pub(super) fn roomy<R, E: From<Fail>>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<R, E>,
    ) -> Result<R, E> {
        if room() {
            f(self)
        } else {
            another_part_in(self, |e| e, f)
        }
    }
}

/// [`Engine::roomy`] for `of`, which holds the engine: the plan by blocks, where it is translated and where it runs.
#[inline]
pub(super) fn roomy_in<'c, 'a: 'c, S, R, E: From<Fail>>(
    of: &mut S,
    engine: impl Fn(&mut S) -> &mut Engine<'c, 'a>,
    f: impl FnOnce(&mut S) -> Result<R, E>,
) -> Result<R, E> {
    if room() {
        f(of)
    } else {
        another_part_in(of, engine, f)
    }
}

#[cold]
#[inline(never)]
fn another_part_in<'c, 'a: 'c, S, R, E: From<Fail>>(
    of: &mut S,
    engine: impl Fn(&mut S) -> &mut Engine<'c, 'a>,
    f: impl FnOnce(&mut S) -> Result<R, E>,
) -> Result<R, E> {
    let own = engine(of);
    if own.stack_levels >= MAX_LEVELS && fixed() || own.stack_bytes >= sizes().most {
        return Err(Fail::Unsupported("measure references nest too deeply".into()).into());
    }
    let low = stacker::remaining_stack().is_none_or(|left| left < sizes().low);
    let (bytes, _held) = match low {
        true => {
            let (bytes, held) = own.stack_part()?;
            (bytes, Some(held))
        }
        false => (0, None),
    };
    own.stack_levels = own.stack_levels.saturating_add(1);
    own.stack_bytes = own.stack_bytes.saturating_add(bytes);
    #[cfg(test)]
    if low {
        count_part();
    }
    let r = if low {
        stacker::grow(bytes, || f(of))
    } else {
        f(of)
    };
    let own = engine(of);
    own.stack_levels = own.stack_levels.saturating_sub(1);
    own.stack_bytes = own.stack_bytes.saturating_sub(bytes);
    r
}

/// What the parts of the stack are called where their memory is refused.
const NESTED: &str = "the stack of measures nested deep";

/// Whether `why`, a refusal of memory, is that of the stack: it takes the same for fewer rows.
pub(super) fn is_of_the_stack(why: &str) -> bool {
    why.contains(NESTED)
}

impl Engine<'_, '_> {
    /// The memory of one more part of the stack: a whole one, or the largest there is room for. What the session keeps is let
    /// go of for the least one alone.
    fn stack_part(&mut self) -> Result<(usize, super::mem::Charge), Fail> {
        let (room, Sizes { low, part, .. }) = (self.mem.room(), sizes());
        // (one of [`LOW`] bytes would be at its end where it begins, and each level would take another)
        let least = low.saturating_mul(2).min(part);
        // (the largest is best, for each keeps [`LOW`] bytes that are not used; what is computed takes some of the room too)
        let bytes = std::iter::successors(Some(part), |bytes| Some(bytes / 2))
            .take_while(|bytes| *bytes >= least)
            .find(|bytes| room >= bytes.saturating_add(bytes / 4))
            .unwrap_or(least);
        Ok((bytes, self.charge_bytes(&|| NESTED.to_string(), bytes)?))
    }
}

/// Runs `f`, one more level of a walk over an expression that was translated, where the stack has room for it.
///
/// It is content with half of [`LOW`]: what runs between two looks of an evaluation may use the other half before it walks an
/// expression, and each walk of an evaluation that stays near the end of a part took one of its own, given back at once (G1196).
/// Between two looks of a walk there are the frames of one level.
#[inline]
pub(super) fn walk<R>(f: impl FnOnce() -> R) -> R {
    let low = sizes().low / 2;
    #[cfg(test)]
    if stacker::remaining_stack().is_none_or(|left| left < low) {
        count_part();
    }
    stacker::maybe_grow(low, sizes().part, f)
}

#[cfg(test)]
#[path = "preview_eval_stack_tests.rs"]
mod tests;
