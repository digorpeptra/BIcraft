# Inspiration: every visual in its variants

A report to take ideas from. It has one page for each visual, BIcraft's own and Power BI's, and one for each ready [visual identity](formats/visual-identity.md):
43 pages and 163 variants, side by side, each with a title that says when to use it. All of them show the same small synthetic model, in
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
| **Share**: What is the whole made of? | [Areas](#areas) · [Pie and donut](#pie) · [Treemap](#treemap) · [BIcraft Venn](#venn) · [BIcraft Marimekko](#marimekko) · [BIcraft Ring](#ringplus) |
| **Spread**: Where do the values fall? | [Scatter](#scatter) · [BIcraft Histogram](#histogram) · [BIcraft Box Plot](#boxplot) · [BIcraft Scatter+](#scatterplus) |
| **Flow**: From what to what, through which steps? | [Funnel](#funnel) · [Waterfall](#waterfall) · [BIcraft Org Chart](#orgchart) · [BIcraft Sankey](#sankey) · [BIcraft Waterfall+](#waterfallplus) · [BIcraft Map](#mapplus) |
| **Ranking**: Who is first, who moves up? | [Bars](#bars) · [Ribbon](#ribbon) · [Table](#table) · [BIcraft Card](#cardplus) |
| **Target**: Are we there? | [Columns and a line](#combo) · [Gauge](#gauge) · [KPI](#kpi) · [Card](#card) · [BIcraft Bullet](#bullet) · [BIcraft Gauge / KPI+](#gaugeplus) |
| **Place and choice**: Where, and for whom? | [Map](#map) · [Slicer](#slicer) · [BIcraft List Slicer](#listslicer) · [BIcraft Map](#mapplus) |
| **Style**: Which look for the whole report? | [Press](#style-press) · [Poster](#style-poster) · [Soft](#style-soft) · [Comic](#style-comic) · [Night](#style-night) · [Plain](#style-plain) |

## Pages

<a id="columns"></a>

### Columns

For a few items, or one column per period.

![Columns: One column in colour, the others hatched; A few items, the highest first; What makes up each total; One to talk about, the others in grey; Two years, month by month](images/templates/inspiration-2.png)

<a id="bars"></a>

### Bars

For names to read whole, or many items to rank.

![Bars: A ranking, the first in full colour; Gains and losses around zero; The year against its target; Shares side by side](images/templates/inspiration-3.png)

<a id="lines"></a>

### Lines

For what moves over time.

![Lines: This year over the last one; The curve, nothing else; A point for each value, and its figure; A few series to compare](images/templates/inspiration-4.png)

<a id="areas"></a>

### Areas

For a volume over time, alone or in layers.

![Areas: A total drawn in ink; The layers of a total; The gap between two years; Shares that shift over time; The weight of one measure](images/templates/inspiration-5.png)

<a id="combo"></a>

### Columns and a line

For two measures on one time axis.

![Columns and a line: The year in columns, its target as a line; The line first, the columns behind; An amount and a rate, each on its scale; The parts of a total, and last year](images/templates/inspiration-6.png)

<a id="pie"></a>

### Pie and donut

For two to five parts of one whole.

![Pie and donut: One part stands out; One part against the rest; The whole, cut in four; A thin ring, the amounts beside it](images/templates/inspiration-7.png)

<a id="treemap"></a>

### Treemap

For many parts of one whole.

![Treemap: Size for the sales, colour for the growth; Only the four biggest; A few parts, each with its amount](images/templates/inspiration-8.png)

<a id="funnel"></a>

### Funnel

For the steps where people drop out.

![Funnel: Each step with its count; What is left from the start; The colour deepens as it narrows](images/templates/inspiration-9.png)

<a id="waterfall"></a>

### Waterfall

For what adds up to a change.

![Waterfall: From sales to the result; The gap to the target, shop by shop; What changed from one year to the next](images/templates/inspiration-10.png)

<a id="ribbon"></a>

### Ribbon

For ranks that change over time.

![Ribbon: Who overtakes whom, quarter by quarter; With the figures of each part; From one year to the next](images/templates/inspiration-11.png)

<a id="scatter"></a>

### Scatter

For the link between two measures.

![Scatter: Four corners, around two marks; Does one follow the other?; Groups in colour](images/templates/inspiration-12.png)

<a id="gauge"></a>

### Gauge

For one figure and its target.

![Gauge: A rate against its target; How many out of the total; The arc alone, for a small place](images/templates/inspiration-13.png)

<a id="kpi"></a>

### KPI

For a figure, its goal and its trend.

![KPI: The last month against its goal; The trend alone, without a goal; A goal missed says so; A small one, for the corner of a page](images/templates/inspiration-14.png)

<a id="card"></a>

### Card

For the figures to see first.

![Card: One figure, seen from across the room; The figures of the year together; Turin: below the target, the figure turns red; Two figures to hold side by side; Several figures for each item](images/templates/inspiration-15.png)

<a id="table"></a>

### Table

For exact figures, line by line.

![Table: Exact figures, and a small line in each row; Dark, airy rows, for a screen; Colours for the extremes; A sign for good and bad](images/templates/inspiration-16.png)

<a id="matrix"></a>

### Matrix

For figures by row and by column.

![Matrix: Colours to read the season; Growth, by region and by family; The share of each family in its row](images/templates/inspiration-17.png)

<a id="map"></a>

### Map

For what depends on the place.

![Map: Size for the sales, colour for the growth; The colour for the region; Where we are, all points alike](images/templates/inspiration-18.png)

<a id="slicer"></a>

### Slicer

For the reader to choose what to see.

![Slicer: Large tiles, one touch; Pick several at once; Plain buttons, all in sight; A period between two dates; Closed, one line](images/templates/inspiration-19.png)

<a id="spec"></a>

### BIcraft Spec

For a chart you compose mark by mark.

![BIcraft Spec: Bars, and a point for the target; Slanted, and read from afar; An area, and a line over it; Two years on the same quarters](images/templates/inspiration-20.png)

<a id="histogram"></a>

### BIcraft Histogram

For how values are spread.

![BIcraft Histogram: Each class counted, the fullest in red; Few classes, tall and wide; The shape, with a curve over it; Soft steps, one to notice; How many are under a limit](images/templates/inspiration-21.png)

<a id="bullet"></a>

### BIcraft Bullet

For each item against its own target.

![BIcraft Bullet: Each shop and the mark to reach; Standing up, beside columns; A thin bar and a wide mark](images/templates/inspiration-22.png)

<a id="boxplot"></a>

### BIcraft Box Plot

For the spread of each group.

![BIcraft Box Plot: Every value as a point; The usual range, and what is apart; The shape of each group, lying down](images/templates/inspiration-23.png)

<a id="dumbbell"></a>

### BIcraft Dumbbell

For two moments, item by item.

![BIcraft Dumbbell: How far each one has moved; A slope for each region; The gaps alone, without figures](images/templates/inspiration-24.png)

<a id="orgchart"></a>

### BIcraft Org Chart

For who is under whom.

![BIcraft Org Chart: The teams, from the top down; Long names, from left to right; The first level, to open as needed](images/templates/inspiration-25.png)

<a id="venn"></a>

### BIcraft Venn

For what groups have in common.

![BIcraft Venn: Who uses several channels; Two groups, circles at their size; Circles with an outline, to print](images/templates/inspiration-26.png)

<a id="marimekko"></a>

### BIcraft Marimekko

For shares inside shares.

![BIcraft Marimekko: The width counts as much as the height; The colours alone, without figures; Many columns, one for each shop](images/templates/inspiration-27.png)

<a id="calendar"></a>

### BIcraft Calendar Heatmap

For the days and seasons of a year.

![BIcraft Calendar Heatmap: The strong days of each year; Your own two colours; A stripe for each day](images/templates/inspiration-28.png)

<a id="sankey"></a>

### BIcraft Sankey

For where things come from and go.

![BIcraft Sankey: Wide steps with room between them; Quiet ribbons, strong steps; Coloured by where they end](images/templates/inspiration-29.png)

<a id="scatterplus"></a>

### BIcraft Scatter+

For a cloud that explains itself.

![BIcraft Scatter+: Four corners, each with its name; A third measure in the size; The trend, the spread on the sides; Zones from bad to good, cut by thresholds](images/templates/inspiration-30.png)

<a id="lineplus"></a>

### BIcraft Line / Area+

For a curve that tells its story.

![BIcraft Line / Area+: Each series with its last value; Ahead or behind last year; Over a limit, in another colour; Layers that add up](images/templates/inspiration-31.png)

<a id="waterfallplus"></a>

### BIcraft Waterfall+

For an account, from first line to result.

![BIcraft Waterfall+: Long names, steps lying down; An income statement, line by line; The gap to the target, shop by shop](images/templates/inspiration-32.png)

<a id="gaugeplus"></a>

### BIcraft Gauge / KPI+

For a figure, and whether it is good.

![BIcraft Gauge / KPI+: A needle and its bands; The figure and its trend; A bar, when the height is short; Is this month in the usual range?](images/templates/inspiration-33.png)

<a id="cardplus"></a>

### BIcraft Card

For the same figures, item by item.

![BIcraft Card: A ranking, and the places won; A band of colour on each card; The name above, and an outline](images/templates/inspiration-34.png)

<a id="listslicer"></a>

### BIcraft List Slicer

For a choice the reader sees whole.

![BIcraft List Slicer: Buttons for the months; A search for a long list; Buttons in a column; One choice at a time](images/templates/inspiration-35.png)

<a id="matrixplus"></a>

### BIcraft Matrix

For a table to look at, not only to read.

![BIcraft Matrix: A bar beside each figure; A line for each row; Headers in colour, without lines](images/templates/inspiration-36.png)

<a id="mapplus"></a>

### BIcraft Map

For places, and what moves between them.

![BIcraft Map: Flows: where the parts come from; Areas: orders by country; Bubbles: the weight of each shop; A globe, for far places](images/templates/inspiration-37.png)

<a id="ringplus"></a>

### BIcraft Ring

For the parts of a whole, with its total.

![BIcraft Ring: The total inside, the shares around; A pie, its figures in the parts; The four largest, the others together](images/templates/inspiration-38.png)

<a id="style-press"></a>

### Press

Hatching, thin rules, one red: a page of a newspaper.

![Press: Sales of the year; Where they come from; By shop; Since January 2025; Days to deliver](images/templates/inspiration-39.png)

<a id="style-poster"></a>

### Poster

Slanted columns and figures to read from afar.

![Poster: Sales of the year; Where they come from; By family; Since January 2025; Days to deliver](images/templates/inspiration-40.png)

<a id="style-soft"></a>

### Soft

Rounded columns, pale gradients, cards that float.

![Soft: Sales of the year; Where they come from; By shop; Since January 2025; Days to deliver](images/templates/inspiration-41.png)

<a id="style-comic"></a>

### Comic

Dots, thick outlines and hard shadows: each box a panel.

![Comic: Sales of the year; Where they come from; By shop; Since January 2025; Days to deliver](images/templates/inspiration-42.png)

<a id="style-night"></a>

### Night

Light on dark, for a screen on the wall.

![Night: Sales of the year; Where they come from; By shop; Since January 2025; Days to deliver](images/templates/inspiration-43.png)

<a id="style-plain"></a>

### Plain

Greys, and one colour for what counts.

![Plain: Sales of the year; Where they come from; By shop; Since January 2025; Days to deliver](images/templates/inspiration-44.png)

## Change it

The report is written from one file, [`examples/inspiration.json`](../examples/inspiration.json), which says each page and each variant once, with its texts in both languages. After a change:

```sh
cargo xtask templates inspiration   # the report, in English and French
cargo xtask templates thumbs
cargo xtask templates gallery       # the pictures of this page
```

A page needs a name, a sentence that says when to use the visual, the questions it answers and three to five variants of clearly different characters. It is a composition:

- `cells` gives the place of each variant, `[x, y, width, height]` on a grid of twelve by twelve: one large, the others around it, no empty half. `width` makes a page narrower than 1280, so that a visual whose words have a fixed size shows them larger.
- `side` puts the page's name in a column on the left, on `lines` lines, instead of over the variants; `head` is its size.
- `look` names what the page and each variant stand on, from the list `looks`: a ground, inks, a title's font and size, corners. One page has one look, unless showing several is its subject (Histogram, Spec). `with` changes one of its colours or sizes.
- `identity`, in a look, is the [visual identity](formats/visual-identity.md) its BIcraft visuals are drawn in: a ready one (`press`, `poster`, `soft`, `comic`, `night`) or one of the list `identities`, whose settings are those of an identity's file.
  `settings` changes some of them for one variant, for instance `{"accent": {"on": "none"}}`. Each is an ordinary setting: a variant copied into another report keeps it, and the Format pane shows it.
- `dress` gives Power BI's own visuals what their look asks of them, and the sizes they take on a phone. `$ink` in a command or in a setting is the look's `ink`.
- Power BI's own visuals have no patterns, outlines nor bar ends: their pages take the colours, the fonts and the ground of the look, and Columns, Bars, Areas and Pie and donut begin with the same chart by BIcraft, in the whole identity.
- The fonts are lists that end with one Linux has: Georgia, Trebuchet MS, Arial Black, Consolas, Courier New, Rockwell. The pictures of this page are drawn with the fonts of a Linux machine, so Georgia is Liberation Serif there.

Tests keep it true. `crates/engine/tests/report/inspiration_tests.rs`: every variant draws and its settings change what is
drawn, in both languages; the contents lead to every page, and each of BIcraft's visuals and of the ready identities has one; the first and the last variant of each page, taken into another report with that report's fields, draw there and are the same once saved and opened again.
`templates_checks_tests.rs`: every text is whole and has 4.5:1 of contrast on its ground. `xtask/src/inspiration.rs`: the variants of a page stay in it and never meet.
