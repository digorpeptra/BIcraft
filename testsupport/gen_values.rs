//! Pseudo-random values for the generated projects of the round-trip tests (`gen_model.rs`,
//! `gen_report.rs`): names, texts, expressions and JSON that are hard to write and read back,
//! the loop that runs a check on many seeds, and the shrinker that cuts a failing project down.
//!
//! Not a crate: a test includes these files with `#[path]` attributes, as `tempdir.rs`:
//!
//! ```ignore
//! #[path = "../../../testsupport/gen_values.rs"]
//! mod gen_values;
//! #[path = "../../../testsupport/gen_model.rs"]
//! mod gen_model;
//! ```
//!
//! The crate needs `serde_json` and `bicraft-env` in its (dev-)dependencies. Everything comes
//! from a seed, so a failure names the seed that replays it: `BICRAFT_GENERATED_SEED=N` runs that
//! case alone, `BICRAFT_GENERATED_CASES=N` sets the number of cases (`cargo xtask heavy`).
#![allow(dead_code)]

use serde_json::{Map, Value, json};

/// xorshift64, as in `smoke.rs`: tiny and the same on every platform.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        let mut r = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        // neighbouring seeds start with alike states
        for _ in 0..4 {
            r.next();
        }
        r
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// `0..n` (0 for `n` = 0).
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            ((self.next() >> 11) % n as u64) as usize
        }
    }

    /// True once in `n` draws.
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

/// Names of objects: every character a name may hold that a format treats specially, the names
/// Windows reserves, and pairs that differ only by letter case or that fall on the same file name.
pub const NAMES: &[&str] = &[
    "Sales",
    "Order Lines",
    "It's",
    "'quoted'",
    "''",
    "a.b",
    "a=b",
    "a = b",
    ":lead",
    "a:b",
    "a/b",
    "a%2Fb",
    "a\\b",
    "../up",
    "..",
    ".",
    ".hidden",
    "\"dq\"",
    "a\"b",
    "[x]",
    "a]b",
    "{x}",
    "#hash",
    "//",
    "///",
    "```",
    "`",
    "-1",
    "12",
    "007",
    "true",
    "null",
    "ref",
    "table",
    "column",
    "Model",
    " lead",
    "trail ",
    "dot.",
    "CON",
    "con",
    "nul.txt",
    "COM1",
    "LPT9.x",
    "aux .x",
    "a*b?c<d>e|f",
    "a,b;c",
    "a&b",
    "a\u{a0}b",
    "a\u{3000}b",
    "\u{a0}",
    "\u{200f}\u{05e9}\u{05dc}\u{05d5}\u{05dd}",
    "\u{0627}\u{0644}\u{0645}\u{0628}\u{064a}\u{0639}\u{0627}\u{062a} 2024",
    "\u{202e}rtl",
    "\u{1f469}\u{200d}\u{1f469}\u{200d}\u{1f467}",
    "\u{1f4c8} Trend",
    "\u{e9}t\u{e9}",
    "e\u{301}te\u{301}",
    "\u{c9}T\u{c9}",
    "stra\u{df}e",
    "STRASSE",
    "\u{130}stanbul",
    "\u{feff}bom",
    "\u{2028}ls",
    "\u{65e5}\u{672c}\u{8a9e}",
    "name",
    "Name",
];

