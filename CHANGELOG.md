# Changelog

Notable changes to BIcraft, by release. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/) (BIcraft is pre-1.0: a minor version may change
behaviour). Day-by-day detail is in the progress log,
[docs/history/roadmap-log.md](docs/history/roadmap-log.md); open shortfalls are in
[docs/gaps.md](docs/gaps.md). Every figure here is BIcraft's own, measured on its own synthetic
files.

## [Unreleased]

### Fixed

- **A measure added up over rows that `CALCULATETABLE` chose** is under the filters of the visual again, as in Power BI and in BIcraft before 0.16.3: `SUMX(CALCULATETABLE(FILTER(ALL('Date'[Date]), 'Date'[Date] <= d), ALL(Product)), [Sales])` gave the sales of every product where the page shows one. It took a limit (`<=`, `TOPN`, `WINDOW`) inside `CALCULATETABLE`, and some 65,000 pairs of a row and a cell: 300 days beside 300 days (G1515).
- **`ISFILTERED` and `ISCROSSFILTERED` written in the condition of a `FILTER`** see the filters of the cell again, as in Power BI and in BIcraft before 0.16: in a visual by category, `COUNTROWS(FILTER(Sales, ISFILTERED(Product[Category])))` counted nothing, and with `NOT` every row. Written outside the condition (`IF(ISFILTERED(…), …)`), as it usually is, it was right (G1523).
- **The ideas report and our pictures give each thing the colour one expects**: the sun is yellow, water blue, wind green and gas red, tea green and coffee brown.
- **A slicer clicked again answers sooner** where the page counts distinct values or shows several sums side by side: the rows are read for the first choices, not for each. Three pages of six visuals over three million rows, 1.2 to 1.4 ms a click where they took 2 to 4.6 (G960). A distinct count by month or by category takes about half as long on two or four threads (G810).
- **Two slicers on columns of one table, and a measure that takes one of them away**: with the year 2024 and two colours chosen, `ALL` of the year counted a colour that was not sold in 2024 too; Power BI leaves it out, unless the model's value filters are *independent* (as in the models BIcraft makes, whose figures do not change). So in a visual filtered by pairs or by a measure, where a total of every year by year counts the countries kept with that year alone. In every visual, export and query, over tables imported or read live (G1501, G1489).
- **`ALLSELECTED` of the calendar in a query filtered by rows of sales** (`FILTER(Sales, …)`), by country, counts the days of that country's own sales (4 for France where it counted the 6 of every country), and a country and a year without such a sale have no row, as in Power BI (G1489), unless the model's value filters are *independent*, as in those BIcraft makes.
- **A long table sorted from the smallest value**, or from the largest average, ratio or amount made row by row, shows its first rows without making the others: on ten million sales by day, customer and product, 0.6 s from the least average or the least amount where it took 4 and 50, 1.9 s from the largest amount where it took 6 (G1176).
- **A long table of a measure that has a value everywhere** (`AVERAGE(…) + 1`), with two columns of one table on either side of another's, shows its first rows; it was refused (G1190).
- **See records over a live source** asks it for the first rows alone, and for how many there are: a thousand of a million sales in under 0.1 s, where the table took 1.5. A table of more rows than BIcraft reads from a source is no longer refused there. An export of a live visual in the order of a number or a day asks for the groups it writes, and no other: 30,000 rows of a million sales in under 2 s, where it took 13 (G1114).
- **A model with a calculation group** lists the rows of its long tables as quickly as one without, where no item of the group is on the visual (G1114).
- **Last year's value beside a condition on a column of the table**, or under a filter that reaches the calendar from a table of its own, no longer has every combination listed (G1176). The same for a measure that begins with `VAR` and then adds up a column.
- **A file whose parts lead back to one another**, as those saved by Power BI Desktop, answers its first questions sooner: what several columns lead back to is decompressed once. On ten million rows written so by BIcraft, 0.6 s for the first table of a page instead of 0.85, and a third less for five questions in turn (G852).
- **Saving an imported table after looking at it** no longer reads its file again (G835).
- **Some thirty figures of DAX that differed from Power BI's**, as Power BI Desktop answered them: a number of characters that is not whole in `LEFT`, `RIGHT` and `MID` is rounded, `MEDIANX` counts a blank as 0, `COALESCE`, `DIVIDE` and `LOOKUPVALUE` give results of one type, `ALLSELECTED` of several columns lists them all, `AMORDEGRC` and eight other calls are computed where they were refused, and a role shows the blank member that its sales lead to (G584, G442, G1056, G545, G571, G1053).
- **BIcraft shows its own visuals as Power BI Desktop will**: without an identity, a visual of ours has its legend at the bottom, no axis title, and the title and subtitle Power BI writes, which its base theme gives it there. What you chose, an identity, a setting or what a BIcraft Spec says, wins over that theme
  in both; for a report made before, `report.update_visuals` sees to it (G1490).
- **A page given a dark colour is that colour in Power BI Desktop**, where it was lighter; the same for its wallpaper and its filter pane (G1500).
- **The ready-made reports in Power BI Desktop**: no scroll bar in a text box, a filter pane one can read in Marathon, the names of the fields in French, and no more "(%) (%)" in the format pane. `report.render` notes a text box too low for its text (G1493).
- **The line that says a visual's total is a sum of its rows** stays readable under a small ring (G1493).
- **BIcraft's own visuals write every number in its column's format**: a share is `24%` and not `0.24` in BIcraft Spec, and a year used as a name is `2017` and not `2,017` in all nineteen; the days and the scale of the Calendar, the Org Chart, the Map and
  the numeric axis of Line / Area+ follow the format too. It comes with version 2.7.0.0 of these visuals, as the lines below: `report.update_visuals` brings a report's to it (G1406).
- **A figure stays inside its card in a wide font**, and so in a ranking and a gauge: it is written smaller, even where a size is set (G1449). The word under a ring's total and the labels of a card are written smaller before they are cut (G1370), and a name beside a ring is
  whole where there is room (G1449).
- **A visual's title comes back when the identity that had taken it goes**, also on a copy of the visual (G1265).
- **Nothing is left out without a word in our visuals**: the marks past what a visual draws in Power BI (G546), the points of a heat map past the end set on an axis, in both scatter charts (G1403), an image the report does not hold (G1355), a legend's zone where no legend is drawn (G1273).
- **Small drawings of our visuals**: the letters of a title are as much closer when it is written smaller (G1273), a legend's scroll bar is under its names and no longer over them (G1265), and the empty days of a minimal calendar have the shade of an identity's ground in the app too (G1355).
- **BIcraft's List slicer and its cards of a category go on past 30,000 rows** as you scroll, in the app and in an export; the slicer's search is typed in its own box (G274).
- **Active Directory: a listing of more than 500 people, groups or computers** is read from a directory that gives one cookie for a whole search, as Samba's does; it was refused with "the same paged results cookie twice" (G21).
- **The number of points a theme sets for scatter charts is followed**; only the one set on the chart was (G1403).
- **`report.custom_visuals` no longer calls current a BIcraft visual that another build wrote under the same version** (G1409).
- **What a service leaves out is said**, when a table is loaded and in the previews: the rows of a Salesforce report past 2,000, a Delta Sharing table past the call's row limit (one million by default), the records of Azure Resource Graph past the first 1,000. An error that Delta Sharing or Azure Cost Management puts inside its answer is an error; the
  table came short or empty. Snowflake lists every database and schema, past 10,000 too (G1482).
- **A visual over SQL Server filtered on a moment** of a `datetime` column with a fraction of a second has its rows; it could be empty, and `<`, `>` and `<>` were wrong by a few rows (G1482).
- **A native query of Databricks that writes is not sent twice** when the connection is lost, and Snowflake does not run one twice (G1482).
- **Redshift in a database that ignores case** groups and joins `a` and `A` apart; **sums of whole numbers past 64 bits** are numbers on Azure Data Explorer, Db2, BigQuery and SAP HANA; a `real` of PostgreSQL is the same number through a pooler (G1482, G1307).
- **Under a role such as `Size >= 1`, a table read live** leaves out the rows that are no number (`NaN`), as the same rows imported do (G1096).
- **Visuals over a live database, under a role whose filter calculates with measures** (`ROUND([Total] / 3, 0) >= 2`, a sum of a measure over the years, a `CALCULATE`, a measure against a column of the row), ask for groups and not for every row: 20,000 rows of a million sales for half of the visuals, where each brought 1.4 million. **Queries written with `UNION` or `GENERATE`** do too; they were refused where the table was too large (G1096).
- **After a change of the model's language**, a text looked for is found even when a question was running at that moment (G1482).
- **The Total of a waterfall of more than 1,000 categories** is that of them all: it was that of the first thousand, with "First rows only" under the chart. The others are one step, *Other* (G1404).
- **A measure kept in the report is taken wherever one of the model is**: it is in the Data pane, and a visual can be filtered, sorted, ranked and coloured by it, in the app, by a command or by an agent ("no measure named" before). A title, a button, a text box or a goal line that such a measure gives shows its value (G1453).
- **A calculated table of millions of rows** takes about the memory of a loaded one, and less time than before: for 5 million rows of five columns, 1.0 s and 484 MB where it took 5.0 s and 1,420 MB (G438).
- **A calculated column of 30 million values** is saved with 3 GB of memory. Numbers needed more than 4 GB, and texts could end the program; what does not fit is refused, and says so (G506).
- **A redacted copy of a large `.pbix`** no longer holds its data decompressed whole: 30 million rows need 600 MB, where they needed 800 (G506).
- **A long table sorted from the largest sum of a small number**, as a quantity of 1 to 20, shows its first rows without making the others: 1.45 s on ten million sales where it took 2.7, and 2.45 s on twenty million, where it was refused. Last year's value beside several columns of the sales, one of them under a condition, is shown so too (G1176).
- **Six windows of BIcraft side by side in a browser** go on working: with one more than five on one server, every window waited for ever. They share the browser's connections, and a window without one of its own learns of a change within two seconds or so (G649).
- **A browser window that nobody touches** uses half the processor it did, and a page closed in the browser is let go of at once by `bicraft-cli view` too (G649).
- **A filter, or a theme that styles one type of visual, draws again only the visuals it changes**; it drew the whole page (G1361).
- **The Performance analyzer in a browser** gives the drawing time of each visual after a refresh that changed no figure; it said 0 ms (G1361).
- **What a service leaves out is said, in more places**: the rows that Google Analytics gathers under `(other)`, samples, or leaves out for having few users, and what a FHIR server warns of (G1521).
- **An export says everything that its file lacks**: one stopped by its time was said to be past the format's limit, and column groups left out, texts cut or filters not applied were not said in the window. *Export query results* tells the rows that a
  service left out and the cells in error (G1114).
- **Unsaved edits of a tab or a window that closes are offered to the other one that has the file open**, and by a server that starts while another stops, without opening the file again (G1519).
- **Two sources appended in one step**, one without a privacy level, could be refused where the levels allow them (G1074).

### Added

- **BIcraft Matrix sorts by a click on a header**, a value's or the rows', and colours the cells of one value or puts an icon in them **by rule**: along the values, or by one or two limits of yours (G274).
- **Four settings of our visuals** (G1407): the order of the groups of a Box plot by the value in their middle, a ranking without its gap to the first, two limits of yours marked on a Calendar's scale, and a Histogram of durations whose axis reads 3:30 and not 3.5.
- **Large texts of Db2, Oracle and SAP HANA** (`CLOB`, `NCLOB`, `DBCLOB`) are read whole; a table that had one was refused until the column was removed. Seen on a real Db2; Oracle and SAP HANA by our test servers only (G21).
- **Views of SQLite and DuckDB files with the functions people use most**: parts of dates and days between two dates (`EXTRACT`, `date_part`, `date_diff`), `left`, `right`, `split_part` and `median` of DuckDB, `julianday`, `printf` and `total` of SQLite, `LIKE … ESCAPE` and `WITH RECURSIVE` in both. Such a view was listed and did not load (G161).
- **A database file larger than the memory**: a table of a SQLite or DuckDB file is read from the disk without the rest of the file, its write-ahead log included; past 32 MB the whole file was held (G261).
- **Large files in a folder, and large files of fixed width**: both are read in pieces, as a large CSV file is; they were refused past 256 MB (G1074, G530).
- **An agent closes any window of the app**: `ui.close` takes `dialog`, for a window that has no word of its own such as *Import notes*, and `ui.inspect` says whether one is open. `bicraft-cli ui methods` names every key of `ui.set` (G1371, G1340).
- **An image behind the plot of a chart**: those a report has under the bars, lines or points of Power BI's charts are drawn, and *Format › Plot area › Image* sets one, or repeats it as a mosaic. They were left out (G1356).
- **Heat maps and clusters**: a map's heat map, an Azure map's, and its bubbles gathered under their number, are drawn as the Format pane sets them; they showed plain bubbles (G92).
- **A pattern over a page from its format window**: an image repeated as a mosaic, or a small motif, with its size, its spacing and its colours. It keeps its shape when the page is made larger; it was stretched (G1355).
- **Your own images beside the values, and rules by the figure**, in the window of the values' icons: a logo beside each customer, an arrow beside what is under 50. Icons read from a column follow it at each refresh (G1357).
- **A motif for one value alone**, in the Format pane (G1355).
- **"Text wrap" of a title**: a title wider than its visual goes on under its first line where the report asks; it was cut (G1220).
- **An image behind the plot** of a column, bar, line, area, combo, ribbon, waterfall or scatter chart of Power BI is drawn, and put there by the Format pane (Plot area) or `visual.format` with `plot_image` (G1356).

### Changed

