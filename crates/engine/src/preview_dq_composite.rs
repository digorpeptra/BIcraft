//! Measures made of several aggregates of a DirectQuery table, answered from its groups (G10,
//! BIcraft's own design, `preview_dq_agg.rs` and docs/formats/model-objects.md "Composite
//! measures from the groups"): `DIVIDE([Amount], [Units])`, `[Amount] - [Cost]`,
//! `CALCULATE([Amount], Product[Category] = "Bikes")`, last year's value, a share of `ALL`.
//!
//! Role: convert measure query (direct-query)
//!
//! [`read`] takes a measure apart. Its **leaves** are the aggregates `preview_dq_agg.rs` reads
//! from hidden columns of the groups (`SUM(t[c])`, `COUNTROWS(t)`, `SUMX(t, …)`, …); each is
//! replaced where it stands in the measure's text and the rest of the text is evaluated as it is,
//! over the copy of the model that holds the groups. The answer is the rows' as long as the
//! rest of the text reads the DirectQuery table only through what the groups keep: the filter
//! context, and columns that are keys of the groups. So the rest may only hold functions of
//! [`FUNCTIONS`] (none sees how many rows a table has, but of a dimension, which is read whole),
//! and never names the DirectQuery table itself, except to remove its filters (`ALL(t)` as an
//! argument of `CALCULATE`). Every column it names becomes a key of the groups or a column read of
//! its dimension.
//!
//! A measure that is blank wherever its leaves are ([`Composite::strict`]) and names no column
//! has a value only for the combinations the groups hold, as a lone aggregate; any other
//! (`[Units] + 0`, a `CALCULATE`, a comparison) may have one for a dimension row no group names,
//! so the visual's dimensions are then read whole.

use bicraft_dax::Span;
use bicraft_dax::ast::Expr;
use bicraft_model::NameCase;
use bicraft_model::{SemanticModel, Table};

use super::super::super::general::Interval;
use super::{COMBINATIONS, MEAN, Simple, activated, data_column, iterator_of, model_table, simple};

/// Deepest expression, and longest chain of measures, taken apart.
const MAX_DEPTH: usize = 64;
/// Most leaves of one visual's measures.
const MAX_LEAVES: usize = 256;

/// Functions whose value depends on their arguments, the filter context and the rows of
/// dimensions only.
const FUNCTIONS: &[&str] = &[
    // scalars
    "ABS",
    "AND",
    "BLANK",
    "CEILING",
    "COALESCE",
    "CONCATENATE",
    "CURRENCY",
    "DATE",
    "DAY",
    "DIVIDE",
    "EDATE",
    "EOMONTH",
    "EXP",
    "FALSE",
    "FLOOR",
    "FORMAT",
    "IF",
    "INT",
    "ISBLANK",
    "LN",
    "LOG",
    "LOG10",
    "MAX",
    "MIN",
    "MOD",
    "MONTH",
    "NOT",
    "OR",
    "POWER",
    "QUOTIENT",
    "ROUND",
    "ROUNDDOWN",
    "ROUNDUP",
    "SIGN",
    "SQRT",
    "SWITCH",
    "TRUE",
    "TRUNC",
    "YEAR",
    // the filter context
    "ALL",
    "ALLEXCEPT",
    "ALLNOBLANKROW",
    "ALLSELECTED",
    "CALCULATE",
    "CALCULATETABLE",
    "DISTINCT",
    "FILTER",
    "FILTERS",
    "HASONEFILTER",
    "HASONEVALUE",
    "ISCROSSFILTERED",
    "ISFILTERED",
    "ISINSCOPE",
    "KEEPFILTERS",
    "REMOVEFILTERS",
    "SELECTEDVALUE",
    "VALUES",
    // over the rows of dimensions and the values of columns
    "AVERAGE",
    "AVERAGEX",
    "COUNT",
    "COUNTA",
    "COUNTROWS",
    "COUNTX",
    "CROSSJOIN",
    "DISTINCTCOUNT",
    "MAXX",
    "MINX",
    "RANKX",
    "SUM",
    "SUMX",
    "TOPN",
    // time intelligence
    "DATEADD",
    "DATESBETWEEN",
    "DATESINPERIOD",
    "DATESMTD",
    "DATESQTD",
    "DATESYTD",
    "ENDOFMONTH",
    "ENDOFQUARTER",
    "ENDOFYEAR",
    "FIRSTDATE",
    "LASTDATE",
    "NEXTDAY",
    "NEXTMONTH",
    "NEXTQUARTER",
    "NEXTYEAR",
    "PARALLELPERIOD",
    "PREVIOUSDAY",
    "PREVIOUSMONTH",
    "PREVIOUSQUARTER",
    "PREVIOUSYEAR",
    "SAMEPERIODLASTYEAR",
    "STARTOFMONTH",
    "STARTOFQUARTER",
    "STARTOFYEAR",
    "TOTALMTD",
    "TOTALQTD",
    "TOTALYTD",
];

