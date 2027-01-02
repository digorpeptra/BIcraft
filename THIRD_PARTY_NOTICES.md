# Third-party notices

BIcraft is licensed under MIT OR Apache-2.0. It includes material from the third parties
listed below, under their own licenses. The licence texts of the material embedded in the
binary are also under [`licenses/`](licenses/); release archives and the container image ship
that folder, and `bicraft-cli licenses` prints this file and those texts. Every asset is listed in
[ATTRIBUTION.md](ATTRIBUTION.md).

## Microsoft XPress9 (Extensible Storage Engine)

| | |
|---|---|
| Component | XPress9 compression codec |
| Upstream | <https://github.com/microsoft/Extensible-Storage-Engine>, directory `dev/ese/src/_xpress9` |
| Commit | `7030fe7407615160e54d152e4ef704eede2fdd7e` |
| License | MIT. Copyright (c) Microsoft Corporation. |
| Used in | `crates/xpress9` (`bicraft-xpress9`) |

**What was ported.** The crate is a translation of the C sources into safe Rust:

- the decoder: `Xpress9DecLz77.c`, `Xpress9Lz77Dec.i`, `Xpress9DecHuffman.c`
- the encoder: `Xpress9EncLz77.c`, `Xpress9Lz77EncPass1.i`, `Xpress9Lz77EncPass2.i`,
  `Xpress9Lz77EncInsert.i`, `Xpress9Lookup.i`, `xpress9lookup.i2`, `xpress9lookup.i3`,
  `Xpress9EncHuffman.c`, and the hashing scheme of the SSE2 insertion path
- shared code: `Xpress9Misc.c` (header CRC, bit reversal), the constants and bit-I/O macros of
  `Xpress9Internal.h`, and the data table of `Xpress9ZobristTable.h`

Each ported Rust file starts with a header naming its upstream file and commit. The full license
text is in [`crates/xpress9/LICENSE-MIT-microsoft-xpress9`](crates/xpress9/LICENSE-MIT-microsoft-xpress9)
and reproduced here:

```text
MIT License

Copyright (c) Microsoft Corporation.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE
```

The C sources themselves are not part of this repository. They were used only on a development
machine, compiled with gcc, as a test oracle (see `crates/xpress9/README.md`).

## pbixray Kaitai format descriptions (CC0)

| | |
|---|---|
| Component | `docs/abf_xpress9.ksy` (DataModel XPress9 framing) |
| Upstream | <https://github.com/Hugoberry/pbixray/blob/main/docs/abf_xpress9.ksy> |
| License | CC0-1.0 (public domain dedication) |
| Used in | `crates/xpress9/src/datamodel.rs` |

No text or code was copied. The `DataModel` framing (banner, chunk envelopes, multithreaded
thread-distribution header) was implemented from this description, which is cited in the module.

## Microsoft PBIR JSON schemas (MIT)

| | |
|---|---|
| Component | Power BI enhanced report format (PBIR) JSON schemas: `report`, `page`, `visualContainer`, `bookmark`, `filterConfiguration`, `reportExtension`, … |
| Upstream | <https://github.com/microsoft/json-schemas>, folder `fabric/item/report/definition` |
| Commit | `49f4a76cb7a75fee2669b7cc6ba12ca4332050f7` |
| License | MIT. Copyright (c) Microsoft Corporation. |
| Used in | `crates/pbir` (`bicraft-pbir`): validation of PBIR documents against the exact `$schema` they declare |

The files are vendored unmodified under `crates/pbir/schemas/`, next to the upstream license
(`crates/pbir/schemas/LICENSE`) and a `SOURCE.txt`; see `docs/formats/pbir.md`.

## Microsoft semantic model editor settings JSON schema (MIT)

