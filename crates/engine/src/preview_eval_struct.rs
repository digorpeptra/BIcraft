//! Calculated tables and calculated columns evaluated for a structural PBIX save
//! (`crate::pbix_struct`), with the viewer's DAX evaluator ([`super`]).
//!
//! Data comes from the original `DataModel` (decoded lazily, as for the preview) and from what
//! the save provides: new tables (as literal tables of the preview cache) and the new data of
//! replaced tables (as decoded columns, overriding the stored ones). A calculated table is its
//! expression evaluated in an empty filter context; a calculated column is its expression
//! evaluated once per row of its table, with that row as the row context and no filter. Anything
//! the evaluator does not support is an error with its reason: the save is then refused.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_model::{DataType, SemanticModel};
use bicraft_pbix::structural::EncodedTable;
use bicraft_scan::pool::Looking as _;
use bicraft_vertipaq::{CellValue, CodedColumn};

use super::super::store::{
    ColData, LateColumn, LiteralTable, Miss, VertipaqStore, keyed_table, literal_key, model_table,
};
use super::super::{Ctx, Fail, MAX_BACKUP_BYTES, PreviewLimits, State};
use super::tuples::Held;
use super::{Engine, Env, FCtx, RowB, Scope, Tab, V};

/// Longest time spent evaluating one calculated table or column.
const MAX_TOTAL: Duration = Duration::from_secs(120);

/// A calculated table's result: columns with their (lineage) data type and values.
pub(crate) struct EvalTable {
    pub columns: Vec<(String, Option<DataType>, Vec<CellValue>)>,
    /// Per column, the model column it takes its name and values from, as the engine writes a
    /// calculated table column's `sourceColumn` (`Table[Column]`, names as they are); `None`
    /// for a computed or explicitly named column (`[Name]`).
    pub sources: Vec<Option<String>>,
}

pub(crate) struct StructEval {
    session: crate::Session,
    st: State,
    model: SemanticModel,
    limits: PreviewLimits,
}

impl StructEval {
    /// `data_model`: the package's `DataModel` part (its columns are read when needed).
    pub(crate) fn new(data_model: Option<&[u8]>, model: SemanticModel, max_rows: usize) -> Self {
        let store = data_model.map(|p| VertipaqStore::open(p, MAX_BACKUP_BYTES));
        Self::over(store, model, max_rows)
    }

    /// [`StructEval::new`] over the stored data `store` reads.
    pub(crate) fn over(
        store: Option<Result<VertipaqStore, String>>,
        model: SemanticModel,
        max_rows: usize,
    ) -> Self {
        let st = State {
            store: store.map(|s| s.map(Arc::new)),
            ..State::default()
        };
        let mut ev = Self {
            session: crate::Session::default(),
            st,
            model,
            limits: PreviewLimits {
                rows_per_visual: max_rows,
                top_rows: false,
                offset: 0,
                reduce: false,
                table_rows: max_rows,
                fallback_rows: max_rows,
                budget: MAX_TOTAL,
                now: 0.0,
                utc_offset: 0.0,
            },
        };
        ev.set_clock(None, None);
        ev
    }

    /// The clock `NOW()`/`TODAY()` and `UTCNOW()`/`UTCTODAY()` read in calculated tables and
    /// columns: `utc_ms` (ms since 1899-12-30 UTC, a refresh's start; `None`: now) in local
    /// time, `offset_minutes` (local time minus UTC, `utc_offset_minutes`) or else the process's
    /// local offset at that instant ([`crate::clock`]), as `dax.evaluate` does for measures.
    pub(crate) fn set_clock(&mut self, utc_ms: Option<i64>, offset_minutes: Option<i32>) {
        use crate::preview::filters;
        let utc = utc_ms.map_or_else(filters::now_utc, |ms| ms as f64 / 86_400_000.0);
        let off = offset_minutes.map_or_else(|| filters::offset_days_at(utc), |m| f64::from(m) / 1440.0);
        self.limits.now = utc + off;
        self.limits.utc_offset = off;
    }

    /// Reads the stored data under the names a save gives it: tables (old, new), then columns
    /// (table by its new name, old, new).
    pub(crate) fn rename_stored(
        &mut self,
        tables: &[(String, String)],
        columns: &[(String, String, String)],
    ) {
        if let Some(Ok(store)) = self.st.store.as_mut() {
            // Fresh evaluators own their store; a shared one is copied.
            Arc::make_mut(store).rename(tables, columns);
        }
    }

