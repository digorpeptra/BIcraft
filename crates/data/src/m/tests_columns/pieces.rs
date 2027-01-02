//! Queries of files evaluated a piece at a time (`eval::pieces`, G1074) against the evaluator row by row: the
//! generated steps of this module over files of every kind, read several at a time, put together, merged and
//! grouped, must give the same rows, errors and columns; the load, the same values.

use super::*;
use crate::m::eval::pieces::{Halt, stream};
use crate::privacy::{Level, SourceLevel};

/// What a query gives as a table, or the error that stops it.
fn whole(query: &str, opts: &SourceOptions) -> (Result<String, String>, String) {
    let (query, mut opts) = (query.to_string(), opts.clone());
    opts.by_rows = true;
    on_eval_thread(move || {
        let (main, shared) = parsed(&query, &opts)?;
        Ok(match evaluate_parsed(&main, shared, &opts) {
            Ok(t) => {
                let mut out = String::new();
                show_table(&t, &mut out);
                (Ok(out), loaded_as(to_chunk(&t, true, false)))
            }
            Err(e) => (Err(unnamed(&e)), unnamed(&e)),
        })
    })
    .unwrap()
}

/// An error without the file it is said to be in.
fn unnamed(e: &Error) -> String {
    match e {
        Error::Evaluation { reason, message } => {
            let message = message.split(" (file: ").next().unwrap_or_default().to_string();
            let reason = reason.clone();
            format!("{:?}", Error::Evaluation { reason, message })
        }
        e => format!("{e:?}"),
    }
}

/// The same query in pieces: its rows put together, and how many pieces had some; `None`: it was given back to the
/// evaluator.
fn pieces(query: &str, opts: &SourceOptions) -> Option<(Result<String, String>, usize)> {
    let (query, opts) = (query.to_string(), opts.clone());
    on_eval_thread(move || {
        let (main, shared) = parsed(&query, &opts)?;
        let mut interp = eval::Interp::new(&opts, shared);
        let mut all: Option<Table> = None;
        let mut count = 0;
        let done = stream(&main, &mut interp, &mut |_, t| {
            count += usize::from(!t.rows.is_empty());
            match &mut all {
                None => all = Some(Table::clone(&t)),
                Some(all) => {
                    if !eval::pieces::same_columns(&all.columns, &t.columns) {
                        return Err(Halt::Back);
                    }
                    let rows: Vec<Vec<Value>> = all.rows.iter().chain(&t.rows).cloned().collect();
                    all.rows = rows.into();
                }
            }
            Ok(())
        });
        Ok(done.map(|done| {
            let shown = done.map_err(|e| unnamed(&e)).map(|()| {
                let mut out = String::new();
                if let Some(t) = &all {
                    show_table(t, &mut out);
                }
                out
            });
            (shown, count)
        }))
    })
    .unwrap()
}

/// The query loaded chunk by chunk, as a refresh does, and whether its rows were streamed.
fn loaded(query: &str, opts: &SourceOptions) -> (String, bool) {
    let mut parts: Vec<crate::Chunk> = Vec::new();
    let mut sink = |c: crate::Chunk| {
        parts.push(c);
        Ok(())
    };
    let (columns, streamed) = match load_m_chunks(query, opts, &mut sink) {
        Ok(Chunked::Whole(c)) => return (loaded_as(Ok(c)), false),
        Ok(Chunked::Streamed { columns, .. }) => (columns, true),
        Err(e) => return (unnamed(&e), true),
    };
    let rows: usize = parts.iter().map(crate::Chunk::row_count).sum();
    let mut out = format!("{rows} rows\n");
    for (i, c) in columns.columns().iter().enumerate() {
        let mut coded = bicraft_vertipaq::CodedColumn::default();
        for p in &parts {
            let of = &p.columns()[i];
            assert_eq!((&of.name, of.data_type), (&c.name, c.data_type), "{query}");
            of.values.clone().append_to(&mut coded).unwrap();
        }
        let (kind, values, codes) = (columns.date_kind(i), coded.distinct(), coded.codes());
        out.push_str(&format!(
            "{} {:?} {kind:?} {values:?} {codes:?}\n",
            c.name, c.data_type
        ));
    }
    (out, streamed)
}

/// The first `n` rows of the query, row by row and as the editor previews them, where they differ.
fn first_rows(query: &str, opts: &SourceOptions, n: usize) -> Option<String> {
    let (body, last) = query.rsplit_once("\n").unwrap();
    let query = format!("{body}\n  Table.FirstN({}, {n})", last.trim());
    // (an error of a later row stops only the whole evaluation)
    let (Ok(rows), _) = whole(&query, opts) else {
        return None;
    };
    let query = query.clone();
    let opts = opts.clone();
    let got = on_eval_thread(move || {
        let (main, shared) = parsed(&query, &opts)?;
        let mut out = String::new();
        match evaluate_parsed(&main, shared, &opts) {
            Ok(t) => show_table(&t, &mut out),
            Err(e) => out = format!("{e:?}"),
        }
        Ok(out)
    });
    let got = got.unwrap();
    (got != rows).then(|| differ("the first rows", &got, &rows))
}

/// Where two texts differ.
fn differ(what: &str, got: &str, wanted: &str) -> String {
    let lines = got.lines().zip(wanted.lines());
    let at = lines.clone().position(|(g, w)| g != w);
    let (g, w) = at.and_then(|i| lines.clone().nth(i)).unwrap_or((
        got.lines().last().unwrap_or(""),
        wanted.lines().last().unwrap_or(""),
    ));
    let cut = |s: &str| s.chars().take(900).collect::<String>();
    format!("{what}, line {at:?}:\n  got    {}\n  wanted {}", cut(g), cut(w))
}

/// Compares the ways to evaluate `query`; how many pieces it had, and whether it gave a table. `Err`: how they
/// differ.
pub(in crate::m) fn compared(query: &str, opts: &SourceOptions) -> Result<Option<(usize, bool)>, String> {
    let (rows, whole) = whole(query, opts);
    let (load, _) = loaded(query, opts);
    if load != whole {
        return Err(differ("the load", &load, &whole));
    }
    let Some((got, count)) = pieces(query, opts) else {
        return Ok(None);
    };
    if got != rows {
        let text = |r: &Result<String, String>| match r {
            Ok(t) | Err(t) => t.clone(),
        };
        return Err(differ("the rows", &text(&got), &text(&rows)));
    }
    Ok(Some((count, rows.is_ok())))
}

/// A Parquet file of `rows` rows in groups of a few, its columns `c0`, `c1`, …
fn parquet(r: &mut Rng, width: usize, rows: usize) -> Vec<u8> {
    use bicraft_parquet::write::{Column, File, Logical};
    let mut file = File::new().group_rows(5 + r.below(20)).page_rows(7);
    for c in 0..width {
        let name = format!("c{c}");
        let few = r.chance(50);
        let mut at = |n: usize| r.below(if few { 4.min(n) } else { n });
        let picks: Vec<Option<usize>> = (0..rows)
            .map(|_| Some(at(1000)).filter(|p| p % 13 != 5))
            .collect();
        file = file.column(match c % 4 {
            0 => {
                let texts = picks.iter().map(|p| p.map(|p| TEXTS[p % TEXTS.len()]));
                Column::text(&name, texts.collect())
            }
            1 => Column::int64(&name, picks.iter().map(|p| p.map(|p| p as i64 % 50)).collect()),
            2 => Column::double(&name, picks.iter().map(|p| p.map(|p| p as f64 / 8.0)).collect()),
            _ => Column::int32(
                &name,
                picks.iter().map(|p| p.map(|p| p as i32 + 19_000)).collect(),
            )
            .logical(Logical::Date),
        });
    }
    file.to_bytes()
}

