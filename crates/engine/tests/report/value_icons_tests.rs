//! `visual.icons` and `visual.propose_icons` (docs/formats/visual-identity.md, "Icons"): the choice goes with
//! the value through a saved file, an identity and one undo; icons proposed in the reader's words change
//! nothing by themselves; a column names them; what cannot be drawn is refused and leaves the report as it was.

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::patterns_tests::{apart, in_chromium, script_of};
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The package of BIcraft's ring.
fn ring(s: &mut Session) -> String {
    let kinds = run(s, "report.custom_visuals", json!({}))["bicraft"].clone();
    let mut all = kinds.as_array().unwrap().iter();
    let ring = all.find_map(|v| v["guid"].as_str().filter(|g| g.contains("Ring")));
    ring.unwrap().to_string()
}

/// A ring of energies, with a column that names an icon for each: its page and name.
fn session() -> (Session, String, String) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Power"}));
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Power", "columns": [
            {"name": "Energy", "type": "string"}, {"name": "Share", "type": "int64"},
            {"name": "Icon", "type": "string"}],
            "rows": [["Wind", 35, "wind"], ["Solaire", 25, "sun"], ["Wasserkraft", 22, "no-such-icon"], ["Zeta", 18, null]]}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Power", "name": "Production", "expression": "SUM(Power[Share])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let guid = ring(&mut s);
    let out = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": guid, "x": 0, "y": 0, "width": 460, "height": 300,
               "fields": [{"role": "category", "field": "Power[Energy]"}, {"role": "value", "field": "[Production]"}]}),
    );
    let visual = out["visual"].as_str().unwrap().to_string();
    (s, page, visual)
}

fn icons_of(s: &mut Session, visual: &str) -> Value {
    let snap = s.snapshot();
    let l = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    let v = l.iter().find(|v| v["name"] == visual).unwrap();
    let mut i = v["identity"]["icons"].clone();
    if let Some(t) = i["list"].as_str() {
        i["list"] = serde_json::from_str(t).unwrap();
    }
    i
}

#[test]
fn icons_are_proposed_and_put_only_when_asked() {
    let (mut s, page, visual) = session();
    let on = |more: Value| {
        let mut p = json!({"page": page, "visual": visual});
        for (k, v) in more.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    let got = run(&mut s, "visual.propose_icons", on(json!({})));
    assert_eq!(
        got["icons"],
        json!({"Wind": "wind", "Solaire": "sun", "Wasserkraft": "droplets"})
    );
    assert_eq!(got["without"], json!(["Zeta"]));
    assert!(icons_of(&mut s, &visual).is_null(), "nothing is put");
    run(
        &mut s,
        "visual.icons",
        on(json!({"values": got["icons"], "size": 180, "ink": "mark"})),
    );
    let i = icons_of(&mut s, &visual);
    assert_eq!(i["size"], json!(180.0));
    assert_eq!(i["list"]["of"]["Solaire"]["icon"], "sun");
    // only the drawings in use go with the report, with their licence
    assert_eq!(i["list"]["art"].as_object().unwrap().len(), 3);
    assert!(i["list"]["licence"].as_str().unwrap().contains("ISC"));
    // what is not given stays, a value takes another icon, one loses its own
    run(
        &mut s,
        "visual.icons",
        on(
            json!({"values": {"wind": {"icon": "fan", "color": "#0a84ff"}, "Solaire": null}, "others": "circle-dot"}),
        ),
    );
    let i = icons_of(&mut s, &visual);
    assert_eq!(
        i["list"]["of"],
        json!({"Wasserkraft": {"icon": "droplets"}, "wind": {"icon": "fan", "color": "#0A84FF"}})
    );
    assert_eq!(
        (&i["size"], &i["list"]["others"]["icon"]),
        (&json!(180.0), &json!("circle-dot"))
    );
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(
        icons_of(&mut s, &visual)["list"]["of"]["Solaire"]["icon"],
        "sun",
        "one undo"
    );
    // an identity put on the report leaves them, and does not carry them
    run(&mut s, "identity.apply", json!({"name": "Press"}));
    assert_eq!(icons_of(&mut s, &visual)["list"]["of"]["Wind"]["icon"], "wind");
    run(&mut s, "identity.save", on(json!({"name": "Mine"})));
    let l = run(&mut s, "identity.list", json!({}));
    let mine = l["identities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "Mine")
        .unwrap();
    assert!(mine["settings"]["icons"].is_null(), "{mine}");
    // saved and opened again
    let dir = TempDir::new("value-icons");
    let path = dir.path().join("power.pbix");
    run(&mut s, "file.save_as", json!({"path": path.to_str().unwrap()}));
    let mut t = Session::new();
    run(&mut t, "file.open", json!({"path": path.to_str().unwrap()}));
    assert_eq!(
        icons_of(&mut t, &visual)["list"]["of"],
        icons_of(&mut s, &visual)["list"]["of"]
    );
    // and all taken away
    run(&mut s, "visual.icons", on(json!({"clear": true})));
    assert!(icons_of(&mut s, &visual).is_null());
}

/// An image of one's own is an icon too: kept once with those of the fills, renamed with the visual that is
/// pasted elsewhere, refused when nobody gave it.
#[test]
fn an_image_of_ones_own_is_an_icon() {
    let (mut s, page, visual) = session();
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="12" fill="#0A84FF"/></svg>"##;
    let bad = json!({"page": page, "visual": visual, "values": {"Wind": {"image": "mill"}}});
    let e = s.execute("visual.icons", &bad).unwrap_err().to_string();
    assert!(e.contains("mill"), "{e}");
    let data = {
        use std::fmt::Write;
        let mut url = String::new();
        let abc = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        for c in svg.as_bytes().chunks(3) {
            let n = c.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b)) << (8 * (3 - c.len()));
            for i in 0..4 {
                let d = if i <= c.len() {
                    char::from(abc[(n >> (18 - 6 * i)) as usize & 63])
                } else {
                    '='
                };
                write!(url, "{d}").unwrap();
            }
        }
        url
    };
    run(
        &mut s,
        "visual.icons",
        json!({"page": page, "visual": visual, "values": {"Wind": {"image": "mill.svg"}, "Solaire": "sun"},
               "image_data": [{"name": "mill.svg", "data": data}]}),
    );
    let i = icons_of(&mut s, &visual);
    assert_eq!(i["list"]["of"]["Wind"], json!({"image": "mill"}));
    let l = run(&mut s, "identity.list", json!({}));
    assert_eq!(
        (&l["images"][0]["name"], &l["images"][0]["used"]),
        (&json!("mill"), &json!(true))
    );
    let snap = s.snapshot();
    let v = &snap["report"]["pages"][0]["visuals"][0]["identity"]["images"]["mill"];
    assert!(v["w"].as_f64().is_some_and(|w| w >= 32.0), "{v}");
}

