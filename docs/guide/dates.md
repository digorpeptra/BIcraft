# Add a date table and a year to date

You will show the sales of each month beside the total since January. This needs a table with one row per
day, which most files do not have. BIcraft makes it.

Start from the report of [the workbook page](workbook.md), `Stores.pbip`.

![A line chart of two measures: sales by month, and the total since January, which starts again in January 2026](../images/guide/dates.png)

## Make the date table

1. Click **Modeling › New date table**.
2. Leave everything as it is and click **Create**.

The new table `Date` covers the years of your orders. It has a year, a quarter, a month and a weekday for
each day, and it is already related to the date of the orders. If your financial year does not start in
January, set **Fiscal year starts in** and tick **Fiscal year, quarter and month** before you click
**Create**.

## Write the two measures

1. Click **Home › New measure**, replace the text and press Enter:

   ```text
   Sales = SUM(Orders[Amount])
   ```

2. Click **Home › Quick measure**.
3. For **Calculation**, choose **Year-to-date total**. For **Base value**, choose `Orders · Sales
   (measure)`. For **Date**, choose `Date · Date`, the column of the new table. Click **OK**.

The formula bar shows what was written for you:

```text
Sales YTD = TOTALYTD([Sales], 'Date'[Date])
```

## Draw them

1. Click an empty part of the page, then **Line chart**.
2. In the table `Date`, tick `Month Year`. In `Orders`, tick `Sales` and `Sales YTD`.

The upper line climbs through 2025 and starts again in January 2026. The last order is from June 2026: after
it, the line stays level to December, because the table `Date` holds whole years.

Always take months and years from the table `Date`, not from the date of the orders. The year to date
needs every day of the year, and a day without an order is missing from the orders.

Next: [understand and correct a measure](measures.md).
