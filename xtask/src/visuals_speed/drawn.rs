//! The renderer's side of `cargo xtask visuals-speed`: the reports drawn, each change timed, the table.
//!
//! Role: measure visual

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use bicraft_engine::Session;
use bicraft_render::hits::HitAction;
use bicraft_render::{FontBook, PageImage, RenderOptions, render_page};
use serde_json::{Value, json};

use super::{Opts, bounds, host_page, slower, stands};

/// The size of each visual, in report pixels.
const SIZE: (i64, i64) = (640, 360);
/// The guid of BIcraft's visuals begins so (their type in a report).
const OURS: &str = "bicraft";

/// The visuals and their fields: a role, then a field of the table `T` (`[…]`: a measure).
const VISUALS: &[(&str, &[(&str, &str)])] = &[
    ("bicraftSpec", &[("category", "K"), ("values", "[Total]")]),
    ("bicraftHistogram", &[("values", "V")]),
    (
        "bicraftBullet",
        &[("category", "K"), ("value", "[Total]"), ("target", "[Goal]")],
    ),
    (
        "bicraftBoxPlot",
        &[("category", "S"), ("sample", "K"), ("value", "[Total]")],
    ),
    (
        "bicraftDumbbell",
        &[("category", "K"), ("start", "[Total]"), ("end", "[Goal]")],
    ),
    (
        "bicraftOrgChart",
        &[
            ("id", "Id"),
            ("parent", "Parent"),
            ("label", "K"),
            ("value", "[Total]"),
        ],
    ),
    ("bicraftVenn", &[("item", "K"), ("set", "S")]),
    (
        "bicraftMarimekko",
        &[("category", "K"), ("series", "S"), ("value", "[Total]")],
    ),
    ("bicraftCalendarHeatmap", &[("date", "D"), ("value", "[Total]")]),
    (
        "bicraftSankey",
        &[("source", "Src"), ("destination", "Dst"), ("weight", "[Total]")],
    ),
    (
        "bicraftScatterPlus",
        &[
            ("details", "K"),
            ("legend", "S"),
            ("x", "[Goal]"),
            ("y", "[Total]"),
        ],
    ),
    (
        "bicraftLineAreaPlus",
        &[("axis", "D"), ("value", "[Total]"), ("series", "S")],
    ),
    (
        "bicraftWaterfallPlus",
        &[("category", "K"), ("values", "[Total]")],
    ),
    (
        "bicraftGaugeKpi",
        &[("trend", "D"), ("value", "[Total]"), ("target", "[Goal]")],
    ),
    ("bicraftCard", &[("category", "K"), ("values", "[Total]")]),
    ("bicraftListSlicer", &[("field", "K")]),
    (
        "bicraftMatrix",
        &[("Rows", "K"), ("Columns", "S"), ("Values", "[Total]")],
    ),
    ("bicraftMap", &[("location", "Place"), ("value", "[Total]")]),
    ("bicraftRing", &[("category", "K"), ("value", "[Total]")]),
    (
        "tableEx",
        &[("Values", "K"), ("Values", "D"), ("Values", "[Total]")],
    ),
    (
        "pivotTable",
        &[("Rows", "K"), ("Columns", "S"), ("Values", "[Total]")],
    ),
    ("clusteredColumnChart", &[("Category", "K"), ("Y", "[Total]")]),
    ("clusteredBarChart", &[("Category", "K"), ("Y", "[Total]")]),
    ("lineChart", &[("Category", "D"), ("Y", "[Total]")]),
    (
        "areaChart",
        &[("Category", "D"), ("Series", "S"), ("Y", "[Total]")],
    ),
    (
        "lineClusteredColumnComboChart",
        &[("Category", "K"), ("Y", "[Total]"), ("Y2", "[Goal]")],
    ),
    ("pieChart", &[("Category", "K"), ("Y", "[Total]")]),
    (
        "scatterChart",
        &[("Category", "K"), ("X", "[Goal]"), ("Y", "[Total]")],
    ),
    ("treemap", &[("Group", "K"), ("Values", "[Total]")]),
    ("funnel", &[("Category", "K"), ("Y", "[Total]")]),
    ("waterfallChart", &[("Category", "K"), ("Y", "[Total]")]),
    ("slicer", &[("Values", "K")]),
    ("card", &[("Values", "[Total]")]),
    ("gauge", &[("Y", "[Total]"), ("TargetValue", "[Goal]")]),
    (
        "kpi",
        &[("Indicator", "[Total]"), ("TrendLine", "D"), ("Goal", "[Goal]")],
    ),
];

