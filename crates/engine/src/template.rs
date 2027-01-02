//! The built-in report templates (`bicraft_templates`, docs/dev/templates.md): `template.list` lists
//! them with their pages and thumbnails; `template.new` replaces the session's model and report
//! with one of them in one step (all or nothing), unsaved, its history starting afresh as after
//! `model.new`.
//!
//! A template is a batch of engine commands with its data typed in (`table.enter_data`) up to
//! the template's `as_of` date. So that a new report never shows old data, `template.new` moves
//! every date of that data forward until it ends in the last complete month before today
//! ([`shift_months`]), in the steps the template asks for ([`bicraft_templates::Dates`],
//! [`Plan`]): whole months (each date keeps its day, clipped to the target month's length),
//! whole weeks (each date keeps its weekday), not at all (a report of examples), or whole years with the rows of the months to come
//! left out (each month stays itself). Date tables are rebuilt over the moved range, and
//! the columns derived from a date (year, quarter, month and weekday names and numbers, week
//! numbers, month and week starts) are computed again, in the template's language. The measures
//! read the data's last date, so the report's periods, texts and targets follow. The model's
//! culture is the template language's (`fr-FR` for French), so the visuals write numbers and
//! dates in that language.
//!
//! Role: create report model (locale)

use bicraft_locale::calendar;
use bicraft_templates::{Dates, Lang, Template};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::date_table_gen::iso_text;
use crate::params::{allow, opt_str, str_param};

/// Longest batch read (the largest template is under 2 MB).
const MAX_STEPS: usize = 5000;
/// Commands a template may not run: they read or write files or start another template.
const REFUSED: &[&str] = &["file.", "project.", "template.", "theme.export", "theme.import"];

/// The template language `lang` asks for, or the session's UI language.
fn lang_of(s: &Session, p: &Value) -> Result<Lang, String> {
    match opt_str(p, "lang")? {
        Some(t) => Lang::of_tag(t)
            .filter(|_| t.len() <= 40)
            .ok_or_else(|| format!("`lang` must be a language tag such as en or fr, not `{t}`")),
        None => Ok(Lang::of_tag(s.ui_language.tag()).unwrap_or(Lang::En)),
    }
}

fn template_of(id: &str, lang: Lang) -> Result<Template, String> {
    bicraft_templates::get(id, lang).ok_or_else(|| {
        format!(
            "no template `{}` (template.list lists them)",
            id.chars().take(60).collect::<String>()
        )
    })
}

/// `template.list {lang?, thumbnails?}`.
pub(crate) fn template_list(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["lang", "thumbnails"])?;
    let lang = lang_of(s, p)?;
    let thumbs = match p.get("thumbnails") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("`thumbnails` must be true or false".into()),
    };
    let templates: Vec<Value> = bicraft_templates::list(lang)
        .into_iter()
        .map(|t| {
            let thumbnail = if thumbs {
                bicraft_templates::thumbnail(&t.id, lang)
                    .map(|png| format!("data:image/png;base64,{}", bicraft_env::encode::base64(&png)))
            } else {
                None
            };
            json!({
                "id": t.id,
                "name": t.name,
                "description": t.description,
                "category": t.category,
                "category_name": bicraft_templates::category_name(&t.category, lang),
                "pages": t.pages,
                "variants": t.variants,
                "as_of": t.as_of,
                "thumbnail": thumbnail,
            })
        })
        .collect();
    let categories: Vec<Value> = bicraft_templates::CATEGORIES
        .iter()
        .map(|c| json!({"id": c.0, "name": bicraft_templates::category_name(c.0, lang)}))
        .collect();
    Ok(json!({"lang": lang.code(), "categories": categories, "templates": templates}))
}

