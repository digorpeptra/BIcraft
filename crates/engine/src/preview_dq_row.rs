//! The value of a DirectQuery iterator's row, sent to the source (G141, BIcraft's own design):
//! `SUMX(t, e)` or `SUMX(FILTER(t, c), e)` (`AVERAGEX`, `MINX`, `MAXX`, `COUNTX` too) whose `e`
//! and `c` are made of columns of `t`, `RELATED` columns of tables `t` reaches many-to-one,
//! number constants, `+`, `-`, `*`, comparisons, `IN` lists and `&&`, written as the M body of
//! the `Table.TransformRows` the grouped query aggregates (`preview_dq_agg.rs`).
//!
//! Role: convert dax-expression m-expression (direct-query)
//!
//! The M keeps DAX's blanks (docs/formats/model-objects.md "DirectQuery evaluation"): `a + b`
//! and `a - b` are blank only when both sides are and count a blank as 0, so they are
//! `List.Sum({a, -(b)})`; `a * b` is blank when either side is, as M's `*`; a comparison counts a
//! blank as 0, so each side that is not a constant is `(x ?? 0)`; `IN` matches a blank with
//! nothing; `FILTER`'s condition is `if c then e else null`. The values keep DAX's types: whole
//! numbers with doubles, or with Currency (exact sums, and products by whole numbers); a
//! Currency with a double (DAX rounds the product to 4 places, and the sum is a double), two
//! Currency values multiplied (a double in DAX), a division, a constant that is not whole in a
//! condition, text and anything else keep the rows.

use bicraft_dax::ast::Expr;
use bicraft_model::{Column, DataType, SemanticModel, Table};

use super::{data_column, m_text, model_table};

/// Most nodes of a row expression, the cap the source's fold applies too.
const MAX_NODES: usize = bicraft_data::connect::MAX_ROW_NODES;

/// Most constants of an `IN` list.
const MAX_LISTED: usize = 1000;

/// The numbers a value computes with, as DAX types them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Whole,
    Double,
    Currency,
}

impl Kind {
    fn of(t: DataType) -> Option<Kind> {
        match t {
            DataType::Int64 => Some(Kind::Whole),
            DataType::Double => Some(Kind::Double),
            DataType::Decimal => Some(Kind::Currency),
            _ => None,
        }
    }

    /// The column type of an aggregate of values of this kind.
    pub(super) fn data_type(self) -> DataType {
        match self {
            Kind::Whole => DataType::Int64,
            Kind::Double => DataType::Double,
            Kind::Currency => DataType::Decimal,
        }
    }

    /// `a + b`: a Currency with a double is a double in DAX, not exact at the source.
    fn plus(a: Kind, b: Kind) -> Option<Kind> {
        match (a, b) {
            (Kind::Whole, k) | (k, Kind::Whole) => Some(k),
            (Kind::Double, Kind::Double) => Some(Kind::Double),
            (Kind::Currency, Kind::Currency) => Some(Kind::Currency),
            _ => None,
        }
    }

    /// `a * b`: a Currency by a double is rounded to 4 places, two Currency values give a double.
    fn times(a: Kind, b: Kind) -> Option<Kind> {
        match (a, b) {
            (Kind::Whole, k) | (k, Kind::Whole) => Some(k),
            (Kind::Double, Kind::Double) => Some(Kind::Double),
            _ => None,
        }
    }
}

/// A row expression bound to the model.
pub(super) struct Bound<'m> {
    /// The M body of `each …` over the grouped query's columns.
    pub m: String,
    pub kind: Kind,
    /// The fact's columns it reads.
    pub reads: Vec<&'m Column>,
}

struct Binder<'a, 'm> {
    model: &'m SemanticModel,
    fact: &'m Table,
    reads: Vec<&'m Column>,
    nodes: usize,
    /// In a condition: constants must be whole numbers.
    in_cond: bool,
    /// The grouped query's column holding `RELATED(table[column])`, `None` when that table is
    /// not joined.
    related: &'a mut dyn FnMut(&'m Table, &'m Column) -> Option<String>,
}

/// The value `value` of the fact `fact`'s rows, kept by `filter` (a `FILTER` condition), as the
/// M of a `Table.TransformRows` body; `None` when it is not a row expression the source computes
/// as DAX does. `related` names the grouped query's column of a `RELATED` column.
pub(super) fn bind<'m>(
    model: &'m SemanticModel,
    fact: &'m Table,
    value: &Expr,
    filter: Option<&Expr>,
    related: &mut dyn FnMut(&'m Table, &'m Column) -> Option<String>,
) -> Option<Bound<'m>> {
    let mut b = Binder {
        model,
        fact,
        reads: Vec::new(),
        nodes: 0,
        in_cond: false,
        related,
    };
    let (m, kind) = b.value(value)?;
    let m = match filter {
        Some(f) => {
            b.in_cond = true;
            format!("if {} then {m} else null", b.cond(f)?)
        }
        None => m,
    };
    Some(Bound {
        m,
        kind,
        reads: b.reads,
    })
}

