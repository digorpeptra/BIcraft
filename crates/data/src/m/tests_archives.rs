//! The files of a ZIP archive in Get data (`navigate/archive.rs`): each query is run as it is given.

use std::sync::{Arc, Mutex};

use super::navigate::{self, Listed, NavKind, NavOptions, archive, list};
use super::tests_workbook_files::files;
use crate::connect::{
    Arg, ConnectError, Connector, Connectors, Lazy, LazyContent, NavEntry, RemoteColumn, RemoteQuery,
    RemoteRows, RemoteType, RemoteValue, Source,
};
use crate::tempdir::TempDir;
use crate::{CellValue, Limits, SourceOptions, TableData};

/// A file as the archive holds it.
struct File<'a> {
    name: &'a [u8],
    data: &'a [u8],
    flags: u16,
    /// 0: stored, 8: deflated.
    method: u16,
}

fn file<'a>(name: &'a str, data: &'a [u8]) -> File<'a> {
    File {
        name: name.as_bytes(),
        data,
        flags: 0x800,
        method: 8,
    }
}

/// An archive written as a program that does not know a file's size beforehand writes it: the sizes are
/// after each file and in the directory only, which `extra` bytes and the comment make longer.
fn zip(files: &[File<'_>], comment: &[u8]) -> Vec<u8> {
    written(files, comment, false)
}

/// [`zip`], its sizes and places in the 8-byte fields of Zip64 when `long`, each entry's after another extra.
fn written(files: &[File<'_>], comment: &[u8], long: bool) -> Vec<u8> {
    const LONG: u32 = u32::MAX;
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for f in files {
        let packed = match f.method {
            8 => miniz_oxide::deflate::compress_to_vec(f.data, 6),
            _ => f.data.to_vec(),
        };
        let at = out.len() as u32;
        let (n, crc) = (f.name.len() as u16, crc32fast::hash(f.data));
        let packed_size = packed.len();
        let sizes = [crc, packed_size as u32, f.data.len() as u32].map(u32::to_le_bytes);
        let kind = [20, f.flags | 8, f.method, 0, 0].map(u16::to_le_bytes);
        out.extend(b"PK\x03\x04");
        out.extend(kind.concat());
        out.extend([0; 12]);
        out.extend([n, 4].map(u16::to_le_bytes).concat());
        out.extend(f.name);
        out.extend(b"\xFE\xCA\0\0");
        out.extend(packed);
        out.extend(b"PK\x07\x08");
        out.extend(sizes.concat());
        dir.extend(b"PK\x01\x02\x14\0");
        dir.extend(kind.concat());
        if long {
            // the packed size of the second file fits: only what does not is in the extra field
            let fits = dir.windows(4).filter(|w| w == b"PK\x01\x02").count() == 2;
            let shown = if fits { packed_size as u32 } else { LONG };
            dir.extend([crc, shown, LONG].map(u32::to_le_bytes).concat());
            let mut wide = vec![f.data.len() as u64];
            wide.extend((!fits).then_some(packed_size as u64));
            wide.push(u64::from(at));
            let extra = wide.len() as u16 * 8;
            dir.extend([n, 10 + extra, 3, 0, 0, 0, 0].map(u16::to_le_bytes).concat());
            dir.extend(LONG.to_le_bytes());
            dir.extend(f.name);
            dir.extend(b"\xFE\xCA\x02\0\0\0\x01\0");
            dir.extend(extra.to_le_bytes());
            dir.extend(wide.into_iter().flat_map(u64::to_le_bytes));
            dir.extend(b"abc");
            continue;
        }
        dir.extend(sizes.concat());
        dir.extend([n, 6, 3, 0, 0, 0, 0].map(u16::to_le_bytes).concat());
        dir.extend(at.to_le_bytes());
        dir.extend(f.name);
        dir.extend(b"\xFE\xCA\x02\0\0\0abc");
    }
    let (mut at, mut count) = (out.len() as u32, files.len() as u16);
    let size = dir.len() as u32;
    out.extend(dir);
    if long {
        let record = out.len() as u64;
        out.extend(b"PK\x06\x06");
        out.extend(44u64.to_le_bytes());
        out.extend([45u16, 45].map(u16::to_le_bytes).concat());
        out.extend([0; 8]);
        let places = [u64::from(count), u64::from(count), u64::from(size), u64::from(at)];
        out.extend(places.map(u64::to_le_bytes).concat());
        out.extend(b"PK\x06\x07\0\0\0\0");
        out.extend(record.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        (at, count) = (LONG, u16::MAX);
    }
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend([count, count].map(u16::to_le_bytes).concat());
    out.extend([size, at].map(u32::to_le_bytes).concat());
    out.extend((comment.len() as u16).to_le_bytes());
    out.extend(comment);
    out
}

struct Read {
    dir: TempDir,
    opts: SourceOptions,
}

impl Read {
    fn new() -> Self {
        let dir = TempDir::new("mq-archive");
        let opts = SourceOptions {
            file_roots: vec![dir.to_path_buf()],
            culture: Some("en-US".into()),
            ..SourceOptions::default()
        };
        Self { dir, opts }
    }

    fn put(&self, name: &str, bytes: &[u8]) -> String {
        let p = self.dir.join(name);
        std::fs::write(&p, bytes).unwrap();
        p.to_str().unwrap().to_string()
    }

    fn try_list(&self, name: &str, bytes: &[u8]) -> Result<Listed, crate::Error> {
        let p = self.put(name, bytes);
        list(
            NavKind::from_extension(&p).unwrap(),
            &p,
            &self.opts,
            &NavOptions::default(),
        )
    }

    fn list(&self, bytes: &[u8]) -> Listed {
        self.try_list("a.zip", bytes).unwrap()
    }

    fn load(&self, m: &str) -> TableData {
        super::load_m_with(m, &self.opts).unwrap_or_else(|e| panic!("{e}\n{m}"))
    }
}

fn names(l: &Listed) -> Vec<&str> {
    l.items.iter().map(|i| i.name.as_str()).collect()
}

const SALES: &[u8] = b"day,qty\n2024-01-05,3\n2024-01-06,4\n";

#[test]
fn each_file_of_an_archive_loads_as_the_file_itself() {
    let r = Read::new();
    let mut rng = 7u64;
    let book = super::tests_navigate::workbook(&[
        ("One", "<row r=\"1\"><c r=\"A1\"><v>1</v></c></row>".into()),
        (
            "Two",
            "<row r=\"1\"><c r=\"A1\"><v>2</v></c><c r=\"B1\"><v>3</v></c></row>".into(),
        ),
    ]);
    let other = files::xlsb(&files::random(
        || {
            rng = rng
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            rng >> 33
        },
        true,
    ));
    let files: [(&str, &[u8]); 8] = [
        ("marks.csv", b"id,n\n1,2\n2,NA\n3,4\n4,5\n5,6\n"),
        ("sales.csv", SALES),
        ("tabs.tsv", b"a\tb\n1\tx\n"),
        (
            "wide.txt",
            b"id   city      n\n1    Paris     12\n2    Lyon      7\n3    Nice      9\n",
        ),
        ("list.json", b"[{\"a\":1,\"b\":\"x\"},{\"a\":2,\"b\":\"y\"}]"),
        ("rows.xml", b"<r><i><a>1</a></i><i><a>2</a></i></r>"),
        ("book.xlsx", &book),
        ("other.xlsb", &other),
    ];
    for method in [0, 8] {
        for (name, data) in files {
            let alone = r.try_list(name, data).unwrap();
            let l = r.list(&zip(
                &[File {
                    method,
                    ..file(name, data)
                }],
                b"",
            ));
            assert_eq!(l.items.len(), alone.items.len(), "{name}");
            assert_eq!(l.doubts, alone.doubts, "{name}");
            assert_eq!(
                (l.blanked.len(), name == "marks.csv"),
                (alone.blanked.len(), !l.blanked.is_empty())
            );
            for ((_, z), (_, a)) in l.blanked.iter().zip(&alone.blanked) {
                assert_eq!(r.load(&z.m), r.load(&a.m), "{name}\n{}", z.m);
            }
            for (z, a) in l.items.iter().zip(&alone.items) {
                assert_eq!(
                    (&z.kind, z.hidden, &z.error),
                    (&a.kind, a.hidden, &a.error),
                    "{name}"
                );
                if a.error.is_none() {
                    assert_eq!(z.name, a.name);
                    assert_eq!(r.load(&z.m), r.load(&a.m), "{name}\n{}", z.m);
                }
            }
        }
    }
}

#[test]
fn an_archive_lists_its_files_by_name_and_appends_those_alike() {
    let r = Read::new();
    let more = b"day,qty\n2024-02-01,9\n";
    let bytes = zip(
        &[
            file("2024/", b""),
            file("2024/jan.csv", SALES),
            file("__MACOSX/2024/._jan.csv", b"\0\x05"),
            file("2024/feb.CSV", more),
            file("old/notes.json", b"[{\"a\":1}]"),
            file("new/notes.json", b"[{\"a\":2}]"),
            file("photo.jpg", b"x"),
        ],
        b"made for a test PK\x05",
    );
    let l = r.list(&bytes);
    assert_eq!(
        names(&l),
        [
            "jan",
            "feb",
            "old/notes.json",
            "new/notes.json",
            "photo",
            "a (combined)"
        ]
    );
    assert_eq!(r.load(&l.items[5].m).row_count(), 3);
    assert_eq!(
        r.load(&l.items[3].m).columns()[0].values.first(),
        Some(&crate::CellValue::Int(2))
    );
    assert!(l.items[4].error.as_ref().unwrap().contains("extension"));
    // headers that differ: nothing to append
    let l = r.list(&zip(&[file("a.csv", SALES), file("b.csv", b"x,y\n1,2\n")], b""));
    assert_eq!(names(&l), ["a", "b"]);
}

#[test]
fn an_archive_written_again_is_read_where_its_files_are_now() {
    let r = Read::new();
    let l = r.list(&zip(&[file("sales.csv", SALES)], b""));
    let more = [SALES, b"2024-01-07,5\n"].concat();
    r.put(
        "a.zip",
        &zip(&[file("readme.txt", b"new"), file("sales.csv", &more)], b"later"),
    );
    assert_eq!(r.load(&l.items[0].m).row_count(), 3);
}

#[test]
fn names_are_read_in_the_encoding_the_archive_says() {
    let r = Read::new();
    let old = File {
        name: b"\x82t\x82.csv",
        flags: 0,
        ..file("", SALES)
    };
    let l = r.list(&zip(&[old, file("ventes « d'été ».csv", b"a,b\n1,2\n")], b""));
    assert_eq!(names(&l), ["été", "ventes « d'été »"]);
    for (i, rows) in l.items.iter().zip([2, 1]) {
        assert_eq!(r.load(&i.m).row_count(), rows);
    }
}

#[test]
fn a_file_that_cannot_be_taken_out_says_why() {
    let r = Read::new();
    let mut bytes = zip(
        &[
            file("ok.csv", SALES),
            File {
                flags: 1,
                ..file("locked.csv", SALES)
            },
            File {
                method: 14,
                ..file("lzma.csv", SALES)
            },
            file("in.zip", b"PK"),
            file("base.sqlite", b"x"),
            File {
                method: 0,
                ..file("bad.csv", b"day,qty\n2024-03-01,7\n")
            },
            file("none.csv", b""),
        ],
        b"",
    );
    let at = bytes.windows(10).position(|w| w == b"2024-03-01").unwrap();
    bytes[at] = b'9';
    let l = r.list(&bytes);
    let why: Vec<&str> = l.items.iter().map(|i| i.error.as_deref().unwrap_or("")).collect();
    let said = [
        "",
        "password",
        "method 14",
        "archive in an archive",
        "database",
        "damaged",
    ];
    for (why, said) in why.iter().zip(said) {
        assert!(
            why.contains(said) && why.is_empty() == said.is_empty(),
            "{why:?}: {said}"
        );
    }
    assert_eq!(l.items.len(), 7);
}

#[test]
fn an_archive_made_to_swell_or_damaged_is_refused() {
    let mut r = Read::new();
    let zeros = vec![b'0'; 3 << 20];
    r.opts.limits = Limits {
        max_bytes: 1 << 20,
        ..Limits::default()
    };
    // each file alone, then their sum
    let l = r.list(&zip(&[file("big.csv", &zeros)], b""));
    assert!(super::load_m_with(&l.items[0].m, &r.opts).is_err());
    let l = r.list(&zip(&[file("a.csv", &zeros), file("b.csv", &zeros)], b""));
    assert!(
        l.items[1].error.as_ref().unwrap().contains("once unpacked"),
        "{:?}",
        l.items[1].error
    );

    let good = zip(&[file("a.csv", SALES), file("b.csv", SALES)], b"");
    let end = good.len() - 22;
    let dir = good.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    let with = |at: usize, new: &[u8]| {
        let mut b = good.clone();
        b[at..at + new.len()].copy_from_slice(new);
        b
    };
    let second = good.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
    for (bytes, said) in [
        // both files at the same place
        (with(second + 42, &[0; 4]), "same bytes"),
        // a directory that is its own next file, or ends too soon
        (with(end + 10, &[9, 0]), "damaged"),
        (with(end + 16, &[1, 0, 0, 0]), "damaged"),
        (with(dir + 20, &[0xFF; 4]), "damaged"),
        (with(end + 10, &[0xFF; 2]), "Zip64"),
        (with(end + 16, &[0xFF; 4]), "Zip64"),
        (with(end + 10, &[0; 2]), "no file"),
        (good[..end].to_vec(), "missing"),
        (b"not an archive".to_vec(), "missing"),
        (Vec::new(), "missing"),
    ] {
        let e = r.try_list("a.zip", &bytes).unwrap_err().to_string();
        assert!(e.contains(said), "{e}: {said}");
    }
    archive::exercise(&good, 10);
}

/// The load of `m` by the fast path of a text file, or `None` when it is not taken.
fn fast(m: &str, opts: &SourceOptions) -> Option<TableData> {
    let main = super::parser::parse(m, &opts.limits).unwrap();
    let mut interp = super::eval::Interp::new(opts, Vec::new());
    let mut chunks = Vec::new();
    let mut sink = |c: crate::Chunk, _: &[usize]| {
        chunks.push(c.into_table()?);
        Ok(())
    };
    let one = super::fastcsv::try_load_into(&main, &mut interp, opts, Some(&mut sink), false);
    let read = match one {
        Some(read) => read,
        None => super::fastcombine::try_load_into((m, &main), &mut interp, opts, Some(&mut sink), false)?,
    };
    read.unwrap();
    let mut all = chunks.remove(0).columns().to_vec();
    for t in chunks {
        for (c, more) in all.iter_mut().zip(t.columns()) {
            c.values.extend(more.values.iter().cloned());
        }
    }
    Some(TableData::new(all).unwrap())
}

/// `rows` lines unlike one another.
fn long_text(rows: u32) -> Vec<u8> {
    let line = |i: u32| {
        let n = i.wrapping_mul(2_654_435_761);
        format!("{i},\"name, {n}\",{}.{}\n", n % 977, n % 10)
    };
    ("id,name,price\n".to_string() + &(0..rows).map(line).collect::<String>()).into_bytes()
}

/// Text files of an archive, one or appended, are read by blocks as a file outside one is, whatever the
/// size of the archive and of the files: past what is held whole too.
#[test]
fn text_files_larger_than_what_is_held_whole_load_by_blocks() {
    let mut r = Read::new();
    let (one, two) = (long_text(9_000), long_text(700));
    for (method, long) in [(8, false), (0, false), (8, true)] {
        r.opts.limits = Limits::default();
        let stored = |name, data| File {
            method,
            ..file(name, data)
        };
        let bytes = written(&[stored("one.csv", &one), stored("two.csv", &two)], b"", long);
        let whole = r.list(&bytes);
        assert_eq!(names(&whole), ["one", "two", "a (combined)"]);
        let answers: Vec<TableData> = whole.items.iter().map(|i| r.load(&i.m)).collect();
        for (i, answer) in whole.items.iter().zip(&answers) {
            let slow = super::evaluate_with(&i.m, &r.opts, false).unwrap();
            assert_eq!(*answer, slow, "{}", i.m);
            assert_eq!(fast(&i.m, &r.opts).as_ref(), Some(answer), "{}", i.m);
        }
        // as the Navigator looks at one: by its place
        let at = bytes.windows(4).position(|w| w == b"PK\x07\x08").unwrap() - 41;
        let part = format!(
            "Binary.Range(File.Contents(\"{}\"), 41, {at})",
            r.dir.join("a.zip").display()
        );
        let part = match method {
            0 => part,
            _ => format!("Binary.Decompress({part}, Compression.Deflate)"),
        };
        let direct = fast(&format!("Table.PromoteHeaders(Csv.Document({part}))"), &r.opts);
        assert_eq!(direct.map(|t| t.row_count()), Some(9_000));
        r.opts.limits.max_bytes = 40_000;
        assert!(bytes.len() > r.opts.limits.max_bytes && one.len() > 4 * r.opts.limits.max_bytes);
        let l = r.list(&bytes);
        assert_eq!(names(&l), names(&whole));
        for ((a, b), answer) in l.items.iter().zip(&whole.items).zip(&answers) {
            assert_eq!((&a.m, &a.error), (&b.m, &None));
            assert_eq!(fast(&a.m, &r.opts).as_ref(), Some(answer));
        }
    }
}

#[test]
fn a_zip64_archive_is_read_as_the_others_are() {
    let r = Read::new();
    let files = [
        file("a.csv", SALES),
        file("b.json", b"[{\"a\":1}]"),
        file("c.csv", b"day,qty\n2024-02-01,9\n"),
    ];
    let (short, long) = (zip(&files, b""), written(&files, b"later", true));
    assert_ne!(short, long);
    let l = r.list(&short);
    let short: Vec<TableData> = l.items.iter().map(|i| r.load(&i.m)).collect();
    let z = r.list(&long);
    assert_eq!(names(&z), ["a", "b", "c", "a (combined)"]);
    // the query written for one reads the other
    for (i, answer) in l.items.iter().chain(&z.items).zip(short.iter().chain(&short)) {
        assert_eq!(&r.load(&i.m), answer);
    }

    let at = |mark: &[u8]| long.windows(4).position(|w| w == mark).unwrap();
    let (record, locator, dir) = (at(b"PK\x06\x06"), at(b"PK\x06\x07"), at(b"PK\x01\x02"));
    let extra = dir + 46 + 5 + 6 + 4;
    let huge = [0xFF; 8];
    for (place, new, said) in [
        (record, &[0u8; 4][..], "Zip64"),
        (locator, &[0; 4], "Zip64"),
        (locator + 8, &huge, "Zip64"),
        (locator + 16, &[2], "several files"),
        (record + 32, &huge, "damaged"),
        (record + 48, &huge, "damaged"),
        // a file's packed size and its place, then a list without its 8-byte fields
        (extra + 8, &huge, "damaged"),
        (extra + 16, &huge, "damaged"),
        (extra - 4, &[2], "damaged"),
        (extra - 2, &[0], "damaged"),
    ] {
        let mut bad = long.clone();
        bad[place..place + new.len()].copy_from_slice(new);
        let e = r.try_list("a.zip", &bad).unwrap_err().to_string();
        assert!(e.contains(said), "{e}: {said}");
        archive::exercise(&bad, 1000);
        // the query ends: an error, or the file, which another's fields or what it does not read left whole
        let read = super::load_m_with(&l.items[2].m, &r.opts);
        assert!(read.is_err() || read.is_ok_and(|t| t == short[2]), "{place}");
    }
}

/// A name is only what a file is found by: nothing is read or written where it says.
#[test]
fn names_that_climb_out_of_the_archive_name_nothing_else() {
    let r = Read::new();
    let inner = r.dir.join("in");
    std::fs::create_dir(&inner).unwrap();
    r.put("sales.csv", b"day,qty\n1999-01-01,1\n");
    let outside = r.dir.join("sales.csv").to_str().unwrap().to_string();
    let hostile = [
        "../sales.csv",
        "..\\..\\up.csv",
        outside.as_str(),
        "C:\\x.csv",
        "\"}[Content], x = \"#(lf).csv",
    ];
    let files: Vec<File<'_>> = hostile.iter().map(|n| file(n, SALES)).collect();
    let before = std::fs::read_dir(r.dir.path()).unwrap().count();
    let l = r.try_list("in/a.zip", &zip(&files, b"")).unwrap();
    assert_eq!(l.items.len(), hostile.len() + 1);
    for i in &l.items {
        assert_eq!(i.error, None, "{}", i.name);
        let rows = if i.kind == "Combined" {
            2 * hostile.len()
        } else {
            2
        };
        assert_eq!(r.load(&i.m).row_count(), rows, "{}", i.m);
    }
    assert_eq!(std::fs::read_dir(r.dir.path()).unwrap().count(), before);
    assert_eq!(std::fs::read_dir(&inner).unwrap().count(), 1);
}

#[test]
fn sizes_that_lie_are_found_out() {
    let mut r = Read::new();
    let text = long_text(300);
    let good = zip(&[file("a.csv", &text)], b"");
    let dir = good.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    for size in [
        0u32,
        10,
        text.len() as u32 - 1,
        text.len() as u32 + 1,
        900_000_000,
    ] {
        let mut bytes = good.clone();
        bytes[dir + 24..dir + 28].copy_from_slice(&size.to_le_bytes());
        let l = r.list(&bytes);
        assert!(l.items[0].error.as_ref().unwrap().contains("damaged"), "{size}");
    }
    // a file made to swell: neither the way of large files nor the other unpacks it to its end
    r.opts.limits.max_bytes = 20_000;
    let swollen = "ab,cd\n".repeat(700_000);
    for (name, inner) in [("big.csv", swollen.as_bytes()), ("big.json", swollen.as_bytes())] {
        let l = r.list(&zip(&[file(name, inner)], b""));
        let e = l.items[0].error.as_ref().unwrap();
        assert!(e.contains("once unpacked"), "{e}");
        assert!(fast(&l.items[0].m, &r.opts).is_none());
        let m = format!(
            "{} [Content = Csv.Document(#\"Extracted File\")][Content]",
            l.items[0].m.trim_end_matches("#\"Extracted File\"")
        );
        let e = super::load_m_with(&m, &r.opts).unwrap_err().to_string();
        assert!(e.contains("decompressed data is larger"), "{e}");
    }
}

#[test]
fn a_part_that_does_not_unpack_is_an_error_try_catches() {
    let r = Read::new();
    let p = r.put("x.bin", &vec![0xFF; 300_000]);
    let part = format!("Binary.Decompress(Binary.Range(File.Contents(\"{p}\"), 1), Compression.Deflate)");
    let t = r.load(&format!(
        "#table({{\"a\"}}, {{{{try Binary.Length({part}) otherwise 1}}, {{if (try {part})[HasError] then 2 else 0}}}})"
    ));
    let got: Vec<_> = t.columns()[0].values.iter().map(|v| format!("{v:?}")).collect();
    assert_eq!(got.len(), 2);
    assert!(got[0].contains('1') && got[1].contains('2'), "{got:?}");
    // and a part of a file is what it is of its bytes
    let whole = format!("Binary.Buffer(File.Contents(\"{p}\"))");
    for (from, count, len) in [
        (1, ", 200000", 200_000),
        (299_999, "", 1),
        (300_001, "", 0),
        (100_000, "", 200_000),
    ] {
        let m =
            format!("#table({{\"a\"}}, {{{{Binary.Length(Binary.Range({whole}, {from}{count})) = {len}}}}})");
        assert_eq!(
            r.load(&m).columns()[0].values[0],
            crate::CellValue::Bool(true),
            "{m}"
        );
    }
}

/// `Web.Contents` gives `bytes`, `SharePoint.Files` a list of files, their contents read when used; what is
/// asked is counted.
#[derive(Debug)]
struct Service {
    files: Vec<(&'static str, Vec<u8>)>,
    asked: Arc<Mutex<Vec<String>>>,
}

#[derive(Debug)]
struct Content(Vec<u8>, String, Arc<Mutex<Vec<String>>>);

impl LazyContent for Content {
    fn read(&self, _: usize) -> Result<Vec<u8>, ConnectError> {
        self.2.lock().unwrap().push(self.1.clone());
        Ok(self.0.clone())
    }
}

struct FileList(Vec<(&'static str, Vec<u8>)>, Arc<Mutex<Vec<String>>>);

impl Connector for Service {
    fn name(&self) -> &'static str {
        "service"
    }
    fn handles(&self, function: &str) -> bool {
        matches!(function, "Web.Contents" | "SharePoint.Files")
    }
    fn returns_binary(&self, function: &str) -> bool {
        function == "Web.Contents"
    }
    fn contents(&self, _: &str, args: &[Arg], _: usize) -> Result<Vec<u8>, ConnectError> {
        let Some(Arg::Text(url)) = args.first() else {
            panic!("no address")
        };
        self.asked.lock().unwrap().push(url.clone());
        let file = self.files.iter().find(|(n, _)| url.contains(n)).unwrap();
        Ok(file.1.clone())
    }
    fn open(&self, _: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Ok(Box::new(FileList(self.files.clone(), Arc::clone(&self.asked))))
    }
}

impl Source for FileList {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }
    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(Vec::new())
    }
    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        let names = [
            "Content",
            "Name",
            "Extension",
            "Date accessed",
            "Date modified",
            "Date created",
            "Folder Path",
        ];
        Ok(names
            .into_iter()
            .map(|n| RemoteColumn {
                name: n.into(),
                ty: if n == "Content" {
                    RemoteType::Binary
                } else {
                    RemoteType::Text
                },
                comparable: false,
                padded_text: false,
                binary_collation: None,
            })
            .collect())
    }
    fn fetch(&mut self, q: &RemoteQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        let text = |t: &str| RemoteValue::Text(t.to_string());
        let row = |(n, bytes): &(&'static str, Vec<u8>)| {
            let content = Content(bytes.clone(), n.to_string(), Arc::clone(&self.1));
            vec![
                RemoteValue::Content(Lazy(Arc::new(content))),
                text(n),
                text(n.rfind('.').map_or("", |i| &n[i..])),
                RemoteValue::Null,
                RemoteValue::Null,
                RemoteValue::Null,
                text("https://s.example/Docs/"),
            ]
        };
        let rows = RemoteRows {
            rows: self.0.iter().map(row).collect(),
            columns: self.columns(&[])?,
        };
        Ok(rows.of_query(q))
    }
    fn root_is_table(&self) -> bool {
        true
    }
    fn root_folds(&self) -> bool {
        false
    }
}

fn service(files: Vec<(&'static str, Vec<u8>)>) -> (SourceOptions, Arc<Mutex<Vec<String>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(Service {
        files,
        asked: Arc::clone(&asked),
    }));
    let opts = SourceOptions {
        connectors,
        culture: Some("en-US".into()),
        ..SourceOptions::default()
    };
    (opts, asked)
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    out.extend(miniz_oxide::deflate::compress_to_vec(data, 6));
    out.extend([0; 8]);
    out
}

