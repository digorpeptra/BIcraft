# The interface

This page is for people who change the window. How a user finds things in it is in [the app](../desktop.md); how it runs on a phone or in a browser, for its user, is in [the browser
app](../browser.md). Pages are drawn by `bicraft-render` ([render.md](render.md)); questions are answered by the engine ([engine.md](engine.md)).

## One interface, two shells

There is one interface, `bicraft_ui::App` in `crates/ui`, written with egui. Two thin programs run it:

| | Desktop | Browser |
|---|---|---|
| Program | `apps/bicraft-desktop` (`bicraft`) | `apps/bicraft-web`, compiled to WebAssembly |
| What it can do | `Caps::DESKTOP` | `Caps::BROWSER` |
| Drawn with | eframe over wgpu, or OpenGL | eframe over WebGPU, else WebGL 2 |
| Where answers come from | worker threads: `local.rs` (an engine session), `remote.rs` (a server) | requests to the server the page came from: `web.rs` |
| Preferences | `desktop.json` | `localStorage` |

A shell is a value of `bicraft_ui::shell::Shell`: a set of services such as "open a file dialog", "set the title", "load a part". Everything drawn, every key and every click is in `crates/ui`.
**A feature is done when it works in both shells.**

What a change must respect:

- `crates/ui` opens no file, no socket and no thread that the browser cannot have, and holds no engine. It must build for wasm32: `cargo xtask webui check`, part of the gate, says so.
  `cargo xtask layers` lets its tests use the engine.
- A service that one shell lacks is an `Option` in `Shell`, or a flag in `Caps`. The app hides what cannot be done; it never shows a button that does nothing.
- Every word goes through `Lang::t(english, french)` or the `tr!` macro ([translating](translating.md)). A phrase that a language lacks shows in English.
- `std::time::Instant` panics in a browser. Take the time from egui, or from `web_time`.
- The two shells draw the same pixels. `the_desktop_and_the_browser_draw_the_same_frames` (`crates/ui/src/tests.rs`) compares the triangles, the font atlas and the page picture; many panes have a
  test of their own named `…_the_same_frames_in_both_shells`.

## The window and the engine

### Snapshots and commands

The window never touches the file (the calls that several places send are built in `actions.rs`). It reads **snapshots** (one JSON value that describes the open report and its model) and sends
**requests**. Both types are in `crates/ui/src/source.rs`:

- `Request::Interact`: what a reader does (a slicer, a selection, a page). It changes the view, never the report.
- `Request::Command`: an engine command by its id, the same one the CLI and MCP run. The answer comes back as `Update::Ran` with the same `tag`, then a new snapshot comes.
- `Request::Export`: an export that a server makes for this view and that the browser downloads.
- `Update::Snapshot`: the new state. What is drawn next is drawn from it.

`Worker` is the window's end and `Link` the source's end. On the desktop a source is a thread (`source::spawn`; a panic in it becomes an error message). In a browser it is `Running::Driven`: the
shell gets each request and answers later.

What a change must respect:

- **The window never waits.** A command takes the time it takes; the answer arrives on a later frame.
- **A panel edits through a command**, so that agents can do the same and Undo takes it back. One gesture is one command, so one undo step. Zoom, open panes, the selection and the theme are view
  state and stay in the window.
- **A visual asks for its totals.** A total, a line without the legend, the centre of a donut are asked of the engine. Adding up the rows on screen is wrong for a distinct count, an average or a
  ratio.
- What may run comes from the snapshot (`commands.disabled`), not from a rule written again in the window. A server's reader is limited on top of that, and the server refuses by itself.
- Another caller may change the same session. What it changed gets an outline for a moment (`flash.rs`); a formula being edited is never replaced unseen.

### Documents and tabs

Each open file is a tab with its own source, snapshot and view state; at most `shell::MAX_DOCS` (8), because each one holds a session with its data. Opening a file already open shows its tab. A
tab behind keeps its source, and its answers still arrive. `Origin` says what a tab shows: a file, a new project, a template, a recovered model, a server, or a file of the page's workspace.

A local file is watched (`bicraft_engine::watch`). What another program changes comes in beside the unsaved edits; the window asks only when both changed the same thing ([one file, several
programs](several-programs.md)). Unsaved edits are noted as they are made ([recovery](recovery.md)).

The File view is `backstage.rs`, the page tabs `page_tabs.rs`, the title row `title_row.rs`, the views at the left edge `view_rail.rs`. The text of an empty model or an empty page is in
`empty_state.rs`.

## The browser app

### Building and embedding

```text
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version <the one in Cargo.lock> --locked --root <TOOLS>
BICRAFT_WEBUI_TOOLS=<TOOLS> cargo xtask webui [--out DIR] [--wasm-opt]
BICRAFT_WEBUI_DIR=<the folder it prints> cargo build --release -p bicraft-cli
```

- `cargo xtask webui` (`xtask/src/webui.rs`) builds with the Cargo profile `webui`, runs wasm-bindgen, writes the parts and compresses each file by gzip and by Brotli.
- The wasm-bindgen program must have exactly the version of the crate in `Cargo.lock`. `BICRAFT_WASM_BINDGEN` may name it.
- `crates/view/build.rs` puts the files in `bicraft-cli` when `BICRAFT_WEBUI_DIR` is set. Without it the build needs no wasm tool, and the app's addresses answer 404 with the reason.
  `BICRAFT_REQUIRE_WEBUI=1` makes a missing bundle an error.
- **Every release binary holds the app.** `cargo xtask dist` and the container image refuse one without it; `bicraft-cli build-info` says whether it is there. `cargo xtask deploy check` compares
  the image's wasm-bindgen version.
- No npm and no Node. The one script written by hand is the loader, `crates/view/src/webui/boot.js`.

### Serving

| | `bicraft-cli view` | `bicraft-cli serve` |
|---|---|---|
| The app's page | `/app/` | `/w/<id>/view/app/` |
| The address people are given | `/`, which leads to it | `/w/<id>/view/`, which leads to it once the caller is known |
| In a frame of another site | no | `/w/<id>/view/embed/` ([embedding](embedding.md)) |

The page (`crates/view/src/webui/app.html`) carries its tokens in `<meta>` slots. The app reads them there, keeps them in memory and never stores them. The code is `crates/view/src/webui.rs`:

- The page's content policy allows scripts of its own origin and WebAssembly, no inline script, and requests to its own origin only. The page itself is never kept by the browser.
- A file asked at an address with `?h=` (a mark of its content) is kept for good. Without it, the browser asks each time whether the file changed.
- A browser that has neither WebAssembly nor WebGL 2 nor WebGPU is told so in a sentence, in the app's languages.
- `?webgl` in the address forces WebGL 2.

