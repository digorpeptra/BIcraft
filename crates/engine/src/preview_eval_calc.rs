//! Calculation groups and format strings in the DAX evaluator ([`super`]): `SELECTEDMEASURE`,
//! `SELECTEDMEASURENAME`, `ISSELECTEDMEASURE`, `SELECTEDMEASUREFORMATSTRING`, the rows of a
//! calculation group table, dynamic format strings and the `[_<measure> FormatString]`
//! references of Power BI's visual queries.
//!
//! Observed on the Analysis Services engine of Power BI Desktop 2.159 (corpus
//! `tests/dax_coverage`, see `docs/dax-oracle.md`):
//! - a calculation group table has one row per item, in ordinal order: the item column (TMSL
//!   `sourceColumn` `Name`) and the ordinal column (`Ordinal`);
//! - an item applies to a **measure reference** evaluated in a filter context where the item
//!   column is filtered directly to that single item (a filter on the ordinal column does not
//!   select an item; several items, or none, apply nothing by default). Expressions that are not
//!   measure references (`SUM(Sales[Amount])`, `COUNTROWS(Sales)`) are not transformed;
//! - with several groups, the highest precedence applies first: its `SELECTEDMEASURE()` is the
//!   measure with the lower groups' items applied;
//! - once an item is applied, its group is consumed for the rest of that evaluation: measure
//!   references inside the measure's body or inside the item (`SELECTEDMEASURE() + [Units]`) are
//!   not transformed again, until a `CALCULATE` filter (or a context transition) sets or removes a
//!   filter on the group's table, which makes the group apply again
//!   (`CALCULATE(SELECTEDMEASURE(), 'Time Calc'[Period] = "Double")` inside an item);
//! - `SELECTEDMEASURE()` is a reference to the measure: over the rows of an iterator, each row
//!   filters it (the page on calculation groups, below, replaces it with the measure);
//! - `SELECTEDMEASURE()` outside an item (or a format string expression) is an error;
//! - the format string of a measure is the format string expression of the first applied item
//!   that has one, else the measure's dynamic format string (whose `SELECTEDMEASURE()` is the
//!   measure with the items applied), else its static format string, else blank;
//!   `SELECTEDMEASUREFORMATSTRING()` in an item is that of the measure with the remaining items.
//!
//! Selection expressions follow the page on calculation groups
//! (learn.microsoft.com/analysis-services/tabular-models/calculation-groups, "Selection
//! expressions"), not seen on the engine:
//! - `noSelectionExpression` applies, as an item would, while the item column is not filtered;
//! - `multipleOrEmptySelectionExpression` applies while it is filtered to several items or to
//!   none; without one, a model whose `selectionExpressionBehavior` is `visual` gives `BLANK()`
//!   there, any other the measure as it is;
//! - each may have a format string expression, taken as an item's;
//! - a `CALCULATE` that removes the filters of a group that has none changes nothing for it: a
//!   `noSelectionExpression` being applied is not applied again;
//! - a group with such an expression filtered on its ordinal column alone is refused (whether
//!   that selects an item, or counts as filtered, is not documented).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use bicraft_dax::ast::Expr;
use bicraft_model::{DataType, SemanticModel};
use bicraft_vertipaq::CellValue;
use serde_json::Value;

use super::super::store::ColData;
use super::super::{Fail, Miss};
use super::{ColId, Engine, Env, FCtx, MeasureDef, RowB, Scope, TabId, V, arg, dax_error, unsupported};

/// Most calculation groups of a model the evaluator follows (one bit each in [`FCtx`]).
const MAX_GROUPS: usize = 64;

/// A calculation item.
pub(super) struct CalcItem {
    name: String,
    ordinal: i64,
    expr: Option<Rc<Expr>>,
    format: Option<Rc<Expr>>,
}

/// A calculation group table.
pub(super) struct CalcGroup {
    pub table: TabId,
    precedence: i64,
    /// The item column and the ordinal column.
    pub name_col: Option<ColId>,
    pub ord_col: Option<ColId>,
    /// In row order (ordinal order).
    items: Vec<CalcItem>,
    /// What applies while several items, or none that exists, are selected.
    multiple: Option<CalcItem>,
    /// What applies while the item column is not filtered.
    unfiltered: Option<CalcItem>,
}

/// What a calculation group applies to a measure reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Applies {
    Item(usize),
    Multiple,
    Unfiltered,
}

impl CalcGroup {
    fn applied(&self, a: Applies) -> Option<&CalcItem> {
        match a {
            Applies::Item(i) => self.items.get(i),
            Applies::Multiple => self.multiple.as_ref(),
            Applies::Unfiltered => self.unfiltered.as_ref(),
        }
    }
}

