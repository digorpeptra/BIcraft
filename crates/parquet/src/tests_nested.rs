//! Nested columns read back from files of BIcraft's own writer (`write_nested`).

use std::sync::Arc;

use crate::nested::{Nested as N, Reader, read};
use crate::write_nested::{Field, Kind, Occurs, Pages, to_bytes};
use crate::{Caps, Error, Value};

fn group(fields: Vec<(&str, N)>) -> N {
    N::Group(fields.into_iter().map(|(n, v)| (Arc::from(n), v)).collect())
}

fn text(s: &str) -> N {
    N::Value(Value::Text(s.into()))
}

fn list(items: Vec<N>) -> N {
    let items = items.into_iter().map(|v| group(vec![("element", v)]));
    group(vec![("list", N::List(items.collect()))])
}

fn map(items: Vec<(&str, N)>) -> N {
    let items = items
        .into_iter()
        .map(|(k, v)| group(vec![("key", text(k)), ("value", v)]));
    group(vec![("key_value", N::List(items.collect()))])
}

fn fields() -> Vec<Field> {
    vec![
        Field::group(
            "add",
            vec![
                Field::value("path", Kind::Text),
                Field::map("values"),
                Field::value("size", Kind::Int64),
                Field::group("inner", vec![Field::value("ok", Kind::Bool), Field::list("tags")]),
            ],
        ),
        Field::list("names"),
        Field::value("n", Kind::Int32),
    ]
}

/// A null at every level, empty and long lists, a map with a null value.
fn rows() -> Vec<N> {
    let int = |i| N::Value(Value::Int(i));
    let add = |path, values, size, inner| {
        group(vec![
            ("path", path),
            ("values", values),
            ("size", size),
            ("inner", inner),
        ])
    };
    let inner = |ok, tags| group(vec![("ok", ok), ("tags", tags)]);
    let row = |add, names, n| group(vec![("add", add), ("names", names), ("n", n)]);
    let yes = N::Value(Value::Bool(true));
    let many: Vec<N> = (0..100).map(|i| text(&format!("t{}", i % 7))).collect();
    vec![
        row(N::Null, list(vec![text("a"), N::Null, text("b")]), int(1)),
        row(
            add(
                text("p"),
                map(vec![("k", text("v")), ("z", N::Null)]),
                int(1 << 40),
                N::Null,
            ),
            N::Null,
            N::Null,
        ),
        row(
            add(N::Null, map(vec![]), N::Null, inner(yes, list(many))),
            list(vec![]),
            int(-3),
        ),
        row(
            add(text("q"), N::Null, int(0), inner(N::Null, N::Null)),
            list(vec![N::Null]),
            int(4),
        ),
    ]
}

#[test]
fn nested_rows_read_back_from_every_page_form() {
    for bits in 0..8 {
        let how = Pages {
            snappy: bits & 1 != 0,
            v2: bits & 2 != 0,
            dictionary: bits & 4 != 0,
        };
        let file = to_bytes(&fields(), &rows(), how);
        let got = read(&file, &Caps::default(), &|_| true).unwrap();
        assert_eq!(got, rows(), "{how:?}");
    }
}

/// A list inside a repeated group: an item of the inner list is not one of the outer's.
#[test]
fn lists_of_lists_keep_their_items_apart() {
    let mut outer = Field::group("outer", vec![Field::list("inner")]);
    outer.occurs = Occurs::Repeated;
    let inner = |items: &[&str]| group(vec![("inner", list(items.iter().map(|s| text(s)).collect()))]);
    let row = |items| group(vec![("outer", N::List(items))]);
    let rows = vec![
        row(vec![inner(&["a", "b"]), inner(&[]), inner(&["c"])]),
        row(vec![]),
        row(vec![inner(&["d", "e", "f"])]),
    ];
    let file = to_bytes(&[outer], &rows, Pages::default());
    assert_eq!(read(&file, &Caps::default(), &|_| true).unwrap(), rows);
}

/// A leaf left out is neither decoded nor in the rows, and a group without a selected leaf is
/// not either.
#[test]
fn only_the_selected_leaves_are_read() {
    let file = to_bytes(&fields(), &rows(), Pages::default());
    let select = |p: &[&str]| matches!(p, ["add", "size"] | ["n"]);
    let got = read(&file, &Caps::default(), &select).unwrap();
    let int = |i| N::Value(Value::Int(i));
    let row = |size, n| group(vec![("add", size), ("n", n)]);
    let size = |v| group(vec![("size", v)]);
    assert_eq!(
        got,
        vec![
            row(N::Null, int(1)),
            row(size(int(1 << 40)), N::Null),
            row(size(N::Null), int(-3)),
            row(size(int(0)), int(4)),
        ]
    );
}

#[test]
fn nested_reads_are_capped() {
    let file = to_bytes(&fields(), &rows(), Pages::default());
    for caps in [
        Caps {
            max_rows: 3,
            ..Caps::default()
        },
        Caps {
            max_cells: 50,
            ..Caps::default()
        },
        Caps {
            max_columns: 2,
            ..Caps::default()
        },
        Caps {
            max_value_total: 20,
            ..Caps::default()
        },
    ] {
        let got = read(&file, &caps, &|_| true);
        assert!(matches!(got, Err(Error::Limit(_))), "{caps:?}");
    }
    let caps = Caps {
        max_rows: 3,
        ..Caps::default()
    };
    let mut reader = Reader::open(&file[..], &caps, &|_| true).unwrap();
    assert!(matches!(reader.read_group(0), Err(Error::Limit(_))));
    let mut deep = Field::value("x", Kind::Int32);
    for _ in 0..40 {
        deep = Field::group("g", vec![deep]);
    }
    let file = to_bytes(&[deep], &[], Pages::default());
    let got = Reader::open(&file[..], &Caps::default(), &|_| true);
    assert!(matches!(got, Err(Error::Limit(_))));
}
