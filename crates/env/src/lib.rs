//! BIcraft's environment variables, read through one place.
//!
//! Every `BICRAFT_*` variable is read with [`var`] or [`var_os`], so the settings stay easy to
//! find (`git grep bicraft_env::`).
//!
//! A foundation crate: no workspace dependency, usable by every layer (`cargo xtask layers`).

use std::env::VarError;
use std::ffi::OsString;
use std::path::PathBuf;

/// Prefix of every BIcraft environment variable.
pub const PREFIX: &str = "BICRAFT_";

/// `std::env::var_os(name)`.
pub fn var_os(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}

/// `std::env::var(name)`.
pub fn var(name: &str) -> Result<String, VarError> {
    match var_os(name) {
        None => Err(VarError::NotPresent),
        Some(v) => v.into_string().map_err(VarError::NotUnicode),
    }
}

/// The kind of per-user folder BIcraft keeps files in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    /// Settings, the control channel's token file, sign-ins.
    Config,
    /// Data kept between runs that is not a setting: the recovery journals.
    State,
    /// Data that can be rebuilt: the aggregation cache.
    Cache,
}

/// The operating systems whose per-user folders differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    /// Linux and the other Unix systems: the XDG base directories.
    Other,
}

impl Os {
    /// The system this binary was built for.
    pub const fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else {
            Os::Other
        }
    }
}

/// BIcraft's own per-user folder of kind `folder` on this system; `None` when the variables it
/// derives from are unset. See [`app_dir_for`].
pub fn app_dir(folder: Folder) -> Option<PathBuf> {
    app_dir_for(Os::current(), folder, |n| std::env::var_os(n))
}

/// BIcraft's per-user folder of kind `folder` on `os`, reading the environment through `env`:
///
/// - Windows: `%APPDATA%\BIcraft` for settings, `%LOCALAPPDATA%\bicraft` for state and cache;
/// - macOS: `~/Library/Application Support/BIcraft` for settings and state,
///   `~/Library/Caches/BIcraft` for the cache;
/// - elsewhere: `bicraft` under `$XDG_CONFIG_HOME`, `$XDG_STATE_HOME` or `$XDG_CACHE_HOME` (an
///   absolute path; else `~/.config`, `~/.local/state`, `~/.cache`).
///
/// Empty variables count as unset.
pub fn app_dir_for(os: Os, folder: Folder, env: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let get = |n: &str| env(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    let home = || get("HOME");
    match os {
        Os::Windows => match folder {
            Folder::Config => get("APPDATA").map(|d| d.join("BIcraft")),
            Folder::State | Folder::Cache => get("LOCALAPPDATA").map(|d| d.join("bicraft")),
        },
        Os::MacOs => {
            let library = home()?.join("Library");
            Some(match folder {
                Folder::Config | Folder::State => library.join("Application Support").join("BIcraft"),
                Folder::Cache => library.join("Caches").join("BIcraft"),
            })
        }
        Os::Other => {
            let (var, fallback): (&str, &[&str]) = match folder {
                Folder::Config => ("XDG_CONFIG_HOME", &[".config"]),
                Folder::State => ("XDG_STATE_HOME", &[".local", "state"]),
                Folder::Cache => ("XDG_CACHE_HOME", &[".cache"]),
            };
            let base = get(var)
                .filter(|p| p.is_absolute())
                .or_else(|| home().map(|h| fallback.iter().fold(h, |p, s| p.join(s))))?;
            Some(base.join("bicraft"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
        move |n| vars.iter().find(|(k, _)| *k == n).map(|(_, v)| OsString::from(v))
    }

    #[test]
    fn macos_folders_are_under_library() {
        let e = [("HOME", "/Users/u"), ("XDG_CONFIG_HOME", "/x")];
        let config = app_dir_for(Os::MacOs, Folder::Config, env(&e)).unwrap();
        let cache = app_dir_for(Os::MacOs, Folder::Cache, env(&e)).unwrap();
        assert!(config.starts_with("/Users/u/Library/Application Support"));
        assert!(cache.starts_with("/Users/u/Library/Caches"));
        assert_eq!(app_dir_for(Os::MacOs, Folder::State, env(&e)), Some(config));
        assert_eq!(app_dir_for(Os::MacOs, Folder::Config, env(&[])), None);
    }

    #[test]
    fn other_unix_folders_follow_xdg() {
        // absolute on the machine running the test
        let abs = if cfg!(windows) { r"C:\c" } else { "/c" };
        let e = [
            ("HOME", "/home/u"),
            ("XDG_CACHE_HOME", abs),
            ("XDG_CONFIG_HOME", "rel"),
        ];
        let cache = app_dir_for(Os::Other, Folder::Cache, env(&e)).unwrap();
        assert!(cache.starts_with(abs));
        // a relative XDG variable is ignored, as the XDG spec says
        let config = app_dir_for(Os::Other, Folder::Config, env(&e)).unwrap();
        assert!(config.starts_with("/home/u/.config"));
        let state = app_dir_for(
            Os::Other,
            Folder::State,
            env(&[("HOME", "/home/u"), ("XDG_STATE_HOME", "")]),
        )
        .unwrap();
        assert!(state.starts_with("/home/u/.local/state"));
    }

    #[test]
    fn windows_settings_roam_and_the_rest_stays_local() {
        let e = [("APPDATA", r"C:\R"), ("LOCALAPPDATA", r"C:\L"), ("HOME", "/h")];
        assert!(
            app_dir_for(Os::Windows, Folder::Config, env(&e))
                .unwrap()
                .starts_with(r"C:\R")
        );
        assert!(
            app_dir_for(Os::Windows, Folder::Cache, env(&e))
                .unwrap()
                .starts_with(r"C:\L")
        );
        assert!(
            app_dir_for(Os::Windows, Folder::State, env(&e))
                .unwrap()
                .starts_with(r"C:\L")
        );
    }

    #[test]
    fn real_environment_unset() {
        assert!(var_os("BICRAFT_ENV_TEST_SURELY_UNSET_7F3A").is_none());
        assert!(matches!(
            var("BICRAFT_ENV_TEST_SURELY_UNSET_7F3A"),
            Err(VarError::NotPresent)
        ));
    }
}