/// `template.new {id, lang?, name?, variant?, as_of?}`.
pub(crate) fn template_new(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["id", "lang", "name", "variant", "as_of"])?;
    let id = str_param(p, "id")?;
    let lang = lang_of(s, p)?;
    let t = template_of(id, lang)?;
    let variant = opt_str(p, "variant")?;
    if let Some(v) = variant
        && !t.variants.iter().any(|x| x == v)
    {
        return Err(format!(
            "template `{id}` has no layout `{}` (it has: {})",
            v.chars().take(40).collect::<String>(),
            if t.variants.is_empty() {
                "none".to_string()
            } else {
                t.variants.join(", ")
            }
        ));
    }
    let name = opt_str(p, "name")?;
    if let Some(n) = name
        && (n.trim().is_empty() || n.chars().count() > 200)
    {
        return Err("`name` must be 1 to 200 characters".into());
    }
    let today = match opt_str(p, "as_of")? {
        Some(d) => parse_date(d).ok_or("`as_of` must be a date YYYY-MM-DD")?,
        None => crate::preview::filters::clock(s).floor() as i64,
    };
    let anchor = parse_date(&t.as_of).ok_or("the template has no as-of date")?;
    let months = match t.dates {
        Dates::Fixed => 0,
        _ => shift_months(anchor, today),
    };
    let plan = Plan::new(&t, anchor, months)?;
    let quarters = plan.quarters(&t);
    // the quarters renamed in the data: the report's colours name them too
    let mut renamed: Vec<(String, String)> = Vec::new();
    let text = bicraft_templates::batch(id, lang, variant).ok_or("the template's batch is missing")?;
    let raw: Vec<Value> = serde_json::from_str(&text).map_err(|e| format!("the template's batch: {e}"))?;
    if raw.len() > MAX_STEPS {
        return Err("the template's batch is too long".into());
    }
    let mut steps = Vec::with_capacity(raw.len());
    for mut step in raw {
        let cmd = step
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if REFUSED.iter().any(|r| cmd.starts_with(r)) {
            return Err(format!("the template's batch runs `{cmd}`"));
        }
        let mut params = step.get_mut("params").map_or_else(|| json!({}), Value::take);
        if let Some(o) = params.as_object_mut() {
            embed_images(id, &cmd, o)?;
            if cmd == "model.new" {
                if let Some(n) = name {
                    o.insert("name".into(), json!(n.trim()));
                }
                // the visuals draw numbers and dates in the model culture: the template's language
                o.insert("culture".into(), json!(lang.culture()));
            }
            if cmd == "table.enter_data" {
                plan.table(o);
                for (table, column, sort) in &t.quarters {
                    if quarters != 0 && o.get("name").and_then(Value::as_str) == Some(table.as_str()) {
                        renamed.extend(shift_quarters(o, column, sort, quarters));
                    }
                }
            }
        }
        if cmd != "table.enter_data" && !renamed.is_empty() {
            rename(&mut params, &renamed);
        }
        steps.push((cmd, params));
    }
    let count = steps.len();
    let added = steps.iter().filter(|(cmd, _)| cmd == "visual.add");
    crate::builtin_visuals::make_ready(added.filter_map(|(_, p)| p.get("visual_type")?.as_str()));
    let results = s
        .batch_atomic_with(steps, resolve_added)
        .map_err(|(i, e, _)| format!("template `{id}` step {i}: {e}"))?;
    name_fields(s, lang.culture());
    // a new document, as after model.new: nothing to undo into the template's steps
    crate::history::forget(s);
    let pages: Vec<String> = s
        .report
        .as_ref()
        .map(|r| r.pages.iter().map(|pg| pg.display_name.clone()).collect())
        .unwrap_or_default();
    Ok(json!({
        "id": id,
        "lang": lang.code(),
        "variant": variant,
        "model": s.model.as_ref().map(|m| m.name.clone()),
        "pages": pages,
        "steps": count,
        "ran": results.len(),
        "shifted_months": months,
        "as_of": iso_text(plan.as_of(anchor)),
    }))
}

/// Writes in each visual the names its fields have in the language `culture` of the template. Power BI Desktop
/// shows a field under its name in the model, which is English, where the visual gives it no other (G1493).
fn name_fields(s: &mut Session, culture: &str) {
    let Some(captions) = s
        .model
        .as_ref()
        .and_then(|m| crate::translations::Captions::of(m, culture).ok())
    else {
        return;
    };
    let Ok(lang) = crate::ui_lang::UiLanguage::parse(culture) else {
        return;
    };
    let (model, report) = (s.model.as_ref(), s.report.as_mut());
    let text = |t: &str, c: &str| {
        model
            .and_then(|m| m.table(t)?.column(c))
            .is_some_and(|c| c.data_type == bicraft_model::DataType::String)
    };
    for v in report
        .into_iter()
        .flat_map(|r| &mut r.pages)
        .flat_map(|p| &mut p.visuals)
    {
        let Some(translated) = captions.translate_visual(v) else {
            continue;
        };
        let labels = crate::ui_lang::field_labels(&lang, &translated, &text);
        for ((b, t), label) in v.fields.iter_mut().zip(&translated.fields).zip(labels) {
            if b.display_name.is_none() && b.field != t.field {
                b.display_name = label;
            }
        }
    }
}

