//! Generated reports written as PBIR and read back: the same report, the same bytes
//! (`testsupport/gen_report.rs`).

#[path = "../../../testsupport/gen_report.rs"]
mod gen_report;
#[path = "../../../testsupport/gen_values.rs"]
mod gen_values;
#[path = "../../../testsupport/mac_names.rs"]
mod mac_names;
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use bicraft_report::Report;
use gen_report::BOOKMARKS;

/// [`gen_report::as_pbir`] with the schemas the writer gives a report that names none.
fn as_pbir(report: &Report) -> Report {
    let (page, visual) = (
        bicraft_versions::PAGE.url(),
        bicraft_versions::VISUAL_CONTAINER.url(),
    );
    gen_report::as_pbir(report, &page, &visual)
}

#[test]
fn generated_reports_read_back_equal() {
    gen_report::run(300, gen_report::PBIR, |report| {
        let docs = bicraft_pbir::write_documents(report);
        let back = bicraft_pbir::read_documents(&docs).map_err(|e| e.to_string())?;
        gen_report::same(&as_pbir(report), &as_pbir(&back))?;
        let list = |r: &Report| r.resources.iter().find(|x| x.path == BOOKMARKS).cloned();
        if list(report).is_some() && list(report) != list(&back) {
            return Err("bookmarks.json changed".into());
        }
        let sorted = |mut docs: Vec<(String, Vec<u8>)>| {
            docs.sort();
            docs
        };
        if sorted(bicraft_pbir::write_documents(&back)) != sorted(docs) {
            return Err("the report read back is written with other bytes".into());
        }
        Ok(())
    });
}

/// A folder written over the one of another report holds the second report alone.
#[test]
fn generated_folders_read_back_equal() {
    let tmp = tempdir::TempDir::new("pbir-generated");
    let next = std::sync::atomic::AtomicU64::new(1);
    gen_report::run(60, gen_report::PBIR, |report| {
        let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = tmp.join(n.to_string());
        // the same names in other letter case, as after a rename
        let mut other = report.clone();
        for p in &mut other.pages {
            p.name = p.name.to_ascii_uppercase();
            p.visuals.iter_mut().for_each(upper);
        }
        other.resources.clear();
        for r in [&other, report] {
            bicraft_pbir::write_dir(r, &dir).map_err(|e| e.to_string())?;
            let back = bicraft_pbir::read_dir(&dir).map_err(|e| e.to_string())?;
            gen_report::same(&as_pbir(r), &as_pbir(&back))?;
            mac_names::check(&dir)?;
        }
        Ok(())
    });
    fn upper(v: &mut bicraft_report::Visual) {
        v.name = v.name.to_ascii_uppercase();
        v.parent_group = v.parent_group.as_ref().map(|g| g.to_ascii_uppercase());
    }
}

/// The folders kept their old letter case, as after a rename on Windows: what is kept beside a
/// visual is written beside it, not in a second folder.
#[test]
fn what_is_kept_beside_a_visual_follows_its_name() {
    let doc = |path: &str, v: serde_json::Value| (path.to_string(), serde_json::to_vec(&v).unwrap());
    let docs = [
        doc(
            "definition/pages/SALES/page.json",
            serde_json::json!({"name": "sales", "displayName": "Sales"}),
        ),
        doc(
            "definition/pages/SALES/visuals/Chart/visual.json",
            serde_json::json!({"name": "chart"}),
        ),
        doc(
            "definition/pages/SALES/visuals/Chart/mobile.json",
            serde_json::json!({}),
        ),
        doc("definition/pages/SALES/notes.json", serde_json::json!({})),
    ];
    let back = bicraft_pbir::read_documents(&docs).unwrap();
    let paths: Vec<&str> = back.resources.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "definition/pages/sales/notes.json",
            "definition/pages/sales/visuals/chart/mobile.json"
        ]
    );
}
