# Interface audit, December 2026: placement, consistency and tidiness

A review of 2026-12-22 (0.12.0, commit 482c8f83), not an implementation: what has landed since is
marked **Fixed** or **Closed**, and no gap is open for it yet; lot 3 is in
[section 6](#6-lot-3-one-dialog-frame-2026-12-23). It covers the desktop app's own interface; the browser runs the same
code. It answers one request: is the interface coherent and clean, and are the buttons where a
Power BI Desktop user looks for them?

**How it was read.** 366 pictures drawn without a window by the app's own code, at 1440 × 860
and 1100 × 700, in light, dark and high contrast, in the seven languages and the pseudo-language,
on `testsupport/rendertest`, the Ridgeline Cycles example, an empty model and a small query. Real
clicks and keys drove the dialogs and menus, and all but two pictures have their accessibility tree. The pictures
stay out of the repository; this page names their files. Not covered: a real window (native file
pickers, dragging), a server session with a reader's role (the reading view was opened from the
editor), a browser. Desktop was not started: its places come from
[parity-checklist.md](../parity-checklist.md#desktop-ui-inventory) (Desktop 2.160.1151.0, read
2026-12-02), and "not recorded" means that record does not say.

**Verdict.** The visual base is sound: one icon family, one type scale, three complete themes, no
label cut in any of the seven languages outside the ribbon's overflow. Two things spoil it. The
ribbon shows the command registry rather than an author's tasks: 25 of its commands were seen
opening a raw parameter form, and four buttons can only answer with an error. And the places Desktop
users know (Save and Undo in the title bar, Clipboard first on Home, New visual on Insert, New
measure and Manage roles on Modeling, Show panes on View) are taken by BIcraft's own commands.

In the tables, **Defect** can be fixed without asking; **Taste** needs the maintainer's choice.
Effort, estimated: S under a day, M one to three days, L more.

## 1. Findings, ranked by what a user gains