/// Texts a property can hold: empty, blank, looking like another type or like syntax, on several
/// lines, with control characters.
pub const TEXTS: &[&str] = &[
    "",
    " ",
    "  two  spaces  ",
    "\t",
    " lead",
    "trail ",
    "trail\t",
    "a\nb",
    "a\n\nb",
    "a\n",
    "\na",
    "\n",
    "\n\n",
    "a\r\nb",
    "a\rb",
    "a\r",
    "  indented\n    more\nback",
    "\tindented\n\t\tmore",
    "a \nb\t\n c",
    "\"q\"",
    "\"",
    "\"\"",
    "\"open",
    "\"TRUE\";\"TRUE\";\"FALSE\"",
    "#,0.00;(#,0.00)",
    "\\$#,0;(\\$#,0)",
    "'",
    "'single'",
    "''",
    "true",
    "false",
    "True",
    "null",
    "0",
    "-1",
    "12",
    "1.5",
    "1.50",
    "007",
    "1e3",
    "NaN",
    "{}",
    "[]",
    "[1,2]",
    "{\"a\":1}",
    "[\"PBI\"]",
    "```",
    "a\n```\nb",
    "```x```",
    "x ``` y",
    "///",
    "/// a",
    "// c",
    "a: b",
    "a = b",
    "= b",
    ": b",
    "=",
    "key: value\n\tother = 1",
    "table T\n\tcolumn C",
    "<a href=\"x\">&amp;</a>",
    "a\u{b}b",
    "\u{c}",
    "\u{1}\u{2}",
    "a\u{0}b",
    "\u{7f}",
    "\u{85}",
    "a\u{85}b",
    "\u{a0}x\u{a0}",
    "\u{2028}",
    "a\u{2028}b\u{2029}c",
    "\u{3000}x",
    "\u{feff}",
    "\u{feff}x",
    "\u{fffd}\u{ffff}",
    "\u{200f}\u{05d0}\u{05d1}\u{05d2}\u{200e}",
    "\u{0645}\u{0631}\u{062d}\u{0628}\u{0627}",
    "\u{1f600}\u{1f1eb}\u{1f1f7}",
    "e\u{301}",
];

/// Expressions, DAX or M: one line, several, blank lines, indentation that has to stay.
pub const EXPRESSIONS: &[&str] = &[
    "",
    "1",
    "SUM ( 'Sales'[Amount] )",
    "\"text with \"\"quotes\"\"\"",
    "VAR x = 1\nRETURN\n    x + 1",
    "VAR x = 1\n\nRETURN x",
    "\nVAR x = 1\nRETURN x",
    "\n\n    1",
    "    1",
    "1\n",
    "1 \n+ 2  ",
    "1\n\n",
    "\t\t1\n\t2",
    "let\n    Source = #table({\"a\"}, {{1}}),\n    #\"Step 1\" = Source\nin\n    #\"Step 1\"",
    "let\r\n    x = 1\r\nin\r\n    x",
    "// comment\n1 // trailing \n/* a\n```\nb */",
    "```\n1\n```",
    "```",
    "= 1",
    "{ 1, 2 }",
    "{\n  \"a\": 1\n}",
    "[Measure]",
    "\u{1f600} \u{05d0}",
    "1 \u{a0}",
    "\u{a0}1",
    "\u{feff}1",
];

/// A name: usually one of [`NAMES`], else made of a few pieces of them; rarely a very long one.
pub fn name(rng: &mut Rng) -> String {
    match rng.below(12) {
        0..=5 => (*rng.pick(NAMES)).to_string(),
        6..=9 => format!("{} {}", rng.pick(NAMES), rng.below(50)),
        10 => format!("{}{}", rng.pick(NAMES), rng.pick(NAMES)),
        _ if rng.one_in(8) => {
            let unit = *rng.pick(&["long name ", "\u{e9}", "\u{1f4c8}", "x"]);
            unit.repeat(1 + 400 / unit.len())
        }
        _ => format!("Column {}", rng.below(1000)),
    }
}

/// [`fresh_name`], now and then one of `used` with other letter case: two names for every format,
/// one for Power BI, whose collections of tables, columns and measures never hold both.
pub fn exact_name(rng: &mut Rng, used: &mut Vec<String>) -> String {
    if !used.is_empty() && rng.one_in(6) {
        let n = rng.pick(used).clone();
        for other in [n.to_uppercase(), n.to_lowercase()] {
            if !used.contains(&other) {
                used.push(other.clone());
                return other;
            }
        }
    }
    fresh_name(rng, used)
}

/// A name `used` does not hold yet, compared as the engine compares names (without letter case).
pub fn fresh_name(rng: &mut Rng, used: &mut Vec<String>) -> String {
    let mut n = name(rng);
    while used.iter().any(|u| u.to_lowercase() == n.to_lowercase()) {
        n = format!("{n}_{}", rng.below(10_000));
    }
    used.push(n.clone());
    n
}

/// Any text, on one line or several; rarely a very long one.
pub fn text(rng: &mut Rng) -> String {
    match rng.below(16) {
        0..=8 => (*rng.pick(TEXTS)).to_string(),
        9..=11 => format!("{}{}", rng.pick(TEXTS), rng.pick(TEXTS)),
        12 => (*rng.pick(NAMES)).to_string(),
        13 if rng.one_in(6) => {
            let unit = *rng.pick(&["long text ", "line\n", "\u{1f600}", "a\"b "]);
            unit.repeat(1 + 40_000 / unit.len())
        }
        _ => format!("text {}", rng.below(1000)),
    }
}

