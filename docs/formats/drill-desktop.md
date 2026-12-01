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

## Not observed

The drill mode button (a click then drills), the visual header's drill icons, a matrix's +/-
and expansion, a drill state saved by Desktop, cross-report and summarized drillthrough fields,
"Keep all filters" on, and whether a visual created in Desktop gets `drillFilterOtherVisuals`
from the report's setting (BIcraft's `visual.add` writes none, so its visuals keep the drill to
themselves until `visual.drill_filter` says otherwise).