/// Whether the model gives a blank where several items are selected and the group has no
/// expression for it.
fn blank_when_several(model: &SemanticModel) -> bool {
    model
        .extra
        .get("selectionExpressionBehavior")
        .and_then(Value::as_str)
        .is_some_and(|b| b.eq_ignore_ascii_case("visual"))
}

impl CalcGroup {
    pub(super) fn precedence(&self) -> i64 {
        self.precedence
    }

    /// The item of this name.
    pub(super) fn item_named(&self, name: &str) -> Option<Applies> {
        let at = self.items.iter().position(|i| i.name.eq_ignore_ascii_case(name));
        at.map(Applies::Item)
    }

    /// The expression and the format string of `a`; `None`: the group has none such.
    pub(super) fn written(&self, a: Applies) -> Option<[Option<Rc<Expr>>; 2]> {
        self.applied(a).map(|i| [i.expr.clone(), i.format.clone()])
    }

    /// All that the group may apply.
    pub(super) fn every(&self) -> Vec<Applies> {
        let items = (0..self.items.len()).map(Applies::Item);
        items
            .chain([Applies::Multiple, Applies::Unfiltered])
            .filter(|a| self.applied(*a).is_some())
            .collect()
    }

    /// The expressions and format strings of the items, and of what applies without one.
    pub(super) fn expressions(&self) -> impl Iterator<Item = Rc<Expr>> + '_ {
        let items = self.items.iter().chain(&self.multiple).chain(&self.unfiltered);
        items.flat_map(|i| [i.expr.clone(), i.format.clone()]).flatten()
    }
}

/// The most combinations of items on a visual's axes the type of a measure is told under.
const MAX_TOLD: usize = 256;

/// The calculation items the measures of an expression are under, while its type is told.
#[derive(Default)]
pub(super) struct TypeItems {
    /// Their expressions, the last to apply first.
    items: Vec<Rc<Expr>>,
    /// How many of them are left to apply.
    pub left: usize,
    /// The measure selected, when the expression is of an item.
    pub selected: Option<Rc<MeasureDef>>,
    /// The types told, by measure and items left.
    pub told: HashMap<(String, usize), Option<DataType>>,
}

impl TypeItems {
    /// The item that applies first, and how many are left after it.
    pub fn next(&self) -> Option<(Rc<Expr>, usize)> {
        let rest = self.left.checked_sub(1)?;
        Some((self.items.get(rest)?.clone(), rest))
    }
}

fn parse(text: Option<&str>) -> Option<Rc<Expr>> {
    let (e, diags) = bicraft_dax::parse_expression(text?);
    let errors = diags.iter().any(|d| d.severity == bicraft_dax::Severity::Error);
    e.filter(|_| !errors).map(Rc::new)
}

/// The calculation groups of `model`; `col_id(table, column)` finds a column's id.
pub(super) fn load(model: &SemanticModel, col_id: impl Fn(&str, &str) -> Option<ColId>) -> Vec<CalcGroup> {
    let mut out = Vec::new();
    for (ti, t) in model.tables.iter().enumerate() {
        let Some(g) = t.extra.get("calculationGroup").and_then(Value::as_object) else {
            continue;
        };
        let source = |want: &str| {
            t.columns
                .iter()
                .find(|c| {
                    c.source_column
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(want))
                })
                .and_then(|c| col_id(&t.name, &c.name))
        };
        let mut items: Vec<CalcItem> = g
            .get("calculationItems")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|i| CalcItem {
                        name: i
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        ordinal: i.get("ordinal").and_then(Value::as_i64).unwrap_or(0),
                        expr: i
                            .get("expression")
                            .and_then(expression_text)
                            .and_then(|t| parse(Some(&crate::udf::expand_calls(model, &t)))),
                        format: format_expr(model, i.get("formatStringDefinition")),
                    })
                    .collect()
            })
            .unwrap_or_default();
        items.sort_by_key(|i| i.ordinal);
        let selection = |key: &str| {
            g.get(key).map(|d| CalcItem {
                name: String::new(),
                ordinal: 0,
                expr: d
                    .get("expression")
                    .and_then(expression_text)
                    .and_then(|t| parse(Some(&crate::udf::expand_calls(model, &t)))),
                format: format_expr(model, d.get("formatStringDefinition")),
            })
        };
        let blank = || CalcItem {
            name: String::new(),
            ordinal: 0,
            expr: parse(Some("BLANK()")),
            format: None,
        };
        out.push(CalcGroup {
            table: ti,
            precedence: g.get("precedence").and_then(Value::as_i64).unwrap_or(0),
            name_col: source("Name"),
            ord_col: source("Ordinal"),
            items,
            multiple: selection("multipleOrEmptySelectionExpression")
                .or_else(|| blank_when_several(model).then(blank)),
            unfiltered: selection("noSelectionExpression"),
        });
    }
    out
}

