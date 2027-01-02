# BIcraft's chart pack: organization chart, Venn, Marimekko, calendar heatmap, Sankey, Scatter+, Line / Area+

Sources: our own format. Each visual is a custom visual of BIcraft's, built as
[pbiviz.md](pbiviz.md) "Visual projects" describes (Microsoft Learn's custom visual pages and the
MIT `powerbi-visuals-api` 5.3.0 types: `IVisual`, `VisualUpdateOptions`, the categorical data
view, `FormattingModel`, `IVisualHost.persistProperties`), on BIcraft's visual runtime
([community-visuals.md](../dev/community-visuals.md) "Runtime"). The chart types come from the M12.1
[needs ledger](../history/community-visuals.md#ledger); the drawings, names and code are BIcraft's (no existing visual's code, text or
image was read or copied). ROADMAP M12.3, part B of the first pack; the Sankey diagram (ledger
row 12) was added to it on 2026-11-24 at the user's request. The Waterfall+ and Gauge / KPI+,
built the same way, have their own note ([waterfall-gauge.md](waterfall-gauge.md)).

## The visuals

| | Organization chart | Venn diagram | Marimekko | Calendar heatmap | Sankey |
|---|---|---|---|---|---|
| display name | BIcraft Org Chart | BIcraft Venn | BIcraft Marimekko | BIcraft Calendar Heatmap | BIcraft Sankey |
| guid (visual type) | `bicraftOrgChart3C8E1A6F2D4B9E7A5C1F0D2B` | `bicraftVenn9A2E4C6B8D1F3A5E7C9B0D2F` | `bicraftMarimekko5D7F9B1E3A6C8E0B2D4F6A` | `bicraftCalendarHeatmap1E3B5D7F9A2C4E6B8D0F` | `bicraftSankey7B3D5F1A9C2E4B6D8F0A1C3E` |
| version | 2.0.0.0 (plain by default, Bold, legends: [visual-look.md](visual-look.md), G1212, 2026-12-30); before it 1.4.14.0 (1.4.14.0, org chart and Sankey: a value the two columns spell in two ways is one node (G420), 2026-12-28; Venn 1.4.13.0; 1.4.13.0, how it gives way in a small place (G1016), 2026-12-28; Marimekko 1.3.21.0, calendar 1.3.19.0; 1.4.12.0, 2026-12-28, a border on the nodes, G151; 1.4.11.0, what it leaves out is said under the drawing (G462), 2026-12-24; 1.4.10.0, 2026-12-23, a tree larger than the visual is moved, small subtrees spread evenly, G109; Venn, Marimekko, calendar and Sankey: legend titles and sides, G151; 1.4.8.0, G311 seven languages, G312 marks in high contrast; each value's own dynamic format string (G345), 2026-12-23; 1.4.9.0, only the shared code it bundles (G315); wide Japanese and Chinese characters (G311), 2026-12-23; 1.4.8.0, G311 seven languages, G312 marks in high contrast, 2026-12-23; 1.4.7.0, the shared runtime's high contrast and selection, 2026-12-23; 1.4.6.0, the reading direction (G274), 2026-12-23; 1.4.5.0, only the shared helpers it bundles (G151: the Tooltips well's lines), 2026-12-03; 1.4.4.0, 2026-12-03, the connector line colour and width and the expand button's colours in the format pane, G151; 1.4.3.0, only the shared kit it bundles (G151: gridline, plot area and outline helpers), 2026-12-03; 1.4.2.0, 2026-12-02, French marks in its values and in numeric ids, "French marks" below; 1.4.1.0, 2026-12-02, only the runtime it bundles, whose tooltips write a date field in its format; 1.4.0.0 images, 2026-12-02) | 1.4.11.0 (1.4.11.0, what it leaves out is said under the drawing (G462), 2026-12-24; 1.4.10.0, the legend's title and sides (G151), 2026-12-23; 1.4.9.0, wide Japanese and Chinese characters (G311), 2026-12-23; 1.4.7.0, the shared runtime's high contrast and selection, 2026-12-23; 1.4.6.0, the reading direction (G274), 2026-12-23; 1.4.5.0, only the shared helpers it bundles (G151: the Tooltips well's lines), 2026-12-03; 1.4.4.0, 2026-12-03, the combination matrix's bar and empty dot colours in the format pane, G151; 1.4.3.0 only the shared kit it bundles (G151: gridline, plot area and outline helpers), 2026-12-03; 1.4.2.0 French marks in its counts; 1.4.1.0 as the org chart; 1.4.0.0 the combination matrix of five sets or more, 2026-12-02; 1.3.7.0 four sets, 2026-12-01) | 1.3.19.0 (1.3.19.0, what it leaves out is said under the drawing (G462), 2026-12-24; 1.3.18.0, the legend's title and sides (G151), 2026-12-23; 1.3.17.0, wide Japanese and Chinese characters (G311), 2026-12-23; 1.3.15.0, the axis titles (G151) and the shared runtime's high contrast and selection, 2026-12-23; 1.3.14.0, the reading direction (G274), 2026-12-23; 1.3.13.0, a default segment colour and segment colours from a measure (fx, G151), 2026-12-03; 1.3.12.0, the Tooltips well (G151), 2026-12-03; 1.3.11.0, 2026-12-03, the gridlines, axis line, plot area and segment outline in the format pane, G151; 1.3.10.0 only the shared kit it bundles (G151: gridline, plot area and outline helpers), 2026-12-03; 1.3.9.0 French marks in its shares and percent axes, `25 %`; 1.3.8.0 as the org chart) | 1.3.17.0 (1.3.17.0, what it leaves out is said under the drawing (G462), 2026-12-24; 1.3.16.0, the legend's title and sides (G151), 2026-12-23; 1.3.15.0, wide Japanese and Chinese characters (G311), 2026-12-23; 1.3.13.0, the legend above the days and the days' values (G151) and the shared runtime's high contrast and selection, 2026-12-23; 1.3.12.0, the reading direction (G274), 2026-12-23; 1.3.11.0, only the shared helpers it bundles (G151: the Tooltips well's lines), 2026-12-03; 1.3.10.0, 2026-12-03, the colour of the line between months in the format pane, G151; 1.3.9.0 only the shared kit it bundles (G151: gridline, plot area and outline helpers), 2026-12-03; 1.3.8.0 French marks in its legend's values; 1.3.7.0 as the org chart; 1.3.6.0 week ranges and fiscal years, 2026-12-01) | 1.4.11.0 (1.4.11.0, what it leaves out is said under the drawing (G462), 2026-12-24; 1.4.10.0, the legend's title and sides (G151), 2026-12-23; 1.4.9.0, wide Japanese and Chinese characters (G311), 2026-12-23; 1.4.7.0, the shared runtime's high contrast and selection, 2026-12-23; 1.4.6.0, the reading direction (G274), 2026-12-23; 1.4.5.0, only the shared helpers it bundles (G151: the Tooltips well's lines), 2026-12-03; 1.4.4.0, only the shared kit it bundles (G151: gridline, plot area and outline helpers), 2026-12-03; 1.4.3.0, 2026-12-02, only the shared code it bundles, whose numeric node names take French marks; 1.4.2.0, 2026-12-02, a node swatch selector of one identity and the runtime as the org chart, "The 2026-12-02 changes in Desktop"; 1.4.1.0 a colour per node, 2026-12-02; 1.4.0.0 steps, multi-level paths, 2026-12-02; 1.3.9.0 and before: each raised again on 2026-12-02 for the text cards, G119, [bicraft-visuals-format-gaps.md](bicraft-visuals-format-gaps.md) "Added on 2026-12-02"; each raised on 2026-11-25 for the runtime's text settings it bundles, G119, nothing it draws changed; the Sankey's 1.3.7.0, 2026-11-26, places its labels beside the plot, below; each raised again on 2026-11-27 for the runtime's number formatting, which reads commas right after the last decimal placeholder as scaling commas) |
| data roles (at most one field each) | `id`, `parent` (Grouping, required), `label` (Grouping), `value` (Measure), `image` (Grouping, since 1.4.0.0) | `item`, `set` (Grouping, required) | `category` (Grouping, required), `series` (Grouping), `value` (Measure, required), `tooltips` (Measure, up to 10 fields, since 1.3.12.0) | `date` (Grouping, required), `value` (Measure, required) | `source`, `destination` (Grouping, required), `weight` (Measure, required), `steps` (Grouping, up to four fields, since 1.4.0.0) |
| data view | categorical: categories `id`, `parent`, `label`, `image` (top 30,000; 1,000 before 1.4.11.0), values `value` | categorical: categories `item`, `set` (top 30,000; 5,000 before 1.4.11.0) | categorical: categories `category`, `series` (top 30,000; 3,000 before 1.3.19.0), values `value` | categorical: category `date` (top 30,000; 4,000 before 1.3.17.0), values `value` | categorical: categories `source`, `destination`, `steps` (top 30,000; 3,000 before 1.4.11.0), values `weight` |
| format objects | `nodes`: `fill`, `fontColor`, `fontSize`, `showValues`; `tree`: `levels`, `toggled`, `compact`, `leftToRight`, since 1.4.4.0 `buttonColor`, `buttonSign`; `links` (since 1.4.4.0): `color`, `width` | `sets`: `color1`–`color4` (`color4` since 1.3.6.0), `proportional`, `many` (since 1.4.0.0: enumeration `matrix`, `largest`), since 1.4.4.0 `comboColor`, `emptyDotColor`; `labels`: `show`, `fontSize` | `colors`: `series1`–`series20` (`series7` and up since 1.3.17.0); `labels`: `show`, `fontSize`; `legend`: `show`; `columns`: `sort`, `widthAxis`; since 1.3.11.0 `valueAxis`: `gridlineShow`, `gridlineColor`, `gridlineThickness`, `gridlineStyle`, `axisColor`; `plotArea`: `color`, `transparency`; `outline`: `show`, `color`, `width` | `colors`: `low`, `high`, `empty`, since 1.3.10.0 `monthEdge`; `legend`: `show`; `range`: `months`, `sundayFirst`, `weeks`, `fiscalStart` (both since 1.3.5.0) | `nodes`: `width`, `padding`; `colors` (since 1.3.4.0): `node1`–`node12`, and since 1.4.1.0 `sourceFill`, `destinationFill`, `step1Fill`–`step4Fill` (set with a row's identity as selector); `links`: `colorBy` (enumeration `source`, `destination`, `fixed`), `fill`, `opacity`; `labels`: `show`, `fontSize` |
| look (all five, since 1.1.0.0) | `style`: `preset`, `palette`, `rounded`, `gradient`, `shadow`, `animation`, `card`, `pills` (since 1.2.0.0), the layouts' options `stylePreset` … `stylePills`, and the input's `theme` (`{colors, background?}`); see [visual-look.md](visual-look.md). A colour left unset is the look's (the theme's first colours); Minimal draws what 1.0.3.0 drew | | | | |

Each package holds `src/visual.ts` (the `IVisual` class, `chart_pack/<kind>_visual.ts` in the
repository), its layout `src/<kind>.ts`, the pack's shared `src/kit.ts` (layout helpers) and
`src/base.ts` (data view in, SVG out, runtime wiring), the Spec visual's `src/spec.ts` (number and
date code) and `src/runtime/*.ts`. Capabilities also carry `privileges: []`, `tooltips`,
`supportsLandingPage`, `supportsEmptyDataView`, `supportsKeyboardFocus`; since 1.3.0.0
`supportsHighlight` for the four with a measure (not the Venn diagram): the Marimekko, calendar and
Sankey draw highlighted parts, the org chart dims nodes ([bicraft-visuals.md](bicraft-visuals.md)
"Highlights").

`bicraft_engine::chart_pack::install(session, name)` builds the package once per process and
embeds it as `visual.import_custom` does, when the report lacks it or holds an older build (a
newer one is kept). Since M12.4 the pack's visuals are in BIcraft's visual registry
(`crate::builtin_visuals`, docs/dev/community-visuals.md "Built in by default"): the Visualizations
pane lists them, and `visual.add {visual_type: <name or guid>, fields: [{role, field}]}` embeds the
package on first use and places a visual (e.g. `bicraftOrgChart`, `bicraftCalendarHeatmap`,
`bicraftSankey`).

