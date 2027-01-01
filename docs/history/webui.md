# One UI for the desktop and the browser (`crates/ui`, `apps/bicraft-web`)

Decision of 2026-10-29: the web viewer and the desktop app must not differ. There is **one UI**:
the egui app of [`crates/ui`](../../crates/ui) (`bicraft_ui::App`). It runs natively in
[`bicraft`](desktop.md), and compiled to WebAssembly in the browser, served by
`bicraft-cli view` and `bicraft-cli serve`. Since 2026-12-23 it is the viewer those two open. The
HTML viewer it replaced (`crates/view/src/page.html`) is still there with `--ui html`, and
will be removed in a later version.

This page covers the toolchain, the two shells, serving, and the parity checklist.
The look (tokens, fonts, chrome, icons, widgets, light and dark) is specified in [design.md](design.md).

## Architecture: one UI crate, two shells

```text
                 crates/ui: bicraft_ui::App (egui) ── pages: bicraft-render (tiny-skia) + hit map
                  │  logic(ctx) / ui(ui) · fonts · Report / Model / Validation · i18n · prefs
                  │  Shell { caps, start_source, pick_file, prefs, set_title, server_token }
                  │  Worker ── source::Request / source::Update ──┐
   ┌──────────────┴─────────────┐                     ┌───────────┴───────────────┐
   │ native shell               │                     │ browser shell             │
   │ apps/bicraft-desktop       │                     │ apps/bicraft-web          │
   │  Caps::DESKTOP             │                     │  Caps::BROWSER            │
   │  eframe::run_native, wgpu  │                     │  eframe::WebRunner, wgpu  │
   │  source::spawn threads:    │                     │  (WebGPU, else WebGL2)    │
   │   local::run  (engine)     │                     │  Running::Driven source   │
   │   remote::run (ureq)       │                     │   fetch + EventSource     │
   │  rfd dialog, desktop.json  │                     │  document.title           │
   └────────────────────────────┘                     └───────────────────────────┘
                                                        same-origin viewer API
```

