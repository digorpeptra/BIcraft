//! The shell's file dialogs as the window waits on them (docs/dev/interface.md, "File dialogs"): a dialog
//! answers in a slot ([`crate::shell::Slot`]), at once or on a later frame, so no dialog's modal
//! loop runs inside the window's event handler (on macOS that loop re-entered winit and aborted
//! the app, public issue #29). One dialog at a time: a second ask while one is up starts nothing.
//! The code that asked runs every frame anyway (immediate mode): it asks again with `go` false
//! and gets the answer on the frame it arrives, under the key it asked with.
//! Role: schedule dialog path (ui)

use std::path::{Path, PathBuf};

use egui::Id;

use crate::App;
use crate::shell::{ImageSlot, PathSlot, Picked, Slot, UploadSlot};
use crate::typed_path::{For, Typed};

/// The pictures a browser's dialog offers.
const IMAGES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "svg", "webp"];

/// The slot of the dialog the window waits on.
enum Answer {
    Path(PathSlot),
    Image(ImageSlot),
    /// A file sent from the page: a browser does not always say that its dialog was closed.
    Upload(UploadSlot),
}

impl Answer {
    /// Whether the dialog answered (its answer may still be waiting to be taken).
    fn answered(&self) -> bool {
        fn has<T>(s: &Slot<T>) -> bool {
            s.try_borrow().is_ok_and(|v| v.is_some())
        }
        match self {
            Answer::Path(s) => has(s),
            Answer::Image(s) => has(s),
            Answer::Upload(s) => has(s),
        }
    }

    /// Whether no other dialog opens before it answers.
    fn holds(&self) -> bool {
        !self.answered() && !matches!(self, Answer::Upload(_))
    }
}

/// The dialog the window waits on: the key of the code that asked and where the answer goes.
pub struct Asked {
    key: Id,
    slot: Answer,
}

impl std::fmt::Debug for Asked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Asked")
            .field("key", &self.key)
            .field("answered", &self.slot.answered())
            .finish()
    }
}

/// The dialog under `key`: its answer when it is in, else (`go`, no other dialog up) a new
/// dialog started by `start`, whose answer is given at once when the shell answers at once.
fn ask<T>(
    app: &App,
    key: Id,
    go: bool,
    wrap: fn(Slot<T>) -> Answer,
    get: fn(&Answer) -> Option<&Slot<T>>,
    start: impl FnOnce(Slot<T>),
) -> Option<T> {
    {
        let Ok(mut asked) = app.asked.try_borrow_mut() else {
            return None;
        };
        if let Some(a) = asked.as_ref()
            && a.key == key
            && let Some(slot) = get(&a.slot)
        {
            let got = slot.try_borrow_mut().ok().and_then(|mut v| v.take());
            if got.is_some() {
                *asked = None;
                return got;
            }
        }
        if !go || asked.as_ref().is_some_and(|a| a.slot.holds()) {
            return None;
        }
        // an answer nobody took (its view was closed) gives way to the new dialog
        *asked = None;
    }
    let slot: Slot<T> = Slot::default();
    if let Ok(mut asked) = app.asked.try_borrow_mut() {
        *asked = Some(Asked {
            key,
            slot: wrap(slot.clone()),
        });
    }
    start(slot.clone());
    let got = slot.try_borrow_mut().ok().and_then(|mut v| v.take());
    if got.is_some()
        && let Ok(mut asked) = app.asked.try_borrow_mut()
    {
        *asked = None;
    }
    got
}

fn path(s: PathSlot) -> Answer {
    Answer::Path(s)
}

fn get_path(a: &Answer) -> Option<&PathSlot> {
    match a {
        Answer::Path(s) => Some(s),
        Answer::Image(_) | Answer::Upload(_) => None,
    }
}

/// The path chosen with the type of the name proposed when none was typed: a dialog that shows PBIX and `Sales` makes
/// `Sales.pbix`. Not over a file of that name, which the dialog did not ask about.
fn with_type(p: PathBuf, proposed: &str) -> PathBuf {
    let ext = std::path::Path::new(proposed).extension();
    match (p.extension(), ext) {
        (None, Some(e)) => Some(p.with_extension(e)).filter(|t| !t.exists()).unwrap_or(p),
        _ => p,
    }
}

impl App {
    /// Whether a shell dialog is up: the window keeps drawing, and no other dialog starts.
    pub fn dialog_open(&self) -> bool {
        let path = self
            .asked
            .try_borrow()
            .map_or(true, |a| a.as_ref().is_some_and(|a| a.slot.holds()));
        // the uploads (a custom visual, translations) keep their own slot
        let upload = self.cmd.custom_visuals.uploading()
            || self
                .cmd
                .translations_import
                .as_ref()
                .is_some_and(|d| d.pending.is_some());
        path || upload
    }

    /// Whether the dialog under `key` is up or its answer waits to be taken (false: it answered
    /// and the answer was taken, or it never started).
    pub fn asking(&self, key: Id) -> bool {
        self.asked
            .try_borrow()
            .is_ok_and(|a| a.as_ref().is_some_and(|a| a.key == key))
    }

