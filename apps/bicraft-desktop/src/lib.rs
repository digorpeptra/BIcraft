//! The BIcraft desktop app (`bicraft`): the native shell of the BIcraft UI
//! ([`bicraft_ui::App`], docs/dev/interface.md, "One interface, two shells"). No web engine: the window is
//! egui/eframe over wgpu.
//! This crate supplies what only a native program has (docs/dev/interface.md):
//!
//! - the data sources on worker threads: a local file or project in an engine session
//!   ([`local`], re-read when it changes on disk) and the blocking client of a BIcraft server
//!   ([`remote`]);
//! - the file dialogs, without a modal loop ([`dialogs`]), the settings file ([`prefs`]), `BICRAFT_SERVER_TOKEN`, the OS language;
//! - the screen kept on while a report's pages turn by themselves ([`awake`]);
//! - what draws the window, its graphics card opened ahead ([`graphics`]);
//! - why no window opens, in a box of the system when nobody reads standard error ([`unopened`]);
//! - Windows integration (`--register`: [`register`], [`lnk`]) and the icon.
//!
//! Everything drawn is the shared UI's, so the desktop and the browser look and behave the same.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::path::{Path, PathBuf};

use bicraft_engine::RecoveryConfig;
use bicraft_ui::i18n::Lang;
use bicraft_ui::shell::{Caps, PrefsStore, Shell};
use bicraft_ui::source::{self, Origin};

pub mod awake;
pub mod contrast;
pub mod control;
pub mod dialogs;
pub mod graphics;
pub mod headless;
pub mod lnk;
pub mod local;
pub mod prefs;
pub mod register;
pub mod remote;
pub mod unopened;
#[cfg(any(target_os = "linux", test))]
pub mod window_libs;

pub use bicraft_ui::App;

/// File extensions the app opens (also the Open-with registrations of `--register`).
pub const EXTENSIONS: [&str; 4] = ["pbix", "pbit", "pbip", "bim"];

/// Excel workbooks the Open dialog also offers: `file.open` imports their Power Pivot model
/// (not registered for Open with: Excel owns them).
pub const WORKBOOK_EXTENSIONS: [&str; 2] = ["xlsx", "xlsm"];
/// Other files the Open dialog offers: `file.open` reads them into a new model (M11.36).
pub const OTHER_EXTENSIONS: [&str; 6] = ["vpax", "pbids", "pq", "m", "pqt", "json"];

/// The native shell: worker-thread sources, the Open dialog, the settings file at `prefs`
/// (none: kept in memory), the token of `BICRAFT_SERVER_TOKEN` for Connect to server, and the
/// per-user recovery folder (docs/dev/recovery.md) when there is a settings file.
pub fn shell(prefs: Option<PathBuf>) -> Shell {
    let recovery = prefs.as_ref().and_then(|_| RecoveryConfig::default_dir());
    shell_with(prefs, recovery)
}

/// [`shell`] with an explicit recovery folder (`None`: unsaved edits are not journaled).
pub fn shell_with(prefs: Option<PathBuf>, recovery: Option<PathBuf>) -> Shell {
    let journal = recovery.map(RecoveryConfig::new);
    let for_sources = journal.clone();
    let mut s = Shell::new(Caps::DESKTOP, move |origin, link| {
        let journal = for_sources.clone();
        source::spawn(link, move |link| match origin {
            Origin::Local { path, lang } => local::run(&path, &lang, journal, link),
            Origin::New {
                dir,
                name,
                template,
                lang,
            } => local::run_new(&dir, &name, template.as_deref(), &lang, journal, link),
            Origin::Recovered { id, lang, .. } => local::run_recovered(&id, &lang, journal, link),
            Origin::Template { id, lang, .. } => local::run_template(&id, &lang, journal, link),
            Origin::Remote(server) => remote::run(&server, link),
            // the browser's workspace tabs; the desktop opens workspace files in its server tab
            Origin::Workspace { file, .. } => link.send(bicraft_ui::source::Update::Error(format!(
                "{file}: open it from the server's tab (Open > Browse)"
            ))),
        })
    });
    set_dialogs(&mut s);
    // (a server writes the words of its visuals: each request says in which language)
    s.tell_language = Some(Box::new(remote::say_language));
    s.find_faces = Some(bicraft_ui::shell::FindFaces {
        find: Box::new(find_faces),
        on_server: false,
    });
    s.keep_awake = Some(awake::keep_awake());
    s.now = Some(Box::new(now));
    s.local_offset = Some(Box::new(bicraft_locale::calendar::machine_offset_minutes));
    s.prefs = prefs.map(|p| Box::new(prefs::FileStore(p)) as Box<dyn PrefsStore>);
    s.server_token = bicraft_env::var("BICRAFT_SERVER_TOKEN").unwrap_or_default();
    // the start screen says when settings are kept next to the executable (portable mode)
    s.placement = bicraft_env::placement().clone();
    // the Paste button: the OS clipboard's text (Ctrl+V reads the window's paste event)
    s.read_clipboard = Some(Box::new(|slot: bicraft_ui::canvas::ClipSlot| {
        let text = arboard::Clipboard::new()
            .and_then(|mut c| c.get_text())
            .map_err(|e| e.to_string());
        *slot.borrow_mut() = Some(text);
    }));
    // the proxy is set before the first file, which may be on the other side of it
    s.without_file = Some(Box::new(|id, params| {
        bicraft_engine::Session::new().execute(id, params)
    }));
    // the start screen lists what earlier sessions left unsaved, then the files other running
    // instances hold unsaved edits to (which instance)
    s.recovery_list = journal.map(|cfg| {
        Box::new(move || {
            let mut rows = bicraft_engine::recovery_offers(&cfg);
            rows.extend(bicraft_engine::recovery_held(&cfg));
            rows
        }) as bicraft_ui::shell::RecoveryList
    });
    s
}

