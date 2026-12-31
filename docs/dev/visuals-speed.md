# How fast the visuals draw

`cargo xtask visuals-speed` (G1361) draws every visual of BIcraft and the usual ones over one synthetic table, and tells the
time from the rows to the picture. The query is not in it. Every figure here is BIcraft's own.

```text
cargo xtask visuals-speed [--points 10,1000,10000,100000] [--only scatter,line] [--runs 5]
                          [--browser CHROMIUM] [--no-renderer] [--json FILE] [--against FILE] [--pictures DIR] [--snapshots DIR]
```

- **The renderer** draws the window, the browser app, the pictures and the exports. Each visual is 640 x 360, alone on its page; then ten
  share a page. `first` is the first drawing, `again` the same one, the others a drawing after a change; `hover` is one move of the pointer.
- **The packaged scripts** run with `--browser`, a Chromium, in a page that stands for the host. `load` reads the script; `first`
  and `filter` are the script's own time, and `…, shown` the time to the frame that shows it. `animated` is a filter with the entry
  animation, as a visual is by default; the other columns are without it. `same` is an update that changes nothing.
- `Given` is what the visual gets of the rows: the engine sums them by the fields bound, and one data view holds 30,000
  ([drawing-limits.md](../history/drawing-limits.md)). `Made` counts the marks, and the elements and attributes written.
