//! BIcraft's visual runtime (ROADMAP M12.2, docs/dev/community-visuals.md "Runtime"): one TypeScript
//! library, written by us from Microsoft Learn's custom visual pages and the MIT
//! `powerbi-visuals-api` 5.3.0 types, that BIcraft's own custom visuals import with relative
//! imports (`./runtime/…`) and `bicraft_tsbuild` bundles into each of them: tooltips through
//! `host.tooltipService`, selection and cross-filtering through the selection manager, the
//! context menu, the landing page, keyboard focus, high contrast, value formatting with the data
//! view's format strings, the words of seven languages (`bicraft_render::visual_words`) and a format
//! pane model builder. The capabilities those
//! need are merged by [`with_capabilities`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

use bicraft_render::visual_words;
use bicraft_scan::pool::Once as _;
use serde_json::{Value, json};

/// The folder the runtime takes in a visual's sources.
pub const FOLDER: &str = "src/runtime";

/// The runtime's modules: their name in [`FOLDER`] and their text.
pub(crate) const FILES: &[(&str, &str)] = &[
    ("contrast.ts", include_str!("visual_runtime/contrast.ts")),
    ("cuts.ts", include_str!("visual_runtime/cuts.ts")),
    ("data.ts", include_str!("visual_runtime/data.ts")),
    ("direction.ts", include_str!("visual_runtime/direction.ts")),
    ("clear.ts", include_str!("visual_runtime/clear.ts")),
    ("fills.ts", include_str!("visual_runtime/fills.ts")),
    ("format.ts", include_str!("visual_runtime/format.ts")),
    ("formatting.ts", include_str!("visual_runtime/formatting.ts")),
    ("frame.ts", include_str!("visual_runtime/frame.ts")),
    ("icon_list.ts", include_str!("visual_runtime/icon_list.ts")),
    ("identity.ts", include_str!("visual_runtime/identity.ts")),
    ("index.ts", include_str!("visual_runtime/index.ts")),
    ("interactions.ts", include_str!("visual_runtime/interactions.ts")),
    ("keys.ts", include_str!("visual_runtime/keys.ts")),
    ("landing.ts", include_str!("visual_runtime/landing.ts")),
    ("legend.ts", include_str!("visual_runtime/legend.ts")),
    ("marks.ts", include_str!("visual_runtime/marks.ts")),
    ("motifs.ts", include_str!("visual_runtime/motifs.ts")),
    ("named.ts", include_str!("visual_runtime/named.ts")),
    ("near.ts", include_str!("visual_runtime/near.ts")),
    ("paint.ts", include_str!("visual_runtime/paint.ts")),
    ("pictures.ts", include_str!("visual_runtime/pictures.ts")),
    ("readable.ts", include_str!("visual_runtime/readable.ts")),
    ("selection.ts", include_str!("visual_runtime/selection.ts")),
    ("room.ts", include_str!("visual_runtime/room.ts")),
    ("sheet.ts", include_str!("visual_runtime/sheet.ts")),
    ("side_legend.ts", include_str!("visual_runtime/side_legend.ts")),
    ("strings.ts", include_str!("visual_runtime/strings.ts")),
    ("style.ts", include_str!("visual_runtime/style.ts")),
    ("textsettings.ts", include_str!("visual_runtime/textsettings.ts")),
    ("tooltips.ts", include_str!("visual_runtime/tooltips.ts")),
    ("unchanged.ts", include_str!("visual_runtime/unchanged.ts")),
    ("value_icons.ts", include_str!("visual_runtime/value_icons.ts")),
    ("zones.ts", include_str!("visual_runtime/zones.ts")),
];

/// The scroll of the items without room, a module only the visuals that have it take.
const SCROLL_TS: &str = include_str!("visual_runtime/scroll.ts");

/// Adds the scroll's module to a visual's sources; before [`add_sources`], which reads its phrases.
pub(crate) fn add_scroll(sources: &mut BTreeMap<String, String>) {
    sources.insert(format!("{FOLDER}/scroll.ts"), SCROLL_TS.to_string());
}

/// The runtime's CSS (landing page, messages, focus ring), appended to a visual's own.
pub(crate) const CSS: &str = include_str!("visual_runtime/runtime.css");