/// The app in the native shell, in language `lang_tag` (also the session's UI language).
pub fn app(lang_tag: &str, prefs: Option<PathBuf>) -> App {
    App::new(lang_tag, shell(prefs))
}

/// [`app`] with an explicit recovery folder.
pub fn app_with(lang_tag: &str, prefs: Option<PathBuf>, recovery: Option<PathBuf>) -> App {
    App::new(lang_tag, shell_with(prefs, recovery))
}

/// Looks for the characters the bundled faces lack among the fonts of `BICRAFT_FONT_DIRS`, then
/// this computer's, on a thread of its own.
fn find_faces(ask: bicraft_render::fallback::Ask, found: bicraft_ui::shell::FacesFound) {
    let search = move || {
        let dirs: Vec<PathBuf> = bicraft_env::var_os("BICRAFT_FONT_DIRS")
            .map(|d| std::env::split_paths(&d).collect())
            .unwrap_or_default();
        // the search guards each file; whatever else fails, the characters stay boxes
        let answer = std::panic::catch_unwind(|| bicraft_render::fallback::search(&ask, &dirs, true));
        found(answer.unwrap_or_default());
    };
    // without a thread the characters stay boxes
    let _ = bicraft_env::threads::let_go(std::thread::Builder::new().name("bicraft-fonts".into()), search);
}

/// The language tag of the operating system's user interface (`fr-FR`), when it says.
pub fn os_tag() -> Option<String> {
    sys_locale::get_locale().filter(|t| !t.is_empty() && t.len() <= 40)
}

/// The native Open dialog, asynchronous ([`dialogs`]).
pub fn open_dialog(lang: Lang) -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new()
        .set_title(lang.t("Open a Power BI file", "Ouvrir un fichier Power BI"))
        .add_filter(
            lang.t(
                "Power BI files and Excel workbooks",
                "Fichiers Power BI et classeurs Excel",
            ),
            &[EXTENSIONS.as_slice(), WORKBOOK_EXTENSIONS.as_slice()].concat(),
        )
        .add_filter(lang.t("Power BI files", "Fichiers Power BI"), &EXTENSIONS)
        .add_filter("PBIX", &["pbix"])
        .add_filter("PBIT", &["pbit"])
        .add_filter("PBIP", &["pbip"])
        .add_filter("BIM", &["bim"])
        .add_filter(
            lang.t(
                "Excel workbooks with a data model",
                "Classeurs Excel avec un modèle de données",
            ),
            &WORKBOOK_EXTENSIONS,
        )
        .add_filter(
            lang.t(
                "Other sources (VPAX, PBIDS, Power Query, Dataflow, CDM)",
                "Autres sources (VPAX, PBIDS, Power Query, Dataflow, CDM)",
            ),
            &OTHER_EXTENSIONS,
        )
}

/// The native Save dialog: `title`, the suggested `name`, the `folder` it starts in, the extensions offered.
pub fn save_dialog(title: &str, name: &str, folder: Option<&Path>, exts: &[&str]) -> rfd::AsyncFileDialog {
    let mut d = rfd::AsyncFileDialog::new().set_title(title).set_file_name(name);
    if let Some(folder) = folder {
        d = d.set_directory(folder);
    }
    for e in exts {
        d = d.add_filter(e.to_uppercase(), &[*e]);
    }
    d
}

/// The native dialog of Get data for a file of `exts`.
pub fn data_dialog(lang: Lang, title: &str, exts: &[&str]) -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter(exts.join(", "), exts)
        .add_filter(lang.t("All files", "Tous les fichiers"), &["*"])
}

