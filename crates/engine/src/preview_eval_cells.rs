//! The tables that the value of an expression depends on, told from what is written, and the forms of the storage engine for the
//! members of each cell (`preview_eval_members.rs`, `preview_eval_percell.rs`, `preview_eval_within.rs`).
//! Role: list dax-expression table

use std::collections::HashSet;

use bicraft_dax::ast::Expr;

use super::super::{MAX_EXPR_DEPTH, timed_out, window};
#[path = "preview_eval_members.rs"]
pub(in crate::preview::general) mod members;
#[path = "preview_eval_percell.rs"]
pub(in crate::preview::general) mod percell;
#[path = "preview_eval_within.rs"]
pub(in crate::preview::general) mod within;

use super::{
    Agg, ColData, ColId, Engine, Env, FCtx, FKind, Fail, Lut, MeasureDef, TabId, V, VecPlan, pure_function,
    scan,
};

/// Why a form of the store gives no value for the cells.
enum Halt {
    /// It does not cover them: another way is taken.
    Leave,
    /// The evaluation is stopped (time, cancellation).
    Stop(Fail),
}

impl From<Fail> for Halt {
    fn from(f: Fail) -> Halt {
        match f {
            Fail::Unsupported(r) if timed_out(&r) || r.ends_with(crate::CANCELLED) => {
                Halt::Stop(Fail::Unsupported(r))
            }
            _ => Halt::Leave,
        }
    }
}

type Done<T> = Result<T, Halt>;

/// What an expression reads: tables, and the measures already looked into.
#[derive(Default)]
struct Reads {
    tables: Vec<TabId>,
    seen: HashSet<String>,
}

/// What a value is computed from.
#[derive(Clone, Copy)]
pub(in crate::preview::general) enum CellItem<'e> {
    Expr(&'e Expr),
    Measure(&'e MeasureDef),
    Agg(Agg, ColId),
}

impl Engine<'_, '_> {
    /// Whether a table's rows come from a DirectQuery source, or are the groups it sent back: this
    /// form may read a table the cells one by one do not (one related to a filtered table, which
    /// turns out to hold no filter), and there a table read is a statement sent. Not when the cells
    /// one by one were too many (`State::dq_groups`).
    pub(in crate::preview::general) fn reads_a_source(&self) -> bool {
        let m = self.model;
        if self.ctx.st.dq_groups {
            return false;
        }
        self.ctx.st.dq_model.is_some()
            || m.tables
                .iter()
                .any(|t| crate::storage_mode::is_direct_query(m, t))
    }

    /// The tables whose rows the value of `e` can depend on ([`Engine::reads`]), `env` its variables;
    /// `None`: it reads something this does not follow.
    pub(in crate::preview::general) fn tables_read(&mut self, e: &Expr, env: &Env) -> Option<Vec<TabId>> {
        let mut out = Reads::default();
        self.reads(e, env, &mut out, 0).then_some(out.tables)
    }

    /// Adds to `out` every table whose rows the value of `e` can depend on, and the variables it
    /// names; `false`: it reads something this does not follow. The tables are those it names (a
    /// function's table, the table of a function's column) and those the measures it names do:
    /// more than it reads (`CALCULATE([CA], ALL(Client))` still names `Client`), never less.
    /// A column that is not a function's argument is the value of a row and reads nothing.
    fn reads(&mut self, e: &Expr, names: &Env, out: &mut Reads, depth: usize) -> bool {
        if depth > MAX_EXPR_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        let table = |out: &mut Reads, t: TabId| {
            if !out.tables.contains(&t) {
                out.tables.push(t);
            }
        };
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                // a variable of the query holds its value
                if names.iter().any(|(n, _)| *n == lower) {
                    return true;
                }
                if self.calendar_of(e).is_some() {
                    return false;
                }
                // (a table, a variable of the expression, whose own expression is read, or a word)
                if let Some(t) = self.table_id(name) {
                    table(out, t);
                }
                true
            }
            Expr::Column {
                table: tn,
                name,
                variation,
                ..
            } => {
                if variation.is_some() {
                    return false;
                }
                if let Some(def) = self.measure_def(tn.as_deref(), name) {
                    let Some(body) = &def.expr else {
                        return false;
                    };
                    return !out.seen.insert(def.name.to_lowercase())
                        || self.reads(body, &Env::new(), out, d);
                }
                match tn {
                    Some(t) => self.col_id(t, name).is_some(),
                    None => bicraft_dax::format_string_ref(name).is_none(),
                }
            }
            Expr::Unary { operand, .. } => self.reads(operand, names, out, d),
            Expr::Binary { lhs, rhs, .. } => self.reads(lhs, names, out, d) && self.reads(rhs, names, out, d),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().all(|b| self.reads(&b.value, names, out, d))
                    && self.reads(body, names, out, d)
            }
            Expr::TableCtor { rows: items, .. }
            | Expr::Tuple { items, .. }
            | Expr::Chain { operands: items, .. } => items.iter().all(|x| self.reads(x, names, out, d)),
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                match up.as_str() {
                    // every row, whatever the context; a constant of the grouping
                    "ALL" | "ALLNOBLANKROW" | "REMOVEFILTERS" | "ISINSCOPE" => return true,
                    // the relationships followed change; the rows or groups around a row; a value of
                    // its own each time; the model's description
                    "USERELATIONSHIP"
                    | "CROSSFILTER"
                    | "OFFSET"
                    | "INDEX"
                    | "WINDOW"
                    | "ISSUBTOTAL"
                    | "DETAILROWS"
                    | "RAND"
                    | "RANDBETWEEN"
                    | "SELECTEDMEASURE"
                    | "SELECTEDMEASURENAME"
                    | "ISSELECTEDMEASURE"
                    | "SELECTEDMEASUREFORMATSTRING" => return false,
                    _ if window::handles_scalar(&up) || up.starts_with("INFO.") => return false,
                    _ => {}
                }
                let pure = pure_function(&up, args.len());
                // (the columns `TREATAS` gives its values to are named, not read)
                let read = if up == "TREATAS" { 1 } else { args.len() };
                for a in args.iter().take(read).flatten() {
                    if let (false, Expr::Column { table: tn, name, .. }) = (pure, a)
                        && self.measure_def(tn.as_deref(), name).is_none()
                    {
                        match tn.as_deref().map(|t| self.table_id(t)) {
                            Some(Some(t)) => table(out, t),
                            // `[c]` of the rows iterated, whose table is named
                            None if iterates(&up) => {}
                            _ => return false,
                        }
                    }
                    if !self.reads(a, names, out, d) {
                        return false;
                    }
                }
                true
            }
        }
    }
}

/// Whether the function evaluates its scalar arguments in the rows of its table.
fn iterates(up: &str) -> bool {
    matches!(
        up,
        "SUMX" | "AVERAGEX" | "MINX" | "MAXX" | "COUNTX" | "COUNTAX" | "FILTER" | "ADDCOLUMNS"
    )
}
