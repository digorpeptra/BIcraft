# The zones of a visual: title, legend, chart, axes and notice placed exactly

Sources: our own design. How a report theme sets a visual's properties (`visualStyles`) and which settings Power BI's own
visuals have for their legend, title and plot area are Microsoft Learn's "Use report themes in Power BI Desktop" and the public
report theme schema. ROADMAP M12.3, G1273.

By itself a visual of ours shares its room out: axis titles, legend, values and names give way in the order of
[render.md](../dev/render.md#in-a-small-place) "In a small place". **That stays the default, equal to the byte.** Each part can also be
given a zone, and each setting stands alone: what is not set is still found by the visual.

## The settings

They are ordinary settings of the Format pane, in five cards, carried by `KEYS` of `crates/render/src/identity.rs` as those of a
[visual identity](visual-identity.md): the capabilities, both format panes, `identity.list`, the theme and an identity's file have
them too. A section is a format object of the visual: `legendZone` is `idLegendZone`.

| Section | Settings | Visuals |
|---|---|---|
| `titleZone` | `side` (`top`, `bottom`, `left`, `right`, `free`), `size` with its `unit` (`percent` of the visual, the default, or `pixels`), `align` (`start`, `center`, `end`), `margin` (px), and for `free`: `x`, `y`, `width`, `height` in percent, `over` (the chart does not make room) | all, for the title they draw (`title.show`) |
| `legendZone` | the same | Spec, Dumbbell, Line / Area+, Waterfall+, Marimekko, Scatter+, Venn, Map, Ring, Calendar (its scale; so is that of a Scatter+ drawn as a density) |
| `chartZone` | `x`, `y`, `width`, `height` in percent: **the plot area itself**, without the names of its axes; `margin` (px) around the chart and its names | all |
| `axesZone` | `beside` and `under`, the width and height the names of the axes have, with their `unit` | those with axes: Spec, Histogram, Bullet, Box plot, Dumbbell, Line / Area+, Waterfall+, Marimekko, Scatter+ |
| `noticeZone` | `side` (`top`, `bottom`), `size` with its `unit`, `align`, `margin`: the line that says what is not drawn | all |

`title.subtitle` is a line under the drawing's title.

Percentages are of the visual's whole room, under the container's own title and padding. A visual without axes (Venn, Sankey, calendar,
map, card…) has its whole drawing in the chart's zone. So has BIcraft Ring: the ring stays round in the middle of its zone, with the names beside it when they stand there.

## How it is drawn

`arrange` (`crates/render/src/zones.rs`, `crates/engine/src/visual_runtime/zones.ts`) runs the visual's layout, which knows nothing of zones:

1. The notice's band, then the title's (`identity::title`, around the drawing) leave the drawing its room.
2. The layout is run once for its legend, which it **describes** (title, items, swatches, texts) instead of being placed by it. The legend is then
   drawn in its own box: one item a row in a column, side by side on as many rows as the box holds, which the reader scrolls when it does not hold them all (a single row by its items, more by their lines, a column under its title), and
   `+7` for what is left out. A ring's items have their figures after their names, and a name is cut before its figure is; its column stands by the ring's middle
   and may take what a square leaves it, as without a zone. The names of a ring that stand beside it are no legend: `legendZone` places them once they are
   in one (`labels.place`, or by itself in a small place).
3. The layout is run without its legend in the room left, and again, six times at most, in a box chosen so that its **plot** falls where it is
   asked: a plot's margins depend little on its size, so two runs are the rule. Every primitive, point, scroll bar and place of a
   map moves with it.

**High contrast** keeps the zones: they are places, not colours. **From right to left** a zone's `x` counts from the right, where reading starts, and
the names of the axes are beside the chart on that side; `left` and `right` stay the left and the right, as the legend's position does.

## When there is not enough room

What was not set goes first, in the order it always did; what was set goes last, and what could not be kept is said
(`lost`: in the Format pane, over the visual in the Layout mode).

- A chart set where its legend stands by itself: the legend goes to its side, else to the right, the foot, the top or the left, where the chart leaves it
  the room; nowhere, it is left out and said.
- A chart that would leave the names of its axes no room: its edge moves so that they are whole, and it is said. Names are never cut nor dropped for a zone.
- A band that would leave the chart less than 60 px is given less, and it is said.
- A zone of a legend that is not drawn (the names stand at the ends of the lines or beside the parts, or it is switched off) has no effect, and it is said (`noLegend`).
- No text is drawn over another unless `over` is set; a legend over the chart then stands on a plate of the ground's colour.

## By hand

**Lay out by hand** (Format › Zones, and at the top of the Format pane) shows the zones of the selected visual as outlines: drag one to place it freely, drag
an edge or a corner to size it; the inner edge of a band changes its size at its side. An edge near the visual's edges, its middle or
another zone's edge snaps to it (Alt: no snapping). The Format pane shows the numbers as they change. One gesture is one `visual.format`, so one undo
step. Escape drops a gesture, then ends the mode.

![The zones of a Marimekko on the page, its legend placed freely, beside the Format pane](../images/visuals/zones-mode.png)

From the keyboard: Tab goes from zone to zone, the arrows move the one with the focus by 1 % (Shift: 5 %), Ctrl+Shift and the arrows change its size,
Delete gives it back its own place. A finger takes an edge from further away.

## Between visuals

- `zones.same` (Format › Zones › Same zones as): the selected visuals take the zones of another one.
- `zones.align` (Same chart zone): the selected charts take the room every one of them has, so that their axes line up: the same edges on the page where the
  visuals face each other (one under another, or side by side), else the same margins. Written as each visual's own `chartZone`.

Zones are the visual's own settings: copying it carries them, and an identity saved from it carries them to a whole report.

## Power BI's own visuals

They have what the public format gives them and nothing more: the legend's position, the title and its alignment, the plot area's transparency, in their
Format pane under those names. The Layout mode says so when one is selected.

## Not seen in Power BI Desktop

Written from the public documents and never opened there (G1273).