/// A table read from files written to `dir`, whose columns are `c0`, `c1`, …
fn source(r: &mut Rng, dir: &std::path::Path, width: usize, name: &str) -> String {
    let count = |r: &mut Rng| {
        let most = r.below(240) + 1;
        r.below(most)
    };
    // how its CSV files are encoded: a one-byte code page, UTF-16, UTF-8 with its mark or without
    let form = r.below(20);
    let (page, wide, marked) = (form < 3, form == 3, form == 4);
    let write = |r: &mut Rng, file: &str| {
        let rows = count(r);
        let mut text = csv(r, width, rows);
        // a file cut anywhere, within a quoted text too
        if r.chance(4) {
            let at = r.below(text.chars().count());
            text = text.chars().take(at).collect();
        }
        let bytes = match page {
            _ if wide => std::iter::once(0xFEFF)
                .chain(text.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect(),
            _ if marked => format!("\u{FEFF}{text}").into_bytes(),
            // Western European (Windows): a byte a character
            true => text
                // (two letters whose bytes are the mark of UTF-16)
                .replace("\na", "\n\u{FF}\u{FE}a")
                .chars()
                .map(|c| if c == '€' { 0x80 } else { u32::from(c) as u8 })
                .collect(),
            false => text.into_bytes(),
        };
        std::fs::write(dir.join(file), bytes).unwrap();
    };
    let options = |r: &mut Rng| {
        if wide {
            return r
                .pick(&["", ", [Delimiter = \",\", Encoding = 1200]"])
                .to_string();
        }
        if page {
            return r
                .pick(&[
                    ", [Delimiter = \",\", Encoding = 1252]",
                    ", [Encoding = 1252, QuoteStyle = QuoteStyle.None]",
                ])
                .to_string();
        }
        r.pick(&[
            "",
            ", [Delimiter = \",\", Encoding = 65001, QuoteStyle = QuoteStyle.Csv]",
            ", [Delimiter = \",\", QuoteStyle = QuoteStyle.None]",
            ", [Delimiter = \",\", ExtraValues = 1]",
        ])
        .to_string()
    };
    let one = |file: &str, options: &str| {
        format!(
            "Table.PromoteHeaders(Csv.Document(File.Contents(\"{file}\"){options}), [PromoteAllScalars = true])"
        )
    };
    match r.below(6) {
        0 | 1 => {
            let file = format!("{name}.csv");
            write(r, &file);
            one(&file, &options(r))
        }
        2 => {
            let (rows, file) = (20 + count(r), format!("{name}.parquet"));
            std::fs::write(dir.join(&file), parquet(r, width, rows)).unwrap();
            format!("Parquet.Document(File.Contents(\"{file}\"))")
        }
        3 => {
            let files: Vec<String> = (0..1 + r.below(4)).map(|i| format!("{name}{i}.csv")).collect();
            let options = options(r);
            let each = files.iter().map(|f| {
                write(r, f);
                one(f, &options)
            });
            format!("Table.Combine({{{}}})", each.collect::<Vec<_>>().join(", "))
        }
        _ => {
            let folder = dir.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            for i in 0..r.below(7) {
                write(r, &format!("{name}/part{i}.csv"));
            }
            // a file that is not one of the others
            if r.chance(15) {
                let what: &[u8] = if r.chance(50) { b"" } else { b"c1\n1\n2\n" };
                std::fs::write(folder.join("part3x.csv"), what).unwrap();
            }
            let names: Vec<String> = (0..width).map(|i| format!("\"c{i}\"")).collect();
            let (names, options) = (names.join(", "), options(r));
            let step = r.pick(&["", "", ", type table"]);
            format!(
                "let F = (p) => let S = Csv.Document(p{options}), H = Table.PromoteHeaders(S, [PromoteAllScalars = true]) in H, \
                 Listed = Folder.Files(\"{name}\"), Kept = Table.SelectRows(Listed, each [Attributes]?[Hidden]? <> true), \
                 Read = Table.AddColumn(Kept, \"Transform File\", each F([Content]){step}), \
                 Named = Table.RenameColumns(Read, {{\"Name\", \"Source.Name\"}}), \
                 Few = Table.SelectColumns(Named, {{\"Source.Name\", \"Transform File\"}}) in \
                 Table.ExpandTableColumn(Few, \"Transform File\", {{{names}}})"
            )
        }
    }
}

const LEVELS: &[Option<Level>] = &[
    None,
    Some(Level::None),
    Some(Level::Public),
    Some(Level::Organizational),
    Some(Level::Private),
];

fn level_of(file: &std::path::Path, level: Level) -> SourceLevel {
    let source = crate::privacy::normalize("file", file.to_str().unwrap());
    let kind = "file".into();
    SourceLevel { kind, source, level }
}

/// Files of two places, without a level or with one each, are read in pieces when no step gives the data of one to the
/// other, or their levels let it; else the evaluator refuses them, as it did.
#[test]
fn files_of_two_places_are_read_in_pieces() {
    let dir = TempDir::new("pieces-places");
    let rows: String = (0..400).map(|i| format!("{i},{}\n", i % 7)).collect();
    for place in ["one", "two"] {
        std::fs::create_dir_all(dir.join(place)).unwrap();
        std::fs::write(dir.join(place).join("t.csv"), format!("Id,Key\n{rows}")).unwrap();
    }
    let path = |place: &str| dir.join(place).join("t.csv").to_str().unwrap().to_string();
    let read = |path: &str| format!("Table.PromoteHeaders(Csv.Document(File.Contents(\"{path}\")))");
    // (`//tmp/…`, or `\\?\C:\…` on Windows, is the file, and of another place than `/tmp/…` or `C:\…`, as on another drive)
    let before = if cfg!(windows) { r"\\?\" } else { "/" };
    let other = format!("{before}{}", path("two"));
    let apart = |two: &str, last: &str| {
        let (one, two) = (read(&path("one")), read(two));
        format!("let A = {one}, B = {two} in {last}")
    };
    let both = "Table.Combine({A, B})";
    let merged = "Table.ExpandTableColumn(Table.NestedJoin(A, {\"Id\"}, B, {\"Id\"}, \"N\"), \"N\", {\"Key\"}, {\"K\"})";
    let of = |levels: [Option<Level>; 2]| {
        let mut opts = SourceOptions {
            file_roots: vec![dir.to_path_buf()],
            ..SourceOptions::default()
        };
        opts.privacy.enforce = true;
        let levels = ["one", "two"].iter().zip(levels);
        let set = levels.filter_map(|(p, l)| l.map(|l| level_of(&dir.join(p), l)));
        opts.privacy.levels = set.collect();
        opts
    };
    let (none, both_org) = (of([None, None]), of([Some(Level::Organizational); 2]));
    for last in [both, merged] {
        for (query, opts) in [
            (apart(&other, last), &none),
            (apart(&path("two"), last), &both_org),
            (apart(&path("two"), last), &of([Some(Level::Public); 2])),
        ] {
            match compared(&query, opts) {
                Ok(Some((pieces, true))) if pieces > 1 => {}
                e => panic!("{e:?}: {query} {:?}", opts.privacy),
            }
        }
    }
    let one_step = format!("Table.Combine({{{}, {}}})", read(&path("one")), read(&other));
    let private = of([Some(Level::Private), Some(Level::Organizational)]);
    for (query, opts) in [(one_step, &none), (apart(&path("two"), both), &private)] {
        let refused = whole(&query, opts).1;
        assert!(refused.contains("Formula.Firewall"), "{refused}");
        assert_eq!(loaded(&query, opts).0, refused);
    }
}

#[test]
fn files_read_in_pieces_give_the_evaluators_table() {
    // `SEEDS=5000` for a longer look, from `SEED=…` on
    let var = |name: &str| std::env::var(name).ok().and_then(|s| s.parse::<u64>().ok());
    let from = var("SEED").unwrap_or(1);
    let seeds = from..from + var("SEEDS").unwrap_or(500);
    let mut failed = Vec::new();
    let (mut done, mut several, mut tables, mut all) = (0, 0, 0, 0);
    for seed in seeds {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x51);
        let dir = TempDir::new("pieces");
        let width = 3 + r.below(3);
        let first = source(&mut r, dir.path(), width, "a");
        let other = source(&mut r, dir.path(), 3, "b");
        let mut q = Query {
            steps: vec![first],
            cols: (0..width).map(|i| format!("c{i}")).collect(),
            next: 0,
        };
        for _ in 0..1 + r.below(6) {
            q.step(&mut r);
        }
        let query = q
            .text("", "")
            .replacen("Table.PromoteHeaders(Csv.Document(\"\"))", &other, 1);
        let mut opts = culture(r.pick(CULTURES));
        opts.file_roots = vec![dir.path().to_path_buf()];
        // as in the app: the files are one source's
        opts.privacy.enforce = r.chance(50);
        // or of two, whose levels let them be used together or not
        if r.chance(40) {
            let levels = ["a", "b"].map(|name| (name, LEVELS[r.below(LEVELS.len())]));
            for (name, level) in levels.iter().filter_map(|(n, l)| l.map(|l| (n, l))) {
                for end in ["", ".csv", "0.csv", "1.csv", "2.csv", "3.csv"] {
                    opts.privacy
                        .levels
                        .push(level_of(&dir.join(format!("{name}{end}")), level));
                }
            }
        }
        // a step holds all its rows, or few of them and the others wait in a file
        opts.limits.held_bytes = [usize::MAX, usize::MAX, 1, 1500, 6000][r.below(5)];
        all += 1;
        match compared(&query, &opts) {
            Ok(Some((pieces, table))) => {
                done += 1;
                several += u32::from(pieces > 1);
                tables += u32::from(table);
            }
            Ok(None) => {}
            Err(e) => failed.push(format!("seed {seed}: {e}\n{query}\n")),
        }
        if let Some(e) = first_rows(&query, &opts, 1 + r.below(12)) {
            failed.push(format!("seed {seed}: {e}\n{query}\n"));
        }
    }
    println!("{all} queries, {done} in pieces, {several} of several, {tables} tables");
    let shown = failed.iter().take(4).cloned().collect::<Vec<_>>().join("\n");
    assert!(failed.is_empty(), "{} queries differ:\n{shown}", failed.len());
    if all > 100 {
        assert!(done * 3 > all, "{done} of {all} queries were read in pieces");
        assert!(several * 6 > all, "{several} of {all} had several");
        assert!(tables * 4 > all, "{tables} of {all} gave a table");
    }
}

/// A folder of `files` files of 40 rows, `part2.csv` holding what `wrong` gives.
fn folder(dir: &std::path::Path, files: usize, wrong: Option<&str>) -> SourceOptions {
    std::fs::create_dir_all(dir.join("in")).unwrap();
    for f in 0..files {
        let rows: String = (0..40).map(|i| format!("{},{}\n", f * 40 + i, i % 7)).collect();
        let text = match wrong {
            Some(w) if f == 2 => w.to_string(),
            _ => format!("Id,Key\n{rows}"),
        };
        std::fs::write(dir.join(format!("in/part{f}.csv")), text).unwrap();
    }
    SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    }
}

