//! What a chart's analytics will not show as the visual is set up (`bicraft_render::limits` words
//! it): read from the visual alone, before any data. `visual.analytics` returns these limits, the
//! preview adds what the data shows (`preview_analytics.rs`). Also the forecast's settings.
//!
//! Role: validate visual statistics

use bicraft_model::NameCase;
use bicraft_render::limits::Limit;

use super::*;

/// Chart types that stack their values.
const STACKED: &[&str] = &[
    "barChart",
    "columnChart",
    "hundredPercentStackedBarChart",
    "hundredPercentStackedColumnChart",
    "stackedAreaChart",
    "hundredPercentStackedAreaChart",
];
/// Chart types that draw a constant line on a continuous number X axis.
const X_LINES: &[&str] = &[
    "lineChart",
    "areaChart",
    "stackedAreaChart",
    "hundredPercentStackedAreaChart",
    "columnChart",
    "clusteredColumnChart",
    "hundredPercentStackedColumnChart",
];

/// The forecast the preview evaluates: the series' field index and its settings, or the limit
/// that keeps them from being read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ForecastSpec {
    pub series: usize,
    pub params: Result<bicraft_render::forecast::Params, &'static str>,
}

/// The visual's entries of `object` that are on (`enabled` or `show` not false).
fn shown(v: &Visual, object: &str) -> Vec<Value> {
    entries(v, Target::Visual, object)
        .iter()
        .take(MAX_LINES)
        .filter(|e| {
            let p = |k: &str| e.pointer(&format!("/properties/{k}")).and_then(lit_bool);
            p("show") != Some(false) && p("enabled") != Some(false)
        })
        .cloned()
        .collect()
}

/// The visual's forecast, when it is on and its series is bound.
pub(crate) fn forecast_spec(v: &Visual) -> Option<ForecastSpec> {
    let ctx = Ctx::new(v, None);
    shown(v, "forecast").iter().find_map(|e| {
        let meta = e.pointer("/selector/metadata").and_then(Value::as_str)?;
        let f = ctx.field_of_ref(meta)?;
        let series = v.fields.iter().position(|b| same_field(&b.field, f))?;
        let mut o = Map::new();
        let read = e
            .pointer("/properties/transform")
            .and_then(|t| decode_forecast(t, &mut o));
        let whole = |k: &str| {
            o.get(k)
                .and_then(Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
        };
        let params = match read {
            None => Err("forecast_settings"),
            // the unit BIcraft writes for points; the file's other units are not documented
            Some(()) if whole("unit") != Some(7) => Err("forecast_unit"),
            Some(()) => Ok(bicraft_render::forecast::Params {
                length: whole("length").unwrap_or(0),
                ignore_last: whole("ignore_last").unwrap_or(0),
                confidence: o.get("confidence").and_then(Value::as_f64).unwrap_or(0.95),
                season: whole("seasonality"),
            }),
        };
        Some(ForecastSpec { series, params })
    })
}

/// Whether the category axis is set categorical (`categoryAxis.axisType`).
fn categorical_axis(v: &Visual) -> bool {
    entries(v, Target::Visual, "categoryAxis").iter().any(|e| {
        e.pointer("/properties/axisType")
            .and_then(lit_text)
            .is_some_and(|t| t.eq_ignore_ascii_case("Categorical"))
    })
}

/// The data types of the category fields, from the model.
fn category_types(v: &Visual, model: Option<&SemanticModel>) -> Vec<Option<String>> {
    v.fields
        .iter()
        .filter(|b| b.role.eq_ignore_ascii_case("Category"))
        .map(|b| match (&b.field, model) {
            (FieldRef::Column { table, column }, Some(m)) => m
                .tables
                .iter()
                .find(|t| t.name.same_name(table))
                .and_then(|t| t.columns.iter().find(|c| c.name.same_name(column)))
                .and_then(|c| c.data_type.as_tmsl())
                .map(str::to_string),
            _ => None,
        })
        .collect()
}

/// The limits of the visual's analytics that its fields and settings show; without `model`, those
/// that need no data type.
pub(crate) fn spec_limits(v: &Visual, model: Option<&SemanticModel>) -> Vec<Limit> {
    let vt = v.visual_type.as_deref().unwrap_or("");
    let role = |r: &str| v.fields.iter().filter(|b| b.role.eq_ignore_ascii_case(r)).count();
    let multiples = role(SMALL_MULTIPLES_ROLE) > 0;
    let stacked = STACKED.contains(&vt);
    let mut codes: Vec<&'static str> = Vec::new();
    if anomaly_detection(v).is_some() {
        if role("Series") > 0 {
            codes.push("anomaly_legend");
        } else if role("Y") > 1 || role("Y2") > 0 {
            codes.push("anomaly_values");
        } else if multiples {
            codes.push("anomaly_multiples");
        }
    }
    let types = category_types(v, model);
    let continuous = |numeric: bool| match types.as_slice() {
        _ if categorical_axis(v) => false,
        [Some(t)] => matches!(t.as_str(), "int64" | "double" | "decimal") || (!numeric && t == "dateTime"),
        // unknown without a model: the data says it
        [None] => model.is_none(),
        _ => false,
    };
    if let Some(f) = forecast_spec(v) {
        if multiples {
            codes.push("forecast_multiples");
        } else if let Err(code) = f.params {
            codes.push(code);
        } else if !continuous(false) {
            codes.push("forecast_axis");
        } else if f
            .params
            .is_ok_and(|p| p.length > bicraft_render::forecast::MAX_STEPS)
        {
            codes.push("forecast_length");
        }
    }
    if multiples && stacked && !shown(v, "error").is_empty() {
        codes.push("error_multiples");
    }
    if stacked && !shown(v, "trend").is_empty() {
        codes.push("trend_stacked");
    }
    if vt.starts_with("hundredPercent") && !shown(v, "y1AxisReferenceLine").is_empty() {
        codes.push("constant_percent");
    }
    if vt != "scatterChart"
        && !shown(v, "xAxisReferenceLine").is_empty()
        && !(X_LINES.contains(&vt) && continuous(true))
    {
        codes.push("constant_x");
    }
    codes.into_iter().filter_map(Limit::of).collect()
}

#[cfg(test)]
#[path = "visual_extras_limits_tests.rs"]
mod tests;
