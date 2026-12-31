# Data labels of bar and column charts: what Desktop honours

Sources: black-box captures of Power BI Desktop 2.160.1151.0 (Store edition, French UI) on
2026-12-04 (`oracles/render-oracle/capture.ps1`), of reports copied from BIcraft's own templates,
whose data is invented, with one visual drawn in several variants per page; what was read is the
drawn page and the text nodes of the report canvas (font size, fill, box). The sections dated
2026-12-08 come from Power BI Desktop 2.160.1233.0 (Store edition, French UI, updated by the Store
since the earlier sessions) opening synthetic reports BIcraft wrote from its own invented data
(four reports of two to six pages, one rule per visual); the sections dated 2026-12-10 come from
the same release opening two more synthetic reports and the French energy template's report, all
BIcraft's own invented data. The general label rules BIcraft draws are
in [render.md](../dev/render.md) ("Data labels").

## Stacked charts have no position outside the segments

A `columnChart` (stacked) whose series ask for `labels.labelPosition` `'OutsideEnd'` (whole
visual or per series, `metadata` selector) was drawn exactly as the same visual with no position
and as one with `'InsideCenter'`: each label in the middle of its segment. `'InsideEnd'` was
honoured (the label at the top inside its segment). So in a stacked bar or column chart
`OutsideEnd` reads as the automatic position, the segment's centre; BIcraft draws it there
(`crates/render/src/charts.rs`, `pos_of`).

Two consequences seen on the bridge (waterfall-like) chart of the finance template:

- a label whose colour is the bar's own colour (`#161616` labels on `#161616` total bars) is
  drawn and cannot be seen; Desktop's text node is there, in that colour;
- a segment lower than the label's line leaves its label out (a 9 px and a 13 px segment
  for 12 px text had none; 19 px and taller had one; the same chart drawn twice as tall
  labelled the 9 px segment, then 23 px).

To label every step of such a chart, give the total series a label colour that reads on its bars
(white on black) and keep the segments at least a line of text high, or use the waterfall chart
type; `OutsideEnd` cannot be asked of a stacked chart.

## A stacked segment needs its label's text box

A third session the same day (Desktop 2.160.1151.0, synthetic stacked columns, and the final
check of the templates) drew a stacked segment's label when the segment was at least the
label's text box high: about 1.0 times the font size in Desktop's default label font and 1.3
times in Segoe UI. The people template's 14 px segment with 12 px Segoe UI labels had none, as
the finance bridge chart's 13 px one above (Segoe UI labels too). BIcraft applies this per font
to stacked columns (`axes::min_segment` in `crates/render/src/axes.rs`): 1.3 times the size
when the first family of the labels' `fontFamily` is Segoe UI (`Segoe UI…`, `wf_segoe-ui_…`),
1.0 times for every other font and when none is set. Fonts other than these two were not
compared; giving them the default font's rule is BIcraft's choice. Before, BIcraft used 0.85 of
a Segoe UI line (1.12 times the size) for every font. Clustered columns keep that rule, and
horizontal stacked bars their own (the label must fit the segment's length).

## Inside labels keep a margin to the column's edges

The plant template's clustered column chart (676 × 210 px, three measures by four lines, labels
`'InsideEnd'` at 8 pt, values formatted `0.0%`) had columns 33 px wide; Desktop cut every label to
"88,…" although "88,5%" is 29 px wide. Variants of the same visual:

| Variant | Column width | Label | Drawn |
|---|---|---|---|
| as written | 33 px | "88,5%", 29 px (8 pt) | "88,…" |
| 900 px wide | 43 px | "88,5%", 29 px | whole |
| `labelPrecision` 0 | 33 px | "89%", 21 px | whole |
| 560 px wide, 7 pt | 27 px | "88,5%", 25 px | "88,…" |
| 560 px wide, 6 pt | 27 px | "88,5%", 21 px | "88,…" |
| 350 px wide | 17 px | "88,5%" | "…" |

