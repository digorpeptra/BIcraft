//! Columns whose rows wait to be numbered until a question reads them: the body of the `waiting_columns` cargo-fuzz
//! target and of its smoke test (docs/dev/checks.md, "Fuzzing"), and its seeds.
//!
//! Input: chunks of rows, 14 bytes each: what they are and how they are given, how many rows, the first number, and the
//! step, the range and the blanks of those after it. So a few bytes stand for tens of thousands of rows, whose numbers
//! are at any distance from one another, up to the ends of what 64 bits hold.

use bicraft_vertipaq::{CellRef, CellValue, CodedColumn, GrowingColumn, Rows, TextRows};

/// Bytes of a chunk, and most of them read.
const CHUNK: usize = 14;
const CHUNKS: usize = 10;

/// Rows of a chunk: about the number under which a chunk is short, and a few more than a byte of rows.
const ROWS: [usize; 8] = [0, 1, 40, 300, 5_000, 32_767, 32_768, 40_000];

/// How far apart the numbers of a chunk are, at most: about what one, two and four bytes hold.
const RANGES: [u64; 12] = [
    1,
    7,
    0xff,
    0x100,
    0x101,
    0xffff,
    0x1_0000,
    0x1_0001,
    0xffff_ffff,
    0x1_0000_0000,
    1 << 53,
    u64::MAX,
];

fn on_this_thread(n: usize, task: &(dyn Fn(usize) + Sync)) -> bool {
    (0..n).for_each(task);
    true
}

/// The rows a chunk stands for, and each as a value.
fn rows_of(chunk: &[u8]) -> (Rows, Vec<CellValue>) {
    let n = ROWS[usize::from(chunk[1] % 8)] + usize::from(chunk[2] % 4);
    let first = i64::from_le_bytes(chunk[3..11].try_into().unwrap());
    let range = RANGES[usize::from(chunk[12]) % RANGES.len()];
    let step = u64::from(chunk[11]).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (chunk[11] % 64);
    let number = |i: usize| first.wrapping_add(((i as u64).wrapping_mul(step) % range) as i64);
    let every = usize::from(chunk[13] % 16);
    let is_blank = |i: usize| every > 0 && i.is_multiple_of(every);
    let blank: Vec<bool> = match every {
        0 => Vec::new(),
        _ => (0..n).map(is_blank).collect(),
    };
    let ints = || (0..n).map(number).collect::<Vec<i64>>();
    // (parts of one, as amounts and degrees are, or any bits at all)
    let real = |i: usize| match chunk[2] >> 2 & 7 {
        0 => number(i) as f64,
        1 => number(i) as f64 / 100.0,
        2 => number(i) as f64 / 10_000.0,
        3 => number(i) as f64 / 1_000_000.0,
        4 => number(i) as f64 / 3.0,
        _ => f64::from_bits(number(i) as u64),
    };
    let reals = || (0..n).map(real).collect::<Vec<f64>>();
    let text = |i: usize| {
        format!(
            "{}{}",
            ["", "a", "é"][number(i).unsigned_abs() as usize % 3],
            number(i)
        )
    };
    let cells = |of: &dyn Fn(usize) -> CellValue| -> Vec<CellValue> {
        let one = |i| if is_blank(i) { CellValue::Null } else { of(i) };
        (0..n).map(one).collect()
    };
    match chunk[0] % 5 {
        0 => (Rows::Int(ints(), blank), cells(&|i| CellValue::Int(number(i)))),
        1 => (
            Rows::Decimal(ints(), blank),
            cells(&|i| CellValue::Decimal(number(i))),
        ),
        2 => (Rows::Real(reals(), blank), cells(&|i| CellValue::Real(real(i)))),
        3 => (
            Rows::DateTime(reals(), blank),
            cells(&|i| CellValue::DateTime(real(i))),
        ),
        _ => {
            let mut rows = TextRows::with_capacity(n);
            for i in 0..n {
                match is_blank(i) {
                    true => rows.push_blank(),
                    false => assert!(rows.push(&text(i))),
                }
            }
            (Rows::Texts(rows), cells(&|i| CellValue::Text(text(i))))
        }
    }
}

/// A value to compare by its bits: a zero and its opposite, or two that are no number, are two values.
fn bits(v: CellRef<'_>) -> (u8, u64, &str) {
    match v {
        CellRef::Null => (0, 0, ""),
        CellRef::Int(n) => (1, n as u64, ""),
        CellRef::Decimal(n) => (2, n as u64, ""),
        CellRef::Real(x) => (3, x.to_bits(), ""),
        CellRef::DateTime(x) => (4, x.to_bits(), ""),
        CellRef::Bool(b) => (5, u64::from(b), ""),
        CellRef::Text(t) => (6, 0, t),
    }
}