/// The functions that also answer over the groups when these are the table's different rows, each as many times as the table
/// holds it ([`Reading::Rows`]), or when they read which values there are and not how many rows.
const MORE_FUNCTIONS: &[&str] = &[
    "ADDCOLUMNS",
    "CONCATENATEX",
    "CONTAINSSTRING",
    "DATEDIFF",
    "DISTINCTCOUNTNOBLANK",
    "ERROR",
    "EXACT",
    "EXCEPT",
    "FIND",
    "FIRSTNONBLANK",
    "FIRSTNONBLANKVALUE",
    "GENERATE",
    "GEOMEAN",
    "GEOMEANX",
    "INTERSECT",
    "ISEMPTY",
    "ISNUMBER",
    "ISTEXT",
    "LASTNONBLANK",
    "LASTNONBLANKVALUE",
    "LEFT",
    "LEN",
    "LOWER",
    "MEDIAN",
    "MEDIANX",
    "MID",
    "PERCENTILE.EXC",
    "PERCENTILE.INC",
    "PERCENTILEX.EXC",
    "PERCENTILEX.INC",
    "PRODUCT",
    "PRODUCTX",
    "QUARTER",
    "RELATED",
    "RIGHT",
    "SEARCH",
    "SELECTCOLUMNS",
    "STDEV.P",
    "STDEV.S",
    "STDEVX.P",
    "STDEVX.S",
    "SUBSTITUTE",
    "SUMMARIZE",
    "TREATAS",
    "TRIM",
    "UNION",
    "UPPER",
    "VALUE",
    "VAR.P",
    "VAR.S",
    "VARX.P",
    "VARX.S",
    "WEEKDAY",
    "WEEKNUM",
];

/// The statistics of a column that depend on how many rows have each value, blank where no row has one.
pub(super) const STATISTICS: &[&str] = &[
    "GEOMEAN",
    "MEDIAN",
    "PERCENTILE.EXC",
    "PERCENTILE.INC",
    "PRODUCT",
    "STDEV.P",
    "STDEV.S",
    "VAR.P",
    "VAR.S",
];

/// The functions that evaluate an argument after the first in the row context of the table the first gives.
const OF_ROWS: &[&str] = &[
    "ADDCOLUMNS",
    "AVERAGEX",
    "CONCATENATEX",
    "COUNTX",
    "FILTER",
    "GENERATE",
    "GEOMEANX",
    "MAXX",
    "MEDIANX",
    "MINX",
    "PERCENTILEX.EXC",
    "PERCENTILEX.INC",
    "PRODUCTX",
    "RANKX",
    "SELECTCOLUMNS",
    "STDEVX.P",
    "STDEVX.S",
    "SUMMARIZE",
    "SUMX",
    "VARX.P",
    "VARX.S",
];

/// The functions that compare whole rows, or list them: two rows the columns read do not tell apart are two rows of the table.
const WHOLE_ROWS: &[&str] = &[
    "CONCATENATEX",
    "DISTINCT",
    "EXCEPT",
    "INTERSECT",
    "RANKX",
    "TOPN",
    "UNION",
    "VALUES",
];

/// The functions that compute a value from others, and those that move a period by whole ones.
const MOVING: &[&str] = &[
    "ABS",
    "BLANK",
    "COALESCE",
    "CURRENCY",
    "DATEADD",
    "DIVIDE",
    "IF",
    "INT",
    "ISBLANK",
    "NEXTMONTH",
    "NEXTQUARTER",
    "NEXTYEAR",
    "PARALLELPERIOD",
    "PREVIOUSMONTH",
    "PREVIOUSQUARTER",
    "PREVIOUSYEAR",
    "ROUND",
    "SAMEPERIODLASTYEAR",
];

/// The functions of the dates.
const OF_DATES: &[&str] = &[
    "DATEADD",
    "DATESBETWEEN",
    "DATESINPERIOD",
    "DATESMTD",
    "DATESQTD",
    "DATESYTD",
    "ENDOFMONTH",
    "ENDOFQUARTER",
    "ENDOFYEAR",
    "FIRSTDATE",
    "LASTDATE",
    "NEXTDAY",
    "NEXTMONTH",
    "NEXTQUARTER",
    "NEXTYEAR",
    "PARALLELPERIOD",
    "PREVIOUSDAY",
    "PREVIOUSMONTH",
    "PREVIOUSQUARTER",
    "PREVIOUSYEAR",
    "SAMEPERIODLASTYEAR",
    "STARTOFMONTH",
    "STARTOFQUARTER",
    "STARTOFYEAR",
    "TOTALMTD",
    "TOTALQTD",
    "TOTALYTD",
];

/// How far the measures of a visual are taken apart, each way after the one before it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Reading {
    /// Into aggregates, and functions that do not see the rows of the DirectQuery table.
    #[default]
    Groups,
    /// Functions that see them too: the groups stand for all the rows.
    Rows,
    /// The iterators over the table as well, whose expression the source does not compute.
    Iterated,
}

/// The bare words some of [`FUNCTIONS`] take as arguments.
const KEYWORDS: &[&str] = &["DAY", "MONTH", "QUARTER", "YEAR", "ASC", "DESC", "DENSE", "SKIP"];

/// The filter modifiers of `CALCULATE`: as its arguments they only remove filters, so a column
/// or table they name that nothing else reads carries no filter and needs no reading.
const REMOVERS: &[&str] = &[
    "ALL",
    "ALLEXCEPT",
    "ALLNOBLANKROW",
    "ALLSELECTED",
    "REMOVEFILTERS",
];

