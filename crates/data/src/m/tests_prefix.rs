//! `Table.FirstN` with a literal count evaluates only the first rows of the steps that allow it
//! (`eval/prefix.rs`): the same rows as the whole evaluation cut afterwards, and less work.

use super::*;
use crate::tempdir::TempDir;

/// Rows of the generated CSV file.
const CSV_ROWS: usize = 20_000;

fn csv_file(dir: &TempDir) -> String {
    let mut text = String::from("Id,Name,Amount,Group\r\n");
    for i in 1..=CSV_ROWS {
        // empty groups for Table.FillDown, a quoted name with the delimiter now and then
        let group = if i % 3 == 0 {
            String::new()
        } else {
            format!("G{}", i % 7)
        };
        let name = if i % 11 == 0 {
            format!("\"N, {i}\"")
        } else {
            format!("N{i}")
        };
        text.push_str(&format!("{i},{name},{}.{},{group}\r\n", i % 97, i % 10));
    }
    let path = dir.join("rows.csv");
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().replace('\\', "/")
}

fn options(dir: &TempDir) -> SourceOptions {
    SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    }
}

/// The first `n` rows of `q` against the whole of `q` cut to `n` rows (`Table.Buffer` is
/// evaluated whole).
fn same_first_rows(q: &str, n: usize, opts: &SourceOptions) {
    let first = load_m_with(&format!("Table.FirstN({q}, {n})"), opts);
    let whole = load_m_with(&format!("Table.FirstN(Table.Buffer({q}), {n})"), opts);
    match (&first, &whole) {
        (Ok(a), Ok(b)) => {
            assert_eq!(a, b, "{q} (first {n})");
        }
        _ => panic!("first rows {first:?}\nwhole {whole:?}\n{q} (first {n})"),
    }
}

