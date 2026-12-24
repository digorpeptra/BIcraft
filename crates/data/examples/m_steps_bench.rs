//! Dev aid: Power Query steps over large local files (G248), evaluated as an editor preview of the
//! last step and as a refresh evaluate them.
//!
//! ```text
//! cargo run --release -p bicraft-data --example m_steps_bench -- [ROWS] [DIR] [SHAPE]
//! ```
//!
//! Five queries over generated CSV files, written into `DIR` (a temporary folder, removed at the end, when omitted):
//! `steps`, the 30 applied steps of the editor's speed test (`crates/ui/src/tests/pq_speed_tests.rs`:
//! filters, added columns, a merge with a small table, a group by); `wide`, 24 columns with a type
//! change on each, a filter and a computed column; `merge`, two large tables joined on a key, one
//! column expanded, then grouped; `group`, row functions with `let`, `try`, `is`, a list and an
//! optional field, then a group by with eight aggregations; `shape`, tables combined,
//! columns split, put together, unpivoted and pivoted, a full join; then the queries of [`ONE_STEP`], one
//! kind of step each. Each runs three times per form, on columns and row by row
//! (`SourceOptions::by_rows`); every run is printed. The numbers are indicative: they measure this
//! machine in its current state.
//!
//! `SHAPE` = `write` only writes the files, and beside them each query as a `.m` file (with
//! `rows`, the steps before the group by, and `names`, one text per order), for the engine's
//! `refresh_bench`. `SHAPE` = `edit` times the last step of `steps` shown by a session that keeps
//! step tables (G244): first, then after an edit of the group by, of the step above it, and of the
//! one three steps above it.

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use bicraft_data::m::{StepReuse, StepStore, load_m_with};
use bicraft_data::{Limits, SourceOptions};

const RUNS: usize = 3;

/// The steps of the editor's speed test after `Source`.
const STEPS: &str = r#"
    Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars = true]),
    Typed = Table.TransformColumnTypes(Promoted, {{"Id", Int64.Type}, {"Product", type text}, {"Region", type text}, {"Amount", type number}, {"Qty", Int64.Type}, {"Date", type date}}),
    Kept = Table.SelectRows(Typed, each [Qty] > 1),
    Total = Table.AddColumn(Kept, "Total", each [Amount] * [Qty], type number),
    Year = Table.AddColumn(Total, "Year", each Date.Year([Date]), Int64.Type),
    Item = Table.RenameColumns(Year, {{"Product", "Item"}}),
    Priced = Table.SelectRows(Item, each [Amount] > 5),
    Band = Table.AddColumn(Priced, "Band", each if [Total] > 100 then "High" else "Low", type text),
    Upper = Table.TransformColumns(Band, {{"Item", Text.Upper, type text}}),
    Merged = Table.NestedJoin(Upper, {"Region"}, Regions, {"Region"}, "R", JoinKind.LeftOuter),
    Expanded = Table.ExpandTableColumn(Merged, "R", {"Country"}, {"Country"}),
    Nation = Table.RenameColumns(Expanded, {{"Country", "Nation"}}),
    Big = Table.AddColumn(Nation, "Big", each [Qty] >= 5, type logical),
    YearText = Table.TransformColumnTypes(Big, {{"Year", type text}}),
    Dropped = Table.RemoveColumns(YearText, {"Big"}),
    Known = Table.SelectRows(Dropped, each [Nation] <> null),
    Half = Table.AddColumn(Known, "Half", each [Total] / 2, type number),
    Ordered = Table.ReorderColumns(Half, {"Id", "Item", "Region", "Nation", "Amount", "Qty", "Total", "Half", "Date", "Year", "Band"}),
    HalfTotal = Table.RenameColumns(Ordered, {{"Half", "HalfTotal"}}),
    Grouped = Table.Group(HalfTotal, {"Region", "Band"}, {{"Rows", each Table.RowCount(_), Int64.Type}, {"Sum", each List.Sum([Total]), type number}}),
    Sorted = Table.Sort(Grouped, {{"Sum", Order.Descending}}),
    Avg = Table.AddColumn(Sorted, "Avg", each [Sum] / [Rows], type number),
    Rounded = Table.TransformColumns(Avg, {{"Avg", each Number.Round(_, 2), type number}}),
    Count = Table.RenameColumns(Rounded, {{"Rows", "Count"}}),
    Some = Table.SelectRows(Count, each [Count] > 0),
    Rank = Table.AddIndexColumn(Some, "Rank", 1, 1, Int64.Type),
    CountNumber = Table.TransformColumnTypes(Rank, {{"Count", type number}}),
    Lower = Table.TransformColumns(CountNumber, {{"Band", Text.Lower, type text}}),
    Final = Table.RenameColumns(Lower, {{"Band", "Level"}})