fn same(a: &CodedColumn, b: &CodedColumn, what: &str) {
    assert!(
        a.values().map(bits).eq(b.values().map(bits)),
        "{what}: the values"
    );
    assert!(a.codes() == b.codes(), "{what}: the codes");
}

/// However its rows were given, a column that waits is the one that pushing each row makes.
pub fn exercise(data: &[u8]) {
    let run = &on_this_thread;
    let (mut pushed, mut waiting, mut settled) = (
        CodedColumn::default(),
        GrowingColumn::default(),
        GrowingColumn::default(),
    );
    for chunk in data.as_chunks::<CHUNK>().0.iter().take(CHUNKS) {
        let (rows, cells) = rows_of(chunk);
        for cell in &cells {
            pushed.push(cell.clone()).unwrap();
        }
        match chunk[0] / 5 % 4 {
            0 => waiting
                .append_coded_later(CodedColumn::from_slice(&cells).unwrap(), run)
                .unwrap(),
            1 if !matches!(rows, Rows::Texts(_)) => {
                // each number once, by the first row that has it
                let coded = CodedColumn::from_slice(&cells).unwrap();
                let firsts = coded.distinct().iter().skip(1);
                let entries = match &rows {
                    Rows::Int(..) => Rows::Int(firsts.filter_map(whole).collect(), Vec::new()),
                    Rows::Decimal(..) => Rows::Decimal(firsts.filter_map(whole).collect(), Vec::new()),
                    Rows::Real(..) => Rows::Real(firsts.filter_map(double).collect(), Vec::new()),
                    _ => Rows::DateTime(firsts.filter_map(double).collect(), Vec::new()),
                };
                let codes = (0..coded.len()).map(|i| coded.codes().get(i).unwrap()).collect();
                waiting.append_indexed_later(entries, codes, run).unwrap();
            }
            _ => waiting.append_later(rows.clone(), run).unwrap(),
        }
        settled.append(rows, run).unwrap();
        if chunk[0] >= 250 {
            settled.settle(run).unwrap();
        }
        assert_eq!((waiting.len(), settled.len()), (pushed.len(), pushed.len()));
    }
    // what a first question reads of the rows, before they have codes
    if let Some(read) = waiting.as_read(run) {
        assert_eq!(read.len(), pushed.len());
        let none = f64::from_bits(0x7ff4_0000_0000_0001);
        let (mut wholes, mut reals) = (vec![0; read.len()], vec![0.0; read.len()]);
        match read.is_whole() {
            true => read.wholes(0, 0, &mut wholes),
            false => read.reals(0, none, &mut reals),
        }
        for i in 0..read.len() {
            match (
                read.is_whole(),
                pushed.value(pushed.codes().get(i).unwrap()).unwrap(),
            ) {
                (true, CellRef::Int(n) | CellRef::Decimal(n)) => assert_eq!(wholes[i], n, "row {i}"),
                (false, CellRef::Real(x) | CellRef::DateTime(x)) => {
                    assert_eq!(reals[i].to_bits(), x.to_bits(), "row {i}");
                }
                (_, v) => assert!(matches!(v, CellRef::Null), "row {i}"),
            }
        }
    }
    if let Some(chunks) = waiting.by_chunks(run).unwrap() {
        let mut codes = vec![0; chunks.len()];
        chunks.fill(0, &mut codes);
        assert!(
            (0..pushed.len()).all(|i| pushed.codes().get(i) == Some(codes[i])),
            "by chunks"
        );
    }
    if let Some(apart) = waiting.numbered_apart(run).unwrap() {
        same(&apart, &pushed, "numbered apart");
    }
    same(&settled.finish(run).unwrap(), &pushed, "as they come");
    same(&waiting.clone().finish_loose(run).unwrap(), &pushed, "loose");
    same(&waiting.finish(run).unwrap(), &pushed, "later");
}

fn whole(v: &CellValue) -> Option<i64> {
    match v {
        CellValue::Int(n) | CellValue::Decimal(n) => Some(*n),
        _ => None,
    }
}

fn double(v: &CellValue) -> Option<f64> {
    match v {
        CellValue::Real(x) | CellValue::DateTime(x) => Some(*x),
        _ => None,
    }
}

/// Every kind, given in every way, of numbers near and far.
pub fn seeds() -> Vec<Vec<u8>> {
    let mut seeds = Vec::new();
    for kind in 0..20u8 {
        let mut seed = Vec::new();
        for (i, first) in [0, -5, i64::MAX - 0x8000, i64::MIN, 1 << 31]
            .into_iter()
            .enumerate()
        {
            let i = i as u8;
            seed.extend([kind, 7 - i - kind % 3, i << 2]);
            seed.extend(i64::to_le_bytes(first));
            seed.extend([1 + 13 * kind, (kind + 2 * i) % 12, 5 * i]);
        }
        seeds.push(seed);
    }
    seeds
}
