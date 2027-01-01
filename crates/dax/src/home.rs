//! The table an expression belongs to, written where the expression leaves it out: `COUNTROWS()`
//! counts "the home table of the current expression"
//! ([COUNTROWS](https://learn.microsoft.com/dax/countrows-function-dax), read 2026-12-24), the
//! table of the measure or of the calculated column that calls it. A query and a calculated table
//! have none.
//! Role: edit dax-expression table

use crate::MAX_DEPTH;
use crate::ast::Expr;
use bicraft_model::NameCase;

/// Whether `up`, an upper-case name called with `args`, counts the rows of its home table.
pub(crate) fn counts_home(up: &str, args: &[Option<Expr>]) -> bool {
    up == "COUNTROWS" && args.iter().all(Option::is_none)
}

/// Gives each `COUNTROWS()` of `e` the table `home`. The name it writes has the call's own span: the
/// text has none.
pub fn name_home_table(e: &mut Expr, home: &str) {
    name_at(e, home, 0);
}

fn name_at(e: &mut Expr, home: &str, depth: usize) {
    // (the parser makes no tree higher than this)
    if depth > MAX_DEPTH.saturating_mul(4) {
        return;
    }
    let d = depth.saturating_add(1);
    match e {
        Expr::Call { name, args, span, .. } => {
            if counts_home(&name.name_key(), args) {
                *args = vec![Some(Expr::Name {
                    name: home.to_string(),
                    quoted: true,
                    span: *span,
                })];
                return;
            }
            for a in args.iter_mut().flatten() {
                name_at(a, home, d);
            }
        }
        Expr::Unary { operand, .. } => name_at(operand, home, d),
        Expr::Binary { lhs, rhs, .. } => {
            name_at(lhs, home, d);
            name_at(rhs, home, d);
        }
        Expr::Var { bindings, body, .. } => {
            for b in bindings {
                name_at(&mut b.value, home, d);
            }
            name_at(body, home, d);
        }
        Expr::Chain { operands: es, .. }
        | Expr::TableCtor { rows: es, .. }
        | Expr::Tuple { items: es, .. } => {
            for x in es {
                name_at(x, home, d);
            }
        }
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Date { .. }
        | Expr::Bool { .. }
        | Expr::Name { .. }
        | Expr::Column { .. } => {}
    }
}