#[test]
fn a_column_names_the_icons() {
    let (mut s, page, visual) = session();
    let got = run(
        &mut s,
        "visual.icons",
        json!({"page": page, "visual": visual, "column": "Power[Icon]"}),
    );
    assert_eq!(
        got["icons"]["of"],
        json!({"Wind": {"icon": "wind", "column": true}, "Solaire": {"icon": "sun", "column": true}})
    );
    assert_eq!(got["unknown"], json!(["no-such-icon"]));
}

/// The column is read again when the data is: a value takes its new icon, one chosen by hand keeps it.
#[test]
fn a_refresh_reads_the_icons_of_the_column_again() {
    let dir = TempDir::new("value-icons-refresh");
    let csv = dir.path().join("power.csv");
    let write = |rows: &str| std::fs::write(&csv, format!("Energy,Share,Icon\n{rows}")).unwrap();
    write("Wind,35,wind\nSolar,25,sun\nHydro,22,droplets\n");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Power"}));
    let m = format!(
        "let t = Table.PromoteHeaders(Csv.Document(File.Contents(\"{}\"))) in Table.TransformColumnTypes(t, {{{{\"Share\", Int64.Type}}}})",
        csv.display()
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Power", "m": m, "data_root": dir.path()}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let guid = ring(&mut s);
    let out = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": guid, "x": 0, "y": 0, "width": 460, "height": 300,
               "fields": [{"role": "category", "field": "Power[Energy]"}, {"role": "value", "field": "Sum(Power[Share])"}]}),
    );
    let visual = out["visual"].as_str().unwrap().to_string();
    let on = |more: Value| {
        let mut p = more;
        (p["page"], p["visual"]) = (json!(page), json!(visual));
        p
    };
    run(&mut s, "visual.icons", on(json!({"column": "Power[Icon]"})));
    run(&mut s, "visual.icons", on(json!({"values": {"Hydro": "flame"}})));
    let path = dir.path().join("Power.pbip");
    run(
        &mut s,
        "file.save_as",
        json!({"path": path, "format": "pbip-tmdl"}),
    );
    let icon = |s: &mut Session, value: &str| {
        icons_of(s, &visual)["list"]["of"][value]["icon"]
            .as_str()
            .map(str::to_string)
    };
    write("Wind,35,fan\nHydro,22,droplets\nCoal,9,factory\n");
    let out = run(&mut s, "model.refresh", json!({}));
    assert_eq!(out["icons"], 1, "{out}");
    assert_eq!(icon(&mut s, "Wind").as_deref(), Some("fan"));
    assert_eq!(icon(&mut s, "Coal").as_deref(), Some("factory"));
    assert_eq!(icon(&mut s, "Solar"), None, "no longer a value");
    assert_eq!(icon(&mut s, "Hydro").as_deref(), Some("flame"), "chosen by hand");
    let art = icons_of(&mut s, &visual)["list"]["art"].clone();
    assert!(art.get("fan").is_some() && art.get("sun").is_none(), "{art}");
    // let go, the column is read no more
    run(
        &mut s,
        "visual.icons",
        on(json!({"column": null, "others": "circle"})),
    );
    write("Wind,35,wind\n");
    let out = run(&mut s, "model.refresh", json!({}));
    assert!(out.get("icons").is_none(), "{out}");
    assert_eq!(icon(&mut s, "Wind").as_deref(), Some("fan"));
}

