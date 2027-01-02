# The BIcraft Spec visual

Sources: our own format. The visual is a custom visual of BIcraft's, built as
[pbiviz.md](pbiviz.md) "Visual projects" describes (Microsoft Learn's custom visual pages and the
MIT `powerbi-visuals-api` 5.3.0 types: `IVisual`, `VisualUpdateOptions`, the categorical data
view, `FormattingModel`); the drawing is SVG in the visual's sandbox. ROADMAP M11.32.

An agent draws a chart without writing JavaScript: it writes a JSON **spec** (marks, encodings,
scales, axes, legend) and `visual.set_spec` stores it in a visual of type **BIcraft Spec**.
Power BI draws it with the visual's script; BIcraft's renderer (`report.render`, PDF export, the
app's canvas) draws the same layout natively.

## Why a spec and TypeScript (not Rust compiled to WebAssembly)

M11.31 showed that WebAssembly runs in the sandbox, so a Rust drawer compiled to wasm was
possible. It was not chosen: the `.wasm` bytes would have to be built with the
`wasm32-unknown-unknown` target and committed, or built at the user's side, and neither is
reproducible from the repository with the tools a user has (the `bicraft-cli` binary carries swc,
not a Rust compiler). The visual's script is TypeScript in the repository, compiled at run time
by BIcraft's own bundler (`bicraft_tsbuild`, no Node), so the package is rebuilt from source by
every `bicraft-cli` binary. The layout exists twice, in `crates/render/src/spec.rs` and
`crates/engine/src/spec_visual/spec.ts`, kept equal by golden tests (below).

## The visual

| | |
|---|---|
| guid (visual type) | `bicraftSpecVisual7F3A9C2E5B1D4E6F8A0C2B4D` |
| display name | BIcraft Spec |
| version | 2.6.2.0 (the script they share is faster, G1511, 2027-01-01); 2.6.1.0 (a scale of zeros takes its lightest colour, G534, 2027-01-01); 2.6.0.0 (the lit part of an area, one colour for a category in independent panels, G105); 2.0.0.0 (plain by default, Bold, legends: [visual-look.md](visual-look.md), G1212, 2026-12-30); before it 1.16.0.0 (1.16.0.0, small multiples without room are counted, "Small multiples" below, G1016, 2026-12-28, and a visual without a value or without room for one says so, G1065, 2026-12-29; 1.15.0.0, how it gives way in a small place, and its marks' values: "Values and small places" below, G1016, 2026-12-28; 1.14.0.0, how the gridlines and the axis line are drawn, the plot area, the marks' border, the legend's title and sides, G151, 2026-12-28; 1.13.0.0, what it leaves out is said under the drawing (G462), 2026-12-24; 1.12.0.0, each value's own dynamic format string (G345), 2026-12-23; 1.11.0.0, G315, a legend that scrolls and says how many entries are out of view; stacked areas and lines, G105, a broken spec explained in the reader's language and wide Japanese and Chinese characters (G311), 2026-12-23; 1.10.0.0, G311 seven languages, G312 marks in high contrast, 2026-12-23; 1.9.0.0 adds the Y axis card's range and gridlines and the legend's position, G151, 2026-12-23; 1.8.0.0 adds the reading direction, `style.direction`, G274, 2026-12-23; raised with every change of its TypeScript, of the runtime it bundles or of its package icon; 1.4.1.0 changed only the icon, G111; 1.5.0.0 adds the text cards, a series for every bound measure and numbers in the report's language, G119; 1.5.1.0, 2026-11-27, only the runtime's scaling commas after the decimals; 1.5.2.0, 2026-12-02, only the runtime it bundles, whose text cards now join a visual's own cards, G119; 1.6.0.0, 2026-12-02, stacked bars and sorted bands, G105; 1.7.0.0, 2026-12-02, small multiples, the right axis, 100 % stacks and sorting by the stack, G105) |
| data roles | `category` (Grouping, at most 1), `values` (Measure, at most 16) and, since 1.7.0.0, `facet` (Grouping, at most 1; Small multiples, Petits multiples) |
| data view | categorical: categories from `category` and `facet` (one `select`, top 1,000 rows; since 1.13.0.0 a line under the drawing says when there are more, [render.md](../dev/render.md#limits-of-bicrafts-own-visuals)), values bound to `values`; the visual finds each categories column by its role |
| format objects | `spec`, property `json` (text): the spec; since 1.5.0.0 the text cards `labels`, `categoryAxis`, `valueAxis`, `legend` ("Text" below); `style` (the look) |
| sources | `src/visual.ts` (the `IVisual` class: data view in, SVG out), `src/spec.ts` (parsing and layout), `src/runtime/*.ts` (BIcraft's visual runtime, [community-visuals.md](../dev/community-visuals.md) "Runtime"), `style/visual.css` (with the runtime's styles) |
| capabilities | also `privileges: []`, `tooltips` (default, canvas), `supportsLandingPage`, `supportsEmptyDataView`, `supportsKeyboardFocus`; `supportsHighlight` since 1.4.0.0 |

`visual.set_spec` turns the visual it is given into this one: its first grouping field goes to
`category`, its second one to `facet` (since 2026-12-23; it was dropped before), its measures to
`values`, and what is left, or a field given twice, is listed in `dropped`.

It builds the package from these sources once per process and embeds it as
`visual.import_custom` does (`CustomVisuals/<guid>/…` and a `CustomVisual` resource package);
a report that holds another build of it gets this one. `visual.scaffold {template: "spec"}` writes
the same sources as a project to edit (then a new guid, so it is another visual).

The spec is written as the PBIR text literal of `objects.spec[0].properties.json` (the compact
JSON the command was given, at most 32 KB). Power BI hands it to the visual as
`dataView.metadata.objects.spec.json`. The format pane shows it in a text area (card Spec;
Spécification in French since 1.1.3.0). Since 1.1.3.0 the roles and the format object carry a
`displayNameKey` with `stringResources` in seven languages ([bicraft-visuals.md](bicraft-visuals.md)
"Names in seven languages"); `visual.scaffold {template: "spec"}` writes them as
`stringResources/en-US/resources.resjson` and `stringResources/fr-FR/resources.resjson`.

## The spec

```json
{
  "version": 1,
  "x": {"scale": "band"},
  "y": {"title": "Amount"},
  "marks": [
    {"type": "bar", "y": "value", "name": "Sales", "label": "value"},
    {"type": "line", "y": "value.1", "name": "Target", "color": "#E07A1F"}
  ]
}
```

Unknown keys are refused, with their place (`marks[1].colour: unknown key`). Top level:

| Key | Value | Default |
|---|---|---|
| `version` | `1` | 1 |
| `$schema` | any text (ignored) | |
| `padding` | 0–64 px around the chart | 8 |
| `palette` | 1–32 colours `#RRGGBB` | the report theme's data colours, else BIcraft's palette ([visual-look.md](visual-look.md)); under the Minimal preset without a theme the earlier eight (`#1F6F8B`, `#E07A1F`, `#5A9E3A`, `#C23B5A`, `#7A5BA8`, `#2E9C9C`, `#B08A1E`, `#6B6B6B`) |
| `style` | `preset` `modern` \| `minimal` \| `bold`, `palette` `theme` \| `bicraft`, `rounded`, `gradient`, `shadow`, `card`, `pills`, `animation`, `direction`, since 2.0.0.0 `focus` (the series Bold draws in colour) ([visual-look.md](visual-look.md)) | Modern: plain bars rounded at their free end, ringed points, bold value labels, the entry animation |
| `x` | axis object: `scale` `band` \| `linear` \| `time`, `axis`, `title`, `grid`, `min`, `max`, `zero`, `padding` (band, 0–0.9), `sort` (band, "Sorting" below) | band, axis, no grid, no zero, padding 0.2, the data view's order |
| `y` | axis object: `scale` `linear`, `axis`, `title`, `grid`, `min`, `max`, `zero` | axis, grid, zero |
| `y2` | the right axis ("Right axis" below), keys as `y` | axis, no grid, zero |
| `facet` | `columns` 1–12, `scales` `shared` \| `independent` ("Small multiples" below) | about a square grid, shared |
| `legend` | `true` / `false`; a row too long for the visual scrolls, "+7" saying how many are out of view (since 1.11.0.0) | shown when a mark has a `name` (else the categories of a mark coloured by category) |
| `legendPosition` | `top` / `bottom` (since 1.9.0.0): the legend's row above the plot (or the grid of small multiples) or under it; `left` / `right` (since 1.14.0.0): a column beside it, at most 154 px and 40 % of the visual, the side named also when the visual reads from right to left; without room for both, the row above | `top` |
| `legendAlign` | `start` / `center` / `end` (since 2.0.0.0): along the legend's side | `start` |
| `legendTitle` | `show`, `text` (since 1.14.0.0): before the items of a row, over those of a column; without a text the category field's name where the legend names categories, nothing where it names measures | not shown |
| `grid` | `color`, `width` 0.5–10 px, `style` `solid` \| `dashed` \| `dotted` (since 1.14.0.0): how the gridlines `x`, `y` and `y2` turn on are drawn | the look's ink, 1, solid |
| `axisColor` | `#RRGGBB`: the X axis's line (since 1.14.0.0) | the look's |
| `plotArea` | `color`, `transparency` 0–100 % (since 1.14.0.0): a background behind the gridlines and the marks, in each small multiple; left out in high contrast | none |
| `outline` | `show`, `color`, `width` 0.5–10 px (since 1.14.0.0): a border on the bars, rectangles and points; lines and areas have none | not shown; the look's label ink, 1 |
| `text` | the text settings of `labels`, `x`, `y`, `xTitle`, `yTitle`, `legend` ("Text" below) | the look's sizes and inks |
| `marks` | 1–16 marks, drawn in order | |

A mark:

| Key | Value | Default |
|---|---|---|
| `type` | `bar`, `line`, `point`, `area`, `text`, `rule`, `rect` | |
| `name` | text (the legend); `{value}` in it is the name of the measure the mark draws (from version 2.6.0.0) | |
| `x`, `y`, `x2`, `y2` | a field, or `{"field": …}`, or `{"value": number \| text}`; `y` also takes `"axis": "left" \| "right"` | `x`: `category`, `y`: `value` (a rule: none); the left axis |
| `color` | `#RRGGBB`, `{"field": "category"}` (the palette), `{"field": "value.N", "range": [c0, c1]}` | the palette's colour at the mark's index |
| `size` | a number (point radius, line or rule width, text size) or `{"field": "value.N", "range": [a, b]}` | point 4, line 2, rule 1, text 11 |
| `label` | a field written at each value (bar, line, area, point); the text of a `text` mark, which shows a measure returning text as it is (at its `y` when that is a number, else in the plot's middle) | |
| `opacity` | 0–1 | 1 (area 0.35) |
| `decimals` | 0–6, the label's decimals | none for whole numbers, else 2 |
| `stack` | `true`: a bar, area or line stacked on the stacked marks of its kind before it ("Stacked bars", "Stacked areas and lines" below); `"percent"`: in a 100 % stack | `false` |

Fields: `category` (the `category` role's value), `value` (the first field of `values`),
`value.N` (the field at index N of `values`, N from 0 to 15).

Rules checked by both parsers: `y` and `y2` are measures or numbers; on a band x scale, x is
`category` or a category's text; a measure on x needs the linear scale; text on a time scale is an
ISO date (`2024-01-31`, optionally `T13:45[:10[.5]]`, a zone suffix ignored); bars need the band
scale; a rect on a linear or time scale needs `x2`; only bars, areas and lines stack, and a stacked
mark's `y` is a measure with no `y2`, on the left axis, its `x` the category (an area or a line);
every stacked mark of a spec stacks the same way (`true` or `"percent"`); beside a 100 % stack, a mark that reads a measure on y is on the right axis; a
spec with `y2` has a mark on the right axis; only the x axis sorts, and only on a band scale; a
sort by `stack` needs a stacked mark; a rule has `x` (vertical) or `y` (horizontal),
not both; a text mark has a `label`. Texts are at most 200 characters, without control
characters; numbers stay within ±10¹⁵.

## Layout

Both drawers compute the same primitives (`rect`, `line`, `path`, `poly`, `circle`, `text`, in
the visual's pixels, rounded half up to hundredths):

- the legend row (18 px) at the top, then 6 px more when the y axis is shown, so the top tick
  label (10 px, centred on its tick) stays below the legend; the y axis takes 36 px on the left
  and its title 14 px; the x axis 18 px at the bottom and its title 14 px; nothing is drawn when
  the plot would be under 8 px;
- linear domains include `zero` and the data, then `min`/`max`, are extended to a "nice" step
  (1, 2 or 5 × 10ⁿ for about 5 ticks; 4 on a time scale) and carry at most 50 ticks; an empty
  domain is 0–1;
- a band scale gives each row `width / rows`, the bar `1 − padding` of it; several bar marks
  share the band side by side; bars and areas stand on `y2`, else 0, kept inside the domain;
- a missing value breaks a line or area; a line run of one point draws no line;
- band labels skip rows so the estimated label widths fit; text widths are estimated as
  `characters × size × 0.55`, a Japanese or Chinese character counting two (no font is measured, so both drawers agree);
- an x tick label (band, linear or time) stays centred on its tick unless its estimated width
  would pass an edge of the visual: then it moves inwards to touch that edge (a label wider than
  the visual starts at 0), so the first and last labels are never cut;
- numbers are written by our own code (half away from zero, `,` thousands in English, a no-break
  space in French: "Numbers in the report's language" below); dates as
  `YYYY-MM-DD`, with ` HH:MM` when the tick step is under a day;
- since 1.1.3.0 (2026-11-24) a date category with a date format string (the category column's
  `source.format`; in BIcraft the snapshot column's `fmt`) is written with it in the host
  locale's language (the renderer: the UI language), English or French, in band labels, data
  labels and a legend by category, and so are time-axis ticks of a day or more
  ([bicraft-visuals.md](bicraft-visuals.md) "Dates in labels"); the golden data form takes it as
  `categoryFormat` and `locale`.

Category values: text, numbers, or dates (a `Date` from Power BI is read on its own clock; in
BIcraft a date column's values). The order is the data view's.

### Short containers (Desktop 2.160.1151.0, 2026-12-04)

The Portfolio template's KPI cards carry progress bars as Spec visuals 134 × 8 px (padding 0,
title off, theme padding 0): Desktop drew nothing there, where BIcraft drew the bars. The same
visual drawn 300 px wide at several heights, one full-height rule and a rectangle from 0.2 to
0.8 of the height:

| Container height | What Desktop showed |
|---|---|
| 8 px | nothing |
| 10 px | its last 2.7 px |
| 12 px | its last 6.7 px |
| 14 px | its last 10.7 px |
| 16 px | all but the top 0.7 px |
| 20, 24, 32, 48 px | all of it |

The drawing is laid out for the container's height but starts about 17.3 px less that height
below the container's top, and is cut at the container's bottom; a container of 8.7 px or less
shows nothing. An 8 px Spec visual with only a static rectangle, and one with an explicit
container padding of 0, showed nothing either. BIcraft draws its own visuals (Spec, chart pack,
the bvis charts) the same way (`OWN_VISUAL_REACH` in `crates/render/src/lib.rs`); only the Spec
visual was measured. A bar that Desktop shows whole needs a container at least 18 px tall (20 px
with the bar's own `y` from 0.35 to 0.65 keeps an 8 px thin bar).

### Values and small places

Since 1.15.0.0 (G1016) the marks' values are written after every mark. One is left out where it would lie over a bar, a
value written before, the value axis's numbers or the category names; the value of a bar that reaches the visual's top is
inside the bar, in the ink read on it. In a low place the axis titles go, then the legend's row
([render.md](../dev/render.md#in-a-small-place)); small multiples keep theirs.

## Stacked bars

Since 1.6.0.0 (2026-12-02, G105) a bar mark with `"stack": true` is stacked: in each band, the
stacked bars share one slot (the slot of the first; a bar without `stack` keeps a slot of its own
beside them, as grouped bars do) and each one starts where the stacked bars before it, in the
marks' order, end on its side: positive values pile up from 0, negative values down from 0, a
missing value adds nothing. The y domain holds every segment's end, so the tallest stack fits.
Only the outermost segment of each side keeps the look's rounded end (inner segments are square,
`rx` absent); a value label sits in the middle of its segment. Highlighting draws a segment's
highlighted part from the segment's start over the dimmed segment, as for a bar from zero. When a
plain stacked bar is repeated for every bound measure ("Series"), the repeats are stacked too,
which is a stacked column chart of the measures.

## Stacked areas and lines

Since 1.11.0.0 (2026-12-23, G105) `"stack": true` also stacks area and line marks, on every x scale:

- **Each kind on its own.** Bars stack on bars, areas on areas, lines on lines, in the marks'
  order. Lines stacked over the same measures as the areas run along the areas' edges
  (`{"type": "area", "stack": true}, {"type": "line", "stack": true}`), and a plain area, repeated
  for every bound measure ("Series"), is a stacked area chart of the measures.
- **Positive and negative values apart.** Values of 0 or more pile up from 0, negative ones down
  from 0. An area whose values change sign is drawn as a layer on the rises and one under the
  falls: each comes down to no height at the neighbouring row of the other sign, so no two areas
  cover each other. A line goes straight from one end to the other.
- **Drawn together.** The stacked areas are drawn where the first one comes in the marks' order,
  so an opaque layer (high contrast, `opacity` 1) never hides the line or the label of another.
- **Missing values.** A missing value breaks its own area or line, as without `stack`, and adds
  nothing: the marks above it come down by that much at its row, which has no data point or label
  for it. A value alone between missing ones stays visible: an area draws it as an upright stroke
  of its height (3 px), a line as a dot in every look. The row's tooltip and accessible name say
  it: the field is listed as `(Blank)`.
- **Inside the axis.** With a `min` or `max`, a layer's ends are kept inside the axis.
- **Labels** of an area sit in the middle of its layer and write its own value, those of a line
  above its point. A selection, a highlight and the keyboard take the data points at the layers'
  ends; a highlighted area draws its lit part over its dimmed whole, each layer from its own start.
- **High contrast.** Stacked areas do not overlap, so they take the hatchings of the bars
  (opaque), not the see-through ones of plain areas; lines keep their dashes.

`"stack": "percent"` works as for bars ("100 % stacks"), each kind's shares worked out over its own
marks: an area and a line of a same 100 % stack still meet. `x.sort {"field": "stack"}` sums the
marks of the first stacked mark's kind, so an area and the line on its edge count once.

## 100 % stacks

Since 1.7.0.0 (2026-12-02, G105) `"stack": "percent"` stacks bars as shares: at each row a
segment's length is its value divided by the sum of the sizes (absolute values) of the row's
stacked values, times 100, so positive and negative segments together span 100 and every row's
stack is as tall (a row whose stacked values are all 0 draws flat segments). Since 1.11.0.0 areas
and lines stack as shares too. The left axis is then
in percent: its ticks carry `%` (French: a no-break space and `%`), its display units are not
applied, and a mark that reads a measure on y beside the stack must be on the right axis (a rule
or a text at a number stays on the left, a number read as a share). Value labels still write their
field's value, and tooltips the row's values. A highlighted segment draws the highlighted share of
its value over the dimmed segment.

## Right axis

Since 1.7.0.0 a mark whose `y` is `{"field": "value.N", "axis": "right"}` (or `{"value": 3, "axis":
"right"}`) is drawn on a second linear scale, the right axis, configured by the top-level `y2`
(`axis`, `title`, `grid`, `min`, `max`, `zero`; the mark's `y2` baseline is read on that scale
too). Its domain holds the right marks' values as the left domain holds the left marks'; its tick
labels start 4 px right of the plot (`text.y` sets their font, units and decimals), its title is
written top to bottom on the right edge (`text.yTitle` sets its font; `yTitle.show: false` hides
both titles, `y.show` both axes), and its gridlines are drawn only with `y2.grid: true`. The plot
gives up `36 × y.size / 11` px on the right for the ticks and 14 px for the title. Stacked marks
stay on the left axis.

## Small multiples

Since 1.7.0.0 a field in the `facet` role (Small multiples / Petits multiples) splits the visual
into a grid of panels, one per value in the order the values first come in the data view (at most
36; a line above the grid says how many are left out: "4 of 40 small multiples not drawn: at most
36", French "4 petit(s) multiple(s) sur 40 non dessiné(s) : au plus 36"). The spec's optional
`facet` key sets the grid: `columns` (1–12; by default the smallest whole number at least the square
root of the panel count) and `scales`:

- `shared` (default): every panel shows every category (each once, in the data's order; a sorted
  band orders them by the field's sum over the panels, or by the stacks' totals) and the same y,
  right and x domains, computed over all panels, so panels compare;
- `independent`: each panel lays out only its own rows (sorted within the panel) with domains of
  its own.

The notice line and the legend are drawn once above the grid (the legend of a mark coloured by
category lists the shared categories). Each panel takes `(width − padding) / columns` by the
remaining height over the rows, is laid out as the spec with half the padding, so panels are a
padding apart, and is titled with its value (number in the report's culture, a date as
`YYYY-MM-DD`) centred on a 14 px row at the look's name size; each draws its own axes, card and
labels. Data points keep their data row for selection and tooltips; the visual's selection id is
then the category and the small multiple's value, and the tooltip adds the small multiple's line.
Without a field in `facet` the spec draws as one chart (a spec's `facet` key is then unused). With
independent scales a category keeps one colour in every panel, by its place among those of all of them.

Since 1.16.0.0 (G1016) only as many panels are drawn as have the room for a plot (8 x 8 px beside its axes), the
last ones left out and the line saying so ("28 of 30 small multiples not drawn: at most 2"); a panel comes before that
line and the legend. The shared scales stay those of the first 36 panels, drawn or not. Before, a grid of panels too
small drew nothing and said nothing.

## Sorting

Since 1.6.0.0 `x.sort` orders a band scale's rows: `{"field": "category" | "value" | "value.N",
"order": "ascending" | "descending"}` (order ascending by default); since 1.7.0.0 `"field":
"stack"` sorts by the sum of the stacked bars' values at each row (as drawn, after "Series" below
repeats a stacked bar for every measure), rows without a stacked value last. By a measure, rows without a
value come last in both orders; by the category, numbers and dates come before texts, texts are
compared by Unicode code point (so `Apple` comes before `apple`), and descending reverses the
whole order. Equal keys keep the data view's order. Every mark, band label and legend by category
follows the new order; the data points the layout reports keep their data view row, so
selection, tooltips and highlighting still name the right row. A linear or time scale places rows
by their value and refuses `sort`.

## Series

Since 1.5.0.0 a spec that draws only the first measure as one plain series draws every bound
measure the same way, as Power BI's clustered column, line and area charts draw one series per
measure: when more than one measure is bound and every mark is a bar, line, area or point whose
`y` is `value`, whose x is the category (band or time scale), with no `x2`, a `y2` that is a
number or none, a fixed colour or none, a fixed size or none and a label of `value` or none, the
marks are repeated for `value.1`, `value.2`… (at most 64 marks). Each series takes the palette's
colour at its index (the first keeps a colour the spec gives) and its first mark is named after
the measure (the data view's display name; `names` in the golden data form), so the legend lists
the measures; the bars of the series stand side by side in each band. The `bar`, `line` and
`area` templates are such specs, so a scatter or column chart with two measures switched to the
Spec visual (`visual.set_type`), or a Spec visual given a second measure in Desktop, draws both.

A spec that reads fewer measures than are bound and cannot be repeated (colours or sizes by value
or category, a linear x scale, rules or text marks at a measure) draws as written (a rule at a
fixed value reads no measure: it is drawn once and does not stop the repeat) and says so on a first line in
the tick size: "1 of 2 measures not drawn: the spec does not read them" (French: "1 mesure(s) sur
2 non dessinée(s) : la spécification ne les lit pas"); the plot starts 14 px lower. Measures are
never dropped silently.

## Text

Since 1.5.0.0 the spec's `text` key and the format pane's text cards set the font and the
numbers of each text element. `text` holds an object per element: `labels` (value labels), `x`
and `y` (the axes' tick labels), `xTitle`, `yTitle`, `legend`. Each takes:

| Key | Value | Default |
|---|---|---|
| `show` | `true` / `false`, over the spec's `axis`, `title`, `legend` and the marks' `label` | the spec's |
| `size` | 6–60 px | the look's: ticks 11, names and titles 12, values 11 (Minimal 10 / 11 / 10, Bold 12 / 13 / 15) |
| `family` | a CSS family list (at most 200 characters) | the visual's own |
| `color` | `#RRGGBB` | the look's text ink (value labels: their ink, or the ink on their chip) |
| `bold`, `italic`, `underline` | `true` / `false` | the look's weight, upright, plain |
| `units` (`labels`, `y`) | 0 automatic, 1 none, 1000, 1000000, 1000000000, 1000000000000 | none |
| `decimals` (`labels`, `y`) | 0–6 | value labels: the mark's `decimals`, else none for whole numbers and 2 otherwise; ticks: from the step |

- `labels.show: true` gives every bar, line, area and point a label of its `y` measure; `false`
  removes them (text marks keep theirs). `xTitle.show: true` without a spec title writes the
  category field's name, `yTitle.show: true` the drawn measures' names joined by commas.
- Automatic units follow the largest absolute value of the labelled measure (labels) or of the
  domain's ends (ticks): thousands from 1,000, millions from 1,000,000 and so on. The suffixes are
  `K`, `M`, `bn`, `T` in English and `k`, `M`, `Md`, `Bn` after a no-break space in French (our
  choice of the usual French abbreviations). With units and no decimals, a whole quotient has
  none and another 2.
- Room grows with the text: the legend row by `legend.size − 12`, the y axis to
  `36 × y.size / 11`, the x axis by `x.size − 11` (its labels move down by half of that), each
  title by its size less 12; at the default sizes the layout is unchanged. Widths are still
  estimated from character counts (the family does not change them), so both drawers agree, and
  a small visual still draws until its plot is under 8 px.
- Primitives carry `family`, `italic` and `underline` only when set, and `weight` 700 for bold;
  the TypeScript writes them as SVG `font-family`, `font-style`, `text-decoration` and
  `font-weight`; the renderer draws the family when it has the font, italic and underline.

The format pane's cards (built with the formatting model of the `powerbi-visuals-api` types: a
`FontControl` row for family, size, bold, italic and underline, a colour picker, a drop-down on a
`labelDisplayUnits` property whose items Desktop supplies, a number box for the decimal places,
and the card header's show switch) write the property names Power BI's own charts use:

| Card | Object | Properties | Element |
|---|---|---|---|
| Data labels | `labels` | `show`, `color`, `fontFamily`, `fontSize`, `bold`, `italic`, `underline`, `labelDisplayUnits`, `labelPrecision` | `labels` |
| X axis | `categoryAxis` | `show`, `labelColor`, `fontFamily`, `fontSize`, `bold`, `italic`, `underline`; `showAxisTitle`, `titleColor`, `titleFontFamily`, `titleFontSize`, `titleBold`, `titleItalic`, `titleUnderline` | `x`, `xTitle` |
| Y axis | `valueAxis` | as X axis, with `labelDisplayUnits` and `labelPrecision` | `y`, `yTitle` |
| Legend | `legend` | `show`, `labelColor`, `fontFamily`, `fontSize`, `bold`, `italic`, `underline` | `legend` |

Since 1.9.0.0 (2026-12-23, G151) the Y axis card also holds `valueAxis.start` and `end` (the left
axis's `min` and `max`) and `gridlineShow` (its `grid`), and the Legend card `legend.position`
(`Top`, `Bottom`: `legendPosition`), each over the spec's own (`overSpec` in `visual.ts`,
`over_spec` in `spec_visual.rs`).

### Format pane (1.14.0.0, 2026-12-28, G151)

The cards of the chart pack, under the same names, in the same order and with the same defaults, each over the
spec's own key; a number out of range is brought into it and any other value the spec would refuse is ignored:

| Card | Object | Properties | Spec key |
|---|---|---|---|
| Y axis | `valueAxis` | `start`, `end`, `gridlineShow` | `y.min`, `y.max`, `y.grid` |
| Y axis | `valueAxis` | `gridlineColor`, `gridlineThickness`, `gridlineStyle`, `axisColor` | `grid.color`, `grid.width`, `grid.style`, `axisColor` |
| Legend | `legend` | `position` (`Top`, `Bottom`, `Left`, `Right`), `align`, `showTitle`, `titleText` | `legendPosition`, `legendAlign`, `legendTitle` |
| Plot area | `plotArea` | `color`, `transparency` | `plotArea` |
| Outline | `outline` | `show`, `color`, `width` | `outline` |

BIcraft's own Format pane had no card for this visual; it has them all since then (the snapshot's `spec_cards`),
the text cards and the Style card included. The spec's text stays with its command, `visual.set_spec`.

Their settings win over the spec's `text`, as the Style card's win over its `style`; a value the
layout cannot draw (a size outside 6–60, units outside the list) is ignored by both readers
(`runtime/textsettings.ts` and `crate::visual_runtime::text_of`). The objects and their reading
live in the shared runtime, so BIcraft's other visuals can take the same cards.

## Numbers in the report's language

Since 1.5.0.0 value labels, y ticks, linear x ticks and number categories are written in the
culture of the host locale (the renderer: the UI language): `416,198.52` in English,
`416 198,52` in French (a no-break space groups the thousands), as Waterfall+'s axis already did
and as the runtime's `formatNumber` writes tooltips.

Since 2.7.0.0 a value is written in the format of its column where none is its own, in the labels, on the axes and in the facets' names: a share in `0%` is `24%`, and a year in
`0` is `2017`, a number used as a name included. The nineteen visuals do the same; a colour given to the name `2,017` before is still found.

**Seen in Desktop** (2.160.1151.0, French UI, 2026-11-25): a PBIX written by BIcraft with a
scatter chart over two measures switched to the Spec visual (`visual.set_type`) and a Spec visual
over one measure, both with the data labels' text size set to 18 through `visual.format`
(`labels.fontSize`), the second also with thousands (`labels.labelDisplayUnits` 1000). Desktop
drew the first as two series side by side with a legend naming both measures, labels at the
larger size and numbers in French (`416 198,52`, y ticks `800 000`); the second with labels
`416,20 k`. Only the report canvas was captured then.

The Format pane, 2026-12-01 (Desktop 2.160.1151.0, French UI, Spec 1.5.1.0): a Spec visual over
one measure with the data labels' size 14, bold and colour `#C00000` set through `visual.format`.
Desktop drew the labels in that size, weight and colour as `bicraft-cli render` does. Its pane
listed the cards Spécification, Étiquettes de données, Axe X, Axe Y, Légende and Style; the data
labels card showed the font row (Segoe UI, 14, bold on), the colour, display units (Aucun) and
value decimals (Auto); the Y axis card its own font row at 11. Italic set there changed the labels
at once; Desktop saved `labels.italic` `true` beside the other options, which BIcraft read back
and drew in italic.

## Runtime

Since 1.1.0.0 (ROADMAP M12.2) the visual imports BIcraft's visual runtime
([community-visuals.md](../dev/community-visuals.md) "Runtime"); 1.1.1.0 (2026-11-23) bundles the
runtime that also selects units made of several category values, for BIcraft's chart visuals
([bicraft-visuals.md](bicraft-visuals.md)), and exports the layout helpers they reuse from
`spec.ts`; the Spec visual's own behaviour and layout are unchanged:

- **Tooltips.** Hovering a bar, point, text, rule segment, value label or a line's or area's
  vertex shows the host's tooltip with the category and every value of that row, written with the
  fields' format strings in the report's language (English or French).
- **Selection and cross-filtering.** A click selects the row's category value through the host's
  selection manager (one selection id per category value), so the page's other visuals filter or
  highlight; Ctrl (⌘) adds or removes; a click on the only selected point or on the background
  clears; points of other rows are drawn at opacity 0.4, and a selected vertex of a line or area
  gets a ring. A bookmark's selection is restored (`registerOnSelectCallback`). Without a field
  in `category` nothing is selectable (tooltips still show).
- **Context menu.** Right click (or the Menu key, Shift+F10) opens the host's menu for the point,
  or for the visual on the background.
- **Keyboard.** Each row's first mark is a tab stop with an accessible name (its tooltip lines);
  Enter or Space selects, Ctrl+Enter adds, arrows, Home and End move between rows, Escape clears.
- **High contrast.** With `host.colorPalette.isHighContrast`, everything is drawn in the
  foreground colour over the background, each series with its hatching, dashes or shape
  ([visual-look.md](visual-look.md#high-contrast)), selected points take
  `foregroundSelected` and dimmed points become outlines.
- **Landing page.** With no field in either role, the visual shows its name and which roles to
  fill (in the host's language); a visual with fields and no spec says so, and a spec it cannot
  draw shows the reason. A Spec visual BIcraft adds (`visual.add`, `visual.set_type`,
  `report.apply`) starts with `visual.spec_template`'s `bar` (2026-11-24; from 2026-11-24 to
  1.5.0.0 two values or more took the `combo`, whose second measure, a line on the bars' scale,
  could look missing), so only a file written elsewhere shows the missing-spec message.

Since 1.4.0.0 the visual declares `supportsHighlight`: another visual's selection highlights it.
A bar or rect from zero on a value field draws the full bar at 40 % and its highlighted part
over it; the other marks and labels of a row none of whose values is highlighted are dimmed
([bicraft-visuals.md](bicraft-visuals.md) "Highlights"). Before, the selection filtered the data,
which was then laid out as BIcraft's renderer lays out the same data. Selection,
tooltips, focus and high contrast change only attributes of the drawn elements (opacity, strokes,
focus) and add invisible hit circles at line and area vertices; the primitives are the layout's,
unchanged (`layout(spec, data, w, h, hits)` only lists which primitive belongs to which row).
BIcraft's renderer draws the visual unselected.

## Checks

- `crates/render/src/spec_tests.rs`: parsing, refusals with their place, hostile sizes, the
  number and date formatting; stacked segments in one slot, starting where the one below ends
  and rounded only at the outer end; a sorted band's order with its points keeping their data row.
- `crates/engine/tests/report/spec_visual_tests.rs`: 22 cases (17 layouts, 5 refused specs) until
  1.4.1.0; 1.5.0.0 adds three series cases (two named measures as clustered bars, three as lines,
  the notice of a spec that cannot repeat), four text cases (big labels with units and a family,
  titles and a French legend, everything hidden, big text on a 90 × 70 visual that still draws)
  and three refused text settings; 1.6.0.0 adds three stacked cases (stacks with negative values
  and a line, repeated series stacked under Bold, a stack beside a grouped bar under a
  highlight), three sorted cases (by value descending with a missing value, by mixed categories,
  a stack sorted by category descending under a highlight) and five refused specs; 1.7.0.0 adds
  five small-multiple cases (shared with a line and a missing panel row, one column of
  independent sorted panels in French under a highlight, three columns sorted by the stack over
  date, text and number panels, 40 panels with the notice and a right axis, a time scale shared),
  two right-axis cases (a combo with titles, a right grid and a rule in French; text settings
  with automatic units and a right baseline), two 100 % stack cases (with a negative, a missing and
  an all-zero row and a line on the right; a repeated series under Bold in French under a
  highlight), a sort by the stack's total and twelve refused specs. Unit tests
  `small_multiples_draw_a_panel_per_facet_value`, `a_mark_on_the_right_axis_has_its_own_scale`,
  `a_percent_stack_fills_every_row_alike`, `sorting_by_the_stack_orders_rows_by_their_total`,
  `small_multiples_axes_and_percent_stacks_are_checked`. 1.11.0.0 adds six cases of stacked areas
  and lines (both signs with missing values and lines on the edges; lines in Minimal, French and
  from right to left beside bars; a 100 % stack on a time scale with a row of zeros and a line on
  the right axis; a repeated series sorted by the stack in Bold under a highlight; shared small
  multiples; layers kept inside `min` and `max` on a linear scale) and four refused specs, with the
  unit tests `stacked_areas_pile_up_and_their_lines_follow_the_edges`,
  `a_missing_value_breaks_its_layer_only`,
  `stacked_areas_are_drawn_under_every_line_and_label` and `percent_areas_fill_every_row_and_sort_by_their_total`;
  the refused spec of a stacked line, now drawn, became one of a stacked point. Every case is also
  drawn from right to left (`direction_tests.rs`) and compared in high contrast
  (`visual_contrast_tests.rs`), TypeScript against Rust.
  Three label dates with their category's format string (since 1.1.3.0).
  The Rust layout is held to `spec_golden.json` (`BICRAFT_BLESS=1` rewrites it); the visual's
  `spec.ts`, compiled by `bicraft_tsbuild`, runs under Node when Node is on the PATH and must give
  the same primitives (to 0.011 px) and the same refusal messages. Without Node the comparison
  prints a note and passes: it is a development check, Node is never needed by BIcraft. In every
  layout the legend ends above the top y tick label and each x tick label lies within the
  visual's width.
- `crates/engine/tests/report/visual_runtime_tests.rs`: the packaged capabilities validate against
  the API's `schema.capabilities.json`; the runtime's TypeScript runs under Node (where installed)
  with a stand-in host (Runtime above).
- `crates/engine/tests/report/builtin_visuals_tests.rs`: the Spec visual is built in by default
  (ROADMAP M12.4): `visual.add {visual_type: "bicraftSpec"}` and `visual.set_type` embed it on
  first use, an older embedded build is replaced and a newer one kept (also by
  `visual.set_spec`), and a save drops the package once no visual uses it
  (docs/dev/community-visuals.md "Built in by default").
- `spec_visual_tests.rs`: `visual.set_spec` embeds the package (listed by `report.custom_visuals` as
  registered), converts a column chart's fields, the snapshot carries `spec`, `report.render` and
  `report.export_pdf` report the visual `drawn`, and the package, type and spec survive PBIP and
  PBIX round trips; refused specs leave the report unchanged.

### Seen in Desktop

Black-box run on Power BI Desktop 2.159.1231.0 (Store edition), 2026-11-23. A PBIX BIcraft wrote
(table `T` with categories a, b, c and two measures, table `D` with three `Date` days and a
measure) held two column charts that `visual.set_spec` turned into BIcraft Spec visuals: a bar
and line combo with value labels, and a line with points on a time scale over the `Date`
category. Desktop opened it and drew both; the rendered SVG of each sandbox frame and a
screenshot of the report view were read through the WebView2 DevTools port. Nothing was clicked,
and none of Desktop's own scripts were read.

- Both visuals are drawn with the same marks, ticks and labels as `report.render`: bars 100, 200
  and 442 with their labels, the Target line, y ticks 0 to 500 and the title Amount; the `Date`
  category on a time scale with ticks 2025-12-17 to 2026-03-20 and three points.
- Desktop shows its default title above each visual ("Total et Target par K" in a French
  Desktop), where a built-in chart has it, and draws the spec below it. The renderer draws the
  same default title (switched off by `title.show: false`) and lays the spec out below it.
- That run (visual 1.0.0.0) showed two defects of both drawers: the legend row overlapped the top
  y tick label, and the last time tick label (2026-03-20) was cut at the right edge. Version
  1.0.1.0 reserves the space below the legend and keeps x tick labels inside the visual (Layout
  above). Reopened the same day, 1.0.1.0 shows the legend above the top tick (500, 30) and the
  last date tick (2026-03-20) whole.
- Selecting the visual and opening Format visual (input events only) shows the card Spec with
  the text area Spec (JSON) holding the spec `visual.set_spec` wrote.

- Editing the spec in that text area (the line colour, input events) redraws the visual with the
  new colour; Desktop's save stores the edited spec as the same PBIR literal form BIcraft writes
  (line endings aside), and BIcraft renders the saved project with it. The same save writes the
  `CustomVisualMetadata` item's name as its path, so the package item is named
  `<guid>.pbiviz.json` ([pbix-package.md](pbix-package.md), "Custom visuals").

Version 1.2.0.0 (2026-11-24) draws with BIcraft's look ([visual-look.md](visual-look.md)): the
`style` key, the report theme's colours, rounded and shaded bars, the entry animation and the
hover emphasis; Minimal draws what 1.1.3.0 drew. Not yet seen in Desktop.

Version 1.3.0.0 (2026-11-24, the look's second pass) adds the Style card to its format pane
(format object `style` with the look's eight options in `capabilities.json`; its settings win
over the spec's `style`, which also takes `card` and `pills`), the card behind the plot, value
chips, the look's tick, name and value text sizes (10 / 11 / 10 px in Minimal as before), a
2.5 px combo line with a ringed marker on each of up to 40 points, and the report theme's
background (`layout`'s `theme` takes `{colors, background}` or the colour list). Value labels
sit on their mark's side (above a bar standing, below one hanging, above a point) at the look's
distance. Minimal draws what 1.2.0.0 drew. Not yet seen in Desktop.

Version 1.1.2.0 (2026-11-24) bundles the runtime that keeps the keyboard focus across the redraw
Desktop makes after a selection; its tooltips, cross-filtering, context menu and keyboard focus
were seen in Desktop 2.159.1231.0 that day ([community-visuals.md](../history/community-visuals.md#seen-in-desktop-215912310-2026-11-24)
"Seen in Desktop"); its landing page and high contrast were not checked there. The same
run measured the visual's frame under Desktop's classic title at (5, 21), the visual's size less
10 × 26 px; the renderer now lays the spec out there (it was 4 px lower).

### 1.7.0.0 in Desktop (2026-12-02)

Power BI Desktop 2.160.1151.0 (Store edition, French UI), 2026-12-02, from a PBIX `bicraft` wrote
(synthetic `#table` data: six categories, three regions, two measures), driven by input events
and read through the WebView2 DevTools port (DOM text and ARIA of the report and of the visuals'
sandbox frames, screenshots). Four Spec visuals: bars faceted by region (shared scales), a bar and
a line on the right axis, a 100 % stack and stacked bars sorted by the stack's total, descending,
with labels.

- **Drawing.** Each drew the same panels, marks, ticks and labels as `bicraft-cli render --lang
  fr-FR`: the grid of titled panels over the same categories and domains, the right axis's
  ticks right of the plot, the percent axis, the stacked bars in descending total order.
- **Small multiples.** Desktop hands the category and the facet field as the two grouping roles
  of one categorical `select`, as the visual expects. A click on the bar of `e` in the `South`
  panel filters the page's table to the one row (e, South) and highlights the other Spec
  visuals; its tooltip lists the category, both measures and the region.
- **Format pane.** Spécification, Étiquettes de données, Axe X, Axe Y, Légende, Style.

No difference found. High contrast and the landing page were not checked.
