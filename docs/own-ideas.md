# BIcraft's own ideas, beyond Power BI

Features Power BI does not have. They are not gaps: [gaps.md](gaps.md) lists only what BIcraft lacks against Power BI or has not verified. An idea that is made leaves this page for the page of its
subject. This page as it was, with what was done for each, is in [the history](history/own-ideas.md).

## Not started

- **Reference date kept in the file**: a parameter that says which date counts as
  "today", the real date by default or a date the author fixes (a closing date), read by
  measures, relative date filters and slicers, the templates' date shift and the preview, so a
  report shows the same period on every machine. Today only the session's View › As-of date
  (`view.set_as_of`) exists, not saved in the file and unseen by Desktop. To settle first, as a
  black box: how to keep it so Desktop gives the same results (for example an M date parameter
  that measures read instead of `TODAY()`), and what Desktop does with a relative date filter,
  which follows the real clock.
- **Export to slides, in two modes**: the report in its current state (pages,
  filters, slicers, selections, the bookmark applied, View as) written as a PowerPoint file or a
  DeckCraft document, one slide per page, the active filters in the notes or footer. *Picture
  mode*: each page, or each visual, as an image drawn by BIcraft's renderer. *Native mode*: charts
  as chart objects with their data, tables and matrices as tables, cards and text boxes as text,
  shapes and images as themselves, all editable. Power BI's own export writes pictures and its PowerPoint add-in
  embeds the live page; BIcraft would do it locally from its own engine, with no outside service.
  To settle first: visuals with no slide equivalent (Gantt, maps, custom visuals: drawn as shapes
  or a picture, and said so), the PPTX chart parts from the public Office Open XML specification,
  and whether DeckCraft is reached through its file format or its MCP server.

## Begun

- **Clearer M errors** (G124 in the code's comments): the step, the cell and a fix are told beside the error ([query.preview](agents/commands.md#querypreview)). Left: the editor's preview still shows an
  error value as null, with the count and the context above the grid. S.
- **A refresh that reads only what changed** (G126 in the code's comments; [data-sources.md](formats/data-sources.md)). What a PBIX kept is in this user's cache folder too (`view.kept`, kind `refreshes`), so
  a report opened again refreshes only the tables whose files changed. Left: a query on a database always runs, since no cheap and reliable sign says that it did not change; a save that writes the
  model drops what a PBIX kept, and Save As does not carry it to the new file. S.
