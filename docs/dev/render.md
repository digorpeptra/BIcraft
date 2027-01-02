# Drawing a page

`crates/render` (`bicraft-render`, layer L4) draws a report page. It takes JSON and gives a PNG, a PDF or raw pixels, in pure Rust, on every system. The window, the browser app,
`report.render`, `report.export_pdf` and printing all use it, so they show the same picture.

It draws; it does not compute. Values, filters, totals and titles come from the engine ([engine.md](engine.md)). The app shows the picture and sends back what the reader clicks
([interface.md](interface.md)). For the commands, see [pictures and PDF files](../images-and-pdf.md) and [mcp.md](mcp.md).

BIcraft aims at the look of Power BI Desktop. That look is known from the outside only: what Desktop drew on reports we made. Where a rule was not seen there, it is BIcraft's own choice, and
the comment beside the code says so.

- [From the snapshot to the picture](#from-the-snapshot-to-the-picture): the pipeline, the states, the numbers, the hit map
- [Themes and colours](#themes-and-colours), [Text and fonts](#text-and-fonts), [Titles, subtitles and dividers](#titles-subtitles-and-dividers)
- [Charts with axes](#charts-with-axes), [The other visuals](#the-other-visuals)
- [Small places and what is left out](#small-places-and-what-is-left-out), [Many rows](#many-rows), [Pictures and PDF files](#pictures-and-pdf-files)
- [Comparing with Power BI Desktop](#comparing-with-power-bi-desktop), [Changing how something is drawn](#changing-how-something-is-drawn)

## From the snapshot to the picture

```text
engine    Session::snapshot_with, snapshot_assets   layout, theme, evaluated values, selections, texts, images
          export_windows, or the app's reads        the rows past those the snapshot holds
render    render_page / render_pdf (lib.rs)         data::Ctx (theme, culture, fonts), data::dataset (rows of a visual)
          draw_page -> draw_visual -> draw_body     charts, parts, tables, slicers, maps, bodies, …
          canvas::Canvas                            rectangles, paths, text runs, images on a tiny-skia pixmap
          PNG, raw pixels, or pdf::Writer
```

The one input is the snapshot, the same JSON the live viewer reads ([its fields](../history/view-snapshot.md)), plus the image bytes (`Assets`), the fonts (`FontBook`) and `RenderOptions`.
The crate reads no file but fonts and knows nothing of a session.

`draw_page` paints the wallpaper, the page's colour and its image, then the visuals from back to front (`z`, then file order; the top 500). Hidden visuals, and those in a hidden group, are
not drawn. `draw_visual` draws one container on a layer of its own: shadow, background, border, title, then the body inside the padding, clipped. `render_kind` maps a visual type to its
drawing; a type it does not know is a labelled box, never a guess.

**What a change must respect.**

- **Never crash.** A drawing runs under `catch_unwind`, but that is a net, not a licence. Every number of the snapshot is clamped, the picture is capped (`RenderOptions::max_pixels`: the
  scale is lowered and the answer gives the one used).
- **Images are hostile.** `imgs.rs` sniffs them by content and caps their pixels (`MAX_IMAGE_PIXELS`), an SVG's nesting (`MAX_SVG_NESTED`) and its work. An SVG never reads a file, a web
  address or another image: its resolvers give nothing.
- **The same input gives the same bytes.** Nothing depends on the order of a hash map, the clock or the machine, given the same fonts and the same `as_of` (`renders_are_deterministic`).
- **What the reader did is an option, not a state.** Scroll positions, windows of rows, the pointer, high contrast and today's date are fields of `RenderOptions`. A file is drawn without the
  pointer and without today's line, and scrolled only where the export asks for it.

Tests: `crates/render/src/tests.rs` (every family, hostile snapshots), `crates/render/tests/golden.rs`, `crates/render/tests/fuzz_smoke.rs`.

### What the answer says of each visual

`VisualNote` tells what was drawn: `status`, and why in `note` (English).

| `status` | Meaning |
|---|---|
| `drawn` | drawn from evaluated values, or a text box, shape, image or button. An empty chart is still `drawn`: see the next section |
| `preview` | the values are there, but a format or a bound value could not be evaluated |
| `estimate` | key influencers drawn from BIcraft's own estimate |
| `pending`, `no_data` | its data is not read yet; the report has none yet |
| `error` | it has no values, or its query fails as a whole: a crossed circle and the reason |
| `placeholder` | a labelled box: a type not drawn, a custom visual, a map without a place found |
| `blank` | a data visual without any field |
| `skipped` | outside the page, or too large |

An export begins its answer with `visuals_not_shown` and `visuals_filters_ignored` when there are some, and names a few in `warnings` (`crates/engine/src/preview_no_values.rs`).

### Data states

A separate field, `data`, says what the evaluated rows hold. `bicraft_render::data_state` (`crates/render/src/state.rs`) reads it from the values, never from the drawn text, so it does not
depend on the language.

| `data` | Meaning |
|---|---|
| `ok` | rows, and at least one value that is not blank (or no value column at all) |
| `no_rows` | no row, in a visual that groups by a column |
| `blank_values` | every value is blank, or no row in a visual of measures alone |
| `partial_blank` | some values are blank: for information |
| `not_bound` | the visual has no field |
| `not_evaluated` | it has fields and the engine gave no data |

The counts `rows`, `value_cells` and `blank_cells` go with it. `visuals_without_data` counts the page's `no_rows`, `blank_values` and `not_evaluated`. `fail_on_empty` turns them into an
error; `bicraft-cli render --fail-on-empty` still writes the pictures, then exits 1.

### A visual without its data

**No value is ever made up.** A visual whose data is not `ok` keeps its title and says why in its place, in the reader's language (`crates/render/src/without.rs`). The engine gives the
reason as a code (`data.cause`: memory, time, roles, a missing field, the source…). An error of DAX keeps its own words. A field that a role hides reads as a field that cannot be found.

### A visual with nothing to draw

A visual that has its data and nothing to show says so in its middle, never an empty frame (`crates/render/src/nothing.rs`): no value, nothing above zero for a share of a whole, no item, not
the fields it needs, no room. A card, a gauge and a KPI write "(Blank)". A table and a matrix keep their headers, and a map its world. BIcraft's own visuals use the same words (`cuts.rs`).

### Numbers and dates

`fmt.rs` writes them: the field's format string, Power BI's display units (K, M, bn, T) and the culture's separators, months and clock from `bicraft-locale`. A value is rounded once, half
away from zero, on the shortest decimal that reads back as the same number.

Three settings, three jobs. `format_culture` writes numbers and dates; without it the model's culture does, so a file looks the same on every machine. `culture` picks the translated names of
fields. `ui_language` picks the generated words (automatic titles, "Total").

### Dynamic format strings

A measure's dynamic format is evaluated for each value: `data.formats`, read by `Dataset::cf` and `Series::cf`. Marks, labels, totals and tooltips use it. An axis has one format for all its
ticks: the visual's own when the formats write the same text around the digits, else plain numbers. A format set on the visual, or a percentage, wins. A format that fails is said in the
note, and the static one is used.

### Values of a wider group than the rows

A chart's rows are its smallest groups. **A visual asks for a total, it does not add up its rows**: adding is wrong for an average, a distinct count or a ratio. The engine answers in
`data.subtotals`, read by `Dataset::wider`, for the line of a combo with a legend, the columns of a waterfall with a breakdown, and the number in a donut.

These alone are added up, as Desktop does: the last column of a waterfall without a breakdown, the shares of a pie, a donut or a 100 % chart, the height and total label of a stack, ribbons,
funnels, treemap groups. A new sum needs the same proof, written beside it.

### Category order

Without a sort of its own, a chart lists its categories in their own order, not by value: `sorts_by_value` in `crates/engine/src/preview.rs`. A treemap lays its tiles by size but colours
them in category order, and so does a pie. Texts are ordered by the model's language ([text-order.md](text-order.md)), and ties follow the other fields. Blanks come first when ascending.

### Clicks and tooltips

With `RenderOptions::hits` the page also returns its hit map (`hits.rs`): shapes in report pixels, each with the `view.interact` action it sends and its tooltip rows. The rules stay in the
engine; a hit only says what was clicked. `hover.rs` answers what the pointer reads, which is more generous than a click: the nearest category of a line, a small mark a few pixels away
([tooltips](../formats/tooltips.md#near-a-point)).

A field of the Tooltips well is named by its aggregation. The lowest and the highest of a text column are its **first** and **last** (`UiLanguage::aggregation`,
`a_text_columns_min_and_max_are_its_first_and_last`).

### Highlights and selections

In the visual where the reader selected, what is left out fades (`hits::DIM`). In the others the whole mark fades and its highlighted part is drawn solid. Three cases differ:

- **Pie**: the highlighted share is that share of the slice's **area**, from the centre. The label gives the highlighted value and its share of the whole pie, in the unit of the largest
  slice (`fmt_label_in`).
- **Ribbon chart**: the full ribbons go; ribbons join only the highlighted parts of two neighbouring columns.
- **Line of a combo**: only the highlighted values are drawn, on their own secondary axis, passing over the categories without one.

`highlighted_ribbons_combo_lines_and_pie_labels_draw_as_desktop` holds them.

## Themes and colours

`theme::resolve` (`crates/engine/src/theme.rs`) lays the base theme, then the custom one, over built-in defaults. `data::Ctx` holds the result for the renderer. **A colour, a size or a face
comes from `Ctx` or from the visual's format, never from a literal** that a theme could not change; the constants that remain are looks measured on Desktop.

There are three looks, and most geometry depends on which one is on:

| Look | When | In the code |
|---|---|---|
| Classic | no theme, or a custom theme without a base theme | `Ctx::classic` |
| Modern | any other base theme | neither flag |
| Fluent 2 | the base theme is named `Fluent2-…`, as in a new report | `Ctx::fluent2` |

A rule measured in one look stays in that look: test `charts::fluent2_bars`, do not spread it to the others.

### The Fluent 2 look

`crates/engine/src/theme_fluent2.rs` holds what Desktop drew for that base theme, written as a theme document: the page's grey, white rounded containers with their padding, title and label
sizes, the `good` and `bad` colours, smooth thick lines, the wide category gap, legends under the plot. It is laid **under** the report's theme files, so a file always wins, and every other
part of the program reads it as an ordinary theme.

What a theme cannot say is in the renderer: bar widths, gaps, the table's button band, radio buttons, card tiles. Those constants are named `FLUENT2_…` or stand behind `fluent2_bars`.
Desktop's titles use a web font that is not ours to ship; BIcraft draws Segoe UI.

### Theme colour classes

A text or a grid takes its colour from the first of these that sets it:

1. the visual's own formatting;
2. the theme's `visualStyles` for that visual;
3. the theme's colour class that Microsoft Learn ties to the element (`foreground`, `foregroundNeutralSecondary`, `backgroundLight`…) or its text class;
4. the look's own colour.

Step 3 counts only what a theme **file** sets. The engine passes the classes as `theme.color_classes`; `Ctx::classes` and `Ctx::classic_ink` apply them. An unset tertiary class falls back to
the secondary one, which is BIcraft's choice. Without this order a dark theme keeps the dark texts of the look under it.

A text never looks at the page behind it. A visual without a background on a dark page keeps its dark title; `report.contrast` names such texts. In the same way a label inside a bar takes
the theme's background colour whatever the bar's fill (`axes::inside_color`), and `report.validate` warns when it cannot be read (`crates/engine/src/label_contrast.rs`).

### High contrast

`RenderOptions::high_contrast` maps every painted colour: light neutrals to black, dark ones to white, a hue to the bright colour of its band (`canvas::HIGH_CONTRAST_COLORS`, each 7:1 or
more on black). The page's wallpaper, colour and pictures are left out: it is black under every visual. An image that is a visual keeps its pixels. Text takes black or white by what lies under it, so it reads pixels: such a page is always painted, even for a PDF.

Colour alone never tells two series apart there. `inks.rs` gives each data colour, in the order of the legend, a hatching, a dash or a shape, and the legend shows the same one
([the table](../formats/visual-look.md#high-contrast)). A new chart must name its colours in that order (`tell_apart`), or its series look alike. Nothing changes outside high contrast.

Tests: `inks_tests.rs`, `high_contrast_reaches_the_pdf`.

## Text and fonts

`fonts.rs` finds, shapes and measures text. **Measuring, wrapping, cutting and drawing use the same shaped widths** (`bundled_faces_kern_and_draw_what_they_measure`): never estimate a width
from a character count.

### Fonts

A run takes the families the report asks for, then Segoe UI, the bundled Selawik (same widths as Segoe UI), other sans faces, the faces of symbols and other scripts, and last the bundled
Noto subsets (`FALLBACK_FAMILIES`). Font files come from the system's folders, from `--font-dir` and from `BICRAFT_FONT_DIRS`. The app's pages use the bundled faces only, so the window and
the browser agree.

- A missing Office font is replaced by a face of the **same widths** (`METRIC_TWINS`): an installed one first (Liberation, Caladea, Gelasio), then a bundled subset: Carlito for Calibri, Arimo for
  Arial, Tinos for Times New Roman, Cousine for Courier New, Caladea for Cambria, Gelasio for Georgia. Selawik is Segoe UI's, so the generic families that end a list do not pass before it.
- Power BI's `DIN` is not a system font: Segoe UI stands in, narrowed by `DIN_STAND_IN`. The subsets are made by `cargo xtask font-subset`, which keeps their kerning; sources and licences are in the `SOURCE.txt` of `crates/render/fonts` and its folders. The browser app holds neither
  the stand-ins nor the Thai faces: its server gives each when a text needs it (`bicraft_parts`, `/api/font/`). **Emoji** (`emoji.rs`) come from the first face that has them in colours (`COLR`: Segoe UI Emoji where it is, the bundled Noto Color Emoji
  else), each painted once at its size and laid on the page; a character that is text unless told otherwise (`⚠`) is one with the selector after it (`⚠️`). A PDF holds each as a picture, its text over it, unseen.

### Characters no face has

A character that no face has is **never dropped**: it is drawn as a box and listed in `missing_glyphs`. Chinese, Japanese and Korean are not bundled; Thai is (`BUNDLED_SCRIPTS`, whole files: its marks
need their layout tables). `tests/glyph_coverage.rs` checks the characters of our fixtures against the bundled faces.
In the app, `fallback.rs` looks for a face the first time a text needs one. Drawing never waits: the character is a box until a thread, or the server for a browser, answers, and the page is
then drawn again. One Chinese character is written differently in Chinese, Japanese and Korean, so the model's culture and the app's language choose. Fonts are hostile input: each is read whole once before use, and their number and bytes are bounded (`MAX_ASKED`, `MAX_BYTES`, `fonts::MAX_FONT_FILE`). Bold text asks apart (`Ask::bold`): the bold face of the family draws it, the
regular one until it comes or where there is none. A picture and a PDF take the computer's fonts at once, in the order of the model's culture (`FontBook::set_language`).

### Shaping, hinting and ink

harfrust shapes each run (kerning, ligatures, marks). Widths are not hinted, so layout, wrapping and the hit map do not change with the scale. Upright raster text of `HINT_PPEM` pixels is hinted vertically only, which keeps small text sharp. Rotated text, large text and the PDF use plain outlines. Coverage is lifted by a contrast curve (`TEXT_BOOST_DARK`, `TEXT_BOOST_LIGHT`)
set on the ink of Desktop's tables. A glyph whose hinting fails falls back to its plain outline.

### Subpixel text

`RenderOptions::lcd_text` triples the horizontal resolution of upright text over opaque pixels, for a page shown at its own size on an ordinary screen (the app does it below
`LCD_TEXT_BELOW`). **It is off everywhere else**: files, reference pictures and PDF keep grey text. Layers must then be made with `Canvas::layer`, which keeps a copy of what lies under them;
without it the fringes are wrong.

### Text written from right to left

`bidi.rs` puts a line in the order it is drawn, by the Unicode algorithm. Text is measured, wrapped and cut **as it is read**, and ordered last. A line cut from a paragraph keeps the
paragraph's direction (`line_of`), and the sign of a number stays at its left. In a visual that reads from left to right, every text is laid out from the left whatever its first
letter, as Power BI Desktop does (`in_unturned`, [reading direction](../formats/reading-direction.md#texts-of-several-scripts)). In one laid out from the right ([right-to-left.md](right-to-left.md)),
a paragraph's direction comes from its first letter. What is left: [G254](../gaps-open.md#g254-text-written-from-right-to-left-is-not-reordered-2026-12-22).

## Titles, subtitles and dividers

`draw_visual` in `lib.rs` draws the header.

- An automatic title over an empty subtitle splits, on a chart or a visual of ours: "Total" above "by Region". One without a "by" part has no subtitle.
- **The subtitle and the divider belong to the title.** With the title off, none of them is drawn, whatever the theme shows.
- Under Fluent 2 the divider crosses the whole visual inside its border, in `FLUENT2_DIVIDER`.
- A Fluent 2 table or matrix writes its title on the line of its buttons, and the grid does not move, unless a subtitle or a divider is drawn.
- A Fluent 2 KPI has its own title line, by the title's size (`FLUENT2_KPI_TITLE_LINES`); every other visual keeps the usual one. Where "Text wrap" (`titleWrap`) is on, a title or a subtitle goes on over at most four lines and half of the visual.

## Charts with axes

`charts.rs` draws bars, lines, areas, combos, waterfalls and scatters; `axes.rs` lays out their scales, bands and labels. The order is fixed: legend, value labels, category labels, then the
plot in what is left.

### The value axis

`axes::scale` makes the data's range round and picks the ticks, by d3's published rules, with fewer intervals on a short axis (under 150 and under 300 px high). So an axis may end between
two ticks. Bars start at zero; lines do not have to. An axis with a set start ends at the data's highest value, not at a round one. Beyond 2,000 an automatic axis writes thousands
(`axis_unit`; [seen here](../formats/chart-labels.md#value-axes-write-thousands-past-2000-2026-12-08)). The range covers every category read, not only those in view, so it does not move as
one scrolls. Under Fluent 2 a hidden value axis has no gridlines, unless the visual itself turns them on (a theme cannot).

Axis labels, legends and data labels keep one size whatever the theme's label class says (`Ctx::chart_px`), unless the visual sets its own; the exceptions are in
[chart labels](../formats/chart-labels.md#a-custom-theme-without-a-base-theme-sets-the-axis-label-sizes-2026-12-10).

### The secondary value axis

The lines of a combo have their own axis at the right, unless their range overlaps the columns' by a tenth or the axis is turned off (`merge_axes`): one axis then covers both.
`axes::secondary` does not look at the columns. It is a fit to the ticks Desktop drew, in two bands of height: under 150 px, and up to 300 px. A taller plot, a set start or end, and a log
axis take the value axis' rule. The recorded axes are in `crates/engine/tests/desktop/combo_secondary_g196.json`, held by `combo_secondary_axes_tick_as_desktop_drew_them`.

### Bar width and category gap

`axes::Bands` places the categories. `Bands::laid` leaves 0.4 of a category at each end; the gap between two categories is the axis' `innerPadding` (20 %, 50 % under Fluent 2). Under Fluent
2 a category's bars are `(1 − gap) × plot / (n + 0.8)` wide and clustered series are parted by `CLUSTER_GAP`; in the other looks they touch. Stacked segments are parted by `STACK_GAP` under
Fluent 2 only.

A column chart with both axes hidden has no outer room (`Bands::edge`) and a plot of its own height (`BARE_TOP`, `BARE_BOTTOM`), so a tiny chart still shows its columns.

### Categories past the plot's width

A category is never narrower than its least width (`MIN_CATEGORY`, 20 px, or the axis' own). Past that the chart scrolls: columns, bars, and lines over text alike. Under Fluent 2 it shows
`⌊plot / 20 − 0.6⌋` categories whatever the gap. A panel of small multiples does not scroll: it draws every category, however thin (`charts::min_band`).

`overflow_g165_tests.rs` holds the count. Desktop stops at the first 1,000 categories; BIcraft reads on, so every one can be reached.

### Category labels

`axes::cat_labels` tries, in this order: flat, on several lines (each label breaks only where it does not fit), turned by 35°, turned by 90° when a category is too narrow. A turned label is
cut to a quarter of the chart's height (`MAX_MARGIN`). The plot moves right so that the first turned label stays inside (`first_label_reach`). On a phone, one name may stand for two or three
before any is turned.

### The plot's margins under Fluent 2

Beside the plot stand the widest value label, rounded up to a whole pixel, and 10 px; 2 px stay free at the right (`axes::value_room`, `right_room`, `bare_room`). The live viewer's page has
the same rule: change both.

### Data labels

`axes::draw_labels` writes them in the order of the series, none over another: a label whose place is taken goes to its other place, or is left out. Automatic labels stand outside the end of
a clustered bar, unless it has no room there, and in the middle of a stacked segment tall enough for the text. They use the axis' unit. Where a label may stand, and when it is left out, was
measured case by case: [data labels of bar and column charts](../formats/chart-labels.md). Read that page before touching a label rule.

### Lines and areas

`lineChartType` gives straight, smooth or stepped lines (`axes::smooth_controls` is the curve Desktop draws: it never passes a peak). An area follows its line's shape. A series' own markers
count only beside another line. Fluent 2 lines are smooth and 3 px wide at every zoom, in areas and combos too, and a lone area is filled at 40 %, as a stacked one.

### Continuous date and number axes

`timeaxis.rs`. One date or number column on the axis is a scale, not a list, unless the axis is set `Categorical`. It falls back to a list when a value is blank or of another kind, when
there are fewer than two, and when the axis is expanded down a hierarchy, whose names take one line or a row for each level (`axis_rows.rs`).

Each category sits at its date. Columns are as wide as the smallest gap between two dates, less the padding. Lines join the points in time order, whatever the order of the rows. The ticks
are the finest round step that keeps at most eight labels (`MAX_LABELS`) with room between them (`label_room`). Days are written "Jan 5" whatever the column's format; with a time of day,
every tick has the day and the time. A ribbon chart keeps its own positions. Tests: `timeaxis_tests.rs`, among them `date_ticks_follow_desktop`.

A column of numbers follows the same rules, with ticks at 1, 2 or 5 times a power of ten, at least 1 on whole numbers, written in the column's format. A number level of a drill hierarchy (a
year, a day) stays a list. The ticks were not compared with Desktop.

`start` and `end` of either axis widen it, and the categories outside are neither drawn nor clickable. A start after the end is ignored. Tests: `numaxis_tests.rs`.

### Continuous axes past their points

A continuous axis never scrolls: it draws its whole range with fewer points. `sampling.rs` cuts the categories into bins of equal numbers, and keeps in each the lowest and the highest of
every line, plus the two ends. **No peak is lost.** A category kept keeps every row of its own, so stacks stay whole. The bound is `MAX_POINTS` (3,500) categories times legend series; value
fields do not count. The trend of a KPI or of a gauge past that bound keeps the first, last, lowest and highest value of each pixel across (`sampling::in_pixels`). A Scatter+ told to draw every
point draws them all, from dots painted once for each place in a pixel (`dots.rs`); not in a PDF, an SVG or high contrast.

The engine chooses the points while it evaluates (`PreviewLimits::reduce`), with the same rule (`keep_points`). Whatever
the order of the rows, the points must be equal: `the_points_kept_are_those_of_the_plain_rule_whatever_the_rows_order`, `a_reduced_continuous_axis_draws_the_points_of_the_judges_rows`.

### Analysis lines, forecasts and error bars

Average, median, percentile, trend and the like are worked out by the engine from **every row** (`data.lines`, `lines.rs`), not from the points drawn. The renderer works them out itself only
when the data gives none. A trend is therefore the same wherever the chart is scrolled. A constant line on the X axis needs a continuous number axis.

What cannot be drawn is said, in the words of `limits.rs` (`data.analytics_limits`): the pane, the command and the note give the same sentence.

Forecasts (`forecast.rs`) use exponential smoothing with an interval from the model's own error; a season only when its length is set. Microsoft documents the settings, not the method, so
**a forecast is always labelled as BIcraft's own estimate**. It needs an even, continuous axis, and is drawn for each legend value, to a limit. Anomalies (`anomaly.rs`) are BIcraft's
estimate too.

Error bars: `error_text.rs` writes the bounds, their distance, that distance in percent, or the range. In small multiples each panel draws its own rows' bars on the shared scale; stacked
panels draw none, and that is said.

### Waterfall

`charts::waterfall_chart`. Increases and decreases take the theme's `good` and `bad`. With a breakdown, each category is a column from zero, and between two columns stand the largest
changes, five unless `breakdown.maxBreakdowns` says otherwise, and one step "Other" for the rest of the category's change. Without the columns' own values it is not drawn, since its steps
start from them.

With a breakdown, each step has a label: flat when all fit, else turned by 35°, else by 90° with a thin scroll bar (`Bands::stepped`, `step_labels`, `stepped_scroll_bar`). Its value axis
follows the steps, not zero. When the first turned label does not fit, the plot starts at a fixed place (`TURN_PLOT_LEFT`) and the label is cut to its bar (`turned_plot_left`).

### Ribbon and scatter charts

**Ribbon** (`ribbon.rs`): each column stacks its series by rank, the largest on top, and a band joins the two segments of a series. Spacing, colour, transparency, border and totals are the
report's. The value axis is drawn under Fluent 2 only, as a column chart's.

**Scatter**: its axes hug the data and show their titles. Its automatic title names X, Y and size. The plot stops early enough for the last X label to be whole.

### Legends

`place_legend` lays one row, `side_legend` a column at the left or the right that takes its width from the plot. **Entries that do not fit are counted** ("+7"), named in a tooltip, and on
screen the row scrolls under a thin bar (`legend_bar`). A file has no bar: it keeps the entries scrolled to and the count. The legends of BIcraft's own visuals do the same (`legends.rs`), in a column or on several lines too, by lines. A
chart coloured by a gradient has a gradient bar with its ends in the legend's place (`gradient_legend`).

### Small multiples

`lib::small_multiples` draws one chart a panel. The panels share one legend, the visual's series and colours, and one value scale (`Axis::shared`), whose labels are written once
(`Axis::bare`); a combo keeps a scale per panel. Fluent 2 parts the panels by a rule and stands every column name upright, so all panels look alike. The grid shows up to `SM_MAX_PANELS` (36)
and scrolls by rows of panels past them. `multiple_ranks` orders them, for the renderer and for the engine's windows: both must use it.

## The other visuals

Pies, gauges, KPIs, funnels and treemaps are in `parts.rs`. Their classic layout was fitted to version 2.158 with the `parts` set of the render oracle, the Fluent 2 one to 2.161.

### Pie and donut, and their labels

`parts::pie_chart`. The radius follows the plot's smaller side and its shape. Slices are coloured in category order. Negative values are not drawn, and a line says how many. The Fluent 2
donut has a thinner ring and writes its total in the hole, cut to its width (`donut_total`).

Under Fluent 2, `pie_labels.rs` places the labels outside: the middle of the slice first, then three quarters, then a quarter (`ALONG`); on one line, then on two; then cut with "…"; else
left out. Labels never overlap and never leave the plot. Two of its numbers, `REACH` and `ROOM`, are our reading of what was seen, not a known rule; most of the labels recorded in Desktop
land in the same place (`labels_move_wrap_and_cut_as_desktop_did`). Inside labels stand at two distances by turns (`place_inside`).

### Funnel and treemap

**Funnel**: stages in their order, each with its value, and the rates of the first and last stages over and under. A stage too thin for its digits makes the funnel scroll. A negative stage
keeps its name and value, without a bar.

**Treemap**: tiles by size, laid as d3's squarified treemap, with its legend under them in Fluent 2. With details, each group is a block of one colour, its name at the top left and the
details' names at the bottom of their tiles.

### KPI

The value is that of the last step; without a trend axis there is no KPI, only the prompt for a field. The value and its trend area take the theme's `good` or `bad`; at the goal exactly, the
neutral colour when one is set. A flat trend draws no area. The classic value has a fixed size and may overflow, as Desktop's; only under `KPI_SEEN_W` is it made smaller, because a cut
number reads as another number. When its value takes a display unit depends on its format string: `fmt::fmt_kpi`.

### Gauge

The arc fills the visual, its ends' labels below it when there is height for them, else beside it. A percentage without a maximum runs to 100 %. The callout's size follows the hole. An end's
label that the target's label would cover is left out.

### Cards

`bodies.rs` draws the classic card, the new card (tiles in a row or a column, reference labels) and the multi-row card. Fluent 2 has its own tiles and its own multi-row card
(`card_new_body`, `multi_row_fluent2`).

### Tables and matrices

`tables.rs`. Columns take the width of their content, or the one set; a grid wider than the visual scrolls sideways and keeps its widths. The row at the bottom is drawn cut, the total row
stays, and the thumb is as long as the share of rows in view. The widths come from the first rows, the header and the totals, and on screen from the longest cells too, so a scrolled cell is
not cut.

- Totals and subtotals are the engine's. A total it could not compute reads "Not computed" ([below](#a-total-that-is-not-there)).
- A matrix is drawn by member: a collapsed one with its values, an expanded one with its children, up to `MAX_MATRIX_LEVELS` levels. Subtotals stand on the member's row or under its
  children, and can be off, or named, for each level.
- A wide matrix builds only the cells of the columns in view (`window_cols`).
- `matrix_outline` numbers a matrix's body rows, for the renderer and for the engine's windows.
- Only the stepped layout is drawn. Headers start from the left, those of numbers too, unless the report aligns them.

### Line shapes, tables and slicers under Fluent 2

The Fluent 2 grid, a table or a matrix, has a regular header, taller rows without banding, a rule under the header and over the total, and a band above it with the buttons "Sort (n)" and
"Filter (n)" (`action_buttons`; a matrix has Filter alone). `n` counts the visual's own filters and sorts, not the page's. The buttons are drawn, their menus are not. A list slicer has wider
check boxes, or radio buttons for a single choice, and a range has two round handles (`FLUENT2_RANGE_HANDLE`). The recorded shapes are in `crates/render/tests/desktop/fluent2_parts.json`.

### Slicers

`slicers.rs` draws every mode: list, "Select all", search, hierarchy, tiles, dropdown, ranges, relative dates, and the newer list, button and text slicers. It lists up to 1,000 items at a
time, the rest by scrolling.

**A single-select slicer with nothing selected selects its first item**, and the page is filtered by it, as in Desktop. That item is a state of the view, never written to the file. Every
path goes through `interact::effective_shown`, so the window, a picture and an answer agree.

### Decomposition tree

`crates/render/src/decomp.rs` draws `data.decomp`; the engine evaluates the root and the levels shown (`preview_decomp.rs`). The geometry is Desktop's of version 2.161, which differs from
2.159's; [the notes](../formats/decomposition-tree-bb.md) have both.

- A level that holds a negative value draws its bars both ways from the middle.
- A long level shows a window of bars around the selected member, moved by arrows. A tree wider than its visual is cut at the edge, as Desktop's; the sideways arrows are BIcraft's own.
- The root is the total under the visual's filters. A filter on a measure is on the groups of all the "Explain by" fields, and the root is the total of the groups kept, whatever levels are
  shown. A measure that colours the bars is evaluated once, at the tree's total.
- "High value" and "Low value" compare at most 1,000 members and 32 fields.

The recorded trees are in `testsupport/decomp_oracle/corpus.json`; `cargo test -p xtask decomp` compares each bar. The app lays keyboard buttons over the arrows and the crosses
(`crates/ui/src/decomp_ui.rs`).

### Maps

`maps.rs` draws offline, from Natural Earth's outlines, and its towns with GeoNames' smaller ones and postal codes (`geonames.rs`), bundled in `crates/render/geo`: no tile, no request. A close view takes finer layers. `places.rs` decides what a name means, from the
column's data category and the columns beside it. Names not found, or that could be another place, are counted on the map and named in its note. A map without any place found is a
placeholder. All the rules: [maps](../formats/maps.md).

### Text boxes, shapes, buttons and navigators

A run keeps its size, weight and colour (14 px without a size, under Fluent 2), and a line of several styles is wrapped and ordered as one. **A line is as tall as its font says** (`text_lines.rs`), as in Power BI Desktop; a box that lacks the room of its text and 2 px more is noted: Desktop shows a scroll bar.
Hover, press and disabled looks come from the snapshot (`states.rs`, [buttons](../formats/buttons.md)); a disabled button without a look of its own is dimmed. A shape's outline, when not set, is its fill darkened. A page navigator without a style takes Desktop's Fluent 2 colours (`fluent2_nav`), its labels on two lines at most, then cut.

### Custom visuals

**BIcraft never runs the code of somebody else's visual.** It draws a box with the package's icon, its name, the title and the fields it holds, role by role. Key influencers are a box too,
or, when asked, BIcraft's own marked estimate ([key-influencers.md](key-influencers.md)).

### BIcraft's own visuals

The Spec visual (`spec.rs`), the chart pack (`chart_pack/`) and four charts (`bvis.rs`) are written **twice**: in Rust here, and in TypeScript for Power BI. The engine's tests hold the two
equal, primitive by primitive, so a change is made in both or in neither. Their layouts give a list of `spec::Prim`, which the canvas draws. The same rule holds for what they share:
`room.rs`, `cuts.rs`, `legends.rs`, `inks.rs`, `zones.rs`, `identity.rs` and `direction.rs` each have a twin in `crates/engine/src/visual_runtime`.

Start with [community visuals](community-visuals.md), then [chart pack](../formats/chart-pack.md), [Spec visual](../formats/spec-visual.md) and
[the four charts](../formats/bicraft-visuals.md).

## Small places and what is left out

One rule: **what is not drawn is said on the visual**.

- A total or a share is of all the data. What has no mark of its own is added up in "Other"; where rows are not read, no total is drawn.
- A line under the drawing says what is missing ("First rows only: 1,000 / 5,000", "Series not drawn: 15"). Too narrow for the words, it gives the numbers alone; too low, the drawing goes
  first and only the note says it.
- The line is part of the drawing, so the window, the files and, for BIcraft's own visuals, Power BI show the same one.
- A number is never cut in the middle: it is made smaller, moved or left out.

A new limit needs its words. The limits that still have none are in [G546](../gaps-open.md#g546-limits-still-without-a-word-2026-12-24).

### When a chart runs short of room

A plot under `CRAMPED` (16 px) gives up what surrounds it, one thing at a time (`axes::lighter`): the axis title, the axis labels, the legend, the data labels. Desktop's own order was not
seen. Under about 8 px nothing is drawn. The other choices made for want of an observation are in [G315](../gaps-open.md#g315-charts-short-of-room-what-is-left-2026-12-23).

### The smallest chart Desktop draws

Desktop draws a grey icon in place of a line, bar or column chart whose area inside the padding is under about 53 px high or 56 px wide (version 2.161.851.0,
`crates/engine/tests/desktop/chart_min_size.json`). BIcraft draws them at any size, so **a report made for Desktop must stay above it**: our templates do.

### In a small place

BIcraft's own visuals give way in this order as they get smaller (`room.rs` and its twin `room.ts`):

1. **Axis titles**, under 140 px high.
2. **The legend's row**, under 110 px: it goes to the right of a visual at least 300 px wide, else it is left out under 96 px. A legend set at a side stays there.
3. **The axes' values and names**: one in two, one in three… where they would touch. A name keeps three letters at least, or goes.
4. **The marks' values**: one that would lie over another text or mark is left out.
5. **The items**: those without room scroll, or are counted on the line below.

From 120 x 80 px (`cuts::SMALLEST`) every one of them draws its data. Smaller, down to a strip of ten pixels under a long title, it draws what it can, or says that it has not enough room. A part whose zone is set by hand gives way last
([zones](../formats/visual-zones.md#when-there-is-not-enough-room)).

`own_sizes_tests.rs` in both crates draws each visual at twelve sizes, with few and many items, light and dark, in both directions: no text leaves the visual, lies over another or is hard to
read, and no item is missing without a word.

### Items that scroll

The bullet, the dumbbell, the box plot and the gauge's small multiples scroll their items (`item_scroll.rs`, twin `scroll.ts`). The scale and the room of the names are those of **every**
item, in view or not, so a bar keeps its length as one scrolls. The line says "Categories 6–10 of 30". The wheel, a finger, the bar and its keys move it, and a screen reader is told the
place. Where no one can scroll (a file, a print) there is no bar, and the items left out are counted.

### What was cut short

A visual asks more than its rows: an order, totals, sparkline points, a highlighted part. When one of these is refused for want of time, rows or memory, the rows are still shown and the
visual says what it lacks: `data.cut_short` (`[{what, why}]`), written by `crates/engine/src/preview_said.rs`, said by `lacks.rs`, repeated in the note and in an export's `warnings`.

| Refused | Shown | Said |
|---|---|---|
| the order asked | the same rows, in another order | "Not sorted as asked" |
| totals, subtotals | the levels that were computed | "Totals not computed" |
| the total a share divides by | the values | "Values, not percentages" |
| items without data | the items that have some | "Items missing" |
| sparkline points | the sparklines read whole | "Sparklines incomplete" |
| what a visual calculation or an AI split reads | what there is, or no value | "Calculations incomplete" |
| a title, a colour or a border given by a measure | the visual's own | "Conditional formatting not applied" |
| the highlighted part | the rest, as if not highlighted | "Highlighting incomplete" |

A visual whose own **rows** are refused is a [visual without its data](#a-visual-without-its-data).

### A total that is not there

Each column names the levels it has no total at (`total_missing`, `crates/engine/src/preview_untotalled.rs`), and the grid writes "Not computed" there. The rows may stand for a total only
where they add up to it for sure: a plain sum or count, over groups that share no row, all of them there. Anywhere else a sum of the rows would be a figure that nothing computes. A visual
filtered by a measure totals the groups that the filter keeps.

### Limits of the built-in charts

| Visual | Limit | Past it |
|---|---|---|
| table, multi-row card, slicer, matrix with rows, bar, column, line, area, combo, waterfall with a breakdown | the snapshot's 1,000 rows | windows are read as one scrolls ([Many rows](#many-rows)) |
| scatter; map, by names or at a latitude and a longitude | 10,000 points; 3,500 bubbles | a heat map of every row; a sample ([Charts of many points](many-points.md)) |
| pie, donut, funnel, treemap, ribbon, waterfall without a breakdown | the snapshot's 1,000 rows | one part more, *Other (4,000)*, whose value is asked of the engine (`data.rest`, `preview_rest.rs`); "First rows only" where it cannot be given |
| Gantt (Power BI shows 1,000 too), any other; shape map | the snapshot's 1,000 rows; 5,000 | "First rows only" |
| KPI | 30,000 steps | "First rows only" |
| chart with a legend or many values | `data::MAX_SERIES` (60) | "Series not drawn" |
| table, matrix | `data::MAX_FIELDS` (200) columns or values | "Columns not drawn" |
| matrix | 2,000 column members | "Columns not drawn" |
| decomposition tree | 1,000 members a level | "First rows only" |
| tooltip | `hover::MAX_ROWS` (12) | the values are on the chart |

### Limits of BIcraft's own visuals

They are given 30,000 rows (`cuts::MAX_ROWS`, the most Power BI gives a visual at once), the Spec visual 1,000; four of them show [the figures of every row](many-points.md#figures-of-every-row), and the List slicer and the cards of a category [read on](#many-rows) as they scroll. In Power BI a package draws 20,000 marks (the chart pack 40,000) and counts the others, its axes and words apart. Past their own limits:

| Visual | Limit | Past it |
|---|---|---|
| Waterfall+ | 200 bars, or as many as have 2.5 px | one step, Other; the total is of them all |
| Marimekko | 50 categories, 20 series | a column, a segment named Other |
| Line / Area+ | 12 series, 2,000 points each | stacked: the last series is Other; lines: the later ones are counted |
| Scatter+ | 10,000 points, 12 groups | [a heat map of every row](many-points.md); the last group is Other |
| Calendar | the 4 latest years (10 as stripes), or as many as fit | the earlier years, or days, are counted |
| Venn | 4 circles, then a matrix of 8 sets and 40 combinations | counted |
| Sankey | 100 nodes, 1,000 links | counted, but still in the nodes' totals |
| Map | 2,000 bubbles, 500 flows | the smallest are counted |
| Ring | 8 parts, up to 24 by its setting | added up in Other |
| Organization chart | 1,000 nodes | counted |
| Matrix | 1,000 columns | counted |
| Histogram | 200 bins | wider bins, every value counted |
| Bullet, dumbbell, box plot, gauges | 100, 200, 100 and 36 in view | the others scroll |
| Slope chart | 200 rows | counted: its lines share one room, so none scrolls |
| Spec | 16 measures, 64 marks, 36 small multiples | its own notice line |

Negative values have no part of a whole: Marimekko, Sankey and Ring leave them out and count them. When a visual adds up rows of a measure that does not add up, it says that the sum may not
be the true total. `crates/engine/tests/report/cuts_tests.rs` checks every line, in both languages.

The limits that bound memory and hostile files leave no data out without another sign: 50,000 hit regions a page (`hits::MAX_HITS`), 200,000 vector operations a canvas and 500,000 PDF
elements (past them a part is an image, or untagged), image, SVG and font sizes, 5,000 shapes on a map.

## Many rows

The snapshot holds the first 1,000 rows of a visual. `further.rs` is **the one rule** that says which visuals read more, and from where: the app and the exports both use it. `visual.rows`
(`crates/engine/src/visual_rows.rs`) cuts a window from the visual's whole result, evaluated once and kept.

A window goes by what the reader scrolls: rows of a table, body rows of a matrix, categories of a chart (joined over the levels of an expanded axis), steps of a waterfall, small multiples.
The legend's values of the whole result come with it, so a series keeps its colour in every window. The renderer lays out only what is near the reader (`data::laid_out`) and counts the rest
for the scroll bar.

### Results past a million rows

A whole result is kept **as columns**; only a window's rows are written, with what dresses them (formats, colours, error bars). So visual calculations, "Show value as" and scales by colour
still see every row.

What is kept takes 256 MB together (`MAX_WHOLE_BYTES`); a larger result is kept alone, up to 1 GB, else it is read again at each window. A result has as many rows as the evaluator gives at
once (`most_rows`); one that needs its rows written one by one stops at 1,000,000 (`WRITTEN_ROWS`). A plain table goes on past that with a window on its own. What is still not read is said:
`data.unread` holds the first row not read and why, the scroll bar ends there, and the visual writes "First rows only". See [engine.md](engine.md) for the evaluation.

### Scrolling while a page is drawn

The picture on screen is older than the reader's position until the next one is ready (`crates/ui/src/visual_scroll.rs`).

- **Moves count from the position held**, never from the picture's first item, or fast moves are lost. The thumb is drawn at the held position at once, cut from the picture itself (`follow`), so any theme's bar keeps its look.
- The picture that stands in is the last one asked for, not the last one drawn.
- **Rows not read yet are pale lines at their place** (`bodies::unread`), never an older row. After a short wait the visual says that it is reading.

Tests: `scroll_moves_ui_tests.rs`, `visual_rows_ui_tests.rs`, `visual_rows_tests.rs`, `rows_not_read_yet_are_drawn_as_lines_at_their_place`.

## Pictures and PDF files

### Exports drawn as on screen

**A visual is exported as it is shown, from where the reader scrolled.** The app sends its positions (`scroll`); without them every visual starts at its first item.
`crates/engine/src/export_windows.rs` reads the same windows as the app, so a table's rows, a chart's whole range and the scroll bars are those of the screen. A window that is refused leaves
the snapshot's rows, and the visual says so.

### PDF and printing

`report.export_pdf` (`crates/engine/src/export_pdf.rs`) draws the pages with the same code. Under a `VectorScope`, each canvas also records what it draws; `pdf.rs` writes that list. A page
is 0.75 pt a report pixel. Nothing is painted unless something reads pixels (`RecordOnly`), and the bytes are the same either way.

- **Text is text**: selected, searched, copied. A glyph that is not the one of a single letter (a joined one, a ligature) has its own code with its letters
  as drawn (`FaceUse::code`); the dots and marks beside it are shapes. Each face is embedded as a subset of the glyphs used. A system font is embedded only when its `OS/2` `fsType` allows it; otherwise its glyphs
  are drawn as shapes under invisible text, and a warning names it.
- **A part too large to record** (`MAX_VECTOR_OPS`) is placed as an image, one visual at a time (`raster_parts`).
- **The file is tagged** for screen readers: sections, titles, tables with headers, links, bookmarks, a reading order that follows the tab order. A button that applies a bookmark or drills through links to the page it leads to; **Back** and a page left out link to nothing.
- **A chart is told** (`told.rs`): its author's alternative text, or its title and its highest and lowest values, then its lines, forecast and anomalies, then its first values as a table that is read and not seen, a column for each series. That table is
  left out where the reader may not have the data (`data_tables`). Decomposition trees, key influencers (told as an estimate) and Gantt charts are told too. An automatic title is in the document's language unless one was chosen.
- **PDF/UA-1** is claimed unless `pdf_ua` is false; **PDF/A-2b** when `pdf_a` is set, with a colour profile made by `icc.rs`.
- No date and no random identifier: the same input gives the same file.

`pdf_read::inspect` reads a PDF back for the tests (`pdf_tests.rs`): structure, fonts, text, tags, conformance. A change to the tags should also be checked with an outside validator such as
veraPDF.

`report.print` writes that PDF in a folder of this user alone and hands it to the system's own reader. BIcraft drives no printer. A print file is removed after a day. A server launches
nothing: the browser fetches the file and prints it.

## Comparing with Power BI Desktop

Desktop is a black box: we open reports we made, and read what it draws. The comparison is about the look, **never about time**. Captures are Microsoft's drawing and stay out of the
repository; only our readings of them, as numbers, are committed. Read [interoperability](interoperability.md) first.

### The render oracle

1. `cargo xtask oracle-gen SET` writes a synthetic report and its layout.
2. `oracles/render-oracle/capture.ps1` (the maintainers') opens it in Desktop on Windows and captures each page and its texts.
3. `bicraft-cli render --text-json` draws ours; `cargo xtask render-compare` (`xtask/src/rcmp`) scores every visual.

The scores: `sim`, the overall likeness in grey; `ink`, whether marks are where Desktop has them, within a pixel or two; `ssim`, edges and strokes, much stricter; `de2000`, the colour
difference of the shared marks; and the texts whose words, size, colour, weight and place match.

The floors of each family are in `tools/render-oracle/floors`, and `cargo test -p xtask oracle` holds them where the captures exist. A floor is raised when a drawing improves. Never lower
one to pass. The sets and the scripts are described in [the oracle's page](../../tools/render-oracle/README.md).

### Recorded readings

Tests that run everywhere read small files of recorded values, never a capture:

| File | Holds |
|---|---|
| `crates/render/tests/desktop/rendertest.json` | the Fluent 2 layout: bars, legends, pies and their labels, cards, waterfall labels, titles, small multiples |
| `crates/render/tests/desktop/fluent2_parts.json` | line shapes and widths, tables, slicers, title rules |
| `crates/render/tests/desktop/decomp_tree.json`, `testsupport/decomp_oracle` | decomposition trees |
| `crates/engine/tests/desktop/overflow_g165.json` | categories in view, points of long lines |
| `crates/engine/tests/desktop/combo_secondary_g196.json` | ticks of secondary axes |
| `crates/engine/tests/desktop/highlights_g29.json` | what a click highlights |

Each gives the version it was read on. The look changes between releases, so a new reading says its version and does not overwrite an older one without a word.

### Render test report

`testsupport/rendertest` is one synthetic report with a page for each family and each option. A visual's key says what it shows, and the generator (`cargo xtask oracle-gen rendertest`)
writes the same bytes everywhere. `xtask/src/oracles/rendertest_tests.rs` has two tests:

- `fixture_matches_the_generator`: the committed copy is what the generator writes.
- `every_page_draws_cleanly`: every page, in Fluent 2, classic, and a dark theme over each. It checks relations, not pixels: every visual is drawn, no text leaves its visual or its page, is
  cut or lies over another, each visual writes the words its key promises, and text has enough contrast.

What it finds today is listed in `testsupport/rendertest/findings.txt`. **A new finding fails the test, and so does a listed one that is gone.** `BICRAFT_BLESS=1` rewrites the list and the
copy: read the difference before committing it. Pairs of colours under the contrast that Desktop itself draws (a met KPI's pale green, white labels on the first data colours) are accepted by
name, with their reason, in `DESKTOP_COLOURS`.

### Known differences

Desktop's title font; some labels of crowded pies; the density of data labels; hinting. In the classic look, pie labels keep their simple places. Desktop formats numbers in its own regional
setting, BIcraft in the model's culture: pass `format_culture` to compare. The open ones are in [G146](../gaps-open.md#g146-renderer-limits-from-the-report-templates-2026-12-03),
[G196](../history/gaps-done.md#g196-highlight-drawing-label-units-and-axes-2026-12-18-closed-2027-01-01) and [G227](../history/gaps-done.md#g227-category-labels-turned-90-where-desktop-turned-them-2026-12-21-closed-2027-01-01).

## Changing how something is drawn

- **There are two drawings of the built-in charts.** `crates/view/src/page.html`, the live viewer, draws them in JavaScript by the same rules. A rule changed here is changed there.
  `viewer_tests.rs` draws random charts with both and compares each mark and each text; `viewer_templates_tests.rs` compares the texts of every built-in template. Both need Node. The page
  shows maps, Gantts and BIcraft's own visuals as the renderer's picture (`crates/engine/src/view_drawings.rs`), and a decomposition tree as a labelled box.
- **A reference picture is a last check.** `crates/render/tests/golden` holds a few pages drawn with the bundled fonts. `BICRAFT_BLESS=1` rewrites them; look at the new picture first. Prefer
  a test of a relation ("inside", "wider than") to a new picture.
- **State the source of a constant** beside it: what was seen, on which version, or "BIcraft's choice". A change without a new observation does not replace a measured value.
- **A drawing ported from d3** keeps its licence (`crates/render/LICENSE-BSD-d3`) and its note in the code.
- **Speed**: `cargo xtask visuals-speed` ([visuals-speed.md](visuals-speed.md)). An optimization must keep the picture equal to the byte.
- Look at the result in light and dark, at a small size, from right to left and in high contrast. Which checks run where: [checks.md](checks.md).

The story and the measures: [history](../history/render.md). What each visual leaves out, limit by limit: [history](../history/drawing-limits.md).
