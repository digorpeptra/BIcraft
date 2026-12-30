//! The stack an evaluation takes (G541): an expression is evaluated by functions that call one
//! another, a few of them for each of its levels and for each measure it reads, so measures nested a
//! thousand deep need more than a thread has (1 MiB for the main thread of a Windows program, 2 MiB
//! for a thread Rust starts).
//!
//! Role: cap dax-expression memory
//!
//! - An evaluation starts with [`START`] bytes at least ([`ample`]), so that everyday measures and
//!   the rows they iterate never look for more.
//! - Where less than twice [`LOW`] bytes are left ([`Engine::roomy`]), it goes on in another part of [`PART`] bytes,
//!   given back when that level returns. What it looks at on its way ([`walk`]) takes a part below [`LOW`] only: an
//!   evaluation near the end of its own, refused another, would have one made for each of its looks, thousands of
//!   times (G1196).
//! - Where the calls have a stack that no program can enlarge (WebAssembly: the browser's own, about 1 MB), the
//!   levels are counted instead, and past [`MAX_LEVELS`] the measure is refused (G962).
//! - An evaluation takes at most [`MAX_PARTS`] of them, counted in its memory; past that, or past
//!   the memory it may use, the measure is refused: no input overflows the stack.

use super::super::Fail;
use super::Engine;

/// The stack left under which an evaluation goes on in another part. What runs between two looks at
/// it fits: the frames of one level, and the walks over one expression, which have limits of their
/// own (`MAX_EXPR_DEPTH`). On Linux the measures of the tests, as deep as the parser takes, use 116 KiB of it, and reading the
/// text of one takes 404 KiB at most: twice that fits, for the larger frames of Windows (G1194).
const LOW: usize = 1 << 20;
/// The least an evaluation starts with.
const START: usize = 4 << 20;
/// The bytes of a part.
const PART: usize = 16 << 20;
/// Most parts of one evaluation, besides the one it starts in.
const MAX_PARTS: usize = 16;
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

/// The sizes that hold: [`LOW`], [`PART`] and [`MAX_PARTS`].
#[derive(Clone, Copy)]
struct Sizes {
    low: usize,
    part: usize,
    parts: usize,
}

const SIZES: Sizes = Sizes {
    low: LOW,
    part: PART,
    parts: MAX_PARTS,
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

/// Whether the stack has room for one more level of an evaluation, and for what the level looks at besides.
#[inline]
fn has_room() -> bool {
    stacker::remaining_stack().is_some_and(|left| left >= sizes().low * 2)
}

/// Whether one more level goes on where it is: there is room, and nothing to count.
#[inline]
fn room() -> bool {
    !fixed() && has_room()
}

/// Runs `f`, a command or what a page shows, with [`START`] bytes of stack at least.
pub(crate) fn ample<R>(f: impl FnOnce() -> R) -> R {
    // (a test of the ends of the parts begins in one of its own)
    #[cfg(test)]
    if sizes().part != PART {
        return f();
    }
    stacker::maybe_grow(START, PART, f)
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
    if own.stack_parts >= if fixed() { MAX_LEVELS } else { sizes().parts } {
        return Err(Fail::Unsupported("measure references nest too deeply".into()).into());
    }
    let low = !has_room();
    let _held = match low {
        true => Some(own.charge_bytes(&|| "measures nested deep".to_string(), sizes().part)?),
        false => None,
    };
    own.stack_parts = own.stack_parts.saturating_add(1);
    #[cfg(test)]
    if low {
        count_part();
    }
    let r = if low {
        stacker::grow(sizes().part, || f(of))
    } else {
        f(of)
    };
    let own = engine(of);
    own.stack_parts = own.stack_parts.saturating_sub(1);
    r
}

/// Runs `f`, one more level of a walk over an expression that was translated, where the stack has room for it.
#[inline]
pub(super) fn walk<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(test)]
    if stacker::remaining_stack().is_none_or(|left| left < sizes().low) {
        count_part();
    }
    stacker::maybe_grow(sizes().low, sizes().part, f)
}

#[cfg(test)]
#[path = "preview_eval_stack_tests.rs"]
mod tests;
