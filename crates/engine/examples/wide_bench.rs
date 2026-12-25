//! Dev aid: the everyday acts on models of many objects and no rows (G540), one by one, each with
//! its time, its peak of memory and how many names it read to find tables and measures.
//!
//! ```text
//! cargo run --release -p bicraft-engine --example wide_bench -- SHAPE SCALE DIR [ACT…]
//! ```
//!
//! `SHAPE` is `wide` (400 tables, 6,000 columns, 5,000 measures calling one another up to 40 deep,
//! 900 relationships, 60 roles, 120 calculation items, 12 languages, 150 pages of 40 visuals),
//! `hub` (few tables, one of them holding every measure, and every measure reading one other) or
//! `flakes` (1,600 small tables in chains, 40 perspectives, few measures, 4 pages of 300 visuals).
//! `SCALE` multiplies the counts (1 when it is `1`, a quarter when it is `0.25`), never the depth,
//! so that two runs show what grows faster than the objects. The project is written once in `DIR`
//! and kept. The numbers are indicative: they measure this machine in its current state.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use bicraft_engine::Session;
use serde_json::{Value, json};

const LANGUAGES: [&str; 12] = [
    "fr-FR", "de-DE", "es-ES", "it-IT", "pt-BR", "nl-NL", "sv-SE", "pl-PL", "tr-TR", "ja-JP", "ko-KR",
    "ar-SA",
];
/// Measures call the two before them, up to this deep.
const DEPTH: usize = 40;
const TYPES: [&str; 5] = ["int64", "string", "double", "dateTime", "decimal"];

struct Shape {
    tables: usize,
    columns: usize,
    measures: usize,
    relationships: usize,
    roles: usize,
    items: usize,
    languages: usize,
    perspectives: usize,
    pages: usize,
    visuals: usize,
    /// Every measure in the first table, each reading the first one.
    hub: bool,
}

fn shape(name: &str, k: f64) -> Result<Shape, String> {
    let n = |full: usize| ((full as f64 * k).round() as usize).max(1);
    Ok(match name {
        "wide" => Shape {
            tables: n(400),
            columns: 15,
            measures: n(5000),
            relationships: n(900),
            roles: n(60),
            items: n(120),
            languages: 12,
            perspectives: 4,
            pages: n(150),
            visuals: 40,
            hub: false,
        },
        "hub" => Shape {
            tables: 5,
            columns: n(1200),
            measures: n(8000),
            relationships: 4,
            roles: 3,
            items: 10,
            languages: 2,
            perspectives: 2,
            pages: n(60),
            visuals: 20,
            hub: true,
        },
        "flakes" => Shape {
            tables: n(1600),
            columns: 4,
            measures: n(800),
            relationships: n(1599),
            roles: 10,
            items: 5,
            languages: 1,
            perspectives: n(40),
            pages: 4,
            visuals: n(300),
            hub: false,
        },
        other => return Err(format!("no such shape: {other}")),
    })
}

/// The measures' expression: aggregations of the measure's own table, and the two measures before
/// it in its chain (so a walk that visits a measure once per path never ends).
fn dax(s: &Shape, m: usize, facts: usize) -> String {
    let t = if s.hub { 1 } else { m % facts };
    let c = if s.hub {
        2 + 5 * (m % (s.columns / 5).max(1))
    } else {
        2
    };
    let base = match m % 4 {
        0 => format!("SUM('Table {t}'[Col {t}.{c}])"),
        1 => format!("CALCULATE(SUM('Table {t}'[Col {t}.{c}]), 'Table {t}'[Col {t}.0] > {m})"),
        2 => format!("SUMX('Table {t}', 'Table {t}'[Col {t}.0] * 'Table {t}'[Col {t}.{c}])"),
        _ => format!("VAR x = COUNTROWS('Table {t}') RETURN DIVIDE(x, 2)"),
    };
    if s.hub {
        return if m == 0 {
            base
        } else {
            format!("{base} + [Measure 0]")
        };
    }
    match m % DEPTH {
        0 => base,
        1 => format!("{base} + [Measure {}]", m - 1),
        _ => format!("{base} + [Measure {}] - [Measure {}]", m - 1, m - 2),
    }
}

