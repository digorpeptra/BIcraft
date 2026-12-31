# Built-in report templates

BIcraft ships 19 report templates and a report to take ideas from ([Inspiration](../templates.md#inspiration)), each in English and French: a model with synthetic data for a
fictional organisation, its measures, a theme and a finished report. File › New shows them as a
gallery; `template.new` creates one from the CLI, MCP or a batch (gap G153).

| Id | Category | English name |
|---|---|---|
| [`coffee`](../templates.md#coffee) | Showcase | From the farm to the cup |
| [`city-air`](../templates.md#city-air) | Showcase | City air |
| [`marathon`](../templates.md#marathon) | Showcase | Marathon |
| [`museum`](../templates.md#museum) | Showcase | A museum’s season |
| [`annual-letter`](../templates.md#annual-letter) | Showcase | Letter to shareholders |
| [`retail`](../templates.md#retail) | Sales and marketing | Retail executive |
| [`sales-pipeline`](../templates.md#sales-pipeline) | Sales and marketing | Sales pipeline |
| [`marketing-campaigns`](../templates.md#marketing-campaigns) | Sales and marketing | Marketing campaigns |
| [`finance-pnl`](../templates.md#finance-pnl) | Finance | Finance P&L |
| [`cash-flow`](../templates.md#cash-flow) | Finance | Cash and receivables |
| [`saas-metrics`](../templates.md#saas-metrics) | Finance | SaaS metrics |
| [`supply-chain`](../templates.md#supply-chain) | Operations | Supply chain |
| [`plant`](../templates.md#plant) | Operations | Plant performance |
| [`energy`](../templates.md#energy) | Operations | Energy and utilities |
| [`project-portfolio`](../templates.md#project-portfolio) | Operations | Project portfolio |
| [`support`](../templates.md#support) | Operations | Customer support |
| [`people-analytics`](../templates.md#people-analytics) | People | People analytics |
| [`care`](../templates.md#care) | Public and non-profit | Hospital operations (with phone layouts) |
| [`charity`](../templates.md#charity) | Public and non-profit | Donations and grants |
| [`inspiration`](../templates.md#inspiration) | Ideas | Inspiration (every visual in its variants) |

`template.list {lang}` gives the current names, descriptions, categories and page names.

## Gallery

Every page is in [the gallery](../templates.md#gallery), drawn by BIcraft's own renderer (`bicraft-render`) at the
template's `as_of` date, with its synthetic data; `cargo xtask templates gallery` draws them again into
`docs/images/templates/`. The data is moved to the last complete month as [Dates](#dates) explains.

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

The `bicraft-templates` crate (layer 0) embeds the folder: its `build.rs` deflates each file on
its own into two blobs, the gallery's (metadata and thumbnails, read with no file open) and the
batches' (read when one is created). They add 2,870,890 bytes to each binary that includes them
(measured 2026-12-23: 2,424,194 for the batches and images, 446,696 for the metadata and
thumbnails, from 14.5 MB of files; 2,502,229 on 2026-12-03, with thirteen templates and English
thumbnails only). The browser app gets the metadata and thumbnails from its server when File › New
shows them.

## The showcase

Five reports (G1405, 2026-12-31) in which BIcraft's own visuals lead: each has one story over three pages, an identity of its own, and a
phone layout of every page in the same batch (`visual.mobile`, `visual.mobile_format`), so no `variant`. Their files are their source.

- **Titles are measures**, so they stay true under a slicer; a click on a mark filters the visuals, not the texts, as in Power BI.
- **Fonts.** Segoe UI, drawn with the bundled Selawik. Museum and Letter to shareholders ask for Georgia for titles; BIcraft ships no serif, so its
  app draws those in Selawik, and the gallery's pictures with the serif of the machine that made them. Both were looked at (G1407).
- **Percentages** in Bullet and Spec labels come from a dynamic format string, since these visuals do not write a fixed one (G1406).
- **Dates.** City air is written to the end of the year and cut; Marathon moves by weeks, so its Sunday stays one; Letter to shareholders is a closed
  year and does not move, so that every page gives the same sales. A test holds the totals of the pages together.

## Opened in Power BI Desktop

Power BI Desktop 2.161.851.0 (Store edition, French UI), 2026-12-22: a PBIX of each of the
13 templates in English and French, and Care's phone layout, opened with no message and no visual
in error; the files Desktop saved kept everything but one property. Desktop dropped `legend.show`
from Energy's bullet chart, a BIcraft visual that does not declare it: nothing changes on the
page. Dates and numbers follow Desktop's own display language, as in any report.

Fixed after that check: the small trend lines and share bars of Charity, Energy, People analytics,
SaaS metrics and Supply chain were 20 to 44 px high, a size at which Desktop shows a grey chart
icon instead of the data ([render.md](render.md#the-smallest-chart-desktop-draws)). They are now 54 px
or more; the engine test `every_template_chart_is_large_enough_for_desktop_to_draw` keeps
every template's charts above the limit.

The showcase (2026-12-31), Inspiration (2026-12-31), Cash and receivables, and the pages as they are since 2026-12-23 without the Fluent 2 base theme
([The look](#the-look)), have not been opened in Desktop yet.

## Creating one

`template.new {id, lang?, name?, variant?, as_of?}` replaces the session's model and report with
the template, as one all-or-nothing step: a step that fails leaves the session as it was. The
result is a new, unsaved document with nothing to undo, as after `model.new`; `name` renames the
model. A template's batch never reads or writes a file: steps whose command starts with `file.`,
`project.` or `template.`, and `theme.export` and `theme.import`, are refused.

In the app, picking a card opens the template in a new tab of its own, with no file until Save As; the
open report keeps its tab, and a template picked twice is two reports. In the browser, picking one runs
`template.new` on the open document, after asking when it has unsaved changes. The cards are reached with Tab, the arrow keys move between them,
and Enter or Space picks one.

## Dates

A template's data stops at its `as_of` date. So that a new report shows recent data,
`template.new` moves every date of the typed-in data forward until it ends in the last complete
month before today. "Today" is the `as_of` parameter, else the session's date
(`view.set_as_of`), else the clock. The data never moves backward. `meta.json`'s `dates` says in
which steps it moves, so that what the pages compare stays comparable:

| `dates` | Moves by | For | Templates |
|---|---|---|---|
| absent | whole months | the last twelve months, a schedule, a pipeline | SaaS metrics, Sales pipeline, People analytics, Project portfolio, Marketing campaigns |
| `"weeks"` | whole weeks, up to six days short of the month's end | the last weeks: a Monday stays a Monday, a plant that stops at the weekend still does | Hospital operations, Plant performance, Customer support, Supply chain, Cash and receivables |
| `{"until", "cut", "months"}` | whole years, then the rows of the tables in `cut` after the last complete month are left out | a year to date: January stays January, with its season, its budget and the same months of the year before | Retail executive, Finance P&L, Energy and utilities, Donations and grants |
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

Until 2026-12-23 every template moved by whole months. A Retail report created in January 2027 would
have compared twelve months of sales with eleven and shown +17.5 % of growth instead of +5.5 %; one
created in February, a year to date of one point; and Hospital operations put its Monday peak
on a Saturday.

## Your own data

A table with no row, or a selection that leaves none, gives no verdict: figures become "–", sentences
"No data for this selection", and a rise or a fall is written only when there is a period before to compare with
(G534). The same holds in French.

Every table has a description, shown with its name in the Data pane: what a row is, and whether to
replace it, to set it, or to keep it.

1. Replace the rows of the tables that hold facts (`Sales`, `Ticket`, `Actuals`…) and the lists
   they point to (`Store`, `Agent`, `Account`…), keeping the column names and types: change the
   table's source in the Power Query editor, or type over a small table with Enter data. The
   measures and the pages follow the names.
2. Keep the keys and codes a description names (`REV` for revenue, 1 for sales in store): the
   measures read them.
3. Rebuild `Date` when your dates go past it: it must hold every day of the data.
4. Set your own targets in the hidden `Targets` or `Settings` table, and the date the data
   describes in `Snapshot`, where the template has one.
5. A colour given to a value by name (a channel, a store format, a shift) returns to the theme's
   order when the value is renamed: set it again in the Format pane.

## The look

The templates' report names no base theme (`report.new {base_theme: "none"}`): they carry a whole
theme of their own, drawn over Desktop's earlier plain look. Under the Fluent 2 base theme a new
report has since 2026-12-13, Desktop puts a 40 px band with Sort and Filter buttons over each table,
smooths the lines, and frames and fills the page navigator's buttons
([render.md](render.md#the-fluent-2-look)): the last rows of three tables fell below
their edge, and two navigators had a tab nobody could read.

## Refreshing the templates

Inspiration is written from `examples/inspiration.json` ([inspiration.md](inspiration.md#change-it)). Any other
template's files are its source: change `en.json`, `fr.json` and `meta.json` in its folder, both
languages together, then run steps 3 and 4 below. The first thirteen were made outside the
repository by a design step that drives BIcraft's CLI and writes each template's command batches
(`<Key>.commands.json`, then `<Key>.post.json`; French keys end in `-fr`, phone layouts in
`-phone`). They have changed here since (2026-12-23), so importing an older batch would undo those
changes. To bring in a new batch:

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