fn pair() -> Vec<u8> {
    zip(
        &[
            file("jan.csv", SALES),
            file("feb.csv", b"day,qty\n2024-02-01,9\n"),
        ],
        b"",
    )
}

#[test]
fn an_archive_behind_a_url_is_asked_for_once_and_read_as_a_file_is() {
    let book =
        super::tests_navigate::workbook(&[("One", "<row r=\"1\"><c r=\"A1\"><v>1</v></c></row>".into())]);
    let (opts, asked) = service(vec![
        ("pair.zip", pair()),
        ("download", pair()),
        ("cut.zip", pair()[..90].to_vec()),
        ("day.csv.gz", gzip(SALES)),
        ("book.xlsx", book.clone()),
        ("export", book),
        (
            "paper",
            crate::pdf::testpdf::simple(&[&crate::pdf::testpdf::table_page()]),
        ),
    ]);
    let web = |url: &str| navigate::web_list(url, &opts, &NavOptions::default());
    for (url, name) in [
        ("https://w.example/pair.zip?v=2", "pair"),
        ("https://w.example/download", "download"),
    ] {
        asked.lock().unwrap().clear();
        let l = web(url).unwrap();
        assert_eq!(names(&l), ["jan", "feb", &format!("{name} (combined)")]);
        assert_eq!(asked.lock().unwrap().len(), 1, "{url}");
        for (i, rows) in l.items.iter().zip([2, 1, 3]) {
            assert_eq!(i.error, None);
            assert!(
                i.m.contains(&format!("Binary.Buffer(Web.Contents(\"{url}\"))")),
                "{}",
                i.m
            );
            // nothing of the copy the items were found in
            assert!(!i.m.contains("File.Contents"), "{}", i.m);
            assert_eq!(super::load_m_with(&i.m, &opts).unwrap().row_count(), rows);
        }
    }
    let e = web("https://w.example/cut.zip").unwrap_err().to_string();
    assert!(e.contains("archive cannot be read"), "{e}");
    let l = web("https://w.example/day.csv.gz").unwrap();
    assert_eq!(names(&l), ["day"]);
    assert_eq!(super::load_m_with(&l.items[0].m, &opts).unwrap().row_count(), 2);
    // a workbook is an archive too, and listed as a workbook whatever its address says
    for url in ["https://w.example/book.xlsx", "https://w.example/export?id=7"] {
        let l = web(url).unwrap();
        assert_eq!(names(&l), ["One"]);
        let m = &l.items[0].m;
        assert!(
            m.contains(&format!("Excel.Workbook(Web.Contents(\"{url}\"), null, true)")),
            "{m}"
        );
        let t = super::load_m_with(m, &opts).unwrap();
        assert_eq!(t.columns()[0].values, [CellValue::Int(1)]);
    }
    let l = web("https://w.example/paper").unwrap();
    assert!(
        l.items[0].m.contains("Pdf.Tables(Web.Contents("),
        "{}",
        l.items[0].m
    );
}

