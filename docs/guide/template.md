# Start from a template

BIcraft comes with finished reports: sales, finance, operations, people and more. You will open one, look
at how it is made and put your own rows in it.

![A new report made from the Retail executive template](../images/guide/template.png)

## Open one

1. Open **File › Home**. A template opens in a tab of its own: a report already open stays in its tab, as you left
   it. In a browser there is one report at a time, and the template takes its place after asking.
2. Under **Report templates**, click a category to see fewer of them, then click a report, for instance
   `Retail executive`.

The report opens with sample data that ends last month, so its charts look alive. All its figures are
invented. [The gallery](../templates.md#gallery) shows every page of every template.

## Make it yours

1. Save it first: **File › Save As**, then **Choose where…**.
2. Look at the tables in the **Data view**, the second icon on the left edge, to see which columns the
   report expects.
3. Replace the rows. [Your own data](../templates.md#put-your-own-data-in-it) explains how to
   keep the names of the columns, so that the measures and the visuals go on working.
4. Delete the pages you do not need: right-click a page tab at the bottom, then **Delete**.

**From a template (.pbit)…**, beside **Blank report**, does the same with a Power BI template file that
someone gave you.

## The same with commands

This makes the report and saves it as a `.pbix`:

```sh
bicraft-cli run --cmd 'template.new={"id": "retail"}' --cmd 'file.save_as={"path": "Retail.pbix"}'
```

`bicraft-cli run --cmd template.list` lists the templates and the `id` of each.
