# SIS-CC SDMX connector (as implemented)

Status: implemented 2026-12-17 (G21). `SDMX.Contents(url, option [, language])` in BIcraft's Power
Query evaluator (`crates/webdata/src/sdmx.rs`), opt-in like the other connectors: it runs only for
`allow_connectors: ["sdmx"]`. Get data has a *SIS-CC SDMX* entry since 2026-12-17 ([below](#get-data)).

**Sources.** Public documentation only: Microsoft Learn's *SIS-CC SDMX* Power Query connector
page (updated 2026-12-02: Preview, data source kind `SDMX`, Anonymous authentication only, the
function `SDMX.Contents` and its three parameters, "Import of SDMX-CSV 2.1 format. Other formats
aren't supported."), and the SDMX Technical Working Group's public specifications on GitHub:
*SDMX-CSV* 1.0 (`sdmx-twg/sdmx-csv`, tag `v1.0`, `data-message/docs/sdmx-csv-field-guide.md`: the
columns, the delimiter, the `labels` and `timeFormat` media type parameters, localised names) and
the SDMX 2.1 RESTful API (`sdmx-twg/sdmx-rest`, tag `v1.5.0`, `v2_1/ws/rest/docs/4_4_data_queries.md`
and `4_6_conneg.md`: the data query URL, the `Accept` and `Accept-Language` headers). Learn shows
no output table, so the table's shape below is read from the SDMX-CSV message and is **BIcraft's
reading**, not compared with Desktop. The tests run against an SDMX endpoint of our own
(`crates/webdata/src/fake.rs`, `start_sdmx`); no real SDMX service and no Desktop capture were
used.

## The function

| Parameter | Learn's name | Value |
|---|---|---|
| `url` | Data query URL | An SDMX REST data query (`{base}/data/{flowRef}/{key}[/{providerRef}][?startPeriod=…&endPeriod=…]`); the web service must support SDMX-CSV. `http` or `https` only |
| `Option` | Display format | `"Show codes and labels"`, `"Show codes only"` or `"Show labels only"` (Learn's three values; case and surrounding spaces ignored, anything else refused) |
| `Language` | Label language preference (IETF BCP 47 tags) | Optional, `null` allowed: a list such as `"fr-CH, fr, en"` |

Learn's examples: codes and labels show `FREQ: Frequency`, codes `FREQ`, labels `Frequency`.

## The request

One `GET` of the URL as written, anonymous (no stored credential is sent, as Learn documents only
Anonymous), with

- `Accept: application/vnd.sdmx.data+csv; version=1.0.0; labels=both` (SDMX-CSV 1.0; `labels=both`
  is what gives `FREQ: Frequency` as Learn's example shows; the REST spec selects the format by
  the `Accept` header, there is no `format=` parameter);
- `Accept-Language: <language>` when the call gives one. The REST spec allows several
  languages with weights (`ru, en-gb;q=0.8, en;q=0.7`); the value is sent as written after a
  check (letters, digits, `-`, `*`, `,`, `;`, `=`, `.` and spaces, at most 256 bytes).

The response goes through the web connectors' HTTP client: its size cap, deadline, redirect
limit and cache. A status other than 2xx is a catchable `DataSource.Error` naming the status (the
REST spec's 404 means "no results").

## The SDMX-CSV message

The field guide's layout: an RFC 4180 text with a mandatory header row whose first column is
`DATAFLOW` (value `AGENCY:ID(VERSION)`), then one column per dimension, the measure `OBS_VALUE`,
one column per attribute (series, group and dataset attributes repeated on each observation),
and possibly custom columns. The delimiter is a comma by default, a semicolon when the service
follows the client's locale; it is the ninth character of the message, right after `DATAFLOW`.
With `labels=both` a header or a coded value is the id and the localised name separated by `": "`
(`DIM_1: Dimension 1`, `A: Value A`); the guide notes that `": "` may also occur inside a name.

BIcraft reads it as follows:

- A UTF-8 byte order mark is skipped. A message that does not start with `DATAFLOW` followed by
  `,` or `;` is refused (the service answered another format, such as SDMX-ML), as is one
  without an `OBS_VALUE` column.
- The CSV is read by `bicraft-data`'s RFC 4180 reader with that delimiter, every column as text,
  within the evaluator's row limit and at most 1000 columns.
- One row per observation, the columns in the message's order.
- A header or value splits at its first `": "` into a code and a label only when the part before
  it can be a code: an SDMX id or a dataflow reference `AGENCY:ID(VERSION)`, that is letters,
  digits and `_ @ $ - . : ( )` only, at most 256 bytes; otherwise it is a code without a label (an
  uncoded attribute's free text, a time period). **BIcraft's reading**: the message does not say
  which columns are coded, so a free-text attribute of the form `Word: text` reads as a code and a
  label.
- *Show codes and labels*: the text as the message writes it (`FREQ: Frequency`, `A: Annual`).
  *Show codes only*: the code (`FREQ`, `A`). *Show labels only*: the label, or the code when the
  message gives none.
- `OBS_VALUE` is a number column (`type number`): an empty cell or `NaN` is null; with the `;`
  delimiter a `,` is read as the decimal separator (the field guide's French example writes
  `12,4`); any other text that is not a decimal number (digits, one `.`, an optional sign and
  exponent) is an error naming its row. **BIcraft's choice**: the field guide does not say how a
  missing observation is written.
- Other cells are text; an empty cell is null.
- Two output columns with the same name (two labels alike in *Show labels only*) are an error
  naming them; **BIcraft's choice**, the spec does not cover it.

## Labels and language

The field guide's rule for localised names: the first language of `Accept-Language` the service
has for a name is used, else the system's default language order; a service may also leave the
name out. The choice is the service's, made per name; BIcraft sends the call's preference and
shows what comes back. A name the service left out falls back to the code (*Show labels only*)
or shows the code alone (the other two displays).

## Privacy and refresh

The privacy kind is `web` and the source is the data query URL (the call's first argument), as
for `Web.Contents`. The connector family is `sdmx` (`allow_connectors: ["sdmx"]`); `sources.list`
reports the URL as the call's location. Nothing folds: the call is a table.

## Get data

The *SIS-CC SDMX* entry (G58, 2026-12-17) takes Learn's three parameters: the data query URL, the
display format (Learn's three values, the call's text whatever the UI language) and an optional
label language preference. The call is the table, so there is no Navigator: Connect runs
`source.navigate {kind: sdmx, url, option, language?}`, which checks the arguments as the
connector does, reads the table once (a refused URL or answer fails at Connect) and answers one
item, `let Source = SDMX.Contents(url, option[, language]) in Source`, named after the dataflow id
of the URL's flow reference (`…/data/SYN,PRICES,1.0/…` gives `PRICES`, else `Query`;
**BIcraft's choice**, Learn names no query). As for a Web URL that answers one table, the item
comes checked and previewed; Load imports it with `allow_connectors: ["sdmx"]`. Nothing is
signed in or stored. Tested with egui_kittest against the fake service (French labels).

## Not done

- SDMX-ML and SDMX-JSON answers (Learn: not supported by the connector either).
- `timeFormat=normalized` (Learn does not say the connector asks for it).
- Desktop's column names, types and table shape compared (no capture).
