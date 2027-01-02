//! The steps run on columns (`cols.rs`, `eval/blocks.rs`, `lib/columns.rs`, G248) against the
//! evaluator row by row ([`SourceOptions::by_rows`]): generated tables of every kind of cell
//! through generated steps, in several cultures, must give the same values (the kind of number
//! included), the same errors in cells, the same error that stops the query and the same count of
//! evaluation steps. Blocks are tiny in tests, so these small tables cross many of them.

pub(in crate::m) mod pieces;
mod rowwise;

use std::sync::{Arc, Mutex};

use super::*;
use crate::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, Connectors, NavEntry, RemoteColumn, RemoteQuery,
    RemoteRows, RemoteType, RemoteValue, Source,
};
use crate::tempdir::TempDir;

/// Tiny deterministic PRNG (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len())]
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

/// A value in full: the kind of a number, nested tables, an error's parts.
fn show(v: &Value, out: &mut String) {
    let mut each = |open: &str, vals: &mut dyn Iterator<Item = &Value>, close: &str| {
        out.push_str(open);
        for v in vals {
            show(v, out);
            out.push_str(", ");
        }
        out.push_str(close);
    };
    match v {
        Value::List(l) => each("{", &mut l.iter(), "}"),
        Value::Record(r) => each(&format!("[{:?}: ", r.names), &mut r.values.iter(), "]"),
        Value::Table(t) => show_table(t, out),
        Value::Number(Num::F(x)) => out.push_str(&format!("F {x:?} {:x}", x.to_bits())),
        Value::Error(e) => {
            out.push_str(&format!("error {} {} ", e.reason, e.message));
            show(&e.detail, out);
        }
        Value::Function(_) => out.push_str("function"),
        v => out.push_str(&format!("{v:?}")),
    }
}

fn show_table(t: &Table, out: &mut String) {
    let names: Vec<String> = t
        .columns
        .iter()
        .map(|c| format!("{} {:?} {:?} {}", c.name, c.ty.kind, c.ty.facet, c.ty.nullable))
        .collect();
    out.push_str(&format!("table {names:?} {} rows\n", t.rows.len()));
    for i in 0..t.rows.len() {
        for c in 0..t.columns.len() {
            show(&t.rows.value(i, c), out);
            out.push_str(" | ");
        }
        out.push('\n');
    }
}

/// What a query gives, and the evaluation steps counted.
struct Outcome {
    value: String,
    /// The table loaded into a model, in full (NaN is equal to itself).
    loaded: String,
    steps: u64,
}

/// A table as a model's columns take it: each one's type, distinct values and codes.
fn loaded_as(chunk: Result<crate::Chunk, Error>) -> String {
    let chunk = match chunk {
        Ok(c) => c,
        Err(e) => return format!("{e:?}"),
    };
    let mut out = format!("{} rows\n", chunk.row_count());
    let kinds: Vec<_> = (0..chunk.columns().len()).map(|i| chunk.date_kind(i)).collect();
    for (c, kind) in chunk.into_columns().into_iter().zip(kinds) {
        let mut coded = bicraft_vertipaq::CodedColumn::default();
        c.values.append_to(&mut coded).unwrap();
        let (values, codes) = (coded.distinct(), coded.codes());
        out.push_str(&format!(
            "{} {:?} {kind:?} {values:?} {codes:?}\n",
            c.name, c.data_type
        ));
    }
    out
}

fn run(query: &str, opts: &SourceOptions, by_rows: bool) -> Outcome {
    let (query, mut opts) = (query.to_string(), opts.clone());
    opts.by_rows = by_rows;
    on_eval_thread(move || {
        let (main, shared) = parsed(&query, &opts)?;
        let mut interp = eval::Interp::new(&opts, shared);
        let r = interp.eval(&main, &None);
        let mut value = String::new();
        let mut loaded = String::new();
        match r {
            Ok(v) => {
                show(&v, &mut value);
                if let Value::Table(t) = &v {
                    loaded = loaded_as(to_chunk(t, !opts.strict_errors, !opts.by_rows));
                }
            }
            Err(Flow::Err(e)) => show(&Value::Error(e), &mut value),
            Err(Flow::Fatal(e)) => value = format!("stopped: {e}"),
        }
        let steps = interp.steps();
        Ok(Outcome { value, loaded, steps })
    })
    .unwrap()
}

/// Runs `query` both ways and compares; what it gave.
#[track_caller]
fn same(query: &str, opts: &SourceOptions) -> Outcome {
    let (columns, rows) = (run(query, opts, false), run(query, opts, true));
    if columns.value != rows.value {
        let at = columns
            .value
            .lines()
            .zip(rows.value.lines())
            .position(|(a, b)| a != b);
        let line = |o: &Outcome| o.value.lines().nth(at.unwrap_or(0)).map(str::to_string);
        panic!(
            "{query}\nline {at:?} by columns: {:#?}\nby rows: {:#?}",
            line(&columns),
            line(&rows)
        );
    }
    assert!(
        columns.loaded == rows.loaded,
        "{query}\nby columns: {:.900}\nby rows: {:.900}",
        columns.loaded,
        rows.loaded
    );
    assert_eq!(columns.steps, rows.steps, "{query}\n{:.900}", rows.value);
    columns
}

fn culture(name: &str) -> SourceOptions {
    SourceOptions {
        culture: Some(name.to_string()),
        ..SourceOptions::default()
    }
}

const NUMBERS: &[&str] = &[
    "1",
    "-12",
    "007",
    "0",
    "-0",
    "0.0",
    "-0.00",
    "1.50",
    "-0.25",
    "1,5",
    "12,50",
    "100",
    "1000",
    "3.14159",
    "123456789012345",
    "1234567890123456",
    "123456789012345678",
    "9999999999999999999",
    "0.1",
    "0.30",
    "1e3",
    "12.34567",
    "1 234,5",
    "1,234.5",
    "1.234,5",
    "$2.675",
    "2,675 €",
    "10%",
    "(2.5)",
    "NaN",
    "+3",
    " 7 ",
    "5.",
    ".5",
    "2.5",
    "3.5",
    "0.00005",
];
const TEXTS: &[&str] = &[
    "",
    "a",
    "A",
    "b",
    "é",
    "É",
    "ß",
    "x y",
    " pad ",
    "north",
    "North",
    "South",
    "true",
    "FALSE",
    "abc",
    "€",
    "-",
    "a,b",
    "say \"hi\"",
    "two\nlines",
];
const DATES: &[&str] = &[
    "2026-01-05",
    "2026-12-31",
    "2026-02-30",
    "05/01/2026",
    "1/5/2026 12:00",
    "2026-01-05T10:30:00",
    "31.12.2026",
    "Jan 5, 2026",
    "12:30",
    "31/12/2026 10:30 +02:00",
    "5 de janeiro de 2026",
    "1.02:03:04",
    "1899-12-30",
    "0100-01-01",
];
const TYPES: &[&str] = &[
    "Int64.Type",
    "Int64.Type",
    "type number",
    "type number",
    "Currency.Type",
    "Percentage.Type",
    "Decimal.Type",
    "Int32.Type",
    "Byte.Type",
    "Single.Type",
    "Double.Type",
    "type date",
    "type date",
    "type datetime",
    "type text",
    "type text",
    "type logical",
    "type time",
    "type duration",
    "type any",
    "type nullable number",
    "type datetimezone",
];
const CULTURES: &[&str] = &["en-US", "fr-FR", "de-DE", "sv-SE", "tr-TR", "ja-JP", ""];

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// A generated CSV text: a header of `width` names, then `rows` records whose columns are mostly
/// numbers, texts or dates; some short, some long, some quoted.
fn csv(r: &mut Rng, width: usize, rows: usize) -> String {
    let field = |s: &str, r: &mut Rng| {
        if s.contains([',', '"', '\n']) || r.chance(5) {
            quoted(s)
        } else {
            s.to_string()
        }
    };
    let mut out = (0..width).map(|i| format!("c{i}")).collect::<Vec<_>>().join(",");
    let kinds: Vec<usize> = (0..width).map(|_| r.below(4)).collect();
    // few distinct values in a column make groups and matches
    let few: Vec<bool> = (0..width).map(|_| r.chance(40)).collect();
    for _ in 0..rows {
        out.push_str(if r.chance(20) { "\r\n" } else { "\n" });
        let n = match r.below(30) {
            0 => width.saturating_sub(1),
            1 => width + 1,
            _ => width,
        };
        let cells: Vec<String> = (0..n)
            .map(|c| {
                let xs = match kinds.get(c) {
                    Some(0 | 1) => NUMBERS,
                    Some(2) => DATES,
                    _ => TEXTS,
                };
                let xs = if few.get(c) == Some(&true) { &xs[..4] } else { xs };
                let s = if r.chance(4) { "" } else { r.pick(xs) };
                field(s, r)
            })
            .collect();
        out.push_str(&cells.join(","));
    }
    if r.chance(50) {
        out.push('\n');
    }
    out
}

