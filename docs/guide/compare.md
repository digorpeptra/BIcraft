# See what changed between two versions

You have last week's report and today's. You will get the list of what differs: measures, columns, pages,
visuals.

![The list of differences: a measure changed, a measure and a page added](../images/guide/compare.png)

## In the app

1. Open the older file.
2. Click **File › Export**, then **Compare with another file**.
3. Click **Choose a file…** and pick the newer one.

Read the list like this:

| Mark | Meaning |
|---|---|
| `+` | the newer file has it, the older one does not |
| `-` | the older file has it, the newer one does not |
| `~` | both have it, and it changed: the old text is under `-`, the new one under `+` |

Objects are compared by what they are, not by their place in the file: a measure that was only renamed or
moved is said to be renamed or moved. The two files may be of different kinds, a `.pbix` and a project for
instance; a few technical lines about the format then join the list.

The data itself is not compared row by row. The last line only says whether it differs.

## The same with commands

These lines make a first version, keep a copy of it, change the report and compare the two:

```sh
bicraft-cli run --file first-report.json
bicraft-cli convert Shop.pbip Shop-before.pbix --data-root .
bicraft-cli run --open Shop.pbip --cmd 'measure.add={"table": "orders", "name": "Units sold", "expression": "SUM(orders[Units])"}' --save
bicraft-cli diff Shop-before.pbix Shop.pbip
```

`--markdown` writes the same list for a pull request or a message:

```sh
bicraft-cli diff Shop-before.pbix Shop.pbip --markdown > changes.md
```

When your project is in Git, you can compare two commits without extracting them. [Semantic
diff](../diff.md) explains it.
