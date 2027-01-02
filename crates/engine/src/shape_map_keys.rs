//! What a shape map's areas are matched by (docs/formats/maps.md "Map keys"): the properties a
//! TopoJSON or GeoJSON map gives its areas, the map with one of them as its only key, and the
//! report of the locations and areas that match.
//!
//! The map is untrusted: it has passed `shape_maps::parse_map` (size, areas, nesting), and what
//! is read of it here is bounded again.
//!
//! Role: match map-visual

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::shape_maps::{GeoMap, MAX_DEPTH, key_text};

/// Most properties listed, sample values of each, and locations or keys named in the report.
const MAX_PROPERTIES: usize = 40;
const SAMPLES: usize = 3;
const MAX_NAMED: usize = 20;

/// Calls `f` on each area of a map: the TopoJSON geometries or GeoJSON features that can hold
/// an `id` and `properties`.
fn each_area(root: &mut Value, f: &mut dyn FnMut(&mut Map<String, Value>)) {
    fn topo(g: &mut Value, f: &mut dyn FnMut(&mut Map<String, Value>), depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        if let Some(Value::Array(parts)) = g.get_mut("geometries") {
            for p in parts {
                topo(p, f, depth.saturating_add(1));
            }
        } else if let Value::Object(o) = g
            && matches!(
                o.get("type").and_then(Value::as_str),
                Some("Polygon" | "MultiPolygon")
            )
        {
            f(o);
        }
    }
    match root.get("type").and_then(Value::as_str) {
        Some("Topology") => {
            if let Some(Value::Object(objects)) = root.get_mut("objects") {
                for g in objects.values_mut() {
                    topo(g, f, 0);
                }
            }
        }
        Some("FeatureCollection") => {
            if let Some(Value::Array(features)) = root.get_mut("features") {
                features.iter_mut().filter_map(Value::as_object_mut).for_each(f);
            }
        }
        Some("Feature") => {
            if let Value::Object(o) = root {
                f(o);
            }
        }
        _ => {}
    }
}

/// The keys the areas can be matched by: `id`, then each property holding text or numbers, with
/// how many areas have it, how many values it takes and a few of them; with the visual's
/// `locations` (lower case), how many of them are one of its values (`matched`).
pub(crate) fn properties(bytes: &[u8], locations: Option<&HashSet<String>>) -> Vec<Value> {
    let Ok(mut root) = serde_json::from_slice::<Value>(strip_mark(bytes)) else {
        return Vec::new();
    };
    #[derive(Default)]
    struct Seen {
        areas: usize,
        values: HashSet<String>,
        samples: Vec<String>,
    }
    let mut names: Vec<String> = Vec::new();
    let mut seen: HashMap<String, Seen> = HashMap::new();
    each_area(&mut root, &mut |o| {
        let id = o.get("id").map(|v| ("id".to_string(), v));
        let props = o
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten();
        for (name, v) in id.into_iter().chain(props.map(|(k, v)| (k.clone(), v))) {
            let Some(text) = key_text(v) else { continue };
            if !seen.contains_key(&name) {
                if names.len() >= MAX_PROPERTIES {
                    continue;
                }
                names.push(name.clone());
            }
            let s = seen.entry(name).or_default();
            s.areas = s.areas.saturating_add(1);
            if s.values.insert(text.to_lowercase()) && s.samples.len() < SAMPLES {
                s.samples.push(text);
            }
        }
    });
    names
        .iter()
        .filter_map(|n| seen.get(n).map(|s| (n, s)))
        .map(|(n, s)| {
            let mut p = json!({"name": n, "areas": s.areas, "values": s.values.len(), "samples": s.samples});
            if let (Some(l), Some(o)) = (locations, p.as_object_mut()) {
                o.insert("matched".into(), json!(l.intersection(&s.values).count()));
            }
            p
        })
        .collect()
}

/// The map with property `key` of its areas (or `id`) as their `id` and only property, so that
/// locations match nothing else, in any reader of the file; an area without it keeps no key.
pub(crate) fn keyed(bytes: &[u8], key: &str) -> Result<Vec<u8>, String> {
    let mut root: Value =
        serde_json::from_slice(strip_mark(bytes)).map_err(|e| format!("the map is not valid JSON: {e}"))?;
    let mut with = 0usize;
    each_area(&mut root, &mut |o| {
        let own = o.get("properties").and_then(|p| p.get(key));
        let value = own.or_else(|| o.get("id").filter(|_| key == "id")).cloned();
        match value.filter(|v| key_text(v).is_some()) {
            Some(v) => {
                with = with.saturating_add(1);
                o.insert(
                    "properties".into(),
                    Value::Object(Map::from_iter([(key.to_string(), v.clone())])),
                );
                o.insert("id".into(), v);
            }
            None => {
                o.insert("properties".into(), json!({}));
                o.remove("id");
            }
        }
    });
    if with == 0 {
        let names: Vec<String> = properties(bytes, None)
            .iter()
            .filter_map(|p| p.get("name").and_then(Value::as_str).map(|n| format!("`{n}`")))
            .collect();
        let clipped: String = key.chars().take(80).collect();
        return Err(format!(
            "no area of the map has a property `{clipped}`: {}",
            if names.is_empty() {
                "its areas have no property and no id".to_string()
            } else {
                format!("they have {}", names.join(", "))
            }
        ));
    }
    serde_json::to_vec(&root).map_err(|e| e.to_string())
}

fn strip_mark(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes)
}

/// Whether a role is a map's Location: a shape map's, or a BIcraft Map's.
pub(crate) fn is_location(role: &str) -> bool {
    role == "Category" || role.eq_ignore_ascii_case("location")
}