in
    Final"#;

/// Row functions and aggregations after the typed `Orders`.
const GROUP: &str = r#"
    Net = Table.AddColumn(Orders, "Net", each let v = [Value], fee = v * 0.02 in if v is number then v - fee else null, type number),
    Rate = Table.AddColumn(Net, "Rate", each try Number.Mod([Order], [Client]) otherwise 0, type number),
    Chosen = Table.SelectRows(Rate, each not List.Contains({3, 5, 8, 13, 21}, [Client]) and [Closed]? = null),
    Grouped = Table.Group(Chosen, {"Client"}, {
        {"Rows", each Table.RowCount(_), Int64.Type}, {"Orders", each List.Count(List.Distinct([Order])), Int64.Type},
        {"Sum", each List.Sum([Value]), type number}, {"Average", each List.Average([Net]), type number},
        {"Min", each List.Min([Value]), type number}, {"Max", each List.Max([Value]), type number},
        {"First", each List.Min([Order]), Int64.Type}, {"Rates", each List.Sum([Rate]), type number}})
in
    Grouped"#;

/// Steps that reshape and put together `Orders` and `Clients`.
const SHAPE: &str = r#"
    Twice = Table.Combine({Orders, Table.FirstN(Orders, 100000)}),
    Split = Table.SplitColumn(Table.TransformColumnTypes(Twice, {{"Value", type text}}, "en-US"), "Value", Splitter.SplitTextByDelimiter("."), {"Whole", "Cents"}),
    Code = Table.CombineColumns(Split, {"Whole", "Cents"}, Combiner.CombineTextByDelimiter("/"), "Code"),
    Joined = Table.Join(Code, {"Client"}, Table.PrefixColumns(Clients, "c"), {"c.Client"}, JoinKind.FullOuter),
    Long = Table.UnpivotOtherColumns(Joined, {"Order", "Client"}, "Field", "Text"),
    Wide = Table.Pivot(Long, {"Code", "c.Name", "c.Segment"}, "Field", "Text", List.Max)
in
    Wide"#;

