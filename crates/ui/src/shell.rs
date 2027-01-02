//! What a shell gives the app. The UI is one ([`crate::App`]); the native window
//! (`apps/bicraft-desktop`) and the browser page (`apps/bicraft-web`) only differ by the services
//! they can offer: a file dialog, recent files, a server connection, a settings file, the window
//! title. The app asks [`Caps`] instead of showing commands that would do nothing (the browser has
//! no file dialog, and its server is the page's own).

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::i18n::Lang;
use crate::source::{Link, Origin, Running, StartSource};

/// What the shell can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Caps {
    /// File > Open (Ctrl+O), Recent files, files dropped on the window.
    pub open_files: bool,
    /// File > Connect to server, Recent servers.
    pub connect: bool,
    /// File > Quit.
    pub quit: bool,
    /// The host keeps some chords for itself (a browser's Ctrl+N): the app shows and takes
    /// [`crate::registry::BROWSER_CHORDS`] instead, the one keyboard difference of the shells.
    pub reserved_keys: bool,
}

impl Caps {
    /// The native window.
    pub const DESKTOP: Caps = Caps {
        open_files: true,
        connect: true,
        quit: true,
        reserved_keys: false,
    };
    /// The browser page: the server and the file are the page's.
    pub const BROWSER: Caps = Caps {
        open_files: false,
        connect: false,
        quit: false,
        reserved_keys: true,
    };
}

/// Where the preferences ([`crate::prefs::Prefs`]) are kept.
pub trait PrefsStore {
    /// The stored value (`Null` when there is none or it cannot be read).
    fn load(&self) -> Value;
    fn save(&self, v: &Value) -> Result<(), String>;
}

/// Puts the logo chosen on the browser tab.
pub type SetIcon = Box<dyn Fn(crate::logo::Logo)>;

/// Sets the window's title (the browser: `document.title`).
pub type SetTitle = Box<dyn Fn(&egui::Context, &str)>;

/// Takes the tag of the reader's language ([`Shell::tell_language`]).
pub type TellLanguage = Box<dyn Fn(&str)>;

/// Where a shell puts a dialog's answer, at once or on a later frame: the app looks at it each
/// frame. The desktop's native dialogs answer later, so no dialog's modal loop runs inside the
/// window's event handler (docs/dev/interface.md, "File dialogs"); so does the browser's file input.
pub type Slot<T> = std::rc::Rc<std::cell::RefCell<Option<T>>>;

/// The answer of a path dialog: the path, `None` when the user cancelled.
pub type PathSlot = Slot<Option<PathBuf>>;

/// A file dialog.
pub type PickFile = Box<dyn Fn(Lang, PathSlot)>;

/// A Save dialog: the title, the suggested file name, the folder it starts in (`None`: the system's choice) and the
/// extensions offered (`["pbix"]`).
pub type PickSave = Box<dyn Fn(Lang, &str, &str, Option<&Path>, &[&str], PathSlot)>;

/// The answer of an image dialog: the file's name and bytes, read by the shell (at most
/// `rich::MAX_IMAGE_BYTES`); `None` when cancelled, `Some(Err)` when the file cannot be read.
pub type ImageSlot = Slot<Option<Result<(String, Vec<u8>), String>>>;

/// An image dialog (Insert › Image).
pub type PickImage = Box<dyn Fn(Lang, ImageSlot)>;

/// What a file upload ([`Shell::upload`]) gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked {
    /// The user closed the dialog.
    Cancelled,
    /// The file's name and bytes.
    File { name: String, bytes: Vec<u8> },
    /// Why the file could not be read (too large, unreadable).
    Failed(String),
}

/// Where a file upload puts what it gave, now or later.
pub type UploadSlot = Slot<Picked>;

/// A file upload (Visualizations pane › … › Import a visual from a file): the title, the
/// extensions offered (`["pbiviz"]`) and the largest file accepted; the shell reads the file and
/// puts it in the slot once the user picked it (the desktop's dialog, the browser's file input).
pub type Upload = Box<dyn Fn(Lang, &str, &[&str], usize, UploadSlot)>;

/// A data source dialog (Get data): the title, then the extensions of a file (`["csv"]`) or `None`
/// for a folder.
pub type PickData = Box<dyn Fn(Lang, &str, Option<&[&str]>, PathSlot)>;

/// A folder dialog (New project).
pub type PickFolder = Box<dyn Fn(Lang, PathSlot)>;

