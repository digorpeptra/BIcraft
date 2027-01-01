# Tests in a pipeline: how

How to write the list, every key of every rule, the exit codes and the pipelines: [tests in a pipeline](../agents/ci-tests.md). What this page was before: [the history](../history/ci-tests.md).

`bicraft-cli test` (`apps/bicraft-cli/src/test_cmd.rs`) runs the engine command `project.test`; the tool `run_tests` runs the same. The answers come from BIcraft's own engine.

| Part | Where, in `crates/engine/src` |
|---|---|
| the run | `citest.rs` |
| the DAX assertions; the rules on the model and the report | `citest_dax.rs`; `citest_rules.rs` |
| the reports, and the line of each finding | `citest_out.rs`; `citest_loc.rs` |
| the schema of the list, checked strictly | `citest_spec.rs` |
| the bounded YAML reader, which the [environment profiles](sources-env.md#environment-profiles) use too | `citest_yaml.rs` |
| the rules on how a page is laid out | `citest_layout.rs` |

## What counts as a failure

A name the model does not have (`measure: Nope`) is not an error of the list: the test runs, ends with the status `error`, and gives exit code 1. The model is what changes from commit to commit, so a
measure renamed or removed must fail like any regression, and the other tests still report. Exit code 2 means that nothing could be judged: a wrong argument, a list that does not read or holds an unknown
key, a wrong type, a duplicate `id` or an invalid regular expression, a missing rule file, a project that does not open.

- An `id` holds 1 to 200 letters, digits, `-`, `_` or `.`, unique in its suite; without one it is made from `name` (`Toys only` gives `toys-only`). Reports show `suite/id`, which is also the SARIF rule id.
- A failed test fails the run only when its severity reaches `--fail-on`. Below, it is a *warning*: JUnit shows it as passed, with its findings in `<system-out>`; SARIF and text show its own level.
- `name`, at the top of the list, is the name of the JUnit report. Paths in reports are relative to the current folder, as GitHub's code scanning expects.

### DAX assertions

Each assertion becomes one query, run by `dax.evaluate`:

- `measure` or `expression` without filters: `EVALUATE ROW("Value", <expr>)`;
- with filters: `EVALUATE ROW("Value", CALCULATE(<expr>, <filter>, ...))`;
- `query`: the query as written. Its first `EVALUATE` is compared.

The data comes from where `dax.evaluate` finds it:

- a PBIX's DataModel;
- a PBIP's BIcraft data snapshot (written by `bicraft-cli refresh`);
- a PBIP's `.pbi/cache.abf`;
- the tables' partitions that BIcraft can evaluate (DATATABLE, calculated tables, M queries over
  literal data).

When the data cannot be read (`data not available`), the assertion is **skipped** with the
reason. For example, a project committed without its cache whose M sources are databases or
files. With `require_data: true` it is an **error** instead.

Comparison is typed (`tolerance + relative_tolerance × |expected|`):

- a number never equals a text, a text is compared with its case, `null` is BLANK only, never 0 nor "";
- `"2024-01-01"` is a date column at midnight; with a time, the full ISO text (`2024-01-01T12:30:00`);
- `min` and `max` take `tolerance` into account; a BLANK passes every `type` but `blank`, which asks for one;
- a query compared with a single value must return one row and one column; without `ordered: false`, rows are compared in order.

Each assertion runs under its own time budget (`timeout_ms`, 60 s unless given, 600 s at most) and under the same
memory budget and process memory limit (`BICRAFT_MEMORY_LIMIT`) as any query. One slow test
cannot hang a CI job or a server.

### Model rules

`model.validate` gives four tests, and a fifth when asked for the values:

- `model/validate-dax`: every measure, calculated column and table, calculation item and row
  filter is bound against the model;
- `model/validate-m`: Power Query syntax and undefined names;
- `model/validate-relationships`;
- `model/validate-references`: what hierarchies, perspectives and the like name (`model_structure.rs`);
- `model/validate-values`, with `validate: {values: true}`: each measure evaluated alone (`visual_data.rs`). Skipped
  when none could be: no data here, or no time left.

Diagnostics keep their own level (error or warning).

BPA runs `model.analyze`, and each rule that runs becomes its own test (`bpa/<RULE_ID>`):

