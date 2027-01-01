//! `file.redact` on damaged files: the body of the `redact_files` cargo-fuzz target and of its
//! smoke test (docs/dev/checks.md, "Fuzzing"), and its seeds: pieces of files BIcraft itself writes.
//!
//! Input, two frames: which piece the second one stands for (the first byte modulo 5), then its
//! bytes: 0 a whole `model.bim`; a template whose 1 `Settings`, 2 `DataMashup` or 3 page file is
//! that; 4 a project whose table's TMDL file is that.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use bicraft_engine::Session;
use bicraft_opc::Package;
use bicraft_pbix::mashup::{DataMashup, MashupMetadata};
use serde_json::{Value, json};

/// A secret of the written files that no name of the model holds: no answer may show it.
const SECRET: &str = "fuzz-Secret-pw-71";

/// The files as BIcraft writes them.
pub struct Written {
    bim: Vec<u8>,
    template: Package,
    /// The template's part that body 3 replaces.
    page: String,
    /// The project's files, by their path under its folder, and the one body 4 replaces.
    project: Vec<(PathBuf, Vec<u8>)>,
    table: usize,
}

fn run(s: &mut Session, id: &str, params: Value) {
    if let Err(e) = s.execute(id, &params) {
        panic!("{id}: {e}");
    }
}

fn files_under(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_under(root, &p, out);
        } else {
            let bytes = std::fs::read(&p).unwrap();
            out.push((p.strip_prefix(root).unwrap().to_path_buf(), bytes));
        }
    }
    out.sort();
}

fn query() -> String {
    format!(
        "let\n    // once Sql.Database(\"old.example\", \"x\")\n    Host = \"srv.example\",\n    Source = Sql.Database(Host, \"db-one\", [Password = \"{SECRET}\"]),\n    Data = Source{{[Schema = \"dbo\", Item = \"Orders\"]}}[Data]\nin\n    Data"
    )
}

/// One model and its report saved in each format, under `dir`, once per process.
fn written(dir: &Path) -> &'static Written {
    static FILES: OnceLock<Written> = OnceLock::new();
    FILES.get_or_init(|| {
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Fuzz"}));
        run(
            &mut s,
            "table.add",
            json!({"name": "Orders", "partition": {"source_type": "m", "expression": query()}}),
        );
        run(
            &mut s,
            "measure.add",
            json!({"table": "Orders", "name": "N", "expression": "COUNTROWS(Orders) -- https://wiki.example/n"}),
        );
        run(&mut s, "report.new", json!({}));
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        run(
            &mut s,
            "page.rename",
            json!({"page": page, "display_name": "See https://wiki.example/p, a@b.example"}),
        );
        let seed = dir.join("written");
        std::fs::create_dir_all(seed.join("project")).unwrap();
        for name in ["model.bim", "s.pbit", "project/Fuzz.pbip"] {
            run(&mut s, "file.save_as", json!({"path": seed.join(name)}));
        }
        let mut project = Vec::new();
        files_under(&seed.join("project"), &seed.join("project"), &mut project);
        let table = project
            .iter()
            .position(|(p, _)| p.ends_with("tables/Orders.tmdl"))
            .unwrap();
        let template = Package::open(&seed.join("s.pbit")).unwrap();
        let page = template
            .parts
            .iter()
            .map(|p| p.name.clone())
            .find(|n| n.ends_with("page.json") || n == "Report/Layout")
            .unwrap();
        Written {
            bim: std::fs::read(seed.join("model.bim")).unwrap(),
            template,
            page,
            project,
            table,
        }
    })
}

