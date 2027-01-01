//! What a drawn visual keeps for the pointer grows as its points do (G1361): the regions of its marks, what a
//! click on each selects and what the live viewer is sent, for every visual of the registries at 1,000 and at
//! 10,000 rows in several series. A mark drawn in many pieces (a line, an area and its dots, a node and its
//! label) keeps what it selects once. Counted, not timed. Synthetic data only.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bicraft_engine::{Session, SnapshotLimits};
use bicraft_render::hits::{HitAction, list_json};
use bicraft_render::{FontBook, RenderOptions};
use serde_json::{Value, json};

use crate::chart_pack_tests::{DOM, has_node};
use crate::direction_tests::{VIEWS, node, plugins};
use crate::redraw_tests::PAGE;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// `n` rows, one of each name and each day, in 5 series.
fn session(n: usize) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Kept"}));
    let m = format!(
        "#table(type table [K = text, Id = text, Parent = text, S = text, Src = text, Dst = text, D = date, Place = text, V = Int64.Type, W = Int64.Type], \
         List.Transform(List.Numbers(0, {n}), each let i = _ in {{\"Item \" & Text.From(i), Text.From(i), \
         if i = 0 then null else Text.From(Number.IntegerDivide(i - 1, 4)), \"Series \" & Text.From(Number.Mod(i, 5)), \
         \"From \" & Text.From(Number.Mod(i, 23)), \"To \" & Text.From(Number.Mod(i * 3, 31)), Date.AddDays(#date(1990, 1, 1), i), \
         {{\"France\", \"Japan\", \"Brazil\", \"Canada\", \"Kenya\", \"India\", \"Spain\"}}{{Number.Mod(i, 7)}}, \
         Number.Mod(i * 7919 + 13, 1009) + 20, Number.Mod(i * 104729 + 7, 997) + 20}}))"
    );
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    for (name, e) in [("Total", "SUM(T[V])"), ("Goal", "SUM(T[W])")] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": e}),
        );
    }
    run(&mut s, "report.new", json!({}));
    s
}

/// The fields of a visual of these data roles: a name for each point, a series where it takes one, a measure or two.
fn fields(kind: &str, roles: &Value) -> Vec<Value> {
    let (mut named, mut measures) = (false, ["[Total]", "[Goal]"].into_iter());
    if ["lineChart", "areaChart"].contains(&kind) {
        // (a series or several measures)
        measures.next();
    }
    let mut out = Vec::new();
    for r in roles.as_array().into_iter().flatten() {
        let role = r["name"].as_str().unwrap();
        let of = |f: &str| json!({"role": role, "field": f});
        let group = match role.to_lowercase().as_str() {
            "tooltips" | "smallmultiples" | "small_multiples" | "latitude" | "longitude" | "events" => {
                continue;
            }
            "date" | "axis" | "trend" | "trendline" => Some("T[D]"),
            "location" | "country" => Some("T[Place]"),
            "id" => Some("T[Id]"),
            "parent" => Some("T[Parent]"),
            "source" => Some("T[Src]"),
            "destination" => Some("T[Dst]"),
            "series" | "legend" | "set" | "columns" => Some("T[S]"),
            // (numbers, to count in bins)
            "values" if kind == "bicraftHistogram" => Some("T[V]"),
            _ => None,
        };
        let grouping = r["kind"] != "measure";
        match group {
            Some(f) if grouping => out.push(of(f)),
            _ if grouping && !named => {
                named = true;
                out.push(of("T[K]"));
                if r["kind"] == "grouping_or_measure" && r["max"] != 1 {
                    out.push(of("[Total]"));
                }
            }
            _ if r["kind"] != "grouping" => out.extend(measures.next().map(of)),
            _ => {}
        }
    }
    out
}

/// What one drawing keeps.
#[derive(Debug, Default)]
struct Kept {
    /// The rows it was given.
    rows: usize,
    regions: usize,
    /// Those that select.
    selecting: usize,
    /// The bytes of what clicks select, each kept once, and the same as the viewer is sent it.
    actions: usize,
    sent: usize,
    /// The regions whose action is that of the region before, kept, or sent, as another copy.
    again: usize,
}

fn kept(s: &mut Session, kind: &str) -> Result<Kept, String> {
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut with = json!({"page": page, "visual_type": kind, "x": 0, "y": 0, "width": 640, "height": 360});
    let empty = run(s, "visual.add", with.clone())["visual"].clone();
    let roles = s.snapshot()["report"]["pages"][0]["visuals"][0]["roles"].clone();
    run(s, "visual.remove", json!({"page": page, "visual": empty}));
    with["fields"] = json!(fields(kind, &roles));
    let visual = s.execute("visual.add", &with)?["visual"].clone();
    let limits = SnapshotLimits {
        data_rows_per_visual: 10_000,
        ..SnapshotLimits::default()
    };
    let snap = s.snapshot_with(&limits);
    run(s, "visual.remove", json!({"page": page, "visual": visual}));
    let options = RenderOptions {
        system_fonts: false,
        hits: true,
        ..RenderOptions::default()
    };
    let none = HashMap::<String, Vec<u8>>::new();
    let img = bicraft_render::render_page(&snap, 0, &none, &FontBook::bundled_only(), &options).unwrap();
    let mut out = Kept {
        rows: snap["report"]["pages"][0]["visuals"][0]["data"]["rows"]
            .as_array()
            .map_or(0, Vec::len),
        regions: img.hits.len(),
        ..Kept::default()
    };
    let mut held = HashSet::new();
    let mut before: Option<&Arc<Value>> = None;
    for h in &img.hits {
        if let HitAction::Send { action, .. } = &h.action {
            out.selecting += usize::from(action["action"] == "select" && !action["point"].is_null());
            if held.insert(Arc::as_ptr(action)) {
                out.actions += action.to_string().len();
                out.again += usize::from(before.is_some_and(|b| b == action));
            }
            before = Some(action);
        }
    }
    let mut before = Value::Null;
    for (mut j, _) in list_json(&img.hits) {
        out.sent += j.to_string().len();
        let action = j["action"].take();
        out.again += usize::from(!action.is_null() && action == before);
        if !action.is_null() {
            before = action;
        }
    }
    Ok(out)
}

