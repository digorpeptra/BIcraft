//! Calculation groups and format strings in the DAX evaluator ([`super`]): `SELECTEDMEASURE`,
//! `SELECTEDMEASURENAME`, `ISSELECTEDMEASURE`, `SELECTEDMEASUREFORMATSTRING`, the rows of a
//! calculation group table, dynamic format strings and the `[_<measure> FormatString]`
//! references of Power BI's visual queries.
//!
//! Observed on the Analysis Services engine of Power BI Desktop 2.159 (corpus
//! `tests/dax_coverage`, see `docs/dev/dax-oracle.md`):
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
//! - `ALLSELECTED` sets no filter of its own, it keeps those from outside (its page,
//!   learn.microsoft.com/dax/allselected-function-dax): where it goes back to the item that is being applied, that item
//!   is not applied within itself (`DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALLSELECTED()))` chosen in a
//!   slicer is the share). Where it goes back to another item, that one applies. Not seen on the engine (G1062);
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
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_model::{DataType, SemanticModel};
use bicraft_vertipaq::CellValue;
use serde_json::Value;

use super::super::store::ColData;
use super::super::{Fail, Miss};
use super::{ColId, Engine, Env, FCtx, MeasureDef, RowB, Scope, TabId, V, arg, unsupported};

/// The calculation groups already applied in a filter context, by their place in `Engine::groups`: a bit each, the first 64
/// at hand, the others of a model that has more in as many words as the last of them needs (none empty at the end, so that
/// two equal sets are equal).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct AppliedGroups {
    first: u64,
    more: Option<Arc<Vec<u64>>>,
}

impl AppliedGroups {
    /// The word of the group `gi` among `more` (`None`: it is in `first`), and its bit.
    fn at(gi: usize) -> (Option<usize>, u64) {
        ((gi / 64).checked_sub(1), 1u64 << (gi % 64))
    }

    /// All of the `n` groups of a model.
    pub(super) fn every(n: usize) -> AppliedGroups {
        let mut all = AppliedGroups::default();
        (0..n).for_each(|gi| all.add(gi));
        all
    }

    pub(super) fn is_empty(&self) -> bool {
        self.first == 0 && self.more.is_none()
    }

    pub(super) fn has(&self, gi: usize) -> bool {
        let (word, bit) = Self::at(gi);
        let word = match word {
            None => Some(self.first),
            Some(w) => self.more.as_ref().and_then(|m| m.get(w).copied()),
        };
        word.is_some_and(|w| w & bit != 0)
    }

    pub(super) fn add(&mut self, gi: usize) {
        let (word, bit) = Self::at(gi);
        let Some(w) = word else {
            self.first |= bit;
            return;
        };
        let more = Arc::make_mut(self.more.get_or_insert_default());
        if more.len() <= w {
            more.resize(w.saturating_add(1), 0);
        }
        if let Some(x) = more.get_mut(w) {
            *x |= bit;
        }
    }

    fn remove(&mut self, gi: usize) {
        if !self.has(gi) {
            return;
        }
        let (word, bit) = Self::at(gi);
        let (Some(w), Some(more)) = (word, &mut self.more) else {
            self.first &= !bit;
            return;
        };
        let more = Arc::make_mut(more);
        if let Some(x) = more.get_mut(w) {
            *x &= !bit;
        }
        while more.last() == Some(&0) {
            more.pop();
        }
        if more.is_empty() {
            self.more = None;
        }
    }
}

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

/// The calculation groups that a filter context has applied, each with what it applied.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(super) struct Spent {
    /// Those that apply nothing more.
    now: AppliedGroups,
    /// What each applied last. It stays when `ALLSELECTED` goes back to the selection, so that the item chosen there is not
    /// applied within itself.
    of: Vec<(usize, Applies)>,
}

impl Spent {
    /// All of the `n` groups of a model.
    pub(super) fn every(n: usize) -> Spent {
        Spent {
            now: AppliedGroups::every(n),
            of: Vec::new(),
        }
    }

    /// Whether no group has applied anything.
    pub(super) fn is_empty(&self) -> bool {
        self.now.is_empty() && self.of.is_empty()
    }

    /// Whether the group `gi` applies nothing more.
    pub(super) fn holds(&self, gi: usize) -> bool {
        self.now.has(gi)
    }