#[test]
fn the_first_rows_are_those_of_the_whole_evaluation() {
    let dir = TempDir::new("prefix-same");
    let path = csv_file(&dir);
    let opts = options(&dir);
    let source = format!(
        "Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Columns = 4, Encoding = 65001, QuoteStyle = QuoteStyle.Csv])"
    );
    let typed = format!(
        "Table.TransformColumnTypes(Table.PromoteHeaders({source}, [PromoteAllScalars = true]), \
         {{{{\"Id\", Int64.Type}}, {{\"Amount\", type number}}}})"
    );
    let steps = |last: &str| format!("let Source = {typed}, Step = {last} in Step");
    let queries = [
        source.clone(),
        format!("Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Encoding = 65001])"),
        typed.clone(),
        steps("Table.AddColumn(Source, \"Twice\", each [Amount] * 2, type number)"),
        // a step whose function reads the whole of an earlier step
        steps("Table.AddColumn(Source, \"Rows\", each Table.RowCount(Source))"),
        steps("Table.SelectRows(Source, each [Amount] > 50)"),
        steps("Table.SelectRows(Source, each Number.Mod([Id], 1000) = 0)"),
        steps("Table.SelectRows(Source, each [Id] > 19990)"),
        steps("Table.SelectRows(Source, each [Id] < 0)"),
        steps("Table.Skip(Source, 5)"),
        steps("Table.RemoveFirstN(Source)"),
        steps("Table.FirstN(Source, 3)"),
        steps("Table.FillDown(Source, {\"Group\"})"),
        steps("Table.AddIndexColumn(Source, \"Index\", 10, 2)"),
        steps("Table.RenameColumns(Table.RemoveColumns(Source, {\"Name\"}), {{\"Group\", \"G\"}})"),
        steps("Table.ReplaceValue(Source, \"\", \"none\", Replacer.ReplaceValue, {\"Group\"})"),
        steps("Table.TransformColumns(Source, {{\"Name\", Text.Upper}})"),
        steps("Table.Sort(Source, {{\"Amount\", Order.Descending}, {\"Id\", Order.Ascending}})"),
        steps("Table.Group(Source, {\"Group\"}, {{\"Rows\", each Table.RowCount(_), Int64.Type}})"),
        // a sort after added columns, with ties (kept in their input order), on the added
        // column, by a key function, by a comparer, on a column that does not exist
        steps("Table.Sort(Table.AddColumn(Source, \"X\", each [Id] * 3), {\"Group\"})"),
        steps(
            "Table.Sort(Table.AddColumn(Table.AddColumn(Source, \"X\", each [Id] * 3), \"Y\", each 1),              {{\"Amount\", Order.Descending}, \"Group\"})",
        ),
        steps("Table.Sort(Table.AddColumn(Source, \"X\", each -[Id]), {\"X\"})"),
        steps("Table.Sort(Table.AddColumn(Source, \"X\", each [Id]), each [Amount])"),
        steps("Table.Sort(Source, (a, b) => Value.Compare(a[Group], b[Group]))"),
        steps("Table.Sort(Table.Sort(Source, {\"Amount\"}), {{\"Group\", Order.Descending}})"),
        steps("Table.FirstN(Table.Sort(Source, {\"Name\"}), 30)"),
        steps(
            "Table.SelectRows(Table.AddColumn(Table.Skip(Source, 2), \"X\", each [Id] * 3), each [X] > 30)",
        ),
        steps("Table.SplitColumn(Source, \"Name\", Splitter.SplitTextByDelimiter(\",\"), {\"a\", \"b\"})"),
        steps("Table.SplitColumn(Source, \"Name\", Splitter.SplitTextByDelimiter(\",\"))"),
        steps(
            "Table.CombineColumns(Source, {\"Name\", \"Group\"}, Combiner.CombineTextByDelimiter(\"-\"), \"M\")",
        ),
        steps("Table.DemoteHeaders(Source)"),
        steps("Table.RemoveLastN(Source, 19990)"),
        steps("Table.RemoveLastN(Source, 3)"),
        steps("Table.Range(Source, 15, 4000)"),
        steps("Table.Range(Source, 19995)"),
        steps("Table.AlternateRows(Source, 2, 3, 2)"),
        steps("Table.AlternateRows(Source, 0, 1, 1)"),
        steps("Table.AlternateRows(Source, 19000, 1, 0)"),
        steps("Table.Distinct(Source, {\"Group\"})"),
        steps("Table.Distinct(Source, {\"Name\"})"),
        steps("Table.Unpivot(Source, {\"Name\", \"Group\"}, \"a\", \"v\")"),
        steps("Table.UnpivotOtherColumns(Source, {\"Id\"}, \"a\", \"v\")"),
        steps(
            "Table.RemoveRowsWithErrors(Table.AddColumn(Source, \"E\", each if [Id] > 5 then error \"x\" else 1))",
        ),
        steps(
            "Table.SelectRowsWithErrors(Table.AddColumn(Source, \"E\", each if [Id] > 9999 then error \"x\" else 1), {\"E\"})[[Id]]",
        ),
        steps(
            "Table.ExpandListColumn(Table.AddColumn(Source, \"L\", each List.Numbers(0, Number.Mod([Id], 4))), \"L\")",
        ),
        steps(
            "Table.Combine({Table.FirstN(Source, 5), Table.RenameColumns(Source, {{\"Name\", \"Other\"}}), Source})",
        ),
        steps(
            "Table.Combine({Table.SelectRows(Source, each [Id] > 19998), Source, Table.FromColumns({{1}}, {\"New\"})})",
        ),
        steps(
            "Table.ExpandTableColumn(Table.NestedJoin(Source, {\"Group\"}, Table.FirstN(Source, 40), {\"Group\"}, \"R\"), \"R\", {\"Id\"}, {\"R.Id\"})",
        ),
        steps(
            "Table.ExpandTableColumn(Table.NestedJoin(Source, {\"Id\"}, Table.LastN(Source, 40), {\"Id\"}, \"R\", JoinKind.Inner), \"R\", {\"Name\"}, {\"R.Name\"})",
        ),
        steps(
            "Table.RemoveColumns(Table.NestedJoin(Source, {\"Id\"}, Table.Skip(Source, 3), {\"Id\"}, \"R\", JoinKind.LeftAnti), {\"R\"})",
        ),
        steps(
            "Table.ExpandTableColumn(Table.NestedJoin(Table.FirstN(Source, 9), {\"Id\"}, Table.Skip(Source, 5), {\"Id\"}, \"R\", JoinKind.FullOuter), \"R\", {\"Name\"}, {\"R.Name\"})",
        ),
        steps(
            "Table.ExpandTableColumn(Table.NestedJoin(Table.FirstN(Source, 9), {\"Id\"}, Table.Skip(Source, 5), {\"Id\"}, \"R\", JoinKind.RightOuter), \"R\", {\"Name\"}, {\"R.Name\"})",
        ),
        steps(
            "Table.Join(Source, {\"Id\"}, Table.PrefixColumns(Source, \"r\"), {\"r.Id\"}, JoinKind.FullOuter)",
        ),
        // a right row without a match is after every left row
        steps(
            "Table.ExpandTableColumn(Table.NestedJoin(Source, {\"Id\"}, Table.AddColumn(Table.LastN(Source, 40), \"k\", each if [Id] > 19980 then -1 else [Id]), {\"k\"}, \"R\", JoinKind.RightOuter), \"R\", {\"Name\"}, {\"R.Name\"})",
        ),
        // generated as the UI speed test's table is
        "let n = List.Numbers(1, 5000), t = Table.FromColumns({n, List.Transform(n, each \
         \"P\" & Text.From(Number.Mod(_ * 7, 50))), List.Transform(n, each Number.Mod(_, 9))}, \
         {\"Id\", \"Product\", \"Qty\"}) in t"
            .to_string(),
        // lists of different lengths: the shorter ones are padded with nulls
        "Table.FromColumns({List.Numbers(1, 3), List.Numbers(1, 2000, 2)})".to_string(),
    ];
    for q in &queries {
        for n in [0, 1, 7, 1000, 25_000] {
            same_first_rows(q, n, &opts);
        }
    }
}