/// One aggregate of a measure: where it stands in the measure's text, and what it reads.
#[derive(Debug, PartialEq)]
pub(super) struct Leaf {
    /// The measure, by its place in [`Composite::measures`].
    pub measure: usize,
    pub span: Span,
    pub simple: Simple,
}

/// A function that gives the dates of a column moved by a period: `SAMEPERIODLASTYEAR(d[c])`, `DATEADD(d[c], -1, MONTH)`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shift<'m> {
    pub function: String,
    pub dates: (&'m Table, String),
    pub by: (i64, Interval),
}

/// The measures of a visual taken apart.
#[derive(Debug, Default)]
pub(super) struct Composite<'m> {
    /// The measures the visual names and those they reach: (name, expression).
    pub measures: Vec<(&'m str, &'m str)>,
    pub leaves: Vec<Leaf>,
    /// The columns the rest of the measures names.
    pub columns: Vec<(&'m Table, String)>,
    /// The tables it names.
    pub tables: Vec<&'m Table>,
    /// The tables whose rows, or their number, it may read: none may be the DirectQuery table.
    pub rows: Vec<&'m Table>,
    /// The tables whose rows are only filters or combinations of columns: how many are alike is not seen.
    pub sets: Vec<&'m Table>,
    /// The tables of whose rows one is turned into filters (a measure in its row context), or compared whole: the
    /// rows alike in the columns read would be one.
    pub told_apart: Vec<&'m Table>,
    /// Whether the rest of the measures only computes, removes filters, or moves those of the dates by a period: such a
    /// value is that of another cell the visual may have.
    pub moved: bool,
    /// The periods its functions move the dates by.
    pub shifts: Vec<Shift<'m>>,
    /// The table of each call of such a function.
    moves: Vec<&'m Table>,
    /// Whether another function of the dates is called: the days it reads are not told.
    pub dates_read: bool,
    /// How far the measures are taken apart.
    reading: Reading,
    /// The columns the measures name themselves (`ADDCOLUMNS(…, "x", …)`).
    named: Vec<String>,
    /// Whether calculation items may change the measures: none is then the aggregate its expression is.
    pub itemed: bool,
    /// Whether every measure the visual names is blank where its leaves are and is made of them
    /// and constants only: it has no value outside the groups.
    pub strict: bool,
    /// The table whose aggregates are leaves (`None`: any).
    fact: Option<&'m Table>,
    /// Whether each measure is, once read (`None`: being read, a cycle).
    known: Vec<Option<bool>>,
}

/// The measures `named` (name, expression) taken apart, the aggregates of `fact` their leaves
/// (`None`: of any table); `None` when one holds what the groups cannot answer. `formats`: the
/// format string expressions read with them (`preview_dq_formats.rs`), which add no value.
pub(super) fn read<'m>(
    model: &'m SemanticModel,
    named: &[(&'m str, &'m str)],
    formats: &[(&'m str, &'m str)],
    fact: Option<&'m Table>,
    reading: Reading,
) -> Option<Composite<'m>> {
    let mut c = Composite {
        strict: true,
        moved: true,
        fact,
        reading,
        ..Composite::default()
    };
    for (name, expr) in named {
        let strict = c.measure(model, name, expr, 0)?;
        c.strict &= strict;
    }
    for (name, expr) in formats {
        c.measure(model, name, expr, 0)?;
    }
    c.strict &= c.columns.is_empty() && c.tables.is_empty() && c.rows.is_empty() && c.sets.is_empty();
    Some(c)
}

/// The tables the leaves of `c` aggregate, each once.
pub(super) fn aggregated<'m>(model: &'m SemanticModel, c: &Composite<'m>) -> Option<Vec<&'m Table>> {
    let mut tables: Vec<&'m Table> = Vec::new();
    for l in &c.leaves {
        let t = model_table(model, &l.simple.table)?;
        if !tables.iter().any(|x| std::ptr::eq(*x, t)) {
            tables.push(t);
        }
    }
    Some(tables)
}

/// The table among those the leaves of `c` aggregate that every other one is a dimension of
/// (`reaches`); `Some(None)` when they aggregate one table or none, `None` when there is no such
/// table (several facts).
pub(super) fn fact<'m>(
    model: &'m SemanticModel,
    c: &Composite<'m>,
    reaches: impl Fn(&'m Table, &'m Table) -> bool,
) -> Option<Option<&'m Table>> {
    let tables = aggregated(model, c)?;
    if tables.len() < 2 {
        return Some(None);
    }
    let top = |t: &&'m Table| tables.iter().all(|d| std::ptr::eq(*d, *t) || reaches(t, d));
    tables.iter().copied().find(|t| top(t)).map(Some)
}