/// A number literal: a whole number below 2^53, or another finite number.
fn number(text: &str) -> Option<(String, Kind, bool)> {
    let x: f64 = text.trim().parse().ok()?;
    if !x.is_finite() {
        return None;
    }
    if x.fract() == 0.0 && x.abs() < 9.0e15 {
        return Some((format!("{}", x as i64), Kind::Whole, true));
    }
    let shown = format!("{x}");
    (shown.len() <= 40).then_some((shown, Kind::Double, false))
}

/// `e` when it is a whole-number constant (`2`, `-2`).
fn whole_constant(e: &Expr) -> Option<i64> {
    match e {
        Expr::Number { text, .. } => match number(text)? {
            (t, Kind::Whole, true) => t.parse().ok(),
            _ => None,
        },
        Expr::Unary { op, operand, .. } if op == "-" => whole_constant(operand)?.checked_neg(),
        _ => None,
    }
}

impl<'m> Binder<'_, 'm> {
    fn tick(&mut self) -> Option<()> {
        self.nodes += 1;
        (self.nodes <= MAX_NODES).then_some(())
    }

    fn value(&mut self, e: &Expr) -> Option<(String, Kind)> {
        self.tick()?;
        match e {
            Expr::Number { text, .. } => {
                let (m, kind, whole) = number(text)?;
                (whole || !self.in_cond).then_some((m, kind))
            }
            Expr::Unary { op, operand, .. } if op == "-" => {
                let (m, k) = self.value(operand)?;
                Some((format!("-({m})"), k))
            }
            Expr::Unary { op, operand, .. } if op == "+" => self.value(operand),
            Expr::Binary { op, lhs, rhs, .. } if op == "*" => {
                let (a, ka) = self.value(lhs)?;
                let (b, kb) = self.value(rhs)?;
                Some((format!("({a}) * ({b})"), Kind::times(ka, kb)?))
            }
            Expr::Binary { op, .. } if op == "+" || op == "-" => {
                let mut terms = Vec::new();
                self.terms(e, false, &mut terms)?;
                let mut kind = Kind::Whole;
                for (_, k) in &terms {
                    kind = Kind::plus(kind, *k)?;
                }
                let list: Vec<&str> = terms.iter().map(|(m, _)| m.as_str()).collect();
                Some((format!("List.Sum({{{}}})", list.join(", ")), kind))
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                match table {
                    Some(t) if !t.eq_ignore_ascii_case(&self.fact.name) => return None,
                    // `[a]` names a measure before a column
                    None if self
                        .model
                        .tables
                        .iter()
                        .flat_map(|t| t.measures.iter())
                        .any(|m| m.name.eq_ignore_ascii_case(name)) =>
                    {
                        return None;
                    }
                    _ => {}
                }
                let c = data_column(self.fact, name)?;
                let kind = Kind::of(c.data_type)?;
                if !self.reads.iter().any(|x| std::ptr::eq(*x, c)) {
                    self.reads.push(c);
                }
                let source = c.source_column.as_deref().unwrap_or(&c.name);
                Some((format!("[#{}]", m_text(source)), kind))
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("RELATED") => {
                let [
                    Some(Expr::Column {
                        table: Some(t),
                        name,
                        variation: None,
                        ..
                    }),
                ] = args.as_slice()
                else {
                    return None;
                };
                let d = model_table(self.model, t)?;
                if std::ptr::eq(d, self.fact) {
                    return None;
                }
                let c = data_column(d, name)?;
                let kind = Kind::of(c.data_type)?;
                let alias = (self.related)(d, c)?;
                Some((format!("[#{}]", m_text(&alias)), kind))
            }
            _ => None,
        }
    }

    /// The terms of a chain of `+` and `-` (`a - (b + c)` is `a`, `-b`, `-c`): blank only when
    /// every term is, a blank term counting as 0.
    fn terms(&mut self, e: &Expr, negated: bool, out: &mut Vec<(String, Kind)>) -> Option<()> {
        match e {
            Expr::Binary { op, lhs, rhs, .. } if op == "+" || op == "-" => {
                self.tick()?;
                self.terms(lhs, negated, out)?;
                self.terms(rhs, negated != (op == "-"), out)
            }
            _ => {
                let (m, k) = self.value(e)?;
                out.push((if negated { format!("-({m})") } else { m }, k));
                Some(())
            }
        }
    }

    fn cond(&mut self, e: &Expr) -> Option<String> {
        self.tick()?;
        match e {
            Expr::Binary { op, lhs, rhs, .. } if op == "&&" => {
                Some(format!("({}) and ({})", self.cond(lhs)?, self.cond(rhs)?))
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("AND") => {
                let [Some(a), Some(b)] = args.as_slice() else {
                    return None;
                };
                Some(format!("({}) and ({})", self.cond(a)?, self.cond(b)?))
            }
            Expr::Binary { op, lhs, rhs, .. }
                if matches!(op.as_str(), "=" | "<>" | "<" | "<=" | ">" | ">=") =>
            {
                let a = self.operand(lhs)?;
                let b = self.operand(rhs)?;
                Some(format!("{a} {op} {b}"))
            }
            Expr::Binary { op, lhs, rhs, .. } if op.eq_ignore_ascii_case("IN") => {
                let Expr::TableCtor { rows, .. } = &**rhs else {
                    return None;
                };
                if rows.is_empty() || rows.len() > MAX_LISTED {
                    return None;
                }
                let values: Vec<String> = rows
                    .iter()
                    .map(|r| whole_constant(r).map(|n| n.to_string()))
                    .collect::<Option<_>>()?;
                let (x, _) = self.value(lhs)?;
                Some(format!("List.Contains({{{}}}, {x})", values.join(", ")))
            }
            _ => None,
        }
    }

    /// One side of a comparison: a whole-number constant as it is, anything else `(x ?? 0)`
    /// (DAX compares a blank as 0).
    fn operand(&mut self, e: &Expr) -> Option<String> {
        if let Some(n) = whole_constant(e) {
            self.tick()?;
            return Some(format!("({n})"));
        }
        let (m, _) = self.value(e)?;
        Some(format!("(({m}) ?? 0)"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_model::Measure;

    fn model() -> SemanticModel {
        let col = |n: &str, t: DataType| Column {
            name: n.into(),
            data_type: t,
            source_column: Some(n.to_uppercase()),
            ..Column::default()
        };
        SemanticModel {
            tables: vec![
                Table {
                    name: "Sales".into(),
                    columns: vec![
                        col("Qty", DataType::Int64),
                        col("Price", DataType::Double),
                        col("Amount", DataType::Decimal),
                        col("Fee", DataType::Decimal),
                        col("Name", DataType::String),
                    ],
                    measures: vec![Measure {
                        name: "Total".into(),
                        expression: "1".into(),
                        ..Measure::default()
                    }],
                    ..Table::default()
                },
                Table {
                    name: "Product".into(),
                    columns: vec![col("List", DataType::Decimal)],
                    ..Table::default()
                },
            ],
            ..SemanticModel::default()
        }
    }

    /// The M and kind of `value` (optionally under `filter`) over Sales, RELATED columns named
    /// `rel_<column>`.
    fn m(value: &str, filter: Option<&str>) -> Option<(String, Kind)> {
        let model = model();
        let fact = model.tables.first().unwrap();
        let (Some(v), _) = bicraft_dax::parse_expression(value) else {
            panic!("{value}");
        };
        let f = filter.map(|f| bicraft_dax::parse_expression(f).0.unwrap());
        let mut rel = |_: &Table, c: &Column| Some(format!("rel_{}", c.name));
        bind(&model, fact, &v, f.as_ref(), &mut rel).map(|b| (b.m, b.kind))
    }

    #[test]
    fn row_values_keep_dax_blanks_and_types() {
        assert_eq!(
            m("Sales[Qty] * Sales[Price]", None),
            Some(("([#\"QTY\"]) * ([#\"PRICE\"])".into(), Kind::Double))
        );
        assert_eq!(
            m("Sales[Qty] - (Sales[Price] + 2)", None),
            Some((
                "List.Sum({[#\"QTY\"], -([#\"PRICE\"]), -(2)})".into(),
                Kind::Double
            ))
        );
        assert_eq!(
            m("Sales[Qty] * RELATED(Product[List])", None),
            Some(("([#\"QTY\"]) * ([#\"rel_List\"])".into(), Kind::Currency))
        );
        assert_eq!(
            m("Sales[Amount] + Sales[Fee]", None).map(|x| x.1),
            Some(Kind::Currency)
        );
        assert_eq!(
            m(
                "Sales[Amount]",
                Some("Sales[Qty] > 2 && Sales[Price] <> -1 && Sales[Qty] IN {1, 2}")
            )
            .map(|x| x.0),
            Some(
                "if (((([#\"QTY\"]) ?? 0) > (2)) and ((([#\"PRICE\"]) ?? 0) <> (-1))) and \
                 (List.Contains({1, 2}, [#\"QTY\"])) then [#\"AMOUNT\"] else null"
                    .into()
            )
        );
        for (v, f) in [
            ("Sales[Amount] * Sales[Price]", None),
            ("Sales[Amount] * Sales[Fee]", None),
            ("Sales[Amount] + Sales[Price]", None),
            ("Sales[Amount] * 1.5", None),
            ("Sales[Qty] / 2", None),
            ("Sales[Name]", None),
            ("[Total] * Sales[Qty]", None),
            ("Product[List] * Sales[Qty]", None),
            ("RELATED(Sales[Qty])", None),
            ("ABS(Sales[Qty])", None),
            ("Sales[Qty]", Some("Sales[Price] > 1.5")),
            ("Sales[Qty]", Some("Sales[Qty] > 1 || Sales[Qty] < 0")),
            ("Sales[Qty]", Some("Sales[Name] = \"a\"")),
            ("Sales[Qty]", Some("Sales[Qty] IN {1, BLANK()}")),
            ("Sales[Qty]", Some("NOT(Sales[Qty] = 1)")),
        ] {
            assert_eq!(m(v, f), None, "{v} {f:?}");
        }
        // a chain longer than the cap
        let long = vec!["Sales[Qty]"; MAX_NODES + 1].join(" + ");
        assert_eq!(m(&long, None), None);
    }
}