- A figure over its aim is marked `over the aim`, one over its limit `OVER THE LIMIT` ([below](#limits)); an unmarked one is within its aim. A line counts them.
- `--json` saves a run, and `--against` compares with a saved one: it lists what is slower by more than a tenth (and a millisecond), the worst first. Compare two runs of
  one machine, one after the other, with nothing beside them.
- `--pictures` keeps each drawing, to compare two builds; `--snapshots` what was drawn.

The browser draws on the processor and without a limit of frames a second. The work it does on other threads, once a frame is made, is not counted.

## Limits

What a reader waits for, the query apart, for a visual of up to 10,000 points on a slow computer of 4 cores, in an optimized build; twice as much over 100,000. They hold in the
window, in the browser app and for the packaged visuals.

| What the reader does | Aim | Limit |
|---|---:|---:|
| Hover: the tooltip follows the pointer | 16 ms | 33 ms |
| Click, filter or setting: the visual drawn again | 50 ms | 100 ms |
| First drawing of a visual | 100 ms | 200 ms |
| A page of ten visuals, all shown | 200 ms | 500 ms |

- Over the aim: a gap. Over the limit: corrected before a release or, when the last version was as slow, the first thing to correct (P1).
- Slower than the last version by more than a tenth: corrected, or said to the maintainers.
- The figures of this page come from a cloud machine of 4 cores, not from the computer the limits are set for: they compare two builds, and say what to look at there.

What grows with the points stays in proportion: a mark drawn in many pieces keeps what its click selects once (`HitAction::Send` is shared by its regions, a set of rows is as long as the rows it names, the viewer is sent
it once), and a test counts it for every visual at 1,000 and 10,000 rows (`kept_once_tests.rs`), the packaged ones too.

## The packaged scripts, before and after (2026-12-31)

Medians of five runs, one build after the other on a quiet machine (Linux, 4 slow cores, no graphics card), Chromium headless. Milliseconds to the frame
that shows the change, before → after; "entering" is with the entry animation, the default. How an update keeps what stands is in
[community-visuals.md](community-visuals.md#updates-that-change-the-drawing).

10,000 rows:

| Visual | Given | First | Filter | Filter, entering | Selection | Size | Hover |
|---|---:|---:|---:|---:|---:|---:|---:|
| Spec | 1,000 | 53 → 49 | 10 → 6.9 | 49 → 15 | 6.0 → 4.4 | 20 → 9.7 | 40 → 1.8 |
| Histogram | 1,009 | 18 → 13 | 2.9 → 1.4 | 2.8 → 2.3 | 0.7 → 0.5 | 2.2 → 1.4 | 0.8 → 0.5 |
| Bullet | 10,000 | 69 → 46 | 22 → 13 | 30 → 20 | 1.9 → 1.7 | 30 → 17 | 1.4 → 0.9 |
| BoxPlot | 10,000 | 22 → 18 | 5.4 → 3.0 | 9.3 → 5.2 | 2.0 → 1.7 | 7.3 → 4.5 | 1.0 → 0.8 |
| Dumbbell | 10,000 | 82 → 49 | 31 → 17 | 55 → 26 | 1.7 → 1.7 | 52 → 24 | 1.3 → 1.3 |
| OrgChart | 10,000 | 39 → 39 | 9.6 → 7.3 | 15 → 11 | 1.4 → 1.1 | 9.4 → 7.7 | 0.9 → 0.5 |
| Venn | 10,000 | 25 → 23 | 5.2 → 3.2 | 6.8 → 5.7 | 0.9 → 0.6 | 5.4 → 4.0 | 0.8 → 0.5 |
| Marimekko | 10,000 | 31 → 27 | 5.8 → 5.0 | 9.0 → 7.6 | 1.3 → 1.1 | 7.2 → 5.6 | 0.7 → 0.6 |
| CalendarHeatmap | 10,000 | 73 → 58 | 30 → 15 | 110 → 15 | 8.0 → 4.7 | 43 → 20 | 1.9 → 2.0 |
| Sankey | 713 | 52 → 47 | 15 → 13 | 48 → 22 | 4.5 → 2.9 | 26 → 19 | 7.8 → 2.8 |
| ScatterPlus | 10,000 | 34 → 33 | 11 → 8.5 | 24 → 24 | 3.1 → 3.2 | 13 → 12 | 1.2 → 2.3 |
| LineAreaPlus | 10,000 | 76 → 52 | 22 → 14 | 36 → 18 | 3.3 → 4.3 | 36 → 17 | 0.9 → 0.6 |
| WaterfallPlus | 10,000 | 35 → 34 | 9.6 → 6.7 | 20 → 18 | 2.0 → 1.4 | 9.6 → 9.4 | 0.9 → 3.7 |
| GaugeKpi | 10,000 | 96 → 44 | 40 → 14 | 1,266 → 16 | 1.4 → 1.1 | 79 → 17 | 3.0 → 0.7 |
| Card | 10,000 | 15 → 15 | 2.8 → 2.6 | 4.4 → 4.2 | 0.9 → 1.0 | 2.8 → 2.4 | 0.7 → 0.8 |
| ListSlicer | 10,000 | 18 → 18 | 6.9 → 5.6 | 8.6 → 7.3 | 2.0 → 2.0 | 6.3 → 6.0 | 0.4 → 0.5 |
| Matrix | 10,000 | 33 → 30 | 8.0 → 7.8 | 15 → 15 | 4.6 → 4.9 | 13 → 13 | 0.7 → 0.8 |
| Map | 12 | 108 → 89 | 9.6 → 9.2 | 28 → 11 | 0.5 → 0.5 | 9.3 → 9.3 | 0.8 → 5.2 |
| Ring | 10,000 | 25 → 25 | 5.0 → 4.0 | 7.2 → 6.7 | 0.7 → 0.6 | 5.9 → 6.2 | 0.6 → 0.4 |
| ScatterPlus, every point | 10,000 | 160 → 127 | 114 → 98 | 2,394 → 51 | 71 → 32 | 142 → 54 | 143 → 13 |
| Dumbbell, as a slope | 10,000 | 34 → 21 | 12 → 8.6 | 32 → 9.8 | 4.7 → 2.7 | 12 → 5.6 | 11 → 2.7 |

100,000 rows, of which a data view holds 30,000:

| Visual | Given | First | Filter | Filter, entering | Selection | Size | Hover |
|---|---:|---:|---:|---:|---:|---:|---:|
| Spec | 1,000 | 47 → 42 | 11 → 7.6 | 46 → 15 | 5.4 → 3.6 | 14 → 8.8 | 35 → 1.6 |
| Histogram | 1,009 | 13 → 12 | 2.0 → 1.4 | 2.7 → 2.3 | 0.9 → 0.5 | 2.0 → 1.4 | 0.9 → 0.5 |
| Bullet | 30,000 | 120 → 87 | 44 → 33 | 76 → 50 | 2.5 → 2.7 | 74 → 46 | 1.1 → 1.1 |
| BoxPlot | 30,000 | 32 → 27 | 10 → 6.8 | 17 → 11 | 3.3 → 4.4 | 17 → 10 | 0.7 → 0.9 |
| Dumbbell | 30,000 | 176 → 100 | 72 → 37 | 136 → 64 | 2.6 → 2.6 | 138 → 60 | 1.3 → 1.4 |
| OrgChart | 30,000 | 52 → 50 | 14 → 14 | 20 → 16 | 2.2 → 2.1 | 15 → 14 | 0.6 → 0.5 |
| Venn | 30,000 | 39 → 39 | 7.7 → 7.5 | 11 → 12 | 1.2 → 1.2 | 12 → 9.7 | 0.5 → 0.6 |
| Marimekko | 30,000 | 53 → 50 | 8.6 → 10 | 16 → 15 | 2.0 → 2.1 | 13 → 13 | 0.5 → 0.5 |
| CalendarHeatmap | 30,000 | 111 → 85 | 44 → 28 | 115 → 41 | 7.4 → 5.0 | 72 → 42 | 1.3 → 1.8 |
| Sankey | 713 | 49 → 44 | 14 → 12 | 47 → 23 | 4.0 → 2.9 | 24 → 19 | 1.6 → 1.6 |
| ScatterPlus | 30,000 | 40 → 35 | 16 → 15 | 24 → 22 | 4.2 → 3.8 | 13 → 12 | 1.2 → 1.2 |
| LineAreaPlus | 30,000 | 215 → 112 | 97 → 41 | 158 → 69 | 5.0 → 5.5 | 146 → 55 | 0.8 → 0.6 |
| WaterfallPlus | 30,000 | 59 → 49 | 13 → 12 | 29 → 26 | 2.5 → 1.6 | 18 → 16 | 1.1 → 3.0 |
| GaugeKpi | 30,000 | 191 → 86 | 120 → 28 | 19,732 → 53 | 2.9 → 1.8 | 196 → 54 | 3.7 → 0.5 |
| Card | 30,000 | 18 → 18 | 3.3 → 2.8 | 5.1 → 5.5 | 1.5 → 1.5 | 3.7 → 3.3 | 0.7 → 0.6 |
| ListSlicer | 30,000 | 31 → 29 | 12 → 10 | 20 → 17 | 4.3 → 4.2 | 19 → 18 | 0.4 → 0.4 |
| Matrix | 30,000 | 64 → 61 | 23 → 22 | 37 → 40 | 12 → 12 | 37 → 36 | 0.8 → 0.6 |
| Map | 12 | 91 → 86 | 8.6 → 8.5 | 25 → 14 | 0.5 → 0.4 | 9.7 → 8.8 | 0.8 → 5.1 |
| Ring | 30,000 | 41 → 40 | 9.7 → 9.7 | 17 → 17 | 1.3 → 1.3 | 16 → 16 | 0.5 → 0.5 |
| ScatterPlus, every point | 30,000 | 164 → 131 | 136 → 99 | 8,976 → 91 | 76 → 31 | 128 → 60 | 141 → 12 |
| Dumbbell, as a slope | 30,000 | 53 → 22 | 17 → 13 | 36 → 10 | 4.8 → 3.2 | 18 → 6.6 | 1.8 → 1.5 |

Over 10 and 1,000 rows every figure is within its aim but the map's first drawing (101 ms for 100, where it reads its countries).

- **Against the [limits](#limits)**, on this cloud machine: none is over a limit; one visual is over its aims at 10,000 rows, a Scatter+ told to draw each point: 127 ms at first and 98 for a filter, which is 2 ms under the limit.
  Each point is an element the keyboard and a screen reader reach; by default it groups them past 2,000.
- A filter with the entry animation plays the animation again, 7 to 11 ms more for the visuals of less than some hundred marks: the script's own work is that of the column before.
- **The scripts** are half as long: 171 to 238 KB in place of 367 to 486, the map's 1.38 MB in place of 1.68. Read in 4 to 12 ms.
- **The pictures**: of 84 (each visual at each number of rows), 82 are the same to the pixel in Chromium, before and after, and each visual shows after all its updates what it showed at first.
  The two others are a gauge's trend of 10,000 points and of 30,000, one line now, and whole where it stopped at the 20,000th point.

## The renderer (2026-12-31)

Of the thirty-one visuals, their other ways and a page of ten, those over an aim, with what they took before this work where it was measured. Milliseconds; "again" stands for a click or a setting. The usual visuals are given
1,000 rows at most, and take 27 ms or less.

| Visual | Rows | First | Again | Filter | Against the limits |
|---|---:|---:|---:|---:|---|
| Scatter+, every point | 10,000 | 201 → 66 | 198 → 56 | 99 → 29 | over the aim (it was over the limit) |
| KPI | 10,000 | 265 → 52 | 51 | 77 | over the aim |
| Line / Area+, five series | 10,000 | 81 (could not be drawn) | 79 | 51 | over the aim |
| Line / Area+, five series | 100,000 | 100 (could not be drawn) | 101 | 120 | over the aim |
| Matrix, BIcraft's | 100,000 | 197 → 116 | 189 → 104, a setting 232 → 196 | 100 → 52 | over the aim, and near the limit for a setting (it was over) |
| Page of ten | 100,000 | 207 | 184 | not measured | within |

Ring, 10,000 and 100,000 rows: 15 → 7 and 189 → 23. Gauge / KPI+: 38 → 24 and 150 → 81. A page of ten over 10,000 rows: 143 at first, 125 after a click. The first figures of the Scatter+ and the matrix come from one run,
the second from another of the same day: the two builds in turns gave 184 → 72 and 169 → 151 for them.

- Before the correction of the same day a Line / Area+ of more than 3,000 points could not be drawn at all: it took the whole memory (G1361). Its 10,000 points are five lines that cross the
  plot from top to bottom at each point, the worst case; what takes the time is painting them.

- A KPI's and a gauge's trend past 3,500 points is drawn from the points that show ([drawing-limits.md](../history/drawing-limits.md)); the ring looked for each category in a list of all of them.
- 137 pages were drawn by both builds: 133 are the same to the bit, with their hits. The four others are those trends; a KPI's area differs by 14 levels of 255 at most.
- Later the same day, over 10,000 rows, medians of nine runs, the two builds in turns, twice: the Line / Area+ is drawn again in 74 to 76 ms where it took 88 to 104, the BIcraft Matrix in 52 to 56 where it took 73 to 75 (28 for a filter where it took 42).
  A line of more than 300 points that goes one way across is painted by strips 32 pixels wide (`crates/render/src/strips.rs`), each from the segments over it; the matrix no longer copies each of its rows.
  Of 76 pictures 71 are the same to the bit; in the five others, all with a long line, 4 to 11 pixels differ, by 22 levels of 255 at most.
- The dots of a Scatter+ past 3,500 are set down from a few painted ones ([drawing-limits.md](../history/drawing-limits.md)): a fifth of the pixels of 10,000 crowded points change, by 3 levels of 255 on average, 51 at most, at the edges of dots.
- A click draws the whole page again: ten visuals over 1,000 rows take 90 ms. Drawing only those that changed, or several at once, is left
  ([G1361](../gaps-open.md#g1361-how-fast-bicrafts-visuals-draw-2026-12-31)).