/// Adds the runtime's modules to a visual's sources, under [`FOLDER`], with the catalogue of the
/// phrases they and the visual's own modules (already in `sources`) write.
pub(crate) fn add_sources(sources: &mut BTreeMap<String, String>, kind: &str) {
    for (name, text) in FILES {
        sources.insert(format!("{FOLDER}/{name}"), (*text).to_string());
    }
    sources.insert(
        format!("{FOLDER}/identity_keys.ts"),
        crate::identity::keys_ts(kind),
    );
    let catalog = catalog_ts(sources);
    sources.insert(format!("{FOLDER}/catalog.ts"), catalog);
}

/// The runtime's `catalog.ts`: the culture of each language (`strings.ts` `Culture`, from
/// `bicraft-locale`) and its phrases by their English, those `sources` hold as a text. What
/// `spec.ts` says of a broken spec (`fault("…"`) goes to the visual that shows it alone: the others
/// take that module for its numbers and dates.
fn catalog_ts(sources: &BTreeMap<String, String>) -> String {
    static TEXTS: OnceLock<BTreeSet<String>> = OnceLock::new();
    /// What the runtime's own modules write, the same in every visual.
    static SHARED: OnceLock<Written<'static>> = OnceLock::new();
    let faults = sources.values().any(|s| s.contains("faultText("));
    let literal = |k: &str| json!(k).to_string();
    let texts = TEXTS.once(|| {
        visual_words::languages()
            .filter_map(|(lang, _)| visual_words::phrases(lang))
            .flat_map(BTreeMap::keys)
            .map(|k| literal(k))
            .collect()
    });
    let shared = SHARED.once(|| written(FILES.iter().map(|(_, text)| *text), texts));
    let is_shared = |path: &str| {
        path.strip_prefix(FOLDER)
            .and_then(|p| p.strip_prefix('/'))
            .is_some_and(|name| FILES.iter().any(|(n, _)| *n == name))
    };
    let own = sources.iter().filter(|(path, _)| !is_shared(path));
    let own = written(own.map(|(_, text)| text.as_str()), texts);
    let written = |text: &str| [shared, &own].iter().any(|w| w.has(text, faults));
    let mut cultures = serde_json::Map::new();
    let mut words = serde_json::Map::new();
    for (lang, _) in visual_words::languages() {
        cultures.insert(lang.into(), culture_json(lang));
        let used: serde_json::Map<String, Value> = visual_words::phrases(lang)
            .into_iter()
            .flatten()
            .filter(|(k, _)| written(literal(k).as_str()))
            .map(|(k, v)| (k.clone(), json!(v)))
            .collect();
        if !used.is_empty() {
            words.insert(lang.into(), Value::Object(used));
        }
    }
    // a region's culture: what differs from its language's
    let mut regions = serde_json::Map::new();
    for (lang, culture) in visual_words::regions() {
        let base = culture_json(lang);
        let Value::Object(mut own) = culture_json(visual_words::lang_of(culture)) else {
            continue;
        };
        own.retain(|k, v| base.get(k) != Some(v));
        regions.insert(culture.to_ascii_lowercase(), Value::Object(own));
    }
    let pretty = |v: serde_json::Map<String, Value>| format!("{:#}", Value::Object(v));
    format!(
        "// BIcraft's visual runtime: the languages' cultures and the phrases this visual writes, by their\n\
         // English text. Written by BIcraft from crates/render/src/visual_words/ and crates/locale.\n\
         \"use strict\";\n\n\
         export const CULTURES: {{ [lang: string]: any }} = {};\n\n\
         export const REGIONS: {{ [tag: string]: any }} = {};\n\n\
         export const WORDS: {{ [lang: string]: {{ [phrase: string]: string }} }} = {};\n",
        pretty(cultures),
        pretty(regions),
        pretty(words)
    )
}

/// The phrases some sources write.
#[derive(Default)]
struct Written<'t> {
    /// More often than as what a `fault(` says.
    said: HashSet<&'t str>,
    /// Only as that.
    faults: HashSet<&'t str>,
}

impl Written<'_> {
    /// Whether `text` is one of them; what a `fault(` says only with `faults`.
    fn has(&self, text: &str, faults: bool) -> bool {
        self.said.contains(text) || (faults && self.faults.contains(text))
    }
}