- its level is the rule's severity (1 info, 2 warning, 3 and above error);
- a rule BIcraft's interpreter cannot evaluate is **skipped** with the reason;
- `min_severity` leaves lower rules out entirely;
- invalid rules in a rule file are reported as `bpa/invalid-rules`.

Declarative rules look at model objects:

- `where.table` and `where.name` are case-insensitive `*` / `?` globs. `where.table` is
  the table itself for tables and the home table otherwise.
- `naming` patterns use the same ECMAScript regular-expression subset as PBIR schema patterns:
  classes, groups, alternation, quantifiers, anchors, lookahead. They are unanchored, so write
  `^...$` for a full match.
- `forbidden_functions` reads the DAX tokens. A function name inside a string or a comment does
  not count.

### Report rules

`report.validate` findings are sorted into categories:

| Category | Contents |
|---|---|
| `schema` | PBIR JSON schema issues |
| `fields` | Fields bound by visuals that are not in the model |
| `filters` | Filter containers |
| `bookmarks` | Bookmark targets and bookmarked fields |
| `structure` | Pages, names, sizes, overlaps, active page |

`validate: {values: true}` evaluates the visuals too, as `report.validate {values: true}` does.
`report.validate` gives one test per category, and `fields_exist` / `bookmarks_valid` select
one.

The declarative rules, where the guide does not say it:

- `max_visuals_per_page` counts visuals but not groups.
- `alt_text` reads `general.altText` and leaves out hidden visuals and `exclude_types` (text boxes, shapes, buttons and lines unless given).
- `theme` compares the report's `themeCollection` names. `forbid_hardcoded_colors` flags visuals
  whose formatting holds literal colors (`solid.color` literals) instead of theme colors.
- `no_hidden_page_navigation` flags visible buttons whose target page is hidden or missing.

#### Contrast

