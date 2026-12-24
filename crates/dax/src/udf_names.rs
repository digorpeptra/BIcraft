//! Where the names of a user-defined function stand in DAX text: the calls of a function, a
//! parameter's declaration and uses in its definition `( parameters ) => body`, and the renaming
//! of a parameter. A variable of the body that has the parameter's name hides it from its own
//! definition on, as the binder reads it.
//! Role: find dax-expression

use bicraft_model::SemanticModel;

use crate::ast::{Define, Expr, FunctionParam};
use crate::{Span, TokenKind};

const PREFIX: &str = "DEFINE FUNCTION BicraftUdf = ";

/// The bytes of the name in every call of the function `name` in `text`, in order (its tokens, so
/// also in text that does not parse).
pub fn call_spans(text: &str, name: &str) -> Vec<Span> {
    let tokens = crate::tokenize(text);
    tokens
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => match (&a.kind, &b.kind) {
                (TokenKind::Ident(n), TokenKind::LParen) if n.eq_ignore_ascii_case(name) => Some(a.span),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// A variable a `VAR` block defines.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bound<'e> {
    pub name: &'e str,
    pub name_span: Span,
}

/// A name met by [`Scoped::walk`]. `var` is the variable it reads, as an index of
/// [`Scoped::bound`]; `None`: no variable of the expression has that name there.
pub(crate) enum Site<'e> {
    /// A bare or quoted name.
    Name {
        name: &'e str,
        span: Span,
        var: Option<usize>,
    },
    /// The `T` of `T[Column]`: a table of the model wins over a variable there.
    Qualifier {
        name: &'e str,
        span: Span,
        var: Option<usize>,
    },
    /// A call of the function `name`.
    Call { name: &'e str },
}

/// A walk over the names of an expression that knows which variable each one reads: a variable is
/// visible from the end of its own definition to the end of its block.
#[derive(Default)]
pub(crate) struct Scoped<'e> {
    /// Every variable met so far.
    pub bound: Vec<Bound<'e>>,
    /// The variables in scope, innermost last.
    pub scope: Vec<usize>,
}

impl<'e> Scoped<'e> {
    /// The variable `name` reads here.
    pub fn var(&self, name: &str) -> Option<usize> {
        let same = |i: &usize| {
            self.bound
                .get(*i)
                .is_some_and(|b| b.name.eq_ignore_ascii_case(name))
        };
        self.scope.iter().rev().copied().find(same)
    }

    /// Runs `f` on every name and every call of `e`, a call before its arguments. As deep as the
    /// parser nests expressions.
    pub fn walk(&mut self, e: &'e Expr, f: &mut dyn FnMut(&Self, Site<'e>)) {
        match e {
            Expr::Name { name, span, .. } => {
                let var = self.var(name);
                f(
                    self,
                    Site::Name {
                        name,
                        span: *span,
                        var,
                    },
                );
            }
            Expr::Column {
                table: Some(name),
                table_span: Some(span),
                ..
            } => {
                let var = self.var(name);
                f(
                    self,
                    Site::Qualifier {
                        name,
                        span: *span,
                        var,
                    },
                );
            }
            Expr::Var { bindings, body, .. } => {
                let depth = self.scope.len();
                for b in bindings {
                    self.walk(&b.value, f);
                    self.scope.push(self.bound.len());
                    self.bound.push(Bound {
                        name: &b.name,
                        name_span: b.name_span,
                    });
                }
                self.walk(body, f);
                self.scope.truncate(depth);
            }
            e => {
                if let Expr::Call { name, .. } = e {
                    f(self, Site::Call { name });
                }
                let mut children = Vec::new();
                crate::query::push_children(e, &mut children);
                for c in children {
                    self.walk(c, f);
                }
            }
        }
    }
}

struct Walk<'a> {
    /// Upper case.
    name: String,
    model: Option<&'a SemanticModel>,
    /// The parameter's uses.
    uses: Vec<Span>,
    /// Names a rename to `avoid` would collide with: a variable, or a table read by that name.
    avoid: Option<String>,
    clash: Option<String>,
}

