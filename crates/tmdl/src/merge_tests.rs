//! Tests of the three-way TMDL merge: every merged document is read back as a model.

use super::*;
use crate::read_documents;

/// A document from its lines, LF line endings and a final newline.
fn doc(lines: &[&str]) -> String {
    let mut s = lines.join("\n");
    s.push('\n');
    s
}

fn base_table() -> String {
    doc(&[
        "table Sales",
        "\tlineageTag: t-sales",
        "",
        "\tmeasure Total = SUM(Sales[Amount])",
        "\t\tformatString: 0",
        "\t\tlineageTag: m-total",
        "",
        "\tmeasure Count = COUNTROWS(Sales)",
        "\t\tlineageTag: m-count",
        "",
        "\tcolumn Amount",
        "\t\tdataType: int64",
        "\t\tlineageTag: c-amount",
        "\t\tsummarizeBy: sum",
        "\t\tsourceColumn: Amount",
        "",
        "\tcolumn Qty",
        "\t\tdataType: int64",
        "\t\tlineageTag: c-qty",
        "\t\tsummarizeBy: sum",
        "\t\tsourceColumn: Qty",
        "",
        "\tpartition Sales = m",
        "\t\tmode: import",
        "\t\tsource =",
        "\t\t\t\tlet",
        "\t\t\t\t\tSource = 1",
        "\t\t\t\tin",
        "\t\t\t\t\tSource",
        "",
    ])
}

/// Inserts `lines` after the first line equal to `after`.
fn insert_after(text: &str, after: &str, lines: &[&str]) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut done = false;
    for l in text.lines() {
        out.push(l);
        if !done && l == after {
            out.extend_from_slice(lines);
            done = true;
        }
    }
    assert!(done, "no line `{after}`");
    doc(&out)
}

fn merged(base: &str, ours: &str, theirs: &str) -> Merged {
    let m = merge("tables/Sales.tmdl", base, ours, theirs).unwrap();
    if m.conflicts.is_empty() {
        read_documents(&[("tables/Sales.tmdl".into(), m.text.clone())]).unwrap();
    }
    m
}

fn measures(text: &str) -> Vec<(String, String)> {
    let model = read_documents(&[("tables/Sales.tmdl".into(), text.to_string())]).unwrap();
    let mut out = Vec::new();
    for t in &model.tables {
        for m in &t.measures {
            out.push((m.name.clone(), m.expression.clone()));
        }
    }
    out
}

fn has(text: &str, line: &str) -> bool {
    text.lines().any(|l| l == line)
}

/// Whether every line of `a` appears in `b`, in order.
fn subsequence(a: &str, b: &str) -> bool {
    let mut rest = b.lines();
    a.lines().all(|l| rest.any(|m| m == l))
}

#[test]
fn measures_added_on_both_sides_merge_clean() {
    let base = base_table();
    let ours = insert_after(
        &base,
        "\t\tlineageTag: m-count",
        &["", "\tmeasure Margin = 1", "\t\tlineageTag: m-margin"],
    );
    let theirs = insert_after(
        &base,
        "\t\tlineageTag: m-count",
        &["", "\tmeasure Profit = 2", "\t\tlineageTag: m-profit"],
    );
    let m = merged(&base, &ours, &theirs);
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    let names: Vec<String> = measures(&m.text).into_iter().map(|(n, _)| n).collect();
    for want in ["Total", "Count", "Margin", "Profit"] {
        assert!(names.iter().any(|n| n == want), "{want} missing in {names:?}");
    }
    // ours' text is untouched: the result against ours only adds theirs' lines
    assert!(subsequence(&ours, &m.text), "{}", m.text);
}

