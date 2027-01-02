//! The `identity.*` commands (docs/formats/visual-identity.md): one action puts an identity on every
//! BIcraft visual of the report and one undo takes it back, a saved report opens the same, a new
//! visual takes the identity by itself, and the plain look leaves no trace.

use std::collections::BTreeMap;

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A report with one of each of BIcraft's visuals.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(&mut s, "report.new", json!({}));
    let kinds = run(&mut s, "report.custom_visuals", json!({}))["bicraft"].clone();
    for v in kinds.as_array().unwrap() {
        add(&mut s, v["guid"].as_str().unwrap());
    }
    s
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

fn add(s: &mut Session, visual_type: &str) -> String {
    let page = page(s);
    let out = run(
        s,
        "visual.add",
        json!({"page": page, "visual_type": visual_type, "x": 0, "y": 0, "width": 400, "height": 300, "force": true}),
    );
    out["visual"].as_str().unwrap().to_string()
}

/// Each visual's identity as the renderer gets it, by name.
fn drawn(s: &mut Session) -> Vec<(String, Value)> {
    let snap = s.snapshot();
    snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["type"].as_str().is_some_and(|t| t.starts_with("bicraft")))
        .map(|v| (v["name"].as_str().unwrap().to_string(), v["identity"].clone()))
        .collect()
}

#[test]
fn one_action_dresses_the_report_and_one_undo_takes_it_back() {
    let mut s = session();
    let before = s.report.clone();
    let n = drawn(&mut s).len();
    let ours = run(&mut s, "report.custom_visuals", json!({}))["bicraft"].clone();
    assert_eq!(n, ours.as_array().unwrap().len());
    let out = run(&mut s, "identity.apply", json!({"name": "press"}));
    assert_eq!(
        (&out["identity"], &out["visuals"]),
        (&json!("Press"), &json!(n)),
        "{out}"
    );
    assert_eq!(out["warnings"], json!([]), "{out}");
    for (name, id) in drawn(&mut s) {
        assert_eq!(id["ground"]["color"], "#F4EFE4", "{name}: {id}");
        assert_eq!(id["title"]["show"], true, "{name}: {id}");
    }
    // a visual added afterwards has it without being told
    let new = add(&mut s, "bicraftHistogram");
    let all = drawn(&mut s);
    let id = &all.iter().find(|(v, _)| *v == new).unwrap().1;
    assert_eq!(id["fills"]["kind"], "hatched");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.report, before);
}

/// Another identity replaces the one before, and the plain look leaves the report as it was, its
/// own theme included.
#[test]
fn the_plain_look_leaves_no_trace() {
    for themed in [false, true] {
        let mut s = session();
        if themed {
            run(
                &mut s,
                "theme.set_colors",
                json!({"data_colors": ["#112233", "#445566"]}),
            );
            run(
                &mut s,
                "theme.set_visual_style",
                json!({"visual_type": "*", "object": "title", "property": "fontSize", "value": 15}),
            );
        }
        let theme = run(&mut s, "theme.get", json!({}))["custom"]["theme"].clone();
        let visuals = s.report.as_ref().unwrap().pages.clone();
        for name in ["Poster", "Night", "Comic"] {
            run(&mut s, "identity.apply", json!({"name": name}));
        }
        let all = drawn(&mut s);
        let snap = s.snapshot();
        let tiles = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        assert!(tiles.iter().all(|v| v["format"]["shadow"]["show"] == true));
        // (Poster's slanted bars went with Poster)
        assert!(all.iter().all(|(_, id)| id["bars"].is_null()
            || (id["bars"]["round"].as_f64() == Some(0.0) && id["bars"]["slant"].is_null())));
        run(&mut s, "identity.apply", json!({"name": "Plain"}));
        assert_eq!(run(&mut s, "theme.get", json!({}))["custom"]["theme"], theme);
        assert_eq!(s.report.as_ref().unwrap().pages, visuals);
        assert!(drawn(&mut s).iter().all(|(_, id)| id.is_null()));
        assert_eq!(run(&mut s, "identity.list", json!({}))["current"], Value::Null);
    }
}

