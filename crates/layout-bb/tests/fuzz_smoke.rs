//! Fuzz smoke test (M7.3): mutated legacy layouts must give `Err` or a report, never a panic, a
//! hang or an unbounded allocation; a read report written back must read again. Mirrors the
//! `layout_read` cargo-fuzz target (docs/dev/checks.md, "The smoke tests").

#[test]
fn layout_read() {
    let card = r#"{\"name\":\"v1\",\"layouts\":[{\"id\":0,\"position\":{\"x\":1.0,\"y\":2.0,\"z\":0.0,\"width\":100.0,\"height\":50.0}},{\"id\":1,\"position\":{\"x\":0.0,\"y\":0.0,\"z\":0.0,\"width\":300.0,\"height\":90.0}}],\"singleVisual\":{\"visualType\":\"card\",\"projections\":{\"Values\":[{\"queryRef\":\"T.M\"}]},\"prototypeQuery\":{\"Version\":2,\"From\":[{\"Name\":\"t\",\"Entity\":\"T\",\"Type\":0}],\"Select\":[{\"Measure\":{\"Expression\":{\"SourceRef\":{\"Source\":\"t\"}},\"Property\":\"M\"},\"Name\":\"T.M\"}],\"OrderBy\":[{\"Direction\":2,\"Expression\":{\"Measure\":{\"Expression\":{\"SourceRef\":{\"Source\":\"t\"}},\"Property\":\"M\"}}}]},\"columnProperties\":{\"T.M\":{\"displayName\":\"X\"}}}}"#;
    let filter = r#"[{\"name\":\"F\",\"expression\":{\"Column\":{\"Expression\":{\"SourceRef\":{\"Entity\":\"T\"}},\"Property\":\"C\"}},\"type\":\"Categorical\",\"howCreated\":1}]"#;
    let seed = format!(
        r#"{{"id":0,"config":"{{\"version\":\"5.61\",\"themeCollection\":{{\"baseTheme\":{{\"name\":\"B\",\"version\":\"5.61\",\"type\":2}}}},\"activeSectionIndex\":0,\"settings\":{{\"exportDataMode\":1}},\"bookmarks\":[{{\"name\":\"b\",\"explorationState\":{{}}}}]}}","sections":[{{"name":"ReportSection","displayName":"P","ordinal":0,"filters":"{filter}","config":"{{\"relationships\":[{{\"source\":\"v1\",\"target\":\"v2\",\"type\":3}}]}}","displayOption":1,"width":1280.0,"height":720.0,"visualContainers":[{{"x":1.0,"y":2.0,"z":0.0,"width":100.0,"height":50.0,"config":"{card}","filters":"[]"}}]}}],"pods":[{{"name":"p","boundSection":"ReportSection","config":"{{}}","parameters":"[]","type":2}}],"filters":"[]"}}"#
    );
    assert!(bicraft_layout::read_layout(&seed).is_ok(), "the seed reads");
    let fixture = include_str!("fixtures/shop_layout.json");
    let seeds = vec![seed.into_bytes(), fixture.as_bytes().to_vec()];
    let mut dict = smoke::JSON_DICT.to_vec();
    dict.extend_from_slice(&[
        &b"\\\"singleVisual\\\""[..],
        b"\\\"prototypeQuery\\\"",
        b"\"sections\"",
        b"\"visualContainers\"",
        b"\\\"layouts\\\"",
    ]);
    smoke::run("layout_read", &seeds, &dict, 600, |data| {
        let text = String::from_utf8_lossy(data);
        let _ = bicraft_layout::read_layout_with_summary(&text);
        if let Ok(mut report) = bicraft_layout::read_layout(&text) {
            let _ = bicraft_layout::write_layout(&text, &report);
            if let Some(p) = report.pages.first_mut() {
                p.display_name.push('x');
                if let Some(v) = p.visuals.first_mut() {
                    v.position.x += 1.0;
                }
            }
            if let Ok(written) = bicraft_layout::write_layout(&text, &report)
                && let Err(e) = bicraft_layout::read_layout(&written)
            {
                panic!("written layout must read back: {e}");
            }
            bicraft_layout::strip_legacy(&mut report);
        }
    });
}

#[path = "../../../testsupport/smoke.rs"]
mod smoke;
