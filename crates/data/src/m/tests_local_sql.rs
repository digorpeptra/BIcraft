//! BIcraft's SQL subset over local database files (`m::local_sql`), checked against the engines
//! themselves: every SQLite statement is also run by SQLite (the `rusqlite` dev-dependency) and
//! must give the same column names, storage classes and values; every DuckDB statement has the
//! answer DuckDB 1.5.6 gave on the same file recorded next to it
//! (`crates/duckdb/tests/fixtures/localsql-answers.json`: each row as DuckDB's `-json` mode
//! printed it, one object per row with the columns in order).

use super::eval::Interp;
use super::local_sql::exec::Rel;
use super::local_sql::val::{Val, duck_text, parse_date, parse_decimal, parse_timestamp};
use super::value::Flow;
use super::{evaluate_with, navigate, sources};
use crate::{CellValue, SourceOptions};

fn message(f: &Flow) -> String {
    match f {
        Flow::Err(e) => format!("{}: {}", e.reason, e.message),
        Flow::Fatal(e) => e.to_string(),
    }
}

fn opts(dir: &crate::tempdir::TempDir) -> SourceOptions {
    SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    }
}

/// `actual = expected` is true.
fn eq(opts: &SourceOptions, actual: &str, expected: &str) {
    let e = format!("#table({{\"OK\"}}, {{{{({actual}) = ({expected})}}}})");
    let got = super::load_m_with(&e, opts)
        .map(|t| t.columns()[0].values.clone())
        .map_err(|e| e.to_string());
    assert_eq!(got, Ok(vec![CellValue::Bool(true)]), "{actual} = {expected}");
}

/// The error an M expression stops with.
fn fails(opts: &SourceOptions, m: &str) -> String {
    match super::load_m_with(m, opts) {
        Ok(t) => panic!("{m} gave {} rows", t.row_count()),
        Err(e) => e.to_string(),
    }
}

/// Checks that `m` gives by columns the table it gives by rows, or its error.
fn as_by_rows(o: &SourceOptions, m: &str) {
    let show = |fast: bool| format!("{:?}", evaluate_with(m, o, fast));
    assert_eq!(show(true), show(false), "{m}");
}

