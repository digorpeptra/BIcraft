# BIcraft Waterfall+ and BIcraft Gauge / KPI+

Sources: our own format. Two visuals of BIcraft's chart pack ([chart-pack.md](chart-pack.md)),
built the same way: the `IVisual` class in `crates/engine/src/chart_pack/<kind>_visual.ts`, the
layout in `crates/engine/src/chart_pack/<kind>.ts` and its Rust twin in
`crates/render/src/chart_pack/<kind>.rs`, on BIcraft's visual runtime
([community-visuals.md](../dev/community-visuals.md) "Runtime") and look ([visual-look.md](visual-look.md)).
ROADMAP M12.3, added 2026-11-24 at the product owner's request. The requirements come from the
needs ledger ([community-visuals.md](../history/community-visuals.md#ledger) rows 2, horizontal waterfall with
subtotals, and 4, linear gauge against a target); the designs, drawings, names and code are
BIcraft's (no visual's code, text or image was read or copied).

| | Waterfall+ | Gauge / KPI+ |
|---|---|---|
| display name | BIcraft Waterfall+ | BIcraft Gauge / KPI+ |
| guid (visual type) | `bicraftWaterfallPlus3C5E7A9B1D2F4A6C8E0B` | `bicraftGaugeKpi9E1A3C5B7D2F4E6A8C0B1D3F` |
| name (`visual.add`, `bicraft-cli visual export`) | `bicraftWaterfallPlus` | `bicraftGaugeKpi` |
| version | 2.0.0.0 (plain by default, Bold, legends: [visual-look.md](visual-look.md), G1212, 2026-12-30); before it 1.0.21.0; the gauge 1.0.22.0 (the gauge's 1.0.22.0, its small multiples without room scroll (G1017, [render.md](../dev/render.md#items-that-scroll)), 2026-12-28; 1.0.21.0, how they give way in a small place (G1016, [render.md](../dev/render.md#in-a-small-place)), 2026-12-28; 1.0.20.0, only the shared code it bundles (G151), 2026-12-28; 1.0.19.0, what it leaves out is said under the drawing (G462), 2026-12-24; 1.0.18.0, each value's own dynamic format string (G345), a measure's colour on the total, the subtotals and the gauge's value (G151), 2026-12-23; 1.0.17.0, only the shared code it bundles (G315); wide Japanese and Chinese characters (G311), 2026-12-23; 1.0.16.0, G311 seven languages, G312 marks in high contrast, 2026-12-23; 1.0.14.0, the reading direction (G274), 2026-12-23; 1.0.13.0, the data labels' background (G146), 2026-12-04; 1.0.12.0, the rise and fall colours from a measure (fx, G151), 2026-12-03; 1.0.11.0, the axis titles (G151), 2026-12-03; 1.0.10.0, the Tooltips well (G151), 2026-12-03; 1.0.9.0, 2026-12-03, every ink, the gridlines, plot area, outline, target style and bar width in the format pane, G151; 1.0.8.0, 2026-12-02, the tooltips write a measure without a format string as the labels do, `Cumul 1 490`, below; 1.0.7.0, 2026-12-02, only the runtime it bundles, whose tooltips write a date field in its format; 1.0.6.0, 2026-12-02, the measures broken down by category and steps of several measures that select, G117; 1.0.5.0, 2026-12-02, the text cards and the value axis range, G119; 1.0.3.0 until 2026-11-27, 1.0.2.0, 1.0.1.0 and 1.0.0.0 until 2026-11-25; 1.0.3.0 only the runtime it bundles, G119; 1.0.4.0 the whole format string in its labels, below) | 1.0.19.0 (1.0.19.0, what it leaves out is said under the drawing (G462), 2026-12-24; 1.0.14.0 to 1.0.18.0, not described here; 1.0.13.0, the good and bad colours from a measure (fx, G151), 2026-12-03; 1.0.12.0, the scale and target label cards (G151), 2026-12-03; 1.0.11.0, the Tooltips well (G151), 2026-12-03; 1.0.10.0, 2026-12-03, every ink and the target width in the format pane, G151; 1.0.9.0, 2026-12-02, the tooltips write a measure without a format string as the labels do, below; 1.0.8.0, 2026-12-02, the trend date in its format in the tooltip, "Seen in Desktop"; 1.0.7.0, 2026-12-02, small multiples, G118; 1.0.6.0, 2026-12-02, the Data labels card for the value, G119; 1.0.4.0 until 2026-12-01, 1.0.3.0 until 2026-11-27, 1.0.2.0 until 2026-11-26, 1.0.1.0 and 1.0.0.0 until 2026-11-25; 1.0.2.0 only the runtime it bundles, G119; 1.0.3.0 the whole format string, the arc's variance and the KPI card's sparkline, "Gauge / KPI+"; 1.0.4.0 only the runtime it bundles, which now reads the scaling commas itself; 1.0.5.0 the arc's threshold ticks and needle and the sparkline's axis, each off by default, G118) |
| data roles | `category`, `group`, `subtotal` (Grouping), `target` (Measure), `values` (Measure, required, up to 8 fields), `tooltips` (Measure, up to 10 fields, since 1.0.10.0) | `trend` (Grouping), `value` (Measure, required), `target`, `min`, `max`, `threshold1`–`threshold3`, `previous` (Measure), `multiples` (Grouping, Small multiples, Multiples; since 1.0.7.0), `tooltips` (Measure, up to 10 fields, since 1.0.11.0) |
| data view | categorical: categories `category`, `group`, `subtotal` (top 30,000; 1,000 before 1.0.19.0), values `values`, `target` | categorical: categories `multiples` and `trend` (top 30,000 rows together; 1,000 before 1.0.19.0), values the eight measures |
| format objects | `waterfall`: `orientation` (`vertical`, `horizontal`), `showTotal`, `subtotalEvery`, `connectors`, `breakdown` (since 1.0.6.0); `colors`: `colorBy` (`sign`, `category`, `rule`), `increase`, `decrease`, `total`, `ruleValue`, `ruleAbove`, `ruleBelow`; `labels`: `mode` (`value`, `percent`, `both`, `none`), `fontSize`, since 1.0.13.0 `enableBackground`, `backgroundColor`, `backgroundTransparency`; `target`: `fill`; `style`; since 1.0.9.0 `waterfall`: `connectorColor`, `barWidth`; `colors`: `subtotal`; `target`: `width`, `style`, `varianceColor`; `valueAxis`: `gridlineShow`, `gridlineColor`, `gridlineThickness`, `gridlineStyle`, `axisColor`; `plotArea`: `color`, `transparency`; `outline`: `show`, `color`, `width` | `gauge`: `style` (`arc`, `bullet`, `kpi`), `compareTo` (`target`, `previous`), `lowerIsBetter`, `showTrend`, `ticks`, `needle`, `trendAxis` (since 1.0.5.0), `sameScale` (since 2.5.0.0); `range`: `min`, `max`, `target`, `threshold1`–`threshold3`; `colors`: `value`, `valueByBand`, `band1`–`band4`, `target`, since 1.0.10.0 `targetWidth`, `needle`, `ticks`, `scale`, `good`, `bad`, `trend`, `axisColor`; since 1.0.12.0 `scaleLabels` and `targetLabel`: `fontFamily`, `fontSize`, `color`; `style` |
| layout options | `orientation`, `showTotal`, `subtotalEvery`, `showConnectors`, `colorBy`, `increaseFill`, `decreaseFill`, `totalFill`, `ruleValue`, `ruleAbove`, `ruleBelow`, `labelMode`, `fontSize`, `targetFill`, `connectorColor`, `barWidth`, `subtotalFill`, `targetWidth`, `targetStyle`, `varianceColor`, `gridShow`, `gridColor`, `gridWidth`, `gridStyle`, `axisColor`, `plotColor`, `plotTransparency`, `outlineShow`, `outlineColor`, `outlineWidth` | `gaugeStyle`, `compareTo`, `lowerIsBetter`, `showTrend`, `thresholdTicks`, `needle`, `trendAxis`, `sameScale`, `min`, `max`, `target`, `threshold1`–`threshold3`, `valueFill`, `valueByBand`, `band1`–`band4`, `targetFill`, `targetWidth`, `needleColor`, `tickColor`, `scaleColor`, `goodColor`, `badColor`, `trendColor`, `axisColor`, `scaleLabelFamily`, `scaleLabelSize`, `scaleLabelColor`, `targetLabelFamily`, `targetLabelSize`, `targetLabelColor` |

Both declare `supportsHighlight`, their role and option names have a `displayNameKey` with
English and French `stringResources`, and their package icons are drawings of BIcraft's
(`bicraft_visuals::icons`: floating steps ending on a total with a target tick; a half ring of
three bands with a needle).

## One input, two drawers

As for the pack ([chart-pack.md](chart-pack.md) "One input, two drawers"): `rows` hold the cells
of the roles in the table's order, `formats` their columns' format strings, `options` the format
properties under their layout keys, `lang` `en` or `fr`, `theme` the report's colours, and
`highlights` the highlighted parts when another visual's selection highlights the visual.

The Waterfall+'s `values` role takes several fields: its rows are
`[category, group, subtotal, target, value₁, value₂, …]` (one cell per measure, at most 8), the
input's `names` are the measures' names, and each row's `highlights` entry is a list with one part
per measure. In BIcraft the renderer collects every column of the role
(`bicraft_render::chart_pack::multi_role`); the capabilities declare `values: {max: 8}` and the
registry lets `visual.add` place up to 8 fields there.

Numbers are written with their column's whole format string: by the runtime's `formatNumber` in
Power BI and by BIcraft's `FORMAT` rules (`bicraft_locale::vb`, grouped with the culture's display
separator) in BIcraft, so scaling commas and quoted text apply (`$#,0.00,,"M"` of 7,433,915 is
`$7.43M`, `#,0.0,," M€"` is `7,4 M€` in French, `#,##0,"K"` of 1,234,567 is `1,235K`); without a
format string both write `fmtAuto` (no decimals for a whole number, else two). A negative value
under a format with one section is written with the sign first (`-$40.00`). Percentages have one
decimal, `-37.5%` in English and `-37,5 %` in French. The Gauge / KPI+ does so since 1.0.3.0, the
Waterfall+ since 1.0.4.0 (2026-11-27); before, the Waterfall+'s labels went through the renderer's
`fmt_val`, which kept only the digits and the currency (`1,234,567` for `#,##0,"K"`), while its
Power BI drawing scaled them. Commas right after the last decimal placeholder are read as scaling
commas, moved before the decimal point (`scaleCommas` in the runtime's `formatNumber` since
2026-11-27, so every BIcraft visual reads them alike; `scale_commas` in the renderer), as the
dashboard that found the bug expected; DAX `FORMAT` itself leaves them out
([dax-functions.md](dax-functions.md)), and Desktop's own reading of them is not checked yet. The tooltips use the same formatting: since
the Waterfall+ 1.0.8.0 and the Gauge / KPI+ 1.0.9.0 (2026-12-02) also without a format string,
where they wrote the runtime's general format before (`Cumul 1490` in French in Desktop
2.160.1151.0, against `1 490` on the canvas; the renderer's tooltips wrote `1 401,5` against the
canvas's `1 401,50`). The Node cases `waterfall_unformatted_fr` and `gauge_unformatted_fr` and the
test `french_tooltips_group_measures_without_a_format` were seen failing first, on the TypeScript
and on the Rust. Not yet opened in Desktop. Arcs use a sine and cosine series written
alike in both languages, so both drawers agree to the hundredth.

