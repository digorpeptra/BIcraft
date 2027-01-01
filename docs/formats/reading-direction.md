# Settings that turn a visual from right to left

Power BI Desktop has no reading direction. This note says which of its settings turn each visual, for a
file written so that Desktop shows it from right to left ([right-to-left.md](../dev/right-to-left.md)).

Sources: Power BI Desktop 2.161.851.0 (Store, French interface), black box, 2026-12-23: three synthetic
reports of ours (PBIX, model in `he-IL`, names in Arabic, Hebrew and Latin letters), most visuals drawn
twice, as they come and turned. The settings were written in the files, not clicked in Desktop's panes. All three opened without
error, and after a save every setting below was as we wrote it. Property names: the public report theme and PBIR schemas.

## Charts

| Visual | Settings | Turned |
|---|---|---|
| Bar, clustered bar | `valueAxis.invertAxis`, `categoryAxis.switchAxisPosition` | whole: bars grow to the left, categories at the right |
| Clustered column, line, ribbon, categories that are texts | `valueAxis.switchAxisPosition`; the category sorted the other way | whole; in a clustered column chart also `layout.seriesOrderReversed`, for the columns of one category |
| Stacked column, combo, categories that are texts | `valueAxis.switchAxisPosition` | value axis at the right (a combo's second one at the left); the opposite sort not tried |
| Line, area, clustered column, numeric category axis | `valueAxis.switchAxisPosition`, `categoryAxis.invertAxis` | whole; the columns of one category keep their order (`layout.seriesOrderReversed` not tried on this axis) |
| Scatter | `categoryAxis.invertAxis` (X), `valueAxis.switchAxisPosition` (Y) | whole |
| Pie, donut | the category sorted the other way | whole: the slices are the mirror image, still from the top |
| Waterfall | `valueAxis.switchAxisPosition` | value axis only: sorted the other way the steps add up in another order, and Total stays at the right |
| Treemap | none | legend only |

- `categoryAxis.invertAxis` does nothing on categories that are texts, in column, stacked column, line, combo and
  ribbon charts.
- `layout.seriesOrderReversed` on a stacked bar chart changes which series touches the axis: an inverted axis already
  mirrors the stack, so it is not wanted there.
- An axis's title moves with its axis.

## Legends

`legend.position` moves the legend: `TopRight` and `BottomRight` for one in a row, `Left` (at the top of
the left side) and `LeftCenter` (its middle, the mirror of `RightCenter`) for one in a column.

Inside the legend nothing turns: the title comes first at the left, each mark is at the left of its name, and the
entries of a row run from left to right. `layout.seriesOrderReversed` does not reverse them. In a pie or donut the
opposite sort does, which is right for a row and turns a column upside down.

## Titles, subtitles and other texts of the frame

- `title.alignment` and `subTitle.alignment` (`visualContainerObjects`) set to `'right'` **move the automatic title
  and subtitle on their own**: no `show`, no `text`. The texts stay automatic ("Total", "par Region et Product"; the
  whole sentence as subtitle under a title of the author's). Seen on clustered column, bar, line, scatter, pie, treemap
  and list slicer; kept as written by a save.
- They must both be set: a title aligned to the right leaves its subtitle at the left.
- Where a visual shows no automatic title (table, matrix, both cards, classic slicer) the two alignments change
  nothing, and `show` alone does not bring one. A title the author wrote follows its alignment there too.
- The buttons Desktop adds beside the title of a table or matrix (sort, filter) and the header icons stay at the right.

## Tables, matrices, slicers and cards

| Visual | Settings | Turned |
|---|---|---|
| Table | fields in the opposite order; `columnHeaders.alignment`; `columnFormatting.alignment` per field; an explicit sort | columns, headers, values and the total row's values |
| Matrix | `rowHeaders.alignment`; `columnFormatting.alignment` with `styleHeader`, `styleValues`, `styleSubtotals`, `styleTotal` | texts only |
| List slicer | `selectionIcon.position` `'Right'`, `layout.alignment` and `value.horizontalAlignment` `'right'` | whole, but for the scroll bar |
| Button slicer | `value.horizontalAlignment` | texts only: the tiles run from left to right |
| New card | fields in the opposite order; `value.horizontalAlignment`, `label.horizontalAlignment` | whole |
| Classic slicer, classic card, multi-row card | none found | no: a classic slicer's header and boxes stay at the left |

- **Table.** Without an explicit sort the rows follow the order of the fields, so reversing the fields reorders the rows;
  with the author's first field as sort they keep their order. A table narrower than its visual stays against the
  left side; `columnHeaders.columnAdjustment` `'growToFit'` widens it to the right side. The word "Total" goes when the first
  column is a measure. The scroll bar stays at the right.
- **Matrix.** The row headers stay at the left with their +/- buttons, the columns keep their order (a descending sort
  on the column field was kept in the file and changed nothing on screen), and the grand total's column stays at the right. No
  setting for these was found.

## Texts of several scripts

Desktop lays every text out as a left-to-right one, whatever its first letter: titles, subtitles, cells, axis
labels, slicer items, legends and text boxes. Each Arabic or Hebrew run reads right, but the runs
follow one another from the left: «مبيعات 2026 (Sales) %50» is drawn with 2026 at the far left, and the full stop of a
Hebrew sentence is at its right end. Aligning to the right does not change it.

Invisible direction characters do, in the texts an author writes:

| Around the text | Titles | Text box |
|---|---|---|
| U+202B … U+202C | from right to left | from right to left |
| U+2067 … U+2069 | from right to left | not tried |
| U+200F … U+200F | still from left to right | not tried |

A save keeps them. Names that come from the data cannot be given them without changing the data.

## Not tried

The opposite sort on stacked columns, combos and areas; date axes; small multiples, drill, categories that scroll; funnels, gauges, KPIs and
maps; the reports Desktop opens in the service.