/// Called at the start of each frame: the shell puts the answers of its dialogs that arrived in
/// their slots (the desktop polls its native dialogs and wakes the window when one answers).
pub type PollDialogs = Box<dyn FnMut(&egui::Context)>;

/// The clock: seconds since 1970 (Recent's "last opened").
pub type Now = Box<dyn Fn() -> u64>;

/// The local time minus UTC, in minutes, at a Unix instant in milliseconds (the machine's time
/// zone; `None`: unknown, UTC is used).
pub type LocalOffset = Box<dyn Fn(i64) -> Option<i32>>;

/// The recoverable journals left by earlier sessions (`recovery.list {all: true}`'s rows,
/// docs/dev/recovery.md): the desktop reads its recovery folder; the browser asks its server.
pub type RecoveryList = Box<dyn Fn() -> Vec<Value>>;

/// Runs a command that concerns no file in a session of its own ([`Shell::without_file`]).
pub type WithoutFile = Box<dyn Fn(&str, &Value) -> Result<Value, String>>;

/// Reads the system clipboard into a slot ([`Shell::read_clipboard`]).
pub type ReadClipboard = Box<dyn Fn(crate::canvas::ClipSlot)>;
/// Hands a file of the server workspace to the user as a download (the browser: its file route,
/// `GET /w/<id>/files/<path>`): the exports (PDF, data, PNG) the commands wrote there.
pub type Download = Box<dyn Fn(&str)>;
/// The answer of [`Shell::sign_out`], now or later: the number of browser logins the server
/// ended (0: the sign-in is not the server's own, a proxy's or an identity provider's), or why it
/// failed.
pub type SignOutSlot = std::rc::Rc<std::cell::RefCell<Option<Result<u64, String>>>>;
/// Ends the window's sign-in on its server ([`Shell::sign_out`]).
pub type SignOut = Box<dyn Fn(SignOutSlot)>;

/// The answer of [`Shell::open_in_desktop`]: the path opened and whether the session had unsaved
/// changes (they are not in the file opened), or why it was refused.
pub type OpenSlot = Slot<Result<(String, bool), String>>;
/// Asks the page's viewer to open the saved file ([`Shell::open_in_desktop`]).
pub type OpenInDesktop = Box<dyn Fn(OpenSlot)>;

/// Takes the faces found for characters the bundled ones lack, from any thread.
pub type FacesFound = Box<dyn FnOnce(bicraft_render::fallback::Answer) + Send>;

/// Looks for faces with the characters the app's bundled faces lack (Chinese, Japanese, Korean,
/// Thai, Hindi, Arabic, Hebrew…), away from the window's thread ([`crate::faces`]).
pub struct FindFaces {
    pub find: Box<dyn Fn(bicraft_render::fallback::Ask, FacesFound)>,
    /// The faces come from the server the page is on (else from this computer): what the message
    /// for characters without a face says to do.
    pub on_server: bool,
}

/// Takes a part ([`crate::parts`]): its bytes, `None` when the server could not give it.
pub type PartFound = Box<dyn FnOnce(Option<Vec<u8>>)>;

/// Fetches a part of the app by name from the server the page is on, away from the frame.
pub type LoadPart = Box<dyn Fn(&str, PartFound)>;

/// Most documents open at once in one window (each holds a source: an engine session on the
/// desktop, with its model and data). Opening one more is refused with a message.
pub const MAX_DOCS: usize = 8;

