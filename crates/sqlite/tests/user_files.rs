//! The reader on databases people keep their own data in (Get data › SQLite database, issue #22):
//! `WITHOUT ROWID` tables and the frames of a `-wal` file not yet checkpointed, each checked
//! against SQLite itself (the `rusqlite` dev-dependency).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use bicraft_sqlite::{Database, Value, apply_wal};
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
