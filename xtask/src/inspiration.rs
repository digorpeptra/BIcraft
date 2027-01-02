//! `cargo xtask templates inspiration`: writes the built-in Inspiration report
//! (`crates/templates/templates/inspiration/`, docs/dev/templates.md) from `examples/inspiration.json`,
//! which says once, in English and French, what each page shows; a page or a variant added there
//! is in the report, in its contents and in both languages.
//!
//! The file holds the engine commands that build the model (`model`), the French of the data's
//! texts (`words`) and of the fields' names (`names`), the questions of the contents page
//! (`questions`) and the pages (`pages`): each with its name, when to use the visual (`lead`),
//! the questions it answers (`ask`) and its variants, a visual type with its fields and the
//! commands that format it (`do`). Its `title` tells what its data shows, `sub` when to use it; `so` is the
//! title as a condition of the model, which a test holds true, and `phone_title` a shorter one. A text in both languages is `{"en": …, "fr": …}`.
//!
//! A page is a composition: its `cells` say where each variant goes, `[x, y, width, height]` on a
//! grid of twelve by twelve, and its `look` what it stands on. A look (`looks`) is a character:
//! a ground, inks, a title's font and size, corners. `dress` gives a variant what its look asks of
//! its visual type (`do`), and the sizes that type takes on a `phone`; `$ink` is the look's `ink`.
//!
//! BIcraft's own visuals are drawn in a visual identity (docs/formats/visual-identity.md), which their
//! look or they name (`identity`): a ready one (`crates/visuals/identities/`) or one of `identities`,
//! with what a variant changes of it (`settings`); `dress` is then for the other visuals only.
//!
//! Role: create report (locale)

use std::path::Path;

use serde_json::{Map, Value, json};

/// The template's folder, and its source.
pub const ID: &str = "inspiration";
const SOURCE: &str = "examples/inspiration.json";

/// The ready identities (`crates/visuals/identities/`), by the names the source gives them.
const READY: [&str; 5] = ["press", "poster", "soft", "comic", "night"];

/// The margin of a page, what its header takes, the room between two variants, and the grid's
/// columns and rows.
const MARGIN: f64 = 24.0;
const TOP: f64 = 92.0;
const GAP: f64 = 14.0;
const GRID: f64 = 12.0;
/// The narrow column of a page whose header stands beside its variants (`side`).
const SIDE: f64 = 250.0;
/// A page's width unless its `width` says another; its height follows, 16:9.
const WIDTH: f64 = 1280.0;

/// The size of a variant's title on a phone, where a larger one would be cut.
const PHONE_TITLE: f64 = 10.5;

/// The longest title written in capitals on a phone.
const PHONE_CAPITALS: usize = 26;

/// The height of a text box that holds `lines` lines of `size` points in the font `look` gives the titles,
/// without a scroll bar in Power BI Desktop (`report.render` notes one that is too low, G1493).
fn high(lines: f64, size: f64, look: &Value) -> f64 {
    let font = look.get("title_font").and_then(Value::as_str).unwrap_or("");
    // (the renderer's `text_lines.rs`, which a test asks of the pages: a font that is not Segoe UI's may have taller lines)
    let first = font.split(',').next().unwrap_or("").trim_matches('\'');
    let share =
        if matches!(first, "" | "Georgia" | "Helvetica Neue" | "Arial") || first.starts_with("Segoe UI") {
            1.34
        } else {
            1.42
        };
    let line = share * size * 4.0 / 3.0;
    (lines * line + 6.0).ceil()
}

/// A place on a page: `(x, y, width, height)`.
type Place = (f64, f64, f64, f64);

/// How a page's header stands: over the variants, or in a column on their left.
#[derive(Clone, Copy)]
struct Head {
    /// The size of the page's name, in points.
    size: f64,
    side: bool,
}

impl Head {
    fn of(page: &Value) -> Head {
        Head {
            size: page.get("head").and_then(Value::as_f64).unwrap_or(24.0),
            side: page.get("side") == Some(&Value::Bool(true)),
        }
    }

