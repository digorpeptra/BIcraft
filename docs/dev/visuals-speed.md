# How fast the visuals draw

`cargo xtask visuals-speed` (G1361) draws every visual of BIcraft and the usual ones over one synthetic table, and tells the
time from the rows to the picture. The query is not in it. Every figure here is BIcraft's own.

```text
cargo xtask visuals-speed [--points 10,1000,10000,100000] [--only scatter,line] [--runs 5]
                          [--browser CHROMIUM] [--no-renderer] [--json FILE] [--pictures DIR] [--snapshots DIR]
```

- **The renderer** draws the window, the browser app, the pictures and the exports. Each visual is 640 x 360, alone on its page; then ten
  share a page. `first` is the first drawing, `again` the same one, the others a drawing after a change; `hover` is one move of the pointer.
- **The packaged scripts** run with `--browser`, a Chromium, in a page that stands for the host. `load` reads the script; `first`
  and `filter` are the script's own time, and `…, shown` the time to the frame that shows it. `animated` is a filter with the entry
  animation, as a visual is by default; the other columns are without it. `same` is an update that changes nothing.
- `Given` is what the visual gets of the rows: the engine sums them by the fields bound, and one data view holds 30,000
  ([drawing-limits.md](drawing-limits.md)). `Made` counts the marks, and the elements and attributes written.
- `--pictures` keeps each drawing, to compare two builds; `--snapshots` what was drawn.

The browser draws on the processor and without a limit of frames a second. The work it does on other threads, once a frame is made, is not counted.

## The packaged scripts, before and after (2026-12-31)

