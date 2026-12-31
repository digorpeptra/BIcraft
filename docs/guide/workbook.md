# Join the sheets of a workbook

In [shop.xlsx](data/shop.xlsx), each order names its product and its store by a number. The names are on
two other sheets. You will load the three sheets and see sales by category and region, which no sheet
holds alone.

![The Model view: Orders linked to Products and to Stores](../images/guide/workbook.png)

## Load the three sheets

1. Click **Blank report**, name it `Stores`, click **Create** and choose the folder that holds `shop.xlsx`.
2. Click **Get data**. Choose **Excel workbook** (it is already chosen the first time), click **Browse…** and pick
   `shop.xlsx`.
3. In the **Navigator**, tick `Orders`, `Products` and `Stores`. Click **Load**.

## Check how they are joined

Click **Model view**, the third icon on the left edge. A line joins `Orders` to `Products` and another
joins it to `Stores`. BIcraft found them because the columns `ProductKey` and `StoreKey` have the same
name on both sides.

On each line, `1` is the side where a value appears once, such as a product, and `*` the side where it
repeats, such as its orders. Filters go from `1` to `*`.

When the names differ, nothing is found, and you make the link yourself: drag a column onto the column it
matches. **Modeling › Manage relationships** lists the links and lets you change or delete one.

## Cross two sheets

1. Click **Report view**, the first icon on the left edge.
2. In the **Visualizations** pane, click **Matrix**.
3. In the **Data** pane, open `Orders` and tick `Amount`. Open `Products` and tick `Category`.
4. Open `Stores` and drag `Region` into the box under **Columns**.

The rows come from one sheet, the columns from another and the figures from the third.

If every cell shows the same total, the two tables are not joined: go back to the **Model view**.

## The same with commands

[workbook.json](data/workbook.json) makes this report, with the date table and the measures of the next
two pages:

```sh
bicraft-cli run --file workbook.json
bicraft-cli refresh Stores.pbip --data-root .
```

The second command puts the rows in the project.

Next: [add a date table and a year to date](dates.md).
