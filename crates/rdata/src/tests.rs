//! Unit tests over streams written by a small test-only XDR writer (the reader's inverse): every
//! column type, missing values, encodings, references, functions and byte code walked past,
//! alternative representations, compression, and hostile streams.

use super::*;
use std::io::Write;

const NA: i32 = i32::MIN;
const NA_REAL: u64 = 0x7FF0_0000_0000_07A2;
const ASCII: u32 = 1 << 6;
const UTF8: u32 = 1 << 3;
const LATIN1: u32 = 1 << 2;

type Attrs = Vec<(&'static str, R)>;

/// An item to write.
#[derive(Clone)]
enum R {
    Null,
    Lgl(Vec<i32>, Attrs),
    Int(Vec<i32>, Attrs),
    Real(Vec<f64>, Attrs),
    /// Strings with their encoding marks; `None` is NA.
    Str(Vec<Option<(Vec<u8>, u32)>>, Attrs),
    List(Vec<R>, Attrs),
    Raw(Vec<u8>),
    /// A closure over a new environment, its body byte code (every kind of constant).
    Func,
    /// A reference to the environment the last [`R::Func`] wrote.
    EnvRef,
    /// An alternative representation: class, state, attributes.
    Altrep(&'static str, Box<R>, Box<R>),
}

fn s(v: &[&str]) -> R {
    R::Str(
        v.iter().map(|x| Some((x.as_bytes().to_vec(), ASCII))).collect(),
        vec![],
    )
}

struct Writer {
    out: Vec<u8>,
    /// The reference table as R builds it: symbols by name, environments as `"\0env"`.
    refs: Vec<String>,
}

impl Writer {
    fn int(&mut self, v: i32) {
        self.out.extend_from_slice(&v.to_be_bytes());
    }

    fn flags(&mut self, ty: u32, attr: bool, tag: bool, levels: u32) {
        let f = ty | (u32::from(attr) << 9) | (u32::from(tag) << 10) | (levels << 12);
        self.int(f as i32);
    }

    fn charsxp(&mut self, s: Option<&(Vec<u8>, u32)>) {
        match s {
            None => {
                self.flags(9, false, false, 0);
                self.int(-1);
            }
            Some((b, levels)) => {
                self.flags(9, false, false, *levels);
                self.int(b.len() as i32);
                self.out.extend_from_slice(b);
            }
        }
    }

    fn reference(&mut self, index: usize) {
        self.int(((index as i32) << 8) | 255);
    }

    fn sym(&mut self, name: &str) {
        if let Some(i) = self.refs.iter().position(|r| r == name) {
            self.reference(i + 1);
        } else {
            self.flags(1, false, false, 0);
            self.charsxp(Some(&(name.as_bytes().to_vec(), ASCII)));
            self.refs.push(name.to_string());
        }
    }

    fn attrs(&mut self, a: &Attrs) {
        if a.is_empty() {
            return;
        }
        for (k, v) in a {
            self.flags(2, false, true, 0);
            self.sym(k);
            self.item(v);
        }
        self.int(254);
    }

    fn ints(&mut self, ty: u32, v: &[i32], a: &Attrs) {
        self.flags(ty, !a.is_empty(), false, 0);
        self.int(v.len() as i32);
        for &x in v {
            self.int(x);
        }
        self.attrs(a);
    }

    fn item(&mut self, r: &R) {
        match r {
            R::Null => self.int(254),
            R::Lgl(v, a) => self.ints(10, v, a),
            R::Int(v, a) => self.ints(13, v, a),
            R::Real(v, a) => {
                self.flags(14, !a.is_empty(), false, 0);
                self.int(v.len() as i32);
                for x in v {
                    self.out.extend_from_slice(&x.to_bits().to_be_bytes());
                }
                self.attrs(a);
            }
            R::Str(v, a) => {
                self.flags(16, !a.is_empty(), false, 0);
                self.int(v.len() as i32);
                for x in v {
                    self.charsxp(x.as_ref());
                }
                self.attrs(a);
            }
            R::List(v, a) => {
                self.flags(19, !a.is_empty(), false, 0);
                self.int(v.len() as i32);
                for x in v {
                    self.item(x);
                }
                self.attrs(a);
            }
            R::Raw(b) => {
                self.flags(24, false, false, 0);
                self.int(b.len() as i32);
                self.out.extend_from_slice(b);
            }
            R::EnvRef => {
                let i = self.refs.iter().rposition(|r| r == "\0env").unwrap();
                self.reference(i + 1);
            }
            R::Func => self.func(),
            R::Altrep(class, state, attr) => {
                self.flags(238, false, false, 0);
                // class, package, type
                for part in [class, &"base"] {
                    self.flags(2, false, false, 0);
                    self.sym(part);
                }
                self.flags(2, false, false, 0);
                self.item(&R::Int(vec![13], vec![]));
                self.int(254);
                self.item(state);
                self.item(attr);
            }
        }
    }

    /// `function(x) <byte code>` in a new environment holding `y = 1`.
    fn func(&mut self) {
        // closure: tag (its environment), value (formals), tail (body)
        self.flags(3, false, true, 0);
        self.flags(4, false, false, 0);
        self.refs.push("\0env".into());
        self.int(0); // not locked
        self.int(253); // enclosure: the global environment
        self.flags(2, false, true, 0); // frame: y = 1
        self.sym("y");
        self.item(&R::Real(vec![1.0], vec![]));
        self.int(254);
        self.int(254); // hash table
        self.int(254); // attributes
        self.flags(2, false, true, 0); // formals: x with no default
        self.sym("x");
        self.int(251);
        self.int(254);
        // body: byte code
        self.flags(21, false, false, 0);
        self.int(1); // repeated-item count
        self.item(&R::Int(vec![12, 1, 2, 3], vec![]));
        self.int(4); // constants
        // a call `sum(1)`
        self.int(6);
        self.int(254); // tag
        self.int(0); // car: an ordinary item
        self.sym("sum");
        self.int(2); // cdr: a pairlist cell
        self.int(254);
        self.int(0);
        self.item(&R::Real(vec![1.0], vec![]));
        self.int(0);
        self.int(254);
        // nested byte code with no constants
        self.int(21);
        self.item(&R::Int(vec![12], vec![]));
        self.int(0);
        // a repeated call: definition then a back reference in its value
        self.int(244);
        self.int(0);
        self.int(6);
        self.int(254);
        self.int(243);
        self.int(0);
        self.int(0);
        self.int(254);
        // an ordinary constant
        self.int(14);
        self.item(&R::Real(vec![2.5], vec![]));
    }
}

fn header(w: &mut Writer, version: i32) {
    w.out.extend_from_slice(b"X\n");
    w.int(version);
    w.int(0x0004_0200);
    w.int(0x0002_0300);
    if version == 3 {
        w.int(5);
        w.out.extend_from_slice(b"UTF-8");
    }
}

fn workspace_with(version: i32, encoding: Option<&str>, objects: &[(&str, R)]) -> Vec<u8> {
    let mut w = Writer {
        out: format!("RDX{version}\n").into_bytes(),
        refs: vec![],
    };
    match encoding {
        None => header(&mut w, version),
        Some(e) => {
            w.out.extend_from_slice(b"X\n");
            w.int(version);
            w.int(0x0004_0200);
            w.int(0x0003_0500);
            w.int(e.len() as i32);
            w.out.extend_from_slice(e.as_bytes());
        }
    }
    for (name, r) in objects {
        w.flags(2, false, true, 0);
        w.sym(name);
        w.item(r);
    }
    w.int(254);
    w.out
}

fn workspace(version: i32, objects: &[(&str, R)]) -> Vec<u8> {
    workspace_with(version, None, objects)
}

fn rds(r: &R) -> Vec<u8> {
    let mut w = Writer {
        out: vec![],
        refs: vec![],
    };
    header(&mut w, 3);
    w.item(r);
    w.out
}

fn data_frame(cols: Vec<(&str, R)>, rows: i32) -> R {
    let names: Vec<&str> = cols.iter().map(|(n, _)| *n).collect();
    R::List(
        cols.into_iter().map(|(_, c)| c).collect(),
        vec![
            ("names", s(&names)),
            ("class", s(&["data.frame"])),
            ("row.names", R::Int(vec![NA, -rows], vec![])),
        ],
    )
}

fn read_ok(bytes: &[u8]) -> File {
    read(bytes, &Caps::default()).unwrap()
}

fn frame_of(file: &File, i: usize) -> &Frame {
    file.frames[i].frame.as_ref().unwrap()
}

fn data<'a>(f: &'a Frame, name: &str) -> &'a ColumnData {
    &f.columns.iter().find(|c| c.name == name).unwrap().data
}

