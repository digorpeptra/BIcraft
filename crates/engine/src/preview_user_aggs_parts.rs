//! The aggregates a DAX text is made of, for the user-defined aggregations
//! (`preview_user_aggs.rs`): `[Sales] - [Cost]` is two aggregates of a detail table, and each may
//! be read from an aggregation table (docs/formats/model-objects.md, "Aggregation hits").
//!
//! Role: find dax-expression aggregation
//!
//! [`scan`] lists what an expression reads: the aggregates of detail tables, and besides them the
//! columns, tables and measures it names. A **part** is one such aggregate where it stands in a
//! measure. Its value depends on the filters around it, so a part carries every column and table
//! read by what may set them (the arguments of `CALCULATE`, the table of an iterator, a variable):
//! an aggregation table answers it only when it knows all of them. What stands beside a part under
//! an operator, `DIVIDE` or `IF` ([`BESIDE`]) sets no filter, and does not matter to it. A measure
//! reached from several places has the columns of all of them.

use bicraft_dax::Span;
use bicraft_dax::ast::Expr;
use bicraft_model::SemanticModel;

use super::super::store::model_table;
use crate::edit::dax_column;

/// Deepest expression taken apart ([`bicraft_dax::MAX_DEPTH`] bounds what parses).
const MAX_DEPTH: usize = 512;

/// Functions whose arguments are evaluated in the filter context of the call itself.
const BESIDE: &[&str] = &[
    "ABS",
    "AND",
    "BLANK",
    "CEILING",
    "COALESCE",
    "CURRENCY",
    "DIVIDE",
    "EXP",
    "FALSE",
    "FLOOR",
    "FORMAT",
    "IF",
    "IFERROR",
    "INT",
    "ISBLANK",
    "LN",
    "LOG",
    "LOG10",
    "MOD",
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
    "VALUE",
];

/// Functions that read more than their arguments say: other relationships, the measure being
/// evaluated, the model itself.
const OPAQUE: &[&str] = &[
    "USERELATIONSHIP",
    "CROSSFILTER",
    "SELECTEDMEASURE",
    "SELECTEDMEASURENAME",
    "SELECTEDMEASUREFORMATSTRING",
    "ISSELECTEDMEASURE",
    "DETAILROWS",
    "COLUMNSTATISTICS",
    "TABLEOF",
];

/// Functions that read a value from each row of the table their column is of, not its values.
const BY_ROW: &[&str] = &[
    "SUM",
    "AVERAGE",
    "AVERAGEA",
    "COUNT",
    "COUNTA",
    "COUNTBLANK",
    "PRODUCT",
    "GEOMEAN",
    "LINEST",
    "MEDIAN",
    "PATH",
    "PERCENTILE.INC",
    "PERCENTILE.EXC",
    "RANK.EQ",
    "STDEV.P",
    "STDEV.S",
    "VAR.P",
    "VAR.S",
];

/// Functions that see the names of the columns they are given: a column read from another table
/// would show.
const NAMING: &[&str] = &[
    "NAMEOF",
    "NATURALINNERJOIN",
    "NATURALLEFTOUTERJOIN",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "SUBSTITUTEWITHINDEX",
    "TOCSV",
    "TOJSON",
];

/// What a value aggregates: `func` of `table[column]` (`column` `None`: `COUNTROWS(table)`).
#[derive(Debug, Clone)]
pub(super) struct Simple {
    pub func: &'static str,
    pub table: String,
    pub column: Option<String>,
}

impl Simple {
    /// The aggregate as DAX writes it, to name it in the note.
    pub(super) fn text(&self) -> String {
        let func = match self.func {
            "sum" => "SUM",
            "min" => "MIN",
            "max" => "MAX",
            "count" => "COUNT",
            "average" => "AVERAGE",
            "distinct" => "DISTINCTCOUNT",
            _ => "COUNTROWS",
        };
        match &self.column {
            Some(c) => format!("{func}({})", dax_column(&self.table, c)),
            None => format!("{func}('{}')", self.table.replace('\'', "''")),
        }
    }
}

/// `e` when it is one aggregation of one column, or `COUNTROWS` of a table.
fn simple(e: &Expr) -> Option<Simple> {
    let Expr::Call { name, args, .. } = e else {
        return None;
    };
    let func = match name.to_ascii_uppercase().as_str() {
        "SUM" => "sum",
        "MIN" => "min",
        "MAX" => "max",
        "COUNT" | "COUNTA" => "count",
        "AVERAGE" => "average",
        "DISTINCTCOUNT" => "distinct",
        "COUNTROWS" => "rows",
        _ => return None,
    };
    match (func, args.as_slice()) {
        ("rows", [Some(Expr::Name { name: t, .. })]) => Some(Simple {
            func,
            table: t.clone(),
            column: None,
        }),
        (
            f,
            [
                Some(Expr::Column {
                    table: Some(t),
                    name: c,
                    variation: None,
                    ..
                }),
            ],
        ) if f != "rows" => Some(Simple {
            func,
            table: t.clone(),
            column: Some(c.clone()),
        }),
        _ => None,
    }
}