/// The rows of a source behind a connector say the types past the 200 first ones too, read once.
#[test]
fn the_later_rows_behind_a_url_say_the_types_too() {
    let last = |r: usize| r == 450;
    let mut csv = String::from("n,code\n");
    let mut html = String::from("<html><body><table><tr><th>n</th><th>code</th></tr>");
    let mut json = Vec::new();
    for r in 0..500 {
        let n = if last(r) { "599.5".into() } else { r.to_string() };
        let code = if last(r) { "2A".into() } else { r.to_string() };
        csv.push_str(&format!("{n},{code}\n"));
        html.push_str(&format!("<tr><td>{n}</td><td>{code}</td></tr>"));
        json.push(format!("{{\"n\":{n},\"code\":\"{code}\"}}"));
    }
    html.push_str("</table></body></html>");
    let (opts, asked) = service(vec![
        ("late.csv", csv.into_bytes()),
        ("late.json", format!("[{}]", json.join(",")).into_bytes()),
        ("late.html", html.into_bytes()),
    ]);
    for f in ["late.csv", "late.json", "late.html"] {
        asked.lock().unwrap().clear();
        let l = navigate::web_list(&format!("https://w.example/{f}"), &opts, &NavOptions::default()).unwrap();
        println!("{f}: asked {} times", asked.lock().unwrap().len());
        let m = &l.items[0].m;
        let t = super::load_m_with(m, &opts).unwrap();
        let at = |c: usize| t.columns()[c].values[450].clone();
        assert_eq!(at(0), CellValue::Real(599.5), "{f}: {m}");
        assert_eq!(at(1), CellValue::Text("2A".into()), "{f}: {m}");
    }
}