fn mashup() -> Vec<u8> {
    let zip = |parts: &[(&str, &[u8])]| {
        let mut p = Package::default();
        for (n, b) in parts {
            p.put(n, b.to_vec(), false);
        }
        p.to_bytes().unwrap()
    };
    let section = format!("section Section1;\r\n\r\nshared Orders = {};\r\n", query());
    let meta = MashupMetadata {
        xml: b"<LocalPackageMetadataFile><Items><Item><ItemLocation><ItemPath>Section1/Orders</ItemPath></ItemLocation><StableEntries><Entry Type=\"Owner\" Value=\"a@b.example\" /></StableEntries></Item></Items></LocalPackageMetadataFile>".to_vec(),
        content: zip(&[("[Content_Types].xml", b"<Types/>")]),
        tail: Vec::new(),
    };
    DataMashup {
        package: zip(&[
            ("[Content_Types].xml", b"<Types/>"),
            (
                "Config/Package.xml",
                b"<Package><Culture>en-US</Culture></Package>",
            ),
            ("Formulas/Section1.m", section.as_bytes()),
        ]),
        permissions:
            b"<PermissionList><Permission><Path>https://srv.example/api</Path></Permission></PermissionList>"
                .to_vec(),
        metadata: meta.to_bytes().unwrap(),
        bindings: vec![7; 16],
        tail: Vec::new(),
    }
    .to_bytes()
    .unwrap()
}

/// The seeds: (which piece, its bytes).
pub fn seeds(dir: &Path) -> Vec<(u8, Vec<u8>)> {
    let w = written(dir);
    let page = w.template.get(&w.page).unwrap().data.clone();
    let settings = r#"{"Version":4,"https://wiki.example/key":{"apiKey":"k-1234"},"config":"{\"token\":{\"expr\":{\"Literal\":{\"Value\":\"'k-123'\"}}}}","text":"https://wiki.example/key C:\\d\\e f\\g pwd=q1w2; -----BEGIN PRIVATE KEY----- x -----END PRIVATE KEY-----"}"#;
    vec![
        (0, w.bim.clone()),
        (1, settings.as_bytes().to_vec()),
        (2, mashup()),
        (3, page),
        (4, w.project[w.table].1.clone()),
    ]
}

/// Redacts the file `body` damages: an error, or a copy that passed its own check, with the
/// places its dry run listed; never a panic, and never a secret in an answer.
pub fn exercise(pick: u8, body: &[u8], dir: &Path) {
    let w = written(dir);
    let pick = pick % 5;
    let (from, to) = match pick {
        0 => {
            let from = dir.join("in.bim");
            std::fs::write(&from, body).unwrap();
            (from, dir.join("out.bim"))
        }
        4 => {
            let root = dir.join("in");
            for (i, (rel, bytes)) in w.project.iter().enumerate() {
                let p = root.join(rel);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, if i == w.table { body } else { bytes }).unwrap();
            }
            (root.join("Fuzz.pbip"), dir.join("out").join("Red.pbip"))
        }
        _ => {
            let name = match pick {
                1 => "Settings",
                2 => "DataMashup",
                _ => w.page.as_str(),
            };
            let mut p = w.template.clone();
            p.put(name, body.to_vec(), false);
            let from = dir.join("in.pbit");
            std::fs::write(&from, p.to_bytes().unwrap()).unwrap();
            (from, dir.join("out.pbit"))
        }
    };
    // (a project is never written over)
    let _ = std::fs::remove_dir_all(dir.join("out"));
    let data = pick == 1;
    let redact = |params: Value| match Session::new().execute("file.redact", &params) {
        Ok(v) => {
            // the names of these files' models are ours: none holds the secret
            let secret = (1..=3).contains(&pick) && v.to_string().contains(SECRET);
            assert!(!secret, "an answer shows a secret: {v}");
            Some(v)
        }
        Err(e) => {
            assert!(!e.starts_with("internal error"), "{e}");
            None
        }
    };
    let dry = redact(json!({"path": from, "data": data, "dry_run": true}));
    let done = redact(json!({"path": from, "out": to, "overwrite": true, "data": data}));
    if let Some(done) = done {
        let dry = dry.unwrap_or_default();
        assert_eq!(
            dry["placeholders"], done["placeholders"],
            "the dry run says otherwise"
        );
    }
}
