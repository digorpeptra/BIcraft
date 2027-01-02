//! The reader on databases people keep their own data in (Get data › SQLite database, issue #22):
//! `WITHOUT ROWID` tables and the frames of a `-wal` file not yet checkpointed, each checked
//! against SQLite itself (the `rusqlite` dev-dependency).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use bicraft_env::paged::Paged;
use bicraft_sqlite::{Database, Log, Value, apply_wal};
use rusqlite::types::ValueRef;

fn scratch(label: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("sqlite-user-files")
        .join(format!(
            "{}-{}-{label}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("data.db")
}

fn ours(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Integer(i),
        ValueRef::Real(r) => Value::Real(r),
        ValueRef::Text(t) => Value::Text(String::from_utf8(t.to_vec()).unwrap()),
        ValueRef::Blob(b) => Value::Blob(b.to_vec()),
    }
}

/// What SQLite returns for `sql`, as the reader's values.
fn sqlite_rows(con: &rusqlite::Connection, sql: &str) -> Vec<Vec<Value>> {
    let mut st = con.prepare(sql).unwrap();
    let n = st.column_count();
    st.query_map([], |r| Ok((0..n).map(|i| ours(r.get_ref(i).unwrap())).collect()))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// The database whose file holds `image`, read from the disk page by page, with the log beside it.
fn from_disk(
    path: &std::path::Path,
    image: &[u8],
    log: Option<Log>,
) -> Result<Database, bicraft_sqlite::Error> {
    let path = path.with_extension("image");
    std::fs::write(&path, image).unwrap();
    Database::open_paged(Paged::open(&path).unwrap(), log)
}

fn our_rows(db: &Database, table: &str) -> Vec<Vec<Value>> {
    db.rows_vec(table)
        .unwrap_or_else(|e| panic!("{table}: {e}"))
        .into_iter()
        .map(|r| r.values)
        .collect()
}

#[test]
fn without_rowid_tables_read_in_key_order() {
    let path = scratch("without-rowid");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "PRAGMA page_size = 512;
         CREATE TABLE w (a TEXT, b INTEGER, c BLOB, d REAL, e INT AS (b * 2) VIRTUAL,
                         PRIMARY KEY (b, a)) WITHOUT ROWID;
         CREATE TABLE desc_key (k INTEGER, v TEXT, PRIMARY KEY (k DESC)) WITHOUT ROWID;
         CREATE TABLE small (id TEXT PRIMARY KEY, n) WITHOUT ROWID;",
    )
    .unwrap();
    let tx = con.unchecked_transaction().unwrap();
    for i in 0..1500i64 {
        // texts long enough to spill index cells to overflow pages, every few rows
        let a = if i % 7 == 0 {
            format!("{i:04}-{}", "x".repeat((i % 900) as usize))
        } else {
            format!("t{i}")
        };
        let c = vec![(i % 251) as u8; (i % 13) as usize];
        con.execute(
            "INSERT INTO w (a, b, c, d) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![a, i % 97, c, i as f64 / 3.0],
        )
        .unwrap();
        con.execute(
            "INSERT INTO desc_key VALUES (?1, ?2)",
            rusqlite::params![i, format!("v{i}")],
        )
        .unwrap();
    }
    con.execute("INSERT INTO small VALUES ('b', 2), ('a', 1.5)", [])
        .unwrap();
    tx.commit().unwrap();

    let db = Database::open(std::fs::read(&path).unwrap()).unwrap();
    // the key columns first in the record, mapped back to declaration order; the VIRTUAL
    // generated column is not stored and reads as NULL
    let want: Vec<Vec<Value>> = sqlite_rows(&con, "SELECT a, b, c, d FROM w ORDER BY b, a")
        .into_iter()
        .map(|mut r| {
            r.push(Value::Null);
            r
        })
        .collect();
    let got = our_rows(&db, "w");
    assert_eq!(got.len(), 1500);
    assert!(got == want, "w differs from SQLite");
    assert_eq!(
        our_rows(&db, "desc_key"),
        sqlite_rows(&con, "SELECT k, v FROM desc_key ORDER BY k DESC")
    );
    assert_eq!(
        our_rows(&db, "small"),
        sqlite_rows(&con, "SELECT id, n FROM small ORDER BY id")
    );
}

#[test]
fn committed_wal_frames_are_applied() {
    let path = scratch("wal");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "PRAGMA page_size = 1024;
         PRAGMA journal_mode = WAL;
         PRAGMA wal_autocheckpoint = 0;
         CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT);",
    )
    .unwrap();
    con.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);").unwrap();
    let insert = |from: i64, to: i64| {
        let tx = con.unchecked_transaction().unwrap();
        for i in from..to {
            con.execute(
                "INSERT INTO t VALUES (?1, ?2)",
                rusqlite::params![i, format!("row {i} {}", "n".repeat(40))],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    };
    insert(1, 200);
    let first = sqlite_rows(&con, "SELECT id, name FROM t ORDER BY id");
    insert(200, 400);
    let both = sqlite_rows(&con, "SELECT id, name FROM t ORDER BY id");
    // the connection stays open: nothing is checkpointed into the database file
    let db_bytes = std::fs::read(&path).unwrap();
    let mut wal_path = path.clone().into_os_string();
    wal_path.push("-wal");
    let wal = std::fs::read(&wal_path).unwrap();
    assert!(!wal.is_empty());

    let stale = Database::open(db_bytes.clone()).unwrap();
    assert!(
        our_rows(&stale, "t").is_empty(),
        "the database file alone is stale"
    );

    let fresh = Database::open(apply_wal(&db_bytes, &wal).unwrap()).unwrap();
    let log = Log::wal(db_bytes.len() as u64, wal.clone()).unwrap();
    assert!(log.is_some());
    let paged = from_disk(&path, &db_bytes, log).unwrap();
    assert_eq!(paged.schema(), fresh.schema());
    for t in fresh.tables() {
        assert_eq!(our_rows(&paged, &t.name), our_rows(&fresh, &t.name), "{}", t.name);
    }
    assert_eq!(our_rows(&fresh, "t"), both);

    // a torn last frame: the last transaction never committed, the first one stays
    let torn = wal.get(..wal.len() - 1).unwrap();
    let older = Database::open(apply_wal(&db_bytes, torn).unwrap()).unwrap();
    assert_eq!(our_rows(&older, "t"), first);

    // hostile logs: cut anywhere or bit-flipped, the result is an error or a database, never a
    // panic
    for cut in (0..wal.len()).step_by(97) {
        if let Ok(img) = apply_wal(&db_bytes, wal.get(..cut).unwrap())
            && let Ok(db) = Database::open(img)
        {
            let _ = db.rows_vec("t");
        }
    }
    let mut flipped = wal.clone();
    for i in (0..flipped.len()).step_by(131) {
        flipped[i] ^= 0x5a;
        let _ = apply_wal(&db_bytes, &flipped).map(Database::open);
        flipped[i] ^= 0x5a;
    }
    drop(con);
}

#[test]
fn blocks_of_a_table_hold_its_rows_in_order() {
    // SQLite writes 12 MB: several blocks (blocks.rs), texts that spill to overflow pages, a
    // column added later with a default, integers stored in a REAL column
    let path = scratch("blocks");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, s TEXT, r REAL, b BLOB);
         WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 59999)
         INSERT INTO t SELECT i * 2, CASE WHEN i % 9 THEN printf('%0150d', i) END, i, x'0102' FROM n;
         UPDATE t SET s = printf('%09000d', id) WHERE id % 1000 = 0;
         ALTER TABLE t ADD COLUMN later TEXT DEFAULT 'new';
         CREATE TABLE made (v GENERATED ALWAYS AS (r * 2) VIRTUAL, r REAL);
         INSERT INTO made VALUES (7);
         ALTER TABLE made ADD COLUMN later TEXT DEFAULT 'new';
         CREATE TABLE none (a);
         CREATE TABLE kv (v REAL, k TEXT, n INTEGER, PRIMARY KEY (k, n DESC)) WITHOUT ROWID;
         INSERT INTO kv SELECT id, s, id FROM t WHERE s IS NOT NULL;
         ALTER TABLE kv ADD COLUMN later TEXT DEFAULT 'new';
         CREATE TABLE no_rows (k TEXT PRIMARY KEY) WITHOUT ROWID;",
    )
    .unwrap();
    drop(con);
    let db = Database::open_path(&path).unwrap();
    // a WITHOUT ROWID table too, whose interior pages hold rows of their own
    let paged = Database::open_paged(Paged::open(&path).unwrap(), None).unwrap();
    for (db, table, rows) in [
        (&db, "t", 60_000),
        (&db, "kv", 53_347),
        (&paged, "t", 60_000),
        (&paged, "kv", 53_347),
    ] {
        let blocks = db.blocks(table).unwrap().unwrap();
        assert!(blocks.len() >= 3, "{table}: {}", blocks.len());
        // the blocks read by several threads at once
        let read = |i: usize| -> Vec<Vec<Value>> {
            let mut rows = Vec::new();
            blocks
                .read(i, |row| {
                    rows.push(row.iter().map(bicraft_sqlite::ValueRef::to_value).collect());
                    true
                })
                .unwrap();
            rows
        };
        let read = &read;
        let parts: Vec<Vec<Vec<Value>>> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..blocks.len()).map(|i| s.spawn(move || read(i))).collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        let want: Vec<Vec<Value>> = db.rows(table).unwrap().map(|r| r.unwrap().values).collect();
        assert_eq!(want.len(), rows, "{table}");
        assert!(parts.concat() == want, "{table}");
    }
    // a column the file does not store before others: a whole number of a REAL column, a default
    let made = db.blocks("made").unwrap().unwrap();
    let mut row = Vec::new();
    made.read(0, |r| {
        row.extend(r.iter().map(bicraft_sqlite::ValueRef::to_value));
        true
    })
    .unwrap();
    assert_eq!(row[1..], [Value::Real(7.0), Value::Text("new".into())]);
    // a block stops where its reader says, an empty table has one block without rows
    let mut seen = 0;
    let fresh = db.blocks("t").unwrap().unwrap();
    fresh
        .read(0, |_| {
            seen += 1;
            seen < 5
        })
        .unwrap();
    assert_eq!(seen, 5);
    for none in ["none", "no_rows"] {
        let none = db.blocks(none).unwrap().unwrap();
        none.read(0, |_| panic!("a row")).unwrap();
    }
}