/// A generated scalar expression over the fields `cols` of a row (`prefix` empty), or over the cell
/// `_`.
fn scalar(r: &mut Rng, cols: &[String], depth: usize) -> String {
    let leaf = |r: &mut Rng| match r.below(12) {
        0 => r
            .pick(&["1", "0", "-2.5", "1e300", "0.1", "123456789012345678"])
            .to_string(),
        1 => quoted(r.pick(TEXTS)),
        2 => r
            .pick(&[
                "null",
                "true",
                "false",
                "#date(2026, 1, 5)",
                "#duration(1, 2, 3, 4)",
                "#infinity",
                "Number.PI",
            ])
            .to_string(),
        3 => r.pick(&["Param", "Later", "Label"]).to_string(),
        4 if cols.len() > 1 && r.chance(40) => r.pick(&["[Missing]", "[Missing]?", "[c0]?"]).to_string(),
        _ if cols.is_empty() => "_".to_string(),
        _ => format!("[{}]", cols[r.below(cols.len())]),
    };
    if depth == 0 {
        return leaf(r);
    }
    let d = depth - 1;
    match r.below(23) {
        0..=2 => leaf(r),
        3..=5 => {
            let op = r.pick(&["+", "-", "*", "/", "+", "*", "&", "??"]);
            format!("({} {op} {})", scalar(r, cols, d), scalar(r, cols, d))
        }
        6..=8 => condition(r, cols, d),
        9 | 10 => format!(
            "(if {} then {} else {})",
            condition(r, cols, d),
            scalar(r, cols, d),
            scalar(r, cols, d)
        ),
        11 => format!("-{}", scalar(r, cols, d)),
        12 => format!("(try {} otherwise {})", scalar(r, cols, d), leaf(r)),
        13 => {
            let f = r.pick(&[
                "Text.Upper",
                "Text.Trim",
                "Text.Length",
                "Text.From",
                "Number.From",
                "Date.Year",
                "Date.From",
                "Number.Round",
                "Number.Abs",
                "Text.Proper",
                "Date.MonthName",
                "Int64.From",
                "Currency.From",
                "Number.Ln",
                "Number.Factorial",
                "Number.Atan",
                "Date.StartOfDay",
                "Date.EndOfDay",
                "Time.StartOfHour",
                "Date.WeekOfMonth",
            ]);
            format!("{f}({})", scalar(r, cols, d))
        }
        14 => {
            let f = r.pick(&[
                "Text.Start",
                "Text.Contains",
                "Text.PadStart",
                "Number.Mod",
                "Number.Round",
                "Date.AddDays",
                "Text.StartsWith",
                "Number.Power",
                "Date.ToText",
            ]);
            format!("{f}({}, {})", scalar(r, cols, d), scalar(r, cols, d))
        }
        15 => format!("Text.Upper({}, 1, 2, 3)", scalar(r, cols, d)),
        16 | 17 => {
            // names read twice, never, before or after another, hidden by an inner one, or in a cycle
            let last = r.pick(&["u", "u", "v + 1", "try w otherwise u", "let u = v in u", "w"]);
            let body = r.pick(&[
                "v & w",
                "w",
                "(v ?? u) = w",
                "if v = null then w else v",
                "try v + w otherwise u",
            ]);
            format!(
                "(let u = {}, v = {}, w = {last}, unread = {{1}} in {body})",
                scalar(r, cols, d),
                scalar(r, cols, d)
            )
        }
        18 => format!("(try {} otherwise {})", scalar(r, cols, d), scalar(r, cols, d)),
        19 | 20 => {
            let list = r.pick(&[
                "{\"a\", \"North\", \"\", \"b\"}",
                "{1, 0, -12, 1.5, null}",
                "{true, \"1\", 1}",
                "{}",
                "Keep",
                "Keep",
                "LateKeep",
                "{1, Param}",
            ]);
            format!("List.Contains({list}, {})", scalar(r, cols, d))
        }
        21 => format!("({} is {})", scalar(r, cols, d), r.pick(KINDS)),
        _ => format!("({} as {})", scalar(r, cols, d), r.pick(KINDS)),
    }
}

/// Row functions with a `try` read or caught, lists, records and functions of the query, of two
/// expressions `$a` and `$b`.
const SHAPES: &[&str] = &[
    "try $a catch (e) => e[Message]",
    "try $a catch () => $b",
    "try $a catch (e) => e[Reason] & Text.From($b)",
    "let t = try $a in if t[HasError] then t[Error][Message] else t[Value]",
    "(try $a)[Value]?",
    "try $a",
    "let t = try $a in if t[HasError] then $b else t[Value]",
    "let t = try $a in if t[HasError]? then t[Error][Reason] else t[Error]?",
    "try (try $a)[Error][Message] otherwise $b",
    "try Nested(1, $a) otherwise $b",
    "try Plus($b, $a) otherwise $a",
    "try (try $a)[Value] otherwise $b",
    "try List.Count({$a, $b}) otherwise 0",
    "List.Max({$a, $b})",
    "List.Sum({$a, $b, 1})",
    "List.NonNullCount(List.Distinct({$a, $b, $a, null}))",
    "Text.Combine({Text.From($a), Text.From($b)}, \"-\")",
    "Text.Combine(List.RemoveNulls({try Text.From($a) otherwise null, \"z\"}), \"/\")",
    "List.Transform({$a, $b, 1}, (x) => try x + Param otherwise x)",
    "{$a, $b, {null}}",
    "[p = $a, q = $b, s = p]",
    "[p = $a, q = p][q]",
    "[p = 1, p = $a]",
    "Twice($a)",
    "Twice(Later) + Nested($b, 2)",
    "Down(3) & $a",
    "Text.Split(Text.From($a), \"0\"){0}?",
    "Text.Split(Text.From($a), \"0\"){1}",
    "List.Accumulate({1..4}, $a, (s, x) => s + x)",
    "Record.FieldValues([p = $a, q = $b]){1}",
    "if $a = null then error \"none\" else {$b}",
    "($a as text) & \"x\"",
    "Value.Type($a)",
    "#datetimezone(2026, 1, 5, 0, 0, 0, 1, 0)",
    "Number.From(\"123456789012345678\")",
    "(let Param = $a in {Param, Later})",
    "List.First({$a, $b, error \"later\"}, null)",
];

/// A generated value of a row function of one of the [`SHAPES`].
fn carried(r: &mut Rng, cols: &[String]) -> String {
    let (a, b) = (scalar(r, cols, 2), scalar(r, cols, 1));
    r.pick(SHAPES).replace("$a", &a).replace("$b", &b)
}

/// The names the [`SHAPES`] read.
const NAMES: &str = "Param = 2, Label = \"a\", Later = 1 + 2, \
     Twice = (x) => if x = null then Label else x * Param, \
     Nested = (x, n as number, optional z) => Twice(x) + n, \
     Plus = (x as nullable number, n as text) => Text.From(x) & n, \
     Down = (n) => if n <= 0 then \"\" else \"d\" & @Down(n - 1)";

/// Each of the [`SHAPES`] over values of every kind, each of its two expressions raising an error for
/// some rows.
#[test]
fn row_functions_of_every_shape_are_the_evaluators() {
    let rows: Vec<String> = (0..VALUES.len() * 3)
        .map(|i| {
            format!(
                "{{{}, {}}}",
                VALUES[i % VALUES.len()],
                VALUES[(i * 7 + i / 25) % VALUES.len()]
            )
        })
        .collect();
    let table = format!("#table({{\"a\", \"b\"}}, {{{}}})", rows.join(", "));
    for shape in SHAPES {
        for (a, b) in [
            ("[a]", "[b]"),
            ("([a] + 1)", "[b]"),
            ("([a] & \"x\")", "([b] * 2)"),
        ] {
            let each = shape.replace("$a", a).replace("$b", b);
            same(
                &format!("let {NAMES}, Out = Table.AddColumn({table}, \"x\", each {each}) in Out"),
                &culture("en-US"),
            );
        }
    }
}

/// A name whose value has metadata (G331) read by a row function of either form: the values are the
/// evaluator's, and so is the metadata of what it gives.
#[test]
fn names_with_metadata_are_the_evaluators() {
    let names = "k = 5 meta [a = 1], l = {1, 2 meta [b = 2]} meta [c = 3], r = [p = 7 meta [d = 4]]";
    let table = "#table({\"x\"}, List.Transform({1..200}, each {_}))";
    for each in [
        "[x] + k",
        "List.Contains(l, [x])",
        "List.Sum({[x], k})",
        "if List.Count(List.Select(l, (i) => i = [x])) > 0 then k else [x]",
        "Text.From(List.Last(l)) & Text.From([x])",
        "Record.Field(r, \"p\") + [x]",
        "List.Reverse(l)",
        "k",
    ] {
        same(
            &format!("let {names} in Table.AddColumn({table}, \"y\", each {each})"),
            &culture("en-US"),
        );
        same(
            &format!(
                "let {names}, T = Table.AddColumn({table}, \"y\", each {each}), Y = T{{3}}[y] in \
                 {{Value.Metadata(Y), Value.Metadata(if Y is list then List.First(Y) else Y)}}"
            ),
            &culture("en-US"),
        );
    }
}

/// Dates with a time zone, those of offset 0 in cells and the others not, are compared, grouped and sorted by their
/// moment whichever they are.
#[test]
fn moments_of_every_offset_are_compared_alike() {
    let moment = |i: i64| {
        let hours = [0, 2, 0, -5, 0][(i % 5) as usize];
        format!(
            "#datetimezone(2024, 1, 1 + {}, {}, 0, 0, {hours}, 0)",
            i % 3,
            6 + hours
        )
    };
    let table = |name: &str, rows: std::ops::Range<i64>, step: i64| {
        let rows: Vec<String> = rows.map(|i| format!("{{{i}, {}}}", moment(i * step))).collect();
        format!("{name} = #table({{\"i\", \"at\"}}, {{{}}})", rows.join(", "))
    };
    for (left, right) in [(1, 1), (5, 1), (1, 5), (5, 5)] {
        let tables = format!("{}, {}", table("T", 0..40, left), table("R", 0..12, right));
        for step in [
            "Table.Group(T, {\"at\"}, {{\"n\", Table.RowCount}, {\"m\", each List.Max([i])}})",
            "Table.Group(T, {}, {{\"lo\", each List.Min([at])}, {\"hi\", each List.Max([at])}})",
            "Table.Sort(T, {{\"at\", Order.Descending}, {\"i\", Order.Ascending}})",
            "Table.Distinct(T, {\"at\"})",
            "Table.Join(T, {\"at\"}, Table.RenameColumns(R, {{\"i\", \"j\"}, {\"at\", \"when\"}}), {\"when\"})",
            "Table.ExpandTableColumn(Table.NestedJoin(T, {\"at\"}, R, {\"at\"}, \"r\"), \"r\", {\"i\"}, {\"j\"})",
            "Table.AddColumn(T, \"x\", (r) => Table.SelectRows(R, each [at] = r[at])[i])",
            "Table.AddColumn(T, \"x\", each List.Contains(R[at], [at]))",
            "Table.AddColumn(T, \"x\", each List.PositionOf(R[at], [at]))",
            "Table.AddColumn(T, \"x\", each R{[at = [at]]}?[i]?)",
            "Table.SelectRows(T, each [at] = #datetimezone(2024, 1, 2, 8, 0, 0, 2, 0))",
            "Table.SelectRows(T, each [at] > #datetimezone(2024, 1, 2, 5, 0, 0, 0, 0))",
            "Table.AddColumn(T, \"x\", each {[at] + #duration(0, 1, 0, 0), [at] is datetimezone, DateTimeZone.ToUtc([at])})",
            "Table.AddColumn(T, \"x\", each Text.From([at]) & DateTimeZone.ToText([at], \"yyyy-MM-dd HH:mm zzz\"))",
            "Table.ReplaceValue(T, #datetimezone(2024, 1, 1, 6, 0, 0, 0, 0), null, Replacer.ReplaceValue, {\"at\"})",
            "Table.FillDown(Table.ReplaceValue(T, 3, null, Replacer.ReplaceValue, {\"i\"}), {\"i\", \"at\"})",
        ] {
            same_but_steps(&format!("let {tables} in {step}"), &culture("en-US"));
        }
    }
}

