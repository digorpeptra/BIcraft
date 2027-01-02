//! What a reader sees on the built-in report templates' pages (docs/dev/templates.md, gap G153):
//! every text reads on its fill and is whole, tables show their rows, bars start at zero, the
//! totals agree with a second way of computing them, and the figures stay comparable whatever
//! the date a report is created.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;
use bicraft_templates::Lang;

/// Days a report may be created on: the month after the templates' own data, and once their
/// dates have moved across a year's end, to the middle of the year, and to its last month.
const DAYS: [&str; 5] = [
    "2026-12-10",
    "2027-01-10",
    "2027-02-10",
    "2027-06-10",
    "2027-12-10",
];

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn new(id: &str, lang: &str, day: &str) -> Session {
    let mut s = Session::new();
    run(
        &mut s,
        "template.new",
        json!({"id": id, "lang": lang, "as_of": day}),
    );
    s
}

/// The rows of `EVALUATE query`.
fn rows(s: &mut Session, query: &str) -> Vec<Value> {
    let r = run(s, "dax.evaluate", json!({"query": format!("EVALUATE {query}")}));
    r["results"][0]["rows"].as_array().unwrap().clone()
}

/// The value of a scalar expression.
fn value(s: &mut Session, expr: &str) -> f64 {
    rows(s, &format!("ROW(\"v\", {expr})"))[0]["[v]"]
        .as_f64()
        .unwrap_or_else(|| panic!("{expr}: no number"))
}

