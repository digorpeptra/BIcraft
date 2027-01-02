# BIcraft's visuals for Power BI

![Seven of BIcraft's visuals together: a football season as lines, an island's power as a ring, a city's bicycles as a calendar, flows over a map of the world, the waits of an emergency room, parcels by days and a gauge](images/visuals/BIcraft-visuals.png)

Nineteen free visuals you can add to your Power BI reports. You do not need BIcraft to use them:
download a file, import it, and the visual joins the others in the Visualizations pane.

[Download all of them (zip)](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-visuals.zip), or choose:

| Visual | What it is for |
|---|---|
| [BIcraft Spec](#bicraft-spec) | Draws a chart you describe in a short JSON text: bars, lines, points, areas, rules and labels, combined as you like. |
| [BIcraft Histogram](#bicraft-histogram) | Shows how the values of a numeric column are spread: how many fall in each range. |
| [BIcraft Bullet](#bicraft-bullet) | Compares a value with its target, one bar per item, over shaded bands that say how good the value is. |
| [BIcraft Box Plot](#bicraft-box-plot) | Compares how values are spread between groups: the middle half as a box, the usual range as whiskers, unusual values as dots. |
| [BIcraft Dumbbell](#bicraft-dumbbell) | Shows the change between two values for each item, such as last year and this year. |
| [BIcraft Org Chart](#bicraft-org-chart) | Draws a hierarchy, such as teams and their managers, as a tree whose branches open and close. |
| [BIcraft Venn](#bicraft-venn) | Counts what groups have in common, such as customers who buy in the shop, on the website or both. |
| [BIcraft Marimekko](#bicraft-marimekko) | Shows two shares at once: each column is as wide as its part of the total and is split by a second column. |
| [BIcraft Calendar Heatmap](#bicraft-calendar-heatmap) | Colours each day of the year by its value, so busy days, quiet weeks and seasons stand out. |
| [BIcraft Sankey](#bicraft-sankey) | Shows how amounts flow from one step to the next, with ribbons as wide as the amount. |
| [BIcraft Scatter+](#bicraft-scatter) | Compares two measures for many items: a point each up to 10,000, and a heat map of more, however many they are. |
| [BIcraft Line / Area+](#bicraft-line--area) | Draws values over time as lines or areas, with limits, a forecast part and the names at the end of the lines. |
| [BIcraft Waterfall+](#bicraft-waterfall) | Explains how a total is reached, step by step, with subtotals and a target. |
| [BIcraft Gauge / KPI+](#bicraft-gauge--kpi) | Shows one key figure against its target, as a dial, a bar or a card with its trend. |
| [BIcraft Card](#bicraft-card) | Shows figures in large type, one card per figure or per item. Reads from the left or from the right. |
| [BIcraft List slicer](#bicraft-list-slicer) | Filters the page by the values of a column, as a list or as buttons, with a search box. Reads from the left or from the right. |
| [BIcraft Map](#bicraft-map) | Shows places in one of four styles: bubbles, flows between places, coloured areas or density. It needs no internet access and no key. |
| [BIcraft Ring](#bicraft-ring) | Shows the parts of a whole as a ring or a pie, with the total in the middle and the smallest parts together. |
| [BIcraft Matrix](#bicraft-matrix) | Crosses rows and columns with their totals, with rows that expand and headers that stay in place. Reads from the left or from the right. |

## A heat grid needs none of them

To cross two columns and colour each cell by a value (visits by day and hour, sales by product and month),
use the matrix Power BI already has. In BIcraft, select **Heat grid** in the Visualizations pane, or
right-click a table, a matrix or a chart of two columns and a value and select **Turn into a heat grid**.
An agent or a script calls [`visual.heat_grid`](agents/commands.md#visualheat_grid).

![Heat grid: the hours of the day down, the days of the week across, from pale blue to strong blue where there are more visits](images/visuals/heat-grid.png)

- **Colours:** from pale to strong, or from orange to blue around 0 when the values have both signs. A cell
  without a value stays empty. The two colours stay apart for the usual forms of colour blindness.
- **Figures:** shown when they fit, always readable on their cell.
- **Size:** make the grid larger or smaller, and its columns, rows and texts share the new room. Set a column's width or the row padding yourself, and yours is kept.
- **Totals:** off. When they are on, they are not coloured and do not weaken the other colours.
- **Order:** days, months and hours written as texts follow the calendar. If the model does not know
  that order, BIcraft adds two hidden columns for it and says so.

The result is an ordinary matrix with its own conditional format, with nothing to install.

## An image of your own

Fill the parts of a ring, the bars or the tiles with a picture of yours: a leaf, a tile, your logo.

![A ring filled with blue tiles, a histogram filled with branches and three columns filled with chips of stone, over a page of pale leaves](images/visuals/patterns.png)

1. In BIcraft, select the visual, then **Format › Visual › Fill**, and choose **Image** as the fill.
2. Beside **Image**, choose a file: PNG, JPEG, WebP or SVG. The images of the report are in the list, for the next visual.
3. Set its size, how it repeats (side by side, each row moved by half, mirrored, once), the space between two and the turn. The sample
   under the settings follows.

**Image colors** keeps the picture's colours, or draws it in the colour of each bar, so that the legend still speaks. **Background image**, in
**Background and lines**, lays one behind the visual; an agent or a script can tile one behind a page (`page.format`). Names and figures stand on a plate, and high contrast puts images away. The report keeps
eight images at most, each made small enough to weigh nothing. [Every setting](formats/visual-identity.md#an-image-of-ones-own).

## One style for all of them

In BIcraft, **Design › Visual identity** gives every BIcraft visual of a report one style in one click: Press, Poster, Soft, Comic, Night,
or the plain look. Change any setting and keep the result as your own. Power BI's own visuals take what a report
theme holds: colours, fonts and background.

## Place the parts yourself

**Format › Lay out by hand** moves and sizes a visual's title, legend and chart, with the mouse, a finger or the arrows; the Format pane
takes exact numbers. **Same chart zone** lines up the axes of the charts you selected.

## A colour for each name

Give North its orange once, and it keeps it: whatever the filter, the order or the page's selection. In the Format pane, **Fill › Colors by name** takes
a list such as `North = #D9820B; South = #117568`. It names the series, groups or categories a visual tells apart by colour: the lines, the parts of a ring, the
segments of a Marimekko, the groups of a Scatter+ or a map, the sets of a Venn diagram, the nodes of a Sankey, the steps of a waterfall, the branches of
an organization chart, the marks of a Spec visual. Capital and small letters are the same.

## Bring a report's visuals to the newest version

A report carries its visuals, and Power BI draws with the ones it carries. An option that came later has no effect until they are updated: the Format pane
says so above the options, and **Update BIcraft's visuals** (also in **Insert › More visuals**) brings every BIcraft visual of the report to the version of your BIcraft.
Your settings stay; the look may change, since a version can draw differently by default. **Undo** takes it back.

## A small motif on a colour

Keep plain colours and let a small icon, or your logo, come back over them: a sun on Solar, a cup on Coffee.

![A ring whose parts have a wind turbine, a sun, a drop and a flame, columns with a logo and a Marimekko with a cup, a leaf and a slice of cake](images/visuals/motifs.png)

1. Select the visual, then **Format › Visual › Fill**, and choose **Small motif on the color** as the fill.
2. Beside **Motifs**, choose an icon, or a file for your logo; **+** adds one for the next colour. **One for each value** finds an icon by the words of your values.
3. Set the size, the space, the rows and the turn if you wish. The ink is the one that reads best on each colour, and just strong enough to be seen; you can
   choose white, dark, a lighter or a darker tone, or a colour of yours, and its strength.

**Background and lines** has the same settings for the ground of the visual, or of its chart alone. A motif stops around the figures written in a mark, and every name keeps its contrast.
[Every setting](formats/visual-identity.md#a-small-motif-on-a-colour).

## Add one to a report

1. Download the visual's `.pbiviz` file below. If you took the zip, extract it first.
2. Open your report in Power BI Desktop, or open it for editing in the Power BI service.
3. In the **Visualizations** pane, select **…**, then **Import a visual from a file**.
4. Power BI warns about visuals that come from a file. Select **Import** if you trust the source,
   then choose the file.
5. The visual's icon appears at the bottom of the pane. Select it, then drag your fields into it.

Microsoft's [steps][import] also turn on developer mode in Power BI Desktop before step 3. The
visual is saved in the report, so the people who open the report have nothing to install. To get a
newer version, import the new file the same way.

**For a whole organization.** A Fabric administrator can add the file to the
[organizational visuals][org] with **Add visual**, then **From a file**. Report authors then find it in
Power BI without downloading anything. If your organization blocks visuals that come from a file,
this is also the way to allow these.

## See them in their variants

The [Inspiration report](inspiration.md) has a page for each of these visuals, with three to five variants of clearly different characters: copy one into your
report and choose your own fields.

## Good to know

- **Not certified, and not in Microsoft's store.** Microsoft tests and certifies some visuals; these are not certified, nor offered in the
  Marketplace (AppSource): import the files of this page. Power BI can
  export a [certified visual][cert] to PowerPoint and show it in the e-mails of a report subscription. It
  does not do so for these. An organization can also allow certified visuals only; it can still
  add these as organizational visuals.
- **No network call.** The visuals draw the data Power BI gives them and send nothing anywhere. They
  ask Power BI for no special permission, and their source code
  ([Spec](../crates/engine/src/spec_visual), [first four charts](../crates/engine/src/bvis),
  [the charts after them](../crates/engine/src/chart_pack), [the card, the slicer and the matrix](../crates/engine/src/table_pack), [what they share](../crates/engine/src/visual_runtime))
  makes no web request. A test checks both. The Line / Area+ can carry links on its events: a link opens
  only when its reader clicks the event, in the browser and through Power BI, which asks first.
- **Free and open source.** The licence is [MIT](../LICENSE-MIT) or [Apache 2.0](../LICENSE-APACHE), as you
  prefer. You can use the visuals at work and share them.
- **Units are kept.** Axes and short labels have the currency, the unit or the percent sign of the measure (`$100K`, `40%`). Display units such as Millions apply to amounts, not to percentages.
- **Lines are easy to read.** Over the Line / Area+ or the lines of a Spec, the tooltip shows the values nearest to the pointer, wherever it is in the chart.
- **Sums are told.** A visual that would add up a ratio, an average or a distinct count says that its sum may not be the true total, and
  names the measure.
- **Checked files.** `SHA256SUMS`, on the [release page](https://github.com/digorpeptra/BIcraft/releases/latest),
  lists the fingerprint of each file.

Every visual also has a **Style** card in the format pane: look, colours, rounded corners, shadow,
background. The colours follow your report's theme until you change them.

In the tables below, a *column* is a field that names or groups things, and a *measure* is a number
to calculate. The pictures were drawn by BIcraft from invented data: a bike shop,
a football league, a concert hall, a hospital, an island's power and a city's bicycles. Under each large one, the visual's other faces; all are in the
[Inspiration report](inspiration.md), to copy.

## An icon beside each value

Give each value its icon: a wind turbine beside Wind, a sun beside Solar. Select the visual, then **Format**, **Icons of the values**. BIcraft can propose icons from the words of your values, in seven
languages; nothing is put before you click **Apply**.

![The same ring of energies with its icons beside the names, inside the parts, on discs, in place of the names, and with an arrow or a warning by the figure](images/visuals/icons-ring.png)

- **The icon follows the value.** Sort, filter or refresh: Wind keeps its turbine. A value you did not choose for has none, or the one you set for all the others.
- **Where you want it**: before or after the name, in its place, over the figure, or inside the bar, the part or the bubble. It is also in the legend, on the axis, on a card, in a list and in a table's rows.
- **By the figure too**: an arrow over 50, a warning under the target. Ask for these with the command [`visual.icons`](agents/mcp.md), by hand or through an agent.
- **Bars made of icons** in BIcraft Spec and Bullet: one icon for so many, the last one cut at the value, and a line that says what one icon stands for.

![Bars drawn as rows of icons, one for 5, and the icons on cards](images/visuals/icons-bars.png)

Where there is no room, the icon goes before the name or the figure does. Histogram and Calendar Heatmap have no named values, so no icons; Power BI's own charts have no place for one. In Power BI Desktop the
Format pane says how the icons look; you choose them in BIcraft. The details are in [the visuals' settings](formats/visual-identity.md#icons).

## BIcraft Spec

Draws a chart you describe in a short JSON text: bars, lines, points, areas, rules and labels, combined as you like.
The description goes in the **Spec** card of the format pane. BIcraft can write it for you; its form is in [spec-visual.md](formats/spec-visual.md).

![BIcraft Spec: “Three regions pass their target”. Bars, and a point for the target](images/visuals/BIcraft-Spec.png)

![BIcraft Spec, its other faces: “Jazz fills the hall: 1,784 seats of 1,800”, slanted columns, read from afar; “More bicycles than last year, every month”, an area, and a line over it; “Summer needs less power”, two years on the same quarters](images/visuals/BIcraft-Spec-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Category | column | the items along the axis |
| Values | measure | the numbers to draw, one or several |
| Small multiples | column | one small chart per item (optional) |

**Main options:** the spec itself, and the text of the labels, axes and legend.

[Download BIcraft-Spec.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-Spec.pbiviz)

## BIcraft Histogram

Shows how the values of a numeric column are spread: how many fall in each range.

![BIcraft Histogram: “The usual parcel takes two to three days”. Each class counted, the fullest in red](images/visuals/BIcraft-Histogram.png)

![BIcraft Histogram, its other faces: “More than half within four days”, for few classes, tall and wide; “An average day: 7,000 rides”, the shape, with a curve over it; “Most see a doctor within the hour”, soft steps, one to notice; “Nearly all parcels within a week”, how many are under a limit](images/visuals/BIcraft-Histogram-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Values | column | the numeric column to spread |
| Frequency | measure | how many times each value counts, usually a count of rows (without it, each distinct value counts once) |

**Main options:** number or size of the ranges, cumulative bars, density curve, labels, axis start and end; **Values are durations in** days, hours, minutes or seconds writes 3.5 hours as 3:30.

[Download BIcraft-Histogram.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-Histogram.pbiviz)

## BIcraft Bullet

Compares a value with its target, one bar per item, over shaded bands that say how good the value is.

![BIcraft Bullet: “Six shops of eight reach their mark”. For each item and the mark to reach](images/visuals/BIcraft-Bullet.png)

![BIcraft Bullet, its other faces: “The South goes furthest”, standing up, beside columns; “The East stops short”, a thin bar and a wide mark](images/visuals/BIcraft-Bullet-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Category | column | one bar per item (optional) |
| Value | measure | the value reached |
| Target | measure | the value aimed at (optional) |
| Bands | measure | up to four limits of the shaded bands (optional; by default 60, 80 and 100 % of the target) |
| Maximum | measure | the end of the last band (optional) |
| Tooltips | measure | more values in the tooltip (optional) |

**Main options:** horizontal or vertical bars, the bands' limits, colour and opacity, the target mark's width and length, labels.

[Download BIcraft-Bullet.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-Bullet.pbiviz)

## BIcraft Box Plot

Compares how values are spread between groups: the middle half as a box, the usual range as whiskers, unusual values as dots.

![BIcraft Box Plot: “Four minutes for a vital case, an hour and three quarters for a sprain”. Every patient is a point, the stroke is the middle one](images/visuals/BIcraft-BoxPlot.png)

![BIcraft Box Plot, its other faces: “Riga waits the longest for its parcels”, the usual range, and what is apart; “The West is served first”, the shape of each group, lying down](images/visuals/BIcraft-BoxPlot-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Category | column | one box per item (optional) |
| Sample | column | what is measured, one value each: an order, a day, a person |
| Value | measure | the value of each sample |

**Main options:** vertical or horizontal boxes, mean, outliers, notches, a violin shape behind each box, axis start and end.

**Two other shapes**, under **Boxes**, **Shape** in the format pane:

- **Lowest and highest**: a bar from the lowest to the highest value of each group on one scale, coloured by value, with a dot at the
  median and both ends in figures. Easier to read than a box for someone who has never seen one.
- **Each value**: the shape of the values, and under it a point for each, with a stroke at the median. Past 3,000 points it draws a
  sample and says so.

**Value marked in the middle** chooses the median or the mean, **Order** puts the groups from the highest to the lowest of it, or the other way, and **Explain the marks** shows or hides the key.
[`examples/visuals-shapes.json`](../examples/visuals-shapes.json) makes a report with both, and the calendar's stripes.

[Download BIcraft-BoxPlot.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-BoxPlot.pbiviz)

## BIcraft Dumbbell

Shows the change between two values for each item, such as last year and this year.

![BIcraft Dumbbell: “Foundry win the second half of the season”. Points of each club, before and after the winter break](images/visuals/BIcraft-Dumbbell.png)

![BIcraft Dumbbell, its other faces: “The sun overtakes gas”, a slope for each source, last year and this year; “The West grows, the East shrinks”, the gaps alone, without figures](images/visuals/BIcraft-Dumbbell-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Category | column | one row per item |
| Start | measure | the first value |
| End | measure | the second value |
| Tooltips | measure | more values in the tooltip (optional) |

**Main options:** dumbbells or a slope chart, the colours of the two values and of the line, labels, axis start and end.

[Download BIcraft-Dumbbell.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-Dumbbell.pbiviz)

## BIcraft Org Chart

Draws a hierarchy, such as teams and their managers, as a tree whose branches open and close.

![BIcraft Org Chart: “430 people care for the city, a third of them in surgery”. The teams, from the top down](images/visuals/BIcraft-OrgChart.png)

![BIcraft Org Chart, its other faces: “Every ward at a glance”, from left to right, for long names; “Four departments”, the first level, to open as needed](images/visuals/BIcraft-OrgChart-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Id | column | the identifier of each box |
| Parent id | column | the identifier of the box above it, empty at the top |
| Label | column | the text of the box (optional) |
| Value | measure | a number under the text (optional) |
| Image URL | column | a picture stored in the data as a `data:` address; a web address is not loaded (optional) |

**Main options:** the direction of the tree, levels open at the start, show the values, colours of the boxes, lines and buttons.

By itself the tree grows down, or from left to right when its names are whole that way and would be cut the other way;
**Tree direction** (**Tree** card) chooses one. A long name is written on two lines before it is shortened.

A tree too large for its visual is moved by dragging it, with the wheel, the bars or the keyboard; "Back to the
start" takes it back. The report is not changed.

[Download BIcraft-OrgChart.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-OrgChart.pbiviz)

## BIcraft Venn

Counts what groups have in common, such as customers who buy in the shop, on the website or both.

![BIcraft Venn: “One customer in eight shops everywhere”. What three groups have in common](images/visuals/BIcraft-Venn.png)

![BIcraft Venn, its other faces: “78 buy online and in the shop”, two groups, circles at their size; “Eleven only know the app”, circles with an outline, to print](images/visuals/BIcraft-Venn-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Item | column | what is counted, such as a customer |
| Set | column | the group the item belongs to; one row per item and group |

**Main options:** circles sized by their counts (two groups), what to draw with five groups or more, colours, counts, legend.

[Download BIcraft-Venn.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-Venn.pbiviz)

## BIcraft Marimekko

Shows two shares at once: each column is as wide as its part of the total and is split by a second column.

![BIcraft Marimekko: “Bikes rule the South, helmets the East”. The width counts as much as the height](images/visuals/BIcraft-Marimekko.png)

![BIcraft Marimekko, its other faces: “Lyon, Porto, then four more”, many columns, one for each shop; “Winter burns the gas”, the colours alone, without figures](images/visuals/BIcraft-Marimekko-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Category | column | one column per item |
| Series | column | the parts of each column (optional) |
| Value | measure | the number to share out |
| Tooltips | measure | more values in the tooltip (optional) |

**Main options:** widest column first, an axis for the widths, colours, labels, legend, gridlines.

[Download BIcraft-Marimekko.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-Marimekko.pbiviz)

## BIcraft Calendar Heatmap

Colours each day of the year by its value, so busy days, quiet weeks and seasons stand out.

![BIcraft Calendar Heatmap: “21 June, the night of music: 21,900 bicycles out”. Each day of two years, from the quietest to the busiest](images/visuals/BIcraft-CalendarHeatmap.png)

![BIcraft Calendar Heatmap, its other faces: “July keeps the heat”, three months only, in your own two colours: the temperature; “Winter empties the streets”, a stripe for each day](images/visuals/BIcraft-CalendarHeatmap-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Date | column | the day |
| Value | measure | the number of the day |

**Main options:** only the months or weeks with data, weeks that start on Sunday, first month of the year, colours, legend, and on its scale up to two limits of yours, such as those of a standard.

**The year as stripes:** turn on **One stripe per day**, under **Dates**: a thin stripe per day over the whole height, one band per year, so the
seasons stand out. A day without data is a dash, unlike a low value. Point at a stripe for its day and value.

[Download BIcraft-CalendarHeatmap.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-CalendarHeatmap.pbiviz)

## BIcraft Sankey

Shows how amounts flow from one step to the next, with ribbons as wide as the amount.

![BIcraft Sankey: “A third of the island's power lights its homes”. From four sources to five uses, in GWh: wide steps with room between them](images/visuals/BIcraft-Sankey.png)

![BIcraft Sankey, its other faces: “Most visits pass by an item”, quiet ribbons, strong steps; “Most leave without buying”, coloured by where they end](images/visuals/BIcraft-Sankey-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Source | column | where the flow starts |
| Destination | column | where it goes |
| Weight | measure | the amount |
| Steps | column | up to four steps between the two (optional) |

**Main options:** ribbon colour by source, by destination or fixed, ribbon opacity, width and spacing of the blocks, colours, labels.

[Download BIcraft-Sankey.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-Sankey.pbiviz)

## BIcraft Scatter+

Compares two measures for many items: a point each up to 10,000, and a heat map of more, however many they are.

![BIcraft Scatter+: “Rain keeps a third of the riders at home”. A dot for each day of the year: rides and temperature](images/visuals/BIcraft-ScatterPlus.png)

![BIcraft Scatter+, its other faces: “Bilbao: quick to deliver, quick to grow”, a third measure in the size; “Two products in five to keep”, four corners, each with its name](images/visuals/BIcraft-ScatterPlus-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Details | column | one point per item |
| Legend | column | the colour of the points (optional) |
| X axis | measure | the horizontal value |
| Y axis | measure | the vertical value |
| Size | measure | the size of the points (optional) |
| Cell colors | measure | the colour of a heat map's cells: its average in each (optional) |
| X thresholds | measure | where the coloured zones are cut across, one number for the whole chart (optional) |
| Y thresholds | measure | where they are cut up the chart, one number for the whole chart (optional) |
| Zone names | measures | the names of the zones, one measure a zone, each the same text for the whole chart (optional) |
| Zone colors | measures | their colours, one measure a zone, such as `"#2E7D32"` (optional) |
| Tooltips | measure | more values in the tooltip (optional) |

**Main options:** points or a heat map with the scale of its colours, histograms or boxes along the axes, a trend line for all or for each group, four named quadrants, zones coloured by thresholds, labels on the top points or on those you select, a logarithmic or a reversed scale on each axis.

**Many points:** past 10,000 the chart turns into a heat map by itself, since more points cannot be told apart. Each cell says how many points it holds and where they are; click it to select them all. Points far from the others stay points, so that you still see them.
**Show the points**, under the chart, draws them one by one until you close the report; Format › Drawing keeps that choice, or the heat map, for good. Averages, thresholds, shares and the trend line are always those of every point.
Power BI's own scatter chart does the same in BIcraft, where its Points card has the same choice. In Power BI, the visual is given 30,000 points at most, and says so when there are more.

**Zones by thresholds:** switch on Threshold zones, then give up to four thresholds on each axis: a value, the average, the median, a percentile or a measure. Each zone has its colour, its name and its share of the points; click a name to select them.
A name or a colour can come from a measure: the first measure of **Zone names** is for zone 1, the second for zone 2.
The names stand in the zones, or in a legend on the side of your choice.

**Values from one to a million:** Format › X axis or Y axis › Logarithmic scale gives each power of ten the same room. Points of zero or less have no place on it; a line under the chart counts them. **Reverse the axis** puts the low values at the right or at the top, for a rank or a price where less is better.

![BIcraft Scatter+: discount against margin, cut in zones from red to green, each with its name and its share of the products](images/visuals/BIcraft-ScatterPlus-zones.png)

[Download BIcraft-ScatterPlus.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-ScatterPlus.pbiviz)

## BIcraft Line / Area+

Draws values over time as lines or areas, with limits, a forecast part and the names at the end of the lines.

![BIcraft Line / Area+: “Foundry pass Harbour on the last day”. Points of eight clubs, round after round: two to follow, each line with its name](images/visuals/BIcraft-LineAreaPlus.png)

![BIcraft Line / Area+, its other faces: “Ahead of last year, all along”, what two years have between them; “Winter overfills the wards”, over a limit, in another colour; “Four sources, one island”, layers that add up](images/visuals/BIcraft-LineAreaPlus-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Axis | column | the dates |
| Series | column | one line per item (optional) |
| Value | measure | the number to draw |
| Second value | measure | a second number, to shade the gap between the two (optional) |
| Note | measure | a text to write on the line at its date (optional) |
| Events | measure | what happened that day, over the lines (optional, see below) |
| Tooltips | measure | more values in the tooltip (optional) |

**Main options:** lines, areas, stacked or stacked to 100 %, up to three limits with shading, coloured zones between two values or two dates, a dashed forecast, labels on the last or extreme points, colours by rule.

**Lines that tell one story:** in the **Lines** card, *One series in color, the others in gray* keeps one line in colour. Name it in
*Emphasized series*; left empty, it is the one that changed most from its first value to its last, and the visual says so over the
lines. **Notes on the curve** takes up to three notes, each a date and a text; a measure in **Note** writes others, for example
`SELECTEDVALUE(Events[Title])`. A note stands where no line crosses it.

![Four lines, one in blue and three in grey, with a note at a date](images/visuals/BIcraft-LineAreaPlus-story.png)

**Coloured zones:** in the **Colored zones** card, up to four bands behind the lines, each between two values (a comfortable range) or
two dates (a season, works in a street), with a name. An end left empty is the edge of the chart.

![Visitors by month, a green band between 70 and 85 thousand and a grey one from September to December 2024](images/visuals/BIcraft-LineAreaPlus-zones.png)

**What happened that day:** a price rise, a campaign, an outage. Right-click the curve at a date and choose *Add an event*: BIcraft
keeps it in a small table of the model, "Events", made the first time. Right-click its mark to correct it or remove it. To show a table you already have, choose *Events from a
table* in the same menu, or run `visual.set_events` with its columns of dates and titles, and if you like those of ends, kinds,
details and links. Each event is a thin line under a mark; one that lasts is a shaded band; events close together are one mark with
their number. The pointer or the keyboard on a mark tells the rest. The report's filters and the model's roles apply to them, once
the table is related to what they filter (a table of countries, of products). Power BI's own line, area and column charts cannot show
such events: change the chart into this one.

[Download BIcraft-LineAreaPlus.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-LineAreaPlus.pbiviz)

## BIcraft Waterfall+

Explains how a total is reached, step by step, with subtotals and a target.

![BIcraft Waterfall+: “From 5,820 of sales to 502 of profit”. Long names, steps lying down; thousands of euros](images/visuals/BIcraft-WaterfallPlus.png)

![BIcraft Waterfall+, its other faces: “Purchases weigh most”, an income statement, line by line; “Two shops take back 457K €”, the gap to the target, shop by shop](images/visuals/BIcraft-WaterfallPlus-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Category | column | the steps (optional when there are several values) |
| Group (subtotals) | column | adds a subtotal at the end of each group (optional) |
| Subtotal flag | column | marks the steps after which a subtotal is drawn (optional) |
| Target | measure | the total aimed at (optional) |
| Values | measure | the amounts; several measures become the steps |
| Tooltips | measure | more values in the tooltip (optional) |

**Main options:** how it stands, subtotals every few steps, colours by rise and fall, by step or by rule, labels as values or percentages.

**Orientation** (**Waterfall** card):

- **Automatic**: upright, or lying when a name would be cut under its bar;
- **Vertical** or **Horizontal**: always so;
- **Income statement**: lying, with every name whole, totals in grey and bold, and only what goes up or down in colour, with its sign. Show
  the value and the percentage in the **Labels** card, and the percentages stand in a column of their own.

A report saved with an earlier version of the visual stays upright until the visual is updated.

[Download BIcraft-WaterfallPlus.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-WaterfallPlus.pbiviz)

## BIcraft Gauge / KPI+

Shows one key figure against its target, as a dial, a bar or a card with its trend.

![BIcraft Gauge / KPI+: “One point short of a full season”. A needle and its bands](images/visuals/BIcraft-GaugeKpi.png)

![BIcraft Gauge / KPI+, its other faces: “December ends above its target”, the figure and its trend; “One parcel in four comes late”, a bar, when the height is short; “A December like the others”, is this month in the usual range?](images/visuals/BIcraft-GaugeKpi-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Trend | column | the dates of the small trend line (optional) |
| Value | measure | the figure |
| Target | measure | the figure aimed at (optional) |
| Minimum | measure | the start of the scale (optional) |
| Maximum | measure | the end of the scale (optional) |
| First threshold | measure | where the second colour starts (optional) |
| Second threshold | measure | where the third colour starts (optional) |
| Third threshold | measure | where the fourth colour starts (optional) |
| Previous value | measure | an earlier figure to compare with (optional) |
| Small multiples | column | one gauge per item (optional) |
| Tooltips | measure | more values in the tooltip (optional) |

**Main options:** dial, bar, card or trend, compare with the target or the previous value, lower is better, needle, colours of the bands, the same scale in all small multiples.

**Is this figure normal for us?** With a field in Trend, the style **Trend over its usual range** (**Gauge** card) draws the
figures over the band where they usually are, and says in a sentence whether the latest is in it, and since when it is not. Points out of the band
are rings, not only another colour.

- Give the band in the **Range** card (**Usual range from** and **to**; one of them alone is enough).
- Or give nothing: the band is then the average of the figures before the latest, two standard deviations on each side. The visual says that it comes from the
  past, and the band's tooltip gives the rule. It takes at least five earlier figures. It tells what is unusual, not what is good.

[Download BIcraft-GaugeKpi.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-GaugeKpi.pbiviz)

## BIcraft Card

Shows figures in large type, one card per figure or per item. Reads from the left or from the right.
With a category, each of its items has a card with all its figures; when the cards are too many for the space, they scroll. Clicking a card filters the other visuals of the page.

![BIcraft Card: “Foundry climb five places to the title”. A ranking, the places won and the gap to the first](images/visuals/BIcraft-Card.png)

![BIcraft Card, its other faces: “Jazz and opera play to full houses”, one card for each item, a band of colour on it; “The more urgent, the shorter the wait”, the name above, and an outline](images/visuals/BIcraft-Card-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Category | column | the items, one card each (optional) |
| Values | measure | the figures, up to 12 |
| Previous value | measure | what a ranking compares with: last year, last month, the budget (optional) |
| Tooltips | measure | more values in the tooltip (optional) |

**Main options:** cards per row, alignment, a title, the place of the labels, display units and decimals, fonts and colours, reading direction (**Style** card).

**A colour by a measure:** **Cards › Color of the value** takes a colour, or a measure that gives one: red under the target, green above. With a category, each card has its own.

**Cards as a ranking:** switch on the **Ranking** card. Each item has a row with its rank, the places won or lost since the previous
value, its figure and its gap to the first; the highest is first, or the lowest. Equal figures share a rank (`4=`), an item without a
figure comes last without one. **Gap to the first** can be left out. For the places, give **Previous value** a measure such as
`CALCULATE([Revenue], SAMEPERIODLASTYEAR('Date'[Date]))`; without it, the visual says what is missing. In BIcraft, **Compare with a previous period…**, in the
Format pane, makes that measure for you.

![Six branches ranked by revenue, with arrows and the number of places won or lost](images/visuals/BIcraft-Card-ranking.png)

[Download BIcraft-Card.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-Card.pbiviz)

## BIcraft List slicer

Filters the page by the values of a column, as a list or as buttons, with a search box. Reads from the left or from the right.
When all the items can fit, they close up rather than scroll.
Click an item to choose it, Ctrl+click to add others; clicking the only chosen item clears the choice.

![BIcraft List slicer: “Which evening?”. Buttons under a search, for a long list](images/visuals/BIcraft-ListSlicer.png)

![BIcraft List slicer, its other faces: “Which months?”, buttons in rows, for values everyone knows; “How urgent?”, one choice at a time](images/visuals/BIcraft-ListSlicer-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Field | column | the values to choose from |

**Main options:** list or buttons, buttons per row, one item only, Select all, search box, colour of the chosen items, reading direction (**Style** card).

[Download BIcraft-ListSlicer.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-ListSlicer.pbiviz)

## BIcraft Matrix

Crosses rows and columns with their totals, with rows that expand and headers that stay in place. Reads from the left or from the right.
Drag the edge of a header to change the widths. The picture shows it read from the right, with invented data in Arabic.

![BIcraft Matrix: “Symphony earns a third of the takings”. A bar beside each figure](images/visuals/BIcraft-Matrix.png)

![BIcraft Matrix, its other faces: “Four sources, four seasons”, a line for each row; “Bikes pass five million”, headers in colour, without lines](images/visuals/BIcraft-Matrix-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Rows | column | what the rows stand for; with several, each opens on the next (optional) |
| Columns | column | what the columns stand for (optional) |
| Values | measure | the numbers, one or several |

The columns share the whole width (**Fill the width**, **Column widths** card).

- **Values on rows** (**Values** card): the values stand one under the other in each row instead of side by side, which suits a statement with few columns and many figures. Bars in the cells need the values in columns.
- **Width of the columns of a value** (**Column widths** card): `Sales = 120; Margin = 80` sets the columns of these values, in pixels; the others share what is left.
- **Sort by a header**: click the name of a value, or that of the rows, to sort by it; click again for the other way. An arrow shows which.
- **Bars in the cells**: a bar beside the figures of one value, chosen by its name (the first value when none is given). Values under zero go the other way,
  in another colour.
- **Colors and icons by rule**: the cells of one value take a background, a text colour or an icon by their value, between the lowest and the highest or by one or two limits of yours.
- **Line for each row**: put a date last in **Columns** and turn it on; the dates become one small line for each row, beside its total. Each line has its own
  scale: compare their shapes, not their heights. The tooltip gives the first and the last figure.

**Main options:** totals of rows and columns, widths, bars, lines, gridlines, shaded rows, fonts and colours of the headers and values, display units and decimals, reading direction (**Style** card).

[Download BIcraft-Matrix.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-Matrix.pbiviz)

## BIcraft Map

Shows places in one of four styles, chosen under **Map › Map style**. The map is inside the visual: it asks for no internet access, no key and no
map service, and the places in your data are sent nowhere.

![BIcraft Map: “Half of the parts come from the Far East”. Flows, as wide as the amount](images/visuals/BIcraft-Map.png)

![BIcraft Map, its other faces: “France orders the most”, areas, from pale to strong; “Eight shops, eight weights”, bubbles, for places of unlike size; “Sydney, the far end”, a globe, for far places](images/visuals/BIcraft-Map-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Location | column | countries, regions or towns, by name (in seven languages) or code (`FR`, `US-TX`) |
| Latitude | column | with the longitude, the exact position, instead of a location |
| Longitude | column | see Latitude |
| Destination | column | where each flow goes (the Flows style) |
| Legend | column | the groups that take a colour each (bubbles and flows) |
| Value | measure | the size of the bubbles, the width of the flows, the shade of the areas (optional) |
| Country, region | columns | where each place is, the widest first, up to three: they tell towns of one name apart (optional) |
| Tooltips | measures | more figures shown over a place |

- **Light**: a bubble per place, its area as the value, with the name and the value of the largest.
- **Flows**: a curve from each origin to each destination, as wide as its value. The names are at both ends. It goes the short way round the world.
- **Colored areas**: countries or regions in five shades, as many of them in each shade; the legend gives the bounds.
- **Density**: thousands of points at once, by the sum of their values or by their number, in one of three drawings (**Density › Density style**):
  - **World in tiles**, the default: the land itself is made of small hexagons, pale where there is nothing, coloured by rank where there are points. A point just off a coast goes to the nearest tile, one far at sea has a tile of its own, and a country too small for a tile keeps one: the tiles add up to your total.
  - **Separate dots**: one dot for each cell of a regular grid, its area and its shade as the value. Two dots never touch.
  - **Smooth halo**: a continuous shade, cut at the coasts, with the borders seen through it. **Reach of the halo** says how far a point spreads.

Tiles and dots keep one size on the screen at every zoom; **Cell size** sets another. Point at a tile, a dot or a place of the halo, or reach it with the keyboard, for its value and its number of points; a click filters the page by them.
**The colours are yours, in all three**: under **Density › Color scale**, the map's colour from pale to dark, two colours of the theme, yellow to red, a scale that is safe for color blindness, or your own colours for the lowest, the middle (optional) and the highest value. **Color steps** makes 2 to 9 steps of a continuous scale; **Map › Land color** sets the land. The legend shows the same scale with its values.

![The density of the map in tiles, dots and a halo, each with 12,000 orders over the world and 8,000 visits in one country](images/visuals/BIcraft-Map-density.png)

![The halo in three scales of colour: yellow to red, safe for color blindness, and two colours of the theme](images/visuals/BIcraft-Map-density-colors.png)

The plan of the world is your choice too, under **Map › World map**:

| World map | What it is for |
|---|---|
| Familiar, as on the web | the one everybody knows (Mercator). Lands far from the equator look larger than they are: Greenland as large as Africa. The default |
| Areas compared fairly | a country twice as large is drawn twice as large (Equal Earth): the one for coloured areas and for density, where a cell stands for the same surface everywhere |
| Balanced shapes and areas | neither shapes nor areas are exact, both look right (Natural Earth) |
| Globe | the earth seen from far away. Drag it, or hold Shift and press an arrow, to turn it. What is on the far side is counted under the map |

**Center of the map** puts Europe and Africa, the Americas, Asia and the Pacific, your data or a longitude you type in the middle, in every plan; the globe also takes a latitude. There is no tilted map with columns: they would hide one another. The world is cut on the opposite side, and a flow over the cut goes on from the other edge.
When areas are coloured on the familiar map, the Format pane offers **Compare areas fairly**, in one click. It changes nothing by itself.

![BIcraft Map: bubbles, flows, coloured areas and density, each on the familiar map, with areas compared fairly, balanced, and on a globe, from three centres](images/visuals/BIcraft-Map-plans.png)

Zoom with the wheel, two fingers, the buttons or `+` and `-`; drag to move, or hold Shift and press an arrow. The last button, or `0`, goes back to the whole map.
A location is a country, a region, a town of more than 5,000 people or so, or a postal code (23 countries; the start of the code is enough in the United Kingdom or Canada). A place that is not found is counted and named under the map, and so is a name that
several places have, or a department's number alone, with what to add: the country, in the Country, region well, or after a comma (`33, France`). That well takes up to three fields, the widest first: the country, then the state, tell Paris in Texas from Paris in France, and the tooltip says them.
On a dark land of your choice under a light theme, and the other way round, the names, the shades and the buttons take the inks that read on it. A name stands on the side of its bubble where it cannot be taken for a neighbour's.

Your own areas (sales areas, communes, catchment areas) take the place of countries and regions: Format pane › Outlines of your own…, with a TopoJSON or GeoJSON file in longitudes and latitudes. Each location is matched with any name the file gives an area, or with the one property you choose;
the areas are kept with the report, made lighter when the file is heavy, and the form can remove them.

The outlines and the larger towns are those of [Natural Earth](https://www.naturalearthdata.com/), in the public domain; the smaller towns and the postal codes are those of [GeoNames](https://www.geonames.org/), under CC BY 4.0. They make this visual larger than the others: about 1.8 MB in each report that uses it.

**Main options:** style, world map, center, colours of the marks, the land, the borders and the sea, size and transparency of the bubbles, width of the flows, drawing, colours and size of the density, number of labels, legend, zoom buttons.

[Download BIcraft-Map.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-Map.pbiviz)

## BIcraft Ring

Shows each category's share of a total, as a ring with a figure in the middle or as a pie. The largest part comes first; past a number of parts the smallest are one, named Other with how many it holds. Point at Other to see its five largest, click it to select them all.

![BIcraft Ring: “A third of the island's power is wind”. The total inside, the shares around](images/visuals/BIcraft-Ring.png)

![BIcraft Ring, its other faces: “South and West: seven tenths”, a pie, its figures in the parts; “Four shops make 63% of the sales”, the largest, the others together](images/visuals/BIcraft-Ring-more.png)

| Field | Takes | What to put in it |
|---|---|---|
| Category | column | what the total is split by |
| Value | measure | the total to split; values below zero are left out and counted under the drawing |
| Around | column | splits each part again, in a ring around the first (optional) |
| Small multiples | column | a ring for each of its values, with the same colours (optional) |
| Tooltips | measures | more figures shown over a part |

- **Labels** beside the ring, in the parts or in the legend: the names, and the share, the value or both. In a narrow place those beside the ring go to the legend.
- **In the middle**: the total, or the share of the largest part, with a text of yours under it if you want.
- **For a presentation**, **Style › Preset › Bold** keeps one part in colour and the others in grey.

Click a part to filter the page; with the keyboard, Tab then Enter.

**Main options:** inner radius (0 for a pie), rounded ends, gap between the parts, start angle, order, most parts, a colour for each part or by a measure's rule, legend.

[Download BIcraft-Ring.pbiviz](https://github.com/digorpeptra/BIcraft/releases/latest/download/BIcraft-Ring.pbiviz)

[import]: https://learn.microsoft.com/power-bi/developer/visuals/import-visual
[org]: https://learn.microsoft.com/fabric/admin/organizational-visuals
[cert]: https://learn.microsoft.com/power-bi/developer/visuals/power-bi-custom-visuals-certified
