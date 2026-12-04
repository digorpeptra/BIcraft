# Data labels of bar and column charts: what Desktop honours

Sources: black-box captures of Power BI Desktop 2.160.1151.0 (Store edition, French UI) on
2026-12-04 (`tools/render-oracle/capture.ps1`), of reports copied from BIcraft's own templates,
whose data is invented, with one visual drawn in several variants per page; what was read is the
drawn page and the text nodes of the report canvas (font size, fill, box). The general label
rules BIcraft draws are in [render.md](../render.md) ("Data labels").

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

So a label inside a column gets the column's width less a margin of between 6.4 and 11 px (both
sides together), and is cut with an ellipsis when longer. BIcraft keeps 8 px (`INSIDE_MARGIN` in
`crates/render/src/charts.rs`; before, 2 px, so it drew the labels whole). For the labels to fit,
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