#[test]
fn a_saved_report_opens_in_its_identity() {
    let dir = TempDir::new("identity-saved");
    for file in ["r.pbix", "r.pbip"] {
        let mut s = session();
        run(&mut s, "identity.apply", json!({"name": "Night"}));
        run(
            &mut s,
            "identity.save",
            json!({"name": "House", "settings": {"fills": {"kind": "bricks"}}}),
        );
        let before = drawn(&mut s);
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path}));
        // the files keep the visuals in the order of their names
        let by_name = |l: Vec<(String, Value)>| l.into_iter().collect::<BTreeMap<_, _>>();
        assert_eq!(by_name(drawn(&mut back)), by_name(before), "{file}");
        let list = run(&mut back, "identity.list", json!({}));
        assert_eq!(list["current"], "Night", "{file}");
        assert_eq!(list["identities"][0]["name"], "House", "{file}");
        // and the look can still be taken back
        run(&mut back, "identity.apply", json!({"name": "Plain"}));
        assert!(drawn(&mut back).iter().all(|(_, id)| id.is_null()), "{file}");
    }
}

/// The title a visual has of its own goes into its drawing, and comes back.
#[test]
fn a_visuals_own_title_moves_into_the_drawing() {
    let mut s = session();
    let p = page(&s);
    let all: Vec<String> = drawn(&mut s).into_iter().map(|(n, _)| n).collect();
    run(
        &mut s,
        "visual.set_title",
        json!({"page": p, "visual": all[0], "title": "Sales by city"}),
    );
    run(
        &mut s,
        "visual.set_title",
        json!({"page": p, "visual": all[1], "show": false}),
    );
    let before = s.report.as_ref().unwrap().pages.clone();
    run(&mut s, "identity.apply", json!({"name": "Poster"}));
    let snap = s.snapshot();
    let of = |name: &str| {
        let l = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        l.iter().find(|v| v["name"] == name).unwrap().clone()
    };
    let titled = of(&all[0]);
    assert_eq!(titled["identity"]["title"]["text"], "Sales by city");
    assert_eq!(
        titled["format"]["title"]["show"], false,
        "{}",
        titled["format"]["title"]
    );
    // a visual whose title is off has none in its drawing either
    assert_eq!(of(&all[1])["identity"]["title"]["show"], false);
    run(&mut s, "identity.apply", json!({"name": "Plain"}));
    assert_eq!(s.report.as_ref().unwrap().pages, before);
}

#[test]
fn a_visual_is_saved_as_an_identity_and_its_file_read_back() {
    let dir = TempDir::new("identity-file");
    let mut s = session();
    let p = page(&s);
    let names: Vec<String> = drawn(&mut s).into_iter().map(|(n, _)| n).collect();
    let settings = json!({"fills": {"kind": "bricks", "color1": "#AA3311"}, "ground": {"color": "#102030"}});
    run(
        &mut s,
        "identity.apply",
        json!({"settings": settings, "page": p, "visual": names[0]}),
    );
    let all = drawn(&mut s);
    assert_eq!(all[0].1, settings);
    assert!(all[1..].iter().all(|(_, id)| id.is_null()), "one visual alone");
    let saved = run(
        &mut s,
        "identity.save",
        json!({"name": "Walls", "page": p, "visual": names[0]}),
    );
    assert_eq!(saved["settings"], settings);
    let path = dir.join("walls.json");
    run(&mut s, "identity.export", json!({"name": "walls", "path": path}));
    assert!(
        s.execute("identity.export", &json!({"name": "walls", "path": path}))
            .is_err()
    );
    let mut other = session();
    let got = run(&mut other, "identity.import", json!({"path": path}));
    assert_eq!((&got["identity"], &got["settings"]), (&json!("Walls"), &settings));
    run(&mut other, "identity.apply", json!({"name": "Walls"}));
    assert!(
        drawn(&mut other)
            .iter()
            .all(|(_, id)| id["ground"]["color"] == "#102030")
    );
    run(&mut other, "identity.delete", json!({"name": "Walls"}));
    assert!(
        other
            .execute("identity.apply", &json!({"name": "Walls"}))
            .is_err()
    );
}