/// A frame with one column of each type, missing values in each.
fn every_type() -> R {
    data_frame(
        vec![
            ("flag", R::Lgl(vec![1, 0, NA], vec![])),
            ("count", R::Int(vec![7, NA, -3], vec![])),
            (
                "price",
                R::Real(vec![1.5, f64::from_bits(NA_REAL), f64::NAN], vec![]),
            ),
            (
                "label",
                R::Str(
                    vec![
                        Some((b"plain".to_vec(), ASCII)),
                        Some(("\u{e9}t\u{e9}".as_bytes().to_vec(), UTF8)),
                        None,
                    ],
                    vec![],
                ),
            ),
            (
                "size",
                R::Int(
                    vec![2, NA, 1],
                    vec![("levels", s(&["small", "large"])), ("class", s(&["factor"]))],
                ),
            ),
            (
                "day",
                R::Real(
                    vec![0.0, 19_000.5, f64::from_bits(NA_REAL)],
                    vec![("class", s(&["Date"]))],
                ),
            ),
            ("int_day", R::Int(vec![-1, NA, 1], vec![("class", s(&["Date"]))])),
            (
                "at",
                R::Real(
                    vec![1.5, f64::from_bits(NA_REAL), -60.0],
                    vec![("class", s(&["POSIXct", "POSIXt"])), ("tzone", s(&["UTC"]))],
                ),
            ),
        ],
        3,
    )
}

