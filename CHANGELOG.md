# Changelog

Notable changes to BIcraft, by release. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/) (BIcraft is pre-1.0: a minor version may change
behaviour). Day-by-day detail is in the progress log,
[docs/history/roadmap-log.md](docs/history/roadmap-log.md); open shortfalls are in
[docs/gaps.md](docs/gaps.md). Every figure here is BIcraft's own, measured on its own synthetic
files.

## [Unreleased]

### Added

- **Zones coloured by thresholds in BIcraft Scatter+.** Up to four thresholds on each axis, each a value, the average, the median, a percentile or a measure, cut the chart in zones: from bad to good, from pale to strong,
  or one that stands out, each with its name and its share of the points. The points may take the colour of their zone; click a zone's name to select them. Every point stays readable over its zone, light or dark, and a zone is
  told by its name and its lines, not by its colour alone. BIcraft Line / Area+ takes zones too, between two values or two dates. Without the setting both draw as before
  ([docs/visuals.md](docs/visuals.md#bicraft-scatter), G1301). Not opened in Power BI Desktop yet.
- **Any page reads on a phone, without preparing it.** A page without a mobile layout is laid out again by itself in one column: the first figure in large, the small ones side by side, each chart as high as it needs, on the report's own colours. Nothing is written in the file, a layout made by the author is shown in its place, and the page as on the computer is one touch away.
  Touch a visual and it opens over the whole screen: slide a finger along it to read each value in large above the drawing, beside the other line when it has one, show it as a table, drill. The arrow, a swipe from the edge or the browser's back button give the page again where you were.
  Turn the phone and the drawing takes the width, its value at its side ([docs/desktop.md](docs/desktop.md#a-page-laid-out-again-for-a-phone-2026-12-30), G1283).
- **A report filtered with the thumb, on a phone.** Under the first figure, a row of pills one slides sideways: each filter in use with its value and a cross, then those you may set. A touch opens a sheet from the foot of the screen, with what fits each filter: month, quarter, year or free dates, a search and pills for names, switches for a few values, a slider for numbers.
  While you choose, the wide button already says the page's first figure ("See 802 K€"), and the page changes when you touch it. A bar under the thumb holds the pages, the filters with how many are in use, and Share. Months under a chart lie flat, one in two or three, instead of standing upright.
  What the author hid or locked stays so ([docs/desktop.md](docs/desktop.md#the-filters-under-the-thumb-2026-12-31), G1293).
- **From one report of a server to another, on a phone.** A **Reports** button under the thumb opens a home: the reports you may open and no other, each with when its data was read and a small picture of its page made with your own rights. Pinned ones come first, then the last you opened, and there is a search past seven.
  A touch opens one in the same page. The phone's own back brings you to the home again, and each report opens where you had left it, slicers included. Turning the phone keeps your place in the list. A server where nobody has opened anything yet starts on that home instead of "Nothing open".
  Somebody with other rights is told nothing of your reports, by the list or by the address, and an embedded report never shows it ([docs/desktop.md](docs/desktop.md#the-reports-of-a-server-2026-12-31), G1311).
- **A served report read on a phone.** In a window narrower than 600 points nothing is drawn on anything else any more: one bar with the filters, the bookmarks and Fit width, and one menu for the rest (exports, theme, download, who you are, Sign out).
  A page with a mobile layout opens on it by itself; two fingers bring it nearer, a finger moves it, two taps bring it near and back, a swipe turns the page. The filters, the bookmarks and the values of a slicer open in sheets made for a thumb.
  On its side, the phone leaves the page all its height but one line, and turning it keeps the page, what you picked and where you were. In the editor of a window that narrow, the bars no longer overlap either ([docs/desktop.md](docs/desktop.md#on-a-phone-2026-12-30), G1281).
- **The parts of a BIcraft visual exactly where you want them**, in all nineteen. Its title (with a line under it now), its legend, its chart, the room of its axes and its notice each have a zone: by itself as before, or at a side, with a size in percent or pixels, an alignment and a margin, or placed freely, over the chart if you ask.
  By numbers in the Format pane, or by hand: Format › Lay out by hand shows the zones on the page, moved and sized with the mouse, a finger or the arrows, snapping to one another; one gesture is one undo. Same chart zone gives the charts selected the same edges, so that their axes line up, and Same zones as copies a layout.
  What has no room is said, not cut. Without a setting every visual draws as before (`zones.*`, [docs/formats/visual-zones.md](docs/formats/visual-zones.md), G1273). Not opened in Power BI Desktop yet.
- **One style of your own for all the BIcraft visuals of a report, in one click.** Design › Visual identity: Press, Poster, Soft, Comic, Night, or the plain look, which stays the default and draws as before. Or your own, setting by setting in the Format pane of a visual, then kept as an identity: gradient, hatched, dotted, lined or brick fills;
  outline, soft or hard shadow; bars rounded from none to a full half circle by one slider, at one end or both, or slanted; the font, weight, size, spacing and capitals of the title, the values and the names; coloured ground or a card with rounded corners, outline and shadow over a coloured page, paper grain, rule, gridlines and axis; and the largest, the smallest, the last or a named item in a colour of its own.
  A visual added later has it by itself, one undo takes it back, a small file carries it to another report. The values stay exact in every shape, the texts keep a contrast of 4.5:1, high contrast wins. Power BI's own visuals take what a report theme has: colours, fonts, background
  (`identity.*`, [docs/formats/visual-identity.md](docs/formats/visual-identity.md), G1265). Not opened in Power BI Desktop yet.
- **Macros: do it once, play it again, without writing code.** View › Macros › Record macro notes what you do; Stop shows the steps in sentences. Play them on this report or another: give every table the same look, add the same
  five measures, set the house's colours and pages. A step runs on the selected visual, on each visual of a type, or on each table whose name matches, and the macro asks which column or measure takes the place of the recorded one. A preview says what
  would change; a run is one step of Undo, all or nothing. A macro is a readable file you can send; it holds no command that reads files, reaches a source or changes a role. Three come with BIcraft. In the window, the browser, the command
  line and for agents (`macro.*`, [docs/macros.md](docs/macros.md), G1229).
- **What happened that day, on the chart** (BIcraft Line / Area+): a price rise, a campaign, an outage, each a thin line under a mark at its date, or a band when it lasts, with its title. Right-click the curve and choose "Add an event", or show a table you already have with "Events from a table".
  Events close together are one mark with their number; the pointer, the keyboard and a screen reader tell them, and a link opens. The report's filters and the model's roles apply to them. A report without events draws as before (G1241).
- **BIcraft Map**, a map of our own, the eighteenth of BIcraft's visuals, with its style as a setting: bubbles on a pale land, flows that turn from one colour to another between two places, countries or regions in five shades, or the density of thousands of points.
  Places are found by name in seven languages, by code, or by latitude and longitude; those that are not found are counted and named. Zoom with the wheel, two fingers, the keyboard or its buttons, and go back to the whole. A flow from Tokyo to Los Angeles crosses the Pacific.
  It works in Power BI too and asks for no internet access, no key and no map service: the outlines are inside it (about 0.8 MB) ([docs/visuals.md](docs/visuals.md#bicraft-map), G1263).
  The Inspiration report has a page for it, with four maps to copy: flows between suppliers and workshops, orders by country, shops as bubbles and the flows on a globe ([its page](docs/inspiration.md#mapplus), G1220).
- **BIcraft Ring**, the nineteenth of BIcraft's visuals: the parts of a whole as a ring or, without its hole, a pie. Gaps and round ends, the names and shares beside the ring, in the parts or in the legend, the total or the largest share in the middle,
  the largest part first and the smallest together past a number you choose. In a narrow place the names go to the legend by themselves. It works in Power BI too ([docs/visuals.md](docs/visuals.md#bicraft-ring), G1287).
- **A visual identity on maps and shares**: BIcraft Map takes the title, the fonts, the ground, the outlines, the colours, patterns on its coloured countries and the place that stands out; BIcraft Ring takes them all. A slanted bar now ends at its value with its tip, a text is measured with
  its own font so that none is cut at the edge, and the value under a fall no longer touches the name below it (G1265).
- **The world as you want to see it** (BIcraft Map): put Europe and Africa, the Americas, Asia and the Pacific, your data or any longitude in the middle; and choose the familiar map, one where areas are compared fairly, a balanced one, or a globe you turn with the mouse or the arrows.
  Bubbles, flows, coloured areas and density work on each. When countries are coloured on the familiar map, which makes the northern ones look too large, the Format pane offers the fair one in one click (G1279).
- **Thousands of points on a map, in three drawings** (BIcraft Map, Density): the world in small tiles that are the land itself, dots that never touch, or a smooth halo cut at the coasts. The tiles and the dots keep their size on the screen at every zoom, and no value is lost: a point just off a coast goes to the nearest tile, a small island keeps one.
  The colours are your choice in all three: the map's colour from pale to dark, two colours of the theme, yellow to red, a scale safe for color blindness, or your own for the lowest, the middle and the highest value, continuous or in 2 to 9 steps, over a land of the colour you want ([docs/visuals.md](docs/visuals.md#bicraft-map), G1279).
- **A heat grid in one step**: two columns and a measure give a matrix coloured by its values, its cells of equal size over the whole visual, without totals.
  In the Visualizations pane (Heat grid), by a right click on a table, a matrix or a chart of three fields (Turn into a heat grid), and for scripts and agents (`visual.heat_grid`).
  One colour, or two around 0 when the values have both signs; blank cells stay empty; the figures keep a contrast of 4.5:1. Days, months and hours written as texts follow the calendar, and what that changes in the model is said (G1231).
- **A report turns its pages by itself on a wall screen**: View › Play pages, Ctrl+Shift+F, `bicraft FILE --play 20s`, `bicraft-cli view FILE --play 20s`, or `?play=20s` on the address of a served or embedded report. The report alone, full screen where the system lets it, its pages in a loop, each for the time chosen (5 s to 1 h);
  hidden, tooltip and drillthrough pages never. A click, a key or a touch pauses, Space or a minute without anything goes on, the arrows turn the page, Escape ends. New figures come on the page shown, a lost connection is said and tried again, and the screen stays on meanwhile. In the desktop app and the browser app
  ([docs/desktop.md](docs/desktop.md#pages-that-turn-by-themselves-2026-12-30)) (G1233).

### No saved work is lost

- **What another program saves just before, during or just after a save of BIcraft's is never written over without a word.** A save looked at the file a moment too early, seconds for a large `.pbix`, and noted it a moment too late: what Git, Power BI Desktop, a cloud folder or another BIcraft saved in between was taken for its own, and lost at the next save.
  Now the save is refused and says why, on a project, a `.pbix` and a `model.bim`; a file changed within the same size and time, as on a disk that counts in steps of two seconds, is seen too, and two containers or two users on one volume wait for each other (G1299).
- **After a crash, your edits come beside what others saved since.** Edits of a file that changed meanwhile were listed and could not be recovered; those kept as a whole copy took the place of the others' work, which the next save removed. Both are put together, and what both changed is said (G504).
- **You choose whose version stays** when another program and you changed the same measure or visual: Keep mine or Take theirs in the window, and thing by thing for scripts and agents (`file.take_changes {keep}`); the rest of its changes comes in (G684).
- A report with two pages or visuals whose names a Mac keeps in one folder could not be saved until its files were edited by hand: Analyze › Repair report gives one another name (G840). A report whose groups BIcraft 0.9.0 saved wrongly says so when it is opened (G645).
- A redacted copy of a project is written whole or not at all. A project whose table was renamed no longer asks for a refresh when it is opened again (G1051), and a command that changes nothing no longer asks you to save (G478).

### Fixed: figures that were wrong, or shown without a warning

- Power Query, Replace values in a text column: looking for a number in a null cell gave the null without a word on a table of many rows, where the same step on a small one gives an error; it gives the error on both (G1044).
- A measure that chooses between numbers of two types gives one type, whichever it takes, as Power BI does: `IF([Units] = 5, 2, [Amount]) / 7` is 0.2857 in every row, card, total and export, where a row that took the whole number showed 0.285714. So for `SWITCH`, `IFERROR`,
  `COALESCE` and `DIVIDE` with a whole number in place of an amount, `SELECTEDVALUE` with another result, `MINX` and `MAXX`, variables, calculation items and visual calculations; an amount beside a decimal number is a decimal number, and keeps its digits past the fourth. `ISINT64` and `ISDOUBLE` answer for them, where they were an error (G656).

### Tables by several columns

In what follows the figures are the same; each time is BIcraft's own, before and after, on 4 cores.

- **Every group by several columns, a dimension's among them** (a table of each order with its customer's town, the largest sum by product and day, how many pairs are over a limit, a sum of ratios by group) is made in one reading of the rows: over ten million rows such a table shows its first rows in a third of a second instead of 3 to 6, over a million in 35 ms instead of 280 to 380, in half the memory or less.
  A long answer writes out the rows shown alone. Rows that nothing orders may come in another order than before (G1072).
- **Lists by several columns of one table that nearly every row has alone** (an order and an amount, a customer and a date), their best rows included, are told apart in one reading of the rows, without a sort: the hundred best by a sum, over ten million rows, in 0.2 s instead of 1 to 2 (G980).
- **What each customer asks of the others**: its rank among all of them (`RANKX(ALL(Customer[Id]), [Sales])`), the sum, count, average, least or greatest of the five before it, of all up to it or of those that sold more, however it is written (a variable, `EARLIER`, `TOPN`, `WINDOW`).
  The time grew as the square of the customers, and at a million of them none of these ended within two minutes. Over ten million rows, a rank for each of a million customers takes 0.16 s, the sum of those that sold as much 0.23 s, that of the five before each 1.2 s (G1094).

### Databases read live (DirectQuery)

- DirectQuery: medians, percentiles and deviations, distinct counts by category or beside other totals, the average of each client, goals related by `TREATAS`, and two fact tables in a model with a relationship that filters both ways no longer
  bring back the rows of the table: the source sends the different values with their number, or the counts themselves. Sixty-seven visuals over ten million sales now bring back
  14 million rows instead of 297 from PostgreSQL, in 122 to 154 s instead of 210, and 43 million instead of 398 from MariaDB, where ten of them had no answer ([the table](docs/directquery-visuals.md)). At the default limit of a million rows, 29 and 31 of them had no answer; 2 and 3 have none now (G1096).
- DirectQuery: a visual that is cancelled, or whose statement passes the command timeout, stops its statement in PostgreSQL, MySQL and MariaDB, instead of leaving it to run and waiting for it; the next question is answered as if nothing had been stopped (G1096).
- DirectQuery: a question describes each table once. Each of its statements asked the database again for the list of its tables and the columns of the one it reads; the visuals of a page now share the answer, on PostgreSQL, Amazon Redshift, Vertica, MySQL, MariaDB and SQL Server.
  The first page of ten visuals over a million sales sends PostgreSQL 34 statements instead of 99, and with 20 ms to the database it comes in 5.1 s instead of 8.8 (G1261).
- **DirectQuery under a role asks the database for the role's rows**, for the readers of a server and under View as, where it read whole tables and filtered them here: for a role that keeps one customer of the twenty thousand of a model of 500,000 sales, 6,208 rows come instead of 523,096. A table too large to be read whole can now be asked under a role.
  The rows are filtered here as before, and the figures are the same. View as says which part of a filter could not be sent (G1116).
- **A visual under a role asks a live database for its groups**, as it does without one, where the role's filters can be written whole: on a value, a list or a text of the table, on any column of a dimension, by the user's name or a value looked up, in several roles, both ways. Over ten million sales, the median visual brings back 9,000 to 28,000 rows,
  by kind of role, where each brought 1.6 to 12 million, and takes 0.8 to 3.2 s where it took 7 to 49 ([the table](docs/directquery-visuals.md#under-a-role)). Exports and slicers too. Elsewhere the rows are read and filtered here as before, and View as says why (G1152).

### Sooner

- The app in the browser is a smaller download: 7.7 MB instead of 8.2, with everything it had ([docs/webui.md](docs/webui.md#size)).
- **What each customer asks of the others**: its rank among all of them (`RANKX(ALL(Customer[Id]), [Sales])`), the sum, count, average, least or greatest of the five before it, of all up to it or of those that sold more, however it is written (a variable, `EARLIER`, `TOPN`, `WINDOW`).
  The time grew as the square of the customers for most wordings, and at a million of them the rank and the sum of the five before did not end within two minutes. Over ten million rows, a rank for each of a million customers now takes 0.2 to 0.3 s,
  and the sum of the five before each 0.5 to 1.8 s by the wording (G1094).

### Changed

- **A group that the question itself makes** (`DEFINE COLUMN 'Sales'[Band] = SWITCH(TRUE(), 'Sales'[Amount] < 100, "low", …)`, the first letters of a code, a month, `INT(DIVIDE(…))`, `UPPER`), as tools that write DAX do, is shown sooner: 115 such questions on a million rows each take 1.75 s in all instead of 2.4,
  three to five times faster over 9.6 million rows (the first letters of a code by year and satellite: 251 → 48 ms). Ten million texts nearly all different, in capitals and grouped, take 2.4 s where the question was stopped after 30. A calculated column you have just added, not refreshed yet,
  shows its first figures sooner too: 0.3 s instead of 3.1 for the names of a million members (G1124).
- **Exporting the data behind a visual** (CSV and Excel) no longer makes someone wait for rows that are not written. Over a million sales, a sum by day beside the month before takes 0.7 s instead of 40; over 10 million, it was refused after half a minute and is written in 1 s.
  Over a live database, the data behind a line with 16 measures on 4,000 sales takes 1.1 s and 0.6 GB of memory instead of 12 s and 7.9 GB, and a plain sum by day over 30,000 sales 0.5 s instead of 38. The files are the same, to the byte. An error in a row that is not written no longer stops the export, and an export that is cancelled leaves no file (G1114).
- `STDEV.P`, `STDEV.S`, `VAR.P`, `VAR.S` and `STDEVX.P`, `STDEVX.S`, `VARX.P`, `VARX.S` have no rounding error left beside a large mean: the variance of a hundred numbers that follow one another past nine million billion
  is 833.25, where `VARX.P` said 1,339.5 and `VAR.P` 833.5. On ordinary columns their last digits may change: over 17 million rows, `STDEVX.P` was exact to nine digits, and is to all of them (G1122).
- `STDEVX` and `VARX` of an expression (`STDEVX.P(Sales, Sales[Amount] * 1.1)`) by month, country or station take a half to a fifth of the time over 10 and 45 million rows, on 4 threads (G1122).
- Under a memory limit or budget you set, measures that read others through variables, thousands deep, are answered as fast as without one: 1,000 of them under a limit of 8 or 16 MB take under 0.1 s, where they were refused after 2 s; 4,000 take 0.12 s under a limit of 128 MB, in 0.13 GB instead of 1.6.
  Where the limit is too small for them, they are refused in 0.1 s, not after up to 30 (G1040).
- Standard deviations and variances by the members of a many-to-many relationship go from half a second to 10 ms over 10 million rows (G1122).
- **Groups by a part of a column, blanks left out** (the hour of a moment, the first letters of a code, a piece between two marks, over `FILTER(T, NOT(ISBLANK(T[c])))`) answer 12 to 30 times faster: 10 to 20 ms over 10 million rows (G1122).
- A table visual of more than 5 million rows can be scrolled to its last row; it stopped at row 1,000,000, and each window past row 100,000 read every row again. Only the first deep window does now (G850).
- Every one of 180 usual visuals of twelve businesses shows on a page of 10 million rows, where 8 were refused, and on 1 million rows each shows in under a second: the totals of a matrix are made of its cells, and the next stay of a patient, the last report of
  a task or the stock of each lot at the end of each quarter is found without comparing each row with each cell. A table of 10 million rows with measures is sorted once, and scrolls to its end (G643, G850).
- Totals, averages and groupings of decimal numbers over many rows answer sooner once a question comes back to the column: a total of prices over 100 million rows in 43 ms instead of 124. The first question takes what it took; memory is given back
  first when room is needed (G1002).
- Measures nested deep that each read the one before twice no longer take twice as long for each level under a calculation group whose items or measures read `ALLSELECTED` or other measures: 15 levels in 4 ms instead of 280 (G957).
- How many members a table keeps, a card's `COUNTROWS(SUMMARIZECOLUMNS(...))`, takes less than half the time over 100 million rows: 83 ms instead of 188 (G1003).
- On Windows and macOS, BIcraft also takes three quarters of the memory that the other programs leave, looked at again as it works: it had no limit there, and a question past the memory made the computer swap until nothing answered.
  A visual that does not fit says that the other programs leave too little, and that closing some gives it more, in nine languages (G1120). Tested with numbers of such computers, not yet on them.
- Power Query: a custom column that looks another table up (`Rates{[Code = [Code]]}[Rate]`, `Table.SelectRows(Rates, each [Code] = r[Code])`) no longer goes through that table for each row: over 1 million rows, 0.75 s where it was stopped after 20.
  Merges read in a custom column, records and lists made for each row, Replace values and Split column by a function, columns from examples and Combine files run on every core: most of them two to twenty times faster, with two to twenty times less memory where they made a value of each cell. A running total by `List.Generate` no longer slows down with the square of the rows (G1044, G1045).
- **Large files through any steps**: a refresh no longer holds whole the tables of most queries. The files of a folder, a CSV or Parquet file, queries put together, merged, grouped or without duplicates are read a piece at a time, several files at once:
  20 million rows of 100 files put together and typed take 6.4 seconds and 0.5 GB, and a group by over them 3.4 seconds, where 0.16.1 ran out of the 14 GB of memory of the machine; 5 million rows of them take 1.3 seconds and 165 MB instead of 6 seconds and 5 GB. In the editor a CSV file of more than 256 MB is no longer refused because a group, a merge or a removal of duplicates follows it. An error in one file of a folder says which file. A refresh read so stops as soon as the others when it is cancelled (G1074, G725).
- Power Query editor: the first rows after a sort, a group, a merge or a removal of duplicates over large files come up to eight times sooner, most in a third to a thirtieth of the memory (a sort over 5 million rows of a folder: 0.7 seconds and 160 MB, where it took 6 seconds and 5 GB), and are those a refresh gives (G1074, G248).
- Power Query: a custom column that finds a row between two dates (`Table.SelectRows(Rates, each [From] <= r[Day] and [To] >= r[Day])`), looks for keywords in a text (`List.AnyTrue`, `List.MatchesAny`, `List.Select` with `Text.Contains`) or puts the pieces of a text
  in proper case takes a tenth of the time for the keywords and a third for the pieces; over 1 million rows the dates take 1.2 seconds, where they were stopped after 20 (G1044).
- To try, off by default: with `BICRAFT_SMALL_BLOCKS=1`, the large `.pbix` files BIcraft saves say where their blocks are and keep long texts in smaller ones, and open sooner (54 → 23 ms for 1.5 GB); a list of all the columns of a large table takes a little longer. Power BI Desktop has not been seen to open such a file yet, so
  files are written as before unless you ask (G852, G990).

### Fixed

- **A Databricks query cancelled just after it starts is cancelled on its warehouse too.** The API gives a statement's name after up to 30 seconds; one cancelled before that went on running, and a warehouse is paid by the time it runs. It is now cancelled as soon as its name comes, and nobody waits for that (G1103).
- **A project saved by two programs at the same moment.** The one that comes second is told that the file changed, as it always should have been, where it could be answered "no such file or folder" about a page. An opening waits for the other's save and reads one save whole, its query tabs and diagram with its model;
  when Git or another program was replacing the files, it reads them again (G684).
- BIcraft's pictures, PDF and live viewer draw settings of Power BI's visuals that they left out: the fill of a gauge, the colours of a waterfall's steps and the colour of a scatter chart's axes; and, in pictures and PDF, the colour of a map's points, or of each value of its legend. The Format pane had them, and the drawing kept the theme's (G1220).
- In a visual identity: a title in a monospaced font no longer runs over the edge of its visual, a value inside a slanted bar stands under the slope instead of across it, and the name and the last value of a line no longer touch (G1265).
- A short answer to a DAX query without `ORDER BY` keeps one order of its rows when memory is short; it could begin with its blank (G1289).
- **Undo past a save of a `.pbix` gives a shared query, a measure, a role, a query group, a function, a culture, a perspective or an annotation back in its place in its list**, in the session and in the file. It came back last, and a redo then found the list in another order (G696).
- An undo or a redo past a save of a `.pbix` no longer says that rows are older than the model when it goes back to a model the file was saved with (G978).
- A visual resized on a slow or busy machine keeps its content under the pointer: past a few drawings that took long, the outline moved on while the visual stayed at its old size, for more than half of the
  drag in the worst order tried. It is also laid out again during the drag, its texts at their size, where a drawing of more than a thirtieth of a second was thrown away and the visual only stretched until the button was released (G1275).
- **A Python or R script that is stopped really stops, and starts once.** At its time limit, or when the preview or refresh is cancelled, the script ends with the programs it started, and the command answers at once; it used to wait for
  those programs (15 s and more past a limit of 3 s) and leave them running. A script that ends well no longer waits for a program it left. One preview or refresh starts a script once, where it could start it two or three times: files are written once, a service is called once.
- `query.preview`, `query.export`, `query.step_diff` and the Power Query editor's grid show a `datetimezone` with its offset (`2024-01-31T08:30:00+02:00`) and a `time` without a date (`00:00:00`, where midnight was `1899-12-30`). A loaded table keeps neither, as in Power BI Desktop.
- **Inspiration, a report to take ideas from** (File › New, under Ideas): 43 pages and 163 variants, each titled by when to use it, and a contents page by question: compare, evolution, share, spread, flow, ranking, target, style. One page for each of BIcraft's nineteen visuals and of eighteen of Power BI's, and a whole page (figure, shares, columns, line, histogram) in each ready visual identity.
  Each page is a composition in a style of its own: hatched newspaper columns with one in red, slanted poster bars, a comic's dots and hard shadows, bricks, lines of ink, a blueprint, gold on dark green, neon. All of it is made of ordinary settings, which a copied visual keeps.
  In English and French, with a phone layout ([its pages](docs/inspiration.md), G1220).
- **A visual copied into another report asks which of your fields to show.** Paste it, choose a field for each one it had, and its look stays: colours, labels, sort, reference lines. **Replace fields**, in a visual's menu, does the same at any time.
  For an agent: `visual.paste {fields}`, `visual.replace_fields`, and `missing` in the answer of a paste (G1221).
- One of BIcraft's own visuals pasted into a report that did not hold it brings its package: it was pasted without it, and Power BI could not draw it (G1221).
- The live viewer leaves out the figures of a table's column shown as data bars only, as the app does: it wrote them over the bars (G1220).
- The live viewer writes a card's figure and name in the size, colour, units and decimals set for them, and a KPI in its colours, as the app does (G1220).
- BIcraft Card, as a ranking: the title of the last column is written whole where there is room. It was cut in French, German, Spanish and Portuguese (G1220).
- **Power Query editor: the preview follows the formula as it is typed**, before Apply formula. A formula that does not
  parse or fails says why under the formula bar, and the last rows stay. A query that reads a connector waits for
  Apply formula, so that typing asks no database or service (G120, #62, by Dhruv Patel).

## [0.16.1] - 2026-12-31

### Fixed: figures that were wrong, or shown without a warning

- **Over a database read live (DirectQuery), two texts that differ by an accented letter's case, or by `ß` and `ss`** (`É` and `é`, `straße` and `strasse`), were taken for one wherever a list of a column's values becomes a filter, although each has its own row.
  In 0.16.0, the total of a table filtered by a measure ("Sales is at most 100") counted a row that the filter leaves out, "Show value as" divided by that total, a matrix with columns showed the row itself, and a click could light up more than the whole of a column in a chart filtered by its first items. In 0.15.2 too, picking one of the two in a slicer, or clicking it in a chart, filtered by both, and See records listed the rows of both.
  Imported tables were right. A filter written as a comparison ("is `é`") still keeps both over such a database (G1204).
- **`ALLSELECTED` of a table or a column, under a filter that holds pairs of values of two tables**, in a total alone (a card, a query of one row): every pair of a value kept and another was counted, not the pairs kept (G1257).
- **A question stopped by its time limit, or cancelled, while it was the first to read a column just imported** made every later question on that column fail until the table was loaded again. Saved files were whole (G1258).

### BIcraft's own visuals, plainer, and new ways to draw

Reports already made keep the drawing they have: a visual takes the new look when it is added, or set again, with this version (G1212).

- The seventeen visuals draw no card, gradient, shadow or value chip unless you switch it on, on light and dark pages.
- **Bold** is now a style for a presentation: one series in colour, which you can name, the others in greys, larger figures and thicker lines. The gauge,
  the matrix, the slicer, the cards and the calendar have their own.
- A legend stands on any of the four sides, at its start, its middle or its end. The waterfall has one: increase, decrease, total.
- Texts over a colour are white or black, whichever reads, at 4.5:1 or more; value chips no longer hide a line or a point.
- The built-in light theme starts with a blue, and its eight colours are easier to tell apart. Reports that hold the earlier one keep it.
- `visual.format` takes a colour written alone (`"#D9820B"`) on BIcraft's visuals, where it did nothing without a word; a text that is no colour is refused.
- **BIcraft Matrix: a table to look at.** A bar beside the figures of the value you choose, and one small line for each row when a date is last in Columns (cards Bars in the cells and Line for each row, both off by default). The columns take the whole width of
  the visual, and the total stands under a stroke rather than on grey. In a saved report the matrix keeps its look until the visual is updated (G1214).
- **BIcraft Waterfall+: an income statement.** A new orientation that lies down, with every name whole, totals in grey, rises and falls in colour with their sign, and the value and the percentage each in its place (G1214).
- **BIcraft Gauge / KPI+: is this figure normal for us?** A new style draws the trend over its usual range, given or found from the earlier values, and says in a sentence whether the latest is in it and since when it is not (G1214).
- **Lines that tell one story** (BIcraft Line / Area+): one series in colour and the others in grey, the one you name or the one that changed most, said over the lines; up to three notes written on the curve at a date, and others from a field. Off by default (G1216).
- **Cards as a ranking** (BIcraft Card): each item with its rank, the places won or lost against a previous measure, its figure and its gap to the first; ties and missing figures are said. Off by default (G1217).
- **BIcraft Box Plot has two other shapes**: "Lowest and highest", a bar per group on one scale, coloured by value, with its median and both ends in figures; and "Each value", the shape of the values over a point for each (past 3,000 points a sample, and it says so).
  Off until chosen, in the format pane, by `visual.format` and for an agent (G1218).
- **BIcraft Calendar Heatmap draws a year as stripes**: a stripe per day over the whole height, a band per year; a day without data is a dash. "One stripe per day", off until chosen (G1218).

### Added

- **BIcraft beside DuckDB, Polars and DataFusion**: a page on the time of the calculations behind a report, with every question, the lines where BIcraft is slower, and the program that measures it again ([docs/comparison](docs/comparison/README.md)).
- **A new logo, and the choice of its style**: Options › Appearance (or the theme's menu › Logo…) shows nine, the former one among them ("Classic"). The style picked shows at once in the app, on the window's icon and on the browser tab, and is kept.
  Shortcuts, menus and pinned buttons have the new main logo ([where it changes](docs/desktop.md#the-logos-style)).

### Changed

- **Names are read whole.** A waterfall lies down by itself when names would be cut under its bars, and an organization chart grows from left to right when its names are whole that way; a long name takes two lines before it is shortened. An orientation or a direction you
  set is kept, and so is the drawing of a saved report until the visual is updated (G1214).
- A waterfall that shows the value and the percentage writes both: upright, on two lines where one is too narrow. The percentages were left out (G1214).
- A list slicer has no scroll bar when all its items can fit: its lines close up, and its buttons take more columns (G1214).
- A gauge writes its target's number, and the difference between two percentages in points ("-8 pts") instead of two percentages side by side (G1214).
- **BIcraft's calendar uses the height it has**: a year alone goes on two to four rows of months where its days get much larger (1.8 times as large in area in a visual of 450 x 255 pixels). Under Minimal it takes the colours of the theme, and its scale stands just under the days. Like the changes below, it comes with version 2.0.0.0 of the visuals: a report that holds an earlier one keeps its drawing until the visual is updated (G1219).
- BIcraft's bullet chart writes its values in one column, past the bands. The circles of the Venn diagram take the whole height beside the legend, and its figures stand clear of their edges (G1219).
- Adding a calculated column to a table of a `.pbix`, and saves that keep many of its columns, read the file's metadata once instead of once for each column (G1162).
- `bicraft-cli mcp`: an agent that cancels a question (`notifications/cancelled`) no longer waits for its end; the next one is answered within a second, `ping` at once, and a call with a `progressToken` tells each second how long it has run. When the client closes its input, the question it asked stops;
  edits, refreshes and saves already sent are finished. Over HTTP, the progress is told on the stream (G1085).
- **A refresh, a save, a conversion, a render or an export can be stopped**: by the new **Stop** of the status bar, in the window and in the browser, by an agent that cancels its call, or by closing the request on a server. It ends within a second or two, where it went on to its end, and the
  file, the rows, the unsaved edits and the undo steps are those of before. A database that runs a query for it is told to stop it (PostgreSQL, MySQL, SQL Server, Databricks, Snowflake, BigQuery, Athena, Trino). The progress says which table is loaded or written, and how many pages are drawn.
  A client of the server that closes its connection before the answer now stops its refresh or save (G1103).
- A save under a new name that fails no longer leaves the new, empty folder it had made (G1103).

### Sooner

- **Searching for a piece of text**, in a slicer's search box or by `SEARCH`, `FIND`, `CONTAINSSTRING` and their contrary, is 4 to 7 times faster in columns of 10 million texts, with or without accents, from the third search on: about 25 ms instead of 145 in identifiers, 60 instead of 320 in names. On a million rows, 2 to 3 times.
  The first search, which makes the column ready, takes about as long as before. Grouping by a text in capitals or small letters (`UPPER`, `LOWER`) that is nearly always different takes 70 to 150 ms instead of 620 to 870 on a million rows; on ten million, 0.5 s instead of 1.6 where every text is different, and little less than before where some come twice (G1126).
- The first question about an imported column answers sooner, whether you ask it at once or later: one order number among ten million, looked for by a slicer or a filter, in some 50 milliseconds instead of 500; blanks counted, ranges of coordinates, `SUMX` of a product or of an `IF` two to four times sooner.
  In a table of very many columns, a first answer that took several seconds can take a few tenths of one. The first visual that crosses a relationship between texts comes sooner too (G1128).
- The browser app follows the hand: a large table under the wheel, a visual being resized and a page being zoomed no longer wait for the whole page to be drawn at
  every frame (a frame of the wheel over 100,000 rows takes less than half the time). While the page is zoomed it is stretched, and it is sharp as soon as the
  zoom rests. After a zoom to large sizes the page holds less than half the memory (G1140).
- `ui.inspect` says where the report page is in the window and its zoom (`pageAt`), for an agent that points at a visual (G1140).

### Fixed

- **On Windows, opening a report just after BIcraft was killed in the middle of a save** could leave the unfinished temporary file (`Report.pbix.bicraft-tmp`) next to it. The report itself was whole; the file now goes.
- **Windows: the Start menu entry starts BIcraft.** The shortcut written by `bicraft --register` started nothing
  ("no application is associated"). Run `bicraft --register` once more to replace it.
- **A report served by `bicraft-cli serve`, or embedded in another site, speaks its reader's language**: the titles, "(Blank)", "Total" and the slicers' words inside the visuals, the exports and the report in words stayed in English
  while the page's menus followed the browser. Two readers of one report each read theirs at the same time, and the numbers stay as the report's culture writes them. The site gives it (`lang` in the embed token, `?lang=` in the address), else the reader in
  the page, else their browser, else the new `serve --lang TAG`. A renewed token can turn an open frame to another language ([docs/server-mode.md](docs/server-mode.md#the-readers-language-2026-12-30), G1227).
- **An embedded report handed the token of another reader** (other model roles, another user) kept the first reader's figures on the screen, and refused every click. They leave at once now,
  and the report opens for the new reader on the same page (G162).
- The band "Model roles applied by the server" over an embedded report can be read in the light theme: it was dark on dark brown. In a narrow frame its words go to a second line instead of being cut (G502).
- An embedded report says what became of an Export to PDF or a Print: the file downloaded, or the browser's print dialog, on the screen and to a screen reader. It said nothing (G502).
- **The first click or tap on a report counts**, in an embedded report, the browser and the window, however slow the page is to draw. A click
  made while the look of a button under the pointer was being drawn was lost when that took most of a second, and a second click was needed.
- A click goes to what was under the pointer when it went down, even when the page changes before the button is let go (G1224).
- BIcraft's dumbbell: two dots no longer hide each other when their values are near or equal. The histogram's curve and the box plot's median are seen on a dark page, and the mean no longer covers a notch (G1219).
- **Words no longer cut or crossed in five visuals** (G1216). Line / Area+: the last value stands after the series' name, "Forecast" is whole, the names at the lines' ends never overlap. Scatter+: the quadrants' names keep off the points, and a density view has a scale of its colours. Sankey and Marimekko: a long name takes two lines. Spec: a value stands over the line that crossed it. A report keeps the drawing of the version it holds until the visual is updated in it.

### Getting data and Power Query

- **A table loaded from a database answers as soon as its rows are there.** The rows are held in memory, no file is written before the first answer: from PostgreSQL, 10 million rows in 1.1 to 4.7 s where a `.pbix`
  took 2.1 to 12.7, a million in 0.2 to 0.6 s where it took 0.4 to 1.5 (four tables, 4 processors, medians). The save writes them, the same file, without asking the database again. In the app, *Get data* does it
  for the new tables of a project; scripts and agents ask with `table.import {load: true}` or `model.refresh {hold: true}`, and a report never saved can now be refreshed. What does not fit in the memory is refused, with the way through a file. Such a load can be stopped, and so can the writing of its rows (G854).
- **PostgreSQL**: tables with a filter, partitioned tables, views and queries written by hand are read by up to four connections too, in one snapshot, when the server would read them whole: a quarter to a third less time for 10 million rows (G854).
- **SQL Server**: the rows of a table reach the load as the server sends them; the whole answer was held first (G854).
- The first questions about a table just imported wait less: a list of its first rows (100 of 9.6 million, by size) comes in 0.09 s instead of 0.33, and a sum of two columns multiplied for each row no longer waits for them to be prepared (0.04 s instead of 0.26 for 10 million rows).
  Such a sum by a column across a many-to-many relationship, of decimal numbers that are large and whole, takes 0.03 s instead of 1.5, each time. Counting the rows that a filter leaves no longer prepares a column that the question does not name (G927).
- Parquet files load in a sixth to a fifth less time, and their first answer comes as much sooner (six models of 10 million rows: 1.6 s in all for 1.9): numbers, dates, amounts and codes go from the file straight to the compact form they are kept in, and texts are checked by blocks. The first questions
  that look for a name, relate tables by a text or a long number, or go through a many-to-many relationship no longer wait for whole columns to be prepared. The first question that needs every different value of a long text column prepares it, and may take 0.1 s more than before for 10 million rows (G927).

## [0.16.0] - 2026-12-30

A major update: a new engine computes every figure, and BIcraft's checks were reviewed and strengthened.
What changes in ten lines, then by situation, is in [docs/releases/0.16.0.md](docs/releases/0.16.0.md), with what to know
[when you come from 0.15.2](docs/releases/0.16.0.md#coming-from-0152). The waits, the memory and the files of both versions side by side,
with the gestures that are slower, are in [docs/since-0-15-2.md](docs/since-0-15-2.md). Below, what was wrong comes first: a figure may have been read.

### Fixed: figures that were wrong, or shown without a warning

- **The total of a table or a matrix filtered by a measure** ("Average is more than 5" in the filter pane) is that of the rows it shows, computed. It was the sum of the rows, whatever the measure: averages, ratios and distinct counts added up, without a word.
  "Show value as" and visual calculations in such a visual divide by that total too; a matrix keeps the levels it is collapsed to (G1130).
- A total or a subtotal that could not be computed in the time or the memory there is says "Not computed" in its place, in the window, the browser, pictures and PDF; it was the sum of the rows, of averages and distinct counts too. Where the rows do add up to it (a sum or a count of a table's rows), it is there.
  One level of a matrix that cannot be computed no longer takes the others with it (G1102).
- When the first item of a single-select slicer cannot be found in time, the visuals it filters say so; they showed the figures of every item (G1102).
- Sparklines read the points of a whole table, up to 100,000 (1,000 before: the later rows had none, and the last one drawn could lack its end). A title, a background or a border that a measure decides, and that could not be computed, is said under the visual (G1102).
- A visual whose data could not be had was drawn, half transparent, with values BIcraft made up: when memory or time ran out, a security role could not be applied or hid a field, a source gave no
  answer, a field was gone, or the report had no data yet. The window, the browser app, the pictures, the PDF and the print all did it, and a PDF sent to someone said so only by a small badge.
  Published versions up to 0.15.2 do it. No value is made up any more: the visual says that it can't show its data and why, that its data is not read yet, or that there is none yet, in nine languages.
  `report.render`, `report.export_pdf` and `report.print` begin their answer with the number of visuals without values, which ones and why (G1092).
- A visual whose filter or calculation item cannot be applied says why, and shows no figure. Where the filters of a report, a page, a slicer or the visual made a question too large, or one BIcraft
  does not compute, it showed the figures without any filter, or without its measure filters, under a small "filters ignored": a card could read the total of every town where Paris was chosen, and a
  calculation item that BIcraft refuses, such as a share of the total chosen together with a change from last year, left the measure as if no item were chosen. The same in the window, the browser app,
  the pictures, the PDF, the exports and a decomposition tree, which left out a filter on a measure other than the one it analyses. `report.render`, `report.export_pdf` and `report.print` count such
  visuals in `visuals_not_shown`. A filter whose condition cannot be read, written by a newer Power BI Desktop, keeps its badge: the file still opens, and these commands now count and name the visuals
  concerned (`visuals_filters_ignored`) (G1108, G1109).
- A visual whose answer was cut short, for want of time, rows or memory, says so under its drawing, with the reason in the line's tooltip. Before, a chart sorted by a value whose time was over showed its bars in another order, without a word: the first one was not always the largest.
  The same for totals and subtotals, "Show value as" (the values stood there, not their share), items with no data, the points of sparklines, visual calculations and what a selection highlights; exports say it in their warnings, `visual.rows` in `cut_short` (G1102).
- **Exports to Excel**: a file whose sheet is larger than 1 MiB before compression (some ten thousand rows) could be damaged, seldom, and the larger the likelier: no program could open it. Whether it is depends on its content alone, so that the same export was always whole or always damaged.
  All versions since 0.5.0 have the fault; files saved by BIcraft (`.pbix`, `.pbip`) do not (G1080).

**Data loaded wrong, or too old**

- A column of whole numbers whose first decimal comes far down a source is typed as a decimal number by Get data: the decimals were rounded without a word. It is past the 20,000th row of a CSV, JSON or HTML address, a Google sheet or a PDF, the 100,000th of a local
  text file, the 5,000th of files combined, and no longer the first 200 rows for a web address, a remote folder, a Google sheet or a PDF. **A refresh or an import whose query rounds a column now names it, in a file already made too** (G905, G620).
- In a project with data saved by Power BI Desktop (`.pbi/cache.abf`), a table given other rows (Import data with replace, Enter data, an edited query) went on showing the former ones without a word, in visuals, queries and once reopened. The rows shown are now the
  newest known of each table, in the open project, its copies and a redacted copy; the tables a refresh leaves out keep theirs, and the calculated tables and columns made from a refreshed one follow. Where only older rows are at hand (a changed query over a
  database), the answers and the status bar say so until the refresh (G706).
- What reads `TODAY()` or `NOW()` follows the clock. A measure or a role that reads `NOW()` kept its first answer all day: it is evaluated again a minute later (G640, G676). A calculated column or
  table added and not saved yet, or not refreshed yet in a project, kept the day it was first computed on, in a window left open overnight or asked with another `as_of`, with every total, slicer and
  row made of it; one that reads `NOW()` is computed again each minute (G1033). In a table of 100,000 rows or more, about a second after the first answer, the totals of such a column were computed
  again as if today were 30 December 1899: a sum of 154,596 became −600,546 (G1032).
- In a project, a calculated column not refreshed yet follows a change of the measure it reads at the next opening: the sums kept on the computer from the time before were shown (G1032).
- Power Query editor: the first rows after a sort over a CSV file of more than 8 MB in a Western European encoding (1252) could miss rows, show one cut in two, or fail, when the file has accents. A refresh was right (G140).
- Texts of an `.xlsx` workbook that hold characters written by their code (`_x000D_` for a line break) are read as Excel shows them (G532). A text file with a line of dashes under its names has its columns, one of fixed width of two to four lines too, and a word
  likely read in the wrong encoding (`Gdañsk` in a French model) is remarked (G632, G530).
- Power Query: `Text.Contains`, `Text.StartsWith`, `Text.EndsWith` and `Text.PositionOf` with a Turkish or Azerbaijani comparer that ignores case take `i` and `İ` for one letter, and a record keeps the type `Value.ReplaceType` gives it (G108); `List.Sum` of long
  durations is exact (G460); entities of an OData feed read inside another one (`Orders(1)/Lines`) have their declared types (G461); Start and End of Hour over a column of times stay times (G67).
- Two text columns named `Column1` by default are no longer related by autodetect, as in Power BI Desktop (G106).
- `model.get` and `table.get` give the date of the rows a project shows, and a refresh with nothing to read the date of the data (G518).

**DirectQuery**

- The rows are read again from the database when the credentials, the sign-in, the privacy level or the proxy of a source change, and when a query is put back as it was. Another account went on being shown what the one
  before had read, until a refresh. What another program changes in the database shows after a refresh, or past the age you choose (G1004).
- A title, a background or a border coloured by the total of a column that the visual does not show has its colour: it was missing, unsaid, where the source grouped the rows. A table of columns of several tables, filtered by a measure of
  another one still (products and months, `at most 1` in stock), lists its rows as an imported model does: it was empty (G1077).
- A table by category with a value everywhere, filtered by product, no longer shows a blank category that nothing has, and a count of the values of a table related one to one to another counts the blank one that rows without a match give it (G873).
- A top N filter kept a value too many where two texts are equal but for a ligature or an accented capital (`é`, `É`), or where whole numbers past 9,007,199,254,740,992 are nearly equal (G629).

**Counts, sums and averages**

- New, returning and lost customers by period (`COUNTROWS(FILTER(VALUES(customer), CALCULATE(MIN(date), ALL('Date')) >= MIN('Date'[Date])))`, and the same with a last
  date or an amount above a limit) were miscounted, without a word, where customers times the cells of the visual pass some 537 million: 300,000 customers by day over five years, 90,000 by month and 100 stores.
  Slightly wrong where the rows follow the dates, up to several times too many where they do not. Since 0.15.0; smaller visuals were right (G907).
- `TOTALYTD`, `TOTALQTD` and `TOTALMTD` of a measure, asked for each row of a table inside a measure, are to date: `RANKX(ALL(Cal[Month]), TOTALYTD([Units], Cal[Date]))` ranked the months by their own units, 16 for a February whose
  year to date is 52. In a visual by month, or written `CALCULATE([Units], DATESYTD(Cal[Date]))`, they were right (G1003).
- A calculation item that is a share of the total, `DIVIDE(SELECTEDMEASURE(), CALCULATE(SELECTEDMEASURE(), ALLSELECTED()))`, chosen in a slicer or a filter shows the share: the visual showed the
  amounts without the item, under a small "filters ignored", and a query was an error. A measure that is itself such a share is no longer divided by a total to which the chosen item was applied again:
  under "plus 100", a half showed 100.33 instead of 100.5 (G1039).
- A visual filter that keeps the first N by a measure with `ALLSELECTED()` reads the slicers and the page's filters, as the visual does; it read the measure as if there were none (G1039).
- `ROUND(1.005, 2)` is 1.01, and `STDEV.S` and `VAR.S` of a single row are not a number instead of a blank (G584). `RATE` finds the rate of long loans, as `RATE(360, -1000, 100000)`, where it gave an error (G442).
- `HOUR`, `MINUTE` and `SECOND` of a moment with a fraction of a second no longer give the next second (13:59:59.7 is in the hour 13), and `FORMAT` writes the nearest one, `14:00:00` (G871).
- Averages and sums of amounts beside whole numbers (`AVERAGEX(Sales, IFERROR([Amount] / [Count], 0))`, an `IF`, a `SWITCH`, a `COALESCE`, the greater or the lesser of the two as in `AVERAGEX(Sales,
  MAX(Sales[Margin], 0))`) are amounts, with four decimals, in every group and every visual, added up exactly and rounded once; some groups had more decimals than the others, or a last digit apart. So
  is a column of such values that a query makes with `ADDCOLUMNS` or `SELECTCOLUMNS`, and its average (G656, G868, G943, G1060, G1077).
- Fixed decimal amounts that differ by a ten-thousandth are told apart, however large, by `RANK`, `RANKX`, sorts, a visual's own order and comparisons (G914, G1076). `TOPN` by amounts that differ past
  the fifteenth digit keeps every row that ties with the last one (G868). Above 900 billion, two amounts less than a few cents apart are no longer taken for one in a refreshed project or a query's own
  table, and `MINX` and `MAXX` give the least and the greatest of them (G820). The last digit of `AVERAGEA` no longer depends on the order of the rows (G925), and `AVERAGEX` of decimal numbers is
  their sum by their count, to the last digit, as `AVERAGE` is (G560).
- Whole numbers of 16 digits and more keep their last digits: past nine million billion where a branch gives a blank, in a calculation item, in a variable or a group, and at a sum of exactly 2^63 (G868, G889, G795).
  `MIN`, `MAX` and `MOD` of such numbers, and an `IF` that may give a decimal number, give a decimal number, as Power BI does (G526).
- An amount taken from a decimal number beside a `BLANK()` keeps its digits past the fourth (G597). A blank date plus a number is a date (`[Last order] + 30` where there is no order), as on the other rows (G611).
- In a model of more than 64 calculation groups, the items of those past the 64th apply; they were passed over without a word (G1038).
- A zero is shown without a minus sign, in a value or in the key of a group (G908).

**Under a role**

- **Security:** object-level security hides what it says to who holds several roles, and to the readers of a server: a column hidden by one role, in a table another role hides, was shown to who holds both; See records could name a hidden column or table; a query was told that the name of a
  hidden column or table is taken; and the report's own measures over a hidden object were listed. Relationships by a hidden key filter, and a table is read without its hidden columns, where both gave an error (G1080).
- Roles hide the rows they should in two cases where they stayed visible, in View as and for the readers of a server: with a role on a table two steps away from the facts (sales to products to families), the sales whose product is in no table; with a role over a
  relationship of many to many whose condition also accepts a blank, the rows without a match. They showed in lists and in totals (G1052).
- A product whose sales the reader sees is listed and counted though it has no row in a table related to it one to one; it was blank (G901, G872). A sum, an average or a count over the values of a column (`SUMX(VALUES(Product[Id]), …)`) no longer counts
  the members that `VALUES` does not list (G901).
- Where the role filters the calendar, a running total by another date (`USERELATIONSHIP`) no longer adds the sales whose day the calendar does not have, and the first or last day with rows of a month is no longer a row without a date (G760).
- With several roles that hide the blank member of a table, a list of values held in a variable keeps, as a filter, the rows without a match, as the same list written in the filter does; its totals left them out (G934).
- **View as** a role that hides a calculation group shows and applies none of its items, and a measure that turns a relationship by a hidden key says that the key is hidden, not that there is no relationship (G1108).

**Filters and relationships, as Power BI Desktop answers** (checked beside Desktop 2.161.851.0 on 2026-12-28, as the lines on hours, ranks, `ROUND` and `RATE` above)

- A filter on pairs of values, such as a channel and a panel reached through a bridge table, no longer shows pairs it does not hold (G771).
- A table used as a filter of itself keeps all its rows: across a one-to-one relationship, `CALCULATE(COUNTROWS(Info), Info)`, or a sum under `FILTER(Info, …)`, left out the rows of `Info` without a match in the other table, without a word (G894).
- Over a relationship that filters both ways, a slicer or a visual no longer lists a "(Blank)" member when the sales kept are those without a status (or any other column of theirs left blank) and each has its store (G1006). `ALLNOBLANKROW` as a filter leaves out the rows
  without a match (G545).
- A table of columns alone filtered by a measure shows the rows where the measure is blank when the condition holds for a blank (`at most 4`, `is blank`) (G355), and does not show the blank row of a table related one to one (G778).
- `ALLSELECTED()` in a query, with neither a visual nor an iterator around, keeps the filters there are; it took them all away (G942). In an expression of `SUMMARIZE` it gives the total under the filters around, not that of the whole model (G956).
  Inside `SUMX` and the other iterators it gives in a visual what it gives in a query (G620).
- `WINDOW`, `OFFSET`, `INDEX`, `RANK` and `ROWNUMBER` that name no relation go over the rows of the iterator they are in; before, over every value unless `ALLSELECTED` was written somewhere in the question or its measures (G924).
  `KEEP` is taken for the blanks of a window function (G967).
- `LOOKUPVALUE` and `ALLCROSSFILTERED` follow Microsoft's pages where a relationship filters both ways or is many to many: the first finds only what the filters on the other tables leave of the table it searches, the second takes away every filter that
  reaches the table, those that come through a bridge too (G956).
- A column renamed by `SELECTCOLUMNS` and read by its new name inside the rows of another table that has it too gives its own value; a `GENERATE` of two related lists kept every pair (G869). `GENERATE` of no row gives the columns of both tables (G888).
- A row without a match across a one-to-one relationship is followed to the blank rows of the tables further on (G893). What `ALLEXCEPT` leaves of a product without a name counts the sales without a product too (G892).
- The rows of a variable that a query defines (`DEFINE VAR q = FILTER(Sales, …)`), used as a filter under `USERELATIONSHIP` or `CROSSFILTER`, lead to the other tables by the relationships in use there (G938).
- A query's variable with the name of a table is no longer read in place of that table by the model's functions (G97). A query's own column (`DEFINE COLUMN`) holds one spelling of a text, as a model's does: `"a"` and `"A"` made two rows (G404).
- DAX: `T[Number] == "3"` says that a number cannot be compared with a text whatever was asked before; after a slicer on the same column it could be blank (G1038).
- `SEARCH` and `CONTAINSSTRING` find a half-width voiced kana (`ｶﾞ`) as its full-width one (`ガ`) (G584).

**Refused in words, where a figure was given**: Power BI refuses them too, or its engine does

- `SAMEPERIODLASTYEAR` and `DATEADD` over days that do not follow each other (January and March, or a month of several years without the year), where the table of the dates is on the one side of a relationship that filters both ways, and only there: make it filter one way, or add the year (G571, G986).
- `USERELATIONSHIP` towards a table whose rows a role limits, and a visual that uses it (G742).
- `RANK` whose `MATCHBY` does not tell the rows apart, which gave blanks (G442), as `ROWNUMBER`, `INDEX`, `OFFSET` and `WINDOW` were already refused; `ROWNUMBER` and `RANK` over a table written in the
  query, which gave blanks too (G967).
- `MINX` and `MAXX` of a true or false expression, in every visual (G285); `NETWORKDAYS` with holidays of several columns, of which it read the first (G442).

**What a visual shows**

- A KPI over more than 1,000 steps (three years of days) shows the value of its last step: it showed the 1,000th's (G315). A KPI set to *Low is good* is green under its goal and red over it (G54).
- All the conditional formats of a visual are applied, up to 500: those past the 50th, as on a table of twenty columns with three each, were left out without a word. A decomposition tree with a level of more than 1,000 members says that it draws the first ones (G546).
- A chart whose axis has several fields and no level chosen shows the first one, with its drill buttons: it drew every level at once (G55). A drilled or expanded visual exports the levels it shows, not all of them (G646).
- A slicer over several tables, and one sorted from Z to A over a long column, offer "(Blank)" when rows match none of their items (G572). A drillthrough that keeps all filters, and a tooltip page, carry the first item that a single-select slicer takes by itself (G146).
- A chart draws the values past 1,000,000,000,000,000 as they are, and says so in its tooltips; it drew that number in their place (G820).
- A Sankey or an organization chart whose two columns spell a name in two ways (`Nord` as a source, `NORD` as a destination or as a manager) draws one node, with all that goes through it, in BIcraft and in Power BI: the
  flows were split between two nodes, and everyone under such a manager was drawn without one (G420). An organization chart of more than 1,000 people keeps the top of the tree and says how many are not drawn, where it kept the first
  rows and drew people whose manager was among the others as if they had none (G534).
- See records under a filter on a measure lists the rows of the points shown only, when the visual groups by a table whose relationship filters both ways (G49).
- An average, median, least, greatest or percentile line follows a value shown as a percentage of a total: it was no longer drawn (G309). A Gantt's today line stands on the day set by *As of date* (G676).
- Titles and buttons bound to a measure follow a format such as `0.0,, "M€"` (G345); a measure formatted as `Currency` has the currency sign of its language (G517); the web viewer writes the names of days and months as `FORMAT` does in every culture (G646).
- The HTML page: a click on a table's row filters the page by its own identifier, however long; past 2^53 it filtered by a neighbour's, or by none (G646).
- A list of calculation items is no longer shown, out of order, while the rows that a role keeps could not be read: the visual says why (G873).
- Short dates in the Arabic of Saudi Arabia and Morocco and in Hebrew, and the separators of Morocco, are those of Power BI Desktop (G516).
- Templates: a share with nothing on target (no line on time, no ticket answered in time) shows 0 % instead of nothing (G534).
- A color scale whose maximum is a percent says that Power BI Desktop draws no color for it; 100 % is written as the highest value (G54).
- A table of more than 5 million combinations with a value that is there without a row (`COUNTROWS(Sales) + 0`, a constant, `ISBLANK`), under a filter on the sales and relationships that filter both ways, shows, scrolls and exports every member: it left out,
  without a word, the products that the sales kept have none of, the blank one among them (G1079).

**Filters and relationships, as Power BI Desktop answers** (checked beside Desktop 2.161.851.0 on 2026-12-28, as the lines on hours, ranks, `ROUND` and `RATE` above)
- A table or a slicer of columns alone under a filter on a measure, over DirectQuery, leaves out the blank member of the sales without a match, as over imported data, where the database groups the rows (G986, G1079).
- In a query whose own column (`DEFINE COLUMN`) holds decimal numbers in some rows and texts in others, a second column made from it took the numbers for dates.
- **An infinite value** (a number divided by zero) is written "Infinity" in cards, tables, labels and totals, as in Power BI Desktop, and a chart draws it to the end of its axis. It was a blank, and the total of the column was 0, a figure nobody computed. Exports to CSV and Excel have it too (G1086).
- What is not a number (zero divided by zero) is compared, ranked and put among the least and the greatest as in Power BI Desktop: no comparison holds with it, `MAX` gives it and `MIN` does not. It counted as equal to every number, so that `FILTER(T, T[x] >= 1)` kept its row (G942).
- `TOPN(1, T, T[n], TRUE())` gives the least value and `CONCATENATEX(…, FALSE())` goes from the greatest: a call of `TRUE` or `FALSE` after a key was taken for one more key (G1038).
- `OFFSET` and the other window functions stand at the value of the visual's cell when the filter of another table hides its row, where they gave a blank (G1007). The least or the greatest of an `IF` with a fixed decimal number in one branch is one: `MINX(…) / 7` is 0.1429 and not 0.142857. `STDEV.S` of one fixed decimal number is an error, not a blank (G988).
- The root of a decomposition tree filtered by a measure is the total of the groups the filter keeps, as in Power BI Desktop: it was that of everything (G1134).
- Short dates in Egypt, the Emirates and Jordan have two digits (`01/03/2025`), and Algeria and Tunisia have their own (`01-03-2025`), with their names of months and their currency, as in Power BI Desktop (G988).
- A query that defines a column under the name of one a role hides from its reader is refused, as in Power BI Desktop (G1081).

**DirectQuery**
- **A share of the total under last year's, or under any filter that a `CALCULATE` around it sets, is divided by the total under that filter**, as in Power BI Desktop. `CALCULATE([Share], SAMEPERIODLASTYEAR('Date'[Date]))`, `[Share]` being a part of `CALCULATE([Sales], ALLSELECTED())`, divided last year's value by *this* year's total: 0.18 for 0.86 in our example, without a word, in 0.15.2 too.
  The same under a calculation item of last year or a change from it, which was an error where the share was an item too. `ALLSELECTED` takes away the filters of the visual's groups and of iterators alone ([the rule](docs/formats/dax-functions.md#what-allselected-goes-back-to-2026-12-29), G1062, G986, G1053).
- **A share of the total in a visual filtered by a measure** is a share of what the visual shows, in the rows as in the total: the rows were divided by the groups left out too, and did not add up to one (G1130).
- **A matrix with columns filtered by a measure** keeps the rows whose total passes, each with all its columns, as Power BI Desktop. The condition was on each cell, so that some went blank and the totals with them (G1130).
- A table of columns alone whose conditional formatting reads a measure shows the rows it has without it: two columns of two tables were crossed, every category with every product (G986).
- An item that a measure names, `CALCULATE([Sales], Show[Item] = "total")`, takes the place of the one chosen in the slicer in the totals by `ALLSELECTED()` too (G1062).
- `CONCATENATEX` puts a blank before a zero that ties with it; `MATCHBY` over a column that a function of tables made is refused, where it gave the same row to every one (G942, G986).
- **The line of a combo chart with a legend** (sales by channel in columns, margin % as the line) is the measure's value for each category of the axis, as in Power BI Desktop. It was the sum of the legend's values, or their plain mean for a percentage: a distinct count of 16 was drawn as 41. So are its labels, its tooltips and its error bars, in small multiples too.
  **The number in a donut** and **the columns of a waterfall with a breakdown** are the measure's own as well. In the window, the browser, pictures and PDF. Sums are drawn as they were. Versions up to 0.15.2 have the fault (G1170).
- **A pie or a donut with a field in Details** draws a slice for each member of it, in the colour of the legend's member. It drew the first member alone, for a sum too, with percentages and a total of that member, and nothing said it. In the window, the browser, pictures, PDF and the HTML viewer. Up to 1,000 slices are drawn, each with its true share; past that, a line says how many are not (G1193).
- **In the HTML viewer** (`bicraft-cli view` and a server's reading page), a chart whose axis is opened by a level or drilled into draws each member of every level shown; it drew the first level alone, the sum of what was under it. A ribbon chart with small multiples has its panels; it drew one chart of their sum. The window, the browser app, pictures, PDF and exports were right.
- **The line of a combo chart with a legend no longer disappears when you click in another visual**: it is drawn again through the values of the part lit, on an axis of its own, and its tooltip has that value (G1180). In the HTML viewer every
  highlighted combo draws its line so.
- The number in a donut of several values without a category is the first value (14, where it was 45 for 14, 30.87 and 29.0 %); with a negative slice, which is not drawn, it is the measure over everything (G1180).
- In a waterfall with a breakdown, the "Other" step takes the rest of the change, so that the steps end where the next column does; of equal changes, the first item in the field's order is kept (G1180).
- An axis with five levels or more open has a mark for each member of the last one; it added them up under the fourth (G1180).
- A category whose columns have no value is no longer on the axis of a combo chart with a legend; a line chart with a legend and its values on the secondary axis alone draws a line for each member of the legend, its axis on the right (G1180).
- **A matrix with columns filtered by a measure that it does not show** keeps the rows that Power BI Desktop keeps. Rows were missing, without a word, where a cell was blank: the measure of the filter is worked out over the cells that show a value, and the totals are of the whole rows kept (G1181).
- **The line of a combo chart with a legend**, filtered so, is that of the groups that have a column: 5, 3 and 5 products in our example, as Power BI Desktop, where it was 5, 8, 3 and 9 (G1181).
- **A click in another visual** lights up its part in a chart filtered to its N largest. The N largest were looked for again in what was clicked, so that nothing was lit, or another part (G1183).
- **The export of the data** of a matrix with columns, or of a combo chart with a legend, filtered by a measure has the rows that the visual shows; a condition on each cell chose others (G1181).
- Over PostgreSQL, MySQL and MariaDB in DirectQuery, a matrix with columns filtered by a measure keeps every cell of the rows that pass: the source left out the cells that do not pass alone (G1130).

### Fixed: stops, refusals and files

- An export to Excel of a value whose format has a long text (some 120 characters) was a workbook that Excel does not open; such a cell has its value without the format (G1106).
- On Linux, BIcraft is no longer ended by the system on a computer where other programs hold much of the memory: it now takes three quarters of what they leave, looked at again as it works, not of the
  whole. What does not fit is refused in words that say so, a calculated column or table of tens of millions of different values too, when the file is saved, which stays as it was. On a computer of 4
  GB of which 2 were taken, a table of 30 million rows by three columns ended 0.15.2; every step of a session is answered now (G1068).
- On Linux, BIcraft could stop at once, very seldom, while it read from an address on the web or a cloud service, a sheet of a workbook, or served a request: a fault of the system's C library before its version 2.43 (Ubuntu 24.04 has 2.39), met when a thread
  ended at the moment it was let go. BIcraft no longer lets a thread go in that way (G941).
- **Files opened in other programs hold the texts of the model, to the character** (G1106; 0.15.2 has these faults):
  - An export to Excel kept a carriage return as a line feed, so that a text of several lines from a Windows source was no longer equal to its source in a lookup or a comparison; a control character was dropped.
  - The model document in Excel could be a damaged workbook where a description has some 16,400 emoji or more, or other characters that count twice in a cell.
  - Translations exported to Excel cut a text of more than 32,767 characters without a word, and the import then replaced the whole text by the cut one. The export says so now, and the import keeps the whole text.
  - The model document in Markdown showed `&amp;` as `&`, a description that starts with a tab or `1.` as code or a list, and, as in HTML, joined the lines that a carriage return alone separates.
  - A JUnit report joined the lines of a test's name.
- A question whose groups do not fit in memory is answered, a part of the groups after the other, where it was refused, sometimes after most of a minute: a count, a condition, an average or the first rows over millions of customers and products.
  On a table of 10 million rows with a limit of 1 GB, eleven such questions are answered in 0.04 to 6 s. More than 50 million groups are no longer refused either: some 50 s on 100 million rows. Counting the different values of a calculation is three times faster (G1003, G932).
- A total past 922,337,203,685,477.5807, the largest fixed decimal number of Power BI, is shown: the exact amount, with a note under the visual, in its tooltips and beside a query's result that says Power BI Desktop shows another value there (it goes round to a wrong one
  without a word). The whole visual was refused before. Agents and the command line read it in `past_currency` and `warnings`. A calculated column cannot hold such an amount: the error names the column and the row (G820).
- The time limit of a question and the stop button hold where they came late: a question that asks whether each row is in a list (`IN`) of millions of values stops within a second of its time, where
  it went on for up to six on 10 million rows, and what it holds meanwhile counts against its memory cap (G1060). A query that defines thousands of measures that read one another is checked several
  times sooner (G1088).
- A distinct count by many groups can no longer wait for ever when several threads read it for the first time at once (G863). `RANK` over a million rows, many of them equal, could run for minutes past the time limit: half a second now (G930).
- A project over local files saved by 0.14 or before, opened again, says **Data not loaded** in the status bar; a click names the folder of its files and leads to **Allow and refresh**. Only the Data view offered it (#50).
- A new model saved as a `.pbix` keeps its diagram and its settings at the next save, which took them out of the file (G839). A project saved as a `.pbix` or a `.pbit` keeps its data-load options; a `model.bim`, which has no place for them, says so (G106, G479).
- A project made and refreshed by BIcraft keeps its rows when a column is renamed: opened again, it asked for a refresh (G706).
- When the recovery of unsaved edits stops at one that is refused, the edits after it are no longer lost: they are still offered, until you discard them (G1050).
- On `bicraft-cli serve`, somebody's long question no longer stops a report for everybody. An editor's change, save or refresh waited for it to end, up to two minutes, and all who asked after that change waited too: the change now goes through in about a third of a second, readers
  are answered at once, and the long question goes on beside them, begun again on the saved file (G1066). An agent that goes away while its command waits no longer keeps the others waiting (G1066).
- On a server short of memory at the moment it reads the rows of a role, the readers of that role were shown nothing from then on, until the model was edited or the day changed, with words that said the role could not be applied. The rows are read as soon as there is room, and the words say it is the memory (G1108).
- A table visual of more than 5,000,000 rows is shown when a column has blanks: it said "more than 20000 combinations of grouping values to evaluate" (G850). A question refused for want of memory says so (G960).
- A table by four to eight columns of many values, filtered down to one, two or three rows (one order, one customer), could show an internal error instead of these rows (G1038).
- A query that redefines a measure of the model (`DEFINE MEASURE`) which other measures read is answered: they keep the model's definition, the query reads its own (G956). `NAMEOF` takes `TABLE`, `COLUMN`, `MEASURE` and `MINIMALLYESCAPED` in a query (G956).
- A calculated table made by `table.import {dax}` follows the renames of the columns it reads, which made its save fail (G479). A table of a `.pbix` whose columns are all removed has no row before the save either (G696).
- The error of a calculation item that is applied within itself names the item, and says how to write it (G1088).
- A workbook, a Parquet or a PDF file at a web address is listed as the file is, instead of as unreadable text (G740).
- Opening `Nope.pbip` in a folder that holds another project says that there is no such file, instead of opening the other one (G618).
- A damaged file of aggregations in BIcraft's cache folder could stop the program when a report was opened; it is now ignored and written again (G968).
- Files and queries made very deep no longer end the program (G1136): an SVG picture of a thousand groups one in another, in a report or in a column of images; lists, records or functions that a query puts one in another a million times and more, when it compares them or is done with them.
  Such a picture is left out past 64 levels (drawing programs make a few dozen), and the query gives its result. A Power Query expression of a million operators in a row is refused in words.
- On Linux, another program of the same session could cut the app off from the screen reader and from the contrast setting with a malformed message, until it was started again (RUSTSEC-2026-0724, G929).
- With little memory, a table is no longer refused for the memory that counting its rows would take: its first rows are shown (G1154).
- **A model file (`.bim`) made into a `.pbix` keeps its tables in Power BI Desktop.** When the file did not say its data source version, Desktop opened the result with its values, then dropped every table that Power Query loads at the first refresh. The conversion, to a project or a `.pbit` too, now adds what Desktop needs and says so.
  A file converted by an earlier version is put right by converting it again (G1156).
- A model file with an empty list (`"roles": []`) is saved as a `.pbix`: it was refused (G1157).
- A visual refused because it took too long is tried again when it is asked for later: it stayed refused until the measure or the data changed.
- Many measures that read one another, each written very deep (a hundred `IF`, `SWITCH` or variables one in another), could fill the stack, which ends the
  program without a word. They now have several times the room they take (G1194).

### Opening a report

- A report opened again shows at once the page, the slicers, the filters and the values it last showed, while its data loads; each visual is then computed and replaced where it differs, and the status bar says when the page is up to date. A table scrolled down or a
  cell selected stays as it is, and a screen reader is told of each visual being updated. The values are kept on your computer for you only, never in the report (G936, G985).
- A large `.pbix` that this version saved, or that was already checked on this computer, shows its first figures without being read whole first. What a figure is made of is checked before it is shown, and the rest of the file afterwards: a file damaged elsewhere says
  so a little later. A file seen for the first time that another program saved is still checked whole first. `BICRAFT_CHECK_LATER=0` checks every file whole first, as before; `1` answers first whoever saved it, and a damaged file may then show a wrong figure until
  the check ends (G951, G852).
- A large `.pbix` answers its first question sooner, and the first one about other columns too: only the blocks, and for a short list only the rows, that a question names are read, together, and most first answers take less memory. A slicer on a table related by a
  column of texts takes 0.2 s instead of 1.0 on 10 million rows (G852).
- A project opened again, whose tables BIcraft kept from the session before, takes about half the memory it took (608 MB instead of 1,082 on 10 million rows), reads them back sooner and answers most questions faster. The tables kept by an earlier version are loaded once
  more (G904).
- A total, an average, a median or a count of a whole column is found once and kept until the data are refreshed or edited; a `.pbix` opened again gives such a card without reading the column. Nothing is kept or given under a role. `BICRAFT_FACTS=0` turns this off (G952).
- What BIcraft keeps on your computer from one session to the next (rows of loaded tables, sums and counts, what reports last showed, files already checked) is in one place, File › Options and settings › Options › Kept on this computer: the room each takes, whether
  it is kept, and a button that removes it. Together they take 8 GB at most, or what you choose, instead of up to 12; what was used longest ago goes first. What was made of a file goes once the file is deleted, renamed or closed to you, where it stayed up to 30 days
  or more. The command line and agents have the same in `view.kept` (G976).
- A portable copy no longer keeps the sums of your data and the checksums of your files in its own folder, nor a server those of its workspace in its user's, unless `BICRAFT_AGG_CACHE` and
  `BICRAFT_CHECKED_FILES` name a folder; the sums that 0.15.2 kept beside a portable copy are removed. On Linux and macOS the sums kept can be read by you only (G976, G1050).
- From 0.15.2, nothing is to be done: files, projects, settings, recent files, unsaved edits, and a server's logins and views are found as they were. What 0.15.2 kept of loaded tables and sums is made again, and its files are
  removed. A file saved by this version opens in 0.15.2 with the same figures; an unsaved edit that 0.15.2 does not know stops its recovery there, and it says which: save before going back (G1050).

### Saving and refreshing

- Saving and refreshing a very large `.pbix` takes much less memory: a model of 100 million rows with texts is saved on a computer of 16 GB, where it was refused, and one of 60 million rows takes 4.8 GB at most instead of 6.7, in the same time. What is made and not needed
  yet waits in a temporary file (`BICRAFT_SPILL_DIR` says where), of which nothing stays. The status bar, and `bicraft-cli` on a terminal, say which table is being loaded or written (G438, G830).
- A `.pbix` whose data takes 4 to 8 GB once decompressed can be saved again and refreshed; it could only be read (G438).
- Refreshing a large project (`.pbip`) takes much less memory and about half the time: 10 million members in 35 s with 0.8 GB at most, instead of 69 s and 7.7 GB. A project of 60 million rows is refreshed, where a table over 50 million rows, or one with a lot of text, was refused.
  Opened again, it also takes a quarter of the memory. The data file is the same (G438, G916).
- Large tables are saved in less time, in no more memory: on the largest of four files of 10 million rows a save takes 15 s, for 19 in 0.15.2, and a refresh 26 s, for 33. On two of the others a refresh takes longer than it did (5.2 and 16 s, for 3.3 and 6.5), for the visuals computed after it. Tables with
  long texts that never repeat take half the memory or less, in one partition or several. Tables just imported from local files are not read again for a save (G838, G806, G821).
- Saving a `.pbix` to which you add a calculated column is five to seven times faster on large tables: 1.2 s instead of 8.2 for 30 million rows, on two cores and 4 GB. A column of 10 million different values takes 8 s instead of 24, and 0.8 GB instead of 1.5 (G1068).
- Saving a `.pbix` whose tables are related by millions of different identifiers takes a third less memory, in the same time (G974).
- A `.pbix` saved by this version is read faster, and its file is up to 8 % larger: numbers that hardly compress are stored so that they are read at once, and each block of data says a checksum of its
  own. A file read cold gives the first answer on other columns a quarter sooner. Power BI Desktop 2.161.851.0 opens, refreshes and saves such files (G950).
- Saving a `.pbix` with nothing to save leaves the file and its backup as they are (`unchanged` in the result of `file.save`) (G839).

### Getting data and Power Query

- Power Query editor, Combine files (Home, and the menu of a folder's Content column): pick an example file and what is read in it, see its first rows, and every file of the folder is read the same way and put one after the other; change *Transform Sample File* and the
  change is made in every file (G67).
- Power Query editor: Split column by positions and where letters or digits change (`redGreen`, `AB12`), Copy on a column's header (Ctrl+C), and the View tab's Query settings, Formula bar, Monospaced and Show whitespace (G67).
- Local files load sooner and in less memory. A table of 1 million rows added to a new model answers its first question 0.05 to 0.14 s after a CSV file is chosen, for 0.10 to 0.45 in 0.15.2, and 0.03
  to 0.07 s after a Parquet file, for 0.06 to 0.31; on 10 million rows of Parquet files the first answer comes a quarter sooner. Tables with long texts that never repeat gain the most (9.6 million
  rows answer their first question after 3 seconds instead of 9); renaming, reordering, choosing or typing columns costs nothing any more; several large tables are related without reading their files
  again. Each column is prepared when a question first reads it, the others while BIcraft is idle: the first question that reads a large column takes the time of preparing it, and small models may
  take more memory while they load (G927, G806, G829).
- A model just imported takes about 40 % less memory from some millions of rows on, and columns of many different numbers a third of what they took (G844, G829, G862, G800). A table of a hundred million rows with texts, imported from a Parquet file, answers questions on a
  machine of 16 GB; every question was refused (G830). An import too large for the memory limit says so at once, and how much is missing (G845).
- PostgreSQL: a large table (32 MB or more) is read by up to four connections that see it at one moment; the rows and their order are the same (G854). A *Changed Type* step at the end of a query over a database no longer has the whole table held when a `.pbix` is refreshed:
  about five times sooner on three million rows (G855).
- DirectQuery: a source that the network failed is asked again by itself, 30 seconds later, instead of showing its error until a refresh; what the other tables gave is kept. The status bar and each answer say when the rows shown were read, and `max_age_seconds` of
  `view.set_direct_query` has them read again past the age you choose (G1004).
- DirectQuery reads fewer tables, statements and rows: a chart of the sales by month no longer reads the keys of every other table with a date, nor a measure the side of an `IF` that no row needs, nor
  a filter on rows of the sales the products and days they lead to, nor a filter the tables that it does not filter. A table too large that the answer does not need is no longer a refusal (G1005).
- Databricks: with external links allowed (`--external-links`), results come as Arrow files read four at a time instead of JSON read one after the other, and are never held whole in memory. Tested on a server of our own, not on a real workspace (G856).
- Power Query: a function type written as Microsoft's guide to documenting functions does (`x as (type text meta [Documentation.FieldCaption = "Name"])`) is read, where the whole query was refused, and the documentation given to
  a function by `Value.ReplaceType` is there for `Value.Type`. `[Error][Detail]` holds what the error is about (the record, the list, the key and the table, the operands, the name of the missing column) where it was null, and the
  metadata of a value goes through `List.Sort`, `Table.AddColumn` and the other functions and steps that only move it (G586, G331).
- Power Query: `Table.Distinct`, `Table.Group` and `Table.Combine` keep the metadata of the cells, and `try` finds the details of the error of `-"a"` and of `1 and true` (G1042).

### Measures and visuals that answer sooner

- **Every figure is computed by a new engine**, whatever the question: a table, a visual, a role, a calculated column. The answers and the messages are those of before, but for what is told above. Exports of a visual's underlying data that were refused for their time or their number of combinations are
  written: of 36 in the built-in templates, 33. A question over tens of millions of rows made by the query itself is answered, where 2 million was the limit, and a rank of each row of a million that never ended takes under half a second. `BICRAFT_BATCH=0` gives the former engine
  back (G868).

In what follows the figures are the same; each time is BIcraft's own, before and after, on synthetic data, measured for each change as it was made.

- A long table shows its first rows, and exports them, without the others being computed: they are found among the first values of its first column, and its rows are counted. On 10 million rows the first 30,000 rows
  are exported in 0.1 to 0.3 s, for 0.3 to 1.0 in 0.15.2 (G1078). Two such tables are refused where 0.15.2 shows them: by a column of the facts with a sum made row by row, and by a long text at the opening of a large file (G1168).
- **Lists and tables of many rows**: the first rows by any columns, a page deep in the list, a filter on the whole table, the rows of a few identifiers come in milliseconds on millions of rows, where they took seconds, and a page no longer holds every row in memory
  (G800, G809, G833, G818, G746, G925). A table that shows an id with its name and its town takes a quarter to a tenth of the time (G952).
- A table by several columns of many values (customer, day and product) shows its first rows, and those deep in it, in about a fifth of the time and half of the memory: 4 s instead of 23 for three places of a table of 30 million rows, on two cores (G1068).
- **Slicers and filters**: one that keeps few values reads only their rows the first time, up to 15 times faster over 10 million rows (G810); a search for a piece of text in a column of millions of texts answers 3 to 12 times sooner (G801); a condition such as
  `Sales[Amount] > 10` on many different numbers takes 3.3 ms instead of 21 on a million rows (G946); conditions on several columns, or computed from two, take half the time to a fifth (G913, G868).
- **Running totals and periods written by hand** (`FILTER(ALL('Date'), 'Date'[Date] <= last)`), a value beside last year's or the year to date, a sum beside its running total or its average by
  customer, and sums side by side under different conditions (online and in shops, their difference, their share): the data are read once for the whole visual instead of once for each cell. Over 100
  million rows, the difference of two kinds and its change since the month before takes 63 ms by month (168 in 0.15.2), and a sum of a year beside last year's, its year to date and a share 73 (208)
  (G804, G824, G1058).
- **Ranks and best of each group** (`RANKX`, `RANK`, `ROWNUMBER`, `INDEX`, `OFFSET`, `WINDOW` with `PARTITIONBY`, and those written with `COUNTROWS` over `FILTER`): tens of thousands of rows are ranked in milliseconds, where a query was stopped after 30 seconds (G833, G805).
- **Averages and counts for each member** (`AVERAGEX(VALUES(Sales[Order]), [Total])`): 10 million values take a hundredth of the time and a tenth of the memory (G801); the average of each member's least value is read on every core, 119 ms instead of 416 (G868); rows above the
  average of their own group (G833, G946) and members without a row in the facts (G833) are found in one or two readings.
- **Expressions row by row**: `SUMX`, `AVERAGEX` and `COUNTX` of an `IF`, a `SWITCH`, a `DIVIDE`, a product or a `FILTER` answer about twice as fast, up to ten times through a many-to-many
  relationship (G686); with a unit, as `DATEDIFF(…, DAY)`, or variables of their own (`SUMX(Sales, VAR x = … RETURN …)`), they read the rows once, and what they gave each group is kept for the next
  question (G1078). `XIRR` over a million cash flows takes 0.2 s instead of 4.9 (G925); products of whole numbers past 2^53 five times less (G946). A column made in a query from one or two others
  (first letters, hour, month, `FORMAT`) is computed once for each value (G848).
- **Sums, extremes, medians and distinct counts** of columns of many values: sums 3 to 7 times faster, deviations of amounts 6 (G810); least and greatest by group several times (G824), and told without reading when the numbers rise from row to row (G925); medians and percentiles
  up to 2 times (G813). Facts written in the order of their dates are summed faster by day, month or year (G824).
- **Totals by a column that rows lead to several values of** (the panels of a respondent, through a bridge table): on 100 million rows, a table of four columns shows in 2.2 s instead of 6.9 (G1003).
- The first rows of a table by two or three columns of a large table, sorted by them, no longer need every combination to be made: on 100 million rows, customer, day and product show in some 3 s and 3 GB on four cores;
  on 10 million rows, in 0.02 to 0.14 s. A measure that also reads other rows (`ALL`, last year) is included (G992, G1003).
- The first question that sorts a column of millions of long names (a table by customer, a list of addresses) puts them in order faster where the names are alike but for their number, whatever their letters: only those that may be among the first are looked at closely (G992).
- **In the window, a table of a million rows**: the Data view shows its first rows in 0.10 s instead of 0.24, a jump far down the table takes 0.18 s instead of 0.38, and its sort by a text 0.21 instead of 0.41. Everything else in the window is as quick as in 0.15.2 (G1118).
- Long tables show their first rows sooner. Over 10 million rows, a table by a date, two names and a column of the facts, where relationships filter both ways, takes 0.3 to 0.6 s for 3 to 7 in 0.15.2; a table of the rows themselves with a long text, 1.4 s for 11.
- A sum or an average made row by row (`SUMX(Sales, Sales[Amount] * 1.1)`) beside last year, to date or as a running total is computed in one reading of the rows: on 10 million rows of sales, a matrix of the change since last year by range and year takes 0.15 s, for 0.31 in 0.15.2 (G1178).
- A table too large to show, because its measure has a value even where there is no row (`AVERAGE(…) + 1`, `COALESCE(…, 0)`, a text, a rank), is refused at once: 0.01 s on 1 million rows and 0.03 s on 10 million, up to half a second under a filter. On 10 million rows 0.15.2 took 1 s, up to 2.5 s under a filter, again after each edit, save and refresh (G1184).

### BIcraft's own visuals

- No visual is an empty box without a word any more: a chart, a map, a table or a slicer that a filter or a role leaves without a row, a chart of blanks, a pie of zeros, a KPI without a trend axis, a visual of BIcraft's too small to draw say why, in the app, the exports and the HTML page, in the nine languages.
  A visual whose fields a role hides said "Add fields to show data in this visual"; it says that it can't show its data. The HTML page drew made-up values for a visual whose measure is in error; it gives the error (G1065, G1086).
- The seventeen can be small, from 120 x 80 pixels for the drawing itself (170 x 160 for a visual with a title and the margins of BIcraft's theme), in BIcraft and in Power BI: a calendar, a dumbbell, a scatter or gauges in a low or narrow place draw their data instead of nothing. Axis titles go first, then the legend, then every other name; no value lies over
  another, none is cut, and the items without room are counted on the visual. At ordinary sizes too, names and values that ran over each other or were cut to a letter are left out (Spec, Marimekko, box plot), and a waterfall writes the values that have room, where it wrote none if one had not (G1016).
- The bullet, dumbbell, box plot and Gauge / KPI+ scroll to the items without room, in BIcraft and in Power BI: with the wheel, a finger, a bar or the keys. The line under the drawing says which are in view ("Categories 6–10 of 30"), the axis and the legend stay in place, and the
  scale is that of all the items; they were counted, not reached, and at most 100 to 200 were drawn. A picture or a PDF counts what it leaves out. The Spec visual's small multiples too small to draw are counted (G1017, G1016).
- The BIcraft Spec visual takes the format options of BIcraft's other charts: the colour, width and style of the gridlines, the axis line's colour, a plot area, a border on the marks, and a legend with a title and at the left or right. The organization chart, Venn diagram,
  Sankey and dumbbell take a border on their marks. Reports made before draw as they did (G151).

### Languages

- German, Spanish, Japanese, Brazilian Portuguese and Simplified Chinese: the 99 phrases added since 0.15 are translated, and 68 older ones are corrected: one name for a redacted copy, one word for a sign-in in Portuguese, the punctuation of Chinese and Japanese.
  No native speaker has read them yet (G257).

### Server, scripts and agents

- Several people who open or ask the same report on `bicraft-cli serve` slow each other down less: what one question works out serves the others at once. Four people asking at the same time get up to 2.3 times as many answers, 4 times as many of questions asked before, on
  tables with a large dimension; the others get what they did (G836).
- Readers who hold the same role no longer wait for one another on `bicraft-cli serve`, nor do those of a project that the server refreshed: while one of ten asked a question of several seconds, a click of the others on such a project took as long as the question, 20 s in 0.15.2, and takes 18 ms at the median now.
  Somebody who leaves while the rows of a role are being found is no longer told that the role cannot be applied (G836, G1104).
- `bicraft-cli serve` asked by several people at once keeps closer to its memory limit, and no longer refuses a question because the others hold the memory: the question waits for its turn. On two models of 10 million rows, four people under a limit of 1.5 GB: none refused, where up to one in thirteen was (G961).
  **The pods of the Helm charts now get the memory limit, half of it and 256 MiB**, not 64 MiB more: with a `memoryLimitMiB` of your own, the pod asks for more memory. The defaults change with it (chart 1152 MiB; sizes 320, 1152 and 5280), and a server without a limit takes two thirds of its container but for 256 MiB.
- On Linux, `bicraft-cli serve` gives the memory that questions used back to the system a second after the last one: 230 to 280 MB held instead of 460 to 640 after heavy questions on 5 million rows, 120 to 140 once the file is open (G1067).
- New commands: `view.kept` (what is kept on this computer) (G976) and `query.combine_files` (G67). `model.data_state` lists the tables without rows in `missing`, and `files` says that a refresh needs a `data_root` (#50); `older_rows` in a query's answer names the tables
  whose rows are older than the model (G706).
- Ctrl+C ends `bicraft-cli view` once what the report shows was kept, with the exit code 130, as other programs stopped so (G985).
- On a server whose memory is nearly all taken, two people who need the same figures at the same moment no longer wait for each other until the time of one of their questions is over: the one served first goes on at once. A question that parts of its groups could answer is asked again
  once the others give their memory back, where it was refused as too large for its own share (G1154).

## [0.15.2] - 2026-12-26

A corrective version: 0.15.1, the redacted copy made another way (`bicraft-cli redact`, `file.redact`, File > Export >
Redact a copy), and one wait that could last for ever. A model's documentation with its queries redacted (`model.document`,
`m_source: "redact"`) uses the same search, so it replaces more than in 0.15.1; what the search does not recognise stays in it (G882).

**Who is concerned.** Anyone who gave a redacted copy to somebody else, whatever the version that made it. **What to do.** Make the
copy again with this version, and read the lists it gives before you share it. If the earlier copy left your hands, change the passwords and keys that the
queries of the file hold, and, for a copy made from a project (`.pbip`), consider that its reader may have rows you had removed since.

### Changed

- The redacted copy keeps what is known to be harmless and leaves out or lists the rest, where it looked for what a secret looks like. The
  text of the queries and parameters is no longer in it (each gives the same columns and types, and does not refresh), nor are the comments of
  the formulas, the descriptions, the annotations of tools, the settings of the data sources, the synonyms of Q&A and a project's script tabs. The
  stored rows, the names, the formulas and the report stay: measures and visuals give the same values (G876).
- The answer of `file.redact` says what was left out (`left_out`), what is kept on purpose (`check.kept`) and what is kept and checked by nobody, each with
  its place (`check.unchecked`): stored rows, texts of formulas and of the report, pictures, fonts, custom visuals. `check.summary`
  is their number by kind, what is most likely to tell something first. `verified` is always `false`
  and `check.survivors` is gone, since no reading proves that a copy holds no secret; the app and the command line say so (G876).
- With the stored text values replaced (`--data`), the answer says what is kept: numbers, dates, logical values, names and pictures; the texts of
  the roles' filters are replaced too (G876).

### Security

- A redacted copy could keep a password, a key or the address of a source, depending on how its query was written, and say that it was verified. Its
  queries are no longer in it (G876).
- The redacted copy of a file that Power BI Desktop saved kept the path of a folder of the computer that saved it, which has the name of its user, in the
  stored data. It is replaced (G876).
- The redacted copy of a project had the rows of an older refresh when a later one had read newer rows. It now has the newest rows
  of each table, and none that a later refresh by BIcraft took out (G877).
- With the stored text values replaced (`--data`), those of a table with an incremental refresh policy were kept. They are replaced too, and a
  table whose texts cannot be is named (G876).
- The copy no longer keeps the old versions beside a project's files (a `.bak`, a hidden folder, the model in its other form), nor what the metadata
  database of a file keeps of deleted rows (G876).

### Fixed

- A PBIX of several tables could be refused with "the redacted copy does not hold the same model" (G876).
- A password joined from two pieces, a source called by one of the files' own words (`data`, `model`, `server`), or an account that is the name of a
  property stopped the redacted copy with "survives in the copy" (G876).
- Files with thousands of addresses are redacted in seconds; they took minutes (G876).
- The first question of a process could wait for ever when it came from several threads at once, while the cost of waking a thread was being
  measured (G829).

## [0.15.1] - 2026-12-26

A corrective version: 0.15.0 and the corrections below, nothing else. The wrong figures of
the first three lines came with 0.15.0.

### Fixed

- A measure over a period, read within a condition on another column of the calendar and again in another period, showed figures
  where it is blank, or wrong ones: with `[H1] = CALCULATE([YTD], 'Date'[Month] <= 6)`, a table by month of
  `CALCULATE([H1], SAMEPERIODLASTYEAR('Date'[Date]))` gave last year's running total from July to December (G822).
- The sum of a moving period (`CALCULATE([Budget], DATESINPERIOD(…))`) of a table related many-to-many to the calendar, a budget by
  month, counted each row once for each of its days; so did a second table, a stock, that reaches the calendar through the products sold alone,
  under a relationship that filters both ways (G730, G760).
- `FIRSTNONBLANK` and `LASTNONBLANK` over a calendar that holds a date on two rows, with `ALL` of the calendar beside them,
  showed the sales of another row of that date (G858).
- A report, a project or query tabs with two names that macOS takes for one file (`STRASSE` and `straße`, `é` written in two ways) no longer
  lose one of the two there: the second is refused, on every system, by a message that names both (G840).
- A table whose name holds a code point without a character (`U+FFFF`) is saved in a project on a Mac, which refused its file (G840).
- On a server whose workspace is given through a link, the open file can be saved when the workspace is full (G840).

## [0.15.0] - 2026-12-25

### Added

- An agent builds a report in fewer calls: the MCP tools `import_table`, `add_date_table`,
  `set_relationship` and `new_report`; `report.new {pages}` names the pages; `visual.add {title}`
  titles the visual (G46).
- `visual.add`, `visual.set_type` and `report.apply` understand everyday names of visual types (`matrix`,
  `table`, `column chart`); `visual.add` and `visual.bind` understand a role by its caption (`Values`, `Axis`,
  `Legend`) and a measure without its brackets (G46).
- An agent that drives the app can close a document (`ui.close {"what": "document"}`); one with unsaved
  edits asks first.
- Maps place 7,342 towns instead of 1,251, by their names in the interface's languages, and continents.
- The HTML viewer (`bicraft-cli view`) draws the maps, with their tooltips, clicks and keyboard, and the
  round marks of BIcraft's own visuals answer clicks there.
- The form that adds a shape map lists its properties, and how many locations each matches, before the map is added.
- On Kubernetes, a second controller can stand by and take over when the first stops or dies
  (`controller.replicas`), and a workspace can have read-only pods for its readers
  (`spec.readReplicas`). Off by default; tried in a one-node test cluster (G432).
- The Helm charts can keep the viewer's logins, the embed tokens' lists and what readers left in their
  reports across restarts (`viewer.logins.enabled`, `workspaces.pod.viewerLogins`).
- On a server, `"jwt": true` in an issuer's `introspection` asks the provider about its JWTs too, so a
  person signed out there loses access at once instead of when the token expires; Keycloak's
  lightweight access tokens work this way. The Keycloak, Dex and oauth2-proxy setups in
  [docs/auth.md](docs/auth.md) were run against the real programs.
- The Power Query editor makes a column from examples: type what one or two rows should hold and
  BIcraft looks for the formula, shows it with the values it gives, and says when none fits. It also
  calls a function query for each row (Invoke custom function), computes between several columns
  picked (Standard) and records what the queries read (Start and Stop diagnostics) (G67).
- A report can be made with the keyboard alone (G84): the start screen and the File view are reached by Tab, Ctrl+O and
  the arrows; the focus is never lost when a control goes away, a list closes or a file opens;
  Ctrl+Shift and the arrows size a visual, Left and Right a pane; Ctrl+Z and the other shortcuts work
  with the focus on any control; the commands and the suggestions under a text box are said to a
  screen reader, and so is where a visual moved to.
- DAX queries are answered from user-defined aggregation tables when they hold all the query asks, and
  a measure of several aggregations (`[Sales] - [Cost]`) part by part in a visual; the result says which
  tables answered (G190).
- 131 more DAX functions are evaluated, 437 of 472: every financial function but one (`PMT`, `XIRR`, `PRICE`…), the
  statistical distributions, `LINEST`, `EARLIER`, `ISONORAFTER`, `PATH`, `RAND`, `DETAILROWS`, `TOCSV`, `TOJSON` and 36
  more `INFO` functions (roles, hierarchies, calculation groups, translations…). A form Microsoft's reference leaves
  open is refused with the reason (G442).
- In the Power Query editor: Count rows, Detect data type (`query.detect_types`), Convert to list, Split
  column by number of characters, Group by with several aggregations, Go to column, and on a column
  header Drill down, Add as new query, Move and Replace errors (G67). A list previews as its values.
- The Data view clears every column's filter at once, and a TMDL script tab closes those at its right
  (G128).
- The HTML viewer writes the built-in report templates as the app does: numbers with their whole format string,
  also for a field renamed in a visual (`94%`, not `0.94`), axis steps, the look of a theme without a base
  theme, titles that follow a measure, the styles of tables, slicers and page navigators, a scatter's
  colours, and Gantt charts, as a picture (G315).
- The legends of BIcraft Marimekko, Venn, Calendar Heatmap, Scatter+, Line / Area+ and Dumbbell can have a
  title and stand at the left or right. A measure can colour the total and subtotals of BIcraft Waterfall+
  and the value of BIcraft Gauge / KPI+. Not opened in Power BI Desktop yet (G151).
- BIcraft Card, List slicer and Matrix have more format options: bold, italic and underlined texts; the
  cards' background, border, accent bar and spacing; the items' background, border and spacing; the matrix's
  alignment, indent, vertical gridlines and the colours of its row headers, values, shaded rows and totals
  (G151).
- A report page used as a tooltip follows BIcraft's own visuals in the HTML viewer too.
- A [user guide](docs/guide/README.md): twelve short pages, one task each, from a first report to sharing it on a
  server, with the files to follow them.
- **Refresh** asks before it reads files of the computer: a report opened again shows the folder of its CSV files
  or workbooks and refreshes once you allow it. It was refused, with no way on (G510).
- A reader who connects the desktop app to a BIcraft server sees the workspace's reports and opens one; the window
  said "Nothing open" until an editor had opened a report (G510).
- `bicraft-cli merge` merges two people's changes to a whole PBIP project, given as three folders or
  as two branches (`--git main feature Shop.pbip`, which only reads the repository). It follows a
  renamed table to its new file, takes a page or a visual as one object, then checks the
  result: a measure left without its column, two active relationships between two tables, a field a
  visual can no longer find (`file.merge`).
- `--on-conflict ours` or `theirs` writes one side's value where both changed one, so the merge opens
  at once.
- Arabic (Saudi Arabia, Egypt, United Arab Emirates, Morocco, Jordan) and Hebrew models have their own dates,
  month names, separators and currencies, from CLDR; before, they used English ones, and dates written day first
  were read as texts. Not compared with Power BI Desktop yet (G516).
- A CSV file whose numbers and dates are written with Arabic or Persian digits (`١٬٦٣٤٫٣٢`) is read as numbers and
  dates by `table.import`.
- `bicraft-cli serve --max-waiting-reads N` (64): past that many reads waiting for one report, the next is
  refused at once and told when to come back. `/metrics` counts those waiting
  (`bicraft_viewer_reads_waiting`), and `dax.memory` says what the answers kept for readers hold.
- Text files of other countries: `source.navigate` and Get data take the culture and the encoding a file is
  written in; numbers with separators between thousands, per cent signs, currencies or brackets and years of two
  digits are detected; Polish, Japanese and other files that are not Unicode are read in their code page; and a
  value that reads otherwise in another culture (`05/01/2026`, `1.234`), or not at all, is remarked before the
  file is loaded (G530).
- A project over a database or the web says when its data was read and why it is out of date (its query
  changed, another sign-in read it), offers to load it when it opens without, and names the sources before
  asking them. `model.data_state` tells the same to scripts; `model.forget_data` removes the rows kept (G270).
- The rows a refresh keeps in a project's folder are readable by their owner only, and never written before a
  `.gitignore` covers them (G270).
- A sign-in provider whose certificate a private authority signed can be used on a server: `ca_file` in its
  entry, `auth.config.ca` in the Helm charts. Web, OData, SharePoint, HDFS and SDMX sources take
  `BICRAFT_WEB_CA_FILE`. The certificate is always checked (G434).
- The named ranges of an Excel workbook are listed and loaded, print areas included; a text that a
  sheet's detected type does not read, such as a `Total` under dates, is remarked in Get data (G582).
- A refresh by BIcraft can apply a table's incremental refresh policy, as the Power BI service does:
  partitions by year, quarter, month and day, only the refresh period read again, detect data changes,
  an effective date, one partition alone (`model.refresh {apply_refresh_policy: true}`, `bicraft-cli refresh
  --apply-refresh-policy`), on projects, PBIX files and a server's workspaces (G590).
- An agent repairs a report in fewer calls (G602): `model.validate` warns of many-to-many relationships and of time
  intelligence without a date table, `report.validate` of texts too small to read, each naming the commands that
  repair it; `report.rebind {replace: true}` shows another field in a field's place everywhere in the report;
  `model.summary {expressions: true}` gives the DAX of the whole model.
- A PDF says what its charts show to a reader who does not see them: a chart without alternative text gives its
  title, its type and its highest and lowest values, and every chart gives its values as a table (`data_tables:
  false` leaves it out). Titles are headings, a text cut to fit is read whole, a table with alternative text is still
  a table, a slicer says what is selected; the files are smaller than before. The HTML viewer page does the same and names each
  visual (G604).
- `bicraft-cli SUBCOMMAND --help` for every subcommand, with an example, and shell completions for bash,
  zsh, fish and PowerShell (`bicraft-cli completions`). [A page](docs/cli.md) lists the exit codes.
- A command that Undo does not take back says so before it runs: in its button's tooltip, in its form, and to
  programs in `list_commands` (`not_undone`) (G478).
- Get data and `Excel.Workbook` read Excel's binary workbooks (`.xlsb`), those of Excel 5 to 2003 (`.xls`) and
  OpenDocument sheets (`.ods`) as they read `.xlsx`: sheets, tables, named ranges, dates (G583).
- `BICRAFT_VISUAL_SECONDS` (1 to 3600) sets how long the evaluation of one visual may take, five seconds otherwise:
  on a slow machine a heavy visual is shown instead of refused (G600).
- DAX date literals: `dt"2024-02-29"`, `dt"2024-02-29T10:30:00"` and `dt"2024-02-29 10:30:00"` are read in every formula and
  query, coloured, completed and formatted, over imported tables and DirectQuery ones; they were a syntax error (G585).
- The HTML viewer draws error bars, forecasts, anomalies, constant lines on a number axis, the names at the lines'
  ends, a pie's labels and the titles and rules of small multiples where the app does; its charts are read point by
  point from the keyboard (Ctrl+Right, then the arrows), and a screen reader is told their lines, forecasts and
  anomalies (G315).
- `BICRAFT_CA_FILE` names a company's own certificate authority once, for every data source, sign-in and
  server BIcraft connects to; the error of a refused certificate names it, and `bicraft-cli serve` says why
  it cannot fetch a sign-in provider's keys (G434).
- A sign-out at the identity provider ends the viewer's browser logins of that session, and its access
  tokens, when the provider tells the server (OpenID Connect Back-Channel Logout,
  `backchannel_logout_clients`; G435).
- DAX: `ALLEXCEPT` as a table (`COUNTROWS(ALLEXCEPT(Sales, Sales[Region]))`, `RANKX`, `FILTER`), `COUNTROWS()` for the measure's own
  table, `FIRSTNONBLANK` and `LASTNONBLANK` of a table of one column, and `USERCULTURE()`, the language chosen for the report (G442).
- What another program saves in a file that is open here (another window, an agent, the command line, Git, a
  synchronised folder) comes in beside the unsaved changes instead of replacing them, and the status bar says
  so; the window asks only when both changed the same thing. For agents and the command line:
  `file.take_changes`, and `changed_on_disk` in `file.inspect` ([docs/several-programs.md](docs/several-programs.md), G684).
- Opening a project says which files in it are the copies a synchronised folder kept of a conflict (G684).
- The checks say more of what is broken: a relationship, a sort order, a hierarchy or a role on something that
  is gone, two objects of one name, keys that repeat, relationships that match nothing, a filter in DAX on a value
  the data lack, queries that read one another in a circle, a library function given a wrong number of
  arguments, buttons, pictures and themes that lead nowhere. `report.validate {values: true}`
  (`bicraft-cli validate-report --values`) evaluates the visuals and says which give an error, show nothing or
  repeat one total (G681).
- The window says the engine's messages in its language: opening, saving, refreshing, a name that does not
  exist, a formula or a query refused, a sign-in. Names stay as they are and numbers follow the language; a
  message without a translation shows in English. The command line and MCP stay in English (G678).
- Get data opens a ZIP archive: the items of each file in it, and its CSV files appended when they have the same
  headers. The query uses Power Query's own functions only, and finds the file by its name at each refresh (G714).
- BIcraft goes through the proxy a company's network needs: the variables curl reads (`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`,
  `NO_PROXY`), File › Options › Network in the app (`source.proxy`), `--proxy` on a server and `network.proxy` in the Helm
  charts, with a user name and a password. It trusts the certificates of the system's own store, besides the bundled ones and
  `BICRAFT_CA_FILE` (`network.ca` in the charts). On a server, a proxy opens nothing its rules close
  ([docs/proxy.md](docs/proxy.md), G636).
- A server that signed its certificate itself is refused with what to do about it, and accepted once that very certificate is
  named, also when it is marked as an authority's; a database that cannot be reached says that the proxy does not carry its
  protocol (G618, G636).
- The query detail (`dax.evaluate {detail: true}`) says the evaluator's steps (`work_units`) and the rows it took one by
  one (`rows_one_by_one`), which show a query no scan answered (G738).
- ZIP archives of any size open, those of more than 4 GB or 65,534 files (Zip64) too, and a CSV file in one loads as fast
  as a file of its own without being held in memory. An archive behind a web address, in a folder or in a SharePoint
  folder lists its files as well, and a web address may give a file compressed with gzip (G714).
- A PBIX is saved after edits it refused: a table replaced by a TMDL script, columns and tables that exchange
  their names, a calculated column of another expression, a column of another type, a new DirectQuery table, a
  column removed from a perspective, lineage tags and more (G479).
- Shared expressions, query groups and a query's Enable load can be changed in a PBIX with data (G479).

### Changed

- Tables and matrices of many rows show their first rows sooner: a table of product and customer names over a
  million sales was made whole, then sorted, to show 500 rows; only the rows of the first names
  are read now. Sums by several columns, or of several columns
  at once, are computed faster, rows that repeat a few names are put in order faster, and a product's rank in its
  family reads the facts once instead of once for each family (G722).
- Year to date, last year, moving averages, opening and closing balances and the last day with data, by day, week or
  month, are computed for the whole visual from one reading of the table: two to three times faster for the
  median question of our bench at 1 M rows, up to 200 times where a balance or a moving year is shown by day and by another column (G760).
- The first visual or DAX answer after opening a large PBIX comes in about a third less time (10 million rows, 4
  threads), often in half. The file is still checked whole before an answer is given (G776).
- A sum or an average of decimal numbers is the exact one, rounded once: it no longer changes in its last digit with
  the visual or the grouping it is read from. Totals, averages and deviations of columns with nearly as many
  different numbers as rows are computed many times faster, `SUMX` over an `IF`, a `FILTER` or a product of such columns two to five times (G772).
- Counting distinct values is faster over tables of millions of rows: `COUNTROWS(SUMMARIZE(…))` over several columns by five to
  twelve times, distinct counts with a condition in the measure by four times and more, with subtotals up to three times, and `COUNTROWS(VALUES(…))` of a table
  that lacks some keys of the facts, which was read again for each cell (G758).
- Measures asked for each row of a large table (the value of each lot, the last report of each task, the next call of the same
  caller, a pupil's average of averages) are computed for all the rows and cells at once: visuals that were refused, or took
  seconds, on a million rows now show (G643). The answers are the same.
- A visual that reads many rows quickly is no longer refused as too much work: rows read by whole columns count for less (G643).
- Queries share more of their work among the processor's cores: groupings by texts, histograms, sums of fractions and
  row expressions gain most. A short query no longer waits for the tasks of a long one (G734).
- Visuals grouped through a relationship that filters both ways, or by a table with as many rows as the
  facts, are computed faster on large models, and so are distinct counts by many groups (G728).
- Sums and counts through a bridge table whose keys nearly all have their own members are computed 1.5 to 5 times as
  fast on models of 1 to 10 million rows, by member alone or with another column (G728).
- A report's page is answered faster: averages for each customer, new customers, moving averages, ranks
  inside a group and matrix subtotals read the data once or twice whatever the number of cells, and the
  visuals of a page apply their slicers once (G730).
- The first rows of a table by columns of many values, in the order of its columns, come several times
  faster from large data, most of all with a grand total, a ratio or a condition on a value: only the
  groups of the first values are made. The rows are the same (G686, G746).
- Importing a CSV file of 100,000 rows into the model takes 0.3 s instead of 2.3 s (4 threads, Linux), a view of a SQLite
  or DuckDB file loads three to four times faster in a quarter of the memory or less, and a refresh that
  recomputes the calculated columns of a large table takes about a third of the time. Linking a table
  not saved yet no longer loads all its columns (G236, G261).
- `list_commands` (MCP) and `bicraft-cli commands` answer briefly: ids and names without a filter, the
  parameters of the closest commands with one. `detail: true` / `--detail` gives the whole entries as
  before; `bicraft-cli commands` now prints `{"commands": [...]}` instead of a bare list (G46).
- On a server with `--allow-network`, a query no longer connects to the machine that serves, its link or
  its cloud's metadata service. A database on the same machine is named with `--connect-near IP:PORT`
  (repeatable), without which its queries are now refused (G436).
- On a server, a reader is no longer shown DAX query and TMDL script tabs an editor has not saved, is
  refused `edit.history`, `recovery.list` and `view.interactions` over MCP, and stops their own queries
  only with `dax.cancel`. A frame no longer offers a drillthrough to another report (G436).
- A page left open on a server closes its event stream within a second or so of its login or API token
  ending; an owner who ends every login ends the login links not opened yet too. One identity can no
  longer use up the logins, page views or exports a workspace has for everyone (G436).
- Totals by group over large tables are computed faster the first time, in 20 to 25 % less memory: on 10
  and 100 million rows the engine bench's queries take a quarter less time on average, a table with one row
  per customer half as long. A DAX query's answer sent to an AI agent (`bicraft-cli mcp`) is written faster:
  219,000 rows in 0.40 s instead of 0.73 s. Every result is the same (G31).
- Tables, matrices and charts of up to 5,000,000 rows (2,000,000 when several columns of many values
  group them) scroll to their last one, with the same subtotals, percentages, visual calculations and
  formats as smaller ones; a table with calculations, a matrix or a chart past 1,000,000 rows kept
  its first 1,000. A visual that shows its first rows only now says so, with how many there are, in
  the app, the HTML viewer and the exports; `report.render` and `report.export_pdf` say why in the
  visual's `note`, `visual.rows` in `unread` or `reason` (G165).
- A merge marks every conflict between git's markers, in JSON files too; before, a property both sides
  changed kept ours' value with a line on the terminal only.
- A merge also joins two fields added to one visual, two formatting entries, two queries or two
  calculation items, and the changes two people made to one visual of a legacy `report.json`. It keeps a
  new order of pages, columns or hierarchy levels, and the exact digits of every number.
- A batch of edits (`bicraft-cli run`, an MCP `batch`) copies the model once instead of after each edit: 200
  measures added to a model of 1,000 take 85 ms instead of 166. BIcraft's visuals for Power BI are exported
  twice as fast, the seventeen in 1.3 s instead of 2.8 (4 threads, Linux; G319).
- The window draws each frame with less work: on a page of 60 visuals, a quarter of the time it took; and
  it draws nothing while a visual is held still in the middle of a move or a resize.
- Many readers of one report on a server: a visual is evaluated once for all those who see the same rows,
  with the same roles or through a role that keeps the same rows for them, and an answer already known no
  longer waits for a slow query. The page shown comes first, the others after it. Fifty
  readers on a synthetic report of 1,900,000 rows: a step in 12 ms instead of 1.4 s (median), 1.1 GB instead of 2.0
  ([figures](docs/web-deployment.md#many-readers)).
- One reader's slow requests no longer take every place on the server, and what a reader who left asked for
  is no longer computed.
- `bicraft-cli serve` holds its limits more strictly: what queries build and what files hold once read
  counts against `--memory-limit`, on Windows and macOS too, clients that read answers too slowly are let go, and names with
  control characters are refused. Texts that a spreadsheet would run stay texts in exported CSV headers
  too. [docs/server-attacks.md](docs/server-attacks.md) lists what an exposed server is tried against (G568).
- BIcraft's own visuals read 30,000 rows instead of 1,000 (the Spec visual still 1,000), and each says on a line under
  its drawing what it leaves out: "Years not drawn: 3", "First rows only: 30,000 / 45,000". `report.render` repeats it
  in the visual's `note`. The built-in charts say their series past the 60th and a matrix its columns past the limit, in the HTML
  viewer too, whose matrices show 2,000 rows instead of 301. [docs/drawing-limits.md](docs/drawing-limits.md) lists
  every limit (G462, G110).
- Two editors of one workspace on a server each undo and redo their own changes. Where the other changed or
  uses the same thing since, the undo is refused and says why (`edit.undo {anyone}` takes back the last change
  whoever made it) (G542).
- `perf.results` and `perf.refresh` give each visual's totals and its five slowest storage requests (`requests: true`: all
  of them), and `model.analyze` the ids of the rules that found nothing (`all_rules: true`: whole) (G602).
- Files with much text load faster: a million rows of a CSV file with four text columns in 0.05 s instead of
  0.09 s, a Parquet file with texts, times and truth values three times faster in 40 % less memory, five times
  faster when Power Query names its columns' types (4 threads, Linux; G248, G262).
- `bicraft-cli` answers a wrong command line with what is wrong and what to write, instead of the whole
  help: the closest name for a mistyped subcommand, option, command, file, table, measure or page. An
  option given twice with two values, or two that exclude each other, is an error (the last one counted
  before; it still does in `serve` and `controller`).
- `validate-dax --table` and `analyze --rule-id` refuse a table or a rule that does not exist; both
  passed before.
- On Linux, `bicraft-cli` and the app follow the memory of the machine or of its container: what
  does not fit in three quarters of it is refused with the table or the column named, instead of the
  process being killed. `BICRAFT_MEMORY_LIMIT` sets another limit, `unlimited` none (G506).
- Saving, refreshing and loading a large PBIX take less memory: the stored data is held once instead of
  up to five times, and long texts are no longer copied at each step (G506).
- CSV and Parquet files with keys, long numbers, times, quotes, e-mail addresses or many columns load faster:
  on four threads, 5 million rows of a sensor log load from CSV in 0.4 s instead of 2.0 and go into a `.pbix`
  in 5.5 s instead of 9.7; a Parquet file with a type step on each column loads in 0.2 to 0.9 s instead of
  2.2 to 4.3 (G248, G262).
- A visual that groups a small table by many columns works out its subtotals and totals from the rows, not
  from every combination of the columns' values, most of them empty over few rows (G600).
- A reader whose model roles cannot be applied is told once, in the banner over the report, instead of in each
  visual; the server's log names the roles when the file is opened. `dax.evaluate` and `table.rows` no longer tell
  readers held to roles how long they took, which sized the rows hidden from them (G484).
- A bookmark captures the page shown, as Power BI describes it, instead of every page of the report; applying it
  still moves the synced slicers of the other pages (G594).
- Large reports: turning a page, editing, undoing and saving a report of 100 pages and 300 bookmarks take a
  fraction of the time and memory, and undo keeps all its steps (G594).
- Power Query on large tables: every step the editor's menus write runs on every core. Over 5 to 10 million rows,
  replacing errors, removing blank rows, splitting into rows, expanding groups and aggregating a merge take under a second
  instead of 7 to 30, a sort 0.7 to 1.7 s instead of 4 to 8. The preview of a split, an unpivot, a merge, an
  append or a removal of duplicates shows its rows without reading the whole file, and a Parquet file of more than
  100 million cells is no longer refused (G248).
- `bicraft-cli serve` gives each call a time: 10 minutes, a whole batch included, and 2 hours for one that refreshes
  the model (`--max-command-time`, `--max-refresh-time`). Past it the call stops, the files stay as they were and the
  workspace answers the next caller. `--workspace-quota` caps the disk a workspace takes, its recovery
  journals included: uploads, exports and copies that do not fit are refused, a warning comes from 80 %, and the open
  file can still be saved. Both are in the Helm charts (`server.maxCommandSeconds`, `server.maxRefreshSeconds`,
  `server.workspaceQuota`), the quota in the controller's resource too (`spec.volume.quota`)
  ([docs/server-mode.md](docs/server-mode.md#the-time-of-a-call-2026-12-24), G568).
- On Kubernetes, the controller's gateway lets go of clients that read answers too slowly, as the server does (G568).
- `report.render` writes its pages once all are drawn: a render that fails leaves none behind.
- Tables of many columns over large facts answer: a customer with the customer's city, customers by product,
  five columns with their totals. They were refused past 50 million possible combinations, or read the
  facts once per row; now only the combinations the facts hold are listed (G31).
- One more condition, one more decimal or a longer calendar no longer makes a measure many times slower:
  iterators over sums of doubles or with conditions on two columns, `COUNTROWS` of a `FILTER`, a `VALUES`
  or a `SUMMARIZE`, running totals and periods over calendars of more than 22 years (G234).
- A query for the first rows of a table of details (`TOPN` over `SUMMARIZE`, no measure) no longer builds
  every row, and one sorted by a name instead of a value is faster (G233).
- More measures over a large table are computed for every cell together. These are a `FILTER` over the
  table whose condition is a measure (a customer's total, with `ALLEXCEPT`), a variable, an iterator or
  a value of each cell such as its average; row expressions with `MOD`, `POWER`, `DATEDIFF` or texts;
  running distinct counts and medians; a `CALCULATE` for each customer with `KEEPFILTERS`, a period or
  conditions over several columns; and `SUMMARIZE` with aggregations. Over 2 million rows most took
  several seconds or were refused past the time allowed, and now take less than half a second (G239,
  G234, G235, G240, G233).
- A model of tens of millions of rows with millions of customers or orders takes much less memory, and a
  page over it answers several times sooner: a column's values stay in its file until a query needs
  one, and a large table is computed in one pass (G31). In the container image, sorting a column of
  millions of texts no longer waits for memory at each one.
- Distinct counts by group are two to six times faster over tables of millions of rows, and so are measures
  under a filter on a column of many values (one order, a range of customers) and `SUMX` of decimals through
  a related column. Slicers and the relationships behind them are read on every processor (G31, G234).
- Texts are searched on every processor (`CONTAINSSTRING`, `LEFT`, `RIGHT`, `LEN` beside a constant), columns of
  millions of texts load faster, and a measure with `ALLSELECTED` no longer slows the measures that do not
  use it (G580).
- **Load** in Get data and **Close & Apply** in the Power Query editor read the rows at once, from a file or a database,
  and a project keeps them: opened again, it shows its data. A file picked with Browse… is read without a click on
  Connect (G618).
- Whole numbers of one width of which some start with a zero (`05914`, `71239`) load as texts and keep their
  zeros; a column changed to a text is no longer summed (G618).
- A new report's page and its model's culture follow the interface's language; Save As proposes a `.pbix` for a
  project (G618).
- A many-to-many relationship says which table filters the other, and lets you choose (G618).
- A Group By made in the Power Query editor is answered by the database (one `GROUP BY`) instead of reading the table:
  the types the window writes beside each aggregation used to prevent it.
  [data-sources.md](docs/formats/data-sources.md#what-each-window-of-the-editor-folds) lists what each window of the
  editor sends to the source (G613).
- What BIcraft says when it refuses tells what to do next, in the same words in the app, on the command line and
  over MCP: a mistyped table, column, measure, page, function or parameter is answered with the closest name, in DAX too;
  the system's errors are in words instead of `os error 2`; sizes are in MB; a damaged or empty file is
  explained; a fault of BIcraft's own says so, and how to report it (G678).
- Saving after an edit that leaves the data as it is (a measure, a format, a description) no longer unpacks and
  compresses the whole model: a file of 30 million rows is saved in 0.65 s instead of 2.8, with 384 MB of memory
  instead of 818. A calculated column takes 580 MB there instead of 924, and a refresh 1,387 instead of 1,834 and 8.5 s
  instead of 10.9 (4 threads, Linux) (G438).
- A new name that differs from an existing one only by the case of an accented letter, or by how its accents
  are written, is refused with both names; so is a loaded table named as a shared query, and a measure or
  column named as a measure of the report (G674).
- The forms that rename a table, a column, a measure or a hierarchy in the app update the report unless the box is
  cleared (G674).
- On PostgreSQL, MySQL and MariaDB, more steps of the Power Query editor are answered by the database instead of
  reading the table: a merge as its window writes it, inner, right outer, full outer (PostgreSQL only) or left
  anti; Remove duplicates; Count distinct rows; the last rows, a range, or all but the first rows after a sort by a
  unique key; Unpivot; Replace values. So are the filters, sorts and groupings after them (G660).
- Loading Parquet files is one and a half to four times faster on four cores (its columns are decoded range of rows by
  range of rows, GZIP and ZSTD pages by decoders of our own), and a query that keeps some of the columns of a
  Parquet or CSV file reads or converts only those. CSV files load up to one and a half times as fast (G724, G725).
- Refreshing from a Parquet file of ten million rows puts its columns in memory 1.2 to 1.9 times faster on four
  cores: columns of many different numbers or texts are numbered by every core, and long texts repeated from row
  to row are kept once as they are read. CSV files gain too (G774).
- `Table.Combine` of CSV or Parquet files with the same columns loads file by file, without holding a value per
  cell (G725).
- Filters on the texts of a large column answer faster: "contains" among a million names in 0.2 to 0.3 s instead of 1.1 s or
  more, and in 3 ms when asked again; so do "starts with", "is not blank" and all values but some. The first rows of a table of
  a million names come in 30 ms instead of 0.4 s (4 threads, Linux; G490).
- The first rows of a table or a matrix ordered by long names come faster: 17 ms instead of 57 for a matrix of
  2,307 rows with its totals. An average per customer by store over 10 million rows takes 1.3 s instead of 4.9
  (4 threads, Linux; G490).
- An average for each member (`AVERAGEX(VALUES(Sales[Customer]), [Total])` by day, `SUMX`, `MAXX`, `COUNTX`, how many pass a
  threshold) reads the table once instead of once more for each cell; `CONCATENATEX` over the values of a
  column is computed for all the cells of a visual at once (G686).
- Percentiles by group are computed in one pass over the table, as medians are, instead of one for each group; medians,
  deviations and sums of decimal numbers of many different values are faster, and are not computed again when a
  visual is asked again; a running total by day no longer takes longer with the square of the days (G490).
- Totals and sums by group under filters are computed faster the first time, most of all on processors with
  AVX2 or AVX-512: over 10 million rows a card's total under a condition takes a third to three
  quarters of the time it took, a chart under a slicer about two thirds. Every result is the same (G720).
- Visuals and queries grouped by a column reached through a many-to-many relationship, a bridge table or a relationship
  filtered both ways (sales by the sellers who share a zone, answers by the panels of a respondent) read the facts
  once instead of once for each member, and a table of several such columns that was refused for its size is
  answered: a ratio by 28 panels and 11 themes over 1 M rows in 11 ms instead of 141 (4 threads, Linux; G490).
- A refresh takes less time (4 cores, Linux, 1 M and 10 M rows): from a SQLite file 1.4 to 2.8 times less, from PostgreSQL up to 1.9
  times less, from CSV and Parquet files 1.0 to 1.3 times less the first time and 1.3 to 1.7 times less over rows the file holds
  already. The tables stored are the same, the PBIX at most 0.06 % larger (G736).
- Measures over measures show on large tables: an average of each pupil's averages, a pupil's rank or weakest subject, over
  1,000,000 marks, in 0.1 to 3 s where the page refused them. So does a condition that works on a column's text
  (`VALUE(LEFT(Entry[Debit], 1)) IN …`), 0.3 s; and a page no longer refuses what only reads many rows quickly (G643).
- Queries over customer, order or invoice numbers of nine digits take the memory of the numbers there are, not of
  their range: 119 MB instead of 858 MB for a model of a million rows. `LOOKUPVALUE` for each row of a table and
  `TREATAS` over a long list of keys answer in milliseconds; the first took over 30 seconds for 50,000 keys (G756).
- Refreshing or building a `.pbix` holds the rows of one table at a time instead of all, and each row in as few bits
  as its column needs: 30 million rows load and refresh in a container of 1 GB, refused before. Under a memory limit fewer
  tables load at once, and one refused beside others is tried again by itself (G438, G506).
- Tables of hundreds of columns load and save in less time and memory: 201 columns by 1 million rows in 19 s
  instead of 87 and 2.1 GB instead of 3.2; 10 million rows, refused before on a machine of 16 GB, take under 9 GB. A table in
  several partitions is saved up to seven times faster, whatever its width (G490).
- A CSV query that replaces empty or other texts after its types (`Table.ReplaceValue`) loads as fast as one that does not (G490).
- Measures that multiply columns (`SUMX(Sales, Sales[Price] * Sales[Quantity])`) are computed faster when the values
  are many: usually 1.9 times, up to 15; a product of large whole numbers over 10 million rows takes 0.2 s
  instead of 3.3, with the same digits (G490).
- Medians and percentiles by group of a column of many different numbers, a search for a text with accents among millions
  of names, and visuals by a column of the facts that has blanks take a half to a sixth of the time (G770).
- Parquet files of ten million rows load in up to a quarter less time, for up to 8 % more memory (G774).
- Answering questions over large tables takes less memory: on 10 million rows, 10 to 50 % less at the
  highest over a model's questions, and 40 to 70 % less stays held once they are answered. Filtering by a name among ten million took
  2 GB and 14 s the first time, and takes 64 MB and 7 s. On Linux, `bicraft-cli` and the desktop app give the
  memory they free back to the system (G750).
- A visual filtered by a measure over two columns, and the first rows of a large matrix with subtotals, come faster: at ten million
  rows 0.1 s instead of 1.5 to 2 s for the first, at one million 31 ms instead of 237 for a matrix by country and page (4 threads, Linux; G686).
- Questions over small models answer faster: over tables of 10,000 rows the usual visual takes about a fifth less time, over
  100,000 rows an eighth less, most of all when it is sorted by long names or names with dashes and quotation marks; a visual asked
  again is not checked against the model again until the model changes (G784).

### Fixed

- An average of amounts made with a Currency column that holds no value had more than four decimals (G795).
- Under a many-to-many relationship, or one filtered both ways, a measure with a filter on a column and one on the rows of the facts
  (`CALCULATE([Sales], Team[Size] > 0, FILTER(Sales, …))`) left out rows, or gave a blank, in the cells whose own value the
  first filter excludes (G767).
- A ranking (`RANKX`), or a `FILTER` over the facts, by a measure that asks how it is grouped (`ISINSCOPE`) could use the values kept for
  another grouping (G767).
- Viewed as several roles that hide a table's blank row, a table by several columns of 4,096 combinations or more could lose the
  amounts under blank, or show a blank row without any, after another table of the same columns (G767).
- A table by several columns of a dimension of a million rows with a sum ended in "internal error"; it answers (G694).
- A table of columns alone filtered by a measure lists its blank row where that row passes the filter and stands for rows without
  a match in a table joined one-to-one (G778).
- A DAX query whose filter table holds columns of several tables, as a visual filtered by a measure sends, was refused; it answers,
  and `ALLSELECTED` restores such rows (G491).
- Leaving the report while a page is drawn no longer keeps the window drawing without end (G648).
- Unsaved edits a stopped server or window left are offered back whichever way the path of the file is written (a link, a short Windows name).
- What is kept beside a page or a visual (its phone layout) follows it when only the letter case of its name changed on Windows or macOS, instead of going to a second folder.
- In high contrast, texts over a light picture or shape are black in exported pages, PDFs and the HTML viewer too:
  most report templates could not be read there. A light grey column of a combo chart is seen (G312).
- Pies, treemaps and ribbon charts read 1,000 categories, a KPI the last of 1,000 steps and a waterfall's total up to
  1,000 categories: past 60 to 200 their shares, value and total were of the first ones only. Every series has
  its trend line, a map's legend every value, and a percentile line of the HTML viewer its place (G315).
- A colour or an analysis line set on a field stays on it when the visual has a hidden field before it.
- A gauge writes its target and its previous value with their own formats, and BIcraft's visuals in Power BI
  write a format without digits, with spaces between its digits or of a time as BIcraft does (G345).
- The app: a preview or a check is no longer said to be done; Escape closes a dialog before the pane under it; a
  reload no longer lights every visual; the Data view scrolls sideways with the arrows; Best practices, the
  contrast check, Problems, Manage relationships and a chart read as a table say what they leave out; a problem
  leads to the right page when two have one name; a long TMDL script no longer shows unchanged objects as changed.
- In a new project whose data was loaded and not refreshed yet, a calculated table, a date table first of
  all, has its rows: its charts showed made-up values until the first refresh (G468).
- New date table proposes the relationship to each fact table's date, without which it filtered nothing.
- Making a first report: a new measure shows in the Data pane and takes its format on the formula bar;
  a CSV file picked under Excel workbook, or opened as a report, goes to the right place in Get data;
  columns that no many-to-one relates open the New relationship dialog; an error's message goes once the
  command succeeds; a click beside the page clears the selection.
- The commands written in the documentation are run and checked (`cargo xtask doc-commands`): wrong examples
  are corrected, and [docs/mcp.md](docs/mcp.md) has the 45 commands it lacked, bookmarks, groups of
  visuals, page filters and visual calculations among them (G476).
- Every dialog fits a small window (640 × 420) in the seven languages: none is wider than the window,
  their bodies scroll with Page Up and Page Down and sideways, long menus scroll, the ribbon's tabs
  scroll when they do not fit, and the panes' buttons no longer cover their lists (G257).
- Escape closes the Power Query editor, after asking when it holds changes.
- On Linux, the window no longer stops for up to half a second while a large report is read again: it
  leaves the freeing of large results to another thread (G267). Frames are lighter everywhere, and in the
  Model view of a model of many tables.
- Tables in PDF files: a merged cell keeps its text whole instead of cut between columns, a table without
  lines between its rows gives its rows instead of one, a page drawn sideways and a turned header read
  upright, and the bars of a chart are no longer a table. `Pdf.Tables` takes `EnforceBorderLines` both
  ways, and more files are read (LZW streams, tick boxes and Greek letters of the standard symbol
  fonts). Not compared with Power BI Desktop (G440).
- Renaming a group column keeps the formatting of the charts that show the group; Group data also works on
  a chart that shows the column through a hierarchy, and the menus on a group column say Edit groups (G75).
- A visual answered from a user-defined aggregation table keeps its sort, and a matrix what is set for the
  subtotals of each of its levels (G190).
- A grouping filtered by today's date, the reader's name or a random number is worked out again at each
  query; the rows of an earlier query could come back (G442).
- A chain of more than about 250 comparisons or powers is accepted, as a long sum is; it was refused as too
  deep (G317).
- A matrix answered from a user-defined aggregation table shows the lower levels it expands (G190).
- A report page used as a tooltip shows every row of the mark under the pointer on BIcraft's own visuals (a
  bin, a box, a set, a node), not its first one (G151).
- The measure Quick measures writes shows on the formula bar, as its window says. The whole box of the DAX query
  view takes the cursor. Compare with another file says which version to open first. A choice a form needs reads
  "(choose)" rather than "(default)" (G510).
- A colour or a filter bound to one field on one branch and to another field on the other was merged
  into an expression of neither; it is a conflict.
- Editing a report saved by an older Power BI Desktop could add a setting its files' declared schema
  version does not know; such a file now declares the version that defines it (G508).
- "Apply drill down filters to" on a group of visuals wrote an invalid file; it is refused, saying why
  (G508).
- Readers of a server keep the last good data, at once, while `model.refresh` waits for a source; they
  waited with it, up to a minute, then got an error (G518).
- A refresh stops asking once a source refuses the password or does not answer, instead of trying again
  for each table left, which can lock an account; the error names the tables not tried (G518).
- A refresh whose caller has gone stops and writes nothing (G518).
- After a refresh of some tables of a project, the others keep the date of their own data in
  `INFO.PARTITIONS()`; they took the new one (G518).
- A project's refresh on a full disk removes the part it wrote (G518).
- The browser app in Firefox and WebKit: F6 and Ctrl+F6 move between the window's sections in Firefox, Alt+Q opens
  the command palette (Firefox keeps Ctrl+Shift+P for itself), Shift+Tab leaves an embedded report in WebKit on Linux,
  and Print saves the PDF where the browser refuses to print it.
- In every browser, Ctrl+F and Ctrl+H search the DAX query and TMDL views without the browser's own search or
  history opening too, and Ctrl+M adds a page without muting the tab.
- Arabic text can be copied from an exported PDF and searched in it; its joined letters came out unreadable.
  Words with a lam-alef ligature can still come out with these two letters exchanged (G254).
- In a report read from right to left: the page of `bicraft-cli view` shows it turned, its slicers' lists
  included; a map's legend is turned; the list of a dropdown slicer has its boxes at the right; an exported XLSX
  sheet starts at the right (G256).
- The minus sign of a number followed by Arabic or Hebrew stays at the left of its digits, and an amount
  such as `1,234.50 ₪` is in the right order in a visual read from right to left (G254).
- In the page of `bicraft-cli view`, round points and outlines drawn by the server (high contrast, BIcraft's
  visuals) answer the pointer again.
- A save is the old file or the new one, whole, whatever stops it (the program killed, the machine off, a
  full disk, a folder that became read-only). A project's model, report and other files change together or
  not at all; a save that was cut short is finished when the project is next opened, and BIcraft says so
  (G504).
- A save or a refresh no longer writes over a file another program changed since it was opened: it is refused,
  the edits are kept, and `file.save {overwrite: true}` writes over it (G504).
- Unsaved edits that auto-recovery could not bring back are offered: those made after a PBIX refresh, those
  over a file another program changed meanwhile, those made while the disk was full (G504).
- With a screen reader, heard with Orca on Linux (G84): the window has a name; the command palette and
  the formula bar's suggestions say the row that Enter or Tab would take; an error saved with a
  measure is said; a command, an error or a slicer's item is said once; Save, Close and the like are no
  longer read as toggles; a Data pane table says whether it is unrolled; the place of a visual counts from
  one.
- New measure from the command palette puts the cursor in the formula bar, and a pane opened from the
  icons at the right takes the focus.
- Power Query: an empty cell of a CSV file converted to a number, a date or a logical is a blank, no longer an
  error that failed the sums and groups over its column (G528).
- Power Query: `Table.ExpandTableColumn` gives blanks for a column some of the nested tables lack, so files whose
  columns differ can be expanded together, and `Table.ExpandListColumn` keeps the type of the lists' items (G528).
- A margin rate keeps all its digits when the sales are decimal numbers and the costs fixed decimal ones: it was
  cut to four decimals wherever the sales were a round number. `DATEDIFF` in minutes no longer counts one too many
  between times whole minutes apart (G526).
- The tables of a PBIT or a `model.bim` made from a PBIX show their rows: the engine's own `RowNumber` column was
  looked for in their source, and none was found (G538).
- A visual's data exported to XLSX shows as the report does in a spreadsheet: numbers, percentages, amounts and
  dates in their formats, columns wide enough, a matrix's columns in its order. Dates before March 1900 and whole
  numbers of more than 15 digits, which a spreadsheet would change, are written as text; a text too long for a cell is cut
  and the export says so (G532).
- A CSV export or a table copied from the app no longer lets a spreadsheet run a column's name or a measure's text as
  a formula (G532).
- Links work in an exported PDF: a text box's, a table's web addresses, buttons, and page navigators. Japanese is
  drawn with the IPA fonts where a Linux computer has them, and text no font can draw can still be searched and copied (G532).
- Exporting to PDF takes less than half the time on a simple report, with the same drawing (G430).
- Linux: without a graphical session, or with one that does not answer, the app says which variable names it and what to
  do, instead of an internal error; the package list for a missing library names each package once (G536).
- Linux: on a system where the programs cannot start (Alpine, an older glibc), `install.sh` says why and installs nothing, and
  the AppImage says it needs glibc. A release that would need a newer glibc than 2.35 is no longer built (G536).
- Behind a proxy, 32 open pages took every connection its address may have, and nobody could turn a page
  any more: a page's event stream now counts for its reader.
- The visuals' answers a server keeps for a report that never changes were never emptied: at most 256 MiB, or a
  quarter of the memory budget.
- An export could be gone before its reader fetched it when others exported at the same time.
- A page drawn as of a day's first instant (`as_of`) could show what `NOW()` gave earlier that day.
- A reader with model roles who left while their rows were first computed left an error to the next readers
  with the same roles.
- A step that Power Query folds gives what it gives over the rows imported, compared on real PostgreSQL,
  MySQL, MariaDB, SQL Server, ClickHouse and Trino servers with random queries over difficult values
  (G482). Among what differed:
  - SQL Server: a statement of more than about 2,000 characters failed (*the server's answer ended early*).
  - ClickHouse: sums and row calculations over a nullable column failed; `NaN`, whole numbers past 32
    bits and dates outside 1900–2299 were compared or sorted otherwise.
  - Trino: times were rounded to the millisecond, the last instant of a day falling on the next one.
  - PostgreSQL: `NaN` passed the filter `> n`; a column with a case-insensitive collation was grouped and
    joined by it.
  - MySQL and MariaDB: logical columns of combined tables loaded as numbers; a DirectQuery visual filtered
    by a logical column and a text one lost the texts with spaces at the end.
  - Sums of whole numbers past 64 bits were an error, or another number without one.
  - A combined table sorted by a column that a later step removes failed at the source.
- A merge written over your project is made whole or not at all, and never over what another program saved
  meanwhile; hierarchy levels and calculation items beside a conflict keep numbers of their own (G486).
- Finishing a save that was cut short keeps what was changed since, is not stopped by a file put in its place,
  is not taken for done when a synchronised folder brought part of its files, never follows a link out of the project, and is always said,
  on the command line too (G504).
- A sum of ten numbers or more keeps the type of its operands: ten whole numbers make a whole number in
  the answer of a query (`10`, not `10.0`), and a decimal sum with a whole number past 2^53 has the
  last digits of a decimal number (G442).
- `COMBIN` and `COMBINA` of something that is not a number (`0 / 0`) no longer run without end, and
  `PATHITEM` and `PATHITEMREVERSE` answer blank at any position the path does not have (G442).
- **A column a role hides stays hidden when it is renamed**: the role kept the old name and hid nothing (G452).
- In visual calculations, `MAXX` gives the largest value (it gave the number of distinct ones), `SIGN` of 0 is 0, and every
  function, conversion and comparison gives what it gives in a measure: blanks in `ROUND`, `MOD`, `MIN`, `MAX` and
  `SWITCH`, texts in `COUNTX`, divisions by zero in a condition (G378).
- `ALLSELECTED` of several columns, as a table, lists the selected combinations only, so ranks and counts over it follow
  the filters; `ALLNOBLANKROW` of a column keeps the blanks of its own table (G458).
- Edit groups works after the grouped column or its table is renamed (G452).
- A product or a sum of whole numbers through a variable keeps its last digits past 9·10^15 (G286).
- A table of columns alone filtered by a measure no longer shows rows where the measure is blank, whatever its size; "Show
  items with no data" keeps them (G355).
- The whole numbers of a table a query defines (`DEFINE TABLE`, `DEFINE COLUMN`) add up exactly past
  9,000,000,000,000,000, as a model's do: the last digit of the sum could be wrong (G286).
- `AVERAGEX` of equal values is that value whatever their number, so `TOPN` and `RANKX` see that they tie (G319).
- Time functions over a date column that also holds times lost every value of a day but the first: periods now have
  them all, and closing balances read the whole last day. A fiscal year's end can be written as a month's name
  or with the year first (`"Jun 30"`, `"2023-06-30"`), and `3/6` is March 6 in Japanese and other month-first models (G570).
- A slicer lists "(Blank)" when rows of a related table match none of its rows, so they can be chosen (G572).
- A chart with a legend or small multiples, and a matrix with columns or several levels, sorted by a value order their
  categories by the value of each one whole, no longer by its largest or smallest piece (G572).
- **Security:** a visual over a DirectQuery table ignored the row filters of model roles, for a server's readers
  and for View as: it now keeps to the rows the roles keep (G566).
- A server's reader held to model roles is no longer told of rows its roles hide by the report itself (the
  items of filters and slicers, excluded points, colours, expansions, bookmarks, "Applied filters" of an
  export), by the error of a role's filter, by an aggregation table's sums, nor by an error that tells a
  hidden name from a missing one (G566).
- The total of a Waterfall+ past 200 steps, and the shares of a Marimekko past 20 series or 50 categories and of a stacked or
  100 % Line / Area+ past 12 series, are of all the data: what has no mark of its own is one called Other. They were of
  the first ones only. A Scatter+ no longer gives its later series the 12th one's name and colour (G462).
- A bullet chart or a dumbbell with more rows than fit draws as many as fit instead of nothing (G110).
- Visuals over DirectQuery tables show only the rows the roles keep, under View as and a server's model roles:
  one that did not need every column of its tables showed all of them. `dax.evaluate` was right.
- DirectQuery visuals answered from the source's groups have the values of the same rows imported where they had
  not: a sort by an average, the latest date of a relationship's own column, a measure filter that a blank passes,
  items with no data, a minimum over NaN, a sum past 64 bits on MySQL and MariaDB, a constant past 2^53 in an
  iterator (G285).
- Models of many tables, measures and visuals: saving a PBIX, opening one and checking a report no longer take
  time that follows the square of the objects, and measures that share others are evaluated once (G540).
- A formula or a Power Query query that somebody else changed while you were editing it is no longer replaced
  without a word: the app says so and lets you choose (`expected_expression`) (G542).
- Opening another file on a server no longer drops the other editor's unsaved changes (G542).
- Edits recovered after a crash: an undo that went back past a recovery copy (an import, a refresh) no longer
  loses the edits made before it (G542).
- When the network loses the answer to a change, the browser app says that the change may have been made (G542).
- Excel workbooks: a table without a header row keeps its first row; numbers whose format shows a letter (`0 \d`) are no
  longer dates, and hours under a day are on 1899-12-31, next to those of a day or more; a title above the
  headers is not taken for them; `Excel.Workbook` reads its options record. Password-protected
  files say what they are and what to do (G582).
- Power Query functions answer as their reference pages say for null, nothing, another type, a negative count or an
  error inside a list (1,914 calls of 540 functions compared): `Text.At(null, 0)` is null, `Date.From(-1.25)` is
  29 December 1899, two columns can exchange their names in one rename, a field given twice is an error. Error
  messages are those users quote from Power BI Desktop (`The 'count' argument is out of range.`, `We couldn't convert to Number.`),
  so queries that test them take the same branch. Written from the public pages, not compared with Desktop (G586).
- One of BIcraft's own visuals that has nothing to draw says why: no value, none above zero, or not enough room (G534).
- In those visuals, labels no longer lie on bars, targets or one another, rows past the room are counted instead of
  squeezed, a blank category is named, and a gauge with a negative value has a scale that reaches it (G534).
- The report templates give no verdict without data ("−100 % in twelve months", "▼ behind plan"): they show "–" or
  "No data for this selection" (G534).
- A negative bar's label moved inside the bar reads on it, and a date at the end of an axis is no longer cut (G534).
- A fixed decimal number beside a decimal constant written without a fraction (`Sales[Amount] + 2.0`), a decimal
  variable or an `EARLIER` of a decimal column keeps all its digits too, inside an iterator and in a query's own
  `VAR` as elsewhere. A formula that averages a measure over itself in a branch that is never taken no longer stops
  the program (G596).
- Readers of a report on a server see it as it was last saved, also when it was saved, refreshed or its kept rows
  removed from another browser tab than the one the workspace works in, and their page follows at once (G598).
- A page embedded with a token no longer receives the addresses of the databases and web sources its model reads (G598).
- After a group of commands that fails, an undo still takes back one's own change only, where two people edit (G598).
- The interface in French, German, Spanish, Brazilian Portuguese, Japanese and Chinese, read again: each term
  said one way everywhere, words taken for another meaning (the ribbon group *Step*, a map's
  *Property*), shortcuts under the names of the language's keyboards (`Strg+Umschalt+P`, `Suppr`), and
  sizes, statistics and counts with the language's marks (G257).
- Japanese and Chinese: brackets, question marks and percent signs come from the letters' own font;
  German: the opening quotation mark stands in its place (G257).
- Manage security roles takes the width of a small window instead of a third of it, and a pane's long title
  goes to a second line instead of under its button (G257).
- The HTML viewer's menus and dialogs, the report templates' names, the data categories and 172 more fields of the
  commands' forms speak the interface's language (G257).
- DAX, each function compared with its page of the reference at its edges (G584): `IFERROR([A] / [B], 0)` gives 0 where
  `[B]` is 0, not infinity; `ROUNDUP`, `ROUNDDOWN`, `TRUNC` and `FLOOR` leave a number that is round already
  (`ROUNDUP(0.07, 2)` was 0.08); `EDATE` and `EOMONTH` round their months; `FIRSTNONBLANKVALUE` and `LASTNONBLANKVALUE` of a sum
  gave the total; a what-if parameter of fixed decimal numbers keeps its last value; `ROUND`, `SQRT` and `MOD` of a blank
  are blank; `SEARCH` finds a word whatever its kana or width; `OR` stops at the first TRUE; joins by name of columns made
  in a query, and about fifteen rarer cases.
- A calculation group's expressions for no selection and for several items, with their format strings, are applied, and
  the model's `selectionExpressionBehavior` followed: they were kept in the file and ignored (G592).
- `SELECTEDMEASURE()` inside an iterator such as `SUMX` follows each row, as the measure itself does: a calculation item written
  that way gave wrong totals (G592).
- Calculation items are listed in their order, not by the alphabet, in visuals and slicers; small multiples follow the
  column their field is sorted by (G592).
- `model.replace_dax` repairs a measure with several broken names, one call each, instead of refusing every one; it no
  longer calls valid a calculated column that `model.validate` refuses (G602).
- A visual or query that ran out of time names the measure that spent it; a column renamed in a source file is
  suggested by its new name instead of a column the step uses already (G602).
- `bicraft-cli` with a closed output pipe keeps its exit code: `validate-dax … | head` said 0 for an
  invalid expression.
- `bicraft-cli test --output` leaves the report that was there when the new one cannot be written whole.
- Undo after a save gives back the same file (G478). In a PBIX, a table removed and saved comes back with its
  rows, also when its source can no longer be read; the model diagram and the data-load options added since
  leave the file; the report's parts keep their layout.
- A PBIX with unsaved edits shows the rows its model stands for: renamed tables and columns no longer show
  up empty, new data shows at once, and changed calculated columns and tables are evaluated.
- Undo takes back the choice to ignore privacy levels, and a save is no longer an undo step of its own.
- A new project made from the open file (**New project**, `project.new`) keeps its model diagram and data-load
  options.
- A rule on a visual's title, border or background shows at once.
- A PBIX takes in one save a renamed relationship and new, removed or changed columns or tables.
- A field a visual no longer shows is not reported as missing nor counted as used, and a missing field is
  counted once.
- An emptied bookmark group goes away, an emptied calculation group can be opened again from a TMDL
  project, and removing a calculation item closes the gap in the items' order.
- An empty description, display folder or format string given to a new object is none, as in the file.
- Get data reads files as public data sites publish them (G578): JSON whose records lack fields, hold other records or
  come one per line; text files with a title above the table, years as headers, a column blank at first or codes that
  begin as numbers; names that differ by their case or end with a space; `.gz` files. It says which
  columns or lines it leaves out, and when a code loses its zeros.
- Get data lists a Parquet file of nested columns without decoding its whole first row group (G578).
- Readers held to roles, and View as, read tables of any size: past 2,000,000 rows every visual showed an error (G484).
- A bookmark added after changing page goes back to that page, not to the one the report opens on (G594).
- Measures that call one another more than 24 levels deep have a value, up to 4,096 levels, in visuals and queries;
  one read by many paths through `CALCULATE` or an iterator is evaluated once for the same filters, where 20 levels
  could take minutes. Measures that read one another in a circle are refused with their path (G541).
- A whole number read through several measures stays one instead of becoming a decimal number (G541).
- IBM Db2: BIcraft could not read a statement's answer from a real Db2 for Linux, UNIX and Windows; tried against one, it now
  does, and `BOOLEAN` columns are logical (G612).
- DirectQuery, whatever the source: a slicer offers "(Blank)" for the rows whose key its table does not have, and a value that is no
  number in a joined table passes no condition (G612).
- ClickHouse: sums of 38-digit decimals, of `UInt64` columns and past 64 bits were another number without an error; on
  ClickHouse and Trino, a DirectQuery minimum or maximum over a value that is no number passed it over (G612).
- MySQL and MariaDB: a zero date (`0000-00-00`) was counted, and was the earliest date, in queries the server computes (G612).
- Data view: a number wider than its column lost its first digits, so `11.610000000000001` read `610000000000001` (G515).
- "Show items with no data" lists the same items whether a measure filters the visual or not, and the items without a value
  of a large DirectQuery table too (G596).
- Visual calculations compute with dates, times and Currency values as measures do (`[Date] + 1`, `DATEDIFF`, `FORMAT`,
  amounts rounded to four decimals), and have the text, date, mathematical, financial and statistical functions of
  measures; a calculation that gives a date is drawn, sorted and exported as one, and a whole number is
  exported `5`, not `5.0` (G544).
- A visual saved sorted by a visual calculation is drawn in that order, and conditional formats that read a
  calculation are drawn (G610).
- `MIN` and `MAX` of two dates give a date, not a number.
- A slicer over DirectQuery or Dual tables lists "(Blank)" when related rows match none of its items, as over imported ones (G593).
- A table of columns of two tables under a top N filter lists the same rows when aggregation tables, or the groups of
  another DirectQuery table, answer the filter: it listed the combinations of another fact (G593).
- A filter that aggregation tables cannot apply is applied to the detail table instead of being left out (G593).
- `CUMIPMT` and `CUMPRINC` keep their digits at very small rates (G584).
- Under a memory limit (`BICRAFT_MEMORY_LIMIT`), a page over tens of millions of rows no longer takes the
  process past it: a visual that cannot fit is refused with the limit named, and so are a save and a
  refresh, before they take any memory (G31). What they hold in memory is still large (G438).
- The average of a constant such as 0.1 over the rows of a table (`AVERAGEX(Sales, 0.1)`) is that constant.
  It was 0.10000000000000002 or 0.09999999999999999 for some numbers of rows, so that a ranking or a `TOPN`
  told apart rows of the same average (G319).
- In the Data view, a number, a text or a date wider than its column says that it is cut, and the pointer shows it whole:
  11.610000000000001 no longer reads 610000000000001 (G515).
- `bicraft-cli redact sales.pbip` works in the project's own folder, and a report opened by its bare name finds the
  other reports of its folder for cross-report drillthrough (G513).
- A search in a slicer, a table or the Filters pane finds the blank by its name in the language of the interface (G564).
- A table's column is wide enough for its longest values, also those past its first 201 rows, in the app and the
  HTML viewer (G556).
- The „ of a German text stands in its place in report pages, pictures and PDF files (G553).
- `render`, `export-pdf` and `view` say so when `--lang` names a language BIcraft does not write in (G512).
- `source.navigate` takes `hierarchical` for Spark, `view.interact` refuses a misspelt parameter (G476), and messages
  and command descriptions no longer hold runs of spaces (G598).
- Get data says when texts such as `NA`, `-` or `..` keep a column of numbers as text, and one button makes them
  blank. It reads files of fixed width, numbers with spaces between thousands, percentages with their format, lists deep inside a JSON
  document, a sheet's decimals that come after its first rows, and `.gz` texts of any size (G632).
- A refresh says which columns have values that no longer read as their type and are left blank (G632).
- A role whose filter reads the clock (`TODAY()`) shows the rows of the day, not those of the day the file was opened;
  a calculated column added since the last refresh can be read under a role, with the values a refresh gives it (G640).
- Visual calculations: a matrix sorted by one sorts its groups too, Currency values and dates keep their type through
  `DIVIDE`, `AVERAGEX`, variables and `IF`, and an average of equal numbers is that number (G640).
- The preview of a filter over a full outer join no longer shows rows whose match is further down, and a damaged `.xls` cut in
  its list of sectors is an error (G640).
- Undo after a refresh that applied an incremental refresh policy to a PBIX, or a save of edits it left unsaved,
  keeps the policy's partitions and their rows, instead of loading the table again without its archive (G620).
- The query of a table whose refresh policy was applied is read wherever the model's queries are: `redact`
  hides the servers it names, `unused` no longer offers to remove what it reads, `sources rebase` and
  renames change it. The policy's own copy of the query follows the table's, so that a refresh by
  periods does not read the old source (G620).
- A measure under a calculation item has the type of what the item gives: a Currency beside a halved whole number is no
  longer cut to four decimals. `ALLSELECTED` in a calculation item or a function of the model restores
  the filters of a DAX query (G620).
- Get data reads the first 5,000 rows of a sheet to choose its columns' types, as it does of text files: whole numbers
  followed by decimals are no longer rounded, nor codes such as `2A` lost (G620).
- The values the HTML viewer gives a screen reader have their own dynamic formats (G620).
- `bicraft-cli run` answers an unknown command with the command line's own words (G620).
- Export data gives what the visual shows (G646): a matrix's or a chart's visual calculations and percentages of a
  row or column total are the visual's own (they were computed as if it were a table), its rows come in its
  axis' order, items with no data are kept, fields the visual hides are left out, names are those shown, and numbers have
  the format the visual gives the field.
- A matrix draws its values that are texts, and a table more than 24 columns (200, and it says how many it leaves out).
- The HTML viewer draws every value of a matrix (it drew four), long identifiers with every digit, and
  dates and numbers as the app writes them in 70 cultures but for some names of days and months.
- The number formats `Currency`, `Fixed`, `Standard` and `Percent`, and a format's section for zero, are drawn.
- Copied cells hold a long text whole, and a copy of more than 20,000 cells says how many it leaves out.
- Converting a report no longer undoes its visual groups; when an old report's groups are undone as Power BI Desktop
  does, the conversion says so (G588).
- A project, a template or a `model.bim` made from a PBIX keeps the model's compatibility level, and a PBIX gets the
  higher one that user-defined functions need (G588).
- An open PBIX is saved after a renamed column that calculated columns read, a changed calculated column, two names
  exchanged, a translated measure moved to another table, or the removal of a table with a calendar. Before the save
  too, renamed columns keep their own values and changed formulas show theirs, also in a project over its data cache (G588).
- Removing a column, a measure or a table takes its name out of calendars, roles' hidden columns, aggregation mappings
  and parameters, and lists them (`references_dropped`) (G588).
- A project edited since its data was cached converts to PBIX; columns whose source name begins or ends with a space
  are loaded; saving as TMDL says what TMDL cannot hold (G588).
- A project saved as another project keeps the rows of its last refresh: the new one had none, and said nothing (G644).
- A report whose grouped visuals BIcraft 0.9.0 or before saved outside their group, where Power BI Desktop shows them too:
  Validate report says so, and Repair report puts them back (G645).
- A report with a table from a database could not be saved as a `.pbix`, and Close & Apply refused its queries (G618).
- A report opened again can be refreshed and its queries shown: the app asks for the folder, the user name and
  the password it needs, where it named environment variables and a command-line option (G618).
- The search of the format pane finds a visual's title from either tab, and `Sales = …` typed after the proposed
  `Measure = ` names the measure (G618).
- One measure with `ALLSELECTED` in a model no longer makes DAX queries refuse the measures evaluated for rows over
  two tables. The last value of each claim, lot or task no longer runs without end on small tables, and a measure
  for each row of a table of more than 8,192 rows reads the facts a few times instead of once a row (G642, G643).
- The browser app stopped answering for good with five files open on a server reached over HTTP/1.1. A tab whose
  view the server no longer has opens again on its file, unless it had unsaved edits (G649).
- A window left open for days (G648): going to another document's tab no longer loses a formula being typed nor mixes the
  filter values and scroll places of two reports; a closed report leaves the memory at once; the message of a
  file that did not read, or of an automatic save the disk refused, goes once it does; what another program
  writes while the file is being read is read too, in `bicraft-cli view` as well; files nobody touches are looked at once a second
  instead of six times.
- On a server, a DirectQuery visual stopped by `--max-command-time` no longer makes every later one read all the rows of
  its tables, and the time also ends a connection or a TLS handshake that a data source leaves unanswered (G672).
- In a project, a calculated table shows its new rows once the formula of a column it reads changed; it kept the old ones (G672).
- Get data no longer makes blank, untold, a text of an Excel column that the culture does not read as a number, when the marks for
  missing values are made blank (G672).
- Copying cells says how many were left out also after a Ctrl+click on a selection cut short (G672).
- A visual answered from a user-defined aggregation table keeps its colours, error bars and the name of a share of the total
  (`%GT …`) when they read an aggregation, and an aggregation table of order dates no longer answers for a detail table
  related to the calendar by its ship date (G628).
- Dates across time zones (G676): a date and time with an offset is converted with the local offset of its own
  date, so that 14 January 23:30 in Paris is no longer the 15th when the data is refreshed in summer;
  the days under a relative date slicer, a new report's dates and `UTCTODAY()` in a visual follow the right midnight;
  a server's page filtered to the last minutes or hours no longer stays the same; the server says when `TZ` names
  a zone it does not know.
- An open file that does not read for a moment (still being written, conflict markers left by Git) no longer
  empties the window: it keeps what it shows and reads the file again by itself (G684).
- A file only fetched again by a synchronising client, or a `.DS_Store` or `desktop.ini` in a project, no longer makes
  the next save be refused; an image, a custom visual or the refreshed rows of a project that another program changed
  are shown (G684).
- A top N filter on a field of more than 20,000 values is applied; it was left out, with a note on the visual, and every
  row was shown (G439).
- Under a memory limit, a visual refused for want of memory is tried again after ten seconds instead of staying
  refused until something changes, and a condition on a column of many different values takes much less memory (G439).
- The checks no longer warn of sound files: `Number.PI` and five other constants, AtScale's connector, texts and
  dates asked for a number format, divisions by a constant, the key of a table taken for a foreign key, roles
  without members, hidden columns a report uses, a caption written over a chart (G680).
- Visuals, filters and bookmarks follow a renamed hierarchy or level (`hierarchy.set` with `update_report`).
- Names hard to write: a table named `@x`, a query named `a#(lf)b` or `#shared`, and a button to a page whose
  name is longer than 200 characters work; exports, prints and downloads are no longer named as a Windows
  device (`CON`, `aux`); a refused name is said in the message (G674).
- A TMDL script of a whole model with query groups applies.
- A PBIX with a relationship over whole-number keys far apart (customer or order numbers of nine digits) is saved,
  in a few tens of megabytes of memory: it was refused, or took over 13 GB. Queries over such keys take the time of
  as many keys next to one another, 40 to 100 times less for some of them (G652, G490).
- A relationship can be drawn between tables of a saved PBIX whose "one" key is a whole number stored without a
  dictionary: the save was refused (G652).
- A visual whose measure DAX gives an error for (a Currency too large or divided by zero, a text that is no number…)
  says which measure and why, instead of a number, a blank or made-up values; so does a table or matrix whose total
  is in error, which showed the sum of its rows (G597).
- `IFERROR` and `ISERROR` no longer take a query out of memory, or data that cannot be read, for an error of the
  expression (G597).
- Currency values near the largest are added, and multiplied or divided by whole numbers, to the last digit; the
  standard deviation of a Currency column whose total is past the largest is right (G597).
- A visual or a query that groups by a measure written over dozens of others, each calling several before it, answers at once: it could
  compute without end before its first row (G666).
- A project refreshed after Power BI Desktop saved it became a `.pbix` with Desktop's older rows, without a word;
  one with Desktop's data was refused, or read its sources again, for a table the last refresh had read. The `.pbix` has
  the newest rows known of each table and says when they were read, in the answer and in the file (G638, G644).
- An empty sheet of a workbook is listed in Get data with why it does not load, and a source without columns is refused:
  it made a table that could not be saved (G578).
- LibreOffice's own errors in an `.ods` read as in the `.xlsx` it writes (G583).
- Edits made over a large PBIX that another program replaced meanwhile can be saved, under another name or over it,
  with the rows the file has now; both failed (G716).
- A visual calculation over a share or a ratio of an amount made by a calculation item keeps its decimals: it was cut
  to four (G716).
- An exported visual gives the group of the blank row the values it shows, for measures that go through the values of
  another table (G716).
- Taking in another program's changes is refused, with both names, when the two sides together would hold names one file
  cannot (G716).
- The checks no longer read whole DirectQuery tables from their source, call a refusal for memory a fault of the
  report, or say unfiltered a measure that reads its table through a function (G716).
- The memory limit counts the columns a save writes again for a new relationship (G716).
- Rows without a match through an inactive relationship (orders not shipped, tasks not closed) give the related
  table its "(Blank)" member, as an active relationship's do: a visual by month with `USERELATIONSHIP` shows
  their total instead of leaving it out without a word, and slicers offer "(Blank)" (G687). A measure that keeps
  every day up to a date under `USERELATIONSHIP` counts those rows too, a blank being before every day.
- Saving a PBIX computes again the calculated columns and tables that read what the edits changed (new rows, a
  measure, a function, a relationship, another calculated column): they kept their old values until a refresh, without a
  word. One BIcraft cannot compute is named in the save's warnings (G479).
- A PBIX save takes two columns or tables that exchange their names, a table written again by a TMDL script, a
  DirectQuery table, a changed expression or type of a column, and calculated columns that call a user-defined
  function; they were refused (G479).
- One save that renames what a calculated column reads and also gives it new data, or changes a function it calls,
  computes the column again; it kept its old values. Converting a file with such edits also names what could not be
  computed (G479).
- A PBIX whose date columns have automatic date hierarchies, as Power BI Desktop makes them by default, takes new data
  and is refreshed; both were refused (G479).

## [0.14.0] - 2026-12-24

### Added

- A new date table can name its columns in the model's language, French or English
  (`model.add_date_table {localized_names}`, G345).
- [A page](docs/visuals.md) shows BIcraft's seventeen visuals for Power BI, each with its fields, its
  options and its own download, for people who use only Power BI.
- `DeltaLake.Table` in Power Query reads the last version of a Delta Lake table from its folder
  (`Folder.Contents`): commits, checkpoints, partition columns, columns mapped by name. A table with
  deletion vectors or a feature BIcraft does not know is refused by name (G108).
- BIcraft's fourteen visuals read from right to left, or as the reader's language does, with one
  setting of their Style card, Reading direction; unset, they draw as before. Not opened in Power BI
  Desktop yet (G274).
- Three visuals of BIcraft's that read from either side, which Power BI's built-in ones do not. BIcraft
  Card: a figure, or a card per figure or per item, scrolling. BIcraft List slicer: a list or buttons, one
  item or several, with a search box. BIcraft Matrix: rows that expand, subtotals and totals, headers
  that stay in place while it scrolls. Not opened in Power BI Desktop yet (G274).
- An inserted icon can be changed in place: another icon, colour or line width (Change icon in its
  menu, `icon.set`). An icon in a theme colour follows a theme change.
- Document the model can also say where other reports use the model's objects.
- Translations can be imported for a language BIcraft has no regional formats for, such as `cy-GB`.
- The query detail lists the scans of row iterators (`SUMX`, `FILTER`…).
- The report templates' pictures are in French when the app is.
- On a server, a signed-in reader who comes back to a report finds the page, slicers and filters they
  left; **Reset view** goes back to the report as saved. `--viewer-logins-dir` keeps them, and the
  owner's list of embed tokens, across a restart.
- With a screen reader, an embedded report and the browser's viewer can be worked: the pages, every item
  of a slicer, a range, dates or a text to type, data points, drill and drill through.
- Under the Kubernetes controller, a workspace's `spec.readers` can hold a reader to model roles, and
  asking for its embed page no longer wakes it without a valid embed token. The API no longer tells a
  reader the other readers of a workspace.
- Replicas of a server that share `--viewer-logins-dir` share the lists of embed tokens issued and
  revoked.
- An embedded report exports or prints the pages its reader picks: the one shown, all, or a range.
- Maps place and fill regions, states and provinces, by name in the interface's languages, ISO code or
  abbreviation, without any online service. The column's data category, the levels above it and the
  legend tell namesakes apart; the places not found are counted on the map and named in a tooltip.
- A shape map takes the property its areas are matched by, says what matches, and can show the regions
  of a country.
- Text boxes edit Hebrew, Arabic and mixed text where it is drawn: the caret, the selection, the arrows
  and the mouse follow what is seen; in a formula the syntax stays from left to right (G254).
- `OData.Feed` reads one entity, a value or a singleton at its URL, open types, `$count`, and the
  structured values and links of Atom entries. `Html.Table` takes `:not()` and more selectors.
- SQL Server: `sql_variant` and CLR columns such as `hierarchyid` are read, and the unnamed or repeated
  columns of a native query get names.
- DuckDB 2.0's files are read, with their `.wal`. Large DuckDB and SQLite tables load on every thread: 10 M
  rows of six columns in 0.29 s and 0.76 s (10.35 s and 12.86 s before; 4 threads, Linux).
- SQLite files left in the middle of a transaction, with computed columns or with full-text tables are read.
- A DAX user-defined function has quick queries (evaluate it, define and evaluate it, with the
  functions it calls), Find references and Rename parameter; its signature and doc comment show as
  it is typed and under the pointer. Arguments are checked as the DAX reference states it, in a
  query's own functions too (G97).
- The TMDL view asks before it raises the compatibility level, saying which objects need it, and its
  preview counts and lists what a script adds, changes, removes and leaves the same (G98).
- BIcraft's visuals take more of their look in the Format pane: axis titles with their own font, gridline
  width and style, axis line, plot area and bar borders on the histogram, bullet, box plot and
  dumbbell; a range and gridlines on the bullet; the medians' values on the box plot; axis titles on
  the Marimekko and Line / Area+; the days' values and the legend above on the calendar; the axis range,
  gridlines and legend position on the Spec visual. Unset, they draw as before. Not opened in Power BI
  Desktop yet (G151).
- Power Query functions read the optional arguments they ignored (G108): list and table functions match
  by a key selector, a comparer or both; `Table.Group` takes a comparer; splitters and delimiters count
  from the end; missing columns can be added as null; `Text.ToBinary` writes single-byte code pages and
  byte order marks. `Table.ClearDown` is new, and `Number.Random`, `Number.RandomBetween` and
  `Text.NewGuid` run in a refresh.
- The app from the keyboard and with a screen reader (G84): every control has a name, a role and its
  state; the arrows walk the Data view's grid; a chart's points are read as the keyboard reaches
  them, and its values as a table; in the browser, the page says what the focus is on. Escape closes every
  dialog, or the list open in it. Hints and the outlines of fields are darker, to be read in the
  three themes. Not tried with a screen reader yet.
- **Redact a copy** keeps every byte that is no secret, takes a `model.bim` and a report on a published
  model too, and finds more: accounts, tokens and keys in custom visuals' settings, bookmarks,
  annotations, comments and steps. `dry_run` (`bicraft-cli redact FILE --dry-run`) lists what would go
  and where, without the values (G104).
- `.pbids` files of MySQL, PostgreSQL, Oracle, Db2, SAP, Azure storage and dataflows open; a Common Data
  Model folder reads all its partitions with their formats and types; a Dataflow keeps its query groups.
  What a file holds and BIcraft does not use is listed (G103).
- A model's queries export to a Power Query template (`.pqt`), and a query's source to a `.pbids` file.
  Neither has been opened in Power BI Desktop or Power Query yet (G103).
- A fourteenth report template, Cash and receivables: the bank balance and its thirteen-week forecast,
  late invoices and who to call first.
- Every table of the report templates says what a row is, and whether to replace, set or keep it.
- `report.new {base_theme: "none"}` starts a report without Desktop's Fluent 2 base theme.
- A chart's tooltip no longer needs the pointer right on a point: in a line or area chart it shows the
  nearest category from anywhere in the plot, with a vertical line and a dot on each line, and thin
  columns, slices and small bubbles are caught from a few pixels away. Clicks act as before (G332).
- `report.validate` and the report checks of `test` warn when a series' data labels lie inside their
  bars with less than 4.5:1 of contrast.
- BIcraft's fourteen visuals speak German, Spanish, Brazilian Portuguese, Japanese and Simplified
  Chinese beside English and French, with each language's number and date marks. Not opened in Power
  BI Desktop in these languages yet (G311).
- In high contrast, BIcraft's visuals tell their series and values apart by hatchings, dashes, shapes
  and sizes, in Power BI and in BIcraft's own drawing (G312).
- Reports read from right to left: a page or a visual can be given a reading direction, from right to left
  or the model's language's. Tables, matrices, slicers, cards, legends and axes then start from the right, on
  screen, in images and in PDFs. By default none is set and a report is drawn from left to right as before,
  in Arabic or Hebrew too. Power BI Desktop has no such setting and shows it from left to right, which
  BIcraft says at every save (G256).
- Contrast of a report's colours, and of a theme's, by WCAG 2.1's ratios: `report.contrast` (Check contrast in
  the command palette) lists each pair of colours, and the project tests' `contrast` rule fails those under
  a minimum you can set (G343).
- Project tests can hold pages to a composition: edges on a grid or columns, regular gutters, cards of one height in a row,
  category charts with a sort of their own, at most so many slicers a page. Each rule runs only when asked for (G343).
- `OData.Feed` calls the functions bound to an entity, an entity set or a singleton, sends dates, times,
  durations and binary values to functions, and filters durations and times in the service; its
  Navigator lists singletons as tables of one row (G69).
- `Value.NativeQuery` on SQL Server takes dates, times and dates with times as parameters (G68).
- Power Query keeps metadata on values: `meta`, `Value.Metadata`, `Value.ReplaceMetadata` and
  `Value.RemoveMetadata` work on any value and on the items of lists and records; before, `Value.Metadata`
  gave an empty record. Steps over a table still drop the metadata of its cells (G331).
- A DAX query with `WITH VISUAL SHAPE`, the form Power BI Desktop sends for a visual with visual
  calculations, is checked and run; it was refused as a syntax error (G318).
- A chart's legend too long for its room scrolls, in the app and in the HTML viewer, with the wheel or
  the keyboard; a funnel of many stages scrolls too. An exported page says how many entries are
  out of view ("+7") (G315).
- Pies, donuts, funnels and treemaps say how many negative values they do not draw. A funnel no longer
  draws a negative stage as if it were positive (G315).
- The HTML viewer draws charts short of room as the app does: legends at the sides, up to 60 series,
  waterfall labels, small charts without their axes, one legend for small multiples (G315).
- In the browser, a workspace without an open file says so and has a button to its files.
- BIcraft Card, List slicer and Matrix speak the seven languages of the other visuals, and the matrix writes
  each total with its own dynamic format. In all BIcraft's visuals long Japanese and Chinese names no longer
  overrun their place, axes shorten numbers as the language does (`1,5 Mio.`), and the Spec visual explains a
  broken spec in the reader's language. Not opened in Power BI Desktop yet (G377, G311).
- The language server knows the model's DAX user-defined functions, and those a query defines:
  completion, hover, signature help, go to definition, references and rename (G97).
- Manage relationships sorts by any column, filters by cardinality and direction, and has a menu on each
  row (G128).
- The cards of the Model view can show their source database, keep the columns of their relationships when
  collapsed, and put them first; the layout keeps the choice (`diagram.set`).
- The TMDL view shows the model's tree, whose menu scripts an object into a tab or onto the clipboard.
- The Visualizations pane has a Theme tab, and tables and matrices have style presets.
- Mark as date table can take the mark away; a folded ribbon group has key tips (G283).
- In high contrast, report pages and their PDFs tell a chart's series apart by hatchings, point shapes
  and dashes, and the legend shows the same ones: columns, bars, lines, areas, pies, treemaps,
  waterfalls, scatter charts, ribbons and maps (G312).
- A report read from right to left can be written so that Power BI Desktop shows it so too: Turn for Power
  BI Desktop, in the page's Format tab, or `report.turn_for_desktop`, off by default. Tables, most charts, new cards, list
  slicers, titles and places are turned with Desktop's own settings; BIcraft keeps the author's order and the edits made in
  Desktop, and each save names what Desktop leaves from left to right. No file written so has been opened in Desktop yet (G256).
- Views and `Odbc.Query` statements over SQLite and DuckDB files run `UNION`, `INTERSECT`, `EXCEPT`,
  `JOIN … USING`, `COUNT(DISTINCT …)`, `FILTER`, `GROUP_CONCAT` and `STRING_AGG`; SQLite's collations;
  DuckDB's `QUALIFY`, `EXCLUDE`, `ORDER BY ALL`, date literals and differences of timestamps.
- DuckDB's GEOMETRY columns load as well-known text (`POINT (1 2)`). SQLite tables without a rowid or with
  computed columns load on every thread, and so do DuckDB tables once their nested columns are removed.
- A query comparing a DuckDB column that declares a collation is refused; it compared bytes, a wrong answer.
- The Build pane shows the field wells of an imported custom visual, under the names, kinds and limits
  its package declares; fields are bound and checked as in a built-in visual, and its placeholder lists
  them. BIcraft still never runs its script (G80).
- A custom visual project can use its own JavaScript libraries (`externalJS`) and name its files of
  translated texts (`stringResources`); `visual.pack` and `visual.build` take `minify` for a smaller
  package and `source_map` to debug it in TypeScript. What is refused is named by its file and line (G80).
- The BIcraft Spec visual stacks areas and lines as well as bars, by value or to 100 %: positive and
  negative values apart, a missing value left out of its row's stack, in small multiples, from either side
  and in high contrast. Not opened in Power BI Desktop yet (G105).
- Power Query reads text files of fixed width: `Csv.Document` splits at a list of positions, and at any
  delimiter of a list or at white space; `ExtraValues.List` and `CsvStyle.QuoteAlways` work. `Text.Contains`,
  `Text.StartsWith`, `Text.EndsWith` and `Text.PositionOf` use a comparer written in the query,
  `Text.Proper` knows the Turkish `i`, a column changed to `datetimezone` takes the refresh's offset, and
  dates such as `13 de agosto de 2025 15:43:00 -03:00` are read (G108).
- In the browser, a screen reader's own keys find the whole app: its panes, lists and buttons are offered as
  headings, lists and buttons, once asked for or as soon as the keyboard moves the focus. Not tried with a
  screen reader yet (G84).
- A table a DAX query defines (`DEFINE TABLE T = …`) is read like a table of the model: `T[c]` in the
  result and in `SUM`, `VALUES`, `SUMMARIZECOLUMNS` or a filter, and `COLUMN T[x]`; before, its columns
  came out as `[c]` and `T[c]` was refused. Renaming a model column from an editor follows it into the
  tables of open queries (G347).
- After opening a `.pbids`, `.vpax`, `.pqt`, Dataflow or CDM file, or importing objects from one, the app
  lists what was left out of the model (Import notes), and again from the status bar or File › Info.
- A Common Data Model folder opens from its manifest (`*.manifest.cdm.json`), with its schema documents
  and its CSV and Parquet partitions.
- Redact a copy can show first what it would replace, by kind and place, without showing the values. It
  also replaces the tables, schemas and databases a native SQL query reads from.
- The legends of BIcraft's own visuals and of Spec visuals scroll when their names do not fit, in the app
  and in Power BI, and say how many are out of view; the last names were left out without a word. Not
  opened in Power BI Desktop yet (G315).
- The HTML viewer draws a treemap's details, a donut's total, the names of a scatter's points, ribbon
  charts, smooth and stepped lines, the titles, cards and KPIs of the Fluent 2 theme, and small multiples
  on one value scale (G315).
- BIcraft Org Chart: BIcraft draws the pictures held in the data (`data:` addresses) on screen, in PNG
  and in PDF, as Power BI does; a tree too large to be read in its visual is moved by dragging it, with
  the wheel or from the keyboard, and a button takes it back. Every series of a BIcraft Marimekko takes a
  colour of its own, not the first six only. Not opened in Power BI Desktop yet (G109).
- Show as a table: the table scrolls through every row, its rows select data points and cross-filter as
  the visual does, its headers sort it (Shift+click for several columns), **Remove sort** takes the sort
  away, and the table goes under or beside the visual, all from the keyboard too. A visual's header now
  shows under the pointer. `visual.set_sort` takes several fields (`then`).

### Changed

- A server sends a reader nothing of what other callers did, no condition of a filter hidden from
  readers and, under model roles, no query text; an embedded report comes with no text of its model.
- A PBIX of 10 M rows is written in 2.4 s instead of 3.5 s (4 threads, Linux), and a large one opens with less than
  half the memory.
- A TMDL script that would leave a relationship, a sort-by column, a hierarchy level or a role without
  its column or table, or two objects of the same name, is refused whole instead of applied (G98).
- BIcraft's visuals no longer draw everything again when only the selection changes (G151).
- JSON files, workbooks, SQLite and DuckDB files load two to five times faster and use a fifth to
  two thirds of the memory; in the Power Query editor, a step below a group by shows again nine times
  faster after an edit above it, over a file of a million rows.
- More DirectQuery visuals are answered by a grouped query at the source instead of reading the rows
  back: measures made of several sums (`DIVIDE`, differences, `CALCULATE` with a filter, shares of a
  total, last year's value, year to date), `COUNTROWS` of a `FILTER`, and relationships on dates. The
  source sends fewer groups and joins fewer tables. Over 5 million rows in a local PostgreSQL, a unit
  price by category and year takes 0.6 s instead of 6.6 (G10).
- Texts come in one order everywhere, the model language's: the Data view, legends, matrix columns,
  small multiples and slicers of an English model listed `école` after `z`, where its sorted tables put it
  beside `ecole`; the HTML page and the app's query previews had orders of their own (G253).
- `MIN` and `MAX` of a text over some rows, and a `SUMMARIZE` of a large table, are faster and take less
  memory (G233).
- Power Query dates, times and durations keep seven decimals of a second instead of three; a load into the
  model still keeps the milliseconds. A `datetimezone` turned into a date, a time, a datetime or a number
  is taken at the local time, and dates written with a format in `ar-SA` are in the Hijri calendar (G330).
- `List.Modes` of an empty list and `List.LastN` without a count are errors, `Geography.ToWellKnownText`
  writes `POINT(1 2)`, and `try` of an `Error.Record` always gives its six fields, as Microsoft's
  reference pages say (G330).
- The browser app downloads 6.96 MB in gzip first instead of 7.29 MB: the fonts with Calibri's widths come
  when a text needs them.
- DirectQuery visuals with a filter on a measure, a top N filter or measures of two fact tables are
  answered by grouped queries too, instead of reading the rows back. PostgreSQL, MySQL and MariaDB
  apply those filters themselves where they can (G10).
- On MySQL and MariaDB, a DirectQuery visual over two related tables is about twice as fast (G281).
- Power Query steps that still went row by row are two to five times faster over large tables: columns
  added with `try`, lists or your own functions, a group by that is local, ignores case or computes an
  expression, columns split from the end or merged by a function, rows of a Parquet file or a database.
  A refresh of a million distinct texts takes a third less time (G248).
- Averages, sums and counts over the products, stores or customers of each cell, `RANKX` over what a
  report selects, `ADDCOLUMNS`, `TOPN` and `SELECTEDVALUE` of another column of the same table answer
  much faster when the measure is a ratio or a growth; several that were refused past the time
  allowed now answer (G238, G240).
- Charts under the Fluent 2 theme take Power BI Desktop's margins, so they show the same number of
  categories before scrolling; the names of bars, the labels over columns, the gap between two series
  and a card's accent bar in its rounded corners stand where Desktop draws them (G227, G334).
- A chart turned into a BIcraft Spec visual (`visual.set_spec`) keeps its second grouping field, as small
  multiples; it was dropped (G105).
- A large BIcraft Org Chart is no longer shrunk until its boxes cannot be read: a picture or a PDF of it
  shows it from its first root, as on screen. Small branches are spread evenly between large ones (G109).

### Fixed

- Sums of more than 128 terms, `ALLSELECTED` in a variable of a `FILTER`, and a query table's column named like a
  measure give the right value where several conditions are read together (G285).
- Totals and averages in SQL over a DuckDB file were wrong by a power of ten when the values had different
  numbers of decimals (`SUM(COALESCE(price, 0))`), and its `ANTI`, `SEMI`, `ASOF` and `POSITIONAL` joins ran as
  inner joins: these are now refused by name (G164).
- In a SQLite file, a column added later with a default written as a name or in parentheses is no longer blank
  in the older rows, nor a key typed `[INTEGER]` in every row; `SUM` of whole numbers kept as texts is a
  whole number, and a write-ahead log over 256 MB is read (G161).
- The privacy firewall also stops a private value sent in a filter on grouped rows or as a parameter of a native query (G69).
- `OData.Feed` no longer sends the `Authorization` and `Cookie` headers of a query to another host the feed
  redirects to, and a key a web address repeats is no longer in an error (G69).
- `Table.RowCount` of a Dataverse table of more than 5,000 rows counts them all; the service's own count
  stops there (G69).
- `OData.Feed` of an address that is one property reads it with its type; `More Columns` holds undeclared
  fields only, whatever columns are kept (G69).
- A column that does not exist, chosen beside a binary one, is an error instead of being left out (G68).
- A Delta table whose last commits are missing is refused; it was loaded at an older version (G108).
- Two equal `datetimezone` values are one key again in `Table.Distinct`, groups and joins, and a sum of
  durations or a list of dates past what M holds is an error (G330).
- A Parquet file with a timestamp far out of range, such as DuckDB's `infinity`, loads with an error in that cell; the
  whole table was refused. A small damaged one can no longer ask for gigabytes of memory (G330).
- In an embedded report, a table or a slicer of more than 1,000 rows scrolls to its last one; it stopped at
  the first 1,000.
- A measure's dynamic format string, and a calculation item's, is drawn on the page: each value has the
  format its own context gives, in tables, matrices and their totals, cards, KPIs, data labels, tooltips,
  titles and CSV exports, in BIcraft's own visuals, here and in Power BI, in decomposition trees and in the
  HTML viewer. One that cannot be evaluated is said (G345).
- Over a DirectQuery table, a visual whose measure has a dynamic format string is answered by a grouped
  query, as any other; it read every row of the table (G345).
- The HTML viewer writes the scaling commas and the literal text of a format string (`#,0.0,, "M€"`).
- The expression of a calculation item can call the model's functions (G345).
- A DAX query that finds no data in a file never refreshed advises a refresh (G345).
- A setting that names a value in another case than the data (`NORD` for `Nord`) is that value's: its colour is
  edited in place instead of doubled, and a Sankey's node colours, expanded matrix members, organization
  chart nodes, the emphasized series, the choice of BIcraft's slicer, a key influencers class and data groups
  find it. A group column in French no longer takes `École` and `école` in two groups (G369).
- In dark mode, the numbers, the yes/no values and the sort mark of a command's answer, and the "Update model"
  buttons of the DAX query view, are readable (G373).
- `OData.Feed` no longer takes a page on another host, or an error in the middle of a page, for the end of
  the rows: it says so instead of loading part of them.
- `Web.Contents` reads gzip and deflate answers, follows redirects and waits before it asks again as
  Microsoft documents, and reads pages in their own character set.
- A SQL Server that made its own certificate is accepted when the connection trusts any certificate.
- A password written in a web address is no longer repeated in an error.
- A report template chosen over unsaved changes shows at once; the File view stayed open over it.
- Two identifiers of 17 to 19 digits next to one another are two keys: products related by such numbers
  each showed the sales of both (G285).
- `RANKX` over `CALCULATE` with a filter that reads data (`FILTER(Sales, …)`) ranks among the right
  values (G285).
- A visual grouped by a table joined one-to-one keeps its blank row when the other table is filtered
  (G285).
- A Parquet column of no declared type gets the type all its values give, not the first rows' (G285).
- In high contrast, BIcraft's visuals drew no box, whisker or median of a box plot, no band or
  target of a bullet, no value of a gauge and no link of a Sankey: they show again, and a calendar's day
  without data is told from a day with data. Seen in a browser, not yet in Power BI Desktop (G151).
- Report pages drawn by BIcraft: data labels no longer lie on one another, negative values keep
  their label, waterfalls draw theirs, charts of more than twelve series draw them all, 100 % charts
  draw negative shares, legends say how many entries did not fit, small multiples have a legend,
  and small charts give up their axes before their data (G146).
- A DirectQuery visual under a filter that keeps blanks on a related table ("is blank", "is not
  Bikes") counted the rows of the values it dropped (G10).
- Files made to do harm no longer end the program, hang it or fill the memory where new tests found they
  could: SVG images, XML documents, test files, best-practice rule files and a custom visual's sources stop at a bound.
- Long JSON objects, M records, DAX expressions with thousands of variables or `SWITCH` cases, and files with
  thousands of repeated headers are read in a time in keeping with their size; a new report from a template is
  made faster.
- A report made from a template in January or later compares the same months of both years: Retail
  executive would have shown +17.5 % of growth in January 2027 instead of +5.5 %. Weekly templates keep
  their weekdays, and the budget, the seasons and the cohorts follow the date.
- The report templates show all the rows of their tables again, their texts all read on their
  background, Plant performance's bars start at zero, and the keyboard goes through a page from
  its title down (G153).
- With the value axis hidden, bar charts under a Fluent 2 theme put the label of a bar too long for it
  inside the bar's end, draw no gridlines when only the theme asks for them, and take a custom
  theme's axis text sizes, as Power BI Desktop 2.161 does (G334).
- Temporary folders BIcraft makes (a view's Convert and Redact on a server, `bicraft-cli diff --git`,
  a Python or R script) go after an internal error too, are open to their owner only on Linux and
  macOS, and one left by a crash is removed a day later. A PDF made for printing stays in the
  temporary folder for a day, no longer for good (G336).
- Whole numbers of 16 to 19 digits, such as identifiers, keep all their digits in queries, visuals,
  slicers, filters, `FORMAT` and exported data. Two identifiers next to one another could be taken for one, and
  a total over them was then wrong; a filter on such a number was refused (G286).
- The best-practice rule on unnecessary measures no longer names a hidden measure the open report uses, in a title for
  instance (G343).
- The average, median, percentile and trend lines of a large chart read every row, no longer the points
  drawn or the first 1,000 rows; a trend no longer changes as its chart scrolls (G309).
- A table with a binary column (`varbinary`, `rowversion`, `BLOB`…) loads: a Power BI model holds no
  such column, so it is left out and named in the load's warnings, for every source. One such value
  refused the whole table before (G68).
- File listings (`Folder.Files`, `SharePoint.Files`, HDFS, Amazon S3, Azure) load as they are, without
  their contents and attributes (G69, G58).
- A SharePoint site that is busy is asked again after the wait it names (G69).
- `Number.From("12.3%")` is 0.123 exactly, and `Number.Log(x, 10)` and `Duration.TotalHours` no longer
  miss the last digit (G330).
- A sum or a product of more than about 250 operands is no longer refused as too deep (G317).
- In a DAX user-defined function, a variable that has a parameter's name keeps its own value
  (`(t) => VAR t = 2 RETURN t` is 2), and a variable of the caller or of the function no longer takes
  the place of a table or an argument of the same name (G97).
- Two values the model's language keeps apart by case (`ILIK` and `ilik` in Turkish, `École` and `école` in
  English) are no longer shown as one: a slicer ticks, a click marks and a colour goes to the value picked,
  in the app, the browser's viewer and the exports. Analyze a data point tells them apart too, and the
  Filters pane ticks a value the report spells in another case (G293).
- An Excel sheet with a row inside a comment or a CDATA section could give a row too many (G277).
- In a model with two fact tables, a DirectQuery visual of one could show an empty row for a month or a
  product that has none, and read the other table whole to find out (G10).
- A DirectQuery visual could show blanks where another visual of the page had sent the same query, and
  could ignore a filter on a measure when it had too many values to evaluate (G10).
- The best-practice rules finish on models of thousands of columns and measures: finding duplicate
  measures used to stop at 1,000 or so and report the rest as not evaluated (G287).
- A sheet of an Excel workbook whose last column has its first value far down (past 65,536 rows) and no header
  refreshes again; the refresh said the column was not in the source (G285).
- Under a role that hides a dimension's blank row, a line chart no longer draws the facts without a match under a
  blank legend, which no other visual showed (G285).
- With several roles, a visual and `TOPN` list the blank group of the facts whose key matches nothing, as
  `SUMMARIZECOLUMNS` did: their rows add up to their total again (G285).
- **Show items with no data** no longer lists an identifier of 17 to 19 digits a second time without its value,
  and past 100,000 items adds none instead of the first ones (G285).
- Shift+F10 and the Menu key open a visual's menu at every press in the browser, not one press out of two or
  three (G84).
- A model whose related identifiers of 16 to 19 digits are next to one another saves to a PBIX: they were taken
  for a repeated key, and the save was refused (G323).
- Visual calculations keep all the digits of whole numbers of 16 to 19 digits, and two such identifiers next to
  one another are two members of an axis: a running sum counted one of them only (G324).
- Small multiples draw every category of a panel instead of a scroll bar that could not be used, and a
  narrow ribbon chart no longer cuts its first category name (G315).
- An embedded report can be left with the keyboard: Tab goes through its visuals and page tabs and out of
  the frame, where it stayed among the tabs.
- Two actions of a reader at almost the same time, such as a slicer's item and a page tab, both hold; the
  second undid the first.
- An embedded report comes back by itself after its server restarts, its workspace sleeps or the server had
  no room for it.
- Export to PDF of the page shown works in an embedded report, and Print in the browser prints the report:
  the first was refused, the second printed an error page.

## [0.13.0] - 2026-12-23

### Added

- Hebrew and Arabic are drawn in the order they are read: on the pages, in images and PDFs, and in
  the app's labels, buttons, lists and menus. Text boxes still misplace the caret in such text
  (G254).
- Remove unused lists what it would remove, with a box for each object, before removing anything.
- In the browser, the title row downloads the saved file from a server, or opens it in Power BI Desktop
  from `bicraft-cli view`; both say when it lacks unsaved changes.
- What an agent or another editor changes is outlined for a moment on the page and in the Model view,
  and the status bar gives the time of the last command.
- `bicraft-cli view --read-only` can follow the active page or turn the pages on its own.

### Changed

- The start screen shows only what starts work: the notes on translations and the portable folder
  moved to Options.
- `bicraft-cli view`, `mcp --view` and `serve` open the app in the browser. `--ui html` keeps the older
  HTML page for this version; it goes in the next. A browser without WebAssembly, WebGL 2 or WebGPU
  gets a link to that page.
- In a window under 860 points wide, the panes open over the page, one at a time.
- A window that lost its server counts down to the next try, and a server with a newer format is said.
- The Problems pane replaces the Validation view: every check, in every view.
- Forms have named fields, say what they do, and end with their verb (Add, Save) instead of Run;
  answers read as lists and text, with the raw JSON under Details.
- An empty model offers Get data and Enter data, an empty page says how to add a visual, and Options
  opens without a file.
- The Filters pane starts closed in a window narrower than 1280.
- A file opens sooner. From the double click to the first page with its data on a Windows laptop
  (medians of 5 starts), a report of 10 million rows takes 0.63 s instead of 2.52, one of a million rows
  0.60 instead of 1.32, a small one 0.49 instead of 0.71. The file is read while the window is made,
  and the page shown is computed before the others and the checks. The status bar says which table is
  loading (G270, G271).
- A project without saved data opens faster from the second time on, when its queries read local files or
  nothing outside the project: a page over a million rows made by a query is drawn in 0.35 s instead
  of 9.5 (Linux, 4 threads). The rows are kept in a cache folder of this user, never in the project,
  and read back only while the query, its parameters and the content of its files are the same.
  `BICRAFT_TABLE_CACHE=off` keeps nothing (G270).
- Files load faster. On four threads, 10 million rows of 6 columns load from CSV in 0.5 s instead of
  3.6 to 4 s, with a third of the memory, and from Parquet in 0.23 s instead of 0.7 to 0.9 s;
  importing that CSV into a `.pbix` takes 6.0 to 6.5 s instead of 15 to 16 s (G261, G262).
- Queries answer faster. On four threads over 10 million rows, a running total by month takes 19 ms
  instead of 55, a rank of 1,000 products 15 instead of 25, a filtered sum 12 instead of 17, and most
  other sums a tenth to a third less; the first answer after opening the file comes in 0.26 to 0.30 s
  instead of 0.34 to 0.38 s for those three. Opening a large file no longer decompresses all of its
  data, only the columns a query reads (G238, G263).
- A page is drawn again with less work: with 20 visuals over a million rows, 5.9 ms a frame (median)
  instead of 12.3.
- The ribbon is laid out by task: Home for everyday work, Modeling for tables, measures, security
  and calendars, with a name under each group. The Report tab is gone; its buttons are in the other
  tabs, the panes and the status bar.
- Save, Undo (with the history), Redo, the theme and Settings are in the title row, always in sight.
  Reload is in File > Info and on F5.
- View has a button to show or hide each pane; the pages' and the diagram's zoom are in the status bar.
- Every dialog ends the same way: its buttons at the right, always in sight, the primary button
  then Cancel. A primary button that is disabled says why.
- The page keeps about 40 % of the window's width whatever panes are open; the panes that do not
  fit wait on the right rail and come back when there is room.
- New visual adds a stacked column chart on a free place and selects it.
- The Data view opens a table with a computed column of a million rows about a quarter faster
  than in 0.12.0, which had made it slower than 0.11.1.
- The browser app is a quarter smaller to download: 7.30 MB in gzip instead of 9.60 MB. The icon
  gallery, the templates' pictures and the interface's languages come from the BIcraft server when
  they are used, and the glyphs of emoji and extended Greek when a text has them (G259).
- `CALCULATE` with `FILTER` over a whole fact table is as fast as a filter written on the column: by
  month over 10 million rows, 0.05 s instead of 9 s. A measure in the condition is as before (G239).
- Scrolling a table or a list slicer of a million rows past its first rows shows them sooner: their
  data is read in under 1 s instead of 2.4 to 3.5 s (G247).

### Fixed

- The arrow of the Reload button points along its arc, and the Dark theme, Contrast, Duplicate, Paste
  and stacked chart icons are drawn cleanly.
- The Power Query editor keeps its panes in the window under a long formula, a long description or
  a long error: each scrolls. Its tabs, ribbon and preview look like the main window's.
- Model properties, Interaction settings, Theme colors and Text classes open the window that holds
  their settings.
- No key acts on the report behind an open dialog.
- Every built-in visual type has a name in the panes, and a slicer without a title shows its field.

## [0.12.1] - 2026-12-23

### Fixed

- The Linux AppImage opens its window on a minimal system: it carries libxkbcommon,
  libxkbcommon-x11, libXcursor, libXi and the libraries they need, and uses them where the system
  lacks one. Before, the app ended with "Library libxkbcommon-x11.so could not be loaded" (G260).
- On Linux, when a library of the window is missing, the app names it and the package to install on
  Debian, Ubuntu, Fedora and Arch, and does the same when there is no graphics driver, instead of
  panicking.

## [0.12.0] - 2026-12-23

### Security

- An embed frame exports nothing unless its token allows it. Before, the frame showed no button
  but its view answered every export a reader may ask for, and without model roles the frame's
  token could Convert and download the whole report. A site that relied on those requests adds
  `export` to the tokens it asks for.

### Added

- The interface speaks German, Spanish, Brazilian Portuguese, Japanese and Simplified Chinese
  as well as English and French. These translations are automatic and wait for the review of
  native speakers, the French too: the app says so and links to the file to correct. The
  words BIcraft writes in a visual (titles, totals, slicers) exist in Simplified Chinese too (G257).
- The interface's language is chosen in the app, on the start screen or in Options › Global ›
  Regional settings, each language under its own name, and is kept in the settings; until then it
  is the system's, and `--lang` names another for one window. A language is now one file,
  `crates/ui/lang/<tag>.json`, that a translator edits without touching code; a phrase it lacks
  shows in English, and one no native speaker has read says so, with a link to the file.
  How to add a language is in `docs/translating.md` (G257).
- `bicraft-cli merge`, and git's merge-driver form `bicraft-cli merge-driver %O %A %B %P`,
  merge two branches of a PBIP project file by object: a `.tmdl` file, `model.bim`, or a PBIR
  `report.json`, `pages.json`, `page.json`, `visual.json` or bookmark file. Two measures added to
  one table on two branches, or a visual moved on one branch and retitled on the other, merge
  clean. A save that only reorders objects is not a change, and a rename recognised by
  `lineageTag` follows the object. A property changed on both sides is a conflict, reported by
  object and property; in a `.tmdl` file, an expression or a description gets git's conflict
  markers around that object's lines only. The engine command is `file.merge`; the git setup is
  in `docs/diff.md`, "Merging branches".
- The Format pane formats several selected visuals at once: the cards they share, a value that
  differs among them shown as Mixed, each edit one command over all of them (one undo step).
  `visual.format`, `visual.set_title`, `visual.axis` and `visual.tooltip_page` take `visuals`,
  all or nothing. A selected group's Format pane offers Select its visuals.
- The Data pane's search box: Enter or Down arrow takes the focus to the first match.
- A slicer item whose label is cut with an ellipsis shows it whole in its tooltip.
- The language server checks, completes and explains the M of a TMDL file's partitions and
  shared expressions in place, as it does a `.m` file, and reads a TMDL file's DAX as the whole
  expression the cursor is in, not only its line; it lists a file's outline (document symbols)
  and the references to a table, column or measure across the project's DAX, and renames one
  across the project's files as the engine's rename does, refused with its message where it refuses;
  it offers the fixes of `model.analyze`'s findings as quick fixes in a TMDL file, and reads again
  the files changed outside the editor when the client reports them (G214).
- The language server formats a TMDL file (the model writer's indentation, blank lines and
  spacing, its DAX and M laid out) keeping every entry, description, annotation and line ending,
  and returns no edit when the result would not read back as the same entries. It reads a
  `model.bim` project from the open `model.bim` buffer, with go to definition to the object's line
  there, and a rename rewrites the bodies of a `.dax` query's `DEFINE FUNCTION`s (G214).
- The Format pane's General cards start with Size and position: the X, Y, width and height of
  one visual, several selected ones (Mixed where they differ) or a group, in report pixels, and
  Lock aspect ratio. Each edit is one undo step; a value off the page is refused and the card
  says why. `visual.move` takes `within_page`, which refuses such a rectangle instead of
  warning.
- In the browser, the viewer and the embed page give screen readers the report in words: the page's
  name, each visual's title, alt text and values, and the window's messages (G162).
- `CUSTOMDATA()` in role filters and measures: the text an embed token (`custom_data`,
  `bicraft-cli serve token embed --custom-data`) or a reader grant of the configuration file
  carries, blank without one; it was an unsupported function (G162).
- `--reader-grant SUBJECT=WORKSPACES:ROLES` and `BICRAFT_AUTH_READER_GRANTS` name the model roles a
  reader sees the data through, as the configuration file's `model_roles` does
  (`group:west=sales:West,North%20West`) (G162).
- Connected to a BIcraft server, an owner makes embed tokens in the app (desktop and browser):
  an **Embed** button in the status bar opens a dialog that makes a token for the open report
  (lifetime, model roles, user name, custom data), shows it once with the HTML that frames it,
  lists the tokens this server process issued and revokes them. The server gains
  `GET /w/<id>/view/embed-tokens`, owner only, without any token in it, and `embed-token` now
  answers the address of the embed page (`docs/embedding.md`, "The owner's screen").
- An embed token may allow its frame to export the page to PDF and print it (`export: ["pdf"]`),
  to export a visual's data (`["data"]`), or both (`--allow-export` on the command line, two boxes
  in the owner's screen); the frame then shows the controls, and the file holds only what the
  token's roles let its reader see (`docs/embedding.md`, "Export and print").
- The app draws Chinese, Japanese, Korean, Thai, Hindi, Arabic and Hebrew text, on its pages and in
  its own panes, instead of boxes: on the desktop with the computer's fonts (`BICRAFT_FONT_DIRS`
  first), in the browser with fonts its server makes for the characters needed, from
  `--font-dir DIR` (new on `bicraft-cli view` and `serve`), `BICRAFT_FONT_DIRS` or its system's
  fonts. Chinese characters follow the model's language, then the app's. Hebrew and Arabic
  are not reordered yet: numbers beside them, and in the panes the words of a phrase, are in the
  wrong order, and the app says so
  ([render.md](docs/render.md#characters-the-bundled-faces-lack-in-the-app-2026-12-22)).
- Five more cultures: Basque (eu-ES), Galician (gl-ES), Kazakh (kk-KZ), Serbian in Cyrillic
  (sr-Cyrl-RS) and Thai (th-TH): numbers, currency, percentages, dates, display units and sort
  order. Thai dates are written with the years of the Buddhist era, and read in either. Their data
  is Unicode CLDR's and was not compared with Power BI Desktop
  ([locales.md](docs/formats/locales.md#five-cultures-from-cldr-alone-2026-12-22)).

### Changed

- A line, area, column or combo chart over a continuous axis chooses the points it draws while
  its result is evaluated instead of once every row is written: its whole range of 1,000,000
  categories took 0.54 to 1.06 s instead of 3.6 to 5.3 s (BIcraft's own numbers, one Windows
  machine shared with other builds), and the result kept for its next reads holds the points
  drawn only. The points drawn are the same (G212).
- The Power Query editor keeps each step's preview once read: showing a step again, renaming a
  step or renaming a query evaluates nothing, an edit reads again only the steps from it down,
  and steps clicked while a preview is read wait for it, only the last one being read next.
  Home › Refresh preview reads the step shown again. The folding indicators of a query that
  calls no connector are given without evaluating its steps. On a 30-step query over a
  1,000,000-row CSV file, an edit of step 3 took 0.15 s instead of 61 s, renaming a step 0.04 s
  instead of 102 s, opening the editor 41 s instead of 95 s (BIcraft's own numbers, one Windows
  machine; G221).
- A Power Query preview starts from the steps an earlier preview of the session evaluated in
  full: an edit of a step below a group by no longer reads the source file and groups it again,
  the group by's table being kept (at most 128 MiB of tables, a source file changed on disk read
  again, Home › Refresh preview dropping them all). `query.preview` answers which steps it read
  from kept tables (`kept_steps`) and which it evaluated (`evaluated_steps`), and takes
  `refresh: true`. In the desktop app, showing another step while a preview is read stops that
  preview, which answers "cancelled by the client" (G221).
- A line of sums, minimums, maximums, counts or averages over a continuous axis takes the points
  it draws straight from the column store's codes, without making a row per category: its
  whole range of 1,000,000 categories is evaluated in 121 to 162 ms, and `visual.rows` answers
  in about 0.21 s where the first step took 0.54 s (number axis) and 0.91 s (date axis) on the
  same machine (BIcraft's own numbers, release build, a Windows laptop at 24 to 46 % load).
  Other charts choose their points from their rows as before, and the Performance analyzer
  records the `visual.rows` evaluation (`cause: "window"`) with which way was taken and why
  (G212).
- An iterator over a sum or difference of products, such as `SUMX(Sales, Sales[Amount] -
  Sales[Quantity] * RELATED(Product[Price]))`, with parentheses, signs, constants and more terms,
  and `AVERAGEX` of the same, is computed from one grouped scan per product when its columns hold
  whole numbers or Currency, in visuals, `CALCULATE` and `dax.evaluate`: over 10,000,000 sales, by
  month, 0.03 s instead of 15 to 18 s (BIcraft's own numbers, one Windows machine shared with
  other builds). The results are the same. The Performance analyzer names such a request "Sum of
  products" (G234).
- In the condition of a `FILTER`, a value that does not depend on the row, such as
  `MAX('Date'[Date])` in a running total, is computed once per cell instead of once per row, and
  only when a row reaches it; over a whole table (`ALL('Date')`, `ALLSELECTED('Date')`)
  comparisons with such values are read off the column's sorted values. A running total by date
  over 10,000,000 sales took 0.20 to 0.23 s instead of 4.7 to 5.5 s with `ALL('Date'[Date])`.
  With `ALL('Date')` or `ALLSELECTED('Date')`, all cells but the first 16 also share one read of
  the sales: 0.12 to 0.18 s instead of 5.5 to 5.8 s without it (BIcraft's own numbers, one
  Windows machine shared with other builds). The results are the same (G235).
- Tables, matrices and slicers of many rows, `ORDER BY`, the Data view's sort and a filter's
  value list sort sooner, in the same order: a row's sort keys are made at most twice instead of
  at every comparison, on every core. A slicer of 2,000,000 shuffled names took 5.5 to 5.7 s
  instead of 166 to 182 s, a table of 2,000,000 customers 11 to 14 s instead of 93 to 122 s
  (BIcraft's own numbers, one Windows machine shared with other builds) (G233).
- A `SUMMARIZE` over a model table that would build more than 2,000,000 rows is refused, with the
  same message, before the table's rows are read as values: 3.6 to 4.2 s instead of 46 to 50 s and
  0.8 GB at the peak instead of 4.4 GB over 10 M sales (BIcraft's own numbers, one Windows machine
  shared with other builds) (G233).
- A refresh or a save that writes a PBIX prepares each text column for the model's culture once,
  instead of at each use, and a relationship's unique side is checked on the column's distinct
  values: refreshing a table of 2,000,000 customers took 22 to 29 s instead of 47 to 54 s, the
  whole model (10,000,000 sales) 26 to 35 s instead of 37 to 42 s, and adding a relationship to
  its whole-number key 0.41 to 0.48 s instead of 1.5 to 1.6 s (BIcraft's own numbers, one Windows
  machine shared with other builds). The stored data is the same byte for byte (G236).
- A distinct count over a period (rolling days, year to date) of a column of many values counts
  the period's values with a bitmap when they are many enough, instead of sorting them: over
  2,000,000 customers and 10,000,000 sales, the customers of the last 28 days by day took 0.81
  to 0.88 s instead of 5.6 to 6.3 s, year to date by month 0.57 to 0.59 s instead of 2.0 to
  2.1 s (BIcraft's own numbers, one Windows machine shared with other builds). The counts are
  the same (G237).
- Model roles hold behind the Kubernetes controller: its gateway passes a reader's roles, user name
  and custom data to the workspace's pod, computed for each request; 0.11.1
  refused to start with such a grant. A pod too old to apply them serves no such reader (G162).
- When an embed token is revoked or expires without renewal, or a reader's sign-in ends, the frame
  or the viewer stops asking, takes the report off the screen and says "Your access to this report
  has ended", announced to screen readers; a renewed token brings the report back (G162).
- TLS and signatures use AWS-LC (`aws-lc-rs`) instead of `ring`, with rustls 0.23.49 and ureq 3.6.0.
  Connections now offer the post-quantum hybrid key exchange X25519MLKEM768 first and prefer
  secp384r1 to X25519; certificates signed with ECDSA P-521 or ML-DSA are now accepted. The first
  TLS 1.3 message is about 1.2 kB larger: a proxy or an old server that cannot take a hello longer
  than one packet now fails the handshake (docs/auth.md, "Cryptography and algorithms").
- Renaming or moving an applied step no longer makes the next Power Query preview read the source
  again: the tables kept follow what each step reads, not its name. On a 30-step query over a
  1,000,000-row CSV file, the edit after a rename took 0.003 s instead of 29 s (BIcraft's own
  numbers, one Windows machine). A preview replaced by a newer one is now also stopped on a BIcraft
  server, from the desktop app and the browser, without touching anyone else's (G221). A step that
  reads another query through `#shared` is no longer shown from a table kept before the query named
  that other query.
- Power Query steps run on columns, over blocks of rows on every core, instead of row by row:
  filters, added and transformed columns, type changes, renamed, removed and reordered columns,
  replaced and filled values, sorts, group bys, merges and their expand, with the same values,
  types, errors and row order. A function BIcraft does not compile still runs row by row. On a
  30-step query over a 1,000,000-row CSV file, opening the editor took 0.63 to 0.88 s instead of 29.9 to 42.5 s
  and refreshing it into a PBIX 0.80 to 0.91 s instead of 30.8 to 39.1 s (BIcraft's own numbers, same build with
  the change on and off, one Windows machine shared with other builds; G248).
- A measure made of several values, such as `DIVIDE([Sales], [Units])` or this year's sales against
  last year's, is computed over all the rows of a query or a visual at once instead of row by row.
  Over 10 M sales, sales, last year's and their change by product and month took 0.28 to 0.65 s
  instead of 3.3 to 8.9 s, the same by customer (2,000,000 of them) 1.1 to 3.1 s instead of more
  than 40 s (BIcraft's own numbers, one Windows machine shared with other builds). Visuals whose
  values can all be computed this way go up to 5,000,000 combinations of their grouping columns
  instead of 20,000. The results are the same (G238).
- A table, a multi-row card or a one-field slicer of more than 2,000,000 rows (dates, customers and
  products of 10 M sales) shows its first rows and scrolls to row 1,000,000, in the order and with
  the total of its export, instead of being refused; when its rows are not counted, the result says
  how many there are more than (`total_rows_over`). It is still refused when something reads every
  row, such as a filter on a measure or "Show value as" (G238).
- Measures over sets of customers answer sooner: new customers (`EXCEPT` with the buyers before the
  period, or a first purchase date), returning ones (`INTERSECT`), customers over an amount
  (`FILTER`, `ADDCOLUMNS`) and `RANKX` over all of them. Over 10 M sales and 2,000,000 customers,
  new customers by year took 1.0 to 5.8 s instead of 9.2 to 47 s, and by month 3.9 to 11 s where
  there was no answer in 600 s; the rank of every customer 1.5 to 5.6 s instead of 12 to 34 s
  (BIcraft's own numbers, one Windows machine shared with other builds). The results are the same
  (G240).
- `MIN` and `MAX` of a whole text column, `FIRSTNONBLANK`, `LASTNONBLANK` and a small `TOPN` by a
  text no longer sort every value of the column first, and what needs the whole order sorts it on
  every core. Over 2,000,000 shuffled names, `MIN` took 0.5 to 0.6 s instead of 13 to 18 s with
  0.9 GB at the peak instead of 2.5 GB, `FIRSTNONBLANK` 1.1 to 2.3 s instead of 171 s or more, and
  the first ten names 4.3 to 10.3 s instead of 30 to 41 s (BIcraft's own numbers, one Windows
  machine shared with other builds). The results are the same (G233).
- A refresh hands the columns Power Query made to the file as they are, encodes a table's columns
  several at once, and sorts large text columns faster; the files are the same byte for byte.
  Refreshing a merge of two large tables took 0.79 to 0.81 s instead of 2.44 to 2.55 s, a table of
  23 columns 0.62 to 0.72 s instead of 1.39 to 1.51 s, 1,000,000 distinct names 6.3 to 6.4 s instead
  of 14.2 s or more (BIcraft's own numbers, same build with the change on and off, one Windows machine
  shared with other builds; G248).
- The usual aggregations of a Power Query group by (sum, average, smallest, largest, counts, distinct
  count) and the added columns and filters written with `let`, `try … otherwise`, `is`, `as`,
  `List.Contains` or an optional field run on every core too. A query of these over 1,000,000 rows
  and 200,000 groups took 0.35 to 0.42 s instead of 7.0 to 7.6 s (BIcraft's own numbers, same build
  with the change on and off; G248).
- Combining tables, unpivot, pivot, splitting and combining columns, expanding records, and every kind
  of merge run on columns too. A query of these over 1,000,000 rows took 2.1 to 2.4 s instead of
  19.6 to 20.9 s (BIcraft's own numbers, same build with the change on and off; G248).

### Fixed

- The Data pane no longer rebuilds every table's field tree at each frame: on a model of 10,000
  columns and measures its trees are built once per model change and the search filters them
  once per keystroke.
- A partly selected "Select all" box of a list slicer is outlined as the other boxes, at 3:1
  contrast at least in every built-in theme (the report without a theme keeps its look).
- Line and area charts over text categories scroll once their categories are narrower than the
  least category width, as column charts do and as Power BI Desktop draws them, instead of
  squeezing up to 400 categories into the plot (#35).
- Under the Fluent 2 look, column, bar and combo charts show every category that fits before
  they scroll (one fewer before), as Power BI Desktop does (#35).
- A line over a date or number axis with several value fields keeps as many points as one
  (up to 3,500 categories), as Power BI Desktop draws it, instead of a third of them with three
  value fields (#35).
- A PBIX of a model in another language than English says so on its text columns, so Power BI
  Desktop reads them by that language's rules: it refused a Turkish file whose texts differ only by
  `I` and `ı` or `İ` and `i`, and regrouped French and German texts by English rules when it
  refreshed the file. A file saved by an earlier version is corrected by refreshing and saving it.
- The small trend lines and share bars of the Charity, Energy, People analytics, SaaS metrics and
  Supply chain templates are large enough for Power BI Desktop to draw; it showed a grey chart icon
  in their place.
- Scrolling a visual no longer loses moves while its page is being drawn: every move of the
  thumb, the track, the wheel, a touchpad or the keys counts from the position reached, the thumb
  stays under the pointer before the rows are drawn, and turning the wheel after going back to the
  top no longer jumps to the position seen before. Tables, matrices, cards, slicers and charts, in
  the app and in the HTML viewer (#35).
- Scrolling a table, a matrix or a chart of up to a million rows waits for the first rows read past
  the first 1,000 only: later ones come in a fraction of a second, where each took as long as the
  first (a matrix's last rows 0.1 s instead of 5 s). Rows still being read are drawn as pale lines
  at their place, and past half a second the visual says "Reading the data…" (#35).
- A measure iterated over the same table of values taken as two different columns
  (`SUMX(TREATAS(t, Sales[Quantity]), [Amount])` beside `SUMX(TREATAS(t, Sales[ProductKey]),
  [Amount])` in one query) gave the second the values of the first (G240).
- Texts sort in the order of the model's language, as Power BI Desktop sorts them and as saved PBIX
  files already stored them: `cote`, `côte`, `coté` in a French model, `ı` before `i` in a Turkish
  one. It holds for DAX (`ORDER BY`, `<`, `MIN`, `MAX`, `TOPN`, ranks, window functions), visuals,
  legends, matrix columns, slicers, visual calculations, the Data view and exports. Sums, groups,
  `=` and relationships are unchanged, and so is a model in en-US or without a language.
- A DAX expression built while a query runs never takes the column or the comparison rule found
  for an earlier one (a column beside its date variation, or `[c]` of another table).

## [0.11.1] - 2026-12-22

Fixes only: texts compared with a computed value were counted wrongly in some models, and three
access checks of the server and its Kubernetes controller were missing. Anyone who runs the
controller with readers held to model roles should update. Archives for Windows x64 (installed and
portable), Linux x64 (archive and AppImage) and macOS (unsigned and not notarized), with
`SHA256SUMS` and a CycloneDX bill of materials.

### Security

- `bicraft-cli controller` refuses to start with a reader grant that names model roles
  (`model_roles` in `--auth-config`): its gateway does not pass them to the workspaces, whose
  readers saw all the data. `bicraft-cli serve` applied them and is not affected.
- A document view opened with editor access is refused to its caller once they are only a reader.
- The live updates of an embedded report stop when its token expires; an open frame went on
  receiving them until it was reloaded.

### Fixed

- A text column of 64 values or more compared by `=`, `==`, `<>` or `IN` with a variable computed
  from data (`VAR v = MAX(T[c]) RETURN CALCULATE(…, T[c] = v)`) keeps every value equal to it, as a
  smaller column did: it missed those that differ by the case of Greek, Cyrillic or accented letters
  or by a ligature (`Ωmega` and `ωmega`, `straße` and `strasse`), so counts and sums were too small.
- Texts a column stores apart (`Ωmega` and `ωmega` in an en-US model, where the engine ignores the
  case of ASCII letters only) stay apart in slicers, filter cards, selections, highlights, expanded
  matrix rows, groups, sort-by columns, visual calculations, window functions, natural joins,
  `TOPNSKIP`, `SUBSTITUTEWITHINDEX` and `ADDMISSINGITEMS`, which took them as one.
- A query over a column that holds NaN no longer fails with an internal error, and every sort places
  NaN before the numbers whatever the order of the rows.

## [0.11.0] - 2026-12-21

Eleventh public release: matrices, charts, multi-row cards and slicers scroll through all their
content as tables do, up to 1,000,000 rows, a chart over a date or number axis is drawn over its
whole range, small multiples scroll, and exported pages show each visual as it is on screen
(#35); a language server for a project's DAX, M and TMDL files (`bicraft-cli lsp`); model and
report checks in a live Problems pane; user-defined aggregation tables; `RELATED` under the
relationships a `CALCULATE` activates or cuts, as Microsoft's engine answers it; more DirectQuery
visuals answered at the source; more DuckDB types and interval arithmetic (#30); cells selected
and copied in tables and matrices; outlines of paginated report files; and batch steps that use
earlier steps' results. Archives for Windows x64 (installed and portable), Linux x64 (archive and
AppImage) and macOS (Apple silicon and Intel, unsigned and not notarized), with `SHA256SUMS` and
a CycloneDX bill of materials.

### Added

- DuckDB files: TIME_NS and TIME WITH TIME ZONE columns load as times, BIT columns as their bits
  in text and BIGNUM columns as numbers, alone and inside lists and structs, in the file and in
  its `.wal`; a table holding a GEOMETRY column loads its other columns, the GEOMETRY cells being
  errors that name the type (issue #30).
- DuckDB views and `Odbc.Query` statements add and subtract intervals (`born + INTERVAL 1 MONTH`,
  `seen - INTERVAL '90 minutes'`) as DuckDB does, subtract dates, and name such columns without
  `AS` as DuckDB names them; `GREATEST` and `LEAST` keep an integer column's type on rows where it
  is NULL, as DuckDB does (issue #30).
- `docs/standing.md` scores each area from 0 to 5 against Power BI Desktop, with what is missing
  and the open gaps each score rests on; `cargo xtask plan-check` fails when the table cites a
  closed gap or misses an open gap of an area's crates.
- Paginated report files (`.rdl`) are outlined, read only: their data sources (connection
  strings with passwords, keys and tokens masked), datasets with their query text and fields,
  report parameters with their types, defaults and allowed values, and report items (tables,
  charts, text boxes, images, subreports) with the dataset and fields each uses
  (`rdl.outline`, `bicraft-cli rdl PATH`, the palette's Paginated report outline).
- A step of an MCP `batch` or of `bicraft-cli run --file` can use a value an earlier step of
  the same batch answered: `{"$ref": "0.visual"}` or, with a step `name`, `{"$ref":
  "chart.visual"}`. References to a missing or later step refuse the batch before anything runs;
  a path the earlier result lacks fails its step and an atomic batch rolls back as one.
- `bicraft-cli lsp`, a language server on stdio for the `.tmdl`, `.dax` and `.m` files of a
  Power BI project: diagnostics at their exact ranges as the files change, completion, hover,
  signature help, go to definition of a table, column or measure to its TMDL line, and
  formatting of DAX and M, from the checks the formula bar, the Advanced editor and the TMDL view
  run, against the model with the editor's unsaved TMDL buffers in place (`docs/lsp.md`).
- `tmdl.check` gives where each DAX problem ends (`end_line`, `end_column`) beside where it
  starts.
- `model.analyze` checks what an opened model or report can hold although the editing commands
  refuse it: two active relationships between the same tables, ambiguous filter paths, key
  columns of different types, sort-by cycles, sort columns with more than one value per value
  in the data, a measure with both a static and a dynamic format string, visible measures in
  hidden tables, Power Query names that do not exist, duplicate page or visual names, visuals
  off their page or of no size; each finding with its place and, when one command repairs it,
  that command (`model_rules`, CLI `--no-model-rules`).
- A Problems pane in the app, opened from the status bar, runs those checks in the background
  after each edit, lists the findings errors first, and selects a finding's visual, page, table,
  column, measure, relationship or query on a click; the status bar shows the counts.
- Manage aggregations on a table's menu in every Data pane and on the model diagram: a dialog
  maps each column of an aggregation table to the detail column (or table) it summarizes, with
  the checks Power BI Desktop's dialog makes, and writes the columns' `alternateOf` to TMDL,
  TMSL and PBIX (`table.set_aggregations`, also for the CLI and MCP).
- Visuals are answered from user-defined aggregation tables: a value an aggregation table
  summarizes at the visual's grain (Sum, Min, Max, Count, Count table rows, Average as Sum over
  Count, Distinct count of a Group by column; groups reached through relationships or mapped by
  Group by columns) is read from it, the highest precedence first, instead of the detail table,
  whose DirectQuery source is then not queried for it. The visual's data and the Performance
  analyzer's query detail name the aggregation table that answered, or why none did.
- The phone layout's tables and matrices select and copy cells as the report canvas's do:
  click, Shift and Ctrl clicks, Shift and the arrows from a focused cell, Ctrl+C, and Copy value
  and Copy selection on the right-click menu.
- Copy value on a table's or matrix's cell copies the value without its formatting (a plain
  number, an ISO date), while Copy selection keeps what the cells show; a selection of cells
  over rows scrolled past is now copied whole.
- The Data view's and the Model view's Data panes list display folders, with the same menu as
  the Report view's; a display folder's New folder asks for a name and the fields to move into
  it, in one undo step.
- The DAX query view's Data pane has Column statistics on a column, and its quick queries are
  commands (`daxq.quick_query`, `daxq.column_statistics`) that the CLI and MCP can run too.
- Create function in the Power Query editor makes the function as Power BI Desktop does: tied
  to the query it came from, in a new group named after it with that query and its parameters;
  when the query changes, Close & Apply writes the function anew from it.
- The Power Query editor's step settings open on Pivot column and Append steps.
- The Power Query editor's step settings also open on Choose columns, a filter that keeps a list
  of values (its filter menu, ticked as the step keeps them), Year, Month name, Is even and the
  other operations added as a new column, and Custom column, whose form gains a Data type list;
  every step Power BI Desktop opens its settings on now opens them in BIcraft too.
- More right-click items: a bookmark's menu in the Bookmarks pane has Data, Display and Current
  page, checked as the bookmark applies them, and All visuals or Selected visuals (the visuals
  selected on the canvas); a display folder's New measure in the Data pane puts the new measure
  in that folder. Unhide all, on a table or a display folder (Report, Data and Model views), is
  now one step: one Undo hides everything it showed again, and it shows hidden hierarchies too.
  `model.set_properties` takes hierarchies (`{table, hierarchy}`: hidden, description, display
  folder).
- Copying cells of a table or matrix on the canvas: Copy value works on every cell, a table's
  grouping columns and a matrix's row and column headers included. Cells can be selected (click,
  Shift+click for a range, Ctrl+click to add, or Shift and the arrows from a cell focused with
  the keyboard), outlined and named as selected for screen readers; Ctrl+C or Copy selection
  copies them as tab-separated text, with the column headers when whole columns are selected.
- A dropdown slicer's open list scrolls through every value of the slicer, not only its first
  1,000, and has a search box that searches every value (#35).
- A table with visual calculations or "Show value as" scrolls past its first 1,000 rows: a
  running sum or a percent of the grand total on any row is computed over the whole table, up to
  100,000 rows (#35).

### Changed

- Scrolling a long table, matrix, multi-row card, slicer or chart evaluates the visual once
  instead of once per window of rows read: 20 windows of a 45,000-row table took 45 to 69 ms
  instead of 695 to 801 ms, those of a 45,000-row matrix 0.75 to 0.79 s instead of 3.6 to 3.7 s
  (BIcraft's own numbers, one Windows machine) (#35).
- Scrolling past the first 100,000 rows of a table cuts each window from one evaluation too:
  20 windows past row 100,000 of a 300,000-row table took 0.37 to 0.40 s instead of 6.5 to 8.5 s
  (BIcraft's own numbers, one Windows machine). The results kept for scrolling are bounded by
  their memory (256 MiB) instead of their rows (#35).

- A new query group gets its place among its siblings when it is made, as Power BI Desktop
  writes it on every group when it saves. Power BI Desktop 2.161.851.0 opened the queries the
  editor writes, with the same rows, and saved query order, step descriptions and Include in
  report refresh as BIcraft writes them.
- **More DirectQuery visuals answered by one query at the source** (G10): a visual over a
  many-to-many relationship gets the fact's groups by its key, with no join, and the dimension
  read as its source holds it, so each group counts every fact row of its keys, no blank group
  appears and the total counts each row once, distinct counts and averages included; a
  both-direction relationship is joined also under a filter on a second dimension that filters
  the fact one way. Every DirectQuery visual that still reads the rows says why in its note
  (`direct_query.rows_because`).
- **DirectQuery: many-to-many and both-direction relationships in more visuals, keys beyond
  ASCII** (G10): a snowflake with a many-to-many step, a many-to-many dimension beside measures
  activating another relationship, and a fact column both related to a dimension and grouped for
  a many-to-many one are answered from the fact's groups, those dimensions read as their source
  holds them; a relationship filtering both ways is joined whatever the visual's filters, in
  snowflakes, beside other passes and for `RELATED`; text keys spelt several ways with values
  outside ASCII, or joined through another dimension, are joined upper-cased where the source's
  own upper-casing, read back, meets each value with the key the model relates it to (PostgreSQL
  keeps `é` and `É` apart as an English model does; MySQL, SQL Server, Snowflake and Databricks
  upper-case `é` to `É`, so a dimension holding `É` beside a fact holding `é` reads the rows
  there).
- **DirectQuery: snowflakes beside other passes, activated both-direction and many-to-many
  relationships, keys the source upper-cases otherwise** (G10): a visual mixing measures that
  activate a relationship (`USERELATIONSHIP`) with others is answered from the fact's groups
  through snowflakes too; an activated relationship filtering both ways is joined, and an
  activated many-to-many one has its dimension read as its source holds it; text keys the source
  upper-cases otherwise than the model (`é` beside `É`, `ß`, the Turkish `i`) are answered from
  the fact's groups by its keys as stored, the dimension read whole, instead of the rows; SQL
  Server `char` and `varchar` keys in the Central European, Cyrillic, Greek, Hebrew, Arabic,
  Baltic, Vietnamese and Thai code pages are joined under the binary collation of their code
  page. A key whose collation BIcraft does not know still reads the rows, and the note now names
  the collation as the reason.

### Fixed

- Exported pages draw each visual as it is shown on screen: Export to PNG, Export to PDF and
  Print keep each visual's scroll position, rows past the first 1,000 included, and a line, area,
  column or combo chart over a date or number axis is exported over its whole range (reduced to
  at most 3,500 points, as on the canvas) instead of its first 1,000 points. The scroll bars of
  exported tables, matrices and charts span their whole result (`report.render` and
  `report.export_pdf` take the positions as `scroll`). In the HTML viewer a waterfall's breakdown
  scrolls over Fluent 2's thinner bar and moves its plot for a long first label, and small
  multiples scroll through every multiple, in their values' order (#35).
- DirectQuery visuals over MySQL text keys in latin1 or another character set than utf8mb4, and
  over SQL Server `varchar` keys in the Turkish or a double-byte code page (Japanese, Chinese,
  Korean), are answered from the source's groups instead of reading every row: MySQL compares
  such a column converted to utf8mb4 under `utf8mb4_bin`, SQL Server as the Unicode text BIcraft
  reads (`CAST(… AS nvarchar(max)) COLLATE Latin1_General_100_BIN2`), so keys such as `izmir`
  and `Izmir` meet as the model relates them. Text conditions on those columns are sent to the
  source too.
- A variable gives a query's result column the type of its expression: `VAR x = 1 RETURN x` and
  `CALCULATE(VAR x = 1 RETURN x + COUNTROWS(Dim))` are whole numbers, as in Microsoft's engine
  (they were decimal numbers; the values were right), and so are a logical variable in
  arithmetic and a user-defined function's result over whole-number arguments.
- `RELATED` follows the relationship `USERELATIONSHIP` activates in its context, and no
  relationship `CROSSFILTER(…, NONE)` cuts, as Microsoft's engine does (Power BI Desktop
  2.161.851.0, 161 queries recorded): `CALCULATE(SUMX(Sales, Sales[Amt] * RELATED(Dim[K])),
  USERELATIONSHIP(Sales[B], Dim[K]))` reads `Dim` through `Sales[B]`, in snowflakes too. A table
  filter or a context transition (a measure activating another relationship inside an iterator)
  keeps the rows it was made with; `CROSSFILTER(…, NONE)` nested in such a `CALCULATE` cancels
  the activation; the combinations the engine refuses in one `CALCULATE` are refused; a
  snowflake's blank row reaches the next table. DirectQuery visuals with such a `RELATED`
  through middle tables are now answered from the source's groups (G204).
- Tables and matrices scroll through all their rows up to 1,000,000, not 100,000: a matrix of
  150,000 data rows scrolls to its last row and subtotals, and a running sum or a percent of the
  grand total past row 100,000 is the whole table's. The first screen of a long matrix shows
  the same rows and subtotals as its scrolled windows. A list slicer's "Select all" box is
  checked, cleared or mixed over every value, not over the values on screen, and a dropdown
  slicer's search finds values by the label the reader sees (`4,999`, not `4999`). Under
  `bicraft-cli serve` a reader's scrolling and See records read that reader's own slicers,
  selections and View as, not the shared session's (#35).
- A line, area, column or combo chart over a date or number axis draws its whole range, not its
  first 400 categories: as in Power BI the axis does not scroll, and the chart is drawn from at
  most 3,500 points, each stretch's lowest and highest values and the first and last kept, so a
  spike survives. The first screen is drawn from the snapshot as before; the whole range of a
  1,000,000-point line follows 3.0 to 4.0 s later (BIcraft's own numbers, one Windows machine). Column, bar, combo, line and area charts scroll through up
  to 1,000,000 rows of categories, not 100,000 (#35).
- A chart split into small multiples scrolls through all of them: past the panels its grid
  shows (36 at most, or its rows × columns), a scroll bar at its right moves it a row of panels
  at a time, and the multiples past the snapshot's rows are read from the engine as you scroll,
  so a chart of 500 multiples reaches its last. Before, the grid showed the first 36 multiples
  the snapshot's rows held. A chart whose axis is expanded down several levels scrolls through
  all its categories too, each with its label at every level, instead of stopping at the
  snapshot's rows (#35).
- A pie's or donut's data labels in automatic display units are all written in the unit of its
  largest slice, as Power BI Desktop writes them (`2K`, `0,2K`, `0,01K` rather than `2K`, `200`,
  `10`), and a ribbon chart's value axis under a Fluent 2 theme is scaled as a column chart's
  (over a tallest column of 2,020 its last tick is 2K, not 4K) (G196).
- A combo chart's secondary value axis (and a line's on a secondary axis) ticks as Power BI
  Desktop draws it on plots under 300 px tall: its own domain, made nice twice, fewer ticks on
  short plots (2 to 7 ticks 2, 4, 6 on a short combo where BIcraft wrote 5 alone), and the
  coarser step where Desktop takes it (2 to 9 ticks 5 and 10), also under a highlight (G196).
- The Power Query editor's French step names are the ones Power BI Desktop's French editor
  gives the same actions (`Colonnes permutées`, `Majuscule à chaque mot`, `Total calculé`,
  `Élément sélectionné est pair`…), for the 94 actions observed; the others keep BIcraft's own
  French (G67).
- A matrix, a multi-row card and a list, tile or button slicer with more than 1,000 rows scroll
  through all of them in the app (desktop and browser), as tables do since 0.10.0: their scroll
  bar spans every row, card or item, and those past the first 1,000 are read from the engine a
  window at a time as you scroll, the app holding at most one window per visual. A matrix's
  window is a range of its body rows (members, subtotal rows, items), with its subtotals and
  grand total the whole matrix's (up to 1,000,000 data rows; past them it scrolls through the first
  1,000 and the status bar says so). A multi-row card drew 200 cards at most before (#35).
- Column, bar and combo charts and a waterfall with a breakdown with more than 1,000 rows scroll
  through every category in the app: their category scroll bar spans all of them, and the
  categories past those shown first are read from the engine a window at a time as you scroll
  (every series of each category, a waterfall's steps), the legend and its colours the same in
  every window, the app holding one window per chart (#35).
- `bookmark.set` with `visuals: null` makes a bookmark apply to all visuals again; it used to
  keep an empty list of target visuals.
- A selection highlights pies, ribbon charts and combo charts as Power BI Desktop draws it: a
  pie's labels show the highlighted value and its share of the whole pie (`(0%)` alone where
  nothing is highlighted), a ribbon chart fades its segments, their highlighted part opaque, and
  joins only the highlighted parts by ribbons, and a combo's line goes through the highlighted
  values only.
- Bookmarks of a selection are written as Desktop writes them: a matrix cell names only the
  clicked value's measure, numbers and dates are kept as text in the model's culture, the
  bookmark's version is `1.3` with a selection and `1.0` without, its options name the
  selection's visual and keep only the flags that are set, and a bookmark of selected visuals
  still holds every visual's state. Desktop's own bookmarks of matrix cells, scatter points and
  table rows select the same points again.
- Line, area, stacked area and 100 % stacked area charts over a categorical axis no longer stop at
  400 categories: past 400 they scroll as column charts do (thumb, track, wheel, keys), and past
  the first 1,000 rows they read their categories a window at a time, the legend and its colours
  the same in every window. A hierarchy slicer scrolls through
  all its top-level items, read a window at a time past the first rows, instead of stopping at
  those the first 1,000 rows hold (#35).

## [0.10.0] - 2026-12-18

Tenth public release: visuals whose content overflows scroll (#35: a table through every row of
its result, matrices, charts' categories, slicers and multi-row cards, in the app and the HTML
viewer), right-click menus where Power BI Desktop has one (#36 and the rest of the app), ten more
connectors (82 of about 211 in Desktop's Get data run, 72 in 0.9.0), SQL over local SQLite and
DuckDB files, DuckDB 1.2 to 1.5 files with their write-ahead log, more DirectQuery visuals
answered by one query at the source, grouped visuals placed as Desktop places them, and an OpenGL
renderer for GPUs the default one cannot use. Archives for Windows x64 (installed and portable),
Linux x64 (archive and AppImage) and macOS (Apple silicon and Intel, unsigned and not notarized),
with `SHA256SUMS` and a CycloneDX bill of materials.

### Added

- **More connectors** (G21, G58), each with its Get data entry, credentials and Data source
  settings, tested against fake servers of BIcraft's own only (82 of about 211 connectors in
  Desktop's Get data run, 72 in 0.9.0): SIS-CC SDMX, Cognite Data Fusion (OData), Power BI
  datamarts, Azure Synapse Analytics workspace, Data Virtuality LDW, Smartsheet, Azure Cost
  Management, Microsoft Outlook Calendar, AtScale cubes and Google BigQuery (Microsoft Entra ID).
  SQL Server Analysis Services lists a cube's dimensions, hierarchies, levels and measures in the
  Navigator, and seven more entries take a Microsoft Entra sign-in.
- **SQL over local SQLite and DuckDB files** (G161, G164): SQL views and `Odbc.Query` statements
  run with BIcraft's own SQL subset, in each engine's own rules: joins, `WHERE`, grouping and
  `HAVING`, `ORDER BY`, `UNION ALL`, `CASE`, `CAST`, subqueries, `WITH`, window functions and the
  common text, number and date functions; what it does not run is refused by name. DuckDB's own
  answers to the test statements are recorded and agree.
- **More DuckDB files** (#30, G164): storage versions 65 to 68 (DuckDB 1.2 to 1.5) with their
  string, Roaring, Chimp and Patas compressions; ENUM, INTERVAL, UUID, TIMESTAMP_NS and nested
  LIST, STRUCT, MAP, ARRAY and UNION columns; and the changes still in a database's `.wal` (rows, updates,
  deletes, `ALTER TABLE`), replayed as DuckDB recovers them, a checkpoint stopped midway
  included.
- **DirectQuery visuals answered by one folded query** (G10): a table of several partitions folds
  into one `UNION ALL`; snowflaked dimensions are joined in the same `GROUP BY`; measures that
  activate an inactive relationship with `USERELATIONSHIP` are joined on it, beside the others;
  dimensions related on text keys are joined at the source when the keys match exactly, or
  upper-cased on both sides when the M query upper-cases them and every key is ASCII; a
  both-direction relationship is joined when every filter is on the fact; a Dual table read
  alone is read from its source. Every visual's note says which path answered it, and why a
  visual still reads the rows.
- **OData navigation, complex and collection columns** (G69): `OData.Feed` gives an entity's
  navigation properties as a record or a table, read from the service only when used (or inline
  with `$expand`), and complex and collection properties as records and lists; a model load
  leaves them out, unread.
- **The desktop window also draws with OpenGL** (G133): `--renderer wgpu|gl` (or
  `BICRAFT_RENDERER`) chooses the renderer, and when wgpu fails before the first frame (an old
  GPU) the app starts again once with OpenGL. The desktop app needs macOS 11 (Big Sur) or later.
- **Embed tokens revoked and renewed** (G162): an owner revokes an embed token
  (`POST /w/<id>/view/embed-revoke`), and the host page renews a token inside the frame with
  `postMessage`; the controller chart's `workspaces.pod.embed` values set embedding up for
  workspace pods.

- `OData.Feed` lists a service's singletons (a record read when used) and function imports (an
  M function typed from `$metadata`, each overload its own entry, called as `Name(p=…)`, or
  `Name?p=…` for v2/v3 services) in its navigation table; action imports are refused by name.
  Nested `$expand` options in the `Query` option are read inline, and `Edm.Duration` columns are
  typed `duration` and load as a decimal number of days (G69).

- A right click on a Power Query editor column header (or Shift+F10 on a focused one)
  opens a menu of the column commands, acting on the picked columns (#36).
- A right click on a Power Query editor preview cell (or Shift+F10 on a focused one) copies
  its value, filters its column by it or opens Replace values with it (#36).
- More right-click menus (G166): the Data view's column headers and Data pane hide a column or
  table, open New group, refresh a table, open its query in the Power Query editor (Edit query),
  add a measure or column and mark a date table; the model diagram and the Model view's Data pane
  do the same, and a relationship line's menu opens its properties; in the Power Query editor a
  query's menu copies its M and opens the Advanced editor, and a step's menu edits its settings,
  renames, deletes or inserts a step after it.
- Include and Exclude on a data point's right-click menu (a chart's mark, a table's or
  matrix's value): a visual-level filter that keeps only the point, or the points selected, or
  leaves them out (`visual.include`, `visual.exclude`). As Power BI Desktop does, a visual keeps
  one card of each: a second exclusion joins the Exclude card, an inclusion replaces the Include
  card's points, and the Filters pane lists the card's points ("Excluded (2)"), read-only, with
  its Remove, Lock and Hide buttons; files Desktop saved read back and filter the same points.
- More right-click menus in the Report view (G166): a Data pane field's Add to filters (the
  selected visual, the page or all pages) and Add to drillthrough (the page shown or another
  drillthrough page); a Data pane table's Edit query, Unhide all, Expand all and Collapse all; a
  well field's Conditional formatting (a table's or matrix's value) and New quick measure.
- Right-click menus in the Selection pane (Group, Ungroup, Hide, Show), the Bookmarks pane
  (Update, Rename, Delete, Group, Ungroup) and on a field of the Visualizations pane's wells
  (Move up, Move down), also opened with Shift+F10 on the focused row or field.
- The last right-click menus of the model and Power Query (G166): Properties on a table, column
  or measure (the Model view, with the object's Properties pane) in the Report view's Data pane,
  the Data view and the Model view; Unhide all in the Data and Model views; a Power Query step's
  Move up and Move down (`query.move_step`, greyed where the step would go before a step it
  reads) and Delete until end (`query.remove_step {until_end}`).
- Power Query's Extract previous on a step (the steps before it become a new query, which the
  query then reads, `query.extract_previous`), and a query's Create function
  (`query.create_function`: the parameters it reads become the function's) and Convert to
  parameter or back to a query (`query.convert_parameter`) (G166). The Data view's Data pane
  has a column's New quick measure, Rename and Delete from model, and the Model view a measure's
  Hide.
- The Power Query editor's queries list moves a query up or down among its group's queries
  (`query.move`, kept in the model's `PBI_QueryOrder` annotation, which `query.list` now
  follows), opens a query's Properties (name, description, Enable load, Include in report
  refresh; `query.apply {descriptions, order}`) and pastes a query with Ctrl+V; a step's
  Properties write its description as `//` lines above the step (`query.edit_step
  {description}`), shown as its tooltip. The Report view's Data pane has a display folder's
  Rename, Delete folder and Unhide all (G166).

### Changed

- **Drill as in Power BI Desktop** (G51): drill mode, the header icons and their enabled states,
  next level, a matrix's +/-, Expand and Collapse, and the drill state a report saves follow
  Desktop 2.161.851.0 on a synthetic report; new visuals take the report's "drill filters other
  visuals" setting.
- **Drawing closer to Power BI Desktop** (G34, G146): the decomposition tree's geometry, its
  negative values, data bars and tooltips; a waterfall's breakdown steps and their labels; the
  KPI's title lines and the Fluent 2 cards, measured on synthetic reports of ours.
- **Text columns sorted as Desktop sorts them** (G53): the sort order BIcraft's PBIX writer stores
  for a text column is the one Desktop gives it, and DAX's text comparisons left unobserved now
  follow Desktop's recorded answers.

### Fixed

- A table with more than 1,000 rows scrolls through all of them in the app (desktop and browser):
  its scroll bar spans every row of the result, and the rows past the first 1,000 are read from
  the engine a window at a time as you scroll (new read-only command `visual.rows`), the app
  holding at most one window per table; the total row stays the whole result's. A matrix, charts,
  slicers and multi-row cards still stop at the first 1,000 rows (#35).
- Grouped visuals are where Power BI Desktop puts them. Desktop saves a group member's position
  relative to its group; BIcraft read and wrote it as a page position, so Desktop's grouped
  visuals were drawn off by their group's position and a group BIcraft made moved when Desktop
  opened it. PBIR and legacy layouts are now read and written the way Desktop does, nested
  groups included, and a visual that did not move keeps its saved numbers (G188). Checked in
  Power BI Desktop: nested groups BIcraft made open in place from a PBIX and a PBIP.
- A bookmark captured with a data-point selection saves it the way Power BI Desktop does (a
  table row as one scope over all its columns, with the visual's measures and the cached
  values), and a bookmark Desktop saved with a selected table row now selects that row again
  when applied (G29).
- Group data does what Power BI Desktop does: the chart's legend shows the new group as a group
  field Desktop reads back, Group data on a chart that shows a group of the column adds to that
  group, elsewhere it makes a new group column (`Product (groups) 2` when the name is taken), and
  it is not offered on tables, matrices, points of two columns or true/false columns. Visuals
  Desktop saved with such a group field show their groups, and the Visualizations pane names it.
  Ctrl+click on a matrix's value after a row header (or the other way round)
  selects that point alone, as in Desktop (G75, G166).
- A slicer's items are check boxes (radio buttons for a single-select slicer) of the
  accessibility tree, named after their values with their checked state, and reachable from the
  keyboard: Ctrl+Right on the focused slicer enters them, the arrows, Home and End move between
  them (scrolling the slicer), Space selects as a click does and Ctrl+Space adds as Ctrl+click
  does; the status bar says the change (G173).
- A table's or matrix's scroll bar can be dragged and clicked, and the mouse wheel scrolls the
  rows, in the Report view (a selected visual scrolls instead of moving), focus mode, Reading view
  and the browser; the scroll bar is in the accessibility tree and takes the keys. The multi-row
  card scrolls the same way (#35).
- The category scroll bar of column, bar and combo charts and of a waterfall's breakdown can be
  dragged and clicked, and the mouse wheel over the chart scrolls its categories; a table or
  matrix wider than the visual scrolls sideways by its bottom scroll bar, the sideways wheel or
  Shift with the wheel. A selected chart scrolls instead of moving, and these scroll bars are in
  the accessibility tree with their orientation and take the arrow keys along them (#35).
- A list slicer, a new list slicer and a button slicer with more items than fit scroll the same
  way (thumb, track, wheel, keys), and an item clicked after scrolling is selected; a slicer lists
  up to 1,000 values (#35).
- A classic slicer's horizontal tiles that run past its width scroll sideways (a bar under them,
  the wheel, the arrow keys); a matrix's row headers stay in place while its values scroll
  sideways; column, bar and combo charts and a waterfall's breakdown scroll through every
  category the report gives the visual (up to 1,000; a bar chart stopped at 40, a column chart at
  60) (#35).
- The HTML viewer (`bicraft-cli view`) scrolls too: tables and matrices both ways, multi-row
  cards, list, new list and button slicers and horizontal tiles have a scroll bar in the
  accessibility tree whose thumb drags, whose track pages, that the wheel and the keys scroll; in
  high contrast the page is drawn from the reader's positions, charts' categories included (#35).
- The HTML viewer's slicer items are check boxes (radio buttons for single select) in the
  accessibility tree, named after their values with their state, and reachable from the keyboard
  as in the app (Ctrl+Right, the arrows, Space, Ctrl+Space, Escape) (G175).
- The HTML viewer's high-contrast page and the drawings of BIcraft's own visuals show again: a
  script error on the drawing's style left the page drawn as usual.
- A matrix with more than 60 column groups draws them all: it scrolls sideways to its last group
  and its total column, and its scroll bar spans every column; only the columns in view are
  built, so a wide matrix opens no slower than the first 60 groups did (#35).
- The HTML viewer's column, bar and combo charts scroll their categories (up to 1,000, as in the
  app) by their scroll bar, the wheel and the keys, its value axis spanning every category; the
  scroll bar names the chart and says the categories shown. Its waterfall draws a Breakdown's
  steps (each item's change, an Other step, the category's column), which scroll the same way
  (#35).

## [0.9.0] - 2026-12-16

Ninth public release: 32 more connectors (72 of about 211 in Desktop's Get data run, 40 in 0.8.0),
DuckDB database files in Get data, a report embedded in another site and a view-only viewer for
the server's readers, a Linux AppImage, macOS file dialogs that no longer run a modal loop (#29), and the renderer
compared visual by visual with Power BI Desktop on a render test report. Archives for Windows x64
(installed and portable), Linux x64 (archive and AppImage) and macOS (Apple silicon and Intel,
unsigned and not notarized), with `SHA256SUMS` and a CycloneDX bill of materials.

### Added

- **More connectors** (G21), each with its Get data entry, credentials, privacy levels and Data
  source settings, all tested against fake servers of BIcraft's own only:
  - databases: Oracle Database (BIcraft's own Oracle Net client), IBM Netezza, Azure HorizonDB,
    SingleStore, SQL Server Analysis Services in import mode (XML for Analysis);
  - Microsoft Fabric: Warehouse, Lakehouse, KQL Database, SQL database in Fabric, the Fabric SQL
    analytics endpoint and OneLake Files;
  - cloud services: Amazon S3, Amazon Athena, Delta Sharing, OpenSearch Project, Amazon OpenSearch
    Service, Elasticsearch, HL7 FHIR, Azure Resource Graph, Azure Cosmos DB (v1 and v2), Azure
    Table Storage, Azure HDInsight (HDFS), Salesforce Objects and Reports, Google Analytics 4,
    Google Sheets, Dynamics NAV, Business Central (on-premises), Intune Data Warehouse (v2),
    Starburst secured by Microsoft Entra ID, Active Directory (LDAP v3);
  - ODBC and OLE DB connection strings that name a driver or provider BIcraft stands in for (SQL
    Server, PostgreSQL, MySQL, MariaDB, Snowflake, ClickHouse, Databricks, Spark, Db2, Impala,
    Hive LLAP, Informix, Exasol, Vertica, SAP HANA; the OLE DB providers for SQL Server, Access
    files and Analysis Services over HTTP, and the OLE DB provider for ODBC).
  Throttled requests (Google Analytics, Azure Cosmos DB) are retried within bounds.
- **DuckDB database files in Get data** (#30): Get data › DuckDB database writes the ODBC query
  Power BI Desktop runs with DuckDB's driver; BIcraft reads the `.duckdb` file itself (storage
  version 64, the common types and compressions, ALP and ALPRD included), without the driver, and
  refuses by name what it does not read.
- **A report embedded in another site** (G162, [docs/embedding.md](docs/embedding.md)):
  `bicraft-cli serve --embed-origin` lets the named sites frame one report, view only, opened by
  a short-lived signed token (`bicraft-cli serve token embed`, or `POST …/view/embed-token`); the
  frame takes `?embed=1&page=&tabs=`. Helm values `viewer.embed.*`.
- **A viewer for the server's readers** (G162): a server's readers, and every caller of a
  `--read-only` server, get a reading view without the editing panes; View › Reading view and
  Report only switch to it in the app.
- **An AppImage of the desktop app for Linux** (#31): `bicraft-<version>-x86_64.AppImage`, next to
  the Linux archive, holds the same two programs and desktop files and runs without installing;
  called as `bicraft-cli` or with `cli` first it runs the CLI. Without FUSE,
  `--appimage-extract-and-run` runs it from a temporary folder. Built reproducibly by
  `cargo xtask dist` and listed in `SHA256SUMS` and the bill of materials
  ([docs/desktop.md](docs/desktop.md#the-appimage)).
- **A render test report** (G146): `cargo xtask oracle-gen rendertest` writes one synthetic
  report with a page per visual family; it was opened in Power BI Desktop 2.161.732.0 and
  compared visual by visual ([docs/render.md](docs/render.md)).

### Changed

- **Drawing closer to Power BI Desktop** (G146), from the render test report and the Fluent 2
  comparisons: theme colour classes before a look's own colours (dark themes), smooth and step
  lines, the Fluent 2 line width, table, matrix and list slicer geometry, a single-select slicer
  selects its first item, a subtitle only under a shown title, the waterfall's legend band and
  breakdown, automatic inside data labels and the other differences the capture listed.
- **DAX text in Desktop's order** (G53): text sorts, compares and exports in Power BI Desktop's
  order, and table constructors and computed columns keep one spelling per text value, as
  Desktop's engine does.
- Data source settings use one list of privacy kinds for every connector.

### Fixed

- **macOS: the app no longer aborts while a file dialog is open** (public issue #29). Every
  native dialog of the desktop app (Open, Save As, exports, Get data, New project, Insert ›
  Image, Import a visual) is now asynchronous: it no longer runs a modal loop inside the
  window's event handler, where on macOS it sent the trackpad's events back into winit, which
  aborted. The window keeps drawing while a dialog is up, and one dialog opens at a time.
  Not yet confirmed on an Apple silicon Mac: GitHub's Intel runner did not reproduce the abort
  with 0.8.0 either, and its Apple silicon runner was not available.
- The token files of the desktop's control channel, `bicraft-cli serve` and `bicraft-cli view` are
  written under a temporary name and then renamed into place, so a client that reads one as soon
  as it appears never finds it empty (`bicraft-cli ui` could fail just after the app started).
- The MCP schema's `allow_connectors` list is the engine's own list (it lacked five connectors).
- Dependencies: rusqlite 0.44, windows-registry 0.101, serde, jiff, memchr, ctrlc and roxmltree
  0.21.3 (Dependabot's updates of 2026-12-14 and 2026-12-15).

## [0.8.0] - 2026-12-15

Eighth public release: nine more connectors (Google BigQuery, Starburst, Azure Data Explorer,
Dataverse, Azure Blob Storage, Azure Data Lake Storage Gen2, Hadoop File System, Common Data
Service (legacy) and Business Central), SQLite database files in Get data, `#shared`,
`#sections` and `Expression.Evaluate` in Power Query, M names and scopes checked against Power BI
Desktop, a tree Navigator and an Options dialog. Archives for Windows x64 (installed and
portable), Linux x64 and macOS (Apple silicon and Intel, unsigned and not notarized), with
`SHA256SUMS` and a CycloneDX bill of materials.

### Added

- **More connectors** (G21): Google BigQuery (`GoogleBigQuery.Database`, REST API v2), Starburst
  (`StarburstPresto.Contents`, Trino's HTTP client protocol), Azure Data Explorer
  (`AzureDataExplorer.Contents` and `Kusto.*`, its REST API), Dataverse
  (`CommonDataService.Database`, its TDS endpoint, Microsoft Entra ID sign-in only, read-only
  queries), Azure Blob Storage and Azure Data Lake Storage Gen2 (`AzureStorage.Blobs`,
  `AzureStorage.DataLake` and their `*Contents` functions, with account key, Microsoft Entra ID,
  shared access signature or anonymous access) and Hadoop File System (`Hdfs.Files`,
  `Hdfs.Contents`, WebHDFS), Common Data Service (legacy) (`Cds.Entities`, its OData Web API,
  Microsoft Entra ID sign-in only) and Dynamics 365 Business Central
  (`Dynamics365BusinessCentral.ApiContentsWithOptions`, its OData API). Each has its Get data
  entry, Navigator, credentials, privacy levels and Data source settings. All are tested against
  fake servers of BIcraft's own only. 40 of about 211 connectors in Desktop's Get data run (31 in
  0.7.0).
- **SQLite database files in Get data** (#22): Get data › SQLite database lists a file's tables and
  views and writes the ODBC query Power BI Desktop runs with a SQLite ODBC driver
  (`Odbc.DataSource` with `driver={SQLite3 ODBC Driver}`); BIcraft reads the file itself, without
  a driver, for preview, load and refresh. The SQLite reader now reads `WITHOUT ROWID` tables and
  the committed frames of a `-wal` file.
- **`#shared`, `#sections` and `Expression.Evaluate`** (G108) run in the M evaluator: queries are
  evaluated only when read, once, through the privacy firewall; a query that reads itself is a
  cyclic reference.
- **File › Options and settings › Options** (G106) is a dialog arranged as Desktop's, with a page
  list, pending changes until OK, and a search box over every setting.
- **Relationships at load** (G106): Load in Get data and Close & Apply detect relationships for
  the tables they add, with the matching rules Power BI Desktop 2.160 follows; a refresh adds
  none.

### Changed

- **The Navigator** (G58) shows a hierarchical source as a tree, one folder per database or
  catalog; its search opens the folders that hold a match. A table loads under its own name
  (`sales`, not `default.sales`), as Desktop names it.
- **Spark, Impala and SQL Server Navigators** write the queries Power BI Desktop 2.160 wrote
  against the same servers (Spark's `ApacheSpark.Tables` options and hierarchical navigation,
  Impala's schema steps, SQL Server's table names without `dbo.`).
- **M identifier scope** follows the M specification (G108): a plain name in its own definition
  reads the enclosing scope and `@name` refers to the definition itself, as in recursion; a model
  query that does not parse is an error only where it is read. Compared with Power BI Desktop
  2.160 on 83 probe queries: an unbound name is a catchable `Expression.Error` raised where it is
  read, `Expression.Evaluate` checks every name before running and places its syntax errors, a
  query the evaluated query does not name reads as null through `#shared` and `#sections`, and a
  cycle between a query's steps fails it with an error `try` does not catch.
- **New reports** take the Fluent 2 look of Desktop's current base theme when its file is not
  given (G146), and a chart's automatic title splits into a title and a "by …" subtitle.
- **A visual stopped by the preview's time cap** says so instead of showing rows without its
  filters, and data loading no longer counts against that cap.

### Fixed

- **Saving a new PBIX with `empty_tables`** writes every table whose source BIcraft cannot run
  empty with its query kept, whatever steps come before the source.
- **The selected visual's header** no longer covers its right-click menu.

## [0.7.0] - 2026-12-14

Seventh public release: fourteen more database connectors, Access databases, PDF tables, R data
files and Python and R scripts in Power Query; TLS, client certificates and model roles on the
server; more DirectQuery visuals computed by the source; visual calculations, Data load options
and new reports checked against Power BI Desktop on synthetic files. Archives for Windows x64
(installed and portable), Linux x64 and macOS (Apple silicon and Intel, unsigned and not
notarized), with `SHA256SUMS` and a CycloneDX bill of materials. Figures are BIcraft's own, on
its own test machines, indicative.

### Added

- **Database connectors** (G21): Azure SQL Database, Azure Synapse Analytics SQL and Azure SQL
  Managed Instance through the SQL Server connector; Azure Database for PostgreSQL and for
  MySQL, and Amazon Redshift, through the PostgreSQL and MySQL connectors; SAP HANA; IBM Informix over the Db2 client; Spark, Impala and Hive LLAP (with Azure
  HDInsight Interactive Query) over a HiveServer2 client; MariaDB; Vertica; ClickHouse over its
  HTTP interface; Exasol over its WebSocket API. Each comes with Get data's entry, the Navigator,
  credentials, privacy levels, query folding and DirectQuery's grouped query. All are tested
  against fake servers of BIcraft's own only. 31 of about 211 connectors in Desktop's Get data
  run (17 in 0.6.0).
- **Access databases** (G108): `Access.Database` reads `.mdb` (Jet 4) and `.accdb` (ACE) files in
  pure Rust, from Get data and `.pbids` files, with tables read only when used. Simple saved
  select queries run and agree with the Access engine's own answers on the test files; other
  queries are refused with their SQL.
- **PDF tables** (G108): `Pdf.Tables` gives each page of a PDF file and the tables BIcraft finds
  in it (ruled grids and aligned text, by BIcraft's own rules, not compared with Desktop).
- **R data files** (G108): `RData.FromBinary` reads R workspaces (`.RData`) and `.rds` files, the
  data frames as typed tables.
- **Python and R scripts** (G108): `Python.Execute` and `R.Execute` run a script in the user's own
  Python (pandas) or R, only when the caller allows `python` or `r`, never on a server
  ([docs/formats/scripts.md](docs/formats/scripts.md)). R was not run in BIcraft's tests.
- **TLS on the server**: `bicraft-cli serve --tls-cert --tls-key` serves TLS 1.2 and 1.3 and
  reloads the files when they change; client certificates with `--tls-client-ca`,
  `--tls-require-client-cert`, revocation lists (`--tls-client-crl`) and OCSP
  (`--tls-client-ocsp`); certificate-bound access tokens (RFC 8705) behind a TLS-terminating
  proxy; the Helm chart's `tls.secretName` and `tls.clientCa` ([docs/server-mode.md](docs/server-mode.md)).
- **Model roles for readers** (G65): a reader grant may name model roles; the reader's model,
  viewer and DAX `INFO` functions leave out what the roles hide, a banner says the roles apply,
  and metrics count the secured states per workspace.
- **A read-only server** (`--read-only`): every caller is a reader.
- **Exports from the browser app on a server** (G53): Export data, PDF, PNG, print, model
  documentation, conversion and redaction without asking for a file name.
- **DAX user-defined functions** take `ColumnRef`, `MeasureRef`, `TableRef` and `CalendarRef`
  parameters (G97).

### Changed

- **DirectQuery** (G141): text conditions in `FILTER`, `IF` and `SWITCH` (constants, `IN` lists,
  two text columns, `RELATED` text columns through up to five relationships, case- and
  accent-insensitive columns), lists of more than 1,000 values, and iterators mixing a Currency
  with a number are computed by the source in the visual's grouped query.
- **Visual calculations** (G71): window functions walk the axis in linear time, up to a million
  rows; resets over several axes, `COLLAPSE`/`EXPAND` over several axes and hidden matrix grouping
  fields, a visual sorted by a grouping field and `ORDERBY` of a field with a sort-by column now
  follow the engine and what Power BI Desktop 2.160 shows (3,888 cells recorded on the engine
  and the cells read from Desktop's page agree); calculations see the rows past the visual's row
  limit.
- **Data load options** (G106): a project's or a PBIX's refresh applies the relationship options
  (import from SQL Server, PostgreSQL and MySQL foreign keys, update on refresh; autodetect on
  projects only) and loads its tables in parallel up to `maxParallelismPerRefresh`, within one
  memory budget; options changed and not yet saved apply at the next refresh, as in Desktop; a PBIX keeps the options in its `Settings`
  part and a PBIP in `editorSettings.json`, as Desktop writes them; auto date/time adds Desktop's
  template table.
- **New reports** name Desktop's current base theme, `Fluent2-CY26SU11` (G146).
- **Exported visual data** is written as Desktop writes its CSV: byte order mark, CRLF, `true` and
  `false`, dates as `yyyy-mm-dd hh:mm:ss` (G53).
- **Charts**: a chart with hidden axes keeps Desktop's plot margins and scroll bar; sparklines
  sample their points as Desktop does (G146).
- **Get data**'s source list scrolls, so every source stays reachable in a small window.

### Fixed

- **A database server that never stops answering** can no longer hold a client: every TCP client
  reads and writes under the command timeout and caps what it reads.
- **SAP HANA** sign-in checks the server's proof before any statement.
- **A project settings file** BIcraft created held only the option changed, so Desktop turned type
  detection and parallel loading off; a new file now starts from Desktop's defaults.
- **Parallel loading** set to one could not be saved into a PBIX.

## [0.6.0] - 2026-12-12

Sixth public release: viewer, editor and owner access on the server with browser sign-in, a
security review and load tests; an IBM Db2 connector; native database queries and more of the
Power Query library; visual calculations checked against the engine on charts and matrices;
auto date/time applied. Archives for Windows x64 (installed and portable), Linux x64 and macOS
(Apple silicon and Intel, unsigned and not notarized), with `SHA256SUMS` and, new, a CycloneDX
bill of materials. Figures are BIcraft's own, on its own test machines, indicative.

### Added

- **Server access levels and sign-in**: `bicraft-cli serve` grants each workspace reader, editor
  or owner access; the viewer has a browser sign-in with logout, and an owner can end every
  login of the workspace. Viewer logins can be kept across restarts (`--viewer-logins-dir`), the
  tokens file is reloaded while the server runs, opaque tokens can be checked by token
  introspection (RFC 7662), and rate limits answer 429 with `Retry-After`
  ([docs/auth.md](docs/auth.md), [docs/server-mode.md](docs/server-mode.md)).
- **Server caps and load tests**: a mandatory memory limit, caps on DAX query time and batch
  size, `--max-connections` and `--max-connections-per-address` (Helm values too), and
  `cargo xtask load`, which runs N clients against a server and reports throughput, latency
  percentiles, refusals by cap and peak memory ([docs/web-deployment.md](docs/web-deployment.md#load-tests)).
- **IBM Db2 connector**: `DB2.Database(server, database, options)` over DRDA with TLS and a user
  id and password, query folding to Db2's SQL and the table listing for Linux/UNIX/Windows, z/OS
  and i; tested against a fake Db2 server of BIcraft's own only (G21, [docs/formats/db2.md](docs/formats/db2.md)).
- **Native queries**: `Value.NativeQuery` runs native SQL on SQL Server, PostgreSQL, MySQL,
  Snowflake and Databricks, with parameters bound (SQL Server as declared variables, PostgreSQL
  and MySQL through prepared statements, Snowflake and Databricks as bound parameters) and
  `EnableFolding` on SQL Server, PostgreSQL and MySQL (G108).
- **More of the Power Query library**: `Arrow.Document`, `Arrow.FromBinary` and `Arrow.ToBinary`
  (Arrow IPC files and streams), `Parquet.Metadata`, `Tables.GetRelationships` with the foreign
  keys of SQL Server, PostgreSQL and MySQL tables, and clear refusals for `Excel.CurrentWorkbook`,
  `Table.FilterWithDataTable` and `SqlExpression.*`; 347 library functions are still missing by
  name (G108).
- **Get data**: Snowflake, Databricks and XML entries, the token of a cloud source kept for the
  session by host (G58).
- **Edit parameters** (Home › Transform data's menu, `parameter.list`, `parameter.set`); the
  Data pane's menus delete from the model, add a column and mark a date table; a page can be set
  as the report's landing page (`page.set_landing`); File › Info copies diagnostics without paths
  or names (`about.diagnostics`) (G127, G129, G132).
- **A contextual Format tab** before Visual when a visual is selected, with its Interactions and
  Arrange groups.
- **Bill of materials**: `cargo xtask sbom` writes a CycloneDX 1.5 SBOM of `bicraft` and
  `bicraft-cli`; each release attaches it ([docs/ci.md](docs/ci.md)).
- **Fuzzing of the server**: `http_request` and `zip_extract` cargo-fuzz targets with smoke tests
  ([docs/fuzzing.md](docs/fuzzing.md)).

### Changed

- **Auto date/time is applied**, not only written: `model.set {auto_date_time}` adds a hidden
  date table for each qualifying date column and follows edits, as the option does in Desktop
  (G106).
- **Visual calculations agree with the engine** on tables, matrices (subtotal and total rows
  included), column and line charts, legends and small multiples: 1,348 recorded cells; a reset
  combined with `ORDERBY` or `PARTITIONBY` is refused with a reason, as documented (G71).
- **DirectQuery iterators** with `||`, `NOT`, `IF` and `SWITCH` bodies, `DIVIDE`, division by a
  column and Currency arithmetic are computed by PostgreSQL, MySQL, Snowflake, SQL Server and
  Databricks in the visual's grouped query (G141).
- **Faster server**: the viewer answers an unchanged view from its kept snapshot (at 8 clients,
  1,553 requests/s against 534, measured on a 4-core test machine), and connections no longer
  wait for a 15 ms accept poll.
- **Faster ranking and filters**: a `TOPN` over `SUMMARIZECOLUMNS` ranked by a sum, an average or
  a row count builds only its candidates' values (G31); every filter on one column becomes one
  grouping key, so a filtered visual no longer scans an aggregation once per group (G160).
- **French templates** write a `fr-FR` model; template axes and labels follow Desktop more
  closely (G146, G156).
- **macOS shortcut labels** read ⌘, ⌥, ⇧ and ⌃ in tooltips, the command palette and the shortcut
  list (G133).

### Fixed

- **Server hardening** (security review of 2026-12-11): header values with control characters are
  refused; per-address caps count an IPv6 client by its /64; a browser login made with an API
  token ends with that token; a ZIP upload's directory and declared entry count are checked
  before the archive is opened, so a crafted upload can no longer use far more memory than its
  size; viewer reads no longer take the tool-call queue's places.
- **Joins without a column list**: a folded SQL Server, Snowflake or Databricks query with joins
  and no column list selects each joined column once (G10).
- **Data view**: clicking a column header of an empty table selects nothing instead of failing.

## [0.5.0] - 2026-12-09

Fifth public release: faster loads from Parquet files and databases, DirectQuery visuals
computed by the source, exports of large visuals, and a portable mode. Archives for Windows x64
(installed and portable), Linux x64 and macOS (Apple silicon and Intel, unsigned and not
notarized) with `SHA256SUMS`. Figures are BIcraft's own, on one laptop, indicative.

### Added

- **Portable mode**: an empty `portable` file next to `bicraft` and `bicraft-cli` keeps their
  settings, recovery journals and cache in a `data` folder beside them instead of the user's
  profile (sign-ins excepted); on a read-only medium they fall back to the user's folders and
  say so. The start screen says when the app runs portable, `bicraft-cli folders` prints the
  folders in use, and the Windows release adds a `-portable.zip` archive with the marker.
- **DirectQuery iterators computed by the source**: a `SUMX`, `AVERAGEX`, `MINX`, `MAXX` or
  `COUNTX` over products, sums, differences, constants and `RELATED` columns of a dimension
  joined many-to-one (`SUMX(Sales, Sales[Qty] * RELATED(Product[Price]))`), and over
  `FILTER(fact, …)` of comparisons, `IN` lists and `&&`, goes into the visual's `GROUP BY` on
  PostgreSQL, MySQL, Snowflake, SQL Server and Databricks, with DAX's blanks kept and each source
  only where its SQL gives DAX's values (whole numbers widened so a product past 2^31 does not
  overflow); divisions, `IF` bodies, text conditions and relationships a join cannot follow still
  read the rows (G141).
- **Connections kept for a session**: PostgreSQL, MySQL and SQL Server DirectQuery evaluations
  reuse a session's idle connections (at most four per source and sign-in, 60 s each), so a
  visual signs in once instead of about ten times; a connection is checked within 5 s before
  reuse and replaced when the server stopped answering, and one is never shared across
  credentials, access tokens or an open transaction (G141).
- **Exports of large visuals**: Export data writes the first rows of a visual whose measures
  only the general evaluator computes (time intelligence, a `CALCULATE` filter on a grouping
  column, `IF` in an iterator, text results) past its 20,000 combinations, in the visual's order,
  when the grouping columns span several tables, when values tie and when it is sorted by a value
  the row-by-row evaluator computes; iterators, filtered measures, `COUNTROWS(FILTER())`,
  `IF`/`SWITCH`/`COALESCE` over aggregates and `RELATED` stream past that cap; XLSX parts are
  compressed on every core (1 M rows: 0.89 s, was 1.72 s). An export that cannot finish within
  120 s stops with the rows it made and says so (G142). An export sorted by a value beside time
  intelligence evaluates only the groups it writes (10 M rows: its 30,000 rows in 10.28 s, where
  it stopped at 120 s), and orders that interleave several tables' columns are written; the
  shapes still refused are listed in G159.

### Changed

- **Parquet loads**: a refresh takes Parquet row groups as packed columns, decoded in parallel:
  1 M rows load in 0.042–0.044 s and 10 M rows in 0.163–0.174 s (indicative) (G136).
- **Database refreshes**: PostgreSQL and MySQL answers decode straight into the table's columns:
  a 10 M-row refresh from PostgreSQL takes 10.99 s instead of 21.29 s, from MySQL 12.76 s instead
  of 24.31 s (indicative) (G139).
- **DirectQuery rows read back**: a visual answered from the rows codes each column as its rows
  stream: 10 M rows from PostgreSQL in 4.17 s instead of 5.59 s, peak memory 0.24 GB instead of
  0.87 GB (indicative) (G141).
- **Power Query editor at scale**: a step after a sort over a CSV file larger than the byte cap
  is previewed by reading the file in regions (a 348 MB, 10 M-row file in 44.9 s, where it was
  refused), and a database query's profile counts its columns as the rows arrive (G140).
- **Refresh errors**: a PBIP or PBIX refresh that fails on an M error says where it starts (the
  step, the error value's row, column and value, the step's M and a suggested fix) (G124).
- **Charts drawn as Power BI Desktop 2.160 draws them**: inside labels white unless a colour is
  set, analytics lines half transparent, thousands separators on axes past 2,000, category labels
  broken only where they do not fit, right-aligned legends showing every entry that fits,
  stacked segment labels sized from their font (G156).
- **Value styles** reach bar and column charts, funnels and treemaps past 500 categories, follow
  the report theme and renamed columns (G152).
- **Dependencies**: egui and eframe 0.38, rusqlite 0.43 and minor updates.
- **Q&A**: no new Q&A commands, since Microsoft is retiring Q&A; a model's linguistic schema is
  still kept and its synonyms stay editable (G131).

### Fixed

- serde_json 1.0.157 fixes three advisories on untrusted JSON, among them a stack overflow
  (RUSTSEC-2026-0649).
- Duration columns keep their M type through loads, previews and profiles, and filters on them
  write `#duration` values (G143).
- A PBIX save keeps the translations of the perspectives and roles it creates (G150).

## [0.4.0] - 2026-12-04

Fourth public release: report templates, value styles, the icon gallery and a closer match with
Power BI Desktop 2.160. Archives for Windows x64, Linux x64 and macOS (Apple silicon and Intel,
unsigned and not notarized) with `SHA256SUMS`.

### Added

- **Report templates** (File › New, `template.list`, `template.new`): 13 built-in reports in
  English and French (retail, finance P&L, SaaS metrics, sales pipeline, supply chain, marketing
  campaigns, people analytics, hospital operations with phone layouts, project portfolio, plant,
  energy, charity, customer support), each a model with synthetic data, measures, a theme and a
  finished report, created in one step as a new unsaved document, its dates moved forward to the
  last complete month (docs/templates.md, G153).
- **Model documentation** (`model.document`, File › Export › Document the model, the command
  palette): a data dictionary of the open model (tables with storage mode, row count and source;
  columns, measures, hierarchies, calculation groups, relationships, roles, perspectives,
  translations, shared queries) with where each object is used, from `model.usage`'s analysis;
  as Markdown (one file or a folder with a file per table), one self-contained HTML file with a
  contents list and search, or an XLSX workbook with a sheet per kind of object; hidden objects
  and the Power Query text can be left out, or connection values redacted as `file.redact` does;
  the same model gives the same bytes on every platform (G148).
- **Date table generator** (`model.add_date_table`, Model › Calculations › New date table, the
  command palette): a table of one row per day as a DAX calculated table (`CALENDAR` and
  `ADDCOLUMNS`) or an M query, with year, quarter, month, month and year, week (or ISO week and
  year), weekday, fiscal and holiday columns, month and day names in a chosen culture, sort-by
  columns, bounds typed or taken from the model's dates in whole years; it is marked as the date
  table, related many-to-one to the fact date columns named, and can turn the file's auto
  date/time off, in one undo step (G145).
- **Bulk model editing**: `model.replace_dax` finds and replaces text or a regular expression
  (with groups, case, whole word) in the DAX of measures, calculated columns and tables, and on
  request calculation items, KPI expressions, DAX functions, dynamic format strings and row
  filters, scoped by table, display folder or name, with a preview before and after; every new
  expression is validated by the DAX binder, an invalid result is refused unless forced, one undo
  step. `measure.from_template` creates one measure per base measure from a DAX template
  (`{measure}`, `{table}`, `{date}`) or a ready one (year to date, month to date, previous year,
  year-over-year change), with a name pattern, target table, display folder and format string,
  collisions refused or skipped, one undo step. Each has its dialog in the app (Modeling tab,
  command palette, the Model explorer's menu on selected measures); README and FEATURES gain
  "Edit a model in bulk" (G144).
- **Step changes**: `query.step_diff` and the Power Query editor's View › Step changes compare the step shown with the step before it: rows removed and added (counts and the first rows, matched by whole value over the rows read), columns added, removed, renamed or retyped, and values changed in place when the rows stay where they were (G121).
- **Profile histograms**: the Power Query editor's column profile and `query.profile {column}` give a histogram by value range of a number, date or datetime column (nice bounds, at most 20 bins, nulls and errors apart); a click on a bar filters the step to that range with one Filter rows step (`filter_rows` takes a second condition, `and`) (G122).
- **Cache between refreshes**: `model.refresh` keeps the rows of an import table whose M, the
  queries and parameters it references and the local files or folders it read (size and
  modification time) did not change since the last refresh, lists it in `reused`, and leaves the
  project's snapshot or the PBIX unwritten when nothing changed; a query reading a connector or
  the clock always runs; `full: true` (CLI `--full`, the refresh form's `full` box) runs every
  query. A no-op refresh of a 1 M-row CSV project: 0.10 s instead of 1.3 to 1.5 s (indicative,
  one laptop) (G126).
- **Clearer M errors**: `query.preview` with `explain`, `query.check` and the Power Query editor give, around an unchanged M error, the step where it starts, the row, column and value of an error cell, the step's M and a suggested fix for a type change over text, a missing column (with the closest name), a missing file and a key not found; refresh failures do not have it yet (G124).
- **Query checks** (`query.check`, the command palette's Check query output): runs a Power
  Query query, or the query up to a step, and compares its output with an expected shape:
  columns and types, row-count bounds, chosen cell values, no error cells; it returns each
  difference, so an agent can test the M it wrote.
- **Refresh scope**: Include in report refresh per query (the Power Query editor's queries list,
  `query.set_refresh`, `query.apply {includes}`), written as the table's
  `excludeFromModelRefresh`; a refresh of the whole model skips such a table and a refresh that
  names it still refreshes it. Refresh schema only (`model.refresh_schema`, Home › Refresh
  schema: the queries' columns and types, no rows) and schema and data (`model.refresh {schema:
  true}`); `model.refresh` alone stays the data-only refresh (G130).

- **Value styles** (`column.set_value_styles`, `column.value_styles`, the Properties pane): a
  column keeps a colour, an icon or an image per value (exact values, lists, ranges, text that
  starts with or contains), so every visual shows the same value the same way; written as the
  data colours, conditional formatting and Image URL measures Power BI Desktop reads, checked in
  Desktop 2.160 in tables, matrices and charts (G152). `measure.add` and `measure.set` take a
  measure's data category, Image URL among them, with its list in the Properties pane.
- **Icon gallery** (`icon.search`, `icon.add`, Insert › Icons): the Lucide icons, searched in
  English and French and added as image visuals at a chosen colour, size and stroke; they draw
  the same in Desktop from PBIX and PBIP (G147).
- **Translation spreadsheets** (`translations.export`, `translations.import`, Model › Translations): a model's captions,
  descriptions and display folders in every culture, as a CSV or XLSX sheet to fill in and read back in
  one undo step (G150).
- **DAX query detail** (`dax.evaluate {detail: true}`, `bicraft-cli dax-query --detail`, the DAX
  query view): where the query spent its time in BIcraft's own engine, split between the
  column-store requests it made (each listed) and the rest of the evaluation (G149).
- **Format panes for BIcraft's chart visuals**: the chart pack (Waterfall+, Scatter+ and the
  others), the histogram, bullet, box plot and dumbbell show a Format pane card for every option,
  in English and French, with colours that may be bound to a measure (fx), a tooltips well and
  label backgrounds; options are offered only where they make sense for the visual (G146, G151).
- **Images in tables and matrices**: Image URL columns and measures (an https URL, a PNG or an
  SVG as data) are drawn in their cells, totals included, and an Icons › Field value rule draws
  its icon before the cell's text, as Desktop does (G152).
- **Template gallery** in the README and [docs/templates.md](docs/templates.md) (every English
  page), and `cargo xtask templates gallery` to draw it again.

### Changed

- **Drawn as Power BI Desktop 2.160 draws them**, each rule observed in Desktop on synthetic
  reports and recorded under `docs/formats/` (G146, G154, G155, G156): the Gantt (progress shading,
  status row colours, month header, column widths, category rows with their values); data labels
  of stacked, 100 % stacked and thin clustered bars; BIcraft visuals shorter than 17 px; the
  scatter's colour, gridlines and axes; line value axes no longer widened to zero; ticks of a
  measure formatted with a plus sign; a combo's hidden secondary axis with its own range;
  lowercase `m` as minutes in a visual's own format; analytics lines behind or over the data;
  constant lines and axis bounds bound to a measure; the page navigator's button corners and
  top-right legends.
- `table.add` evaluates a calculated table at once and declares its columns, as a save does.
- **Large files in Get data and the Power Query editor**: the Navigator, the editor's preview
  and the column profile read a CSV file only as far as the rows they show, so a file over
  256 MB previews; the full profile of a CSV or Parquet query counts its rows as they stream,
  never holding them; `Parquet.Document` reads a file column chunk by column chunk, capped by
  the rows it keeps rather than the file's size, and a Parquet refresh streams row group by row
  group without an M row per record (G135, G136).
- **Export data at any table size**: a visual of columns only (no measure or aggregation) is
  exported by keeping its first 30,000 or 150,000 rows in the visual's order while the rows stream
  by, instead of grouping every row first: from a 1 M-row table 2.04 s to 0.28 s (CSV), and a
  10 M-row table, refused before, exports in 0.92 s (measured, 3 runs). Past 2,000,000 distinct
  rows `total_rows` is null and the warning says "more than" (G142).
- **Export data with measures at any table size**: a visual with sums, counts or averages of
  one table's columns (and arithmetic on them), past 20,000 combinations, is exported from its
  first groups only when it is sorted by its columns, at any table size, and keeps only each
  group's key and accumulators when it is sorted by a measure (up to 8,000,000 groups, 2,000,000
  before); the rows written are the same. A table of `Date`, `ClientKey` and a sum: 1 M rows
  3.98 s to 0.20 s, 10 M rows (refused before) 1.08 s (indicative, 3 runs; G142).
- **Excel Navigator**: listing a workbook looks at the first two rows of each sheet, and the type
  detection reads an item's first rows only (the rest of the sheet is scanned for its used range,
  no value made): one 1 M-row sheet 15.2 s to 2.86 s, peak 0.63 to 0.30 GB (measured, 3 runs;
  G138).
- **Power Query editor preview after a sort**: the first rows of a sorted query keep the best
  rows while the rows go by instead of ordering every row, and a column added before the sort
  (one the sort does not name) is computed for the rows shown only; from a database (PostgreSQL,
  MySQL, SQL Server) the filter, the sort and the row limit now reach the server as one query
  even after an added column, instead of every row coming back to be sorted (G140, in part).
- **Database refresh streams its rows**: a query folded into PostgreSQL or MySQL hands its rows
  to the load in chunks of 65,536 as they arrive, plain values going straight into the coded
  columns without an M row, and PostgreSQL decodes rows in place: a 10 M-row refresh peaks at
  1.28 GB instead of 3.7 GB and takes about 21 s instead of 31–36 s (measured on a busy machine,
  3 runs, indicative; G139).
- **DirectQuery visuals read only the columns they need**: a visual answered from the source's
  rows sends a `SELECT` of the columns its fields, filters and measures can reach, and runs again
  over every column if it reaches one more; a 10 M-row PostgreSQL visual went from 29.1 s and
  2.78 GB to 8.25 s and 0.80 GB (measured on a busy machine, 3 runs, indicative; G141).
- **DirectQuery iterators sent to the source**: a `SUMX`, `AVERAGEX`, `MINX`, `MAXX` or
  `COUNTX` over one column or a product of columns of a PostgreSQL or MySQL table
  (`SUMX(Sales, Sales[Qty] * Sales[Price])`) goes into the visual's `GROUP BY` instead of reading
  every row back, where SQL gives the values DAX does (whole numbers with doubles or with one
  Currency column); at 10 M rows the statement takes 1.5 s on the server against 2.2 s just to
  send the 8.0 M rows (measured in `psql`, 3 runs, indicative; G141).
- **Excel and JSON refresh**: the Navigator's query of a workbook sheet or table and of a JSON
  list of records loads without building a value per cell, with the same results as before
  (types, blanks, errors, Excel date serials): a 1 M-row refresh from Excel 6.99 s to 2.05 s,
  from JSON 5.13 s to 0.98 s with its peak from 1.04 to 0.38 GB (measured, 3 runs; G137).
- **Excel workbooks read as streams**: a workbook file's sheets stay in the file and are inflated
  only as far as they are read, a sheet read to its end is walked on several threads, and a
  refresh's rows reach the model 65,536 at a time; the Navigator keeps a sheet's used range for its
  second look. A 1 M-row refresh from Excel 2.05 s to 1.32 s (peak 0.41 to 0.25 GB), the
  Navigator on that workbook 2.86 s to 0.57 s (measured on a busy machine, indicative; G137,
  G138).

### Fixed

- Two fields with the same name from different tables in one visual (`Region[Region]` and
  `Sales[Region]`) made the visual fail in Desktop; the second is now named as Desktop names it
  (`Region1`) (G152).
- Segoe UI fonts are written with their fallback list, a one-series chart's data colour has no
  selector metadata, Gantt start and end bind as Min and Max, and DAX validation refuses
  `REMOVEFILTERS` over columns of several tables, as Desktop expects (G154).
- A value-style icon without a colour of its own no longer takes its cell's background colour.
- The model documentation of a file whose model has no name takes the file's name.
- The File view's side menu widens to its longest label: "Options and settings" (French "Options et paramètres") was cut off.
- DAX: `SUMX`, `MINX` and `MAXX` over a table expression (`SELECTCOLUMNS`, `ADDCOLUMNS`,
  `SUMMARIZE`, a table constructor, `DATATABLE`, a variable…) take the type of the column they
  read, so the sum of an integer column is an integer, not a double (G30).
- DAX: a filter table whose columns have no lineage (`{"East"}`, `ROW`, `GENERATESERIES`) filters
  nothing in `CALCULATE`, `CALCULATETABLE` and `SUMMARIZECOLUMNS` instead of being refused;
  `NONVISUAL` accepts such a table and refuses a bare `EXCEPT` or `INTERSECT` (G30).
- DAX: the rows of each `ROLLUP` level of `SUMMARIZE` come in the table's column order, so
  `ROLLUPGROUP(Sales[Product], Sales[Region])` lists them as the engine does (G30).

## [0.3.0] - 2026-12-02

Third public release, the first with macOS. Archives for Windows x64, Linux x64 and macOS
(Apple silicon and Intel, unsigned and not notarized) with `SHA256SUMS`.

### Added

- **Parquet files**: `Parquet.Document` reads flat Parquet files (every common encoding; Snappy,
  GZIP, ZSTD and LZ4 pages) with BIcraft's own reader, typed by the file, and Get data has a
  Parquet button; nested and repeated columns are refused (G21, G58).
- **macOS archives** for Apple silicon and Intel, built and smoke-tested on GitHub's macOS
  runners (nobody has run them on a Mac by hand yet); the app keeps its settings and caches in
  the macOS per-user folders and its shortcuts use Cmd (G133).
- **PostgreSQL and MySQL connectors** in Rust (PostgreSQL protocol 3.0 with SCRAM-SHA-256; MySQL
  protocol with both sign-in methods; TLS for both): navigation, query folding, refresh, native
  queries, DirectQuery and their Get data buttons; run only when allowed (G21, G58).
- **Threat model** ([docs/threat-model.md](docs/threat-model.md)): what BIcraft protects, from
  whom, how, and what it leaves out.
- **Power Query editor**: Expand reads the nested columns from the data; query groups keep their
  order in the file (`PBI_QueryGroupOrder`); drag and drop of queries; the Advanced editor asks
  before discarding; calculated tables recalculated on save after Close & Apply; French step
  names, groups and Enable load applied at Close & Apply (G67, G46).
- **24 more M library functions**: expression trees, well-known-text geography and geometry,
  number and content-type inference, function and diagnostics helpers (G108).
- **View rail**: one icon button per view (Report, Data, Model, DAX query, TMDL, Validation) at
  the left of the window, in the desktop app and the browser.
- **Exports from the server viewer**: editors and readers export a visual's data and the report
  to PDF under the role policy, each from its own view's state (G53).
- **BIcraft's visuals**: the Spec visual draws small multiples, a right axis and 100 % stacks,
  and stacks and sorts bars; Gauge / KPI+ draws a grid of gauges per small-multiples value;
  Line / Area+ stacks to 100 % and takes thresholds and a colour per series; Waterfall+ breaks
  each measure down by category; the histogram draws a density curve, the box plot notches and
  violins, the Venn five sets or more as a combination matrix; the Org Chart draws an avatar per
  image URL; Sankey colours every node; text format cards, legend position and axis ranges on
  the visuals that lacked them (G105, G109, G110, G113, G116, G117, G118, G119).
- **Key influencers**: measures in Explain by, drill into an influencer, rows that are focusable
  buttons announced to screen readers (G33, G62).
- **Gantt chart**: the today line and the Format pane's choices (G99).
- **DAX user-defined functions**: renaming a function updates the report's measures,
  `model.validate` lists functions, and Update model saves `DEFINE FUNCTION`; the TMDL view
  checks, previews, colours and keeps its script tabs (G97, G98).
- Formatting a paused visual shows at once; Apply all slicers on the Optimize tab (G60).
- The HTML viewer draws a what-if slicer as a keyboard slider (G64).
- **Desktop 2.160 UI inventory**: 183 groups and 1615 controls read as a black box, each with the
  service it needs and where BIcraft places it; every partial or missing group tracked by a gap
  (M11.28, G127–G132).

### Changed

- **Privacy levels are kept per user, not in the file**: the session holds the levels you set
  (the desktop app remembers them in its settings); a source without a level blocks combining
  until you set one, and a file's option to ignore privacy levels applies only once you confirm
  it (G46, G69).
- BIcraft's visuals write every number in the report's locale (grouping, decimals, percents) in
  tooltips, axes and labels, in both drawers (G110, G116, G117, G118).
- The Model ribbon tab is now Modeling and no longer switches the view; the view rail does.
- The ribbon follows Desktop's places: the Data tab is gone (Power Query commands in the query
  editor's ribbon and a Tools tab, partitions on a table's menu), a Design tab is added, and 21
  commands that are agent primitives or done by an interaction are in the command palette only
  (G127).
- Power Query gaps reclassified under "Interoperability first": Desktop's look and workflow are no
  longer goals where files and results stay the same.
- Report-derived aggregations answer MEDIAN, STDEV, VAR and real-number sums from per-group value
  counts, bit-identical to the scan, and distinct counts over columns with blanks (G32).
- The row-by-row fallback's group cap follows the memory limit (G70).

### Fixed

- Snowflake: timestamps before 1677 or after 2262 load instead of failing the query (G134,
  fuzz finding F6).
- DAX: one-to-one relationships' blank rows paired as Microsoft's engine pairs them; SUMMARIZE
  with ROLLUP, ROLLUPGROUP inside ROLLUP, NONVISUAL and subtotal measures; ISSUBTOTAL, FORMAT
  literals and ROLLUPADDISSUBTOTAL filters; the evaluator's leftover corpus agrees on 957 of 957
  cases (G30, G65).
- Row-level security with several roles keeps a dimension's blank row only for a blank fact key;
  the RLS corpus agrees on 510 of 510 cases (G65).
- Selections over tables no single table reaches filter each table by its part; matrix row
  headers and card rows select; See records applies conditions over unreachable tables (G29,
  G49).

## [0.2.0] - 2026-12-02

Second public release. Archives for Windows x64 and Linux x64 with `SHA256SUMS`.

### Added

- **Large tables**: tables up to the PBIX format's 1,999,999,997 rows. A 20 M-row table built by
  BIcraft opens in Power BI Desktop with the same answers; BIcraft builds its own 100 M-row bench
  file (measured once).
- **Snowflake connector** (SQL API v2 with a programmatic access token): navigation, folding,
  refresh and preview.
- **Sign-in** for SQL Server, Web, OData and SharePoint with Microsoft Entra ID (browser with
  PKCE, or device code; tokens kept in the OS credential store); SQL Server Windows
  authentication (NTLM).
- **Privacy levels** stored per source and the privacy firewall applied to every M evaluation,
  with a per-file option to ignore them.
- **DirectQuery** tables read live from the sources a session allows, with filters and simple
  aggregates sent to the source.
- **148 more M library functions** (among them `Xml.Tables`, `Cube.*`, `Table.View`, fuzzy joins,
  `Type.*`, `BinaryFormat.*`) and every join kind.
- Web pages read as tables, OData v2 and v3 feeds, SharePoint lookups as display text; `.pbids`
  files open the Navigator; VPAX statistics read.
- Power Query editor: query groups, Enable load, the Statistics and Parse menus; previews
  evaluate only the rows they show.
- A table's Key column and Row label in the Model view, kept through TMDL, TMSL and PBIX; the
  TMDL view's Format; more Options pages; currency and date lists in the Data format card.
- Viewer: drill header icons, the data point's right-click menu, report-page tooltips,
  cross-report drillthrough, point selection in matrices, scatter, waterfall and small
  multiples.
- Export: matrices tagged as tables in PDF, export data with the applied filters, Export to PDF
  and Export data from `bicraft-cli view`; veraPDF finds no failed rule on synthetic exports.
- High contrast in PDF export and the HTML viewer; the desktop app follows the system setting
  while running.
- BIcraft's visuals: Gauge / KPI+ 1.0.5.0 (threshold ticks, needle, trend axis), Venn 1.3.6.0
  (four sets), Calendar Heatmap 1.3.5.0 (week ranges, fiscal years).
- `bicraft-cli` and its 40 library crates packaged for crates.io at 0.2.0 (not yet published).

### Changed

- Refreshing a 30 M-row CSV source uses about half the memory (peak 4.26 GB, was 7.55 GB;
  measured, one run).
- Report-derived aggregations answer distinct counts, are kept between sessions and are rebuilt
  after a refresh.
- `file.redact` also rewrites Power Query text and, with `data`, text values in DAX.
- An upload over a file with unsaved edits merges them instead of refusing; a never-saved model
  is recovered into a new tab; recovered sessions get their data sources back.
- Helm charts and image tags at 0.2.0.

### Fixed

- DAX queries checked against Microsoft's engine on BIcraft's synthetic models (508 of 510 agree
  in the latest set): SUMMARIZECOLUMNS, ROLLUPADDISSUBTOTAL and FORMAT.
- See records follows the clicked measure; Group data shows the group; the what-if box takes
  typed values.
- Checked in Power BI Desktop 2.160.1151.0 on synthetic files: drill, drillthrough, tooltip pages
  and View as; RLS and an Excel source in a refreshed PBIX; the Optimize ribbon, mobile layout,
  bookmarks of drilled charts, conditional format Percent rules, Show value as, groups and bins,
  the tile shapes and the latest versions of BIcraft's visuals. Most differences found were
  fixed; the rest are in [docs/gaps.md](docs/gaps.md).

### Known limits

- Connectors are tested only against fake and test servers (no real tenant, Azure SQL,
  SharePoint Online or domain; no Kerberos); Snowflake against one trial account; Databricks
  against no real workspace.
- DirectQuery and the privacy firewall are not compared with Desktop.
- A refresh over 16.7 M rows has not been opened in Desktop; sources other than CSV load whole in
  memory.
- Server OIDC and Kubernetes are a preview (a local test provider and a local kind cluster only).
- The Power BI service and Report Server are not tested; no macOS build; binaries not
  code-signed.

## [0.1.0] - 2026-11-28

First public release: milestones M0–M12
([docs/history/roadmap-done.md](docs/history/roadmap-done.md), [ROADMAP.md](ROADMAP.md)).
Archives for Windows x64 and Linux x64 (glibc 2.35 or newer) with `SHA256SUMS`.

### Added

- Read every Power BI file format: PBIX and PBIT (with the XPress9-compressed `DataModel`, its
  ABF backup, `metadata.sqlitedb` and VertiPaq data), PBIP projects with TMDL or TMSL models,
  PBIR reports and legacy layouts.
- Author semantic models and reports by command, with byte-stable TMDL and TMSL writers, renames
  that rewrite DAX, undo, redo and atomic batches; declarative report building (`report.apply`).
- Write full PBIX files: edits of an existing PBIX and new files from a model, a PBIT or a PBIP
  project, with a pure-Rust VertiPaq encoder and XPress9.
- DAX validation with a typed catalogue of 472 functions, calibrated against Microsoft's engine;
  a DAX evaluator for previews, calculated data and refresh.
- BIcraft's own Power Query engine: refresh from CSV, Excel, JSON, XML and folders, and, when
  allowed, from SQL Server, Databricks, Web, OData and SharePoint.
- Conversions between PBIX, PBIT, PBIP, TMSL and TMDL, all through one in-memory model.
- `bicraft`, the desktop app: Report, Data and Model views, the Format pane, Power Query and a
  DAX formula bar; every engine command has its button. The same UI runs in a browser through
  `bicraft-cli view`.
- `bicraft-cli`, the command-line tool and MCP server (`bicraft-cli mcp`), so AI agents can author
  and edit the files Power BI Desktop opens; `bicraft-cli serve` for a shared workspace.
- Fourteen BIcraft Power BI visuals, built in and shipped as `.pbiviz` files.
- Export to PDF and of a visual's data; render pages to PNG.

### Known limits

- The Linux desktop app was built and checked offscreen, not run in a full desktop session.
- Many details still to be compared with Power BI Desktop ([docs/gaps.md](docs/gaps.md)).
- The binaries are not code-signed.

[Unreleased]: https://github.com/digorpeptra/BIcraft/compare/v0.16.1...HEAD
[0.16.1]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.16.1
[0.16.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.16.0
[0.15.2]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.15.2
[0.15.1]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.15.1
[0.15.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.15.0
[0.14.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.14.0
[0.13.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.13.0
[0.12.1]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.12.1
[0.12.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.12.0
[0.11.1]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.11.1
[0.11.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.11.0
[0.10.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.10.0
[0.9.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.9.0
[0.8.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.8.0
[0.7.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.7.0
[0.6.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.6.0
[0.5.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.5.0
[0.4.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.4.0
[0.3.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.3.0
[0.2.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.2.0
[0.1.0]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.1.0
