# Inspiration: every visual in its variants

A report to take ideas from. It has one page for each visual, BIcraft's own and Power BI's, and one for each ready [visual identity](formats/visual-identity.md):
43 pages and 161 variants, side by side. Each has a title that tells what its data shows, and under it, small, when to use it. The data are six small
invented worlds: a bike shop, a football league, a concert hall, a hospital, an island's power and a city's bicycles; in English or in French. When one suits you, copy it into your report and choose your own fields.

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

The first page of the report has a panel for each question, with a real drawing and a button to each page, once, under the first question it answers. Here a visual is under every
question it answers:

![The contents: eight panels, each with a drawing in a style of its own and the names of its pages](images/templates/inspiration-1.png)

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

![Columns: Lyon sells 30% more than Porto; Bikes outsell clothing two to one; Spring is the bikes' season; Turin and Graz lose ground; Every month beats the year before](images/templates/inspiration-2.png)

<a id="bars"></a>

### Bars

For names to read whole, or many items to rank.

![Bars: Foundry, champions by one point; Six shops ahead, Graz and Turin behind; The East falls short; Helmets in the East](images/templates/inspiration-3.png)

<a id="lines"></a>

### Lines

For what moves over time.

![Lines: Two rush hours in the week, one long afternoon at the weekend; Solar power peaks in July; A third less waiting than last winter; Bikes rise in spring, the rest hardly moves](images/templates/inspiration-4.png)

<a id="areas"></a>

### Areas

For a volume over time, alone or in layers.

![Areas: Six times more sun in July than in January; Gas only fills the winter; More rides than last year, all year; Wind in winter, sun in summer](images/templates/inspiration-5.png)

<a id="combo"></a>

### Columns and a line

For two measures on one time axis.

![Columns and a line: The warmer the month, the more the bicycles go out; Opera: the dearest seat, a full house; As much power, a third less gas; Sales follow the plan](images/templates/inspiration-6.png)

<a id="pie"></a>

### Pie and donut

For two to five parts of one whole.

![Pie and donut: Bikes: nearly half the sales; Wind gives a third of the island's power; One patient in six cannot wait; The South sells 4.7 of the 11.8 million](images/templates/inspiration-7.png)

<a id="treemap"></a>

### Treemap

For many parts of one whole.

![Treemap: Symphony and opera earn over half; Bilbao and Porto grow the fastest; Wind and sun: six tenths of the power](images/templates/inspiration-8.png)

<a id="funnel"></a>

### Funnel

For the steps where people drop out.

![Funnel: One visitor in seven buys a ticket; Most give up when choosing a seat; Of a hundred visitors, fourteen stay](images/templates/inspiration-9.png)

<a id="waterfall"></a>

### Waterfall

For what adds up to a change.

![Waterfall: Of 5,820 earned, 502 stay; Graz and Turin take back what Porto and Bilbao win; Sun and wind take the place of gas](images/templates/inspiration-10.png)

<a id="ribbon"></a>

### Ribbon

For ranks that change over time.

![Ribbon: The sun is last in winter, first in summer; The South leads in every quarter; Clothing and helmets trade places](images/templates/inspiration-11.png)

<a id="scatter"></a>

### Scatter

For the link between two measures.

![Scatter: Foundry score the most, Harbour concede the least; What sells most earns the best margin; Bikes sell few, at a thin margin](images/templates/inspiration-12.png)

<a id="gauge"></a>

### Gauge

For one figure and its target.

![Gauge: The hall is 89% full: one point to go; 409 parcels of 528 come on time; Four fifths of the power is clean](images/templates/inspiration-13.png)

<a id="kpi"></a>

### KPI

For a figure, its goal and its trend.

![KPI: December ends 2.5% above its goal; December, low sun; On time: six points short; A margin of 361K €](images/templates/inspiration-14.png)

<a id="card"></a>

### Card

For the figures to see first.

![Card: A year of 11.82 million; A season in three figures; Turin misses its target; The year ends above its target; Vital cases wait four minutes](images/templates/inspiration-15.png)

<a id="table"></a>

### Table

For exact figures, line by line.

![Table: Foundry take the title on the last day; Bilbao up, Graz down; The East is late; Opera fills the three best evenings](images/templates/inspiration-16.png)

<a id="matrix"></a>

### Matrix

For figures by row and by column.

![Matrix: Monday, ten in the morning: the emergency room is at its fullest; Bikes grow in every region; The South: more than half in bikes](images/templates/inspiration-17.png)

<a id="map"></a>

### Map

For what depends on the place.

![Map: The Atlantic shops grow the fastest; Four regions; From Porto to Riga](images/templates/inspiration-18.png)

<a id="slicer"></a>

### Slicer

For the reader to choose what to see.

![Slicer: What do you want to hear?; Which evening?; In which part of the year?; Between which dates?; In which town?](images/templates/inspiration-19.png)

<a id="spec"></a>

### BIcraft Spec

For a chart you compose mark by mark.

![BIcraft Spec: Three regions pass their target; Jazz fills the hall: 1,784 seats of 1,800; More bicycles than last year, every month; Summer needs less power](images/templates/inspiration-20.png)

<a id="histogram"></a>

### BIcraft Histogram

For how values are spread.

![BIcraft Histogram: The usual parcel takes two to three days; More than half within four days; An average day: 7,000 rides; Most see a doctor within the hour; Nearly all parcels within a week](images/templates/inspiration-21.png)

<a id="bullet"></a>

### BIcraft Bullet

For each item against its own target.

![BIcraft Bullet: Six shops of eight reach their mark; The South goes furthest; The East stops short](images/templates/inspiration-22.png)

<a id="boxplot"></a>

### BIcraft Box Plot

For the spread of each group.

![BIcraft Box Plot: Four minutes for a vital case, an hour and three quarters for a sprain; Riga waits the longest for its parcels; The West is served first](images/templates/inspiration-23.png)

<a id="dumbbell"></a>

### BIcraft Dumbbell

For two moments, item by item.

![BIcraft Dumbbell: Foundry win the second half of the season; The sun overtakes gas; The West grows, the East shrinks](images/templates/inspiration-24.png)

<a id="orgchart"></a>

### BIcraft Org Chart

For who is under whom.

![BIcraft Org Chart: 430 people care for the city, a third of them in surgery; Every ward at a glance; Four departments](images/templates/inspiration-25.png)

<a id="venn"></a>

### BIcraft Venn

For what groups have in common.

![BIcraft Venn: One customer in eight shops everywhere; 78 buy online and in the shop; Eleven only know the app](images/templates/inspiration-26.png)

<a id="marimekko"></a>

### BIcraft Marimekko

For shares inside shares.

![BIcraft Marimekko: Bikes rule the South, helmets the East; Lyon, Porto, then four more; Winter burns the gas](images/templates/inspiration-27.png)

<a id="calendar"></a>

### BIcraft Calendar Heatmap

For the days and seasons of a year.

![BIcraft Calendar Heatmap: 21 June, the night of music: 21,900 bicycles out; July keeps the heat; Winter empties the streets](images/templates/inspiration-28.png)

<a id="sankey"></a>

### BIcraft Sankey

For where things come from and go.

![BIcraft Sankey: A third of the island's power lights its homes; Most visits pass by an item; Most leave without buying](images/templates/inspiration-29.png)

<a id="scatterplus"></a>

### BIcraft Scatter+

For a cloud that explains itself.

![BIcraft Scatter+: Rain keeps a third of the riders at home; Bilbao: quick to deliver, quick to grow; Two products in five to keep; No best seller has a thin margin](images/templates/inspiration-30.png)

<a id="lineplus"></a>

### BIcraft Line / Area+

For a curve that tells its story.

![BIcraft Line / Area+: Foundry pass Harbour on the last day; Ahead of last year, all along; Winter overfills the wards; Four sources, one island](images/templates/inspiration-31.png)

<a id="waterfallplus"></a>

### BIcraft Waterfall+

For an account, from first line to result.

![BIcraft Waterfall+: From 5,820 of sales to 502 of profit; Purchases weigh most; Two shops take back 457K €](images/templates/inspiration-32.png)

<a id="gaugeplus"></a>

### BIcraft Gauge / KPI+

For a figure, and whether it is good.

![BIcraft Gauge / KPI+: One point short of a full season; December ends above its target; One parcel in four comes late; A December like the others](images/templates/inspiration-33.png)

<a id="cardplus"></a>

### BIcraft Card

For the same figures, item by item.

![BIcraft Card: Foundry climb five places to the title; Jazz and opera play to full houses; The more urgent, the shorter the wait](images/templates/inspiration-34.png)

<a id="listslicer"></a>

### BIcraft List Slicer

For a choice the reader sees whole.

![BIcraft List Slicer: Which evening?; Which months?; How urgent?](images/templates/inspiration-35.png)

<a id="matrixplus"></a>

### BIcraft Matrix

For a table to look at, not only to read.

![BIcraft Matrix: Symphony earns a third of the takings; Four sources, four seasons; Bikes pass five million](images/templates/inspiration-36.png)

<a id="mapplus"></a>

### BIcraft Map

For places, and what moves between them.

![BIcraft Map: Half of the parts come from the Far East; France orders the most; Eight shops, eight weights; Sydney, the far end](images/templates/inspiration-37.png)

<a id="ringplus"></a>

### BIcraft Ring

For the parts of a whole, with its total.

![BIcraft Ring: A third of the island's power is wind; South and West: seven tenths; Four shops make 63% of the sales](images/templates/inspiration-38.png)

<a id="style-press"></a>

### Press

Hatching, thin rules, one red: a page of a newspaper.

![Press: The island turns green; Wind first, then the sun; Winter asks the most; Solar, month after month; Frost is rare](images/templates/inspiration-39.png)

<a id="style-poster"></a>

### Poster

Slanted columns and figures to read from afar.

![Poster: The season; Symphony takes the lead; Jazz nearly sells out; From January to December; Most evenings under 45 €](images/templates/inspiration-40.png)

<a id="style-soft"></a>

### Soft

Rounded columns, pale gradients, cards that float.

![Soft: The emergency room; How urgent they are; Monday is the busiest day; The wait gets shorter; Most are seen within the hour](images/templates/inspiration-41.png)

<a id="style-comic"></a>

### Comic

Dots, thick outlines and hard shadows: each box a panel.

![Comic: Foundry!; Who scores the goals; Champions by one point; Point after point; One goal, or none](images/templates/inspiration-42.png)

<a id="style-night"></a>

### Night

Light on dark, for a screen on the wall.

![Night: A year of rides; Summer takes the lead; The wheels turn from May; Two years, two summers; Rides in a day](images/templates/inspiration-43.png)

<a id="style-plain"></a>

### Plain

Greys, and one colour for what counts.

![Plain: The year; Bikes: nearly half; Lyon sells 30% more than Porto; Sales end the year higher; Most parcels in four days](images/templates/inspiration-44.png)

## Change it

The report is written from one file, [`examples/inspiration.json`](../examples/inspiration.json), which says each page and each variant once, with its texts in both languages. After a change:

```sh
cargo xtask templates inspiration   # the report, in English and French
cargo xtask templates thumbs
cargo xtask templates gallery       # the pictures of this page
cargo xtask templates visuals       # those of visuals.md
```

A page needs a name, a sentence that says when to use the visual, the questions it answers and three to five variants of clearly different characters. It is a composition:

- `cells` gives the place of each variant, `[x, y, width, height]` on a grid of twelve by twelve: one large, the others around it, no empty half. `width` makes a page narrower than 1280, so that a visual whose words have a fixed size shows them larger.
- `side` puts the page's name in a column on the left, on `lines` lines, instead of over the variants; `head` is its size.
- `look` names what the page and each variant stand on, from the list `looks`: a ground, inks, a title's font and size, corners. One page has one look, unless showing several is its subject (Histogram, Spec). `with` changes one of its colours or sizes.
- `identity`, in a look, is the [visual identity](formats/visual-identity.md) its BIcraft visuals are drawn in: a ready one (`press`, `poster`, `soft`, `comic`, `night`) or one of the list `identities`, whose settings are those of an identity's file.
  `settings` changes some of them for one variant, for instance `{"accent": {"on": "none"}}`. Each is an ordinary setting: a variant copied into another report keeps it, and the Format pane shows it.
- A variant's `title` is what its data shows, a conclusion; `sub`, the small line under it, says when to use the visual. `so` is the title as a condition of the model
  (`CALCULATE([This year], Shop[Shop] = "Lyon") > …`): a test holds it true, so a change of the data cannot leave a wrong title. `phone_title` is a shorter one for a phone.
- `pictures` says which variants are together on the cover of [visuals.md](visuals.md), and a page's `file`, `strip` and `abreast` the name of its pictures there, the height of its strip, and how many of its other faces stand in a row.
- A variant's `title` is what its data shows, a conclusion; `sub`, the small line under it, says when to use the visual. `so` is the title as a condition of the model
  (`CALCULATE([This year], Shop[Shop] = "Lyon") > …`): a test holds it true, so a change of the data cannot leave a wrong title. `phone_title` is a shorter one for a phone.
- `pictures` says which variants are together on the cover of [visuals.md](visuals.md), and a page's `file`, `tall` and `strip` the name and heights of its pictures there.
- `dress` gives Power BI's own visuals what their look asks of them, and the sizes they take on a phone. `$ink` in a command or in a setting is the look's `ink`.
- Power BI's own visuals have no patterns, outlines nor bar ends: their pages take the colours, the fonts and the ground of the look, and Columns, Bars, Areas and Pie and donut begin with the same chart by BIcraft, in the whole identity.
- The fonts are lists that end with one Linux has: Georgia, Trebuchet MS, Arial Black, Consolas, Courier New, Rockwell. The pictures of this page are drawn with the fonts of a Linux machine, so Georgia is Liberation Serif there.

Tests keep it true. `crates/engine/tests/report/inspiration_tests.rs`: every variant draws and its settings change what is
drawn, in both languages; the contents lead to every page, and each of BIcraft's visuals and of the ready identities has one; the first and the last variant of each page, taken into another report with that report's fields, draw there and are the same once saved and opened again.
Each title that has a condition is true, and no text is under 11 px on a page 1280 wide.
`templates_checks_tests.rs`: every text is whole and has 4.5:1 of contrast on its ground. `xtask/src/inspiration.rs`: the variants of a page stay in it and never meet.