#[test]
fn every_column_type_reads_with_missing_values() {
    for version in [2, 3] {
        let file = read_ok(&workspace(version, &[("df", every_type())]));
        assert_eq!((file.kind, file.version), (Kind::Workspace, version as u32));
        assert_eq!(file.frames[0].name, "df");
        let f = frame_of(&file, 0);
        assert_eq!(f.rows, 3);
        assert_eq!(f.columns.len(), 8);
        assert_eq!(
            data(f, "flag"),
            &ColumnData::Logical(vec![Some(true), Some(false), None])
        );
        assert_eq!(
            data(f, "count"),
            &ColumnData::Integer(vec![Some(7), None, Some(-3)])
        );
        let ColumnData::Double(p) = data(f, "price") else {
            panic!()
        };
        assert_eq!(p[0], Some(1.5));
        assert_eq!(p[1], None, "R's NA is missing");
        assert!(p[2].is_some_and(f64::is_nan), "another NaN stays a number");
        assert_eq!(
            data(f, "label"),
            &ColumnData::Text(vec![Some("plain".into()), Some("\u{e9}t\u{e9}".into()), None])
        );
        assert_eq!(
            data(f, "size"),
            &ColumnData::Text(vec![Some("large".into()), None, Some("small".into())])
        );
        assert_eq!(
            data(f, "day"),
            &ColumnData::Date(vec![Some(0.0), Some(19_000.5), None])
        );
        assert_eq!(
            data(f, "int_day"),
            &ColumnData::Date(vec![Some(-1.0), None, Some(1.0)])
        );
        assert_eq!(
            data(f, "at"),
            &ColumnData::DateTime(vec![Some(1.5), None, Some(-60.0)])
        );
    }
}