/// An expression; rarely a very long one.
pub fn expression(rng: &mut Rng) -> String {
    match rng.below(10) {
        0..=6 => (*rng.pick(EXPRESSIONS)).to_string(),
        7 => format!("{}\n{}", rng.pick(EXPRESSIONS), rng.pick(EXPRESSIONS)),
        8 if rng.one_in(8) => "1 +\n    ".repeat(3_000) + "1",
        _ => format!("{} + {}", rng.below(100), rng.below(100)),
    }
}

/// A lineage tag: a GUID, sometimes any text.
pub fn tag(rng: &mut Rng) -> String {
    if rng.one_in(12) {
        return text(rng);
    }
    let (a, b) = (rng.next(), rng.next());
    format!(
        "{:08x}-{:04x}-4{:03x}-9{:03x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xfff,
        (b >> 48) & 0xfff,
        b & 0xffff_ffff_ffff
    )
}

/// A JSON number written the same way by every reader and writer.
pub fn number(rng: &mut Rng) -> Value {
    match rng.below(8) {
        0 => json!(0),
        1 => json!(-1),
        2 => json!(0.5),
        3 => json!(i64::MAX),
        4 => json!(i64::MIN),
        5 => json!(u64::MAX),
        6 => json!(1.0e-7),
        _ => json!(rng.below(1000)),
    }
}

/// Keys of properties BIcraft does not know. `any`: also keys that are no TMDL keyword (TMDL has no
/// line form for them).
pub fn unknown_key(rng: &mut Rng, any: bool) -> String {
    const KEYWORDS: &[&str] = &[
        "futureFlag",
        "newSetting",
        "x9",
        "snake_case",
        "UPPER",
        "\u{e9}tat",
        "policies",
        "status",
        "settings",
    ];
    const ANY: &[&str] = &["with space", "a-b", "a.b", "", "@odata.type", "9:x", "\u{1f600}"];
    if any && rng.one_in(3) {
        (*rng.pick(ANY)).to_string()
    } else {
        (*rng.pick(KEYWORDS)).to_string()
    }
}

/// Any JSON value: scalars, nested objects, arrays of each kind, empty containers.
pub fn json_value(rng: &mut Rng, depth: usize, any_key: bool) -> Value {
    let scalar = depth >= 3;
    match rng.below(if scalar { 5 } else { 11 }) {
        0 => Value::Bool(rng.one_in(2)),
        1 => number(rng),
        2 => Value::Null,
        3 | 4 => Value::String(text(rng)),
        5 => Value::Array(Vec::new()),
        6 => Value::Object(Map::new()),
        7 => {
            let n = 1 + rng.below(3);
            Value::Array((0..n).map(|_| Value::String(text(rng))).collect())
        }
        8 => {
            let n = 1 + rng.below(3);
            (0..n).map(|_| json_value(rng, depth + 1, any_key)).collect()
        }
        9 => {
            // a collection of named objects
            let n = 1 + rng.below(3);
            (0..n)
                .map(|_| {
                    let mut o = json_object(rng, depth + 1, any_key);
                    o.insert("name".into(), Value::String(name(rng)));
                    Value::Object(o)
                })
                .collect()
        }
        _ => Value::Object(json_object(rng, depth + 1, any_key)),
    }
}

/// An object of up to three unknown properties.
pub fn json_object(rng: &mut Rng, depth: usize, any_key: bool) -> Map<String, Value> {
    let mut o = Map::new();
    for _ in 0..rng.below(4) {
        let k = unknown_key(rng, any_key);
        let v = json_value(rng, depth, any_key);
        o.insert(k, v);
    }
    o
}

/// Most kinds of failure [`run`] cuts down and reports.
const MAX_KINDS: usize = 12;