/// The services of a shell.
pub struct Shell {
    pub caps: Caps,
    /// Starts the data source of an origin.
    pub start_source: StartSource,
    /// The Open dialog (with [`Caps::open_files`]).
    pub pick_file: Option<PickFile>,
    /// The Save dialog (Save As, Export); none: the Backstage asks for a workspace-relative name.
    pub pick_save: Option<PickSave>,
    /// The folder dialog (New); none: new projects go to the workspace's root.
    pub pick_folder: Option<PickFolder>,
    /// Whether the system has no file dialog at all, asked when one is about to open: the window then asks for the
    /// path by hand ([`crate::typed_path`]).
    pub no_dialogs: Option<Box<dyn Fn() -> bool>>,
    /// The image dialog (Insert › Image); none: images come from the workspace's files.
    pub pick_image: Option<PickImage>,
    /// A file upload (a custom visual's `.pbiviz`): the desktop's dialog, the browser's file
    /// input; none: the command takes a typed path.
    pub upload: Option<Upload>,
    /// The data file dialog (Get data): a file of the extensions given, or a folder for `None`;
    /// none: Get data takes a typed path or the workspace's files.
    pub pick_data: Option<PickData>,
    /// Delivers the dialogs' answers each frame; none: the dialogs fill their slots themselves.
    pub poll_dialogs: Option<PollDialogs>,
    /// The clock; none: dates are unknown (0).
    pub now: Option<Now>,
    /// The local time zone's offset, for the reader's today (a Gantt's today line); none: UTC.
    pub local_offset: Option<LocalOffset>,
    /// The server workspace the page belongs to (the browser on `bicraft-cli serve`): Open > Browse
    /// lists its files and Recent keeps workspace-relative names.
    pub workspace: Option<String>,
    /// Most documents open at once ([`MAX_DOCS`], the same in every shell).
    pub max_docs: usize,
    /// A workspace file opens in a document tab of its own ([`crate::source::Origin::Workspace`]),
    /// whose source is a private view on the server with a session of its own on that file (the
    /// browser on `bicraft-cli serve`, docs/dev/interface.md, "Document tabs in the browser"): the tabs work side by
    /// side,
    /// as the desktop's. Off: a workspace file opens in the server tab's own session (the desktop
    /// connected to a server).
    pub ws_tabs: bool,
    /// The workspace file the page's address names: an editor's window opens it once connected (a reader's view
    /// goes to it on the server).
    pub asked_file: Option<String>,
    /// The preferences' store; none: kept in memory only.
    pub prefs: Option<Box<dyn PrefsStore>>,
    /// Sets the title; none: egui's viewport title.
    pub set_title: Option<SetTitle>,
    /// Shows the logo's style outside the window's own drawing; none: egui's viewport icon.
    pub set_icon: Option<SetIcon>,
    /// The token Connect to server starts with (the desktop: `BICRAFT_SERVER_TOKEN`).
    pub server_token: String,
    /// Lists the recoverable journals without an open document (the desktop's start screen);
    /// none: the File view asks the active document's session.
    pub recovery_list: Option<RecoveryList>,
    /// Runs the network's proxy setting while no file is open (the desktop): a proxy may be what the first
    /// file is waiting for. None: the setting needs an open document, as every other command.
    pub without_file: Option<WithoutFile>,
    /// Reads the system clipboard's text for the Paste button and menu item: puts the text
    /// (or why it could not) in the slot, now or later (the browser's async clipboard API).
    /// None: Paste uses the in-app clipboard ([`crate::canvas`]); Ctrl+V always reads the
    /// shell's paste event.
    pub read_clipboard: Option<ReadClipboard>,
    /// Downloads a workspace file once an export wrote it; none: the file stays where it was
    /// written (the desktop writes where the Save dialog said).
    pub download: Option<Download>,
    /// Prints a workspace PDF once `report.print` wrote it (the browser: the file fetched and
    /// printed by the browser's own print); none: the engine hands the PDF to the operating
    /// system's PDF application (the desktop).
    pub print: Option<Download>,
    /// A visual's Export data and File › Export's Export to PDF, Print, Render to PNG, Document
    /// the model and Convert go to the source as [`crate::source::Request::Export`]: the server
    /// runs them under the view's own state (slicers, View as, a reader's model roles) for readers
    /// and editors alike, and the browser downloads the file (prints a Print's PDF); nothing is
    /// written in the workspace (the browser on `bicraft-cli serve`). Off: the export command
    /// writes the file (the desktop, where its Save dialog says).
    pub view_exports: bool,
    /// Ends the page's sign-in on its server (the browser on `bicraft-cli serve`:
    /// `POST /w/<id>/view/api/logout`, docs/dev/auth.md, "Signing out"), offered beside the role in
    /// the status bar; none: no sign-out (the desktop's token is its own to drop).
    pub sign_out: Option<SignOut>,
    /// The screen is touched with a finger, not pointed at with a mouse (a phone, a tablet): a window
    /// too low folds its bars into one line for a reader ([`crate::phone`]).
    pub touch: bool,
    /// Whether the system asks for less motion, looked at while something moves; none: nothing moves
    /// ([`crate::phone_visual`]).
    pub less_motion: Option<Box<dyn Fn() -> bool>>,
    /// The dates of the presses, where the system gives them with its events (the browser); none: a press is
    /// as long as the frames say ([`crate::press`]).
    pub hand: Option<crate::press::Hand>,
    /// The browser's back button, which closes a visual open over a phone's screen; none: no such button.
    pub back: Option<crate::phone_visual::Back>,
    /// The reports the page's server lets its reader open, for the home of a phone; none: no home
    /// (the desktop, a frame, a server without workspaces).
    pub reports: Option<crate::phone_home::Server>,
    /// Asks the viewer the page came from to open the session's saved file with this computer's
    /// default application, Power BI Desktop (the page of `bicraft-cli view`, whose launch gave
    /// it a token for that alone); none: the window has a command for it, or no right to.
    pub open_in_desktop: Option<OpenInDesktop>,
    /// The page's server runs no engine command (`bicraft-cli view`, `mcp --view`): the window
    /// follows the file or the agent's session, its commands are greyed with the reason.
    pub no_commands: bool,
    /// The page has no interaction token either (`bicraft-cli view --read-only`): a click changes
    /// nothing, so nothing on the page takes one, and the reader turns the pages for themselves
    /// ([`crate::follow`]).
    pub view_only: bool,
    /// The language given to [`crate::App::new`] was asked for (the desktop's `--lang`), not the
    /// system's: it is used whatever the settings say.
    pub lang_given: bool,
    /// Tells the page's server the reader's language, whose words it then writes in the visuals: called
    /// when the reader chooses another. None: the window's own sessions, and a server whose sessions
    /// keep theirs.
    pub tell_language: Option<TellLanguage>,
    /// Finds faces for the characters the bundled ones lack; none: they draw as boxes.
    pub find_faces: Option<FindFaces>,
    /// Loads the parts the browser app leaves out of its first download ([`crate::parts`]); none:
    /// the build holds them.
    pub load_part: Option<LoadPart>,
    /// The operating system asks for high contrast (the browser: `forced-colors: active` or
    /// `prefers-contrast: more`): a window without a theme preference starts in the
    /// high-contrast theme with the report pages in high contrast. The desktop sets it from
    /// Windows' contrast themes and, on Linux, the desktop portal's contrast preference at start
    /// (`bicraft_desktop::contrast`).
    pub system_high_contrast: bool,
    /// The window's full screen, for the pages that turn by themselves ([`crate::play`]); none: egui's
    /// viewport does it.
    pub full_screen: Option<crate::play::FullScreen>,
    /// Keeps the screen on while they do, by the system's public way; none: nothing is asked of it.
    pub keep_awake: Option<crate::play::KeepAwake>,
    /// The system's high-contrast setting as it changes while the app runs: called each frame, it
    /// gives the new setting once after a change (`None`: no change). The desktop watches the
    /// same settings as at start (`bicraft_desktop::contrast::watch`); none: not followed.
    pub system_contrast: Option<Box<dyn FnMut() -> Option<bool>>>,
    /// Where the app keeps its settings, state and cache: the desktop's portable mode (a
    /// `portable` file next to the executable) is said on the start screen; the browser keeps
    /// none of its own ([`bicraft_env::Placement::PerUser`]).
    pub placement: bicraft_env::Placement,
}

impl Shell {
    /// A shell with `caps` whose sources start with `start`, and nothing else.
    pub fn new(caps: Caps, start: impl Fn(Origin, Link) -> Running + 'static) -> Shell {
        Shell {
            caps,
            start_source: Box::new(start),
            pick_file: None,
            pick_save: None,
            pick_folder: None,
            no_dialogs: None,
            pick_image: None,
            upload: None,
            pick_data: None,
            poll_dialogs: None,
            now: None,
            local_offset: None,
            workspace: None,
            max_docs: MAX_DOCS,
            ws_tabs: false,
            asked_file: None,
            prefs: None,
            set_title: None,
            set_icon: None,
            server_token: String::new(),
            recovery_list: None,
            without_file: None,
            read_clipboard: None,
            download: None,
            print: None,
            view_exports: false,
            sign_out: None,
            touch: false,
            less_motion: None,
            hand: None,
            back: None,
            reports: None,
            open_in_desktop: None,
            no_commands: false,
            view_only: false,
            lang_given: false,
            tell_language: None,
            find_faces: None,
            load_part: None,
            system_high_contrast: false,
            system_contrast: None,
            full_screen: None,
            keep_awake: None,
            placement: bicraft_env::Placement::PerUser,
        }
    }
}
