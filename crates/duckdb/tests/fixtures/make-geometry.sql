-- geometry.duckdb (v1.5.6 shell, STORAGE_VERSION 'v1.5.0'), geometry64.duckdb (v1.5.6, 'v1.0.0') and
-- geometry69.duckdb (v2.0.1, 'v2.0.0'), each with its .wal: GEOMETRY values of every kind, stored as
-- well-known binary, as columns of coordinates (row groups of one kind, past the size set here) or,
-- in geometry64, as the `spatial` extension's blobs. Run once per file, after
--     SET geometry_minimum_shredding_size = 1000;
--     ATTACH '<file>.duckdb' AS a (BLOCK_SIZE 16384, ROW_GROUP_SIZE 2048, STORAGE_VERSION '<version>');
-- geometry.csv holds, for every table but nested, `table,k,g::VARCHAR` ordered by table and k: the
-- three files give the same.
CREATE TABLE a.mixed (k INTEGER, g GEOMETRY);
INSERT INTO a.mixed VALUES (1, 'POINT(1 2)'), (2, NULL), (3, 'POINT EMPTY'), (4, 'POINT Z (1.5 -2 1e20)'),
    (5, 'LINESTRING(0 0, 1 1, 2.5 0.1)'), (6, 'POLYGON((0 0, 4 0, 4 4, 0 0), (1 1, 2 1, 2 2, 1 1))'),
    (7, 'MULTIPOINT(1 1, 2 2)'), (8, 'MULTILINESTRING((0 0, 1 1), (2 2, 3 3))'),
    (9, 'MULTIPOLYGON(((0 0, 1 0, 1 1, 0 0)), ((5 5, 6 5, 6 6, 5 5), (5 5, 5 6, 6 6, 5 5)))'),
    (10, 'GEOMETRYCOLLECTION(POINT(1 2), LINESTRING(0 0, 1 1), GEOMETRYCOLLECTION(POINT(3 4)))'),
    (11, 'LINESTRING ZM (1 2 3 4, 5 6 7 8)'), (12, 'POINT(1e16 123456789012345678)'),
    (13, 'POINT(0.0001 0.00001)'), (14, 'POINT(-0.0 1e-7)'), (15, 'LINESTRING EMPTY'),
    (16, 'POLYGON EMPTY'), (17, 'POINT M (1e15 100 5e-324)'), (18, 'MULTIPOINT EMPTY'),
    (19, 'GEOMETRYCOLLECTION EMPTY'), (20, 'MULTIPOINT Z (1 2 3, 4 5 6)'), (21, 'MULTIPOLYGON EMPTY'),
    (22, 'POINT(1.7976931348623157e308 1234567.125)');
CREATE TABLE a.nested AS SELECT k, {'g': g, 'n': k} AS s, [g, NULL] AS l FROM a.mixed;
CREATE TABLE a.points AS SELECT range::INTEGER AS k, CASE WHEN range % 7 = 0 THEN NULL ELSE ('POINT(' || range / 8 || ' ' || -range || ')')::GEOMETRY END AS g FROM range(2100);
CREATE TABLE a.lines AS SELECT range::INTEGER AS k, CASE WHEN range % 5 = 0 THEN NULL ELSE ('LINESTRING Z (0 0 1, ' || range || ' 1 2' || CASE WHEN range % 2 = 0 THEN ', 7.25 8 9' ELSE '' END || ')')::GEOMETRY END AS g FROM range(1100);
CREATE TABLE a.polygons AS SELECT range::INTEGER AS k, ('POLYGON((0 0, ' || range || ' 0, 4 4, 0 0)' || CASE WHEN range % 3 = 0 THEN ', (1 1, 2 1, 2 2, 1 1)' ELSE '' END || ')')::GEOMETRY AS g FROM range(1100);
CREATE TABLE a.areas AS SELECT range::INTEGER AS k, ('MULTIPOLYGON M (((0 0 1, ' || range || ' 0 1, 4 4 1, 0 0 1)), ((1 1 1, 2 1 1, 2 2 1, 1 1 1), (1 1 1, 2 1 1, 2 2 1, 1 1 1)))')::GEOMETRY AS g FROM range(1100);
CREATE TABLE a.dots AS SELECT range::INTEGER AS k, ('MULTIPOINT ZM (1 2 3 4, ' || range || ' 0 1 5)')::GEOMETRY AS g FROM range(1100);
CREATE TABLE a.roads AS SELECT range::INTEGER AS k, ('MULTILINESTRING((0 0, ' || range || ' 1), (2 2, 3 3, 4 4))')::GEOMETRY AS g FROM range(1100);
CHECKPOINT a;
SET wal_autocheckpoint = '1TB';
PRAGMA disable_checkpoint_on_shutdown;
INSERT INTO a.mixed VALUES (100, 'POINT(7 8)'), (101, NULL), (102, 'POLYGON((0 0, 4 0, 4 4, 0 0))'), (103, 'GEOMETRYCOLLECTION(POINT(1 2), LINESTRING(0 0, 1 1))');
INSERT INTO a.points VALUES (5000, 'POINT(0.5 1e300)');
DELETE FROM a.points WHERE k = 8;
