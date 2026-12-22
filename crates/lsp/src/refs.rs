//! Where a table, column or measure is used across a project: every reference in the DAX of the
//! model's TMDL files (the saved files with the open buffers in place) and of the project's open
//! `.dax` files, resolved as `model.usage` and the engine's renames resolve them (the DAX
//! rename's reference finder over each expression, with its home table and row context), each
//! placed at its file's line and UTF-16 columns.
//! Role: find measure column table dax-expression (cli)

use std::path::Path;

use bicraft_dax::Span;
use bicraft_dax::ast::Define;
use bicraft_dax::deps::ObjectRef;
use bicraft_dax::rename::{Renamer, Site};
use serde_json::{Value, json};

use crate::embedded::{self, Code};
use crate::features::is_query;
use crate::position::{self, Pos, range};
use crate::project::{Kind, Project};
use crate::server::path_uri;

/// One reference: the file's URI and the bytes it covers in that file's text.
pub struct Found {
    pub uri: String,
    pub start: Pos,
    pub end: Pos,
}

impl Found {
    pub fn location(&self) -> Value {
        json!({"uri": self.uri, "range": range(self.start, self.end)})
    }
}

/// One DAX expression of a `.dax` file and where it is evaluated (a [`Site`]).
pub struct Piece {
    pub span: Span,
    pub home: Option<String>,
    pub row_context: bool,
    /// A `DEFINE FUNCTION`'s `(params) => body`.
    pub udf: bool,
}

impl Piece {
    pub fn site(&self) -> Site<'_> {
        Site {
            home: self.home.as_deref(),
            row_context: self.row_context,
            udf: self.udf,
        }
    }
}

/// The byte after the `=` that follows `from`, past white space and comments.
fn after_equals(text: &str, from: usize) -> Option<usize> {
    let mut rest = text.get(from..)?;
    loop {
        rest = rest.trim_start();
        if rest.starts_with("//") || rest.starts_with("--") {
            rest = rest.split_once('\n')?.1;
        } else if let Some(comment) = rest.strip_prefix("/*") {
            rest = comment.split_once("*/")?.1;
        } else {
            return rest.strip_prefix('=').map(|r| text.len().saturating_sub(r.len()));
        }
    }
}

/// The pieces of a `.dax` file that are DAX expressions: the whole text of an expression file; a
/// query's `DEFINE` items (a function with its parameters) and `EVALUATE` statements.
pub fn dax_pieces(text: &str) -> Vec<Piece> {
    let piece = |span, home, row_context| Piece {
        span,
        home,
        row_context,
        udf: false,
    };
    if !is_query(text) {
        let whole = Span {
            start: 0,
            end: text.len(),
        };
        return vec![piece(whole, None, false)];
    }
    let (Some(q), _) = bicraft_dax::parse_query(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for d in &q.defines {
        match d {
            Define::Measure { table, expr_span, .. } => {
                out.push(piece(*expr_span, Some(table.clone()), false));
            }
            Define::Column { table, expr_span, .. } => {
                out.push(piece(*expr_span, Some(table.clone()), true));
            }
            Define::Var { expr_span, .. } | Define::Table { expr_span, .. } => {
                out.push(piece(*expr_span, None, false));
            }
            // a function's parameters are only known to its whole definition
            Define::Function {
                name_span, body_span, ..
            } => {
                if let Some(start) = after_equals(text, name_span.end) {
                    let span = Span {
                        start,
                        end: body_span.end,
                    };
                    out.push(Piece {
                        udf: true,
                        ..piece(span, None, false)
                    });
                }
            }
        }
    }
    for s in &q.statements {
        out.push(piece(s.expr_span, None, false));
        out.extend(s.order_by.iter().map(|k| piece(k.expr_span, None, false)));
    }
    out
}

/// Every reference to `target` in the project's DAX: its TMDL files and `open`, the project's
/// open `.dax` files (URI, text); with `declaration`, its declaration too. In order of file and
/// position.
pub fn references(
    project: &Project,
    target: &ObjectRef,
    open: &[(String, String)],
    declaration: bool,
) -> Vec<Found> {
    let mut out = Vec::new();
    let Some(model) = project.session.model.as_ref() else {
        return out;
    };
    let renamer = Renamer::new(model);
    if let Some(def) = project.definition() {
        for (file, text) in &project.docs {
            let uri = file_uri(def, file);
            for e in embedded::find(text, file) {
                if e.code != Code::Dax {
                    continue;
                }
                for s in renamer.spans(&e.text, e.site(), target).unwrap_or_default() {
                    out.push(Found {
                        uri: uri.clone(),
                        start: e.file_pos(text, s.start),
                        end: e.file_pos(text, s.end),
                    });
                }
            }
        }
    }
    for (uri, text) in open {
        for piece in dax_pieces(text) {
            let Some(sub) = text.get(piece.span.start..piece.span.end) else {
                continue;
            };
            for s in renamer.spans(sub, piece.site(), target).unwrap_or_default() {
                let at = |b: usize| position::position(text, piece.span.start.saturating_add(b));
                out.push(Found {
                    uri: uri.clone(),
                    start: at(s.start),
                    end: at(s.end),
                });
            }
        }
    }
    if declaration && let Some((uri, start, end)) = declared(project, target) {
        out.push(Found { uri, start, end });
    }
    out.sort_by(|a, b| (&a.uri, a.start).cmp(&(&b.uri, b.start)));
    out.dedup_by(|a, b| a.uri == b.uri && a.start == b.start);
    out
}

/// The URI of a file of the `definition/` folder (`/` separators).
pub fn file_uri(definition: &Path, file: &str) -> String {
    path_uri(&definition.join(file.replace('/', std::path::MAIN_SEPARATOR_STR)))
}

/// Where `target` is declared: its file's URI and its declaration line's text.
fn declared(project: &Project, target: &ObjectRef) -> Option<(String, Pos, Pos)> {
    let place = match target {
        ObjectRef::Table { name } => project.find(Kind::Table, None, name),
        ObjectRef::Column { table, name } => project.find(Kind::Column, Some(table), name),
        ObjectRef::Measure { table, name } => project.find(Kind::Measure, Some(table), name),
        ObjectRef::RowFilter { .. } => None,
    }?;
    let line = place.line.saturating_sub(1);
    Some((
        path_uri(&project.place_path(place)?),
        Pos {
            line,
            character: place.start,
        },
        Pos {
            line,
            character: place.end,
        },
    ))
}