    /// The folder Power Query sources of tables not provided may read (`None`: no file access).
    pub(crate) fn set_data_root(&mut self, root: Option<std::path::PathBuf>) {
        self.session.data_root = root;
    }

    /// Replaces the model (e.g. once a calculated table's columns are known); provided data is
    /// kept.
    pub(crate) fn set_model(&mut self, model: SemanticModel) {
        self.model = model;
        // Literal tables are keyed by their definition: re-key what was provided.
        let keys: Vec<String> = self.st.literal.keys().cloned().collect();
        for k in keys {
            if let (Some(t), Some((key, _))) = (keyed_table(&self.model, &k), self.st.literal.get_mut(&k)) {
                *key = literal_key(t);
            }
        }
    }

    /// Provides the data of a table: a new table (`stored` false) becomes a literal table; a
    /// table that is also stored (replaced data) overrides its stored columns. Calculated
    /// columns not given yet read as unavailable, never as their stored values.
    pub(crate) fn provide(
        &mut self,
        table: &str,
        rows: usize,
        columns: &[(String, Vec<CellValue>)],
        stored: bool,
    ) -> Result<(), String> {
        let made = columns
            .iter()
            .map(|(n, v)| (n.as_str(), ColData::from_kept(v.clone())));
        self.provide_made(table, rows, made, stored)
    }

    /// [`Self::provide`] of coded columns, and of those of `encoded`, decoded when they are first read.
    pub(crate) fn provide_coded(
        &mut self,
        table: &str,
        rows: usize,
        columns: &[(String, CodedColumn)],
        encoded: Option<&Arc<EncodedTable>>,
        stored: bool,
    ) -> Result<(), String> {
        let lower = table.to_lowercase();
        self.st.late.retain(|(t, _), _| *t != lower);
        let held = |name: &str| columns.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
        if let (Some(encoded), Some(t)) = (encoded, model_table(&self.model, table)) {
            for c in t
                .columns
                .iter()
                .filter(|c| encoded.has(&c.name) && !held(&c.name))
            {
                let (from, name) = (Arc::clone(encoded), c.name.clone());
                let key = (lower.clone(), c.name.to_lowercase());
                self.st.late.insert(key, Arc::new(LateColumn::new(from, name)));
            }
        }
        let made = columns.iter().map(|(n, v)| (n.as_str(), ColData::of_coded(v)));
        self.provide_made(table, rows, made, stored)
    }

    /// Provides the columns of a table of a project's refresh, each read when an expression first asks for it.
    pub(crate) fn provide_kept(&mut self, table: &str, columns: &[bicraft_data::store::StoredColumn]) {
        let lower = table.to_lowercase();
        self.st.late.retain(|(t, _), _| *t != lower);
        for c in columns {
            let key = (lower.clone(), c.name.to_lowercase());
            self.st.late.insert(key, Arc::new(LateColumn::of_kept(c.clone())));
        }
        let key = model_table(&self.model, table).map_or(0, literal_key);
        let rows = columns.first().map_or(0, |c| c.len());
        let table = Arc::new(LiteralTable::of(rows, HashMap::new()));
        self.st.literal.insert(lower, (key, Ok(table)));
    }

    fn provide_made<'c>(
        &mut self,
        table: &str,
        rows: usize,
        columns: impl Iterator<Item = (&'c str, Result<ColData, Miss>)>,
        stored: bool,
    ) -> Result<(), String> {
        let lower = table.to_lowercase();
        let mut map = HashMap::new();
        for (name, data) in columns {
            let data = data.map_err(miss_text)?;
            map.insert(name.to_lowercase(), Arc::new(data));
        }
        if stored {
            self.st.provided_rows.insert(lower.clone(), rows);
            if let Some(t) = model_table(&self.model, table) {
                for c in &t.columns {
                    let key = (lower.clone(), c.name.to_lowercase());
                    let entry = match map.get(&c.name.to_lowercase()) {
                        Some(d) => Ok(Arc::clone(d)),
                        None => Err(Miss::Unavailable(format!(
                            "column '{}'[{}] is not computed yet",
                            t.name, c.name
                        ))),
                    };
                    self.st.columns.insert(key, entry);
                }
            }
        } else {
            let key = model_table(&self.model, table).map_or(0, literal_key);
            self.st
                .literal
                .insert(lower, (key, Ok(Arc::new(LiteralTable::of(rows, map)))));
        }
        Ok(())
    }

