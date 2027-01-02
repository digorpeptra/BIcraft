# Groups and bins (New group)

Sources: Microsoft Learn, [Use grouping and binning in Power BI Desktop](https://learn.microsoft.com/en-us/power-bi/create-reports/desktop-grouping-and-binning)
(the dialog, `(groups)` and `(bins)` names, the Other group, bins on numbers and dates); the
TMSL/TMDL column schema on Microsoft Learn (calculated columns, `extendedProperties` of type
`json`). The stored DAX below is BIcraft's own; the `GroupingMetadata` property name and shape
are BIcraft's reading of TMDL folders written by Power BI Desktop; for list groups and bins they
match what Desktop 2.159.1231.0 saved on 2026-11-23 (see "Desktop answers").

## What Desktop does (Learn)

- New group on a column of the Data pane (or Column tools › Data groups) opens the Groups
  dialog: a name, the field, the group type (List or Bin).
- **List**: values are moved from *Ungrouped values* into named groups (*Groups and members*);
  *Include Other group* sends every value no group lists to `Other`. The new field is named
  `<column> (groups)`.
- **Bin**: numbers and dates. A bin size (or, for numbers, a number of bins); dates take a size
  in units. The new field is named `<column> (bins)`. Measures cannot be binned.
- The group is a field of the table: it can be renamed, edited (Edit groups) and used in any
  visual.

## How BIcraft stores a group

A calculated column of the grouped column's table, `summarizeBy: none`, with one `json`
extended property:

```
column 'Product (groups)' =
        SWITCH(
            TRUE,
            ISBLANK('Sales'[Product]), "(Blank)",
            'Sales'[Product] IN {"Bike", "Car"}, "Wheels",
            "Other"
        )
    summarizeBy: none

    extendedProperty GroupingMetadata =
            {
              "version": 0,
              "groupedColumns": [
                {"Column": {"Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": "Product"}}
              ]
            }
```

### List groups (`column.group {kind: "list", groups, other}`)

- One `SWITCH(TRUE, …)` branch per group, in order: `c IN {v1, v2…}`; a group listing a blank
  value adds `ISBLANK(c) ||` to its condition. Values are literals of the column's type (text,
  numbers, `TRUE`/`FALSE`, dates as `DATE(y, m, d)`); texts match without case, as the engine
  compares them, and one value may be in one group only.
- A blank no group lists: a first branch `ISBLANK(c), "(Blank)"`.
- The last argument: `"Other"` (Include Other group), else the column itself (a text column) or
  `c & ""` (other types), so each ungrouped value keeps its own value. The column is text.

### Bins (`column.group {kind: "bin", bin_size | bin_count, unit}`)

Since 2026-11-23 the expressions, unit codes, format strings and design state are the ones Power
BI Desktop 2.159.1231.0 wrote for the bins made in its own Groups dialog (see "Desktop answers").

| Bins | Expression (inside `IF(ISBLANK(c), BLANK(), …)`) | `binSize.unit` | `TimeUnit` | Format string |
|---|---|---|---|---|
| numbers by size `s` | `IF(c >= 0, ROUNDDOWN(c / s, 0) * s, ROUNDUP(c / s, 0) * s)` (toward zero) | 0 | — | — |
| numbers into `n` bins | `VAR __Count = n`, `__Min = MIN(c)`, `__Max = MAX(c)`, `__Size = IF(__Max - __Min > 0, (__Max - __Min) / __Count, 1)`, then `__Min + MIN(INT((c - __Min) / __Size), __Count - 1) * __Size` (the bins follow the data) | no `binningMetadata` | — | — |
| dates into `n` bins | the same on the dates, with `ROUNDDOWN((c - __Min) / __Size, 0)` as the bin number (seen in Desktop 2.160.1151.0) | no `binningMetadata` | — | `General Date` |
| dates by `k` years | `DATE(INT(YEAR(c) / k) * k, 1, 1)` (`DATE(YEAR(c), 1, 1)` for 1) | 4 | 3 | `yyyy` |
| dates by `k` months | `DATE(YEAR(c), 1 + (INT((MONTH(c) - 1) / k) * k), 1)` (each year restarts) | 6 | 2 | `mmmm yyyy` |
| dates by `k` days | `1 + (INT((INT(c) - 1) / k) * k)` (day serial numbers) | 8 | 0 | `Short Date` |
| dates by `k` hours | `(INT((c * 24) / k) * k) / 24` | 9 | 7 | `General Date` |
| dates by `k` minutes | the same with 1440 | 10 | 6 | `General Date` |
| dates by `k` seconds | the same with 86400 | 11 | 5 | `General Date` |