/// Where an expression stands: the variables in scope (lower-cased) and whether each is blank
/// where the leaves are, the measure it belongs to and its text.
#[derive(Clone)]
struct At<'a, 'm> {
    vars: Vec<(String, bool)>,
    /// The tables whose rows each variable that holds one has, by its name.
    held: Vec<(String, Vec<&'m Table>)>,
    /// The tables with a row context here.
    rows: Vec<&'m Table>,
    measure: usize,
    text: &'a str,
    depth: usize,
}

/// Whether `a op b` is blank, its sides being blank or not.
fn blank_result(op: &str, a: bool, b: bool) -> bool {
    match op {
        "+" | "-" => a && b,
        "*" => a || b,
        "/" => a,
        _ => false,
    }
}

impl<'m> Composite<'m> {
    /// The leaf measure `name` is, when it is one aggregate and nothing else.
    pub(super) fn lone(&self, name: &str) -> Option<usize> {
        if self.itemed {
            return None;
        }
        let i = self.measures.iter().position(|(n, _)| n.same_name(name))?;
        let (_, e) = self.measures.get(i)?;
        let start = e.len().checked_sub(e.trim_start().len())?;
        let end = e.trim_end().len();
        self.leaves
            .iter()
            .position(|l| l.measure == i && l.span.start == start && l.span.end == end)
    }

    /// The measures with the leaves `edits` names (its place, its new expression) replaced: (name,
    /// new expression).
    pub(super) fn rewritten(&self, edits: &[&(usize, String)]) -> Option<Vec<(&'m str, String)>> {
        let mut out = Vec::new();
        for (i, (name, expr)) in self.measures.iter().enumerate() {
            let mut here: Vec<(Span, &str)> = edits
                .iter()
                .filter_map(|(at, new)| Some((self.leaves.get(*at)?, new.as_str())))
                .filter(|(l, _)| l.measure == i)
                .map(|(l, new)| (l.span, new))
                .collect();
            if here.is_empty() {
                continue;
            }
            // leaves never nest: each starts after the one before it ends
            here.sort_by_key(|(s, _)| s.start);
            let mut text = String::with_capacity(expr.len());
            let mut done = 0usize;
            for (span, new) in here {
                text.push_str(expr.get(done..span.start)?);
                text.push('(');
                text.push_str(new);
                text.push(')');
                done = span.end;
            }
            text.push_str(expr.get(done..)?);
            out.push((*name, text));
        }
        Some(out)
    }

    /// Reads measure `name`; whether it is blank where its leaves are.
    fn measure(
        &mut self,
        model: &'m SemanticModel,
        name: &'m str,
        expr: &'m str,
        depth: usize,
    ) -> Option<bool> {
        if let Some(i) = self.measures.iter().position(|(n, _)| *n == name) {
            return *self.known.get(i)?;
        }
        if depth > MAX_DEPTH {
            return None;
        }
        let measure = self.measures.len();
        self.measures.push((name, expr));
        self.known.push(None);
        let (Some(e), diags) = bicraft_dax::parse_expression(expr) else {
            return None;
        };
        if !diags.is_empty() {
            return None;
        }
        let at = At {
            vars: Vec::new(),
            held: Vec::new(),
            rows: Vec::new(),
            measure,
            text: expr,
            depth,
        };
        let strict = self.walk(model, &e, &at)?;
        *self.known.get_mut(measure)? = Some(strict);
        Some(strict)
    }

