-- Makes the DuckDB fixtures of crates/duckdb from synthetic data (see SOURCE.txt).
-- Run from this folder with DuckDB's command-line shell, then compress each file:
--     duckdb -c ".read make.sql" && gzip -9 -n *.duckdb *.wal
-- Files use 16 KiB blocks to stay small (64 KiB where BitPacking needs room); the storage
-- version stays 64. chimp.duckdb comes from make-v0.9.2.sql, run with an older shell.

-- types.duckdb: every type the reader decodes, uncompressed, with a row of NULLs
SET force_compression = 'uncompressed';
ATTACH 'types.duckdb' AS f (BLOCK_SIZE 16384);
CREATE TABLE f.types (
    b BOOLEAN, ti TINYINT, si SMALLINT, i INTEGER, bi BIGINT, hi HUGEINT,
    ut UTINYINT, us USMALLINT, ui UINTEGER, ub UBIGINT, uh UHUGEINT,
    fl FLOAT, d DOUBLE,
    dec4 DECIMAL(4,1), dec9 DECIMAL(9,2), dec18 DECIMAL(18,3), dec38 DECIMAL(38,10),
    s VARCHAR, bl BLOB, dt DATE, tm TIME, ts TIMESTAMP, tz TIMESTAMPTZ,
    ts_s TIMESTAMP_S, ts_ms TIMESTAMP_MS);
INSERT INTO f.types VALUES
    (true, -128, -32768, -2147483648, -9223372036854775808, -170141183460469231731687303715884105728,
     0, 0, 0, 0, 0,
     -1.5, -2.25,
     -999.9, -9999999.99, -999999999999999.999, -1234567890123456789012345678.0123456789,
     '', '\x00\xFF'::BLOB, DATE '1900-01-01', TIME '00:00:00', TIMESTAMP '1900-01-01 00:00:00',
     TIMESTAMPTZ '1970-01-01 00:00:00+00', TIMESTAMP_S '1900-01-01 00:00:00', TIMESTAMP_MS '1900-01-01 00:00:00.001'),
    (false, 127, 32767, 2147483647, 9223372036854775807, 170141183460469231731687303715884105727,
     255, 65535, 4294967295, 18446744073709551615, 340282366920938463463374607431768211455,
     3.5, 1e300,
     12.3, 1234.56, 123456789.123, 1.5,
     'héllo, wörld', 'abc'::BLOB, DATE '2024-02-29', TIME '23:59:59.999999', TIMESTAMP '2024-02-29 12:34:56.789012',
     TIMESTAMPTZ '2024-02-29 12:34:56.789012+00', TIMESTAMP_S '2024-02-29 12:34:56', TIMESTAMP_MS '2024-02-29 12:34:56.789'),
    (NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
     NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL);
CHECKPOINT f;
DETACH f;

-- One file per compression: c(n INTEGER, k BIGINT, t TINYINT, s VARCHAR) over 5000 rows.
-- n = the row number, NULL every 10th row; k and t follow per-file patterns; s repeats or varies.

-- Constant segments are chosen, not forced: every value of a column is the same
RESET force_compression;
ATTACH 'constant.duckdb' AS f (BLOCK_SIZE 16384);
CREATE TABLE f.c AS SELECT 7::INTEGER AS n, 42::BIGINT AS k, -3::TINYINT AS t, NULL::VARCHAR AS s FROM range(5000);
CHECKPOINT f;
DETACH f;