/// A setting of a visual: its object, property and value (without an object, a parameter of `visual.format`).
type Setting = (&'static str, &'static str, &'static str);

/// Visuals drawn in another of their ways too: what the table calls it, the visual, its settings.
const WAYS: &[(&str, &str, &[Setting])] = &[
    (
        "bicraftScatterPlus, every point",
        "bicraftScatterPlus",
        &[("density", "mode", "off")],
    ),
    (
        "scatterChart, every point",
        "scatterChart",
        &[("", "drawing", "points")],
    ),
    (
        "scatterChart, heat map",
        "scatterChart",
        &[("", "drawing", "heat")],
    ),
    (
        "bicraftDumbbell, as a slope",
        "bicraftDumbbell",
        &[("style", "slope", "true")],
    ),
];

/// The visual drawn as `name` of the table, and its settings.
pub fn way(name: &str) -> (&str, &'static [Setting]) {
    WAYS.iter()
        .find(|(n, _, _)| *n == name)
        .map_or((name, &[]), |(_, v, set)| (*v, *set))
}

/// A page of ten visuals, as a report has them.
const TEN: [&str; 10] = [
    "bicraftCard",
    "bicraftLineAreaPlus",
    "bicraftScatterPlus",
    "bicraftWaterfallPlus",
    "bicraftBullet",
    "clusteredColumnChart",
    "lineChart",
    "tableEx",
    "slicer",
    "pieChart",
];

/// What is timed, in the order of the table.
const TIMED: [&str; 7] = [
    "first",
    "again",
    "filter",
    "selection",
    "size",
    "setting",
    "hover",
];

/// One visual over one number of rows.
struct Row {
    visual: String,
    points: usize,
    /// The rows the visual was given.
    given: usize,
    /// Milliseconds, by [`TIMED`]; none where it does not apply.
    ms: Vec<Option<f64>>,
    /// What was made for one drawing.
    made: String,
}

/// The same generator on every machine.
fn table_of(n: usize) -> String {
    format!(
        "#table(type table [K = text, Id = text, Parent = text, S = text, Src = text, Dst = text, D = date, Place = text, V = Int64.Type, W = Int64.Type], \
         List.Transform(List.Numbers(0, {n}), each let i = _, a = Number.Mod(i * 7919 + 13, 1009) in {{\"Item \" & Text.From(i), Text.From(i), \
         if i = 0 then null else Text.From(Number.IntegerDivide(i - 1, 4)), \"Series \" & Text.From(Number.Mod(i, 5)), \"From \" & Text.From(Number.Mod(i, 23)), \
         \"To \" & Text.From(Number.Mod(i * 3, 31)), Date.AddDays(#date(1990, 1, 1), i), \
         {{\"France\", \"Japan\", \"Brazil\", \"Canada\", \"Kenya\", \"India\", \"Spain\", \"Italy\", \"Chile\", \"Egypt\", \"Norway\", \"Peru\"}}{{Number.Mod(i, 12)}}, \
         a + 20, Number.Mod(i * 104729 + 7, 997) + 20}}))"
    )
}

fn exec(s: &mut Session, id: &str, p: Value) -> Result<Value, String> {
    s.execute(id, &p).map_err(|e| format!("{id}: {e}"))
}

fn first_page(s: &Session) -> Result<String, String> {
    let page = s.report.as_ref().and_then(|r| r.pages.first());
    page.map(|p| p.name.clone())
        .ok_or("the report has no page".into())
}

fn session(n: usize) -> Result<Session, String> {
    let mut s = Session::new();
    exec(&mut s, "model.new", json!({"name": "Speed"}))?;
    exec(&mut s, "table.import", json!({"name": "T", "m": table_of(n)}))?;
    for (name, e) in [("Total", "SUM(T[V])"), ("Goal", "SUM(T[W])")] {
        exec(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": e}),
        )?;
    }
    exec(&mut s, "report.new", json!({}))?;
    Ok(s)
}

fn add(s: &mut Session, page: &str, visual: &str, at: (i64, i64, i64, i64)) -> Result<String, String> {
    let fields = VISUALS
        .iter()
        .find(|(v, _)| *v == visual)
        .map(|(_, f)| *f)
        .ok_or("internal: no such visual")?;
    let fields: Vec<Value> = fields
        .iter()
        .map(|(role, f)| {
            let field = if f.starts_with('[') {
                (*f).to_string()
            } else {
                format!("T[{f}]")
            };
            json!({"role": role, "field": field})
        })
        .collect();
    let (x, y, width, height) = at;
    let r = exec(
        s,
        "visual.add",
        json!({"page": page, "visual_type": visual, "x": x, "y": y, "width": width, "height": height, "fields": fields}),
    )?;
    r["visual"]
        .as_str()
        .map(str::to_string)
        .ok_or("no visual added".into())
}

/// The options the window draws with.
fn options() -> RenderOptions {
    RenderOptions {
        system_fonts: false,
        hits: true,
        raw: true,
        ..RenderOptions::default()
    }
}

struct Drawing<'a> {
    fonts: &'a FontBook,
    runs: usize,
}