    /// Reads `e`; whether it is blank where the leaves are.
    fn walk(&mut self, model: &'m SemanticModel, e: &Expr, at: &At<'_, 'm>) -> Option<bool> {
        if at.depth > MAX_DEPTH {
            return None;
        }
        let mut below = at.clone();
        below.depth = at.depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => Some(false),
            Expr::Unary { op, operand, .. } => {
                let blank = self.walk(model, operand, &below)?;
                Some(blank && op == "-")
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let a = self.walk(model, lhs, &below)?;
                let b = self.walk(model, rhs, &below)?;
                Some(blank_result(op, a, b))
            }
            Expr::Chain { ops, operands, .. } => {
                let mut rest = operands.iter();
                let mut a = self.walk(model, rest.next()?, &below)?;
                for (op, rhs) in ops.iter().zip(rest) {
                    a = blank_result(op, a, self.walk(model, rhs, &below)?);
                }
                Some(a)
            }
            Expr::Var { bindings, body, .. } => {
                for b in bindings {
                    let blank = self.walk(model, &b.value, &below)?;
                    let of = rows_in(model, &b.value, &below);
                    below.vars.push((b.name.to_lowercase(), blank));
                    below.held.push((b.name.to_lowercase(), of));
                }
                self.walk(model, body, &below)
            }
            Expr::TableCtor { rows: items, .. } | Expr::Tuple { items, .. } => {
                for x in items {
                    self.walk(model, x, &below)?;
                }
                Some(false)
            }
            Expr::Name { name, quoted, .. } => {
                let lower = name.to_lowercase();
                if !quoted && let Some((_, blank)) = at.vars.iter().rev().find(|(n, _)| *n == lower) {
                    return Some(*blank);
                }
                if let Some(t) = model_table(model, name) {
                    self.rows.push(t);
                    return Some(false);
                }
                (!quoted && KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(name))).then_some(false)
            }
            Expr::Column {
                variation: Some(_), ..
            } => None,
            Expr::Column { table, name, .. } => {
                let home = match table {
                    Some(t) => Some(model_table(model, t)?),
                    None => None,
                };
                // a column first when its table is named, a measure otherwise
                if let Some(t) = home
                    && t.columns.iter().any(|c| c.name.same_name(name))
                {
                    data_column(t, name)?;
                    self.columns.push((t, name.clone()));
                    return Some(false);
                }
                let m = model
                    .tables
                    .iter()
                    .flat_map(|t| t.measures.iter())
                    .find(|m| m.name.same_name(name));
                let Some(m) = m else {
                    // a column a measure names itself
                    let own = home.is_none() && self.named.iter().any(|n| n.same_name(name));
                    return own.then_some(false);
                };
                self.told_apart.extend(&at.rows);
                self.measure(model, &m.name, &m.expression, below.depth)
            }
            Expr::Call { name, args, span, .. } => {
                let text = at.text.get(span.start..span.end)?;
                let iterated = self.reading == Reading::Iterated && iterator_of(e).is_some();
                let over = |e| {
                    (self.reading == Reading::Groups)
                        .then(|| combinations(model, e))
                        .flatten()
                };
                if let Some(simple) = leaf(text, e).filter(|_| !iterated).or_else(|| over(e))
                    && !simple.table.is_empty()
                    && self.fact.is_none_or(|f| f.name.same_name(&simple.table))
                    && !at.vars.iter().any(|(n, _)| *n == simple.table.to_lowercase())
                {
                    if self.leaves.len() >= MAX_LEAVES {
                        return None;
                    }
                    if simple.activates.is_some() {
                        self.told_apart.extend(&at.rows);
                    }
                    self.leaves.push(Leaf {
                        measure: at.measure,
                        span: *span,
                        simple,
                    });
                    return Some(true);
                }
                match (name.to_ascii_uppercase().as_str(), args.iter().flatten().next()) {
                    // in a calculation item: a reference to the measure
                    ("SELECTEDMEASURE", None) => {
                        self.told_apart.extend(&at.rows);
                        Some(true)
                    }
                    ("SELECTEDMEASURENAME" | "SELECTEDMEASUREFORMATSTRING", None) => Some(false),
                    // (the measures it names are not read)
                    ("ISSELECTEDMEASURE", Some(_)) => Some(false),
                    (func, _) => self.call(model, func, args, &below),
                }
            }
        }
    }

    /// How many calls of its functions move the dates of `t` ([`Shift`]).
    pub(super) fn shifts_read(&self, t: &Table) -> usize {
        self.moves.iter().filter(|x| std::ptr::eq(**x, t)).count()
    }

    /// Reads a call of `func` that is no leaf.
    fn call(
        &mut self,
        model: &'m SemanticModel,
        func: &str,
        args: &[Option<Expr>],
        at: &At<'_, 'm>,
    ) -> Option<bool> {
        if !FUNCTIONS.contains(&func) && !(self.reading > Reading::Groups && MORE_FUNCTIONS.contains(&func)) {
            return None;
        }
        // `COUNTROWS()` counts the measure's own table, which its text does not name
        if func == "COUNTROWS" && args.iter().all(Option::is_none) {
            return None;
        }
        if let Some(shift) = shift(model, func, args) {
            self.moves.push(shift.dates.0);
            if !self.shifts.contains(&shift) {
                self.shifts.push(shift);
            }
        } else {
            self.dates_read |= OF_DATES.contains(&func);
        }
        let modifies = matches!(func, "CALCULATE" | "CALCULATETABLE");
        self.moved &= modifies || MOVING.contains(&func);
        let mut blank: Vec<bool> = Vec::with_capacity(args.len());
        let first = args.first().and_then(Option::as_ref);
        let source = first.map(|e| rows_in(model, e, at)).unwrap_or_default();
        if modifies {
            self.told_apart.extend(&at.rows);
        }
        if WHOLE_ROWS.contains(&func) {
            for a in args.iter().flatten() {
                self.told_apart.extend(rows_in(model, a, at));
            }
        }
        let mut inner = at.clone();
        if OF_ROWS.contains(&func) {
            inner.rows.extend(source);
        }
        for (i, a) in args.iter().enumerate() {
            let Some(a) = a else {
                blank.push(true);
                continue;
            };
            self.moved &= !modifies || i == 0 || matches!(a, Expr::Call { .. });
            // a filter keeps the rows, however many are alike; so does a list of combinations
            if self.reading > Reading::Groups && ((modifies && i > 0) || (func == "SUMMARIZE" && i == 0)) {
                blank.push(self.walk_set(model, a, at)?);
                continue;
            }
            if let ("ADDCOLUMNS" | "SELECTCOLUMNS" | "SUMMARIZE", Expr::Str { value, .. }) = (func, a) {
                self.named.push(value.clone());
            }
            if modifies
                && i > 0
                && let Expr::Call { name, args, .. } = a
                && REMOVERS.contains(&name.to_ascii_uppercase().as_str())
            {
                self.removes(model, args)?;
                blank.push(false);
                continue;
            }
            blank.push(self.walk(model, a, if i == 0 { at } else { &inner })?);
        }
        // how many rows of a dimension have each value
        if matches!(func, "AVERAGE" | "COUNT" | "COUNTA" | "SUM") || STATISTICS.contains(&func) {
            for a in args.iter().flatten() {
                if let Expr::Column { table: Some(t), .. } = a {
                    self.rows.push(model_table(model, t)?);
                }
            }
        }
        let is = |i: usize| blank.get(i).copied().unwrap_or(true);
        Some(match func {
            "BLANK" => true,
            // blank for a blank dividend, its alternate for a blank divisor
            "DIVIDE" => is(0) && is(2),
            "IF" => is(1) && is(2),
            "COALESCE" => blank.iter().all(|b| *b),
            _ => false,
        })
    }

    /// Reads `e`, a table of which only the rows there are count ([`Composite::sets`]), or another argument.
    fn walk_set(&mut self, model: &'m SemanticModel, e: &Expr, at: &At<'_, 'm>) -> Option<bool> {
        match e {
            Expr::Name { name, quoted, .. }
                if *quoted || !at.vars.iter().any(|(n, _)| *n == name.to_lowercase()) =>
            {
                match model_table(model, name) {
                    Some(t) => self.sets.push(t),
                    None => return self.walk(model, e, at),
                }
                Some(false)
            }
            Expr::Call { name, args, .. } if REMOVERS.contains(&name.to_ascii_uppercase().as_str()) => {
                self.removes(model, args)?;
                Some(false)
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("FILTER") => {
                let [Some(of), Some(keeps)] = args.as_slice() else {
                    return None;
                };
                let mut below = at.clone();
                below.depth = at.depth.saturating_add(1);
                if below.depth > MAX_DEPTH {
                    return None;
                }
                self.walk_set(model, of, &below)?;
                below.rows.extend(rows_in(model, of, at));
                self.walk(model, keeps, &below)?;
                Some(false)
            }
            _ => self.walk(model, e, at),
        }
    }

    /// The columns and tables a filter modifier of `CALCULATE` names: `tables`, read by nothing.
    fn removes(&mut self, model: &'m SemanticModel, args: &[Option<Expr>]) -> Option<()> {
        // `ALL()` and the tables only: something changes the filters, so the measure is not strict
        for a in args {
            match a.as_ref()? {
                Expr::Name { name, .. } => self.tables.push(model_table(model, name)?),
                Expr::Column {
                    table: Some(table),
                    name,
                    variation: None,
                    ..
                } => {
                    let t = model_table(model, table)?;
                    t.columns.iter().find(|c| c.name.same_name(name))?;
                    self.tables.push(t);
                }
                _ => return None,
            }
        }
        Some(())
    }
}