/// An expression as TMSL writes it: a string, or an array of lines.
pub(super) fn expression_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Array(lines) => Some(
            lines
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    }
}

/// The expression of a `formatStringDefinition`, the model's functions it calls expanded.
fn format_expr(model: &SemanticModel, definition: Option<&Value>) -> Option<Rc<Expr>> {
    let text = expression_text(definition?.get("expression")?)?;
    parse(Some(&crate::udf::expand_calls(model, &text)))
}

/// The dynamic format string expression of a model measure.
pub(super) fn measure_format_expr(model: &SemanticModel, m: &bicraft_model::Measure) -> Option<Expr> {
    format_expr(model, m.extra.get("formatStringDefinition")).map(|e| (*e).clone())
}

/// The items of the calculation group table `t`, in row order.
fn rows_of(t: &bicraft_model::Table) -> Option<Vec<(i64, &str)>> {
    let g = t.extra.get("calculationGroup")?;
    let mut rows: Vec<(i64, &str)> = g
        .get("calculationItems")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|i| {
            let name = i.get("name").and_then(Value::as_str).unwrap_or_default();
            (i.get("ordinal").and_then(Value::as_i64).unwrap_or(0), name)
        })
        .collect();
    rows.sort_by_key(|r| r.0);
    Some(rows)
}

/// How many rows the calculation group table `t` has; `None` for another table.
pub(in super::super) fn item_rows(t: &bicraft_model::Table) -> Option<usize> {
    rows_of(t).map(|r| r.len())
}

/// The item or ordinal column of the calculation group table `t`, built from its items as the
/// evaluator does: a visual orders the items by their ordinals with it. `None` for another table
/// or column.
pub(in super::super) fn item_column(t: &bicraft_model::Table, column: &str) -> Option<Result<ColData, Miss>> {
    let rows = rows_of(t)?;
    let c = t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(column))?;
    let source = c.source_column.as_deref()?;
    let values: Vec<CellValue> = if source.eq_ignore_ascii_case("Name") {
        rows.iter().map(|r| CellValue::Text(r.1.to_string())).collect()
    } else if source.eq_ignore_ascii_case("Ordinal") {
        rows.iter().map(|r| CellValue::Int(r.0)).collect()
    } else {
        return None;
    };
    Some(ColData::from_stored(values))
}

impl Engine<'_, '_> {
    pub(super) fn group_of_table(&self, t: TabId) -> Option<&CalcGroup> {
        self.groups.iter().find(|g| g.table == t)
    }

    /// Rows of a calculation group table (its items).
    pub(super) fn group_rows(&self, t: TabId) -> Option<usize> {
        self.group_of_table(t).map(|g| g.items.len())
    }

    /// The item or ordinal column of a calculation group table, built from its items.
    pub(super) fn group_col_data(&self, c: ColId) -> Option<Result<ColData, Fail>> {
        let g = self
            .groups
            .iter()
            .find(|g| g.name_col == Some(c) || g.ord_col == Some(c))?;
        let values: Vec<CellValue> = if g.name_col == Some(c) {
            g.items.iter().map(|i| CellValue::Text(i.name.clone())).collect()
        } else {
            g.items.iter().map(|i| CellValue::Int(i.ordinal)).collect()
        };
        Some(ColData::from_stored(values).map_err(Fail::Miss))
    }

    /// The groups whose tables have one of `cols`: a filter set or removed on them makes them
    /// apply again.
    pub(super) fn reset_groups(&self, fc: &mut FCtx, cols: &mut dyn Iterator<Item = ColId>) {
        if fc.applied == 0 {
            return;
        }
        for c in cols {
            let Some(t) = self.cols.get(c).map(|i| i.table) else {
                continue;
            };
            if let Some(i) = self.groups.iter().position(|g| g.table == t)
                && i < MAX_GROUPS
            {
                fc.applied &= !(1u64 << i);
            }
        }
    }

    /// [`reset_groups`](Self::reset_groups) of the groups a removal of the filters on `cols` (all
    /// when `None`) takes one from.
    pub(super) fn reset_unfiltered(&self, fc: &mut FCtx, cols: Option<&HashSet<ColId>>) {
        if fc.applied == 0 {
            return;
        }
        let taken: Vec<ColId> = fc
            .filters
            .iter()
            .flat_map(|f| f.cols.iter().copied())
            .filter(|c| cols.is_none_or(|l| l.contains(c)))
            .collect();
        self.reset_groups(fc, &mut taken.into_iter());
    }

