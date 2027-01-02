//! BIcraft's own visuals write a figure as its measure's format says and a year as its column's (G1406), on
//! their marks as on their axes, in the renderer and in the TypeScript of the packages.

use serde_json::{Value, json};

use crate::chart_pack_tests::{has_node, same};
use crate::own_sizes::{Data, KINDS, input, modes, with_mode};
use crate::own_sizes_tests::{drawn, ts_drawn};

/// `cells` of one column as a year where they name an item and as a share where they are numbers, with its format.
fn written(cells: &mut [&mut Value]) -> &'static str {
    let item = |v: &Value| {
        let n = v.as_str()?.strip_prefix("Item ")?;
        n.parse::<u32>().ok()
    };
    if cells.iter().any(|v| item(v).is_some()) {
        for v in cells {
            if let Some(n) = item(v) {
                **v = json!(2000 + n);
            }
        }
        return "0";
    }
    if !cells.iter().any(|v| v.is_number()) {
        return "";
    }
    for v in cells {
        if let Some(n) = v.as_f64() {
            **v = json!(n / 1000.0);
        }
    }
    "0.0%"
}

/// The input of `kind` with years for items and shares for amounts.
fn of_years_and_shares(kind: &str) -> Value {
    let d = Data {
        items: 7,
        long: false,
        mixed: true,
    };
    let mut v = input(kind, d, false, false);
    if let Some(l) = v["data"]["columns"].as_array_mut() {
        for c in l {
            let mut cells: Vec<&mut Value> = c["values"].as_array_mut().unwrap().iter_mut().collect();
            let f = written(&mut cells);
            c["format"] = json!(f);
        }
    } else if kind == "spec" {
        let mut cats: Vec<&mut Value> = v["data"]["categories"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .collect();
        let f = written(&mut cats);
        let mut vals: Vec<&mut Value> = v["data"]["values"][0]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .collect();
        let g = written(&mut vals);
        v["data"]["categoryFormat"] = json!(f);
        v["data"]["valueFormats"] = json!([g]);
    } else if let Some(body) = v["body"].as_array_mut() {
        let cells = body.iter_mut().flat_map(|r| r["cells"].as_array_mut().unwrap());
        let f = written(&mut cells.collect::<Vec<_>>());
        v["formats"] = json!([f]);
    } else {
        let rows = v["rows"].as_array_mut().unwrap();
        let wide = rows[0].as_array().unwrap().len();
        let formats: Vec<&str> = (0..wide)
            .map(|k| written(&mut rows.iter_mut().map(|r| &mut r[k]).collect::<Vec<_>>()))
            .collect();
        v["formats"] = json!(formats);
        if let Some(l) = v["previous"].as_array_mut() {
            written(&mut l.iter_mut().collect::<Vec<_>>());
        }
    }
    v
}

/// The texts of a drawing that are a number without what its format says: `0.24`, `2,017`.
fn bare(out: &Value) -> Vec<String> {
    let all = out.get("prims").unwrap_or(out).as_array().unwrap().iter();
    let bare = |t: &&str| {
        let digits = t.trim_start_matches(['-', '\u{2212}']);
        let number = digits.parse::<f64>().is_ok();
        (number && digits.contains('.')) || (t.len() == 5 && t.starts_with("2,0"))
    };
    all.filter_map(|p| p["text"].as_str())
        .filter(bare)
        .map(str::to_string)
        .collect()
}

#[test]
fn every_visual_writes_a_share_and_a_year_as_their_formats_say() {
    let mut inputs: Vec<(String, &str, Value)> = Vec::new();
    for kind in KINDS {
        let v = of_years_and_shares(kind);
        for (name, mode) in modes(kind) {
            let mut v = v.clone();
            with_mode(kind, &mut v, &mode);
            inputs.push((format!("{kind} ({name})"), kind, v));
        }
        inputs.push((kind.to_string(), kind, v));
    }
    // the other marks of a spec, its second axis, its number axis, decimals of its own, small multiples
    let spec = of_years_and_shares("spec")["data"].clone();
    for (name, marks, more) in [
        (
            "two axes",
            json!([{"type": "bar", "y": "value"}, {"type": "line", "y": {"field": "value", "axis": "right"}, "label": "value", "decimals": 1}]),
            json!({}),
        ),
        (
            "numbers",
            json!([{"type": "point", "x": "category", "y": "value", "label": "category"}]),
            json!({"x": {"scale": "linear"}}),
        ),
        (
            "shares across",
            json!([{"type": "point", "x": "value", "y": "value", "label": "value"}]),
            json!({"x": {"scale": "linear"}}),
        ),
        (
            "colours",
            json!([{"type": "bar", "y": "value", "color": {"field": "category"}}]),
            json!({"legend": true}),
        ),
    ] {
        let mut s = json!({"version": 1, "marks": marks});
        for (k, x) in more.as_object().unwrap() {
            s[k] = x.clone();
        }
        let v = json!({"spec": s, "data": spec, "theme": {}});
        inputs.push((format!("spec ({name})"), "spec", v));
    }
    let mut panels =
        json!({"spec": {"version": 1, "marks": [{"type": "bar", "y": "value"}]}, "data": spec, "theme": {}});
    panels["data"]["facets"] = json!([2016, 2016, 2016, 2017, 2017, 2017, 2017]);
    panels["data"]["facetFormat"] = json!("0");
    inputs.push(("spec (panels)".into(), "spec", panels));

    let size = [640.0, 360.0];
    let mut wrong = Vec::new();
    for (name, kind, v) in &inputs {
        let out = drawn(kind, v, size[0], size[1]);
        // (the heights of a histogram are counts, or densities)
        let l = if *kind == "histogram" {
            let share = |p: &Value| p["text"].as_str().is_some_and(|t| t.ends_with('%'));
            let all = out["prims"].as_array().unwrap();
            if all.iter().any(share) {
                Vec::new()
            } else {
                vec!["no share".to_string()]
            }
        } else {
            bare(&out)
        };
        if !l.is_empty() {
            wrong.push(format!("{name}: {l:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    if !has_node() {
        eprintln!("note: node is not on the PATH; the TypeScript is not compared (development check)");
        return;
    }
    for ((name, kind, v), got) in inputs.iter().zip(ts_drawn(&inputs, &[size])) {
        same(&got[0], &drawn(kind, v, size[0], size[1]), name).unwrap();
    }
}