`contrast` draws each page as `report.render` does (bundled fonts, no slicer or selection of the
viewer's) and compares colours by [WCAG 2.1](https://www.w3.org/TR/WCAG21/)'s contrast ratio
(criteria 1.4.3 and 1.4.11). A colour counts wherever it comes from: the visual, the theme or a
default. `report.contrast` gives the same pairs outside a test file; both list every pair in
`pairs` (the test in its `details`), and `notes` says what was not judged.

| Check | What | On | Minimum |
|---|---|---|---|
| `text` | each text drawn: titles, labels, tables, cards, buttons, slicers, text boxes | the colour that fills most of its box | `min_text`, 4.5 |
| `large_text` | the same from 18 pt, or 14 pt in bold | the same | `min_large_text`, 3 |
| `shapes` | a shape's fill or outline, the better of the two | what surrounds the shape | `min_shapes`, 3 |
| `series` | the data colours a chart shows, and its palest data point drawn in none of them as it is (half transparent, in a gradient, by a colour scale: part `mark`) | the colour that fills most of the rest of it | `min_series`, 3 |

- `theme: true` adds the theme alone: its foregrounds and text classes as text, its data, accent,
  sentiment and divergent colours as series, on its background; its `hyperlink`; and each text its
  `visualStyles` colour, on what the same style puts behind it. It is off by default because a
  theme can hold colours no page shows.
- Not judged: a shape other visuals lie on (a panel), text another visual covers, visuals BIcraft
  does not draw or that have no field, and the axis texts of scatter charts and funnels that BIcraft
  draws in a grey of its own.
- A chart without data shows neither its labels nor its series: `notes` names it.
- A data point is found by its region of the page (`crates/render/src/hits.rs`) and judged by the strongest tenth
  of what is drawn there, the end of a gradient that is seen. One pair is given for a visual: its palest point,
  and in `count` how many are under the limit.

#### Composition rules

They run only when a test file lists them. Hidden visuals and those of hidden groups are left out;
`grid`, `gutters` and `equal_heights` also leave out tooltip pages unless `include_tooltips`.

- `grid`: the four edges of each visual on multiples of `step`. With `columns`, a visual starts where
  a column starts and ends where one ends; its top and bottom stay on `step`. With `margin`, nothing
  comes nearer to the page's edge. Shapes and images may cross columns and margins (bands, logos), not
  `step`. `exclude_types` leaves visual types out.
- `gutters`: the space between neighbours, across and down apart, is `size`, or the median of the
  page's own. Neighbours face each other over half the smaller one's side, `within` pixels apart.
  `exclude_types` is by default the decorative types `alt_text` leaves out. A visual 3 px off is
  within the tolerance: that is `grid`'s to say.
- `equal_heights`: cards in a row have the height most of them have. A row's cards share half the
  taller one's height, so two short cards stacked beside a tall one are no row.
- `explicit_sort`: a chart with a category names its own sort (`visual.set_sort`) instead of keeping
  the default one. Line and area charts are left out, time being their usual order.
- `max_slicers_per_page`: at most `max` slicers of any kind; hidden ones count with `count_hidden`.

### Usage rules

`no_unused_measures` runs `model.unused` (see [mcp.md](mcp.md)) over the open model and its report, with the default conservative rules, and reports
each measure of `unused.measures` (`[{table, name, why}]`) with its reason, e.g. `measure
'Sales'[Lines] is not used (used only by unused objects: measure [safe ratio])`. Unused columns,
tables and shared expressions are not judged by this rule.

## Outputs

All formats list the tests in the same order: suites in run order (`dax`, `model`, `bpa`,
`report`, `usage`), and tests in file order. Apart from durations (`elapsed_ms`, JUnit `time`),
two runs over the same files give the same bytes.

- **text**: one line per test, `PASS` / `FAIL` / `ERROR` / `WARN` / `SKIP`, with findings and
  their `file:line`.
- **json**: the result of `project.test`:
  - `passed`, `exit_code`, `fail_on`;
  - `summary` {tests, passed, failed, errors, skipped, warnings};
  - `suites` [{name, tests: [{id, name, kind, status, severity, gates, message, findings:
    [{level, message, location: {path, line}}], elapsed_ms, details}]}];
  - `notes`.

  `details` holds the query, its data source and the actual value or rows of a DAX assertion,
  and the source and status of a BPA rule.
- **junit**: `<testsuites>` with one `<testsuite>` per suite, and `<testcase classname="bicraft.<suite>">`.
  - A gating failure is `<failure message type="error|warning|info">` with the findings.
  - A test that could not run is `<error>`.
  - A skipped test is `<skipped message>`.
  - A failure below `--fail-on` passes, with `WARNING` and its findings in `<system-out>`.
- **sarif**: SARIF 2.1.0 (`$schema` `https://json.schemastore.org/sarif-2.1.0.json`).
  - One run, tool `bicraft`, one rule per failed test (`suite/id`).
  - One result per finding: level `error`, `warning` or `note`.
  - Physical locations are relative URIs with a line where known:
    - TMDL `tables/<Table>.tmdl` at the measure, column, hierarchy or partition line, and
      `relationships.tmdl`, `roles/`, `expressions.tmdl`;
    - `model.bim` at the object's `"name"`;
    - PBIR `pages/<page>/visuals/<visual>/visual.json`, `page.json`, `bookmarks/*.bookmark.json`
      and `report.json`;
    - the test file, at the assertion's `name:` line, for DAX assertions.

    A PBIX finding points at the `.pbix`.

The SARIF output is checked structurally by the tests: required properties, levels, rule
indexes, relative URIs. The OASIS SARIF JSON schema is not vendored: its licence (OASIS IPR
policy) is not one of the permissive licences this repository takes in.

## MCP and the engine command

- MCP tool `run_tests {path?, tests?, format?, fail_on?, base_dir?}`.
- Engine command `project.test` takes the same parameters, through `run_command` or
  `bicraft-cli run --cmd`.
  - `tests` is a file path, or the test object inline: an agent can check a gate without
    writing a file.
  - `format` is one name, or a list rendered once each into `outputs`.

On a server:

- **Read-only.** Readers may run it.
- **Isolated.** With `path`, the project opens in a private session; the caller's open file,
  its edits and undo history are untouched. That session counts against the process memory
  limit like any other.
- **Paths go through the sandbox** ([server-mode.md](server-mode.md#path-rules)).
  - `path` is resolved by the private session.
  - `tests` and `base_dir` are resolved under the workspace root.
  - BPA rule files named in the test file are resolved under the root, relative to the test file.
  - A test file found next to a project must be under the root.
- **No server path in answers.** Paths in results are relative to the base folder or the
  workspace.
