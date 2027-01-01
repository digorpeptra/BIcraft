//! A date with its time on an axis, shown by year, month, day or hour (`visual.group_dates`): the
//! bins column of `column.group` takes the place of the column in the visual, in one step.
//! Role: edit visual field

use bicraft_model::{DataType, NameCase};
use bicraft_report::{FieldBinding, FieldRef};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_str, str_param};
use crate::refs::{field_text, same_field};
use crate::report::{bindings_json, page_at_mut, page_index, parts, visual_index};

/// The units a date is shown by.
pub(crate) const UNITS: &[&str] = &["year", "month", "day", "hour"];

/// Most names tried for the new column.
const MAX_NAMES: usize = 1_000;

/// `visual.group_dates {page, visual, role, field | index, unit, name?}`.
pub(crate) fn visual_group_dates(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual", "role", "field", "index", "unit", "name"])?;
    let (page, visual, role) = (
        str_param(p, "page")?,
        str_param(p, "visual")?,
        str_param(p, "role")?,
    );
    let unit = str_param(p, "unit")?;
    let unit = UNITS
        .iter()
        .find(|u| u.eq_ignore_ascii_case(unit))
        .ok_or_else(|| format!("unknown unit `{unit}` (units: {})", UNITS.join(", ")))?;
    let (model, r) = parts(s)?;
    let pi = page_index(r, page)?;
    let shown = page_at_mut(r, pi)?;
    let vi = visual_index(shown, visual)?;
    let v = shown
        .visuals
        .get(vi)
        .ok_or("internal: visual index out of range")?;
    let at = crate::visual_fields::source_position(v, p, role)?;
    let binding = v.fields.get(at).ok_or("internal: binding index out of range")?;
    let FieldRef::Column { table, column } = &binding.field else {
        return Err(format!(
            "{} is not a column shown as it is: only a date column is shown by year, month, day or hour",
            field_text(&binding.field)
        ));
    };
    let (table, column) = (table.clone(), column.clone());
    let m = model.ok_or("showing dates by day or month needs the model (open one with the report)")?;
    let t = m
        .table(&table)
        .ok_or_else(|| crate::not_found::table(m, &table))?;
    let c = t
        .column(&column)
        .ok_or_else(|| crate::not_found::column(t, &column))?;
    if c.data_type != DataType::DateTime {
        return Err(format!("'{table}'[{column}] is not a date"));
    }
    // the bins of that unit somebody already made are used again
    let same_bins = |x: &&bicraft_model::Column| {
        crate::groups::column_definition(x).is_some_and(|d| {
            let is = |k: &str, v: &Value| d.get(k) == Some(v);
            d.get("column")
                .and_then(Value::as_str)
                .is_some_and(|n| n.same_name(&column))
                && is("kind", &json!("bin"))
                && is("unit", &json!(unit))
                && d.get("bin_size").and_then(Value::as_f64) == Some(1.0)
        })
    };
    let there = t.columns.iter().find(same_bins).map(|x| x.name.clone());
    let name = match opt_str(p, "name")? {
        Some(n) => n.trim().to_string(),
        None => format!("{column} ({unit})"),
    };
    let taken = |n: &str| {
        t.columns.iter().any(|x| x.name.same_name(n)) || t.measures.iter().any(|x| x.name.same_name(n))
    };
    let free = if taken(&name) {
        (2..MAX_NAMES)
            .map(|i| format!("{name} {i}"))
            .find(|n| !taken(n))
            .unwrap_or_else(|| name.clone())
    } else {
        name
    };

    let saved = (s.model.clone(), s.model_error.clone(), s.dirty);
    let (made, written) = match there {
        Some(n) => (Value::Null, n),
        None => {
            let made = crate::groups::group(
                s,
                &json!({"table": table, "column": column, "name": free, "kind": "bin",
                        "bin_size": 1, "unit": unit}),
            )?;
            let n = made.get("column").and_then(Value::as_str).unwrap_or(&free);
            let n = n.to_string();
            (made, n)
        }
    };
    match put(s, (pi, vi), at, &table, &written) {
        Ok(mut out) => {
            out["table"] = json!(table);
            out["column"] = json!(written);
            out["unit"] = json!(unit);
            out["added"] = json!(!made.is_null());
            out["warnings"] = made.get("warnings").cloned().unwrap_or_else(|| json!([]));
            Ok(out)
        }
        Err(e) => {
            // the column and the visual change together, or not at all
            (s.model, s.model_error, s.dirty) = saved;
            Err(e)
        }
    }
}