So a label inside a column gets the column's width less a margin of more than 6.4 px (both
sides together), and is cut with an ellipsis when longer. The final check of the templates the
same day bounds it from above: the people template's stacked columns, 20.2 px wide, drew their
two-digit labels (12.9 px at 9 pt Segoe UI) whole, so the margin is at most 7.2 px. BIcraft
keeps 7 px (`INSIDE_MARGIN` in `crates/render/src/charts.rs`; 2 px at first, so it drew the
plant labels whole, then 8 px until 2026-12-08, so it cut the people labels to "…"). For the labels to fit,
the template needs columns about 8 px wider than the label: a wider visual, fewer decimals
(`labels.labelPrecision` 0), or a smaller `labels.fontSize`; the font size alone did not help in
these columns.

## Inside labels of clustered bars need a bar 12 px thick

A second session the same day (Desktop 2.160.1151.0) drew a synthetic `clusteredBarChart`: two
measures by four categories, the second measure's labels `'InsideEnd'` in white (`metadata`
selector), the visual 620 px wide and from 120 to 300 px high, labels from 6 to 12 pt. Measured
on the captures (page pixels):

| Bar thickness | Inside labels |
|---|---|
| 9.3 to 10 px | none, at 6, 7, 8 and 9 pt |
| 11.3 to 12 px (the charity template's pipeline chart) | none |
| 12.7 px and more | drawn, at every size from 6 pt to a 16 px label in a 15.3 px bar |

So a clustered bar gets its inside label when it is about 12.3 px thick or more, whatever the
label's size (`'InsideCenter'` and `'InsideBase'` were seen only in 15.3 px bars, drawn; BIcraft applies the same threshold to them). A label outside the end
(`'OutsideEnd'`, or the automatic position of a clustered bar) is drawn beside a thinner bar.
BIcraft leaves out inside labels of clustered bars under 12.3 px (`MIN_INSIDE_BAR` in
`crates/render/src/charts.rs`; before, it labelled bars down to 0.7 of a line of text, 11.2 px
at 9 pt). For a template: give the series `'OutsideEnd'` or no position, or make the visual tall
enough for bars of 13 px or more.

## 100 % stacked charts draw their labels white

The plant template's "Where the planned time goes" is a `hundredPercentStackedBarChart` in the
English build and a `barChart` (stacked, the four shares adding up to 1, value axis 0 to 1) in the
French one; both set `labels.color` `#101214` for the whole visual and per series (`metadata`
selectors), `labelPosition` `'InsideCenter'` and `labelPrecision` 0. The two PBIR files differ in
nothing else (visual type, display names, the French axis bounds). Desktop drew the English labels
white and the French ones `#101214`. Variants of the English visual:

| Variant | Labels drawn |
|---|---|
| as written | white, 10.8 px, "79%" |
| no `labelPosition` | white, 10.8 px |
| whole-visual colour `#E00000` only | white, 10.8 px |
| per-series colour `#E00000` only | white, 10.8 px |
| `labelPosition` `'InsideBase'` | white, 10.8 px, at the base |
| `fontSize` 14 and colour `#E00000`, no precision | white, 10.8 px, "79,40%" |
| as a `hundredPercentStackedColumnChart` | white, 10.8 px |
| as a `barChart` | `#101214`, 12 px (the theme's 9 pt) |

So in Desktop 2.160 a 100 % stacked bar or column chart honours the labels' position and
precision (two decimals by default) but not their colour or font size, and draws them white at
10.8 px; BIcraft draws them so (`PCT_LABEL_PX` in `crates/render/src/charts.rs`). The English and
French builds differ because the template generator chose a different visual type per language,
not because of what BIcraft writes: the per-series selectors are the measures' `queryRef`
(`Shift.OEE share`), the same in both languages. For dark labels in both languages, the template
needs the stacked `barChart` form the French build uses (value axis `start` 0, `end` 1).

## Inside labels are white unless a colour is set (2026-12-08)

Four stacked column charts and a stacked bar chart, ten series each with their own fill and data
labels on, no label colour set: Desktop 2.160.1233.0 drew every inside label white (text node
fill `rgb(255, 255, 255)`), on dark fills and on light ones alike, where the white cannot be
read:

| Fills | Labels drawn |
|---|---|
| greens `#00B050`, `#2E7D32`, `#66BB6A`, `#A5D6A7`, `#1B5E20`, `#4CAF50`, `#8BC34A`, `#009E73`, `#3BB273`, `#7FBA00` | white |
| greys `#808080` to `#B5B5B5`, `#595959` | white |
| the default theme's colours (`#118DFF`, `#12239E`, `#E66C37`, `#6B007B`, `#E044A7`, `#744EC2`, `#D9B300`, `#D64550`, `#197278`, `#1AAB40`) and `#FF0000`, `#0000FF`, `#FFA500`, `#008080`, `#800080`, `#2196F3`, `#F44336`, `#009688`, `#607D8B`, `#795548` | white |
| `#E3E3E3`, `#F2F2F2`, `#FFFF00`, `#FFFFFF`, `#D0D0D0`, `#C8E6C9`, `#FFE082`, `#CCCCCC`, `#EEEEEE`, `#FFF59D` | white (unreadable) |
| ten dark fills (`#000000`, `#1B5E20`, `#12239E` …) with `labels.color` `#333333` for the whole visual | `#333333` (unreadable on the darkest) |

So Desktop applies no contrast rule: an inside label takes the colour the visual or its series
sets, else white. BIcraft did pick white or ink by contrast with the fill (black on the default
teal, on greens and on light greys); it now draws the same as Desktop (`axes::inside_color`). For
a template, set the labels' colour wherever a fill is light: white is what Desktop draws
otherwise.

The white is the theme's background colour (Power BI Desktop 2.161.732.0, 2026-12-16, the render
test report opened as written and with BIcraft's dusk theme set over it, [render.md](../dev/render.md#desktop-capture-of-the-render-test-report-2026-12-16)):
under the dusk theme, whose background is `#1E2130`, the automatic inside labels of columns, bars,
funnel stages and treemap tiles were drawn `#1E2130` on its light fills (`#7FB2FF`, `#FFB454`).
BIcraft draws the theme's background colour too.

## A constant line does not hide the labels it crosses (2026-12-08)

The sales forecast template's "43%" (the "Best case" segment of a stacked `barChart` that a 2 px
constant line at 100% crosses, left out by Desktop 2.160.1151.0 on 2026-12-04) was looked for on a
synthetic stacked `barChart` of two measures over five categories (600 × 320 px), a constant line
at 0.715 crossing the centre of one segment's label, the start of another segment, a third's
label and nothing in two categories, with `position` `'front'` and `'back'`, with the default
colours and with the template's (`#595959` segments labelled white, `#B5B5B5` labelled
`#0A0A0A`). Desktop 2.160.1233.0 drew every label, crossed or not, front or back; in front the
line runs over the bars and across the labels' glyphs (BIcraft draws labels over lines, R51),
behind it is hidden by the bars. The constant line is not what left the template's label out;
what did is not settled.

