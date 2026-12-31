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
| `fills` | `kind` (`plain`, `gradient`, `hatched`, `dotted`, `lines`, `bricks`), `color1` to `color4` (the first colours of the palette), `to` and `turn` (the gradient's other colour and direction), `ink`, `paper`, `scale` (50 to 400 %) |
| `edges` | `color`, `width` (0 to 10 px), `shadow` (`none`, `soft`, `hard`), `shadowColor`, `shadowX`, `shadowY`, `shadowBlur` |
| `bars` | `round` (0 to 100 % of half the bar's width, 100 a half circle), `ends` (`value`, `both`), `slant` (0 to 60 px); an earlier form, `shape` and `size` in px, is still read |
| `title` | `show`, `text`, `family`, `weight`, `size` (8 to 96), `spacing`, `capitals`, `color` |
| `values` | `family`, `weight`, `size`, `spacing`, `color`, `place` (`outside`, `inside` the bar), `figures` (`font`, `lining`, `old`) |
| `names` | `family`, `weight`, `size`, `spacing`, `capitals`, `color` |
| `ground` | `color`, `to`, `turn`, `grain`, `margin`, `corner`, `edgeColor`, `edgeWidth`, `shadow` (`none`, `soft`, `hard`), `shadowColor`, `shadowSize`, `page`, `rule`, `ruleColor`, `grid` (`shown`, `none`), `gridColor`, `gridWidth`, `gridStyle`, `axisColor`, `axisWidth` (0: none), `axisStyle` |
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
custom visual's objects at once, keeps the annotation, and accepts the theme file under its own schema check.