    /// What is left to apply of `found`, what the filters select: not what `ALLSELECTED` gave back of what is being applied.
    /// Where it gave back another item of another group besides, no page says what the total is (G1062).
    pub(super) fn left_of(&self, found: Vec<(usize, Applies)>) -> Result<Vec<(usize, Applies)>, Fail> {
        let (again, left): (Vec<_>, Vec<_>) = found.into_iter().partition(|a| self.of.contains(a));
        if !again.is_empty() && left.iter().any(|(gi, _)| self.of.iter().any(|(g, _)| g == gi)) {
            return unsupported(
                "ALLSELECTED() in a calculation item, under an item of another calculation group that selects others: name in \
                 ALLSELECTED(…) the tables or columns of the total",
            );
        }
        Ok(left)
    }

    pub(super) fn take(&mut self, gi: usize, what: Applies) {
        self.free(gi);
        self.now.add(gi);
        self.of.push((gi, what));
    }

    /// A filter is set on the group `gi`, or taken from it.
    fn free(&mut self, gi: usize) {
        self.give_back(gi);
        self.of.retain(|(g, _)| *g != gi);
    }

    /// The group `gi` is filtered as it is around the visual or the iterator.
    fn give_back(&mut self, gi: usize) {
        self.now.remove(gi);
    }
}