    /// What applies to a measure reference in `fc`, highest precedence first.
    fn applicable(&mut self, fc: &FCtx) -> Result<Vec<(usize, Applies)>, Fail> {
        let mut out = Vec::new();
        for gi in 0..self.groups.len().min(MAX_GROUPS) {
            if fc.applied & (1u64 << gi) != 0 {
                continue;
            }
            let Some(nc) = self.groups.get(gi).and_then(|g| g.name_col) else {
                continue;
            };
            if !fc.filters.iter().any(|f| f.cols.contains(&nc)) {
                let Some(g) = self.groups.get(gi) else {
                    continue;
                };
                let expressions = g.unfiltered.is_some() || g.multiple.is_some();
                if expressions
                    && let Some(oc) = g.ord_col
                    && fc.filters.iter().any(|f| f.cols.contains(&oc))
                {
                    return unsupported(
                        "a filter on the ordinal column alone of a calculation group with selection expressions",
                    );
                }
                if g.unfiltered.is_some() {
                    out.push((gi, Applies::Unfiltered));
                }
                continue;
            }
            let codes = self.values_codes(fc, nc, false)?;
            let [code] = codes.as_slice() else {
                if self.groups.get(gi).is_some_and(|g| g.multiple.is_some()) {
                    out.push((gi, Applies::Multiple));
                }
                continue;
            };
            let V::Text(name) = self.value_of_code(nc, *code)? else {
                continue;
            };
            let Some(g) = self.groups.get(gi) else {
                continue;
            };
            if let Some(ii) = g.items.iter().position(|i| i.name.eq_ignore_ascii_case(&name)) {
                out.push((gi, Applies::Item(ii)));
            }
        }
        out.sort_by_key(|(gi, _)| std::cmp::Reverse(self.groups.get(*gi).map_or(0, |g| g.precedence)));
        Ok(out)
    }

    /// The items the measures read in `fc`, over the rows `rc`, are under.
    pub(super) fn type_items(&mut self, fc: &FCtx, rc: &[RowB]) -> TypeItems {
        let applied = if rc.is_empty() {
            self.applicable(fc)
        } else {
            self.transitioned(fc, rc).and_then(|fc| self.applicable(&fc))
        };
        // (an error is the evaluation's to report)
        self.type_items_of(applied.unwrap_or_default())
    }

    /// The expressions of `applied`, highest precedence first.
    pub(super) fn type_items_of(&self, applied: Vec<(usize, Applies)>) -> TypeItems {
        let items: Vec<Rc<Expr>> = applied
            .into_iter()
            .rev()
            .filter_map(|(gi, what)| self.groups.get(gi)?.applied(what)?.expr.clone())
            .collect();
        TypeItems {
            left: items.len(),
            items,
            selected: self.selected.last().cloned(),
            told: HashMap::new(),
        }
    }

    /// The type of the values a visual shows of the measure `m`, filtered by `fc` and grouped by the
    /// columns `by`: that under the calculation items in force. Under each item in turn, and none, of a
    /// group on an axis; `None` when they give several types, or are too many to tell.
    pub(super) fn shown_type(&mut self, m: &Rc<MeasureDef>, fc: &FCtx, by: &[ColId]) -> Option<DataType> {
        let mut all = vec![self.applicable(fc).unwrap_or_default()];
        for (gi, g) in self.groups.iter().enumerate().take(MAX_GROUPS) {
            if ![g.name_col, g.ord_col].iter().flatten().any(|c| by.contains(c)) {
                continue;
            }
            let expressions = [
                (&g.unfiltered, Applies::Unfiltered),
                (&g.multiple, Applies::Multiple),
            ];
            let mut each: Vec<Option<Applies>> = (0..g.items.len()).map(|i| Some(Applies::Item(i))).collect();
            each.push(None);
            each.extend(
                expressions
                    .iter()
                    .filter(|(e, _)| e.is_some())
                    .map(|(_, a)| Some(*a)),
            );
            if all.len().saturating_mul(each.len()) > MAX_TOLD {
                return None;
            }
            let under = |applied: &Vec<(usize, Applies)>, a: &Option<Applies>| {
                let mut out: Vec<_> = applied.iter().filter(|(i, _)| *i != gi).copied().collect();
                out.extend(a.map(|a| (gi, a)));
                out
            };
            all = all
                .iter()
                .flat_map(|applied| each.iter().map(move |a| under(applied, a)))
                .collect();
        }
        let mut told: Option<Option<DataType>> = None;
        for mut applied in all {
            applied
                .sort_by_key(|(gi, _)| std::cmp::Reverse(self.groups.get(*gi).map_or(0, |g| g.precedence)));
            let items = self.type_items_of(applied);
            let t = self.typing_under(items, &Env::new(), true, |eng| eng.type_under_items(m));
            if told.is_some_and(|x| x != t) {
                return None;
            }
            told = Some(t);
        }
        told.flatten()
    }