/// The distinct locations of the visual's `data`, each in lower case and as it is; `None` without
/// data or a Location field.
pub(crate) fn locations(data: &Value) -> Option<Vec<(String, String)>> {
    let at = data
        .get("columns")?
        .as_array()?
        .iter()
        .position(|c| c.get("role").and_then(Value::as_str).is_some_and(is_location))?;
    let mut seen = HashSet::new();
    let mut out: Vec<(String, String)> = Vec::new();
    for row in data.get("rows")?.as_array()? {
        let Some(text) = row.get(at).and_then(key_text) else {
            continue;
        };
        let folded = text.to_lowercase();
        if seen.insert(folded.clone()) {
            out.push((folded, text));
        }
    }
    Some(out)
}

/// How the locations of the visual's `data` match the areas of `map`, as the renderer matches
/// them (any key of an area, without case): `{locations, matched, unmatched, areas_with_data,
/// areas, repeated_keys}`, at most [`MAX_NAMED`] names in each list. `None` without data.
pub(crate) fn matching(map: &GeoMap, data: &Value) -> Option<Value> {
    let locations = locations(data)?;
    let seen: HashSet<&String> = locations.iter().map(|(k, _)| k).collect();
    let mut areas_of: HashMap<String, usize> = HashMap::new();
    let mut with_data = 0usize;
    for shape in &map.shapes {
        let keys: HashSet<String> = shape.keys.iter().map(|k| k.to_lowercase()).collect();
        with_data = with_data.saturating_add(usize::from(keys.iter().any(|k| seen.contains(k))));
        for k in keys {
            *areas_of.entry(k).or_default() += 1;
        }
    }
    let list = |of: &dyn Fn(usize) -> bool| -> (usize, Vec<&String>) {
        let found: Vec<&String> = locations
            .iter()
            .filter(|(k, _)| of(areas_of.get(k).copied().unwrap_or(0)))
            .map(|(_, t)| t)
            .collect();
        (found.len(), found.into_iter().take(MAX_NAMED).collect())
    };
    let (missed, unmatched) = list(&|n| n == 0);
    let (_, repeated) = list(&|n| n > 1);
    Some(json!({
        "locations": locations.len(),
        "matched": locations.len().saturating_sub(missed),
        "unmatched": unmatched,
        "areas": map.shapes.len(),
        "areas_with_data": with_data,
        "repeated_keys": repeated,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape_maps::parse_map;

    const GEO: &str = r#"{"type":"FeatureCollection","features":[
      {"type":"Feature","id":1,"properties":{"name":"North","code":"N","area":12.5},
       "geometry":{"type":"Polygon","coordinates":[[[0,0],[1,0],[1,1],[0,0]]]}},
      {"type":"Feature","id":2,"properties":{"name":"N","code":"S","flag":true},
       "geometry":{"type":"Polygon","coordinates":[[[2,0],[3,0],[3,1],[2,0]]]}},
      {"type":"Feature","properties":null,
       "geometry":{"type":"Polygon","coordinates":[[[4,0],[5,0],[5,1],[4,0]]]}}]}"#;

    #[test]
    fn a_chosen_key_is_the_only_one_matched() {
        let rows =
            json!({"columns": [{"role": "Category"}], "rows": [["n"], ["S"], ["N"], ["East"], [null]]});
        // `N` is one area's code and another's name
        let all = matching(&parse_map(GEO.as_bytes()).unwrap(), &rows).unwrap();
        assert_eq!(
            (&all["areas_with_data"], &all["repeated_keys"]),
            (&json!(2), &json!(["n"]))
        );
        let map = keyed(GEO.as_bytes(), "code").unwrap();
        let map = parse_map(&map).unwrap();
        assert_eq!(map.shapes.len(), 3);
        assert_eq!(map.shapes[0].keys, ["N"]);
        assert!(map.shapes[2].keys.is_empty());
        let m = matching(&map, &rows).unwrap();
        assert_eq!(
            (&m["locations"], &m["matched"], &m["repeated_keys"]),
            (&json!(3), &json!(2), &json!([]))
        );
        assert_eq!(m["unmatched"], json!(["East"]));
        assert_eq!(
            parse_map(&keyed(GEO.as_bytes(), "id").unwrap()).unwrap().shapes[1].keys,
            ["2"]
        );
    }

    #[test]
    fn the_properties_are_listed_and_an_unknown_key_names_them() {
        let p = properties(GEO.as_bytes(), None);
        let names: Vec<&str> = p.iter().filter_map(|x| x["name"].as_str()).collect();
        assert_eq!(names, ["id", "name", "code", "area"], "a truth value is no key");
        assert_eq!(
            (&p[1]["areas"], &p[1]["samples"]),
            (&json!(2), &json!(["North", "N"]))
        );
        let e = keyed(GEO.as_bytes(), "postcode").unwrap_err();
        assert!(e.contains("`postcode`") && e.contains("`code`"), "{e}");
    }

    #[test]
    fn hostile_maps_are_read_without_a_panic() {
        let mut deep = r#"{"type":"Polygon","id":"x"}"#.to_string();
        for _ in 0..60 {
            deep = format!(r#"{{"type":"GeometryCollection","geometries":[{deep}]}}"#);
        }
        for bad in [
            "",
            "[]",
            r#"{"type":"Topology","objects":[]}"#,
            r#"{"type":"FeatureCollection","features":[1,null,{"id":{}}]}"#,
            &format!(r#"{{"type":"Topology","objects":{{"a":{deep}}}}}"#),
        ] {
            assert!(
                properties(bad.as_bytes(), None).is_empty() && keyed(bad.as_bytes(), "id").is_err(),
                "{bad}"
            );
        }
    }
}