/// One kind of step each, over the typed `Orders`: a name, and the steps to `Out`.
const ONE_STEP: &[(&str, &str)] = &[
    (
        "catch",
        r#"Out = Table.AddColumn(Orders, "x", each try Number.From([Value]) + 1 catch (e) => -1)"#,
    ),
    (
        "tried",
        r#"Out = Table.AddColumn(Orders, "x", each let t = try [Order] / ([Client] + 1) in if t[HasError] then null else t[Value])"#,
    ),
    (
        "lists",
        r#"Most = Table.AddColumn(Orders, "x", each List.Max({[Order], [Client], [Value]})),
    Out = Table.AddColumn(Most, "y", each Text.Combine({Text.From([Order]), Text.From([Client])}, "-"))"#,
    ),
    (
        "calls",
        r#"Net = (v, rate) => if v = null then null else v * (1 - rate),
    Out = Table.AddColumn(Orders, "x", each Net([Value], 0.2))"#,
    ),
    (
        "parts",
        r#"Out = Table.AddColumn(Orders, "x", each Text.Split(Text.From([Value]), "."){0})"#,
    ),
    (
        "records",
        r#"Made = Table.AddColumn(Orders, "r", each [a = [Value] * 2, b = [Order] + [Client]]),
    Out = Table.ExpandRecordColumn(Made, "r", {"a", "b"})"#,
    ),
    (
        "ratio",
        r#"Out = Table.Group(Orders, {"Client"}, {{"x", each List.Sum([Value]) / List.Sum([Order]), type number}, {"y", each List.Max([Value]) - List.Min([Value]), type number}})"#,
    ),
    (
        "inner",
        r#"Out = Table.Group(Orders, {"Client"}, {{"x", each List.Sum(List.Transform([Value], each _ * 2)), type number}})"#,
    ),
    (
        "texts",
        r#"Named = Table.TransformColumnTypes(Orders, {{"Order", type text}}),
    Out = Table.Group(Named, {"Client"}, {{"x", each Text.Combine([Order], ", "), type text}})"#,
    ),
    (
        "picked",
        r#"Out = Table.Group(Orders, {"Client"}, {{"x", each List.Sum(Table.SelectRows(_, each [Value] > 300)[Value]), type number}})"#,
    ),
    (
        "nocase",
        r#"Named = Table.AddColumn(Orders, "Name", each (if Number.IsOdd([Order]) then "CLIENT " else "Client ") & Text.From([Client])),
    Out = Table.Group(Named, {"Name"}, {{"x", each List.Sum([Value]), type number}}, GroupKind.Global, Comparer.OrdinalIgnoreCase)"#,
    ),
    (
        "alike",
        r#"Named = Table.AddColumn(Orders, "Name", each (if Number.IsOdd([Order]) then "CLIENT " else "Client ") & Text.From([Client])),
    Out = Table.Distinct(Named, {"Name", Comparer.OrdinalIgnoreCase})"#,
    ),
    (
        "lengths",
        r#"Named = Table.TransformColumnTypes(Orders, {{"Order", type text}, {"Client", type text}}),
    One = Table.SplitColumn(Named, "Order", Splitter.SplitTextByPositions({0, 2}), {"a", "b"}),
    Out = Table.SplitColumn(One, "Client", Splitter.SplitTextByLengths({1, 2}), {"c", "d"})"#,
    ),
    (
        "ends",
        r#"Named = Table.TransformColumnTypes(Orders, {{"Order", type text}, {"Client", type text}}),
    One = Table.SplitColumn(Named, "Order", Splitter.SplitTextByPositions({0, 2}, true), {"a", "b"}),
    Out = Table.SplitColumn(One, "Client", Splitter.SplitTextByRepeatedLengths(2), {"c", "d"})"#,
    ),
    (
        "merged",
        r#"Named = Table.TransformColumnTypes(Orders, {{"Order", type text}, {"Client", type text}}),
    Out = Table.CombineColumns(Named, {"Order", "Client"}, each Text.Combine(List.Reverse(_), "/"), "x")"#,
    ),
    (
        "local",
        r#"Block = Table.AddColumn(Orders, "Block", each Number.IntegerDivide([Order], 5)),
    Out = Table.Group(Block, {"Block"}, {{"x", each List.Sum([Value]), type number}}, GroupKind.Local)"#,
    ),
];