#[test]
fn functions_environments_and_other_objects_are_walked_past() {
    let objects = [
        ("f", R::Func),
        ("first", data_frame(vec![("a", R::Int(vec![1, 2], vec![]))], 2)),
        ("v", R::Real(vec![1.0, 2.0], vec![])),
        // a list holding a reference to the function's environment
        ("l", R::List(vec![R::EnvRef, R::Null], vec![])),
        // `a` and `names` again: written as references to the symbols
        ("second", data_frame(vec![("a", s(&["x"]))], 1)),
    ];
    let file = read_ok(&workspace(3, &objects));
    let names: Vec<&str> = file.frames.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["first", "second"]);
    assert_eq!(file.skipped, ["f", "v", "l"]);
    assert_eq!(
        data(frame_of(&file, 1), "a"),
        &ColumnData::Text(vec![Some("x".into())])
    );
}

#[test]
fn a_single_object_file_reads_its_data_frame() {
    let file = read_ok(&rds(&every_type()));
    assert_eq!(file.kind, Kind::Single);
    assert_eq!(file.frames.len(), 1);
    assert_eq!(frame_of(&file, 0).columns.len(), 8);
    // an object that is not a data frame: nothing
    let file = read_ok(&rds(&R::Real(vec![1.0], vec![])));
    assert!(file.frames.is_empty() && file.skipped.len() == 1);
}

#[test]
fn gzip_reads_and_other_compressions_are_refused_by_name() {
    let plain = workspace(3, &[("df", every_type())]);
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&plain).unwrap();
    let gz = gz.finish().unwrap();
    // (as text: a NaN cell is not equal to itself)
    assert_eq!(format!("{:?}", read_ok(&gz)), format!("{:?}", read_ok(&plain)));
    for (magic, name) in [
        (&b"BZh91AY&SY"[..], "bzip2"),
        (&[0xFD, b'7', b'z', b'X', b'Z', 0, 0, 4][..], "xz"),
        (&[0x28, 0xB5, 0x2F, 0xFD, 0, 0][..], "zstd"),
    ] {
        let e = read(magic, &Caps::default()).unwrap_err();
        assert!(matches!(&e, Error::Unsupported(m) if m.contains(name)), "{e}");
    }
    // a decompression past the cap
    let caps = Caps {
        max_bytes: plain.len() - 1,
        ..Caps::default()
    };
    assert!(matches!(read(&gz, &caps), Err(Error::Limit(_))));
}

#[test]
fn ascii_and_native_formats_are_refused_by_name() {
    for magic in [&b"RDA3\nA\n"[..], b"RDB2\nB\n", b"A\n3\n", b"B\n"] {
        let e = read(magic, &Caps::default()).unwrap_err();
        assert!(
            matches!(&e, Error::Unsupported(m) if m.contains("ASCII") || m.contains("native")),
            "{e}"
        );
    }
}

#[test]
fn compact_and_wrapped_vectors_expand() {
    let seq = |class: &'static str, n: f64, start: f64, step: f64| {
        R::Altrep(
            class,
            Box::new(R::Real(vec![n, start, step], vec![])),
            Box::new(R::Null),
        )
    };
    let deferred = R::Altrep(
        "deferred_string",
        Box::new(R::List(vec![], vec![])),
        Box::new(R::Null),
    );
    let df = data_frame(
        vec![
            ("id", seq("compact_intseq", 3.0, 5.0, -2.0)),
            ("x", seq("compact_realseq", 3.0, 0.5, 0.25)),
            (
                "w",
                R::Altrep(
                    "wrap_real",
                    Box::new(R::List(
                        vec![R::Real(vec![1.0, 2.0, 3.0], vec![]), R::Int(vec![0, 0], vec![])],
                        vec![],
                    )),
                    Box::new(R::Null),
                ),
            ),
            ("d", deferred),
        ],
        3,
    );
    let f = read_ok(&workspace(3, &[("df", df)]));
    let f = frame_of(&f, 0);
    assert_eq!(
        data(f, "id"),
        &ColumnData::Integer(vec![Some(5), Some(3), Some(1)])
    );
    assert_eq!(
        data(f, "x"),
        &ColumnData::Double(vec![Some(0.5), Some(0.75), Some(1.0)])
    );
    assert_eq!(
        data(f, "w"),
        &ColumnData::Double(vec![Some(1.0), Some(2.0), Some(3.0)])
    );
    // a deferred string whose state is not read: the column is an error, the frame reads
    assert!(matches!(data(f, "d"), ColumnData::Error(_)));
    // a sequence of 2^31 - 1 integers from a few bytes: the expansion cap
    let huge = data_frame(
        vec![("id", seq("compact_intseq", f64::from(i32::MAX), 1.0, 1.0))],
        1,
    );
    let caps = Caps {
        max_bytes: 1 << 20,
        ..Caps::default()
    };
    assert!(matches!(
        read(&workspace(3, &[("df", huge)]), &caps),
        Err(Error::Limit(_))
    ));
}

