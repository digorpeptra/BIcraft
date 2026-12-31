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
//! A page is a composition: its `cells` say where each variant goes, `[x, y, width, height]` on a
//! grid of twelve by twelve, and its `look` what it stands on. A look (`looks`) is a character:
//! a ground, inks, a title's font and size, corners. `dress` gives a variant what its look asks of
//! its visual type (`do`), and the sizes that type takes on a `phone`; `$ink` is the look's `ink`.
//!
//! Role: create report (locale)

use std::path::Path;

use serde_json::{Map, Value, json};

/// The template's folder, and its source.
pub const ID: &str = "inspiration";
const SOURCE: &str = "examples/inspiration.json";

/// The margin of a page, what its header takes, the room between two variants, and the grid's
/// columns and rows.
const MARGIN: f64 = 24.0;
const TOP: f64 = 92.0;
const GAP: f64 = 14.0;
const GRID: f64 = 12.0;
/// A page's width unless its `width` says another; its height follows, 16:9.
const WIDTH: f64 = 1280.0;

/// The size of a variant's title on a phone, where a larger one would be cut.
const PHONE_TITLE: f64 = 10.5;

/// A place on a page: `(x, y, width, height)`.
type Place = (f64, f64, f64, f64);

/// Where `cells` of the grid are on a page `width` wide.
fn places(cells: &Value, width: f64) -> Result<Vec<Place>, String> {
    let wrong = || {
        format!(
            "{SOURCE}: {} is not a list of [x, y, width, height]",
            short(cells)
        )
    };
    let step = |all: f64| (all + GAP) / GRID;
    let (dx, dy) = (
        step(width - 2.0 * MARGIN),
        step(width * 9.0 / 16.0 - TOP - MARGIN),
    );
    let mut out = Vec::new();
    for c in cells.as_array().ok_or_else(wrong)? {
        let n: Option<Vec<f64>> = c.as_array().and_then(|c| c.iter().map(Value::as_f64).collect());
        let Some([x, y, w, h]) = n.as_deref() else {
            return Err(wrong());
        };
        if *x < 0.0 || *y < 0.0 || *w <= 0.0 || *h <= 0.0 || x + w > GRID || y + h > GRID {
            return Err(format!("{SOURCE}: {} is out of the page", short(c)));
        }
        out.push((
            round(MARGIN + x * dx),
            round(TOP + y * dy),
            round(w * dx - GAP),
            round(h * dy - GAP),
        ));
    }
    Ok(out)
}

/// `v` with each `$name` in it replaced by what `look` gives for that name.
fn dressed(v: &Value, look: &Value) -> Result<Value, String> {
    Ok(match v {
        Value::String(s) => match s.strip_prefix('$') {
            Some(k) => look
                .get(k)
                .cloned()
                .ok_or_else(|| format!("{SOURCE}: no `{k}` in the look {}", short(look)))?,
            None => v.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(|x| dressed(x, look)).collect::<Result<_, _>>()?),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| Ok((k.clone(), dressed(x, look)?)))
                .collect::<Result<_, String>>()?,
        ),
        _ => v.clone(),
    })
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
    looks: &'a Map<String, Value>,
    dress: &'a Vec<Value>,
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
    /// What a visual takes there only: a title and figures of its size.
    formats: Vec<Value>,
}

impl Phone {
    const WIDTH: f64 = 324.0;
    const ROOM: f64 = 8.0;
    /// What texts and buttons keep from the edges.
    const INSET: f64 = 10.0;

    fn put(&mut self, visual: &str, height: f64) {
        self.end_pair();
        self.at(visual, 0.0, Self::WIDTH, height);
        self.y += height + Self::ROOM;
    }

    fn put_text(&mut self, visual: &str, height: f64) {
        self.end_pair();
        self.y += if self.visuals.is_empty() { Self::ROOM } else { 0.0 };
        self.at(visual, Self::INSET, Self::WIDTH - 2.0 * Self::INSET, height);
        self.y += height;
    }

