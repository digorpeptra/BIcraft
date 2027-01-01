# The desktop app (`bicraft`)

`bicraft` is a native app that reads and edits reports, for Windows, Linux and macOS. It opens a `.pbix`, `.pbit`,
`.pbip` (or a project folder) or `.bim`, or connects to a BIcraft server, and shows the report
the way the live viewer does: same drawing, same slicers and cross-filtering, same results. It
uses no web engine: no browser, no Edge, no WebView2. The window is [egui](https://github.com/emilk/egui)
over wgpu (DirectX 12 on Windows, Vulkan or OpenGL on Linux, Metal on macOS), like DeckCraft, or
over OpenGL where wgpu cannot start ([Building and distribution](#building-and-distribution)). The pages are drawn
by `bicraft-render`, the pure-Rust port of the viewer's drawing that `bicraft-cli render` uses
([render.md](render.md)).

The UI itself lives in `crates/ui` (`bicraft-ui`), shared with the browser app
([webui.md](webui.md)); `bicraft` is its native shell: the worker-thread sources (an
engine session for local files, the blocking HTTPS client for servers), the file dialogs
([without a modal loop](#file-dialogs)), the settings file, `--register` and the icon.

Clicks on a page change the reader state only (`view.interact`). The page tabs and the File view
edit and save through engine commands (`page.*`, `file.save`, `file.save_as`, `file.convert`,
`report.render`, `file.diff`, `project.new`; `crates/ui/src/actions.rs` lists them): on the
desktop's engine session for a local file, through the workspace's MCP endpoint
(`run_command`, editors only) on a server. Every engine command can be run
from the window: the ribbon, a menu or the command palette ([below](#the-window)).

```text
bicraft                                      # the start screen: Open, Connect to server
bicraft Sales.pbix                           # a file (or Sales.pbip, a project folder, model.bim)
bicraft Sales.pbip --lang fr                 # French UI and French generated text in visuals
bicraft --server https://bi.example.com --workspace sales   # a server (token below)
bicraft --register                           # Windows: Start menu entry and Open with (per user)
bicraft --unregister
bicraft Sales.pbix --renderer gl             # draw the window with OpenGL (also BICRAFT_RENDERER=gl)
```

## The window

The window follows DeckCraft's design system with BIcraft's amber accent ([design.md](design.md)):
a title row, a tab row over a ribbon card, the view rail at the left edge, the page on its canvas with the
page tabs, a status bar.
Light by default; dark from the title row's moon, high contrast from the arrow beside it, kept in the settings.

- **Title row** (`crates/ui/src/title_row.rs`): the BIcraft mark, then Save (with an amber dot, and
  "unsaved changes" in its name, while there are any), Undo (its arrow has History) and Redo; in
  the middle the file and its pills: the format (`PBIX`, `PBIP`…), and "Unsaved changes" with
  an amber dot (its tooltip names the model, the report and Power Query) or "Saved"; at the right the light/dark toggle (its
  arrow has Light, Dark and High contrast), Settings, which opens the options, and the search button
  (the command palette). The reading views have neither Save, Undo, Redo nor Settings. "Reload the
  file", which re-reads it, is in File › Info and on F5 when the file is neither a PBIP project nor
  a PBIX (else F5 is the model's Refresh).
- **View rail** (`crates/ui/src/view_rail.rs`, 2026-12-02): a narrow `chrome` strip at the
  window's left edge, under the ribbon and beside the formula bar, the canvas and the page tabs,
  with one icon button per view, top to bottom: Report, Data, Model, DAX query and TMDL (the
  Validation view became the [Problems pane](#problems-pane-g209-2026-12-21), 2026-12-23). The view shown has a `selected` fill and an accent bar on its left edge, so it does
  not rest on colour alone; each button has its tooltip and an accessible name (`Model view`,
  `Vue modèle`) with its selected state. Ctrl+F6 reaches the rail after the ribbon; Tab
  moves along it and Enter or Space shows the view. The rail is the way to switch views:
  the status bar no longer has view buttons, and the ribbon's **Modeling** tab (the former Model
  tab, its commands unchanged) no longer switches to the Model view, so its commands (Manage
  relationships, New parameter, View as…) are there in every view. The Insert and Design
  tabs still show the Report view, as their groups act on it; the Data view has no ribbon tab of
  its own (G127): the rail shows it, with Home and its contextual Table tab. The control
  channel's `ui.set {"view": …}` switches views by name as before.
- **The ribbon is the command registry** (ROADMAP M11, [commands-ui.md](../agents/commands-ui.md)): the tab
  row has File, Home, Insert, Modeling, Design, Analyze, View and Optimize, then the
  contextual **Format** and **Visual** (a visual selected on the canvas), **Table** (a table or column selected in
  the Model view, a table shown in the Data view) and **Measure** (a measure selected) tabs. Every
  engine command the registry places on a tab is a button of its group there or an item of one of
  the group's menus (`crates/ui/src/ribbon_layout.rs` says which, and in what order), with its
  label in the app's language, its code-drawn icon and a
  tooltip (one sentence saying what it does, then its shortcut; its id too with Options ›
  Diagnostics › "Show command ids and revision numbers", which also adds `rev N` to the title row
  and shows ids in the status bar); each group has its name under it. A command whose
  work a pane or a dialog does opens that pane or dialog, not a form. In a
  window too narrow for a tab, its groups whose buttons open no menu become one button each, the
  last first, which shows them below; what is still wider keeps its last groups behind an arrow. A command the session cannot run now is greyed and
  its tooltip says why (the snapshot's `commands.disabled`, the reasons `Session::command_enabled`
  gives, plus the reader role on a server). A click runs the command on the document's source;
  one that needs values opens its parameters form with what the selection gives (the page shown,
  the visual, the table, column or measure); a read command shows its answer in a window: a
  grid for lists of records (a click on a header sorts, Copy as TSV), a key/value tree for
  objects, a JSON toggle with Copy JSON, Close. Model properties
  and Interaction settings open Options at their page, Theme colors and Text classes open Customize
  theme at theirs, Change sources its form; New visual adds a stacked column chart where the page is
  free and selects it; Remove unused lists the unused objects with a box each before it removes
  any. No key acts on what is behind an open dialog. The registry's shortcuts work outside text fields, dialogs, the palette and forms:
  Ctrl+M New page, Ctrl+Z / Ctrl+Y Undo / Redo, Ctrl+N New model, Ctrl+Shift+S Save as, Delete
  the selected visual (not while a control has the focus), F5 Refresh on a PBIP project or a PBIX (else
  Reload); a table's right-click "Refresh data" (Data pane, model diagram) refreshes that table
  and what reads it, its answer window shows a spinner, then the per-table results.
- **Where the commands are** (G127, Desktop 2.160's places): a button is where a Desktop user looks
  for it. The Power Query editor's commands are in the editor's own window, not on the main ribbon:
  Export results on its Home tab, Column profile and Query dependencies on View, Column from examples and Invoke custom function on
  Add column, Diagnose step and View native query (also in a step's menu), Start and Stop
  diagnostics on its **Tools** tab, Format next to the formula and in the
  Advanced editor, New query, rename, groups, Move to group and Enable load in the queries list
  and its menu. Transform data and Refresh are on Home ›
  Queries, each with a menu: Refresh's has Refresh schema, Transform data's has Data source
  settings, Change sources and **Edit parameters** (a dialog of the model's parameters, each box labelled with its name, a list
  of allowed values or true/false as a drop-down; OK runs `parameter.set` with the values changed,
  one undo step, and a refusal stays in the dialog). The **Design** tab holds the themes and the page format (size, background, wallpaper).
  New, Edit and Delete partition are on a table's menu (Data pane, model diagram; BIcraft's own,
  Desktop shows no partitions). BIcraft's own stored data file and environment profiles are the
  Analyze tab's last group, **BIcraft deployment**. The commands the UI already runs by an
  interaction (M completion, signature and hover help as you type, M and DAX checks, a step's gear,
  the query preview) and the agent primitives (applied steps, add step, shared expressions, replace
  data, data sources and environment lists, report measures and translations lists, the current
  theme, re-bind and clear reference, fix queryRefs) have no button: the palette lists them.
- **Command palette** (Ctrl+Shift+P): every engine command, searchable in English and French by
  label, id and place, the recent ones first, each with its place (`Modeling › Relationships`) and
  shortcut, greyed with the same reason as its button. Enter runs it as its button does,
  Shift+Enter opens its **parameters form**: pickers of every object the command names (tables,
  columns, measures, hierarchies, partitions, calculation groups and items, queries, roles,
  cultures, report measures, relationships, pages, visuals, environment profiles), dropdowns,
  checkboxes showing the command's default, checked numbers, DAX and M editors, colour buttons, the Open, Save and folder
  dialogs for paths; `*` marks what is required, the form's button (named by its verb: Add, Create, Delete, Apply…)
  checks first, and the command's answer or
  error shows in the form. The ribbon's and menus' buttons open the same form when values are
  missing ([webui.md](webui.md), "Command palette and parameters forms").
- **Home**: Clipboard (Paste, Cut, Copy, Format painter), Data (Get data with Import table in its
  menu, Enter data), Queries (Transform data, Refresh), Insert (New visual, Text box), Calculations
  (New measure, Quick measure) and Share (Open in Desktop). Opening, recent files, servers and Quit
  are in File; Ctrl+O opens a file (`.pbix .pbit .pbip .bim`, native dialog), and so does dropping
  it on the window.
  A data file (CSV, Parquet, a database file…) opened or dropped goes to Get data when the model open can
  take it; with nothing open the window says to create a blank report first.
- **Insert**: Pages (New page, or New report on a model without one), Visuals (New visual; More
  visuals: import, manage, remove a custom visual), Elements, Sparklines and Visual projects
  (create, compile and package a visual).
- **Modeling**: Relationships (Manage relationships, whose dialog adds and edits them), Calculations
  (New measure, whose menu has Measures from a template and Find and replace in DAX; Quick measure,
  New column, New table with the refresh info table in its menu, New calculation group), Calendars
  (Mark as date table: the table, its date column and, under each column that cannot mark it, why,
  with Unmark on a table that is marked; New date table, which proposes to
  relate the first date column of each fact table), Parameters, Security (Manage roles, View as), Report
  measures (only on a report without its own model), then Translations and Value styles as menus.
- **Analyze**: Validate (Check, which opens the Problems pane; Best practices, Repair report), usage,
  storage, tests and BIcraft deployment.
- **View**: page view, mobile layout, Page options, **Show panes** (Filters, Bookmarks, Selection,
  Performance analyzer and Sync slicers, pressed while the pane is open), high contrast for the
  pages, the reading views, and the Language and Preview menus.
- **Visual**: Type (the Visualizations pane), Format and Analytics (their panes), Show (as a table,
  the records), the drill actions the visual has, Data groups. **Measure**: the measure's name,
  home table, format and decimals as controls.
- **Optimize** (G60, `crates/ui/src/optimize_ui.rs`): Pause visuals (a toggle) and Refresh all
  visuals, Optimization presets (Query reduction, Interactivity, Customize… opening File ›
  Options and settings › Query reduction), Apply all slicers (`report.add_apply_all_slicers`:
  an Apply all slicers button on the page shown, as Insert › Buttons inserts it) and the
  Performance analyzer button. While paused, a pure formatting change (a colour, a font size,
  bold) shows at once, the visual not pending, as Desktop 2.160 does; a change that needs a
  query waits. While paused, a
  banner over the views offers Refresh and Resume visual queries, the status bar says visual
  queries are paused (as Power BI Desktop 2.160.1151.0's does), and each visual with pending
  changes shows a strip at its top: a pause icon, the words "Pending changes" and Refresh visual
  (`visual.refresh`, also in the visual's right-click menu while paused), which evaluates that
  visual alone. A waiting visual shows no tooltip and no report-page tooltip is asked for. With
  the Apply button on each slicer (Customize; the Query reduction preset leaves it off, as
  Desktop 2.160 saves it), a slicer shows Apply at its bottom right,
  enabled while a change waits; with Apply buttons on the Filters pane, a basic card's clicks
  wait, marked "Not applied", for the card's Apply filter or for the pane's single Apply all;
  with the single Apply all, an advanced, Top N or relative card's Apply filter waits there too.
- **Design › Themes** opens the gallery of BIcraft's eight built-in report themes (BIcraft, Harbor,
  Orchard, Ember, Slate, Clear sight, Dusk, High contrast), each a swatch of its background, text
  and data colours, the report's theme ringed; a click installs it (`theme.set {builtin}`, a
  custom theme in the file). Below: Browse for themes (`theme.import`), Customize current theme
  (`theme.set_colors`, its form filled with the theme's data colours, background, foreground and
  table accent), Save current theme (`theme.export`), Custom theme JSON (`theme.set`'s form). The
  themes are BIcraft's own (`crates/visuals/themes/`), not Power BI's.
- **View › High-contrast colours** draws the report pages with the high-contrast palette (black
  page, white text, bright series colours; [render.md](render.md), "High contrast"): a view
  option of the window (`report_contrast` in the preferences), the file never changes. Choosing
  the High contrast app theme turns it on, Light or Dark off. When Windows contrast themes are on
  at start and no theme is stored, the window starts in High contrast with the pages in high
  contrast ([design.md](design.md) §8); on Linux the desktop portal's contrast preference counts
  the same, and a change of either while the app runs is followed. File › Export › Export to PDF
  has **High-contrast colours** (checked while the pages are shown in high contrast;
  `report.export_pdf {high_contrast}`).
- **Right-click menus** carry the menu-placed commands: a visual (Delete visual, Sort; a click on
  the page selects the topmost visual under the pointer, with a ring, and Escape clears it), a page
  tab (below, plus Open on this page), a model table (Rename, Delete, Delete hierarchy,
  calculation group or item), column, measure, relationship, and the diagram's background
  (Rename and Delete query, Delete role, Delete culture).
- **File** (the first tab, Alt+F): DeckCraft's Backstage over the whole window below the title
  row (Escape or Back returns). **Home**: New (a blank PBIP project, or one made from a `.pbit`
  template; a name, then the folder dialog), Open a file, Connect to server, and the recent files
  with a search box: format badge, name over folder (split as text, nothing is read from disk),
  the date last opened, Pin, Remove from Recent. **Open**: Recent, Browse (the Open dialog),
  Servers (the remembered ones, Connect). **Info**: format, size (a package's parts), revision,
  tables, columns, measures, pages, visuals, the validation summary and the unsaved state, with
  Check the file and Save, then New model, Import from a file, Licences and **Copy diagnostics**
  (the registry's other File commands; Copy diagnostics puts `about.diagnostics`' lines, BIcraft's
  version and build, the system, the kind of file open but never its path or names, and the app's
  shell, language and theme on the clipboard for a bug report). **Save** (Ctrl+S; a file never saved goes to Save As), **Save As**,
  **Export**: Save a copy as (the type picked in the Save dialog; the new file becomes the open one), Convert to PBIX / PBIT / PBIP (the saved file; the open one is not
  touched), Export to PDF, Print, Render the page to PNG, the Export data setting, Compare with another file (the diff as text),
  Redact a copy for sharing and Document the model, each with the
  Save or Open dialog and its output (what was written, warnings). **Close** asks first when the
  file has unsaved edits. With nothing open the File view's Home is the start screen.
- **Document tabs** under the title row: several files at once (at most 8; each one is an engine
  session with its model and data, so the cap bounds the memory). The file name, an amber dot with
  unsaved edits, × (or a middle click) to close, `+` for the File view, Ctrl+Tab and
  Ctrl+Shift+Tab to switch; opening a file already open switches to its tab. Background files keep
  their source (watching the file) and their view state.
- **Report view**: Previous and Next page are in the status bar, beside `Page 2 of 7`. The page is scaled by its View › **Page
  view** (`page.set_display_option`, saved with the page): Fit to page (the whole page in the
  window), Fit to width (the page as wide as the window, scrolling down) or Actual size (100 %:
  one report pixel per point, scrolled both ways; the sharpest text when a large page is shown on
  a 100 % screen). The status bar's zoom overrides it for the window only: Fit page, Fit width,
  Actual size, Zoom out, a 10–400 % slider, Zoom in and the percentage. The page tabs at the bottom are the only page navigator (one place
  for pages, as in Power BI Desktop); the page on the canvas with a shadow.
  The page is rendered at the size it is shown and at the screen's DPI, so it stays sharp at any
  size. A new render runs on a background thread when the window is resized or the snapshot
  changes; until it is ready the last image stands in, scaled. Rendered pages are cached by
  snapshot, page and scale (8 at most). The image lands on whole device pixels at its own size (no resampling), and horizontal text sits on a whole pixel row.
  Below 1.75 device pixels per report pixel (a fitted page on a 100 % or 125 % screen) the
  page's upright text on opaque backgrounds is drawn with subpixel (ClearType-like, RGB)
  antialiasing, as Power BI Desktop's canvas draws it; at higher DPI it stays grayscale
  (`pages.rs`, docs/dev/render.md "Subpixel text"). The app's own UI text is egui's (grayscale).
- **Build and Data panes** at the right of the Report view, as Desktop's Visualizations and Data
  panes (`crates/ui/src/panes.rs`). **Data** lists the model's tables with their columns,
  measures (calculator icon), hierarchies and their levels, grouped by display folder; a search
  box filters it, the eye toggle shows hidden objects (dimmed). A right-click on a measure or a
  column: New measure, New quick measure, Rename, **Delete from model** (`measure.remove`,
  `column.remove`; refused while DAX uses it), Hide / Unhide; on a table also New column (in the
  formula bar), Delete from model (`table.remove`), Mark as date table (its dialog, for the date
  column) and, except on a calculated table, Incremental refresh. **Build** shows, as Desktop's
  Visualizations pane, the gallery of built-in types (fixed 30 × 28 cells, as many a row as the pane holds, each a small picture of
  the visual with its type's name as the tooltip, the common types first, scrolling above the
  wells): a click sets the
  selected visual's type (`visual.set_type`, its fields moved to the new type's roles) or adds a
  visual of that type (`visual.add`) when none is selected. Under it, one well per data role of
  the type (X-axis, Y-axis, Legend, Small multiples, Tooltips, Columns,
  Rows, Values…), each listing its fields with the aggregation of a column (Don't summarize, Sum,
  Average, Min, Max, Count…: `visual.set_aggregation`) and × (`visual.unbind`). **Drag and
  drop**: a field onto a well binds it there at the drop position (`visual.bind {role, index}`; a
  number column is summarized as its `summarize_by` says, Sum by default); onto a visual on the
  page, to that visual's default role (a measure or a number to the first value well with room, a
  column to the first grouping well), and selects it; a well's field onto a well moves or
  reorders it (`visual.move_field`), anywhere else removes it. The targets light up while
  dragging. A field's box, with a visual selected, adds it to the default role or removes it.
  Right-click a well's field: Rename for this visual (`visual.rename_field`), Move up and Move
  down in its well (`visual.move_field`, greyed at the well's ends), Remove field
  (`visual.unbind`, as its ×); on a value
  (measure or summarized column) **Show value as** › No calculation, Percent of grand total, and
  on a matrix Percent of column total / of row total (`visual.show_value_as`; the well then
  names it `%GT …`, `%CT …`, `%RT …`); on a category **Show items with no data**, a check that
  toggles the field's role (`visual.show_items_no_data`).
  Right-click a table, field or hierarchy: New measure, Rename (the report follows), Hide /
  Unhide. Each edit is one command, so Undo takes it back and the page re-renders. A reader's
  panes are read-only. The chevron collapses a pane; the closed panes share one 30 px rail at the
  window's edge, whose icons reopen them; open or collapsed and the widths are kept in the
  settings.
- **Selection pane** (ROADMAP M11.23, `crates/ui/src/selection_pane.rs`): Desktop's Selection
  pane, the rightmost of the right panes and closed until its rail icon (the layers) is clicked
  (open or collapsed and the width are preferences, `panes.selection`). It lists the page's
  visuals **front to back**; the members of a group sit under it, indented 12 px per level, with a
  fold chevron, and a group is listed by its display name. Each row's eye shows or hides the
  visual (`visual.set_hidden`: `isHidden`, a hidden group hides its members in the rendered page
  and the canvas no longer picks them). A click selects the visual on the canvas, Ctrl+click adds
  it or takes it out; a double click on a group (or the footer's Rename) renames it in place:
  Enter writes `visual.rename_group` (the group's `visualGroup.displayName`; PBIR has no display
  name for a visual, so a visual is listed by its title or its type), Esc cancels. The footer
  moves the selection forward or backward (`visual.order`), groups and ungroups it
  (`visual.group`, `visual.ungroup`), renames the selected group, and toggles **Tab order**: the
  rows then read flat in keyboard order, each with its `tabOrder`, and the two arrows send
  `visual.tab_order` (0, 1000, 2000… in the order listed). Every gesture is one command, so one
  undo step; folded groups, the tab-order mode and the text being typed are view state. A reader
  sees the list with the eye, rename and moves disabled. A row's right-click menu (or Shift+F10
  on the focused row; a right click selects the row) has Group (the selection, two visuals or
  more), Ungroup (a group) and Hide or Show.
- **Bookmarks pane** (ROADMAP M11.24, `crates/ui/src/bookmarks_pane.rs`): Desktop's Bookmarks
  pane, left of the Selection pane and closed until its rail icon (the pin) is clicked (open or collapsed
  and the width are preferences, `panes.bookmarks`). It lists the report's bookmarks in their
  saved order; a group's caption sits above its bookmarks, indented, with a fold chevron. A click
  selects a bookmark (Ctrl adds or removes), a double click or **Rename** edits it in place
  (Enter: `bookmark.set`, or `bookmark.rename_group` for a group; Esc cancels). The footer holds
  **Add bookmark** (`bookmark.capture`, the new name `Bookmark N`, one past the highest used),
  **View bookmark** (`bookmark.apply`: the captured page, hidden visuals and filters, one undo
  step), **Update bookmark** (`bookmark.update`), **Rename**, **Delete** (`bookmark.remove`, a
  group goes with its bookmarks), **Group** (`bookmark.group`) and **Ungroup**
  (`bookmark.ungroup`), the moves (`bookmark.set {index}` within the bookmark's group or the
  list) and Desktop's three options for the bookmark selected: **Data** (apply its filters,
  `suppressData`), **Display** (apply its hidden visuals, `suppressDisplay`) and **Current page**
  (go to its page, `suppressActiveSection`; off by default, as Desktop). A row's right-click menu
  (or Shift+F10 on the focused row) has Update, Rename, Delete, Group (the selected bookmarks
  when the row is one of them, else the row) and, on a group, Ungroup; on a bookmark also Data,
  Display and Current page (check boxes, checked as the bookmark applies them) and **All
  visuals** or **Selected visuals** (radio buttons: `bookmark.set {visuals: null}`, or the
  visuals selected on the canvas, greyed when none is). A bookmark is stored as
  the raw PBIR `bookmark` document (`report.bookmarks`) plus its `bookmarks.json`
  (`definition/bookmarks/bookmarks.json`, `report.resources`), so a file Desktop wrote keeps
  its order and groups. The pane's View writes the bookmark into the report (one undo step); a
  bookmark button or a bookmark navigator on the page applies it to the view only
  (`view.interact {action: "bookmark"}`, "Navigators" below).
- **Sync slicers pane** (ROADMAP M11.25, `crates/ui/src/sync_pane.rs`): Desktop's "Sync slicers"
  pane, left of the Bookmarks pane and closed until its rail icon (the link) is clicked (preferences,
  `panes.sync`). It lists the report's slicers page by page; a click selects one (Ctrl adds), and
  the footer holds the **group name** (typed), Desktop's **Fields** and **Filters** options and
  the **Synchronize** / **Unsync** buttons. Synchronize is `slicer.set_sync` with the selected
  slicers, the group name and the two options; it writes each slicer's `visual.syncGroup`
  (`groupName`, `fieldChanges`, `filterChanges`), kept verbatim in `visual_extra` and written back
  by the PBIR writer. Unsync is the same command with `group: null`. `slicer.sync_list` lists the
  slicers and the groups they form (the palette's "Synchronized slicers"). A reader sees the list
  with the buttons disabled. Each gesture is one command, so one undo step. A group name typed
  in another case joins the existing group under its spelling. What a group does
  (`crates/engine/src/slicer_sync.rs`): **Filters** on, a click on a slicer item, in the app
  (`view.interact`) as in the browser viewer (one state per viewer), reaches every slicer of the
  group on every page, so another page shown draws its synced slicer ticked and its visuals
  filtered; joining a group copies no selection (each slicer keeps its own until the next click
  in the group, as Desktop does for the files' selections when a report opens, interaction
  oracle rule 6). **Fields** on, a field bound, removed or moved on a slicer of the group
  (`visual.bind`, `visual.unbind`, `visual.move_field`, `visual.bind_hierarchy`, the Build
  pane's wells) goes to every slicer of the group whose Fields option is on, in the same command
  (one undo step; the answer's `synced` lists them).
- **Format visual** (ROADMAP M11.22, `crates/ui/src/format_pane.rs`): the Build pane has
  Desktop's two sub-tabs at its top, **Build visual** (the gallery and the wells above) and
  **Format visual**, where a visual is formatted, as in Desktop (the contextual Visual tab only
  keeps a **Format** button that opens this tab). The header row names the view shown at its
  left ("Build a visual" / "Format a visual", 13 bold) and puts the two icon tabs at its right,
  as Desktop. Format visual has the **Visual** and
  **General** groups of collapsible cards, a search box over the cards and their properties, an
  on/off switch in the header of the cards that have one and **Reset to default** at the bottom
  of each. General: **Title** (on/off; the text as free text; font, size, bold, italic,
  underline, colour, horizontal alignment: `visual.set_title`), **Subtitle** (the same keys:
  `visual.format {subtitle}`), **Effects** (Background with its colour and transparency, Visual
  border with colour, rounded corners and width, Shadow with colour and transparency, each with
  its switch), **Header icons** (on/off, background and icon colours), **Tooltips** (the tooltip
  page, Default or None: `visual.tooltip_page`), **Properties** (padding, alt text), **Reading
  direction** (not set, left to right, right to left, the language's: `page.set_direction`, [right-to-left.md](../dev/right-to-left.md);
  the page's own is on this tab with nothing selected, with the report's option **Turn for Power BI Desktop**,
  `report.turn_for_desktop`, and the names of the page's visuals Desktop still shows from left to right). Visual, by
  the visual's type: the cards are **generated from the visual catalog**
  (`bicraft_visuals`, the same objects and properties `visual.options` lists), so a type shows
  exactly the cards Desktop gives it: a column chart Legend, X-axis, Y-axis, Data labels, Data
  colours; a pie Legend, Detail labels, Data colours; a gauge Gauge axis, Data labels, Target; a
  table Values, Column headers, Row headers, Grid, Total, Subtotals; a slicer Slicer header,
  Items, Selection controls, Slider, Dropdown, Date inputs; a card Callout value, Category
  label, Card, Card title; a map Map controls, Map styles, Bubbles, Zoom; an image Image fit and
  Change image (its own static card). A card's title is the catalog's object name, normalised
  and translated; each row is one property of that object, shown only when the catalog gives it
  to the type, and written as `visual.format {objects: [{object, property, value}]}` (the
  color-valued properties as `{color: "#…"}`, the numeric enumerations, display units, as
  numbers). A type whose objects no card covers yet (script visuals, RDL, text boxes) points to Format visual's form, where any catalog property is written by name. The
  values shown are the visual's own
  (`visual.props`: each card's `{object, property}` sits in its `format.objects` list with the
  value written in PBIR form, `{color: "#…"}` and `{literal: "1000D"}`, so a switch, a list, a
  swatch and Reset to default read back what was written), then the snapshot's resolved
  formatting (theme included), then Desktop's defaults. Each edit is one command (undo takes it back): a switch, a list, a swatch of the
  colour popup (the theme's colours, the neutrals, a hex box) at once; text on Enter or when the
  box loses the focus (Escape keeps the old text); a number when it is let go. The colours
  Desktop formats conditionally have an **fx** button at the right of their swatch (a chart's
  Data colours › Colour, `data_color`; a table's or matrix's Values › Background and Text
  colour, `background` and `font_color`; a card's Callout value › Colour, `font_color`, and
  Category label › Colour, `category_color`; a chart's Data labels › Colour, `label_color`; in
  the General cards the Title's and Subtitle's Text colour, `title_color` and `subtitle_color`,
  and Effects › Background and Visual border › Colour, `visual_background` and `border_color`),
  and beside the Title's and Subtitle's Text box (`title_text`, `subtitle_text`: Field value
  only, the text from a text measure or column), marked (accent) when the visual has a
  conditional format there (`visual.props` `conditional`). The General cards' formats are one
  value for the whole visual (no series, even on a table). It
  opens the **Conditional formatting** dialog (`crates/ui/src/conditional_dialog.rs`): Format
  style (Gradient, Rules, Field value), for a table the series formatted, the field to base it
  on (the model's measures, or a column with its summarization: Sum, Average, Minimum, Maximum,
  Count; a field value takes any column, read through its first value), then the gradient's
  lowest, optional middle and highest colours, or the rules (operator `=`, `>`, `>=`, `<`, `<=`
  or between, one or two numbers, a colour, New rule, delete), or nothing more for a field
  value. A gradient's minimum, centre and maximum are the lowest / middle / highest value or a
  number, with "How should we format empty values?"; rules take a second condition ("and"),
  "is blank" and Reverse colour order; a table's format has Apply to (values, values and
  totals, totals). A table's or matrix's **Cell elements** card opens the **Data bars** (Show
  bar only, minimum, maximum, bar colours, axis, direction), **Icons** (rules with an icon
  each, icon layout, alignment, an icon set) and **Web URL** (the field) dialogs. A live
  **preview** draws five sample values with the format. OK sends one `visual.conditional
  {target, series?, apply_to?, rule}` (one undo step); **Remove conditional formatting** sends
  `rule: null`. A rule's bounds and a gradient's stops are a number or a percent; a gradient's Percentile stops are
  not offered (docs/gaps.md G54). A
  reader has no Format visual tab. `bicraft-cli ui ui.set '{"buildTab": "format"}'` shows it.
- **Analytics** (G56, `crates/ui/src/analytics_pane.rs`): the Build pane's third sub-tab, as
  Desktop's Analytics pane. It reads the selected visual's `analytics` from `visual.props` and
  shows one card per analytics kind the type has in the catalogue: X- and Y-axis constant lines,
  min, max, average, median, percentile, trend, forecast, error bars, and on scatter charts the
  ratio line and symmetry shading. A card has **Add** (error bars first need an upper or lower
  bound picked), each line with its Show switch, its options (value, series, colour,
  transparency, style, width, position, data label; for error bars bounds, relative, bars,
  markers, marker shape and, on line charts, the band) and **Remove**. Every edit sends one
  `visual.analytics` with the whole list (one undo step). A list entry BIcraft cannot express is
  shown as "Kept as written". A reader has no Analytics tab;
  `bicraft-cli ui ui.set '{"buildTab": "analytics"}'` shows it.
- **Theme** (`theme_dialog::pane`): the pane's fourth sub-tab edits the report's theme, whatever is
  selected: the sections of Customize theme with each setting under its label, Apply (one
  `theme.customize` with what changed) and Reset. A reader has none;
  `bicraft-cli ui ui.set '{"buildTab": "theme"}'` shows it.
- **Style presets** (`crates/ui/src/style_presets.rs`), over the Visual cards of a table or matrix:
  Default, Strong header, Banded rows, both, Compact rows, Spacious rows. Each is one
  `visual.format` of header, band and row spacing properties in theme colours; one replaces another,
  and Default takes them away. They are BIcraft's own looks, not Desktop's named ones.
- **Manage relationships** (`crates/ui/src/relationships_dialog.rs`): a click on a header sorts the
  list by it (again: from the last; a third time: the model's order), two lists keep one cardinality
  or one cross filter direction, and a row's menu holds Edit, Make active or inactive and Delete.
- **Formula bar** under the ribbon and beside the panes, which it does not move (two rows under 800 points) (`crates/ui/src/formula.rs`): it appears when a
  measure, a calculated column or a calculated table is selected: a click on a measure or a
  calculated column in the Data pane or on a measure in a Build well, the model diagram's
  selection, a double click in the diagram, or right-click **Edit measure** / **Edit formula**
  in the Data pane (these put the cursor in it). It shows `Name = <DAX>` in a monospace font with
  the DAX colours (keywords, functions, strings, numbers, table, column and measure references,
  comments), on one line or expanded (the chevron at the right), next to the object's home table
  and format (the Measure tab keeps the format string and the display folder; the gear opens the
  measure's properties). **Enter** or ✓ commits, **Shift+Enter** or **Alt+Enter** adds a line,
  **Esc** or ✗ cancels (an unedited bar closes). A commit is one engine command: `measure.set`
  with the expression and, when the name part changed, the new name (one undo step; the report
  follows the rename), `column.set` for a calculated column, `partition.set` for a calculated table
  (its new expression re-derives the columns, and a new name goes in the same command: one undo
  step); **New measure** (Home, Modeling, the Data pane's menu)
  opens the bar with `Measure = ` in the selected or first table and commits with `measure.add`.
  Ctrl+Z after a commit is the engine's undo: the bar shows the previous expression again. A formula
  someone else (another editor of the server's session, an agent) changed while it was edited here is not
  replaced unseen: the bar says so, **Enter** then replaces it and **Esc** shows it; the Power Query
  editor's Close & Apply does the same. While
  you type, **autocomplete** lists DAX functions (the engine's list, `dax.functions`), keywords
  (VAR, RETURN…), tables (`'Sales'`), columns (`'Sales'[Amount]`; after `'Sales'[` that table's
  columns and measures) and measures (`[Total]`; after `[` the measures, and the home table's
  columns in a calculated column): ↑ ↓ choose, Enter or Tab insert, Esc closes the list,
  Ctrl+Space opens it. Inside a function's parentheses its **signature** shows under the cursor,
  the argument being typed underlined. A moment after typing stops (0.35 s) the text is checked
  with `dax.validate {kind}` through the document's source (local, a server, the browser alike;
  typing never waits for it): the first error is underlined with a wavy line and its message, line
  and column are shown under the bar; a refused commit says why there too and keeps the edit. As in Desktop,
  invalid DAX is committed all the same (`force`: the measure, column or table keeps its new
  expression) and the error stays under the bar ("Saved with an error: …"). A click away from the
  bar (the canvas, the panes) commits the edit, and so does picking another measure or column
  while one is edited; a click on the bar's own buttons does not (✗ still cancels). With the
  cursor next to a bracket, the bracket and its partner are marked (`(` `)`, `{` `}`, a reference's
  `[` `]`). **Ctrl+H** (or the bar's search button) opens a find and replace row under the editor:
  the matches are marked (letter case ignored unless **Match case**), Enter and Shift+Enter move
  between them, **Replace** and **Replace all** change the text as typing would (the commit stays
  yours), Esc closes the row. **Format
  DAX** (the bar's format button) lays the expression out with `dax.format {style: formula}`:
  BIcraft's own style, which follows the DAX formatting conventions SQLBI describes publicly
  (function names and keywords in upper case, `SUM ( Sales[Amount] )`, one argument per line in a
  call that does not fit, the expression after `RETURN` one level in); the text changes on the bar
  (expanded when it has several lines) and the commit stays with you. The autocomplete list shows
  the selected function's signature and BIcraft's one-sentence description of it, in English or
  French (`dax.functions` `description` / `description_fr`, written for BIcraft, not taken from
  Microsoft's reference). Readers see the expression read-only. The whole expression is read with `measure.get` / `column.get` /
  `table.get` (the snapshot caps measure expressions at 20,000 characters), so a 10,000-line
  measure loads whole; the colours are worked out once per change and egui keeps each line's
  layout, so a keystroke lays out the line it changed.
- **Canvas editing**, as Desktop's report canvas (`crates/ui/src/canvas.rs`, ROADMAP M11.16). A
  click selects the topmost visual under the pointer, **Ctrl+click** adds or removes one, a drag
  on the empty page draws a **rubber band** that selects every visual it touches (Ctrl keeps the
  selection), **Ctrl+A** selects every visual of the page, Escape none; the selected visuals get
  the `ring` outline and their rectangle the **eight resize handles**. **Drag** a selected visual
  to move the selection, a handle to resize it (several visuals scale inside their rectangle);
  the moving edges and centres **snap** to the other visuals' edges and centres and to the page's
  edges and centre (within 6 screen points), with dashed **smart guides** in the `guide` colour
  (View › **Smart guides** turns that snapping and the guides off), and, with View › **Snap to
  grid** on, to an 8 px grid where no guide is near (View › **Gridlines** shows it: the renderer
  draws its dots over the page background and under the visuals, `RenderOptions::grid`); Alt
  drags freely. View › **Lock objects** stops drags, resizes and
  nudges (a click or a rubber band still selects); Delete, Cut, Copy, Align and Group still act
  (Desktop keeps Copy enabled; its paste was not observed).
  These rules are Power BI Desktop's, checked in Desktop 2.161.851.0 (Store) on 2026-12-18 on our
  synthetic project (one page of a card, a chart, a slicer and a table): drags at 100 % and 50 %
  zoom snapped within 6 screen pixels (6 report pixels at 100 %, 12 at 50 %), to the other visuals'
  edges and centres and the page's centre line; with Snap to grid the corner (or a resized edge)
  went to the nearest multiple of 8, unless another visual's line was within reach, which won;
  Desktop's switch for the guides is a global option, File › Options and settings › Options ›
  Report settings › Visual options (on by default), and turned off it stopped every edge and
  centre snap and the dashed guides. With Lock objects on, Desktop's selection had no handles, a
  drag, a handle drag and the arrow keys moved nothing, while Delete, Cut, Format › Align and
  Format › Group still changed the page, and the option was not saved in the project.
  Recorded in `crates/ui/tests/desktop/canvas_editing.json`, which the canvas tests replay
  (`canvas_desktop_tests.rs`). BIcraft keeps Smart guides on its View tab, beside the other page
  options.
  The page image stays as it is during a move, and a resized visual is laid out again at its outline as
  it goes, the last drawing stretched to it until the next is there; ghost outlines show where the visuals go and the
  status bar shows `x · y · width × height`; on release one `visual.move` is sent (one undo
  step) and the outlines stay until the next snapshot draws the moved visuals. The selection
  stays on the page and at least 10 px wide and high. **Arrow keys** nudge the selection 1 px
  (Shift: 10 px), one `visual.move` per press. **Delete** removes the selection in one
  `visual.remove {visual, visuals}`. The Format tab's **Arrange** group has **Align** (left,
  centre, right, top, middle, bottom, distribute horizontally and vertically: `visual.align`; one
  visual aligns to the page), **Layer order** (bring to front, forward, backward, to back:
  `visual.order {visuals, to}`), **Group** and **Ungroup** (`visual.group`, `visual.ungroup`).
  **Copy, paste, duplicate**: Ctrl+C (and the visual's menu **Copy**) runs `visual.copy` and puts
  its JSON document on the OS clipboard as text and in an in-app clipboard; Ctrl+V pastes the
  clipboard's BIcraft visuals on the page shown (`visual.paste`: the same place, 20 px right and
  down while a visual is there; on another page or in another open document too), falling back
  to the in-app clipboard when the OS one is empty; Home > **Paste** and the menus' Paste read the
  OS clipboard (the `arboard` crate) and fall back the same way; Ctrl+D or **Duplicate** runs
  `visual.duplicate`. The pasted visuals are selected; when the document's model lacks fields they show, **Choose the fields**
  opens (`fields_dialog.rs`): one of the document's own for each, or none (`visual.replace_fields`; the visual's menu opens it later as
  **Replace fields**). Cancel keeps them as broken references, and the status bar says how many warnings the paste gave. The clip
  carries the report images its visuals show (up to 4 MB), so an image visual pasted into another
  document keeps its picture. Clipboard text
  is untrusted: more than 8 MiB, text that is not a clip, or a clip the engine refuses pastes
  nothing and says why. Readers can select and copy, not move, paste or nudge.
- **Page tabs** at the bottom of the Report view, as in Power BI Desktop: every page, the shown
  one semibold on the card colour with an amber bar, hidden pages dimmed with a crossed eye,
  `⚠ N` / `✕ N` for the issues of the page and its visuals, a tooltip with the page type, `+` for
  a new page (shown at once). Right-click: Rename (inline; Enter keeps, Escape cancels),
  Duplicate (`report.extract` then `report.apply` as a new page `Name (2)`: positions, types,
  fields and properties of the spec), Delete (asks first; the last page cannot go), Hide / Show
  page, Page type (normal, tooltip, drillthrough: `page.set_type`), Move left / right, Open on
  this page (`page.set_active`), Set as landing page (`page.set_landing`: the report always opens
  on it; the tab's tooltip and accessible name then say "landing page", and its menu offers Clear
  landing page). Drag a tab
  to reorder (`page.move`). Keyboard: Tab to a tab, Enter or Space shows it, F2 renames, Delete
  deletes, Alt+Shift+← / → moves.
- **Model** (the view rail's Model button): the viewer's model diagram, painted with egui (see "The
  model diagram" below); the status bar has, in this view, Fit to window, Zoom in,
  Zoom out and Actual size.
- **Data view** (the view rail's Data button; Desktop's table view,
  `crates/ui/src/data_view.rs`): a table's rows in a virtualized grid, the same in both shells.
  The **Data** pane at the right lists the tables (a click shows its rows, its columns under it
  select one) and the model's Power Query queries (a click previews one; a table's right-click
  menu has Preview query too). The grid asks the engine for pages of 200 rows (`table.rows`,
  three requests in flight at most, the 48 pages nearest the view kept), so a table of millions
  of rows scrolls without being read whole; rows not read yet show `…`. Each header shows the
  column's type (`Aa` text, `123` whole number, `1.2` decimal, `$` fixed decimal, `T/F`, the
  calendar for dates, the calculator for a calculated column) and its name; a drag on its right
  edge resizes it. A click on a header selects the column: the contextual **Table** tab shows
  the **Column tools** (Name, Data type, Format, Summarization, Data category, Sort by column:
  each a `column.set`; New measure there and the Columns group's New column open the formula bar, a new column committed
  with `column.add` and the expression's type), and a calculated column goes on the formula bar.
  The header's arrow opens its menu: Sort ascending, Sort descending, Clear sort, Clear filter,
  **Text filters**, **Number filters** or **Date filters** after the column's type (Equals, Does
  not equal, Begins with, Ends with, Contains and their negations for text; Greater than, Less
  than, Between… for numbers; Before, After, Between… for dates; Is blank, Is not blank; Custom
  filter…), each opening the **Custom filter** window (Show rows where: two tests joined by And
  or Or, OK, Cancel; sent to `table.rows` as two conditions or one `any`), and the column's
  values to keep (`column.values`, a search box, Select all, OK). Sorting and
  filtering are view state, as in Desktop: the model does not change; Clear sort and filters
  resets both. A click selects a cell, Shift+click extends the selection, a header click selects
  the column; Ctrl+C, Copy or the right-click menu copies the selection as tab-separated text
  (rows not read yet are left out and the status bar says how many); the cell's menu also has
  Copy table (every row read, every column, the selection kept). A header's right click (or
  Shift+F10 on it) selects the column and opens its menu: Sort ascending, Sort descending, Clear
  sort, Clear filter (when it has them), Copy column, Copy table, then on a table New column, New
  measure, Rename column and Delete column (`column.add`, `measure.add`, `column.rename`,
  `column.remove`, on that column). The status bar has the table
  and its row count (`Table: Sales · 3,000 rows`, `of N` when filtered). The same grid shows a
  **query preview** (Home › Preview query, the pane's queries: `query.preview`, its first 1,000
  rows) and **See records** (right-click a data point of a visual, See records: the rows of the
  table behind the point, `visual.records`, under the report's, page's and visual's filters,
  the slicers, measure filters and a cross-highlight from another visual; the note under the title
  names what could not be applied), with Close back to the table. Their header menus sort the
  rows read (view state, no request); when the answer was cut, they read the source's first
  rows in that order instead (`sort`, the whole query or all the records sorted), as the menu
  says.
- **Validation** is in the [Problems pane](#problems-pane-g209-2026-12-21): Info's Check the file, `ui.set {"view": "validation"}` and a window left on the old
  view open it.
- Double-clicking a tab collapses the ribbon, and a click on any tab shows it again (since 2026-12-31); Enter on the tab shown folds it too; the state and the tab
  shown are kept in the settings.
- **Status bar**: the page (`Page 2 of 7`) with Previous and Next page, the progress, the last action in words for 6 s
  (`✓ Page added`, `✕ Failed: New measure`; with the developer option `✓ id` / `✕ id`, kept), on
  a server the connection (`live`, `connecting`, `offline`: the source's own
  failures, not a refused command; a local file shows none) and your role (reader or editor); in the Data view, the table and its row count.
- The OS title bar reads `<file>` (`<file> · rev N` with the developer option), with `● ` in front when
  the model or the report has unsaved edits (`<workspace> · <host>` for a server until its first
  snapshot). Errors (a file that cannot be read, a report that cannot be read, a server that
  refuses: `✕ reason` for a refused click) show in a red bar above the page; the window keeps
  working. A model-only file (`.bim`) is no error: the Report view says "No report in this file"
  and the Model view shows the model.
- **Fonts**: the app's text is Selawik (regular, semibold, bold, light: the OFL faces
  `bicraft-render` bundles, metric-compatible with Segoe UI), headings and card headers in
  semibold, DAX and badges in Hack; the symbols (`✓`, `✕`, `⚠`, `●`, `▶`…) from a bundled subset
  of Noto Sans Symbols 2. **The report pages are drawn with the bundled faces too**, never the
  system's: the window and the browser draw the same pixels ([webui.md](webui.md)). Only a
  character none of them has (Chinese, Japanese, Korean, Thai, Hindi, Arabic, Hebrew…) takes a
  font of `BICRAFT_FONT_DIRS` or of the computer, looked for in the background when a text first
  needs it ([render.md](render.md#characters-the-bundled-faces-lack-in-the-app-2026-12-22)). `bicraft
  render` still uses the system's fonts (Segoe UI on Windows).

**Language.** The chrome speaks English, French, or any language with a catalogue file
(`crates/ui/lang/<tag>.json`, [translating.md](../dev/translating.md)); a phrase the file does not
translate shows in English. The language is the one `--lang` names, for that window; else the one chosen
on the start screen or in Options › Global › Regional settings, kept in the settings file; else the
system's, when there is a file for it; else English. The lists show each language under its own
name. Beside one no native speaker has read, a line says in that language and in English that the
translation is automatic, with a link to its file in the public repository. `--lang qps-ploc` shows
the pseudo-language that finds cut labels and phrases missing from the catalogue. The tag is also
the session's UI language for local files: the text Power BI generates inside visuals (auto
titles, "(Blank)", "Total", slicer words) follows it, as `bicraft-cli view --lang` does
([view-snapshot.md](view-snapshot.md), "UI language"), and changes with it in every open file. On a
server, that text is the server's.

**Settings** (recent files with the date last opened and their pins, recent servers, light
or dark, ribbon collapsed, the tab shown, the palette's recent commands, the panes open or
collapsed and their widths) are
kept in `%APPDATA%\BIcraft\desktop.json` (Windows), `~/Library/Application
Support/BIcraft/desktop.json` (macOS) or `$XDG_CONFIG_HOME/bicraft/desktop.json` (else
`~/.config/bicraft/desktop.json`), or `data/config/desktop.json` beside the program in portable
mode (below). A missing or damaged file is an empty one. Tokens are never written there.

### Where settings live

`bicraft` and `bicraft-cli` keep three folders (`bicraft_env::app_dir`): settings (`desktop.json`,
the control channel's token files, the [macros](../macros.md)), state (the recovery journals) and cache (rows of loaded tables, sums and counts,
what reports last showed, files already checked: Options › Global › Kept on this computer). A portable copy keeps
nothing in its `data/cache` unless a variable names a folder.

| | Settings | State | Cache |
|---|---|---|---|
| Windows | `%APPDATA%\BIcraft` | `%LOCALAPPDATA%\bicraft` | `%LOCALAPPDATA%\bicraft` |
| macOS | `~/Library/Application Support/BIcraft` | the same | `~/Library/Caches/BIcraft` |
| Linux | `$XDG_CONFIG_HOME/bicraft` (`~/.config/bicraft`) | `$XDG_STATE_HOME/bicraft` (`~/.local/state/bicraft`) | `$XDG_CACHE_HOME/bicraft` (`~/.cache/bicraft`) |
| Portable | `data/config` | `data/state` | `data/cache` |

**Portable mode.** A file named `portable` (any content, empty is fine) in the folder of the
running program turns it on: the three folders go under `data` in that folder, on every system.
The Windows release has a `-portable.zip` archive with that file. Options › Global ›
Save and recover says where the folder is while a file is open, and `bicraft-cli folders` prints
the folders in use as JSON (`portable`, `placement`, `data_root`, `note`, `config`, `state`,
`cache`, `recovery`). When `data` cannot be created or written (a read-only medium), the
programs use the folders of the table above, write one line on stderr and show "Portable mode
is off: … cannot be written" on the start screen. The marker is read once per process.

The order, for each folder: an explicit variable first (`BICRAFT_RECOVERY_DIR` for the
journals; `BICRAFT_AGG_CACHE`, `BICRAFT_TABLE_CACHE`, `BICRAFT_LAST_STATE` and `BICRAFT_CHECKED_FILES` for
[what is kept between sessions](storage-engine.md#what-is-kept-on-this-computer-cratesenginesrckept_herers-2026-12-28-g976), which a portable copy keeps only there), then the portable `data` folder, then
the user's folder. Sign-ins are the exception: they stay in the Windows Credential Manager, or
the user's own `sign-ins` folder elsewhere, also in portable mode, because a removable drive may
not keep owner-only permissions and tokens should not travel. `--register` (Start menu entry
and Open with) still writes to the user's profile and registry; a portable copy simply does not
use it. Temporary files go to the system's temporary folder: each folder BIcraft makes there is
its own, open to its owner only on Linux and macOS, and removed after use; one left by a process that
was killed is removed by the next use of its kind a day later (`crates/env/src/scratch.rs`).

### Empty states

A model with no tables says "The model has no tables yet" with **Get data** and **Enter data** on the
report page, in the Data view and in the Model view (the Data pane says the same sentence). A page
with nothing on it, in a model with tables, says to pick a visual or drag a field onto it, when the
session can add visuals and outside the reading views (`crates/ui/src/empty_state.rs`).

## Keyboard navigation and screen readers (2026-11-20)

The window can be used without a pointer, after Microsoft Learn's "Keyboard shortcuts in Power BI
Desktop" (its frequently used shortcuts and pane navigation); `crates/ui/src/keyboard.rs`, the
same in the desktop and the browser app. It is view state: the only commands it runs are those
of the buttons a key tip presses, as their click does.

- **Sections.** Ctrl+F6 moves the focus to the next section of the window, Ctrl+Shift+F6 to the
  previous one: the title row, document tabs and ribbon; the view rail; the formula bar (when shown); the view
  (report canvas, table view, model diagram, DAX query view); each side pane, left to right
  (Filters, Build, Data, Sync slicers, Bookmarks, Selection, the panes' rail); the page tabs; the
  status bar. The focus lands on the section's first control, in the formula bar on its text. A pane opened from the closed panes' icons takes the focus, and closed from its own button gives it back to them. F6 activates the Selection pane
  when it is open, as in Desktop; without it F6 and Shift+F6 move as Ctrl+F6 does. In the Model
  view the Properties pane and the Data pane are sections of their own, after the diagram. The File
  view has three: the title row, its side menu and its page.
- **The focus is always somewhere** (`keyboard::keep_focus`, 2026-12-23), once the keyboard is in use. A control
  that only drops it (egui does on Enter and Escape in a text box) takes it again; one that goes away or
  greys itself gives it to the nearest control of its section, else to the view in the middle. A pane
  opened by its icon of the right rail has the focus, and its icon has it when the pane closes. A dialog
  that goes on to its next step (Get data's Navigator) focuses that step's first control.
- **File view**: opened from the keyboard, its side menu has the focus, which Up and Down move, the
  page shown with it; Escape goes back to the control that opened it. A file opened gives the focus to
  its report page. Tab goes through the title row, the menu and the page, so that it alone reaches a file on the start
  screen; Ctrl+O works there too.
- **Key tips** (`crates/ui/src/key_tips.rs`): Alt pressed and released alone, or F10, shows a
  letter under each ribbon tab; typing it selects the tab (File opens the File view) and shows a
  letter on each of the tab's command buttons; typing a button's letter does what its click does
  (the same command id: the form, the dialog, the toggle, or the menu of Shapes, Align, Layer
  order, Themes, Optimization presets, its first item focused; Modeling › New parameter carries one
  letter for each of its two commands). Escape backs out one level; Alt, F10 or a click hides
  them. The letters are generated from the registry: the tabs' captions and the buttons' texts in
  the UI's language, in the registry's order, initials first, then the text's other letters, then
  A–Z and 0–9; one character per button while a tab has 36 or fewer, else two for all, so no code
  collides with or starts another within a level, and a code changes only when the registry or
  the language does. A group folded into one button for want of room has a letter of its own, which
  opens it on its buttons, each with the letter it has when the group is whole. The view's own buttons (zoom) have no command and no
  letter. While the tips show, the keys they take reach nothing else.
- **Shift+?** (`crates/ui/src/shortcuts_list.rs`, a `?` typed outside a text field) opens
  Keyboard shortcuts: every shortcut the registry declares (the browser's chord in a browser),
  then the window's navigation keys, with a search box (keys or text), in English and French; a
  dialog like the others. On macOS (the platform egui reports, the browser's too) this list, the
  palette and every tooltip write the keys with the system's symbols, `⇧⌘P` for Ctrl+Shift+P
  (`crates/ui/src/chord_label.rs`); the chords themselves take Cmd.
- **Shift+F10 or the Menu key** opens the menu of the focused control, the one its right click
  opens (a Data pane table, column or measure, a page tab, a Build pane well field, a Model view
  row or layout tab, a Data view table, a Power Query step…; `keyboard::context_menu` replaces
  `Response::context_menu`). On the report page, focused or with nothing focused, or on a
  focused visual, it opens the selected visual's menu at its centre and keeps the selection. The
  first item takes the focus, the arrows move in the menu, Escape closes it and the focus returns
  to the control (the visual, on the canvas). A control without a right-click menu (a Selection
  pane row) opens nothing. In a dialog (the Power Query editor's window) only the focused
  control's own menu opens (#36; before, the key did nothing there). egui reads the Menu
  key as `Key::Menu`, from winit's `ContextMenu` key on the desktop and the browser's
  `ContextMenu` key value.
- **The canvas's visuals** (`crates/ui/src/visual_focus.rs`): each visual of the page shown is
  a focusable widget, after the page's own in Tab order. Tab and Shift+Tab visit them in the
  report's tab order (`tabOrder`, Selection pane › Tab order), then the visuals without one top
  to bottom, left to right; hidden visuals and groups are skipped. The focused visual is selected,
  as a click selects it, so the canvas's keys act on it: the arrows move it (Shift: 10 px, one
  `visual.move`, the same nudge as with nothing focused), Ctrl+Shift and the arrows size it by 10 px
  (its right and bottom edges, on the page; the Size and position card takes exact numbers), each press
  said by the live region ("Position 20, 31; size 400 × 310"), Ctrl+Right enters its data points (a
  slicer's items, `crates/ui/src/slicer_items.rs`),
  Shift+F10 or the Menu key opens its menu, Delete removes it (the focus then goes to the page),
  Ctrl+C, Ctrl+X, Ctrl+D copy, cut and duplicate it. Escape gives the focus back to the page and
  clears the selection. In the accessibility tree a visual is a figure named after its title,
  else its automatic title, then its type ("Sales overview, Clustered column chart"), with its
  selected state, its place in the order (position and size of the set), its alt text as its
  description, and read-only when the session cannot move it; the page is a group named "Report
  page: <page name>". Not in focus mode nor on the phone canvas, which keep their own keys.
- **Alt+Shift+1** collapses every table of the Data pane, **Alt+Shift+9** expands them all
  (Desktop's keys), in the Report view's Data pane, the Model view's and the DAX query view's,
  wherever the focus is; folders and hierarchies keep their state under their table. On a Model
  tab (the Model view's or the DAX query view's) they roll up or unroll every branch of the tree,
  the model's row staying open, and the live region says "All branches collapsed" or "All
  branches expanded". In another view, or with the Data
  pane closed, the status bar says there is no Data pane. The digit is read from the physical
  key, so Shift+1 typing `!` (US) or `1` (AZERTY) works alike. The registry declares no Alt+Shift
  chord; the page tabs' Alt+Shift+← / → do not use digits. Shift+? lists both.
- **Live region.** The status bar's message is a polite live region (AccessKit `Status`, drawn
  even when empty): Ctrl+F6, Ctrl+Shift+F6 and F6 say the section the focus moved into ("Focus:
  Data pane", "Focus: Report canvas", the panes by name), Alt+Shift+1 / 9 say "All tables
  collapsed" or "All tables expanded", and every other status message (such as "This visual has
  no data point to select") is read as it appears, wherever the focus is.
- **In a report framed by another page** Tab goes through every section and out of the frame
  ([embedding.md](../dev/embedding.md#the-frame)); everywhere else:
- **Tab and Shift+Tab move inside a section** and wrap at its ends (Desktop's "Move focus forward /
  backward in a section"), each row from left to right. The arrow keys move the focus to the neighbouring control (ribbon
  buttons, page tabs, rows of a list) and stay in the section. Enter or Space activates the focused control;
  on an item of a drop-down list it chooses, closes the list and gives the focus back to its box.
- **Shortcuts work wherever the focus is** but in a text box, whose keys are its own (Ctrl+S, Ctrl+Shift+P and
  F6 work there too): Ctrl+Z undoes with the focus on a button or a row.
- **A pane's handle** is the last stop of its pane: Left widens the pane, Right narrows it.
- **Tabs** (`widgets::is_tab`, 2026-12-31): the pages, the open files, the ribbon, the panes, the views and the File view's pages
  are told as tabs, selected or not, never as buttons pressed.
- **Without a drag** (2026-12-31): a field's menu in a well has *Move to*, with the visual's other wells; Tab reaches the cards of the
  model diagram, the arrows move one by 10 (50 with Shift), Shift+F10 opens its menu.
- **Lists under a text box** (the palette's commands, the suggestions of the formula bar and of the DAX
  and M boxes): the focus stays in the text, and a live region says the row Enter takes and its place
  ("SUM, function, 1 of 19").
- **Formula bar**: Enter and Escape give the focus back to the control that had it before. The status bar says,
  as the keyboard enters an editor that types Tab, that Ctrl+F6 leaves it.
- **Data pane tree**: Right arrow unrolls the focused table, folder or hierarchy, Left arrow rolls
  it up; Enter and Space toggle it. In its search box, Enter or Down arrow takes the focus to the
  first matching field (G222).
- **DAX query view**: Ctrl+Enter or F5 runs the query, Ctrl+/ comments or uncomments the selected
  lines (Shift held too, as AZERTY types `/`), Ctrl+F opens find, Ctrl+H find and replace (Enter,
  Shift+Enter the next and previous match, Esc closes it); its Data pane is a tree like the one
  above, Enter on a column or a measure inserting its reference (`crates/ui/src/dax_query_tools.rs`),
  and its Model tab is the Model view's Model explorer tree: the model's objects grouped by kind,
  Right / Left on a branch, Enter on a measure, a column or a calculation item inserting its
  reference, Shift+F10 opening the object's menu, whose items run their engine commands.
- **TMDL view**: Ctrl+Enter applies the script; Ctrl+/, Ctrl+F and Ctrl+H work as in the DAX
  query view, whose tool bar's editing buttons it shares (Cut, Copy, Paste, Comment, Uncomment,
  Find and replace, the command palette). At its right, the model's tree (the Model explorer; Model
  tree in the tool bar shows or hides it) is a section of its own, with the keys of the Model view's.
- **Dialogs** (every window: Manage relationships, Manage security roles, Customize theme, the
  parameters form, the command palette…) are modal: Tab and Shift+Tab cycle inside the topmost
  one and the window under it takes neither the keyboard nor clicks. Opened from the keyboard, a
  dialog focuses its first control under its title bar; Escape (or Cancel, OK) closes it and the
  focus returns to the control that had it, such as the ribbon button that opened it. With a list
  open in the dialog, Escape closes the list alone (`keyboard::escape`). A control the focus reaches in a
  scrolled list is scrolled into sight; Page Up and Page Down scroll the body of a dialog. Escape closes the Power Query editor
  too, unless something is open in it, and asks first when it holds changes. Tab leaves the code boxes of the dialogs and the panes; it is
  typed only in the formula bar and in the DAX query and TMDL editors, which Ctrl+F6 leaves.
- **Data view's grid**: Tab reaches its rows; the arrows move the selected cell (and the focus with it, past the
  rows shown), Home and End go to the row's first and last cell, Shift and the arrows extend the
  selection, Ctrl+C copies it. The live region says the cell ("Amount: 150").
- **A visual's data points and values.** Ctrl+Right and the arrows on a focused visual say each point
  reached (its tooltip's rows, then "2 of 12") and, after Enter or Ctrl+Space, how many are selected. Under the
  focused visual's node, and under the page's in focus mode (Show as a table draws them instead), its values are a table of the accessibility tree
  (`crates/ui/src/visual_table.rs`): a row of column headers, then the first 50 rows as the
  visual writes them.
- **Focus ring.** While the focus moves by the keyboard, a 2 px ring in the theme's `focus` token
  surrounds the focused control (light `#0B57D0`, dark `#8CCBFF`, high contrast `#1AEBFF`; 4.5:1
  or more on the chrome, cards, canvas, fields, hover, pressed and selected fills, 7:1 on the
  high-contrast chrome: `theme::tests::the_focus_ring_meets_4_5_to_1`). A pointer press hides it.
- **Screen readers** read the AccessKit tree egui builds (Windows UI Automation on the desktop; in
  the browser eframe drops it: the page says what the focus is on, and the reading views give the
  report in words, webui.md "Screen readers"): every button, check box, text field, combo box,
  radio button, slider, tab and menu item has a name, in English and French, in the Report view
  (with and without a visual selected), the Data, Model and DAX query views and the Manage
  relationships, Manage security roles and Customize theme dialogs
  (`keyboard_ui_tests::every_control_has_an_accessible_name`). Since 2026-12-23 every frame a UI test
  draws is checked, whatever it shows (`tests/named.rs`): the role, the name, the state, and no two
  controls of one name in a dialog without something to tell them apart; and a name starts with
  the text painted on the control (`tests/label_ui_tests.rs`).

Tests: `crates/ui/src/tests/keyboard_tasks_ui_tests.rs` (a report made task by task with key presses only: open a
file, load a CSV file, add a visual and its fields, move, size and sort it, its title, a measure with
completion, a filter, the pages, the panes, the palette, undo, save; after each key the focus is on a control in sight,
with its ring); `crates/ui/src/tests/keyboard_ui_tests.rs` (key presses only: the Ctrl+F6 cycle and back,
F6 to the Selection pane, Tab wrapping in the page tabs and the ribbon, Right / Left / Enter on a
Data pane table, Manage relationships opened with Enter, Tab trapped, Escape giving the focus
back, the same for Manage security roles and Customize theme, a pointer press hiding the ring,
the DAX query view as a section, the Model view's two panes visited by Ctrl+F6, Alt and F10 key
tips over the tabs and the Model tab's buttons with Escape backing out and Manage relationships
opened by its letters, in English and French, Shift+? listing and filtering the shortcuts,
Shift+F10 on a Data pane table and on the selected visual, the accessible names; since
2026-11-27 the Menu key on a Data pane table and on a focused visual, Tab and Shift+Tab through
the canvas's visuals in tab order with the focused node, its name and selected state read from
the accessibility tree, the arrows moving a focused visual, Delete removing it and Escape back to
the page, the live region naming the section Ctrl+F6 reaches, Alt+Shift+9 and Alt+Shift+1
expanding and collapsing every table in the Report, Model and DAX query views' Data panes and
every branch of a Model tab, in English and
French with the live region's text);
`key_tips::tests` (codes unique and prefix-free on every tab in both languages, initials first,
two characters past 36, badge contrast), `shortcuts_list::tests`; offscreen captures `keyboard-*`
(`apps/bicraft-desktop/src/tests/keyboard_shots.rs`).  In headless Chromium (2026-12-23), Tab, Ctrl+F6, Shift+F10 and Escape work ([ci.md](ci.md#the-browser-tests)). Heard with Orca on Linux (below). Not checked with Narrator, NVDA or JAWS, nor in a browser's own window (which may
keep F6, Ctrl+F6, F10, Alt and the Menu key for itself), nor in the running desktop window
(whether Windows' own Alt / F10 window-menu handling comes first, whether Alt+Shift switches the
input language before the digit arrives, whether Alt+Shift+digits reach a browser page, whether winit delivers the Menu key); docs/gaps.md G84.

### Heard with Orca (2026-12-23)

The desktop app was used through Orca 46.1 on Ubuntu 24.04, under Xvfb with a window manager, the AT-SPI bus and
a speech dispatcher whose voice writes to a file what it is given to say. Ten tasks, by keys: the words below were
**heard**, that is, written by that voice (which writes the signs ✓ and › as "?"; Orca gives them to it as they are).

| Task | Keys | Heard before | Heard now |
|---|---|---|---|
| Open a report | the app started on a file; another opened through the control channel | "frame" | "Shop.pbip - BIcraft frame"; a missing file: the reason |
| Change page | Ctrl+F6 to the page tabs, Tab, Enter | "Details toggle button not pressed", "pressed" | the same |
| Read a table | Tab to it, Ctrl+Right, arrows | the same row twice, "1 of 10" and "2 of 10" | the cell first: "Category: Books, …", then "Total: 12, …" |
| Select a bar | Ctrl+Right, arrows, Enter | "Category: Games, Total: 20, 2 of 4", "Selected points: 1" | the same |
| Filter with a slicer | Ctrl+Right, Space | "checked", then "South: selected" | "checked" |
| Add a visual | Ctrl+Shift+P, "new visual", arrows, Enter | nothing of the rows, "✓ Visual added" | "New visual", its place in the ribbon, "2 of 46" (since the merge of 2026-12-24 the place in the list comes first: "New visual, 2 of 46, Insert › Visuals", read from the tree), "Visual added" |
| Bind a field | the Data pane, Right, Down, Space | "Sales toggle button pressed", "Visual changed" three times | "Sales", "collapsed", "expanded"; "Visual changed" once, "checked" |
| Write a measure | Ctrl+Shift+P, "new measure", Enter | the control focused before; nothing of the suggestions | "Formula entry", "SUBSTITUTE, function, 1 of 19" |
| Read an error | Enter on a formula with an error | "Measure added" | "Measure added", "Saved with an error: table `Sales` has no column or measure `Nope`" |
| Save | Ctrl+S | "✓ Saved" | "Saved" |

- **Only read from the tree**, not heard: the table of values under a focused visual, which Orca reaches with
  commands of its own (Insert and other keys), and the place of a visual or of a slicer's item in its list, which Orca
  does not say for these roles.
- **How the keys came.** They were given to the window as egui events, by a hook of a local build that is not in the
  repository: BIcraft is never driven by the system's synthetic input. So Orca's own commands, its echo of
  typed characters and its reading of the caret, which follow the keyboard itself, were not tried.
- **Rules this gave the UI.** A live region has an id of its own (`keyboard::live_place`): one that moved with its
  neighbours was read again. What a list highlights while the focus stays in a text box is said by
  `keyboard::say`. A button is a toggle only when `widgets::switches` says so. A place in a list counts from 0, its
  count is on what holds the items (`keyboard::place`). AccessKit's Linux adapter leaves out the expanded state, which
  `widgets::unrolled` puts in words there, and there only.
- **In French** a measure with an error, Save and the panes were heard too.

Tests: `crates/ui/src/tests/screen_reader_ui_tests.rs`, which listens to the accessibility tree as the system's adapters do.

## Right-click menus (inventory, 2026-12-17)

Where Power BI Desktop opens a menu on a right click, and what BIcraft does there. Desktop's
items are summarized in our own words from Microsoft Learn's public pages (the Data view, Model
view, Power Query user interface, Data pane, Filters pane, Selection pane, drill mode, Show as a
table, sparklines, copy and paste of visuals). Every BIcraft menu opens by right click and by
Shift+F10 or the Menu key on the focused item (`keyboard::context_menu`); its items run an engine
command by id, greyed with the reason when the session cannot run it, or a UI action (copy to the
clipboard, sort and filter of the Data view's grid). **Full**: every item Desktop's menu has that
BIcraft can do; **partial**: some are missing (listed in docs/gaps.md G190); **none**: no menu.

| Surface | Desktop's items (our words) | BIcraft today | Commands or actions |
|---|---|---|---|
| Canvas: a visual | Show as a table, spotlight, sort axis, export data, see records, analyze, group, copy, paste, duplicate, remove | full | `visual.*` of `menus::VISUAL`, `view.keep_drill`, `model.lineage`; Spotlight, Show as a table, Sort axis (`focus.rs`) |
| Canvas: a chart's data point | drill down and up, next level, expand, drill through, include, exclude, see records, analyze, group | full (Include and Exclude 2026-12-17: a visual-level filter keeping or removing the point, or the points selected) | drill (`view.interact` drill actions), drillthrough, `visual.include`, `visual.exclude`, `visual.records`, `visual.analyze`, `visual.group_points` |
| Canvas: a table's or matrix's value or row header | copy value, copy selection, drill and expand (matrix), include, exclude, see records | full (2026-12-17; cells 2026-12-18): Copy value on every cell (a table's grouping cells, a matrix's row and column headers too), Copy selection of the cells selected (click, Shift+click, Ctrl+click, Shift and the arrows; Ctrl+C too), drill and expand, See records, Include and Exclude; Copy value copies the value without its formatting and Copy selection the cells as they show (2026-12-19, rule below), a selection over rows scrolled past included (the rows not held are read first) | clipboard (`cell_select.rs`); `visual.expand`, drill actions, `visual.include`, `visual.exclude`, `visual.records` |
| Canvas: a card, a text box, the empty page | the visual's menu; paste on the page | full | `menus::VISUAL`, `textbox.set`, `visual.paste` |
| Page tabs | new, duplicate, rename, delete, hide, set as tooltip | full | `page.*` of `page_tabs::MENU`, rename inline |
| Data pane (Report view): table | new measure, new column, new quick measure, refresh data, edit query, rename, delete, hide, mark as date table, incremental refresh, manage aggregations, unhide all, collapse or expand all, properties | full (Edit query, Unhide all, Expand all and Collapse all 2026-12-18; Properties 2026-12-18: the Model view with the table selected and its Properties pane; Manage aggregations 2026-12-19, also in the Data and Model views' Data panes and on the diagram: a dialog of the table's columns with Summarization, Detail table and Detail column, the command's refusal shown in it; visuals are answered from the aggregations that cover them since 2026-12-20, G190) | `table.entered_data`, `model.refresh`, `measure.add`, `column.add`, quick measure, `table.rename`, `table.remove`, `table.set`, `table.set_refresh_policy`, `table.set_aggregations` (Manage aggregations), `query.list` (the editor on the table's query), `model.set_properties` (Unhide all: its hidden columns, measures and hierarchies in one command, one undo step, 2026-12-18); Expand all and Collapse all are view state |
| Data pane: column or measure | add to filters, add to drillthrough, new measure, new quick measure, new group, rename, delete, hide, properties | full (Add to filters and Add to drillthrough 2026-12-18: a column to the selected visual, the page shown or all pages, a measure to the selected visual; a column to the page shown, which becomes a drillthrough page, or another drillthrough page; Properties 2026-12-18: the Model view with the object selected and its Properties pane) | edit formula, `measure.add`, quick measure, `column.rename` / `measure.rename`, `*.remove`, `*.set` (hidden), TMDL script, lineage, groups, value styles, `visual.filter` / `page.filter` / `report.filter` (an empty card), `page.set_type` (the page's drillthrough fields and the column) |
| Data pane: hierarchy, display folder | rename, delete, hide, new measure, new folder | full: a hierarchy's New measure, Rename and Hide; a display folder's menu, the same in the Report view's, the Data view's and the Model view's Data panes (2026-12-19: the Data and Model views' panes list the display folders too, `folder_menu.rs`): New measure (the formula bar, the measure added in the folder), New folder (a dialog asks for the name and the fields to put in it, those selected in the pane ticked; Create is greyed with the reason until one is ticked, since a display folder exists only through its objects, and moves them into `<folder>\<name>` in one undo step), Rename (a name field in the Report view's tree, a dialog in the Data and Model views: its objects and subfolders follow), Delete folder (its objects and subfolders move up to where it was, none deleted) and Unhide all (its hidden objects, one undo step) | `measure.add` (`display_folder` for a folder's), `hierarchy.set`; a folder's New folder and Unhide all: one `model.set_properties`; its Rename and Delete: one `column.set`, `measure.set` or `hierarchy.set` per object (`display_folder`) |
| Visualizations pane: a well's field | remove field, rename for this visual, move, summarization, show value as, show items with no data, conditional formatting, new quick measure, add a sparkline | full (Remove field, Move up and Move down 2026-12-17; Conditional formatting and New quick measure 2026-12-18): Conditional formatting on a table's or matrix's value (background, font colour, data bars, icons, web URL), greyed elsewhere with the reason (a chart's formats are the Format pane's fx buttons); summarization is the field's list | `visual.unbind`, `visual.move_field`, `visual.conditional` (its dialog on that series), `measure.quick` (its dialog, the field as base), `visual.rename_field`, `visual.show_value_as`, `visual.show_items_no_data`, `visual.add_sparkline`, `visual.edit_sparkline` |
| Filters pane: a filter card | the card's buttons (clear, lock, hide, remove); Learn lists no separate right-click menu | none (the card's buttons do it) | `visual.filter`, `page.filter`, `report.filter`, `*.clear_filters` |
| Selection pane: a visual or group | group, ungroup, hide, show | full (2026-12-17; a right click selects the row; Group on the selection of two visuals or more) | `visual.group`, `visual.ungroup`, `visual.set_hidden` |
| Bookmarks pane: a bookmark | update, rename, delete, group, ungroup, data, display, current page, all or selected visuals | full: Update, Rename (in place), Delete, Group, Ungroup (2026-12-17); Data, Display and Current page (check boxes, checked as the bookmark applies them), All visuals and Selected visuals (radio buttons; Selected visuals targets the visuals selected on the canvas, greyed when none is) (2026-12-18) | `bookmark.update`, `bookmark.set` (`data`, `display`, `current_page`, `visuals`), `bookmark.rename_group`, `bookmark.remove`, `bookmark.group`, `bookmark.ungroup` |
| Data view: a column header | sort, clear sort, clear filter, copy, copy table, new measure, new column, refresh data, edit query, rename, delete, hide, unhide all, new group, properties | full (2026-12-17): Sort ascending and descending, Clear sort, Clear filter, Copy column, Copy table, New column, New measure, Rename column, Delete column, Hide (Unhide), New group (Edit groups on a group column, 2026-12-23, here and in every other menu that has it), Refresh data, Edit query; Unhide all (the table's hidden columns and measures) and Properties (the Model view on the column) 2026-12-18 | grid sort and filter (view state), clipboard, `column.add`, `measure.add`, `column.rename`, `column.remove`, `column.set` (hidden), `column.group`, `model.refresh`, `query.list` (the editor on the table's query) |
| Data view: a cell | copy, copy table | full (Copy table 2026-12-17) | clipboard |
| Data view: its Data pane | the Data pane's menus | full (2026-12-17): a table's Preview query, Refresh data, Edit query, New measure, New column, Hide, Mark as date table; a column's Hide, New group; a table's Unhide all (one `model.set_properties`, one undo step), a table's and a column's Properties (2026-12-18); a column's New quick measure, Rename and Delete from model (2026-12-18; the pane lists tables and columns, measures are in the Report view's) | `query.preview`, `object_menus.rs`: `model.refresh`, `query.list`, `measure.add`, `column.add`, `table.set`, `column.set`, `column.group`, `measure.quick` (its dialog, the column as base), `column.rename`, `column.remove` (their forms) |
| Model view: table, column, measure, relationship, background, layout tab | the Data pane's items; a relationship's properties and delete; a layout's rename, delete, add | full (2026-12-17: a table's New measure, New column, Hide, Mark as date table on the diagram and in the Data pane; a column's Hide, and New group on the diagram; a relationship's Properties; 2026-12-18: a table's Unhide all, a table's, column's or measure's Properties, which selects it alone for the Properties pane; a measure's Hide on the diagram and in the Data pane) | `menus::TABLE`, `COLUMN`, `MEASURE`, `RELATIONSHIP`, `MODEL`, `LAYOUT_TAB`, `model_explorer::COMMANDS`, `object_menus.rs` (`relationship.set` opens the Edit relationship window; Unhide all sends one `model.set_properties` over the hidden objects, one undo step; a measure's Hide is `measure.set`; Properties is view state) |
| DAX query view: a query tab, the Data pane | rename, duplicate, delete; quick queries (evaluate, define measures, column statistics) | full (2026-12-19: Column statistics on a column; every quick query is written by an engine command, so the CLI and MCP write the same ones) | tab actions; `daxq.quick_query` (`kind`: `top_rows`, `distinct_values`, `evaluate_measure`, `define_measures`, `define_with_references`), `daxq.column_statistics`; the query goes to a new tab and runs (`dax.evaluate`) |
| TMDL view: a script tab | rename, duplicate, delete | full | tab actions |
| TMDL view: the model's tree | script TMDL to, collapse all, expand all | full (2026-12-23: Script TMDL fills a tab, Copy TMDL script the clipboard; Expand all and Collapse all are on every branch of the Model explorer, in the three views that show it) | `tmdl.script`; view state |
| Power Query: the queries list | copy, paste, delete, rename, duplicate, reference, move to group, move up or down, create function, convert to parameter, advanced editor, enable load, include in refresh, properties | partial: Copy (the query's M, 2026-12-17), New query, Duplicate, Reference, Rename, Delete, Move to group, Enable load, Include in refresh, Advanced editor (2026-12-17); Create function (a new function query, not loaded, of the parameters the query reads), Convert to parameter (greyed while the query loads) and Convert to query (2026-12-18); Move up and Move down among its group's queries (greyed at the group's ends; Close & Apply writes the order to `PBI_QueryOrder`), Properties (name, description, Enable load, Include in report refresh) and Paste (Ctrl+V in the list makes a query of the text copied; the menu item reads the clipboard where the shell can, and is greyed with how to paste elsewhere) (2026-12-18) | the editor's own steps until Close & Apply; `query.create_function`, `query.convert_parameter`, `query.new` (Paste: `blank` with the text), `query.rename`, `query.apply` (`order`, as `query.move`; `descriptions`, `loads`, `includes`) |
| Power Query: a step | edit settings, rename, delete, delete until end, insert after, move, extract previous, view native query, diagnose, properties | partial: Edit settings, Rename, Delete, Insert step after (2026-12-17, on the step right-clicked), View native query, Diagnose step; Delete until end, Move up and Move down (2026-12-18; a move is greyed where the step would go before a step it reads), Extract previous (2026-12-18; the new query is not loaded); Properties (2026-12-18: its name and description, the `//` lines above the step in the query's M, shown as the step's tooltip) | the editor's actions (`query.edit_step` (`description`), `query.remove_step` (`until_end`), `query.move_step`, `query.extract_previous`, `query.apply_step`, `query.native`, `query.diagnose`) |
| Power Query: the preview's column headers and cells | the column's transforms; a cell's filters and drill down | full (#36, its own lot) | `pq_editor::header_menu`, `pq_editor::cell_menu` |

**Copy value and Copy selection on a table or matrix (2026-12-19).** Microsoft Learn's table
visual page documents Copy value as the cell's value without its formatting and Copy selection
as the selected cells with their formatting. BIcraft follows that split: Copy selection copies the
text each cell shows; Copy value copies the value the renderer drew it from
(`bicraft_render::fmt::plain_cell`): a number as its shortest decimal with the model culture's
decimal separator and no grouping, currency, percent sign or display unit (`212,754.00` in an
en-US model gives `212754`, `1 234,5 €` in a fr-FR one `1234,5`), so a spreadsheet in that
culture reads it as a number; a date as ISO 8601 (`2024-01-31`, with ` 13:45:00` when it has a
time of day); a text as it is; True or False; a blank as nothing. A cell that shows no data value
(a column header, a total's label) copies its text. The decimal separator is BIcraft's choice:
Learn does not say which one Desktop writes.

## Report authoring frictions (G222, 2026-12-21)

Points users of report tools raise when building reports, checked in BIcraft and fixed where it
fell short. Each row names the test that guards it.

| Friction | Before | After | Test |
|---|---|---|---|
| The Format pane follows the clicked visual, its empty space included | Already: a click anywhere in a visual's rectangle selects the topmost visual there (`canvas::hit`), and the Format pane reads the selection | Unchanged; now guarded by a test | `the_format_pane_follows_the_click_and_a_group_selects_its_visuals` (canvas) |
| A visual inside a group | The first click selects the group (Desktop's rule, kept), whose Format pane said only "This visual type has no Visual cards here yet" | The group's pane says that a click on one of its visuals formats that visual, and **Select its visuals** selects them all, to format them at once; a second click formats the visual alone | same test |
| A visual under another's transparent area | The topmost visual under the pointer is selected, as Desktop does; the one under it is reached by Tab (keyboard order) or the Selection pane | Unchanged (a click through a visual would make the top one unreachable by the pointer) | — |
| Keyboard selection | Already: Tab and Shift+Tab select the focused visual (`visual_focus.rs`), and the Format pane follows | Unchanged | the focus tests (`focus_ui_tests.rs`) |
| Format several visuals at once | The Format pane showed the first selected visual only; an edit changed that visual alone | The cards the selected visuals share: General (title, subtitle, effects, header icons, tooltips, properties) and, when they are all of one type, that type's cards; a value that differs shows as **Mixed** (in the row's name for the accessibility tree too); an edit is one command over all of them (`visuals` on `visual.format`, `visual.set_title`, `visual.axis`, `visual.tooltip_page`), so one undo step, all or nothing. Per-visual cards (data colours per value, subtotals per level, data format) and the fx buttons stay one visual's | `several_selected_visuals_are_formatted_at_once`; `one_format_command_formats_several_visuals_in_one_undo_step`, `several_visuals_are_formatted_all_or_none` (engine) |
| Size and position of a visual | No card: the canvas's handles, arrow keys and `visual.move` placed visuals; the pane showed no numbers, for one visual or several | General's first card, **Size and position**: width, height, X and Y in report pixels, for one visual, several selected or a group; a value they do not share shows as **Mixed** (the box's hint and its accessibility name); **Lock aspect ratio** keeps each visual's ratio (view state, not written to the file). Tab reaches each box, Enter or leaving it commits, Escape restores. An edit is one `visual.move` over all of them with `within_page`: one undo step, all or nothing; a rectangle off the page, a size past the engine's limit or a text that is no number is refused and the card says why | `one_visual_is_moved_and_resized_from_the_size_card`, `three_visuals_of_different_widths_get_one_width_in_one_step`, `a_refused_size_leaves_the_visuals_and_says_why`; `within_page_refuses_a_rectangle_off_the_page` (engine) |
| Search the Data pane of a large model | Every frame rebuilt every table's field tree (10,000 fields: 10,000 nodes a frame, typing or not) and, with a search, compared them with it again | The trees are built once per snapshot and filtered once per keystroke (one pass over the fields); frames without a keystroke do no work on them. A match inside display folders opens its folders; Enter or Down arrow in the search box takes the focus to the first match | `the_data_pane_search_of_a_large_model_works_per_keystroke` |
| A list slicer row's click target | Already: the whole row (box and label, the item's pitch) is one hit, classic and new list slicers | Unchanged | `a_cut_list_label_shows_whole_in_its_tooltip` (render) |
| A long slicer label | Cut with an ellipsis, with no way to read it whole | Cut with an ellipsis, the whole label in the item's tooltip (list, new list and button slicers) | same test |
| A slicer box's contrast | The empty box drew in the theme's foreground (4.5:1 in every built-in theme), but the partly selected "Select all" box kept Desktop's light grey outline (1.7:1 on white) | Outside the classic look (a report without a theme, kept as Desktop draws it), the partial box is outlined as the other boxes: 3:1 at least in every built-in theme, light and dark | `list_boxes_read_at_three_to_one_in_every_built_in_theme` (render) |
| A dropdown slicer's list inside the window | Already: the list is an egui area kept inside the window (constrained), its items in a scroll area of at most 320 points | Unchanged | — |

Nothing is left of the audit (G222 closed on 2026-12-21).

## Insert: text boxes, buttons, shapes, images, page format (M11.20)

The **Insert** tab (after Home, as in Desktop; it shows the Report view) has the Elements group:
**Text box**, **Buttons**, **Shapes**, **Image** (`crates/ui/src/rich.rs`) and **Icons**. Each committed change is one
engine command, so Undo takes it back and the page re-renders; a reader's buttons are greyed.

- **Text box** inserts one (`textbox.add`, 280 × 110 in the middle of the page), selects it and
  opens the **editor in place**: the text over the box on the canvas, in the run styles it will
  have (bold, italic, underline, colour, size; links underlined; dynamic values on a tint; list
  paragraphs indented), and a toolbar above it: font family, size, **B** / *I* / U (Ctrl+B,
  Ctrl+I, Ctrl+U), font colour, left / center / right, bulleted and numbered list, a link for
  the selection (http, https or mailto; empty removes it), **+ Value** (the model's measures: the
  value is inserted as a token `«[Total]»` and becomes a dynamic value, evaluated in the page's
  filters) and **✔ Done** / **× Cancel**. A style button changes the selection, or the style of
  what is typed next when nothing is selected. ✔, a click on the page outside the box or another
  page commits: one `textbox.set` with the whole text, sent only when something changed; Esc
  cancels. A double click on a text box, or its right-click menu's **Edit text**, opens the
  editor again with its runs. The editor lays out the box with the app's bundled faces (the
  rendered page uses the run's own family) and with one alignment for the whole box when every
  paragraph shares it; bullets and numbers show as an indent there and are drawn on the page.
- **Buttons** opens the list Desktop shows: left and right arrows, reset, back, information,
  help, Q&A, bookmark, blank, page navigator, bookmark navigator, apply all slicers, clear all
  slicers (`button.add`); the new one is selected.
- **Shapes** opens a menu of the shapes of the public theme schema's `tileShape` list:
  rectangle, rounded rectangle (% and px), oval, line, triangle, right triangle, arrow, chevron
  and pentagon arrows, pentagon, hexagon, octagon, parallelogram, trapezoid, pill, heart, speech
  bubble and the snipped and rounded tabs (`shape.add {page, shape}`, 300 × 200 in the middle of
  the page, a line 300 × 40); the new one is selected. The renderer draws its tile shape, fill,
  outline and rotation (`crates/render/src/shapes.rs`). The Format visual tab's Visual group has
  the shape's cards: **Shape** (the tile shape, rounded corners), **Rotation**, **Fill** (switch,
  colour, transparency) and **Outline** (switch, colour, weight, transparency), each edit one
  `visual.format` (docs/formats/pbir.md, "Shape").
- **Image**: on the desktop, the Open dialog (PNG, JPEG, GIF, SVG, WebP); the shell reads the
  file (refused past 16 MB before it is read) and the app sends its bytes, so it works the same
  with a local file and a server (`image.add {data, name}`). In the browser there is no file
  dialog: the image comes from the server workspace's files (uploaded with `PUT
  /w/<id>/files/<file>`, [web-deployment.md](web-deployment.md)), listed by extension, and the
  server reads it under the workspace's path rules (`image.add {path}`). The engine checks and
  stores it as a report resource (docs/formats/pbir.md, "Text boxes, images, buttons and page
  format"). The Format visual tab's **Image** card (Visual) sets the scaling (normal, fit,
  fill) or replaces the picture (`image.set`; the palette's Change image too).
- **Action** (the Format tab's Interactions group, a button, image or shape selected): type (none, back, bookmark,
  drill through, page navigation, Q&A, web URL, apply all slicers, clear all slicers), the
  destination page (drill through: the drillthrough pages only), the bookmark, the web URL, the
  tooltip (`visual.set_action`). For a button, **Button style** edits a state (default, on hover,
  on press, disabled): text, font colour, fill, fill transparency (`visual.format {objects,
  state}`).
- **Page format** (Design › Customize page; the page shown): canvas background and wallpaper (colour,
  transparency, image with its fit), canvas size (16:9, 4:3, Letter, Tooltip, Custom with width
  and height) and vertical alignment (top, middle); Apply sends one `page.format` with what
  changed. A page set to Top is drawn at the top of the Report view in Fit page.
- **Clicking a button**: as in Desktop's editing view, a plain click selects a button (or an
  image or shape with an action) and **Ctrl+click** runs its action; a reader (`reader` role on a
  server) runs it with a plain click. Page navigation, Back, Apply / Clear all slicers and drill
  through (the selected data point, M11.19) change the page; a web URL opens in
  the system's browser (the browser shell: a new tab); a bookmark action applies its bookmark to
  the view (`view.interact`, below); Q&A actions are written but refused with a message.
- **Navigators** (Insert › Buttons › Page navigator / Bookmark navigator, `button.add`): a page
  navigator draws a button per page (hidden and tooltip pages left out unless its options show
  them), the page shown highlighted; a bookmark navigator a button per bookmark of its group (all
  bookmarks when it names none), the bookmark applied last highlighted. A click on one of their
  buttons is `view.interact {action: "page"}` or `{action: "bookmark"}` (Ctrl+click in the
  editing view, a plain click for a reader). A bookmark applied this way changes only the view:
  its page (unless Current page is off), the visuals it hides or shows (unless Display is off)
  and its filters (unless Data is off); the report, its undo history and the files are left as
  they were ([view-snapshot.md](view-snapshot.md), Interactions).

**Tests** (`crates/ui/src/tests/rich_ui_tests.rs`, egui_kittest on an engine session): insert a
text box, type, Ctrl+B, + Value, ✔ (the `textbox.set` paragraphs and the evaluated value), a
double click reopens it and Esc sends nothing; Insert › Image through the dialog stub and through
the workspace's files (the browser), a file past the cap refused before sending; Insert ›
Buttons, the action editor, a button state, a plain click that selects and a Ctrl+click that
navigates; Page format (the page drawn in the new colour, its new size, a background image);
the same frames in both shells; damaged snapshots. Screenshots: `rich_content_screenshots` in
`apps/bicraft-desktop/src/tests/shots.rs` (`--features gpu-tests`, `BICRAFT_DESKTOP_SHOTS`).

## The model diagram

The Model tab draws what the viewer's Model view draws (`renderModel`, `tableCard` and
`drawRels` in `crates/view/src/page.html`), from the same snapshot, so a local file and a server
look the same:

- **Layout** (`crates/ui/src/diagram.rs`, pure and unit-tested): the viewer's layered
  layout. Each relationship points from its "many" side to its "one" side; a table's layer is one
  more than the layers pointing at it (at most 8); tables in no relationship come last; a layer
  is a column of at most 10 cards, in the order the tables were first seen (cards keep their
  place across re-reads). Sizes are the viewer's CSS: 236 px cards, 33 px headers, 22 px rows,
  96 px between columns, 22 px between cards. The viewer saves no diagram positions; the app
  places the cards the file's layout places (docs/formats/diagram-layout.md), the others after
  them.
- **Cards**: a header with the table icon, the name and the column · measure counts; the
  columns with their type badge (`123`, `1.2`, `abc`, `date`, `t/f`, `bin`) and `ƒx` when
  calculated; a dashed line, then the measures (`Σ`, their format string; invalid ones `!` in
  red, underlined). Hidden tables and objects are dimmed. 12 rows per section, then "Show all"
  (up to 400).
- **Relationships**: a curve from the row of each column (the header when the row is not shown)
  on the facing sides of the cards, `*` / `1` at both ends, the filter-direction arrow at the
  middle (two for both directions), dashed when inactive; the hovered or selected one in the
  accent colour. Hovering shows the viewer's tooltip.
- **Pan and zoom**: drag or the wheel pans, Ctrl+wheel (or a pinch) zooms about the pointer
  (5 % to 400 %), the bar's `−` `+` `100 %` and **Fit** buttons. A diagram that fits is shown at
  100 % at the top left, as in the viewer; a bigger one is fitted. Everything is vector drawing
  and text at the screen's DPI, so it stays sharp at any zoom.
- **Details panel** (right): click a table, a column, a measure or a line. Tables: contents,
  relationships, the clickable list of columns and measures. Measures: valid / invalid / not
  validated, diagnostics, the DAX expression, format, folder, hidden. Columns: type, format,
  calculated, hidden, relationships. Relationships: both ends, cardinalities, cross filter,
  active. Measures and columns also list the measures whose DAX mentions them ("Mentioned in
  measures": a text search of the expressions, case-insensitive). Raw JSON at the bottom; ×
  or Escape closes it; nothing selected shows the model's summary and invalid measures.
- **Data / Model pane** (right-most, `crates/ui/src/model_explorer.rs`): the Data tab lists the
  tables with their columns, hierarchies (and their levels) and measures; the Model tab is the
  Model explorer (calculation groups and their items, cultures, data sources, functions,
  measures, perspectives, relationships, roles, shared expressions, tables, each with its
  count). A search box keeps the rows whose name holds its text. Only the rows in view, a few more and
  the focused one are laid out, and in the accessibility tree; Tab and the arrows bring the others. A click selects a table,
  column, measure, calculation group or item, hierarchy, relationship, role, culture, shared
  expression or data source in the details panel, whose Properties edit it through its
  commands: a calculation item's name, description, expression and format string expression
  (`calculation_item.set`), a hierarchy's name, description, display folder and hidden
  (`hierarchy.set`), a role's name (`role.rename`), description and model permission
  (`role.set`), a shared expression's name (`expression.rename`), description, query group and M
  text (`expression.set`); a culture and a data source are read-only (no connection string is
  shown). Right-click menus run the engine commands (new, edit, rename, delete); a calculation
  item dragged onto another takes its place (`calculation_item.set {ordinal}`).
- **Layout tabs** (under the diagram): the file's diagrams (`model.diagram.layouts`); a click
  shows one (view state), a double click or the menu renames it (`diagram.rename`), the menu
  deletes it (`diagram.remove`), `+` adds one (`diagram.add`). A layout other than the one of all
  tables draws only its tables; a table's menu in the Data pane adds it (`diagram.move`), adds
  the tables related to it (Add related tables, one `diagram.move`) or takes it out (Remove
  from layout, `diagram.remove_tables`).
- **Card options**, by layout tab (the background's menu, and the Properties pane with nothing
  selected; `diagram.set`): Database in the header (the literal database of the table's source, read
  with `sources.list`), Related columns in a collapsed card (on by default: the columns that
  relationships use stay among the twelve shown), Related columns first.
- **Light and dark** follow the app's theme (the design tokens: cards, the amber selection ring);
  English or French.
- **Bounded**: at most 300 cards and 1,500 lines (the viewer's limits, "drawing the first 300
  tables"); only the cards, rows and lines on screen are painted, and text smaller than 3 points
  is skipped. The layout is computed once per snapshot (and per "Show all").

The diagram code uses egui and the snapshot only (no threads, no files), so it can move into a
WebAssembly build unchanged.

## Interactions

What a click does is decided by the engine, exactly as for the viewer
([view-snapshot.md](view-snapshot.md), "Interactions"): the app only finds what was clicked and
sends the same `view.interact` action the viewer's page sends.

To find it, `bicraft-render` records a **hit map** while it draws (`RenderOptions::hits`,
`bicraft_render::hits`): for every place the viewer registers a click (`ixHit`, `ixMark`,
`ixRect` in `crates/view/src/page.html`), the region in report pixels, the action and the
tooltip rows. The regions are the drawn marks themselves, so they cannot drift from the picture:

| Where | Action |
|---|---|
| Slicer item (list, tiles, new list, buttons) | `slicer_toggle {value, ctrl}` (Ctrl+click adds or removes) |
| "Select all" | `slicer_select_all` |
| Dropdown slicer | a popup with the items and "Select all" |
| Between / before / after slicer | a popup with the two bounds → `slicer_range {from, to}`, Clear → `slicer_clear` |
| Relative date slicer | a popup (last / next / this, the number, the period) → `slicer_relative` |
| Text slicer | a popup → `slicer_text {text}` |
| Column, bar (clustered, stacked, 100 %), combo column, line point (a 7 px disc), pie or donut slice, funnel stage, treemap tile, table row | `select {point, ctrl}`, the point being the grouping values (`{c, v}`) |
| A mark of one of BIcraft's own visuals (a bar, a card, a matrix cell or header, box, bin, dot, node, ribbon, circle, tile, day, point, density cell, line point, a label or line of it) | `select {point, points?, ctrl}`: the rows the mark stands for, as their runtime selects them in Power BI (`bicraft_render::own_hits`); `points` when the mark stands for several points (a bin, a Sankey node) |
| A visual's background, when it is the source of the selection | `select {point: null}` (clears it) |
| Page navigator button, page tab | `page {page}` |
| Bookmark navigator button | `bookmark {bookmark}` |
| Action button (navigation, Back, Apply / Clear all slicers, Drillthrough on the selection, Bookmark) | `button` |
| A matrix row header's +/− (with "+/- icons" on) | `matrix_expand` / `matrix_collapse {path}` |

The topmost region under the pointer wins, and every visual catches the clicks over its own box,
as the viewer's page does. Hovering a data point shows its tooltip (category, legend value,
value, the highlighted part), formatted like the visual. The pointer need not be on it (G332): in a
line or area chart any height of the plot reads the nearest category, with a line and dots over it,
and a small mark is read from 5 px away; a click still acts only on what is under it
([formats/tooltips.md](../formats/tooltips.md#near-a-point)).

**Data points from the keyboard** (2026-11-24, `crates/ui/src/point_keys.rs`): with a visual
selected on the canvas, Ctrl+Right enters its data points (the hit map's distinct `select`
actions, in the order they are drawn); the arrows move between them instead of moving the visual,
Enter or Space selects the focused one, Ctrl+Space adds it, Escape clears the visual's selection
and leaves. The focused point has a ring in the theme's `focus` token and shows its tooltip. Each
key sends the action a click on that point sends.

**Cells of a table or matrix** (G190, 2026-12-18, `crates/ui/src/cell_select.rs`): a click on a
cell selects it (and still selects its row or value as before), Shift+click selects the cells
from the first one to it without changing the visual's selection, Ctrl+click adds or removes a
cell; with a cell's point focused from the keyboard, Shift and the arrows extend the selection
from it. The selected cells have an outline in the theme's `selection` token and are named as
selected cells in the accessibility tree. Ctrl+C, and Copy selection on the right-click menu
(Shift+F10 on the focused cell), copy them as tab-separated text, one line per row, under the
columns' headers when every row of those columns is selected; Copy value copies the one cell
right-clicked, a table's grouping cells and a matrix's row and column headers included. The
selection is view state: Escape, a click outside the cells or a change of the visual's data
clears it.

**Scrolling a visual whose items overflow it** (#35, 2026-12-17, `crates/ui/src/visual_scroll.rs`):
a table's or matrix's rows and columns, a multi-row card's cards and the categories of column,
bar and combo charts and of a waterfall's breakdown steps scroll in the Report view (the visual
selected or not), focus mode, Reading view and on the phone canvas, the same on the desktop and
in the browser. The thumb drags, a click on the track before or after it pages, the mouse wheel
over the visual scrolls it (and the page once the visual is at its end), and a press on the
scroll bar of a selected visual scrolls instead of starting a move. A bar runs down or sideways as
the renderer draws it (a bar chart's categories down, a column chart's sideways); a sideways bar
takes the sideways wheel (a trackpad's, or Shift with the wheel) and, on a chart, which has no bar
down, the plain wheel too. The scroll bar is a widget of the accessibility tree (role scroll bar,
its orientation, "Scroll the rows: rows 13–24 / 300", "Scroll the columns: …", "Scroll the
categories: …", its value the first item shown, 0 to the last first item); Tab reaches it, and with
the focus the arrows along it, Page Up / Page Down, Home and End scroll; Page Up / Page Down also
scroll the visual that has the keyboard focus (its bar down, else its only bar; its arrows still
move it, Ctrl+Right enters its data points). In a visual read from right to left the sideways bar starts at
the right, and its keys and those of the data points go to what is at the left and right on screen
([right-to-left.md](../dev/right-to-left.md)). A legend whose entries do not fit has a scroll bar of
its own ("Scroll the legend of Sales: entries 1–3 / 30"): the wheel over the legend scrolls it alone,
the keys once Tab has reached it. The first item shown is the app's view state
(`App::scroll`; a grid's first column under `bicraft_render::hits::across_key`, a legend's first
entry under `legend_key`), drawn by the
renderer (`RenderOptions::scroll`), never written to the file nor sent to the engine. One
mechanism serves every visual: the renderer draws from the reader's item and records a
`scroll_view` region (`bicraft_render::hits::scroll_view`: the items, the bar's strip, its
orientation and its thumb), and the app lays the scroll bar there. A chart's categories keep
their indices (`axes::Bands::from` places the reader's first category first), so its data
points, tooltips and labels are those of the categories drawn; the value axis keeps the range of
every category the chart reads, so it does not change as the categories scroll (Desktop's
behaviour here not observed). A grid scrolls sideways by whole columns; a matrix's row headers
scroll with its values (the renderer does not freeze them). The scroll range is the whole result: rows past the
snapshot's 1,000 are read as the reader scrolls (`visual.rows`, below).

Slicers scroll the same way since 2026-12-18 (`crates/render/src/slicers.rs`, `scrolled`): the
classic list (with its hierarchy chevrons) and the new list slicer draw the rows that fit whole
from the reader's row, "Select all" scrolling with the values and the search box staying on top; a
button slicer shares the visual's height between its rows of tiles down to 32 px a tile, then
scrolls by rows of tiles. A click or Ctrl+click on an item after scrolling selects that item (the
items' regions are drawn where the items are). A slicer lists up to 1,000 values, the rows the
snapshot gives a visual (300 before). Its scroll bar is named after the slicer ("Scroll Category,
Slicer: items 13–24 / 300"). A new search in the slicer (its `selfFilter`, read from the file)
shows the filtered list from its top (`visual_scroll::searched`). Desktop's scroll bar on
slicers, its step and a button slicer's least tile height were not observed: these are BIcraft's
choices. The dropdown's open list was already an egui list that scrolls.

**A slicer's items from the keyboard and in the accessibility tree** (G173, 2026-12-18,
`crates/ui/src/slicer_items.rs`): each item a list, new list, tile or button slicer shows
("Select all" and a hierarchy slicer's rows included) is a check box of the accessibility tree,
a radio button when the slicer is single select (the new list slicer by default, or Single select
on), named after its value as drawn, with its checked state ("Select all" mixed while some items
are selected) and its place among the slicer's items; they sit in a group (a radio group for
single select) named after the slicer, under the slicer's own node. The renderer records what it
drew of each item (`bicraft_render::hits::Check` on the item's hit). With the slicer focused (Tab)
or selected, Ctrl+Right enters its items on the first one shown; the arrows move between them
(a button slicer's tiles in reading order), Home and End go to the first and the last, Space or
Enter selects the focused item as a click does, Ctrl+Space adds or removes it as Ctrl+click does,
and Escape gives the focus back to the slicer. The focused item holds egui's focus (only it takes
Tab, so Tab leaves the items) and has a ring in the theme's `focus` token; an item past the ones
shown scrolls the slicer to it (`visual_scroll::reveal`). A change made from the keyboard is said
in the status bar, the polite live region ("V002: selected"), once the page shows it. The dropdown
slicer's open list is a group named after the slicer, of check boxes, or radio buttons for single
select; Ctrl+Right on the focused dropdown slicer opens it with its first item focused, Tab and
Space walk and toggle the items, and Escape closes it, the focus back on the slicer. 
The HTML viewer (`bicraft-cli view`, `crates/view/src/page.html`) does the same since 2026-12-18
(G175): over a slicer's drawing it lays each item as an element of role `checkbox` (`radio` for
single select, in a `radiogroup`), named after its value, with `aria-checked` (`mixed` for a partly
selected "Select all") and its place among all the items, in a group named after the slicer; the
same keys walk, select and leave them, the focused item only in Tab order, and the page's polite
live region says the new state. Its dropdown popup's items are check boxes or radio buttons the
same way, Ctrl+Right opening it.

Which visuals scroll (2026-12-17):

| Visual | Direction | Scrolls | In this change |
|---|---|:-:|:-:|
| Table and matrix: rows | vertical | yes | yes |
| Table: rows past the snapshot's 1,000 | vertical | yes since 2026-12-18: the bar spans the whole result, the rows read from the engine as the reader scrolls (`visual.rows`, below) | yes |
| Matrix: rows past the snapshot's 1,000 data rows | vertical | yes since 2026-12-18 (second lot): its body rows (members, subtotal rows, leaves) read from the engine in windows of 1,000, the bar spanning every body row (`visual.rows`, below); up to 5,000,000 data rows since 2026-12-23 (2,000,000 with several row fields of many values) | yes |
| Multi-row card: cards past the snapshot's 1,000 | vertical | yes since 2026-12-18 (second lot), as a table's rows (200 cards drawn before) | yes |
| Slicer of one field (classic list, horizontal tiles, new list, buttons): items past the snapshot's 1,000 | vertical (horizontal for tiles) | yes since 2026-12-18 (second lot), as a table's rows; the dropdown's open list since 2026-12-19 (below); range and relative modes need no list (a range's ends are the column's whole data) | yes |
| Hierarchy slicer: top-level items past the snapshot's | vertical | yes since 2026-12-18 (line lot): read from the engine in windows of top-level items, every row of the levels under each (`visual.rows`, below), up to 5,000,000 rows since 2026-12-23 | yes |
| Table and matrix: columns wider than the visual | horizontal | yes, by whole columns; a matrix's row headers stay in place when they take at most half its width (2026-12-18), else they scroll too | yes |
| Table and matrix: column headers while the rows scroll | vertical | stay on top | no (already) |
| Matrix: column groups past the first 60 | horizontal | yes, every group the snapshot gives (2026-12-18; past 60 groups the renderer builds only the columns in view and the last ones, and sizes every column from its header, its total and the first 8 rows, BIcraft's choice) | yes |
| Multi-row card (classic and Fluent 2) | vertical | yes | yes |
| Column, bar and combo charts: categories (`axes::scroll_bar`) | horizontal (vertical for bars) | yes, every category the snapshot gives (up to 1,000 since 2026-12-18; 40 for bars and 60 for columns before) | yes |
| Column, bar and combo charts: categories past the snapshot's 1,000 rows | horizontal (vertical for bars) | yes since 2026-12-18 (chart lot): read from the engine in windows of whole categories, every series of each (`visual.rows`, below), up to 5,000,000 rows since 2026-12-23; a continuous axis is drawn whole, small multiples scroll by panels (render.md) | yes |
| Line, area, stacked area and 100 % stacked area charts over a categorical axis: categories (`axes::scroll_bar`) | horizontal | yes since 2026-12-18 (line lot): since 2026-12-21 they scroll past the least category width as column charts do (Desktop 2.161.851.0; up to 400 categories fitted before); past the snapshot's 1,000 rows read from the engine in windows of categories (`visual.rows`, below); a continuous axis (dates, numbers) is drawn whole, no bar | yes |
| Waterfall: a breakdown's steps (`axes::stepped_scroll_bar` under Fluent 2, `axes::scroll_bar` else) | horizontal | yes, up to 1,000 categories (60 before 2026-12-18; a waterfall without a breakdown fits its 60 first categories); past the snapshot's rows since 2026-12-18 (chart lot), in windows of steps | yes |
| Slicer: classic list (and its hierarchy), new list, a button slicer's rows of tiles | vertical | yes | yes |
| Slicer: the dropdown's open list | vertical | yes (an egui list; since 2026-12-19 through every value, past the snapshot's read in windows, with a search over every value) | no (already) |
| Slicer: the classic horizontal tiles past the visual's width | horizontal | yes, a bar under the tiles (2026-12-18; BIcraft's choice: Desktop's arrows at the sides not observed) | yes |
| Decomposition tree: a level's members, levels wider than the visual | vertical, horizontal | yes (`decomp_scroll`, G34) | no (already) |
| Gantt: tasks and the zoomed time line | vertical, horizontal | yes (`crate::gantt_ui`, G99) | no (already) |

A table whose result has more rows than the snapshot gives (`SnapshotLimits::data_rows_per_visual`,
1,000) scrolls through all of them since 2026-12-18 (`crates/ui/src/visual_rows.rs`): its scroll
bar's range, thumb and accessible value span the whole result (`data.total_rows`), and when the
reader scrolls past the rows the app holds it reads the rows around the scroll position from the
engine, `visual.rows` ([mcp.md](mcp.md)), 1,000 rows from 200 above the first row in view, which the
renderer draws at their place in the whole result instead of the snapshot's
(`RenderOptions::windows`, `RenderOptions::read_further`); rows not read yet are pale lines for
the moment the window takes, and past half a second the visual says it is reading them
([render.md](render.md#scrolling-while-a-page-is-drawn-2026-12-22-g246-35)). The app keeps one window per table of the page shown (at most 1,000 rows
past the snapshot's, however far the reader scrolls; back within the first 1,000 the window is
dropped), drops it when the table's data in the snapshot changes (a filter, a sort, an edit) or
the page changes, and asks for one window per table at a time. The total row is the whole
result's in every window (the engine evaluates it), and the rows are banded by their place in the
whole result. Since 2026-12-19 the engine cuts every window from the visual's whole result,
evaluated once and kept between window reads (at most 16 results and 256 MiB for all the callers
of a session since 2026-12-24, or a larger one alone, up to 1 GiB; held as columns since 2026-12-23; keyed
by the data, the model, the visual, the filters under the reader's state and whose rows it holds: View as
or a server's roles), so scrolling through a visual evaluates
it once; a table's visual calculations and "Show value as" are computed over its whole result (up to
5,000,000 rows since 2026-12-23), then cut, so they scroll past the snapshot's rows too
([render.md](render.md#results-past-a-million-rows-2026-12-23-g165-35), with the bounds: 2,000,000
rows for a visual that groups by several columns of many values). What is not read is said
under the visual ("First rows only: 1,000 / 6,000,000") since 2026-12-23, and why in the status bar.
BIcraft's choice: the column widths come from the rows held (the window's), so they can change
between windows; Desktop's widths while it reads further are not compared.

The same windows serve multi-row cards (a card per row), slicers of one field (an item per row:
the classic list, its horizontal tiles, the new list, the button slicer and, since 2026-12-19, a
dropdown's open list, `crates/ui/src/slicer_dropdown.rs`, which draws only the rows in view and
whose search box filters the values held in place, or searches every value through the engine,
`visual.rows {search}`, when the snapshot holds only the first 1,000; a hierarchy slicer's
rows are not its items: it reads its top-level items as a chart reads its categories, below) and,
since the second lot of 2026-12-18, matrices
with row fields (`crates/ui/src/visual_rows.rs`, one window per visual of the page shown). A
matrix's window is a range of its body rows, not of its data rows: when its result has more rows
than the snapshot gives, the app reads its body rows from the first one, and `visual.rows` builds
them from the whole result (at most 5,000,000 data rows since 2026-12-23) as the
renderer draws them (the members in
the matrix's order, each expanded member's subtotal row on top or at the bottom, its children),
then gives the data of the window's rows and of the members above its first row, the subtotals
of those members and the grand total whole (`data.body`: every body row, the rows above the
window, its rows, the deepest level). The renderer draws the window at its place among every body
row (`bicraft_render::matrix_outline`, `tables::matrix_body`), so the scroll bar's range, thumb and
accessible value count every body row and the subtotals and grand total are the whole matrix's;
its column groups come from its grand total's levels too, so every window has the same columns
(the column window past 60 groups unchanged); its visual calculations and "Show value as" are
computed over the whole result, then cut. A larger matrix scrolls through the snapshot's rows, said
under it and in the status bar ("The visual's rows past those shown first could not be read: …").

Charts read their categories through the same windows since the chart lot of 2026-12-18: a
column, bar or combo chart, or a waterfall with a breakdown, whose data in the snapshot is
truncated reads its categories from the first one in windows. A chart's rows are category ×
series, so a window is a range of categories with every series of each (at most 1,000 categories
and 5,000 rows), cut from the chart's whole result (at most 5,000,000 rows) in the order the
renderer lays the categories out (`data.categories`); the renderer places them at their index
among every category, so the category scroll bar's range, thumb and accessible value ("Scroll
the categories: categories 4981–5000 / 5000") count every category, and takes the legend's
series from the whole result, so the legend and the series' colours stay the same from window to
window. A waterfall's breakdown scrolls by steps: its window starts on the category that holds
the first step asked for, after the category its first steps change from, and says where its
steps lie among all of them (`bicraft_render::waterfall_steps`, the renderer's own count). The
value axis spans the categories held, as it spanned the snapshot's (Desktop's is not observed).
A chart over a continuous axis (dates or numbers not set categorical) is read whole, its points reduced
for drawing; small multiples are read in windows of multiples, an axis expanded several levels in windows
of its categories. A waterfall expanded several levels keeps the snapshot's, and says so. Microsoft Learn ("Data point limits and strategies by visual type") gives Desktop's windows
as 500 categories for column and bar charts and 30 for a waterfall with a breakdown; BIcraft's
are 1,000.

Line, area, stacked area and 100 % stacked area charts over a categorical axis scroll their
categories since the line lot of 2026-12-18: since 2026-12-21 they show as many categories as fit
at the least category width (20 px) and scroll past them as column charts do, as Desktop
2.161.851.0 drew them (docs/dev/render.md, "What Desktop drew of overflowing visuals"; up to 400
categories fitted before, then 400 at a time from the reader's first one), with the column charts' scroll
bar (thumb, track, wheel, keys, its accessible name and value), and past the snapshot's 1,000 rows
they read their categories through the same windows, the legend's series and colours the whole
result's. Over a continuous axis (dates or numbers not set categorical) a line or area
draws its whole range, its points reduced, without a bar. Microsoft Learn gives no numbers for these charts:
"Data point limits and strategies by visual type" (read 2026-12-18, updated 2026-11-27) refers line
and area charts to "High-density line sampling in Power BI" (read 2026-12-18, updated 2026-11-20),
whose sampling is for line and area charts over a continuous x-axis only (at most 3,500 points
shown, 60 series), and gives a combo chart the column chart's strategy (windows of 500
categories). Neither page says what Desktop does on a categorical axis; Desktop 2.161.851.0 scrolled
such a line as a column chart (10 or 11 categories of a 300 px chart, its first 1,000 categories
read). A hierarchy slicer
(a slicer of several fields; BIcraft lists its top level, its chevrons do not expand it) reads its
top-level items in the same windows when its result has more rows than the snapshot gives: a
window is up to 1,000 values of its first field with every row of the levels under each (at most
5,000 rows, from a result of at most 5,000,000), so its scroll bar spans every top-level item. Learn
gives Desktop's slicers windows of 200 values.

The HTML viewer (`crates/view/src/page.html`) scrolls the same visuals since 2026-12-18: tables
and matrices both ways (a matrix's row headers frozen as above), multi-row cards, list, new list
and button slicers, a classic slicer's tiles sideways, and (2026-12-18, second lot) the categories
of column, bar and combo charts and a waterfall's breakdown steps. Each bar is an element of role
`scrollbar` with its orientation, value, range and label (the app's words; a chart's and a
slicer's name the visual), over the drawing: its thumb drags, its track pages, the wheel scrolls
(Shift or a sideways wheel across) and it takes the same keys. The positions are the page's view
state. A chart draws its categories from the reader's first one (`scrolledBands`, as the
renderer's `Bands::scroll_to`), reads up to 1,000 of them (`MAX_SCROLLED_CATEGORIES`) and keeps
the value axis of every category read; its thumb's place and length follow the whole range. The
page's waterfall gained its Breakdown well for this (`waterfallBreakdown`, `steppedBands`,
`stepLabels`: the renderer's steps, Other step and colours, value axis and labels; since
2026-12-21 also the Fluent 2 thinner bar, `STEP_BAR`, and the plot moved for a first 35° label,
`turnedPlotLeft`). A small multiple's panels keep their first categories; since 2026-12-21 the
grid of small multiples scrolls by rows of panels through every multiple, reading the windows
past the snapshot's rows through the view's `rows` interaction (render.md "Small multiples and
expanded axes past the snapshot"). In high contrast, where the server draws the page, the page
sends the positions as `s` and the server draws from them (`RenderOptions::scroll`;
[view-snapshot.md](view-snapshot.md#high-contrast-2026-12-01-no-snapshot-field)).

BIcraft's visuals are **highlighted** by a data-point selection elsewhere on the page when
they have a field in a measure role (they declare `supportsHighlight` since 2026-11-24,
`interaction.mode` `highlight`: highlighted parts over dimmed marks, or dimmed units,
[formats/bicraft-visuals.md](../formats/bicraft-visuals.md) "Highlights"), filtered otherwise and
by slicers (the Venn diagram is always filtered), and their
selection is saved by `bookmark.capture` as the container's `highlight` (public bookmark schema
2.1.0: one `SelectorsByColumn` per point, a `Comparison` per column, a table row's columns in
one `And`, with the visual's measures and `filterExpressionMetadata`, as Power BI Desktop
2.161.851.0 writes it: [interaction-oracle.md](../dev/interaction-oracle.md#selections-over-several-tables-points-without-data-bookmarks-groups)) and restored by
`bookmark.apply` and a reader's bookmark (`crates/engine/src/interact_highlight.rs`).

The renderer also draws the interaction state the viewer draws: a point the selection leaves
out at 40 % opacity in its own visual, a table row under a 60 % white veil, and highlighted
visuals with the full mark at 40 % and the highlighted part opaque over it (columns and bars,
stacked and 100 % ones, combo columns, funnel stages, pie and donut slices as a share of their
area, treemap tiles as a share of their height). `bicraft-cli render` shows the same when the session
has a reader state.

**Tests** (`apps/bicraft-desktop/src/tests.rs`): pointer clicks on the window (egui_kittest) on a
slicer item, Ctrl+click, a column and the chart's background; after each, the app's `report`
snapshot equals that of a separate session that ran the action page.html sends for the same click
(`slicer_and_data_point_clicks_match_the_viewer`). The page the app draws is byte-identical to
`bicraft-cli render`'s (`report.render`) at the same scale (`pages_equal_bicraft_render`).
BIcraft's visuals: `crates/ui/src/tests/own_visuals_ui_tests.rs` (a click, Ctrl+click and the
keyboard on the BIcraft bullet filtering a table) and
`crates/engine/tests/report/own_visual_interactions_tests.rs` (each of the ten as the source and
the target, the bookmark round trip, the viewer's drawing).

**A press belongs to what was under the pointer when it went down** (`crates/ui/src/press.rs`, G1224), in the window, the browser and the
embed page. What the window draws before the release (the look of a button under the pointer, an answer of the server) neither loses the
click nor gives it to what took the place; and a press is as long as the hand made it: what frames took over 0.1 s does not count in the
0.8 s past which egui sees no click. A press held, dragged or let go elsewhere still clicks nothing.

### Edit interactions (M11.15)

Desktop's mode for setting how a selection in one visual reaches the others. **Edit
interactions** on the contextual Format tab (Interactions group, as in Desktop) turns it on and off; Escape
turns it off; readers cannot enter it (the button is greyed, and a session that becomes
read-only leaves the mode). While it is on, the visual selected on the canvas is the source and
every other visual with fields shows an icon strip at its top-right corner: **Filter**,
**Highlight**, **None**, only the ones the pair can take (Desktop's rules from the interaction
oracle: a slicer only filters; cards, KPIs, tables, matrices, line and area charts, maps,
slicers… cannot highlight, so they show Filter and None). The current effective mode is marked;
the default (no rule) is marked with a lighter look and its tooltip says "Default: Highlight" (or
"Default: Filter"). A click on an icon runs `page.interactions` with that one rule (one undo
step, Ctrl+Z restores); a click on the default removes the rule. Data points stay clickable, so
the page previews the rules being edited, as in Desktop; leaving the mode clears the data-point
selection. The report-wide defaults are **Interaction settings** (`report.settings`): "cross
filter by default" (Desktop's report option "Change default visual interaction from cross
highlighting to cross filtering", followed by the viewer) and "Drilling filters other visuals"
(stored; the drill follows each visual's own "Apply drill down filters to", a visual without it keeping the drill to itself, as Desktop 2.160.1151.0 does). See docs/dev/design.md "Edit interactions" for the drawing and
`crates/ui/src/interactions.rs` for the code; tests in `crates/ui/src/tests/interactions_ui_tests.rs`,
screenshots in `interactions_screenshots`.

### Drill, drillthrough and page tooltips (2026-11-06)

As in Desktop's reading view, and the same in the browser (`crates/ui/src/drill.rs`; the rules are
the engine's, docs/history/view-snapshot.md "Drill, drillthrough and page tooltips"):

- **Header icons.** Hovering a visual with a drill hierarchy (two or more columns or hierarchy
  levels on its axis or matrix rows) shows four icons at its top right: Drill up (↑, greyed at the
  top level), drill mode (↓ in a circle, highlighted while on: a click on a point then drills
  into it), Go to the next level (⇊) and Expand all down one level (the fork), greyed at the
  lowest level. Each is a labelled button of the accessibility tree and sends `drill_up`,
  `drill_mode`, `drill_next` or `drill_expand`.
- **Right click** on a visual adds, above its commands: Drill down (on the point clicked), Drill
  up, Show next level, Expand to next level; on a matrix row header Expand and Collapse >
  Selection, Entire level, All; on a point of a visual that holds a drillthrough page's field,
  Drill through > the pages: a page of this report, or of another report as "Page (File.pbip)"
  when the report allows cross-report drillthrough (a page of this report set as a cross-report
  target is greyed with the reason). The menu also has
  **Keep drill state** (`view.keep_drill`): the drill and expansion are written into the report,
  as Desktop saves them.
- **Drillthrough** opens the page filtered on the point (and the source visual's filters with
  "Keep all filters"); its Back button (or a `Back` action button) returns. A page of another
  report opens that report in a tab of its own (a workspace file in the browser), filtered once
  it is loaded; its Back opens the source report again.
- **Matrix +/−.** With the matrix's "+/- icons" on, each row header with children has a + or −
  that expands or collapses that member.
- **Report-page tooltips.** Resting the pointer on a point of a visual whose tooltip is a report
  page (set, or "Auto" from the page's tooltip fields) asks the engine for that page under the
  point (`tooltip`, after 0.25 s), then draws the page small under the pointer (at most 480 points
  wide) instead of the default tooltip; leaving the point hides it.

Tests: `crates/ui/src/tests/drill_ui_tests.rs` (hover icons and their clicks, drill mode, matrix
+/−, right-click Drill through and Back, a drillthrough to another report's page, a tooltip page
appearing, the same frames in both shells); screenshots with `--features gpu-tests` (`drill_screenshots`, `BICRAFT_DESKTOP_SHOTS`).

### View as (2026-11-18)

Desktop's Modeling › View as, the same in the browser (`crates/ui/src/view_as.rs`; the rules are
the engine's, docs/history/view-snapshot.md "View as"): **Modeling › View as** (the Modeling tab's last
button, highlighted while on) opens the View as roles dialog: None, Other user with the
user's name (what `USERPRINCIPALNAME()` returns), a check box per role of the model, OK and
Cancel; it opens on the current state. OK sends `view.interact {action: "view_as"}`. While it is
on, a banner under the ribbon says "Now viewing as: East, West (user)" with **Stop viewing**, in
every view (Report, Data, Model). It is view state: nothing becomes unsaved. A reader may use it
(each viewer of a server has its own, which only narrows what the reader reads).

Tests: `crates/ui/src/tests/view_as_ui_tests.rs` (open, a role and OK, Other user, Stop viewing,
None and Cancel, French, a reader); screenshots with `--features gpu-tests`
(`view_as_screenshots`: `view-as-dialog-*`, `view-as-banner-*` in light, French, dark).

## Power Query editor

Home › Transform data opens the editor (`crates/ui/src/pq_editor.rs`, `pq_tabs.rs`; the
commands are in [mcp.md](mcp.md), "Power Query editor"). Its changes stay in the window until
Close & Apply (`query.apply`, one undo step); closing with changes asks first, and so does the
Advanced editor's Cancel when its text was changed (Discard / Keep editing; BIcraft's own
design, as is the drag and drop below).

- **Layout.** The tab row and the ribbon's card are the main window's: one height whatever the
  tab, an arrow at each edge while the ribbon is wider than the window. The formula bar shows two
  lines, six once its chevron expands it, then scrolls. The forms, questions and messages under it
  scroll too, so a text of any length leaves the panes in the window. The preview follows the
  Data view's grid: lines between cells, numbers on the right.
- **Live preview** (G120, BIcraft's own; `crates/ui/src/pq_live.rs`): 400 ms after the formula of the step was
  last changed, the preview shows its first rows, before Apply formula, and a line under the bar says that they
  are not applied yet. The query itself does not change; the commands on the columns wait until the formula is applied.
  A formula that does not parse, or fails, says why under the bar and leaves the last rows in place. A query that reads
  a connector is not run as it is typed (each pause would ask the database or the service): the line says to apply it.
- **Expand column** reads the column's nested columns from the data (`query.expand_columns`)
  and lists them with check boxes, all ticked, "(Select all columns)" first and "Use original
  column name as prefix"; when the column has more values than were read, "The list may be
  incomplete" and Load more. A column of records expands with `Table.ExpandRecordColumn`.
- **Group by** takes several new columns (Add aggregation), and the gear reopens them all.
- **Detect data type** (Transform, a column header's menu) reads the first 200 rows
  (`query.detect_types`) and adds the Change type step of the columns picked, or of every column.
- **Add column › Standard** with several columns picked works between them, in click order;
  **Invoke custom function** lists the function queries and offers, for each parameter, the column
  of its name, another column or a value.
- **A column header's Drill down** makes the query the column's values; **Add as new query** makes
  a new query of them. **View › Go to column** picks a column and scrolls to it.
- **Combine files** (Home, and the menu of a column of files) shows the example file, what is read in it and its first
  rows; every file is then read the same way, through the query *Transform Sample File* (`query.combine_files`).
  **View** shows or hides Query settings and the Formula bar, and has Monospaced and Show whitespace.
- **Query groups.** A query dragged onto a group's row joins the group, onto Other queries
  leaves it (by keyboard: the query's menu, Shift+F10, Move to group). A group dragged onto a
  sibling group takes its place; on a focused group row Alt+Shift+↑ / ↓ moves it, as its menu's
  Move up / Move down do. The order is written at Close & Apply (`query_group.order`).
- **A column header's menu (#36).** A right click on a preview column header, or Shift+F10 or
  the Menu key on a focused one, opens the column commands: Remove columns, Remove other
  columns, Duplicate column, Remove duplicates, Remove errors, Sort ascending and descending,
  Change type (the type badge's types), Replace values, Split column, Group by, Fill down and up,
  Unpivot columns, Unpivot other columns, Rename column, Copy (Ctrl+C), Add column from examples, Combine
  files (a column of files), Split by number of characters, Split where letters or digits change, Replace
  errors, Detect data type, Move to beginning and to end, Drill down and Add as new query. Each step command adds the step its ribbon button
  adds; Unpivot columns, which has no button, is the `unpivot` step over the picked columns
  instead of the others. They act on the picked columns when the header is picked, else on its
  column alone, which becomes the pick; the commands that read one column (Duplicate, Sort,
  Split, Rename) are disabled, with their reason on hover, when several are picked. Not in the
  menu: Merge columns and the text formats, which are on the ribbon.
- **A preview cell's menu (#36).** A right click on a preview cell, or Shift+F10 or the Menu key
  on a focused one, picks the cell's column alone and offers Copy (the value as text, null as
  nothing), the column's filters applied to the value (the ones its filter menu offers: equals
  and does not equal, plus begins with, ends with, contains and does not contain for text, and
  the comparisons for numbers; the step is the one the filter form adds with that value typed,
  and a date or date/time is written as a `#date` or `#datetime` literal as the value list
  writes it) and Replace values with the value filled in. The filters are disabled, with the
  reason on hover, on a null cell and on a time, duration or date/time/zone column. Not in the
  menu: Drill down and Add as new query, which are in the column header's.
- **Responsiveness (G221).** Each step's preview, once read, is kept for the window's life
  (`crates/ui/src/pq_cache.rs`, 32 MiB of answers, the least recently used dropped first), under
  a key of what its evaluation reads: the steps up to it (names and M), the folder, the
  connectors and the drafts of the other queries. A step shown again evaluates nothing; an edit
  changes the keys of the steps from it down, so those are read again and the previews of the
  steps above it stay. Renaming a step (its name field or its Properties) or a query is an edit
  that changes no evaluation: the previews and folding indicators follow the new names and
  nothing is evaluated. One preview is read at a time: steps clicked while one is read wait,
  only the step shown last is read next, and the preview being read is stopped (its own cancel
  flag, `source::CallFlags`; it answers "cancelled by the client" and is not shown) so the step
  shown is read sooner. The local file worker hands the flag to the session; on a BIcraft server
  (`Client::command_until`, `apps/bicraft-desktop/src/remote.rs`) and in the browser (an aborted
  `fetch`) that request's own connection is closed, which raises the flag of that request alone
  on the server ([web-deployment.md](web-deployment.md), "Cancellation"). Closing the tab stops
  it too. The session keeps the tables of the steps a preview evaluated whole
  (data-sources.md, *Step tables kept between previews*): a preview after an edit of a step
  starts from the table of the step above it, so an edit below a group by does not read and
  group the file again, a step renamed or moved in between included. Home › Refresh preview forgets the previews kept and the session's step
  tables and reads the step shown again (a source file changed on disk is read again anyway). The folding indicators of a
  query that calls no connector are said without evaluating its steps (`query.folding`, mcp.md).
  The previews evaluate on the session's worker thread, as every command does, so the window
  never waits for them. The measured table is in [gaps-done.md](gaps-done.md#g221-power-query-editor-responsiveness-2026-12-21-closed-2026-12-22).
  Every column action (Remove columns and Remove other columns, Change type, Replace values,
  Remove duplicates, Remove errors, Fill, Unpivot, and the header menu's) takes every column
  picked: the test picks 50 of 60.

Tests: `crates/ui/src/tests/pq_editor_ui_tests.rs`, `pq_tabs_ui_tests.rs`, `pq_folding_ui_tests.rs`,
`pq_header_menu_ui_tests.rs`, `pq_speed_tests.rs`.

## File dialogs

Every native dialog of the desktop (Open, Save As and the export targets, Get data's file and
folder, the New project folder, Insert › Image, Import a visual from a file, a form's Browse…)
is rfd's asynchronous dialog (`apps/bicraft-desktop/src/dialogs.rs`): on macOS a sheet on the
window, on Windows and Linux a dialog rfd runs on a thread of its own. The window's thread
starts it and polls it at each frame (the dialog wakes the window when it answers); the answer
goes to a slot the UI looks at each frame, the shape the browser's file input already had
(`bicraft_ui::shell::Slot`). The code that asked takes the answer on the frame it arrives, under
the key it asked with (`crates/ui/src/dialogs.rs`).

Why: a blocking dialog runs its own modal loop, and the UI's frame runs inside winit's event
handler. On macOS that loop sent the trackpad's events back into winit while the frame was still
running, and winit aborted the app ("tried to handle event while another event is currently
being handled"; public issue #29, winit's own issue #3992). With no modal loop inside the frame,
the window keeps drawing while a dialog is up. One dialog at a time: Open, Browse… or Choose
where… pressed again while one is up starts nothing, and a cancelled dialog changes nothing.

## Files a refresh reads

A report opened from disk may read no file of the computer ([threat-model.md](threat-model.md)), so its CSV
files and workbooks need the user's agreement before a refresh. **Refresh** then opens **Allow access to files**
(`crates/ui/src/file_access.rs`): the folder that holds every file the queries name (`sources.list`; a
whole disk is never proposed), **Allow and refresh**, **Choose a folder…**, Cancel. It runs
`model.refresh {data_root}`; the folder and those inside it can be read until the report is closed. When the
refresh also reaches a database or the web that nobody allowed, one question holds both: **Data of this project**
(`crates/ui/src/data_age.rs`) names the sources and the folder (G618). A
report made in the window has its folder already, from Get data. The Power Query editor of a report just
opened asks the same question for the query it shows (**Allow**), and the Data view of a table whose rows were
never read has a **Load data** button (G618).

A project over files saved without its rows (by 0.14 or before, or by another program) says **Data not loaded** in
the status bar since 2026-12-25 (#50, G814). A click opens **Data of this project**, which lists the tables not loaded and
names the folder of their files; **Allow and refresh** reads them, **Choose a folder…** takes another one: one question
since 2026-12-31. Nothing is read, and no rule on files changes, before the user agrees. What each place shows of such a project (walked on an engine session, Linux,
2026-12-25; the browser app by its settings in the same test, not in a browser; no value is made up since
2026-12-29, G1092):

| Place | Before | Now |
|---|---|---|
| Status bar | nothing | **Data not loaded**, which leads to the rows |
| Report view, focus mode, a visual shown as a table, mobile layout | made-up values, no way on | "There is no data yet" and the fields of each visual, with the status bar's button under them |
| Reading view | made-up values | the same words, and **Data not loaded** in its status bar; the age of rows that are there is not told to a reader |
| Browser app over `bicraft-cli view FILE` | made-up values | the same; the dialog says to start the page again with `--data-root` |
| Data view | **Load data**; where no folder can be chosen, the engine's refusal, which names `data_root` | the same button; else who can allow the folder, and how |
| Model view | the model: it shows no rows | the same, with the status bar's button |
| Power Query editor | asks for the folder; where none can be chosen, the refusal, which names `data_root` | asks for the folder; else who can allow it, and how |
| DAX query view | the refusal, which names `data_root` and `--data-root` | **Load data**, as the Data view |
| `model.data_state` (CLI, MCP) | no table, `missing` empty | the tables in `missing`, and `files: true` |

In French the refusal is translated without the parameter's name (`engine_phrases.rs`).

**Load** in Get data and **Close & Apply** in the Power Query editor read the rows of the tables they changed at
once (`crates/ui/src/data_load.rs`, `model.refresh {tables}`), from a file or a database, and the status bar says how
many. A PBIX does so for a table of a database: its rows are held in memory, where every visual reads them, and the next
save writes them (`model.refresh {hold}`, G618). The project keeps them ([data-sources.md](../formats/data-sources.md#the-rows-a-project-keeps-g270)), so that it opens
with its data. Files loaded into a PBIX, and a server's workspace, are left to **Refresh**: there it writes the file, or
the server's policy decides. A refresh that lacks a user name and password opens **Data source settings** on that source and
goes on once they are given.

## Stopping a long command (2026-12-29, G1103)

While a save, a refresh, a conversion, a render or an export runs, the status bar says what is being done (the
table that loads or is written, its rows, the file being put together, the pages drawn), and after half a second
a **Stop** button stands beside it. It stops that command only, not those behind it; the bar says "Stopping…"
until the engine has let go of it, a second or two at most, then "Stopped. Nothing was changed.": the file on the
disk, the rows, the unsaved edits and the undo steps are those of before, and no temporary file is left. A command
whose file is in its place already is done, and says so as usual. The browser app has the same button: the request
is given up, which stops the command on the server. Closing the document's tab stops its previews, never a save.
The code is `crates/ui/src/stop_ui.rs`; the query view's own Cancel stops queries only.

## The last state of a report (2026-12-27, G936)

A report opened again shows at once the page, the slicers and the filters it was left with (not the page saved in the file; `BICRAFT_LAST_STATE=off` turns this off), and the values its visuals had, while the file is
read behind ([storage-engine.md](storage-engine.md#the-last-state-of-a-report-cratesenginesrcpreview_lastrs-2026-12-27-g936) says what is kept, where, and when it is not
shown). `crates/ui/src/last_state.rs`, the same in the browser:

- the status bar says **Updating data…** with an icon while the page shows values of an earlier session, then **Data up to date** for three seconds: a
  live region of its own, which a screen reader hears wherever the focus is; each visual that shows such values says so in its description, after its alt text, in the window and in
  the text a browser gives a screen reader;
- a visual replaced by the same values does not move: the page is drawn again and is the same picture, a table scrolled stays on its rows, which are not read again, and the cells selected stay selected;
- a visual that has nothing to show yet says **Loading…** on itself, after 0.4 s;
- what the person does goes first: the page being evaluated behind stops at the first request (`Link::asked`, raised by the window after it sent
  one), the request is answered, then the rest goes on. What was computed is not computed again. `bicraft-cli view` does the same
  (`ViewHandle::asked`), and gives the page shown first, then the other pages and what the checks of the file find;
- **a snapshot that changes nothing on the page shown draws nothing** (`same_page.rs`): the data of the other pages and the checks come after
  the page's own, and the picture drawn, a phone's sharp pieces included, becomes that of the new snapshot.

The control channel does not say the app is idle while a value of an earlier session is shown.

## Pages that turn by themselves (2026-12-30)

For a report on a screen in a hall: full screen, the pages one after the other in a loop, their figures kept
fresh. The same in the browser app. It is view state of the window (`crates/ui/src/play.rs`): the report is never
changed and no engine command runs.

To start it:

| From | How |
|---|---|
| The View tab, the reading view's toolbar | **Play pages**; the arrow beside it opens the time of each page and the list of pages |
| The keyboard | Ctrl+Shift+F |
| The command line | `bicraft Sales.pbix --play 20s`; `bicraft-cli view Sales.pbix --open --play 20s` |
| An address | `…/view/app/?play=20s`, or `&play=20s` on an embedded report ([server-mode.md](server-mode.md#a-report-on-a-wall-screen-2026-12-30)) |
| An agent | `ui.set {"play": true}`, or `{"play": {"seconds": 20, "pages": ["Overview"]}}`; `{"play": false}` ends it |

- **The pages** are those a reader is shown, in the report's order: never a hidden page, nor one of a tooltip or a
  drillthrough. The list of the arrow leaves some out. Each stays 20 s, or from 5 s to 1 h. The choice is kept with the
  preferences, a page left out as a number that names neither the report nor the page.
- **With the keyboard and the pointer.** A click, a key, the wheel or a touch pauses: a bar at the foot of the page says
  so, with the page's place and the buttons Previous page, Continue, Next page and End. The click does what it always
  does. Space goes on, and so does a minute without anything; the report then has its own filters, sorts and selections again (since
  2026-12-31, `view.interact` `reset` with `keep_roles`: the roles of View as stay). Left and Right (or Page Up
  and Page Down) turn the page, paused or not, and the new page has its whole time. Escape ends: the window comes back as it was, on
  the page shown. The pointer goes away after 3 s without moving, with the tooltip and the buttons it had opened.
- **Figures.** A page's time starts once its figures are on screen, and the page before it stays while they are being computed (a minute
  more at most). A page that never gets them gives way after 5 minutes. A visual that says it has no data holds nothing back.
  The next page is drawn ahead, so a turn shows it at once.
- **Refresh.** New figures come on the page shown, and its time goes on. Those on screen stay while the new ones are computed (a minute at most), so the page does not empty itself. A page taken out of the report gives way to the
  one after.
- **A connection lost** is said on the page with the seconds before the next try (0.5 s, then twice as long each time, up to 15 s); the pages go on turning with the
  figures there are.
- **Accessibility.** One page replaces the other without any movement, whatever the system's setting for reduced motion. A screen
  reader hears each page's name once, and finds the Pause button even while it is not drawn.
- **The screen stays on** while the loop runs, paused or not, and is given back at its end: `SetThreadExecutionState` on Windows, an IOKit
  assertion on macOS, `org.freedesktop.ScreenSaver` on Linux (crate `keepawake`), the
  [Screen Wake Lock API](https://www.w3.org/TR/screen-wake-lock/) in a browser. Where the system refuses, the screen goes off as usual.

## Live reload

A local file or project is watched as `bicraft-cli view` watches it (`bicraft_engine::watch`: the
paths, sizes and modification times of the model and report files, polled every 150 ms; a change
is re-read once it has been still for 300 ms). What is compared is the state of the files before
they were read, so what another program writes during the read is read again. After a minute in
which nothing was asked of the session nor changed on the disk the files are looked at once a second, and
never so often that looking takes more than a fiftieth of the time (thousands of files, a slow
share; `Watcher::wait`). A message about a file that did not read goes once it reads. What another program changed comes in beside the
unsaved edits (`file.take_changes`), and the status bar says so; the window asks only when both changed the
same thing ([several-programs.md](../dev/several-programs.md)). The session runs on a worker thread, so the window
never waits for a read or an evaluation. While visuals wait for their data (a snapshot computes
for a bounded time), the snapshot is taken again until every visual has it. The reader state
(slicers, selections, page) is kept across re-reads.

## File › Options and settings (G63, G106)

**What Desktop shows** (Power BI Desktop 2.160.1233.0, Store, French UI, dark theme, observed
on 2026-12-14 on a synthetic one-table PBIX written by `bicraft-cli`; window captures kept outside
the repository). File › Options and settings is a page with two entries, each an icon and a name:
Options and Data source settings. Options opens a modal dialog, about 1,000 × 800 at 100 % scale,
titled "Options" at its top left, with a close button at the top right. On the left, a list of
pages under two uppercase headings: GLOBAL (Data load, Power Query editor, DirectQuery, R
scripting, Python scripting, Security, Privacy, Regional settings, Updates, Usage data,
Diagnostics, Preview features, Save and recover, Report settings, Copilot) and CURRENT FILE (Data
load, Regional settings, Privacy, Auto recovery, Semantic model settings, Query reduction, Report
settings). The page shown has a filled row with an accent bar at its left; a vertical rule
separates the list from the page. The page on the right has no title of its own: it starts with
its first section heading (semibold, larger than the body), then check boxes, radio groups,
lists, number fields, helper paragraphs, small information icons and "Learn more" links; it
scrolls inside its own area, with its own scroll bar, only when it is longer than the dialog. OK
(filled with the accent) and Cancel sit at the bottom right. The dialog always opens on Global ›
Data load, with the keyboard focus on that row of the list. A change applies only on OK: a check
box changed, then Escape, then the dialog opened again showed the file's value. Desktop's dialog
has no search box. Data source settings is a smaller dialog: a title, one sentence, two radio
buttons (data sources in the current file, global permissions), a search box with a sort button,
the list of sources with their icons, Export PBIDS, Edit permissions… and Clear permissions (with
a menu), and Close at the bottom right.

**BIcraft's page and dialog** (`crates/ui/src/options_page.rs`, `options_dialog.rs`). The File
view's Options and settings page has the same two entries; either closes the File view and opens
its dialog over the document (Optimize › Optimization presets › Customize… opens Options at
Current file › Query reduction). With a file, Options and the title row's Settings button open it
on Current file › Data load, the page with the most settings. With no file the File view has the
page too and the Settings button works: the dialog shows over the File view with the GLOBAL pages
only (the search too), on Global › Regional settings, and Data source settings says why it cannot
run. The Options dialog, at most 980 × 832 and smaller in a smaller
window (the whole page list shows without scrolling once the window is about 900 points high),
follows Desktop's arrangement: the title and a close button, the page list under GLOBAL and CURRENT
FILE (a row of the shown page filled in `selected` with a 3 px `accent` bar and its name in
semibold, so colour is not the only signal), a rule, the page on the right with its title (BIcraft's
addition, 16 semibold, also a polite live region, so a screen reader hears the page that opens, as
"Report settings, current file page") and its sections (14 semibold), OK and Cancel at the bottom
right, and at the bottom left how many changes OK will apply. Every page is
drawn from one table (`options_dialog::ITEMS`): each row has its page, section, label, helper
text and control. Changes are pending until OK, which runs one command per target with every
value changed (`model.set`, `report.settings`, `report.query_reduction`, `source.firewall`) and
saves the window preferences (type detection for Get data, Save automatically, the language, the logo); a change taken
back is no change. Cancel, the close button and Escape drop everything. Each page reads its values
back from the snapshot (`model.*`, `report.settings`, `report.export_data_mode`), so it always
shows the file's state. Desktop's options BIcraft does not apply stay on their page, under one
closed line after the settings ("3 options BIcraft does not apply"; the search opens it), as notes
(an information icon, the option's name and "Not applied by BIcraft:" with the reason), never as a
control that does nothing: the global Power Query editor, DirectQuery, R, Python, Security,
Updates, Usage data, Preview features and AI assistant pages hold only notes; Global › Diagnostics has
Show command ids and revision numbers. Page by
page: Global › Data load has type detection (a window preference Get data sends as
`source.navigate {detect_types}`); Global › Kept on this computer lists, once a file is open, what BIcraft keeps between two sessions, each kind with what it is
for, the room it takes, whether it is kept and a button that removes it at once, then the most they take together, 8 GiB unless set otherwise (the page of `bicraft-cli view` shows no such list and removes nothing; `view.kept`,
[storage-engine.md](storage-engine.md#what-is-kept-on-this-computer-cratesenginesrckept_herers-2026-12-28-g976)); Global › Appearance has [the logo's style](#the-logos-style); Global › Save and recover has Save automatically; Global › Network opens the form of the network's
proxy (`source.proxy`, [proxy.md](../dev/proxy.md)), once a file is open; Current file
› Data load has the three relationship options, auto date/time and parallel loading of tables
(Default, One table at a time, Custom with the most tables loaded at once); Current file ›
Regional settings has the model culture (`model.set {culture}`), the report's default locale for
format strings (`report.settings {locale}`, Automatic when none) and display units none; Current
file › Privacy has the two privacy choices (`source.firewall`; a file's option to ignore the levels
applies only once chosen here) and the Data source settings button; Current file › Auto recovery
says what the journal holds; Semantic model settings has discourage implicit measures; Query
reduction has the cross-highlighting, slicer and filter options; Report settings has every
`report.settings` flag BIcraft writes, grouped as Desktop groups them, and the Export data choice.

**Search** (BIcraft's own). The box at the top of the list filters by the words typed, ignoring
case and accents, over every row's page, section, label and helper text (and the paragraphs of
its section), in the window's language and in English, so an English name finds an option in
French. While words are typed the list shows the matching options grouped under their page
(each result's accessible name is its label, then its page and scope); the count, or "No setting
matches" with the words, shows under the box and is a polite live region. Choosing a result opens
its page, scrolls to the option, gives it the keyboard focus and marks it in `accent_soft` for a
moment; the notes of options BIcraft does not apply are found too.

**Keyboard.** The list has the focus when the dialog opens; Tab and Shift+Tab go through the
search box, the list, the page's controls, OK and Cancel without leaving the dialog (a dialog is
modal for the keyboard, `keyboard.rs`); the arrow keys move egui's focus; Enter or Space opens the
focused page or result. Ctrl+F (Cmd+F on macOS) focuses the search box, Down arrow in it moves to
the first result and Enter opens it; Escape in the box with words clears them, otherwise Escape is
Cancel; Enter with nothing focused is OK. The same egui code runs in the browser app.

Tests: `crates/ui/src/tests/options_dialog_ui_tests.rs` (pages, OK, Cancel and Escape, keyboard,
search in English and French, every row found by its own label and drawn on its page),
`report_settings_ui_tests.rs`, `privacy_options_ui_tests.rs`, `optimize_ui_tests.rs`.

### The logo's style

BIcraft's own (2026-12-30). Options › Appearance, which the theme's menu in the title row opens too
(**Logo…**), shows the nine styles as pictures over their names: Modern (the main logo), Retro, Glass,
Paper, Pixel, Blueprint, Relief, Bevel and Classic. They are one group of radio buttons, reached by Tab
and the arrow keys and taken with Space. A style shows on the window as soon as it is picked; OK keeps
it with the other preferences (`logo`), Cancel and Escape bring back the one before. A name this version
does not know gives the main logo. Agents: `ui.set {"logo": "paper"}`; `ui.inspect` says it.

| Where | What follows the choice |
|---|---|
| Title row, start screen, File › Home | at once |
| Browser tab | at once |
| Window icon on Windows | the title bar at once, the taskbar and Alt-Tab at the next start |
| Window icon on Linux, X11 | at once |
| Window icon on Linux, Wayland | never: the bar shows the icon of the menu entry |
| Dock on macOS | at the next start |
| The program's file, shortcuts, menu entries, pinned buttons | never: the main logo |

Seen on X11 (the icon the window has at the start) and in Chromium (the tab, also after a reload). The
others are what winit 0.30 and eframe 0.38 do by their code; not looked at yet on a real desktop ([G1208](gaps-done.md#g1208-the-logos-style-on-real-desktops-2026-12-30-closed-2027-01-01)). Tests:
`crates/ui/src/logo.rs`, `crates/ui/src/tests/logo_ui_tests.rs`.

**What still differs from Desktop.** BIcraft adds the page title, the Appearance page, the search box and the count
of pending changes; it has no information icons with tooltips nor "Learn more" links (the helper
text is shown under the control instead); Desktop's Global › Data load and Privacy offer choices
BIcraft does not keep (notes); Data source settings keeps its own layout (a list with each source's
credential and level, Edit Permissions, Clear Permissions, Sign in…), without Desktop's scope
radios, search box and Export PBIDS.

## Auto-recovery and autosave

Unsaved edits are journaled in the per-user recovery folder (`%LOCALAPPDATA%\bicraft\recovery`,
`~/Library/Application Support/BIcraft/recovery` on macOS, `$XDG_STATE_HOME/bicraft/recovery`,
or `BICRAFT_RECOVERY_DIR`; [recovery.md](../dev/recovery.md)). After
a crash, or quitting with unsaved edits, the start screen (File > Home) lists the files with
recoverable edits; opening one shows the recovery prompt (Recover, Discard, Later). The status
bar shows `Recovery: N edits` while the journal holds edits. Closing a tab with "Close without
saving" discards its journal. "Reload the file" reads it again without its unsaved edits, and keeps
those for recovery. A model never saved (New model) is journaled too and listed on the start screen as
"New model, never saved", with Recover, which opens it in a new tab of its own (no document needs
to be open; the tab has no file until Save As); the view settings (visual text language, captions'
culture, as-of date, the page shown) come back with the edits. File > Info > **Save
automatically** (off by default) saves every open PBIP project (each tab on its own clock) every N
minutes or N seconds after the last edit; PBIX and PBIT files are not offered (each save repacks
the whole file). Without a settings file (the tests' `app(lang, None)`) nothing is journaled;
`app_with` names a folder.

## Export to PDF and Export data (M11.21)

- **File › Export › Export to PDF** (Backstage; the ribbon's File tab Export group, the palette):
  all pages (hidden ones with *Include hidden pages*), the current page only, or the pages typed
  (`1-3, 5`); the Save dialog picks the file; `report.export_pdf` writes it ([render.md](render.md),
  "PDF": vector shapes, text with embedded fonts, a bookmark per page, a tagged structure
  identified as PDF/UA-1); *Archival PDF (PDF/A-2b)* asks for `pdf_a`.
- **File › Export › Print** (the ribbon's File tab, the palette): the same page choice, then
  *Print…*: `report.print` writes the PDF to this user's own print folder in the temporary folder ([render.md](render.md)) (a PDF
  stays there a day, then a later print removes it) and
  hands it to the OS's PDF application, where it is printed; the task says where it was written
  and that it was opened. Tests inject the session's opener, so nothing is launched.
- **A visual's Export data**: the selected visual's header has a More options button (⋯, at its
  top right) and its right-click menu an *Export data* item; both open the Export data dialog:
  data with current layout (the visual's shape, a matrix as a cross table; `.xlsx` only, the
  `.csv` choice greyed), summarized data (what the visual shows) or underlying data (greyed
  unless the report allows it), `.xlsx` (up to 150,000 rows) or `.csv` (up to 30,000), then the
  Save dialog;
  `visual.export_data` writes it and the dialog shows the rows written and a truncation.
- **File › Export › Export data setting**: the report setting `report.settings {export_data}`
  (Allow summarized data only, summarized and underlying, or nothing), what the dialog honours.
- Tests: `crates/ui/src/tests/export_tests.rs` (the Backstage task runs `report.export_pdf` with
  the pages picked, the dialog runs `visual.export_data`, the setting greys underlying data, the
  header's More options opens the visual's menu; Print runs `report.print` with the pages picked
  and the recorded opener gets one tagged PDF; the browser's Print hands the workspace PDF to
  `Shell::print`).

## Focus mode, Show as a table, Sort and Spotlight (M11.19, M11)

A visual's header has a **Focus mode** icon beside More options (⋯), and More options
and the right-click menu start with **Spotlight**, **Show as a table** and **Sort axis**, as Power BI Desktop's
visual header does (`crates/ui/src/focus.rs`). The header shows on the selected visual, on the
visual the keyboard is on (Tab selects it) and on the visual under the pointer, where it stays
while the pointer is on it; opening its menu selects its visual. A visual without fields (a text
box, a shape, an image) shows it once selected only, so a shape used as a background does not
keep a header on the page. From the keyboard, the Menu key or Shift+F10 opens the same entries.
A report that hides the visual header (`report.settings {hide_visual_header}`, File › Options
and settings › Report settings) gives a reader's window no header: neither Focus mode and More
options nor the drill icons; the right-click menu stays.

- **Focus mode** shows the visual alone, filling the canvas (8 px margin), with a *Back to
  report* button above it; the header's icon (now *Exit focus mode*) and Escape go back too. It is
  the reader's view state: the buttons send `view.interact` `focus {page, visual | null}` and
  `show_table {page, visual, on?, layout?}` (MCP and the CLI send the same), the window draws what the
  snapshot's `interaction.focus` / `show_table` say, and the report and the files never change.
  The focus icon shows when the header sits above the visual (a visual at the page's top keeps
  More options alone); More options and the right-click menu have a *Focus mode* item too. The page
  drawn is derived from the snapshot (the focused page holds only the visual, moved and resized
  to fill it; the renderer lays it out at that size, so it is not a scaled picture), so the visual
  stays interactive: cross-filter clicks, tooltips, the drill icons and the menus act as on the
  page. The canvas's editing (move, resize, drop a field, the arrow keys, paste) is off while it is
  shown. A page change, a drillthrough or the visual's removal leaves it.
- **Show as a table** shows the visual in focus with its data as a table (`crates/ui/src/focus_table.rs`),
  each on one half of the page: **Table under the visual** or **Table beside the visual**, two
  buttons of the bar above the page (`show_table` `layout`, view state kept for the next visual;
  Reset view goes back to under). The table lists the visual's summarized data, evaluated under
  its filters, slicers and cross-filters, in the visual's sort, one row per row of its result,
  without a total row. It scrolls through every row: those past the snapshot's
  (`SnapshotLimits::data_rows_per_visual`) are read in windows as the other visuals' are
  (`visual.rows` with `as_table`, whatever the visual's type). A click on a row selects its data
  point as a click on the visual's mark does (`view.interact` `select`), Ctrl+click adds it, and
  the rows left out fade as the marks do. A click on a header sorts the visual by that column (a
  measure descending, a column ascending first; again: the other way), Shift+click adds the
  column to the sort or turns its direction, and **Remove sort** in the bar takes the sort away
  (**Back to the report's sort** for a reader). From the keyboard, Tab goes through the headers
  (Enter, Shift+Enter) to the rows, one Tab stop: the arrows, Page Up / Page Down, Home and End
  go through every row of the result, Enter or Space selects, Ctrl+Space adds, Escape goes back
  to the report, the focus on the visual. Sorts, selections and the table's place are said in the status bar, the polite
  live region; the table is a grid of the accessibility tree, its headers with their sort, its
  rows with their selected state. Unchecking it keeps focus mode without the table. Offered for every visual with
  fields except slicers.
- **Sort axis** lists the visual's columns, measures and aggregations, then *Sort descending* and
  *Sort ascending*, checked from the snapshot's `sort` ([view-snapshot.md](view-snapshot.md)). A
  field sends `visual.set_sort {page, visual, field, direction}` (descending for a measure or an
  aggregation, ascending for a column, the command's defaults); a direction sends the current field (else the first measure)
  with that direction, the other fields of the sort kept. Shift+click on a field adds it after
  the others (`then`, 10 fields at most) or turns its direction when it is in the sort; **Remove
  sort** sends `field: null`. It writes the visual's `query.sortDefinition`, an undoable report change,
  as Desktop does. For a reader (a server session's reader role) the same items send
  `view.interact` `sort {page, visual, field, direction, then}` instead: the reader's view is sorted,
  the report is not (as the Power BI service's readers sort, Microsoft Learn, "Change how a chart
  is sorted in a report"); `reset` (Reset to default) drops it, a bookmark carries it. Not offered
  on cards, gauges, KPIs, slicers and the decorative types.
- **Spotlight** (More options and the right-click menu, checked while on) puts the visual
  forward: the page's other visuals fade to near transparency (Microsoft Learn, "Add spotlights
  to Power BI reports"; the renderer draws them at 15 % opacity, BIcraft's choice). It is view
  state: `view.interact` `spotlight {page, visual | null}`, the snapshot's
  `interaction.spotlight`. Escape, a click outside the visual (which does nothing else), a page
  change and `reset` end it; a click inside the visual acts as usual. A bookmark captured while
  it is on keeps it (`singleVisual.display.mode: "spotlight"`, [pbir.md](../formats/pbir.md),
  "Bookmark display mode and sort") and applying one sets it.
- Tests: `crates/ui/src/tests/focus_ui_tests.rs` (the derived layout; focus from the header, Back
  to report and Escape, nothing sent; Show as a table from More options;
  Sort axis sending `visual.set_sort` and the menu checking the result; a reader's Sort axis
  sending `view.interact` `sort`; Spotlight dimming the card, ended by Escape and by a click
  outside); `crates/ui/src/tests/focus_table_ui_tests.rs` (the table's rows, headers, scrolling
  and place, the sort menu's Shift+click and Remove sort, the header under the pointer and on
  keyboard focus); screenshots `focus_mode_screenshots` and `spotlight_screenshots` in
  `apps/bicraft-desktop/src/tests/shots.rs`.

## On a phone (2026-12-30)

`crates/ui/src/phone.rs`; the same code in the browser and in a desktop window that narrow. Two frames, asked by
`phone::frame`, for the reading views alone; any other window is drawn as if it were not there.

- **Upright** (narrower than 600 points, any screen). One bar of 48 points holds the page's name over the report's, Bookmarks,
  Mobile layout (the page as on the computer, and back), Fit width once the page was brought nearer, and **More**, whose menu
  has the rest: Reset view, View as, Report only, the theme, the role and Sign out. At the foot, under the thumb, **Pages**,
  **Filters** with how many are in use, and **Share** ([below](#the-filters-under-the-thumb-2026-12-31)), and a line under them
  while there is something to say (a message, a lost connection, a question to stop). The report-only view keeps its page tabs.
- **On its side** (a screen for fingers, `Shell::touch`, lower than 480 points and at least 600 wide). The page tabs and the
  messages are in the bar: nothing else is around the page, which is the computer's, fitted to the screen. A desktop window
  as low keeps its bars.
- **The page** opens on its [mobile layout](#mobile-layout-2026-11-19) upright when its author made one, else laid out again
  in one column ([below](#a-page-laid-out-again-for-a-phone-2026-12-30)), until the reader switches to the page as on the
  computer, which is fitted to the width. Two fingers bring it nearer (up to 4 points for a report pixel),
  the place between them staying there; a finger moves it, and a page thrown glides on, slower and slower, to its end at most (not
  where the system asks for less motion, nor in the desktop window, which cannot ask it): the finger that comes down stops it and does
  nothing else; two taps bring it near and back; a swipe turns the page while its whole width is in sight. A table, a map or a Gantt under the finger moves first; at its end a table leaves the finger to the page.
- **Turned while it is open**, the page, what is picked, an open sheet and the place read in each layout stay, and nothing is
  asked of the server; the zoom fits again unless the reader had chosen one. The browser's page keeps clear of the notch and
  of the rounded corners (`safe-area-inset-*`), and gives its room to the keyboard on screen where the browser allows it.
- **A tap on a visual** of either phone page opens it over the whole screen
  ([below](#a-visual-over-the-whole-screen-2026-12-30)); on the page as on the computer a tap selects, as a click does.
- **Sheets.** The Bookmarks open over the whole width upright, and so does the Filters pane, from "All the conditions" at the end
  of the filters. On the page as on the computer and on a layout made by the author, a tap on a slicer whose items are smaller than 44
  points opens its values at the foot of the screen, each on or off by itself, until Close or a tap beside it.
- **Targets** of the bars, the menu, the sheets and a visual's header are 44 points at least. On the page as on the computer the drill
  icons and **Drill on** of the visual tapped last stand under it, as large (`drill::thumb_rects`): a finger rests on nothing, so there is no
  visual under the pointer to show them for. The track of a slid value takes a finger 44 points high.
- **The editor** in a window that narrow keeps Save, Undo, Redo and the document's name in its title row, the page, the
  messages, Fit width and the problems in its status bar, and has the same More menu for what has no room.
  Its panes and dialogs are not arranged for a phone: a phone is for reading a report, a computer for editing it.

### A page laid out again for a phone (2026-12-30)

`crates/render/src/recompose.rs` (G1283). A page without a mobile layout is read as one column, 324 report pixels wide as the phone
canvas, so its smallest texts are 13 report pixels and 15 to 18 points on a phone. It is a derived snapshot, as focus mode's
page: nothing is written in the report, and a mobile layout made by the author is shown in its place.

![A page read on a phone](../images/phone/reading.png) ![A page of panels](../images/phone/panels.png) ![In the dark theme](../images/phone/dark.png)

- **The ground is read, not guessed.** What the page draws under its visuals (its colour, its picture, its shapes) is drawn at
  a quarter of its size and cut in parts of one colour. The colour of most of the page's sides and foot is the page's; a part of
  another colour is a panel. What stood on one panel stays together on a box of its colour, from edge to edge when the panel
  takes more than a fifth of the page. The picture itself, and shapes that say and do nothing, are left out.
- **What belongs together stays together.** A figure with the name over it and the note under it is one tile, with the small
  curve beside it; a title over a chart goes with the chart; the days or the hours written along a drawing keep their places.
- **Order.** The page is cut where nothing is drawn, across then down (from the right on a page read so). The first figure takes the
  whole width, the others stand two to a row, or three when their words leave them room; the figures and the slicers go before the
  first large visual, and the notes at the foot stay last.
- **Heights** follow the data: a bar for each category, a line for each row up to a height a table then scrolls in.
- A slicer is a pill under the first figure ([below](#the-filters-under-the-thumb-2026-12-31)) rather than a visual. Buttons that only turn the page are left to the
  page tabs, unless the page is made of them.
- **Drawn in pieces** (`phone_tiles.rs`): in the browser, where the window draws the page itself, the whole page is drawn small at once,
  then sharp piece by piece while no finger moves, those in sight first. Each is that part of the page as the renderer
  draws the whole (`RenderOptions::part`). Pieces three times smaller were tried on 2026-12-31 and left: a frame costs the same whatever its piece, so that the page was sharp after 10.9 s instead of 5.6 (Chromium, processor slowed four times, no graphics card).
- **Names that follow one another** under a chart (dates, numbers, months, days of the week, in the model's language) lie flat, one
  in two or in three, before any is turned (`x_axis.fewer_labels`, set on the phone's own drawing only). Other names are turned as
  on the computer: none of them says the next. Turned, they take the height they need (`x_axis.close_labels`) and not the quarter of the
  chart Power BI Desktop keeps for them, so that short names leave the rest to the drawing.
- An author's mobile layout keeps its places, but for the row of pills, under which everything goes down alike; a picture drawn for the wide page gives it its colours and is left out.
- The rules are BIcraft's own: nothing here claims to be what the Power BI mobile apps draw.

### The filters under the thumb (2026-12-31)

`phone_choices.rs` (what may be chosen), `phone_filters.rs` (the pills, what is staged), `phone_sheet.rs` (the sheets) and
`phone_foot.rs` (the bar), in `crates/ui/src/` (G1293).

![Names chosen in the sheet, the figure on its button](../images/phone/filters.png) ![The page once the button is touched](../images/phone/pills.png) ![The sheet pulled whole, in the dark theme](../images/phone/sheet.png)

- **Pills** under the page's first figure, slid sideways: what is in use first, its value in short ("Lyon +2", "Q2 2026", "≥ 10")
  and a cross that clears it at once, then what may be set. A tap opens the sheet on that filter. A page whose first figure has
  something beside it all the way down has them at its top. They are there only on the pages laid out for a phone.
- **What is there** is what the reader's role allows, as in the Filters pane: a card its author hid is nowhere, a locked one has a
  lock and no way to change it, a report that hides its Filters pane from readers shows its slicers alone.
- **The sheet** comes from the foot, half the screen high or whole: pulled by its handle, thrown, or closed by the cross, Escape,
  a tap beside it or the browser's back. A phone on its side has it whole. A period is Month, Quarter, Year or Free (two handles, or
  two days typed); names are a search and pills, the chosen ones first (past 1,000 values the engine searches); four values or
  fewer are switches; numbers are a slider; days counted from today are six ready choices. A slicer of several fields gives the
  values of its first one, which are those it lists; the value of a what-if parameter is slid, or goes to the one before or after; a text
  slicer is a text to type. A Top N, a condition on a measure or
  on a text is said and may be cleared; "All the conditions" opens the Filters pane.
- **Nothing changes on the page until the button is touched.** The button says the page's first figure with what is chosen ("See
  802 K€"): the same measure asked of the engine under the same actions (`visual.rows` `after`,
  [mcp.md](mcp.md)), written by what writes it on the page. A card, a new card of one figure, a KPI (its last step), a multi-row card and a BIcraft Card
  without a category, and a text that holds a measure have such a figure. It is asked once the choices rest 0.12 s, one question at a
  time; meanwhile, and on a page without such a figure, the button says "See the page". The actions are then sent as one (`view.interact` `choices`), those
  that apply them (a page or a slicer with an Apply button) last: the page changes once, from what it showed to what the button said.
- **Share** holds what the role and the server allow: Copy the report's address (never a token: whoever opens it signs
  in first), Export to PDF, Print, Download. Nothing allowed, no button; a report of one
  page has no Pages.

### The reports of a server (2026-12-31)

`crates/ui/src/phone_home.rs` (G1311), in the browser, for the reader of a server; what the server says is in
[server-mode.md](server-mode.md#the-reports-of-a-workspace-2026-12-31).

![The reports of a server](../images/phone/home.png) ![In the dark theme](../images/phone/home-dark.png)

- **Reports**, first in the bar at the foot (in the only bar of a phone on its side), opens the home over the report. It is there when the
  server has more than one report for this reader, or when their list could not be read, which the home then says with **Try again**. A frame, an
  editor, the page of `bicraft-cli view` and any wider window have none.
- **A card for each report**: the picture of the page it opens on, or an icon when there is none for this reader; its name; when its data
  was read, today and yesterday by their names, in the reader's own time; its folder, or **Open now** with a mark for the one under the home.
- **Order**: those pinned, then the last ones opened, then the others by name. The pin at the end of a card is kept with the last ones opened,
  in this browser's preferences (the path in the workspace, as for the File view's recent files).
- **Search**, by name or folder, when there are more than seven.
- **A touch opens the report in the same page**, nothing downloaded again but the report. One that does not open says so on the home, and the
  report under it stays.
- **Back**, the phone's own or the browser's: from the home to the report under it; from a report opened there to the home, then out of
  the page. The home stays scrolled where it was, and each report opens again on the place it was read at.
- **Nothing open yet on the server**: the page starts on the home.
- A screen reader finds the reports as headings, each with **Open** and **Pin** ([webui.md](webui.md#screen-readers)).

### A visual over the whole screen (2026-12-30)

`crates/ui/src/phone_visual.rs` (G1283): focus mode (`view.interact` `focus`, `show_table`, the drill actions) in the phone's frames.

![A visual over the whole screen](../images/phone/visual.png) ![The phone turned](../images/phone/turned.png)

- **The value** stands in large over the drawing: the category, the first value and the next one, in the words of the visual's
  tooltip. A finger slid along the visual reads the nearest category wherever it is across it, and the place read stays marked.
  Before a finger comes, a line says its last value and another visual its first mark. When the second value is the same measure of
  an earlier period (its expression asks the first one through `SAMEPERIODLASTYEAR`, `DATEADD` or the like), the change between the two
  figures shown is said too, with an arrow. A card, a table and a matrix have no value over them.
- **Within reach**: Show as a table, the visual's menu (sort, export) in the bar, the drill icons under the drawing.
- **Back** by the arrow, Escape, a finger from the left edge, or the browser's back button, to the page where it was read.
- **Turned**, the drawing takes the width and the value stands beside it; what is read and the state of the visual are kept.
- It unfolds from its place on the page in 0.16 s, and at once where the system asks for less motion (`prefers-reduced-motion`),
  and in the desktop window, which cannot ask it.

## Mobile layout (2026-11-19)

View › **Mobile layout** switches the Report view to the page's phone canvas, as Power BI
Desktop's (Microsoft Learn, "Power BI mobile layout view", "Create an initial layout",
"Optimize visual formatting for mobile layout"; `crates/ui/src/mobile.rs`). It is view state;
every edit is an engine command, one undo step.

- **The phone canvas** is Desktop's (maintainers' decision, 2026-11-24): portrait, 324 points
  wide and 3600 high while it is edited, scrolled, with a grid of cells 18 wide by 20 high, as
  Power BI Desktop 2.159.1231.0 draws its own (black-box observation, 2026-11-23;
  [gaps.md](../gaps.md) G72). It grows past 3600 only when visuals go further: Desktop
  2.160.1151.0 keeps such a visual where its file puts it (y 3500, 300 high), its grid stopping
  at 3600 and its scroll reaching the visual's bottom (2026-12-01); neither moves or narrows a
  visual a file puts past the right edge. The zoom fits about 568 points of it in the view (BIcraft's choice). The figures are
  `bicraft_render::phone`'s, shared with the engine. It is drawn from a derived snapshot, as focus mode is: the page holds only the
  visuals placed on the mobile layout, at their phone place and with their phone format
  (`visuals[].mobile`, [view-snapshot.md](view-snapshot.md) "Mobile layout"), so they render and
  interact as on the page.
- **Page visuals** takes the Data pane's place: every visual of the page (groups left out), front
  to back, with an eye and the word *shown* or *hidden*, and *On phone* with a check for those
  placed. A row dragged onto the phone canvas, or double-clicked (placed under the others), sends
  `visual.mobile {page, visual, x, y, width, height}`: as wide as the phone at most, its ratio
  kept, on the 18 × 20 grid (its corner on a grid point, its width a whole number of columns),
  on top of the other layers.
- **On the phone canvas** the report canvas's gestures apply (`crate::canvas`): click and
  Ctrl+click select, a drag moves, the eight handles resize (Shift keeps the ratio), the arrows
  nudge (Shift: 10), snapped to the other visuals' edges and centres (View › Smart guides) and,
  with View › Snap to grid on, to the 18 × 20 grid as Power BI Desktop 2.160.1151.0 snaps its
  phone canvas (black-box observation, 2026-12-01: input events, the canvas's DOM geometry and
  the `mobile.json` Desktop saved): a move puts the visual's corner on the nearest grid lines
  and keeps its size, stopping at the last grid line that keeps it inside the phone (150 wide,
  dragged past the right edge: x 162); a resize puts the corner and the size on the nearest grid
  lines (x 12, 150 wide, the right handle dragged 10: x 18, 162 wide); with Snap to grid off,
  moves and resizes are free. Alt moves freely. Each sends one
  `visual.mobile {page, visuals: [{visual, x, y, width, height}]}`; the desktop layout never
  moves.
- **Copy, paste, duplicate** (Ctrl+C, Ctrl+V, Ctrl+D and the canvas menu): `visual.copy`'s clip
  also carries the copied visuals' phone documents (`mobile`); on the phone canvas a paste is
  `visual.paste {mobile: true}` and a duplicate `visual.duplicate {mobile: true}`: the copy is a
  new visual of the page (on the desktop layout as a desktop paste puts it) and goes on the
  phone canvas too, on top, at the copied phone place moved one 18 × 20 cell while a visual is
  there, with the copied mobile formatting; a visual the clip holds no phone place for goes
  under the layout. Ctrl+X and Ctrl+G say why not in the status bar: a cut would take the visual
  off the page, and groups are the desktop layout's (the format notes do not say how a visual
  group shows on the phone; BIcraft draws every visual alone there and `visual.mobile` refuses a
  group).
- **Auto-create and Remove all** (View › Mobile layout, beside the toggle, and the canvas
  menu): `visual.mobile_auto {page}` lays out every shown visual: the desktop layout's reading
  order (top to bottom, then left to right), stacked from the top with 8 points between rows,
  each the phone's full width with its desktop ratio kept between 120 and 480 high, two cards
  or slicers next in that order sharing a row, 158 wide each with 8 between, 60 to 240 high;
  the phone's `z` and `tabOrder` are the desktop layout's; it keeps a visual's mobile
  formatting and takes hidden visuals off. The gap, the halves, a lone card or slicer taking the
  full width and the layers and tab order are what Power BI Desktop 2.160.1151.0's *Optimize
  the page for mobile* wrote on three synthetic pages (2026-12-01, below); the heights are
  BIcraft's, Desktop's follow a rule of its own.

  Desktop's results (desktop size → phone place; the order is Desktop's): page 1 (cards
  200 × 120 at (20, 20) and (240, 20), a slicer 200 × 200 at (1060, 20), a column chart 600 ×
  300 at (20, 160), a table 400 × 300 at (640, 160)): cards (0, 0, 158, 100) and (166, 0, 158,
  100), slicer (0, 108, 324, 324), chart (0, 440, 324, 180), table (0, 628, 324, 300). Page 2
  (card 300 × 100 at (40, 40), card 150 × 150 at (700, 50), column chart 400 × 400 at (40, 200),
  table 700 × 150 at (500, 220), slicer 600 × 80 at (40, 620)): (0, 0, 324, 100), (0, 108, 324,
  324), (0, 440, 324, 324), (0, 772, 324, 150), (0, 930, 324, 80). Page 3 (line chart 1200 ×
  300 at (40, 10), card 100 × 300 at (10, 350), table 200 × 350 at (300, 350), slicer 300 × 400
  at (600, 320), card 200 × 100 at (1000, 600)): line (0, 0, 324, 180), slicer (0, 188, 324,
  432), the two cards side by side (0, 628, 100, 300) and (108, 628, 216, 100), table (0, 936,
  324, 446.4). Every `mobile.json` also has `tabOrder`, and `z` and `tabOrder` equal the
  desktop's. With a layout already there, the Page visuals pane's *Optimize layout* changed
  nothing in that run. `visual.mobile_remove_all {page}` takes every visual
  off the phone canvas. Each is one undo step.
- **Remove**: Delete, the X at the selected visual's top right or the menu's *Remove from mobile
  layout* sends `visual.mobile {layout: null}`; the visual stays on the page and in Page visuals.
- **Format**: with the mobile layout on, the Build pane's Format tab says its settings apply to
  the phone only; its values are the phone's (`visual.props {layout: "mobile"}`) and its edits go
  to `visual.mobile_format` (titles, axes, the tooltip page and `visual.format`'s settings
  folded in); *Clear mobile formatting* (the pane's link and the canvas menu) sends
  `visual.mobile_format {clear: true}`, which leaves only the phone position, as Desktop
  2.160.1151.0's Format pane eraser does (its *reset to desktop* choice saved a `mobile.json`
  with the position alone, 2026-12-01). The image's scaling and the fx dialog stay the visual's.
- **Narrow windows**: View › *Phone layout when narrow* (a preference, off by default) reads a
  page that has a mobile layout on its phone canvas, full width, when the report area is
  narrower than 600 points, as the Power BI mobile apps show it in portrait. Nothing is edited
  there.
- Tests: `crates/ui/src/tests/mobile_ui_tests.rs`; screenshots `mobile_layout_screenshots` in
  `apps/bicraft-desktop/src/tests/mobile_shots.rs`. The canvas's size and grid are Desktop's;
  the rest is not compared with Desktop's view ([gaps.md](../gaps.md) G72).

## Performance analyzer (review lot 14)

**Optimize › Performance › Performance analyzer** (`perf.results`) opens or closes a pane left of
the other panes, as Desktop's: *Start recording* (`perf.start`), *Refresh visuals*
(`perf.refresh`, the page shown), *Stop* (`perf.stop`), *Clear* (`perf.clear`), *Export*
(`perf.export`, a JSON file through the Save dialog). One row per visual evaluated, the latest
first, with its total; a row unrolls to BIcraft's evaluation time, the render time, the rows, why
it was evaluated (Refresh visuals, or the Report view while recording) and *Copy query*: the DAX
query BIcraft writes for the visual (`SUMMARIZECOLUMNS` over its grouping columns, its column
filters as `TREATAS`/`FILTER` tables, its top N filters as `TOPN` tables ranked under them, its
measures and aggregations, and its measure and aggregation filters as a `FILTER` over the rows
under the same filter tables). Report, page and visual filters, slicer selections, cross-filters
and relative dates are all in it, so in `dax.evaluate` it returns the visual's rows; View as
roles are not written (they apply to whatever the session evaluates). Notes name what it leaves
out: the filters BIcraft does not apply, conditions mixing columns and measures.

- The times are BIcraft's own, from a monotonic clock, in milliseconds: the evaluation is timed
  by the engine around its evaluator (a refresh skips the result cache; decoded columns stay
  cached), the render by `bicraft-render` around each visual's draw call, handed back with
  `perf.render`: of the page drawn again after Refresh visuals, and, while a recording runs, of
  the first drawing of each snapshot for the visuals the viewer evaluated (the snapshot's
  `perf.unrendered` names those whose latest event has no render time yet). They are never compared with Desktop's
  (AGENTS.md §1), and docs give none.
- The recording is the session's diagnostics state: no revision, no undo step, never saved; on a
  server the `perf.*` commands are for editors only (the session is shared).
- The browser: the same pane; its renderer times each visual with `web-time` (the page's
  `performance.now()`: `std::time::Instant` panics on wasm32), and Export writes
  `performance-analyzer.json` in the workspace, then downloads it. Not yet run in a live browser
  (the wasm32 check builds it).
- Tests: `crates/engine/src/perf_tests.rs` (events, ordering, the query text accepted and
  evaluated by `dax.evaluate` with the visual's rows under each kind of filter, render times,
  the snapshot's `perf.unrendered`, export, hostile parameters),
  `crates/ui/src/tests/perf_ui_tests.rs` (each button, render times without Refresh visuals), `apps/bicraft-desktop/src/tests/perf_shots.rs`
  (wgpu screenshots, light, dark, French).

## Problems pane (G209, 2026-12-21)

The status bar's Problems button (its text the count of errors, warnings and info, or
*Problems* before the first check) opens or closes a pane, in every view (the rightmost in the
Report view's set, narrower in the others so the Model view's diagram keeps room). While it is
open, the pane checks the document after each edit: when a new snapshot revision has stayed for
0.8 s (a burst of edits runs it once), it sends `model.analyze`, `model.validate` and
`report.validate` (the ones the document has: a model only, or a report only) to the document's
source, which answers on its own worker (the desktop's thread, the browser's event loop, the
server), so the window never waits for them; a spinner and *Checking…* show while they run.
`model.analyze` runs BIcraft's rules (the model, Power Query and report rules, docs/dev/mcp.md
"Best-practice analysis"; *Include best-practice rules* adds the embedded ones, `default_rules`);
the two validations add DAX and M diagnostics, relationships Power BI refuses, visuals' date
formats, the report's issues and schema issues and their note (`problem_rows.rs`; a validation a
rule already states for the same object is listed once).

- The findings are listed errors first, then warnings and info, each a button whose name starts
  with its severity in words and an icon (✖ Error, ⚠ Warning, ℹ Info: never colour alone), then
  its message and where it is (visuals by their title or type, their id in the developer
  setting's tooltip). A click (or Enter on the focused row, reached by Tab) leads to its object: a
  visual (its page shown, the visual selected, as Best practices' Go to) or a page; a table,
  column, measure or relationship in the Model view; a query in the Power Query editor; else the
  Report or Model view.
- The counts are announced as a polite live region when they change. Strings are in English and
  French; colours are the theme's tokens.
- The checks run only while the pane is open; the status bar keeps the counts of the last run.
  The command shows as the status bar's last command, like any other.
- Tests: `crates/engine/tests/model/model_lint_tests.rs` (each rule, its fix),
  `crates/ui/src/tests/problems_ui_tests.rs` (the status bar opens it, the order, a click on a
  visual's and a measure's row, a new run after an edit, the best-practice toggle, French).

## Remote mode (a BIcraft server)

Home > Connect to server (or the start screen) asks for the server's URL, the workspace and a token. The server
(`bicraft-cli serve`, [web-deployment.md](web-deployment.md), [kubernetes.md](kubernetes.md))
computes the snapshots and runs the interactions; the app only draws them, with the same renderer
and hit map, so a click gives the result it gives in a browser.

```text
POST {url}/w/{ws}/view/api/session            Authorization: Bearer … → {version: 1, view, token, access}
GET  {url}/w/{ws}/view/api/state?v=VIEW        the view's snapshot
GET  {url}/w/{ws}/view/api/asset/ID?v=VIEW     its images
GET  {url}/w/{ws}/view/api/events?v=VIEW       server-sent events: refetch on `event: snapshot`
POST {url}/w/{ws}/view/api/interact?v=VIEW     a view.interact action, X-Bicraft-Token: token
```

- **The view is private** to the window: its slicers, selections and page never reach other
  viewers or the files. Readers see the saved files; editors see the editor session, unsaved
  edits included ([auth.md](auth.md), "Roles"). A reader can click (interactions are view
  state) but changes nothing. The status bar shows the role the server gave.
- **`POST …/view/api/session`** is the one route added for native clients: a new private view
  without the HTML page, with the page's own checks (`Host`, authentication, the workspace ACL; a
  workspace you may not open answers 404). It accepts bearer credentials and the auth proxy's
  identity headers, never the browser login cookie (a cross-site form could otherwise mint a
  view and read its token). It answers `{"version": 1, "view": "<32 hex>", "token": "<32 hex>",
  "access": "reader" | "editor"}`; the token goes in `X-Bicraft-Token` on `api/interact`.
- **Authentication**: an API token (`bicraft-cli serve token create`) or an OIDC access token
  obtained by another tool, sent as `Authorization: Bearer`. OIDC device or browser login flows
  are not built in yet. On a server without authentication (loopback only) leave it empty. With
  `--server`, the token comes from `BICRAFT_SERVER_TOKEN`; the dialog fills it in from there too.
  The token is kept in memory only: never written to the settings file, never logged, never
  shown in a message.
- **A reader's report**: when nobody has opened a report on the server, the viewer lists the workspace's
  files and a click opens one for that reader alone (`backstage::reader_files`, a reader's private
  `file.open`). The browser app does not (G510).
- **Live updates**: the app reads the view's event stream (`api/events`) and fetches the
  snapshot again on each event: an editor's MCP edits, a save, an upload or a change on disk
  show without a click. Without a stream (a proxy that buffers it) the snapshot is fetched every
  30 s. Bursts of events are fetched once.
- **Restarts**: a view the server forgot (a restart, an idle eviction: 404 on the view) is
  replaced by a new one on the next call; the stream reconnects with a back-off (0.5 to 5 s).
  The reader state of the old view is lost, as in a browser.
- **Errors** show in the red bar, worded: 401 "authentication failed (check the token)", 403
  with the server's reason, 404 "no such workspace, or no access to it", "cannot reach the
  server" with the network error. Never a crash.
- **TLS**: `https://` URLs go through rustls with the bundled Mozilla root certificates (the
  same client as the OIDC and Databricks code), the system's certificate store (`BICRAFT_SYSTEM_CERTIFICATES=0`
  leaves it out) and an organization's own authorities, from the file
  `BICRAFT_CA_FILE` names ([auth.md](auth.md#an-organizations-own-authority)); no OpenSSL.

**Tests** (`apps/bicraft-desktop/src/tests/remote_tests.rs`, an in-process `bicraft-cli serve`
with API tokens): a reader and an editor connect and see their role; a reader's slicer click
changes that reader's view only; an editor's window follows MCP edits live while the reader
keeps the saved state; after a server restart a click opens a new view and works; a wrong
token is a 401, an unknown workspace a 404, a stopped server a network error. The route's own
tests are in `crates/mcp/tests/http_viewer.rs` (`native_clients_get_a_view_without_the_page`).

## Control channel (agents drive the running app)

An opt-in channel through which an agent, a script or a test drives the running window and
looks at it: open a file, run a command by id as its button does, switch tabs and pages, select
a visual, open the palette and forms, read the window's state, take a screenshot. It is the
Crafting Apps' control protocol ([DeckCraft's](https://github.com/storytold/deckcraft/blob/2b6d27d/docs/control-protocol.md),
[LightCraft's](https://github.com/storytold/lightcraft/blob/2e66a00/docs/control-protocol.md)),
with a token BIcraft adds (decision 6 of [method.md](../dev/method.md)). It never uses OS-level
synthetic input: every request runs on the window's thread between frames, through the code a
click runs (`crates/ui/src/control.rs`). The browser app has the same channel through its
server ([webui.md](webui.md), "Control channel").

```text needs-app
bicraft Sales.pbip --control 0                       # a free port; or --control 7990, BICRAFT_CONTROL_PORT
bicraft-cli ui methods                           # the methods (reads the token file)
bicraft-cli ui app.open '{"path": "Other.pbix"}'
bicraft-cli ui ui.set '{"page": "Overview", "ribbonTab": "model"}'
bicraft-cli ui command measure.add '{"table": "Sales", "name": "Margin", "expression": "[Total] - [Cost]"}'
bicraft-cli ui ui.screenshot --out window.png
```

- **Off by default.** `--control PORT` or `BICRAFT_CONTROL_PORT=PORT` turns it on (`0`: a free
  port). It listens on `127.0.0.1` only. A new random token (128 bits) is made at each launch
  and written, never printed, to an owner-only file: `--control-file F`, `BICRAFT_CONTROL_FILE`,
  else `control.json` next to the settings file (`%APPDATA%\BIcraft\control.json`,
  `~/Library/Application Support/BIcraft/control.json`, `~/.config/bicraft/control.json`). The file is `{"kind": "desktop", "addr", "token", "pid"}`,
  mode 0600 on Unix; on Windows an explicit access list set before the token is written:
  inheritance removed, one entry, full control for the user's SID (`icacls`, the workspace
  forbids `unsafe` code; `bicraft_http::write_owner_only`). It is removed when the app quits. stderr says
  `control channel on 127.0.0.1:PORT (token in FILE)`.
- **Protocol.** JSON lines: one request object per line, one reply per line, in order.
  `{"id": 1, "method": "ui.inspect", "params": {}, "token": "…"}` → `{"id": 1, "ok": true,
  "result": …}` or `{"id": 1, "ok": false, "error": "…"}`. `id` is a number, a string or absent;
  `params` an object. Blank lines are skipped.
- **Refused, and the connection closed** (one error line, nothing after it runs): a missing or
  wrong token (each refusal waits a little longer, up to 2 s), a line that is not a JSON object
  with a string `method` (an HTTP request line, text that isn't JSON, invalid UTF-8, unknown
  keys), a line longer than 1 MiB. A web page's `fetch` to the port cannot smuggle a request: its
  request line comes first and closes the connection.
- **Bounds.** 16 connections at once (more get `busy` and are closed), 200 requests per second
  per connection (more are answered `busy`), 64 requests queued for the window (more: `busy`),
  5 minutes idle (a `{"closed": "idle"}` notice, then closed), 30 s to write a reply, 60 s waiting
  for the window. A request the window had not started when that wait ends is given up and never
  runs, so a retry cannot run it twice; one it had started is answered "outcome unknown". A
  minimized window that draws no frame takes no request (the reply says so).
- **Methods** (`methods` returns this list):

| Method | Params | What it does |
|---|---|---|
| `methods` | | the list |
| `ui.inspect` | | the window's state: view, ribbon tab and the tabs shown, File view page, documents, pages, the page shown and where it is (`pageAt`: its corner in the window, in points, and its zoom), the selected visual and model object, palette (query, first rows), form (fields, required, running, result), answer window, title, error, status, revision, unsaved state, pending commands, `idle` |
| `ui.commands` | `{query?}` | the palette's rows: id, label, place, shortcut, enabled or the reason |
| `command` | `{command, params?}` | with every required value in `params`, runs the command as the form's Run does; without `params`, clicks its button (`ribbon::invoke`: the selection's values, the File view's flow, the form when values are missing; `measure.add` without an expression opens the formula bar: `{command, opened: "formula_bar", text}`); waits for the engine's answer: `{command, result}` or its error. `file.open` takes a `path` and never opens a dialog |
| `app.open` | `{path}` | opens a file or project in a document tab, as Open does; waits for its first snapshot, its data and its page drawn |
| `ui.set` | `{doc?, theme?, logo?, view?, backstage?, page?, visual?, model?, ribbonTab?, buildTab?, play?}` | what a click would switch: a document tab, `light`, `dark` or `high-contrast`, the logo's style (`modern`, `retro`, `glass`, `paper`, `pixel`, `blueprint`, `relief`, `bevel`, `classic`), a view (`report`, `data`, `model`, `query`, `tmdl`; `validation` opens the Problems pane), a File view page (`home`, `open`, `info`, `export`, null), a page (name, display name or index: the page tab's `view.interact`), a visual (`name` or `{page, visual}`, null), a model object (`{table}`, `{table, column}`, `{table, measure}`, `{relationship}`), a ribbon tab (`file` … `measure`, as the tab row), the Build pane's sub-tab (`build`, `format`, `analytics`, `theme`; `build` only for a reader), the [pages that turn by themselves](#pages-that-turn-by-themselves-2026-12-30) (`play`: true, false or `{seconds?, pages?}`); waits until the page is shown; returns `ui.inspect` |
| `ui.palette` | `{open?, query?}` | opens (or closes) the palette with a query |
| `ui.palette.choose` | `{command, form?}` | Enter (Shift+Enter with `form`) on a palette row |
| `ui.form.open` | `{command, prefill?}` | the command's parameters form (prefill: the selection's) |
| `ui.form.set` | `{fields: {name: value}, json?}` | types values into the open form (strings, booleans, lists) |
| `ui.form.run` | | Run: the problems by field, or the command's answer |
| `ui.close` | `{what?}` | `form`, `palette`, `answer`, `confirm`, `popup`, `backstage`, `all`; default the topmost. `document`: the document tab shown, as its ✕ does: one with unsaved edits asks first (`confirm` in `ui.inspect`) |
| `ui.wait` | `{timeout?}` | until the window is idle: no source starting, every command answered, every bound visual's data computed, the page drawn (at most 55 s) |
| `ui.screenshot` | | the window as the GPU drew it (egui's screenshot viewport command): `{png, width, height}`, PNG in base64 |

- **Client.** `bicraft-cli ui [--control FILE | --view | --serve] [--url URL] [--workspace ID]
  [--view-id V] METHOD [PARAMS-JSON] [--out FILE.png]` reads the token file
  (`BICRAFT_CONTROL_FILE`, else the desktop's default; `--view` the default of `bicraft-cli view
  --control`, `--serve` that of `bicraft-cli serve --viewer-control`), sends one request and prints
  the reply. For a server, `--workspace` (or `--url`, the viewer's URL, with the token from
  `BICRAFT_CONTROL_TOKEN` or the file) says where, `--view-id` which view, the server's
  credential comes from `BICRAFT_SERVER_TOKEN`, and `server.views` lists the caller's views
  ([web-deployment.md](web-deployment.md), "UI control channel"); `--out` writes a
  screenshot's PNG. `bicraft-cli ui command ID [PARAMS]` is short for `command`. Exit 0 on `ok`, 1 on
  a refusal, 2 when the app cannot be reached. Any client that writes a JSON line to the socket
  works too.
- **Tests.** `crates/ui/src/control_tests.rs` (the protocol: requests refused, replies, a
  given-up request never runs, PNG and base64) and `crates/ui/src/tests/control_ui_tests.rs`
  (every method in a kittest window over an engine session: open, pages, visual, ribbon tabs,
  model selection, theme, File view, commands with and without values, the form, the palette,
  hostile parameters, a screenshot without a GPU renderer answered with an error).
  `apps/bicraft-desktop/src/tests/control_tests.rs` runs the socket: tokens refused and the
  connection closed, HTTP and junk lines, the line, rate, connection, idle and reply bounds, the
  token file; then `an_agent_drives_the_desktop_app_through_the_socket` drives the real desktop
  app (native shell, engine session on its worker thread, kittest stepping the window) from a
  client thread: open `shop.pbip`, pages, a visual and the Visual tab, the palette, a command,
  the title's unsaved mark. With `--features gpu-tests`,
  `an_agent_takes_a_screenshot_of_the_window` checks the PNG of the window drawn by wgpu
  (`BICRAFT_DESKTOP_SHOTS=DIR` keeps it as `control-screenshot.png`).

## Headless render (`--render`)

The window drawn with no window: no GPU, no display, no settings file, no recovery journal. For
a script, a server or a machine without a graphics adapter that wants to see what the app
shows (`report.render` draws a report page alone; this draws the whole UI, ribbon and panes
included).

```text
bicraft Sales.pbip --render shot.png                         # 1366x860 points, scale 1
bicraft Sales.pbip --render shot.png --size 1440x900 --scale 2 --lang fr
bicraft Sales.pbip --render shot.png --set '{"page": "Overview", "theme": "dark"}'
```

- **How.** The app runs its frames offscreen (`crates/ui/src/offscreen.rs`, `Offscreen`): a
  fixed size and DPI, a time that advances by 1/30 s per frame. It is driven by the control
  channel's own requests, as an agent drives the window (`apps/bicraft-desktop/src/headless.rs`):
  `ui.wait` (the file open, every bound visual's data computed, the page drawn), then `ui.set`
  with `--set`'s params and `ui.wait` again, then `ui.screenshot`. The screenshot egui asks for
  is drawn in software (`Raster`): egui's tessellated triangles filled on the CPU, colours
  interpolated, textures sampled as their options say (bilinear or nearest), clipped, blended
  with premultiplied alpha, each pixel of a shared edge blended once. Report pages are drawn
  with the bundled fonts on the window's thread, as in the screenshot tests; a character they
  lack takes a font of `BICRAFT_FONT_DIRS` or of the computer, as in the window, so a picture with
  such characters depends on the machine's fonts.
- **Deterministic.** No GPU, thread or clock in the drawing: the same file, size, scale,
  language and `--set` give the same PNG bytes, however busy the machine. What the window went
  through before (how many frames the file took to open, which status lines were shown) does
  not show: the pass that applies the theme draws nothing (laid out in egui's default spacing,
  it would size the panes, which keep their width), and textures are sampled on a 1/64-texel
  grid, so a glyph draws the same wherever it sits in egui's font atlas (its place there
  depends on the text drawn before it). Checked: 80 renders on a loaded machine, byte for byte
  the same (measured, 2026-11-26). They are not the GPU's bytes: blending and
  filtering are done in gamma space here, so edges and images can differ slightly from a
  window's screenshot (not measured).
- **Bounds.** Each side 64 to 8192 points, the scale 0.5 to 4, at most 64 M pixels, the PNG at
  most 32 MB (the screenshot's cap); 120 s for the whole render. A file that does not open, a
  refused `ui.set` or a timeout is an error (exit 1, the reason on stderr); `--size`, `--scale`
  and `--set` without `--render`, or with `--server` or `--control`, are refused (exit 2).
  stdout says `rendered: shot.png (W×H pixels, N bytes)`.
- **Tests.** `apps/bicraft-desktop/src/tests/headless_tests.rs` (plain `cargo test`, no
  `gpu-tests`): `shop.pbip` rendered at 1280×800 is opaque, has its ribbon and page drawn and
  more than 100 colours, two renders give the same bytes, `--set` with another page and the dark
  theme gives a darker picture; a broken file and a hostile size are errors
  (`BICRAFT_DESKTOP_SHOTS=DIR` keeps `headless-light.png`, `headless-dark.png`). The rasterizer's
  unit tests (`crates/ui/src/offscreen.rs`): a half-transparent rectangle of two triangles is
  blended once per pixel and clipped, a texture is sampled and patched, hostile sizes refused.

## Windows integration (`--register`)

`bicraft.exe --register` (once, from where the executable stays, e.g.
`%LOCALAPPDATA%\bicraft\bin`) writes, for the current user only (`HKEY_CURRENT_USER`, no
administrator rights):

- the Start menu shortcut `%APPDATA%\Microsoft\Windows\Start Menu\Programs\BIcraft Desktop.lnk`,
  whose AppUserModelID is `BIcraft.Desktop`;
- `HKCU\Software\Classes\Applications\bicraft.exe`: `FriendlyAppName` "BIcraft",
  `DefaultIcon`, `shell\open\command` (`"…\bicraft.exe" "%1"`) and `SupportedTypes`
  (`.pbix`, `.pbit`, `.pbip`, `.bim`), so Explorer offers the app in "Open with";
- `HKCU\Software\Classes\.<ext>\OpenWithList\bicraft.exe` for each of these types.

It never changes the default application of a type: no `ProgId` becomes the default value of
`.pbix`, `UserChoice` is not touched; Power BI Desktop stays the default if it was. Choosing
BIcraft as the default is the user's choice, in "Open with > Always". `--unregister` removes
exactly these keys and the shortcut. Both print what they did (when standard output is
redirected: `bicraft.exe --register | more`) and answer with their exit code.

Since 0.16.1 the shortcut carries the path of the program where Windows looks for it; the one an earlier
version wrote started nothing, and is replaced by running `--register` again.

The shortcut is written by BIcraft itself from the public specifications [MS-SHLLINK] (Shell
Link Binary File Format) and [MS-PROPSTORE] (the property store carrying
`System.AppUserModel.ID`), without COM (`apps/bicraft-desktop/src/lnk.rs`). The window declares
the same application id; the executable embeds the icon and version information
(`build.rs` draws the icon from `assets/logo/bicraft-icon.svg` at 16 to 256 px).

## Linux integration

The Linux release archive carries the app's desktop integration, and its `install.sh` installs it
under `~/.local` (or another prefix): the menu entry
`share/applications/io.github.digorpeptra.bicraft.desktop` (`Exec` set to the installed app's
absolute path), the icon in the hicolor theme at 16 to 256 px and as SVG, the file types `.pbix`,
`.pbit` and `.pbip` (a shared MIME package) and AppStream metadata
([releasing.md](../dev/releasing.md)). On Linux the window's Wayland app id and X11 class are
`io.github.digorpeptra.bicraft` (`DESKTOP_ID`), the name of that menu entry, so the desktop shows
the app's icon and name for its window. As on Windows, `install.sh` sets no default application
for a type (no `xdg-mime default`). The release files were run on five distributions on 2026-12-24
([below](#what-each-distribution-needs)), in containers, not yet by a person in a full desktop session.

### The AppImage

`cargo xtask dist` also writes `bicraft-<version>-x86_64.AppImage` next to the Linux archive
(`xtask/src/dist/appimage.rs`), from the same binaries and the same `packaging/linux/` files: an
AppDir with `AppRun`, the menu entry and the 256 px icon at its top (and as `.DirIcon`), the
archive's `bin/` and `share/` under `usr/` (`usr/share/metainfo` included), packed as a SquashFS
image (gzip) behind AppImage's type 2 runtime. It also carries the X11 and Wayland client libraries a
minimal machine may lack ([below](#the-libraries-of-the-window)); the graphics drivers, libX11,
libxcb and glibc stay the system's: glibc 2.35 or later, as for the archive.

- `AppRun` (`packaging/linux/AppRun`) starts the desktop app. It runs `bicraft-cli` instead when
  the AppImage is called by that name (a link `bicraft-cli` to it, on `PATH`, for MCP clients
  and scripts) or with `cli` as its first argument (`BIcraft.AppImage cli mcp`, nothing to set
  up). Both work because a link needs a writable folder on `PATH` and `cli` needs none; the
  runtime gives the name it was called by in `ARGV0`.
- It mounts itself with FUSE; without FUSE (containers, CI runners), `--appimage-extract-and-run`
  as the first argument extracts it to a temporary folder and runs from there.
- The image is reproducible: fixed times (1980-01-01), owner root, sorted entries, no threads, so
  the same files give the same bytes. The runtime is release `20251108` of
  github.com/AppImage/type2-runtime, downloaded once by `curl` into
  `<target>/appimage/` and checked against its pinned SHA-256 (THIRD_PARTY_NOTICES.md); BIcraft
  itself never downloads anything.
- The smoke test runs the AppImage with `--appimage-extract-and-run`: the app's `--version` and
  offscreen render, `cli --version`, and `validate-model` through a link named `bicraft-cli`. It
  then extracts it, checks in the dynamic loader's trace that every bundled library loads from the
  image, and, when `Xvfb` is on `PATH`, opens the app in a real window under it, driven through
  its control channel: once through `AppRun`, once as the copy that uses the bundled libraries.
- On a distribution without glibc (Alpine) `AppRun` says so and ends with exit code 1.
- Not done yet ([gaps.md](../gaps.md) G163): no update information (zsync) nor signature, and
  `--register` does not exist on Linux, so the menu entry comes from an AppImage integration tool
  (or from the archive's `install.sh`).

#### The libraries of the window

On Linux the desktop app links to glibc and libgcc only and loads everything a window needs by name
at run time. The audit of 2026-12-22 (gap G260; the sources of the crates in `Cargo.lock`, then runs under
Xvfb on an Ubuntu 26.04 without libXcursor, libxkbcommon-x11, EGL or OpenGL):

| Library | Loaded by | Session | When it is missing | In the AppImage |
|---|---|---|---|---|
| `libX11.so.6`, `libX11-xcb.so.1` | winit (`x11-dl`) | X11, required | the window does not open | No: they belong together and to the system's X11 data (locales, input methods), and the drivers use them too |
| `libxcb.so.1` | winit (`x11rb`) | X11, required | as above; libX11 is linked to it | No: the drivers share its connection |
| `libXcursor.so.1`, which needs `libXrender.so.1`, `libXfixes.so.3` | winit (`x11-dl`) | X11, required | the window does not open | Yes |
| `libXi.so.6`, which needs `libXext.so.6` | winit (`x11-dl`) | X11, required | the window does not open | Yes |
| `libxkbcommon.so.0` | winit (`xkbcommon-dl`) | both, required | winit panics | Yes |
| `libxkbcommon-x11.so.0`, which needs `libxcb-xkb.so.1` | winit (`xkbcommon-dl`) | X11, required | winit panics | Yes, the same version as libxkbcommon |
| `libwayland-client.so.0` | winit (`wayland-sys`) | Wayland, required | the window does not open | No: the driver's EGL uses the same copy and may need a newer one |
| `libwayland-egl.so.1` | wgpu, glutin (`wayland-sys`) | Wayland with OpenGL | they panic; Vulkan does without | Yes |
| `libvulkan.so.1` | wgpu (`ash`) | optional | wgpu draws with OpenGL | No: driver |
| `libEGL.so.1` (or `libGL.so.1` for GLX) | wgpu (`khronos-egl`), glutin | required without Vulkan | the window does not open | No: driver |
| `libdbus-1.so.3` | rfd | optional | file dialogs use `zenity` instead of the desktop portal | No: its licence (AFL-2.1 or GPL-2.0) is not on our list |

The rest loads nothing: the clipboard (`arboard` speaks X11 itself; under Wayland `smithay-clipboard`
goes through libwayland-client), AccessKit and the contrast preference (`zbus`), the cursor theme under
Wayland. Input methods go through libX11 or the Wayland compositor.

- **The system's libraries first.** `bicraft` tries the libraries above before it opens its window
  (`apps/bicraft-desktop/src/window_libs.rs`). When they are all there it uses them: a newer
  libxkbcommon suits the system's own Compose files better than the bundled 1.4, which skips the
  key names it does not know. When one is missing, the AppImage's `usr/bin/bicraft` replaces itself
  with `usr/lib/bicraft/bin/bicraft`, the same program (its bytes are in the image once), whose
  search path (`DT_RPATH`, `$ORIGIN/../window-libs`) reaches the bundled set. No
  `LD_LIBRARY_PATH` is set, as the programs the app starts (a browser, `xdg-open`) would inherit it.
- **What still misses is said.** When a library is missing and not bundled, or in the archive, the
  app prints its name and the packages to install on Debian and Ubuntu, Fedora and Arch, and ends with
  exit code 1. Without a driver it says which packages have Mesa's. The messages go to standard
  error: an app started from the menu shows nothing.
- **Keyboard data.** X11 and Wayland send the keyboard layout themselves, so the files of xkb-data
  (`/usr/share/X11/xkb`) are not read, but libxkbcommon refuses to start without their folder. The
  bundled one is given another folder (`XKB_CONFIG_ROOT`) when it is absent; a system's libxkbcommon
  comes with it (a dependency of its package). Without `/usr/share/X11/locale` (libx11-data) there
  is no Compose key nor dead keys.
- **Where they come from.** Nine packages of Ubuntu 22.04, the release the binaries are built on (so
  no newer glibc is needed), pinned by version and SHA-256 in `xtask/src/dist/libs.rs` and downloaded
  like the runtime, from snapshot.ubuntu.com or else Launchpad. All have MIT/X11-style licences
  (THIRD_PARTY_NOTICES.md).

### What each distribution needs

Both programs need Linux x64 with glibc 2.35 or later (`hypot` and `hypotf` have a new version in it) and
libgcc, which every distribution below has in its smallest image. `cargo xtask dist` refuses programs or
bundled libraries that need a newer glibc ([releasing.md](../dev/releasing.md#binary-sizes-and-portability)).
`bicraft-cli` and the app's `--render` need nothing else, no display included. For its window, the app
needs these packages, which a desktop installation normally has:

| Distribution | glibc | X11 window | Wayland window | Drawing without a graphics card |
|---|---|---|---|---|
| Debian 13 | 2.41 | `libx11-6 libx11-xcb1 libxcursor1 libxi6 libxkbcommon0 libxkbcommon-x11-0` | `libwayland-client0 libxkbcommon0 libwayland-egl1` | `libegl1 libgl1-mesa-dri`, or `mesa-vulkan-drivers` |
| Ubuntu 22.04, 24.04, 26.04 | 2.35, 2.39, 2.43 | as Debian | as Debian | as Debian |
| Fedora 45 | 2.44 | `libX11 libX11-xcb libXcursor libXi libxkbcommon libxkbcommon-x11` | `libwayland-client libxkbcommon libwayland-egl` | `libglvnd-egl mesa-dri-drivers`, or `mesa-vulkan-drivers` |
| Arch Linux (December 2026) | 2.44 | `libx11 libxcursor libxi libxkbcommon libxkbcommon-x11` | `wayland libxkbcommon` | `libglvnd mesa`, or `vulkan-swrast` |
| Alpine 3.25 | none (musl) | not supported | not supported | not supported |

On Alpine neither the archive nor the AppImage runs: `install.sh` and the AppImage say why, the
programs themselves only get the shell's "not found". The container image's `bicraft-cli` is a static
musl build ([kubernetes.md](kubernetes.md)).

Tried on 2026-12-24 with the archive and the AppImage built on Ubuntu 22.04 as the release does, in
containers without a graphics card (Mesa draws on the processor):

- **Smallest images** of the seven releases above: `bicraft-cli` makes and validates a project, the app
  draws its window to a picture with `--render`, the same bytes on the six with glibc.
- **The window**, driven through its control channel (a report opened, a screenshot, the Model and
  Report views), with wgpu and with `--renderer gl`: under Xvfb and under sway without a screen, at a scale of 1 and of
  1.5 (`wp_fractional_scale_v1`, sharp in sway's own picture; under X11 `WINIT_X11_SCALE_FACTOR`, the
  `Xft.dpi` of a real desktop not tried). Ubuntu held the packages of the table and no others for the
  window. Debian, Fedora and Arch were the XFCE images of `linuxserver/webtop`, whose package databases
  confirm the names; installing only those packages there was not tried. Vulkan alone, without EGL, was
  tried on Ubuntu 24.04; `--renderer gl` needs EGL.
- **Installed.** `install.sh`'s menu entry passes `desktop-file-validate`, its icons are installed at seven
  sizes and as SVG, `.pbix`, `.pbit` and `.pbip` have their own types (`gio info`) and open with BIcraft.
- **Said when something is missing.** A library or a driver: its name and the packages. No session, or
  one that does not answer: which variable names it, and `--render` as the way without a display.
- **AppImage.** It mounts itself where `fusermount3` and `/dev/fuse` exist (Fedora and Debian tried);
  elsewhere its runtime asks for `--appimage-extract-and-run`.
- Mesa prints `libEGL warning` or `MESA-EGL: warning` lines on standard error on a machine without a
  graphics card; the window opens all the same.

## Building and distribution

`cargo build --release -p bicraft-desktop` builds `bicraft` (`bicraft.exe`). On Windows it is a
GUI program (no console window). Every release archive of `cargo xtask dist` carries it next to the
CLI `bicraft-cli` ([releasing.md](../dev/releasing.md)): on Windows `bicraft.exe` and `bicraft-cli.exe`
at the top (statically linked C runtime, icon required), which `install.ps1` copies, without
running `--register`; on Linux `bin/bicraft` and `bin/bicraft-cli`, linked against glibc, with the
integration above. `THIRD_PARTY_CRATES.md` lists the crates of both programs, with the licences
of the fonts egui embeds.

Graphics: on Windows the app asks wgpu for DirectX 12 with the FXC shader compiler that ships
with Windows (some OpenGL drivers and a stray `dxcompiler.dll` fail before the first frame);
`WGPU_BACKEND` and `WGPU_DX12_COMPILER` override it. The card is the one wgpu would choose (a
separate card before the processor's own, unless `WGPU_POWER_PREF=low`), opened on a thread of its
own while the window is made (`apps/bicraft-desktop/src/graphics.rs`).

The window has a second renderer, eframe's OpenGL one (`glow`), for the GPUs wgpu cannot use
(G133: an Intel HD Graphics 5000 Mac on macOS 11, where wgpu's Metal device was lost at start).
`--renderer wgpu|gl`, else `BICRAFT_RENDERER`, chooses it; wgpu is the default. When wgpu fails
before the first frame (eframe returns its error before the app is created: no adapter, a lost
device, no surface), the app runs itself again once with the same arguments and `--renderer gl`,
prints one line saying so with wgpu's error, and ends with that run's exit code; if OpenGL fails
too, the second run's error and wgpu's are both printed and the exit code is 1. The restart is a
new process (winit makes one event loop per process), and it cannot loop: the OpenGL run never
restarts. The file, or the server's report, is opened on its own thread while the window and its
renderer are made ([ui-perf.md](ui-perf.md#starting-the-app)); a failed start stops it, and it had
only been read: the recovery journal is made at the first edit. The control channel is made once
the window is there, so the failed start has bound no port, and `--control` and `--control-file` work in the second run as in the first (its token file
names the second run's `pid`). An error once the app runs ends it as before.

**UI tests** run without a GPU (egui_kittest, the window's logic and accessibility tree): open a
file, the title, the page tabs, switch pages, the Model and Validation tabs, French, slicer and
data-point clicks, resizing (the page re-renders at the new size, one device pixel per screen
pixel; fit width), live reload, unreadable files, remote mode, the model diagram
(`src/tests/model_tests.rs`: the viewer's layout for a star schema; clicks on a table header, a
measure row and a relationship line open their details; "Show all"; Ctrl+wheel zoom about the
pointer, drag, Fit; French; dark; a model-only `.bim` without an error bar). The shared crate's own
tests (`crates/ui/src/tests.rs`, snapshots handed over by a fixed source) cover what does not
need a file: the desktop and browser shells draw the same frames, the fonts, the Home ribbon per
shell, the title, the empty Report tab of a model-only snapshot, and 400 tables, 5,000 measures,
2,000 relationships and damaged snapshots never panic. Pages render on the test thread with
the bundled fonts only, so the results are the same on every machine. `cargo test -p
bicraft-desktop --features gpu-tests` also draws the window with wgpu and, with
`BICRAFT_DESKTOP_SHOTS=DIR`, saves screenshots (report in English and French, after a slicer
click, a cross-highlight, the Model and Validation tabs; the model diagram in English, French
and dark, with a table and a measure selected); it needs a GPU or a software adapter
and is not part of `cargo xtask ci`: `cargo xtask heavy` runs it when wgpu finds an adapter
([ci.md](ci.md#the-nightly-path)).

## Limits

- The same app runs in the browser (`bicraft-cli view`, `/w/<id>/view/app/` on a server), without
  the commands that need a local file: [webui.md](webui.md).
- No OIDC login flow in the app: bring a token.
- Linux: no `--register` (the archive's `install.sh` adds the menu entry), no musl-based distribution.
