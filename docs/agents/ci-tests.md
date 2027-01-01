# Tests in a pipeline

`bicraft-cli test` checks a Power BI project against a list you write once: figures that must hold, rules for the model and the pages. Run it
on each change, and a wrong measure is stopped before it is merged. It needs no Power BI and runs on Windows, Linux and macOS.

- [A first test](#a-first-test)
- [In a pipeline](#in-a-pipeline)
- [What it answers](#what-it-answers)
- [Figures](#figures)
- [Rules for the model](#rules-for-the-model)
- [Rules for the report](#rules-for-the-report)
- [Settings](#settings)
- [From an agent](#from-an-agent)
- [Limits](#limits)

## A first test

Next to the project, write `bicraft.tests.yaml`:

```yaml
version: 1
dax:
  - name: Total sales
    measure: Total Sales
    expect: 125.5
  - name: Toys in 2024
    measure: Total Sales
    filters: ['Sales[Category] = "Toys"', "'Date'[Year] = 2024"]
    expect: 25.5
    tolerance: 0.01
```

```sh
bicraft-cli test
```

Without a path it takes the project of the current folder. A path names a `.pbip`, its folder, a `.pbix`, a `.pbit` or a `model.bim`. Even a
file that says `version: 1` alone is useful: the formulas and the report are checked too.

## In a pipeline

GitHub Actions:

```yaml
name: Power BI
on: [pull_request]
permissions:
  contents: read
  security-events: write
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Install BIcraft
        run: |
          curl -fsSL -o bicraft.tar.gz "$ARCHIVE"
          echo "$SHA256  bicraft.tar.gz" | sha256sum -c -
          mkdir bicraft && tar -xzf bicraft.tar.gz -C bicraft --strip-components=1
          echo "$PWD/bicraft/bin" >> "$GITHUB_PATH"
        env:
          ARCHIVE: https://example.com/bicraft-linux-x64.tar.gz    # the Linux archive of a release
          SHA256: 0000000000000000000000000000000000000000000000000000000000000000
      - run: bicraft-cli test Sales/Sales.pbip --format sarif --output bicraft.sarif
      - uses: github/codeql-action/upload-sarif@v3
        if: always()
        with:
          sarif_file: bicraft.sarif
```

The findings show on the lines of the pull request. The address of the archive and its SHA-256 are on
[the page of the releases](../install.md). Any other pipeline (Azure DevOps, GitLab, Jenkins):

```sh
bicraft-cli test Sales.pbip --format junit --output results.xml
```

then publish `results.xml` with its JUnit step.

With [the container image](../server/kubernetes.md), name the program instead of the server it starts:

```sh needs-server
docker run --rm -v "$PWD:/work" -w /work --entrypoint /usr/local/bin/bicraft-cli registry.example.com/bicraft:local \
  test Sales.pbip --format junit --output results.xml
```

## What it answers

| Exit code | Meaning |
|---|---|
| 0 | everything holds; warnings and skipped tests do not count |
| 1 | a test failed, or names something the model no longer has |
| 2 | nothing was tested: the list or the project cannot be read, or a word of the list is not known |

| `--format` | For |
|---|---|
| `text` | reading; it is always printed, also with `--output` |
| `junit` | the test page of most pipelines |
| `sarif` | GitHub's code scanning, with the line of each finding |
| `json` | a program |

**A test without data is skipped, not failed.** A project committed without its rows, whose sources are databases, has none: refresh it first
(`bicraft-cli refresh Sales.pbip`), or say `require_data: true` to make it an error.

## Figures

Under `dax`, each test names a `measure`, an `expression` or a `query`:

```yaml
version: 1
defaults: {relative_tolerance: 1.0e-9, require_data: true, timeout_ms: 60000}
dax:
  - name: Some rows
    expression: COUNTROWS(Sales)
    min: 1
    max: 1000000
  - name: Sales by category
    query: |
      EVALUATE SUMMARIZECOLUMNS(Sales[Category], "Total", [Total Sales])
      ORDER BY Sales[Category]
    expect:
      columns: [Category, Total]
      row_count: 2
      rows:
        - [Toys, 25.5]
        - {Category: Wheels, Total: 100}
    ordered: true
```

| Key | Meaning |
|---|---|
| `filters` | filters in DAX, for a measure or an expression |
| `expect` | the value; `null` is a blank, never 0; a date is `"2024-01-01"` |
| `min`, `max` | bounds of a number |
| `tolerance`, `relative_tolerance` | how far a number may be, in itself or as a share of what is expected |
| `type` | `number`, `integer`, `text`, `boolean`, `date` or `blank` |
| `ordered` | `false`: the rows in any order |

Without any of them, the test holds when the question runs.

## Rules for the model

```yaml
version: 1
model:
  validate: true                  # formulas, queries, relationships, references; the default
  bpa:                            # Microsoft's best-practice rules, and yours
    default_rules: true
    exclude: ["DAX_*"]
    min_severity: warning
  rules:
    - {kind: naming, scope: measure, pattern: "^[A-Z]"}
    - {kind: required, scope: measure, property: description, where: {hidden: false}}
    - {kind: forbidden_functions, functions: [IFERROR, EARLIER]}
    - {kind: max_expression_length, max: 2000, severity: warning}
usage:
  no_unused_measures: warning
```

| `kind` | Keys |
|---|---|
| `naming` | `scope` (`table`, `column`, `measure`, `hierarchy`, `role`, `expression`), `pattern`, `forbid_pattern`: regular expressions, found anywhere unless written `^…$` |
| `required` | `scope`, `property` (`description`, `format_string`, `display_folder`) |
| `forbidden_functions` | `functions`; `scope` for one kind of formula (`measure`, `calculated_column`, `calculated_table`, `calculation_item`, `row_filter`) |
| `max_expression_length` | `max` |

`validate: {values: true}` calculates each measure as well, for ten seconds at most, and warns of those that give an
error. Under `report`, it calculates the visuals and warns of those that show an error or nothing. Both need the data: a
measure whose table is not loaded is left out.

`where` keeps a rule to some objects: `hidden`, `table: ["Sales*"]`, `name: ["*%"]`. Your own best-practice files go in
`bpa: {rules: [rules/team.json]}`; `include` and `exclude` take rule names with `*`.

## Rules for the report

```yaml
version: 1
report:
  validate: {exclude: [schema], values: true}   # schema, structure, fields, filters, bookmarks
  rules:
    - {kind: max_visuals_per_page, max: 15}
    - {kind: alt_text}
    - {kind: contrast}
```

| `kind` | Holds when | Keys |
|---|---|---|
| `fields_exist`, `bookmarks_valid` | nothing points at what is gone | |
| `max_visuals_per_page`, `max_slicers_per_page` | a page has no more | `max`, `count_hidden` |
| `alt_text` | each visual has a text for screen readers | `exclude_types` |
| `page_size` | pages have one of these sizes | `allowed: [{width, height}]`, `include_tooltips` |
| `theme` | the report has this theme | `custom_theme`, `base_theme`, `forbid_hardcoded_colors` |
| `no_hidden_page_navigation` | no visible button leads to a hidden page | |
| `contrast` | texts and colours are readable on their background (4.5 to 1 for text, 3 to 1 for large text, shapes and series) | `min_text`, `min_large_text`, `min_shapes`, `min_series`, `theme` |
| `grid` | edges fall on a grid | `step` (8), `columns`, `gutter`, `margin`, `tolerance` |
| `gutters` | the spaces between neighbours are the same | `size`, `within`, `tolerance` |
| `equal_heights` | cards of a row have one height | `types`, `tolerance` |
| `explicit_sort` | bars, columns and pies say how they are sorted | `types` |

Any of them takes `pages: ["Overview*"]`.

## Settings

| On the command line | Default | |
|---|---|---|
| `--tests FILE` | `bicraft.tests.yaml`, `.yml` or `.json` next to the project | the list |
| `--format` | `text` | above |
| `--output FILE`, `-o` | none | where the report is written |
| `--fail-on error\|warning` | `error` | `warning`: warnings fail the run too |

Any test takes `id` (made from its name when missing, and shown in the reports as `dax/total-sales`) and `severity`: `error`, `warning` or `info`.
`enabled: false` turns a section off. A word that is not known stops the run, so that a typing mistake never turns a rule off in
silence.

## From an agent

The tool `run_tests` does the same, and takes the list itself instead of a file, to try a rule before writing it. The open file is left
alone.

## Limits

- What a DAX function BIcraft does not compute gives is an error, not a pass.
- Unused columns and tables are not judged; `bicraft-cli unused` lists them.
- `contrast` does not judge a text another visual covers, visuals made by others, nor a chart without data.

Each rule in full, and the shape of each report: [the note for developers](../dev/ci-tests.md).
