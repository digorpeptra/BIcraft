//! Dev aid: the steps people write that are computed a row at a time, over a table of their own size
//! (G248): the editor's Split, Combine Files, Merge, Group By, Fill, Replace, conditional columns and columns from
//! examples, and custom columns with conditions, texts, dates, lookups in another table and records.
//!
//! ```text
//! cargo run --release -p bicraft-data --example m_rows_bench -- DIR ROWS [SECONDS] [rows] [NAME…]
//! ```
//!
//! Writes its CSV files to `DIR`, reads them once, then times each expression alone, its sources read
//! before. An evaluation is stopped after `SECONDS` (60). `rows`: row by row (`SourceOptions::by_rows`). The peak
//! is the process' (Linux), started over for each expression.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use bicraft_data::m::{StepReuse, StepStore, load_m_with};
use bicraft_data::{Limits, SourceOptions};

/// A name and an expression of `Source`, `Rates` (200 rows), `Clients` (10,000) and `Folder` (8 files).
const STEPS: &[(&str, &str)] = &[
    // the editor's windows
    (
        "split",
        r#"Table.SplitColumn(Source, "Note", Splitter.SplitTextByDelimiter("-", QuoteStyle.Csv), {"N1", "N2", "N3"})"#,
    ),
    (
        "split-extra",
        r#"Table.SplitColumn(Source, "Note", Splitter.SplitTextByDelimiter("-"), {"N1", "N2"}, null, ExtraValues.List)"#,
    ),
    (
        "split-function",
        r#"Table.SplitColumn(Source, "Note", each {Text.Start(_, 2), Text.End(_, 2)}, {"N1", "N2"})"#,
    ),
    (
        "split-typed",
        r#"Table.TransformColumnTypes(Table.SplitColumn(Source, "Note", Splitter.SplitTextByDelimiter("-", QuoteStyle.Csv), {"N1", "N2", "N3"}), {{"N1", type text}, {"N2", Int64.Type}, {"N3", type text}})"#,
    ),
    (
        "combine-files",
        r#"let F = (p) => let S = Csv.Document(p, [Delimiter = ",", Columns = 6, Encoding = 65001, QuoteStyle = QuoteStyle.None]), H = Table.PromoteHeaders(S, [PromoteAllScalars = true]) in H, A = Table.AddColumn(Folder, "Transform File", each F([Content])), R = Table.RenameColumns(A, {"Name", "Source.Name"}), K = Table.SelectColumns(R, {"Source.Name", "Transform File"}), E = Table.ExpandTableColumn(K, "Transform File", Table.ColumnNames(F(Folder{0}[Content]))) in Table.TransformColumnTypes(E, {{"Source.Name", type text}, {"Id", Int64.Type}, {"Amount", type number}, {"Qty", Int64.Type}, {"Day", type date}})"#,
    ),
    (
        "merge-expand",
        r#"Table.ExpandTableColumn(Table.NestedJoin(Source, {"Client"}, Clients, {"Client"}, "C", JoinKind.LeftOuter), "C", {"Name", "Segment"}, {"Name", "Segment"})"#,
    ),
    (
        "merge-count",
        r#"Table.AddColumn(Table.NestedJoin(Source, {"Client"}, Clients, {"Client"}, "C", JoinKind.LeftOuter), "Found", each Table.RowCount([C]))"#,
    ),
    (
        "merge-first",
        r#"Table.AddColumn(Table.NestedJoin(Source, {"Client"}, Clients, {"Client"}, "C", JoinKind.LeftOuter), "Name", each [C]{0}?[Name]?)"#,
    ),
    (
        "merge-sum",
        r#"Table.AddColumn(Table.NestedJoin(Source, {"Client"}, Clients, {"Client"}, "C", JoinKind.LeftOuter), "Limit", each List.Sum([C][Limit]))"#,
    ),
    (
        "group",
        r#"Table.Group(Source, {"Client"}, {{"Sum", each List.Sum([Amount]), type nullable number}, {"Mean", each List.Average([Amount]), type nullable number}, {"Rows", each Table.RowCount(_), Int64.Type}, {"Last", each List.Max([Day]), type nullable date}, {"Kinds", each Table.RowCount(Table.Distinct(_)), Int64.Type}})"#,
    ),
    (
        "group-where",
        r#"Table.Group(Source, {"Client"}, {{"Big", each List.Sum(Table.SelectRows(_, each [Amount] > 500)[Amount]), type nullable number}, {"N", each Table.RowCount(Table.SelectRows(_, each [Region] = "North")), Int64.Type}})"#,
    ),
    (
        "group-best",
        r#"Table.Group(Source, {"Client"}, {{"Best", each Table.Max(_, "Amount")[Note]}, {"First", each Table.First(Table.Sort(_, {{"Day", Order.Ascending}}))[Id]}})"#,
    ),
    (
        "group-texts",
        r#"Table.Group(Source, {"Client"}, {{"Regions", each Text.Combine(List.Distinct([Region]), ", "), type text}})"#,
    ),
    (
        "group-index",
        r#"Table.ExpandTableColumn(Table.Group(Source, {"Client"}, {{"All", each Table.AddIndexColumn(_, "Rank", 1, 1)}}), "All", {"Id", "Amount", "Rank"})"#,
    ),
    ("fill", r#"Table.FillDown(Source, {"Gap"})"#),
    (
        "replace",
        r#"Table.ReplaceValue(Source, "a", "b", Replacer.ReplaceText, {"Note", "Region"})"#,
    ),
    (
        "replace-each",
        r#"Table.ReplaceValue(Source, each [Region], each if [Region] = "North" then "N" else [Region], Replacer.ReplaceValue, {"Region"})"#,
    ),
    (
        "replace-from",
        r#"Table.ReplaceValue(Source, null, each [Client], Replacer.ReplaceValue, {"Gap"})"#,
    ),
    (
        "conditional",
        r#"Table.AddColumn(Source, "Size", each if [Amount] > 900 then "Large" else if [Amount] > 100 then "Medium" else if [Region] = "North" then "Small north" else "Small")"#,
    ),
    (
        "example",
        r#"Table.AddColumn(Source, "T", each let splitNote = Splitter.SplitTextByDelimiter("-", QuoteStyle.None)([Note]), splitClient = List.Reverse(Splitter.SplitTextByDelimiter("0", QuoteStyle.None)([Client])) in Text.Combine({Text.Upper(splitNote{0}?), " ", splitClient{0}?}), type text)"#,
    ),
    // custom columns
    (
        "date-texts",
        r#"Table.AddColumn(Source, "T", each Date.ToText([Day], "yyyy-MM") & " " & Date.MonthName([Day]) & " Q" & Text.From(Date.QuarterOfYear([Day])))"#,
    ),
    (
        "date-format",
        r#"Table.AddColumn(Source, "T", each Date.ToText([Day], [Format = "dd MMM yyyy", Culture = "en-US"]))"#,
    ),
    (
        "date-between",
        r#"Table.AddColumn(Source, "T", each Duration.Days(#date(2025, 12, 31) - [Day]) + Number.From([Day] >= #date(2024, 1, 1)))"#,
    ),
    (
        "date-parts",
        r##"Table.AddColumn(Source, "T", each #date(Date.Year([Day]), Date.Month([Day]), 1))"##,
    ),
    (
        "digits",
        r#"Table.AddColumn(Source, "T", each Text.Select([Client], {"0".."9"}))"#,
    ),
    (
        "remove-characters",
        r#"Table.AddColumn(Source, "T", each Text.Remove([Note], {"a".."c", "-"}))"#,
    ),
    (
        "position",
        r#"Table.AddColumn(Source, "T", each Text.Range([Note], Text.PositionOf([Note], "-") + 1, 2))"#,
    ),
    (
        "words",
        r#"Table.AddColumn(Source, "T", each Text.Combine(List.Transform(Text.Split([Note], "-"), Text.Proper), " "))"#,
    ),
    (
        "lookup-item",
        r#"Table.AddColumn(Source, "T", each Rates{[Code = [Code]]}[Rate])"#,
    ),
    (
        "lookup-outer",
        r#"Table.AddColumn(Source, "T", (r) => Rates{[Code = r[Code]]}?[Rate]?)"#,
    ),
    (
        "lookup-select",
        r#"Table.AddColumn(Source, "T", (r) => Table.SelectRows(Rates, each [Code] = r[Code]){0}[Rate])"#,
    ),
    (
        "lookup-sum",
        r#"Table.AddColumn(Source, "T", (r) => List.Sum(Table.SelectRows(Rates, each [Code] = r[Code] and [From] <= r[Day])[Rate]))"#,
    ),
    (
        "lookup-clients",
        r#"Table.AddColumn(Source, "T", (r) => Table.SelectRows(Clients, each [Client] = r[Client]){0}[Name])"#,
    ),
    (
        "lookup-lists",
        r#"let K = List.Buffer(Rates[Code]), V = List.Buffer(Rates[Rate]) in Table.AddColumn(Source, "T", each V{List.PositionOf(K, [Code])})"#,
    ),
    (
        "lookup-record",
        r#"let M = Record.FromList(Rates[Rate], Rates[Code]) in Table.AddColumn(Source, "T", each Record.FieldOrDefault(M, [Code], 0))"#,
    ),
    (
        "in-column",
        r#"Table.SelectRows(Source, each List.Contains(Rates[Code], [Code]))"#,
    ),
    (
        "in-list",
        r#"let K = List.Buffer(Clients[Client]) in Table.SelectRows(Source, each List.Contains(K, [Client]))"#,
    ),
    (
        "keywords",
        r#"Table.AddColumn(Source, "T", (r) => List.First(List.Select({"a1", "b2", "c3", "d4"}, each Text.Contains(r[Note], _)), "none"))"#,
    ),
    (
        "keywords-any",
        r#"let W = {"a1", "b2", "c3", "d4", "x5", "y6"} in Table.AddColumn(Source, "T", (r) => List.AnyTrue(List.Transform(W, each Text.Contains(r[Note], _))))"#,
    ),
    (
        "keywords-filter",
        r#"let W = List.Buffer({"a1", "b2", "c3", "d4", "x5", "y6"}) in Table.SelectRows(Source, (r) => List.AnyTrue(List.Transform(W, (w) => Text.Contains(r[Note], w, Comparer.OrdinalIgnoreCase))))"#,
    ),
    (
        "keywords-first",
        r#"let W = {"a1", "b2", "c3", "d4", "x5", "y6"} in Table.AddColumn(Source, "T", each let n = [Note] in List.First(List.Select(W, each Text.Contains(n, _))))"#,
    ),
    (
        "keywords-matches",
        r#"let W = {"a1", "b2", "c3", "d4", "x5", "y6"} in Table.AddColumn(Source, "T", (r) => List.MatchesAny(W, each Text.StartsWith(r[Note], _)))"#,
    ),
    (
        "proper",
        r#"Table.TransformColumns(Source, {{"Region", Text.Proper, type text}})"#,
    ),
    (
        "lookup-range",
        r#"let P = Table.Sort(Rates, {"From"}) in Table.AddColumn(Source, "T", (r) => List.Last(Table.SelectRows(P, each [From] <= r[Day])[Rate]))"#,
    ),
    (
        "lookup-between",
        r#"let P = Table.AddColumn(Rates, "To", each Date.AddDays([From], 30)) in Table.AddColumn(Source, "T", (r) => Table.SelectRows(P, each [From] <= r[Day] and [To] >= r[Day]){0}?[Rate]?)"#,
    ),
    (
        "field",
        r#"Table.AddColumn(Source, "T", each Record.Field(_, "Amount") * 2)"#,
    ),
    (
        "field-named",
        r#"Table.AddColumn(Source, "T", each Record.Field(_, if [Qty] > 5 then "Region" else "Client"))"#,
    ),
    (
        "row-list",
        r#"Table.AddColumn(Source, "T", each List.Sum(Record.ToList(Record.SelectFields(_, {"Amount", "Qty"}))))"#,
    ),
    (
        "row-nulls",
        r#"Table.AddColumn(Source, "T", each List.NonNullCount(Record.FieldValues(_)))"#,
    ),
    (
        "record",
        r#"Table.ExpandRecordColumn(Table.AddColumn(Source, "R", each [Net = [Amount] * 0.8, Tax = [Amount] - Net, Label = [Region] & "/" & [Client]]), "R", {"Net", "Tax", "Label"})"#,
    ),
    (
        "try-record",
        r#"Table.ExpandRecordColumn(Table.AddColumn(Source, "R", each try Number.From([Code])), "R", {"HasError", "Value"})"#,
    ),
    (
        "try-few-errors",
        r#"Table.ExpandRecordColumn(Table.AddColumn(Source, "R", each try Number.From([Gap])), "R", {"HasError", "Value"})"#,
    ),
    (
        "list-column",
        r#"Table.ExpandListColumn(Table.AddColumn(Source, "R", each {[Region], [Client]}), "R")"#,
    ),
    (
        "days-expanded",
        r##"Table.ExpandListColumn(Table.AddColumn(Table.FirstN(Source, 200000), "R", each List.Dates([Day], [Qty] + 1, #duration(1, 0, 0, 0))), "R")"##,
    ),
    (
        "transform-rows",
        r#"Table.FromRecords(Table.TransformRows(Source, each [Id = [Id], Net = [Amount] * 0.8, Region = Text.Upper([Region])]))"#,
    ),
    (
        "transform-by-row",
        r#"Table.FromRecords(Table.TransformRows(Source, (r) => Record.TransformFields(r, {{"Amount", each if r[Qty] > 5 then _ * 2 else _}})))"#,
    ),
    (
        "previous-row",
        r#"let I = Table.AddIndexColumn(Source, "I", 0, 1), B = Table.Buffer(I) in Table.AddColumn(I, "T", each if [I] = 0 then null else [Amount] - B{[I] - 1}[Amount])"#,
    ),
    (
        "previous-list",
        r#"let L = List.Buffer(Source[Amount]), I = Table.AddIndexColumn(Source, "I", 0, 1) in Table.AddColumn(I, "T", each try [Amount] - L{[I] - 1} otherwise null)"#,
    ),
    (
        "running-total",
        r#"let L = List.Buffer(Source[Amount]), G = List.Generate(() => [i = 0, s = L{0}], each [i] < List.Count(L), each [i = [i] + 1, s = [s] + L{i}], each [s]) in Table.FromColumns({Source[Id], G})"#,
    ),
    (
        "many-replacements",
        r#"let P = {{"a", "1"}, {"b", "2"}, {"c", "3"}} in Table.TransformColumns(Source, {{"Note", each List.Accumulate(P, _, (s, p) => Text.Replace(s, p{0}, p{1})), type text}})"#,
    ),
];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("m_rows_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let [dir, rows, rest @ ..] = args else {
        return Err("DIR ROWS [SECONDS] [rows] [NAME…]".into());
    };
    let rows: usize = rows.parse().map_err(|_| "ROWS: a number")?;
    let seconds: Option<u64> = rest.first().and_then(|s| s.parse().ok());
    let rest = rest.get(usize::from(seconds.is_some())..).unwrap_or_default();
    let by_rows = rest.first().is_some_and(|a| a == "rows");
    let only = rest.get(usize::from(by_rows)..).unwrap_or_default();
    let dir = PathBuf::from(dir).join(rows.to_string());
    write_files(&dir, rows).map_err(|e| format!("{}: {e}", dir.display()))?;
    let store = Arc::new(StepStore::new(64 << 30));
    let opts = SourceOptions {
        file_roots: vec![dir],
        culture: Some("en-US".into()),
        limits: Limits {
            max_millis: seconds.unwrap_or(60).saturating_mul(1000),
            max_steps: u64::MAX,
            max_rows: 100_000_000,
            max_bytes: 4 << 30,
            ..Limits::default()
        },
        by_rows,
        reuse: Some(StepReuse::new(Arc::clone(&store))),
        ..SourceOptions::default()
    };
    let read = |file: &str, types: &str| {
        format!(
            "Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"{file}.csv\"), [Delimiter = \",\", Encoding = 65001, QuoteStyle = QuoteStyle.None]), [PromoteAllScalars = true]), {{{types}}})"
        )
    };
    let of = |body: &str| {
        format!(
            "let Source = {}, Rates = {}, Clients = {}, Folder = #table({{\"Name\", \"Content\"}}, {{{}}}) in {body}",
            read(
                "sales",
                r#"{"Id", Int64.Type}, {"Client", type text}, {"Region", type text}, {"Code", type text}, {"Amount", type number}, {"Qty", Int64.Type}, {"Day", type date}, {"Note", type text}, {"Gap", type text}"#
            ),
            read(
                "rates",
                r#"{"Code", type text}, {"Rate", type number}, {"From", type date}"#
            ),
            read(
                "clients",
                r#"{"Client", type text}, {"Name", type text}, {"Segment", type text}, {"Limit", type number}"#
            ),
            (0..8)
                .map(|i| format!("{{\"part{i}.csv\", File.Contents(\"part{i}.csv\")}}"))
                .collect::<Vec<_>>()
                .join(", "),
        )
    };
    let warm =
        "#table({\"n\"}, {{Table.RowCount(Source) + Table.RowCount(Rates) + Table.RowCount(Clients)}})";
    load_m_with(&of(warm), &opts).map_err(|e| e.to_string())?;
    for (name, step) in STEPS {
        if !only.is_empty() && !only.iter().any(|o| o == name) {
            continue;
        }
        let mut opts = opts.clone();
        opts.reuse = Some(StepReuse::new(Arc::clone(&store)));
        let query = of(&format!("#table({{\"n\"}}, {{{{Table.RowCount({step})}}}})"));
        // the peak starts over at what is held now
        let _ = std::fs::write("/proc/self/clear_refs", "5");
        let held = memory("VmRSS:");
        let start = Instant::now();
        let done = load_m_with(&query, &opts);
        let seconds = start.elapsed().as_secs_f64();
        let error = done.err().map(|e| e.to_string()).unwrap_or_default();
        println!(
            "{name:<18} {seconds:>7.3} s  {:>6} MiB  {error}",
            memory("VmHWM:").saturating_sub(held)
        );
    }
    Ok(())
}

