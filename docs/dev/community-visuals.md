# BIcraft's own visuals

How BIcraft's nineteen custom visuals for Power BI are made: where their TypeScript is, how it becomes a package in a report, what they share, how an update is drawn, what Power BI Desktop was seen
to do with them, and how to add one.

What it was before, the study of the chart types people ask for, and the measures: [the former page](../history/community-visuals.md).
Beside this page: [the visuals for people](../visuals.md), [the package format](../formats/pbiviz.md), [how fast they draw](visuals-speed.md), [how the renderer draws](render.md#bicrafts-own-visuals).

**Sources.** Microsoft Learn's pages on custom visuals, the MIT types of `powerbi-visuals-api` 5.3.0, and black-box runs of Desktop. Names, icons and drawings are ours. No code, text or picture of an
existing visual is copied, no Microsoft utility package is used, and no existing visual is recreated.

## Five things to know first

1. **Each visual is drawn twice.** In TypeScript inside Power BI, in Rust by BIcraft's renderer. Both take the same input and give the same primitives, and tests hold them equal. A change is made in
   both or in neither.
2. **A report carries its visuals.** The package goes in the report on first use, so Power BI Desktop opens the file with nothing to install.
3. **Raise the version** of every visual whose script changes, the shared runtime included. BIcraft replaces an older package in a report, and keeps a newer one.
4. **A visual asks for nothing.** `privileges` is empty: no network call, no download, no R or Python.
5. **The input is hostile.** Rows, texts and lists are capped, every loop is bounded, and a visual draws something sensible or says why it does not.

## Where the sources are

Paths are under `crates/engine/src/` for TypeScript and Rust, `crates/render/src/` for the renderer.

| Family | Visuals | TypeScript | Declared in | Renderer | Format page |
|---|---|---|---|---|---|
| Spec | `bicraftSpec` | `spec_visual/` | `spec_visual.rs` | `spec.rs` | [spec-visual](../formats/spec-visual.md) |
| Four charts | `bicraftHistogram`, `bicraftBullet`, `bicraftBoxPlot`, `bicraftDumbbell` | `bvis/` | `bvis.rs` (`DEFS`), `bvis_<kind>.rs` | `bvis.rs`, `bvis_<kind>.rs` | [bicraft-visuals](../formats/bicraft-visuals.md) |
| Chart pack | `bicraftOrgChart`, `bicraftVenn`, `bicraftMarimekko`, `bicraftCalendarHeatmap`, `bicraftSankey`, `bicraftScatterPlus`, `bicraftLineAreaPlus`, `bicraftWaterfallPlus`, `bicraftGaugeKpi`, `bicraftMap`, `bicraftRing` | `chart_pack/` | `chart_pack.rs` (`VISUALS`), `chart_pack/<kind>.rs` | `chart_pack.rs`, `chart_pack/<kind>.rs` | [chart-pack](../formats/chart-pack.md), [waterfall-gauge](../formats/waterfall-gauge.md) |
| Table pack | `bicraftCard`, `bicraftListSlicer`, `bicraftMatrix` | `table_pack/` | `table_pack/<kind>.rs`, in the same `VISUALS` | `chart_pack/card.rs`, `slicer.rs`, `matrix.rs` | [table-pack](../formats/table-pack.md) |

In each family a visual has two files of its own: `<kind>_visual.ts`, the `IVisual` class (roles, tooltips, format pane), and `<kind>.ts`, the layout, which touches nothing of the browser. (The Spec
visual's are `visual.ts` and `spec.ts`.) What a family shares is in `bvis/host.ts` and `common.ts`, `chart_pack/base.ts` and `kit.ts`, `table_pack/host.ts` and `parts.ts`. What all share is the
[runtime](#runtime).

A `Def` (Rust) declares a visual: name, guid, version, data roles, format objects, text cards, sources. The capabilities, the format pane of the app and the checks of a command's options come from it.

## From TypeScript to a package

**The scripts are compiled when BIcraft is built** (`crates/engine/build.rs`). Each visual, with the modules it imports, becomes one small script, and the nineteen are packed in one file with their
common pieces written once. A fault in the TypeScript is an error of the build, with its file and line. Types are stripped, not checked.

The build does not know what the program itself writes in a script: the guid and the names, the settings of an [identity](../formats/visual-identity.md), the phrases and cultures, the outlines of the
map. A name that starts with `READY_PLACE_` stands there. `ready_scripts.rs` puts the text in, written as the compiler writes it.

- `the_ready_scripts_are_what_the_compiler_makes` compares each script, byte for byte, with what the compiler makes now of the visual's project. It fails when a module comes from another folder than
  the project takes it from (beside the visual first, then the order of `FOLDERS` in `build.rs`).
- A visual without a ready script is compiled on first use, and is the same.

Then, once per process (`Built::of`, `builtin_visuals.rs`):

1. `Project`: the sources, the style sheet, the icon, and the capabilities completed by `with_capabilities` ([below](#what-the-capabilities-declare)) and named in seven languages by `localize`.
2. The two files of the package, `package.json` and `resources/<guid>.pbiviz.json`. A report takes them as they are.
3. The `.pbiviz` file is zipped only for who exports it.

### What the capabilities declare

`with_capabilities` (`visual_runtime.rs`) adds what the runtime needs and keeps what the visual set: `privileges: []`, the default and canvas tooltips, `supportsLandingPage`, `supportsEmptyDataView`,
`supportsKeyboardFocus`, the property of [dynamic formats](#dynamic-format-strings), and `supportsHighlight` for a visual with a measure role outside the table pack. The Venn diagram has no measure,
and the card, the list slicer and the matrix are filtered as Power BI's own are: these four do not declare it ([Highlights](../formats/bicraft-visuals.md#highlights)).

The packages are checked against the API's own schema, vendored in `crates/engine/tests/report/powerbi-visuals-api/`.

## Built in by default

One registry lists the visuals: `VISUALS` in `builtin_visuals.rs`. Each entry has the name, the guid (the type its visuals have in a report), the version, the roles, the most rows it reads, its package
and its icon. The Visualizations pane lists them after Power BI's own types, whether the report holds them or not (`report.bicraft_visuals`).

| When | What happens |
|---|---|
| A command makes or sets one: `visual.add`, `visual.set_type`, `visual.set_spec`, `visual.set_bicraft_visual`, `report.apply`, a paste, a style, icons or events | `ensure` embeds the package when it is missing, not registered as Desktop wants it, older, or of the same version with other bytes. A newer one is kept. The answer says `installed` where the command has it |
| A name or a guid is given | either is taken, in any case. The visual stores the guid |
| A role the visual does not have | refused by `visual.add` and `report.apply` without `force` |
| A Spec visual without a spec | it starts with the template `bar`, which draws each value as its own series (`default_spec`) |
| A save of an edited report | `drop_unused` takes away the package of a BIcraft visual that nothing uses any more. A save that fails puts it back |
| `report.custom_visuals` | lists them in `bicraft`: `embedded`, `embedded_version`, `current` (the very package of this build), `used_by` |
| A legacy report (`Report/Layout`) | refused: convert it first |

A package that `visual.import_custom` brought under another guid is never touched.

### Versions

All of a report's drawing follows **the package it holds**, because Power BI draws with that one. So BIcraft's renderer asks the version too:

| A package before | Is drawn by BIcraft |
|---|---|
| 2.0.0.0 | with the look it had ([earlier versions](../formats/visual-look.md#reports-saved-with-an-earlier-version)) |
| 2.1.0.0 (Line / Area+: 2.2.0.0) | without a visual identity |
| 2.4.0.0 | without icons beside values |
| 2.5.0.0 | without small motifs |
| 2.6.0.0 (Spec) | with a highlighted area whole, and a category coloured by its place in its own independent panel |
| this build's | without the settings its own capabilities do not declare |

(`draws_earlier`, `draws_identity`, `draws_icons`, `draws_motifs`, `parts_areas`; `visual_versions.rs` for the last row.) A new drawing that an older package would not make needs such a line. A new **setting** needs none: what an
older package reads is asked of its own capabilities, a choice of a list included.

A wrong figure put right needs none: BIcraft draws the right one whatever the package (the bins of a histogram past 200, the colour of a scale of zeros, 2.6.1.0), and Power BI does once `report.update_visuals` has brought the package.

- **It is said.** The snapshot's `earlier_version` of a visual has the package's version and the settings that have no effect with it; the Format pane shows them, and `visual.format` and `visual.series` warn.
- **It is mended** by `report.update_visuals`, which brings the packages a report uses to this build's, in one undo step, and keeps the settings. A newer package stays.

### Icons

Each visual has its drawing in `crates/visuals/src/icons.rs`, marks in two tones on a grid of 24 x 24. The pane paints it in the theme's ink; the package carries it as a PNG (`icon_png`).

The PNG is 20 x 20 on purpose. Desktop draws it at its own size, as the background of a button: a larger one is cropped, and on a scaled screen it is a little soft (seen in 2.159.1231.0). Its ink is
darker and its strokes bolder than the pane's, to weigh as much as Desktop's own icons (seen in 2.160.1151.0). `package_icons_have_dark_bold_ink` and
`every_visual_has_its_own_icon_in_its_package` hold it.

## Runtime

The visuals share one TypeScript library, `visual_runtime/`. `add_sources` puts it in each visual under `src/runtime/`, and the visual imports it by relative paths; there is no npm package. A module
marked with a twin has the same code in Rust, in `crates/render/src/`.

| Subject | Modules | What they do |
|---|---|---|
| Data | `data.ts`, `fills.ts` | The data view as rows, the roles that have a field, the value of a format property; the colours a rule gives each row |
| Numbers, dates, words | `format.ts`, `strings.ts`, `catalog.ts` | Values written by their format string and culture; phrases in [seven languages](#languages). BIcraft writes `catalog.ts` |
| Pointer and keys | `interactions.ts`, `selection.ts`, `tooltips.ts`, `keys.ts`, `near.ts` (twin `hover.rs`) | [What a reader does](#what-a-reader-does) |
| Updates | `unchanged.ts`, `sheet.ts`, `paint.ts` | [How an update is drawn](#updates-that-change-only-the-selection); SVG and the entry animation |
| Look | `style.ts` (twin `look.rs`), `contrast.ts` (twin `inks.rs`), `readable.ts` (twin) | [The common look](../formats/visual-look.md), high contrast, texts that stay readable on what is under them |
| Identity | `identity.ts` (twin), `marks.ts`, `frame.ts`, `pictures.ts` (twin), `motifs.ts` (twin `motif.rs`), `icon_list.ts`, `value_icons.ts` (twin) | [A report's own style](../formats/visual-identity.md), images, motifs and icons. BIcraft writes the table of settings (`identity_keys.ts`) |
| Room | `room.ts` (twin), `cuts.ts` (twin), `clear.ts` (twin), `zones.ts` (twin) | [What gives way in a small place](render.md#in-a-small-place), what is left out and said, names that nothing crosses, [zones placed by hand](../formats/visual-zones.md) |
| Legends and scrolling | `legend.ts` (twin `legends.rs`), `side_legend.ts` (twin), `scroll.ts` (twin `item_scroll.rs`) | A legend on a row or at a side; [items that scroll](render.md#items-that-scroll). Only the visuals that scroll take `scroll.ts` |
| Direction | `direction.ts` (twin) | [Reading direction](#reading-direction) |
| Format pane, messages | `formatting.ts`, `textsettings.ts`, `landing.ts` | Cards, groups and controls; the text cards, with the property names of Power BI's own charts; the page shown while the host gives no column, which it does without a field, while a question runs and after one failed: its words are true of each |

`runtime.css` has the landing page, the messages and the focus ring. A visual's style sheet is its family's, then this one.

### What a reader does

`Interactions` wires the drawn marks to the host, once for the whole visual:

- **Hover** shows the point's tooltip, each value in its format, and dims the others. Lines are read [from anywhere in their plot](../formats/tooltips.md#near-a-point).
- **A click** selects through the host, which filters or highlights the page. Ctrl or ⌘ adds or takes away. A click on the only selected point, or on the ground, clears.
- **Right click**, the Menu key and Shift+F10 open the host's menu.
- **Keys**: Tab goes through the points, one stop a row; arrows, Home and End move, Enter or Space selects, Ctrl with either adds, Escape clears.
- **For a screen reader** a point is an `option` with `aria-selected`, named by its tooltip's lines.
- A point that is not selected is drawn at 40 %. In high contrast nothing is see-through: it becomes an outline.
- Where the host does not allow interactions (`allowInteractions`), nothing can be selected.

Selection, tooltips and focus change attributes of the drawn marks, never the layout. The renderer does the same in the app with its own regions (`crates/render/src/own_hits.rs`).

**A mark may stand for several rows**: a bin of the histogram, a box, a Venn circle, a node of the Sankey. It is then selected by a list of ids, one a row.

- With two category fields Desktop gives an identity to each row, even when the id names one column: an id alone would select the first row (seen in 2.159.1231.0).
- The host's `select(ids, true)` turns each id over. So Ctrl+click passes only the ids that are not selected yet, or the whole list to take them away (`multiIds`).

### Updates that change only the selection

Power BI updates a visual after a selection too, with the same data. `Unchanged` compares everything the drawing reads (data view, size, colours of the host, the day) with the update before. When nothing
changed, only the marks whose state changes are touched: no layout, no element and no id is made again.

An identity of the host counts as itself: a new one counts as a change, and the visual draws. Whether Desktop hands the same ones over was not observed. Past 2,000,000 values an update always draws.

### Updates that change the drawing

A drawing is first made of light shapes (`Shape` in `sheet.ts`), wired (`Interactions.wire`), then put in the page. The shapes are compared one by one, in order, with those of the last drawing. Only
what differs is written, so a filter, a new size or a setting keeps the elements that stand.

- When there are more shapes than before, or fewer, the marks are found by their name for a screen reader (`kept`, `follow`): a filter takes out those that go, puts in those that come, and leaves the others.
- A new element is a copy of the last one made of its colour, with what differs written on it (`copied`): thousands of points have most attributes alike.
- The line and the dots under the pointer are a drawing of their own over the visual's (`near.ts`): in it, each move had every line painted again.
- What something else wrote since (a selection, a hover) is known by a `MutationObserver`; those elements are read before they are written. Without one, every drawing is made anew.
- What lies over the marks (scroll bars, pictures) is made anew. So is an element that took listeners of its own: say so with `ownElement`.
- New data plays the entry animation again. It has two names, used in turn (`bicraft-again`), for a browser does not play the same one twice.
- The keyboard's focus stays on its row, whatever element now stands for it.
- **A drawing that fails is taken away** (`Sheet.guard`): older figures never stay under new filters.
- More than 600 marks (`MAX_MOVING`) do not enter one by one, and past 400 a hover has no transition: each would be an animation of its own, and thousands hold the page for seconds.
- 2,000 lines of one ink or more, one after the other (`RUN`), are one element.

`redraw_tests.rs` takes each visual through a series of updates, compares what it shows with what a new one shows, counts the elements made, and tries an update that fails.

### Languages

English, French, German, Spanish, Brazilian Portuguese, Japanese and Simplified Chinese. One catalogue a language, `crates/render/src/visual_words/<tag>.json`, holds the phrases by their English:
`Range|axis` is the text, then its context, and `{0}` is filled in. Code asks in English: `word(locale, "Series {0}", 3)` in TypeScript, `visual_words::word` in the renderer.

- `catalog.ts` takes only the phrases that the visual's sources write as a text, and each language's culture from `bicraft-locale`: separators, percent sign, units, names of months and days, date patterns.
  A region with a culture of its own (`es-MX`, `pt-PT`, `en-GB`) has what differs from its language's (`REGIONS`); `langOf` gives `es-mx`, and the words stay those of `es`.
- The names of roles and options go in the package's `stringResources`, under a `displayNameKey` ([names](../formats/bicraft-visuals.md#names-in-seven-languages)). A name without a translation is an
  error: the package is not built.
- Another language, and Chinese in traditional characters, shows English.
- **A new phrase goes in the six files.** `the_catalogue_holds_the_phrases_the_visuals_ask_for` fails when one is missing, loses a placeholder, or is asked for by nothing.

A text's width is estimated, never measured, at 0.55 of its size a letter; a Japanese, Chinese or Korean character counts two (`widthUnits`, `clipTo`, twins in `look.rs`, by
[East Asian Width](https://www.unicode.org/reports/tr11/)).

### Reading direction

One setting of the Style card, `style.direction`, for the readers of Arabic, Hebrew, Persian and Urdu:

| Value | The visual reads |
|---|---|
| `ltr`, the default | from left to right, whatever the host's language |
| `rtl` | from right to left |
| `auto` | from right to left when the host's locale is written so: its script decides (`uz-Arab`), else its language |

**The layouts know nothing of it.** A finished layout is mirrored once, by `direction.ts` and by its twin.

- **What turns**: categories, axes, bars, trends, the weeks of a calendar, the flow of a Sankey, the children of a tree, small multiples, legends, titles, scroll bars, messages.
- **What does not**: a text is moved, never reversed, and keeps the direction of its first letter ([UAX #9](https://www.unicode.org/reports/tr9/), P2 and P3). The dial of a gauge is read clockwise in every
  language, as a clock. A picture is not flipped.
- **Keys**: Left goes to the next point, Right to the one before.

`direction_tests.rs` turns each packaged visual, and compares the two mirrors on every golden case. What is left is in [G274](../gaps.md). A whole report's direction is
[another setting](right-to-left.md).

### Dynamic format strings

A measure whose format string is a DAX expression gives each value its own. Every visual with a measure declares `general.formatString`, the property of Learn's
[dynamic format API](https://learn.microsoft.com/power-bi/developer/visuals/dynamic-format); Power BI then gives the format of row `i` in the value column's `objects[i]`.

- `rowFormat` and `ownFormat` (`data.ts`) read it. Without one, the column's `source.format` stands.
- A label takes the value's own format when it is one row's value. A sum of rows, an axis, and a total the visual works out keep the column's.
- Units and decimals set on the Data labels card win.

Golden cases named `own_*` hold the two drawers equal. Not seen in Desktop: [G345](../gaps.md).

## What Desktop was seen to do

Facts from black-box runs that the code relies on. The details of each run are in the format pages and in [the history](../history/community-visuals.md#runtime-m122).

### Seen in Desktop

| Version | Seen | What it binds |
|---|---|---|
| 2.159.1231.0 | A script must assign a global named after the guid, whose `default` is the plugin. One that only registers its plugin leaves an empty frame, without an error | the form of the bundle ([pbiviz](../formats/pbiviz.md#seen-in-desktop)) |
| 2.159.1231.0 | Desktop puts its default title over every visual, by the kind of the roles: the measures, then "par" (by), then the groups, in the order of the roles | `auto_title` in the snapshot; `bicraft_visuals_take_desktop_auto_titles` |
| 2.159.1231.0 | Under the title, the visual's frame has the visual's size less 10 x 26 px | the room that the renderer gives them |
| 2.159.1231.0 | After a selection Desktop updates the visual, and the focus can fall to the document | `refocus`: the mark of the same row takes it back |
| 2.159.1231.0 | `persistProperties` is written in the file: the nodes closed in an org chart come back as `tree.toggled` | what BIcraft reads back; the map's plan and the matrix's widths are kept the same way |
| 2.159.1231.0 | A visual removed from a report leaves its files under `Report/CustomVisuals/`, and Desktop keeps them at a save | the PBIX writer drops the parts that the report no longer lists |
| 2.159.1231.0 | With `displayNameKey` and `stringResources`, the roles and the options are in Desktop's language | `localize` |
| 2.161.851.0 | Seventeen visuals (all but the map and the ring) draw at 246 x 170 px, and their items scroll with the wheel | [the Desktop session](desktop-session.md#done-on-2026-12-29) |

Not seen: high contrast, which Desktop takes from Windows ([G105](../gaps.md)); a report whose package is newer than the program ([G111](../gaps.md)); the packages since 2.0.0.0
([G1212](../gaps.md), [G1265](../gaps.md), [G1361](../gaps.md)); a touch screen.

### Interactions with built-in visuals

Seen in 2.159.1231.0, on a page of BIcraft's visuals beside a column chart, a table, a card and two slicers:

- **From a BIcraft visual**: its selection highlights the column chart, filters the table and the card, and reaches the other BIcraft visuals. A click on a circle of the Venn selects the whole set; the
  count of a region is a tooltip only.
- **Towards one**: Edit interactions offers Filter, Highlight and None for a visual that declares `supportsHighlight`, Highlight by default; Filter and None for the Venn. A highlight rule towards a
  visual that does not declare it is applied as a filter. Slicers, page filters, report filters and a drillthrough filter them all.
- **Without a field in its measure roles**, a visual that declares `supportsHighlight` receives all its rows and no highlights. It stays as it is, in BIcraft too (`highlights` in
  `builtin_visuals.rs`).
- **A bookmark** gives a selection back through `registerOnSelectCallback`.
- The rules that `page.interactions` writes are those that Desktop shows and applies.

## Add a visual

The commit that added the ring (`crates/engine/src/chart_pack/ring.rs`) is a good model.

1. **Write the layout twice**: `crates/render/src/chart_pack/<kind>.rs` and `crates/engine/src/chart_pack/<kind>.ts`, from the same input
   ([one input, two drawers](../formats/chart-pack.md#one-input-two-drawers)). Use the look, the room, the cuts and the readable texts of the runtime, not your own.
2. **Write the class**, `<kind>_visual.ts`, on `PackVisual`: the roles it needs, the input it makes of the data view, the points and their tooltips, the cards of the format pane.
3. **Declare it**: a `Def` in `<kind>.rs`, listed in `chart_pack::VISUALS`; one line in `builtin_visuals::VISUALS`; its name in `EXPORT_NAMES`. The build finds the script by its file name.
4. **Name it in the renderer**: the arms by kind of `crates/render/src/chart_pack.rs` (layout, hits, targets).
5. **Draw its icon** in `crates/visuals/src/icons.rs`, and list it in `BICRAFT_VISUAL_ICONS`.
6. **Translate** its phrases and names in the six catalogues.
7. **Test it**: golden cases, and a line in each list below.
8. **Show it**: a section and its pictures in [visuals.md](../visuals.md), its roles and options in [chart-pack.md](../formats/chart-pack.md), a page of the
   [Inspiration report](inspiration.md), its name in `visuals_readme` (`xtask/src/dist/mod.rs`), a line in `xtask/src/visuals_speed/drawn.rs`.

A chart that a user describes, without code, is a [spec](../formats/spec-visual.md) of the Spec visual. A visual of one's own, outside BIcraft, is a
[visual project](../formats/pbiviz.md#visual-projects): `visual.scaffold`, `visual.build`, `visual.pack`.

### Checks

| Test (`crates/engine/tests/report/`) | Holds |
|---|---|
| `spec_visual_tests.rs`, `bvis_tests.rs`, `chart_pack_tests.rs`, `waterfall_gauge_tests.rs`, `table_pack_tests.rs`, `map_tests.rs`, `ring_tests.rs` | the two drawers equal on golden cases, to 0.011 px; the packaged visual with a stand-in host; round trips through PBIP and PBIX. `BICRAFT_BLESS=1` writes the golden files again |
| `visual_runtime_tests.rs` | formats, keys, selection, tooltips, high contrast, the format pane's model; the capabilities against the API's schema |
| `redraw_tests.rs` | an updated visual shows what a new one shows |
| `direction_tests.rs`, `visual_languages_tests.rs`, `visual_contrast_tests.rs`, `identity_drawing_tests.rs`, `zones_drawing_tests.rs`, `value_icons_tests.rs` | each setting, in both drawers |
| `own_sizes_tests.rs`, here and in `crates/render/src/` | each visual at twelve sizes: no text outside, over another or hard to read; no item missing without a word |
| `look_earlier_tests.rs`, `look_minimal_tests.rs` | an older package's drawing, and Minimal's, do not move |
| `builtin_visuals_tests.rs` | names, roles, first use, older and newer packages, a save that drops one, every export read back |
| `own_visual_interactions_tests.rs` | selections, highlights and filters in BIcraft |

The TypeScript runs under Node when Node is on the PATH. Without it these tests print a note and pass, so **run them with Node before a change of the TypeScript**. Node is never needed to build or to use
BIcraft. What a drawing costs is told by `cargo xtask visuals-speed` ([limits](visuals-speed.md#limits)).

## Outside BIcraft

The visuals ship with BIcraft and as `.pbiviz` files, nothing else. The maintainers decided not to submit them to the Microsoft Marketplace (AppSource) or the Microsoft Store, and to seek no
certification.

- `visual.export_bicraft_visual {name, out}` writes the package that BIcraft embeds, for one visual, a list or `all` (one `<guid>.<version>.pbiviz` each in a folder). It needs no open file. Also
  `bicraft-cli visual export NAME… | --all [--out F|DIR]`, and Insert › Visuals in the app.
- `cargo xtask dist` puts them all in each archive: `visuals/` on Windows, `share/bicraft/visuals/` elsewhere, with a `README.md` that names their versions and their sources. The zip of the release
  page is made of the same files ([releasing](releasing.md)).
- An author imports one with the Visualizations pane's **…**, **Import a visual from a file**: seen in Desktop 2.159.1231.0, after its warning about custom visuals. The steps are in
  [visuals.md](../visuals.md#add-one-to-a-report).

**The Power BI service** was not tried ([G112](../gaps.md)). From Microsoft's public documentation: a report with these visuals draws where the tenant
[allows visuals made with the SDK](https://learn.microsoft.com/en-us/fabric/admin/service-admin-portal-power-bi-visuals) and does not ask for certified ones; else an administrator adds the files as
[organizational visuals](https://learn.microsoft.com/power-bi/admin/organizational-visuals). Export to PowerPoint and PDF and e-mail subscriptions take
[certified visuals](https://learn.microsoft.com/power-bi/developer/visuals/power-bi-custom-visuals-faq), so these are expected to be left out.
