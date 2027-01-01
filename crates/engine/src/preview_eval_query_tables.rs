//! A query's own tables (`DEFINE TABLE T = …`) as tables of the evaluation: `T[c]` is a column like a
//! model table's, wherever a function takes one (`SUM`, `VALUES`, `SUMMARIZECOLUMNS`, a filter of
//! `CALCULATE`), with a lineage of its own and no relationship
//! (<https://learn.microsoft.com/dax/virtual-table-statement-dax>, "Remark"). Its rows are computed
//! once, when it is defined.
//!
//! A `TABLE` named like a model table hides it for the definitions and statements that follow. What
//! the model's own measures then read is documented nowhere: a query that would tell is refused.
//!
//! Role: evaluate dax-query table

use bicraft_model::NameCase;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bicraft_dax::Span;
use bicraft_dax::ast::{Define, Query};
use bicraft_dax::deps::ObjectRef;
use bicraft_dax::rename::{Renamer, Site};
use bicraft_model::{DataType, SemanticModel};
use bicraft_vertipaq::CellValue;

use super::super::Fail;
use super::super::memory::base_bytes;
use super::super::store::ColData;
use super::{ColInfo, Engine, Tab, TabInfo, V, factrows, spell_once, unsupported};

impl Engine<'_, '_> {
    /// Adds the query table `name` with the rows of `tab`: from here on its name is this table's.
    pub(super) fn add_query_table(&mut self, name: &str, tab: &Tab) -> Result<(), Fail> {
        let cols = self.tab_cols(tab);
        let rows = self.tab_values(tab)?;
        let n = rows.len();
        if u32::try_from(n).is_err() {
            return unsupported("a table with too many rows");
        }
        self.tick(n.saturating_mul(cols.len()))?;
        let lower = name.to_lowercase();
        let t = self.tabs.len();
        let keys = self.text_keys();
        let _building = self.charge_bytes(
            &|| format!("a column of the query's table {name} ({n} rows)"),
            n.saturating_mul(std::mem::size_of::<CellValue>().saturating_add(4)),
        )?;
        let mut added: Vec<(ColInfo, Option<DataType>)> = Vec::with_capacity(cols.len());
        for (i, c) in cols.iter().enumerate() {
            let mut values: Vec<CellValue> = rows
                .iter()
                .map(|r| r.get(i).map_or(Ok(CellValue::Null), V::stored))
                .collect::<Result<_, Fail>>()
                .map_err(|f| Fail::dax(format!("column [{}]: {}", self.tcol_name(c), f.told())))?;
            let date = values.iter().any(|v| matches!(v, CellValue::DateTime(_)));
            let other = values
                .iter()
                .any(|v| !matches!(v, CellValue::DateTime(_) | CellValue::Null));
            if date && other {
                // the two are one value to a column's dictionary
                return unsupported(format!(
                    "column [{}] of dates and other values in a query's table",
                    self.tcol_name(c)
                ));
            }
            spell_once(
                values.iter_mut().filter_map(|v| match v {
                    CellValue::Text(t) => Some(t),
                    _ => None,
                }),
                &keys,
            );
            let ty = c.ty.or_else(|| c.lin.and_then(|l| self.col_type(l)));
            super::super::whole::one_kind_as(&mut values, ty);
            let data = ColData::from_stored(values).map_err(Fail::Miss)?;
            self.keep_charge(
                &|| format!("the query's table {name} ({n} rows)"),
                base_bytes(&data),
            )?;
            let info = ColInfo {
                table: t,
                name: self.tcol_name(c),
                date,
                row_number: false,
                hidden_key: None,
                data: Some(Arc::new(data)),
                index: None,
                nums: None,
                ranks: None,
                dates: None,
                date_codes: None,
            };
            added.push((info, ty));
        }

        // a model table of the same name: its columns, and what was resolved to them, are hidden
        let hides = Arc::make_mut(&mut self.tab_ix).insert(lower.clone(), t).is_some();
        self.own_store(hides);
        if hides {
            Arc::make_mut(&mut self.col_ix).retain(|(of, _), _| *of != lower);
            self.refs.clear();
            self.facts = factrows::Facts::default();
        }
        let mut named: HashMap<String, usize> = HashMap::new();
        for (info, _) in &added {
            let uses = named.entry(info.name.to_lowercase()).or_default();
            *uses = uses.saturating_add(1);
        }
        let mut ids = Vec::with_capacity(added.len());
        for (info, ty) in added {
            let c = self.cols.len();
            let column = info.name.to_lowercase();
            // of two columns with one name, the name tells neither ([`Engine::repeated_column`])
            if named.get(&column) == Some(&1) {
                Arc::make_mut(&mut self.col_ix).insert((lower.clone(), column), c);
            }
            // (a type that is not known is not the hidden table's column's: [`Engine::col_type`])
            if let Some(ty) = ty.or(hides.then_some(DataType::Unknown)) {
                self.col_types.insert(c, ty);
                self.measure_types.clear();
            }
            self.cols.push(info);
            ids.push(c);
        }
        self.tabs.push(TabInfo {
            name: name.to_string(),
            lower,
            cols: ids,
            rows: Some(n),
            blank_row: Some(false),
            hidden_blank: false,
            unique_col: None,
            date_table: false,
            imported: false,
            query: true,
        });
        Ok(())
    }

