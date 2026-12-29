//! Translation spreadsheets (G150): `translations.export` and `translations.import` in CSV and
//! XLSX, round trips with no change, an edited cell in one undo step, a new culture, rows whose
//! object is gone or whose default text changed, the formula guard, quotes and line breaks, and
//! TMDL and PBIX files that keep every imported translation.

use std::path::Path;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Sales(Amount, Region, City) with [Total], the hierarchy Geo, a perspective and a fr-FR culture
/// whose translations cover every kind of row.
fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Amount,Region,City\n1.5,North,Lille\n2,South,Nice\n"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])", "display_folder": "Money"}),
        ),
        (
            "hierarchy.add",
            json!({"table": "Sales", "name": "Geo", "levels": ["Region", "City"]}),
        ),
        ("perspective.add", json!({"name": "Basic", "tables": ["Sales"]})),
        ("culture.add", json!({"name": "fr-FR"})),
    ] {
        run(&mut s, id, p);
    }
    run(
        &mut s,
        "model.set_properties",
        json!({"objects": [{"table": "Sales"}], "props": {"description": "Sales lines"}}),
    );
    for (object, property, value) in [
        (json!({}), "caption", "Boutique"),
        (json!({"table": "Sales"}), "caption", "Ventes"),
        (json!({"table": "Sales"}), "description", "Lignes de ventes"),
        (json!({"table": "Sales", "column": "City"}), "caption", "Ville"),
        (
            json!({"table": "Sales", "measure": "Total"}),
            "display_folder",
            "Argent",
        ),
        (
            json!({"table": "Sales", "hierarchy": "Geo", "level": "City"}),
            "caption",
            "Ville (niveau)",
        ),
        (json!({"perspective": "Basic"}), "caption", "Simple"),
    ] {
        run(
            &mut s,
            "translation.set",
            json!({"culture": "fr-FR", "object": object, "property": property, "value": value}),
        );
    }
    s
}

fn list(s: &mut Session) -> Value {
    run(s, "translation.list", json!({}))
}

fn undo_steps(s: &mut Session) -> usize {
    run(s, "edit.history", json!({}))["undo"]
        .as_array()
        .map_or(0, Vec::len)
}

fn export(s: &mut Session, out: &Path, extra: Value) -> Value {
    let mut p = json!({"out": out});
    if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    run(s, "translations.export", p)
}

