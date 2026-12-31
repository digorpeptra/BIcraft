# Page rendering (M9.6)

`report.render` draws report pages to PNG in pure Rust, so an agent can look at a page without
Power BI Desktop, on Windows and Linux alike.

```text
bicraft-cli render Sales.pbix --page Overview --out overview.png  # one page
bicraft-cli render Sales.pbip --out pages/                        # every page: pages/01-<name>.png …
bicraft-cli render Sales.pbix --page 0 --scale 2 --out hi.png     # 2 device pixels per report pixel
```

MCP: the `render_page` tool (or `run_command` `report.render`) returns each page as an MCP
`image` content block; with `out` it writes files instead. Parameters and result: see
[mcp.md](../dev/mcp.md) (`report.render`).

## Pipeline

```text
engine  Session::snapshot_with(data budget 60 s)   the live viewer's snapshot (docs/history/view-snapshot.md):
        Session::snapshot_assets()                   layout, theme, evaluated data, slicer selections,
                                                     conditional formats, text, buttons, images
render  bicraft-render (L4, JSON in, PNG out)       a port of the viewer's drawing (crates/view/src/page.html)
        tiny-skia (rasterizer) + skrifa (font tables, glyph outlines) + harfrust (shaping)
        + resvg (SVG images) + bicraft-locale (culture data)
        zune-jpeg / gif / image-webp (raster images)
```

The renderer reads only the snapshot JSON, so it shares every data and formatting rule with the
viewer: what the viewer shows, the PNG shows. It depends on no other BIcraft crate (layer L4;
the engine command at L5 calls it).

**Page.** White, then the wallpaper (`outspace`) colour and image, the page background colour
with its transparency, the page background image (`normal` = natural size centred, `fit` =
stretched, `fill` = full width centred), then the visuals back to front (`z`, then file order; at
most 500). Hidden visuals and groups are not drawn.

**Visual container.** Background colour, transparency and image, border and radius, title (the
visual's, else Power BI's automatic "Total by Region"), subtitle, divider, then the body in the
viewer's padding (8 px for charts, none for shapes, images and buttons, 5 px otherwise), clipped to
the visual.