| # | Finding | Picture | Proposed change | Effort | Kind |
|---|---|---|---|---|---|
| 1 | **Closed 2026-12-22**: Model properties and Interaction settings open Options at Semantic model and Report settings, Theme colors and Text classes open Customize theme at their page; Change sources opens its form, since Data source settings changes no path or server. Test: `no_ribbon_button_answers_with_a_missing_parameter`. **Five ribbon buttons do nothing useful.** Model properties, Change sources, Theme colors and Text classes run at once with no value and answer "needs at least one of `culture`, …" in a red bar; Interaction settings runs, shows nothing and raises the revision. Cause: `opens_form` in `ribbon.rs` opens the form only for a missing *required* value | `click-model-properties.png`, `click-change-sources.png`, `click-theme-colors.png`, `click-text-classes.png`, `click-interaction-settings.png` | Open the matching surface: Options (Semantic model, Report settings), Data source settings, Customize theme's page. At the least, open the form. A test clicks every ribbon button and fails on an error that names a parameter | S | Defect |
| 2 | **Closed 2026-12-22**: a stacked column chart, selected. **New visual asks for numbers.** The most used button of a report tool opens a form with required x, y, width and height, a type to type and a JSON list. A click in the Visualizations gallery does it properly | `click-new-visual.png` | Insert the default chart on a free place of the page and select it, as the gallery does | S | Defect |
| 3 | **Closed 2026-12-22**: `App::shortcuts` asks `KeyboardUi::in_dialog`, which now sees the Edit relationship window too; the Model view's Delete on a relationship had the same fault. **Shortcuts act behind an open dialog.** With Manage relationships, Manage roles, Customize theme, New date table or Data source settings open, Ctrl+M adds a page to the report behind it (revision 0 to 1). `ribbon::shortcuts` lists ten dialogs by hand and misses these; Ctrl+Z, Delete and F5 take the same path (read, not tested) | `kbd-relationship.list-ctrlM.png`, `kbd-role.set_permission-ctrlM.png`, `kbd-theme.customize-ctrlM.png` | Ask one question, "is a modal open?", instead of a list | S | Defect |
| 4 | **A long formula hides the Power Query editor.** The formula box grows with its text: a source step of 360 rows pushes the tabs, the steps and the preview out of the window, and leaves the panes a height of −4 (a panic in a debug build) | `pq-long-formula.png` | Two lines by default, a chevron to expand, six lines at most, then scroll | S | Defect |
| 5 | **Fixed 2026-12-22 (the floor), 2026-12-23 (the default).** **The page is the smallest thing on screen.** Three panes are open by default: the page is drawn at 47 % at 1440 × 860 and 21 % at 1100 × 700. With Selection open as well it falls to 5 %, and with other panes open Problems slides under its neighbour | `tab-home-1440.png`, `tab-home-1100.png`, `pane-selection-1100.png`, `pane-problems-1440.png` | Keep at least 45 % of the width for the canvas: opening a pane closes the least recent one when it would not fit. Below 1280, start with Filters closed | M | Defect (the floor), Taste (the default) |
| 6 | **Fixed 2026-12-23** (the buttons with a pane or a dialog go to it, section 2's list; the forms left have labels from the catalogue, show the command's id only to a developer, say what the command does, and end in its verb; Mark as date table keeps the table form). **Raw parameter forms behind everyday buttons.** Table, Column and Measure properties, Filter, Page filter, Report filter, New role, Role filter, Translate, Add bookmark, Position and size, Add a sparkline and a dozen more show field names in lower-case English ("op", "not in", "force"), "one per line, or a JSON list", the command's id and a button named Run, in every language | `dlg-report.filter.png`, `dlg-measure.set.png`, `dlg-visual.add_sparkline.png`, `dlg-form-fr.png` | Send each button to the pane or dialog that already does the job (section 2); keep the form for the palette's Shift+Enter. For the few left: labels from the catalogue, no id, and a verb in place of Run | M | Defect |
| 7 | **Fixed 2026-12-23.** **Answers shown as JSON.** History, Where used, Unused objects, Best practices, Validate model, Aggregations, Memory budget and Licences open a tree of engine keys (`can_undo false`, `max_bytes 268435456`, `{"kind":"column",…}`, 20-character page ids) under the command's id | `dlg-history-fr.png`, `click-where-used.png`, `click-aggregations.png`, `dlg-model.unused.png`, `dlg-about.licenses.png` | A list for History (click to go back to a step) and for usage (object, used by, Go to); plain text for Licences; the JSON behind a Details arrow | M | Defect |
| 8 | **Closed 2026-12-23.** **Home starts with file commands and themes.** Open, Connect, Reload, Recent files, Recent servers, Quit, Light, Dark and High contrast take the first third. Clipboard is sixth and has no Cut or Copy; in French, German, Spanish, Portuguese and Japanese, Undo or the Format painter is out of sight at 1440 | `tab-home-1440.png`, `lang-fr-home.png`, `lang-de-home.png` | Clipboard, Data, Queries, Insert, Calculations, as in the record; the file commands in File, the themes in the title row | S | Taste |
| 9 | **Closed 2026-12-23.** **No Save, Undo, Redo or Settings in the title row.** Its only button at the left is Reload, which is also on Home beside Refresh with the same icon. Saving takes Ctrl+S or File. The record says these are "placed" in the title bar: they are not | `tab-home-1440.png` | Save (with a dot while there are changes), Undo and Redo at the left; Settings by the theme button; Reload to File › Info | S | Taste |
| 10 | **Closed 2026-12-22** (without the retry countdown of section 4). **An error turns the window "offline".** After any refused command the status bar's connection pill goes red and says offline, for a local file | `click-model-properties.png` | Tie the pill to the connection, and hide it for a local file | S | Defect |
| 11 | **Fixed 2026-12-23.** **Dialogs whose buttons are out of sight.** New date table and Icons open at a default height and scroll their Create or Insert button away, with room left below | `dlg-model.add_date_table.png`, `dlg-icon.add.png`, `dlg-date-table-1100.png` | A fixed footer under the scrolling body (finding 13's shared footer). **Done 2026-12-23** (section 6) | S | Defect |
| 12 | **Closed 2026-12-23**: section 2's eight groups; the tab fits at 1100 in English and at 1440 in the seven languages. **Usual modeling commands are missing from Modeling.** No New measure, Quick measure, New column or Manage roles; instead New role and Role filter (raw forms), four calculation-group buttons and four translation ones. The tab overflows at 1440 in every language, so View as is never seen | `tab-model-1440.png`, `tab-model-1100.png` | Section 2: seven groups that fit at 1100 | M | Taste |
| 13 | **Fixed 2026-12-23.** **Three rules for dialog buttons.** Right, Cancel then primary (forms, Connect); left, primary then Cancel (Get data, Enter data, relationship, parameters, theme, quick measure); right, primary then Cancel (Options). Close is primary at the right in one manager, primary at the left in another, plain at the top of answers. [design.md](../dev/design.md) §7 asks for right, primary then Cancel | `dlg-relationship.add.png`, `dlg-role.set_filter.png`, `dlg-options.png`, `rc-dlg-relationships.png`, `rc-dlg-roles.png` | One `widgets::dialog_footer` used by all; a manager's Close is plain. **Done 2026-12-23** (section 6): right, primary then Cancel, the maintainer's choice | M | Defect (one rule), Taste (which) |
| 14 | **Fixed 2026-12-23.** **Engineer's words in the status and title rows.** `✓ file.open`, `✓ view.interact`, `rev 0`, `live`, also for readers | `tab-home-1440.png`, `reader-1440.png` | "Saved", "Unsaved changes", or the last action in words ("Page added"), gone after 6 s; the ids stay in the palette and in a developer option | S | Taste |
| 15 | **Fixed 2026-12-23.** **Tooltips in English with the command's id, in every language** | `tip-relationships-fr.png` | One translated sentence per ribbon button (about 150 strings, estimated), the shortcut, no id | M | Defect (language), Taste (id) |
| 16 | **Closed 2026-12-23**: a caption line, in the Power Query editor too. **Ribbon groups have no name,** though the registry knows them | `tab-insert-1440.png` | A caption line under each group (about 14 px higher, estimated), or names as tooltips on the separators | S | Taste |
| 17 | **Fixed 2026-12-23.** **Validation is in five places:** the view rail, Analyze's Show validation, its two counts, Validate model and Validate report, and the Problems pane. The view's rows are raw text and cannot be clicked, the pane's can | `view-validation-1440.png`, `pane-problems-1440.png`, `click-validate-model.png` | Keep the Problems pane and its status button; remove the view from the rail | M | Taste |
| 18 | **Fixed 2026-12-22.** **File types and visual types leak.** The Selection pane shows `hundredPercentStackedBarChart`, Export data `clusteredColumnChart`, Sync slicers seven rows named "Slicer" | `pane-selection-1440.png`, `dlg-visual.export_data.png`, `pane-sync-1440.png` | A name for all types; the title or the field's name first ("Slicer: Region") | S | Defect |
| 19 | **Fixed 2026-12-22** (the header was a foreground layer in `menus.rs`). **A visual's "…" button is drawn over dialogs** | `lang-fr-dlg-roles.png` | Draw it with the canvas, below windows (`canvas.rs` uses the tooltip layer) | S | Defect |
| 20 | **Closed 2026-12-22**: the list, a box each, Remove (n). **Remove unused deletes at once** every unused measure, column and table, without a list or a question (one undo step) | `click-remove-unused.png` | Show the list of Unused objects with boxes, then Remove | S | Defect |
| 21 | **Closed 2026-12-23.** **No way to the panes from View.** Selection, Bookmarks and Sync slicers open from three small icons with no name; Filters and Performance analyzer from elsewhere | `tab-view-1440.png` | View › Show panes, five toggles | S | Taste |
| 22 | **Fixed 2026-12-23.** **Options is hard to reach and hard to read.** File › Options and settings › Options, only with a file open. Its first page has one setting and five "Not applied by BIcraft" notes | `dlg-options.png`, `file-options-1440.png`, `start-screen-1100.png` | Open it with no file (global pages only); start on a page with settings; fold what does not apply under one line | M | Defect (no file), Taste (notes) |
| 23 | **Fixed 2026-12-23.** **Empty states give no next step.** An empty model says "The model has no tables.", "No table" and "The model has no tables yet" in three views; an empty page is blank | `empty-report.png`, `empty-data.png`, `empty-model.png` | One sentence and two buttons, Get data and Enter data; on an empty page, a hint to pick a visual | S | Taste |
| 24 | **Fixed 2026-12-22.** **Reading view keeps the editor's traces:** "Add data fields here" boxes in Filters, Reload, the command pill, an empty Filters pane open | `reader-1440.png`, `reader-bookmarks-1100.png` | Hide the boxes and pills; close Filters when the page has none | S | Defect |
| 25 | **The Power Query editor looks like another program:** filled tabs instead of underlined ones, no ribbon card, groups of four that move everything below by 15 px from tab to tab, no arrow when the ribbon overflows, numbers aligned left | `pq-home-en-1440.png`, `pq-transform-en-1440.png` | Use the main ribbon's widgets and the Data view's grid rules | M | Defect |

## 2. Where the buttons are

**Done 2026-12-23**: the proposals of this section are in the app, and the tables below stay as they
were read on 2026-12-22. What differs: Mark as date table keeps its form, and the Validation view
stays on the rail (finding 17). [desktop.md](../dev/desktop.md#the-window) describes the ribbon as it is.

Every ribbon button, from the registry ([commands-ui.md](../agents/commands-ui.md)) and the groups the app adds
itself (in brackets). **Same**: at Desktop's place. **Moved**: Desktop has it elsewhere, or has it and
BIcraft's ribbon does not ("absent"). **BIcraft's own**: Desktop has no such button. The proposals
follow Desktop's organisation only; icons and words stay BIcraft's. Of the buttons present,
57 are at Desktop's place, 56 have moved and 70 are BIcraft's own (counted from this table; a
group's button counts once each time it is drawn).

What the table shows at a glance:

- **In two places or more:** New page (Insert, Report, the page tabs), Performance analyzer (Analyze,
  Optimize), Reload (title row, Home), light and dark (title row, Home), Mark as date table and Table
  properties (one command), New layout (Modeling, the diagram's tabs), the TMDL and DAX query commands
  (ribbon and editor bar), zoom (ribbon and header of the Model view).
- **Too full:** Modeling (up to 12 groups, overflows at 1440 in every language), Home (overflows at 1440 in five languages of
  seven, at 1100 in all), Analyze (overflows at 1100).
- **BIcraft's own tabs hide usual commands:** Report holds New visual and the filters; Analyze holds
  Run DAX query. With the moves below Report is empty and can go; Analyze keeps what is BIcraft's own.
- **Developer tools at prime places:** the visual project commands fill Insert › Visuals; the Spec
  commands sit in the middle of Report.

**The two tabs that matter, as proposed.** Home: Clipboard (Paste, Cut, Copy, Format painter), Data (Get
data, Enter data), Queries (Transform data, Refresh, both with a menu), Insert (New visual, Text box),
Calculations (New measure, Quick measure), Open in Desktop. Modeling: Relationships (Manage), Calculations (New
measure, Quick measure, New column, New table, New calculation group), Calendars (Mark as date table,
New date table), Parameters, Security (Manage roles, View as), Translations and Value styles as menus.

| Tab | Group | Button | Where Desktop has it | Status | Proposed place |
|---|---|---|---|---|---|
| Title row | (left) | Reload | — | BIcraft's own | Remove; keep it in File › Info and on F5 |
| Title row | (left) | Save, Undo, Redo, Settings (absent) | Title bar: save, undo, redo, settings, light and dark theme | moved | Add Save, Undo, Redo at the left; Settings beside the theme button |
| Title row | (right) | Light / dark | Title bar | same | Keep |
| Title row | (right) | Search commands | not recorded | BIcraft's own | Keep |
| Home | (File) | Open…, Recent files | File view: Open | moved | File only (also Ctrl+O and the + tab) |
| Home | (File) | Connect to server…, Recent servers | — | BIcraft's own | File › Open › Servers only (already there) |
| Home | (File) | Reload | — | BIcraft's own | File › Info; third Reload/Refresh button of the window |
| Home | (File) | Quit | not recorded | BIcraft's own | File, last entry |
| Home | (Display) | Light, Dark, High contrast | Title bar (light and dark) | moved | Title row button, high contrast in its menu and in Options |
| Home | Share | Open in Desktop | — | BIcraft's own | File › Export, or last on Home |
| Home | Queries | Transform data (menu) | Home › Queries | same | Keep, big button |
| Home | Queries | Data source settings | Home › Transform data menu; File › Options and settings | same | Menu only (it is already in Transform data's menu) |
| Home | Queries | Change sources | — | BIcraft's own | Transform data's menu |
| Home | Queries | Edit parameters | Home › Transform data menu | same | Keep in the menu |
| Home | Queries | Refresh | Home › Queries | same | Keep, big button with a menu |
| Home | Queries | Refresh schema | Home › Refresh menu | moved | Refresh's menu |
| Home | Data | Get data | Home › Data | same | Keep |
| Home | Data | Enter data | Home › Data | same | Keep |
| Home | Data | Import table | — (Excel workbook, SQL Server and recent sources are Desktop's shortcuts here) | BIcraft's own | Get data's menu |
| Home | Calculations | New measure | Home › Calculations; Modeling › Calculations | same | Keep; add it to Modeling too |
| Home | Calculations | Quick measure | Home › Calculations; Modeling › Calculations | same | Keep; add it to Modeling too |
| Home | Clipboard | Paste | Home › Clipboard (first group) | same | First group of Home, with Cut and Copy |
| Home | Clipboard | Format painter | Home › Clipboard | same | First group of Home |
| Home | Clipboard | Cut, Copy (absent) | Home › Clipboard | moved | Add: today only in the visual's menu |
| Home | Undo | Undo, Redo | Title bar | moved | Title row |
| Home | Undo | History | — | BIcraft's own | Menu of the title row's Undo |
| Home | Insert (absent) | New visual, Text box, More visuals | Home › Insert | moved | Add the group: New visual, Text box |
| Insert | Pages | New page | Insert › Pages | same | Keep |
| Insert | Visuals | Import a visual | Insert › Visuals › More visuals › from a file | same | More visuals' menu |
| Insert | Visuals | Remove a custom visual | not recorded | BIcraft's own | More visuals' menu |
| Insert | Visuals | New visual project, Compile a visual, Package a visual, Export a BIcraft visual | — | BIcraft's own | One menu button, Visual projects, last on Insert |
| Insert | Visuals | New visual (absent here) | Insert › Visuals (first) | moved | Add as this group's big button |
| Insert | Sparklines | Add a sparkline | Insert › Sparklines (last) | same | Keep, after Elements as in the record |
| Insert | Elements | Text box, Buttons, Shapes, Image | Insert › Elements | same | Keep |
| Insert | Elements | Icons | — | BIcraft's own | Keep |
| Report | (Pages) | Previous page, Next page | Status bar | moved | Status bar, beside Page 1 of N |
| Report | Report | New report | — | BIcraft's own | Shown only on a model without a report |
| Report | Visuals | Custom visuals | — | BIcraft's own | Insert › Visuals › More visuals' menu |
| Report | Visuals | New visual | Insert › Visuals; Home › Insert | moved | Insert and Home |
| Report | Report measures | New, Edit, Delete report measure | Modeling (on a report without its own model) | moved | Modeling, only when the report has no model of its own |
| Report | Spec | Apply spec, Compare with spec, Extract spec | — | BIcraft's own | File › Export (Extract, Compare) and the palette (Apply) |
| Report | Pages | New page | Insert › Pages | moved | Insert only: second New page button |
| Report | Pages | Arrange visuals | — | BIcraft's own | Format › Arrange |
| Report | Filters | Page filter, Report filter, Clear page filters, Clear report filters | Filters pane | moved | Filters pane only (its cards do it) |
| Modeling | (View, Model view only) | Fit to window, Zoom in, Zoom out, Actual size | Diagram's own controls | moved | Status bar, as the Report view; remove from the ribbon and the diagram's header |
| Modeling | Properties | Model properties | not recorded | BIcraft's own | Properties pane of the Model view |
| Modeling | Relationships | Manage relationships | Modeling › Relationships | same | Keep, big button |
| Modeling | Relationships | New relationship, Edit relationship | Inside Manage relationships | moved | The dialog only (its New… and Edit…) |
| Modeling | Calculations | New table | Modeling › Calculations | same | Keep |
| Modeling | Calculations | New measure, Quick measure, New column (absent) | Modeling › Calculations | moved | Add: a modeler looks for them here first |
| Modeling | Calculations | New date table | — | BIcraft's own | Calendars, beside Mark as date table |
| Modeling | Calculations | Refresh info table | — | BIcraft's own | New table's menu |
| Modeling | Calculations | Find and replace in DAX, Measures from a template | — | BIcraft's own | Last in the group, or New measure's menu |
| Modeling | Calendars | Mark as date table | Modeling › Calendars; Table tools | same | Keep |
| Modeling | Value styles | Value styles, Apply value styles | — | BIcraft's own | Column's menu and the Table tab |
| Modeling | Parameters | New parameter (Numeric range, Fields) | Modeling › Parameters | same | Keep |
| Modeling | Parameters | Fix field | — | BIcraft's own | Stays in the menu |
| Modeling | TMDL (TMDL view only) | Format, Apply, Preview TMDL script | TMDL view's ribbon and editor | same | One place: the editor's own bar has the three already |
| Modeling | Calculation groups | New calculation group | Modeling › Calculations | same | Calculations group, big enough to find |
| Modeling | Calculation groups | Calculation group properties, New calculation item, Edit calculation item | Model view's explorer and Properties pane | moved | Model explorer's menu |
| Modeling | Layouts | New layout | Diagram's layout tabs (+) | moved | The + of the layout tabs only (already there) |
| Modeling | Security | New role, Role filter | Inside Manage roles | moved | Replace by one Manage roles button |
| Modeling | Security | Manage roles (absent as a name) | Modeling › Security | moved | Add; the dialog exists (Manage security roles) |
| Modeling | Translations | New culture, Translate, Export translations, Import translations | — | BIcraft's own | One menu button, Translations, last |
| Modeling | (Security) | View as | Modeling › Security | same | Beside Manage roles; today last, after Translations, and out of sight at 1440 |
| Design | Customize page | Page format | Design › Customize page (three buttons: size, background, wallpaper) | same | After Themes, as in the record |
| Design | Themes | Themes, Browse for themes, Save current theme, Reset theme, Customize current theme | Design › Themes | same | Keep |
| Design | Themes | Theme colors, Text classes, Visual styles | Inside Customize | moved | Customize theme only (it has these pages); two of them only show an error today |
| Analyze | (first) | Show validation | — | BIcraft's own | The Problems pane; see finding 17 |
| Analyze | Storage | Storage statistics, Export VPAX | — | BIcraft's own | Keep |
| Analyze | Validate | Validate model, Validate report | — | BIcraft's own | One Check button that opens the Problems pane |
| Analyze | Validate | Best practices, Repair report | — | BIcraft's own | Keep |
| Analyze | Usage | Where used, Unused objects, Remove unused | — | BIcraft's own | Keep |
| Analyze | DAX | Run DAX query, Update model | DAX query view | moved | The DAX query view's own bar only (already there) |
| Analyze | Performance | Performance analyzer | Optimize; View › Show panes | moved | Optimize and View; remove here |
| Analyze | Performance | Clear cache, Aggregations, Memory budget | — | BIcraft's own | Optimize, a group of its own |
| Analyze | Tests | Run tests | — | BIcraft's own | Keep |
| Analyze | (counts) | Invalid model objects, Report errors | — | BIcraft's own | Status bar's Problems button |
| Analyze | BIcraft deployment | Data cache file, Apply environment, Check environment | — | BIcraft's own | Keep, last |
| View | Page view | Page view | View › Scale to fit | same | Keep |
| View | Mobile layout | Mobile layout | View › Mobile | same | Keep |
| View | Mobile layout | Phone layout when narrow, Auto-create, Remove all | Mobile layout's own ribbon: not recorded | BIcraft's own | Shown only in the mobile layout |
| View | Page options | Gridlines, Snap to grid, Lock objects | View › Page options | same | Keep |
| View | Page options | Smart guides | not recorded | BIcraft's own | Keep |
| View | (Display) | High-contrast colours | not recorded | BIcraft's own | Keep |
| View | (Reading) | Reading view, Report only | — | BIcraft's own | Keep, first or last group |
| View | Show panes (absent) | Filters, Bookmarks, Selection, Performance analyzer, Sync slicers | View › Show panes | moved | Add the five toggles; today only three unlabelled icons at the right edge |
| View | Language | Visual text language, Show translations | — | BIcraft's own | One menu button |
| View | Preview | As-of date, DirectQuery sources | — | BIcraft's own | One menu button, Preview |
| View | Bookmarks | Add bookmark, View bookmark | Bookmarks pane | moved | The pane only (both are in it) |
| Optimize | Pause visuals | Pause visuals, Refresh all visuals | Optimize | same | Keep |
| Optimize | Optimization presets | Optimization presets | Optimize | same | Keep |
| Optimize | Apply | Apply all slicers | Optimize | same | Keep |
| Optimize | (Performance) | Performance analyzer | Optimize | same | Keep |
| Format | Interactions | Edit interactions, Apply drill down filters to | Format › Interactions | same | Keep |
| Format | Interactions | Action | not recorded as a ribbon button | BIcraft's own | The Format pane of a button, a shape or an image |
| Format | Interactions | Interaction settings | not recorded as a button | BIcraft's own | File › Options, report settings |
| Format | Arrange | Layer order, Align, Group | Format › Arrange | same | Keep; Ungroup in Group's menu |
| Format | Arrange | Ungroup | Format › Arrange › Group menu | same | Group's menu |
| Format | Arrange | Position and size, Show or hide, Tab order | Format and Selection panes | moved | The panes |
| Format | Arrange | Snap to grid | — | BIcraft's own | Rename: same words as View's toggle, another action |
| Format | Arrange | Mobile layout | View › Mobile | moved | Mobile layout only: same words as View's button, another action |
| Visual | Type | Change type | Insert › Visuals; Visualizations pane | moved | The pane; keep the button first |
| Visual | Type | Chart spec, BIcraft chart | — | BIcraft's own | One menu button |
| Visual | Data | Add, Remove, Move field, Summarize | Visualizations pane's wells | moved | The pane only |
| Visual | Data | Data format, Small multiples | Format pane | moved | The pane only |
| Visual | Filters | Filter, Clear filters | Filters pane | moved | The pane only |
| Visual | Format | Format | Visualizations pane | moved | The pane; the button should open it, not a form |
| Visual | Analytics | Analytics lines | Visualizations pane; Data and drill › AI (find anomalies) | moved | The Analytics tab of the pane |
| Visual | (absent) | Show as a table, See records, drill actions, Data groups | Data and drill: Show, Drill actions, Data groups | moved | This tab: they are in the visual's menu only |
| Table | Columns | Remove date variations | — | BIcraft's own | Last; it is the tab's first button today |
| Table | Columns | New column | Table tools; Column tools | same | Calculations group with New measure |
| Table | Columns | Column properties | Column tools (one control per property) | same | Keep |
| Table | Properties | Table properties, Storage mode | Table tools; Properties pane | same | First group; Storage mode in the pane |
| Table | Groups | Data groups | Column tools | same | Keep |
| Table | Hierarchies | New hierarchy, Edit hierarchy | Column's menu | moved | Column's and hierarchy's menus |
| Measure | Properties | Measure properties | Measure tools (name, format, decimals, category as controls) | same | Show the controls in the ribbon, as the Data view's Column tools do |
| Measure | Structure | Home table | Measure tools | same | Keep, a drop-down |

## 3. Consistency

**Same action, several names or icons** (defects unless said).

| What | Where | Proposal |
|---|---|---|
| Reload, Refresh, Refresh schema, Refresh all visuals, Clear cache, Reset theme, Refresh preview: one icon | Title row, Home, Optimize, Analyze, Design, Power Query | Refresh keeps it; Reload leaves the ribbon; Reset takes the undo arrow; Clear cache the bin |
| Save As, Save as, Save a copy as. The last is on File › Export, and its text says the new file *becomes the open one*, which is Save as | `file-export-1440.png` | One name, Save as, in File only |
| Convert a file / Convert to another format; Export to PNG / Render the page to PNG; Compare files / Compare with another file; Redact a copy / Redact a copy for sharing | Palette, File › Export | File's longer names everywhere |
| Color and colour, license and licence: "Theme colors" and "Data colours" can be on screen together | `tab-design-1440.png`, `pane-format-1440.png` | American spelling in English, as the file formats use (32 strings are British and 41 American today, measured) |
| One picture for several commands on one tab: Chart spec, BIcraft chart, Change type and Analytics lines; Manage and New relationship; Page format, Themes and Theme colors; Action and Edit interactions; Gridlines, Enter data and Arrange visuals | `tab-visual-1440.png`, `tab-model-1440.png`, `tab-design-1440.png` | Most go away with section 2; draw the rest |
| Measure: Σ in ribbons and the diagram, a calculator in the field wells; Σ is also the DAX query view, and in Visual calculations a column has it | `pane-build-1440.png`, `dlg-visual.calculation.add.png` | Σ is a measure only; a query icon for the view |
| Actual size has the search icon; Uncomment has the undo arrow; Data source settings is a lock on Home, a server in File; Save and Save as share a picture | `view-model-1440.png`, `view-query-1440.png`, `file-options-1440.png` | One picture per meaning |
| Column types are written `Aa`, `abc` and `ABC` | `view-data-1440.png`, `view-model-1440.png`, `pq-home-en-1440.png` | One set of badges |
| The Data pane: title and folded tree (Report), title and a list always open, without measures (Data), tabs without a title (Model, DAX query) | `view-data-1440.png`, `view-query-1440.png` | One pane component; the tabs where they apply |
| Zoom: status bar in Report; twice in the Model view (ribbon and header), none in its status bar | `view-model-1440.png` | Status bar in both |
| Snap to grid and Mobile layout each name two different actions, on View and on Format | `tab-view-1440.png`, `tab-format-1440.png` | Rename or remove Format's |
| French: *Descendre* is Drill down and Move down, *Extraire* is Extract and Drill through, *Dissocier* is Ungroup and Unsync, *Exécuter* and *Lancer* are Run; *Exporter en PDF* and *au format PDF* | Catalogue | One word per meaning |
| Model view's details have lower-case labels ("culture", "tables") beside "Name", "Description" | `tab-table-1440.png` | Sentence case |

**Layout.** Dialog titles are centred on a grey bar, but Options has its title at the left on white.
Dialogs open at four different heights. Data source settings puts Close on a line under the other
buttons; Get data puts Connect and Cancel in the middle of the window. Edit parameters without a
parameter still offers OK and Cancel. The shortcut list's second column starts at two different places.
A colour box shows black while its hint says `#118DFF` (`dlg-visual.add_sparkline.png`).

**Disabled without a reason.** The ribbon, the menus and Power Query's transforms say why; keep that.
These files grey controls and never do (count of greyed controls, measured): Enter data 8,
Incremental refresh 7, Format pane 5, Options 5, Conditional formatting 4, Properties 4, Manage
roles 3. Also without a reason: Edit and Delete in Manage relationships, whose first row is shaded
as if selected, Apply formula, and Previous and Next page. Defect, S. Fixed 2026-12-22 in the
Format pane, Properties, Filters, Build, Selection and Sync slicers; the dialogs, Apply formula and
the page buttons are left.

**Menus.** The visual's menu lists Focus mode to Show lineage with one separator, "Sort axis" and
"Sort" apart, and Rename group on a visual in no group (`menu-visual.png`). Propose five blocks: see,
data, clipboard, calculation and drill, group. The table's menu has the same fault
(`menu-data-table.png`); the page tab's is good (`menu-page-tab.png`). S, defect.

**Keyboard and focus.** Key tips, the shortcut list and the focus ring work. Besides finding 3: key
tips cover the tab names they label (`keytips.png`), and the three rails have only icons.

**Errors.** Engine messages reach the user with backquoted parameter names and the command's id
(`click-text-classes.png`). A refused action on a visual says so only in the status bar, in grey
(`dlg-visual.set_action.png`). Propose: name the surface, not the id, and use the
same bar for both. M, defect.

**Languages.** No cut label was found in the pictures of the seven languages. What breaks is width:
Home, Modeling and Analyze overflow, and Power Query's "Not folded" touches the window's edge in
French. In English whatever the language: tooltips (15), forms (6), answers (7), engine errors.

**Themes.** Dark and high contrast are complete, dialogs included (`dark-format.png`,
`high-contrast-format.png`, `high-contrast-file.png`). Nothing to fix there was seen; contrast ratios
were not measured again.

**Documentation behind the code.** [desktop.md](../dev/desktop.md) still says "Reader only: no editing, no saving" in its Limits;
[webui.md](../dev/webui.md)'s checklist marks as missing the validation jumps the Problems pane has;
[parity-checklist.md](../parity-checklist.md) says Save and Settings are in the title bar.

## 4. The old HTML viewer: what it has that the app lacks

**Done 2026-12-23** (lot 9): the rows marked "Done" below, and the app is the viewer. `--ui html`
keeps the page for one version; its removal, with `crates/view/tests/page.rs`, is for the version
after.

Read in `crates/view/src/page.html` (6,670 lines) and looked for in `crates/ui/src`. Everything else
in it is in the app, which also has what the page never drew (Filters pane, maps, decomposition tree,
bookmark navigator, editing).

| What the page has | In the app | Size | Before the default changes? |
|---|---|---|---|
| Works without WebAssembly or WebGL, small to load | The app is about 7 MB in gzip (G259); a browser that cannot run it gets a sentence and the link to the page | L | Decided: `--ui html` stays one version |
| Report text is page text: browser search, selection, copying, a reader's own zoom | Drawn; the accessibility tree has it | L | No: note it as a loss |
| Panels stack under 860 px (phones) | Phone layout for the page; under 860 points the panes open over it, one at a time | M | Done |
| A download button for the saved file, with a warning on unsaved edits, on a server | The title row's Download | S | Done |
| Open in Power BI Desktop in `bicraft-cli view` (a token per launch) | The title row's button, with the token of the launch | S | Done |
| Follow active page, for a read-only viewer | Beside the page tabs, or in the status bar | S | Done |
| Changes flash: visuals, tables, measures and the last command, with its time and error | Outlines on the page and the Model view that fade; the last command's time in its tooltip, its error spoken too. Measures light their table | S | Done |
| "Offline, retrying in N s" | The same | S | Done |
| A notice when the server's snapshot is of a newer version | "Newer server" in the title row | S | Done |
| Visual details: issues, fields by role, filters applied or ignored, 30 rows of data, position, identity, group, raw JSON | Partly: Build pane, Show as a table, Size and position; no issues, no filter status | M | No |
| Page details: size, visual count, hidden, visuals with issues, list of visuals, theme, the 500-visual note | Selection pane lists the visuals; the rest is missing | S | No |
| Wireframe mode (type, title, fields in place of the drawing) | None | M | Dropped (2026-12-23): it dates from before the renderer |
| Validation cards whose lines jump to the object, and a card of visual issues | Problems pane, for editors; the Validation view does not jump | S | With finding 17 |
| List of invalid measures, with jumps | Problems pane | — | Done |
| Raw JSON of a model object | Model view, in its details | — | Done |
| Follows the system's light or dark setting | Follows only its high contrast; light by default | S | Taste |
| A refusal fades after 6 s; Escape clears the selection | The red bar stays; Escape closes popups only | S | No |
| No hit areas for a read-only viewer | None: the pages turn in the window alone | S | Done |

The rows without "Done" stay as they are: they were not asked for before the change.

## 5. Proposed lots

Each lot owns its files. Lots 1 to 5 can run together; 6 follows 1 and 2; 7 and 8 follow 6. The
layout decisions of lot 6 come first from the maintainer.

| Lot | Contents (findings) | Files it owns | Size |
|---|---|---|---|
| 1. Buttons that work | 1, 2, 3, 20 | `ribbon.rs`, `analyze_ui.rs` | S to M |
| 2. Title and status rows | 9, 10, 14, the Home part of 8 | `app.rs` | S to M |
| 3. Dialog frame | 11, 13, layout notes, disabled reasons in dialogs | `widgets.rs` (new footer), `dialogs.rs`, the `*_dialog.rs` files, `date_table_dialog.rs`, `icon_gallery.rs`, `autodetect.rs`, `get_data.rs`, `enter_data.rs`, `param_edit.rs`, `source_settings.rs` | M |
| 4. Power Query editor (done 2026-12-23) | 4, 25 | `pq_editor.rs`, `pq_tabs.rs`, `m_box.rs` | M |
| 5. Panes and canvas | 5, 18, 19, 24, the rest of the disabled reasons | `panes.rs`, `selection_pane.rs`, `sync_pane.rs`, `filters_pane.rs`, `format_pane.rs`, `props_pane.rs`, `canvas.rs`, `reading.rs` | M |
| 6. Ribbon as in section 2 | 8, 12, 16, 21, the forms of 6 that move to panes | engine `command_ui.rs` and the commands' places, `registry_table.rs` (generated), `registry.rs`, `ribbon.rs`, `docs/agents/commands-ui.md` | M to L |
| 7. Answers, forms and words | 6 (the rest), 7, 15, 23, names of section 3 | `answer.rs`, `form.rs`, `registry.rs`, `icons.rs`, `menus.rs`, `data_view.rs`, `model_view.rs`, `lang/*.json` | L |
| 8. One place for problems, and Options | 17, 22 | `problems_pane.rs`, `view_rail.rs`, `options_dialog.rs`, `options_page.rs`, `backstage.rs`, `app.rs` | M |
| 9. The app as the viewer (done 2026-12-23) | Section 4's must-haves | `crates/view`, `apps/bicraft-web`, `view_cmd.rs`, `source.rs`, `remote.rs` | L |

**Decisions wanted from the maintainer:** Home and Modeling as in section 2 (yes or no); captions
under the groups; the dialog buttons' side; command ids out of tooltips and the status bar; the
Validation view removed; Filters closed by default in a small window; the order of lots 6 and 9.

## 6. Lot 3: one dialog frame (2026-12-23)

The maintainer's rule: buttons at the right in every dialog, the primary button then Cancel; a
manager's Close is a plain button at the same place. Every dialog now draws its body in
`widgets::dialog_body` and its buttons in `widgets::dialog_footer`, under the body, so they stay in
sight. `tests/dialog_footer_ui_tests.rs` opens the dialogs in every language at 1440 × 860 and
1100 × 700 and checks it. "Left" below means left-aligned under the body; "other actions" are the
buttons now at the footer's left.

| Dialog | Before | After (at the right; other actions) |
|---|---|---|
| New date table | left, at the end of the scrolling body: out of sight | Create, Cancel |
| Icons | left, at the end of the scrolling body: out of sight | Insert, Cancel |
| Quick measures | left | OK, Cancel |
| New numeric range and field parameter | left | Create, Cancel |
| New folder, Rename folder | left, Rename or Create plain | Create or Rename, Cancel |
| Visual calculations | Apply under the formula; Back to report at the top right | Apply, Back to report |
| Groups | left | OK, Cancel |
| Find and replace in DAX | left: Preview, Apply, Close | Apply, Close; Preview stays in the body |
| New measures from a template | left: Preview, Create, Close | Create, Close; Preview stays in the body |
| Export translations | left | Export, Cancel |
| Import translations | left: Apply, Close | Apply, Close |
| Value styles | left: OK, Remove styles, Cancel | OK, Cancel; Remove styles |
| View as roles | left | OK, Cancel |
| Embed tokens | left | Make a token, Close |
| Manage relationships | Close primary at the right; none while reading | Close; New, Autodetect, Edit, Delete |
| New relationship, Edit relationship | left | OK, Cancel |
| Autodetect relationships | left | Add, Cancel |
| Edit parameters | left; OK and Cancel even without a parameter | OK, Cancel; Close without a parameter |
| Manage security roles | Close primary, left | Close |
| Perspectives | left: Save, Close | Save, Close |
| Customize theme | left | Apply, Cancel; "No change yet." |
| Remove a custom visual | Close left; the confirmation at the right | Close; "Remove it, keep the visuals", Cancel |
| Storage mode | right, Cancel then OK; out of sight with many tables | OK, Cancel |
| Incremental refresh | right, Cancel then Apply | Apply, Cancel |
| Manage aggregations | right, Cancel then Apply all | Apply all, Cancel; Clear |
| Get data | left under the fields, in the middle of the window | Connect, Cancel |
| Navigator | left: Load, Transform data, Back, Cancel | Load, Cancel; Transform data, Back, the count |
| Options | right, OK then Cancel | OK, Cancel; the number of changes |
| Data source settings | Close alone on a line under the row's buttons; OK and Sign in left | Close; OK or Sign in, then Cancel, while a form is open |
| Enter data, Edit data | left | Load or OK, Cancel; the size of the table |
| Command forms (every command's parameters) | right, Cancel then Run | its verb (Add, Apply…), Cancel or Close |
| Command answers | Close at the top right | Close |
| Connect to a server | right, Cancel then Connect | Connect, Cancel |
| Delete page, close without saving | right, Cancel then the action | the action, Cancel |
| New project | right, Cancel then Create | Create, Cancel |
| Recover unsaved changes | right: Later, Discard, Recover | Recover, Later; Discard |
| Keyboard shortcuts | Close at the right; out of sight at 1100 × 700 in French | Close |
| Insert a button, Choose an image | no button (the title's ×) | Cancel |
| Image | left, no Cancel | Apply scaling, Cancel; Replace image |
| Action | Apply action in the body, no Cancel | Apply action, Close (Apply keeps it open) |
| Page format | left, no Cancel | Apply page format, Cancel |
| Export data | left | Download or Export, Cancel |
| Conditional formatting | right, OK then Cancel; Remove left | OK, Cancel; Remove conditional formatting |
| Data view's custom filter | left | OK, Cancel |
| Transform data: query and step properties, transform forms, Filter rows | left | OK, Cancel |
| Transform data: Advanced editor | left: Done, Format, Cancel | Done, Cancel; Format |

Left from section 3, for later lots:

- Greyed controls that are not a footer's primary button still give no reason (Enter data,
  Incremental refresh, Options, Conditional formatting, Manage security roles, Apply formula).
- Options keeps its title at the left, and dialogs still open at the height their content needs.
- Add sparkline's colour box shows black while its hint says `#118DFF`.
- Not dialogs, unchanged: Transform data's inline renames and its "changes not applied" bar, and
  the Data view's filter list, which is a pop-up menu.