/// Months to move a template's data so that its as-of date `anchor` falls in the last complete
/// month before `today` (both serials): zero while that month is the anchor's own or earlier
/// (the data never moves back).
pub(crate) fn shift_months(anchor: i64, today: i64) -> i64 {
    calendar::month_index(today)
        .saturating_sub(1)
        .saturating_sub(calendar::month_index(anchor))
        .max(0)
}

/// Embeds the images a step names by file name (`page.format` backgrounds, `image.add`) from
/// the template's own files.
fn embed_images(id: &str, cmd: &str, o: &mut Map<String, Value>) -> Result<(), String> {
    let pairs: &[(&str, &str)] = match cmd {
        "page.format" => &[
            ("background_image_path", "background_image"),
            ("wallpaper_image_path", "wallpaper_image"),
        ],
        "image.add" => &[("path", "data")],
        _ => &[],
    };
    for (from, to) in pairs {
        let Some(name) = o.remove(*from) else { continue };
        let name = name.as_str().unwrap_or("").to_string();
        let bytes = bicraft_templates::file(id, &name)
            .ok_or_else(|| format!("the template's image `{name}` is missing"))?;
        let mime = if name.ends_with(".svg") {
            "image/svg+xml"
        } else {
            "image/png"
        };
        o.insert(
            (*to).to_string(),
            json!(format!(
                "data:{mime};base64,{}",
                bicraft_env::encode::base64(&bytes)
            )),
        );
    }
    Ok(())
}

/// A `visual`, or the `source` and `target` of a rule of `page.interactions`, written `@step:N` (in a step's params, in the objects of a list in them, as
/// `visual.mobile {visuals}`, or as a text of that list, as `visual.tab_order {visuals}`) is the
/// visual step `N` added: its name is drawn when it is added.
fn resolve_added(params: &mut Value, done: &[Value]) -> Result<(), String> {
    let Some(o) = params.as_object_mut() else {
        return Ok(());
    };
    for (k, v) in o.iter_mut() {
        if matches!(k.as_str(), "visual" | "source" | "target") {
            resolve_name(v, done)?;
        } else if let Value::Array(a) = v {
            for x in a.iter_mut() {
                if x.is_object() {
                    resolve_added(x, done)?;
                } else if k == "visuals" {
                    resolve_name(x, done)?;
                }
            }
        }
    }
    Ok(())
}

/// The name `v` stands for when it is written `@step:N`.
fn resolve_name(v: &mut Value, done: &[Value]) -> Result<(), String> {
    let Some(n) = v.as_str().and_then(|s| s.strip_prefix("@step:")) else {
        return Ok(());
    };
    let name = n
        .parse::<usize>()
        .ok()
        .and_then(|i| done.get(i))
        .and_then(|r| r.get("visual"))
        .and_then(Value::as_str)
        .ok_or_else(|| format!("`@step:{n}` names no visual added before it"))?
        .to_string();
    *v = json!(name);
    Ok(())
}

// ---------------------------------------------------------------- moving the dates

/// Serial of `YYYY-MM-DD` (what follows the date, a time, is ignored).
fn parse_date(s: &str) -> Option<i64> {
    let d = s.get(..10)?;
    let mut it = d.split('-');
    let y = it.next()?.parse::<i64>().ok()?;
    let m = it.next()?.parse::<i64>().ok()?;
    let dd = it.next()?.parse::<i64>().ok()?;
    if d.as_bytes().get(4) != Some(&b'-') {
        return None;
    }
    calendar::serial_of_valid(y, m, dd)
}

