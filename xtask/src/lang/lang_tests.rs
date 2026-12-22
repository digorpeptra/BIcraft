use super::*;

/// The phrases of one source file, and what is wrong in it.
fn code(src: &str) -> (Vec<Phrase>, Vec<String>) {
    collect(&[("a/pane.rs".into(), src.into())]).unwrap()
}

/// Sources with a phrase of each shape the interface uses.
const SHAPES: &str = r#"
    const ROWS: &[(&str, &str, &str)] = &[("pie", "Pie", "Secteurs")];
    fn head(ui: &mut Ui, en: &str, fr: &str) {}
    fn side_fr(s: &str) -> &str { match s { "Left" => "Gauche", _ => s } }
    fn draw(ui: &mut Ui, l: Lang) {
        let a = format!("{}…", l.t("Open", "Ouvrir"));
        ui.button(crate::tr!(l, "Close {name}", "Fermer {name}", name = d.name()));
        r.on_hover_text(trn!(l, n, ["{n} row", "{n} rows"], ["{n} ligne", "{n} lignes"]));
        head(ui, "Totals", "Totaux");
        let _ = Tab { id: "x", en: "Data", fr: "Données" };
    }
    #[cfg(test)]
    mod tests { fn t() { l.t("Test", "Essai"); } }
"#;

fn phrases() -> Vec<Phrase> {
    let (p, errors) = code(SHAPES);
    assert!(errors.is_empty(), "{errors:?}");
    p
}

/// A file of language `tag` translated by `set`: English, then `to`.
fn file(tag: &str, set: &[(&str, Value)]) -> Catalogue {
    let mut c = Catalogue::new(tag, "Name");
    c.merge(&phrases());
    for e in &mut c.phrases {
        if let Some((_, to)) = set.iter().find(|(en, _)| *en == text(e, "en")) {
            e["to"] = to.clone();
        }
    }
    c
}

fn problems(tag: &str, set: &[(&str, Value)]) -> Vec<String> {
    file(tag, set).problems(tag, &phrases())
}

#[test]
fn every_shape_of_phrase_is_found_with_its_note() {
    let p = phrases();
    let all: Vec<(&str, &str)> = p.iter().map(|p| (p.en.as_str(), p.fr.as_str())).collect();
    assert_eq!(
        all,
        [
            ("Close {name}", "Fermer {name}"),
            ("Data", "Données"),
            ("Left", "Gauche"),
            ("Open", "Ouvrir"),
            ("Pie", "Secteurs"),
            ("Totals", "Totaux"),
            ("{n} rows", "{n} lignes"),
        ]
    );
    assert!(
        p[0].note.contains("button") && p[0].note.contains("{name}"),
        "{}",
        p[0].note
    );
    assert_eq!(p[6].en_one.as_deref(), Some("{n} row"));
    assert!(p[6].note.contains("tooltip"), "{}", p[6].note);
}

