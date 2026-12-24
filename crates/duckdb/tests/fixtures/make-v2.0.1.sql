-- Makes the storage version 69 fixtures of crates/duckdb from synthetic data (see SOURCE.txt).
-- Run from this folder with DuckDB's command-line shell v2.0.1, then compress each file:
--     duckdb < make-v2.0.1.sql && gzip -9 -n storage69.duckdb v2.duckdb v2.duckdb.wal localsql2.duckdb

-- storage69.duckdb: the tables of storage65.duckdb to storage68.duckdb (make.sql)
SET threads = 1;
ATTACH 'storage69.duckdb' AS f (BLOCK_SIZE 16384, ROW_GROUP_SIZE 2048);
CREATE TABLE f.t AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 9 = 0 THEN NULL ELSE ['red', 'green', 'blue'][range % 3 + 1] END AS colour,
    CASE WHEN range % 4 = 0 THEN NULL ELSE 'customer ' || (range % 700) || ' of the northern sales region' END AS customer,
    'order ' || range || ' placed on day ' || (range % 365) AS label,
    CASE range % 5 WHEN 0 THEN NULL WHEN 1 THEN '' ELSE 'e' || (range % 7) END AS e,
    range::DOUBLE * 0.5 AS x
FROM range(3000);
CREATE SCHEMA f.sales;
CREATE TABLE f.sales.orders AS SELECT range::INTEGER AS id, 'item ' || range AS item FROM range(10);
USE f;
CREATE VIEW v AS SELECT * FROM t;
CREATE VIEW sales.big AS SELECT id FROM sales.orders WHERE id > 5;
CHECKPOINT;
USE memory;
DETACH f;

-- v2.duckdb: what storage version 69 writes that earlier ones do not, then changes left in the
-- .wal: INTERVAL statistics and constants, TIMESTAMPTZ_NS, a schema inside a schema, a trigger,
-- row ids that keep their gap once whole row groups of deleted rows are gone, a view with every
-- kind of expression the catalog may hold
ATTACH 'v2.duckdb' AS f (BLOCK_SIZE 16384, ROW_GROUP_SIZE 2048);
USE f;
CREATE TABLE k AS SELECT
    range::INTEGER AS n,
    INTERVAL '14 months 3 days 4 seconds' AS same,
    CASE WHEN range % 7 = 0 THEN NULL
         ELSE to_months((range % 5)::INTEGER) + to_days((range % 3)::INTEGER) END AS span,
    make_timestamp_ns(range * 1000000007)::TIMESTAMPTZ_NS AS at,
    CASE WHEN range % 3 = 0 THEN NULL ELSE {'a': range % 4, 'b': ['x' || range, NULL]} END AS nested
FROM range(2500);
CREATE TABLE gap AS SELECT range::INTEGER AS i, 'row ' || range AS s FROM range(8192);
CREATE SCHEMA outside;
CREATE SCHEMA outside.inside;
CREATE TABLE outside.inside.t AS SELECT 7 AS a;
CREATE SEQUENCE seq START 5;
CREATE TYPE mood AS ENUM ('sad', 'happy');
CREATE TABLE parent (id INTEGER PRIMARY KEY, m mood DEFAULT 'happy', twice INTEGER GENERATED ALWAYS AS (id * 2));
CREATE TABLE child (id INTEGER REFERENCES parent (id), q DOUBLE DEFAULT 0.5 CHECK (q > 0 AND q BETWEEN 0 AND 1e3));
INSERT INTO parent (id) SELECT range FROM range(3);
INSERT INTO child (id) VALUES (1), (2);
CREATE MACRO plus(a, b := 2) AS a + b;
CREATE TABLE audit (what VARCHAR);
CREATE TRIGGER noted AFTER INSERT ON child FOR EACH STATEMENT INSERT INTO audit VALUES ('child');
CREATE VIEW busy AS
    WITH w AS (SELECT * EXCLUDE (s) FROM gap WHERE i IN (1, 2, NULL) OR s LIKE 'row 5%'),
         r AS (SELECT i, lag(i, 1, 0) OVER (PARTITION BY i % 2 ORDER BY i DESC ROWS 2 PRECEDING) AS l FROM w)
    SELECT CASE WHEN r.i > 3 THEN CAST(r.i AS VARCHAR) ELSE 'low' END AS c, sum(r.l) FILTER (WHERE r.l > 1) AS f,
        (SELECT max(id) FROM parent) AS m, list_transform([1, 2], lambda x: x + 1) AS q, DATE '2024-01-02' AS d
    FROM r LEFT JOIN child ON child.id = r.i GROUP BY ALL HAVING count(*) > 0 ORDER BY 1 LIMIT 10;
