# Use your company's colours

You will set the colours of a report once, for all its charts, then save them to a file that every other
report can use.

Start from any report, for instance the one of [the date table page](dates.md).

![Customize theme, with two colours changed](../images/guide/theme.png)

## Change the colours

1. Click **Design › Customize current theme**.
2. Type your company's name in **Name**.
3. Under **Theme colors**, type the code of your first colour in place of the first one, for example
   `#0B3C5D`, then your second colour. Charts take the colours in this order: the first series gets the
   first colour.
4. Click **Apply**.

Every chart changes at once, except where a colour was set by hand on one visual. **Text**, in the list on
the left, sets the fonts, and **Page** the background.

If you have no colours to follow, **Design › Themes** offers eight ready themes. `Clear sight` is one that
people who confuse red and green can read.

## Give them to other reports

1. Click **Design › Save current theme**, then **Browse…**, and name the file, for instance `company.json`.
   Click **Export**.
2. In another report, click **Design › Browse for themes**, then **Browse…**. Pick the file and click
   **Import**.

Power BI Desktop reads the same kind of file.

Check that text stays readable on your colours: the last command below compares each text with
its background; those too close have `"passes": false`, and `failures` counts them.

## The same with commands

```sh
bicraft-cli run --file workbook.json
bicraft-cli refresh Stores.pbip --data-root .
bicraft-cli run --open Stores.pbip --cmd 'theme.set={"theme": {"name": "Company", "dataColors": ["#0B3C5D", "#D9B310"]}}' --save
bicraft-cli run --open Stores.pbip --cmd report.contrast
```
