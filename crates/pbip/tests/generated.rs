//! Generated models and reports saved in project folders, in each format a folder has, and read back:
//! the same model, the same report, the same files each time and on any number of threads
//! (`testsupport/gen_model.rs`, `gen_report.rs`).

#[path = "../../../testsupport/gen_model.rs"]
mod gen_model;
#[path = "../../../testsupport/gen_report.rs"]
mod gen_report;
#[path = "../../../testsupport/gen_values.rs"]
mod gen_values;
#[path = "../../../testsupport/mac_names.rs"]
mod mac_names;
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use bicraft_diff::{Input, Options};
use bicraft_model::SemanticModel;
use bicraft_pbip::{ModelFormat, Project, ProjectIds, ReportFormat};
use bicraft_report::Report;

type Files = Vec<(String, Vec<u8>)>;

/// Every file under `dir`, by path.
fn files(dir: &Path) -> Files {
    let mut out = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(dir).unwrap().to_str().unwrap();
                out.push((name.replace('\\', "/"), std::fs::read(&path).unwrap()));
            }
        }
    }
    out.sort();
    out
}

fn ids() -> ProjectIds {
    ProjectIds {
        semantic_model_logical_id: "00000000-0000-4000-8000-000000000001".into(),
        report_logical_id: "00000000-0000-4000-8000-000000000002".into(),
        page_name: "page".into(),
    }
}

/// A new project holding `model` in `format`.
fn create(dir: &Path, model: &SemanticModel, format: ModelFormat) -> Result<Project, String> {
    bicraft_pbip::create_project_with_ids(dir, "P", model, format, &ids()).map_err(|e| e.to_string())
}

/// The project as its folder shows it.
fn reopened(project: &Project) -> Result<Project, String> {
    bicraft_pbip::locate(&project.root.join("P.pbip")).map_err(|e| e.to_string())
}

fn identical(before: &Input<'_>, after: &Input<'_>) -> Result<(), String> {
    let d = bicraft_diff::diff(before, after, &Options::default());
    match d.changes.first() {
        None => Ok(()),
        Some(c) => Err(format!(
            "the diff sees a change: {}",
            serde_json::to_string(c).unwrap()
        )),
    }
}

/// Runs `check` with a folder of its own for each case.
fn in_folders<T>(
    name: &str,
    check: impl Fn(&T, &Path) -> Result<(), String>,
) -> impl Fn(&T) -> Result<(), String> {
    let tmp = tempdir::TempDir::new(name);
    let next = AtomicU64::new(1);
    move |x| {
        let dir = tmp.join(next.fetch_add(1, Ordering::Relaxed).to_string());
        let result = check(x, &dir);
        let _ = std::fs::remove_dir_all(dir);
        result
    }
}

/// A model in a TMDL project, moved to a TMSL one, back, and once more.
#[test]
fn generated_models_read_back_equal() {
    let check = |model: &SemanticModel, dir: &Path| {
        let model = &gen_model::as_tmdl(model);
        let mut read = model.clone();
        let mut written: Vec<Files> = Vec::new();
        for (i, format) in [
            ModelFormat::Tmdl,
            ModelFormat::Tmsl,
            ModelFormat::Tmdl,
            ModelFormat::Tmsl,
        ]
        .into_iter()
        .enumerate()
        {
            let project = create(&dir.join(i.to_string()), &read, format)?;
            read = bicraft_pbip::read_model(&reopened(&project)?).map_err(|e| e.to_string())?;
            gen_model::same(model, &read)?;
            let model_input = |m| Input {
                model: Some(m),
                ..Input::default()
            };
            identical(&model_input(model), &model_input(&read))?;
            let folder = files(&project.root);
            bicraft_pbip::save_model(&project, &read).map_err(|e| e.to_string())?;
            if files(&project.root) != folder {
                return Err("saving the model read changes its files".into());
            }
            written.push(folder);
        }
        // (a `model.bim` sorts the keys of every object, so JSON kept in TMDL may come back sorted)
        if written[1] != written[3] {
            return Err("the way through TMDL changes model.bim".into());
        }
        Ok(())
    };
    gen_model::run(60, gen_model::TMDL, in_folders("pbip-models", check));
}

