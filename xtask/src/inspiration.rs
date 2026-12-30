//! `cargo xtask templates inspiration`: writes the built-in Inspiration report
//! (`crates/templates/templates/inspiration/`, docs/templates.md) from `examples/inspiration.json`,
//! which says once, in English and French, what each page shows; a page or a variant added there
//! is in the report, in its contents and in both languages.
//!
//! The file holds the engine commands that build the model (`model`), the French of the data's
//! texts (`words`) and of the fields' names (`names`), the questions of the contents page
//! (`questions`) and the pages (`pages`): each with its name, when to use the visual (`lead`),
//! the questions it answers (`ask`) and its variants, a visual type with its fields and the
//! commands that format it (`do`). A text in both languages is `{"en": …, "fr": …}`.
//!
//! Role: create report (locale)

use std::path::Path;

use serde_json::{Map, Value, json};

/// The template's folder, and its source.
pub const ID: &str = "inspiration";
const SOURCE: &str = "examples/inspiration.json";

/// The margin of a page 1280 wide, and what its header takes.
const MARGIN: f64 = 24.0;
const INNER: f64 = 1232.0;
const TOP: f64 = 88.0;
/// A variant's height, and the room between two of them.
const CELL: f64 = 304.0;
const GAP: (f64, f64) = (16.0, 12.0);
/// The outline of a button: it reads on a light page and on a dark one.
const LINE: &str = "#8A94A6";

/// Where the `n` variants of a page go, `(x, y, width, height)`: two rows, the second wider when
/// it holds fewer.
fn cells(n: usize) -> Vec<(f64, f64, f64, f64)> {
    let first = if n <= 4 { 2 } else { 3 };
    let rows = [first.min(n), n.saturating_sub(first)];
    let mut out = Vec::with_capacity(n);
    let mut y = TOP;
    for across in rows {
        if across == 0 {
            continue;
        }
        let w = (INNER - GAP.0 * (across as f64 - 1.0)) / across as f64;
        for i in 0..across {
            let x = MARGIN + i as f64 * (w + GAP.0);
            out.push((round(x), y, round(w), CELL));
        }
        y += CELL + GAP.1;
    }
    out
}

fn round(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v.get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{SOURCE}: no text `{k}` in {}", short(v)))
}

fn list<'a>(v: &'a Value, k: &str) -> Result<&'a Vec<Value>, String> {
    v.get(k)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{SOURCE}: no list `{k}` in {}", short(v)))
}

fn short(v: &Value) -> String {
    v.to_string().chars().take(120).collect()
}

/// `v` with each `{"en": …, "fr": …}` in it replaced by its text in `lang`.
fn said(v: &Value, lang: &str) -> Value {
    match v {
        Value::Object(o) => {
            if o.len() == 2
                && let (Some(_), Some(_), Some(x)) = (o.get("en"), o.get("fr"), o.get(lang))
            {
                return x.clone();
            }
            Value::Object(o.iter().map(|(k, x)| (k.clone(), said(x, lang))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| said(x, lang)).collect()),
        _ => v.clone(),
    }
}

/// The batch being written, in one language.
struct Batch<'a> {
    lang: &'a str,
    /// The data's texts in this language (empty in English).
    words: Map<String, Value>,
    names: &'a Map<String, Value>,
    steps: Vec<Value>,
    /// Where the page's visuals go on a phone, from the top.
    phone: Phone,
}

/// The phone layout of the page being written: 324 wide, one thing under the other, the buttons
/// of the contents two by two.
#[derive(Default)]
struct Phone {
    y: f64,
    /// The left button of a pair is placed; the next goes beside it.
    beside: bool,
    visuals: Vec<Value>,
}

impl Phone {
    const WIDTH: f64 = 324.0;
    const ROOM: f64 = 8.0;

    fn put(&mut self, visual: &str, height: f64) {
        self.end_pair();
        self.at(visual, 0.0, Self::WIDTH, height);
        self.y += height + Self::ROOM;
    }

    fn put_button(&mut self, visual: &str) {
        const HEIGHT: f64 = 36.0;
        let width = (Self::WIDTH - Self::ROOM) / 2.0;
        let x = if self.beside { width + Self::ROOM } else { 0.0 };
        self.at(visual, x, width, HEIGHT);
        self.beside = !self.beside;
        if !self.beside {
            self.y += HEIGHT + Self::ROOM;
        }
    }

    fn end_pair(&mut self) {
        if std::mem::take(&mut self.beside) {
            self.y += 36.0 + Self::ROOM;
        }
    }

    fn at(&mut self, visual: &str, x: f64, width: f64, height: f64) {
        self.visuals
            .push(json!({"visual": visual, "x": x, "y": self.y, "width": width, "height": height}));
    }
}