## Negative bars keep their label outside (2026-12-08)

Clustered bar and column charts of one measure with values from −80 to 100, labels on and off
(400 × 165 and 400 × 220 px). Desktop 2.160.1233.0 put a negative bar's label outside its end
(left of a bar, under a column), never inside, and gave the value axis room for it:

| Lowest value (highest 100) | Bars, labels off | Bars, labels on | Columns, labels on |
|---|---|---|---|
| −10, −20, −30 | the axis starts at the value, no tick under 0 | room for the label left of the bar | room for the label under the column |
| −45 | −100 (ticks −100, −50) | | room for the label, no tick under 0 |
| −50, −60, −80 | −100 (ticks −100, −50) | −100 | −100 |

BIcraft makes the axis nice from the data and moves a negative bar's label inside its end when it
would cross the plot's edge (R50). The rule that gives Desktop's lower end (the value itself, or
−100 from about −45 down, where a nice step of 50 would give −50) is not settled, so BIcraft keeps
its own until more axes are compared.

## Category labels break one by one (2026-12-08)

Column charts of six month names ("Aug 25" … "Sep 25", 10.7 px Segoe UI) from 200 to 400 px
wide: at 260 px (35 px categories) Desktop 2.160.1233.0 broke "Aug 25", "Dec 25", "Nov 25", "Oct
25" and "Sep 25" over two lines and kept "Jul 25" (27.6 px) on one; at 200 px (26 px categories)
it broke all six. So each label breaks only when it does not fit its category; Desktop 2.158 broke
every label of the axis alike. BIcraft now breaks each label on its own (`axes::cat_labels`).

