-- generated.duckdb (DuckDB v1.5.6) and generated2.duckdb (v2.0.1, its `.wal` checkpointed): every kind of expression a
-- generated column holds that is printed back as SQL, and some that are not.
CREATE TABLE g (
    id INTEGER, name VARCHAR, price DECIMAL(9,2), qty SMALLINT, rate DOUBLE, born DATE, seen TIMESTAMP, ok BOOLEAN,
    twice INTEGER GENERATED ALWAYS AS (id * 2),
    total DECIMAL(18,2) AS (price * qty),
    half DOUBLE AS (id / 2 - -1.5),
    -- reads a generated column declared after it
    later BIGINT AS (fourfold + 1),
    fourfold BIGINT AS (twice * 2),
    label VARCHAR AS (upper(name) || '-' || id || '''s'),
    band VARCHAR AS (CASE WHEN id > 2 AND NOT ok THEN 'high' WHEN id IN (1, 2) OR name IS NULL THEN 'low' ELSE 'none' END),
    flag BOOLEAN AS (id BETWEEN 2 AND 3 OR name LIKE 'A%' OR name NOT ILIKE '%n%'),
    known BOOLEAN AS (name IS NOT NULL AND id <> 3 AND ok = true),
    due DATE AS (born + 30),
    again TIMESTAMP AS (seen + INTERVAL 1 MONTH),
    soon TIMESTAMP AS (seen - INTERVAL (id) HOUR),
    y BIGINT AS (year(born)),
    filled VARCHAR AS (coalesce(name, 'none')),
    maybe VARCHAR AS (CASE WHEN ok THEN NULL WHEN ok = false THEN '42' ELSE 'it''s' END),
    small TINYINT AS (CAST(rate AS TINYINT)),
    big DOUBLE AS (rate * 1e10),
    n INTEGER AS (length(name) % 3),
    untyped AS (abs(rate)),
    -- not printed, or not run
    dist BOOLEAN AS (name IS DISTINCT FROM 'Ann'),
    narrow FLOAT AS (rate),
    digest VARCHAR AS (md5(name)),
    "odd name" INTEGER AS (qty // 2),
    odder INTEGER AS ("odd name" + 1)
);
INSERT INTO g VALUES
    (1, 'Ann', 12.50, 3, 1.25, DATE '2024-01-31', TIMESTAMP '2024-01-31 10:20:30', true),
    (2, 'bob', 0.10, 7, -2.55, DATE '1999-12-31', TIMESTAMP '2023-03-01 00:00:00.5', false),
    (3, NULL, NULL, -5, 100.04, NULL, NULL, false),
    (4, 'Éva', 99999.99, 2, NULL, DATE '2020-02-29', TIMESTAMP '1970-01-01 01:00:00', NULL);
