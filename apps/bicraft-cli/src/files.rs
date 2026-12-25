//! What to do about a file that cannot be read, added to the engine's message, and outputs written
//! whole or not at all.
//! Role: describe path error (cli)

use std::io::ErrorKind;
use std::path::Path;

/// `error` with the file it is about named, and what to do about it: `paths` are the files the
/// subcommand was given, the one the message is about being the one it names.
pub(crate) fn explain(paths: &[&str], error: String) -> String {
    let named = paths.iter().filter(|p| !p.is_empty() && error.contains(**p));
    let (path, text) = match (named.max_by_key(|p| p.len()), paths) {
        (Some(p), _) => (*p, error),
        (None, [one]) => (*one, format!("{one}: {error}")),
        (None, _) => return error,
    };
    // Windows: ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION
    if cfg!(windows) && (text.contains("(os error 32)") || text.contains("(os error 33)")) {
        return text + "; another program has it open (Power BI Desktop?): close it there, or work on a copy";
    }
    bicraft_engine::advised_about_file(Path::new(path), text)
}

/// Writes `bytes` to `path` through a file next to it, so that an error leaves the file that was
/// there. A device or a pipe (`/dev/stdout`) is written to directly.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let there = std::fs::metadata(path);
    if there.as_ref().is_ok_and(|m| !m.is_file()) {
        return std::fs::write(path, bytes);
    }
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
    if let Some(d) = folder {
        // `write_atomic` makes the folders it lacks; a mistyped one is an error here
        std::fs::metadata(d)?;
    }
    match crate::setup::fsio::write_atomic(path, bytes) {
        // a file that may be written in a folder where none may be added
        Err(e) if e.kind() == ErrorKind::PermissionDenied && there.is_ok() => std::fs::write(path, bytes),
        done => done,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir::TempDir;

    #[test]
    fn says_what_to_do() {
        let dir = TempDir::new("cli-files");
        let at = |n: &str| dir.join(n).display().to_string();
        for (name, bytes) in [
            ("sales.pbix", &b"PK\x03\x04 cut"[..]),
            ("empty.pbix", b""),
            ("text.pbix", b"text"),
        ] {
            std::fs::write(at(name), bytes).unwrap();
        }
        let missing = explain(&[&at("slaes.pbix")], "not found".into());
        assert!(missing.starts_with(&at("slaes.pbix")), "{missing}");
        assert!(
            missing.contains(&format!("did you mean `{}`", at("sales.pbix"))),
            "{missing}"
        );
        for (name, words) in [
            ("sales.pbix", "cut short"),
            ("empty.pbix", "is empty"),
            ("text.pbix", "no .pbix"),
        ] {
            let e = format!("{}: not a valid package", at(name));
            let text = explain(&["other", &at(name)], e.clone());
            assert!(text.starts_with(&e) && text.contains(words), "{text}");
        }
        // which of two files is not said: neither is blamed
        assert_eq!(explain(&["a", "b"], "failed".into()), "failed");
    }

    #[test]
    fn an_output_in_a_missing_folder_is_an_error() {
        let dir = TempDir::new("cli-files-out");
        assert!(write_whole(&dir.join("no/out.xml"), b"x").is_err());
        assert!(!dir.join("no").exists());
        write_whole(&dir.join("out.xml"), b"x").unwrap();
        assert_eq!(std::fs::read(dir.join("out.xml")).unwrap(), b"x");
    }
}
