# BIcraft's own chart visuals

Sources: our own format. Each visual is a custom visual of BIcraft's, built as
[pbiviz.md](pbiviz.md) "Visual projects" describes (Microsoft Learn's custom visual pages and the
MIT `powerbi-visuals-api` 5.3.0 types: `IVisual`, `VisualUpdateOptions`, the categorical data
view, `FormattingModel`, `ISelectionIdBuilder`); the drawing is SVG in the visual's sandbox.
ROADMAP M12.3 (first pack, part A), chosen by the needs ledger of
[community-visuals.md](../history/community-visuals.md#ledger). Names, drawing and code are ours; no existing
visual's code, listing text or image was used.

`visual.set_bicraft_visual {page, visual, kind, options?}` turns a visual into one of them.
Power BI draws it with the visual's TypeScript; BIcraft's renderer (`report.render`, PDF
export, the app's canvas) draws the same layout natively, as for the
[Spec visual](spec-visual.md). Since M12.4 they are built in by default
([community-visuals.md](../dev/community-visuals.md) "Built in by default"): the Visualizations pane
lists them, `visual.add` and `visual.set_type` take their names (`bicraftHistogram`,
`bicraftBullet`, `bicraftBoxPlot`, `bicraftDumbbell`), and every path embeds the package through
the registry (missing or older replaced, newer kept).

## The visuals

Since 2026-12-23 the histogram and box plot are 1.7.0.0, the bullet chart and the dumbbell 1.8.0.0:
"Axes, plot area and borders" below (G151). The versions before them, of the same day, added the
Style card's reading direction ([community-visuals.md](../dev/community-visuals.md#reading-direction), G274);
unset, they draw as before.
Since 1.14.0.0 (box plot) and 1.15.0.0 (bullet, dumbbell; 2026-12-28, G1017) the categories without room scroll, on the
scale of them all ([render.md](../dev/render.md#items-that-scroll));
the histogram 1.14.0.0 changes only in what it bundles.
Since 1.13.0.0 (histogram, box plot) and 1.14.0.0 (bullet, dumbbell; 2026-12-28) each gives way in a small place
([render.md](../dev/render.md#in-a-small-place), G1016): the dumbbell and the bullet keep a scale of 48 px before their values'
labels, the histogram labels every other bar, the box plot names every other box, and a slope's name is cut before its value.
Since 1.13.0.0 (2026-12-28, G151) the dumbbell and slope chart take the Outline card: a border on their points. The
bullet 1.13.0.0, the histogram and box plot 1.12.0.0 change only in what they bundle.
Since 1.11.0.0 (histogram, box plot) and 1.12.0.0 (bullet, dumbbell; 2026-12-24) what the visual leaves out is said on a
line under the drawing ([render.md](../dev/render.md#limits-of-bicrafts-own-visuals), G462, G110).
Since 1.10.0.0 (histogram, box plot) and 1.11.0.0 (bullet, dumbbell) a row's value is written with its own
dynamic format ([community-visuals.md](../dev/community-visuals.md#dynamic-format-strings), G345).

| kind | Display name | guid (visual type) | Roles (kind, most fields) |
|---|---|---|---|
| `histogram` | BIcraft Histogram | `bicraftHistogram4C8E1A7D3F9B2E6A0D5C` | `values` (Grouping, 1): the numeric column; `frequency` (Measure, 1): each value's weight |
| `bullet` | BIcraft Bullet | `bicraftBullet9A3D6F1C8E2B5A7D4F0E` | `category` (Grouping, 1); `value` (Measure, 1); `target` (Measure, 1); `bands` (Measure, 4): band thresholds; `maximum` (Measure, 1); `tooltips` (Measure, 5, since 1.6.0.0) |
| `box_plot` | BIcraft Box Plot | `bicraftBoxPlot2E7B4D9A1F6C3E8B5D0A` | `category` (Grouping, 1): one box per value; `sample` (Grouping, 1): the items whose values make the distribution; `value` (Measure, 1) |
| `dumbbell` | BIcraft Dumbbell | `bicraftDumbbell6F1A8C3E9D2B7F4A0C5E` | `category` (Grouping, 1); `start` (Measure, 1); `end` (Measure, 1); `tooltips` (Measure, 5, since 1.6.0.0) |

The histogram and box plot 1.10.0.0, the bullet and dumbbell 1.11.0.0 also hold G151's second step (2026-12-23): the
dumbbell's legend has a title and the visual's sides; the bullet and dumbbell name their Tooltips well in
`tooltips.roles`; the others change only in what they bundle.

Since 2026-12-03 all four are 1.4.1.0: only the shared reader of a measure's row colours they
bundle moved to the runtime, for the chart pack's fx (G151); nothing they draw changed.
On 2026-12-23 the dumbbell is 1.10.0.0: a legend too long for its row scrolls and says how many entries
are out of view (G315); the histogram and box plot 1.9.0.0 and the bullet chart 1.10.0.0 change only the
shared code they bundle.
Since 2026-12-30 the four are 2.0.0.0: plain by default, a drawing of its own for Bold ([visual-look.md](visual-look.md), G1212).
The bullet chart was version 1.3.5.0, the histogram and box plot 1.3.6.0, the dumbbell 1.3.8.0
(2026-12-02: every number in French marks, below; the histogram and box plot's 1.3.5.0, 2026-12-02: the
histogram's density bars and curve, the box plot's notches and violins, G110; raised with every change of its TypeScript or of what it
bundles; 1.3.1.0 and 1.3.3.0 changed only the package icon, G111; 1.3.4.0, 2026-11-25, bundles the runtime's text settings and the
Spec layout's series and numbers, G119, and changes nothing these visuals draw; 1.3.5.0, 2026-11-26, keeps the dumbbell's value labels
inside the visual, "Dumbbell and slope chart"; 1.3.3.0 and the dumbbell's 1.3.6.0 only the runtime they bundle, whose number
formatting reads commas right after the last decimal placeholder as scaling commas, 2026-11-27; 1.3.4.0 and the dumbbell's 1.3.7.0, 2026-12-02, take the Format pane's text cards, G119,
[bicraft-visuals-format-gaps.md](bicraft-visuals-format-gaps.md) "Added on 2026-12-02"). Since 1.1.0.0 they draw with BIcraft's look ([visual-look.md](visual-look.md)): the
format object `style` also holds `focus` (since 2.0.0.0), `preset`, `palette`, `rounded`, `gradient`, `shadow`, `card` (since 1.2.0.0), `pills` (since 1.2.0.0) and
`animation` (the Style card), and the colours follow the report theme; the Minimal preset draws
what 1.0.3.0 drew. Since 1.2.0.0 (the look's second pass): the card and value chips, larger
tick, name and value text, dark-background tokens, histogram and bullet labels on the look's
chips, the dumbbell's stem in the mix of its two ends' colours. Its package holds `src/visual.ts` (the entry: the visual's roles, tooltips and format
pane), `src/<kind>.ts` (the layout), `src/common.ts` (data, options and drawing helpers shared by
the four), `src/host.ts` (the `IVisual` they share), `src/spec.ts` (the Spec visual's number
formatting, ticks and primitives, reused) and `src/runtime/*.ts` (BIcraft's visual runtime,
[community-visuals.md](../dev/community-visuals.md) "Runtime"); its capabilities also carry
`privileges: []`, the default and canvas tooltips, `supportsLandingPage`,
`supportsEmptyDataView` and `supportsKeyboardFocus`, and since 1.3.0.0 `supportsHighlight`
(another visual's selection highlights them: "Highlights" below; before, it filtered them). The
icon is ours: each visual's own drawing (`bicraft_visuals::icons`, the UI icons' 24 × 24 grid),
rasterized at 20 × 20 into `assets/icon.png` (docs/dev/community-visuals.md "Icons").

### Data views

| kind | Categorical mapping |
|---|---|
| `histogram` | categories: `values` (top 30,000: each distinct value one row); values: `frequency` |
| `bullet` | categories: `category` (top 30,000; 100 before 1.12.0.0); values: `value`, `target`, `bands`, `maximum`, `tooltips` |
| `box_plot` | categories: `category` and `sample` (top 30,000 rows); values: `value` |
| `dumbbell` | categories: `category` (top 30,000; 200 before 1.12.0.0); values: `start`, `end`, `tooltips` |

A histogram over a column without a frequency counts each distinct value once: bind a count
measure (`COUNTROWS`) to `frequency` to count rows.

### Format options

Objects and properties of the format pane (and of `visual.set_bicraft_visual`'s `options`,
checked: an unknown option or a value out of range is refused):

| kind | Option | Type | Default |
|---|---|---|---|
| `histogram` | `bins.count` | whole number 1–200 | 10 |
| | `bins.size` | number ≥ 0 (0: from `bins.count`) | 0 |
| | `bins.time` | `none`, `days`, `hours`, `minutes`, `seconds`: what the values count; but for `none` the axis and the tooltips write them in hours and minutes, with their seconds where a step is under a minute, on steps of whole minutes, hours or days (since 2.7.0.0) | `none` |
| | `bins.cumulative` | bool: each bar counts its bin and the bins before it | false |
| | `bins.density` | bool: bars of density, their areas adding up to 1 (cumulative: shares of the total) | false |
| | `bins.curve` | bool: the density curve over the bars (not when cumulative) | false |
| | `colors.fill` | colour | `#1F6F8B` |
| | `labels.show` | bool | false |
| `bullet` | `bands.first`, `bands.second`, `bands.third` | % of the target, 0–1000 (0: no band) | 60, 80, 100 |
| | `colors.value`, `colors.target` | colour | `#1F6F8B`, `#333333` |
| | `labels.show` | bool | false |
| | `style.vertical` | bool: one column per row | false |
| `box_plot` | `box.mean`, `box.outliers` | bool | true, true |
| | `box.horizontal` | bool: the boxes as rows | false |
| | `box.notch` | bool: notched boxes | false |
| | `box.violin` | bool: a violin behind each box | false |
| | `box.shape` | `boxes`, `ranges`, `values` ("Ranges and each value" below) | `boxes` |
| | `box.center` | `median`, `mean`: what the dot of a range or the stroke of a shape marks | `median` |
| | `box.order` | `data` (as the report sorts them), `highest`, `lowest`: the groups by the middle value drawn, the mean where `center` draws it; equal ones, and those without a value, keep their order (since 2.7.0.0) | `data` |
| | `box.key` | bool: a key says what the marks of these two shapes stand for | true |
| | `colors.low`, `colors.middle`, `colors.high` | colours of the ranges' scale | from the boxes' colour |
| | `colors.fill` | colour | `#1F6F8B` |
| `dumbbell` | `style.slope` | bool: a slope chart instead of dumbbells | false |
| | `colors.start`, `colors.end`, `colors.line` | colour | `#1F6F8B`, `#E07A1F`, `#A6A6A6` |
| | `labels.show` | bool | true |

### Axes, plot area and borders

Since 2026-12-23 (G151), in the pane and in `visual.set_bicraft_visual`'s `options`; unset, each draws
as before:

| Option | Type | Default | Visuals |
|---|---|---|---|
| `axis.start`, `axis.end` | number: the value axis's range, moved out where it would hide a value | from the data | all four (new on the bullet) |
| `axis.gridlines` | bool | true; the bullet false (its bands carry the scale) | all four (new on the bullet) |
| `axis.gridWidth` | 0.5–10 px | 1 | all four |
| `axis.gridStyle` | `solid`, `dashed`, `dotted` | `solid` | all four |
| `axis.color` | colour of the axis line | the look's | all four |
| `colors.grid` | colour | the look's | all four (new on the bullet) |
| `plotArea.color`, `plotArea.transparency` | colour, 0–100 % | none, 0 | all four (not the slope chart) |
| `outline.show`, `outline.color`, `outline.width` | bool, colour, 0.5–10 px: the bars' border, the points' on the dumbbell and slope chart (since 1.13.0.0) | false, the look's label ink, 1 | histogram, bullet, dumbbell |
| `legend.align` | `start`, `center`, `end`: along its side (since 2.0.0.0) | `start` | dumbbell (not the slope chart) |
| `legend.position` | `Top`, `Bottom`, `Left`, `Right` (the sides since 1.11.0.0) | `Top` | dumbbell (not the slope chart) |
| `legend.showTitle`, `legend.titleText` | bool, text of at most 200 characters (since 1.11.0.0) | false, none | dumbbell (not the slope chart) |

The axis titles are the X axis and Y axis text cards' (`categoryAxis.showAxisTitle`,
`valueAxis.showAxisTitle` and their fonts): the fields' names, the category axis's along the names
and the value axis's along the scale, whatever the orientation. The histogram's Y title says what
its bars measure (the frequency's name, a count, a density or a share of the total). The box plot
takes the Data labels card for its medians.

The values are stored as PBIR literals of the visual's `objects` (`12D`, `true`, a fill's
`{solid: {color}}`), the entry without selector. The snapshot gives them to the renderer as
`bicraft_visual: {kind, options: {object: {property: value}}, cards, rules?}`; a value of the
wrong type or out of range falls back to its default in both drawers. `cards` (G146, as the
chart pack's `chart_pack.cards`, [chart-pack.md](chart-pack.md)) lists one card per format
object of the capabilities, each option with its control and its English and French names, and
`rules` the colours a measure sets row by row (`{"object.property": "[Measure]"}`): BIcraft's
own Format pane draws a row for every option above, with a "Bind to a measure" list under the
bullet's value colour and the dumbbell's start and end colours.

### Names in seven languages

Since 1.0.3.0 (2026-11-24) every data role, format card and format option of
`capabilities.json` carries a `displayNameKey` (`Role_<role>`, `Object_<object>`,
`Object_<object>_<property>`; since 1.1.0.0 also each item of a drop-down list,
`Object_<object>_<property>_<value>`) next to its English `displayName`, and the package's
`.pbiviz.json` carries `stringResources: {"en-US": {key: text}, "fr-FR": {key: text}}`, the
localization Microsoft Learn describes ("Add the locale in Power BI for Power BI visuals":
`displayNameKey` in capabilities.json, `stringResources/<locale>/resources.resjson` in the
project), packaged where the MIT `powerbi-visuals-webpack-plugin` (`src/extractor/localization.js`,
`getVisualConfig` in `src/index.js`, commit 8abcf7a5) puts them. Since 2026-12-23 (G311)
there are seven: `de-DE`, `es-ES`, `pt-BR`, `ja-JP` and `zh-CN` beside those two. The phrases are
BIcraft's own, translated from the meaning of the English (`crates/render/src/visual_words/`,
[community-visuals.md](../dev/community-visuals.md#languages)); a name without its translation fails the
build. The format pane's cards are drawn in the host's language by `getFormattingModel`. Not yet seen
in a Desktop in another language than English.

### Dates in labels

Since 1.0.3.0 a date category (bullet and dumbbell row names, box names and the box tooltip, a
row tooltip's text cell) is written with its column's format string (the data view's
`source.format`; in the renderer the snapshot column's `fmt`), in the language of the host's
locale (the renderer: the UI language), English or French: a named format as the report's
visuals draw it (`Short Date`, `Long Date`, `General Date` with its time, `d`, `D`, `G`, `T`,
`t`…), else a date/time format string by the DAX `FORMAT` rules (`dd/mm/yyyy`, `mmm yyyy`,
`hh:nn`, `AM/PM`; `m` is minutes after an hour or before seconds). The TypeScript
(`dateLabel` in the runtime's `format.ts`) and the Rust (`bicraft_render::date_label`, over
`bicraft_locale`'s `FORMAT` code) are twins held equal on a corpus of 47 formats × 8 dates × 2
languages (`date_labels_match_the_renderer`). Without a format string, or with one that is not
a date format, the label stays `YYYY-MM-DD[ HH:MM]`. Box categories are still told apart by
their value: two dates of one month under `mmmm yyyy` are two boxes with the same label.

`General Date` keeps the time at midnight: Power BI Desktop 2.159.1231.0 (French, 2026-11-24)
wrote a General Date dateTime column's midnight as `05/01/2026 00:00:00` in its own table and
slicer, and BIcraft's Sankey nodes on that column read the same, so the rule stays.

## Layouts

Both drawers compute the same primitives (those of the Spec visual: `rect`, `line`, `path`,
`circle`, `text`, in the visual's pixels, rounded half up to hundredths), with the Spec
visual's text width estimate, number formatting and "nice" linear domains
([spec-visual.md](spec-visual.md) "Layout"). Padding is 8 px; a y axis takes 36 px on the left,
an x axis 18 px at the bottom; nothing is drawn when the plot would be under 8 px. X tick labels
stay inside the visual and one that would come within 4 px of the previous one is skipped.

### Histogram

The rows with a number in `values` and, when `frequency` is bound, a positive frequency (else a
weight of 1). With `bins.size` > 0, bins of that width start at the largest multiple of it not
above the smallest value, `floor((max − start) / size) + 1` of them (each `[from, to)`); for more than
200, `size` is the least multiple of it that makes 200 or fewer, so that the bins stay on the steps of the data (2.6.1.0; before,
200 over the same range, every few of which held a step more), which the visual says since 1.11.0.0. Else `bins.count` bins of equal width from the
smallest value to the largest (the largest in the last bin); a single distinct value gets one bin
of width 1 around it. A bin's count is the sum of its weights.

With `bins.cumulative` (since 1.0.2.0) each bin's count is the running sum of the counts up to
it (its tooltip gives the range from the first bin's start, and it selects the rows of every
bin up to it, at most 5,000). The x scale runs from the first bin's start to the last bin's end
(ticks at a nice step); the y scale from 0 to the largest count. Bars are contiguous with a 1 px gap (none under 3 px wide),
gridlines at the y ticks, value labels (`labels.show`) 7 px above each bar.

With `bins.density` (since 1.3.5.0) a bar's height is its count divided by the total weight
and the bin width, so the bars' areas add up to 1; with `bins.cumulative` too, each bar is its
running count divided by the total weight (the last bar is 1). The y scale and the labels follow
the heights; the tooltip adds `Density` / `Densité` (cumulative: `Share of the total` / `Part du
total`). With `bins.curve` (since 1.3.5.0, not drawn when cumulative) the weighted values'
density ("Density" below) at 64 points from the first bin's start to the last bin's end is drawn
over the bars as a line (2 px, Minimal 1.5 px, the bars' colour mixed with 35 % black), in
density when `bins.density` is on, else multiplied by the total weight and the bin width (the
count a bin of that width would hold); the y scale covers it.

Since 2026-12-30 (G1219) the curve has an edge of the page's colour under it, which parts it from the bars (in high
contrast too), and on a dark page it is light; the X axis of a wide histogram has up to ten marks rather than five.

### Bullet chart

One row per category (at most 100, and as many as get 3 px of height; since 1.12.0.0 the others are counted under
the drawing; without a category, one row). Band thresholds: the `bands`
fields (sorted), else `bands.first/second/third` percent of the row's target (none without a
target). One scale for every row, from 0 (or the smallest value) to the largest value, target,
threshold or maximum, nice. In each row (height 70% of its share, at most 32 px): the bands from
the scale's start to each threshold and the last one to the row's `maximum` (else the scale's
end). Since 1.4.0.0 (G146) the bands are one colour, `bands.color` (default the value's colour),
translucent: the lowest band at `bands.opacity` percent (default 30), band `j` of `n` at
`opacity × (n − j) / n`, so each next band is lighter (before 1.4.0.0: opaque grey shades). The
value is a bar from 0, `bar.thickness` percent of the band's thickness (default a third),
centred; its colour is `colors.value`, or row by row a measure's text when `colors.value` is a
measure (the format pane's fx: the rule sits in the `colors` entry whose selector is a data view
wildcard, `matchingOption` 0, as the format pane declares it; the evaluated colours reach the
visual in the first category's `objects`, BIcraft's reading of the public custom visuals API
and its sample bar chart; BIcraft's engine writes them as `data.row_colors`). Power BI Desktop
2.160.1151.0 drew a bullet's colours from such a measure row by row when the bullet had a
category; **without a category** it drew the static `colors.value` (wildcard `matchingOption` 0
or 1 alike), since the rule is evaluated per category instance and there is none. BIcraft's
engine and renderer follow it (no `row_colors` without a bound category role); a one-row bullet
whose colour must follow a measure needs a category, even a one-value one. The target is a tick `target.width` px wide (default 3, Minimal 2) over
`target.length` percent of the band's thickness (default 70), centred. When every target is 1
(the values are ratios to their target) the scale, the ticks and the value labels are percents
(`100%`, French `100 %` with a no-break space). A hidden value axis (`valueAxis.show` false)
takes no room: no 18 px strip and no axis line, so a 32 px frame still draws its bullet. Category
labels (11 px, at most 24 characters, the label column at most 40% of the width) on the left;
value labels (`labels.show`) 4 px past the bar's end. `style.card` false draws no card.

With `style.vertical` (since 1.0.2.0) each row is a column on the same scale, now vertical: the
plot from 44 px (the y axis labels) to the right, 14 px from the top, 18 px above the bottom when
there is a category. Each column is 70% of its share of the width, at most 32 px; bands from
the scale's start up to each threshold, the value as a bar `bar.thickness` of the column wide
from 0, the target as a tick over `target.length` of the width (a hidden value axis leaves no
left margin), value labels 7 px above the bar's end (below it for a
negative value), category names (10 px, cut to the column's width less 4 px) under the axis.

Since 2026-12-30 (G1219) the values of lying bullets stand in one column past the bands, aligned at its end, whatever the
bars and the targets; upright ones keep theirs at the bars' ends.

### Colours of the four chart visuals (1.4.0.0, G146)

Every colour these visuals draw from data has a format option in `colors`, its default the
earlier drawing: the histogram's `curve` (the density curve, default the bars' colour mixed 35%
towards black) and `grid`; the box plot's `median` (default Minimal the boxes' colour, else mixed
25% towards black), `mean` (default the look's label ink), `outliers` (default the boxes'
colour) and `grid`; the dumbbell's `grid`; the look's gridline ink is every `grid` default. The
bullet's and the dumbbell's per-row colours (`colors.value`; `colors.start`, `colors.end`) also
take a measure row by row (fx, see "Bullet chart"). The axis lines and the slope chart's
verticals and leader lines keep the look's neutral axis ink, and the text colours come from the
text cards.

### Value axis card (1.5.0.0, G146)

The histogram, the box plot and the dumbbell have an `axis` object for their value scale (the
histogram's counts, the box plot's values, the dumbbell's and slope chart's values): `start` and
`end` (numbers; unset: from the data, nice), each moved out to the nearest value it would
otherwise hide, so the range never hides data; a set bound is kept as given, not rounded;
`gridlines` (default on); and `title` (default off; histogram and box plot only): the value
column's name, 16 px below the axis's labels (the histogram, the horizontal box plot) or turned
on the left of a vertical box plot, in the value axis's text. The dumbbell has no title: its
legend names both values. Left out, with the reason: a range bound to a measure (fx), since
Power BI applies conditional formatting in a custom visual's pane to colours only; a target well
on the dumbbell (a comparison of two values; the bullet is the goal chart); a target on the
histogram and the box plot (no meaningful goal for a distribution).

### Container and Style card (G146 audit, 2026-12-04)

The visual's container (the General cards Power BI gives every visual) and the Style card
(`style`, the look's options) both touch the outline, the shadow, the title and the padding.
What each one does, and where BIcraft's renderer stands:

| Element | Container (General) | Style card | BIcraft's renderer | Result |
|---|---|---|---|---|
| Outline | Visual border (`border`: show, colour, radius, width; off by default), drawn by Power BI around the visual | `style.card`: a surface behind the plot with a 1 px edge, 1 px inside the visual (on except in Minimal) | Draws both: the container's border around the visual, the card from the same layout as the TypeScript | Two separate choices, no conflict: with both on, the card's edge shows just inside the border; a report that wants one line turns the card or the border off |
| Shadow | Shadow (`dropShadow`), drawn by Power BI outside the visual | `style.shadow`: the shadow of the marks (Bold's bars, cards, discs), inside the plot | Draws the marks' shadow; the container's shadow is not drawn, for any visual type | No overlap; the missing container shadow is a renderer limit shared by every visual, not one of these four |
| Title | Title (`title`, `subTitle`), drawn by Power BI above the visual's area | None (the value axis's `axis.title` is an axis title inside the plot) | Draws the container's title; the plot starts under it as Desktop 2.159.1231.0 placed it | Consistent |
| Padding | Padding (`padding`), which shrinks the area Power BI gives the visual | None (the layouts keep their own 8 px inside) | Takes the container's padding off the visual's box before the layout | Consistent; with no padding in the report or theme the renderer uses 5 px, the viewer's default for visuals that are not built-in charts (Desktop's default for custom visuals not measured) |

### Box plot

The rows with a number in `value`, grouped by the `category` value (first appearance order, at
most 100 boxes, the categories without one counted under the drawing since 1.11.0.0; without a category, one box). For each box, the sorted values give the quartiles
by linear interpolation between order statistics (`h = (n − 1) p`, Excel's QUARTILE.INC); the
whiskers end at the furthest values within 1.5 IQR of the box (Tukey's fences); values beyond
are outliers (at most 500 drawn per box, the others counted the same way); the mean is the arithmetic mean. The y scale covers the
whiskers, the mean (when shown) and the outliers (when shown), nice. Each box is half its band (at
most 48 px), filled at opacity 0.3 with an outline, a 2 px median line, whisker stems and caps,
the mean as a dark dot, outliers as dots at opacity 0.6; category names below. With
`box.horizontal` (since 1.0.2.0) the same boxes lie along rows: the values on an x axis at the
bottom (18 px) with vertical gridlines, one row per box from the top, the category names (10
px, at most 24 characters, a column of at most 40% of the width) on the left.

With `box.notch` (since 1.3.5.0) each box is a ten-point outline (a polygon at the box's
opacity, 0.3 Minimal plain or 0.22, with a 1 px, else 1.5 px, edge of its colour) that narrows
to half its width at the median, from `median − 1.58 IQR / √n` to `median + 1.58 IQR / √n`,
each end kept within the box (a rough 95 % interval of the median: two boxes whose notches do
not overlap have medians that likely differ); the median line is as wide as the notch. With
`box.violin` (since 1.3.5.0) each box whose values spread gets a violin behind it: the density
of its values ("Density" below) at 32 points from its smallest to its largest value, mirrored
on both sides of the box's centre, its widest point 80 % of the band (at most 96 px); a polygon
at opacity 0.16 (Minimal 0.2) with an edge of the box's colour. The box is then a quarter of
the violin's width, and the value scale covers every value. A box of a single value or of
equal values has no violin.

With a notch the mean's dot stands beside the waist, at its own value, rather than over it (G1219). On a dark
page the median is lighter than the box, not darker.

### Ranges and each value

These shapes, and every correction of G1219 on this page, are of version 2.0.0.0 of the visuals: BIcraft draws a report that holds an
earlier version without them, as Power BI does.

Two other shapes of the box plot (G1218, 2026-12-30; `crates/render/src/bvis_spread.rs`, `bvis/box_spread.ts`), off
unless `box.shape` asks for one. Both draw one lying row per category, scroll and count their categories as the
boxes do, and give each category the same unit: its tooltip, selection, highlight and place for the keyboard.
`box.horizontal`, `box.notch`, `box.violin`, `box.mean` and `box.outliers` have no effect on them.

- **`ranges`**: a pale track over the whole scale and on it a bar from the lowest to the highest value, at most
  8 px thick; a ring at the median or the mean; both ends in figures, in a column at each side of the scale
  (the Data labels card). The bar is coloured by value over the range of all the categories, in pieces of
  3.4 px (at most 4,000 pieces a visual): from `colors.low` to `colors.high`, through `colors.middle` when it is
  set. Unset, they are shades of `colors.fill`: the lightest one that has 3:1 on the page, and one 40 % towards
  black, or towards white on a dark page. The scale's own numbers and gridlines come only when asked for
  (`valueAxis.show`, `axis.gridlines`): the figures say the values. The figures give way where the scale would
  have less than 48 px. A category of one value is a mark as wide as it is high.
- **`values`**: the density of the values ("Density" below, at 64 points, from 15 % of the range before the
  lowest value to 15 % after the highest, within the scale), each category's highest point as high as the
  others'; under it a point per value; a stroke across both at the median or the mean, its value over it.
  The points are spread down their strip by the golden ratio, so a point's height means nothing. A row takes
  at least 26 px.
- **At most 3,000 points** a visual, shared between the categories in view (30 each at least). Past its share a
  category draws a sample: values taken evenly from the sorted ones, the lowest and the highest among them; the
  density and the median are those of every value. The line under the drawing says how many have no point.
  Why 3,000: Chromium 27 ms to make and draw 3,000 circles, 105 ms for 12,000, 306 ms for 30,000 (measured
  2026-12-30, 4 cores, no graphics card), and in a row 400 px wide some 800 points already cover the strip.
- **The key** stands over the rows in a visual at least 110 px high.
- **The histogram has no such shape**: its rows are distinct values with a frequency, so a point per row would
  show a value met forty times as one. A box plot without a category draws one row for the whole.

### Density

The density curve and the violins share one estimate, written the same in both drawers: a
Gaussian kernel density of the weighted values (weight 1 for the box plot), with the bandwidth
`1.06 σ N^(−1/5)` (σ the weighted standard deviation, N the total weight: the usual rule of
thumb for a normal kernel), each value's kernel cut 8 bandwidths away. Values that do not
spread (σ = 0) give no curve. The estimate costs a pass over the values per point (at most
30,000 values × 64 points).

### Dumbbell and slope chart

One row per category (at most 200, and as many as get 3 px of height; since 1.12.0.0 the others are counted under the
drawing). As a dumbbell: a legend row (the two field names and
colours), one row per category with a 2 px line between its two values and a dot at each (radius
30% of the row, 2–6 px), the smaller value's label on the left of its dot and the larger's on
the right, vertical gridlines at the ticks, the scale (not from zero) on the x axis, category
labels on the left. As a slope chart (`style.slope`): the field names above two vertical axes,
start on the left and end on the right, one line per category from its start to its end with a
dot at each, and labels `Category value` on the left and `value Category` on the right (label
columns at most 30% of the width each). A row without one of its values draws that dot only.
Since 1.0.2.0 the slope chart's labels on each side are moved apart: taken from the top (ties in
row order), each at least 11 px below the one before, then moved up where they would pass the
axes' bottom; a label keeps its dot's height when nothing is near. Since 1.3.1.0 the dumbbell's
value labels are moved apart the same way, but only between labels whose horizontal spans (the
text's estimated width, plus the chip's padding with value chips) come within 2 px of each other:
in their order from the top, each at least the value text's size plus 1 px (plus 6 px with
chips) below the ones it meets, then moved up where they would pass half a text height above the
axis; labels far apart along the scale stay on their rows. Since 1.3.1.0 a slope or dumbbell
label moved more than 1 px from its dot gets a thin leader line (0.75 px, the axis colour) from
the dot's edge to the label's near end. Since 1.3.2.0 labels stay inside the plot: a dumbbell's
value label is never placed above the first row's centre or half a value text below the plot's
top, whichever is higher, and a slope chart's never above its axes' top; the labels the moves
would push there are left out (their values stay in the tooltip) and the others are moved apart
again without them (`fit_inside` / `fitInside`, in each drawer). 1.3.1.0 pushed them above the
plot, over the legend and past the visual's top edge ("Seen in Desktop"). Since 1.3.5.0 (2026-11-26) a dumbbell's value
labels also stay inside its width: the margin left of the scale holds the widest smaller value's
label and the margin right of it the widest larger value's (its estimated width, plus the chip's
padding, plus the dot's gap and 2 px; at least the look's margin of 1.3.4.0, at most 30% of the
plot beside the category names); where a margin capped at 30% still leaves a label no room it
goes on the other side of its dot, and is left out when neither side has room. 1.3.4.0 kept a
fixed margin, so a wide value at the scale's end ran past the visual's right edge and was cut
(`2,435,57`), and a wide smaller value at its start ran over the category names.

Since 2026-12-30 (G1219) two dots of a row never touch: they get smaller together, down to a radius of 3.5 px, and where
even those would touch the end's dot lies, half as wide, on the start's, so that two equal values are both seen.

## Runtime

The visuals use BIcraft's visual runtime ([community-visuals.md](../dev/community-visuals.md)
"Runtime"): the landing page (with no field bound: the visual's name and the roles to fill, in
English or French); a message naming the required roles still empty (histogram `values`; bullet
`value`; box plot `sample` and `value`; dumbbell `category`, `start` and `end`); tooltips through
the host; selection and cross-filtering; the context menu; keyboard focus; high contrast.

What one selects:

- **histogram**: a bin, that is every distinct value in it (an array of selection ids, at most
  5,000); the tooltip gives the bin's range (`from – to`, in the column's format) and its count;
- **bullet**: a row's category value; the tooltip lists the row's fields, the `tooltips` well's
  measures among them (since 1.6.0.0; `visual.set_bicraft_visual` moves a source visual's
  Tooltips well there; the histogram and box plot have no such well, each of their units being
  many rows);
- **box plot**: a box's category value, that is every row of the box (an array of selection ids, at
  most 5,000: Power BI gives one identity per category and sample row; seen in Desktop
  2.159.1231.0, 2026-11-24, where the first row's id selected one sample); the tooltip gives the count,
  maximum, third quartile, median, first quartile, minimum, mean and outlier count;
- **dumbbell**: a row's category value; the tooltip lists the row's fields.

The first element of each unit (a bar, a box, a dot) is its tab stop. In high contrast, bullet
bands and box fills become outlines over the background, a dumbbell's start a ring
([visual-look.md](visual-look.md#high-contrast)); everything else takes the foreground.

A unit made of several category values (a histogram bin) is selected when all its ids are
among the host's selection; its context menu is the first value's.

## Highlights

Since 2026-11-24 (chart visuals and pack 1.3.0.0, Spec 1.4.0.0) BIcraft's visuals that have a
measure role declare `supportsHighlight` in `capabilities.json`: nine of the ten, all but the
Venn diagram. Microsoft Learn's "Highlight data points in Power BI visuals" describes the
contract: with `supportsHighlight` the categorical data view keeps the full `values` of each
value column and adds a `highlights` array beside them, of the same length, `null` for a value
that is not highlighted and the highlighted part otherwise (less than the value for a partial
highlight). Highlights come on value columns only, so a visual without a measure role (the Venn
diagram: item and set are both groupings) gets nothing to draw and keeps being filtered. The
runtime reads `highlights` from the value columns (`bvis/common.ts` `dataOf`,
`chart_pack/base.ts` for the role `measureRole` names, the Spec visual's `visual.ts`); the twin
layouts take them in their golden form (`highlights` beside `values`, or beside `rows` for the
pack) and from the snapshot's `data.highlights` (`crates/render`: `bvis::data_of`,
`chart_pack::input_of`, `spec::data_of`).

Two ways to draw a highlighted visual, chosen per visual:

| Visual | Highlighted | Why |
|---|---|---|
| Spec | a bar or rect from zero on a value field: the full bar at 40 % of its opacity, the highlighted part drawn over it from the same baseline; points, rules, texts, line vertices and labels of a row with no highlighted value dimmed | a bar's length is its value; a point or a line has no part |
| Histogram | bins none of whose rows has a highlighted frequency dimmed | a bin is built from samples; a part of a count would mix weights and samples |
| Bullet | the value bar at 40 % and its highlighted part over it (bands and target as they are) | the bar is the value |
| Box plot | boxes none of whose samples is highlighted dimmed | quartiles of a part are a different distribution, not a share |
| Dumbbell, slope | rows with neither end highlighted dimmed | two values per row, no share to draw |
| Org chart | nodes whose row is not highlighted dimmed (its card; the texts stay) | a node is a person, not an amount |
| Venn | no `supportsHighlight` (filtered, as before) | no value column, so no highlights |
| Marimekko | each segment at 40 % and its highlighted part from its foot, in proportion of the segment's value (the column widths stay the full values') | a segment's area is its value |
| Calendar heatmap | each day's cell at 40 % and its highlighted part filling it from its foot, in proportion of the day's value (the colour stays the full value's) | a cell's colour is its value; the part shows the share |
| Sankey | each ribbon at 40 % and its highlighted part along its top edge, as thick as the highlighted weight; nodes none of whose links is highlighted dimmed | a ribbon's thickness is its weight |

Dimming is 40 % (`HIGHLIGHT_DIM` in `runtime/style.ts` and `crate::look`, the selection's
dimming too): a dimmed full mark is drawn by the layout (its opacity times 0.4, both layouts
compare it), a dimmed unit, node or row is drawn by the interactions (the runtime's `fade` on its
targets, the renderer's `own_hits::Target::faded`), as a selection dims points. A highlighted part
is clamped between zero and the value (`part`); a part of zero, or a row whose highlight is
`null`, draws no part. A visual with no highlighted row at all is entirely dimmed.

In BIcraft's own interactions (`crates/engine/src/interact.rs` `can_highlight`), a data-point
selection elsewhere highlights one of these visuals; with no field in its measure roles it gets
no `highlights` and keeps all its rows, drawn as it is (`merge_highlights`); page
`visualInteractions` rules and the report setting `defaultFilterActionIsDataFilter` apply as for
the built-in visuals, and slicers still filter. Edit interactions offers Highlight towards them.

Seen in Power BI Desktop 2.159.1231.0 (Store edition, French UI, 2026-11-24), on a PBIX the
`bicraft` CLI wrote with the ten, a built-in column chart, a table and a card on one category:

- Edit interactions offers Filter, Highlight and None on the nine, Highlight chosen by default;
  on the Venn diagram, the table and the card, Filter and None, Filter chosen.
- A bar of the column chart, then a row of the table, as the selection: the nine drew their
  highlighted parts and dimmed units as `bicraft-cli render` draws the same selection
  (`view.interact` then `report.render`); the Venn was filtered. Neither showed the org chart's
  dimmed cards distinctly (its texts stay).
- A visual declaring `supportsHighlight` with no field in its measure roles (a histogram without
  a frequency, an org chart without a value, a Spec visual on a category only) received an update
  with all its rows and no `highlights`, and its drawing did not change: BIcraft filtered it until
  this check and now leaves it as it is (`a_bicraft_visual_without_a_measure_field_is_highlighted_unchanged`,
  seen failing first). A visual missing a required role kept its landing page.

## Checks

- `crates/render/src/bvis_tests.rs`: bins by count and by size, the 200-bin cap, quartiles,
  fences and outliers, options falling back to defaults, and hostile data (blank, text, huge,
  tiny values, wrong shapes, every size including NaN and zero) for every kind.
- `crates/engine/tests/report/bvis_tests.rs`: 30 cases (since 1.0.2.0 also the cumulative
  histogram, vertical bullets, horizontal boxes and a crowded slope chart whose labels end at
  least 11 px apart; since 1.0.3.0 five with date categories in French and English formats;
  since 1.3.1.0 two crowded dumbbells, Modern and Minimal with chips, whose close start labels end
  12 px apart with leader lines while the end labels stay on their rows where they clear each
  other; since 1.3.2.0 a dumbbell and a slope chart of twenty close rows in a short visual whose
  labels cannot all fit: every label stays inside the plot and the ones left over are left out,
  seen failing on 1.3.1.0, where the crowded dumbbells' top labels sat above the plot).
  The Rust layouts are held to
  `bvis_golden.json` (`BICRAFT_BLESS=1` rewrites it) and must draw what the data says (bins,
  bands, outliers, joined rows, labels); the TypeScript layouts, compiled by `bicraft_tsbuild`,
  run under Node when Node is on the PATH and must give the same primitives (to 0.011 px), with
  every hit naming a drawn primitive and a unit; without Node the comparison prints a note and
  passes. The packaged capabilities validate against the API's `schema.capabilities.json` and
  declare every option. `visual.set_bicraft_visual` embeds the four packages (registered, no
  issue), converts column charts and a table (columns to grouping roles, measures to measure
  roles, the rest dropped), sets and removes options, and `report.render` and
  `report.export_pdf` report the four visuals `drawn`; the packages, types and options survive
  PBIP and PBIX round trips; bad kinds, options and values are refused with the report
  unchanged.
- `crates/engine/src/bvis.rs`: every package builds and reads back under its guid.

## Seen in Desktop

Power BI Desktop 2.159.1231.0 (2026-11-23) opened a PBIX written by
`set_bicraft_visual_embeds_converts_and_the_renderer_draws_it` without a message about the
visuals: the histogram (4 bins, the fill colour set by `options`), the bullet chart (bands,
target marks, bars), the slope chart (`style.slope`) and the box plot drew the same shapes as
`report.render`. Only a screenshot was taken that day.

On 2026-11-24 the same Desktop ran the four from a PBIX `bicraft` wrote with `visual.add`
([community-visuals.md](../history/community-visuals.md#seen-in-desktop-215912310-2026-11-24) "Seen in Desktop"): tooltips with
formatted values, selection, Ctrl+click and cross-filtering of a column chart, the column chart's
selection filtering them, the context menu, the landing page of a Bullet without Value, the format
pane's French cards, and the histogram's bin count and labels changed there, saved (`5L`, `true`)
and read back by BIcraft. Found and fixed (1.0.1.0): the box plot selected only its first row,
the renderer drew no default title over the four (Desktop does: "People par Score"), and the
keyboard focus was lost after a selection. High contrast was not checked.

Version 1.0.2.0 in the same Desktop (2026-11-24), from a PBIX `bicraft` wrote with
`bins.cumulative`, `style.vertical`, `box.horizontal` and `style.slope` on (the slope chart over
12 names, so its labels are moved apart): the four drew the same shapes as `bicraft-cli render`, and
the format pane showed the new options as toggles, on (Cumulé, Vertical, Horizontal, Graphique de
pente). The exported histogram package imported through Desktop's Import a visual from a file
drew Score's bins with People as the frequency ([community-visuals.md](../dev/community-visuals.md)
"Outside BIcraft").

Version 1.1.0.0 in the same Desktop (French UI, 2026-11-24): the Build pane shows the four's roles
in French (Valeurs, Fréquence; Catégorie, Valeur, Cible, Plages, Maximum; Catégorie, Échantillon,
Valeur; Catégorie, Début, Fin), and they draw under the Modern, Bold and Minimal looks as
`bicraft-cli render` draws them ([visual-look.md](visual-look.md) "Seen in Desktop"); their
interactions with a column chart, a table, a card and slicers are in
[community-visuals.md](../history/community-visuals.md#interactions-with-built-in-visuals-215912310-2026-11-24) "Interactions with built-in visuals".

The dumbbell 1.3.1.0 in Power BI Desktop 2.160.1151.0 (French UI, 2026-11-25), from a PBIX
`bicraft` wrote with the six close teams of the `slope_crowded` golden case as a slope chart and
the thirteen rows of `dumbbell_crowded` as dumbbells (Modern at 360 × 200, Minimal with chips at
360 × 260): the slope chart's labels were moved apart with their leader lines, and both
dumbbells drew as `bicraft-cli render` draws them. On those dumbbells the close start labels need
more height than the plot has, so both drawers push the top ones above the plot, over the legend
and past the visual's top edge (clipped by Desktop's frame) ([chart-pack.md](chart-pack.md)
"Seen in Desktop"). Fixed in 1.3.2.0 ("Dumbbell and slope chart"), checked by the golden cases,
seen in Desktop 2.160.1151.0 on 2026-12-01 as `bicraft-cli render` draws it ([chart-pack.md](chart-pack.md) "The 2026-11-25 changes in Desktop").

The histogram and box plot 1.3.5.0 in Power BI Desktop 2.160.1151.0 (Store edition, French UI,
2026-12-02), from a PBIX `bicraft` wrote (synthetic `#table` data): a histogram of six bins with
density bars and the density curve, a box plot with notches and violins, and a horizontal violin
box plot. Each drew the same shapes and texts in Desktop as `bicraft-cli render --lang fr-FR`;
the Format pane showed Intervalles, Couleurs, Étiquettes de données, Axe X, Axe Y, Style
(histogram) and Boîtes, Couleurs, Axe X, Axe Y, Style (box plot). Both drawers alike write the
density axis's ticks with a point (`0.015`) in French. Fixed in the bullet 1.3.5.0, histogram
and box plot 1.3.6.0 and dumbbell 1.3.8.0 (2026-12-02): the axis ticks, value labels and numeric
category names take the marks of the labels' language in both drawers (`0,015`, `1 985 400` with
a no-break space; `localNum` / `local_num` over the tick and label text), golden cases
`hist_density_fr`, `bullet_rows_fr`, `dumbbell_wide_values_fr` and `dumbbell_slope_fr` and the test
`french_layouts_write_french_marks` seen failing on both drawers first; not yet opened in Desktop.
High contrast was not checked.