/// What is no identity is refused and changes nothing; a file's stray keys are told.
#[test]
fn what_is_no_identity_is_refused() {
    let dir = TempDir::new("identity-refused");
    let mut s = session();
    let before = s.report.clone();
    for (id, p) in [
        ("identity.apply", json!({})),
        ("identity.apply", json!({"name": "Nobody"})),
        (
            "identity.apply",
            json!({"settings": {"fills": {"kind": "stripes"}}}),
        ),
        (
            "identity.apply",
            json!({"settings": {"walls": {"color": "#112233"}}}),
        ),
        ("identity.apply", json!({"name": "Press", "page": "x"})),
        ("identity.save", json!({"name": "Press", "settings": {}})),
        ("identity.save", json!({"name": "Mine"})),
        ("identity.delete", json!({"name": "Press"})),
    ] {
        assert!(s.execute(id, &p).is_err(), "{id} {p}");
        assert_eq!(s.report, before, "{id} {p}");
    }
    for (text, reads) in [
        ("{}", false),
        ("[1", false),
        (r#"{"bicraft_identity": 9, "name": "a", "settings": {}}"#, false),
        (r#"{"bicraft_identity": 1, "name": "", "settings": {}}"#, false),
        (
            r##"{"bicraft_identity": 1, "name": "a", "settings": {"fills": {"color1": "#12345", "ink": "#123456"}, "x": 1}}"##,
            true,
        ),
    ] {
        let path = dir.join("i.json");
        std::fs::write(&path, text).unwrap();
        let got = s.execute("identity.import", &json!({"path": path}));
        assert_eq!(got.is_ok(), reads, "{text}: {got:?}");
        if let Ok(got) = got {
            assert_eq!(got["ignored"], json!(["fills.color1", "x"]));
            assert_eq!(got["settings"], json!({"fills": {"ink": "#123456"}}));
        }
    }
}

/// The other visuals take what a report theme has, unless they are left out.
#[test]
fn the_other_visuals_take_what_a_theme_has() {
    for others in [true, false] {
        let mut s = session();
        let p = page(&s);
        run(
            &mut s,
            "visual.add",
            json!({"page": p, "visual_type": "columnChart", "x": 0, "y": 0, "width": 300, "height": 200, "force": true}),
        );
        run(
            &mut s,
            "identity.apply",
            json!({"name": "Press", "others": others}),
        );
        let snap = s.snapshot();
        let v = snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["type"] == "columnChart")
            .unwrap()
            .clone();
        assert!(v["identity"].is_null());
        let ground = v["format"]["background"]["color"] == "#F4EFE4";
        assert_eq!(ground, others, "{}", v["format"]["background"]);
        assert_eq!(snap["report"]["theme"]["data_colors"][0] == "#1A1713", others);
        assert_eq!(snap["report"]["theme"]["foreground"] == "#3A342B", others);
        // the whole list of fonts, for a machine without the first
        let font = snap["report"]["identity"]["font"].as_str();
        assert_eq!(font.is_some_and(|f| f.contains("Gelasio")), others);
        // the page behind them all
        let back = snap["report"]["pages"][0]["background"].to_string();
        assert_eq!(back.contains("#F4EFE4"), others, "{back}");
    }
}

/// A title switched on in the pane takes the container's place, with its text; switched off, the
/// container's is back.
#[test]
fn one_title_is_drawn_when_the_pane_switches_it() {
    let mut s = session();
    let p = page(&s);
    let v = drawn(&mut s)[0].0.clone();
    run(
        &mut s,
        "visual.set_title",
        json!({"page": p, "visual": v, "title": "Sales by city"}),
    );
    let titles = |s: &mut Session| {
        let snap = s.snapshot();
        let l = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        let x = l.iter().find(|x| x["name"] == json!(v)).unwrap();
        (
            x["format"]["title"]["show"].clone(),
            x["identity"]["title"].clone(),
        )
    };
    let switch = |s: &mut Session, on: bool| {
        run(
            s,
            "visual.format",
            json!({"page": p, "visual": v, "objects": [{"object": "idTitle", "property": "show", "value": on}]}),
        );
    };
    switch(&mut s, true);
    assert_eq!(
        titles(&mut s),
        (json!(false), json!({"show": true, "text": "Sales by city"}))
    );
    switch(&mut s, false);
    let (container, drawing) = titles(&mut s);
    assert_ne!(container, json!(false));
    assert_eq!(drawing["show"], false);
}

/// The tiles of a page line up: ours and Power BI's own have one background, one outline and one shadow.
#[test]
fn every_tile_has_the_same_container() {
    for name in ["Comic", "Soft", "Night", "Poster"] {
        let mut s = session();
        let p = page(&s);
        run(
            &mut s,
            "visual.add",
            json!({"page": p, "visual_type": "donutChart", "x": 0, "y": 0, "width": 300, "height": 200, "force": true}),
        );
        run(&mut s, "identity.apply", json!({"name": name}));
        let snap = s.snapshot();
        let tiles = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        let of = |v: &Value| {
            let f = &v["format"];
            (f["background"].clone(), f["border"].clone(), f["shadow"].clone())
        };
        for v in tiles {
            assert_eq!(of(v), of(&tiles[0]), "{name}: {}", v["type"]);
        }
        assert_eq!(tiles[0]["format"]["border"]["show"], name != "Poster");
    }
}

/// A visual with an identity of its own draws its card alone, without the container the report's identity gives the others; what its
/// container said before is back with the next identity, and the outline is saved with its settings.
#[test]
fn a_visual_of_its_own_identity_leaves_the_reports_container() {
    let mut s = session();
    let p = page(&s);
    let name = drawn(&mut s)[0].0.clone();
    let own = json!([{"properties": {"show": {"expr": {"Literal": {"Value": "true"}}}}}]);
    let tile = |s: &mut Session| {
        let snap = s.snapshot();
        let all = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        let v = all.iter().find(|v| v["name"] == name.as_str()).unwrap();
        (
            v["format"]["border"]["show"].clone(),
            v["format"]["shadow"].clone(),
        )
    };
    let held = |s: &Session| {
        let v = s.report.as_ref().unwrap().pages[0].visuals.iter();
        let v = v.clone().find(|v| v.name == name).unwrap();
        v.visual_extra.get("visualContainerObjects").cloned()
    };
    let of = |s: &mut Session| {
        let all = &mut s.report.as_mut().unwrap().pages[0].visuals;
        let v = all.iter_mut().find(|v| v.name == name).unwrap();
        v.visual_extra
            .insert("visualContainerObjects".into(), json!({"border": own.clone()}));
    };
    of(&mut s);
    run(&mut s, "identity.apply", json!({"name": "Comic"}));
    let framed = tile(&mut s);
    assert_eq!(framed.1["show"], true);
    run(
        &mut s,
        "identity.apply",
        json!({"name": "Soft", "page": p, "visual": name}),
    );
    let alone = tile(&mut s);
    assert_eq!(alone.0, false);
    assert_ne!(alone.1["show"], true);
    let kept = run(
        &mut s,
        "identity.save",
        json!({"name": "Mine", "page": p, "visual": name}),
    );
    assert_eq!(kept["settings"]["ground"]["shadow"], "soft", "{kept}");
    // plain, it is a tile as the others
    run(
        &mut s,
        "identity.apply",
        json!({"name": "Plain", "page": p, "visual": name}),
    );
    assert_eq!(tile(&mut s), framed);
    run(
        &mut s,
        "identity.apply",
        json!({"name": "Soft", "page": p, "visual": name}),
    );
    run(&mut s, "identity.apply", json!({"name": "Plain"}));
    let back = held(&s).unwrap();
    assert_eq!(back["border"], own);
    for object in ["background", "dropShadow", "padding"] {
        assert!(back[object].is_null(), "{back}");
    }
}

/// The first settings of `object` a visual holds itself, or `null`.
fn own(s: &Session, visual: &str, object: &str) -> Value {
    let v = s.report.as_ref().unwrap().pages[0]
        .visuals
        .iter()
        .find(|v| v.name == visual);
    v.unwrap()
        .visual_extra
        .get("objects")
        .map_or(Value::Null, |o| o[object][0]["properties"].clone())
}

/// Power BI gives our visuals the base theme's legend, axis labels and gridlines as if the report had set them: an
/// identity says its own by the same settings, and takes them away when it goes; what the author set stays.
#[test]
fn an_identity_wins_over_the_base_theme() {
    let night = json!({"ground": {"color": "#17211E", "grid": "none"}, "names": {"color": "#F3EFE4"}, "values": {"color": "#F3EFE4"}});
    let mut s = session();
    let p = page(&s);
    let kinds: Vec<(String, String)> = s.report.as_ref().unwrap().pages[0]
        .visuals
        .iter()
        .map(|v| (v.name.clone(), v.visual_type.clone().unwrap()))
        .collect();
    let of = |kind: &str| kinds.iter().find(|(_, t)| t.starts_with(kind)).unwrap().0.clone();
    let (mekko, ring) = (of("bicraftMarimekko"), of("bicraftRing"));
    let before = s.report.clone();
    // the whole report: in its theme, under each of our visuals
    run(&mut s, "identity.apply", json!({"settings": night}));
    let theme = run(&mut s, "theme.get", json!({})).to_string();
    for said in [
        "\"gridlineShow\":false",
        "\"position\":\"Top\"",
        "\"labelColor\":{\"solid\":{\"color\":\"#F3EFE4\"}}",
    ] {
        assert!(theme.contains(said), "{said}: {theme}");
    }
    // (a place the ring chooses by itself cannot be said by a theme)
    assert!(own(&s, &ring, "legend")["position"].to_string().contains("Auto"));
    run(&mut s, "identity.apply", json!({"name": "Plain"}));
    assert_eq!(s.report.as_ref().unwrap().pages, before.as_ref().unwrap().pages);
    // one visual: in itself, but what it sets already
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": mekko, "objects": [{"object": "legend", "property": "position", "value": "Left"}]}),
    );
    let set = s.report.clone();
    for v in [&mekko, &ring] {
        run(
            &mut s,
            "identity.apply",
            json!({"page": p, "visual": v, "settings": night}),
        );
    }
    assert!(own(&s, &mekko, "legend")["position"].to_string().contains("Left"));
    assert!(own(&s, &ring, "legend")["position"].to_string().contains("Auto"));
    for axis in ["valueAxis", "categoryAxis"] {
        let color = own(&s, &mekko, axis)["labelColor"].to_string();
        assert!(color.contains("#F3EFE4"), "{axis}: {color}");
    }
    assert!(
        own(&s, &mekko, "valueAxis")["gridlineShow"]
            .to_string()
            .contains("false")
    );
    for v in [&mekko, &ring] {
        run(
            &mut s,
            "identity.apply",
            json!({"page": p, "visual": v, "name": "Plain"}),
        );
    }
    assert_eq!(s.report.as_ref().unwrap().pages, set.as_ref().unwrap().pages);
}