/// The files the steps read, unless they are there.
fn write_files(dir: &Path, rows: usize) -> std::io::Result<()> {
    if dir.join("done").exists() {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    const REGIONS: [&str; 5] = ["North", "South", "East", "West", "Centre"];
    let day = |i: usize| format!("20{:02}-{:02}-{:02}", 20 + i % 6, 1 + i % 12, 1 + i % 28);
    let mut out = String::from("Code,Rate,From\n");
    for i in 0..200 {
        let _ = writeln!(out, "K{i},{}.{:02},{}", 1 + i % 9, i % 100, day(i));
    }
    std::fs::write(dir.join("rates.csv"), &out)?;
    out = String::from("Client,Name,Segment,Limit\n");
    for i in 0..10_000 {
        let _ = writeln!(out, "C{i:05},Client {i},S{},{}", i % 7, 100 + i % 900);
    }
    std::fs::write(dir.join("clients.csv"), &out)?;
    out = String::from("Id,Client,Region,Code,Amount,Qty,Day,Note,Gap\n");
    for i in 0..rows {
        // a step without a period shorter than the file
        let x = i.wrapping_mul(2_654_435_761) >> 7;
        let gap = if x % 4 == 0 {
            format!("g{}", x % 50)
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            "{i},C{:05},{},K{},{}.{:02},{},{},a{}-{}-c{},{gap}",
            x % 10_000,
            REGIONS.get(x % 5).unwrap_or(&""),
            x % 200,
            x % 1000,
            x % 100,
            x % 10,
            day(x),
            x % 9,
            x % 1000,
            x % 77,
        );
    }
    std::fs::write(dir.join("sales.csv"), &out)?;
    for part in 0..8usize {
        out = String::from("Id,Client,Region,Amount,Qty,Day\n");
        for i in 0..rows / 8 {
            let x = i.wrapping_mul(2_654_435_761) >> 7;
            let _ = writeln!(
                out,
                "{i},C{:05},{},{}.{:02},{},{}",
                x % 10_000,
                REGIONS.get((x + part) % 5).unwrap_or(&""),
                x % 1000,
                x % 100,
                x % 10,
                day(x),
            );
        }
        std::fs::write(dir.join(format!("part{part}.csv")), &out)?;
    }
    std::fs::write(dir.join("done"), "")
}

/// A line of this process' status, in MiB (0 elsewhere than on Linux).
fn memory(line: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            let kib = s.lines().find_map(|l| l.strip_prefix(line))?;
            kib.trim().trim_end_matches("kB").trim().parse::<u64>().ok()
        })
        .unwrap_or(0)
        / 1024
}