#[test]
fn a_hot_rollback_journal_is_undone() {
    // a transaction larger than SQLite's page cache writes pages of the database before it commits;
    // the files as they are then are what a crash leaves
    let path = scratch("journal");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "PRAGMA page_size = 1024; PRAGMA cache_size = 5;
         CREATE TABLE t (id INTEGER PRIMARY KEY, s TEXT);
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 800)
         INSERT INTO t SELECT i, printf('%0100d', i) FROM n;",
    )
    .unwrap();
    let before = sqlite_rows(&con, "SELECT * FROM t");
    let journal = path.with_file_name("data.db-journal");
    con.execute_batch("BEGIN; UPDATE t SET s = 'changed'; INSERT INTO t SELECT id + 5000, 'added' FROM t;")
        .unwrap();
    let (image, log) = (std::fs::read(&path).unwrap(), std::fs::read(&journal).unwrap());
    con.execute_batch("ROLLBACK").unwrap();
    let rows = |image: Vec<u8>| -> Result<Vec<Vec<Value>>, bicraft_sqlite::Error> {
        let rows = Database::open(image)?.rows_vec("t")?;
        Ok(rows.into_iter().map(|r| r.values).collect())
    };
    let undo = |log: &[u8]| bicraft_sqlite::apply_journal(&image, log);
    // as it lies on disk the file holds changes nothing committed
    assert!(rows(image.clone()).map_or(true, |r| r != before));
    assert_eq!(rows(undo(&log).unwrap().unwrap()).unwrap(), before);
    let of_disk = |log: &[u8]| {
        let log = Log::journal(image.len() as u64, log.to_vec())?;
        let rows = from_disk(&path, &image, log)?.rows_vec("t")?;
        Ok::<_, bicraft_sqlite::Error>(rows.into_iter().map(|r| r.values).collect::<Vec<_>>())
    };
    assert_eq!(of_disk(&log).unwrap(), before);
    // no journal, one emptied or zeroed when its transaction ended: nothing to undo
    let mut zeroed = log.clone();
    zeroed[..28].fill(0);
    for none in [&[][..], &zeroed, &log[..20]] {
        assert_eq!(undo(none).unwrap(), None);
    }
    // cut at every length, and with bytes changed: an image or an error, never a panic
    for cut in (0..log.len()).step_by(97) {
        let _ = undo(&log[..cut]);
        let mut bad = log.clone();
        bad[cut] ^= 0x5a;
        let _ = undo(&bad).map(|o| o.map(rows));
    }
    let mut sizes = log.clone();
    sizes[24..28].copy_from_slice(&7u32.to_be_bytes());
    assert!(undo(&sizes).is_err());
}

