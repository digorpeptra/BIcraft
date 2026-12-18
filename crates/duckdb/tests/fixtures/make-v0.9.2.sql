-- Makes chimp.duckdb of crates/duckdb from synthetic data (see SOURCE.txt). Chimp and Patas
-- are deprecated: DuckDB v0.10 and later read them but no longer write them, so this file is
-- run with DuckDB's command-line shell v0.9.2 from this folder, then compressed:
--     duckdb -c ".read make-v0.9.2.sql" && gzip -9 -n chimp.duckdb

-- chimp.duckdb (DuckDB's shell v0.9.2, the last release that writes Chimp and Patas; storage
-- version 64): table c forced to Chimp, table p to Patas, each two DOUBLE and a FLOAT column over
-- 5000 rows (five 1024-value groups, the last of 904) with NULLs, repeated values, values that
-- share leading or trailing bits with an earlier one, and special values; z, DOUBLEs with full
-- mantissas and varying exponents, gives groups with many leading-zero codes
PRAGMA force_compression = 'chimp';
ATTACH 'chimp.duckdb' AS f;
CREATE TABLE f.c AS SELECT
    range::INTEGER AS n,
    CASE WHEN range % 13 = 0 THEN NULL
         WHEN range % 5 = 0 THEN 42.5
         WHEN range % 7 = 0 THEN (range % 50)::DOUBLE
         WHEN range = 101 THEN 'inf'::DOUBLE
         WHEN range = 102 THEN '-0.0'::DOUBLE
         WHEN range = 103 THEN 'nan'::DOUBLE
         ELSE range::DOUBLE / 7.0 END AS x,
    CASE WHEN range % 17 = 0 THEN NULL
         WHEN range % 3 = 0 THEN 1.25::FLOAT
         ELSE (range::DOUBLE / 3.0)::FLOAT END AS y,
    ((range * 2654435761) % 1000003)::DOUBLE / 1000003.0 AS z
FROM range(5000);
CHECKPOINT f;
PRAGMA force_compression = 'patas';
CREATE TABLE f.p AS SELECT * FROM f.c;
CHECKPOINT f;
SELECT t, column_name, segment_type, compression, count(*) AS c FROM (
    SELECT 'c' AS t, * FROM pragma_storage_info('f.c') UNION ALL
    SELECT 'p', * FROM pragma_storage_info('f.p')) GROUP BY ALL ORDER BY ALL;
DETACH f;