/// Those of `texts` (string literals, their quotes included) that one of `sources` holds. Each source is read once:
/// a literal starts and ends with a quote, so only the stretches from a quote to one of the next can be one.
fn written<'s, 't>(sources: impl Iterator<Item = &'s str>, texts: &'t BTreeSet<String>) -> Written<'t> {
    let quotes_in = |t: &str| t.matches('"').count();
    let most = texts.iter().map(|t| quotes_in(t)).max().unwrap_or(0);
    let mut found = Written::default();
    for s in sources {
        let quotes: Vec<usize> = s.match_indices('"').map(|(at, _)| at).collect();
        // of each text: how often it is written, how often after `fault(`, where the last one ends
        let mut seen: HashMap<&'t str, (usize, usize, usize)> = HashMap::new();
        for (n, &from) in quotes.iter().enumerate() {
            for &to in quotes
                .iter()
                .skip(n.saturating_add(1))
                .take(most.saturating_sub(1))
            {
                let Some(text) = s.get(from..=to).and_then(|t| texts.get(t)) else {
                    continue;
                };
                let (times, of_faults, end) = seen.entry(text.as_str()).or_default();
                if from < *end {
                    continue;
                }
                *times = times.saturating_add(1);
                if s.get(..from).is_some_and(|before| before.ends_with("fault(")) {
                    *of_faults = of_faults.saturating_add(1);
                }
                *end = to.saturating_add(1);
            }
        }
        for (text, (times, of_faults, _)) in seen {
            let kind = if times > of_faults {
                &mut found.said
            } else {
                &mut found.faults
            };
            kind.insert(text);
        }
    }
    found
}

/// The culture of language `lang` as `strings.ts` `Culture`: the display data of the renderer's
/// labels, the patterns and names of DAX `FORMAT`.
fn culture_json(lang: &str) -> Value {
    let c = visual_words::culture_of(lang);
    let names = |n: &bicraft_locale::datefmt::Names<'_>| json!({"months": n.months, "monthsAbbr": n.months_abbr, "days": n.days, "daysAbbr": n.days_abbr});
    let (month_year, month_day) = visual_words::month_patterns(lang);
    // `FORMAT` writes English names for the tokens of a custom format in ja and zh
    let tokens = if c.vb.english_names {
        bicraft_locale::Locale::en_us().vb_names()
    } else {
        c.vb_names()
    };
    json!({
        "group": c.display.group,
        "decimal": c.display.decimal,
        "percent": c.display.percent.suffix,
        "minGrouping": c.display.min_grouping,
        "units": c.display.units,
        "names": names(&c.vb_names()),
        "tokens": names(&tokens),
        "shortMonths": visual_words::month_names(lang),
        "shortDays": c.days_abbr,
        "monthYear": month_year,
        "monthDay": month_day,
        "am": c.am,
        "pm": c.pm,
        "dateSep": c.date_separator,
        "timeSep": c.time_separator,
        "shortDate": c.short_date,
        "longDate": c.long_date,
        "longTime": c.long_time,
        "mediumDate": c.vb.medium_date,
        "mediumTime": c.vb.medium_time,
        "firstDay": c.vb.first_day,
        "firstWeek": c.vb.first_week,
        "currency": {
            "positive": [c.currency.positive.prefix, c.currency.positive.suffix],
            "negative": [c.currency.negative.prefix, c.currency.negative.suffix],
            "digits": c.currency.digits,
            "decimal": c.currency.decimal,
        },
        "words": c.vb.words,
    })
}

/// What a visual uses of the runtime, for its capabilities.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Uses {
    /// The visual reads `highlights` (another visual's selection highlights its points instead
    /// of filtering them).
    pub highlight: bool,
}

