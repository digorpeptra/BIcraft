# Load a file somebody sent you

**Home › Get data**, then the kind of file, then **Browse…**. BIcraft lists what the file holds with a preview, and says above the
preview what deserves a look. Nothing is loaded until you press **Load**.

| You have | Choose | What you get |
|---|---|---|
| `.csv`, `.txt`, `.tsv`, also in `.gz` | Text/CSV | one table; the separator, the encoding, the numbers and the dates are found |
| `.xlsx`, `.xlsm`, `.xlsb`, `.xls`, `.ods` | Excel workbook | each sheet, each table, each named range |
| a page of a site saved on the disk (`.html`) | Web page (file) | each of its tables. An `.xls` that is a web page inside opens as a workbook does |
| `.pdf` | PDF | each page and each table found in it. Type `3-7` in **Pages** to read a part of a long file |
| `.zip` | ZIP archive | what each file of the archive holds, and its CSV files in one table when their headers are the same |
| a folder of files, or of archives, one a month | Folder | the CSV files in one table, those of the archives too. A file put there later comes at the next refresh |

## When something looks wrong

- **`1.234` or `05/01/2026` may mean two things.** The remark says how it was read and what else it may be. Choose the file's culture in
  the form: `de-DE`, `fr-FR`…
- **Letters are wrong** (`z³oty`). Choose the encoding in the form.
- **`NA`, `-` or `n/a` among numbers.** The column stays text until you press **Make the marks blank**.
- **Columns of fixed width that touch** (`AB0112.5`). Type where each one starts in **Delimiter**: `0, 2, 4`.
- **Empty lines** in the file are rows of blanks, which a count of rows takes in. The remark says how many; remove them in the
  query editor with Remove blank rows.
- **Dates of the solar or lunar calendars** (`1404/10/10`) are not converted: make the column text.

## Sheets made for reading

- **Two rows of headers**, a year over months, are joined into one name: `2026 Units`.
- **Several tables in one sheet**, or one under a title, are offered beside the sheet as suggested tables, named by where they
  start (`Stock A3`).
- **`Total` under a column of dates or numbers** no longer makes text of the column. The word is left blank and said; the amounts of that
  row are still there, so filter the row out before you add up.

## Files with a password

Give BIcraft a copy without the password. Files that open without asking are read: a PDF whose password is empty, an `.xls` whose
structure alone is protected.

## After loading

A load and a refresh both say which values could not be read and were left blank, and when a table that had rows has none any more
because its source came back empty.

The exact rules are in [the notes on text files](../formats/data-sources.md#text-files-of-other-countries-g530-2026-12-24),
[on workbooks](../formats/workbooks.md) and [on PDF files](../formats/pdf.md).