/// Puts `'table'[column]` in the place of the field at `at` of visual `vi` of page `pi`.
fn put(
    s: &mut Session,
    (pi, vi): (usize, usize),
    at: usize,
    table: &str,
    column: &str,
) -> Result<Value, String> {
    let (_, r) = parts(s)?;
    let page = page_at_mut(r, pi)?;
    let v = page
        .visuals
        .get_mut(vi)
        .ok_or("internal: visual index out of range")?;
    let was = v
        .fields
        .get(at)
        .cloned()
        .ok_or("internal: binding index out of range")?;
    let field = FieldRef::Column {
        table: table.to_string(),
        column: column.to_string(),
    };
    if v.fields
        .iter()
        .any(|b| b.role.eq_ignore_ascii_case(&was.role) && same_field(&b.field, &field))
    {
        return Err(format!(
            "{} is already bound to role {}",
            field_text(&field),
            was.role
        ));
    }
    let text = field_text(&field);
    if let Some(b) = v.fields.get_mut(at) {
        *b = FieldBinding {
            role: was.role.clone(),
            field,
            display_name: None,
            show_as: None,
        };
    }
    let (page_name, visual_name) = (page.name.clone(), v.name.clone());
    let out = json!({
        "page": page_name,
        "visual": visual_name,
        "role": was.role,
        "field": text,
        "replaced": field_text(&was.field),
        "fields": bindings_json(&v.fields),
    });
    s.report_dirty = true;
    // the points selected name moments the visual no longer shows
    s.interactions.clear_selection_in(&page_name, &visual_name);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chart of two days of trips, a moment each, with its page and name.
    fn trips() -> (Session, String, String) {
        let mut s = Session::new();
        let m = r#"#table(type table [At = datetime, Fare = number], {
            {#datetime(2024, 1, 31, 8, 3, 0), 10}, {#datetime(2024, 1, 31, 9, 4, 0), 20},
            {#datetime(2024, 2, 1, 8, 5, 0), 5}})"#;
        for (id, p) in [
            ("model.new", json!({"name": "Trips"})),
            (
                "table.add",
                json!({"name": "Trips", "partition": {"source_type": "m", "expression": m}}),
            ),
            (
                "column.add",
                json!({"table": "Trips", "name": "At", "data_type": "dateTime"}),
            ),
            (
                "column.add",
                json!({"table": "Trips", "name": "Fare", "data_type": "double"}),
            ),
            (
                "measure.add",
                json!({"table": "Trips", "name": "Total", "expression": "SUM(Trips[Fare])"}),
            ),
            ("report.new", json!({})),
        ] {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let fields = json!([{"role": "Category", "field": "Trips[At]"}, {"role": "Y", "field": "[Total]"}]);
        let v = s
            .execute(
                "visual.add",
                &json!({"page": page, "visual_type": "lineChart", "x": 0, "y": 0, "width": 400,
                        "height": 300, "fields": fields}),
            )
            .unwrap();
        (s, page, v["visual"].as_str().unwrap().to_string())
    }

    fn axis(s: &Session) -> String {
        field_text(&s.report.as_ref().unwrap().pages[0].visuals[0].fields[0].field)
    }

    /// The days take the place of the moments in one undo step, with right totals; the same days are used again, and
    /// what is not a date is refused without a change.
    #[test]
    fn moments_on_an_axis_are_shown_by_day() {
        let (mut s, page, v) = trips();
        let by = |s: &mut Session, role: &str, unit: &str| {
            s.execute(
                "visual.group_dates",
                &json!({"page": page, "visual": v, "role": role, "index": 0, "unit": unit}),
            )
        };
        let out = by(&mut s, "Category", "day").unwrap();
        assert_eq!(
            (&out["column"], &out["added"]),
            (&json!("At (day)"), &json!(true)),
            "{out}"
        );
        assert_eq!(axis(&s), "Trips[At (day)]");
        let q = "EVALUATE SUMMARIZECOLUMNS(Trips[At (day)], \"t\", [Total]) ORDER BY Trips[At (day)]";
        let rows = s.execute("dax.evaluate", &json!({ "query": q })).unwrap();
        let rows = rows["results"][0]["rows"].as_array().unwrap();
        let totals: Vec<f64> = rows.iter().map(|r| r["[t]"].as_f64().unwrap()).collect();
        assert_eq!(totals, [30.0, 5.0]);

        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(axis(&s), "Trips[At]");
        let columns = |s: &Session| s.model.as_ref().unwrap().table("Trips").unwrap().columns.len();
        assert_eq!(columns(&s), 2, "the column went with it");

        by(&mut s, "Category", "month").unwrap();
        s.execute(
            "visual.bind",
            &json!({"page": page, "visual": v, "role": "Category", "field": "Trips[At]", "index": 0}),
        )
        .unwrap();
        by(&mut s, "Category", "hour").unwrap();
        assert_eq!(columns(&s), 4);
        // the months are there already, in the table and on the axis
        s.execute(
            "visual.unbind",
            &json!({"page": page, "visual": v, "role": "Category"}),
        )
        .unwrap();
        s.execute(
            "visual.bind",
            &json!({"page": page, "visual": v, "role": "Category", "field": "Trips[At]"}),
        )
        .unwrap();
        assert_eq!(by(&mut s, "Category", "month").unwrap()["added"], false);
        assert_eq!(columns(&s), 4);

        let was = (axis(&s), columns(&s));
        assert!(by(&mut s, "Y", "day").unwrap_err().contains("date column"));
        assert!(by(&mut s, "Category", "week").unwrap_err().contains("week"));
        assert_eq!((axis(&s), columns(&s)), was);
    }
}
