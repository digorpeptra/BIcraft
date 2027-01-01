# Python and R scripts (`Python.Execute`, `R.Execute`, `crates/scripts`)

Sources: Microsoft Learn, "Run Python scripts in Power BI Desktop"
(learn.microsoft.com/power-bi/connect-data/desktop-python-scripts), "Use Python in Power Query
Editor" (learn.microsoft.com/power-bi/transform-model/desktop-python-in-query-editor), "Run R
scripts in Power BI Desktop" (learn.microsoft.com/power-bi/connect-data/desktop-r-scripts) and
"Use R in Power Query Editor" (learn.microsoft.com/power-bi/transform-model/desktop-r-in-query-editor),
read 2026-12-13; the arities from Desktop 2.159.1231.0's `#shared`
(`crates/mlang/tests/oracle/m_signatures.json`: one or two arguments). Learn has no function
reference page for either. The navigation shape, the exchange and the type rules below are
BIcraft's own; nothing here was compared with Desktop.

Status (G108, 2026-12-13): `Python.Execute` runs with the user's own Python and pandas; `R.Execute`
runs with the user's own R (base R only), built the same way but not run on any machine yet (no
R where it was written: its unit tests cover the exchange, not the wrapper). R itself is GPL and is
only started as an external program; none of its sources was read.

## What a script gets and gives

`Python.Execute(script as text, optional arguments as record)` (and `R.Execute`, the same):

- Each field of `arguments` must be a table; it reaches the script as a data frame (pandas for
  Python, a base R `data.frame`) in a variable named by the field. The step Learn's Query Editor
  pages describe passes the step before as `dataset`: `Python.Execute("…", [dataset = #"Changed
  Type"])`. Another value is an `Expression.Error`.
- The result is a navigation table with a row per data frame the script leaves in its scope,
  inputs included: `Name` (the variable's name, text) and `Value` (the table), read as
  `Source{[Name = "dataset"]}[Value]`. Python lists them in the order the variables were made,
  R in `ls()` order. Other values (numbers, plots, lists) are not returned (Learn: only data
  frames are imported). A data frame's index (pandas) or row names (R) are dropped.
- A script that fails (an exception, a non-zero exit, a missing package) is a `DataSource.Error`
  whose message is the interpreter's error output (Python's traceback from the script on, R's
  `Error in …`), at most 16 KB of it; `try` catches it.

## Types

A column reaches the script with its type: an untyped column takes the kind its values share
(all numbers, all texts, …; all null is text); a column mixing kinds, or holding durations,
binaries, lists, records or tables, is an `Expression.Error` asking for a type first. A
whole-number column holding a fraction travels as numbers.

| M | pandas | R | back to M |
|---|---|---|---|
| `Int64.Type` (and the other whole-number types) | `int64` (`Int64` with nulls) | `numeric` | `Int64.Type` |
| `number`, `Decimal.Type`, `Currency.Type`, … | `float64` (null is `NaN`) | `numeric` | `number` |
| `text` | `object` (`str`, `None`) | `character` | `text` |
| `logical` | `bool` (`boolean` with nulls) | `logical` | `logical` |
| `date` | `datetime64` at midnight | `Date` | `date` |
| `datetime` | `datetime64` | `POSIXct` (UTC) | `datetime` |
| `datetimezone` | `datetime64` in UTC | `POSIXct` (UTC) | `datetimezone` (pandas) / `datetime` (R) |
| `time` | `object` (`datetime.time`) | `character` | `time` (pandas) / `text` (R) |