fn read(path: &Path) -> String {
    String::from_utf8(std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn export_then_import_changes_nothing_in_csv_and_xlsx() {
    let tmp = TempDir::new("engine-translations-io-round");
    let mut s = session();
    let want = list(&mut s);
    let steps = undo_steps(&mut s);
    for name in ["t.csv", "t.xlsx"] {
        let path = tmp.path().join(name);
        let out = export(&mut s, &path, json!({}));
        assert!(out["rows"].as_u64().unwrap() >= 10, "{out}");
        let r = run(&mut s, "translations.import", json!({"path": path}));
        assert_eq!(r["changed"], 0, "{name}: {r}");
        assert!(r["unchanged"].as_u64().unwrap() >= 7, "{name}: {r}");
        for key in ["unknown", "stale", "invalid", "duplicates", "cultures_added"] {
            assert_eq!(r[key], json!([]), "{name}: {key}: {r}");
        }
        assert_eq!(list(&mut s), want, "{name}");
        assert_eq!(
            undo_steps(&mut s),
            steps,
            "{name}: an import that changes nothing adds no undo step"
        );
    }
    // the CSV layout: a byte order mark, the header, CRLF lines, the full names
    let csv = read(&tmp.path().join("t.csv"));
    assert!(
        csv.starts_with("\u{feff}Kind,Object,Property,Default,fr-FR\r\n"),
        "{csv}"
    );
    assert!(
        csv.contains("\r\nlevel,'Sales'[Geo].[City],caption,City,Ville (niveau)\r\n"),
        "{csv}"
    );
    assert!(
        csv.contains("\r\nmeasure,'Sales'[Total],display_folder,Money,Argent\r\n"),
        "{csv}"
    );
    assert!(
        csv.contains("\r\nperspective,Basic,caption,Basic,Simple\r\n"),
        "{csv}"
    );
}

#[test]
fn an_edited_cell_changes_one_translation_in_one_undo_step() {
    let tmp = TempDir::new("engine-translations-io-edit");
    let mut s = session();
    let path = tmp.path().join("t.csv");
    export(&mut s, &path, json!({}));
    let before = list(&mut s);
    let steps = undo_steps(&mut s);
    let csv = read(&path).replace(",City,Ville\r\n", ",City,Cité\r\n");
    std::fs::write(&path, csv).unwrap();
    // the preview says what would change and changes nothing
    let p = run(
        &mut s,
        "translations.import",
        json!({"path": path, "preview": true}),
    );
    assert_eq!(p["changed"], 1, "{p}");
    assert_eq!(
        p["changes"],
        json!([{"row": p["changes"][0]["row"], "culture": "fr-FR", "kind": "column", "object": "'Sales'[City]", "property": "caption", "before": "Ville", "after": "Cité"}])
    );
    assert_eq!(list(&mut s), before);
    assert_eq!(undo_steps(&mut s), steps);
    let r = run(&mut s, "translations.import", json!({"path": path}));
    assert_eq!(r["changed"], 1, "{r}");
    let c = run(
        &mut s,
        "column.get",
        json!({"table": "Sales", "name": "City", "culture": "fr-FR"}),
    );
    assert_eq!(c["caption"], "Cité");
    assert_eq!(undo_steps(&mut s), steps + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(list(&mut s), before);
}

#[test]
fn a_new_culture_column_adds_the_culture() {
    let tmp = TempDir::new("engine-translations-io-culture");
    let mut s = session();
    let path = tmp.path().join("t.csv");
    let out = export(
        &mut s,
        &path,
        json!({"cultures": ["fr-FR", "de-de"], "missing_only": true}),
    );
    assert_eq!(
        out["cultures"],
        json!(["fr-FR", "de-DE"]),
        "the locale table's spelling"
    );
    let csv = read(&path);
    assert!(
        csv.starts_with("\u{feff}Kind,Object,Property,Default,fr-FR,de-DE\r\n"),
        "{csv}"
    );
    // a translator fills one German cell and adds a notes column
    let csv: String = csv
        .split_inclusive("\r\n")
        .map(|line| line.replace("\r\n", ",\r\n"))
        .collect();
    let csv = csv
        .replace(
            "Kind,Object,Property,Default,fr-FR,de-DE,\r\n",
            "Kind,Object,Property,Default,fr-FR,de-DE,Notes\r\n",
        )
        .replace(
            "\r\ncolumn,'Sales'[Amount],caption,Amount,,,\r\n",
            "\r\ncolumn,'Sales'[Amount],caption,Amount,,Betrag,ok\r\n",
        );
    std::fs::write(&path, csv).unwrap();
    let r = run(&mut s, "translations.import", json!({"path": path}));
    assert_eq!(r["cultures_added"], json!(["de-DE"]), "{r}");
    assert_eq!(r["changed"], 1, "{r}");
    assert_eq!(r["ignored_columns"][0]["column"], "Notes", "{r}");
    let c = run(
        &mut s,
        "column.get",
        json!({"table": "Sales", "name": "Amount", "culture": "de-DE"}),
    );
    assert_eq!(c["caption"], "Betrag");
    // one step undoes the culture and its translation
    run(&mut s, "edit.undo", json!({}));
    assert!(
        s.execute(
            "column.get",
            &json!({"table": "Sales", "name": "Amount", "culture": "de-DE"})
        )
        .is_err()
    );
}

#[test]
fn culture_columns_are_checked_against_the_locale_tables() {
    let mut s = session();
    let before = list(&mut s);
    for (header, cells) in [("xx", "A"), ("xx-date", "A"), ("fr-FR,fr-fr", "A,B")] {
        let csv = format!("Kind,Object,Property,Default,{header}\r\ntable,Sales,caption,Sales,{cells}\r\n");
        let data = base64(csv.as_bytes());
        let e = s
            .execute("translations.import", &json!({"data": data}))
            .expect_err(header);
        assert!(e.contains("needs a region") || e.contains("two columns"), "{e}");
    }
    assert_eq!(list(&mut s), before);
}

#[test]
fn a_culture_whose_language_the_tables_lack_is_added_with_a_warning() {
    let mut s = session();
    let csv = "Kind,Object,Property,Default,CY-gb,de-DE\r\ntable,Sales,caption,Sales,Gwerthiant,Verkauf\r\n";
    let p = json!({"data": base64(csv.as_bytes())});
    let mut preview = p.clone();
    preview["preview"] = json!(true);
    let before = list(&mut s);
    let seen = run(&mut s, "translations.import", preview);
    assert_eq!(list(&mut s), before, "a preview changes nothing");
    let r = run(&mut s, "translations.import", p);
    for r in [&seen, &r] {
        assert_eq!(r["cultures_added"], json!(["cy-GB", "de-DE"]), "{r}");
        let w = r["warnings"].as_array().unwrap();
        assert_eq!(w.len(), 1, "only the language that is not known: {r}");
        assert!(w[0].as_str().unwrap().contains("cy-GB"), "{r}");
    }
    let dir = TempDir::new("engine-translations-io-language");
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.path().join("Shop.pbip")}),
    );
    let mut back = Session::new();
    run(
        &mut back,
        "file.open",
        json!({"path": dir.path().join("Shop.pbip")}),
    );
    assert!(list(&mut back).to_string().contains("Gwerthiant"));
}

