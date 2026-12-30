# Inspiration: every visual in its variants

A report to take ideas from. It has one page for each visual, BIcraft's own and Power BI's: 35 pages and
174 variants, side by side, each with a title that says when to use it. All of them show the same small synthetic model, in
English or in French. When one suits you, copy it into your report and choose your own fields.

```sh
bicraft-cli run --cmd 'template.new={"id": "inspiration", "lang": "en"}' --cmd 'file.save_as={"path": "Inspiration.pbip"}'
```

In the app: **File › New**, then **Inspiration** under *Ideas*.

## Take a visual

1. In the Inspiration report, click the variant you like and press Ctrl+C.
2. Go to your report, open in another tab or another window, and press Ctrl+V on the page where you want it.
3. **Choose the fields** opens with each field the visual showed. Pick one of yours for each, or *Do not show it*;
   a field of the same name is already chosen. OK shows them, and the look stays: colours, labels, sort, reference lines.

The visual takes the theme of your report. One of BIcraft's own visuals brings its package with it, so that Power BI draws it too.
To change the fields later, right-click the visual, then **Replace fields**.

From the command line or for an agent, `visual.copy` gives the clip and says what its fields are (`clip.fields`), and `visual.paste` takes yours:

```json
{"page": "Overview", "clip": {"…": "what visual.copy returned"},
 "fields": [{"from": "Shop[Shop]", "to": "Store[Name]"}, {"from": "[This year]", "to": "[Revenue]"}]}
```

- A column that groups the data (an axis, a legend) is replaced by a column. A value is replaced by a measure, an aggregation (`Sum(Sales[Amount])`), or a column alone: added up when it holds numbers, counted otherwise.
- `"to": null` takes a field out.
- The filters on a replaced field go, since they list the values of the old one; the answer counts them (`filters_removed`). A colour given to one value by its name stays without effect until you name one of yours.
- Without `fields`, the visual is pasted as it is and the answer's `missing` lists the fields your model lacks, with their type and a field of the same name if there is one.
- `visual.replace_fields {page, visual, fields}` does the same for a visual already on a page.

## By question

The first page of the report sorts the visuals by the question they answer, with a button to each page. The same list, with pictures:

| Question | Visuals |
|---|---|
| **Compare**: Which is larger, and by how much? | [Columns](#columns) · [Bars](#bars) · [Card](#card) · [Table](#table) · [Matrix](#matrix) · [BIcraft Spec](#spec) · [BIcraft Bullet](#bullet) · [BIcraft Box Plot](#boxplot) · [BIcraft Dumbbell](#dumbbell) · [BIcraft Marimekko](#marimekko) · [BIcraft Card](#cardplus) · [BIcraft Matrix](#matrixplus) |
| **Evolution**: How does it move over time? | [Columns](#columns) · [Lines](#lines) · [Areas](#areas) · [Columns and a line](#combo) · [Ribbon](#ribbon) · [KPI](#kpi) · [BIcraft Spec](#spec) · [BIcraft Dumbbell](#dumbbell) · [BIcraft Calendar Heatmap](#calendar) · [BIcraft Line / Area+](#lineplus) |
| **Share**: What is the whole made of? | [Areas](#areas) · [Pie and donut](#pie) · [Treemap](#treemap) · [BIcraft Venn](#venn) · [BIcraft Marimekko](#marimekko) |
| **Spread**: Where do the values fall? | [Scatter](#scatter) · [BIcraft Histogram](#histogram) · [BIcraft Box Plot](#boxplot) · [BIcraft Scatter+](#scatterplus) |
| **Flow**: From what to what, through which steps? | [Funnel](#funnel) · [Waterfall](#waterfall) · [BIcraft Org Chart](#orgchart) · [BIcraft Sankey](#sankey) · [BIcraft Waterfall+](#waterfallplus) |
| **Ranking**: Who is first, who moves up? | [Bars](#bars) · [Ribbon](#ribbon) · [Table](#table) · [BIcraft Card](#cardplus) |
| **Target**: Are we there? | [Columns and a line](#combo) · [Gauge](#gauge) · [KPI](#kpi) · [Card](#card) · [BIcraft Bullet](#bullet) · [BIcraft Gauge / KPI+](#gaugeplus) |
| **Place and choice**: Where, and for whom? | [Map](#map) · [Slicer](#slicer) · [BIcraft List Slicer](#listslicer) |

## Pages

<a id="columns"></a>

### Columns

For a few items, or one column per period.

![Columns: A few items, the highest first; Two years, month by month; What makes up each total; How the mix moves, whatever the total; One column to talk about, the others in grey; Above or below the average](images/templates/inspiration-2.png)

<a id="bars"></a>

### Bars

For names to read whole, or many items to rank.

![Bars: A ranking with its figures; The best of a long list; The year against its target; The parts of each shop; Shares side by side; Gains and losses around zero](images/templates/inspiration-3.png)

<a id="lines"></a>

### Lines

For what moves over time.

![Lines: One measure over two years; This year over the last one; A few series to compare; A point for each value, and its figure; Where it goes next; One small chart for each family](images/templates/inspiration-4.png)

<a id="areas"></a>

### Areas

For a volume over time, alone or in layers.

![Areas: The weight of one measure; The layers of a total; Shares that shift over time; The gap between two years; By steps, for a value that holds](images/templates/inspiration-5.png)

<a id="combo"></a>

### Columns and a line

For two measures on one time axis.

![Columns and a line: The year in columns, its target as a line; An amount and a rate, each on its scale; The parts of a total, and last year; The line first, the columns behind](images/templates/inspiration-6.png)

<a id="pie"></a>

### Pie and donut

For two to five parts of one whole.

![Pie and donut: Parts named beside the pie; A ring, for a lighter page; The amounts, more than the shares; One part against the rest](images/templates/inspiration-7.png)

<a id="treemap"></a>

### Treemap

For many parts of one whole.

![Treemap: Only the four biggest; Groups, and what is in them; Size for the sales, colour for the growth; A few parts, each with its amount](images/templates/inspiration-8.png)

<a id="funnel"></a>

### Funnel

For the steps where people drop out.

![Funnel: Each step with its count; What is left from the start; What each step keeps; The colour darkens as it narrows](images/templates/inspiration-9.png)

<a id="waterfall"></a>

### Waterfall

For what adds up to a change.

![Waterfall: From sales to the result; The gap to the target, shop by shop; What changed from one year to the next; The figures are enough, without a scale](images/templates/inspiration-10.png)

<a id="ribbon"></a>

### Ribbon

For ranks that change over time.

![Ribbon: Who overtakes whom, month by month; Fewer columns, easier to follow; With the figures of each part; Many items, from one year to the next](images/templates/inspiration-11.png)

<a id="scatter"></a>

### Scatter

For the link between two measures.

![Scatter: Does one follow the other?; Groups in colour; A third measure in the size; Four corners, around two marks](images/templates/inspiration-12.png)

<a id="gauge"></a>

### Gauge

For one figure and its target.

![Gauge: A rate against its target; How many out of the total; The scale you choose; The arc alone, for a small place](images/templates/inspiration-13.png)

<a id="kpi"></a>

### KPI

For a figure, its goal and its trend.

![KPI: The last month against its goal; The trend alone, without a goal; Shorter, in thousands; A goal missed shows in red](images/templates/inspiration-14.png)

<a id="card"></a>

### Card

For the figures to see first.

![Card: One figure, very large; The figures of the year together; A bar of colour on the side; Several figures for each item; The colour says good or bad](images/templates/inspiration-15.png)

<a id="table"></a>

### Table

For exact figures, line by line.

![Table: Exact figures and their total; A bar to compare, without its figure; A colour scale to find the extremes; A sign for good and bad; A small line in each row; Airy rows, easy to follow](images/templates/inspiration-16.png)

<a id="matrix"></a>

### Matrix

For figures by row and by column.

![Matrix: Two entries and both totals; Rows that open on their detail; Colours to read the season; The share of each family in its row](images/templates/inspiration-17.png)

<a id="map"></a>

### Map

For what depends on the place.

![Map: The size for the amount; The colour for the region; Where we are, all points alike; Size for the sales, colour for the growth](images/templates/inspiration-18.png)

<a id="slicer"></a>

### Slicer

For the reader to choose what to see.

![Slicer: A list where several can be picked; One line, for a page short of room; Buttons to press; A period between two dates; The lowest and highest price; A search in a long list](images/templates/inspiration-19.png)

<a id="spec"></a>

### BIcraft Spec

For a chart you compose mark by mark.

![BIcraft Spec: Bars, and a point for the target; An area to feel the volume; Two years on the same quarters; Bars, and a line over them; Large figures for a presentation](images/templates/inspiration-20.png)

<a id="histogram"></a>

### BIcraft Histogram

For how values are spread.

![BIcraft Histogram: Where most values fall; The shape, with a curve over it; How many are under a limit; Few classes, each with its count; Large and plain, for a presentation; Bare, for a printed page](images/templates/inspiration-21.png)

<a id="bullet"></a>

### BIcraft Bullet

For each item against its own target.

![BIcraft Bullet: Each shop and the mark to reach; With its figures at the end; Standing up, beside columns; A thin bar and a wide mark; Bands in a second colour; Large and plain, for a presentation](images/templates/inspiration-22.png)

<a id="boxplot"></a>

### BIcraft Box Plot

For the spread of each group.

![BIcraft Box Plot: The usual range, and what is apart; Long names, boxes lying down; The shape of each group; Lowest, middle and highest; Every value as a point; Without the values apart](images/templates/inspiration-23.png)

<a id="dumbbell"></a>

### BIcraft Dumbbell

For two moments, item by item.

![BIcraft Dumbbell: How far each one has moved; The gaps alone, without figures; The gap to the target; A slope for each shop; Large and plain, for a presentation](images/templates/inspiration-24.png)

<a id="orgchart"></a>

### BIcraft Org Chart

For who is under whom.

![BIcraft Org Chart: The teams and their people, from the top down; Long names, from left to right; The first level, to open as needed; Strong links, to follow a line of teams](images/templates/inspiration-25.png)

<a id="venn"></a>

### BIcraft Venn

For what groups have in common.

![BIcraft Venn: Who uses several channels; Two groups, circles at their size; The names in a legend; Circles with an outline, to print; Large and plain, for a presentation](images/templates/inspiration-26.png)

<a id="marimekko"></a>

### BIcraft Marimekko

For shares inside shares.

![BIcraft Marimekko: The width counts as much as the height; The widest first, with its scale; The colours alone, without figures; Many columns, one for each shop; Large and plain, for a presentation](images/templates/inspiration-27.png)

<a id="calendar"></a>

### BIcraft Calendar Heatmap

For the days and seasons of a year.

![BIcraft Calendar Heatmap: The strong days of each year; A stripe for each day; Your own two colours; Bare, for a printed page](images/templates/inspiration-28.png)

<a id="sankey"></a>

### BIcraft Sankey

For where things come from and go.

![BIcraft Sankey: The paths, from first to last step; Coloured by where they end; Quiet ribbons, strong steps; Wide steps with room between them; Large and plain, for a presentation](images/templates/inspiration-29.png)

<a id="scatterplus"></a>

### BIcraft Scatter+

For a cloud that explains itself.

![BIcraft Scatter+: Groups in colour; Four corners, each with its name; The trend, and the spread on each side; The names of the first ones; A third measure in the size; Many points: where they gather](images/templates/inspiration-30.png)

<a id="lineplus"></a>

### BIcraft Line / Area+

For a curve that tells its story.

![BIcraft Line / Area+: Each series with its last value; One series in colour, and a note; Layers that add up; Ahead or behind last year; Over a limit, in another colour; The highest and the lowest point](images/templates/inspiration-31.png)

<a id="waterfallplus"></a>

### BIcraft Waterfall+

For an account, from first line to result.

![BIcraft Waterfall+: An income statement to read line by line; Long names, steps lying down; With the share of each step; The gap to the target, shop by shop; Large and plain, for a presentation](images/templates/inspiration-32.png)

<a id="gaugeplus"></a>

### BIcraft Gauge / KPI+

For a figure, and whether it is good.

![BIcraft Gauge / KPI+: An arc with its bands; A bar, when the height is short; The figure and its trend; Is this month in the usual range?; A needle and its marks; One gauge for each region](images/templates/inspiration-33.png)

<a id="cardplus"></a>

### BIcraft Card

For the same figures, item by item.

![BIcraft Card: A card for each region; A band of colour on each card; The name above, and an outline; A ranking, with the places won; Large and plain, for a presentation](images/templates/inspiration-34.png)

<a id="listslicer"></a>

### BIcraft List Slicer

For a choice the reader sees whole.

![BIcraft List Slicer: A list with a box to tick all; A search for a long list; Buttons, two in a row; Buttons for the months; One choice at a time](images/templates/inspiration-35.png)

<a id="matrixplus"></a>

### BIcraft Matrix

For a table to look at, not only to read.

![BIcraft Matrix: Two entries and both totals; A bar beside each figure; A line for each row; One row in two shaded; Headers in colour, without lines; Airy rows, for a presentation](images/templates/inspiration-36.png)

## Change it

The report is written from one file, [`examples/inspiration.json`](../examples/inspiration.json), which says each page and each variant once, with its texts in both languages. After a change:

```sh
cargo xtask templates inspiration   # the report, in English and French
cargo xtask templates thumbs
cargo xtask templates gallery       # the pictures of this page
```

A page needs a name, a sentence that says when to use the visual, the questions it answers and four to six variants. Three tests keep it true (`crates/engine/tests/report/inspiration_tests.rs`): every variant draws and its settings change what is
drawn, in both languages; the contents lead to every page, and each of BIcraft's visuals has one; the first and the last variant of each page, taken into another report with that report's fields, draw there and are the same once saved and opened again.