#[test]
fn a_filter_reads_every_row_when_the_first_ones_do_not_give_enough() {
    let opts = SourceOptions::default();
    // the rows kept are past the first two tries (8,192 and 131,072 rows)
    let q = "Table.SelectRows(Table.FromColumns({List.Numbers(1, 200000)}, {\"Id\"}), each [Id] > 199990)";
    same_first_rows(q, 5, &opts);
    let t = load_m_with(&format!("Table.FirstN({q}, 5)"), &opts).unwrap();
    assert_eq!(t.columns().first().map(|c| c.values.len()), Some(5));
}

/// A full join of the first left rows says "without a match" of right rows whose match is further down:
/// a step that drops rows must not be given those.
#[test]
fn a_filter_over_a_full_join_takes_no_row_whose_match_was_not_read() {
    let opts = options(&TempDir::new("prefix-full-join"));
    // more left rows than a join tries first, the right ones among them
    let table = |c: &str, from: usize| format!("Table.FromColumns({{{{{from}..150000}}}}, {{\"{c}\"}})");
    let (left, right) = (table("Id", 1), table("Key", 140_000));
    let nested = format!(
        "Table.ExpandTableColumn(Table.NestedJoin({left}, {{\"Id\"}}, {right}, {{\"Key\"}}, \"R\", \
         JoinKind.FullOuter), \"R\", {{\"Key\"}}, {{\"Key\"}})"
    );
    let flat = format!("Table.Join({left}, {{\"Id\"}}, {right}, {{\"Key\"}}, JoinKind.FullOuter)");
    for joined in [nested, flat] {
        same_first_rows(
            &format!("Table.SelectRows({joined}, each [Id] = null)"),
            10,
            &opts,
        );
        same_first_rows(&joined, 10, &opts);
    }
}

#[test]
fn shared_queries_are_read_for_their_first_rows_too() {
    let opts = SourceOptions {
        shared: vec![(
            "Base".into(),
            "Table.FromColumns({List.Numbers(1, 3000)}, {\"Id\"})".into(),
        )],
        ..SourceOptions::default()
    };
    same_first_rows("Table.AddColumn(Base, \"Next\", each [Id] + 1)", 10, &opts);
}

/// The guard: under a work budget the whole query exceeds, its first rows still load (the
/// steps pulled only those rows through).
#[test]
fn the_first_rows_do_not_pull_every_row_through_the_steps() {
    let dir = TempDir::new("prefix-work");
    let path = csv_file(&dir);
    let mut opts = options(&dir);
    opts.limits.max_steps = 20_000;
    let q = format!(
        "let Source = Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Columns = 4, \
         Encoding = 65001, QuoteStyle = QuoteStyle.None]), Promoted = Table.PromoteHeaders(Source, \
         [PromoteAllScalars = true]), Typed = Table.TransformColumnTypes(Promoted, {{{{\"Id\", \
         Int64.Type}}}}), Added = Table.AddColumn(Typed, \"X\", each [Id] * 2) in Added"
    );
    // the whole query is over the budget: each of its 20,000 rows costs work in every step
    let whole = load_m_with(&format!("Table.FirstN(Table.Buffer({q}), 100)"), &opts);
    assert!(matches!(whole, Err(Error::LimitExceeded(_))), "{whole:?}");
    let first = load_m_with(&format!("Table.FirstN({q}, 100)"), &opts).unwrap();
    assert_eq!(first.columns().first().map(|c| c.values.len()), Some(100));

    let generated = "let n = List.Numbers(1, 1000000), t = Table.FromColumns({n, List.Transform(n, \
                     each _ * 2)}, {\"A\", \"B\"}) in Table.AddColumn(t, \"C\", each [A] + [B])";
    let whole = load_m_with(&format!("Table.FirstN(Table.Buffer({generated}), 100)"), &opts);
    assert!(matches!(whole, Err(Error::LimitExceeded(_))), "{whole:?}");
    let first = load_m_with(&format!("Table.FirstN({generated}, 100)"), &opts).unwrap();
    assert_eq!(first.columns().first().map(|c| c.values.len()), Some(100));
}

