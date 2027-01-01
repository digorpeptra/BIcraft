# Macros: do it once, play it again

A macro records what you do in a report and plays it again, on this report or on another one, without
writing code: the same look for every table, the same five measures, the house's colours and pages. It is a
list of BIcraft's own commands with their parameters, kept in a small readable file.

## Record, stop, play

1. **View › Macros › Record macro.** From now on what you do is noted, wherever you go in the window. The status bar
   says "Recording a macro" and has its own **Stop recording**.
2. **Stop recording.** The Macros window opens with the steps in sentences. Give the macro a name and choose
   **Keep this macro**.
3. Open another report, select a visual if the macro works on the selected one, then **View › Macros › Macros**,
   choose it, **Preview** to read what would change, and **Run**.

A run is **one step of Undo**. When one step does not apply, nothing at all is changed, and the message says
which step and why; the preview says it for every step. Untick a step to play the others. **Values**, beside a step, shows what it gives (a title, a size, a colour) and lets you
change it without recording again.

What you undo while recording leaves the recording. So does a batch that failed.

## What a step is run on

The names of the report you recorded on mean nothing in the next one. The recorder proposes what is likely
meant, and you change it from the list beside each step:

| Recorded on | Proposed |
|---|---|
| one visual | the selected visual |
| the same change of several visuals of one type | each visual of that type on this page |
| the same change of visuals of several types | each selected visual |
| one page | the page shown |
| the same change of several tables, columns or measures | each one whose name matches what the names have in common (`Dim*`); type another pattern, `*` for any text, `?` for one character |
| a table, a column or a measure a formula or a field names | a question asked at the start, answered with the recorded name when the report has it |
| a hierarchy | the same question; the levels are those of the hierarchy you answer with |
| a visual pasted while recording | a question for each field it shows, those you chose after the paste included |
| a page, a visual or a bookmark made while recording | the one the macro has just made |

## What a macro can hold

A macro file may come from anybody. It is data, never code, and it is checked whole before anything is played
or kept.

- **A closed list of commands**: edits of the report (pages, visuals, filters, formats, themes, bookmarks) and of the
  model's measures, columns, table names and descriptions, hierarchies, calculation groups, functions, perspectives and translations. The macro window names the ones it
  left out.
- **Never** a command that reads or writes a file, reaches a source, refreshes, changes a role, a relationship or a
  credential, imports a custom visual, removes a table or a column, publishes, starts a program or plays another macro.
- **No web address and no path** in any parameter, nor in an answer. A picture is carried in the file.
- **Limits**: 1 MiB, 200 steps, 50 questions, 5,000 commands in one run.
- Nothing plays by itself when a report opens.

While recording, what a macro cannot hold is done as usual and listed at the end under "Done while recording and
not kept", with the reason. A theme read from a file is kept as the theme itself.

## Where they are kept

One JSON file each, outside the report: `macros` in your settings folder
([where it is](desktop.md#where-settings-live)), or the folder `BICRAFT_MACROS_DIR` names. To give one to somebody,
send the file; they add it with **Add a file…** or put it in their folder. On a server (`bicraft-cli serve`) the macros
are in the `macros` folder of the workspace, shared by its editors; readers neither see nor play them.

Three come with BIcraft, recorded with it: **One look for tables**, **Five measures** and **House pages**. Change one and
keep it under your own name.

## The commands

| Command | Does |
|---|---|
| `macro.record`, `macro.stop {name?}` | records what the caller runs, from a button, the command line or an agent; `macro.list` says whether a recording is on |
| `macro.list`, `macro.get {name}` | the macros; one with its steps in sentences and the targets each can take |
| `macro.check {name, page?, visuals?, values?, without?}` | what a run would change and what does not apply, played on a copy |
| `macro.run` (the same parameters) | plays it, one undo step, all or nothing |
| `macro.save {macro \| path}`, `macro.edit`, `macro.remove` | keeps, changes (a step's target, its values with `set`, its place, a question), deletes one |

`page` and `visuals` stand for the page shown and the visuals selected; `values` answers the questions by their `id`;
`without` lists the steps left out. Every command also takes a whole macro as `macro` in place of `name`.

## The file

```json
{
  "bicraft_macro": 1,
  "name": "House measures",
  "ask": [{"id": "amount", "kind": "column", "default": "Sales[Amount]"}],
  "steps": [
    {"command": "measure.add",
     "params": {"table": "{{amount:table}}", "name": "Total", "expression": "SUM({{amount:dax}})"}},
    {"command": "visual.format", "params": {"header": false},
     "target": {"object": "visual", "which": "each", "type": "tableEx", "page": "current"}}
  ]
}
```

- `ask`: the questions. `kind` is `table`, `column`, `measure`, `hierarchy` (`Shop[Places]`), `text`, `number` or `color`. A column may be answered by a level, `Shop[Places].[Town]`.
- `{{id}}` is replaced by the answer; `{{id:dax}}` writes a name as DAX does, `{{id:table}}` and `{{id:name}}` give its
  parts; `{{target}}` is what the step is being run on. Two braces that are only text are written `{{{{`.
- `target`: what the step is run on; without it, what `params` names. `recorded` keeps the names it replaced.
- `makes`: names for the pages, visuals and bookmarks the step makes, in their order, for the next steps.

## Limits

- A macro holds what changes a report or a model, not what loads data.
- A picture read from a file while recording is left out, and said; a picture pasted is kept.
- The names of the report it was recorded on are guesses to check: read the preview before you run it elsewhere.