/// The steps the editor's *Combine files* writes, the function of a file being `read`.
fn combined(read: &str) -> String {
    format!(
        "let Read = (p) => {read}, Listed = Folder.Files(\"in\"), \
         Added = Table.AddColumn(Listed, \"File\", each Read([Content])), \
         Named = Table.RenameColumns(Added, {{\"Name\", \"Source.Name\"}}), \
         Few = Table.SelectColumns(Named, {{\"Source.Name\", \"File\"}}), \
         All = Table.ExpandTableColumn(Few, \"File\", {{\"Id\", \"Key\"}}) in \
         Table.TransformColumnTypes(All, {{{{\"Id\", Int64.Type}}, {{\"Key\", Int64.Type}}}})"
    )
}

/// An error in one file of a folder stops the refresh and names the file, whichever thread read it; that of a cell
/// is counted, as ever.
#[test]
fn an_error_in_one_file_is_told_with_its_name() {
    let dir = TempDir::new("pieces-error");
    let opts = folder(dir.path(), 6, None);
    let strict = "let T = Table.PromoteHeaders(Csv.Document(p)) in \
                  if Table.RowCount(T) = 40 then T else error \"a short file\"";
    let (got, streamed) = loaded(&combined(strict), &opts);
    assert!(streamed && got.starts_with("240 rows"), "{got}");
    folder(dir.path(), 6, Some("Id,Key\n1,2\n"));
    let e = load_m_chunks(&combined(strict), &opts, &mut |_| Ok(())).unwrap_err();
    assert_eq!(e.to_string().matches("part2.csv").count(), 1, "{e}");
    assert!(e.to_string().contains("a short file"), "{e}");
    // by the evaluator too, to the person and not to M
    let mut whole = opts.clone();
    whole.by_rows = true;
    let e = load_m_with(&combined(strict), &whole).unwrap_err().to_string();
    assert!(e.ends_with("a short file (file: part2.csv)"), "{e}");
    let told = format!(
        "#table({{\"M\"}}, {{{{(try Table.RowCount({}))[Error][Message]}}}})",
        combined(strict)
    );
    let t = load_m_with(&told, &whole).unwrap();
    assert_eq!(
        format!("{:?}", t.column("M").unwrap().values),
        "[Text(\"a short file\")]"
    );
    folder(dir.path(), 6, Some("Id,Key\nnone,2\n"));
    let plain = "Table.PromoteHeaders(Csv.Document(p))";
    let mut errors = Vec::new();
    let query = combined(plain);
    let shared = Mutex::new(&mut errors);
    let mut sink = |_: crate::Chunk, more: &[usize]| {
        crate::tally(&mut shared.lock().unwrap(), more);
        Ok(())
    };
    let done = std::thread::scope(|s| {
        s.spawn(|| {
            let (main, others) = parsed(&query, &opts).unwrap();
            in_pieces(&main, &others, &opts, &mut sink, true).map(|r| r.map(|(_, rows)| rows))
        })
        .join()
    });
    assert_eq!(done.unwrap(), Some(Ok(201)));
    assert_eq!(errors, [0, 1, 0]);
}