const FR_MONTHS: [&str; 12] = [
    "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc.",
];
const FR_DAYS: [&str; 7] = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];
const EN_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const EN_DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// The columns computed from a row's date.
const DERIVED: &[&str] = &[
    "Year",
    "Quarter",
    "MonthNo",
    "Month",
    "Month name",
    "YearMonthNo",
    "YearMonth",
    "WeekdayNo",
    "Weekday",
    "MonthStart",
    "WeekStart",
    "WeekNo",
    "QuarterNo",
    "Week",
    "Week no",
];

/// ISO day of the week, 1 = Monday … 7 = Sunday.
fn iso_weekday(x: i64) -> i64 {
    match calendar::weekday_of_serial(x) {
        0 => 7,
        w => w,
    }
}

/// Column `name`'s value for date `d` (`old`: the value it had, for its form; `start`: the
/// table's first date, for week numbers).
fn derive(name: &str, typ: &str, d: i64, old: &Value, start: i64, fr: bool) -> Value {
    let (y, m, _) = calendar::civil_from_serial(d);
    let mi = usize::try_from(m - 1).unwrap_or(0);
    let months = if fr { &FR_MONTHS } else { &EN_MONTHS };
    let mon = months.get(mi).copied().unwrap_or("");
    let q = (m - 1) / 3 + 1;
    let wd = iso_weekday(d);
    match name {
        "Year" => json!(y),
        "Quarter" => {
            let old = old.as_str().unwrap_or("");
            let letter = old
                .rsplit(' ')
                .next()
                .and_then(|w| w.chars().next())
                .unwrap_or('Q');
            if old.contains(' ') {
                json!(format!("{y} {letter}{q}"))
            } else {
                json!(format!("{letter}{q}"))
            }
        }
        "QuarterNo" => json!(y * 10 + q),
        "MonthNo" => json!(m),
        "Month" | "Month name" if typ == "text" => json!(mon),
        "YearMonthNo" => json!(y * 100 + m),
        "YearMonth" => json!(format!("{mon} {:02}", y.rem_euclid(100))),
        "WeekdayNo" => json!(wd),
        "Weekday" => {
            let days = if fr { &FR_DAYS } else { &EN_DAYS };
            json!(
                days.get(usize::try_from(wd - 1).unwrap_or(0))
                    .copied()
                    .unwrap_or("")
            )
        }
        "MonthStart" => json!(iso_text(calendar::serial_from_civil(y, m, 1))),
        "WeekStart" => json!(iso_text(d - (wd - 1))),
        "WeekNo" => json!((d - start).div_euclid(7) + 1),
        "Week" if typ == "text" => {
            let prefix = old.as_str().and_then(|s| s.chars().next()).unwrap_or('W');
            json!(format!("{prefix}{}", calendar::iso_week(d)))
        }
        "Week no" => json!(calendar::iso_week(d)),
        _ => old.clone(),
    }
}

/// How far a table's dates move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Move {
    Months(i64),
    Days(i64),
}

impl Move {
    fn of(self, d: i64) -> i64 {
        match self {
            Move::Months(m) => calendar::add_months_clip(d, m),
            Move::Days(n) => d.saturating_add(n),
        }
    }
}

/// The last day of the month `m` months after date `d`'s.
fn month_end(d: i64, m: i64) -> i64 {
    let (y, mo, _) = calendar::civil_from_serial(d);
    calendar::add_months_clip(calendar::serial_from_civil(y, mo, 1), m.saturating_add(1)).saturating_sub(1)
}

/// How the dates of a template move (`bicraft_templates::Dates`).
struct Plan {
    /// The dates' move in general.
    main: Move,
    /// The whole months to the last complete month, for the tables in `by_months`.
    months: i64,
    by_months: Vec<String>,
    /// The tables whose rows after `last` are left out.
    cut: Vec<String>,
    last: i64,
}

