//! Calculated columns the stored data does not hold, evaluated for the Data view's rows
//! (`table.rows`, `preview_rows.rs`) with the viewer's DAX evaluator ([`super`]): the expression
//! once per asked row, with that row as the row context and no filter, as a calculated column is
//! defined (and as `preview_eval_struct.rs` computes one for a structural save).

use std::time::{Duration, Instant};

use bicraft_model::DataType;
use bicraft_vertipaq::CellValue;

use super::super::store::ColData;
use super::super::{Ctx, Fail};
use super::{Engine, Env, FCtx, RowB, Scope};

/// `values` as a column of type `ty` holds them: a number in a date/time column is the date it
/// stands for (Desktop's day, hour, minute and second bins compute serial numbers into a
/// date/time column, docs/formats/groups.md).
pub(crate) fn as_declared(mut values: Vec<CellValue>, ty: DataType) -> Vec<CellValue> {
    if ty == DataType::DateTime {
        for v in &mut values {
            match *v {
                CellValue::Int(n) => *v = CellValue::DateTime(n as f64),
                CellValue::Real(x) => *v = CellValue::DateTime(x),
                _ => {}
            }
        }
    }
    values
}

/// The values of calculated column `expression` of `table` at `rows` (row indexes of the
/// table), in that order; an error names the first row that fails. `budget` caps the whole run.
pub(crate) fn calc_rows(
    ctx: &mut Ctx<'_>,
    table: &str,
    expression: &str,
    rows: &[u32],
    budget: Duration,
) -> Result<Vec<CellValue>, String> {
    ctx.st.defining = ctx.st.defining.saturating_add(1);
    let values = rows_of(ctx, table, expression, rows, budget);
    ctx.st.defining = ctx.st.defining.saturating_sub(1);
    values
}

/// The calculated column `expression` of `table` in every row, declared `ty`, each different value made and stored once;
/// `None`: it is made of the values of its rows ([`calc_rows`]), or an error is told with its row.
pub(crate) fn calc_column(
    ctx: &mut Ctx<'_>,
    table: &str,
    expression: &str,
    ty: DataType,
) -> Option<Result<ColData, String>> {
    let expression = crate::udf::expand_calls(ctx.model, expression);
    let (expr, diags) = bicraft_dax::parse_expression(&expression);
    if diags.iter().any(|d| d.severity == bicraft_dax::Severity::Error) {
        return None;
    }
    let mut expr = expr?;
    bicraft_dax::name_home_table(&mut expr, table);
    ctx.st.defining = ctx.st.defining.saturating_add(1);
    let model = ctx.model;
    let made = {
        let mut eng = Engine::new(ctx);
        let expr = eng.with_variables(expr);
        eng.table_id(table).and_then(|t| {
            eng.column_by_plan(t, &expr, |mut values| {
                super::super::whole::one_kind(&mut values);
                crate::datasrc::stored_values(model, false, &as_declared(values, ty))
            })
        })
    };
    ctx.st.defining = ctx.st.defining.saturating_sub(1);
    made.map(|c| c.map(ColData::into_loaded).map_err(Fail::told))
}

fn rows_of(
    ctx: &mut Ctx<'_>,
    table: &str,
    expression: &str,
    rows: &[u32],
    budget: Duration,
) -> Result<Vec<CellValue>, String> {
    let expression = crate::udf::expand_calls(ctx.model, expression);
    let (expr, diags) = bicraft_dax::parse_expression(&expression);
    if let Some(d) = diags.iter().find(|d| d.severity == bicraft_dax::Severity::Error) {
        return Err(format!("the expression does not parse: {}", d.message));
    }
    let mut expr = expr.ok_or_else(|| "the expression does not parse".to_string())?;
    bicraft_dax::name_home_table(&mut expr, table);
    let mut eng = Engine::new(ctx);
    eng.ready_to_go_back(&expression, &expr);
    let expr = eng.with_variables(expr);
    let t = eng
        .table_id(table)
        .ok_or_else(|| format!("table '{table}' is not in the model"))?;
    let n = eng.rows(t).map_err(Fail::told)?;
    let fc = FCtx::default();
    let env = Env::new();
    let start = Instant::now();
    let mut out = Vec::with_capacity(rows.len());
    let there: Vec<u32> = rows.iter().copied().filter(|r| (*r as usize) < n).collect();
    if let Some(made) = eng.rows_by_plan(t, &expr, Some(&there)) {
        let made = made.map_err(Fail::told)?;
        let mut made = made.iter();
        for &row in rows {
            let own = if (row as usize) < n { made.next() } else { None };
            out.push(match own {
                Some(Ok(v)) => v
                    .stored()
                    .map_err(|f| format!("row {}: {}", u64::from(row).saturating_add(1), f.told()))?,
                Some(Err(f)) => {
                    let why = Fail::clone(&f).told();
                    return Err(format!("row {}: {why}", u64::from(row).saturating_add(1)));
                }
                None => CellValue::Null,
            });
        }
        super::super::whole::one_kind(&mut out);
        return Ok(out);
    }
    for &row in rows {
        if usize::try_from(row).map_or(true, |r| r >= n) {
            out.push(CellValue::Null);
            continue;
        }
        if start.elapsed() > budget {
            return Err(format!(
                "computing the column takes more than {} s",
                budget.as_secs()
            ));
        }
        if crate::call_scope::cancelled() {
            return Err("cancelled".into());
        }
        // the evaluator's per-expression budget applies to each row
        eng.work = 0;
        eng.start = Instant::now();
        let rc = [RowB::Row { table: t, row }];
        let scope = Scope {
            fc: &fc,
            rc: &rc,
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        let v = eng
            .scalar(&expr, &scope)
            .and_then(|v| v.stored())
            .map_err(|f| format!("row {}: {}", u64::from(row).saturating_add(1), f.told()))?;
        out.push(v);
    }
    super::super::whole::one_kind(&mut out);
    Ok(out)
}
