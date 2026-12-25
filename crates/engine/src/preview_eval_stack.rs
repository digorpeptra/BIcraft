//! The stack an evaluation takes (G541): an expression is evaluated by functions that call one
//! another, a few of them for each of its levels and for each measure it reads, so measures nested a
//! thousand deep need more than a thread has (1 MiB for the main thread of a Windows program, 2 MiB
//! for a thread Rust starts).
//!
//! Role: cap dax-expression memory
//!
//! - An evaluation starts with [`START`] bytes at least ([`ample`]), so that everyday measures and
//!   the rows they iterate never look for more.
//! - Where [`LOW`] bytes are left ([`Engine::roomy`]), it goes on in another part of [`PART`] bytes,
//!   given back when that level returns.
//! - An evaluation takes at most [`MAX_PARTS`] of them, counted in its memory; past that, or past
//!   the memory it may use, the measure is refused: no input overflows the stack.

use super::super::Fail;
use super::Engine;

/// The stack left under which an evaluation goes on in another part. What runs between two looks at
/// it fits: the frames of one level, and the walks over one expression, which have limits of their
/// own (`MAX_EXPR_DEPTH`).
const LOW: usize = 512 << 10;
/// The least an evaluation starts with.
const START: usize = 4 << 20;
/// The bytes of a part.
const PART: usize = 16 << 20;
/// Most parts of one evaluation, besides the one it starts in.
const MAX_PARTS: usize = 16;

/// Runs `f`, a command or what a page shows, with [`START`] bytes of stack at least.
pub(crate) fn ample<R>(f: impl FnOnce() -> R) -> R {
    stacker::maybe_grow(START, PART, f)
}

impl Engine<'_, '_> {
    /// Runs `f`, one more level of an expression, where the stack has room for it.
    #[inline]
    pub(super) fn roomy<R, E: From<Fail>>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<R, E>,
    ) -> Result<R, E> {
        match stacker::remaining_stack() {
            Some(left) if left >= LOW => f(self),
            _ => self.in_another_part(f),
        }
    }

    #[cold]
    #[inline(never)]
    fn in_another_part<R, E: From<Fail>>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<R, E>,
    ) -> Result<R, E> {
        if self.stack_parts >= MAX_PARTS {
            return Err(Fail::Unsupported("measure references nest too deeply".into()).into());
        }
        let _held = self.charge_bytes(&|| "measures nested deep".to_string(), PART)?;
        self.stack_parts = self.stack_parts.saturating_add(1);
        let r = stacker::grow(PART, || f(self));
        self.stack_parts = self.stack_parts.saturating_sub(1);
        r
    }
}