#[test]
fn full_text_tables_read_as_the_rows_they_hold() {
    let path = scratch("full-text");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "CREATE VIRTUAL TABLE five USING fts5(title, body UNINDEXED, tokenize = 'porter ascii');
         INSERT INTO five VALUES ('hello', 'world'), (NULL, 3), ('é', '');
         DELETE FROM five WHERE rowid = 2;
         CREATE VIRTUAL TABLE four USING fts4(subject, \"to\" TEXT, notindexed=subject);
         INSERT INTO four VALUES ('a', 'b');
         CREATE VIRTUAL TABLE outside USING fts5(x, content='');
         CREATE VIRTUAL TABLE elsewhere USING fts5(title, content='five');",
    )
    .unwrap();
    let db = Database::open_path(&path).unwrap();
    for t in ["five", "four"] {
        assert_eq!(
            our_rows(&db, t),
            sqlite_rows(&con, &format!("SELECT * FROM {t}")),
            "{t}"
        );
    }
    assert_eq!(db.column_names("four").unwrap(), ["subject", "to"]);
    // rows kept elsewhere, or nowhere
    for t in ["outside", "elsewhere"] {
        assert!(
            matches!(db.rows(t), Err(bicraft_sqlite::Error::Unsupported(_))),
            "{t}"
        );
    }
}