/// `caps` (a visual's `capabilities.json`) with what the runtime needs: `privileges: []` (no
/// web access or downloads), the default and canvas tooltips, `supportsLandingPage` and
/// `supportsEmptyDataView` (the landing page), `supportsKeyboardFocus`, and `supportsHighlight`
/// when the visual uses highlights; for a visual that takes measures, the property through which
/// Power BI gives each value its own format string when its measure's is dynamic
/// (`general.formatString`: "Custom visual dynamic format API", on Microsoft Learn;
/// `runtime/data.ts` `ownFormat`). Keys the visual already sets are kept.
pub(crate) fn with_capabilities(mut caps: Value, uses: Uses) -> Value {
    // the Tooltips well belongs to the default tooltip: the host shows it for that choice, and a
    // page to pick for a report page (Microsoft Learn, "Add tooltips to Power BI custom visuals")
    let mut tooltips = json!({"supportedTypes": {"default": true, "canvas": true}});
    let well = |r: &Value| r.get("name").and_then(Value::as_str) == Some("tooltips");
    let roles = caps.get("dataRoles").and_then(Value::as_array);
    if roles.is_some_and(|l| l.iter().any(well)) {
        tooltips["roles"] = json!(["tooltips"]);
    }
    if let Value::Object(o) = &mut caps {
        let mut add = |k: &str, v: Value| {
            o.entry(k.to_string()).or_insert(v);
        };
        add("privileges", json!([]));
        add("tooltips", tooltips);
        add("supportsLandingPage", json!(true));
        add("supportsEmptyDataView", json!(true));
        add("supportsKeyboardFocus", json!(true));
        if uses.highlight {
            add("supportsHighlight", json!(true));
        }
        let measures = o
            .get("dataRoles")
            .and_then(Value::as_array)
            .is_some_and(|l| l.iter().any(|r| r.get("kind").is_some_and(|k| k != "Grouping")));
        if measures {
            let objects = o.entry("objects").or_insert_with(|| json!({}));
            let general = objects.as_object_mut().map(|m| {
                m.entry("general")
                    .or_insert_with(|| json!({"displayName": "General", "properties": {}}))
            });
            if let Some(p) = general.and_then(|g| g.get_mut("properties")?.as_object_mut()) {
                p.entry("formatString").or_insert_with(|| {
                    json!({"displayName": "Format string", "type": {"formatting": {"formatString": true}}})
                });
            }
        }
    }
    caps
}

/// What a text setting holds (`textsettings.ts`'s kinds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextKind {
    Bool,
    Color,
    Size,
    Family,
    Units,
    Decimals,
}

/// The text settings' format properties (`textsettings.ts` `TEXT_PROPS`, with the property
/// names Power BI's own charts use): object, property, the text element and setting of the Spec
/// layout's `text` it feeds (docs/formats/spec-visual.md "Text"), its kind and its name in the
/// format pane.
pub(crate) const TEXT_PROPS: &[(&str, &str, &str, &str, TextKind, &str)] = {
    use TextKind::{Bool, Color, Decimals, Family, Size, Units};
    &[
        ("labels", "show", "labels", "show", Bool, "Show"),
        ("labels", "color", "labels", "color", Color, "Color"),
        ("labels", "fontFamily", "labels", "family", Family, "Font"),
        ("labels", "fontSize", "labels", "size", Size, "Text size"),
        ("labels", "bold", "labels", "bold", Bool, "Bold text"),
        ("labels", "italic", "labels", "italic", Bool, "Italic text"),
        (
            "labels",
            "underline",
            "labels",
            "underline",
            Bool,
            "Underlined text",
        ),
        (
            "labels",
            "labelDisplayUnits",
            "labels",
            "units",
            Units,
            "Display units",
        ),
        (
            "labels",
            "labelPrecision",
            "labels",
            "decimals",
            Decimals,
            "Value decimal places",
        ),
        ("categoryAxis", "show", "x", "show", Bool, "Show"),
        ("categoryAxis", "labelColor", "x", "color", Color, "Color"),
        ("categoryAxis", "fontFamily", "x", "family", Family, "Font"),
        ("categoryAxis", "fontSize", "x", "size", Size, "Text size"),
        ("categoryAxis", "bold", "x", "bold", Bool, "Bold text"),
        ("categoryAxis", "italic", "x", "italic", Bool, "Italic text"),
        (
            "categoryAxis",
            "underline",
            "x",
            "underline",
            Bool,
            "Underlined text",
        ),
        ("categoryAxis", "showAxisTitle", "xTitle", "show", Bool, "Title"),
        (
            "categoryAxis",
            "titleColor",
            "xTitle",
            "color",
            Color,
            "Title color",
        ),
        (
            "categoryAxis",
            "titleFontFamily",
            "xTitle",
            "family",
            Family,
            "Title font",
        ),
        (
            "categoryAxis",
            "titleFontSize",
            "xTitle",
            "size",
            Size,
            "Title text size",
        ),
        ("categoryAxis", "titleBold", "xTitle", "bold", Bool, "Bold title"),
        (
            "categoryAxis",
            "titleItalic",
            "xTitle",
            "italic",
            Bool,
            "Italic title",
        ),
        (
            "categoryAxis",
            "titleUnderline",
            "xTitle",
            "underline",
            Bool,
            "Underlined title",
        ),
        ("valueAxis", "show", "y", "show", Bool, "Show"),
        ("valueAxis", "labelColor", "y", "color", Color, "Color"),
        ("valueAxis", "fontFamily", "y", "family", Family, "Font"),
        ("valueAxis", "fontSize", "y", "size", Size, "Text size"),
        ("valueAxis", "bold", "y", "bold", Bool, "Bold text"),
        ("valueAxis", "italic", "y", "italic", Bool, "Italic text"),
        (
            "valueAxis",
            "underline",
            "y",
            "underline",
            Bool,
            "Underlined text",
        ),
        (
            "valueAxis",
            "labelDisplayUnits",
            "y",
            "units",
            Units,
            "Display units",
        ),
        (
            "valueAxis",
            "labelPrecision",
            "y",
            "decimals",
            Decimals,
            "Value decimal places",
        ),
        ("valueAxis", "showAxisTitle", "yTitle", "show", Bool, "Title"),
        ("valueAxis", "titleColor", "yTitle", "color", Color, "Title color"),
        (
            "valueAxis",
            "titleFontFamily",
            "yTitle",
            "family",
            Family,
            "Title font",
        ),
        (
            "valueAxis",
            "titleFontSize",
            "yTitle",
            "size",
            Size,
            "Title text size",
        ),
        ("valueAxis", "titleBold", "yTitle", "bold", Bool, "Bold title"),
        (
            "valueAxis",
            "titleItalic",
            "yTitle",
            "italic",
            Bool,
            "Italic title",
        ),
        (
            "valueAxis",
            "titleUnderline",
            "yTitle",
            "underline",
            Bool,
            "Underlined title",
        ),
        ("legend", "show", "legend", "show", Bool, "Show"),
        ("legend", "labelColor", "legend", "color", Color, "Color"),
        ("legend", "fontFamily", "legend", "family", Family, "Font"),
        ("legend", "fontSize", "legend", "size", Size, "Text size"),
        ("legend", "bold", "legend", "bold", Bool, "Bold text"),
        ("legend", "italic", "legend", "italic", Bool, "Italic text"),
        (
            "legend",
            "underline",
            "legend",
            "underline",
            Bool,
            "Underlined text",
        ),
    ]
};

