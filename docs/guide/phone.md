# Lay out a page for a phone

On a phone, BIcraft lays a page made for a wide screen out again by itself, in one column. To choose the places
yourself, give the page a second layout, one column wide, that shows the same visuals. The first layout does not change.

Start from any report, for instance the one of [the date table page](dates.md).

![The phone layout: the visuals of the page, one under the other](../images/guide/phone.png)

1. Click **View › Mobile layout**. The page becomes an empty phone, and the pane on the right, **Page
   visuals**, lists the visuals of the page.
2. Click **View › Auto-create**. BIcraft stacks the visuals in reading order, each as wide as the phone.
3. Put the most important figure first: drag a visual to move it, drag a handle to resize it. To take one
   off the phone only, select it and press Delete.
4. Click **View › Mobile layout** again to go back to the page.
5. Do the same for the other pages: each has its own phone layout. Then save.

A long table reads badly on a phone. A card with the total and a chart with few bars read well.

To see the result as a reader does, click **View › Phone layout when narrow** while the phone is on the
screen, then **View › Mobile layout** to leave it and **View › Reading view**. Make the window as narrow as a
phone: the second layout takes over. **Edit report** brings you back.

The phone layout is saved in the report. The Power BI apps for phones read it from there.

## The same with commands

```sh
bicraft-cli run --file workbook.json
bicraft-cli run --open Stores.pbip --cmd 'visual.mobile_auto={"page": "Page 1"}' --save
```