/// Runs `check` on what `make` gives for the seeds `1..=cases` and fails with every kind of
/// difference found: its first seed, the message, and the smallest project that still shows it.
/// Two failures are of one kind when their messages name the same property.
pub fn run<T>(
    cases: u64,
    make: impl Fn(u64) -> T + Sync,
    check: impl Fn(&T) -> Result<(), String> + Sync,
    to_json: impl Fn(&T) -> Value,
    from_json: impl Fn(&Value) -> Option<T>,
) {
    let var = |name: &str| {
        bicraft_env::var(name)
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    let seeds = match var("BICRAFT_GENERATED_SEED") {
        Some(seed) => seed..=seed,
        None => 1..=var("BICRAFT_GENERATED_CASES").unwrap_or(cases),
    };
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(8);
    let failures = |worker: usize| -> Vec<(u64, String)> {
        seeds
            .clone()
            .skip(worker)
            .step_by(workers)
            .filter_map(|seed| check(&make(seed)).err().map(|e| (seed, e)))
            .collect()
    };
    let mut failed: Vec<(u64, String)> = std::thread::scope(|scope| {
        let failures = &failures;
        let handles: Vec<_> = (0..workers).map(|w| scope.spawn(move || failures(w))).collect();
        // a panic in a check is the test's
        handles.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    failed.sort();
    let mut found: Vec<(String, String)> = Vec::new();
    for (seed, message) in &failed {
        let kind = kind_of(message);
        if found.len() >= MAX_KINDS || found.iter().any(|(k, _)| *k == kind) {
            continue;
        }
        let same = |v: &Value| from_json(v).is_some_and(|p| check(&p).is_err_and(|e| kind_of(&e) == kind));
        let small = shrink(to_json(&make(*seed)), same);
        let again = from_json(&small)
            .and_then(|p| check(&p).err())
            .unwrap_or_default();
        found.push((
            kind,
            format!("BICRAFT_GENERATED_SEED={seed}: {message}\n  shrunk: {small}\n  {again}"),
        ));
    }
    if !found.is_empty() {
        let list: Vec<&str> = found.iter().map(|(_, m)| m.as_str()).collect();
        panic!(
            "{} cases failed, {} kinds:\n{}",
            failed.len(),
            list.len(),
            list.join("\n")
        );
    }
}

/// The last property name of the JSON pointer a message starts with (`/tables/0/name: …`), or
/// the message's first words when it starts with none.
fn kind_of(message: &str) -> String {
    let head = message.split(": ").next().unwrap_or_default();
    match head.strip_prefix('/') {
        Some(pointer) => pointer
            .rsplit('/')
            .find(|p| p.parse::<usize>().is_err())
            .unwrap_or_default()
            .to_string(),
        None => message.chars().filter(|c| !c.is_ascii_digit()).take(40).collect(),
    }
}

/// Longest time spent cutting one failure down; what is reached by then is reported.
const SHRINK_TIME: std::time::Duration = std::time::Duration::from_secs(2);

/// The smallest value reached from `v` by dropping keys and items and shortening texts that
/// still `fails`.
pub fn shrink(mut v: Value, fails: impl Fn(&Value) -> bool) -> Value {
    let start = std::time::Instant::now();
    loop {
        let mut progress = false;
        let mut at = 0;
        while let Some(edit) = edits(&v).into_iter().nth(at) {
            if start.elapsed() > SHRINK_TIME {
                return v;
            }
            let mut candidate = v.clone();
            if apply(&mut candidate, &edit.path, edit.set) && fails(&candidate) {
                v = candidate;
                progress = true;
            } else {
                at += 1;
            }
        }
        if !progress {
            return v;
        }
    }
}

enum Step {
    Key(String),
    Item(usize),
}

struct Edit {
    path: Vec<Step>,
    /// The new value; `None` removes the entry.
    set: Option<Value>,
}

fn edits(v: &Value) -> Vec<Edit> {
    fn walk(v: &Value, path: &mut Vec<(String, Option<usize>)>, out: &mut Vec<Edit>) {
        let here = |path: &[(String, Option<usize>)]| -> Vec<Step> {
            path.iter()
                .map(|(k, i)| i.map_or_else(|| Step::Key(k.clone()), Step::Item))
                .collect()
        };
        if !path.is_empty() {
            out.push(Edit {
                path: here(path),
                set: None,
            });
        }
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    path.push((k.clone(), None));
                    walk(x, path, out);
                    path.pop();
                }
            }
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    path.push((String::new(), Some(i)));
                    walk(x, path, out);
                    path.pop();
                }
            }
            Value::String(s) => {
                let chars: Vec<char> = s.chars().collect();
                let mut shorter: Vec<String> = Vec::new();
                if chars.len() > 1 {
                    let half = chars.len() / 2;
                    shorter.push("a".into());
                    shorter.push(chars[..half].iter().collect());
                    shorter.push(chars[half..].iter().collect());
                    if chars.len() < 24 {
                        for i in 0..chars.len() {
                            shorter.push(
                                chars
                                    .iter()
                                    .enumerate()
                                    .filter(|(j, _)| *j != i)
                                    .map(|(_, c)| c)
                                    .collect(),
                            );
                        }
                    }
                }
                for t in shorter {
                    out.push(Edit {
                        path: here(path),
                        set: Some(Value::String(t)),
                    });
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(v, &mut Vec::new(), &mut out);
    out
}

/// Applies an edit; false when the path is gone or nothing would change.
fn apply(v: &mut Value, path: &[Step], set: Option<Value>) -> bool {
    let Some((last, parents)) = path.split_last() else {
        return false;
    };
    let mut at = v;
    for step in parents {
        let next = match step {
            Step::Key(k) => at.get_mut(k.as_str()),
            Step::Item(i) => at.get_mut(*i),
        };
        let Some(next) = next else { return false };
        at = next;
    }
    match (at, last, set) {
        (Value::Object(m), Step::Key(k), None) => m.shift_remove(k).is_some(),
        (Value::Array(a), Step::Item(i), None) if *i < a.len() => {
            a.remove(*i);
            true
        }
        (Value::Object(m), Step::Key(k), Some(x)) if m.get(k) != Some(&x) => {
            m.insert(k.clone(), x);
            true
        }
        (Value::Array(a), Step::Item(i), Some(x)) if a.get(*i).is_some_and(|y| *y != x) => {
            a[*i] = x;
            true
        }
        _ => false,
    }
}

/// The first place two values differ, as a JSON pointer with both sides (to read a failure).
pub fn first_difference(a: &Value, b: &Value) -> Option<String> {
    fn short(v: Option<&Value>) -> String {
        let Some(v) = v else { return "nothing".into() };
        let s = v.to_string();
        match s.char_indices().nth(300) {
            Some((i, _)) => format!("{}… ({} bytes)", &s[..i], s.len()),
            None => s,
        }
    }
    fn walk(a: &Value, b: &Value, at: &str) -> Option<String> {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => x
                .keys()
                .chain(y.keys().filter(|k| !x.contains_key(*k)))
                .find_map(|k| match (x.get(k), y.get(k)) {
                    (Some(p), Some(q)) => walk(p, q, &format!("{at}/{k}")),
                    (p, q) => Some(format!("{at}/{k}: {} became {}", short(p), short(q))),
                }),
            (Value::Array(x), Value::Array(y)) => {
                (0..x.len().max(y.len())).find_map(|i| match (x.get(i), y.get(i)) {
                    (Some(p), Some(q)) => walk(p, q, &format!("{at}/{i}")),
                    (p, q) => Some(format!("{at}/{i}: {} became {}", short(p), short(q))),
                })
            }
            _ if a == b => None,
            _ => Some(format!("{at}: {} became {}", short(Some(a)), short(Some(b)))),
        }
    }
    walk(a, b, "")
}

/// Checks that the test `name`, which calls this with a digest of what it wrote, finds the same
/// digest on one processor: runs it again on its own under `taskset` (Linux; elsewhere it prints that
/// this is skipped). Writers size their thread pools by the processors a process may use.
pub fn same_on_one_processor(name: &str, digest: u64) {
    const ASK: &str = "BICRAFT_GENERATED_DIGEST";
    if bicraft_env::var(ASK).is_ok() {
        println!("{ASK}={digest:016x}");
        return;
    }
    let run = std::process::Command::new("taskset")
        .args(["-c", "0"])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(ASK, "1")
        .output();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    match run {
        Ok(out) if text(&out.stdout).contains("running 1 test") => {
            let out = text(&out.stdout) + &text(&out.stderr);
            assert!(
                out.contains(&format!("{ASK}={digest:016x}")),
                "{digest:016x}, but {out}"
            );
        }
        _ => println!("skipped: one processor needs `taskset`"),
    }
}

/// FNV-1a of every file's path and bytes, to compare what two runs wrote.
pub fn digest<P: AsRef<[u8]>, B: AsRef<[u8]>>(files: &[(P, B)]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (path, bytes) in files {
        for b in path
            .as_ref()
            .iter()
            .chain(&[0xff])
            .chain(bytes.as_ref())
            .chain(&[0xfe])
        {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}
