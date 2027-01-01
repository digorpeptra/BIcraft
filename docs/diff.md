# Compare and merge reports

`bicraft-cli diff` says what changed between two Power BI files: measures, columns, relationships, roles, pages,
visuals, filters, colours. `bicraft-cli merge` puts together the work of two people on one project, by measure and by
visual instead of by line of text, and on one PBIX too.

- [Compare two files](#compare-two-files)
- [What is compared](#what-is-compared)
- [In Git](#in-git)
- [Merge two branches](#merge-two-branches)
- [Settings](#settings)
- [Limits](#limits)

## Compare two files

In the app: **File › Export › Compare with another file**. On the command line:

```sh
bicraft-cli diff old.pbix new.pbix                   # as text
bicraft-cli diff Sales.pbix Sales/Sales.pbip         # two formats: PBIX, PBIT, PBIP or model.bim
bicraft-cli diff old.pbix new.pbix --markdown > comment.md    # for a pull request
```

The answer looks like this:

```text
Model
  ~ measure 'Sales'[Total]
      expression:
        - SUM(Sales[Amount])
        + SUMX(Sales, Sales[Qty] * Sales[Price])
  > measure 'Sales'[Revenue] (renamed from measure 'Sales'[Sales Amount], same lineage tag)

Report
  ~ visual 3f2a on page "Overview" [clusteredColumnChart (Sales[Total], Date[Year])]
      position: "10,20 300x200" -> "10,40 300x200"
      fields Y: + Sales[Margin]

0 added, 0 removed, 2 changed, 1 renamed, 0 moved
```

`+` is added, `-` removed, `~` changed, `>` renamed or moved.

## What is compared

- **The model**: tables, columns, measures, queries, hierarchies, calculation groups, relationships, roles,
  perspectives, translations, parameters.
- **The report**: pages, visuals with their fields, filters, position and format, bookmarks, the theme.
- **The data**: for two PBIX files, only whether it is the same.

An object that was renamed or moved is recognised, not shown as one removed and one added. What a program changes by
itself is left out: dates of saving, version numbers, the order of objects, generated names. A formula where only
spaces, comments or the case of a name changed is said to be so.

## In Git

Git has to find `bicraft-cli`: its folder must be on your `PATH` ([the command line](install.md#the-command-line)).

**A project between two commits**, without setting anything up:

```sh
bicraft-cli diff --git main HEAD Sales/Sales.pbip    # two commits or branches
bicraft-cli diff --git HEAD Sales/Sales.pbip         # the last commit and your files
```

**`git diff` on a PBIX.** Put this in the repository's `.gitattributes`:

```gitattributes
*.pbix diff=bicraft
*.pbit diff=bicraft
```

then, once on each computer:

```sh
git config diff.bicraft.command "bicraft-cli diff"
```

`git diff` then shows measures and visuals. For `git log -p`, add `--ext-diff`.

**`git difftool`**:

```sh
git config difftool.bicraft.cmd 'bicraft-cli diff "$LOCAL" "$REMOTE"'
git difftool -y -t bicraft -- '*.pbix'
```

## Merge two branches

Try the merge first. This writes nothing; it says what conflicts and what would break:

```sh
bicraft-cli merge --git main feature Sales.pbip
```

Then have Git use it. In the project's `.gitattributes`:

```gitattributes
*.tmdl merge=bicraft
*.bim merge=bicraft
*.pbip merge=bicraft
*.pbir merge=bicraft
*.pbism merge=bicraft
.platform merge=bicraft
**/*.Report/**/*.json merge=bicraft
**/*.SemanticModel/**/*.json merge=bicraft
```

and once on each computer:

```sh
git config merge.bicraft.name "BIcraft merge by object"
git config merge.bicraft.driver "bicraft-cli merge-driver %O %A %B %P"
git config merge.bicraft.recursive binary
```

`git merge` works as before. Two measures added to one table, or a visual moved by one person and given a new title by
the other, no longer conflict.

**What one renamed, the other follows.** If you rename a measure while a colleague writes a formula or a visual that
uses it, the merged formula and visual use the new name. The same holds for a table, a column and a query, and for a
measure moved to another table. The answer lists the names it followed.

**When both changed the same thing**, the file holds both versions between Git's usual markers:

    <<<<<<< ours
    	measure Total = SUM(Sales[Amount]) * 2
    =======
    	measure Total = SUM(Sales[Amount]) + 1
    >>>>>>> theirs

Keep one, remove the markers, then `git add` the file.

**After a merge**, run `bicraft-cli validate-model Sales.pbip` and `bicraft-cli validate-report Sales.pbip`. Git hands
over one file at a time, so a measure that uses a column the other branch removed is only found there, or by the trial
above.

**Without Git**, give the common ancestor and the two versions:

```sh
bicraft-cli merge BASE OURS THEIRS                   # tried, nothing written
bicraft-cli merge BASE OURS THEIRS -o OUT            # written to the folder OUT
```

**Three PBIX or PBIT files** merge the same way, into a file or into a project:

```sh
bicraft-cli merge base.pbix mine.pbix theirs.pbix -o merged.pbix
bicraft-cli merge base.pbix mine.pbix theirs.pbix -o merged    # a project, in the folder merged
```

The merged file keeps the data of `mine.pbix`; refresh it to load the tables the other one added from a database. A PBIX
has no place for both versions of a formula: when something conflicts, nothing is written until you choose with
`--on-conflict ours` or `theirs`. For Git, add `*.pbix merge=bicraft` to `.gitattributes`.

## Settings

| Option of `diff` | Effect |
|---|---|
| `--text`, `--markdown`, `--json` | the form of the answer; text at first |
| `--model-only`, `--report-only` | one half only |
| `--ignore-formatting` | leaves out colours, fonts and the theme |
| `--ignore-positions` | leaves out places and sizes |
| `--ignore-whitespace` | leaves out formulas where only spaces, comments or case changed |
| `--exit-code` | ends with 1 when the files differ, for a pipeline |

| Option of `merge` | Effect |
|---|---|
| `-o OUT` | where the result goes; the folder of OURS writes in place, all or nothing |
| `--on-conflict markers`, `ours`, `theirs` | what is written where both changed one thing; markers at first |
| `--report FILE` | the conflicts and problems, as JSON |
| `--json` | the whole answer as JSON |

`merge` ends with 0 when nothing is left to settle, 1 when there is a conflict or something broke, 2 for a wrong
argument.

An agent uses the tool `diff_files` and the command `file.merge` ([MCP server](agents/mcp.md)).

## Limits

- Names are followed when a whole project, a PBIX or a `model.bim` is merged. Git hands over the files of a TMDL project one
  at a time, so there a formula that uses a name the other side changed is only reported, by the trial above.
- A name both changed in two ways is a conflict.
- The three versions must hold the model in one format (TMDL or `model.bim`) and the report in one format.
- A comparison stops at 20,000 changes, and says so.

How objects are matched, each rule of the merge and the JSON form: [compare and merge, for developers](dev/diff.md).