    /// Whether query table `table` has two columns named `name` (`CROSSJOIN` of two tables that both
    /// have it).
    pub(super) fn repeated_column(&self, table: &str, name: &str) -> bool {
        let Some(t) = self.table_id(table).and_then(|t| self.tabs.get(t)) else {
            return false;
        };
        let named = t
            .cols
            .iter()
            .filter_map(|c| self.cols.get(*c))
            .filter(|c| c.name.same_name(name))
            .count();
        t.query && named > 1
    }

    /// The rest of this evaluation keeps its results apart: those of the query's tables are for this
    /// query only, and the session gets back what it had kept for the next one. It starts from what is kept of the model's
    /// tables, unless one of the query `hides` a table of that name: a text that names it then means another.
    fn own_store(&mut self, hides: bool) {
        if !hides && self.store.as_ref().is_some_and(|s| s.private) {
            return;
        }
        let Some(mut kept) = self.store.take() else {
            return;
        };
        let (pool, class) = {
            let m = &self.ctx.st.memory;
            (m.pool(), m.kept_class())
        };
        let empty = pool.empty(class);
        let mut own = match hides {
            true => kept.like(empty),
            false => kept.lent_beside(empty),
        };
        own.measures = kept.measures;
        own.private = true;
        own.beside = !hides;
        if !kept.private {
            kept.end_evaluation();
            kept.sync_res();
            self.ctx.st.storage = Some(kept);
        }
        self.store = Some(own);
    }

    /// `[name]` read in a row of the query's table `table` is its column, also where a measure has
    /// that name. The storage engine's paths take such a name for the measure: when the rest of the
    /// query (`text`) writes one, it runs without them.
    #[cfg(test)]
    pub(super) fn heed_measure_names(&mut self, table: &str, q: &Query, text: &str) {
        if self.store.is_none() {
            return;
        }
        let of = self.table_id(table).and_then(|t| self.tabs.get(t));
        let Some(t) = of.filter(|t| t.query) else {
            return;
        };
        let names: Vec<String> = t
            .cols
            .iter()
            .filter_map(|c| self.cols.get(*c))
            .map(|c| c.name.clone())
            .collect();
        let pieces = pieces(q);
        let others = pieces
            .iter()
            .filter(|p| match p.at.and_then(|i| q.defines.get(i)) {
                Some(Define::Table { name, .. }) => !name.eq_ignore_ascii_case(table),
                _ => true,
            })
            .map(|p| p.span);
        // (a measure of the query may iterate the table)
        let measures = q.defines.iter().filter_map(|d| match d {
            Define::Measure { expr_span, .. } => Some(*expr_span),
            _ => None,
        });
        let rest: Vec<&str> = others
            .chain(measures)
            .filter_map(|span| text.get(span.start..span.end))
            .collect();
        for name in names {
            if self.measure_def(None, &name).is_some() && rest.iter().any(|r| written_alone(r, &name)) {
                self.store = None;
                return;
            }
        }
    }
}

/// Whether `text` writes `[name]` without a table's name right before it.
#[cfg(test)]
fn written_alone(text: &str, name: &str) -> bool {
    let (text, name) = (text.to_lowercase(), name.replace(']', "]]").to_lowercase());
    let name = format!("[{name}]");
    text.match_indices(&name).any(|(at, _)| {
        !text
            .get(..at)
            .and_then(|before| before.chars().next_back())
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '\'' | '.'))
    })
}

/// An expression a query evaluates by itself: a definition's but a measure's, a function's or a
/// visual calculation's, a statement's or a key's of its `ORDER BY`.
struct Piece<'q> {
    span: Span,
    /// The definition's place among the query's; `None`: a statement's.
    at: Option<usize>,
    /// The table whose rows a `COLUMN` is computed over.
    home: Option<&'q str>,
}