#[test]
fn what_cannot_be_drawn_is_refused() {
    let (mut s, page, visual) = session();
    let before = s.snapshot()["report"].clone();
    let cards = run(&mut s, "report.custom_visuals", json!({}))["bicraft"].clone();
    for (bad, why) in [
        (json!({"values": {"Wind": "no-such-icon"}}), "no-such-icon"),
        (
            json!({"values": {"Wind": {"icon": "wind", "color": "red"}}}),
            "color",
        ),
        (json!({"values": ["wind"]}), "values"),
        (json!({"others": 5}), "others"),
        (
            json!({"rules": [{"if": "over", "icon": "arrow-up"}]}),
            "rules[0].n",
        ),
        (
            json!({"rules": [{"if": "about", "n": 1, "icon": "arrow-up"}]}),
            "rules[0].if",
        ),
        (
            json!({"rules": [{"if": "between", "n": 1, "icon": "arrow-up"}]}),
            "rules[0].to",
        ),
        (json!({"place": "somewhere"}), "place"),
        (json!({"repeat": 10}), "repeat"),
        (json!({"column": "[Production]"}), "not a column"),
        (json!({"column": "Power[Share]"}), "name of an icon"),
        (json!({"colour": "#FFFFFF"}), "colour"),
    ] {
        let mut p = json!({"page": page, "visual": visual});
        for (k, v) in bad.as_object().unwrap() {
            p[k] = v.clone();
        }
        let e = s.execute("visual.icons", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{bad}: {e}");
    }
    assert_eq!(s.snapshot()["report"], before, "nothing has changed");
    // a visual without named values, and one of Power BI's own
    let calendar = cards
        .as_array()
        .unwrap()
        .iter()
        .find_map(|v| v["guid"].as_str().filter(|g| g.contains("Calendar")))
        .unwrap()
        .to_string();
    for (kind, why) in [
        (calendar.as_str(), "no value with a name"),
        ("clusteredColumnChart", "conditional formatting"),
    ] {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": kind, "x": 0, "y": 320, "width": 300, "height": 200, "force": true}),
        );
        let e = s
            .execute(
                "visual.icons",
                &json!({"page": page, "visual": v["visual"], "others": "sun"}),
            )
            .unwrap_err()
            .to_string();
        assert!(e.contains(why), "{e}");
    }
}

