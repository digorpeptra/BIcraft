# Refresh a report on a schedule

You will have a report whose data is read again every morning, without opening the app. BIcraft has
no scheduler of its own: your computer's scheduler runs one command, `bicraft-cli refresh`.
`bicraft-cli` comes in the same download as the app.

You need a saved report, such as `Shop.pbix` from [your first report](first-report.md), and the file it
reads, `orders.csv`. If you skipped that page, put
[orders.csv](data/orders.csv) and [first-report.json](data/first-report.json) in a folder; this makes the report there:

```sh
bicraft-cli run --file first-report.json
```

## Try the command

Open a terminal in the folder that holds both files.

```sh
bicraft-cli refresh Shop.pbix --data-root .
```

`--data-root` names the folder the report may read files from. Without it, a refresh reads no local
file and says so. The answer lists each table with its number of rows, and `"written": true` once the
new rows are in the file.

Check a figure:

```sh
bicraft-cli dax-query Shop.pbix "EVALUATE ROW(\"Sales\", [Sales])"
```

When a table cannot be read, nothing is written: the file keeps its last good data, the reason is
printed, and the command ends with exit code 1.

## Put it on a schedule

Use full paths, since a scheduler does not start in your folder.

On Linux or macOS, run `crontab -e` and add one line. This one refreshes at 06:15 from Monday to
Friday and keeps what the command said:

```text
15 6 * * 1-5  /opt/bicraft/bin/bicraft-cli refresh /srv/reports/Shop.pbix --data-root /srv/reports >> /srv/reports/refresh.log 2>&1
```

On Windows, make a task in Task Scheduler that starts a program: `bicraft-cli.exe`, with
`refresh C:\Reports\Shop.pbix --data-root C:\Reports` as its arguments.

Close the report in the app before the hour of the refresh, so that two programs do not write the same file.

## If the files move

A report remembers the full path of the files it reads. After a move to another folder or computer, give the
project the new folder, then make the `.pbix` again. `OLD` is the folder where `orders.csv` was and `NEW` the
one where it is:

```sh
bicraft-cli sources rebase Shop.pbip --from OLD --to NEW
bicraft-cli convert Shop.pbip Shop.pbix --data-root NEW --overwrite
```

This works on the project, not on a `.pbix` alone: keep both. `bicraft-cli convert Shop.pbix Shop.pbip --format pbip-tmdl` makes
the project from the `.pbix`.

## Reports that read a database

A refresh reads a database or a web address only when the command names the kind of source, for example
`--allow-connector postgresql`. The password goes in an environment variable, never in the command.
[Credentials](../agents/mcp.md#credentials) lists the kinds and their variables.

## Large tables read by periods

A table with an incremental refresh policy keeps its old periods and reads the recent ones again. BIcraft applies the policy
once you ask it to, then follows it:

```sh needs-database
bicraft-cli refresh Shop.pbix --allow-connector postgresql --apply-refresh-policy
```

In the app, **Home › Refresh** says when a policy was not applied, and its button **Apply the refresh policy** applies it. With
*Get the latest data in real time*, Power BI asks the database for the newest rows at each question; BIcraft reads them at each
refresh. Saving the report as another kind of file keeps the periods already read.

## With a server

When the file is in the folder of [a server](share.md), refresh it there: people who have the report open see
the new figures without doing anything.