fn model(s: &Shape) -> Value {
    // a tenth of the tables hold facts and measures, the others describe them
    let facts = (s.tables / 10).max(1);
    let mut tables: Vec<Value> = (0..s.tables)
        .map(|t| {
            let columns: Vec<Value> = (0..s.columns)
                .map(|c| {
                    json!({"name": format!("Col {t}.{c}"), "dataType": TYPES[c % TYPES.len()],
                        "sourceColumn": format!("Col {t}.{c}"), "summarizeBy": "none",
                        "lineageTag": format!("10000000-0000-0000-{:04x}-{c:012x}", t % 65536)})
                })
                .collect();
            let names: Vec<String> = (0..s.columns).map(|c| format!("\"Col {t}.{c}\"")).collect();
            let query = format!("let\n    Source = #table({{{}}}, {{}})\nin\n    Source", names.join(", "));
            let home = |m: usize| if s.hub { 0 } else { m % facts };
            let measures: Vec<Value> = (0..s.measures)
                .filter(|m| home(*m) == t)
                .map(|m| {
                    json!({"name": format!("Measure {m}"), "expression": dax(s, m, facts), "formatString": "#,0",
                        "displayFolder": format!("Folder {}", m % 9),
                        "lineageTag": format!("20000000-0000-0000-0000-{m:012x}")})
                })
                .collect();
            json!({"name": format!("Table {t}"), "lineageTag": format!("30000000-0000-0000-0000-{t:012x}"),
                "columns": columns, "measures": measures,
                "partitions": [{"name": format!("Table {t}"), "mode": "import",
                    "source": {"type": "m", "expression": query}}]})
        })
        .collect();
    for g in 0..s.items.div_ceil(20) {
        let items: Vec<Value> = (0..s.items.saturating_sub(g * 20).min(20))
            .map(|i| {
                json!({"name": format!("Item {g}.{i}"), "ordinal": i,
                    "expression": format!("CALCULATE(SELECTEDMEASURE(), 'Table 1'[Col 1.0] > {i}) + [Measure 0]")})
            })
            .collect();
        tables.push(json!({"name": format!("Group {g}"),
            "calculationGroup": {"precedence": g + 1, "calculationItems": items},
            "columns": [{"name": format!("Group {g} item"), "dataType": "string", "sourceColumn": "Name"}],
            "partitions": [{"name": format!("Group {g}"), "mode": "import", "source": {"type": "calculationGroup"}}]}));
    }
    // a star (each fact to dimensions of its own choice), or chains of 40 tables for `flakes`
    let described = s.tables.saturating_sub(facts).max(1);
    let relationships: Vec<Value> = (0..s.relationships)
        .filter_map(|r| {
            let (from, to) = if s.columns == 4 {
                ((r % DEPTH != DEPTH - 1 && r + 1 < s.tables).then_some(r)?, r + 1)
            } else {
                (r % facts, facts + (r * 7 + r / facts) % described)
            };
            Some(
                json!({"name": format!("rel-{r}"), "fromTable": format!("Table {from}"),
                "fromColumn": format!("Col {from}.{}", (r / facts) % 3 * 5 % s.columns),
                "toTable": format!("Table {to}"), "toColumn": format!("Col {to}.0")}),
            )
        })
        .collect();
    let roles: Vec<Value> = (0..s.roles)
        .map(|r| {
            let filters: Vec<Value> = (0..5)
                .map(|k| (r + k * 3) % s.tables)
                .collect::<std::collections::BTreeSet<_>>()
                .iter()
                .map(|t| json!({"name": format!("Table {t}"), "filterExpression": format!("'Table {t}'[Col {t}.0] > {r}")}))
                .collect();
            json!({"name": format!("Role {r}"), "modelPermission": "read", "tablePermissions": filters})
        })
        .collect();
    let named = |list: &Value, lang: &str| -> Vec<Value> {
        list.as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| o["name"].as_str())
            .map(|n| json!({"name": n, "translatedCaption": format!("{n} {lang}")}))
            .collect()
    };
    let cultures: Vec<Value> = LANGUAGES
        .iter()
        .take(s.languages)
        .map(|l| {
            let translated: Vec<Value> = tables
                .iter()
                .map(|t| {
                    let name = t["name"].as_str().unwrap_or_default();
                    json!({"name": name, "translatedCaption": format!("{name} {l}"),
                        "columns": named(&t["columns"], l), "measures": named(&t["measures"], l)})
                })
                .collect();
            json!({"name": l, "translations": {"model": {"name": "Model", "tables": translated}}})
        })
        .collect();
    let perspectives: Vec<Value> = (0..s.perspectives)
        .map(|p| {
            let members: Vec<Value> = tables
                .iter()
                .skip(p)
                .step_by(4)
                .map(|t| json!({"name": t["name"], "includeAll": true}))
                .collect();
            json!({"name": format!("Perspective {p}"), "tables": members})
        })
        .collect();
    json!({"name": "Wide", "compatibilityLevel": 1605, "model": {
        "culture": "en-US", "discourageImplicitMeasures": true,
        "defaultPowerBIDataSourceVersion": "powerBI_V3",
        "tables": tables, "relationships": relationships, "roles": roles,
        "cultures": cultures, "perspectives": perspectives}})
}

