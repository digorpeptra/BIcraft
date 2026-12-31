# Built-in report templates

BIcraft ships 14 report templates and a report to take ideas from ([Inspiration](#inspiration)), each in English and French: a model with synthetic data for a
fictional organisation, its measures, a theme and a finished report. File › New shows them as a
gallery; `template.new` creates one from the CLI, MCP or a batch (gap G153).

| Id | Category | English name |
|---|---|---|
| [`retail`](#retail) | Sales and marketing | Retail executive |
| [`sales-pipeline`](#sales-pipeline) | Sales and marketing | Sales pipeline |
| [`marketing-campaigns`](#marketing-campaigns) | Sales and marketing | Marketing campaigns |
| [`finance-pnl`](#finance-pnl) | Finance | Finance P&L |
| [`cash-flow`](#cash-flow) | Finance | Cash and receivables |
| [`saas-metrics`](#saas-metrics) | Finance | SaaS metrics |
| [`supply-chain`](#supply-chain) | Operations | Supply chain |
| [`plant`](#plant) | Operations | Plant performance |
| [`energy`](#energy) | Operations | Energy and utilities |
| [`project-portfolio`](#project-portfolio) | Operations | Project portfolio |
| [`support`](#support) | Operations | Customer support |
| [`people-analytics`](#people-analytics) | People | People analytics |
| [`care`](#care) | Public and non-profit | Hospital operations (with phone layouts) |
| [`charity`](#charity) | Public and non-profit | Donations and grants |
| [`inspiration`](#inspiration) | Ideas | Inspiration (every visual in its variants) |

`template.list {lang}` gives the current names, descriptions, categories and page names.

## Gallery

Every page of each template in English, drawn by BIcraft's own renderer (`bicraft-render`) at
the template's `as_of` date, with its synthetic data; `cargo xtask templates gallery` draws them
again into `docs/images/templates/`. Each block ends with the command that creates the template
as a PBIP project; `"lang": "fr"` gives the French version, and the data is moved to the last
complete month as [Dates](#dates) explains.

<a id="retail"></a>

### Retail executive

Sales and marketing · `retail` · Sales, margin and tickets by month, store and channel, against last year.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/retail-1.png" alt="Retail executive template, page 1 of 2: Overview, drawn by BIcraft's renderer" width="100%"><br><sub>1. Overview</sub></td>
    <td width="50%" align="center"><img src="images/templates/retail-2.png" alt="Retail executive template, page 2 of 2: Stores, drawn by BIcraft's renderer" width="100%"><br><sub>2. Stores</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "retail", "lang": "en"}' --cmd 'file.save_as={"path": "Retail.pbip"}'
```

<a id="sales-pipeline"></a>

### Sales pipeline

Sales and marketing · `sales-pipeline` · Open pipeline by stage, coverage and attainment by rep, and the quarter's forecast.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/sales-pipeline-1.png" alt="Sales pipeline template, page 1 of 2: Pipeline, drawn by BIcraft's renderer" width="100%"><br><sub>1. Pipeline</sub></td>
    <td width="50%" align="center"><img src="images/templates/sales-pipeline-2.png" alt="Sales pipeline template, page 2 of 2: Forecast, drawn by BIcraft's renderer" width="100%"><br><sub>2. Forecast</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "sales-pipeline", "lang": "en"}' --cmd 'file.save_as={"path": "Pipeline.pbip"}'
```

<a id="marketing-campaigns"></a>

### Marketing campaigns

Sales and marketing · `marketing-campaigns` · Spend, leads, pipeline and revenue by campaign and channel, year on year.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/marketing-campaigns-1.png" alt="Marketing campaigns template, page 1 of 2: Performance, drawn by BIcraft's renderer" width="100%"><br><sub>1. Performance</sub></td>
    <td width="50%" align="center"><img src="images/templates/marketing-campaigns-2.png" alt="Marketing campaigns template, page 2 of 2: Channel mix, drawn by BIcraft's renderer" width="100%"><br><sub>2. Channel mix</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "marketing-campaigns", "lang": "en"}' --cmd 'file.save_as={"path": "Campaigns.pbip"}'
```

<a id="finance-pnl"></a>

### Finance P&L

Finance · `finance-pnl` · Profit and loss by account and department, with budget against actual to date.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/finance-pnl-1.png" alt="Finance P&amp;L template, page 1 of 2: Profit and loss, drawn by BIcraft's renderer" width="100%"><br><sub>1. Profit and loss</sub></td>
    <td width="50%" align="center"><img src="images/templates/finance-pnl-2.png" alt="Finance P&amp;L template, page 2 of 2: Budget vs actual, drawn by BIcraft's renderer" width="100%"><br><sub>2. Budget vs actual</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "finance-pnl", "lang": "en"}' --cmd 'file.save_as={"path": "Finance.pbip"}'
```

<a id="cash-flow"></a>

### Cash and receivables

Finance · `cash-flow` · Bank balance and its thirteen-week forecast, late invoices and who to call first.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/cash-flow-1.png" alt="Cash and receivables template, page 1 of 2: Cash, drawn by BIcraft's renderer" width="100%"><br><sub>1. Cash</sub></td>
    <td width="50%" align="center"><img src="images/templates/cash-flow-2.png" alt="Cash and receivables template, page 2 of 2: Receivables, drawn by BIcraft's renderer" width="100%"><br><sub>2. Receivables</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "cash-flow", "lang": "en"}' --cmd 'file.save_as={"path": "Cash.pbip"}'
```

<a id="saas-metrics"></a>

### SaaS metrics

Finance · `saas-metrics` · Recurring revenue, its movements and net retention by signup cohort.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/saas-metrics-1.png" alt="SaaS metrics template, page 1 of 2: Recurring revenue, drawn by BIcraft's renderer" width="100%"><br><sub>1. Recurring revenue</sub></td>
    <td width="50%" align="center"><img src="images/templates/saas-metrics-2.png" alt="SaaS metrics template, page 2 of 2: Cohorts, drawn by BIcraft's renderer" width="100%"><br><sub>2. Cohorts</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "saas-metrics", "lang": "en"}' --cmd 'file.save_as={"path": "SaaS.pbip"}'
```

<a id="supply-chain"></a>

### Supply chain

Operations · `supply-chain` · Weekly on time in full, stock cover and stock-outs, and supplier delays and scores.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/supply-chain-1.png" alt="Supply chain template, page 1 of 2: Operations, drawn by BIcraft's renderer" width="100%"><br><sub>1. Operations</sub></td>
    <td width="50%" align="center"><img src="images/templates/supply-chain-2.png" alt="Supply chain template, page 2 of 2: Suppliers, drawn by BIcraft's renderer" width="100%"><br><sub>2. Suppliers</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "supply-chain", "lang": "en"}' --cmd 'file.save_as={"path": "SupplyChain.pbip"}'
```

<a id="plant"></a>

### Plant performance

Operations · `plant` · Overall equipment effectiveness by line and shift, downtime causes, scrap and yield.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/plant-1.png" alt="Plant performance template, page 1 of 2: Line performance, drawn by BIcraft's renderer" width="100%"><br><sub>1. Line performance</sub></td>
    <td width="50%" align="center"><img src="images/templates/plant-2.png" alt="Plant performance template, page 2 of 2: Downtime and quality, drawn by BIcraft's renderer" width="100%"><br><sub>2. Downtime and quality</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "plant", "lang": "en"}' --cmd 'file.save_as={"path": "Plant.pbip"}'
```

<a id="energy"></a>

### Energy and utilities

Operations · `energy` · Electricity and gas use by site against forecast and weather, peaks, cost and carbon.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/energy-1.png" alt="Energy and utilities template, page 1 of 2: Consumption, drawn by BIcraft's renderer" width="100%"><br><sub>1. Consumption</sub></td>
    <td width="50%" align="center"><img src="images/templates/energy-2.png" alt="Energy and utilities template, page 2 of 2: Cost and carbon, drawn by BIcraft's renderer" width="100%"><br><sub>2. Cost and carbon</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "energy", "lang": "en"}' --cmd 'file.save_as={"path": "Energy.pbip"}'
```

<a id="project-portfolio"></a>

### Project portfolio

Operations · `project-portfolio` · Project schedule and milestones, budget against cost, performance indices and risks.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/project-portfolio-1.png" alt="Project portfolio template, page 1 of 2: Schedule, drawn by BIcraft's renderer" width="100%"><br><sub>1. Schedule</sub></td>
    <td width="50%" align="center"><img src="images/templates/project-portfolio-2.png" alt="Project portfolio template, page 2 of 2: Budget and risks, drawn by BIcraft's renderer" width="100%"><br><sub>2. Budget and risks</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "project-portfolio", "lang": "en"}' --cmd 'file.save_as={"path": "Portfolio.pbip"}'
```

<a id="support"></a>

### Customer support

Operations · `support` · Service levels by priority and channel, the open queue and each agent's workload.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/support-1.png" alt="Customer support template, page 1 of 2: Service levels, drawn by BIcraft's renderer" width="100%"><br><sub>1. Service levels</sub></td>
    <td width="50%" align="center"><img src="images/templates/support-2.png" alt="Customer support template, page 2 of 2: Queue and team, drawn by BIcraft's renderer" width="100%"><br><sub>2. Queue and team</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "support", "lang": "en"}' --cmd 'file.save_as={"path": "Support.pbip"}'
```

<a id="people-analytics"></a>

### People analytics

People · `people-analytics` · Headcount, hires and leavers by team, attrition and why people leave.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/people-analytics-1.png" alt="People analytics template, page 1 of 2: Our people, drawn by BIcraft's renderer" width="100%"><br><sub>1. Our people</sub></td>
    <td width="50%" align="center"><img src="images/templates/people-analytics-2.png" alt="People analytics template, page 2 of 2: Why people leave, drawn by BIcraft's renderer" width="100%"><br><sub>2. Why people leave</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "people-analytics", "lang": "en"}' --cmd 'file.save_as={"path": "People.pbip"}'
```

<a id="care"></a>

### Hospital operations

Public and non-profit · `care` · Emergency arrivals and waits against the four-hour standard, bed occupancy and discharges.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/care-1.png" alt="Hospital operations template, page 1 of 2: Emergency, drawn by BIcraft's renderer" width="100%"><br><sub>1. Emergency</sub></td>
    <td width="50%" align="center"><img src="images/templates/care-2.png" alt="Hospital operations template, page 2 of 2: Beds and flow, drawn by BIcraft's renderer" width="100%"><br><sub>2. Beds and flow</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "care", "lang": "en"}' --cmd 'file.save_as={"path": "Hospital.pbip"}'
```

<a id="charity"></a>

### Donations and grants

Public and non-profit · `charity` · Gifts and donors by channel, grants in the pipeline and income by fund.

<table>
  <tr>
    <td width="50%" align="center"><img src="images/templates/charity-1.png" alt="Donations and grants template, page 1 of 2: Donations, drawn by BIcraft's renderer" width="100%"><br><sub>1. Donations</sub></td>
    <td width="50%" align="center"><img src="images/templates/charity-2.png" alt="Donations and grants template, page 2 of 2: Grants and funds, drawn by BIcraft's renderer" width="100%"><br><sub>2. Grants and funds</sub></td>
  </tr>
</table>

```sh
bicraft-cli run --cmd 'template.new={"id": "charity", "lang": "en"}' --cmd 'file.save_as={"path": "Charity.pbip"}'
```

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

<a id="inspiration"></a>

### Inspiration

Ideas · `inspiration` · Every visual in its variants, by the question it answers: copy the one you like into your report.

One page for each visual, BIcraft's own and Power BI's, with three to five variants side by side, each page in a style of its own; a page in each ready [visual identity](formats/visual-identity.md); and a contents page by question.
Its pages, and how to take a variant into your report with your own fields: [inspiration.md](inspiration.md).

```sh
bicraft-cli run --cmd 'template.new={"id": "inspiration", "lang": "en"}' --cmd 'file.save_as={"path": "Inspiration.pbip"}'
```

## Opened in Power BI Desktop

Power BI Desktop 2.161.851.0 (Store edition, French UI), 2026-12-22: a PBIX of each of the
13 templates in English and French, and Care's phone layout, opened with no message and no visual
in error; the files Desktop saved kept everything but one property. Desktop dropped `legend.show`
from Energy's bullet chart, a BIcraft visual that does not declare it: nothing changes on the
page. Dates and numbers follow Desktop's own display language, as in any report.

Fixed after that check: the small trend lines and share bars of Charity, Energy, People analytics,
SaaS metrics and Supply chain were 20 to 44 px high, a size at which Desktop shows a grey chart
icon instead of the data ([render.md](render.md#the-smallest-chart-desktop-draws-2026-12-22)). They are now 54 px
or more; the engine test `every_template_chart_is_large_enough_for_desktop_to_draw` keeps
every template's charts above the limit.

Inspiration (2026-12-31), Cash and receivables, and the pages as they are since 2026-12-23 without the Fluent 2 base theme
([The look](#the-look)), have not been opened in Desktop yet.

## Creating one

`template.new {id, lang?, name?, variant?, as_of?}` replaces the session's model and report with
the template, as one all-or-nothing step: a step that fails leaves the session as it was. The
result is a new, unsaved document with nothing to undo, as after `model.new`; `name` renames the
model. A template's batch never reads or writes a file: steps whose command starts with `file.`,
`project.` or `template.`, and `theme.export` and `theme.import`, are refused.

In the app, picking a card runs `template.new` on the open document after asking when it has
unsaved changes. With no document open, the desktop opens the template in a new tab of its own,
with no file until Save As. The cards are reached with Tab, the arrow keys move between them,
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
| `"fixed"` | nothing: the examples' texts name dates of their data | a report of examples | Inspiration |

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
([render.md](render.md#fluent-2-base-theme-2026-12-14)): the last rows of three tables fell below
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