#[test]
fn one_expression_changed_on_both_sides_is_a_conflict_inside_that_measure() {
    let base = base_table();
    let ours = base.replace(
        "measure Total = SUM(Sales[Amount])",
        "measure Total = SUM(Sales[Amount]) * 2",
    );
    let theirs = base.replace(
        "measure Total = SUM(Sales[Amount])",
        "measure Total = SUM(Sales[Amount]) + 1",
    );
    let theirs = theirs.replace(
        "measure Count = COUNTROWS(Sales)",
        "measure Count = COUNTROWS(Sales) + 0",
    );
    let m = merged(&base, &ours, &theirs);
    let [c] = m.conflicts.as_slice() else {
        panic!("{:?}", m.conflicts);
    };
    assert_eq!(c.path, "table Sales / measure Total");
    assert_eq!(c.property, "expression");
    assert_eq!(c.base.as_deref(), Some("SUM(Sales[Amount])"));
    assert_eq!(c.ours.as_deref(), Some("SUM(Sales[Amount]) * 2"));
    assert_eq!(c.theirs.as_deref(), Some("SUM(Sales[Amount]) + 1"));
    // the markers wrap that measure's own lines only, and theirs' other change is in
    let lines: Vec<&str> = m.text.lines().collect();
    let open = lines.iter().position(|l| *l == MARKER_OURS).unwrap();
    assert_eq!(
        lines.get(open + 1),
        Some(&"\tmeasure Total = SUM(Sales[Amount]) * 2")
    );
    assert_eq!(lines.get(open + 2), Some(&MARKER_SPLIT));
    assert_eq!(
        lines.get(open + 3),
        Some(&"\tmeasure Total = SUM(Sales[Amount]) + 1")
    );
    assert_eq!(lines.get(open + 4), Some(&MARKER_THEIRS));
    assert_eq!(lines.get(open + 5), Some(&"\t\tformatString: 0"));
    assert!(has(&m.text, "\tmeasure Count = COUNTROWS(Sales) + 0"));
}

#[test]
fn a_reorder_on_one_side_and_an_edit_on_the_other_merge_clean_in_ours_order() {
    let base = base_table();
    let block = |text: &str, from: &str, to: &str| -> String {
        let a = text.find(from).unwrap();
        let b = text.find(to).unwrap();
        text[a..b].to_string()
    };
    // ours: columns before measures, Qty before Amount
    let measures_block = block(&base, "\tmeasure Total", "\tcolumn Amount");
    let amount = block(&base, "\tcolumn Amount", "\tcolumn Qty");
    let qty = block(&base, "\tcolumn Qty", "\tpartition");
    let head = block(&base, "table Sales", "\tmeasure Total");
    let tail = &base[base.find("\tpartition").unwrap()..];
    let ours = format!("{head}{qty}{amount}{measures_block}{tail}");
    let theirs = base.replace("\t\tformatString: 0\n", "\t\tformatString: #,0\n");
    for (o, t, changed_on) in [(&ours, &theirs, "theirs"), (&theirs, &ours, "ours")] {
        let m = merged(&base, o, t);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert!(has(&m.text, "\t\tformatString: #,0"), "{changed_on}: {}", m.text);
        // the order is ours'
        let pos = |s: &str| m.text.find(s).unwrap();
        if changed_on == "theirs" {
            assert!(pos("\tcolumn Qty") < pos("\tcolumn Amount"));
            assert!(pos("\tcolumn Amount") < pos("\tmeasure Total"));
        } else {
            assert!(pos("\tmeasure Total") < pos("\tcolumn Amount"));
            assert!(pos("\tcolumn Amount") < pos("\tcolumn Qty"));
        }
    }
    // a reorder alone against an unchanged side is ours, byte for byte
    let m = merged(&base, &ours, &base);
    assert_eq!(m.text, ours);
}

#[test]
fn a_rename_by_lineage_tag_and_an_edit_on_the_other_side_both_apply() {
    let base = base_table();
    let renamed = base.replace("measure Total = ", "measure 'Total Sales' = ");
    let edited = base.replace("SUM(Sales[Amount])", "SUMX(Sales, Sales[Amount])");
    for (o, t) in [(&renamed, &edited), (&edited, &renamed)] {
        let m = merged(&base, o, t);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        let ms = measures(&m.text);
        assert!(
            ms.contains(&(
                "Total Sales".to_string(),
                "SUMX(Sales, Sales[Amount])".to_string()
            )),
            "{ms:?}"
        );
        assert!(!ms.iter().any(|(n, _)| n == "Total"), "{ms:?}");
        assert!(has(
            &m.text,
            "\tmeasure 'Total Sales' = SUMX(Sales, Sales[Amount])"
        ));
    }
    // renamed differently on both sides: a conflict on the name, ours' name stays
    let other = base.replace("measure Total = ", "measure Revenue = ");
    let m = merged(&base, &renamed, &other);
    assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
    assert_eq!(m.conflicts.first().map(|c| c.property.as_str()), Some("name"));
    assert!(has(&m.text, "\tmeasure 'Total Sales' = SUM(Sales[Amount])"));
}