    /// Provides the computed values of one column (a calculated column of a provided or stored
    /// table), so later expressions can read it.
    pub(crate) fn provide_column(
        &mut self,
        table: &str,
        column: &str,
        values: &CodedColumn,
    ) -> Result<(), String> {
        let data = Arc::new(ColData::of_coded(values).map_err(miss_text)?);
        let lower = table.to_lowercase();
        if let Some((_, Ok(lit))) = self.st.literal.get_mut(&lower) {
            let mut next = LiteralTable::of(lit.rows, lit.columns.clone());
            next.waiting = lit.waiting.clone();
            next.waiting.remove(&column.to_lowercase());
            next.columns.insert(column.to_lowercase(), data);
            *lit = Arc::new(next);
        } else {
            self.st.columns.insert((lower, column.to_lowercase()), Ok(data));
        }
        Ok(())
    }

    /// Marks a column as not computed yet: what is stored under its name is not read.
    pub(crate) fn pending_column(&mut self, table: &str, column: &str) {
        let lower = table.to_lowercase();
        if !self.st.literal.contains_key(&lower) {
            let why = format!("column '{table}'[{column}] is not computed yet");
            self.st
                .columns
                .insert((lower, column.to_lowercase()), Err(Miss::Unavailable(why)));
        }
    }

    /// Reads a column as stored again.
    pub(crate) fn forget_column(&mut self, table: &str, column: &str) {
        self.st
            .columns
            .remove(&(table.to_lowercase(), column.to_lowercase()));
    }

    /// Reads a table as stored again.
    pub(crate) fn forget_table(&mut self, table: &str) {
        let lower = table.to_lowercase();
        self.st.provided_rows.remove(&lower);
        self.st.columns.retain(|(t, _), _| *t != lower);
    }

    /// Evaluates a calculated table expression.
    pub(crate) fn table(&mut self, expression: &str) -> Result<EvalTable, String> {
        let expression = &crate::udf::expand_calls(&self.model, expression);
        let mut ctx = Ctx {
            s: &self.session,
            st: &mut self.st,
            model: &self.model,
            limits: &self.limits,
        };
        calculated_table(&mut ctx, expression)
    }

    /// Evaluates a calculated column of `table`: one value per row.
    pub(crate) fn column(&mut self, table: &str, expression: &str) -> Result<CodedColumn, String> {
        let expr = parse(&crate::udf::expand_calls(&self.model, expression))?;
        let mut ctx = Ctx {
            s: &self.session,
            st: &mut self.st,
            model: &self.model,
            limits: &self.limits,
        };
        let mut eng = Engine::new(&mut ctx);
        eng.ready_to_go_back(expression, &expr);
        let expr = eng.with_variables(expr);
        let t = eng
            .table_id(table)
            .ok_or_else(|| format!("table '{table}' is not in the model"))?;
        let n = eng.rows(t).map_err(Fail::told)?;
        let fc = FCtx::default();
        let env = Env::new();
        let start = Instant::now();
        let mut out = CodedColumn::with_capacity(n);
        // the rows at once, when what the expression asks for each can be (`preview_eval_over.rs`)
        let all: Vec<u32> = (0..u32::try_from(n).map_err(|_| "too many rows".to_string())?).collect();
        let around = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        let (time, work) = (eng.max_time, eng.max_work);
        (eng.max_time, eng.max_work) = (MAX_TOTAL, u64::MAX);
        if let Some(made) = eng.rows_by_plan(t, &expr, None) {
            // (a stored column spells equal texts one way)
            let pool = eng.ctx.st.memory.process_pool();
            return made.map_err(Fail::told)?.into_coded(&eng.text_keys(), pool);
        }
        let rows = Tab::rows_of(t, all);
        // an expression of one column: once for each of its values (`preview_eval_made.rs`; an error is said
        // with its row, below)
        if let Ok(Some(Held::Made { data, codes })) = eng.held_column(&rows, &expr, &around) {
            let mut values: Vec<CellValue> = data.values.cells().skip(1).map(Cow::into_owned).collect();
            super::super::whole::one_kind(&mut values);
            return CodedColumn::from_codes(values, codes.to_vec()).map_err(|e| e.to_string());
        }
        let at_once = eng.each_cells(&rows, &expr, &around);
        (eng.max_time, eng.max_work) = (time, work);
        let known = at_once.map_err(Fail::told)?;
        for (row, v) in known.iter().flatten().enumerate() {
            out.push(held(v, row)?).map_err(|e| e.to_string())?;
        }
        let left = if known.is_some() { 0..0 } else { 0..n };
        for row in left {
            if start.elapsed() > MAX_TOTAL {
                return Err(format!(
                    "evaluating the column over {n} rows takes more than {} s",
                    MAX_TOTAL.as_secs()
                ));
            }
            // The evaluator's per-expression budget applies to each row.
            eng.work = 0;
            eng.start = Instant::now();
            let rc = [RowB::Row {
                table: t,
                row: u32::try_from(row).map_err(|_| "too many rows".to_string())?,
            }];
            let scope = Scope {
                fc: &fc,
                rc: &rc,
                env: &env,
                depth: 0,
                mdepth: 0,
            };
            let v = eng
                .scalar(&expr, &scope)
                .map_err(|f| format!("row {}: {}", row.saturating_add(1), f.told()))?;
            out.push(held(&v, row)?).map_err(|e| e.to_string())?;
        }
        out.map_distinct(|d| {
            let mut d = d.to_vec();
            super::super::whole::one_kind(&mut d);
            d
        })
        .map_err(|e| e.to_string())
    }
}