## Waterfall+

- **Steps.** With one measure, each row with a number is a step, in row order: a bar floating
  from the running total before it to the running total after it. With several measures each
  measure is one step, its total over the rows, in field order (the category is not split).
  Since 1.0.6.0 `waterfall.breakdown` (layout key `breakdown`, off by default; Break each measure
  down by category, Détailler chaque mesure par catégorie) breaks each measure down: a step for
  each row with a number, in row order and labelled with its category, measure after measure in
  field order, each measure closed by a subtotal labelled with its name (`Subtotal` /
  `Sous-total` when it has none); `subtotalEvery` still applies, the group and flag roles do not.
  Each measure's total is then that of its rows, so a non-additive measure (a ratio, a distinct
  count) is better broken down than summed. Values above 10¹⁵ in size, texts and blanks are
  skipped.
- **Subtotals.** A subtotal bar (from zero to the running total) follows the last step of each
  group when the `group` text changes (labelled with the group), a row whose `subtotal` cell is
  set (true, a number other than 0, a text other than "", 0, false, no, non), and every N steps
  (`subtotalEvery`, 0 none, at most 100). Never first, never two in a row; one that would end the
  steps gives way to the total. At most 200 bars: since 1.0.19.0 the steps past them are one step, Other, so the
  total is of every row; before, it was of the bars drawn. When not every row was given (more than 30,000), there is no
  total, target or variance ([chart-pack.md](chart-pack.md#what-is-not-drawn-g462), [render.md](../dev/render.md#limits-of-bicrafts-own-visuals)).
- **Total.** `showTotal` (default on) adds a final bar from zero to the end total.
- **Orientation** (`waterfall.orientation`). `vertical` (columns, categories along the foot, value ticks on the
  left), `horizontal` (bars top to bottom, names on the left, value ticks at the foot), `statement` (below) or
  `auto`, the default since G1214: upright, unless a name would be cut or left out under its bar, or a value
  with its percentage would not hold on one line over it, and each bar has a row of its own when lying (the visual is
  then at least 160 px wide). A report that holds a version before 2.0.0.0 is
  drawn as that version draws, upright ([visual-look.md](visual-look.md)). Lying, the names take up to
  40 % of the width, on two lines when the row is high enough.
- **Income statement** (`statement`, Compte de résultat). Lying, without a scale, gridlines or a legend unless the Y axis
  card's Show, the Gridlines switch or the Legend card's Show asks for them; totals and subtotals in one grey (the label ink mixed 42 %
  with the surface, `totalFill` and `subtotalFill` still win) with their names bold, so that the colours are
  left to what goes up and down; every value after its bar; with `labels.mode` `both` the percentages stand in
  a column of their own at the end. Bars are at most 34 px thick, and a row is at least as high as its text: the
  steps past those are one, Other, which the line under the drawing counts.
- **Bars** are 68 % of
  their slot (60 % in Minimal), BIcraft's look bars: a step rounded at the end it runs to (every corner before 2.0.0.0), subtotals and
  the total square on their zero side.
- **Colours.** `sign` (default): increases `#1F9D55`, decreases `#D64545`; `category`: the
  look's palette by step; `rule`: a step at or above `ruleValue` takes `ruleAbove` (`#1C8FCC`),
  below it `ruleBelow` (`#BF8700`). The total takes `totalFill` (the look's first colour), a
  subtotal the total's colour 35 % towards white. Each can be set in the format pane.
  Bold (2.0.0.0): rises in the palette's first colour, falls and totals in two greys.
- **Legend** (since 2.0.0.0, on by default, `legend.show`): Increase, Decrease, Total in the reader's language, each only when there is
  such a bar, with the pack's legend options (`position`, `align`, title, text). None under `category` or `rule`,
  nor when a measure colours the steps row by row.
- **Colours from a measure** (fx, since 1.0.12.0, G151). `colors.increase` and `colors.decrease`
  can each be bound to a measure, written as PBIR writes a conditional colour: the `colors` entry whose selector is a data view wildcard (`matchingOption` 0) and whose value is `solid.color.expr.Measure`, the measure's text (`#RRGGBB`) evaluated in each row's filters. With `sign` colouring a step
  takes its row's colour where the measure gave a valid one, else the option's. Only a step of
  its own row takes one: the steps of several measures, the subtotals and the total have no
  row, so `colors.total` takes no measure (the categorical data view carries no total row). The
  engine writes the colours as `data.row_colors`; the visual reads them from the first
  category's `objects`, as the bullet does (BIcraft's reading of the public custom visuals API,
  not yet observed in Desktop).
- **Connectors.** `connectors` (default on): a 1 px line in a grey that reads at 3:1 (the text ink mixed 25 %
  with the surface since G1214, the axis colour before and in Minimal) at the running total
  from each bar to the next.
- **Labels.** `labels.mode`: `value` (default; a step's change signed, `+120`), `percent` (the
  change against the running total before it, `+12.5%`, the value when that total is 0), `both`
  (`+120 (+12.5%)`), `none`. At the look's value size (`fontSize`, 8–20) and weight, above a rise
  and below a fall (right and left when horizontal), on chips when `style.pills` is on (Bold's default before 2.0.0.0); left out where they do not
  fit the slot or the visual. Upright, a value and its percentage too wide for one line take two (since G1214);
  lying, the value alone where both have no room. Since 1.0.1.0 a fall's label in the horizontal layout goes left of
  its bar only when it ends at least 2 px inside the plot (clear of the category names, which end
  6 px left of it), else right of the bar's other end, else it is left out; 1.0.0.0 checked only
  the visual's edge, so a small fall near the axis's start wrote `-5` over its name.
- **Value axis.** Ticks with the decimals the step needs, grouped by the culture since 1.0.1.0:
  `1,000.5` in English, `1 000,5` in French (a no-break space, as the runtime's `formatNumber`
  and the tooltips group them); 1.0.0.0 wrote `1,000` in both.
- **Target.** The `target` field's total over the rows: a 3 px line (2 in Minimal, 5 in Bold, `target.fill`,
  default the label ink) across the last bar at the target, and the header line
  `vs target: +12 (+8.0%)` (`Écart à la cible : …`), the end total against the target.
- **Axis titles.** Since 1.0.11.0 (G151) the X axis and Y axis cards have Power BI's Title
  switch, font and colour (`categoryAxis.showAxisTitle`, `titleColor`, `titleFontFamily`,
  `titleFontSize`, `titleBold`, `titleItalic`, `titleUnderline`, the same on `valueAxis`; the
  text parts `xTitle` and `yTitle`), both off by default so a report that sets none draws as
  before. The category title is the `category` field's display name (the input's
  `categoryName`), the value title the value fields' names joined by commas (`names`); each is
  cut to 80 characters and drawn only when it is not empty. The title of the axis along the side
  (the value axis when vertical, the categories when horizontal) takes a row of its own above the
  plot, starting at the visual's left edge, as the Scatter+ draws its Y title; the other one is
  centred under its axis's labels on a row of its own (14 px, more for a larger text). Neither is
  turned: the pack's layouts draw no rotated text.
- **In Power BI** a step is a data point: its tooltip gives the category and group, the change
  (signed, the measure's format), the running total and the change in percent; it selects its
  row (category, group and flag). Subtotals, the total, the target and the header show a tooltip
  only (no row of their own). Since 1.0.6.0, with several measures, a step's identity carries its
  measure (the API's `withMeasure` with the measure column's query name), and a broken-down step
  its row's categories and its measure, so each step is selected on its own (1.0.0.0 to 1.0.5.0
  selected nothing there). What Power BI Desktop does with a measure in another visual's
  selection (filter or not) is not yet seen.

## Gauge / KPI+

- **The value.** The `value` of the last row with a number; with a `trend` field (dates or
  categories, in the data view's order) that is the latest point, and every point feeds the
  sparkline. The target, minimum, maximum, thresholds and previous value come from the same row's
  roles, else from the `range` card (target, min, max, thresholds); the previous value without a
  role is the point before the latest.
- **Range.** Minimum 0 by default; a maximum not above the minimum is ignored; without one the
  maximum is the first round step at or above every value, target and threshold (the axis
  rounding of BIcraft's charts, 4 steps). Thresholds outside the range, or repeated, are left
  out; the others, sorted, cut the range into up to four bands.
- **Bands.** Each band has its colour (`colors.band1`–`band4`); unset, worst to best red, amber,
  green, deep green (`#D64545`, `#E0A100`, `#2E9E5B`, `#1C7A45`; two bands red and green) softened
  62 % towards the surface, reversed with `lowerIsBetter`; a range without thresholds is one band
  in the look's empty colour. The value takes `colors.value` (the look's first colour), or with
  `valueByBand` the colour of the band it falls in.
- **Variance.** Against the target (`compareTo: target`, default) or the previous value
  (`previous`); when the chosen one is missing, the other. Written signed with the format of the value's field
  and as a percentage of the reference, or in points alone when the value is a percentage (`-8 pts vs target` since
  G1214: `-8% (-8.4%)` read as two rival answers): `-8 (-10.0%) vs target` (`vs cible`, `vs précédent`), in
  green when good and red when bad (`#137A3F` / `#C0392B`, on a dark theme `#5BD08A` / `#FF7B6E`;
  the sign and words say it too), lower being good with `lowerIsBetter`. Since 1.0.13.0 (fx,
  G151) `colors.good` and `colors.bad` can each be bound to a measure, written as PBIR writes a conditional colour: the `colors` entry whose selector is a data view wildcard (`matchingOption` 0) and whose value is `solid.color.expr.Measure`, the measure's text (`#RRGGBB`) evaluated in each row's filters;
  a gauge with rows (a `multiples` or `trend` field) colours its variance with its row's
  colour (the last trend row's), else the option's; not yet observed in Desktop.
- **Arc** (`gauge.style: arc`, default): a half ring centred at the foot, as wide as the visual
  allows, the bands along its outer 26 %, the value as an inner ring from the minimum, the target
  a radial tick across the ring, the minimum and maximum under the ring's ends, the value (bold,
  30 % of the radius, 12–40 px) and the variance inside, and since G1214 the target's number (`Target: 95%`) between
  the minimum and the maximum, where it has the room. Below 16 px of radius only the value.
  Since 1.0.3.0 the variance is never cut: the first of the whole line, the line without its
  words (`-0.5% (-1.3%)`) and the difference alone that fits the ring's inner width (and the
  room between the minimum and maximum when it reaches their line), at the name size, else the
  tick size; none fitting, none is drawn. 1.0.2.0 cut it with an ellipsis (`-0.5% (-1.3%) vs ta…`
  in a 300×136 arc).
- **Threshold ticks** (`gauge.ticks`, layout key `thresholdTicks`, off by default, since 1.0.5.0;
  Threshold ticks, Graduations des seuils): each threshold inside the range (the bands' inner
  edges) gets a 1.5 px tick in the text colour across its band, from the band's inner edge to 4 px
  past the ring, and its value (the value's format, the tick size) outside the ring: the text's
  box touches the point 6 px past the ring on the threshold's ray, on the side away from the
  centre. The values take room around the ring (the widest value plus 6 px on each side, the
  tick size plus 6 px on top), granted only while the ring keeps a radius of 16 px; otherwise
  the ticks are drawn without their values. A value whose box meets one placed before is left
  out.
- **Needle** (`gauge.needle`, off by default, since 1.0.5.0; Needle, Aiguille): a tapering
  triangle in the label ink along the value's ray, its base `clamp(3.5 % of the radius, 2, 6)`
  px each side, its tip 1 px inside the ring's outer edge, and a round hub of the same radius at
  the base. The base is at the centre when no text is in the way; else it starts past the value
  and variance texts (where the ray leaves their boxes, plus the hub's radius and 2 px), so the
  needle never runs over them; under 6 px long it is left out. It is a data point like the value
  ring, dimmed when the visual is highlighted and its row is not. The value ring stays.
- **Bullet** (`bullet`): the value top left (bold) and the variance top right; the bands as one
  rounded bar (at most 40 px tall), the value a bar 42 % as tall from the minimum, the target a
  vertical tick, the minimum and maximum under the ends. Without a trend the whole stands in the middle of a visual
  higher than it is (since G1214).
- **KPI card** (`kpi`): the value centred (bold, up to 48 px), the variance, then the reference
  (`Target: 80`, `Cible : 80`, `Previous: 66`, `Précédent : 66`). Since 1.0.3.0 the text comes
  first: the sparkline takes the height the value, variance and reference leave (left out under
  16 px), then the reference and the variance lines give way when even the text does not fit;
  the variance drops its words before it is cut. 1.0.2.0 drew the sparkline over the reference
  line in a card about 100 px tall.
- **Trend over its usual range** (`zone`, Tendance sur sa zone habituelle, since G1214): the value top left, a sentence that
  says where it stands and since which point (`Below the usual range since Dec`; `In the usual range`), the range in
  numbers with the difference from the target, and the trend as a line over a band, the range. The range is
  `range.zoneLow` and `range.zoneHigh` (one alone leaves the other side open; reversed, they are put in order). With neither it is
  **found from the past**: the average of the values before the latest, two standard deviations (of those same
  values) on each side; the text says `Usual range, from the past`, and the band's tooltip gives the rule. It
  takes five earlier values. A point out of the range is a ring (the latest with its middle filled), a point in
  it a dot, so the colour is not alone to tell; the colour is `colors.good` or `colors.bad` by the side it is on
  (`lowerIsBetter` swaps them), the band `colors.zone` (`#2E9E5B`, 82 % towards the surface between two lines of
  it). Past 60 points only the latest and the points out of the range have a mark (the latest alone when those too
  are more than 60). The target is a dashed line. Without a trend, or with too few earlier values and no bound, a
  line under the drawing says what is missing. In a low visual the numbers of the range go first, then the names of the
  first and last points.
- **Trend.** With two points or more and `showTrend` (default on), a sparkline along the foot
  (its own vertical scale): a line in the value's colour through every point and a dot on each
  (the latest larger), only the latest past 60 points. The arc and the bullet keep it for a
  visual 120 px tall or more, the KPI card for 80 px. Its axis (`gauge.trendAxis`, off by
  default, since 1.0.5.0; Trend axis, Axe de la tendance): the highest value at the top and the
  lowest at the foot (the value's format, the tick size less 1, right-aligned), a 1 px vertical
  line in the axis colour 3 px right of them, and the line and dots from 4 px past it; one value
  in the middle when every point is equal. Drawn when the sparkline is two text lines tall and
  the values take at most a third of its width.
- **Small multiples** (since 1.0.7.0): with a field in `multiples`, one gauge per value of it, in
  the order the rows first give them (at most 36 in view; since 1.0.22.0 the others scroll, by rows), a blank
  value named `(Blank)` (`(Vide)`). Each gauge reads only its own rows: its latest value, its
  previous value, its trend; its range, thresholds and target come from its rows or the `range`
  card, so an automatic maximum is each gauge's own, unless `gauge.sameScale` gives every arc and bullet the
  ends of the widest scale, those out of view included, and the lines of the Zone style one range of heights. The cells form a grid with 8 px between
  them, its columns those that give the largest of a cell's width and 1.5 times its height,
  whichever is smaller (the fewest columns on a tie); each cell has its value's name on top
  (name size, semi-bold, shortened with an ellipsis to the cell's width less 16 px) in a band
  6 px taller than the name, and the gauge in the style chosen below it, as a visual that size
  would draw it (none in a cell under 24 px either way, or without a number). One card behind
  the whole visual. The value mark, target and dots select their row, which carries both the
  trend point and the multiple; the tooltips name the multiple first. Power BI's own small
  multiples are not used: the visual draws its grid from the categorical data view, within the
  visuals API.
- **Highlights.** The value mark is drawn at 40 % with its highlighted part over it (from the
  minimum); a sparkline dot whose row is not highlighted is dimmed; the KPI card dims its value
  when its row is not highlighted.
- **In Power BI** the value marks (arc, bar, text) and the target are data points of the latest
  row (tooltip: the trend point, the value, the target, the variance), a sparkline dot of its
  own row (trend point and value); with a trend field they select their row and cross-filter.

## A measure's colour for the whole visual (G151)

Since 1.0.18.0. A rule on a data view wildcard gives a colour to the rows of the data; Desktop 2.160.1151.0
evaluated none on a bullet without a category. A mark that is no row (the Waterfall+'s total and subtotals,
the one gauge of a Gauge / KPI+ without `multiples` or `trend`) takes its rule in the `colors` entry **without
a selector**, as a visual's title takes a measure: the pane's slice has a null `selector` and `instanceKind`
ConstantOrRule. The evaluated colour is expected in the data view's `metadata.objects`, where the constant is, so
the TypeScript reads both alike. BIcraft's engine evaluates the measure under the visual's filters, without its
grouping (`crates/engine/src/bound_values.rs`), and puts the colour in the snapshot's `chart_pack.options`;
`chart_pack.rules` names the measure and the property's `fx` is `"whole"` in `chart_pack.cards`. A text that is
no `#RRGGBB` leaves the default. This is BIcraft's reading of the public API; Power BI Desktop has not been
seen evaluating such a rule for a custom visual.

## Format pane against Power BI's own (G151)

Since the Waterfall+ 1.0.9.0 and the Gauge / KPI+ 1.0.10.0 (2026-12-03) every ink the two
visuals draw can be set in the format pane, with the look's ink as its default, so a report that
sets none draws exactly as before (the golden cases are unchanged). The comparison is with the
cards of Power BI's own waterfall and gauge in the public report theme schema
(`crates/visuals/schemas/reportThemeSchema-2.159.json`, `visualStyles` of `waterfallChart` and
`gauge`) and in Microsoft Learn's format pane pages; where a card is Power BI's, the property
keeps its name (`valueAxis.gridlineShow`, `gridlineColor`, `gridlineThickness`, `gridlineStyle`,
`plotArea.color`, `transparency`), the labels are BIcraft's own. "There" means before this
change; "added" in 1.0.9.0 / 1.0.10.0.

Title, subtitle, background, visual border, shadow, padding, header icons and the tooltip
switch are Desktop's General card for every custom visual: left out of the visuals' own cards on
purpose, and drawn by BIcraft's renderer as for any visual.

**Waterfall+** (compared with the waterfall chart)

| Card | Property (object.property → layout key) | State |
|---|---|---|
| Fields | Category, Group, Subtotal flag, Target, Values (8) | there; the built-in Breakdown well is our breakdown switch |
| Fields | Tooltips | added (1.0.10.0): its measures after a step's own lines; a subtotal, the total and the target show none (they are no row of the data) |
| Waterfall | orientation, showTotal, subtotalEvery, connectors, breakdown | there |
| Waterfall | `connectorColor` → `connectorColor` (default the axis ink) | added |
| Waterfall | `barWidth` → `barWidth` (10–100 % of the slot; default 68, 60 in Minimal) | added |
| Colors | colorBy, increase, decrease, total, rule threshold and colours | there |
| Colors | `subtotal` → `subtotalFill` (default the total's colour 35 % towards white) | added |
| Colors | fx on `increase`, `decrease` (a measure's colour row by row) | added (1.0.12.0): steps of a row of their own, with `sign` colouring; the format pane's Bind to a measure list |
| Colors | fx on `total`, `subtotal` | added (1.0.18.0): no row of the data, so the measure is evaluated once for the whole visual; below |
| Colors | one colour per category | left out for now: the pack reads no per-point selectors on this visual (gap G151); `category` colouring takes the palette |
| Data labels | show, font, size, colour, bold / italic / underline, display units, decimals | there (text card, G119) |
| Data labels | background, its colour and transparency | added (1.0.13.0): `labels.enableBackground`, `backgroundColor` (white by default), `backgroundTransparency` (0–100 %) → `labelBackground`, `labelBackgroundColor`, `labelBackgroundTransparency`: each value label on a box 8 px beyond its text and 3 px above and below it, corners rounded 3 px, the label keeping its colour (Style › Value chips stays the look's own chip) |
| Data labels | position | left out: not relevant (above a rise, below a fall, which reads the direction) |
| X axis | show, font, size, colour | there (text card) |
| Y axis | show, font, colour, units, decimals, start, end | there |
| Y axis | `gridlineShow`, `gridlineColor`, `gridlineThickness` (0.5–10), `gridlineStyle` (`solid`, `dashed`, `dotted`) → `gridShow`, `gridColor`, `gridWidth`, `gridStyle` | added |
| Y axis | `axisColor` → `axisColor` (the zero line; default the axis ink) | added |
| X / Y axis | `categoryAxis.showAxisTitle`, `titleColor`, `titleFontFamily`, `titleFontSize`, `titleBold`, `titleItalic`, `titleUnderline` and the same on `valueAxis` → the text parts `xTitle`, `yTitle` | added (1.0.11.0): off by default; below |
| X / Y axis | fx on the range | left out: not relevant (the range follows the steps; a fixed start and end are there) |
| Plot area | `plotArea.color`, `plotArea.transparency` (%) → `plotColor`, `plotTransparency` | added (no background unless a colour is set) |
| Outline | `outline.show`, `color`, `width` → `outlineShow`, `outlineColor`, `outlineWidth` | added (off by default; the edge over each bar) |
| Target | fill | there |
| Target | `width` (1–10), `style` (`solid`, `dashed`, `dotted`), `varianceColor` → `targetWidth`, `targetStyle`, `varianceColor` | added |
| Legend | `legend.show`, `position`, `align`, `showTitle`, `titleText`, font | added (2.0.0.0): what a rise, a fall and a total are coloured in |
| Small multiples | – | left out: not relevant |

**Gauge / KPI+** (compared with the gauge, card and KPI)

| Card | Property (object.property → layout key) | State |
|---|---|---|
| Fields | Value, Target, Minimum, Maximum (the gauge's own wells), thresholds 1–3, Previous value, Trend, Small multiples | there |
| Fields | Tooltips | added (1.0.11.0): its measures after the value's and a trend point's own lines, not on the target mark |
| Range | min, max, target, thresholds (constants when no field) | there (the built-in gauge's `axis` card) |
| Colors | value, valueByBand, band1–band4, target | there |
| Colors | `targetWidth` (1–10; default 3, 2 in Minimal) | added |
| Colors | `needle` → `needleColor` (default the label ink) | added |
| Colors | `ticks` → `tickColor` (threshold ticks; default the text ink) | added |
| Colors | `scale` → `scaleColor` (minimum, maximum, threshold values, the trend axis values, the reference line; default the text ink) | added |
| Colors | `good`, `bad` → `goodColor`, `badColor` (the variance; defaults `#137A3F` / `#C0392B`, on a dark theme `#5BD08A` / `#FF7B6E`) | added |
| Colors | `trend` → `trendColor` (sparkline line and dots; default the value's colour) | added |
| Colors | `axisColor` → `axisColor` (the trend axis line; default the axis ink) | added |
| Colors | fx on `good`, `bad` (a measure's colour per gauge) | added (1.0.13.0): with a `multiples` or `trend` field; the format pane's Bind to a measure list |
| Colors | fx on the value colour | added (1.0.18.0): gauge by gauge with a `multiples` or `trend` field, else once for the whole visual, as `good` and `bad` then are; `valueByBand` on, the bands' colours win; below |
| Data labels | the value: show, font, size, colour, units, decimals | there (text card) |
| Scale labels | `scaleLabels.fontFamily`, `fontSize` (6–60), `color` → `scaleLabelFamily`, `scaleLabelSize`, `scaleLabelColor` | added (1.0.12.0): the minimum, the maximum and the threshold values; by default the tick size and `scaleColor`, as before; the room around the arc and under the bullet follows the size |
| Target label | `targetLabel.fontFamily`, `fontSize` (6–60), `color` → `targetLabelFamily`, `targetLabelSize`, `targetLabelColor` | added (1.0.12.0): the KPI card's reference line (`Target: 80`, or `Previous: …` when it compares with the previous value); same defaults. The arc and the bullet write no target text (the target is a mark), and the trend axis's values keep `scaleColor` at the tick size less one |
| Target | dash style | left out: not relevant (a short tick across the band, too short to read as dashed) |
| Outline | – | left out: not relevant (the value lies on its band, which frames it) |
| Axes, gridlines, legend | – | left out: not relevant (no axis besides the trend's, no series) |

## Checks

- G151 (Waterfall+ 1.0.9.0, Gauge / KPI+ 1.0.10.0): golden cases `wf_inks`,
  `wf_inks_horizontal`, `wf_inks_dotted_grid`, `gauge_inks_arc`, `gauge_inks_bullet`,
  `gauge_inks_kpi` (every new option, out-of-range and unknown values), the TypeScript equal to
  the Rust; `each_format_ink_changes_the_drawing` (each colour absent before and drawn after, each
  width, style, switch and the bar width changing the drawing) and
  `format_inks_reach_the_layout_options` (`visual.format` on every new property reaching the
  snapshot's options, then drawn), both seen failing before the layouts read the options.
- Axis titles (Waterfall+ 1.0.11.0): golden cases `wf_titles_default` (a category name and a
  measure name but no switch: the drawing of `wf_basic`), `wf_titles`, `wf_titles_horizontal`
  (font, size and colour) and `wf_titles_measures` (no category name, several measure names, a
  long one cut), the TypeScript equal to the Rust; `waterfall_axis_titles_name_the_fields` (a
  report: no title until `showAxisTitle`, then `Month` and `Profit, Costs` drawn), seen failing
  before the renderer drew them.
- Scale and target label cards (Gauge / KPI+ 1.0.12.0): golden cases `gauge_text_scale_arc`
  (threshold values, minimum and maximum larger, in Georgia and their own colour, the ring
  smaller to keep them inside), `gauge_text_scale_bullet`, `gauge_text_target_kpi` and
  `gauge_text_hostile` (a size of 200, a colour `red`, a family with a control character: the
  defaults), no earlier case moved, the TypeScript equal to the Rust;
  `gauge_text_cards_reach_the_layout_options` (`visual.format` on both cards, a size of 99 not
  read); all seen failing before the engine and the renderer read them.
- Data labels' background (Waterfall+ 1.0.13.0): golden cases `wf_label_chips` and
  `wf_label_chips_horizontal`, the TypeScript equal to the Rust; `waterfall_labels_sit_on_their_background`
  checks each box holds its label at the set opacity;
- Colours from a measure (Waterfall+ 1.0.12.0, Gauge / KPI+ 1.0.13.0): golden cases `wf_fx`
  (a row's colour over the option, a malformed colour and a missing row ignored, a total
  colour not read), `wf_fx_measures` (steps of several measures: no row colour),
  `wf_fx_breakdown_horizontal`, `gauge_fx_multiples` and `gauge_fx_hostile` (row colours that
  are not a map), the TypeScript equal to the Rust;
  `pack_colours_bound_to_a_measure_are_evaluated_row_by_row` (a report: the rule written as
  PBIR's measure expression on a data view wildcard, `chart_pack.rules`, `data.row_colors`, both
  colours drawn, unbinding removing them, a gauge by quarter taking one); seen failing before
  the engine and the renderer read them.
- `crates/render/src/chart_pack/waterfall.rs` and `gauge.rs` tests: subtotals after flags and
  every N, never doubled, the total replacing a final subtotal; the caps (200 bars, 8 measures);
  formatted and signed numbers; the series against the platform's sine and cosine (to 10⁻⁹); the
  range, thresholds and auto maximum; the gauge's whole format string (scaling commas after the
  decimals, quoted text, French), the arc's variance whole and clear of the other texts at five
  sizes down to 240×110, the KPI card's texts clear of each other and of the sparkline from 80 to
  240 px tall (`the_value_takes_its_whole_format_string`, `the_arc_variance_fits_a_short_arc`,
  `the_kpi_sparkline_stays_clear_of_the_text`, all three seen failing on 1.0.2.0); since 1.0.5.0
  the threshold ticks with their values whole, inside and clear of the other texts at four sizes
  (ticks alone in an 80×70 arc), the needle on the value's ray never over the value or variance
  text and a data point, the sparkline's axis in each style with its dots right of the line, each
  absent without its option (`the_arc_marks_its_thresholds`,
  `the_needle_points_at_the_value_clear_of_the_texts`, `the_trend_axis_writes_the_sparkline_range`,
  all three seen failing on 1.0.4.0). `crates/render/src/chart_pack_tests.rs`'s hostile test
  covers both kinds (odd JSON, extreme numbers and sizes, 20,000 rows).
- `crates/engine/tests/report/waterfall_gauge_tests.rs`: 47 golden layouts (6 added for 1.0.5.0:
  ticks, needle and trend axis together, the needle near the minimum in French Bold, ticks in a
  tiny arc, a highlighted needle, the axis on a French KPI card and on a bullet) and, for 1.0.6.0, `wf_breakdown` and `wf_breakdown_horizontal_hl` (the test
  `several_measures_break_down_by_category` and the packaged visual's measure selection under
  Node, `waterfall_measures` and `waterfall_breakdown`, seen red on 1.0.5.0)
  (`waterfall_gauge_golden.json`, every option, both orientations, French, Bold, Minimal, a dark
  theme, highlights, hostile and empty inputs), the TypeScript layouts equal to the Rust under
  Node, every text inside the visual, the running totals, the French axis grouped as the labels
  and a small fall's label clear of its name (`wf_thousands_fr`, `wf_small_fall_horizontal`, both
  seen failing on 1.0.0.0; `wf_all_negative`'s `-5 (-16.7%)` moved right of its bar too); both packaged visuals under Node with a
  stand-in host (landing page, the missing role in French, tooltips, selection ids, context menu,
  high contrast, the format pane's cards in English and French); in a report, both added by name
  (two measures in one Waterfall+), drawn by `report.render` and PDF export, the format pane's
  options reaching the layouts, kept through PBIP and PBIX.
- Small multiples (1.0.7.0): golden cases `gauge_multiples_arc`, `gauge_multiples_kpi_fr_hl`
  (French, a blank value, highlights) and `gauge_multiples_bullet_many` (40 values, 36 drawn), the
  TypeScript equal to the Rust; `the_multiples_split_into_a_grid_of_gauges` (names in order, each
  gauge its own latest row and previous value, distinct cells, the cap) and
  `a_multiples_field_draws_a_gauge_per_value` (a report with `multiples` bound to a column: a
  value tooltip per quarter naming it first), both seen failing on 1.0.6.0.
- `crates/engine/tests/report/own_visual_interactions_tests.rs`: like the ten others, a click
  selects and filters the page, Ctrl adds, a table selection highlights them, a slicer filters,
  a bookmark restores the selection, the live viewer gets their drawing and hits.

## Seen in Desktop

Power BI Desktop 2.160.1151.0 (Store edition, French UI, 2026-11-25), from a PBIX `bicraft` wrote
with both visuals next to Scatter+, Line / Area+ and built-in visuals (the run of
[chart-pack.md](chart-pack.md) "Seen in Desktop"): a Waterfall+ of twelve steps grouped by
department with a target, and its horizontal, rule-coloured, Minimal, every-4-steps, by-category
and percent variants; a Gauge / KPI+ arc with a trend and a target, a bullet with two thresholds,
a KPI card against the previous value and a lower-is-better arc coloured by band in Bold.

- **Drawing.** Every one drew the same shapes and texts as `bicraft-cli render`: steps, subtotals
  ("Sous-total"), total, connectors, the target line and `Écart à la cible : …`; the arc, bands,
  target tick, sparkline, `+5,0 (+7,7 %) vs cible`, `Cible : 65,0`, `Précédent : 65,0`.
- **Tooltips.** A step: `Name Ben, Dept North, Delta +10, Cumul 30, Variation +50,0 %`; the gauge:
  the latest day, `Total 70,0`, `Cible 65,0`, `Écart à la cible +5,0 (+7,7 %)`.
- **Selection.** A click on a step filters the table and card to its row and highlights the
  column and bar charts; a sparkline dot selects its row the same way. A selection elsewhere
  draws the gauge's value at 40 % with no part over it when the latest row is not highlighted,
  and dims the sparkline dots of the rows not highlighted, as the layouts say.
- **Format pane.** Cascade, Couleurs, Étiquettes, Cible; Jauge, Échelle, Couleurs; the Style card.
  Changed in Desktop and saved: the gauge to Carte d'indicateur with the Affirmé preset, the
  Waterfall+ to Horizontal and Par règle; BIcraft read `gauge.style` `kpi`, `style.preset` `bold`,
  `waterfall.orientation` and `colors.colorBy` back and drew the file as Desktop did.

Seen in both drawers alike: the value axis wrote `1,000` with English grouping in French (the
tooltip writes `1 080`), and in the horizontal layout a small fall's label (`-5`) sat against its
category name. Fixed in 1.0.1.0 in both drawers ("Value axis" and "Labels" above), checked by
the golden cases, not yet opened in Desktop. High contrast was not checked.

The Gauge / KPI+ 1.0.5.0 (threshold ticks, needle, trend axis) in Power BI Desktop 2.160.1151.0 (Store edition, French UI, 2026-12-01), from a PBIX `bicraft` wrote (synthetic `#table` data, a page per kind), each page captured with `oracles/render-oracle/capture.ps1` and compared with `bicraft-cli render --lang fr-FR` of the same file by eye and with `cargo xtask render-compare` (similarity 0.99 or more for each visual): an arc
with three thresholds, `gauge.ticks`, `gauge.needle` and `gauge.trendAxis` on and a range of 0
to 100; a KPI card against the previous value with the trend axis; a lower-is-better arc with the
needle. Each drew the same shapes and texts in Desktop as in `bicraft-cli render`: the ticks
across the bands with `45,0`, `60,0`, `68,0` outside the ring, the needle starting past the value
and variance, the sparkline's `70,0` and `39,0` beside its axis line, `+4,0 (+6,1 %) vs
précédent`. One difference, in the title: Desktop names every measure field ("Total, Target, T1,
T2 et T3 par Day", six fields with Prev), BIcraft named the first three; fixed in the engine's
auto title for BIcraft's visuals (`bicraft_visuals_take_desktop_auto_titles`, seen failing
first), no package change. High contrast was not checked in Desktop.

### 1.0.6.0 and 1.0.7.0 in Desktop (2026-12-02)

Power BI Desktop 2.160.1151.0 (Store edition, French UI), 2026-12-02, from a PBIX `bicraft` wrote
(synthetic `#table` data; measures `Total` and `Cost` without a format string), driven by input
events and read through the WebView2 DevTools port. Waterfall+ 1.0.6.0 with two measures broken
down by category and with three measures, beside a column chart and a table; Gauge / KPI+
1.0.7.0 as arcs with small multiples by region and a trend by date, and as KPI cards with small
multiples by category.

- **Drawing.** Each drew the same shapes and texts as `bicraft-cli render --lang fr-FR`: the
  broken-down steps and the subtotal after each measure, the measures' steps, the grid of named
  gauges and KPI cards each reading only its own rows.
- **A measure in a selection.** A step of a measure alone (not broken down) is selected and dims
  the other steps inside the visual; no other visual is filtered or highlighted. A broken-down
  step (category `c`, measure `Cost`) filters the table to `c` and highlights `c` in the column
  chart (both measures) and in the other waterfall; the clicked visual dims the other measure's
  `c` step. BIcraft's app does the same since 2026-12-31 (decided by the maintainers): `view.interact` `select` takes the step's
  `measure`, the selection keeps its marks (`interaction.selected.marks`), and the other visuals are given its category only, or
  nothing for a measure alone.
- **Small multiples.** A click on a multiple's value filters the table to that multiple's latest
  row and highlights the same category in the KPI multiples.
- **Text cards.** On a gauge, Italique and Décimales 1 drew `15,0` in italics; Desktop saved
  `labels.italic` and `labels.labelPrecision` and `bicraft-cli render` drew the saved file alike.
- **Fixed, both seen in Desktop after the fix.** The trend's tooltip wrote a `Date` field as an
  ISO text (`2026-01-25T23:00:00.000Z`) when the gauge had small multiples: the dates reached the visual as ISO texts there. The runtime's tooltip lines now write such a
  text in the field's format when its column is a date (`gauge_iso_dates`, seen failing first;
  every pack visual raised for the runtime it bundles); reopened, a dot reads `dimanche 11 janvier
  2026` with and without multiples. Labels of a measure without a format string were written
  `1,490` on the French canvas by both drawers; they now take the report's marks (`1 490`,
  golden cases `wf_unformatted_fr` and `gauge_unformatted_fr`, seen failing first on the
  TypeScript and on the Rust); reopened, Desktop drew `1 490` and `1 508`.

Left: the step tooltip wrote a measure without a format string with no grouping (`Cumul 1490`,
the runtime's number format); since 1.0.8.0 it writes `Cumul 1 490` as the labels do ("One input,
two drawers"), not yet reopened in Desktop. High contrast was not checked.
