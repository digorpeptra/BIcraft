//! What visual calculations ask of the evaluator (`preview_viscalc.rs`): the types of a
//! calculation's expressions, and its functions of values, which mean there what they mean in a
//! measure (docs/formats/visual-calculations.md, "Types").
//!
//! Role: evaluate dax-expression visual

use std::collections::HashMap;

use bicraft_dax::ast::Expr;
use bicraft_model::DataType;

use super::currency::Kind;
use super::more::of_listed;
use super::tables::ChainType;
use super::values::{Given, Reads, of_given};
use super::{
    Ctx, Engine, Env, FCtx, Fail, MAX_EXPR_DEPTH, Scope, TCol, V, arg, dense_ties, joined_order, keyword,
    need, num, place_of, ranked_by_value, text_of, truth, unsupported,
};

/// The types of the expressions of one calculation, by their place in memory.
#[derive(Debug, Default)]
pub(in super::super) struct Types(HashMap<usize, Told>);

#[derive(Debug, Clone, Copy, Default)]
struct Told {
    ty: Option<DataType>,
    /// Its type for arithmetic, where a decimal number among the results of an `IF` makes it one.
    kind: Option<Kind>,
}

fn place<T>(x: &T) -> usize {
    std::ptr::from_ref(x) as usize
}

impl Types {
    /// The type of `e`, when it can be told.
    pub(in super::super) fn of(&self, e: &Expr) -> Option<DataType> {
        self.0.get(&place(e))?.ty
    }

    /// Whether the values of `e` are whole numbers (a condition counts as one).
    pub(in super::super) fn is_whole(&self, e: &Expr) -> Option<bool> {
        self.of(e).map(is_whole)
    }

    pub(in super::super) fn kind(&self, e: &Expr) -> Option<Kind> {
        self.0.get(&place(e))?.kind
    }

    /// The type of `e`, that of an `IF` or a `SWITCH` of numbers of two types being the one they are given as.
    pub(in super::super) fn number(&self, e: &Expr) -> Option<DataType> {
        self.of(e).or_else(|| {
            Some(match self.kind(e)? {
                Kind::Int => DataType::Int64,
                Kind::Currency => DataType::Decimal,
                Kind::Real => DataType::Double,
                Kind::Date => DataType::DateTime,
            })
        })
    }

    /// [`Types::kind`] of what stands before the operator `op` of a chain.
    pub(in super::super) fn before(&self, op: &&'static str) -> Option<Kind> {
        self.0.get(&place(op))?.kind
    }
}

pub(in super::super) fn is_whole(t: DataType) -> bool {
    matches!(t, DataType::Int64 | DataType::Boolean)
}

/// A named value a function reads, and its type when it is known.
pub(in super::super) type Named = (String, Option<DataType>, V);

/// The rows an iterator walks: their columns, and their values.
#[derive(Debug, Default)]
pub(in super::super) struct Cells {
    pub(in super::super) columns: Vec<(String, Option<DataType>)>,
    pub(in super::super) rows: Vec<Vec<V>>,
}

pub(in super::super) trait Evaluator {
    /// The types of `e` and of all it is made of, `[Name]` being a value of `fields`.
    fn types(&mut self, e: &Expr, fields: &[(String, Option<DataType>)]) -> Types;

    /// The value of `call`, whose variables are `values` and, when it iterates, `cells`.
    fn function(
        &mut self,
        call: &Expr,
        values: Vec<Named>,
        cells: Option<(String, Cells)>,
    ) -> Result<V, Fail>;
}

/// The date `text` writes, as the data writes one (`2024-01-15`, `2024-01-15T14:30:00`).
pub(in super::super) fn written_date(text: &str) -> Option<f64> {
    super::tables::parse_date_text(text)
}

/// Whether `up` is a function of values alone: no column, no filter and no table of the model.
pub(in super::super) fn of_values(up: &str) -> bool {
    super::text::handles(up)
        || super::math::handles(up)
        || super::finance::handles(up)
        || super::stats::handles(up)
        || matches!(
            up,
            "DATE"
                | "YEAR"
                | "MONTH"
                | "DAY"
                | "QUARTER"
                | "EOMONTH"
                | "EDATE"
                | "TODAY"
                | "NOW"
                | "UTCTODAY"
                | "UTCNOW"
                | "DATEDIFF"
                | "CURRENCY"
        )
}

/// `f`, given the evaluator over `ctx`.
pub(in super::super) fn with_evaluator<R>(ctx: &mut Ctx<'_>, f: impl FnOnce(&mut dyn Evaluator) -> R) -> R {
    f(&mut Engine::new(ctx))
}

impl Evaluator for Engine<'_, '_> {
    fn types(&mut self, e: &Expr, fields: &[(String, Option<DataType>)]) -> Types {
        let scope = fields.iter().map(|(n, t)| TCol::named(n.clone(), *t)).collect();
        let saved = std::mem::replace(&mut self.type_scope, scope);
        let noted = self.noted_types();
        let mut out = Types::default();
        self.tell_types(e, &mut out, 0);
        self.forget_types(noted);
        self.type_scope = saved;
        out
    }

