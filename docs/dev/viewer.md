# The snapshot and the viewer server

What the engine tells of a report to those who draw it, how the viewer server hands it to a browser, and what a reader can do on a page. The window that shows it is in
[interface.md](interface.md), the browser app in [browser-app.md](browser-app.md).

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
| `last_state` | off | visuals not computed yet show what an earlier session kept ([the last state](interface.md#the-last-state-of-a-report)); only a window sets it, never an answer to a program |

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
over the visual's, with each other field of the visual that they change (the `text` of a text box, a `button`, the settings of one of BIcraft's own visuals), and `data` when it has conditional formats of its own (`mobile_snapshot`, `conditional_on_phone`, `crates/engine/src/visual_extras.rs`). The app makes a page 324 wide of these and draws it as any page ([mobile layout](interface.md#mobile-layout),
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
| `GET /`, `GET /app/` | the browser app ([serving it](browser-app.md#serving)) |
| `GET /api/state` | the latest snapshot |
| `GET /api/events` | server-sent events: each new snapshot, inline up to `INLINE_LIMIT`, else its number only |
| `GET /api/first` | on a server, the first page of a phone, drawn by the server (`crates/view/src/first.rs`) |
| `GET /api/asset/<id>`, `GET /api/font/…` | an image; the glyphs of characters the app lacks |
| `POST /api/interact` | a click, or an export |
| `GET /api/download/<id>` | a file an export made |
| `POST /api/open-in-desktop` | hands the saved file to the system |
| `/api/control` | the control channel, with `--control` ([control channel](interface.md#control-channel-in-the-browser)) |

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

`focus`, `show_table` and `spotlight` are display state: they are in `interaction`, change no data, and the front end draws them ([the window](interface.md#the-visual-header-focus-mode-and-drill)). A page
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

## The older HTML page

Before the browser app, the viewer was one hand-written page, `crates/view/src/page.html`. **It goes in 0.17.0**: write nothing new for it, and fix there only what would mislead a reader.

**When it is served.** `bicraft-cli view --ui html`, or `?ui=html` in the address, also on a server. A build without the browser app serves it and says so (`Ui` in `view_cmd.rs`). In a browser
that cannot run the app, `boot.js` links to it.

**How it draws.** With its own JavaScript, from the same snapshot, and with the same `view.interact` actions as the app. A browser cannot do some things, so the engine or the server does them:

- `mark_texts` (`crates/render/src/data.rs`) writes the order of the texts (`data.columns[].order`, `slicer.missing`), the digits of long whole numbers (`data.wholes`), and spells the selected
  values as the rows do, because the page finds them by equality. `model.date_names` gives the names of days and months.
- BIcraft's visuals, the maps and the Gantt chart come as pictures: `add_drawings` (`crates/engine/src/view_drawings.rs`) puts in each visual a `drawing`, with its image and its hit map
  (`Hit::to_json`, `plots_json`). Test: `the_viewer_gets_a_drawing_and_hits_for_each_bicraft_visual`. `view` makes them once somebody opens this page (`ViewHandle::shows_html`), none for the app. Test: `the_pictures_of_the_html_page_wait_for_who_opens_it`. On a server the page asks for them (`/api/state?drawn=1`, which the app does not send), and each view is served its own pictures alone. Test: `a_workspaces_html_page_has_the_pictures_of_its_maps`.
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