/// Adds to `objects` (a visual's `capabilities.json` objects) the text settings' properties of
/// the text elements `parts` (`labels`, `x`, `xTitle`, `y`, `yTitle`, `legend`): an object the
/// visual already has (its own Data labels or Legend) keeps its name and its own properties,
/// and takes the ones it lacks.
pub(crate) fn add_text_objects(objects: &mut serde_json::Map<String, Value>, parts: &[&str]) {
    for (object, property, part, _, kind, display) in TEXT_PROPS {
        if !parts.contains(part) {
            continue;
        }
        let o = objects.entry((*object).to_string()).or_insert_with(|| {
            let name = match *object {
                "labels" => "Data labels",
                "categoryAxis" => "X axis",
                "valueAxis" => "Y axis",
                _ => "Legend",
            };
            json!({"displayName": name, "properties": {}})
        });
        let ty = match kind {
            TextKind::Bool => json!({"bool": true}),
            TextKind::Color => json!({"fill": {"solid": {"color": true}}}),
            TextKind::Size => json!({"formatting": {"fontSize": true}}),
            TextKind::Family => json!({"formatting": {"fontFamily": true}}),
            TextKind::Units => json!({"formatting": {"labelDisplayUnits": true}}),
            TextKind::Decimals => json!({"integer": true}),
        };
        if let Some(props) = o.get_mut("properties").and_then(Value::as_object_mut) {
            props
                .entry((*property).to_string())
                .or_insert_with(|| json!({"displayName": display, "type": ty}));
        }
    }
}

