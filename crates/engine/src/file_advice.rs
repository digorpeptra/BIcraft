//! What to do about a file that cannot be opened: the closest name when there is none, and what a file
//! that is not a readable package is instead.
//!
//! Role: describe path error

use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};

use bicraft_visuals::suggest;
use serde_json::Value;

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

/// `context`, the context of an M error ([`crate::m_error_context`]), with the file of a near name when the one a query
/// reads is not in its folder (`closest`, and at the end of the suggestion's text). Only a folder that `roots` allow is
/// looked in, and never for a caller a server gave model roles.
pub(crate) fn near_file(mut context: Value, roots: &[PathBuf]) -> Value {
    let Some(said) = context
        .get_mut("suggestion")
        .filter(|s| s.get("kind").and_then(Value::as_str) == Some("missing_file"))
        .and_then(Value::as_object_mut)
    else {
        return context;
    };
    let near = said.get("path").and_then(Value::as_str).and_then(|p| {
        let path = Path::new(p);
        let path = match path.is_absolute() {
            true => path.to_path_buf(),
            false => roots.first()?.join(path),
        };
        // (as `File.Contents` reads: links resolved, inside an allowed folder)
        let folder = std::fs::canonicalize(path.parent()?).ok()?;
        let within = |r: &PathBuf| std::fs::canonicalize(r).is_ok_and(|r| folder.starts_with(r));
        let allowed = roots.iter().any(within) && crate::call_scope::served_now().is_none();
        (allowed && !path.exists()).then(|| closest(&path)).flatten()
    });
    if let Some(near) = near {
        if let Some(Value::String(text)) = said.get_mut("text") {
            text.push_str(&format!(" Did you mean `{near}`?"));
        }
        said.insert("closest".into(), Value::String(near));
    }
    context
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