/// A file larger than the evaluator may hold is refreshed, previewed sorted, grouped and merged: its table is never
/// held whole.
#[test]
fn a_file_larger_than_what_may_be_held_is_read_in_pieces() {
    let dir = TempDir::new("pieces-large");
    let rows: String = (0..6000)
        .map(|i| format!("{i},{},é{}\n", i % 11, i % 500))
        .collect();
    std::fs::write(dir.join("large.csv"), format!("Id,Key,Name\n{rows}")).unwrap();
    std::fs::write(dir.join("few.csv"), "Key,Label\n3,three\n5,five\n").unwrap();
    let mut opts = SourceOptions {
        file_roots: vec![dir.path().to_path_buf()],
        ..SourceOptions::default()
    };
    let with = |step: &str| {
        format!(
            "let T = Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"large.csv\"), \
             [Encoding = 65001])), {{{{\"Id\", Int64.Type}}, {{\"Key\", Int64.Type}}}}), \
             Few = Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"few.csv\"))), \
             {{{{\"Key\", Int64.Type}}}}) in {step}"
        )
    };
    let queries = [
        "Table.AddColumn(T, \"Twice\", each [Id] * 2, Int64.Type)",
        "Table.Group(T, {\"Key\"}, {{\"All\", each List.Sum([Id]), Int64.Type}})",
        "Table.Group(T, {\"Key\"}, {{\"Middle\", each List.Median([Id]), type number}})",
        "Table.ExpandTableColumn(Table.NestedJoin(T, {\"Key\"}, Few, {\"Key\"}, \"F\", JoinKind.Inner), \"F\", {\"Label\"})",
        "Table.ExpandTableColumn(Table.NestedJoin(Few, {\"Key\"}, T, {\"Key\"}, \"T\"), \"T\", {\"Id\"})",
        "Table.Distinct(T, {\"Name\"})",
    ];
    for q in queries {
        let wanted = whole(&with(q), &opts).1;
        let mut small = opts.clone();
        small.limits.max_bytes = 20_000;
        assert!(whole(&with(q), &small).0.is_err(), "{q}: the evaluator holds it");
        assert_eq!(loaded(&with(q), &small), (wanted, true), "{q}");
    }
    let sorted = with("Table.FirstN(Table.Sort(T, {{\"Name\", Order.Descending}, \"Id\"}), 5)");
    let wanted = load_m_with(&sorted, &opts).unwrap();
    opts.limits.max_bytes = 20_000;
    assert_eq!(load_m_with(&sorted, &opts).unwrap(), wanted);
}

/// One file of a folder larger than the evaluator may hold, whichever it is, is read in pieces through *Combine files*,
/// its name beside each row; the preview of a sort too. What only the evaluator reads is refused as before.
#[test]
fn a_large_file_of_a_folder_is_read_in_pieces() {
    for large in [0, 1, 3] {
        let dir = TempDir::new("pieces-folder-large");
        let opts = folder(dir.path(), 4, None);
        let rows: String = (0..3000).map(|i| format!("{},{}\n", 1000 + i, i % 7)).collect();
        std::fs::write(
            dir.path().join(format!("in/part{large}.csv")),
            format!("Id,Key\n{rows}"),
        )
        .unwrap();
        let mut small = opts.clone();
        small.limits.max_bytes = 9_000;
        let typed = "let S = Csv.Document(p, [Delimiter=\",\", Columns=2, Encoding=65001]), \
                     H = Table.PromoteHeaders(S, [PromoteAllScalars=true]), \
                     T = Table.TransformColumnTypes(H, {{\"Id\", Int64.Type}}) in T";
        for read in ["Table.PromoteHeaders(Csv.Document(p))", typed] {
            let query = combined(read);
            let wanted = whole(&query, &opts).1;
            assert!(wanted.starts_with("3120 rows"), "{wanted:.60}");
            assert!(whole(&query, &small).0.is_err(), "the evaluator holds it");
            assert_eq!(loaded(&query, &small), (wanted, true), "{large}: {read}");
        }
        let desktop = combined(typed)
            .replace(
                "{\"Id\", \"Key\"})",
                "Table.ColumnNames(Read(Listed{0}[Content])))",
            )
            .replace("Read = (p) =>", "Read = (p as binary) =>");
        assert_eq!(
            loaded(&desktop, &small),
            (whole(&desktop, &opts).1, true),
            "{large}: names read"
        );
        let sorted = format!(
            "Table.FirstN(Table.Sort({}, {{{{\"Id\", Order.Descending}}}}), 5)",
            combined(typed)
        );
        assert_eq!(
            load_m_with(&sorted, &small).unwrap(),
            load_m_with(&sorted, &opts).unwrap()
        );
        let held =
            combined("let T = Table.PromoteHeaders(Csv.Document(p)) in Table.FirstN(T, Table.RowCount(T))");
        let e = load_m_with(&held, &small).unwrap_err().to_string();
        assert!(e.contains("9000 bytes"), "{e}");
    }
}

/// A Parquet file too small to be worth reading in pieces is, when most of its columns are read by no step.
#[test]
fn the_unread_columns_of_a_small_parquet_file_are_left_out() {
    let dir = TempDir::new("pieces-narrow");
    let bytes = parquet(&mut Rng(7), 6, 80);
    std::fs::write(dir.join("t.parquet"), bytes).unwrap();
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    for (step, left_out) in [
        ("T", false),
        ("Table.SelectColumns(T, {\"c1\", \"c4\"})", true),
        ("Table.RemoveColumns(T, {\"c1\"})", false),
        ("Table.Group(T, {\"c1\"}, {{\"n\", Table.RowCount}})", true),
        (
            "Table.SelectColumns(Table.SelectRows(T, each [c0] <> null and [c2] <> null), {\"c1\", \"c4\"})",
            false,
        ),
    ] {
        let query = format!("let T = Parquet.Document(File.Contents(\"t.parquet\")) in {step}");
        let (q, o) = (query.clone(), opts.clone());
        let planned = on_eval_thread(move || {
            let (main, shared) = parsed(&q, &o)?;
            let mut interp = eval::Interp::new(&o, shared);
            Ok(eval::pieces::worth_it(&main, &mut interp, u64::MAX))
        });
        assert_eq!(planned.unwrap(), left_out, "{step}");
        assert!(matches!(compared(&query, &opts), Ok(Some((_, true)))), "{step}");
    }
}

