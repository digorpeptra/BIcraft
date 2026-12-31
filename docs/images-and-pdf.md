# Make pictures and PDF files of a report

BIcraft draws the pages itself, on any system, without Power BI and without a screen.

## In the app

**File › Export** has **Export to PDF**, **Print** and **Render the page to PNG**. For a PDF, choose all the pages, the
current one, or the ones you type (`1-3, 5`).

To save the figures of one visual, use its `⋯` menu, **Export data**.

## On the command line

```sh
bicraft-cli render Sales.pbix --out pages/                       # every page, one picture each
bicraft-cli render Sales.pbix --page Overview --out overview.png
bicraft-cli export-pdf Sales.pbix --out Sales.pdf
bicraft-cli export-pdf Sales.pbix --pages 1-2 --out part.pdf
```

A project has its figures only if its data was loaded. If its files are beside it, add `--data-root` with their
folder.

In the PDF, text can be searched and copied, links work, each page has a bookmark, and a screen reader can read
tables and charts.

## Settings

| Option | Does | `render` | `export-pdf` |
|---|---|:-:|:-:|
| `--page` NAME or number from 0 | one page | yes | – |
| `--pages all`, `current`, `2-4`, NAMES | which pages, from 1 | – | yes |
| `--hidden` | hidden pages too | – | yes |
| `--scale N` | points of the picture for one of the page; 2 for a sharp screen | yes | for its pictures |
| `--lang TAG` | the language of words such as "Total" | yes | yes |
| `--format-culture NAME` | how numbers and dates are written, such as `fr-FR` | yes | yes |
| `--as-of YYYY-MM-DD` | the day that counts as today | yes | yes |
| `--high-contrast` | black page, white text, bright colours | yes | yes |
| `--font-dir DIR` | a folder of fonts | yes | yes |
| `--no-system-fonts` | only BIcraft's own fonts, for the same picture on every computer | yes | yes |
| `--fail-on-empty` | ends with 1 when a visual has no data, for a pipeline | yes | – |

A PDF can be made for archives (PDF/A-2b): tick **Archival PDF (PDF/A-2b)** in the window, or pass `pdf_a` to the command
`report.export_pdf`.

## Limits

- Text in Chinese, Japanese, Korean, Thai, Hindi or Arabic needs a font of the computer, or one given with `--font-dir`.
- Maps are drawn without the internet: countries, regions and large towns, no street map.
- A custom visual made by others is drawn as its name and fields.
- A font whose licence forbids it is drawn in the PDF as shapes, with its text still found by a search.
- A chart smaller than Power BI Desktop draws is still drawn here.

How pages are drawn, and how they were compared with Power BI Desktop: [drawing, for developers](dev/render.md).
