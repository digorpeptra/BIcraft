# The Desktop session

Everything that waits for Power BI Desktop, in one sitting on Windows: **three openings**,
ten grids to paste, some twenty things to look at. About an hour (estimated). It was done on
2026-12-28 ([what it said](#done-on-2026-12-28)) and again on 2026-12-29 ([what it said](#done-on-2026-12-29)) for 0.16.0,
and in part on 2027-01-01 ([what it said](#done-on-2027-01-01)) before 0.16.3.

The files are synthetic. A command writes them, with the `bicraft-cli` that is to be released.
They are not committed, and neither is anything Desktop saves or says
([interoperability.md](interoperability.md#black-box-testing)).

## Done on 2027-01-01

Power BI Desktop 2.161.851.0, in French, on Windows; files made by d67e91121, then with the corrections below. Questions were
asked through the public client on Desktop's local port, not pasted in its DAX query view.

**BIcraft's own visuals: every page opens and every visual draws**: coffee, city-air, marathon, museum, annual-letter
and Inspiration in French and English, the examples of motifs, patterns, icons, stories and shapes, and a map, a ring with
small multiples and with a second circle, a line with an event and 50,000 points. A report with the packages of 0.16.0 draws after
`report.update_visuals`. Motifs, patterns and icons saved by Desktop and read again by BIcraft are the same report.
Two identities for a whole report (Comic, Night) draw as here; saved by Desktop, the report goes back to Plain. With `report.turn_for_desktop`, the pages of
Inspiration and all our visuals read from right to left.
A click filters the page, a slicer filters the visuals, the format pane lists every card, colours by name stay with their name under a slicer.

| Entry | Seen |
|---|---|
| [G1490](../gaps-open.md#g1490-the-reports-base-theme-changes-bicrafts-own-visuals-in-power-bi-desktop-over-the-identity-2027-01-01) | the base theme changed our visuals over the identity (legend, gridlines, label colours): corrected, and seen right; without an identity it still does |
| [G1491](../history/gaps-done.md#g1491-bicrafts-visuals-do-not-say-in-power-bi-desktop-that-rows-are-missing-past-30000-2027-01-01-closed-2027-01-01) | past 30,000 rows the visuals did not say that rows are missing: corrected, and seen right |
| [G1492](../history/gaps-done.md#g1492-a-second-click-on-a-part-that-holds-others-does-not-clear-the-selection-2027-01-01-closed-2027-01-01) | a second click on an inner part of a ring did not clear: corrected, and seen right |
| [G1493](../gaps-open.md#g1493-small-differences-of-the-showcase-reports-in-power-bi-desktop-2027-01-01) | text boxes too low, and other small things of the showcase reports |
| [G114](../gaps-open.md#g114-bicrafts-look-left-2026-11-24), [G1500](../gaps-open.md#g1500-a-page-given-a-colour-is-lighter-in-power-bi-desktop-2027-01-01) | a dark theme leaves the page light there; a page given a colour alone is lighter |
| Corrected | a colour given to one value of a visual with several category columns; the order of equal nodes of a Sankey; the accent bar and the bold of a card; the needle over the "%" of a gauge |

**Figures**

| Entry | As ours | To correct |
|---|---|---|
| [G1487](../history/gaps-done.md#g1487-a-filter-on-pairs-of-columns-of-two-tables-is-undone-by-allselected-of-one-of-them-where-the-query-has-groups-2027-01-01-closed-2027-01-01) | `ALLSELECTED()`, running totals over `ALL` and `TOTALYTD` | **`ALLSELECTED(table)` under pairs of two tables; days of pairs not kept** |
| [G584](../gaps-open.md#g584-every-dax-function-at-its-edges-what-only-desktop-can-settle-2026-12-24), [G442](../gaps-open.md#g442-dax-functions-still-refused-2026-12-23) | most of both lists | twelve edges and twelve functions, each with its value |
| [G1056](../history/gaps-done.md#g1056-the-type-of-coalesce-divide-and-lookupvalue-of-two-number-types-2026-12-28-closed-2027-01-01), [G1166](../gaps-open.md#g1166-the-comparison-with-other-engines-prepared-to-be-published-2026-12-29) | 5 and 7; three sums | one type for an expression; the sum of halves of amounts |
| [G545](../history/gaps-done.md#g545-two-readings-of-the-all-functions-not-observed-2026-12-24-closed-2027-01-01), [G571](../gaps-open.md#g571-time-functions-what-only-desktop-can-settle-2026-12-24), [G1053](../history/gaps-done.md#g1053-roles-and-rows-without-a-match-the-questions-for-desktop-2026-12-28-closed-2027-01-01) | the filter over two tables; starts with a time | a list by `ALLSELECTED` of two columns; three year ends; a blank family under a role |
| [G286](../gaps-open.md#g286-whole-numbers-past-253-are-doubles-in-queries-2026-12-23) | five of six | (a sum past 64 bits goes round there: kept as ours) |
| [G592](../gaps-open.md#g592-calculation-groups-everywhere-what-is-left-2026-12-24), [G1062](../gaps-open.md#g1062-what-allselected-goes-back-to-when-it-is-another-calculation-item-2026-12-29) | all that was asked | |
| [G404](../history/gaps-done.md#g404-a-querys-own-tables-what-is-left-2026-12-23-closed-2027-01-01), [G526](../history/gaps-done.md#g526-everyday-measures-against-another-engine-2026-12-24-closed-2027-01-01), [G956](../history/gaps-done.md#g956-the-stored-verdicts-and-the-public-pages-asked-of-the-plan-by-blocks-what-is-left-2026-12-28-closed-2027-01-01) | all: closed | |

**Not done**: high contrast and the animation setting (Windows settings were left alone), three forms of
[G592](../gaps-open.md#g592-calculation-groups-everywhere-what-is-left-2026-12-24), the other lines of the sittings.

## Done on 2026-12-29

Power BI Desktop 2.161.851.0, in French, on Windows; the files of `lead-merge-1225c` at 3e4442dbd.

**The files: yes.** The project, the large file and the file with blocks of both programs open without a message and have
their values. The project and the large file were refreshed from the ribbon (24 and 2 partitions), saved, closed and
opened again: the 44 questions of the project and the seven values of the large file have the same answers each time, and
BIcraft reads the same values in what Desktop saved. Beside BIcraft, only what is known differs: G820, G772, how NaN is
written (G584).

**BIcraft's own visuals: yes.** The seventeen draw at 246 x 170 px under Desktop's subtitle: the calendar has its year, the
dumbbell its three items of three. The wheel scrolls the bullet, the dumbbell, the box plot and the gauge (small multiples),
and the line under each follows. Four small points, none of which holds the release, are in
[G1016](../history/gaps-done.md#g1016-bicrafts-own-visuals-in-small-places-2026-12-28-closed-2027-01-01). High contrast was not seen: Desktop takes it
from Windows, whose settings were left alone.

**Figures that may be wrong**, asked of synthetic models; BIcraft at a46560462. The figures, the questions and the rules are in each entry.

| Entry | As ours | To correct |
|---|---|---|
| [G986](../history/gaps-done.md#g986-filters-windows-and-roles-the-next-questions-for-desktop-2026-12-28-closed-2026-12-31) | 5, 6, 7 | **10**: last year in a matrix of years and months has values on an ordinary calendar, and ours is an error; 1, 2: pairs across a bridge; 3 and the calculated table of 4: `ALLSELECTED`; 8: `MATCHBY` over added columns; **9: a table of two columns with conditional formatting draws every pair, 12 for 4** |
| [G1130](../history/gaps-done.md#g1130-the-totals-of-a-visual-filtered-by-a-measure-what-is-left-2026-12-29-closed-2026-12-31) | the totals and subtotals, as corrected | a share by `ALLSELECTED()` in the rows; a matrix with columns, whose filter is on the groups of the rows and not on the cells |
| [G1053](../history/gaps-done.md#g1053-roles-and-rows-without-a-match-the-questions-for-desktop-2026-12-28-closed-2027-01-01) | the four of roles | `ALLSELECTED` of a column in an iterator: 5 everywhere |
| [G934](../history/gaps-done.md#g934-under-a-role-that-hides-a-blank-member-a-list-held-in-a-variable-filters-otherwise-than-the-same-list-written-in-place-2026-12-28-closed-2026-12-31) | yes | |
| [G1081](../history/gaps-done.md#g1081-object-level-security-the-questions-for-desktop-2026-12-29-closed-2026-12-29) | 1, 2, 4, 5, 6 | 3: a hidden column defined again is refused |
| [G1062](../gaps-open.md#g1062-what-allselected-goes-back-to-when-it-is-another-calculation-item-2026-12-29) | 1, 6 | 2, 3, 4, 5. **`ALLSELECTED()` keeps the filters that a `CALCULATE` around the measure has set**: true without a calculation item, in an ordinary share of the total under last year's |
| [G942](../history/gaps-done.md#g942-what-only-power-bi-desktop-can-say-of-the-answers-of-the-engine-2026-12-28-closed-2026-12-31) | 5 | 3, 4, 6, 7, 12 |
| [G1007](../history/gaps-done.md#g1007-where-a-window-stands-when-the-filters-of-another-table-hide-the-cells-value-2026-12-28-closed-2026-12-29) | | 1 in the cell of 2, not a blank |
| [G1134](../gaps-open.md#g1134-a-filter-that-could-not-be-read-or-applied-what-is-left-2026-12-29) | a filter on a missing column | the root of a decomposition tree filtered by a measure |

**Beside these**, P2 and P3:

| Entry | As ours | To correct |
|---|---|---|
| [G1106](../gaps-open.md#g1106-the-files-bicraft-writes-opened-by-other-programs-2026-12-29) | 21 workbooks of 23 open in Excel | **a number format with more than some 120 characters of text: Excel does not open the file** |
| [G988](../history/gaps-done.md#g988-numbers-moments-and-filters-what-the-next-desktop-session-is-to-tell-2026-12-28-closed-2026-12-29) | 1 to 5, 7 | 6, 8, 9; 10 goes round there |
| [G1038](../gaps-open.md#g1038-a-second-reading-of-the-plan-by-blocks-what-it-found-and-what-is-left-2026-12-28) | `TOTALYTD` in an iterator, `DATEDIFF` of a blank | `TRUE()` and `FALSE()` as an order in `TOPN` and `CONCATENATEX`; `GENERATESERIES(TRUE(), …)` |
| [G1042](../gaps-open.md#g1042-what-only-power-bi-desktop-a-workspace-or-a-real-source-can-say-outside-measures-2026-12-28) | 1 but for two, 2, 5 in a table | 1: `-"a"` and `1 and true`; 3: metadata kept |
| [G1086](../gaps-open.md#g1086-no-visual-is-an-empty-box-without-a-word-what-is-left-2026-12-29) | | an infinite value is written, and its total is not 0 |

**Two of BIcraft's `.bim` files made into a PBIX**, found on the way and not entered as gaps:

- A `.bim` without `defaultPowerBIDataSourceVersion` becomes a PBIX that Desktop opens with its values, and **whose tables of Power Query all go when it is refreshed** ("Vous n'avez pas encore chargé de données"). The same file with `"powerBI_V3"` is refreshed as it should. A model that BIcraft creates has it; the conversion should add it, or say so.
- A `.bim` with an empty `"roles": []` or `"relationships": []` cannot be saved as a PBIX ("property `roles` changed"); without the empty list it can.

**Not done**: high contrast; the members of a decomposition tree under a filter; of G1042, 4 and 6 to 13, which need a source, an export or a service; Desktop's own load of `#nan`.

## Done on 2026-12-28

Power BI Desktop 2.161.851.0, in French, on Windows; the files of `lead-merge-1225c` at 839eba0c0.

**The files.** The three open without a message, are refreshed with the same values, and those saved
there are read by BIcraft with the same values. Nothing was published to the service.

**The questions**, 52 of them: 26 as BIcraft, 26 not. Each answer is in its gap.

| | As BIcraft | Not as BIcraft |
|---|---|---|
| Before the release | G742 (six), G771 in `CALCULATE`, the categories of G893, G924 with `ALLSELECTED`, G822, G907, G778 by a query, G869 | G771 (pairs), G893 (grades), G924, G892, G871 (two), G820, G888, G914, G967 |
| Under a role | the rows seen, the days of G742 | G901 (two), G872 (two), G742 (`USERELATIONSHIP` is refused) |
| The large file | its seven values | |
| Good to have | `AVERAGE` of G560, G611, three of G584, two of G571, G526, G841 (two) | `AVERAGEX` of G560, G656, G545, two of G584, G571 (days with holes), G772, G442, G516 (three) |

**Followed**: of the right-hand column, G771, G893, G924, G892, G888, G967, G901, G872, G742 and G571, and the four of the last table below; of
what was looked at, V4, V5 and V7. Their answers are asked of every way of the engine by `crates/engine/tests/documented/desktop.json`, and the "BIcraft" columns here say what it gave before
([the rules](../formats/dax-functions.md#filters-windows-and-roles-as-desktop-answers-2026-12-28); [the next questions](../history/gaps-done.md#g986-filters-windows-and-roles-the-next-questions-for-desktop-2026-12-28-closed-2026-12-31)).

**What was looked at**, 17 points: as expected but V4 (no blank grade, G778), V5 and V7 (a blank passes
the filter, G355) and V8 (a total gone round, G820). `publish-2` was not done, and `app-first` was tried in
`bicraft-cli view` alone: the page is there, its values are not always
([G985](../history/gaps-done.md#g985-a-page-read-without-a-second-click-is-kept-without-its-values-2026-12-28-closed-2026-12-28), corrected since).
On **Own visuals** the seventeen draw. In visuals that low, the calendar has no room for its year and the
dumbbell shows one item of three: Desktop writes a subtitle by itself, which takes height. Corrected since, not seen
there again ([G1016](../history/gaps-done.md#g1016-bicrafts-own-visuals-in-small-places-2026-12-28-closed-2027-01-01)).

**The page Under a role** cannot be exported as written: one of its measures is refused under the role, so
the whole table is. Its questions were asked one by one on a connection with the role.

**Asked besides**, on the models of `crates/engine/tests/documented/`:

| Question | Desktop | BIcraft |
|---|---|---|
| `panel.bim`: `SUMMARIZECOLUMNS` of `Answers[Channel]` and `Panel[Label]`, under `TREATAS` of the pairs (web, p0) and (phone, p1) | the two pairs, 2 and 2 | four rows: web p1 1 and phone p0 1 too |
| `shop.bim`: `[Total]` under `ALLSELECTED()`, then under `ALLSELECTED(Cal[Year])`, in a `CALCULATETABLE` filtered by `Town[Land] = "FR"` and `Sales[Qty] > 1` | 136.5 twice | 419.5, then 136.5 |
| `shop.bim`: `WINDOW(1, ABS, -1, ABS, ALL(Town[Land]), ORDERBY(Town[Land]), KEEP)`, rows counted | 4, as with `DEFAULT` | `KEEP` refused; 4 with `DEFAULT` |
| `money.bim`: `RANK(DENSE, Sale, ORDERBY(Sale[Qty]), MATCHBY(Sale[P]))`, two rows having the same `P` | refused: rows that `MATCHBY` does not tell apart | blank, 1, blank |

And: chunks of other sizes than ours ([G852](../gaps-open.md#g852-a-file-opened-cold-what-is-left-2026-12-26)), the
queries of Combine files (G67) and a page of format options (G151) are accepted.

## Before

1. In the repository, with a new folder outside it:

   `cargo xtask desktop-session make DIR`

   Add `--bin PATH` to try the `bicraft-cli` of a release archive.
2. The command asks BIcraft every question. A line that says *BIcraft answers … now* means the
   engine changed since this page: read it before going on.
3. Open `DIR/answers.txt`, the form. Write Desktop's version in it (File, About).

| In `DIR` | What it is |
|---|---|
| `1-questions/` | the project: small tables, four pages, the questions as query tabs |
| `2-large.pbix` | 1,000,000 rows that hardly compress, some 60 MB |
| `queries/` | the same questions as text, to paste |
| `answers.txt` | the form to fill in |

**Copy** below is the button of the results grid. Paste under the heading of the same name in the
form, headers included. If a query is refused, copy the error instead: it is an answer.

## Opening 1: the project

Open `1-questions/Questions.pbip`.

- [ ] It opens without a message, and tables have values at once. → `open-1`
- [ ] Page **Blank members**: V1 to V4. → `G742-V1` … `G778-V4`
- [ ] Page **Filters and errors**: V5 to V10. → `G355-V5` … `G334-V9`
- [ ] Page **Own visuals**: each one draws something. → `own`

Then the DAX query view. The tabs are there; if not, paste them from `queries/`.

- [ ] Tab **Before the release**: Run, Copy, paste.
- [ ] Tabs **G924-window**, **G820**, **G869**, **G888**, **G914**, **G967**: the same, one by one. Each is
  alone since it may be refused, or changes what stands beside it. **G888** has headers and no row.
- [ ] Tab **Good to have**: the same.

If one of the two long tabs is refused, the error says which line. Copy that line's question into
the form as a note (`#`), delete the line, run again.

Back in the report view:

- [ ] Modeling, View as, **Reader**. Page **Under a role**: More options, Export data. Open the
  `.csv` as text, paste it under **Under the role Reader**. Stop viewing.
- [ ] Home, Refresh. → `refresh-1`

Close **without saving**.

## Opening 2: the large file

Open `2-large.pbix`.

- [ ] No message, two cards and, on the second page, a chart. → `open-2`
- [ ] DAX query view: paste `queries/Large file.dax`, Run, Copy, paste under **Large file**.
- [ ] New measure, `Check = 1`. Save as `2-large-desktop.pbix`, in `DIR`.
- [ ] Home, Refresh. → `refresh-2`
- [ ] Good to have: Publish, open it in the service. → `publish-2`

Close **without saving** again.

## Opening 3: blocks of both programs in one file

1. `cargo xtask desktop-session again DIR` adds a table to the file Desktop saved, and writes
   `3-both.pbix`.
2. - [ ] Open it, page **Both**: the two cards show the same number. → `open-3`

## BIcraft itself, on Windows

- [ ] Open `2-large.pbix` in the app, go to the second page, close, open it again: that page and
  its values are there at once. → `app-first`

## The answers

`cargo xtask desktop-session check DIR`

It compares each answer with BIcraft's and says what it means: `=` as BIcraft, `≠` not, `?` not
answered. It also reads the file Desktop saved and compares its values. The last line counts what
is left before the release. Then, for each gap: close it, or write the answer in it with Desktop's
version.

## What each result means for the release

- **`open-1`, `open-2` or `open-3` is "no"**: no release. The new blocks are refused
  ([G950](../history/gaps-done.md#g950-blocks-that-say-their-checksum-and-blocks-read-at-once-to-be-opened-in-desktop-2026-12-28-closed-2027-01-01)).
  Turn off `says_sums` in `datamodel.rs`, make the files again, open; then `EVEN_FROM` in
  `enc_lz77.rs`. One of the two is the cause, or neither. The questions can still be asked: after
  a Refresh the project has its rows.
- **`refresh-…` is "no"** and the file opened: the tables or their queries, not the blocks.
- **The large file has other values**: no release. `lines` to `last-text` are the data, read
  wrong. `G907-…` alone is the count of new customers.
- **A question has another answer**: the figures change, not the file. P1 gaps (G771, G893, G901)
  are corrected before the release, the others can be told in its notes.
- **`app-first` is "no"**: see G936; `BICRAFT_LAST_STATE=off` turns it off.

## What is asked, and why

**Must be seen before the release**

- Files: G950 and G17 (blocks with a checksum, blocks read at once, in a `.pbix` and in a
  project's `cache.abf`), G50 (blocks of both programs in one file), G852 (the file is written so).
- P1, two answers in BIcraft: G771 (pairs across a many-to-many relationship), G893 (rows of a
  one-to-one table as filters), G901 (values of a column under a role).
- Figures in a usual report: G742 (blank member of an inactive relationship), G778 (blank member
  of a partner), G872 (blank category under a role), G924 (a window without a relation),
  G892 (`ALLEXCEPT` and a blank).
- Corrected without having been seen: G822 (year to date a year before), G869 (a renamed column),
  G907 (new customers).
- Small, asked on the way: G820, G871, G888, G914, G967.
- On Windows, without Desktop: G936, G951.

**Good to have**

- G355 (a filter that a blank passes), G597 (an error in a visual), G334 (the end of a bar's axis).
- G516 and G841 (numbers and dates of five cultures).
- G526, G545, G560, G571, G584, G611, G656, G772, G442: one question or a few each, those a report
  meets most.
- BIcraft's nineteen visuals: the versions of seventeen changed since they were last opened there (G105,
  G109, G117, G118, G377), and BIcraft Map and BIcraft Ring never were (G1263, G1287).

**Can wait, and is not in the files**

- G908: the plan by blocks was off that day; it answers everybody since.
- What needs a pointer, a measured picture or a saved format: labels inside bars (G334, cases 2
  and 3), automatic units with a dynamic format (G345), tooltips (G332), small charts (G315), right
  to left (G256, G274), high contrast.
- Files of rarer kinds: merged projects (G486), raised versions (G508, G588), a refresh policy
  (G590), repaired groups (G645), archives and PDF queries (G714, G440), names (G674), broken
  models (G681), redacted copies (G876), chunks of other sizes than ours (G852).
- Calculation groups' selection expressions (G592), date literals (G585), the rest of the 840 open
  cases (G584), of the time functions (G571) and of the functions refused (G442).
- What needs a real source or the service: G10, G68, G69, G106, G130, G482, G612, G978.

## Without the clipboard

The maintainers' scripts can ask the questions too, each by itself, so that one refused does not
take the others with it: `launch.ps1` on the project, then `replay.ps1 -Queries DIR/replay.json
-Out DIR/replayed.json` (both in `oracles/interaction-oracle`, not in the public repository).
`check` reads `replayed.json` for what the form leaves empty. The table under a role, the large
file and what is looked at stay by hand.