## Analytics lines are half transparent by default (2026-12-08)

A constant line of `lineColor` `#1D3CF0` without `transparency` was drawn `#8D9DF7` on white and
`#2A419C` over `#374649` bars: the colour at 50 % opacity. Average and maximum lines of a column
chart and a line chart's constant line were drawn the same; `transparency` 0 drew `#1D3CF0`
opaque; a `#A6AEB6` dashed target line came out very light grey. This is the light grey target
line of the template check of 2026-12-04. BIcraft draws a bar, column, line or combo chart's
analytics lines at their `transparency`, 50 % when none is set (`LINE_TRANSPARENCY` in
`crates/render/src/charts.rs`); a scatter chart's lines were not compared and stay opaque. For a
line that must stand out, set `transparency` 0.

## Line markers per series need a second line (2026-12-08)

`lineStyles.showMarker` in line and combo charts (`lineClusteredColumnComboChart`), Desktop
2.160.1233.0:

| Entries | Line chart, one measure | Combo, one line | Line chart, two measures | Combo, two lines |
|---|---|---|---|---|
| `showMarker` true, no selector | markers | markers | | |
| `showMarker` true with a `metadata` selector equal to the line's `queryRef` | none | none | markers on that line | markers on that line |
| `showMarker` true without selector, false with that selector | markers | markers | markers on the other line only | markers on the other line only |
| `showMarkerByDefault` true, no selector | none | none | | |
| `showMarkerByDefault` false, `showMarker` true with the selector | none | none | | |
| `markerShape` `'square'` and `markerSize` 8 with the selector | none | | | |

So a series' `showMarker` counts only when the visual has more than one line; on a visual's only
line, only the whole visual's entry does. The plant template's pareto (one line, the setting under
its `metadata` selector) has no markers for that reason; `markers` has no `show` property on a
combo chart in the visual catalogue. BIcraft draws the same (`axes::line_styles`).

## Value axes write thousands past 2,000 (2026-12-08)

Line charts with highest values 1,200, 1,600, 2,000, 2,500, 3,000, 3,600 and 4,100, the measure
formatted `#,0`, `0` or with no format string: Desktop 2.160.1233.0 wrote the axes reaching 1,000
and 2,000 in plain numbers ("1 000", "2 000") and the others in thousands ("0K", "1K", "2K" …
"4K"), whatever the format string. Its ticks were BIcraft's. BIcraft wrote thousands only from an
axis of 10,000 (fitted on Desktop 2.158); it now writes them past 2,000 (`fmt::axis_fmt_units`,
`axes::axis_unit`). Where between 2,000 and 2,500 the switch lies was not measured.

## An axis with a set start ends at the data (2026-12-10)

Line and column charts of 584 × 184 px whose value axis has `start` 0 (`valueAxis.start`, as the
templates set it) and highest values 161, 151, 132, 109 and 677: Desktop 2.160.1233.0 ended each
axis at that highest value, not made nice, with the ticks of the nice rule inside it (0 and 100 up
to 161 and 151; 0, 50 and 100 up to 132 and 109; 0 and 500 up to 677), so the highest point or
column touches the plot's top. The same charts without a start kept the nice end (677 → 800, as
BIcraft drew). BIcraft now ends an axis whose start or end is set at the data's highest value
(`axes::scale`); an end that is set still wins.

## A custom theme without a base theme sets the axis label sizes (2026-12-10)

The energy template's theme (a custom theme with no base theme) sets `*` `categoryAxis.fontSize`
9 and `valueAxis.fontSize` 8; Desktop 2.160.1233.0 drew its category labels at 12 px and its value
labels at 10.67 px. A probe report with the same kind of theme set to 14 and 6 pt drew
18.67 px and 8 px labels, and a visual's own `categoryAxis.fontSize` still won. Under a base theme
Desktop 2.158 ignored those theme sizes ([render.md](../dev/render.md), "Chart text size"), and BIcraft
keeps that; without a base theme the snapshot's axis `font_size` now takes the theme's
(`theme.rs`, `visual_format`).

## Category points of a line chart (2026-12-10, not yet followed)

