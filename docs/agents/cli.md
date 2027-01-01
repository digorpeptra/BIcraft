# The command line

`bicraft-cli` reads, checks, converts and edits Power BI files from a terminal or a script, and
starts BIcraft's servers. `bicraft-cli help` lists every subcommand with its options and an example;
`bicraft-cli SUBCOMMAND --help` (or `bicraft-cli help SUBCOMMAND`) tells of one, and
`bicraft-cli version` gives the version and the commit it was built from. This page holds what
they share: exit codes, where output goes, how options are read, and shell completions. What the
engine's commands do is in [every command](commands.md).

Three checks need no report open in the app: `bicraft-cli validate-dax-query` for a query, `bicraft-cli validate-m` for a Power Query
formula, `bicraft-cli validate-model` for a whole model. `bicraft-cli redact` makes a copy to join to a bug report, without queries and
credentials; `--data` also takes out the stored texts, `--texts` the texts the report shows and `--pictures` its pictures. Read what it lists
before you send it. `bicraft-cli licenses` prints the notices.

## Exit codes

These codes are stable; scripts may rely on them.

| Code | Meaning |
|---|---|
| 0 | Done; or what was checked is valid. |
| 1 | What was checked is not valid, or the work failed: a finding, a conflict, a refused edit, a failed conversion. |
| 2 | Nothing was done: wrong arguments, or a file that cannot be read. |
| 3 | `serve` and `controller` only: the shutdown cut requests or dropped unsaved changes ([web-deployment.md](../server/web-deployment.md#stopping-and-updating)). |
| 4 | `controller --lease` only: another controller took the lease; started again, it stands by ([web-deployment.md](../server/controller.md#two-controllers)). |
| 130 | `view`: stopped by Ctrl+C, once what the report shows was kept for its next opening (a second at the most). `refresh`, `convert`, `run`, `import`, `merge`, `redact`, `render`, `export-pdf`, `new-project`, `test` and `vpax`: stopped by Ctrl+C; the files are as they were before the write that was stopped. `serve` and `controller`: a second Ctrl+C ended them at once. |

Where a subcommand draws the line between them:

| Subcommand | 1 | 2 |
|---|---|---|
| `validate-dax`, `validate-dax-query`, `validate-m`, `validate-model`, `validate-report` | not valid | wrong arguments, unreadable file, a `--table` the model does not have |
| `analyze` | a rule of severity error fired | wrong arguments, unreadable file, a `--rule-id` no loaded rule has |
| `unused` | something is unused; with `--remove`, the edit or the save failed | wrong arguments, unreadable file |
| `test` | a test failed ([ci-tests.md](ci-tests.md#what-it-answers)) | wrong arguments, invalid test file, unreadable project |
| `diff` | the files differ, with `--exit-code` only | wrong arguments, unreadable file |
| `merge`, `merge-driver` | conflicts are left, or the merged model or report has an error neither side had ([diff.md](../dev/diff.md#merging-branches)) | wrong arguments, a version that cannot be read, a file that is not merged by object |
| `import` | nothing was imported because of a conflict, or the save failed; with `--dry-run`, it would not apply | wrong arguments, unreadable file, an object the source does not have |
| `env check` | the profile leaves gaps | wrong arguments, unreadable file or profile |
| `sources rebase`, `env apply` | the edit or the save failed | wrong arguments, unreadable file or profile |
| `run` | a command failed (an unknown one too) | wrong arguments, `--open` or `--file` cannot be read |
| `dax-query` | the query failed | wrong arguments, unreadable file |
| `convert`, `redact`, `visual` | any failure but wrong arguments, an unreadable input included | wrong arguments |
| `refresh`, `vpax` | the refresh or the export failed | wrong arguments, unreadable file |
| `render` | a visual has no data, with `--fail-on-empty` only | any other failure |
| `ui` | the app refused the request | wrong arguments, the app does not answer |
| `setup`, `setup doctor` | blocked or not confirmed; not healthy ([mcp.md](mcp.md)) | wrong arguments, a write failed |
| `lsp` | the client left without the protocol's `shutdown` | wrong arguments |

The other subcommands give 0 or 2.

## Output

- **Answers go to standard output, everything else to standard error**, each message on a line that
  starts with `bicraft: `. A run that ends with 2 writes nothing on standard output.
- **JSON stays JSON.** Where the answer is JSON, by nature or with `--json` or `--format json`,
  standard output holds one whole document or nothing, on failure too. `run` answers a failed command
  with the results before it, `failed_index`, `failed_command`, `rolled_back` and `error`.
- **A reader may leave.** `bicraft-cli commands | head -3` ends quietly. The work goes on to its end and
  the exit code is the subcommand's own.
- **`test --output` and `ui --out` replace a file whole.** On an error the file that was there stays as
  it was. `/dev/stdout` and pipes are written to directly.

## Options

- An option's value follows after a space: `--format bim`, not `--format=bim`.
- Options and files may come in any order. In the subcommands that take an expression, `--` ends the
  options: `validate-dax -- "--[Total]"`.
- An option whose help ends with `...` may be repeated. Any other given twice with two different values
  is an error, as are two options that exclude each other (`[--json|--markdown|--text]`). In `serve` and
  `controller` the last one counts instead, so that a chart's `extraArgs` can replace what it writes
  ([kubernetes.md](../server/kubernetes-values.md)).
- A subcommand, option, engine command, file, table, measure or page typed almost right is answered
  with the closest name there is.
- A token or a password is never an argument, and the text after `=` in a refused option is not
  repeated.

## Shell completions

`bicraft-cli completions SHELL` prints a script that completes subcommands, options, their values and
the engine's command ids; file names elsewhere.

| Shell | For every new shell |
|---|---|
| bash | in `~/.bashrc`: `source <(bicraft-cli completions bash)` |
| zsh | in `~/.zshrc`, after `compinit`: `source <(bicraft-cli completions zsh)` |
| fish | in `~/.config/fish/config.fish`: `bicraft-cli completions fish \| source` |
| PowerShell | in `$PROFILE`: `bicraft-cli completions powershell \| Out-String \| Invoke-Expression` |

Each script is tested in its shell; for PowerShell that is version 7, not Windows PowerShell 5.1.
