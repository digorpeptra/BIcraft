//! BIcraft's environment variables, read through one place.
//!
//! Every `BICRAFT_*` variable is read with [`var`] or [`var_os`], so the settings stay easy to
//! find (`git grep bicraft_env::`).
//!
//! It also decides where BIcraft keeps its per-user folders ([`app_dir`]): the user's profile,
//! or, in portable mode, a `data` folder next to the executable ([`Placement`]).
//!
//! And it makes the temporary folders BIcraft works in ([`scratch`]), and writes files so that a
//! crash or a full disk leaves the old ones ([`files`], [`changes`]), what they hold set aside on the disk
//! while they are made ([`aside`]), noted as they were written ([`placed`]), within the time ([`deadline`])
//! and the room ([`quota`]) a server gives. [`names`] says which names are one file, and which are none.
//! [`paged`] reads a large file where it is asked for.
//! It starts the threads nobody waits for ([`threads`]), and holds the sizes that cut the loops of the crates above
//! ([`seams`]).
//!
//! With the feature `authority`, it reads the authorities of the user's organization for every TLS
//! client ([`authority`]), which send their requests through the proxy the network needs ([`proxy`]).
//!
//! A foundation crate: no workspace dependency, usable by every layer (`cargo xtask layers`).

pub mod aside;
#[cfg(feature = "authority")]
pub mod authority;
pub mod changes;
pub mod deadline;
pub mod encode;
pub mod files;
pub mod letters;
pub mod names;
pub mod paged;
pub mod pause;
pub mod placed;
pub mod proxy;
pub mod quota;
pub mod scratch;
pub mod seams;
pub mod system_proxy;
pub mod threads;
pub mod timings;

use std::env::VarError;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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

/// The user name and password the variables `user` and `password` hold: none when either is
/// missing or the user name is blank (a password may be empty).
pub fn sign_in(user: &str, password: &str) -> Option<(String, String)> {
    let user = var(user).ok().filter(|u| !u.trim().is_empty())?;
    Some((user, var(password).ok()?))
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

/// The file whose presence next to the executable turns portable mode on (any content).
pub const PORTABLE_MARKER: &str = "portable";
/// The folder next to the executable that holds a portable copy's folders.
pub const PORTABLE_DATA: &str = "data";

/// Where BIcraft keeps its folders, decided once per process ([`placement`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    /// The user's own folders ([`app_dir_for`]): no [`PORTABLE_MARKER`] next to the executable.
    PerUser,
    /// Portable mode: every folder under `root`, the [`PORTABLE_DATA`] folder next to the
    /// executable (`root/config`, `root/state`, `root/cache`).
    Portable { root: PathBuf },
    /// The marker is there but `root` could not be created or written (a read-only medium): the
    /// user's own folders instead.
    PortableUnwritable { root: PathBuf },
}

impl Placement {
    /// The placement for an executable in `exe_dir`, with or without the marker next to it,
    /// and whether its data folder could be created and written.
    pub fn choose(exe_dir: Option<&Path>, marker: bool, writable: bool) -> Placement {
        match exe_dir {
            Some(dir) if marker => {
                let root = dir.join(PORTABLE_DATA);
                if writable {
                    Placement::Portable { root }
                } else {
                    Placement::PortableUnwritable { root }
                }
            }
            _ => Placement::PerUser,
        }
    }

    /// One line saying where the folders are when it is not the usual place; `None` for
    /// [`Placement::PerUser`].
    pub fn note(&self) -> Option<String> {
        match self {
            Placement::PerUser => None,
            Placement::Portable { root } => {
                Some(format!("portable mode: settings and state in {}", root.display()))
            }
            Placement::PortableUnwritable { root } => Some(format!(
                "portable mode is off: {} cannot be created or written; using this user's folders",
                root.display()
            )),
        }
    }
}

/// This process's [`Placement`]: portable when a [`PORTABLE_MARKER`] file sits next to the
/// running executable and its [`PORTABLE_DATA`] folder can be created and written. Decided on the
/// first call; a fallback to the user's folders is said once, on stderr.
pub fn placement() -> &'static Placement {
    static PLACEMENT: OnceLock<Placement> = OnceLock::new();
    PLACEMENT.get_or_init(|| {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf));
        let marker = exe_dir
            .as_ref()
            .is_some_and(|d| d.join(PORTABLE_MARKER).is_file());
        let writable = marker
            && exe_dir
                .as_ref()
                .is_some_and(|d| can_write(&d.join(PORTABLE_DATA)));
        let p = Placement::choose(exe_dir.as_deref(), marker, writable);
        if let (Placement::PortableUnwritable { .. }, Some(note)) = (&p, p.note()) {
            eprintln!("bicraft: {note}");
        }
        p
    })
}

/// Whether `dir` exists or can be created, and a file can be written in it.
fn can_write(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".write-test-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    // a probe that cannot be removed is left: it is empty and named for the process
    let _ = std::fs::remove_file(&probe);
    ok
}

/// BIcraft's own folder of kind `folder` on this system: under the portable data folder in
/// portable mode, else the user's own ([`app_dir_for`]); `None` when the variables it derives
/// from are unset. See [`dir_for`].
pub fn app_dir(folder: Folder) -> Option<PathBuf> {
    dir_for(placement(), Os::current(), folder, |n| std::env::var_os(n))
}