/// Columns as `(table, column)`; an empty column is the table itself.
pub(super) type Cols = Vec<(String, String)>;

/// Adds `table[column]` unless it is there.
pub(super) fn add_col(cols: &mut Cols, table: &str, column: &str) -> bool {
    let new = !cols
        .iter()
        .any(|(t, c)| t.eq_ignore_ascii_case(table) && c.eq_ignore_ascii_case(column));
    if new {
        cols.push((table.to_string(), column.to_string()));
    }
    new
}

/// What an expression reads.
#[derive(Debug, Default, Clone)]
pub(super) struct Found {
    /// The aggregates of detail tables, where they stand.
    pub calls: Vec<(Span, Simple)>,
    /// The other columns and tables of the model it names.
    pub cols: Cols,
    /// Where it names a column with its table.
    pub sites: Vec<(Span, String, String)>,
    pub measures: Vec<String>,
    /// `[Name]`s that are no measure: a column of a row context.
    pub bare: Vec<String>,
    /// A function that reads more than its arguments say.
    pub opaque: Option<String>,
    /// A function that sees column names.
    pub naming: Option<String>,
}

impl Found {
    /// Adds what another text reads.
    pub(super) fn add(&mut self, o: Found) {
        self.calls.extend(o.calls);
        for (t, c) in &o.cols {
            add_col(&mut self.cols, t, c);
        }
        self.sites.extend(o.sites);
        self.measures.extend(o.measures);
        self.bare.extend(o.bare);
        self.opaque = self.opaque.take().or(o.opaque);
        self.naming = self.naming.take().or(o.naming);
    }
}

/// What expressions are read against.
pub(super) struct Names<'m> {
    pub model: &'m SemanticModel,
    /// The detail tables of the aggregation tables.
    pub details: Vec<String>,
    /// The user-defined functions.
    pub functions: Vec<String>,
    /// The query's own variables and tables, lower-cased.
    pub own: Vec<String>,
}

impl Names<'_> {
    pub(super) fn is_detail(&self, table: &str) -> bool {
        self.details.iter().any(|d| d.eq_ignore_ascii_case(table))
    }

    /// (home table, name, expression)
    fn measure(&self, name: &str) -> Option<(&str, &str, &str)> {
        self.model
            .tables
            .iter()
            .flat_map(|t| t.measures.iter().map(move |m| (t, m)))
            .find(|(_, m)| m.name.eq_ignore_ascii_case(name))
            .map(|(t, m)| (t.name.as_str(), m.name.as_str(), m.expression.as_str()))
    }

    /// The aggregate of a detail table `e` is.
    fn part(&self, e: &Expr, vars: &[String]) -> Option<Simple> {
        simple(e).filter(|s| self.is_detail(&s.table) && !self.hidden(&s.table, vars))
    }

    /// Whether `name` is a variable or a query table rather than a table of the model.
    fn hidden(&self, name: &str, vars: &[String]) -> bool {
        let lower = name.to_lowercase();
        vars.contains(&lower) || self.own.contains(&lower)
    }

    /// Reads `e`, `vars` being the variables in scope (lower-cased).
    pub(super) fn scan(&self, e: &Expr, vars: &mut Vec<String>) -> Found {
        let mut out = Found::default();
        self.scan_at(e, vars, 0, &mut out);
        out
    }

    fn scan_at(&self, e: &Expr, vars: &mut Vec<String>, depth: usize, out: &mut Found) {
        if depth > MAX_DEPTH {
            out.opaque = Some("an expression nested too deep".into());
            return;
        }
        let next = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => {}
            Expr::Unary { operand, .. } => self.scan_at(operand, vars, next, out),
            Expr::Binary { lhs, rhs, .. } => {
                self.scan_at(lhs, vars, next, out);
                self.scan_at(rhs, vars, next, out);
            }
            Expr::Chain { operands: items, .. }
            | Expr::TableCtor { rows: items, .. }
            | Expr::Tuple { items, .. } => {
                for x in items {
                    self.scan_at(x, vars, next, out);
                }
            }
            Expr::Var { bindings, body, .. } => {
                let before = vars.len();
                for b in bindings {
                    self.scan_at(&b.value, vars, next, out);
                    vars.push(b.name.to_lowercase());
                }
                self.scan_at(body, vars, next, out);
                vars.truncate(before);
            }
            Expr::Name { name, quoted, .. } => {
                if (*quoted || !self.hidden(name, vars))
                    && let Some(t) = model_table(self.model, name)
                {
                    add_col(&mut out.cols, &t.name, "");
                }
            }
            Expr::Column {
                table,
                name,
                variation,
                span,
                ..
            } => {
                if variation.is_some() {
                    out.opaque = Some("a column of the auto date/time table".into());
                }
                match table {
                    Some(t) if self.own.contains(&t.to_lowercase()) => {}
                    Some(t) => {
                        // a column first when its table is named, a measure otherwise
                        let column = model_table(self.model, t)
                            .and_then(|t| t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(name)));
                        match (column, self.measure(name)) {
                            (None, Some((_, m, _))) => out.measures.push(m.to_string()),
                            _ => {
                                add_col(&mut out.cols, t, name);
                                out.sites.push((*span, t.clone(), name.clone()));
                            }
                        }
                    }
                    None => match self.measure(name) {
                        Some((_, m, _)) => out.measures.push(m.to_string()),
                        None => out.bare.push(name.clone()),
                    },
                }
            }
            Expr::Call { name, args, span, .. } => {
                if let Some(s) = self.part(e, vars) {
                    out.calls.push((*span, s));
                    return;
                }
                let upper = name.to_ascii_uppercase();
                if OPAQUE.contains(&upper.as_str())
                    || upper.starts_with("INFO.")
                    || self.functions.iter().any(|f| f.eq_ignore_ascii_case(name))
                {
                    out.opaque = Some(upper.clone());
                } else if NAMING.contains(&upper.as_str()) {
                    out.naming = Some(upper.clone());
                }
                for a in args.iter().flatten() {
                    if let Expr::Column { table: Some(t), .. } = a
                        && BY_ROW.contains(&upper.as_str())
                    {
                        add_col(&mut out.cols, t, "");
                    }
                    self.scan_at(a, vars, next, out);
                }
            }
        }
    }
}