#[test]
fn rows_whose_object_is_gone_or_whose_text_changed_are_reported() {
    let tmp = TempDir::new("engine-translations-io-unknown");
    let mut s = session();
    let path = tmp.path().join("t.csv");
    export(&mut s, &path, json!({}));
    run(
        &mut s,
        "column.remove",
        json!({"table": "Sales", "name": "Region", "force": true}),
    );
    run(
        &mut s,
        "model.set_properties",
        json!({"objects": [{"table": "Sales"}], "props": {"description": "Order lines"}}),
    );
    let csv = read(&path).replace(",City,Ville\r\n", ",City,Cité\r\n");
    std::fs::write(&path, csv).unwrap();
    let r = run(&mut s, "translations.import", json!({"path": path}));
    let unknown = r["unknown"].as_array().unwrap();
    assert!(unknown.iter().any(|u| u["object"] == "'Sales'[Region]"), "{r}");
    assert!(
        unknown.iter().any(|u| u["object"] == "'Sales'[Geo].[Region]"),
        "{r}"
    );
    assert_eq!(
        r["stale"],
        json!([{"row": r["stale"][0]["row"], "kind": "table", "object": "Sales", "property": "description", "file": "Sales lines", "model": "Order lines"}])
    );
    // the rest still applies
    assert_eq!(r["changed"], 1, "{r}");
}

#[test]
fn the_formula_guard_keeps_texts_exactly() {
    let tmp = TempDir::new("engine-translations-io-guard");
    let mut s = session();
    for (column, value) in [("Amount", "=1+1"), ("Region", "'@SUM(A1)"), ("City", "-5 %")] {
        run(
            &mut s,
            "translation.set",
            json!({"culture": "fr-FR", "object": {"table": "Sales", "column": column}, "property": "caption", "value": value}),
        );
    }
    let want = list(&mut s);
    let path = tmp.path().join("t.csv");
    export(&mut s, &path, json!({}));
    let csv = read(&path);
    assert!(csv.contains(",Amount,'=1+1\r\n"), "{csv}");
    assert!(csv.contains(",Region,''@SUM(A1)\r\n"), "{csv}");
    assert!(csv.contains(",City,'-5 %\r\n"), "{csv}");
    assert!(!csv.contains(",="), "{csv}");
    let r = run(&mut s, "translations.import", json!({"path": path}));
    assert_eq!(r["changed"], 0, "{r}");
    assert_eq!(list(&mut s), want);
    // a translator's own guarded cell comes in without its quote
    std::fs::write(
        &path,
        read(&path).replace(",Amount,'=1+1\r\n", ",Amount,'=2+2\r\n"),
    )
    .unwrap();
    run(&mut s, "translations.import", json!({"path": path}));
    let c = run(
        &mut s,
        "column.get",
        json!({"table": "Sales", "name": "Amount", "culture": "fr-FR"}),
    );
    assert_eq!(c["caption"], "=2+2");
}