    /// `fc` with group `gi` consumed.
    fn consumed(fc: &FCtx, gi: usize) -> FCtx {
        let mut out = fc.child();
        out.applied |= 1u64 << gi;
        out
    }

    /// Evaluates `e` with `def` as the selected measure.
    pub(super) fn with_selected(
        &mut self,
        def: &Rc<MeasureDef>,
        e: &Expr,
        fc: &FCtx,
        s: &Scope,
    ) -> Result<V, Fail> {
        let env = Env::new();
        let inner = Scope {
            fc,
            rc: &[],
            env: &env,
            depth: s.depth.saturating_add(1),
            mdepth: s.mdepth.saturating_add(1),
        };
        self.selected.push(Rc::clone(def));
        let r = self.scalar(e, &inner);
        self.selected.pop();
        r
    }

    /// A measure reference in `fc` (row contexts already transitioned): the first applicable
    /// item with this measure selected, else the measure's own expression.
    pub(super) fn measure_with_items(
        &mut self,
        def: &Rc<MeasureDef>,
        fc: &FCtx,
        s: &Scope,
    ) -> Result<Option<V>, Fail> {
        if self.groups.is_empty() {
            return Ok(None);
        }
        let Some(&(gi, what)) = self.applicable(fc)?.first() else {
            return Ok(None);
        };
        let Some(expr) = self
            .groups
            .get(gi)
            .and_then(|g| g.applied(what))
            .map(|i| i.expr.clone())
        else {
            return Ok(None);
        };
        let Some(expr) = expr else {
            return unsupported("a calculation item, or a group's selection expression, that does not parse");
        };
        let fc2 = Self::consumed(fc, gi);
        self.with_selected(def, &expr, &fc2, s).map(Some)
    }

    /// The format string of measure `def` in `fc` (see the module notes).
    pub(super) fn format_of(&mut self, def: &Rc<MeasureDef>, fc: &FCtx, s: &Scope) -> Result<V, Fail> {
        let mut cur = fc.child();
        for (gi, what) in self.applicable(fc)? {
            let f = self
                .groups
                .get(gi)
                .and_then(|g| g.applied(what))
                .and_then(|i| i.format.clone());
            match f {
                Some(f) => {
                    let fc2 = Self::consumed(&cur, gi);
                    return self.with_selected(def, &f, &fc2, s);
                }
                None => cur.applied |= 1u64 << gi,
            }
        }
        match def.format_expr.clone() {
            // the measure's own dynamic format string sees the items applied
            Some(fe) => self.with_selected(def, &fe, fc, s),
            None => Ok(def.format.clone().map_or(V::Blank, V::Text)),
        }
    }

    /// `SELECTEDMEASURE`, `SELECTEDMEASURENAME`, `ISSELECTEDMEASURE`,
    /// `SELECTEDMEASUREFORMATSTRING`.
    pub(super) fn selected_measure(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        let Some(def) = self.selected.last().cloned() else {
            return dax_error(
                "there is no measure reference in the current context to be applied as SELECTEDMEASURE",
            );
        };
        match up {
            // a reference to the measure: a row context becomes filters, as for any other
            "SELECTEDMEASURE" => self.eval_measure(&def, s),
            "SELECTEDMEASURENAME" => Ok(V::Text(def.name.clone())),
            "SELECTEDMEASUREFORMATSTRING" => {
                let transitioned;
                let fc = if s.rc.is_empty() {
                    s.fc
                } else {
                    transitioned = self.transitioned(s.fc, s.rc)?;
                    &transitioned
                };
                self.format_of(&def, fc, s)
            }
            _ => {
                let mut hit = false;
                for i in 0..args.len() {
                    match arg(args, i) {
                        Some(Expr::Column { name, .. }) => hit |= name.eq_ignore_ascii_case(&def.name),
                        _ => return unsupported("ISSELECTEDMEASURE() of something other than a measure"),
                    }
                }
                Ok(V::Bool(hit))
            }
        }
    }
}