const CSV: &str = "[Delimiter = \",\", Encoding = 65001, QuoteStyle = QuoteStyle.None]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("m_steps_bench: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let rows = match args.first().map(String::as_str) {
        None => 1_000_000,
        Some(n) => n.parse::<usize>().map_err(|_| format!("not a row count: {n}"))?,
    };
    // without a folder given, one of its own, removed at the end
    let given = args.get(1).map(std::path::PathBuf::from);
    let own = given.is_none().then(|| tempdir::TempDir::new("bench"));
    let dir = given
        .or_else(|| own.as_ref().map(|d| d.to_path_buf()))
        .unwrap_or_default();
    let only = args.get(2).map(String::as_str);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    write_files(&dir, rows).map_err(|e| e.to_string())?;
    println!(
        "{rows} rows, {} threads",
        std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get)
    );
    let regions = "let Source = Csv.Document(File.Contents(\"regions.csv\"), [Delimiter = \",\", Encoding = 65001]), Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars = true]) in Promoted";
    let source = |file: &str| format!("Csv.Document(File.Contents(\"{file}\"), {CSV})");
    let steps = format!("let\n    Source = {},{STEPS}", source("sales.csv"));
    let types: Vec<String> = (0..24)
        .map(|c| format!("{{\"C{c}\", {}}}", wide_type(c)))
        .collect();
    let wide = format!(
        "let\n    Source = {},\n    Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars = true]),\n    \
         Typed = Table.TransformColumnTypes(Promoted, {{{}}}),\n    \
         Kept = Table.SelectRows(Typed, each [C0] > 10 and [C1] <> null),\n    \
         Ratio = Table.AddColumn(Kept, \"Ratio\", each [C1] / ([C0] + 1), type number),\n    \
         Less = Table.RemoveColumns(Ratio, {{\"C22\", \"C23\"}})\nin\n    Less",
        source("wide.csv"),
        types.join(", ")
    );
    let read = |file: &str, types: &str| {
        format!(
            "Table.TransformColumnTypes(Table.PromoteHeaders({}, [PromoteAllScalars = true]), {types})",
            source(file)
        )
    };
    let merge = format!(
        "let\n    Orders = {},\n    Clients = {},\n    \
         Merged = Table.NestedJoin(Orders, {{\"Client\"}}, Clients, {{\"Client\"}}, \"C\", JoinKind.LeftOuter),\n    \
         Expanded = Table.ExpandTableColumn(Merged, \"C\", {{\"Name\", \"Segment\"}}, {{\"Name\", \"Segment\"}}),\n    \
         Grouped = Table.Group(Expanded, {{\"Name\"}}, {{{{\"Value\", each List.Sum([Value]), type number}}}})\nin\n    Grouped",
        read(
            "orders.csv",
            "{{\"Order\", Int64.Type}, {\"Client\", Int64.Type}, {\"Value\", type number}}"
        ),
        read(
            "clients.csv",
            "{{\"Client\", Int64.Type}, {\"Name\", type text}, {\"Segment\", type text}}"
        )
    );
    let orders = read(
        "orders.csv",
        "{{\"Order\", Int64.Type}, {\"Client\", Int64.Type}, {\"Value\", type number}}",
    );
    let group = format!("let\n    Orders = {orders},{GROUP}");
    let shape = format!(
        "let\n    Orders = {},\n    Clients = {},{SHAPE}",
        read(
            "orders.csv",
            "{{\"Order\", Int64.Type}, {\"Client\", Int64.Type}, {\"Value\", type number}}"
        ),
        read(
            "clients.csv",
            "{{\"Client\", Int64.Type}, {\"Name\", type text}, {\"Segment\", type text}}"
        )
    );
    if only == Some("write") {
        let own = |q: &str| q.replacen("let\n", &format!("let\n    Regions = {regions},\n"), 1);
        let before = steps.split("    Grouped = ").next().unwrap_or_default();
        let before = before.trim_end().trim_end_matches(',');
        let names = format!(
            "let\n    Orders = {},\n    \
             Ref = Table.AddColumn(Orders, \"Ref\", each \"Order \" & Text.From([Order]) & \"/\" & Text.From([Client]), type text)\nin\n    Ref",
            read(
                "orders.csv",
                "{{\"Order\", Int64.Type}, {\"Client\", Int64.Type}, {\"Value\", type number}}"
            )
        );
        for (name, query) in [
            ("steps", own(&steps)),
            ("rows", own(&format!("{before}\nin\n    HalfTotal"))),
            ("wide", wide),
            ("merge", merge),
            ("group", group),
            ("shape", shape),
            ("names", names),
        ] {
            std::fs::write(dir.join(format!("{name}.m")), query).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let columns = SourceOptions {
        file_roots: vec![dir],
        shared: vec![("Regions".into(), regions.into())],
        limits: Limits {
            max_millis: 0,
            max_steps: u64::MAX,
            ..Limits::default()
        },
        ..SourceOptions::default()
    };
    if only == Some("edit") {
        return edit(&steps, &columns);
    }
    let by_rows = SourceOptions {
        by_rows: true,
        ..columns.clone()
    };
    let one_step: Vec<String> = ONE_STEP
        .iter()
        .map(|(_, steps)| format!("let\n    Orders = {orders},\n    {steps}\nin\n    Out"))
        .collect();
    let named = [
        ("steps", &steps),
        ("wide", &wide),
        ("merge", &merge),
        ("group", &group),
        ("shape", &shape),
    ];
    let one_step = ONE_STEP.iter().map(|(name, _)| *name).zip(&one_step);
    for (name, query) in named.into_iter().chain(one_step) {
        if only.is_some_and(|o| o != name) {
            continue;
        }
        for (form, m) in [
            ("preview", format!("Table.FirstN({query}, 200)")),
            ("whole", query.clone()),
        ] {
            let mut tables = Vec::new();
            for (how, opts) in [("rows", &by_rows), ("columns", &columns)] {
                let mut line = format!("{name:<8} {form:<8} {how:<8}");
                for run in 0..RUNS {
                    let t = Instant::now();
                    let table = load_m_with(&m, opts).map_err(|e| format!("{name}: {e}"))?;
                    line.push_str(&format!(" {:>7.3} s", t.elapsed().as_secs_f64()));
                    if run == 0 {
                        tables.push(table);
                    }
                }
                println!("{line}");
            }
            if tables.first() != tables.last() {
                return Err(format!("{name} {form}: the two ways give different tables"));
            }
        }
    }
    Ok(())
}

/// Shows the last step of `steps` first, then after an edit of a step on the rows.
fn edit(steps: &str, opts: &SourceOptions) -> Result<(), String> {
    let edits = [
        ("first", "", ""),
        ("group by", "List.Sum([Total])", "List.Sum([HalfTotal])"),
        ("one above", "\"HalfTotal\"}}", "\"Moitie\"}}"),
        ("three above", "each [Total] / 2", "each [Total] / 4"),
    ];
    let mut lines: Vec<String> = edits.iter().map(|(name, ..)| format!("{name:<12}")).collect();
    let mut kept = String::new();
    for _ in 0..5 {
        let store = Arc::new(StepStore::new(128 << 20));
        for ((name, from, to), line) in edits.iter().zip(&mut lines) {
            let query = steps.replacen(from, to, 1);
            let shown = format!("let\n    __p =\n{query}\nin\n    Table.FirstN(__p, 1001)");
            let opts = SourceOptions {
                reuse: Some(StepReuse::new(Arc::clone(&store))),
                ..opts.clone()
            };
            let t = Instant::now();
            let got = load_m_with(&shown, &opts).map_err(|e| format!("{name}: {e}"))?;
            line.push_str(&format!(" {:>6.3} s", t.elapsed().as_secs_f64()));
            kept = format!("{} tables kept, {} MiB", store.len(), store.bytes() >> 20);
            if got
                != load_m_with(&shown, &SourceOptions { reuse: None, ..opts }).map_err(|e| e.to_string())?
            {
                return Err(format!("{name}: another table than without kept ones"));
            }
        }
    }
    println!("{}\n{kept}", lines.join("\n"));
    Ok(())
}

/// The M type of column `c` of `wide.csv`.
fn wide_type(c: usize) -> &'static str {
    match c % 6 {
        0 => "Int64.Type",
        1 => "type number",
        2 => "type text",
        3 => "type date",
        4 => "Currency.Type",
        _ => "type logical",
    }
}