/// The value of row `row` (from 0) as a column holds it.
fn held(v: &V, row: usize) -> Result<CellValue, String> {
    v.stored()
        .map_err(|f| format!("row {}: {}", row.saturating_add(1), f.told()))
}

fn miss_text(m: Miss) -> String {
    match m {
        Miss::Unavailable(r) | Miss::Error(r) => r,
    }
}

/// Evaluates calculated table `expression` over the data of `ctx`, in an empty filter context.
pub(crate) fn calculated_table(ctx: &mut Ctx<'_>, expression: &str) -> Result<EvalTable, String> {
    let expr = parse(expression)?;
    let mut eng = Engine::new(ctx);
    eng.ready_to_go_back(expression, &expr);
    let expr = eng.with_variables(expr);
    let fc = FCtx::default();
    let env = Env::new();
    let scope = Scope {
        fc: &fc,
        rc: &[],
        env: &env,
        depth: 0,
        mdepth: 0,
    };
    let tab = match eng.table_by_plan(&expr) {
        Some(made) => made,
        None => eng.table(&expr, &scope),
    };
    let tab = tab.map_err(Fail::told)?;
    // Rows of a model table: its columns but the hidden row number, then the added ones.
    let cols = eng.tab_cols(&tab);
    // read column by column: a list of rows would take twice as much again
    let bytes = tab
        .len()
        .saturating_mul(cols.len())
        .saturating_mul(size_of::<CellValue>());
    let n = tab.len();
    let _held = eng
        .charge_bytes(&|| format!("the {n} rows of the calculated table"), bytes)
        .map_err(Fail::told)?;
    bicraft_mem::fits_in_fact(bytes)
        .map_err(|e| format!("the {n} rows of the calculated table do not fit in memory: {e}"))?;
    let mut columns: Vec<(String, Option<DataType>, Vec<CellValue>)> = Vec::new();
    let mut sources = Vec::new();
    for (i, c) in cols.iter().enumerate() {
        let lineage = c.lin.and_then(|l| eng.cols.get(l)).map(|info| {
            let table = eng.tabs.get(info.table).map_or("", |t| t.name.as_str());
            (table.to_string(), info.name.clone())
        });
        // A column that lost its lineage (`UNION` of different columns) keeps the first
        // table's column as its source.
        let origin = c.origin.and_then(|l| eng.cols.get(l)).map(|info| {
            let table = eng.tabs.get(info.table).map_or("", |t| t.name.as_str());
            format!("{table}[{}]", info.name)
        });
        let (name, source) = match lineage {
            None if origin.is_some() => (eng.tcol_name(c), origin),
            // An unnamed `SELECTCOLUMNS` column `T[C]` becomes `T_C` in a calculated table.
            Some((table, column)) if c.qualified => {
                (format!("{table}_{column}"), Some(format!("{table}[{column}]")))
            }
            Some((table, column)) if c.name.is_none() => (column.clone(), Some(format!("{table}[{column}]"))),
            _ => (eng.tcol_name(c), None),
        };
        sources.push(source);
        let data_type = c.ty.or_else(|| c.lin.and_then(|l| eng.col_type(l)));
        if columns.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(&name)) {
            return Err(format!("the result has two columns named `{name}`"));
        }
        let values = eng
            .tab_column(&tab, i)
            .map_err(Fail::told)?
            // (in the place of the values)
            .into_iter()
            .enumerate()
            .looking()
            .map(|(row, v)| held(&v, row))
            .collect::<Result<_, String>>()
            .map_err(|e| format!("column [{name}], {e}"))?;
        columns.push((name, data_type, values));
    }
    Ok(EvalTable { columns, sources })
}