/// Where a part stands.
#[derive(Debug, Clone, Copy)]
pub(super) enum Place {
    /// In a measure's text (its index in [`Measures::all`]).
    Measure(usize, Span),
    /// In the query's own text.
    Query(Span),
    /// A visual's implicit aggregation.
    Implicit,
}

/// An aggregate of a detail table in what a visual or a query shows.
#[derive(Debug, Clone)]
pub(super) struct Part {
    pub simple: Simple,
    pub place: Place,
    /// The columns and tables that may filter it, but for the visual's or the query's.
    pub cols: Cols,
    /// Why nothing but the detail table can answer it.
    pub opaque: Option<String>,
}

/// What is under a node that may change the filters: the columns and tables it reads.
#[derive(Debug, Default, Clone)]
struct Around {
    cols: Cols,
    opaque: Option<String>,
}

impl Around {
    fn add(&mut self, o: &Around) -> bool {
        let mut grew = false;
        for (t, c) in &o.cols {
            grew |= add_col(&mut self.cols, t, c);
        }
        if self.opaque.is_none() && o.opaque.is_some() {
            self.opaque = o.opaque.clone();
            grew = true;
        }
        grew
    }
}

/// A measure taken apart.
#[derive(Debug, Clone)]
pub(super) struct Measure {
    pub name: String,
    pub text: String,
    /// All it reads, but for what the measures it refers to read.
    pub found: Found,
    calls: Vec<(Span, Simple, Around)>,
    /// The measures it refers to, by name until they are read.
    named: Vec<(String, Around)>,
    refs: Vec<(usize, Around)>,
    /// What surrounds it where other measures refer to it.
    around: Around,
}

/// Measures and those they refer to.
#[derive(Debug, Default)]
pub(super) struct Measures {
    pub all: Vec<Measure>,
}

impl Measures {
    /// Reads measure `name` and those it refers to; its index.
    pub(super) fn read(&mut self, names: &Names<'_>, name: &str) -> Option<usize> {
        let first = self.enter(names, name)?;
        // `all` grows until every measure referred to is there
        let mut i = first;
        while let Some(m) = self.all.get_mut(i) {
            let refs: Vec<(usize, Around)> = std::mem::take(&mut m.named)
                .into_iter()
                .filter_map(|(n, a)| Some((self.enter(names, &n)?, a)))
                .collect();
            if let Some(m) = self.all.get_mut(i) {
                m.refs.extend(refs);
            }
            i = i.saturating_add(1);
        }
        Some(first)
    }

