# The interface

This page is for people who change the window. How a user finds things in it is in [the app](../desktop.md); how it runs on a phone or in a browser, for its user, is in [the browser
app](../browser.md). Pages are drawn by `bicraft-render` ([render.md](render.md)); questions are answered by the engine ([engine.md](engine.md)).
How the app is built for a browser and behaves on a phone: [browser-app.md](browser-app.md). What it reads of a report, and the server that hands it over: [viewer.md](viewer.md).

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

## The desktop window

### File dialogs

Every native dialog is asynchronous (`apps/bicraft-desktop/src/dialogs.rs`): it is started, looked at on each frame, and its answer goes into a `shell::Slot`. The code that asked takes the answer
on a later frame, under its own key (`crates/ui/src/dialogs.rs`).

**Never open a blocking dialog.** Its modal loop runs inside winit's event handler, and on macOS winit then aborts the app. One dialog at a time; a cancelled one changes nothing.
`apps/bicraft-desktop/tests/macos_dialog.rs` guards this on a Mac.

### Files a refresh reads

A report opened from disk may read no file of the computer until the person agrees. **Refresh** then opens **Allow access to files** (`file_access.rs`), which proposes the folder that holds the
files the queries name, never a whole disk, and runs `model.refresh` with `data_root`. When the refresh also reaches a database or the web that nobody allowed, one question holds both, **Data of this
project** (`data_age.rs`). The permission ends when the report is closed. The Power Query editor and the Data view ask the same way.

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

## The control channel

An agent, a script or a test can drive the running window and look at it. **Each request runs the code a click runs** (`crates/ui/src/control.rs`), on the window's thread, between frames. Never
drive BIcraft with the system's synthetic mouse and keys.

```text needs-app
bicraft Sales.pbip --control 0            # a free port of 127.0.0.1
bicraft-cli ui command measure.add '{"table": "Sales", "name": "Margin", "expression": "[Total] - [Cost]"}'
bicraft-cli ui ui.screenshot --out window.png
```

The methods are listed in `control::METHODS`: read the state (`ui.inspect`, `ui.commands`), run a command as its button does (`command`), open a file (`app.open`), switch what a click switches
(`ui.set`: tab, theme, logo, view, page, visual, model object, ribbon tab, pane's tab, turning pages), the palette and the forms, `ui.close` (a window with no word of its own is `dialog`, closed as by Escape), `ui.wait` until nothing is pending, `ui.screenshot`.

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

What a phone shows instead: [on a phone](browser-app.md#on-a-phone). Tests: `ribbon_tests.rs`, `pane_room_ui_tests.rs`, `view_rail_ui_tests.rs` (`crates/ui/src/tests/`).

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
