# Make your first report

You will turn [orders.csv](data/orders.csv), a list of orders, into a page with a total, a chart and a
slicer.

![The finished page: a card with the total sales, columns of sales by product and a slicer of stores](../images/guide/first-report.png)

## Load the file

1. Start BIcraft and click **Blank report**. Type `Shop` as the **Project name**, click **Create** and
   choose the folder that holds `orders.csv`.
2. Click **Get data** in the middle of the page, then **Text/CSV**, then **Browse…**. Pick `orders.csv`.
3. The **Navigator** shows the first rows, so you can check that the columns are right. Click **Load**.

The table `orders` is now in the **Data** pane, on the right.

## Write a measure

A measure is a calculation that follows the filters of the page.

1. Click **Home › New measure**. A formula bar opens above the page.
2. Type this line, the name first, and press Enter:

   ```text
   Sales = SUM(orders[Amount])
   ```

3. At the right of the formula bar, open the list that says **General** and choose **Thousands (#,0)**.

## Fill the page

1. In the **Visualizations** pane, click **Card** (hold the pointer over an icon to read its name). In
   the **Data** pane, tick `Sales`. The card shows 43K.
2. Click an empty part of the page, so that nothing is selected. Click **Clustered column chart**, then
   tick `Product` and `Sales`.
3. Click an empty part of the page again. Click **Slicer** and tick `Store`.

Drag a visual to move it, or one of its handles to resize it. Click a store in the slicer: the card and
the chart follow. Click it again to see every store.

## Save it

Press Ctrl+S. Your report is a project: the file `Shop.pbip` and two folders beside it. Keep the three
together.

To send the report in one file, or to open it in Power BI Desktop, click **File › Save As**, then
**Choose where…**. The name proposed ends in `.pbix`, and the data goes into that file.

## Next time

Open the report again: it shows the page and the figures you left. Click **Home › Refresh** to read `orders.csv` again. BIcraft reads no file of
your computer without your agreement, so it shows the folder it needs: click **Allow and refresh**. It
asks once each time you open the report, unless you tick **Remember for this report**. **Home › Data source settings** makes it ask again.

The project keeps the rows it read, for you only: they stay out of git. Someone who gets your project without
them sees empty visuals that say so, and **Data not loaded** at the bottom of the window: a click there reads the rows.

## The same with commands

[first-report.json](data/first-report.json) lists these steps. In the folder that holds both files, this
makes the project and the `.pbix`:

```sh
bicraft-cli run --file first-report.json
bicraft-cli refresh Shop.pbip --data-root .
```

The `.pbix` holds its rows. The project gets them from the second command, which may read the files of this folder only.

Next: [join the sheets of a workbook](workbook.md).