fn parse(expression: &str) -> Result<bicraft_dax::ast::Expr, String> {
    let (expr, diags) = bicraft_dax::parse_expression(expression);
    if let Some(d) = diags.iter().find(|d| d.severity == bicraft_dax::Severity::Error) {
        return Err(format!("the expression does not parse: {}", d.message));
    }
    expr.ok_or_else(|| "the expression does not parse".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A column reference resolved at an address is not taken for another one later built at
    /// the same address: arguments the evaluator builds anew (the levels of `ADDMISSINGITEMS`)
    /// reuse freed memory, and the cache by address read `Region[Region]` for `Region[Manager]`.
    #[test]
    fn a_reused_expression_address_resolves_its_own_column() {
        let model = bicraft_tmsl::read(
            r#"{"name": "m", "model": {"tables": [{"name": "Region", "columns": [
                {"name": "Region", "dataType": "string", "sourceColumn": "Region"},
                {"name": "Manager", "dataType": "string", "sourceColumn": "Manager"}]}]}}"#,
        )
        .unwrap();
        let mut ev = StructEval::new(None, model, 10);
        let mut ctx = Ctx {
            s: &ev.session,
            st: &mut ev.st,
            model: &ev.model,
            limits: &ev.limits,
        };
        let mut eng = Engine::new(&mut ctx);
        let mut slot = Box::new(parse("Region[Region]").unwrap());
        let first = eng.col_arg(&slot, &[], "t").unwrap();
        *slot = parse("Region[Manager]").unwrap();
        let second = eng.col_arg(&slot, &[], "t").unwrap();
        assert_ne!(first, second);
        assert_eq!(Some(second), eng.col_id("Region", "Manager"));
    }

    /// Rows read by passes over a table's columns count for less than rows visited one by one: ten passes fit where
    /// three visits of every row do not.
    #[test]
    fn a_pass_over_the_rows_counts_for_less_than_visiting_them() {
        let model = bicraft_tmsl::read(
            r#"{"name": "m", "model": {"tables": [{"name": "T", "columns": [
                {"name": "Id", "dataType": "int64", "sourceColumn": "Id"}]}]}}"#,
        )
        .unwrap();
        let mut ev = StructEval::new(None, model, 10_000);
        let ids: Vec<CellValue> = (0..5000).map(CellValue::Int).collect();
        ev.provide("T", ids.len(), &[("Id".to_string(), ids)], false)
            .unwrap();
        let mut ctx = Ctx {
            s: &ev.session,
            st: &mut ev.st,
            model: &ev.model,
            limits: &ev.limits,
        };
        let mut eng = Engine::new(&mut ctx);
        let t = eng.table_id("T").unwrap();
        eng.max_work = 2 * 5000;
        for _ in 0..10 {
            assert_eq!(eng.visible_rows(&FCtx::default(), t).unwrap().len(), 5000);
        }
        eng.work = 0;
        assert!((0..3).any(|_| eng.tick(5000).is_err()));
    }

    /// A calculated column whose values are nearly all different is refused as it grows past the memory limit, not once it
    /// is made: thirty million of them ended the process (G1068).
    #[test]
    fn a_growing_column_reserves_what_it_takes() {
        let model = bicraft_tmsl::read(
            r#"{"name": "m", "model": {"tables": [{"name": "T", "columns": [
                {"name": "Id", "dataType": "int64", "sourceColumn": "Id"}]}]}}"#,
        )
        .unwrap();
        let mut ev = StructEval::new(None, model, 10_000);
        let ids: Vec<CellValue> = (0..5000).map(CellValue::Int).collect();
        ev.provide("T", ids.len(), &[("Id".to_string(), ids)], false)
            .unwrap();
        let e = "1 / (T[Id] + 7) + T[Id] / 3";
        let made = ev.column("T", e).unwrap();
        assert_eq!(made.len(), 5000);
        let pool = bicraft_mem::Pool::new();
        pool.set_limit(Some(made.heap_bytes()));
        ev.st.memory.pool = Some(Box::leak(Box::new(pool)));
        let why = ev.column("T", e).unwrap_err();
        assert!(
            why.contains("values need about") && why.contains("over the memory limit"),
            "{why}"
        );
    }
}