fn write_files(dir: &Path, rows: usize) -> std::io::Result<()> {
    let create = |name: &str| std::fs::File::create(dir.join(name)).map(std::io::BufWriter::new);
    let mut w = create("sales.csv")?;
    writeln!(w, "Id,Product,Region,Amount,Qty,Date")?;
    for i in 0..rows {
        writeln!(
            w,
            "{i},Product {},Region {},{}.{},{},2024-{:02}-{:02}",
            (i * 7) % 500,
            i % 12,
            (i * 37) % 1000,
            i % 10,
            i % 9 + 1,
            i % 12 + 1,
            i % 28 + 1
        )?;
    }
    w.flush()?;
    let mut w = create("regions.csv")?;
    writeln!(w, "Region,Country")?;
    for i in 0..12 {
        writeln!(w, "Region {i},Country {}", i % 4)?;
    }
    w.flush()?;
    // a quarter of the rows: about as many cells as `sales.csv`
    let mut w = create("wide.csv")?;
    let names: Vec<String> = (0..24).map(|c| format!("C{c}")).collect();
    writeln!(w, "{}", names.join(","))?;
    for i in 0..rows / 4 {
        for c in 0..24 {
            if c > 0 {
                write!(w, ",")?;
            }
            match c % 6 {
                0 => write!(w, "{}", (i * 31 + c) % 100_000)?,
                1 => write!(w, "{}.{:03}", (i + c) % 5000, i % 1000)?,
                2 => write!(w, "Label {}", (i * 13 + c) % 2000)?,
                3 => write!(w, "20{:02}-{:02}-{:02}", i % 25, i % 12 + 1, i % 28 + 1)?,
                4 => write!(w, "{}.{:02}", (i * 7) % 900, i % 100)?,
                _ => write!(
                    w,
                    "{}",
                    if (i + c).is_multiple_of(3) {
                        "true"
                    } else {
                        "false"
                    }
                )?,
            }
        }
        writeln!(w)?;
    }
    w.flush()?;
    let clients = (rows / 5).max(1);
    let mut w = create("orders.csv")?;
    writeln!(w, "Order,Client,Value")?;
    for i in 0..rows {
        writeln!(w, "{i},{},{}.{}", (i * 7919) % clients, i % 777, i % 10)?;
    }
    w.flush()?;
    let mut w = create("clients.csv")?;
    writeln!(w, "Client,Name,Segment")?;
    for i in 0..clients {
        writeln!(w, "{i},Client {},Segment {}", i % 40_000, i % 9)?;
    }
    w.flush()
}