- **`crates/ui` (`bicraft-ui`, layer L6)**: `app.rs` (the window), `pages.rs`, `model_view.rs`,
  `diagram.rs`, `i18n.rs`, `fonts.rs`, `prefs.rs` (the values; the store is the shell's),
  `shell.rs`, `source.rs`, `remote.rs` (the pure half of the server client: URLs, `classify`,
  `message`, `asset_ids`, `Failure`). No engine, file, socket or thread of its own: it builds for
  wasm32. Its tests may use the engine to build snapshots (`cargo xtask layers` allows the engine
  as its dev-dependency only).
- The app, its rendering (`bicraft-render` at the canvas size and DPI), its hit map and every
  `view.interact` action are the same code in both shells. The browser draws the page with the
  same renderer as `bicraft-cli render` and the desktop, so a page looks the same everywhere.
- **The shell** (`bicraft_ui::shell::Shell`) is all a front end supplies: its capabilities
  (`Caps`: open files, connect to a server, quit; open-in-Desktop and download for phase 2), how
  a data source starts, the Open dialog, where preferences are kept, how the title is set, and
  the token Connect to server starts with. The app hides what a shell cannot do: in the browser
  the File view has no Connect, servers or Quit (dropped
  files are ignored; Ctrl+O opens the File view's Open), since the file and the server are the page's.
- **Data sources.** Natively, `source::spawn` runs `local::run` (an engine session) or
  `remote::run` (the blocking HTTPS client) on a thread. In the browser there are no threads and
  no blocking sockets: the shell's sources are *driven* (`Running::Driven`): each request goes to
  the driver as the window sends it, and it answers through the same `Link`, as futures on the
  page's event loop. The page renderer falls back to the window's thread when it cannot start one
  (the browser), with the bundled fonts.
- **Title.** Both shells show the same title, `● file` (`●` with unsaved edits, `· rev N` with the developer option;
  the origin's name until the first snapshot): the window title natively, `document.title` in the
  browser.
- **Fonts.** The same in both shells, installed by the app on its first frame
  (`crates/ui/src/fonts.rs`): the four Selawik faces `bicraft-render` bundles (SIL OFL 1.1,
  metric-compatible with Segoe UI, the viewer's font; one copy in the binary, shared with the
  renderer) as egui's proportional family and as `semibold`, `bold` and `light` families;
  headings and card headers are semibold. Hack (egui's monospace face) draws DAX, badges and
  format strings, as the viewer's `ui-monospace`. The symbols Selawik lacks (`✓ ✕ ⚠ ● ▶`) come from a
  bundled subset of Noto Sans Symbols 2, then from the renderer's Noto subsets; then, on the desktop, from the faces egui
  embeds (listed in `THIRD_PARTY_CRATES.md`), of which the browser holds Hack only. A test reads the faces' cmaps and
  checks that every non-ASCII character in the UI's strings has a glyph. Characters no bundled face has come from
  the computer's fonts, or the server's in the browser.
- **`apps/bicraft-web`**: `protocol.rs` (pure, tested natively: the page's configuration, URLs
  relative to the page, reading answers, refetch coalescing, back-off) and `web.rs` (wasm32
  only: the eframe web runner, the browser shell, `fetch`, `EventSource`, `document.title`).
  `cargo xtask webui check` (part of `cargo xtask ci`) builds it, and so `bicraft-ui`, for wasm32.

## The browser data source

The app page (`/app/` on `bicraft-cli view`, `/w/<id>/view/app/` on `bicraft-cli serve`) carries the
same `<meta>` slots as the HTML page: `bicraft-interact-token`, `bicraft-open-token`
(`bicraft-cli view` only), `bicraft-view-id` (`bicraft-cli serve` only). The API root is the page's
path without its last `app/` segment:

```text
GET  {root}api/state[?v=VIEW]          the snapshot (on each change; once per burst of events)
GET  {root}api/asset/ID[?v=VIEW]       its images (kept across snapshots by id)
GET  {root}api/reports?v=VIEW          the reports a reader may open, on a phone (server-mode.md)
GET  {root}api/font/LANGS/CHARS[?v=VIEW]  fonts for characters the bundled faces lack (below)
GET  {root}api/events[?v=VIEW]         EventSource: `event: snapshot`; an inline snapshot
                                       (bicraft-cli view, up to 1 MiB) is used without a fetch
POST {root}api/interact[?v=VIEW]       view.interact, X-Bicraft-Token from the page
GET  {root}api/first?v=VIEW&w=&h=&d=   on a phone: its first page drawn, the snapshot, its images (below)
```

- **Credentials** are the browser's own: the viewer's login cookie or the auth proxy's session
  (OIDC through oauth2-proxy, [auth.md](auth.md)), sent with same-origin requests. No bearer
  token is handled by the app; the interaction token stays in the page's `<meta>` and in memory,
  as with the HTML page. `POST …/api/session` (bearer only) is for native clients and is not used
  here: the page load mints the view, with the same checks as the HTML page.
- **Browser storage** (decision of 2026-11-04): the app keeps **UI preferences only** in
  `localStorage`, as page.html keeps its tab and display mode: the theme, the logo's style, the ribbon collapsed or not, the remembered tab, the palette's recent commands (ids
  only), the Report view's panes open or collapsed and their widths, the language chosen. Never a token, a disk path, a server URL,
  report data or anything from the snapshot; nothing in `sessionStorage` or IndexedDB. The store
  is the web shell's `PrefsStore`; every access is wrapped, so storage that is blocked, absent or
  full, or a damaged value, gives the defaults and the app keeps working ([design.md](design.md) §8).
- **Errors** use the desktop's wording (`remote::Failure`): 401, 403 with the server's reason,
  a 404 on the view ("the server forgot this view (a restart?): reload the page"), network
  errors. The event stream reconnects after 0.5 s doubling to 15 s (as the HTML page) and the
  snapshot is fetched again on reconnection.
- **Role**: on a server, the snapshot's `view.role` (`reader` or `editor`) is shown in the status
  bar, as the desktop shows the role of `POST …/api/session`.

## Serving

| Route | `bicraft-cli view` | `bicraft-cli serve` |
|---|---|---|
| app page | `/app/` (`/app` → 308) | `/w/<id>/view/app/` (new private view, as `…/view/`) |
| files | `/app/boot.js`, `/app/bicraft_web.js`, `/app/bicraft_web_bg.wasm` | same under `/w/<id>/view/app/` |
| the viewer's address | `/`: 303 to `/app/` | `/w/<id>/view/`: 303 to `/w/<id>/view/app/`, once the caller is known |
| the HTML page | `/?ui=html`; `/` with `--ui html` | `/w/<id>/view/?ui=html`; `/w/<id>/view/` with `--ui html` |
| embed page | none | `/w/<id>/view/embed/`, with `--embed-origin` or `--embed-secret-file` only: the app with no credentials of its own, framed by the allowed origins (docs/dev/embedding.md) |

- `bicraft-cli view FILE`, `mcp --view` and `serve` print (and with `--open` open) the app's URL.
  `--ui html` prints and serves the HTML page instead and says on stderr that it will be removed
  (in 0.17.0). A build without the app serves the HTML page and says why; `--ui egui` there is an error.
  The embed page has always been the app, and its address does not change.
- **A browser that cannot run the app** (no WebAssembly, or neither WebGL 2 nor WebGPU) gets one
  sentence and the link to the HTML page, `?ui=html` (`crates/view/src/webui/boot.js`, in the app's
  seven languages); so does one where the app finds no way to draw when it starts. An embedded report has the
  sentence without the link: the HTML page asks for a sign-in.
- **Same checks as the HTML page**: `Host` (DNS rebinding), authentication, the workspace ACL,
  GET only; interactions keep the token, `Origin` and `Sec-Fetch-Site` checks.
- **Headers.** The page: `Cache-Control: no-store` and its own CSP
  (`bicraft_view::webui::APP_CONTENT_SECURITY_POLICY`: `script-src 'self' 'wasm-unsafe-eval'`, no
  inline script, `connect-src 'self'`, `frame-src blob:` for the PDF Print prints, `frame-ancestors 'none'`). The files: gzip-compressed when
  the client accepts it (stored compressed in the binary, inflated for clients that do not),
  `ETag` + `Cache-Control: no-cache` (a reload costs a 304; at an address with `?h=` the file is kept for good), `Cross-Origin-Resource-Policy:
  same-origin`, `nosniff`.
- **Reading views** (G162, docs/dev/embedding.md). The app's query picks the report-only view:
  `?embed=1` (implied on the embed page), `page=<name or display name>`, `tabs=0` to hide the page
  tabs; `play=20s` turns the pages by themselves ([server-mode.md](server-mode.md#a-report-on-a-wall-screen-2026-12-30)). Readers, and every caller of a `--read-only` server, get the viewer (the report, its page
  tabs and a toolbar of the reader's tools); an editor switches with View › Reading view and
  View › Report only. Both are view state of the window (`crates/ui/src/reading.rs`), not engine
  commands.

### The first page on a phone (2026-12-31)

A phone held upright shows the page a served report opens on about a second after the tap, while the app is still
on its way (G1309). `GET {root}api/first?v=VIEW&w=…&h=…&d=…` (`crates/view/src/first.rs`): the room the page has in
the window, in CSS pixels, and the density of the screen. `alone=1`: a window that shows the report alone;
`page=`: the page the address names.

- **What comes**, in blocks, each its length on four bytes then its bytes: what the page needs in JSON (names, heights,
  the visuals in words), the picture of what is in sight, the picture of two screens more, the snapshot (what
  `api/state` answers), and its images when they take 2 MB at most together. `boot.js` shows each as it comes;
  the app takes the snapshot and the images from there and asks for neither.
- **Whose.** The picture is drawn from the bytes of the snapshot the same answer carries: the reader's own view, roles,
  slicers, filters and language. Another reader's view answers 404, as everywhere. It is drawn at each request, kept nowhere
  on the server, `Cache-Control: no-store`. A frame's token opens its view first (`api/session`), once: the app takes that view.
- **Where.** The page is laid out by `bicraft_render::phone_page` and `recompose`, which the app calls too, so the two are the
  same page at the same places, with the room of the pills. A window that is not a reader's phone (600 points or
  wider, an editor's, high contrast, pages that turn by themselves, a page of the address that is not the one the report
  opens on) has the snapshot alone, or asks as before.
- **Until the app is there** the bar says "Loading…"; the picture scrolls, and a touch on it is marked. Then the page is put where the
  picture was scrolled, the last touch is given to it, and the picture goes once the page under it is as sharp
  (2.5 s at most, or at the next touch): `apps/bicraft-web/src/first.rs`. A screen reader has the visuals in words from the picture on.
- **The app's own files.** The page's head asks for the module and its glue at once (`preload`), at addresses that name
  their contents (`?h=`): these are kept for good (`private, immutable`), an address without it is revalidated as before.
  Over HTTPS (and on this computer) a browser takes them by Brotli, 5.57 MB instead of 7.96 by gzip; `cargo xtask webui` writes both.
  `api/state` is compressed too, and the images it names are asked all at once.

Measured on 2026-12-31 on Linux, 4 cores: headless Chromium, 390 x 844 at density 3, its processor slowed four times, 9 Mb/s and
165 ms for each request, WebGL in software; medians of five, from the address opened. "Read": the page is on screen. "Answers": a touch made
then sends its action.

| Report | Visit | Read, before | Read, now | Answers, before | Answers, now |
|---|---|--:|--:|--:|--:|
| Retail (a small one) | first | 18.6 s | 0.94 s | 19.7 s | 8.1 s |
| | second | 10.5 s | 0.64 s | 11.7 s | 2.9 s |
| Inspiration | first | 19.9 s | 1.0 s | 21.0 s | 8.4 s |
| | second | 11.9 s | 0.76 s | 12.8 s | 3.3 s |
| 40 visuals on the page | first | 18.9 s | 0.79 s | 20.2 s | 8.0 s |
| | second | 11.2 s | 0.62 s | 12.3 s | 2.8 s |

With the processor as it is, the first visit was read after 15.8 to 17.4 s and is after 0.8 to 1.0 s; a touch is answered after 6.8 to 7.4 s instead of 16.4 to 18.2.

Where the time of a first visit went, the report of 40 visuals, processor not slowed: the page and its two scripts, one after the other, 0.7 s; the module
7.4 s; the snapshot, 1.2 MB as it was, 1.3 s; its images, nineteen asked one after the other, 5.5 s; the start of the app, its fonts and the first frame,
0.7 s (about 2 s slowed four times). Compiling is not in it: the browser compiles while it downloads, and keeps the compiled module for the second visit (0.1 s, 0.3 slowed).
What is left before a touch is answered is the download of the module.

### The page of `bicraft-cli view`

The page follows a file, or an agent's session (`mcp --view`); its server runs no engine command. So
it opens as the viewer (`Shell::no_commands`): the report, a Report and a Model button, the reader's
tools and exports, and no editing control. A command an agent or a palette asks for is refused with
the reason. With `--control` the whole app shows, as before: an agent asks for its views and forms.

- **Open in Power BI Desktop**, in the title row: the viewer opens the session's saved file on its
  own computer (`POST api/open-in-desktop` with the token of the launch, read from the page's
  `bicraft-open-token` slot; `--no-open-button` leaves it empty and the button out). On a server the
  title row has **Download** instead: the saved file, by the file route. Both say when the session
  has changes that file does not hold, and are greyed with the server's reason when there is none.
- **What another caller changed** (`crates/ui/src/flash.rs`): the visuals of the page and the tables
  of the Model view get an outline that fades in 2.4 s. The window's own edits get none. The status
  bar's last command has its time in its tooltip, and its error.
- **`--read-only`** (`Shell::view_only`, no interaction token): nothing on the page takes a click.
  The reader turns the pages in the window alone, and **Follow active page**
  (`crates/ui/src/follow.rs`) shows the session's page again and keeps to it.
- **How far a long command is** (2026-12-31, G50): a command the reader may stop (a refresh, a save, an export) is asked with a `progressToken`, and its answer read as an event stream: the status bar says which
  table loads and how many rows were read, which is written, the pages drawn, in the reader's language ([mcp.md](mcp.md#cancelling-ping-and-progress); `bicraft_ui::remote::doing`). A server of before answers as it did.
- **Offline**: the status bar counts down to the next try, and the snapshot is read again as soon as
  the server answers. A server whose snapshot has a newer format is said in the title row.
- **Under 860 points of width** a pane opens over the page, one at a time (`crates/ui/src/panes.rs`,
  in every shell).

**The last state.** `bicraft-cli view` keeps what the report last showed as the desktop app does, in the same folder, so either opens on what the other left
([desktop.md](desktop.md#the-last-state-of-a-report-2026-12-27-g936)): the page gets it in the first snapshot, before the file's data is read. The browser itself stores
nothing of it. `bicraft-cli serve` keeps no values: only the reader's page, slicers and filters, as before. `mcp --view` shows an agent's session, which keeps nothing.
There a reader's click still waits for the snapshot being computed (a second at most, or one visual); only the desktop app stops it. Ctrl+C ends `bicraft-cli view`
after keeping what was last shown, a second at most (exit code 130).

## Screen readers

The canvas is one picture to the browser, and eframe 0.38 drops the accessibility tree egui builds
on the web, so a screen reader found only eframe's hidden text input. In the reading views (the
viewer and the embed page) the app therefore keeps the report **in words** beside the canvas, in a
visually hidden part of the page (`#bicraft_words` in `crates/view/src/webui/app.html`):

- a heading naming the page shown, then for each visual, in the order the keyboard visits them, a
  heading with its title and type, its alt text, a text box's text, and its values as a table whose
  columns and cells read as the visual draws them (50 rows at a time, the caption says which and of how many), then
  the totals it draws, in the table's foot: a table's total row, a matrix's subtotals of the rows given and its grand total,
  or "Not computed" (G1206, 2026-12-31);
- the page tabs, when the view shows them, as buttons, and the items of a list, dropdown or tile
  slicer as check boxes (radio buttons when only one can be picked), in place of its values; using
  one does what a click on the drawing does. They are not in the Tab order, which goes through the
  canvas: a screen reader reaches them where it reads. The focus stays on the control used when the
  words are written again, so its new state is read, or goes to its visual's heading when it is gone;
- the same way, for each visual: its data points as toggle buttons that say what their tooltip says
  (one adds the point to the selection or takes it off; a row of a table is one point, whatever its columns); its levels (drill up, down on the one point
  selected, next level, expand) and the pages it drills through to; for a slicer that takes a range,
  dates, a relative date or a text, its boxes with **Apply** and **Clear**. Rows, items and data points
  come 50 at a time, with **Next** and **Previous**: a table's rows and a slicer's items go on to
  their last, those past the snapshot's read as when the visual is scrolled there; a chart's rows to
  the last the snapshot holds, its data points to the last the drawing shows;
- on a phone, when its home is shown, the reports of the server in place of the page: each a heading with when its data was
  read, and the controls that open it and pin it;
- a polite live region with the name of a page just shown, or the window's message: an error, or that the access has ended, when
  nothing of the report stays in the page;
- an assertive live region (`#bicraft_words_focus`) with what the keyboard reached, in the full app too (below);
- the page's name as the label of the text input that holds the keyboard focus.

`crates/ui/src/outline.rs` makes it from the snapshot the page is drawn from, so it holds what the
reader's model roles let them see and nothing more, and `apps/bicraft-web` writes it in the page as
text, never as HTML, each time the snapshot, the page or the message changes.

**What the focus is on**, in the full app and in the reading views: `crates/ui/src/spoken.rs` reads the
accessibility tree egui builds for each frame and says the control the keyboard reached (its name,
kind, state, value and place, and the dialog when the focus enters one), the state a key changed
there, and the live regions whose text changed, each once. The page writes it in its assertive
region. The tree is built only while the keyboard moves the focus or the window is read in words (next
paragraph): with the pointer, a frame costs what it did.

**The full app's panes in words** (2026-12-23, G84). `crates/ui/src/window_words.rs` makes from the same tree
a copy of the window that a reader's own keys walk, in `#bicraft_words_window`:

- a heading for each section, in the order Ctrl+F6 visits them, then what it shows: texts, lists (the
  items of a tree or a list), buttons, check boxes, radio buttons and links with their state; a list, a
  slider or a text box is a button that says its kind and its value. A visual is a heading of its own,
  whose button gives it the keyboard; the values of the one selected are a table;
- an open dialog stands alone, under its title; an open menu comes first;
- a control used there does what a click on the drawn one does; a text box, a slider or a visual
  takes the keyboard, which goes back to the canvas, as it does when a dialog opens over the control used;
- it is not built for a window used with the pointer, which has one button in its place, *Show the window's
  panes and controls to the screen reader*. That button or the keyboard's first move (Tab, an arrow, Ctrl+F6)
  brings the copy; a press of the pointer takes it away unless the button asked for it;
- it is in no live region and out of the Tab order, so nothing of it is said by itself; a control used there
  says its new state itself, and the assertive region does not repeat it. Elements that did not change stay in the
  page, so the reader keeps its place.

At most 4,000 elements are listed, and the copy says when there are more. The reading views have the report in words
instead, not the viewer's own panes. In the reading views too, Ctrl+Right enters
a focused visual's data points or a slicer's items (`reading::keys`). A what-if
parameter's slider is a box for its value, each row of a matrix has a button that expands or collapses it, and
the points a chart has scrolled out of view have one that goes further and one that goes back. Left: a visual in focus mode is described as the page has it. Tested on the
outline (`the_outline_says_what_the_page_draws`, `the_outlines_controls_operate_the_report`,
`tests/outline_ui_tests.rs`) and on the
tree (`tests/spoken_ui_tests.rs`, `tests/window_words_ui_tests.rs`), and in Chromium, Firefox and WebKit with real key presses
(`apps/bicraft-cli/tests/browser_control.rs`, [ci.md](ci.md#the-browser-tests)); not tried with a screen reader, unlike the desktop app (G84).


**The HTML page** (`--ui html`, 2026-12-24, G604). Each visual is a group named by its title and type, in the
reading order, described by its author's alt text or by what its values say; a chart, a table and a matrix
hold their first 100 rows as an HTML table that is read, not seen (`tellVisual` in
`crates/view/src/page.html`, the twin of `crates/render/src/told.rs`, in French or English as the browser). The page shown is
its first heading, the visuals' titles the next ones. axe-core finds no violation on the report's pages, the
Model and the Validation tabs (Chromium, synthetic reports); before, six rules failed. Not tried with a
screen reader.

## Building and embedding

Rust tools only (no npm, no Node):

```text
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.129 --locked --root <TOOLS>   # the version in Cargo.lock
set BICRAFT_WEBUI_TOOLS=<TOOLS>                                             # or put it on PATH
cargo xtask webui [--out DIR] [--wasm-opt]
set BICRAFT_WEBUI_DIR=<DIR>          # printed by the command: <target>/webui by default
cargo build --release -p bicraft-cli
```

- `cargo xtask webui` builds `bicraft-web` for wasm32 with the `webui` profile (release, fat
  LTO), runs wasm-bindgen (`--target web`), optionally `wasm-opt -Oz` ([below](#wasm-opt)),
  and prints the sizes against the budget (8 MB gzip).
- The wasm-bindgen CLI must be exactly the version of the `wasm-bindgen` crate in Cargo.lock
  (`apps/bicraft-web/Cargo.toml` pins it with `=`); xtask checks it and prints the install line.
  `BICRAFT_WASM_BINDGEN` may name the executable.
- **Embedding: opt-in for development, always for releases.** `crates/view/build.rs` embeds the
  two files when `BICRAFT_WEBUI_DIR` (an absolute path) is set, gzip-compressed with their entity
  tags. Without it, `cargo build` and `cargo xtask ci` need no wasm tools, and the app routes
  answer 404 with "This bicraft was built without the browser app…". `BICRAFT_REQUIRE_WEBUI=1`
  makes a missing bundle a build error. `bicraft-cli build-info` (JSON) says whether a binary embeds
  it (`webui.embedded`).
- **Release binaries always embed it**: `cargo xtask dist` builds the bundle once (or takes
  `--webui DIR`), passes it to the Windows build and to the Linux build, builds with
  `BICRAFT_REQUIRE_WEBUI=1` and refuses a binary whose `build-info` says otherwise; the release
  workflow does the same per target; the container image (`deploy/docker/Dockerfile`) installs
  the wasm32 target and the wasm-bindgen CLI (`ARG WASM_BINDGEN_VERSION`), runs
  `cargo xtask webui`, builds with `BICRAFT_REQUIRE_WEBUI=1`, and checks `bicraft-cli build-info` on
  the binary it ships, prebuilt ones included. `cargo xtask deploy check` fails when the Dockerfile
  lacks any of these or pins another wasm-bindgen than Cargo.lock, and
  `cargo xtask deploy check --binary PATH` fails on a binary without the app.
- **MSRV.** egui/eframe 0.38 needs Rust 1.95, which is the workspace's `rust-version` since
  2026-11-24 (`bicraft-ui`, `bicraft-desktop` and `bicraft-web` inherit it); the CI MSRV job
  builds and tests the whole workspace on it.
- **CI.** `cargo xtask ci` runs `cargo xtask webui check` (a wasm32 `cargo check` of the app,
  skipped with a note when the target is not installed). The bundle itself (wasm-bindgen CLI) is
  built by `cargo xtask webui`, not by CI.

## Size

Measured on Windows, 2026-10-29, `cargo xtask webui` (profile `webui`, no wasm-opt):

| File | Size | gzip (served) |
|---|---|---|
| `bicraft_web_bg.wasm` | 10.77 MB | 3.93 MB |
| `bicraft_web.js` | 0.15 MB | 0.02 MB |
| total | 10.93 MB | 3.95 MB (budget 8 MB) |

On 2026-12-22, with seven interface languages: 28.46 MB, 9.60 MB in gzip, over the budget (v0.11.1:
9.26 MB). Since G259 (2026-12-23, without `wasm-opt`): 20.87 MB, 7.17 MB in gzip.
With the app as the viewer (2026-12-23): 21.19 MB, 7.30 MB in gzip.
Measured on Linux the same day, without `wasm-opt`: 21.45 MB, 7.33 MB in gzip; with the maps' detailed layers
loaded when a map needs them (G92): 21.27 MB, 7.16 MB. Later that day 21.61 MB, 7.29 MB; with the faces for
Calibri loaded when a text needs them: 20.79 MB, 6.96 MB.

A browser downloads it once; later loads revalidate (304).

**2026-12-31**, on Linux, without `wasm-opt`: 23.54 MB, 8.17 MB in gzip, over the budget; now 22.77 MB, 7.72 MB. Nothing was taken out of the app:

- With the home of a phone (G1311), the same day: 23.03 MB, 7.82 MB in gzip.
- `cargo xtask webui` compresses each file with `zopfli` (5 rounds, a minute at most for the module), into the folder's `gz/`, which `crates/view/build.rs` embeds after checking that it gives the file back: a gzip as any other, 7.90 MB
  instead of 8.17. The parts loaded when used gain 0 to 5 %. A folder without `gz/` is compressed as before.
- `naga`, `wgpu`, `wgpu-core` and `wgpu-hal`, which speak to the graphics card, are compiled for size: 0.18 MB less.

What weighs the most then, each part compressed alone, in the 23.36 MB of before: the code 6.73 MB (`bicraft-ui` 1.7 MB, `bicraft-render` 1.2, the standard library 1.0, `egui`, `epaint` and `eframe` 0.65, `naga` and `wgpu` 0.6,
the shaping of text 0.35, by the names of a build that keeps them), its data 1.37 MB (fonts, French, the theme schema, the outlines of countries, the program's own texts).

### wasm-opt

Not part of the build: tried on 2026-12-23 (binaryen 134) on the 21.44 MB module, it hardly makes the
download smaller, and the app starts later. The start is from the navigation to an answer through the
control channel, the server on the same machine, so without a download: median and range of 7 starts in
turns in headless Chromium, drawn on the CPU, 4 cores on Linux; the same order in a second series.

| Module | Size | gzip | Start |
|---|---|---|---|
| as wasm-bindgen writes it | 21.44 MB | 7.25 MB | 0.61 s (0.60–0.69) |
| `-Oz` | 19.78 MB | 7.21 MB | 0.77 s (0.75–0.81) |
| `-O3` | 19.94 MB | 7.19 MB | 0.76 s (0.66–0.79) |

`-Os` and `-O1` give 7.21 and 7.20 MB. The speed of the pages' drawing was not compared.

To try it again: install binaryen (Apache-2.0; its releases, a system package, or the npm package
`binaryen`, whose `wasm-opt` is itself WebAssembly and took 10 min or more here beside other builds), then
`cargo xtask webui --wasm-opt` with `wasm-opt` on `PATH` or named by `BICRAFT_WASM_OPT`. It fails when
`wasm-opt` does. `cargo xtask dist` runs it only when `BICRAFT_WASM_OPT` is set, so a release would need
no more than that variable and the install.

### What each part weighs

Measured on 2026-12-22 in a build that keeps the names of its functions; each part is compressed alone, so
the figures do not add up exactly. Before G259 everything was in the first download.

| Part | Size | gzip | Now |
|---|---|---|---|
| Code | 21.56 MB | 6.44 MB | in the module; `bicraft-ui` compiled for size |
| Fonts egui brings: Ubuntu Light, Hack, Noto Emoji, an icon font | 1.35 MB | 0.74 MB | Hack (0.14 MB) in the module; the server sends the glyphs of the others |
| The interface in five languages (English and French are in the code) | 1.64 MB | 0.48 MB | loaded: one, when chosen |
| Fonts with Calibri's widths (Carlito, four faces) | 0.82 MB | 0.33 MB | loaded, each face alone: a text in Calibri |
| Noto subsets (symbols, Greek, Cyrillic, mathematics, emoji) | 0.46 MB | 0.24 MB | in the module |
| Detailed map (1:50m; without its towns since 2026-12-23) | 0.27 MB | 0.19 MB | loaded: a map that needs it |
| Towns of 1:10m and continents (since 2026-12-23) | 0.23 MB | 0.15 MB | loaded: a map with names of places, or zoomed in |
| Regions, states and names of countries (since 2026-12-23) | 1.16 MB | 0.74 MB | loaded: a map with names of places |
| The templates' names and pictures | 0.20 MB | 0.20 MB | loaded: the gallery of templates |
| The icon gallery | 0.15 MB | 0.15 MB | loaded: Insert › Icons, the icons of values |
| Selawik, four faces | 0.17 MB | 0.09 MB | in the module |
| Theme schema (the Format pane's properties) | 1.26 MB | 0.08 MB | in the module |
| Outlines of countries (1:110m) | 0.04 MB | 0.03 MB | in the module |

The templates' reports (2.19 MB) and the TypeScript sources of the custom visuals are not in it: only
the engine, on the server, uses them.

The code by crate, before `bicraft-ui` was compiled for size (code of a library made for a type of
another crate counts for the library):

| Crate | Size | gzip |
|---|---|---|
| `bicraft-ui` | 7.61 MB | 2.23 MB |
| the standard library | 3.65 MB | 0.86 MB |
| `egui`, `epaint`, `eframe` | 2.64 MB | 0.72 MB |
| `bicraft-render` | 2.08 MB | 0.72 MB |
| `wgpu`, `naga` | 1.83 MB | 0.59 MB |
| text shaping and outlines (`harfrust`, `read-fonts`, `skrifa`) | 1.02 MB | 0.35 MB |
| drawing and images (`tiny-skia`, `vello`, `usvg`, `resvg`, JPEG, PNG, WebP) | 1.38 MB | 0.44 MB |

### Parts loaded when asked for

`crates/parts` names them. A native build holds each part as before (`embedded!`), so the desktop app is
unchanged and asks for nothing. In the browser the first use of a part asks for it, once:

```text
GET parts/icons.bin | templates.bin | basemap.bin | regions.bin | places.bin | lang-<tag>.txt | metric-sans-<face>.ttf     beside the page's own files (…/app/, …/embed/)
```

- `cargo xtask webui` writes them into `parts/` of the bundle, `crates/view/build.rs` embeds them in the
  server's binary with the module, and the server answers them as the page's other files (gzip, entity
  tag, 304). Nothing comes from a third party.
- Until a list is here, its place says "Loading from the server…"; when the server cannot give it, a
  message says so with a "Try again" button. The interface stays in English until its language is here,
  and a message says when it cannot be had.
- A map drawn before `basemap.bin` (1:50m countries, lakes), `regions.bin` (regions, states,
  names of countries) or `places.bin` (towns, continents) has come shows the countries and says "Loading the map…" at its corner; the
  page is drawn again when the part comes. A map at latitude and longitude over the whole world asks for none of them.
  When the server cannot give one, the map says so: loading the page again asks again.
- Text in Calibri is drawn at once with the next face of its list (Selawik, wider), and the page again
  with Calibri's widths when the face it needs has come: regular, bold, italic and bold italic are four
  parts (`FaceSource::Part`, `crates/render/src/fonts.rs`). When the server cannot give one, a message says
  so once and the text stays in the wider face.
- **Characters.** The interface draws none of its own words with Ubuntu Light, Noto Emoji or the icon font:
  only a reader's data needs them (emoji, extended Greek and Latin). The app asks the server for such characters
  as for any it lacks ([below](#characters-the-bundled-faces-lack-2026-12-22-g43)), and `bicraft-cli`
  holds these faces for a server without fonts.
- **For size.** `[profile.webui.package.bicraft-ui]` has `opt-level = "s"`; drawing the pages
  (`bicraft-render`) and egui stay at 3. It takes about 1 MB off the download
  (estimated from the other parts' sizes). Its cost, measured natively on
  Windows with the UI speed test at 100,000 rows (three runs of each build in turns, beside other builds, 2026-12-23):
  dragging, resizing, typing and the Format pane 6.2–7.7 ms a frame at 3, 7.2–9.4 ms at `s`; the times to a drawn
  page overlap from run to run. Not measured in a browser.

## The engine and the browser (2026-12-28, G962)

**What runs where.** The app holds no engine, by design (`cargo xtask layers` keeps it out of `bicraft-ui`): the page draws, and every DAX question, edit and file is
answered by `bicraft-cli view` or `serve`. The plan by blocks ([batch-evaluation.md](batch-evaluation.md), on unless `BICRAFT_BATCH=0`) is therefore a matter of the server: the page's file is the
same with it on or off. A question is refused in the browser when the server refuses it, and then on the desktop too.

**Size**, `cargo xtask webui` on Linux, without `wasm-opt`: 21.62 MB (7.46 MB in gzip) before the branches of the new engine, 21.64 MB (7.47 MB) with them, 20 kB more. What the interface gained in between is what a
report last showed and its option; the engine is not in it.

**Through the app**, 24 questions of the engine bench's star, asked by the page of `bicraft-cli serve` in headless Chromium; from the request to the end of the answer as the page's own
clock tells it, caches emptied before each, medians of five in turns, release build in 16 units of code without LTO, 4 virtual cores:

| | off | on |
|---|---|---|
| 100,000 rows, the 24 together | 102 ms | 91 ms |
| 1 million rows, the 24 together | 135 ms | 122 ms |
| a rank by a condition on the outer row, 1 million | 20.7 ms | 3.5 ms |
| store × category, 2,000 cells, 1 million | 12.3 ms | 8.5 ms |
| customers active in a year, 1 million ([G963](gaps-done.md#g963-counting-the-members-that-a-filtered-grouping-keeps-is-slower-by-the-plan-by-blocks-2026-12-28-closed-2026-12-28)) | 5.9 ms | **11.5 ms** |
| the most memory the server held, 100,000 and 1 million | 102, 124 MB | 103, 135 MB |

The rank is the whole gain: the 23 other questions together are 4 to 6 % slower with the plan (83 → 87 ms, 114 → 119). The answers are the same on every line.

**The engine itself in a browser, tried.** `bicraft-engine` whole, compiled for `wasm32-wasip1`, ran in a worker of headless Chromium, on one thread, with a hundred lines of JavaScript in place of the system (a clock,
random numbers, files in memory). It is not part of the product. It opened `.pbix` files and answered 87 questions, on the star at 100,000 and 1 million rows and on three models drawn from a seed, and 164 questions on first rows at both sizes, on and off: every answer is
that of the native engine, once what [G962](gaps-done.md#g962-the-engine-compiled-for-the-browser-what-is-left-2026-12-28-closed-2027-01-01) tells was corrected. Medians of three turns:

| 24 questions of the star | in the browser, off | on | native, one thread, off | on |
|---|---|---|---|---|
| 100,000 rows | 58 ms | 30 ms | 23 ms | 12 ms |
| 1 million rows | 111 ms | 97 ms | 55 ms | 72 ms |
| memory, 100,000 and 1 million | 59, 60 MB | 59, 61 MB | 56, 77 MB | 56, 78 MB |

The browser's memory is that of the module; the native figure is the most the process held. The module is 84 MB, 26 MB in gzip: the whole session with its connectors, not compiled for size.

What it took, and what is missing, is in [G962](gaps-done.md#g962-the-engine-compiled-for-the-browser-what-is-left-2026-12-28-closed-2027-01-01).

## Tests and checks

- `apps/bicraft-web/src/protocol.rs`: the page's configuration (bad tokens ignored), the API
  root and URLs for `bicraft-cli view` and `bicraft-cli serve`, answers (state, interactions accepted,
  refused, forbidden, malformed), inline snapshots, the role, refetch coalescing, back-off.
- `crates/view/src/webui.rs`: the page's slots (only 32-hex values), the CSP, gzip negotiation,
  the files (gzip, inflated, 304 on the entity tag, unknown names).
- `crates/view/tests/server.rs` (`serves_the_browser_app`) and `crates/mcp/tests/http_viewer.rs`
  (`the_browser_app_gets_its_own_view`): the routes of both servers with and without an embedded
  bundle (run the tests with `BICRAFT_WEBUI_DIR` set to cover the embedded case): redirects,
  authentication, ACL, the private view of the app page working with the HTML page's requests,
  the files, gzip, 304.
- `crates/ui/src/tests.rs` (no GPU, part of `cargo xtask ci`):
  `the_desktop_and_the_browser_draw_the_same_frames` builds the app with `Caps::DESKTOP` and
  `Caps::BROWSER` on one snapshot (a report with a slicer, a card and a chart, and its model) and
  compares, for the Report, Model and Data views, in English and French, light and dark,
  everything the frame sends to the GPU: the tessellated meshes (positions, texture coordinates,
  colours, clip rectangles), the font atlas and the page image; equal inputs draw equal pixels.
  Also: the fonts are Selawik with semibold headings, every non-ASCII character of the UI's
  strings has a glyph, the File view per shell, the title, the empty Report view of a model-only
  snapshot; light by default and the dark toggle kept (a blocked store too), the chrome's pills,
  `✓`/`✕` from the symbol face, the pages' bundled fonts on the render thread.
- The desktop's own tests cover the app through the native shell (clicks give the viewer's
  results, pages equal `bicraft-cli render`, a `.bim` without an error bar): the same code runs in
  the browser.
- **Browser check, 2026-11-05, parallel document tabs** (not part of CI): headless Firefox
  159.0.1, throwaway profile, WebDriver BiDi (pointer actions inside the page), on `bicraft-cli serve`
  (loopback, no authentication, `--allow-origin` its own origin) with a workspace holding the
  `visuals.pbip` fixture (opened in the workspace's session over MCP first, as an agent would) and
  `reports/model.bim`, at `/w/ws1/view/app/`: Open > Browse opened `reports/model.bim` and then
  `visuals.pbip` in two more tabs, each through `POST …/view/api/session` (two document views,
  read with their own `?v=`); New page in the third tab ran `page.add` at
  `/w/ws1/mcp/view/<its view>` and gave it a fourth page and the unsaved dot, while the first tab
  (the workspace's session, same file) kept its three pages and its revision, and the
  `model.bim` tab its "no report" state, switching freely with unsaved edits. With
  `--max-views-per-user 1` and a view of the same identity holding unsaved edits, opening a
  file closed the new tab and the tab strip showed the server's 429 message
  (`⚠ too many open files: at most 1 per user on this server; close a tab first`).
- **Browser check, 2026-11-04, File view and tabs** (not part of CI): headless Firefox 159.0.1,
  throwaway profile, WebDriver BiDi (pointer actions inside the page), on `bicraft-cli serve` (loopback,
  no authentication, `--allow-origin` its own origin) with a workspace holding the `visuals.pbip`
  fixture and `crates/engine/tests/dax_queries/model.bim`, at `/w/ws1/view/app/`, light and dark:
  the page tabs (with the `⚠ 2` badge of the Shapes page) and their menu, File > Home, Open >
  Browse listing the workspace's two Power BI files (no Servers place), Info, Export; a click on
  `reports/model.bim` opened it in a second document tab through the workspace's MCP endpoint
  (`file.open`, the status bar's `✓ file.open`), and `localStorage` kept only
  `{theme, zoom, ribbon, tab, recent: [{path: "reports/model.bim", ws: "ws1", opened, pinned}]}`.
  The same screens match the desktop's `backstage_screenshots`.
- **Browser check, 2026-11-04, design system** (not part of CI): headless Firefox 159.0.1, throwaway
  profile, WebDriver BiDi, on `bicraft-cli view …/visuals.pbip --ui egui --lang fr` and on
  `crates/engine/tests/dax_queries/model.bim`: for light and dark and each tab, the preference
  `{"theme", "tab", "zoom", "ribbon"}` written to `localStorage` (`bicraft.ui`, the only key)
  and the page reloaded; the window starts in that theme and tab, and matches the desktop's
  screenshots of `side_by_side_with_the_browser` (same chrome, same page pixels).
- **Browser check, 2026-11-04** (not part of CI, after phase 2 step 1): headless Firefox
  159.0.1, throwaway profile, WebDriver BiDi, on `bicraft-cli view …/visuals.pbip --ui egui` and on
  `crates/engine/tests/dax_queries/model.bim`: the chrome draws in Selawik exactly as the desktop
  (`side_by_side_with_the_browser` in `apps/bicraft-desktop/src/tests/shots.rs` takes the
  desktop's at the same size; the text inside visuals follows the session's language, so start
  `bicraft-cli view --lang fr` to compare a French window), `document.title` reads `visuals.pbip · rev 0` and
  `model.bim · rev 0`, the page has the viewer's two icons, the File menu shows Reload only,
  the Model tab has semibold headers and the filter-direction `▶`, and the `.bim` shows
  "Pas de rapport dans ce fichier" without an error bar.
- **Browser check, 2026-10-29** (not part of CI): headless Firefox 159 with a throwaway profile,
  driven over WebDriver BiDi, on `bicraft-cli view …/visuals.pbip --ui egui`: the report page draws
  with WebGPU, and with WebGPU turned off (`dom.webgpu.enabled = false`) through the WebGL2
  fallback; a click on a page tab changes the page, a click on a slicer item filters
  the visuals (the page's menus and dialogs in the browser's language, one of the app's seven). `?webgl` forces WebGL2.
- **Manual check**: build the bundle, build `bicraft-cli`
  with `BICRAFT_WEBUI_DIR`, run `bicraft-cli view crates/engine/tests/fixtures/layout-oracle/visuals/legacy/visuals.pbip --open`,
  check that the page tabs and the page appear, a slicer click filters, the Model view and the
  Problems pane show, and a change to the file appears without a reload. Then
  `bicraft-cli serve` with a token, `POST /w/<id>/view/login`, open the login URL and
  `/w/<id>/view/app/`.


## Editing from the window: File view, page tabs, document tabs

The File view (Backstage), the page tabs and the document tabs are the same code in both shells
(`crates/ui/src/backstage.rs`, `page_tabs.rs`, `app.rs`; [desktop.md](desktop.md) describes
them). Each button runs an engine command, built in one place (`crates/ui/src/actions.rs`), sent
to the active document's source as `Request::Command` and answered with `Update::Ran`:

| Source | Commands | Open > Browse |
|---|---|---|
| desktop, local file | the engine session on the worker thread | the Open dialog |
| desktop, server | `POST /w/<id>/mcp`, `tools/call run_command` with the bearer token | `GET /w/<id>/files/` |
| browser on `bicraft-cli serve` | the same MCP call, same origin, with the browser's credentials (the auth proxy's) | `GET /w/<id>/files/` |
| browser on `bicraft-cli view` | none: the answer says so (no MCP endpoint there) | not shown (no workspace) |

- The server's rules apply unchanged: readers are refused by the MCP endpoint, the server mode's
  path sandbox and command policy (`docs/dev/server-mode.md`) hold, a busy workspace answers 503 and
  the window shows the message. The browser's MCP call needs the page's origin in the server's
  allowed origins and credentials the endpoint accepts (the auth proxy's headers); the viewer's
  login cookie is valid for the viewer and the file routes only, so with it commands are refused
  with the server's 401/403 message.
- What differs by shell is only where a path comes from: the desktop's Save and Open dialogs, a
  workspace-relative name typed in the browser (checked by `remote::safe_relative`), and New's
  folder (the dialog; the workspace's root in the browser). The pages draw the same frames in
  both shells (`the_new_screens_draw_the_same_frames_in_both_shells`: Info, Export, page tabs and
  document tabs).
- **Recent in the browser**: `localStorage` keeps `{ws, path, opened, pinned}` entries whose `path`
  is workspace-relative (no drive, no `..`, no backslash) and `ws` a workspace id; never a disk
  path or a URL (`prefs::ui_only`).
- **Document tabs in the browser** (decision of 2026-11-04: the same tabs and the same cap as the
  desktop, 8; parallel views since `feat/webui-parallel-views`, 2026-11-05): the page's first tab
  is the page's own view, which follows the workspace's session (what an agent edits over MCP).
  Every workspace file opened from Open > Browse or Recent gets a tab of its own whose source is a
  **document view** on the server ([mcp.md](mcp.md), "Document views"): `POST …/api/session
  {"file": …}` opens a private session of its own on that file, and the tab reads its own
  snapshot, event stream and assets (`?v=<its view>`), interacts with its own token, and runs its
  commands at its own MCP endpoint (`/w/<id>/mcp/view/<view>`). The tabs work side by side as the
  desktop's: one tab's edits never reach another, switching tabs with unsaved edits is allowed and
  reopens nothing, the answers of a background tab's commands still arrive, and Save writes that tab's
  file. Only the tab shown holds an event stream (`Browser::shown`, `apps/bicraft-web/src/web.rs`): a
  browser opens six connections to a server over HTTP/1.1, all its pages together, and with a stream
  for each of five files no request could leave the page. A page nobody sees (`visibilitychange`: another
  browser tab in front, the window minimized) lets go of its stream too, three seconds after it is left (`Browser::seen`), so that
  the pages of one server do not take the six connections from one another; seen again, it reads its snapshot and opens one.
  Each `snapshot` event of the stream names, in `behind`, the views of the same page whose file was written since their last
  state (`written_behind`, `crates/mcp/src/http/viewer.rs`): those are read again in their tabs at once, whoever saved the
  file. A tab behind reads its snapshot again when it comes back too, and uses its view every 45 seconds at the least so that the server neither closes it nor
  gives its place away. Closing a tab closes its view (`POST …/api/close?v=`), its session with it. When the
  page itself goes (its browser tab or window closed, a reload, another page loaded), the app
  closes every view its tabs still hold the same way on `pagehide`, as `keepalive` requests that
  outlive the page, so the server drops them at once instead of after `--view-idle` (their
  unsaved edits stay in the recovery journal, below). A page the browser keeps for its back
  button (`pagehide` with `persisted`) keeps its views, since it may come back; a request the
  browser never sends (a crash, a lost network) leaves the view to the idle expiry.
  - **Shared code with the desktop.** `Shell::ws_tabs` (the browser) only says that a workspace
    file opens in a tab of its own (`Origin::Workspace`); the tabs, their switching and their
    background updates are the desktop's code (`app.rs`). The desktop is unchanged (connected to a
    server, a workspace file opens in the server tab's session).
  - **Saves** follow the server's rules for editors: `expected_revision` per view, and the
    per-file check (`file_conflict`): a tab saving a file another tab or an agent saved since it
    opened it is refused, nothing is written, and the window shows the message (Save As, or reopen
    the file).
  - **Uploads** over a file a tab has unsaved edits to merge (with `--recovery-dir`): the tab
    shows the uploaded file with its edits replayed on top; edits that could not be replayed leave
    the tab's edited model offered in its recovery prompt ([recovery.md](../dev/recovery.md), "Rebasing
    onto a new file").
  - **Limits.** The server caps document views per user (default 8) and per workspace (default
    32); every snapshot carries them (`view.limits`), and the window opens at most
    `views_per_user` workspace tabs beside its first one, 8 tabs in all. At a cap the server first
    closes the caller's least recently used view that has no event stream and no unsaved edit;
    otherwise it answers 429, and a 503 when its memory is nearly full or the workspace is busy:
    the tab closes and the **tab strip shows the server's message** (`⚠ …`, a click dismisses
    it). Idle views expire on the server (`--view-idle`, 30 min; four times as long with unsaved
    edits); a tab whose view is gone (a restart, a computer that slept) opens a new one on its file. When it had
    unsaved edits, a server with `--recovery-dir` offers them with the file ([recovery.md](recovery.md)); on
    another the tab shows the 404 message instead, since they are lost.
  - **Readers** get read-only views: the saved state of their file (never an editor's unsaved
    edits), read commands only; the ribbon greys editing commands as for the page's view.
  - Tests: `browser_tabs_show_different_files_at_once` (three tabs, three sources and files,
    edits kept per tab, switching with unsaved edits, no `file.open`),
    `the_servers_view_limits_show_in_the_tab_strip` (the server's cap, a refused tab, the
    message and its dismissal), `the_new_screens_draw_the_same_frames_in_both_shells` (two tabs
    and the tab strip's message, the same frames in both shells), `bicraft-web`'s
    `document_views` (the session answer, limits and refusals, URLs) and
    `a_hidden_page_releases_the_views_it_holds` (a closed tab's view released once, nothing on
    a page kept for the back button, the rest when the page goes), and the server's
    `crates/mcp/tests/http_docviews.rs`.

## Auto-recovery and autosave in the browser

The browser keeps nothing: a tab's unsaved edits are journaled **on the server** when it runs
with `--recovery-dir` ([recovery.md](../dev/recovery.md)), under a hash of the user's identity. A tab
closed by the browser, a view that expires (`--view-idle`, four times as long with unsaved
edits) or a server restart loses nothing: when the user opens the file again, the same recovery
prompt as on the desktop offers the edits (Recover, Discard, Later), and File > Home lists the
workspace's files with recoverable edits (`recovery.list {all: true}` on the tab's session). The
status bar's `Recovery: N edits` and File > Info > **Save automatically** are the desktop's;
autosave runs only on a server started with `--allow-autosave` (the snapshot's
`view.limits.autosave`), through the ordinary `file.save` and its per-file check. Tests:
`the_prompt_draws_the_same_frames_in_both_shells` and the other `recovery_tests` of the UI,
`crates/mcp/tests/http_recovery.rs`.

## The DAX formula bar in the browser

The formula bar (`crates/ui/src/formula.rs`, [desktop.md](desktop.md) "Formula bar") is the
shared UI's, so the browser has it as the desktop does: the same keys (Enter commits,
Shift+Enter and Alt+Enter add a line, Esc cancels, Ctrl+Space opens the autocomplete; none of
them is a key the browser keeps for itself), the same frames
(`the_bar_draws_the_same_frames_in_both_shells`). Everything it needs goes through the
document's source like any command: the full expression (`measure.get`, `column.get`,
`table.get`), the function list (`dax.functions`, asked once per window; a server without it
leaves the autocomplete to the model's names and the keywords), the live check
(`dax.validate {kind}`, 0.35 s after typing stops, answered asynchronously so typing never waits
for the network) and the commit. On a server, a reader's bar is read-only (the server refuses
the edit commands anyway).

## Canvas editing in the browser

Canvas editing (`crates/ui/src/canvas.rs`, [desktop.md](desktop.md) "Canvas editing") is the
shared UI's: the same selection, drags, handles, smart guides, Grid snap, arrow keys, Align,
Layer order and Group, the same commands (`visual.move`, `visual.align`, `visual.order`,
`visual.group`, `visual.copy`, `visual.paste`, `visual.duplicate`) and the same frames
(`the_canvas_draws_the_same_frames_in_both_shells`). The clipboard is the browser's: Ctrl+C
writes the clip's JSON text with the async clipboard API (`navigator.clipboard.writeText`, as
eframe does for every copy) and keeps it in the in-app clipboard; Ctrl+V reads the page's
`paste` event (no permission prompt), and when no paste event comes (an empty or refused
clipboard) the in-app clipboard is pasted three frames later; Home > Paste and the menus' Paste
ask `navigator.clipboard.readText()` (the browser may prompt), and use the in-app clipboard when
it is refused or holds no clip. The in-app clipboard is the window's, so a copy pastes into
another document tab of the same page too. Ctrl+D is Duplicate: the page stops the browser's
bookmark dialog for Ctrl+D (`protocol::stops_browser_key`; Ctrl+Shift+D stays the browser's).

## The Data view in the browser (M11.17)

The Data view (`crates/ui/src/data_view.rs`, [desktop.md](desktop.md) "Data view") is the shared
UI's too: the same grid, Data pane, header menu and Column tools in both shells, the same frames
(`the_data_view_draws_the_same_in_both_shells`, the grid with a column selected and with a
header's menu open). Its rows come through the document's source like any command, a page at a
time (`table.rows`, 200 rows, at most three requests in flight), so a server sends only what the
window shows and a table of millions of rows never crosses the network whole; the answers arrive
asynchronously and the grid shows `…` until they do. `table.rows`, `query.preview` and
`visual.records` are reads that run on the workspace's shared session
([web-deployment.md](web-deployment.md) "Concurrency"), so a reader can page, sort and filter
(view state only) and preview queries; the Column tools are greyed for a reader, and a preview
that names `allow_connectors` is refused to a reader and, unless the server allows network
access, to everyone. Ctrl+C in the grid copies through the browser's clipboard event, as the rest
of the UI does.

## Command palette and parameters forms (M11.2)

Every engine command is reachable from the window, the same in both shells: **Ctrl+Shift+P**
opens the command palette (`crates/ui/src/palette.rs`), and a command that takes values opens its
parameters form (`crates/ui/src/form.rs`, `form::open(app, id, prefill)`, which the ribbon and
the menus call too).

- **One table, one answer.** The palette lists `registry::COMMANDS` (the UI's copy of the
  engine's registry, compiled into both shells) and greys a command with the same reason as the
  ribbon (`ribbon::state`: the snapshot's `commands.disabled`, computed by the session where it
  runs, the reader role on top), in English or French (`registry::reason_text`).
- **The palette** lists every command, recent ones first (kept in the preferences, `commands`);
  typing filters on the label (English and French), the id, the engine's label and the place,
  accents ignored, letters in order counting. Each row shows the label, its place
  (`Modeling › Relationships`), its id and its shortcut; a command that cannot run is greyed with
  `Unavailable: <reason>`. ↑ ↓, Page Up/Down; Enter runs it as its button does
  (`ribbon::invoke`: the File view's flows, the form when values are missing, else the command,
  a read command's answer in the answer window); Shift+Enter always opens the form; Escape
  closes.
- **The form** has one row per parameter: a picker of every object a command names (pages and
  visuals by their names, tables, the chosen table's columns, hierarchies and partitions,
  measures, calculation groups and the chosen group's items, shared queries, roles, cultures,
  report measures, relationships by their ends `Sales[Category] → Product[Category]`, data roles
  and visual types), all from the snapshot's names (view-snapshot.md, "Names for the forms"),
  except the environment profiles, which the form fetches with `env.list` through the document's
  source when it opens (the same request for a local file, a server and the browser, where it
  goes to the tab's own document view; on `bicraft
  view`, which has no command endpoint, the field stays free text with the reason under it); a
  field picker (`Table[Column]`, `[Measure]`) next to free text, dropdowns for enums,
  checkboxes, checked integers and numbers, a monospace editor for DAX, M and code, a colour
  button, checked lists and JSON. An optional value shows the command's **default** (the
  engine's `Param::default`, declared on every optional boolean that has a fixed one): a
  checkbox is drawn in its default state with `(default)` and left out of the parameters until
  touched (Reset leaves it out again); one without a fixed default (left out means unchanged) is
  drawn mixed with `(not set)`; an enum says `(default) json`, a text field shows it as its hint.
  Fields are labelled in words (`form_labels.rs`), the form says what the command does, and its button is
  named by its verb (Add, Create, Delete, Import, Apply, Show…); the command's id shows only to a developer.
  Required fields carry `*`; the button (or Ctrl+Enter) checks the values first and shows each problem
  under its field, then the command's answer (`✓ Done` and the answer, below) or its error
  (`✕ Error: …`) inline. Paths use the
  desktop's Open, Save or folder dialog, and in the browser the workspace's files
  (`Request::ListFiles`). `view.interact` and `visual.format` get a JSON field for keys their
  form does not list. A command the role or the policy refuses shows the reason and no fields.
- **Command answers** (`crates/ui/src/answer.rs`), in the form and in the ribbon's answer window
  alike: a list of records (`*.list`, `model.summary`'s tables, `model.storage_stats`, VPAX,
  `model.usage`, BPA and validation findings, `file.diff`'s changes, `dax.evaluate`'s rows in its
  columns' order, one grid per EVALUATE) is a **grid**: a click on a header sorts it ascending,
  then descending, then back to the answer's order (numbers by value before text, text without
  regard to case, empty cells last), Copy as TSV copies the rows in that order with the header,
  and only the visible rows are laid out (100,000 rows scroll as fast as 100; up to 200,000 rows
  and 64 columns, the rest stays in the JSON). An object is a **key/value tree** (nested objects,
  lists and grids fold). The **JSON** toggle shows the answer as it came, and Copy JSON copies
  it whole. The answer is read once when it arrives; frames only draw it.
- **Answers in words** (`crates/ui/src/readable.rs`): the answer window shows History, Where
  used, Unused objects, Best practices, Validate model and Validate report, Aggregations, Memory
  budget and Licences as lists and text, with the grid or tree above behind **Details**. A step
  of History goes back to it (`edit.undo`, `edit.redo` with `steps`); an object's row has Go to,
  as the Problems pane's rows. The command's id shows with the developer setting only.
- **Search**: the title row's search button opens the palette (and closes it), as Ctrl+Shift+P.
- **Shortcuts** (`ribbon::shortcuts`, the registry's chords): none while text is typed or a
  dialog, the palette or a form is open. Ctrl+S saves; Ctrl+O is the desktop's Open dialog and,
  in the browser, the File view's Open; Delete removes the selected visual, ignored while a
  control has the focus (a page tab deletes its page); F5 is `model.refresh` on a PBIP project
  or a PBIX and a reload of the file otherwise.
- **Keyboard in the browser** (the one difference of the shells, `Caps::reserved_keys`): the page
  stops the browser's own F5 (its reload) so F5 is the app's there too; Ctrl+F5, Shift+F5 and
  Ctrl+R still reload the page (`protocol::stops_browser_key`). Browsers never hand Ctrl+N (a new
  window) to a page, so New (`model.new`) is **Alt+N** in the browser
  (`registry::BROWSER_CHORDS`); its tooltip and its palette row say so in the browser only.
  Firefox keeps Ctrl+Shift+P too (a private window), so **Alt+Q** opens the palette as well in every
  browser, and the list of shortcuts has it there. The page also stops what a browser does with F6 and
  Ctrl+F6 (Firefox moves the focus out of the page) and Ctrl+M (Firefox mutes the tab); in an embedded report
  F6 alone stays the browser's. Ctrl+F and Ctrl+H are the app's in the DAX query and TMDL views, the formula
  bar and the options (`keyboard::finds`), the browser's elsewhere.
- Tests: `crates/ui/src/tests/palette_ui_tests.rs` (search, keyboard, French, reasons, a reader,
  every command's form drawn empty and with hostile values, runs through the engine, checks
  before Run, shortcuts, the same frames in both shells), and `every_command_has_a_button` reads
  the palette's own entries (`palette::entries`). `crates/ui/src/tests/answer_ui_tests.rs`: a
  grid answer sorted and copied, the JSON toggle, an object as a tree, `dax.evaluate`'s grid in
  the form, 100,000 rows (only the visible ones laid out, frames as fast as with 100, seen red
  with every row laid out), the same frames in both shells for a grid answer, every picker of
  every command filled from a sample session (profiles through `env.list`), the defaults shown,
  the search button, the model menus' object submenus, the browser's Alt+N;
  `crates/ui/src/answer_tests.rs` (grids, sorting, TSV, trees, hostile answers);
  `apps/bicraft-web/src/protocol.rs` `the_page_keeps_f5_and_alt_n`.

## Control channel in the browser (M11.6)

The desktop's control channel ([desktop.md](desktop.md), "Control channel": the same methods,
the same replies) works in the browser app too, so an agent drives and screenshots the page the
same way. A page cannot listen on a port, so the viewer server relays: the agent posts its
request to the server, the server hands it to the app page over an event stream, the page runs
it in the window (`bicraft_ui::control`, the code the desktop runs) and posts the reply back.

```text needs-app
bicraft-cli view Sales.pbip --open --control               # the app page and the relay
bicraft-cli ui --view ui.inspect                        # the token file of bicraft-cli view
bicraft-cli ui --view ui.screenshot --out page.png      # the canvas as drawn (WebGPU or WebGL2)
```

```text
agent ── POST /api/control (Authorization: Bearer <control token>) ──▶ bicraft-cli view
                                                                         │ queue (64)
app page ◀── GET /api/control/events (SSE `event: control` {seq, request}) ┘
   │ runs it between frames: crates/ui/src/control.rs
   └── POST /api/control/reply {seq, reply} (X-Bicraft-Token: page token, same origin) ──▶ the agent's answer
```

- **Opt-in.** `bicraft-cli view --control [--control-file F]` (needs the embedded browser app). Off,
  the three routes answer 404 and the page has no control slot. The **control token** is new at
  each start, separate from the page's token, and written, never printed, to an owner-only file
  (`--control-file`, `BICRAFT_CONTROL_FILE`, else `control-view.json` next to the desktop's
  settings): `{"kind": "view", "url": "http://127.0.0.1:P/api/control", "token", "pid"}`.
- **The agent's route** `POST /api/control`: the request object as a JSON body (at most 1 MiB,
  `Content-Type: application/json`), the token as a bearer (compared in constant time). Refused:
  no or a wrong token (401; the page's own token is not it), a request carrying `Origin` or
  `Sec-Fetch-Site`, so a web page cannot use it even with the token (403), more than 200 a second
  (429), a body that is not an object with a string `method` (400, 413, 415, 411), no app page
  connected or 64 requests waiting (503). The answer is the reply object; after 60 s without one,
  a request no page took is dropped (it never runs) and one a page took is "outcome unknown".
  The agent's `token` key, if sent, is removed before the page sees the request.
- **The page's side.** The app page carries the page token in its `bicraft-control-token` slot
  only when the relay is on; the app then opens `GET /api/control/events` (Server-Sent Events,
  at most 8 pages, keepalives every 15 s) and posts each reply to `POST /api/control/reply` with
  `X-Bicraft-Token` and the same `Origin` / `Sec-Fetch-Site` checks as `/api/interact` (403
  otherwise), at most 48 MiB (a screenshot). A request goes to one page: the first stream that
  takes it, and only that page may answer it; a page that went away (a closed tab) leaves it to
  the next one. A reply to a request nobody waits for is a 404. Requests are checked by the page as the desktop checks a line
  (`protocol::control_event`), so a bad one is answered without reaching the window.
- **Security model.** The relay adds nothing a web page can reach: the agent's route refuses
  browsers and needs the control token, which only the file's owner can read; the page's routes
  need the page token, which only same-origin pages of this viewer have (the CSP and the
  `Host` check stand), and they only carry requests the agent sent. As with `bicraft-cli view` in
  general, other local processes can load the page and connect to its event stream: on a shared
  machine they could take (and answer) a relayed request, never send one. What a request may do
  is what the page may do: on `bicraft-cli view` the page runs no engine command (its answer says
  so), so the channel switches views, pages and selections, reads the state and takes
  screenshots; reader interactions go through `view.interact` as clicks do.
- **Screenshots** are egui's screenshot viewport command in the browser too: the canvas as the
  GPU drew it (eframe reads the WebGPU or WebGL2 frame back), PNG in base64.
- **On `bicraft-cli serve`** (`--viewer-control`, [web-deployment.md](web-deployment.md), "UI control
  channel"): the same three routes per workspace under `/w/<id>/view/`, behind the server's
  authentication. The agent's route needs an editor credential and the control token in
  `X-Bicraft-Control` (the bearer is the server's credential); each app page's slot carries its
  own view's token, its stream is `api/control/events?v=<its view>` and its replies go to
  `api/control/reply?v=<its view>`. A request goes to one of the caller's own pages: the one
  `?v=` names, the page that opened document view `?v=` (the event then carries `"doc": <file>`
  and the window switches to that file's tab first, `bicraft_ui::control::Job::in_doc`), or the
  caller's page connected last. The app opens its document views with `?v=<its view>` so the
  server knows which page holds them.
- **In a real browser** (2026-11-05, Firefox 159.0.1 headless, throwaway profile, nothing but the
  page and `bicraft-cli ui`): `apps/bicraft-cli/tests/browser_control.rs`, ignored by default. It
  starts `bicraft-cli view <visuals.pbip> --ui egui --control` and `bicraft-cli serve --viewer-control`
  (a workspace holding the `visuals.pbip` fixture), loads the app page in Firefox and drives it
  through the relay: the page tabs, a command (refused on `bicraft-cli view`, run on the document
  view's own session on `bicraft-cli serve`), `app.open` of a workspace file into a document tab,
  `server.views` and a request addressed to that document view, the palette, a form, the Model
  view, and `ui.screenshot` of the canvas (PNG). Run it with a `bicraft-cli` built with the app
  embedded:

  Since 2026-12-24 the same tests, and others that press keys, run in Chromium and WebKit too
  ([ci.md](ci.md#the-browser-tests)).

  ```text
  set BICRAFT_WEBUI_TOOLS=<TOOLS> & cargo xtask webui        # the bundle
  set BICRAFT_WEBUI_DIR=<target>/webui                      # embedded at build time
  set BICRAFT_FIREFOX=C:\Program Files\Mozilla Firefox\firefox.exe
  set BICRAFT_BROWSER_SHOTS=<DIR>                           # optional: keeps the PNGs
  cargo test -p bicraft-cli --test browser_control -- --ignored --test-threads 1
  ```

  Without Firefox or the embedded app each test prints a note and passes.
- **Tests.** `crates/view/tests/control.rs` plays the page with raw HTTP against the real
  server: a request reaches the page without the agent's token and the page's reply is the
  agent's answer; tokens, web pages, bodies, no page, methods refused; the page token and the
  origin required for replies; the routes absent without `--control`; a page that went leaves
  the next request to another. `apps/bicraft-web/src/protocol.rs`: the control slot, the routes'
  URLs, relayed requests read and refused. The window's side is the desktop's
  (`crates/ui/src/tests/control_ui_tests.rs`); the wasm shell is checked by `cargo xtask webui
  check`.

## Characters the bundled faces lack (2026-12-22, G43)

The browser reads no font of the reader's computer. When a page or the app's own text has a
character none of its faces draws, the app asks its server for it, once, and draws a box until the
answer comes ([render.md](render.md#characters-the-bundled-faces-lack-in-the-app-2026-12-22) has
the choice of the face, the same as on the desktop):

```text
GET {root}api/font/ja-JP,fr/4e2d-6587     languages, the most wanted first (`-`: none) / characters, in hexadecimal
```

- **From which fonts.** `bicraft-cli view` and `bicraft-cli serve` look in the folders of `--font-dir DIR`
  (repeatable), then of `BICRAFT_FONT_DIRS`, then in the server's system fonts, then in the faces
  egui brings, which the server holds (emoji, extended Greek and Latin; [Size](#size)). A container image
  has no other: mount a folder with, for example, Noto Sans CJK (SIL OFL 1.1) and name it.
- **What is sent.** A font made for the request with the glyphs of those characters only; for a
  script whose letters join, stack or reorder (Arabic, Hebrew, Thai, the scripts of India…), that
  script's glyphs and its layout tables, so that its words keep their shape. At most 256
  characters are read from a request and 16 MB answered. Measured on Windows' fonts, 2026-12-22: 10 KB
  for six Chinese characters (of a 19.7 MB file), 0.3 to 0.5 MB for Thai, Hebrew or Arabic, 1.2 MB
  for Devanagari, each drawing the text as the whole font does. The answers of the last requests are kept
  (16 MB), and one search runs at a time.
- **What is not.** The request holds languages and code points, nothing else: a name, a path or
  any other text is refused (400), and the answer never says which file a font came from. A font whose
  `OS/2` table restricts embedding or forbids subsetting (`fsType`) is passed over for the next.
  Whoever runs the server answers for the licence of the fonts it serves.
- **Who may ask.** `bicraft-cli serve` answers whoever may open the workspace's viewer, an embed page
  included; `bicraft-cli view` answers this computer.
- **Without a font** the characters stay boxes, and the status line says once which, and to start
  the server with `--font-dir`.

## Text written from right to left (2026-12-22)

egui lays the parts of a line from left to right and has no hook to change it. An egui plugin
(`crates/ui/src/bidi.rs`, added with the fonts) looks at the texts painted in a pass once it is over; one with
Hebrew or Arabic in it is laid out again with its lines in visual order
([render.md](render.md#text-written-from-right-to-left-2026-12-22) has the rules), wrapped and cut as it is
read. Labels, buttons, lists, menus and tooltips need nothing for it; what a screen reader is given
does not change; other texts are not touched.

A label being selected with the pointer is left as egui draws it until the selection ends
([G254](../gaps-open.md#g254-text-written-from-right-to-left-is-not-reordered-2026-12-22)).

### Text boxes (2026-12-23)

egui places a text box's caret, selection and clicks by counting one glyph a character from left to right,
and gives a word written from right to left more glyphs than it has characters (egui 0.38.1, tested:
`egui_counts_more_characters_than_a_right_to_left_word_has`). Every text box of the app is therefore
`text_box::TextEdit` (`crates/ui/src/text_box.rs`), with egui's settings under the same names. **Use it, never
`egui::TextEdit`.** For a text without Hebrew or Arabic it is egui's own box and nothing else. For the others it
wraps egui's box, without a fork:

- **Layout** (`bidi::editable`). The text is drawn in visual order, and egui is given one glyph a character in the
  order they are read, each with the place it is drawn at. The letters of a ligature share its width; a mark
  has none.
- **Keys** (`caret.rs`). Left and Right go where they point, one character as it is drawn; with Ctrl (Alt on
  macOS) to the side of the next word. Home and End are where reading starts and ends. The wrapper works out the
  place and hands egui a selection to make. A key that follows a change of the text in the same frame waits for the
  next one, when that text is laid out.
- **Where the direction changes** a place of the text is drawn at two spots. After typing, the caret is beside
  the character typed; after an arrow, beside the one crossed; after End, at the end of the line.
- **Mouse.** A click takes the nearest side of the character under it, two clicks its word, three its line; a drag
  goes on by the same unit.
- **The text** is stored, copied, cut, pasted, deleted and undone by egui, in the order it is read.
- **Formulas and scripts** (`bidi_code.rs`, `.code_editor()`, `.code(…)`). The syntax stays from left to right.
  Each string, quoted or bracketed name, bare name and comment is in its own direction, its quotes and brackets
  where the syntax puts them. In M, brackets that hold a record are syntax.
- **Accessibility.** The value and the selection are in the order the text is read; each row has the direction
  of its paragraph and the place of each character.

The order follows the Unicode bidirectional algorithm ([UAX #9](https://www.unicode.org/reports/tr9/)).

## Parity checklist: page.html → egui (desktop and browser)

Status: ✅ done in egui · 🟡 partly · ❌ missing · ➖ not applicable / not wanted. The browser
column is the egui app in the browser (phase 1); where it differs from the desktop, the
difference is the shell's.

### Header and chrome

| page.html feature | desktop (egui) | browser (egui) | Notes |
|---|---|---|---|
| Brand logo and name | ✅ title row (painted mark) | ✅ | design.md: the mark drawn from `bicraft-icon.svg` |
| Source path (RTL-clipped), format/kind pill | 🟡 file name + format pill | 🟡 | the path is the name's tooltip, not RTL-clipped |
| `rev N` pill, unsaved `● model` / `● report` pills | ✅ title row | ✅ | one "Unsaved changes" / "Saved" pill; `rev N` with the developer option only |
| Last command pill (✓/✕ id, flash, time) | ✅ status bar: the action in words, 6 s, its time and error in the tooltip | ✅ | ids with the developer option |
| Snapshot version pill (newer format) | ✅ "Newer server" in the title row | ✅ | |
| Document title `● file` | ✅ window title | ✅ `document.title` | the shared `App::window_title`; the browser shell sets `document.title` |
| Connection state (connecting, live, offline · retrying in N s) | ✅ status bar pill | ✅ | |
| "Open in Power BI Desktop" button (token, busy, messages, unsaved warning) | ➖ Home's command | ✅ title row | `bicraft-cli view` and `mcp --view` |
| Download of the saved file (server mode, unsaved warning) | ➖ | ✅ title row | server only |
| Role (reader/editor) | ✅ status bar | ✅ status bar (`view.role`) | |
| Favicon | ➖ window icon ✅ | ✅ | `/app/` carries the viewer's two icons (a test keeps them equal) |
| View switch (Report, Model, Validation) | ✅ view rail at the left edge (Report, Data, Model, DAX query, TMDL; `view_rail.rs`; validation is the Problems pane) | ✅ the same rail | the status bar's view icons gave way to it (2026-12-02); the ribbon's Modeling tab keeps its commands in every view; `ui.set {"view": …}` on the control channel |

### Report tab

| page.html feature | desktop | browser | Notes |
|---|---|---|---|
| Page tabs (active dot, hidden pages dimmed, issue counts, 500 cap, truncated note) | ✅ page tabs at the bottom (the only page navigator) | ✅ | also edits: add, rename, duplicate, delete, hide, type, drag to reorder ([desktop.md](desktop.md)) |
| File view: New, Open, Recent, Info, Save, Save As, Export (convert, PNG, compare) | ✅ | ✅ (Browse = workspace files) | not in page.html; commands through the source (see "Editing from the window") |
| Several files open (document tabs) | ✅ up to 8 | ✅ up to 8, each a document view of its own on the server (parallel) | "Document tabs in the browser" |
| Page change sends `page` when interactive; "Follow active page" otherwise | ✅ sends `page` | ✅ both | follow mode: `--read-only` |
| Rendered mode (theme, data, wallpaper, page background, images) | ✅ bicraft-render | ✅ | the same renderer as `bicraft-cli render` |
| Wireframe mode (type icon, title, fields per role) | ➖ | ➖ | dropped 2026-12-23: it dates from before the renderer |
| Page info (size, visual count, theme name, hidden, top-500 note) | ❌ | ❌ | |
| Visual selection → details panel (issues, fields, data preview 30 rows, position, identity, group members, raw JSON) | partly: the Build pane (type, fields by well) | partly: the same | the egui app edits the fields (Build and Data panes, drag and drop, below); position is in Format visual's Size and position card, issues in the Problems pane; data preview and raw JSON are not shown |
| Field editing: Data pane (tables, columns, measures, hierarchies, folders, search, hidden toggle), Build pane (type picker, wells, aggregation, ×), drag and drop to wells and onto visuals | ✅ | ✅ | not in page.html; every edit an engine command (`visual.bind`, `visual.unbind`, `visual.move_field`, `visual.set_aggregation`, `visual.set_type`); readers read-only |
| Format visual (the Build pane's second sub-tab, ROADMAP M11.22): Visual and General cards (title as free text, subtitle, effects, header icons, tooltips, properties; axes, legend, data labels, data colours, card, table, slicer and image cards by type), search, on/off switches, Reset to default | ✅ | ✅ | not in page.html; every edit an engine command (`visual.set_title`, `visual.format`, `visual.axis`, `visual.tooltip_page`, `image.set`), values read with `visual.props`; the Visual ribbon tab's Format button opens it; no Format visual tab for readers |
| DAX formula bar: `Name = <DAX>` of the selected measure, calculated column or calculated table, colours, expand, Enter / Esc, autocomplete, signature help, live check | ✅ | ✅ | not in page.html (it shows a measure's DAX read-only in its details); commits through `measure.set`, `column.set`, `partition.set` + `table.rename`, `measure.add`; checks through `dax.validate` on the document's source; readers read-only |
| Canvas editing: select (click, Ctrl+click, rubber band, Ctrl+A), drag to move, eight resize handles, smart guides and Grid snap, arrow keys, align and distribute, layer order, group, copy, paste and duplicate across pages and documents | ✅ | ✅ (the browser's clipboard, an in-app fallback) | not in page.html; one engine command per gesture (`visual.move`, `visual.align`, `visual.order`, `visual.group`, `visual.copy`, `visual.paste`, `visual.duplicate`); readers select and copy only |
| Page panel (page props, visuals with issues, all visuals) | ❌ | ❌ | |
| Change flash on visuals that changed | ✅ | ✅ | another caller's changes only |
| Fit page / fit width | ✅ (View › Page view, status bar) | ✅ | page.html fits the width of its stage |
| Resizes without rebuilding | ✅ re-render at size and DPI | ✅ | |

### Interactions

| page.html feature | desktop | browser | Notes |
|---|---|---|---|
| Slicer item click, Ctrl+click, Select all | ✅ | ✅ | same hit map |
| Dropdown slicer popup | ✅ | ✅ | |
| Scroll bars of tables, matrices, multi-row cards, slicers and chart categories (thumb, track, wheel, keys; role `scrollbar`) | ✅ | ✅ | page.html since 2026-12-18 (#35, G165): every one, its column, bar and combo charts' categories and a waterfall's breakdown steps included (in high contrast the server draws from the positions `s`); a waterfall breakdown's Fluent 2 bar and the grid of small multiples, by rows of panels through every multiple (windows past the snapshot's rows read through the view's `rows` interaction), since 2026-12-21 |
| Slicer items as check boxes or radio buttons, walked from the keyboard (Ctrl+Right, arrows, Space, Ctrl+Space, Escape) | ✅ | ✅ | page.html since 2026-12-18 (G175): `role` `checkbox` / `radio`, `aria-checked`, `aria-posinset`, a group named after the slicer, the live region says the new state |
| A chart's points walked from the keyboard (Ctrl+Right, arrows, Home, End, Enter, Ctrl+Space, Escape) | ✅ | ✅ | page.html since 2026-12-24 (G315): a line chart's categories one by one, then its analysis lines, forecasts and anomalies, which the app does not walk |
| Between / before / after popup (Apply, Clear, Enter) | ✅ | ✅ | |
| Relative date popup | ✅ | ✅ | |
| Text slicer popup | ✅ | ✅ | |
| Data-point select / Ctrl / background clears | ✅ | ✅ | |
| Selection dimming and cross-highlight drawing | ✅ | ✅ | |
| Page navigator, action buttons (page, back, apply/clear slicers) | ✅ | ✅ | |
| Tooltips (rows of the point, highlighted value) | ✅ | ✅ | |
| Edit interactions mode (Filter / Highlight / None icons per target, live preview, Esc) | ✅ | ✅ | not in page.html; the same frames in both shells (`the_mode_draws_the_same_frames_in_both_shells`); docs/dev/desktop.md "Edit interactions" |
| Error toast of a refused action (6 s) | 🟡 red bar `✕ reason` | 🟡 red bar | stays until closed |
| Escape closes popup / clears selection | 🟡 popup only | 🟡 | |
| Read-only viewer (`--read-only`, no token) | ➖ | ✅ no hit regions | as page.html |
| Drill: header icons on hover (up, drill mode, next level, expand all; on a selected point with drill mode off, drill down on that point; a matrix with hierarchies on Rows and Columns, "Drill on" Rows / Columns), right-click Drill down / up / Show next level / Expand to next level | ✅ | ✅ | page.html too: the header icons (buttons on hover or keyboard focus, labelled, greyed from the drill state; `drillHead`, `drillOn`) and the data point menu on right click, Shift+F10 or the context-menu key (`ctxMenu`: menuitems, arrows, Escape back to the visual) |
| Matrix +/− and Expand / Collapse > Selection, Entire level, All | ✅ | ✅ | page.html: the +/- buttons and the menu's Expand / Collapse entries (Selection from a member's +/-) |
| Drillthrough (right click > Drill through, Drillthrough buttons, Back) | ✅ | ✅ | page.html: the menu's Drill through to each page; cross-report: the other report opens in a tab and is filtered, in `bicraft-cli view` the viewer opens it in its session (a viewer that cannot says which report to open; docs/dev/view-snapshot.md "Cross-report drillthrough") |
| Show as a table, See records (right click on a point) | ✅ | ✅ | page.html: the menu's entries (`show_table`, `records` in a dialog) |
| Report-page tooltips (the page drawn small under the pointer) | ✅ | ✅ | page.html: the tooltip page drawn by the server (`GET api/drawn/<page>`) after `view.interact tooltip`, kept per point until the state changes; a served workspace's viewer too (`GET …/view/api/drawn/<page>?v=<view>`, the view's own snapshot) |
| View as (Modeling › Security › View as: None, Other user, roles, OK; "Now viewing as" banner, Stop viewing) | ✅ | ✅ | not in page.html; `view.interact` view_as, view state (docs/dev/view-snapshot.md "View as"); readers too (`crates/ui/src/tests/view_as_ui_tests.rs`) |
| Banner of the server's model roles (a reader under `model_roles`: "Model roles applied by the server: N", lock icon, no way to lift them, announced once, focusable) | ✅ | ✅ | page.html too (`renderRoles`, its own polite live region); from the snapshot's `view.model_roles` (docs/dev/auth.md "Model roles"); `crates/ui/src/tests/view_as_ui_tests.rs` |
| Bookmarks, matrix points, scatter and waterfall points | ✅ | ✅ | what is left of clicks on points: gaps.md G29 |

### Model tab

| page.html feature | desktop | browser | Notes |
|---|---|---|---|
| Header: name, culture, counts, invalid measures, truncated, legend | 🟡 | 🟡 | |
| Model diagram: layered table cards, relationship lines (cardinality, direction, inactive), pan/zoom/fit | ✅ (`diagram.rs`, `model_view.rs`) | ✅ same code | `→` in tooltips and lists (fonts: see above) |
| Table cards: columns/measures, types, calculated, hidden, "show all" | ✅ | ✅ | headers semibold (Selawik); invalid measures with the wavy underline, under the name |
| Side panel: model, invalid measures, tables; table/column/measure/relationship details, DAX expression, diagnostics | ✅ details panel | ✅ | "Mentioned in measures" is a text search, not the dependency analysis |
| Change flash on tables and measures | ✅ | ✅ | a measure lights its table |

### Validation tab

| page.html feature | desktop | browser | Notes |
|---|---|---|---|
| Model card: status, invalid objects with diagnostics | ✅ Problems pane | ✅ | |
| Click jumps to the model object | ✅ | ✅ | |
| Report card: status, error and warning counts, issues | ✅ Problems pane | ✅ | |
| Visual issues card (sorted, click jumps to the visual) | ✅ | ✅ | errors first |
| Truncated notes | 🟡 | 🟡 | |

### Global

| page.html feature | desktop | browser | Notes |
|---|---|---|---|
| Live updates (SSE, inline snapshots, refetch) | ✅ (watcher / SSE) | ✅ (EventSource, inline used) | |
| Reconnect with back-off | ✅ 0.5–5 s | ✅ 0.5–15 s | |
| Language: chrome FR/EN from the browser; generated text from `ui.strings` | ✅ chrome from `--lang`, the settings or the OS, any catalogue file ([translating.md](../dev/translating.md)); visuals from the snapshot | ✅ chrome from the settings or `navigator.language` | |
| Light and dark themes (`prefers-color-scheme`) | ✅ design tokens, light by default, toggle kept | ✅ | the app's choice, not the OS's (design.md §8); page canvas colours are the report's |
| Empty states (waiting, no report, no pages, no model, snapshot error) | 🟡 | 🟡 | no report (a `.bim`) and no pages ✅ as page.html, without an error bar; snapshot error still the red bar |
| Remembered tab and display mode (`localStorage`) | ✅ settings file (tab, theme, ribbon) | ✅ `localStorage` (UI preferences only, see "Browser storage") | |
| Hostile-input caps (500 visuals, 300 tables, 1500 relationships, virtualized lists) | ✅ renderer caps | ✅ | |
| Narrow / mobile layout (≤ 860 px stacks the panels) | ✅ | ✅ | the panes open over the page, one at a time; under 600 px, and on a phone on its side, [the phone's frames](desktop.md#on-a-phone-2026-12-30) |
| Touch | ➖ | 🟡 a tap that opens a visual, a finger slid along it, two fingers, a drag, two taps and a swipe on a reader's page | tried in Chromium with emulated fingers, on no real phone (G1281, G1283) |
| Accessibility: roles, `aria-*`, keyboard focus on visuals (Enter/Space) | 🟡 AccessKit tree, every control named (EN, FR); Ctrl+F6 sections, Tab inside a section, modal dialogs that give the focus back, the focus ring (docs/dev/desktop.md "Keyboard navigation") | 🟡 the same code; eframe drops the accessibility tree, so the page holds the window in words (Screen readers) | each visual is a Tab stop |
| Keyboard: Escape; Ctrl+O; the command palette (Ctrl+Shift+P, or the title row's search); the registry's shortcuts (Ctrl+M, Ctrl+Z, Ctrl+Y, Ctrl+N, Ctrl+Shift+S, Delete, F5 Refresh or Reload) | ✅ | ✅ F5 kept from the browser; New is Alt+N (browsers keep Ctrl+N) | M11, "Keyboard in the browser" |
| Errors never crash the page | ✅ | ✅ | |

### Known gaps of the egui app itself (both shells)

- Fixed in phase 2, step 1: the fonts (Selawik with semibold and bold, `→` and the viewer's
  symbols, identical in both shells), the red "no report in this file" bar of a model-only
  `.bim` (the Report tab now shows the viewer's empty state; Model and Validation work), the
  straight invalid-measure underline (now wavy).
- Decided 2026-11-04: the page canvas uses the bundled faces only in both shells
  (`bicraft_ui::pages::font_book`, Selawik), so the desktop draws the browser's pixels (tested:
  `pages_use_the_bundled_fonts_everywhere`, the render thread against the browser's synchronous
  path). `bicraft-cli render` keeps the system's fonts plus `BICRAFT_FONT_DIRS`, for comparisons with
  Power BI Desktop. The symbols (`✓`, `✕`, `⚠`…) come from a bundled Noto Sans Symbols 2 subset
  in both shells.
- Since 2026-12-22 (G43) a character no bundled face has (Chinese, Japanese, Korean, Thai, Hindi,
  Arabic, Hebrew…) draws with a font of the computer on the desktop, and in the browser with one
  its server sends ([Characters the bundled faces lack](#characters-the-bundled-faces-lack-2026-12-22-g43)).
  Text in the bundled faces' characters keeps the same pixels in both shells.
- The look is DeckCraft's design system with BIcraft's amber accent ([design.md](design.md)):
  title row, tab row and ribbon card, status bar, light by default with a kept dark toggle.
- The ribbon is built from the engine's command registry (ROADMAP M11): every ribbon-placed
  command is a button of its tab and group (Home, Insert, Modeling, Design, Analyze, View, Optimize, and the
  contextual Format, Visual, Table and Measure tabs), greyed with the session's reason; menu-placed ones
  are in the right-click menus. The browser links no engine: both shells compile the same table,
  `crates/ui/src/registry_table.rs`, generated from `bicraft_engine::COMMANDS` and checked by a
  test, and read the enabled state from the snapshot (`commands.disabled`, computed by the
  server's session), so their ribbons are the same (tested:
  `the_ribbon_tabs_draw_the_same_frames_in_both_shells`).

### Browser-only differences (by design, from the shell's capabilities)

- The File view has no Connect, servers or Quit (no
  file dialog; the file and the server are the page's); Ctrl+O opens the File view's Open; files
  dropped on the canvas are ignored (no paths in a browser). Everywhere else the two shells draw the same frames.
- The File view: Open lists Recent and Browse (the server workspace's files on `bicraft-cli serve`;
  nothing on `bicraft-cli view`), no Servers; Export and Save As take a workspace-relative name instead
  of the Save dialog; New creates the project at the workspace's root; no From a template (.pbit) tile (the
  built-in templates are there).
- `bicraft-cli view` runs no engine command: its page opens as the viewer
  ([its page](#the-page-of-bicraft-cli-view)).
- Keyboard reservation: New is Alt+N instead of Ctrl+N, shown in its tooltip and palette row
  ("Keyboard in the browser").
- Exports (M11.21, G53): a visual's Export data and File › Export's Export to PDF, Print, Render
  to PNG, Document the model, Convert and Redact a copy ask for no file name: on `bicraft-cli serve` and `view`
  (`Shell::view_exports`) the app sends them as `Request::Export` to the tab's view, the server
  runs `visual.export_data`, `report.export_pdf`, `report.render`, `model.document`, a
  conversion or a redacted copy of the saved file under that view's own state (its slicers, View as, a reader's
  model roles) and offers the file to that view only, and the shell fetches it
  (`GET …/api/download/<id>?v=<view>` with the view's token, 64 MB at most) and saves it as a
  download through a `blob:` link, all in Rust over `web_sys` (no handwritten script): readers
  export as editors do, within the report's Export data setting, and nothing is written into
  the workspace ([server-mode.md](../dev/server-mode.md), "Exports from the viewer"). Print's PDF is
  shown as an `application/pdf` blob in a hidden frame whose `print()` runs once it loads (the
  browser's print dialog; downloaded when the frame cannot be set up, when the browser refuses
  the print, as WebKit does, or when the PDF has not loaded in the frame after 10 s). Convert and Redact a
  copy download a PBIX, a PBIT or, for a project, a ZIP of its folder. A reader under model
  roles gets no model documentation, no converted file and no redacted copy (each holds what
  its roles hide), told why. A refusal is said in the dialog, translated. Save a copy as still
  writes its file in the server workspace under the name typed, with the server's path rules,
  and makes it the open file, so it is an editor's and is not a download. The browser without a server
  view and the desktop keep their former paths: the desktop writes where its Save dialog says,
  and its Print opens the PDF in the operating system's PDF application.
- Insert › Image and the page format's images (M11.20): no file dialog, so the image is one of
  the server workspace's image files (uploaded with `PUT /w/<id>/files/<file>`), picked in a list
  and read by the server under the workspace's path rules (`image.add {path}`); on `bicraft-cli view`
  there is no workspace and the status bar says so. The desktop sends the file's bytes instead
  (`image.add {data}`), so the same command and the same stored resource result. A web URL
  button opens a new browser tab (the desktop: the system's browser).

## Phase 2

1. ✅ (`feat/ui-core`, 2026-11-04.) The UI moved into `crates/ui` (`bicraft-ui`), with the two
   shells as thin apps: native (`apps/bicraft-desktop`: files, threads, the engine, ureq, the
   settings file, registration) and web (`apps/bicraft-web`: driven source, `document.title`).
   The app takes a `Shell` (capabilities, source start, file dialog, preferences store, title
   setter) instead of showing File-menu items that make no sense in a browser. Same fonts in
   both shells, the `.bim` fix, the favicon of `/app/`, the wavy underline; a test proves the
   two shells draw the same frames.
2. Close the parity gaps above, in order of use: header (source, revision, unsaved, last
   command, connection), visual details panel (selection, fields, data preview), validation jumps and
   visual issues, open-in-Desktop and download (`Shell::open_in_desktop`, `Shell::download`; both
   done 2026-12-23, the wireframe mode dropped), remembered UI preferences in the browser (a `PrefsStore` over
   `localStorage`, never tokens), narrow layout, accessibility of the page's visuals.
3. Run the interaction oracle on the egui path: the desktop test that compares a click's result
   with page.html's action (`slicer_and_data_point_clicks_match_the_viewer`) extended to every
   row of the interaction table, plus a headless-browser smoke test of `/app/` where a browser
   is available (wasm-bindgen-test, or Edge/Chrome headless with WebGL via SwiftShader).
4. Make `/app/` the default (`/` redirects, `--ui html` keeps the old page for a release): done
   2026-12-23. Left: remove `page.html` and its tests, in a later version.
