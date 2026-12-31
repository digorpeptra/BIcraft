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
| `fills` | `kind` (`plain`, `gradient`, `hatched`, `dotted`, `lines`, `bricks`, `image`), `color1` to `color4` (the first colours of the palette), `to` and `turn` (the gradient's other colour and direction), `ink`, `paper`, `scale` (50 to 400 %); `image1` to `image4` and the settings of [an image of one's own](#an-image-of-ones-own) |
| `edges` | `color`, `width` (0 to 10 px), `shadow` (`none`, `soft`, `hard`), `shadowColor`, `shadowX`, `shadowY`, `shadowBlur` |
| `bars` | `round` (0 to 100 % of half the bar's width, 100 a half circle), `ends` (`value`, `both`), `slant` (0 to 60 px); an earlier form, `shape` and `size` in px, is still read |
| `title` | `show`, `text`, `family`, `weight`, `size` (8 to 96), `spacing`, `capitals`, `color` |
| `values` | `family`, `weight`, `size`, `spacing`, `color`, `place` (`outside`, `inside` the bar), `figures` (`font`, `lining`, `old`) |
| `names` | `family`, `weight`, `size`, `spacing`, `capitals`, `color` |
| `ground` | `color`, `to`, `turn`, `grain`, `image` with the same settings, `margin`, `corner`, `edgeColor`, `edgeWidth`, `shadow` (`none`, `soft`, `hard`), `shadowColor`, `shadowSize`, `page`, `rule`, `ruleColor`, `grid` (`shown`, `none`), `gridColor`, `gridWidth`, `gridStyle`, `axisColor`, `axisWidth` (0: none), `axisStyle` |
| `accent` | `on` (`none`, `largest`, `smallest`, `last`, `named`), `name`, `color` (or a measure's rule, row by row) |

Five more sections say where the parts of the visual stand, not how they look: [visual-zones.md](visual-zones.md). High contrast keeps those.

A setting without a meaning in a visual is not one of its properties (`applies`): no pattern on the calendar's cells,
whose colour is their value, nor on cards, slicer items and tree nodes, which hold texts; bar ends only
where there are bars (of them the ring has the rounding, for its parts); gridlines and axes only where there are some; what stands out only where rows have marks;
no shadow on a map.
A measure's rule for the colour that stands out is offered by the bullet, the dumbbell, the Waterfall+, the
Marimekko, the Scatter+ and the ring, which receive a colour for each row.

What a visual sets itself wins: its own gridlines, outline, fonts and colours stay.

## How it is drawn

A layout runs as always, with the identity's sizes and colours in its look (`wear`), so it keeps room for large
texts. It says of each mark what it is (`Mark`: bar, block, tile, area, swatch, plate, dot, value), and one pass then
dresses them (`dress`), in both drawers.

- **Fills.** `color1` to `color4` replace the palette's first colours. A pattern is drawn in the mark's own colour on the
  ground's, so several series stay apart; `ink`, `paper` and `to` are those of the first series. A translucent
  shape (a Venn set, an area, a box) has its pattern see-through. The patterns are those of high contrast, in one code
  (`paint.ts` `pattern`, `inks.rs` `weave`), with bricks and the paper's grain added.
- **No point of a mark goes past its value on the axis.** One rule for every visual, whatever the end, the outline and
  the side a bar grows to: a reader who takes the furthest point of a mark reads its value. A test holds it in both drawers.
- **Outline.** Drawn inside the mark, at most a third of it, so that the mark ends where its value is. A pattern
  without an outline has a 1 px one in its ink.
- **Shadow.** Under bars, blocks, tiles and cards, for at most 400 marks: past them there is none. It reaches out by at
  most half the mark's smaller side, so the shadow of a thin bar is no second bar.
- **Bar ends.** The value is read at the end of a straight bar, at the top of a rounded one, and **at the furthest corner of a
  slanted end**, which leans back from it (until 2026-12-30 its middle was at the value, and nobody could tell). It leans by half
  the bar's length or width at most, so that a small bar stays a bar; the inside of a stack stays square.
- **Values inside.** A value past the end of its bar goes inside when the bar has the room, and stays outside
  otherwise; one that straddles the end goes inside, and one the layout wrote inside already goes under the slope of a slanted end. One that would touch a name (the value under a fall, near the
  axis) goes to the other side of its bar, or is written smaller. Over a pattern a text stands on a plate of the ground's colour.
- **Texts.** Letter spacing and capitals make names and values smaller, never wider: they stay in the room the layout
  kept. A text is measured with the width of its own font: the layouts take a letter to be 0.55 of its size, a monospaced
  font's is 0.61, a black one's 0.67. Texts of one line that would touch for it are written smaller together, and none is cut at the
  visual's edge. Values one over the other that would touch are written smaller together. A title has its real size, reduced until it
  fits (12 px at least), measured with the width of its own font.
- **What stands out** takes its colour and stays plain among patterned marks. The largest and the smallest are told by the
  marks' size, or by the median of a box, the end of a pair, the height of a point. A total is never chosen,
  and when two are the largest none stands out.
- **A card of its own.** With rounded corners, an outline or a shadow, the ground is a card drawn by the visual itself, inside its
  size (the shadow has its room there), over the page; the container then has no background. `page`, the colour of the pages behind the cards, is
  no setting of a visual: the report's theme holds it.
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

Limits, ours: 8 images; each brought down to 512 px on its longer side, then until its PNG has 90 KB. No limit of a
property is documented; developers of visuals report about a million characters kept, and eight images are under it. A ninth takes the place of one nothing names.

**Loading.** PNG, JPEG, WebP, GIF (its first image), and SVG drawn once into pixels: no script, no address or file followed, no text drawn. The size in the
header is refused past 16 million pixels before anything is decoded, and what an SVG may cost is counted before it is drawn. The file is written anew as a PNG, so what a camera notes in it (a
place, a name) does not go into the report; the note that turns a photograph is not followed either.

`visual.format` and `identity.apply` take `images` (paths, under the read root in server mode) or `image_data` (`[{name, data}]`), and answer the size and weight of each; `identity.list` lists those
the report keeps and whether something names them.

### A page, and Power BI's own visuals

A page's background in Power BI takes one image, `normal`, `fit` or `fill`: no mosaic. `page.format` with `background_mosaic` (`size`, `unit`, `repeat`, `gap`, `turn`, `ink`, `opacity`) lays the image and stores
that one picture of the page, at most twice its size; a page made larger afterwards stretches it. Of Power BI's own visuals, the container
(`background`: `show`, `color`, `transparency`) has no image in the published theme schema; the plot area of fifteen of them (`plotArea.image`) takes one, which BIcraft neither writes nor draws yet (G1356).
Over a mosaic of the page, their background can be made transparent.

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

## In a report

Switching the drawing's title on in the pane hides the container's and takes its text; switching it off brings it back.

`identity.apply` writes an identity in the report's theme, under `visualStyles.<visual type>.*` for each of ours, so
a visual added later has it by itself. It clears the settings of an identity the visuals hold themselves,
hides the container's title where the visual draws its own (a title a visual gives itself moves into its drawing; one a measure
writes stays in the container) and, unless `others` is false, gives the other visuals what the theme format has: data colours,
background, border and shadow of the container, page colour, fonts and colours of the texts, titles, subtitles and legends, and
a thicker ring for the donut (BIcraft Ring takes the whole identity). They cannot have the patterns, the outline and the shadow of the marks, the bar ends nor the item that stands out. Nothing more is promised for them.

The report's annotation `BIcraft_Identity` keeps `{current, saved, before, created, titles}`: the identities saved under a
name, and what the theme and the titles were, so that Plain, or another identity, starts from them.

A file is `{"bicraft_identity": 1, "name": …, "settings": {section: {key: value}}}`, at most 64 KB. What is no setting
is left out and listed (`ignored`).

Ready ones, in `crates/visuals/identities/`: Press, Poster, Soft, Comic and Night, made of these settings only;
Plain, the sixth, has none and is the default.

## Not seen in Power BI Desktop

Written from the public documents and never opened there (G1265): that Desktop applies a theme's `visualStyles` to a
custom visual's objects at once, those of the `*` style too, keeps the annotation, and accepts the theme file under its own schema check, with texts of 120,000 characters.
