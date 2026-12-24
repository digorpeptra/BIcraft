-- collated.duckdb: a VARCHAR column with a collation of its own, which DuckDB compares by
ATTACH 'collated.duckdb' AS a (BLOCK_SIZE 16384);
CREATE TABLE a.t (k INTEGER, n VARCHAR COLLATE NOCASE, p VARCHAR);
INSERT INTO a.t VALUES (1, 'ann', 'ann'), (2, 'Ann', 'Ann'), (3, 'bob', 'bob');
CHECKPOINT a;
SELECT count(*) FILTER (n = 'ANN') AS by_n, count(*) FILTER (p = 'ANN') AS by_p, count(DISTINCT n) AS d FROM a.t;
