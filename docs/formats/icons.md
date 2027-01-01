# Icons (Insert › Icons, `icon.add`)

Sources: the Lucide icon set, https://github.com/lucide-icons/lucide, release tag `1.87.0`
(commit `63ca41480af7e4a76d8d3484b9f61fcf96d90f9a`, ISC; the icons listed in its `LICENSE`
derive from Feather, MIT), vendored unmodified under `crates/lucide/vendor/`
(`SOURCE.txt`); the report schema's `ResourcePackageItem` expression and `resourcePackages`
(`crates/pbir/schemas/`, MIT); BIcraft's image storage as recorded in [pbir.md](pbir.md), "Text
boxes, images, buttons and page format". Implemented in `crates/lucide` and
`crates/engine/src/icons.rs` (gap G147).

## What is written

Power BI has no icon object of its own: an icon is a standard **image visual** showing an SVG.
`icon.add` writes exactly what `image.add` writes for an SVG file:

| Part | Where | Value |
|---|---|---|
| The SVG | `StaticResources/RegisteredResources/<icon name><16 digits>.svg` (PBIP: a file of the report folder; PBIX: a package part) | the Lucide SVG with its colour, stroke width and size written in (below) |
| Its registration | an item `{name, path, type: "Image"}` of the `RegisteredResources` package of `report.json` `resourcePackages` (legacy layout: item type 100) | the 16 digits come from the bytes, so the same icon in the same colour and size is stored once |
| The visual | `visualType: "image"`, `objects.general[0].properties.imageUrl = {expr: {ResourcePackageItem: {PackageName: "RegisteredResources", PackageType: 1, ItemName}}}`, `objects.imageScaling[0].properties.imageScalingType = 'Fit'` | the size given (default 64 × 64), centred unless `x`, `y` are given |
| Alt text | `visualContainerObjects.general[0].properties.altText` | the icon's name with spaces (`arrow right`), or `alt_text` |

### Why a registered SVG resource

Three forms could carry an icon into a report:

1. **An SVG registered as an `Image` resource** (chosen). It is the form BIcraft already writes for
   Insert › Image (`image.add`) and the one the report schema describes for images
   (`ResourcePackageItem`); the bytes travel inside the file, so the report needs no network and
   keeps the icon in PBIP, PBIR-in-PBIX and legacy-layout PBIX alike.
2. **A `data:image/svg+xml;base64,…` URL** as a literal `imageUrl`. Images by URL are fetched at
   view time; whether Power BI accepts a `data:` URL there was not observed, and the URL form is
   not what Desktop writes for an image inserted from a file.
3. **A custom visual or a font icon.** Not a standard object: Desktop would need a visual package
   or a font the report does not carry.

### The SVG

Lucide's SVGs are 24 × 24 line drawings: a root `<svg … stroke="currentColor"
stroke-width="2" …>` and paths. `icon.add` changes only the root and the colour:

- every `currentColor` becomes the colour (`#RRGGBB`): an SVG shown as an image has no CSS
  colour to inherit, so `currentColor` would draw black;
- the root's `stroke-width` becomes `stroke_width` (0.25 to 6, default Lucide's 2, on the
  24-unit grid, so it scales with the icon);
- the root's `width` and `height` become the visual's size in pixels (the `viewBox` is kept, so
  the drawing scales without blur);
- a comment naming the icon and its licence goes inside the root element; an icon in a theme
  colour adds `; theme colour N` to it.

The colour is written into the file, since an image has no theme reference of its own. A theme
colour (`theme_color`, a swatch number as Desktop's `ThemeDataColor` `ColorId` counts them: 1 the
foreground, 2 and up the data colours, 0 the background) is resolved under the report's theme when
the icon is inserted. The number in the comment lets it follow the theme in BIcraft: each `theme.*`
command that changes the theme writes the new colour over the old one in those SVGs, in the same
undo step (`icons_recoloured` in its answer says how many). The file keeps its name, so every visual
that shows it follows, and nothing else of the drawing changes. A theme changed in Power BI Desktop
leaves the icons as they are until the next theme change in BIcraft.

### Changing an inserted icon

`icon.set` (Change icon in the icon's menu) reads the icon back from its SVG (the name and theme
colour in the comment, the root's `stroke` and `stroke-width`), draws it again with what is given
and registers the result; the old file is dropped when nothing shows it any more. The visual keeps
its place, size, action and formatting. An alt text that was the old icon's name becomes the new
one's; any other stays. An image without that comment is refused.

### Checks

The SVG goes through the checks of an inserted image file (typed by its content, drawn once by
the renderer's decoder before it is stored). `icon.add` refuses an unknown name (suggesting close
matches), `color` with `theme_color`, a theme colour the theme does not have, and sizes or stroke
widths out of range, and leaves the report unchanged.

## Beside a value

A visual that shows an icon beside a value ([visual-identity.md](visual-identity.md#icons)) carries it as one path, not as an SVG: `Icon::outline` (`crates/lucide/src/outline.rs`) writes the icon's paths, circles, ellipses, rectangles and lines
as absolute `M`, `L`, `C` and `Z` on the 24-unit grid, with two decimals, to be stroked 2 wide with round ends and joins. An arc becomes curves of a quarter turn at most (SVG 1.1, appendix F.6). Both drawers read those four letters and refuse any other text.
Only the icons in use go with the report, with one line beside them that names the set and its licence (`licence` in the list).

## Search

`icon.search` and the gallery match the words of each icon's name, Lucide's tags, categories and
former names (`home` finds `house`), and their French equivalents from BIcraft's own word list
(`crates/lucide/src/fr.txt`, about 610 English words translated from their meaning). Every word of
the query must start a word of the icon; accents and case are ignored. The exact name comes first,
then names that start with the query, names holding every word, then the rest by name. Icons Lucide
marks deprecated are left out of searches and still found by name.

## Size in the binary

`build.rs` deflates the 2,177 SVGs (880,073 bytes) and their index into one 152,189-byte blob
(measured 2026-12-03, release 1.87.0), inflated once on first use; the French list adds about
12 kB. The per-icon JSON metadata is read at build time only.

## What Desktop draws (black-box observation)

Power BI Desktop 2.161.851.0 (Store edition, French UI), 2026-12-22: a PBIX BIcraft wrote with
`icon.add` (icons in a hex colour and in a theme colour, on a report with a custom theme), opened
and saved with `oracles/packaging-oracle/open-save.ps1`. It opened with no message, every icon was
drawn in its colour, and the saved file held every image visual and resource as BIcraft wrote
them. One difference of look: with a theme that gives visuals a white background and padding,
Desktop drew these image visuals without either, so the icon fills its box, while BIcraft's
renderer paints the background and insets the icon.