fn pieces(q: &Query) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    for (i, d) in q.defines.iter().enumerate() {
        let (span, home) = match d {
            Define::Var { expr_span, .. } => (*expr_span, None),
            Define::Table { expr_span, .. } => (*expr_span, None),
            Define::Column { table, expr_span, .. } => (*expr_span, Some(table.as_str())),
            Define::Measure { .. } | Define::Function { .. } => continue,
        };
        out.push(Piece {
            span,
            at: Some(i),
            home,
        });
    }
    for st in &q.statements {
        let keys = st.order_by.iter().map(|k| k.expr_span);
        out.extend(std::iter::once(st.expr_span).chain(keys).map(|span| Piece {
            span,
            at: None,
            home: None,
        }));
    }
    out
}

/// Refuses the query (`text`) when one of its tables is named like a table of `model` that a measure
/// of the model reads for it, or that an earlier definition reads: which of the two tables the engine
/// takes there is not documented. `model` has the query's measures; `told`: whether the caller may know of a table of
/// that name (one their roles hide is read by nothing they may ask for).
pub(super) fn check_hidden(
    q: &Query,
    model: &SemanticModel,
    text: &str,
    told: impl Fn(&str) -> bool,
) -> Result<(), String> {
    for (own, d) in q.defines.iter().enumerate() {
        let Define::Table { name, .. } = d else { continue };
        let Some(hidden) = model.table(name).filter(|_| told(name)) else {
            continue;
        };
        let no = |why: String| {
            Err(format!(
                "not supported by bicraft's DAX evaluator: TABLE {name} has the name of a model table, and \
                 {why}; give the query's table another name"
            ))
        };
        let items = |t: &bicraft_model::Table| {
            t.extra
                .get("calculationGroup")
                .is_some_and(|g| g.to_string().to_lowercase().contains(&name.to_lowercase()))
        };
        if model.tables.iter().any(items) {
            return no("a calculation group of the model reads that one".into());
        }
        let renamer = Renamer::new(model);
        for p in pieces(q).iter().filter(|p| p.at != Some(own)) {
            let earlier = p.at.is_some_and(|at| at < own);
            match reader(&renamer, q, model, text, p, &hidden.name) {
                Some(Reader::Model(m)) => return no(format!("measure [{m}] of the model reads that one")),
                Some(Reader::Query) if earlier => {
                    return no("a definition before it reads that one".into());
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// What reads a table for an expression.
enum Reader {
    /// The query's own text: the expression or a measure the query defines.
    Query,
    /// This measure of the model.
    Model(String),
}

/// What reads `table` when `piece` is evaluated: a measure of the model first.
fn reader(
    renamer: &Renamer<'_>,
    q: &Query,
    model: &SemanticModel,
    text: &str,
    piece: &Piece<'_>,
    table: &str,
) -> Option<Reader> {
    let defined: HashSet<String> = q
        .defines
        .iter()
        .filter(|d| matches!(d, Define::Measure { .. }))
        .map(|d| d.name().to_lowercase())
        .collect();
    let mut found = None;
    let mut seen: HashSet<String> = HashSet::new();
    let site = Site {
        home: piece.home,
        row_context: piece.home.is_some(),
        udf: false,
    };
    let mut todo = vec![(text.get(piece.span.start..piece.span.end)?, site, None)];
    while let Some((text, site, measure)) = todo.pop() {
        for r in renamer.references(text, site).unwrap_or_default() {
            match r {
                ObjectRef::Table { name } | ObjectRef::Column { table: name, .. }
                    if name.eq_ignore_ascii_case(table) =>
                {
                    match measure {
                        Some(m) => return Some(Reader::Model(m)),
                        None => found = Some(Reader::Query),
                    }
                }
                ObjectRef::Measure { table: home, name } if seen.insert(name.to_lowercase()) => {
                    let Some(m) = model.table(&home).and_then(|t| t.measure(&name)) else {
                        continue;
                    };
                    let site = Site {
                        home: model.table(&home).map(|t| t.name.as_str()),
                        ..Site::default()
                    };
                    // what a measure of the model uses is read by the model
                    let by = match &measure {
                        Some(_) => Some(name.clone()),
                        None => (!defined.contains(&name.to_lowercase())).then(|| name.clone()),
                    };
                    todo.push((m.expression.as_str(), site, by));
                }
                _ => {}
            }
        }
    }
    found
}
