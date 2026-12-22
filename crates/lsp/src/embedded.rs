//! The expressions a TMDL file embeds, found where its text holds them: the DAX of measures,
//! calculated columns, calculated tables' partitions, row filters, calculation items, format
//! string, detail rows and KPI expressions and user-defined functions, and the M of shared
//! expressions and of M partitions' `source`. Each keeps the expression as the TMDL reader reads
//! it (the indentation the file adds stripped, a ``` fence's lines taken as they are) with, per
//! line, the file line and byte it starts at, so an offset in the expression maps back to a place
//! in the file and a place in the file to an offset in the expression.
//! Role: find dax-expression m-expression tmdl (cli)

use crate::position::{self, Pos};

/// The fence of a TMDL expression written as it is.
const FENCE: &str = "```";

/// The language of an embedded expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    Dax,
    M,
}

/// One expression of a TMDL file.
#[derive(Debug, Clone)]
pub struct Embedded {
    pub code: Code,
    /// The expression as the TMDL reader reads it.
    pub text: String,
    /// The table it belongs to (the table a row filter filters); `None` at the file's top level.
    pub table: Option<String>,
    /// Evaluated in a row context of its table (calculated columns, row filters).
    pub row_context: bool,
    /// A user-defined function, `(params) => body`.
    pub udf: bool,
    /// The 1-based line of the entry that holds it.
    pub line: usize,
    /// For each line of `text`: the file's 0-based line and the byte of that line it starts at.
    lines: Vec<(usize, usize)>,
}

/// The kinds of property whose expression is DAX, evaluated over the table that holds them.
const DAX_PROPERTIES: &[&str] = &[
    "formatstringdefinition",
    "detailrowsdefinition",
    "defaultdetailrowsdefinition",
    "multipleoremptyselectionexpression",
    "noselectionexpression",
    "targetexpression",
    "statusexpression",
    "trendexpression",
];

/// The entry that holds another: its kind and value.
struct Parent {
    kind: String,
    value: Option<String>,
}

/// Where the expression of an entry is written, given its entry's line and expression.
fn line_map(file: &str, entry_line: usize, expr: &str) -> Option<Vec<(usize, usize)>> {
    let first = expr.split('\n').next().unwrap_or("");
    let decl_index = entry_line.checked_sub(1)?;
    let decl = position::line_text(file, decl_index).trim_end();
    let fenced_next = decl
        .strip_suffix(FENCE)
        .is_some_and(|d| d.trim_end().ends_with('='));
    // the expression starts on the entry's line, after its `=`
    let on_decl = !first.is_empty() && !decl.ends_with('=') && !fenced_next;
    let mut out = Vec::new();
    let mut next = decl_index;
    for (k, l) in expr.split('\n').enumerate() {
        if k == 0 && on_decl {
            let body = decl
                .strip_suffix(FENCE)
                .filter(|d| d.ends_with(first))
                .unwrap_or(decl);
            let col = body.len().checked_sub(first.len())?;
            if !body.get(col..).is_some_and(|s| s.starts_with(first)) {
                return None;
            }
            out.push((decl_index, col));
            continue;
        }
        next = next.checked_add(1)?;
        let file_line = position::line_text(file, next);
        let col = if l.is_empty() {
            0
        } else {
            let lead = file_line.len().saturating_sub(file_line.trim_start().len());
            (0..=lead)
                .find(|&c| file_line.get(c..).is_some_and(|s| s.starts_with(l)))
                .or_else(|| {
                    // a byte-order mark before the first line's text
                    file_line
                        .strip_prefix('\u{feff}')
                        .filter(|s| s.starts_with(l))
                        .map(|_| '\u{feff}'.len_utf8())
                })?
        };
        out.push((next, col));
    }
    Some(out)
}