/// The WCAG contrast ratio of two colours.
fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let lum = |c: [u8; 3]| {
        let f = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
    };
    let (a, b) = (lum(a), lum(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn hex(c: &str) -> [u8; 3] {
    let at = |i: usize| u8::from_str_radix(&c[i..i + 2], 16).unwrap();
    [at(1), at(3), at(5)]
}

/// Each text of the pages of template `id`, drawn at `day`: on 4.5:1 at least against the colour
/// that fills most of its box, and not cut by an edge. Returns what fails.
fn unreadable(id: &str, lang: &str, day: &str, tmp: &TempDir) -> Vec<String> {
    let mut s = new(id, lang, day);
    let pages = s.report.as_ref().unwrap().pages.len();
    let kind = bicraft_templates::get(id, Lang::En).unwrap().category;
    let whole = matches!(kind.as_str(), "ideas" | "showcase");
    let mut bad = Vec::new();
    for page in 0..pages {
        let png = tmp.path().join(format!("{id}-{lang}-{day}-{page}.png"));
        let r = run(
            &mut s,
            "report.render",
            json!({"page": page, "out": png, "system_fonts": false, "badges": false,
                   "text_dump": true, "as_of": day}),
        );
        let pm = tiny_skia::Pixmap::decode_png(&std::fs::read(&png).unwrap()).unwrap();
        let dump: Value =
            serde_json::from_slice(&std::fs::read(png.with_extension("json")).unwrap()).unwrap();
        let texts = r["pages"][0]["texts"]
            .as_array()
            .or_else(|| dump["texts"].as_array())
            .unwrap();
        // the page was drawn with its words: a page of the Inspiration report may be four large
        // figures, each with its title
        let least = if whole {
            let worded = |t: &str| 1 + usize::from(!matches!(t, "textbox" | "actionButton"));
            let visuals = &s.report.as_ref().unwrap().pages[page].visuals;
            let all = visuals.iter().filter_map(|v| v.visual_type.as_deref());
            all.map(worded).sum()
        } else {
            21
        };
        assert!(
            texts.len() >= least,
            "{id} {lang} page {page}: {} texts",
            texts.len()
        );
        for t in texts {
            let text = t["t"].as_str().unwrap();
            // a legend's mark is no text; #777777 is the renderer's own grey on the axes of a
            // scatter chart and a funnel (gap G146)
            if !text.chars().any(char::is_alphanumeric) || t["color"] == "#777777" {
                continue;
            }
            let what = format!("{id} {lang} {day} page {page}: `{text}`");
            // the Inspiration and showcase reports show visuals at their best: no title, name or
            // figure is shortened, on a machine without their serif too
            if t["clipped"] == true || (whole && text.contains('…')) {
                bad.push(format!("{what} is cut"));
            }
            let n = |k: &str| t[k].as_f64().unwrap();
            let (x, y) = (n("x").max(0.0) as u32, n("y").max(0.0) as u32);
            let (w, h) = (n("w") as u32, n("h") as u32);
            let mut seen: std::collections::HashMap<[u8; 3], u32> = std::collections::HashMap::new();
            for py in y..(y + h).min(pm.height()) {
                for px in x..(x + w).min(pm.width()) {
                    let c = pm.pixel(px, py).unwrap().demultiply();
                    *seen.entry([c.red(), c.green(), c.blue()]).or_default() += 1;
                }
            }
            let Some((fill, _)) = seen.into_iter().max_by_key(|(_, n)| *n) else {
                continue;
            };
            let ratio = contrast(hex(t["color"].as_str().unwrap()), fill);
            if ratio < 4.5 {
                bad.push(format!("{what} {} on {fill:?}: {ratio:.2}", t["color"]));
            }
        }
    }
    bad
}

fn every_text_reads(lang: &str) {
    let tmp = TempDir::new("templates-read");
    let mut bad = Vec::new();
    for id in bicraft_templates::ids() {
        let own = bicraft_templates::get(&id, Lang::En).unwrap().as_of;
        bad.extend(unreadable(&id, lang, &own, &tmp));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn every_text_reads_on_its_fill_and_is_whole() {
    every_text_reads("en");
}

/// A test of its own, so that the two languages are drawn side by side.
#[test]
fn every_text_reads_on_its_fill_and_is_whole_in_french() {
    every_text_reads("fr");
}

/// The titles cut and the words of text boxes lost below an edge on the pages of template `id`, as laid
/// out for a computer and for a phone. Returns them with the phone pages looked at.
fn short_of_room(id: &str, lang: &str) -> (Vec<String>, usize) {
    let (snap, assets) = crate::viewer_templates_tests::snapshot_of(id, lang);
    let fonts = bicraft_render::FontBook::bundled_only();
    let opts = bicraft_render::RenderOptions {
        system_fonts: false,
        text_dump: true,
        raw: true,
        ..Default::default()
    };
    let (mut bad, mut phones) = (Vec::new(), 0);
    for page in 0..snap["report"]["pages"].as_array().unwrap().len() {
        let phone = bicraft_render::phone_page::read(&snap, page)
            .filter(|_| bicraft_render::phone_page::has_layout(&snap, page));
        phones += usize::from(phone.is_some());
        for (what, snap) in [("page", Some(&snap)), ("phone page", phone.as_ref())] {
            let Some(snap) = snap else { continue };
            let img = bicraft_render::render_page(snap, page, &assets, &fonts, &opts).unwrap();
            let all = snap["report"]["pages"][page]["visuals"].as_array().unwrap();
            for d in img.visuals.iter().filter(|d| d.status != "skipped") {
                let v = all.iter().find(|v| v["name"] == d.name.as_str()).unwrap();
                let drawn: Vec<&str> = img.texts[d.texts.clone()].iter().map(|t| &*t.text).collect();
                let f = &v["format"];
                for head in [&v["title"], &f["title"]["text"], &f["subtitle"]["text"]] {
                    let head = head.as_str().unwrap_or("");
                    let cut = |t: &&&str| {
                        t.strip_suffix('…')
                            .is_some_and(|t| !t.is_empty() && head.starts_with(t))
                    };
                    if let Some(t) = drawn.iter().find(cut) {
                        bad.push(format!("{id} {lang} {what} {page}: `{head}` is cut: `{t}`"));
                    }
                }
                let runs = v["text"]["paragraphs"].as_array().into_iter().flatten();
                let runs = runs.flat_map(|p| p["runs"].as_array().into_iter().flatten());
                let said: Vec<&str> = runs
                    .map(|r| r["value"].as_str().or(r["text"].as_str()).unwrap_or(""))
                    .collect();
                let words = |l: &[&str]| l.concat().split_whitespace().collect::<String>();
                let (said, drawn) = (words(&said), words(&drawn));
                // (a figure among the runs is written by its format)
                if said.chars().count() > drawn.chars().count() {
                    bad.push(format!("{id} {lang} {what} {page}: `{said}` is drawn `{drawn}`"));
                }
                // (and in the lines of Power BI Desktop, which shows a scroll bar past them)
                if let Some(n) = d
                    .note
                    .as_deref()
                    .filter(|n| n.starts_with(bicraft_render::TEXT_TOO_LOW))
                {
                    bad.push(format!("{id} {lang} {what} {page} {}: `{said}`: {n}", d.name));
                }
            }
        }
    }
    (bad, phones)
}

/// No title is cut and no line of a text falls below its box, in the fonts of the widths the reports name:
/// on the pages and on their phone layouts.
#[test]
fn titles_and_texts_have_their_room_on_a_page_and_on_a_phone() {
    let jobs: Vec<(String, &str)> = bicraft_templates::ids()
        .into_iter()
        .flat_map(|id| [(id.clone(), "en"), (id, "fr")])
        .collect();
    let (mut bad, mut phones) = (Vec::new(), 0);
    for some in jobs.chunks(4) {
        std::thread::scope(|s| {
            let runs: Vec<_> = some
                .iter()
                .map(|(id, lang)| s.spawn(move || short_of_room(id, lang)))
                .collect();
            for (b, n) in runs.into_iter().map(|r| r.join().unwrap()) {
                bad.extend(b);
                phones += n;
            }
        });
    }
    assert!(bad.is_empty(), "{bad:#?}");
    assert!(phones > 0, "no phone layout was looked at");
}

/// The texts drawn on page `page` of template `id` at its own date.
fn texts(id: &str, lang: &str, page: usize) -> Vec<String> {
    let own = bicraft_templates::get(id, Lang::En).unwrap().as_of;
    let mut s = new(id, lang, &own);
    let r = run(
        &mut s,
        "report.render",
        json!({"page": page, "system_fonts": false, "text_dump": true, "as_of": own}),
    );
    r["pages"][0]["texts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["t"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn tables_show_all_their_rows() {
    // each table's last row, lost below the edge when the Fluent 2 base theme puts its band of
    // buttons over the table
    for (id, lang, page, last) in [
        ("finance-pnl", "en", 0, "Depreciation"),
        ("finance-pnl", "fr", 0, "Amortissements"),
        ("people-analytics", "en", 0, "People and admin"),
        ("marketing-campaigns", "en", 0, "Customer story videos"),
        ("supply-chain", "en", 1, "S-08 Hydraulics"),
        ("retail", "en", 1, "Graz Hyper"),
    ] {
        let t = texts(id, lang, page);
        assert!(t.iter().any(|x| x == last), "{id} {lang}: no `{last}` in {t:?}");
        assert!(
            !t.iter().any(|x| x.starts_with("Filt") && x.contains('(')),
            "{id} {lang}: a table with a band of buttons"
        );
    }
}

/// The number a literal of the report's JSON holds (`0.6D`), or the measure it names.
fn bound(s: &mut Session, v: &Value) -> Option<f64> {
    let e = v.get("expr")?;
    if let Some(l) = e.pointer("/Literal/Value").and_then(Value::as_str) {
        return l.trim_end_matches(['D', 'L', 'M']).parse().ok();
    }
    let m = e.pointer("/Measure/Property").and_then(Value::as_str)?;
    Some(value(s, &format!("[{m}]")))
}

#[test]
fn the_keyboard_meets_a_page_from_its_title_down() {
    for id in bicraft_templates::ids() {
        let own = bicraft_templates::get(&id, Lang::En).unwrap().as_of;
        let s = new(&id, "en", &own);
        for page in &s.report.as_ref().unwrap().pages {
            let what = format!("{id}, {}", page.display_name);
            let mut order: Vec<_> = page
                .visuals
                .iter()
                .map(|v| (v.position.tab_order, v.position.y, v))
                .collect();
            order.sort_by_key(|(tab, ..)| *tab);
            let mut tabs: Vec<_> = order.iter().map(|(tab, ..)| tab.unwrap()).collect();
            tabs.dedup();
            assert_eq!(
                tabs.len(),
                page.visuals.len(),
                "{what}: two visuals share a place"
            );
            // the title or the pages beside it come first, the note or the last row of charts last
            assert!(order[0].1 < 100.0, "{what} starts at y {}", order[0].1);
            // (a narrower page is as much shorter: 400 of the 720 of a page)
            let low = page.height * 400.0 / 720.0;
            assert!(order.last().unwrap().1 > low, "{what} ends at the top");
            // a button that is an image or a list of pages says what it is
            for (_, _, v) in &order {
                let kind = v.visual_type.as_deref().unwrap_or("");
                if ["pageNavigator", "image"].contains(&kind) {
                    let text = serde_json::to_string(&v.visual_extra).unwrap();
                    assert!(text.contains("altText"), "{what}: a {kind} without a name");
                }
            }
        }
    }
}

#[test]
fn bars_start_at_zero() {
    let mut bars = 0;
    for id in bicraft_templates::ids() {
        let own = bicraft_templates::get(&id, Lang::En).unwrap().as_of;
        let mut s = new(&id, "en", &own);
        let visuals: Vec<(String, String, Value)> = s
            .report
            .as_ref()
            .unwrap()
            .pages
            .iter()
            .flat_map(|p| p.visuals.iter())
            .map(|v| {
                (
                    v.name.clone(),
                    v.visual_type.clone().unwrap_or_default(),
                    serde_json::to_value(&v.visual_extra).unwrap(),
                )
            })
            .filter(|(_, t, _)| {
                t.ends_with("BarChart") || t.ends_with("ColumnChart") || t == "barChart" || t == "columnChart"
            })
            .collect();
        for (name, kind, extra) in visuals {
            bars += 1;
            let starts: Vec<Value> = extra
                .pointer("/objects/valueAxis")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|o| o.pointer("/properties/start").cloned())
                .collect();
            for start in starts {
                let from = bound(&mut s, &start).unwrap_or(0.0);
                assert!(from <= 0.0, "{id}: {kind} {name} starts at {from}");
            }
        }
    }
    assert!(bars > 40, "{bars} bar and column charts read");
}

#[test]
fn totals_agree_with_a_second_way_of_computing_them() {
    for (id, a, b) in [
        ("retail", "[Revenue]", "SUMX(Store, [Revenue])"),
        (
            "retail",
            "[Gross margin %]",
            "1 - DIVIDE(SUM(Sales[Cost amount]), SUM(Sales[Sales amount]))",
        ),
        (
            "finance-pnl",
            "[Net result]",
            "SUMX(VALUES(Account[Account group]), [Actual])",
        ),
        ("finance-pnl", "[Net result]", "[Revenue] - [Operating cost]"),
        ("charity", "[Income]", "SUMX('Income source', [Income])"),
        (
            "charity",
            "[Income]",
            "SUMX('Income source', [Restricted]) + SUMX('Income source', [Unrestricted])",
        ),
        (
            "supply-chain",
            "1",
            "CALCULATE([Class A] + [Class B] + [Class C], 'ABC metric'[Order] = 2)",
        ),
        ("energy", "[Cost]", "SUMX(Site, [Electricity cost] + [Gas cost])"),
        (
            "energy",
            "[Energy YTD]",
            "SUMX(FILTER(Daily, YEAR(Daily[Date]) = YEAR(MAXX(ALL(Daily), Daily[Date]))), \
             Daily[Electricity MWh] + Daily[Gas MWh])",
        ),
        ("support", "[Tickets]", "SUMX(Agent, [Tickets])"),
        (
            "cash-flow",
            "[Cash today]",
            "MAX(Settings[Opening balance]) + SUMX(FILTER('Cash flow', NOT 'Cash flow'[Forecast]), 'Cash flow'[Amount])",
        ),
        ("cash-flow", "[Owed]", "SUMX('Age band', [Owed])"),
        (
            "cash-flow",
            "[Next 13 weeks]",
            "SUMX('Cash line', [Next 13 weeks])",
        ),
        // the pages of the showcase say one figure for one thing
        ("annual-letter", "[Sales of the year]", "[Sales this year]"),
        ("annual-letter", "[Sales of last year]", "[Sales last year]"),
        (
            "annual-letter",
            "[Profit]",
            "CALCULATE([Profit of the year], TOPN(1, Dividend, Dividend[Year]))",
        ),
        (
            "coffee",
            "[Tonnes]",
            "CALCULATE([Tonnes moved], Way[To] = \"Kept\")",
        ),
        ("marathon", "[Finishers]", "SUM(Aim[Finishers])"),
        ("museum", "[Visits made]", "SUMX(Exhibition, [Visits made])"),
        ("marketing-campaigns", "[Spend YTD]", "SUMX(Channel, [Spend YTD])"),
    ] {
        let mut s = new(id, "en", "2026-12-10");
        let (x, y) = (value(&mut s, a), value(&mut s, b));
        assert!((x - y).abs() <= x.abs() * 1e-9, "{id}: {a} = {x}, {b} = {y}");
    }
}

/// The months (`year * 12 + month`) that hold rows of `table[column]`.
fn months(s: &mut Session, table: &str, column: &str) -> Vec<i64> {
    let q = format!(
        "SELECTCOLUMNS(SUMMARIZE('{table}', '{table}'[{column}]), \
         \"m\", YEAR('{table}'[{column}]) * 12 + MONTH('{table}'[{column}]) - 1)"
    );
    let mut m: Vec<i64> = rows(s, &q).iter().filter_map(|r| r["[m]"].as_i64()).collect();
    m.sort_unstable();
    m.dedup();
    m
}

#[test]
fn a_year_to_date_meets_the_same_months_of_the_year_before() {
    for (id, table, column) in [
        ("retail", "Sales", "Date"),
        ("energy", "Daily", "Date"),
        ("finance-pnl", "Actuals", "Date"),
        ("marketing-campaigns", "Performance", "Month"),
    ] {
        for day in DAYS {
            let mut s = new(id, "en", day);
            let m = months(&mut s, table, column);
            let last = *m.last().unwrap();
            let today: Vec<i64> = day.split('-').map(|x| x.parse().unwrap()).collect();
            assert_eq!(last, today[0] * 12 + today[1] - 2, "{id} {day}: the last month");
            for x in (last - last % 12)..=last {
                assert!(
                    m.contains(&x) && m.contains(&(x - 12)),
                    "{id} {day}: {x} in {m:?}"
                );
            }
        }
    }
    // the budget covers the whole of the year under way
    for day in DAYS {
        let mut s = new("finance-pnl", "en", day);
        let year = months(&mut s, "Actuals", "Date").last().unwrap() / 12;
        let budget = months(&mut s, "Budget", "Date");
        assert!(
            (0..12).all(|m| budget.contains(&(year * 12 + m))),
            "{day}: {budget:?}"
        );
    }
}

#[test]
fn each_month_keeps_its_season_in_a_year_to_date() {
    for day in DAYS {
        let mut s = new("energy", "en", day);
        let cold = value(&mut s, "CALCULATE([Degree days], 'Date'[MonthNo] = 1)");
        let mild = value(&mut s, "CALCULATE([Degree days] + 0, 'Date'[MonthNo] = 7)");
        assert!(cold > 10.0 * mild, "{day}: January {cold}, July {mild}");
    }
}

#[test]
fn weekly_templates_keep_their_weekdays() {
    let weekdays = |id: &str, table: &str, day: &str| {
        let mut s = new(id, "en", day);
        rows(
            &mut s,
            &format!(
                "GROUPBY(SELECTCOLUMNS('{table}', \"w\", WEEKDAY('{table}'[Date], 2)), [w], \
                 \"n\", COUNTX(CURRENTGROUP(), 1))"
            ),
        )
        .iter()
        .map(|r| (r["[w]"].as_i64().unwrap(), r["[n]"].as_i64().unwrap()))
        .collect::<std::collections::BTreeMap<_, _>>()
    };
    for (id, table) in [("plant", "Production"), ("care", "Visit"), ("support", "Ticket")] {
        let own = weekdays(id, table, DAYS[0]);
        for day in DAYS {
            assert_eq!(weekdays(id, table, day), own, "{id} {day}");
        }
    }
    // a plant that stops at the weekend
    assert!(!weekdays("plant", "Production", DAYS[2]).contains_key(&6));
}

#[test]
fn cohort_quarters_follow_the_data_with_their_colours() {
    for lang in ["en", "fr"] {
        for day in DAYS {
            let mut s = new("marketing-campaigns", lang, day);
            let last = *months(&mut s, "Performance", "Month").last().unwrap();
            let quarters = rows(
                &mut s,
                "SUMMARIZE('Lead cohort', 'Lead cohort'[Cohort quarter], 'Lead cohort'[Cohort quarter no])",
            );
            let report = serde_json::to_string(&s.report.as_ref().unwrap().pages).unwrap();
            let mut newest = 0;
            for q in &quarters {
                let name = q["Lead cohort[Cohort quarter]"].as_str().unwrap();
                let no = q["Lead cohort[Cohort quarter no]"].as_i64().unwrap();
                assert!(name.starts_with(&(no / 10).to_string()), "{name} {no}");
                assert!(name.ends_with(&(no % 10).to_string()), "{name} {no}");
                assert!(report.contains(name), "{day}: no colour for {name}");
                newest = newest.max(no / 10 * 12 + no % 10 * 3 - 1);
            }
            assert_eq!(quarters.len(), 4);
            // the newest cohort has five to seven months behind it, as its curve shows
            assert!((5..=7).contains(&(last - newest)), "{day}: {last} {newest}");
        }
    }
}

#[test]
fn every_table_says_what_to_put_in_it() {
    for id in bicraft_templates::ids() {
        let texts = |lang: &str| -> Vec<(String, String)> {
            let s = new(&id, lang, "2026-12-10");
            s.model
                .as_ref()
                .unwrap()
                .tables
                .iter()
                .map(|t| (t.name.clone(), t.description.clone().unwrap_or_default()))
                .collect()
        };
        let (en, fr) = (texts("en"), texts("fr"));
        assert_eq!(en.len(), fr.len(), "{id}");
        for ((table, e), (_, f)) in en.iter().zip(&fr) {
            assert!(
                !e.is_empty() && !f.is_empty() && e != f,
                "{id}, {table}: `{e}` `{f}`"
            );
        }
    }
}

/// In the language of the template, what a measure computes: who changes the template reads it in the
/// fields' tooltips and in Power BI Desktop's Properties pane.
#[test]
fn every_measure_says_what_it_computes() {
    for id in bicraft_templates::ids() {
        let texts = |lang: &str| -> Vec<(String, String)> {
            let s = new(&id, lang, "2026-12-10");
            let tables = &s.model.as_ref().unwrap().tables;
            tables
                .iter()
                .flat_map(|t| &t.measures)
                .map(|m| (m.name.clone(), m.description.clone().unwrap_or_default()))
                .collect()
        };
        let fr: std::collections::BTreeMap<String, String> = texts("fr").into_iter().collect();
        for (measure, e) in texts("en") {
            // (the one a visual's events make is named in the template's language)
            let told = fr
                .get(&measure)
                .or_else(|| fr.get(&measure.replace("Events by", "Événements par")));
            let f = told.map_or("", String::as_str);
            assert!(
                e.ends_with('.') && f.ends_with('.') && e != f,
                "{id}, [{measure}]: `{e}` `{f}`"
            );
        }
    }
}

/// The tables of facts of each template: emptied, the template has its lists and no data.
const FACTS: [(&str, &[&str]); 19] = [
    ("annual-letter", &["Account", "Sale", "Dividend"]),
    ("care", &["Visit", "Bed day", "Discharge"]),
    ("cash-flow", &["Invoice", "Cash flow"]),
    ("charity", &["Gift", "Grant", "Other income"]),
    ("city-air", &["Day"]),
    ("coffee", &["Lot", "Way"]),
    ("energy", &["Daily", "Weather"]),
    ("finance-pnl", &["Actuals", "Budget"]),
    ("marketing-campaigns", &["Performance", "Lead cohort"]),
    ("marathon", &["Finish", "Aim", "Stop", "Wave", "Entry"]),
    ("museum", &["Visit", "Member visit", "Team"]),
    ("people-analytics", &["Employee", "Engagement"]),
    ("plant", &["Production", "Downtime"]),
    ("project-portfolio", &["Cost", "Milestone", "Risk", "Project"]),
    ("retail", &["Sales"]),
    ("saas-metrics", &["MRR snapshot", "MRR movement"]),
    ("sales-pipeline", &["Opportunity", "Quota"]),
    ("supply-chain", &["Stock", "Weekly", "PO line"]),
    ("support", &["Ticket"]),
];

/// The texts of both pages of template `id` once its tables of facts are empty.
fn texts_without_data(id: &str, lang: &str, facts: &[&str]) -> Vec<String> {
    let mut s = new(id, lang, DAYS[0]);
    let batch = std::path::Path::new(crate::ENGINE).join(format!("../templates/templates/{id}/{lang}.json"));
    let batch: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(batch).unwrap()).unwrap();
    let mut emptied = 0;
    for c in &batch {
        let name = c["params"]["name"].as_str().unwrap_or_default();
        if c["command"] == "table.enter_data" && facts.contains(&name) {
            let columns = &c["params"]["columns"];
            run(
                &mut s,
                "table.enter_data",
                json!({"name": name, "columns": columns, "rows": [], "replace": true}),
            );
            emptied += 1;
        }
    }
    assert_eq!(emptied, facts.len(), "{id}: its tables of facts");
    let mut page = |page: usize| -> Vec<String> {
        let r = run(
            &mut s,
            "report.render",
            json!({"page": page, "system_fonts": false, "text_dump": true, "as_of": DAYS[0]}),
        );
        let texts = r["pages"][0]["texts"].as_array().unwrap();
        texts
            .iter()
            .map(|t| t["t"].as_str().unwrap().to_string())
            .collect()
    };
    [page(0), page(1)].concat()
}

/// A template whose tables hold no row yet (its reader is about to fill them) gives no verdict:
/// no rise or fall, no goal missed, no comparison with a year before the data.
#[test]
fn without_data_no_page_gives_a_verdict() {
    let check = |id: &str, lang: &str, facts: &[&str]| -> Vec<String> {
        let texts = texts_without_data(id, lang, facts);
        // a fall or a missed goal, a year before year 0, all of nothing (an axis' ticks have no decimals)
        let verdicts = ["▼", "ACT", "AGIR", "-1", "100.0%", "100,0 %"];
        texts
            .iter()
            .filter(|t| {
                let word = t.trim_matches([' ', ',', '.', ';', '(', ')']);
                verdicts.contains(&word) || word.starts_with("−100") || word.starts_with("-100")
            })
            .map(|t| format!("{id} {lang}: `{t}`"))
            .collect()
    };
    let errors: Vec<String> = std::thread::scope(|scope| {
        let runs: Vec<_> = ["en", "fr"]
            .into_iter()
            .map(|lang| {
                let check = &check;
                scope.spawn(move || {
                    FACTS
                        .iter()
                        .flat_map(|(id, facts)| check(id, lang, facts))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        runs.into_iter().flat_map(|r| r.join().unwrap()).collect()
    });
    assert!(errors.is_empty(), "{errors:#?}");
}

type Rows = Vec<Vec<Value>>;
/// What is made of a typed table (name, columns, rows); `None` leaves it as it is.
type Edit<'a> = &'a dyn Fn(&str, &[Value], &Rows) -> Option<Rows>;

/// Template `id` with the rows `edit` makes of its typed tables.
fn with_rows(id: &str, lang: &str, edit: Edit) -> (Session, Vec<String>) {
    // (the day after the data's end: its dates stay as they are written)
    let mut s = new(id, lang, "2026-12-10");
    let batch = std::path::Path::new(crate::ENGINE).join(format!("../templates/templates/{id}/{lang}.json"));
    let batch: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(batch).unwrap()).unwrap();
    let mut measures = Vec::new();
    for c in &batch {
        let name = c["params"]["name"].as_str().unwrap_or_default();
        if c["command"] == "measure.add" {
            measures.push(name.to_string());
        }
        if c["command"] != "table.enter_data" || c["params"]["rows"].is_null() {
            continue;
        }
        let columns = &c["params"]["columns"];
        let rows: Rows = serde_json::from_value(c["params"]["rows"].clone()).unwrap();
        if let Some(rows) = edit(name, columns.as_array().unwrap(), &rows) {
            run(
                &mut s,
                "table.enter_data",
                json!({"name": name, "columns": columns, "rows": rows, "replace": true}),
            );
        }
    }
    (s, measures)
}

/// What each measure of the template that gives a text says, with no filter.
fn sentences(s: &mut Session, measures: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for some in measures.chunks(20) {
        let of: Vec<String> = some
            .iter()
            .enumerate()
            .map(|(i, m)| format!("\"{i}\", [{}]", m.replace(']', "]]")))
            .collect();
        let row = rows(s, &format!("ROW({})", of.join(", ")));
        for (i, m) in some.iter().enumerate() {
            if let Some(t) = row[0][format!("[{i}]")].as_str() {
                out.push((m.clone(), t.to_string()));
            }
        }
    }
    out
}

/// Each number of `text` with the word after it.
fn counted(text: &str) -> Vec<(f64, String)> {
    let words: Vec<&str> = text.split([' ', '\u{a0}', '\u{202f}']).collect();
    words
        .windows(2)
        .filter_map(|w| {
            let n: f64 = w[0].replace(',', "").parse().ok()?;
            let word = w[1].trim_matches([',', '.', ';', ':', ')']);
            Some((n, word.to_string()))
        })
        .collect()
}

/// A template given one row says "1 person", "1 week": no plural after one (nor, in French, after none).
#[test]
fn one_row_is_told_in_the_singular() {
    const EN: &str = "people weeks days lines projects stores tickets ratings suppliers SKUs leavers wards beds \
        nights runners lots members invoices events deals shifts unpaid-invoices open-lines stores";
    const FR: &str = "personnes semaines jours lignes projets magasins fournisseurs articles départs services \
        lits nuits coureurs lots abonnés factures épisodes affaires équipes donateurs arrivées";
    let mut errors = Vec::new();
    for (id, facts) in FACTS {
        for (lang, plurals) in [("en", EN), ("fr", FR)] {
            let last = |name: &str, _: &[Value], rows: &Rows| -> Option<Rows> {
                let one = rows.last().into_iter().cloned().collect();
                facts.contains(&name).then_some(one)
            };
            let (mut s, measures) = with_rows(id, lang, &last);
            for (m, text) in sentences(&mut s, &measures) {
                for (n, word) in counted(&text) {
                    let single = n == 1.0 || (lang == "fr" && n == 0.0);
                    if single && plurals.split_whitespace().any(|p| p == word) {
                        errors.push(format!("{id} {lang} [{m}]: {text}"));
                    }
                }
            }
        }
    }
    assert!(errors.is_empty(), "{errors:#?}");
}

/// Amounts a thousand times larger are told in billions: "€6970.52M" ran out of its card.
#[test]
fn large_amounts_are_told_in_a_larger_unit() {
    let amounts = [
        "Amount", "Spend", "Cost", "MWh", "Revenue", "Budget", "value", "Quota", "MRR", "Actual", "Planned",
    ];
    let larger = |_: &str, columns: &[Value], rows: &Rows| -> Option<Rows> {
        let at: Vec<usize> = (0..columns.len())
            .filter(|i| {
                let c = &columns[*i];
                let name = c["name"].as_str().unwrap();
                ["number", "decimal", "whole"].contains(&c["type"].as_str().unwrap())
                    && amounts.iter().any(|a| name.contains(a))
                    && !name.contains('%')
            })
            .collect();
        let mut rows = rows.clone();
        for r in &mut rows {
            for i in &at {
                if let Some(x) = r[*i].as_f64() {
                    r[*i] = json!(x * 1000.0);
                }
            }
        }
        (!at.is_empty()).then_some(rows)
    };
    let mut errors = Vec::new();
    for id in [
        "project-portfolio",
        "energy",
        "marketing-campaigns",
        "finance-pnl",
        "retail",
        "cash-flow",
    ] {
        let (mut s, measures) = with_rows(id, "en", &larger);
        let told = sentences(&mut s, &measures);
        for (m, text) in &told {
            for word in text.split([' ', ';', ')', '(', '/']) {
                let word = word.trim_end_matches([',', '.']);
                let Some(n) = word.strip_suffix('M') else { continue };
                let n = n
                    .trim_start_matches(['€', '+', '−', '-', '▲', '▼'])
                    .replace(',', "");
                if n.parse::<f64>().is_ok_and(|n| n >= 1000.0) {
                    errors.push(format!("{id} [{m}]: {text}"));
                }
            }
        }
        assert!(
            told.iter().any(|(_, t)| t.contains('B')) || id == "cash-flow",
            "{id}: nothing in billions"
        );
    }
    assert!(errors.is_empty(), "{errors:#?}");
}

/// Names of eighty characters are cut inside the sentences that have one line or two, and the sentence
/// still has its figures.
#[test]
fn long_names_do_not_push_a_sentence_out() {
    let long = |table: &str, columns: &[Value], rows: &Rows| -> Option<Rows> {
        let i = columns.iter().position(|c| c["name"] == table)?;
        ["Ward", "Channel"].contains(&table).then(|| {
            let mut rows = rows.clone();
            for r in &mut rows {
                r[i] = json!(format!(
                    "{} {}",
                    r[i].as_str().unwrap(),
                    "of a long name ".repeat(5)
                ));
            }
            rows
        })
    };
    for (id, measure, most) in [
        ("care", "Stay leader text", 60),
        ("marketing-campaigns", "Mix standfirst", 200),
    ] {
        let (mut s, _) = with_rows(id, "en", &long);
        let (_, text) = sentences(&mut s, &[measure.to_string()]).remove(0);
        assert!(text.contains('…') && text.chars().count() < most, "{id}: {text}");
        assert!(!text.contains("  "), "{id}: a figure is missing: {text}");
    }
}

/// A help desk of 5,000 agents: the table lists them, where the page showed made-up rows.
#[test]
fn five_thousand_agents_are_listed() {
    let many = |table: &str, _: &[Value], rows: &Rows| -> Option<Rows> {
        match table {
            "Agent" => Some(
                (1..=5000)
                    .map(|i| vec![json!(i), json!(format!("Agent {i}"))])
                    .collect(),
            ),
            "Ticket" => {
                let mut rows = rows.clone();
                for (i, r) in rows.iter_mut().enumerate() {
                    r[5] = json!(i * 7919 % 5000 + 1);
                }
                Some(rows)
            }
            _ => None,
        }
    };
    let (mut s, _) = with_rows("support", "en", &many);
    let r = run(
        &mut s,
        "report.render",
        json!({"page": 1, "system_fonts": false, "as_of": "2026-12-10"}),
    );
    let visuals = r["pages"][0]["visuals"].as_array().unwrap();
    let table = visuals.iter().find(|v| v["type"] == "tableEx").unwrap();
    assert_eq!(
        (&table["status"], &table["rows"]),
        (&json!("drawn"), &json!(5000)),
        "{table}"
    );
}

/// Power BI Desktop gives its filter pane the theme's two first colours, and a field the name it has in the model: a template whose
/// colours do not read on each other gives the pane its own, and the French ones name their fields in French (G1493).
#[test]
fn desktop_reads_the_filter_pane_and_the_names_of_the_fields() {
    let mut named = 0;
    for id in bicraft_templates::ids() {
        for lang in ["en", "fr"] {
            let own = bicraft_templates::get(&id, Lang::En).unwrap().as_of;
            let mut s = new(&id, lang, &own);
            let theme = run(&mut s, "theme.get", json!({}));
            let theme = &theme["custom"]["theme"];
            let of = |v: &Value| v.as_str().map(hex);
            let pane = &theme["visualStyles"]["page"]["*"]["outspacePane"][0];
            let back = of(&pane["backgroundColor"]["solid"]["color"]).or(of(&theme["background"]));
            let ink = of(&pane["foregroundColor"]["solid"]["color"]).or(of(&theme["foreground"]));
            if let (Some(back), Some(ink)) = (back, ink) {
                assert!(contrast(back, ink) >= 4.5, "{id} {lang}: {ink:?} on {back:?}");
            }
            if lang == "en" {
                continue;
            }
            let said = run(&mut s, "translation.list", json!({"culture": "fr-FR"}));
            let said = said["translations"].as_array().unwrap();
            for v in s.report.as_ref().unwrap().pages.iter().flat_map(|p| &p.visuals) {
                for f in &v.fields {
                    let bicraft_report::FieldRef::Column { table, column } = &f.field else {
                        continue;
                    };
                    let object = json!({"table": table, "column": column});
                    let french = said
                        .iter()
                        .find(|t| t["object"] == object && t["property"] == "caption");
                    let Some(french) = french.and_then(|t| t["value"].as_str()).filter(|f| f != column)
                    else {
                        continue;
                    };
                    assert!(f.display_name.is_some(), "{id}: {table}[{column}] is {french}");
                    named += usize::from(f.display_name.is_some());
                }
            }
        }
    }
    assert!(named > 50, "{named}");
}
