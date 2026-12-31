# User guide

Thirteen short pages, one task each. They suppose that you know Power BI a little and BIcraft not at
all. The steps were followed in the app with the two files below, and the pictures come from it.

First [install BIcraft](../install.md), then put these two files in a folder of your own:

- [orders.csv](data/orders.csv), the orders of a small shop, one line each;
- [shop.xlsx](data/shop.xlsx), the same orders in a workbook of three sheets.

The shop, its products and its figures are invented.

| Page | You will |
|---|---|
| [Make your first report](first-report.md) | turn a CSV file into a page of charts, and save it for Power BI Desktop |
| [Join the sheets of a workbook](workbook.md) | load three sheets and relate them |
| [Load a file somebody sent you](files.md) | open a CSV, a workbook, a PDF or an archive made in an odd way, and see what was not read |
| [Add a date table and a year to date](dates.md) | compare a month with the year so far |
| [Understand and correct a measure](measures.md) | read a mistake, see what a measure is made of, try it alone |
| [Start from a template](template.md) | open a finished report and make it yours |
| [Use your company's colours](theme.md) | write a theme once and give it to other reports |
| [Do it once, play it again](../macros.md) | record what you do as a macro and play it on another report |
| [Lay out a page for a phone](phone.md) | give a page a second, narrow layout |
| [Share a report on a server](share.md) | let other people read a report from a server |
| [Refresh a report on a schedule](scheduled-refresh.md) | have the data read again every morning |
| [Use BIcraft's visuals in Power BI](visuals.md) | add a Sankey to a Power BI report |
| [See what changed between two versions](compare.md) | list the measures, pages and visuals that differ |
| [Have an agent build a report](agent.md) | describe a report to a coding agent and check its work |

Two habits help from the start. If the row of buttons at the top disappears, click the name of its tab once
more: a click on the tab that is already open folds it. And Ctrl+Z takes back the last change (on a Mac, Cmd
takes the place of Ctrl).

In these pages, a name in bold is written on the screen. `This` is a name of your data, or something you type.
Some pages end with commands: they are optional, and do the same work with `bicraft-cli`, the command-line program
that comes in the same download.