/// [`app_dir`]'s sub-folder `sub`, unless the environment variable `override_var` names a folder
/// (non-empty), which wins. See [`subdir_for`].
pub fn app_subdir(folder: Folder, sub: &str, override_var: &str) -> Option<PathBuf> {
    subdir_for(
        var_os(override_var),
        placement(),
        Os::current(),
        folder,
        sub,
        |n| std::env::var_os(n),
    )
}

/// The folder of kind `folder` for `placement` on `os`: `config`, `state` or `cache` under a
/// portable root, else [`app_dir_for`].
pub fn dir_for(
    placement: &Placement,
    os: Os,
    folder: Folder,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    match placement {
        Placement::Portable { root } => Some(root.join(match folder {
            Folder::Config => "config",
            Folder::State => "state",
            Folder::Cache => "cache",
        })),
        Placement::PerUser | Placement::PortableUnwritable { .. } => app_dir_for(os, folder, env),
    }
}

/// The order of a sub-folder's choice: `override_dir` (a folder an explicit `BICRAFT_*`
/// variable names; empty counts as unset), then `sub` under [`dir_for`] (portable or per-user).
pub fn subdir_for(
    override_dir: Option<OsString>,
    placement: &Placement,
    os: Os,
    folder: Folder,
    sub: &str,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    match override_dir.filter(|d| !d.is_empty()) {
        Some(d) => Some(PathBuf::from(d)),
        None => dir_for(placement, os, folder, env).map(|d| d.join(sub)),
    }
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
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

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
    fn the_marker_puts_every_folder_next_to_the_executable() {
        let exe = Path::new("stick").join("BIcraft");
        let e = [("APPDATA", r"C:\R"), ("LOCALAPPDATA", r"C:\L"), ("HOME", "/h")];
        let portable = Placement::choose(Some(&exe), true, true);
        let root = exe.join(PORTABLE_DATA);
        assert_eq!(portable, Placement::Portable { root: root.clone() });
        for os in [Os::Windows, Os::MacOs, Os::Other] {
            let dirs: Vec<PathBuf> = [Folder::Config, Folder::State, Folder::Cache]
                .into_iter()
                .filter_map(|f| dir_for(&portable, os, f, env(&e)))
                .collect();
            assert_eq!(
                dirs.len(),
                3,
                "every folder is known without the environment ({os:?})"
            );
            assert!(dirs.iter().all(|d| d.starts_with(&root)), "{dirs:?}");
            assert!(dirs.iter().all(|d| d != &root), "each kind has its own folder");
            assert_ne!(dirs.first(), dirs.get(1));
            assert_ne!(dirs.get(1), dirs.get(2));
            // no environment at all: the same folders
            assert_eq!(
                dir_for(&portable, os, Folder::Cache, env(&[])).as_ref(),
                dirs.get(2)
            );
        }
        assert!(portable.note().is_some_and(|n| n.contains("portable")));
    }

    #[test]
    fn no_marker_or_no_write_keeps_the_users_folders() {
        let exe = Path::new("stick");
        let e = [("APPDATA", r"C:\R"), ("LOCALAPPDATA", r"C:\L"), ("HOME", "/h")];
        let off = Placement::choose(Some(exe), false, true);
        assert_eq!(off, Placement::PerUser);
        assert_eq!(off.note(), None);
        assert_eq!(Placement::choose(None, true, true), Placement::PerUser);
        let unwritable = Placement::choose(Some(exe), true, false);
        assert!(matches!(&unwritable, Placement::PortableUnwritable { root } if root.starts_with(exe)));
        assert!(
            unwritable.note().is_some_and(|n| n.contains("cannot")),
            "the fallback is said"
        );
        for os in [Os::Windows, Os::MacOs, Os::Other] {
            for f in [Folder::Config, Folder::State, Folder::Cache] {
                let user = app_dir_for(os, f, env(&e));
                assert_eq!(dir_for(&off, os, f, env(&e)), user);
                assert_eq!(dir_for(&unwritable, os, f, env(&e)), user);
                assert!(user.is_some_and(|u| !u.starts_with(exe)));
            }
        }
    }

    #[test]
    fn an_explicit_folder_variable_wins_over_portable_mode() {
        let exe = Path::new("stick");
        let portable = Placement::choose(Some(exe), true, true);
        let mine = if cfg!(windows) {
            r"D:\journals"
        } else {
            "/journals"
        };
        let chosen = subdir_for(
            Some(mine.into()),
            &portable,
            Os::current(),
            Folder::State,
            "recovery",
            env(&[]),
        );
        assert_eq!(chosen.as_deref(), Some(Path::new(mine)));
        // unset or empty: the portable sub-folder
        for unset in [None, Some(OsString::new())] {
            let chosen = subdir_for(
                unset,
                &portable,
                Os::current(),
                Folder::State,
                "recovery",
                env(&[]),
            );
            assert!(chosen.is_some_and(|c| c.starts_with(exe) && c.ends_with("recovery")));
        }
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
