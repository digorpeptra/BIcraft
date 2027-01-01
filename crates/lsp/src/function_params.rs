//! The parameters of the user-defined functions a document declares, the model's in TMDL and a
//! query's `DEFINE FUNCTION`: where the one under the cursor is declared and used, and the edit
//! that renames it, with its `@param` line in the comment above the function. A parameter is known
//! in its own function alone, so every place is in that document. The rename and its refusals are
//! the engine's (`function.rename_parameter`).
//! Role: rename dax-expression (cli)

use bicraft_dax::ast::Define;
use bicraft_dax::{Span, TokenKind, parse_query, tokenize, udf_names};
use bicraft_daxlang as dax;
use bicraft_model::SemanticModel;
use serde_json::{Value, json};

use crate::embedded::{self, Embedded};
use crate::features::{Doc, Lang};
use crate::position::{self, Pos, range};
use crate::refs::Found;

/// Where a function's definition, `( parameters ) => body`, stands in its document.
enum Place {
    /// In a TMDL file.
    Tmdl(Embedded),
    /// In a query, from this byte.
    Query(usize),
}

/// A parameter of a function `doc` declares.
pub struct Parameter<'d> {
    text: &'d str,
    place: Place,
    definition: String,
    name: String,
    /// The declaration, then the uses, in the definition.
    spans: Vec<Span>,
    /// The 0-based line that declares the function.
    line: usize,
}

/// The parameter the cursor names in `doc`: at its declaration or at one of its uses.
pub fn parameter_at<'d>(doc: &Doc<'d>, pos: Pos) -> Option<Parameter<'d>> {
    match doc.lang {
        Lang::Dax => in_query(doc.text, position::offset(doc.text, pos)),
        Lang::Tmdl => embedded::find(doc.text, doc.file.unwrap_or("functions.tmdl"))
            .into_iter()
            .filter(|e| e.udf)
            .find_map(|e| {
                let at = e.offset_at(doc.text, pos)?;
                let line = e.line.saturating_sub(1);
                named(doc.text, e.text.clone(), at, line, Place::Tmdl(e))
            }),
        _ => None,
    }
}

fn in_query(text: &str, at: usize) -> Option<Parameter<'_>> {
    let (parsed, _) = parse_query(text);
    parsed?.defines.iter().find_map(|d| {
        let Define::Function {
            name_span,
            body_span,
            span,
            ..
        } = d
        else {
            return None;
        };
        if at < name_span.end || at > body_span.end {
            return None;
        }
        let head = text.get(name_span.end..body_span.end)?;
        let equals = tokenize(head)
            .into_iter()
            .find(|t| matches!(t.kind, TokenKind::Op("=")))?;
        let from = name_span.end.checked_add(equals.span.end)?;
        let definition = text.get(from..body_span.end)?.to_string();
        let line = position::position(text, span.start).line;
        named(text, definition, at.checked_sub(from)?, line, Place::Query(from))
    })
}

/// The parameter named at byte `at` of `definition`: the cursor in the name or just after it.
fn named(text: &str, definition: String, at: usize, line: usize, place: Place) -> Option<Parameter<'_>> {
    let touches = |s: &Span| s.start <= at && at <= s.end;
    let word = tokenize(&definition)
        .into_iter()
        .filter(|t| touches(&t.span))
        .find_map(|t| match t.kind {
            TokenKind::Ident(w) => Some(w),
            _ => None,
        })?;
    // the model says nothing of where a parameter stands: only what a new name would hide
    let spans = udf_names::parameter_spans(&definition, &word, None).ok()?;
    spans.iter().any(touches).then_some(Parameter {
        text,
        place,
        definition,
        name: word,
        spans,
        line,
    })
}

impl Parameter<'_> {
    fn found(&self, uri: &str, s: Span) -> Found {
        let at = |b: usize| match &self.place {
            Place::Tmdl(e) => e.file_pos(self.text, b),
            Place::Query(from) => position::position(self.text, from.saturating_add(b)),
        };
        Found {
            uri: uri.to_string(),
            start: at(s.start),
            end: at(s.end),
        }
    }

    /// Its declaration, in the document `uri`.
    pub fn declaration(&self, uri: &str) -> Option<Found> {
        self.spans.first().map(|s| self.found(uri, *s))
    }

    /// Its uses, after its declaration when `declaration` asks.
    pub fn references(&self, uri: &str, declaration: bool) -> Vec<Found> {
        self.spans
            .iter()
            .skip(usize::from(!declaration))
            .map(|s| self.found(uri, *s))
            .collect()
    }

    /// The edit of the document `uri` that names it `new_name`; why that name cannot be its.
    pub fn rename(&self, uri: &str, new_name: &str, model: Option<&SemanticModel>) -> Result<Value, String> {
        udf_names::rename_parameter(&self.definition, &self.name, new_name, model)?;
        let mut edits = self.comment_edits(new_name);
        edits.extend(
            self.references(uri, true)
                .iter()
                .map(|f| json!({"range": range(f.start, f.end), "newText": new_name})),
        );
        Ok(json!({"changes": {uri: edits}}))
    }

    /// The `@param` lines of the comment above the function that name it.
    fn comment_edits(&self, new_name: &str) -> Vec<Value> {
        (0..self.line)
            .rev()
            .map_while(|line| {
                let whole = position::line_text(self.text, line).trim_end_matches('\r');
                let said = whole.trim_start().strip_prefix("///")?;
                Some((line, whole, said))
            })
            .filter_map(|(line, whole, said)| {
                let new = dax::rename_doc_param(said, &self.name, new_name)?;
                let from = position::position(whole, whole.len().saturating_sub(said.len()));
                let to = position::position(whole, whole.len());
                Some(json!({
                    "range": range(Pos { line, ..from }, Pos { line, ..to }),
                    "newText": new,
                }))
            })
            .collect()
    }
}