    /// Takes the shell's answers that arrived ([`crate::shell::Shell::poll_dialogs`]) and, while a
    /// dialog is up, looks again soon (a shell that cannot wake the window); every frame.
    pub(crate) fn poll_dialogs(&mut self, ctx: &egui::Context) {
        if let Some(poll) = self.shell.poll_dialogs.as_mut() {
            poll(ctx);
        }
        let waited = self.asked.try_borrow();
        let waited = waited.is_ok_and(|a| a.as_ref().is_some_and(|a| !a.slot.answered()));
        if waited || self.dialog_open() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// The Open dialog under `key`: started when `go`, its file on the frame it is picked.
    pub fn pick_file_at(&self, key: Id, go: bool) -> Option<PathBuf> {
        let pick = self.shell.pick_file.as_ref()?;
        let title = self.lang.t("Open a file", "Ouvrir un fichier");
        ask(self, key, go, path, get_path, |s| {
            if !self.by_hand(&s, For::Open, title, "") {
                pick(self.lang, s);
            }
        })
        .flatten()
    }

    /// Asks for the path by hand, for `slot`, where the system has no dialog to choose it with. False: it has one.
    fn by_hand(&self, slot: &PathSlot, what: For, title: &str, name: &str) -> bool {
        if !self.shell.no_dialogs.as_ref().is_some_and(|none| none()) {
            return false;
        }
        let near = self.report_folder().unwrap_or_default().join(name);
        let text = near.to_string_lossy().into_owned();
        *self.typed_path.borrow_mut() = Some(Typed::new(slot.clone(), what, title, text));
        true
    }

    /// The folder of the open report on this computer, where its Save dialogs start.
    fn report_folder(&self) -> Option<PathBuf> {
        if matches!(self.origin, Some(crate::source::Origin::Remote(_))) {
            return None;
        }
        let snap = &self.loaded.as_ref()?.snap;
        let file = PathBuf::from(snap.pointer("/source/path")?.as_str()?);
        file.parent().filter(|p| p.is_absolute()).map(Path::to_path_buf)
    }

    /// The Save dialog under `key` (`title`, the suggested `name`, the extensions `exts`):
    /// started when `go`, its file on the frame it is chosen.
    pub fn pick_save_at(&self, key: Id, go: bool, title: &str, name: &str, exts: &[&str]) -> Option<PathBuf> {
        let pick = self.shell.pick_save.as_ref()?;
        let picked = ask(self, key, go, path, get_path, |s| {
            if !self.by_hand(&s, For::Save, title, name) {
                pick(self.lang, title, name, self.report_folder().as_deref(), exts, s);
            }
        });
        picked.flatten().map(|p| with_type(p, name))
    }

    /// The folder dialog under `key`: started when `go`, its folder on the frame it is picked.
    pub fn pick_folder_at(&self, key: Id, go: bool) -> Option<PathBuf> {
        let pick = self.shell.pick_folder.as_ref()?;
        let title = self.lang.t("Choose a folder", "Choisir un dossier");
        ask(self, key, go, path, get_path, |s| {
            if !self.by_hand(&s, For::Folder, title, "") {
                pick(self.lang, s);
            }
        })
        .flatten()
    }

    /// Get data's dialog under `key` (a file of `exts`, a folder for `None`): started when `go`,
    /// its path on the frame it is picked.
    pub fn pick_data_at(&self, key: Id, go: bool, title: &str, exts: Option<&[&str]>) -> Option<PathBuf> {
        let pick = self.shell.pick_data.as_ref()?;
        let what = if exts.is_some() { For::Open } else { For::Folder };
        ask(self, key, go, path, get_path, |s| {
            if !self.by_hand(&s, what, title, "") {
                pick(self.lang, title, exts, s);
            }
        })
        .flatten()
    }

    /// Whether a picture can come from the user's computer: by the system's dialog, or the browser's.
    pub fn picks_images(&self) -> bool {
        self.shell.pick_image.is_some() || self.shell.upload.is_some()
    }

    /// The image dialog under `key`: started when `go`, the image's name and bytes (or why it
    /// cannot be read) on the frame it is picked.
    pub fn pick_image_at(&self, key: Id, go: bool) -> Option<Result<(String, Vec<u8>), String>> {
        let Some(pick) = self.shell.pick_image.as_ref() else {
            let upload = self.shell.upload.as_ref()?;
            let title = self.lang.t("Choose an image", "Choisir une image");
            let got = ask(
                self,
                key,
                go,
                Answer::Upload,
                |a| match a {
                    Answer::Upload(s) => Some(s),
                    Answer::Path(_) | Answer::Image(_) => None,
                },
                |s| upload(self.lang, title, &IMAGES, crate::rich::MAX_IMAGE_BYTES, s),
            )?;
            return match got {
                Picked::Cancelled => None,
                Picked::File { name, bytes } => Some(Ok((name, bytes))),
                Picked::Failed(why) => Some(Err(why)),
            };
        };
        ask(
            self,
            key,
            go,
            Answer::Image,
            |a| match a {
                Answer::Image(s) => Some(s),
                Answer::Path(_) | Answer::Upload(_) => None,
            },
            |s| pick(self.lang, s),
        )
        .flatten()
    }
}
