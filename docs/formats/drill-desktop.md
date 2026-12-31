# Drill, drillthrough, report-page tooltips and View as, seen in Desktop (G51, G50)

Sources: black-box observation of Power BI Desktop 2.160.1151.0 (Microsoft Store edition, French
UI), 2026-12-01, on a synthetic model and report built by `bicraft-cli run`. Desktop was driven
through its report view (WebView2 DevTools protocol: input events, the page's DOM text and ARIA
attributes) and, for the View as dialog, by keyboard input to the dialog; nothing else of Desktop
was read. No Desktop text is recorded here beyond the values shown.

## The file

One table `Sales(Category, Product, Amount)` from an M `#table` (Garden: Hose 30, Rake 21, Seeds
4; Toys: Ball 5, Kite 7; Wheels: Bike 100 + 50.5, Car 1000), the measure `Total =
SUM(Sales[Amount])`, the hierarchy `Products` (Category > Product), the role `ToysOnly`
(`Sales[Category] = "Toys"`). Pages: `Main` (a clustered column chart with the whole hierarchy on
the axis and `[Total]`, its tooltip page set to `Tip`; a card of `[Total]`), `ByProduct` and
`ByCategory` (drillthrough pages on `Sales[Product]` and `Sales[Category]`, "Keep all filters"
off, a Back button, a card), `Tip` (a tooltip page with a card). The same model and steps are the
engine test `drill_drillthrough_tooltip_and_view_as_agree_with_desktop`
(`crates/engine/tests/report/interact_drill_tests.rs`).

## What Desktop showed

| Step | Desktop 2.160.1151.0 | BIcraft |
|---|---|---|
| Open | Columns Garden 55, Toys 12, Wheels 1150.5 (axis sorted by category); title "Total by Category"; card 1.22K | same |
| Right click on a column at the top level | Drill down, Show next level, Expand to next level; Drill through offers `ByCategory` only | same (`interaction.drillthrough`) |
| Drill through on Wheels to `ByCategory` | the page opens, card 1.15K; Back (Ctrl+click) returns to `Main` | same |
| Drill down on Wheels | Bike 150.5, Car 1000, axis labels `Bike`, `Car`; title "Total by Category and Product"; the card keeps 1.22K | same since the fix below (the card showed 1150.5) |
| Right click at the Product level | Drill up only (no drill down, next level or expand); Drill through offers `ByCategory` and `ByProduct` | same |
| Drill through on Car to `ByProduct`, then Back | card 1.00K; back on `Main` the chart is still drilled into Wheels | same |
| Drill up, then Show next level | seven products sorted by name (Ball … Seeds), no filter; title "Total by Product" | same |
| Drill up, then Expand to next level | seven columns labelled `Garden Hose` … `Wheels Car` (category, a space, product), sorted by category then product; title "Total by Category and Product" | same |
| Hover on Toys | the `Tip` page drawn over the chart, its card 12.00 | same (`tooltip`) |
| Modeling › View as › `ToysOnly` | a banner naming the role; the chart shows Toys 12 only, the card 12.00; back to None restores 1.22K | same (`view_as`) |

Titles are Desktop's French phrasing ("Total par Category et Product"); the table gives BIcraft's
English.

## "Drilling filters other visuals" and a visual without its own setting

The report BIcraft wrote has `settings.defaultDrillFilterOtherVisuals: true` in `report.json`
(the report option "Drilling filters other visuals", which Desktop writes on in new reports) and
the chart has no `drillFilterOtherVisuals`. Desktop did not filter the card when the chart was
drilled (1.22K). The same file with `drillFilterOtherVisuals: true` on the chart
(`visual.drill_filter apply_to: "page"`, "Apply drill down filters to: Entire page") filtered it:
the card showed 1.15K after the drill down on Wheels. So Desktop reads the visual's own
property, absent meaning off, and not the report's setting, which presumably only seeds the
property of visuals created in Desktop (not observed). BIcraft read an absent property as the
report's setting and filtered the card; since 2026-12-01 it reads it as off (`interact_drill.rs`,
`apply_all`; tests `drill_drillthrough_tooltip_and_view_as_agree_with_desktop` and
`drilling_filters_other_visuals_only_when_turned_on`). `visual.drill_filter apply_to: "default"`
still removes the property, which now keeps the drill to the visual.

## View as

The View as dialog lists None, Other user and the model's roles as check boxes; it is not part of
the report view's page (it is a separate window), so it was driven with the keyboard (Tab, Space,
Enter). Reopened, it shows None checked again.

## Drill mode, header icons, matrix expansion and the saved drill state (2.161.851.0)