Version 1.0.4.0 of the first four (2026-11-24) only rebuilds them with the shared `base.ts` that
now also draws `poly` primitives (the Sankey's ribbons); their drawings did not change. Version
1.1.0.0 of all five (2026-11-24) draws with BIcraft's look ([visual-look.md](visual-look.md));
the Sankey's nodes are the look's bars in its colours and its `links.colorBy` items have their
`displayNameKey`; under the Minimal preset every visual draws what 1.0.4.0 (the Sankey 1.0.0.0)
drew. Version 1.2.0.0 of all five (2026-11-24, the look's second pass) adds the card and the
value chips, the dark-background tokens and larger text, colours the org chart's branches, fills
the calendar's frame (below), and routes the Sankey's links that skip columns through waypoints
(a fix made under every preset, so the Minimal Sankey with such links differs from 1.1.0.0).
Version 1.3.3.0 of the org chart and the Marimekko (2026-11-25) adds the org chart's left-to-right
orientation (`tree.leftToRight`) and the Marimekko's series colours (`colors.series1`–`series6`);
without them they draw what 1.3.2.0 drew. Version 1.3.4.0 of the Sankey (2026-11-25; 1.3.3.0 is the
org chart's and the Marimekko's) adds the node colours (`colors.node1`–`node12`); without them it
draws what 1.3.2.0 drew. The next versions of the five (2026-11-25: org chart and Marimekko 1.3.4.0,
Venn 1.3.3.0, calendar 1.3.2.0, Sankey 1.3.5.0) change only the package icon, darker and bolder
(G111); they draw what the versions before drew. Version 1.3.7.0 of the Sankey (2026-11-26) moves
its node labels off the ribbons ("Labels" under Sankey below).
Version 2.0.0.0 of every visual of the pack (2026-12-30, G1212) draws plain by default, gives Bold its own
drawing and the legends their place along a side ([visual-look.md](visual-look.md)); a report that holds an
earlier version keeps that version's drawing.

## One input, two drawers

Each layout exists twice, in `crates/render/src/chart_pack/<kind>.rs` and
`crates/engine/src/chart_pack/<kind>.ts`, and both read the same input:

```json
{"rows": [["ceo", null, "Ada", 120], ["cto", "ceo", "Grace", 45]],
 "options": {"color": "#1F6F8B", "levels": 0, "toggled": ["cto"]},
 "lang": "en"}
```

`rows` holds one array per data row with the cells of the kind's roles in the order of the table
above (null for an unbound role); `options` the format properties under their layout keys
(`color`, `textColor`, `fontSize`, `showValues`, `levels`, `toggled`, `compact`, `leftToRight`; `color1`–`color4`,
`proportional`, `manySets`, `showCounts`, `fontSize`; `color1`–`color20`, `showLabels`, `fontSize`, `showLegend`, `sortColumns`,
`widthAxis`; `low`, `high`, `empty`, `showLegend`, `monthsOnly`, `sundayFirst`, `weeksOnly`, `fiscalStart`; `nodeWidth`,
`nodePadding`, `nodeColor1`–`nodeColor12`, `linkColor`, `linkFill`, `linkOpacity`, `showLabels`, `fontSize`); `lang` is `fr` for a French host locale (BIcraft's renderer: the snapshot's UI
language), else `en`. In Power BI the visual builds it from the data view (a `Date` as ISO text on
its own clock); in BIcraft the snapshot carries `chart_pack: {kind, visual, options}` (read from
the PBIR objects) and the renderer adds the rows of the visual's evaluated data.

Since 1.0.3.0 (2026-11-24) the input also has `formats`: the format string of each cell's
column, in the order of `rows` (the data view's `source.format`; in BIcraft the snapshot
column's `fmt`). A date cell drawn as text (the Marimekko's category and series names, the
organization chart's labels and ids standing for a missing label, the Venn diagram's set names)
is written with it in `lang`, as `dateLabel` / `bicraft_render::date_label` write it
([bicraft-visuals.md](bicraft-visuals.md) "Dates in labels"); categories, series, nodes and sets
are still told apart by their value. The calendar draws its own month and day names.

Since 1.0.3.0 the data roles and format names have a `displayNameKey` and the package carries
their `stringResources` in seven languages ([bicraft-visuals.md](bicraft-visuals.md) "Names in
seven languages").

**French marks** (2026-12-02): every number a layout writes takes the marks of `lang`, as the
Waterfall+ axis did since 1.0.1.0: a no-break space between thousands and a decimal comma in
French (`1 400`, `40,50`, `R² = 0,71`), a percentage `38 %` with a no-break space. Before,
the org chart's values, the calendar legend's lowest and highest values, the Venn's counts, the
Scatter+'s axes, notes, quadrant shares and R², the Line / Area+'s value and numeric axes,
threshold values and labels, the Marimekko's shares and percent axes and numeric category, series,
node and set names in every pack visual were written with English marks on a French canvas
(`1,400`, `0.71`, `38%`). Both drawers changed alike (`localNum` / `local_num`, and
`pctLabel` / `pct_label` for percentages); the golden cases `*_fr` and the test
`french_layouts_write_french_marks` check that no French text writes a point between digits or
a comma grouping thousands, seen failing on both drawers first. Not yet opened in Desktop.

Both return the same primitives (`rect`, `line`, `poly`, `circle`, `text`, rounded half up to hundredths)
and hits (`{row, prim, …}`: the drawn element of a data point, its first data row). Text widths
are estimated as `characters × size × 0.55`, a Japanese or Chinese character counting two; numbers are written by our own code. Selection,
tooltips, focus and high contrast change only attributes of the drawn elements, so BIcraft's
renderer draws a visual unselected as Power BI draws it.

Common layout: 8 px padding; legends are a row of 10 px swatches in their mark's shape (a line's 16 px long) and 11 px names (cut with an
ellipsis at 140 px; a row whose names do not all fit shows them from the input's `legendFirst`, then
"+7" for those out of view, and scrolls: `runtime/legend.ts`, `crates/render/src/legends.rs`); texts in `#333333` or `#555555`; BIcraft's
eight palette colours with a text colour per colour of at least 4.5:1 contrast.

### Organization chart

- Nodes: the first row of each non-empty id (at most 1,000); the label is the `label` cell, else
  the id; numbers are written as BIcraft writes them (`1,234`, `4.50`).
- Parents: a node whose parent id is another node's id hangs under it; others are roots, in row
  order. Nodes left in a cycle (no root above them) are drawn from the first of them as a root;
  each node appears once.
- Open nodes: with `levels` 0 (default) every node is open; with `levels` n, nodes at depth below
  n − 1 are open. A node whose id is in `toggled` is the opposite. A closed node hides its subtree.
- Compact tidy tree (`tree.compact`, on by default, since 1.0.2.0): children before parents,
  each node's visible children are placed left to right, each subtree as far left as its
  contour allows (one unit between any two nodes of a level, compared depth by depth with the
  subtrees already placed). Since 1.4.9.0 (2026-12-23) small subtrees between larger ones no
  longer pack to the left: each subtree is also packed as far right as those after it allow
  without widening the row; one with no play between its two places holds, as do the first and the
  last, and the `k`-th of the `n − 1` subtrees between two that hold takes `k / n` of its play,
  never closer to those before it than their contours allow. The width does not change. The node sits at the middle of its first and last child; the
  roots are placed the same way. A narrow subtree beside a wide one thus takes less room than a
  leaf per slot. With `compact` off, the visible leaves take equal slots left to right in
  depth-first order and a parent sits at the middle of its first and last visible child. The
  width in units is the span of the placed nodes plus one: slot width `(w − 16) / units`, level
  height `(h − 16) / levels`; boxes `min(160, 0.85 × slot)` × `min(44, 0.6 × level)`, at the top
  of their level; connectors (1 px `#B3B3B3`) go down from the parent, across its children and
  down to each child.
- A box shows its label (the `fontSize`, default 11, in `fontColor`, default white), with its
  value under it when `showValues` and the box is at least `2 × size + 6` high; texts are cut
  with an ellipsis to the box width less 8 px.
- A node with children gets a round button (radius 6, `#605E5C`, `+` closed, `−` open) on its
  bottom edge when boxes are at least 16 × 12 px.
- Images (since 1.4.0.0, 2026-12-02): the optional `image` role (Image URL / URL de l'image, one
  field, the input's fifth cell). A node whose image cell is a non-empty text gets an avatar at
  its box's left when the box is at least 20 px high and keeps at least 24 px for its texts: a
  circle of radius `min(16, (box height − 8) / 2)`, 6 px in from the box's left edge (past the
  4 px accent strip under Modern), filled with the node's colour mixed 55% toward the card's
  tint, holding the label's first letter capitalised (size the radius, white or dark as reads
  best). The label and value are then centred in the box right of the circle (2 px past it) and
  cut to that width. The node's hit names the circle's primitive (`avatar`). In Power BI the
  visual draws the picture over the circle, clipped round, when the cell is a `data:` URL of a
  PNG, JPEG, GIF or WebP picture in Base64 (at most 500,000 characters): such a picture needs no
  web access, so the package keeps `privileges: []`. Any other text (an `https` address, which a
  custom visual may fetch only with the WebAccess privilege the pack does not ask for, an SVG
  picture, a name) keeps the placeholder. The node's hit says
  which cells are pictures (`picture`, since 1.4.9.0). BIcraft's renderer (`report.render`, PDF
  export, the app; since 2026-12-23) draws the same pictures, their middle square clipped to the
  circle: read from the URL's bytes, whatever type it names, but never an SVG; at most 16 million
  pixels and 16,384 pixels a side each, and 64 million decoded for one chart, the nodes past them
  and the pictures that do not decode keeping their placeholder. Nothing is fetched. A photo's EXIF
  orientation is not read.
- A tree larger than its visual (since 1.4.9.0, 2026-12-23): the tree is shrunk to fit as long as
  its boxes keep 32 px in width and the height of a label (`fontSize` + 4, 16 at least). Past that
  it is drawn with boxes of 72 px in width and the height of a label and its value (30 px at least)
  or more, and is moved: scroll bars (10 px, `scroll` in the layout's result, `unit: tree`, steps of
  8 px) along the sides it overflows, the input's `first` (down) and `firstAcross` the steps moved;
  without them it opens on its first root, in the middle. Boxes and connectors are cut at the edge
  of the room; a cut box shows no text, picture or button. Once moved, a labelled button at the top
  ("Back to the start" / "Revenir au début") takes it back. The option `whole` draws all of the tree,
  as small as it takes (a room smaller than one box does so too); `still` leaves the button out (a
  file). In Power BI (`chart_pack/pan.ts`) the reader drags the tree, turns the wheel (Shift:
  sideways), uses the bars (drag, click, arrows, Page Up / Page Down, Home, End) or Page Up / Page
  Down on a node (Shift: sideways). In BIcraft the same bars are the app's
  (`crates/ui/src/visual_scroll.rs`), and a drag moves the tree in Reading view and focus mode; in
  the Report view a drag moves the visual, as any other. The place is the visual's or the app's
  state for the session: nothing is written to the report. A file (`report.render`, PDF) shows the
  tree as it is on screen, like a table that scrolls; the live viewer's HTML page, which cannot
  redraw a moved tree, draws all of it (`RenderOptions::whole_trees`).