- **SQL over a SQLite or DuckDB file with a join, a window function, `DISTINCT` or a sort of every row** takes about half the time and a small part of the memory: 500,000 rows joined with 5,000 and grouped take 39 MB where they took 609. `IN (SELECT …)` no longer compares every row with every value (G261).
- **Power Query: looking a table up by a function of its column** (`Table.SelectRows(Rates, each Text.Lower([Code]) = r[Code])`) no longer goes through the whole table for each row, ten times faster over 200 rows and a hundred over 10,000; `Record.TransformFields` in a step of many rows takes about half the time (G1044).
- **Queries of databases and services are read a piece at a time with the privacy firewall on** too, which is how the app refreshes: their tables were held whole, and the source was asked twice (G1074).
- **More steps of the query editor are done by the database** (PostgreSQL, MySQL, MariaDB, SQL Server): an index column after a sort by a key, totals of a right, full or anti merge, a right anti merge whose keys may be empty (G660).
- **An export of a live visual sorted by its largest values** asks the database for the first groups alone (G1114).
- **Groups, limits and joins written in SQL over a SQLite or DuckDB file** read the table as they go and look the joined rows up by their key, where every row was held and every pair of rows compared (G261).
- **Files of two drives, or with privacy levels that let them be used together**, are read in pieces with the privacy firewall on; they were held whole (G1074).
- **An error in one of several files says which file** however small the files are (G1074).
- **A dry run on a server no longer makes another editor's change refused**: what would be done was counted as done (G1409).
- **A calculated table follows the type of its source**: after a text column became a whole number, a column made from it stayed a text and its sum failed (G479).
- **`sources rebase` and `env apply` give their warnings once applied**, as their dry run does: a query that could not be read, a parameter that was not added (G50).
- **A query or script tab whose text starts with a byte order mark keeps it** in a project (G588).
- **A `.pbix` that holds its data can be given another database** with `sources rebase` or an environment profile, from test to production. Its tables keep their rows, and BIcraft says that they are older until you refresh; it was refused, and a project had to be made first (G50).
- **A `.pbix` whose data part is over 4 GiB**, some 125 million rows with texts, shows its figures, and its model can be edited, refreshed and saved (G830).
- **In the browser, what another program changes in the server's file comes in beside your unsaved changes** within seconds, as in the desktop app. You heard of it at the save, which was refused (G684).
- **A project that Git or a cloud folder is still writing is read once it is whole**, not file by file (G684).
- **A merge follows pages and visuals whose folder was renamed by hand**: they were taken as deleted and added (G486).
- **The refresh times and storage statistics of a project are read from a small part of its data file**, not from the whole of it (G838).
- **`bicraft-cli view` prepares less at each change of a report**: the pictures made for the older HTML page are made once somebody opens that page, no longer for the browser app, which draws for itself (G1340).
- **What 0.16.3 made slower is quick again**: a click on a slicer over ten million rows (0.02 s from the third choice on, where 0.16.2 took 0.05), and BIcraft's own visuals in Power BI, whose numbers were written twice over: a Scatter+ of 10,000 points is filtered, resized or given another setting in 17 to 66 ms where it took 67 to 107, and the map first draws in 120 ms for 200. `report.update_visuals` brings the visuals of a report to 2.6.2.0 (G1510, G1511).
- **A measure that counts groups of a table without a key, each judged under these same groups** (`FILTER(SUMMARIZE(Team, …), ISBLANK(CALCULATE(…, SUMMARIZE(Team, …))))`), is calculated; it was refused (G1483).
- **A table filtered by a measure and answered from aggregation tables** no longer says that a total is missing where its rows add up to it, past a million groups (G1486).
- **On a server, an edit, an undo or a save made just after the network came back no longer goes to another file.** The tab's file was being opened again, and what was done meanwhile went to the file the workspace shares, or was answered "no model is open". It now waits for its own file, or says that it was not done (G1441).
- **On a server, a report opened again at the moment its idle tab closes offers the unsaved edits at once**; the next opening did (G1514).
- **A question asked of a server while its file is replaced** reads the new file, where it could say that no model is open; a file that is gone is named (G1441).
- **Undo after a `.pbix` was saved as a project** says which tables come back without their rows, and which file has them (G1459).
- **Visuals over a live database, under a role whose filter compares a measure, two texts or two amounts**, ask for groups and not for every row: they answer where the rows were too many (G1096).
- **Spark, Hive and Impala** send the groups that a filter on a measure keeps, and the first ones of a first N, where they sent them all (G1307).
- **Maps by the names of places show places from everywhere**: all of them up to 3,500, then a sample spread over the map, where the first 1,000 by name were drawn. Those not found are counted from every row (G1404).
- **Scatter charts with a play axis, "Show value as" or a visual calculation are drawn from every row**; they kept the first 3,500 (G1403).
- **The axis of several levels of a bar chart has a column of names for each level**, where all the names were joined on one line and cut (G1180).
- **A click or a setting draws again only the visuals it changes** (G1361).
- **Key influencers analyse an amount or a price that is different on each row**, up to a million values; they left out a number of more than 20,000 (G33).
- **The image of a ground is sharp**: up to 1,600 pixels are kept, for 512 (G1355).
- **A Gantt parts the years with a line**, and heads a summed column by its name (G99).

## [0.16.3] - 2027-01-02

### Fixed

- **Save as a project is no longer refused in one folder out of a thousand**, after 30 seconds, with "another BIcraft process is writing it", when no other was: the same folder refused every time (G504).
- **On the server, an editor's Cancel stops a long DAX query even as it gives way to a change**: when the two came in the same quarter of a second, the query went on computing until its time limit. No figure was wrong.
- **Shares and running totals of what is selected, in a visual filtered by a measure**: with a filter such as "total above 80" on a visual by country and year, `ALLSELECTED` of the calendar or of the countries counted the years kept for another country too (316.5 where Power BI shows 276.5). The same under pairs clicked, included or excluded, in queries, and for two columns of one table (G1487). A running total over the days selected (`FILTER(ALLSELECTED(Date), …)`) follows the model's setting of value filters, as in Power BI: in a model made by BIcraft, it goes on counting the days of every pair (G1489).
- **A table by day and country under a filter on pairs of a country and a year** has the days of the pairs kept alone: with a running total, it showed the days of years kept for another country too (1,712 rows where Power BI has 981). The same in matrices and charts, under pairs clicked, included or excluded, in queries and over a database read live (G1494).
- **A list of values under `USERELATIONSHIP`**, in a visual filtered on pairs of a column of the facts and a date, read the rows of the usual relationship: `SUMX(VALUES(Sales[Qty]), …)` by day sent added up some of the quantities alone (G1488).
- **Visuals over a live database that had no answer have one**: a median by category, the number of days on which each client bought, an average of such pairs, and every visual of a model with calculation groups, asked for as groups where each row was read (G1096).
- **Totals under two roles over a Dual table** are those of the import, where MySQL, MariaDB and SQL Server gave "the rows of a secured table changed under it" (G1096).
- **`LOOKUP`, `LOOKUPWITHTOTALS` and `MAX`, `MIN` or `COUNTA` over a running or moving window in a visual of 100,000 rows** are calculated; they were refused past some thousands (G71).
- **A reader of a live report keeps its figures while somebody edits it** on a server: until the save, each reader was told that live tables are not evaluated (G1386).
- **Somebody signed out at the identity provider stays signed out when the Kubernetes controller restarts**: it forgot, and their token was good again until it ended (G435).
- **Behind an ingress, more than 64 readers can have a page open through the controller.** All have one address there, and the 65th was refused (G1410).
- **On a server left quiet, the copies made for readers leave the memory** whatever the options; they stayed until the next request without `--idle-timeout` (G1410).
- **Two BIcraft in containers of their own, saving one file of a shared folder at once**: the one that had just saved could take away what the other had begun to write, and that save was refused with "no such file". No save was lost (G1299, G1372).
- **A project opened at the very moment another program saves it** could show the model of one save and the pages of the next, where the other program is in a container of its own or waits for nobody (Git). It is now read again until both are of one save. No file was changed (G1372).
- **A field dropped on a full box of a visual**, or on a card, takes the place of the one there, in one undo step; it was refused (G1345).
- **A measure added with a mistake in its formula is told so**, where the window said "Measure added" in green (G1345).
- **Inside `SUM(`, the columns are proposed before the functions**, in the app and in the language server (G1345).
- **Save As is called so**, not "a copy", and the dialog starts in the report's folder (G1345).
- **Escape closes a menu only**: the visual stays selected. A message no longer stays at the bottom of the window for ever (G1345, G618).
- **In a browser, the rows come as soon as Get data's Load ends**, as in the desktop app, and a picture can come from your computer (G618, G52).
- **The Sort and Filter buttons over a table work**: the sort menu, and the Filters pane on that table (G146).
- **On a Linux desktop without a file dialog**, BIcraft says so and asks for the path; nothing happened (G84).
- **A slicer of several fields opens**: the arrow beside a year shows its months, in a list, a dropdown and a phone's sheet, and a month is chosen alone, added to a year or left out of it. Its arrow did nothing, and only the first field could be chosen (G29, G1293).
- **A search finds a name typed without its accents or vowel marks**: `evreux` finds Évreux, `lodz` Łódź, and an Arabic name its letters alone, in slicers, filters, the lists of fields and the other search boxes of the app (G517).
- **The window says more of the engine's messages in its language**: the names of the best-practice rules and of the checks of a report and a model, and the errors of DAX written in a visual (G678, G1092).
- **Key influencers say in the reader's language why there is no estimate** (G1227).
- **A screen reader no longer hears the rows under a collapsed one of a matrix** (G162).
- **A bookmark keeps the text typed in a slicer's search box** (G55), and a matrix saved after Collapse > All names both its levels, as Power BI Desktop writes it (G51).
- **An undo past a save gives the rows back, whatever the size of the file**: a table removed from a `.pbix` of more than 2 MB of data, then saved, came back empty, and so did its rows at the next save. What a save drops is now kept on the disk while an undo may need it; where there is no room, the window says which tables are back without their rows (G478).
- **A calculated column or table refused for want of memory is computed once there is some again**: the refusal stayed until the next edit of the model (G1445).
- **A large `.pbix` saved as a project, or redacted, no longer ends the program on a small machine**: the conversion copies the data by way of the disk, and a redacted copy takes a third less memory (563 MB in place of 879 for 10 million rows) and is refused by name when it does not fit. What undo keeps counts in the memory limit (G506).
- **A server says at the import of a table that its memory cannot hold it**, where only the first question was refused (G506).
- **A question stopped for want of memory says so**, where a few named an error of the formula (G1369).
- **Started from a menu, BIcraft says why it cannot open**: a missing library or graphics driver is told in a box, where nothing at all appeared (G163).
- **The published programs no longer hold the folders of the machine that built them** (G1064).
- **On Windows, a Python or R script that is stopped ends with every program it started**, also when the one that started it has ended, and when BIcraft itself is ended (G1240).
- **The completions of `bicraft-cli` in PowerShell offer the files of the folder** before a letter is typed, beside the options (G512).
- **A filter on a text finds its rows after the model's language is changed.** It kept none for a column already asked about, until the file was opened again (G1032).
- **A total is no longer blank now and then on a server**, when two readers asked at the same moment for figures of one column; the blank stayed once shown (G1032).
- **A table read from Impala is whole.** When the server had no row ready within 10 seconds, the reading ended there, with the rows that had come and no warning (G1032).
- **A filter `>` or `>=` on Oracle, Snowflake and Databricks leaves out the values that are no number** (`NaN`), as it does for every other source (G1032).
- **SQL Server**: after a value BIcraft cannot read, the next question no longer gets the rest of the answer before it (G1032).
- **An amount past 922 thousand billion divided by an amount that is zero or blank** is the error "division by zero", as a smaller one is, where a number was shown (G1427).
- **The least and the greatest of whole numbers or amounts very far apart** (more than 9.2 × 10^18 between them) are right (G1032).
- **`PERCENTILE.EXC` and `PERCENTILEX.EXC` at the least place they take** are the first value for every number of rows; for some, such as 48 rows at 1/49, they were the second one. `List.Percentile` of Power Query, asked as Excel's, was null there (G1032).
- **Rows that web sources held back come**: every company of Business Central, and more than 10,000 rows of OpenSearch where `FetchSize` is 0. ClickHouse meeting an error in the middle of an answer is an error, and no longer a last row of text (G1032).
- **Azure Data Explorer gives the first rows by several columns**, where it refused the question; it and Amazon Athena no longer put the values that are no number (`NaN`) first (G1032).
- **A date of 31 December 9999**, which services write for no end, is read from Azure Table storage, Delta Sharing, Azure Resource Graph and BigQuery; the table was refused (G1032).
- **Amazon S3 lists the folders without a name**, which a key such as `/logs/a.csv` makes, with what they hold (G1032).
- **Previewing a step of a query shows its own rows.** With several groups of one `Table.Group` taken as steps, one could show the rows of another (G640).
- **Over a live database**, `==` between two columns of texts tells a blank from an empty text in long columns too, and the average of a column by combinations is not that of a measure of the same name (G640).
- **Parquet files of more writers open**: a page of blanks alone, a flat column with repetition levels, a page without rows, and a type added to the format since, read as the number or bytes it is kept as. A tiny damaged file that
  claims hundreds of millions of values is refused at once; it could end the program (G620).
- **Whole numbers that are all multiples of 10^18** are saved in a PBIX, where the save was refused (G620).
- **Arabic and Hebrew tables of a PDF file are read right**: the letters of each word came out in reverse. Numbers, dates, Latin names and brackets inside keep their order (G440).
- **More PDF files give their tables**: those whose font says its letters only in itself, and those in the older encodings of Chinese, Japanese and Korean. Such a page was refused (G440).
- **A code such as `00123` read as a number is told at the load**, with its column, however far down the file it is: `00123` became 123 without a word past the first 100,000 rows (G530).
- **A date with a zero month or day in MySQL or MariaDB** (`2020-00-10`), which loads as a blank, is one in the counts, groups, sorts and filters the server answers too (G482).
- **Texts of a PostgreSQL query of your own** are grouped, joined and compared as they are, where the database has a collation that takes `a` for `A` (G482).
- **A filter by a list of numbers over a ClickHouse decimal column** is answered; it was an error. `-0` and `0` are one group there (G482).
- **Spark, Hive and Impala answer filters, groups and joins on texts** instead of sending every row, and a sum of whole numbers past 64 bits, which Spark and Databricks refused (G1307).
- **Impala stops a query that is given up** or past its time: it went on for up to a quarter of an hour. Signed in with a password, a long answer is read, and a wrong password is told (G1307).
- **A key looked for in an empty list** of schemas or tables says that no row matches, whatever the database; some said that a column was missing (G1307).
- **A visual over BigQuery, Amazon Athena, Azure Data Explorer or a SQL endpoint of Fabric or Synapse** asks for the description of each table once, not at each statement (G1261).
- **A table related many-to-many, used as a filter, no longer gives each group the figure of all of them.** `CALCULATE([Sales], Team)`, by a column of the sales that the relationship is made on, had the total in every row where
  the teams filter the sales one way and no column of theirs tells their rows apart (G285).
- **Under `USERELATIONSHIP`, rows of a fact table kept as a filter have their groups**: `SUMMARIZECOLUMNS` by a column of that table had none, and `FILTERS` no value (G285).
- **Where memory is short, a visual has its figures or says that there is no memory for them.** A server's limit could draw a top N, or a total over the members of a column, from columns it had no room to read; add a blank member to a list
  filtered by a measure; and leave out, under a role, facts that match no row of a table (G285).
- **A visual too small for the words that say why it is empty** says them in its tooltip, and shows a warning sign (G1108).
- **Rows of a matrix refused because a filter on a measure keeps too many groups** say so, and a calculation item that cannot be computed gives its own reason (G560, G919).
- **A group keeps its row when its figure comes from another period**: under a slicer of this month, a product sold only the month before was missing beside a measure of the month before. So were the rows of `[Total] + 0`, of a total of everything and of a constant, where a filter on another table left no sale (G1328).
- **A card, a gauge or a chart without a category, filtered by a measure, shows its share, its rank or its running total**: it was refused (G1328).
- **What a click lights up in a chart is what Power BI's query says**: a bar that the chart's own filter on a measure keeps is lit although its part alone would not pass it, and a total of everything is lit in every bar (G1328).
- **A decomposition tree filtered to its first N** keeps them at every level: under a month, a country outside them could take the place of one of them (G1328).
- **Exclude, on marks of two tables, leaves right the measures of another period** (the month before, the year to date) (G1328).
- **Data exported from a combo chart with a legend** has the points shown, without those that only its line has (G1328).
- **Over a database read live, pairs clicked** (a month and a country) beside a slicer that leaves one of the countries out keep its month where a constant is shown, as over imported rows (G1328).
- **A table or a chart filtered by a measure shows only what the filter keeps** when it has columns of two tables and a measure that reads `ALLSELECTED`, such as a running share: rows that the filter leaves out came back (G1328).
- **A pie, a donut, a funnel, a treemap or a ribbon chart of more than 1,000 parts** shows the others as one part, *Other (4,000)*, with its own figure: the shares are of the whole, where they were of the first thousand (G1404).
- **A histogram, a box plot, a Marimekko chart and a Line / Area+ count every row**, not the first 30,000; a click on a bar of the histogram selects all its rows. In Power BI, which gives a visual 30,000 rows, they say so as before (G546).
- **A measure kept in the report is shown** by the visuals that read it, or are filtered, sorted or coloured by it, and is exported: these visuals were empty (G1399).
- **See records lists the rows of the point clicked** when a filter on a measure reads a table that the rows do not reach: it listed more, and said so (G49).
- **An export of underlying data says how many rows it wrote once**, as rows equal in every column are, in the window and in the answer (G53).
- **An incremental refresh that would load a row twice, or not at all**, because its query compares with both ends of a period by the same sign, is refused with the sign to change (G10).
- **A histogram of more than 200 bars has no false peaks** (G1407), **and a colour scale of zeros is light**: the risk grid of the Project portfolio report with no risk left was dark everywhere (G534). Both come with version 2.6.1.0 of these visuals: *Update visuals* brings it to a report.
- **Two ready-made reports turned from right to left** keep the headings of their grids over the right columns (Care, Project portfolio; G463).
- **A table renamed since its refresh** still says that its rows are older than another's (G1331).
- **An amount past nine million billion that is a whole number** is written with its last digit (G1389).
- **An agent or a script that drives the window is answered when nobody sees it**: a window covered by another, or minimized, left `app.open`, `ui.wait` and a page turned without an answer until their time ran out (G426).
- **The older HTML page (`--ui html`) can be read in high contrast and in the dark theme**: the counts on its tabs, the line under the page, and the buttons and menus of its exports (G73).
- **A Linux desktop whose portal is of the first version starts the app in high contrast** when the system asks for it (G73).
- **The titles of the Inspiration report and of the French annual letter are whole** again: with the true widths of Georgia's bold letters, seven of them were cut (G534).
- **A cell of hundreds of thousands of parentheses or signs no longer ends the program**: read as a number, from a CSV or a JSON file, each took more of the stack (G494).
- **In a visual identity, the tiles of a page line up**: BIcraft's visuals and Power BI's own have the same background, outline, corners and shadow, where each of ours drew a card of its own, smaller when it has a shadow; and the texts of Power BI's visuals take the whole list of fonts of the
  identity, for a computer without the first (G1265).