const KINDS: &[&str] = &[
    "number",
    "text",
    "nullable number",
    "nullable text",
    "date",
    "logical",
    "any",
    "anynonnull",
    "null",
    "duration",
];

fn condition(r: &mut Rng, cols: &[String], depth: usize) -> String {
    let d = depth.saturating_sub(1);
    match r.below(8) {
        0 => format!(
            "({} and {})",
            condition_leaf(r, cols, d),
            condition_leaf(r, cols, d)
        ),
        1 => format!(
            "({} or {})",
            condition_leaf(r, cols, d),
            condition_leaf(r, cols, d)
        ),
        2 => format!("(not {})", condition_leaf(r, cols, d)),
        _ => condition_leaf(r, cols, d),
    }
}

fn condition_leaf(r: &mut Rng, cols: &[String], depth: usize) -> String {
    let op = r.pick(&["=", "<>", "<", "<=", ">", ">=", "="]);
    format!("({} {op} {})", scalar(r, cols, depth), scalar(r, cols, depth))
}

/// The query being generated: its steps, and the columns of the last one (as far as known).
struct Query {
    steps: Vec<String>,
    cols: Vec<String>,
    next: usize,
}

impl Query {
    fn col(&self, r: &mut Rng) -> String {
        self.cols
            .get(r.below(self.cols.len()))
            .cloned()
            .unwrap_or_else(|| "none".into())
    }

    fn step(&mut self, r: &mut Rng) {
        let prev = format!("S{}", self.steps.len() - 1);
        self.next += 1;
        let new = format!("n{}", self.next);
        let c = self.col(r);
        let step = match r.below(34) {
            0..=3 => {
                let ops: Vec<String> = (0..1 + r.below(3))
                    .map(|_| format!("{{\"{}\", {}}}", self.col(r), r.pick(TYPES)))
                    .collect();
                let culture = if r.chance(50) {
                    format!(", \"{}\"", r.pick(CULTURES))
                } else {
                    String::new()
                };
                format!(
                    "Table.TransformColumnTypes({prev}, {{{}}}{culture})",
                    ops.join(", ")
                )
            }
            4..=6 => {
                let when = condition(r, &self.cols, 2);
                format!("Table.SelectRows({prev}, each {when} or [{c}] <> \"zz\")")
            }
            7 if r.chance(30) => format!("Table.SelectRows({prev}, each {})", carried(r, &self.cols)),
            7 => format!("Table.SelectRows({prev}, each {})", condition(r, &self.cols, 2)),
            8..=10 => {
                let e = if r.chance(35) {
                    carried(r, &self.cols)
                } else {
                    scalar(r, &self.cols, 3)
                };
                self.cols.push(new.clone());
                let ty = r.pick(&["", "", ", type number", ", type text", ", Int64.Type"]);
                format!("Table.AddColumn({prev}, \"{new}\", each {e}{ty})")
            }
            11 | 12 => {
                let ops: Vec<String> = (0..1 + r.below(2))
                    .map(|_| {
                        let f = match r.below(4) {
                            0 => r
                                .pick(&[
                                    "Text.Trim",
                                    "Text.Upper",
                                    "Text.From",
                                    "Number.From",
                                    "Number.Abs",
                                    "Text.Clean",
                                ])
                                .to_string(),
                            1 => format!("each {}", carried(r, &[])),
                            _ => format!("each {}", scalar(r, &[], 2)),
                        };
                        let ty = r.pick(&["", ", type text", ", type number"]);
                        format!("{{\"{}\", {f}{ty}}}", self.col(r))
                    })
                    .collect();
                format!("Table.TransformColumns({prev}, {{{}}})", ops.join(", "))
            }
            13 => {
                if let Some(x) = self.cols.iter_mut().find(|x| **x == c) {
                    *x = new.clone();
                }
                format!("Table.RenameColumns({prev}, {{{{\"{c}\", \"{new}\"}}}})")
            }
            14 if self.cols.len() > 2 => {
                self.cols.retain(|x| *x != c);
                format!("Table.RemoveColumns({prev}, {{\"{c}\"}})")
            }
            15 => format!("Table.ReorderColumns({prev}, {{\"{c}\", \"{}\"}})", self.col(r)),
            16 => {
                self.cols.push(new.clone());
                match r.below(2) {
                    0 => format!("Table.DuplicateColumn({prev}, \"{c}\", \"{new}\")"),
                    _ => format!(
                        "Table.AddIndexColumn({prev}, \"{new}\", {})",
                        r.pick(&["1, 1", "0", "0.5, 2.5", "null, 3"])
                    ),
                }
            }
            17 | 18 => {
                let key = if r.chance(70) {
                    format!("\"{c}\"")
                } else {
                    format!("\"{c}\", \"{}\"", self.col(r))
                };
                let of = self.col(r);
                let agg = |r: &mut Rng| match r.below(26) {
                    21 => "each Table.RowCount(Table.Distinct(_))".to_string(),
                    22 => format!("each List.NonNullCount(List.Distinct([{of}]))"),
                    12 => format!("each List.Sum(List.Transform([{of}], each _ * 2))"),
                    13 => format!("each List.Sum([{of}]) - List.Min([{of}])"),
                    14 => format!("each List.First([{of}])"),
                    15 => format!("each Table.SelectRows(_, each [{of}] <> null){{0}}?"),
                    16 => format!("each List.Sum(Table.SelectRows(_, each [{of}] > 1)[{of}])"),
                    17 => format!("each try List.Sum([{of}]) otherwise [{c}]{{0}}"),
                    18 => format!("(t) => Text.Combine(List.Transform(t[{of}], Text.From), Label)"),
                    19 => format!("each List.Distinct([{of}])"),
                    20 => format!("each if Table.RowCount(_) > 1 then List.Median([{of}]) else Later"),
                    0 => "each Table.RowCount(_)".to_string(),
                    1 => format!("each List.Sum([{of}])"),
                    2 => format!("each List.Max([{of}])"),
                    3 => format!("each List.Average([{of}])"),
                    4 => format!("each Text.Combine([{of}], \"+\")"),
                    5 => "Table.RowCount".to_string(),
                    6 => format!("each List.Min([{of}])"),
                    7 => format!("(t) => List.Count(t[{of}])"),
                    8 => format!("each List.NonNullCount([{of}])"),
                    9 => format!("each List.Sum([{of}]) / Table.RowCount(_)"),
                    10 => format!("each List.Sum([{of}]?)"),
                    11 => "each List.Max([nope])".to_string(),
                    _ => format!("each List.Count(List.Distinct([{of}]))"),
                };
                let (a, b) = (agg(r), agg(r));
                let all = if r.chance(30) {
                    ", {\"all\", each _, type table}"
                } else {
                    ""
                };
                let how = r.pick(&[
                    "",
                    "",
                    "",
                    ", GroupKind.Local",
                    ", GroupKind.Local, Comparer.OrdinalIgnoreCase",
                    ", GroupKind.Global, Comparer.OrdinalIgnoreCase",
                ]);
                self.cols = vec![c.clone(), "g1".into(), "g2".into()];
                format!(
                    "Table.Group({prev}, {{{key}}}, {{{{\"g1\", {a}, type number}}, {{\"g2\", {b}}}{all}}}{how})"
                )
            }
            19 | 20 => {
                let kind = r.pick(&[
                    "LeftOuter",
                    "LeftOuter",
                    "LeftOuter",
                    "Inner",
                    "LeftAnti",
                    "LeftSemi",
                    "RightOuter",
                    "FullOuter",
                    "RightAnti",
                    "RightSemi",
                ]);
                let (rk, x) = (r.pick(&["c0", "c1"]), r.pick(&["c0", "c1", "c2", "nope"]));
                let join = format!(
                    "Table.NestedJoin({prev}, {{\"{c}\"}}, Other, {{\"{rk}\"}}, \"nested\", JoinKind.{kind})"
                );
                if r.chance(20) {
                    self.cols.push("nested".into());
                    join
                } else {
                    self.cols.push(new.clone());
                    format!(
                        "Table.ExpandTableColumn({join}, \"nested\", {{\"{x}\", \"c1\"}}, {{\"{new}\", \"{new}b\"}})"
                    )
                }
            }
            21 => {
                let order = r.pick(&["Order.Ascending", "Order.Descending"]);
                match r.below(3) {
                    0 => format!(
                        "Table.Sort({prev}, {{{{\"{c}\", {order}}}, {{\"{}\", Order.Ascending}}}})",
                        self.col(r)
                    ),
                    1 => format!(
                        "Table.FirstN(Table.Sort({prev}, {{{{\"{c}\", {order}}}, {{\"{}\", Order.Descending}}}}), {})",
                        self.col(r),
                        r.pick(&["9", "1", "40", "0"])
                    ),
                    _ if r.chance(40) => {
                        format!("Table.Distinct({prev}, {{\"{c}\", Comparer.OrdinalIgnoreCase}})")
                    }
                    _ => format!("Table.Distinct({prev}, {{\"{c}\"}})"),
                }
            }
            22 => match r.below(4) {
                0 => format!("Table.Skip({prev}, 3)"),
                1 => format!("Table.Range({prev}, 2, 25)"),
                2 => format!("Table.ReverseRows({prev})"),
                _ => format!("Table.LastN({prev}, 30)"),
            },
            23..=29 => self.reshaped(r, &prev, &c, &new),
            _ => match r.below(5) {
                0 => format!("Table.FillDown({prev}, {{\"{c}\"}})"),
                1 => format!("Table.ReplaceValue({prev}, \"a\", \"z\", Replacer.ReplaceText, {{\"{c}\"}})"),
                2 => format!("Table.RemoveRowsWithErrors({prev}, {{\"{c}\"}})"),
                3 => {
                    let d = self.col(r);
                    let more = if d == c {
                        String::new()
                    } else {
                        format!(", {{\"{d}\", \"bad\"}}")
                    };
                    format!("Table.ReplaceErrorValues({prev}, {{{{\"{c}\", null}}{more}}})")
                }
                _ => format!("Table.SelectColumns({prev}, {{\"{c}\", \"extra\"}}, MissingField.UseNull)"),
            },
        };
        self.steps.push(step);
    }