Coming back, a column takes its type from its pandas dtype or R class: integers are whole
numbers, floats numbers (`NaN` and R's `NA` are null), booleans logicals, date-times date-times
(with an offset when the pandas column has a time zone), `datetime.date` and `datetime.time`
objects dates and times, anything else text (its `str()` or `as.character()`). A column the
script returns under the name of an input column gets that column's type back when every value
fits it: whole numbers that became floats (pandas makes a whole-number column with a missing
value float), dates that became date-times at midnight. Date-times keep 100 ns to a script and from pandas, the microsecond a double holds from R, whose `format`
cuts digits and does not round them: half a microsecond is added before. A `time` keeps the microsecond, all Python's has.

## Exchange

Each run writes to a folder of its own under the system's temporary folder (owner-only on Unix),
removed when the run ends (or, after a crash, by a script run a day later): `script.py` or `script.R` (the script as written), BIcraft's
`wrapper.py` or `wrapper.R` (`crates/scripts/src/`), `inputs.csv` (a record per input: variable,
file) and `in<i>.csv`. The wrapper reads the inputs, runs the script in a scope of its own, and
writes `out/frames.csv` (name, file) and `out/<i>.csv`. Tables are CSV, UTF-8, every field
quoted: a row of column names, a row of kinds (`int`, `float`, `text`, `logical`, `date`,
`datetime`, `datetimezone`, `time`), then the rows. An empty field is null; a text value is
written after a leading `s`, so the empty text differs from null; numbers are written as the
shortest text that reads back as the same double (`NaN`, `Inf`, `-Inf`); logicals `1`, `0`;
dates `2024-01-31`, date-times `2024-01-31T08:30:00.250`, `datetimezone` in UTC with `+00:00`,
times `08:30:00.250` (`crates/scripts/src/exchange.rs`).

## Get data (2026-12-15)

Get data's *Python script* and *R script* entries take the script and the user's allowance: the
entry says the script runs on this computer in the user's own interpreter with their rights, and
Connect stays off until the check box *Run this script in my Python (R) interpreter* is ticked.
Connect then runs `source.navigate {kind: python | r, script, allow_connectors: ["python" | "r"]}`,
which runs the script once and lists the data frames it leaves (kind `Table`), each with the query

```m
let
    Source = Python.Execute("import pandas as pd#(lf)sales = pd.DataFrame(…)"),
    sales = Source{[Name="sales"]}[Value]
in
    sales
```

Previews and Load pass the same `allow_connectors`, so each runs the script again, once (*Running*). Without the
allowance `source.navigate` refuses before anything runs; readers and server mode are refused too.
The step names are BIcraft's choice, not compared with Desktop.

## Running

- **Consent.** A script runs only in an evaluation whose caller names its family in
  `allow_connectors`: `["python"]` or `["r"]` (`query.preview`, `model.refresh`, `query.export`,
  … and their MCP tools and CLI flags). Unlike the database and web connectors, the families a
  query calls are never worked out for the caller: the Power Query editor and DirectQuery
  previews, which allow those on their own, never allow a script. Without it the step is
  `Error::ExternalSource`, whose message names the family to allow. Server mode (`bicraft-cli
  serve`) refuses both families, whatever the network setting.
- **Interpreter.** BIcraft ships none. The home directory in `BICRAFT_PYTHON_HOME` (the folder of
  `python.exe`, or one holding `bin/python3`) or `BICRAFT_R_HOME` (the folder holding
  `bin/Rscript`, or `bin/x64/Rscript.exe`), as Desktop's Python and R scripting options name one;
  else `python` (Windows) or `python3`, and `Rscript`, as the PATH finds them. Python needs
  pandas (Learn); matplotlib's backend is set to `Agg` so no window opens. A home without an
  interpreter, or none on the PATH, is an error saying so.
- **Once.** A command starts a script once for the same text and the same input tables, however
  many of its evaluations read it (a preview reads the rows, then the rows with their nested values
  named, then the reasons of an error; a refresh reads each table), and two tables whose queries hold
  the same script share the run. What it left is read again from its folder, which stays until the
  command ends; a script that failed or was stopped is not started again either. The clock functions
  read one time for a whole preview, so the tables a script is given do not change between its
  evaluations. The next command starts the script again.
- **Limits.** A script runs at most 30 minutes (Learn's limit), and never past the evaluation's
  own deadline (`timeout_ms`) nor the command's end (a cancelled preview or refresh); then it is
  stopped with the programs it started and the step fails with a limit error.
- **Stopping** (`crates/scripts/src/process.rs`). On Linux and macOS the interpreter leads a process
  group of its own, killed whole. As that group no longer hears the Ctrl+C typed at `bicraft-cli`,
  a small `/bin/sh` waits beside it and kills it when BIcraft ends, however it ends. On Windows
  the interpreter is put in a job object, which the system ends whole, when the script is stopped or when BIcraft ends; `taskkill /T`
  also kills what is below the interpreter. On Linux and macOS, a program that left the group on purpose
  (`setsid`) goes on.
- **Output.** Nobody waits for the output to close: a program the script left may hold it. A script that
  ended is answered at once and the program it left goes on; only the error output of a failed
  script is waited for, half a second at most.
- **Caps.** The data frames read back are capped by the evaluation's row and byte limits. The
  script's standard output is read and dropped (its first megabyte), its error output kept (its
  first 16 KB).
- **Privacy.** The tables a script gets are not checked by the privacy firewall (Learn asks for
  Public sources in the Query Editor; BIcraft does not check that yet).