- **A PBIX kept as a TMDL project with its data comes back whole**: the ids of role members, the sets of tables and the line ends of queries, for which TMDL has no place, are taken from the project's data. A PBIX that holds a picture whose name no folder can hold (`a?b.png`) is converted to a project, where it was refused (G480).
- **`bicraft-cli diff`, and the comparison in the app, tell** a field renamed in a visual, "Show value as", its format, "Show items with no data", a visual's angle, the filter pane's settings, and formatting BIcraft does not know (G480).
- **Files of other programs load what the Power Query editor shows**, in rare forms: `0001-01-01T00:00:00Z`, which .NET and Go write for no date, in a column of dates with a time zone; a JSON file with a number that is none, refused also where no column reads it; a Parquet decimal of over 28 digits,
  a small integer given its own type again, and a list whose item repeats (G494).
- **JSON of one record a line, parsed by a query written by hand**, loads as fast as the one the editor writes (G494).
- **The month before or the year to date, asked after the last day of each month**, no longer reads the rows again: they are added up from the days read for it (G948).
- **An error at a late row of a large file** is told without reading the file a second time, when a later step was refused on an earlier row (G1074).
- **A table of columns of two tables, under a filter on a measure of a third**, such as the years and categories whose stock is 6 or more, shows all its rows over a live database: it showed the empty one at most, without a warning, where the same rows imported gave 7. Sales related the years and the categories, and only the stock was asked for.
- **A photo stands upright** in images and org charts: the way its camera was held was not read (G109).
- **A map of BIcraft on a dark land of your own** under a light theme has names and shades that read on it, and a name takes the side of its bubble where it cannot be taken for a neighbour's (G1263).
- **A globe follows the pointer to its edge**, dragged or brought nearer; no thin line shows any more where Russia is cut at the 180th meridian (G1279).
- **The hard shadow of a bar stops at its value** (G1265).
- **The HTML page of a served workspace shows its maps and BIcraft's visuals**, which were labelled boxes (G92).
- **BIcraft's visuals write a number in Power BI as they do in BIcraft**, whatever its format string: one past 10^21 had an exponent, `Currency` and `Yes/No` were written as letters, a value rounded to zero kept its minus section. In a visual read from
  right to left, the minus of an amount in Arabic or Hebrew stays at the left of its digits (G274).
- **Arial, Times New Roman, Courier New, Cambria and Georgia keep their widths and their look** where they are not installed, and in the app's pages everywhere: a serif
  title was drawn in the sans-serif font of the page. On Linux, text in Segoe UI whose list of fonts ends with Arial was drawn in Arial's stand-in (G101).
- **A report read on a phone shows what its phone layout says**: the smaller or shorter words of a text box, the size of a button, the title and the settings of BIcraft's own visuals. The computer's were drawn instead, so the large titles of the showcase reports lost most of their words (G1450).
- **No title is cut in the ready-made reports** in the fonts they name, in English and French, on a page and on a phone; the live viewer cuts a title, a card and a button where the images and PDFs do, in their own font (G1449).
- **Bold Chinese, Japanese, Korean, Arabic, Hebrew or Hindi text is bold** in the app and the browser when the font found has a bold (G43).
- **An image or a PDF writes Chinese characters as the model's language does**: a Japanese report took the shapes of simplified Chinese where the computer has both (G43).
- **Thai needs no font any more**: BIcraft holds one, regular and bold (G258).
- **A bookmark keeps the drill of both axes of a matrix.** With rows and columns drilled together, one of the two was lost (G51).
- **The templates read right with any data**: "1 person" instead of "1 people", large amounts in millions or billions instead of cut, long names shortened inside a sentence; the table of Cash and receivables no longer covers
  its slicer (G534, G680).
- **A picture of the window taken without a screen** no longer stops the program on the phone layout of a page (G1030).
- **Arabic and Thai text copied from a PDF is the text**, and a search finds it: with Noto fonts, as on most Linux computers, its letters came out doubled, wrong or in the wrong order (G254).
- **An amount keeps the sign of its currency in thousands and millions**, whatever the currency: `1.2M zł` was `1.2M`, and `R$` became `$` (G517).
- **Japanese, Chinese and Korean text in a report is cut between its letters, where it may be**: no line of a text box starts with `。` or `」` any more, and notes and titles without a space go to the next line (G552).
- **A formula with Arabic or Hebrew names is in the order of its editor** wherever it is shown, in a list or a tooltip too (G254).
- **Words in a wide font** (Verdana, Courier New, Georgia), chosen in the format pane of BIcraft's visuals, no longer run into their neighbours or out of the visual (G119, G1216).
- **A name is found whatever the case of its letters, in every script**: `[été]` is the measure `Été`, as `[sales]` was `Sales`, in the checks, the results and the renames (G674).
- **The hidden date table of a column goes with the column's need for it**: related to a date table, retyped or removed, the column gives it back, unless a formula or the report still reads it, which is said; a refresh that takes the queries' columns does the same, and gives one to a column that became a date (G106).
- **A field re-bound to another table is followed inside filters that name their table once for several fields**; that was refused. A broken reference in any saved property has its fix (G102).
- **A licence stated in the files of a custom visual stays in its script**; only those of its libraries did (G80).
- **`view.interact` refuses a parameter that belongs to another action**, which did nothing without a word (G476).
- **Times keep their digits below the millisecond** in a query: a Parquet or Arrow file, an R file, every database and web source that gives them, and the tables a Python script takes and gives (`12:00:00.1234567` was `12:00:00.123`), so two moments less than a
  millisecond apart are two keys, and a duration between them is exact. A time that came back from an R script was one millisecond short about once in two. A column of the model holds milliseconds, as before (G330).
- **`BICRAFT_SCAN_THREADS` holds the loading and the saving too**, not the answers alone: told one thread, an import kept up to four processors at work (G811).
- **A PBIX with an incremental refresh policy saved as a project keeps its archive** at the next refresh. Those rows were read again from the source, which may no longer have them (G590).
- **A refresh says what it warns of**: its window opened for a warning and did not show it (G590).
- **DAX query tabs of a report over a published model** are read from the report's folder and saved there; a save of such a report whose tabs had changed was refused (G81).
- **A TMDL script tells everything it cannot apply**, each at its line, not the first alone; a `ref` to a perspective or a role, which did nothing without a word, is applied (G98).
- **Two people who edit one report on a server lose nothing of each other's.** What a dialog writes back (the filters of a role, a format by rules, a TMDL script) was the whole list as it stood when the dialog opened: the other's change since then went without a word.
  It stays now, and where both changed the same thing nothing is done and the answer says what (G542).
- **The text of a query or script tab** that its file cannot keep is no longer lost when a server closes an idle report or a file is uploaded over it (G436).
- **A report open on a server is there again after a restart**, before an editor comes, when the server was given a folder to keep what it must (`--viewer-logins-dir` or `--recovery-dir`, G518).
- **A question that waits for another ends with its time**, whatever the other does, and the log of a server names the one that does not come back (G879).
- A Databricks result that comes as several JSON files is read four files at a time and no longer held whole; a small Arrow file that repeats one long text in every row is stopped at the limit instead of filling the memory (G856). A
  Snowflake query cancelled as it starts no longer goes on in the warehouse (G1103).
- **A query you cancel ends on the server too** for ClickHouse, Exasol and Azure Data Explorer, which went on with it; and a visual over ClickHouse, Trino, Db2, SAP HANA, Oracle, Exasol, Spark, Hive, Impala, Snowflake or Databricks asks once for the columns of a table, where
  it asked at each statement (G1103, G1261).
- **A recovery that meets an edit it cannot make again goes on without it.** The window names that edit and offers to leave it out, and the ones after it come back; nothing is made twice, also when you save in between.
  It offered the whole list again, and after a save only to throw it away (G1050).
- **A `.pbix` refreshed by ranges takes a new column, or a column of another type.** Its save was refused (G620).
- **The source of a DirectQuery table of a `.pbix` can be changed**: its query, a query it reads, the server or the database of all of them. It was refused as if the file held its rows (G479).
- **Renaming what a calculated table reads no longer computes it again** at the save of a `.pbix`, nor moves it to the end of the tables (G479).
- **The language of a `.pbix` can be changed.** Its texts are stored again in the order of the new one, and what is computed in it (a formatted number, the first of a list) follows. The save refused it (G479).
- **Undo keeps more steps on a large model**: a step holds what its edit changed, not a copy of the model. The best practices of 5,000 measures take 4 s instead of 8, and searching the Data pane of such a model draws only the rows in view (G540).
- **An edit that an older `.pbix` has no place for is told as you make it**, not an hour later by a save that refuses it; Save As then takes it, with the report converted (G508).
- **Power BI's visuals are drawn as their settings say**, in the window, pictures, PDF and the browser, where a setting was accepted and not shown:
  - the colour of the labels of one value of a legend or one category, pies, donuts, funnels, treemaps, ribbons and areas included; the values of a stacked area; the background of a title;
  - the colours and sizes of scatter, funnel and ribbon axes, the font of axes and figures, a logarithmic horizontal axis, the gap of a ribbon chart;
  - a KPI's goal, distance and trend line; a map's theme and the names on its points;
  - a button's icon above, below or where you put it, at its size and within its margins; the turned text of a shape (G146, G1220, G54, G52).
- **Under a dark theme**, key influencers, the names of a treemap, gridlines and the frames of visuals follow the theme; older themes that name their colours by level are read (G146, G1220).
- **Waterfalls, donuts and deep axes as Power BI Desktop draws them**: a step of 0 has its place, a donut's legend names a negative member and a long number is cut rather than left out, an axis of five levels has
  a row of names for each ("Concatenate labels" off: from two). A scrolled chart keeps the part lit by a click past its first categories (G1180).
- **The title BIcraft gives a visual names every level shown**, not the first two (G51).
- **A blank member of a decomposition tree** is lit by its own part under a click elsewhere, not by the whole (G34).
- **What a visual leaves out is said under it**: levels past the 16th of a decomposition tree, the end of a very long text box, conditional rules past 500, areas of a map past 10,000. A combo chart with a legend draws all its lines, where
  it stopped at four (G546).
- **A page navigator shows the pages its settings name**, and takes the style of the report's theme (G55).
- **BIcraft Spec**: a category keeps its colour from one independent small multiple to the next, and a highlighted area shows its lit part. Reports keep the version they hold (G105).
- **Small multiples of lines and areas over more than 400 points** share the scale of all their points: the axis, written once for a row of panels, was not that of a panel whose peak comes after its 400th point (G1340).
- **A measure's colour on the parts of a BIcraft Ring** is drawn in BIcraft as in Power BI (G151).
- **BIcraft's visuals ask for fields only when they have none.** While a question runs, or after one failed, they say that there is no data yet (G1016).
- A BIcraft Matrix too low for its rows and its total shows its rows first; a small box plot counts its boxes, not their values; a Venn diagram counts the rows without an item or a set (G1016, G534).
- A click on a bullet, a dumbbell, a box plot or a gauge gives it the keyboard: End goes to its last item (G1017).
- **In high contrast**, the part of a bullet's bar or of a Sankey's link that another visual highlights stands out from the whole (G367).
- A legend's title gives way to its entries where both have no room (G151). An organization chart dims a box with its texts, and the Spec visual's line and combo templates name the measures they draw (G114).
- The scroll bars of a chart on a dark ground are dark (G534).
- **A rule that ignores capitals** colours a chart as it colours a table, in every language, and a colour BIcraft gave is known again when the report spells the value otherwise.
  In Power BI, a saved choice of BIcraft's list slicer is found in the model's language: in Turkish, `ILIK` is `ılık` (G420).
- **Columns of times** (`10:30`) load as times, not as texts, from a file, a sheet typed in or Detect data type; so do `1:45 p. m.` in a culture that writes it and `2026年1月5日` in Chinese and Japanese ones (G530).
- **Going back to an older version keeps the settings of the newer one**: what a version does not know in the settings is written back as it was (G1050).
- **"Visual queries are paused" is read in every theme**, and the bands over a report go to a second line in a narrow window instead of losing their end. The search button of the browser app names Alt+Q in a browser that keeps
  Ctrl+Shift+P for itself, and *Save and recover* no longer says that a portable copy keeps its cache in its folder (G502, G1030).
- **A menu used in a dialog leaves the keyboard where it was**; it was lost (G84).
- **A long step name in the Power Query editor** no longer lies over the word that says whether the step is folded (G470).
- **A distinct list of texts under little memory.** Two halves of a column of repeated texts put together are held by their numbers, not by the text of every row, so a question that was refused for want of memory is answered; and a question left
  before the columns of a file just opened are read no longer reads them for nobody (G960).
- A flow of a BIcraft Map that a selection dims no longer shows a string of darker beads.
- A double click counts on a window that is late, and a page tab or a visual moved by somebody else during your click is still the one you clicked (G1225).
- The desktop app connected to a server shows the report in the language of its window, not in the server's (G1227).
- A slicer that must have a value opens at once on the one it had (G936).
- **A bookmark applied while you edit gives back its sorts, its spotlight and its focus mode**, which it left aside; focus mode is kept in the bookmarks you make (G46).
- **Cancel stops at once a DAX query that runs on a server**; it waited behind the query (G81).
- **A visual enlarged, or a page opened as on a phone, no longer shows the page before stretched to its shape** while it is drawn, nor takes a click meant for it; a visual's buttons stay off the panes beside a page zoomed (G1275).
- **The icons of Edit interactions sit above the visual** and leave its title in sight (G47).
- **The Filters pane has the width its report gives it** (G41).
- **Find in a formula scrolls to the match** (G45).
- **In a model that discourages implicit measures, the wells offer no total made on the spot**; a column dropped there is refused, with the reason (G106).
- **Long formulas and models of hundreds of tables weigh less on each frame**: a formula's layout is kept while its text stays the same, and an edit lays out the lines it changed; the list of tables lays out the rows in view (G514).
- **Over a live database**, two figures in rare forms: the total of a table with a first N and a filter on a measure could be that of other items, where the database told the first N (G10); a number of different values moved by a day, or by days, could be that of the period not moved, where each day has as many rows (G1096).
- **Titles in Georgia of the Inspiration report and of the Annual letter template are whole**: eight of them lost their end, on every computer that has Georgia (G101).
- **Ctrl+C stops a long command of `bicraft-cli` cleanly**: a refresh, a conversion or a save ends by itself, leaves your files as they were and says so, with exit code 130 (G1103).
- **Saving rows held from a database no longer takes their size in memory a second time**: they are made into the file's columns a few at a time (G854).
- **A column of millions of long texts that start alike**, as links do, no longer holds up a save or an import: 3 million of them are put in order in 1.3 s instead of 25 (G838).
- **The data of a refreshed project is written and read on every core**, and opening one reads only the tables it needs. An earlier version does not read this file and asks for a refresh (G438).
- **Saving a PBIX after one table changed size compresses that table alone**: what follows it in the file is copied to its new place (G438).
- **A temporary folder that is itself in memory is told** by a save or a refresh that needs the disk, with the setting that chooses another one (G438).
- **A visual by columns of several tables, filtered by a measure, has the rows and the figures of its query** whatever measure it shows. Beside one that reads `ALLSELECTED`, or that has a value without a row, the groups left out came back: 11 rows for 4, and running totals of
  other rows. The same of a click on several marks of two tables. Every kind of group, filter and measure is now compared with its query in the tests (G1328).