What the viewer server checks and answers is in [The viewer server](#the-viewer-server).

### Size

A person on a phone waits for this download. The budget is `BUDGET_GZIP_BYTES` in `xtask/src/webui.rs`: 8 MB by gzip, for the module and its glue. `cargo xtask webui` prints the size against it.

- `bicraft-ui`, `naga` and the `wgpu` crates are compiled for size (`[profile.webui.package.…]` in `Cargo.toml`). `bicraft-render` and egui stay compiled for speed: pages are drawn on the
  browser's only thread.
- Data that most readers never use is a part loaded when asked for, not in the module.
- `wasm-opt` is not in the build: it hardly shrinks the download and the app starts later. `--wasm-opt`, or `BICRAFT_WASM_OPT` for a release, runs it all the same.

### Parts loaded when asked for

`crates/parts` names them: the icon gallery, the templates' pictures, the detailed layers of maps, the four faces with Calibri's widths; each language of the interface but English and French is
one too (`lang-<tag>.txt`). On the desktop they are in the program. In a browser the first use of a part asks the server for it, once, beside the page's own files (`parts/<name>`). Nothing comes
from a third party.

A place that needs a part must say so while it waits: "Loading from the server…", then a message with **Try again** if it cannot be had (`crates/ui/src/parts.rs`). A map draws its countries
first, a text in Calibri a wider face, and the page is drawn again when the part comes. A part is at most `MAX_PART_BYTES`.

### The first page on a phone

A phone shows the page before the app has arrived. `GET api/first` (`crates/view/src/first.rs`) answers in blocks, each its length on four bytes and then its bytes: what the page says, in JSON;
the picture of what is in sight; the picture of what is under it; the snapshot; its images when they are small. `boot.js` shows each block as it comes, and the app takes the snapshot and the
images from there instead of asking again.

- The picture is drawn **from the snapshot of the reader who asks**: their roles, slicers, filters and language. It is kept nowhere, neither on the server nor in a cache.
- The page is laid out by `bicraft_render::phone_page`, the code the app uses, so nothing moves when the app takes over. A change of the phone's layout belongs there, not in one of the two.
- A phone held on its side gets the page as a computer shows it, whole in the window (`Screen::lying`); the phone's layout is for one held upright. An address that names a page gets that page. Only a phone, for a reader, gets the pictures. Any other window, and a report set in another site's page on a phone lying down, gets the snapshot alone, or asks as usual.
- Then the app scrolls to where the picture was, takes the last touch, and removes the picture once its own page is as sharp, 2.5 s later at most (`apps/bicraft-web/src/first.rs`). A screen
  reader has the visuals in words from the picture on.
- Tests: `crates/mcp/tests/http_viewer/first.rs`, `apps/bicraft-cli/tests/browser_control/phone_opens.rs`.

### Document tabs in the browser

On `bicraft-cli serve` the page's first tab follows the workspace's session. Each file opened from the workspace gets a tab whose source is a **document view**: a private session on the server,
with its own snapshot, tokens, commands and event stream ([mcp.md](mcp.md), "Document views"). One tab's edits never reach another.

- **Only the tab shown keeps an event stream open** (`Browser::shown`, `apps/bicraft-web/src/web.rs`). A browser opens few connections to a server; with one stream for each file no request could
  leave the page. A page nobody sees lets its stream go too (`Browser::seen`). A tab behind is read again when it comes back, or at once when the stream of the tab shown names it in `behind`: its file was saved. It tells the server now and then that it is still in use (`protocol::touch_ms`).
- Closing a tab closes its view. When the page goes away (`pagehide`), every view it holds is released at once (`protocol::Held`), unless the browser keeps the page for its back button.
- The server caps the views (`--max-views-per-user`, and one cap for the workspace) and closes those left unused (`--view-idle`). A refusal shows in the tab strip, in the server's words.
- `bicraft-cli serve --recovery-dir` notes the edits **on the server**, for a tab that is closed or lost: a view that went is opened again with them. Automatic saving needs `--allow-autosave`.
- Tests: `browser_tabs_show_different_files_at_once`, `the_servers_view_limits_show_in_the_tab_strip` (`crates/ui`), `document_views`, `a_hidden_page_releases_the_views_it_holds`
  (`apps/bicraft-web/src/protocol.rs`), `crates/mcp/tests/http_docviews.rs`.

### Browser storage

The app keeps **preferences of the interface only**, under the single key `bicraft.ui` of `localStorage`: `UI_KEYS` in `crates/ui/src/prefs.rs` lists them and `ui_only` filters them. Never a
token, a path of a disk, an address of a server, or anything of a report. Recent files are workspace ids and names inside the workspace. Nothing goes in `sessionStorage` or IndexedDB. Storage
that is blocked, full or damaged gives the defaults.

### Keyboard in the browser

A browser keeps some keys for itself. `Caps::reserved_keys` turns on the app's other chords (`registry::BROWSER_CHORDS`): **Alt+N** for New and **Alt+Q** for the command palette, beside
Ctrl+Shift+P.

`protocol::stops_browser_key` says which keys the page takes from the browser: F5 alone, Ctrl+D, Ctrl+M, F6 with or without Ctrl, Alt+N and Alt+Q. Ctrl+F5, Shift+F5 and Ctrl+R still reload the
page. Ctrl+F and Ctrl+H are the app's only where it has a text to search (`keyboard::finds`). In a framed report F6 alone stays the browser's. Test: `the_page_keeps_f5_and_alt_n`.

Copy goes through the browser's clipboard. Ctrl+V reads the page's paste event, which asks no permission; the Paste button asks the browser. The window's own clipboard serves when both refuse.

### The page of the view command

`bicraft-cli view` and `bicraft-cli mcp --view` show a file, or an agent's session, and run no engine command for the page (`Shell::no_commands`). So the page opens as a viewer: the report, the
model, a reader's tools and the exports.

- `--read-only` gives no interaction token (`Shell::view_only`): nothing on the page takes a click. The reader still turns the pages in their own window, and **Follow active page** goes back to
  the session's (`follow.rs`).
- With `--control` the whole app is shown, since an agent asks for its views and forms.
- When the server is lost, the status bar counts down to the next try; the wait doubles from 0.5 s up to 15 s (`protocol::backoff_ms`).
- The page shown is computed first, then the others; a click stops these (`ViewHandle::asked`). A snapshot of a newer format still shows, and the title row says so (`source::SNAPSHOT_VERSION`).

The reading views (a viewer, or the report alone) are view state in `crates/ui/src/reading.rs`. Every command that changes the report is refused there as it is for a reader. Tests:
`crates/ui/src/tests/viewer_ui_tests.rs`, `reading_ui_tests.rs`.

## The desktop window

### File dialogs

Every native dialog is asynchronous (`apps/bicraft-desktop/src/dialogs.rs`): it is started, looked at on each frame, and its answer goes into a `shell::Slot`. The code that asked takes the answer
on a later frame, under its own key (`crates/ui/src/dialogs.rs`).

**Never open a blocking dialog.** Its modal loop runs inside winit's event handler, and on macOS winit then aborts the app. One dialog at a time; a cancelled one changes nothing.
`apps/bicraft-desktop/tests/macos_dialog.rs` guards this on a Mac.

### Files a refresh reads

A report opened from disk may read no file of the computer until the person agrees. **Refresh** then opens **Allow access to files** (`file_access.rs`), which proposes the folder that holds the
files the queries name, never a whole disk, and runs `model.refresh` with `data_root`. When the refresh also reaches a database or the web that nobody allowed, one question holds both, **Data of this
project** (`data_age.rs`). The permission ends when the report is closed, unless the user has it remembered: the desktop's settings keep, for the report's path, its connectors, the addresses of its sources (without query, fragment or user name) and the folder (`prefs::Allowed`). Another address asks again; where a query makes an address (`model.refresh_asks.computed`), nothing can be remembered. The Power Query editor and the Data view ask the same way.

A project whose rows are not loaded says **Data not loaded** in the status bar, and its visuals say that there is no data yet. **No value is ever made up.** After **Load** in Get data, or **Close
& Apply**, the tables changed are read at once (`data_load.rs`). In a PBIX, the rows of a database's table are held in memory until the next save (`model.refresh` with `hold`); files loaded into a
PBIX, and a server's workspace, wait for **Refresh**. The Data view and the DAX query view have **Load data**. In the browser, the dialog says to start the page again with `--data-root`.

### Stopping a long command

The commands of `stop_ui::LONG` (a save, a refresh, a conversion, an export) may take minutes. After half a second a **Stop** button stands in the status bar. It stops that command alone, through
its own flag (`source::CallFlags`); on a server the request is given up, which stops it there.

**A command in that list must leave everything as it was when it is stopped**: the file, the rows, the unsaved edits, the undo steps, and no temporary file. Closing a tab stops its previews,
never a save. Tests: `crates/ui/src/tests/stop_ui_tests.rs`.

### The last state of a report

A report opened again shows its last page, slicers, filters and values while its data loads ([what is kept, and where](memory-and-files.md)). The window's half is `last_state.rs`: **Updating
data…** in the status bar and in the description of each visual that shows an older value, **Loading…** on a visual that has nothing yet.

What the person does goes first: `Link::asked` stops the work behind at the first request. A snapshot that changes nothing on the page shown draws nothing (`same_page.rs`). A visual replaced by the same values must not move: its scroll and its selected cells stay. The control
channel does not call the app idle meanwhile. `BICRAFT_LAST_STATE=off` turns all of it off. **Options** lists what is kept for each report, removes it, and sets the most it may take (`view.kept`).

### Where settings live

`bicraft_env::app_dir` gives the three folders: settings, state (unsaved edits) and cache. The table for each system is in [the app](../desktop.md#where-settings-live). The order is: a variable
that names a folder, then the `data` folder of a portable copy, then the user's folder.

- A portable copy keeps nothing in its cache unless a variable names a folder.
- Accounts stay with the user of the computer, also in a portable copy: a removable drive may not protect them.
- **`desktop.json` never holds a token.** A missing or damaged file counts as empty.
- Temporary folders come from `crates/env/src/scratch.rs`, which removes them.

### Options and settings

`options_dialog.rs` draws every page of **Options** from one table, `ITEMS`: page, section, label, help, control. A new option is a row there, and the search finds it by itself.

- A change waits until **OK**, which runs one command for each target; Cancel and Escape drop it. Two things act at once: the buttons that remove what is kept on the computer, and the logo, which
  Cancel takes back.
- Each page reads its values from the snapshot, so it shows the state of the file.
- An option of Power BI Desktop that BIcraft does not apply is a note with its reason, never a control that does nothing.

The logo's styles are in `logo.rs`. Tests: `options_dialog_ui_tests.rs`, `report_settings_ui_tests.rs`, `logo_ui_tests.rs`.

### Remote mode

The desktop app can show a report of a BIcraft server. `apps/bicraft-desktop/src/remote.rs` opens a private view (`POST …/view/api/session` with a bearer token), reads its snapshots and event
stream, and runs editors' commands at the workspace's MCP endpoint. Addresses, reading of answers and words for failures are shared with the browser (`crates/ui/src/remote.rs`).

- The token comes from the dialog or from `BICRAFT_SERVER_TOKEN`. It is kept in memory: never written, logged or shown.
- A view the server forgot is replaced by a new one. Without an event stream the snapshot is read every 30 s.
- HTTPS goes through rustls with Mozilla's roots, the system's, and those of `BICRAFT_CA_FILE` ([auth.md](auth.md#an-organizations-own-authority)).
- Tests: `apps/bicraft-desktop/src/tests/remote_tests.rs`.

### Pages that turn by themselves

`play.rs` turns the pages for a screen on a wall. It is view state: no engine command runs and the report never changes. It starts from the View tab, Ctrl+Shift+F, `--play`, the address
(`?play=20s`) or `ui.set`.

- Only pages a reader is shown are turned to: never a hidden page, a tooltip or a drillthrough page.
- A page's time starts when its figures are on screen. The next page is drawn ahead. A lost server does not stop the loop.
- A click, a key or a touch pauses; Space or a minute of rest goes on; Escape ends. After that minute the report has its own filters, sorts and selections again (`view.interact` `reset` with
  `keep_roles`).
- Nothing moves between two pages, and a screen reader hears each page's name once.
- The screen is kept on by the system's public way (`awake.rs`; the Screen Wake Lock in a browser), and given back at the end.
- Tests: `crates/ui/src/tests/play_ui_tests.rs`.

### Drawing with the graphics card

`graphics.rs` chooses how wgpu draws: Direct3D 12 on Windows (`WGPU_BACKEND` and `WGPU_DX12_COMPILER` change it), Vulkan or OpenGL on Linux, Metal on macOS. When wgpu fails before the first
frame, `main.rs` starts the app again once with `--renderer gl`. The OpenGL run never restarts, so it cannot loop. `--renderer` and `BICRAFT_RENDERER` choose by hand.

The file is opened on its own thread while the window is made. A start that fails must leave nothing behind: no journal is written before the first edit, and the control channel binds its port
only once the window is there.

### Windows integration

`bicraft --register` (`register.rs`, `lnk.rs`) writes a Start menu shortcut and "Open with" entries, for the current user only. **It never changes the default program of a file type**, and
`--unregister` removes exactly what was written. The shortcut file is written from its public specification, without COM. The program has no console window: what it prints shows when its output
is redirected.

### Linux and the AppImage

The archive's `install.sh` adds the menu entry, the icons and the file types, and sets no default program either. The window's application id is `register::DESKTOP_ID`, the name of the menu
entry, so that the desktop shows its icon.

`cargo xtask dist` also writes the AppImage (`xtask/src/dist/appimage.rs`). `packaging/linux/AppRun` starts the app, or `bicraft-cli` when it is called by that name or with `cli` as its first
argument. The same files give the same bytes, and what is downloaded to build it is checked against a pinned SHA-256.

The app loads its window libraries by name, so a small system may lack some. `window_libs.rs` tries them first:

- When they are all there, the system's own are used: newer ones suit the system's files better.
- When one is missing in the AppImage, the app replaces itself with the copy that reaches the bundled set (`xtask/src/dist/libs.rs`). `LD_LIBRARY_PATH` is not set: the programs the app starts
  would inherit it.
- Else the app names the library and the packages, and ends with exit code 1. What stops it before its window, on any system, goes to standard error and, when nobody reads that (no terminal, no pipe, no `--control`), to a box: `unopened.rs`, by `zenity`, `kdialog`, `xmessage` or a notification on Linux.
- libX11, libxcb, libwayland-client and the graphics drivers stay the system's: they belong together. libdbus is not bundled because of its licence.

### What each distribution needs

Both programs need x64 Linux with glibc 2.34 or later; `cargo xtask dist` refuses a program that needs a newer one. `bicraft-cli` and `--render` need nothing else. The window needs these
packages, which a desktop normally has:

| | X11 window | Wayland window | Drawing without a graphics card |
|---|---|---|---|
| Debian, Ubuntu | `libx11-6 libx11-xcb1 libxcursor1 libxi6 libxkbcommon0 libxkbcommon-x11-0` | `libwayland-client0 libxkbcommon0 libwayland-egl1` | `libegl1 libgl1-mesa-dri`, or `mesa-vulkan-drivers` |
| Fedora, Red Hat Enterprise Linux 9 | `libX11 libX11-xcb libXcursor libXi libxkbcommon libxkbcommon-x11` | `libwayland-client libxkbcommon libwayland-egl` | `libglvnd-egl mesa-dri-drivers`, or `mesa-vulkan-drivers` |
| Arch | `libx11 libxcursor libxi libxkbcommon libxkbcommon-x11` | `wayland libxkbcommon` | `libglvnd mesa`, or `vulkan-swrast` |
| Alpine | no glibc: not supported | | |

### macOS particulars

Write shortcuts with egui's `command` modifier: it is Cmd on a Mac and Ctrl elsewhere. Texts go through `chord_label.rs`, which writes `⇧⌘P` there. File dialogs are sheets on the window. The Dock
shows a new logo at the next start only.

## The ribbon, the panes and the menus

### Where a new command's button goes

**Every engine command has a place in the window, and every button runs an engine command by its id.** A new command says its place in its own row of `crates/engine/src/commands.rs` (types in
`command_ui.rs`): `place`, `shortcut`, `enabled` (what the session needs) and `form` (its parameters).

| `place` | Also add the id to |
|---|---|
| `Place::ribbon` | the tab's group in `crates/ui/src/ribbon_layout.rs`; for the File tab, `backstage::IDS` and its page |
| `Place::menu` | the list of that menu: `menus.rs`, `page_tabs::MENU`, `model_explorer::COMMANDS`, or `pq_editor::COMMANDS` |
| `Place::pane`, `Place::title_row` | the code of the pane or the row that runs it |
| `Place::palette` | nothing: the palette lists every command |

Then:

1. `BICRAFT_BLESS=1 cargo test -p bicraft-ui registry` copies the table into `registry_table.rs`. The interface has no engine, so it reads this copy, the same in both shells.
2. `cargo xtask commands-ui` writes the [table of places](../agents/commands-ui.md) again.
3. Give the French label, an icon that exists, a tooltip (`command_tips.rs`), the names of the form's fields (`form_labels.rs`), and what the status bar says once it is done (`action_words.rs`).

Put a button where a user of Power BI Desktop looks for it. A command that a pane or a dialog does opens that pane, not a form (`ribbon::invoke`, `opens_pane`). Reads that the window makes by
itself, and raw setters for agents, belong to the palette. The Power Query editor's commands are in its own window, not on the main ribbon.

A greyed button says why in its tooltip. In a window too narrow, a group whose buttons open no menu folds into one button (`Group::fold`). Closed panes wait on the rail at the right edge, and
`panes.rs` shares the width so that the page keeps its part.

A double click on a tab, or Enter on the tab shown, folds the ribbon; a click on any tab shows it again.

Tests (`crates/ui/src/tests/ribbon_tests.rs`, `registry_tests.rs`): `every_command_has_a_button`, `every_command_id_the_ui_names_is_an_engine_command`, `every_ribbon_button_is_drawn`,
`the_ui_table_is_the_engines_registry`, `every_command_has_french_text_and_an_icon`.

### Command palette, forms and answers

- **Palette** (`palette.rs`): every command, with its place, its shortcut and the reason it is greyed. Enter does what the button does; Shift+Enter always opens the form.
- **Form** (`form.rs`), built from the command's `form`: lists of the model's objects, fields, check boxes with the command's default, editors for DAX and M. A value left alone is left out of the
  parameters. Problems show under their field before the command runs, and its error shows there after.
- **Answer** (`answer.rs`): a list is a grid to sort and copy, an object a tree, and the JSON is one click away. It is read once when it arrives; frames only draw the rows in sight. `readable.rs`
  puts the usual answers in words.

No key acts on what is behind an open dialog. Tests: `palette_ui_tests.rs`, `answer_ui_tests.rs`, `answer_tests.rs`.

### Right-click menus

Open a menu with `keyboard::context_menu`, not with egui's `Response::context_menu`: Shift+F10 and the Menu key then open it too. Each item runs a command by its id, greyed with its reason, or
does something of the view (copy, sort a grid). The model objects' items are shared in `object_menus.rs`, a display folder's in `folder_menu.rs`. The DAX query view's quick queries are engine
commands (`daxq.quick_query`), so the CLI writes the same ones.

On a table or a matrix, **Copy selection** copies what the cells show, and **Copy value** the value without its formatting (`bicraft_render::fmt::plain_cell`): the shortest decimal with the
culture's separator, a date as ISO 8601. The cells are selected in `cell_select.rs`. Rows of a selection that were scrolled past are read before they are copied.

### Editing on the canvas

`canvas.rs` selects, moves, sizes, aligns, groups and copies visuals. While visuals are dragged only their outlines move; one `visual.move` is sent at the end. Distances are constants there:
`SNAP`, `GRID`,
`NUDGE`, `MIN_SIZE`.

- How drags snap, and what **Lock objects** still allows, follows what Power BI Desktop was seen to do. The observations are data, `crates/ui/tests/desktop/canvas_editing.json`, which
  `canvas_desktop_tests.rs` replays. Change the rule only with a new observation.
- A clip is JSON text on the system's clipboard. **It is not trusted**: its size is capped (`MAX_CLIP_TEXT`), and the engine checks it again.
- A visual pasted into a report that lacks its fields opens **Choose the fields** (`fields_dialog.rs`).
- A press belongs to what was under the pointer when it went down (`press.rs`), whatever is drawn before the release.

Text boxes, buttons, shapes, images and the page format are in `rich.rs`: the desktop sends an image's bytes (at most `MAX_IMAGE_BYTES`), the browser names a file of the workspace. In the editing
view a click selects a button of the page and Ctrl+click runs its action; for a reader a plain click runs it.

### Formula bar and code editors

The bar lies under the ribbon, beside the panes, which it does not move; in a window under 800 points it takes two rows.

`formula.rs` shows `Name = <DAX>` for the measure, column or table selected. Enter commits with one command, Escape cancels, a click elsewhere commits. An invalid formula is kept all the same and
its error stays under the bar, as in Power BI Desktop. The text is checked by `dax.validate` a moment after typing stops, and typing never waits for the answer.

`dax_box.rs` and `m_box.rs` are the editors of the dialogs. **DAX query** and **TMDL** are `dax_query.rs` and `tmdl_view.rs`. Colours are worked out once per change, so that a long text stays
quick to type in. Tests: `formula_ui_tests.rs`, `dax_query_ui_tests.rs`, `tmdl_view_ui_tests.rs`.

### Data view

`data_view.rs` reads a table `PAGE` rows at a time (`table.rows`), at most `MAX_INFLIGHT` requests together, and keeps the pages near the view, so a table of any length scrolls without being read
whole. Rows not read yet show `…`. Sorting and filters (`data_filter.rs`) are view state: the model does not change. The same grid shows a query's preview and the records behind a data point.
Test: `data_view_tests.rs`.

### Model view

`model_view.rs` draws the tables and their relationships from the snapshot; `diagram.rs` only computes where they go, once for each snapshot. A file's own layout comes first; the tables
it does not place come after. At most `MAX_TABLES` cards and `MAX_RELS` lines are drawn, and only those on screen are painted. `props_pane.rs` edits the object selected, `model_explorer.rs` is
the tree at the right. Tests: `model_explorer_ui_tests.rs`, `apps/bicraft-desktop/src/tests/model_tests.rs`.

### Power Query editor

`pq_editor.rs` (with the other `pq_*.rs` files) keeps its changes as drafts in the window until **Close & Apply**, which is one command and one undo step. Closing with changes asks first.

- A step's preview is kept in `pq_cache.rs` under a key of what its evaluation reads. Renaming a step evaluates nothing; an edit reads again only from that step on.
- One preview is read at a time; the one that nobody waits for is stopped.
- `pq_live.rs` shows the rows of a formula while it is typed. **A query that reads a connector is never run that way**: each pause would ask a database or a paid service.
- Tests: `pq_editor_ui_tests.rs`, `pq_live_ui_tests.rs`, `pq_folding_ui_tests.rs`, `pq_speed_tests.rs`.

### Problems pane

`problems_pane.rs` runs `model.analyze`, `model.validate` and `report.validate` a moment (`DEBOUNCE`) after the last edit, only while it is open. `problem_rows.rs` puts the three answers
together, errors first, and a click goes to the object. A severity is an icon and a word, never a colour alone. Test: `problems_ui_tests.rs`. The Performance analyzer (`perf_pane.rs`) shows
BIcraft's own times. Never publish them beside Power BI Desktop's.

### The visual header, focus mode and drill

`focus.rs` draws the header of a visual and what it opens: focus mode, **Show as a table** (`focus_table.rs`), **Sort axis**, Spotlight. Focus mode draws a **derived snapshot**: the same report
whose page holds only that visual. So its clicks, tooltips and menus are the page's, those of the table's rows too (`menus::data_menu`). With **One column per series** the table's columns say which column and series of the visual they show (`focus::Origin`). A reader's sort is view state; an editor's is written in the report. Tests: `focus_ui_tests.rs`,
`focus_table_ui_tests.rs`. `interactions.rs` is the mode that sets how a selection reaches the others.

`drill.rs` draws the drill icons, the entries of the right-click menu and the page tooltips. The rules are the engine's (`crates/engine/src/interact_drill.rs`). A drillthrough to another report
opens that report in a tab, then filters it once it is loaded. Tests: `drill_ui_tests.rs`.

### Clicks and scrolling on a page

The renderer records a **hit map** while it draws (`bicraft_render::hits`): each place that takes a click, its action and its tooltip. The app finds the topmost place under the pointer and sends
that action. It decides nothing itself, so a click gives the same result in every shell and through MCP. A new mark that can be clicked is added to the hit map, not to the window.

A visual whose items overflow has a scroll bar (`visual_scroll.rs`). The first item shown is view state: never in the file, never sent to the engine. A snapshot holds a visual's first 1,000 rows;
further on, the app reads windows of rows around the place shown (`visual_rows.rs`, the command `visual.rows`), at most one window for each visual of the page. Totals, legends and the length of
the bar are those of the whole result. What cannot be read further is said under the visual.

Tests: `slicer_and_data_point_clicks_match_the_viewer`, `pages_equal_bicraft_render` (`apps/bicraft-desktop/src/tests.rs`), `visual_scroll_ui_tests.rs`, `visual_rows_ui_tests.rs`,
`slicer_scroll_ui_tests.rs`.

## Focus, keyboard and screen readers

### Moving the focus

Everything can be done without a pointer. The keys are listed in [the app](../desktop.md#keys); the code is `keyboard.rs`.

- **Sections.** Ctrl+F6 goes from one part of the window to the next. The code that draws a part registers it: `keyboard::section`, or `keyboard::pane` for a side pane. A new pane that does not
  is out of reach.
- **Tab stays in its section** and goes round. In a report framed by another page it goes through and out: a reader there must not be held.
- **The focus is always somewhere** (`keep_focus`). A control that goes away gives it to its neighbour. A dialog takes it, keeps Tab inside, and gives it back when it closes. Ask
  `keyboard::escape` before closing on Escape, so that an open list closes first.
- **Move egui's focus**, with `request_focus`; a highlight that is only painted is not read by a screen reader. The ring is drawn while the keyboard moves the focus.
- Tab is typed only in the formula bar and in the DAX query and TMDL editors (`types_tab`); Ctrl+F6 leaves them. Blocks fold in the formula bar and the DAX query view (`folding.rs`): the text stays whole, its folded lines have no height.
- **On the page** each visual is a control (`visual_focus.rs`), in the report's tab order; on a phone, in that of its layout. Ctrl+Right enters its data points (`point_keys.rs`) or a slicer's items (`slicer_items.rs`).
- **Key tips** (`key_tips.rs`): Alt or F10. The letters come from the ribbon's layout, so a new button has one by itself.

### What a screen reader is told

egui builds an accessibility tree (AccessKit) that the system reads on the desktop.

- Every control has a role, a name in the window's language that starts with its visible text, and its state. A greyed one says why. Two controls of one name in a dialog are told apart
  (`widgets::about`).
- What happens away from the focus is said by a live region: the status bar, or `keyboard::say` for the row a list marks while the focus stays in a text box. A live region keeps the same id
  (`live_place`), else it is read again.
- A button is a toggle only when `widgets::switches` says so. The place in a list goes through `keyboard::place`.
- The values of the visual the keyboard is on are a table of the tree (`visual_table.rs`).

These rules are checked in every frame any interface test draws (`tests/named.rs`, `tests/greyed.rs`). Others: `keyboard_ui_tests.rs`; `keyboard_tasks_ui_tests.rs`, a report made by keys alone;
`screen_reader_ui_tests.rs`, what is said at each step. The app was heard with Orca on Linux; the other screen readers are left ([G84](../gaps.md)).

### Screen readers in the browser

In a browser the window is one picture, and eframe drops the accessibility tree. The page therefore holds the window in words, in elements that are hidden from sight only
(`crates/view/src/webui/app.html`):

- **A reading view** has the report in words (`outline.rs`): the page, each visual with its text and values, and controls that act: page tabs, slicer items, data points, drill. Long lists come 50
  at a time.
- **The full app** has a copy of its panes and controls (`window_words.rs`), made once the keyboard moves the focus or the reader asks for it, so that a window used with the pointer pays nothing.
- **What the focus is on** is said in a live region (`spoken.rs`).

The words are written as text, never as HTML, and say only what this reader's roles let them see. A new kind of control of a reading view needs its words in `outline.rs`. Tests:
`outline_ui_tests.rs`, `spoken_ui_tests.rs`, `window_words_ui_tests.rs`, and key presses in real browsers (`apps/bicraft-cli/tests/browser_control.rs`).

### High contrast asked by the system

When the system asks for high contrast and no theme was chosen, the window starts in the High contrast theme, with the pages in high contrast too, and follows a change while it runs.
`apps/bicraft-desktop/src/contrast.rs` reads Windows' contrast themes, "Increase contrast" on macOS and, on Linux, the desktop portal; the browser asks `forced-colors` and `prefers-contrast`. The report's file never changes.
Test: `contrast_ui_tests.rs`.

## Fonts and direction of the text

### Characters the bundled faces lack

The window and the pages are drawn with the faces in the program (`fonts.rs`), never with the system's, so that both shells give the same pixels. Only a character that none of them has (Chinese,
Arabic, Hindi…) takes another face, looked for away from the window's thread when a text first needs it (`faces.rs`):

- on the desktop, among the folders of `BICRAFT_FONT_DIRS`, then the computer's fonts;
- in a browser, at the server: `GET api/font/<languages>/<characters>`, answered from `--font-dir`, `BICRAFT_FONT_DIRS` and the server's fonts (`crates/render/src/face_server.rs`). The request
  holds languages and code points and nothing else. The answer is a font with those characters only and never says which file it came from. A font that forbids it is passed over.

Until it comes, or without one, the character is a box, and the status bar says once what to do. The window's own text has emoji in one colour; the browser module holds no face for them: the server sends those glyphs. On a page they have their colours, from a font the browser asks for with the first one.

### Text boxes and right to left

egui lays a line from left to right. `bidi.rs` lays Hebrew and Arabic again in reading order once a frame is painted; labels, buttons and menus need nothing for it.

**Use `text_box::TextEdit`, never `egui::TextEdit`.** egui puts the caret of such a text in the wrong place; the wrapper (`caret.rs`) corrects it, and is egui's own box for any other text. In a
formula or a script (`bidi_code.rs`) the syntax stays from left to right, and only strings, names and comments follow their own direction. Reports read from right to left are in [their own
page](right-to-left.md). Test: `text_box_ui_tests.rs`.

## Mobile layout

**View › Mobile layout** (`mobile.rs`) edits the page's phone canvas: 324 points wide, 3,600 high, on a grid of 18 × 20 (`crates/render/src/phone.rs`, shared with the engine). Like focus mode, it
draws a derived snapshot that holds only the visuals placed there.

- Each gesture is one `visual.mobile`. The desktop layout never moves.
- With **Snap to grid** a move puts the corner on the grid and keeps the size; a resize puts both on the grid. This is what Power BI Desktop was seen to do.
- The Format pane then writes for the phone only (`visual.mobile_format`).
- **Auto-create** (`visual.mobile_auto`, `crates/engine/src/visual_extras_mobile.rs`) follows BIcraft's own rule: the reading order of the page, one column, two cards or slicers side by side. Its
  gap and halves are those Desktop was seen to leave; the heights are BIcraft's.
- **Cut** copies the selection and takes it off the phone; the page keeps it. Group says why it does nothing there: groups are the desktop layout's.
- Tests: `mobile_ui_tests.rs`, `apps/bicraft-desktop/src/tests/mobile_shots.rs`.

## On a phone

![A page read on a phone](../images/phone/reading.png) ![Its filters](../images/phone/filters.png) ![A visual over the whole screen](../images/phone/visual.png)

`phone::frame` says whether a reading view is a phone's: **upright** when it is narrower than `phone::NARROW`, whatever the screen; **on its side** when a screen for fingers is lower than
`phone::LOW`. Every other window is drawn as if this code were not there. All of it is view state.

| Part | File in `crates/ui/src/` |
|---|---|
| The bar, the page, gestures, zoom | `phone.rs` |
| The bar at the foot | `phone_foot.rs` |
| One visual over the whole screen (focus mode in a phone's frame) | `phone_visual.rs` |
| What may be filtered; the pills and what is staged; the sheets | `phone_choices.rs`, `phone_filters.rs`, `phone_sheet.rs` |
| Drawing a long page piece by piece where there is no thread (`RenderOptions::part`) | `phone_tiles.rs` |

- **The page** is its author's mobile layout, else the page laid out again in one column (`crates/render/src/recompose.rs`). That is a derived snapshot: nothing is written in the report. The
  rules are BIcraft's own; do not say that they are what Microsoft's mobile apps draw.
- **What a finger touches is at least `phone::THUMB` points**, the drill icons of the visual tapped last included (`drill::thumb_rects`). A page thrown glides on; the next finger stops it and does nothing else.
- **A filter changes nothing until the button is touched.** The button says the page's first figure as it would be, asked of the engine (`visual.rows` with `after`), never computed in the window.
  The choices are sent as one action (`choices`), those that apply them last: the page changes once, or not at all when one is refused.
- A filter card its author hid is nowhere; a locked one is said and cannot be changed.
- The value read under a finger is the one the tooltip says.
- **Share** holds what the role and the server allow: copy the address (never a token), Export to PDF, Print, Download. With nothing allowed there is no button.
- Turning the phone keeps the page, the selection, an open sheet and the place read, and asks nothing of the server.
- Nothing moves by itself when the system asks for less motion (`Shell::less_motion`).
- Tests: `phone_ui_tests.rs`, `phone_filters_ui_tests.rs`, `phone_visual_ui_tests.rs`, and gestures in a real browser (`browser_control/gestures.rs`).

### The reports of a server

![The reports of a server](../images/phone/home.png)

`phone_home.rs` lists the reports a server lets this reader open ([server-mode.md](server-mode.md)). **The server says which**; the window never asks for one by a name of its own. An editor, a
framed report, `bicraft-cli view` and wider windows have no home. A touch opens the report in the same page. Back goes from the home to the report, and from a report opened there to the home,
then out. The pins and the last ones opened are preferences of this browser. Test: `phone_home_ui_tests.rs`.

## The control channel

An agent, a script or a test can drive the running window and look at it. **Each request runs the code a click runs** (`crates/ui/src/control.rs`), on the window's thread, between frames. Never
drive BIcraft with the system's synthetic mouse and keys.

```text needs-app
bicraft Sales.pbip --control 0            # a free port of 127.0.0.1
bicraft-cli ui command measure.add '{"table": "Sales", "name": "Margin", "expression": "[Total] - [Cost]"}'
bicraft-cli ui ui.screenshot --out window.png
```

The methods are listed in `control::METHODS`: read the state (`ui.inspect`, `ui.commands`), run a command as its button does (`command`), open a file (`app.open`), switch what a click switches
(`ui.set`: tab, theme, logo, view, page, visual, model object, ribbon tab, pane's tab, turning pages), the palette and the forms, `ui.close`, `ui.wait` until nothing is pending, `ui.screenshot`.

On the desktop (`apps/bicraft-desktop/src/control.rs`):

- It is off unless `--control PORT` or `BICRAFT_CONTROL_PORT` asks for it, and listens on 127.0.0.1 only.
- A new token is made at each start and written, never printed, to a file only its owner can read: `--control-file`, `BICRAFT_CONTROL_FILE`, else `control.json` beside the settings.
- One JSON object per line, one reply per line. A wrong token, or a line that is not a request, closes the connection: a web page cannot slip a request in.
- A window minimized, or covered by another, draws nothing by itself, and its clock stands still: while a request waits, it is asked to draw all the same (`hidden` in `control.rs`).
- `Limits` bounds connections, requests per second, line size, idle time and waits. A request the window had not started when its wait ended never runs, so a retry cannot run it twice.

A new thing that a click can switch gets its key in `SET_KEYS`, and `ui.inspect` says it. Tests: `control_tests.rs`, `control_ui_tests.rs`, and the desktop's own `control_tests.rs`.

### Control channel in the browser

A page cannot listen, so the server passes the messages on (`crates/view/src/control.rs`): the agent posts to `/api/control`, the page gets the request on an event stream, runs it with the same
code, and posts its reply. Start it with `bicraft-cli view --control`, or `bicraft-cli serve --viewer-control` ([on a server](web-deployment.md#ui-control-channel)); ask with `bicraft-cli ui --view` or
`--serve`.

- Without the option the addresses answer 404.
- **The agent's address refuses a browser** (`Origin`, `Sec-Fetch-Site`) even with the token. The page's own token is not the agent's.
- A request goes to one page, and only that page may answer it. The channel never gives more than the page may do: on `bicraft-cli view` no engine command runs.
- Tests: `crates/view/tests/control.rs`, `crates/mcp/tests/http_control.rs`, `apps/bicraft-cli/tests/browser_control.rs`.

### Headless render

`bicraft FILE --render OUT.png` draws the whole window with no display and no graphics card (`apps/bicraft-desktop/src/headless.rs`). It drives the app with the control channel's own requests:
wait, `--set` (the parameters of `ui.set`), wait, screenshot. `crates/ui/src/offscreen.rs` fills egui's triangles on the processor.

**The same file, size and options give the same bytes**, except for characters that need a font of the computer: no thread, no clock, no settings file, no journal. Keep it so. The picture is not
the graphics card's to the last pixel. Sizes and time are bounded (`MAX_SIDE`, `MAX_PIXELS`, 120 s). Test: `headless_tests.rs`.

## Tests of the interface

- **Most tests** are in `crates/ui/src/tests/`: egui_kittest runs the real app over an engine session, without a graphics card, and reads its accessibility tree. Press keys and click as a person
  does; look controls up by their name.
- **Every surface** (`every_surface_ui_tests.rs`) opens each command's window, dialog, pane and menu, at several sizes, in the themes and languages, and fails on a text cut or drawn over another,
  a control out of reach, a weak contrast. A new command or page is looked at by itself.
- **Both shells**: a pane that matters compares its frames in the two.
- **The desktop's own** (`apps/bicraft-desktop/src/tests/`): files, dialogs, the server, live reload. `tests/long_day.rs` leaves the window open for days in the time of a test and compares what
  it holds.
- **Pictures**: `cargo test -p bicraft-desktop --features gpu-tests` draws with wgpu; `BICRAFT_DESKTOP_SHOTS=DIR` keeps the PNGs. The nightly run does it when a card, or a program in its place,
  is there. `BICRAFT_GUIDE_PICTURES=DIR cargo test -p bicraft-ui guide_pictures` draws the pictures of the user guide again, reduced to 192 colours before they are kept.
- **The browser's rules** without a browser: `apps/bicraft-web/src/protocol.rs`, and `tests/fuzz_smoke.rs` for hostile answers.
- **Real browsers**: `apps/bicraft-cli/tests/browser_control.rs` runs Chromium, Firefox and WebKit. It is ignored by default and needs `bicraft-cli` built with the app; its first lines say how to
  run it.

Look at a change yourself as well: `--render`, or the control channel and `ui.screenshot`, and read the accessibility tree with the picture. How long the window takes, and the tests that watch
it, are in [checks.md](checks.md).

## The snapshot

The interface never reads a file. The engine describes the whole session in one JSON document, the **snapshot**, and the window, the browser app, the viewer server and the renderer draw what it
says. An agent's `report.render` draws from the same document, so everybody looks at the same report.

`Session::snapshot` (`crates/engine/src/snapshot.rs`) builds it. It never fails: what cannot be computed becomes a field with a reason, and a fault while building gives a snapshot with `error` and
no model or report. The caller chooses the view it wants:

| Call | Gives |
|---|---|
| `snapshot`, `snapshot_with` | the session under its own reader state |
| `snapshot_view`, `snapshot_view_with` | the session under a reader state given by the caller: a server has one per page opened |
| `snapshot_assets` | the images the snapshot names |

The format has a version, `SNAPSHOT_VERSION`, which is 1. A producer may add a field at any time; a reader ignores the fields it does not know and does without those that are absent. So a new
field is always optional, and an old field never changes its meaning.

### What a snapshot holds

| Key | Holds |
|---|---|
| `version`, `revision`, `source`, `dirty` | the format, the state of the session, the file it came from, what is not saved |
| `last_command` | the command that ran last, and its error; `dry` after a preview or a check; `mistake` when it kept a formula that is not valid |
| `model` | tables, columns, measures, relationships, the diagram, and the names the forms offer; `null` without a model |
| `report` | the pages with their visuals, the theme, the settings, the filter cards; `null` without a report |
| `interaction` | what the reader did: the page shown, the focus, View as ([what a reader does](#what-a-reader-does-on-a-page)) |
| `validation` | what is wrong in the model and the report; `pending` when it is left to a later snapshot |
| `commands.disabled` | each command an editor cannot run now, with the reason; the app greys its button with it |
| `ui`, `display_culture` | the language of the texts BIcraft writes in a visual, and the culture that names the fields |
| `bookmarks`, `dax_queries`, `tmdl_scripts`, `recovery`, `import`, `perf`, `as_of`, `last_state` | the parts of the panes that show them; `holds_rows`, never on a server: the rows a load asked for stay in memory until a save |
| `view` | on a server only: the reader's role, which session is read, what was kept from the last visit |

A visual has its place, its type, its fields, its `format`, its `data`, and the parts described below. Coordinates are report pixels.

Some rules hold everywhere:

- A colour is `#RRGGBB`. A date is ISO 8601 text. An infinite value is the text `"Infinity"` or `"-Infinity"`; what is not a number is `null`.
- `name` is always the name in the model or the report, because lookups use it. A translated caption comes beside it, in `caption` (`Captions::apply_snapshot`,
  `crates/engine/src/translations.rs`); a field's `label` is what to show.
- Bytes are never in the snapshot: an image is an `id`, served apart ([images](#images)).
- Under a server's model roles, nothing in it may name or count what the roles hide: see `crate::role_metadata` and [model roles](auth.md#model-roles). A new field that names an object of the
  model must go through the same filter.

Tests: `crates/engine/tests/report/snapshot_tests.rs`, `snapshot_visual_tests.rs`; under roles, `crates/mcp/tests/http_viewer/told.rs` and `unseen.rs`.

### Revision, stamp and limits

`revision` goes up by one after each command that changes the model, the report, the source or what is unsaved. A click of a reader does not move it: `interaction.seq` moves instead.

`Session::snapshot_stamp` tells whether a snapshot kept earlier is still the answer. Two snapshots of the same reader state with equal stamps are equal but for `last_command`. It gives `None` when
a snapshot must be built each time: while the Performance analyzer records, after a refresh was asked for, on a paused report, or under a language or a date given for one call. `snapshot_minute`
adds the minute when a visual depends on the time of day. The server keeps serialized snapshots under both (`KeptSnapshots`, `crates/mcp/src/http/viewer.rs`). Whatever a snapshot starts to depend
on must enter the stamp, or a reader is shown an old answer.

`SnapshotLimits` caps every list. A list that is cut sets `truncated` on its parent. The limits that shape the interface:

| Limit | Default | Effect |
|---|---|---|
| `data_rows_per_visual` | 1000 | rows carried for a visual; the next ones are asked for with `visual.rows`. BIcraft's own visuals carry more |
| `data_budget_ms` | 1000 | what one snapshot may spend on values not computed yet |
| `shown_page_only` | off | only the page shown is computed; the window uses it for its first snapshots |
| `validate` | on | off, the checks are left to a later snapshot |
| `schema_check_visuals` | 100 | past this number of visuals, the PBIR schemas are checked only by `report.validate` |
| `last_state` | off | visuals not computed yet show what an earlier session kept ([the last state](#the-last-state-of-a-report)); only a window sets it, never an answer to a program |

Because of the budget, one snapshot may be incomplete. `watch::data_pending` (`crates/engine/src/watch.rs`) says so, and whoever publishes snapshots publishes again until it is false. A snapshot
computes the page shown first, then the pages that changed, then the others.

### The rows of a visual

`data` is the small result a visual draws: `status`, `columns` (each with its role, kind and type), `rows`, and `truncated`. It is `null` when the visual has no field, or was not reached yet. How
the values are computed is in [engine.md](engine.md); the reading of the visual's question is in `crates/engine/src/preview.rs`.

- **Filters.** The rows obey the filters of the report, of the page and of the visual, and the other slicers of the page, unless `visualInteractions` says `NoFilter`. A slicer never filters
  itself. A hidden slicer filters like the others (`preview_filters.rs`).
- **A filter that cannot be read** (a shape a newer file has) is skipped, and `filters_ignored_reason` names it: the visual wears a badge. **A filter that is read but cannot be applied** leaves no
  figure at all. The visual is never asked again without it.
- **Order.** The visual's sort when it has one; otherwise the grouping columns, ascending, by their sort-by column if there is one. `sort` says which sort is in force.
- **Totals.** `totals` is a table's total row and `subtotals` the wider groups of a matrix or a chart. Each is evaluated in its own filter context, never added up from the rows. When one is
  missing, `totals_reason` or `subtotals_reason` says why. A front end draws no sum of its own in its place.
- **Cut short.** `total_rows` is the full count, or `null` with `total_rows_over` when nobody counted. `cut_short` lists what is missing for want of time, rows or memory (`order`, `totals`,
  `shares`, `items`, `sparklines`, `calculations`, `highlight`, `formatting`), each with its reason; the renderer says it under the visual.
- **Beside the rows**: `cell_styles` (conditional formatting: colours, bars, icons, links), `formats` (dynamic format strings, one per cell), `highlights` (the highlighted part of each value),
  `error_bars`, `lines`, `forecast` and `anomalies` (BIcraft's own estimates), `past_currency` (the names of the values that pass the largest Currency).

A visual that takes too long stops with a reason (`MAX_TIME` in `preview_eval.rs`, or `BICRAFT_VISUAL_SECONDS`). Results are kept in the session, by data, model and question: moving or formatting
a visual asks nothing again.

Three readings to keep: a top N keeps the ties of its last place and never a blank; a relative date is resolved with today, or the day of `view.set_as_of`; an implicit "Standard deviation" or
"Variance" of a field is that of the whole population. A calculated column that the stored data lacks is computed once per row, and kept until the model or the data change.

### Data states, and why there are no values

`data_state` says in one word what a visual holds, whatever the language: `ok`, `no_rows`, `blank_values`, `partial_blank`, `not_bound` or `not_evaluated`, with the counts of cells
(`bicraft_render::data_state`, `crates/render/src/state.rs`). `report.render` answers the same words.

A visual without values must say why, never look like an empty one. `data.cause` is a code, written by `crates/engine/src/preview_no_values.rs`:

`reading`, `paused`, `no_data`, `refresh_failed`, `refresh_file`, `memory`, `memory_machine`, `time`, `cancelled`, `roles`, `field`, `source`, `unsupported`, `fault`.

The renderer words each one from `ui.strings` (`crates/render/src/without.rs`). A new cause needs its sentence there and in `ui_lang.rs`. Without a cause, `reason` is shown as it is. A paused
report shows the values it last had, with `pending: true`. Tests: `crates/render/src/empty_box_tests.rs`, over the cases of `testsupport/empty_cases.rs`.

### Values bound to a measure

A measure can give the text of a title, a subtitle, a text box, a button, its fill, its destination or its tooltip, a constant line, or the end of an axis (`Slot` in
`crates/engine/src/bound_values.rs`). Each is evaluated like a card: in the visual's filter context, without its grouping. The value goes where the fixed text would be, written with the measure's
format, so what draws it needs to know nothing.

When a value cannot be evaluated, the visual gets `preview_reason`, and the renderer marks it. `bound_pending` says that it comes with a later snapshot, `bound_kept` that it is the one an earlier
session kept. Tests: `crates/engine/tests/report/bound_values_tests.rs`.

### Visual details

What a visual shows besides its rows comes from `crates/engine/src/snapshot_visual.rs`. Each part is there only when the visual sets it.

| Key | For |
|---|---|
| `text` | a text box: paragraphs and runs, with `bound` and `field` on a run a measure gives |
| `button`, `shape` | text, icon, fill, outline, and what each state changes (`hover`, `press`, `disabled`) |
| `navigator` | a page or bookmark navigator: its layout, its style by state, its bookmark group |
| `action` | what a click on a button, an image or a shape is set to do, for the editor of actions |
| `format.reference_lines`, `format.series_colors`, `format.column_styles`, `format.small_multiples` | the analytics lines, the colours by series or value, the columns of a table, the grid of panels |
| `visual_types`, `roles` | the types the gallery offers and the wells of a visual |

Text is capped (`MAX_PARAGRAPHS`, `MAX_RUNS`, `MAX_TEXT`). A web link is followed only when it is `http`, `https` or `mailto` (`safe_url`, `interact.rs`).

### Slicer fields

`slicer` says what a slicer shows: its `mode` (`list`, `dropdown`, `tile`, `text`, `between`, `before`, `after`, `relative`, `single`), its `selected` values, and:

- `inverted`: the values listed are the ones left out (Select all, then some unticked);
- `range` with `from` and `to`, and `domain`, the ends of the column over every stored row. `filter_only` says that the file holds the filter without the bounds to show;
- `relative`: the words of the setting, and the days they cover today;
- `single_select`, `strict_single`, `select_all`, `search_box`, `search`, `match`; `pending` and `apply_button`: the choice waits for a button ([slicers](#slicers-and-the-apply-button));
- of several fields, `paths` (the items chosen, each as its values, top level first; one under another turns it round) and `open` (the items open, as a matrix's): `crates/render/src/slicer_levels.rs`.

The bounds saved for display win over those of the filter. A selected value that no row holds is still listed and ticked. The renderer reads this part in `crates/render/src/slicers.rs`, and never
guesses a selection from the rows.

### Formatting keys for the renderer

`format` holds the look of a visual with plain keys (`title`, `legend`, `x_axis`, `labels`, `lines`, `card`, `gauge`, `pie`, `table`…). `crates/engine/src/theme.rs` and `theme_format.rs` resolve
them. For each key the last source that sets it wins:

1. the theme's style for every visual, then for this type, in the base theme and then in the custom theme;
2. the visual's own `objects` and `visualContainerObjects`.

- Only what is set appears. What Power BI draws when nothing is set belongs to the renderer, so the snapshot does not write a default.
- Theme colours are resolved here, tints and shades included. The snapshot has no theme reference left.
- What a single series sets is apart, in `series_labels` and `series_lines`, by data column; the labels of one value of a field are there too, by that value (`{field, value, column}`).
- `display_units` is `0` for automatic, `1` for none, else the divisor.
- `report.theme` is `null` only for a report without a theme. No theme file is shipped: the built-in values are the public defaults, and for the Fluent 2 base theme the ones BIcraft measured.

A new format property needs its line in `theme_format.rs` (a property of a file that nobody reads is silently lost), then the renderer ([render.md](render.md)). Test:
`snapshot_theme_background_and_format`.

### Names and lists for the forms and the panes

A form offers a list for each object a command names. The snapshot gives these by name only, at most 1000 of a kind (`NAMES`): hierarchies, partitions, calculation items, shared queries, roles,
cultures, perspectives, the report's own measures. The panes and dialogs read a little more:

| Key | Read by |
|---|---|
| `model.security`, `model.perspective_members` | Manage roles and Manage perspectives |
| `refresh_policy`, `range_filtered`, `model.incremental_refresh` | Incremental refresh (`crates/engine/src/refresh_policy.rs`) |
| a column's `aggregation`, a table's `aggregation_precedence` | Manage aggregations (`user_aggs.rs`) |
| `synonyms`, `summarize_by`, `data_category`, `display_folder`, a group column's `group` | the Properties and Data panes |
| `model.diagram` | the Model view: the cards of the file's own layout, and each layout tab |
| `recovery`, `import`, `perf` | [recovery](recovery.md), the notes of an import (`readers.rs`), the Performance analyzer (`perf.rs`) |

A dialog reads what the engine holds and never keeps a copy of its own. Test: `the_snapshot_names_the_objects_the_forms_pick`.

### Filter cards

`filters`, on the report, on a page and on a visual, are the cards of the Filters pane in the pane's order (`card_json`, `crates/engine/src/visual_props.rs`; `filter_edit.rs`). A card has the
field, its `type` (`basic`, `advanced`, `topn`, `relative`, `include`, `exclude`, `none`, `other`), its `condition`, and whether it is `locked` or `hidden`.

- `condition` has the shape the filter commands take: a client changes a card by sending it back with its changes.
- `none` is a card without a condition. `other` is a condition BIcraft does not read; it is kept as written, and its `condition` is `null`.
- `filter_sort` gives the order of the cards, and `filter_pane_format` the colours the report gives the pane. The pane uses the app's own colours where the report sets none.

Tests: `crates/ui/src/tests/filters_ui_tests.rs`, `crates/engine/tests/report/filter_order_tests.rs`, `filter_pane_format_tests.rs`.

### Custom visuals and BIcraft's visuals

- `report.custom_visuals` lists the custom visuals the report embeds, with their icon. A visual of such a type has `custom_visual`, and is drawn as a labelled placeholder: BIcraft never runs its
  code. Its wells are those its package declares.
- `report.bicraft_visuals` lists BIcraft's own visuals, embedded or not ([community visuals](community-visuals.md#built-in-by-default)).
- Such a visual carries what draws it: `spec` or `spec_error` (`spec_visual.rs`), `chart_pack` with its kind, options and the `cards` of the Format pane (`chart_pack.rs`), or `bicraft_visual`
  (`bvis.rs`).
- `earlier_look` is set when the report holds a version from before 2.0.0.0: its drawing stays as it was ([look](../formats/visual-look.md)). `identity` is its visual identity
  ([identity](../formats/visual-identity.md)); `report.identity` is `{current, kept: [name], font?}` (`font`: the families of its names, for the texts of Power BI's own visuals).

The renderer draws these visuals itself from this, so a click on them works as on any visual. The lists are filled in `images.rs`. Tests: `crates/engine/tests/report/builtin_visuals_tests.rs`,
`own_visual_interactions_tests.rs`.

A key influencers visual has `key_influencers`; the estimate in it is always marked as BIcraft's own estimate ([key influencers](key-influencers.md#snapshot-fields)).

### Mobile layout data

A visual placed on the phone layout has `mobile`: its place on the phone canvas, its `tab_order` there and `formatted`. When the phone layout has a format of its own, `format` and `title` are there too, already merged
over the visual's, with each other field of the visual that they change (the `text` of a text box, a `button`, the settings of one of BIcraft's own visuals), and `data` when it has conditional formats of its own (`mobile_snapshot`, `conditional_on_phone`, `crates/engine/src/visual_extras.rs`). The app makes a page 324 wide of these and draws it as any page ([mobile layout](#mobile-layout),
`crates/ui/src/mobile.rs`). A visual without `mobile` is not on the phone layout.

### Decomposition tree data

A decomposition tree is evaluated level by level (`crates/engine/src/preview_decomp.rs`; the rules are in [its format page](../formats/decomposition-tree-bb.md)). `data.decomp` holds the root, the
`levels` with their members sorted, the member on the path (`selected`, and `auto` when a split chose it), where each level is scrolled (`start`), the levels scrolled out (`shift`), and the
options. `data.rows` holds the root, then the members of each level with the path above them, so a highlight and a selection work as on any visual.

## The viewer server

`crates/view` serves a report to a browser on this computer. It holds no engine: a front end publishes snapshots into it, and answers the clicks it passes on.

| Command | Publishes |
|---|---|
| `bicraft-cli view PATH` | a file or a project, read again when it changes on disk |
| `bicraft-cli mcp --view` | the session of an agent, after each tool call |

Both are in `apps/bicraft-cli/src/view_cmd.rs`; their options are in `bicraft-cli help view`, `bicraft-cli help mcp` and [the user guide](../browser.md). `bicraft-cli serve` is another server, on a network,
with accounts: `crates/mcp/src/http/viewer.rs`. It takes the pages, the routes' names and the drawing from `crates/view`, and gives each page opened a **view** of its own, named by `?v=`
([the pages on a server](web-deployment.md#the-pages-on-a-server)).

`view` publishes, waits, and publishes again: until every visual has its values, when the file changes (`Watcher`, `crates/engine/src/watch.rs`, which waits for the files to be quiet), and after
each click. If a file cannot be read again, the last good state stays. The images go out before the snapshot that names them (`publish_with_assets`). What the report shows is kept for its next
opening after a moment of rest, and at Ctrl+C.

A click under `mcp --view` changes the agent's own session: `view.interactions` tells the agent what the person selected.

### Routes, tokens and limits

| Route | Answers |
|---|---|
| `GET /`, `GET /app/` | the browser app ([serving it](#serving)) |
| `GET /api/state` | the latest snapshot |
| `GET /api/events` | server-sent events: each new snapshot, inline up to `INLINE_LIMIT`, else its number only |
| `GET /api/first` | on a server, the first page of a phone, drawn by the server (`crates/view/src/first.rs`) |
| `GET /api/asset/<id>`, `GET /api/font/…` | an image; the glyphs of characters the app lacks |
| `POST /api/interact` | a click, or an export |
| `GET /api/download/<id>` | a file an export made |
| `POST /api/open-in-desktop` | hands the saved file to the system |
| `/api/control` | the control channel, with `--control` ([control channel](#control-channel-in-the-browser)) |

What protects them, and must stay:

- The server listens on the loopback address only; `start_with` refuses any other. Every request needs a localhost `Host`, against DNS rebinding.
- A route that acts needs the token of this run (`X-Bicraft-Token`, embedded in the page, compared in constant time), and, when the browser sends them, the `Origin` of this server and
  `Sec-Fetch-Site: same-origin`. A body must be `application/json`, which a form of another site cannot send. The server gives no CORS header.
- `POST /api/interact` takes `MAX_BODY_BYTES`, queues `MAX_QUEUED` clicks and waits `INTERACT_TIMEOUT` for the answer. The new snapshot is published before the click is answered.
- Connections, streams, headers and write times are capped (`MAX_CONNECTIONS`, `MAX_SUBSCRIBERS`, `REQUEST_DEADLINE`, `WRITE_TIMEOUT`). A slow client misses snapshots; it never blocks a publish.
- The viewer runs no command but `view.interact` and the exports. `--read-only` turns off both.
- On `serve`, a view belongs to the identity that opened it, and its pictures and files are given to it alone.

Tests: `crates/view/tests/server.rs`; for a server, `crates/mcp/tests/http_viewer.rs` and its folder; hostile requests, `crates/mcp/tests/http_attack.rs`.

### Images

`crates/engine/src/images.rs` finds the images of a report: wallpapers, page and visual backgrounds, image visuals, the states of a button, the icons of custom visuals, the fills of a visual
identity. An `IMAGE` in the snapshot is `{id, mime, width, height}`, and `id` is the start of the SHA-256 of the bytes.

- A source is a file inside the report or a `data:` URL. **A web address is never fetched.** A path with `..` is refused.
- The type is read from the bytes: PNG, JPEG, GIF, WebP, BMP or SVG. Anything else is left out, as is what passes `MAX_IMAGE_BYTES`, `MAX_IMAGES` or `MAX_IMAGES_TOTAL_BYTES`.
- An image is served as inert: its own content type, `nosniff`, a sandboxed content policy so that an SVG runs no script, and same-origin only. Its address is its content, so the browser keeps it.
- `background_transparency` covers the colour and the image of a background.

Tests: `crates/engine/src/images_tests.rs`, `assets_are_served_with_safe_headers`, `assets_are_filtered_and_capped`.

### Exports from the viewer

A page asks for a file with the same route as a click. `is_view_export` and `view_export_request` (`crates/engine/src/export_data.rs`) turn the action into a command:

| Action | Command |
|---|---|
| `export_data` | `visual.export_data`: CSV, or XLSX with the layout |
| `export_pdf`, `print` | `report.export_pdf`: the page shown, all of them, a range |
| `export_png` | `report.render` |
| `document` | `model.document` |
| `convert`, `redact` | another format, or a redacted copy, of the saved file |

`Session::export_view` runs it and returns the bytes: nothing is written in the project. The export runs under the reader's slicers, selections and View as, and the report's own setting on exports
applies. The file is offered at a random address, for a short time, with the page's token (`offer_download`, `MAX_DOWNLOADS`, `DOWNLOAD_TTL`). What a server's readers may export:
[server mode](server-mode.md). Tests: `offered_downloads_need_the_token_and_are_attachments`, `crates/mcp/tests/http_viewer/rights.rs`.

### Open in Power BI Desktop

`source.desktop` says which saved file the button would open: `path`, or the `reason` there is none, and `unsaved` when the session has edits the file lacks. `Session::desktop_target`
(`crates/engine/src/desktop_open.rs`) works it out, for `.pbix`, `.pbit` and a project's `.pbip`.

The request names no file: the server opens only the target the front end set at its last publish (`set_open_target`), and only a file of these three types that exists. It is handed to the system
without a shell. A double click starts one program (`OPEN_COOLDOWN`). BIcraft never needs Desktop: this only follows a click. `--no-open-button` removes the button; the command is
`file.open_in_desktop`. Tests: `open_requires_the_token_and_this_origin`, `open_states_no_file_unsaved_cooldown_and_errors`.

## What a reader does on a page

A reader's clicks change a **state**, `Interactions` (`crates/engine/src/interact.rs`), never the report. Saving a file writes nothing of it, `revision` does not move, and `reset` drops it. The
state lives in the session, or in the reader's private view on a server.

Every click is one command, `view.interact`, with an `action`. The front ends say what was clicked; the engine decides what it means. **No front end holds a rule of its own.** The actions and
their parameters are in [the command list](../agents/commands.md). An unknown action, page, visual or parameter is an error, and leaves the state as it was; `choices` holds several actions and is one change or none. `visual.rows` and `records` read under
the state without changing it, and `rows` can be asked under choices not made yet (`after`).

For each snapshot the engine derives reports from the session's:

- the **data report**, which is evaluated: the state is written where Power BI Desktop would store it, so the evaluator has no special case;
- the **highlight report**: the visuals that a selection highlights, with the selection as a filter. Its results become `data.highlights`;
- the **display report**, which describes the visuals: the data report, with a slicer's waiting choice shown.

The rules come from what Power BI Desktop does, recorded in the [interaction oracle](interaction-oracle.md#interaction-rules-established). `click_states_match_the_interactive_viewer`
(`xtask/src/oracles/interactions_tests.rs`) plays the recorded clicks on `view.interact`. A change of a rule must keep it green.

### Slicers and the Apply button

- A plain click selects that value alone, or clears it if it was the only one. Ctrl+click adds or removes. Select all clears the selection.
- With `strictSingleSelect`, one value is always selected: the first of the list when nothing is. That choice is never written to the report. With `singleSelect` off, a plain click toggles.
- A click on a synced slicer gives the same selection to its whole group, on every page, hidden copies included. The copies are not made equal when the report opens.
- Values are compared as the model's language does. `null` is the blank item.
- A range is `>=` and `<=`, and for a date it ends before the next day. A text slicer means "contains", whatever the case. A relative date covers today.
- While a page has an Apply all slicers button, its slicers wait for it, whatever the storage mode. With an Apply button on each slicer (query reduction), each waits for its own (`slicer_apply`).
  Clear all slicers clears them all and keeps the selected points.

### Selecting data points

- A click selects a point: its grouping values. Ctrl+click adds or removes one. A click on the only point selected, or on the background, clears. A page has one selection.
- The visual clicked is not asked again: its other points fade. Each other visual with fields is reached: highlighted when its type can (`HIGHLIGHT_TYPES`, or one of BIcraft's that says so),
  filtered otherwise. The page's `visualInteractions` and the report's default setting change that (`mode_of`).
- A slicer's filter always stays in force under a selection.
- A highlighted visual keeps its full values; `highlights` holds the part to draw over them.
- When a filter takes away the points selected, `selected.gone` says so: the selection filters the page still, and the app offers **Clear the selection**.
- A mark that stands for many rows sends its points, or past `MAX_LISTED` a set of rows with a seal. The engine refuses a set drawn from other rows (`crates/render/src/row_set.rs`).
- Several points over columns of several tables keep only the combinations clicked. When no table reaches them all, each table is filtered by the part it reaches
  (`crates/engine/src/preview_eval_cross.rs`). This is BIcraft's reading, not checked against Desktop.

What lands where on the drawing comes from the renderer's hit map (`crates/render/src/hits.rs`, `hover.rs`): a shape, the action of a click and the rows of the tooltip. A hit marked `same: true` has the action of the one before it; `rings` are the other rings of an area of several. Tests:
`crates/engine/tests/report/interact_tests.rs`, `interact_g29_highlights_tests.rs`.

### Filters changed by a reader

A reader may change the condition of a filter card (`filter`, `filter_clear`; `reader::filter` in `interact_reader.rs`). The change shows in the visuals and in the pane, and for that reader only.

It is refused on a card the author locked or hid, on a field without a card, for the lock and hide flags, for a top N outside a visual, and for another type of condition unless the report lets
readers change it. A locked card keeps its place, with its lock and the reason. These refusals are in the engine; the greyed control is only the courtesy. Tests:
`crates/engine/src/interact_filters_tests.rs`, `crates/ui/src/tests/reader_filters_ui_tests.rs`.

### Bookmarks in the viewer

A bookmark, a bookmark button or a bookmark navigator applies to the reader's view only (`crates/engine/src/interact_bookmark.rs`). Within the options of the bookmark, it brings back the page, the
visuals hidden or in spotlight, the sort, the filters, the slicers, the selected points and the drill. `interaction.bookmark` is the last one applied, the one a navigator shows as pressed. A page
that no longer exists is told in `warnings`. `bookmark.apply`, for an editor, reads the same document. Tests: `interact_bookmark_tests.rs`.

### The state of a drill, a drillthrough and a page tooltip

The code is `crates/engine/src/interact_drill.rs`; what Desktop does is in [drill-desktop.md](../formats/drill-desktop.md).

- **Drill.** A visual whose axis or rows hold two levels or more has `drill`: the levels shown, the values drilled into, and which moves are possible. The front ends grey their icons from it and
  compute nothing. A matrix can drill on its rows or its columns: each action then names the `role`.
- **Drill mode.** While it is on, a click drills into the point. While it is off, it selects.
- **Other visuals** follow a drill only when the drilled visual's own `drillFilterOtherVisuals` says so.
- **The file.** The state is written in the data report with the fields Desktop saves. `view.keep_drill` writes them in the report itself, as one edit, when the author asks.
- **Drillthrough.** `interaction.drillthrough` lists the pages a point can open. The page opens filtered on the point, with the filters of the source unless the page refuses them, and Back
  returns.
- **Page tooltips.** `interaction.tooltip_page` names the page to show under the pointer. The `tooltip` action evaluates it for the point; `null` takes it away.

A drill, a tooltip and a drillthrough all carry capped lists (`MAX_CARRIED`, `MAX_LEVELS`). Tests: `crates/engine/tests/report/interact_drill_tests.rs`, `interact_drill_desktop_tests.rs`.

### Drillthrough to another report

When the report allows it and a page of another report is a cross-report target, a point can open that page (`crates/engine/src/interact_cross.rs`). The reports looked at are the files opened
before and those of the same folder; on a server, under the workspace. Fields match by table and name. The Power BI service cannot be observed here: this is BIcraft's reading.

The drillthrough changes nothing in the session. It answers a **handoff**, `cross_report`: the report, the page and the filters. The caller opens the report and sends `drillthrough_apply` there.
Back answers `cross_back` in the same way. `bicraft-cli view` follows both (`Follow` in `view_cmd.rs`), Back only to a report it came from. `mcp --view` does not: the agent's session stays on its
file, and the page names the report to open.

### Focus, spotlight and sort in the state

`focus`, `show_table` and `spotlight` are display state: they are in `interaction`, change no data, and the front end draws them ([the window](#the-visual-header-focus-mode-and-drill)). A page
change ends the focus and the spotlight. `sort` is different: it is written in the data report, so the visual's `sort` and `data` follow it. `tree_toggle` and `gantt_toggle` fold a branch for this
reader. Tests: `interact_reader_tests.rs`, `interact_focus_tests.rs`.

### View as

Modeling › View as shows the report as the chosen roles, and as another user, would see it (`crates/ui/src/view_as.rs`; `view_as` in `view.interact`). The rows are removed **before** any question
is asked, so no DAX brings them back: visuals, slicers, `dax.evaluate`, `table.rows` and exports all read the secured data (`crates/engine/src/preview_rls.rs`, `preview_eval_rls.rs`).

- A role's filter is evaluated for each row of its table and for its blank row. It reads the other tables whole.
- The rows kept filter the many side of each active relationship, and the one side too when the relationship's security filter goes both ways. A one-to-one relationship always goes both ways.
- With several roles, the rows each one keeps are added together. A role that filters nothing keeps everything.
- **A filter that cannot be evaluated fails every read**, with its reason. The unfiltered data are never shown instead.
- A table or column that every chosen role hides does not exist: a visual that uses it says so.
- The evaluations have a state and caches of their own, which never mix with the session's.

On a server, View as only narrows what the caller's own [model roles](auth.md#model-roles) leave. The checks against the engine's answers are in
[the DAX oracle](dax-oracle.md#row-level-security). Tests: `crates/engine/tests/report/interact_view_as_tests.rs`, `ols_tests.rs`,
`crates/ui/src/tests/view_as_ui_tests.rs`.

### What a reader's view keeps between visits

On a server, a signed-in reader finds again the page, the slicers and the filter cards they left. `Session::kept_state` writes only what differs from the report, and `restore_kept` checks each
part against the report as it is now (`crates/engine/src/interact_kept.rs`): what is gone, or a card the author locked or hid since, is dropped alone, and the rest applies. So a kept state never
lifts an author's filter. A relative date keeps its words, not its dates.

Selections, drills, sorts, the focus, bookmarks' visibility and View as end with the visit. A report whose author turned `persistent_filters` off keeps nothing. The state is kept under a key made
of the identity, the file and the model roles (`crates/mcp/src/http/keptviews.rs`), in memory, or in the folder of `--viewer-logins-dir`. `view.kept` tells the page, which offers to reset
([auth](auth.md#what-a-reader-finds-again)). Tests: `interact_kept_tests.rs`, `crates/mcp/tests/http_viewer/kept.rs`.

### Edit interactions

On the Format tab, **Edit interactions** shows, on each visual the selected one can reach, small buttons: Filter, Highlight, None (`crates/ui/src/interactions.rs`). The choices come from the
snapshot (`interactivity` of the visuals, `interactions` of the page, `settings.default_interaction`), which the engine fills from the table the clicks use. The mode and the clicks therefore
cannot disagree.

A click runs `page.interactions` with one rule, one undo step; a click on the default removes the rule. The rule in force is marked by a fill, and one written in the page by an outline too: never
by colour alone. A group is the source for each of its visuals. A reader cannot enter the mode. Tests: `crates/ui/src/tests/interactions_ui_tests.rs`.

## Language of the texts in a visual

BIcraft writes some words of its own inside a report: automatic titles, "Sum of Amount", "(Blank)", "Total", a slicer's words, the reason a visual is empty. They follow the **UI language**, not
the culture of the model. The engine writes them in the snapshot (`ui.strings`, a field's `label`, `auto_title`), from the tables of `crates/engine/src/ui_lang.rs`; who draws translates nothing.

- `view.set_language`, or `--lang`, chooses the language. `report.render` takes one for a single call. A server takes each reader's
  ([order of choice](server-mode.md#the-readers-language)).
- A language without a table gives English, and `fallback` says so.
- Numbers and dates follow the culture of the model. `ui.numbers: "report"` extends this, for a server's readers, to BIcraft's own visuals.
- `view.set_culture` is another thing: it names the fields by the model's own translations (`display_culture`).
- The words that Desktop draws too match what it shows in English and French; the other languages are BIcraft's own translations ([locales](../formats/locales.md)).

The words of the window itself are another catalogue: [translating](translating.md). Tests: `crates/engine/src/ui_lang_tests.rs`, `crates/mcp/tests/http_viewer/language.rs`.

## The look

The interface has one look, in the window and in the browser, and it is written once, in `crates/ui`. It follows DeckCraft, a sibling project under the same licences, whose files are ported with
their origin in the header ([ATTRIBUTION.md](../../ATTRIBUTION.md)). BIcraft has its own accent, amber, its own logo and its own font.

**The report page is not the interface.** The renderer draws it in the report's colours. The tokens stop at its edge, so a page looks the same in the light and the dark window.

### Colour tokens

Every colour of the interface is a field of `Tokens` (`crates/ui/src/theme.rs`), with three sets: `light()`, `dark()` and `high_contrast()`. A widget reads `Tokens::get(ctx)`; it names no colour
of its own. The values are in the code. What each family is for:

| Tokens | For |
|---|---|
| `chrome`, `card`, `canvas`, `field_bg` | the bars of the window; ribbon, panes and dialogs; the ground around the page; fields |
| `text`, `text_dim`, `text_faint` | what is read, the second in rank, hints and counts: the three of them stay readable |
| `disabled` | a greyed control, and nothing else: it is below the contrast of a text |
| `hover`, `pressed`, `selected`, `border`, `separator` | the states of a control and the lines |
| `accent`, `accent_hover`, `accent_pressed`, `accent_text` | amber fills and marks, and the slate text on them |
| `contextual` | a text in the accent's colour: links, contextual tabs |
| `ring`, `focus` | what is selected; where the keyboard is. They are two different marks |
| `err`, `warn`, `ok`, `live` and their soft fills | a state, always with an icon and a word |
| `syn_…` | the colours of DAX |

- Amber is never a text, and never carries white text: slate goes on it (`accent_text`).
- `theme::apply` gives the tokens to egui, once per change of theme. `band` is the fill of a strip across the window, because a see-through fill has nothing under it there.
- The Model view maps its palette to the tokens (`Pal`, `model_view.rs`).
- Colours that are data (a type's badge, a theme's swatch, an icon's fixed inks) are not tokens.

A token added goes in the three sets, and its pair of text and ground in the test that measures them: `tokens_meet_their_contrast`, `high_contrast_tokens_meet_7_to_1`,
`the_focus_ring_meets_4_5_to_1`.

The logo has nine drawings in `assets/logo/`; `crates/ui/build.rs` makes pictures of them, and `crates/ui/src/logo.rs` draws the one chosen in the options. Its colours are the drawing's, not
tokens.

### Fonts and text sizes

| Use | Font |
|---|---|
| text and buttons | 13, regular |
| section headers, the active tab, the primary button | 13, semibold |
| status bar, small buttons | 12 |
| labels of the big buttons, pills | 11 |
| a dialog's first line, an empty state | 18, semibold (`Heading`) |
| DAX, JSON | Hack, 12 (`Monospace`) |

`theme::font(size)` and `theme::bold(size)` give them; `bold` is Selawik **Semibold**.

The font is Selawik, bundled, because its widths are those of Segoe UI, the font of Power BI, and because the pages use it too (`crates/ui/src/fonts.rs`). After it come the bundled Noto faces, for
symbols, Greek, Cyrillic and mathematics. **No system font is read for a character these faces have**, so the window, the browser and the tests draw the same pixels; `pages::font_book` does the
same for the report pages. `bicraft-cli render`, by contrast, uses the fonts of the computer. Characters that no bundled face has: [see above](#characters-the-bundled-faces-lack). Arrows and
chevrons are painted (`widgets::chevron`), never typed. The subsets of the bundled faces are made by `cargo xtask font-subset`; their origin is in `crates/ui/fonts/SOURCE.txt`.

### Spacing, radii and shadows

Sizes are in points. The main ones are constants, and a new part takes them rather than its own:

| Part | Size | Where |
|---|---|---|
| title row, status bar | 38, 28 | `TITLE_H`, `STATUS_H` (`app.rs`) |
| document tabs, page tabs | 30, 32 | `DOC_TABS_H`, `page_tabs::TABS_H` |
| ribbon | 66 for the buttons, 88 for the card | `RIBBON_H`, `RIBBON_CARD_H` (`widgets.rs`) |
| view rail, rail of closed panes | 44, 30 | `RAIL_W` (`view_rail.rs`), `STRIP_W` (`panes.rs`) |
| a pane | 180 to 520 | `PANE_WIDTHS` (`prefs.rs`) |
| a row of a list, an indent | 22, 14 | `ROW_H`, `INDENT` (`panes.rs`) |
| a touch target on a phone | 44 | `THUMB` (`phone.rs`) |

Controls are 22 high, 6 apart across and 4 down (`theme::apply`). Corners: 4 for a button, 5 for egui's widgets, 8 for a menu, 10 for a card or a window. Windows and menus have a soft shadow, and
none in high contrast.

### The window's layout

From top to bottom: the title row, the document tabs, the ribbon's tabs and card, the formula bar when it has something to edit, then the view rail, the canvas and the panes, and the status bar.
It is the same in both shells.

- **The ribbon** shows the commands of the engine's registry. Which button is big, small or in a menu is a table, `ribbon_layout.rs`. In a narrow window, groups become menus from the last one,
  then the card scrolls sideways (`the_ribbon_fits_the_usual_windows`). A tab that belongs to a selection is in `contextual`, and Format comes before Visual.
- **The view rail** (`view_rail.rs`) has a button per view: Report, Data, Model, DAX query, TMDL. The one shown has a fill and a bar, a shape as well as a colour.
- **The panes** are at the right. A closed one leaves an icon on a single rail (`RAIL`). The page always keeps a share of the width (`PAGE_SHARE`): when the panes ask for more, the one asked for
  longest ago waits on the rail (`panes::fit`). The Filters pane starts closed in a window under `FILTERS_FROM_WIDTH`. In a reading view under `BESIDE_FROM_WIDTH`, a pane goes over the page.
- **The status bar** says the page, short messages, and what goes on. A message leaves by itself, and a screen reader is told of it.
- **The File view** (`backstage.rs`) is a page, not a menu, and holds the start screen.

What a phone shows instead: [on a phone](#on-a-phone). Tests: `ribbon_tests.rs`, `pane_room_ui_tests.rs`, `view_rail_ui_tests.rs` (`crates/ui/src/tests/`).

### Icons

Icons are drawn in code, on a grid of 24 by 24, by `crates/ui/src/icons.rs`: lines in the colour of the text, with one or two fixed inks. A greyed one is all in ink at 35 %. `icons::paint` is the
one way to draw them, and does nothing on a rectangle that makes no sense.

- An icon has a stable name in kebab case, which the command registry uses. **Every name used there must have a drawing.**
- The pictures of the visual types follow the same rules (`paint_visual_type`). Those of BIcraft's visuals are in `crates/visuals/src/icons.rs`, because the engine puts them in the packages too.
- A drawing is original. Nothing is traced from a product's icons, Microsoft's or another's.

Tests: `names_round_trip_and_are_unique`, `every_icon_paints_at_any_size`; `icon_gallery_ui_tests.rs`.

### Widgets and dialogs

Take a widget of `crates/ui/src/widgets.rs` before writing one: `big_button`, `small_button`, `icon_toggle`, `switch`, `section`, `pill`, `card`, `error_bar`, `choice` (a list that cuts a long
name instead of growing).

- **A dialog** has its body in `dialog_body`, which scrolls in a low window, and its buttons in `dialog_footer`: the primary one, then Cancel, at the right. Enter accepts, Escape cancels. Its
  width is `dialog_width`, never a fixed one.
- **A greyed control says why.** Use `Why` (`why`, `why_disabled`, `why_state`): the reason goes in the tooltip and in the accessibility tree. The tests fail on a frame with one that does not
  (`tests/greyed.rs`).
- **A list or a menu in a low window** scrolls: `menu_body`, `pane_foot`, `strip`, `page_keys`.
- **Two buttons of one name** say what they act on: `about`, or the group of `part`.
- Every control has a name in the accessibility tree ([screen readers](#what-a-screen-reader-is-told)).

### Light, dark and high contrast themes

Light is the default, whatever the system says. The title row changes it, and the choice is kept in the preferences (`theme`, `crates/ui/src/prefs.rs`). A damaged or unknown value gives light.

High contrast is the exception that follows the system. At the start, it is on when the system asks for it and no theme was chosen. While the app runs, a change of the system turns it on, and
turns back to the theme the person had (`system_contrast_changed`, `apps/bicraft-desktop/src/contrast.rs`; [the window](#high-contrast-asked-by-the-system)). It is white on black, with every text
at 7:1 or more.

**Report pages in high contrast** are a separate switch: View › High-contrast colours. The renderer draws the page with its own palette (`high_contrast_palette`, `crates/render/src/lib.rs`;
[render.md](render.md)), and the file does not change. It is also an option of `report.render` and of the PDF. Tests: `themes_ui_tests.rs`, `high_contrast_reaches_the_pdf`.

### What a change of the UI must respect

1. A panel reads the snapshot and acts by a command. What it needs and does not find is a new field of the snapshot, not a computation of its own.
2. A colour comes from a token, a size from the type scale or a constant, a text from the catalogue in English and French.
3. Texts have 4.5:1 and controls 3:1 against what is under them, in the three themes. A state is never told by colour alone.
4. It works at 640 by 420, by keyboard, and in the browser as on the desktop.

Three tests look at every surface without being told about it, so a new command, page or menu is covered from its first day:

| Test (`crates/ui/src/tests/`) | Fails on |
|---|---|
| `every_surface_ui_tests.rs` | a text cut or drawn over another, a control outside its window, a poor contrast, a control without a name, a dialog Escape does not close, a body no key scrolls |
| `contrast_ui_tests.rs` | a contrast on screen under the limits, in the three themes |
| `dialog_footer_ui_tests.rs` | a dialog without the common footer |

A dialog that no command opens is added to `dialogs()` in the last one. What is known and accepted is in `KNOWN`, with its reason. `BICRAFT_SURFACES=NAME` with `BICRAFT_SURFACES_DIR=DIR` draws the
surfaces of that name. `the_desktop_and_the_browser_draw_the_same_frames` and its neighbours compare the two shells. Screenshots: `BICRAFT_DESKTOP_SHOTS=DIR` with the feature `gpu-tests` of
`bicraft-desktop`. They are kept out of the repository. When these run: [checks.md](checks.md).

## The older HTML page

Before the browser app, the viewer was one hand-written page, `crates/view/src/page.html`. **It goes in 0.17.0**: write nothing new for it, and fix there only what would mislead a reader.

**When it is served.** `bicraft-cli view --ui html`, or `?ui=html` in the address, also on a server. A build without the browser app serves it and says so (`Ui` in `view_cmd.rs`). In a browser
that cannot run the app, `boot.js` links to it.

**How it draws.** With its own JavaScript, from the same snapshot, and with the same `view.interact` actions as the app. A browser cannot do some things, so the engine or the server does them:

- `mark_texts` (`crates/render/src/data.rs`) writes the order of the texts (`data.columns[].order`, `slicer.missing`), the digits of long whole numbers (`data.wholes`), and spells the selected
  values as the rows do, because the page finds them by equality. `model.date_names` gives the names of days and months.
- BIcraft's visuals, the maps and the Gantt chart come as pictures: `add_drawings` (`crates/engine/src/view_drawings.rs`) puts in each visual a `drawing`, with its image and its hit map
  (`Hit::to_json`, `plots_json`). Test: `the_viewer_gets_a_drawing_and_hits_for_each_bicraft_visual`. On a server the page asks for them (`/api/state?drawn=1`, which the app does not send), and each view is served its own pictures alone. Test: `a_workspaces_html_page_has_the_pictures_of_its_maps`.
- `GET /api/drawn/<page>` gives a page drawn by the renderer: for a report-page tooltip, and for a visual read from right to left, of which the page cuts its part (`rtlDrawing`).
- `GET /api/contrast/<page>` gives the page in high contrast, on `view` and on `serve`. The page follows the system until the reader presses its button.

Both routes are in `crates/view/src/contrast.rs`. They take the scroll positions in `s`, read as hostile input by `scroll_of`, and their pictures are served as images, on a server to the view that
asked only.

**Its safety.** The routes and the tokens are those of the server above. Texts of the report reach the page as text nodes only; a colour, a font, a number or a link is checked before use.

**Its tests.** `slicer_and_data_point_clicks_match_the_viewer` compares its clicks with the app's (`apps/bicraft-desktop/src/tests.rs`). The others are in `crates/view/tests/page.rs`, and in
`server.rs` `pages_are_drawn_in_high_contrast` and `drawn_pages_scroll_from_the_readers_positions`; on a server, `a_views_page_is_drawn_in_high_contrast` and
`a_views_tooltip_page_is_drawn_in_its_own_colours` (`crates/mcp/tests/http_viewer.rs`).

**What to remove with it**: the file and its tests, `--ui`, `Ui` and `ViewOptions::html`, `server_page`, `view_drawings.rs`, `contrast.rs` with its two routes (but not `picture`, which draws the
thumbnails of a server's list of reports), `mark_texts`, `Hit::to_json`, `plots_json` and `date_names`, after a search for another reader of each.

The story and the measures: [the window](../history/desktop.md), [the browser app](../history/webui.md), [the snapshot and the viewer](../history/view-snapshot.md), [the look](../history/design.md).