The energy template's carbon intensity line (12 text months on a 584 px chart) put its points
47.1 px apart in Desktop 2.160.1233.0, the first one about 20 px inside the plot, as bands with
almost no outer padding; BIcraft spaces them 43.7 px with the column charts' outer padding of 0.4
categories, the first point 32 px inside. Not changed yet: one chart measured, the rule (outer
padding by chart type, width or count) needs more widths and category counts (G156).

## Bars without a value axis: labels, their room and the theme's sizes (2026-12-23)

Source: one page of an invented report opened in Power BI Desktop 2.161 (French UI) and captured
at 69 %; read on the capture's anti-aliased edges, 1.0288 capture pixels for a page pixel. The
report's theme is a custom theme over the base theme Fluent2-CY26SU11. Two charts of two series,
value axis hidden, labels on (14 px) without a position: a `clusteredBarChart` of five categories
(560 × 680 px inside its padding) and a `clusteredColumnChart` of eight.

- **An automatic label goes inside its bar's end when it has no room outside.** "29 012 €" is
  inside its bar, its last glyph 9.4 px from the end; the nine other labels are outside, 8.7 px
  from theirs. Outside, the first would have ended 1.7 px before the edge of the visual's
  content; the next longest ends 20 px before it. So the room a label needs past its text is
  between 1.7 and 20 px. BIcraft asks 8 px each side, the padding of a label's box
  (`OUTSIDE_PAD` in `crates/render/src/charts.rs`); 8 px is its choice within that range. The label
  keeps its colour there: `#5A6572` on `#8A94A0`, 1.9:1, hardly readable. `report.validate` says so.
- **The value axis keeps about the label's width.** 1,000 is 11.726 px long. With the axis ending
  at the nice 30,000, 51 to 52 px are left past it for labels 53 px wide; BIcraft kept the label's
  width and 19 px. It now keeps the width alone when the axis is hidden under a Fluent 2 base theme.
  An axis ending at the data (29,012) with 63 px kept, the label's width and 10 px, gives the
  same picture; the column chart, whose 10,000 are as high as BIcraft's with the nice end, is why
  the first was taken.
- **Bars thinner than 12.3 px** hold no inside label (above): BIcraft keeps the whole room there. It
  does so too for a series whose position is set (`'OutsideEnd'`), which was not observed.
- **A custom theme's axis sizes count over a Fluent 2 base theme.** Its `*` `categoryAxis.fontSize`
  of 10.5 pt drew 14 px category labels in both charts. Desktop 2.158 ignored such a size
  under Fluent2-CY26SU08. BIcraft follows 2.161, for the value axis too (hidden here).
- **No gridlines without the value axis, whatever the theme says.** The theme's `*` valueAxis has
  `gridlineShow` true; the column chart sets `valueAxis.show` false alone, and has none. BIcraft
  drew them, taking the theme's setting for the visual's own. A visual's own `gridlineShow` true
  still draws them.
- **Places drawn since (2026-12-23, G334).** From the measures of the same page, under Fluent 2:

  | | Desktop | BIcraft before | BIcraft now |
  |---|---|---|---|
  | Bars start, from the names' width | 21.4 px | 13.9 px | 21.4 px |
  | Room past the axis' end, for labels 53 px wide | 51.3 px | 55 px | 53 px |
  | Bars: 29,012, worked out from the two rows above | 340.2 px | 343.9 px | 338.5 px |
  | First column from the content's edge, 135.3 px categories | 53.9 px | 56 px | 54.1 px |
  | A pair's gap, for 61.8 px from one column to the next | 6.2 px | 5.6 px | 6.2 px |
  | Label's digits above the column | 9.3 px | 3.4 px | 9.3 px |
  | Middle of 14 px names under the plot | 8 px | 12 px | 8 px |

  The names' column is *wider* in Desktop: 147.4 px for names 135.5 px wide, where BIcraft kept 139.9.
  The 7.5 px added (`BAR_NAMES_MORE`) and the 4 px of the names' row (`ROW_RISE`) are each read on
  one chart at 14 px and applied at every size; the label's place is its line's height, so it
  follows the size. The labels under negative columns were not measured and did not move.
- **A card's accent bar** is cut to the card's rounded corners (radius 8 px), as Desktop draws it.