/// The expressions of a TMDL file; none when it does not parse.
pub fn find(file: &str, name: &str) -> Vec<Embedded> {
    let Ok(doc) = bicraft_tmdl::parse(name, file) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // (node, its table, the entry that holds it), depth first
    let mut stack: Vec<(usize, Option<String>, Option<Parent>)> =
        doc.roots.iter().rev().map(|&r| (r, None, None)).collect();
    while let Some((id, table, parent)) = stack.pop() {
        let Some(n) = doc.node(id) else { continue };
        if n.is_ref {
            continue;
        }
        let table_here = if n.kind == "table" {
            n.name.clone()
        } else {
            table.clone()
        };
        for &c in n.children.iter().rev() {
            let parent = Parent {
                kind: n.kind.clone(),
                value: n.value.clone(),
            };
            stack.push((c, table_here.clone(), Some(parent)));
        }
        if n.value_kind != bicraft_tmdl::ValueKind::Expression {
            continue;
        }
        let Some(expr) = n.value.as_deref().filter(|v| !v.is_empty()) else {
            continue;
        };
        let parent_kind = parent.as_ref().map(|p| p.kind.as_str());
        let parent_value = parent.as_ref().and_then(|p| p.value.as_deref());
        let (code, owner_table, row_context) = match n.kind.as_str() {
            "measure" | "calculationitem" => (Code::Dax, table.clone(), false),
            "column" => (Code::Dax, table.clone(), true),
            "tablepermission" => (Code::Dax, n.name.clone(), true),
            "function" => (Code::Dax, None, false),
            "expression"
                if n.name.is_some() && doc.prop(n, "kind").is_none_or(|k| k.eq_ignore_ascii_case("m")) =>
            {
                (Code::M, None, false)
            }
            "source" if parent_kind == Some("partition") => {
                match parent_value.map(str::to_ascii_lowercase).as_deref() {
                    Some("m") => (Code::M, table.clone(), false),
                    Some("calculated") => (Code::Dax, None, false),
                    _ => continue,
                }
            }
            k if DAX_PROPERTIES.contains(&k) => (Code::Dax, table.clone(), false),
            _ => continue,
        };
        let Some(lines) = line_map(file, n.line, expr) else {
            continue;
        };
        out.push(Embedded {
            code,
            text: expr.to_string(),
            table: owner_table,
            row_context,
            udf: n.kind == "function",
            line: n.line,
            lines,
        });
    }
    out.sort_by_key(|e| e.line);
    out
}

impl Embedded {
    /// Where its DAX is evaluated, for resolving the names it uses.
    pub fn site(&self) -> bicraft_dax::rename::Site<'_> {
        bicraft_dax::rename::Site {
            home: self.table.as_deref(),
            row_context: self.row_context,
            udf: self.udf,
        }
    }

    /// The file position of byte `at` of the expression.
    pub fn file_pos(&self, file: &str, at: usize) -> Pos {
        let at = at.min(self.text.len());
        let p = position::position(&self.text, at);
        let Some(&(line, col)) = self.lines.get(p.line) else {
            return Pos::default();
        };
        let expr_line = position::line_text(&self.text, p.line);
        let in_line = position::offset(expr_line, Pos { line: 0, ..p });
        let file_line = position::line_text(file, line);
        let byte = col.saturating_add(in_line).min(file_line.len());
        Pos {
            line,
            character: position::position(file_line, byte).character,
        }
    }

    /// The expression's byte at a file position, when the position is inside it: on one of its
    /// lines, not before where it starts on the entry's line. A position in the indentation is the
    /// line's start, past its end the line's end.
    pub fn offset_at(&self, file: &str, pos: Pos) -> Option<usize> {
        let k = self.lines.iter().position(|&(l, _)| l == pos.line)?;
        let &(line, col) = self.lines.get(k)?;
        let file_line = position::line_text(file, line);
        let byte = position::offset(file_line, Pos { line: 0, ..pos });
        if k == 0 && byte < col && line.checked_add(1) == Some(self.line) {
            return None;
        }
        let expr_line = position::line_text(&self.text, k);
        let in_line = byte.saturating_sub(col).min(expr_line.len());
        // back to a character boundary of the expression's line
        let mut in_line = in_line;
        while in_line > 0 && !expr_line.is_char_boundary(in_line) {
            in_line = in_line.saturating_sub(1);
        }
        Some(position::line_start(&self.text, k).saturating_add(in_line))
    }
}