/// A workbook's cell does not hold every text: the export says so, and the import keeps the whole one.
#[test]
fn a_text_longer_than_a_cell_is_told_and_kept() {
    let tmp = TempDir::new("engine-translations-io-long");
    let mut s = session();
    run(
        &mut s,
        "translation.set",
        json!({"culture": "fr-FR", "object": {"table": "Sales"}, "property": "description", "value": "é".repeat(32_768)}),
    );
    let want = list(&mut s);
    let path = tmp.path().join("t.xlsx");
    let out = export(&mut s, &path, json!({}));
    assert!(
        out["warnings"][0].as_str().is_some_and(|w| w.contains("cut")),
        "{out}"
    );
    let r = run(&mut s, "translations.import", json!({"path": path}));
    assert_eq!(r["changed"], 0);
    assert_eq!(list(&mut s), want);
}

#[test]
fn quotes_and_line_breaks_round_trip() {
    let tmp = TempDir::new("engine-translations-io-quotes");
    let mut s = session();
    let text = "Il a dit \"oui\", puis\r\nune ligne\net une autre _x0041_ é_x";
    run(
        &mut s,
        "translation.set",
        json!({"culture": "fr-FR", "object": {"table": "Sales"}, "property": "description", "value": text}),
    );
    let want = list(&mut s);
    for name in ["t.csv", "t.xlsx"] {
        let path = tmp.path().join(name);
        export(&mut s, &path, json!({}));
        let r = run(&mut s, "translations.import", json!({"path": path}));
        assert_eq!(r["changed"], 0, "{name}: {r}");
        assert_eq!(list(&mut s), want, "{name}");
    }
    let csv = read(&tmp.path().join("t.csv"));
    assert!(
        csv.contains("\"Il a dit \"\"oui\"\", puis\r\nune ligne\net une autre _x0041_ é_x\""),
        "{csv}"
    );
    // a hand-written file: quoted fields, a doubled quote and a line break in a cell
    let hand = "Kind,Object,Property,Default,fr-FR\r\n\"measure\",\"'Sales'[Total]\",\"description\",\"\",\"Somme \"\"brute\"\"\nde Amount\"\r\n";
    let r = run(
        &mut s,
        "translations.import",
        json!({"data": base64(hand.as_bytes())}),
    );
    assert_eq!(r["changed"], 1, "{r}");
    let m = run(
        &mut s,
        "measure.get",
        json!({"name": "Total", "culture": "fr-FR"}),
    );
    assert_eq!(m["translation"]["description"], "Somme \"brute\"\nde Amount");
}

#[test]
fn imported_translations_survive_tmdl_and_pbix() {
    let tmp = TempDir::new("engine-translations-io-files");
    let mut s = session();
    let path = tmp.path().join("t.csv");
    export(&mut s, &path, json!({"cultures": ["fr-FR", "es-ES"]}));
    let csv = read(&path)
        .replace(",City,Ville,\r\n", ",City,Cité,Ciudad\r\n")
        .replace(",Sales,Ventes,\r\n", ",Sales,Ventes,Ventas\r\n");
    std::fs::write(&path, csv).unwrap();
    let r = run(&mut s, "translations.import", json!({"path": path}));
    assert_eq!(r["changed"], 3, "{r}");
    let want = list(&mut s);
    let tmdl = tmp.path().join("Shop.pbip");
    run(
        &mut s,
        "file.save_as",
        json!({"path": tmdl, "format": "pbip-tmdl"}),
    );
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": tmdl}));
    assert_eq!(list(&mut back), want, "TMDL");
    let want = list(&mut s);
    let pbix = tmp.path().join("Shop.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix, "format": "pbix"}));
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": pbix}));
    assert_eq!(list(&mut back), want, "PBIX");
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}