impl Batch<'_> {
    /// Adds a step; its number.
    fn add(&mut self, command: &str, params: Value) -> usize {
        self.steps.push(json!({"command": command, "params": params}));
        self.steps.len() - 1
    }

    fn word(&self, s: &str) -> String {
        self.words.get(s).and_then(Value::as_str).unwrap_or(s).to_string()
    }

    /// `Shop[Shop]=Ghent` with its value in this language.
    fn target(&self, t: &str) -> String {
        match t.split_once("]=") {
            Some((field, value)) => format!("{field}]={}", self.word(value)),
            None => t.to_string(),
        }
    }

    /// A formatting command's parameters: its texts in this language, and the values of the data
    /// it names.
    fn params(&self, command: &str, p: &Value) -> Value {
        let mut p = said(p, self.lang);
        let Some(o) = p.as_object_mut() else { return p };
        match command {
            "visual.series" => {
                if let Some(Value::String(t)) = o.get_mut("target") {
                    *t = self.target(t);
                }
                if let Some(Value::Object(c)) = o.get_mut("colors") {
                    *c = std::mem::take(c)
                        .into_iter()
                        .map(|(k, v)| (self.target(&k), v))
                        .collect();
                }
            }
            "visual.filter" => {
                for k in ["in", "not_in"] {
                    for x in o.get_mut(k).and_then(Value::as_array_mut).into_iter().flatten() {
                        if let Some(s) = x.as_str() {
                            *x = json!(self.word(s));
                        }
                    }
                }
            }
            _ => {}
        }
        p
    }

    /// A line of text on the page, in the theme's ink.
    fn line(&mut self, page: &str, at: (f64, f64, f64, f64), text: &str, size: f64, bold: bool) {
        let mut run = json!({"text": text, "font_size": size});
        if bold {
            run["bold"] = json!(true);
        }
        let n = self.add(
            "visual.add",
            json!({"page": page, "visual_type": "textbox", "key": format!("text-{}", self.steps.len()), "x": at.0, "y": at.1, "width": at.2, "height": at.3}),
        );
        let visual = format!("@step:{n}");
        // two lines where the phone is narrower than the sentence
        let wide = text.chars().count() as f64 * size * 0.75;
        self.phone
            .put(&visual, size * 1.8 * (wide / Phone::WIDTH).ceil().max(1.0) + 6.0);
        self.add(
            "textbox.set",
            json!({"page": page, "visual": visual, "paragraphs": [{"runs": [run]}]}),
        );
        self.add(
            "visual.format",
            json!({"page": page, "visual": visual, "background": false, "border": false, "padding": 0}),
        );
    }

    /// A button that opens the page `to`, which it names.
    fn button(&mut self, page: &str, (x, y): (f64, f64), to: &str) {
        let n = self.add(
            "visual.add",
            json!({"page": page, "visual_type": "actionButton", "key": format!("to-{}", self.steps.len()), "x": x, "y": y, "width": 144, "height": 30}),
        );
        let visual = format!("@step:{n}");
        self.phone.put_button(&visual);
        let ink = json!({"solid": {"color": {"expr": {"ThemeDataColor": {"ColorId": 1, "Percent": 0}}}}});
        let objects: Vec<Value> = [
            ("text", "show", json!(true)),
            ("text", "text", json!(to)),
            ("text", "fontSize", json!(8.5)),
            ("text", "fontColor", ink),
            ("text", "horizontalAlignment", json!("center")),
            ("icon", "show", json!(false)),
            ("outline", "show", json!(true)),
            ("outline", "lineColor", json!({"color": LINE})),
            ("outline", "weight", json!(1)),
            ("fill", "show", json!(false)),
        ]
        .into_iter()
        .map(|(object, property, value)| json!({"object": object, "property": property, "value": value}))
        .collect();
        self.add(
            "visual.format",
            json!({"page": page, "visual": visual, "objects": objects, "alt_text": to, "padding": 0}),
        );
        self.add(
            "visual.set_action",
            json!({"page": page, "visual": visual, "type": "page_navigation", "destination": to, "tooltip": to}),
        );
    }

    /// Ends the page: its phone layout.
    fn phone_layout(&mut self, page: &str) {
        let visuals = std::mem::take(&mut self.phone).visuals;
        self.add("visual.mobile", json!({"page": page, "visuals": visuals}));
    }

    /// The model: its commands, the data's texts in this language, and the fields' French names.
    fn model(&mut self, src: &Value) -> Result<(), String> {
        let steps = list(src, "model")?;
        for s in steps {
            let command = text(s, "command")?;
            let mut p = said(s.get("params").unwrap_or(&Value::Null), self.lang);
            if command == "table.enter_data" {
                let cells = p
                    .get_mut("rows")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten();
                for x in cells.filter_map(Value::as_array_mut).flatten() {
                    if let Some(t) = x.as_str() {
                        *x = json!(self.word(t));
                    }
                }
            }
            self.add(command, p);
        }
        for (field, name) in self.names {
            let (table, column) = field
                .strip_suffix(']')
                .and_then(|f| f.split_once('['))
                .ok_or_else(|| format!("{SOURCE}: `{field}` is not a field"))?;
            let object = if table.is_empty() {
                let home = steps
                    .iter()
                    .filter(|s| s.get("command").and_then(Value::as_str) == Some("measure.add"))
                    .filter_map(|s| s.get("params"))
                    .find(|p| p.get("name").and_then(Value::as_str) == Some(column))
                    .and_then(|p| p.get("table"))
                    .ok_or_else(|| format!("{SOURCE}: no measure {field}"))?;
                json!({"table": home, "measure": column})
            } else {
                json!({"table": table, "column": column})
            };
            self.add(
                "translation.set",
                json!({"culture": "fr-FR", "object": object, "property": "caption", "value": name}),
            );
        }
        Ok(())
    }

    /// The page of one visual: its name, when to use it, and its variants side by side.
    fn page(&mut self, p: &Value, contents: &str) -> Result<(), String> {
        let page = said(p.get("name").unwrap_or(&Value::Null), self.lang);
        let page = page
            .as_str()
            .ok_or_else(|| format!("{SOURCE}: a page has no name"))?;
        self.line(page, (MARGIN, 10.0, 900.0, 42.0), page, 20.0, true);
        let lead = said(p, self.lang);
        self.line(
            page,
            (MARGIN, 50.0, 1000.0, 28.0),
            text(&lead, "lead")?,
            12.0,
            false,
        );
        self.button(page, (1112.0, 18.0), contents);
        let variants = list(p, "variants")?;
        for (i, (v, (x, y, w, h))) in variants.iter().zip(cells(variants.len())).enumerate() {
            let title = said(v, self.lang);
            let mut fields = Vec::new();
            for f in list(v, "fields")? {
                match f.as_array().map(Vec::as_slice) {
                    Some([Value::String(role), Value::String(field)]) => {
                        fields.push((role.as_str(), field.as_str()))
                    }
                    _ => return Err(format!("{SOURCE}: {} is not [role, field]", short(f))),
                }
            }
            let bound: Vec<Value> = fields
                .iter()
                .map(|(role, field)| json!({"role": role, "field": field}))
                .collect();
            let n = self.add(
                "visual.add",
                json!({"page": page, "visual_type": text(v, "type")?, "key": format!("v{}", i + 1),
                       "x": x, "y": y, "width": w, "height": h, "fields": bound}),
            );
            let visual = format!("@step:{n}");
            self.phone.put(&visual, 280.0);
            self.add(
                "visual.set_title",
                json!({"page": page, "visual": visual,
                       "title": {"text": text(&title, "title")?, "font_size": 11, "show": true}}),
            );
            for d in v.get("do").and_then(Value::as_array).into_iter().flatten() {
                let Some([Value::String(command), params]) = d.as_array().map(Vec::as_slice) else {
                    return Err(format!("{SOURCE}: {} is not [command, params]", short(d)));
                };
                let mut q = json!({"page": page, "visual": visual});
                if let (Some(q), Value::Object(p)) = (q.as_object_mut(), self.params(command, params)) {
                    q.extend(p);
                }
                self.add(command, q);
            }
            if self.lang == "fr" {
                for (at, (role, field)) in fields.iter().enumerate() {
                    let index = fields.iter().take(at).filter(|(r, _)| r == role).count();
                    if let Some(name) = self.names.get(*field).cloned() {
                        self.add(
                            "visual.rename_field",
                            json!({"page": page, "visual": visual, "role": role, "index": index, "name": name}),
                        );
                    }
                }
            }
        }
        self.phone_layout(page);
        Ok(())
    }
}