/// The native image dialog (Insert › Image).
pub fn image_dialog(lang: Lang) -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new()
        .set_title(lang.t("Insert an image", "Insérer une image"))
        .add_filter(
            lang.t("Images", "Images"),
            &["png", "jpg", "jpeg", "gif", "svg", "webp", "bmp"],
        )
}

/// A dialog's file as a path (`None`: cancelled).
fn path_of(h: Option<rfd::FileHandle>) -> Option<PathBuf> {
    h.map(|h| h.path().to_path_buf())
}

/// The shell's dialogs: each started without a modal loop, its answer put in the UI's slot
/// when it arrives ([`dialogs`]).
fn set_dialogs(s: &mut Shell) {
    let all = dialogs::Shared::default();
    let d = all.clone();
    s.pick_file = Some(Box::new(move |lang, slot| {
        dialogs::start(&d, open_dialog(lang).pick_file(), slot, path_of);
    }));
    let d = all.clone();
    s.pick_save = Some(Box::new(move |_lang, title, name, folder, exts, slot| {
        dialogs::start(
            &d,
            save_dialog(title, name, folder, exts).save_file(),
            slot,
            path_of,
        );
    }));
    let d = all.clone();
    s.pick_folder = Some(Box::new(move |lang, slot| {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(lang.t("Folder of the new project", "Dossier du nouveau projet"));
        dialogs::start(&d, dialog.pick_folder(), slot, path_of);
    }));
    let d = all.clone();
    s.pick_data = Some(Box::new(move |lang, title, exts, slot| match exts {
        Some(exts) => dialogs::start(&d, data_dialog(lang, title, exts).pick_file(), slot, path_of),
        None => dialogs::start(
            &d,
            rfd::AsyncFileDialog::new().set_title(title).pick_folder(),
            slot,
            path_of,
        ),
    }));
    // the image's bytes are read once picked, at most bicraft_ui::rich::MAX_IMAGE_BYTES
    let d = all.clone();
    s.pick_image = Some(Box::new(move |lang, slot| {
        dialogs::start(&d, image_dialog(lang).pick_file(), slot, |h| {
            path_of(h).map(|p| read_image(&p))
        });
    }));
    // a file upload (Import a visual from a file): at most `max` bytes, checked before reading
    let d = all.clone();
    s.upload = Some(Box::new(move |_lang, title, exts, max, slot| {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(title)
            .add_filter(exts.join(", "), exts);
        dialogs::start(&d, dialog.pick_file(), slot, move |h| match path_of(h) {
            None => bicraft_ui::shell::Picked::Cancelled,
            Some(path) => read_upload(&path, max),
        });
    }));
    #[cfg(target_os = "linux")]
    {
        s.no_dialogs = Some(Box::new(|| !dialogs::any()));
    }
    s.poll_dialogs = Some(Box::new(move |ctx| dialogs::poll(&all, ctx)));
}

/// A file the system does not let read.
fn unread(path: &std::path::Path, e: &std::io::Error) -> String {
    format!(
        "{}: {}",
        path.display(),
        bicraft_env::files::plain(&e.to_string())
    )
}

fn too_large(path: &std::path::Path, len: u64, max: usize) -> String {
    let e = format!("the file is {len} bytes, and at most {max} bytes are taken");
    format!("{}: {}", path.display(), bicraft_env::files::plain(&e))
}

/// A file's name and bytes for an upload, refused past `max` bytes before it is read.
pub fn read_upload(path: &std::path::Path, max: usize) -> bicraft_ui::shell::Picked {
    use bicraft_ui::shell::Picked;
    let len = match std::fs::metadata(path) {
        Ok(m) => m.len(),
        Err(e) => return Picked::Failed(unread(path, &e)),
    };
    if len > max as u64 {
        return Picked::Failed(too_large(path, len, max));
    }
    match std::fs::read(path) {
        Ok(bytes) => Picked::File {
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
            bytes,
        },
        Err(e) => Picked::Failed(unread(path, &e)),
    }
}

/// An image file's name and bytes, refused past the size cap before it is read.
pub fn read_image(path: &std::path::Path) -> Result<(String, Vec<u8>), String> {
    let len = std::fs::metadata(path).map_err(|e| unread(path, &e))?.len();
    let cap = bicraft_ui::rich::MAX_IMAGE_BYTES;
    if len > cap as u64 {
        return Err(too_large(path, len, cap));
    }
    let bytes = std::fs::read(path).map_err(|e| unread(path, &e))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok((name, bytes))
}

/// Seconds since 1970.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

#[cfg(test)]
#[path = "../../../testsupport/ocsp_pki.rs"]
mod ocsp_pki;

#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "../../../testsupport/tls_server.rs"]
mod tls_server;