/// A text setting's value as the Spec layout takes it (`textsettings.ts` `valueOf`), from its
/// PBIR form; none when it is not one the layout can draw.
fn text_value(v: &Value, kind: TextKind) -> Option<Value> {
    use crate::visual_props::Lit;
    let lit = |e: &Value| {
        e.get("expr")?
            .get("Literal")?
            .get("Value")?
            .as_str()
            .map(crate::visual_props::parse_lit)
    };
    match kind {
        TextKind::Color => {
            // a fill ({solid: {color}}), as Desktop writes it, or a plain text literal
            let at = v.get("solid").and_then(|x| x.get("color")).unwrap_or(v);
            let Lit::Text(c) = lit(at)? else {
                return None;
            };
            let ok = c.len() == 7 && c.starts_with('#') && c.bytes().skip(1).all(|b| b.is_ascii_hexdigit());
            ok.then(|| json!(c.to_ascii_uppercase()))
        }
        TextKind::Bool => match lit(v)? {
            Lit::Bool(b) => Some(json!(b)),
            _ => None,
        },
        TextKind::Family => match lit(v)? {
            Lit::Text(t) if t.chars().count() <= 200 && !t.chars().any(char::is_control) => Some(json!(t)),
            _ => None,
        },
        TextKind::Size | TextKind::Units | TextKind::Decimals => {
            let Lit::Num(n, _) = lit(v)? else {
                return None;
            };
            match kind {
                TextKind::Size => (n.is_finite() && (6.0..=60.0).contains(&n)).then(|| json!(n)),
                TextKind::Units => bicraft_render::spec::UNITS.contains(&n).then(|| json!(n)),
                _ => (n.is_finite() && (0.0..=6.0).contains(&n)).then(|| json!(n.floor() as u32)),
            }
        }
    }
}

/// The text settings the format pane holds on `v` (its entries without a selector), as the Spec
/// layout's `text`: `{part: {key: value}}`.
pub(crate) fn text_of(v: &bicraft_report::Visual) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    let objects = v.visual_extra.get("objects");
    for (object, property, part, key, kind, _) in TEXT_PROPS {
        let Some(x) = objects
            .and_then(|o| o.get(*object))
            .and_then(Value::as_array)
            .and_then(|l| l.iter().find(|e| e.get("selector").is_none_or(Value::is_null)))
            .and_then(|e| e.get("properties"))
            .and_then(|p| p.get(*property))
            .and_then(|x| text_value(x, *kind))
        else {
            continue;
        };
        if let Some(o) = out
            .entry((*part).to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
        {
            o.insert((*key).into(), x);
        }
    }
    out
}

