# Language server

`bicraft-cli lsp` runs a Language Server Protocol server on stdio (JSON-RPC 2.0 with
`Content-Length` framing). Any editor that speaks the protocol gets BIcraft's checks while it edits
the text files of a Power BI project, before the project is opened anywhere: the problems the app
shows in its formula bar, its Advanced editor and its TMDL view, at the same places, with
completion, hover, signature help, go to definition and formatting. The code is the crate
`crates/lsp` (`bicraft-lsp`, layer 6 beside the MCP server).

```sh
bicraft-cli lsp                     # the model of each file: the project around it
bicraft-cli lsp --model Sales.pbip  # the model of files outside any *.SemanticModel folder
```

Logs go to stderr; stdout carries only the protocol. The process exits with 0 after `shutdown`
then `exit`, with 1 when the client exits without `shutdown`.

## Files and the model

| Files | Language | Checked by |
|---|---|---|
| `*.tmdl` in a `*.SemanticModel/definition/` folder | TMDL with DAX in measures, columns and calculated tables | `tmdl.check` (the TMDL view's Problems): the file is read as a script of its objects and merged into the model |
| `*.dax` | a DAX query (`DEFINE` / `EVALUATE`) or a DAX expression | `dax.validate_query` or `dax.validate` (the DAX binder) |
| `*.m`, `*.pq`, `*.pqm` | a Power Query (M) expression | `m.validate` |

The model of a file is the `*.SemanticModel` folder that holds it. A file outside any takes the
model `--model` names (a `*.SemanticModel` folder, a `model.bim`, a `.pbip` file or a project
folder), else the project found by walking up from the file, at most eight folders and never
past the editor's workspace folders when it gave any. A TMDL model is read from its
`definition/` files with every open TMDL buffer in place of its saved file, so an unsaved change
to a measure is seen at once by the `.dax` files that use it, and by the other TMDL files. A
`model.bim` model is read as saved.

After each change the diagnostics of every open file of that project are published again. A TMDL
buffer that keeps the model from being read gets the error at its line, and the files check
against the saved model meanwhile.

## What it answers

- **Diagnostics** with their exact ranges (positions in UTF-16 code units, as the protocol
  counts them): DAX errors and warnings with their codes (`unknown-column`, ...), TMDL syntax
  errors, unknown `ref` tables and the objects a file cannot be merged with, M syntax errors and
  undefined names. `model.tmdl` and `database.tmdl` are checked for their syntax and for reading
  the whole model with them; the other TMDL files also for everything `tmdl.check` finds.
- **Completion**: in DAX (`.dax` files and TMDL lines), the formula bar's suggestions: tables,
  `'Table'[Column]`, `[Measure]`, the DAX functions and keywords; after `Sales[`, the table's
  columns and measures. In M, the Advanced editor's: library functions and constants, keywords,
  the query's steps, the model's queries and the columns in scope inside `[ ]`.
- **Hover**: a DAX function's signature and description; a table's size; a column's type (and
  its expression, for a calculated column); a measure's table, format string and expression. In
  M, `m.hover`: a function's signature and description, a constant, keyword, step, query or
  column.
- **Signature help**: the DAX or M call at the cursor, the parameter being typed highlighted.
- **Go to definition**: a table, column or measure named in a `.dax` file or in a TMDL file's DAX
  jumps to its declaration line in its TMDL file, across the project's files (open buffers
  included).
- **Formatting**: `.dax` files by `dax.format` (query style), `.m` files by `m.format`. TMDL
  files have no formatter here: BIcraft lays them out when it saves a model, and the request
  answers with an error saying so.

## Setup

The server needs no settings. Point the editor at `bicraft-cli lsp` for the three kinds of file;
use the full path of the binary if `bicraft-cli` is not on `PATH`.

**VS Code** (or any editor with a generic language client extension): with an extension that
starts a language server for given file patterns, declare one server:

```json
{
  "command": "bicraft-cli",
  "args": ["lsp"],
  "filetypes": ["dax", "powerquery", "tmdl"],
  "documentSelector": [
    { "pattern": "**/*.dax" },
    { "pattern": "**/*.{m,pq,pqm}" },
    { "pattern": "**/*.tmdl" }
  ]
}
```

The exact keys depend on the extension; what matters is the command, its argument and the file
patterns.

**Neovim** (0.11 or later, built-in client):

```lua
vim.filetype.add({ extension = { dax = "dax", tmdl = "tmdl", pq = "powerquery", m = "powerquery" } })
vim.lsp.config("bicraft", {
  cmd = { "bicraft-cli", "lsp" },
  filetypes = { "dax", "powerquery", "tmdl" },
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
```

## Safety

- It reads only the model folder of the files the client opens (its `definition/` files or its
  `model.bim`) and the folder listings walked to find it; an opened file's text comes from the
  client, never from disk. It writes no file and opens no network connection.
- Messages are capped: a header line at 8 KiB, a body at 64 MiB. A message without a usable
  `Content-Length`, or with a longer body, is skipped with a line on stderr; a body that is not
  JSON gets the protocol's parse error; a request before `initialize` gets "not initialized".
  Positions past a line's or the text's end are clamped. The reading of messages is in the
  crate's fuzz smoke test (`crates/lsp/tests/fuzz_smoke.rs`).

## Limits

- No completion, hover or diagnostics for the M of a TMDL file's partitions and shared
  expressions (open the query as a `.m` file to check it); DAX completion in a TMDL file reads
  the cursor's line only, so a DAX expression's earlier lines do not inform it.
- No TMDL formatting (above), no rename, references, document symbols or code actions.
- A `model.bim` model does not follow unsaved edits, and go to definition needs a TMDL model.
- Changes to the model's files made outside the editor are read at the next save of an open
  file of that project.