/// The icons drawn by the renderer and by the packaged visuals in Chromium, in each place: the same picture.
/// `BICRAFT_ICON_SHOTS=DIR` keeps both.
#[test]
fn the_packaged_visuals_draw_the_icons_as_the_renderer() {
    let dir = TempDir::new("icons-chromium");
    let (mut cases, mut ours) = (Vec::new(), Vec::new());
    let rules = json!([{"if": "over", "n": 30, "icon": "arrow-up", "color": "#1A7F37"}, {"if": "under", "n": 20, "icon": "triangle-alert"}]);
    for (kind, name, set) in [
        (
            "bicraftRing",
            "before",
            json!({"size": 170, "ink": "mark", "rules": rules}),
        ),
        ("bicraftRing", "inside", json!({"place": "inside", "size": 220})),
        (
            "bicraftRing",
            "disc",
            json!({"place": "after", "size": 200, "disc": true, "ink": "mark"}),
        ),
        (
            "bicraftBullet",
            "instead",
            json!({"place": "instead", "size": 200}),
        ),
        ("bicraftBullet", "bars", json!({"repeat": 5, "ink": "mark"})),
        ("bicraftCard", "cards", json!({"size": 150})),
        (
            "bicraftListSlicer",
            "list",
            json!({"size": 150, "ink": "own", "color": "#B4530A"}),
        ),
    ] {
        let (mut s, page, old) = session();
        run(&mut s, "visual.remove", json!({"page": page, "visual": old}));
        let (cat, val) = match kind {
            "bicraftListSlicer" => ("field", None),
            "bicraftCard" => ("category", Some("values")),
            _ => ("category", Some("value")),
        };
        let mut fields = vec![json!({"role": cat, "field": "Power[Energy]"})];
        fields.extend(val.map(|r| json!({"role": r, "field": "[Production]"})));
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": kind, "x": 0, "y": 0, "width": 600, "height": 400, "fields": fields}),
        );
        let guid = {
            let l = &s.report.as_ref().unwrap().pages[0].visuals;
            l[0].visual_type.clone().unwrap()
        };
        let mut p = json!({"page": page, "visual": v["visual"],
                           "values": {"Wind": "wind", "Solaire": "sun", "Wasserkraft": "droplets", "Zeta": "flame"}});
        for (k, x) in set.as_object().unwrap() {
            p[k] = x.clone();
        }
        run(&mut s, "visual.icons", p);
        run(
            &mut s,
            "visual.format",
            json!({"page": page, "visual": v["visual"], "padding": 0, "border": false}),
        );
        run(
            &mut s,
            "visual.set_title",
            json!({"page": page, "visual": v["visual"], "title": {"show": false}}),
        );
        run(
            &mut s,
            "page.format",
            json!({"page": page, "size": "custom", "width": 600, "height": 400}),
        );
        let out = dir.join(format!("{kind}-{name}-renderer.png"));
        run(
            &mut s,
            "report.render",
            json!({"page": 0, "out": out, "scale": 2, "badges": false}),
        );
        let snap = s.snapshot();
        let icons = snap["report"]["pages"][0]["visuals"][0]["identity"]["icons"].clone();
        assert!(icons["list"].is_string(), "{icons}");
        // (in the order a report asks them)
        let names = ["Solaire", "Wasserkraft", "Wind", "Zeta"];
        let vals = val.map(|r| json!(["Production", r, [25, 22, 35, 18]]));
        // (the second without its icons: the first must be the nearer of the two to the renderer's)
        for (objects, end) in [(json!({"idIcons": icons}), "chromium"), (json!({}), "none")] {
            cases.push(
                json!({"guid": guid, "js": script_of(&s, &guid), "w": 600, "h": 400, "scale": 2,
                "cats": [["Energy", cat, names]], "vals": vals.iter().collect::<Vec<_>>(), "objects": objects,
                "out": dir.join(format!("{kind}-{name}-{end}.png"))}),
            );
        }
        ours.push((format!("{kind} {name}"), out));
    }
    let Some(theirs) = in_chromium(&dir, &cases) else {
        return;
    };
    let shots = std::env::var("BICRAFT_ICON_SHOTS")
        .ok()
        .map(std::path::PathBuf::from);
    let mut wrong = Vec::new();
    for ((name, file), t) in ours.iter().zip(theirs.chunks(2)) {
        let [t, without] = t else { panic!("{name}") };
        assert!(t["wrong"] == json!([]) && t["asked"] == json!([]), "{name}: {t}");
        let read = |p: &std::path::Path| tiny_skia::Pixmap::decode_png(&std::fs::read(p).unwrap()).unwrap();
        let theirs = std::path::PathBuf::from(t["png"].as_str().unwrap());
        if let Some(d) = &shots {
            for p in [file, &theirs] {
                std::fs::copy(p, d.join(p.file_name().unwrap())).unwrap();
            }
        }
        let far = apart(&read(&theirs), &read(file), 8);
        let without = std::path::PathBuf::from(without["png"].as_str().unwrap());
        let without = apart(&read(&without), &read(file), 8);
        eprintln!(
            "{name}: {:.1} % of the blocks apart, {:.1} % without icons",
            far * 100.0,
            without * 100.0
        );
        if far > 0.03 || far >= without {
            wrong.push(format!("{name}: {:.1} %", far * 100.0));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}