#[test]
fn what_a_visual_keeps_grows_as_its_points() {
    let (mut a, mut b) = (session(1_000), session(10_000));
    let report = a.snapshot()["report"].clone();
    let kinds: Vec<String> = ["bicraft_visuals", "visual_types"]
        .iter()
        .flat_map(|l| report[*l].as_array().unwrap())
        .map(|v| v["name"].as_str().unwrap().to_string())
        .collect();
    assert!(kinds.len() > 40, "{}", kinds.len());
    let (mut wrong, mut clickable) = (Vec::new(), 0);
    for kind in kinds.iter() {
        let (one, ten) = match (kept(&mut a, kind), kept(&mut b, kind)) {
            (Ok(one), Ok(ten)) => (one, ten),
            (Err(e), _) | (_, Err(e)) => {
                wrong.push(format!("{kind}: {e}"));
                continue;
            }
        };
        println!("{kind}: {one:?}\n    {ten:?}");
        clickable += usize::from(ten.selecting > 0);
        // ten times the rows: about ten times as much, over what any drawing keeps
        for (what, x, y) in [
            ("regions", one.regions * 100, ten.regions * 100),
            ("bytes of what it selects", one.actions, ten.actions),
            ("bytes sent", one.sent, ten.sent),
        ] {
            if y > x * 13 + 20_000 {
                let given = (one.rows, ten.rows);
                wrong.push(format!("{kind}: {x} then {y} {what} for {given:?} rows"));
            }
        }
        for k in [&one, &ten] {
            if kind.starts_with("bicraft") && k.again > 0 {
                wrong.push(format!(
                    "{kind}: {} pieces of marks have a copy of what the mark selects",
                    k.again
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // (the others show one figure, choose values or need a script, a file or a service)
    assert!(
        clickable * 3 > kinds.len() * 2,
        "{clickable} of {} have marks",
        kinds.len()
    );
}

/// The packaged visuals, over the cases of `VIEWS` made longer: the elements of the drawing, their text and the
/// selection ids kept for its marks.
const PACKAGED: &str = r##"
function longer(l, n) { return l.map(function (c) {
  var values = [];
  for (var i = 0; i < n; i++) {
    var x = c.values[i % c.values.length], r = Object.keys(c.source.roles)[0];
    if (r === "id") { x = "p" + i; } else if (r === "parent") { x = i ? "p" + Math.floor((i - 1) / 4) : null; }
    else if (r === "location") { x = ["France", "Japan", "Brazil", "Kenya", "India"][i % 5]; }
    else if (/^(legend|series|set)$/.test(r)) { x = "Part " + i % 5; }
    else if (r === "source") { x = "From " + i % 23; } else if (r === "destination") { x = "To " + i * 3 % 31; }
    else if (x instanceof Date) { x = new Date(1990, 0, 1 + i); }
    else if (typeof x === "number") { x = (i * 7919 + 13) % 1009 + 20; }
    else { x = "Item " + i; }
    values.push(x);
  }
  return Object.assign({}, c, { values: values });
}); }
function keep(name, n) {
  var c = CASES[name], one = made(c.plugin || name);
  one.v.update({ dataViews: [dataView(longer(c.cats, n), longer(c.vals, n), c.objects)], viewport: { width: 600, height: 300 }, type: 2 });
  var ids = one.v.interactions.selection.ids;
  return { elements: MADE, ids: ids.reduce(function (s, x) { return s + (Array.isArray(x) ? x.length : 1); }, 0), text: JSON.stringify(shown(one.root)).length };
}
CASES.linearea.cats.push(col("Part", "series", ["a"]));
CASES.every_point = Object.assign({ plugin: "scatter" }, CASES.scatter, { objects: { density: { mode: "off" } } });
var out = {};
Object.keys(CASES).forEach(function (name) {
  if (CASES[name].matrix || !CASES[name].cats.length) { return; }
  out[name] = [1000, 10000].map(function (n) { MADE = 0; return keep(name, n); });
});
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;

/// The same of the packaged visuals: one list of ids a mark, whatever its elements.
#[test]
fn what_a_packaged_visual_keeps_grows_as_its_points() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the packaged visuals are not counted (development check)");
        return;
    }
    let script = format!("{DOM}{PAGE}{}{VIEWS}{PACKAGED}", plugins());
    let got = node("kept", &script, None);
    let all = got.as_object().unwrap();
    assert!(all.len() >= 18, "{}", all.len());
    let mut wrong = Vec::new();
    for (name, runs) in all {
        println!("{name}: {runs}");
        for what in ["elements", "ids", "text"] {
            let n = |i: usize| runs[i][what].as_u64().unwrap();
            if n(1) > n(0) * 13 + 2_000 {
                wrong.push(format!("{name}: {} {what}, then {}", n(0), n(1)));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
