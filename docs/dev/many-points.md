# Charts of many points

How a scatter chart, Power BI's or BIcraft Scatter+, shows more points than an eye can tell apart. The engine chooses, over **every row** of the result (`crates/engine/src/preview_scatter.rs`), and
says so in `data.scatter`. The renderer draws what it is told (`crates/render/src/crowd.rs`, `heat.rs`, `dots.rs`). Without `data.scatter`, every point is drawn.

| `mode` | When | What is drawn |
|---|---|---|
| none | up to 10,000 points (`crowd::MANY`) | each point |
| `sample` | Power BI's chart, more points than it shows (`general.dataVolume`, the chart's or else its theme's), up to 10,000 | that many of them; a map does the same past 3,500 (`preview_places.rs`: by the names of places it looks each of them up), and so do small multiples, which share 10,000 points, each panel keeping its own |
| `heat` | more than 10,000 | a heat map |
| `points` | more than 10,000, and they were asked for one by one | up to 100,000, a sample past that, with a warning |

- **The heat map** is made of hexagons over the points' own extent: the same cells whatever room the plot gets. Its colour goes by the root of the count. With a legend, a cell takes the colour of the value most of its points have.
- **Points far from the others stay points**: two at most in a cell, and none in the six around it. They are the first `far` rows of `data.rows`. The cells and they add up to every point.
- **A sample** keeps a point of each part of the plot and those at the ends of the axes. The same rows give the same points.
- **What is said of the points comes from them all**, never from those drawn: axes, averages, medians, trend lines, shares of quadrants and zones, histograms.
- **"Show value as" and visual calculations** are worked out first, over every row; the points are then chosen at the values shown. The frames of a play axis are points of one plot.
- **A click on a cell** names the cell; the engine finds its rows and selects them. When the data changed since the drawing (`seal`), the click is refused.
- **A highlight** counts the points it keeps in each cell (`lit`); a cell without one is dimmed.
- **The choice of the reader** is `view.interact` `scatter_drawing`, kept until the report is closed. The author's is `density.mode` in Scatter+, and `visual.format {drawing}` for Power BI's chart: an annotation that Power BI does not read.
- In Power BI, Scatter+ makes its own cells, from the 30,000 rows it is given at most.

## Figures of every row

A histogram, a box plot, a Marimekko and a Line / Area+ of more than 30,000 rows are drawn from every one of them too. The engine reads the whole result
(`crates/engine/src/preview_of_all.rs`), keeps the rows that the marks stand for in `data.rows`, and says of them all in `data.whole` (`crates/render/src/whole.rs`, which the layouts read):

| Visual | `data.whole` |
|---|---|
| Histogram | the bins and what each counts, its least and greatest value, the values by two thousand for the curve |
| Box plot | each category's statistics, its outliers (500 listed, all counted) and some of its values for the shapes; not past 2,000 categories |
| Marimekko, Line / Area+ | for each cell the sum of the rows it stands for, those of Other among them, and how many categories, series, points and values below zero have no mark |

A click on a bin names its two values, and the engine selects every row between them. A selection in another visual lights the part of each mark, read from every row it keeps. A result past what the evaluator holds
keeps its first 30,000 rows and says so, as does a visual in Power BI, which gives it no more.

## Drawing thousands of points in time

- A disc is painted once for each eighth of a pixel it may stand at, then laid down (`dots.rs`). The first 500 of a picture are painted as any shape, so that a small chart stays the same to the bit.
- A point that others hide wholly is not painted (`dots::covered`). The pointer is on the last point of each square of 3 pixels, unless a larger one lies under it (`crowd::on_top`).
- Not in a file that records its shapes, nor in high contrast.

The measures are in [How fast the visuals draw](visuals-speed.md).
Tests: `scatter_many_tests.rs`, `every_row_tests.rs` (engine), `crowd_tests.rs`, `whole_tests.rs` and those of `dots.rs` (renderer).