Numbers by size stay whole numbers when the column and `s` are whole, else decimal; a number of
bins is decimal; date bins are date/time. `binningMetadata` is added to `GroupingMetadata` as
`{"binSize": {"value": s, "unit": u}}` (`value` a JSON decimal, `2.0`), except for a number of bins.
The `GroupingDesignState` annotation of a bin holds the grouped column like a list group's, and a
`BinItem` instead of `GroupItems`:

```
{"Version":0,"Sources":[{"Name":"s","Entity":"Sales"}],"GroupedColumns":[<s.Amount>],
 "BinItem":{"Expression":{"Floor":{"Expression":<s.Amount>,"Size":100.0}}}}               numbers by size
 "BinItem":{"Expression":{"Floor":{"Expression":<s.Day>,"Size":2.0,"TimeUnit":2}}}         dates (2 months)
 "BinItem":{"Expression":{"Member":{"Expression":{"Discretize":{"Expression":<s.Qty>,"Count":4}},
                                    "Member":"Min"}}}                                       4 bins
```

`Floor` and `Discretize` are the public `semanticQuery` schema's `QueryFloorExpression` and
`QueryDiscretizeExpression`; `TimeUnit` is its enum (0 day, 2 month, 3 year, 5 second, 6 minute,
7 hour). The `binSize.unit` codes are a separate enum Desktop writes in `GroupingMetadata`; files
BIcraft wrote before 2026-11-23 used 1, 2 and 3 for years, months and days, still read as such.

### Reading a group back

`column.group` with `replace: true` rewrites an existing group column (Edit groups). The snapshot
gives a group column's definition as `group` (`docs/dev/interface.md`): the grouped column and
kind; for a list, the groups and `other` read back from a `SWITCH(TRUE, …)` of the form above;
for bins, the size and unit from `binningMetadata`, a number of bins from the design state's
`Discretize` (or the `binCount` older BIcraft files carry). A list group whose expression has
another form gives its column and kind only.

## Evaluation

The column is an ordinary calculated column: the evaluator computes calculated columns that the
data does not hold (literal partitions, or added after the data was stored) once per row, kept
until the model or data changes (`docs/dev/interface.md`). A structural PBIX save stores the
computed values like any calculated column.

## Desktop answers (2026-11-23, Power BI Desktop 2.159.1231.0, Store edition)

Black box: a PBIP BIcraft wrote (a list group with Other, number bins by size, date bins by
month) opened in Desktop; Desktop's Groups dialog driven through mouse input; the TMDL Desktop
saved read back.

- The three group columns load and compute as BIcraft's preview does; the Data pane and the
  field lists show them with Desktop's group icon.