/// However far the first decimal of a column is, its type is not the whole numbers' that would round it.
#[test]
fn a_decimal_far_down_a_source_makes_its_column_decimal() {
    let (fetched, local) = (25_001, 100_500);
    let of = |rows: usize, line: &dyn Fn(&str, usize) -> String| -> Vec<String> {
        let at = |r: usize| {
            if r + 100 == rows {
                "599.5".into()
            } else {
                r.to_string()
            }
        };
        (0..rows).map(|r| line(&at(r), r)).collect()
    };
    let csv = |rows| format!("n,k\n{}\n", of(rows, &|n, r| format!("{n},{r}")).join("\n"));
    let json = |rows| {
        format!(
            "[{}]",
            of(rows, &|n, r| format!("{{\"n\":{n},\"k\":{r}}}")).join(",")
        )
    };
    let html = of(fetched, &|n, r| format!("<tr><td>{n}</td><td>{r}</td></tr>")).join("");
    let html = format!("<html><body><table><tr><th>n</th><th>k</th></tr>{html}</table></body></html>");
    let whole = |m: &str, opts: &SourceOptions, rows: usize| {
        let t = super::load_m_with(m, opts).unwrap();
        assert_eq!(t.columns()[0].values[rows - 100], CellValue::Real(599.5), "{m}");
        assert_eq!(t.columns()[1].data_type, crate::DataType::Int64, "{m}");
    };
    let (opts, _) = service(vec![
        ("far.csv", csv(fetched).into_bytes()),
        ("far.json", json(fetched).into_bytes()),
        ("far.html", html.into_bytes()),
    ]);
    for f in ["far.csv", "far.json", "far.html"] {
        let l = navigate::web_list(&format!("https://w.example/{f}"), &opts, &NavOptions::default()).unwrap();
        whole(&l.items[0].m, &opts, fetched);
    }
    let r = Read::new();
    r.put("far.csv", csv(local).as_bytes());
    r.put("far.json", json(local).as_bytes());
    for (f, kind) in [("far.csv", NavKind::Csv), ("far.json", NavKind::Json)] {
        let l = list(
            kind,
            r.dir.join(f).to_str().unwrap(),
            &r.opts,
            &NavOptions::default(),
        )
        .unwrap();
        whole(&l.items[0].m, &r.opts, local);
    }
    let folder = r.dir.join("files");
    std::fs::create_dir_all(&folder).unwrap();
    r.put("files/a.csv", csv(fetched).as_bytes());
    let l = list(
        NavKind::Folder,
        folder.to_str().unwrap(),
        &r.opts,
        &NavOptions::default(),
    )
    .unwrap();
    whole(&l.items[1].m, &r.opts, fetched);
}

