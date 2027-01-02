//! The window functions in the plan by blocks (`docs/dev/engine.md`, "Windows"): `RANK` and `ROWNUMBER` are values,
//! `OFFSET`,
//! `INDEX` and `WINDOW` tables, all of them made of a relation put in order within its partitions, and of what tells the
//! current row of each row that asks.
//!
//! Role: parse dax-expression query

use super::super::super::window::{Blanks, Clauses, no_current_row};
use super::*;

/// A relation in order within its partitions, and what tells the current rows.
pub(in super::super) struct Placed {
    pub(in super::super) table: T,
    pub(in super::super) rows: Rows,
    pub(in super::super) width: usize,
    /// The values it is ordered by, from the largest where `true`, and where their blanks go.
    pub(in super::super) order: Vec<(X, bool, Blanks)>,
    pub(in super::super) partition: Vec<X>,
    pub(in super::super) matchby: Vec<X>,
    /// What tells the current row: a value of the relation's rows, and what it is around.
    pub(in super::super) current: Vec<(X, Around)>,
    /// The columns that tell it too where they are what puts equal rows in order.
    pub(in super::super) ties: Vec<(usize, Around)>,
    /// Whether rows that the order finds equal are to be told apart, for the function of this name.
    pub(in super::super) total: Option<&'static str>,
    /// Whether the current row says nothing but its partition.
    pub(in super::super) by_partition: bool,
}

/// The value of a column around a window: that of a row, or those the filters leave.
#[derive(Clone)]
pub(in super::super) enum Around {
    Row(Rows, usize),
    Filters(ColId),
}

/// Which rows of a partition a window function gives.
pub(in super::super) enum Pick {
    /// The one so many places after the current one.
    Shift(X),
    /// The one at a place, from the first or, negative, from the last.
    At(X),
    /// Those between two places, each counted from the start (`true`) or from the current row.
    Between([(X, bool); 2]),
}

/// Which columns tell the current row.
#[derive(Clone, Copy, PartialEq, Eq)]
enum KeysOf {
    Relation,
    Clauses,
    Partition,
}

/// A clause: its value in each row of the relation, and the column of the model it is.
type Clause = (X, Option<ColId>);

fn failed<R>(why: String) -> Out<R> {
    Err(Stop::Failed(Fail::dax(why)))
}