impl Drawing<'_> {
    fn once(&self, snap: &Value) -> Result<(PageImage, f64), String> {
        let none = HashMap::<String, Vec<u8>>::new();
        let t = Instant::now();
        let img = render_page(snap, 0, &none, self.fonts, &options()).map_err(|e| e.to_string())?;
        Ok((img, ms(t)))
    }

    /// The median time of a page on which one visual after the other takes another setting, each drawn by the window,
    /// which keeps the pictures of the others.
    fn one_changed(&self, snap: &Value) -> Result<f64, String> {
        let none = HashMap::<String, Vec<u8>>::new();
        let o = RenderOptions {
            keep: true,
            ..options()
        };
        let draw = |s: &Value| render_page(s, 0, &none, self.fonts, &o).map_err(|e| e.to_string());
        let mut s = snap.clone();
        draw(&s)?;
        let all = snap["report"]["pages"][0]["visuals"]
            .as_array()
            .map_or(1, Vec::len);
        let mut l = Vec::new();
        for i in 0..self.runs.max(all) {
            let v = &mut s["report"]["pages"][0]["visuals"][i % all];
            v["title"] = json!(format!("Title {i}"));
            let t = Instant::now();
            draw(&s)?;
            l.push(ms(t));
        }
        Ok(median(l))
    }

    /// The median time of a page whose filter changes the rows of two of its visuals, drawn by the window.
    fn two_filtered(&self, snap: &Value) -> Result<f64, String> {
        let none = HashMap::<String, Vec<u8>>::new();
        let o = RenderOptions {
            keep: true,
            ..options()
        };
        let draw = |s: &Value| render_page(s, 0, &none, self.fonts, &o).map_err(|e| e.to_string());
        let mut s = snap.clone();
        draw(&s)?;
        let mut l = Vec::new();
        for i in 0..self.runs {
            let page = &mut s["report"]["pages"][0];
            page["filters"] =
                json!([{"field": "T[Key]", "type": "categorical", "summary": format!("is {i}")}]);
            for v in page["visuals"].as_array_mut().into_iter().flatten().take(2) {
                if let Some(rows) = v["data"]["rows"].as_array_mut() {
                    rows.pop();
                }
            }
            let t = Instant::now();
            draw(&s)?;
            l.push(ms(t));
        }
        Ok(median(l))
    }

    /// The median of the runs' times.
    fn time(&self, snap: &Value) -> Result<f64, String> {
        let mut l = Vec::new();
        for _ in 0..self.runs {
            l.push(self.once(snap)?.1);
        }
        Ok(median(l))
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn median(mut l: Vec<f64>) -> f64 {
    l.sort_by(f64::total_cmp);
    l.get(l.len() / 2).copied().unwrap_or(0.0)
}

fn visual_of(snap: &mut Value) -> &mut Value {
    &mut snap["report"]["pages"][0]["visuals"][0]
}

/// The snapshot with every other row of the visual's data, as a filter leaves them.
fn filtered(snap: &Value) -> Value {
    let mut s = snap.clone();
    let data = &mut visual_of(&mut s)["data"];
    for part in ["rows", "highlights"] {
        if let Some(l) = data[part].as_array_mut() {
            let mut i = 0usize;
            l.retain(|_| {
                i += 1;
                i % 2 == 1
            });
        }
    }
    s
}

/// The snapshot after a click on a mark in the middle of the visual; none when nothing there selects.
fn selected(s: &mut Session, img: &PageImage) -> Option<Value> {
    let clicks: Vec<&Value> = img
        .hits
        .iter()
        .filter_map(|h| match &h.action {
            HitAction::Send { action, .. } if action["action"] == "select" && !action["point"].is_null() => {
                Some(&**action)
            }
            _ => None,
        })
        .collect();
    let mut click = (*clicks.get(clicks.len() / 2)?).clone();
    click["ctrl"] = json!(false);
    s.execute("view.interact", &click).ok()?;
    let snap = s.snapshot();
    s.execute("view.interact", &json!({"action": "reset"})).ok()?;
    Some(snap)
}

/// The time of one move of the pointer: what is under it and what its tooltip says.
fn hover(img: &PageImage) -> f64 {
    let (w, h) = (img.width as f32, img.height as f32);
    let t = Instant::now();
    let mut seen = 0usize;
    for i in 0..1000u16 {
        let k = f32::from(i) / 1000.0;
        seen += usize::from(std::hint::black_box(img.hover(w * k, h * (k * 37.0).fract())).is_some());
    }
    std::hint::black_box(seen);
    ms(t) / 1000.0
}

fn wanted(opts: &Opts, visual: &str) -> bool {
    opts.only.is_empty() || {
        let v = visual.to_ascii_lowercase();
        opts.only.iter().any(|o| v.contains(o.as_str()))
    }
}

fn picture(dir: Option<&Path>, name: &str, bytes: &[u8]) -> Result<(), String> {
    let Some(dir) = dir else { return Ok(()) };
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(dir.join(name), bytes))
        .map_err(|e| format!("{}: {e}", dir.display()))
}

