# A visual identity: a report's visuals in one style of its own

Sources: our own design, drawn from a sketch of one column chart in six styles. The drawing uses SVG 1.1
`pattern` and `linearGradient`, Filter Effects 1 `feDropShadow` and CSS `font-variant-numeric`; how a
report theme sets a visual's properties (`visualStyles`, by visual type, then `*`, then the object's name) is
Microsoft Learn's "Use report themes in Power BI Desktop" and the public report theme schema. ROADMAP M12.3, G1265.

An identity is a set of settings, each optional. **Without one a visual draws as it did, to the byte.** The
visuals of ours take them since 2.1.0.0 (the Line / Area+ since 2.2.0.0); a report that holds an older package
shows none, in Power BI as in BIcraft, until `identity.apply` brings the package up to date.

![A report in the Comic identity](../images/visuals/identity-comic.png)

The same report in [Press](../images/visuals/identity-press.png), [Poster](../images/visuals/identity-poster.png), [Soft](../images/visuals/identity-soft.png), [Night](../images/visuals/identity-night.png) and
[Plain](../images/visuals/identity-plain.png) (`examples/visual-identity.json`).

## The settings

Before, a visual of ours had a style (Modern, Minimal, Bold), a palette, rounded corners, a gradient of the mark's own colour, a shadow
and a card, each on or off, and the font, size, colour and bold of its texts ([visual-look.md](visual-look.md)); patterns only in high contrast.
These stay, and the settings below come on top.