    /// A step that puts tables together or reshapes `prev`, of its column `c` for one.
    fn reshaped(&mut self, r: &mut Rng, prev: &str, c: &str, new: &str) -> String {
        let d = self.col(r);
        match r.below(16) {
            0 => {
                self.cols.extend(["c0", "c1"].map(String::from));
                let more = r.pick(&[
                    "Other",
                    "Other, Table.FirstN(Other, 3)",
                    "#table({\"c1\", \"zz\"}, {{1, {1}}, {null, \"é\"}})",
                ]);
                format!("Table.Combine({{{prev}, {more}, Table.Skip({prev}, 5)}})")
            }
            1 => {
                self.cols = vec![c.into(), format!("{new}a"), new.into()];
                format!("Table.UnpivotOtherColumns({prev}, {{\"{c}\"}}, \"{new}a\", \"{new}\")")
            }
            2 => {
                self.cols = vec![format!("{new}a"), new.into()];
                format!("Table.Unpivot({prev}, {{\"{c}\", \"{d}\"}}, \"{new}a\", \"{new}\")")
            }
            3 => {
                self.cols.retain(|x| x != c && *x != d);
                self.cols.extend(["1", "a", "007"].map(String::from));
                let agg = r.pick(&[
                    "",
                    ", List.Sum",
                    ", List.Count",
                    ", List.Max",
                    ", each List.Count(_) + 1",
                ]);
                format!(
                    "Table.Pivot({prev}, {{\"1\", \"a\", \"007\", \"2026-01-05\"}}, \"{c}\", \"{d}\"{agg})"
                )
            }
            4 => {
                let by = r.pick(&[
                    "Splitter.SplitTextByDelimiter(\"-\")",
                    "Splitter.SplitTextByDelimiter(\"1\", QuoteStyle.Csv)",
                    "Splitter.SplitTextByAnyDelimiter({\"0\", \".\", \" \"})",
                    "Splitter.SplitTextByPositions({0, 2, 3})",
                    "Splitter.SplitTextByLengths({1, 2})",
                    "Splitter.SplitTextByEachDelimiter({\"0\"})",
                    "Splitter.SplitTextByEachDelimiter({\"0\", \"1\"}, QuoteStyle.Csv, true)",
                    "Splitter.SplitTextByAnyDelimiter({\"01\", \"-\"}, QuoteStyle.Csv, true)",
                    "Splitter.SplitTextByPositions({0, 2, 3}, true)",
                    "Splitter.SplitTextByLengths({1, 2}, true)",
                    "Splitter.SplitTextByRanges({{0, 2}, {1, 9}})",
                    "Splitter.SplitTextByRepeatedLengths(3)",
                    "Splitter.SplitTextByRepeatedLengths(3, true)",
                    "Splitter.SplitTextByWhitespace(QuoteStyle.Csv)",
                    "Splitter.SplitTextByCharacterTransition({\"0\"..\"9\"}, {\"-\", \".\", \"a\"..\"z\"})",
                    "Splitter.SplitTextByCharacterTransition({\"0\"..\"9\"}, each _ = \"-\")",
                    "each {_, 1}",
                ]);
                let to = r.pick(&[
                    "",
                    ", 2",
                    ", {\"p\", \"q\", \"r\"}",
                    ", {\"p\", \"q\"}, \"none\"",
                    ", 3, 0",
                ]);
                self.cols.retain(|x| x != c);
                self.cols.push(if to.contains('p') {
                    "p".into()
                } else {
                    format!("{c}.1")
                });
                format!("Table.SplitColumn({prev}, \"{c}\", {by}{to})")
            }
            5 => {
                let by = r.pick(&[
                    "Combiner.CombineTextByDelimiter(\"-\")",
                    "Combiner.CombineTextByDelimiter(\"a\", QuoteStyle.Csv)",
                    "each List.Count(_)",
                    "each Text.Combine(List.Transform(_, Text.From), Label)",
                    "(x) => x{0} & x{1}",
                    "each _",
                    "List.First",
                    "Combiner.CombineTextByEachDelimiter({\"+\"})",
                ]);
                self.cols.retain(|x| x != c && *x != d);
                self.cols.push(new.into());
                format!("Table.CombineColumns({prev}, {{\"{c}\", \"{d}\"}}, {by}, \"{new}\")")
            }
            6 => {
                self.cols.push(new.into());
                let record = r.pick(&["null", "null", "1", "error \"no\""]);
                format!(
                    "Table.ExpandRecordColumn(Table.AddColumn({prev}, \"rec\", each if [{c}] = \"100\" then {record} else [x = [{d}], y = 1]), \"rec\", {{\"x\", \"nope\"}}, {{\"{new}\", \"{new}b\"}})"
                )
            }
            8 => {
                self.cols = vec!["Column1".into(), "Column2".into()];
                format!("Table.DemoteHeaders({prev})")
            }
            9 => {
                self.cols = vec![c.into(), new.into()];
                let cut = r.pick(&[
                    "_",
                    "_",
                    "Table.Skip(_, 1)",
                    "Table.FirstN(Other, Table.RowCount(_))",
                ]);
                if r.chance(25) {
                    // the groups of two tables in one column
                    return format!(
                        "Table.ExpandTableColumn(Table.Combine({{Table.Group({prev}, {{\"{c}\"}}, {{{{\"all\", each _}}}}), Table.Group(Other, {{\"c1\"}}, {{{{\"all\", each _}}}})}}), \"all\", {{\"{d}\", \"c0\"}}, {{\"{new}\", \"{new}b\"}})"
                    );
                }
                format!(
                    "Table.ExpandTableColumn(Table.Group({prev}, {{\"{c}\"}}, {{{{\"all\", each {cut}, type table}}}}), \"all\", {{\"{d}\", \"c1\"}}, {{\"{new}\", \"{new}b\"}})"
                )
            }
            10 => {
                self.cols.push(new.into());
                let kind = r.pick(&["LeftOuter", "LeftOuter", "Inner", "FullOuter"]);
                let mut agg = || {
                    r.pick(&[
                        "List.Sum",
                        "List.Count",
                        "List.NonNullCount",
                        "List.Max",
                        "List.Min",
                        "List.Average",
                        "each List.Count(_) + 1",
                        "List.First",
                    ])
                };
                let (a, b) = (agg(), agg());
                format!(
                    "Table.AggregateTableColumn(Table.NestedJoin({prev}, {{\"{c}\"}}, Other, {{\"c0\"}}, \"nested\", JoinKind.{kind}), \"nested\", {{{{\"c1\", {a}, \"{new}\"}}, {{\"c0\", {b}, \"{new}b\"}}}})"
                )
            }
            11 | 12 => {
                self.cols.push(new.into());
                let list = r.pick(&[
                    "each {[C], [D]}",
                    "each if [C] = null then null else if [C] = [D] then {} else {[C], null, {1}}",
                    "each Text.Split(Text.From([C]), \"-\")",
                    "each if [C] = \"100\" then 1 else {[D]}",
                    "",
                ]);
                if list.is_empty() {
                    let by = r.pick(&[
                        "Splitter.SplitTextByDelimiter(\"-\", QuoteStyle.Csv)",
                        "Splitter.SplitTextByRepeatedLengths(2)",
                        "Splitter.SplitTextByPositions({0, 1, 1, 3})",
                        "Splitter.SplitTextByLengths({1, 0, 2})",
                    ]);
                    self.cols.pop();
                    let split = format!("Table.TransformColumns({prev}, {{{{\"{c}\", {by}}}}})");
                    return match r.below(4) {
                        0 => split,
                        1 => format!(
                            "Table.ExpandListColumn(Table.Skip(Table.Sort({split}, {{\"{d}\"}}), 2), \"{c}\")"
                        ),
                        2 => format!(
                            "Table.FillDown(Table.AddColumn({split}, \"{new}\", each try List.Count([{c}]) otherwise -1), {{\"{c}\"}})"
                        ),
                        _ => format!("Table.ExpandListColumn({split}, \"{c}\")"),
                    };
                }
                let list = list
                    .replace("[C]", &format!("[{c}]"))
                    .replace("[D]", &format!("[{d}]"));
                format!("Table.ExpandListColumn(Table.AddColumn({prev}, \"{new}\", {list}), \"{new}\")")
            }
            13 => {
                let blank = r.pick(&["\"\", null", "null, \"\"", "null", "\"\", 1, null, \"a\""]);
                format!(
                    "Table.SelectRows(Table.SelectColumns({prev}, List.Distinct({{\"{c}\", \"{d}\"}})), each not List.IsEmpty(List.RemoveMatchingItems(Record.FieldValues(_), {{{blank}}})))"
                )
            }
            14 => {
                self.cols.push(new.into());
                let of = r.pick(&[
                    "if [C] = null then null else if [C] = [D] then Other else Table.FirstN(Other, 2)",
                    "if [C] = [D] then #table({\"c1\"}, {}) else #table({\"c1\", \"z\"}, {{[C], 1}, {[D], 2}})",
                    "if [C] = \"100\" then 5 else Other",
                    "if [C] = [D] then {[c0 = 1], [c1 = 2]} else Other",
                ]);
                let of = of
                    .replace("[C]", &format!("[{c}]"))
                    .replace("[D]", &format!("[{d}]"));
                format!(
                    "Table.ExpandTableColumn(Table.AddColumn({prev}, \"{new}t\", each {of}), \"{new}t\", {{\"c1\", \"nope\"}}, {{\"{new}\", \"{new}b\"}})"
                )
            }
            _ => {
                let kind = r.pick(&[
                    "Inner",
                    "LeftOuter",
                    "RightOuter",
                    "FullOuter",
                    "LeftAnti",
                    "RightAnti",
                    "LeftSemi",
                    "RightSemi",
                ]);
                let right = r.pick(&["Other", "Table.FirstN(Other, 2)"]);
                format!(
                    "Table.Join({prev}, {{\"{c}\"}}, Table.PrefixColumns({right}, \"{new}\"), {{\"{new}.c0\"}}, JoinKind.{kind})"
                )
            }
        }
    }