#[test]
fn unread_columns_are_errors_and_bad_frames_say_why() {
    let df = data_frame(
        vec![
            ("ok", R::Int(vec![1, 2], vec![])),
            ("bytes", R::Raw(vec![1, 2])),
            ("nested", R::List(vec![R::Null, R::Null], vec![])),
            ("m", R::Int(vec![1, 2], vec![("dim", R::Int(vec![2, 1], vec![]))])),
            (
                "bad",
                R::Int(vec![3, 1], vec![("levels", s(&["a"])), ("class", s(&["factor"]))]),
            ),
        ],
        2,
    );
    let short = data_frame(vec![("a", R::Int(vec![1], vec![]))], 2);
    let file = read_ok(&workspace(3, &[("df", df), ("short", short)]));
    let f = frame_of(&file, 0);
    assert_eq!(data(f, "ok"), &ColumnData::Integer(vec![Some(1), Some(2)]));
    for name in ["bytes", "nested", "m", "bad"] {
        assert!(matches!(data(f, name), ColumnData::Error(_)), "{name}");
    }
    let e = file.frames[1].frame.as_ref().unwrap_err();
    assert!(e.contains("`a` has 1 values for 2 rows"), "{e}");
}

#[test]
fn strings_decode_from_their_marks_and_the_declared_encoding() {
    let col = |bytes: &[u8], mark: u32| R::Str(vec![Some((bytes.to_vec(), mark))], vec![]);
    let df = data_frame(
        vec![
            ("latin", col(b"caf\xe9", LATIN1)),
            ("native", col(b"\x80uro", 0)),
            ("ascii", col(b"abc", 0)),
        ],
        1,
    );
    // CP1252 declared: unmarked strings read through it
    let f = read_ok(&workspace_with(3, Some("CP1252"), &[("df", df.clone())]));
    let f = frame_of(&f, 0);
    assert_eq!(
        data(f, "latin"),
        &ColumnData::Text(vec![Some("caf\u{e9}".into())])
    );
    assert_eq!(
        data(f, "native"),
        &ColumnData::Text(vec![Some("\u{20ac}uro".into())])
    );
    // an encoding this reader does not decode: ASCII text still reads, the rest says why
    let f = read_ok(&workspace_with(3, Some("SHIFT_JIS"), &[("df", df)]));
    let f = frame_of(&f, 0);
    assert_eq!(data(f, "ascii"), &ColumnData::Text(vec![Some("abc".into())]));
    assert!(matches!(data(f, "native"), ColumnData::Error(m) if m.contains("SHIFT_JIS")));
}