/// The report of a shape, by the commands a person's clicks run, as one batch.
fn report(s: &Shape) -> Vec<(String, Value)> {
    let names: Vec<String> = (0..s.pages).map(|p| format!("Page {p}")).collect();
    let mut steps = vec![("report.new".to_string(), json!({"pages": ["Page 0"]}))];
    steps.extend(
        names
            .iter()
            .skip(1)
            .map(|n| ("page.add".to_string(), json!({"display_name": n}))),
    );
    let facts = (s.tables / 10).max(1);
    for (p, page) in names.iter().enumerate() {
        for v in 0..s.visuals {
            let n = p * s.visuals + v;
            let t = if s.hub { 1 } else { n % s.tables };
            let measure = format!("[Measure {}]", n % s.measures);
            let column = format!("Table {t}[Col {t}.1]");
            let (kind, fields) = match v % 4 {
                0 => ("card", json!([{"role": "Values", "field": measure}])),
                1 => (
                    "tableEx",
                    json!([{"role": "Values", "field": column}, {"role": "Values", "field": measure},
                    {"role": "Values", "field": format!("[Measure {}]", (n + facts) % s.measures)}]),
                ),
                2 => ("slicer", json!([{"role": "Values", "field": column}])),
                _ => (
                    "clusteredColumnChart",
                    json!([{"role": "Category", "field": column}, {"role": "Y", "field": measure}]),
                ),
            };
            steps.push((
                "visual.add".into(),
                json!({"page": page, "visual_type": kind, "fields": fields,
                "x": (v % 8) * 150, "y": (v / 8 % 5) * 140, "width": 140, "height": 130}),
            ));
        }
    }
    steps
}

/// The peak of the process's memory since the last call, in MB (Linux; 0 elsewhere).
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = status
        .lines()
        .find_map(|l| l.strip_prefix("VmHWM:"))
        .and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok());
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    kb.unwrap_or(0) / 1024
}

struct Bench {
    s: Session,
    only: Vec<String>,
}