impl Walk<'_> {
    fn visit(&mut self, e: &Expr, hidden: bool) {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        match e {
            Expr::Name { name, span, .. } => {
                if same(name, &self.name) {
                    if !hidden {
                        self.uses.push(*span);
                    }
                } else if self.avoid.as_deref().is_some_and(|a| same(a, name)) {
                    self.clash = Some(format!("the function's body uses the name `{name}`"));
                }
            }
            Expr::Column {
                table: Some(t),
                table_span: Some(span),
                ..
            } => {
                // a table of that name wins over a parameter in `T[Column]`
                let table = self.model.is_some_and(|m| m.table(t).is_some());
                if same(t, &self.name) {
                    if !hidden && !table {
                        self.uses.push(*span);
                    }
                } else if !table && self.avoid.as_deref().is_some_and(|a| same(a, t)) {
                    self.clash = Some(format!("the function's body uses the name `{t}`"));
                }
            }
            Expr::Var { bindings, body, .. } => {
                let mut hidden = hidden;
                for b in bindings {
                    self.visit(&b.value, hidden);
                    hidden |= same(&b.name, &self.name);
                    if self.avoid.as_deref().is_some_and(|a| same(a, &b.name)) {
                        self.clash = Some(format!("the function's body defines a variable `{}`", b.name));
                    }
                }
                self.visit(body, hidden);
            }
            e => {
                let mut children = Vec::new();
                crate::query::push_children(e, &mut children);
                for c in children {
                    self.visit(c, hidden);
                }
            }
        }
    }
}

/// The parameters of a definition and a walk over its defaults and its body.
fn walk<'a>(
    expression: &str,
    parameter: &str,
    model: Option<&'a SemanticModel>,
    avoid: Option<&str>,
) -> Result<(Vec<FunctionParam>, Walk<'a>), String> {
    let query = format!("{PREFIX}{expression}\nEVALUATE {{0}}");
    let (parsed, _) = crate::parse_query(&query);
    let Some(Define::Function { params, body, .. }) = parsed.and_then(|q| q.defines.into_iter().next())
    else {
        return Err("the function's definition does not parse".into());
    };
    let mut w = Walk {
        name: parameter.to_ascii_uppercase(),
        model,
        uses: Vec::new(),
        avoid: avoid.map(str::to_string),
        clash: None,
    };
    for d in params.iter().filter_map(|p| p.default.as_ref()) {
        w.visit(d, false);
    }
    w.visit(&body, false);
    Ok((params, w))
}

/// Back from the wrapper query to offsets of the definition.
fn shift(s: Span, expression: &str) -> Option<Span> {
    let start = s.start.checked_sub(PREFIX.len())?;
    let end = s.end.checked_sub(PREFIX.len())?;
    expression.get(start..end).map(|_| Span { start, end })
}

/// Where `parameter` of a function stands in its definition: its declaration, then its uses in
/// order.
pub fn parameter_spans(
    expression: &str,
    parameter: &str,
    model: Option<&SemanticModel>,
) -> Result<Vec<Span>, String> {
    let (params, mut w) = walk(expression, parameter, model, None)?;
    let p = declared(&params, parameter)?;
    w.uses.sort_by_key(|s| s.start);
    w.uses.dedup();
    let mut out = vec![p.name_span];
    out.extend(w.uses);
    Ok(out.into_iter().filter_map(|s| shift(s, expression)).collect())
}

fn declared<'p>(params: &'p [FunctionParam], name: &str) -> Result<&'p FunctionParam, String> {
    params
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            let has: Vec<&str> = params.iter().take(20).map(|p| p.name.as_str()).collect();
            if has.is_empty() {
                format!("the function has no parameter `{name}` (it has none)")
            } else {
                format!(
                    "the function has no parameter `{name}` (it has {})",
                    has.join(", ")
                )
            }
        })
}

/// `expression` with `parameter` named `new` everywhere it stands, and how many uses followed.
/// Refused when `new` is not a parameter name, or already means something in the function.
pub fn rename_parameter(
    expression: &str,
    parameter: &str,
    new: &str,
    model: Option<&SemanticModel>,
) -> Result<(String, usize), String> {
    let word = new.chars().all(|c| c.is_alphanumeric() || c == '_')
        && new.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_');
    if !word || crate::reserved::is_reserved_name(new) || crate::query::is_query_word(new) {
        return Err(format!(
            "`{new}` is not a parameter name: letters, digits and underscores, no reserved word"
        ));
    }
    let same = parameter.eq_ignore_ascii_case(new);
    let (params, w) = walk(expression, parameter, model, (!same).then_some(new))?;
    let p = declared(&params, parameter)?;
    if !same && params.iter().any(|q| q.name.eq_ignore_ascii_case(new)) {
        return Err(format!("the function already has a parameter `{new}`"));
    }
    if let Some(why) = w.clash {
        return Err(format!("`{new}` cannot name the parameter: {why}"));
    }
    let mut spans = w.uses;
    let uses = spans.len();
    spans.push(p.name_span);
    spans.sort_by_key(|s| s.start);
    let mut out = String::with_capacity(expression.len());
    let mut at = 0usize;
    for s in spans.into_iter().filter_map(|s| shift(s, expression)) {
        let Some(before) = expression.get(at..s.start) else {
            continue;
        };
        out.push_str(before);
        out.push_str(new);
        at = s.end;
    }
    out.push_str(expression.get(at..).unwrap_or_default());
    Ok((out, uses))
}
