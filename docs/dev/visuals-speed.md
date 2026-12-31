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