/// The guard of the steps that reshape, put together or remove (G248): their first rows do not take the
/// work of the whole table.
#[test]
fn the_first_rows_of_the_other_steps_do_not_read_every_row() {
    let mut opts = SourceOptions::default();
    opts.limits.max_steps = 1_500_000;
    let table = "Table.FromColumns({List.Numbers(1, 2000000), List.Transform(List.Numbers(1, 2000000), \
                 each Text.From(_) & \"-a\")}, {\"Id\", \"T\"})";
    for step in [
        "Table.SplitColumn(S, \"T\", Splitter.SplitTextByDelimiter(\"-\"), {\"a\", \"b\"})",
        "Table.CombineColumns(S, {\"T\", \"T\"}, Combiner.CombineTextByDelimiter(\"-\"), \"M\")",
        "Table.DemoteHeaders(S)",
        "Table.RemoveLastN(S, 10)",
        "Table.Range(S, 10, 500000)",
        "Table.AlternateRows(S, 1, 1, 1)",
        "Table.Distinct(S)",
        "Table.RemoveRowsWithErrors(S)",
        "Table.UnpivotOtherColumns(S, {\"Id\"}, \"a\", \"v\")",
        "Table.ExpandListColumn(Table.AddColumn(S, \"L\", each {1, 2}), \"L\")",
        "Table.Combine({S, S, #table({\"Id\"}, {{1}})})",
        "Table.ExpandTableColumn(Table.NestedJoin(S, {\"Id\"}, #table({\"k\"}, {{1}}), {\"k\"}, \"R\"), \"R\", {\"k\"})",
        "Table.Join(S, {\"Id\"}, #table({\"k\"}, {{1}}), {\"k\"}, JoinKind.LeftOuter)",
    ] {
        let first = load_m_with(&format!("let S = {table} in Table.FirstN({step}, 100)"), &opts);
        let rows = first.map(|t| t.columns().first().map(|c| c.values.len()));
        assert_eq!(rows.map_err(|e| e.to_string()), Ok(Some(100)), "{step}");
    }
}

/// The guard of a sort (G140): its first rows need every row's keys, but the steps after which
/// it comes that add columns it does not sort on run on those first rows only.
#[test]
fn the_first_rows_of_a_sort_run_the_added_columns_on_those_rows_only() {
    let mut opts = SourceOptions::default();
    opts.limits.max_steps = 400_000;
    let q = "let n = List.Numbers(1, 20000), t = Table.FromColumns({n, List.Transform(n, each              Number.Mod(_ * 7, 13))}, {\"Id\", \"G\"}), Added = Table.AddColumn(t, \"Sum\", each              List.Sum(List.Numbers([Id], 40))), Sorted = Table.Sort(Added, {{\"G\",              Order.Descending}}) in Sorted";
    // the whole query is over the budget: the added column costs work on each of its rows
    let whole = load_m_with(&format!("Table.FirstN(Table.Buffer({q}), 100)"), &opts);
    assert!(matches!(whole, Err(Error::LimitExceeded(_))), "{whole:?}");
    let first = load_m_with(&format!("Table.FirstN({q}, 100)"), &opts).unwrap();
    assert_eq!(first.columns().first().map(|c| c.values.len()), Some(100));
    let unlimited = SourceOptions::default();
    same_first_rows(q, 100, &unlimited);
}