/// A file of fixed width goes through the steps in pieces, as the Navigator writes them, in every code page of one byte a
/// character, and however large it is.
#[test]
fn a_file_of_fixed_width_is_read_in_pieces() {
    let dir = TempDir::new("pieces-fixed");
    let mut opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    let names = ["Ann", "Zo\"e", "Bob \"B\"", "", "Łuk"];
    for (page, l) in [
        (65001, "Ł".as_bytes()),
        (1250, b"\xA3"),
        (850, b"\x9D"),
        (1252, b"L"),
    ] {
        for (style, end) in [("None", "\n"), ("None", "\r\n"), ("Csv", "\n")] {
            let mut bytes = b"Id  Name    Amount".to_vec();
            bytes.extend_from_slice(end.as_bytes());
            for i in 0..2000 {
                let name = names[i % names.len()];
                let line = format!("{i:04}{name:<8}{:>6}{end}", i * 7 % 1000);
                let parts: Vec<&[u8]> = line.split('Ł').map(str::as_bytes).collect();
                bytes.extend_from_slice(&parts.join(l));
            }
            std::fs::write(dir.join("fixed.txt"), bytes).unwrap();
            let query = format!(
                "let Source = Csv.Document(File.Contents(\"fixed.txt\"), [Delimiter={{0, 4, 12}}, Columns=3, \
                 Encoding={page}, QuoteStyle=QuoteStyle.{style}]), \
                 Trimmed = Table.TransformColumns(Source, {{{{\"Column1\", Text.Trim, type text}}, \
                 {{\"Column2\", Text.Trim, type text}}, {{\"Column3\", Text.Trim, type text}}}}), \
                 Promoted = Table.PromoteHeaders(Trimmed, [PromoteAllScalars=true]) in \
                 Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}}})"
            );
            match compared(&query, &opts) {
                Ok(Some((pieces, true))) if pieces > 1 => {}
                other => panic!("{page} {style}: {other:?}"),
            }
            let wanted = whole(&query, &opts).1;
            opts.limits.max_bytes = 9_000;
            assert!(whole(&query, &opts).0.is_err(), "the evaluator holds it");
            assert_eq!(loaded(&query, &opts), (wanted, true), "{page} {style}");
            opts.limits = crate::Limits::default();
        }
    }
}

/// The names of a step's columns are read from a few of its rows, and headers promoted under rows skipped are
/// those of the first piece: no step is held whole for them.
#[test]
fn names_of_columns_are_read_without_the_rows() {
    let dir = TempDir::new("pieces-names");
    let opts = folder(dir.path(), 2, None);
    let rows: String = (0..400).map(|i| format!("{i},{}\n", i % 7)).collect();
    std::fs::write(dir.path().join("in/part0.csv"), format!("Id,Key\n{rows}")).unwrap();
    let file = "Csv.Document(File.Contents(\"in/part0.csv\"))";
    let typed = "Table.TransformColumnTypes(Table.PromoteHeaders(File), {{\"Id\", Int64.Type}})";
    for step in [
        "Table.FillDown(T, Table.ColumnNames(T))",
        "Table.ReplaceErrorValues(T, List.Transform(Table.ColumnNames(T), each {_, null}))",
        "Table.ReplaceValue(T, \"1\", \"x\", Replacer.ReplaceValue, List.Skip(Table.ColumnNames(T)))",
        "Table.SelectColumns(T, List.Select(Table.ColumnNames(T), each _ <> \"Key\"))",
        "Table.RenameColumns(T, {{Table.ColumnNames(T){0}, \"First\"}, {\"Key\", \"K\" & Text.From(1)}})",
        // the names after a step that changes them, and of another table
        "Table.TransformColumnNames(Table.SelectColumns(T, List.FirstN(Table.ColumnNames(U), 1)), Text.Upper)",
        "Table.PromoteHeaders(Table.Skip(File, 3))",
        "Table.TransformColumnNames(Table.PromoteHeaders(Table.Skip(File, 3)), each \"c\" & _)",
    ] {
        let query = format!(
            "let File = {file}, T = {typed}, U = Table.DuplicateColumn(T, \"Id\", \"Again\") in\n  {step}"
        );
        match compared(&query, &opts) {
            Ok(Some((pieces, true))) if pieces > 1 => {}
            other => panic!("{step}: {other:?}"),
        }
    }
}

/// A step that two others read is evaluated once, for both; one that a function names is evaluated whole, and the
/// others still go in pieces.
#[test]
fn a_step_read_twice_is_not_read_from_its_file_twice() {
    let dir = TempDir::new("pieces-twice");
    let mut opts = folder(dir.path(), 4, None);
    let trace = crate::stamp::Trace::default();
    opts.trace = Some(trace);
    let one = |f: usize| {
        format!(
            "Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"in/part{f}.csv\"))), \
             {{{{\"Id\", Int64.Type}}, {{\"Key\", Int64.Type}}}})"
        )
    };
    for (step, streamed) in [
        // a merge of a table with its own groups
        (
            "Table.NestedJoin(A, {\"Key\"}, Table.Group(A, {\"Key\"}, {{\"N\", each Table.RowCount(_)}}), {\"Key\"}, \"G\")",
            true,
        ),
        ("Table.Combine({A, Table.SelectRows(A, each [Id] > 3), B})", true),
        // a share of the total, by a function that names the step
        (
            "Table.Combine({Table.AddColumn(A, \"Share\", each [Id] / List.Sum(A[Id])), B})",
            true,
        ),
        (
            "Table.Combine({Table.AddColumn(B, \"More\", each [Id] > List.Max(A[Id])), B})",
            true,
        ),
    ] {
        let query = format!("let A = {}, B = {} in {step}", one(0), one(1));
        let query = match step.contains("NestedJoin") {
            true => format!("Table.ExpandTableColumn({query}, \"G\", {{\"N\"}})"),
            false => query,
        };
        let wanted = whole(&query, &opts);
        assert_eq!(loaded(&query, &opts), (wanted.1, streamed), "{step}");
        // how often the evaluator reads each file, and how often it is read in pieces
        let reads = |by_pieces: bool| {
            let (query, opts) = (query.clone(), opts.clone());
            on_eval_thread(move || {
                let (main, shared) = parsed(&query, &opts)?;
                let mut interp = eval::Interp::new(&opts, shared);
                let before = interp.counted();
                let done = match by_pieces {
                    true => stream(&main, &mut interp, &mut |_, _| Ok(())).is_some(),
                    false => interp.eval(&main, &None).is_ok(),
                };
                Ok((done, interp.counted() - before))
            })
            .unwrap()
        };
        let ((_, whole), (done, pieces)) = (reads(false), reads(true));
        // reading a file, and typing its rows, is most of the work here
        assert!(
            !done || pieces < whole + whole / 3,
            "{step}: {pieces} steps for {whole}"
        );
    }
}

