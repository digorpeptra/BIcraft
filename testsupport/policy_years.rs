// Years of incremental refreshes, for tests: a web source that changes day after day and notes
// what it is asked for, and a small program of its own ([`Ledger`]) that says which partitions, rows and
// requests a refresh policy means. The program is written from the public description only
// (Microsoft Learn, "Incremental refresh and real-time data for semantic models", "Advanced
// incremental refresh and real-time data with the XMLA endpoint", "Refresh command (TMSL)"), a day at a time
// and without any of BIcraft's code, so that it can disagree with it.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

/// A date, moved a day at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day(pub i32, pub u32, pub u32);

fn month_length(y: i32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Day {
    pub fn next(self) -> Day {
        let Day(y, m, d) = self;
        if d < month_length(y, m) {
            Day(y, m, d + 1)
        } else if m < 12 {
            Day(y, m + 1, 1)
        } else {
            Day(y + 1, 1, 1)
        }
    }
    pub fn previous(self) -> Day {
        let Day(y, m, d) = self;
        if d > 1 {
            Day(y, m, d - 1)
        } else if m > 1 {
            Day(y, m - 1, month_length(y, m - 1))
        } else {
            Day(y - 1, 12, 31)
        }
    }
    pub fn text(self) -> String {
        format!("{:04}-{:02}-{:02}", self.0, self.1, self.2)
    }
    fn parse(t: &str) -> Day {
        let p: Vec<&str> = t.split('-').collect();
        Day(
            p[0].parse().unwrap(),
            p[1].parse().unwrap(),
            p[2].parse().unwrap(),
        )
    }
}

/// `day`, `month`, `quarter`, `year`, from the smallest.
pub const UNITS: [&str; 4] = ["day", "month", "quarter", "year"];

/// The period of a day, as the partition of that period is named.
fn label(unit: usize, Day(y, m, d): Day) -> String {
    let q = (m - 1) / 3 + 1;
    match unit {
        0 => format!("{y:04}Q{q}{m:02}{d:02}"),
        1 => format!("{y:04}Q{q}{m:02}"),
        2 => format!("{y:04}Q{q}"),
        _ => format!("{y:04}"),
    }
}

/// What tells a day's period from the others of its unit, without the text of its name: the years are
/// walked a day at a time.
fn period(unit: usize, Day(y, m, d): Day) -> (i32, u32, u32) {
    match unit {
        0 => (y, m, d),
        1 => (y, m, 0),
        2 => (y, (m - 1) / 3, 0),
        _ => (y, 0, 0),
    }
}

fn first_of(unit: usize, mut d: Day) -> Day {
    while period(unit, d.previous()) == period(unit, d) {
        d = d.previous();
    }
    d
}

/// The first day after the period of `d`.
fn after(unit: usize, mut d: Day) -> Day {
    let p = period(unit, d);
    while period(unit, d) == p {
        d = d.next();
    }
    d
}

fn back(unit: usize, mut first: Day, n: u32) -> Day {
    for _ in 0..n {
        first = first_of(unit, first.previous());
    }
    first
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Policy {
    pub store: (u32, usize),
    pub refresh: (u32, usize),
    pub complete: bool,
    pub detect: bool,
}

impl Policy {
    /// The parameters of `table.set_refresh_policy`.
    pub fn params(&self) -> Value {
        let mut p = json!({"table": "Sales",
            "store": {"n": self.store.0, "unit": UNITS[self.store.1]},
            "refresh": {"n": self.refresh.0, "unit": UNITS[self.refresh.1]},
            "only_complete_periods": self.complete});
        if self.detect {
            p["detect_changes"] = json!("Changed");
        }
        p
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: i64,
    pub day: Day,
    pub amount: i64,
    /// When the row was written, in minutes of the simulation.
    pub changed: i64,
}

/// A partition as the policy means it, `end` not included.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub start: Day,
    pub end: Day,
    pub rows: usize,
}

/// What a refresh asks of the source.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Asked {
    /// The ranges polled and not read when their value did not move.
    polled: Vec<(Day, Day)>,
    /// The ranges whose rows are read.
    pub read: Vec<(Day, Day)>,
}

impl Asked {
    /// The requests the source sees, sorted: a range polled then read is asked for once, a refresh keeping
    /// the web's answers until its end.
    pub fn requests(&self) -> Vec<(Day, Day)> {
        let mut out: Vec<_> = self.polled.iter().chain(&self.read).copied().collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Whether the refresh's `answer` says it read those ranges and no other.
    pub fn check_read(&self, answer: &Value, at: &str) {
        let mut said: Vec<(String, String)> = Vec::new();
        for t in answer["tables"].as_array().into_iter().flatten() {
            for p in t["policy"]["partitions"].as_array().into_iter().flatten() {
                for x in p["read"].as_array().into_iter().flatten() {
                    let text = |i: usize| x[i].as_str().unwrap().to_string();
                    said.push((text(0), text(1)));
                }
            }
        }
        said.sort_unstable();
        let mut want: Vec<_> = self.read.iter().map(|(a, b)| (a.text(), b.text())).collect();
        want.sort_unstable();
        assert_eq!(said, want, "{at}: ranges read");
    }
}

/// What the policy means, day by day.
#[derive(Debug, Clone, Default)]
pub struct Ledger {
    /// The rows of each day, as they were when the day was last read.
    pub days: BTreeMap<Day, Vec<Row>>,
    /// The partition of each day.
    pub labels: BTreeMap<Day, String>,
    /// What the polling gave for each partition when it was last read.
    polled: BTreeMap<String, Option<i64>>,
}

impl Ledger {
    pub fn parts(&self) -> Vec<Part> {
        let mut out: Vec<Part> = Vec::new();
        for (d, l) in &self.labels {
            let rows = self.days[d].len();
            match out.last_mut() {
                Some(p) if p.name == *l => {
                    p.end = d.next();
                    p.rows += rows;
                }
                _ => out.push(Part {
                    name: l.clone(),
                    start: *d,
                    end: d.next(),
                    rows,
                }),
            }
        }
        out
    }

    pub fn rows(&self) -> Vec<Row> {
        let mut out: Vec<Row> = self.days.values().flatten().cloned().collect();
        out.sort_by_key(|r| r.id);
        out
    }

    /// Refreshes on `today` from `source`: what that asks of it.
    pub fn refresh(&mut self, p: &Policy, today: Day, source: &[Row]) -> Asked {
        let (n, g) = p.refresh;
        let mut last = first_of(g, today);
        if p.complete {
            last = back(g, last, 1);
        }
        let refresh_end = after(g, last);
        let refresh_start = back(g, last, n - 1);
        let archive = back(p.store.1, first_of(p.store.1, today), p.store.0);
        let mut labels = BTreeMap::new();
        let mut d = archive.min(refresh_start);
        while d < refresh_end {
            let u = if d >= refresh_start {
                g
            } else {
                // the largest whole period, all of it in the archive
                (0..=p.store.1)
                    .rev()
                    .find(|u| first_of(*u, d) >= archive && after(*u, d) <= refresh_start)
                    .unwrap()
            };
            // (every day of the period has the same answer)
            let (l, end) = (label(u, d), after(u, d));
            while d < end {
                labels.insert(d, l.clone());
                d = d.next();
            }
        }
        // the rows of a partition held whole: when the policy cuts it, they are read again
        for old in self.parts() {
            let into = labels.get(&old.start);
            let whole = into.is_some()
                && self
                    .days
                    .range(old.start..old.end)
                    .all(|(d, _)| labels.get(d) == into);
            if !whole {
                self.days.retain(|d, _| *d < old.start || *d >= old.end);
            }
        }
        let mut requests = Asked::default();
        let mut polled = BTreeMap::new();
        // the partitions of the refresh period
        let mut d = refresh_start;
        while d < refresh_end {
            let (l, end) = (label(g, d), after(g, d));
            let mut read = true;
            if p.detect {
                requests.polled.push((d, end));
                let latest = source
                    .iter()
                    .filter(|r| r.day >= d && r.day < end)
                    .map(|r| r.changed)
                    .max();
                read = self.polled.get(&l) != Some(&latest);
                polled.insert(l, latest);
            }
            if read {
                requests.read.push((d, end));
                self.read(d, end, source);
            }
            d = end;
        }
        // the days of the archive never read
        let unread: Vec<Day> = labels
            .keys()
            .copied()
            .filter(|d| !self.days.contains_key(d))
            .collect();
        let mut i = 0;
        while i < unread.len() {
            let start = unread[i];
            let mut end = start;
            while i < unread.len() && unread[i] == end && labels[&unread[i]] == labels[&start] {
                end = end.next();
                i += 1;
            }
            requests.read.push((start, end));
            self.read(start, end, source);
        }
        self.days.retain(|d, _| labels.contains_key(d));
        // a partition that left the refresh period whole keeps what was polled
        for (l, v) in &self.polled {
            if !polled.contains_key(l) && labels.values().any(|x| x == l) {
                polled.insert(l.clone(), *v);
            }
        }
        self.polled = polled;
        self.labels = labels;
        requests
    }

    /// Reads partition `name` again, alone.
    pub fn refresh_one(&mut self, p: &Policy, name: &str, source: &[Row]) -> Asked {
        let part = self.parts().into_iter().find(|x| x.name == name).unwrap();
        self.read(part.start, part.end, source);
        let mut requests = Asked {
            read: vec![(part.start, part.end)],
            ..Asked::default()
        };
        if p.detect {
            requests.polled.push((part.start, part.end));
            let latest = self
                .days
                .range(part.start..part.end)
                .flat_map(|(_, r)| r)
                .map(|r| r.changed)
                .max();
            self.polled.insert(name.to_string(), latest);
        }
        requests
    }

    fn read(&mut self, start: Day, end: Day, source: &[Row]) {
        let mut d = start;
        while d < end {
            self.days
                .insert(d, source.iter().filter(|r| r.day == d).cloned().collect());
            d = d.next();
        }
    }
}

/// The web source: `/rows?from=…&to=…` gives the rows of those days as CSV.
pub struct Source {
    pub addr: SocketAddr,
    pub rows: Arc<Mutex<Vec<Row>>>,
    asked: Arc<Mutex<Vec<(Day, Day)>>>,
    /// The requests answered before the source goes away (`None`: all).
    left: Arc<Mutex<Option<usize>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn stamp(minutes: i64) -> String {
    let mut d = Day(2020, 1, 1);
    for _ in 0..minutes / 1440 {
        d = d.next();
    }
    format!("{}T{:02}:{:02}:00", d.text(), minutes / 60 % 24, minutes % 60)
}

impl Source {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let rows = Arc::new(Mutex::new(Vec::<Row>::new()));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let left = Arc::new(Mutex::new(None::<usize>));
        let stop = Arc::new(AtomicBool::new(false));
        let (r, a, l, s) = (
            Arc::clone(&rows),
            Arc::clone(&asked),
            Arc::clone(&left),
            Arc::clone(&stop),
        );
        let thread = std::thread::spawn(move || {
            for conn in listener.incoming() {
                if s.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut c) = conn else { continue };
                let Some((from, to)) = request(&mut c) else {
                    continue;
                };
                if let Some(n) = &mut *l.lock().unwrap() {
                    if *n == 0 {
                        let _ = c.write_all(
                            b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                        continue;
                    }
                    *n -= 1;
                }
                a.lock().unwrap().push((from, to));
                let mut body = "Id,Day,Amount,Changed\n".to_string();
                for x in r.lock().unwrap().iter().filter(|x| x.day >= from && x.day < to) {
                    // at an hour of its own, midnight included
                    body += &format!(
                        "{},{}T{:02}:00:00,{},{}\n",
                        x.id,
                        x.day.text(),
                        x.id % 24,
                        x.amount,
                        stamp(x.changed)
                    );
                }
                let _ = c.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/csv\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            }
        });
        Self {
            addr,
            rows,
            asked,
            left,
            stop,
            thread: Some(thread),
        }
    }

    /// The table's query.
    pub fn query(&self) -> String {
        format!(
            "let S = Csv.Document(Web.Contents(\"http://{}/\", [RelativePath=\"rows\", Query=[\
             from=DateTime.ToText(RangeStart, [Format=\"yyyy-MM-dd\", Culture=\"en-US\"]), \
             to=DateTime.ToText(RangeEnd, [Format=\"yyyy-MM-dd\", Culture=\"en-US\"])]]), \
             [Delimiter=\",\", Encoding=65001]), \
             P = Table.PromoteHeaders(S, [PromoteAllScalars=true]), \
             T = Table.TransformColumnTypes(P, {{{{\"Id\", Int64.Type}}, {{\"Day\", type datetime}}, \
             {{\"Amount\", Int64.Type}}, {{\"Changed\", type datetime}}}}, \"en-US\"), \
             F = Table.SelectRows(T, each [Day] >= RangeStart and [Day] < RangeEnd) in F",
            self.addr
        )
    }

    /// The ranges asked for since the last call, sorted.
    pub fn taken(&self) -> Vec<(Day, Day)> {
        let mut out = std::mem::take(&mut *self.asked.lock().unwrap());
        out.sort_unstable();
        out
    }

    /// Answers `n` more requests, then refuses (`None`: answers).
    pub fn cut_after(&self, n: Option<usize>) {
        *self.left.lock().unwrap() = n;
    }
}

fn request(c: &mut TcpStream) -> Option<(Day, Day)> {
    let _ = c.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let (mut head, mut buf) = (Vec::new(), [0u8; 1024]);
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match c.read(&mut buf) {
            Ok(k) if k > 0 => head.extend_from_slice(&buf[..k]),
            _ => return None,
        }
    }
    let head = String::from_utf8_lossy(&head).to_string();
    let at = |k: &str| {
        let from = head.find(k)? + k.len();
        head.get(from..from + 10).map(Day::parse)
    };
    Some((at("from=")?, at("to=")?))
}

impl Drop for Source {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Random numbers, the same for a seed.
pub struct Dice(pub u64);

impl Dice {
    pub fn roll(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// A day of the source: new rows, late ones, corrections and deletions; none from 10 to 29 June.
pub fn a_day(rows: &mut Vec<Row>, dice: &mut Dice, today: Day, minute: i64, next_id: &mut i64) {
    let mut add = |rows: &mut Vec<Row>, dice: &mut Dice, day: Day| {
        rows.push(Row {
            id: *next_id,
            day,
            amount: dice.roll(100_000) as i64,
            changed: minute,
        });
        *next_id += 1;
    };
    let Day(_, m, d) = today;
    if !(m == 6 && (10..30).contains(&d)) {
        for _ in 0..(1 + dice.roll(2)) {
            add(rows, dice, today);
        }
    }
    let ago = |dice: &mut Dice, n: u64| {
        let mut day = today;
        for _ in 0..dice.roll(n) {
            day = day.previous();
        }
        day
    };
    if dice.roll(3) == 0 {
        // days late, sometimes months
        let day = if dice.roll(4) == 0 {
            ago(dice, 200)
        } else {
            ago(dice, 5)
        };
        add(rows, dice, day);
    }
    let near = |rows: &Vec<Row>, dice: &mut Dice| {
        let n = rows.len() as u64;
        (n > 0).then(|| (n - 1 - dice.roll(n.min(if dice.0.is_multiple_of(5) { 400 } else { 8 }))) as usize)
    };
    if dice.roll(3) == 0
        && let Some(i) = near(rows, dice)
    {
        rows[i].amount += 1 + dice.roll(50) as i64;
        rows[i].changed = minute;
    }
    if dice.roll(6) == 0
        && let Some(i) = near(rows, dice)
    {
        rows.remove(i);
    }
}