- **A filter "more than" over Databricks, Snowflake or Oracle leaves out the values that are no number** (`NaN`), as the same rows imported do (G1307).
- **Four titles of the Inspiration report and one of the French annual letter are whole** on a computer that has Georgia, where they ended in "…".
- **Two BIcraft in containers of their own, saving one file of a shared folder at once**: the one that had just saved could take away what the other had begun to write, and that save was refused with "no such file". No save was lost (G1299).
- **A total under a filter on a measure that the visual does not show counts every group that the filter keeps**, those where the visual shows nothing too: in one table of the tests, 174 where it said 127 (G1328).

### Added

- **A page made in Desktop with change detection refreshes by itself**: its measure is asked as often as the page says, and the visuals when it changed, in the app, in a browser and on a server (G1385).
- **More steps of the query editor are done by the database** (PostgreSQL, MySQL, MariaDB, SQL Server): a merge with totals instead of columns, or with a table that is grouped, merged, sorted or changed; what follows a Group By; a right anti merge; Keep duplicates; Fill down and up after a sort by a unique key (G660).
- **Queries over a live database, and queries under a role, ask for groups** when they are written with `SUMMARIZE`, `ADDCOLUMNS` or `CALCULATETABLE`, or hold several `EVALUATE`; others read the columns they name only. A role that compares two columns of a row is sent to the database (G1096).
- **A redacted copy can leave out what the report shows**: texts become others of their length, pictures plain ones of their size, in File › Export, `bicraft-cli redact --texts --pictures` and `file.redact` (G876).
- **A refresh that nobody attends signs in to Microsoft Entra as a service**, by a secret or a certificate given in the environment: `source.sign_in` with `flow: "service"` (G68).
- **Snowflake takes a user's key pair**, as companies give their services: `BICRAFT_SNOWFLAKE_USER` and `BICRAFT_SNOWFLAKE_PRIVATE_KEY_FILE`, or `source.credentials` (G21).
- **The Kubernetes controller gives its figures**, requests, refusals and workspaces by state, and opens those of its pods: `--metrics-listen` and `metrics` of the chart, both off until asked (G1410).
- **A phone held on its side shows the page before the app has arrived**, and an address that names a page shows that one (G1309).
- **A date with its time on an axis can be shown by month or by day**, in one click under the field, or by year or hour in its menu; agents have `visual.group_dates` (G1345).
- **The proxy set in Windows or macOS is used** when no other is named, and a configuration script is told in the error of a connection that fails (G636).
- **A conditional column can give another column, or compare with one** (G67).
- **M has colours** in the formula bar and the Advanced editor of the query editor, and the step under the cursor is marked wherever it is used (G67).
- **The file of your company's certificate authority** is asked for with every database that takes a user name, in Get data and in Data source settings (G1331).
- **A Databricks preview too large for the query editor** has the button that allows large results (G856).
- **BIcraft is an application on the Mac**: `BIcraft.app`, with its icon, in Applications, the Dock and Launchpad, where it was a program started from Terminal; `install.sh` puts it there. It follows "Increase contrast" of the system's settings. Not
  seen on a Mac by a person yet, and a report double-clicked in Finder does not open in it (G133).
- **The Linux programs run on Red Hat Enterprise Linux 9** and the systems made from it (glibc 2.34; 2.35 was needed) (G536).
- **Two versions of BIcraft can be timed side by side** by the program of the [comparison](docs/comparison/README.md): `run.py --before` takes an earlier `bicraft-cli` and writes what became faster or slower (G1166).
- **A Gantt chart's columns scroll** under the list when they are wider than it, by mouse or keyboard, and a Gantt is sorted by its start date as soon as you give it one (G155).
- **Key influencers by impact or by count**: the reader chooses under the list, when the counts are on (G33).
- **Print in high contrast**, by a box in the Print window or `report.print {high_contrast: true}` (G73).
- **Conditional formatting of a new card**: its value, label, fill, outline and accent bar take a colour by rule, scale or field; and a table's icons may be chosen by a field that holds the picture (G54).
- **A visual pasted into another report leaves nothing behind.** Its measures can come along with their formulas, the levels of a hierarchy are asked like the other fields, its visual calculations and its bookmarks follow
  the fields you choose, and one Undo takes it all back. Colours given to a value of the old report are listed ([docs/inspiration.md](docs/inspiration.md), G1221).
- **A macro asks for every name it uses**, those of a pasted visual and of a hierarchy included; what a step gives (a title, a size, a colour) is changed in the Macros window without recording again, and the preview reads your rows
  ([docs/macros.md](docs/macros.md), G1229).
- **Every measure of the report templates says what it computes**, in English and in French (G153).
- **What each DAX function does is said in your language** as you type a formula, in the seven languages of the window (G257).
- **Emoji in colours**, every one of them, on the pages, in pictures, PDFs and the browser: flags, families, colours of skin and keys too. `🟢 🟡 🔴` in a measure are green, yellow and red, as in Power BI Desktop, whatever the colour of the text (G43).
- **A report read from right to left is turned whole for Power BI Desktop**: the phone layout and what bookmarks keep of a visual are turned with it, and a measure that gives words is aligned as words. A Gantt chart is drawn from right to left, and
  `report.extract` and `report.apply` carry the option (`turn_for_desktop`) ([right to left](docs/dev/right-to-left.md), G256).
- **BIcraft's visuals follow the region, not the language alone**: `1,234.5` in Mexico, 5 Mar in Britain. In the app, their options are named in all seven languages (G311).
- **Time the measures**, in the Performance analyzer: each measure calculated on its own, those no visual shows too, the slowest first, with the part of the formula that takes the time and what to write instead, which gives the same figures. `perf.measures` for a script or an agent (G602).
- **More is said before you find it**: a measure that gives an error though no visual shows it (`model.validate {values: true}`), a number or a date in a formula that no row holds, a visual sorted by a field it does not show, a level of a date hierarchy bound so that Power BI Desktop draws nothing, a Gantt's start or end that is no date, a field a custom visual cannot read,
  and the settings of a PBIX that this version does not know (G681, G14, G99, G80, G16).
- **The tests of a project** can calculate the values (`validate: {values: true}`), and fail when an object names what the model lacks (G681).
- **A damaged file says what to do**, whatever its kind, and so does a database whose answer cannot be read (G678).
- **The contrast check** judges the points of a chart drawn half transparent, in a gradient or by a colour scale, and in a theme its links and the texts of its styles; what it did not judge is said in the window's language (G343).
- **Maps place 62,000 towns instead of 7,300, and postal codes.** Towns of more than 5,000 people everywhere (2,000 in France, where there were 71), and the codes of 23 countries, from `75001` to `SW1A 1AA`, on the native maps and in BIcraft Map, still without the
  network. The data is that of GeoNames, which the map names. A name that many places have is marked to check, as before (G92).
- **BIcraft Map says why a place is missing**: a name that several places have, or a department's number alone, is told apart from a name nobody knows, with what to add (G1263).
- **BIcraft Map takes the country and the region of a place** in a well of their own, up to three fields, the widest first: two towns of one name are two bubbles (G1263).
- **BIcraft Map draws the areas of a file of yours**: sales areas, communes, any TopoJSON or GeoJSON, from Format pane › Outlines of your own… or `shape_map.set_map` (G1263).
- **A button takes a picture of yours**, behind its text or as its icon, for each of its states: Format pane › Fill or Icon › Image, and `image.set` for agents (G52).
- **BMP pictures are read** wherever a picture is (G52).
- **What stands out, in more visuals**: the largest flow of a Sankey, the last day of a calendar or the one you name; and a measure's rule may choose it on the map, the ring, the org chart, the Sankey and the calendar (G1265).
- **An identity gives eight colours**, where it gave four (G1265).
- **The scale of a Calendar, and of a Scatter+ drawn as a density, is placed like a legend**: at a side, with a size, or freely (G1273).
- **More done by hand, without a form.** A filter card is dragged to another section and may **require a single selection**; several relationships are selected, changed and deleted together; a table's menu in the diagram selects its columns or its
  measures and adds its neighbours; a hierarchy dropped on the page makes a table; a culture is renamed; a role is duplicated, and what you typed for a role is kept while you look at another ([docs/desktop.md](docs/desktop.md), G41, G46, G61, G65).