impl Bench {
    fn timed<T>(&mut self, act: &str, run: impl FnOnce(&mut Session) -> Result<T, String>) -> Option<T> {
        if !self.only.is_empty() && !self.only.iter().any(|o| o == act) {
            return None;
        }
        peak();
        bicraft_model::NAMES_READ.with(|n| n.set(0));
        let start = Instant::now();
        let out = run(&mut self.s);
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let note = match &out {
            Ok(_) => String::new(),
            Err(e) => format!("  FAILED {}", e.chars().take(160).collect::<String>()),
        };
        let names = bicraft_model::NAMES_READ.with(std::cell::Cell::get);
        println!("{act:<18} {ms:>10.1} ms {:>7} MB {names:>11} names{note}", peak());
        out.ok()
    }

    fn act(&mut self, act: &str, id: &str, params: Value) -> Option<Value> {
        self.timed(act, |s| s.execute(id, &params))
    }
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(to).map_err(io)?;
    for entry in std::fs::read_dir(from).map_err(io)? {
        let entry = entry.map_err(io)?;
        let target = to.join(entry.file_name());
        if entry.file_type().map_err(io)?.is_dir() {
            copy(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target).map_err(io)?;
        }
    }
    Ok(())
}

/// `base` copied beside it and edited by `edits`.
fn version(base: &Path, name: &str, edits: &[(&str, Value)]) -> Result<PathBuf, String> {
    let dir = base.with_file_name(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    copy(base, &dir)?;
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": dir.join("Wide.pbip")}))?;
    for (id, params) in edits {
        s.execute(id, params)?;
    }
    s.execute("file.save", &json!({}))?;
    Ok(dir)
}

fn run(args: &[String]) -> Result<(), String> {
    let [name, scale, dir, only @ ..] = args else {
        return Err("usage: wide_bench wide|hub|flakes SCALE DIR [ACT…]".into());
    };
    let k: f64 = scale.parse().map_err(|_| format!("not a scale: {scale}"))?;
    let sh = shape(name, k)?;
    let root = Path::new(dir).join(format!("{name}-{scale}"));
    let base = root.join("base");
    let project = base.join("Wide.pbip");
    let mut b = Bench {
        s: Session::new(),
        only: only.to_vec(),
    };
    println!("{name} × {scale}");
    if !project.exists() {
        std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;
        let bim = root.join("model.bim");
        std::fs::write(&bim, model(&sh).to_string()).map_err(|e| e.to_string())?;
        let mut made = Bench {
            s: Session::new(),
            only: vec![],
        };
        made.act("make: open bim", "file.open", json!({"path": bim}));
        let steps = report(&sh);
        made.timed("make: report", |s| {
            s.batch_atomic(&steps).map_err(|e| format!("{e:?}"))
        });
        made.act("make: save", "file.save_as", json!({"path": project}));
    }
    // `save` never writes the project the next runs open
    b.only.extend(["open".to_string(), "save copy".to_string()]);
    if only.is_empty() {
        b.only.clear();
    }
    b.act("open", "file.open", json!({"path": project}))
        .ok_or("the project does not open")?;
    b.timed("snapshot", |s| Ok(s.snapshot().to_string().len()));
    b.act("inspect", "file.inspect", json!({}));
    b.act("summary", "model.summary", json!({}));
    b.act("model.get", "model.get", json!({"detail": "full"}));
    b.act("validate", "model.validate", json!({}));
    b.act("report.validate", "report.validate", json!({}));
    b.act("analyze", "model.analyze", json!({}));
    b.act("usage one", "model.usage", json!({"object": "[Measure 0]"}));
    b.act("usage all", "model.usage", json!({}));
    b.act("unused", "model.unused", json!({}));
    b.act("lineage", "model.lineage", json!({"measure": "Measure 39"}));
    b.act("dependencies", "query.dependencies", json!({}));
    b.act("translations", "translation.list", json!({}));
    b.act("document", "model.document", json!({"out": root.join("doc.md")}));
    b.act(
        "replace preview",
        "model.replace_dax",
        json!({"find": "SUMX", "replace": "SUMX", "preview": true}),
    );
    b.act(
        "evaluate",
        "dax.evaluate",
        json!({"query": "EVALUATE ROW(\"x\", [Measure 39])"}),
    );
    // edits, each followed by what a person sees again: its undo
    b.act(
        "add measure",
        "measure.add",
        json!({"table": "Table 0", "name": "New one", "expression": "[Measure 0] + 1"}),
    );
    b.act(
        "set measure",
        "measure.set",
        json!({"name": "New one", "expression": "[Measure 0] + 2"}),
    );
    b.act(
        "rename used",
        "measure.rename",
        json!({"name": "Measure 0", "new_name": "Base"}),
    );
    b.act("undo rename", "edit.undo", json!({}));
    b.act("redo rename", "edit.redo", json!({}));
    b.act("undo again", "edit.undo", json!({}));
    b.act(
        "rename column",
        "column.rename",
        json!({"table": "Table 1", "name": "Col 1.0", "new_name": "Key"}),
    );
    b.act(
        "rename table",
        "table.rename",
        json!({"name": "Table 1", "new_name": "Facts"}),
    );
    b.act("remove measure", "measure.remove", json!({"name": "New one"}));
    b.act(
        "add visual",
        "visual.add",
        json!({"page": "Page 0", "visual_type": "card", "x": 0, "y": 0, "width": 100, "height": 100,
        "fields": [{"role": "Values", "field": "[Measure 0]"}]}),
    );
    b.act("add page", "page.add", json!({"display_name": "One more"}));
    b.timed("snapshot again", |s| Ok(s.snapshot().to_string().len()));
    b.timed("ten edits", |s| {
        (0..10).try_for_each(|i| {
            s.execute(
                "measure.set",
                &json!({"name": "Measure 1", "format_string": format!("0.{}", "0".repeat(i + 1))}),
            )
            .map(|_| ())
        })
    });
    let left = b.s.execute("edit.history", &json!({}))?;
    println!("undo steps kept: {}", left["undo"].as_array().map_or(0, Vec::len));
    let out = root.join(format!("copy-{}", std::process::id()));
    b.act(
        "save copy",
        "file.save_as",
        json!({"path": out.join("Copy.pbip")}),
    );
    b.act(
        "edit after save",
        "measure.set",
        json!({"name": "Measure 1", "format_string": "0"}),
    );
    b.act("save", "file.save", json!({}));
    b.act(
        "save pbix",
        "file.save_as",
        json!({"path": root.join("copy.pbix"), "empty_tables": true, "overwrite": true}),
    );
    b.act("open pbix", "file.open", json!({"path": root.join("copy.pbix")}));
    if b.s.model.is_some() {
        b.act(
            "edit pbix",
            "measure.rename",
            json!({"name": "Measure 0", "new_name": "Base"}),
        );
        b.act("save edited pbix", "file.save", json!({}));
    }
    std::fs::remove_dir_all(&out).map_err(|e| e.to_string())?;
    let wanted = |a: &str| only.is_empty() || only.iter().any(|o| o == a);
    if wanted("diff") || wanted("merge") {
        let ours = version(
            &base,
            "ours",
            &[
                ("measure.rename", json!({"name": "Measure 0", "new_name": "Base"})),
                (
                    "measure.add",
                    json!({"table": "Table 0", "name": "Ours", "expression": "1"}),
                ),
            ],
        )?;
        let theirs = version(
            &base,
            "theirs",
            &[
                (
                    "measure.set",
                    json!({"name": "Measure 7", "format_string": "0.0"}),
                ),
                (
                    "measure.add",
                    json!({"table": "Table 1", "name": "Theirs", "expression": "2"}),
                ),
                ("page.add", json!({"display_name": "Theirs"})),
            ],
        )?;
        b.act(
            "diff",
            "file.diff",
            json!({"a": base.join("Wide.pbip"), "b": ours.join("Wide.pbip"), "format": "text"}),
        );
        b.act(
            "merge",
            "file.merge",
            json!({"base": base, "ours": ours, "theirs": theirs, "on_conflict": "ours"}),
        );
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("wide_bench: {e}");
            ExitCode::FAILURE
        }
    }
}