/// The renderer's PNG of `snap`.
fn png(snap: &Value, fonts: &FontBook) -> Result<Vec<u8>, String> {
    let o = RenderOptions {
        raw: false,
        ..options()
    };
    let none = HashMap::<String, Vec<u8>>::new();
    Ok(render_page(snap, 0, &none, fonts, &o)
        .map_err(|e| e.to_string())?
        .png)
}

/// The visual `name` over `n` rows, by the renderer.
fn one(s: &mut Session, name: &str, n: usize, opts: &Opts, fonts: &FontBook) -> Result<(Row, Value), String> {
    let page = first_page(s)?;
    let (visual, set) = way(name);
    let file = name.replace(", ", "-");
    let id = add(s, &page, visual, (0, 0, SIZE.0, SIZE.1))?;
    for (object, property, value) in set {
        let value = match *value {
            "true" => json!(true),
            v => json!(v),
        };
        let mut p = json!({"page": page, "visual": id});
        if object.is_empty() {
            p[*property] = value;
        } else {
            p["objects"] = json!([{"object": object, "property": property, "value": value}]);
        }
        exec(s, "visual.format", p)?;
    }
    exec(
        s,
        "page.set_type",
        json!({"page": page, "type": "report", "width": SIZE.0, "height": SIZE.1}),
    )?;
    let snap = s.snapshot();
    let given = snap["report"]["pages"][0]["visuals"][0]["data"]["rows"]
        .as_array()
        .map_or(0, Vec::len);
    let mut row = Row {
        visual: name.into(),
        points: n,
        given,
        ms: Vec::new(),
        made: String::new(),
    };
    picture(
        opts.snapshots.as_deref(),
        &format!("{file}-{n}.json"),
        snap.to_string().as_bytes(),
    )?;
    if !opts.no_renderer {
        let d = Drawing {
            fonts,
            runs: opts.runs,
        };
        let (img, first) = d.once(&snap)?;
        let mut size = snap.clone();
        visual_of(&mut size)["width"] = json!(SIZE.0 - 60);
        let setting = {
            exec(
                s,
                "visual.format",
                json!({"page": page, "visual": id, "objects": [
                {"object": "title", "property": "text", "value": "Another title"}]}),
            )?;
            s.snapshot()
        };
        let clicked = selected(s, &img);
        row.ms = vec![
            Some(first),
            Some(d.time(&snap)?),
            Some(d.time(&filtered(&snap))?),
            clicked.as_ref().map(|c| d.time(c)).transpose()?,
            Some(d.time(&size)?),
            Some(d.time(&setting)?),
            Some(hover(&img)),
        ];
        row.made = format!("{} hits", img.hits.len());
        picture(
            opts.pictures.as_deref(),
            &format!("{file}-{n}.png"),
            &png(&snap, fonts)?,
        )?;
    }
    // Power BI gives a packaged visual its rows, not the cells the engine made of them
    let mut snap = snap;
    if visual_of(&mut snap)["data"]["scatter"].is_object() && visual.starts_with("bicraft") {
        let off = json!([{"object": "density", "property": "mode", "value": "off"}]);
        exec(
            s,
            "visual.format",
            json!({"page": page, "visual": id, "objects": off}),
        )?;
        let mut data = visual_of(&mut s.snapshot())["data"].take();
        if let Some(d) = data.as_object_mut() {
            d.shift_remove("scatter");
        }
        visual_of(&mut snap)["data"] = data;
    }
    exec(s, "visual.remove", json!({"page": page, "visual": id}))?;
    Ok((row, snap))
}