impl Plan {
    /// The plan of `t`, whose data moves from `anchor` to the month `months` later.
    fn new(t: &Template, anchor: i64, months: i64) -> Result<Plan, String> {
        let last = month_end(anchor, months);
        let mut plan = Plan {
            main: Move::Months(months),
            months,
            by_months: Vec::new(),
            cut: Vec::new(),
            last,
        };
        match &t.dates {
            Dates::Months | Dates::Fixed => {}
            Dates::Weeks if months == 0 => {}
            Dates::Weeks => {
                plan.main = Move::Days(last.saturating_sub(anchor).div_euclid(7).saturating_mul(7))
            }
            Dates::Years { until, cut, months } => {
                let until = parse_date(until).ok_or("the template's data has no last date")?;
                let past = calendar::month_index(last).saturating_sub(calendar::month_index(until));
                // the fewest years that bring the data to the last complete month
                let years = past.max(0).saturating_add(11).div_euclid(12);
                plan.main = Move::Months(years.saturating_mul(12));
                plan.cut.clone_from(cut);
                plan.by_months.clone_from(months);
            }
        }
        Ok(plan)
    }

    /// The date the moved data describes, the template's own being `anchor`.
    fn as_of(&self, anchor: i64) -> i64 {
        match self.main {
            Move::Days(_) => self.main.of(anchor),
            Move::Months(_) => calendar::add_months_clip(anchor, self.months),
        }
    }

    /// The whole quarters the template's quarters move by.
    fn quarters(&self, t: &Template) -> i64 {
        if t.quarters.is_empty() {
            0
        } else {
            self.months.div_euclid(3)
        }
    }

    /// Moves the dates of one `table.enter_data`, and leaves out its rows to come.
    fn table(&self, p: &mut Map<String, Value>) {
        let name = p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        let by = if self.by_months.contains(&name) {
            Move::Months(self.months)
        } else {
            self.main
        };
        if by != Move::Months(0) {
            shift_table(p, by);
        }
        if !self.cut.contains(&name) {
            return;
        }
        let date = p.get("columns").and_then(Value::as_array).and_then(|c| {
            c.iter()
                .position(|c| c.get("type").and_then(Value::as_str) == Some("date"))
        });
        if let (Some(i), Some(Value::Array(rows))) = (date, p.get_mut("rows")) {
            rows.retain(|r| {
                r.get(i)
                    .and_then(Value::as_str)
                    .and_then(parse_date)
                    .is_none_or(|d| d <= self.last)
            });
        }
    }
}

/// `2026 Q2` moved by `n` quarters, with its number (`20262`).
fn move_quarter(text: &str, n: i64) -> Option<(String, i64)> {
    let (y, q) = text.split_once(' ')?;
    let letter = q.chars().next()?;
    let q: i64 = q.get(letter.len_utf8()..)?.parse().ok()?;
    let at = y
        .parse::<i64>()
        .ok()?
        .checked_mul(4)?
        .checked_add(q)?
        .checked_sub(1)?
        .checked_add(n)?;
    let (y, q) = (at.div_euclid(4), at.rem_euclid(4) + 1);
    Some((format!("{y} {letter}{q}"), y.checked_mul(10)?.checked_add(q)?))
}

/// Moves column `column` of a typed-in table, whose texts name quarters, by `n` quarters with
/// the column `sort` that orders it. Returns the names as a report refers to them
/// (`Table[Column]=2026 Q2`), before and after.
fn shift_quarters(p: &mut Map<String, Value>, column: &str, sort: &str, n: i64) -> Vec<(String, String)> {
    let table = p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let at = |name: &str| {
        p.get("columns")?
            .as_array()?
            .iter()
            .position(|c| c.get("name").and_then(Value::as_str) == Some(name))
    };
    let (Some(c), Some(s)) = (at(column), at(sort)) else {
        return Vec::new();
    };
    let mut names: Vec<(String, String)> = Vec::new();
    let Some(Value::Array(rows)) = p.get_mut("rows") else {
        return names;
    };
    for r in rows.iter_mut() {
        let Some(old) = r.get(c).and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        let Some((new, no)) = move_quarter(&old, n) else {
            continue;
        };
        let pair = (
            format!("{table}[{column}]={old}"),
            format!("{table}[{column}]={new}"),
        );
        if !names.contains(&pair) {
            names.push(pair);
        }
        if let Some(x) = r.get_mut(c) {
            *x = json!(new);
        }
        if let Some(x) = r.get_mut(s) {
            *x = json!(no);
        }
    }
    names
}