**Bodies.** Cards (classic, new, multi-row), KPI, gauge, clustered / stacked / 100 % bar and
column, ribbon (ranked columns joined by ribbons), line, area (stacked, 100 %), line-and-column combos (secondary
axis), pie, donut, treemap (squarified), funnel, waterfall (with a breakdown, a column per
category and between two the items' changes, the `breakdown.maxBreakdowns` largest and the rest
as "Other", as Desktop draws it), scatter (bubble size, legend
colours, trend line), table and matrix (column widths from content, totals, subtotals of a
two-level matrix, data bars, background and font colours, icons, web-URL underlines, column
styles), slicers (`slicers.rs`: the classic slicer as a list with check boxes, "Select all",
search row and hierarchy chevrons, as tiles, as a dropdown ("All", the value, "Multiple
selections"), between / less-or-equal / greater-or-equal with its two inputs and slider, relative
date; the new list slicer with radio buttons, the button slicer, the text slicer), text boxes (runs with size, weight, italic, colour, underline, links underlined,
bulleted and numbered paragraphs (`list`: a `•` or `N.` marker in the first run's font), wrapped to
the box), buttons (fill, text, icon), shapes, images (PNG, JPEG, GIF first frame, WebP, SVG;
`normal` = fit inside, `fit` = stretch, `fill` = cover), page and bookmark navigators (below), reference and trend
lines, axis titles, log scales, explicit axis bounds, legends, data labels, small multiples,
decomposition trees (`decomp.rs`, below). Anything else (maps, Q&A…) is a labelled box with the
type and title; the result lists it as `placeholder`. A custom visual whose package the report
embeds (the snapshot's `custom_visual`, docs/formats/pbiviz.md) is the same box with the
package's icon above its display name, the title and a line per data role that holds fields
(`Split by: Region`; as many as fit, the last one `…` when some do not): BIcraft never runs a custom visual's
JavaScript. The BIcraft Spec visual (the snapshot's `spec`) is drawn from its spec by `spec.rs`, the
layout its own TypeScript computes in Power BI (docs/formats/spec-visual.md); the visuals of
BIcraft's chart pack (the snapshot's `chart_pack`: organization chart, Venn, Marimekko, calendar
heatmap, Sankey, Scatter+, Line / Area+, Waterfall+, Gauge / KPI+, Map, Ring) by `chart_pack/*.rs`, the twins of their TypeScript layouts (docs/formats/chart-pack.md). The key influencers
visual (`keyDriversVisual`) has its own placeholder laid out like Desktop's (tabs, question line,
the analysed fields, "Computed by Power BI — not reproduced by BIcraft"), or, with
`key_influencers: "estimate"`, BIcraft's own badged estimate (status `estimate`):
[key-influencers.md](../dev/key-influencers.md).

**A visual without its data.** No value is ever made up (G1092, 2026-12-29; until 0.15.2 the renderer
drew invented ones, half transparent). A visual whose snapshot data is not `ok` keeps its title and says
why in its place (`crates/render/src/without.rs`, `withoutData` in `page.html`), in the UI language:
"This visual can't show its data" under a crossed circle and the reason (memory, time, cancelled, the
security roles, a field that cannot be found, the data source, what BIcraft cannot compute, a fault of
its own; status `error`), that its data has not been read yet (`pending`), or that there is no data yet
(`no_data`), the last two over the names of its fields. The engine gives the reason as a code
(`data.cause`, [view-snapshot.md](view-snapshot.md)); an error of DAX's keeps its own words. The answer
of `report.render`, `report.export_pdf` and `report.print` then begins with `visuals_not_shown`, their
number, and its first `warnings` entry names five of them with the reason. A visual shown without a filter whose
condition could not be read keeps its figures under the badge "filters ignored": the answer counts these in
`visuals_filters_ignored` and names five of them in the same way, the visual's `note` says which filter, and
`visual.export_data` and `visual.analyze` say it in their `warnings`. The badge "partly computed"
stays for a visual whose values are there and a format or a bound value is not; `badges: false`
removes the badges. A visual with data and nothing to draw of them says why, in place of its axes
([drawing-limits.md](drawing-limits.md#a-visual-without-anything-to-draw)).

**Numbers and dates.** Power BI's display units (K, M, bn), the measure's format string
(decimals, %, currency, grouping, a leading `+`), with the culture's separators and dates. The
culture is one parameter (`RenderOptions::culture`, en-US when empty or unknown): its decimal
and group separators, minimum grouping (es: `1234`, `12.345`), percent layout, display-unit
suffixes (`1,2 Mio.`), date order and separator and 12-hour clock come from `bicraft-locale`'s
display data (70 cultures, roadmap M10.1). French groups with U+00A0, as Desktop 2.158's visuals
do (its DOM text), not CLDR's U+202F. Only the separators follow the culture: with a French
model and a French UI Desktop 2.158 still writes display units as K, M, bn ("912K") and puts
`%` where the format string does ("0.0%" → "38,0%", "0.0 %" → "38,0 %"), so the renderer
does the same. A date or date-time value with a date format string (`dd/MM/yyyy HH:mm` on a
measure) is written with that format in the culture (`bicraft-locale`'s VB formatter, as DAX
`FORMAT`). Without one the renderer formats in the snapshot's model
culture (`model.culture`), like the live viewer, en-US when the model has none. Desktop itself
does not follow the model culture: Desktop 2.158 in English on a French Windows drew the same
report with an en-US model and with a fr-FR model identically, in fr-FR ("0,3M", "78,27K",
"janv. 2025", "mercredi 1 janvier 2025"): its visuals format in its report locale (File > Options
> Regional settings, default: the Windows regional format), neither the model culture nor the UI
language (M10.2 oracle). BIcraft keeps the model culture as its default on purpose (decided 2026-10-14): the same file renders the same on every machine and on Linux, with no dependence on the host's regional settings. Pass Desktop's locale as `format_culture` to match a given Desktop. Named
formats follow the visuals, not DAX `FORMAT`: a `Long Date` column is the long date, a `General
Date` measure the short date and the long time even at midnight ("01/12/2025 00:00:00"); a
decimal column without a format string (and its Sum, Average…) shows two decimals ("3 081,30").
Implicit measures (other than the counts) keep their column's format string.
A value is rounded once, half away from zero, on the shortest decimal that reads back as the
double (`fmt::round_digits`): a sum of cents that lands just under a half
(371160.4999999999 under `#,0 €`) shows 371,160, as Power BI Desktop 2.160.1151.0 drew it in
the retail template's league table, and 0.125 shows 0.13. Before 2026-12-08 the renderer first
wrote three more decimals ("371160.500") and rounded that, one unit too high. DAX `FORMAT`
keeps its own rule (15 significant digits, `bicraft-locale`).
A `General Date` dateTime *column* keeps the time at midnight too: Desktop 2.159.1231.0 (French,
2026-11-24) wrote `05/01/2026 00:00:00` in a table, a slicer and a BIcraft Sankey's nodes,
as BIcraft writes it. In that run a slicer on that column with no mode written was drawn as the
Between range with two date inputs; the snapshot now gives such a classic slicer on a dateTime
column the `between` mode and its domain (`a_date_slicer_without_a_mode_is_a_range`). A column
chart on the same column drew a continuous time axis ("5 janv. 00:00" …); the renderer now
draws one too ("Continuous date axes" below), where it drew one category per value.
Three options, three jobs: `report.render`'s `format_culture` (`bicraft-cli render
--format-culture`) overrides the formatting culture; `culture` (`--culture`, `view.set_culture`)
only picks the model translation whose captions name tables, columns and measures (M10.4); and
`ui_language` (`--lang`) is the language of generated phrases (auto titles, (Blank), Total).
A `culture` the model has no translations for (or the model's own culture, e.g. `en-US` on an
English model) is not an error: the page shows the stored names, as Desktop shows untranslated
captions, and the result carries `warnings` naming `format_culture` and `ui_language`; only a
malformed name (not shaped like `fr-FR`) is refused, with the same pointer. Renders are
deterministic: the same input and `as_of` give byte-identical PNGs (no result depends on hash
iteration order; `renders_are_deterministic` checks it across fresh sessions). Without `as_of`,
`TODAY()`/`NOW()` and relative date filters follow the clock.

**Fonts.** In order: the families the report asks for, Segoe UI, then the bundled
[Selawik](https://github.com/microsoft/Selawik) (SIL OFL 1.1, metric-compatible with Segoe UI;
see `THIRD_PARTY_NOTICES.md`), Arial, Liberation Sans, DejaVu Sans, Noto Sans. Font files come
from the system font folders (Windows `%WINDIR%\Fonts` and the per-user folder; Linux
`/usr/share/fonts`, `/usr/local/share/fonts`, `~/.local/share/fonts`, `~/.fonts`; macOS
`/Library/Fonts`…), from `font_dirs` / `--font-dir`, and from `BICRAFT_FONT_DIRS` (a path list).
Only each file's table directory, `name` and `OS/2` tables are read to index it; faces load on
first use. Power BI's web font aliases as Desktop's page names them (`wf_segoe-ui_semibold`…,
and `wf_standard-font` / `wf_standard-font_light`, the classic look's KPI and gauge callouts)
are drawn with Segoe UI weights (`wf_standard-font_light` as Segoe UI Light); weights match in CSS order (400 tries 500, then lighter, then heavier). The font `DIN`
(not a system font) falls back to Segoe UI drawn and measured at 0.92 of the requested size
(the width measured on Desktop's rendered page: "100%" at 12 px is 26.95 px in DIN, 29.2 px in
Segoe UI), like a CSS
`size-adjust` on a fallback face; the text keeps its requested size (text dump: 12 px `DIN`).

**Calibri** (2026-11-20, M11.38). A family the system lacks is replaced by a face with the same
advance widths where one exists: Calibri by Carlito (an installed `Carlito` first, as Linux font
configurations and LibreOffice substitute it, then the bundled subsets). The bundled faces are
OFL glyph subsets of Carlito Regular, Bold, Italic and Bold Italic, Version 1.104
(`crates/render/fonts/carlito/SOURCE.txt`, made by `cargo xtask font-subset carlito`), renamed
"BIcraft Metric Sans" because Carlito's licence reserves its name for unmodified files; they keep
739 characters (Basic Latin, Latin-1, Latin Extended-A, Romanian, Vietnamese, Greek, Cyrillic,
punctuation, superscripts, currency, common letterlike symbols, fractions; Greek, Cyrillic and
Vietnamese since 2026-11-27, G101). So text a theme or a visual sets in Calibri measures, wraps
and truncates as with Calibri in the app's pages, `bicraft-cli render` and PDF export, in those
scripts too (`calibri_text_takes_carlito_widths`: each glyph takes Carlito's advance, about 8%
narrower than Selawik's; `calibri_greek_cyrillic_and_vietnamese_keep_carlito_widths`;
`calibri_text_embeds_the_carlito_subset`); real italics are used, not a slant. "Calibri Light"
takes the regular face (Carlito has no light weight). Combining marks in Calibri text come from
the fallback chain (the subsets have no mark positioning).

**Other Office fonts** (2026-11-27). Arial, Times New Roman, Courier New, Cambria and Georgia are
replaced, when the system lacks them, by an installed face with the same advance widths:
Liberation Sans or Arimo, Liberation Serif or Tinos, Liberation Mono or Cousine, Caladea,
Gelasio (`METRIC_TWINS` in `crates/render/src/fonts.rs`; `office_fonts_take_an_installed_metric_twin`).
None of these is bundled, so the app's pages (bundled faces only) draw them in Selawik.

**Kerning** (2026-11-27). Runs are shaped with the face's kerning (below). Selawik has none (its
GPOS has mark positioning only), so Segoe UI text drawn with the bundled faces is the sum of its
advances, as before. The bundled Carlito and Noto Sans subsets keep their fonts' kerning: `cargo
xtask font-subset` turns the pair adjustments of the source's GPOS `kern` feature between the
kept glyphs into a class `kern` table (format 2), which the shaper applies to a face without
GPOS. Measuring, wrapping, truncation and drawing use the same shaped advances
(`bundled_faces_kern_and_draw_what_they_measure`: "AV", "To", Greek "Το" and Cyrillic "То" are
narrower than their glyphs side by side). Checked once while making the subsets (2026-11-27, not
a committed test): over every pair of kept characters, the Noto Sans subsets kern exactly as
their sources shaped with GPOS; in Carlito about 0.16% of the pairs differ, the source's
ligatures (`fi`, `ff`, `tt`: the subsets have no GSUB) and a few accented Greek capitals.
Contextual kerning (Noto Sans's chained lookup) is not kept. Widths are not measured against
Desktop.

**Text.** Each line is split into runs of one face: a character the first faces lack comes from
the next face of the chain that has it (after the families above: Segoe UI Symbol / Emoji /
Historic, Nirmala UI, Microsoft YaHei / JhengHei, Yu Gothic UI, Malgun Gothic, the Noto CJK,
script and symbol families, Droid Sans Fallback…, and last the **bundled fallback faces**);
combining marks, joiners and variation selectors stay with their base (a mark the base's face
lacks moves the base to a face that has both). Runs are shaped with [harfrust](https://github.com/harfbuzz/harfrust)
(HarfBuzz's default features as Chromium uses them: GPOS and `kern` kerning, ligatures, mark
positioning) and cached per font and text. Horizontal positions and advances are unhinted and
fractional (Chromium positions glyphs by subpixels), so text widths, wrapping, truncation and the
hit map do not depend on the device scale. Glyph coverage is
lifted like Chromium's text contrast (`1 − (1 − c)^k`, k = 1.6 for black text down to 1.2 for
white), which matches the ink of Desktop's table text. Italics without an italic face are slanted.

**Hinting** (2026-11-09). A report page shown fitted in the app (a 1920×1080 page at about 68 %
on a 1920-pixel screen) draws table and axis text 5 to 9 device pixels tall; unhinted, every
horizontal stroke and the x-height fall between two pixel rows and the text reads blurry next to
the app's own crisp text. Upright raster text (no rotation) is therefore drawn with outlines
hinted at the device size, pixels per em = font size × scale, between 2 and 48: vertical-only
("light") hinting, as Chromium draws text with FreeType's light target on Linux and close to
DirectWrite's vertical-only hinting on Windows. Baselines (whole device rows, also for unhinted
text), x-heights, cap heights and horizontal stems snap to the pixel grid; horizontal outlines
and advances are not touched (skrifa's `HintingInstance`, `SmoothMode::Light` with
`preserve_linear_metrics`). Faces with TrueType or PostScript hints use them (the TrueType
interpreter in its backward-compatible mode, which ignores horizontal moves); the others,
the bundled Selawik and Noto subsets among them, use the automatic hinter, which also scales the
whole glyph height so the x-height lands on a whole row (up to about ±0.5 pixel: a 10 px label
at 68 % has a 3-pixel x-height, a 10.67 px one a 4-pixel one). On a synthetic sample (8 to 14 px
text, regular and semibold, `hinting_sharpens_small_upright_text`) the vertical edge energy per
unit of ink rises ×1.13 at scale 0.68 and ×1.11 at scale 1, the horizontal one by 3 % at most.
Rotated text, text above 48 pixels per em and the PDF's vector text keep the unhinted outlines
(PDF glyphs are the font's unhinted outlines, resolution-independent; the raster drawn while
recording is the same as without recording). Hinting instances (16 sizes per face) and hinted
outlines (8,192 per face) are cached per font book and emptied when full; a face or glyph that
fails to hint, or whose hinted points land far outside its em square, falls back to the unhinted
outline. Glyph outline reading runs under `catch_unwind` (read-fonts 0.41 indexes an empty
array on a simple glyph with flags but no points), so a hostile font draws nothing for that
glyph instead of failing the render. The contrast curve above is unchanged: it is calibrated
on Desktop's ink, and hinting adds contrast on its own.

**Subpixel text** (2026-11-09). On a 100 % screen a fitted 1920×1080 page (scale 0.55 to 0.7)
still draws small text 5 to 8 device pixels tall, and hinting only sharpens its rows. Power BI
Desktop's report canvas (Chromium on Windows) draws such text with ClearType-style subpixel
antialiasing on opaque backgrounds, which triples the horizontal resolution. The renderer does
the same when `RenderOptions::lcd_text` is on (`Canvas::set_lcd_text`): the window's pages (and
its report-page tooltips, also shown at their own size) turn it on below 1.75 device pixels per report pixel (`crates/ui/src/pages.rs`, `LCD_TEXT_BELOW`; at
high DPI grayscale is sharp enough), and `report.render {lcd_text: true}` / `bicraft-cli render
--lcd-text` draw it for a look. Off is the default everywhere else, so PNGs, goldens, PDF and
exports keep grayscale text, pixel for pixel. For an upright run (no rotation;
a synthetic oblique is fine) of opaque text, the run's coverage is rasterized at 3× the
horizontal resolution, spread by the 5-tap LCD filter (FreeType's default weights
8, 77, 86, 77, 8 / 256, which keeps the fringes faint), lifted per subpixel by the same contrast
curve as grayscale text, and each device pixel takes its red, green and blue from its three
subpixels (RGB stripes, left to right) and is composited per channel. It needs opaque pixels
under the whole run, as in Chromium: translucent text, rotated text and text over transparent
pixels stay grayscale. Visuals, their bodies and clipped parts are drawn on transparent layers
and composited, so a layer made with `Canvas::layer(x, y, w, h)` keeps a copy of the opaque
pixels it will be drawn over (at most 16 M pixels): text on it is antialiased against them and
stored as the premultiplied colour that gives the subpixel result once composited there
(`S = T·c + D·(1 − c) + B·(1 − Da)·(cmax − c)`, alpha `Da + cmax·(1 − Da)`; exact within 2/255,
`lcd_text_on_a_layer_is_antialiased_against_what_it_is_drawn_over`). A run whose 3× mask would
exceed 8 MB is drawn in grayscale. Advances, positions, the text dump and the hit map do not
change. On the synthetic sample (`lcd_text_colours_upright_text_on_opaque_pixels`) the
subpixel values sit ×1.68 closer at scale 0.6 (×1.91 at scale 1) to the glyph coverage each
subpixel actually has (unfiltered 3× coverage: RMS 0.254 → 0.151) than grayscale pixels; the
vertical edge energy is within 11 % and the mean channel spread of inked pixels is 0.30 (the
usual orange and blue ClearType edges; unfiltered stripes would be stronger). The window shows
the page texture 1:1 (`texel_rect`); while a scaled stand-in is shown during a re-render, its
fringes are resampled for a moment. The stripes assume an RGB panel (the common one); BGR and
vertical panels are not detected.

**Bundled fallback faces and missing glyphs** (2026-11-05). Selawik has Latin only, so text such
as a measure named `CA Δ N-1` once drew `CA   N-1` wherever no system font had the character
(the app's pages, which use the bundled faces only, and `bicraft-cli render` on Linux). After Selawik
the chain now has OFL glyph subsets of Noto fonts (`crates/render/fonts/SOURCE.txt`, made by
`cargo xtask font-subset bundle`): Noto Sans Regular and Bold (Greek, Cyrillic, Latin extensions
with Vietnamese, punctuation, superscripts and subscripts, currency such as `₹ ₽ ₺ ₩ ₿`,
letterlike symbols, fractions), Noto Sans Symbols 2 (geometric shapes `▲ ▼ ● ◆ ■`, dingbats
`✓ ✗`, box drawing and block elements, stars, arrows of the symbols blocks), Noto Sans Math
(arrows `↑ ↓ → ⇒`, operators `≥ ≤ ± ≠ ∑ √ ∞`), Noto Sans Symbols (what the others lack) and Noto
Emoji, monochrome (`🔴 🟢 📈 🚀 👍`). Power BI Desktop draws such characters through Segoe UI and the
Windows fallback fonts (Segoe UI Symbol, Segoe UI Emoji; observed as a black box); with
those installed, `bicraft-cli render` uses them first, as the bundled faces come last. Noto Sans's
capital height is within 3% of Selawik's (Segoe UI's metrics; checked by
`fallback_faces_match_selawik_metrics`), so fallback glyphs sit on the same line at the same
size; no size adjustment is applied. Selawik has Latin only and no bundled face has Segoe UI's widths for Greek, Cyrillic
or Vietnamese, so Segoe UI text in those scripts takes Noto Sans's widths (kerned) in the app's
pages. Emoji are monochrome, in the text's
colour (Desktop shows colour emoji).

A character no face has is never dropped: it is drawn as an outlined box the height of a capital
(0.6 em wide), the same for a face's `.notdef`, and recorded. `report.render` lists those
characters once per render: `missing_glyphs` (`[{"char": "北", "codepoint": "U+5317"}…]`) and a
warning ("N character(s) have no glyph in the fonts and are drawn as boxes: …"). Controls and
default-ignorable characters (zero-width spaces and joiners, variation selectors, the BOM) draw
nothing. **CJK is not bundled** (a full CJK face is 15–20 MB; docs/gaps.md G43): Chinese,
Japanese and Korean text uses the system's fonts (Microsoft YaHei, Yu Gothic, Malgun Gothic,
Noto Sans CJK…) or a face given with `--font-dir` / `BICRAFT_FONT_DIRS`, and otherwise draws as
boxes, listed. `FontBook::missing(font, text)` is the coverage query (the characters of a text
the chain lacks). The app adds a face it finds
([below](#characters-the-bundled-faces-lack-in-the-app-2026-12-22)). `crates/render/tests/glyph_coverage.rs` checks every character of the
repository's fixtures (`crates/*/tests/fixtures`) and a list of characters common in reports
against the bundled faces in every weight.

Size (measured 2026-11-05, Windows): the subsets are 423 KB, embedded in every binary that links
the renderer; the browser bundle grows from 4.39 to 4.62 MB gzip (`cargo xtask webui`).

**Hit map and reader state** (2026-10-29). With `RenderOptions::hits` the renderer also returns
the page's hit map (`PageImage::hits`, `bicraft_render::hits`): the regions the live viewer makes
clickable, in report pixels and back to front, each with the `view.interact` action it sends and
its tooltip rows (slicer items and popups, data points of bars, columns, combos, lines, pies,
donuts, funnels, treemaps and table rows, page and bookmark navigators, action buttons, images and shapes with an action (`visual.set_action`), the background of the
visual that holds a selection). `RenderOptions::raw` returns the premultiplied RGBA pixels
instead of a PNG. The desktop app uses both ([desktop.md](desktop.md)). The page also shows the
session's reader state as the viewer does: points left out of a selection at 40 % opacity in
their own visual (table rows under a white veil), highlighted visuals with the full mark at 40 %
and the highlighted part opaque. A snapshot without a reader state draws as before.

**Page and bookmark navigators** (2026-11-18, G55, `bodies.rs`). Both draw one text button per
item, laid out by the visual's `navigator.orientation` (`objects.layout.orientation` in the
report theme schema: 2 horizontal, 1 vertical, 0 grid with `columnCount` / `rowCount`; not set:
a column when the box is more than 1.4 times taller than wide, else a row), 6 px apart, the
selected item in semibold accent text with a 3 px accent bar along its bottom. A **page navigator** lists the
report's pages in order, hidden pages and tooltip pages left out unless its
`show_hidden_pages` / `show_tooltip_pages` say otherwise (`objects.pages`); the page drawn is the
selected one; a click sends `page {page}`. A **bookmark navigator** lists the snapshot's
`bookmarks` of the group its `bookmark_group` names (`objects.bookmarks.bookmarkGroup`: a group's
name or display name), or every bookmark when it names none; the selected one is the bookmark the
reader applied last (`interaction.bookmark`), else its `selected_bookmark`; a click sends
`bookmark {bookmark}`; with no bookmark to list it is an empty dashed frame. The hits carry the
navigator's name (`visual`), so the app asks for Ctrl+click in its editing view, as for buttons.
**Navigator styles** (2026-11-19): the visual's per-state styles (`navigator.styles`, from
`objects.fill`, `outline`, `text` and `accentBar` whose `selector.id` is `default` or `selected`,
the cards and `$id` states the report theme schema documents for `bookmarkNavigator` and
`pageNavigator`) are drawn: the fill (colour and transparency) and the outline (colour, weight)
of each item, its font colour, size, bold and italic, and the accent bar (colour, top, bottom,
left or right, width); the selected state's properties win over the default state's on the
selected item; `objects.layout.cellPadding` is the space between items. Unset, an item draws as
above (no fill, no outline, the accent bar on the selected item only, semibold accent text).
Hover and press states are drawn since 2026-11-20. **Shapes, glow and shadow** (2026-11-25):
`navigator.shape` (the `shape` object without selector) gives each item the shape visual's tile
outline (pill, rounded rectangle and the others), filled and outlined along it, the outline
inset by half its weight; a state's `show_shadow` draws the outline moved `shadow_distance` px
(3) towards `shadow_angle` degrees (45) under the item, translucent with three widening
`shadow_blur` (5) strokes, in `shadow` (black) at `shadow_transparency` (70 %); `show_glow`
strokes the outline three times up to twice `glow_blur` (5) px wide in `glow` (the accent) at
`glow_transparency` (50 %). These defaults and the blur drawn as strokes are BIcraft's, inner
shadows are drawn outer; neither is drawn under high contrast. Not drawn: disabled state,
rotation, text alignment and margins; theme `visualStyles` for navigators are not read.
Desktop's own defaults for a page navigator under a Fluent 2 base theme were observed on 2026-12-16
(*Desktop capture of the render test report* below) and are drawn; the bookmark navigator's and the
classic look's are not known and are not reproduced; not compared with Desktop pixel for pixel.

**High contrast** (2026-11-19). `RenderOptions::high_contrast` (the app's View › High-contrast
colours; `report.render {high_contrast: true}` and `bicraft-cli render --high-contrast` since
2026-11-27, `report.export_pdf {high_contrast: true}` and the HTML viewer's High contrast since
2026-12-01; the report file never changes) maps every colour a canvas paints
(`Rgb::high_contrast`, under a thread-local `ContrastScope`): a light neutral (relative luminance
above 0.4, or lightness above 90 %) becomes black, a dark neutral white, and a colour with a hue
the bright colour of its hue band (yellow, cyan, green, light red, light magenta, amber, light
blue, each at 7:1 or more on black). Text takes black where the pixels under it (sampled at three
points of the run, or the layer's known backdrop) are light, else its mapped colour when that is
light, else white; since 2026-12-23 what lies under a visual counts in files, PDFs and the viewer too, as it did
on screen. The page's wallpaper, colour and pictures are left out since 2026-12-31 (decided by the maintainers): the page is black
under every visual, so bars and lines that stood on a template's light cards show. An image that is a visual keeps its pixels, and only texts follow them. Series of close hues share one bright colour
(two blues draw the same), so since 2026-12-23 (G312) the charts also tell their data colours apart
without colour, below; Power BI's own high-contrast rendering was not compared.
In a PDF the vector operations record the colours as painted (fills, strokes and text runs
mapped as on the raster; gradients drawn flat), so the PDF and the PNG of a page agree
(`high_contrast_reaches_the_pdf`: the page filled black, every text run at 7:1 or more on it;
`PageInfo::fills` and `text_fills` of the PDF reader).

Each data colour of a chart takes the next drawing of [visual-look.md](../formats/visual-look.md#high-contrast)'s
table, in the order of its legend, and the legend shows the same one (`tell_apart`, `fill_mark`,
`line_mark`, `point_mark` in `crates/render/src/inks.rs`, the one module BIcraft's visuals use too):

| Marks | Drawn |
|---|---|
| columns, bars, ribbons, slices, tiles, funnel steps, waterfall steps, a map's areas | the first solid, the next hatched over the page inside an outline; 16 before they repeat |
| areas | hatched, seen through, none solid; 14 before they repeat |
| lines | a dash (12, the last six wider), and a shape at points at least 36 px apart when the report shows no markers |
| scatter points, a map's bubbles | a shape: 8 before they repeat |

A colour alone in its visual stays plain; so do colours that follow a gradient, and more than 16
colours by value, which are a scale. A mark thinner than 4 px is solid. A line over columns keeps an
edge of the page. A text on a hatching stands on a plate of the page's black. On a small picture the
hatchings keep three quarters of their size (`scale` 0.5: 4.5 device pixels a step instead of 3). In a
PDF they are paths, as sharp as the rest. Outside high contrast nothing is read: pictures and PDFs of
36 charts were the same bytes before and after.

**SVG images are sandboxed** (2026-11-06, M11.20). An SVG is parsed by usvg with its image
resolvers replaced by ones that return nothing: an `<image>` naming a file (`C:…`, `/etc/…`,
`file:///…`), a `data:` URL or a web link draws nothing, so a hostile SVG in a report cannot make
`bicraft-cli render`, a server or the app read a local file and draw it into a page (usvg's default
resolver reads any path it is given; `svg_references_outside_the_bytes_are_not_read` fails
without the fix). Scripts, styles from outside and fonts are never loaded (resvg runs no
script; its `text` feature is off, so SVG text is not drawn). `bicraft_render::image_size` is the
same decode, used by `image.add` to check bytes before storing them.

**Never crash.** The renderer runs under `catch_unwind`; every number from the snapshot is
clamped; the elements of an SVG are at most 64 one within another, references followed (`MAX_SVG_NESTED`: its
parser and its renderer call themselves for each, and 1,000 filled a stack of 2 MB, which nothing catches; G1136);
images are capped (16 M pixels, 16 384 px a side, sniffed by content, decoded in a
`catch_unwind`); the page is capped at 40 M device pixels (`scale` is lowered to fit, the result
says the scale used); text, rows and series are bounded like the viewer's.

## PDF (`report.export_pdf`, M11.21)

`report.export_pdf` (`bicraft-cli export-pdf FILE [--out F.pdf] [--pages all|current|2-4|NAMES]
[--hidden]`; Backstage › Export › Export to PDF in the app) writes report pages to one PDF, as
Desktop's File › Export › Export to PDF does. Pages: every page not hidden (the default), the
current page, a 1-based range (`"2-4"`, `"1,3-5"`; hidden pages skipped unless `hidden: true`),
or pages named one by one (exported even when hidden). Each report page is one PDF page at its
size and aspect ratio: 0.75 pt per report pixel (96 px per inch), so a 1280 × 720 page is
960 × 540 pt. Power BI Desktop 2.160.1233.0 adds an 18 pt margin on every side (996 × 576 pt),
has no tags or outline, and leaves hidden pages out as BIcraft does
([formats/export-data.md](../formats/export-data.md), "Export to PDF").

**How it is drawn.** The pages go through the same snapshot and drawing code as the PNG. Under
a vector scope (`canvas.rs` `VectorScope`) every canvas also records what it draws, in report
pixels: filled and stroked paths (with their transform, alpha, dash, caps and joins), text runs
as shaped glyphs (face, glyph id, pen position), images, and the canvases composited into it
(a visual, a table's scrolled grid, a clipped image) as clipped layers. `pdf.rs` writes that
display list; the PNG drawing is unchanged (`rendering_raster_is_unchanged_by_recording`). Nothing is
painted meanwhile (since 2026-12-24, `canvas::RecordOnly`) but in high contrast, where a text's colour depends on the
pixels under it, and when a canvas passes its operations: the page is then drawn again, painted, for that image. The
bytes are the same either way (`a_pages_pixels_are_drawn_only_when_something_reads_them`). Exporting a page of four visuals,
the whole command took about 130 ms instead of 300 (medians of five, test build, 4 cores shared with a build).

- **Vectors.** Shapes, chart marks, axes, gridlines, borders and backgrounds are PDF paths;
  transparency is an `ExtGState` (`ca`/`CA`); a layer drawn at less than full opacity (the
  faded "no data" preview) is a transparency group form.
- **Text is text.** Every face used is embedded as a TrueType subset (`ttf_subset.rs`: the
  glyphs used, `.notdef` and composite components kept at their glyph ids, every other glyph
  emptied; `head`, `hhea`, `maxp`, `hmtx`, `loca`, `glyf`, the hinting tables, `OS/2`, `cmap`,
  `name` with the font's copyright and licence notices, a format 3 `post`) under a `Type0` /
  `CIDFontType2` font with `Identity-H` encoding and a `ToUnicode` map. Glyph positions come from
  the shaper (kerning as `TJ` adjustments), so the text lands where the PNG draws it and can be
  selected, searched and copied. Bundled faces (Selawik and the Noto subsets, SIL OFL 1.1) are
  embedded under the OFL's terms: the subsets keep the fonts' names and notices, and the OFL
  allows embedding in documents.
- **Font licences.** A system face whose `OS/2` `fsType` forbids it (restricted licence,
  no subsetting, bitmap only) is not embedded: its glyphs are drawn as outlines, with invisible
  Helvetica text (render mode 3) over them so the page stays searchable; the result lists the
  face with `embedded: false` and a warning. A CFF-based face (OpenType `.otf`) is not subset:
  it is embedded whole (every table of the face, up to 16 MB) as a `FontFile3` of subtype
  `OpenType` under a `CIDFontType0` font whose CIDs are the glyph ids (`Identity-H`, a
  `ToUnicode` map), when its `fsType` allows embedding (its "no subsetting" bit does not stop a
  whole face). `system_fonts: false` uses the bundled faces only.
- **Raster fallback.** Images are Flate-compressed RGB with a soft mask for transparency, at
  the `scale` resolution (default 2, 192 px per inch). A canvas whose recording passes 200,000
  operations (a scatter of a million points, a huge table) is placed as an image of itself, one
  visual at a time (`raster_parts` in the result); SVG images are rasterized as in the PNG.
- **File.** PDF 1.7, a cross-reference stream (§7.5.8), the structure tree in compressed object streams
  (§7.5.7; every other object stays plain), Flate-compressed streams, one shared
  resource dictionary, the title (`title`, default the file's name) in the information
  dictionary, a file identifier (`ID`, a digest of the file's body); deterministic (no dates,
  no random ids): the same input gives the same bytes.
- **Outline.** One bookmark per exported page, in export order, titled with the page's display
  name (its name when it has none) and going to that page (`/Dest [page /Fit]`); with more than
  one page the file opens with the bookmarks shown (`/PageMode /UseOutlines`). ISO 32000-1
  §12.3.3.
- **Links** (since 2026-12-24). A text box's links, the web addresses of a table's or matrix's cells, a button, image or
  shape that opens a web address or a page, and a page navigator's buttons are link annotations (ISO 32000-1 §12.5.6.5):
  `http`, `https` and `mailto` addresses, or a page of the document; an action that goes to a page left out, or
  needs the report's state (Back, bookmarks, drillthrough), has none. Each is under a `Link` element that holds its
  words (in the paragraph they are read in) and the annotation, whose `Contents` is those words. Read by pdf.js 4;
  veraPDF 1.28.2 finds no failed rule (PDF/UA-1, and PDF/A-2b with `pdf_a`). Power BI Desktop's own PDF was not
  looked at for links.
- **Tagged.** The catalog says the file is tagged (`/MarkInfo << /Marked true >>`), gives its
  language (`/Lang`: the formatting culture, else the model's culture, else `en-US`) and asks
  viewers to show the title (`/DisplayDocTitle`). The structure tree (ISO 32000-1 §14.7, the
  standard types of §14.8.4) is a `Document` with a `Sect` per page (`/T` its title) that an `H1`
  heads with the page's name, a `Sect` per visual drawn (`/T` its title, else its automatic title,
  else its type), and in it its title (`H2`) and subtitle (`P`), read first, then a `P` per line of
  text (runs that go on where the last one ended, on its baseline, join one paragraph: a text box's
  words). What a chart, a map or an image draws is a `Figure`; see "What a chart says" below. A button
  or shape with alt text (General › Alt text, `altText`) is a `Figure` with that `/Alt`. A text box, a
  card, a slicer, a table or a matrix keeps its text, its author's alt text read before it as a `P`; a
  slicer also says what is selected. A table visual is
  a `Table`: a `TR` of `TH` header cells (`/A << /O /Table /Scope /Column >>`), a `TR` of `TD`
  cells per row shown and for the total row; a cell's text is its own content, and a row keeps
  its empty cells so every cell stays under its header. A matrix is a `Table` too (2026-12-01):
  a `TR` per column-field row whose first `TH` names the field (`/Scope /Row`) and whose other
  `TH`s span their columns (`/ColSpan`), a `TR` of value and column headers, then a `TR` per
  row whose first cell is a row header (`TH`, `/Scope /Row`) and the others `TD`s. Its header
  cells have an `/ID` (listed in the structure tree root's `/IDTree`) and every cell names its
  headers with `/Headers` (ISO 32000-1 §14.8.5.7): a value cell its column-group, value and row
  headers, a row header the row headers of the levels above it (the stepped layout puts every
  level in the first column, so `Headers` is what says a category is under its region). The visuals' sections are in reading order: the visuals' tab order (`tabOrder`)
  first, then the others top to bottom and left to right; the content streams stay in drawing
  order. A table that has more rows than it shows says which ones these are (`/Summary`, "Rows 1 to 24 of
  1,200"). A cell, title or paragraph whose text was cut to fit, or reads from right to left, says its
  whole text in its element's `ActualText`; a data bar or an icon without its value says the value. A
  glyph no character of its run maps to (a ligature) reads as U+FFFD in the
  `ToUnicode` map, so every glyph drawn has text. A run with a character no face has (a box), or
  whose face is drawn as outlines, says its text in an `ActualText` (§14.9.4). Everything else (page and visual backgrounds,
  borders, cell backgrounds) is an `/Artifact`. Each piece is marked content with an `MCID`; pages carry
  `/StructParents` and `/Tabs /S`, a faded layer (a transparency group form) has its own
  `/StructParents` and its content is referenced with `/Stm`; the parent tree maps every `MCID`
  back to its element. Elements with no content are left out.
- **What a chart says** (`crates/render/src/told.rs`, since 2026-12-24). The `Figure`'s `/Alt` is the alt text its
  author wrote, else the visual's title, its type and what its values say: the highest and the lowest of up
  to three measures with their categories, where a line starts and ends, or every value when there is one
  row. After the figure comes a `Table` of its values, the first 100 rows and 12 columns, formatted as the
  visual formats them. Its cells are `ActualText` over marked content that holds nothing, so that
  nothing more is seen, selected, found or copied on the page; the chart's labels are then part of the
  figure, which says them once. The words are the document's language's (English, French, German,
  Spanish, Portuguese, Japanese, simplified Chinese), else English with its `/Lang`. `data_tables: false`
  leaves the tables out, and so do a report whose Export data setting is None and an embed token that does
  not allow `data`: the labels are then paragraphs again.
- **PDF/UA and PDF/A** (`pdf_ua`, default on; `pdf_a`, default off). The structure is written
  either way; `pdf_ua` adds the identification: an uncompressed XMP metadata stream
  (`/Metadata`) with `dc:title`, `pdf:Producer`, `xmp:CreatorTool` (the information
  dictionary's values) and `pdfuaid:part` 1 (ISO 14289-1). It is on by default because it costs
  a few hundred bytes and the tags it describes are written anyway. `pdf_a` adds
  `pdfaid:part` 2, `pdfaid:conformance` B (ISO 19005-2, level B) and an output intent
  (`GTS_PDFA1`) whose profile is an sRGB ICC profile BIcraft builds itself (`icc.rs`: ICC
  version 2.1, display class, from IEC 61966-2-1's primaries, D65 white adapted to D50 with the
  Bradford transform and the sRGB transfer curve, 1024 points; no profile file from elsewhere,
  so no licence question); with both, the metadata also describes the `pdfuaid` schema as a
  PDF/A extension schema. It is off by default: an archival claim is the user's choice, and it
  adds the 3 KB profile. What PDF/A-2b also asks and the writer already did: every font drawn
  is embedded (the invisible Helvetica over outlined text is render mode 3, which PDF/A and
  PDF/UA do not count as drawn), the binary comment in the header, no encryption, no
  transparency outside what PDF/A-2 allows (`ca`/`CA`, soft masks, transparency groups, with
  the output intent giving their colour space). Checked by our reader only:
  `PdfInfo::ua_issues` and `PdfInfo::pdfa_issues` list what breaks the requirements it can see
  (identification, title shown, language, tagged content, figures' alt text, table structure
  and header scope, fonts embedded with their maps; the metadata, the output intent's profile
  header, the file identifier; a `Headers` entry that names no `TH`'s `ID`, an `ID` the
  `IDTree` does not map).
- **Validator run** (2026-12-01): veraPDF 1.30.4 (the open-source PDF/A and PDF/UA validator,
  run from its own install outside the repository; not a dependency) found no failed rule on
  BIcraft's synthetic exports: a page with a text box, a column chart and a table plus a page
  with a two-level matrix, as PDF/UA-1 (`--flavour ua1`: 106 rules passed) and with `pdf_a` as
  PDF/A-2b (`--flavour 2b`) and PDF/UA-1; a page with a transparent image, a faded preview
  chart and a background image (transparency groups, soft masks), and the first page with
  visuals placed as images (the operation cap), each as PDF/A-2b and PDF/UA-1. veraPDF checks
  the machine-checkable requirements; PDF/UA's human checks (reading order and alt text that
  make sense) are not covered by it.

**Checking a PDF.** `bicraft_render::pdf_read::inspect` reads a PDF without other tools: the
header, the cross-reference table (every object listed is parsed at its offset), the page tree
and `Count`, each page's `MediaBox`, its fonts (embedded or not, with a `ToUnicode` map or not),
images drawn and the text extracted through the maps (forms followed), the text drawn outside
any marked content and whether marked content nests, the catalog's `Lang` and `MarkInfo`, the
outline (title, depth, page) and the structure tree (type, title, alt text, page and the text of
each element's marked content), with what does not hold together (an `MCID` the parent tree
does not map back to its element). It reads one cross-reference table or stream, with object streams, no
updates of a file, and is bounded
against hostile input (`pdf_tests.rs`, its fuzz loop over truncations and flipped bytes).

**Print** (`report.print`, File › Export › Print in the app): the pages picked as for Export to
PDF are written to a PDF, by default `<title>.pdf` in this user's own print folder (`bicraft-print` in the temporary folder; on Linux and macOS
`bicraft-print-<user id>`, closed to the other users, since 2026-12-31) (the
next free `<title> (n).pdf` when an earlier one is still open), and handed to the operating
system's default application for `.pdf` files (`explorer.exe` on Windows, `open` on macOS,
`xdg-open` elsewhere, no shell; `desktop_open.rs`), where the user prints it; BIcraft does not
drive a printer itself. On a server nothing is launched: the browser's app has the PDF written
in the workspace, fetches it, and prints it from a hidden frame with the browser's own print
(the download of the file when that fails). `dry_run` writes the file and opens nothing.
BIcraft's own design: no Desktop print behaviour was observed or copied.

**Measured** (2026-11-06, bundled fonts): the desktop tests' two-page fixture (a slicer, a card and
a column chart, then a card) is a 7.7 KB PDF; poppler's `pdftotext` (an independent reader)
extracts its titles, labels and values. The font subsets hold the glyphs used only.

**Not yet.** A PAC run (Windows only, not installed), a validator run on exports of real
reports, CFF faces subset (they are embedded whole), a print dialog of BIcraft's own (page setup,
printer choice), the page background image's tiling options beyond the PNG's, CJK text without
a CJK system font (drawn as boxes, as in the PNG; G43).

**Read by assistive tools** (2026-12-24, G604). Four synthetic reports of four pages (English, French, Arabic from
right to left, Japanese; charts, a card, a slicer, a gauge, a matrix, a table of 1,200 rows) before and
after "What a chart says":

| | English | French | Arabic | Japanese |
|---|---|---|---|---|
| File before (bytes) | 77,505 | 77,247 | 102,086 | 246,759 |
| File after | 49,489 | 49,442 | 74,227 | 219,381 |

The whole command took 142 ms before and 141 after (English; Japanese 150 and 150; medians of 15 alternated runs,
test build, 4 cores). veraPDF 1.30.4's library finds no failed rule in the four files as PDF/UA-1, nor as PDF/A-2b with `pdf_a`. pdf.js 6.5 reads
every element, alternative text, table and summary in order. poppler 24.02 copies the same text as before.

## Characters the bundled faces lack, in the app (2026-12-22)

G43, `crates/render/src/fallback.rs`. The app's pages use the bundled faces, so that the window and
the browser draw the same pixels. A character none of them has takes a face found when a text
first needs it, the same for the pages (`FontBook::with_fallback`) and for the app's own text
(`crates/ui/src/faces.rs`):

- **Drawing never waits.** `Fallback::face` answers from memory. A character it does not know is
  noted, drawn as a box, and looked for elsewhere: on the desktop by a thread that reads the fonts
  of `BICRAFT_FONT_DIRS`, then the system's folders (listed under "Fonts" above); in the browser by
  a request to the server ([webui.md](webui.md#characters-the-bundled-faces-lack-2026-12-22-g43)).
  Pages and text are drawn again when the answer comes. A report without such a character looks
  for nothing and keeps its pixels.
- **The choice.** One Chinese character is written differently in Chinese, Japanese and Korean. Such
  characters, kana and their punctuation take a face of the first language that writes with them
  among the model's culture and the app's language, then of simplified Chinese, Japanese,
  traditional Chinese and Korean, in that order. Hangul takes a Korean face; Thai, the scripts of
  India, Arabic and Hebrew have their own lists of families; then any upright face that has the
  character, the closest to the regular weight first.
- **Bounds.** 256 characters looked for at a time, font files of at most 64 MB, 96 MB of them held
  for the app. A face past the bound is not taken and its characters stay boxes.
- **Font files are hostile input.** Each is read whole once, every outline included, before it is
  used, and passed over when that fails; a panic of the reader is caught on the thread that
  searches, never met in the window's.
- **Without a face** the characters stay boxes, and the status line names some, once, with what to
  do.

`bicraft-cli render`, the images and the PDF keep the fixed order of families of "Text" above: they do
not choose by language. Bold and italic text in a found face is drawn in its regular weight.

**Scripts whose letters join, stack or reorder.** Within a run of one face, harfrust shapes the text
for the page, and for egui too: Arabic letters join, Thai and Devanagari marks and vowels take
their place, and a run of Hebrew or Arabic is laid from right to left.

### Text written from right to left (2026-12-22)

A line with Hebrew or Arabic in it is put in the order it is drawn by the Unicode bidirectional
algorithm ([UAX #9](https://www.unicode.org/reports/tr9/), `unicode-bidi`; `crates/render/src/bidi.rs`),
on the pages, in the images and in the PDF: `shape_line` (`crates/render/src/fonts.rs`) takes the runs of
one direction from left to right, cuts each by face and tells harfrust the direction, which turns
the brackets. Any other line is shaped as before.

- **Direction (2026-12-31).** In a visual that reads from left to right, every text is laid out from the left, whatever its first
  letter, as Power BI Desktop does ([reading-direction.md](../formats/reading-direction.md#texts-of-several-scripts); `in_unturned`): «מכירות (Sales)»
  has Sales at its right end. In one that reads from right to left ([right-to-left.md](../dev/right-to-left.md)), a text reads from right to
  left when its first letter does, which readers of these languages expect.
- **Lines.** Text is measured, wrapped and cut with an ellipsis as it is read. A line cut from a paragraph keeps
  the paragraph's direction: it starts with an invisible direction mark when it would read the
  other way alone (`line_of`).
- **Signs and amounts (2026-12-24).** The sign of a number stays at its left (`-1.50 ج.م.`): the algorithm alone
  takes it for punctuation and puts it after the digits, which CLDR's patterns avoid with an invisible mark
  (`signs`). In a visual that reads from right to left, a text of several parts without a letter (`1,234.50 ₪`,
  `10 - 20`) is read from the right too (`in_turned`).
- **Text boxes.** A line of several styles is ordered as one (`reordered_line`, `crates/render/src/bodies.rs`), and
  its parts are written in reading order.

What is left is in [G254](../gaps-open.md#g254-text-written-from-right-to-left-is-not-reordered-2026-12-22).

## Decomposition tree (2026-11-04)

`decompositionTreeVisual` is drawn from the snapshot's `data.decomp` (the engine evaluates the
root, then each level the visual's expansion state shows: docs/history/view-snapshot.md, "Decomposition
trees"), with the geometry, colours and rules measured in Power BI Desktop 2.159 as a black box
([formats/decomposition-tree-bb.md](../formats/decomposition-tree-bb.md)): the root bar labelled
with the measure, one column per level with its header (field name, accent underline, remove
cross, the selected member as subtitle, the AI lightbulb on "High value" / "Low value" levels),
bars proportional to the level's largest value (or the parent's or the root's,
`dataBars.dataBarScalingType`), member and value labels (members on the path in bold, their bar
outlined), curved connectors from the parent (the selected one 1.5 px in the accent colour, the
others light grey; `tree.connectorType: round`), scroll arrows on a level longer than the bars
that fit (the selected member kept in the middle of the window), and the "+" right of the last
level's bars. Options read: `tree` (`density`, `barsPerLevel`, `accentColor`,
`connectorDefaultColor`, `connectorType`), `dataBars` (colours, scaling, `dataBarWidthPercent`),
`dataLabels` and `categoryLabels` (font, colour, size, display units, precision), `levelHeader`
(fonts, colours, background, `showSubtitles`), `analysis` (`aiEnabled`, `aiMode`).

`bicraft_render::decomp::layout` gives the positions (level x, window, bar centres and lengths);
the oracle test compares them with Desktop's.

**Oracle.** `cargo xtask oracle-gen decomp DIR` writes 23 trees, one per page (root only, one and
several levels, a selected path, "High value" saved with the wrong field, "Low value" from the
root, a selected member below the bars shown, a sort by the measure, a ratio measure with a
blank member, a slicer and a visual filter, sparse and dense, round connectors, bars scaled to
the parent, values in thousands, relative AI mode, two AI levels, levels in another order than
the fields, heights from 300 to 700 px, a visual narrower than its levels);
`oracles/decomposition-tree-oracle/record.ps1 -Dir DIR` reads what Desktop draws (Desktop lock, its own
instance, closed when done); `oracle-gen decomp DIR collect` writes
`testsupport/decomp_oracle/corpus.json` (values parsed from Desktop's text, positions in report
pixels; no Desktop UI string). `cargo test -p xtask decomp` (Linux too) builds the same report,
takes the snapshot and compares, tree by tree: the root value, the levels and their fields, the
AI levels, each level's window (members, values, order), the selected path, the level x, bar
centres and bar lengths (1.5 px). Result: see the progress log of 2026-11-04 in docs/history/roadmap-log.md.

**A filter on a measure (2026-12-29, G1134).** It is on the groups of all the Explain-by columns, as in a table of them, and the
root is the total of the groups it keeps, whatever levels are shown: Power BI Desktop 2.161.851.0 wrote 610 at the root of a tree of
`Amount sold` by kind, then name, under `Amount sold > 100`, where everything is 824. When there are more groups than a total can be
filtered by, the root has no value and the visual says why. The members keep the condition on their own value: Desktop's were not seen.

**Hit map.** A bar on the selected path sends `select` with its path (`{c, v}` per level: the
other visuals are highlighted or filtered as by any data point); another bar sends
`decomp_path` (the path moves there, levels below evaluated again); the "+" opens a
`decomp_expand` popup whose `items` carry their own `view.interact` actions ("High value",
"Low value", the free fields); the header's cross sends `decomp_collapse`. In the source tree,
the bars off the selected node's path are drawn at 40 %; a highlighted tree draws each bar at
40 % with its highlighted part opaque. The live viewer's `page.html` does not draw from the
renderer: it still shows the tree as a labelled box (the egui UI replaces it, docs/history/webui.md).

**Scrolling and Collapse (2026-11-26, G34).** A level's scroll arrows send `decomp_scroll`
with the window before or after the one shown (the size of the window: Desktop 2.161.732.0's
step: a full window per click, kept inside the level); a selected member scrolled out of the window keeps the levels below it,
hung from the end of the bar area it went past. A tree wider than the visual gets an arrow on
each side it is cut (BIcraft's own: Desktop clips it, D21, and scrolls in a way not recorded),
which scroll it by one level (`decomp_scroll {shift}`; the last level always stays); regions
scrolled out of the body are not clickable. `tree.defaultClickAction: toggle` (the public theme
schema's "Collapse": a click on an intermediate member of the selected path collapses the tree)
makes a click on a path member with a level below it send `decomp_collapse` of that level; the
last level's path member still selects. In the egui UI, the "+", the header crosses and the
arrows are also labelled buttons over the page (`crates/ui/src/decomp_ui.rs`: "Add a level
under North", "Remove the level Region", "Scroll Region down", "Scroll the tree right"),
reached with Tab and pressed with Enter or Space; the "+" opens the "Expand by" popup ("High
value", "Low value", the fields left; the first item focused, Escape closes it).

**Negative bars, axis range, tooltips (2026-12-17, Desktop 2.161.732.0, G34).** Fourteen trees
of ours (X01–X14, [formats/decomposition-tree-bb.md](../formats/decomposition-tree-bb.md#tests),
values in `crates/render/tests/desktop/decomp_tree.json`) drawn as Desktop did: a level holding
a negative value grows its bars both ways from the middle, the largest absolute value filling
half the bar, negative bars in the theme's second colour (#12239E) unless `negativeBarColor` is
set (`NodeBox::from`); `dataBars.axisStart` / `axisEnd` fill a bar over that range, the root
included; a bar's tooltip lists the Tooltips fields (measures and aggregations, evaluated per
member by the engine) after the member and the analysed measure. The window of a long level
with no selected member and the scroll step agree with the eleven windows and twenty clicks
recorded.

**2.161 geometry, windows, measure colours (2026-12-17, Desktop 2.161.732.0, G34).** D01–D23
recorded again on 2.161.732.0 with ten new trees (D24–D33; `testsupport/decomp_oracle/corpus.json`,
the 2.159.1231.0 recording kept as `corpus-2.159.json`, whose values are still compared). BIcraft
now draws 2.161's geometry, which the corpus test checks bar by bar: bars 10 px thick and 62 px
apart (49.6 dense, 74.4 sparse), centred on `(body + 16.2) / 2`, the bars that fit
`(body − 125) / 62`, a body under 341 px laid out as if 341 px high, the tree element 8.6 px into
the body, the level headers 9.8 px lower than 2.159's, the up arrow 27 px above the first bar's
centre and the down arrow 60 px below the last (at 300 px high, below the visual's edge: D18,
D33). A long level with no selected member ends its window at the tenth member, or four before
its last when that comes first (15, 28 and 42 members: D29–D32; 14 members end at both). Bars
scaled to the parent or the root under a negative level (D24, D25), and an axis range around
zero (D26, −5 000 to 15 000: zero a quarter into the bar, each bar from zero to its value, both
kept inside the range, the root too) match. A measure on `dataBars.positiveBarColor` (D27) is
evaluated at the tree's total, the one colour Desktop drew every positive bar and the root in
(the engine's bound values, `Slot::DecompBarColor`). Column tooltip fields (D28: the sum of Cost
and the first Category) are evaluated per member as Desktop listed them.

A text column's Min and Max are named its first and last since 2026-12-17: Desktop 2.161.732.0
(French UI) named a column chart's tooltip fields over a text column "Premier Product" and
"Dernier Product" (Min, Max) and "Nombre de Product" (both counts), over a number column "Min de
Qty", "Max de Qty" and "Nombre de Qty"; BIcraft writes "First Product" and "Last Product" in
English and Desktop's words in French (`ui_lang::UiLanguage::aggregation`, the column's type from
the model in the snapshot; `a_text_columns_min_and_max_are_its_first_and_last`).

A tree wider than its visual (2026-12-17, Desktop 2.161.732.0, seven saved trees of two to five
levels, 300 to 1,000 px wide): Desktop keeps every level at its 185.25 px pitch and cuts the tree
at the visual's right edge, with no scroll bar or arrow, and neither a sideways wheel nor
Shift+wheel moved it. BIcraft clips the same way; its sideways arrows are its own reader control.
Whether Desktop pans the tree when a level is added by hand was not observed.

**Left.** The lightbulb and cross are drawn shapes, not Desktop's icon font.

## Maps (2026-11-20)

`crates/render/src/maps.rs` draws map visuals offline ([formats/maps.md](../formats/maps.md)): maps,
filled maps and Azure Maps on a Web Mercator base map of Natural Earth's 1:110m country outlines
(public domain, bundled in `crates/render/geo/`, read by `crates/render/src/geo.rs`; 41 KB):
the sea a tint of the first data colour, land near the page background, borders between, all
from the theme's text and background, so light and dark both work; no tiles, a "Made with
Natural Earth" mark. Since 2026-11-24 (the open basemap, by the maintainers' decision), a view
under 90° of longitude takes Natural Earth's 1:50m countries and lakes
(`crates/render/geo/ne_50m_basemap.bin`, 286 KB), and under 70° also the admin-1 boundaries and
city names (golden pages `maps.png` and `maps-dark.png`). The view fits the data (15 % around
bubbles at Latitude and Longitude or at cities, 5 % around the main land of the countries and
regions named). Since 2026-12-23 locations are countries, regions or states
(`crates/render/geo/ne_10m_regions.bin`, 1.2 MB, `regions.rs`), Natural Earth's 7,342 towns of 1:10m
(`ne_10m_places.bin`, 236 KB, `towns.rs`) or continents (`continents.rs`), chosen by the
column's data category, the columns beside it and the column's other names
(`places.rs`, [the rules](../formats/maps.md#which-place-a-name-means)): bubbles, or on a filled map the
country or region filled with its Legend colour (else the first data colour). The locations not
found or to check are counted at the bottom left, named in the count's tooltip and in the render
note; a map without any place found is a placeholder. A shape map's
custom TopoJSON or GeoJSON map (the snapshot's `shape_map`; Zoom › Auto zoom fits the areas with
data) is drawn as projected areas coloured by Legend with a legend, else in one colour (Color
saturation alone does not shade them, as in Desktop 2.159.1231.0). Bubbles
are circle hits and areas polygon hits (`HitShape::Polygon`, even-odd); both select their
location. Drawing only: the outlines and the placing of countries write nothing to the file.

## Ribbon chart (2026-11-20)

`crates/render/src/ribbon.rs`: per category a column whose segments are stacked by rank (the
largest value on top, Learn: "the ribbon for the highest rank is always displayed on top"), and
between adjacent columns one band per series joining its two segments. Learn's Ribbons options
are read from the snapshot's `format.ribbon` (`ribbonBands`, `layout.ribbonGapSize`): Spacing
(`gap`, a percentage of the tallest column between the segments of a column), Match series
colour (off: grey bands, or the band colour set), Transparency (30 by default), Border (dark
edges along the top and bottom of each band, off by default; its colour, width, transparency,
or the band's colour darkened). Total labels (`format.totals`, `totals.show`) write each
column's total above it with their display units, decimals, size and colour. Each segment is a
rectangle hit with the point's tooltip and selects its category and series (cross-filter or
highlight of the page); a selection fades the other segments and the bands whose two ends are
both left out. Not compared with Desktop: the band border colour, the label placement of totals
and the bands' hover (Desktop's tooltip over a band is not documented).

## Highlights in ribbon charts, combo lines and pies

Observed in Power BI Desktop 2.161.851.0 (Store, French UI) on 2026-12-18, on a synthetic report
built by `bicraft-cli run` (corpus `crates/engine/tests/desktop/highlights_g29.json`,
[interaction-oracle.md](../dev/interaction-oracle.md#matrix-cells-scatter-points-bookmark-options)): a
click on a matrix cell, a scatter point or a table row highlights the other visuals of the page,
read from Desktop's drawing (marks, overlays, ribbon paths, line points' accessible names, labels,
screenshots).

- **Pie.** A highlighted slice is drawn at 40 % and its highlighted share opaque as that share of
  the slice's **area**, from the centre (Lyon, 2001 of 2201: the whole slice dark but a thin faded
  ring at its edge; 200 of 2201: a small dark sector at the centre). BIcraft already drew it so.
  The labels show the **highlighted value** and its share of the **whole pie's** total
  (`0,2K (6%)` for 200 of 3333), and only `(0%)` on a slice of which nothing is highlighted.
  BIcraft drew the full values; since 2026-12-18 it writes the highlighted ones
  (`parts.rs`, `slice_text`). Desktop wrote every label of that pie in one display unit, the
  thousands of its largest slice (`2K`, `0,2K`, `0,01K` for 2 001, 200 and 10 of a pie whose
  largest slice is 2 201), where BIcraft picked each label's unit from its own value (`200`,
  `10`); since 2026-12-19 a pie's labels in auto display units take its largest slice's unit
  (`fmt::fmt_label_in`, G196).
- **Ribbon chart.** Each segment is drawn at 40 % and its highlighted part opaque from the
  segment's axis side (a highlight rectangle over the segment); the full ribbons are not drawn,
  and a ribbon (at the ribbons' own 70 % opacity) joins only the highlighted parts of one series
  in two consecutive columns, when both are not blank (FR 200 at month 2 to FR 10 at month 3;
  nothing from a highlighted part to a column where that series has none). BIcraft drew the
  segments and ribbons whole; since 2026-12-18 it draws them so (`ribbon.rs`). Its value axis,
  over a tallest column of 2 020, had its last tick at 2K, where BIcraft's ended at 4K (the
  hidden axis' round-up to the next nice tick); since 2026-12-19 the drawn axis (Fluent 2) takes a
  column chart's scale (`axes::scale`), whose last tick is 2K (G196).
- **Line of a combo chart.** The columns are highlighted as a column chart's. The line is drawn
  through the **highlighted values only** (its points' accessible names give them), on a
  secondary axis of those values (ticks 2 and 3 for the values 3 and 2), passing over the
  categories with no highlighted value (months 1 and 4 joined straight); one value is a lone
  point. Nothing of the full line is drawn. BIcraft drew the full line; since 2026-12-18 a
  highlighted combo's lines take the highlighted values, their tooltips and labels too
  (`charts.rs`, `line_chart`). BIcraft's secondary axis over 2 to 3 has ticks 2,0 / 2,5 / 3,0
  where Desktop wrote 2 and 3, and over 1 to 4 ticks 2 and 4 where Desktop wrote 0, 2 and 4. On
  the combos of the next section, highlighted from a column chart, Desktop ticked 2 to 3 by 0,5
  and 1 to 4 by 2 (by 1 on a taller plot), as BIcraft does since 2026-12-19; this page's readings
  (a combo on a whole-number month axis, highlighted from a scatter point, its primary domain
  changing from 0–3 000 to 0–4 000 with the click) stay open (G196). With a legend the line takes the values that the
  engine gives for each category under the click (`data.line_highlights`, G1180, 2026-12-29: it was lost before), and the
  HTML viewer's page draws every highlighted combo so.

Test: `highlighted_ribbons_combo_lines_and_pie_labels_draw_as_desktop`
(`crates/engine/tests/report/interact_g29_highlights_tests.rs`): BIcraft's line points, ribbon
gaps, segment tops, the ribbon's last value tick and the pie's whole labels against Desktop's for
the recorded clicks.

## Secondary value axis

Observed in Power BI Desktop 2.161.851.0 (Store, French UI, Fluent 2) on 2026-12-19, on
synthetic reports built by `bicraft-cli run` and saved as PBIX files: 281 line and clustered
column combo charts, 300 px wide and 180 to 700 px tall, with columns of 300 000 to 900 000 and
line values over 98 ranges (decimal and whole numbers, negative, one value, all equal), plus 16
combos highlighted from a column chart's click (corpus
`crates/engine/tests/desktop/combo_secondary_g196.json`; the ticks read from Desktop's page DOM
with `oracles/render-oracle/ticks.mjs` and `highlight-ticks.mjs`). Desktop draws the plot 42,
67–69, 130, 185, 265–267 and 495–555 px tall in visuals 180, 220, 280, 340, 420 and 700 px tall.

- **Independent of the columns.** The same line values gave the same secondary ticks over
  columns of 120 000 to 340 000 as over 300 000 to 900 000, and whole numbers tick as decimals
  do (2 to 3: 2 / 2,5 / 3), but for one span (below).
- **Domain.** The data range made nice twice with d3's step for 3.2 intervals: 2–9 gives 2–10,
  95–140 gives 80–140, −3–5 gives −5–10, 150–900 gives 0–1 000. One value `v` (or all equal) is
  first widened by a fifth of itself (7: 5–9, 120: 80–160, 0,5: 0,4–0,6), 0 to −1–1.
- **Plots under 150 px.** Ticks by d3's step for 2 intervals of the domain, one notch finer (5
  to 2, 2 to 1, 1 to 0,5) when that leaves a single tick. An end tick that sits on the domain's
  end half a step or more from the data is dropped, and that end pulled in to the data made
  nice by half the step, as long as two ticks remain: 95–140 ticks 100, 120, 140 on 90–140;
  2–7 ticks 2, 4, 6 on 2–7; 20–70 ticks 20, 40, 60.
- **Plots from 150 to 300 px.** Ticks by d3's step for 3.2 intervals, one notch coarser when
  an end tick on the domain's end is half a step or more from the data (2–9: 5 and 10; 2–9,5:
  2 to 10 by 2) or when the domain crosses zero in three steps (−0,4–0,9: 0 and 1; −4–9: 0 and
  10), and the coarser step still gives two ticks (2–7 keeps 2 to 8 by 2).
- **Highlights.** A column chart's click redraws the secondary axis by the same rule over the
  highlighted values only (2–3: 2 / 2,5 / 3; 1–4: 2 and 4, then 1 to 4 by 1 on the taller
  plot); the primary axis does not change.
- **BIcraft.** `axes::secondary`, used by `line_chart`'s `right_ticks` (combo charts and lines on
  a secondary axis); before 2026-12-19 the secondary axis took the primary's `axes::scale`. It
  gives Desktop's ticks on 256 of the 261 recorded axes under 300 px and on every highlighted
  one. Plots of 300 px and more take the primary's rule (Desktop ticked 2–9 by 1 and −0,4–0,9 by
  0,2 there), over one value widened by a fifth as on the shorter ones since 2026-12-23: 15 of the
  20 axes recorded at 525 px, 11 before. Not changed: an axis with a set start, end or log scale.
- **Left (G196).** At 525 px, 95–140 and 120 alone tick by 20 in Desktop where BIcraft ticks by 10,
  and −0,2–0,9 by 0,5 where it ticks by 0,2. Whole numbers 4 to 6 tick by 1 where the same decimals tick by 0,5; one value
  of −3 gave −3,01 / −3 / −2,99; −0,45–0,95 on a 267 px plot took the domain −1–1 by 0,5.
- **Test.** `combo_secondary_axes_tick_as_desktop_drew_them`
  (`crates/engine/tests/report/combo_secondary_axis_tests.rs`) rebuilds the corpus' reports and
  compares the secondary ticks BIcraft draws on every recorded axis under 300 px, before and
  after the column chart's click.

## Continuous date axes (2026-11-24)

`crates/render/src/timeaxis.rs`. Power BI's category axis type (`categoryAxis.axisType`, the
snapshot's `format.x_axis.axis_type`: `Scalar` continuous, `Categorical`) chooses between one
band per category and a time scale. Column, bar (stacked and 100 % too), line, area and combo
charts on a single date or date-time category column use the time scale unless the axis is set
`Categorical`; an axis expanded down a hierarchy (several category levels, concatenated labels)
stays categorical, and so does a category with fewer than two different dates or a value that is
not a date. Power BI Desktop 2.159.1231.0 drew a column chart on a `General Date` column on such
an axis (French, 2026-11-24, "General Date" above); the label texts, the eight-label limit and
the room between labels below follow the same Desktop's drawings of daily, hourly, monthly and
quarterly data ("Seen in Desktop" below); the list of steps is BIcraft's.

- *Positions.* Each category sits at its date, proportional to time. Columns: the first and
  last stop half a pixel inside the plot (13 px short of the right edge), every column as wide as
  the smallest gap between two dates less the inner padding (20 % by default; on monthly data
  this is February's share of the mean month, the 0.92 measured on Desktop 2.158). Lines and
  areas without columns: points from 10.5 px inside each end, joined in time order whatever the
  order of the rows. Combo charts put their line points over the columns' centres. Horizontal
  bars run down the plot, the earliest date on top. A time axis never scrolls.
- *Ticks.* The finest round step that gives at most eight labels, each with the room of its
  width plus half a font size and at least six font sizes (a line and a half between horizontal
  bars' labels), ticks inside the data's range: 1, 5, 15 or 30 minutes, 1, 3, 6 or 12 hours,
  1 or 2 days (every other day of the month), weeks (Sundays, as d3), 1, 2, 3 or 6 months (the
  first of the month), then 1, 2, 5, 10… years. Steps finer than the data's smallest gap are not
  used; a step with fewer than two ticks in the range labels the first and last dates instead.
  Labels: years "2025", months "Jan 2025" (the culture's short month name), days "Jan 5" /
  "5 janv." (in the culture's day–month order) whatever the column's format string; when some
  date has a time, hour and day ticks carry the day and the culture's short time
  ("5 janv. 12:00", midnight included). Gridlines stay on the value axis only.
- *Interactions.* Hit regions are the drawn columns, bars and points, so clicks, tooltips and
  selections work as on a categorical axis; trend lines are fitted against time.
- *Tests.* `timeaxis_tests` (positions, widths, hits, categorical override, time order, ticks in
  en-US and fr-FR, an expanded hierarchy, a combo, hostile dates) and `timeaxis::tests`; golden
  `dates.png` (columns on irregular days and the same set `Categorical`, a line from unsorted
  rows, an area over hours, horizontal bars over quarters, a combo). `charts.png` changed by up
  to a pixel and a half: its monthly line now follows the months' lengths.
- *Seen in Desktop.* Power BI Desktop 2.159.1231.0 (Store edition, French UI, 2026-11-24) drew
  line and column charts `bicraft-cli` wrote, 170 to 1,200 px wide, on 20 days, 60 days,
  72 hours, 12 and 36 months and 12 quarters, in General Date, Long Date and short date formats.
  Its tick texts: "4 janv." for days whatever the format, "janv. 2025" for months, "2025" for
  years, "1 mars 00:00" for hours (the day always, midnight too; no time on midnight-only data).
  Never more than eight labels, so a wider chart takes a coarser step (60 days at 1,200 px:
  months; 72 hours at 600 and 1,200 px: six hours; 36 months: six months); six-hour labels 66 px
  apart and yearly labels 69 px apart were kept, six-month labels 59 px apart were not. A
  `Categorical` axis on Long Date values turns its long labels and ends them with an ellipsis.
  `timeaxis_tests` `date_ticks_follow_desktop` holds the steps and texts of these charts (seen
  failing first); `charts.png` and `dates.png` were blessed again (the monthly line now
  quarterly, hour ticks with their day, no tick past the last date).
- *Left.* At 240 px Desktop labelled 20 days by their first and last dates only, where BIcraft
  labels weeks. In the same charts Desktop's line value axes did not start at zero (data from 10
  to 59: ticks 20, 40, 60 on a domain from about 8), on continuous and categorical axes alike,
  unlike the rule "line axes start at zero when the data are mostly positive" above: not changed
  until measured on more charts. With an axis `start` / `end`, date ticks run within those
  bounds (not seen in Desktop). Numbers, the axis `start` / `end` and the HTML viewer: next
  section; the viewer's date ticks keep the earlier steps and texts (2.3 font sizes apart, no
  eight-label limit, days in the column's format).

## Continuous numeric axes, axis start and end (2026-11-24)

Same module, same rules as dates, for numbers: Power BI's default type for a numeric category
field is continuous, as for dates (BIcraft's understanding of Desktop's behaviour; not yet
compared with a Desktop drawing).

- *Which axes.* A single category column whose data type is a number (`int64`, `double`,
  `decimal`, `currency`…, a model column, not a measure) is continuous unless the axis is set
  `Categorical`. It stays categorical when a value is blank or not a number, when the axis is
  expanded down a hierarchy, and when the visual has a drill hierarchy (the snapshot's `drill`):
  a level such as an auto date/time `Year` or `Day` is a number column that is categorical in
  Power BI (BIcraft's reading, not measured). Text columns holding digits stay categorical.
- *Positions.* As on a date axis: each category at its value, columns as wide as the smallest
  gap less the inner padding, lines and areas 10.5 px inside the ends and joined in value order,
  combos over the columns' centres, horizontal bars down the plot from the smallest value.
- *Ticks.* The finest step of 1, 2 or 5 × 10ⁿ whose labels keep 2.3 font sizes apart (a line and
  a half between horizontal bars' labels), at least 1 on a whole-number column, at the round
  multiples within the axis. Labels are written with the column's format string as its values
  are elsewhere (a whole-number column without one: "2018", no grouping); a decimal column
  without a format string takes the value axis' writing (the fewest decimals that write every
  tick, auto display units, or the axis' `labelDisplayUnits`).
- *Start and end.* `categoryAxis.start` / `end` (snapshot `x_axis.min` / `max`) of a continuous
  axis, numeric or date, extend it beyond the data and drop the categories outside it, which are
  then neither drawn nor hit. A date bound is read from an ISO text (the engine writes a
  `datetime'2026-01-01T00:00:00'` literal as its text), an OLE serial, or milliseconds since 1970
  (a number above 10⁸); how Desktop saves a date bound has not been observed, hence the three
  readings. A `start` not before `end` is ignored, both ends. Categorical axes ignore them.
- *HTML viewer.* The live viewer (`crates/view/src/page.html`, `contAxis`, `contTicks`) draws
  its own axes and now follows the same rules for dates and numbers: positions at the values,
  the same tick steps and label forms, `start` / `end`, trend lines against the values, lines in
  value order; its former evenly spaced date bands and skipped labels are gone. Its day labels
  go through its own date formatting (`fmtCell`), so texts may differ slightly from the PNG's.
- *Ribbon chart.* `ribbon.rs` keeps its own positions: dates proportional when every category
  is a date in increasing order, else even, numbers even. The ribbon joins each column to the
  next by rank, a categorical construction, and whether Desktop offers a continuous type on a
  ribbon chart has not been observed (the report theme schema lists `axisType` for every
  cartesian visual alike), so it is left as it was.
- *Tests.* `numaxis_tests` (positions, widths and hits on numbers, the categorical fallbacks,
  format-string ticks and value order, `start` / `end` on number and date axes, hostile numbers),
  the engine's `literals_and_shades` (`datetime'…'`), the viewer's static
  `continuous_axes_follow_the_renderer`; golden `numbers.png` (columns on irregular whole numbers
  and the same set `Categorical`, a line on formatted decimals from unsorted rows, an area widened
  by `start` / `end` with the last value dropped, horizontal bars on years, a date line cut to
  January). No existing golden changed.
- *Left.* Desktop's numeric tick steps and texts are not measured; the viewer's behaviour is
  checked by its static tests and a Node run of its axis functions, not by `cargo xtask
  webcheck` (its fixture has no continuous axis); the ribbon chart as above.

## Continuous axes past their points (2026-12-20, #35)

`crates/render/src/sampling.rs`, `visual_rows::Range` (`crates/engine`). A continuous axis
(dates, or numbers not set `Categorical`) is not scrolled: Power BI draws its whole range with
fewer points. Before, a line, area, column or combo chart over such an axis drew the first 400
categories of the snapshot's rows (1,000 at most), so the axis stopped there.

- *What Microsoft Learn states.* "High-density line sampling in Power BI" (read 2026-12-20,
  updated 2026-11-20): the sampling applies to line and area charts over a continuous x-axis; a
  visual shows at most 3,500 points whatever the number of series, a series at least 350, and at
  most 60 series; past the limit the points are binned, series by series, and each bin is shown
  by two points, its lowest and its highest value, so that the highs and lows (outliers) are kept;
  how many bins there are is not given ("as many as possible", refined in turn), nor whether the
  first and last points are kept. Values that are neither numbers nor dates fall back to an older
  sampling the page does not detail.
- *What BIcraft does.* The rule above, with its own choices where Learn is silent:
  `continuous_keep` sorts the categories in the axis' order and cuts them into bins of equal
  numbers of categories, as many as two points per line (a series of a value field) and bin, and
  the two ends, allow within 3,500 points (`MAX_POINTS`): with one line, 1,749 bins. In each bin
  it keeps the categories that hold a line's lowest and highest value, and the first and last
  categories of the axis, so the axis spans every category. A category kept keeps every row of
  its (every series, every value), unlike Learn's series-by-series bins: the lines and stacks stay
  whole at every point drawn. Since 2026-12-21 the bound counts a category once per legend
  series, not once per value field, as Desktop drew it (below), and the bins are the most whose
  categories kept stay within it (at least as many as two categories a line and bin allow): three
  value fields keep close to 3,500 categories (about 1,166 before), three legend series up to
  1,166 categories each. Columns over a continuous axis are reduced the same way.
- *Where.* The engine reduces the whole result (up to 5,000,000 rows, kept for windows as a
  table's): `visual.rows` on such a chart answers its whole range whatever the offset asked
  (`data.categories`: `all` = `count` the categories kept, `sampled` the whole result's). Since
  2026-12-21 (G212) the points are chosen while the result is evaluated, from its sorted rows
  before they are written as JSON (`preview::finish_data`, `PreviewLimits::reduce`), and the
  result kept for the next windows holds those rows only; the same rule (`keep_points`) then
  gives the same rows as choosing them once every row is written, which a chart with visual
  calculations, "Show value as" or anomaly detection still does (they read every row). Since
  G212's second step a line of sums, minimums, maximums, counts or averages of the axis' own
  table (or of a table related to it many-to-one), one axis column and at most one legend,
  sorted by its axis, takes its points straight from the column store's codes
  (`preview_axis_codes.rs`): each row's value goes to a slot of its axis (and legend) code, the
  axis' values are sorted once each (not at all when the dictionary is sorted), and only the rows
  of the points kept are made; anything else (a sort by a value, other aggregations, two axis
  values written alike, conditional formatting, measure filters…) is chosen from the rows as
  before, and the Performance analyzer's detail of the `visual.rows` evaluation (`cause:
  "window"`) says which (`continuous_axis`: `points_from` `codes` or `rows`, and why). The app
  reads it at once when the snapshot's rows are truncated, as for other charts
  (`crates/ui/src/visual_rows.rs`), and the renderer draws every category of that window
  (`CatWindow::sampled`, up to 3,500). Without a window (an export, or the snapshot's rows not
  truncated) the chart draws every category the snapshot gives, up to 1,000, no longer 400.
  Since 2026-12-21 an export reads the same window ("Exports drawn as on screen" below).
- *Tests.* `a_line_over_a_continuous_axis_draws_its_whole_range_from_its_reduced_points`
  (`crates/render/src/tests.rs`: the last point and a spike drawn, at most 3,500 points),
  `a_line_over_a_continuous_axis_gives_its_whole_range_reduced` (`visual_rows_tests.rs`),
  `a_line_over_a_date_axis_draws_its_whole_range` (`visual_rows_ui_tests.rs`);
  `a_continuous_axis_reduced_while_evaluated_draws_the_points_reduced_once_written` (the
  points chosen while evaluated equal those chosen once written: three series, blanks, a spike,
  a date and a number axis) and `the_points_kept_are_those_of_the_plain_rule_whatever_the_rows_order`
  (`sampling.rs`: the rule against a plain writing of it, rows in order, reversed, shuffled);
  `a_continuous_axis_reduced_from_its_codes_draws_the_points_of_the_evaluated_rows` (the points
  from the codes equal those from the evaluated rows: legend series and several values, blanks,
  ties, a spike, date and number axes, an axis reached through a relationship with keys it does
  not hold, a filter, the axis sorted down; a median and a sort by value fall back, reason
  given).
- *Left.* Compared with Desktop on 2026-12-21 ("What Desktop drew of overflowing visuals"
  below); its tooltips over a reduced line are not.

## Small multiples and expanded axes past the snapshot (2026-12-21, #35)

`small_multiples` (`crates/render/src/lib.rs`), `visual_rows::cut_multiples` and `cut_chart`
(`crates/engine`). Before, a chart split into small multiples drew the first 36 multiples among
the snapshot's rows (1,000 at most) and nothing past them; a chart whose axis is expanded down
several levels drew the categories of the snapshot's rows, its scroll bar ending there.

- *Small multiples.* The grid orders the multiples by their values (`multiple_ranks`: blanks
  first, numbers by value, text by its characters, as before) and shows as many as fit: its
  rows × columns when set, else up to 36 laid out as before. Past them it scrolls by rows of
  panels, from the reader's position (`RenderOptions::scroll`, counted in multiples, always the
  first of a row): a scroll bar at the grid's right, as thick as a chart's category bar
  (`axes::SCROLL`), its `scroll_view` region in unit `multiples` with `per`, the multiples one
  step moves (the grid's columns), so the app's arrows move a row, Page Up / Page Down a screen,
  and the thumb, track and wheel go by rows (`crates/ui/src/visual_scroll.rs`). A panel no longer
  scrolls its own categories: the grid holds the visual's position. Past the snapshot's rows the
  engine cuts windows of multiples from the visual's whole result (`visual.rows`,
  `data.multiples`: `all`, `offset`, `count`; every row of each panel, at most 5,000 rows a
  window), numbered with the renderer's own `multiple_ranks`; the app reads the window from 12
  multiples above the first in view (`crates/ui/src/visual_rows.rs`). The value axis the panels
  share spans the panels in view. Desktop's grid scroll bar, its step and how many panels it
  lays out by default are not observed (BIcraft's choices).
- *Axes expanded several levels.* The renderer labels each category with its values at every
  level joined ("Drilled visuals and matrix expansion" below), so a window keeps every level's
  label whatever its edge cuts. The engine numbers such a chart's categories by their values at
  every level shown (up to four, as the renderer), in order of first appearance, and cuts its
  windows as a one-level chart's; such an axis is categorical. A waterfall expanded several
  levels keeps the snapshot's categories (the renderer draws no breakdown for it).
- *Tests.* `small_multiples_scroll_through_500_multiples_to_the_last` (`crates/render/src/tests.rs`),
  `windows_read_a_charts_small_multiples_past_the_snapshots`,
  `windows_read_an_axis_expanded_two_levels_past_the_snapshots` (`visual_rows_tests.rs`),
  `a_charts_500_small_multiples_scroll_to_the_last` (`visual_rows_ui_tests.rs`).
- *HTML viewer.* Since 2026-12-21 `page.html` (`smallMultiples`) lays its grid the same way:
  the multiples in their values' order, its rows × columns (else up to 36), a scroll bar at the
  grid's right moving by rows of panels (`scBar` with `per`, unit `multiples`, the app's label),
  and past the snapshot's rows the window the view's `rows` interaction gives (`visual.rows`,
  from 12 multiples above the first in view), the panels not read yet blank until they come.
  Before, it drew the first 36 multiples among the snapshot's rows in order of appearance.
- *Left.* A panel too small for its plot
  draws only its title, as before this lot (seen at 103 × 48 px with value labels up to
  "1,000"); the scroll bar takes 9 px of the grid's width.

## Exports drawn as on screen (2026-12-21, #35)

`crates/engine/src/export_windows.rs`, `bicraft_render::further`. The rule: **a visual exported
is drawn as it is shown on screen, from the reader's scroll position**. An export from the app
(Export to PNG, Export to PDF, Print, on the desktop or as a viewer of a server) sends the
reader's positions (`scroll`: `{visual name: first item shown}`); an export without them
(`report.render`, `report.export_pdf`, `bicraft-cli render`, `export-pdf`) draws each visual
from its first item, as a page opened in the app shows it.

Before, `report.render` and `report.export_pdf` drew only the snapshot's rows of each visual
(1,000) and no scroll position. Audit, by visual, of what each export showed and shows now:

| Visual (result past the snapshot's rows) | Before | Now |
|---|---|---|
| Table, multi-row card, slicer | its first rows; the scroll bar's range the snapshot's 1,000 rows | from the reader's row; past the snapshot's rows the window `visual.rows` reads; the bar's range the whole result |
| Matrix with row fields | its first body rows of the snapshot's | from the reader's body row, the window of body rows; the range every body row |
| Column, bar, combo, line or area chart, waterfall with a breakdown (categorical axis) | the snapshot's first categories; the range 1,000 categories | from the reader's category (a waterfall's step); the range every category |
| Line, area, column or combo chart over a continuous axis | the snapshot's first 1,000 categories, the axis stopping there | the whole range from its points reduced to at most 3,500, as the canvas draws it |
| Small multiples | the first panels among the snapshot's rows | from the reader's row of panels, the window of multiples; the range every multiple |

One rule decides which visuals read a window and from where, for the app and the exports alike:
`bicraft_render::further` (moved from `crates/ui/src/visual_rows.rs`: `further`, `window_from`,
`window_span`, `covers`). The export reads each window through `visual.rows`'s own path
(`visual_rows::rows_in`, under the export's view state, as-of date and language), so it is cut
from the same whole result the app's windows are, kept between reads; there is no second
reducer. A visual whose window is refused keeps the snapshot's rows, as in the app; a visual
name found on two of the pages exported keeps them too (the renderer takes windows by name).
`bicraft FILE --render` draws the app's window, which reads its windows as the app does (its
idle check waits for pending engine calls); no test covers that path end to end yet.

- *Tests.* `a_png_export_of_a_line_over_150000_numbers_draws_its_whole_range`,
  `a_pdf_export_of_a_line_over_150000_numbers_draws_its_whole_range`,
  `an_exported_table_keeps_the_readers_scroll_position_past_the_snapshot` (with hostile
  positions refused) in `visual_rows_tests.rs`; each failed before this change (the axis
  stopped near 1,000; the `scroll` parameter was refused).
- *Desktop.* Desktop 2.161.851.0's File > Export > Export to PDF keeps it too: a table of 300
  rows scrolled to row 167 printed rows 167 to 176 (below), so this rule is also Desktop's.

## The smallest chart Desktop draws (2026-12-22)

Power BI Desktop 2.161.851.0 (Store edition, French UI), 2026-12-22, a report of
line, 100 % stacked bar and column charts in 156 boxes each (20 to 140 px wide, 40 to 56 px high),
with no title, legend, axis or padding, read with `oracles/packaging-oracle/pages.mjs`: a chart drew
its data only when its box was at least 53 px high and 56 px wide (52 px was too small each way;
53 to 55 px wide were not tried). In a smaller box Desktop drew a grey chart icon instead of the
data. With the default theme's padding, charts of 60 px high still showed the icon, so the limit
is on the area inside the padding. Recorded in `crates/engine/tests/desktop/chart_min_size.json`.
Not observed: other visual types, and whether a title or an axis counts in it.

BIcraft draws such charts at any size. The report templates keep every line, bar and column
chart above the limit ([templates.md](../dev/templates.md#opened-in-power-bi-desktop)).

## When room or data run short (2026-12-23)

Rules of BIcraft's own (Desktop's were not observed, G315), seen on the synthetic report
`examples/renderer-cases.json` (`bicraft-cli run --file` writes it, `bicraft-cli render` draws it).

- **Data labels** (`axes::draw_labels`) are drawn in the order of the series, columns before
  lines; one whose digits would run into a label already drawn goes under its point (a line
  without columns) or is left out. A centred one at the visual's side is moved in.
- **Negative bars** whose label neither fits under them nor whole inside them take a line of room
  past the lowest bar (columns) or the label's width (bars). Desktop keeps such labels outside too
  ([formats/chart-labels.md](../formats/chart-labels.md#negative-bars-keep-their-label-outside-2026-12-08)).
- **100 % charts** with a negative share go down to -100 %.
- **Waterfall labels** sit past the step's end: over a rise and a total, under a fall (over it when
  the category names are there), each in its own unit.
- **Legends** (`charts::place_legend`, `side_legend`) end with "+n" when n entries do not fit; its
  tooltip lists up to 30 of them. The entries scroll (`legend_bar`): a 4 px bar in the row's or the
  column's own margin, so the plot does not move, its region a `scroll_view` of unit `entries` under
  `hits::legend_key` with `last`, the first entry shown at its end (names have their own widths).
  A file or an export has no bar: it keeps the entries scrolled to and "+n". Maps scroll theirs
  too, and so do the one-row legends of BIcraft's own visuals and of Spec visuals (`legends.rs`; in Power BI,
  `visual_runtime/legend.ts`): a bar under the names, the same keys and wheel, from right to left too. A side legend whose names would have less than a character and
  a half is not drawn. Small multiples draw one legend for all panels, and every panel is given the
  whole visual's series, so their colours agree.
- **Categories of a panel**: a small multiple's columns and bars take the width there is, however thin
  (`charts::min_band`), and every one is drawn: a panel does not scroll, and kept a scroll bar no one could
  use. Desktop's bars scroll in their panel (*Desktop capture of the render test report*).
- **Ribbon charts**: in a narrow visual the plot moves right for its first turned name (`first_name_over`),
  as a column chart's; a name that would still pass the left edge is cut there.
- **Small plots** (`axes::lighter`): under 16 px high a chart gives up its lower axis' title, then
  its labels, then the legend; under 16 px wide its side axis' title, then its labels; then the
  data labels. Under 8 px it draws nothing, as before.
- **Series**: a chart draws up to 60.
- **Negative values** of a pie, donut, funnel or treemap (`parts::negatives_line`): a line under the
  chart says how many are not drawn ("Negative values not drawn: 2", `negatives_not_drawn` in
  `ui.strings`), and so does the visual's note; "< 0: 2" where the words do not fit, nothing where
  the chart would keep less than 32 px. A funnel's negative stage keeps its name and its value,
  without a bar (it had one as long as a positive value's). Zeros and blanks are not counted.
- **Funnels** read up to 1,000 stages (60 before) and scroll when a stage would be too thin for its
  value, about 11.5 px high; the rates over and under it stay those of the first and last stages.
- **Negative bars' labels** moved inside their bar take the page's colour where the one set for them does
  not read on the bar (`axes::moved_color`).
- **Dates at the ends of an axis** are moved in when they would pass the visual's edge (`CatLabels::within`).

BIcraft's own visuals (`cuts.rs`; in Power BI `visual_runtime/cuts.ts`; G462, G534, 2026-12-24; every limit is in
[drawing-limits.md](drawing-limits.md)):

- *Nothing to draw* is said in the middle of the visual: no value, none above zero where only those are
  drawn (Marimekko, Sankey), or not enough room (where the words fit).
- *What is left out* is said on one line under the drawing, and in the visual's note: items past those drawn,
  negative values without a part of the whole, rows past those given. Under 72 px high only the note says it.
- *Totals and shares are of all the data.* Series, groups or steps past the last place share it, named Other,
  and the line counts them: Marimekko past 50 categories or 20 series, stacked Line / Area+ past 12, Scatter+ past 12 groups, Waterfall+
  past 200 bars. Lines that are not stacked past 12, bullets and dumbbells past the room for a readable name
  and calendars past the years that fit are counted.
- *They are given as many rows as in Power BI* (their capabilities' data reduction, 30,000), not the
  snapshot's 1,000.
- A blank category is written "(Blank)", labels keep clear of targets, bars and one another, and a gauge's
  scale goes below zero when its value or its target does.

The HTML viewer (`crates/view/src/page.html`) follows the same rules since 2026-12-23, except what
[G315](../gaps-open.md#g315-charts-short-of-room-what-is-left-2026-12-23) lists.

### The HTML viewer against the renderer (2026-12-23)

`crates/engine/tests/report/viewer_templates_tests.rs` draws every page of the fourteen built-in report templates, in English
and in French, with the renderer and with the page's own code (under node, measuring with the renderer's
character widths), and compares each visual's words with their size, colour and weight; a difference left
on purpose goes in its `KNOWN` list, empty today. A second test writes values with format strings in both.
The visuals the page shows as the renderer's picture (BIcraft's own, Gantts) are only checked to have one.
Positions and shapes are not compared there.

`crates/render/src/viewer_tests.rs` compares them (2026-12-24): 400 random charts (columns, bars, lines, areas, combos,
pies, donuts and scatters of 220 to 700 px, three looks, text, month and number axes) with random analysis lines, error
bars, forecasts, anomalies, labels, legends and small multiples, drawn by both from one snapshot. Each mark of one (its
outline, colour, opacity, width, dashes) and each text (its words, size, colour, weight, turn) must be in the other
within 1.5 px, a text's height within 2. With the page as it was before, 261 of the 400 differed. The two still round
apart: the page writes its shapes to a tenth of a pixel, the renderer puts each small multiple on a whole one; of 2,500
charts three differed so, by a text cut a letter earlier or a label left out. Not compared: the order marks are drawn in,
highlights, gradient legends, right-to-left visuals, other chart types.

## Dynamic format strings (2026-12-23)

A measure's dynamic format string, or a calculation item's, is evaluated in each value's filter
context, as [Microsoft's page](https://learn.microsoft.com/en-us/power-bi/create-reports/desktop-dynamic-format-strings)
defines it: the engine gives each value's in `data.formats` (`preview_eval_formats.rs`;
[view-snapshot.md](view-snapshot.md)), and the renderer writes each value with its own: cards, tables
and matrices with their totals, the labels of bars, columns, lines, pies, funnels, treemaps, ribbons
and waterfalls, gauges, KPIs and their goal, tooltips (`Dataset::cf`, `Series::cf`).

- An axis has one format for all its ticks: the one of the visual's own filter context when the
  values' formats write the same text around the digits (`$#,0` and `$#,0.00`), else plain numbers.
  BIcraft's choice: Desktop's was not observed. A value the renderer works out itself (a waterfall's
  breakdown step) is written the same way; the total of a waterfall or a donut takes the visual's.
- A format that writes the value out, without a digit placeholder (a length of time as text), takes no display unit.
- BIcraft's own visuals write a value with its own format, on its mark and in its tooltip, the same in
  Power BI ([community-visuals.md](../dev/community-visuals.md#dynamic-format-strings-2026-12-23)). So do the
  labels that write numbers without the field's format (the organization chart, the calendar, Line / Area+,
  the bullet chart, a Spec visual's labels without decimals or units): only a dynamic format shows
  there. A value added up from several rows has none.
- A decomposition tree writes its root and each member with the format of its own path.
- The HTML viewer (`crates/view/src/page.html`) follows the same rules, the axis' included; it writes
  scaling commas and literal text, which it left out of static formats too.
- A field with its own format in the visual, or shown as a percentage, keeps that one.
- A format that cannot be evaluated is said in the visual's note (`dynamic format strings: …`), and
  the value is drawn with the static format. What is left: [G345](../gaps-open.md#g345-dynamic-format-strings-on-the-page-2026-12-23).

## Texts on a dark page background (2026-12-23, G73)

A page made dark by its own background, under a light theme, leaves the colours of its visuals as they were:

| Under the Fluent 2 base theme, page #14161F | Drawn | Contrast |
|---|---|---|
| A visual with its default container | white behind it, title #242424, axis labels #616161 | as on a light page |
| Its background turned off: the title, a card's value | #242424 on the page | 1.16:1 |
| Its background turned off: subtitle, axis labels | #616161 on the page | 2.91:1 |

BIcraft keeps them so. Learn ties a text to the visual's own formatting, then to the theme's styles, text classes and
colour classes (*Theme colour classes* above), never to the page behind it, and what Desktop was seen to draw goes the
same way: a dark theme's titles in the theme's foreground, bar labels with no contrast rule. A visual without a
background on a page of another colour than its theme's was not looked at in Desktop. `report.contrast`
(G343) judges texts on the page as it is drawn, so it names these; what mends them is a dark theme, a colour
set on the texts or the visual's background left on.

## Labels that do not read on their bars (2026-12-23)

`report.validate` and the report rules of `test` draw the bar, column and combo charts with labels
and warn, once per series, when a label inside its bar has less than 4.5:1 of contrast
(`label_contrast.rs`; the renderer notes them in `VisualNote::faint_labels`): Desktop applies no
contrast rule, and BIcraft draws what it draws. A chart whose values cannot be evaluated within
5 s counts in `labels_not_checked`.

## Scrolling while a page is drawn (2026-12-22, G246, #35)

The page image on screen is older than the reader's position for as long as the next one takes to
draw (a render, plus a `visual.rows` read past the snapshot's rows). The rules, for every visual
that scrolls, in both directions, in the Report view, focus mode, Reading view and the phone
canvas (`crates/ui/src/visual_scroll.rs`):

- *Moves count from the position held* (`App::scroll`), never from the image's first item: a drag
  goes from the item and the point where the thumb was pressed, each part of a wheel turn and
  each key press (repeated ones within a frame too) from the move before.
- *The thumb is drawn at the position held at once* (`follow`): the track over the old thumb and
  the thumb at its new place, both taken from the page image, so any theme's bar keeps its look.
  The `scroll_view` region says where the thumb runs for this (`track_at`, `track_len`).
- *What stands in for a page being drawn* is the page asked for last (`Pages`, a turn per page
  asked for): the one shown, or one drawn since on the way there, not the one drawn last.
- *The HTML viewer* draws in the page at each move; in high contrast, where the server draws, its
  bar counts from the position held and shows the thumb there over the older image (`scBar`).
- *Rows not read yet keep their place*: each row of a table or matrix, card and slicer item past
  those held is a pale line where its text will be (`bodies::unread`), never an older row; a
  chart's categories not read yet are blank. After half a second of waiting the visual says
  "Reading the data…" (`reading_note`, a polite live region); the words stay half a second at
  least and through the moves made meanwhile, so they do not blink.

*Each window after the first only reads its own rows* (`visual_rows::Held`, `crates/engine`): the
visual's whole result is kept with its rows packed (`packed_rows.rs`: a value takes its own bytes
and a tag, where a JSON value takes 72 bytes), and what a window needs from every row is worked out
once with it: a matrix's body rows and each row's member path, a chart's category of each row, a
waterfall's steps, the multiples. A result of a million rows of three columns then fits the
256 MiB kept for windows (`MAX_WHOLE_BYTES`); before, a table's and a matrix's did not and were
evaluated again at every window, and a chart's was copied whole.

Tests: `scroll_moves_ui_tests.rs` (eleven visuals over a page image held still),
`a_page_drawn_late_does_not_replace_the_one_shown_since` (`pages.rs`),
`moves_over_an_older_image_add_up` (`crates/view/tests/page.rs`, under node),
`rows_not_read_yet_are_drawn_as_lines_at_their_place` (`crates/render`),
`a_visual_waiting_for_its_rows_says_so_without_blinking` (`visual_rows_ui_tests.rs`),
`a_million_rows_fit_what_is_kept_for_windows` (`visual_rows_tests.rs`).

## Results past a million rows (2026-12-23, G165, #35)

*Before.* The whole result a visual's windows are cut from was written as JSON (a value takes
72 bytes), then packed, so it stopped at 1,000,000 rows. Past them a chart's and a matrix's windows
were refused, a table evaluated each window on its own, its visual calculations and "Show value as"
stopped at the snapshot's rows, and the renderer ended every scroll bar at 1,000,000. Over
1,500,000 rows (`large_result_bench`, dev profile, Linux, 4 cores): a window past row 1,000,000 of a
table took 1.4 s, each time; a running sum's first window took 14.8 s and 875 MB of peak memory, and
held two rows in three; the matrix and both charts were refused.

*The rule.* **A whole result is columns; only a window's rows are written.** The evaluators
already leave a plain table that way (`preview_columns.rs`): a code of 4 bytes per grouping column
and row, a number of 9 bytes per value, 4 bytes for the row's place in the visual's order. Now
every visual read in windows is left that way, with everything it needs from its rows:

- *What reads every row reads the columns.* A chart's categories, small multiples and legend, a
  waterfall's steps and a matrix's body rows are numbers of 4 bytes a row, told apart by the same
  identity as before (the value as it is written), so the order of first appearance, and with it
  every window, is that of a smaller result. The points of a continuous axis are chosen from them.
- *What a value becomes after the evaluation* is another column: a percentage of a total, a visual
  calculation. The visual matrix a calculation walks holds eight bytes a cell (a number, or the place
  of a text in its column), found again through a table of row numbers (`row_slots.rs`) instead of a
  map keyed by texts, and its partitions are sorted by ranks.
- *What dresses a row* (conditional formatting, a measure's colours, error bars) is made for the rows
  of a window, from the hidden fields' columns and each rule's lowest and highest value over every
  row. A dynamic format is evaluated for the window's own values, subtotals included
  (`preview_eval_formats.rs`).
- *Subtotal levels* of a matrix are results of their own, kept the same way.

*The bounds.* A whole result has as many rows as the evaluators give: 5,000,000 for one grouping
column, or for several whose numbers of values, multiplied, stay under some 20,000,000 (a category
and a short legend), their values computed over every combination at once
(`MAX_COLUMN_CANDIDATES`; 16,000,000 by the plan by blocks, whose values stay columns, 2026-12-28); else 2,000,000 groups, made row by row (`MAX_FALLBACK_GROUPS`; under
`BICRAFT_MEMORY_LIMIT` as many as it admits), as for a matrix of regions and their thousands of
items. The results kept for windows take 256 MiB together, as before; a larger one is kept alone,
up to 1 GiB: its evaluation held it whole anyway, so keeping the last one adds nothing to the peak.
Under a memory limit (`BICRAFT_MEMORY_LIMIT`) what is kept is counted against it and dropped first.
A window cut from a kept result is not kept a second time, unless its values have formats that were
evaluated.

*Drawing.* A window past the 1,000,000th item is drawn at its place, as any other. The renderer lays
out a chart's categories, or a waterfall's steps, where the reader is and where the window is
(`data::laid_out`, 1,000 at least from the reader's first), not every one of the whole result: the
others are only counted, for the scroll bar (`ChartData::among`, `Bands::among`).

*What is still not read* is said, never drawn as if complete:

- a result past those rows. A table of columns alone has every window, wherever it is, and the number of its rows (2026-12-28,
  [storage-engine.md](storage-engine.md)). A plain table with values (no visual calculation nor "Show value as") is read
  up to its row 1,000,000, each window evaluated on its own: the data of the window says so
  (`unread`: `from`, the first row not read, and `why`) and the scroll range ends on that row,
  wherever the reader scrolls. A matrix, a chart or a table with calculations is refused, in the
  snapshot too, and drawn as a visual without data, its note saying why;
- a result that needs its rows written (sparklines, anomalies, forecasts, the groups of a DirectQuery
  source) past 1,000,000 of them;
- a chart whose items are not cut into windows (a waterfall over a continuous axis, or whose axis is
  expanded several levels).

A result past 1 GiB is not kept: it is read whole again at each window, slower, with the same rows.

The answer of `visual.rows` carries the reason (`status` and `reason`, or `unread`). The visual says
it itself, on the canvas and in every export, on a line under what it draws, "First rows only: 1,000 /
6,000,000" (`first_rows_only` in `ui.strings`; the count alone where the words do not fit, nothing in
a visual too low for a line, `parts::unread_line`), and `report.render`, so the CLI and MCP, in the
visual's `note`: "only the first 1000 rows of 6000000 are read: …" with the reason. The HTML viewer,
which draws the snapshot's rows, has the same line under each visual that has more; so has a report
opened in the browser without a server.

*Measured* (`cargo run --release -p bicraft-engine --example large_result_bench -- CASE ROWS`; here the
dev profile, optimized, Linux, 4 cores, one run, the machine otherwise idle; the peak memory of the
process, its data included, 275 MB for 3,000,000 rows and 892 MB with a text a row). The first window
evaluates the result; every next one, the last rows included, took 0.01 s or less.

| Visual | Rows | First window | Peak | Before |
|---|---:|---:|---:|---|
| Table, a sum per row | 1,500,000 | 0.95 s | 419 MB | 1.20 s; 1.4 s for each window past row 1,000,000 |
| Table, a sum per row | 3,000,000 | 1.99 s | 610 MB | |
| The same with a colour scale | 3,000,000 | 1.91 s | 609 MB | |
| Running sum | 1,500,000 | 5.12 s | 420 MB | 14.80 s and 875 MB, then refused past the first rows |
| Running sum | 3,000,000 | 9.42 s | 811 MB | |
| Percent of the grand total | 1,500,000 | 1.35 s | 420 MB | 3.37 s and 617 MB, then refused past the first rows |
| Percent of the grand total | 3,000,000 | 2.22 s | 638 MB | |
| Matrix, regions of 100 items | 1,500,000 | 7.81 s | 400 MB | refused |
| Matrix, regions of 100 items | 1,900,000 | 9.91 s | 471 MB | |
| Column chart, a text category a row | 1,500,000 | 4.81 s | 740 MB | refused |
| Column chart, a text category a row | 3,000,000 | 9.30 s | 1,190 MB | |
| Line over a number axis | 3,000,000 | 1.07 s | 574 MB | refused at 1,500,000 |

At 3,000,000 rows that matrix, and the column chart with a legend of 97 values, are refused: "more than
2000000 groups".

## What Desktop drew of overflowing visuals (2026-12-21, #35)

Power BI Desktop 2.161.851.0 (Store, French UI) on a synthetic report of `cargo xtask oracle-gen
overflow` (data generated by Power Query, computed by BIcraft and saved in the PBIX; Fluent 2
base theme), read from its report view's DOM with `oracles/render-oracle/overflow.mjs` (SVG paths,
rects and ticks, scroll bars, grid cells; the category scroll bar dragged with the mouse), on
2026-12-21. Recorded in `crates/engine/tests/desktop/overflow_g165.json` (lengths in report
pixels: Desktop drew the page at 103 %).

- *Lines over a continuous axis.* A line of 5,000, 50,000 or 500,000 points over a number or a
  date axis held 3,500 points (its path's segments), the same on both axes. In each bin it kept
  the lowest and the highest point (a spike of 1,000,000 and a dip of −1,000,000 among values of
  0 to 99 drawn at every count), the first point at the axis start and a point at the axis end
  (on 500,000 points the last bin's extremes, the last about 199 categories before the end: an
  eighth of a pixel). With three value fields each line held about 3,477 points (3,468 to
  3,479), the three on the same categories; with three legend series of 16,667 points each held
  1,154. So the 3,500 points count categories times legend series, not value fields. Columns over
  a number axis of 5,000 categories drew about 3,500 bars. BIcraft now counts the same way
  (`sampling::continuous_keep`, "Continuous axes past their points" above); its bins and the
  first and last categories it keeps differ from Desktop's by points a reader cannot tell apart.
- *Text categories past the plot's width.* Column charts 240 px wide of 10 to 200 text categories
  showed 8 (plots of 183 and 176 px), with a scroll bar; 300 px charts of 100 to 5,000 categories
  showed 11 (236 px plots) or 10 (230 px). That is every category that fits at the least category
  width (20 px), `⌊len / 20 − 0.6⌋`, the rule the waterfall's steps follow; BIcraft's Fluent 2
  bands kept one fewer (the classic look of Desktop 2.158 did, 27 at 572 px), and now keep them
  all under Fluent 2 (`axes::Bands::laid`, the HTML viewer's `mkBands`). Line charts over text
  categories scroll the same way: 10 or 11 categories and a scroll bar from 100 categories up,
  where BIcraft fitted up to 400 categories without a bar (its own choice, 2026-12-18); BIcraft's
  lines and areas over a categorical axis now scroll past the least category width as columns
  do (`charts::line_chart`, `page.html` `lineChart`), and such a line keeps a column chart's
  right margin (Desktop drew both plots 236 px wide). BIcraft's Fluent 2 plots were a few pixels
  wider than Desktop's; they take its margins since 2026-12-23 ("The plot's margins under Fluent 2").
- *The value axis.* Desktop's value axis spans every category it read, not those in view: a chart
  of 200 categories (values 1 to 200) showing the first 8 drew 0 to 200, and dragged to its last
  categories it kept 0 to 200. BIcraft does the same (the range of every category read).
- *Categories read.* A column or line chart of 5,000 text categories read the first 1,000: its
  scroll bar ended at the 1,000th category, its value axis at 1,000, and nothing more was read
  when it was dragged to the end. BIcraft keeps reading windows past the snapshot's rows, so its
  scroll bar reaches the 5,000th category and its value axis spans the categories read (its own
  choice: every category is reachable).
- *A wide matrix.* A matrix of 5 rows and 60 column groups, 1,240 px wide, sized each column to
  the wider of its header, on one line, and its values, the total row's bold values included
  (44 px for the row header R, 39 px for `c01` over 1,00, 111 px for `c03` over a bold total
  of 185 185 173,75, 217 px for a 30-character header), and showed the first 12 groups with a
  scroll bar. BIcraft's widths ("the column window" in gaps-open.md G165: header, total and the
  first rows) give the same columns in view.
- *Export to PDF.* File > Export > Export to PDF (no sign-in needed) of the report with its table
  of 300 rows scrolled to row 167 printed rows 167 to 176 on that page: Desktop's PDF keeps the
  scroll position of the visual shown, as BIcraft's exports do ("Exports drawn as on screen").
  Pages visited before kept no scroll position in the PDF (their charts printed their first
  categories); whether Desktop keeps a page's scroll positions once it is left is not observed.
- *Not recorded.* The thumb's pixel place and the wheel's step (look, not files or results);
  the wheel over a chart did not scroll its categories in Desktop (only dragging did). The column
  charts' 90° category labels are drawn so since 2026-12-23 (G227).

## Drilled visuals and matrix expansion (2026-11-06)

The renderer draws the drill state the engine sends (docs/history/view-snapshot.md, "Drill, drillthrough
and page tooltips"): a visual is evaluated at its displayed levels, so a drilled-down axis is an
ordinary axis of the lower level. An axis expanded down a level (`drill_expand`, two or more
`Category` columns in `data.columns`) groups its categories by every displayed level and labels
each with the levels' values joined by a space, as Desktop's concatenated labels do ("Wheels
Bike"); a point of such an axis carries one `{c, v}` per level. A matrix draws its saved or
reader expansion (`data.row_expansion`); with "+/- icons" on (`format.table.expand_buttons`) each
row header of a member with children (or of the deepest level shown when `drill.can_down` says
the hierarchy goes further) gets a boxed + (collapsed) or − (expanded) before its label, the
label moved right of it.

**Hit map.** A +/− sends `matrix_expand` / `matrix_collapse` with the member's path; every
matrix row header is a `HitAction::Menu` region `{"kind": "matrix_row", "page", "visual",
"path", "open"}` the front end's right-click menu reads (Expand / Collapse > Selection, Entire
level, All). The visual header's drill icons are drawn by the egui UI over the page, not by the
renderer (`bicraft-cli render` output stays the published look).

## Fluent 2 base theme (2026-12-14)

Power BI Desktop 2.160.1233.0 (Store, French UI), 2026-12-14: a synthetic report written by
`cargo xtask oracle-gen fluent2` (a column chart, a line chart, a card, a column chart of eight
series with a legend, a table, a list slicer and a text box; `themeCollection.baseTheme`
`Fluent2-CY26SU11`, as `report.new` writes it, with no theme file) opened in Desktop and read with
`oracles/render-oracle/capture.mjs`, `frames.mjs` and `geometry.mjs` (the page DOM's text nodes,
computed frames and SVG shapes; sizes in page pixels, colours as drawn in sRGB). What Desktop
drew:

| Part | Desktop |
|---|---|
| Page | background #F7F7F7 |
| Chart, card and table containers | white, a 1 px #E6E6E6 border, 8 px corner radius, padding 14 px top, 16 px right, bottom and left, no shadow |
| Slicer and text box | no background, border or padding |
| Chart title | 20 px, regular weight, #242424, the values only ("Total") |
| Chart subtitle | shown, 16 px, #616161, the rest of the automatic title ("par Region") |
| Axis labels | 12 px Segoe UI, #616161 |
| Gridlines | solid #F0F0F0 |
| Legend | 12 px, #616161, round markers |
| Data colours | the first eight are the modern palette's (#118DFF, #12239E, #E66C37, #6B007B, #E044A7, #744EC2, #D9B300, #D64550) |
| Card | no title, the value 28 px Segoe UI Semibold #242424, its label 16.8 px #616161 |
| Table | no title, text 14 px #242424, column headers regular over a 1 px #242424 rule, the total row bold |
| Slicer | header 16 px #242424, items 16.8 px #242424 |
| Text box | 14 px #242424 |
| Line chart | a smooth curve |

`report.new` names this theme without its file (docs/formats/pbip.md, "Base theme of a new
report"), so BIcraft draws it from these measurements: `crates/engine/src/theme_fluent2.rs` holds
them as a theme document (BIcraft's own values in the public theme schema's shape: text
classes and visual styles), which `theme::resolve` lays under a `Fluent2-…` base theme before
the report's own theme file, so every visual, panel and export reads them through the usual
theme tokens; a report without a theme stays classic. On a chart whose title is automatic and
whose subtitle is shown without text, the renderer puts the values in the title and the "by"
part in the subtitle, as Desktop did (the producer's title is split at its first "by" word in
any language BIcraft writes, since it follows Desktop's UI language, not the model culture).
The subtitle belongs to the title: a visual whose title is off draws no subtitle (and so no
divider), even under this theme's shown subtitles, so a sparkline with its title off keeps its
height for the line (2026-12-15; Power BI Desktop 2.161.732.0 drew no subtitle and no divider on a
line chart, a card and a 120 × 50 chart whose title is off, below).

`cargo xtask render-compare` on that page, BIcraft's drawing against Desktop's capture
(measured, 2026-12-14): mean similarity 0.952 before (the modern defaults), 0.977 after; the
charts' texts all match in size and colour (text score 0.71 to 1.00 for the column charts, 0.82
to 1.00 for the line chart).

### Line shapes, tables and slicers (2026-12-15)

Power BI Desktop 2.160.1233.0 (Store, French UI), 2026-12-15: a second synthetic report,
`cargo xtask oracle-gen fluentparts` (line charts with `lineStyles.lineChartType` unset, `linear`,
`smooth` and `step` over the same six points; tables; list slicers in multi select, single select
and with "Select all", with and without a selection), on the same base theme, read with
`geometry.mjs` (the paths' `d` attributes and the boxes of the page's elements) and `fonts.mjs`
(each text element's computed font and the platform faces DevTools reports). The recorded values
are in `crates/render/tests/desktop/fluent2_parts.json`.

| Part | Desktop | BIcraft |
|---|---|---|
| Line, default | smooth, as `smooth` | the Fluent 2 theme sets `lineChartType` smooth |
| Line, `smooth` | a cubic curve through every point: tangent 0 where the line turns (a peak or a trough), else Steffen's monotone tangent; at an end, the tangent that makes the first or last piece a parabola; control points a third of the way along x | the same curve (`axes::smooth_controls`, the controls equal Desktop's to 0.01 px), flattened to 16 points a piece |
| Line, `step` | horizontal to half-way between two points, vertical, horizontal | the same |
| Line width | 3 px (2.161.732.0, below) | 3 px |
| Table | over the grid, a 40 px band with a "Filtrer (0)" button at the right (24 px high, 1 px #C7C7C7 outline, 4 px corners, a 16 px filter icon, 12 px text); the grid starts 16 px under the band | the band and the button, with its count (below) |
| Table header | 37 px: 4 px above the text, 14 px below, regular weight, a 1 px rule in the text colour under it | the same |
| Table rows | 27 px (4 px above and below 14 px text), no rule between rows, columns at their natural width, a vertical scroll bar when rows overflow | the same |
| Table total | 28 px under a 1 px rule, bold | the same |
| Slicer header | 16 px at x 8.4 | unchanged |
| Slicer items | 38 px apart, the first item 18 px under the visual's top; a 16.8 px check box at x 8 inside the item, 10.7 px under its top, its outline #797775, filled with the text colour when selected; the text at x 32.8, centred on the box | the same |
| Single select (`strictSingleSelect`) | radio buttons: a 14 px ring (#797775, the text colour when selected) and an 8.7 px dot; no "Select all" row; with nothing selected, the first item is selected, and it filters the page (below) | the radio buttons and no "Select all" row; with nothing selected, the first item is drawn selected and filters the page (below) |
| Titles' face | `wf_standard-font`, a web font named StandardFont, about 12 % narrower than Segoe UI at 20 px; subtitles and axis labels in Segoe UI | Segoe UI (left: the face is not ours to ship) |

The renderer draws tables and list slicers this way when the snapshot's theme has `fluent2: true`
(the engine sets it for a `Fluent2-…` base theme), and keeps the classic and modern geometry
otherwise.

#### Titles, line width, action buttons and single select (2026-12-15, Desktop 2.161.732.0)

The Store updated Desktop to 2.161.732.0 (Store, French UI) before this session. A third synthetic
report, `cargo xtask oracle-gen fluentchecks` (pages Titles, Widths, Filters, Cross, PageF, Single,
Radio), on the same base theme, read with the new `oracles/render-oracle/checks.mjs` (per visual: its
text nodes, thin lines, SVG paths with their stroke width and the page zoom, buttons and grid rows;
it can resize the view and click points of the page) in editing view. The values are in
`crates/render/tests/desktop/fluent2_parts.json` (`title_off`, `lines.width_px`,
`action_buttons`).

| Part | Desktop 2.161.732.0 | BIcraft |
|---|---|---|
| Title off, subtitle on (a text or automatic), divider on | no title area at all: the container is marked as having no title, and neither the subtitle nor the divider is drawn, on a 400 × 200 line chart, a 200 × 140 card and a 120 × 50 line chart | the same (since 2026-12-15) |
| Title on, subtitle and divider on | title, subtitle, then the divider (a 1 px #616161 rule); a card, which has no automatic title, draws its subtitle and divider under an empty title | unchanged |
| Line width | the line path's stroke width is 3 page pixels by default, the same at page zooms 0.31, 1.03 and 1.56 (the SVG is scaled with the page), on one series, two series and a linear line; a `strokeWidth` set to 4 or 1 is drawn as set. The 2.5 px of the 2.160 notes came from reading pixels | the Fluent 2 theme sets `lineStyles.strokeWidth` 3 |
| Table action buttons | "Trier (n)" then "Filtrer (n)" at the band's right, 8 px apart (Sort is new in 2.161) | "Sort (n)" and "Filter (n)" (EN; "Trier", "Filtrer" FR) |
| Matrix action buttons | "Filtrer (n)" alone, the grid at the table's place | the same band |
| Filter count | the visual's own filters with a condition: 0 without, 1 with one visual-level filter (table and matrix), 2 with filters on two fields; a page filter, a slicer selection and a cross-filter from a column chart leave it at 0 | the visual's filter cards whose type is not `none` |
| Sort count | 0 with no sort set, 1 after a click on one column header | the fields of the visual's `sort` |
| A title (tables and matrices have no automatic one) | on the band's line, at the left, centred on the buttons (34.9 px from the visual's top); the grid does not move | the same when no subtitle or divider is drawn; else the stacked header |
| Row selection | each row has a selection cell, visually hidden (accessibility text only); the grid's geometry is unchanged | not drawn (nothing visible) |
| Single select, nothing selected | the first item (`A`, `G1`) is selected and the table and card on the page show only its rows | the same (since 2026-12-15): the first item the slicer lists, after its own filters, is selected in the snapshot, the drawing, the exports and the reader's view; a saved or clicked selection wins, an empty slicer filters nothing, and the item is not written to the file (`interact::effective_shown`) |

Desktop has no reading view, so the buttons were seen in editing view only.

Left: Desktop's titles and slicer header use its `wf_standard-font` face, which BIcraft does not
ship (it draws Segoe UI at the same size and weight); the Sort and Filter buttons' menus;
the line width of combos and area charts (not observed); the area under step and smooth lines and
stacked areas (not observed); the text box's 14 px default text.

## Theme colour classes (2026-12-16)

Microsoft Learn's "Create custom report themes" (updated 2026-11-20) ties texts and grids to the
theme's structural colour classes and text classes; a custom theme lays over the base theme, and
a visual's own formatting comes first. BIcraft resolves a text or grid colour in this order:

1. the visual's own formatting (its `objects`);
2. the theme's `visualStyles` for the visual (custom theme over base theme file);
3. the colour class or text class Learn ties to the element, when a theme file sets it;
4. the look's own colour: Fluent 2's measured greys, the classic look's fixed greys, or colours
   derived from `foreground` and `background`.

`theme::resolve` (`crates/engine/src/theme.rs`) keeps the colour classes the base theme file and
the custom theme set (`foreground`, `foregroundNeutralSecondary`, `foregroundNeutralTertiary`,
`background`, `backgroundLight`, `backgroundNeutral`, `tableAccent`) and lists them in the
snapshot as `theme.color_classes`. Only theme files count, not the look's built-in values. Two
places apply step 3:

- **Fluent 2 base theme without its file.** `theme_fluent2.rs` builds its measured styles from the
  classes: titles take the `title` text class, else `foreground`; table, card and slicer text
  take `foreground`; subtitles and axis and legend labels take `foregroundNeutralSecondary`; card
  category labels take `foregroundNeutralTertiary`, else the secondary class; gridlines take
  `backgroundLight`; table rows and headers take `background`. The measured values (#242424,
  #616161, #F0F0F0, #FFFFFF) fill in for classes no file sets. The visual frame (white, #E6E6E6
  border) and the page (#F7F7F7) stay as measured: Learn ties no class to them.
- **Renderer.** `Ctx::classes` (`crates/render/src/data.rs`) reads `color_classes`. Axis labels
  and other secondary text (`Ctx::muted`) take `foregroundNeutralSecondary`, and gridlines
  (`Ctx::grid`) take `backgroundLight`. In the classic look, `Ctx::classic_ink` replaces Desktop's
  fixed greys with the class that colours the element: `foreground` for titles (#C8C8C8), table
  text (#333333), slicer headers and values (#000000) and the new list and button slicers
  (#333333); `foregroundNeutralSecondary` for legend text and list slicer items (#666666);
  `foregroundNeutralTertiary`, else the secondary class, for card and multi-row card category
  labels (#666666, #A6A6A6). In every look, the text slicer's hint takes
  `foregroundNeutralSecondary` (#666666 otherwise), and Fluent 2's table and matrix action
  buttons (Filter, Sort) take the theme's `background` as their fill, as Learn ties button fills
  (white in Fluent 2, so unchanged there).

Two choices are BIcraft's, not Learn's: an unset tertiary class falls back to the secondary
class, and Fluent 2's table rows take `background`. Learn names no class for table row fills.
None of this was checked in Desktop.
`rendertest_tests::every_page_draws_cleanly` shows the effect on the dark variants (see *Render
test report*). The tests are `a_dark_theme_over_fluent2_colours_texts_and_grids_by_its_classes`
(engine) and `a_dark_themes_colour_classes_replace_the_classic_greys` (render).

## Tests

- `crates/render/src/tests.rs`: every family renders and draws something; scatter, text, shapes,
  buttons, images, unknown types, hidden visuals and groups; visuals without data; page selection and
  the pixel cap; page images; hostile snapshots (huge sizes, NaN-like values, bad colours and
  icon names, 50 000-character runs, log axes over non-positive values, a small-multiples column
  out of range).
- `crates/render/src/slicers.rs`: each slicer mode draws its parts (boxes filled for the
  selection, partial "Select all", search rule, dropdown chevron, handles per range mode,
  hierarchy parents only; Fluent 2 boxes and radio buttons at Desktop's places) and hostile
  slicer states never panic.
- `crates/render/src/axes.rs`, `tables_tests.rs`: the smooth and step lines and the Fluent 2
  table against Desktop's recorded drawing (`tests/desktop/fluent2_parts.json`).
- `crates/render/tests/golden.rs`: synthetic pages (charts; cards, gauge, table with data
  bars and icons, matrix, slicer, treemap, text box, placeholder; drilled visuals: an axis
  expanded down a level, an axis drilled into a member, a matrix with +/- icons and one member
  expanded; charts on continuous date axes, `dates.png`) and further pages (Gantt, maps) rendered with the bundled fonts
  only and compared with `tests/golden/*.png` (mean channel difference < 1, < 0.5 % of pixels off
  by more than 64), so it passes on Windows and Linux; `BICRAFT_BLESS=1` rewrites the goldens.
- `crates/engine/src/render.rs`: `report.render` on a session built with commands (inline base64,
  files, read-only, bad parameters); `crates/mcp/src/tests.rs`: `render_page` returns an image
  block.
- `xtask/src/oracles/rendertest_tests.rs`: the render test report (below).

## Render test report (2026-12-16)

One stable synthetic report to verify and test the renderer, instead of a new report for each
Desktop session. `cargo xtask oracle-gen rendertest` writes it with BIcraft's own commands over a
small model (table `Sales`: dates of 2025, regions placed in countries, categories, products;
measures Total, Cost Total, Margin %, Units, Goal; the hierarchy Products = Category → Product),
on Desktop's new-report base theme (`Fluent2-…`, as `report.new` names it). Its 19 pages:

| Pages | What they hold |
|---|---|
| Columns and bars; Lines and areas; Ribbon waterfall funnel scatter; Pie donut treemap | every cartesian and part-of-whole family: clustered, stacked and 100 % columns and bars, line, area, stacked and 100 % areas, both combos, ribbon, waterfall (with and without breakdown), funnel, scatter (with and without size), pie, donut, treemap (with and without details) |
| Cards KPI gauge; Tables and matrices | card, new card, multi-row card, KPI, gauge (with and without target); tables (totals on and off) and matrices (columns, an expanded hierarchy) |
| Slicers | list, Select all, single select, dropdown, between (numbers and dates), horizontal tiles; button, list and text slicers |
| Text shapes buttons; Maps; Decomposition and influencers | text box, rectangle, oval and arrow shapes, icon and text buttons, page navigator; bubble and filled maps over country names (drawn offline); decomposition tree, key influencers |
| Titles; Data labels; Axes and gridlines; Legends; Conditional formatting; Small multiples | the same chart with its title automatic, off, custom and centred, with a subtitle and a divider, off with a subtitle; labels in each position; axes off, titles off, gridlines off and dashed, display units, log scale; the legend at the top, bottom, left, right, top centre and off; table backgrounds, font colours, data bars and icons, a chart's gradient, matrix rules; small multiples on columns, lines and bars |
| Page 4 by 3; Page letter; Page custom tall | the 4:3 and Letter page sizes and a 600 × 900 page |

Each visual has a key that says what it shows ("Legend left", "Slicer between dates, Date"): its
name in the files comes from that key, its alt text is the key, and `layout.json` lists every
visual's page, rectangle, key, type and the texts it must draw, so a comparison names the feature
that differs.

```text
cargo xtask oracle-gen rendertest DIR         #  DIR/cmds.json, DIR/layout.json
bicraft-cli run --file DIR/cmds.json          #  DIR/RenderTest.pbip and its two folders
cargo xtask oracle-gen rendertest DIR canon   #  the project's GUIDs numbered in order
```

The same bytes on every platform: pages and visuals are named from their keys, the data is an M
literal, and `canon` numbers the random lineage tags and logical ids
(`00000000-0000-4000-8000-…`, in order of first appearance). The committed copy is
`testsupport/rendertest/` (with `SOURCE.txt`). The tests in
`xtask/src/oracles/rendertest_tests.rs` (they open the project with the engine, which the
renderer's own crate cannot):

- `fixture_matches_the_generator` builds the report twice in-process and fails when the two runs
  differ or when they differ from the committed copy; `BICRAFT_BLESS=1` rewrites it.
- `every_page_draws_cleanly` renders every page with the bundled fonts only (Windows and Linux
  alike) in four looks: the report's Fluent 2 base theme, the dusk theme over it, the classic look
  (the report without its base theme) and dusk over that. Relations, not pixel values: every
  visual's status is `drawn` (key influencers: BIcraft's badged estimate); every text run lies
  inside the visual that holds its centre and inside the page; no edge of the box a text is
  drawn in (a visual's body) cuts it (the text dump's `clipped`: the line box less a fifth above
  and below crosses that edge by more than half a pixel); no two texts of a visual overlap
  (the middle 60 % of each line box, so line gaps do not count); each visual draws the texts its
  key promises ("East", "Bikes", a custom title); every pixel outside the visuals is the page
  background; text reads at 4.5:1 against the colour under it (3:1 for large text, WCAG 2.1
  1.4.3), except in the classic look, whose colours are Desktop's (#777777 axis labels are
  4.48:1). What the checks find today is listed in `testsupport/rendertest/findings.txt`; a new
  finding fails the test (a regression), and so does a listed one that is gone (a fix: take it
  off the list); `BICRAFT_BLESS=1` rewrites the list. `BICRAFT_DESKTOP_SHOTS=DIR` keeps every
  page's PNG and text runs under `DIR/rendertest/<look>/` for a human look.

What the checks found on 2026-12-16 (each on [G146](../gaps-open.md#g146-renderer-limits-from-the-report-templates-2026-12-03)):
a dark theme over the Fluent 2 base theme kept Fluent 2's text colours (#242424 titles, #616161
axis labels: about 1:1 on the dark page) and white table grids, and over the classic look kept
the classic axis, legend, slicer and table text colours (#777777, #666666, #000000, #333333):
fixed the same day (*Theme colour classes*), 169 findings taken off. Still listed in the dark
looks: the report's own conditional formats (light gradient and rule fills, data bars, dark red
font rules) under the theme's light text, as a visual's own formatting comes first; key
influencers' fixed light panel and dark text. Also found: white data labels on light data
colours (3.35:1 on #118DFF, 3.20:1 on #E66C37; lower on the dark theme's lighter colours) in
column, bar, funnel and treemap labels; the KPI's green value on its green
trend area (2.44:1); the scatter's last X axis label cut by the visual's edge, and the classic
gauge's maximum (both fixed: *Desktop capture of the render test report* below).

Fixed the same day (branch `fix/g146-render-layout`): the waterfall's legend drawn over its
category labels (it now keeps its own band, as the other cartesian charts do); the waterfall's
breakdown, drawn as a waterfall without one (see *Bodies*; then BIcraft's reading of Learn, and
Desktop's steps and `breakdown.maxBreakdowns` since the *Third reading*); the list, button and text
slicers' header cut at the top (its line box now starts at the body's top). The list slicer with
Select all, the horizontal tiles and the button slicer showed one item because the page's
single-select slicer took its first item, as Desktop 2.161.732.0 does, and filtered them: the
report turns that slicer's interactions with the rest of its page off, and they show all their
items.

Capturing it in Desktop: `oracles/render-oracle/capture.ps1` opens a PBIX, so save the project as
one first (`bicraft-cli run` with `file.open` of `RenderTest.pbip` and `file.save_as` of
`render-test.pbix`; for the dark look, `theme.set {"builtin": "dusk"}` then another `file.save_as`),
then capture its pages (`capture.mjs PORT OUT 1280 PAGE…`; the page-size pages at their own
width, 960, 816 and 600), render ours with `bicraft-cli render render-test.pbix --out ours
--text-json` and compare with `cargo xtask render-compare DESKTOP OURS layout.json` (*Fidelity
oracle* below).

### Desktop capture of the render test report (2026-12-16)

Power BI Desktop 2.161.732.0 (Store, French UI), 2026-12-16: the report as `oracle-gen
rendertest` writes it, saved as a PBIX by `bicraft-cli`, opened as written (its Fluent 2 base
theme) and with BIcraft's dusk theme set over it (the dark look of the render checks), every page
captured with `oracles/render-oracle/capture.mjs` and read with `checks.mjs` and `geometry.mjs` (text
nodes, their colours, the SVG shapes' fills). The captures stay outside the repository; this
section is our reading of them, and the values the tests use are in
`crates/render/tests/desktop/rendertest.json`. The classic look (the report without its base
theme) was not opened.

What Desktop drew for the four questions the render checks raised:

| Question | Desktop 2.161.732.0 | BIcraft |
|---|---|---|
| Data labels inside columns, bars, funnel stages and treemap tiles, colour automatic | the theme's background colour on every fill: white on #118DFF (3.35:1), #12239E and #E66C37 (3.20:1) under Fluent 2; #1E2130, the dusk theme's background, on its light fills (#7FB2FF, #FFB454) | the same (`axes::inside_color`, the funnel's and treemap's labels): white where the theme's background is white, as the 2026-12-08 notes found on 40 fills ([chart-labels.md](../formats/chart-labels.md#inside-labels-are-white-unless-a-colour-is-set-2026-12-08)) |
| A KPI that meets its goal | the value in the theme's `good` colour, the trend area that colour at 20 % opacity: #9FD89F over #ECF7EC under Fluent 2 (1.5:1), #5CD6B8 under dusk; the goal and the distance in the text colour (#242424, 16.8 px, regular) | the value and its area in the theme's `good`, else Desktop's default green as before; Fluent 2's `good` is #9FD89F and its `bad` #EEACB2 (`theme_fluent2.rs`) |
| Page navigator, styles not set | no frame round the visual; one button per page filled with the theme's background, a 1 px #D1D1D1 outline and 14 px regular text in its foreground, the current page filled with the first data colour darkened by 40 % and its text in the background, no accent bar: white buttons, #242424 text and #0A5599 with white (7.6:1) under Fluent 2, #1E2130 buttons, #F0F2F7 text and #4C6B99 with #1E2130 (2.94:1) under dusk; labels wrapped onto two lines, then cut with "…" | the same colours and sizes, no frame (`bodies::fluent2_nav`, the theme's `pageNavigator` style); labels wrapped onto two lines, then cut (`bodies::nav_lines`) |
| Subtitle of the filled map, gauges and KPI (subtitle shown by the theme, no text) | the KPI splits its title ("Total et Goal", "par Date"); the gauges ("Margin %", "Total et Goal") and the filled map ("Country et Region") draw their title alone, no subtitle | an automatic title without a "by" part draws no subtitle; the bubble map still splits "Total by Country" (below) |

So white labels on the first data colours, the KPI's pale green and a dark theme's current page
in a navigator are Desktop's own colours: the
render checks accept those pairs (`DESKTOP_COLOURS` in `xtask/src/oracles/rendertest_tests.rs`,
each with its reason) instead of listing them as findings. The waterfall draws Desktop's colours
too: increases in the theme's `good`, decreases in its `bad` (#9FD89F and #EEACB2 under Fluent 2,
#5CD6B8 and #FF8A8A under dusk; the breakdown's "Other" step #FDCFB4, drawn since the *Third
reading*).

Page by page, BIcraft's drawing (`bicraft-cli render`, before this lot's changes) against
Desktop's, on the report as written (Fluent 2). Sizes are page pixels; "matches" means the same
structure, texts and colours at a look, not pixel equality:

| Page | Visual | Matches | Differs in BIcraft |
|---|---|---|---|
| Columns and bars | all six | titles split, axes, legends, colours; the 1 px white gap between stacked segments (now drawn); bar width and category gap (now Desktop's, *Second reading*) | none seen |
| Lines and areas | line | smooth 3 px lines, legend | none seen |
| | area, stacked and 100 % areas, both combos | areas, legends, secondary axis; smooth 3 px lines (now drawn) | no vertical gridlines on the stacked areas |
| Ribbon waterfall funnel scatter | ribbon | ribbons and order; the value axis and gridlines (now drawn) | none seen |
| | waterfall | steps and connectors | green #1AAB40 increases (Desktop: the theme's good, now drawn); the legend over the category labels |
| | waterfall with breakdown | a column per region and the products' changes between two, an "Other" step (now drawn, *Third reading*); a label per step, −35° or −90° with a scroll bar (now drawn, *Waterfall breakdown labels*) | none seen |
| | funnel | stages, labels, conversion rates | labels 12 px (Desktop: 14 px category and value labels) |
| | scatter, scatter with size | points, axes; the title naming the X, Y and size measures ("Units et Total", "Units, Total et Margin %", now drawn) | larger points |
| Pie donut treemap | pie, donut | slices, colours; the legend shown, labels "value (percent)" (now drawn); the legend a column at the right, the donut's ring and its total (now drawn) | none seen |
| | treemap, treemap with details | tiles, label colour; the legend under the tiles, regular 14 px labels; with details, the products nested in their category's block, a colour per category, the product names at the tiles' bottom (now drawn) | none seen |
| Cards KPI gauge | card, multi-row card | values, labels; the multi-row card's #118DFF regular titles, its rule and text sizes (now drawn, *Third reading*) | none seen |
| | new card | values and labels; Desktop's tiles in a row, no frame (now drawn, *Third reading*) | none seen |
| | KPI | trend area, goal, distance; the colours, the value 28 px semibold, the goal and distance 16.8 px regular (now Desktop's) | none seen |
| | gauges | arc, labels | the subtitle repeated the title (now gone); the callout bold #242424 (Desktop: its light face, #616161; now drawn light #616161, and the ends and target 16.8 px) |
| Tables and matrices | table | the band, header, rows, total | none seen beyond the face |
| | matrices | values, totals; regular headers, no banding, + boxes; the total column's header bold, the rules under the header and after the row headers, the hierarchy matrix collapsed (drawn so when read again on 2026-12-16) | none seen |
| Slicers | all | items, header, selection; range handles 24 px round on a 3.5 px track (now drawn) | the dropdown's box without its outline; the list slicer with Select all, the tiles and the button slicer show one item in Desktop too (so "Bikes not drawn" is Desktop's look as well) |
| Text shapes buttons | text box | text | none seen |
| | rectangle, oval, arrow | shape, fill; no frame, the shape filling the box, a #0D6ABF outline (now drawn) | none seen |
| | buttons | icons, text; no frame, filled #0E71CC, white icon and text (now drawn) | none seen |
| | page navigator | pages | tab style, current page #118DFF text on white, labels on one line (now Desktop's buttons and two-line labels) |
| Maps | both | | map visuals are turned off in this Desktop's security options: both showed their title over a notice, so only the titles were compared (the bubble map's "Total par Country" unsplit, the filled map's "Country et Region" without subtitle; BIcraft's auto title of a map without measures joins the fields with ", ") |
| Decomposition and influencers | decomposition tree | the root bar and its value | the root's name bold (Desktop: regular #242424, value #616161) |
| | key influencers | tabs, question | BIcraft's placeholder (Desktop ran the analysis and found no influencer) |
| Titles | all six | split, custom, centred, off; the divider across the visual, #848484 (now drawn) | with the title off Desktop draws larger axis labels |
| Data labels | all six | positions, colours (now) | labels that do not fit are cut by Desktop at the column's edge ("0,30M" over a 40 px column); BIcraft writes "0…" |
| Axes and gridlines | log scale 1,000 to 30,000 | log ticks; the axis ends at the 30,000 set (now drawn) | none seen |
| | Y axis off | no gridlines (now drawn) | none seen |
| Legends | left, right | a column at the plot's left or right (now drawn) | none seen |
| Conditional formatting | icons | | coloured dots (Desktop drew a broken image for each: the icon our generator writes is not one it knows) |
| | column gradient | the colours; the gradient legend under the plot, lowest value, bar, highest value; the bar's and the text's sizes (now drawn, *Third reading*) | none seen |
| Small multiples | all three | panels, titles; one value scale shared by the panels, its labels drawn once; the rules between the panels, their ends, the titles 5 px in, the columns' category labels at −90° in every panel (now drawn, *Third reading*) | the 2 by 2 bars show one region a panel (Desktop: two, with a scroll bar) |
| Page 4 by 3, letter, custom tall | all | page sizes, visuals | as the pages above |

Under dusk (BIcraft's dark theme written as a custom theme), Desktop drew the titles in the theme's
foreground (#F0F2F7), axis labels and subtitles in its `foregroundNeutralSecondary` (#C3C8D6) and
the page and visuals in its background: the dark-theme colour resolution BIcraft does not do yet
(another lot's).

Drawn since (branch `fix/g146-render-desktop-diffs`), from this comparison alone: under the
Fluent 2 base theme, stacked columns and bars leave a 1 px gap in the visual's background colour
between two segments (`charts::STACK_GAP`); the areas' and combos' lines are smooth and 3 px,
pies and donuts show their legend (position right) with "value (percent)" labels, shapes and
action buttons have no frame and fill the visual's box, a button filled #0E71CC with white text
and icon (`theme_fluent2::doc`); a shape's outline is its fill darkened by a quarter (#0D6ABF
round #118DFF, `shapes::shape_body`); the page navigator wraps a label onto two lines and cuts
the second with "…" (`bodies::nav_lines`). In every look, a scatter's plot ends half its last X
label's width before the visual's edge when that is more than the usual margin, and a gauge
whose minimum and maximum sit beside its ends keeps their width beside it, so "1,020" and
"100.0%" are no longer cut. The recorded values are in `rendertest.json` (`fluent2_marks`).
Not fixed, for want of an observation: the bar thickness (Desktop's bar width or category gap in
page pixels for the six visuals is needed; "about twice as thick" is not enough to set
`innerPadding`), the legend as a column at the right (the left and right legends' layout, a
separate lot), and the donut's total (its text, size and colour were not recorded).

#### Second reading (2026-12-16, Desktop 2.161.732.0)

The same report captured again in Power BI Desktop 2.161.732.0 (Store, French UI), with two extra
pages of column and bar charts at 3, 5 and 6 categories and 300 to 1,240 px wide (generated for
the reading, not committed), read with `geometry.mjs`, `checks.mjs`, `fonts.mjs` and the capture's
pixels. In 2.161 the SVG boxes `geometry.mjs` reports are relative to the report area's origin (the
visual container has no size), so they were placed by the area's origin; sizes below are page
pixels (CSS pixels × 1280 / 1317.32). The values the tests read are in `rendertest.json`
(`fluent2_layout`). What BIcraft draws now follows them under the Fluent 2 base theme; the classic
look keeps its own rules, which were not observed again.

**Bar width and category gap.** Columns and bars have a category gap of half the band
(`innerPadding` 50, the base theme's columns, bars, combos and waterfall): the categories' centres
are `plot / (n + 0.8 − 0.5)` apart, each bar (a cluster's group) is `0.5 × plot / (n + 0.8)` wide,
its left edge 0.4 step into the plot, the category label at the band's centre. Eight charts agreed
within half a pixel (3 categories on 329 px: 43.24 px bars, 99.69 px apart; 6 on 329 px: 24.19 px;
5 on 1,169 px: 100.76 px). Clustered series are parted by a tenth of the distance between two bars
(two series in a 43.24 px group: 20.5 px bars, 2.24 px apart; 55.6 px bars 6.2 px apart on the page
of G334; a tenth of a bar until 2026-12-23). BIcraft lays them so (`axes::Bands::laid`,
`charts::cluster`). The ribbon chart's inner padding read 60 % (drawn since the *Third reading*).

**The plot's margins under Fluent 2 (2026-12-23, G227).** From the recorded plots alone, no new
Desktop session. A column, line, waterfall or ribbon chart with its value axis at the left loses
44 px of its width and the width of its widest value label, rounded up to a whole pixel: 16 px of
padding each side, 10 px between the labels and the plot, 2 px at the right (`axes::value_room`,
`right_room`). It gives 13 of the 16 plots of `overflow_g165.json` within 0.1 px (183, 176 and
236 px; before, 2.1 to 2.6 px too wide) and the three over 1,000 categories 3 px short, where
BIcraft writes "1,000" and Desktop's plot fits four digits; the bars of the 18 waterfalls of
`rendertest.json` (`first_turned`) whose plot starts 45 px in are within 0.1 px (before, 7.9 px too
far right with the padding a report has: the plot box was counted from the visual's edge without
it). Without a value axis the plot starts at the content's edge and still ends 2 px before the
other one (G334). The categories shown before scrolling are `⌊plot / 20 − 0.6⌋` whatever the
category gap: 16 of the 16 recorded counts (13 before). A chart that scrolls turns its labels by
its least category width, so at 90° whatever the step it lays its bands out with. Not measured, and
kept: the 13 px at the right of a date axis, the 7 px of a line chart that does not scroll, scatter
charts, axis titles. `page.html` keeps its own margins.

**Donut total and legends.** The donut's hole is 80 % of its radius (`slices.innerRadiusRatio`
80), with the measure's own value for the whole visual ([below](#values-of-a-wider-group-than-the-rows)) in the labels' units in the hole ("910K", 28 px Segoe UI
Semibold, #242424, centred; `parts::donut_total`, left out when it does not fit). Pie and donut
legends at the right are a column of 14 px #616161 items 26 px apart, centred on the plot's height
(the base theme's legend `fontSize` 10.5 pt). A column chart's legend at the left or the right is
a column of 12 px items 24 px apart, its title first, starting at the height of a top legend's row;
the plot starts 10.3 px after a left legend's widest label, and a right legend's widest label ends
10.7 px before the content edge (`charts::side_legend`, used by column, bar, line, scatter, ribbon,
pie, donut and treemap charts). A treemap's legend is a row of 14 px items under the tiles, in the
tiles' order (shown by the base theme).

**KPI and treemap.** A KPI's value is 28 px semibold and its goal and distance 16.8 px regular
in the text colour, their centre 23 px under the value's (drawn so since the *Third reading*). Treemap
tile labels are 14 px regular.

**Matrices, slicers and dividers.** Matrix column headers are regular 14 px, rows are not banded,
and the row headers show their + boxes (the base theme's `pivotTable` style). A "between" range
slicer draws round handles 24 px across, white with a 2 px #242424 outline, centred 23.5 px from
the slicer's left and 15.7 px from its right, joined by a 3.5 px #242424 track
(`slicers::range`). A title's divider is 1 px #848484 across the whole visual inside its
border.

**Axes, legends and small multiples.** A log value axis set from 1,000 to 30,000 ends at 30,000,
its ticks 1K and 10K (`charts::value_scale`, in every look). With the value axis off, Desktop draws
no gridlines unless the visual itself sets them on (`data::vis_format`, Fluent 2 only); a theme's
`gridlineShow` does not (`theme.rs`, `visual_format`, G334).

Recorded then, measured in the *Third reading*: small multiples' rules between the panels and
their category labels' rotation; the new card's tiles and the multi-row card's titles and values
(both drawn since). Drawn since (below):
the treemap's details, the gradient legend, the small multiples' shared scale, the scatter's
title and the ribbon's value axis; the matrix's bold total header, its rules and its collapsed
hierarchy were already drawn so when this reading was compared again.

**Recorded items drawn (2026-12-16, branch `fix/g146-recorded-items`).** From the recorded
values alone (`rendertest.json`: `fluent2_layout` `treemap`, `gradient_legend`,
`small_multiples`, `ribbon`; `scatter_titles`), no new Desktop session:

- A treemap with details (a second category column) lays its groups out first (squarified by
  their totals, largest first), then each group's details inside its block; every tile takes its
  group's colour, the legend lists the groups, the group's name sits at its block's top left
  (measured in the *Third reading*) and each detail's name at its
  tile's bottom left, 12.67 px under Fluent 2 (`parts::treemap_groups`). In every look.
- A column or bar chart whose data colours follow a gradient (`data_color`) draws, in its legend's
  row (under the plot with the base theme), the rule field's lowest value, a bar of the gradient
  and its highest value (`charts::gradient_legend`), from the engine's `data.gradient_legend`
  (the field's range over every row and the gradient's colours at its ends and middle,
  [view-snapshot.md](view-snapshot.md)). The labels' formatting (the axis formatter's units) is
  BIcraft's choice; the bar's and the labels' sizes are Desktop's under Fluent 2 since the *Third
  reading* (the classic look keeps a 48 × 8 px bar).
- Small multiples of columns, bars, lines and areas share one value scale (`Axis::shared`: the
  range of every panel's values, `charts::panel_range`) and draw its labels once, beside each
  row's first panel, or under the last row for bars (`Axis::bare`: the other panels keep the
  labels' room, so every plot has the first panel's size; Desktop draws one axis strip beside the
  panels instead, not measured); 100 % charts share theirs
  (0 to 1) the same way; combos keep a scale per panel. In every look.
- A scatter chart's automatic title names its X, Y and size measures in that order ("Units,
  Total and Margin % by Region"; the engine's `ui_lang::visual_auto_title`).
- Under a Fluent 2 base theme the ribbon chart draws its value axis and gridlines as a column
  chart's (`ribbon::ribbon_chart`); the classic look keeps Desktop 2.158's ribbon without them.

With the legend now a column at the right, a pie's plot is as narrow as Desktop's, and a label
that did not fit beside its slice's middle was cut ("(26.51…", "(33.33…": eight render-test
findings, four per Fluent 2 look). Desktop places such labels differently (*Pie and donut
labels* below), now drawn.

### Values of a wider group than the rows

A chart's rows are its smallest groups. Where it draws the value of a wider one, Power BI Desktop 2.161.851.0 asks for that
value; it does not add the rows up, which is right for a sum only (G1170, 2026-12-29). So does BIcraft, with one question more,
under the same filters, and none where the rows are known to add up (a sum or a count of a table's rows, not written as a
percentage) or the chart has no such group. `Dataset::wider` in `data.rs` and `wider` in `page.html` read the answer
(`data.subtotals`). A line or a number that could not be computed is left out, and the visual says so; a waterfall is not drawn then, as its steps start from its columns.

| Drawn | Its value |
|---|---|
| the line of a combo chart with a legend, its labels, tooltips and error bars, in each small multiple | asked by the axis alone |
| the columns of a waterfall with a breakdown | asked by the category alone; the steps are the changes of the items, "Other" the rest of the category's change, so the steps end at the next column; when every item is drawn there is no "Other", and they may not reach it |
| the number in a donut | asked for the whole visual, a negative slice that is not drawn counted; of several values without a category, the first |
| a category of a combo with a legend whose columns have no value | not on the axis, nor among the rows: Desktop joins the line to the rows of the columns |
| a line chart with a legend and its values on the secondary axis alone | its rows, a line for each member of the legend, the axis on the right |
| the total and subtotals of a table, a matrix or a Gantt; the order of an axis sorted by a value; a decomposition tree | asked, as before |
| the average, trend and other lines of the analytics | worked out from the values drawn |
| the last column of a waterfall without a breakdown; the shares of a pie, a donut or a 100 % chart; the height and the total label of a stack; ribbons, funnels, treemap groups | added up, as Desktop does |

#### Pie and donut labels (2026-12-16, Desktop 2.161.732.0)

Power BI Desktop 2.161.732.0 (Store, French UI), 2026-12-16: the render test report's four pies
and donuts and three extra pages of our own (not committed: pies and donuts of 3 to 10 slices of
one-table data, 200 to 970 px wide and 200 to 430 px tall, legend at the right or off, labels in
the base theme's "Data value, percent of total" style, the category style and all details),
saved as a PBIX by `bicraft-cli`, captured with `oracles/render-oracle/capture.mjs` and read from
the page's DOM (label texts and boxes, the leader polylines, the slices' paths). 23 pies and 137
labels are recorded with the pie's centre, radius and label box in `rendertest.json`
(`fluent2_layout.pie_labels`). In our words:

- **Leader and text.** A leader starts on the label's angle at 1.025 radii, runs out along it to
  1.125 radii, then 12 px across, away from the pie; the text starts 4 px after it, on the
  right of a right-hand label and ending there on the left. A label's lines are 17.33 px apart
  and centred on the leader's end. Labels are 9.5 pt (12.67 px) Segoe UI, regular, #616161; the
  leader is a thin #242424 line drawn light grey. Percentages of the total have up to two
  decimals, trailing zeros dropped ("(15,1%)", "(45,2%)").
- **Where along the slice.** A label's angle is its slice's middle, or a quarter or three
  quarters of the way along the slice (no other angle was seen in 137 labels). Labels near the
  middle of a wide plot stayed at the middle; a label at the middle that would reach far toward
  the plot's side moved to a quarter or three quarters, the one that reaches least, even when it
  would have fitted ("40K (39,33%)" moved off 162° in a 500 px pie).
- **Wrapping, cutting, leaving out.** A label that does not fit on one line wraps after its
  value (or its category, for all details): "30K" over "(29,66%)", "Birch" over "30K (29,66%)".
  One that does not fit on two lines either is cut with "…" a few pixels short of the plot's
  side, a percentage inside its parentheses ("(39,3…)", "182K (1…)", "70K (…)", "C…"). Labels
  that find no room clear of the others are left out (in a 220 × 200 pie of three slices only
  the largest kept its label, "70K (…)"; the smallest slices of a 10-slice pie lost theirs).
  Labels never overlap one another and stay inside the plot (the visual less its padding, the
  legend and the title).

A later reading (2026-12-17, Desktop 2.161.732.0, French UI) made the 57 pies of the two earlier
readings again with 16 more of our own (50/50 and near ties, small slices to the right, left and
top, 8 to 16 even slices, long category names, category-only labels) on ten synthetic pages
(not committed), and read each pie's own plot box from the page and its slices in their drawing
order, by category. 73 pies and 377 labels are recorded in `rendertest.json`
(`fluent2_layout.pie_labels`, which replaces the second reading's `pie_labels_more`). In our
words:

- **Leaders are always straight.** Every leader runs along its angle from 1.025 to 1.125 radii,
  then 12 px across; every angle is a slice's middle, quarter or three quarters. The moved texts
  and bent leaders the second reading reported came from reading the slices in the wrong order.
- **The middle first.** A label stays at its slice's middle on one line when it fits there with
  about 7 px to spare toward the plot's side (kept with 7.34 px, moved or cut with 6.6 px) and is
  clear of the labels before it; on two-slice pies this holds up to 0.94 of the plot's half width.
- **Ties.** Where three quarters and a quarter reach as far (a 50/50 pie), the first slice's label
  takes three quarters and the second's a quarter.
- **Not explained.** On the first reading's pies, 19 labels that fit at the middle with 7 to
  28 px to spare were moved toward the nearer vertical or wrapped (e.g. "40K (39,33%)" at 162° in
  a 500 px pie); neither the reach, the room left, the slices' sizes nor their neighbours
  separates them from the 167 labels kept at the middle.

BIcraft follows this under the Fluent 2 base theme (`pie_labels`): the leader, text gap, line
pitch, label size and percentages as measured; each label in the slices' order goes to its
slice's middle on one line when it fits there with 7 px to spare, else to the place (middle,
three quarters, a quarter) and form (one line within 0.86 of the plot's half width, before two
lines) that reaches least among those inside the plot with 7 px to spare and clear of the labels
placed before it, else is cut where it has the most room, else left out (also when cut down to a
lone "…"). The 7 px and 0.86 are BIcraft's reading, not Desktop's rule: replayed with Desktop's
own centres, radii, plot boxes and texts, 322 of the 377 labels take Desktop's place and form,
against 307 with the rule of 2026-12-16 (`pie_labels::tests`). The others: the unexplained moves
above, and labels Desktop cuts or leaves out in crowded pies where BIcraft finds room. The
classic look keeps its own labels (not observed again).
Inside labels ("inside", "prefer inside") follow Desktop since the *Third reading* below. The
pie's radius was BIcraft's already within 2 px on all but one case (a 900 × 360 pie of 10
slices: Desktop 105.6 px, BIcraft about 115; the third reading found the radius rule right and
the plot box different).

#### Gauge (2026-12-16, Desktop 2.161.732.0)

Power BI Desktop 2.161.732.0 (Store, French UI), 2026-12-16, a synthetic page of cards, a KPI
and two gauges ("Margin %" from 0 % to 100 %; "Total and Goal" from 0 to 2M with a target),
read from the text Desktop drew: the ends and the target are 16.8 px Segoe UI regular in
#616161 (the theme's `foregroundNeutralSecondary`), and the callout is in the light face of
Desktop's StandardFont in the same #616161, its size set by the hole (58 px on the render test
report's Margin gauge, 52.2 px on a smaller one, 46 px on the "Total and Goal" gauge).
`rendertest.json` `fluent2_layout.gauge` keeps the values.

Under the Fluent 2 base theme BIcraft now draws the ends and the target at 16.8 px, leaves the
room under the arc their row needs (the row's centre 13.3 px under the ends), and draws the
callout in Segoe UI Light in the secondary text colour, still sized by the hole (its rule,
*Gauge* under the layout rules below, is unchanged; Desktop's StandardFont is not ours to
ship). The places of the ends and the target were not measured again.

#### Third reading (2026-12-16, Desktop 2.161.732.0)

Power BI Desktop 2.161.732.0 (Store, French UI), 2026-12-16: the render test report with four
extra pages of our own (not committed: pies of 3, 5 and 10 slices at six sizes, inside labels
on pies of 5 and 10 slices and a donut of 3, waterfalls with a breakdown and `maxBreakdowns`
unset, 2 and 10, and new cards of 1 to 3 values at four sizes), saved as a PBIX by
`bicraft-cli`, captured with `oracles/render-oracle/capture.mjs` and read from the page's DOM
(boxes, computed styles, the SVG paths). Sizes are page pixels; the values the tests read are in
`rendertest.json` (`fluent2_layout`: `new_card`, `multi_row_card`, `kpi_goal`, `pie_radius`,
`pie_inside`, `small_multiples_rules`, `gradient_legend_bar`, `treemap_group_label`,
`waterfall_breakdown`, `ribbon_bands`). In our words:

- **New card.** No frame round the visual. Its values are tiles in one row whatever the visual's
  shape, each `floor((width − 8 (n − 1)) / n)` px wide and the visual's full height, 8 px apart:
  white, rounded 8 px, a 1 px #E6E6E6 outline. In each tile the label (16 px Segoe UI, #616161)
  sits over the value (28 px Semibold, #242424), 17 px from the tile's left, the pair centred on
  the tile's height; long texts are cut with "…". **Drawn** under the Fluent 2 base theme
  (`bodies::card_new_body`, the theme's `cardVisual` style without frame); the classic look keeps
  its own tiles.
- **Multi-row card.** Each card starts with a 2 px #BDBDBD rule at its left; its title (16 px
  regular, the first data colour #118DFF) and its items (value 16.8 px #242424 over its name
  16.8 px #616161, lines 22 px apart, up to three a row) start 12 px after the rule; the title's
  line is 16 px, the items start 21 px under its top, and cards are 85 px apart; a scrolling card
  shows an 8 px #ADADAD thumb. **Drawn** under Fluent 2 (`bodies::multi_row_fluent2`; the title in
  Segoe UI, Desktop's StandardFont not being ours to ship).
- **KPI goal.** The goal line's centre is 23.0 px under the value's line centre on three KPI
  sizes. **Drawn** (`parts::kpi_chart`, from the value font's own metrics; it was 24.8 px). The
  KPI's title (20 px) sits on a 22 px line, where BIcraft's title band was 28 px (its text's line
  box 26.6 px), which put the body about 6 px lower. **Drawn** under Fluent 2: a KPI's title line
  is 1.1 times its size (`lib::FLUENT2_KPI_TITLE_LINE`, 22 px for the base theme's title; only
  that size was measured); other visuals keep their title line.
- **Pie radius.** Desktop's radius on six pies (900 × 360 to 300 × 300, 3 to 10 slices) is
  BIcraft's rule (80 % of the plot's smaller side over 2 plus a logistic of its aspect) applied
  to Desktop's plot box, within 0.1 px: the rule stands; where BIcraft's radius differs, its
  plot box differs (legend and title room). Outside labels are #616161 (BIcraft drew #666666;
  **drawn** #616161 under Fluent 2).
- **Inside labels.** Each label is two lines, the value over the percent, 12.67 px white, 15.33 px
  apart, on a box of #E6E6E6 at 50 % opacity 4 px wider than the text on each side and 2 px
  taller above and below; the box is centred on the slice's middle angle at half or three
  quarters of the radius, by turns from the last slice (the last at half, the one before at three
  quarters, and so on; a donut's in the middle of its ring). A label whose text would overlap one
  placed before it is left out; a line whose box would reach past the pie's left or right is cut
  with "…" ("(26,…)"), while one may reach past the arc above or below. With "prefer inside" the
  labels left out are drawn outside as outside labels are. All 15 recorded inside labels follow
  this. **Drawn** under Fluent 2 (`pie_labels::place_inside`, `draw_inside`); the classic look
  keeps white text on a dark box.
- **Small multiples.** Panels are parted by 1 px #D1D1D1 rules: a vertical one in the middle of
  the 25 px gap between two panels' plots (12 px after the left plot's end), from 11 px above
  the panel titles to 11 px under the plots; a horizontal one between rows. Panel titles are 12 px
  #242424, 5 px into the panel. Category labels turn the same way in every panel (columns' region
  names at −90°; lines' and bars' labels flat). **Drawn** under Fluent 2: the 25 px gap, its
  rules (vertical between two panels, horizontal between rows, on whole pixels) and the titles
  (`lib::small_multiples`); a vertical rule runs from 11 px above its panel's title line (never
  above the body or into the gap's upper half) to 11 px under the plot the chart reports
  (`Canvas::plot_bottom`; a panel without a plot keeps its full height); column and combo panels
  turn labels that do not lie flat or wrap to −90° (`Axis::upright`), so every panel turns them
  alike. The classic look keeps its own rules and turns.
- **Gradient legend.** At the plot's bottom left: the lowest value, 3 px, a 72 × 18 px bar of the
  gradient, 3 px, the highest value; the values 12 px #616161, centred on the bar. **Drawn** under
  Fluent 2 (`charts::gradient_legend`); the classic look keeps its 48 × 8 px bar.
- **Treemap group label.** A group's name (14 px) sits with its line box 5 px from its block's
  left and 3.66 px under its top. **Drawn** under Fluent 2 (`parts::treemap_chart`).
- **Waterfall breakdown.** The first category is a column from zero in the total colour. Each
  next category gets, for each breakdown item, its change from the previous category: the
  `maxBreakdowns` largest by size (5 when unset), one "Other" step for the rest of the category's change, these
  steps in decreasing order of their change (Other among them by its own value), then the
  category's own total column; no final total. Other is #FDCFB4 whatever its sign; the legend
  lists Increase, Decrease, Total and Other. Labels turn −35°, or −90° with a scroll bar when
  crowded. **Drawn** in every look (`charts::waterfall_breakdown`, `waterfall_chart`): the engine
  sends `breakdown.maxBreakdowns` as `format.waterfall.max_breakdowns`
  ([view-snapshot.md](view-snapshot.md)); replayed on the render test report's data (Total by
  Region with Product), the three recorded cases give Desktop's steps and order. Other is #FDCFB4
  in every look (only Fluent 2 and dusk were captured). The labels' −35° and −90° turns and the
  scroll bar: measured and drawn since (*Waterfall breakdown labels* below).
- **Ribbon.** The ribbon chart lays its columns with an inner padding of 60 % (5 categories on a
  329 px plot: 22.69 px columns 63.27 px apart), the ribbons filling the gaps. **Drawn** under
  Fluent 2 on a category axis (`ribbon::columns`); the classic look and a date axis keep their own
  spacing.

#### Waterfall breakdown labels, KPI title lines, Fluent 2 details (2026-12-17, Desktop 2.161.732.0)

Power BI Desktop 2.161.732.0 (Store, French UI), 2026-12-17: a synthetic report of our own (not
committed: six pages on the Fluent 2 base theme, a table of regions, long region names,
categories, products, an 8-item field, month codes and month names), saved as a PBIX by
`bicraft-cli`, captured with `oracles/render-oracle/capture.mjs` and read from the page's DOM
(text boxes and rotations, SVG shapes, strokes and fills). Sizes are page pixels; the values the
tests read are in `rendertest.json` (`fluent2_layout`: `waterfall_labels`, `kpi_goal.title_lines`,
`fluent2_details`). In our words:

- **Waterfall breakdown labels.** Thirteen waterfalls with a breakdown (250 to 1,240 px wide).
  Every step has its own label under its bar: the item's name under a change ("Autre" under
  Other), the category's name under its column. The labels lie flat when each fits its step;
  else they turn −35° when every step fits the plot, −90° with a scroll bar when not. A plot of
  `len` px shows every step while there are at most `⌊len / 20 − 0.6⌋` (an empirical fit of the
  eight scrolling cases), else that many, `len / (shown + 0.3)` apart, the first bar 0.4 step in,
  each bar 10 px wide, and an 8 px scroll bar under the labels, its thumb `shown / steps` of the
  track. A −90° label starts 6.3 px under the plot and the band holds the longest label, then
  12 px to the scroll bar; a −35° label's box has its top 1.6 px under the plot. The value axis
  spans the steps' ends and the columns' tops, not zero (70K to 86K for steps between 74K and
  85K, the columns cut at the plot's bottom). The automatic title names the breakdown after the
  category ("Total par Region et Category"). **Drawn** (`axes::Bands::stepped`,
  `axes::step_labels`, `charts::waterfall_chart`; the title in the engine's
  `ui_lang::role_class`): the steps shown, their bars and step match the eleven recorded plots
  within 0.1 px, every step its label at its bar's centre, flat, −35° or −90° as Desktop
  chose, the axis without zero, and since 2026-12-17 the 8 px scroll bar, its track #E1E1E1 at
  50 % and its thumb black at 24 % over it (`axes::stepped_scroll_bar`; other charts keep the
  9 px bar measured on 2.158). A turned label that would hang past the body's left edge is cut
  there. A later reading (2026-12-17, 24 waterfalls of our own 480 to 720 px wide, first
  region names from 2 to 35 characters, value axes whose labels are 19.4 to 37.3 px wide;
  `rendertest.json` `waterfall_labels.first_turned`) found the rule for −35° labels: when the
  first label does not fit, the plot starts 45 px past the plot box's left edge (the visual's
  edge plus its 16.23 px padding), whatever the value axis's width, unless the axis takes more
  (48 px beside 37.3 px labels); a first label that fits ("Ab") moves nothing, and no move part
  of the way was seen. The first label is then cut so that its run across (its width times
  cos 35°) stays within its bar's centre less 9.06 px from the plot box's edge (16.0 to 16.2 px
  past its text's anchor, on 20 cut labels): "Central m…" at 480 and 560 px, "Central me…" at
  640, "Central met…" at 720. **Drawn** since then (`charts::turned_plot_left`, the first
  label's cut in `charts::waterfall_chart`): the first bars of the 18 shifted waterfalls within
  1.5 px of Desktop's, the first labels cut to that room in BIcraft's own font
  (`a_waterfall_moves_its_plot_for_its_first_turned_label`). Not explained: a 560 × 450
  waterfall cut its first label shorter ("Central …") than the 250 and 330 px high ones. The
  HTML viewer (`page.html` `waterfallChart`) draws the same 8 px bar under Fluent 2 (`STEP_BAR`)
  and moves its plot for a first −35° label (`turnedPlotLeft`) since 2026-12-21
  (`a_waterfalls_breakdown_scrolls_over_the_fluent_2_bar`,
  `a_waterfalls_first_turned_label_moves_its_plot_right`, `crates/view/tests/page.rs`).
- **KPI title lines.** Six KPIs with their title at 9, 12, 15, 18 and 24 pt (12 to 32 px): the
  subtitle's line starts 14, 18, 22, 26.66 and 34.66 px under the title's (the title's text box
  and 2 px); the body moves down by half the change. **Drawn** under Fluent 2: a KPI's title
  line is interpolated between the measured sizes (`lib::fluent2_kpi_title_line`).
- **Fluent 2 details.** Area, stacked and 100 % stacked areas and both combos draw 3 px lines
  (as BIcraft did); every area, a lone series' too, is filled with its line's colour at 40 %
  opacity and follows the line's shape (smooth when `lineChartType` is unset or smooth, steps,
  straight segments), as BIcraft drew them already except the lone area's fill (30 %). A text
  box's text without a set size is 14 px Segoe UI regular #242424, its lines 18.65 px apart
  from the box's top left. **Drawn** under Fluent 2: the lone area at 40 % (`charts`), the text
  box's 14 px (`bodies::text_body`); the classic look keeps its 30 % and the theme's size.

## Fidelity oracle (Power BI Desktop)

`oracles/render-oracle/` compares the renderer with Desktop's own rendering:

1. `cargo xtask oracle-gen synth` writes a synthetic report (one page per family: cards/KPI/gauge, bars and columns,
   lines/areas/combo, pie/donut/treemap/funnel/waterfall/scatter, table/matrix/slicer/shape/button,
   then the cartesian stress pages Stress, Labels, Combo and Axes) whose data is an M literal, and the visual rectangles; `bicraft-cli run --file` builds the PBIX
   (DataModel included, so Desktop opens it with data). The report has no theme collection, so
   Desktop draws it in its classic look.
2. `bicraft-cli render synth.pbix --out ours` renders it.
3. `capture.ps1` opens the PBIX in Desktop 2.158 and captures each page **without the screen**
   (the session's screen is off or locked): Desktop's report view is a WebView2 page; Desktop is
   started through its app execution alias with `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` set for
   that process only (`--remote-debugging-port`, `--force-color-profile=srgb`), and
   `capture.mjs` clicks each page tab and takes `Page.captureScreenshot` of the report canvas.
   File > Export > Export to PDF driven through UI Automation was tried first: the menu items
   are reachable, but no Save dialog ever appears while the screen is locked. Without the sRGB
   flag the captures carry the display's colour profile (the classic teal #01B8AA came out as
   #63B5AA), which skews colour comparisons.
4. `cargo xtask render-compare DESKTOP OURS LAYOUT` (Rust, `xtask/src/rcmp/`) scales each
   capture to the render's size and scores every visual rectangle; see *Comparison method*.
   `--diff` writes Desktop | BIcraft | difference crops side by side, `--json` the full report,
   `--min-sim` / `--floors` make it return non-zero on a regression.

### Comparison method

Each capture is resized to the render's size (Pillow's bicubic filter: Keys a = −0.5, separable,
fixed-point weights) and both images are cropped to every visual rectangle of the layout. Per
visual:

| Metric | Definition | Reads |
|---|---|---|
| `sim` | 1 − mean \|grey(Desktop) − grey(ours)\| / 255, grey = ITU-R 601 luma, after a 2 px box blur | overall likeness; tolerant of anti-aliasing |
| `ink` | intersection over union of the ink masks: pixels whose grey differs from the crop's median by more than 24, dilated 2 px | whether marks are where Desktop has them (1–2 px offsets tolerated); meaningless on a box filled with one colour (shape: 0) |
| `ssim` | mean SSIM of the grey crops (Wang et al. 2004: 11×11 Gaussian window, σ 1.5, K1 0.01, K2 0.03, L 255; valid windows only, no padding); none below 11 px | structure: edges, text strokes, thin lines; much stricter than `sim` |
| `ΔE00` | mean CIEDE2000 (sRGB, D65) over the pixels that are ink in both crops (masks not dilated), on the box-blurred colours | colour fidelity of the shared marks; CIEDE2000 rather than CIE76 because the palette has saturated blues and greys where CIE76 overstates differences |
| text | matched share of the larger of the two text lists, plus missing, extra and differing runs | strings, sizes, colours, weights, positions |

`sim` and `ink` reproduce the earlier Python script's arithmetic (Pillow's luma, box blur and
rank filter, numpy's median, Python's rounding of the crop box): on the three oracle reports
(141 visuals) both agree with it to the fourth decimal.

The text check compares Desktop's DOM text (capture.mjs: computed family, size, weight, colour and
box of every visible text node, converted to report pixels with the canvas width and the
element's screen scale) with the runs the renderer drew (`report.render {text_dump: true}`,
`bicraft-cli render --text-json`: string, family, px size, weight, colour and line box of each run).
Runs belong to the visual whose rectangle holds their centre. Strings match after whitespace
normalisation (no-break and thin spaces), equal strings pair by nearest centre, and a run of ours
ending in "…" matches the Desktop string it starts (Desktop truncates in CSS, its DOM keeps the
whole string). A pair *differs* when the size is off by more than 0.5 px, the colour by ΔE00 > 3,
the weight or base family differ (`Segoe UI Semibold` = Segoe UI 600; the comparison counts
`wf_standard-font` as BIcraft's `DIN` and `wf_standard-font_light` as Segoe UI Light), or the box centre moved more than 3 px.

Limits: the captures come from one machine (Desktop 2.158, French UI, sRGB forced, 150 %
display scaling, so a 1920-wide capture resized to 1280); text drawn inside images or canvases
(none in these reports) is invisible to the text check; Desktop's line boxes include its line
height while ours are ascent + descent, so vertical offsets of a pixel or two are normal; strings
formatted differently (en-US numbers in a French UI, M10.1) count as missing + extra. The
captures are Microsoft-rendered and stay local (`%BICRAFT_TESTDATA%\render-oracle`, see
`tools/render-oracle/README.md`); `cargo test -p xtask oracle` re-renders the three reports and
holds per-family floors (`tools/render-oracle/floors/`), and skips without them. The committed
goldens (`crates/render/tests/golden`) remain the Linux CI guard.

First run of the full method (2026-10-14, renders in fr-FR, sim / ink / SSIM / ΔE00 / text):
synthetic report 0.988 / 0.85 / 0.87 / 1.9 / 0.67 (413 of 661 Desktop texts matched; most
misses are en-US number and date formats), parts 0.992 / 0.80 / 0.90 / 2.6 / 0.80, slicers
0.995 / 0.84 / 0.92 / 3.1 / 0.69. The text check found pie, donut and funnel labels drawn at
11.04 px in Segoe UI where Desktop uses 12 px `wf_standard-font`: they are now 12 px `DIN`
(classic look; Segoe UI stands in at DIN's width, so the pixels did not change), the funnel's
rates and after-bar labels #777 like its categories.

Re-run after the later renderer changes of the same day (date-axis label gap, scrolled-label
angle, model culture): a 12-month date axis whose labels fit their category but not with the
0.4-font-size gap word-wrapped every month ("May / 2025") where Desktop shows every other month
flat, so a date axis now thins its labels at that gap (line, area and stacked area back above
their floors: ink 0.52 → 0.85 on line charts); a 28-category chart that scrolls turned its labels
35° where Desktop turns them 90° (the scrolled band step, 20.7–21.5 px, sits just above
1.9 × 8 pt), so a scrolling chart decides on its preferred category width (sim 0.875 → 0.976,
text 18/33 → 33/33). The KPI goal's distance keeps the culture's percent pattern ("-33,33 %",
as Desktop; a value's `0.0%` format string stays "38,0%"). With numbers in the model culture
(fr-FR on the parts report) the KPI value reads "78 270" like Desktop; on `kpi_trend`, whose ink
masks barely overlap (5 %, the trend area flips the crop's median), ΔE00 moved 15.4 → 17.0, so
that one ceiling was raised to 18 (`floors/parts.json`); every other floor is unchanged.

Grids (2026-10-14, `oracle-gen grids`, set `grids`: 34 tables and matrices on 5 pages: scroll thumbs
at 20 to 1000 rows, wide grids, matrix subtotal options), sim / ink / SSIM before → after the
grid work: 0.958 / 0.47 / 0.61 → **0.981 / 0.77 / 0.73**; on the synthetic report tables
0.659 → 0.781 ink, matrices 0.559 → 0.734 ink (ΔE00 7.7 → 4.7, classic grid text #333333). The
text check also found pie and donut inside labels drawn at weight 600 and funnel values at 700
where Desktop draws 400 (unless `labels.bold`): pie inside labels 0.12 → 1.00 matched texts.
Those families' floors were raised; none was lowered.

The same steps ran, locally only, on a real themed report (115 visuals on 10 pages, never
committed or quoted). Desktop draws numbers, dates and automatic titles in its UI culture
(French here) while `report.render` then rendered in en-US (it now formats in the model's
culture); those text differences are included in the scores below.

### Results (Desktop 2.158)

Per family, synthetic report (sim / ink):

| Family | sim | ink | Family | sim | ink |
|---|---|---|---|---|---|
| card | 0.991 | 0.59 | pie | 0.978 | 0.81 |
| card (new) | 0.985 | 0.63 | donut | 0.966 | 0.68 |
| multi-row card | 0.977 | 0.33 | treemap | 0.978 | 0.89 |
| KPI | 0.989 | 0.90 | funnel | 0.962 | 0.84 |
| gauge | 0.971 | 0.36 | waterfall | 0.992 | 0.90 |
| clustered column | 0.989 | 0.93 | scatter | 0.992 | 0.29 |
| stacked column | 0.990 | 0.93 | table | 0.991 | 0.48 |
| 100 % column | 0.991 | 0.96 | matrix | 0.982 | 0.40 |
| clustered bar | 0.983 | 0.89 | slicer (list) | 0.997 | 0.85 |
| stacked bar | 0.986 | 0.91 | text box | 0.997 | 1.00 |
| 100 % bar | 0.979 | 0.92 | shape | 0.995 | – |
| line | 0.994 | 0.64 | button | 0.979 | 0.74 |
| area | 0.975 | 0.93 | stacked area | 0.992 | 0.98 |
| line and column | 0.994 | 0.96 | | | |

Means: synthetic report 0.930 → **0.970** sim, 0.46 → **0.64** ink (the first figures are the
viewer's drawing ported as is, measured on the colour-managed captures), then **0.981 / 0.79**
after the text work below (the 6-page report with the stress page, together with the chart
helpers' changes of the same day); real report 0.898 →
**0.959** sim, 0.41 → **0.45** ink. On the real report the weakest families are columns and
line-and-column combos (0.85–0.91: bar widths and axis label rotation), 100 % charts (0.88) and
the gauge (0.90 then; 0.968 with the snapshot's `gauge` keys and Desktop's layout, below).

Cartesian charts (bars and columns rows above, with the cartesian rules below; plus the stress
pages of `oracle-gen synth`: 36 categories with a scroll bar, long labels turned 35° and 90°, word-wrapped
labels, data labels in each position with units, precision, background and per-series
settings, combos with two axes, per-series dashes and markers, columns on a date axis, and eight
value axes ending at different distances from a tick): every column, bar and combo visual 0.976
or more (Stress page 0.87–0.89 before). Real report, family means before → after: clustered
column 0.855 → 0.969, stacked column 0.909 → 0.976, stacked bar 0.933 → 0.971, clustered bar
0.927 → 0.970, 100 % bar 0.881 → 0.970, 100 % column 0.885 → 0.962, line-and-clustered-column
0.878 → 0.967, line-and-stacked-column 0.888 → 0.964, area 0.948 → 0.960, waterfall 0.951 →
0.963.

Slicers (`cargo xtask oracle-gen slicers`, 41 slicers on 10 pages, French Desktop UI,
rendered with `--lang fr-FR`, numbers and dates still formatted en-US (M10.1), sim / ink): list
0.997–0.998 / 0.90–0.94, with "Select all" 0.997 / 0.94, single select 0.998 / 0.93, inverted
0.997 / 0.93, hierarchy 0.998 / 0.93, search box 0.998 / 0.93–0.94 (`search_box`), header off
0.998–1.000 / 0.77–0.94 (`header_show`), tiles 0.995–0.999 / 0.93, button slicer 0.996 / 0.74,
new list slicer 0.999 / 0.87, dropdown 0.996–0.998 / 0.94, between / before / after on numbers
and dates 0.993–0.996 / 0.90–0.95, filter-only ranges (shown as the whole domain) 0.992–0.993 /
0.92–0.94, displayed ranges (`numericStart`/`startDate`…, the slider on the column's `domain`)
0.992–0.998 / 0.69–0.77 (number and date formats), relative date unset 0.995 / 0.82, relative
date with settings (last 3 months, next 7 days, last 7 days, this week, this month) 0.995–0.996 /
0.82–0.87, text slicer 0.993–0.994 / 0.53–0.54; mean 0.996 / 0.86.

Parts, indicators and cards (`cargo xtask oracle-gen parts`, 49 visuals on 8 pages: pie
label styles, positions, legend and start angle, donut holes, gauges with literal and
field-bound min / max / target, new-card layouts, rows tables and accent bars, multi-row cards,
KPI variants, funnels, treemaps; French Desktop UI, sim / ink): pie 0.992–0.998 / 0.95, donut
0.991–0.997 / 0.94, gauge 0.985–0.992 / 0.52, new card 0.987–0.995 / 0.78, multi-row card
0.990–0.998 / 0.79, KPI 0.986–1.000 (ink is meaningless on the filled trend area), funnel
0.969–0.992 / 0.89, treemap 0.982–0.987 / 0.95; mean 0.966 → **0.992**. On the real report: gauge
0.90 → 0.968, pie 0.989, donut 0.989, treemap 0.990, KPI 0.98, new cards 0.945–0.985 (French
number formats), funnel 0.958 (its label style is not read yet).

### What the oracle changed

- **Text styles from Desktop's DOM.** The capture can also read every text node's computed
  font family, size, weight and colour from the report page. In the classic look, Desktop draws
  axis labels, legend items, table and matrix cells and data labels at 8 pt (10.67 px; the
  renderer had 9 pt), titles at 9 pt (12 px), and legend items and titles in #666. Card callouts
  use `wf_standard-font` at 27 pt, KPI and gauge callouts use `wf_standard-font_light` (Segoe UI
  Light) at 45 pt, and pie, donut, funnel and treemap labels are 9 pt. Classic tables keep 17 px
  rows and 6 px cell padding at 8 pt. Regular text had been drawn with the Light or Semilight
  face because weight matching was wrong. Fixing both took tables from 0.48 to 0.69 ink and
  matrices from 0.40 to 0.59.
- **Category order.** Without a `sortDefinition`, Desktop queries bar, column, pie, funnel,
  waterfall charts and treemaps in category order (the treemap lays out by size but colours in
  that order). The snapshot producer sorted those by value; it now follows Desktop
  (`crates/engine/src/preview.rs`, docs/history/view-snapshot.md).
- **Reports without a theme** use Desktop's classic look: palette #01B8AA, #374649, #FD625E,
  #F2C80F…, light grey regular titles (#C8C8C8, about 9.5 pt), grey axis labels (#777777),
  solid #EAEAEA gridlines, compact tables (columns sized to their content, accent rules, banded
  rows), "good" #3BB44A.
- **Container.** The report's padding (`visualContainerObjects.padding`, theme included; new in
  the snapshot), title at the padding, an empty subtitle showing the automatic title on charts,
  8 px under the header.
- **Axes.** Solid gridlines; "auto" display units on axes past 2 000 (K, Desktop 2.160.1233.0:
  [formats/chart-labels.md](../formats/chart-labels.md#value-axes-write-thousands-past-2000-2026-12-08))
  and from 100 000 (M, so 300 000 is 0.3M) with uniform decimals; the axis' `labelDisplayUnits` (new in the snapshot);
  line axes start at zero when the data are mostly positive; a continuous date axis labels
  round dates ("Jan 2025", "Jan 5"), never turned ("Continuous date axes" below); scatter axes hug the data and show axis
  titles. Value domains, ticks and category layout: "Cartesian charts" below.
- **Cartesian charts** (`axes.rs`, measured on Desktop's own SVG through the DevTools port: tick
  positions, bar rectangles, label transforms, 23 synthetic and 12 real charts).
  - *Value axis.* BIcraft's fit to these captures uses d3's published algorithms (ported, BSD-3-Clause,
    THIRD_PARTY_NOTICES.md), chosen because they matched the measured ticks best: the domain is
    d3 v3's nice range of the data with 3, 5 or 8 intervals (a
    vertical axis under 150 / 300 px, a horizontal one under 300 / 500 px); the ticks are
    d3-array's tick increment for 3 or 5 intervals of that domain, and d3 v3's step for 2 (the
    short axes: Desktop 2.160 drew 50 and 100 on a line axis over 40–100, where the increment
    gives 40 to 100 by 20), so the axis may end between ticks
    (224.7K on 272 px: domain 0–250K, ticks every 100K; 1,230 on 202 px: 0–1,400, ticks every
    500). Column and line axes alike; a line axis is the data range made nice, not widened to
    zero (Desktop 2.160, [formats/pbir.md](../formats/pbir.md#chart-specifics-page-types-interactions-mobile-layout)).
    An axis whose start or end is set ends at the data's highest value, not made nice
    (Desktop 2.160.1233.0, [formats/chart-labels.md](../formats/chart-labels.md#an-axis-with-a-set-start-ends-at-the-data-2026-12-10)).
  - *Categories.* d3 v3's `rangeBands` (ported; chosen because it matched the measured bars
    best) with the category axis' `innerPadding` (20 % by default) and
    an outer padding of 0.4 categories each side; a bar is 0.966 of its slot. Categories never
    get narrower than `preferredCategoryWidth` (20 px): the chart then shows one category fewer
    than fit and a 9 px scroll bar (track #F4F4F4, thumb #C4C4C4) under the columns or right of
    the bars. A column chart with both axes hidden has no outer padding: its categories run
    edge to edge (the first bar at the plot's start, the last bar's end at its end) and it
    scrolls only when a category would be narrower than 20 px, as many as fit then (Power BI
    Desktop 2.160.1151.0, 2026-12-04: four of five regions on a 92 × 40 visual, 21.6 px each;
    five on 140 × 40, 184 × 80 and 200 × 150, BIcraft within 0.3 px). There, Desktop draws the
    scroll bar's thumb darker, about #707070 (BIcraft draws #707070, the `Ctx` token
    `scroll_thumb_bare`), and no gridlines (observed 2026-12-04, Desktop 2.160.1151.0). Its plot
    is lower too, measured on 2026-12-13 (Power BI Desktop 2.160.1233.0, `cargo xtask oracle-gen
    charts`, page Bare: six such charts, title hidden, values 40, 60, 100, 80 and 20, the drawn
    columns' boxes read from the page's DOM): the plot's top is 14 px below the visual's top at
    every size (92 × 40, 140 × 40, 184 × 80, 200 × 150, 300 × 200, 92 × 60), its bottom 6 px
    above the visual's bottom, and when the chart scrolls (92 × 40 and 92 × 60) the scroll bar is
    10 px thick and ends 5 px above the visual's bottom, the plot ending 6 px above it: a 5 px
    plot on 92 × 40, where Desktop still draws its four columns. BIcraft draws the same
    (`axes::BARE_TOP`, `BARE_BOTTOM`, `SCROLL_BARE`, `BARE_SCROLL_GAP`), within a pixel on the
    six sizes. Clustered series share
    the bar without gaps. Columns on a continuous date axis sit at
    their dates from edge to edge, 13 px short of the right edge, like line charts' date axes.
  - *Chart text size.* Axis labels, legends and data labels are 9 pt (12 px; 8 pt in the classic
    look) whatever the theme says: with Fluent2-CY26SU08 as base theme and a custom theme whose
    `textClasses.label` is 10.5 pt, whose `*` `categoryAxis.fontSize` is 14 and whose per-type
    `valueAxis.fontSize` / `legend.fontSize` are 10.5 and 11, Desktop 2.158 still drew every axis
    label and legend item at 12 px (its DOM's computed style), while the theme's title size and
    axis label colour applied. A visual's own `fontSize` applies. The snapshot's axis
    `font_size` therefore comes from the visual only; tables keep the label class size. A custom
    theme without a base theme does set them: Desktop 2.160.1233.0 drew its `*` sizes
    ([formats/chart-labels.md](../formats/chart-labels.md#a-custom-theme-without-a-base-theme-sets-the-axis-label-sizes-2026-12-10)),
    and Desktop 2.161 a custom theme's `*` category size over a Fluent 2 base theme
    ([formats/chart-labels.md](../formats/chart-labels.md#bars-without-a-value-axis-labels-their-room-and-the-themes-sizes-2026-12-23)).
  - *Category labels* (8 pt, #777): flat when every label fits its category with a gap of 0.4
    font sizes (4.8 px at 9 pt; 43.6 px "2025-01" labels: flat on 54 px categories, turned on 47 px ones);
    else word-wrapped when every word fits ("Public Sector / Organizations"); else turned 35°
    (90° when a category is narrower than 1.9 font sizes: 90° on 20 px at 8 pt, 35° on 24.2 px
    at 9 pt; a scrolling chart compares its preferred category width, 20 px, not its slightly
    wider laid-out step), the turned labels' end at the category centre, cut
    with an ellipsis to a quarter of the chart's height, which is reserved under the plot; the
    plot moves right so that the first 35° label stays inside, 8 px beyond its end beside a value
    axis. With the value axis hidden the label may end at the plot's start: Desktop
    2.160.1151.0 (2026-12-04) put the first column of a 200 px chart of five regions 23 px from
    the visual's edge, where the 8 px put BIcraft's at 32 px; without them BIcraft draws it at
    23 px on five regions named "Europe" to "Oceania" (which regions Desktop drew is not
    recorded; reading the 9 px as those 8 px is BIcraft's rule from that one measurement). Date axes skip labels by 1, 2, 3,
    6 or 12 periods as soon as they would not keep the 0.4-font-size gap (never word-wrapped). Horizontal bars: labels right-aligned 9.5 px from the plot, their column at
    most `maxMarginFactor` of the width.
  - *Layout.* Value labels 10 px left of the plot, the plot's top half a label height under the
    chart (8 px for bars), 22.5 px of flat labels under it; legend rows one line plus 12.7 px with
    5 px dots; a classic chart's plot area starts 4 px under its 17 px title. The secondary axis
    of a combo: its own domain and ticks on the full height, labels 9 px right of the plot, 6 px
    tick marks inside it, no gridlines. A line of the columns' magnitude (the two domains
    overlap on at least a tenth of their union, whatever the format strings) or with the
    secondary axis turned off is drawn on the primary axis instead, which then covers both
    domains (a signed balance next to amounts goes below zero; Desktop labels no tick there).
  - *Data labels.* Auto position: outside the end of clustered bars and columns (inside the end of
    a bar too long for it, G334), inside the centre of stacked ones; `labels.position` / `series_labels` give inside end (12 px in),
    inside base, inside centre (outside end in a stacked chart reads as its centre, as in Desktop
    2.160: [formats/chart-labels.md](../formats/chart-labels.md)). Auto display units use the value axis' unit with 2 decimals
    ("0.07M"; 100 % charts: two-decimal percentages), else the label's units and precision.
    Inside labels take the colour the visual or series sets, else white, whatever the fill (Desktop
    2.160.1233.0); they are cut
    to the column's width (left out on horizontal bars); stacked segments lower than a label are
    skipped; an outside label of a bar thinner than the text uses the gap to the next bar; outside labels take the axis' top (label height + 8 px) or right (label width + 19
    px) away from the domain; `background` draws a rounded box 8 px wider each side at the
    background colour and transparency.
  - *Lines.* `lines` then `series_lines` per series: width (2 px by default), dashed or dotted,
    markers (circles, `marker_size`; a series' own `show_marker` only beside another line, as
    Desktop 2.160.1233.0), marker colour; line labels 9 px above the points.
- **Cards and indicators.** Card callout 27 pt; auto display units use the format string's
  decimals ("910K"); the classic card's callout display units and decimals
  (`labels.labelDisplayUnits`, `labelPrecision`: auto, none, thousands to trillions) scale and round
  it as on data labels ("1.235M", "1,234,567.0"); new cards with label and value; multi-row cards in columns at Desktop's sizes; KPI
  value with its format string, the trend area under it; gauges filling the visual (ring 30 % of
  the radius, percentages to 100 %).
- **Slicers.** Classic header black 12 px (9 pt, Desktop's computed style), items #666666 10 pt every 19 px, 13 px boxes filled
  #212121 when selected, "Select all" partial state; horizontal tiles in an 18 px inset, the
  selected one #333333; dropdown and range inputs with #EAEAEA borders, disabled bound grey,
  slider 3 px track between 4.5 x 15 px handles; the new list, button and text slicers show
  their field name as a light title, radio buttons at 8 pt, 8 px gaps between buttons. A range
  input of a decimal column without a format string shows two decimals.
- **Pie and donut** (`parts.rs`). Radius: 80 % of min(w, h) / 2, divided instead by
  2 + 1 / (1 + e^(−5 (h/w − 1))) when labels show (an empirical formula of BIcraft's, checked
  against the pie and donut captures of the parts oracle above); donut hole 60 %; slices from 12 o'clock
  plus `pie.start_angle`, coloured in category order whatever the sort. Outside labels: a leader
  line to 1.13 r then 13 px across, #666; per side, labels pushed apart (the smallest slices'
  dropped when a side is full), a label too wide for the visual's edge wrapped after the
  category (or the value) and truncated. `labels.label_style` (Category, Data, Percent of total,
  Both, and the comma combinations; percentages with `percent_precision`, 2 by default) and
  `labels.position` (inside: white text on 50 % black rounded boxes at the slice centroid,
  wrapped when wider than the ring).
- **Gauge.** Width-bound gauges centre the arc with the target label's room above (when the
  target is near the top) and min / max 13 px under the ends; height-bound ones put min / max
  beside the ends. Axis numbers in auto display units picked per value (zero takes the
  maximum's: "0M") with no decimals, percentages with their format string; callout Light at
  0.51 × the hole's radius (at most 57 px), centred 0.263 hole radii above the centre; target
  line from the hole to the rim, #374649 classic. Under the Fluent 2 base theme the ends and
  target are 16.8 px and the callout Light in the secondary text colour (*Gauge* above).
- **KPI.** Nothing without a trend axis; the trend area fills the plot (maximum at the top), the
  value centred (raised when a goal shows), "Goal: … (±x %)" semibold #333 under it (the
  distance in the culture's percent pattern: "(-33,33 %)" in fr-FR), a check
  mark or "!" after the value, classic bad #E81123. The value's display units (Desktop 2.158 on
  `oracle-gen kpis`: 8 + 12 format strings at 950 to 78 million, and the `indicator` options):
  automatic units scale 1000 and more to K, M… only when the format string has two decimals or
  more (`#,0.00` "78,27K", `#,0.000` "7,827M", `#,0.###` "78,27K") or there is none (two
  decimals: "7,83K", "950,50"); `#,0`, `0`, `#,0.0`, `\$#,0.0` and percentages keep the format
  ("78 270", "7 827 025,0", "95050,0%": a percentage without `,` is not grouped).
  `indicatorDisplayUnits` 1000… scales whatever the format (its decimals when two or more, else
  two: "78,27K" for `#,0`), 1 never; `indicatorPrecision` applies to a scaled value only
  ("78K", "7,8M"; `#,0` with precision 2 stays "78 270"). A scaled value keeps the format's
  literal ends without their spaces ("78,27K€", "78,27Ku"). Not checked: whole numbers without a
  format string under 1000 (drawn without decimals), negative values. Classic KPIs draw the
  value at a fixed 59.7 px (45 pt; `indicator.fontSize` when set) whatever the visual's size from 200 px of width, the
  narrowest seen (under 180 px BIcraft makes it small enough to be whole: `253.46K` cut on both sides reads `53.46`, G1087),
  overflowing a narrow one as Desktop does, its box centred at 0.519 of the visual's height
  (-1.7 px), raised 0.12 of its size above a goal and moved left by half the status icon; the
  goal is two runs ("Objectif: 74 356", "(+5,26 %)") centred together; a flat trend draws no
  area. Desktop's value font is `wf_standard-font_light`, drawn here in Segoe UI
  Light, which limits the `kpis` set to sim ≈ 0.95.
- **New card.** Fixed sizes (classic 18 pt label #666 and bold value; themed 12 / 28 pt) as two
  line boxes 8 px apart (2 px with a theme), centred in each tile; tiles 8.7 px apart in a row
  or a column, whichever gives tiles nearer 3:2 (`layout.orientation` 0 column, 1 row, 2 grid);
  accent bar 2 px #333 by default; `label.position`, alignments, value units and precision. A
  `Rows` category gives Desktop's table: three rows a page, the category bold in a left column,
  a chevron when more rows follow.
- **Multi-row card.** Title semibold 13 pt #777, values 10 pt, labels 9 pt #A6A6A6 every
  41.3 px, cards 82.7 px apart with a 2 px bar, a scroll thumb when they overflow.
- **Funnel and treemap.** Funnel rate brackets each take one stage's height (at least 22.7 px),
  value labels in the visual's display units, after a bar too thin for them; treemap in d3 v3's
  squarified layout (ported) with the golden-ratio aspect, chosen because it matched the treemap
  captures of the parts oracle best, white labels.
- **Charts.** Bars fill 76 % of their band; legend titles shown for legend fields; pie and donut
  without legend, labels naming slices; treemap labels; funnel conversion brackets; waterfall
  legend and connectors; buttons take their fill and text style from the theme (new in the
  snapshot: `format.button_fill`, `format.button_text`).

### Snapshot keys the renderer uses (beyond the viewer's)

`format.padding`, axis `display_units`, `font_size`, `inner_padding`, `category_width`,
`max_margin`, the secondary axis `format.y2_axis`, `format.button_fill` / `button_text`, and the renderer
formatting keys (`docs/history/view-snapshot.md`, "Renderer formatting"): `labels` (display units and
precision of data labels, `label_style`, `position`, `percent_precision`, font), `lines` (width,
dashes, markers), `series_labels` / `series_lines` (per series), label `background`,
`background_color`, `background_transparency`, `gauge` (min, max, target, literal or field-bound; `callout`, `target_label`,
`target_color`), `pie.inner_radius` / `start_angle`, `card` (`accent_bar`, `value`, `label`,
`layout.orientation` / `columns`), `table` (grid `row_padding`, value and header
`font_size`, `column_widths`, `sort`; tables and matrices), `slicer.header_text`, `ribbon` and
`totals` (ribbon charts). Text follows the snapshot's UI language: the visual's
`auto_title`, `fields[].label`, translated `caption`s, and `ui.strings` (blank, total, all,
multiple selections, search, increase/decrease, a KPI's goal, aggregation names).

### Known differences

Cartesian charts: label density and overlap avoidance between line and column labels (Desktop
moves a line label under its point or boxes it), the themed report's 2 px gaps between stacked
segments and
`concatenateLabels` hierarchies are not modelled (continuous date axes: see "Continuous date
axes") (ribbon charts: see "Ribbon chart"). A hierarchical axis (several projections of a
role with `active` flags) is queried, sorted and auto-titled at the level(s) marked `active`
(the top one when no drill state is saved), like Desktop; the merge rule of combo axes (overlap
of a tenth) is inferred from a few reports. Other renderer formatting keys (new-card images, reference
labels and the table / cards `layout.style` difference) are not used yet; pie labels under
the Fluent 2 base theme move along their slice as Desktop does (*Pie and donut labels*), the
classic look's do not; the KPI's goal word is
English outside `ui.strings.goal`; slicers use the snapshot's `search_box`,
`header_show`, `range` (Desktop's displayed bounds; a `filter_only` range shows the domain, the
`*_exclusive` flags are not displayed), `domain` (slider ends) and `relative` (range, duration,
period, singular after "This", and the covered days `from` / `to`) keys, with the relative-date
words in the snapshot's UI language (English and French tables); the calendar period variants
are not checked against Desktop (the oracle's `CalendarMonths` / `CalendarYears` literals are
not Desktop's: it shows them unset); custom visuals (with their package's icon), maps and key influencers are labelled
boxes; decomposition trees: see "Decomposition tree" for what is left; hinting is vertical only and by the automatic hinter
where the font has no hints (DirectWrite's own rendering is not reproduced, see "Hinting").

Statuses: a visual is `drawn` only when everything it shows was evaluated. Text box dynamic
values, button text and fill and titles bound to measures are evaluated (`docs/history/view-snapshot.md`,
"Bound values"); when one of them, or a conditional format reading a measure, cannot be, the
visual is `preview` with the reason. `TODAY()` / `NOW()` (and `UTCTODAY()` / `UTCNOW()`) return
the process's local time (the machine's time zone in the app and the CLI, UTC on a server unless it is
given a zone: [data-sources.md](../formats/data-sources.md), "Clock"), or the fixed `as_of` of `report.render` / `view.set_as_of` / `bicraft-cli render --as-of` for
reproducible renders; a Desktop capture taken on another day shows other ages.

All statuses: `drawn` (the renderer drew the visual from evaluated values, or a text box,
shape, image, button), `pending` (its data is not read yet), `no_data` (the report has none yet),
`preview` (a format or a bound value that could not be evaluated, with the reason in `note`), `placeholder` (a type drawn as a labelled box), `blank` (a data visual with
no field bound: Desktop's empty-visual prompt), `error` (it has no values and says why; or its query
fails as a whole, its data's `error`: a measure, an aggregated column or a visual calculation with an error in a cell or in a total
shown, a chart with a legend and a second
value, a calculation group over whole sparklines; drawn as an error state with the reason in
`note`, as Desktop 2.160.1233.0 shows such visuals,
[formats/visual-calculations.md](../formats/visual-calculations.md#what-desktop-shows-2026-12-13))
and `skipped` (outside the page, too large).
`status` says what was **drawn**, not whether data came back: a card whose measure is blank
(it shows "(Blank)") or a chart whose filters remove every row is still `drawn`.

### Data states

Each visual of `report.render` also has `data`, read from its evaluated dataset (the
snapshot's `data`), never from the drawn text, so it does not depend on the UI language:

| `data` | Meaning |
|---|---|
| `ok` | Rows came back and at least one measure/aggregation cell is not blank (or there are rows and no value columns: a slicer, a table of columns) |
| `no_rows` | Zero rows, and the visual groups by at least one column (charts, tables, matrices, slicers, a KPI's trend axis) |
| `blank_values` | Every measure/aggregation cell is blank, or zero rows with no grouping column (a card, multi-row card, gauge or KPI bound to measures only: the engine's query returned nothing) |
| `partial_blank` | Rows, some value cells blank and some not (sparse matrices, gaps in a series): informational |
| `not_bound` | No data field: text box, shape, image, button, navigator, a data visual with nothing bound (`status: blank`) |
| `not_evaluated` | Fields are bound but the engine returned no dataset (`data.status` ≠ `ok`: no table data, an expression it cannot evaluate, an error); `status` is then `error`, `pending` or `no_data` |

With a dataset, the visual also has `rows` (the whole result's row count, `data.total_rows`
when truncated), `value_cells` (measure and aggregation cells of the returned rows, at most
100 000 rows examined) and `blank_cells` (those that are blank). Each page has
`visuals_without_data`, the number of its (non-hidden) visuals whose `data` is `no_rows`,
`blank_values` or `not_evaluated`. `fail_on_empty: true` (CLI `bicraft-cli render
--fail-on-empty`) turns that into a failure: the command returns an error naming up to 20 such
visuals (`page / visual (type): data`); the CLI still writes the PNGs and prints the result,
then exits 1. The live viewer's snapshot carries the same state per visual as `data_state`
(`docs/history/view-snapshot.md`). The computation is `bicraft_render::data_state`
(`crates/render/src/state.rs`).

Tables and matrices (checked against Desktop 2.158 captures): with a grid row padding (theme or
visual) a row is the text line (1.36 × the value font size: 19 px at 10.5 pt), twice the
padding and a 1 px rule; the header adds 8 px under its text for the sort arrow (▲ / ▼ under the
sorted column, from `sortDefinition`). In the classic look rows are 17 px (matrices 16 px; with a
row padding: line + twice the padding, no rule), the header is 24 px with its text in the top
16 px (the arrow's room is always there), headers are left aligned (numeric ones too) and the
grid text is #333333; a visual's value font size does not change the header's. When the rows
overflow (classic or themed), the row cut by the bottom is drawn clipped, the total row stays at
the bottom and a scrollbar thumb is drawn: an 8 px #AFAEAD pill against the body's right edge,
its track 1.5 px from the top to 2.5 px from the bottom, its length the track × the rows' room /
(row count × row height), at least 8 px (the engine's `total_rows`, so a 1000-row table gets the
minimum). Measured on `oracle-gen grids` (20 to 1000 rows, 150 to 360 px high, two row paddings):
every thumb within 2 px of Desktop's; the earlier "28 % for 59 rows" was this same rule (the
track is the visual's height, not the table's). Themed grids keep a 19 px strip for it. Grids
wider than the visual keep their natural (or `columnWidth`) widths, are cut at the body's edge
(at the vertical thumb when both scroll) and get a horizontal thumb 8 px high at the body's
bottom, from 1.5 px, its length the visible share of the width; the rows lose those 8 px.
A table's total row is the engine's `data.totals` (each measure evaluated in the grand-total
filter context, as Desktop: % of total 100 %, `RANKX` over `ALLSELECTED` 1, year-on-year change
over all dates; checked against Desktop 2.158 and the `totals-*` entries of the `dax.evaluate`
oracle corpus); without it (measure filters) additive columns are summed.
A matrix shows up to 60 column groups (blank group: empty header, as Desktop). Its subtotals
and grand totals are the engine's `data.subtotals`: the visual evaluated again at each displayed
(row level, column level), so a ratio's total is the ratio of the totals (checked against
Desktop 2.158 on `oracle-gen grids`: 41,8 % where the cells average otherwise); without them (fake
data, measure filters) additive values are summed. Expansion (checked against Desktop 2.158 on
`oracle-gen expand`, whose `expansionStates` and `subTotals` shapes are the ones Desktop saved
after the same actions in its UI; `docs/formats/pbir.md`, "Matrix expansion"): a hierarchy
shows the levels its projections mark `active` (none marked: the top level only, whatever
`expansionStates` says; `[false, true]`: drilled down to the second level), each active level
expanded unless `expansionStates` lists it with `isCollapsed`, and `root.children` members with
`isToggled` are the exceptions (an expanded member of a collapsed level, nested `children` for
deeper ones, or a collapsed member of an open level). Rows and column groups are drawn per
member: a collapsed member shows its values, an expanded one its children; every row of a
level above the deepest one shown is bold. Expanded column members get one header row per
level (the member over its children, then a bold "Total" column after them; the corner shows
the column field names above the first row field's name; the grand total's "Total" sits in the
first header row). Row subtotals sit on the member's row, or with `rowSubtotalsPosition` Bottom
in a bold row after its children at their indent (the member's row then has no values). The
total column and row follow `subTotals.columnSubtotals` / `rowSubtotals` (off: no grand total
either); with `perRowLevel` / `perColumnLevel` the entries whose `selector.metadata` names a
level field switch (`levelSubtotalEnabled`) and label (`levelSubtotalLabel`) the subtotals that
total over that field: the top field's entry is the grand total, the second's the subtotals of
the top members (a subtotal switched off at the top position leaves its member's row empty).
`rowSubtotalsLabel` / `columnSubtotalsLabel` rename every subtotal and the grand total. The
`+`/`-` buttons (`rowHeaders.showExpandCollapseButtons`) are drawn left of each row header that
has a deeper level, and up to eight levels per hierarchy are evaluated and drawn (each its own
indent and subtotal). Not modelled: the tabular (not stepped) layout, more than eight levels per
hierarchy, more than four values. Rows tied on the sort columns follow the other grouping
columns, ascending and case-insensitive (Desktop's query order). The text check counts rows and
columns hidden by a grid's overflow (they stay in Desktop's DOM) against the visual whose
rectangle they fall into, so `grids` text scores of stacked scrolling grids stay below 1.

## Forecasts (2026-12-23)

A line chart's forecast (`objects.forecast`) is BIcraft's own estimate, said so in the pane, the data
(`data.forecast`) and the render note. Microsoft Learn ("Use the Analytics pane", *Forecast*) names the
settings, not the algorithm, so the numbers can differ from Power BI's. The formulas are in
`crates/render/src/forecast.rs`.

- **Model.** Exponential smoothing with additive errors: a linear trend, and a season only when its
  length is set (no season is looked for). The interval comes from the model's own variance.
- **Axis.** One date or number field on a continuous axis, at even steps: a constant distance, or whole
  months on one day or at the month's end. Up to 40 % of the points may be missing (weekends, say); they
  are neither made up nor counted.
- **Settings.** The length counts points from the one after the last point used, so the points left out
  by "Ignore the last" are forecast over. At most 1,000 points. BIcraft's reading, not checked against
  Desktop.
- **Legend.** One forecast per legend value, in the series' colour, the first 12.
- **Not forecast, and said** (`data.analytics_limits`): small multiples, an uneven or categorical axis,
  too few values, more than 100,000 points, a result cut before its last rows, a unit other than points.

## Analysis lines (2026-12-23)

The average, minimum, maximum, median, percentile, trend and ratio lines are drawn at the values the
engine works out from every row of the result (`data.lines`, `crates/render/src/lines.rs`), not from the
points drawn: a long continuous axis draws each stretch's lowest and highest point, a snapshot gives a
visual's first 1,000 rows. What every visual leaves out, and how it says so, is in
[drawing-limits.md](drawing-limits.md).

- **Points.** Those the chart would draw if it drew them all: a category's rows added up, one series per
  legend value, a small multiple's rows on their own, the categories outside a continuous axis' start and
  end left out.
- **Legend.** A statistical line follows the first legend value, as before; a trend is drawn for each of
  the first 12.
- **Trend of a chart that scrolls.** Fitted on every category, so it no longer changes as the chart
  scrolls. Not compared with Desktop.
- **From the points held** when the data gives no value: axis ends that come from a
  measure.
- **"Show value as" and visual calculations.** The lines follow the values shown, once the whole result is
  read; until then `data.analytics_limits` says they read the first rows only.

## Error bar labels, shapes and tooltips (2026-12-23)

- `labelShow` writes the bounds beyond their ends; `labelFormat` and `tooltipFormat` choose between the
  bounds, their distance from the value, that distance in per cent and the range as one text (the theme
  schema's four values, described by Learn, *Add error bars*). Unset, BIcraft writes the bounds and shows
  them in the tooltip: its own choice. A label wider than the room between two points is left out.
- `markerShape` and `markerSize` draw the ends; without them, flat caps.
- In small multiples each panel draws its own rows' error bars on the one shared scale, except on stacked
  bars and columns (said in `data.analytics_limits`).

## Constant lines on the X axis (2026-12-23)

Drawn on line, area and column charts whose X axis is a continuous number axis, widened to the line's
value; on another axis the limit is said. How a file writes a date or a category there is not known.
