# BIcraft's table pack: card, list slicer and matrix

Sources: our own format, over the public documentation of the custom visual API on Microsoft Learn (each
page named where it is used) and the MIT `powerbi-visuals-api` 5.3.0 types and capabilities schema.
G274, second step, 2026-12-23.

Power BI's built-in card, slicers and matrix cannot be read from the right
([G274](../gaps-open.md#g274-bicrafts-visuals-read-from-right-to-left-2026-12-23)). These are BIcraft's own, for
the readers of Arabic, Hebrew, Persian and Urdu, and for any reader who prefers them. Each has the
Style card's reading direction ([community-visuals.md](../dev/community-visuals.md#reading-direction)): Left to
right by default, Right to left, or Follow the language.

They are built as the chart pack is ([chart-pack.md](chart-pack.md)) and registered with it
(`crate::chart_pack::VISUALS`); their sources are in `crates/engine/src/table_pack/`: each layout
(`<kind>.ts`) with its `IVisual` class (`<kind>_visual.ts`), what they share (`parts.ts`, `host.ts`), their
texts in the seven languages of the visuals' one catalogue
([community-visuals.md](../dev/community-visuals.md#languages)). The renderer's twins are `crates/render/src/chart_pack/<kind>.rs` and
`table.rs`.

| | Card | List slicer | Matrix |
|---|---| --- | --- |
| display name | BIcraft Card | BIcraft List slicer | BIcraft Matrix |
| guid (visual type) | `bicraftCard6B1E9D3A7C5F2084E1D6A9B3C7F` | `bicraftListSlicer3D8C1F6A9E2B7054C6A1F8E3` | `bicraftMatrix7F2A5C9D1E8B4036A7D2C5E9` |
| name (`visual.add`, `bicraft-cli visual export`) | `bicraftCard` | `bicraftListSlicer` | `bicraftMatrix` |
| version | 2.0.0.0 (plain by default, Bold, G1212, 2026-12-30); before it 1.0.5.0 (only the shared code it bundles, 2026-12-28) | 2.0.0.0 (the same); before it 1.0.5.0 (the same) | 2.0.0.0 (the same); before it 1.0.6.0 (only the shared code it bundles; 1.0.5.0, the fields its roles take, the name over a lone measure, 2026-12-28) |
| data roles | `category` (Grouping), `values` (Measure, required, up to 12 fields), `previous` (Measure, one field), `tooltips` (Measure, up to 10) | `field` (Grouping, required, one field) | `Rows`, `Columns` (Grouping, up to 8 fields each), `Values` (Measure, required, up to 32) |
| data view | categorical: `category` (top 30,000; 1,000 before 1.0.3.0), `values`, `previous`, `tooltips` | categorical: `field` (top 30,000) | matrix: `Rows` (top 30,000), `Columns` (top 1,000), `Values` |
| format objects | `layout`: `columns`, `align`; `heading`: `show`, `text`, font, `color`; `cardTitle`: font, `color`; `labels` (Value: the text card with units and decimals); `categoryLabels` (Labels): `show`, `position`, font, `color`; `style` | `selection`: `strictSingleSelect`, `singleSelect`, `selectAllCheckboxEnabled`; `items`: `mode` (`list`, `buttons`), `columns`, `chosen`, font, `color`; `search`: `show`; `heading`; `style`; `general.filter`, not shown | `columnHeaders`: font, `color`, `background`; `rowHeaders`: font, `color`; `labels` (Values: the text card); `subTotals`: `rowSubtotals`, `columnSubtotals`, `label`, `background`; `widths`: `rowHead`, `column`; `grid`: `gridlineShow`, `gridlineColor`, `gridlineThickness`, `gridlineStyle`, `axisColor`, `bands`, `rowPadding`; `heading`; `style`; `subtotalLevels` and `general.formatString`, not shown |

## What the three share

- **One input, two drawers**, as for the pack: the same `{rows, names, formats, options, text, lang, locale,
  theme}` laid out alike in TypeScript and in Rust, with three keys more: `categoryName`, and `first` and
  `firstAcross`, the first item in view.
- **Scrolling.** A layout draws from the first item the reader scrolled to, by whole items, and only what fits,
  so a visual of 30,000 rows draws as fast as one of 30. It returns its scroll bars (`scroll`: what the items are,
  the first, how many fit, how many there are, the bar's place and its thumb). In Power BI the wheel, the bar
  (dragged, clicked beside its thumb, by keyboard), Page Up, Page Down, Home, End and an arrow past the last item
  in view scroll; in BIcraft's app its own scroll bar is laid over the drawn one
  (`crates/ui/src/visual_scroll.rs`). From right to left the bar is at the left.
- **The keyboard's place** is a value, not a position: it stays on the same item when the visual is drawn again or
  scrolled.
- **Filtered, not highlighted**: they do not declare `supportsHighlight`, so a selection in another visual filters
  them, as it does a table.
- **Hostile data views** (no field, nulls, texts of thousands of letters, lists that are not lists, sizes of
  zero or that are no number) draw something sensible and never throw: a test runs them all.
- A name is shortened with an ellipsis when its place is too narrow, and its tooltip has it whole. Widths are
  estimated, as in the pack.

## Format options (G151)

Since 1.0.2.0 (2026-12-23), over those of the first table; unset, each visual draws as before (no earlier
golden case moved).

| Visual | Object | Properties |
|---|---|---|
| all | `heading`, and each text's own (`cardTitle`, `categoryLabels`, `items`, `columnHeaders`, `rowHeaders`) | `bold`, `italic`, `underline` |
| Card | `cards` | `background`; `valueColor`: the colour of the value, or a measure's, card by card with a category, once without; `accentShow`, `accentColor`: a 4 px bar at the start side of each card; `spacing` between cards (0 to 40 px, default 8); `padding` inside them (0 to 60 px, default 8) |
| Card | `ranking` | `show`, `first` (`highest`, `lowest`), `wonColor`, `lostColor`: [Ranking](#ranking) |
| Card | `outline` | `show`, `color`, `width` (0.5 to 10 px): each card's border |
| List slicer | `items` | `chosenText`; `background`, `borderColor` (the buttons' when not chosen); `spacing` (default 6 between buttons, 0 in a list); `rowPadding` (default 16 for buttons, 14 in a list) |
| Matrix | `labels` | `background` of the values; `onRows`: [values on rows](#matrix); `align`: `auto` (at the end), `start`, `center`, `end` |
| Matrix | `columnHeaders` | `align`: `auto` (a member over several columns in their middle, the others at the end), `start`, `center`, `end` |
| Matrix | `rowHeaders` | `background`; `indent` of each level (0 to 60 px, default 14) |
| Matrix | `widths` | `fill` (since G1214); `byValue`: a width for the columns of each value, `Sales = 120; Margin = 80` |
| Matrix | `bars` | `show`, `value`, `color`, `negative` (since G1214) |
| Matrix | `rowLine` | `show`, `color` (since G1214) |
| Matrix | `subTotals` | `color`: the text of the grand total and of the totals' columns |
| Matrix | `grid` | `bandColor` of the shaded rows; `verticalShow`: lines between the columns, drawn as the gridlines are |

A shaded row is one from edge to edge, unless the row headers have a background of their own. Left: colours
from a measure on a value of the three (Microsoft Learn's conditional formatting page says table and matrix
visuals do not support it), a total's own font.

Bold, since 2.0.0.0 (each only where its own option is unset): the card's name on a band of the palette's first
colour, or without a name an accent bar beside it, figures up to 44 px (84 alone); the matrix's
header row in that colour, 15 px values and a 3 px line over the total; the list slicer's boxes 20 px with a
thick tick, the rows chosen in a band of that colour. Under every preset the cards without a card behind them are parted by a
light line.

## Card

- **One value** fills the visual with its label under it. **Several fields** without a category: a card each.
  **With a category**: a card per value, named after it, its fields side by side (then below one another).
- The cards take the grid that gives them the most room while each keeps its name, a 16 px value and its label;
  when none does, they are 160 px wide or more and scroll by rows. `layout.columns` fixes the cards of a row.
- All values have one size, the largest that the cards' height and the longest value allow, unless the Value card
  sets it. Labels give way first when a card is too low.
- `layout.align` (start, center, end) follows the reading direction: start is the right side from right to left.
  By default a lone card or the cards of several fields are centred, those of a category start at the start.
- A click selects the card's category value; Ctrl adds. A card without a category selects nothing.
- A value without a number is written as it is, a blank as `(Blank)` in the reader's language.

### Ranking

`ranking.show` (G1217, 2026-12-30; Ranking, Classement; layout key `rankShow`), off by default: the cards of a category become the
rows of a ranking by the first field of Values, the highest first (`ranking.first`: `highest`, `lowest`).

- **A row**: the rank, the name, the places won or lost, the value, the gap to the first ("in the lead" for the first). The
  columns are named over them when the labels are on and three rows keep their height.
- **The places** compare the rank with the one that the role `previous` (Previous value, a measure: last year's, the
  budget…) gives each item, among those that have one: a triangle up or down and the number of places, `=` for the same
  rank, "new" for an item without a previous value. The colours (`wonColor`, `lostColor`) are never alone.
- **Ties** share a rank, written `4=`, and the next one counts them: 4=, 4=, 6. **A blank** has no rank (`–`) and comes last.
- **Nothing to compare with** is said at the foot, on two lines at most: no field in Previous value, or one without a value. A
  ranking without a category draws the cards as before and says that it needs one.
- **Without the gap** (`ranking.gap`, Gap to the first, on by default, since 2.7.0.0): its column is left out and its room goes to the others.
- **In a narrow visual** the gap gives way first, then the places. Rows are 26 to 52 px high and scroll when they do not fit.
- The tooltip adds the rank, the previous rank and the previous value; a click selects the item, as a card does.
- `cards.background`, `cards.spacing` (default 4 here), `outline`, the fonts of the title, the values and the labels apply. Only the first
  field of Values is ranked and drawn; the others stay in the tooltip.

**Sizes** (since 2.7.0.0, with and without a ranking): a figure is measured in the font an identity names for the values, and is written smaller, one
size for all, before it is cut, even where a size is set: a figure cut short is another figure. The labels take one smaller size, 8 px at least, before one of them is cut.

**In BIcraft's app** the List slicer, and the cards of a category, read the rows past those a page gives as the reader scrolls
(`crates/render/src/further.rs`, the layout's `window`: `{offset, all}`), with a pale line where a value has not come. A ranking ranks the rows given, and says so.

## List slicer

- **Items**: the distinct values of the field in the order the data gives, as a list of check boxes, or as buttons
  in columns (`items.mode`; as many columns as fit at 110 px, or `items.columns`). A whole number without a format
  string has no thousands separators (a year). At most 30,000 items in Power BI, the most a data view may ask for; every one in BIcraft's app.
- **Choice**, as the built-in slicer's ([interface.md](../dev/interface.md#slicers-and-the-apply-button), Interactions): a click chooses that
  item alone, or clears the choice when it was the only one; Ctrl adds or takes away;
  with `selection.singleSelect` off a plain click does. `selection.strictSingleSelect` allows one item only: radio
  buttons, no Select all, and one item stays chosen once there is one. Select all, over every value, clears the choice;
  its box is mixed when some items are chosen.
- **The filter** in Power BI is a basic filter set and cleared through the host's filter API, as Learn's
  [Visual Filters API](https://learn.microsoft.com/power-bi/developer/visuals/filter-api) describes: `applyJsonFilter` on
  `general.filter`, `null` to clear, read back from each update's `jsonFilters`, so a bookmark or a reopened
  report shows its choice. An update that brings the same data and another filter is drawn again.
- **In BIcraft** its type holds the word `slicer`, so the engine treats it as one: its choice is stored where the
  built-in one's is, filters the page and the other slicers, goes into bookmarks, and the app reads
  its items as check boxes or radio buttons.
- **Search box** (`search.show`): in Power BI a real text box laid over the drawn one, so any keyboard layout
  and input method works; the items that hold the text stay, whatever its case; Escape empties it, the down arrow goes to
  the items. It searches the items the data view holds. In BIcraft's app a click on it takes the text in its
  place, with the values that hold it in a list under it.
- **No scroll bar when everything can fit** (since G1214): the lines close up, to 6 px over the text in a list (18 px a
  line at least) and 8 px in buttons, and buttons whose columns are automatic take more columns while every name stays
  whole (56 px at least), before the items scroll. A padding or a number of columns set in the report is kept.
- Keyboard: the arrows, Home, End, Page Up and Page Down go through the items and scroll; Space or Enter
  chooses, with Ctrl adds.

## Matrix

- **Rows** stand in one column, each level 14 px further in, a member's subtotal on its own row (as the built-in
  matrix's stepped layout has it), the grand total at the foot. **Columns** stand under their members, every level shown,
  each member's total after its columns. Several values: a row of their names under the members.
- **Headers in place.** The column headers, the row names and the grand total stay while the rows scroll
  down and the columns sideways, by whole rows and whole columns.
- **Widths** are the widest text's of the first rows, 44 to 220 px, the row names at most 45 % of the visual. The Column
  widths card fixes them, one width for the row names and one for every value column; in Power BI a header's edge drags,
  and the width is saved in the report.
- **The whole width** (`widths.fill`, Fill the width, Occuper toute la largeur; on by default since G1214): the width
  the columns leave is shared among them by their own widths, the row names' column growing to 40 % at most, and rows grow
  by up to 8 px when all of them are in view. A width set (a drag, the Column widths card) or a row padding set is
  kept, and so is a matrix wider than its visual. A report that holds a version before 2.0.0.0 keeps its
  narrow columns, and its total on a grey ground: in this build the total stands under a 2 px stroke, and has a ground
  only when `subTotals.background` is set.
- **A width by value** (`widths.byValue`): `Sales = 120; Margin = 80`, pixels, by the values' names in any case. These columns keep their width; the others share what is left.
- **Values on rows** (`labels.onRows`, off by default): with several values, each member's row is followed by one row for each value, a level further in, and each column member has one column.
  The rows of the grand total stand together at the foot. It is made of the data read, before the layout (`on_rows` in `pivot.rs`, `turnValues` in `matrix_visual.ts`), so clicks, tooltips
  and keys are those of any row. No bars in the cells there: they would set side by side what is not on one scale.
- **In a low visual** where the total alone would have room, the rows come first and the total is the last of them.
- **Bars in the cells** (`bars`: `show`, `value`, `color`, `negative`; off by default, since G1214): the value named
  `value` (the first one when empty; since 2026-12-31 the Format pane lists the matrix's values, in BIcraft and in Power
  BI, where the name was typed) has a bar beside its figures, on one scale down all its columns, the totals'
  columns on their own; a bar under zero starts on the other side of the zero, in `negative` (`#D64545`), hatched in
  high contrast, and its figures keep their sign. The grand total has no bar. The scale is that of every row, in view or
  not. A name that is no value of the matrix is said under the drawing.
- **Colors and icons by rule** (`rules`: `show`, `value`, `paint`, `limit1`, `limit2`, `low`, `middle`, `high`; off by default, since 2.7.0.0): the cells of one value, chosen as for the bars, take a
  ground (`ground`), a text (`text`) in a colour, or an `icon` before the figure: a triangle down, a dot, a triangle up. With two limits they have three parts, with one two (`low` under it, `high` from it);
  without a limit the colours run along the values of the rows, and the icons cut them in three equal parts. Totals have none. A figure on a ground, and one coloured, is
  turned black or white where it would not read at 4.5:1. The rule is in the visual's own settings, so both drawers and Power BI follow it without a measure. Not with the values on rows.
- **A line for each row** (`rowLine`: `show`, `color`; off by default, since G1214): when the last field of Columns is
  a date, its columns become one small line for each row and value, under their first and last dates; the columns'
  total, asked of the engine as before, stays beside it. Each line has its own vertical scale (it shows a shape, not a
  size), its horizontal one is the time; a blank breaks it, a dot marks the last value; the tooltip gives the first and
  the last value. Without a date there, the columns stay and the line under the drawing says what is needed. The dates count in the 1,000 columns read.
- **Sorting by a header** (since 2.7.0.0). A click on a value's name sorts the rows by it, from its highest; on the name of the rows, by their first field; a second click turns the
  sort. An arrow stands beside the name. In BIcraft it is the reader's sort of the view (`view.interact` `sort`), and the report's while it is edited (`visual.set_sort`). In Power BI the package
  declares `sorting.custom` and asks the host (`applyCustomSort`, Learn's [sorting options](https://learn.microsoft.com/power-bi/developer/visuals/sort-options)); that Desktop sorts a matrix's data view so was not seen. With a single value
  under a field of Columns, no header names the value, so there is none to click.
- **Expand and collapse.** In Power BI the rows' buttons ask the host (`toggleExpandCollapse`, with
  `expandCollapse` in the capabilities, Learn's
  [Understand data view mapping](https://learn.microsoft.com/power-bi/developer/visuals/dataview-mappings#expand-and-collapse-row-headers)),
  which fetches the members and keeps the state in the report and its bookmarks; a row's context menu has the host's own
  commands. Power BI does not collapse the columns of a custom visual, so they are all open. In BIcraft the
  buttons are the built-in matrix's (`matrix_expand`, `visual.expand`), saved in `expansionStates`.
- **Totals** are asked of the host level by level (`subtotals.matrix`, Learn's
  [total and subtotal API](https://learn.microsoft.com/power-bi/developer/visuals/total-subtotal-api)) and
  evaluated by BIcraft's engine at each level (`preview_matrix.rs`), so an average's total is an average. Row totals
  off hides the grand total only: Power BI gives an expanded row its subtotal whatever the switch says. `subTotals.label` names the totals
  (Total by default, in the reader's language), in the report's own language.
- **Dynamic formats.** Each value, a subtotal's and a total's too, is written with its own format string when its
  measure has a dynamic one. In Power BI the visual declares `general.formatString` and reads it from each value's
  `objects`, as Learn's [dynamic format API](https://learn.microsoft.com/power-bi/developer/visuals/dynamic-format) describes
  for a categorical data view; that a matrix's values carry it alike was not seen in Desktop. In the layout's input a
  row's `formats` holds them, null where the column's stands.
- A click selects: a row's name its members, a column header its own, a cell both. The arrows go from cell to cell
  (past blank ones); on a row's name the arrow that goes on expands it, the other collapses it.
- At most 30,000 rows, 1,000 columns, 8 levels a side and 32 values. Rows and columns past them are counted under the
  drawing since 1.0.3.0 ([render.md](../dev/render.md#limits-of-bicrafts-own-visuals)); levels and values are not
  ([G546](../gaps-open.md#g546-limits-still-without-a-word-2026-12-24)).

## Checks

`crates/engine/tests/report/table_pack_tests.rs`: `table_pack_golden.json` from the Rust layouts, the
TypeScript against it under Node, every text inside its visual, scrolling and turning, the packaged visual run
under Node with a stand-in host, and the visual in a report. `direction_tests.rs` turns them with the others. The
drawings were looked at as PNG, from left to right and from right to left with Arabic and Hebrew texts, from the
renderer and from the TypeScript in Chromium.

**In Power BI Desktop** 2.161.851.0 (2026-12-28) the three draw, on small samples; the matrix had two faults there
([G984](../history/gaps-done.md#g984-the-matrix-in-power-bi-desktop-one-field-a-role-and-no-name-over-a-lone-measure-2026-12-28-closed-2026-12-28)).
With no field in Columns, Power BI gives the measure as the columns' only level. What else only it can settle is in
[G274](../gaps-open.md#g274-bicrafts-visuals-read-from-right-to-left-2026-12-23).