    fn text(&self, data: &str, other: &str) -> String {
        let mut out = format!(
            "let\n  Other = Table.PromoteHeaders(Csv.Document({})),\n  \
             Keep = List.Buffer({{\"a\", \"é\", 1, 100, -0.25, null, #date(2026, 1, 5), true}}),\n  \
             {NAMES},\n",
            quoted(other)
        );
        for (i, s) in self.steps.iter().enumerate() {
            let s = s.replace("DATA", &quoted(data));
            out.push_str(&format!("  S{i} = {s},\n"));
        }
        // named by a row function before it is evaluated
        out.push_str(&format!(
            "  LateKeep = {{\"b\", 7}}\nin\n  S{}",
            self.steps.len() - 1
        ));
        out
    }
}

#[test]
fn generated_steps_give_the_same_table_by_columns_and_by_rows() {
    let mut stopped = 0u64;
    // `SEEDS=5000` for a longer look
    let seeds: u64 = std::env::var("SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(600);
    for seed in 1..=seeds {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let width = 3 + r.below(3);
        let rows = r.below(60);
        let data = csv(&mut r, width, rows);
        let other_rows = r.below(20);
        let other = csv(&mut r, 3, other_rows);
        let options = r.pick(&[
            "",
            ", [Delimiter = \",\", QuoteStyle = QuoteStyle.None]",
            ", [Columns = 4]",
            ", [Delimiter = \",\", ExtraValues = 1]",
        ]);
        let mut q = Query {
            steps: vec![
                format!("Csv.Document(DATA{options})"),
                "Table.PromoteHeaders(S0, [PromoteAllScalars = true])".into(),
            ],
            cols: (0..width).map(|i| format!("c{i}")).collect(),
            next: 0,
        };
        for _ in 0..1 + r.below(7) {
            q.step(&mut r);
        }
        let opts = culture(r.pick(CULTURES));
        let got = same(&q.text(&data, &other), &opts);
        stopped += u64::from(!got.value.starts_with("table"));
    }
    // most queries give a table: the comparison is not only one of errors
    assert!(stopped * 3 < seeds * 2, "{stopped} queries stopped");
}

/// The forms of `Csv.Document` its columns are not sliced for, a comparer of the query's own,
/// `Text.Proper` in Turkish and a change to `datetimezone` at a local offset (G108): the same by
/// columns and by rows; and each form of `Csv.Document` against another way to write it.
#[test]
fn generated_csv_forms_give_the_same_table_by_columns_and_by_rows() {
    let (mut tables, mut stopped) = (0, 0);
    for seed in 1..=400u64 {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let (width, rows) = (3 + r.below(3), r.below(40));
        let mut data = csv(&mut r, width, rows);
        // quotes, breaks and blanks anywhere
        for _ in 0..r.below(6) {
            let at = r.below(data.len());
            if data.is_char_boundary(at) {
                data.insert_str(at, r.pick(&["\"", "\r", " ", ",", "\"\"", "\t", ";"]));
            }
        }
        let quote = r.pick(&["QuoteStyle.Csv", "QuoteStyle.None"]);
        let extra = r.pick(&["ExtraValues.List", "ExtraValues.Ignore", "ExtraValues.Error"]);
        let form = r.pick(&[
            "Delimiter = {\",\", \";\"}",
            "Delimiter = \"\"",
            "Delimiter = {0, 2, 5}",
            "CsvStyle = CsvStyle.QuoteAlways",
            "Delimiter = \",\"",
        ]);
        let opts = SourceOptions {
            clock_local_offset_minutes: Some(-90),
            ..culture(r.pick(&["en-US", "fr-FR", "tr-TR"]))
        };
        let names = (1..=width)
            .map(|i| format!("\"c{i}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let query = format!(
            "let D = {}, S = Csv.Document(D, [{form}, Columns = {{{names}}}, QuoteStyle = {quote}, ExtraValues = {extra}]), \
             Same = (x, y) => Text.Lower(x) = Text.Lower(y), \
             T = Table.TransformColumnTypes(S, {{{{\"c1\", type datetimezone}}}}), \
             A = Table.AddColumn(T, \"has\", each Text.Contains([c2], \"A\", Same)), \
             B = Table.AddColumn(A, \"at\", each Text.PositionOf([c2], \"1\", Occurrence.Last, Same)), \
             P = Table.TransformColumns(B, {{{{\"c2\", Text.Proper}}}}) in P",
            quoted(&data)
        );
        if same(&query, &opts).value.starts_with("table") {
            tables += 1;
        } else {
            stopped += 1;
        }
        // one delimiter in a list, and positions split line by line
        let one = |delimiter: &str| {
            format!(
                "Csv.Document({}, [Delimiter = {delimiter}, Columns = {width}, QuoteStyle = {quote}])",
                quoted(&data)
            )
        };
        let (listed, alone) = (
            run(&one("{\",\"}"), &opts, false),
            run(&one("\",\""), &opts, false),
        );
        assert_eq!(listed.value, alone.value, "seed {seed}");
        let cut = format!(
            "Table.FromRows(List.Transform(Lines.FromText({}), Splitter.SplitTextByPositions({{0, 2, 5}})), 3)",
            quoted(&data)
        );
        let fixed = format!(
            "Csv.Document({}, [Delimiter = {{0, 2, 5}}, QuoteStyle = QuoteStyle.None])",
            quoted(&data)
        );
        let (fixed, cut) = (run(&fixed, &opts, false), run(&cut, &opts, false));
        assert_eq!(fixed.value, cut.value, "seed {seed}");
    }
    assert!(tables > stopped, "{stopped} queries stopped");
}

/// A model takes most of the columns of these tables straight as codes or as one machine number a
/// row, whatever their type: the
/// comparisons of this file are not between two runs of the general path.
#[test]
fn columns_held_as_cells_are_loaded_as_codes() {
    let query = "let S = Csv.Document(\"id,name,at,flag,n\" & Text.Combine(List.Transform({1..60}, each \"#(lf)\" & Text.From(_) & \",N\" & Text.From(Number.Mod(_, 7)) & \",2024-01-02,true,1.5\"))), \
         P = Table.PromoteHeaders(S), \
         T = Table.TransformColumnTypes(P, {{\"id\", Int64.Type}, {\"name\", type text}, {\"at\", type date}, {\"flag\", type logical}, {\"n\", Currency.Type}}), \
         U = Table.AddColumn(T, \"untyped\", each if [id] > 50 then [id] / 4 else [id]), \
         E = Table.AddColumn(U, \"error\", each if [id] = 9 then error \"no\" else [name], type text) in \
         Table.AddColumn(E, \"mixed\", each if [id] = 9 then [name] else [id])";
    let opts = SourceOptions::default();
    same(query, &opts);
    let query = query.to_string();
    let kinds = on_eval_thread(move || {
        let (main, shared) = parsed(&query, &opts)?;
        let mut interp = eval::Interp::new(&opts, shared);
        let t = finish_table(interp.eval(&main, &None))?;
        let columns = to_chunk(&t, true, true)?.into_columns();
        Ok(columns
            .into_iter()
            .map(|c| (c.name, c.data_type, !matches!(c.values, crate::Values::Cells(_))))
            .collect::<Vec<_>>())
    })
    .unwrap();
    let expected = [
        ("id", DataType::Int64, true),
        ("name", DataType::String, true),
        ("at", DataType::DateTime, true),
        ("flag", DataType::Boolean, true),
        ("n", DataType::Decimal, true),
        ("untyped", DataType::Double, true),
        ("error", DataType::String, true),
        // numbers written as texts beside a text: the general path
        ("mixed", DataType::String, false),
    ];
    assert_eq!(kinds, expected.map(|(n, t, c)| (n.to_string(), t, c)));
}

/// `rows` rows of an index `i` as text, from a CSV text, then `step` over it as `T`.
fn numbered(rows: usize, step: &str) -> String {
    let data: String = (0..rows).map(|i| format!("\n{i}")).collect();
    format!(
        "let T = Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document(\"i{data}\")), {{{{\"i\", Int64.Type}}}}), {step} in Out"
    )
}

#[test]
fn every_culture_types_the_texts_as_the_evaluator_does() {
    for name in CULTURES {
        for ty in TYPES {
            let mut data = String::from("a");
            for s in NUMBERS.iter().chain(DATES).chain(TEXTS) {
                data.push_str(&format!("\n{}", quoted(s)));
            }
            let query = format!(
                "Table.TransformColumnTypes(Table.PromoteHeaders(Csv.Document({})), {{{{\"a\", {ty}}}}}, \"{name}\")",
                quoted(&data)
            );
            same(&query, &culture("en-US"));
        }
    }
}

#[test]
fn the_first_row_that_stops_a_step_is_the_evaluators() {
    // a condition that is not logical from row 40 on: the message names that row's value
    let got = same(
        &numbered(
            100,
            "Out = Table.SelectRows(T, each if [i] < 40 then true else [i])",
        ),
        &culture("en-US"),
    );
    assert!(got.value.contains("40"), "{}", got.value);
    // two columns stopped by what no cell can hold: the evaluator meets the second column's first
    let step = "Two = Table.DuplicateColumn(T, \"i\", \"j\"), Id = Text.NewGuid(), Dice = Number.Random(), \
                Out = Table.TransformColumns(Two, {{\"i\", each if _ < 30 then _ else Id}, {\"j\", each if _ < 20 then _ else Dice}})";
    let got = same(&numbered(100, step), &culture("en-US"));
    assert!(got.value.contains("Number.Random"), "{}", got.value);
}

/// Values of every kind, as M text.
const VALUES: &[&str] = &[
    "null",
    "true",
    "false",
    "0",
    "-0.0",
    "1",
    "-2.5",
    "1e300",
    "#nan",
    "#infinity",
    "-#infinity",
    "Currency.From(1.5)",
    "Int64.From(1)",
    "123456789012345678",
    "\"a\"",
    "\"B\"",
    "\"\"",
    "\"\u{e9}\"",
    "#date(2026, 1, 5)",
    "#date(1899, 12, 30)",
    "#datetime(2026, 1, 5, 0, 0, 0)",
    "#time(12, 0, 0)",
    "#duration(1, 0, 0, 0)",
    "#datetimezone(2026, 1, 5, 0, 0, 0, 1, 0)",
    "{1}",
];

#[test]
fn every_operator_gives_the_same_on_every_pair_of_values() {
    let rows: Vec<String> = VALUES
        .iter()
        .flat_map(|a| VALUES.iter().map(move |b| format!("{{{a}, {b}}}")))
        .collect();
    let table = format!("#table({{\"a\", \"b\"}}, {{{}}})", rows.join(", "));
    let ops = [
        "+", "-", "*", "/", "&", "=", "<>", "<", "<=", ">", ">=", "and", "or", "??",
    ];
    let mut each: Vec<String> = ops.iter().map(|op| format!("[a] {op} [b]")).collect();
    each.extend(["-[a]", "not [a]", "if [a] then [b] else 0"].map(String::from));
    for e in each {
        same(
            &format!("Table.AddColumn({table}, \"x\", each {e})"),
            &culture("en-US"),
        );
    }
}

#[test]
fn types_and_lists_compare_every_value_the_same() {
    let table = format!("#table({{\"a\"}}, {{{{{}}}}})", VALUES.join("}, {"));
    let list = format!("{{{}}}", VALUES.join(", "));
    let query = |each: &str| {
        format!("let All = List.Buffer({list}), Out = Table.AddColumn({table}, \"x\", each {each}) in Out")
    };
    let mut each: Vec<String> = KINDS
        .iter()
        .flat_map(|k| [format!("[a] is {k}"), format!("[a] as {k}")])
        .collect();
    each.push("List.Contains(All, [a])".into());
    // one value at a time: a list the workers cannot hold is the evaluator's
    each.extend(VALUES.iter().map(|v| format!("List.Contains({{{v}}}, [a])")));
    each.push("try [a] + 1 otherwise try [a] & \"x\" otherwise \"none\"".into());
    for e in each {
        same(&query(&e), &culture("en-US"));
    }
}

/// What the generated queries seldom reach of the steps that reshape a table.
#[test]
fn reshaped_tables_are_the_evaluators() {
    let table = "#table({\"k\", \"a\", \"v\"}, {{1, \"x\", \"p-q\"}, {1, \"x\", null}, {1, \"y\", \"\"}, {2, \"x\", \"r\"}, {2, \"z\", \"s-t-u\"}, {3, null, null}})";
    for step in [
        // two values for one cell, none, and one that is null
        "Table.Pivot(T, {\"x\", \"y\", \"none\"}, \"a\", \"v\")",
        "Table.Pivot(T, {\"x\", \"y\"}, \"a\", \"v\", List.Max)",
        "Table.Pivot(T, {\"x\", \"x\"}, \"a\", \"v\", List.Count)",
        "Table.SplitColumn(T, \"v\", Splitter.SplitTextByDelimiter(\"-\"), 2, \"none\")",
        "Table.SplitColumn(T, \"v\", Splitter.SplitTextByDelimiter(\"-\"))",
        "Table.SplitColumn(Table.SelectRows(T, each [v] = null), \"v\", Splitter.SplitTextByDelimiter(\"-\"))",
        "Table.SplitColumn(Table.FirstN(T, 0), \"v\", Splitter.SplitTextByDelimiter(\"-\"))",
        "Table.CombineColumns(T, {\"v\", \"a\"}, Combiner.CombineTextByDelimiter(\"-\"), \"va\")",
        "Table.CombineColumns(T, {\"k\", \"a\"}, Combiner.CombineTextByDelimiter(\"-\"), \"ka\")",
        // an error, a list and a missing field in a record
        "Table.ExpandRecordColumn(Table.AddColumn(T, \"r\", each [x = if [k] = 2 then error \"no\" else {[k]}, y = [a]]), \"r\", {\"x\", \"y\", \"z\"})",
        "Table.ExpandRecordColumn(Table.AddColumn(T, \"r\", each if [k] = 3 then null else [x = [v]]), \"r\", {\"x\"}, {\"v2\"})",
        "Table.Combine({T, Table.AddColumn(T, \"l\", each {[k]}), #table({\"l\"}, {{{9}}})})",
        "Table.Combine({Table.NestedJoin(T, \"k\", T, \"k\", \"n\"), T})",
        "Table.Join(Table.NestedJoin(T, \"k\", T, \"k\", \"n\"), \"k\", #table({\"j\"}, {{1}, {9}}), \"j\", JoinKind.FullOuter)",
    ] {
        same(
            &format!("let T = {table}, Out = {step} in Out"),
            &culture("en-US"),
        );
    }
}

/// Runs of rows, and keys whatever their case, over values of every kind.
#[test]
fn runs_and_keys_whatever_their_case_are_the_evaluators() {
    let keys = [
        "\"a\"",
        "\"A\"",
        "\"straße\"",
        "\"STRASSE\"",
        "\"ı\"",
        "\"I\"",
        "null",
        "null",
        "0",
        "-0.0",
        "#nan",
        "#nan",
        "1",
        "Currency.From(1)",
        "true",
        "#date(2026, 1, 5)",
        "#datetime(2026, 1, 5, 0, 0, 0)",
        "\"\"",
        "\"B\"",
        "\"b\"",
    ];
    let rows: Vec<String> = (0..keys.len() * 4)
        .map(|i| format!("{{{}, {i}}}", keys[(i / 2 + i / 40 * 3) % keys.len()]))
        .collect();
    for rows in [rows.join(", "), String::new()] {
        for step in [
            "Table.Group(T, {\"k\"}, {{\"n\", each List.Sum([i])}, {\"all\", each _}}, GroupKind.Local)",
            "Table.Group(T, {\"k\"}, {{\"n\", each List.Sum([i])}}, GroupKind.Local, Comparer.OrdinalIgnoreCase)",
            "Table.Group(T, {\"k\"}, {{\"n\", each List.Sum([i])}}, GroupKind.Global, Comparer.OrdinalIgnoreCase)",
            "Table.Group(T, \"k\", {{\"n\", each List.Sum([i])}}, GroupKind.Local, (x, y) => Number.From(x <> y))",
            "Table.Distinct(T, {\"k\", Comparer.OrdinalIgnoreCase})",
        ] {
            same(
                &format!("let T = #table({{\"k\", \"i\"}}, {{{rows}}}), Out = {step} in Out"),
                &culture("en-US"),
            );
        }
    }
}

/// What a worker may not do is the evaluator's: a clock, a random number, a file, a query's step not
/// read yet, a limit. A `try` in the function would hide the worker's failure.
#[test]
fn a_worker_leaves_what_it_has_not_to_the_evaluator() {
    let dir = TempDir::new("workers");
    let mut opts = culture("en-US");
    opts.file_roots = vec![dir.to_path_buf()];
    opts.clock_utc_ms = Some(3_976_214_400_000);
    opts.clock_local_offset_minutes = Some(60);
    for each in [
        "each try {DateTime.LocalNow(), [i]} otherwise 0",
        "each try {Date.IsInCurrentYear(#date(2026, 1, 1)), [i]} otherwise 0",
        "each try {List.Random(1, 7), [i]} catch (e) => 0",
        "each try {Number.Random(), [i]} otherwise 0",
        "each List.Count(Nest) + [i]",
        "each try {File.Contents(\"none.csv\"), [i]} catch (e) => e[Message]",
        "each try {if [i] > 40 then Late else 0} catch (e) => e[Message]",
        "each try {if [i] > 40 then Broken else 0} catch (e) => e[Message]",
        "each try {#shared[Late]?, [i]} catch (e) => e[Message]",
        "each try {Later{0}, Table.RowCount(Whole), [i]} catch (e) => e[Message]",
        "each try {Deep(if [i] = 50 then 300 else [i])} catch (e) => e[Message]",
    ] {
        let step = format!(
            "Late = 7, Nest = List.Accumulate({{1..15000}}, {{}}, (s, x) => {{s}}), Later = {{Late}}, Whole = Table.FirstN(T, 3), Broken = error \"broken\", \
             Deep = (n) => if n <= 0 then 0 else 1 + @Deep(n - 1), Out = Table.AddColumn(T, \"x\", {each})"
        );
        let got = same(&numbered(100, &step), &opts);
        assert!(got.value.starts_with("table"), "{each}: {:.300}", got.value);
    }
    let mut opts = culture("en-US");
    let sums = numbered(200, "Out = Table.AddColumn(T, \"x\", each List.Sum({[i], 1, 2}))");
    let whole = same(&sums, &opts).steps;
    for part in [whole - 1, whole / 2] {
        opts.limits.max_steps = part;
        assert!(same_but_steps(&sums, &opts).starts_with("stopped"));
    }
    opts.limits.max_steps = whole;
    assert!(same(&sums, &opts).value.starts_with("table"));
    opts.limits.max_eval_depth = 12;
    same_but_steps(
        &numbered(30, "Out = Table.AddColumn(T, \"x\", each {{{{{{{{[i]}}}}}}}})"),
        &opts,
    );
}

/// Names a function's `let`s bind: one inside hides one outside from its own expressions only, and
/// a cycle is the evaluator's error.
#[test]
fn names_of_nested_lets_are_the_evaluators() {
    let table = "#table({\"a\", \"b\"}, {{1, \"x\"}, {null, \"y\"}, {3, null}})";
    for each in [
        "each let v = [a], w = v in let v = 9 in w",
        "each let v = [a], w = v in (let v = 9 in v + 1) + (w ?? 0)",
        "each let v = [a] in let v = 9, w = v in w",
        "each let v = [a], w = v + 1 in let u = w in let w = u in w",
        "each let v = w, w = v in try v otherwise [a]",
        "each let v = w, w = if [a] = 1 then 5 else v in try v otherwise [b]",
        "(r) => let r = [a = 7] in r[a]",
        "(r) => let v = r[a], r = [a = 7] in v",
        "each let _ = [a = 7] in [a]",
    ] {
        same(
            &format!("let T = {table}, Out = Table.AddColumn(T, \"x\", {each}) in Out"),
            &culture("en-US"),
        );
    }
    for each in [
        "(x) => let x = 5 in x",
        "(x) => let y = x in let x = 5 in y",
        "each let _ = 5 in _",
    ] {
        same(
            &format!("let T = {table}, Out = Table.TransformColumns(T, {{{{\"a\", {each}}}}}) in Out"),
            &culture("en-US"),
        );
    }
}

/// Every aggregation the workers run, over groups of values of one kind, of several, of none.
#[test]
fn aggregations_of_every_kind_of_values_are_the_same() {
    let rows: Vec<String> = (0..VALUES.len() * 6)
        .map(|i| format!("{{{}, {}, {i}}}", i / 4, VALUES[(i * i + i / 5) % VALUES.len()]))
        .chain((0..60).map(|i| {
            format!(
                "{{{}, {}, {i}}}",
                100 + i % 3,
                ["0.1", "null", "-7", "1e16", "0.1"][i % 5]
            )
        }))
        .chain((0..12).map(|i| format!("{{200, #duration({}, 0, 0, 0), {i}}}", i % 4)))
        .chain((0..12).map(|i| format!("{{{}, {}, {i}}}", 300 + i / 3, ["0.1", "0.2", "0.3"][i % 3])))
        // equal values that are not the same: which one is the smallest, the largest
        .chain((0..24).map(|i| {
            let ties = ["1", "Currency.From(1)", "0", "-0.0", "Currency.From(0)"];
            format!("{{{}, {}, {i}}}", 400 + i / 4, ties[(i * i + i / 4) % ties.len()])
        }))
        .collect();
    let of = |x: &str| {
        let functions = [
            "Table.RowCount",
            "each Table.RowCount(_)",
            "each List.Count([v])",
            "each List.NonNullCount([v])",
            "each List.Count(List.Distinct([v]))",
            "each List.Sum([v])",
            "each List.Average([v])",
            "each List.Min([v])",
            "each List.Max([v])",
            "each List.Median([v])",
        ];
        functions
            .iter()
            .enumerate()
            .map(|(i, f)| format!("{{\"x{i}\", {}}}", f.replace("[v]", x)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    for x in ["[v]", "[i]", "[nope]", "[nope]?"] {
        let query = format!(
            "let T = #table({{\"g\", \"v\", \"i\"}}, {{{}}}) in Table.Group(T, {{\"g\"}}, {{{}}})",
            rows.join(", "),
            of(x)
        );
        same(&query, &culture("en-US"));
    }
    // a group's table that holds the tables of a join
    let nested = "let T = #table({\"k\", \"i\"}, List.Transform({1..40}, each {Number.Mod(_, 7), _})), \
         N = Table.NestedJoin(T, \"k\", Table.FirstN(T, 9), \"k\", \"n\") in \
         Table.Group(N, {\"k\"}, {{\"a\", each Table.RowCount(Table.SelectRows(_, each Table.RowCount([n]) > 1))}, \
         {\"b\", each List.Sum([i]) - List.Min([i])}, {\"c\", each List.First([n]) = null}})";
    let got = same(nested, &culture("en-US"));
    assert!(got.value.starts_with("table"), "{}", got.value);
}

#[test]
fn keys_of_every_kind_sort_group_and_join_the_same() {
    // the values the workers compare (the others have no cell of their own), each several times
    let odd = [
        "{1}",
        "#datetimezone(2026, 1, 5, 0, 0, 0, 1, 0)",
        "123456789012345678",
    ];
    let plain: Vec<&&str> = VALUES.iter().filter(|v| !odd.contains(v)).collect();
    let rows: Vec<String> = (0..plain.len() * 3)
        .map(|i| format!("{{{}, {i}}}", plain[i * 7 % plain.len()]))
        .collect();
    let table = format!("let T = #table({{\"k\", \"i\"}}, {{{}}})", rows.join(", "));
    for step in [
        "Table.Sort(T, {{\"k\", Order.Ascending}})",
        "Table.Sort(T, {{\"k\", Order.Descending}, {\"i\", Order.Descending}})",
        "Table.FirstN(Table.Sort(T, \"k\"), 12)",
        "Table.Distinct(T, {\"k\"})",
        "Table.Group(T, {\"k\"}, {{\"n\", each List.Sum([i])}})",
        "Table.NestedJoin(T, {\"k\"}, Table.Skip(T, 9), {\"k\"}, \"r\", JoinKind.LeftOuter)",
        "Table.ExpandTableColumn(Table.NestedJoin(T, {\"k\"}, Table.FirstN(T, 30), {\"k\"}, \"r\", JoinKind.Inner), \"r\", {\"i\"}, {\"j\"})",
        "Table.NestedJoin(Table.Skip(T, 40), {\"k\"}, T, {\"k\"}, \"r\", JoinKind.RightOuter)",
        "Table.NestedJoin(Table.FirstN(T, 9), {\"k\"}, T, {\"k\"}, \"r\", JoinKind.FullOuter)",
        "Table.Join(Table.FirstN(T, 9), \"k\", Table.PrefixColumns(T, \"r\"), \"r.k\", JoinKind.FullOuter)",
        "Table.Join(T, {\"k\"}, Table.PrefixColumns(Table.Skip(T, 40), \"r\"), {\"r.k\"}, JoinKind.RightAnti)",
        "Table.Combine({T, Table.Skip(T, 60), Table.RenameColumns(Table.FirstN(T, 9), {{\"k\", \"l\"}})})",
        "Table.UnpivotOtherColumns(Table.DuplicateColumn(T, \"k\", \"l\"), {\"i\"}, \"a\", \"v\")",
        "Table.Pivot(Table.AddColumn(Table.AddColumn(T, \"a\", each if [i] < 9 then \"x\" else \"y\"), \"b\", each [i]), {\"x\", \"y\"}, \"a\", \"b\")",
        "Table.Pivot(Table.AddColumn(Table.SelectColumns(T, {\"k\"}), \"a\", each \"x\"), {\"x\", \"y\"}, \"a\", \"k\", List.Max)",
    ] {
        same(&format!("{table}, Out = {step} in Out"), &culture("en-US"));
    }
}

/// `Web.Contents(url)`: answers `ok` and logs the URL.
struct Logged(Arc<Mutex<Vec<String>>>);

impl Connector for Logged {
    fn name(&self) -> &'static str {
        "web"
    }
    fn handles(&self, function: &str) -> bool {
        function == "Web.Contents"
    }
    fn open(&self, _: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Err(ConnectError::new(ConnectErrorKind::Unsupported, "binary only"))
    }
    fn returns_binary(&self, _: &str) -> bool {
        true
    }
    fn contents(&self, _: &str, args: &[Arg], _: usize) -> Result<Vec<u8>, ConnectError> {
        if let Some(Arg::Text(u)) = args.first() {
            self.0.lock().unwrap().push(u.clone());
        }
        Ok(b"ok".to_vec())
    }
}

#[test]
fn a_function_that_calls_out_is_called_once_a_row_in_the_evaluators_order() {
    let get = |of: &str, x: &str| {
        format!("each Text.FromBinary(Web.Contents(\"https://w.example/{of}/\" & Text.From({x})))")
    };
    let steps = [
        format!("Out = Table.AddColumn(T, \"x\", {})", get("a", "[i]")),
        format!("Out = Table.SelectRows(T, {} = \"ok\")", get("a", "[i]")),
        format!(
            "Two = Table.DuplicateColumn(T, \"i\", \"j\"), Out = Table.TransformColumns(Two, {{{{\"i\", {}}}, {{\"j\", {}}}}})",
            get("a", "_"),
            get("b", "_")
        ),
    ];
    for step in steps {
        let calls = |by_rows: bool| {
            let log = Arc::new(Mutex::new(Vec::new()));
            let mut opts = culture("en-US");
            opts.connectors = Connectors::new();
            opts.connectors.push(Arc::new(Logged(Arc::clone(&log))));
            let got = run(&numbered(20, &step), &opts, by_rows);
            assert!(got.value.starts_with("table"), "{}", got.value);
            log.lock().unwrap().clone()
        };
        let rows = calls(true);
        assert!(rows.len() >= 20);
        assert_eq!(calls(false), rows, "{step}");
    }
}

#[test]
fn a_name_only_some_rows_read_is_evaluated_when_one_does() {
    // never read: its error stays unseen
    let never = "Boom = error \"seen\", Out = Table.SelectRows(T, each if [i] < 1000 then true else Boom)";
    let got = same(&numbered(100, never), &culture("en-US"));
    assert!(got.value.starts_with("table"), "{}", got.value);
    // read from row 50 on: those cells hold the error, the others their value
    let some = "Boom = error \"seen\", Out = Table.AddColumn(T, \"x\", each if [i] < 50 then [i] else Boom)";
    let got = same(&numbered(100, some), &culture("en-US"));
    assert_eq!(got.value.matches("seen").count(), 50);
    // evaluated by the first row that reads it, it serves the others
    let late =
        "Late = List.Sum(T[i]), Out = Table.AddColumn(T, \"x\", each if [i] < 50 then 0 else [i] / Late)";
    same(&numbered(100, late), &culture("en-US"));
}

#[test]
fn budgets_and_cancellation_stop_the_columns_as_they_stop_the_rows() {
    let query = numbered(
        500,
        "A = Table.AddColumn(T, \"x\", each [i] * 2), Out = Table.SelectRows(A, each [x] > 10)",
    );
    let whole = same(&query, &culture("en-US")).steps;
    for part in [whole - 1, whole / 2, whole / 3] {
        let mut opts = culture("en-US");
        opts.limits.max_steps = part;
        let got = same_but_steps(&query, &opts);
        assert!(got.starts_with("stopped"), "{part} of {whole}: {got:.200}");
    }
    let mut opts = culture("en-US");
    opts.limits.max_steps = whole;
    assert!(same(&query, &opts).value.starts_with("table"));
    // the rows and the bytes of a text
    let mut opts = culture("en-US");
    opts.limits.max_rows = 300;
    assert!(same_but_steps(&query, &opts).starts_with("stopped"));
    let mut opts = culture("en-US");
    opts.limits.max_cell_bytes = 10;
    let long = "Table.AddColumn(Table.PromoteHeaders(Csv.Document(\"a#(lf)b#(lf)c\")), \"x\", each Text.PadStart([a], 11))";
    same_but_steps(long, &opts);
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut opts = culture("en-US");
    opts.cancel = Some(Cancel::new(vec![flag]));
    assert!(run(&query, &opts, false).value.contains(CANCELLED));
}

/// [`same`] for a query a budget stops: where in the step it stopped may differ.
#[track_caller]
fn same_but_steps(query: &str, opts: &SourceOptions) -> String {
    let (columns, rows) = (run(query, opts, false), run(query, opts, true));
    assert_eq!(columns.value, rows.value, "{query}");
    columns.value
}

#[test]
fn a_file_loads_the_same_whatever_its_encoding_and_quotes() {
    let dir = TempDir::new("columns");
    for seed in 1..=60u64 {
        let mut r = Rng(seed.wrapping_mul(0xD134_2543_DE82_EF95));
        let rows = r.below(80);
        let text = csv(&mut r, 4, rows);
        let (bytes, encoding) = match r.below(3) {
            0 => (text.clone().into_bytes(), "65001"),
            1 => ([&[0xEF, 0xBB, 0xBF], text.as_bytes()].concat(), "65001"),
            _ => (text.encode_utf16().flat_map(u16::to_le_bytes).collect(), "1200"),
        };
        std::fs::write(dir.join("t.csv"), bytes).unwrap();
        let file = dir.join("t.csv").to_string_lossy().into_owned();
        let style = r.pick(&["QuoteStyle.Csv", "QuoteStyle.None"]);
        let query = format!(
            "Csv.Document(File.Contents({}), [Delimiter = \",\", Encoding = {encoding}, QuoteStyle = {style}])",
            quoted(&file)
        );
        let mut opts = culture("en-US");
        opts.file_roots = vec![dir.to_path_buf()];
        same(&query, &opts);
    }
}

/// A connector's one table, `R(rows, chunk)`: values of every kind, a chunk of rows at a time.
struct Handing;

impl Connector for Handing {
    fn name(&self) -> &'static str {
        "sql"
    }
    fn handles(&self, function: &str) -> bool {
        function == "Sql.Database"
    }
    fn open(&self, _: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        let number = |i: usize| match args.get(i) {
            Some(Arg::Text(t)) => t.parse().unwrap(),
            _ => 0,
        };
        Ok(Box::new(HandedRows(number(0), number(1))))
    }
}

struct HandedRows(usize, usize);

impl HandedRows {
    fn row(i: usize) -> Vec<RemoteValue> {
        let date = |day| RemoteValue::Date {
            year: 2026,
            month: 1,
            day,
        };
        let mixed = match i % 9 {
            0 => RemoteValue::Null,
            1 => RemoteValue::Logical(true),
            2 => RemoteValue::Int(123_456_789_012_345_678),
            3 => RemoteValue::Decimal("1.10".into()),
            // no such number or day: errors in the cells
            4 => RemoteValue::Decimal("x".into()),
            5 => date(77),
            6 => RemoteValue::Binary(vec![1, 2]),
            7 => RemoteValue::List(vec![RemoteValue::Int(1), RemoteValue::Null]),
            _ => RemoteValue::Record(vec![("a".into(), date(3))]),
        };
        vec![
            RemoteValue::Int(i as i64),
            RemoteValue::Text(format!("t{}", i % 5)),
            mixed,
        ]
    }
}

impl Source for HandedRows {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }
    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(Vec::new())
    }
    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let one = |(name, ty): (&str, RemoteType)| RemoteColumn {
            name: name.into(),
            ty,
            comparable: true,
            padded_text: false,
            binary_collation: None,
        };
        Ok([
            ("i", RemoteType::Int64),
            ("t", RemoteType::Text),
            ("v", RemoteType::Any),
        ]
        .map(one)
        .to_vec())
    }
    fn fetch(&mut self, _: &RemoteQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        Ok(RemoteRows {
            columns: self.columns(&[])?,
            rows: (0..self.0).map(Self::row).collect(),
        })
    }
    fn fetch_chunked(
        &mut self,
        _: &RemoteQuery,
        _: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        let columns = self.columns(&[])?;
        for from in (0..self.0.max(1)).step_by(self.1.max(1)) {
            chunk(RemoteRows {
                columns: columns.clone(),
                rows: (from..self.0.min(from + self.1)).map(Self::row).collect(),
            })?;
        }
        Ok(())
    }
    fn root_is_table(&self) -> bool {
        true
    }
}