    /// The left and the top edge of the variants.
    fn corner(self) -> (f64, f64) {
        if self.side {
            (MARGIN + SIDE, MARGIN)
        } else {
            (MARGIN, TOP + (self.size - 24.0) * 1.5)
        }
    }
}

/// Where `cells` of the grid are on a page `width` wide under (or beside) its header.
fn places(cells: &Value, width: f64, head: Head) -> Result<Vec<Place>, String> {
    let wrong = || {
        format!(
            "{SOURCE}: {} is not a list of [x, y, width, height]",
            short(cells)
        )
    };
    let step = |all: f64| (all + GAP) / GRID;
    let (left, top) = head.corner();
    let (dx, dy) = (
        step(width - left - MARGIN),
        step(width * 9.0 / 16.0 - top - MARGIN),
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
            round(left + x * dx),
            round(top + y * dy),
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

/// `over` put on `base`, section by section.
fn laid_over(base: &Value, over: &Value) -> Value {
    let mut out = base.as_object().cloned().unwrap_or_default();
    for (section, keys) in over.as_object().into_iter().flatten() {
        let mut set = out
            .get(section)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        set.extend(keys.as_object().cloned().unwrap_or_default());
        out.insert(section.clone(), Value::Object(set));
    }
    Value::Object(out)
}

/// How a button that opens a page looks.
enum Press<'a> {
    /// A page of the contents, under the drawing of its question and in its colours.
    Chip(&'a Value),
    /// The way back, outlined.
    Outlined,
    /// A tile in the colours of the page it opens.
    Tile(&'a Value),
}

/// The batch being written, in one language.
struct Batch<'a> {
    lang: &'a str,
    /// The data's texts in this language (empty in English).
    words: Map<String, Value>,
    names: &'a Map<String, Value>,
    looks: &'a Map<String, Value>,
    dress: &'a Vec<Value>,
    /// The identities by name: their settings.
    identities: &'a Map<String, Value>,
    /// The images of `examples/patterns/`, by name.
    patterns: &'a Map<String, Value>,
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

/// `bytes` in base64.
fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (0..3).fold(0usize, |n, i| {
            n << 8 | usize::from(c.get(i).copied().unwrap_or(0))
        });
        for i in 0..4 {
            let letter = LETTERS.get(n >> (18 - 6 * i) & 63).copied().unwrap_or(b'=');
            out.push(char::from(if i > c.len() { b'=' } else { letter }));
        }
    }
    out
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

    /// The images of its own the settings of an identity name, as `identity.apply` takes them.
    fn images_of(&self, settings: &Value) -> Vec<Value> {
        let names = ["image1", "image2", "image3", "image4"]
            .iter()
            .filter_map(|k| settings.get("fills")?.get(k)?.as_str())
            .chain(settings.get("ground").and_then(|g| g.get("image")?.as_str()));
        names
            .filter_map(|n| {
                let svg = self.patterns.get(n)?.as_str()?;
                Some(json!({"name": n, "data": base64(svg.as_bytes())}))
            })
            .collect()
    }

    /// The identity a visual of type `kind` is drawn in: its name when it is a ready one as it is, and its
    /// settings. None for a visual that is not BIcraft's, or without one.
    fn identity(
        &self,
        kind: &str,
        v: &Value,
        look: &Value,
    ) -> Result<Option<(Option<String>, Value)>, String> {
        let named = v.get("identity").or_else(|| look.get("identity"));
        let Some(name) = named
            .and_then(Value::as_str)
            .filter(|_| kind.starts_with("bicraft"))
        else {
            return Ok(None);
        };
        let known = self.identities.get(name);
        let known = known.ok_or_else(|| format!("{SOURCE}: no identity `{name}`"))?;
        let ready = known.get("ready").and_then(Value::as_str).map(str::to_string);
        let own = v.get("settings");
        let mut settings = known.get("settings").unwrap_or(known).clone();
        if let Some(own) = own {
            settings = laid_over(&settings, own);
        }
        let settings = dressed(&settings, look)?;
        Ok(Some((ready.filter(|_| own.is_none()), settings)))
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
        // as many lines as the phone, narrower than the page, asks for
        let letter = if title { 0.82 } else { 0.72 };
        let room = Phone::WIDTH - 2.0 * Phone::INSET;
        // (and smaller there when one word is wider than the phone)
        let longest = words.split_whitespace().map(|w| w.chars().count()).max();
        let widest = longest.unwrap_or(0) as f64 * (letter + 0.1);
        let page_size = size;
        let size = if size * widest > room {
            (room / widest * 2.0).floor() / 2.0
        } else {
            size
        };
        let letter = size * letter;
        let (mut lines, mut filled) = (1.0, 0.0);
        for w in words.split_whitespace() {
            let wide = w.chars().count() as f64 * letter;
            if filled > 0.0 && filled + letter + wide > room {
                lines += 1.0;
                filled = wide;
            } else {
                filled += wide + if filled > 0.0 { letter } else { 0.0 };
            }
        }
        self.phone
            .put_text(&visual, (size * 1.8 * lines + 10.0).max(high(lines, size, look)));
        self.add(
            "textbox.set",
            json!({"page": page, "visual": visual, "paragraphs": [{"runs": [run]}]}),
        );
        if size < page_size {
            run["font_size"] = json!(size);
            self.phone
                .formats
                .push(json!({"page": page, "visual": visual, "paragraphs": [{"runs": [run]}]}));
        }
        self.add(
            "visual.format",
            json!({"page": page, "visual": visual, "background": false, "border": false, "padding": 0}),
        );
        Ok(())
    }

    /// A button that opens the page `to`, which it names.
    fn button(
        &mut self,
        page: &str,
        at: Place,
        to: &str,
        look: &Value,
        press: Press<'_>,
    ) -> Result<(), String> {
        let chip = matches!(press, Press::Chip(_));
        let (look, outlined, filled) = match press {
            Press::Chip(own) => (own, false, true),
            Press::Outlined => (look, true, false),
            Press::Tile(own) => (own, true, true),
        };
        let n = self.add(
            "visual.add",
            json!({"page": page, "visual_type": "actionButton", "key": format!("to-{}", self.steps.len()), "x": at.0, "y": at.1, "width": at.2, "height": at.3}),
        );
        let visual = format!("@step:{n}");
        self.phone.put_button(&visual);
        let tile = filled && !chip;
        let long = to.chars().count() > if tile { 9 } else { 22 };
        if long {
            let size = if tile { 11.5 } else { 8.5 };
            let small = json!([{"object": "text", "property": "fontSize", "value": size}]);
            self.phone
                .formats
                .push(json!({"page": page, "visual": visual, "objects": small}));
        }
        let ink = json!({"color": text(look, "ink")?});
        let mut objects = vec![
            ("text", "show", json!(true)),
            ("text", "text", json!(to)),
            // (in the widest fonts of the looks, a long name has its room too)
            (
                "text",
                "fontSize",
                json!(if tile && long {
                    12.5
                } else if tile {
                    15.0
                } else {
                    10.0
                }),
            ),
            ("text", "fontColor", ink.clone()),
            ("text", "horizontalAlignment", json!("center")),
            ("icon", "show", json!(false)),
            ("outline", "show", json!(outlined)),
            ("fill", "show", json!(filled)),
        ];
        if filled {
            let own = if chip { "chip" } else { "ground" };
            objects.push(("fill", "fillColor", json!({"color": text(look, own)?})));
            objects.push(("fill", "transparency", json!(0)));
        }
        if tile {
            objects.push(("text", "bold", json!(true)));
            if let Some(font) = look.get("title_font") {
                objects.push(("text", "fontFamily", font.clone()));
            }
        }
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
        let identity = self.identity(kind, v, &look)?;
        let mut frame = json!({"page": page, "visual": visual,
            "background": {"show": true, "color": text(&look, "ground")?, "transparency": 0},
            "padding": look.get("padding").unwrap_or(&json!(14))});
        frame["border"] = match look.get("edge") {
            Some(edge) => {
                json!({"show": true, "color": edge, "width": look.get("edge_width").unwrap_or(&json!(1)), "radius": look.get("radius").unwrap_or(&json!(0))})
            }
            None => json!(false),
        };
        if let Some((_, settings)) = &identity {
            // the visual draws its ground, its margin and, with corners or a shadow, its own card
            let of = |k: &str| settings.get("ground").and_then(|g| g.get(k));
            let card = of("corner").and_then(Value::as_f64).unwrap_or(0.0) > 0.0
                || of("shadow").and_then(Value::as_str).unwrap_or("none") != "none";
            frame["padding"] = json!(0);
            frame["border"] = json!(false);
            if card {
                frame["background"] = json!(false);
            } else if let Some(color) = of("color") {
                frame["background"]["color"] = color.clone();
            }
        }
        self.add("visual.format", frame);
        let said = said(v, self.lang);
        let words = text(&said, "title")?;
        let mut title = json!({"text": words, "show": true, "color": text(&look, "ink")?,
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
        // when to use the variant, small under what it says
        // a shorter title for a phone, where a long one would be cut
        let brief = said.get("phone_title").and_then(Value::as_str);
        let use_for = said.get("sub").and_then(Value::as_str);
        if let Some((name, settings)) = &identity {
            let mut p = json!({"page": page, "visual": visual});
            match name {
                Some(name) => p["name"] = json!(name),
                None => p["settings"] = settings.clone(),
            }
            let images = self.images_of(settings);
            if !images.is_empty() {
                p["image_data"] = Value::Array(images);
            }
            self.add("identity.apply", p);
            if let Some(words) = use_for {
                let under = |s: &str| json!({"object": "idTitle", "property": "subtitle", "value": s});
                self.add(
                    "visual.format",
                    json!({"page": page, "visual": visual, "objects": [under(words)]}),
                );
                small.push(under(""));
            }
            // on a phone: a poster's sizes would leave no room for the drawing
            for (section, most) in [("title", 17.0), ("values", 14.0), ("names", 13.0)] {
                let size = settings.get(section).and_then(|s| s.get("size"));
                if size.and_then(Value::as_f64).is_some_and(|n| n > most) {
                    let mut object = format!("id{section}");
                    if let Some(c) = object.get_mut(2..3) {
                        c.make_ascii_uppercase();
                    }
                    small.push(json!({"object": object, "property": "size", "value": most}));
                }
            }
            // a title as small as that is no poster's: its letters stand at their own distance, and
            // it has capitals only where they leave it whole
            let title = |k: &str| settings.get("title").and_then(|t| t.get(k));
            if title("spacing").and_then(Value::as_f64).is_some_and(|n| n != 0.0) {
                small.push(json!({"object": "idTitle", "property": "spacing", "value": 0}));
            }
            if title("capitals") == Some(&json!(true))
                && brief.unwrap_or(words).chars().count() > PHONE_CAPITALS
            {
                small.push(json!({"object": "idTitle", "property": "capitals", "value": false}));
            }
            if let Some(brief) = brief {
                small.push(json!({"object": "idTitle", "property": "text", "value": brief}));
            }
        }
        if let (None, Some(words)) = (&identity, use_for) {
            let under = json!({"text": words, "show": true, "font_size": 9, "color": text(&look, "muted")?});
            self.add(
                "visual.format",
                json!({"page": page, "visual": visual, "subtitle": under}),
            );
            small.push(json!({"object": "subTitle", "property": "show", "value": false}));
        }
        for d in self.dress {
            if identity.is_none() && list(d, "types")?.iter().any(|t| t == kind) {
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
        if let (None, Some(brief)) = (&identity, brief) {
            phone["title"]["text"] = json!(brief);
        }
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

    /// The contents, a cover: under its title a panel for each question, a real drawing in a look of
    /// its own with the pages that answer it below, then the styles, each a tile in its own.
    fn cover(&mut self, first: &Value, here: &Value, pages: &[Value], page: &str) -> Result<(), String> {
        const TOP: f64 = 100.0;
        const GAP: f64 = 14.0;
        const PANEL: (f64, f64) = ((WIDTH - 2.0 * MARGIN - 3.0 * GAP) / 4.0, 262.0);
        const DRAWING: f64 = 172.0;
        const STYLES: f64 = TOP + 2.0 * (PANEL.1 + GAP);
        let look = self.look(first)?;
        self.ground(page, &look, WIDTH)?;
        let title = text(first, "title")?;
        self.line(page, (MARGIN, 10.0, 800.0, 84.0), title, 38.0, true, &look)?;
        let lead = text(first, "lead")?;
        self.line(page, (856.0, 32.0, 400.0, 52.0), lead, 12.0, false, &look)?;
        let questions = list(here, "questions")?;
        // a page is under the first question it answers
        let first_ask = |p: &Value| p.pointer("/ask/0").cloned();
        let plain = questions.iter().filter(|q| q.get("visual").is_some());
        for (i, q) in plain.enumerate() {
            let x = MARGIN + (i % 4) as f64 * (PANEL.0 + GAP);
            let y = TOP + (i / 4) as f64 * (PANEL.1 + GAP);
            let v = q.get("visual").unwrap_or(&Value::Null);
            let own = self.look(v)?;
            let id = text(q, "id")?;
            self.variant(page, id, v, (round(x), y, round(PANEL.0), DRAWING))?;
            let names: Vec<&str> = pages
                .iter()
                .filter(|p| first_ask(p).as_ref() == q.get("id"))
                .map(|p| text(p, "name"))
                .collect::<Result<_, _>>()?;
            let rows = chips(&names);
            const ROOM: f64 = 4.0;
            let high = (PANEL.1 - DRAWING - ROOM * rows.len() as f64) / rows.len().max(1) as f64;
            for (r, row) in rows.iter().enumerate() {
                let wide = (PANEL.0 + ROOM) / row.len().max(1) as f64;
                let top = y + DRAWING + ROOM + r as f64 * (high + ROOM);
                for (c, name) in row.iter().enumerate() {
                    let at = (
                        round(x + c as f64 * wide),
                        round(top),
                        round(wide - ROOM),
                        round(high),
                    );
                    self.button(page, at, name, &look, Press::Chip(&own))?;
                }
            }
            self.phone.end_pair();
        }
        for q in questions.iter().filter(|q| q.get("tiles") == Some(&json!(true))) {
            const LEFT: f64 = 226.0;
            const TILE: f64 = (WIDTH - 2.0 * MARGIN - LEFT + GAP) / 6.0;
            let name = (
                MARGIN,
                STYLES + 28.0 - high(1.0, 15.0, &look),
                LEFT,
                high(1.0, 15.0, &look),
            );
            self.line(page, name, text(q, "name")?, 15.0, true, &look)?;
            let ask = (MARGIN, STYLES + 25.0, LEFT, 24.0);
            self.line(page, ask, text(q, "ask")?, 9.5, false, &look)?;
            let mine = pages.iter().filter(|p| first_ask(p).as_ref() == q.get("id"));
            for (j, p) in mine.enumerate() {
                let x = MARGIN + LEFT + j as f64 * TILE;
                let at = (round(x), STYLES, round(TILE - GAP), 46.0);
                let own = self.look(p.get("tile").unwrap_or(p))?;
                self.button(page, at, text(p, "name")?, &look, Press::Tile(&own))?;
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
        let head = Head::of(p);
        let (left, top) = head.corner();
        let (name, says, back) = if head.side {
            let wide = SIDE - 16.0;
            let lines = f64::from(p.get("lines").and_then(Value::as_u64).unwrap_or(1).min(4) as u32);
            let tall = (lines * head.size * 1.75 + 10.0).max(high(lines, head.size, &look));
            (
                (MARGIN, 18.0, wide, tall),
                (MARGIN, 26.0 + tall, wide, 84.0),
                (MARGIN, width * 9.0 / 16.0 - MARGIN - 32.0, 116.0, 32.0),
            )
        } else {
            let wide = width - left - MARGIN - 140.0;
            // (up to the edge of the page for a font of tall lines)
            let tall = (top - 46.0).max(high(1.0, head.size, &look)).min(top - 34.0);
            (
                (left, top - 34.0 - tall, wide, tall),
                (left, top - 36.0, wide, 28.0),
                (width - MARGIN - 116.0, 22.0, 116.0, 32.0),
            )
        };
        self.line(page, name, page, head.size, true, &look)?;
        self.line(
            page,
            says,
            text(&lead, "lead")?,
            if head.side { 13.0 } else { 12.0 },
            false,
            &look,
        )?;
        if !head.side {
            self.button(page, back, contents, &look, Press::Outlined)?;
        }
        let variants = list(p, "variants")?;
        let at = places(p.get("cells").unwrap_or(&Value::Null), width, head)?;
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
        if head.side {
            // at the foot of its column, so the last that the keyboard meets
            self.button(page, back, contents, &look, Press::Outlined)?;
            self.phone.end_pair();
        }
        self.phone_layout(page);
        Ok(())
    }
}

/// The names of a panel's pages in rows: two short ones side by side, a long one alone.
fn chips<'a>(names: &[&'a str]) -> Vec<Vec<&'a str>> {
    let (short, long): (Vec<&str>, Vec<&str>) = names.iter().partition(|n| n.chars().count() <= 18);
    let pairs = short.chunks(2).map(<[&str]>::to_vec);
    pairs.chain(long.into_iter().map(|n| vec![n])).collect()
}

/// The batch in `lang` with its model and an empty report, before any page.
fn started<'a>(src: &'a Value, lang: &'a str) -> Result<Batch<'a>, String> {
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
        identities: object("identities")?,
        patterns: object("patterns")?,
        steps: Vec::new(),
        phone: Phone::default(),
    };
    b.model(src)?;
    b.add("report.new", json!({"base_theme": "none"}));
    b.add("theme.set", json!({"builtin": "bicraft"}));
    Ok(b)
}

/// The commands that make a report, and its pages to draw, each with the picture it becomes.
pub type Pictures = (Vec<Value>, Vec<(String, String)>);

/// The pictures of docs/visuals.md: the batch of their pages, and each picture's name with its page. The first
/// is the cover, a few variants of several pages together (`pictures`); then each of BIcraft's visuals has
/// its first variant in large (`BIcraft-Ring`) and the others in a strip (`BIcraft-Ring-more`).
pub fn pictures(src: &Value) -> Result<Pictures, String> {
    const WIDE: f64 = 960.0;
    // the large ones have one size
    const TALL: f64 = 540.0;
    const AROUND: f64 = 16.0;
    let mut b = started(src, "en")?;
    let mut made: Vec<(String, String)> = Vec::new();
    let pages = list(src, "pages")?;
    let mut picture = |name: &str, look: &Value, size: (f64, f64), of: &[(&Value, Place)]| {
        b.add("page.add", json!({"display_name": name, "key": name}));
        let ground = text(look, "ground")?;
        b.add(
            "page.format",
            json!({"page": name, "background_color": ground, "background_transparency": 0,
                   "wallpaper_color": ground, "wallpaper_transparency": 0,
                   "size": "custom", "width": size.0, "height": size.1}),
        );
        for (i, (v, at)) in of.iter().enumerate() {
            b.variant(name, &format!("v{i}"), v, *at)?;
        }
        made.push((name.to_string(), name.to_string()));
        Ok::<(), String>(())
    };
    let cover = src.get("pictures").unwrap_or(&Value::Null);
    let find = |id: &str| {
        pages
            .iter()
            .find(|p| p.get("id").and_then(Value::as_str) == Some(id))
    };
    let mut shown = Vec::new();
    for x in list(cover, "cover")? {
        let id = text(x, "page")?;
        let nth = x.get("variant").and_then(Value::as_u64).unwrap_or(0) as usize;
        let v = find(id).and_then(|p| p.get("variants")?.get(nth));
        let v = v.ok_or_else(|| format!("{SOURCE}: the cover shows no variant {nth} of `{id}`"))?;
        let at: Vec<f64> = list(x, "at")?.iter().filter_map(Value::as_f64).collect();
        let [x, y, w, h] = at[..] else {
            return Err(format!("{SOURCE}: a place of the cover is [x, y, width, height]"));
        };
        shown.push((v, (x, y, w, h)));
    }
    let number = |k: &str| cover.get(k).and_then(Value::as_f64);
    let size = (
        number("width").unwrap_or(WIDTH),
        number("height").unwrap_or(720.0),
    );
    picture("BIcraft-visuals", cover, size, &shown)?;
    for p in pages {
        let Some(file) = p.get("file").and_then(Value::as_str) else {
            continue;
        };
        let look = p.get("with").unwrap_or(&Value::Null);
        let variants = list(p, "variants")?;
        if let Some(v) = variants.first() {
            let at = (AROUND, AROUND, WIDE - 2.0 * AROUND, TALL - 2.0 * AROUND);
            picture(&format!("BIcraft-{file}"), look, (WIDE, TALL), &[(v, at)])?;
        }
        let others = variants.get(1..).unwrap_or_default();
        let strip = p.get("strip").and_then(Value::as_f64).unwrap_or(270.0);
        let abreast = p.get("abreast").and_then(Value::as_u64).unwrap_or(2).clamp(1, 4) as usize;
        let rows = others.len().div_ceil(abreast).max(1);
        let high = (strip - 2.0 * AROUND + GAP) / rows as f64;
        // the last row's faces share its width
        let of: Vec<(&Value, Place)> = others
            .chunks(abreast)
            .enumerate()
            .flat_map(|(r, row)| {
                let step = (WIDE - 2.0 * AROUND + GAP) / row.len() as f64;
                row.iter().enumerate().map(move |(i, v)| {
                    let x = AROUND + i as f64 * step;
                    let y = AROUND + r as f64 * high;
                    (v, (round(x), round(y), round(step - GAP), round(high - GAP)))
                })
            })
            .collect();
        picture(&format!("BIcraft-{file}-more"), look, (WIDE, strip), &of)?;
    }
    b.add("page.remove", json!({"page": "Page 1"}));
    Ok((b.steps, made))
}

/// The batch of the report in `lang` (`en` or `fr`), and its pages' names.
pub fn batch(src: &Value, lang: &str) -> Result<(Vec<Value>, Vec<String>), String> {
    let mut b = started(src, lang)?;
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

/// The source, with the ready identities among its own.
pub fn source(root: &Path) -> Result<Value, String> {
    let mut src = super::templates::read_json(&root.join(SOURCE))?;
    let mut patterns = Map::new();
    for id in ["terrazzo", "sprig", "azulejo"] {
        let file = root.join(format!("examples/patterns/{id}.svg"));
        let svg = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        patterns.insert(id.into(), json!(svg));
    }
    if let Some(o) = src.as_object_mut() {
        o.insert("patterns".into(), Value::Object(patterns));
    }
    let own = src.get_mut("identities").and_then(Value::as_object_mut);
    let own = own.ok_or_else(|| format!("{SOURCE}: no object `identities`"))?;
    for id in READY {
        let file = root.join(format!("crates/visuals/identities/{id}.json"));
        let mut ready = super::templates::read_json(&file)?;
        ready["ready"] = ready.get("name").cloned().unwrap_or(json!(id));
        own.insert(id.into(), ready);
    }
    Ok(src)
}

/// The report's files, by name.
pub fn files(root: &Path) -> Result<Vec<(String, String)>, String> {
    let src = source(root)?;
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
            let c = places(&p["cells"], width, Head::of(p)).unwrap();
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
