# Map visuals: map, filled map, shape map, Azure Maps

Sources: Microsoft Learn, [Create Shape Map visualizations in Power BI](https://learn.microsoft.com/en-us/power-bi/visuals/desktop-shape-map)
(wells, Map settings, custom TopoJSON and GeoJSON maps, map keys, projections, colours, the
1,500 data point limit) and [Filled maps (choropleths)](https://learn.microsoft.com/en-us/power-bi/visuals/power-bi-visualization-filled-maps-choropleths); Natural Earth (public domain, [naturalearthdata.com](https://www.naturalearthdata.com/)) for the bundled outlines and the open basemap; the public report theme JSON schema vendored in `crates/visuals/schemas`
(the four types' formatting objects); the public PBIR `report.json` schemas vendored in
`crates/pbir/schemas` (the `ShapeMap` resource item type); the data roles of
[visual-roles-bb.md](visual-roles-bb.md) (black-box tests against Desktop); a black-box check of a
BIcraft-made PBIX in Power BI Desktop 2.159.1231.0 (Store) on 2026-11-23, [below](#checked-in-desktop).
The custom map reference inside the visual is BIcraft's reading of the schemas; Desktop opens it,
draws it and saves it back unchanged.

## Visual types and wells

| Visual (Desktop) | `visualType` | Wells (query roles) |
|---|---|---|
| Map (Bing) | `map` | Location `Category`, Legend `Series`, Latitude `Y`, Longitude `X`, Bubble size `Size`, Tooltips |
| Filled map | `filledMap` | Location `Category`, Legend `Series`, Latitude `Y`, Longitude `X`, Tooltips |
| Shape map | `shapeMap` | Location `Category`, Legend `Series`, Color saturation `Value`, Tooltips |
| Azure Maps | `azureMap` | Location `Category`, Latitude `Y`, Longitude `X`, Legend `Series`, Size, Tooltips, `PathID`, `PointOrder` |

`visual.add` / `visual.bind` take these roles (`crates/visuals/src/roles_bb.rs`); the Build pane's
type picker inserts them. The Format pane's cards come from the theme schema's objects:
`bubbles`, `categoryLabels`, `dataPoint`, `heatMap`, `legend`, `mapControls`, `mapStyles` (map);
`dataPoint`, `defaultColors`, `legend`, `shape`, `zoom` (shape map, `shape` titled Map settings as
on Learn); `visual.format` writes any of them.

## Custom shape maps

Learn: Format › Map settings › Map type › Custom map › *Add a map type* loads a `.topojson` or
`.geojson` file; *Type* › URL reads a map from a link instead (`shape.datasourceType` `url`,
`shape.mapUrl`, theme schema). Region keys are a map's ids and property values (Learn's key
tables list ID, ISO, name and postal columns side by side).

`shape_map.set_map {page, visual, path | data, name?, remove?}` writes:

- the file as `StaticResources/RegisteredResources/<name><16 digits>.json` (or `.topojson`), an
  item `{name, path, type: "ShapeMap"}` of the `RegisteredResources` package of `report.json`
  (`ShapeMap` is an item type of the public PBIR schema, every version);
- in the visual, `objects.shape[0].properties`:
  `datasourceType: 'file_upload'` (the theme schema's value besides `url`) and
  `map: {geoJson: {type: 'custom', name: '<file name>', content: ResourcePackageItem}}`, the
  `ResourcePackageItem` as image visuals name their pictures. This shape is BIcraft's reading;
  Desktop 2.159.1231.0 reads it and saves it back unchanged.

A replaced or removed map drops its item and file when nothing else names it.

**Legacy layout.** The legacy `Report/Layout` stores resource item types as numbers; only 100
(Image), 201 (CustomTheme) and 202 (BaseTheme) are observed ([legacy-layout-bb.md](legacy-layout-bb.md)).
Saving a custom shape map to a legacy-layout PBIX is refused with an error naming the item type,
never written with a guessed code; PBIP and a PBIX with PBIR parts (what `report.new` writes) keep it.

### Reading the map file

Untrusted input: at most 16 MB, 10,000 shapes, 2 million decoded points, arc indices checked,
geometry collections at most 8 deep.

- **TopoJSON** (`type: Topology`): `arcs` delta-decoded and scaled when `transform` is present;
  a negative arc index `~i` is arc `i` reversed; every object's `Polygon` and `MultiPolygon`
  geometries become shapes (points and lines have no area and are skipped).
- **GeoJSON**: a `FeatureCollection`, a `Feature` or a polygon geometry; `GeometryCollection`
  parts join one shape.
- A shape's keys: its `id`, then its property values (text and numbers), at most 16.

The snapshot (`shape_map` of the visual) carries `{source: custom|url|builtin, name, projection,
auto_zoom (Zoom › Auto zoom), default_color, border_color, border_width, show_blank, shapes: [{keys, rings: [[x, y, …]]}],
simplified, error}`; rings are thinned evenly to 40,000 points in all.

### BIcraft's built-in map: World countries (Natural Earth)

Desktop's built-in shape maps are Microsoft's map data and are not bundled. Instead,
`shape_map.set_map {builtin: "world_countries"}` (Format › Map settings › Built-in map › World
countries (Natural Earth)) **writes Natural Earth's countries into the report as an ordinary
custom map**: a TopoJSON file `World countries (Natural Earth).topojson` stored as a `ShapeMap`
item and named by `shape.map` exactly as above, so Desktop sees a custom map like any other
(Learn: custom shape maps are TopoJSON); there is no BIcraft-only reference in the file. The
topology (under 400 KB, test-checked) has one object `countries`, 176 countries (Antarctica left out: it would
fill the bottom of a Mercator map), each a Polygon or MultiPolygon with `id` = ISO 3166-1
alpha-3 (else the name) and properties `name`, `iso_a2`, `iso_a3`, `name_long`, `admin`,
`formal_en`, `name_fr` (those Natural Earth has), coordinates quantized to 0.01° through
`transform`. Locations match any of these keys. Desktop 2.159.1231.0 opens and draws it ([below](#checked-in-desktop)).

### Bundled country outlines

`crates/render/geo/ne_110m_admin_0_countries.bin` (41 KB) holds Natural Earth's 1:110m Admin 0
countries (public domain; [nvkelso/natural-earth-vector](https://github.com/nvkelso/natural-earth-vector)
`geojson/ne_110m_admin_0_countries.geojson` at `ca96624a56bd078437bca8184e78163e5039ad19`,
SHA-256 in `crates/render/geo/SOURCE.txt`), encoded by `cargo xtask geo-bundle SRC`
(xtask/src/geo_bundle.rs, which documents the format): 177 countries, 287 polygons, 10,306
points quantized to 0.01°, the ISO codes (`ISO_A2_EH` / `ISO_A3_EH`, which fill the `-99` that
`ISO_A2` holds for France and Norway), the names `NAME`, `NAME_LONG`, `ADMIN`, `FORMAL_EN`,
`NAME_FR` and the label point `LABEL_X` / `LABEL_Y`. `crates/render/src/geo.rs` decodes it
(bounded reads, a damaged asset gives no countries) and matches a location without case,
accents or repeated spaces.

### Regions and states (2026-12-23)

`crates/render/geo/ne_10m_regions.bin` (about 1.2 MB, 0.8 MB in gzip; provenance and SHA-256 in
`crates/render/geo/SOURCE-regions.txt`) holds Natural Earth's 1:10m admin-1 areas (public domain),
cut at the large lakes, made by `cargo xtask geo-bundle --regions DIR` from the shapefiles, each
SHA-256 checked (format in xtask/src/geo_regions.rs, read by `crates/render/src/regions.rs`):

- **Regions**: ISO 3166-2 code (left out when several areas share it and none is far larger), the
  local name, those in English, French, German, Spanish, Japanese, Portuguese and Chinese,
  abbreviations (`TX`, `Tex.`), label point, outline. 4,583 areas of Natural Earth, and 56 regions
  that group them where people name those: the regions of France and Italy, the autonomous
  communities of Spain, Flanders and Wallonia, the four countries of the United Kingdom. The groups' codes
  and names are our own table.
- **Borders** are kept once and shared by the regions on both sides, so simplifying them (by at
  most 0.014°) leaves no gap between neighbours; islands under 0.0012 square degree are left out.
- **Countries**: the 258 of the 1:10m Admin 0 table with their names in the same languages, so
  that small ones (Singapore, Malta) are placed and filled too.

### Towns and continents (2026-12-23)

`crates/render/geo/ne_10m_places.bin` (236,014 bytes, 156,331 in gzip; provenance and SHA-256 in
`crates/render/geo/SOURCE-places.txt`) holds Natural Earth's 1:10m populated places (public domain),
7,342 of them (71 in France), made by `cargo xtask geo-bundle --places DIR` from the GeoJSON files, each
SHA-256 checked (format in xtask/src/geo_places.rs, read by `crates/render/src/towns.rs`). They took the
place of the 1,251 of the 1:50m list, all of them among these, which left `ne_50m_basemap.bin`.

- **Towns**: name, state, country, position to 0.01°, `SCALERANK`, national capital, population in
  thousands; other names in ASCII, English, French, German, Spanish and Portuguese (`Londres`,
  `Mailand`), and in Japanese and Chinese for the 1,130 larger ones (`SCALERANK` 4 or less), found with
  or without the word for city (`京都市`). A translation that is another place's own name, or the name
  of the town's country (Mexico City in French), is left out.
- **Continents**: the one Natural Earth gives each country (Russia in Europe, Turkey in Asia); the nine
  islands it puts in open ocean follow the United Nations' M49 standard. The names, the place of a
  continent's bubble and what a map of it shows are our own table (`crates/render/src/continents.rs`).
  The parts of a European country overseas are of the continent they are on: French Guiana is filled
  with South America.

### Smaller towns and postal codes

`crates/render/geo/geonames.bin` (1,772,773 bytes, 960 KB in gzip; provenance, SHA-256 and changes in
`crates/render/geo/SOURCE-geonames.txt`) holds data of [GeoNames](https://www.geonames.org/), under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), made by `cargo xtask geo-bundle --geonames DIR` from files
each SHA-256 checked (format in xtask/src/geo_names.rs, read by `crates/render/src/geonames.rs`):

- **55,023 towns** of more than 5,000 people, 2,000 of them in France, where Natural Earth has none of that name
  nearby: name, name in plain letters, state, country, position to 0.01°, population. They come after Natural
  Earth's 7,342.
- **152,959 postal codes** of 23 countries and five French lands overseas, each at the middle of its places: Austria,
  Australia, Belgium, Canada, Czechia, Denmark, Finland, France, Germany, Ireland, Italy, Japan, Luxembourg, the
  Netherlands, New Zealand, Norway, Poland, Portugal, Spain, Sweden, Switzerland, the United Kingdom and the United States.
  Canada, Ireland, Japan, the Netherlands, Portugal and the United Kingdom are known by the start of a code
  (`SW1A`, `K1A`, `1012`). The codes of large companies (CEDEX) are left out.

The licence asks for GeoNames' name: the map says "Made with Natural Earth, GeoNames" when a place or a name on it is theirs,
and the packaged BIcraft Map carries it in its description and its source.

The browser app asks its server for these files and for the 1:50m layers when a map first needs
them ([interface.md](../dev/browser-app.md#parts-loaded-when-asked-for)); until then the map says that it is loading.

### The open basemap's detailed layers (2026-11-24)

By the maintainers' decision of 2026-11-24, BIcraft draws maps on a free, open basemap instead
of depending on Bing. `crates/render/geo/ne_50m_basemap.bin` (286,024 bytes; provenance and
SHA-256 in `crates/render/geo/SOURCE-50m.txt`) holds three Natural Earth 1:50m layers of the same
commit, each source SHA-256 checked, encoded by `cargo xtask geo-bundle --basemap DIR` (format
documented in xtask/src/geo_bundle.rs), coordinates quantized to 0.01°:

| Layer | Source (`geojson/`) | Kept | Count |
|---|---|---|---|
| Countries | `ne_50m_admin_0_countries.geojson` | `ISO_A3_EH` / `ISO_A3` / `ADM0_A3`, `ADMIN`, polygons | 242 |
| Lakes | `ne_50m_lakes.geojson` | polygons | 411 |
| Admin-1 boundaries | `ne_50m_admin_1_states_provinces_lines.geojson` (Australia, Brazil, Canada, China, India, Indonesia, Russia, South Africa, United States) | lines | 591 |

132,318 points in all. The binary and the browser app's wasm grow by about the file's size
(estimated: `include_bytes!`; the 1:110m file stays, 41 KB). `crates/render/src/geo.rs` decodes
it once (bounded reads; a damaged asset gives empty layers, test-checked), maps each 1:50m
country to its 1:110m country (ISO alpha-3, else name) so a filled country is filled at both
scales. City names come from the [towns](#towns-and-continents-2026-12-23).

**Online tiles: not done.** An opt-in tile server (an OpenStreetMap-style URL template) was
considered and left out: the renderer is synchronous and below the layers that may use the
network (AGENTS.md §4), the browser app cannot fetch tiles synchronously, PDF export would
embed rasters of a third-party server, and OpenStreetMap's tile usage policy (attribution,
an identifying User-Agent, caching, no bulk or offline download, heavy use not allowed on its
servers) would need a cache and a per-server opt-in setting to be honoured. The vector basemap
covers the need offline, in every output, without keys or network.

## Drawing offline (`crates/render/src/maps.rs`)

No tiles; the base map is the bundled Natural Earth vector data. Drawing only: nothing in this
section writes to the file.

- **Map, filled map, Azure Maps**: a Web Mercator base map (the sea a tint of the first data
  colour over the theme's band colour, land near the background, borders between, parallels and
  meridians on the sea; all from the theme's text and background, light and dark), marked
  "Made with Natural Earth" (*Réalisé avec Natural Earth* in French), the credit Natural Earth
  suggests (its data is public domain; no attribution is required), with GeoNames beside it where it gives a place.
  - **Level of detail**, by the longitudes the view spans: 90° or more, the 1:110m countries;
    under 90°, the 1:50m countries and lakes (lakes in the sea colour); under 70°, also the
    admin-1 boundaries (dashed, between land and border colours) and city names: a dot (larger
    for national capitals) and the name on a veil of the land colour, the larger places first
    (`scalerank`, then population), about one per 16,000 square pixels, never over another name
    or a data bubble. Under 8°, the smaller towns too.
  - With Latitude and Longitude: bubbles, the view 15 % around the points (at least 6° across),
    sized by the square root of Size, coloured by Legend (legend at the top).
  - With Location only, each location is placed as [below](#which-place-a-name-means): its bubble
    goes to the label point of the country or region, to the city, or to the middle of the continent. The view is 5 % around the
    main land of the countries and regions named (mainland France without French Guiana), 15 %
    around cities alone and at least 6° across.
  - **Filled map**: the countries and regions its locations name are filled with their Legend
    colour (else the first data colour), each a polygon hit; the other regions of the same country
    and level are outlined. A continent fills its countries, as one area. Locations that are cities are bubbles.
  - **Places not found**: the bottom left of the map counts the locations that are on no place and
    those to check; its tooltip and the render note name them (10 of each, then how many more) and
    say why.
- **No location placed**: a placeholder says that only countries, regions, towns and postal codes are
  placed offline, with the same count (status `placeholder`). With no rows at all, the world's outlines.
- **Shape map**: the custom map's areas in its projection (`shape.projectionEnum`: Mercator by
  default, equirectangular, orthographic around the map's centre, Albers USA with Alaska at a third of its
  size and Hawaii in insets under the south-west, their place our own choice); a map whose coordinates are not longitudes and latitudes (floor plans) is drawn as it
  is. Locations match a shape's keys without case. Colours: Legend → the theme's data colours and
  a legend; otherwise every matched area takes the first data colour: a Color saturation field
  alone does not shade the areas, as Desktop draws it (below; the shading set in Colors › Color
  saturation is not written or drawn). Unmatched areas take
  `defaultColors.defaultColor` (else a light grey) or are hidden when `defaultShow` is false;
  borders take `borderColor` / `borderThickness` (else 1 px of the background).
  Zoom › Auto zoom (`zoom.autoZoom`, theme schema: "zoom in on shapes with available data") fits
  the matched areas; off or unset, the whole map (as Desktop draws a map without the property). Without a
  custom map (Desktop's built-in maps are Microsoft's data) and for maps from a URL: placeholders;
  the built-in placeholder points to World countries (Natural Earth). The locations on no area are
  counted at the bottom left, as on the other maps.

Each bubble and matched area is a hit: a click sends `view.interact select` with its location
(and legend) values, which cross-filters the page as other visuals do; the tooltip lists the
row's fields. Unmatched areas show their first key.

### Heat map and clusters

`crates/render/src/map_layers.rs`; the settings are those of the public theme schema, the drawing is BIcraft's own.

| Setting | What is drawn |
|---|---|
| `heatMap` of a map (`show`, `color0`, `color50`, `color100`, `filterRadius`, `unit`, `transparency`) | a heat map in place of the bubbles: each point counts for one and fades out over the radius (20 px without one; metres are turned into pixels at the map's latitude). The bubbles still answer the pointer |
| `heatMapLayer` of an Azure map (`heatMapColorLow`, `…Center`, `…High`, `heatMapRadius`, `heatMapRadiusUnit`, `heatMapUseSize`, `mapTransparency`) | the same under the bubbles, which `bubbleLayer.show` turns off; with `heatMapUseSize` a point weighs as much as its size |
| `bubbleLayer.clusteringEnabled` of an Azure map (`clusteredBubbleFillColor`, `…FontColor`, `…FontSize`, `…Radius`, `…Transparency`) | the bubbles within 50 px of one another are one with their number; one alone keeps its bubble |

The intensity, the range of the zoom levels and the place among the layers are kept in the file and not drawn.

### Many places

A map gives up to 5,000 rows to be drawn. Past 3,500 bubbles, as many as Power BI shows, they are a sample of every place found, spread over the map ([many-points.md](../dev/many-points.md)); a filled map has one row for each
country or region it fills. The places not found are counted from every row. Past 100,000 rows, as many evenly taken are looked up.

## Which place a name means

BIcraft's own rules (`crates/render/src/places.rs`), without any online service. Names and codes
are matched without case, Latin accents or repeated spaces.

1. **The data category** of the column (TMSL `dataCategory`) says what its texts are: `Country`
   only countries; `StateOrProvince` and `County` only regions; `City` only cities; `PostalCode` only
   postal codes; `Address` nothing that can be placed offline; `Continent` only continents, by name or two-letter
   code (`EU`; elsewhere `NA` is Namibia).
   Columns of category `Latitude` and `Longitude` place the points when the wells of those names
   are empty.
2. **What stands beside the name** must hold it: the upper levels of a hierarchy shown together (the
   lowest one is the location; a continent among them only tells namesakes apart, as people do not all
   put Russia on the same one, and a town elsewhere is marked to check), the members drilled into, a legend that is a country or a state
   (by its category, or because every value is a country), and the parts after a comma (`Portland,
   Oregon`, `Paris, TX, USA`). A code of the country alone is read too (`75` in France).
   A text beside it that is no known place is not taken into account, and the location is marked to check.
3. **The rest of the column**, without a category: the kind (country, city, region) that explains
   the most names; for regions, the names of one country count together, so `Georgia` is the state
   among `Texas` and `Ohio`. Alone it is the country, marked to check.
4. **Namesakes**: the country where most of the column's names are. A town with less than a twentieth of
   the people of its largest namesake does not count there, nor makes a doubt: London, Athens and Rome
   are not three towns of the United States, and `London` alone is not to check for the one of Kentucky.
   With four towns of Ontario it is Ontario's. If none leads, a city is the most populous one and marked to check
   when another is of its size, and a region is not placed (`Punjab` alone). In one country, the
   level most names are of (Madrid the province among provinces), else the wider one.

5. **Small towns** (GeoNames') give way: one does not make a column of departments or countries one of towns (Mayenne,
   Vienne), nor count for its country beside a larger namesake. GeoNames has a town for nearly every word, so one that is
   not of the column's kind, or not of the country most of its names are in, is marked to check (`Hillside` beside Lyon and Nice).
6. **Postal codes** are read without spaces, hyphens or case, with their country before (`F-75001`) or after
   (`75001, France`), or their town after (`75001 Paris`). A code several countries have is of the one most codes of the
   column are in, or of the country beside it; alone it is marked to check. Without a category a text with a figure is
   read as a code only if it is no name; with one, a French `1000` that lost its zero is `01000`. A state beside a code only says its country.

A name found nowhere is counted as not found: `Paris` beside `Oregon` is not put in France.

## Map keys

`shape_map.set_map` answers what the map can be matched by, and what matches:

- `properties`: `id` and the properties of the areas that hold text or numbers, with how many
  areas have each, how many values it takes and three of them (40 properties at most);
- `matching`: the visual's distinct locations, how many match an area, those that do not and those that
  several areas have (20 of each), the areas and how many have data; null without data.

`shape_map.properties` gives the same `properties` before the map is added, and writes nothing: each with
`matched`, how many of the visual's locations are one of its values (without a map in its parameters,
those of the map the visual has). The app's Add a map type form lists them under Property to match as
soon as it names a map, the best first; a click on one takes it.

`key` chooses one: the file is stored with it as the `id` and only property of each area, so no
other property matches by accident. That is an ordinary TopoJSON or GeoJSON file, with no BIcraft
setting in it. A map stored without `key` keeps every property, as before.

`builtin: "country_regions"` with `country` (a name or ISO code) writes the regions of one country
as a custom TopoJSON map (`id` the ISO 3166-2 code, else the name; `name`, `iso_3166_2`, `name_en`,
`name_fr`, `postal`), borders shared, enclaves as holes (Berlin in Brandenburg). `level` 1 is the regions that group others,
the default where there are some; 2 the others (French departments). Not opened in Desktop.

## Checked in Desktop

Power BI Desktop 2.159.1231.0 (Store edition), 2026-11-23, French UI. A PBIX made with the CLI
over a synthetic table of six countries (name, a city code, latitude, longitude, a value): a shape
map with `shape_map.set_map {builtin: "world_countries"}`, Location = country and Color
saturation = Sum of the value; a filled map with Location = country; a map with Location, Latitude,
Longitude (averages) and Size. Desktop opened the file, the pages were shown and captured
(screenshots kept outside the repository), Save was clicked and the PBIX read back.

- **Shape map: accepted and drawn.** Desktop draws the World countries (Natural Earth) TopoJSON as
  written: the 176 countries in Mercator, the six matched countries filled, the others grey
  (`#C8C8C8`, white borders), the whole world shown. Its Format pane, Map settings: Type "file
  upload" (*Chargement de fichiers*), the map named "World countries (Natural Earth).topojson",
  Projection Mercator; Legend off. So `datasourceType` `file_upload` and `map.geoJson` {`type`
  `custom`, `name`, `content` as a `ResourcePackageItem`} are read as BIcraft writes them.
- **Saved back unchanged.** Desktop's save keeps the `shape` object as BIcraft wrote it and the
  `ShapeMap` item and TopoJSON file byte for byte; it adds an empty `dataPoint` object and one
  visual-level filter per field.
- **Color saturation alone does not shade.** All six matched countries take one colour
  (`#01B8AA`, the first data colour of the report's default theme) though their values run from
  10 to 50; the Format pane's Colors › Color saturation card shows a minimum and maximum colour
  (`#FD625E` to `#01B8AA`, both Automatic) that the drawing does not use. BIcraft now draws the
  same (it drew a gradient before).
- **Map and filled map: not drawn here.** Both show Desktop's message that map and filled map
  visuals are turned off (File › Options and settings › Options › Global › Security). The option
  was left unchanged (it lets Desktop send locations to Bing), so bubbles and filled countries
  were not compared.

## Unknowns

- Whether Desktop reads the maps of a country's regions and the keyed maps as it does World
  countries, and where its own Albers USA puts Alaska and Hawaii.
- What Desktop writes when Colors › Color saturation is set, and how it then shades; the legacy
  item type code of `ShapeMap`; Auto zoom's effect in Desktop (unset, the whole map is shown).
- Map and filled map drawing in Desktop (switched off in the security options of the Desktop
  used).
- Which TopoJSON object Desktop reads when a topology has several (BIcraft reads them all).
