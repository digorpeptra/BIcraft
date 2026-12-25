//! What to do about a file that cannot be opened: the closest name when there is none, and what a file
//! that is not a readable package is instead.
//!
//! Role: describe path error

use std::io::{ErrorKind, Read as _};
use std::path::Path;

use bicraft_visuals::suggest;

/// Most names of a folder looked at for the closest one.
const MAX_NAMES: usize = 10_000;

/// `error`, about the file `path`, followed by what to do about it, once.
pub fn advised(path: &Path, error: String) -> String {
    let advice = match path.metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => closest(path).map(|n| format!("did you mean `{n}`?")),
        Ok(m) if m.is_file() && error.contains("not a valid package") => {
            Some(package_state(path).to_string())
        }
        _ => None,
    };
    match advice {
        Some(a) if !error.contains("did you mean") && !error.contains(&a) => format!("{error}; {a}"),
        _ => error,
    }
}

/// The name in the same folder closest to a file that is not there, written as `path` is.
fn closest(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
    let names: Vec<String> = std::fs::read_dir(folder.unwrap_or(Path::new(".")))
        .ok()?
        .take(MAX_NAMES)
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    let found = suggest(name, names.iter().map(String::as_str))?;
    Some(path.with_file_name(found).display().to_string())
}

/// What a file that is not a readable package is instead.
fn package_state(path: &Path) -> &'static str {
    let mut head = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(4).read_to_end(&mut head));
    match (read, head.as_slice()) {
        (Ok(_), []) => "the file is empty",
        (Ok(_), [b'P', b'K', ..]) => {
            "the file starts as a package and is damaged or cut short: copy or download it again"
        }
        _ => "whatever its name says, the file is no .pbix, .pbit or .xlsx",
    }
}
