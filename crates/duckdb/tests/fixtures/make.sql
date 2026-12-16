-- Makes the DuckDB fixtures of crates/duckdb from synthetic data (see SOURCE.txt).
-- Run from this folder with DuckDB's command-line shell, then compress each file:
--     duckdb -c ".read make.sql" && gzip -9 -n *.duckdb
-- Files use 16 KiB blocks to stay small (64 KiB where BitPacking needs room); the storage
-- version stays 64.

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

-- newer.duckdb: a newer storage version, which the reader refuses by name
ATTACH 'newer.duckdb' AS f (BLOCK_SIZE 16384, STORAGE_VERSION 'v1.2.0');
CREATE TABLE f.t AS SELECT 1 AS a;
CHECKPOINT f;
DETACH f;