#[test]
fn a_workbook_items_first_rows_are_those_of_the_whole_read() {
    // from B3, a blank row, a header row of text, a column used only far down the sheet, and an
    // error cell
    let mut rows = String::from(
        "<row r=\"3\"><c r=\"B3\" t=\"inlineStr\"><is><t>Id</t></is></c><c r=\"C3\" t=\"inlineStr\"><is><t>Name</t></is></c></row>",
    );
    for r in 4..=900 {
        if r == 6 {
            continue;
        }
        let far = match r {
            900 => "<c r=\"G900\"><v>7</v></c>",
            500 => "<c r=\"D500\" t=\"e\"><v>#N/A</v></c>",
            // no shared strings: a null cell, which does not widen the sheet
            600 => "<c r=\"K600\" t=\"s\"><v>3</v></c>",
            // empty cells, a comment and a value in a CDATA section
            700 => {
                "<c r=\"H700\" s=\"1\"/><c r=\"I700\"><v></v></c><!-- x --><c r=\"F700\"><v><![CDATA[5]]></v></c>"
            }
            _ => "",
        };
        rows.push_str(&format!(
            "<row r=\"{r}\"><c r=\"B{r}\"><v>{r}</v></c><c r=\"C{r}\" t=\"inlineStr\"><is><t>n{r}</t></is></c>{far}</row>"
        ));
    }
    // a row of the first ones written after the others: the sheet is read whole
    let odd = format!("{rows}<row r=\"2\"><c r=\"A2\"><v>1</v></c></row>");
    let dir = TempDir::new("prefix-excel");
    let path = dir.join("book.xlsx");
    std::fs::write(
        &path,
        super::tests_navigate::workbook(&[("S", rows), ("Odd", odd)]),
    )
    .unwrap();
    let p = path.to_string_lossy().replace('\\', "/");
    let opts = options(&dir);
    for (sheet, headers) in [("S", "null"), ("S", "true"), ("Odd", "null")] {
        let item = format!(
            "Excel.Workbook(File.Contents(\"{p}\"), {headers}, true){{[Item=\"{sheet}\",Kind=\"Sheet\"]}}[Data]"
        );
        for n in [1, 4, 200] {
            same_first_rows(&item, n, &opts);
            same_first_rows(
                &format!("Table.PromoteHeaders({item}, [PromoteAllScalars=true])"),
                n,
                &opts,
            );
        }
    }
}

/// A CSV file for the sort's streamed read (G140): ties in `Amount`, a `Qty` that does not
/// convert every 1000 rows, quoted names (with the delimiter now and then, and a line break
/// inside the quotes every 333 rows).
fn stream_csv(dir: &TempDir) -> String {
    let mut text = String::from("Id,Name,Amount,Group,Qty\r\n");
    for i in 1..=CSV_ROWS {
        let qty = if i % 1000 == 0 {
            "oops".to_string()
        } else {
            format!("{}", i % 50)
        };
        let name = if i % 333 == 0 {
            format!("\"N\n{i}\"")
        } else if i % 11 == 0 {
            format!("\"N, {i}\"")
        } else {
            format!("N{i}")
        };
        text.push_str(&format!("{i},{name},{},G{},{qty}\r\n", (i * 7) % 500, i % 7));
    }
    let path = dir.join("stream.csv");
    std::fs::write(&path, text).unwrap();
    path.to_string_lossy().replace('\\', "/")
}

/// The steps of the editor over [`stream_csv`], sorted by `sort`.
fn stream_query(path: &str, sort: &str) -> String {
    format!(
        "let Source = Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Columns = 5, \
         Encoding = 65001, QuoteStyle = QuoteStyle.Csv]), Promoted = \
         Table.PromoteHeaders(Source, [PromoteAllScalars = true]), Typed = \
         Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}, {{\"Amount\", type \
         number}}, {{\"Qty\", type number}}}}), Filtered = Table.SelectRows(Typed, each [Id] > 300 \
         and [Group] <> \"G3\"), Added = Table.AddColumn(Filtered, \"Twice\", each [Qty] * 2, type \
         number), Renamed = Table.RenameColumns(Added, {{\"Name\", \"Label\"}}), Removed = \
         Table.RemoveColumns(Renamed, {{\"Group\"}}), Sorted = Table.Sort(Removed, {sort}) in Sorted"
    )
}

