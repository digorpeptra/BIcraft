# Checks and completion in your text editor

`bicraft-cli lsp` gives a text editor what the app knows, while you edit the files of a project (`.pbip`): errors at their place, completion,
explanations, renames. It works with any editor that speaks the Language Server Protocol.

- [Set it up](#set-it-up)
- [Which files](#which-files)
- [What you get](#what-you-get)
- [Safety](#safety)
- [Limits](#limits)

## Set it up

It needs no settings: tell the editor to run `bicraft-cli lsp` for these files, with the full path when it is not on your `PATH`.

**VS Code**, with an extension that starts a language server for file patterns; the names of the keys depend on the extension:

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

**Neovim** 0.11 or later:

```lua
vim.filetype.add({ extension = { dax = "dax", tmdl = "tmdl", bim = "bim", pq = "powerquery", m = "powerquery" } })
vim.lsp.config("bicraft", {
  cmd = { "bicraft-cli", "lsp" },
  filetypes = { "dax", "powerquery", "tmdl", "bim" },
  root_markers = { ".pbip", ".git" },
})
vim.lsp.enable("bicraft")
```

**Helix**, in `languages.toml`; repeat the second block for `tmdl`, `powerquery` (`m`, `pq`, `pqm`) and `bim`:

```toml
[language-server.bicraft]
command = "bicraft-cli"
args = ["lsp"]

[[language]]
name = "dax"
scope = "source.dax"
file-types = ["dax"]
language-servers = ["bicraft"]
```

## Which files

| Files | Hold |
|---|---|
| `*.tmdl` in a `.SemanticModel/definition/` folder | the model, with its DAX and its queries |
| `*.dax` | a query or an expression |
| `*.m`, `*.pq`, `*.pqm` | a Power Query expression |
| `model.bim` | a model in one file |

The model is the one of the project around the file, with what you have typed and not saved yet. For files outside any project, name one:

```sh
bicraft-cli lsp --model Sales.pbip
```

After a `git checkout`, the files are read again by themselves if your editor reports changes; otherwise at your next save.

## What you get

- **Errors** in DAX, in queries and in the TMDL itself, at the exact place, in every open file of the project after each change.
- **Completion** of tables, columns, measures, functions and the steps of a query.
- **Hover and signatures**: what a function expects, a measure's formula, a column's type.
- **Go to definition and references** of a table, a column, a measure or a function.
- **Rename**, everywhere it is used: formulas, relationships, hierarchies, sort orders. A parameter of a function is renamed within it,
  with its line in the comment above. A rename that would break something is refused,
  not half done. A file that is not open in the editor changes too: look at the edit before you save.
- **Quick fixes** for a sort-by loop and for two active relationships between the same tables.
- **Formatting** of DAX, queries and TMDL files. It changes the layout only, and leaves a file it cannot read as it is.

## Safety

It writes no file: the editor applies the changes. It reads the project's model only, and opens no network connection.

## Limits

- In a `model.bim`: errors only, no completion, rename nor formatting.
- Measures written in the report itself are not followed.
- The rules of the report are not checked: use [the tests](ci-tests.md).

How each answer is found: [the note for developers](../dev/lsp.md).