/// The statements over one table without a sort, a group or a limit are run row by row into
/// columns; those, like every other, give the table their rows make, or its error, and so do the
/// views made of them.
#[test]
fn statements_and_views_by_column_are_their_rows() {
    let (_dir, o, path) = sqlite_setup("mq-localsql-by-column");
    let c = sources::text_literal(&navigate::sqlite_connection(path.to_str().unwrap()));
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(
        "WITH RECURSIVE r(i) AS (SELECT 100 UNION ALL SELECT i + 1 FROM r WHERE i < 400)
         INSERT INTO people SELECT i, 'P' || (i % 9), i % 5, NULL, i / 7.0, i, CASE i % 3 WHEN 0 THEN i
             WHEN 1 THEN i / 2.0 END, i % 2 FROM r;
         UPDATE people SET misc = 3 WHERE id = 5;",
    )
    .unwrap();
    let rowwise = [
        "SELECT * FROM people",
        "SELECT p.*, misc AS again FROM people p WHERE age > 2 OR city IS NULL",
        "SELECT id * 2, upper(name) AS n, age, misc, price + 0.5 AS more FROM people WHERE score < 20",
        "SELECT CASE WHEN id < 5 THEN 'x' ELSE id END AS mixed, NULL AS nothing, 9007199254740993 AS big \
         FROM people",
        "SELECT name FROM people WHERE id < 0",
        "SELECT id, city FROM people WHERE name COLLATE NOCASE >= 'p3' OR city = 'paris' COLLATE NOCASE",
    ];
    let others = [
        "SELECT id FROM people WHERE id = (SELECT max(id) FROM people)",
        "SELECT id, row_number() OVER (ORDER BY id) AS r FROM people",
        "SELECT DISTINCT age FROM people",
        "SELECT id FROM people LIMIT 3",
        "SELECT id FROM people UNION ALL SELECT id FROM orders",
        "SELECT id FROM people EXCEPT SELECT id FROM orders",
        "SELECT group_concat(name) AS names FROM people",
        "SELECT id, missing FROM people",
        "SELECT id, id FROM people",
    ];
    for (i, sql) in rowwise.iter().chain(&others).chain(SQLITE_QUERIES).enumerate() {
        if i < rowwise.len() + others.len() {
            let mut interp = Interp::new(&o, Vec::new());
            let streams = super::lib::odbc::sql_streams(&mut interp, path.to_str().unwrap(), sql);
            assert_eq!(streams, i < rowwise.len(), "{sql}");
        }
        as_by_rows(&o, &format!("Odbc.Query({c}, {})", sources::text_literal(sql)));
        if con.execute(&format!("CREATE VIEW w{i} AS {sql}"), []).is_ok() {
            as_by_rows(
                &o,
                &format!("Odbc.DataSource({c}, []){{[Name = \"w{i}\"]}}[Data]"),
            );
        }
    }
    con.execute_batch("CREATE VIEW renamed(a, b) AS SELECT id, name || '!' FROM people WHERE id > 3")
        .unwrap();
    as_by_rows(
        &o,
        &format!("Odbc.DataSource({c}, []){{[Name = \"renamed\"]}}[Data]"),
    );
    // the caps are the rows', but that a cell read into a column is not a step
    for (rows, steps) in [(20, u64::MAX), (usize::MAX, 100)] {
        let mut o = o.clone();
        (o.limits.max_rows, o.limits.max_steps) = (rows, steps);
        as_by_rows(&o, &format!("Odbc.Query({c}, \"SELECT id FROM people\")"));
    }

    let (_dir, o, path) = duck_setup("mq-localsql-by-column-duckdb");
    let c = sources::text_literal(&navigate::duckdb_connection(path.to_str().unwrap()));
    let streams = |sql: &str| {
        let mut interp = Interp::new(&o, Vec::new());
        super::lib::duckdb::sql_streams(&mut interp, path.to_str().unwrap(), sql)
    };
    let mut streamed = 0;
    for a in duck_answers() {
        let sql = a["sql"].as_str().unwrap();
        // the statement, and without its sort, which reads the table first
        let unsorted = sql.rsplit_once(" ORDER BY ").filter(|(_, by)| !by.contains(')'));
        for sql in std::iter::once(sql).chain(unsorted.map(|(q, _)| q)) {
            streamed += usize::from(streams(sql));
            as_by_rows(&o, &format!("Odbc.Query({c}, {})", sources::text_literal(sql)));
        }
    }
    assert!(streamed > 60, "{streamed} statements run row by row");
    for (sql, by_row) in [
        ("SELECT * EXCLUDE (note, placed) FROM orders", true),
        (
            "SELECT o.* EXCLUDE note, id + 1 AS next FROM orders o WHERE id < 12",
            true,
        ),
        ("SELECT id, seen - born AS lived FROM people", true),
        (
            "SELECT id, row_number() OVER (ORDER BY id) AS n FROM people QUALIFY n = 1",
            false,
        ),
        ("SELECT id FROM people UNION SELECT id FROM orders", false),
    ] {
        assert_eq!(streams(sql), by_row, "{sql}");
        as_by_rows(&o, &format!("Odbc.Query({c}, {})", sources::text_literal(sql)));
    }
    // a time keeps its microseconds in the query's columns, which the model's then drop
    let sql = "SELECT id, seen + INTERVAL (id) MICROSECOND AS at FROM people WHERE seen IS NOT NULL";
    assert!(streams(sql));
    let m = format!(
        "Table.AddColumn(Odbc.Query({c}, {}), \"us\", each Number.Round(Duration.TotalSeconds([at] - \
         DateTime.From(Date.From([at]))) * 1000000) - [id], Int64.Type)",
        sources::text_literal(sql)
    );
    as_by_rows(&o, &m);
    let t = evaluate_with(&m, &o, true).unwrap();
    let us = &t.column("us").unwrap().values;
    assert!(us.len() > 1, "{us:?}");
    assert!(
        us.iter()
            .all(|v| matches!(v, CellValue::Int(n) if n % 1_000 == 0)),
        "{us:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// SQLite

const SQLITE_DB: &str = "
    CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT, age INT, city VARCHAR(20),
                         score REAL, price NUMERIC(9, 2), misc, flag BOOLEAN);
    INSERT INTO people VALUES (1, 'Ann', 36, 'Paris', 2.5, 12.5, 7, 1);
    INSERT INTO people VALUES (2, 'bob', NULL, 'Lyon', 3, '0.99', 'x', 0);
    INSERT INTO people VALUES (3, 'Ćao', '7', NULL, NULL, NULL, 2.5, NULL);
    INSERT INTO people VALUES (4, 'Dee', 52, 'Paris', -1.25, 100, NULL, 1);
    INSERT INTO people VALUES (5, 'éva', 18, 'lyon', 0.1, 3.33, x'01ff', 0);
    INSERT INTO people VALUES (6, NULL, 36, 'Nice', 1e10, -7.05, '10', 1);
    CREATE TABLE orders (id INTEGER, person INT, amount REAL, qty INTEGER, note TEXT);
    INSERT INTO orders VALUES (10, 1, 9.99, 2, 'first'), (11, 1, 100, 1, NULL),
        (12, 2, 0.5, 10, 'bulk'), (13, 4, 25.25, 3, 'x%y_z'), (14, 9, 1, 1, 'orphan'),
        (15, NULL, NULL, NULL, NULL);
    CREATE TABLE big (n INTEGER);
    INSERT INTO big VALUES (9223372036854775807), (1);
    CREATE VIEW adults AS SELECT id, name AS who FROM people WHERE age >= 18;
    CREATE VIEW per_city (c, n) AS SELECT city, count(*) FROM people GROUP BY city;
    CREATE VIEW nested AS SELECT who FROM adults WHERE who LIKE '%e%';
    CREATE VIEW lines AS SELECT o.id, p.name, o.amount * o.qty AS line
        FROM orders o LEFT JOIN people p ON p.id = o.person;
    CREATE VIEW ranked AS SELECT id, row_number() OVER (ORDER BY id) AS r FROM people;
    CREATE VIEW loop_a AS SELECT * FROM loop_b;
    CREATE VIEW loop_b AS SELECT * FROM people;
    CREATE TABLE coll (id INTEGER, a TEXT COLLATE NOCASE, r TEXT COLLATE RTRIM, b TEXT, n INT);
    INSERT INTO coll VALUES (1, 'ann', 'x', 'ann', 1), (2, 'Ann', 'x  ', 'Ann', 2), (3, 'Bob', 'X', 'ann ', 4),
        (4, 'bob', ' x', 'É', 8), (5, 'Éva', 'x ', 'é', 16), (6, NULL, NULL, NULL, 32), (7, 'ANN', 'y', 'ann', 64);
    CREATE VIEW named AS SELECT id, a AS who FROM coll;
";

/// Statements BIcraft runs over a SQLite file; each must give what SQLite gives.
const SQLITE_QUERIES: &[&str] = &[
    "SELECT * FROM people ORDER BY id",
    "SELECT id, name AS who, age FROM people WHERE age > 18 ORDER BY id",
    "SELECT p.* FROM people AS p WHERE p.city = 'Paris' ORDER BY p.id DESC",
    "SELECT DISTINCT city FROM people ORDER BY city",
    "SELECT DISTINCT city FROM people ORDER BY city DESC",
    "SELECT age FROM people ORDER BY age",
    "SELECT p.name, o.id FROM people p, orders o WHERE o.person = p.id ORDER BY o.id",
    "SELECT a.id, b.id AS other FROM people a CROSS JOIN people b WHERE a.id < b.id ORDER BY 1, 2",
    "SELECT a.id, b.id AS other, o.id AS o FROM people a, people b LEFT JOIN orders o ON o.person = b.id ORDER BY 1, 2, 3",
    "SELECT id, iif(age > 18, 'adult', 'other') AS k, iif(score, 1, NULL) AS s FROM people ORDER BY id",
    "SELECT age FROM people ORDER BY age DESC",
    "SELECT id FROM people ORDER BY age NULLS LAST, id",
    "SELECT p.name, o.id AS o, o.person FROM people p RIGHT JOIN orders o ON o.person = p.id AND p.age > 18",
    "SELECT p.name, o.id AS o FROM people p FULL OUTER JOIN orders o ON o.person = p.id",
    "SELECT * FROM people p FULL JOIN (SELECT id, person FROM orders) o USING (id)",
    "SELECT id, name, o.id AS oid, o.person FROM people p RIGHT OUTER JOIN orders o USING (id) WHERE id > 2",
    "SELECT * FROM (SELECT 1 AS a, 2 AS b UNION SELECT 3, 4) x RIGHT JOIN (SELECT 2 AS b, 9 AS c UNION SELECT 5, 8) y USING (b) FULL JOIN (SELECT 5 AS b, 7 AS d UNION SELECT 6, 0) z USING (b)",
    "SELECT * FROM (SELECT 1 AS a, 2 AS b UNION SELECT 3, 4) x NATURAL JOIN (SELECT 2 AS b, 9 AS c, 1 AS a UNION SELECT 4, 8, 0) y",
    "SELECT * FROM (SELECT 1 AS a, 2 AS b UNION SELECT 3, 4) NATURAL LEFT JOIN (SELECT 2 AS b, 9 AS c)",
    "SELECT * FROM (SELECT 1 AS a, 2 AS b UNION SELECT 3, 4) NATURAL FULL OUTER JOIN (SELECT 2 AS b, 9 AS c UNION SELECT 7, 7)",
    "SELECT * FROM (SELECT 1 AS a UNION SELECT 3) NATURAL JOIN (SELECT 2 AS b UNION SELECT 4)",
    "SELECT a.id, b.id AS other FROM people a LEFT JOIN orders o ON o.person = a.id RIGHT JOIN people b ON b.id = o.id + 1",
    "SELECT id, sum(id) OVER w AS s, rank() OVER w AS r FROM people WINDOW w AS (PARTITION BY city ORDER BY age) ORDER BY id",
    "SELECT id, sum(id) OVER (w ORDER BY id DESC) AS s, count(*) OVER w AS n FROM people WINDOW w AS (PARTITION BY city), v AS (w ORDER BY id) ORDER BY rank() OVER v, id",
    "SELECT id, last_value(id) OVER (w ROWS BETWEEN 1 PRECEDING AND 1 FOLLOWING) AS s FROM people WINDOW w AS (ORDER BY id) ORDER BY id",
    "SELECT (SELECT max(n) FROM (SELECT count(*) OVER w AS n FROM orders WINDOW w AS (ORDER BY id))) AS m, sum(id) OVER w AS s FROM people WINDOW w AS (ORDER BY id DESC) ORDER BY s",
    "SELECT id, sum(id) OVER (ORDER BY city ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING EXCLUDE CURRENT ROW) AS a, sum(id) OVER (ORDER BY city ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING EXCLUDE GROUP) AS b, sum(id) OVER (ORDER BY city ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING EXCLUDE TIES) AS c FROM people ORDER BY id",
    "SELECT id, group_concat(id, '-') OVER (ORDER BY city, id ROWS UNBOUNDED PRECEDING EXCLUDE CURRENT ROW) AS a, first_value(id) OVER (ORDER BY city ROWS BETWEEN 1 PRECEDING AND 2 FOLLOWING EXCLUDE GROUP) AS b, last_value(id) OVER (ORDER BY city RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW EXCLUDE TIES) AS c, min(id) OVER (ORDER BY id ROWS 2 PRECEDING EXCLUDE NO OTHERS) AS d FROM people ORDER BY id",
    "SELECT id, sum(id) OVER (ORDER BY city GROUPS 1 PRECEDING) AS a, count(*) OVER (ORDER BY city GROUPS BETWEEN 1 FOLLOWING AND 2 FOLLOWING) AS b, count(*) OVER (ORDER BY city GROUPS BETWEEN 3 PRECEDING AND 2 PRECEDING) AS c, max(id) OVER (ORDER BY city GROUPS BETWEEN CURRENT ROW AND 1 FOLLOWING EXCLUDE TIES) AS d, count(*) OVER (ORDER BY city GROUPS BETWEEN UNBOUNDED PRECEDING AND 0 PRECEDING) AS e FROM people ORDER BY id",
    "SELECT id FROM people ORDER BY age DESC NULLS FIRST, id",
    "SELECT id, age FROM people ORDER BY 2 DESC, 1 LIMIT 3 OFFSET 1",
    "SELECT id FROM people ORDER BY id LIMIT -1 OFFSET 4",
    "SELECT id FROM people ORDER BY id LIMIT 1, 2",
    "SELECT id FROM people ORDER BY id LIMIT 4, -1",
    "SELECT id, julianday('2024-01-05 10:00:00.250', '+' || id || ' days') AS j, unixepoch('1969-12-31 23:59:59', '-1 hour') AS u, unixepoch(1.5) IS NULL AS n FROM people WHERE id < 1 ORDER BY id",
    "SELECT julianday('2024-01-05') AS a, julianday('2024-01-05 18:30:15.125') AS b, julianday('1500-02-28', 'start of month') AS c, julianday('nope') AS d, julianday(NULL) AS e, julianday('12:00') - julianday('06:00') AS f",
    "SELECT unixepoch('2024-01-05 18:30:15.9') AS a, unixepoch('1969-12-31 23:59:58.5') AS b, unixepoch('nope') AS c, unixepoch(86400, 'unixepoch', '+1 day') AS d",
    "SELECT total(age) AS a, total(score) AS b, total(city) AS c, total(NULL) AS d, total(id) FILTER (WHERE id > 99) AS e, total(DISTINCT age) AS f FROM people",
    "SELECT total(n) AS t, typeof(total(n)) AS k FROM big",
    "SELECT city, total(age) AS t, typeof(total(age)) AS k FROM people GROUP BY city ORDER BY total(age), city",
    "SELECT id, total(age) OVER (ORDER BY id ROWS 1 PRECEDING) AS t FROM people ORDER BY id",
    "SELECT printf('%d|%5d|%-5d|%05d|%+d|% d|%,d|%i', 42, 42, 42, -42, 42, 42, 1234567, '12abc') AS a, format('%s-%s', name, age) AS b, printf('%.2f|%8.3f|%-8.1f|%08.2f|%f', score, price, score, -3.14159, age) AS c, printf('%5s|%-5s|%.2s|', 'ab', 'ab', 'abcdef') AS d, printf('%x|%X|%4x|%%', 255, 255, 10) AS e, printf('%d %s', 1) AS f, printf(NULL, 1) AS g FROM people WHERE id IN (1, 2, 4) ORDER BY id",
    "SELECT printf('%.2f', 2.675) AS a, printf('%.0f', 0.5) AS b, printf('%.0f', 2.5) AS c, printf('%.1f', -0.04) AS d, printf('%.3f', 1e15) AS e, printf('%.2f', 999.995) AS f, printf('%d', 3.99) AS g, printf('%d', -3.99) AS h, printf('%.10f', 0.1) AS i, printf('%.2f', 'x') AS j, printf('%.2f', 1234567.891) AS k, printf('%.20f', 0.1) AS l, printf('%d', 1e300) AS m, printf('%,d', -1234) AS n, printf('%+.1f', 2) AS o, printf('%x', -1) AS p, printf('%.3f', 0.0005) AS q, printf('%.2f', 1e-9) AS r, printf('%.1f', 0.05) AS s, printf('%.1f', 1e22) AS t",
    "SELECT id, note LIKE '%!%%' ESCAPE '!' AS p, note NOT LIKE '%y!_z' ESCAPE '!' AS u, 'aB' LIKE 'A!b' ESCAPE '!' AS a, 'a!' LIKE 'a!!' ESCAPE '!' AS b, 'a' LIKE 'a!' ESCAPE '!' AS c, 'ab' LIKE 'a!' ESCAPE '!' AS d, 'xb' LIKE 'x%' ESCAPE 'X' AS e FROM orders ORDER BY id",
    "WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM t WHERE n < 5) SELECT * FROM t",
    "WITH t(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM t LIMIT 3, 4) SELECT n, n * 2 AS d FROM t",
    "WITH RECURSIVE t(a, b) AS (SELECT 0, 1 UNION SELECT (a + 1) % 4, 1.0 FROM t) SELECT * FROM t ORDER BY a",
    "WITH RECURSIVE m(id, top, lvl) AS (SELECT id, name, 0 FROM people WHERE id < 3 UNION ALL SELECT p.id, m.top, lvl + 1 FROM people p JOIN m ON p.id = m.id + 2) SELECT * FROM m ORDER BY lvl, id",
    "WITH RECURSIVE m(id, lvl) AS (SELECT id, 0 FROM people WHERE id > 99 UNION ALL SELECT id, lvl + 1 FROM m), n AS (SELECT count(*) AS c FROM m) SELECT * FROM n",
    "WITH RECURSIVE d(x) AS (SELECT '2024-01-30' UNION ALL SELECT date(x, '+1 day') FROM d WHERE x < '2024-02-02') SELECT d.x, count(p.id) AS n FROM d LEFT JOIN people p ON p.id = strftime('%d', d.x) + 0 GROUP BY d.x ORDER BY 1",
    "WITH RECURSIVE w(s) AS (SELECT 'ab' COLLATE NOCASE UNION SELECT upper(s) FROM w) SELECT * FROM w",
    "SELECT id, (WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM t WHERE n < 4) SELECT sum(n) FROM t WHERE n <= people.id) AS s FROM people ORDER BY id",
    "WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT 7 UNION ALL SELECT n + 1 FROM t WHERE n < 9 AND n <> 3) SELECT * FROM t ORDER BY n",
    "SELECT id FROM people ORDER BY id LIMIT 2",
    "SELECT o.id AS oid, p.name FROM orders o JOIN people p ON p.id = o.person ORDER BY o.id",
    "SELECT o.id AS oid, p.name FROM orders o LEFT JOIN people p ON p.id = o.person ORDER BY o.id",
    "SELECT o.id, p.name, q.id FROM orders o INNER JOIN people p ON p.id = o.person \
     LEFT OUTER JOIN orders q ON q.person = p.id AND q.id <> o.id ORDER BY 1, 3",
    "SELECT id FROM people WHERE city IN ('Paris', 'Nice') ORDER BY id",
    "SELECT id FROM people WHERE city NOT IN ('Paris', 'Nice') ORDER BY id",
    "SELECT id FROM people WHERE age BETWEEN 18 AND 40 ORDER BY id",
    "SELECT id FROM people WHERE age NOT BETWEEN 18 AND 40 ORDER BY id",
    "SELECT id FROM people WHERE name LIKE 'a%' OR name LIKE 'É%' ORDER BY id",
    "SELECT id FROM people WHERE name NOT LIKE '_o_' ORDER BY id",
    "SELECT id FROM orders WHERE note LIKE '%y_z' ORDER BY id",
    "SELECT id FROM people WHERE city IS NULL OR age IS NULL ORDER BY id",
    "SELECT id FROM people WHERE NOT flag ORDER BY id",
    "SELECT id FROM people WHERE flag AND (age > 30 OR city = 'Nice') ORDER BY id",
    // affinities: a text literal against a numeric column, and the reverse
    "SELECT id FROM people WHERE age = '36' ORDER BY id",
    "SELECT id FROM people WHERE age < '10' ORDER BY id",
    "SELECT id FROM people WHERE name = 36 ORDER BY id",
    "SELECT id FROM people WHERE price > '3' ORDER BY id",
    "SELECT id FROM people WHERE misc > 5 ORDER BY id",
    "SELECT id FROM people WHERE misc = '10' ORDER BY id",
    "SELECT id FROM people WHERE misc = 10 ORDER BY id",
    "SELECT id FROM people WHERE city > 1 ORDER BY id",
    "SELECT id, age + 1 AS a1, age * 2 AS a2, age / 4 AS a3, age % 5 AS a4, -age AS a5 \
     FROM people ORDER BY id",
    "SELECT id, score * 2 AS s2, score + age AS s3, score / 2 AS s4, price * 2 AS p2 \
     FROM people ORDER BY id",
    "SELECT 7 / 2 AS a, 7.0 / 2 AS b, 1 / 0 AS c, 5 % 0 AS d, -7 % 3 AS e, 7 % -3 AS f, \
     '3' + 4 AS g, 'abc' + 1 AS h, 2 + 3 * 4 - 1 AS i, 10 - 2 - 3 AS j, '1.5' * 2 AS k, \
     ' 12 ' + 0 AS l",
    "SELECT n + 1 AS a, n * 2 AS b, -n AS c, n - 1 AS d FROM big ORDER BY n",
    "SELECT id, name || '-' || city AS nc, name || id AS ni, city || NULL AS cn, \
     id || 'x' AS ix, 'a' || 1 + 2 AS l FROM people ORDER BY id",
    "SELECT id, lower(name) AS l, upper(name) AS u, length(name) AS n, length(age) AS na, \
     length(id + 0.5 > 2) AS nb FROM people ORDER BY id",
    "SELECT id, substr(name, 2) AS a, substr(name, 0, 2) AS b, substr(name, -2, 2) AS c, \
     substring(name, 2, -1) AS d, substr(name, -10, 3) AS e, substr(name, 10) AS f \
     FROM people ORDER BY id",
    "SELECT id, coalesce(city, name, 'none') AS c, ifnull(age, 0) AS a, \
     nullif(city, 'Paris') AS n, coalesce(age, price) AS ap FROM people ORDER BY id",
    "SELECT id, abs(score) AS a, abs(age - 40) AS c, round(score) AS d, round(score, 1) AS e, \
     round(price, 1) AS f, round(age) AS g FROM people ORDER BY id",
    "SELECT round(2.5) AS a, round(-2.5) AS b, round(1.005, 2) AS c, round(2.675, 2) AS f, \
     round(-0.5) AS g, abs(-3) AS h, abs('x') AS i, abs(NULL) AS j",
    "SELECT id, CASE WHEN age >= 18 THEN 'adult' WHEN age IS NULL THEN 'unknown' \
     ELSE 'child' END AS kind, CASE city WHEN 'Paris' THEN 1 WHEN 'Lyon' THEN 2 END AS code \
     FROM people ORDER BY id",
    "SELECT id, CAST(age AS TEXT) AS a, CAST(score AS INTEGER) AS b, CAST(age AS REAL) AS c, \
     CAST(name AS INTEGER) AS d, CAST(misc AS NUMERIC) AS e, CAST(flag AS VARCHAR(3)) AS f \
     FROM people WHERE id < 6 ORDER BY id",
    "SELECT CAST('12abc' AS INTEGER) AS a, CAST('1e3' AS REAL) AS b, CAST('3.0' AS NUMERIC) AS c, \
     CAST(' 7 ' AS INT) AS d, CAST('x' AS NUMERIC) AS e, CAST(3.9 AS INTEGER) AS f, \
     CAST(-3.9 AS INTEGER) AS g, CAST(12 AS TEXT) AS h, CAST('ab' AS BLOB) AS i",
    "SELECT count(*) AS n, count(age) AS na, sum(age) AS sa, avg(age) AS aa, min(name) AS mn, \
     max(name) AS mx, sum(score) AS ss, avg(score) AS sc, min(misc) AS lo, max(misc) AS hi \
     FROM people",
    "SELECT city, count(*) AS n, sum(age) AS s FROM people GROUP BY city ORDER BY city",
    "SELECT city AS c, count(*) AS n FROM people GROUP BY c HAVING count(*) > 1 ORDER BY c",
    "SELECT flag, avg(score) AS a FROM people GROUP BY 1 ORDER BY 1",
    "SELECT count(*) AS n, sum(age) AS s, max(age) AS m, avg(age) AS a FROM people WHERE id > 100",
    "SELECT p.name, count(o.id) AS n, sum(o.amount) AS total FROM people p \
     LEFT JOIN orders o ON o.person = p.id GROUP BY p.name ORDER BY total DESC, p.name",
    "SELECT upper(city) AS c, min(age) AS lo FROM people GROUP BY upper(city) ORDER BY c",
    "SELECT sum(n) AS s FROM big WHERE n < 5",
    "SELECT id FROM people UNION ALL SELECT id FROM orders ORDER BY id DESC LIMIT 5",
    "SELECT name AS n FROM people WHERE id < 3 UNION ALL SELECT note FROM orders \
     WHERE id > 13 ORDER BY 1",
    "SELECT 1 AS x UNION ALL SELECT 2.5 UNION ALL SELECT 'a' ORDER BY x",
    "SELECT * FROM adults ORDER BY id",
    "SELECT * FROM per_city ORDER BY c",
    "SELECT * FROM nested ORDER BY who",
    "SELECT * FROM lines ORDER BY id",
    "SELECT * FROM loop_a WHERE id = 2",
    "SELECT a.who, l.line FROM adults a JOIN lines l ON l.name = a.who ORDER BY 1, 2",
    "SELECT 1 + 1 AS two, 'x' AS s, NULL AS n, CAST('ab' AS BLOB) AS b",
    "SELECT id, age > 30 AS old, city = 'Paris' AND flag AS pa, NOT flag AS nf, \
     age IS NOT NULL AS known FROM people ORDER BY id",
    "SELECT id, 2 IN (1, NULL) AS a, age IN (36, NULL) AS b, age NOT IN (7, 18) AS c, \
     age IN () AS d FROM people ORDER BY id",
    // names: a column keeps its declared name, an expression is named by its text
    "SELECT (age), p.NAME, age+1, upper( name ), 2*3, \"city\" FROM people p ORDER BY id",
    "SELECT [id], `name` FROM people WHERE id = 1",
    "SELECT city, count(*), sum( age ), max(age)+1, COUNT(age) FROM people GROUP BY city ORDER BY city",
    "SELECT CAST(age AS TEXT), CASE WHEN age > 1 THEN 1 END, row_number() OVER (ORDER BY id), \
     (SELECT 1 ), age /* c */ + 1, -age, 'x', NULL, age IN (1, 2) FROM people ORDER BY id",
    "SELECT * FROM (SELECT id + 1, upper(name) FROM people) ORDER BY 1",
    // subqueries: values, IN, EXISTS, in FROM; correlated or not
    "SELECT id, (SELECT count(*) FROM orders o WHERE o.person = p.id) AS n FROM people p ORDER BY id",
    "SELECT id, (SELECT max(amount) FROM orders) AS m FROM people ORDER BY id",
    "SELECT (SELECT name FROM people ORDER BY id DESC) AS last_name, \
     (SELECT name FROM people WHERE id > 100) AS none",
    "SELECT id FROM people WHERE id IN (SELECT person FROM orders) ORDER BY id",
    "SELECT id FROM people WHERE id NOT IN (SELECT person FROM orders) ORDER BY id",
    "SELECT id FROM people WHERE id NOT IN (SELECT person FROM orders WHERE person IS NOT NULL) \
     ORDER BY id",
    "SELECT id, age IN (SELECT age FROM people WHERE id > 5) AS a, \
     NULL IN (SELECT age FROM people WHERE id > 100) AS b, NULL IN (SELECT 1) AS c FROM people \
     ORDER BY id",
    "SELECT id FROM people p WHERE EXISTS (SELECT 1 FROM orders o WHERE o.person = p.id) ORDER BY id",
    "SELECT id FROM people p WHERE NOT EXISTS (SELECT 1 FROM orders o WHERE o.person = p.id) \
     ORDER BY id",
    "SELECT s.city, s.n FROM (SELECT city, count(*) AS n FROM people GROUP BY city) AS s \
     WHERE s.n > 1",
    "SELECT * FROM (SELECT id, age + 1 AS a FROM people) t JOIN (SELECT person, sum(qty) AS q \
     FROM orders GROUP BY person) u ON u.person = t.id ORDER BY t.id",
    // a subquery's column keeps its affinity; a literal's has none
    "SELECT id, (SELECT misc FROM people WHERE id = 6) = 10 AS a, age = (SELECT '36') AS b, \
     (SELECT age FROM people WHERE id = 1) = '36' AS c FROM people ORDER BY id",
    "SELECT id FROM people WHERE age IN (SELECT '36') ORDER BY id",
    "SELECT id FROM people p WHERE EXISTS (SELECT 1 FROM orders o WHERE o.person = p.id \
     AND o.qty > (SELECT min(qty) FROM orders o2 WHERE o2.person = p.id)) ORDER BY id",
    "SELECT id FROM people p ORDER BY (SELECT count(*) FROM orders o WHERE o.person = p.id) DESC, id",
    "SELECT city, count(*) AS n, (SELECT count(*) FROM orders) AS total FROM people \
     GROUP BY city ORDER BY city",
    "SELECT count(*) AS n FROM people p WHERE age > (SELECT avg(age) FROM people q \
     WHERE q.city = p.city OR q.city IS NULL)",
    "SELECT (SELECT 1), EXISTS (SELECT 1), (SELECT x FROM (SELECT 7 AS x)) AS y",
    // WITH
    "WITH a AS (SELECT id, name FROM people WHERE age > 18), b AS (SELECT * FROM a WHERE id > 1) \
     SELECT * FROM b ORDER BY id",
    "WITH t (x, y) AS (SELECT id, city FROM people) SELECT y, count(*) AS n FROM t GROUP BY y \
     ORDER BY y",
    "WITH people AS (SELECT 1 AS id) SELECT * FROM people",
    "WITH c AS (SELECT person, count(*) AS n FROM orders GROUP BY person) SELECT p.name, c.n \
     FROM people p JOIN c ON c.person = p.id ORDER BY p.name",
    "SELECT id FROM people WHERE id IN (WITH x AS (SELECT person FROM orders) \
     SELECT person FROM x) ORDER BY id",
    "WITH big AS (SELECT id FROM people WHERE age > 30) SELECT id, (SELECT count(*) FROM big) AS n \
     FROM people WHERE id IN (SELECT id FROM big) ORDER BY id",
    "WITH m AS MATERIALIZED (SELECT 2 AS v), n AS NOT MATERIALIZED (SELECT v + 1 AS w FROM m) \
     SELECT v, w FROM m JOIN n ON 1 = 1",
    // window functions
    "SELECT id, row_number() OVER (ORDER BY age DESC, id) AS rn, rank() OVER (ORDER BY age) AS r, \
     dense_rank() OVER (ORDER BY age) AS dr FROM people ORDER BY id",
    "SELECT id, city, row_number() OVER (PARTITION BY city ORDER BY id) AS rn, \
     count(*) OVER (PARTITION BY city) AS n FROM people ORDER BY id",
    "SELECT id, ntile(4) OVER (ORDER BY id) AS q, ntile(10) OVER (ORDER BY id) AS t, \
     ntile(1) OVER () AS o FROM people ORDER BY id",
    "SELECT id, lag(name) OVER (ORDER BY id) AS prev, lead(name, 2) OVER (ORDER BY id) AS next2, \
     lag(age, 1, -1) OVER (ORDER BY id) AS pa, lead(id, 0) OVER (ORDER BY id) AS same \
     FROM people ORDER BY id",
    "SELECT id, first_value(name) OVER (ORDER BY id) AS f, last_value(name) OVER (ORDER BY id) AS l, \
     last_value(name) OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING) \
     AS l2, first_value(id) OVER (ORDER BY id ROWS BETWEEN 2 FOLLOWING AND 3 FOLLOWING) AS f2 \
     FROM people ORDER BY id",
    "SELECT id, sum(age) OVER (ORDER BY id) AS run, \
     sum(age) OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND 1 FOLLOWING) AS slide, \
     avg(age) OVER (PARTITION BY city) AS city_avg, min(age) OVER (ORDER BY id ROWS 2 PRECEDING) AS m2, \
     max(name) OVER () AS mx, count(age) OVER (ORDER BY id ROWS BETWEEN 3 PRECEDING AND 2 PRECEDING) \
     AS c FROM people ORDER BY id",
    "SELECT id, age, count(*) OVER (ORDER BY age) AS c, \
     sum(id) OVER (ORDER BY age RANGE BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS s, \
     sum(id) OVER (ORDER BY age RANGE BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING) AS t \
     FROM people ORDER BY id",
    "SELECT id, sum(score) OVER (ORDER BY id) AS s, avg(score) OVER () AS a FROM people ORDER BY id",
    "SELECT id, city, row_number() OVER (PARTITION BY city ORDER BY id DESC) AS r FROM people",
    "SELECT o.id, p.name, sum(o.qty) OVER (PARTITION BY p.id ORDER BY o.id) AS q FROM orders o \
     JOIN people p ON p.id = o.person WHERE o.qty < 10 ORDER BY o.id",
    "SELECT id FROM people ORDER BY row_number() OVER (ORDER BY id DESC)",
    "SELECT id, 100 * row_number() OVER (ORDER BY id) + 1 AS x FROM people ORDER BY id",
    "SELECT id, rank() OVER (ORDER BY (SELECT count(*) FROM orders o WHERE o.person = p.id) DESC) \
     AS r FROM people p ORDER BY id",
    "SELECT * FROM ranked ORDER BY id",
    "SELECT row_number() OVER (), count(*) OVER (ORDER BY id) FROM people ORDER BY id",
    // stage 3: text and number functions
    "SELECT id, trim(name) AS a, trim(' ' || name || '  ') AS b, ltrim(name, 'A') AS c, \
     rtrim(name, 'eo') AS d, trim(city, 'Pa') AS e, trim(name, '') AS f, trim(id, '1') AS g, \
     trim(city, NULL) AS h FROM people ORDER BY id",
    "SELECT id, replace(name, 'a', 'XY') AS a, replace(city, '', 'z') AS b, replace(id, 1, 'one') AS c, \
     replace(name, NULL, 'x') AS d, instr(name, 'e') AS e, instr(city, '') AS f, instr(name, NULL) AS g, \
     instr(CAST('abc' AS BLOB), CAST('b' AS BLOB)) AS h, instr(id, 1) AS i, instr('Ćaoé', 'é') AS j FROM people ORDER BY id",
    "SELECT id, concat(name, '-', city) AS a, concat(NULL, NULL) AS b, concat(id, age) AS c, \
     sign(score) AS d, sign(age - 36) AS e, sign('12') AS f, sign('x') AS g, sign(' -3 ') AS h, \
     sign(misc) AS i, sign('1.5e3') AS j FROM people ORDER BY id",
    "SELECT id, max(age, id, 20) AS a, min(name, city) AS b, max(1, 1.0) AS c, min(1.0, 1) AS d, \
     max(age, NULL) AS e, max('a', 1, CAST('x' AS BLOB)) AS f, typeof(misc) AS g, typeof(age) AS h, \
     typeof(price) AS i, typeof(NULL) AS j FROM people ORDER BY id",
    // stage 3: dates
    "SELECT date('2024-01-31') AS a, date('2024-01-31', '+1 month') AS b, date('2023-02-31') AS c, \
     date('2024-02-29', '+1 year') AS d, date('2024-03-15 10:20:30', 'start of month') AS e, \
     date('2024-03-15', 'start of year', '-1 day') AS f, date('2024-03-15', 'weekday 0') AS g, \
     date('2024-03-17', 'weekday 0') AS h, datetime('2024-03-15T10:20', '+90 minutes') AS i, \
     time('10:20:30.5') AS j, date(' 2024-01-02 ') AS k, date('2024-13-01') AS l, date('x') AS m, \
     date(NULL) AS n, date(1700000000, 'unixepoch') AS o, \
     datetime('2024-01-01 23:59:59', '+1 second') AS p, date('2024-01-01', '-3 months', '+2 days') AS q, \
     date('2024-01-01', NULL) AS r, datetime('2024-01-01', '-1 hours', 'start of day') AS s, \
     date('2024-01-01 25:00') AS u, date('2024-01-01 ') AS v, date('0000-01-01') AS w, \
     date('9999-12-31 23:59:59') AS x",
    "SELECT strftime('%Y-%m-%d %H:%M:%S', '2024-03-05 07:08:09.123') AS a, \
     strftime('%d/%m/%Y', '2024-03-05') AS b, strftime('%j %w %u %W %U', '2024-01-07') AS c, \
     strftime('%f %s', '2024-03-05 07:08:09.123') AS d, \
     strftime('%e|%k|%l|%I|%p|%P|%F|%R|%T|%%', '2024-03-05 13:08:09') AS e, \
     strftime('%Y', NULL) AS f, strftime(NULL, '2024-01-01') AS g, \
     strftime('%m', '2024-12-31', '+1 day') AS h, strftime('%W %U %j', '2023-01-01') AS i, \
     strftime('%I %p %l', '2024-01-01 00:30') AS j, strftime('%s', '1969-12-31 23:59:59') AS k",
    "SELECT id, date('2024-01-01', '+' || id || ' days') AS d, \
     strftime('%Y-%m', '2024-01-31', id || ' months') AS m, typeof(date('2024-01-01')) AS t \
     FROM people ORDER BY id",
    // set operators: from left to right, each row once, sorted when nothing orders them
    "SELECT city FROM people UNION SELECT note FROM orders",
    "SELECT age, city FROM people UNION SELECT qty, note FROM orders ORDER BY 2 DESC, 1",
    "SELECT person FROM orders INTERSECT SELECT id FROM people",
    "SELECT id FROM people EXCEPT SELECT person FROM orders",
    "SELECT person FROM orders EXCEPT SELECT id FROM people ORDER BY person DESC",
    "SELECT 1 AS x UNION SELECT 1.0 UNION SELECT '1' UNION SELECT NULL UNION SELECT NULL",
    "SELECT 1 AS x UNION ALL SELECT 2 UNION ALL SELECT 2 INTERSECT SELECT 2",
    "SELECT 3 AS x UNION SELECT 1 UNION ALL SELECT 1 UNION ALL SELECT 0",
    "SELECT 2 AS x EXCEPT SELECT 3 UNION SELECT 1 ORDER BY x LIMIT 1",
    "SELECT count(*) AS n FROM (SELECT city FROM people UNION SELECT city FROM people)",
    "SELECT id FROM people WHERE city IN (SELECT 'Paris' UNION SELECT 'Nice') ORDER BY id",
    "WITH u AS (SELECT id FROM people INTERSECT SELECT person FROM orders) SELECT * FROM u",
    // USING: the left side's column stands for both
    "SELECT * FROM people p JOIN (SELECT person AS id, qty, note FROM orders) o USING (id) ORDER BY id, qty",
    "SELECT id, p.id AS a, o.id AS b, o.* FROM people p LEFT JOIN (SELECT person AS id, qty FROM orders) o \
     USING (id) ORDER BY id, qty",
    "SELECT * FROM (SELECT id, city FROM people) a JOIN (SELECT city, id, age FROM people) b USING (id, city) \
     LEFT JOIN (SELECT person AS id, sum(qty) AS q FROM orders GROUP BY person) c USING (id) ORDER BY id",
    "SELECT a.id, c.age FROM people a JOIN people b ON a.id = b.id - 1 JOIN people c USING (id) ORDER BY a.id",
    "SELECT id FROM people a JOIN (SELECT '2' AS id UNION ALL SELECT 'x') b USING (id)",
    // DISTINCT, FILTER and ORDER BY of aggregates, GROUP_CONCAT
    "SELECT count(DISTINCT city) AS a, sum(DISTINCT age) AS b, avg(DISTINCT age) AS c, count(DISTINCT misc) AS d, \
     max(DISTINCT name) AS e, total FROM people, (SELECT 1 AS total) GROUP BY total",
    "SELECT city, count(DISTINCT age), sum(age) FILTER (WHERE id > 1), count(*) FILTER (WHERE age > 30) \
     FROM people GROUP BY city ORDER BY city",
    "SELECT sum(age) FILTER (WHERE id > 100) AS a, count(*) FILTER (WHERE NULL) AS b, \
     count(DISTINCT city) FILTER (WHERE id < 5) AS c, min(name) FILTER (WHERE name > 'B') AS d FROM people",
    "SELECT group_concat(name) AS a, group_concat(id, '-') AS b, group_concat(name, city) AS c, \
     group_concat(name, NULL) AS d, string_agg(id, '') AS e, group_concat(NULL) AS f, \
     group_concat(DISTINCT age) AS g FROM people",
    "SELECT city, group_concat(id, ' ') FROM people GROUP BY city ORDER BY city",
    "SELECT group_concat(name, '|' ORDER BY age DESC, id) AS a, group_concat(id ORDER BY city) AS b, \
     group_concat(name ORDER BY age NULLS LAST) FILTER (WHERE id <> 4) AS c, \
     group_concat(DISTINCT city ORDER BY city DESC) AS d, sum(score ORDER BY id DESC) AS e FROM people",
    "SELECT id, sum(age) FILTER (WHERE id > 2) OVER (ORDER BY id) AS a, \
     count(*) FILTER (WHERE city = 'Paris') OVER () AS b, group_concat(name, '-') OVER (ORDER BY id) AS c, \
     group_concat(id, name) OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND 1 FOLLOWING) AS d, \
     sum(age) FILTER (WHERE id <> 3) OVER (ORDER BY id ROWS 1 PRECEDING) AS e FROM people ORDER BY id",
    // groups come in the order of their GROUP BY, and of equal values the first is shown
    "SELECT r, count(*) AS n, group_concat(id) AS g FROM coll GROUP BY r ORDER BY n",
    "SELECT city FROM people GROUP BY city LIMIT 2",
    "SELECT a FROM coll GROUP BY a HAVING a = 'ANN'",
    // collations: a column's own, then the statement's; the left side's first
    "SELECT id, a = 'ANN' AS a1, 'ANN' = a AS a2, b = 'ANN' AS b1, a = b AS ab, b = a AS ba, r = 'x' AS r1, \
     r = b AS rb, a = 'ann' COLLATE BINARY AS a3, b = 'ann' COLLATE NOCASE AS b3, +a = 'ANN' AS a4, \
     CAST(a AS TEXT) = 'ANN' AS a5, a || '' = 'ANN' AS a6, (b COLLATE NOCASE || '') = 'ANN' AS b4, \
     lower(b COLLATE NOCASE) = 'ANN' AS b5, a < 'b' AS a7, a > 'B' AS a8 FROM coll ORDER BY id",
    "SELECT id, a IN ('ANN', 'x') AS a1, b IN ('ANN' COLLATE NOCASE) AS b1, b COLLATE NOCASE IN ('ANN') AS b2, \
     a BETWEEN 'ANN' AND 'ANN' AS a2, b BETWEEN 'ANN' COLLATE NOCASE AND 'ann' AS b3, a IN (SELECT 'ANN') AS a3, \
     'ANN' IN (SELECT a FROM coll) AS a4, 'ANN' IN (SELECT b FROM coll) AS b4, \
     b IN (SELECT b COLLATE NOCASE FROM coll WHERE id = 2) AS b5, CASE a WHEN 'ANN' THEN 1 END AS a5, \
     nullif(a, 'ANN') AS a6, nullif('ANN', a) AS a7, nullif(b, 'ANN') AS b6, a LIKE 'ann' AS a9 FROM coll ORDER BY id",
    "SELECT id, a FROM coll ORDER BY a, id",
    "SELECT id, a FROM coll ORDER BY a COLLATE BINARY, id",
    "SELECT id, b AS x FROM coll ORDER BY x COLLATE NOCASE DESC, id",
    "SELECT id, b FROM coll ORDER BY 2 COLLATE NOCASE, id",
    "SELECT id, b COLLATE NOCASE AS x FROM coll ORDER BY x, id",
    "SELECT id FROM coll ORDER BY r, id",
    "SELECT DISTINCT a FROM coll ORDER BY a",
    "SELECT DISTINCT r, b FROM coll ORDER BY r, b",
    "SELECT DISTINCT b COLLATE NOCASE AS x FROM coll ORDER BY 1",
    "SELECT min(a) AS a1, max(a) AS a2, min(b) AS b1, max(b COLLATE NOCASE) AS b2, count(DISTINCT a) AS n, \
     count(DISTINCT b) AS m, count(DISTINCT b COLLATE NOCASE) AS o FROM coll",
    "SELECT max(a, 'B') AS x, max('B', a) AS y, min(b, 'B') AS z, min(b COLLATE NOCASE, 'B') AS w FROM coll ORDER BY id",
    "SELECT count(*) AS n, sum(n) AS s FROM coll GROUP BY a ORDER BY n, s",
    "SELECT upper(a) AS u, count(*) AS n FROM coll GROUP BY u, a ORDER BY u",
    "SELECT count(*) AS n FROM coll GROUP BY b COLLATE NOCASE ORDER BY n",
    "SELECT id, rank() OVER (ORDER BY a) AS r, count(*) OVER (PARTITION BY a) AS n, \
     max(a) OVER (PARTITION BY r) AS m, dense_rank() OVER (ORDER BY b COLLATE NOCASE) AS d FROM coll ORDER BY id",
    "SELECT a FROM coll UNION SELECT 'ANN' UNION SELECT 'zed'",
    "SELECT 'ANN' AS x UNION SELECT a FROM coll",
    "SELECT b FROM coll UNION SELECT a FROM coll ORDER BY 1 COLLATE NOCASE, 1",
    "SELECT a FROM coll EXCEPT SELECT 'ANN'",
    "SELECT x.id, y.id AS other FROM coll x JOIN coll y USING (a) ORDER BY 1, 2",
    "SELECT x.id FROM coll x JOIN (SELECT 'ANN' AS a) y USING (a) ORDER BY 1",
    "SELECT * FROM named WHERE who = 'ANN' ORDER BY id",
    "SELECT t.x FROM (SELECT b COLLATE NOCASE AS x, id FROM coll) t WHERE t.x = 'ANN' ORDER BY t.id",
    "SELECT id, b COLLATE NOCASE FROM coll WHERE id < 3 ORDER BY id",
    // a REAL cast to NUMERIC stays one, a text becomes the number it reads as
    "SELECT id, CAST(score AS NUMERIC) / 2 AS a, CAST(score * 2 AS DECIMAL(9, 2)) / 4 AS b, \
     CAST('7.0' AS NUMERIC) / 2 AS c, CAST(age AS NUMERIC) / 5 AS d FROM people ORDER BY id",
    // texts that are whole numbers are summed as such
    "SELECT sum(k) / 2 AS a, sum(k) AS b, avg(k) AS c FROM (SELECT '6' AS k UNION ALL SELECT ' 7 ')",
    "SELECT sum(k) / 2 AS a FROM (SELECT '6' AS k UNION ALL SELECT '7.0')",
    "SELECT sum(k) / 2 AS a FROM (SELECT 6 AS k UNION ALL SELECT '7x')",
    // two numeric columns put together are one
    "SELECT v, i IN ('1', '100') AS a FROM (SELECT id AS i, name AS v FROM people \
     UNION ALL SELECT price, name FROM people) WHERE i > '5' OR i = '3' ORDER BY v, i",
    // the values of a list have no affinity
    "SELECT id, name IN (id, age) AS a, '7' IN (age, misc) AS b, age IN (name, '7') AS c, \
     CAST(id AS TEXT) IN (id, 2) AS d, '05' IN (id) AS e, id IN ('5', '6') AS f FROM people ORDER BY id",
    "SELECT date('2024-05-01 10:00:00.123456') AS a, strftime('%f', '2024-05-01 10:00:00.1236') AS b, \
     strftime('%f', '2024-05-01 10:00:00.9999') AS c, datetime('2024-05-01 24:00:00') AS d, \
     datetime('2024-05-01  10:00') AS e, datetime('2024-05-01T 10:00') AS f, datetime('2024-05-01T') AS g, \
     datetime('2024-05-01 24:01') AS h, datetime('24:00') AS i, datetime('2024-05-01 10:00:00.') AS j, \
     datetime('2024-05-01 10:00:00.12345678901234567890 ') AS k, datetime('2024-05-01 25:00') AS l, \
     datetime('2024-05-01x10:00') AS m, datetime('2024-05-01 ') AS n",
];

/// One SQLite value as SQLite itself gives it: its storage class and value.
fn sqlite_cell(v: rusqlite::types::ValueRef<'_>) -> String {
    use rusqlite::types::ValueRef;
    match v {
        ValueRef::Null => "null".into(),
        ValueRef::Integer(i) => format!("integer {i}"),
        ValueRef::Real(r) => format!("real {r:?}"),
        ValueRef::Text(t) => format!("text {:?}", String::from_utf8_lossy(t)),
        ValueRef::Blob(b) => format!("blob {b:?}"),
    }
}

fn bicraft_sqlite_cell(v: &Val) -> String {
    match v {
        Val::Null => "null".into(),
        Val::Int(i, ..) => format!("integer {i}"),
        Val::Real(r) => format!("real {r:?}"),
        Val::Text(t) => format!("text {t:?}"),
        Val::Blob(b) => format!("blob {:?}", &b[..]),
        other => format!("not a SQLite value: {other:?}"),
    }
}

fn sqlite_answer(con: &rusqlite::Connection, sql: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let mut st = con.prepare(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
    let names = st.column_names().map(|s| s.to_string()).collect();
    let n = st.column_count();
    let mut rows = Vec::new();
    let mut it = st.query([]).unwrap();
    while let Some(r) = it.next().unwrap() {
        rows.push((0..n).map(|i| sqlite_cell(r.get_ref(i).unwrap())).collect());
    }
    (names, rows)
}

fn sqlite_setup(label: &str) -> (crate::tempdir::TempDir, SourceOptions, std::path::PathBuf) {
    let dir = crate::tempdir::TempDir::new(label);
    let path = dir.join("local.db");
    let con = rusqlite::Connection::open(&path).unwrap();
    con.execute_batch(SQLITE_DB).unwrap();
    drop(con);
    let o = opts(&dir);
    (dir, o, path)
}

fn bicraft_sqlite(o: &SourceOptions, path: &std::path::Path, sql: &str) -> Result<Rel, String> {
    let mut interp = Interp::new(o, Vec::new());
    super::lib::odbc::sql_rel(&mut interp, path.to_str().unwrap(), sql).map_err(|e| message(&e))
}

#[test]
fn sqlite_statements_give_what_sqlite_gives() {
    let (_dir, o, path) = sqlite_setup("mq-localsql-sqlite");
    let con = rusqlite::Connection::open(&path).unwrap();
    let mut wrong = Vec::new();
    for sql in SQLITE_QUERIES {
        let (names, rows) = sqlite_answer(&con, sql);
        let rel = match bicraft_sqlite(&o, &path, sql) {
            Ok(r) => r,
            Err(e) => {
                wrong.push(format!("{sql}\n  BIcraft: {e}"));
                continue;
            }
        };
        let got_names: Vec<String> = rel.cols.iter().map(|c| c.name.to_string()).collect();
        let got_rows: Vec<Vec<String>> = rel
            .rows
            .iter()
            .map(|r| r.iter().map(bicraft_sqlite_cell).collect())
            .collect();
        if got_names != names || got_rows != rows {
            wrong.push(format!(
                "{sql}\n  SQLite:  {names:?} {rows:?}\n  BIcraft: {got_names:?} {got_rows:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Joins written in each way, groups, sorts and limits, drawn over values of every storage class, give what SQLite gives,
/// by the index of an equality or pair by pair, a table read as it passes or held.
#[test]
fn drawn_joins_groups_and_limits_are_sqlites() {
    use super::tests_fastexcel::Rng;
    let (_dir, o, path) = sqlite_setup("mq-localsql-drawn");
    let con = rusqlite::Connection::open(&path).unwrap();
    let mut rng = Rng(20_270_101);
    con.execute_batch(
        "CREATE TABLE l (i INT, t TEXT, n NUMERIC, r REAL, x, c TEXT COLLATE NOCASE);
         CREATE TABLE m (i INT, t TEXT, n NUMERIC, r REAL, x, c TEXT COLLATE NOCASE);",
    )
    .unwrap();
    const VALUES: &[&str] = &[
        "NULL",
        "0",
        "1",
        "2",
        "3",
        "-1",
        "1.0",
        "2.5",
        "'1'",
        "'2'",
        "'a'",
        "'A'",
        "'b '",
        "'b'",
        "x'61'",
        "9007199254740993",
        "9007199254740992.0",
        "''",
        "'1.0'",
    ];
    for table in ["l", "m"] {
        for _ in 0..40 {
            let row: Vec<&str> = (0..6).map(|_| rng.pick(VALUES)).collect();
            con.execute(&format!("INSERT INTO {table} VALUES ({})", row.join(", ")), [])
                .unwrap();
        }
    }
    const COLUMNS: &[&str] = &["i", "t", "n", "r", "x", "c"];
    let mut rows = 0;
    for _ in 0..300 {
        let (a, b) = (rng.pick(COLUMNS), rng.pick(COLUMNS));
        let equal = match rng.below(6) {
            0 => format!("m.{b} = l.{a}"),
            1 => format!("l.{a} = m.{b} AND l.i >= m.i"),
            2 => format!("l.{a} + 1 = m.{b} * 1 AND m.t IS NOT NULL"),
            3 => format!("l.{a} = m.{b} COLLATE RTRIM"),
            4 => format!("l.n + 1 = m.n OR l.{a} = m.{b}"),
            _ => format!("l.{a} = m.{b} AND l.{b} = m.{b}"),
        };
        let from = match rng.below(6) {
            0 => format!("l, m WHERE {equal}"),
            1 => format!("l LEFT JOIN m ON {equal}"),
            2 => format!("l LEFT JOIN m ON {equal} WHERE m.i IS NULL OR l.i = m.i"),
            3 => format!("l RIGHT JOIN m ON {equal}"),
            4 => format!("l FULL JOIN m ON {equal} WHERE l.{a} = m.{b} OR l.i IS NULL"),
            _ => format!("l JOIN m ON {equal}"),
        };
        // (equal values may be written differently: 1 and 1.0, two cases of a text)
        let told = |c: &str| format!("typeof({c}), {c} COLLATE BINARY");
        let shown = [
            "l.rowid",
            "m.rowid",
            &format!("l.{a}"),
            &format!("m.{b}"),
            "l.x",
            "m.c",
        ]
        .map(told);
        let all = format!("1, 2, 3, 4, 5, 6, {}", shown.join(", "));
        let limit = format!("LIMIT {} OFFSET {}", rng.below(30), rng.below(4));
        let sql = match rng.below(4) {
            0 => format!("SELECT l.rowid, m.rowid, l.{a}, m.{b}, l.x, m.c FROM {from} ORDER BY {all}"),
            1 => {
                format!("SELECT l.rowid, m.rowid, l.{a}, m.{b}, l.x, m.c FROM {from} ORDER BY {all} {limit}")
            }
            2 => format!(
                "SELECT {a}, count(*), count({b}), min({b}), max(t) FROM m GROUP BY {a} ORDER BY 1 {limit}"
            ),
            _ => format!(
                "SELECT {a}, rowid FROM l WHERE {b} IS NOT NULL ORDER BY {a} DESC, rowid, {}, {} {limit}",
                told(a),
                told("x")
            ),
        };
        let sql = sql
            .replace("l.rowid", "l.n")
            .replace("m.rowid", "m.n")
            .replace(", rowid", ", r, t, x, n, i");
        let wanted = sqlite_answer(&con, &sql).1;
        let mut by_rows = o.clone();
        by_rows.by_rows = true;
        for o in [&o, &by_rows] {
            let got = match bicraft_sqlite(o, &path, &sql) {
                Ok(r) => r.rows,
                // a group whose equal values are written differently is refused, not guessed
                Err(e) if e.contains("written differently") => continue,
                Err(e) => panic!("{sql}: {e}"),
            };
            let got: Vec<Vec<String>> = got
                .iter()
                .map(|r| r.iter().map(bicraft_sqlite_cell).collect())
                .collect();
            assert_eq!(got, wanted, "{sql}");
            rows += got.len();
        }
    }
    assert!(rows > 1_000, "{rows} rows");
}

/// Joins of three tables, sorts, `DISTINCT`, window functions and set operators, drawn over values of every storage class
/// and texts of several lengths, give what SQLite gives.
#[test]
fn drawn_sorts_windows_and_different_rows_are_sqlites() {
    use super::tests_fastexcel::Rng;
    let (_dir, o, path) = sqlite_setup("mq-localsql-held");
    let con = rusqlite::Connection::open(&path).unwrap();
    let mut rng = Rng(20_270_102);
    let columns = "id INTEGER PRIMARY KEY, i INT, t TEXT, r REAL, x, c TEXT COLLATE NOCASE";
    for table in ["l", "m", "n"] {
        con.execute(&format!("CREATE TABLE {table} ({columns})"), [])
            .unwrap();
        for id in 0..120 {
            let text = |rng: &mut Rng| {
                let long = "abcdefgh ".repeat(rng.below(3));
                format!("'{long}{}'", rng.pick(&["", "a", "A", "b ", "é", "1"]))
            };
            let i = rng.below(12);
            let any = match rng.below(5) {
                0 => "NULL".to_string(),
                1 => i.to_string(),
                2 => format!("{i}.5"),
                3 => "x'6162'".into(),
                _ => text(&mut rng),
            };
            let (t, c) = (text(&mut rng), text(&mut rng));
            let i = if i == 0 { "NULL".into() } else { i.to_string() };
            let row = format!("{id}, {i}, {t}, {}, {any}, {c}", rng.below(30) as f64 / 4.0);
            con.execute(&format!("INSERT INTO {table} VALUES ({row})"), [])
                .unwrap();
        }
    }
    const COLUMNS: &[&str] = &["i", "t", "r", "x", "c"];
    let mut rows = 0;
    for _ in 0..300 {
        let (a, b, c) = (rng.pick(COLUMNS), rng.pick(COLUMNS), rng.pick(COLUMNS));
        let way = rng.pick(&["", "DESC", "NULLS LAST", "DESC NULLS FIRST"]);
        let join = |rng: &mut Rng| rng.pick(&["JOIN", "LEFT JOIN", "RIGHT JOIN", "FULL JOIN"]);
        let sql = match rng.below(8) {
            6 => format!(
                "SELECT id, {c} {} (SELECT {b} FROM m WHERE id % 5 < {}) AS f FROM l WHERE id < 40 OR {a} IN \
                 (SELECT {b} FROM n WHERE i > 3 AND id < 30) ORDER BY id",
                rng.pick(&["IN", "NOT IN"]),
                rng.below(4)
            ),
            0 => format!("SELECT id, {a}, {b} FROM l ORDER BY {a} {way}, {b}, id"),
            // the first of equal rows, in the order of the table
            1 => format!("SELECT DISTINCT {a}, {b} FROM l"),
            2 => format!("SELECT DISTINCT {a} FROM l LIMIT {}", 1 + rng.below(9)),
            3 => format!(
                "SELECT id, row_number() OVER (PARTITION BY {a} ORDER BY {b} {way}, id) AS n, \
                 rank() OVER (PARTITION BY {c} ORDER BY {b}) AS k, \
                 lag({c}) OVER (ORDER BY {a}, id) AS p, count({a}) OVER (PARTITION BY {b}) AS q, \
                 max({a}) OVER (PARTITION BY i + 1 ORDER BY id ROWS 2 PRECEDING) AS w \
                 FROM l WHERE r > 1 ORDER BY id"
            ),
            4 => {
                let op = rng.pick(&["UNION", "INTERSECT", "EXCEPT", "UNION ALL"]);
                format!("SELECT i, r FROM l {op} SELECT i, r FROM m ORDER BY 1 {way}, 2")
            }
            5 => format!(
                "SELECT l.id, m.id, n.id, n.{c} FROM l {} m ON l.{a} = m.{a} AND m.id % 3 = 0 \
                 {} n ON n.id = m.id + 1 AND n.i <= l.i ORDER BY 1, 2, 3",
                join(&mut rng),
                join(&mut rng)
            ),
            _ => format!(
                "SELECT l.id, n.id, m.{b} FROM l {} n ON l.id = n.id - 60, m WHERE m.id = l.i ORDER BY 1, 2, 3",
                rng.pick(&["JOIN", "LEFT JOIN"])
            ),
        };
        let wanted = sqlite_answer(&con, &sql).1;
        let mut by_rows = o.clone();
        by_rows.by_rows = true;
        for o in [&o, &by_rows] {
            let got = bicraft_sqlite(o, &path, &sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
            let got = got
                .rows
                .iter()
                .map(|r| r.iter().map(bicraft_sqlite_cell).collect());
            assert_eq!(got.collect::<Vec<Vec<String>>>(), wanted, "{sql}");
            rows += wanted.len();
        }
    }
    assert!(rows > 10_000, "{rows} rows");
}

/// What a statement costs follows the rows it reads and gives, not their product, and a limit stops the reading.
#[test]
fn joins_and_limits_cost_their_rows() {
    let (_dir, mut o, path) = sqlite_setup("mq-localsql-cost");
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE a (k INT, v INT); CREATE TABLE b (k INT, w INT);
             WITH RECURSIVE r(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM r WHERE i < 3000)
             INSERT INTO a SELECT i, i * 2 FROM r;
             INSERT INTO b SELECT k, v + 1 FROM a;",
        )
        .unwrap();
    o.limits.max_steps = 100_000;
    for (sql, rows) in [
        ("SELECT a.v, b.w FROM a JOIN b ON a.k = b.k", 3000),
        ("SELECT a.v, b.w FROM a LEFT JOIN b USING (k)", 3000),
        ("SELECT a.v, b.w FROM a, b WHERE b.k = a.k AND a.v > 10", 2995),
        (
            "SELECT a.v, c.w FROM a, b, b AS c WHERE b.k = a.k AND c.k = b.k + 1",
            2999,
        ),
        ("SELECT v FROM a WHERE k NOT IN (SELECT w FROM b)", 1501),
    ] {
        assert_eq!(bicraft_sqlite(&o, &path, sql).unwrap().rows.len(), rows, "{sql}");
    }
    o.limits.max_steps = 5_000;
    let first = bicraft_sqlite(&o, &path, "SELECT v FROM a WHERE k > 5 LIMIT 3 OFFSET 2").unwrap();
    let first: Vec<String> = first.rows.iter().map(|r| bicraft_sqlite_cell(&r[0])).collect();
    assert_eq!(first, ["integer 16", "integer 18", "integer 20"]);
    // and that of the first table of a join, whose other tables are held, or of rows to tell apart
    for sql in [
        "SELECT DISTINCT v FROM a LIMIT 3",
        "SELECT a.v, c.n FROM a JOIN (SELECT 1 AS n) c ON a.k > c.n LIMIT 3",
        "SELECT a.v FROM a LEFT JOIN (SELECT 1 AS n) c ON a.k = c.n LIMIT 3",
    ] {
        o.limits.max_steps = 500;
        assert_eq!(bicraft_sqlite(&o, &path, sql).unwrap().rows.len(), 3, "{sql}");
    }
}

#[test]
fn sqlite_views_load_in_the_navigator_and_odbc_query_runs_statements() {
    let (_dir, o, path) = sqlite_setup("mq-localsql-sqlite-m");
    let c = super::sources::text_literal(&super::navigate::sqlite_connection(path.to_str().unwrap()));
    let nav = format!("Odbc.DataSource({c})");
    let view = |name: &str| format!("{nav}{{[Item = \"{name}\", Kind = \"View\"]}}[Data]");
    eq(
        &o,
        &format!("{}[who]", view("adults")),
        "{\"Ann\", \"Dee\", \"éva\", null}",
    );
    eq(
        &o,
        &format!("Table.Sort({}, \"c\")", view("per_city")),
        "#table({\"c\", \"n\"}, {{null, 1}, {\"Lyon\", 1}, {\"Nice\", 1}, {\"Paris\", 2}, {\"lyon\", 1}})",
    );
    eq(
        &o,
        &format!("Table.Schema({})[TypeName]", view("per_city")),
        "{\"Text.Type\", \"Int64.Type\"}",
    );
    // a view with a window function loads
    eq(&o, &format!("{}[r]", view("ranked")), "{1, 2, 3, 4, 5, 6}");
    eq(
        &o,
        &format!("Table.RowCount(Odbc.Query({c}, \"SELECT city, count(*) AS n FROM people GROUP BY city\"))"),
        "5",
    );
    // the old path still runs
    eq(
        &o,
        &format!("Table.RowCount(Odbc.Query({c}, \"select * from people;\"))"),
        "6",
    );
}

/// A query that names itself and never ends stops at the rows or the steps a query may take.
#[test]
fn a_recursion_without_end_is_stopped() {
    let (_dir, mut o, path) = sqlite_setup("mq-localsql-endless");
    let c = sources::text_literal(&navigate::sqlite_connection(path.to_str().unwrap()));
    let t = |last: &str| {
        let sql = format!("WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL {last}) SELECT count(*) AS n FROM t");
        format!("Table.RowCount(Odbc.Query({c}, {}))", sources::text_literal(&sql))
    };
    let endless = t("SELECT n FROM t");
    for (rows, steps) in [(1_000, u64::MAX), (usize::MAX, 50_000)] {
        o.limits.max_rows = rows;
        o.limits.max_steps = steps;
        assert!(
            evaluate_with(&endless, &o, true).is_err(),
            "{rows} rows, {steps} steps"
        );
        eq(&o, &t("SELECT n + 1 FROM t WHERE n < 900"), "1");
    }
}

#[test]
fn sqlite_constructs_outside_the_subset_are_refused_by_name() {
    let (_dir, o, path) = sqlite_setup("mq-localsql-sqlite-refused");
    for (sql, named) in [
        (
            "WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT max(n) + 1 FROM t WHERE n < 3) SELECT * FROM t",
            "an aggregate",
        ),
        (
            "WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT a.n + 1 FROM t a JOIN t b ON a.n = b.n) SELECT * FROM t",
            "more than once",
        ),
        (
            "WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT 2 WHERE 3 NOT IN (SELECT n FROM t)) SELECT * FROM t",
            "in a subquery",
        ),
        (
            "WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT p.id FROM people p LEFT JOIN t ON t.n = p.id) \
             SELECT * FROM t",
            "outer join",
        ),
        ("WITH t AS (SELECT * FROM t) SELECT * FROM t", "names itself"),
        (
            "WITH a AS (SELECT 1 AS x), a AS (SELECT 2 AS x) SELECT * FROM a",
            "two WITH",
        ),
        ("SELECT (SELECT id, name FROM people) AS x", "2 columns"),
        (
            "SELECT id FROM people WHERE id IN (SELECT id, age FROM people)",
            "2 columns",
        ),
        (
            "SELECT id FROM people WHERE (id, age) IN (SELECT 1, 2)",
            "row value",
        ),
        (
            "SELECT city, (SELECT count(*) FROM orders o WHERE o.person = p.id) AS n FROM people p GROUP BY city",
            "correlated",
        ),
        ("SELECT id FROM people WHERE row_number() OVER () > 1", "WHERE"),
        (
            "SELECT city, rank() OVER (ORDER BY count(*)) AS r FROM people GROUP BY city",
            "aggregate query",
        ),
        (
            "SELECT sum(id) OVER (ORDER BY id RANGE BETWEEN 1 PRECEDING AND CURRENT ROW) AS s FROM people",
            "RANGE",
        ),
        (
            "SELECT sum(id) OVER (GROUPS 1 PRECEDING) AS s FROM people",
            "GROUPS",
        ),
        ("SELECT sum(id) OVER w AS s FROM people", "the window `w`"),
        (
            "SELECT sum(id) OVER (w ROWS 1 PRECEDING) AS s FROM people WINDOW w AS (ORDER BY id ROWS 2 PRECEDING)",
            "has a frame",
        ),
        (
            "SELECT p.id FROM people p FULL JOIN orders o USING (id)",
            "`p.id`",
        ),
        (
            "SELECT o.*, p.* FROM people p RIGHT JOIN orders o USING (id)",
            "`p.id`",
        ),
        (
            "SELECT sum(score) OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS s FROM people",
            "start moves",
        ),
        (
            "SELECT lower(name) FILTER (WHERE id > 1) AS m FROM people",
            "FILTER",
        ),
        (
            "SELECT rank() FILTER (WHERE id > 1) OVER () AS m FROM people",
            "FILTER",
        ),
        ("SELECT count(DISTINCT id) OVER () AS m FROM people", "DISTINCT"),
        (
            "SELECT group_concat(DISTINCT name, '-') AS m FROM people",
            "with a separator",
        ),
        ("SELECT group_concat(score) AS m FROM people", "REAL"),
        ("SELECT listagg(name, '-') AS m FROM people", "LISTAGG"),
        ("SELECT ntile(0) OVER () AS n FROM people", "NTILE"),
        ("SELECT lag(id, -1) OVER () AS n FROM people", "LAG"),
        (
            "SELECT id FROM people EXCEPT ALL SELECT id FROM orders",
            "EXCEPT ALL",
        ),
        (
            "SELECT id FROM people UNION SELECT id, age FROM people",
            "columns",
        ),
        (
            "SELECT id FROM people UNION SELECT id FROM orders ORDER BY id + 1",
            "ORDER BY an expression",
        ),
        ("SELECT * FROM people, orders ON true", "comma"),
        ("SELECT * FROM people CROSS JOIN orders USING (id)", "CROSS"),
        ("SELECT * FROM people NATURAL CROSS JOIN orders", "CROSS"),
        (
            "SELECT * FROM people p JOIN orders o USING (city)",
            "USING (city)",
        ),
        ("SELECT count(DISTINCT id, city) AS n FROM people", "COUNT()"),
        ("SELECT name FROM people ORDER BY name COLLATE french", "french"),
        (
            "SELECT a, max(n) AS n FROM coll GROUP BY a",
            "written differently",
        ),
        ("SELECT name FROM people WHERE name GLOB 'A*'", "GLOB"),
        ("SELECT median(age) AS t FROM people", "MEDIAN()"),
        ("SELECT printf('%e', 1.5) AS t", "%e"),
        ("SELECT printf('%*d', 5, 1) AS t", "%*"),
        ("SELECT julianday('now') AS t", "'now'"),
        ("SELECT unixepoch() AS t", "UNIXEPOCH() without"),
        ("SELECT 'a' LIKE 'b' ESCAPE 'xy' AS t", "ESCAPE 'xy'"),
        ("SELECT 'a' LIKE 'b' ESCAPE lower('X') AS t", "ESCAPE with"),
        ("SELECT 1; SELECT 2", "statement"),
        ("SELECT score || 'x' AS s FROM people", "REAL"),
        ("SELECT length(misc) AS n FROM people", "REAL"),
        ("SELECT x'01' AS b", "'01'"),
        ("DELETE FROM people", "DELETE"),
        ("SELECT date('now') AS d", "'now'"),
        ("SELECT date('0000-01-01', '-1 day') AS d", "0000 to 9999"),
        ("SELECT date('9999-12-31', '+1 day') AS d", "0000 to 9999"),
        ("SELECT date() AS d", "DATE() without a time value"),
        ("SELECT strftime('%Y') AS d", "STRFTIME() without a time value"),
        ("SELECT date(2460000.5) AS d", "unixepoch"),
        ("SELECT date('2460000.5') AS d", "Julian day"),
        ("SELECT date('2024-01-01', 'localtime') AS d", "'localtime'"),
        ("SELECT date('2024-01-01', '+1.5 days') AS d", "'+1.5 days'"),
        ("SELECT date('2024-01-01T10:00Z') AS d", "time zone"),
        (
            "SELECT date('2024-01-01 10:00:00.123456 +02:00') AS d",
            "time zone",
        ),
        ("SELECT strftime('%G', '2024-01-01') AS d", "%G"),
        ("SELECT greatest(1, 2) AS g", "GREATEST()"),
        ("SELECT strpos('ab', 'b') AS p", "STRPOS()"),
        ("SELECT random() AS r", "RANDOM()"),
        ("SELECT concat(score) AS c FROM people", "REAL"),
        ("SELECT floor(score) AS f FROM people", "math function"),
        ("SELECT ceil(score) AS f FROM people", "math function"),
    ] {
        match bicraft_sqlite(&o, &path, sql) {
            Ok(r) => panic!("{sql} ran: {} rows", r.rows.len()),
            Err(e) => assert!(e.contains(named), "{sql}: {e}"),
        }
    }
}

#[test]
fn sqlite_statements_stay_within_the_caps() {
    let (_dir, mut o, path) = sqlite_setup("mq-localsql-sqlite-caps");
    // a join past the row cap stops with the cap, not with memory
    o.limits.max_rows = 40;
    let e = bicraft_sqlite(
        &o,
        &path,
        "SELECT a.id FROM people a JOIN people b ON 1 = 1 JOIN people c ON 1 = 1",
    )
    .unwrap_err();
    assert!(e.contains("rows"), "{e}");
    assert!(bicraft_sqlite(&o, &path, "SELECT a.id FROM people a JOIN people b ON 1 = 1").is_ok());
    // nesting past the parser's depth is an error, not a stack overflow
    let deep = format!("SELECT {}1{} AS x", "(".repeat(5000), ")".repeat(5000));
    let e = bicraft_sqlite(&o, &path, &deep).unwrap_err();
    assert!(e.contains("nested"), "{e}");
    let wide = format!("SELECT {} AS x", vec!["1"; 12_000].join(" + "));
    let e = bicraft_sqlite(&o, &path, &wide).unwrap_err();
    assert!(e.contains("expression nodes"), "{e}");
    // a chain within the node bound is still a deep tree: refused, not a stack overflow
    let chain = |n: usize| format!("SELECT {} AS x FROM people", vec!["id"; n].join(" + "));
    let e = bicraft_sqlite(&o, &path, &chain(9_000)).unwrap_err();
    assert!(e.contains("operations deep"), "{e}");
    let deepest = chain(super::local_sql::MAX_TREE_DEPTH);
    let r = bicraft_sqlite(&o, &path, &deepest).unwrap();
    assert_eq!(
        bicraft_sqlite_cell(&r.rows.get(1, 0)),
        format!("integer {}", 2 * super::local_sql::MAX_TREE_DEPTH)
    );
}

#[test]
fn sqlite_subqueries_with_and_windows_stay_within_the_caps() {
    let (_dir, mut o, path) = sqlite_setup("mq-localsql-sqlite-caps2");
    // a correlated subquery runs for every row: over many rows it stops at the step budget
    o.limits.max_steps = 20_000;
    let corr = "SELECT a.id FROM people a JOIN people b ON 1 = 1 JOIN people c ON 1 = 1 \
                WHERE (SELECT count(*) FROM people d JOIN people e ON 1 = 1 JOIN people f ON 1 = 1 \
                WHERE d.id <= a.id) > 0";
    let e = bicraft_sqlite(&o, &path, corr).unwrap_err();
    assert!(e.contains("steps"), "{e}");
    // a window over a large partition with a wide sliding frame stops at the budget too
    let wide = "SELECT count(*) OVER (ROWS BETWEEN 100000 PRECEDING AND 100000 FOLLOWING) AS n \
                FROM people a JOIN people b ON 1 = 1 JOIN people c ON 1 = 1";
    let e = bicraft_sqlite(&o, &path, wide).unwrap_err();
    assert!(e.contains("steps"), "{e}");
    o.limits.max_steps = 500_000_000;
    let r = bicraft_sqlite(&o, &path, wide).unwrap();
    assert_eq!(bicraft_sqlite_cell(&r.rows.get(0, 0)), "integer 216");
    // a chain of WITH queries, each naming the one before, stops at the nesting bound
    let chain = |n: usize| {
        let mut sql = String::from("WITH c0 AS (SELECT 1 AS x)");
        for i in 1..n {
            sql.push_str(&format!(", c{i} AS (SELECT x + 1 AS x FROM c{})", i - 1));
        }
        format!("{sql} SELECT x FROM c{}", n - 1)
    };
    let r = bicraft_sqlite(&o, &path, &chain(20)).unwrap();
    assert_eq!(bicraft_sqlite_cell(&r.rows.get(0, 0)), "integer 20");
    let e = bicraft_sqlite(&o, &path, &chain(200)).unwrap_err();
    assert!(e.contains("nested"), "{e}");
    // subqueries nested past the parser's depth are an error, not a stack overflow
    let nest = |n: usize| format!("SELECT {}1{} AS x", "(SELECT ".repeat(n), ")".repeat(n));
    let r = bicraft_sqlite(&o, &path, &nest(10)).unwrap();
    assert_eq!(bicraft_sqlite_cell(&r.rows.get(0, 0)), "integer 1");
    let e = bicraft_sqlite(&o, &path, &nest(500)).unwrap_err();
    assert!(e.contains("nested"), "{e}");
    // a chain of operators inside a subquery counts toward its expression's depth
    let deep = format!("SELECT (SELECT {}) AS x", vec!["1"; 9_000].join(" + "));
    let e = bicraft_sqlite(&o, &path, &deep).unwrap_err();
    assert!(e.contains("operations deep"), "{e}");
}

#[test]
fn sqlite_views_that_name_each_other_stop_at_the_nesting_bound() {
    let dir = crate::tempdir::TempDir::new("mq-localsql-sqlite-loop");
    let path = dir.join("loop.db");
    let con = rusqlite::Connection::open(&path).unwrap();
    // SQLite keeps each view's text without checking it; a later DROP and CREATE makes a loop
    con.execute_batch(
        "CREATE TABLE t (x);
         CREATE VIEW a AS SELECT * FROM t;
         CREATE VIEW b AS SELECT * FROM a;
         DROP TABLE t;
         CREATE VIEW t AS SELECT * FROM b;",
    )
    .unwrap();
    drop(con);
    let e = bicraft_sqlite(&opts(&dir), &path, "SELECT * FROM a").unwrap_err();
    assert!(e.contains("nest"), "{e}");
}

// ---------------------------------------------------------------------------------------------
// DuckDB

fn duck_setup(label: &str) -> (crate::tempdir::TempDir, SourceOptions, std::path::PathBuf) {
    duck_file(label, "localsql")
}

/// A folder the evaluator may read, holding the DuckDB fixture `name`.
fn duck_file(label: &str, name: &str) -> (crate::tempdir::TempDir, SourceOptions, std::path::PathBuf) {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../duckdb/tests/fixtures");
    let gz = std::fs::read(fixtures.join(format!("{name}.duckdb.gz"))).unwrap();
    let bytes = miniz_oxide::inflate::decompress_to_vec(&gz[10..gz.len() - 8]).unwrap();
    let dir = crate::tempdir::TempDir::new(label);
    let path = dir.join(format!("{name}.duckdb"));
    std::fs::write(&path, bytes).unwrap();
    let o = opts(&dir);
    (dir, o, path)
}

fn bicraft_duck(o: &SourceOptions, path: &std::path::Path, sql: &str) -> Result<Rel, String> {
    let mut interp = Interp::new(o, Vec::new());
    super::lib::duckdb::sql_rel(&mut interp, path.to_str().unwrap(), sql).map_err(|e| message(&e))
}

/// Whether BIcraft's value is DuckDB's, printed by its shell's JSON mode as `json`, in a column
/// of type `ty`.
fn duck_matches(v: &Val, json: &serde_json::Value, ty: &str) -> bool {
    use serde_json::Value as J;
    match (v, json) {
        (Val::Null, J::Null) => true,
        (Val::Bool(b), J::Bool(j)) => ty == "BOOLEAN" && b == j,
        // DuckDB prints a HUGEINT as a string
        (Val::Int(i, t, _), J::String(j)) => {
            t.name() == ty && ty.contains("HUGEINT") && j.parse::<i128>() == Ok(*i)
        }
        (Val::Int(i, t, _), J::Number(n)) => {
            t.name() == ty
                && match (n.as_i64(), n.as_u64()) {
                    (Some(j), _) => *i == i128::from(j),
                    (None, Some(j)) => *i == i128::from(j),
                    _ => n.as_f64().is_some_and(|f| *i as f64 == f),
                }
        }
        (Val::Real(r), J::Number(n)) => ty == "DOUBLE" && n.as_f64() == Some(*r),
        (Val::Float(r), J::Number(n)) => ty == "FLOAT" && n.as_f64() == Some(f64::from(*r)),
        (Val::Dec(x, s), J::String(j)) => {
            ty.starts_with("DECIMAL(")
                && ty.ends_with(&format!(",{s})"))
                && parse_decimal(j) == Some((*x, *s))
        }
        (Val::Text(t), J::String(j)) => ty == "VARCHAR" && **t == **j,
        (Val::Date(d), J::String(j)) => ty == "DATE" && parse_date(j) == Some(*d),
        (Val::Ts(us), J::String(j)) => ty == "TIMESTAMP" && parse_timestamp(j) == Some(*us),
        (Val::Interval(_), J::String(j)) => ty == "INTERVAL" && duck_text(v).unwrap().as_deref() == Some(j),
        (Val::Time(_), J::String(j)) => ty == "TIME" && duck_text(v).unwrap().as_deref() == Some(j),
        (Val::Other(super::value::Value::Text(t), _), J::String(j)) => ty.starts_with("ENUM(") && **t == **j,
        _ => false,
    }
}

/// DuckDB's recorded answers: stage 1 (`localsql-answers.json`), stage 2 (subqueries, `WITH`,
/// window functions: `localsql-answers2.json`), stage 3 (names and functions:
/// `localsql-answers3.json`), `INTERVAL` arithmetic with `GREATEST`/`LEAST` over NULL columns
/// (`localsql-answers4.json`), set operators, `USING`, `QUALIFY`, `EXCLUDE` and what an aggregate
/// takes (`localsql-answers6.json`), `INTERVAL` results with typed literals
/// (`localsql-answers7.json`), and decimals of several scales in an aggregate with `ROUND`'s extremes
/// (`localsql-answers8.json`), and `RIGHT`, `FULL` and `NATURAL` joins with named windows and `GROUPS`
/// (`localsql-answers9.json`), and `UNION BY NAME`, `REPLACE`, `RENAME`, and the names of windows and subqueries
/// (`localsql-answers10.json`), and the parts of dates, the pieces of texts, `MEDIAN`, `LIKE … ESCAPE` and
/// `WITH RECURSIVE` (`localsql-answers11.json`).
fn duck_answers() -> Vec<serde_json::Value> {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../duckdb/tests/fixtures");
    let mut all = Vec::new();
    for (file, at_least) in [
        ("localsql-answers.json", 80),
        ("localsql-answers2.json", 25),
        ("localsql-answers3.json", 9),
        ("localsql-answers4.json", 0),
        ("localsql-answers5.json", 0),
        ("localsql-answers6.json", 0),
        ("localsql-answers7.json", 0),
        ("localsql-answers8.json", 0),
        ("localsql-answers9.json", 0),
        ("localsql-answers10.json", 0),
        ("localsql-answers11.json", 0),
    ] {
        let text = std::fs::read_to_string(fixtures.join(file)).unwrap();
        let answers: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
        assert!(answers.len() > at_least, "{file}");
        all.extend(answers);
    }
    all
}

#[test]
fn duckdb_statements_give_what_duckdb_gave() {
    let (_dir, o, path) = duck_setup("mq-localsql-duckdb");
    let answers = duck_answers();
    let mut wrong = Vec::new();
    for a in &answers {
        let sql = a["sql"].as_str().unwrap();
        let got = bicraft_duck(&o, &path, sql);
        if let Some(e) = a.get("error") {
            if let Ok(r) = got {
                wrong.push(format!("{sql}\n  DuckDB: {e}\n  BIcraft: {:?}", r.rows));
            }
            continue;
        }
        let rel = match got {
            Ok(r) => r,
            Err(e) => {
                wrong.push(format!("{sql}\n  BIcraft: {e}"));
                continue;
            }
        };
        let cols = a["columns"].as_array().unwrap();
        let names: Vec<&str> = cols.iter().map(|c| c["name"].as_str().unwrap()).collect();
        let types: Vec<&str> = cols.iter().map(|c| c["type"].as_str().unwrap()).collect();
        let rows = a["rows"].as_array().unwrap();
        let got_names: Vec<&str> = rel.cols.iter().map(|c| &*c.name).collect();
        let same = got_names == names
            && rel.rows.len() == rows.len()
            && rel.rows.iter().zip(rows).all(|(g, w)| {
                let w: Vec<&serde_json::Value> = w.as_object().unwrap().values().collect();
                g.len() == w.len()
                    && g.iter()
                        .zip(w)
                        .zip(&types)
                        .all(|((g, w), ty)| duck_matches(g, w, ty))
            });
        if !same {
            wrong.push(format!(
                "{sql}\n  DuckDB:  {names:?} {types:?} {rows:?}\n  BIcraft: {got_names:?} {:?}",
                rel.rows
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn duckdb_views_load_in_the_navigator_and_odbc_query_runs_statements() {
    let (_dir, o, path) = duck_setup("mq-localsql-duckdb-m");
    let c = super::sources::text_literal(&super::navigate::duckdb_connection(path.to_str().unwrap()));
    let nav = format!("Odbc.DataSource({c})");
    let view = |schema: &str, name: &str| {
        format!("{nav}{{[Schema = \"{schema}\", Item = \"{name}\", Kind = \"View\"]}}[Data]")
    };
    eq(
        &o,
        &format!("{}[total]", view("main", "per_city")),
        "{0.99, -7.05, 112.5, 3.33, null}",
    );
    eq(
        &o,
        &format!("Table.Schema({})[TypeName]", view("main", "per_city")),
        "{\"Text.Type\", \"Int64.Type\", \"Double.Type\", \"Decimal.Type\"}",
    );
    eq(
        &o,
        &format!("Table.ColumnNames({})", view("main", "unnamed")),
        "{\"(id + 1)\", \"lower(\"\"name\"\")\"}",
    );
    // an unqualified name in a view of the schema sales is the table of sales
    eq(
        &o,
        &format!("List.Sort({}[label])", view("sales", "region_list")),
        "{null, \"L:Lyon\", \"P:Paris\"}",
    );
    // row_number() over the six distinct ids is each id's place
    eq(
        &o,
        &format!("{}[r]", view("main", "ranked")),
        "{1, 2, 3, 4, 5, 6}",
    );
    eq(
        &o,
        &format!(
            "Odbc.Query({c}, \"SELECT name, age FROM adults WHERE name <> 'Dee' ORDER BY age, id\")[name]"
        ),
        "{\"éva\", \"Ann\"}",
    );
    // an expression without AS takes the name DuckDB prints for it; one whose printing BIcraft
    // does not reproduce is refused, naming the construct
    eq(
        &o,
        &format!("Table.ColumnNames(Odbc.Query({c}, \"SELECT id + 1, lower(name) FROM people\"))"),
        "{\"(id + 1)\", \"lower(\"\"name\"\")\"}",
    );
    let e = fails(&o, &format!("Odbc.Query({c}, \"SELECT id * 1e3 FROM people\")"));
    assert!(e.contains("number literal") && e.contains("AS"), "{e}");
    eq(
        &o,
        &format!("Table.RowCount(Odbc.Query({c}, \"SELECT * FROM sales.regions\"))"),
        "3",
    );
}

#[test]
fn duckdb_views_run_as_typed_with_the_names_of_their_database() {
    // make-v2.0.1.sql: views made while the file was attached as `wh`, and what DuckDB v2.0.1
    // answers to `FROM <view>`; the file's own name is localsql2
    let (_dir, o, path) = duck_file("mq-localsql-duckdb-typed", "localsql2");
    let c = super::sources::text_literal(&super::navigate::duckdb_connection(path.to_str().unwrap()));
    let view = |schema: &str, name: &str| {
        format!("Odbc.DataSource({c}){{[Schema = \"{schema}\", Item = \"{name}\", Kind = \"View\"]}}[Data]")
    };
    let all = "{{0, \"n0\"}, {1, \"n1\"}, {2, \"n0\"}, {3, \"n1\"}, {4, \"n0\"}}";
    for (schema, name, columns, rows) in [
        ("main", "whole", "\"i\", \"s\"", all),
        ("main", "from_first", "\"i\", \"s\"", all),
        (
            "main",
            "renamed",
            "\"i\", \"The Name\"",
            "{{3, \"n1\"}, {4, \"n0\"}}",
        ),
        ("mart", "listed", "\"a\", \"v\"", "{{0, 0}, {1, 10}, {2, 20}}"),
        ("main", "from_select", "\"j\"", "{{1}, {2}}"),
        (
            "main",
            "by_all",
            "\"s\", \"n\", \"total\"",
            "{{\"n0\", 3, 6}, {\"n1\", 2, 4}}",
        ),
        ("main", "all_rows", "\"n\"", "{{5}}"),
        ("main", "kinds", "\"s\"", "{{\"n0\"}, {\"n1\"}}"),
    ] {
        let v = view(schema, name);
        eq(&o, &format!("Table.ColumnNames({v})"), &format!("{{{columns}}}"));
        eq(&o, &format!("Table.ToRows({v})"), rows);
    }
    // another database's table is not this file's table of the same name
    let e = fails(&o, &view("main", "elsewhere"));
    assert!(
        e.contains("other.main.t") && e.contains("another database"),
        "{e}"
    );
    // a statement may name the file's own database
    eq(
        &o,
        &format!("Odbc.Query({c}, \"SELECT v FROM localsql2.mart.u WHERE k = 1\")[v]"),
        "{10}",
    );
}

#[test]
fn duckdb_constructs_outside_the_subset_are_refused_by_name() {
    let (_dir, o, path) = duck_setup("mq-localsql-duckdb-refused");
    for (sql, named) in [
        ("SELECT DISTINCT ON (city) city FROM people", "DISTINCT ON"),
        // (the word is no alias of `people`, which would make it an inner join)
        ("SELECT name FROM people ANTI JOIN orders USING (id)", "ANTI JOIN"),
        ("SELECT name FROM people SEMI JOIN orders USING (id)", "SEMI JOIN"),
        ("SELECT name FROM people ASOF JOIN orders USING (id)", "ASOF JOIN"),
        (
            "SELECT name FROM people POSITIONAL JOIN orders",
            "POSITIONAL JOIN",
        ),
        (
            "WITH RECURSIVE t(n) AS (SELECT 1.5 UNION ALL SELECT n * 2 FROM t WHERE n < 9) SELECT * FROM t",
            "DECIMAL then DECIMAL",
        ),
        (
            "WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT n * 2.5 FROM t WHERE n < 50) SELECT * FROM t",
            "recursive WITH",
        ),
        (
            "WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT max(n) FROM t) SELECT * FROM t",
            "an aggregate",
        ),
        (
            "WITH t(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM t WHERE n < 9) SELECT * FROM t",
            "names itself",
        ),
        (
            "SELECT (WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM t WHERE n < 4) SELECT sum(n) FROM t)",
            "WITH RECURSIVE",
        ),
        ("SELECT median(name) AS m FROM people", "MEDIAN of VARCHAR"),
        ("SELECT median(id) OVER () AS m FROM people", "MEDIAN()"),
        ("SELECT total(id) AS m FROM people", "TOTAL()"),
        (
            "SELECT date_part(name, born) AS m FROM people",
            "DATE_PART() of a part",
        ),
        ("SELECT hour(active) AS m FROM people", "HOUR() of BOOLEAN"),
        (
            "SELECT id, sum(score) OVER (ORDER BY id) AS s FROM people",
            "SUM() of DOUBLE values over a window",
        ),
        (
            "SELECT id, ntile('2') OVER () AS s FROM people",
            "NTILE() with a VARCHAR",
        ),
        (
            "SELECT id FROM people WHERE id IN (SELECT name FROM people)",
            "VARCHAR",
        ),
        ("SELECT *, 1 AS n FROM people GROUP BY ALL", "GROUP BY ALL with *"),
        ("SELECT id FROM people QUALIFY id > 1", "QUALIFY"),
        (
            "SELECT city FROM people GROUP BY city QUALIFY rank() OVER (ORDER BY city) = 1",
            "QUALIFY in an aggregate",
        ),
        ("SELECT * EXCLUDE (id, zz) FROM people", "`zz` to EXCLUDE"),
        ("SELECT * EXCLUDE (code, name) FROM sales.regions", "no column"),
        (
            "SELECT * REPLACE (1 AS id) FROM people p JOIN orders o ON p.id = o.person",
            "two tables",
        ),
        ("SELECT * LIKE 'n%' FROM people", "* LIKE"),
        (
            "SELECT p.id FROM people p JOIN people q ON p.id = q.id JOIN orders o USING (id)",
            "ambiguous",
        ),
        (
            "SELECT id FROM people INTERSECT BY NAME SELECT id FROM orders",
            "BY NAME",
        ),
        ("SELECT id FROM people UNION SELECT name FROM people", "VARCHAR"),
        ("SELECT string_agg(name, city) AS s FROM people", "separator"),
        (
            "SELECT string_agg(DISTINCT city, ',' ORDER BY id) AS s FROM people",
            "ordered by",
        ),
        (
            "SELECT string_agg(name ORDER BY ALL) AS s FROM people",
            "ORDER BY ALL",
        ),
        ("SELECT name FROM people ORDER BY name COLLATE NOCASE", "COLLATE"),
        ("SELECT * FROM read_csv('x.csv')", "table function"),
        (
            "SELECT * FROM people p ASOF JOIN orders o ON o.person = p.id",
            "ASOF",
        ),
        ("SELECT id FROM people WHERE name SIMILAR TO 'A.*'", "SIMILAR"),
        ("SELECT id FROM people WHERE id IN ()", "IN ()"),
        ("SELECT id FROM people WHERE name = 1", "VARCHAR"),
        ("SELECT list_value(1, 2) AS l", "LIST_VALUE()"),
        ("SELECT TIMESTAMPTZ '2000-01-01' AS t", "TIMESTAMPTZ '…'"),
        (
            "SELECT born + INTERVAL '1.5 months' AS s FROM people",
            "'1.5 months'",
        ),
        (
            "SELECT born + INTERVAL (active) DAY AS s FROM people",
            "amount of BOOLEAN",
        ),
        (
            "SELECT INTERVAL 1 DAY * 1.5 AS s",
            "INTERVAL arithmetic on DECIMAL",
        ),
        ("SELECT seen + 1 AS s FROM people", "arithmetic on TIMESTAMP"),
        ("SELECT sum(seen - born) AS s FROM people", "SUM of INTERVAL"),
        (
            "SELECT name + INTERVAL 1 DAY AS s FROM people",
            "INTERVAL arithmetic on VARCHAR",
        ),
        (
            "SELECT INTERVAL 1 DAY - born AS s FROM people",
            "from an INTERVAL",
        ),
        ("SELECT trim(id) AS t FROM people", "TRIM() of integer"),
        ("SELECT concat(score) AS c FROM people", "CONCAT() of DOUBLE"),
        ("SELECT year('2024-01-02') AS y", "YEAR() of VARCHAR"),
        ("SELECT date_trunc('decade', born) AS d FROM people", "'decade'"),
        ("SELECT strftime(seen, '%n') AS s FROM people", "%n"),
        ("SELECT strftime(seen, '%z') AS s FROM people", "%z"),
        ("SELECT greatest(age, 'a') AS g FROM people", "GREATEST"),
        ("SELECT typeof(age) AS t FROM people", "TYPEOF()"),
        ("SELECT max(age, 1) AS m FROM people", "MAX()"),
        ("SELECT now() AS n", "NOW()"),
        ("SELECT date('2024-01-01') AS d", "DATE()"),
        // a column without AS whose name DuckDB prints in a way BIcraft does not reproduce
        (
            "SELECT (SELECT id FROM (SELECT * EXCLUDE (name, city) FROM people) LIMIT 1)",
            "several columns",
        ),
        ("SELECT 1e3", "1e3"),
    ] {
        match bicraft_duck(&o, &path, sql) {
            Ok(r) => panic!("{sql} ran: {} rows", r.rows.len()),
            Err(e) => assert!(e.contains(named), "{sql}: {e}"),
        }
    }
}

/// The generated columns of DuckDB files, which hold their expressions as trees and no values: what DuckDB itself gave for
/// each (`generated.csv`), from the files of two releases; an error cell, saying why, for what BIcraft does not run.
#[test]
fn duckdb_generated_columns_are_computed() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../duckdb/tests/fixtures");
    let bytes = std::fs::read(fixtures.join("generated.csv")).unwrap();
    let options = crate::csv::CsvOptions {
        has_header: true,
        infer_types: false,
        ..crate::csv::CsvOptions::default()
    };
    let given = crate::csv::read_csv(&bytes, &options).unwrap();
    let text = |v: &crate::CellValue| match v {
        crate::CellValue::Text(t) => t.to_string(),
        other => panic!("{other:?}"),
    };
    let not_run = ["dist", "narrow", "digest"];
    for file in ["generated", "generated2"] {
        let (_dir, o, path) = duck_file("mq-localsql-generated", file);
        for c in given
            .columns()
            .iter()
            .filter(|c| !not_run.contains(&c.name.as_str()))
        {
            let name = c.name.replace('"', "\"\"");
            // (BIcraft gives no text of a DOUBLE)
            let real = c.values.first().map(text).as_deref() == Some("DOUBLE");
            let sql = match real {
                true => format!("SELECT \"{name}\" AS v FROM g ORDER BY id"),
                false => format!("SELECT CAST(\"{name}\" AS VARCHAR) AS v FROM g ORDER BY id"),
            };
            let rel = bicraft_duck(&o, &path, &sql).unwrap_or_else(|e| panic!("{file} {name}: {e}"));
            // (the first row of the file says the types)
            let wanted = c.values.iter().skip(1).map(text).map(|t| match t.parse::<f64>() {
                Ok(x) if real => format!("{x:?}"),
                _ => t,
            });
            let wanted: Vec<String> = wanted.collect();
            let got = rel.rows.iter().map(|r| match &r[0] {
                Val::Null => "\\N".to_string(),
                Val::Text(t) => t.to_string(),
                Val::Real(x) => format!("{x:?}"),
                other => panic!("{file} {name}: {other:?}"),
            });
            assert_eq!(got.collect::<Vec<_>>(), wanted, "{file} {name}");
        }
        let c = super::sources::text_literal(&super::navigate::duckdb_connection(path.to_str().unwrap()));
        let table = format!("Odbc.Query({c}, \"SELECT * FROM g\")");
        eq(&o, &format!("{table}[twice]"), "{2, 4, 6, 8}");
        let kinds = format!(
            "Table.SelectRows(Table.Schema({table}), each List.Contains({{\"total\", \"label\", \"again\"}}, [Name]))"
        );
        eq(
            &o,
            &format!("{kinds}[TypeName]"),
            "{\"Decimal.Type\", \"Text.Type\", \"DateTime.Type\"}",
        );
        for (column, why) in [
            ("dist", "IS DISTINCT FROM"),
            ("narrow", "FLOAT"),
            ("digest", "MD5"),
        ] {
            let message = format!("(try {table}{{0}}[{column}])[Error][Message]");
            eq(
                &o,
                &format!(
                    "let m = {message} in Text.Contains(m, \"{why}\") and Text.Contains(m, \"`{column}`\")"
                ),
                "true",
            );
        }
    }
}

#[test]
fn duckdb_statements_stay_within_the_caps() {
    let (_dir, mut o, path) = duck_setup("mq-localsql-duckdb-caps");
    o.limits.max_rows = 40;
    let e = bicraft_duck(
        &o,
        &path,
        "SELECT a.id FROM people a JOIN people b ON true JOIN people c ON true",
    )
    .unwrap_err();
    assert!(e.contains("rows"), "{e}");
    assert!(bicraft_duck(&o, &path, "SELECT a.id FROM people a JOIN people b ON true").is_ok());
}

#[test]
fn duckdb_columns_with_a_collation_are_not_compared_by_their_bytes() {
    // `n VARCHAR COLLATE NOCASE`: DuckDB finds two rows where n = 'ANN'
    let (_dir, o, path) = duck_file("mq-localsql-duckdb-collated", "collated");
    for sql in [
        "SELECT k FROM t WHERE n = 'ANN'",
        "SELECT k FROM t WHERE n IN ('ANN')",
        "SELECT k FROM t ORDER BY n",
        "SELECT n, count(*) AS c FROM t GROUP BY n",
        "SELECT DISTINCT n FROM t",
        "SELECT max(n) AS m FROM t",
        "SELECT p FROM t UNION SELECT n FROM t",
        "SELECT rank() OVER (ORDER BY n) AS r FROM t",
        "SELECT a.k FROM t a JOIN t b USING (n)",
    ] {
        let e = bicraft_duck(&o, &path, sql).unwrap_err();
        assert!(e.contains("collation"), "{sql}: {e}");
    }
    for (sql, rows) in [
        ("SELECT n FROM t WHERE p <> 'ann'", 2),
        ("SELECT upper(n) AS u FROM t", 3),
    ] {
        assert_eq!(bicraft_duck(&o, &path, sql).unwrap().rows.len(), rows, "{sql}");
    }
}

/// G460: a `COALESCE`, a `CASE` and the greatest of values have one scale, whichever is taken. The answers are DuckDB
/// 2.0.1's own, asked on 2026-12-31.
#[test]
fn a_decimal_among_whole_numbers_keeps_its_scale() {
    let (_dir, o, path) = duck_file("duck-scales", "localsql");
    let of = "FROM (SELECT CAST(NULL AS DECIMAL(9,2)) AS x UNION ALL SELECT 7.5) t ORDER BY 1";
    for (what, want) in [
        ("COALESCE(x, 0)", ["0.00", "7.50"]),
        ("CASE WHEN x IS NULL THEN 1 ELSE x END", ["1.00", "7.50"]),
        ("greatest(x, 3)", ["3.00", "7.50"]),
        ("COALESCE(x, 1.5)", ["1.50", "7.50"]),
        ("COALESCE(x, 1.123)", ["1.123", "7.500"]),
        ("COALESCE(x, 0) * 2", ["0.00", "15.00"]),
    ] {
        for sql in [
            format!("SELECT CAST({what} AS VARCHAR) AS a {of}"),
            format!("SELECT CAST(y AS VARCHAR) AS a FROM (SELECT {what} AS y {of}) ORDER BY 1"),
        ] {
            let rel = bicraft_duck(&o, &path, &sql).unwrap();
            let got: Vec<String> = rel
                .rows
                .iter()
                .map(|r| match &r[0] {
                    Val::Text(t) => t.to_string(),
                    v => panic!("{sql}: {v:?}"),
                })
                .collect();
            let mut want = want.map(String::from).to_vec();
            want.sort();
            assert_eq!(got, want, "{sql}");
        }
    }
}