#[test]
fn french_left_out_of_a_phrase_and_wrong_parameters_are_errors() {
    for (src, said) in [
        (r#"fn f() { ui.label("Données chargées"); }"#, "reads as French"),
        (
            r#"fn f() { tr!(l, "Close {name}", "Fermer", name); }"#,
            "different parameters",
        ),
        (
            r#"fn f() { tr!(l, "Close {name}", "Fermer {name}", nam); }"#,
            "not its parameters",
        ),
        (r#"fn f() { l.t("Open", other); }"#, "not a literal"),
    ] {
        let errors = code(src).1;
        assert!(errors.iter().any(|e| e.contains(said)), "{src}: {errors:?}");
    }
}

#[test]
fn one_english_with_two_meanings_gives_two_entries() {
    let (p, _) =
        code(r#"fn f() { l.t("Group", "Groupe"); l.t("Group", "Grouper"); l.t("Open", "Ouvrir"); }"#);
    let contexts: Vec<&str> = p.iter().map(|p| p.context.as_str()).collect();
    assert_eq!(contexts, ["Groupe", "Grouper", ""]);
}

#[test]
fn a_context_tells_apart_two_meanings_with_the_same_french() {
    let (p, errors) = code(
        r#"fn f() { l.t("Square", "Carré"); l.t("Square", "Carré##power of 2"); l.t("Square", "Carré##power of 2"); }"#,
    );
    assert!(errors.is_empty(), "{errors:?}");
    let all: Vec<(&str, &str)> = p.iter().map(|p| (p.context.as_str(), p.fr.as_str())).collect();
    assert_eq!(all, [("Carré", "Carré"), ("power of 2", "Carré")]);
    // what the one entry said is kept for both meanings, for the translator to correct one
    let mut c = Catalogue::new("de", "Deutsch");
    c.phrases = vec![json!({"en": "Square", "to": "Quadrat"})];
    c.merge(&p);
    assert!(c.phrases.iter().all(|e| e["to"] == "Quadrat"), "{:?}", c.phrases);
    for (src, said) in [
        (
            r#"fn f() { l.t("Square", "Carré"); l.t("Square", "Carré##power"); l.t("Square", "Au carré##power"); }"#,
            "two French texts",
        ),
        (r#"fn f() { l.t("Square", "Carré##power"); }"#, "has one meaning"),
        (
            r#"fn f() { trn!(l, n, ["{n} row", "{n} rows"], ["{n} ligne", "{n} lignes##table"]); }"#,
            "takes no `##`",
        ),
    ] {
        let errors = code(src).1;
        assert!(errors.iter().any(|e| e.contains(said)), "{src}: {errors:?}");
    }
}

#[test]
fn the_controls_of_a_sentence_keep_their_order() {
    let (p, errors) = code(r#"fn f() { around!(l, "{low} to {high}", "{low} à {high}", low, high); }"#);
    assert!(errors.is_empty(), "{errors:?}");
    let problems = |to: &str| {
        let mut c = Catalogue::new("ja", "Name");
        c.merge(&p);
        c.phrases[0]["to"] = json!(to);
        c.problems("ja", &p)
    };
    assert_eq!(problems("{low} から {high} まで"), [""; 0]);
    let wrong = problems("{high} ← {low}");
    assert!(wrong.len() == 1 && wrong[0].contains("order"), "{wrong:?}");
    let errors = code(r#"fn f() { around!(l, "{low} to {high}", "{low} à {high}", low); }"#).1;
    assert!(errors[0].contains("not its parameters"), "{errors:?}");
}

#[test]
fn a_file_keeps_its_translations_when_the_code_changes() {
    let mut c = file(
        "de",
        &[
            ("Open", json!("Öffnen")),
            ("Pie", json!("Kreis")),
            ("{n} rows", json!({"one": "{n} Zeile", "other": "{n} Zeilen"})),
        ],
    );
    // the French of one is reworded, another is gone, a third is new
    let (now, _) = code(
        r#"fn f() { l.t("Open", "Ouvrir…"); l.t("New", "Nouveau"); trn!(l, n, ["{n} row", "{n} rows"], ["{n} ligne", "{n} lignes"]); }"#,
    );
    let (added, unused) = c.merge(&now);
    assert_eq!((added, unused), (1, 1));
    // what is written reads back the same
    let mut c = Catalogue::parse(&c.write()).unwrap();
    let of = |list: &[Value]| -> Vec<(String, Value)> {
        list.iter()
            .map(|e| (text(e, "en").to_string(), e["to"].clone()))
            .collect()
    };
    assert_eq!(
        of(&c.phrases),
        [
            ("New".to_string(), json!("")),
            ("Open".into(), json!("Öffnen")),
            (
                "{n} rows".into(),
                json!({"one": "{n} Zeile", "other": "{n} Zeilen"})
            ),
        ]
    );
    assert_eq!(of(&c.unused), [("Pie".to_string(), json!("Kreis"))]);
    assert!(
        c.problems("de", &now).is_empty(),
        "missing or unused is no problem"
    );
    // a phrase that comes back takes its translation back
    c.merge(&phrases());
    assert!(of(&c.phrases).contains(&("Pie".into(), json!("Kreis"))));
}

#[test]
fn a_damaged_translation_is_a_problem_and_a_missing_one_is_not() {
    assert!(problems("de", &[]).is_empty());
    let good = json!({"one": "eine Zeile", "other": "{n} Zeilen"});
    assert!(
        problems(
            "de",
            &[("{n} rows", good), ("Close {name}", json!("{name} schließen"))]
        )
        .is_empty()
    );
    for (tag, en, to, said) in [
        ("de", "Close {name}", json!("Schließen"), "is lost"),
        ("de", "Close {name}", json!("{name} {nom}"), "no parameter"),
        ("de", "{n} rows", json!({"other": "Zeilen"}), "is lost"),
        (
            "de",
            "{n} rows",
            json!({"few": "{n} Zeilen"}),
            "no such plural form",
        ),
        ("de", "{n} rows", json!("{n} Zeilen"), "wrong shape"),
        ("de", "Open", json!("Öff\u{7}nen"), "control character"),
        ("de", "Open", json!("Öff\nnen"), "control character"),
    ] {
        let p = problems(tag, &[(en, to.clone())]);
        assert!(p.len() == 1 && p[0].contains(said), "{to}: {p:?}");
    }
    assert_eq!(
        problems("ru", &[("{n} rows", json!({"few": "{n} строки"}))]),
        [""; 0]
    );
}

#[test]
fn a_wrong_file_is_a_problem() {
    let now = phrases();
    let mut c = file("de", &[]);
    c.phrases[0]["en"] = json!("Shut {name}");
    let twice = c.phrases[1].clone();
    c.phrases.push(twice);
    c.head.insert("state".into(), json!("reviewed"));
    let p = c.problems("fr", &now).join("\n");
    for said in [
        "no longer in the code",
        "twice",
        "reviewed_by",
        "not the file's name",
    ] {
        assert!(p.contains(said), "{said}: {p}");
    }
    assert!(Catalogue::parse(r#"{"language": "de", "phrases": [}"#).is_err());
}

#[test]
fn the_translator_is_told_which_numbers_take_each_form() {
    let said = forms_said("ru-RU");
    assert!(
        said.contains("one (1, 21, 31…)") && said.contains("few (2, 3, 4…)"),
        "{said}"
    );
}