/// The rows of a connector and of a Parquet file are the evaluator's, whether they are written into
/// columns or not: a few and many, in chunks of any size.
#[test]
fn rows_of_sources_are_the_evaluators() {
    let mut opts = culture("en-US");
    opts.connectors = Connectors::new();
    opts.connectors.push(Arc::new(Handing));
    for (rows, chunk) in [(0, 7), (5, 2), (19, 100), (20, 6), (90, 13)] {
        let source = format!("Sql.Database(\"{rows}\", \"{chunk}\")");
        let got = same(&format!("Table.Skip({source}, 0)"), &opts);
        assert!(got.value.contains(&format!("{rows} rows")), "{:.300}", got.value);
        let step = "Table.AddColumn(Table.SelectRows(S, each [i] <> 3), \"x\", each [t] & \"!\")";
        same(&format!("let S = {source} in {step}"), &opts);
    }
    let dir = TempDir::new("rows");
    opts.file_roots = vec![dir.to_path_buf()];
    // every type, plain and by a dictionary; `odd`: some columns hold values without a cell, in a part of
    // the file only for one
    let bytes = |n: usize, odd: bool| {
        use bicraft_parquet::write::{Column as C, Encoding, File, Logical, Unit};
        let int = |i: usize| (!i.is_multiple_of(5)).then_some(i as i64);
        let utc = |utc: bool| Logical::Timestamp {
            utc,
            unit: Unit::Millis,
        };
        let far = |i: usize| {
            if odd && i > 40 {
                i as i32 * 60_000
            } else {
                i as i32
            }
        };
        let words: Vec<String> = (0..n).map(|i| format!("w{}", i % 4)).collect();
        let word = |i: usize| (!i.is_multiple_of(6)).then(|| words[i].as_str());
        File::new()
            .group_rows(17)
            .column(C::int64("i", (0..n).map(int).collect()))
            .column(C::text(
                "t",
                (0..n).map(|i| (!i.is_multiple_of(7)).then_some("é")).collect(),
            ))
            .column(C::text("w", (0..n).map(word).collect()).encoding(Encoding::Dictionary))
            .column(C::double(
                "x",
                (0..n).map(|i| (i % 3 > 0).then_some(i as f64 / 7.0)).collect(),
            ))
            .column(C::boolean(
                "b",
                (0..n).map(|i| (i % 4 > 0).then_some(i % 2 == 0)).collect(),
            ))
            .column(C::int64(
                "big",
                (0..n).map(|i| Some(i64::MAX / (i as i64 + 1))).collect(),
            ))
            .column(C::int64("at", (0..n).map(|i| Some(i as i64 * 98_765_432)).collect()).logical(utc(odd)))
            // the last days are past year 9999: errors in their cells
            .column(C::int32("d", (0..n).map(|i| Some(far(i))).collect()).logical(Logical::Date))
            .to_bytes()
    };
    for (n, odd) in [(3, true), (19, false), (20, true), (75, true), (75, false)] {
        let path = dir.join(format!("{n}{odd}.parquet"));
        std::fs::write(&path, bytes(n, odd)).unwrap();
        let file = path.to_string_lossy().replace('"', "\"\"");
        let got = same(&format!("Parquet.Document(File.Contents(\"{file}\"))"), &opts);
        assert!(got.value.starts_with("table"), "{:.300}", got.value);
    }
}