CHECKPOINT;
-- the first two row groups go away; the rows that stay keep their ids, 4096 and on
DELETE FROM gap WHERE i < 4096 OR i = 5000;
CHECKPOINT;
SET wal_autocheckpoint = '1TB';
PRAGMA disable_checkpoint_on_shutdown;
UPDATE gap SET s = 'changed' WHERE i IN (4096, 8191);
UPDATE gap SET s = NULL WHERE i = 6000;
DELETE FROM gap WHERE i IN (4097, 7000);
INSERT INTO gap VALUES (9000, 'added'), (9001, NULL), (9002, 'dropped');
DELETE FROM gap WHERE i = 9002;
UPDATE gap SET s = 'added, changed' WHERE i = 9000;
ALTER TABLE gap ADD COLUMN c INTEGER DEFAULT -5;
ALTER TABLE gap ADD COLUMN d DECIMAL(5, 2) DEFAULT 1.5;
ALTER TABLE gap ADD COLUMN x DOUBLE DEFAULT 0.1;
ALTER TABLE gap ADD COLUMN b BIGINT DEFAULT CAST(3 AS BIGINT);
ALTER TABLE gap ADD COLUMN t VARCHAR DEFAULT 'it''s';
ALTER TABLE gap ALTER COLUMN i TYPE BIGINT;
ALTER TABLE gap RENAME COLUMN s TO name;
ALTER TABLE gap RENAME TO kept;
CREATE SCHEMA outside.later;
CREATE TABLE outside.later.u (a VARCHAR, l VARCHAR[], n STRUCT(p BLOB));
INSERT INTO outside.later.u VALUES ('é', ['a', NULL, ''], {'p': 'z'::BLOB}), (NULL, NULL, NULL), ('', [], {'p': NULL});
INSERT INTO outside.inside.t VALUES (8);
INSERT INTO k SELECT n + 2500, same, span, "at", nested FROM k WHERE n < 3;
CREATE VIEW outside.later.w (first) AS SELECT a, 1 AS one FROM outside.later.u;
CREATE SCHEMA gone;
CREATE TABLE gone.t (a INTEGER);
DROP TABLE gone.t;
DROP SCHEMA gone;
DROP VIEW busy;
DROP TRIGGER noted ON child;
SELECT count(*), sum(i), count(name), min(i) FROM kept;
USE memory;
DETACH f;

-- localsql2.duckdb: views as people type them, which DuckDB records as typed, made while the file
-- was attached as wh (crates/data, m/tests_local_sql.rs)
RESET wal_autocheckpoint;
ATTACH 'localsql2.duckdb' AS wh (BLOCK_SIZE 16384);
CREATE TABLE wh.t AS SELECT range::INTEGER AS i, 'n' || (range % 2) AS s FROM range(5);
CREATE SCHEMA wh.mart;
CREATE TABLE wh.mart.u AS SELECT range::INTEGER AS k, range::INTEGER * 10 AS v FROM range(3);
CREATE VIEW wh.whole AS SELECT * FROM wh.t;
create or replace view wh.renamed as select i, s as "The Name" from wh.main.t where i > 2; -- as typed
CREATE VIEW "wh"."mart"."listed" (a) AS (SELECT k, v FROM "wh"."mart"."u");
USE wh;
CREATE VIEW from_first AS FROM t;
CREATE VIEW from_select AS FROM t SELECT i + 1 AS j WHERE i < 2;
CREATE VIEW by_all AS SELECT s, count(*) AS n, sum(i)::INTEGER AS total FROM t GROUP BY ALL ORDER BY s;
CREATE VIEW all_rows AS SELECT count(*) AS n FROM t GROUP BY ALL;
CREATE VIEW kinds AS SELECT s FROM t GROUP BY ALL ORDER BY s;
USE memory;
ATTACH ':memory:' AS other;
CREATE TABLE other.t AS SELECT 99 AS i;
CREATE VIEW wh.elsewhere AS SELECT i FROM other.main.t;
CHECKPOINT wh;
.quit