/// Replaces the texts of `v`, keys included, that are the first of a pair by the second.
fn rename(v: &mut Value, pairs: &[(String, String)]) {
    let new = |s: &str| pairs.iter().find(|(a, _)| a == s).map(|(_, b)| b.clone());
    match v {
        Value::String(s) => {
            if let Some(n) = new(s) {
                *s = n;
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| rename(x, pairs)),
        Value::Object(o) => {
            let old = std::mem::take(o);
            for (k, mut x) in old {
                rename(&mut x, pairs);
                o.insert(new(&k).unwrap_or(k), x);
            }
        }
        _ => {}
    }
}

/// Moves the dates of one `table.enter_data` (see the module docs).
pub(crate) fn shift_table(p: &mut Map<String, Value>, by: Move) {
    let cols: Vec<(String, String)> = p
        .get("columns")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|c| {
                    let s = |k| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
                    (s("name"), s("type"))
                })
                .collect()
        })
        .unwrap_or_default();
    let col = |i: usize| cols.get(i).map_or(("", ""), |c| (c.0.as_str(), c.1.as_str()));
    let dcols: Vec<usize> = (0..cols.len()).filter(|&i| col(i).1 == "date").collect();
    let Some(&first) = dcols.first() else { return };
    let Some(Value::Array(rows)) = p.get_mut("rows") else {
        return;
    };
    if rows.is_empty() {
        return;
    }
    let cell = |r: &Value, i: usize| r.get(i).cloned().unwrap_or(Value::Null);
    let date_of = |v: &Value| v.as_str().and_then(parse_date);
    let fr = rows.iter().take(3).any(|r| {
        r.as_array().is_some_and(|r| {
            r.iter()
                .filter_map(Value::as_str)
                .any(|v| FR_MONTHS.contains(&v) || FR_DAYS.contains(&v))
        })
    });
    let derived: Vec<usize> = (0..cols.len())
        .filter(|&i| {
            let (name, typ) = col(i);
            DERIVED.contains(&name)
                && i != first
                && !(typ == "date" && name != "MonthStart" && name != "WeekStart")
        })
        .collect();
    let old: Vec<Option<i64>> = rows.iter().map(|r| date_of(&cell(r, first))).collect();
    let daily = col(first).0 == "Date"
        && !derived.is_empty()
        && old.iter().all(Option::is_some)
        && old
            .windows(2)
            .all(|w| matches!(w, [Some(a), Some(b)] if b - a == 1));
    if daily {
        // a date table: rebuilt over the moved range, one row per day
        let (Some(Some(a)), Some(Some(b))) = (old.first(), old.last()) else {
            return;
        };
        let (s, e) = (by.of(*a), by.of(*b));
        let tmpl = rows.first().cloned().unwrap_or(Value::Null);
        let mut new = Vec::new();
        let mut d = s;
        while d <= e && new.len() < 100_000 {
            let mut row: Vec<Value> = tmpl.as_array().cloned().unwrap_or_default();
            if let Some(c) = row.get_mut(first) {
                *c = json!(iso_text(d));
            }
            for &i in &derived {
                let v = derive(col(i).0, col(i).1, d, &cell(&tmpl, i), s, fr);
                if let Some(c) = row.get_mut(i) {
                    *c = v;
                }
            }
            new.push(Value::Array(row));
            d += 1;
        }
        *rows = new;
        return;
    }
    for r in rows.iter_mut() {
        let Some(r) = r.as_array_mut() else { continue };
        for &i in &dcols {
            if let Some(c) = r.get_mut(i)
                && let Some(text) = c.as_str()
                && let Some(d) = parse_date(text)
            {
                let rest = text.get(10..).unwrap_or("");
                *c = json!(format!("{}{rest}", iso_text(by.of(d))));
            }
        }
    }
    if derived.is_empty() {
        return;
    }
    let new: Vec<Option<i64>> = rows.iter().map(|r| date_of(&cell(r, first))).collect();
    let Some(start) = new.iter().flatten().min().copied() else {
        return;
    };
    for (r, d) in rows.iter_mut().zip(new) {
        let (Some(r), Some(d)) = (r.as_array_mut(), d) else {
            continue;
        };
        for &i in &derived {
            if let Some(c) = r.get_mut(i) {
                *c = derive(col(i).0, col(i).1, d, c, start, fr);
            }
        }
    }
}
