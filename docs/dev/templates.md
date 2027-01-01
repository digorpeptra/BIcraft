# How the report templates are made

The list of the templates, their pages and how to use one: [report templates](../templates.md). What this page was before, with the measures and what was opened in Power BI Desktop:
[the history](../history/templates.md). Code: `crates/templates` (the files), `crates/engine/src/template.rs` (`template.list`, `template.new`), `crates/ui/src/template_gallery.rs` (the cards),
`xtask/src/templates.rs` (the tools).

## Format

Each template is a folder `crates/templates/templates/<id>/`:

- `en.json`, `fr.json`: the template as BIcraft engine commands, one `{"command", "params"}`
  object per line, run in order. The model is typed in (`model.new`, `table.enter_data`,
  measures, relationships, a hidden targets table, translations), then the theme
  (`theme.set`), then the report (`report.new`, `report.apply`, `page.format`, `textbox.add`…).
  A later step names a visual an earlier `*.add` step created as `@step:N` (N is that step's
  index, from 0), because those commands draw a new random name at each run.
- `<lang>-<variant>.json`: another layout of the same report, the whole batch again (Care's
  `en-phone.json` and `fr-phone.json` add its phone layouts).
- `*.svg`: the page backgrounds and icons the batches name by file name; `template.new` embeds
  them as data.