/// A visual's title that an identity put in its drawing is the container's again once the identity goes, by whichever way it came and
/// went; a title its author had hidden stays hidden.
#[test]
fn a_title_comes_back_when_the_identity_that_hid_it_goes() {
    let by_command = |name: &str, p: &str, v: Option<&str>| {
        let mut o = json!({"name": name});
        if let Some(v) = v {
            o["page"] = json!(p);
            o["visual"] = json!(v);
        }
        ("identity.apply", o)
    };
    let by_pane = |on: bool, p: &str, v: &str| {
        let of = json!([{"object": "idTitle", "property": "show", "value": on}]);
        ("visual.format", json!({"page": p, "visual": v, "objects": of}))
    };
    let mut s = session();
    let p = page(&s);
    for (v, _) in drawn(&mut s) {
        for title in [
            json!({"title": "Sales by city"}),
            json!({"show": true}),
            json!({"show": false}),
        ] {
            run(&mut s, "visual.set_title", s_title(&p, &v, &title));
            let held = |s: &Session| {
                let all = &s.report.as_ref().unwrap().pages[0].visuals;
                let v = all.iter().find(|x| x.name == v).unwrap();
                v.visual_extra["visualContainerObjects"]["title"].clone()
            };
            let before = held(&s);
            let one = Some(v.as_str());
            for steps in [
                vec![by_command("Poster", &p, one), by_command("Plain", &p, one)],
                vec![by_command("Poster", &p, one), by_command("Plain", &p, None)],
                vec![
                    by_command("Poster", &p, None),
                    by_command("Press", &p, one),
                    by_command("Plain", &p, None),
                ],
                vec![
                    by_command("Press", &p, one),
                    by_command("Poster", &p, one),
                    by_command("Plain", &p, one),
                ],
                vec![by_pane(true, &p, &v), by_command("Plain", &p, None)],
                vec![
                    by_pane(true, &p, &v),
                    by_pane(true, &p, &v),
                    by_pane(false, &p, &v),
                    by_command("Plain", &p, one),
                ],
            ] {
                let told = json!(steps.iter().map(|(_, p)| p).collect::<Vec<_>>());
                for (id, params) in steps {
                    run(&mut s, id, params);
                }
                assert_eq!(held(&s), before, "{title}: {told}");
            }
        }
    }
}