/// The tables whose own rows the table expression `e` gives, all their columns with them.
fn rows_in<'m>(model: &'m SemanticModel, e: &Expr, at: &At<'_, 'm>) -> Vec<&'m Table> {
    match e {
        Expr::Name { name, quoted, .. } => {
            let lower = name.to_lowercase();
            match at.held.iter().rev().find(|(n, _)| !quoted && *n == lower) {
                Some((_, of)) => of.clone(),
                None => model_table(model, name).into_iter().collect(),
            }
        }
        Expr::Call { name, args, .. } => {
            let of = |keep: usize| {
                args.iter()
                    .flatten()
                    .take(keep)
                    .flat_map(|a| rows_in(model, a, at))
            };
            match name.to_ascii_uppercase().as_str() {
                "ADDCOLUMNS" | "ALL" | "ALLNOBLANKROW" | "ALLSELECTED" | "CALCULATETABLE" | "DISTINCT"
                | "FILTER" | "SELECTCOLUMNS" | "VALUES" => of(1).collect(),
                "CROSSJOIN" | "EXCEPT" | "GENERATE" | "IF" | "INTERSECT" | "SWITCH" | "TOPN" | "UNION" => {
                    of(usize::MAX).collect()
                }
                _ => Vec::new(),
            }
        }
        Expr::Var { body, bindings, .. } => {
            let mut below = at.clone();
            for b in bindings {
                let of = rows_in(model, &b.value, &below);
                below.held.push((b.name.to_lowercase(), of));
            }
            rows_in(model, body, &below)
        }
        _ => Vec::new(),
    }
}

