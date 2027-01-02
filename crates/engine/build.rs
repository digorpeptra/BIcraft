//! Compiles the TypeScript of BIcraft's own visuals once, when BIcraft is built, so that no run of the program
//! does it again: each `*_visual.ts` of `src/` (and the Spec visual's `visual.ts`) with what it imports becomes one
//! small script, and all of them the file `visual_scripts.bin` of `OUT_DIR` that `src/ready_scripts.rs` reads.
//!
//! What a visual takes from the program itself (its names, its settings, its phrases and cultures, the map's
//! outlines) is not known here: a name that starts with `READY_PLACE_` stands in its place, and the program puts it in.
//! `ready_scripts.rs` has the test that each script is then, byte for byte, what the compiler makes of the visual.
//!
//! Role: compress visual

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The folders of `src/` with the visuals' modules, in the order a module is looked for once it is not beside its
/// visual.
const FOLDERS: [&str; 4] = ["chart_pack", "table_pack", "spec_visual", "bvis"];
/// The folder of the runtime they share, `src/runtime` in a visual's project.
const RUNTIME: &str = "visual_runtime";
/// The modules the program writes, and the names they give what it puts there.
const WRITTEN: [(&str, &[&str]); 3] = [
    ("src/runtime/identity_keys.ts", &["KEYS", "SECTIONS"]),
    ("src/runtime/catalog.ts", &["CULTURES", "REGIONS", "WORDS"]),
    ("src/map_data.ts", &["MAP_DATA", "MAP_POSTALS", "MAP_TOWNS"]),
];
/// The module that registers a visual.
const PLUGIN: &str = "__bicraft_plugin.js";

/// A visual's name (`ring`) and its project's files.
type Visual = (String, BTreeMap<String, String>);

fn main() -> Result<(), String> {
    let mut modules: BTreeMap<&str, BTreeMap<String, String>> = BTreeMap::new();
    for folder in FOLDERS.into_iter().chain([RUNTIME]) {
        println!("cargo:rerun-if-changed=src/{folder}");
        modules.insert(folder, typescript(&Path::new("src").join(folder))?);
    }
    let visuals = visuals(&modules);
    let options = bicraft_tsbuild::Options {
        global: Some("READY_PLACE_GUID".into()),
        minify: true,
        ..Default::default()
    };
    let scripts: Mutex<BTreeMap<&str, Result<String, String>>> = Mutex::default();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get()) {
            scope.spawn(|| {
                while let Some((name, files)) = visuals.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let script = bicraft_tsbuild::bundle_with(files, PLUGIN, &options).map(|out| out.js);
                    if let Ok(mut all) = scripts.lock() {
                        all.insert(name, script);
                    }
                }
            });
        }
    });
    let scripts = scripts.into_inner().map_err(|e| e.to_string())?;
    let packed = pack(&scripts)?;
    let out = std::env::var("OUT_DIR").map_err(|e| e.to_string())?;
    std::fs::write(Path::new(&out).join("visual_scripts.bin"), packed).map_err(|e| e.to_string())
}

/// The `.ts` files of `dir`, by name.
fn typescript(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    let bad = |e: std::io::Error| format!("{}: {e}", dir.display());
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).map_err(bad)? {
        let path = entry.map_err(bad)?.path();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if name.ends_with(".ts") {
            out.insert(name, std::fs::read_to_string(&path).map_err(bad)?);
        }
    }
    Ok(out)
}

/// The project of every visual: more modules than it imports, which the compiler leaves out.
fn visuals(modules: &BTreeMap<&str, BTreeMap<String, String>>) -> Vec<Visual> {
    let mut common: BTreeMap<String, String> = BTreeMap::new();
    for (name, text) in modules.get(RUNTIME).into_iter().flatten() {
        common.insert(format!("src/runtime/{name}"), text.clone());
    }
    for (path, names) in WRITTEN {
        let mut text = String::from("\"use strict\";\n");
        for name in names {
            let _ = writeln!(text, "export const {name}: any = READY_PLACE_{name};");
        }
        common.insert(path.into(), text);
    }
    common.insert(
        PLUGIN.into(),
        bicraft_tsbuild::plugin_module(&bicraft_tsbuild::Plugin {
            entry: "src/visual.ts",
            class: "Visual",
            guid: "READY_PLACE_GUID",
            display_name: "READY_PLACE_DISPLAY_NAME",
            api_version: "READY_PLACE_API_VERSION",
        }),
    );
    let mut out = Vec::new();
    for folder in FOLDERS {
        for (file, text) in modules.get(folder).into_iter().flatten() {
            let name = match file.strip_suffix("_visual.ts") {
                Some(name) => name,
                None if file == "visual.ts" => "spec",
                None => continue,
            };
            let mut files = common.clone();
            for from in [folder].into_iter().chain(FOLDERS) {
                for (name, text) in modules.get(from).into_iter().flatten() {
                    files.entry(format!("src/{name}")).or_insert_with(|| text.clone());
                }
            }
            files.insert("src/visual.ts".into(), text.clone());
            out.push((name.to_string(), files));
        }
    }
    out
}

/// The scripts in one deflated text, the pieces they share written once: for each script a line `name \t from+count
/// \t from+count…`, the runs of pieces it is made of; an empty line; then the pieces. A piece ends at a `;`, which is left out.
fn pack(scripts: &BTreeMap<&str, Result<String, String>>) -> Result<Vec<u8>, String> {
    let mut pieces: Vec<&str> = Vec::new();
    let mut at: HashMap<&str, usize> = HashMap::new();
    let mut text = String::new();
    for (name, script) in scripts {
        let script = script.as_ref().map_err(|e| format!("the visual `{name}`: {e}"))?;
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for piece in script.split(';') {
            // (the piece after the one before, when it is the same: long runs)
            let follows = runs.last().map(|(from, count)| from + count);
            let n = follows
                .filter(|n| pieces.get(*n) == Some(&piece))
                .unwrap_or_else(|| {
                    *at.entry(piece).or_insert_with(|| {
                        pieces.push(piece);
                        pieces.len() - 1
                    })
                });
            match runs.last_mut() {
                Some((from, count)) if *from + *count == n => *count += 1,
                _ => runs.push((n, 1)),
            }
        }
        text.push_str(name);
        for (from, count) in runs {
            let _ = write!(text, "\t{from}+{count}");
        }
        text.push('\n');
    }
    text.push('\n');
    text.push_str(&pieces.join(";"));
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    z.finish().map_err(|e| e.to_string())
}
