//! What a model costs to load from its files, to save, to open again and to refresh, counted: the bytes
//! allocated, against a reviewed file (`counts_of_files.txt`), since a shared machine times nothing well
//! (docs/dev/checks.md, "The engine's work, counted").
//!
//! The counts are those of one thread: the test starts itself again with `BICRAFT_SCAN_THREADS=1`, which every
//! reader and writer asks for how many threads share its work.

use std::fmt::Write as _;
use std::process::Command;

use bicraft_engine::Session;
use serde_json::{Value, json};

use super::{TempDir, models, star};

const ROWS: u64 = 200_000;

/// Bytes under which a tenth more says nothing.
const SLACK: u64 = 1 << 20;

fn reviewed() -> String {
    format!(
        "{}/../engine/tests/work_counts/counts_of_files.txt",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn run(s: &mut Session, id: &str, p: &Value) {
    s.execute(id, p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
}

/// The bytes each step over the files of `kind` allocates.
fn steps(kind: &str) -> Vec<(&'static str, u64)> {
    let dir = TempDir::new("work-counts-files");
    let pbix = dir.join("model.pbix");
    let commands = if kind == "star" {
        star::build(ROWS, &dir, &pbix)
    } else {
        let drawn = models::model(kind, 1, ROWS).unwrap();
        models::write_csv(&drawn, &dir, 1).unwrap();
        models::build_commands(&drawn, &dir, &pbix)
    };
    let (save, load) = commands.split_last().unwrap();
    assert_eq!(save["command"], "file.save_as");
    let bytes = |f: &mut dyn FnMut()| allocation_counter::measure(f).bytes_total;
    let mut s = Session::new();
    let loaded = bytes(&mut || {
        for c in load {
            run(&mut s, c["command"].as_str().unwrap(), &c["params"]);
        }
    });
    let saved = bytes(&mut || run(&mut s, "file.save_as", &save["params"]));
    let mut s = Session::new();
    let opened = bytes(&mut || run(&mut s, "file.open", &json!({"path": pbix.display().to_string()})));
    let p = json!({"full": true, "data_root": dir.display().to_string()});
    let refreshed = bytes(&mut || run(&mut s, "model.refresh", &p));
    // (an import reads its rows when they are first needed: here as they are saved)
    vec![
        ("load and save", loaded + saved),
        ("open", opened),
        ("refresh", refreshed),
    ]
}

const ALONE: &str = "BICRAFT_WORK_COUNTS_ALONE";

#[test]
fn no_file_costs_a_tenth_more_than_the_reviewed_counts() {
    if std::env::var(ALONE).is_err() {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args([
            "--exact",
            "files::no_file_costs_a_tenth_more_than_the_reviewed_counts",
            "--nocapture",
        ]);
        let out = c
            .env(ALONE, "1")
            .env("BICRAFT_SCAN_THREADS", "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
        return;
    }
    let mut now = String::new();
    for kind in ["star", "ledger", "events"] {
        for (step, bytes) in steps(kind) {
            writeln!(now, "{kind}, {step}: {bytes}").unwrap();
        }
    }
    let mode = std::env::var("BICRAFT_WORK_COUNTS").unwrap_or_default();
    if mode == "accept" {
        let head = "# The bytes each step over the files of a model of 200,000 rows allocates, on one thread: the test\n\
                    # `work_counts` fails over a tenth more; `cargo xtask work-counts --accept` writes them.\n\n";
        std::fs::write(reviewed(), format!("{head}{now}")).unwrap();
        return;
    }
    let was = std::fs::read_to_string(reviewed()).unwrap();
    let red = more(&was, &now);
    assert!(
        red.is_empty(),
        "over a tenth more than {} says:\n{}\nIf the change is worth it, `cargo xtask work-counts --accept`; say why \
         in the commit.",
        reviewed(),
        red.join("\n")
    );
}

/// The steps that allocate over a tenth more than `was` says, or that it does not know.
fn more(was: &str, now: &str) -> Vec<String> {
    let of = |text: &str| -> Vec<(String, u64)> {
        let lines = text.lines().filter_map(|l| l.rsplit_once(": "));
        lines
            .filter_map(|(k, n)| Some((k.to_string(), n.parse().ok()?)))
            .collect()
    };
    let was = of(was);
    let red = of(now).into_iter().filter_map(|(step, now)| {
        let Some((_, was)) = was.iter().find(|(k, _)| *k == step) else {
            return Some(format!("{step}: {now} bytes, never counted"));
        };
        super::over(*was, now, SLACK).then(|| format!("{step}: {was} bytes before, {now} after"))
    });
    red.collect()
}