/// The call of `func` with `args`, when it moves the dates of a column by periods written in it.
fn shift<'m>(model: &'m SemanticModel, func: &str, args: &[Option<Expr>]) -> Option<Shift<'m>> {
    // (`TOTALYTD(m, d[c])` is `m` over `DATESYTD(d[c])`)
    let (func, dates) = match (func, args) {
        ("TOTALYTD", [_, d]) => ("DATESYTD", d),
        ("TOTALQTD", [_, d]) => ("DATESQTD", d),
        ("TOTALMTD", [_, d]) => ("DATESMTD", d),
        // (the end of another year, or a filter)
        ("DATESYTD" | "DATESQTD" | "DATESMTD", [_, _, ..]) => return None,
        _ => (func, args.first()?),
    };
    let Some(Expr::Column {
        table: Some(table),
        name,
        variation: None,
        ..
    }) = dates
    else {
        return None;
    };
    let by = match func {
        "SAMEPERIODLASTYEAR" => (-1, Interval::Year),
        "DATEADD" | "PARALLELPERIOD" => {
            let (n, back) = match args.get(1)?.as_ref()? {
                Expr::Unary { op, operand, .. } if op == "-" => (&**operand, true),
                n => (n, false),
            };
            let Expr::Number { text, .. } = n else {
                return None;
            };
            let n: i64 = text.parse().ok().filter(|n| *n <= 10_000)?;
            let Expr::Name { name: unit, .. } = args.get(2)?.as_ref()? else {
                return None;
            };
            let unit = match unit.to_ascii_uppercase().as_str() {
                "DAY" => Interval::Day,
                "MONTH" => Interval::Month,
                "QUARTER" => Interval::Quarter,
                "YEAR" => Interval::Year,
                _ => return None,
            };
            (if back { -n } else { n }, unit)
        }
        "DATESYTD" | "DATESQTD" | "DATESMTD" => (0, Interval::Day),
        "NEXTMONTH" | "NEXTQUARTER" | "NEXTYEAR" | "PREVIOUSMONTH" | "PREVIOUSQUARTER" | "PREVIOUSYEAR"
            if args.len() == 1 =>
        {
            (0, Interval::Day)
        }
        _ => return None,
    };
    let t = model_table(model, table)?;
    data_column(t, name)?;
    Some(Shift {
        function: func.to_string(),
        dates: (t, name.clone()),
        by,
    })
}

/// `COUNTROWS(SUMMARIZE(t, t[a], …))` ([`COMBINATIONS`]), or `AVERAGEX(SUMMARIZE(t, t[a], …), m)` ([`MEAN`]), `m` a sum of a
/// column of `t` or the number of its rows, in a measure or in `CALCULATE`.
fn combinations(model: &SemanticModel, e: &Expr) -> Option<Simple> {
    let Expr::Call { name, args, .. } = e else {
        return None;
    };
    let (func, over, of) = match (name.to_ascii_uppercase().as_str(), args.as_slice()) {
        ("COUNTROWS", [Some(over)]) => (COMBINATIONS, over, None),
        ("AVERAGEX", [Some(over), Some(of)]) => (MEAN, over, Some(of)),
        _ => return None,
    };
    let Expr::Call { name, args, .. } = over else {
        return None;
    };
    let (Some(Expr::Name { name: table, .. }), columns) = (args.first()?, args.get(1..)?) else {
        return None;
    };
    if !name.eq_ignore_ascii_case("SUMMARIZE") || columns.is_empty() {
        return None;
    }
    let own = |e: &Expr| match e {
        Expr::Column {
            table: Some(t),
            name,
            variation: None,
            ..
        } if t.eq_ignore_ascii_case(table) => Some(name.clone()),
        _ => None,
    };
    // (of a table it is related to, where it may stand for its key: `super::of_keys`)
    let column = |e: &Expr| match e {
        Expr::Column {
            table: Some(t),
            name,
            variation: None,
            ..
        } => Some((t.clone(), name.clone())),
        _ => None,
    };
    let columns: Vec<(String, String)> = columns
        .iter()
        .map(|c| column(c.as_ref()?))
        .collect::<Option<_>>()?;
    // (the value of each combination: a measure's, or that of `CALCULATE`; written alone it would be that of every row)
    let mut value = match of {
        Some(Expr::Call { name, args, .. }) if name.eq_ignore_ascii_case("CALCULATE") => {
            match args.as_slice() {
                [Some(of)] => Some(of.clone()),
                _ => return None,
            }
        }
        Some(m @ Expr::Column { .. }) => Some(m.clone()),
        Some(_) => return None,
        None => None,
    };
    // (a measure that is another's name, and so on)
    for _ in 0..MAX_DEPTH {
        let Some(Expr::Column {
            table: home, name, ..
        }) = &value
        else {
            break;
        };
        // a column, though a measure has its name
        if let Some(t) = home.as_deref().and_then(|t| model_table(model, t))
            && t.columns.iter().any(|c| c.name.eq_ignore_ascii_case(name))
        {
            return None;
        }
        let mut measures = model.tables.iter().flat_map(|t| t.measures.iter());
        let m = measures.find(|m| m.name.eq_ignore_ascii_case(name))?;
        let (parsed, wrong) = bicraft_dax::parse_expression(&m.expression);
        value = Some(parsed.filter(|_| wrong.is_empty())?);
    }
    let column = match &value {
        None => None,
        Some(Expr::Call { name, args, .. }) => match (name.to_ascii_uppercase().as_str(), args.as_slice()) {
            ("SUM", [Some(c)]) => Some(own(c)?),
            ("COUNTROWS", [Some(Expr::Name { name, .. })]) if name.eq_ignore_ascii_case(table) => None,
            _ => return None,
        },
        Some(_) => return None,
    };
    Some(Simple {
        func: func.to_string(),
        table: table.clone(),
        column,
        row: None,
        bare: false,
        activates: None,
        over: columns,
    })
}

