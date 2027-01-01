-- variant.duckdb (DuckDB v1.5.6) and variant2.duckdb (v2.0.1), each with its `.wal`: VARIANT columns whose values are
-- all of one shape, of several, and of every kind, in the file and in the log. Row groups of 2,048 rows.
CREATE TABLE v (k INTEGER, x VARIANT, after VARCHAR);
-- row group 1: objects of one shape, whose fields have columns of their own
INSERT INTO v SELECT i, {'id': i, 'name': 'n' || (i % 10), 'price': (i / 4)::DECIMAL(9,2), 'tags': [i, i + 1],
    'deep': {'on': i % 2 = 0, 'day': DATE '2024-01-01' + (i % 28)::INTEGER}}::VARIANT, 'a' || i FROM range(2048) t(i);
-- row group 2: the same with fields missing, more, of another type and NULL, and rows of another kind
INSERT INTO v SELECT i, CASE
    WHEN i % 64 = 0 THEN NULL
    WHEN i % 64 = 1 THEN ('text ' || i)::VARIANT
    WHEN i % 64 = 2 THEN {'id': i, 'extra': [1, 2, 3]}::VARIANT
    WHEN i % 64 = 3 THEN {'id': 'as text', 'name': NULL, 'deep': {'on': true, 'more': 1.5}}::VARIANT
    WHEN i % 64 = 4 THEN [1, 2, i]::VARIANT
    WHEN i % 64 = 5 THEN {'id': i, 'tags': ['x'::VARIANT, 2::VARIANT, NULL, [i]::VARIANT], 'deep': NULL}::VARIANT
    -- a field without a name never has columns: the rest of an object that has
    WHEN i % 64 = 6 THEN ('{"id": ' || i || ', "": 7, "deep": {"on": true, "": "rest"}}')::JSON::VARIANT
    ELSE {'id': i, 'name': 'n' || (i % 10), 'tags': [i], 'deep': {'on': false, 'day': DATE '2024-01-01'}}::VARIANT
    END, 'a' || i FROM range(2048, 4096) t(i);
-- row group 3: one type only
INSERT INTO v SELECT i, CASE WHEN i % 7 = 0 THEN NULL ELSE (i * 1000)::VARIANT END, 'a' || i FROM range(4096, 6144) t(i);
-- row group 4: every kind of value, in rows too few for columns of their own
INSERT INTO v SELECT 6144 + row_number() OVER () - 1, x, 'z' FROM (
    SELECT true::VARIANT AS x UNION ALL SELECT false::VARIANT
    UNION ALL SELECT (-7)::TINYINT::VARIANT UNION ALL SELECT (-300)::SMALLINT::VARIANT
    UNION ALL SELECT (-70000)::INTEGER::VARIANT UNION ALL SELECT (-5000000000)::BIGINT::VARIANT
    UNION ALL SELECT (-170141183460469231731687303715884105727)::HUGEINT::VARIANT
    UNION ALL SELECT 200::UTINYINT::VARIANT UNION ALL SELECT 60000::USMALLINT::VARIANT
    UNION ALL SELECT 4000000000::UINTEGER::VARIANT UNION ALL SELECT 18446744073709551615::UBIGINT::VARIANT
    UNION ALL SELECT 340282366920938463463374607431768211455::UHUGEINT::VARIANT
    UNION ALL SELECT 1.5::FLOAT::VARIANT UNION ALL SELECT (-2.25e100)::DOUBLE::VARIANT
    UNION ALL SELECT 1.23::DECIMAL(4,2)::VARIANT UNION ALL SELECT (-1234.567)::DECIMAL(9,3)::VARIANT
    UNION ALL SELECT 123456789012.3456::DECIMAL(18,4)::VARIANT
    UNION ALL SELECT (-12345678901234567890123456789.01)::DECIMAL(38,2)::VARIANT
    UNION ALL SELECT 'é, "texte"'::VARIANT UNION ALL SELECT ''::VARIANT UNION ALL SELECT repeat('long ', 60)::VARIANT
    UNION ALL SELECT '\x00\xFF'::BLOB::VARIANT
    UNION ALL SELECT '00112233-4455-6677-8899-aabbccddeeff'::UUID::VARIANT
    UNION ALL SELECT DATE '1969-07-20'::VARIANT UNION ALL SELECT TIME '12:34:56.789012'::VARIANT
    UNION ALL SELECT TIME_NS '01:02:03.123456789'::VARIANT
    UNION ALL SELECT TIMESTAMP_S '2024-02-29 01:02:03'::VARIANT
    UNION ALL SELECT TIMESTAMP_MS '2024-02-29 01:02:03.004'::VARIANT
    UNION ALL SELECT TIMESTAMP '1950-02-28 01:02:03.004005'::VARIANT
    UNION ALL SELECT TIMESTAMP_NS '2024-02-29 01:02:03.123456789'::VARIANT
    UNION ALL SELECT TIMETZ '12:34:56+02'::VARIANT UNION ALL SELECT TIMESTAMPTZ '2024-02-29 01:02:03+00'::VARIANT
    UNION ALL SELECT INTERVAL '2 months 3 days 4 seconds'::VARIANT
    UNION ALL SELECT '0101100'::BIT::VARIANT UNION ALL SELECT '123456789012345678901234567890123456789012'::BIGNUM::VARIANT
    UNION ALL SELECT 'POINT (1 2)'::GEOMETRY::VARIANT
    UNION ALL SELECT []::INTEGER[]::VARIANT UNION ALL SELECT [[1, NULL], NULL, []]::VARIANT
    UNION ALL SELECT MAP {'a': 1, 'b': 2}::VARIANT
    UNION ALL SELECT {'a': {'b': {'c': [{'d': 'deep'}]}}, 'z': 2, 'é': NULL}::VARIANT
    UNION ALL SELECT '{"from": ["json", 1, 2.5, null, true, {}]}'::JSON::VARIANT);
-- columns that hold VARIANT inside
CREATE TABLE n (k INTEGER, l VARIANT[], s STRUCT(a INTEGER, b VARIANT));
INSERT INTO n SELECT i, [i::VARIANT, 'x'::VARIANT, NULL], {'a': i, 'b': {'c': i}::VARIANT} FROM range(40) t(i);
CHECKPOINT;
-- left in the log
INSERT INTO v SELECT i, CASE i % 4 WHEN 0 THEN {'id': i, 'l': [i, NULL]}::VARIANT WHEN 1 THEN i::VARIANT
    WHEN 2 THEN NULL ELSE ('w' || i)::VARIANT END, 'w' FROM range(7000, 7020) t(i);
UPDATE v SET x = {'changed': k}::VARIANT WHERE k IN (5, 2050, 6145);
DELETE FROM v WHERE k IN (6, 2051, 7001);
INSERT INTO n VALUES (40, [40::VARIANT], {'a': 40, 'b': NULL});