impl Planner<'_, '_, '_> {
    /// The variables there are, as names only: none is a word of a function.
    fn names(&self) -> Env {
        let named = self.vars.iter().map(|(n, _)| (n.clone(), Bind::S(V::Blank)));
        named.chain(self.env.iter().cloned()).collect()
    }

    /// `RANK` (`true`) or `ROWNUMBER`.
    pub(super) fn window(&mut self, rank: bool, args: &[Option<Expr>]) -> Out<X> {
        let name = if rank { "RANK" } else { "ROWNUMBER" };
        let env = self.names();
        let fc = FCtx::default();
        let scope = scope_of(&fc, &env);
        let c = self.eng.clauses(args, 0, name, &scope, rank)?;
        let dense = c.dense;
        let (placed, _) = self.placed(name, &c, KeysOf::Clauses, !rank)?;
        Ok(X::Window(Box::new(placed), rank.then_some(dense)))
    }

    /// `OFFSET`, `INDEX` and `WINDOW`.
    pub(super) fn window_table(&mut self, up: &'static str, args: &[Option<Expr>]) -> Out<(T, Shape)> {
        let env = self.names();
        let fc = FCtx::default();
        let scope = scope_of(&fc, &env);
        let mut at = 0usize;
        let (pick, keys) = if up == "WINDOW" {
            let mut bounds = Vec::with_capacity(2);
            for _ in 0..2 {
                let Some(x) = arg(args, at) else {
                    return undone("a missing argument");
                };
                bounds.push((self.scalar(x)?, self.eng.window_bound(args, &mut at, &scope)));
            }
            let absolute = bounds.iter().all(|(_, abs)| *abs);
            let keys = if absolute {
                KeysOf::Partition
            } else {
                KeysOf::Relation
            };
            let Ok(bounds) = <[(X, bool); 2]>::try_from(bounds) else {
                return undone("a missing argument");
            };
            (Pick::Between(bounds), keys)
        } else {
            let Some(x) = arg(args, 0) else {
                return undone("a missing argument");
            };
            at = 1;
            let x = self.scalar(x)?;
            match up {
                "OFFSET" => (Pick::Shift(x), KeysOf::Relation),
                _ => (Pick::At(x), KeysOf::Partition),
            }
        };
        let c = self.eng.clauses(args, at, up, &scope, false)?;
        let (placed, shape) = self.placed(up, &c, keys, true)?;
        Ok((T::Window(Box::new(placed), Box::new(pick)), shape))
    }

    /// The relation of a window function: `ALLSELECTED` of the columns of its clauses where it names none.
    fn relation(&mut self, up: &str, c: &Clauses<'_>) -> Out<(T, Shape)> {
        if let Some(e) = c.relation {
            return self.table(e);
        }
        let Some(first) = c.order.first().map(|k| k.expr) else {
            return failed(format!("{up}() needs a relation or an ORDERBY clause"));
        };
        let mut named: Vec<(ColId, &Expr)> = Vec::new();
        for e in c.order.iter().map(|k| k.expr).chain(c.partition.iter().copied()) {
            let col = match e {
                Expr::Column { table: Some(_), .. } => self.model_column(e),
                _ => None,
            };
            let home = |p: &Self, c: ColId| p.eng.col_table(c).ok();
            match (col, named.first()) {
                (Some(c), Some((of, _))) if home(self, c) != home(self, *of) => {}
                (Some(c), _) => {
                    if !named.iter().any(|(x, _)| *x == c) {
                        named.push((c, e));
                    }
                    continue;
                }
                _ => {}
            }
            return failed(format!(
                "{up}() without a relation needs ORDERBY and PARTITIONBY columns of one table"
            ));
        }
        let all = Expr::Call {
            name: "ALLSELECTED".to_string(),
            name_span: first.span(),
            args: named.into_iter().map(|(_, e)| Some(e.clone())).collect(),
            span: first.span(),
        };
        // (the evaluator goes back to the filters around an iterator only in a question that says `ALLSELECTED`)
        let shown = self.shown;
        self.shown |= !self.eng.shadow;
        let clauses = std::mem::replace(&mut self.by_clauses, true);
        let made = self.table(&all);
        self.by_clauses = clauses;
        self.shown = shown;
        made
    }

    /// A clause in the rows `rows` of `shape`, the innermost there are: a column of theirs, one they lead to, or an expression.
    fn clause(&mut self, e: &Expr, shape: &Shape, rows: Rows) -> Out<Clause> {
        if let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        {
            if let Some(i) = self.column_in(shape, table.as_deref(), name) {
                return Ok((X::Row(rows, i), shape.cols.get(i).and_then(|c| c.lin)));
            }
            if let Some(c) = table.as_deref().and_then(|t| self.eng.col_id(t, name)) {
                let related = Expr::Call {
                    name: "RELATED".to_string(),
                    name_span: e.span(),
                    args: vec![Some(e.clone())],
                    span: e.span(),
                };
                return Ok((self.scalar(&related)?, Some(c)));
            }
        }
        Ok((self.scalar(e)?, None))
    }

    /// What the column `c` is around the window.
    fn around(&self, c: ColId) -> Around {
        let held = self.contexts.iter().rev().find_map(|x| {
            let i = lineage_at(&x.shape.cols, c)?;
            Some(Around::Row(x.rows, i))
        });
        held.unwrap_or(Around::Filters(c))
    }

    fn placed(&mut self, up: &'static str, c: &Clauses<'_>, of: KeysOf, total: bool) -> Out<(Placed, Shape)> {
        let (table, shape) = self.relation(up, c)?;
        if of == KeysOf::Clauses && !shape.cols.iter().any(|c| c.lin.is_some()) {
            return failed(no_current_row(up));
        }
        let (rows, (partition, mut order, matchby)) = self.within(&shape, |p| {
            let rows = p.contexts.last().map_or(0, |c| c.rows);
            let mut partition = Vec::with_capacity(c.partition.len());
            for e in &c.partition {
                partition.push(p.clause(e, &shape, rows)?);
            }
            let mut order: Vec<(Clause, bool, Blanks)> = Vec::with_capacity(c.order.len());
            for k in &c.order {
                order.push((
                    p.clause(k.expr, &shape, rows)?,
                    k.desc,
                    k.blanks.unwrap_or(c.blanks),
                ));
            }
            let mut matchby = Vec::with_capacity(c.matchby.len());
            for e in &c.matchby {
                let m = p.clause(e, &shape, rows)?;
                if m.1.is_none() {
                    return failed(format!("{up}() MATCHBY takes columns of the model"));
                }
                matchby.push(m);
            }
            Ok((partition, order, matchby))
        })?;
        if order.is_empty() {
            for (i, col) in shape.cols.iter().enumerate() {
                if col.lin.is_none() || !partition.iter().any(|(_, l)| *l == col.lin) {
                    order.push(((X::Row(rows, i), col.lin), false, c.blanks));
                }
            }
        }
        // the columns that tell the current row, each once, by their places in the relation or among the clauses
        let relation = || {
            let cols = shape.cols.iter().enumerate();
            cols.filter_map(|(i, c)| Some((Told::Column(i), c.lin?)))
                .collect::<Vec<_>>()
        };
        let of_clauses = |all: &[Clause], told: fn(usize) -> Told| {
            let all = all.iter().enumerate();
            all.filter_map(|(i, (_, l))| Some((told(i), (*l)?)))
                .collect::<Vec<_>>()
        };
        let mut ties = Vec::new();
        let mut keys = match of {
            _ if !matchby.is_empty() && of != KeysOf::Partition => {
                let mut keys = of_clauses(&matchby, Told::Match);
                keys.extend(of_clauses(&partition, Told::Partition));
                keys
            }
            KeysOf::Relation => {
                let keys = relation();
                if keys.is_empty() {
                    return failed(no_current_row(up));
                }
                keys
            }
            KeysOf::Partition => of_clauses(&partition, Told::Partition),
            KeysOf::Clauses => {
                let mut keys = of_clauses(&partition, Told::Partition);
                let named = order.iter().enumerate();
                let named: Option<Vec<(Told, ColId)>> = named
                    .map(|(i, ((_, l), ..))| Some((Told::Order(i), (*l)?)))
                    .collect();
                match named {
                    Some(named) => {
                        keys.extend(named);
                        if total {
                            ties = relation();
                        }
                    }
                    None => keys.extend(relation()),
                }
                keys
            }
        };
        let mut seen = HashSet::new();
        keys.retain(|(_, c)| seen.insert(*c));
        ties.retain(|(_, c)| seen.insert(*c));
        // (each clause is made again where it is a key: a column, read once)
        let again = |x: &X| match x {
            X::Row(r, i) => Some(X::Row(*r, *i)),
            X::Related(r, c) => Some(X::Related(*r, *c)),
            X::Raised(e) => Some(X::Raised(e.clone())),
            _ => None,
        };
        let mut current = Vec::with_capacity(keys.len());
        for (told, c) in keys {
            let x = match told {
                Told::Column(i) => Some(X::Row(rows, i)),
                Told::Match(i) => matchby.get(i).and_then(|(x, _)| again(x)),
                Told::Partition(i) => partition.get(i).and_then(|(x, _)| again(x)),
                Told::Order(i) => order.get(i).and_then(|((x, _), ..)| again(x)),
            };
            match x {
                Some(x) => current.push((x, self.around(c))),
                None => return undone("a window by a column its table does not lead to"),
            }
        }
        let ties = ties.into_iter().filter_map(|(told, c)| match told {
            Told::Column(i) => Some((i, self.around(c))),
            _ => None,
        });
        let ties = ties.collect();
        let placed = Placed {
            table,
            rows,
            width: shape.cols.len(),
            order: order.into_iter().map(|((x, _), desc, b)| (x, desc, b)).collect(),
            partition: partition.into_iter().map(|(x, _)| x).collect(),
            matchby: matchby.into_iter().map(|(x, _)| x).collect(),
            current,
            ties,
            total: total.then_some(up),
            by_partition: of == KeysOf::Partition,
        };
        Ok((placed, shape))
    }
}

/// Where a column that tells the current row is read.
enum Told {
    Column(usize),
    Match(usize),
    Partition(usize),
    Order(usize),
}

fn scope_of<'s>(fc: &'s FCtx, env: &'s Env) -> Scope<'s> {
    Scope { fc, rc: &[], env }
}