/// `MEDIAN(t[c])`, `PERCENTILE.INC(t[c], 0.9)`: a statistic of a column of the DirectQuery table.
fn statistic(e: &Expr) -> Option<Simple> {
    let Expr::Call { name, args, .. } = e else {
        return None;
    };
    let func = name.to_ascii_uppercase();
    let (
        Some(Expr::Column {
            table: Some(table),
            name,
            variation: None,
            ..
        }),
        rest,
    ) = (args.first()?, args.get(1..)?)
    else {
        return None;
    };
    let constant = |a: &Option<Expr>| matches!(a, Some(Expr::Number { .. }));
    (STATISTICS.contains(&func.as_str()) && rest.iter().all(constant)).then(|| Simple {
        func,
        table: table.clone(),
        column: Some(name.clone()),
        row: None,
        bare: false,
        activates: None,
        over: Vec::new(),
    })
}

/// The aggregate `e`, written `text`, is.
fn leaf(text: &str, e: &Expr) -> Option<Simple> {
    const AGGREGATES: &[&str] = &[
        "SUM",
        "MIN",
        "MAX",
        "COUNT",
        "COUNTA",
        "AVERAGE",
        "COUNTROWS",
        "DISTINCTCOUNT",
    ];
    simple(text)
        .filter(|s| AGGREGATES.contains(&s.func.as_str()))
        .or_else(|| iterator_of(e))
        .or_else(|| statistic(e))
        .or_else(|| activated(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn model() -> SemanticModel {
        let mut s = crate::Session::new();
        let mut run = |id: &str, p: serde_json::Value| s.execute(id, &p).unwrap();
        run("model.new", json!({"name": "M"}));
        for (t, c) in [("It's", "a]b"), ("Dim", "c")] {
            run("table.add", json!({"name": t}));
            run(
                "column.add",
                json!({"table": t, "name": c, "data_type": "int64", "source_column": c}),
            );
        }
        run(
            "measure.add",
            json!({"table": "Dim", "name": "M \"1\"", "expression": "SUM('It''s'[a]]b])"}),
        );
        s.model.unwrap()
    }

    /// Only the aggregates of a measure's text change, whatever its names hold; the rest, its
    /// texts and comments included, stays as written.
    #[test]
    fn leaves_are_replaced_where_they_stand() {
        let model = model();
        let e = "/* SUM('It''s'[a]]b]) */ IF(\"SUM(\" = \"é\", [M \"1\"], sum ( 'It''s'[a]]b] ) - COUNTROWS('It''s'))";
        let c = read(&model, &[("X", e)], &[], None, Reading::Groups).unwrap();
        assert_eq!(c.leaves.len(), 3);
        let edits: Vec<(usize, String)> = (0..3).map(|i| (i, format!("L{i}"))).collect();
        let out = c.rewritten(&edits.iter().rev().collect::<Vec<_>>()).unwrap();
        assert_eq!(
            out,
            [
                (
                    "X",
                    "/* SUM('It''s'[a]]b]) */ IF(\"SUM(\" = \"é\", [M \"1\"], (L1) - (L2))".to_string()
                ),
                ("M \"1\"", "(L0)".to_string()),
            ]
        );
    }

    /// A column is not the measure another table has under its name.
    #[test]
    fn a_column_is_not_a_measure_of_its_name() {
        let mut model = model();
        let dim = model.tables.iter_mut().find(|t| t.name == "Dim").unwrap();
        dim.measures.push(bicraft_model::Measure {
            name: "a]b".into(),
            expression: "COUNTROWS('It''s')".into(),
            ..Default::default()
        });
        let of = |v: &str| {
            let e = format!("AVERAGEX(SUMMARIZE('It''s', 'It''s'[a]]b]), {v})");
            read(&model, &[("X", e.as_str())], &[], None, Reading::Groups).is_some()
        };
        assert!(of("[a]]b]"));
        assert!(!of("'It''s'[a]]b]"));
    }

    /// A measure that could have a value where no group is, or read the rows, is told apart.
    #[test]
    fn measures_with_a_value_outside_the_groups_are_told_apart() {
        let model = model();
        let strict = |e: &str| read(&model, &[("X", e)], &[], None, Reading::Groups).map(|c| c.strict);
        let f = "SUM('It''s'[a]]b])";
        for (e, want) in [
            (f.to_string(), Some(true)),
            (format!("{f} * 2 - {f}"), Some(true)),
            (format!("DIVIDE({f}, {f})"), Some(true)),
            (format!("VAR x = {f} RETURN x / 2"), Some(true)),
            (format!("IF({f} > 1, {f})"), Some(true)),
            (format!("{f} + 1"), Some(false)),
            (format!("DIVIDE({f}, {f}, 0)"), Some(false)),
            (format!("IF({f} > 1, {f}, 0)"), Some(false)),
            (format!("{f} = 0"), Some(false)),
            (format!("CALCULATE({f}, ALL(Dim))"), Some(false)),
            (format!("{f} * COUNTROWS(VALUES(Dim[c]))"), Some(false)),
            (format!("{f} + MEDIAN('It''s'[a]]b])"), Some(true)),
            (format!("{f} + MEDIANX('It''s', 'It''s'[a]]b] * 2)"), None),
            (format!("{f} + unknown"), None),
        ] {
            assert_eq!(strict(&e), want, "{e}");
        }
        // measures that reach themselves
        assert!(read(&model, &[("X", "[X]")], &[], None, Reading::Groups).is_none());
    }
}