Medians of five runs, one build after the other on a quiet machine (Linux, 4 slow cores, no graphics card), Chromium headless. Milliseconds to the frame
that shows the change, before → after; "entering" is with the entry animation, the default. How an update keeps what stands is in
[community-visuals.md](community-visuals.md#updates-that-change-the-drawing).

10,000 rows:

| Visual | Given | First | Filter | Filter, entering | Selection | Size | Hover |
|---|---:|---:|---:|---:|---:|---:|---:|
| Spec | 1,000 | 51 → 50 | 9.8 → 9.0 | 49 → 6.3 | 5.8 → 3.1 | 16 → 7.7 | 35 → 1.5 |
| Histogram | 1,009 | 12 → 16 | 2.0 → 1.3 | 2.8 → 2.2 | 0.6 → 0.4 | 1.9 → 1.4 | 0.8 → 0.4 |
| Bullet | 10,000 | 57 → 44 | 17 → 12 | 30 → 19 | 1.6 → 1.5 | 28 → 17 | 1.0 → 0.8 |
| BoxPlot | 10,000 | 20 → 16 | 5.0 → 3.0 | 8.9 → 4.9 | 1.9 → 1.5 | 7.1 → 3.9 | 0.9 → 0.7 |
| Dumbbell | 10,000 | 77 → 49 | 35 → 15 | 54 → 26 | 1.7 → 1.7 | 49 → 23 | 1.5 → 1.3 |
| OrgChart | 10,000 | 40 → 38 | 9.7 → 8.1 | 13 → 11 | 1.2 → 1.0 | 9.2 → 7.4 | 0.7 → 0.5 |
| Dumbbell, as a slope | 10,000 | 22 → 20 | 12 → 8.3 | 31 → 9.6 | 4.4 → 2.2 | 12 → 4.8 | 2.0 → 3.3 |
| Venn | 10,000 | 30 → 36 | 4.8 → 4.3 | 6.8 → 5.8 | 0.7 → 0.6 | 6.2 → 5.3 | 0.6 → 0.5 |
| Marimekko | 10,000 | 29 → 26 | 5.9 → 3.9 | 8.7 → 7.4 | 1.2 → 1.1 | 6.6 → 5.1 | 0.6 → 0.5 |
| CalendarHeatmap | 10,000 | 70 → 52 | 28 → 15 | 88 → 15 | 6.8 → 4.5 | 41 → 16 | 1.9 → 2.1 |
| Sankey | 713 | 45 → 43 | 20 → 13 | 46 → 14 | 3.6 → 2.1 | 26 → 17 | 3.0 → 3.3 |
| ScatterPlus | 10,000 | 35 → 34 | 11 → 8.7 | 22 → 11 | 3.2 → 2.1 | 12 → 10 | 1.1 → 3.0 |
| ScatterPlus, every point | 10,000 | 156 → 126 | 77 → 57 | 6,395 → 54 | 64 → 26 | 147 → 58 | 153 → 12 |
| LineAreaPlus | 10,000 | 88 → 62 | 26 → 13 | 35 → 20 | 4.4 → 3.9 | 34 → 17 | 0.9 → 0.6 |
| WaterfallPlus | 10,000 | 36 → 33 | 9.6 → 6.6 | 21 → 20 | 1.8 → 1.1 | 10 → 7.6 | 0.9 → 4.0 |
| GaugeKpi | 10,000 | 97 → 41 | 38 → 9.9 | 1,433 → 16 | 1.6 → 0.9 | 89 → 17 | 2.9 → 0.7 |
| Card | 10,000 | 16 → 15 | 2.6 → 1.8 | 4.6 → 3.9 | 1.0 → 0.9 | 2.6 → 2.1 | 0.6 → 0.6 |
| ListSlicer | 10,000 | 17 → 17 | 6.9 → 3.5 | 7.9 → 6.8 | 1.7 → 1.6 | 6.3 → 5.4 | 0.4 → 0.3 |
| Matrix | 10,000 | 31 → 33 | 8.3 → 7.0 | 15 → 13 | 4.3 → 4.6 | 13 → 12 | 0.5 → 0.6 |
| Map | 12 | 82 → 109 | 8.9 → 9.1 | 25 → 7.9 | 0.4 → 0.6 | 9.5 → 8.9 | 0.8 → 5.3 |
| Ring | 10,000 | 24 → 24 | 4.4 → 4.4 | 6.7 → 7.0 | 0.7 → 0.6 | 6.1 → 5.5 | 0.7 → 0.4 |

100,000 rows, of which a data view holds 30,000:

| Visual | Given | First | Filter | Filter, entering | Selection | Size | Hover |
|---|---:|---:|---:|---:|---:|---:|---:|
| Venn | 30,000 | 44 → 41 | 10 → 9.6 | 16 → 14 | 1.4 → 1.9 | 13 → 12 | 0.5 → 0.7 |
| Marimekko | 30,000 | 43 → 43 | 8.6 → 8.6 | 17 → 17 | 1.9 → 2.1 | 13 → 13 | 0.4 → 0.6 |
| CalendarHeatmap | 30,000 | 106 → 73 | 51 → 20 | 124 → 26 | 7.0 → 5.4 | 82 → 31 | 1.3 → 2.1 |
| Sankey | 713 | 48 → 48 | 16 → 17 | 44 → 16 | 3.5 → 2.4 | 23 → 16 | 8.3 → 3.5 |
| ScatterPlus | 30,000 | 34 → 37 | 13 → 11 | 25 → 10 | 3.9 → 3.6 | 12 → 12 | 1.1 → 1.1 |
| ScatterPlus, every point | 30,000 | 162 → 135 | 138 → 102 | 7,869 → 102 | 64 → 29 | 153 → 65 | 138 → 12 |
| LineAreaPlus | 30,000 | 229 → 128 | 109 → 43 | 155 → 59 | 6.2 → 4.9 | 152 → 54 | 0.8 → 1.7 |
| WaterfallPlus | 30,000 | 47 → 47 | 16 → 12 | 28 → 25 | 2.4 → 2.1 | 16 → 18 | 0.8 → 2.3 |
| GaugeKpi | 30,000 | 196 → 87 | 110 → 26 | 23,146 → 51 | 2.7 → 2.6 | 229 → 50 | 6.1 → 1.0 |
| Card | 30,000 | 20 → 21 | 3.2 → 3.5 | 5.1 → 6.8 | 1.6 → 2.5 | 4.1 → 5.0 | 1.0 → 1.0 |
| ListSlicer | 30,000 | 36 → 37 | 17 → 12 | 20 → 19 | 4.0 → 4.8 | 20 → 16 | 0.5 → 0.7 |
| Matrix | 30,000 | 57 → 70 | 22 → 23 | 41 → 44 | 12 → 12 | 36 → 36 | 0.7 → 0.7 |
| Map | 12 | 88 → 87 | 8.5 → 8.5 | 25 → 8.0 | 0.5 → 0.5 | 9.3 → 9.0 | 0.8 → 5.2 |
| Ring | 30,000 | 40 → 39 | 9.2 → 10 | 17 → 17 | 1.3 → 1.2 | 16 → 15 | 0.6 → 0.5 |
| Spec | 1,000 | 55 → 40 | 11 → 7.3 | 47 → 6.0 | 5.5 → 3.2 | 16 → 7.0 | 34 → 1.5 |
| Histogram | 1,009 | 12 → 12 | 2.0 → 1.2 | 2.7 → 2.5 | 0.5 → 0.5 | 2.0 → 1.4 | 0.5 → 0.5 |
| Bullet | 30,000 | 113 → 84 | 44 → 33 | 75 → 51 | 2.4 → 2.7 | 73 → 51 | 0.9 → 0.9 |
| BoxPlot | 30,000 | 32 → 24 | 10 → 6.5 | 17 → 9.2 | 3.5 → 2.7 | 17 → 8.5 | 0.9 → 0.8 |
| Dumbbell | 30,000 | 174 → 97 | 70 → 37 | 136 → 67 | 2.4 → 2.4 | 137 → 62 | 1.3 → 1.3 |
| OrgChart | 30,000 | 52 → 48 | 18 → 13 | 18 → 15 | 2.1 → 2.1 | 14 → 14 | 0.5 → 0.6 |
| Dumbbell, as a slope | 30,000 | 25 → 20 | 13 → 10 | 35 → 10 | 6.6 → 3.3 | 16 → 6.6 | 8.2 → 1.6 |

Over 10 and 1,000 rows no change took more than 20 ms, and a first drawing 60 at most, but for the map.

- **The aims**: a first drawing under 100 ms, a filter under 50, a hover under 16. Over 10,000 rows every visual meets them but two. The first drawing of the map reads its countries: 82 to 109 ms from one run to the next, before and after. A Scatter+ told to draw each of its
  10,000 points takes 126 ms, and 57 for a filter: each is an element the keyboard and a screen reader reach. By default it groups them past 2,000.
  Over 30,000 rows the Line / Area+ takes 128 ms at first, and every row is read twice: the drawing is laid out again a line lower when it says what it leaves out.
- **The scripts** are half as long: 171 to 238 KB in place of 367 to 486, the map's 1.38 MB in place of 1.68. Read in 4 to 12 ms.
- **The pictures**: of 84 (each visual at each number of rows), 82 are the same to the pixel in Chromium, before and after, and each visual shows after all its updates what it showed at first.
  The two others are a gauge's trend of 10,000 points and of 30,000, one line now, and whole where it stopped at the 20,000th point.

## The renderer (2026-12-31)

Most visuals were drawn in under 40 ms whatever the rows. The slowest, medians of three runs of three drawings, the two builds in turns, milliseconds:

| Visual | 10,000 rows | 100,000 rows (30,000 given) |
|---|---:|---:|
| KPI | 265 → 56 | 670 → 94 |
| Ring | 15 → 6 | 189 → 28 |
| Gauge / KPI+ | 38 → 24 | 150 → 97 |
| Matrix, BIcraft's | 50 → 51 | 176 → 175 |
| Line / Area+, five series | 93 → 94 | not measured |
| Org chart | 15 | 55 → 55 |
| Scatter+ | 34 | 52 → 50 |

- Before the correction of the same day a Line / Area+ of more than 3,000 points could not be drawn at all: it took the whole memory (G1361). Its 10,000 points are five lines that cross the
  plot from top to bottom at each point, the worst case; what takes the time is painting them.

- A KPI's and a gauge's trend past 3,500 points is drawn from the points that show ([drawing-limits.md](drawing-limits.md)); the ring looked for each category in a list of all of them.
- 137 pages were drawn by both builds: 133 are the same to the bit, with their hits. The four others are those trends; a KPI's area differs by 14 levels of 255 at most.
- Later the same day, over 10,000 rows, medians of nine runs, the two builds in turns, twice: the Line / Area+ is drawn again in 74 to 76 ms where it took 88 to 104, the BIcraft Matrix in 52 to 56 where it took 73 to 75 (28 for a filter where it took 42).
  A line of more than 300 points that goes one way across is painted by strips 32 pixels wide (`crates/render/src/strips.rs`), each from the segments over it; the matrix no longer copies each of its rows.
  Of 76 pictures 71 are the same to the bit; in the five others, all with a long line, 4 to 11 pixels differ, by 22 levels of 255 at most.
- A click draws the whole page again: ten visuals over 1,000 rows take 90 ms. Drawing only those that changed, or several at once, is left
  ([G1361](../gaps-open.md#g1361-how-fast-bicrafts-visuals-draw-2026-12-31)).