**The settings are ordinary ones**: each can be set alone, from the plain look, in the Format pane of a visual (Bars, Fill, Outline and shadow, Title,
All values, All names, Background and lines, What stands out, after the visual's first card), and an identity is only a set of them under a name.
After an identity is applied the pane shows its values, each can be changed alone, and **Save as an identity…** keeps the visual's.
Where an older setting says the same (rounded corners, gradient, shadow and card of the Style card; the colour, width and dash of the gridlines and of the axis),
it shows only where the report sets it. A visual with a title of its own (card, slicer, matrix) shows that one, or the drawing's once it is switched on.

![A histogram whose settings were changed one by one, beside the Format pane](../images/visuals/identity-pane.png)

One table, `KEYS` of `crates/render/src/identity.rs`, gives the visuals' capabilities, the
TypeScript's table (`identity_keys.ts`, written at build), both format panes and `identity.list`. A section is
a format object of the visual: `fills` is `idFills`, `values` is `idValues`.

| Section | Settings |
|---|---|
| `fills` | `kind` (`plain`, `gradient`, `hatched`, `dotted`, `lines`, `bricks`, `image`), `color1` to `color8` (the first colours of the palette), `to` and `turn` (the gradient's other colour and direction), `ink`, `paper`, `scale` (50 to 400 %); `named`: [a colour for each name](#a-colour-for-each-name); `image1` to `image4` and the settings of [an image of one's own](#an-image-of-ones-own) |
| `edges` | `color`, `width` (0 to 10 px), `shadow` (`none`, `soft`, `hard`), `shadowColor`, `shadowX`, `shadowY`, `shadowBlur` |
| `bars` | `round` (0 to 100 % of half the bar's width, 100 a half circle), `ends` (`value`, `both`), `slant` (0 to 60 px); an earlier form, `shape` and `size` in px, is still read |
| `title` | `show`, `text`, `family`, `weight`, `size` (8 to 96), `spacing`, `capitals`, `color` |
| `values` | `family`, `weight`, `size`, `spacing`, `color`, `place` (`outside`, `inside` the bar), `figures` (`font`, `lining`, `old`) |
| `names` | `family`, `weight`, `size`, `spacing`, `capitals`, `color` |
| `ground` | `color`, `to`, `turn`, `grain`, `image` with the same settings, `margin`, `corner`, `edgeColor`, `edgeWidth`, `shadow` (`none`, `soft`, `hard`), `shadowColor`, `shadowSize`, `page`, `rule`, `ruleColor`, `grid` (`shown`, `none`), `gridColor`, `gridWidth`, `gridStyle`, `axisColor`, `axisWidth` (0: none), `axisStyle` |
| `icons` | `list`, `place`, `size`, `gap`, `ink`, `color`, `disc`, `discColor`, `repeat`: [Icons](#icons) |
| `accent` | `on` (`none`, `largest`, `smallest`, `last`, `named`), `name`, `color` (or a measure's rule, row by row) |

Five more sections say where the parts of the visual stand, not how they look: [visual-zones.md](visual-zones.md). High contrast keeps those.

A setting without a meaning in a visual is not one of its properties (`applies`): no pattern on the calendar's cells,
whose colour is their value, nor on cards, slicer items and tree nodes, which hold texts; bar ends only
where there are bars (of them the ring has the rounding, for its parts); gridlines and axes only where there are some; what stands out only where rows have marks;
no shadow on a map.
A measure's rule for the colour that stands out is offered by the bullet, the dumbbell, the Waterfall+, the
Marimekko, the Scatter+, the ring, the map, the org chart, the Sankey and the calendar (`RULED`), whose marks are of a row.
A bin of a histogram, a box, a Venn set and a point of a curve are of several rows, so no row's rule is theirs. The gauge, the card, the slicer and the matrix have
no item that stands out: one figure, the reader's choice, or cells with rules of their own.

What a visual sets itself wins: its own gridlines, outline, fonts and colours stay.

## How it is drawn

A layout runs as always, with the identity's sizes and colours in its look (`wear`), so it keeps room for large
texts. It says of each mark what it is (`Mark`: bar, block, tile, area, swatch, plate, dot, value), and one pass then
dresses them (`dress`), in both drawers.

- **Fills.** `color1` to `color8` replace the palette's first colours. A pattern is drawn in the mark's own colour on the
  ground's, so several series stay apart; `ink`, `paper` and `to` are those of the first series. A translucent
  shape (a Venn set, an area, a box) has its pattern see-through. The patterns are those of high contrast, in one code
  (`paint.ts` `pattern`, `inks.rs` `weave`), with bricks and the paper's grain added.
- **No point of a mark goes past its value on the axis.** One rule for every visual, whatever the end, the outline and
  the side a bar grows to: a reader who takes the furthest point of a mark reads its value. A test holds it in both drawers.
- **Outline.** Drawn inside the mark, at most a third of it, so that the mark ends where its value is. A pattern
  without an outline has a 1 px one in its ink.
- **Shadow.** Under bars, blocks, tiles and cards, for at most 400 marks: past them there is none. It reaches out by at
  most half the mark's smaller side, so the shadow of a thin bar is no second bar. A hard one does not fall past the value at the end of its bar.
- **Bar ends.** The value is read at the end of a straight bar, at the top of a rounded one, and **at the furthest corner of a
  slanted end**, which leans back from it (until 2026-12-30 its middle was at the value, and nobody could tell). It leans by half
  the bar's length or width at most, so that a small bar stays a bar; the inside of a stack stays square.
- **Values inside.** A value past the end of its bar goes inside when the bar has the room, and stays outside
  otherwise; one that straddles the end goes inside, and one the layout wrote inside already goes under the slope of a slanted end. One that would touch a name (the value under a fall, near the
  axis) goes to the other side of its bar, or is written smaller. Over a pattern a text stands on a plate of the ground's colour.
- **Texts.** Letter spacing and capitals make names and values smaller, never wider: they stay in the room the layout
  kept. A text is measured with the width of its own font: the layouts take a letter to be 0.55 of its size, a monospaced
  font's is 0.61, as a few wide ones (Lucida, Century Gothic, Rockwell), a black one's 0.67, an extended one's 0.75, by their names (`em_of`). Texts of one line that would touch for it are written smaller together, and none is cut at the
  visual's edge. Values one over the other that would touch are written smaller together. A title has its real size, reduced until it
  fits (12 px at least), measured with the width of its own font.
- **What stands out** takes its colour and stays plain among patterned marks. The largest and the smallest are told by the
  marks' size, or by the median of a box, the end of a pair, the height of a point, the value of a day. In a Sankey they are flows, which their two ends name; a node stands out by its own name. A total is never chosen,
  and when two are the largest none stands out.
- **A card of its own.** With rounded corners, an outline or a shadow, the ground is a card drawn by the visual itself, inside its
  size (the shadow has its room there), over the page; the container then has no background. `page`, the colour of the pages behind the cards, is
  no setting of a visual: the report's theme holds it.
- **The tiles of a page.** An identity with a ground put on a whole report gives its corners, its outline and its shadow to the containers, in the
  theme, the same for our visuals and Power BI's own, so that the tiles of a page line up; ours then draws its ground inside the outline, without a card of its own.
  A visual given an identity of its own draws its card itself, and its container is hidden until the next identity.
- **A curve** alone and without markers shows the point that stands out.
- **Around the drawing** (`frameOf`, `within`): the ground, its grain, the rule and the visual's own title; the drawing takes what
  is left. The title is the one set, else the automatic one ("Sales by City"). A visual with less than 60 px left
  under its title has none.

Texts keep 4.5:1: values, names and title whose colour does not read on the ground turn black or white,
and a theme's colour lost on the ground comes nearer to the ink until it has 3:1. **High contrast wins**: no
identity is drawn in it.

Old style and lining figures are the font's own (`onum`, `lnum`); a font without them keeps its figures. A font this machine
lacks is told by `identity.apply` and `report.render` (`fonts_missing: [{font, drawn_with}]`); Power BI falls
back along the same CSS list without telling.

## A colour for each name

`fills.named` (`idFills.named`, "Colors by name", from version 2.6.0.0): a text of pairs, `North = #D9820B; South = #117568`, up to 30,000 bytes and 1,000 names. A name ends at the last
`=` that a colour follows, so it may hold `=`, `;` and `#`. The case and the spaces around a name are not told apart; the first of two alike wins. Code: `crates/render/src/named.rs` and its
twin `visual_runtime/named.ts`.

- **Which visuals** (`identity::NAMED`): those whose colours tell values apart. The Spec visual (a series by its name or its measure's, a category), Line / Area+, Marimekko and Scatter+ (their
  series and groups), Waterfall+ (a step, however the others are coloured; its legend keeps the colours of its kinds), Venn, map, Sankey, ring, and the org chart (a branch by the
  name of its head, the root by its own).
- **What wins**: a measure's rule row by row, then the colour by name, then the one by place (`colors.series1`, a node's own of the Sankey comes before the name), then the palette. *Other*, which stands for several values, has none.
- It is text that is drawn: a date or a number is named as the visual writes it. In high contrast there are two inks, and no colour by name.
- `visual.format {colors: {"Product[Name]=Bikes": "#D9820B"}}` and `visual.series` write it for these visuals, for a text, a whole number or a measure.

## An image of one's own

Since 2.4.0.0 (G1355) a fill and a ground take an image the author loads, laid as a mosaic. Public sources: SVG 1.1 `pattern`
and `feColorMatrix`; RFC 2397 for the `data:` text; the report theme schema for `visualStyles`.

![A ring, a histogram and a Marimekko filled with three images, over a page of leaves](../images/visuals/patterns.png)

The same on a [dark ground](../images/visuals/patterns-dark.png) and [360 px wide](../images/visuals/patterns-360.png) (`examples/visual-patterns.json`).

`fills.kind` is `image`; `fills.image1` names the image of every mark, `image2` to `image4` those of the next colours (they come
round again). `ground.image` names that of the ground. The other settings have the same names in both sections:

| Setting | What it says | Without it |
|---|---|---|
| `imageSize`, `imageUnit` | the tile: a percentage of the image, whose longer side is 64 px at most at 100 %, or its width in points. Drawn once, the percentage is of the size that fits | 100 % |
| `imageRepeat` | `side` (side by side), `bricks` (each row moved by half), `mirror` (each the mirror of its neighbours, so that the edges meet), `whole` (once, whole), `cover` (once, filling the shape) | `side` |
| `imageGap` | 0 to 200 px between two | 0 |
| `imageTurn` | -180 to 180 degrees; drawn once and turned, it still holds in the shape, or still fills it | 0 |
| `imageStart` (fills) | `shape`: from the foot of each mark; `visual`: from the visual's corner, so that neighbours go on with one another | `shape` |
| `imageInk` | `own`: its own colours; `mark`: a stencil in the mark's colour (on a ground, in that of the texts), so that the legend still speaks | `own` |
| `imageOpacity` | 0 to 100 % over what is under it | 100 % |

- **A stencil** draws what is not transparent; of an image without any transparency, what is dark, by its luminance.
- **The mark is still told.** An image in its own colours has a 2 px outline in the mark's colour, a legend's swatch shows the image whole. A
  country of a map takes it as a stencil always: its shade is its value. High contrast puts images away.
- **Texts** over an image stand on a plate of the ground's colour, whatever their ink, those that lean and the title too: 4.5:1 is held between the ink and the plate.
- **Tiles are a whole number of pixels**, and in BIcraft's renderer each ends on the device pixel the next starts on, at any scale: no line shows between two.

### Where it is kept

Once, in the report's theme: `visualStyles.*.*.idImages[0]` has `image1` to `image8`, each the text
`data:image/png;name=<name>;base64,…`. A packaged visual reads its own properties and nothing else of the report (no resource, no address), and the theme's
`*` style reaches every visual without a copy in each. So an identity, a new visual, undo, a saved report and an exported theme have it by themselves;
`visual.copy` (`patterns`) and an identity's file (`images`) carry the ones they name. A theme put over the report leaves the images its visuals name.

Limits, ours: 8 images; each brought down to 512 px on its longer side, then until its PNG has 90 KB. One given as the image of a ground, which may be drawn
once over a whole visual, keeps up to 1,600 px and 290 KB, while all of them together have at most 720 KB. No limit of a
property is documented; developers of visuals report about a million characters kept, and the images stay under it. A ninth takes the place of one nothing names.

**Loading.** PNG, JPEG, WebP, GIF (its first image), and SVG drawn once into pixels: no script, no address or file followed, no text drawn. The size in the
header is refused past 16 million pixels before anything is decoded, and what an SVG may cost is counted before it is drawn. The file is written anew as a PNG, so what a camera notes in it (a
place, a name) does not go into the report; the picture is turned as the note of its orientation says.

`visual.format` and `identity.apply` take `images` (paths, under the read root in server mode) or `image_data` (`[{name, data}]`), and answer the size and weight of each; `identity.list` lists those
the report keeps and whether something names them.

### A page, and Power BI's own visuals

A page's background in Power BI takes one image, `normal`, `fit` or `fill`: no mosaic. `page.format` with `background_mosaic` (`size`, `unit`, `repeat`, `gap`, `turn`, `ink`, `opacity`) lays the image and stores
that one picture of the page, at most twice its size. The settings and the image it was made from (4 MB at most) are kept in that PNG, in a chunk of BIcraft's (`bcGR`) that
other programs leave aside: so the page's format window shows them, `background_mosaic` changes them without the image, null puts the image back, and another size of the page, or another colour under a
small motif, lays the picture again. A program that writes the picture anew drops them: it is then an image like another.

Of Power BI's own visuals, the container (`background`: `show`, `color`, `transparency`) has no image in the published theme schema; the plot area of fifteen of them takes one
([plotArea.image](visual-options.md#the-plot-areas-image)). Over a mosaic of the page, their background can be made transparent.

## A small motif on a colour

Since 2.5.0.0 (G1367) a mark keeps its plain colour and a small motif is repeated over it in one ink: an icon of the Lucide set, or a logo of one's own
(`crates/render/src/motif.rs` and its twin `motifs.ts`). It is laid as an image is, from an icon's paths in place of pixels.

![A ring whose parts have a wind turbine, a sun, a drop and a flame, columns with a logo and a Marimekko with a cup, a leaf and a slice of cake](../images/visuals/motifs.png)

The same on a [dark ground](../images/visuals/motifs-dark.png) and [360 px wide](../images/visuals/motifs-360.png) (`examples/visual-motifs.json`).

`fills.kind` is `motif`, and `fills.motifs` says which; `ground.motifs` lays one over the ground. The other settings have the same names in both sections:

| Setting | What it says | Without it |
|---|---|---|
| `motifs` | an icon's name, `{"image": name}` for one of [the report's images](#an-image-of-ones-own), a list of up to four (one for each colour in order, coming round again), or `{marks, of: {value: icon}}` | none |
| `motifSize`, `motifGap` | the side of a motif and what is left between two, in pixels | 14 and 14 |
| `motifRows` | `bricks` (each row moved by half) or `straight` | `bricks` |
| `motifTurn` | -180 to 180 degrees, the rows with the motifs | 0 |
| `motifInk` | `auto`, `white`, `dark`, `lighter` or `darker` than the colour under it, `own` (`motifColor`) | `auto`: white or dark, the one with the greater contrast |
| `motifStrength` | 0 to 100 % | just enough to be seen: a contrast of 1.5 with the mark's colour, 1.14 with the ground's, so that it is as strong on a pale colour as on a deep one |
| `motifWhere` (ground) | `visual`, or `chart`: what the title leaves | `visual` |

- **By value.** `of` gives a value its own motif, found by its name as an icon beside a value is; a value that is sorted or filtered keeps it. The others take that of their colour. A swatch of a legend takes the one all the marks of its colour have.
- **Room.** The space between two gives way so that a bar holds a whole number of motifs from side to side, and a tile in both directions (the rows moved by half are cut at both edges); with fewer than three across, the rows are straight. A bar thinner than 23 px has smaller ones, one thinner than 10 px none. A small bubble has one, in its middle.
  The parts of a ring, the areas and the countries share one mosaic, which goes on from one to the next.
- **The colour stays the value.** A country keeps its shade under the motif, a translucent shape stays see-through, and what stands out stays plain. A motif adds no outline.
- **Texts** over a motif stand on a plate of the mark's own colour, so that the motif stops around the letters. Over a ground the faint motif goes on under them: a plate comes only where the ink has not 4.5:1 with the ground and with the motif too.
- **Kept** as one text, `{marks, of, art, licence}`, with the drawings in use and no other, 30,000 characters at most. Commands take the short forms above. High contrast puts motifs away; a report that holds an older package shows its marks plain until a command brings it up to date.

`page.format` with `background_motif` (`icon`, or the image given with it; `size`, `gap`, `rows`, `turn`, `ink`, `color`, `strength`) covers a page, in one picture as `background_mosaic` does: 28 px and 56 px apart without a size.

## On a map

BIcraft Map takes the title, the values and the names of its places (each with its font, size and colour), the ground, the outline, the colours, and:

- **a pattern on the coloured countries**, in the shade of the value on the ground's colour, as in the legend: the shade is still
  the value. For that reason a gradient is for the bubbles only. A bubble's pattern lets the land be seen. The tiles, the dots and the halo of a density take the colours alone: they are too small for a pattern, and an outline would fill their gap;
- **an outline** of 2 px at most round a country, and a sixth of its smaller side at most, so that a small one is not lost under it; without an outline the borders stay;
- **what stands out**: the country with its islands, the bubble, the tile or the dot, or the flow with its whole curve and its two ends.

It has no shadow, no bar ends, no gridlines: they are not in its Format pane.

## Shares

BIcraft Ring takes every setting but the slant, the gridlines and the place of the values. Its parts keep inside their angle whatever their outline, and
their shadows lie under all of them, never on the part before.

## Icons

An icon that goes with a value: a wind turbine beside Wind, a sun beside Solar, a warning beside a figure under its target
(`crates/render/src/value_icons.rs` and its twin `value_icons.ts`, G1357).

![A ring of energies with an icon beside each name, then inside each part, in place of the names, and by rules](../images/visuals/icons-ring.png)

The same [on a dark ground](../images/visuals/icons-ring-dark.png), [360 px wide](../images/visuals/icons-ring-360.png) and [in six identities](../images/visuals/icons-identities.png), drawn from
`examples/visual-icons.json`.

A row of icons has straight bars whatever the identity says of their ends, and an icon inside a slanted bar stays under its slope.

**The icon belongs to the value, not to its rank.** `list` is a JSON text: `of`, the icon of each value by its name (without its case or the spaces around it, as DAX compares);
`others`, that of the values without one of their own (a date never takes it); `rules`; and `art`, the drawings of the icons in use and no other. A value that is sorted, filtered or refreshed
keeps its icon; one renamed in the data is a new value.

- **Choosing.** Format, *Icons of the values*, or `visual.icons {values}`. *Propose icons* (`visual.propose_icons`) looks at the words of the values in English, French, German, Spanish, Japanese, Portuguese and Chinese
  (`crates/lucide/src/values.txt`, BIcraft's own list) and puts nothing before Apply. `column` reads the icon's name of each value from a column; each refresh of the data reads it again, and a value takes its new icon; an icon chosen by hand keeps its value, and null lets the column go. The window under the ribbon sets the values, the rules and the images too.
- **An image of one's own** is an icon too (`{"image": name}`, with `images` or `image_data` as in `identity.apply`): one of [the report's images](#an-image-of-ones-own), whole and in its own colours. It makes no pictogram, and high contrast puts it away. In the window, an image of the report's or a file.
- **Rules.** The first that is true of the value's figure gives an icon at the other side of the name: `under` or `over` `n`, `between` `n` and `to`, `under_target` or `over_target` (BIcraft Bullet, and the change of a Dumbbell against its start).
  The figure is the row's one number. A value drawn by several rows, or a row of several numbers, has none by a rule: BIcraft does not add them up to decide.
- **Where** (`place`): before or after the name, in its place, over the figure (after it, beside a level bar), or inside the mark. A name is on the axis, in the legend, beside the mark, on a card, in a list, in a table's row: its icon follows it there.
- **How it looks.** `size` (60 to 500 %) and `gap` are parts of the text's size. The colour is the value's own, else `ink`: the text's, the mark's, or one colour. One that has not 3:1 on what is under it gives way to the text's, then to black or white.
  With `disc` it stands on a disc; over a pattern it always does.
- **Room.** The layouts keep the icon's room as if it were letters of the name (a tag of private characters), so names are cut and thinned out as usual. **The icon goes before the text does**: when icons would hide a name, the visual is laid out without them; a name that is whole without its icon loses the icon;
  all the icons get smaller together (to 72 %) where lines are close; and when fewer than two names in three would keep theirs, none has one. No icon is drawn over a text, over another icon, outside its mark or outside the visual.
- **Pictograms** (`repeat`): the bars of BIcraft Spec and Bullet as rows of their value's icon, one for so many, the last one cut at the value. The figure stays written and a line under the drawing says what one icon is ("One icon for 10 (Amount)"). Only where each bar is as long as its figure says,
  from one baseline, and an icon has 7 px: else the bars are drawn as they were, without that line.
- **From right to left** the icon changes side with the text and is not reversed. **High contrast** keeps the icons, in the text's colour over an edge of the page's. In a PDF they are vectors. A screen reader hears the value's name; the icon is hidden from it.

BIcraft Histogram (bins) and Calendar Heatmap (days) have no values with a name, so no icons. Power BI's own charts have no place for one: their format has icons only in the cells of a table or a matrix, by conditional formatting.

An identity that is applied leaves the icons, which are of the visual's data; saving a visual's identity leaves them out for the same reason.

## In a report

Switching the drawing's title on in the pane hides the container's and takes its text; switching it off brings it back, as Plain and an identity without a title do.

`identity.apply` writes an identity in the report's theme, under `visualStyles.<visual type>.*` for each of ours, so
a visual added later has it by itself. It clears the settings of an identity the visuals hold themselves,
hides the container's title where the visual draws its own (a title a visual gives itself moves into its drawing; one a measure
writes stays in the container) and, unless `others` is false, gives the other visuals what the theme format has: data colours,
background, border and shadow of the container, page colour, fonts and colours of the texts, titles, subtitles and legends, and
a thicker ring for the donut (BIcraft Ring takes the whole identity). They cannot have the patterns, the outline and the shadow of the marks, the bar ends nor the item that stands out. Nothing more is promised for them.

The report's annotation `BIcraft_Identity` keeps `{current, font, tiles, saved, before, created, titles, framed, said}`: the identities saved under a
name, the families of the names (the texts of Power BI's own visuals take the whole list, the theme's own entry having the first alone), whether the containers are shared, and what the theme, the titles and the containers were, so that Plain, or another identity, starts from them.

A file is `{"bicraft_identity": 1, "name": …, "settings": {section: {key: value}}}`, at most 64 KB. It names its fonts and does not carry them: many font licences forbid it. What is no setting
is left out and listed (`ignored`).

Ready ones, in `crates/visuals/identities/`: Press, Poster, Soft, Comic and Night, made of these settings only;
Plain, the sixth, has none and is the default.

## Over the base theme

Power BI Desktop (2.161.851.0, seen on 2027-01-01 in reports of ours) gives a custom visual every style of the report's theme as if the report had set it, those of the
`*` type too, those of the base theme included: for each object and property that the visual's capabilities declare. Our older properties have the
names of Power BI's own (`legend.position`, `valueAxis.labelColor`, `valueAxis.gridlineColor`), and what is set by them comes before an identity. So the base theme put
the legend at the bottom, its grey on the labels of a dark ground and its gridlines where the identity has none.

What the author chose wins. `identity.apply` therefore says the identity by those properties too: the colour of the legend and of the axis labels, the
colour and the kind of the gridlines, whether there are any, and the legend where the visual puts it by itself. Each ink is the one the visual draws that text in by itself (the rows of a bullet and a dumbbell have that of the figures, the legend of a dumbbell and of a Spec that of the names). For the report they are in the theme, under each visual's
type, which wins over `*`; for one visual they are in the visual, where it sets nothing itself. The ring places its legend by the room it has: that is `Auto`,
a value none of its choices has, written in the visual in both cases, for Desktop gives such a value from a visual and leaves it aside in a theme. They go with the identity: the annotation's `said` keeps what was written in which
visual, and what was changed since stays. A report that had its identity before 0.16.3 has them once the identity is applied again.

Not said: the sizes of the base theme's axis texts (`"10.5"`, a text, which our visuals leave aside) and a visual without an identity (the base theme serves it).

**A BIcraft Spec** has its legend, axes and gridlines in its definition. `visual.set_spec` says them by the same properties in the visual, where it says nothing itself; another definition takes back what the one before said.

**`render` and the app** give our visuals the theme's styles in the same way (`theme::with_styles`): each property the capabilities declare that the styles of `*` or of the visual's type set, where the visual does not. Of a Fluent 2 base theme without its
file, those measured (`theme_fluent2::passed`): the legend at the bottom without its title, grey axis labels, solid `#F0F0F0` gridlines, no axis title, an opaque plot. Sizes are left aside. Power BI also writes the title and the subtitle of a visual that has none.

**A report of before 0.16.3** has its identities, and one of before 0.16.4 its specs, said by `report.update_visuals`, which answers `said_over_theme`.

## Not seen in Power BI Desktop

The annotation is kept by a save made there (2.161.851.0). Not seen: whether it is after a change of theme made there, and whether its own import of a theme file accepts texts of 120,000 characters (G1265).