/// The page of ten visuals.
fn ten(s: &mut Session, n: usize, opts: &Opts, fonts: &FontBook) -> Result<Row, String> {
    let page = first_page(s)?;
    exec(
        s,
        "page.set_type",
        json!({"page": page, "type": "report", "width": 1600, "height": 900}),
    )?;
    for (i, v) in TEN.iter().enumerate() {
        let i = i as i64;
        add(s, &page, v, (10 + i % 4 * 395, 10 + i / 4 * 295, 385, 285))?;
    }
    let snap = s.snapshot();
    picture(
        opts.snapshots.as_deref(),
        &format!("ten-{n}.json"),
        snap.to_string().as_bytes(),
    )?;
    let d = Drawing {
        fonts,
        runs: opts.runs,
    };
    let (img, first) = d.once(&snap)?;
    let clicked = selected(s, &img);
    picture(
        opts.pictures.as_deref(),
        &format!("ten-{n}.png"),
        &png(&snap, fonts)?,
    )?;
    Ok(Row {
        visual: PAGE_OF_TEN.into(),
        points: n,
        given: 0,
        ms: vec![
            Some(first),
            Some(d.time(&snap)?),
            Some(d.two_filtered(&snap)?),
            clicked.as_ref().map(|c| d.time(c)).transpose()?,
            None,
            Some(d.one_changed(&snap)?),
            Some(hover(&img)),
        ],
        made: format!("{} hits", img.hits.len()),
    })
}

/// What the table calls the page of [`TEN`].
const PAGE_OF_TEN: &str = "a page of ten";

/// How many figures of `rows` are within the aim, over it and over the limit.
fn count(rows: &[Row], columns: &[&str]) -> String {
    let (mut within, mut over, mut far) = (0, 0, 0);
    for r in rows {
        for (c, m) in columns.iter().zip(&r.ms) {
            let Some(b) = bounds(r.visual == PAGE_OF_TEN, c, r.points) else {
                continue;
            };
            match m.map(|m| stands(m, Some(b))) {
                Some("") => within += 1,
                Some("over the aim") => over += 1,
                Some(_) => far += 1,
                None => {}
            }
        }
    }
    format!("{within} figures within the aim, {over} over the aim, {far} over the limit")
}