- **Blocks fold in the formula bar and the DAX query view**, from a chevron or with Ctrl+Shift+[; formulas can be formatted as they are saved, if you turn it on (G45).
- **Show as a table** has the menu of a value on each row and, if you ask, one column per series; in focus mode the points of a visual are reached from the keyboard (G46).
- **Theme from visual**: the look you gave one visual becomes that of its type in the theme (G128).
- **The phone layout** has Ctrl+X, a tab order and conditional formats of its own (G72).
- **The language server finds and renames a function's parameters**, with their line in the comment above (G97).
- **Incremental refresh with the latest data in real time**: a table with that setting was left out of a refresh. Its periods are held as for the others, and the rows after them are read at each refresh. A new column of the query
  reaches such tables too, and a refresh that left a policy aside has a button that applies it (G590).
- **TMDL scripts apply one nested object alone**: an annotation of a partition or of a level, a table of a perspective, the row filter of a role, under `ref` (G98).
- **A name looked for in a large table, in every language.** In a report whose language is not American English, a slicer on one name among five million is answered in some 4 ms instead of 0.4 to 1.1 s once its column is ready, and in under 0.1 s instead of 0.9 to 1.7 s just after the import.
  The list of the rows of one name takes 2 to 4 ms instead of half a second and more. Conditions on dates nearly all different take half the time, and names nearly all different are grouped a fifth to a third sooner (G1128, G1253, G1122, G1126).
  Two questions wait longer: the second search for a piece of a name just after an import (0.15 to 0.3 s for 0.02; the first one waits less), and the first name of each group asked again under another filter (0.2 to 0.4 s for 0.01, where the first question took 1.1 to 3.7 s and takes 0.6 to 0.9).
- **A page over a live database refreshes by itself.** *View › Preview › Live refresh* says how often a page asks its sources again while it is shown, or how old the live values of the report may be; it is kept with the report. It works in the app, in a browser and on a server, where one reading serves everybody.
  A sign-in that ends, a source that was down or too slow is asked again without a click (G1004). BIcraft follows an interval set in Power BI Desktop's Page refresh card, and does not write that card.
- **On a server, nobody waits for a long question.** An editor's gives way to an edit after a quarter of a second and goes on beside it; so do the drawing of a page, an export and a file uploaded. While a report is refreshed, its editors go on reading it as it was (G1066, G518). Long questions leave one processor to the short ones (G1104).
- **How full a server's workspace is**, in *File › Info* and, nearly full, in the status bar (G568).
- **Merging two people's work follows their renames.** One renames a measure, a table, a column or a query, or moves a measure to another table, and the other's new formulas and visuals use the new name.
  Three `.pbix` or `.pbit` files merge too, into a file that keeps your data or into a project ([docs/diff.md](docs/diff.md#merge-two-branches), G486). Not opened in Power BI Desktop yet.
- **Kept on this computer, before any file is open**, with what else is on the disk: unsaved edits, the rows of the open project, sign-ins (G976).
- **Long bookmarks are found by the checks.** A bookmark saved with the state of every page, as older versions did, is told, and its fix keeps its own page's: `bookmark.set {own_page_only: true}` (G594).
- **Update BIcraft's visuals.** Power BI draws with the visuals a report carries, so an option of a newer version did nothing and nothing said so. The Format pane now names it, and one button
  (also `report.update_visuals`) brings the report's visuals to this version; your settings stay ([docs/visuals.md](docs/visuals.md#bring-a-reports-visuals-to-the-newest-version), G1212, G1219).
- **A colour for each name** in ten of BIcraft's visuals: `North = #D9820B; South = #117568`, kept whatever the filter or the order (G151, G113).
- **Legends in a column, or on several rows, scroll** in BIcraft's visuals, by the wheel, the bar and the keys. A zone that has not enough room says so in Power BI's Format pane (G1273).
- **BIcraft Matrix**: the values one under the other in each row, and a width for the columns of each value. **BIcraft Card**: a colour, or a measure that gives one, for the value (G274, G151).
- **A `.pbix` opened again refreshes only the tables whose files changed**, as it did within one session, also after a save of
  the report alone. Which files each table was read from is kept in your own cache folder, never in the report: File › Options ›
  Kept on this computer, or `view.kept {kind: "refreshes"}`, says so, turns it off and removes it. After a save that
  changes the model, every query runs once more. Databases and web sources are read each time, as before (G126, #63, #64).
- **The query editor does more of what one asks it.** Combine files names the columns that only some files have, and keeps them if you tick a box; it reads archives, SQLite and DuckDB files too.
  A column splits into rows, once from the left or the right, or from the end. **Using locale…** changes a type for texts written in another country. A query pasted keeps its name,
  and a table made only of the ranges of an incremental refresh is a query like the others ([docs/guide/files.md](docs/guide/files.md), G67, G530, G190, G620).
- **Warehouses, lakehouses and KQL databases of Microsoft Fabric in Get data**: open a workspace, then an item, and tick its tables. Spark's tables can be listed under their databases, and a load can make a column of each field
  of the records a source gives, an Outlook calendar's or a Cosmos DB's (G58). Tried on simulated servers only.
- **Query diagnostics tell a refresh**: each query it runs, with its time, its rows and what it asked its source (G67).
- **The code explains itself to who wants to change it.** [Ten facts and seven pages](docs/dev/README.md) say how a question is answered, what is held in memory, how the window and the pages are drawn and how a change is checked, in place of twenty pages and
  twenty thousand lines; [one page](docs/standing.md) says how near BIcraft is to Power BI Desktop, feature by feature (G1335).
- **A small motif on a plain colour.** Bars, parts, tiles, areas and bubbles keep their colour, and an icon or your logo is repeated over it: a sun on Solar, a cup on Coffee. One for each colour, or one for each value, which BIcraft proposes from its words.
  The ink is the one that reads best on each colour and just strong enough to be seen, or the one you choose, with its size, space, turn and rows. A motif stops around the figures written on it.
  The ground of a visual, its chart alone and a page's background take one too ([docs/visuals.md](docs/visuals.md#a-small-motif-on-a-colour), G1367). Not opened in Power BI Desktop yet.
- **The words still in English are in your language.** The lists of a relative date slicer, the notes of a map, the key influencers and the decomposition tree, what an analysis says it cannot show,
  and the 324 fields of the forms the command palette opens, which had the name an agent uses (`timeout_ms`). No phrase of the window is missing in the seven languages
  (G84, G56, G552, G1227).
- **More of the window without a mouse.** A field goes to another well from its menu (Shift+F10, **Move to**), a table of the Model view is reached by Tab and moved with the arrows, Ctrl+F6 enters the formula bar on its text, and
  the arrows follow a BIcraft visual that reads from right to left. A screen reader hears tabs as tabs ([docs/desktop.md](docs/desktop.md), G84, G274).
- **A report embedded in a page, read in words, does more of what its page does**: set a what-if slider, expand or collapse one row of a matrix, go to the points a chart has scrolled past (G162).
- **BIcraft's list slicer in Sync slicers**, beside Power BI's own (G274).
- **The language of an embedded report** is asked in the window that makes its token, and the Helm charts have a value for the server's (`server.language`, [docs/server/kubernetes-values.md](docs/server/kubernetes-values.md), G1227).
- **Open and Export in a small window** fold their list in a drop-down instead of scrolling sideways (G470).
- **Several servers, one sign-in.** Servers that share a folder (`--viewer-logins-dir`) now share who is signed in: a reader sent to another one stays signed in, and a sign-out, at one server or at your provider, holds at all of them within about a second and after a restart.
  On Kubernetes, reading pods can share it too, and the charts let your provider's sign-out through, also in front of the workspace controller ([docs/server/identity-providers.md](docs/server/identity-providers.md#when-someone-signs-out), G162, G435). The chart has a value for the readers in line, `server.maxWaitingReads` (G485).
- **More company proxies.** BIcraft signs in on a proxy that asks for Digest or NTLM (`DOMAIN\user`), goes through SOCKS 5 ones (`socks5://`), and the app sets the proxy before any file is open. Kerberos alone is still refused by name
  ([docs/guide/proxy.md](docs/guide/proxy.md), G636). On Kubernetes, the pods the controller makes trust your company's certificates too, and its chart takes `auth.ownerGrants`, which it ignored.
- **More of OData.** `OData.Feed` lists the overloads of a function as one with `FunctionOverloads = false` (the usual form for v3), calls the functions a v3 service binds to its entities, gives records and lists to v4 functions, and follows `OmitValues`. A web address, a feed or a SharePoint site of your company's own servers takes a Windows account (`DOMAIN\user`), without the password being sent
  ([docs/formats/odata.md](docs/formats/odata.md), G69).
- **An embedded report finds its state again after a server restart**: the page, the slicers and the selections of its reader, not the page alone. What a reader does goes in its order, however fast, and a line under a visual reached with the keyboard says how to go inside (G162).
- **A page left open behind a sign-in proxy says that the session ended**, where it said that the server was out of reach, and takes the report off the screen (G436).
- **Five reports to open, copy and show**, first in File › Home: coffee, a city's air, a marathon, a museum's season and a letter to
  shareholders. BIcraft's own visuals lead, each report has a look of its own, and every page has a phone layout.
- **A text box can have smaller words on the phone** (`visual.mobile_format {paragraphs}`).
- **A slicer clicked again answers without reading the table again.** From the second or third choice on, sums, counts and averages come from what the first choices made: on 3 million rows a click on a page of six visuals goes from 16 ms to 7,
  on a card from 2 to 0.1. Distinct counts still read the rows (G960, G810). Readers of a served report share what each one's slicers have found (G730).
- **A picture, a PDF or a contrast check of one page computes that page alone**, no longer the whole report (G776, G1333).
- **Saving no longer has every visual computed again** when the save changes no figure (G1178), and an edit computes again only the calculated columns not yet saved that read what it changes (G1124).
- **Answers sent over HTTP arrive in half the time, for half the memory.** The rows of a query asked of a server, alone or in a batch, are written as they are read: 200,000 rows go from 468 to 206 ms (G31).
- **Measures that compare each product with the others no longer slow down with their square.** A list that depends on the family of the row, or on what the visual shows, goes from 1.9 s to 31 ms for 9,000 products, and the sum of what the better ones sell more from 3.5 s to 6 ms (G805).
- **Periods by day are quicker on long calendars**: a year to date beside 41 years of days goes from 43 to 9 ms (G760). `CALCULATE(DISTINCTCOUNT(Customer[City]), Sales)` by month goes from 163 to 23 ms on a million rows (G492).
- **Several readers of a small report wait half as long** when they ask at the same moment: forty questions at once over 100,000 rows are answered in 27 ms instead of 59 (G836).
- **`dax.clear_cache` waits for nobody**, and empties what is kept for the roles of readers too (G836, G285).
- **Readers held to roles over a live database (DirectQuery) wait for less.** A visual under a role asks the database for its groups in more cases, where every row that the role keeps was read before (G1152, G1116):
  - a role that uses a function or an order of a column: `LEFT(Sales[Channel], 1) = "W"`, `YEAR(…) = 2024`, `CONTAINSSTRING`, `< "n"`;
  - a role on a decimal number, or on a date with a time;
  - a role that keeps more than 10,000 customers, products or other keys: the database looks them up itself;
  - a role on an imported table, beside sales read live;
  - a role that finds the reader's own row in the same table: `Staff[Team] = LOOKUPVALUE(Staff[Team], Staff[Mail], USERPRINCIPALNAME())`.
- **View as uses the aggregation tables** when the role filters them as it filters the table they summarize (G190). A server's readers are still answered from the detail table.
- **Two people who look at a report under one role at different dates** no longer wait for each other, and the role is not worked out again each time they take turns (G640, G1104).
- **A file whose data is compressed as one long piece**, as Power BI Desktop compresses it, answers its first questions sooner: on a synthetic model of 5 million rows written so, thirty first answers take 20 s instead of 34 in all, and a list of the rows past a number 1.2 s instead of 8.5 (G852).
- **What BIcraft knows of a whole column** (its sum, average, median) is kept with the rows that Power Query loaded, so the next session has it at once. `bicraft-cli dax-query`, `run` and `render` keep what they found too (G952).
- **The phone, smoother under the thumb.** A page thrown with the finger glides on until it stops or is touched. The drill icons of the visual you touch are at its foot, large enough for a thumb.
  A slicer of several fields, a single value one slides and a text to look for have their pill and their control in the sheet; several choices change the page once, and the wide button says the first figure of a KPI, a multi-row card or a BIcraft Card too.
  The names under a chart keep only the height they take: the drawing has the rest ([docs/dev/desktop.md](docs/history/desktop.md#on-a-phone-2026-12-30), G1281, G1283, G1293).
- **Several reports in one browser, left open for days.** A page nobody looks at no longer keeps a connection, so that a seventh tab opens like the first. A report saved by somebody else is read again at once in the tabs behind, and unsaved edits whose page went are offered again where the server keeps them
  ([docs/browser.md](docs/browser.md#several-tabs-and-a-page-left-open), G649).
- **The first page sooner in `bicraft-cli view`**, before the others are worked out: 1.0 s instead of 4.5 for a report of 44 pages; a click there no longer waits for them. A page is not drawn again for what another page brings, and one brought nearer is drawn where you look at it alone (G271, G936, G1091).
- **Ranks in a measure** by `RANK` or `ROWNUMBER`, by group or over what is shown, no longer stop on long lists: 100,000 customers over a million rows in 0.05 s, where the visual gave up after 30 s (G1168, G846).
- **Row-by-row measures with functions in them take a half to a thirtieth of the time.** `SUMX`, `AVERAGEX`, `MINX`, `MAXX`, `STDEVX` and `VARX` of an expression that rounds, takes a remainder or a power, subtracts or compares two dates, reads an hour or a year, or takes the lesser of two values: over 5 million rows,
  the hours between two moments by category come in 12 ms instead of 418, `ROUND` in 18 instead of 101, a standard deviation in 18 instead of 133 (G744, G1122).
- **Such a sum under two lists at once** (last year, and the categories up to this one) goes from 0.7 s to 17 ms, and one that reads a text, to date, takes a third or less of the time (G1178).
- **`NETWORKDAYS` with a list of holidays, in each row**: 0.05 to 0.12 s over 3 to 5 million rows, where it took 20 s and more (G925).
- **Tables that a measure makes** are joined, ranked and grouped sooner: a join on texts in half the time, a rank among millions of values or the first rows by a computed amount in half, a key made by `DATE` or `ROUND` in 0.4 to 0.9 of it, a sum over members of a multiple of their sales in 2 ms instead of 40 (G868, G925, G1003).
- **What each member asks of the others** answers over 100,000 members: distinct counts and medians of a sliding stretch, those before it that also sold more, limits on texts, decimal numbers between two limits (G643, G1094).
- **Measures that made a visual wait cell by cell** are computed together: a ratio, a distinct count or decimal numbers under the ten best pairs of a category and a month, `SUMMARIZECOLUMNS` inside a measure, `DATEADD` by a number that each row gives (G923).
- A visual filtered by a measure of two columns it does not show takes a third less time on a million rows (G686).
- **Other, in BIcraft Ring, opens**: a click selects every category it adds up, and its tooltip names the five largest (G1287).
- **The zones of BIcraft Scatter+ are named and coloured by measures** (wells Zone names and Zone colors), and their legend stands on the side you choose; where it does not hold every name, it scrolls (G1301).
- **BIcraft's visuals write the currency, the unit or the percent sign of a measure on their axes and in their short labels** (`$100K`, `1.2M €`, `40%`), and display units no longer turn a percentage into 0.0M (G1220, G117).
- **A heat grid follows its size**: made larger or smaller, its columns, rows and texts share the new room (G1231).
- **Narrow charts**: the value axis of a combo chart is never cut at the left, and in a BIcraft Sankey the name of a middle step stands along its node when it has no room beside it (G1220).
- **The lines of BIcraft's visuals are read from anywhere in their chart**, in Power BI as in BIcraft: BIcraft Line / Area+, also past 3,000 points, and BIcraft Spec show the values nearest to the pointer, with a line and a dot on each.
  Over a page in high contrast the tooltip is white on black (G332).
- **An event on a curve is corrected or removed from its mark** (right-click it), and its table is named in the model's language; the axis can be a level of a hierarchy (G1241).
- **BIcraft Ring takes a second ring and small multiples**: a field in Around splits each part in a ring around the first, one in Small multiples gives a ring for each of its values, with the same colours; a ring of one part has no line across it any more (G1287).
- **BIcraft Scatter+: a trend line for each group**, the cells of its heat map coloured by the average of a measure (well Cell colors), and the names of the points you select, in BIcraft as in Power BI (G115).
- **High contrast tells without colour what only a colour told**: the stretches of a line under a rule, the side beyond a threshold, the steps of a waterfall by category or by rule, and the points a selection leaves out (G312).
- **Logarithmic and reversed axes in BIcraft Scatter+**, each axis apart: the trend line, the zones, the quadrants, the histograms and the heat map follow them, and the points of zero or less are counted under the chart (G1301).
- **BIcraft Gauge / KPI+: one scale for all small multiples**, so that their dials and bars compare (**Gauge** card, Same scale in all small multiples, G118).
- **Scatter charts of any number of points.** Power BI's scatter chart was drawn from its first 1,000 rows, BIcraft Scatter+ from its first 10,000. Up to 10,000 points are now drawn one by one, and past them the chart turns into a heat map of every row by itself:
  each cell says how many points it holds and where, a click selects them all, points far from the others stay points. **Show the points** under the chart, or Format › Drawing, draws up to 100,000 of them, with a warning; past that a sample that keeps the shape and the outliers, the same each time.
  Averages, thresholds, shares and trend lines are those of every point, whatever is drawn. Power BI's own chart shows 3,500 points until it is asked for more, as in Power BI, and says so. In the window, the browser, on a phone, in pictures and PDF
  ([docs/visuals.md](docs/visuals.md#bicraft-scatter), G1403).
- **Tables of millions of rows that were refused show their first rows**: last year's value, a change since last year or a total to date by day, customer and product (0.3 to 0.9 s over 10 million sales, where the table was refused or cut at 145 rows after 4 to 10 s). Through a many-to-many relationship they open in 4.8 s instead of 6.8 (G1176).
- **The first scroll of a long table no longer waits for every row**: 0.01 to 0.26 s over 10 million sales, where it took 0.4 to 5.4. It still does for a table sorted by a value or through a many-to-many relationship (1.8 and 2.4 s). The table opens sooner too with a share, a sum computed row by row or a word told by `IF` beside its columns: 0.5 to 1.3 s instead of 4 to 10 (G1078, G1114). Every row is made when you scroll past the first 8,000, or search.
- A table whose result is too large to be kept scrolls past row 1,000,000 with measures too, and each page costs its own rows, not those before it (G850, G1068).
- `TOPN` by the largest average or distinct count, and the first rows of words told by `IF` or `SWITCH` and of rounded numbers, no longer make every group (G992).
- **More questions of a live database are answered by the database**, where every row came to BIcraft before, or the visual was refused:
  - a filter on a measure and a first N, on SQL Server, ClickHouse, Trino, Db2, BigQuery, Snowflake, Databricks and Amazon Redshift, as on PostgreSQL, MySQL and MariaDB (G10);
  - last year's value by client, and any value moved by a month, a quarter or a year: the database groups by year or month instead of by day (G238);
  - last year's number of clients in the total of several years, the number of combinations of two columns, the average by client, and a field's own Count (Distinct) (G1096);
  - a first N by a value on a column that the visual does not show, whichever the database and the value (G1096);
  - tables related by a date with its time (G10);
  - on MySQL and MariaDB, the number of different clients by a column of another table in one pass: 4 s over three million sales, where it took 32 (G1096);
  - `dax.evaluate`, where the query is one a visual could ask: `SUMMARIZECOLUMNS`, `TOPN` of it, `ROW` (G1005);
  - `SUMX` and its like with a condition on a date, `IF` and `SWITCH` that mix an amount with other numbers, conditions on up to 1,000 texts, two text columns compared, and whole numbers too wide for 64 bits in Snowflake (G141, G585).
  Over three million sales in PostgreSQL, four visuals that were refused at the default limit of a million rows now answer: last year's sales by client in 3.4 s, their growth in a year in 3.6, last year's clients by year in 1.6, the pairs of a store and a product in 2.2.
  In MariaDB, last year's clients answer in 6.3 s and the years of the ten best clients in 4.1, both refused before; the clients by category and year in 13.9 s instead of 49.9 ([the table](docs/dev/directquery-visuals.md#refused-before-answered-now)).
- **SQL over SQLite and DuckDB files** runs `RIGHT`, `FULL` and `NATURAL` joins, named windows, `GROUPS` frames and `EXCLUDE` (G161); over DuckDB, `UNION BY NAME`, `* REPLACE` and `* RENAME`, and a window or a subquery without `AS` has DuckDB's name (G164).
- **The generated columns of DuckDB tables are computed**; their cells were errors. Tables with a VARIANT column, refused before, load (G164).
- **Tables that a measure makes** are joined, ranked and grouped sooner: a join on texts in half the time, a key made by `DATE` or `ROUND` in 0.4 to 0.9 of it, a sum over members of a multiple of their sales in 2 ms instead of 40 (G868, G925, G1003).

### Changed

- **The wheel over a long table or matrix no longer formats it at each frame**: 1,000 rows are drawn in the time of 30 (table of eight columns 19 ms, now 13; matrix 36 ms, now 10; a build that is not optimised) (G1091).
- **In the editor, a page brought nearer is drawn where it is in sight only**, as for a reader: sharp sooner, and in less memory (G1091).
- **One engine computes every figure.** The former one, off since 0.16.0 unless `BICRAFT_BATCH=0` asked for it, is no longer in the programs, and the variable does nothing. The program is 3.3 MB smaller (127.3 → 124.0 MB on Linux). Answers are the same (G1010).
- **The median or a percentile of a large column under a filter comes up to nine times sooner**: over 4 million rows, on four processors, 11 ms instead of 95 on numbers nearly all different, 11 instead of 26 on others (G734).
- **A top N over a table of several columns, ordered by a least, a greatest or a ratio, takes a third to four fifths of its time**: the hundred best of 3 million groups by a ratio in 66 ms instead of 181. Where nearly all the groups tie and a long list of names tells them apart, 107 ms instead of 662 (G1072).
- **The first `MIN` or `MAX` of decimal numbers nearly all different comes up to two fifths sooner**: 135 ms instead of 203, over 4 million rows; the next ones take half the time on such numbers, 5 ms instead of 11 (G804).
- **Amounts stored as decimal numbers take half the memory beside their column** when nearly each row has its own: 4 bytes a row instead of 8 (G1054).
- **Importing several tables one after the other reads each file once**: a table already loaded stays so when another comes or changes, and the rows of a query that sorts, pivots or replaces are kept for the first question instead of being computed a second time (G834).
- **Saving a new model of several large tables reads none of their files again** when the memory allows: the rows the imports read are written, not those of the largest table alone (G838).
- **`DeltaLake.Table` reads the tables it refused**: those with deleted rows kept in their files (deletion vectors), columns mapped by id, columns whose type was widened, and nested columns, given as records and lists (G108).
- **Delta tables load up to 40 times faster**: 4 million rows in 0.07 s instead of 3.6. A filter on a partition, a date or a number opens only the files that can hold its rows, and a preview only the first ones (G108).
- **Text files with several delimiters, fixed positions, white space or quotes anywhere** load two to seven times faster (G108).
- **Large files take a third of the memory to load** when a step asks for the names of the columns (`Table.ColumnNames`) or promotes headers found under a few rows to skip: 40 million cells in 0.46 GB instead of 1.4 to 1.9, a quarter sooner (G490).
- **Many small files put together load about three times faster**: 200 CSV or Parquet files of a `Table.Combine` in 0.14 to 0.18 s instead of 0.45 to 0.57, on four processors (G774).
- **Changing the type of columns read from Parquet, SQLite and DuckDB files is 1.5 to 12 times faster**: a text made a number or a date, a number made a whole one or a text. Four such steps over 2 million rows take 0.12 s instead of 0.31 (G262).
- **A query on SQL Server reads fewer rows.** Merge as its window writes it (left, right, inner, full, left anti), Remove duplicates, Count distinct rows, Keep bottom rows or a range, Remove top rows, Unpivot, Replace a value, an average in Group By,
  and a filter, a sort or the first rows after a Group By are now one statement the server answers; before, BIcraft read every row and did these steps itself. The rows are the same ([what each window sends](docs/formats/data-sources.md#what-each-window-of-the-editor-folds), G660).
- **Times keep their fraction of a second** in visuals, CSV and Excel files, copies and See records: 23:59:59.500 was 23:59:59. Two moments of one second are two points, and a click on one of them, which filtered the page by nothing, filters by it. In a slicer, clicking a
  time of a day already selected no longer takes away another time of that day (G532).
- **Three kinds of export that were refused are written**, past 20,000 combinations of the visual's columns: sorted by two values, sorted by columns that come back to a table whose names are sorted by another column, and tables of so many detailed columns that a measure of other days could not be put beside them (G159, G1114).
- **A PDF says more to a screen reader.** Each chart says its average, trend and other lines, its forecast and its anomalies; a chart with a legend gives its values as a table with a column for each series. Decomposition trees, key influencers and Gantt charts, which were read as loose labels, are told with their values (G604, G315).
- **More links work in a PDF**: buttons and navigators that apply a bookmark, and drillthrough buttons, go to the page they lead to, and what is so dense that it is placed as a picture keeps its links (G532).
- **A PDF exported from the command line or by an agent has its automatic titles in the report's language**: "Total par Région" in a French report, where it was "Total by Région". `--lang` or `ui_language` chooses another (G604).
- The workbook that documents a model has columns as wide as what they hold (G532).

## [0.16.2] - 2027-01-01

### Fixed: figures that were wrong, or shown without a warning

- **A column of merged tables changed by a formula** in Power Query (`Table.TransformColumns` with a function of one's own) could give the formula a blank in place of the table, in the forms that are not compiled (G1044).
- **The first load of a table says what it left blank**, as a refresh does, and both name a column where `1,5` was read as 15, whichever row it is in. A refresh that empties a table says so, with the rows it had (G632, G530, G518).
- **Importing a CSV text or file** reads the encoding and the culture it was written in instead of refusing or taking 5 January for 1 May: the model's culture when it reads as many columns. A column that `NA` or `-` turned into text is told (G632, G530).
- **A text file that starts with `sep=;`** lost its columns past the second, and columns lined up with spaces were cut at their decimal commas (G530). Empty lines, which are rows of blanks, and dates of the solar or lunar calendars, read as those of the year 1404, are told.
- **Units in Hindi and Catalan**: 1.2 million was shown as `1.2 लाख`, which is 120 thousand, and 1.2 billion as `1.2 M`. They have the English letters now (G516).
- An `ORDER BY` in a query of an Access file over texts that BIcraft does not order, or over NaN, could end the reading; it is refused with its reason (G287).
- **The title, the records and the query of a visual filtered by a measure it does not show** are those of the groups on screen. In a matrix with columns or a combo with a legend, a title given by a measure, See records and the performance analyzer's query took other groups than the totals (G1181).
- **`GENERATESERIES` of amounts or dates has a column of amounts or dates**: a sum of the series, divided, had other decimals (G1038).
- **A running sum or a moving average of decimal numbers is the measure's, to the last digit**; `LINESTX`, `GEOMEAN`, `XNPV` and `XIRR` no longer change with the order of the rows (G772).
- **Products of large whole numbers keep their last digits** through more than eight variables read one through another, or a very long one (G286).
- **A calculated column in error no longer empties visuals that do not read it**, when it is the key of an inactive relationship (G742). A theme that shows or hides a table's totals takes effect on that table at once, its error included (G1014).
- **A click on a mark filters by all its rows.** A bar of a histogram, a cell of a dense scatter, a slice or a place that stands for more than a few hundred rows filtered the page by the first ones only. It now filters by every row, up to 100,000,
  in the app, the browser and the exported page's viewer, and See records, Include and Exclude take them all. If the data has changed since the mark was drawn, the click is refused and says so (G547).
- **A visual that adds up what does not add up says so.** BIcraft's own visuals add the rows they receive for a total, a share or a group: with a ratio, an average or a distinct count, that sum is not the measure's total. They now say "Sums that may not be the true total" and name the measure (G117, G1180).
- **Analysis lines stop at the axis ends that a measure gives**, and a window of small multiples lists every series of the visual in its legend, not those of the panels in view (G309, G315).
- **Long identifiers stay apart in the headers of a matrix** of the browser viewer: past 9,007,199,254,740,992, two neighbours were one (G646).
- **See records from a slice, a point, a place or a mark follows the measure it shows**, when the visual has several (G49).
- **`RANKX` in a visual calculation**, over a window of the visual, instead of an empty column (G71, G544).
- A share of all in a value of `SUMMARIZE` is the share of all where the value, or a row around it, filters too: `CALCULATE(DIVIDE(SUM(Sales[Amount]), CALCULATE(SUM(Sales[Amount]), ALL(Town))), Town[Land] = "FR")` by year was 1 in every year, and is 0.857 and 0.424 (G1158).
- The rows of a variable filter by the relationships in use where the variable is defined, as in Power BI, even under a `USERELATIONSHIP` written after it: `VAR q = FILTER(Sales, …) RETURN CALCULATE(CALCULATE(…, q), USERELATIONSHIP(…))` counted the months of the other date (G942).
- Pairs of values as a filter on tables that a bridge relates (a channel and a panel, respondents being in several panels) count a row by one of its pairs, as in Power BI: 2 answers where 4 were shown, and 2 for each panel instead of 3 (G986). More than 4,096 different values on the smaller side are refused in words.
- A table of columns of several tables, a product's name and a tag of its sales, coloured by a measure lists the pairs that exist, as Power BI does; it listed every product with every tag (G986).
- A list or a `UNION` of an amount and a whole number has one type: `MINX({CURRENCY(3), 2}, [Value]) / 7` is 0.2857, not 0.285714, beside a `BLANK()` too (G1057). So has a measure under a calculation item that selects another item: a share taken from an amount keeps its digits past the fourth, in a query, a visual and a visual calculation (G1063).
- A calculated table that is not refreshed yet is computed with the model's measure, not with the one a query defines under the same name, where an aggregation table answers the query too (G596).
- A text that writes a date (`2024-02-29`), given by a measure that gives dates in other rows, is exported to CSV and Excel as that text, not as `2024-02-29 00:00:00` (G611).
- A conditional format of more than 50 rules, in a file made elsewhere, colours its cells, and the dialog shows them all; it coloured nothing, without a word (G1150).
- The totals of a visual filtered by a measure are computed up to 1,000,000 groups kept, instead of 100,000 (G1130).
- The refusals of `SAMEPERIODLASTYEAR` and `DATEADD` over days with holes, of an iterator over true and false, and of `MATCHBY` say what to do (G1150).
- **The same figure over a live database as over the same rows imported** (DirectQuery):
  - The total of a table that keeps the first ten customers and is filtered by a measure too is that of the customers the filter keeps; where the database told the first ones, it could be that of others (G10).
  - A number of different values over dates moved by a day, or by days, is that of the moved dates; where each day has as many rows, it could be that of the dates not moved (G1096).
  - A table of two dimensions filtered by a measure it does not show could lose rows, and a visual by a column of the sales, filtered by year beside a measure that goes by the shipping date, could be empty; both show every row (G1096).
  - Between an imported table and a live one, or two live databases, no "(Blank)" member stands for the rows without a match any more, as Power BI documents it: they count in the total alone. `RELATED` across such a relationship says why it cannot answer (G548).
  - Large amounts keep their last digit, read live and imported alike: past about 900 billion, an average could be -0.0005 instead of -0.0002 (G548).
  - ClickHouse compared a product too large for 64 bits after it had wrapped round to a small number; PostgreSQL held `NaN` for greater than any number inside a row's condition; MariaDB and MySQL sorted the date `0000-00-00` after the blanks; a text key of SQL Server in a binary Turkish collation could miss its match for an `i` (G482, G612, G10).
  - See records and the DAX of the performance analyzer keep `É` and `é` apart in every list of texts, as the visual does (G1210).
  - The same table says the same of its totals live and imported when a measure filters it (G1152).
- A calculated column or table not refreshed yet is computed with the model's measures, not those that a query defines, when aggregation tables answer the query (G596). A visual calculation follows the type of a measure whose calculation item selects another one (G620).
- `table.set_aggregations` warns when an aggregation table is related by a key that no Group by entry maps: its figures may be those of another date than the detail table's (G670).
- Power Query, Replace values in a text column: looking for a number in a null cell gave the null without a word on a table of many rows, where the same step on a small one gives an error; it gives the error on both (G1044).
- Power Query: a column of dates whose first time of day comes far down a CSV, a JSON or a web table is a column of dates and times, and a load says which columns lose their times by a type the query gives them. The times were dropped without a word (G905).
- A text box, a title or a button that shows a measure, on a page with a filter that cannot be read, says that its figure is without that filter, as the visuals beside it do (G1134).
- A `.pbix` saved after one of its parameters changed goes on saying that its rows are older than its model when it is opened again, in the answers and in the status bar, which has a button that refreshes them. It said so only until it was saved (G978).
- SQL over a DuckDB file: an amount among whole numbers keeps its decimals once it is a text, as `CAST(COALESCE(amount, 0) AS VARCHAR)`, which gave `0` for `0.00` (G460).
- SQLite: where BIcraft cannot compute a generated column for one row, that row alone has an error; the whole column had it (G460).
- A total that a table or a matrix draws is read by a screen reader too, and a row of a table is said once, where it was said once for each of its columns (G1206).
- A KPI in a small visual shows its whole value: at 120 x 80 px, `253.46K` read `53.46` (G1087).
- A measure that chooses between numbers of two types gives one type, whichever it takes, as Power BI does: `IF([Units] = 5, 2, [Amount]) / 7` is 0.2857 in every row, card, total and export, where a row that took the whole number showed 0.285714. So for `SWITCH`, `IFERROR`,
  `COALESCE` and `DIVIDE` with a whole number in place of an amount, `SELECTEDVALUE` with another result, `MINX` and `MAXX`, variables, calculation items and visual calculations; an amount beside a decimal number is a decimal number, and keeps its digits past the fourth. `ISINT64` and `ISDOUBLE` answer for them, where they were an error (G656).
- Spark, Hive and Impala: a filter `>` or `>=` on a decimal number kept the values that are no number (`NaN`), which Power Query leaves out, and `= 0`, `<= 0` or `>= 0` could lose the rows that hold minus zero. On Hive a grouping made two groups of the two zeros and could give a wrong largest or smallest value (G1307).

### No saved work is lost

- **What another program saves just before, during or just after a save of BIcraft's is never written over without a word.** A save looked at the file a moment too early, seconds for a large `.pbix`, and noted it a moment too late: what Git, Power BI Desktop, a cloud folder or another BIcraft saved in between was taken for its own, and lost at the next save.
  Now the save is refused and says why, on a project, a `.pbix` and a `model.bim`; a file changed within the same size and time, as on a disk that counts in steps of two seconds, is seen too, and two containers or two users on one volume wait for each other (G1299).
- **After a crash, your edits come beside what others saved since.** Edits of a file that changed meanwhile were listed and could not be recovered; those kept as a whole copy took the place of the others' work, which the next save removed. Both are put together, and what both changed is said (G504).
- **You choose whose version stays** when another program and you changed the same measure or visual: Keep mine or Take theirs in the window, and thing by thing for scripts and agents (`file.take_changes {keep}`); the rest of its changes comes in (G684).
- A report with two pages or visuals whose names a Mac keeps in one folder could not be saved until its files were edited by hand: Analyze › Repair report gives one another name (G840). A report whose groups BIcraft 0.9.0 saved wrongly says so when it is opened (G645).
- A redacted copy of a project is written whole or not at all. A project whose table was renamed no longer asks for a refresh when it is opened again (G1051), and a command that changes nothing no longer asks you to save (G478).

- **More files open as people have them** ([docs/guide/files.md](docs/guide/files.md)). PDF files encrypted without a password to type, and those of TeX whose fonts name no encoding; `.xls` workbooks whose structure alone is protected; web pages saved on the disk, also under the name `.xls`;
  a folder of ZIP archives in one table; a Common Data Model manifest with its patterns, its added rows and its sub-manifests; text files of old programs whose lines end with a carriage return alone (G440, G583, G578, G714, G103, G530).
- **Sheets made for reading.** Two rows of headers are joined into one name, the tables that share a sheet are offered one by one, and `Total` under dates or numbers no longer makes text of the column: the word is told (G582).
- **Tables of a PDF without lines**: rows set wide, texts that go on under themselves in their cell and a row left alone on the next page are kept, and text the page hides is left out. Of 300 tables drawn at random, 281 come out cell for cell instead of 121. The form reads some pages only: `3-7` (G440).
- **SQL over SQLite and DuckDB files** runs `RIGHT`, `FULL` and `NATURAL` joins, named windows, `GROUPS` frames and `EXCLUDE` (G161).
- **Persian, Urdu and Pashto** have their own numbers, dates and names, from CLDR; not compared with Power BI Desktop (G516).

### Added

- **Calculation groups, set to the end by commands.** What a group shows when no item, or several, are selected has its format too, and the model says whether several items show the measure or a blank: `calculation_group.set` and `model.set`, in their forms as for an agent (G592).
- **A calculated table whose new formula loses columns names the visuals that used them**: page, visual and place, before you find them empty (G45).
- **DAX queries take their definitions in any order.** A `TABLE`, a `COLUMN` or a `VAR` may read one written below it, a `MEASURE` may belong to a table of the query, and `DEFINE TABLE Sales = SELECTCOLUMNS(Sales, …)` reads every column of the model's table (G404).
  Functions that call one another are followed deeper than 32 levels (G608).
- **The server and the agents have pages one can read.** [Start a server](docs/server/README.md) in five minutes, then one page for each question: rights, providers, certificates, embedding, Kubernetes, watching it, and
  [every setting](docs/server/settings.md) in one place with what it protects. [Connecting an agent](docs/agents/mcp.md) takes one page instead of four thousand lines, and [every command](docs/agents/commands.md) has its parameters listed one by one, also in the archives (G1335).
- **A refresh of tables larger than the memory, whatever their steps.** A sort, a rank, a pivot, a group by any function, a removal of duplicates or a merge of two large tables no longer has to hold its rows: past a share of the memory they wait on the disk.
  20 million rows go through each of these with 2 GB allowed, in 0.3 to 1.2 GB, with the same rows, order, types and errors. The steps a database does not take are done as its rows come, where the table was read whole first
  ([how](docs/formats/data-sources.md#rows-set-aside-on-the-disk), G50, G855, G1074).
- **A refresh says how far it is**: the table being loaded and the rows read so far, in the app, in the browser, on a terminal and to an agent ([docs/agents/mcp.md](docs/dev/mcp.md#cancelling-ping-and-progress), G50).
- **A warning when a calculated table or column shows a role what it hides elsewhere.** Such values are computed over every row: the analysis of the model now names each one, the roles and the tables concerned ([docs/agents/mcp.md](docs/agents/mcp.md), G566).
- **An icon beside each value.** A wind turbine beside Wind, a sun beside Solar: in 17 of BIcraft's visuals, before or after the name, in its place, over the figure or inside the bar, the part or the bubble; in the legend, on the axis, on cards, in lists and tables too.
  Format › Icons of the values proposes them from the words of your values, in seven languages, and puts none before Apply. The icon follows its value when you sort, filter or refresh. Rules add an arrow or a warning by the figure (`visual.icons`), and the bars of BIcraft Spec and Bullet can be rows of icons, one for so many.
  An icon never hides a text: it goes first where room is short ([docs/visuals.md](docs/visuals.md#an-icon-beside-each-value), G1357). Not opened in Power BI Desktop yet.
- **An image of your own in the charts.** Fill the bars, the parts of a ring or the tiles of a Marimekko with your picture, or lay it behind a visual or a page: PNG, JPEG, WebP or SVG.
  You choose its size, how it repeats (side by side, moved by half like bricks, mirrored so that the edges meet, once), the space between, the turn, and whether it keeps its colours or takes the mark's, so that the legend still speaks.
  A sample in the Format pane follows what you set. Names and figures stand on a plate, high contrast puts the image away, and the report keeps each image once, at most 90 KB, however many visuals use it
  ([docs/visuals.md](docs/visuals.md#an-image-of-your-own), G1355). Not opened in Power BI Desktop yet.
- **Zones coloured by thresholds in BIcraft Scatter+.** Up to four thresholds on each axis, each a value, the average, the median, a percentile or a measure, cut the chart in zones: from bad to good, from pale to strong,
  or one that stands out, each with its name and its share of the points. The points may take the colour of their zone; click a zone's name to select them. Every point stays readable over its zone, light or dark, and a zone is
  told by its name and its lines, not by its colour alone. BIcraft Line / Area+ takes zones too, between two values or two dates. Without the setting both draw as before
  ([docs/visuals.md](docs/visuals.md#bicraft-scatter), G1301). Not opened in Power BI Desktop yet.
- **A served report opens in about a second on a phone.** The server draws the page for you, with your roles, filters and language, and you read and scroll it while the app loads; a touch made meanwhile is answered once the app is there, and nothing moves when it takes over. An embedded report too.
  Measured on a slowed processor and a phone's network, three reports: read after 0.8 to 1.0 s instead of 19 to 20, 0.6 to 0.8 s when opened again instead of 11 to 12; a touch is answered after 8 s instead of 20, 3 instead of 12.
  Every browser gains from the rest: the app is a quarter lighter to download over HTTPS and not asked for again on the next visit ([docs/dev/webui.md](docs/history/webui.md#the-first-page-on-a-phone-2026-12-31), G1309).
- **Any page reads on a phone, without preparing it.** A page without a mobile layout is laid out again by itself in one column: the first figure in large, the small ones side by side, each chart as high as it needs, on the report's own colours. Nothing is written in the file, a layout made by the author is shown in its place, and the page as on the computer is one touch away.
  Touch a visual and it opens over the whole screen: slide a finger along it to read each value in large above the drawing, beside the other line when it has one, show it as a table, drill. The arrow, a swipe from the edge or the browser's back button give the page again where you were.
  Turn the phone and the drawing takes the width, its value at its side ([docs/dev/desktop.md](docs/history/desktop.md#a-page-laid-out-again-for-a-phone-2026-12-30), G1283).
- **A report filtered with the thumb, on a phone.** Under the first figure, a row of pills one slides sideways: each filter in use with its value and a cross, then those you may set. A touch opens a sheet from the foot of the screen, with what fits each filter: month, quarter, year or free dates, a search and pills for names, switches for a few values, a slider for numbers.
  While you choose, the wide button already says the page's first figure ("See 802 K€"), and the page changes when you touch it. A bar under the thumb holds the pages, the filters with how many are in use, and Share. Months under a chart lie flat, one in two or three, instead of standing upright.
  What the author hid or locked stays so ([docs/dev/desktop.md](docs/history/desktop.md#the-filters-under-the-thumb-2026-12-31), G1293).
- **From one report of a server to another, on a phone.** A **Reports** button under the thumb opens a home: the reports you may open and no other, each with when its data was read and a small picture of its page made with your own rights. Pinned ones come first, then the last you opened, and there is a search past seven.
  A touch opens one in the same page. The phone's own back brings you to the home again, and each report opens where you had left it, slicers included. Turning the phone keeps your place in the list. A server where nobody has opened anything yet starts on that home instead of "Nothing open".
  Somebody with other rights is told nothing of your reports, by the list or by the address, and an embedded report never shows it ([docs/dev/desktop.md](docs/history/desktop.md#the-reports-of-a-server-2026-12-31), G1311).
- **A served report read on a phone.** In a window narrower than 600 points nothing is drawn on anything else any more: one bar with the filters, the bookmarks and Fit width, and one menu for the rest (exports, theme, download, who you are, Sign out).
  A page with a mobile layout opens on it by itself; two fingers bring it nearer, a finger moves it, two taps bring it near and back, a swipe turns the page. The filters, the bookmarks and the values of a slicer open in sheets made for a thumb.
  On its side, the phone leaves the page all its height but one line, and turning it keeps the page, what you picked and where you were. In the editor of a window that narrow, the bars no longer overlap either ([docs/dev/desktop.md](docs/history/desktop.md#on-a-phone-2026-12-30), G1281).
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
  ([docs/dev/desktop.md](docs/history/desktop.md#pages-that-turn-by-themselves-2026-12-30)) (G1233).
- **A PostgreSQL, MySQL, MariaDB or SQL Server with a certificate of its own is read from the app.** Its connection takes the file of the authority that signed it, or of the certificate; the certificate and the server's name are checked as before (`ca_file` of `source.credentials`, for the session).
- **A ranking finds its previous period.** Without a previous value, the Ranking card of BIcraft Card offers *Compare with a previous period…*: the measure is made and the places won and lost appear. It is a quick measure too (`previous_period`).
- **Share, on a phone, copies the address of the report**, without any token: whoever opens it signs in first.
- **A report whose groups were saved out of place by BIcraft 0.9.0 or before offers its repair when it is opened.** Nothing changes until you click Repair.
- **A PBIX refreshed by BIcraft remembers what its rows were read by**: saved after a parameter changed and opened again, it still says that its rows are older than its model, until a refresh (G1331).
- **A documentation to read.** [Four doors](docs/README.md): use BIcraft, put it on a server, drive it from an agent or a script, work on its code. The pages for use are short, in plain words, and say what the program does today;
  new ones tell how to [make pictures and PDF files](docs/images-and-pdf.md) and how to read a report [in a browser or on a phone](docs/browser.md). Several pages have a new address (G1335).
- **A relationship whose keys do not match is a warning.** When more than half of the rows of a table find nothing on the other side (customers' numbers related to products'), the model's check says so, with the count and what to do.
  It says too when the cause is a time of day beside a date, which no day of a calendar equals ([docs/agents/mcp.md](docs/agents/mcp.md), G474).
- **Get data has a search box**, over the names of its 89 sources and what they say of themselves, and opens on the source you read last (G468).
- **A PBIX whose files moved is told where they are now.** Change sources loads its tables from the new folder and keeps the rest; if a file is not there, nothing changes. A file not found names the one of a near name in its folder (G510, G602).
- **A .csv export can have its numbers in your window's language** instead of the report's, when the two write them otherwise (G53).

### Data sources met for real

- **Trino, Spark, Hive, Impala and MariaDB were met on real servers**, over TLS: sign-in, tables and views, every type of column, a million rows, and hundreds of queries made at random that give what they give over the rows loaded ([docs/FEATURES.md](docs/FEATURES.md#data-sources-and-connectors)). What they answered otherwise than expected is corrected:
  a grouping over Hive no longer fails when a new column's name has a capital; a query over Spark or Hive that takes too long says so and is stopped on the server; their errors come without pages of a program's stack; times of a named zone (`Europe/Paris`) are read from Trino;
  a database without a table says that the table is not there (G1307).
- **Databricks results over 25 MB load without a setting** on your computer: they come through the workspace's cloud storage, by links that hold a few minutes, without your token. A switch in Get data and Data source settings turns it off; a load that then meets the limit says why, and offers to allow it and start again.
  A server never does it by itself: who runs it decides (`BICRAFT_DATABRICKS_EXTERNAL_LINKS`). `source.load`, `table.import`, `query.preview` and `view.set_direct_query` take `external_links` too (G1308).

### Databases read live (DirectQuery)

- DirectQuery: medians, percentiles and deviations, distinct counts by category or beside other totals, the average of each client, goals related by `TREATAS`, and two fact tables in a model with a relationship that filters both ways no longer
  bring back the rows of the table: the source sends the different values with their number, or the counts themselves. Sixty-seven visuals over ten million sales now bring back
  14 million rows instead of 297 from PostgreSQL, in 122 to 154 s instead of 210, and 43 million instead of 398 from MariaDB, where ten of them had no answer ([the table](docs/dev/directquery-visuals.md)). At the default limit of a million rows, 29 and 31 of them had no answer; 2 and 3 have none now (G1096).
- DirectQuery: a visual that is cancelled, or whose statement passes the command timeout, stops its statement in PostgreSQL, MySQL and MariaDB, instead of leaving it to run and waiting for it; the next question is answered as if nothing had been stopped (G1096).
- DirectQuery: a question describes each table once. Each of its statements asked the database again for the list of its tables and the columns of the one it reads; the visuals of a page now share the answer, on PostgreSQL, Amazon Redshift, Vertica, MySQL, MariaDB and SQL Server.
  The first page of ten visuals over a million sales sends PostgreSQL 34 statements instead of 99, and with 20 ms to the database it comes in 5.1 s instead of 8.8 (G1261).
- **DirectQuery under a role asks the database for the role's rows**, for the readers of a server and under View as, where it read whole tables and filtered them here: for a role that keeps one customer of the twenty thousand of a model of 500,000 sales, 6,208 rows come instead of 523,096. A table too large to be read whole can now be asked under a role.
  The rows are filtered here as before, and the figures are the same. View as says which part of a filter could not be sent (G1116).
- **A visual under a role asks a live database for its groups**, as it does without one, where the role's filters can be written whole: on a value, a list or a text of the table, on any column of a dimension, by the user's name or a value looked up, in several roles, both ways. Over ten million sales, the median visual brings back 9,000 to 28,000 rows,
  by kind of role, where each brought 1.6 to 12 million, and takes 0.8 to 3.2 s where it took 7 to 49 ([the table](docs/dev/directquery-visuals.md#under-a-role)). Exports and slicers too. Elsewhere the rows are read and filtered here as before, and View as says why (G1152).

### Tables by several columns

In what follows the figures are the same; each time is BIcraft's own, before and after, on 4 cores.

- **Every group by several columns, a dimension's among them** (a table of each order with its customer's town, the largest sum by product and day, how many pairs are over a limit, a sum of ratios by group) is made in one reading of the rows: over ten million rows such a table shows its first rows in a third of a second instead of 3 to 6, over a million in 35 ms instead of 280 to 380, in half the memory or less.
  A long answer writes out the rows shown alone. Rows that nothing orders may come in another order than before (G1072).
- **Lists by several columns of one table that nearly every row has alone** (an order and an amount, a customer and a date), their best rows included, are told apart in one reading of the rows, without a sort: the hundred best by a sum, over ten million rows, in 0.2 s instead of 1 to 2 (G980).
- **What each customer asks of the others**: its rank among all of them (`RANKX(ALL(Customer[Id]), [Sales])`), the sum, count, average, least or greatest of the five before it, of all up to it or of those that sold more, however it is written (a variable, `EARLIER`, `TOPN`, `WINDOW`).
  The time grew as the square of the customers, and at a million of them none of these ended within two minutes. Over ten million rows, a rank for each of a million customers takes 0.16 s, the sum of those that sold as much 0.23 s, that of the five before each 1.2 s (G1094).

### Sooner

- **A Scatter+ told to draw each of its 10,000 points** is drawn in 0.07 s instead of 0.19, and answers a filter in 0.03 ([docs/dev/visuals-speed.md](docs/dev/visuals-speed.md), G1361). What a click on a mark selects is kept once, whatever the pieces the mark is drawn in (a bar and its label, a node and its links, a line and its dots): what a visual keeps grows as its points, no faster.
- The app in the browser is a smaller download: 7.7 MB instead of 8.2, with everything it had ([docs/dev/webui.md](docs/history/webui.md#size)).

### Changed

- **How long BIcraft takes, on one page you can read.** [What you wait for](docs/benchmarks.md) to open a report, turn a page, click a slicer, change a formula, save, refresh, and the memory it needs, from 100 thousand to 100 million rows, measured on this version.
  `cargo xtask bench everyday` measures it on your computer, and `cargo xtask bench`, which stopped when the desktop app had not been built, runs again (G431, G1334).
- **A template opens in a tab of its own**, beside the report you had open, which keeps its changes. In a browser, where there is one report at a time, it still takes its place after asking (G510).
- **One question instead of two when a report needs its data.** Files and databases are allowed together, and the question names the folder and lets you choose another. The DAX query view, the Reading view and the page of `bicraft-cli view` lead to the missing rows too,
  or say who can allow them, in plain words (G814, G815, G618).
- **The properties of a measure, a column, a table and a hierarchy open with their values.** What you leave as it is does not change, and an emptied box clears its property (G468).
- **A type changed twice in the Power Query editor** can replace the first instead of converting values already converted (G618).
- **A database's table loaded into a PBIX shows its rows at once**; the next save writes them (G618).
- **A new visual keeps off the others** on a page almost full: it is made smaller when no room of the usual size is left (G510).
- **The Inspiration report opens at once**, in 0.6 s instead of 1.8, and so do the templates that use BIcraft's own visuals (supply chain 0.17 s instead of 0.28). The first BIcraft visual you add in a session comes in 0.03 s instead of 0.13, BIcraft Map in 0.15 instead of 0.4:
  their scripts are compiled when BIcraft is built, no longer when a report first uses them. A macro or an agent that formats visuals in a report of many pages no longer pays for the other pages at each step (G1359).
- **BIcraft's visuals follow a click without a wait, however many the rows.** In Power BI an update now changes the drawing in place instead of making it again: over 10,000 rows a filter shows in 1 to 16 ms, a new size in 1 to 23,
  and a Scatter+ told to draw each of its 10,000 points no longer stops the page for seconds when a filter makes them enter (6.4 s before, 0.05 now); nor does a gauge with a long trend (1.4 s before, 0.02 now).
  Their scripts are half as long to load, and a report still opens without compiling any of them. The icons beside the values and your own images follow in place too. In BIcraft, a long Line / Area+ and a BIcraft Matrix of 10,000 rows are drawn a fifth to a quarter sooner, a KPI over 30,000 days is drawn seven times faster and a ring of 30,000 categories as much. The drawings look the same
  ([docs/dev/visuals-speed.md](docs/dev/visuals-speed.md), G1361). The new packages were not opened in Power BI Desktop yet.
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
- **Habits of the window.** The ribbon folds on a double click on a tab, no longer on a click on the tab shown; a click on any tab shows it again. A refresh that went well says so in the status bar, with *Details* for each table, instead of a window to close. The panes stay in place when the formula bar comes: it stands beside them, on two rows where the room is short. The Filters pane starts folded on a screen of 1366 x 768.
- **A click on a step of BIcraft Waterfall+ among several measures** selects that step alone, as Power BI Desktop does: the other visuals take its category, and nothing for a measure that is not broken down.
- **High contrast draws a black page** under every visual: the page's own picture and colour are left out, so that white bars and lines show.
- **Arabic and Hebrew.** On a visual read from left to right, a text that mixes scripts has its parts in Power BI Desktop's order; on one read from right to left, in its readers'. Numbers of a table read from right to left keep units under units.
- **A file marked read-only is not replaced** by a save on Linux and macOS either: the message proposes Save As.
- **Group By's average is computed by the database** (PostgreSQL, MySQL, MariaDB) instead of reading every row; its fifteenth digit may be the database's.
- **A wall screen goes back to the report's own filters** a minute after the last person touched it.
- The best practice about a thousands separator says nothing of a measure whose format is `0`. Some forty phrases in which the app spoke of itself are gone or shorter, in the seven languages. The app is in one category of the Linux menu, Office. `--ui html` says that its page is removed in 0.17.0.

### Fixed

- **Files of Hadoop with a `%` in their name** are read; they were refused, and another file could be read in their place (G21).
- **PostgreSQL behind a pooler (PgBouncer).** A query could be given the rows of another one that ran at the same moment; it gets its own. BIcraft signs in where the pooler refuses its settings, and a large table no longer waits without end
  for connections that a small pool does not have (G854).
- **On Linux**, zbus (the library that speaks to the desktop, and to screen readers through AccessKit) is at 5.19.3, which corrects RUSTSEC-2026-0752, published on 2027-01-01: such a service could stop answering. We have not seen it happen in BIcraft.
- **A selection that can no longer be seen is said.** A point selected in a chart went on filtering the page after a filter had taken its category away: the other visuals were blank, and nothing said why. A line over the report names the point and clears it (G618).
- **What stops you is said in your language** in more places: undo and redo beside another editor, relationships, properties, locked filters. A failure of a source starts with "the source could not be read", and a server that refuses a page's address says which `--allow-origin` to add (G542, G678, G618).
- **Colours can be changed from the keyboard**, and a screen reader names every part of the picker; the two Cancel buttons of the Power Query editor are told apart, and a greyed query says why (G1119).
- **Small things met by somebody who had only the program**: a file saved without typing `.pbix` is one when the dialog says so, and is in Recent; a refresh that asks for permission is no longer said to have failed; Count says that it counts distinct values (G1345).
- **The count of problems in the status bar** goes once the report changed while the pane is closed, instead of staying as it was (G510).
- **A table that only links two others** (the holders of a bank account) is no longer reported as a many-to-many relationship to repair (G602).
- **A server's readers are told less of what their roles hide, and find no filter their report forbids.** A question refused for want of memory no longer gives them the size of the tables, hidden rows included, nor names them. A drillthrough to another report no longer carries the name of a column hidden from them. A report whose author does not let readers save their filters opens as it was saved, each time, and what the server had kept goes.
  A reader may change a filter on numbers or dates whose only value is hidden from them, which was an error, and their command palette no longer offers what only editors have ([docs/dev/auth.md](docs/dev/auth.md), G1153, G1080, G63, G566, G436).
- **A copy to share keeps less, and says before what it would keep.** Redact a copy takes out the rows a deleted table had left in the file, and Show what would be replaced now lists what the copy would keep too.
  The documentation of a model with its queries redacted shows only their shape: no text, number, name or comment of yours is left in them, where a secret BIcraft did not recognise could stay ([docs/formats/import-sources.md](docs/formats/import-sources.md#fileredact), G876, G882, G104).
- **A row copied from a table's menu starts no formula in a spreadsheet** (G568), **and on a Linux machine of several users, the pages you print are in a folder that only you can open** (G336).
- **Two sources of one query that must not be mixed are refused in two steps as in one**: a public source and an organizational one, or two private ones. Read each in a query of its own, then combine them
  ([docs/formats/data-sources.md](docs/formats/data-sources.md#privacy-levels-and-the-firewall), G69). Sources without a privacy level load as before.
- **A BIcraft Line / Area+ of more than 3,000 points no longer takes the memory of the whole computer.** Its page took gigabytes to draw, until the system ended BIcraft; 10,000 dates in five series are now drawn in a tenth of a second (G1361).
- **A small memory limit ends no program.** Under a limit (`BICRAFT_MEMORY_LIMIT`, or a computer with little memory left), a table joined with itself on a column of many values took ten times what BIcraft said it did, and the system could end the program: the app and the command line now look at what they really hold, as a server did.
  2,000 `UNION`s one in another take 0.2 GB, not 12. What does not fit is refused in words that say what to do, in two or three seconds where it could take 50 (G1089, G1136).
- **A save, a refresh or a calculated table is no longer refused for the questions you asked before it.** Under a small limit it now has the room of what the session kept for the next question; so do the other questions, beside a report's aggregations (G1068, G439).
- **A query's time limit holds while it is checked and while its answer is written.** 9,000 measures given 0.2 s to answer took 4 s to be checked, and 30,000 columns took nine for a limit of 1.5. Writing them is also a third sooner (G1088).
- **On a server, a small `.vpax`, `.pqt`, dataflow or Excel workbook that unpacks into a very large one is refused** before it takes the memory of everybody, as `.pbix` and `model.bim` files were (G568).
- **A Databricks query cancelled just after it starts is cancelled on its warehouse too.** The API gives a statement's name after up to 30 seconds; one cancelled before that went on running, and a warehouse is paid by the time it runs. It is now cancelled as soon as its name comes, and nobody waits for that (G1103).
- **A project saved by two programs at the same moment.** The one that comes second is told that the file changed, as it always should have been, where it could be answered "no such file or folder" about a page. An opening waits for the other's save and reads one save whole, its query tabs and diagram with its model;
  when Git or another program was replacing the files, it reads them again (G684).
- BIcraft's pictures, PDF and live viewer draw settings of Power BI's visuals that they left out: the fill of a gauge, the colours of a waterfall's steps and the colour of a scatter chart's axes; and, in pictures and PDF, the colour of a map's points, or of each value of its legend. The Format pane had them, and the drawing kept the theme's (G1220).
- In a visual identity: a title in a monospaced font no longer runs over the edge of its visual, a value inside a slanted bar stands under the slope instead of across it, and the name and the last value of a line no longer touch (G1265).
- A short answer to a DAX query without `ORDER BY` keeps one order of its rows when memory is short; it could begin with its blank (G1289).
- **Undo past a save of a `.pbix` gives a shared query, a measure, a role, a query group, a function, a culture, a perspective or an annotation back in its place in its list**, in the session and in the file. It came back last, and a redo then found the list in another order (G696).
- One preview of a query sends a web call or a statement to its database once. A call that failed was sent four times, a statement up to twelve (G1239).
- A calculated table can be made over a table of a database whose rows the project keeps; it was refused as if there were none (G978).
- A server writes a redacted copy into its workspace: it made the copy, refused it and deleted it (G624).
- `--local-offset Europe/Paris`: a server's time can be that of a time zone by its name, and so can `TZ` in the container image, which has no zone files. The server, the command line and the app say when `TZ` names no zone (G676).
- After a refresh that failed, a visual without data says so, and says when a file that the refresh reads was not found; it asked to refresh (G1092).
- "The measure … has an error" and the sentences like it are said in German, Spanish, Italian, Dutch, Portuguese, Japanese and Chinese too (G1092).
- A table with a row for every combination that is refused names the measures that have a value where there are no rows, and what to write instead (G1190).
- A pie or a donut of a thousand slices in the HTML page is no longer covered by the lines of its labels, the sets left out of a Venn diagram are counted with their separators, and its rows' names keep apart (G1087). A shape map without a map says all of its sentence (G1086).
- BIcraft Matrix: the value drawn as bars is chosen from a list, in BIcraft and in Power BI, where its name was typed (G1214).
- An undo or a redo past a save of a `.pbix` no longer says that rows are older than the model when it goes back to a model the file was saved with (G978).
- A visual resized on a slow or busy machine keeps its content under the pointer: past a few drawings that took long, the outline moved on while the visual stayed at its old size, for more than half of the
  drag in the worst order tried. It is also laid out again during the drag, its texts at their size, where a drawing of more than a thirtieth of a second was thrown away and the visual only stretched until the button was released (G1275).
- **A Python or R script that is stopped really stops, and starts once.** At its time limit, or when the preview or refresh is cancelled, the script ends with the programs it started, and the command answers at once; it used to wait for
  those programs (15 s and more past a limit of 3 s) and leave them running. A script that ends well no longer waits for a program it left. One preview or refresh starts a script once, where it could start it two or three times: files are written once, a service is called once.
- `query.preview`, `query.export`, `query.step_diff` and the Power Query editor's grid show a `datetimezone` with its offset (`2024-01-31T08:30:00+02:00`) and a `time` without a date (`00:00:00`, where midnight was `1899-12-30`). A loaded table keeps neither, as in Power BI Desktop.
- **Inspiration, a report to take ideas from** (File › New, under Ideas): 43 pages and 161 variants. Each has a title that tells what its data shows ("Rain keeps a third of the riders at home") and, small under it, when to use it. The contents are eight drawings, one for each question: compare, evolution, share, spread, flow, ranking, target, place; and the styles. One page for each of BIcraft's nineteen visuals and of eighteen of Power BI's, and a whole page (figure, shares, columns, line, histogram) in each ready visual identity.
  Each page is a composition in a style of its own: hatched newspaper columns with one in red, slanted poster bars, a comic's dots and hard shadows, bricks, lines of ink, a blueprint, gold on dark green, neon. All of it is made of ordinary settings, which a copied visual keeps.
  The data are six small invented worlds: a bike shop, a football league, a concert hall, a hospital, an island's power, a city's bicycles.
  In English and French, with a phone layout ([its pages](docs/inspiration.md), G1220).
- **A report made from a template is there sooner, the larger the more**: BIcraft builds the packages of its visuals side by side, and a command no longer copies the whole report or reads again the fields of every visual. A template made inside a batch, as an agent does, takes no longer than one made alone (G1220).
- **The page of BIcraft's visuals shows each one telling a story**: a cover of seven together, then for each a large picture and a strip of its other faces ([the page](docs/visuals.md)).
- The labels of a line or ribbon chart, and the names and values of a treemap, are drawn at the size the report gives them; a ribbon chart's take its units and decimals, its axis its font size; a treemap's group its own colour. BIcraft drew them at one size, `1M €` whatever the decimals, in the theme's colours (G1220).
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
  Shortcuts, menus and pinned buttons have the new main logo ([where it changes](docs/history/desktop.md#the-logos-style)).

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
  the page, else their browser, else the new `serve --lang TAG`. A renewed token can turn an open frame to another language ([docs/dev/server-mode.md](docs/dev/server-mode.md#the-readers-language), G1227).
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
with the gestures that are slower, are in [docs/releases/since-0-15-2.md](docs/releases/since-0-15-2.md). Below, what was wrong comes first: a figure may have been read.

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

## Before 0.15.2

What each version gave, in short. The full text, with what each one corrected, is in
[the changelog before 0.16](docs/history/changelog-before-0-16.md). If you still use one of these versions, take the
newest: several could show a wrong figure, and [0.16.0](#0160---2026-12-30) says which.

## [0.15.1] - 2026-12-26

- Corrects wrong figures that 0.15.0 brought: a running total within a condition on the calendar, moving periods of a
  table related many-to-many to the calendar, `FIRSTNONBLANK` and `LASTNONBLANK` over repeated dates.
- Names that macOS takes for one file no longer lose one of the two.

## [0.15.0] - 2026-12-25

- **Wrong figures corrected**, and row filters of model roles applied to tables read live, which ignored them.
- **437 of the 472 DAX functions** are computed, 131 more than before.
- **A [user guide](docs/guide/README.md)** in short pages.
- **Merge** two people's changes to a whole project, with the conflicts marked in the files.
- **Refresh asks** before it reads files of your computer. Changes made by another program come in beside yours.
- A column made from examples, files from many countries, ZIP archives, `.xls` and `.xlsb` workbooks, the named
  ranges of a workbook.
- Behind a company's proxy, and with its own certificates.
- A report can be made with the keyboard alone. A PDF says what its charts show.
- Maps know 7,342 towns. Models in Arabic and Hebrew have their own dates.
- Large tables load, refresh, save and answer faster, in less memory.
- Servers: a second controller can stand by, two editors undo each their own changes, slow readers no longer hold the
  others back.

## [0.14.0] - 2026-12-24

- **Reports read from right to left**, and text boxes that edit Hebrew and Arabic where it is drawn.
- **Three visuals more**: Card, List slicer and Matrix, which read from either side. All of BIcraft's visuals speak
  seven languages, and [a page](docs/visuals.md) lets anyone download them.
- Maps of regions, states and provinces, without any online service.
- The whole app with a screen reader, and embedded reports too. High contrast tells series apart by shape.
- The contrast of a report's colours is checked, and tests can hold pages to a grid.
- Delta Lake tables, files of fixed width, DuckDB 2.0 files, Common Data Model folders.
- **Redact a copy** can show first what it would replace. A fourteenth template, Cash and receivables.
- Files load two to five times faster.

## [0.13.0] - 2026-12-23

- **The window arranged by task**: Home for every day, Modeling for the model, Save and Undo always in sight, a
  Problems pane in every view.
- Hebrew and Arabic drawn as they are read, on pages, in pictures and in PDF files.
- `bicraft-cli view` and the server open the app itself in the browser.
- Files open, load and answer sooner.

## [0.12.1] - 2026-12-23

- The Linux AppImage opens on a minimal system, and names the package that is missing.

## [0.12.0] - 2026-12-23

- **The window in seven languages.**
- **`bicraft-cli merge`**, also for Git, merges by measure and by visual.
- Several visuals formatted at once, and their position typed as numbers.
- Chinese, Japanese, Korean, Thai, Hindi, Arabic and Hebrew text on the pages.
- Servers: model roles for each reader, embed tokens made in the app, export from an embedded report.
- Power Query previews and steps on many rows are faster.

## [0.11.1] - 2026-12-22

- Three corrections of rights on a server, and right answers for some comparisons of texts.

## [0.11.0] - 2026-12-21

- **A Problems pane** that checks the report while you work.
- **Checks and completion in a text editor**, with `bicraft-cli lsp`.
- Aggregation tables answer visuals by themselves.
- Tables and matrices scroll through all their rows.
- Many more visuals over live tables are computed by the database.

## [0.10.0] - 2026-12-18

- **Visuals whose content is too long scroll**: tables, charts, slicers, cards.
- **Right-click menus** where Power BI Desktop has one.
- Ten connectors more, SQL over SQLite and DuckDB files, DuckDB 1.2 to 1.5.
- The window can be drawn with OpenGL, for older graphics cards.

## [0.9.0] - 2026-12-16

- **A report inside another site.**
- **A view for the readers of a server.**
- **An AppImage** for Linux. DuckDB files in Get data. More connectors.
- On macOS the app no longer stops while a file window is open.

## [0.8.0] - 2026-12-15

- BigQuery and other connectors, SQLite files in Get data.
- The Options window. Relationships found when data is loaded.
- New reports take Power BI's current look.

## [0.7.0] - 2026-12-14

- Azure SQL, Synapse and other databases; Access databases, tables of a PDF, R data files; Python and R scripts.
- Servers: encrypted connections, model roles, a read-only mode, exports from the browser.

## [0.6.0] - 2026-12-12

- Access levels and company sign-in on a server, with limits on memory and time.
- IBM Db2, native SQL queries, Snowflake and Databricks in Get data.
- Edit parameters. Hidden date tables made by themselves.

## [0.5.0] - 2026-12-09

- **Portable mode.** Parquet files and databases load sooner.
- Large visuals export whole. Charts drawn closer to Power BI Desktop.

## [0.4.0] - 2026-12-04

- **Report templates**, a **date table** in one step, **documentation** of a model, an icon gallery.
- **Find and replace in DAX**, and translations through a spreadsheet.
- A colour or an icon given once to a value shows in every visual.
- Images in tables. Large workbooks and files read piece by piece.

## [0.3.0] - 2026-12-02

- **PostgreSQL, MySQL and Parquet.**
- **BIcraft on macOS.**
- Exports from a server's viewer. The views at the left edge of the window.

## [0.2.0] - 2026-12-02

- **Large tables**, a Snowflake connector, sign-in with a Microsoft account.
- **Tables read live** (DirectQuery), and privacy levels between sources.
- Drill by the header's icons, and high contrast.

## [0.1.0] - 2026-11-28

- The first public release: reads and writes PBIX, PBIT and PBIP files, edits models and reports, checks DAX, refreshes
  from files, converts between formats, in an app, on the command line and for AI agents.
- Fourteen visuals of its own, and export to PDF and PNG.

[Unreleased]: https://github.com/digorpeptra/BIcraft/compare/v0.16.3...HEAD
[0.16.3]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.16.3
[0.16.2]: https://github.com/digorpeptra/BIcraft/releases/tag/v0.16.2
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