#[test]
fn identical_sides_give_ours_byte_for_byte() {
    let base = base_table();
    let ours = base
        .replace('\n', "\r\n")
        .replace("formatString: 0", "formatString: 0.0");
    let m = merged(&base, &ours, &ours);
    assert_eq!(m.text, ours);
    assert!(m.conflicts.is_empty());
    // theirs equal to ours in content but written differently: still ours
    let theirs = ours.replace("\r\n", "\n");
    let m = merged(&base, &ours, &theirs);
    assert_eq!(m.text, ours);
}

#[test]
fn deletions_and_descriptions() {
    let base = base_table();
    let no_count = base.replace(
        "\tmeasure Count = COUNTROWS(Sales)\n\t\tlineageTag: m-count\n\n",
        "",
    );
    // deleted on one side, unchanged on the other: deleted
    for (o, t) in [(&no_count, &base), (&base, &no_count)] {
        let m = merged(&base, o, t);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert!(!m.text.contains("measure Count"));
    }
    // deleted on one side, changed on the other: a conflict, ours' choice stands
    let changed = base.replace("COUNTROWS(Sales)", "COUNTROWS(Sales) * 1");
    let m = merged(&base, &no_count, &changed);
    assert_eq!(
        m.conflicts
            .first()
            .map(|c| (c.path.as_str(), c.property.as_str())),
        Some(("table Sales / measure Count", "object"))
    );
    assert!(!m.text.contains("measure Count"));
    let m = merged(&base, &changed, &no_count);
    assert_eq!(m.conflicts.len(), 1);
    assert!(m.text.contains("COUNTROWS(Sales) * 1"));
    // descriptions changed on both sides: markers around the description lines
    let d = |text: &str| base.replace("\tmeasure Total =", &format!("\t/// {text}\n\tmeasure Total ="));
    let m = merged(&base, &d("ours"), &d("theirs"));
    assert_eq!(
        m.conflicts.first().map(|c| c.property.as_str()),
        Some("description")
    );
    let lines: Vec<&str> = m.text.lines().collect();
    let open = lines.iter().position(|l| *l == MARKER_OURS).unwrap();
    assert_eq!(
        &lines[open..open + 5],
        &[
            MARKER_OURS,
            "\t/// ours",
            MARKER_SPLIT,
            "\t/// theirs",
            MARKER_THEIRS
        ]
    );
    assert_eq!(lines.get(open + 5), Some(&"\tmeasure Total = SUM(Sales[Amount])"));
}

#[test]
fn properties_and_noise_annotations() {
    let base = base_table();
    // a plain property changed on both sides: a conflict, ours kept, no markers
    let o = base.replace("\t\tformatString: 0\n", "\t\tformatString: 0.0\n");
    let t = base.replace("\t\tformatString: 0\n", "\t\tformatString: 0.00\n");
    let m = merged(&base, &o, &t);
    let c = m.conflicts.first().unwrap();
    assert_eq!(
        (c.path.as_str(), c.property.as_str()),
        ("table Sales / measure Total", "formatString")
    );
    assert!(has(&m.text, "\t\tformatString: 0.0") && !m.text.contains(MARKER_OURS));
    // the Desktop version annotation changed on both sides: ours, no conflict
    let ann = |v: &str| {
        let mut s = base.clone();
        s.push_str(&format!("\tannotation PBIDesktopVersion = {v}\n\n"));
        s.push_str("\tannotation X = 1\n");
        s
    };
    let b = ann("1");
    let o = ann("2").replace("annotation X = 1", "annotation X = 2");
    let t = ann("3");
    let m = merged(&b, &o, &t);
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    assert!(has(&m.text, "\tannotation PBIDesktopVersion = 2"));
}

#[test]
fn hostile_input_is_an_error_never_a_panic() {
    let base = base_table();
    assert!(merge("x.tmdl", &base, "table 'unterminated\n", "table B\n").is_err());
    let deep: String = (0..80)
        .map(|i| format!("{}table T{i}\n", "\t".repeat(i)))
        .collect();
    assert!(merge("x.tmdl", &base, &deep, "table B\n").is_err());
    let huge = " ".repeat(usize::try_from(crate::MAX_FILE_BYTES).unwrap() + 1);
    assert!(matches!(
        merge("x.tmdl", &base, &huge, &base),
        Err(Error::TooLarge(_))
    ));
}
