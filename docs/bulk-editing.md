# Change many things at once

A model has hundreds of measures and columns. These tools change many of them in one go. Each shows what will change
first, where it says so, and each is one step of Undo.

| To | In the app | Command |
|---|---|---|
| Replace a text in every formula | **Modeling**, menu of **New measure**: **Find and replace in DAX** | `model.replace_dax` |
| Make the same measure for many others (year to date, last year…) | the same menu: **Measures from a template** | `measure.from_template` |
| Hide, describe or file many objects | select them in the Model view, then its Properties pane | `model.set_properties` |
| Translate the names in a spreadsheet | **Modeling › Translations** | `translations.export`, `translations.import` |
| Give a value its colour everywhere | **Modeling › Value styles**, or a column's menu | `column.set_value_styles` |
| Remove what nothing uses | **Analyze › Unused objects**, then **Remove unused** | `model.unused`, `model.remove_unused` |
| Edit objects as text | the TMDL view | `tmdl.script`, `tmdl.apply` |
| Do on this report what you did on another | [a macro](macros.md) | `macro.run` |

## Rename

Rename a table, a column or a measure, and the formulas and visuals that use it follow. There is nothing to replace by
hand.

## Replace in formulas

The preview lists each formula before and after. The text can be a regular expression, and the search can keep to one
table, one folder or one name. A result that is not valid DAX is refused before anything is written.

```sh
bicraft-cli run --open Sales.pbip --cmd 'model.replace_dax={"find": "Sales[Amount]", "replace": "Sales[Net]", "preview": true}'
```

## Measures from a template

Choose the measures to start from, then a template: year to date, month to date, previous year, change from last year, or
your own with `{measure}`, `{table}` and `{date}`. A name already taken is skipped or refused, as you choose.

## Translate

**Export translations** writes every name, description and folder to a CSV or Excel file, with one column for each
language. Send it to the translator; **Import translations** shows what the file changes before it does. Nothing is
translated by a machine.

## Several commands as one

For an agent or a script, `batch` runs a list of commands: all of them, or none
([MCP server](agents/mcp.md)).

## Limits

- Properties are set on 10,000 objects at once at most.
- What nothing uses is searched in this model and its report. Name the other reports that read the model, or their
  fields look unused.

Every option of these commands: [bulk editing, for developers](dev/bulk-editing.md).