/// Every aggregation and every kind of merge over files of typed columns, whose totals come from several pieces:
/// decimals that no double holds, blanks, values that do not convert, names that differ by their case.
#[test]
fn totals_and_merges_of_several_pieces_are_the_evaluators() {
    let dir = TempDir::new("pieces-totals");
    std::fs::create_dir_all(dir.path().join("in")).unwrap();
    for f in 0..4 {
        let mut r = Rng(f + 7);
        let mut text = "Key,Name,Value,Day\n".to_string();
        for _ in 0..90 {
            let value = match r.below(40) {
                0 => "wrong".to_string(),
                1 => "other".to_string(),
                2..6 => String::new(),
                n => format!("{}.{}", n * r.below(900), r.below(1000)),
            };
            let name = r.pick(&["north", "North", "sud", "é", ""]);
            let (key, day) = (r.below(9), 1 + r.below(28));
            text.push_str(&format!("{key},{name},{value},2026-0{}-{day:02}\n", 1 + key));
        }
        std::fs::write(dir.path().join(format!("in/part{f}.csv")), text).unwrap();
    }
    let labels: String = (3..14).map(|i| format!("{},label {i}\n", i % 12)).collect();
    std::fs::write(dir.path().join("labels.csv"), format!("Id,Label\n{labels}")).unwrap();
    let groups = parquet(&mut Rng(5), 4, 300);
    std::fs::write(dir.path().join("t.parquet"), groups).unwrap();
    let opts = SourceOptions {
        file_roots: vec![dir.path().to_path_buf()],
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    };
    let mut steps = Vec::new();
    for keys in ["\"Key\"", "\"Name\"", "\"Name\", \"Key\"", ""] {
        for of in ["Value", "Day"] {
            for f in [
                "List.Sum",
                "List.Average",
                "List.Min",
                "List.Max",
                "List.NonNullCount",
                "List.Count",
                "List.Median",
            ] {
                steps.push(format!(
                    "Table.Group(T, {{{keys}}}, {{{{\"x\", each {f}([{of}])}}}})"
                ));
            }
            steps.push(format!(
                "Table.Group(Table.RemoveRowsWithErrors(T), {{{keys}}}, {{{{\"x\", each List.Count(List.Distinct([{of}]))}}, \
                 {{\"n\", Table.RowCount}}, {{\"m\", each List.Average([Value])}}, {{\"s\", each List.Sum([Value])}}, \
                 {{\"l\", each List.Max([{of}])}}, {{\"f\", each List.Min([{of}])}}}})"
            ));
        }
    }
    for kind in 0..8 {
        steps.push(format!(
            "Table.ExpandTableColumn(Table.NestedJoin(T, {{\"Key\"}}, L, {{\"Id\"}}, \"j\", {kind}), \"j\", {{\"Label\"}})"
        ));
        steps.push(format!("Table.Join(T, {{\"Key\"}}, L, {{\"Id\"}}, {kind})"));
        steps.push(format!(
            "Table.ExpandTableColumn(Table.NestedJoin(L, {{\"Id\"}}, T, {{\"Key\"}}, \"j\", {kind}), \"j\", {{\"Value\"}})"
        ));
    }
    for (kept, by) in [
        ("[c1] > 20", "c0"),
        ("[c0] <> null", "c3"),
        ("[c3] > #date(2023, 1, 1)", "c1"),
    ] {
        steps.push(format!(
            "Table.Group(Table.SelectRows(P, each {kept}), {{\"{by}\"}}, {{{{\"x\", each List.Sum([c2])}}, {{\"n\", each List.Median([c2])}}}})"
        ));
    }
    for step in steps {
        let query = format!(
            "let Listed = Folder.Files(\"in\"), \
             Read = Table.AddColumn(Listed, \"File\", each Table.PromoteHeaders(Csv.Document([Content], [Encoding = 65001]))), \
             All = Table.ExpandTableColumn(Table.SelectColumns(Read, {{\"File\"}}), \"File\", {{\"Key\", \"Name\", \"Value\", \"Day\"}}), \
             T = Table.TransformColumnTypes(All, {{{{\"Key\", Int64.Type}}, {{\"Name\", type text}}, {{\"Value\", type number}}, {{\"Day\", type date}}}}), \
             L = Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"labels.csv\"))), {{{{\"Id\", Int64.Type}}}}), \
             P = Parquet.Document(File.Contents(\"t.parquet\")) in {step}"
        );
        match compared(&query, &opts) {
            // (adding days up is the evaluator's to refuse)
            Ok(None) if step.contains("([Day])") => {}
            Ok(done) => assert!(done.is_some(), "{step}: given back to the evaluator"),
            Err(e) => panic!("{step}: {e}"),
        }
    }
}