Sources: black-box observation of Power BI Desktop **2.161.851.0** (Microsoft Store edition,
French UI; the Store had updated it from 2.161.732.0), 2026-12-17, on a synthetic report built by
`bicraft-cli run`. Desktop was driven through its report view's DevTools protocol (input events,
the page's DOM text, accessible names, `aria-disabled` and `data-testid` attributes) and its
report view's Save button; the saved PBIX's PBIR was read back. The recorded values are the
corpus `crates/engine/tests/desktop/drill_g51.json`, played by the engine tests
`crates/engine/tests/report/interact_drill_desktop_tests.rs`; the recording is repeatable with the
interaction oracle ([interaction-oracle.md](../dev/interaction-oracle.md#drill)).

**The file.** `Sales(Year, Quarter, Month, Category, Product, Amount)` from an M `#table` (ten
rows, 2024 and 2025, total 1,420.5), `Total = SUM(Sales[Amount])`, hierarchies `Calendar` (Year >
Quarter > Month) and `Products` (Category > Product). Page `Main`: a clustered column chart on
`Calendar` (`d_col`), a matrix with `Products` on Rows and Year > Quarter on Columns, +/- icons on
(`d_mat`), a table of Category and Total, a card. Page `Source`: a column chart on `Products`
with a visual filter Year = 2025 and a page filter Quarter in Q1–Q3, a card. Drillthrough pages
`KeepOn` and `KeepOff` on `Sales[Category]` ("Keep all filters" on and off), each with a card and
a table of Year, Quarter, Total. Neither chart has `drillFilterOtherVisuals`.

### The header icons

The visual header shows four drill icons while the pointer is over the visual: drill up, drill
mode (a toggle), go to the next level, expand all down one level; a matrix with hierarchies on
Rows and Columns shows a "Drill on" choice (Rows, Columns) before them. Which are enabled:

| State of the chart | Up | Next level | Expand all |
|---|---|---|---|
| Top level (Year) | no | yes | yes |
| Drilled into 2024 (Quarters, 2024 shown as the outer axis label) | yes | yes | yes |
| Lowest level (Month) | yes | no | no |
| After *next level* from Year (Quarters of both years) | yes | yes | **no** |
| Expanded (Year and Quarter) | yes | **no** | yes |
| Drilled into 2024, *next level*, then *up* (Quarters of 2024, no outer label) | yes | yes | yes |

So *Show next level* is offered only when no level is expanded, and *Expand all down one level*
only when every level above the shown ones was drilled into (a level *next level* skipped
disables it). BIcraft offered both whenever a lower level existed; since 2026-12-17 the snapshot's
`drill.can_next` and `drill.can_expand` follow this table, the header icons and the menu entries
of both shells use them, and `drill_next` / `drill_expand` are refused where Desktop greys them.

### Drill mode

With drill mode on, a click on the 2024 column drilled into it (Q1 12, Q2 100, Q3 1000, Q4 30,
title "Total by Year and Quarter", 2024 as the outer label), a click on Q2 drilled into it
(month 4: 100). **At the lowest level a click did nothing**: the column was not selected and the
table and card kept their totals. With drill mode off the same click selected the column and
filtered the table and the card (100). The other visuals never followed a drill (the chart has no
`drillFilterOtherVisuals`). BIcraft selected the point at the lowest level; since 2026-12-17 a
click in drill mode never selects (`view.interact select` answers `drilled: false`).

### Next level after a drill, and drill up

Drilled into 2024, *next level* showed the months of 2024 only (1, 2, 4, 8, 11), titled by Month
alone: the drill filter stays, the drilled level is no longer shown. (Desktop's title names every
level shown, "Total by Year, Quarter and Month" at the lowest level of an expanded chart; BIcraft's
auto title names two categories at most, "Total by Year and Quarter".) *Drill up* then showed the
quarters of 2024 titled by Quarter alone; a second *drill up* showed both years. BIcraft kept
showing the level drilled into (title "Year and Month", Year grouped); since 2026-12-17 the drill
state keeps the levels *next level* hid (`hidden`, also in the snapshot's `drill`). Drill up from
an expanded chart removes the last level shown (Year, Quarter, Month → Year, Quarter → Year), as
BIcraft did.

### A matrix's +/- and expansion

The +/- icon on a row header (Garden) showed Hose, Rake, Seeds under it, the Garden row keeping
its total; on a column header (2024) the quarters of 2024 and a 2024 total column. The row header
menu's *Expand > Entire level* expanded every category; the − of Toys then collapsed it alone;
*Collapse > All* collapsed the rows only (the columns' 2024 stayed expanded): **each axis keeps
its own state**. BIcraft held one reader drill per visual, so acting on the columns put the rows
back to the file's state and the other way round; since 2026-12-17 the reader keeps one drill state
per drill role (a bookmark still captures one axis, the one in drill mode or the first). The header's *expand
all* on Rows expanded everything (up enabled, next level and expand disabled); *drill up* collapsed
it. In drill mode a click on the Toys row header drilled into Toys: **the Toys row stays, expanded,
over Ball and Kite** (total 15). BIcraft showed Ball and Kite without their parent row; since
2026-12-17 a matrix keeps the level drilled into shown as expanded parent rows, as charts keep
their outer labels. *Next level* on Rows showed the seven products sorted by name.

### What Desktop saves

Saving after each state wrote, in the visual's PBIR:

| State | Projections `active` | `howCreated: "Drill"` filters | `expansionStates` |
|---|---|---|---|
| Chart drilled into 2024 | Year, Quarter true; Month false | Year = `2024L` | — |
| Chart drilled, next level, up | Year false, Quarter true, Month false | Year = `2024L` | — |
| Chart expanded one level | Year, Quarter true; Month false | none | — |
| Matrix +/- on Garden and 2024 | Rows and Columns: both levels true | none | per role: the levels with `queryRefs`, `isCollapsed: true`, `isPinned`; `identityKeys` (the level's column) on the first level; `root.children`: the member, `isToggled: true` |
| Matrix entire level, then − on Toys | both true | none | Category without `isCollapsed`; Toys toggled |
| Matrix Collapse > All (Rows) | Rows: Category true, Product **false** | none | both levels collapsed, `root: {}` |
| Matrix drilled into Toys | Rows: both true | Category = `'Toys'` | Category not collapsed, Product collapsed, `root: {}` |
| Matrix next level (Rows) | Rows: Category false, Product true | none | the previous entry kept |

The drill filters name the level by `HierarchyLevel` in `field` and by its column in the filter's
`Where`; BIcraft read only a drill filter whose `field` is a column, so a file Desktop saved
drilled showed undrilled; since 2026-12-17 it reads the level from the condition's column. Drill
mode is not saved. Desktop also adds an empty filter card for each field of a
visual it saves (not drill state). BIcraft's `view.keep_drill` writes these shapes since
2026-12-17 (it wrote the matrix's drilled level inactive, no `identityKeys`, `root.children: []`
for an empty root, and left the levels under the top one active after Collapse > All); reading
any of them back shows what Desktop showed (`desktops_saved_drill_reads_back`). The expansion of
Collapse > All lists only the top level in BIcraft (Desktop keeps both, collapsed); the matrix
shows the same.

### Keep all filters

Drill through on Wheels from `Source` (visual filter Year = 2025, page filter Quarter in Q1–Q3):
to `KeepOn` (no `acceptsFilterContext`) the card showed 50.50 and the table 2025 Q2 50.50, so the
source visual's own filter and its page's filter are carried; to `KeepOff` (`acceptsFilterContext:
"None"`) the card showed 1.35K, the table four rows (2024 Q2, Q3; 2025 Q2, Q4). BIcraft agrees.
Saved on `KeepOn`, the page holds its drillthrough filter with the value (`howCreated:
"Drillthrough"`, Category = `'Wheels'`) and `pages.json` names it active; the carried filters are
not saved. BIcraft writes a drillthrough page's value only on request (`view.keep_drill` writes the
drill state; the drillthrough value stays in the view).

### New visuals and "Drilling filters other visuals"

Visuals added from the Visualizations pane of a report whose `report.json` holds
`settings.defaultDrillFilterOtherVisuals: true` (the setting on) were saved with
`drillFilterOtherVisuals: true`, for every type added: clustered column, line, pie, card (the new
card), slicer, table, matrix. With the setting off (in the file; Desktop then omits it from
`report.json` when saving), a new column chart was saved without it. Visuals that existed before
kept their own property. So the report setting seeds the property of visuals created afterwards,
and drilling a visual is read from its own property alone (above). Since 2026-12-17 `visual.add`
and `report.apply` write `drillFilterOtherVisuals: true` on the visuals they create while the
setting is on, as Desktop does (BIcraft's `report.new` turns it on, like Desktop's new reports).

## Not observed

Cross-report and summarized drillthrough fields; drill on a visual with a legend; *Collapse >
Entire level*'s active flags; a matrix with three or more levels on one axis (which levels carry
`identityKeys`); buttons, text boxes and shapes added with the setting on.
