# Paginated report files (`.rdl`), the outline BIcraft reads

Sources: [MS-RDL] Report Definition Language File Format (Microsoft Open Specifications) and its
XML namespaces `http://schemas.microsoft.com/sqlserver/reporting/{2005/01,2008/01,2010/01,2016/01}/reportdefinition`;
the fixtures under `crates/rdl/tests/fixtures/` were written by hand from them (2026-12-21).

BIcraft reads an `.rdl` file to describe it: `rdl.outline {path}` (CLI `bicraft-cli rdl PATH`,
the palette's "Paginated report outline"). It does not render, evaluate expressions, run queries
or write `.rdl` files (G210).

## What the file holds

An `.rdl` file is one XML document whose root element is `Report`, in one of the namespaces
above (the namespace is the schema version). BIcraft matches elements by local name, so the
versions read the same way; the outline gives the namespace and the version it names.

| Part | Where | What the outline keeps |
|---|---|---|
| Data sources | `Report/DataSources/DataSource[@Name]` | `ConnectionProperties` (`DataProvider`: the data extension, `ConnectString`, `IntegratedSecurity`) for an embedded source, or `DataSourceReference` for a shared one |
| Datasets | `Report/DataSets/DataSet[@Name]` | `Query` (`DataSourceName`, `CommandType`: `Text` when absent, `StoredProcedure`, `TableDirect`; `CommandText`; `QueryParameters/QueryParameter[@Name]/Value`), or `SharedDataSet/SharedDataSetReference`; `Fields/Field[@Name]` with `DataField` (a query column) or `Value` (a calculated field), and the designer's `rd:TypeName` |
| Report parameters | `Report/ReportParameters/ReportParameter[@Name]` | `DataType` (`String` when absent, `Boolean`, `DateTime`, `Integer`, `Float`), `Prompt`, `Nullable`, `AllowBlank`, `MultiValue`, `Hidden`; `DefaultValue` as `Values/Value` or `DataSetReference` (`DataSetName`, `ValueField`); `ValidValues` as `ParameterValues/ParameterValue` (`Value`, `Label`) or `DataSetReference` (also `LabelField`) |
| Report items | the children of every `ReportItems`, and the one item of a data region cell's `CellContents` | the element (`Tablix`, `Chart`, `Textbox`, `Image`, `Subreport`, `Rectangle`, `Line`, `Map`, `GaugePanel`, `CustomReportItem`; `Table`, `Matrix`, `List` in 2005), `@Name`, a data region's `DataSetName`, a subreport's `ReportName`, an image's `Source` and `Value` |

The body is `Report/Body` up to 2008 and `Report/ReportSections/ReportSection/Body` from 2010;
page headers and footers are `PageHeader` and `PageFooter` (under `Page` from 2010). Each item
says which of the three it is in.

## BIcraft's own choices

- **Fields an item uses.** Expressions name a dataset field as `Fields!Name` (`.Value`,
  `.Label`, …). An item lists the names found in its own text and attributes; a data region also
  lists those of its whole content (cells, groups, series), except a data region nested in it,
  which lists its own. An item inside a data region gets that region's dataset.
- **Secrets.** In a connection string, the value of every `key=value` entry whose key contains
  `password`, `secret` or `token`, or is `pwd`, `AccountKey`, `SharedAccessSignature`, `sas`
  or `ApiKey` (case and spaces ignored), is replaced by `***`.
- **Hostile input.** At most 32 MiB, 2,000,000 XML nodes and 256 levels of elements; a DTD is
  refused, so no entity is expanded or fetched. UTF-8 (with or without its byte-order mark) and
  UTF-16 with a byte-order mark are read.
