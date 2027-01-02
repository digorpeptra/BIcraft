//! Tests of the answers kept for the evaluations of one command.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::connect::ConnectErrorKind;

/// Counts what it is asked; its `n`-th answer holds `n`.
#[derive(Default)]
struct Counting(Arc<AtomicUsize>);

impl Connector for Counting {
    fn name(&self) -> &'static str {
        "counting"
    }
    fn handles(&self, _: &str) -> bool {
        true
    }
    fn open(&self, _: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Ok(Box::new(Table(Arc::clone(&self.0), Vec::new())))
    }
    fn contents(&self, f: &str, _: &[Arg], _: usize) -> Result<Vec<u8>, ConnectError> {
        let n = self.0.fetch_add(1, Ordering::Relaxed);
        if f == "fails" {
            return Err(ConnectError::new(ConnectErrorKind::Network, format!("{n}")));
        }
        Ok(vec![n as u8; if f == "large" { ROOM + 1 } else { 1 }])
    }
}

/// What it is asked is counted; then what its last view lacks.
struct Table(Arc<AtomicUsize>, Vec<String>);

impl Source for Table {
    fn lookup(&mut self, _: &[String], _: &str, _: Option<&str>) -> Result<Option<NavEntry>, ConnectError> {
        Ok(None)
    }
    fn list(&mut self, _: &[String]) -> Result<Vec<NavEntry>, ConnectError> {
        Ok(Vec::new())
    }
    fn fields(&self, _: &[String]) -> &'static [&'static str] {
        &["Schema", "Item"]
    }
    fn columns(&mut self, _: &[String]) -> Result<Vec<RemoteColumn>, ConnectError> {
        Ok(Vec::new())
    }
    fn fetch(&mut self, _: &RemoteQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Ok(rows(0))
    }
    fn fetch_chunked(
        &mut self,
        _: &RemoteQuery,
        _: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        self.0.fetch_add(1, Ordering::Relaxed);
        chunk(rows(1))?;
        chunk(rows(2))
    }
    fn folds_cube(&self) -> bool {
        true
    }
    fn fetch_cube(&mut self, q: &CubeQuery, _: usize) -> Result<RemoteRows, ConnectError> {
        self.1 = q.table.clone();
        Ok(rows(0))
    }
    fn cut(&mut self) -> Vec<String> {
        self.1.clone()
    }
}

fn rows(n: i64) -> RemoteRows {
    RemoteRows {
        columns: Vec::new(),
        rows: vec![vec![RemoteValue::Int(n)]],
    }
}

fn kept() -> (Replay, Arc<AtomicUsize>, Connectors) {
    let (replay, asked) = (Replay::default(), Arc::default());
    let mut all = Connectors::new();
    all.push(Arc::new(Counting(Arc::clone(&asked))));
    let all = replay.over(&all);
    (replay, asked, all)
}

#[test]
fn a_later_pass_gets_the_answers_of_the_first_in_their_order() {
    let (replay, asked, all) = kept();
    let c = all.find("x").unwrap();
    for f in ["works", "fails"] {
        asked.store(0, Ordering::Relaxed);
        replay.again();
        // asked twice by one pass: two requests
        let first = [c.contents(f, &[], 9), c.contents(f, &[], 9)];
        assert_ne!(first[0], first[1]);
        for _ in 0..3 {
            replay.again();
            assert_eq!([c.contents(f, &[], 9), c.contents(f, &[], 9)], first, "{f}");
        }
        assert_eq!(asked.load(Ordering::Relaxed), 2, "{f}");
        // what no pass asked goes to the source
        assert_ne!(c.contents(f, &[], 9), first[1]);
        assert_ne!(c.contents(f, &[Arg::Null], 9), first[0]);
        assert_eq!(asked.load(Ordering::Relaxed), 4, "{f}");
    }
}

/// What a view lacks is told of that view, whatever the order a later pass reads them in.
#[test]
fn what_a_view_lacks_stays_with_it() {
    let (replay, _, all) = kept();
    let c = all.find("x").unwrap();
    for order in [["a", "b"], ["b", "a"]] {
        replay.again();
        let mut source = c.open("x", &[]).unwrap();
        for name in order {
            let view = CubeQuery {
                table: vec![name.to_string()],
                ..CubeQuery::default()
            };
            source.fetch_cube(&view, 9).unwrap();
            assert_eq!(source.cut(), [name]);
        }
    }
}

#[test]
fn an_answer_without_room_is_asked_for_again() {
    let (replay, asked, all) = kept();
    let c = all.find("x").unwrap();
    for _ in 0..2 {
        replay.again();
        assert!(c.contents("large", &[], usize::MAX).is_ok());
    }
    assert_eq!(asked.load(Ordering::Relaxed), 2);
}

#[test]
fn rows_whose_values_do_not_load_are_read_once() {
    let (replay, asked, all) = kept();
    let read = |limit: Option<u64>, refuse: bool| {
        replay.again();
        let mut s = all.find("x").unwrap().open("x", &[]).unwrap();
        let q = RemoteQuery {
            limit,
            ..RemoteQuery::default()
        };
        let mut got = Vec::new();
        let r = s.fetch_chunked(&q, 100, &mut |r| {
            got.push(r);
            match refuse {
                true => Err(ConnectError::new(ConnectErrorKind::DataSource, "a record")),
                false => Ok(()),
            }
        });
        (r.map_err(|e| e.message), got)
    };
    assert_eq!(read(Some(10), true), (Err("a record".into()), vec![rows(1)]));
    assert_eq!(read(Some(10), false), (Ok(()), vec![rows(1), rows(2)]));
    assert_eq!(asked.load(Ordering::Relaxed), 1);
    // a whole table is not read on for it
    assert_eq!(read(None, true).1, [rows(1)]);
    assert_eq!(read(None, false).1.len(), 2);
    assert_eq!(asked.load(Ordering::Relaxed), 3);
}

/// What a list without an entry says of its fields goes through: a key of it is looked for, and matches no row.
#[test]
fn the_fields_of_an_empty_list_are_those_of_the_source() {
    let (_, _, all) = kept();
    let source = all.find("x").unwrap().open("x", &[]).unwrap();
    assert_eq!(source.fields(&[]), ["Schema", "Item"]);
}