/// `Table.FromRecords` of many records gives the row evaluator's table: records whose names are in
/// another order, more or fewer of them, a missing field with each way to take it, values of every kind.
#[test]
fn many_records_make_the_evaluators_table() {
    let mut r = Rng(0x5a5a_1234_9876_0001);
    let mut stopped = 0;
    for _ in 0..60 {
        let odd = r.below(3) == 0;
        let record = |r: &mut Rng| {
            let mut fields: Vec<String> = ["a", "b", "c"]
                .iter()
                .map(|n| {
                    let v = ["1", "2.5", "\"x\"", "null", "#date(2024, 1, 2)", "{1, 2}", "true"];
                    format!("{n} = {}", v[r.below(v.len())])
                })
                .collect();
            if r.below(4) == 0 {
                fields.reverse();
            }
            if r.below(5) == 0 {
                fields.insert(0, "d = 9".into());
            }
            if odd && r.below(20) == 0 {
                fields.pop();
            }
            format!("[{}]", fields.join(", "))
        };
        let records: Vec<String> = (0..25 + r.below(30)).map(|_| record(&mut r)).collect();
        let columns = [
            "",
            ", null, MissingField.UseNull",
            ", {\"c\", \"a\"}, MissingField.UseNull",
            ", {\"b\", \"z\"}",
        ];
        let query = format!(
            "Table.TransformColumns(Table.FromRecords({{{}}}{}), {{}}, each if _ is list then List.Count(_) else _)",
            records.join(", "),
            columns[r.below(columns.len())]
        );
        let got = same(&query, &SourceOptions::default());
        stopped += usize::from(!got.value.starts_with("table"));
    }
    assert!((5..40).contains(&stopped), "{stopped} queries stopped");
}