    /// The measure's own text read (once); its index.
    fn enter(&mut self, names: &Names<'_>, name: &str) -> Option<usize> {
        if let Some(i) = self.all.iter().position(|m| m.name.eq_ignore_ascii_case(name)) {
            return Some(i);
        }
        let (home, name, text) = names.measure(name)?;
        let mut m = Measure {
            name: name.to_string(),
            text: text.to_string(),
            found: Found::default(),
            calls: Vec::new(),
            named: Vec::new(),
            refs: Vec::new(),
            around: Around::default(),
        };
        let (e, diags) = bicraft_dax::parse_expression(text);
        match e.filter(|_| diags.is_empty()) {
            Some(mut e) => {
                bicraft_dax::name_home_table(&mut e, home);
                m.found = names.scan(&e, &mut Vec::new());
                split(names, &e, &Around::default(), 0, &mut m);
            }
            None => m.found.opaque = Some("a measure that does not parse".into()),
        }
        self.all.push(m);
        Some(self.all.len().saturating_sub(1))
    }

    /// Carries what surrounds each measure to those it refers to.
    pub(super) fn surround(&mut self) {
        // a chain of references is at most as long as there are measures
        for _ in 0..self.all.len() {
            let mut grew = false;
            for i in 0..self.all.len() {
                let Some(m) = self.all.get(i).filter(|m| !m.refs.is_empty()) else {
                    continue;
                };
                let (around, refs) = (m.around.clone(), m.refs.clone());
                for (j, mut a) in refs {
                    a.add(&around);
                    if let Some(to) = self.all.get_mut(j) {
                        grew |= to.around.add(&a);
                    }
                }
            }
            if !grew {
                break;
            }
        }
    }

    /// The indices of the measures the one at `i` reaches, itself first.
    pub(super) fn reached(&self, i: usize) -> Vec<usize> {
        let mut out = vec![i];
        let mut at = 0usize;
        while let Some(m) = out.get(at).and_then(|i| self.all.get(*i)) {
            for (j, _) in &m.refs {
                if !out.contains(j) {
                    out.push(*j);
                }
            }
            at = at.saturating_add(1);
        }
        out
    }

    /// The parts of the measure at `i`, but not of those it refers to.
    pub(super) fn parts(&self, i: usize) -> Vec<Part> {
        let Some(m) = self.all.get(i) else {
            return Vec::new();
        };
        m.calls
            .iter()
            .map(|(span, s, a)| {
                let mut all = m.around.clone();
                all.add(a);
                Part {
                    simple: s.clone(),
                    place: Place::Measure(i, *span),
                    cols: all.cols,
                    opaque: all.opaque,
                }
            })
            .collect()
    }
}

/// The aggregates of `e` and the measures it refers to, put in `m`, each with what surrounds it.
fn split(names: &Names<'_>, e: &Expr, around: &Around, depth: usize, m: &mut Measure) {
    let next = depth.saturating_add(1);
    let mut beside = |list: &mut dyn Iterator<Item = &Expr>| {
        for x in list {
            split(names, x, around, next, m);
        }
    };
    if depth <= MAX_DEPTH {
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => return,
            Expr::Unary { operand, .. } => return beside(&mut std::iter::once(&**operand)),
            Expr::Binary { op, lhs, rhs, .. } if !op.eq_ignore_ascii_case("IN") => {
                return beside(&mut [&**lhs, &**rhs].into_iter());
            }
            Expr::Chain { operands, ops, .. } if !ops.contains(&"IN") => {
                return beside(&mut operands.iter());
            }
            Expr::Call { name, args, .. }
                if names.part(e, &[]).is_none()
                    && BESIDE.contains(&name.to_ascii_uppercase().as_str())
                    && !names.functions.iter().any(|f| f.eq_ignore_ascii_case(name)) =>
            {
                return beside(&mut args.iter().flatten());
            }
            _ => {}
        }
    }
    // an aggregate or a measure alone, or what may change the filters of all it holds
    let found = names.scan(e, &mut Vec::new());
    let mut a = around.clone();
    a.add(&Around {
        cols: found.cols,
        opaque: found.opaque,
    });
    m.calls
        .extend(found.calls.into_iter().map(|(span, s)| (span, s, a.clone())));
    m.named.extend(found.measures.into_iter().map(|n| (n, a.clone())));
}

/// `text` with each span of `edits` (none inside another) replaced.
pub(super) fn edited(text: &str, mut edits: Vec<(Span, String)>) -> Option<String> {
    edits.sort_by_key(|(s, _)| s.start);
    let mut out = String::with_capacity(text.len());
    let mut done = 0usize;
    for (span, new) in edits {
        out.push_str(text.get(done..span.start)?);
        out.push_str(&new);
        done = span.end;
    }
    out.push_str(text.get(done..)?);
    Some(out)
}
