//! Generated models written as TMDL and read back: the same model, the same bytes
//! (`testsupport/gen_model.rs`).

#[path = "../../../testsupport/gen_model.rs"]
mod gen_model;
#[path = "../../../testsupport/gen_values.rs"]
mod gen_values;
#[path = "../../../testsupport/mac_names.rs"]
mod mac_names;
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use bicraft_tmdl::ValueKind;
use gen_values::Rng;

#[test]
fn generated_models_read_back_equal() {
    gen_model::run(400, gen_model::TMDL, |model| {
        let docs = bicraft_tmdl::write_documents(model);
        let back = bicraft_tmdl::read_documents(&docs).map_err(|e| e.to_string())?;
        gen_model::same(&gen_model::as_tmdl(model), &gen_model::as_tmdl(&back))?;
        if bicraft_tmdl::write_documents(&back) != docs {
            return Err("the model read back is written with other bytes".into());
        }
        Ok(())
    });
}

/// Documents by the names a disk tells apart: on a Mac, a file written over one whose name differs
/// by letter case or by how its accents are written may keep the name it had.
fn on_disk(docs: &[(String, String)]) -> Vec<(String, &str)> {
    let name = |n: &str| {
        if cfg!(target_os = "macos") {
            bicraft_env::names::key(n)
        } else {
            n.to_string()
        }
    };
    let mut all: Vec<_> = docs.iter().map(|(n, text)| (name(n), text.as_str())).collect();
    all.sort();
    all
}

/// A folder written over the one of another model holds the second model alone, whatever the
/// names of their objects.
#[test]
fn generated_folders_read_back_equal() {
    let tmp = tempdir::TempDir::new("tmdl-generated");
    let next = std::sync::atomic::AtomicU64::new(1);
    gen_model::run(60, gen_model::TMDL, |model| {
        let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = tmp.join(n.to_string());
        for m in [&gen_model::model(n + 1_000_000, gen_model::TMDL), model] {
            bicraft_tmdl::write_folder(m, &dir).map_err(|e| e.to_string())?;
            let back = bicraft_tmdl::read_folder(&dir).map_err(|e| e.to_string())?;
            gen_model::same(&gen_model::as_tmdl(m), &gen_model::as_tmdl(&back))?;
        }
        let files = bicraft_tmdl::read_folder_documents(&dir).map_err(|e| e.to_string())?;
        let docs = bicraft_tmdl::write_documents(model);
        if on_disk(&files) != on_disk(&docs) {
            let names = |d: &[(String, String)]| d.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
            return Err(format!(
                "the folder holds other files than the model's documents: {:?}, not {:?}",
                names(&files),
                names(&docs)
            ));
        }
        mac_names::check(&dir)
    });
}

/// `text` with properties and objects no TMDL reader knows below some of its objects, each with a
/// mark (`mark7x`) of its own; the marks.
fn with_unknown(text: &str, rng: &mut Rng, marks: &mut Vec<String>) -> String {
    let doc = bicraft_tmdl::parse("x", text).unwrap();
    let lines: Vec<&str> = text.split("\r\n").collect();
    let mut out = String::new();
    for (i, line) in lines.iter().enumerate() {
        out.push_str(line);
        if i + 1 < lines.len() {
            out.push_str("\r\n");
        }
        let object = doc.nodes.iter().find(|n| {
            // its expression, if any, ends on this line
            let one_line = n.value_kind != ValueKind::Expression
                || n.value
                    .as_ref()
                    .is_some_and(|v| !v.is_empty() && line.ends_with(v.as_str()));
            n.line == i + 1 && n.name.is_some() && !n.is_ref && one_line
        });
        if object.is_none() || !rng.one_in(3) {
            continue;
        }
        let tabs = "\t".repeat(1 + line.len() - line.trim_start_matches('\t').len());
        let mut mark = || {
            marks.push(format!("mark{}x", marks.len()));
            marks.last().unwrap().clone()
        };
        let entry = match rng.below(6) {
            0 => format!("{tabs}{}\r\n", mark()),
            1 => format!("{tabs}{}: some text\r\n", mark()),
            2 => format!("{tabs}futureText =\r\n{tabs}\ta\r\n{tabs}\t{}\r\n", mark()),
            3 => format!(
                "{tabs}futureBlock\r\n{tabs}\t{}: 1\r\n{tabs}\t{}\r\n",
                mark(),
                mark()
            ),
            4 => format!(
                "\r\n{tabs}futureObject 'a b' = {}\r\n{tabs}\tisHidden\r\n{tabs}\tannotation {} = 1\r\n",
                mark(),
                mark()
            ),
            _ => format!(
                "\r\n{tabs}futureItem\r\n{tabs}\t{}: 1\r\n\r\n{tabs}futureItem\r\n{tabs}\t{}: 2\r\n",
                mark(),
                mark()
            ),
        };
        out.push_str(&entry);
    }
    out
}

/// What a newer Power BI writes and BIcraft does not know is in the model read and in the files
/// written from it.
#[test]
fn unknown_entries_of_generated_files_are_kept() {
    gen_model::run(150, gen_model::TMDL, |model| {
        let docs = bicraft_tmdl::write_documents(model);
        let mut rng = Rng::new(1);
        let mut marks = Vec::new();
        let docs: Vec<(String, String)> = docs
            .iter()
            .map(|(path, text)| (path.clone(), with_unknown(text, &mut rng, &mut marks)))
            .collect();
        let read = bicraft_tmdl::read_documents(&docs).map_err(|e| format!("{e}\n{docs:#?}"))?;
        let written = bicraft_tmdl::write_documents(&read);
        for m in &marks {
            if let Some((path, _)) = docs.iter().find(|(p, t)| {
                t.contains(m.as_str()) && !written.iter().any(|(q, w)| q == p && w.contains(m.as_str()))
            }) {
                let line = docs
                    .iter()
                    .flat_map(|(_, t)| t.lines())
                    .find(|l| l.contains(m.as_str()));
                return Err(format!("lost {:?} of {path}", line.unwrap_or_default()));
            }
        }
        let back = bicraft_tmdl::read_documents(&written).map_err(|e| e.to_string())?;
        gen_model::same(&read, &back)
    });
}
