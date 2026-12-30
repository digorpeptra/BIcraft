//! The parameters of a query that is a function, read from its M without evaluating it (Add
//! column › Invoke custom function asks a value for each).
//!
//! Role: describe m-expression function parameter

use super::ast::Expr;
use super::parser::parse;
use crate::Limits;

/// Most `let` levels and names followed to the function.
const MAX_FOLLOWED: usize = 100;

/// One parameter of a function query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionParameter {
    pub name: String,
    /// The primitive type it is declared with (`text`, `number`…), `any` without one.
    pub ty: &'static str,
    pub nullable: bool,
    pub optional: bool,
}

/// The parameters of the function that query `text` is: a function expression, or a `let` whose
/// result is one or names a variable that holds one. `None`: not a function as far as its text
/// says, or not M.
pub fn function_parameters(text: &str, limits: &Limits) -> Option<Vec<FunctionParameter>> {
    limits.check_bytes(text.len(), "M expression").ok()?;
    super::with_room(text, || Ok(parameters_of(text, limits))).ok()?
}

/// [`function_parameters`], on a stack with room for the tree of `text`.
fn parameters_of(text: &str, limits: &Limits) -> Option<Vec<FunctionParameter>> {
    let tree = parse(text, limits).ok()?;
    let mut scopes = Vec::new();
    let mut e = &tree;
    for _ in 0..MAX_FOLLOWED {
        match e {
            Expr::Let(bindings, result) => {
                scopes.push(bindings);
                e = result;
            }
            Expr::HidesOwnName(x) | Expr::Meta(x, _) => e = x,
            Expr::Ident(name) => {
                e = scopes
                    .iter()
                    .rev()
                    .find_map(|s| s.iter().find(|(n, _)| n == name))
                    .map(|(_, x)| &**x)?;
            }
            Expr::Func(params, _) => {
                return Some(
                    params
                        .iter()
                        .map(|p| FunctionParameter {
                            name: p.name.to_string(),
                            ty: p.ty.as_ref().map_or("any", |t| t.name()),
                            nullable: p.ty.as_ref().is_none_or(|t| t.nullable),
                            optional: p.optional,
                        })
                        .collect(),
                );
            }
            _ => return None,
        }
    }
    None
}