/// The guard of a sort's first rows over a CSV file (G140): the steps' rows are read region by
/// region, and they are the whole evaluation's rows, error values included.
#[test]
fn the_first_rows_of_a_sort_of_a_csv_file_are_those_of_the_whole_read() {
    let dir = TempDir::new("prefix-sorted-stream");
    let path = stream_csv(&dir);
    let mut opts = options(&dir);
    // under the file's size: the whole read is refused, the streamed one is not
    opts.limits.max_bytes = 64 << 10;
    assert!(std::fs::metadata(&path).unwrap().len() > opts.limits.max_bytes as u64);
    let open = SourceOptions {
        limits: Limits::default(),
        ..opts.clone()
    };
    for sort in [
        "{{\"Amount\", Order.Descending}, \"Id\"}",
        // ties, kept in their input order
        "{\"Amount\"}",
        // the rows the file's start gives
        "\"Id\"",
    ] {
        let q = stream_query(&path, sort);
        let whole = load_m_with(&format!("Table.Buffer({q})"), &opts);
        assert!(matches!(whole, Err(Error::LimitExceeded(_))), "{whole:?}");
        for n in [1, 7, 50, 1000] {
            let first = load_m_counting_errors(&format!("Table.FirstN({q}, {n})"), &opts);
            let all = load_m_counting_errors(&format!("Table.FirstN(Table.Buffer({q}), {n})"), &open);
            match (&first, &all) {
                (Ok(a), Ok(b)) => assert_eq!(a, b, "{sort} (first {n})"),
                _ => panic!("first rows {first:?}\nwhole {all:?}\n{q} (first {n})"),
            }
        }
        // a value that does not convert stays an error value: counted, not a blank
        if sort == "\"Id\"" {
            // the 1000th row's `Qty` is "oops", and so is the `Twice` added from it
            let (_, errors) = load_m_counting_errors(&format!("Table.FirstN({q}, 1000)"), &opts).unwrap();
            assert_eq!(errors, vec![0, 0, 0, 1, 1], "{sort}");
        }
    }
    // the columns named by the file's first record, the quoted line breaks read whole
    let q = format!(
        "let Source = Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Encoding = \
         65001, QuoteStyle = QuoteStyle.Csv]), Promoted = Table.PromoteHeaders(Source, \
         [PromoteAllScalars = true]), Typed = Table.TransformColumnTypes(Promoted, \
         {{{{\"Id\", Int64.Type}}, {{\"Qty\", type number}}}}), Sorted = \
         Table.Sort(Typed, {{\"Id\", Order.Descending}}) in Sorted"
    );
    for n in [1, 50, 1000] {
        let first = load_m_counting_errors(&format!("Table.FirstN({q}, {n})"), &opts);
        let all = load_m_counting_errors(&format!("Table.FirstN(Table.Buffer({q}), {n})"), &open);
        match (&first, &all) {
            (Ok(a), Ok(b)) => assert_eq!(a, b, "no Columns (first {n})"),
            _ => panic!("first rows {first:?}\nwhole {all:?}\n{q} (first {n})"),
        }
    }
}

/// A file in a one-byte code page, whose accents take more bytes as text than in the file: each region starts where the one
/// before ended in the file.
#[test]
fn the_first_rows_of_a_sort_of_an_accented_1252_file_are_those_of_the_whole_read() {
    let dir = TempDir::new("prefix-sorted-1252");
    let mut bytes = b"Id,Name,Amount\r\n".to_vec();
    for i in 1..=CSV_ROWS {
        bytes.extend_from_slice(format!("{i},").as_bytes());
        // "éàç €" in Windows-1252
        bytes.extend_from_slice(&[0xE9, 0xE0, 0xE7, b' ', 0x80]);
        bytes.extend_from_slice(format!("{i},{}\r\n", (i * 7) % 500).as_bytes());
    }
    let path = dir.join("accents.csv");
    std::fs::write(&path, bytes).unwrap();
    let path = path.to_string_lossy().replace('\\', "/");
    let opts = options(&dir);
    for sort in [
        "{{\"Id\", Order.Descending}}",
        "{{\"Amount\", Order.Descending}, \"Id\"}",
    ] {
        let q = format!(
            "let Source = Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Columns = 3, Encoding = 1252, \
             QuoteStyle = QuoteStyle.Csv]), Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars = true]), Typed = \
             Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}, {{\"Amount\", type number}}}}), Sorted = \
             Table.Sort(Typed, {sort}) in Sorted"
        );
        for n in [1, 50, 1000] {
            let first = load_m_counting_errors(&format!("Table.FirstN({q}, {n})"), &opts).unwrap();
            let all =
                load_m_counting_errors(&format!("Table.FirstN(Table.Buffer({q}), {n})"), &opts).unwrap();
            assert_eq!(first, all, "{sort} (first {n})");
        }
    }
}