- **List group.** Edit groups opens on it (name, field, type List, the column's values) but
  lists no group: Desktop reads the groups from the `GroupingDesignState` annotation, not from the
  DAX. After North and South were grouped and OK pressed, Desktop wrote:

  ```
  column 'Region (groups)' =
          SWITCH(TRUE, ISBLANK('Sales'[Region]), "(Blank)",
                 'Sales'[Region] IN {"North", "South"}, "North & South", 'Sales'[Region])
      summarizeBy: none
      extendedProperty GroupingMetadata = {version 0, groupedColumns: [Sales.Region]}  (as BIcraft's)
      annotation SummarizationSetBy = User
      annotation GroupingDesignState = {"Version":0,"Sources":[{"Name":"s","Entity":"Sales"}],
        "GroupedColumns":[{"Column":{"Expression":{"SourceRef":{"Source":"s"}},"Property":"Region"}}],
        "GroupItems":[{"DisplayName":"(Blank)","BlankDefaultPlaceholder":true},
          {"DisplayName":"North & South","Expression":{"In":{"Expressions":[<the column>],
            "Values":[[{"Literal":{"Value":"'North'"}}],[{"Literal":{"Value":"'South'"}}]]}}}]}
  ```

  (condensed here; Desktop's labels are in the UI language, `(Vide)` in French). With Include
  Other group ticked, the last argument is the Other label and the items end with
  `{"DisplayName": "<Other>"}`. Desktop's SWITCH is BIcraft's form (Desktop names a group of
  several values by joining them with ` & `).
- **Since 2026-11-23** `column.group` writes this annotation for a list group (items: the blank
  placeholder, one per group with its values as query literals — `'text'`, `1L`, `1D`, `1M`,
  `true`, `datetime'…'` — and Other when on; the source alias is the table name's first letter
  in lower case, as Desktop's `s` for `Sales`). Text values were seen in this file; whole
  numbers, decimals and dates were seen in Desktop 2.161.851.0's files on 2026-12-18 (see "Group
  data"), in the forms BIcraft writes. A group that lists a blank
  holds it as an explicit member (BIcraft's form since 2026-11-27, below).
- **A blank in a list group** (second session, same day): on a text column with a null row
  (the row loaded, its other columns binned), Desktop's Ungrouped values listed only the
  non-blank values; the blank is never a value a group can take, only the `(Blank)` placeholder
  item the SWITCH sends it to. BIcraft's `values: [null]` (a blank grouped with other values) has
  no Desktop equivalent; its design state is BIcraft's own form (below).
- **Bins (first session).** Edit groups on BIcraft's number bins opened with the type Bin but an
  empty bin type: Desktop did not read BIcraft's `binningMetadata`. Opening Edit groups on the
  date bins showed an empty dialog, after which Desktop reported an error rendering the report.
- **Bins (second session).** A PBIP BIcraft wrote (Sales: Region with a null, Amount, Qty, Day
  as a date) opened in Desktop; New group made, through the dialog driven by input events:
  Amount bins of size 100, Qty in 4 bins (Desktop's dialog proposes `(max - min) / n` as the
  size it shows), Day bins of sizes 1 and 2 in months, 1 and 5 in years, 10 in days, 12 in hours, 15 in minutes
  and 30 in seconds (Desktop offers years, months, days, hours, minutes and seconds for a date column);
  the TMDL Desktop saved read back. The table under "Bins" above is what it wrote. Desktop
  writes no `dataType` on year and month bins (inferred), `dateTime` on the others, and
  `annotation SummarizationSetBy = Automatic` on its bins.
- **Re-check (third session).** A PBIP BIcraft wrote with these forms (Amount bins of 100, Qty
  in 4 bins, Day bins of 2 months and of 12 hours, a list group of North and South with Other)
  opened in Desktop: Edit groups opened on each with its definition filled in — type Bin, bin
  type Bin size and 100; Number of bins and 4 (size 1.25 shown); Bin size, 2 and Months; Bin
  size, 12 and Hours; type List with `North & South` and `Other` under Groups and members and
  East ungrouped. No error was reported drawing the report.

BIcraft's evaluator stores a calculated column's numbers as dates when the column is date/time
(`preview_eval_rows.rs` `as_declared`), as the engine does for Desktop's day and time bins,
whose DAX returns serial numbers. In a column of texts a whole number is its digits, as Power BI Desktop for Report
Server stored `MONTH` and `WEEKNUM` in such columns (black-box: every row of a file it saved).

## Desktop answers (2026-12-01, Power BI Desktop 2.160.1151.0, Store edition)

Black-box checks on a synthetic model BIcraft wrote (a `Sales` table with a `Region` text column
that holds one blank, a `Day` date column and an amount), opened in Desktop's French UI; what
Desktop drew and the PBIP files it saved were read.

- **A blank listed in a list group.** Desktop's Edit groups never finished loading the design
  state BIcraft wrote from 2026-11-27 to 2026-12-01 (the `semanticQuery` null literal among the
  group's `In` values). It opens the form BIcraft now writes: the blank stays its own
  `{"DisplayName": <group>, "BlankDefaultPlaceholder": true}` item, first, named after the group
  that lists it, and the group's item lists only its other values (`In` values without the null;
  a group that lists only the blank has no item of its own). The SWITCH is unchanged
  (`ISBLANK(c) || c IN {…}`). When the dialog is confirmed, Desktop sends the blank back to its
  own placeholder, named in the UI's language (`(Vide)` in French): its dialog has no blank
  member of a group.
- **A number of bins on dates.** Desktop's Groups dialog offers Number of bins on a date column
  too; it showed the data's first and last date and the bin size in days. The column it saved is
  the numbers' `Discretize` form (above) on the dates: `VAR __Count = n`, `__Min`, `__Max`,
  `__Size = IF(__Max - __Min > 0, (__Max - __Min) / __Count, 1)`, a bin number
  `ROUNDDOWN((c - __Min) / __Size, 0)` and the bin `__Min + MIN(__BinNumber, __Count - 1) * __Size`,
  each inside `IF(ISBLANK(c), BLANK(), …)`; a date/time column with format string
  `General Date`, no `binningMetadata`, and a design state `BinItem` of `Discretize` with
  `Member: "Min"`. BIcraft now writes this form for `bin_count` on dates (no unit; a unit is
  refused), so the bins follow the data like the numbers'; this replaces the 2026-11-27 form (a
  fixed size in a calendar unit). BIcraft's Groups dialog offers Number of bins on dates too.
- **Group data in Desktop.** With two bars of a column chart selected (Ctrl+click), the data
  point menu's Group data made a list group of their two category values (named `North & South`,
  with `(Vide)` and the localized Other) in a new column named in the UI's language, even though
  a group column of that column already existed, and added it to the chart's **Legend**
  (`Series`) while the axis kept the grouped column. BIcraft now does the same on a chart that
  shows the column in `Category` with an empty legend (`bound` is `["Series"]`); elsewhere the
  group still takes the column's place (BIcraft's own choice, not observed in Desktop).
  Desktop's field in the legend is a `GroupRef` (`{"GroupRef": {"Expression": {"SourceRef":
  {"Entity": "Sales"}}, "Property": <group column>, "GroupedColumns": [<the grouped column>]}}`);
  BIcraft wrote a plain `Column` of the group column until 2026-12-18, which Desktop also reads
  and draws, and now writes the `GroupRef` (next section).

## Group data (2026-12-18, Power BI Desktop 2.161.851.0, Store edition)

Black box: a PBIP BIcraft wrote (`Product`: Product, Category; `Sales`: Product, Region, a whole
number Qty, a decimal Price, a date Day, a true/false Promo, Amount; `Sales[Product]` related to
`Product[Product]`; column charts by Category, by Qty, by Day and by Promo, a chart by Region with
Category in the legend, a table, a matrix) opened in Desktop's French UI; each step right-clicked
a data point (after Ctrl+clicking the points when there were several) and picked Group data, then
saved; the TMDL and `visual.json` Desktop saved were read. Recorded, with the labels in English,
in `crates/engine/tests/desktop/group_data.json`.

- **Where Desktop offers it.** The data point menu of a chart whose point is of one column (or
  of one column and a group of it the chart shows as a `GroupRef`). It has no Group data on a
  table's row, a matrix's row header or value, a chart's point of two columns (Region on the
  axis and Category in the legend; Category and Product of one table), a chart whose legend shows
  the group column as a plain `Column`, nor on a true/false column (whose Data pane menu has no
  New group either).
- **A new group column.** On a chart that shows no group of the column, Desktop adds a list
  group column named `<column> (groups)` in the UI language, then `<column> (groups) 2` when the
  name is taken (also when a group column of that column exists but is not in the chart). Its
  one group holds the points' values in the order they were selected, named after them joined
  with ` & `; it has the `(Blank)` placeholder and Other, the SWITCH, `GroupingMetadata` and
  design state of the dialog's list groups, and `SummarizationSetBy = Automatic`. Desktop also
  adds an annotation `__PBI_SemanticLinks` to the grouped column, a list of
  `{"LinkTarget": {"TableName", "TableItemName": <group column>, "ObjectType": 4}, "LinkType":
  "UsedInGroup"}` (BIcraft does not write it; Desktop reads groups without it).
- **The chart.** The axis keeps the column, and the legend (`Series`) gets the group as a
  `GroupRef` whose `GroupedColumns` lists the column; its `queryRef` is `Table.<group column>`,
  as a column's.
- **On a chart that shows a group of the column** (its `GroupRef` legend), Group data joins that
  group column: one more group of the points' values (before Other), those values leaving the
  groups that listed them (a group left empty goes: Books, alone in group `Books`, Ctrl+clicked
  with Gear made `Books & Gear` and no `Books`); the chart is left as it is.
- **On a chart by a group column** (the column on the axis): a new group of the group column,
  `<group column> (groups)`, whose `GroupingMetadata` lists the group column: a group of groups.
- **Literals.** A whole number column: `IN {1, 3}` in the DAX and `1L` in the design state; a
  decimal (the Groups dialog's List on Price): `IN {1.5, 3.25}` and `1.5D`; a date:
  `IN {DATE(2026, 1, 5), DATE(2026, 2, 10)}` and `datetime'2026-01-05T00:00:00'`. These are the
  forms BIcraft writes. Desktop named the group of two dates with each date as a long date text
  in the machine's time zone; BIcraft keeps its own day form (`2026-01-05 & 2026-02-10`), which
  does not depend on the machine.

**BIcraft since 2026-12-18.** `visual.group_points` follows these rules: it joins the group column
the visual shows as a `GroupRef` of the points' column, else adds `<column> (groups)`, `… 2`, …;
it shows a new group in an empty legend as a `GroupRef` (in the column's place elsewhere,
BIcraft's own choice), also when the visual shows the column as a level of a hierarchy (since
2026-12-23; not observed in Desktop); it refuses tables, matrices, points of two columns and true/false columns,
and the menu has no Group data on a table or a matrix. The snapshot lists a `GroupRef` field as
its group column (`kind: column`, with `grouped`: the column it groups), and the viewer evaluates
it as that column. `column.group` writes `SummarizationSetBy = Automatic`. `column.group` still
makes list groups of true/false columns: BIcraft's own, which Desktop computes but offers no way to
make or edit. A rename of the group column (or of its table) follows into the
`GroupRef`: its `Property`, and its `queryRef` with the formatting that names it (since 2026-12-23).