    fn function(
        &mut self,
        call: &Expr,
        values: Vec<Named>,
        cells: Option<(String, Cells)>,
    ) -> Result<V, Fail> {
        let noted = self.noted_types();
        self.type_tables
            .extend(values.iter().map(|(name, ty, _)| (name.clone(), None, *ty)));
        let given: Vec<(&str, Result<V, Fail>)> = values
            .iter()
            .map(|(name, _, v)| (name.as_str(), Ok(v.clone())))
            .collect();
        let v = match cells {
            None => of_given(self, call, &given),
            Some((_, cells)) => self.over_cells(call, &given, &cells),
        };
        self.forget_types(noted);
        v
    }
}

impl Engine<'_, '_> {
    /// The value of `call`, an iterator over `cells` whose expressions are columns of them.
    fn over_cells(
        &mut self,
        call: &Expr,
        given: &[(&str, Result<V, Fail>)],
        cells: &Cells,
    ) -> Result<V, Fail> {
        let Expr::Call { name, args, .. } = call else {
            return unsupported("a call that is not one");
        };
        let up = name.to_ascii_uppercase();
        let (fc, env) = (FCtx::default(), Env::new());
        let s = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        let column = |e: Option<&Expr>| -> Result<Vec<V>, Fail> {
            let named = match e {
                Some(Expr::Column { name, .. }) => cells.columns.iter().position(|(n, _)| n == name),
                _ => None,
            };
            let Some(at) = named else {
                return unsupported(format!(
                    "{up}() over the cells of a visual without its expression"
                ));
            };
            Ok(cells
                .rows
                .iter()
                .map(|r| r.get(at).cloned().unwrap_or(V::Blank))
                .collect())
        };
        self.tick(cells.rows.len())?;
        let values = column(arg(args, 1))?;
        let mut told = Given {
            eng: self,
            values: given,
        };
        if up == "RANKX" {
            let x = place_of(&told.scalar(need(args, 2, &up)?, &s)?)?;
            let asc = match arg(args, 3) {
                None => false,
                Some(e) => match keyword(e).as_deref() {
                    Some("ASC") => true,
                    Some("DESC") => false,
                    _ => truth(&told.scalar(e, &s)?)?,
                },
            };
            return ranked_by_value(&values, x, asc, dense_ties(args)?);
        }
        if up != "CONCATENATEX" {
            return of_listed(&up, &values, true, || {
                Ok(num(&told.scalar(need(args, 2, &up)?, &s)?)?.unwrap_or(0.0))
            });
        }
        let between = match arg(args, 2) {
            Some(e) => text_of(&told.scalar(e, &s)?),
            None => String::new(),
        };
        let by = joined_order(args);
        let keys = by
            .iter()
            .map(|(k, _)| column(Some(k)))
            .collect::<Result<Vec<_>, _>>()?;
        let descending: Vec<bool> = by.iter().map(|(_, desc)| *desc).collect();
        let of = |i: usize| {
            keys.iter()
                .map(|k| k.get(i).cloned().unwrap_or(V::Blank))
                .collect()
        };
        let rows: Vec<(V, Vec<V>)> = values.into_iter().enumerate().map(|(i, v)| (v, of(i))).collect();
        self.joined(&rows, &descending, &between)
    }

    /// [`Evaluator::types`] of `e`, which stands `depth` deep.
    fn tell_types(&mut self, e: &Expr, out: &mut Types, depth: usize) {
        if depth > MAX_EXPR_DEPTH {
            return;
        }
        let d = depth.saturating_add(1);
        let none = Env::new();
        let branches = self.typing(&none, true, (&[], None), |eng| eng.static_type(e, 0));
        let told = Told {
            // (a branch that is `BLANK()` has no type of its own)
            ty: self
                .typing(&none, false, (&[], None), |eng| eng.static_type(e, 0))
                .or(branches),
            kind: branches.map(super::tables::number_kind),
        };
        out.0.insert(place(e), told);
        match e {
            Expr::Unary { operand, .. } => self.tell_types(operand, out, d),
            Expr::Binary { lhs, rhs, .. } => {
                self.tell_types(lhs, out, d);
                self.tell_types(rhs, out, d);
            }
            Expr::Chain { operands, ops, .. } => {
                for x in operands {
                    self.tell_types(x, out, d);
                }
                let mut known = ChainType::default();
                for (i, op) in ops.iter().enumerate() {
                    let kind = match i {
                        0 => operands.first().and_then(|x| out.kind(x)),
                        _ => self.kind_before(ops, operands, i.saturating_add(1), &mut known),
                    };
                    out.0.insert(place(op), Told { ty: None, kind });
                }
            }
            Expr::Var { bindings, body, .. } => {
                let noted = self.noted_types();
                for b in bindings {
                    self.tell_types(&b.value, out, d);
                    // as the evaluator notes it ([`Engine::note_type`])
                    let ty = self.typing(&none, true, (&[], None), |eng| eng.static_type(&b.value, 0));
                    self.type_tables.push((b.name.clone(), None, ty));
                }
                self.tell_types(body, out, d);
                self.forget_types(noted);
            }
            Expr::Call { args, .. } => {
                for a in args.iter().flatten() {
                    self.tell_types(a, out, d);
                }
            }
            Expr::TableCtor { rows: items, .. } | Expr::Tuple { items, .. } => {
                for x in items {
                    self.tell_types(x, out, d);
                }
            }
            _ => {}
        }
    }
}