| | |
|---|---|
| Component | `editorSettings` 1.0.0 (the JSON schema of a PBIP's `.pbi/editorSettings.json`) |
| Upstream | <https://github.com/microsoft/json-schemas>, folder `fabric/item/semanticModel/editorSettings` |
| Commit | `6aca7817a78ea45c90b78f70b59e13ae495274c9` |
| License | MIT. Copyright (c) Microsoft Corporation. |
| Used in | `crates/pbip/src/editor_settings.rs`: its tests check the property names BIcraft writes (tests only; not embedded in the binary) |

The file is vendored unmodified under `crates/pbip/schemas/`, next to the upstream license
(`crates/pbip/schemas/LICENSE`) and a `SOURCE.txt`; see `docs/formats/pbip.md`.

Beside it, from the same repository at commit `9466033818aa238128c918ea1082d5421a2d92d8` and under the same license, unmodified:
`fabric/pbip/pbipProperties`, `fabric/item/report/definitionProperties`, `fabric/item/semanticModel/definitionProperties` and
`fabric/gitIntegration/platformProperties`. Used by the tests of `crates/engine/tests/report/schemas_tests.rs` only, which check the project
files BIcraft writes against them; not embedded in the binary.

## Microsoft powerbi-visuals-api capabilities schema (MIT)

| | |
|---|---|
| Component | `schema.capabilities.json` (the JSON schema of a custom visual's `capabilities.json`) |
| Upstream | npm package `powerbi-visuals-api` 5.3.0 (<https://github.com/microsoft/powerbi-visuals-api>) |
| License | MIT. Copyright (c) Microsoft Corporation. |
| Used in | `crates/engine/tests/report/visual_runtime_tests.rs`: validation of BIcraft's visuals' capabilities (tests only; not embedded in the binary) |

The file is vendored unmodified under `crates/engine/tests/report/powerbi-visuals-api/`, next to
the upstream license (`LICENSE`) and a `SOURCE.txt`; see `docs/dev/community-visuals.md` "Runtime".

## Microsoft Power BI report theme JSON schema (MIT)

| | |
|---|---|
| Component | `reportThemeSchema-2.159.json` (Power BI report theme JSON schema) |
| Upstream | <https://github.com/microsoft/powerbi-desktop-samples>, folder `Report Theme JSON Schema` |
| Commit | `34f78db38030195329a5ce05323251f778772fe1` |
| License | MIT. Copyright (c) Microsoft Corporation. |
| Used in | `crates/visuals` (`bicraft-visuals`): the catalog of visual formatting options; `crates/engine/src/theme_edit.rs`: validation of report themes (`theme.*` commands) |

The file is vendored unmodified under `crates/visuals/schemas/`, next to the upstream license
(`crates/visuals/schemas/LICENSE`) and a `SOURCE.txt`. It is embedded in the binary and parsed at
run time; see `docs/formats/visual-options.md`.

## Selawik font (SIL Open Font License 1.1)

| | |
|---|---|
| Component | Selawik Regular, Semibold, Bold and Light (`selawk.ttf`, `selawksb.ttf`, `selawkb.ttf`, `selawkl.ttf`) |
| Upstream | <https://github.com/microsoft/Selawik>, release 1.01 (`Selawik_Release.zip`) |
| License | SIL Open Font License 1.1. Copyright 2015, Microsoft Corporation, with Reserved Font Name Selawik. |
| Used in | `crates/render` (`bicraft-render`): the fallback font of `report.render` when Segoe UI is not installed (Linux, macOS); `crates/ui`: the UI font of the desktop and browser app and the font of the report pages they draw |

Selawik is an open-source font metric-compatible with Segoe UI, Power BI's default font. The four
files are vendored unmodified under `crates/render/fonts/` next to the full license text
(`crates/render/fonts/OFL-Selawik.txt`) and embedded in the binary. The fonts are not sold by
themselves; the Reserved Font Name is kept (the files are not modified).

PDF files written by `report.export_pdf` embed subsets of the bundled faces (Selawik and the
Noto fallback faces below) holding the glyphs the document uses, with each font's `name`
table (its copyright and licence notices) kept. The SIL OFL allows embedding fonts in
documents; the OFL FAQ treats a document embedding a font subset as a document, not a Modified Version
of the Font Software, so the subsets keep their font names. System fonts are embedded only when their `OS/2` `fsType`
allows it ([docs/dev/render.md](docs/dev/render.md#pdf-and-printing), "PDF").

## Carlito (SIL Open Font License 1.1)

| | |
|---|---|
| Component | Glyph subsets of Carlito Regular, Bold, Italic and Bold Italic, renamed "BIcraft Metric Sans" (`crates/render/fonts/carlito/*-subset.ttf`) |
| Upstream | <https://github.com/google/fonts>, `ofl/carlito/` at commit `07ace6abab87a122865e5cb82c7540b39551edb2` (Version 1.104); upstream project <https://github.com/googlefonts/carlito> |
| License | SIL Open Font License 1.1. Copyright 2013 The Carlito Project Authors, with Reserved Font Name "Carlito". |
| Used in | `crates/render` (`bicraft-render`): the stand-in for Calibri (the same advance widths) in `report.render`, `report.export_pdf` and the report pages of the app, when no Calibri face is installed |

Each subset keeps the Latin, Vietnamese, Greek and Cyrillic characters listed in
`crates/render/fonts/carlito/SOURCE.txt` (with the source URLs and SHA-256 of the upstream files
and of the subsets) and the font's kerning between them, and drops the others; they were made by
`cargo xtask font-subset carlito`. They are Modified Versions under the OFL, so
they do not use the Reserved Font Name: their `name` table calls them "BIcraft Metric Sans" and
keeps the font's copyright, version, designer and licence strings. They ship with the full
licence text (`crates/render/fonts/carlito/OFL-Carlito.txt`, the upstream `OFL.txt`
unmodified; `licenses/carlito/`) and are not sold by themselves.

## Arimo, Tinos, Cousine, Caladea, Gelasio and Noto Sans Thai (SIL Open Font License 1.1)

| | |
|---|---|
| Component | Glyph subsets of Arimo, Tinos, Cousine, Caladea and Gelasio in regular, bold, italic and bold italic (`crates/render/fonts/office/*-subset.ttf`), and Noto Sans Thai Regular and Bold, unmodified (`crates/render/fonts/thai/`) |
| Upstream | <https://github.com/google/fonts>, `ofl/arimo`, `ofl/tinos`, `ofl/cousine`, `ofl/caladea`, `ofl/gelasio` and `ofl/notosansthai`, as static files in the npm packages `@expo-google-fonts/*` (their releases and SHA-256 are in each folder's `SOURCE.txt`) |
| License | SIL Open Font License 1.1, no Reserved Font Name. Copyright 2020 and 2026 The Arimo Project Authors; 2026 The Tinos Project Authors; 2026 The Cousine Project Authors; 2012 The Caladea Project Authors; 2022 The Gelasio Project Authors; 2022 The Noto Project Authors. |
| Used in | `crates/render` (`bicraft-render`): text set in Arial, Times New Roman, Courier New, Cambria or Georgia where that font is not installed (the same advance widths), and Thai text |

The subsets were made by `cargo xtask font-subset office`. They are Modified Versions under the OFL: each keeps
the font's copyright and licence in its `name` table, ships with the full licence text
(`licenses/arimo/`, `licenses/tinos/`, `licenses/cousine/`, `licenses/caladea/`, `licenses/gelasio/`,
`licenses/noto-sans-thai/`) and is not sold by itself.

## Noto Color Emoji (SIL Open Font License 1.1)

| | |
|---|---|
| Component | Noto Color Emoji Regular, every glyph, without its `SVG ` table and its tables of vertical text, packed with zlib (`crates/render/fonts/emoji/NotoColorEmoji-Regular.ttf.zz`) |
| Upstream | <https://github.com/googlefonts/noto-emoji>, as a static file in the npm package `@expo-google-fonts/noto-color-emoji` (its release and SHA-256 are in the folder's `SOURCE.txt`) |
| License | SIL Open Font License 1.1, no Reserved Font Name. Copyright 2021 Google Inc. |
| Used in | `crates/render` (`bicraft-render`): the emoji of a report's texts |

Made by `cargo xtask font-subset emoji`. It is a Modified Version under the OFL: it keeps the font's copyright and
licence in its `name` table, ships with the full licence text (`licenses/noto-color-emoji/`) and is not sold by
itself.

## Noto Sans Symbols 2 (SIL Open Font License 1.1)

| | |
|---|---|
| Component | A glyph subset of Noto Sans Symbols 2 Regular (`crates/ui/fonts/NotoSansSymbols2-subset.ttf`) |
| Upstream | <https://github.com/notofonts/symbols>, release `NotoSansSymbols2-v2.008` (`NotoSansSymbols2-v2.008.zip`, file `NotoSansSymbols2/unhinted/ttf/NotoSansSymbols2-Regular.ttf`) |
| License | SIL Open Font License 1.1. Copyright 2022 The Noto Project Authors. No Reserved Font Name. |
| Used in | `crates/ui` (`bicraft-ui`): the symbols of the app's UI (`✓`, `✕`, `✖`, `⚠`, `●`, `▶`…), in the desktop app and in the browser app that `bicraft-cli` serves |

The subset keeps the outlines of the characters listed in `crates/ui/fonts/SOURCE.txt` (with the
SHA-256 of the release archive, of the source font and of the subset) and drops the others; it
was made by `cargo xtask font-subset`. It is a Modified Version under the OFL: it keeps the
font's copyright and licence in its `name` table, ships with the full licence text
(`crates/ui/fonts/OFL-NotoSansSymbols2.txt`, `licenses/noto-sans-symbols2/`) and is not sold by
itself.

## Noto fallback faces of the renderer (SIL Open Font License 1.1)

| | |
|---|---|
| Component | Glyph subsets of Noto Sans Regular and Bold, Noto Sans Symbols 2, Noto Sans Math, Noto Sans Symbols and Noto Emoji (`crates/render/fonts/*-subset.ttf`) |
| Upstream | Noto Sans: <https://github.com/notofonts/latin-greek-cyrillic>, release `NotoSans-v2.015`; Noto Sans Symbols 2: <https://github.com/notofonts/symbols>, release `NotoSansSymbols2-v2.008`; Noto Sans Math: <https://github.com/notofonts/math>, release `NotoSansMath-v3.000`; Noto Sans Symbols: <https://github.com/notofonts/symbols>, release `NotoSansSymbols-v2.003`; Noto Emoji (monochrome): <https://github.com/google/fonts> `ofl/notoemoji/NotoEmoji[wght].ttf` at commit `8b0a1d0f5983c89bc2b93f1b5fb55f9e252744b5` |
| License | SIL Open Font License 1.1. Copyright 2022 The Noto Project Authors (Noto Emoji: Copyright 2013 Google LLC). No Reserved Font Name. |
| Used in | `crates/render` (`bicraft-render`): the fallback faces after Selawik for characters it lacks (Greek, Cyrillic, currency, superscripts, arrows, math, shapes, symbols, emoji) in `report.render` and the pages of the app; `crates/ui`: the same faces in the app's own text |

Each subset keeps the characters listed in `crates/render/fonts/SOURCE.txt` (with the release,
archive URL and SHA-256, the source file and its SHA-256, and the subset's SHA-256) and drops the
others; they were made by `cargo xtask font-subset bundle` (Noto Emoji's default instance, its
variation tables dropped). They are Modified Versions under the OFL: each keeps the font's
copyright and licence in its `name` table, ships with the full licence text
(`crates/render/fonts/OFL-*.txt`, the upstream `OFL.txt` files unmodified; `licenses/noto-sans/`,
`licenses/noto-sans-symbols2/`, `licenses/noto-sans-math/`, `licenses/noto-sans-symbols/`,
`licenses/noto-emoji/`) and is not sold by itself.

## DeckCraft UI code (MIT OR Apache-2.0)

| | |
|---|---|
| Component | The design tokens, widgets and icon drawing toolkit of BIcraft's UI (`crates/ui/src/theme.rs`, `widgets.rs`, `icons.rs`); the File view (Backstage: side menu, recent-file rows, place rows, task buttons) in `crates/ui/src/backstage.rs` |
| Upstream | <https://github.com/storytold/deckcraft>, `crates/ui-egui/src/` at `0ec0cc5e815caea982a7deec51bc437f3ba187ad`; `backstage.rs` and `backstage/files.rs` at `c252a681a0e219b8a12ca4568822411e90b01a39` |
| License | MIT OR Apache-2.0. Copyright (c) 2026 ArtCraft Team and the DeckCraft contributors. |
| Used in | `crates/ui`: the look of the desktop and browser app ([docs/dev/interface.md](docs/dev/interface.md#the-look)) |

DeckCraft is a sibling project under the same licences as BIcraft; its MIT licence text is in
[`crates/ui/LICENSE-MIT-deckcraft`](crates/ui/LICENSE-MIT-deckcraft) and under `licenses/deckcraft/`. Each ported file names its upstream file and commit in its
header; the code was adapted (BIcraft's accent colour, fonts and never-crash rules).

## DashCraft Power Query and Power Pivot code (MIT OR Apache-2.0, used under MIT)

| | |
|---|---|
| Component | Standard M library functions (lists, tables, numbers, binary, JSON, values and types, records, splitters) and the M formatter |
| Upstream | <https://github.com/Jxck-S/dashcraft>, `crates/pbi-m/src/stdlib/` (`list.rs`, `table.rs`, `table_ops.rs`, `table_rows.rs`, `number.rs`, `binary.rs`, `text.rs`, `value_fns.rs`, `record.rs`) and `crates/pbi-m/src/service/format.rs` |
| Commit | `0958fd82b04656ee1797101a2b4df8d114dfebd1` |
| License | MIT OR Apache-2.0, used here under MIT. Copyright (c) 2026 Jack Sweeney and the DashCraft contributors. |
| Used in | `crates/data` (`bicraft-data`): `src/m/lib/list_more.rs`, `table_more.rs`, `misc_more.rs` (ROADMAP M11.34), `src/m/format.rs` and its tests `src/m/tests_format.rs` (M11.35) |

**Power Pivot import (M11.33).** From the same commit, `crates/pbi-vertipaq/src/xpress8.rs` (the
Plain LZ77, "xpress8", [MS-XCA] decoder of Power Pivot backups) is ported into
`crates/xpress8/src/decode.rs` (`bicraft-xpress8`), and from
`crates/pbi-vertipaq/src/metadata/xml.rs` the `CREATE MEASURE` splitter, the XML name decoder and
the object ID parser into `crates/powerpivot/src/xml.rs` (`bicraft-powerpivot`), adapted to
BIcraft's never-crash rules and limits; the decoder was checked against [MS-XCA]. The encoder of
`crates/xpress8` and the rest of the Power Pivot reader are BIcraft's own, written from
[docs/formats/powerpivot.md](docs/formats/powerpivot.md). The same licence text is also in
[`crates/xpress8/LICENSE-MIT-dashcraft`](crates/xpress8/LICENSE-MIT-dashcraft).

**What was ported.** The logic of the library functions listed in
[docs/formats/data-sources.md](docs/formats/data-sources.md) *Library* › *Added in M11.34*,
rewritten over bicraft's own M values and checked against each function's Microsoft Learn page;
and the formatter's comment attachment, layout commands, emitter and Wadler-style renderer, driven
by a syntax tree that mirrors bicraft's own M grammar. DashCraft's recordings of Desktop (its
library listing and reference outputs) were not used. Each ported file names its upstream files
and commit in its header. The licence text is in
[`crates/data/LICENSE-MIT-dashcraft`](crates/data/LICENSE-MIT-dashcraft) (copied to
`licenses/dashcraft/`) and reproduced here:

```text
MIT License

Copyright (c) 2026 Jack Sweeney and the DashCraft contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## d3 chart layout algorithms (BSD-3-Clause)

| | |
|---|---|
| Component | The tick-step and nice-domain rule, the ordinal band layout and the squarified treemap layout of d3 version 3; the tick increment of d3-array |
| Upstream | <https://github.com/d3/d3> at tag `v3.5.17` (commit `9cc9a875e636a1dcf36cc1e07bdf77e1ad6e2c74`): `d3_scale_linearTickRange` (`src/scale/linear.js`), `rangeBands` (`src/scale/ordinal.js`), `squarify` and `position` of `d3.layout.treemap` (`src/layout/treemap.js`); <https://github.com/d3/d3-array> at tag `v1.2.4` (commit `fda02e084d50c880c695a3fe0e59cdf1a1ba5ea9`): `tickIncrement` (`src/ticks.js`) |
| License | BSD-3-Clause. Copyright (c) 2010-2016, Michael Bostock (d3); Copyright 2010-2016 Mike Bostock (d3-array). |
| Used in | `crates/render` (`bicraft-render`): `src/axes.rs` (`d3_step`, `d3_increment`, `Bands`) and `src/parts.rs` (`squarify`) |

Each ported function names its upstream function, file and commit in a comment; the code was
translated to safe Rust and adapted (guards against non-finite input, bounded loops). The licence texts are in
[`crates/render/LICENSE-BSD-d3`](crates/render/LICENSE-BSD-d3) and
[`crates/render/LICENSE-BSD-d3-array`](crates/render/LICENSE-BSD-d3-array) and under
`licenses/d3/`.

## powerbi-visuals-utils-typeutils (MIT, facts only)

| | |
|---|---|
| Component | The `PrimitiveType` enumeration of `src/valueType.ts` (numeric codes of value types) |
| Upstream | <https://github.com/microsoft/powerbi-visuals-utils-typeutils> |
| License | MIT. Copyright (c) Microsoft Corporation. |
| Used in | `crates/layout-bb/src/codes.rs`: the numeric `dataType` of report-level measures in the legacy layout. Only the codes are used; no code is copied. |

## node-hdb, SAP's SAP HANA client for Node.js (Apache-2.0, facts only)

| | |
|---|---|
| Component | The SCRAM sign-in of `lib/protocol/auth/SCRAMSHA256.js` and the field lists of `lib/protocol/data/Fields.js`, at commit `5a54d9086ddc7cf04bd744257a71a7289102fcf4`; the large objects of `lib/protocol/Reader.js`, `Lob.js`, `data/ReadLobRequest.js` and `data/ReadLobReply.js`, release 2.31.1 |
| Upstream | <https://github.com/SAP/node-hdb> |
| License | Apache-2.0. Copyright SAP SE. |
| Used in | `crates/hana/src/auth.rs`, `proto.rs`, `types.rs` and `conn.rs` (docs/formats/hana.md): the server's proof and its check, the byte order of the client proof's field count, the field length indicators, the descriptor of a large object and the request and answer that read it. Only these facts are used; no code is copied. |

## Jackcess, a Java library for Access databases (Apache-2.0, facts only)

| | |
|---|---|
| Component | The Jet 4 and ACE file layout of `impl/JetFormat.java`, `impl/PageChannel.java`, `impl/DefaultCodecProvider.java`, `impl/DatabaseImpl.java`, `impl/TableImpl.java`, `impl/UsageMap.java`, `impl/ColumnImpl.java`, `impl/LongValueColumnImpl.java`, `impl/NullMask.java` and `DataType.java`, at commit `be0a2139b087a227d14cafd4ea231306a5a3a862` |
| Upstream | <https://github.com/jahlborn/jackcess> |
| License | Apache-2.0. Copyright Health Market Science, Inc. and the Jackcess contributors. |
| Used in | `crates/access` (`bicraft-access`, docs/formats/access.md): page, row, usage-map, table-definition and catalog layouts, type codes, flags, and the header's 128-byte mask (`header.rs`). Only these facts and constants are used; no code is copied. |

## rdata, a Python reader and writer of R data files (MIT, facts only)

| | |
|---|---|
| Component | The file magics, item types, flag bits, encoding marks, item layouts, alternative representations and NA values of `rdata/parser/_parser.py`, `rdata/parser/_xdr.py`, `rdata/missing.py` and `rdata/conversion/_conversion.py`, at commit `0edddf4b692cf5c011976bd7b369ccea08aa5db5` |
| Upstream | <https://github.com/vnmabus/rdata> |
| License | MIT. Copyright (c) 2018 Rdata developers. |
| Used in | `crates/rdata` (`bicraft-rdata`, docs/formats/rdata.md): the serialization header, item types and layouts, string encodings, R's NA values, compact row names and sequences. Only these facts and constants are used; no code is copied. The fixtures of `crates/rdata/tests/data` were written with its writer (release 1.1.0, run in a throwaway environment; it is not part of BIcraft). |

## librdata, a C library for R data files (MIT, facts only)

| | |
|---|---|
| Component | The type codes, flag layout and encoding marks of `src/rdata_internal.h`, and the header, reference table, environment, byte code, compact sequence, `Date` and `POSIXct` handling of `src/rdata_read.c` and `src/rdata_write.c`, at commit `321fd180f2b01e843a56e260cb68bdf19abaa4e2` |
| Upstream | <https://github.com/WizardMac/librdata> |
| License | MIT. Copyright (c) 2013-2020 Evan Miller. |
| Used in | `crates/rdata` (`bicraft-rdata`, docs/formats/rdata.md): how environments, external pointers, weak references, namespaces and packages enter the reference table, how byte code and its constants are laid out, the units of `Date` and `POSIXct`. Only these facts and constants are used; no code is copied. |

## vertica-python, Vertica's Python client (Apache-2.0, facts only)

| | |
|---|---|
| Component | The startup message, authentication codes and SHA-512 answer, row description layout, type ids and text formats of `vertica_python/vertica/messages/`, `vertica_python/datatypes.py`, `vertica_python/vertica/deserializer.py` and `vertica_python/vertica/connection.py`, at commit `1395e62dc714538401f5dce00cb2525b25c5495a` |
| Upstream | <https://github.com/vertica/vertica-python> |
| License | Apache-2.0. Copyright the vertica-python authors. |
| Used in | `crates/postgres/src/proto.rs`, `auth.rs`, `conn.rs` and `types.rs` (docs/formats/vertica.md): the Vertica startup and its parameters, the authentication codes and the SHA-512 answer, the row description, the type ids, the binary escape format. Only these facts are used; no code is copied. |

## python-oracledb, Oracle's Python driver (UPL-1.0 OR Apache-2.0, facts only)

| | |
|---|---|
| Component | The thin-mode protocol sources under `src/oracledb/impl/thin/` (packets, capabilities, messages, the O5LOGON sign-in, the type encodings) and the `DATA_TYPES` table of `src/oracledb/impl/thin/messages/data_types.pyx`, at commit `91355e451d771dc6783a477256fe2a69be6dbd51`; the definition of the columns of large objects, release 26.2.0 |
| Upstream | <https://github.com/oracle/python-oracledb> |
| License | UPL-1.0 OR Apache-2.0, used here under Apache-2.0. Copyright Oracle and/or its affiliates. |
| Used in | `crates/oracle/src/proto.rs`, `auth.rs`, `conn.rs`, `types.rs` and `fake.rs` (docs/formats/oracle.md): the TNS packet layouts, the TTC message and function codes, the capability bytes, the field versions, the O5LOGON key derivations, the value encodings, and the data-types table as numbers. Only these facts are used; no code is copied. |

## ReportLab, a Python library that writes PDF files (BSD-3-Clause, facts only)

| | |
|---|---|
| Component | The codes and glyph names of the `Symbol` and `ZapfDingbats` fonts in `reportlab/pdfbase/_fontdata_enc_symbol.py` and `_fontdata_enc_zapfdingbats.py`, release 5.2.0 |
| Upstream | <https://www.reportlab.com/> |
| License | BSD-3-Clause. Copyright (c) 2000-2026, ReportLab Inc. |
| Used in | `crates/data/src/pdf/symbol.rs` (docs/formats/pdf.md): the codes of these two standard fonts (ISO 32000-1 Annex D.5, D.6). Only these facts are used; no code is copied. |

## Adobe Glyph List (BSD-3-Clause, facts only)

| | |
|---|---|
| Component | The characters of the glyph names of the `Symbol` and `ZapfDingbats` fonts, as `fontTools/agl.py` of fontTools 4.69.1 (MIT) carries the list at commit `4036a9ca80a62f64f9de4f7321a9a045ad0ecfd6` |
| Upstream | <https://github.com/adobe-type-tools/agl-aglfn> |
| License | BSD-3-Clause. Copyright 2002-2019 Adobe. |
| Used in | `crates/data/src/pdf/symbol.rs` (docs/formats/pdf.md): the character each name stands for. Only these facts are used; no code is copied. |

## Adobe CMap resources (BSD-3-Clause, facts only)

| | |
|---|---|
| Component | The character numbers that the predefined CMaps of Chinese, Japanese and Korean give their one-byte codes, about twenty ranges, as `cid2code_Adobe_*.txt` in pdfminer.six 20221105 carries them |
| Upstream | <https://github.com/adobe-type-tools/cmap-resources> |
| License | BSD-3-Clause. Copyright 1990-2019 Adobe. |
| Used in | `crates/data/src/pdf/cjk.rs` (docs/formats/pdf.md): the widths of these codes. Only these facts are used; no file of it is copied. |

## Liberation fonts (SIL Open Font License 1.1, measurements only)

| | |
|---|---|
| Component | The advance widths of Liberation Sans and Liberation Serif 2.1.5 (regular, bold, italic, bold italic) |
| Upstream | <https://github.com/liberationfonts/liberation-fonts> |
| License | SIL Open Font License 1.1. The fonts are not part of BIcraft. |
| Used in | `crates/data/src/pdf/metrics.rs` (docs/formats/pdf.md): the widths of the standard PDF fonts drawn to the same metrics, for files that leave them out. |

## Rust crates used by the renderer

`bicraft-render` uses tiny-skia (BSD-3-Clause), skrifa and read-fonts (MIT OR Apache-2.0),
harfrust (MIT; a Rust port of HarfBuzz, copyright the HarfBuzz developers), unicode-bidi (MIT OR
Apache-2.0, copyright the Servo project developers; the order of right-to-left text), subsetter (MIT OR
Apache-2.0, the fonts a server sends the browser app), resvg/usvg
(Apache-2.0 OR MIT), zune-jpeg (MIT OR Apache-2.0 OR Zlib), gif (MIT OR Apache-2.0) and
image-webp (MIT OR Apache-2.0), all pure Rust, through Cargo.

## Crates of the desktop app

`bicraft` (`apps/bicraft-desktop`, docs/dev/interface.md) also links, from crates.io and
unmodified: egui, eframe, egui-wgpu, egui-winit, epaint, emath, ecolor and wgpu (MIT OR
Apache-2.0), eframe's OpenGL renderer: egui_glow (MIT OR Apache-2.0), glow (MIT OR Apache-2.0
OR Zlib), glutin and its platform crates (Apache-2.0, MIT OR Apache-2.0) and glutin-winit (MIT),
winit and its platform crates (Apache-2.0 and MIT), accesskit (MIT OR Apache-2.0),
rfd (MIT), sys-locale (MIT OR Apache-2.0), keepawake (MIT), windows-registry (MIT OR Apache-2.0, Windows only),
zbus (MIT, Linux only: the desktop portal's contrast setting; already linked through accesskit),
objc2-app-kit (Zlib OR Apache-2.0 OR MIT, macOS only: its contrast setting; already linked through rfd),
the same HTTPS client as the Databricks connector (below), and at build time resvg, tiny-skia and
winresource (MIT) for its icon. egui embeds its default fonts (`epaint_default_fonts`): Ubuntu
Light (Ubuntu Font Licence 1.0), Hack (MIT and Bitstream Vera licence), Noto Emoji (OFL-1.1) and
an emoji icon font (MIT and OFL-1.1), with its five-glyph `egui-icons` subset (same licence); with Selawik and the Noto Sans Symbols 2 subset (above)
they draw the app's chrome, never report pages.
`THIRD_PARTY_CRATES.md` in the Windows archive lists every crate with its licence texts, the
fonts' included.

## Microsoft Best Practice Rules for tabular models (MIT)

| | |
|---|---|
| Component | `BPARules.json`: 71 best-practice rules for tabular models (Dynamic LINQ expressions) |
| Upstream | <https://github.com/microsoft/Analysis-Services>, file `BestPracticeRules/BPARules.json` |
| Commit | `50e8ce5028dd7046e73974ec69cb79af225e41b0` (2026-01-21) |
| License | MIT. Copyright (c) 2016 Microsoft. The repository's license; the `BestPracticeRules` folder carries no other terms. |
| Used in | `crates/bpa` (`bicraft-bpa`): the default rule set of `model.analyze` / `bicraft-cli analyze` |

The English rule file is vendored unmodified under `crates/bpa/rules/`, next to the upstream
license (`crates/bpa/rules/LICENSE`) and a `SOURCE.txt`, and embedded in the binary; the
translated rule files are not included. See `docs/formats/bpa.md`.

## Unicode CLDR locale data (Unicode License v3)

| | |
|---|---|
| Component | Unicode Common Locale Data Repository (CLDR) 48.0, as shipped in ICU 78.3 |
| Upstream | <https://cldr.unicode.org/> |
| License | Unicode License v3. Copyright © 1991-2025 Unicode, Inc. |
| Used in | `crates/locale` (`bicraft-locale`): a subset (names, separators, percent pattern, compact display units, first day of the week) generated into `src/data.rs` |

Only the needed subset is kept, as generated Rust data (`oracles/locale-oracle/gen_data.mjs`); the
license text is in `crates/locale/LICENSE-UNICODE` and the provenance in
`crates/locale/SOURCE.txt`. See `docs/formats/locales.md`.

`crates/env` links ICU4X's `icu_normalizer` and `icu_properties` (<https://github.com/unicode-org/icu4x>) from
crates.io, unmodified, with the Unicode data they carry, under the same licence: which file names are one on macOS, and
which characters it refuses (`src/names.rs`).

## GeoNames towns and postal codes (CC BY 4.0)

| | |
|---|---|
| Component | 55,023 towns of more than 5,000 people and 152,959 postal codes of GeoNames |
| Upstream | <https://www.geonames.org/>, read from the packages and versions in `crates/render/geo/SOURCE-geonames.txt` |
| License | Creative Commons Attribution 4.0 International, <https://creativecommons.org/licenses/by/4.0/> |
| Changes | Towns Natural Earth has too left out; positions rounded to 0.01°, one for each postal code; some codes cut to their start |
| Used in | `crates/render/geo/geonames.bin` (`crates/render`), and the text BIcraft Map's package carries |

## Lucide icons (ISC; Feather icons, MIT)

| | |
|---|---|
| Component | The Lucide icon set: 2,177 SVG icons with their tags, categories and former names |
| Upstream | <https://github.com/lucide-icons/lucide>, release tag `1.87.0` |
| Commit | `63ca41480af7e4a76d8d3484b9f61fcf96d90f9a` (2026-12-03) |
| License | ISC. Copyright (c) 2026 Lucide Icons and Contributors. The icons its `LICENSE` lists derive from Feather: MIT, Copyright (c) 2013-present Cole Bemis. |
| Used in | `crates/lucide` (`bicraft-lucide`): Insert › Icons and the `icon.add` / `icon.search` commands |

The upstream `LICENSE` and the `icons/` folder (an `.svg` and a `.json` file per icon) are
vendored unmodified under `crates/lucide/vendor/`, with a `SOURCE.txt`; the build packs them,
deflated, into the binary. An inserted icon's SVG gets the chosen colour, stroke width and size
and a comment naming the icon and its licence. The French search words in
`crates/lucide/src/fr.txt` are BIcraft's own. See `docs/formats/icons.md`.

## Exasol's WebSocket API documentation (MIT, facts only)

| | |
|---|---|
| Component | The protocol documentation `docs/WebsocketAPIV1.md`, `docs/WebsocketAPIV3.md` and the command pages `docs/commands/loginV3.md`, `executeV1.md`, `fetchV1.md`, `closeResultSetV1.md` and `disconnectV1.md`, read on 2026-12-13 (documentation only; the repository holds no driver code) |
| Upstream | <https://github.com/exasol/websocket-api> |
| License | MIT. Copyright Exasol AG. |
| Used in | `crates/exasol/src/proto.rs`, `rsa.rs`, `conn.rs` and `types.rs` (docs/formats/exasol.md): the command and field names, the sign-in sequence and its RSA password encryption, the result-set and error shapes, the session attributes and the fetch size cap. Only these facts are used; no text or code is copied. |

## DuckDB's storage source code (MIT, facts only)

| | |
|---|---|
| Component | The storage, serialization and compression sources of DuckDB (`src/storage/`, `src/common/serializer/`, `src/include/duckdb/storage/`) and its FSST library (`third_party/fsst`), read on 2026-12-16, 2026-12-17 and 2026-12-23 as documentation of the file format |
| Upstream | <https://github.com/duckdb/duckdb>, releases `v1.5.6` and `v2.0.1` |
| Commit | `069cc9f9b5be802405797faecc284961b07c70ef`, `8d78114e90` |
| License | MIT. Copyright 2018-2025 Stichting DuckDB Foundation (the repository's `LICENSE`); FSST: MIT, Copyright (c) 2018-2020, CWI, TU Munich, FSU Jena. |
| Used in | `crates/duckdb` (docs/formats/duckdb.md): the header, block and metadata layouts, the checksum, the field ids of the serialized catalog and table data, the layouts of nested columns (LIST, MAP, ARRAY, STRUCT, UNION) and of UUID, INTERVAL and ENUM values, and the layouts of the Uncompressed, Constant, RLE, BitPacking (128-bit values included), Dictionary, FSST, ALP, ALPRD, Chimp and Patas segments (with ALP's exponent limits and the order of its decoding multiplications). Only these facts are used; no text or code is copied. The test fixtures were written by DuckDB's command-line shell (v1.5.6, v2.0.1 for storage version 69, and v0.9.2 for the Chimp and Patas fixture) from synthetic SQL (`crates/duckdb/tests/fixtures/SOURCE.txt`). |

## HTTPS client of the Databricks, Web and OData connectors, TLS of the SQL Server, PostgreSQL and MySQL connectors

`crates/databricks`, `crates/webdata`, `crates/sqlserver`, `crates/postgres` and `crates/mysql` (which use
`rustls` and `aws-lc-rs` directly for TDS, PostgreSQL and MySQL encryption, with the authorities
`crates/env` reads: `webpki-roots`, the system's and an organization's own; `crates/postgres`
also uses `aws-lc-rs` for SCRAM-SHA-256, `base64` and `md5` (MIT OR Apache-2.0) for its sign-in exchanges,
`crates/mysql` `aws-lc-rs` for the SHA-1 and SHA-256 of its sign-in exchanges; `crates/exasol` `rustls` and
`aws-lc-rs` for its TLS and WebSocket key, `base64` and `num-bigint` (MIT OR Apache-2.0) for
its RSA password encryption; `crates/oracle` `rustls` and `aws-lc-rs` for its TLS and sign-in hashes, `aes`,
`cipher`, `inout` and `md5` (MIT OR Apache-2.0) for O5LOGON's AES and 11g session key), and so the
`bicraft-cli` binary and the desktop app, link these crates from crates.io, under their own permissive
licences (no source was copied); `crates/webdata` also reads OData `$metadata` with `roxmltree` (MIT OR
Apache-2.0), already linked for SVG.

`aws-lc-rs` is the one cryptography provider of the build: it compiles AWS-LC, the C and assembly library of
Amazon Web Services (a fork of BoringSSL and OpenSSL, with parts from s2n-bignum, fiat-crypto, mlkem-native,
mldsa-native and the Jitter Entropy library, whose BSD licence is the one elected), into the programs. Its
licence file, shipped with them, is `licenses/aws-lc/LICENSE`.

| Crate | Licence |
|---|---|
| `ureq`, `ureq-proto`, `rustls-pki-types`, `utf8-zero`, `percent-encoding`, `base64`, `num-bigint`, `num-integer`, `num-traits`, `aes`, `cipher`, `inout` | MIT OR Apache-2.0 |
| `rustls` | Apache-2.0 OR ISC OR MIT |
| `aws-lc-rs` | ISC AND (Apache-2.0 OR ISC) |
| `aws-lc-sys` (AWS-LC, `licenses/aws-lc/LICENSE`) | ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0) |
| `rustls-webpki`, `untrusted` | ISC |
| `rustls-native-certs` (reads the system's certificate store) | Apache-2.0 OR ISC OR MIT |
| `openssl-probe`, `security-framework`, `security-framework-sys`, `core-foundation` (macOS) | MIT OR Apache-2.0 |
| `schannel` (Windows) | MIT |
| `subtle` | BSD-3-Clause |
| `webpki-roots` (Mozilla's root certificates) | CDLA-Permissive-2.0 |
| `rpassword`, `rtoolbox` (CLI masked prompt) | Apache-2.0 |

## The Linux programs' memory allocator

On Linux, `bicraft-cli` and the desktop app link `mimalloc` and `libmimalloc-sys` (MIT, from crates.io),
which compile mimalloc, the C library of Microsoft Corporation and Daan Leijen (MIT, its licence file, shipped with
the programs: `licenses/mimalloc/LICENSE-MIT-mimalloc`), into them: it gives back to the system the memory that
queries free ([docs/dev/memory-and-files.md](docs/dev/memory-and-files.md#what-the-allocator-keeps)). No source was copied.

## Connector sign-in: Windows authentication and the credential store

`crates/sqlserver` (Windows authentication, NTLM through SSPI or in Rust) and `crates/auth`
(remembered sign-ins in the Windows Credential Manager), and so the `bicraft-cli` binary and the
desktop app, link these crates from crates.io, under their own permissive licences (no source was
copied; [docs/dev/sign-in.md](docs/dev/sign-in.md)):

| Crate | Licence |
|---|---|
| `winauth`, `md5`, `base64` 0.10, `rand` 0.7, `rand_core`, `rand_chacha`, `rand_hc`, `ppv-lite86`, `getrandom` 0.1, `winapi` and its `winapi-*-pc-windows-gnu` crates | MIT OR Apache-2.0 |
| `byteorder` | Unlicense OR MIT |
| `keyring-core`, `windows-native-keyring-store` (Windows only) | MIT OR Apache-2.0 |
| `memory-stats` (Windows and macOS only) | MIT OR Apache-2.0 |
| `winsafe` (Windows only: the machine's memory) | MIT |
| `sysinfo`, `objc2-io-kit` (macOS only: the machine's memory) | MIT; Zlib OR Apache-2.0 OR MIT |
| `rustix` (Linux and macOS only) | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| `win32job` (Windows only: a script's programs ended with it) | MIT OR Apache-2.0 |

## TypeScript compiler of custom visual projects (swc)

`crates/tsbuild` (`bicraft-tsbuild`, used by `visual.build` and `visual.pack`), and so the
`bicraft-cli` binary and the desktop app, link swc (<https://swc.rs>) from crates.io, unmodified and
under its own licence (no source was copied):

| Crate | Licence |
|---|---|
| `swc_bundler`, `swc_common`, `swc_ecma_ast`, `swc_ecma_codegen`, `swc_ecma_loader`, `swc_ecma_parser`, `swc_ecma_transforms_base`, `swc_ecma_transforms_typescript` and the swc crates they use (`swc_atoms`, `swc_visit`, `swc_ecma_utils`, `swc_ecma_visit`, `swc_ecma_transforms_optimization`, `swc_ecma_transforms_react`, `swc_graph_analyzer`, `hstr`, …) | Apache-2.0 |
| `anyhow`, `petgraph`, `stacker`, `psm`, `relative-path`, `bumpalo` and the other crates they pull in | MIT OR Apache-2.0, MIT, BSL-1.0 (`ryu`, `dragonbox_ecma`) or Unicode-3.0 (`icu_*`) |

`crates/engine` also calls `stacker` itself, for the stack of measures nested deep
(`crates/engine/src/preview_eval_stack.rs`).

## YAML reader of `bicraft-cli test`

`crates/engine` (and so the `bicraft-cli` binary) links these crates from crates.io to read
`bicraft.tests.yaml` (`docs/dev/ci-tests.md`), under their own permissive licences (no source was
copied):

| Crate | Licence |
|---|---|
| `yaml-rust2`, `arraydeque`, `hashlink` | MIT OR Apache-2.0 |

## East Asian code pages of text files

`crates/data` (`bicraft-data`, `crates/data/src/codepage.rs`), and so every binary that evaluates Power Query M,
links this crate from crates.io, unmodified and under its own permissive licence (no source was copied):

| Crate | Licence |
|---|---|
| `encoding_rs` (Copyright Mozilla Foundation; the tables of the WHATWG Encoding Standard, Copyright WHATWG) | (Apache-2.0 OR MIT) AND BSD-3-Clause |

## Ciphers of documents that open without a password

`crates/data` (`crates/data/src/crypt.rs`: PDF files encrypted with an empty password, `.xls` workbooks whose structure alone is
protected) links these crates from crates.io, unmodified and under their own permissive licences (no source was copied):

| Crate | Licence |
|---|---|
| `aes`, `md5`, `sha1`, `sha2`, `digest`, `block-buffer`, `crypto-common`, `cpufeatures`, `generic-array`, `typenum` | MIT OR Apache-2.0 (`generic-array`: MIT) |

## ZSTD decoder of the Parquet and DuckDB readers

`crates/parquet` (`bicraft-parquet`, which reads Parquet files for `Parquet.Document`) and
`crates/duckdb` (`bicraft-duckdb`, which reads DuckDB database files' ZSTD string segments), and
so every binary that evaluates Power Query M, link this crate from crates.io, unmodified and
under its own permissive licence (no source was copied); GZIP pages use `flate2`, already linked. Since
2026-12-24 the Parquet reader decompresses most pages itself, with decoders written from RFC 1951, 1952
and 8878 (`crates/parquet/src/inflate.rs`, `zstd.rs`), and hands these crates what they refuse:

| Crate | Licence |
|---|---|
| `ruzstd` | MIT |

## Brotli decoder of the Parquet reader

`crates/parquet` links this crate from crates.io, unmodified and under its own permissive licence (no
source was copied), with its safe code only; the static dictionary of RFC 7932 comes with it:

| Crate | Licence |
|---|---|
| `brotli-decompressor`, `alloc-no-stdlib`, `alloc-stdlib` | BSD-3-Clause/MIT; the allocators BSD-3-Clause |

## AppImage type 2 runtime (MIT; the Linux AppImage only)

| | |
|---|---|
| Component | `runtime-x86_64`, the executable at the start of every AppImage, which mounts or extracts the image and starts its `AppRun` |
| Upstream | <https://github.com/AppImage/type2-runtime>, release `20251108` |
| Commit | `dd6cebedcbddde9c82f89b011e8e1d40b6e43868` |
| SHA-256 | `2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d` (checked by `cargo xtask dist`) |
| License | MIT. Copyright (c) 2004-23 probonopd. The runtime links musl libc, libfuse, squashfuse, libzstd and zlib statically, under the terms its licence names |
| Used in | `bicraft-VERSION-x86_64.AppImage` only, unmodified, with its licence in `usr/share/doc/bicraft/licenses/appimage-runtime/` (copy in [`licenses/appimage-runtime/`](licenses/appimage-runtime/)); no BIcraft program contains it |

## X11 and Wayland client libraries (MIT/X11 style; the Linux AppImage only)

The unmodified library files of nine Ubuntu 22.04 (jammy, amd64) packages, in
`usr/lib/bicraft/window-libs/` of `bicraft-VERSION-x86_64.AppImage`, loaded at run time where the
system lacks one; no BIcraft program contains them. `cargo xtask dist` checks each package's SHA-256
(`xtask/src/dist/libs.rs`). Their licences are in
[`licenses/appimage-libraries/`](licenses/appimage-libraries/), shipped in the AppImage.

| Library | Package | Upstream | Copyright (first holders; all in the licence file) |
|---|---|---|---|
| `libxkbcommon.so.0`, `libxkbcommon-x11.so.0` | `libxkbcommon0`, `libxkbcommon-x11-0` 1.4.0-1 | <https://xkbcommon.org/> | The Open Group; Dan Nicholson; Silicon Graphics; Digital Equipment Corporation |
| `libxcb-xkb.so.1` | `libxcb-xkb1` 1.14-3ubuntu3 | <https://xcb.freedesktop.org/> | Bart Massey, Jamey Sharp and Josh Triplett |
| `libXcursor.so.1` | `libxcursor1` 1:1.2.0-2build4 | <https://www.x.org/> | Keith Packard |
| `libXrender.so.1` | `libxrender1` 1:0.9.10-1build4 | <https://www.x.org/> | Keith Packard; SuSE |
| `libXfixes.so.3` | `libxfixes3` 1:6.0.0-1 | <https://www.x.org/> | Keith Packard; Oracle |
| `libXi.so.6` | `libxi6` 2:1.8-1build1 | <https://www.x.org/> | The Open Group; Hewlett-Packard; Peter Hutterer; Red Hat |
| `libXext.so.6` | `libxext6` 2:1.3.4-1build1 | <https://www.x.org/> | The Open Group; Digital Equipment Corporation and others |
| `libwayland-egl.so.1` | `libwayland-egl1` 1.20.0-1 | <https://wayland.freedesktop.org/> | Kristian Høgsberg; Intel; Collabora and others |

`cargo xtask dist` (xtask only, not shipped) writes the AppImage's SquashFS image and its `.zsync` file with these
crates from crates.io, under their own permissive licences (no source was copied):

| Crate | Licence |
|---|---|
| `backhand` and the crates it pulls in (`deku`, `bitvec`, `xxhash-rust`, …) | MIT OR Apache-2.0, MIT or BSL-1.0 |
| `md4`, `sha1` (the sums of the AppImage's `.zsync` file) | MIT OR Apache-2.0 |

`cargo xtask webui` (xtask only, not shipped) compresses the browser app with this crate from crates.io, under
its own permissive licence (no source was copied):

| Crate | Licence |
|---|---|
| `zopfli` | Apache-2.0 |
| `brotli` | BSD-3-Clause/MIT |