fn s_title(page: &str, visual: &str, title: &Value) -> Value {
    let mut t = json!({"page": page, "visual": visual});
    for (k, x) in title.as_object().unwrap() {
        t[k] = x.clone();
    }
    t
}

/// Under the report's identity, a visual made plain again keeps one title, with its words.
#[test]
fn a_plain_visual_under_the_reports_identity_keeps_the_words_of_its_title() {
    let mut s = session();
    let p = page(&s);
    let v = drawn(&mut s)[0].0.clone();
    let title = json!({"page": p, "visual": v, "title": "Sales by city"});
    run(&mut s, "visual.set_title", title);
    run(&mut s, "identity.apply", json!({"name": "Poster"}));
    let one = |s: &mut Session| {
        let snap = s.snapshot();
        let l = snap["report"]["pages"][0]["visuals"].as_array().unwrap().clone();
        let x = l.into_iter().find(|x| x["name"] == json!(v)).unwrap();
        (
            x["format"]["title"]["show"].clone(),
            x["identity"]["title"]["text"].clone(),
        )
    };
    let told = (json!(false), json!("Sales by city"));
    assert_eq!(one(&mut s), told);
    run(
        &mut s,
        "identity.apply",
        json!({"name": "Plain", "page": p, "visual": v}),
    );
    assert_eq!(one(&mut s), told);
}

