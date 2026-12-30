//! Expression trees of G108's fifth lot (2026-12-02): `RowExpression.From`,
//! `RowExpression.Column`, `RowExpression.Row`, `ItemExpression.From`, `ItemExpression.Item` and
//! `Value.Expression`. The public Power Query M reference describes the trees as records with a
//! `Kind` field; the node kinds and field names below follow it, and what it leaves open (the
//! parameter's node, the names of a few operators, which bodies have a tree) is our reading
//! (`docs/formats/data-sources.md`, "Added in G108").
//!
//! A function's body becomes a tree node by node: a part that does not use the function's
//! parameter is evaluated in the function's environment and becomes a `Constant` node holding its
//! value (so a library function or a step of the query is a constant); a part that uses it must be
//! the parameter itself, a field or item access, a call, a unary or binary operator, or an
//! `if`, else the function has no tree.

use super::{Builtin, arg, b, func, text};
use crate::m::ast::{BinOp, Expr, Handler, ListItem, TypeExpr, UnOp};
use crate::m::eval::{Env, Interp};
use crate::m::value::{Func, Res, Value, expr_err};

pub(crate) static FUNCS: &[Builtin] = &[
    b("RowExpression.From", 1, 1, row_from),
    b("RowExpression.Column", 1, 1, row_column),
    b("ItemExpression.From", 1, 1, item_from),
    b("Value.Expression", 1, 1, value_expression),
];

/// How deep a tree may nest (a body nested deeper has no tree).
const MAX_DEPTH: usize = 256;

/// The node of the function's parameter: `RowExpression.Row` and `ItemExpression.Item` (our
/// reading: an identifier node naming `_`, the parameter `each` declares).
pub(crate) fn parameter_node() -> Value {
    Value::record(vec![
        ("Kind", Value::text("Identifier")),
        ("Name", Value::text("_")),
    ])
}

fn constant(v: Value) -> Value {
    Value::record(vec![("Kind", Value::text("Constant")), ("Value", v)])
}

fn field_access(of: Value, name: &str) -> Value {
    Value::record(vec![
        ("Kind", Value::text("FieldAccess")),
        ("Expression", of),
        ("MemberName", Value::text(name)),
    ])
}

/// `RowExpression.Column(columnName)`: the node reading a column of the row.
fn row_column(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(field_access(parameter_node(), text(arg(a, 0))?))
}

/// `RowExpression.From(function)`: the tree of a one-parameter function's body, the parameter
/// being the row.
fn row_from(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    from(interp, arg(a, 0), "RowExpression.From")
}

/// `ItemExpression.From(function)`: the same, the parameter being the list item.
fn item_from(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    from(interp, arg(a, 0), "ItemExpression.From")
}

/// `Value.Expression(value)`: BIcraft keeps no expression behind a value, so the value is its
/// own expression: a `Constant` node holding it.
fn value_expression(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(constant(arg(a, 0).clone()))
}

fn from(interp: &mut Interp, f: &Value, name: &str) -> Res<Value> {
    let Value::Function(f) = func(f)? else {
        return expr_err(format!("{name} takes a function."));
    };
    let Func::Closure { params, body, env } = &**f else {
        return expr_err(format!(
            "{name} takes a function written in M; a library function's body cannot be read."
        ));
    };
    let [param] = params.as_slice() else {
        return expr_err(format!(
            "{name} takes a function of one parameter, not {}.",
            params.len()
        ));
    };
    let mut t = Tree {
        interp,
        param: &param.name,
        env,
        name,
    };
    t.node(body, 0)
}

struct Tree<'a> {
    interp: &'a mut Interp,
    param: &'a str,
    env: &'a Env,
    name: &'a str,
}