    fn put_button(&mut self, visual: &str) {
        const HEIGHT: f64 = 36.0;
        let width = (Self::WIDTH - Self::ROOM) / 2.0 - Self::INSET;
        let x = Self::INSET + if self.beside { width + Self::ROOM } else { 0.0 };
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

    /// The look `v` names, with what `v` changes of it (`with`).
    fn look(&self, v: &Value) -> Result<Value, String> {
        let name = text(v, "look")?;
        let look = self.looks.get(name).and_then(Value::as_object);
        let mut look = look.ok_or_else(|| format!("{SOURCE}: no look `{name}`"))?.clone();
        if let Some(with) = v.get("with").and_then(Value::as_object) {
            look.extend(with.clone());
        }
        Ok(Value::Object(look))
    }

    /// The colours a page stands on, and its size.
    fn ground(&mut self, page: &str, look: &Value, width: f64) -> Result<(), String> {
        let ground = text(look, "ground")?;
        let mut p = json!({"page": page, "background_color": ground, "background_transparency": 0,
                           "wallpaper_color": ground, "wallpaper_transparency": 0});
        if width != WIDTH
            && let Some(p) = p.as_object_mut()
        {
            p.insert("size".into(), json!("custom"));
            p.insert("width".into(), json!(width));
            p.insert("height".into(), json!(width * 9.0 / 16.0));
        }
        self.add("page.format", p);
        Ok(())
    }

    /// A line of text on the page, in `color` and, when it is a `title`, in the look's font.
    fn line(
        &mut self,
        page: &str,
        at: Place,
        words: &str,
        size: f64,
        title: bool,
        look: &Value,
    ) -> Result<(), String> {
        let ink = text(look, if title { "ink" } else { "muted" })?;
        let mut run = json!({"text": words, "font_size": size, "color": ink});
        if title {
            run["bold"] = json!(look.get("title_bold") != Some(&Value::Bool(false)));
            if let Some(font) = look.get("title_font") {
                run["font_family"] = font.clone();
            }
        }
        let n = self.add(
            "visual.add",
            json!({"page": page, "visual_type": "textbox", "key": format!("text-{}", self.steps.len()), "x": at.0, "y": at.1, "width": at.2, "height": at.3}),
        );
        let visual = format!("@step:{n}");
        // two lines where the phone is narrower than the sentence
        let wide = words.chars().count() as f64 * size * 0.75;
        self.phone
            .put_text(&visual, size * 1.8 * (wide / Phone::WIDTH).ceil().max(1.0) + 6.0);
        self.add(
            "textbox.set",
            json!({"page": page, "visual": visual, "paragraphs": [{"runs": [run]}]}),
        );
        self.add(
            "visual.format",
            json!({"page": page, "visual": visual, "background": false, "border": false, "padding": 0}),
        );
        Ok(())
    }

    /// A button that opens the page `to`, which it names: a line of the contents, or `outlined`.
    fn button(
        &mut self,
        page: &str,
        at: Place,
        to: &str,
        look: &Value,
        outlined: bool,
    ) -> Result<(), String> {
        let n = self.add(
            "visual.add",
            json!({"page": page, "visual_type": "actionButton", "key": format!("to-{}", self.steps.len()), "x": at.0, "y": at.1, "width": at.2, "height": at.3}),
        );
        let visual = format!("@step:{n}");
        self.phone.put_button(&visual);
        if to.chars().count() > 22 {
            let small = json!([{"object": "text", "property": "fontSize", "value": 8.5}]);
            self.phone
                .formats
                .push(json!({"page": page, "visual": visual, "objects": small}));
        }
        let ink = json!({"color": text(look, "ink")?});
        let mut objects = vec![
            ("text", "show", json!(true)),
            ("text", "text", json!(to)),
            ("text", "fontSize", json!(if outlined { 10.0 } else { 10.5 })),
            ("text", "fontColor", ink.clone()),
            (
                "text",
                "horizontalAlignment",
                json!(if outlined { "center" } else { "left" }),
            ),
            ("icon", "show", json!(false)),
            ("outline", "show", json!(outlined)),
            ("fill", "show", json!(false)),
        ];
        if outlined {
            objects.push(("outline", "lineColor", ink));
            objects.push(("outline", "weight", json!(1)));
        }
        let objects: Vec<Value> = objects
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
        Ok(())
    }

    /// Runs the commands `steps` (`[command, params]`) on a visual, in its look.
    fn apply(&mut self, page: &str, visual: &str, steps: &Value, look: &Value) -> Result<(), String> {
        for d in steps.as_array().into_iter().flatten() {
            let Some([Value::String(command), params]) = d.as_array().map(Vec::as_slice) else {
                return Err(format!("{SOURCE}: {} is not [command, params]", short(d)));
            };
            let params = dressed(params, look)?;
            let mut q = json!({"page": page, "visual": visual});
            if let (Some(q), Value::Object(p)) = (q.as_object_mut(), self.params(command, &params)) {
                q.extend(p);
            }
            self.add(command, q);
        }
        Ok(())
    }

    /// A visual of a page in its place: its fields, its title, its look, its own commands.
    fn variant(&mut self, page: &str, key: &str, v: &Value, at: Place) -> Result<(), String> {
        let kind = text(v, "type")?;
        let look = self.look(v)?;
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
            json!({"page": page, "visual_type": kind, "key": key,
                   "x": at.0, "y": at.1, "width": at.2, "height": at.3, "fields": bound}),
        );
        let visual = format!("@step:{n}");
        self.phone
            .put(&visual, v.get("phone").and_then(Value::as_f64).unwrap_or(280.0));
        let mut frame = json!({"page": page, "visual": visual,
            "background": {"show": true, "color": text(&look, "ground")?, "transparency": 0},
            "padding": look.get("padding").unwrap_or(&json!(14))});
        frame["border"] = match look.get("edge") {
            Some(edge) => {
                json!({"show": true, "color": edge, "width": 1, "radius": look.get("radius").unwrap_or(&json!(0))})
            }
            None => json!(false),
        };
        self.add("visual.format", frame);
        let said = said(v, self.lang);
        let mut title = json!({"text": text(&said, "title")?, "show": true, "color": text(&look, "ink")?,
            "font_size": look.get("title_size").unwrap_or(&json!(13)),
            "bold": look.get("title_bold").unwrap_or(&json!(true))});
        if let Some(font) = look.get("title_font") {
            title["font_family"] = font.clone();
        }
        self.add(
            "visual.set_title",
            json!({"page": page, "visual": visual, "title": title}),
        );
        let mut small: Vec<Value> = Vec::new();
        for d in self.dress {
            if list(d, "types")?.iter().any(|t| t == kind) {
                self.apply(page, &visual, d.get("do").unwrap_or(&Value::Null), &look)?;
                small.extend(
                    d.get("phone")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .cloned(),
                );
            }
        }
        small.extend(
            v.get("phone_objects")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .cloned(),
        );
        let mut phone = json!({"page": page, "visual": visual, "title": {"font_size": PHONE_TITLE}});
        if !small.is_empty() {
            phone["objects"] = dressed(&Value::Array(small), &look)?;
        }
        self.phone.formats.push(phone);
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
        self.apply(page, &visual, v.get("do").unwrap_or(&Value::Null), &look)?;
        Ok(())
    }