- `meta.json`: `id`, `category`, `as_of` (the last date the pages show, as written), `dates` and
  `quarters` (how the data moves, see [Dates](#dates)), `name`, `description` and `pages` in each
  language, `thumbnail`, `variants`.
- `thumb.png`, `thumb-fr.png`: the first page in English and in French at a quarter of its size, by
  BIcraft's own renderer.
- `SOURCE.txt`: how the folder was made.

The `bicraft-templates` crate (layer 0) embeds the folder: its `build.rs` deflates each file on its own into two blobs, the gallery's (metadata and thumbnails, read with no file open) and the
batches' (read when one is created). The browser app gets the first from its server when it shows the cards.

## Creating one

`template.new {id, lang?, name?, variant?, as_of?}` replaces the session's model and report with
the template, as one all-or-nothing step: a step that fails leaves the session as it was. The
result is a new, unsaved document with nothing to undo, as after `model.new`; `name` renames the
model. A template's batch never reads or writes a file: steps whose command starts with `file.`,
`project.` or `template.`, and `theme.export` and `theme.import`, are refused.

In the desktop app a card opens the template in a new tab of its own. In the browser it runs `template.new` on the open document, after asking when it has unsaved changes.

## Dates

A template's data stops at its `as_of` date. So that a new report shows recent data,
`template.new` moves every date of the typed-in data forward until it ends in the last complete
month before today. "Today" is the `as_of` parameter, else the session's date
(`view.set_as_of`), else the clock. The data never moves backward. `meta.json`'s `dates` says in
which steps it moves, so that what the pages compare stays comparable:

| `dates` | Moves by | For | Templates |
|---|---|---|---|
| absent | whole months | the last twelve months, a schedule, a pipeline | SaaS metrics, Sales pipeline, People analytics, Project portfolio, Marketing campaigns |
| `"weeks"` | whole weeks, up to six days short of the month's end | the last weeks: a Monday stays a Monday, a plant that stops at the weekend still does | Hospital operations, Plant performance, Customer support, Supply chain, Cash and receivables, Marathon |
| `{"until", "cut", "months"}` | whole years, then the rows of the tables in `cut` after the last complete month are left out | a year to date: January stays January, with its season, its budget and the same months of the year before | Retail executive, Finance P&L, Energy and utilities, Donations and grants, City air |
| `"fixed"` | nothing: the texts name dates of their data, or the year is closed | a report of examples, a yearly letter | Inspiration, Letter to shareholders |

- With `dates: {…}` the data is written past `as_of`, to `until`, where two whole years end; the
  tables in `months` (grants still to be decided) move by whole months all the same.
- `quarters` lists text columns that name a quarter (`2026 Q2`, Marketing's lead cohorts): they
  move by whole quarters, and the report's colours that name them follow.
- By whole months, each date keeps its day of the month, clipped to the target month's length
  (31 March moved by one month is 30 April).
- A daily date table is rebuilt over the moved range, one row a day.
- Columns derived from a date are computed again in the template's language: year, quarter,
  month number and name, year-month, weekday number and name, week number, month and week
  start.
- The measures read the data's last date, so the report's periods, texts and targets follow.

By whole months, a year to date would compare twelve months with eleven, and a Monday's peak would fall on a Saturday: hence the four ways.

## What each template keeps to

- **No data gives no verdict.** With a table without rows, or a selection that leaves none, figures become "–" and sentences "No data for this selection". A rise or a fall is written only when there is
  a period before to compare with. The same in French.
- **Every table has a description** that says what a row is, and whether to replace it, set it or keep it. **Every measure has one** too, in the template's language: what it computes, or for a text of a page where it stands and what it is made from.
- **A count of one is singular** ("1 person", "1 week"; in French, none too), and an amount goes to the next unit when it needs four digits before the point (millions to billions). A name inside a sentence is cut at 32 characters, with "…".
- **No chart is too small for Desktop**, which draws a grey icon instead ([the limit](render.md#the-smallest-chart-desktop-draws)). `every_template_chart_is_large_enough_for_desktop_to_draw` checks it.

## The showcase

Five reports in which BIcraft's own visuals lead (`coffee`, `city-air`, `marathon`, `museum`, `annual-letter`): one story over three pages, an identity of its own, and a phone layout of every
page in the same batch (`visual.mobile`, `visual.mobile_format`), so no `variant`. Their files are their source.

- **Titles are measures**, so they stay true under a slicer; a click on a mark filters the visuals, not the texts, as in Power BI.
- **Fonts.** Segoe UI, drawn with the bundled Selawik. Museum and Letter to shareholders ask for Georgia for titles, drawn with the bundled Gelasio, of the same widths, where Georgia is not installed: in the app,
  in the exports and in the gallery's pictures.
- **Percentages** in Bullet and Spec labels come from a dynamic format string ([G1406](../gaps-open.md)).
- **Dates.** City air is written to the end of the year and cut; Marathon moves by weeks, so its Sunday stays one; Letter to shareholders is a closed year and does not move. A test holds the
  totals of the pages together.

## The look

The templates' report names no base theme (`report.new {base_theme: "none"}`): they carry a whole theme of their own, drawn over Desktop's earlier plain look. Under the Fluent 2 base theme of a new
report, Desktop puts a 40 px band over each table, smooths the lines, and frames the page navigator's buttons ([render.md](render.md#the-fluent-2-look)): the last rows of tables would fall below
their edge.

## Changing one

Inspiration is written from `examples/inspiration.json` ([inspiration.md](inspiration.md#change-it)). Any other template's files are its source: change `en.json`, `fr.json` and `meta.json` in its
folder, both languages together, then run steps 3 and 4 below. Do not import an older batch over them: it would undo what was changed here.

A new template comes from a design made outside the repository, which drives BIcraft's CLI and writes the batches (`<Key>.commands.json`, then `<Key>.post.json`; French keys end in `-fr`, phone
layouts in `-phone`). To bring one in:

1. `cargo xtask templates import --from DIR [--from DIR]…` copies the batches into each folder.
   It drops the steps that write files, copies the images they name and names them by file
   name, and replaces later references to visuals made by `*.add` steps with `@step:N`. It
   finds those visuals by page and position in the project the design step saved. It refreshes
   `meta.json`'s page names and variants and keeps its other fields.
2. Set each `meta.json`'s `as_of` to the data's last date, and its names and descriptions.
3. `cargo xtask templates thumbs` renders the thumbnails again, and `cargo xtask templates gallery`
   the gallery's pages.
4. `cargo xtask templates check` replays every template and layout in both languages and
   validates the model. The engine test
   `crates/engine/tests/report/templates_tests.rs` replays them too, saves each to PBIP and PBIX
   and opens them again, in `cargo xtask ci`; `templates_checks_tests.rs` beside it checks what a
   reader sees: contrast, cut texts, table rows, bars from zero, totals, reading order, and the
   dates on five days of creation.