/// A short list has the distinct values a long one, whose values are hashed, has.
#[test]
fn a_few_values_are_distinct_as_many_are() {
    let mut values: Vec<String> = NUMBERS.iter().chain(TEXTS).map(|t| quoted(t)).collect();
    let made = "0, -0.0, 1, 1.0, #nan, -#nan, 0.1, 123456789012345678, null, true, #date(2026, 1, 5)";
    values.extend(
        made.split_inclusive(", ")
            .take(8)
            .map(|v| v.trim_end_matches(", ").to_string()),
    );
    values.extend(
        [
            "null",
            "true",
            "#date(2026, 1, 5)",
            "#datetime(2026, 1, 5, 0, 0, 0)",
            "#time(0, 0, 0)",
        ]
        .map(String::from),
    );
    values.extend(["#duration(0, 0, 0, 0)".to_string(), "Decimal.From(1)".to_string()]);
    let query = format!(
        "let V = {{{}}}, More = List.Transform({{1..9}}, each \"filler \" & Text.From(_)), \
         Pair = (a, b) => {{List.Count(List.Distinct({{a, b}})), List.Count(List.Distinct({{a, b}} & More)) - 9}} in \
         List.TransformMany(V, each V, (a, b) => Pair(a, b))",
        values.join(", ")
    );
    let got = run(&query, &culture("en-US"), true).value;
    let pairs: Vec<&str> = got.split("{F ").skip(1).collect();
    assert!(pairs.len() > 3000, "{got:.300}");
    for p in pairs {
        let counts: Vec<&str> = p
            .split(", ")
            .take(2)
            .map(|x| x.trim_start_matches("F "))
            .collect();
        assert_eq!(counts.first(), counts.last(), "{p}");
    }
}