/// The batch of the report in `lang` (`en` or `fr`), and its pages' names.
pub fn batch(src: &Value, lang: &str) -> Result<(Vec<Value>, Vec<String>), String> {
    let object = |k: &str| {
        src.get(k)
            .and_then(Value::as_object)
            .ok_or_else(|| format!("{SOURCE}: no object `{k}`"))
    };
    let mut b = Batch {
        lang,
        words: if lang == "fr" {
            object("words")?.clone()
        } else {
            Map::new()
        },
        names: object("names")?,
        steps: Vec::new(),
        phone: Phone::default(),
    };
    b.model(src)?;
    b.add("report.new", json!({"base_theme": "none"}));
    b.add("theme.set", json!({"builtin": "bicraft"}));
    let here = said(src, lang);
    let pages = list(&here, "pages")?;
    let first = here.get("contents").unwrap_or(&Value::Null);
    let contents = text(first, "name")?;
    let mut names = vec![contents.to_string()];
    b.add("page.add", json!({"display_name": contents, "key": "contents"}));
    for p in pages {
        let name = text(p, "name")?;
        if names.iter().any(|n| n == name) {
            return Err(format!("{SOURCE}: two pages are named {name}"));
        }
        names.push(name.to_string());
        b.add("page.add", json!({"display_name": name, "key": text(p, "id")?}));
    }
    b.add("page.remove", json!({"page": "Page 1"}));
    // the contents: the questions, and under each the visuals that answer it
    b.line(
        contents,
        (MARGIN, 14.0, 1000.0, 46.0),
        text(first, "title")?,
        24.0,
        true,
    );
    b.line(
        contents,
        (MARGIN, 58.0, INNER, 30.0),
        text(first, "lead")?,
        12.0,
        false,
    );
    let mut linked = Vec::new();
    for (i, q) in list(&here, "questions")?.iter().enumerate() {
        let (x, y) = (MARGIN + (i % 4) as f64 * 312.0, 100.0 + (i / 4) as f64 * 308.0);
        b.line(contents, (x, y, 296.0, 32.0), text(q, "name")?, 14.0, true);
        b.line(contents, (x, y + 30.0, 296.0, 26.0), text(q, "ask")?, 10.0, false);
        let id = q.get("id");
        let mine = pages.iter().filter(|p| {
            let asked = p.get("ask").and_then(Value::as_array);
            asked.is_some_and(|a| a.iter().any(|x| Some(x) == id))
        });
        for (j, p) in mine.enumerate() {
            let name = text(p, "name")?;
            linked.push(name);
            let at = (x + (j % 2) as f64 * 150.0, y + 62.0 + (j / 2) as f64 * 36.0);
            b.button(contents, at, name);
        }
    }
    if let Some(p) = names.iter().skip(1).find(|n| !linked.contains(&n.as_str())) {
        return Err(format!("{SOURCE}: no question of the contents leads to {p}"));
    }
    b.phone_layout(contents);
    for p in list(src, "pages")? {
        b.page(p, contents)?;
    }
    Ok((b.steps, names))
}

