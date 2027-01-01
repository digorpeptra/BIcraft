# Reports read from right to left

Design of gap [G256](../gaps-open.md#g256-right-to-left-reports-2026-12-22). Readers of Arabic, Hebrew,
Persian and Urdu expect a table's first column at the right, legends and axes on the other side and
lists that start from the right. Power BI Desktop has no such setting, so the work is in two stages:

1. **BIcraft draws a report from right to left** (2026-12-23, this note). The direction is in the file,
   the rest of the file is the author's, unchanged. Power BI Desktop shows such a report from left to
   right, and BIcraft says so when the direction is set and at every save, unless the file is turned for it.
2. **The file already turned for Desktop** (2026-12-23), an option of the report: what Desktop has a setting for (the
   order of a table's fields, alignments, the legend's side, an inverted axis, the places on the page) is written
   turned, with a note of the author's order ([below](#stage-2-the-file-turned-for-desktop)).

The order of the letters inside a text is another matter, done in G254
([render.md](render.md#text-written-from-right-to-left)).

## The direction

| Value | On a page | On a visual |
|---|---|---|
| not set (the default; `none` in the command) | left to right | the page's |
| `ltr` | left to right | left to right |
| `rtl` | right to left | right to left |
| `auto` ("Follow the language") | the report's language's | the report's language's |

- **Not set means left to right, whatever the model's language.** A report made in Power BI Desktop for
  Arabic or Hebrew readers is often already turned by hand (fields in the opposite order, legends moved):
  turned by itself, it would be turned twice. So a report nobody has given a direction in BIcraft looks as
  Desktop shows it, and following the language is a choice of its author.
- **A visual's own direction wins** over its page's.
- **The report's language** is the model's culture (`culture`), the one its texts are sorted and its
  numbers formatted by. Arabic, Hebrew, Persian, Urdu, Pashto, Sindhi, Uyghur, Yiddish, Central Kurdish,
  Kashmiri, Dhivehi and Syriac are written from right to left, and a culture that names its script goes by the
  script (`bicraft_locale::right_to_left`). The interface's language and the language a reader views a
  translated model in do not change the direction: the same report would be laid out in two ways.
- **A report without a direction does not change**: nothing is added to its snapshot, and its pages keep
  every pixel.

**Where it is kept.** In the `annotations` list of `page.json` or `visual.json`, which the public schemas
have for tools to keep notes in ([formats/pbir.md](../formats/pbir.md)):

```json
"annotations": [{ "name": "BIcraft_Direction", "value": "rtl" }]
```

The value is `ltr`, `rtl` or `auto`; any other is read as not set. The other annotations are kept in their
order.

Desktop leaves the annotations out of a page or a visual it copies
([below](#a-report-with-a-direction-in-desktop-2026-12-23)), so the direction is written a second time, as an
entry without properties whose scope is an id of ours: in `objects.pageInformation` of the page, in
`visual.visualContainerObjects.general` of the visual. It formats nothing, and Desktop copies it with the rest:

```json
"general": [{ "selector": { "id": "BIcraft_Direction:rtl" }, "properties": {} }]
```

The annotation is read first, and the mark when there is no annotation, as in a copy; each outlives what
takes the other away. Setting a direction writes both, `none` removes both. A legacy layout (`Report/Layout`) has no documented place for it: it is drawn from left to right,
and the command refuses such a report and says to convert it first.

**The command.** `page.set_direction {page, direction, visual? | visuals?}` ([mcp.md](mcp.md)), one undo step;
in the app, the Reading direction card of the Format pane's General tab (one visual or several) and the
page's Format tab, where "Not set" says what is then drawn. `report.extract` writes the directions set and
`report.apply` takes them (`direction`, on a page or a visual; left out, nothing changes), with `turn_for_desktop` for the whole report. The snapshot
carries `direction` (what is set) and `rtl: true` (what it comes to), and everything that draws or answers
keys reads `rtl` only ([interface.md](interface.md#what-a-snapshot-holds)).

## A report with a direction in Desktop (2026-12-23)

Power BI Desktop 2.161.851.0 (Store, French interface), black box: a synthetic report of ours (five pages of a slicer, card,
table, matrix, pie, bar, column and line chart, names in Arabic, Hebrew and Latin letters, model in
`he-IL`), with `rtl`, `ltr` and `auto` on pages, on visuals and on both, as PBIX and as PBIP.

- **It opens well**: no error, no repair message, every visual drawn. Each page has the texts and shapes of the same report
  without a direction, from left to right; in the PBIP three of the five pages were the same pixel for
  pixel, the two others but for faint pixels on edges and a page tab's tooltip.
- **It is saved whole**: all the directions are there and read back by BIcraft. The rest of what
  changes is what Desktop does to any report (newer `$schema` addresses, `active` on fields, its base theme, the page shown).

What each way of keeping the direction outlives, after the edit and a save:

| Done in Desktop | Annotation | Mark in an entry's id |
|---|---|---|
| Save; visual moved; field removed; visual changed to another type | kept | kept |
| Page hidden | kept | not tried |
| Title switched off | not tried | kept |
| Page duplicated | lost, on the page and its visuals | kept, on both |
| Visual copied and pasted | lost | kept |
| "Reset all settings to default", or the format painter used on the visual | kept | lost |

So a direction is lost only when a copy made in Desktop is then reset there or painted with another
visual's format; it then reads as its page.

Places that do not work: a property Desktop does not know in `page.json`'s `objects` or in
`visualContainerObjects` stops the report from opening (the public schemas close those lists), and an object or a property it does not
know in a visual's own `objects` opens and is gone after a save. An id of 491 characters was kept whole.

## What is drawn turned

One rule for every visual instead of a patch in each: the visual is laid out as usual, and the
**canvas mirrors it** about its middle (`Canvas::set_mirrored`, `crates/render/src/canvas.rs`). Shapes,
clips and hit zones are reflected; a text or a picture keeps its own direction and only changes place, a
text anchored at the left being anchored at the right. So:

- the first column, the row headers and the hierarchy of a table or matrix are at the
  right, and one wider than its visual starts from its right edge;
- a category axis runs from right to left, the value axis is at the right, horizontal bars grow to the
  left, and a legend, its marks and its title are on the other side;
- a slicer's boxes are at the right of its items, its slider starts from the right;
- a pie, a donut and a gauge run the other way round;
- titles, subtitles, cards and column headers start from the right.

**Left means start.** An alignment set to left is drawn at the right and the reverse, as the settings of
the sides are: an author who asked for numbers against the end of their column keeps them there. Numbers whose
alignment nobody set stay at the right of their column: their digits are read from left to right in Arabic and
Hebrew too, so units stay under units. This is
what a mirrored page means; a side that must not move calls for `ltr` on that visual.

**The hit map follows**, since zones are mirrored with what they cover: selection, sorting by a
column's header, slicer items, tooltips (a table on a page has no column resizing yet). A sideways scroll bar says `reversed: true` in its `scroll_view`
region, and the app's wheel, drag and keys go by it; the Left and Right keys move to what is at the left and
right on screen (`crates/ui/src/`: `visual_scroll.rs`, `value_slider.rs`, `point_keys.rs`, `slicer_items.rs`,
`cell_select.rs`). In a tooltip the names are at the right of the values. A PDF of a page read from right to
left lists its visuals from the right when they have no tab order.

**What keeps its left and right.** Maps, images, shapes and buttons (`UNTURNED`,
`crates/render/src/lib.rs`): a map turned would be wrong, a picture or an arrow has its own direction. Their title and frame are turned. A text box
aligns its paragraphs from the right. An icon of a conditional format moves with its cell but is not
reflected (an arrow up to the right stays so).

**The legend of a map is turned** (2026-12-24), its places are not.

**The plain HTML page** (`bicraft-cli view`, `page.html`; 2026-12-24) draws with its own code, from left to right, so it
takes a turned visual from the renderer: the page drawn by the server (`api/drawn/<page>`), of which each visual's
box shows its part with its own regions ([interface.md](interface.md#the-older-html-page)).
The box keeps its buttons (drill, More options), focus and scroll bars, and a slicer opens its list, range, period or
search. Where the server draws no page, the visuals stay from left to right and the page says so.

**An exported sheet** (`visual.export_data` to XLSX; 2026-12-24) of a turned visual has its first column at the right
(`rightToLeft` of its view); the cells are the same.

**The visuals keep their place on the page.** The author placed them; the direction does not move them.

## What is left in stage 1

- The app's boxes for a range and a period that open over the page. A dropdown slicer's list has its boxes at the right
  (`crates/ui/src/slicer_dropdown.rs`), a label cut at the width of the search box.

## Stage 2: the file turned for Desktop

An option of the report, off by default (2026-12-23): **Turn for Power BI Desktop**, under the page's reading
direction in the Format tab, and `report.turn_for_desktop {on?}` ([mcp.md](mcp.md)). On, a save writes what reads
from right to left turned, with the settings Desktop has
([formats/reading-direction.md](../formats/reading-direction.md)). The file then changes for everyone who reads it; off, it is the
same byte for byte. **No file written this way has been opened in Desktop yet**: the settings were observed there one by
one, in files made for that.

| What | Where |
|---|---|
| The rules by visual type: the setting, its mirror, what Desktop shows without it | `crates/engine/src/turn_rules.rs` |
| Turning, turning back, the record, the command | `crates/engine/src/turn.rs` |
| What Desktop leaves, visual by visual | `crates/engine/src/turn_left.rs` |

**How it works.**

1. **The session holds the author's report; the file holds the turned one.** `for_file` turns at each write (package,
   project, conversion) and `from_file` turns back at each read (open, compare, usage, cross-report targets), so every
   command, `report.extract` and BIcraft's own drawing see one order, and nothing is mirrored twice. An unsaved change of the
   model writes the report too: its language and its columns' types decide what is turned.
2. **One table of rules.** Alignments left and right are exchanged, as the canvas does; an axis already inverted or a legend
   already at the left goes the other way. What is not set starts from the report theme's value, else from Desktop's own.
   Title and subtitle take an alignment alone, never a text, so the automatic ones stay automatic. A table whose author
   gave no widths is widened to its visual's right side (`columnAdjustment` `'growToFit'`). BIcraft's own visuals get their Reading direction.
3. **The sort.** A table without one gets its columns in the author's order; categories that are texts, and the slices of a pie, are
   sorted the opposite way. One field of numbers or dates makes a continuous axis, which is inverted instead, unless it is set categorical.
4. **On a page read from right to left**, each visual goes to `width - x - its width`, groups with their content. BIcraft
   itself keeps drawing the visuals where the author put them.
5. **The record.** Each turned visual and page carries `BIcraft_Turned`: for each setting what the author had and what was
   written, how the sort and the fields were changed, the author's place. It is in an annotation and in the ids of entries
   without properties, as the direction is (Desktop copies the second only). An id of 491 characters was kept whole, so a
   longer record is cut into ids of about 400.
6. **An edit made in Desktop is kept.** A setting that still has the value written returns to the author's; one that
   changed is the new choice, read on its other side; one that was reset is what Desktop then shows. A visual added in
   Desktop has no record: its settings are read as they are and turned at the next save, and on a turned page its place is read across
   the page, so that it stays where it was put.
7. **Texts the author wrote** (titles, subtitles, text boxes) that begin in Arabic or Hebrew are put between U+202B and U+202C in
   the file and read back without them; one that holds such marks already is left alone. Names from the data are never touched. A text box's paragraphs are
   aligned from the other side.

8. **What the report keeps of a visual elsewhere** (`crates/engine/src/turn_state.rs`): on a turned page its place on a phone goes to the other side of the phone; its formatting there, and its sort and
   formatting in each bookmark, are turned with the same rules. Turning twice gives the same back, so what Desktop adds to the turned file is read like the rest. A mark in the record
   says that it was done: in a file written before 2027-01-01 they are read as they are.

**What Desktop leaves from left to right** is listed by the command and by every save, visual by visual (`not_turned`), and nothing is
replaced: the message says which visual turns.

| Visual or part | What stays | Instead |
|---|---|---|
| Matrix | row headers at the left, order of the columns, grand total at the right | BIcraft Matrix |
| Classic slicer | everything but a title the author wrote | the list slicer, BIcraft List slicer |
| Classic card, multi-row card | everything but a title the author wrote | the new card, BIcraft Card |
| Button slicer | order of the buttons | BIcraft List slicer, as buttons |
| Waterfall, treemap | order of the steps, of the tiles | |
| Funnel, gauge, KPI and the other types no rule was observed for | everything but the title | |
| Legends | the mark at the left of its name, the order of the entries (but in a pie or donut), the title first | |
| Clustered columns on a continuous axis, or in a combo | order of the columns of one category | |
| Table | the word "Total" when its first column becomes a measure; the scroll bar | |
| Small multiples | their order | |
| Gantt chart | everything but its title | |
| Bookmarks | a setting the bookmark takes away, which then shows Desktop's own | |

The order of the runs in a text of several scripts stays too, in all that comes from the data (G272); it is not listed at the save.
Maps, images, shapes and buttons are drawn alike by BIcraft and are not listed.

**Limits.** The place of a member of a group, saved relative to it, can differ from the author's file in its last
digits once the file has been turned and read back. A measure is taken for a number, and its column aligned so, unless the model or its DAX says it is a
text. A setting that follows a rule or a measure is not turned, and `not_turned` names it.

**To see in Desktop.** A whole file written so, saved and read back; the record in several ids; `growToFit`; several fields in a
table's sort; the opposite sort on stacked columns, areas and combos; dates; categories that scroll (a turned chart may open on its
last ones); whether the report's own annotation is kept (without it the option is read from the turned pages).