- Direction (`tree.direction`, Tree direction, Sens de l'arbre: `auto`, `down`, `across`; since G1214): by default the tree grows down
  unless names would be cut there, or the tree would be larger than the visual, and more of them are whole from left
  to right without the tree being larger than the visual. `tree.leftToRight`, the switch before it, is still read
  when no direction is set. A report that holds a version before 2.0.0.0 keeps its tree growing down.
- Names: a box is 160 px wide at most, up to 220 px when a name needs it; a name too wide for its box is written
  on two lines where the box is high enough (it grows for them, past 44 px), and only then shortened (since G1214). The
  connectors are in a grey that reads at 3:1 (the text ink mixed 25 % with the surface; the axis colour in Minimal).
- Left to right (`tree.leftToRight`, off by default, since 1.3.3.0): the same placement with the
  axes swapped. The slots run down (slot height `(h − 16) / units`) and the levels across (level
  width `(w − 16) / levels`); boxes `min(160, 0.75 × level)` × `min(44, 0.85 × slot)`, at the left
  of their level and centred on their slot; connectors go right from the parent's right edge to
  the middle of the gap, down along its children and right to each child; the button sits on the
  box's right edge, at its middle.

In Power BI the button (click, Enter or Space) toggles the node and persists the list as the JSON
text of `tree.toggled` (`host.persistProperties`), so BIcraft's renderer and a saved report draw
the same tree. Each box is a data point: tooltip (label, id, parent, value), selection by id.

In BIcraft (since 2026-11-24) the button is a hit region of the renderer too (tooltip: Collapse or
Expand and the node's label). A click sends `view.interact {action: "tree_toggle", page, visual,
id}`: in the app's editing view it runs `visual.toggle_node {page, visual, id}`, which flips the id
in `tree.toggled` as the TypeScript does (removed when there, else added last, the newest 500
kept), saved with the file and undoable; a reader (the live viewer, a reader session) keeps the
list in its view state, as the visual does where the host persists nothing.

### Venn diagram

- Sets: the distinct non-empty `set` values (in row order), each with its distinct
  non-empty items (at most 30,000 rows read). The four largest are drawn (ties: the first seen;
  three until 1.3.5.0), in the order they were seen; `N more sets not drawn` / `N autres
  ensembles non dessinés` says how many were left out. The names of the bars beside the drawing are as high as their rows
  let them be, then one row in two, in three… has its name (since 2026-12-31, in the build 2.1.0.0).
- Four sets (since 1.3.6.0; BIcraft's own approximate layout, not area-proportional): four equal
  ellipses of semi-axes 1.43 and 0.68 tilted 45°, the first centred at (−0.33, 0.38) and leaning
  down to the right, the second and third crossed at (0, 0) leaning down to the right and to the
  left, the fourth at (0.33, 0.38) leaning down to the left (y down). The parameters were chosen
  by a search over symmetric arrangements for the largest smallest region on a grid; every one
  of the fifteen regions exists (the smallest about 4.3 % of the union). Each count is written at
  a fixed point of its region, the grid point farthest from every edge, kept as a table in both
  drawers (`REGION_POINTS`). The ellipses (half-widths `√((a² + b²) / 2)` beyond their centres)
  are scaled to fit the area and centred, each a 72-point polygon at opacity 0.35 (Minimal) or
  0.28 with a 1.5 px (Bold 2 px) outline of its colour; `color4` (Fourth set, Quatrième ensemble)
  defaults to the look's fourth colour. Five sets or more draw a combination matrix (below), or
  with `sets.many` `largest` (Four largest sets / Les quatre plus grands ensembles) the four
  largest and the note.
- Combination matrix (five sets or more, since 1.4.0.0, `sets.many` `matrix`, the default; Five
  sets or more / Cinq ensembles ou plus, Combination matrix / Matrice des combinaisons): BIcraft's
  own drawing of the usual set-intersection matrix, chosen because no Venn drawing of five sets
  or more keeps every region readable and areas would suggest proportions they do not have. The
  eight largest sets (ties: the first seen) are rows in the order seen; the others are counted in
  the note. Each item counts once, in the combination of exactly the drawn sets it belongs to;
  each combination holding items is a column, by count (largest first, ties: the smaller bit
  mask, bit j for drawn set j), at most 40 and as many as the width holds at 12 px a column; the
  ones left out are counted in the note (`N more combinations not drawn` / `N autres
  combinaisons non dessinées`, after the sets' note, `; ` between). Layout: the area is the visual
  less 8 px (2 px more at the top, 14 px at the bottom with a note), no legend (the rows name the
  sets); a names column as wide as the widest name (0.55 of the legend's text size a character)
  plus 6 px, at most 30 % of the width, names cut to fit and anchored at its end less 4 px; a
  column of set-size bars, 15 % of the width at most 60 px (each bar `size / largest size ×
  (that − 4)` long, 0.6 of a row high, in the set's colour: `color1`–`color4`, then the look's
  colours); then the combination columns, `min(28, room / columns)` wide. Rows are `min(18,
  0.55 × area height / sets)` high at the bottom of the area; above them each combination's bar
  (0.6 of its column wide, in the look's text colour, its height its count over the largest
  count, up to 4 px above the rows and, with counts, the text size plus 4 px below the area's top),
  its count above it (`showCounts`, 7 px), and below it a dot per set (radius 0.3 of the smaller
  of the row height and column width): in the set's colour for a set of the combination, in the
  look's grid colour otherwise, with a 2 px line from its first set's dot to its last. A set's
  bar is its data point (tooltip and selection as a circle's); a combination's bar and count are
  focusable points with the region's tooltip (`P ∩ Q (not R, …)`), not selectable.
- By default the circles never depend on the counts, so the drawing does not move when the data
  changes: with the area below the legend (`w − 16` × `h − 38`, 14 px less with the note) of centre
  (cx, cy), one set is a circle of radius `min(w, h) / 2`; two sets have radius
  r = `min(w / 3, h / 2)` and centres `cx ± r / 2`; three sets have radius
  r = `min(w / 3, h / (2 + √3 / 2))` and centres on an equilateral triangle of side r
  (`(cx ∓ r / 2, gy − r / (2√3))`, `(cx, gy + r / √3)`, centroid `gy = cy − r√3 / 12`). Fills at
  opacity 0.35 in `color1`–`color3` (BIcraft's first three colours).
- Area-proportional (`sets.proportional`, off by default, two sets only, since 1.0.2.0): radii
  `√|A|` and `√|B|`, the centres `d` apart where the overlap of the two circles has the area
  `π·|A ∩ B|` (60 halvings of `[|ra − rb|, ra + rb]` over the circle–circle overlap area;
  touching when no item is shared, one inside the other when every item of the smaller set is
  shared), then scaled to fit the area (width `max(ra, d + rb) − min(−ra, d − rb)`, height
  `2 max(ra, rb)`) and centred. The counts are written at the middle of each crescent (`A only`
  between A's left edge and B's, `B only` between A's right edge and B's) and of the overlap;
  an empty crescent's 0 sits on the circle's edge. One or three sets keep the fixed circles.
- Counts: each item counts once, in the region of exactly the drawn sets it belongs to; every
  region's count (also 0) is written at a fixed point of the region (12 px, `fontSize`).

Since 2026-12-30 (G1219): a legend in a row leaves the sets the whole height when they can stand beside its names, moved
right as far as that takes (at most to the margin); each count of three sets is at the point of its region farthest from every
edge (1.10 r and 0.75 r from the middle, for the regions of one set and of two); the fills are lighter outside Minimal (0.28 × 0.8).

In Power BI a circle is a data point (tooltip: the set and its items; selection by every row of the
set, at most 5,000, which cross-filters the page: Power BI gives one identity per item and set
row, seen in Desktop 2.159.1231.0 on 2026-11-24); a region's count is a focusable point with a tooltip naming the
region (`P ∩ Q (not R)`) and its count, not selectable.

### Marimekko

- Categories (at most 50) and series (at most 20) in row order, the last of each an Other that adds up the later ones when there are more
  ("What is not drawn" below); a segment's value is the sum of
  its rows' positive values (negatives and blanks count 0).
- Plot: a legend row when there is a named series, a 36 px left axis with 0 %, 25 %, 50 %, 75 %,
  100 % and gridlines, an 18 px bottom row for the category names (cut to the column width).
- A column's width is its share of the grand total (1 px gap); its segments stack from the bottom
  in series order, each as high as its share of the column. A segment's share (`42%`) is written
  in it when it fits (the colour's text colour, `fontSize` default 10).
- Colours: series k takes the look's palette colour k (the report theme's, or BIcraft's with the
  Style card's BIcraft colors, as the other visuals; since 1.1.0.0), and since 1.3.3.0 the first
  six series take `colors.series1`–`series6` when set, since 1.3.17.0 (2026-12-23) every series
  drawn its own up to `series20` (layout options `color1`–`color20`; an
  invalid colour is ignored; Power BI's format pane lists the series the chart has, six at least); the format pane shows each with the palette colour as its default.
  Since 1.3.13.0 (G151) `colors.default` (layout option `segmentFill`) replaces the palette for
  every series a `colors.seriesN` does not set, and it can be bound to a measure (fx): written as PBIR writes a conditional colour: the
  `colors` entry whose selector is a data view wildcard (`matchingOption` 0) and whose value is `solid.color.expr.Measure`, the measure's text (`#RRGGBB`) evaluated in each row's filters; a segment takes the colour of its first row, else the option's.
- Columns (since 1.0.2.0): `columns.sort` draws the widest column first (ties in row order;
  off by default: row order); `columns.widthAxis` adds a width axis over the plot, 14 px high:
  0 %, 25 %, 50 %, 75 %, 100 % of the grand total (9 px, the first left-aligned, the last
  right-aligned) over 3 px ticks.

In Power BI a segment is a data point (tooltip: category, series, value, share of the category;
selection by category and series).

Since 2026-12-30 (G1216) a column's name that is wider than the column is written on two lines, broken between its
words, in a visual at least 140 px high; the row under the columns is then one line higher.

### Calendar heatmap

- Days: the `date` cells (ISO text or a `Date`), summed per day; rows without a date or a value
  are skipped (at most 30,000 rows). The years of the data are drawn, at most the latest four,
  each from 1 January to 31 December; with `range.months` (since 1.0.2.0) only the days from
  the first day of the first month with data to the last day of the last month with data
  (within those years), each year's block starting at its first drawn day's week.
- A year block: the year (11 px) and the month names above the week columns (`Jan`…, French
  `janv.`…, 9 px, drawn when four cells are as wide as the name, over the column of the month's
  first drawn day), the weekday names Mon, Wed, Fri (`lun.`, `mer.`, `ven.`) left of their rows
  when cells are at least 7 px; weeks start on Monday, or on Sunday with `range.sundayFirst`
  (since 1.0.2.0: Sunday is the first row and Mon, Wed, Fri label rows 1, 3, 5).
- Cell size `min(24, (w − 46) / weeks, (block − 22) / 7)`, gap 2 px from 10 px, 1 px from 4 px;
  nothing is drawn below 2 px. A day with data is coloured from `low` to `high` by
  `(v − min) / (max − min)` (1 when all are equal); a day without data takes `empty`.
- Week ranges (`range.weeks`, layout key `weeksOnly`, off by default, since 1.3.5.0; Only the
  weeks with data, Seulement les semaines avec des données): only the days from the first day of
  the first week with data (Monday, or Sunday with `sundayFirst`) to the last day of the last
  week with data, within the drawn years; it takes the place of `range.months` when both are on.
- Fiscal years (`range.fiscalStart`, 1–12, default 1, since 1.3.5.0; First month of the year (1
  to 12), Premier mois de l'année (1 à 12)): with a first month m above 1, each block is a fiscal
  year from the first of month m to the day before it a year later, named after the calendar
  year it ends in (`FY2026`, French `Ex. 2026`), its months in fiscal order (July first for 7);
  the latest four are drawn, and the months and weeks ranges apply within them. In Minimal the
  gutter widens to the heading plus 4 px when it is wider than 30 px. With 1, every drawing is
  as before.
- Legend (`show`): the minimum, five swatches from `low` to `high` and the maximum at the bottom
  right, when they fit.

The block above is the Minimal preset (the drawing before the look). Modern and Bold (since
1.2.0.0) fill the visual instead:

- A gutter left of the grid as wide as the year (name size) or the weekday names (tick size − 1)
  plus 10 px; each year's header is tick size + 10 px high; years 12 px apart; the legend 36 px (30 before 2.0.0.0).
- Cells: width `min(available width / weeks, 48)`, height `min((available height / years −
  header) / 7, 48)`, then each kept to at most twice (width) or 1.6 times (height) the other;
  nothing is drawn below 3 px. Gap 3 px from 12 px, 2 px from 6 px, else 1 px; corners
  `min((size − gap) × 0.3, 2)` (6 px at most before 2.0.0.0). The grid is centred both ways.
- Header: the year right-aligned left of the grid at 600; month names (tick size) over the column
  of their first drawn day when four cells are as wide as the name. With cells of 8 px or more a
  1.5 px axis-colour line
  parts each month from the one before, along the gaps: straight when the month starts on the
  first row, else a step around the first week's earlier days.
- Weekday names (tick size − 1) when cells are at least 9 px tall.
- Legend (`show`): the minimum, five 12 px steps 15 px apart (2 px corners) and the maximum, under
  the grid, right-aligned to it unless `legend.align` places it.
- `low` defaults to `high` mixed 86 % with white, or with the surface on a dark background.
- Bold, since 2.0.0.0: with neither colour set the scale runs through greys up to its middle, then to a
  deep shade of the palette's first colour, so that the highest days stand out; the lines between months
  are 3 px in the label ink.

Since 2026-12-30 (G1219), in every preset:

- **A year alone on several rows.** A whole year is cut into two, three or four rows of whole months where that makes a day at
  least 1.5 times larger in area; the first row is headed by the year. A narrow and tall calendar keeps all its days that way.
  Several years, and a range of months or weeks, keep a row each.
- **Minimal follows the theme**: `high` is the theme's first colour and `low` its tint, as in Modern (without a theme, the
  earlier blues); its legend is 12 px under the last days, right-aligned to them, no longer at the foot of the visual.
- The legend has its place under a grid narrower than itself too.
- **Limits of the author** (`legend.limit1`, `legend.limit2`, since 2.7.0.0): up to two values marked on the scale by a stroke, each with its figure, in every style, with the stripes, in a column at one side and
  in a zone of its own. One that is not between the lowest and the highest value has no place on the scale and is not drawn.

**The year as stripes** (`range.stripes`, layout key `stripes`, off by default, G1218, 2026-12-30; One stripe per day, Une
rayure par jour; `crates/render/src/chart_pack/calendar_stripes.rs`, `stripes` in `calendar.ts`):

- A band per year (the latest ten, or as many as get 24 px each) over the height there is, 8 px apart, headed at its left; a stroke
  per day over the whole band, all of the same width; the months' names under the last band. `range.months`, `range.weeks` and
  `range.fiscalStart` say which days, as for the cells.
- Colours: unset, `low` is the first data colour 76 % towards white and `high` 35 % towards black; on a dark page towards the
  surface and towards white, so the high values are the bright ones. Colours that are set are kept as they are.
- A day without data has no stroke but a dash 2 px high at half the band (`colors.empty`, else the look's text colour). Where
  there is one, the row of the legend says so (Day without data).
- The legend is a strip of 24 pieces of 4 px with the lowest and the highest value at its ends (`legend.align` places it along
  its side; the dash's words then stand past it), or the five steps at a side. Under Bold the scale is grey up to its middle, as the cells'.
- High contrast: a stroke is as high as its value, from the foot of its band (`rise`, [visual-look.md](visual-look.md#high-contrast)).
- Data labels are not drawn on strokes. A stroke is a data point as a cell is: the same tooltip (the exact day and value),
  selection and keyboard.

In Power BI a day with data is a data point (tooltip: the date and the day's value written with the
field's format; selection by date).

### Sankey

Added 2026-11-24 at the user's request (ledger row 12 in
[community-visuals.md](../history/community-visuals.md#ledger)). The layout is the textbook layered drawing of a
flow graph: columns by longest path, barycentre ordering, ribbons between cubic Bézier edges; no
Sankey visual's code, text or drawing was looked at.

- Links: rows with a non-empty source and destination and a weight above 0 (at most 30,000 rows
  read); rows of the same source and destination add up into one link (at most 1,000 links);
  nodes are the distinct texts, in the order seen, a row's source before its destination (at most
  100: a row with a new node beyond them is skipped).
- Steps (multi-level paths, since 1.4.0.0, 2026-12-02): the optional `steps` role (Steps /
  Étapes, up to four fields, in the categorical mapping after `source` and `destination`; its
  cells come after the weight in the input, `[source, destination, weight, step…]`) puts nodes
  between a row's source and destination. A row's path is its source, its non-empty steps in
  field order, then its destination; each consecutive pair is a link carrying the row's weight
  (so `North, Bikes, 40, Online` gives North → Online and Online → Bikes, and no North → Bikes);
  a row whose steps are empty links its source to its destination as before. Nodes are added
  along the path; a new node beyond the hundredth ends the row's path there. Nodes are still
  told apart by their text, so a step named as a source is the same node (a path back to it is
  a cycle, left out as below). In Power BI and in BIcraft's renderer a link selects the rows
  whose path runs through it and a node every row whose path holds it; the selection ids are
  made of the source, destination and step columns.
- Cycles: a depth-first walk from each node not yet reached, in the order seen, follows the
  links in the order seen; a link to a node still on the walk's path (a link to itself too) is
  left out. A note at the bottom left says how many (`2 links in cycles not drawn`, `2 liens en
  boucle non dessinés`; 10 px, 14 px taken from the plot). A node left with no drawn link is not
  drawn.
- Columns: a node without an incoming link is in column 0; any other is one column right of its
  furthest source (the longest path, so in A → B → C and A → C the node C is in column 2). A
  destination with no outgoing link stays in the column its sources put it in.
- Sizes: the plot is the visual less 8 px, less (since 1.3.7.0, with labels) a margin on the left
  for the first column's labels and one on the right for the last column's, each the widest of
  them (its estimated width, 0.55 of the size a character) plus 6 px, at most 30% of the visual's
  width less 16 px; columns are spread so the first starts at the plot's left
  edge and the last ends at its right edge (`(w − 16 − node width) / (columns − 1)` apart). A
  node's value is the larger of its incoming and outgoing sums; one scale for every column, the
  largest that fits each column's values plus `nodePadding` (default 10 px, 0–60) between its
  nodes; the padding shrinks when the fullest column's gaps would take more than half the
  height. `nodeWidth` default 12 px (2–60). Each column is stacked from the top and centred.
- Waypoints (since 1.2.0.0, every preset): a link from column a to column b > a + 1 gets a
  waypoint in each column between, as tall as the link, added after the nodes in link order. A
  link is then a chain of pieces, each from one column to the next. Waypoints count in their
  column's values and gaps (scale and padding above) and are sorted with the nodes, so the link
  passes between the nodes of those columns, never over them; they are not drawn.
- Order: first in the order seen (waypoints after the nodes); then four sweeps, each over the
  columns left to right (a node or waypoint goes to the weighted mean of its pieces' sources'
  centres, weights the values) and then right to left (its pieces' destinations' centres); one
  without pieces on that side keeps its centre; ties keep the column's order. Each column is
  restacked after it is sorted.
- Ribbons: a node's outgoing links are stacked from its top in the order of the tops of the
  node or waypoint at the other end of their first piece, its incoming links in the order of the
  other end of their last piece (ties: the link seen first), each as thick as its value, so each
  link has its own slot of the node's height on each side. A ribbon is a polygon: its top edge,
  piece by piece, the cubic Bézier from the right side of the piece's start (the source, or a
  waypoint at the node width past its column's x) to the left side of its end with both control
  points at the middle x, in 16 segments, then its bottom edge back the same way (34 points a
  piece). Colour (`links.colorBy`): the source node's (default), the
  destination's, or `fixed` (`links.fill`, default `#8C8C8C`); opacity `links.opacity` in
  percent (default 40, 5–100). Links are drawn first, then the nodes in BIcraft's palette by
  their order seen. Since 1.3.4.0 each of the first twelve nodes seen takes its colour option
  (`colors.node1`–`node12`, layout keys `nodeColor1`–`nodeColor12`) when one is set, and the
  links coloured by that node (`links.colorBy` source or destination) follow it. Up to 1.4.0.0, in
  Power BI the format pane's Node colors card (Couleurs des nœuds) named each swatch after the node drawn in
  that place (Node 1 … Node 12, Nœud 1 … Nœud 12, for a place without a drawn node); since
  1.4.1.0 the card lists a swatch per node instead (below), and the colours by place are still
  read and cleared by its reset. BIcraft's format pane lists them as Node 1 … Node 12.
- A colour per node (since 1.4.1.0, 2026-12-02): every node, past the twelfth too, takes its own
  colour, kept with the node rather than its place. Power BI gives a custom visual one identity
  per row of its categories (above), not one per value of a column, so the Node colors card
  lists a swatch per drawn node (named after it, at most 100) whose selector is the identity of
  the node's first row and whose property says the node's place in that row: `sourceFill`,
  `destinationFill` or `step1Fill`–`step4Fill` (Source node color / Couleur du nœud source …,
  in `displayNameKey`). The visual reads the `colors` object Power BI gives each row and colours
  the node at the property's place; the layouts take the result as `nodeColors`, a list of
  `[cell, "#RRGGBB"]` (at most 1,000, the first for a node kept), matched to the nodes by their
  text. A colour per node comes before the colour by place, which comes before the look's. The
  card's reset clears both. BIcraft's snapshot reads the same entries from the saved report: an
  entry of `colors` whose selector holds `Comparison` (kind 0) of a column with a literal, alone
  or under `And`, colours the value it gives the field bound at the property's place (texts,
  numbers and booleans; a date value is not read yet). `visual.series {series: [{target:
  "Table[Column]=value", objects: [{object: "colors", property: "sourceFill", value: {color: "#RRGGBB"}}]}]}` writes
  such an entry, completed with the other category columns of the first row that holds the value (a
  list of targets names the row in full). A colour is kept with its row: a filter that removes the node's first row drops
  it (the swatch then shows the colour by place). Power BI Desktop (2.161.851.0) applies an entry only when
  its selector is the whole identity of a row, the left-deep `And` of every category column: a single comparison is
  ignored without a word. Older reports written with one are still read by BIcraft.
- Labels (`labels.show`, `labels.fontSize` default 11 in Minimal, 12 in Modern, 13 in Bold,
  8–20, the look's name ink): each node's name beside it, 4 px off, at the node's centre kept
  inside the visual. Since 1.3.7.0 the labels sit on the outer side: the first column's on the
  left of their nodes and the last column's on the right, in the margins kept for them, where no
  ribbon runs; a middle column's on the first side, right then left, whose box (estimated width,
  the size high) meets no ribbon piece and no label placed, else on the first side clear of the
  labels over a halo (a rect of the look's surface, 85% opaque, 2 px wider and 1 px taller each
  way), else left out. Each is cut with an ellipsis to its margin less 6 px, or for a middle
  column to the gap before the next column less 8 px. 1.3.6.0 drew the first and middle columns'
  labels on the right of their nodes and the last column's on the left, over the ribbons. In each
  column the labels of the larger nodes are placed first and a label whose centre is closer than
  its size to one placed is left out (dense columns). The cycle note uses the tick size.
- Since 2026-12-30 (G1216) a name too long for its room is written on two lines, broken between its words, before it is cut; when
  that would run into a label of its column it goes back to one line. In a middle column, one still cut (or without room) stands along its node, turned, when the node is as long as it. The halo has the height of the lines and the width of the
  words, estimated letter by letter, with 3 px at each end and corners of 2 px (`crates/render/src/clear.rs`).
- Dates: a node is told apart by its value; its drawn name (label and tooltip) is a date cell
  written with the format string of the column it was first seen in (`formats`, as above).

In Power BI a ribbon and a node are data points. A link's tooltip gives the source, the
destination and its weight written with the weight field's format; a node's gives its name and
its incoming and outgoing sums (those above 0). A link selects all its rows (source and
destination), a node every row it is the source or the destination of (Power BI gives one
identity per row of the categories, as for the Venn diagram); both cross-filter the page.

### Scatter+

Added 2026-11-24 at the user's request: a scatter chart for many points, with the textbook
additions (hexagonal binning, marginal distributions, least-squares fit, quadrants); no scatter
visual's code, text or drawing was looked at. Display name BIcraft Scatter+, guid
`bicraftScatterPlus4E8A2C6F0B3D5A7C9E1F`, version 2.5.0.0 (a heat map past 10,000 points in place of 2,000, and what it says, G1403, 2026-12-31); before it 2.4.1.0 and 2.2.0.0 (zones coloured by thresholds, "Threshold zones" below, G1301, 2026-12-31), 2.1.0.0, and 2.0.0.0 (plain by default, Bold, legends: [visual-look.md](visual-look.md), G1212, 2026-12-30); before it 1.0.19.0 (1.0.19.0, how it gives way in a small place (G1016), 2026-12-28; 1.0.18.0, only the shared code it bundles (G151), 2026-12-28; 1.0.17.0, what it leaves out is said under the drawing (G462), 2026-12-24; 1.0.16.0, each value's own dynamic format string (G345), the legend's title and sides (G151), 2026-12-23; 1.0.15.0, G315, a legend that scrolls and says how many entries are out of view; numbers shortened in the reader's language and wide Japanese and Chinese characters (G311), 2026-12-23; 1.0.14.0, G311 seven languages, G312 marks in high contrast, 2026-12-23; 1.0.13.0, the shared runtime's high contrast and selection, 2026-12-23; 1.0.12.0, the reading direction (G274), 2026-12-23; 1.0.11.0, one marker colour and marker colours from a measure (fx, G151), 2026-12-03; 1.0.10.0, the Tooltips well (G151), 2026-12-03; 1.0.9.0, 2026-12-03, the gridlines, axis line, plot area, marker border, density, marginal, trend and quadrant colours in the format pane, G151, "Format panes against Power BI's own" below; 1.0.8.0, only the shared kit it bundles (G151: gridline, plot area and outline helpers), 2026-12-03; 1.0.7.0, 2026-12-02, French marks in its axes, notes, quadrant shares and R², "French marks"; 1.0.6.0, 2026-12-02, only the runtime it bundles, as the org chart; 1.0.5.0, 2026-12-02, the text cards, legend position and axis ranges, G119; 1.0.1.0 and 1.0.0.0 until
2026-11-25; 1.0.2.0 changes only its package icon, G111; 1.0.3.0 only the runtime it bundles, G119; 1.0.4.0,
2026-11-27, only the runtime's scaling commas after the decimals).

- Roles: `details` (Grouping, required: one point per value), `legend` (Grouping: the point's
  colour, at most 12 groups, the later ones together as a grey Other since 1.0.17.0), `x`, `y` (Measure, required),
  `size` (Measure), since 2.2.0.0 `xThresholds` and `yThresholds` (Measure, up to 4 each, "Threshold zones"), since 2.5.0.0 `zoneNames` and `zoneColors` (Measure, up to 25 each) and `cellColors` (Measure, the colour of a heat map's cells), since 1.0.10.0 `tooltips` (Measure, up to 10 fields, shown after a point's
  own tooltip lines). Data view: categories `details`, `legend` (top 30,000), values `x`, `y`,
  `size`, `cellColors`, `xThresholds`, `yThresholds`, `zoneNames`, `zoneColors`, `tooltips`. A row whose x or y is not a number is not drawn.
- Every point one by one up to 10,000 (`MANY`), and as many as are asked for with `density.mode` `off`, up to 100,000 (`MAX_POINTS`), with a note at the bottom left:
  `48,000 points: slow to draw and hard to read`. In BIcraft the engine cuts the cells and samples the points over every row ([drawing-limits.md](../dev/many-points.md)); in Power BI the visual does over the rows it is given, 30,000 at most.
- Format objects: `markers` (`size` 2–20, default 5; `fill`, `border` both on by default, both
  off draws them filled; `opacity` of the fill 10–100 %, default 70; the border is the colour
  mixed 30 % with black, 1.25 px); `density` (`mode` `auto`, `on`, `off`; the pane's Drawing: Automatic, Heat map, Points; `threshold` default
  10,000 points, 100–10,000, 2,000 until 2.5.0.0; `cellSize` the hexagon radius, 4–40 px, default 10); `marginals`
  (`kind` `none`, `histogram`, `box`); `trend` (`show`, `groups`: one line for each group); `quadrants` (`show`, `at` `average` or
  `value`, `x`, `y`, and the text labels `topRight`, `topLeft`, `bottomLeft`, `bottomRight`, at
  most 60 characters drawn); `labels` (`mode` `none`, `top`, `selected`; `count` 1–50, default
  5; `fontSize` 8–20, the look's tick size when unset); `legend` (`show`); and the look. Since
  1.0.9.0: `markers.borderColor`, `density.color` (the cells' shades are mixed from it),
  `marginals.color` (the box strips' boxes, the histograms' bars mixed from it), `trend.color`
  (the line and its R² text), `quadrants.lineColor`; `valueAxis` `gridlineShow`,
  `gridlineColor`, `gridlineThickness`, `gridlineStyle` (both gridline directions) and
  `axisColor` (the axis lines and the box strips' whiskers); `plotArea` `color`, `transparency`.
  Since 1.0.11.0 (G151): `markers.color` (layout option `markerColor`) colours every group's
  markers, and it can be bound to a measure (fx): written as PBIR writes a conditional colour: the `markers` entry whose selector is a data view wildcard (`matchingOption` 0) and whose value is `solid.color.expr.Measure`, the measure's text (`#RRGGBB`) evaluated in each row's filters;
  a point takes its row's colour, else the option's, else its group's. The density cells keep
  their shades.
- Scales: both axes are nice domains over the points (and the quadrant lines' values), linear unless "Logarithmic and reversed axes" below says otherwise,
  with their tick labels; the x and y field names are the axis titles. With a `size` field the
  radius is `size × 0.6 + size × 1.8 × √((s − min) / (max − min))`; the larger points are drawn
  first.
- Density: `on`, or `auto` with more points than the threshold, draws hexagons instead of
  points: each point goes to the nearest centre of the two nearest rows of a pointy-top grid
  laid from the plot's top left (rows `1.5 r` apart, columns `√3 r` apart, odd rows shifted by
  half a column); a cell's colour runs from the first colour mixed 82 % with the background to the
  same colour 15 % darker, by `√(n / largest n)`. A note says `Heat map of 48,000 points`, and beside it `Show the points` draws them until the visual is closed (`Show the heat map` goes back). A cell is
  one data point: it selects its rows and its tooltip gives the count and the ranges of x and y.
  Since 2.5.0.0: with several legend values and no `density.color`, a cell takes the colour of the value most of its points have (its tooltip says which and how many; the first of the legend when two are as many), the legend stays and the scale of the counts, in grey, stands beside the note;
  With a field in `cellColors` the tones run evenly from the least to the greatest average that the measure has over the rows of a cell, whatever the legend; the scale says `Average of Age` and its two ends, a cell whose rows have no value is in the empty tone, and the tooltip gives the average;
  points far from the others (two at most in a cell, none in the six around it, at most 300 and a twentieth of all) stay points.
- Marginals: a 40 px strip above and right of the plot. Histograms: 20 bins over each axis's
  domain, bars in the first colour mixed 35 % with the background, scaled to the largest bin of
  both. Box strips: the quartiles (linear interpolation) as a box with the median, whiskers to
  the extreme values within 1.5 times the interquartile range.
- Trend: the least-squares line `y = a + b x` over every point drawn, clipped to the plot, with
  `R² = 0.87` near its right end. A single x value draws none. Since 1.0.1.0 the R² text takes
  the first of these places whose box (estimated width, the tick size high) comes no closer than
  1 px to a point label's: 8 px above the line's end, 8 px below it, a line further up and down
  (8 px plus the tick size plus 3), 8 px above and below the line's start, the plot's top left
  and bottom right corners (each kept inside the plot as before); when none is clear it takes
  the first and the point labels it meets are left out. 1.0.0.0 always took the first, over a
  label at the plot's right edge.
- One trend line for each group (`trend.groups`): the least-squares line of its own points, in its colour and in its own dashes in high contrast, from its first point to its last and no further. A group of one point, or of one x, has none, nor has Other; no R² is written. Past 10,000 points the
  lines are still those of every row (`Fit` in `crates/render/src/chart_pack/scatter.rs`).
- Quadrants: dashed lines at the means of x and y, or at `x`, `y` (`at: value`); each corner
  gets its label and its share of the points (`Stars · 25%`, or `25%` without a label), when the
  plot is at least 40 px tall.
- Labels: `top` names the `count` points with the highest y (ties: the row seen first);
  `selected` names the points of the visual's selection, at most 50. A label is the details
  value, right of its point, or left when it would leave the plot. In Power BI a selection
  redraws the visual with the new labels; BIcraft gives the layout the rows selected (`selected`) and does the same.
- **Words kept clear** (G1216, 2026-12-30): a quadrant's name stands in its corner, or at the nearest place of its quadrant,
  along the edge and then line by line, where no point and no trend line is; in a full quadrant it stands on a plate. The R² text
  takes the first of its places clear of the points and of its line too, then the first clear of the labels. In a heat map of one legend value the
  legend's place holds the scale of the cells, five tones from one point to the fullest cell's, in place of groups that no cell shows.
- Highlights: a point without a highlighted value is dimmed; a cell is dimmed when none of its
  points is highlighted.

#### Threshold zones

Since 2.2.0.0 (G1301, 2026-12-31; `crates/render/src/chart_pack/bands.rs`, `crates/engine/src/chart_pack/bands.ts`): up to
four thresholds on each axis cut the plot in zones, bands when one axis has some, cells when both do. Off by default, and a
report without the setting draws as before, to the byte.

- **Thresholds**: format objects `zonesX` and `zonesY`, `at1`–`at4` (`none`, `value`, `average`, `median`, `percentile`) with
  `value1`–`value4` (the value, or the percentile from 0 to 100). The average, the median and the percentiles are those of the
  **points drawn**, one for each item, not of the rows under them (linear interpolation, as the box strips). A measure in the wells
  `xThresholds` and `yThresholds` (four each) is a threshold too. It must give one number, the same for every point: `Target` as a constant, or a
  total freed from the items with `ALL`. One that changes from point to point is not drawn, and "Thresholds not drawn: 1" says so
  under the drawing, as for those past the fourth of an axis (the measures come first).
- Without a threshold of their own, the zones are cut by the **quadrants** when those are on: a threshold on each axis, at the averages or
  the given values, with the quadrants' names. The zones then take the quadrants' place.
- **Order**: thresholds are sorted, so they may be given in any order; two equal ones leave an empty zone between them, so that
  the other zones keep their numbers. **Numbers**: zone 1 is at the bottom left; they go along X, then up Y.
- **A point on a threshold** belongs to the zone after it: to its right, or above it. The format pane says so.
- An automatic axis reaches the thresholds; with a start or an end set, a zone outside the axis is not seen, and its points still count.
- **Colours** (`zones.colors`): `scale`, from bad to good (red, amber, green: a zone's place is the number of thresholds passed on both
  axes; `lowGood` of an axis turns it round); `tone`, from pale to strong in `zones.color`; `one`, `zones.pick` in that colour and
  the others grey (0: the best one). `zones.opacity` (20 %) is for all. `zoneList` gives a zone its own `name`, `color` and `opacity` (`name1`…`opacity25`).
- **Names** (`zones.names`): `inside`, each in the outer corner of its zone or at the nearest place no point is under, else on a plate; `legend`,
  with the number written in its zone, so that no zone is told by its colour alone: on the side of the groups' legend (`legend.position`), in up to three rows over the plot or at its foot, or in the column at its left or right, under the groups; `none`.
  Rows that do not hold every name scroll, as the groups' legend does (`input.legendFirst`, `out.legend`), when that one does not; a column says how many are left out.
  `zones.count` adds the share or the number of its points. A name too long loses its count first, then is cut. In a plot under 160 x 60 px
  a name that would hide points is left out; under 176 px in height the legend is, and the names go in the zones.
- **From measures**: the wells `zoneNames` and `zoneColors` (25 measures each, texts), the first for zone 1, the second for zone 2. A measure goes before the setting of its zone. It must give one text, the same for every point, and a colour is
  `#RRGGBB`; otherwise it is left out and "Names and colors of zones not read: 1" is said under the drawing. A blank says nothing. In the input: `limits.names` and `limits.colors`, a list by row for each.
- **Points** (`zones.points`): in the colour of their zone (the legend of the groups then goes), else they keep theirs. A point whose fill and edge are both
  under 3:1 on the zone's colour gets an edge that is not, unless its border has a colour of its own. A name keeps 4.5:1.
- The tooltip of a point, or of a density cell, says its zone. A click on a zone's name selects its points.
- In high contrast the fills go and the dashed lines, the names and the numbers stay.

#### Logarithmic and reversed axes

Since 2.5.0.0 (`crates/render/src/chart_pack/scales.rs`, `crates/engine/src/chart_pack/scales.ts`): `categoryAxis` and `valueAxis` each have `log`
and `reversed`, off by default (Range › Logarithmic scale, Reverse the axis; layout options `xLog`, `xReversed`, `yLog`, `yReversed`). Without them the drawing is equal to the byte.

- A **logarithmic** axis goes from a round value to a round value, its ticks at the powers of ten, with 2 and 5 between them over three powers at most, and one power in several past eight. An end set at zero or less is left aside.
- A point of zero or less has no place on it: it is not drawn, its label neither, and "Zero or less, not on a logarithmic axis: 3" is said under the drawing. A threshold or a quadrant line there is not drawn.
- The trend line, its R², the bins of a histogram, the whiskers of a box and the cells of the heat map are worked out in what the axis shows, the logarithms. Averages, medians and percentiles stay those of the values.
- A **reversed** axis runs from the right, or from the top: the gridlines, the quadrants, the zones and their numbers, the histograms and the boxes go with it. Zone 1 stays the one of the lowest values, wherever that is.

### Line / Area+

Added 2026-11-24 at the user's request: lines and areas with the additions report authors
build by hand (bands, thresholds, forecast stretches, line-end names); no line visual's code,
text or drawing was looked at. Display name BIcraft Line / Area+, guid
`bicraftLineAreaPlus9D2B6F4A8C0E3B5D7F1A`, version 2.3.0.0 (zones between two values or dates, G1301, 2026-12-31); 2.1.0.0 (events over the curve, G1241, 2026-12-30); before it 2.0.0.0 (plain by default, Bold, legends: [visual-look.md](visual-look.md), G1212, 2026-12-30); before it 1.0.20.0 (1.0.20.0, how it gives way in a small place (G1016), 2026-12-28; 1.0.19.0, only the shared code it bundles (G151), 2026-12-28; 1.0.18.0, what it leaves out is said under the drawing (G462), 2026-12-24; 1.0.17.0, each value's own dynamic format string (G345), the legend's title and sides (G151), 2026-12-23; 1.0.16.0, G315, a legend that scrolls and says how many entries are out of view; numbers shortened in the reader's language and wide Japanese and Chinese characters (G311), 2026-12-23; 1.0.15.0, G311 seven languages, G312 marks in high contrast, 2026-12-23; 1.0.14.0, the axis titles (G151) and the shared runtime's high contrast and selection, 2026-12-23; 1.0.13.0, the reading direction (G274), 2026-12-23; 1.0.12.0, the Tooltips well (G151), 2026-12-03; 1.0.11.0, 2026-12-03, the gridlines, axis line, plot area and forecast line colour in the format pane, G151, "Format panes against Power BI's own" below; 1.0.10.0, only the shared kit it bundles (G151: gridline, plot area and outline helpers), 2026-12-03; 1.0.9.0, 2026-12-02, French marks in its value and numeric axes, threshold values and labels, "French marks"; 1.0.8.0, 2026-12-02, only the runtime it bundles, as the org chart; 1.0.7.0, 2026-12-02, stacking to 100 %, the band when stacked, three thresholds and three rules, a colour per series, G116; 1.0.6.0, 2026-12-02, the text cards, legend position and the value axis range, G119; 1.0.5.0, 2026-11-27, only the runtime's scaling commas after the decimals; 1.0.4.0 only the runtime it bundles, G119; 1.0.3.0, 1.0.2.0, 1.0.1.0 and 1.0.0.0 until
2026-11-25; 1.0.3.0 changes only its package icon, G111).

- Roles: `axis` (Grouping, required), `series` (Grouping: one line per value, at most 12; stacked, the 12th is Other and holds the rest),
  `value` (Measure, required), `value2` (Measure: the second measure of the band), `note` (Measure: a text on the curve), `events` (Measure: what happened, "Events" below; since 2.1.0.0), since
  1.0.12.0 `tooltips` (Measure, up to 10 fields, shown after a point's own tooltip lines). Data
  view: categories `axis`, `series` (top 30,000), values `value`, `value2`, `note`, `events`, `tooltips`. Rows of the same series
  and axis value add up; at most 2,000 points a series.
- The axis: dates when every axis cell is a date, numbers when every one is a number, else
  categories in the order seen; `axes.type: category` keeps one slot per value. The date axis is
  continuous, the twin of the renderer's time axis (`crates/render/src/timeaxis.rs`: the same
  steps of seconds to years, the first step whose labels keep 8 px apart, steps finer than the
  data's smallest gap skipped), labelled with the axis column's date format or the culture's
  short month names (EN, FR). `axes.zero` starts the value axis at zero (on by default with an
  area).
- `seriesColors` (since 1.0.7.0; Series colors, Couleurs des séries): `series1`–`series12`
  (layout keys `seriesColor1`–`seriesColor12`), a colour for each series in the order seen; in
  Power BI each swatch is named after its series. A series without one takes the look's palette
  colour (or `lines.color` for a single unnamed series); lines, markers, areas, the legend and
  the line-end names follow it.
- `lines`: `color` (one series only; else the look's colours), `width` 0.5–8 (the look's line
  width when unset), `markers`, `emphasize` (a series name: that line 1.6 times wider, the others
  0.7 times and muted). Gaps (a point without a value) break the line; a lone point is a dot.
- `area`: `show`, `fill` (default the line's colour), `opacity` 0–100 % (default 25): the area
  under each run of the line down to zero (or the axis's edge), formatted apart from its line.
  `stacked` (since 1.0.2.0, layout key `stacked`, off by default; Stack the series, Empiler les
  séries), with two series or more: each point stands on the tops of the series before it at the
  same axis value, values of 0 or more on the rises and negative ones under the falls (a series
  without a value there adds nothing); lines, markers, hits, the threshold, rule and end labels
  follow the tops; an area runs down to the tops below it (the series' own bases, kept inside the
  axis) instead of to zero; value labels write each point's own value (`minmax` picks a series'
  own highest and lowest); highlighted parts stand on the same bases; `axes.zero` is on by
  default, as with an area. Since 1.0.7.0 the `value2` measure stands on the same base as its
  series' `value`, so the band and the second line run inside the series' layer (1.0.2.0 to
  1.0.6.0 left `value2` out when stacked: no band); where a series has no `value`, its `value2`
  is not drawn. `percent` (since 1.0.7.0, layout key `percent`; Stack to 100 %, Empiler à 100 %),
  with `stacked`: each value, its `value2` and its highlighted part become their share of the
  sum of the values' sizes at that axis value (0 when that sum is 0), so the positive tops reach
  100 %; the value ticks, the value labels and the thresholds' values are written in percent
  (`42%`, `42,5 %` in French; labels with one decimal unless within 0.05 of a whole number), the
  thresholds and rules compare with the shares, and the text cards' display units are not
  applied to them.
- `band` (on by default, drawn when `value2` has a field): between `value` and `value2`, shaded
  `up` (default `#0E9F84`) where the first is above and `down` (default `#E23D4F`) where it is
  below, split exactly at the crossings, at `opacity` (default 30 %); `value2` is drawn as a
  thinner, lighter line.
- `threshold`: `show`, `value`, `side` (`above`, `below`), `color`: the area between the line and
  the value on that side is shaded at 25 %, split at the crossings, with a dashed line and its
  value. Since 1.0.7.0 `threshold2` and `threshold3` (Second threshold, Third threshold; layout
  keys `threshold2`, `thresholdValue2`, `thresholdSide2`, `thresholdColor2` and the same with 3;
  default colours `#BF8700` and `#1C8FCC`) add a second and a third, each shaded and drawn the
  same way, in order.
- `zones` (since 2.3.0.0, G1301; Colored zones, Zones colorées; the Scatter+'s twin files, "Threshold zones" above): up to four bands behind the
  curve, each `on` (`values`: between two values, the whole width; `axis`: between two dates or two values of the axis, the whole
  height), `from`, `to` (texts: a number with a point or a comma, a date as `2025-03-01`, a category's name; in either order; one left empty is the edge
  of the plot), `name`, `color`, `opacity` (0–50 %, 15 when unset, so that the lines are seen over it). `on1`, `from1`… `opacity4`; layout keys
  `zoneOn1`… A threshold shades what a line has beyond it; a zone is there whatever the line does. The value axis reaches the zones' values. A dashed line at each
  end inside the plot and the name, where no line crosses it, tell a zone without its colour. An end that says nothing, or a zone outside
  the plot, is said under the drawing ("Zones not drawn: 1"). The dates are instants: a zone to `2025-03-31` ends as that day begins.
- `rule`: `mode` (`none`, `above`, `below` a value), `value`, `color`: the stretches of a line
  beyond the value take the rule's colour, split exactly where the line crosses it. Since
  1.0.7.0 `rule2` and `rule3` (Second color rule, Third color rule; layout keys `colorRule2`,
  `ruleValue2`, `ruleColor2` and the same with 3; default colours `#BF8700` and `#1C8FCC`): the
  line is split where it crosses any rule's value, and each stretch takes the colour of the first
  rule (in order) its middle meets, else its series' colour.
- `forecast`: `from`, an ISO date or `today` (the host's date, midnight UTC; in BIcraft the
  snapshot's preview date): on a date axis, the lines are dashed (6 on, 4 off) from that date,
  with a dashed vertical mark and the word `Forecast` / `Prévision`. A date outside the data or
  not a date draws no forecast. Since 1.0.11.0 `color` sets the vertical mark's colour (the
  look's axis ink by default).
- Since 1.0.11.0: `valueAxis` `gridlineShow`, `gridlineColor`, `gridlineThickness`,
  `gridlineStyle` and `axisColor` (the baseline and its ticks); `plotArea` `color`,
  `transparency`.
- `labels`: `mode` `last` (default), `minmax` (the highest above, the lowest below), `all` (at
  most 60 a series, else none), `none`; `fontSize`; `endLabels` (on by default): with several
  series, each name is written at the end of its line (spread at least the name size apart),
  instead of the legend (`legend.show` when `endLabels` is off).
- **One series in color** (G1216, 2026-12-30; Une série en couleur, les autres en gris): `lines.story`, off by default (layout
  key `story`), with two series or more. The series in colour is the one `lines.emphasize` names, else the one `style.focus` names, else the one that
  changed most from its first value to its last (the first of equals), and then a line over the plot says so: "Bikes
  changed most: from 41 to 84". A name that is no series says that too. The one in colour takes the look's first colour, a
  line 1.4 times the width, drawn over the others, a dot at its end and its name in bold; the others take the
  greys of [Bold](visual-look.md#presets), by the same function (`Look::led_at`, `ledAt`), whatever the preset: one grey for all, at least
  3:1, where their names stand at the lines' ends, and those names the text colour. A series with a colour of its own
  (`seriesColors`) keeps it. Without names at the line ends neighbours take greys far apart, as under Bold, for the legend to tell them. In high contrast
  the one in colour is the solid line.
- **Notes on the curve** (G1216; Notes sur la courbe): `notes.at1`, `text1` to `at3`, `text3` (layout keys `note1At`,
  `note1Text`…), typed by the author: a date, a number or a category's name, and a text of up to 200 characters; and the
  role `note` (Measure, one field), whose text is written at its own row's point. A typed note goes on the series in
  colour (the first series without one), at its nearest point for a date between two. A note takes up to three lines of 150 px,
  joined to its point by a thin line, over it or under it at the first place that no line, no label and no other note
  crosses (`crates/render/src/chart_pack/story.rs` `write_notes`); without such a place it stands on a plate of the surface's colour at
  the plot's edge. At most 12 are written; the others are counted ("Notes not written: 3"), as is a note whose date is not in the
  data ("Notes outside the data: 1").
- **Events** (G1241, 2026-12-30; Événements; since 2.1.0.0): what happened that day, over the lines. The role `events` takes one text
  measure, because Power BI gives a visual one query: a table of events beside the values would repeat them. Its text holds one event
  a line, the fields apart by tabs: title, start, end, kind, detail, link (dates in ISO, a time when it has one). A plain text is the title of
  an event at its row's own axis value, so `SELECTEDVALUE(Events[Title])` does too. An event with its own date
  stands there on a date axis whatever row gives it, and is read once whatever the series; one of another time than the lines show is
  left out; one after the last date and before the next would come stands at the last. On another axis it stands at its row's value, and
  one with an end is a band over the neighbouring values that give it. A row that holds events alone is no point: it neither breaks a
  line nor stretches the axis.
  - **Drawn** behind the lines: a mark in a strip of 20 px over the plot (over the plot's top in a visual under 140 px high), a thin
    line down to the axis, a neutral band (10 %) up to an end; bands that overlap are one shade. Marks nearer than 18 px are one, with
    their number. Titles stand beside single marks where there is room (`events.titles`, on by default, layout key `eventTitles`), so a
    page on paper names them. Inks are the look's: texts at 4.5:1, no meaning by colour.
  - **Read** by a tooltip (title, date, kind, detail, link; the first 10 of several, then "and 6 more"), by the keyboard and by a screen
    reader, as a point is. A mark selects nothing. A click or Enter opens an `http` or `https` link (`host.launchUrl` in Power BI;
    Ctrl+click while editing in BIcraft).
  - **The measure** is written by `visual.set_events` (`crates/engine/src/chart_events.rs`), hidden, in the table of the events, with
    the annotation `BIcraft_Events`. On an axis of dates it gives every event at the first date shown, the first
    of those that a filter of the visual keeps; on another axis each value gives the events of its days. Filters, relationships and roles apply
    as to any table: an event they hide is neither in a number nor in exported data.
  - **Added from the chart** by `visual.add_event`: a row of the entered table the events come from, else of a new one ("Events", its name and its columns' in the language of the model).
    Refused, with the reason, when the table is loaded from a source.
  - **Corrected or taken away from its mark** by `visual.edit_event` and `visual.remove_event`, which name the event by its title, and by its day
    when several have that title: the row of the same table, so every visual that shows it follows.
  - **A level of a hierarchy** on the axis stands for its column; one of a date's own hierarchy, for the date. Events stay at the level of the field: they do not follow a reader's drill.
- **Words kept clear** (G1216, by default since version 2.0.0.0; a report that holds an earlier version keeps its drawing, [visual-look.md](visual-look.md)): the last value is written after its series' name at the line's end, where the two
  take at most a third of the width, and at its point otherwise; names that have no room one under the other are left out and counted
  ("Names not written: 4"), the series in colour and the largest last values first; the word Forecast is whole, at the left of
  its line when the right has no room; a threshold's value, the word Forecast and the value labels take the first place that no line
  crosses. Labels stand 2 px further from their points, 5 px with markers.
- Hits: each point up to 3,000 in all, on its marker or an invisible 4 px circle; past that,
  each line is one target that selects every row of its series. A point's tooltip gives its axis,
  series and values.
- Highlights: the lines are muted and the highlighted values drawn over them in full colour;
  points without a highlighted value are dimmed. Since 1.0.1.0 a highlighted point with no
  highlighted neighbour is drawn as a dot (as a lone point of the line is; without markers),
  where 1.0.0.0 drew nothing for it ("Seen in Desktop").

Both new visuals share the kit's `dashes` (dashed polylines as `line` primitives, at most 4,000
dashes) and `compact` (thousands, millions, billions with the culture's suffixes); `base.ts` draws the `path` primitive as an SVG
polyline since that release, so the other five were rebuilt as 1.3.1.0 (the calendar's month
outlines, `path` primitives, now show in Power BI too); the Sankey, Marimekko, org chart and Venn
are 1.3.2.0 since, for their label size ("Seen in Desktop").

### Map

`bicraftMap5C8E1A3D7F9B2C4E6A8D0F1B` (display name BIcraft Map, 2.0.0.0, 2026-12-30, [G1263](../gaps-open.md#g1263-bicraft-map-2026-12-30)): one map whose style is a setting. Our own drawing; no
other map product was looked at or copied.

- **Roles** (one field each but the last two): `location`, `latitude`, `longitude`, `destination`, `legend` (Grouping), `value` (Measure), `within` (Grouping, "Country, region": up to three fields that say where the location is, the widest first, as a hierarchy's upper levels), `tooltips` (up to 10). `location`, or
  `latitude` and `longitude`, is needed: the landing page names the one that is missing. Categories in that order (top 30,000). `privileges` is empty: no web access.
- **Input**: `{rows: [[location, latitude, longitude, destination, legend, value]…], names, formats, meanings, options, view}`: `meanings` the columns' data categories (Power BI gives them in the
  column's `type.geography`), `view` the reader's (`[x, y, side]`, absent: the view that fits the data). A role without a field has an empty name.
- **Styles** (`map.style`, the option `mapStyle`): `light`, `flows`, `areas`, `density`. Each is one arm of a `match`; the places, the frame, the land, the words and the legend are shared, so that another
  style (a land of points, a tilted map) is one more arm.
- **What it carries** (`map_data.rs`, `map_data.ts`): Natural Earth's outlines and names, from the files of [maps.md](maps.md), made lighter once per process, never a file of its own. The world from its
  1:110m countries; under 70° of longitude, countries and regions from the 1:10m borders of the regions, each border shared by both sides, moved by 0.04° at most, islands under 0.01 square degree left out. A country's
  outline is the borders that only one of its regions has. Whole hundredths of a degree, five bits a letter (as source maps do), and the names as they are matched. The text is 3.4 MB and packs to 1.7 MB:
  the towns 715 KB of it, the postal codes 380 KB, names and borders of regions 300 KB and 230 KB, the 1:110m countries 27 KB. The renderer reads the same whole numbers, so both draw the same.
- **Places**: as the native map ([maps.md](maps.md#which-place-a-name-means)): `map_places.ts` is the twin of `places.rs`. In which regions each town and region lies is worked out when the text is written, so the visual needs no
  test of a point in an outline. GeoNames' smaller towns and the [postal codes](maps.md#smaller-towns-and-postal-codes) are carried too, the codes read at the first text that may be one. They are texts of their own in `map_data.ts`, in letters of one byte (a wider one is `~` and its code): a browser reads those in half the time. A town is looked for in its text, and the names are indexed
  from the twenty-fifth on. The legend beside a location settles namesakes when it holds countries or states. Locations on no place are counted and named under the map
  (three names, ten in `report.render`'s note), as are those that could be another place, those several places have, and a department's number without its country.
- **Outlines of one's own** (`map.outlines`, a text `shape_map.set_map` writes from a TopoJSON or GeoJSON file in longitudes and latitudes; `map_outlines.rs`, read by `map_own.rs` and its twin `map_own.ts`): `[[names, longitude, latitude, letters], …]`, in thousandths of a degree, the
  letters of each outer ring as those of the borders above. The points go on the finest grid that leaves 60,000 of them and 600 KB at most: neighbours keep one border. A location is then one of these areas, by any of its names without case or accent, or is not found; the areas are drawn over the
  countries, the largest first, coloured by the Colored areas style, as land under bubbles and flows, not under a density. The view goes down to 0.4° instead of 8°. On a plan other than Mercator's they are drawn to a hundredth of a degree.
- **On a land of one's own colour** (`over_land`): dark under a light theme, or the other way round, the names, their halo, the scales, the bubbles' opacity and the buttons take the inks of that land; the title and the legend stay on the visual's ground.
- **Frame**: Web Mercator, latitudes within 85°; sine and logarithm are our own series, computed alike by both languages. The view is the shortest stretch of the globe that holds the data, at least 8° wide, so data around the Pacific
  has the Pacific in its middle. Land is cut at the map's edges and at half a turn from its centre; no border is drawn along the 180th meridian, which the lands cut there pass by 0.6 px so that no line shows.
- **Plan and centre** (since 2026-12-30, [G1279](../history/gaps-done.md#g1279-bicraft-map-the-plan-of-the-world-and-its-centre-2026-12-30-closed-2027-01-01)): `map.plan` (`mapPlan`): `mercator` (the default), `equalEarth`, `naturalEarth`, `globe`; `map.center` (`mapCenter`): `auto` (the default: as above),
  `data` (the largest empty span at the edges even when the data is all round the world), `africa` (11° E, so that the cut is in the Bering Strait), `americas` (90° W), `pacific` (150° E, cut in the Atlantic), `custom` with `map.centerLongitude` (which alone means `custom`);
  `map.centerLatitude` for the globe. Without a plan or a centre the map is drawn as before, equal to the byte; with one, by `map_plan.rs` and its twin `map_plan.ts`:
  - **Formulas**, from their publications: Equal Earth (Šavrič, Patterson, Jenny, 2019, [doi:10.1080/13658816.2018.1504949](https://doi.org/10.1080/13658816.2018.1504949)), Natural Earth by its polynomial (Šavrič, Jenny, Patterson, Petrovič, Hurni, 2011,
    [doi:10.1559/15230406384363](https://doi.org/10.1559/15230406384363)), orthographic (Snyder, USGS Professional Paper 1395, 1987, chapter 20). Each plan is a table by hundredths of a degree of latitude, written once, read both ways.
  - **A view turns the world**: its centre is always the middle meridian, and the world is cut half a turn away; `y` is half a turn less the height on the plan (on the globe, less the latitude), `side` the length of the equator in pixels, and `view.plan` names the plan unless it is
    Mercator's. A centre is the middle of the first view, which still holds all the data; a globe is seen whole.
  - **Outlines** are cut in degrees at the new edge and closed along it (on the globe, along its circle); edges over 3° are drawn in pieces, since they are curves. Both sides of the 180th meridian go 0.6 pixel over it, so that no line shows through Russia, Fiji or Antarctica.
  - **Flows** take the shortest way over the earth, in 32 pieces, and go on from the other edge; on Mercator's plan they keep their curve. **Density**: its cells are of the page, so on Equal Earth each stands for the same surface of the earth.
  - Round worlds have an outline, and their sea is inside it. Flows, tiles, dots and the halo are cut at it; a bubble whose centre is in sight may go over it. On the globe, marks on the far side are counted ("On the far side of the globe: 7").
  - `map.fairAreas`: the switch "Compare areas fairly" of Power BI's pane, there when areas are coloured on Mercator's plan; the visual turns it into the plan. BIcraft's pane has a button that sets the plan.
- **Light**: rows of one place (and legend) are one bubble, its area as the value, the 2,000 largest; the names of the largest, on the first free side that is nearer to no other bubble, else in the bubble where it fits, else on the side that is the most clearly its own. **Flows**: 500 at most, a curve bent by a fifth of its length to the left of its
  direction, so that both ways are apart; 14 pieces turn from the origin's colour to the destination's. **Coloured areas**: five steps of as many places each (equal values together); the name and value where the outline holds them, in the
  ink that reads best; a town or a place without an outline is a point. A level of regions draws all the regions of its countries.
- **Density** (`density.*`, since 2026-12-31 in place of one style of hexagons, `byValue` gone; `map_density.rs` and its twin `map_density.ts`): `look` (`densityLook`): `tiles` (the default: a report saved without it opens so), `dots`, `halo`.
  - **Cells**: hexagons of the page, anchored to the world so that moving keeps them; radius `size` (`hexSize`), else an 85th of the smaller side (3 to 9 px) for tiles and a 58th (4 to 14 px) for the others, larger where over 20,000 would be in sight. Each point goes to one cell, so the cells' sum is the data's; a cell cut by the edge of the map says its whole value.
  - **Tiles**: a cell is land when two of its five points (the centre, half a radius on each side) are in an outline. A country none of whose outlines takes a cell has the one its label is in (not south of 45° S, where nobody lives). A point at sea goes to the nearest tile of land at most three cells away, else its own cell is a tile. A tile takes 88 % of
    its cell; the empty ones are one primitive (`bands`). No coast or border is drawn. The colour is the value's rank among the tiles.
  - **Dots**: the largest has a radius of half the step less 0.6 px, so two are 1.2 px apart at least; the area is the value's part of the greatest, 1.1 px of radius at least; the shade is the square root of that part.
  - **Halo**: the values spread by three box averages both ways, `reach` (`haloReach`, else a 17th of the smaller side, 10 to 60 px) from each point, drawn as some sixty filled outlines at levels in the square of their place on the scale, closer where it is pale, the lowest fading into the land, cut together at the outlines of the lands. A point at sea is put in its cell on the coast; where no land is drawn within two cells
    the halo of its cell is whole. The lowest level is under the smallest point alone. The legend's values are those of a surface as large as a cell. The cells take the pointer and the focus, unseen.
  - **Colours**: `ramp` (`densityRamp`): `theme` (six tones of `map.color`), `two`, `warm`, `safe`, `custom` with `low`, `middle`, `high` (one of them set alone means `custom`); on a dark ground the greatest value is the lightest. `steps` (`densitySteps`) from 2 to 9, else continuous, the legend then telling up to five values in their colours. Tiles take steps of as many tiles each.
  - A visual identity gives these marks its colours, and neither its patterns nor its outlines: the shade is the value and the gap is what parts them.
- **`bands`**, a primitive for shapes of many outlines: `{t: "bands", bands: [{fill, rings}], clip}`, painted in order by the even-odd rule and cut together at `clip` (non-zero) when it has outlines. One vector path a band in a PDF and in SVG.
- **Moves**: the place under the pointer stays under it, to the edge of a globe (`Pose::showing`, which solves for the globe's middle with the north up); the wheel and two fingers around the pointer, a drag, `+`, `-`, `0`, Shift and the arrows, and labelled buttons (`map_moves.ts`; `crates/ui/src/map_moves.rs` in the app, where a drag moves the map in Reading view and focus mode).
  Between the whole world and 400,000 pixels around it. The layout gives the view it drew (`view`: `x`, `y` in ten-millionths of the world's square, `side` in pixels, `least`, `most`, `area`, `whole`); the app keeps it as a scroll position and an export
  shows it; nothing is written to the report.
- **High contrast**: areas and their legend by hatching, the density by the size of its cells (empty tiles are outlines, the halo is its cells), groups by shape. Read from right to left, the legend changes sides and the map stays.
- **In a visual identity** (2.1.0.0, [visual-identity.md](visual-identity.md#on-a-map)): title, values, names, ground, outline, colours, patterns and what stands out.

### Ring

`bicraftRing3A7C5E9B1D8F2A6C4E0B7D` (display name BIcraft Ring, 2.1.0.0, 2026-12-30, [G1287](../gaps-open.md#g1287-bicraft-ring-2026-12-30)): each category's share of a total, as a ring or a pie. Our own drawing.

- **Roles** (one field each): `category` (Grouping) and `value` (Measure), both needed, `around` and `multiples` (Grouping), and `tooltips` (up to 10). Categories: the top 30,000.
- **Input**: `{rows: [[category, value, around, multiples]…], names, formats, options, fills}`. The rows of one category are added up. Values below zero are left out and counted under the drawing; a part without a value above zero is not drawn.
- **Parts**: the largest first (`ring.sort`: `largest`) or in the data's order (`data`), clockwise from `ring.startAngle` (degrees from the top). Past `ring.maxParts` (2 to 24, 8 by default) the smallest are one part, "Other (n)",
  in grey, always the last: a click on it selects the rows of all its categories (the hit's `rows`, the largest first), and its tooltip gives its sum, its share and its five largest categories. Every share is of the whole.
- **Shape**: `ring.innerRadius` in percent of the radius (0: a pie; 62 by default, 95 at most), `ring.gap` in pixels between two parts, the same at both radii, `ring.corner` in percent of what there is room for (100: half circles). Gap, corners and an
  outline are taken from the part itself, so none goes over its neighbour; a part too small for the gap keeps a third of its angle. A single part is the whole ring: its points are the outer circle, then from `hole` on those of the hole, two outlines that no edge joins. An angle's sine and cosine are the series of the gauge (`arcs.ts`), so both drawers agree to the last bit.
- **Labels** (`labels.place`): `outside`, each at the end of a line, the figures of a side in one column and the names beside them, the lines pushed apart and the smallest parts' left out where the height is short; `inside`, the figure in the part when its four
  corners are in it, the names in the legend; `legend`, names and figures there. `outside` turns into `legend` where the names would leave the ring less than half its size. `labels.figures`: `share`, `value`, `both` or `none`; `labels.names` on or off.
  A share under 1 % has one decimal, so that a small part is not said to be 0 %.
- **A ring around the ring** (`around`): each part is split by the second field, in a ring around it that takes the outer 44 % of the band, a gap between the two. The parts of a category stand over it, the largest first, past `ring.maxParts` one Other, in
  shades of its colour towards the ground. The hole is 40 % without the setting. Beside the ring the outer parts are named, and the legend has the categories with their figures; `inside` writes the figures in both rings, `legend` the categories alone.
  The tooltip of an outer part gives its category, its own name, its sum and its share of the whole; a click selects its rows, one on an inner part those of the category.
- **Small multiples** (`multiples`): a ring for each value, in the order of the data, in the grid of the Gauge / KPI+ ([waterfall-gauge.md](waterfall-gauge.md)); what has no room scrolls. Order, colours, Other and the legend are those of all the rows together, so a category keeps its
  place and its colour in every ring. Each has its name over it, its figures in the parts and its own total in the middle; its shares are of its own total.
- **Middle** (`middle.show`): the total in the measure's format with the measure's name under it, or the share of the largest part with its name (`middle.figure`: `total`, `largest`); `middle.text` replaces the name. Under another visual's selection it is the
  total of what is highlighted. Left out where the hole has no room for 9 px.
- **Highlights**: each part dimmed, its highlighted part over it from its start. **High contrast**: parts by hatching. Read from right to left the legend changes sides and the parts still go clockwise.
- **Colours**: `colors.part1` to `part8`, `colors.default` for all, which a measure's rule may give row by row.

## Units of an axis

Since 2.5.0.0 a number that a visual writes short or on an axis keeps what its measure's format string says of it, in the Scatter+, the Line / Area+, the Waterfall+, the Gauge / KPI+, the Ring, the table, the Card, and the bullet, box plot,
dumbbell and histogram ([bicraft-visuals.md](bicraft-visuals.md)). `FormatUnit` in `crates/render/src/fmt.rs`, its twin in `spec_visual/spec.ts`; the shape of a format string is `vb::shape` in `crates/locale`, `shapeOf` in `visual_runtime/format.ts`.

- **Kept**: the currency or a unit of four letters at most, on the side the format writes it (`$100K`, `1.2M €`, `15 kg`), the sign of a negative number first; a percentage in percent, with the decimals the step of the axis asks for; a format in thousands (`#,0,K`) in thousands.
  The signs of a growth (`+0%;-0%`) and a longer text stay with the whole figures. A date format, a scientific one and one that writes between the digits give nothing.
- **Display units** of a text card apply to amounts alone: under Millions a share stays a share (`13.4%`), with the decimals of the card.
  Under None the number is written whole with its currency, and without a unit of letters (`GWh`): that is how a narrow visual drops it.
- The axis of a Histogram's counts has no unit. Two measures on one axis: the first one's.
- A visual of an earlier version draws its numbers as it did.

## In a small place (G1016)

Since 2026-12-28 each visual gives way as its place gets smaller: axis titles, the legend's row, the axes' values and names,
the marks' values, then the items, which are counted. The order and the thresholds are in
[render.md](../dev/render.md#in-a-small-place). Also since then:

- **Organization chart**: a box's texts end over its collapse button, which hid the value under the name; a tree that moves
  has boxes a few pixels higher for it.
- **Scatter+**: a point's label goes to the side free of other points; where neither is, it is read on a plate of the
  surface's colour (opacity 0.9). One that would lie over a label placed before is left out, one over a quadrant's share
  goes a line down or up.
- **Line / Area+**: under 150 px in width the series are named by the legend, not at their lines' ends; those names take at
  most 30 % of the width.
- **Sankey**: a column's names are given the room of five letters at least (at most 40 % of the width a side).

## What is not drawn (G462)

Since 2026-12-24 (org chart, Venn and Sankey 1.4.11.0, Marimekko 1.3.19.0, calendar 1.3.17.0, Scatter+ 1.0.17.0,
Line / Area+ 1.0.18.0) a visual that leaves data out says so on a line under its drawing, and its totals and shares
are of all the data. Each limit, what happens past it and the words are in
[render.md](../dev/render.md#limits-of-bicrafts-own-visuals).

- **The input.** Every layout may be given `unread`, `{"all": n}`: the rows are the first ones of `n`, or of a number
  nobody told (`null`). BIcraft writes it from the result's row count, the packaged visual from the data view's
  `metadata.segment`, which Power BI sets when it holds more rows than it gave (Microsoft Learn,
  [Fetch more data](https://learn.microsoft.com/power-bi/developer/visuals/fetch-more-data)).
- **The line.** The layout is drawn once; when it left something out, it is drawn again 14 px lower in height and the
  sentences, in the visual's language and joined with `·`, go in the strip that frees. When they do not fit in the width,
  their numbers alone do; a visual under 72 px keeps its drawing and has no line. A visual that leaves nothing out draws what the version
  before drew.
- **Other.** The last place of a legend or an axis is the sum of what has none, in a grey of the look, named Other in the
  visual's language. It is not selectable by a colour option, and its marks carry the rows they add up.

## Format panes against Power BI's own (G151)

Since 2026-12-28 (org chart, Venn and Sankey 1.4.12.0) these three take the Outline card of the Marimekko and the
Waterfall+ (`outline.show`, `color`, `width`; off by default): a border on the org chart's boxes, in place of their
hairline, on the Venn's sets and on the bars of its combination matrix, and on the Sankey's nodes. The Marimekko
1.3.20.0, calendar 1.3.18.0, Scatter+ 1.0.18.0 and Line / Area+ 1.0.19.0 change only in what they bundle.

Since the versions of 2026-12-23's second step (Venn and Sankey 1.4.10.0, Marimekko 1.3.18.0, calendar
1.3.16.0, Scatter+ 1.0.16.0, Line / Area+ 1.0.17.0) the legends of the Venn diagram, Marimekko, calendar,
Scatter+ and Line / Area+ take a title and the visual's left or right side
([bicraft-visuals-format-gaps.md](bicraft-visuals-format-gaps.md#legends-and-the-card-the-slicer-and-the-matrix-second-step);
the Sankey changes only in what it bundles). A visual with a Tooltips well names it in `tooltips.roles` of its
capabilities, so that Power BI ties the well to the default tooltip and offers a report page in its place
(Microsoft Learn, "Add tooltips to Power BI custom visuals").

Since 2026-12-23 the Marimekko and the Line / Area+ take axis titles (the X axis and Y axis cards' Title
switch: the fields' names, the value's above the plot and the category's at its foot, as the
Waterfall+), and the calendar `legend.position` (`Top` or `Bottom`, the default) and the Data labels
card, which writes each day's value in its cell where it fits (off by default). The state of every
visual is in [bicraft-visuals-format-gaps.md](bicraft-visuals-format-gaps.md) "State on 2026-12-23".

Since 2026-12-03 every colour these visuals draw from a fixed ink can be set in the format pane;
the Waterfall+ and Gauge / KPI+ are in [waterfall-gauge.md](waterfall-gauge.md). Each new
property defaults to the ink drawn before (no golden case moved), is read the same by the
TypeScript visual and the renderer, and is stored in the visual's PBIR `objects`. Where a card
has the same purpose as one of Power BI's own visuals (scatter, line, 100 % stacked column), the
object and property names are Power BI's (`valueAxis.gridlineShow`, `gridlineColor`,
`gridlineThickness`, `gridlineStyle`, `plotArea.color`, `transparency`), from the public report
theme schema; the labels are ours. Desktop's General card (title, subtitle, background, border,
shadow, padding, the tooltip switch) wraps every custom visual, so no pack visual repeats it. The
text cards (labels, axes, legend: font, colour, size, units, decimals) are there since G119. No
Since G151 (2026-12-03) some colours bind to a measure (fx), row by row: the Scatter+'s marker colour,
the Marimekko's default colour, the Waterfall+'s rise and fall and the Gauge / KPI+'s good and bad
([waterfall-gauge.md](waterfall-gauge.md)), the bullet's way ([bicraft-visuals.md](bicraft-visuals.md)
"Bullet chart"): a rule on a data view wildcard, evaluated by the engine (`data.row_colors`) and
read by the visual from the first category's `objects`, BIcraft's reading of the public custom
visuals API, not yet observed in Desktop. The engine's snapshot lists the bound ones as
`chart_pack.rules`; BIcraft's Format pane has a Bind to a measure list under each. "Left out" says why.

BIcraft's own Format pane shows the same cards: the snapshot's `chart_pack.cards` carries each
object of the visual's capabilities with its properties, the control each takes (`color`,
`bool`, `number`, `size`, `font`, `units`, `choice` with its items, `text`) and their English
and French names, and the app's Format tab draws them as Visual cards whose controls each run
one `visual.format` (Default, or an empty box, removes the property).

| Visual | Card | Property | State |
|---|---|---|---|
| Scatter+ | Markers | border colour | added (`borderColor`) |
| Scatter+ | Markers | colour, fx | added (1.0.11.0): `color`, one colour for every group, bound to a measure row by row |
| Scatter+ | Density | colour | added (`color`, the cells' shades mixed from it) |
| Scatter+ | Marginal distributions | colour | added (`color`) |
| Scatter+ | Trend line | colour | added (`color`, line and R² text) |
| Scatter+ | Trend line | width, style | left out: not relevant, one thin fit line |
| Scatter+ | Quadrants | line colour | added (`lineColor`) |
| Scatter+ | Y axis | gridlines (show, colour, width, style), axis line colour | added (both directions) |
| Scatter+ | X axis | range, label font | there |
| Scatter+ | Plot area | background, transparency | added |
| Scatter+ | Outline | all | left out: the marker border already outlines each point |
| Scatter+ | Wells | tooltips | added (1.0.10.0): measures after a point's own lines, not on a density cell |
| Scatter+ | Wells | play axis | left out: not relevant, the pack draws one frame |
| Scatter+ | Wells | target, min / max | left out: no meaningful goal |
| Line / Area+ | Forecast | line colour | added (`color`) |
| Line / Area+ | Y axis | gridlines, axis line colour | added |
| Line / Area+ | Plot area | background, transparency | added |
| Line / Area+ | Threshold (three) | value, side, colour | there (the goal lines of a line chart) |
| Line / Area+ | Lines, series colours, area, band, rules | colours, widths | there |
| Line / Area+ | Outline | all | left out: not relevant, lines and areas have no edge to draw |
| Line / Area+ | Wells | tooltips | added (1.0.12.0): measures after a point's own lines, not on a whole line's target |
| Line / Area+ | Wells | secondary y axis | left out: the second value draws the band, a second scale is not drawn |
| Marimekko | Y axis | gridlines, axis line colour | added (a new `valueAxis` card, with the y text card) |
| Marimekko | Plot area | background, transparency | added |
| Marimekko | Outline | show, colour, width | added (each segment) |
| Marimekko | Colours, data labels, legend, columns | all | there |
| Marimekko | Colours | default colour, fx | added (1.3.13.0): `default`, bound to a measure on each segment's first row |
| Marimekko | Wells | tooltips | added (1.3.12.0): measures after a segment's own lines (as the 100 % stacked column's well) |
| Marimekko | Wells | target | left out: no meaningful goal, the columns always fill 100 % |
| Org chart | Tree | button colour, button sign colour | added (`buttonColor`, `buttonSign`) |
| Org chart | Connector lines | colour, width | added (new `links` card) |
| Org chart | Nodes | colour, text colour, size, values | there |
| Org chart | Outline | show, colour, width | added (1.4.12.0): each box |
| Org chart | Axes, gridlines, legend | all | left out: not relevant, no axes or series |
| Org chart | Wells | tooltips | left out: no comparable built-in visual has the well; a node shows its own fields |
| Org chart | Wells | target | left out: no meaningful goal |
| Calendar | Colours | line between months | added (`monthEdge`, Modern and Bold) |
| Calendar | Colours | lowest, highest, day without data | there |
| Calendar | Axes, gridlines, outline | all | left out: not relevant, the cells are the grid |
| Calendar | Wells | tooltips | left out: no comparable built-in visual has the well |
| Calendar | Wells | target | left out: no meaningful goal |
| Venn | Sets | combination bars, dots of the sets left out | added (`comboColor`, `emptyDotColor`, the matrix of five sets or more) |
| Venn | Sets | four set colours | there |
| Venn | Outline | show, colour, width | added (1.4.12.0): each set, the bars of the matrix |
| Venn | Axes, gridlines | all | left out: not relevant, no axes |
| Venn | Wells | tooltips | left out: no comparable built-in visual, and a region is no row a measure could be read at |
| Venn | Wells | target | left out: no meaningful goal |
| Sankey | Node colours, links | every node, link colour and opacity | there (nothing new: no fixed ink left) |
| Sankey | Outline | show, colour, width | added (1.4.12.0): each node |
| Sankey | Labels | halo behind the labels | left out: it takes the page surface so labels read over ribbons |
| Sankey | Wells | tooltips | left out: no comparable built-in visual, and a node or ribbon sums several rows |
| Sankey | Wells | target | left out: no meaningful goal |

## Checks

- 2026-12-23 (G109, org chart 1.4.9.0, Marimekko 1.3.17.0): golden cases `org_spread`,
  `org_picture_urls`, `org_moves`, `org_moves_moved_fr`, `org_moves_end`, `org_moves_rtl`,
  `org_moves_ltr_minimal`, `org_moves_in_a_file`, `org_whole` and `mekko_twenty_colors`; the cases
  that moved: `org_wide` (forty nodes in 420 px: too small to be read, now moved), and `org_images` and
  `org_images_bold_ltr` in their hits only (`picture`). `look_minimal_tests.rs` lays trees out with
  `whole`: Minimal still draws what it drew. In the renderer (`chart_pack_org_tests.rs`): even gaps
  between two large subtrees, no overlap over 118 random trees, every node of a tree reached whole
  along its bars and nothing drawn outside, pictures drawn round on a page and in a PDF, broken ones
  not, the pixel budget. `tests/fuzz_smoke.rs`, `org_pictures`: 2,400 mutated pictures and URLs. The
  packaged visual under Node: bars, wheel, drag, keys, button, the drag from right to left, nothing
  persisted. In the app: `tree_move_ui_tests.rs`. Not opened in Power BI Desktop.
- `crates/render/src/chart_pack_tests.rs`: the tidy tree's boxes never overlap and parents centre
  over their children, collapse and levels, cycles and repeated ids, Venn region counts and the
  fixed circles, Marimekko areas as shares of the whole, the calendar's days and French months,
  hostile input (odd JSON, extreme numbers and sizes, 20,000 rows) never panics and stays capped.
- `crates/render/src/chart_pack_tests.rs` also: compaction (6.5 units instead of 8 leaves, no
  overlap either way), the proportional Venn's radii and overlap area, the calendar's months
  only and Sunday-first rows; the Sankey's columns by longest path and heights by flow, ribbons
  of 34 points a piece inside the visual, no overlap in a column, cycles and self links left out with the
  note (EN, FR), a crossing removed by the sweeps, the options, and the caps under 20,000 rows.
- 2026-12-01 (G109): `venn_counts_each_region_and_keeps_the_four_largest_sets` (fifteen regions,
  red on 1.3.5.0, which drew three sets) and `venn_four_sets_draw_every_region_with_its_count_inside_it`
  (each region's point in exactly its ellipses, in the layout's units and on the drawn polygons,
  at four sizes and three presets; the ellipses independent of the counts);
  `calendar_week_ranges_and_fiscal_years` (two weeks of 14 days either week start, weeks over
  months, a July fiscal year of 366 days headed `FY2024` / `Ex. 2024` with July first, texts
  inside); 5 golden cases (`venn_four`, `venn_four_bold_fr`, `calendar_weeks`, `calendar_fiscal`,
  `calendar_fiscal_weeks_fr`), and `venn_more_fr` redrawn with four sets (listed in
  `look_minimal_tests.rs` as changed on purpose).
- 2026-12-03 (G151): nine golden cases copy existing ones with the new inks, gridlines and plot
  area set (`scatter_inks`, `scatter_inks_trend`, `scatter_inks_density`, `line_inks`,
  `mekko_inks`, `org_inks`, `org_inks_minimal`, `calendar_inks`, `venn_inks`), the TypeScript
  equal to the Rust under Node; `each_pack_ink_changes_the_drawing` (each ink absent from the
  copied case and drawn in its ink case, the gridline switch, gridline and link widths and the
  mixed density and histogram inks change the drawing) and
  `pack_format_inks_reach_the_layout_options` (`visual.format` on every new property reaches
  the snapshot's options), both seen red on the previous commit.
- 2026-12-03 (G151, fx): golden cases `scatter_fx` (one marker colour, a measure's colour on
  every fourth point) and `mekko_fx` (a default colour under a series colour, a segment's first
  row's colour, a malformed one ignored), the TypeScript equal to the Rust;
  `a_pack_colour_binds_to_a_measure` (BIcraft's Format pane: the Bind to a measure list writes
  the rule, the snapshot lists it in `chart_pack.rules`, Default removes it); seen failing before
  the engine, the renderer and the UI read them.
- `crates/engine/tests/report/chart_pack_tests.rs`: 46 golden layouts (since 1.0.3.0 three with
  date cells under their format strings; 9 of them Sankey's, one at a narrow 264 px). Since
  1.2.0.0 every Sankey case is checked in Rust and TypeScript for two ribbons sharing a slot of a
  node and for a ribbon crossing a node it does not end at or a column it skips without a
  waypoint, and the narrow case for whole labels and ribbons meeting their nodes' edges (both
  seen red on 1.1.0.0). Since 1.3.7.0 every Sankey case with labels is checked in Rust and
  TypeScript for a label box outside the visual, over another label, or over a ribbon without a
  halo, and the two-column crossing case for any halo at all (seen red on 1.3.6.0). Line / Area+
  1.0.7.0 adds `line_percent_fr`, `line_stacked_band`, `line_rules_thresholds` and
  `line_series_colors` (`line_stacked_lines_fr` and `line_stacked_area` now draw their bands) and
  the tests `stacked_to_100_percent_series_fill_the_axis`, `stacked_series_keep_their_band`,
  `several_thresholds_and_rules_each_draw` and `series_take_their_own_colours`, each seen red on
  1.0.6.0. The Rust layout is held to
  `chart_pack_golden.json` (`BICRAFT_BLESS=1` rewrites it); the TypeScript layouts, compiled by
  `bicraft_tsbuild`, run under Node when Node is on the PATH and must give the same primitives and
  hits (to 0.011 px); every text stays inside the visual. Each package's capabilities validate
  against `powerbi-visuals-api` 5.3.0's schema; each packaged visual runs under Node with a
  stand-in host and document (landing page, missing role message in French, points, tooltip,
  selection ids, dimming, context menu, high contrast, format pane cards, the organization
  chart's button collapsing a node and persisting `tree.toggled`, a Sankey node selecting its
  rows and a ribbon its own). In a report: `install` embeds
  each package once, `visual.add` places the visuals, the snapshot carries `chart_pack`,
  `report.render` and `report.export_pdf` report them `drawn`, `visual.format` options reach the
  layout, and packages, types and options survive PBIP and PBIX round trips.
- 2026-11-25: `sankey_node_colors`, `scatter_trend_labels`, `line_stacked_area` and
  `line_stacked_lines_fr`, with `sankey_node_colour_options_colour_nodes_and_their_links`,
  `the_trend_text_keeps_clear_of_the_point_labels` and
  `stacked_series_stand_on_the_ones_before_them` (each seen failing on the earlier version).
- Scatter+ and Line / Area+ (2026-11-24): 42 more golden cases (17 Scatter+: markers filled,
  bordered or both, density automatic and forced, French notes, histograms with the trend line,
  box strips with quadrants at averages and at values, top and selected labels, highlights over
  points and cells, Bold and dark looks, a single point; 25 Line / Area+: dates by month, day and
  hour, area, band on and off, threshold above and below, rule above and below, labels min-max and
  all, forecast from a date and from `today` in French, emphasis, legend instead of end labels,
  category, number and text axes, gaps, twelve series, highlights, Bold and Minimal looks).
  `chart_pack_tests.rs` in the renderer: every point drawn below the cap and the note past it,
  density cells counting every point, markers' fill and border, trend, quadrant shares and
  labels, band and threshold colours, the forecast's dashes, end labels, the hit and series caps,
  hostile cells (NaN, ±1e308, odd dates, odd options) leaving every coordinate finite. Under Node,
  a click on a Scatter+ point in the `selected` mode redraws it with that point's label.
  `own_visual_interactions_tests.rs` clicks, Ctrl+clicks, highlights, filters and bookmarks both
  as the other ten.

## Seen in Desktop

Power BI Desktop 2.159.1231.0 (2026-11-24) drew the four from a PBIX `bicraft` wrote, with their
tooltips, selection and cross-filtering, context menu, landing page, format pane cards (French)
and the org chart's collapse saved in `tree.toggled` and read back by BIcraft; the Venn circle
selected one row until 1.0.1.0, and the org chart and calendar were titled "Total" by the renderer
only ([community-visuals.md](../history/community-visuals.md#seen-in-desktop-215912310-2026-11-24) "Seen in Desktop"). High contrast
was not checked. A second run the same day (1.1.0.0) saw their roles in French in the Build pane
(Id, Id du parent, Étiquette, Valeur; Élément, Ensemble; Catégorie, Série, Valeur; Date, Valeur).

Version 1.0.2.0 in the same Desktop (2026-11-24), from a PBIX `bicraft` wrote with `tree.compact`,
`sets.proportional` (two sets), `columns.sort`, `columns.widthAxis`, `range.months` and
`range.sundayFirst` on: the compact org chart, the area-proportional Venn diagram, the Marimekko
with its widest column first and its width axis, and the calendar from January to June with
Sunday as the first row drew the same shapes as `bicraft-cli render` (month and day names in French);
the format pane showed the new options as toggles, on (Arbre compact; Surfaces selon les nombres
(deux ensembles); Les plus larges d'abord, Axe des largeurs; Seulement les mois avec des données,
Semaines commençant le dimanche). The Venn package exported by `bicraft-cli visual export` also
imported through Desktop's Import a visual from a file and drew its sets
([community-visuals.md](../dev/community-visuals.md) "Outside BIcraft").

The Sankey in Power BI Desktop 2.159.1231.0 (Store edition, French UI, 2026-11-24), from a PBIX
`bicraft` wrote with energy flows (Coal, Gas, Solar → Power → Industry, Homes; Gas → Heating →
Homes; Coal → Industry skipping the Power column) next to a built-in column chart, a page with a
cycle and a page of date nodes. Driven by input events through the WebView2 DevTools port; the
sandbox frame's DOM, the report view's tooltip and menu texts and screenshots were read.

- **Drawing.** Nodes, ribbons and labels as `bicraft-cli render` draws them, in the default theme's
  colours; the Coal → Industry ribbon passes behind the Power node (no dummy nodes, as above). On
  the cycle page the columns and ribbon thicknesses match the render and the note reads
  "2 liens en boucle non dessinés". Date nodes on a General Date column read `05/01/2026 00:00:00`
  at midnight, as Desktop's own table and slicer write the same values.
- **Tooltips.** A node gives its name ("Nœud Coal") and its sums, a ribbon its source, destination
  and weight with the weight's format string.
- **Selection.** A click on Power highlights in the column chart the rows it is in (Coal 120,
  Gas 80, Solar 30, Power 230); a background click clears; a bar of the column chart filters the
  Sankey (no `supportsHighlight`). Ctrl+click on Gas with Power selected toggled the shared row
  Gas → Power off (Gas 45 in the column chart): fixed in the runtime (`multiIds`, Gas 125 then;
  [community-visuals.md](../dev/community-visuals.md) "Interactions with built-in visuals").
- **Context menu and keyboard.** A right click opens Desktop's data point menu; with the focus on
  a ribbon, Enter selects it and Escape clears the selection.
- **Format pane.** The cards and options in French; the Couleur selon drop-down opens on Source,
  and choosing Destination redraws the ribbons in the destination's
  colour; Desktop's save writes `links.colorBy` and `bicraft-cli render` draws the saved file the same
  way. The Build pane's roles read Source, Destination, Poids.

The Sankey at 1.2.0.0 and 1.3.0.0 in the same Desktop, later on 2026-11-24, from a PBIX `bicraft`
wrote with links skipping one and two columns, Modern, Bold and Minimal, and visuals 220, 180 and
160 px wide or high:

- **Routing.** The waypoint routing draws as `bicraft-cli render` draws it: the skipping ribbons run
  beside the middle columns' nodes, never over them, each node's links in their own slots, and
  the last two columns' labels stay whole on the narrow visuals.
- **Label size.** Desktop's labels were 11 px under Modern where the renderer drew 12 px, so in
  the dense column the renderer left out a label ("Kappa") that Desktop kept. The four pack
  visuals read an unset `fontSize` as a fixed default (10 to 12 px) in the frame, while the
  renderer used the look's text size. Fixed in 1.3.2.0 (Sankey, Marimekko, org chart, Venn): an
  unset `fontSize` takes the look's text size in Power BI too, and the format pane shows that
  size (`the_packaged_visuals_run_under_node` compares the drawn sizes and the pane's value with
  the Rust layouts; seen failing first).
- **Interactions.** A ribbon's tooltip names its source, destination and weight; a click on a
  ribbon highlights the column chart's bar it is in (Power 133 of 153) and dims the others; a
  second click clears. The four pack visuals are highlighted by a selection elsewhere as
  [bicraft-visuals.md](bicraft-visuals.md) "Highlights" describes (the Venn filtered).

Not checked: high contrast, the landing page in Desktop, touch input; 1.3.2.0 itself was checked
by its tests, not yet in Desktop.

### Scatter+, Line / Area+, org chart and Marimekko 1.3.3.0 (2026-11-25)

Power BI Desktop 2.160.1151.0 (Store edition, French UI; the Store had updated it from
2.159.1231.0 on 2026-11-24), from a PBIX `bicraft` wrote: one page with Scatter+ (legend by
department), Line / Area+ (three series over dates), Waterfall+ and Gauge / KPI+ next to a
built-in column chart, bar chart, table and card; one page with each visual's options on
(marginal histograms and box strips, trend, quadrants, top labels, density; area, band,
threshold, forecast, rule, emphasis, markers; and the Waterfall+ and Gauge / KPI+ options of
[waterfall-gauge.md](waterfall-gauge.md)); and a page with the org chart left to right, the
Marimekko with `colors.series1`–`series3` set, a crowded slope chart and two dense dumbbells.
Driven through the WebView2 DevTools port as above.

- **Drawing.** Every visual of the three pages drew the same shapes, texts and colours as
  `bicraft-cli render` (Scatter+'s density cells, marginals, trend with R², quadrant shares and
  labels; Line / Area+'s band, threshold shading, dashed forecast with Prévision, rule colours,
  emphasis and end labels; the org chart's levels across with its buttons on the boxes' right
  edges; the Marimekko's series in the three set colours).
- **Tooltips.** A Scatter+ point gives its details, legend, x and y with their formats
  (`Total 40,0`, `ScoreSum 61,0`); a Line / Area+ point its date (`mardi 3 février 2026`), series
  and value.
- **Selection.** A click on a Scatter+ point or a Line / Area+ point cross-highlights the column
  and bar charts and filters the table and card to its row; the other BIcraft visuals are
  highlighted. A selection elsewhere (a table row, a column) dims the Scatter+ points without a
  highlighted value and mutes the lines.
- **Fixed.** A Scatter+ point dimmed by a highlight drew faded in Desktop (the SVG element's
  opacity fades its edge) but as a hollow ring in `report.render`, whose renderer drew a marker's
  edge at full opacity: a dimmed mark's edge now fades with it (`spec::decorated`, test
  `a_dimmed_mark_fades_its_edge_too`, seen failing first). A Line / Area+ point highlighted alone
  (a table row selected) was drawn by neither Desktop nor BIcraft (no segment to draw): 1.0.1.0
  draws it as a dot in both drawers (`line_highlight_of_a_lone_point_draws_a_dot` and the golden
  case `hl_linearea_lone`, both seen failing first).
- **Format pane.** Every card and option in French (Marqueurs, Densité, Distributions
  marginales, Courbe de tendance, Quadrants; Lignes, Aire, Bande entre les valeurs, Seuil, Règle
  de couleur, Prévision, Axes; the Style card with Moderne, Sobre, Affirmé). Set in Desktop and
  saved: Scatter+ density `on` and marginals `histogram`, Line / Area+ labels `minmax` and the
  Minimal preset; BIcraft read the saved options back and drew the file as Desktop did.
- **1.3.3.0.** The org chart left to right ("De gauche à droite" on in the Arbre card) and the
  Marimekko's colours (Série 1 to Série 6 in the Couleurs card) drew as `bicraft-cli render`; a click
  on Ivo's button collapsed it, and Desktop's save wrote `tree.toggled` `["e1"]` beside
  `tree.leftToRight`, which BIcraft read back and drew collapsed.
- **Dumbbell and slope (1.3.1.0).** The crowded slope chart's labels were spread with leader
  lines, as in `bicraft-cli render`. Thirteen rows of close start values in a 200 or 260 px visual:
  both drawers pushed the stacked labels up past the plot, over the legend and, in Desktop, out
  of the frame (clipped). Fixed in the dumbbell 1.3.2.0: labels that cannot fit inside the plot
  are left out ([bicraft-visuals.md](bicraft-visuals.md) "Dumbbell and slope chart").
- **Alike in both.** With top labels and the trend, the `R² = 0.xx` text could sit on a point's
  label (Eve at the plot's right edge); fixed in Scatter+ 1.0.1.0 ("Trend" above). High contrast
  was not checked.

The G110, G113, G115, G116 and G117 changes of 2026-11-25 (dumbbell 1.3.2.0, Sankey 1.3.4.0,
Scatter+ 1.0.1.0, Line / Area+ 1.0.2.0, Waterfall+ 1.0.1.0) were checked by their tests then, and
in Desktop on 2026-12-01 (below).

### The 2026-11-25 changes in Desktop (2026-12-01)

Power BI Desktop 2.160.1151.0 (Store edition, French UI), from a PBIX `bicraft` wrote with the
packages of this tree (dumbbell 1.3.6.0, Sankey 1.3.8.0, Scatter+ 1.0.4.0, Line / Area+ 1.0.5.0,
Waterfall+ 1.0.4.0, Spec 1.5.1.0), one page per visual, the golden cases' data in synthetic
tables; each page captured with `oracles/render-oracle/capture.ps1` and compared by eye with
`bicraft-cli render --lang fr-FR` of the same file. High contrast was not checked (it is a
Windows setting; switching it would disturb the machine's user).

- **Dumbbell (G110).** The thirteen close rows of `dumbbell_crowded` at 360 × 200 (Modern) and
  360 × 260 (Minimal with value chips), and the twenty rows of `dumbbell_overfull` at 360 × 200:
  the start labels that fit stay inside the plot with their leader lines and the others are
  left out, nothing is drawn above the plot or past the frame, in Desktop as in
  `bicraft-cli render` (same labels kept, same positions). Alike in both: at twenty rows the
  category names overlap each other (they are not thinned).
- **Sankey node colours (G113).** The ten links of `sankey_node_colors` with `colors.node1`
  `#112233` and `colors.node4` `#C00000` set through `visual.format`: Coal and Gas (the first and
  fourth nodes seen) drew in those colours with their links following them, the other nodes in
  the palette, in Desktop as in `bicraft-cli render`.
- **Scatter+ R² (G115).** The five points of `scatter_trend_labels` with the trend and the top
  five labelled: `R² = 1.00` sits at the plot's top right, clear of Eve's label at the right edge,
  in Desktop as in `bicraft-cli render`. Alike in both: the R² keeps a decimal point under the
  French UI, and Ann's label at the axes' corner touches the trend line.
- **Stacked Line / Area+ (G116).** The rows of `line_stacked_lines_fr` (three series over three
  months, B missing in February, C negative in January) as stacked lines with markers and every
  label, and as stacked areas with the lowest and highest labels: each series stands on the ones
  before it, its labels with its own values, B's missing month drawn straight across, the
  areas down to the series below, in Desktop as in `bicraft-cli render`.
- **Waterfall+ (G117).** `wf_thousands_fr`'s steps (1,200, −450, 300.5, format `#,0`) vertical:
  the axis reads `1 000` and `1 500` and the labels `+1 200` and `1 051`, grouped as the French
  UI groups digits; `wf_small_fall_horizontal`'s steps horizontal: the small fall's `-5` sits
  right of its bar, clear of its name, and the large fall's `-300` left of its bar inside the
  plot; in Desktop as in `bicraft-cli render`.

### Venn 1.3.6.0 and calendar 1.3.5.0 in Desktop (2026-12-01)

Power BI Desktop 2.160.1151.0 (Store edition, French UI, 2026-12-01), from a PBIX `bicraft` wrote (synthetic `#table` data, a page per kind), each page captured with `oracles/render-oracle/capture.ps1` and compared with `bicraft-cli render --lang fr-FR` of the same file by eye and with `cargo xtask render-compare` (similarity 0.99 or more for each visual):

- **Venn, four sets.** Four channels with items in each of the fifteen regions: the four tilted
  ellipses, the fifteen counts each inside its region and the legend, in Desktop as in
  `bicraft-cli render`.
- **Calendar, week ranges.** Three weeks of March 2026 with data and a week without between
  them, `range.weeks` on: the four week columns from the first to the last week with data (the
  empty week drawn empty), `2026`, `mars`, `lun.`, `mer.`, `ven.`, alike in both.
- **Calendar, fiscal years.** A value every third day from July 1, 2025 to June 30, 2026 with
  `range.fiscalStart` 7: one block headed `Ex. 2026`, July to June (`juil.` … `juin`), alike in
  both.

No drawing difference was found. High contrast was not checked (a Windows setting the machine's
user would see).

### The 2026-12-02 changes in Desktop

Power BI Desktop 2.160.1151.0 (Store edition, French UI), 2026-12-02, from a PBIX `bicraft` wrote
(synthetic `#table` data, a page per visual with a table beside it), driven by input events and
read through the WebView2 DevTools port (DOM text and ARIA, screenshots), each page compared
with `bicraft-cli render --lang fr-FR` of the same file:

- **Line / Area+ 1.0.7.0.** Areas stacked to 100 % with a colour per series, a stacked band with
  `value2`, three thresholds and three colour rules: drawn alike (both drawers run the percent
  axis up to 150 % there); the date tooltip reads `dimanche 1 février 2026`. The Format pane lists
  Couleurs des séries, Seuil and Règle de couleur three times each.
- **Sankey 1.4.1.0, steps.** `Via` and `Via2` as steps drew the four columns alike; a link
  (Online → Express) selects its one row in the table, a node its rows. The Node colors card
  lists a swatch per node, named after it. Picking colours (Online, Bikes, Express) saved one
  `colors` entry per row with the node's place as its property (`step1Fill`, `destinationFill`,
  `step2Fill`) and a `ThemeDataColor` value (`ColorId` 1 for black, 4 and 5 for the third and
  fourth data colours), but neither Desktop nor BIcraft applied them. The selector held the row's
  identity, an `And` of the four columns' comparisons (left-deep in the order Src, Dst, Via, Via2;
  an empty step as the literal `null`), once per category column, because 1.4.1.0 built the
  swatch's selector from every column. Since 1.4.2.0 the selector is the row's identity once.
  Reopened: Desktop applies the pick at once (North in black with its links, Bikes in red),
  saves one `colors` entry with `sourceFill` and `destinationFill` for the row they share and a
  single `scopeId`, and `bicraft-cli render` draws the saved file the same.
- **Theme colours.** A swatch of Power BI's theme row is saved as `ThemeDataColor` (`ColorId` 0
  white, 1 black, n ≥ 2 data colour n − 2). BIcraft's custom visuals now resolve those in the
  snapshot against the report's theme, and a report that names no theme against the swatches
  Desktop shows for it (white, black and the classic data colours `#01B8AA`, `#374649`,
  `#FD625E`, `#F2C80F`…), so the renderer draws what Desktop draws
  (`colours_desktop_saves_from_the_theme_reach_the_layout`, seen failing first).
- **Org chart 1.4.0.0.** Our own 16 × 16 `data:` PNG images in the image role were drawn round in
  each box in Desktop; BIcraft's renderer draws its letter placeholders in the same places, as
  documented above. Format pane: Nœuds, Arbre, Étiquettes de données, Style.
- **Venn 1.4.0.0.** Six sets drew as the combination matrix, alike in both; Format pane:
  Ensembles, Nombres, Légende, Style.

High contrast was not checked.
