//! Makes a script smaller without changing what it does: local names become one or two letters,
//! and comments, line ends and the spaces nothing needs go. The names a script shares with the
//! page (its own global ones, and those it uses without declaring them) stay, as do property
//! names, every name a direct `eval` or a `with` could reach, and the comments that state a
//! licence. No code is dropped or rewritten.
//!
//! Role: compress source-code

use swc_atoms::Atom;
use swc_common::comments::{Comment, CommentKind, SingleThreadedComments};
use swc_common::sync::Lrc;
use swc_common::{Mark, SourceMap};
use swc_ecma_ast::{EsReserved, Id, Program, Script};
use swc_ecma_transforms_base::fixer::fixer;
use swc_ecma_transforms_base::hygiene::Config;
use swc_ecma_transforms_base::rename::{Renamer, renamer};
use swc_ecma_transforms_base::resolver;

use crate::srcmap::{Piece, Sources, line_ends};

/// `script`, read with its `comments`, written small.
pub(crate) fn minify(
    cm: &Lrc<SourceMap>,
    script: Script,
    comments: SingleThreadedComments,
    sources: Option<&Sources>,
) -> Result<Piece, String> {
    let unresolved = Mark::new();
    let top_level = Mark::new();
    let config = Config {
        top_level_mark: top_level,
        ..Config::default()
    };
    let program = Program::Script(script)
        .apply(resolver(unresolved, top_level, false))
        .apply(renamer(config, ShortNames { top_level }))
        .apply(fixer(None));
    let mut piece = crate::emit(cm, &program, true, sources)?;
    under(&mut piece, &licences(comments));
    Ok(piece)
}

/// Puts `licences` ([`licences`]) above the script.
pub(crate) fn under(piece: &mut Piece, licences: &str) {
    if licences.is_empty() {
        return;
    }
    let lines = line_ends(licences);
    for p in &mut piece.points {
        p.line = p.line.saturating_add(lines);
    }
    piece.text.insert_str(0, licences);
}

/// The comments that state a licence, each once, in their order, one per line.
pub(crate) fn licences(comments: SingleThreadedComments) -> String {
    let (leading, trailing) = comments.take_all();
    let mut all: Vec<Comment> = Vec::new();
    for map in [leading, trailing] {
        all.extend(map.borrow().values().flatten().cloned());
    }
    all.sort_by_key(|c| c.span.lo);
    let mut out = String::new();
    let mut seen: Vec<Atom> = Vec::new();
    for c in all {
        if !crate::states_licence(&c.text) || seen.contains(&c.text) {
            continue;
        }
        match c.kind {
            CommentKind::Block => out.push_str(&format!("/*{}*/\n", c.text)),
            CommentKind::Line => out.push_str(&format!("//{}\n", c.text)),
        }
        seen.push(c.text);
    }
    out
}

/// Gives each local name a short one.
struct ShortNames {
    /// The mark of the script's own global names: other scripts of the page use them.
    top_level: Mark,
}

impl Renamer for ShortNames {
    type Target = Atom;

    const RESET_N: bool = false;
    const MANGLE: bool = true;

    fn new_name_for(&self, _: &Id, n: &mut usize) -> Atom {
        loop {
            let name = Atom::from(short_name(*n));
            *n = n.saturating_add(1);
            if !name.is_reserved_in_any() {
                return name;
            }
        }
    }

    fn preserve_name(&self, name: &Id) -> bool {
        name.1.outer() == self.top_level
    }
}

/// The `n`th name: `a`, `b`, … `$`, `aa`, `ba`, …
fn short_name(n: usize) -> String {
    const FIRST: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_$";
    const NEXT: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_$0123456789";
    let digit = |set: &[u8], i: usize| char::from(set.get(i).copied().unwrap_or(b'_'));
    let mut name = String::new();
    name.push(digit(FIRST, n % FIRST.len()));
    let mut left = n / FIRST.len();
    while left > 0 {
        left -= 1;
        name.push(digit(NEXT, left % NEXT.len()));
        left /= NEXT.len();
    }
    name
}
