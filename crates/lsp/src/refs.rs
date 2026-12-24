//! Where a table, column or measure is used across a project: every reference in the DAX of the
//! model's TMDL files (the saved files with the open buffers in place) and of the project's open
//! `.dax` files, resolved as `model.usage` and the engine's renames resolve them (the DAX
//! rename's reference finder over each expression, with its home table and row context), each
//! placed at its file's line and UTF-16 columns.
//! Role: find measure column table dax-expression (cli)

use std::path::Path;

use bicraft_dax::Span;
use bicraft_dax::ast::{Define, Expr, Query};
use bicraft_dax::deps::ObjectRef;
use bicraft_dax::query_tables::QueryTables;
use bicraft_dax::rename::{Renamer, Site};
use bicraft_model::SemanticModel;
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
    /// The table a `DEFINE TABLE` gives it to.
    defines: Option<String>,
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

#[cfg(test)]
fn dax_pieces(text: &str) -> Vec<Piece> {
    pieces_of(text, parsed(text).as_ref())
}

/// The query a `.dax` file holds, when it holds one that parses.
fn parsed(text: &str) -> Option<Query> {
    is_query(text).then(|| bicraft_dax::parse_query(text).0).flatten()
}

/// The query's table whose rows the `ORDER BY` of `e` reads: that of the innermost call that keeps
/// its columns.
fn own_rows<'q>(q: &Query, e: &'q Expr) -> Option<&'q str> {
    let mut e = e;
    loop {
        match e {
            Expr::Name { name, .. } => {
                let own =
                    |d: &Define| matches!(d, Define::Table { .. }) && d.name().eq_ignore_ascii_case(name);
                return q.defines.iter().any(own).then_some(name.as_str());
            }
            Expr::Call { name, args, .. } => {
                let at = match name.to_ascii_uppercase().as_str() {
                    "FILTER" | "CALCULATETABLE" | "ADDCOLUMNS" | "VALUES" | "DISTINCT" => 0,
                    "TOPN" => 1,
                    _ => return None,
                };
                e = args.get(at)?.as_ref()?;
            }
            _ => return None,
        }
    }
}

/// What naming `target` (an object of `model`, whose references `renamer` finds) `new_name` writes in
/// a `.dax` file: the bytes of each reference with its new text. The columns of the query's own tables
/// that take their name from `target` follow it ([`QueryTables`]).
pub fn dax_file_edits(
    model: &SemanticModel,
    renamer: &Renamer,
    text: &str,
    target: &ObjectRef,
    new_name: &str,
) -> Vec<(Span, String)> {
    let query = parsed(text);
    let tables = query.as_ref().and_then(|q| QueryTables::of(q, text, model));
    let own = tables.as_ref().map(|t| (t, Renamer::new(t.model())));
    let mut out = Vec::new();
    for piece in pieces_of(text, query.as_ref()) {
        let Some(sub) = text.get(piece.span.start..piece.span.end) else {
            continue;
        };
        let hides = |t: &QueryTables| piece.defines.as_deref().is_some_and(|d| t.hides(d));
        let (renamer, targets) = match &own {
            Some((t, own)) if !hides(t) => (own, t.named_by(target)),
            _ => (renamer, vec![target.clone()]),
        };
        for t in &targets {
            let edits = renamer.edits(sub, piece.site(), t, new_name).map(|e| e.0);
            out.extend(edits.unwrap_or_default().into_iter().map(|(s, new)| {
                let at = |b: usize| piece.span.start.saturating_add(b);
                let span = Span {
                    start: at(s.start),
                    end: at(s.end),
                };
                (span, new)
            }));
        }
    }
    if let Some((t, _)) = &own {
        out.extend(t.shape_edits(target, new_name));
    }
    out.sort_by_key(|(s, _)| (s.start, s.end));
    out.dedup_by_key(|(s, _)| (s.start, s.end));
    out
}