SET force_compression = 'rle';
ATTACH 'rle.duckdb' AS f (BLOCK_SIZE 16384);
CREATE TABLE f.c AS SELECT
    (range // 100)::INTEGER AS n,
    CASE WHEN range % 1000 < 500 THEN NULL ELSE (range // 250)::BIGINT END AS k,
    ((range // 7) % 5 - 2)::TINYINT AS t,
    NULL::VARCHAR AS s
FROM range(5000);
CHECKPOINT f;
DETACH f;

SET force_compression = 'bitpacking';
ATTACH 'bitpacking.duckdb' AS f (BLOCK_SIZE 65536);
CREATE TABLE f.c AS SELECT
    CASE WHEN range % 10 = 9 THEN NULL ELSE range::INTEGER END AS n,
    ((range * 7919) % 1000 - 500)::BIGINT AS k,
    ((range * 31) % 200 - 100)::TINYINT AS t,
    NULL::VARCHAR AS s,
    (range * 3 + range % 5 - 1000)::INTEGER AS d,
    (CASE WHEN range < 2048 THEN 5 ELSE -9 END)::SMALLINT AS c,
    (range * 1000003)::UBIGINT AS u
FROM range(5000);
CHECKPOINT f;
DETACH f;

SET force_compression = 'dictionary';
ATTACH 'dictionary.duckdb' AS f (BLOCK_SIZE 16384);
CREATE TABLE f.c AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 11 = 0 THEN NULL ELSE ['red', 'green', 'blue', '', 'ünïcode'][range % 5 + 1] END AS s
FROM range(5000);
CHECKPOINT f;
DETACH f;

SET force_compression = 'fsst';
ATTACH 'fsst.duckdb' AS f (BLOCK_SIZE 16384);
CREATE TABLE f.c AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 13 = 0 THEN NULL
         WHEN range % 17 = 0 THEN ''
         ELSE 'customer-' || range || '-' || ['north', 'south', 'east', 'west'][range % 4 + 1] END AS s
FROM range(5000);
CHECKPOINT f;
DETACH f;

SET force_compression = 'uncompressed';
ATTACH 'strings.duckdb' AS f (BLOCK_SIZE 16384);
CREATE TABLE f.c AS SELECT
    range::INTEGER AS n,
    CASE WHEN range = 3 THEN repeat('long-', 8000)
         WHEN range = 4 THEN NULL
         WHEN range = 6 THEN repeat('x', 5000)
         ELSE 'row ' || range END AS s
FROM range(10);
CHECKPOINT f;
DETACH f;

-- alp.duckdb: FLOAT and DOUBLE columns in ALP (table a) and ALPRD (table rd), and an ALP table
-- with deletes (table del); ALP and ALPRD need full-size (256 KiB) blocks. 5000 rows give each
-- segment four full 1024-value vectors and a last one of 904 values. Every value is computed
-- with IEEE arithmetic only (no transcendental functions), so the tests can recompute it.
SET force_compression = 'alp';
ATTACH 'alp.duckdb' AS f;
CREATE TABLE f.a AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 13 = 0 THEN NULL
         WHEN range % 401 = 7 THEN range::DOUBLE / 3.0
         WHEN range = 100 THEN 'inf'::DOUBLE
         WHEN range = 101 THEN '-0.0'::DOUBLE
         WHEN range = 102 THEN 'nan'::DOUBLE
         ELSE ((range * 7919) % 100000)::DOUBLE / 100.0 - 250.0 END AS x,
    CASE WHEN range % 17 = 0 THEN NULL
         WHEN range % 509 = 3 THEN (range::DOUBLE / 7.0)::FLOAT
         ELSE (((range * 104729) % 10000)::DOUBLE / 100.0)::FLOAT END AS f
FROM range(5000);
CREATE TABLE f.del AS SELECT range::INTEGER AS n, range::DOUBLE * 0.25 AS x FROM range(5000);
CHECKPOINT f;
DELETE FROM f.del WHERE n % 5 = 0 OR (n >= 1024 AND n < 2048);
SET force_compression = 'alprd';
CREATE TABLE f.rd AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 11 = 0 THEN NULL
         WHEN range % 97 = 5 THEN (range + 1)::DOUBLE / 7.0 * (1::BIGINT << (range % 60))::DOUBLE
         ELSE 1000.0 + range::DOUBLE / 7.0 END AS x,
    CASE WHEN range % 19 = 0 THEN NULL
         WHEN range % 89 = 1 THEN ((range + 1)::DOUBLE / 3.0 * (1::BIGINT << (range % 50))::DOUBLE)::FLOAT
         ELSE (10.0 + range::DOUBLE / 7.0)::FLOAT END AS f
FROM range(5000);
CHECKPOINT f;
SELECT t, column_name, segment_type, compression, count FROM (
    SELECT 'a' AS t, * FROM pragma_storage_info('f.a') UNION ALL
    SELECT 'del', * FROM pragma_storage_info('f.del') UNION ALL
    SELECT 'rd', * FROM pragma_storage_info('f.rd'));
DETACH f;

-- rowgroups.duckdb: three row groups of at most 2048 rows, then deletes
RESET force_compression;
ATTACH 'rowgroups.duckdb' AS f (BLOCK_SIZE 16384, ROW_GROUP_SIZE 2048);
CREATE TABLE f.big AS SELECT range::BIGINT AS id, (range % 1000)::INTEGER AS m FROM range(5000);
CREATE TABLE f.del AS SELECT range::INTEGER AS id FROM range(5000);
CHECKPOINT f;
DELETE FROM f.del WHERE id % 7 = 0;
DELETE FROM f.del WHERE id >= 2048 AND id < 4096;
CHECKPOINT f;
DETACH f;

-- catalog.duckdb: schemas, views, and catalog entries that hold no rows
ATTACH 'catalog.duckdb' AS f (BLOCK_SIZE 16384);
USE f;
CREATE TYPE mood AS ENUM ('sad', 'ok', 'happy');
CREATE SEQUENCE seq START 10 INCREMENT 5;
CREATE TABLE people (
    id INTEGER PRIMARY KEY,
    name VARCHAR NOT NULL DEFAULT 'anon',
    age INTEGER CHECK (age >= 0),
    twice INTEGER GENERATED ALWAYS AS (age * 2),
    feeling mood,
    tags VARCHAR[],
    place STRUCT(city VARCHAR, zip INTEGER),
    span INTERVAL,
    uid UUID);
INSERT INTO people (id, name, age, feeling, tags, place, span, uid) VALUES
    (1, 'Ada', 36, 'happy', ['a', 'b'], {'city': 'Lyon', 'zip': 69001}, INTERVAL 3 DAY, '00000000-0000-0000-0000-000000000001'),
    (2, 'Bob', NULL, 'sad', [], NULL, NULL, NULL),
    (3, 'Cy', 7, NULL, NULL, {'city': NULL, 'zip': 1}, INTERVAL 1 HOUR, NULL);
CREATE INDEX people_age ON people (age);
COMMENT ON TABLE people IS 'a commented table';
CREATE SCHEMA sales;
CREATE TABLE visits (person INTEGER REFERENCES people (id), day DATE);
INSERT INTO visits VALUES (1, DATE '2024-01-02');
CREATE TABLE sales.orders (id INTEGER, person INTEGER, amount DECIMAL(10,2));
INSERT INTO sales.orders VALUES (1, 1, 9.99), (2, 1, 100.00), (3, 3, 0.5);
CREATE TABLE measures AS SELECT (range / 7.0)::DOUBLE AS x FROM range(3000);
CREATE VIEW all_people AS SELECT * FROM people;
CREATE VIEW sales.all_orders AS SELECT * FROM sales.orders;
CREATE VIEW adults AS SELECT id, name FROM people WHERE age >= 18;
CREATE VIEW totals AS SELECT person, sum(amount) AS total FROM sales.orders GROUP BY person ORDER BY person LIMIT 10;
CREATE MACRO plus_one(x) AS x + 1;
CREATE MACRO first_people(n) AS TABLE SELECT * FROM people ORDER BY id LIMIT n;
CHECKPOINT f;
USE memory;
DETACH f;

-- localsql.duckdb: tables and views for BIcraft's SQL subset (crates/data, tests_local_sql.rs);
-- the answers DuckDB gives to the test queries are recorded in localsql-answers.json
ATTACH 'localsql.duckdb' AS f (BLOCK_SIZE 16384);
USE f;
CREATE TABLE people (id INTEGER, name VARCHAR, age INTEGER, city VARCHAR, score DOUBLE,
    born DATE, active BOOLEAN, tiny TINYINT, big BIGINT, price DECIMAL(9,2), small FLOAT,
    seen TIMESTAMP, mood ENUM('low', 'high'));
INSERT INTO people VALUES
    (1, 'Ann', 36, 'Paris', 2.5, DATE '1989-04-01', true, 1, 10000000000, 12.50, 1.5, TIMESTAMP '2024-01-05 10:00:00', 'high'),
    (2, 'bob', NULL, 'Lyon', 3.0, NULL, false, 127, -5, 0.99, NULL, NULL, 'low'),
    (3, 'Ćao', 7, NULL, NULL, DATE '2017-12-31', NULL, -128, 0, NULL, -0.25, TIMESTAMP '2024-02-01 08:30:00', NULL),
    (4, 'Dee', 52, 'Paris', -1.25, DATE '1973-01-15', true, 0, 9223372036854775807, 100.00, 2.0, TIMESTAMP '1999-12-31 23:59:59.5', 'low'),
    (5, 'éva', 18, 'lyon', 0.1, DATE '2007-06-30', false, NULL, NULL, 3.33, 0.1, NULL, 'high'),
    (6, NULL, 36, 'Nice', 10000000000.0, DATE '2000-02-29', true, 5, 42, -7.05, NULL, TIMESTAMP '2000-01-01 00:00:00', 'high');
CREATE TABLE orders (id INTEGER, person INTEGER, amount DECIMAL(10,2), qty INTEGER, note VARCHAR,
    placed TIMESTAMP);
INSERT INTO orders VALUES
    (10, 1, 9.99, 2, 'first', TIMESTAMP '2024-01-05 10:00:00'),
    (11, 1, 100, 1, NULL, TIMESTAMP '2024-02-01 08:30:00'),
    (12, 2, 0.5, 10, 'bulk', TIMESTAMP '2024-02-01 09:00:00'),
    (13, 4, 25.25, 3, 'x%y_z', TIMESTAMP '2024-03-15 00:00:00'),
    (14, 9, 1.00, 1, 'orphan', NULL),
    (15, NULL, NULL, NULL, NULL, NULL);
CREATE TABLE nums (i INTEGER, d DOUBLE, u UTINYINT, h HUGEINT, s SMALLINT);
INSERT INTO nums VALUES (7, 0.1, 200, 170141183460469231731687303715884105727, 32767),
    (-7, 0.2, 0, -1, -32768), (2, 0.3, 255, 0, 1), (0, 1e16, 1, 2, 2), (NULL, -1e16, NULL, NULL, NULL), (3, 1.0, 3, 3, 3);
CREATE SCHEMA sales;
CREATE TABLE sales.regions (code VARCHAR, name VARCHAR);
INSERT INTO sales.regions VALUES ('P', 'Paris'), ('L', 'Lyon'), ('N', NULL);
CREATE VIEW adults AS SELECT id, name, age FROM people WHERE age >= 18;
CREATE VIEW per_city AS SELECT city, count(*) AS n, avg(age) AS mean_age, sum(price) AS total
    FROM people GROUP BY city ORDER BY city;
CREATE VIEW adult_names(who) AS SELECT name FROM adults WHERE name IS NOT NULL;
CREATE VIEW order_lines AS SELECT o.id, p.name, o.amount * o.qty AS line FROM orders o
    LEFT JOIN people p ON p.id = o.person;
CREATE VIEW sales.region_list AS SELECT code || ':' || name AS label FROM regions;
CREATE VIEW recent AS SELECT id FROM people UNION ALL SELECT id FROM orders ORDER BY id DESC LIMIT 4;
CREATE VIEW labels AS SELECT id, CASE WHEN age >= 18 THEN 'adult' WHEN age IS NULL THEN 'unknown'
    ELSE 'child' END AS kind, upper(city) AS c, length(name) AS l FROM people;
CREATE VIEW unnamed AS SELECT id + 1, lower(name) FROM people;
CREATE VIEW ranked AS SELECT id, row_number() OVER (ORDER BY id) AS r FROM people;
CHECKPOINT f;
USE memory;
DETACH f;

-- newer.duckdb: the smallest file of storage version 65 (DuckDB 1.2); the tests make its
-- version 69 to see it refused
ATTACH 'newer.duckdb' AS f (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.2.0');
CREATE TABLE f.t AS SELECT 1 AS a;
CHECKPOINT f;
DETACH f;

-- nested.duckdb: ENUM (one- and two-byte indexes), INTERVAL, UUID, TIMESTAMP_NS, LIST, nested
-- LIST, STRUCT, LIST of STRUCT, MAP, ARRAY and UNION, with NULLs at every level, over two row
-- groups (2048 and 252 rows) with default compressions; table edge: extremes, and a BIT[]
-- column (refused until 2026-12-21)
RESET force_compression;
ATTACH 'nested.duckdb' AS f (BLOCK_SIZE 16384, ROW_GROUP_SIZE 2048);
USE f;
CREATE TYPE mood AS ENUM ('sad', 'ok', 'happy');
CREATE TYPE many AS ENUM (SELECT 'v' || range FROM range(300));
CREATE TABLE kinds AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 7 = 0 THEN NULL ELSE ['sad', 'ok', 'happy'][range % 3 + 1] END::mood AS e,
    ('v' || (range * 7 % 300))::many AS e2,
    CASE WHEN range % 11 = 0 THEN NULL ELSE to_months((range % 5)::INTEGER) + to_days((range % 40)::INTEGER) + to_microseconds(range * 1000 - 2500000) END AS iv,
    CASE WHEN range % 13 = 0 THEN NULL ELSE ('00000000-0000-4000-8000-' || lpad(printf('%x', range * 4097), 12, '0'))::UUID END AS u,
    CASE WHEN range % 17 = 0 THEN NULL ELSE make_timestamp_ns(range * 86400000000123 - 1000000000000000000) END AS tns,
    CASE WHEN range % 5 = 0 THEN NULL ELSE list_transform(range(range % 4), lambda x: CASE WHEN x = 2 THEN NULL ELSE (range * 10 + x)::INTEGER END) END AS l,
    CASE WHEN range % 6 = 0 THEN NULL ELSE list_transform(range(range % 3), lambda x: 's' || range || '-' || x) END AS ls,
    list_transform(range(range % 3), lambda y: list_transform(range(y), lambda x: (x + y)::INTEGER)) AS ll,
    CASE WHEN range % 9 = 0 THEN NULL WHEN range % 9 = 1 THEN {'a': NULL, 'b': NULL} ELSE {'a': range::INTEGER, 'b': 'b' || range} END::STRUCT(a INTEGER, b VARCHAR) AS s,
    list_transform(range(range % 3), lambda x: {'k': 'k' || x, 'v': list_transform(range(x), lambda y: (range + y)::INTEGER)}) AS sl,
    CASE WHEN range % 8 = 0 THEN NULL ELSE map_from_entries(list_transform(range(range % 3), lambda x: {'key': 'm' || x, 'value': CASE WHEN x = 1 THEN NULL ELSE (range * x)::INTEGER END})) END::MAP(VARCHAR, INTEGER) AS m,
    (CASE WHEN range % 10 = 0 THEN NULL ELSE [range::INTEGER, CASE WHEN range % 4 = 0 THEN NULL ELSE (range + 1)::INTEGER END, (range + 2)::INTEGER] END)::INTEGER[3] AS a,
    CASE WHEN range % 12 = 0 THEN NULL WHEN range % 2 = 0 THEN union_value(i := range::INTEGER)::UNION(i INTEGER, t VARCHAR) ELSE union_value(t := 't' || range)::UNION(i INTEGER, t VARCHAR) END AS un
FROM range(2300);
CHECKPOINT f;
CREATE TABLE edge (k INTEGER, u UUID, tns TIMESTAMP_NS, iv INTERVAL, l VARCHAR[],
    s STRUCT(x INTEGER[], y STRUCT(z VARCHAR)), a VARCHAR[2], bits BIT[]);
INSERT INTO edge VALUES
    (1, 'ffffffff-ffff-ffff-ffff-ffffffffffff', 'infinity', INTERVAL '-1 year -2 days', [NULL, '', 'x'],
     {'x': [1, NULL], 'y': {'z': 'deep'}}, ['p', NULL], ['101'::BIT]),
    (2, '00000000-0000-0000-0000-000000000000', '-infinity', INTERVAL '1 microsecond', [],
     {'x': NULL, 'y': NULL}, NULL, NULL),
    (3, NULL, '1969-12-31 23:59:59.999999999', NULL, NULL, NULL, [NULL, NULL], []);
CHECKPOINT f;
SELECT column_name, column_path, segment_type, compression, count(*) AS c
FROM pragma_storage_info('kinds') WHERE segment_type NOT LIKE 'ENUM%' GROUP BY ALL ORDER BY ALL;
USE memory;
DETACH f;

-- bitpacking128.duckdb: HUGEINT and UHUGEINT columns forced to BitPacking, which DuckDB packs in
-- full-size (256 KiB) blocks only; four 2048-row groups: constant, constant step, values within
-- 2^80 of a frame (bit width over 64), and rising values with noise
SET force_compression = 'bitpacking';
ATTACH 'bitpacking128.duckdb' AS f;
CREATE TABLE f.h AS SELECT
    range::INTEGER AS n,
    CASE range // 2048
        WHEN 0 THEN (1::HUGEINT << 100)
        WHEN 1 THEN (1::HUGEINT << 100) + range::HUGEINT * 12345678901234567890
        WHEN 2 THEN -(1::HUGEINT << 90) + ((range * 2654435761) % 1000003)::HUGEINT * (1::HUGEINT << 60)
        ELSE range::HUGEINT * (1::HUGEINT << 70) + (range % 3)::HUGEINT END AS h,
    CASE WHEN range % 11 = 0 THEN NULL
         ELSE (1::UHUGEINT << 127) + (range::UHUGEINT * range::UHUGEINT) END AS u
FROM range(8192);
CHECKPOINT f;
SELECT column_name, segment_type, compression, count(*) AS c FROM pragma_storage_info('f.h') GROUP BY ALL ORDER BY ALL;
DETACH f;
RESET force_compression;

-- storage65.duckdb to storage68.duckdb: the same tables in each newer storage version (DuckDB
-- 1.2 to 1.5, serialization versions 4 to 7) with default compressions: from version 66 on,
-- strings are DictFSST (a few short values with NULLs as a plain dictionary, repeated long values
-- with NULLs FSST-encoded, unique values without NULLs one by one) with an Empty NULL mask;
-- empty strings next to NULLs; two row groups; a schema and views
RESET force_compression;
ATTACH 'storage65.duckdb' AS f (BLOCK_SIZE 16384, ROW_GROUP_SIZE 2048, STORAGE_VERSION 'v1.2.0');
CREATE SCHEMA f.sales;
CREATE TABLE f.t AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 9 = 0 THEN NULL ELSE ['red', 'green', 'blue'][range % 3 + 1] END AS colour,
    CASE WHEN range % 4 = 0 THEN NULL ELSE 'customer ' || (range % 700) || ' of the northern sales region' END AS customer,
    'order ' || range || ' placed on day ' || (range % 365) AS label,
    CASE WHEN range % 5 = 0 THEN NULL WHEN range % 5 = 1 THEN '' ELSE 'e' || (range % 7) END AS e,
    range::DOUBLE * 0.5 AS x
FROM range(3000);
CREATE TABLE f.sales.orders AS SELECT range::INTEGER AS id, 'item ' || (range % 10) AS item FROM range(10);
USE f;
CREATE VIEW v AS SELECT * FROM t;
CREATE VIEW sales.big AS SELECT id FROM sales.orders WHERE id > 5;
USE memory;
CHECKPOINT f;
SELECT '65' AS version, column_name, segment_type, compression, count(*) AS c FROM pragma_storage_info('f.t') GROUP BY ALL ORDER BY ALL;
DETACH f;
ATTACH 'storage66.duckdb' AS f (BLOCK_SIZE 16384, ROW_GROUP_SIZE 2048, STORAGE_VERSION 'v1.3.0');
CREATE SCHEMA f.sales;
CREATE TABLE f.t AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 9 = 0 THEN NULL ELSE ['red', 'green', 'blue'][range % 3 + 1] END AS colour,
    CASE WHEN range % 4 = 0 THEN NULL ELSE 'customer ' || (range % 700) || ' of the northern sales region' END AS customer,
    'order ' || range || ' placed on day ' || (range % 365) AS label,
    CASE WHEN range % 5 = 0 THEN NULL WHEN range % 5 = 1 THEN '' ELSE 'e' || (range % 7) END AS e,
    range::DOUBLE * 0.5 AS x
FROM range(3000);
CREATE TABLE f.sales.orders AS SELECT range::INTEGER AS id, 'item ' || (range % 10) AS item FROM range(10);
USE f;
CREATE VIEW v AS SELECT * FROM t;
CREATE VIEW sales.big AS SELECT id FROM sales.orders WHERE id > 5;
USE memory;
CHECKPOINT f;
SELECT '66' AS version, column_name, segment_type, compression, count(*) AS c FROM pragma_storage_info('f.t') GROUP BY ALL ORDER BY ALL;
DETACH f;
ATTACH 'storage67.duckdb' AS f (BLOCK_SIZE 16384, ROW_GROUP_SIZE 2048, STORAGE_VERSION 'v1.4.0');
CREATE SCHEMA f.sales;
CREATE TABLE f.t AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 9 = 0 THEN NULL ELSE ['red', 'green', 'blue'][range % 3 + 1] END AS colour,
    CASE WHEN range % 4 = 0 THEN NULL ELSE 'customer ' || (range % 700) || ' of the northern sales region' END AS customer,
    'order ' || range || ' placed on day ' || (range % 365) AS label,
    CASE WHEN range % 5 = 0 THEN NULL WHEN range % 5 = 1 THEN '' ELSE 'e' || (range % 7) END AS e,
    range::DOUBLE * 0.5 AS x
FROM range(3000);
CREATE TABLE f.sales.orders AS SELECT range::INTEGER AS id, 'item ' || (range % 10) AS item FROM range(10);
USE f;
CREATE VIEW v AS SELECT * FROM t;
CREATE VIEW sales.big AS SELECT id FROM sales.orders WHERE id > 5;
USE memory;
CHECKPOINT f;
SELECT '67' AS version, column_name, segment_type, compression, count(*) AS c FROM pragma_storage_info('f.t') GROUP BY ALL ORDER BY ALL;
DETACH f;
ATTACH 'storage68.duckdb' AS f (BLOCK_SIZE 16384, ROW_GROUP_SIZE 2048, STORAGE_VERSION 'v1.5.0');
CREATE SCHEMA f.sales;
CREATE TABLE f.t AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 9 = 0 THEN NULL ELSE ['red', 'green', 'blue'][range % 3 + 1] END AS colour,
    CASE WHEN range % 4 = 0 THEN NULL ELSE 'customer ' || (range % 700) || ' of the northern sales region' END AS customer,
    'order ' || range || ' placed on day ' || (range % 365) AS label,
    CASE WHEN range % 5 = 0 THEN NULL WHEN range % 5 = 1 THEN '' ELSE 'e' || (range % 7) END AS e,
    range::DOUBLE * 0.5 AS x
FROM range(3000);
CREATE TABLE f.sales.orders AS SELECT range::INTEGER AS id, 'item ' || (range % 10) AS item FROM range(10);
USE f;
CREATE VIEW v AS SELECT * FROM t;
CREATE VIEW sales.big AS SELECT id FROM sales.orders WHERE id > 5;
USE memory;
CHECKPOINT f;
SELECT '68' AS version, column_name, segment_type, compression, count(*) AS c FROM pragma_storage_info('f.t') GROUP BY ALL ORDER BY ALL;
DETACH f;

-- roaring.duckdb: NULL masks and BOOLEAN columns forced to Roaring (storage version 68), 5000
-- rows (two full 2048-row containers and one of 904), one column per container kind: a few
-- NULLs or a few values (arrays of rows, under and over 8 per container), runs of NULLs (under
-- and over 4 per container), scattered NULLs (bitmaps); BOOLEANs rare, scattered and in runs
SET force_compression = 'roaring';
ATTACH 'roaring.duckdb' AS f (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0');
CREATE TABLE f.r AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 300 = 0 THEN NULL ELSE range::INTEGER END AS few_nulls,
    CASE WHEN range % 97 = 0 THEN NULL ELSE range::INTEGER END AS some_nulls,
    CASE WHEN range % 300 = 1 THEN range::INTEGER END AS few_values,
    CASE WHEN range % 97 = 1 THEN range::INTEGER END AS some_values,
    CASE WHEN (range // 100) % 2 = 0 THEN NULL ELSE range::INTEGER END AS many_runs,
    CASE WHEN (range // 700) % 2 = 1 THEN NULL ELSE range::INTEGER END AS few_runs,
    CASE WHEN ((range * 2654435761) % 1000003) % 2 = 0 THEN NULL ELSE range::INTEGER END AS scattered,
    range % 300 = 0 AS rare,
    ((range * 2654435761) % 1000003) % 3 = 0 AS mixed,
    (range // 100) % 2 = 0 AS striped
FROM range(5000);
CHECKPOINT f;
SELECT column_name, segment_type, compression, count(*) AS c FROM pragma_storage_info('f.r') GROUP BY ALL ORDER BY ALL;
DETACH f;
RESET force_compression;

-- zstd.duckdb: VARCHAR columns forced to ZSTD (storage version 68), 5000 rows in one row group
-- (vectors of 2048 strings), on 16 KiB blocks so that vectors run on over several blocks: h
-- (short pseudo-random letters, NULLs and empty strings), s (a few repeated values, NULLs) and
-- big (three 60,000-letter strings, NULL elsewhere); table small, 10 rows, whose segments share
-- a block (a ZSTD segment at an offset past the block's start); letter k of a string with base b is
-- chr(97 + ((y * y % 1000003 * 7919 + y * 104729) % 1000003) % 26), y = (b + k) % 1000003
SET force_compression = 'zstd';
ATTACH 'zstd.duckdb' AS f (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0');
CREATE TEMP MACRO letters(b, n) AS array_to_string(list_transform(range(n::BIGINT), lambda k: chr(
    (97 + (((b + k) % 1000003) * ((b + k) % 1000003) % 1000003 * 7919 + ((b + k) % 1000003) * 104729)
    % 1000003 % 26)::INTEGER)), '');
CREATE TABLE f.z AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 97 = 5 THEN NULL WHEN range % 89 = 7 THEN '' ELSE letters(range * 1000, 24 + range % 17) END AS h,
    CASE WHEN range % 13 = 0 THEN NULL ELSE 'row ' || (range % 50) END AS s,
    CASE WHEN range IN (1, 2, 4100) THEN letters(range * 100000, 60000) END AS big
FROM range(5000);
CREATE TABLE f.small AS SELECT 'first ' || range AS a, 'second ' || range AS b FROM range(10);
CHECKPOINT f;
SELECT column_name, segment_type, compression, count(*) AS c FROM pragma_storage_info('f.z') GROUP BY ALL ORDER BY ALL;
SELECT column_name, segment_type, compression, block_id, block_offset FROM pragma_storage_info('f.small') ORDER BY ALL;
SELECT n, h, s, length(big), left(big, 12) FROM f.z WHERE n IN (0, 1, 5, 7, 4100) ORDER BY n;
DETACH f;
RESET force_compression;

-- wal.duckdb and wal.duckdb.wal: a database closed without a checkpoint, so that its .wal holds the
-- changes made after the CHECKPOINT: inserts, deletes (in the file and among the inserted rows),
-- updates (to a value and to NULL), a schema and a table of nested values created, a view and a
-- table dropped, a view created, entries BIcraft skips (a sequence, a macro, an index), a rolled
-- back insert, and a 5,000-row CREATE TABLE AS that DuckDB writes to the file as row groups the
-- log names. These run last: the settings below stay for the rest of the session.
SET checkpoint_threshold = '1GB';
PRAGMA disable_checkpoint_on_shutdown;
ATTACH 'wal.duckdb' AS f (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0', ROW_GROUP_SIZE 2048);
USE f;
CREATE TABLE t AS SELECT range::INTEGER AS id, 'name ' || range AS name, range * 0.5 AS x FROM range(3000);
CREATE TABLE gone AS SELECT 1 AS a;
CREATE VIEW old_view AS SELECT * FROM gone;
CHECKPOINT f;
INSERT INTO t SELECT range + 3000, 'new ' || range, NULL FROM range(10);
DELETE FROM t WHERE id % 100 = 7;
UPDATE t SET name = 'updated ' || id WHERE id % 250 = 3;
UPDATE t SET x = -1 WHERE id = 3005;
DELETE FROM t WHERE id = 3009;
UPDATE t SET x = NULL WHERE id = 5;
UPDATE t SET name = NULL WHERE id = 3001;
CREATE SCHEMA s;
CREATE TABLE s.n (k INTEGER, tags VARCHAR[], info STRUCT(a INTEGER, b VARCHAR), d DATE, u UUID, m MAP(VARCHAR, INTEGER), e ENUM('lo', 'hi'), big HUGEINT, iv INTERVAL, arr INTEGER[2]);
INSERT INTO s.n VALUES
    (1, ['a', 'b'], {'a': 1, 'b': 'x'}, DATE '2024-02-29', '00112233-4455-6677-8899-aabbccddeeff', MAP {'k': 1}, 'hi', 170141183460469231731687303715884105727, INTERVAL '1 month 2 days 3 seconds', [1, 2]),
    (2, [], NULL, NULL, NULL, MAP {}, 'lo', -1, NULL, NULL),
    (3, NULL, {'a': NULL, 'b': NULL}, DATE '1970-01-01', NULL, NULL, NULL, NULL, INTERVAL '0 seconds', [NULL, 4]);
DROP VIEW old_view;
DROP TABLE gone;
CREATE VIEW v AS SELECT * FROM s.n;
CREATE SEQUENCE seq;
SELECT nextval('seq');
CREATE MACRO twice(x) AS x * 2;
CREATE INDEX t_id ON t (id);
BEGIN;
INSERT INTO t VALUES (99999, 'rolled back', 0);
ROLLBACK;
CREATE TABLE bulk AS SELECT range::BIGINT AS b, 'bulk ' || (range % 7) AS label FROM range(5000);
SELECT count(*), sum(id) FROM t;
USE memory;
DETACH f;
-- walalter.duckdb: a .wal holding an ALTER TABLE, which BIcraft refuses by name
ATTACH 'walalter.duckdb' AS g (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0');
CREATE TABLE g.a AS SELECT range::INTEGER AS i FROM range(3);
CHECKPOINT g;
ALTER TABLE g.a ADD COLUMN j INTEGER;
DETACH g;
-- walschema.duckdb: a .wal holding ALTER TABLE entries BIcraft replays: columns added (with and
-- without a default) before and after rows were added, column types changed (widened integers,
-- BOOLEAN to VARCHAR, a wider DECIMAL), a column dropped, a column, the table and a view renamed,
-- and defaults, NOT NULL and a comment set and dropped, which change no row.
ATTACH 'walschema.duckdb' AS f (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0', ROW_GROUP_SIZE 2048);
USE f;
CREATE TABLE p AS SELECT range::INTEGER AS i, 'name ' || range AS s, (range / 4)::DECIMAL(9,2) AS d,
    range % 3 = 0 AS b FROM range(3000);
CHECKPOINT f;
INSERT INTO p SELECT range + 3000, 'new ' || range, range, range % 2 = 0 FROM range(5);
UPDATE p SET s = 'updated ' || i WHERE i % 500 = 1;
UPDATE p SET d = -1 WHERE i = 7;
ALTER TABLE p ADD COLUMN k VARCHAR DEFAULT 'kk';
ALTER TABLE p ADD COLUMN n INTEGER;
ALTER TABLE p ADD COLUMN big BIGINT DEFAULT 7;
INSERT INTO p VALUES (3005, 'late', 1.5, true, 'kx', 9, 8);
ALTER TABLE p ALTER COLUMN i TYPE BIGINT;
ALTER TABLE p ALTER COLUMN b TYPE VARCHAR;
ALTER TABLE p ALTER COLUMN d TYPE DECIMAL(18,4);
ALTER TABLE p ALTER COLUMN n TYPE BIGINT;
ALTER TABLE p ALTER COLUMN big TYPE VARCHAR;
ALTER TABLE p DROP COLUMN s;
ALTER TABLE p RENAME COLUMN k TO kind;
UPDATE p SET kind = 'k2' WHERE i = 2;
ALTER TABLE p RENAME TO q;
INSERT INTO q VALUES (3006, 2.25, 'false', 'k3', NULL, 'b');
ALTER TABLE q ALTER COLUMN i SET DEFAULT 1;
ALTER TABLE q ALTER COLUMN i DROP DEFAULT;
ALTER TABLE q ALTER COLUMN kind SET NOT NULL;
ALTER TABLE q ALTER COLUMN kind DROP NOT NULL;
COMMENT ON TABLE q IS 'renamed';
CREATE VIEW vv AS SELECT * FROM q;
ALTER VIEW vv RENAME TO vw;
DELETE FROM q WHERE i = 3001;
SELECT * FROM q WHERE i IN (0, 1, 2, 3, 7, 501, 2999, 3000, 3002, 3005, 3006) ORDER BY i;
SELECT count(*), sum(i), count(n), count(kind) FROM q;
USE memory;
DETACH f;
-- walusing.duckdb: a .wal holding ALTER COLUMN TYPE ... USING, which BIcraft refuses by name
ATTACH 'walusing.duckdb' AS g (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0');
CREATE TABLE g.a AS SELECT range::INTEGER AS i FROM range(3);
CHECKPOINT g;
ALTER TABLE g.a ALTER COLUMN i TYPE VARCHAR USING 'n' || i;
DETACH g;
-- walfield.duckdb: a .wal adding a field to a STRUCT column, which BIcraft refuses by name
ATTACH 'walfield.duckdb' AS h (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0');
CREATE TABLE h.a AS SELECT {'x': range::INTEGER} AS s FROM range(3);
CHECKPOINT h;
ALTER TABLE h.a ADD COLUMN s.y VARCHAR;
DETACH h;
-- walcast.duckdb: a .wal changing a VARCHAR column to INTEGER, a conversion BIcraft refuses by name
ATTACH 'walcast.duckdb' AS c (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0');
CREATE TABLE c.a AS SELECT range::VARCHAR AS s FROM range(3);
CHECKPOINT c;
ALTER TABLE c.a ALTER COLUMN s TYPE INTEGER;
DETACH c;
-- walstruct.duckdb: a .wal updating STRUCT columns, which DuckDB logs field by field: whole
-- STRUCTs replaced, set to NULL and made valid again, fields set to NULL at two depths, one field
-- changed twice, in the file's rows and in added ones; then a column before the second STRUCT
-- dropped.
ATTACH 'walstruct.duckdb' AS f (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0', ROW_GROUP_SIZE 2048);
USE f;
CREATE TABLE s AS SELECT range::INTEGER AS i,
    CASE WHEN range % 100 = 5 THEN NULL
        ELSE {'a': range::INTEGER, 'b': 'v' || range, 'c': {'x': range * 2, 'y': 'deep' || range}} END AS st,
    'name ' || range AS name,
    {'p': range % 7, 'q': range % 2 = 0} AS st2
FROM range(3000);
CHECKPOINT f;
INSERT INTO s VALUES (3000, {'a': 1, 'b': 'n', 'c': {'x': 1, 'y': 'n'}}, 'added', {'p': 0, 'q': true}),
    (3001, NULL, NULL, NULL),
    (3002, {'a': 2, 'b': NULL, 'c': NULL}, 'added', {'p': 2, 'q': NULL});
UPDATE s SET st = {'a': -1, 'b': 'upd', 'c': {'x': 0, 'y': 'z'}} WHERE i % 500 = 1;
UPDATE s SET st = NULL WHERE i = 2;
UPDATE s SET st = {'a': 7, 'b': NULL, 'c': NULL} WHERE i = 5;
UPDATE s SET st = struct_update(st, a := 99) WHERE i = 7;
UPDATE s SET st = struct_update(st, a := 100) WHERE i = 7;
UPDATE s SET st = {'a': 8, 'b': 'x', 'c': {'x': NULL, 'y': 'n'}} WHERE i = 3001;
UPDATE s SET st = NULL WHERE i = 3000;
UPDATE s SET st = {'a': NULL, 'b': NULL, 'c': {'x': 5, 'y': NULL}} WHERE i = 105;
UPDATE s SET st2 = {'p': -1, 'q': NULL}, name = 'both' WHERE i IN (9, 3002);
ALTER TABLE s DROP COLUMN name;
SELECT i, st, st2 FROM s WHERE i IN (0, 1, 2, 5, 7, 9, 105, 205, 501, 3000, 3001, 3002) ORDER BY i;
SELECT count(*), count(st), sum(st.a), sum(st.c.x), count(st.b), count(st.c), count(st.c.y), sum(st2.p), count(st2.q) FROM s;
USE memory;
DETACH f;
-- moretypes.duckdb and moretypes.duckdb.wal: TIME_NS, TIME WITH TIME ZONE, BIT and BIGNUM, alone
-- and inside a LIST and a STRUCT, over two row groups with default compressions, then edge rows
-- left in the .wal; tables geo and var, a GEOMETRY and a VARIANT column BIcraft does not read. The answers
-- DuckDB gives for every row of m are written to moretypes.csv. Runs after the wal section, whose
-- settings (no checkpoint on shutdown) it keeps.
ATTACH 'moretypes.duckdb' AS f (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0', ROW_GROUP_SIZE 2048);
USE f;
CREATE TABLE m AS SELECT k, tn, tz, b, n, lb,
    CASE WHEN k % 11 = 0 THEN NULL ELSE {'t': tn, 'z': tz, 'n': n} END AS s
FROM (SELECT
    range::INTEGER AS k,
    CASE WHEN range % 7 = 0 THEN NULL ELSE printf('%02d:%02d:%02d.%09d', range % 24, range * 7 % 60, range * 13 % 60, range * 123456789 % 1000000000)::TIME_NS END AS tn,
    CASE WHEN range % 9 = 0 THEN NULL ELSE printf('%02d:%02d:%02d.%06d%s%02d:%02d:%02d', range * 5 % 24, range * 11 % 60, range * 17 % 60, range * 4321 % 1000000, CASE WHEN range % 2 = 0 THEN '+' ELSE '-' END, range % 16, range * 3 % 60, range * 7 % 60)::TIMETZ END AS tz,
    CASE WHEN range % 5 = 0 THEN NULL ELSE ('1' || bin(range) || repeat('0', range % 13))::BIT END AS b,
    CASE WHEN range % 6 = 0 THEN NULL ELSE (CASE WHEN range % 2 = 0 THEN '-' ELSE '' END || (range + 1) || repeat((range % 10)::VARCHAR, range % 70))::BIGNUM END AS n,
    CASE WHEN range % 10 = 0 THEN NULL ELSE list_transform(range(range % 3), lambda x: CASE WHEN x = 1 THEN NULL ELSE bin(range + x)::BIT END) END AS lb
FROM range(2100));
CREATE TABLE geo AS SELECT range::INTEGER AS k,
    CASE WHEN range % 4 = 0 THEN NULL ELSE ('POINT(' || range || ' 1)')::GEOMETRY END AS g
FROM range(10);
CREATE TABLE var AS SELECT range::INTEGER AS k, CASE WHEN range % 3 = 0 THEN NULL ELSE range::VARIANT END AS v
FROM range(10);
CHECKPOINT f;
INSERT INTO m VALUES
    (100000, '00:00:00'::TIME_NS, '00:00:00+15:59:59', '1'::BIT, '0'::BIGNUM, [], {'t': '00:00:00', 'z': '00:00:00-15:59:59', 'n': '-1'}),
    (100001, '23:59:59.999999999', '23:59:59.999999-15:59:59', '0101010101010101'::BIT, repeat('9', 1000)::BIGNUM, ['0'::BIT, NULL], NULL),
    (100002, '24:00:00', '24:00:00+00', '00000000'::BIT, ('-' || repeat('9', 1000))::BIGNUM, NULL, {'t': NULL, 'z': NULL, 'n': NULL}),
    (100003, NULL, NULL, NULL, NULL, [NULL], NULL);
COPY (SELECT k, epoch_ns(tn), epoch_us(tz::TIME), date_part('timezone', tz), b::VARCHAR, n::VARCHAR,
    array_to_string(list_transform(lb, lambda x: coalesce(x::VARCHAR, 'NULL')), '|'), lb IS NULL,
    s IS NULL, epoch_ns(s.t), epoch_us(s.z::TIME), date_part('timezone', s.z), s.n::VARCHAR
    FROM m ORDER BY k) TO 'moretypes.csv' (HEADER false);
SELECT column_name, segment_type, compression, count(*) AS c FROM pragma_storage_info('m') GROUP BY ALL ORDER BY ALL;
USE memory;
DETACH f;
-- gone.duckdb: rows deleted among NULLs, still in the file with their deletions
RESET force_compression;
ATTACH 'gone.duckdb' AS f (BLOCK_SIZE 16384);
CREATE TABLE f.gone AS SELECT
    CASE WHEN range % 3 = 0 THEN NULL ELSE range END AS n,
    CASE WHEN range % 4 = 0 THEN NULL ELSE 'text ' || (range % 9) END AS s,
    CASE WHEN range % 5 = 0 THEN NULL ELSE DATE '2024-01-01' + (range % 300)::INTEGER END AS d,
    range::INTEGER AS i
FROM range(3000);
CHECKPOINT f;
DELETE FROM f.gone WHERE i % 7 = 2;
CHECKPOINT f;
DETACH f;
-- cpsrc.duckdb.wal: an UPDATE and an INSERT logged for a table t like cpheader's, whose framed
-- entries the tests copy into a .wal.checkpoint (cpsrc.duckdb itself is not kept). Then
-- cpheader.duckdb and cptruncate.duckdb: a checkpoint DuckDB stops on purpose, before writing the
-- file's header (it did not finish) and before emptying the .wal (it did); each database is
-- invalidated, so these run last.
ATTACH 'cpsrc.duckdb' AS f (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0');
CREATE TABLE f.t AS SELECT range::INTEGER AS i, 'row ' || range AS s FROM range(101);
CHECKPOINT f;
UPDATE f.t SET s = 'concurrent' WHERE i = 100;
INSERT INTO f.t VALUES (101, 'concurrent');
DETACH f;
ATTACH 'cpheader.duckdb' AS f (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0');
CREATE TABLE f.t AS SELECT range::INTEGER AS i, 'row ' || range AS s FROM range(100);
CHECKPOINT f;
INSERT INTO f.t VALUES (100, 'logged');
DELETE FROM f.t WHERE i = 3;
SET debug_checkpoint_abort = 'before_header';
CHECKPOINT f;
RESET debug_checkpoint_abort;
ATTACH 'cptruncate.duckdb' AS g (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.5.0');
CREATE TABLE g.t AS SELECT range::INTEGER AS i, 'row ' || range AS s FROM range(100);
CHECKPOINT g;
INSERT INTO g.t VALUES (100, 'logged');
DELETE FROM g.t WHERE i = 3;
SET debug_checkpoint_abort = 'before_truncate';
CHECKPOINT g;