    /// Ends the page: its phone layout.
    fn phone_layout(&mut self, page: &str) {
        let phone = std::mem::take(&mut self.phone);
        self.add("visual.mobile", json!({"page": page, "visuals": phone.visuals}));
        for f in phone.formats {
            self.add("visual.mobile_format", f);
        }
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

    /// The contents, a cover: its title and a visual on the left, the questions on the right and
    /// under each the visuals that answer it.
    fn cover(&mut self, first: &Value, here: &Value, pages: &[Value], page: &str) -> Result<(), String> {
        const LEFT: f64 = 340.0;
        const COLUMN: f64 = 214.0;
        const LINE: f64 = 23.0;
        let look = self.look(first)?;
        self.ground(page, &look, WIDTH)?;
        self.line(
            page,
            (MARGIN, 24.0, LEFT, 130.0),
            text(first, "title")?,
            30.0,
            true,
            &look,
        )?;
        self.line(
            page,
            (MARGIN, 166.0, LEFT - 20.0, 72.0),
            text(first, "lead")?,
            13.0,
            false,
            &look,
        )?;
        if let Some(v) = first.get("visual") {
            self.variant(page, "cover", v, (MARGIN, 262.0, LEFT, 434.0))?;
        }
        for (i, q) in list(here, "questions")?.iter().enumerate() {
            let x = MARGIN + LEFT + 32.0 + (i % 4) as f64 * COLUMN;
            let y = if i < 4 { 34.0 } else { 432.0 };
            self.line(
                page,
                (x, y, COLUMN - 12.0, 34.0),
                text(q, "name")?,
                17.0,
                true,
                &look,
            )?;
            self.line(
                page,
                (x, y + 34.0, COLUMN - 12.0, 42.0),
                text(q, "ask")?,
                10.5,
                false,
                &look,
            )?;
            let id = q.get("id");
            let mine = pages.iter().filter(|p| {
                let asked = p.get("ask").and_then(Value::as_array);
                asked.is_some_and(|a| a.iter().any(|x| Some(x) == id))
            });
            for (j, p) in mine.enumerate() {
                let at = (x, y + 82.0 + j as f64 * LINE, COLUMN - 12.0, LINE);
                self.button(page, at, text(p, "name")?, &look, false)?;
            }
            self.phone.end_pair();
        }
        self.phone_layout(page);
        Ok(())
    }

    /// The page of one visual: its name, when to use it, and its variants side by side.
    fn page(&mut self, p: &Value, contents: &str) -> Result<(), String> {
        let page = said(p.get("name").unwrap_or(&Value::Null), self.lang);
        let page = page
            .as_str()
            .ok_or_else(|| format!("{SOURCE}: a page has no name"))?;
        let look = self.look(p)?;
        let width = p.get("width").and_then(Value::as_f64).unwrap_or(WIDTH);
        self.ground(page, &look, width)?;
        let lead = said(p, self.lang);
        let wide = width - 2.0 * MARGIN - 140.0;
        self.line(page, (MARGIN, 12.0, wide, 46.0), page, 24.0, true, &look)?;
        self.line(
            page,
            (MARGIN, 56.0, wide, 28.0),
            text(&lead, "lead")?,
            12.0,
            false,
            &look,
        )?;
        self.button(
            page,
            (width - MARGIN - 116.0, 22.0, 116.0, 32.0),
            contents,
            &look,
            true,
        )?;
        let variants = list(p, "variants")?;
        let at = places(p.get("cells").unwrap_or(&Value::Null), width)?;
        if at.len() != variants.len() {
            return Err(format!(
                "{SOURCE}: {page} has {} cells for {} variants",
                at.len(),
                variants.len()
            ));
        }
        for (i, (v, at)) in variants.iter().zip(at).enumerate() {
            self.variant(page, &format!("v{}", i + 1), v, at)?;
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
        looks: object("looks")?,
        dress: list(src, "dress")?,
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
    b.cover(first, &here, pages, contents)?;
    let asks: Vec<Option<&Value>> = list(&here, "questions")?.iter().map(|q| q.get("id")).collect();
    let linked: Vec<&str> = pages
        .iter()
        .filter(|p| {
            let asked = p.get("ask").and_then(Value::as_array);
            asked.is_some_and(|a| a.iter().any(|x| asks.contains(&Some(x))))
        })
        .filter_map(|p| p.get("name").and_then(Value::as_str))
        .collect();
    if let Some(p) = names.iter().skip(1).find(|n| !linked.contains(&n.as_str())) {
        return Err(format!("{SOURCE}: no question of the contents leads to {p}"));
    }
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

    /// The variants of each page stay in it, and no two of them meet.
    #[test]
    fn variants_stand_side_by_side() {
        let src = crate::templates::read_json(&crate::root().join(SOURCE)).unwrap();
        for p in src["pages"].as_array().unwrap() {
            let width = p["width"].as_f64().unwrap_or(WIDTH);
            let c = places(&p["cells"], width).unwrap();
            for (i, a) in c.iter().enumerate() {
                assert!(
                    a.0 >= MARGIN && a.0 + a.2 <= width - MARGIN + 0.1 && a.1 + a.3 <= width * 9.0 / 16.0,
                    "{} {a:?}",
                    p["id"]
                );
                for b in &c[i + 1..] {
                    assert!(
                        a.0 + a.2 < b.0 || b.0 + b.2 < a.0 || a.1 + a.3 < b.1 || b.1 + b.3 < a.1,
                        "{}: {a:?} {b:?}",
                        p["id"]
                    );
                }
            }
        }
    }
}
