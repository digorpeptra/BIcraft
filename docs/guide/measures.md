# Understand and correct a measure

You will write a measure with a mistake in it, correct it, see everything it depends on, and try it apart
from the report.

Start from the report of [the date table page](dates.md), `Stores.pbip`, with its measure `Sales`.

![The DAX query view: a measure with the one it uses, and its result](../images/guide/measures.png)

## Read the mistake

Click **Home › New measure** and type this line, mistake included:

```text
Margin % = DIVIDE([Sales] - SUM(Orders[Cst]), [Sales])
```

`Orders[Cst]` is underlined, and the line under the formula bar says that the table `Orders` has no column
or measure of that name. Correct it to `Orders[Cost]`: the message goes. Press Enter, and choose
**Percentage (0.00%)** in the list at the right of the bar.

If you leave a mistake in, the measure is saved with it and its visuals show an error. **Problems**, at the
bottom of the window, lists every such formula of the file.

## See what it is made of

In the **Data** pane, right-click `Margin %` and choose **Show lineage**. The window goes from the measure
to the measures and columns it uses, then to the sheet and the file each column comes from. When a figure
looks wrong, this is where to find which source to check.

## Try it apart from the report

1. Click **DAX query view**, the fourth icon on the left edge.
2. In the pane on the right, open `Orders`, right-click `Margin %` and choose **Define with references**.
   BIcraft writes a query that holds the measure and the one it uses.
3. Click **Run**. The result is one number, 0.55, over all the orders.
4. To see it by category, replace the last line, `ROW("Margin %", [Margin %])`, with this one and click
   **Run** again:

   ```text
   SUMMARIZECOLUMNS(Products[Category], "Margin %", [Margin %])
   ```

You can change a formula inside the query and run it as often as you like: the report does not change. When
you are happy with it, click the button above that formula, and it replaces the measure in the report.

## The same with commands

```sh
bicraft-cli run --file workbook.json
bicraft-cli validate-dax "DIVIDE([Sales] - SUM(Orders[Cost]), [Sales])" --model Stores.pbip
bicraft-cli usage Stores.pbip "[Sales]"
```

The second command checks a formula without writing it anywhere. The third says where a measure is used.
