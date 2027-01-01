# Language server

`bicraft-cli lsp` runs a Language Server Protocol server on stdio (JSON-RPC 2.0 with
`Content-Length` framing). Any editor that speaks the protocol gets BIcraft's checks while it edits
the text files of a Power BI project, before the project is opened anywhere: the problems the app
shows in its formula bar, its Advanced editor and its TMDL view, at the same places, with
completion, hover, signature help, go to definition, references, rename, document symbols, quick
fixes and formatting. The code is the crate `crates/lsp` (`bicraft-lsp`, layer 6 beside the MCP
server).

```sh
bicraft-cli lsp                     # the model of each file: the project around it
bicraft-cli lsp --model Sales.pbip  # the model of files outside any *.SemanticModel folder
```

Logs go to stderr; stdout carries only the protocol. The process exits with 0 after `shutdown`
then `exit`, with 1 when the client exits without `shutdown`.

## Files and the model

| Files | Language | Checked by |
|---|---|---|
| `*.tmdl` in a `*.SemanticModel/definition/` folder | TMDL with DAX in measures, columns and calculated tables, and M in partitions and shared expressions | `tmdl.check` (the TMDL view's Problems): the file is read as a script of its objects and merged into the model; `m.validate` on each M expression |
| `*.dax` | a DAX query (`DEFINE` / `EVALUATE`) or a DAX expression | `dax.validate_query` or `dax.validate` (the DAX binder) |
| `*.m`, `*.pq`, `*.pqm` | a Power Query (M) expression | `m.validate` |
| `model.bim` (`*.bim`) | TMSL, read in place of the saved file | the TMSL reader (where the text breaks) |

The model of a file is the `*.SemanticModel` folder that holds it. A file outside any takes the
model `--model` names (a `*.SemanticModel` folder, a `model.bim`, a `.pbip` file or a project
folder), else the project found by walking up from the file, at most eight folders and never
past the editor's workspace folders when it gave any. A TMDL model is read from its
`definition/` files with every open TMDL buffer in place of its saved file, so an unsaved change
to a measure is seen at once by the `.dax` files that use it, and by the other TMDL files. A
`model.bim` model is read from the open `model.bim` buffer in the same way, so the diagnostics,
completion and hover of the `.dax` files follow it. A buffer that does not read gets the error at
its place, and the other files keep the model last read; once it is closed, the saved file is read.
A `.bim` file that is not the model of the project around it is a model of its own.

After each change the diagnostics of every open file of that project are published again. A TMDL
buffer that keeps the model from being read gets the error at its line, and the files check
against the saved model meanwhile.

Files changed outside the editor (a `git checkout`, another program saving the model) are read
again when the client reports them (`workspace/didChangeWatchedFiles`): the project they belong to
is read again from disk, its open buffers still in place, and its open files checked again. When
the client lets servers register for such reports, the server asks, after `initialized`, to be
told of changes to `*.tmdl` and `*.bim` files (`client/registerCapability`, the one request it
sends); otherwise the client's own file watching settings decide. A saved file the editor did
not open is read again the same way.

## What it answers

- **Diagnostics** with their exact ranges (positions in UTF-16 code units, as the protocol
  counts them): DAX errors and warnings with their codes (`unknown-column`, ...), TMDL syntax
  errors, unknown `ref` tables and the objects a file cannot be merged with, M syntax errors and
  undefined names. `model.tmdl` and `database.tmdl` are checked for their syntax and for reading
  the whole model with them; the other TMDL files also for everything `tmdl.check` finds, and the
  M of their partitions' `source` and shared expressions for what `m.validate` finds.
- **M inside TMDL files**: an M partition's `source` and a shared expression (`expression Name =
  …`) are read as the TMDL reader reads them, on the entry's line or indented on the lines below
  it or between ``` fences, and checked, completed, explained and given signature help as a `.m`
  file is, the positions mapped back to the file's lines and columns. A partition's table is in
  scope for its columns inside `[ ]`.
- **Completion**: in DAX (`.dax` files and the DAX of TMDL files), the formula bar's suggestions: tables,
  `'Table'[Column]`, `[Measure]`, the DAX functions, the model's user-defined functions (and those
  the query defines) and keywords; after `Sales[`, the table's
  columns and measures. In M, the Advanced editor's: library functions and constants, keywords,
  the query's steps, the model's queries and the columns in scope inside `[ ]`.
