# Use BIcraft's visuals in Power BI

BIcraft has seventeen visuals of its own: a Sankey, an org chart, a box plot and others.
[The visuals page](../visuals.md) shows each one. They also work in Power BI, for people who do not have
BIcraft.

![A BIcraft Sankey from the product categories to the stores](../images/guide/visuals.png)

## In a report you make with BIcraft

There is nothing to do. The visual is saved inside the report, so Power BI Desktop finds it there.

To try one, open the report of [the first page](first-report.md):

1. Click **Add a page**, the `+` beside the page tabs, to have room.
2. In the **Visualizations** pane, scroll down and click `BIcraft Sankey`.
3. Drag `Category` into the box `source`, `Store` into `destination` and `Amount` into `weight`.

Each ribbon is as wide as the amount that goes from a category to a store.

## In a report made with Power BI Desktop

You need the visual as a file. Download it from [the visuals page](../visuals.md), or take it out of
BIcraft:

1. Click **Insert › Visual projects › Export a BIcraft visual**.
2. For **Name**, choose `bicraftSankey`. For **Save to**, click **Browse…** and name the file, for instance
   `BIcraft-Sankey.pbiviz`.
3. Click **Export**.

Then follow [Add one to a report](../visuals.md#add-one-to-a-report) in Power BI Desktop. The same page says
what an administrator can do for a whole organization, and what Power BI does not do with visuals that
Microsoft has not certified.

## The same with commands

```sh
bicraft-cli visual export bicraftSankey --out BIcraft-Sankey.pbiviz
bicraft-cli visual export --all --out visuals
```

The second line writes all of them into the folder `visuals`.
