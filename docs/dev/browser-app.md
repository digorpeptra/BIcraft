# The browser app and the phone

How the interface is built for a browser, served and kept small, and what it does on a phone. What it shares with the desktop window is in [interface.md](interface.md); what its user sees is in
[the browser app](../browser.md).

## In the browser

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

What the viewer server checks and answers is in [The viewer server](viewer.md#the-viewer-server).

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
- **A tab whose view the server closed asks for another**, and what its person does meanwhile waits for it (`Browser::there`): without a view, a command would go to the workspace's session, on another file. One that changes or saves the file is refused when the view that went held unsaved edits: they are offered first. Test: `what_is_done_while_a_file_opens_again` (`apps/bicraft-cli/tests/browser_control/tabs.rs`).
- Tests: `browser_tabs_show_different_files_at_once`, `the_servers_view_limits_show_in_the_tab_strip` (`crates/ui`), `document_views`, `a_hidden_page_releases_the_views_it_holds`
  (`apps/bicraft-web/src/protocol.rs`), `crates/mcp/tests/http_docviews.rs`.

### Several windows side by side

A browser opens six connections to a server over HTTP/1.1, every tab and window together, and an event stream holds one for as long as its page is open. The pages of a server therefore share
**four places** for their streams (`apps/bicraft-web/src/places.rs`, and the same names in the HTML page), which are locks of the browser (Web Locks): a page that is closed or fails gives its own back.

- **A page without a place looks every two seconds** (`Browser::look`): it opens a stream until the server's first word, which names the state of the view (`at`, `snapshot_event_with`), and reads the snapshot only when it has another one. `at` is null while data is still to come. Each time it looks for a place too.
- The stream of a page's control channel takes the fifth place, or another. A page that finds none is not worked by an agent until one is free.
- A page nobody sees has no place: the app says now and then that it is there, the HTML page looks every 45 seconds.
- A page over plain HTTP from another computer has no locks: nothing is shared there, as before. HTTP/2, which a proxy in front of `serve` gives, has no such limit of connections.
- A server lets go of a stream as soon as its page has closed it: `serve` within a quarter of a second, `bicraft-cli view` and the control channel within a second.
- Tests: `six_windows_side_by_side` (`apps/bicraft-cli/tests/browser_control/tabs.rs`), `a_look_says_whether_there_is_something_new` (`crates/mcp/tests/http_viewer/live.rs`), `a_closed_page_gives_its_stream_back_at_once`, `a_page_that_went_gives_its_place_back_at_once` (`crates/view/tests`).

### A window nobody touches

eframe asks for the browser's next frame at each frame, drawn or not. `boot.js` holds these back once nothing was drawn for a second, and gives ten a second: enough for the app to see that a drawing is due. A hand on the page, an answer of the server
(`Link::with_notice`) and a drawing give all of them again at once (`bicraftAwake`). Test: `a_page_open_for_days` counts them.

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