/// A copy of a visual whose title went into the drawing has its own back too.
#[test]
fn a_copied_visual_has_its_title_back() {
    let mut s = session();
    let p = page(&s);
    let v = drawn(&mut s)[0].0.clone();
    let title = json!({"page": p, "visual": v, "title": "Sales by city"});
    run(&mut s, "visual.set_title", title);
    run(
        &mut s,
        "identity.apply",
        json!({"name": "Poster", "page": p, "visual": v}),
    );
    let before: Vec<String> = drawn(&mut s).into_iter().map(|(n, _)| n).collect();
    run(&mut s, "visual.duplicate", json!({"page": p, "visual": v}));
    let copy = drawn(&mut s)
        .into_iter()
        .map(|(n, _)| n)
        .find(|n| !before.contains(n))
        .unwrap();
    run(&mut s, "identity.apply", json!({"name": "Plain"}));
    let all = &s.report.as_ref().unwrap().pages[0].visuals;
    let held = |name: &str| {
        let v = all.iter().find(|x| x.name == name).unwrap();
        v.visual_extra["visualContainerObjects"]["title"].clone()
    };
    for name in [&v, &copy] {
        let title = held(name).to_string();
        assert!(
            title.contains("Sales by city") && !title.contains("false"),
            "{title}"
        );
    }
}