/// A type step of whole numbers says which columns it took decimals from, on every way a query is loaded.
#[test]
fn a_type_step_says_which_columns_lose_decimals() {
    let r = Read::new();
    r.put("a.csv", b"n,k\n1,2\n2.5,3\n-0.25,4\n");
    r.put("a.json", br#"[{"n":1,"k":2},{"n":2.5,"k":3},{"n":-0.25,"k":4}]"#);
    let csv = format!(
        "Table.PromoteHeaders(Csv.Document(File.Contents(\"{}\")))",
        r.dir.join("a.csv").display()
    );
    let json = format!(
        "Table.FromRecords(Json.Document(File.Contents(\"{}\")))",
        r.dir.join("a.json").display()
    );
    let literal = "#table({\"n\", \"k\"}, {{1, 2}, {2.5, 3}, {-0.25, 4}})";
    let buffered = format!("Table.Buffer({csv})");
    for source in [csv.as_str(), json.as_str(), literal, buffered.as_str()] {
        let m = format!(
            "Table.TransformColumnTypes({source}, {{{{\"n\", Int64.Type}}, {{\"k\", Int64.Type}}}}, \"en-US\")"
        );
        let trace = crate::stamp::Trace::new();
        let opts = SourceOptions {
            trace: Some(trace.clone()),
            ..r.opts.clone()
        };
        super::fast_chunks(&m, &opts, &mut |_| Ok(())).unwrap();
        assert_eq!(trace.rounded_columns(), [("n".to_string(), -0.25)], "{m}");
    }
}

#[test]
fn the_archives_of_a_folder_are_listed_after_its_files() {
    let r = Read::new();
    let folder = r.dir.join("files");
    std::fs::create_dir_all(folder.join("old")).unwrap();
    r.put("files/plain.csv", SALES);
    let list = || {
        list(
            NavKind::Folder,
            folder.to_str().unwrap(),
            &r.opts,
            &NavOptions::default(),
        )
        .unwrap()
    };
    let before = list();
    r.put("files/pair.zip", &pair());
    r.put("files/bad.zip", b"PK");
    let l = list();
    assert_eq!(
        names(&l)[before.items.len()..],
        ["bad", "pair jan", "pair feb", "pair pair (combined)"]
    );
    assert_eq!(l.items[..before.items.len()], before.items);
    assert!(l.items[2].error.as_ref().unwrap().contains("missing"));
    for (i, rows) in l.items[3..].iter().zip([2, 1, 3]) {
        assert!(i.m.contains("Folder.Files("), "{}", i.m);
        assert_eq!(r.load(&i.m).row_count(), rows, "{}", i.m);
        assert!(fast(&i.m, &r.opts).is_some(), "{}", i.m);
    }
    // two of one name, then more than are opened
    r.put("files/old/pair.zip", &pair());
    let l = list();
    let twice = names(&l).iter().filter(|n| n.ends_with("pair.zip jan")).count();
    assert_eq!(twice, 2, "{:?}", names(&l));
    for n in 0..25 {
        r.put(&format!("files/z{n}.zip"), &pair());
    }
    let l = list();
    assert!(
        l.items
            .last()
            .unwrap()
            .error
            .as_ref()
            .unwrap()
            .contains("by itself")
    );
}

/// A folder of archives, one a month: their files in one table, with those of an archive put there later; not
/// when one of them has other headers, or is damaged.
#[test]
fn the_archives_of_a_folder_are_appended() {
    let r = Read::new();
    let folder = r.dir.join("months");
    std::fs::create_dir_all(&folder).unwrap();
    let month = |n: usize| {
        let rows = format!("day,units\n2026-{n:02}-01,{n}\n2026-{n:02}-02,{}\n", 10 * n);
        zip(
            &[
                file(&format!("m{n}.csv"), rows.as_bytes()),
                file("read me.txt", b"notes"),
            ],
            b"",
        )
    };
    let listed = || {
        let l = list(
            NavKind::Folder,
            folder.to_str().unwrap(),
            &r.opts,
            &NavOptions::default(),
        )
        .unwrap();
        l.items
            .into_iter()
            .find(|i| i.name == "months archives (combined)")
    };
    r.put("months/1.zip", &month(1));
    assert!(listed().is_none());
    // (more than are opened to list their files)
    for n in 2..=24 {
        r.put(&format!("months/{n}.zip"), &month(n));
    }
    let all = listed().expect("the files appended");
    assert!(all.error.is_none(), "{:?}", all.error);
    let sum = |t: &TableData| -> f64 {
        let units = t.column("units").unwrap().values.iter();
        units
            .map(|v| {
                if let CellValue::Int(n) = v {
                    *n as f64
                } else {
                    panic!("{v:?}")
                }
            })
            .sum()
    };
    let t = r.load(&all.m);
    assert_eq!((t.row_count(), sum(&t)), (48, 11.0 * 300.0));
    r.put("months/25.zip", &month(25));
    assert_eq!(r.load(&all.m).row_count(), 50);
    r.put(
        "months/26.zip",
        &zip(&[file("other.csv", b"day,price\n2026-01-01,3\n")], b""),
    );
    assert!(listed().is_none());
    r.put("months/26.zip", b"PK");
    assert!(listed().is_none());
}

#[test]
fn the_archives_of_a_sharepoint_folder_are_read_once_each() {
    let (opts, asked) = service(vec![("pair.zip", pair()), ("notes.txt", b"x".to_vec())]);
    let l = navigate::sharepoint_folder("https://s.example/", &opts, &NavOptions::default()).unwrap();
    let shown: Vec<&str> = l.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(shown[1..], ["pair jan", "pair feb", "pair pair (combined)"]);
    assert_eq!(*asked.lock().unwrap(), ["pair.zip"]);
    for (i, rows) in l[1..].iter().zip([2, 1, 3]) {
        assert!(i.m.contains("SharePoint.Files("), "{}", i.m);
        assert_eq!(
            super::load_m_with(&i.m, &opts).unwrap().row_count(),
            rows,
            "{}",
            i.m
        );
    }
}

/// G905: however far the first time of day of a column of dates is, its type is not the one that drops it.
#[test]
fn a_time_far_down_a_column_of_dates_is_kept() {
    let of = |at: usize, rows: usize, line: &dyn Fn(&str) -> String| -> Vec<String> {
        let text = |r: usize| match r == at {
            true => "2024-01-05 13:45:00".into(),
            false => format!("2024-01-{:02}", 1 + r % 28),
        };
        (0..rows).map(|r| line(&text(r))).collect()
    };
    let csv = |at, rows| format!("d,k\n{}\n", of(at, rows, &|d| format!("{d},1")).join("\n")).into_bytes();
    let json = |at, rows| {
        format!(
            "[{}]",
            of(at, rows, &|d| format!("{{\"d\":\"{d}\",\"k\":1}}")).join(",")
        )
    };
    let kept = |m: &str, opts: &SourceOptions, at: usize| {
        let t = super::load_m_with(m, opts).unwrap();
        // 5 January 2024, a quarter to two
        let want = CellValue::DateTime(45_296.0 + 13.75 / 24.0);
        assert_eq!(t.columns()[0].values[at], want, "{m}");
    };
    let (near, far) = (5_000, 25_000);
    let (opts, _) = service(vec![
        ("near.csv", csv(near, 6_000)),
        ("far.csv", csv(far, 25_100)),
        ("far.json", json(far, 25_100).into_bytes()),
    ]);
    for (f, at) in [("near.csv", near), ("far.csv", far), ("far.json", far)] {
        let l = navigate::web_list(&format!("https://w.example/{f}"), &opts, &NavOptions::default()).unwrap();
        kept(&l.items[0].m, &opts, at);
    }
    // a workbook, whose dates are numbers: read from a file and from an address
    let cells = |r: usize| {
        let time = if r == far { ".5729166666666666" } else { "" };
        let day = if r == far { 45_296 } else { 45_000 + r % 28 };
        format!(
            "<row r=\"{0}\"><c r=\"A{0}\" s=\"1\"><v>{day}{time}</v></c></row>",
            r + 2
        )
    };
    let head = "<row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>d</t></is></c></row>";
    let rows: String = (0..25_100).map(cells).collect();
    let mut book = bicraft_opc::Package::read_bytes(&super::tests_navigate::workbook(&[(
        "S",
        format!("{head}{rows}"),
    )]))
    .unwrap();
    let styles = "<styleSheet><cellXfs><xf numFmtId=\"0\"/><xf numFmtId=\"14\"/></cellXfs></styleSheet>";
    book.put("xl/styles.xml", styles.as_bytes().to_vec(), false);
    let book = book.to_bytes().unwrap();
    let r = Read::new();
    r.put("far.xlsx", &book);
    let path = r.dir.join("far.xlsx");
    let l = list(
        NavKind::Excel,
        path.to_str().unwrap(),
        &r.opts,
        &NavOptions::default(),
    )
    .unwrap();
    kept(&l.items[0].m, &r.opts, far);
    let (opts, _) = service(vec![("far.xlsx", book)]);
    let l = navigate::web_list("https://w.example/far.xlsx", &opts, &NavOptions::default()).unwrap();
    kept(&l.items[0].m, &opts, far);
}
