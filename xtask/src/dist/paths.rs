//! The paths of the machine that builds a release, kept out of what it publishes (G1064).
//!
//! Role: redact path (cli)
//!
//! A panic's message, and every `file!()`, hold the place of the source as the compiler was given it:
//! the sources of the crates are under the builder's own folder, whose name is often a person's.
//! [`flags`] has rustc write a neutral place instead, for the programs and for the browser app inside
//! them, and [`found`] looks for what was left in the files before they are packed.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A folder of the builder's machine, and what stands for it in a program.
type Folder = (PathBuf, &'static str);

/// The folders that say who or what built: the user's, cargo's, the repository and its build output.
/// rustc goes by the last one that matches, so what is inside another comes after it.
fn folders(target_dir: &Path) -> Vec<Folder> {
    let set = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let home = set(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    let cargo = set("CARGO_HOME").or_else(|| home.as_ref().map(|h| h.join(".cargo")));
    let mut all: Vec<Folder> = Vec::new();
    all.extend(home.map(|p| (p, "/builder")));
    all.extend(cargo.map(|p| (p, "/cargo")));
    all.push((crate::root(), "/bicraft"));
    all.push((target_dir.to_path_buf(), "/build"));
    all
}

/// The compiler's options that write the neutral places.
fn remaps(folders: &[Folder]) -> Vec<String> {
    folders
        .iter()
        .map(|(from, to)| format!("--remap-path-prefix={}={to}", from.display()))
        .collect()
}

/// Gives the rustc that `cargo` starts for a `--target` the options `more`, those of the caller's own
/// `RUSTFLAGS`, and the neutral places. One variable holds them all: cargo reads a single one, and this
/// one alone takes a path with a space.
pub fn flags(cargo: &mut Command, target_dir: &Path, more: &str) {
    const ENCODED: &str = "CARGO_ENCODED_RUSTFLAGS";
    let of = |name: &str| std::env::var(name).unwrap_or_default();
    let words = |s: &str| s.split_whitespace().map(str::to_owned).collect::<Vec<String>>();
    let encoded = of(ENCODED);
    let mut all = if encoded.is_empty() {
        words(&of("RUSTFLAGS"))
    } else {
        encoded.split('\x1f').map(str::to_owned).collect()
    };
    all.extend(words(more));
    all.extend(remaps(&folders(target_dir)));
    cargo.env(ENCODED, all.join("\x1f"));
}

/// The texts of `data` that hold one of `folders`, shortened, each once.
fn among(data: &[u8], folders: &[Folder]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (folder, _) in folders {
        // a folder of one name (`/root`, `/src`) is a word that a program can hold for another reason
        if folder.components().count() < 3 {
            continue;
        }
        let text = folder.display().to_string();
        let mut ways = vec![text.replace('\\', "/")];
        if text.contains('\\') {
            ways.push(text);
        }
        for way in ways {
            let mut at = 0;
            while let Some(i) = data
                .get(at..)
                .and_then(|rest| memchr::memmem::find(rest, way.as_bytes()))
            {
                let start = at.saturating_add(i);
                let end = start.saturating_add(way.len());
                at = end;
                // `/home/me` is not in `/home/meg`
                let rest = data.get(end..).unwrap_or_default();
                if !matches!(rest.first(), Some(b'/' | b'\\')) {
                    continue;
                }
                let more: Vec<u8> = rest
                    .iter()
                    .take(80)
                    .take_while(|b| b.is_ascii_graphic())
                    .copied()
                    .collect();
                let said = format!("{way}{}", String::from_utf8_lossy(&more));
                if !out.contains(&said) {
                    out.push(said);
                }
            }
        }
    }
    out
}

/// What `data`, a file about to be published as `name`, still says of this machine. Refused on Linux,
/// where the programs were seen without any; elsewhere it is told, and the release goes on.
pub fn found(name: &str, data: &[u8], target_dir: &Path) -> Result<(), String> {
    let left = among(data, &folders(target_dir));
    if left.is_empty() {
        return Ok(());
    }
    let shown: Vec<&str> = left.iter().take(5).map(String::as_str).collect();
    let said = format!(
        "dist: {name} holds {} path(s) of this machine: {}",
        left.len(),
        shown.join(", ")
    );
    if cfg!(target_os = "linux") {
        return Err(format!("{said} (docs/dev/releasing.md)"));
    }
    eprintln!("{said}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What rustc writes into a program, with and without the options: the compiler is the judge.
    #[test]
    fn a_program_does_not_say_where_it_was_built() {
        let dir = crate::tempdir::TempDir::new("xtask dist paths");
        let source = dir.join("someone/main.rs");
        std::fs::create_dir_all(dir.join("someone")).unwrap();
        std::fs::write(
            &source,
            "fn main() { if std::env::args().count() > 9 { panic!(\"{}\", file!()) } }",
        )
        .unwrap();
        let folders = [(dir.to_path_buf(), "/builder"), (dir.join("someone"), "/cargo")];
        let built = |options: &[String]| {
            let out = dir.join("program");
            let done = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
                .args(["--edition", "2024", "-Cstrip=symbols", "-o"])
                .arg(&out)
                .args(options)
                .arg(&source)
                .status()
                .unwrap();
            assert!(done.success());
            std::fs::read(&out).unwrap()
        };
        let plain = among(&built(&[]), &folders);
        assert!(plain.iter().any(|p| p.contains("main.rs")), "{plain:?}");
        let neutral = built(&remaps(&folders));
        assert_eq!(among(&neutral, &folders), Vec::<String>::new());
        // the innermost folder gave its name
        let named = |way: &[u8]| memchr::memmem::find(&neutral, way).is_some();
        assert!(named(b"/cargo/main.rs") || named(b"/cargo\\main.rs"));
    }

    #[test]
    fn a_folder_is_found_whole_however_it_is_written() {
        let of = |folder: &str, data: &str| among(data.as_bytes(), &[(PathBuf::from(folder), "/x")]);
        assert_eq!(
            of("/home/me", "a\0/home/me/.cargo/b.rs\0/home/me/c"),
            ["/home/me/.cargo/b.rs", "/home/me/c"]
        );
        assert!(of("/home/me", "/home/meg/a.rs /home/me").is_empty());
        // one name alone says nobody
        assert!(of("/root", "/root/a").is_empty());
    }
}