/// The error of `SELECTEDMEASURE` where no calculation item applies.
pub(super) fn no_selected() -> Fail {
    Fail::dax("there is no measure reference in the current context to be applied as SELECTEDMEASURE")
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

    /// The name of the item that `a` is; empty for what applies without one.
    pub(super) fn name_of(&self, a: Applies) -> &str {
        self.applied(a).map_or("", |i| i.name.as_str())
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

/// The most `CALCULATE` one in another whose items a type is told under: items that choose each other have no type.
const MAX_CHOSEN: usize = 8;

/// The most combinations of items on a visual's axes the type of a measure is told under.
const MAX_TOLD: usize = 256;

/// The calculation items the measures of an expression are under, while its type is told.
#[derive(Default)]
pub(super) struct TypeItems {
    /// Their expressions, the last to apply first.
    items: Vec<Rc<Expr>>,
    /// Of which groups they are, in the same order.
    applied: Vec<(usize, Applies)>,
    /// The expression whose type is being told, of the item that applied last.
    current: Option<Rc<Expr>>,
    /// How many `CALCULATE` around have chosen other items.
    chosen: usize,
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

    /// Makes `item` the one whose expression is read; the one before.
    pub fn within(&mut self, item: Option<Rc<Expr>>) -> Option<Rc<Expr>> {
        std::mem::replace(&mut self.current, item)
    }
}

/// The text that `e` is written as.
fn written_text(e: &Expr) -> Option<&str> {
    match e {
        Expr::Str { value, .. } => Some(value),
        _ => None,
    }
}

/// Whether some part of `e` is one that `is` tells; `true` for one that nests too deeply.
fn mentions(e: &Expr, is: &dyn Fn(&Expr) -> bool, depth: usize) -> bool {
    let Some(d) = depth.checked_add(1).filter(|d| *d <= super::MAX_EXPR_DEPTH) else {
        return true;
    };
    is(e)
        || match e {
            Expr::Unary { operand, .. } => mentions(operand, is, d),
            Expr::Binary { lhs, rhs, .. } => mentions(lhs, is, d) || mentions(rhs, is, d),
            Expr::Call { args, .. } => args.iter().flatten().any(|a| mentions(a, is, d)),
            Expr::TableCtor { rows: items, .. }
            | Expr::Tuple { items, .. }
            | Expr::Chain { operands: items, .. } => items.iter().any(|a| mentions(a, is, d)),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().any(|b| mentions(&b.value, is, d)) || mentions(body, is, d)
            }
            _ => false,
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

/// Whether `written` is the name of the measure `def`, whichever of the model's and of a query's it is.
pub(super) fn one_name(written: &str, def: &str) -> bool {
    crate::dax_rename::without_models_mark(def)
        .eq_ignore_ascii_case(&crate::dax_rename::without_models_mark(written))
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
        if fc.applied.is_empty() {
            return;
        }
        for c in cols {
            let Some(t) = self.cols.get(c).map(|i| i.table) else {
                continue;
            };
            if let Some(i) = self.groups.iter().position(|g| g.table == t) {
                fc.applied.free(i);
            }
        }
    }

    /// The filters on `cols` (all when `None`) go back to those around the visual or the iterator (`ALLSELECTED`): a group
    /// among them applies again, unless it is by what it has applied already.
    pub(super) fn groups_back(&self, fc: &mut FCtx, cols: Option<&HashSet<ColId>>) {
        if fc.applied.is_empty() {
            return;
        }
        for (i, g) in self.groups.iter().enumerate() {
            let own = [g.name_col, g.ord_col];
            if cols.is_none_or(|l| own.iter().flatten().any(|c| l.contains(c))) {
                fc.applied.give_back(i);
            }
        }
    }

    /// [`reset_groups`](Self::reset_groups) of the groups a removal of the filters on `cols` (all
    /// when `None`) takes one from.
    pub(super) fn reset_unfiltered(&self, fc: &mut FCtx, cols: Option<&HashSet<ColId>>) {
        if fc.applied.is_empty() {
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
        for gi in 0..self.groups.len() {
            if fc.applied.holds(gi) {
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
        let mut out = fc.applied.left_of(out)?;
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
        let of = applied
            .into_iter()
            .rev()
            .filter_map(|(gi, what)| Some((self.groups.get(gi)?.applied(what)?.expr.clone()?, (gi, what))));
        let (items, applied): (Vec<Rc<Expr>>, Vec<(usize, Applies)>) = of.unzip();
        TypeItems {
            left: items.len(),
            items,
            applied,
            current: None,
            chosen: 0,
            selected: self.selected.last().cloned(),
            told: HashMap::new(),
        }
    }

    /// The type of `CALCULATE` over `args`: that of its expression under the items that its filters choose, the same under each of those
    /// they may choose. `None`: not known.
    pub(super) fn type_calculated(&mut self, args: &[Option<Expr>], depth: usize) -> Option<DataType> {
        let body = args.first()?.as_ref()?;
        let left = self.under_items.left;
        let own: Vec<(usize, Applies)> = self.under_items.applied.iter().take(left).copied().collect();
        // (what applies, one for each choice of items: `None` of a group, nothing of it does)
        let mut all = vec![own];
        let mut changed = false;
        for f in args.iter().skip(1).flatten() {
            for gi in 0..self.groups.len() {
                let Some(choices) = self.chooses_items(f, gi) else {
                    continue;
                };
                if all.len().saturating_mul(choices.len()) > MAX_TOLD {
                    return None;
                }
                let under = |applied: &Vec<(usize, Applies)>, what: &Option<Applies>| {
                    let mut out: Vec<_> = applied.iter().filter(|(i, _)| *i != gi).copied().collect();
                    out.extend(what.map(|what| (gi, what)));
                    out
                };
                all = (all.iter())
                    .flat_map(|applied| choices.iter().map(move |what| under(applied, what)))
                    .collect();
                changed = true;
            }
        }
        if !changed {
            return self.static_type(body, depth);
        }
        let chosen = self.under_items.chosen.saturating_add(1);
        if chosen > MAX_CHOSEN {
            return None;
        }
        let mut told: Option<DataType> = None;
        for mut applied in all {
            // (an item is not applied within itself)
            let current = self.under_items.current.clone();
            applied.retain(|(gi, what)| {
                let of = self.groups.get(*gi).and_then(|g| g.applied(*what)?.expr.as_ref());
                !matches!((of, &current), (Some(a), Some(b)) if Rc::ptr_eq(a, b))
            });
            applied
                .sort_by_key(|(gi, _)| std::cmp::Reverse(self.groups.get(*gi).map_or(0, |g| g.precedence)));
            let mut items = self.type_items_of(applied);
            items.selected.clone_from(&self.under_items.selected);
            items.current = current;
            items.chosen = chosen;
            let around = std::mem::replace(&mut self.under_items, items);
            let t = self.static_type(body, depth);
            self.under_items = around;
            if t.is_none() || told.is_some_and(|x| Some(x) != t) {
                return None;
            }
            told = t;
        }
        told
    }

    /// What of the calculation group `gi` may apply under the filter argument `f` of a `CALCULATE`: one of these. `None`: the filter
    /// is not on the group.
    fn chooses_items(&self, f: &Expr, gi: usize) -> Option<Vec<Option<Applies>>> {
        let g = self.groups.get(gi)?;
        let own = |e: &Expr| match e {
            Expr::Column {
                table: Some(t), name, ..
            } => (self.col_id(t, name)).is_some_and(|c| Some(c) == g.name_col || Some(c) == g.ord_col),
            Expr::Name { name, .. } => self.table_id(name) == Some(g.table),
            _ => false,
        };
        // (what applies while no item is chosen, and while several are)
        let none = g.unfiltered.as_ref().map(|_| Applies::Unfiltered);
        let several = g.multiple.as_ref().map(|_| Applies::Multiple);
        if let Expr::Call { name, args, .. } = f
            && ["ALL", "REMOVEFILTERS"]
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n))
        {
            let all = args.is_empty() || args.iter().flatten().any(own);
            return all.then(|| vec![none]);
        }
        if !mentions(f, &own, 0) {
            return None;
        }
        let is_name = |c: &Expr| match c {
            Expr::Column {
                table: Some(t), name, ..
            } => (self.col_id(t, name)).is_some_and(|c| Some(c) == g.name_col),
            _ => false,
        };
        // the names listed, where they are written
        let listed: Option<Vec<&str>> = match f {
            Expr::Binary { op, lhs, rhs, .. } => match (op.as_str(), lhs.as_ref(), rhs.as_ref()) {
                ("=" | "==", c, Expr::Str { value, .. }) | ("=" | "==", Expr::Str { value, .. }, c)
                    if is_name(c) =>
                {
                    Some(vec![value.as_str()])
                }
                (op, c, Expr::TableCtor { rows, .. }) if op.eq_ignore_ascii_case("IN") && is_name(c) => {
                    rows.iter().map(written_text).collect()
                }
                _ => None,
            },
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("TREATAS") => match args.as_slice() {
                [Some(Expr::TableCtor { rows, .. }), Some(c)] if is_name(c) => {
                    rows.iter().map(written_text).collect()
                }
                _ => None,
            },
            _ => None,
        };
        let Some(listed) = listed else {
            // (any of them, several or none)
            let items = (0..g.items.len()).map(|i| Some(Applies::Item(i)));
            return Some(items.chain([None, none, several]).collect());
        };
        let mut found: Vec<usize> = (listed.iter())
            .filter_map(|n| g.items.iter().position(|i| i.name.eq_ignore_ascii_case(n)))
            .collect();
        found.sort_unstable();
        found.dedup();
        Some(vec![match found.as_slice() {
            [one] => Some(Applies::Item(*one)),
            _ => several,
        }])
    }

    /// The type of the values a visual shows of the measure `m`, filtered by `fc` and grouped by the
    /// columns `by`: that under the calculation items in force. Under each item in turn, and none, of a
    /// group on an axis; `None` when they give several types, or are too many to tell.
    pub(super) fn shown_type(&mut self, m: &Rc<MeasureDef>, fc: &FCtx, by: &[ColId]) -> Option<DataType> {
        let mut all = vec![self.applicable(fc).unwrap_or_default()];
        for (gi, g) in self.groups.iter().enumerate() {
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

    /// `fc` with group `gi` consumed, `what` applied.
    fn consumed(fc: &FCtx, gi: usize, what: Applies) -> FCtx {
        let mut out = fc.child();
        out.applied.take(gi, what);
        out
    }

    /// Evaluates `e` with `def` as the selected measure.
    #[track_caller]
    pub(super) fn with_selected(
        &mut self,
        def: &Rc<MeasureDef>,
        e: &Expr,
        fc: &FCtx,
        s: &Scope,
    ) -> Result<V, Fail> {
        let door = self.enter();
        let r = self.with_selected_inside(def, e, fc, s);
        self.leave(door);
        r
    }

    fn with_selected_inside(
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
        self.selected_in.push(fc.child());
        let r = self.scalar(e, &inner);
        self.selected.pop();
        self.selected_in.pop();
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
        let fc2 = Self::consumed(fc, gi, what);
        self.with_selected(def, &expr, &fc2, s).map(Some)
    }

    /// The format string of measure `def` in `fc` (see the module notes).
    #[track_caller]
    pub(super) fn format_of(&mut self, def: &Rc<MeasureDef>, fc: &FCtx, s: &Scope) -> Result<V, Fail> {
        let door = self.enter();
        let r = self.format_of_inside(def, fc, s);
        self.leave(door);
        r
    }

    fn format_of_inside(&mut self, def: &Rc<MeasureDef>, fc: &FCtx, s: &Scope) -> Result<V, Fail> {
        let mut cur = fc.child();
        for (gi, what) in self.applicable(fc)? {
            let f = self
                .groups
                .get(gi)
                .and_then(|g| g.applied(what))
                .and_then(|i| i.format.clone());
            match f {
                Some(f) => {
                    let fc2 = Self::consumed(&cur, gi, what);
                    return self.with_selected(def, &f, &fc2, s);
                }
                None => cur.applied.take(gi, what),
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
            return Err(no_selected());
        };
        match up {
            // a reference to the measure: a row context becomes filters, as for any other
            "SELECTEDMEASURE" => self.eval_measure(&def, s),
            "SELECTEDMEASURENAME" => Ok(V::Text(crate::dax_rename::without_models_mark(&def.name).into())),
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
                        Some(Expr::Column { name, .. }) => hit |= one_name(name, &def.name),
                        _ => return unsupported("ISSELECTEDMEASURE() of something other than a measure"),
                    }
                }
                Ok(V::Bool(hit))
            }
        }
    }
}