/// Combine files (G67): the rows a function gives for each file, expanded. The first rows call it for
/// the first files only, whichever columns were taken away since, and are those of the whole.
#[test]
fn the_first_rows_of_expanded_files_read_the_first_files_only() {
    let query = |files: usize, each: &str, errors: &str| {
        format!(
            "let Source = #table({{\"Name\", \"N\"}}, List.Transform(List.Numbers(1, {files}), each {{\"f\" & Text.From(_), _}})), \
             Read = (n) => {each}, \
             Shown = Table.SelectRows(Source, each [N] > 0), Added = Table.AddColumn(Shown, \"T\", each Read([N])), \
             Renamed = Table.RenameColumns(Added, {{\"Name\", \"File\"}}), \
             Kept = Table.SelectColumns(Renamed, {{\"File\", \"T\"}}), {errors} \
             Expanded = Table.ExpandTableColumn(Clean, \"T\", {{\"a\"}}) in Expanded"
        )
    };
    let clean = "Clean = Table.RemoveRowsWithErrors(Kept, {\"T\"}),";
    // (a filter gives every row it was read: the column is added to the first ones only)
    let large = "Table.FromColumns({List.Transform(List.Numbers(1, 3000), each _ + n)}, {\"a\"})";
    let mut opts = SourceOptions::default();
    opts.limits.max_steps = 200_000;
    for errors in ["Clean = Kept,", clean] {
        let q = query(400, large, errors);
        let whole = load_m_with(&format!("Table.FirstN(Table.Buffer({q}), 100)"), &opts);
        assert!(matches!(whole, Err(Error::LimitExceeded(_))), "{whole:?}");
        let first = load_m_with(&format!("Table.FirstN({q}, 100)"), &opts).unwrap();
        assert_eq!(first.columns().first().map(|c| c.values.len()), Some(100));
    }
    // files of a few rows or none, one that cannot be read left out
    let small = "if Number.Mod(n, 5) = 3 then error \"no\" else \
                 #table({\"a\"}, List.Transform(List.Numbers(1, Number.Mod(n, 4)), each {_ * n}))";
    for n in [1, 7, 40, 1000] {
        same_first_rows(&query(60, small, clean), n, &SourceOptions::default());
    }
}

/// The first groups of rows that follow one another are read from the first rows; the others need every row.
#[test]
fn the_first_local_groups_are_read_from_the_first_rows() {
    let dir = TempDir::new("prefix-groups");
    let path = csv_file(&dir);
    let opts = options(&dir);
    let source = format!(
        "Table.PromoteHeaders(Csv.Document(File.Contents(\"{path}\"), [Delimiter = \",\", Columns = 4, Encoding = 65001, QuoteStyle = QuoteStyle.Csv]))"
    );
    let grouped = |key: &str, kind: &str| {
        format!(
            "Table.Group(Table.AddColumn({source}, \"K\", {key}), {{\"K\"}}, {{{{\"N\", each Table.RowCount(_), Int64.Type}}, {{\"Last\", each List.Last([Id])}}}}, {kind})"
        )
    };
    for key in [
        "each Number.IntegerDivide(Number.From([Id]), 10)",
        // a group longer than the rows tried first, and one group for all of them
        "each Number.From([Id]) > 15000",
        "each 1",
        "each [Group]",
    ] {
        for kind in ["GroupKind.Local", "GroupKind.Global"] {
            for n in [0, 1, 2, 5, 100, 30_000] {
                same_first_rows(&grouped(key, kind), n, &opts);
            }
        }
    }
    // far fewer steps than the rows there are
    let mut few = SourceOptions::default();
    few.limits.max_steps = 300_000;
    let first = |kind: &str| {
        load_m_with(
            &format!(
                "Table.FirstN(Table.Group(Table.FromColumns({{List.Transform(List.Numbers(0, 400000), each Number.IntegerDivide(_, 10))}}, {{\"K\"}}), {{\"K\"}}, {{{{\"N\", each Table.RowCount(_)}}}}, {kind}), 5)"
            ),
            &few,
        )
    };
    assert_eq!(first("GroupKind.Local").unwrap().row_count(), 5);
    assert!(first("GroupKind.Global").is_err());
}