/// The pieces of a `.dax` file (`query`: the one it holds) that are DAX expressions: the whole text of
/// an expression file; a query's `DEFINE` items (a function with its parameters) and `EVALUATE`
/// statements.
fn pieces_of(text: &str, query: Option<&Query>) -> Vec<Piece> {
    let piece = |span, home, row_context| Piece {
        span,
        home,
        row_context,
        udf: false,
        defines: None,
    };
    if !is_query(text) {
        let whole = Span {
            start: 0,
            end: text.len(),
        };
        return vec![piece(whole, None, false)];
    }
    let Some(q) = query else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // `[Name]` in a calculation of a table with a visual shape is a column of that table, never a
    // model object
    let shaped = |table: &str| {
        q.defines.iter().any(
            |d| matches!(d, Define::Table { name, shape: Some(_), .. } if name.eq_ignore_ascii_case(table)),
        )
    };
    for d in &q.defines {
        match d {
            Define::Column { table, .. } if shaped(table) => {}
            Define::Measure { table, expr_span, .. } => {
                out.push(piece(*expr_span, Some(table.clone()), false));
            }
            Define::Column { table, expr_span, .. } => {
                out.push(piece(*expr_span, Some(table.clone()), true));
            }
            Define::Var { expr_span, .. } => out.push(piece(*expr_span, None, false)),
            Define::Table { name, expr_span, .. } => out.push(Piece {
                defines: Some(name.clone()),
                ..piece(*expr_span, None, false)
            }),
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
        let rows = own_rows(q, &s.expr);
        let key = |span| piece(span, rows.map(str::to_string), rows.is_some());
        out.extend(s.order_by.iter().map(|k| key(k.expr_span)));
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
        for (s, _) in dax_file_edits(model, &renamer, text, target, name_of(target)) {
            out.push(Found {
                uri: uri.clone(),
                start: position::position(text, s.start),
                end: position::position(text, s.end),
            });
        }
    }
    if declaration && let Some((uri, start, end)) = declared(project, target) {
        out.push(Found { uri, start, end });
    }
    out.sort_by(|a, b| (&a.uri, a.start).cmp(&(&b.uri, b.start)));
    out.dedup_by(|a, b| a.uri == b.uri && a.start == b.start);
    out
}

fn name_of(target: &ObjectRef) -> &str {
    match target {
        ObjectRef::Table { name } | ObjectRef::Column { name, .. } | ObjectRef::Measure { name, .. } => name,
        ObjectRef::RowFilter { table, .. } => table,
    }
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

#[cfg(test)]
mod tests {
    use super::{dax_file_edits, dax_pieces};
    use bicraft_dax::deps::ObjectRef;
    use bicraft_dax::rename::Renamer;
    use bicraft_model::{Column, SemanticModel, Table};

    /// `text` once `target` of a table `Sales` (`Year`, `Amount`) is named `new`.
    fn renamed(text: &str, target: &ObjectRef, new: &str) -> String {
        let column = |name: &str| Column {
            name: name.into(),
            ..Column::default()
        };
        let model = SemanticModel {
            tables: vec![Table {
                name: "Sales".into(),
                columns: vec![column("Year"), column("Amount")],
                ..Table::default()
            }],
            ..SemanticModel::default()
        };
        let mut out = text.to_string();
        for (s, to) in dax_file_edits(&model, &Renamer::new(&model), text, target, new)
            .iter()
            .rev()
        {
            out.replace_range(s.start..s.end, to);
        }
        out
    }

    fn column(name: &str) -> ObjectRef {
        ObjectRef::Column {
            table: "Sales".into(),
            name: name.into(),
        }
    }

    /// The columns of a query's tables follow the model column they take their name from: through
    /// another table of the query, in a visual shape's clause and in its calculations (G347).
    #[test]
    fn a_renamed_column_is_followed_into_the_querys_tables() {
        let q = "DEFINE TABLE V = SUMMARIZECOLUMNS(ROLLUPADDISSUBTOTAL(Sales[Year], \"YT\"), \"Amount\", \
                 SUM(Sales[Amount])) WITH VISUAL SHAPE AXIS ROWS GROUP [Year] TOTAL [YT] ORDER BY [Year] DESC \
                 COLUMN V[r] = IF([Year] > 1, RUNNINGSUM([Amount])) \
                 TABLE W = FILTER(V, [Year] > 2000) COLUMN W[y] = [Year] \
                 TABLE X = SELECTCOLUMNS(W, [Year], \"n\", W[Amount]) \
                 EVALUATE ADDCOLUMNS(W, \"x\", 'W'[Year] + [Year] + MAX(X[Year])) ORDER BY [Year], W[r], [Amount]";
        assert_eq!(
            renamed(q, &column("Year"), "An né"),
            q.replace("[Year]", "[An né]")
        );
        // `"Amount"` is the query's own name
        assert_eq!(
            renamed(q, &column("Amount"), "Montant"),
            q.replace("Sales[Amount]", "Sales[Montant]")
        );
        let q = "DEFINE TABLE T = SELECTCOLUMNS(Sales, \"Year\", Sales[Year] + 1) \
                 EVALUATE FILTER(T, [Year] > T[Year]) ORDER BY [Year]";
        assert_eq!(
            renamed(q, &column("Year"), "An"),
            q.replace("Sales[Year]", "Sales[An]")
        );
    }

    /// A query's table named like a model table is another table once it is defined.
    #[test]
    fn a_table_the_query_hides_is_renamed_before_it_only() {
        let q = "DEFINE TABLE Sales = TOPN(3, Sales) EVALUATE FILTER(Sales, Sales[Year] > 1)";
        let sales = ObjectRef::Table { name: "Sales".into() };
        assert_eq!(
            renamed(q, &sales, "Ventes"),
            q.replace("TOPN(3, Sales)", "TOPN(3, Ventes)")
        );
    }

    /// `[Total]` in a visual calculation is the shaped table's column, not the measure `[Total]`:
    /// finding or renaming the measure leaves it alone.
    #[test]
    fn a_visual_calculation_refers_to_no_model_object() {
        let pieces = |shape: &str| -> Vec<String> {
            let q = format!("DEFINE TABLE V = X {shape} COLUMN V[r] = RUNNINGSUM([Total]) EVALUATE V");
            dax_pieces(&q)
                .iter()
                .map(|p| q[p.span.start..p.span.end].to_string())
                .collect()
        };
        assert_eq!(pieces(""), ["X", "RUNNINGSUM([Total])", "V"]);
        assert_eq!(
            pieces("WITH VISUAL SHAPE AXIS ROWS GROUP [a] ORDER BY [a]"),
            ["X", "V"]
        );
    }
}