#[test]
fn hostile_streams_are_errors() {
    // lists nested far past the depth cap: an error, not a stack overflow
    let mut w = Writer {
        out: b"RDX3\n".to_vec(),
        refs: vec![],
    };
    header(&mut w, 3);
    w.flags(2, false, true, 0);
    w.sym("deep");
    for _ in 0..100_000 {
        w.flags(19, false, false, 0);
        w.int(1);
    }
    w.int(254);
    assert!(matches!(read(&w.out, &Caps::default()), Err(Error::Limit(_))));
    // a length past the end, a reference to nothing, an unknown type, a long vector
    let good = workspace(3, &[("df", every_type())]);
    for cut in [10, 30, good.len() - 1] {
        assert!(
            matches!(read(&good[..cut], &Caps::default()), Err(Error::Malformed(_))),
            "{cut}"
        );
    }
    for (tail, unsupported) in [
        (vec![0x00, 0x00, 0x05, 0xFF], false),
        (vec![0x00, 0x00, 0x00, 0x63], false),
        (vec![0x00, 0x00, 0x00, 0x0E, 0xFF, 0xFF, 0xFF, 0xFF], true),
    ] {
        let mut w = Writer {
            out: b"RDX2\n".to_vec(),
            refs: vec![],
        };
        header(&mut w, 2);
        w.flags(2, false, true, 0);
        w.sym("x");
        w.out.extend_from_slice(&tail);
        match read(&w.out, &Caps::default()) {
            Err(Error::Unsupported(_)) => assert!(unsupported),
            Err(Error::Malformed(_)) => assert!(!unsupported),
            other => panic!("{other:?}"),
        }
    }
    // a compact row count past the cap
    let wide = data_frame(vec![], i32::MAX);
    assert!(matches!(
        read(&workspace(3, &[("df", wide)]), &Caps::default()),
        Err(Error::Limit(_))
    ));
    // the workspace magic and the stream disagree on the version
    let mut v = workspace(3, &[]);
    v[3] = b'2';
    assert!(matches!(read(&v, &Caps::default()), Err(Error::Malformed(_))));
}

fn fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    std::fs::read(path).unwrap()
}

/// The files of `tests/data`, written by the Python package `rdata` (SOURCE.txt), read back as
/// the script's data frames.
#[test]
fn files_of_another_writer_read_as_written() {
    for (name, version) in [("frames.rda", 3), ("frames-v2.rda", 2)] {
        let file = read_ok(&fixture(name));
        assert_eq!((file.kind, file.version), (Kind::Workspace, version), "{name}");
        let names: Vec<&str> = file.frames.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["people", "scores"], "{name}");
        assert_eq!(file.skipped, ["notes"], "{name}");
        let people = frame_of(&file, 0);
        assert_eq!(people.rows, 4);
        assert_eq!(
            data(people, "id"),
            &ColumnData::Integer(vec![Some(1), Some(2), None, Some(4)])
        );
        let ColumnData::Double(score) = data(people, "score") else {
            panic!()
        };
        assert_eq!(
            (score[0], score[2], score[3]),
            (Some(1.5), Some(-2.25), Some(1e10))
        );
        assert!(score[1].is_some_and(f64::is_nan), "a plain NaN is not R's NA");
        assert_eq!(
            data(people, "member"),
            &ColumnData::Logical(vec![Some(true), Some(false), None, Some(true)])
        );
        assert_eq!(
            data(people, "city"),
            &ColumnData::Text(vec![
                Some("Lyon".into()),
                Some("Zürich".into()),
                None,
                Some("Kraków".into())
            ])
        );
        let size = ["small", "large", "large", "small"].map(|s| Some(s.to_string()));
        assert_eq!(data(people, "size"), &ColumnData::Text(size.to_vec()));
        let scores = frame_of(&file, 1);
        assert_eq!(data(scores, "n"), &ColumnData::Integer(vec![Some(10), Some(20)]));
    }
    let single = read_ok(&fixture("people.rds"));
    assert_eq!(single.kind, Kind::Single);
    let gz = read_ok(&fixture("frames.rda"));
    assert_eq!(
        format!("{:?}", frame_of(&single, 0)),
        format!("{:?}", frame_of(&gz, 0))
    );
    for (name, compression) in [("frames-bzip2.rda", "bzip2"), ("frames-xz.rda", "xz")] {
        let e = read(&fixture(name), &Caps::default()).unwrap_err();
        assert!(
            matches!(&e, Error::Unsupported(m) if m.contains(compression)),
            "{e}"
        );
    }
}