- **Hover**: a DAX function's signature and description, a user-defined function's with its doc
  comment; a table's size; a column's type (and
  its expression, for a calculated column); a measure's table, format string and expression. In
  M, `m.hover`: a function's signature and description, a constant, keyword, step, query or
  column.
- **Signature help**: the DAX or M call at the cursor, the parameter being typed highlighted.
- **DAX inside TMDL files**: completion, hover, signature help and go to definition read the whole
  expression the cursor is in (a measure, a calculated column or table, a row filter, a
  calculation item, a format string, detail rows or KPI expression, a function), over all its
  lines, with its table as the home table; elsewhere in the file, the cursor's line.
- **Go to definition**: a table, column, measure or user-defined function named in a `.dax` file or in a TMDL file's DAX
  jumps to its declaration line in its TMDL file, across the project's files (open buffers
  included); in a `model.bim` model, to the line of its `name` in `model.bim`.
- **References**: every place a table, column or measure is used in the project's DAX: the
  expressions of its TMDL files (open buffers in place of their saved files) and its open `.dax`
  files (a query's `DEFINE` items and `EVALUATE` statements), from a name in DAX or from a TMDL
  declaration's line. They are found as `model.usage` and the renames find them: each name
  resolved in the model with its expression's home table and row context, so `[Total]` in a string
  or a comment, a variable or another table's column of the same name is not one. With
  `includeDeclaration`, the declaration's line too.
- **Rename** of a table, column or measure, from any reference in DAX or from its TMDL
  declaration's line: one workspace edit over the project's TMDL files and open `.dax` files.
  The engine's rename (`table.rename`, `column.rename`, `measure.rename`) runs first on a copy of
  the model, so a name it refuses (one already taken, one it cannot hold) is refused with its
  message. The edit rewrites what that rename rewrites, where the files write it: every DAX
  reference (the DAX rename's own replacements, quoting the new name as DAX needs), the
  declaration and the TMDL entries that name the object (`ref table`, relationships' columns,
  `sortByColumn`, hierarchy levels, row filters' tables, perspectives), quoted as TMDL needs. The
  TMDL files so edited are read back and must give what the engine's rename gives (names, DAX,
  sort-by columns, relationships, row filters); where they would not, the rename is refused with a
  message rather than left half done. The open `.dax` files' queries are rewritten whole, the
  parameters and bodies of their `DEFINE FUNCTION`s included. A `model.bim` model cannot be
  renamed here.
- **User-defined functions**: references and rename work on the model's functions as on its other
  objects, from a call or from the TMDL declaration's line (`function.rename` runs first on a copy
  of the model). In a query, a function its `DEFINE FUNCTION` declares hides the model's of the same
  name: its definition, references and rename stay in that file. A new name the query already uses
  for a function is refused. Report-level measures, which live in the report, are not followed.
- **Document symbols**: a TMDL file's tables with their columns, measures, hierarchies and
  partitions, its shared expressions, functions and roles, each over all its lines; a `.m` file's
  queries (a section document's `shared` members) and `let` steps; a `.dax` query's `DEFINE`
  items.
- **Quick fixes** (code actions) in a TMDL file: the fixes `model.analyze` offers for its model
  rules' findings, on the entry the finding is about: a column in a sort-by cycle loses its
  `sortByColumn` line (the engine's `column.set` with `sort_by_column: null`), the second active
  relationship between two tables gets `isActive: false` (`relationship.set` with `active:
  false`). The file so edited is read back with the project's other files and must give what the
  engine's command gives, else the fix is not offered.
- **Formatting**: `.dax` files by `dax.format` (query style), `.m` files by `m.format`, TMDL
  files as below.

## Formatting a TMDL file

A TMDL file is laid out as BIcraft's model writer lays a model out: one tab per level, the blank
lines it puts between objects (none between a role's members or inside property blocks such as
`source` or `translations`), `key: value` and `name = expression` spacing, no trailing spaces,
a blank line at the end. The DAX of its expressions is laid out by `dax.format`, its M by
`m.format`, each written on its entry's line, below it or between ``` fences as the writer does; a
fenced expression stays fenced. The formatter rebuilds the file from its own lines, not from a
model: names, values, `///` descriptions (also those no entry takes), annotations, unknown
properties, property order, object order, the byte-order mark and the line ending stay. An
expression the DAX or M formatter cannot read (and a user-defined function's `(params) => body`)
is kept as written. The result is read back and must give the same entries as the file, so the
same model, apart from the layout of the expressions; when it would not, and when the file does
not parse, no edit is returned and the reason is written to the log (stderr). Formatting a file
twice changes nothing the second time, and a file BIcraft saved changes only where its DAX or M is
laid out differently.

## Setup

The server needs no settings. Point the editor at `bicraft-cli lsp` for the kinds of file above;
use the full path of the binary if `bicraft-cli` is not on `PATH`.

**VS Code** (or any editor with a generic language client extension): with an extension that
starts a language server for given file patterns, declare one server:

```json
{
  "command": "bicraft-cli",
  "args": ["lsp"],
  "filetypes": ["dax", "powerquery", "tmdl", "bim"],
  "documentSelector": [
    { "pattern": "**/*.dax" },
    { "pattern": "**/*.{m,pq,pqm}" },
    { "pattern": "**/*.tmdl" },
    { "pattern": "**/model.bim" }
  ]
}
```

The exact keys depend on the extension; what matters is the command, its argument and the file
patterns.

**Neovim** (0.11 or later, built-in client):

```lua
vim.filetype.add({ extension = { dax = "dax", tmdl = "tmdl", bim = "bim", pq = "powerquery", m = "powerquery" } })
vim.lsp.config("bicraft", {
  cmd = { "bicraft-cli", "lsp" },
  filetypes = { "dax", "powerquery", "tmdl", "bim" },
  root_markers = { ".pbip", ".git" },
})
vim.lsp.enable("bicraft")
```

**Helix** (`languages.toml`):

```toml
[language-server.bicraft]
command = "bicraft-cli"
args = ["lsp"]

[[language]]
name = "dax"
scope = "source.dax"
file-types = ["dax"]
language-servers = ["bicraft"]

[[language]]
name = "tmdl"
scope = "source.tmdl"
file-types = ["tmdl"]
language-servers = ["bicraft"]

[[language]]
name = "powerquery"
scope = "source.powerquery"
file-types = ["m", "pq", "pqm"]
language-servers = ["bicraft"]

[[language]]
name = "bim"
scope = "source.bim"
file-types = ["bim"]
language-servers = ["bicraft"]
```

## Safety

- It reads only the model folder of the files the client opens (its `definition/` files or its
  `model.bim`) and the folder listings walked to find it; an opened file's text comes from the
  client, never from disk. It writes no file (a rename is an edit the editor applies) and opens no
  network connection.
- Messages are capped: a header line at 8 KiB, a body at 64 MiB. A message without a usable
  `Content-Length`, or with a longer body, is skipped with a line on stderr; a body that is not
  JSON gets the protocol's parse error; a request before `initialize` gets "not initialized".
  Positions past a line's or the text's end are clamped. The reading of messages is in the
  crate's fuzz smoke test (`crates/lsp/tests/fuzz_smoke.rs`).

## Limits

- Quick fixes cover the fixes of `model.analyze`'s model rules that are written in one entry (a
  sort-by cycle, two active relationships); report rules need a report, which the server does not
  read.
- Rename and quick fixes need a TMDL model. In a `model.bim` model, references are those of the
  open `.dax` files and, with the declaration, its line in `model.bim`; the `model.bim` file itself
  gets diagnostics only (no completion, hover or formatting of the JSON).
- The parameters of a user-defined function have no references or rename here
  (`function.references` and `function.rename_parameter` do it).
- TMDL formatting does not lay out the DAX of a user-defined function.
- Without a client that reports changed files (`workspace/didChangeWatchedFiles`), changes to the
  model's files made outside the editor are read at the next save of an open file of that
  project.