/// The report's files, by name.
pub fn files(root: &Path) -> Result<Vec<(String, String)>, String> {
    let src = super::templates::read_json(&root.join(SOURCE))?;
    let mut out = Vec::new();
    let mut pages = Map::new();
    for lang in ["en", "fr"] {
        let (steps, names) = batch(&src, lang)?;
        let lines: Vec<String> = steps.iter().map(Value::to_string).collect();
        out.push((format!("{lang}.json"), format!("[\n{}\n]\n", lines.join(",\n"))));
        pages.insert(lang.into(), json!(names));
    }
    let mut meta = src.get("meta").cloned().unwrap_or_else(|| json!({}));
    if let Some(m) = meta.as_object_mut() {
        m.insert("pages".into(), Value::Object(pages));
    }
    let text = serde_json::to_string_pretty(&meta).map_err(|e| e.to_string())?;
    out.push(("meta.json".into(), format!("{text}\n")));
    Ok(out)
}

pub fn write(root: &Path) -> Result<(), String> {
    let dir = root.join("crates/templates/templates").join(ID);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for (name, text) in files(root)? {
        super::templates::write(&dir.join(&name), text.as_bytes())?;
        eprintln!("{ID}/{name}: {} lines", text.lines().count());
    }
    eprintln!("next: cargo xtask templates thumbs, gallery and check");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The report shipped is the one its source describes: whoever changes one runs
    /// `cargo xtask templates inspiration`.
    #[test]
    fn the_report_is_the_one_its_source_describes() {
        let root = crate::root();
        let dir = root.join("crates/templates/templates").join(ID);
        for (name, text) in files(&root).unwrap() {
            let kept = std::fs::read_to_string(dir.join(&name)).unwrap_or_default();
            assert!(
                kept.replace("\r\n", "\n") == text,
                "{ID}/{name} is not what {SOURCE} gives: run cargo xtask templates inspiration"
            );
        }
    }

    /// Two rows inside the page, whatever the number of variants; no two of them meet.
    #[test]
    fn variants_stand_side_by_side() {
        for n in 1..=6 {
            let c = cells(n);
            assert_eq!(c.len(), n);
            for (i, a) in c.iter().enumerate() {
                assert!(
                    a.0 >= MARGIN && a.0 + a.2 <= MARGIN + INNER + 0.1 && a.1 + a.3 <= 720.0,
                    "{a:?}"
                );
                for b in &c[i + 1..] {
                    assert!(
                        a.0 + a.2 < b.0 || b.0 + b.2 < a.0 || a.1 + a.3 < b.1,
                        "{a:?} {b:?}"
                    );
                }
            }
        }
    }
}