/// The table in Markdown, one line a visual and number of points.
fn told(title: &str, columns: &[&str], rows: &[Row]) -> String {
    let mut t = format!("\n{title} (ms)\n\n| Visual | Points | Given |");
    for c in columns {
        let _ = write!(t, " {c} |");
    }
    t.push_str(" Made |\n|---|---:|---:|");
    t.push_str(&"---:|".repeat(columns.len()));
    t.push_str("---|\n");
    for r in rows {
        let _ = write!(t, "| {} | {} | {} |", r.visual, r.points, r.given);
        for (c, m) in columns.iter().zip(&r.ms) {
            let Some(m) = m else {
                t.push_str(" – |");
                continue;
            };
            let how = stands(*m, bounds(r.visual == PAGE_OF_TEN, c, r.points));
            let space = if how.is_empty() { "" } else { ", " };
            let _ = if *m < 0.1 {
                write!(t, " {m:.4}{space}{how} |")
            } else {
                write!(t, " {m:.1}{space}{how} |")
            };
        }
        let _ = writeln!(t, " {} |", r.made);
    }
    t
}

fn as_json(rows: &[Row], columns: &[&str]) -> Value {
    rows.iter()
        .map(|r| {
            let ms: serde_json::Map<String, Value> = columns
                .iter()
                .zip(&r.ms)
                .map(|(c, m)| ((*c).to_string(), json!(m)))
                .collect();
            json!({"visual": r.visual, "points": r.points, "given": r.given, "ms": ms, "made": r.made})
        })
        .collect()
}

pub fn run(opts: &Opts) -> Result<(), String> {
    let fonts = FontBook::bundled_only();
    let mut rows = Vec::new();
    let mut cases = Vec::new();
    for &n in &opts.points {
        let mut s = session(n)?;
        let names = VISUALS.iter().map(|v| v.0).chain(WAYS.iter().map(|w| w.0));
        for name in names.filter(|v| wanted(opts, v)) {
            let (row, snap) = one(&mut s, name, n, opts, &fonts).map_err(|e| format!("{name}: {e}"))?;
            if !opts.no_renderer {
                rows.push(row);
            }
            if opts.browser.is_some() && name.starts_with(OURS) {
                cases.push(host_page::Case::of(&s, name, n, &snap)?);
            }
        }
        if wanted(opts, PAGE_OF_TEN) && !opts.no_renderer {
            rows.push(ten(&mut s, n, opts, &fonts)?);
        }
    }
    let mut out = json!({});
    if !rows.is_empty() {
        println!("{}", told("BIcraft's renderer", &TIMED, &rows));
        println!("{}", count(&rows, &TIMED));
        out["renderer"] = as_json(&rows, &TIMED);
    }
    if let Some(browser) = &opts.browser {
        let measured = host_page::run(browser, &cases, opts)?;
        let rows: Vec<Row> = measured
            .iter()
            .map(|m| Row {
                visual: m.visual.clone(),
                points: m.points,
                given: m.given,
                ms: m.ms.clone(),
                made: m.made.clone(),
            })
            .collect();
        println!(
            "{}",
            told("The packaged scripts, in the browser", &host_page::TIMED, &rows)
        );
        println!("{}", count(&rows, &host_page::TIMED));
        out["browser"] = as_json(&rows, &host_page::TIMED);
    }
    if let Some(path) = &opts.against {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let before: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let (l, compared) = slower(&before, &out);
        println!(
            "\n{} of {compared} figures slower than before by more than a tenth",
            l.len()
        );
        for (name, was, is) in l {
            println!("- {name}: {was:.1} ms, then {is:.1} ms");
        }
    }
    if let Some(path) = &opts.json {
        std::fs::write(path, format!("{out:#}\n")).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}