fn report_input(report: &Report) -> Input<'_> {
    Input {
        report: Some(report),
        ..Input::default()
    }
}

fn as_pbir(report: &Report) -> Report {
    let (page, visual) = (
        bicraft_versions::PAGE.url(),
        bicraft_versions::VISUAL_CONTAINER.url(),
    );
    gen_report::as_pbir(report, &page, &visual)
}

/// A report saved over the blank one of a new project.
#[test]
fn generated_reports_read_back_equal() {
    let check = |report: &Report, dir: &Path| {
        let project = create(dir, &SemanticModel::default(), ModelFormat::Tmdl)?;
        bicraft_pbip::save_report(&project, report).map_err(|e| e.to_string())?;
        let folder = files(&project.root);
        let back = bicraft_pbip::read_report(&reopened(&project)?).map_err(|e| e.to_string())?;
        gen_report::same(&as_pbir(report), &as_pbir(&back))?;
        identical(&report_input(report), &report_input(&back))?;
        bicraft_pbip::save_report(&project, &back).map_err(|e| e.to_string())?;
        if files(&project.root) != folder {
            return Err("saving the report read changes its files".into());
        }
        mac_names::check(&project.root)
    };
    gen_report::run(60, gen_report::PBIR, in_folders("pbip-reports", check));
}

/// A legacy report in a project, which its first save turns into PBIR.
#[test]
fn generated_legacy_reports_read_back_equal() {
    const EMPTY: &str = r#"{"config":"{}","layoutOptimization":0,"sections":[]}"#;
    let base = bicraft_layout::read_layout(EMPTY).unwrap();
    let check = |report: &Report, dir: &Path| {
        let mut report = report.clone();
        report.extra.extend(base.extra.clone());
        let text = bicraft_layout::write_layout(EMPTY, &report).map_err(|e| e.to_string())?;
        let resources: Files = report
            .resources
            .iter()
            .map(|r| (r.path.clone(), r.bytes.clone()))
            .collect();
        let project = create(dir, &SemanticModel::default(), ModelFormat::Tmsl)?;
        let project =
            bicraft_pbip::write_legacy_report(&project, &text, &resources).map_err(|e| e.to_string())?;
        if project.report_format != ReportFormat::Legacy {
            return Err("the project's report is not the legacy one".into());
        }
        let mut back = bicraft_pbip::read_report(&reopened(&project)?).map_err(|e| e.to_string())?;
        let mut kept = bicraft_pbip::read_report_files(&project).map_err(|e| e.to_string())?;
        let mut before = resources;
        before.sort();
        kept.sort();
        if before != kept {
            return Err("the report's files changed".into());
        }
        back.resources.clone_from(&report.resources);
        gen_report::same(&gen_report::as_legacy(&report), &gen_report::as_legacy(&back))?;
        identical(&report_input(&report), &report_input(&back))
    };
    gen_report::run(60, gen_report::LEGACY, in_folders("pbip-legacy", check));
}

/// A project of many tables, pages and visuals: its files are written on several threads.
#[test]
fn the_files_do_not_depend_on_the_number_of_threads() {
    let mut model = SemanticModel::default();
    let mut report = Report::default();
    for seed in 1..=40 {
        for mut t in gen_model::model(seed, gen_model::TMDL).tables {
            t.name = format!("{} {}", model.tables.len(), t.name);
            model.tables.push(t);
        }
        for mut p in gen_report::report(seed, gen_report::PBIR).pages {
            p.name = format!("p{}", report.pages.len());
            report.pages.push(p);
        }
    }
    let tmp = tempdir::TempDir::new("pbip-threads");
    let project = create(&tmp.join("p"), &model, ModelFormat::Tmdl).unwrap();
    bicraft_pbip::save_report(&project, &report).unwrap();
    let digest = gen_values::digest(&files(&project.root));
    gen_values::same_on_one_processor("the_files_do_not_depend_on_the_number_of_threads", digest);
}