impl Tree<'_> {
    fn node(&mut self, e: &Expr, depth: usize) -> Res<Value> {
        if depth > MAX_DEPTH {
            return expr_err(format!(
                "{}: the function's body is nested too deeply.",
                self.name
            ));
        }
        if !mentions(e, self.param, 0) {
            let v = self.interp.eval(e, self.env)?;
            return Ok(constant(v));
        }
        let d = depth + 1;
        Ok(match e {
            Expr::Ident(n) if **n == *self.param => parameter_node(),
            Expr::Field(of, name, false) => field_access(self.node(of, d)?, name),
            Expr::Item(of, key, false) => Value::record(vec![
                ("Kind", Value::text("ElementAccess")),
                ("Collection", self.node(of, d)?),
                ("Key", self.node(key, d)?),
            ]),
            Expr::Call(f, args) => {
                let f = self.node(f, d)?;
                let mut list = Vec::with_capacity(args.len());
                for x in args {
                    list.push(self.node(x, d)?);
                }
                Value::record(vec![
                    ("Kind", Value::text("Invocation")),
                    ("Function", f),
                    ("Arguments", Value::list(list)),
                ])
            }
            Expr::Unary(op, x) => Value::record(vec![
                ("Kind", Value::text("Unary")),
                ("Operator", Value::text(unary(*op))),
                ("Expression", self.node(x, d)?),
            ]),
            Expr::Binary(op, l, r) => Value::record(vec![
                ("Kind", Value::text("Binary")),
                ("Operator", Value::text(binary(*op))),
                ("Left", self.node(l, d)?),
                ("Right", self.node(r, d)?),
            ]),
            Expr::If(c, t, f) => Value::record(vec![
                ("Kind", Value::text("If")),
                ("Condition", self.node(c, d)?),
                ("TrueCase", self.node(t, d)?),
                ("FalseCase", self.node(f, d)?),
            ]),
            _ => {
                return expr_err(format!(
                    "{}: the function's body uses its parameter in an expression that has no tree \
                     (only field and item access, calls, operators and if do).",
                    self.name
                ));
            }
        })
    }
}

fn unary(op: UnOp) -> &'static str {
    match op {
        UnOp::Plus => "Positive",
        UnOp::Neg => "Negative",
        UnOp::Not => "Not",
    }
}

fn binary(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "Add",
        BinOp::Sub => "Subtract",
        BinOp::Mul => "Multiply",
        BinOp::Div => "Divide",
        BinOp::Concat => "Concatenate",
        BinOp::Eq => "Equals",
        BinOp::Ne => "NotEquals",
        BinOp::Lt => "LessThan",
        BinOp::Le => "LessThanOrEquals",
        BinOp::Gt => "GreaterThan",
        BinOp::Ge => "GreaterThanOrEquals",
        BinOp::And => "And",
        BinOp::Or => "Or",
        BinOp::Coalesce => "Coalesce",
    }
}

/// Whether `e` names `param` anywhere (an inner function or `let` that declares the same name
/// still counts: the answer only decides whether a part is evaluated as a constant, and such a
/// part then has no tree). Past the depth cap the answer is yes, which never evaluates a part
/// that uses the parameter.
fn mentions(e: &Expr, param: &str, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    let m = |x: &Expr| mentions(x, param, depth + 1);
    match e {
        Expr::Const(_) | Expr::NotImplemented | Expr::StepCycle => false,
        Expr::Ident(n) | Expr::Inclusive(n) => **n == *param,
        Expr::HidesOwnName(x) => m(x),
        Expr::Let(bindings, body) => bindings.iter().any(|(_, x)| m(x)) || m(body),
        Expr::Record(bindings) => bindings.iter().any(|(_, x)| m(x)),
        Expr::If(c, t, f) => m(c) || m(t) || m(f),
        Expr::Func(_, body) => m(body),
        Expr::Call(f, args) => m(f) || args.iter().any(m),
        Expr::Field(x, _, _) | Expr::Project(x, _, _) | Expr::Unary(_, x) | Expr::Error(x) => m(x),
        Expr::Item(x, k, _) | Expr::Binary(_, x, k) | Expr::Meta(x, k) => m(x) || m(k),
        Expr::List(items) => items.iter().any(|i| match i {
            ListItem::One(x) => m(x),
            ListItem::Range(a, b) => m(a) || m(b),
        }),
        Expr::Is(x, t) | Expr::As(x, t) => m(x) || type_mentions(t, param, depth + 1),
        Expr::Type(t) => type_mentions(t, param, depth + 1),
        Expr::Try(x, h) => {
            m(x) || match h {
                Handler::None => false,
                Handler::Otherwise(o) => m(o),
                Handler::Catch(_, body) => m(body),
            }
        }
    }
}

fn type_mentions(t: &TypeExpr, param: &str, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    match t {
        TypeExpr::Prim(_) => false,
        TypeExpr::Nullable(x) | TypeExpr::List(x) | TypeExpr::Table(x) => type_mentions(x, param, depth + 1),
        TypeExpr::Record(fields, _) => fields.iter().any(|(_, x, _)| type_mentions(x, param, depth + 1)),
        TypeExpr::Function(p, r) => type_mentions(p, param, depth + 1) || type_mentions(r, param, depth + 1),
        TypeExpr::Expr(x) => mentions(x, param, depth + 1),
    }
}