/// Gives every data role, format object and format property of `caps` (one of BIcraft's
/// visuals' `capabilities.json`) a `displayNameKey` (`Role_<role>`, `Object_<object>`,
/// `Object_<object>_<property>`, and each item of a drop-down list
/// `Object_<object>_<property>_<value>`; Microsoft Learn's "Add the locale in Power BI for Power
/// BI visuals") and returns the visual's `stringResources`: its `displayName`s by key in each
/// language of the catalogue, by culture (`en-US`, `fr-FR`…). A name without a translation is an
/// error, so no visual ships half translated. A name with a context (`Columns|matrix`) is left
/// without it.
pub(crate) fn localize(caps: &mut Value) -> Result<BTreeMap<String, Value>, String> {
    let mut texts: BTreeMap<&str, serde_json::Map<String, Value>> = BTreeMap::new();
    let mut add = |o: &mut serde_json::Map<String, Value>, key: String| -> Result<(), String> {
        let Some(name) = o.get("displayName").and_then(Value::as_str).map(str::to_string) else {
            return Ok(());
        };
        for (lang, culture) in visual_words::languages() {
            let text = visual_words::display_name(lang, &name)
                .ok_or_else(|| format!("internal: `{name}` has no {lang} translation"))?;
            texts.entry(culture).or_default().insert(key.clone(), json!(text));
        }
        o.insert("displayName".into(), json!(visual_words::english(&name)));
        o.insert("displayNameKey".into(), json!(key));
        Ok(())
    };
    if let Some(roles) = caps.get_mut("dataRoles").and_then(Value::as_array_mut) {
        for r in roles.iter_mut() {
            if let Some(o) = r.as_object_mut() {
                let key = format!("Role_{}", o.get("name").and_then(Value::as_str).unwrap_or(""));
                add(o, key)?;
            }
        }
    }
    if let Some(objects) = caps.get_mut("objects").and_then(Value::as_object_mut) {
        for (name, obj) in objects.iter_mut() {
            let Some(o) = obj.as_object_mut() else {
                continue;
            };
            add(o, format!("Object_{name}"))?;
            if let Some(props) = o.get_mut("properties").and_then(Value::as_object_mut) {
                for (prop, p) in props.iter_mut() {
                    if let Some(po) = p.as_object_mut() {
                        add(po, format!("Object_{name}_{prop}"))?;
                        let items = po
                            .get_mut("type")
                            .and_then(|t| t.get_mut("enumeration"))
                            .and_then(Value::as_array_mut);
                        for item in items.into_iter().flatten() {
                            if let Some(io) = item.as_object_mut() {
                                let v = io.get("value").and_then(Value::as_str).unwrap_or("");
                                let key = format!("Object_{name}_{prop}_{v}");
                                add(io, key)?;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(texts
        .into_iter()
        .map(|(culture, t)| (culture.to_string(), Value::Object(t)))
        .collect())
}

/// The runtime's browser-free helpers (`index.ts`) bundled into one script whose value is the
/// module's exports (BIcraft's tests run it under Node).
pub fn helpers_script() -> Result<String, String> {
    let mut files = BTreeMap::new();
    add_sources(&mut files, "");
    bicraft_tsbuild::bundle(&files, &format!("{FOLDER}/index.ts")).map(|o| o.js)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`written`] finds what looking for each text in each source finds.
    #[test]
    fn the_phrases_a_visual_writes_are_found_in_one_reading() {
        let one_by_one = |sources: &BTreeMap<String, String>, texts: &BTreeSet<String>, faults: bool| {
            texts
                .iter()
                .filter(|t| {
                    let fault = format!("fault({t}");
                    sources.values().any(|s| {
                        s.contains(t.as_str())
                            && (faults || s.matches(t.as_str()).count() > s.matches(&fault).count())
                    })
                })
                .cloned()
                .collect::<BTreeSet<String>>()
        };
        let of = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs.iter().map(|(n, s)| ((*n).into(), (*s).into())).collect()
        };
        let own = of(&[
            (
                "a.ts",
                r#"t("Total"); fault("Not a number"); x = "a"a"a"; y = "say \"hi\" twice"; "unclosed"#,
            ),
            (
                "b.ts",
                r#"fault("Not a number"); fault("Said"); say("Said"); 'Lost'; "é…" + "Total";"#,
            ),
        ]);
        let own_texts: BTreeSet<String> = [
            r#""Total""#,
            r#""Not a number""#,
            r#""Said""#,
            r#""a""#,
            r#""say \"hi\" twice""#,
            r#""Lost""#,
            r#""é…""#,
            r#""unclosed""#,
            r#""""#,
        ]
        .map(String::from)
        .into();
        let phrases = visual_words::phrases("fr").unwrap();
        let texts: BTreeSet<String> = phrases.keys().map(|k| json!(k).to_string()).collect();
        for (sources, texts) in [(own, own_texts), (of(FILES), texts)] {
            for faults in [false, true] {
                let found = written(sources.values().map(String::as_str), &texts);
                let found: BTreeSet<String> =
                    texts.iter().filter(|t| found.has(t, faults)).cloned().collect();
                assert_eq!(found, one_by_one(&sources, &texts, faults), "faults: {faults}");
                assert!(!found.is_empty() && found.len() < texts.len());
            }
        }
    }

    /// Every module of the runtime compiles with BIcraft's bundler: `index.ts` exports from
    /// each of them.
    #[test]
    fn the_runtime_compiles() {
        let mut files = BTreeMap::new();
        add_sources(&mut files, "");
        let index = bicraft_tsbuild::bundle(&files, "src/runtime/index.ts").unwrap();
        assert!(index.js.contains("formatValue"), "{}", index.js.len());
        for name in FILES
            .iter()
            .map(|(name, _)| *name)
            .chain(["catalog.ts", "identity_keys.ts"])
        {
            let m = format!("{FOLDER}/{name}");
            assert!(index.modules.contains(&m), "{m}: {:?}", index.modules);
        }
    }

    #[test]
    fn capabilities_keep_what_the_visual_sets() {
        let caps = with_capabilities(
            json!({"dataRoles": [], "supportsKeyboardFocus": false}),
            Uses { highlight: true },
        );
        assert_eq!(caps["supportsKeyboardFocus"], json!(false));
        assert_eq!(caps["supportsLandingPage"], json!(true));
        assert_eq!(caps["supportsHighlight"], json!(true));
        assert_eq!(caps["privileges"], json!([]));
        let plain = with_capabilities(json!({}), Uses::default());
        assert!(plain.get("supportsHighlight").is_none());
    }
}
