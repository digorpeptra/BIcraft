//! The pictures of maps and of BIcraft's visuals in a workspace's HTML page (G92): asked for by the
//! page, drawn from the view's own snapshot, served to that view alone.

use super::*;

/// The visuals of `p`'s snapshot that have a picture, each with its type and its picture.
fn drawn(a: SocketAddr, auth: &str, p: &Page) -> Vec<(String, Value)> {
    for _ in 0..100 {
        let path = format!("/w/a/view/api/state?v={}&drawn=1", p.vid);
        let r = request(a, "GET", &path, auth, b"");
        assert_eq!(r.status, 200, "{}", r.text());
        let snap = r.json();
        let pages = snap["report"]["pages"].as_array().unwrap();
        let visuals: Vec<Value> = pages
            .iter()
            .flat_map(|p| p["visuals"].as_array().unwrap().clone())
            .collect();
        if visuals.len() == 2 && visuals.iter().all(|v| v["data"]["status"] == "ok") {
            return visuals
                .iter()
                .filter(|v| v["drawing"].is_object())
                .map(|v| (v["type"].as_str().unwrap().to_string(), v["drawing"].clone()))
                .collect();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the visuals never got their data");
}

#[test]
fn a_workspaces_html_page_has_the_pictures_of_its_maps() {
    let t = tokens();
    let dir = workspace("viewer-drawings");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (rd, rd2) = (bearer(&t.reader), bearer(&t.reader2));
    let towns = r#"#table({"Town", "Amount"}, {{"Paris", 100}, {"Lyon", 50}, {"Nice", 5}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": towns}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Town", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
        (
            "visual.add",
            json!({"page": "Main", "visual_type": "map", "x": 0, "y": 0, "width": 400, "height": 300,
                   "fields": [{"role": "Category", "field": "Sales[Town]"}, {"role": "Size", "field": "[Total]"}]}),
        ),
        (
            "visual.add",
            json!({"page": "Main", "visual_type": "card", "x": 400, "y": 0, "width": 100, "height": 100,
                   "fields": [{"role": "Values", "field": "[Total]"}]}),
        ),
        ("file.save_as", json!({"path": "shop.pbip"})),
    ] {
        run(a, &t.editor, id, p);
    }
    let p = page(a, &rd);
    // the app's own view asks for none
    assert!(!state(a, &rd, &p).to_string().contains("\"drawing\""));
    let got = drawn(a, &rd, &p);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].0, "map");
    let hits = got[0].1["hits"].as_array().unwrap();
    assert!(
        hits.iter().filter(|h| h["action"]["action"] == "select").count() >= 3,
        "{hits:?}"
    );
    let image = |auth: &str, p: &Page| {
        let id = got[0].1["asset"].as_str().unwrap();
        request(
            a,
            "GET",
            &format!("/w/a/view/api/asset/{id}?v={}", p.vid),
            auth,
            b"",
        )
    };
    let png = image(&rd, &p);
    assert_eq!(png.status, 200);
    assert!(png.body.starts_with(b"\x89PNG"));
    // asked again, the kept snapshot has it still; another reader's view does not
    assert_eq!(drawn(a, &rd, &p), got);
    // (nor does the kept snapshot give them to who does not ask, or none to who does)
    assert!(!state(a, &rd, &p).to_string().contains("\"drawing\""));
    assert_eq!(drawn(a, &rd, &p), got);
    assert_eq!(image(&rd, &p).status, 200);
    let other = page(a, &rd2);
    let _ = state(a, &rd2, &other);
    assert_eq!(image(&rd2, &other).status, 404);
}