/// Every step that needs all the rows of its table, over a table larger than what it may hold: the rows, their order,
/// their types and the first error are the evaluator's, however little is held, and the rows were on the disk.
#[test]
fn steps_that_set_rows_aside_are_the_evaluators() {
    let dir = TempDir::new("pieces-aside");
    std::fs::create_dir_all(dir.path().join("in")).unwrap();
    for f in 0..4u64 {
        let mut r = Rng(f + 70);
        let mut text = "Id,Key,Name,Value,Day,Kind\n".to_string();
        for i in 0..70 {
            let value = match r.below(9) {
                0 => String::new(),
                n => format!("{}.{}", n * r.below(900), r.below(1000)),
            };
            let name = r.pick(&["north", "North", "sud", "é", "", "une longue ligne de texte"]);
            let (key, day, kind) = (r.below(60), 1 + r.below(28), r.pick(&["a", "b", "c"]));
            let id = f * 70 + i;
            text.push_str(&format!("{id},{key},{name},{value},2026-01-{day:02},{kind}\n"));
        }
        std::fs::write(dir.path().join(format!("in/part{f}.csv")), text).unwrap();
    }
    let labels: String = (0..150).map(|i| format!("{},label {i}\n", i * 7 % 90)).collect();
    std::fs::write(dir.path().join("labels.csv"), format!("Ref,Label\n{labels}")).unwrap();
    let opts = SourceOptions {
        file_roots: vec![dir.path().to_path_buf()],
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    };
    let mut steps: Vec<String> = [
        "Table.Sort(T, {{\"Name\", Order.Descending}, \"Value\"})",
        "Table.Sort(T, \"Kind\")",
        // rows in order already, and in the other one
        "Table.Sort(T, \"Id\")",
        "Table.Sort(T, {{\"Id\", Order.Descending}})",
        "Table.Sort(T, {each Text.Length([Name]), {each List.Count(Record.ToList(_)), 1}, \"Key\"})",
        "Table.Sort(T, {\"Mixed\", \"Id\"})",
        "Table.AddRankColumn(T, \"Rank\", {{\"Key\", Order.Descending}})",
        "Table.AddRankColumn(T, \"Rank\", {\"Kind\", \"Key\"}, [RankKind = RankKind.Dense])",
        "Table.AddRankColumn(T, \"Rank\", \"Name\", [RankKind = RankKind.Ordinal])",
        "Table.ReverseRows(T)",
        "Table.FillUp(Table.ReplaceValue(T, \"\", null, Replacer.ReplaceValue, {\"Name\"}), {\"Name\", \"Value\"})",
        "Table.FillUp(Table.AddColumn(T, \"Few\", each if [Id] = 77 then 1 else null), {\"Few\"})",
        "Table.LastN(T, each [Id] > 200)",
        "Table.RemoveLastN(T, each [Id] > 200)",
        "Table.LastN(T, each true)",
        "Table.RemoveLastN(T, each true)",
        "Table.Pivot(Table.SelectColumns(T, {\"Key\", \"Kind\", \"Value\"}), {\"a\", \"b\", \"c\"}, \"Kind\", \"Value\", List.Sum)",
        "Table.Pivot(Table.SelectColumns(T, {\"Id\", \"Kind\", \"Value\"}), {\"c\", \"a\"}, \"Kind\", \"Value\")",
        "Table.Pivot(Table.SelectColumns(T, {\"Kind\", \"Value\"}), {\"c\", \"a\"}, \"Kind\", \"Value\", List.Median)",
        "Table.Group(T, {\"Key\"}, {{\"Sum\", each List.Sum([Value])}, {\"Rows\", Table.RowCount}, {\"Names\", each List.Count(List.Distinct([Name]))}})",
        "Table.Group(T, {\"Key\", \"Name\"}, {{\"Middle\", each List.Median([Value])}, {\"All\", each Text.Combine([Kind])}})",
        "Table.Group(T, {\"Id\"}, {{\"First\", each [Name]{0}}})",
        "Table.Group(T, {\"Kind\"}, {{\"Middle\", each List.Median([Value])}, {\"Rows\", each Table.RowCount(_)}}, GroupKind.Local)",
        "Table.Distinct(T, {\"Key\", \"Kind\"})",
        "Table.Distinct(T)",
        // a step that two others read
        "Table.ExpandTableColumn(Table.NestedJoin(T, {\"Key\"}, Table.Group(T, {\"Key\"}, {{\"All\", each List.Sum([Value])}}), {\"Key\"}, \"g\"), \"g\", {\"All\"})",
        "Table.Combine({Table.SelectRows(T, each [Id] > 250), T})",
        "Table.Combine({Table.Sort(T, \"Name\"), Table.Distinct(T, {\"Kind\"})})",
        "Table.Combine({Table.ReplaceErrorValues(Table.TransformColumnTypes(T, {{\"Name\", Int64.Type}}), {{\"Name\", 0}}), T})",
    ]
    .map(String::from)
    .to_vec();
    for kind in 0..8 {
        for (left, lk, right, rk, read) in [
            ("T", "Key", "L", "Ref", "Label"),
            ("L", "Ref", "T", "Key", "Name"),
            ("T", "Mixed", "L", "Ref", "Label"),
            // a right table small enough to be held beside a left one that is not
            ("T", "Key", "Table.SelectRows(L, each [Ref] < 12)", "Ref", "Label"),
        ] {
            steps.push(format!(
                "Table.ExpandTableColumn(Table.NestedJoin({left}, {{\"{lk}\"}}, {right}, {{\"{rk}\"}}, \"j\", {kind}), \"j\", {{\"{read}\"}})"
            ));
            steps.push(format!(
                "Table.Join({left}, {{\"{lk}\"}}, {right}, {{\"{rk}\"}}, {kind})"
            ));
        }
        steps.push(format!(
            "Table.RemoveColumns(Table.NestedJoin(T, {{\"Key\", \"Name\"}}, T2, {{\"K\", \"N\"}}, \"j\", {kind}), {{\"j\"}})"
        ));
    }
    let query = |step: &str| {
        let read = "let Listed = Folder.Files(\"in\"), \
             Read = Table.AddColumn(Listed, \"File\", each Table.PromoteHeaders(Csv.Document([Content], [Encoding = 65001]))), \
             All = Table.ExpandTableColumn(Table.SelectColumns(Read, {\"File\"}), \"File\", {\"Id\", \"Key\", \"Name\", \"Value\", \"Day\", \"Kind\"}), \
             Typed = Table.TransformColumnTypes(All, {{\"Id\", Int64.Type}, {\"Key\", Int64.Type}, {\"Name\", type text}, {\"Value\", type number}, {\"Day\", type date}}) in \
             Table.AddColumn(Typed, \"Mixed\", each if [Kind] = \"a\" then [Key] else if [Kind] = \"b\" then [Name] else [Day])";
        format!(
            "let T = {read}, T2 = Table.RenameColumns(Table.SelectRows({read}, each [Id] < 300), {{{{\"Key\", \"K\"}}, {{\"Name\", \"N\"}}}}), \
             L = Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"labels.csv\"))), {{{{\"Ref\", Int64.Type}}}}) in {step}"
        )
    };
    let mut failed = Vec::new();
    for step in &steps {
        let query = query(step);
        for held in [1, 2_000] {
            let mut opts = opts.clone();
            opts.limits.held_bytes = held;
            match compared(&query, &opts) {
                Ok(Some(_)) => {}
                Ok(None) => failed.push(format!("{step}, {held} held: given back to the evaluator")),
                Err(e) => failed.push(format!("{step}, {held} held: {e}")),
            }
            let query = query.clone();
            let shelved = on_eval_thread(move || {
                let (main, shared) = parsed(&query, &opts)?;
                let _ = stream(&main, &mut eval::Interp::new(&opts, shared), &mut |_, _| Ok(()));
                Ok(eval::pieces::shelf::WRITTEN.with(std::cell::Cell::get))
            });
            // (a run of equal keys is all a local group holds, and a small right table all most merges do)
            let both = |kind: &str| step.starts_with("Table.Join") && step.contains(kind);
            let small = step.contains("< 12") && ![", 2)", ", 3)", ", 5)", ", 7)"].into_iter().any(both);
            if shelved == Ok(0) && !step.contains("Local") && !(small && held > 1) {
                failed.push(format!("{step}, {held} held: no row went to the disk"));
            }
            if failed.len() > 5 {
                break;
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// Who waits for a refresh is told the rows read as they are, those of a step that gives none before the last one
/// too, and from the start again when the query is.
#[test]
fn the_rows_read_are_told_as_they_are() {
    let dir = TempDir::new("pieces-told");
    let mut opts = folder(dir.path(), 9, None);
    let types = "{{\"Id\", Int64.Type}, {\"Key\", Int64.Type}}";
    let plain = combined("Table.PromoteHeaders(Csv.Document(p))");
    let one = format!(
        "Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(File.Contents(\"in/part0.csv\"))), {types})"
    );
    for (query, all) in [
        (format!("Table.Sort({plain}, {{\"Key\", \"Id\"}})"), 360),
        (
            format!("Table.Group({plain}, {{\"Key\"}}, {{{{\"n\", Table.RowCount}}}})"),
            360,
        ),
        // by the fast path
        (one, 40),
    ] {
        let told = Arc::new(Mutex::new(Vec::new()));
        let to = Arc::clone(&told);
        opts.rows_read = Some(crate::RowsRead::new(move |rows| to.lock().unwrap().push(rows)));
        load_m_chunks(&query, &opts, &mut |_| Ok(())).unwrap();
        let told = told.lock().unwrap();
        assert!(told.windows(2).all(|w| w[0] < w[1]), "{told:?}: {query}");
        assert_eq!(told.last(), Some(&all), "{told:?}: {query}");
        assert!(all < 100 || told.len() > 4, "{told:?}: {query}");
    }
}

/// The files under `dir` this process has open.
fn open_under(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let dir = dir.canonicalize().unwrap();
    // (only Linux lists them)
    let listed = std::fs::read_dir("/proc/self/fd").into_iter().flatten().flatten();
    let files = listed.filter_map(|f| std::fs::read_link(f.path()).ok());
    files.filter(|f| f.starts_with(&dir)).collect()
}

/// A query stopped between any two of its pieces says so, gives no more of them, and has closed its files when it
/// answers, whether its rows leave as they come or are kept to the end.
#[test]
fn a_query_stopped_between_two_pieces_leaves_nothing_behind() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = TempDir::new("pieces-stopped");
    let mut opts = folder(dir.path(), 9, None);
    opts.culture = Some("en-US".into());
    let plain = "Table.PromoteHeaders(Csv.Document(p))";
    let one = "let S = Table.PromoteHeaders(Csv.Document(File.Contents(\"in/part0.csv\"))) in S";
    let typed =
        format!("Table.TransformColumnTypes({one}, {{{{\"Id\", Int64.Type}}, {{\"Key\", Int64.Type}}}})");
    let merged = format!(
        "Table.ExpandTableColumn(Table.NestedJoin({typed}, {{\"Key\"}}, Table.Distinct({typed}, {{\"Key\"}}), \
         {{\"Key\"}}, \"J\"), \"J\", {{\"Id\"}}, {{\"First\"}})"
    );
    let rows: String = (0..400).map(|i| format!("{i},{}\n", i % 7)).collect();
    std::fs::write(dir.join("in/part0.csv"), format!("Id,Key\n{rows}")).unwrap();
    // `at`: the piece that stops it; whether the flag is the evaluation's own or its command's
    let run = |query: &str, at: usize, own: bool| {
        let flag = Arc::new(AtomicBool::new(false));
        let mut opts = opts.clone();
        if own {
            opts.cancel = Some(Cancel::new(vec![Arc::clone(&flag)]));
        }
        let _ends = bicraft_env::deadline::stop_with(match own {
            true => Vec::new(),
            false => vec![Arc::clone(&flag)],
        });
        let mut given = 0;
        let done = load_m_chunks(query, &opts, &mut |_| {
            given += 1;
            if given == at {
                flag.store(true, Ordering::Relaxed);
            }
            Ok(())
        });
        assert_eq!(
            open_under(dir.path()),
            Vec::<std::path::PathBuf>::new(),
            "{query}"
        );
        (done.map(|_| ()), given)
    };
    // (a column without a type: its pieces are kept)
    let untyped = format!("Table.AddColumn({typed}, \"More\", each if [Id] > 90 then [Key] else null)");
    let doubled = format!("Table.AddColumn({typed}, \"More\", each [Id] * 2, Int64.Type)");
    for query in [combined(plain), doubled, untyped, merged] {
        let (done, all) = run(&query, 0, true);
        assert!(done.is_ok() && all > 3, "{all} pieces, {done:?}: {query}");
        for at in 1..all {
            for own in [true, false] {
                let (done, given) = run(&query, at, own);
                assert_eq!(done, Err(Error::LimitExceeded(CANCELLED.into())), "{at}: {query}");
                assert_eq!(given, at, "{query}");
            }
        }
    }
    // the pieces a thread read before it was stopped are not given either
    let flag = Arc::new(AtomicBool::new(false));
    opts.cancel = Some(Cancel::new(vec![Arc::clone(&flag)]));
    let (query, stopped) = (combined(plain), opts.clone());
    let given = on_eval_thread(move || {
        let (main, shared) = parsed(&query, &stopped)?;
        let mut given = 0;
        let done = stream(&main, &mut eval::Interp::new(&stopped, shared), &mut |_, _| {
            given += 1;
            flag.store(given == 2, Ordering::Relaxed);
            Ok(())
        });
        assert_eq!(done, Some(Err(Error::LimitExceeded(CANCELLED.into()))));
        Ok(given)
    });
    assert_eq!(given, Ok(2));
    // the first rows are enough: a file whose next record never ends is not read on, nor left open
    opts.cancel = None;
    let endless = format!("Id,Key\n{rows}1,\"{}", "a text\n".repeat(300_000));
    std::fs::write(dir.join("in/part0.csv"), endless).unwrap();
    let left_open = on_eval_thread({
        let dir = dir.path().to_path_buf();
        move || {
            let (main, shared) = parsed(&typed, &opts)?;
            let mut enough = |_: &mut eval::Interp, _| Err(Halt::Enough);
            let done = stream(&main, &mut eval::Interp::new(&opts, shared), &mut enough);
            let left_open = open_under(&dir);
            assert_eq!(done, Some(Ok(())));
            Ok(left_open)
        }
    });
    assert_eq!(left_open, Ok(Vec::new()));
}

/// Two letters of Windows-1252 whose bytes are the mark of UTF-16 are letters wherever a piece of the file begins.
#[test]
fn letters_that_look_like_a_mark_are_read_as_letters() {
    let dir = TempDir::new("pieces-marks");
    let mut bytes = b"Name,Id\n".to_vec();
    for i in 0..400 {
        bytes.extend_from_slice(match i % 3 {
            0 => &[0xFF, 0xFE],
            1 => &[0xFE, 0xFF],
            _ => &[0xEF, 0xBB, 0xBF],
        });
        bytes.extend_from_slice(format!(",{i}\n").as_bytes());
    }
    std::fs::write(dir.join("t.csv"), bytes).unwrap();
    let opts = SourceOptions {
        file_roots: vec![dir.path().to_path_buf()],
        ..SourceOptions::default()
    };
    let query = "let T = Table.PromoteHeaders(Csv.Document(File.Contents(\"t.csv\"), [Encoding = 1252])) in\n\
                 Table.AddColumn(T, \"Long\", each Text.Length([Name]), Int64.Type)";
    if let Err(e) = compared(query, &opts) {
        panic!("{e}");
    }
    let shown = whole(query, &opts).0.unwrap();
    assert!(
        shown.contains("\u{FF}\u{FE}") && shown.contains("\u{FE}\u{FF}"),
        "{shown:.300}"
    );
}

/// The error is the one of the innermost step though a step after it was refused at a row before.
#[test]
fn a_step_refused_early_leaves_its_place_to_an_error_before_it() {
    let dir = TempDir::new("pieces-refused");
    let rows: String = (0..400).map(|i| format!("{i},2026-01-05\n")).collect();
    std::fs::write(dir.join("t.csv"), format!("Id,Day\n{rows}")).unwrap();
    let opts = SourceOptions {
        file_roots: vec![dir.path().to_path_buf()],
        ..SourceOptions::default()
    };
    for (table, told) in [
        ("5", "We cannot convert the value 5 to type Table"),
        ("#table({\"a\"}, {})", "explicit offset"),
    ] {
        let query = format!(
            "let T = Table.PromoteHeaders(Csv.Document(File.Contents(\"t.csv\"))), \
             A = Table.AddColumn(T, \"More\", each if [Id] = \"390\" then {table} else #table({{\"a\"}}, {{{{1}}}})), \
             E = Table.ExpandTableColumn(A, \"More\", {{\"a\"}}) in\n\
             Table.TransformColumnTypes(E, {{{{\"Day\", type datetimezone}}}})"
        );
        let wanted = whole(&query, &opts).1;
        assert!(wanted.contains(told), "{wanted}");
        assert_eq!(compared(&query, &opts), Ok(Some((0, false))), "{query}");
    }
}
