SELECT p.name, o.id FROM people p, orders o WHERE o.person = p.id ORDER BY o.id
SELECT a.id, b.id AS other FROM people a CROSS JOIN people b WHERE a.id < b.id ORDER BY 1, 2
SELECT if(id > 2, 'big', 'small') FROM people ORDER BY id
SELECT id, if(age > 30, age, NULL) AS a FROM people ORDER BY id
SELECT city, count(*) AS n FROM people GROUP BY ALL ORDER BY city
SELECT count(*) AS n, max(age) AS a FROM people GROUP BY ALL
SELECT city, age > 30 AS old, count(*) AS n FROM people GROUP BY ALL ORDER BY city, old
FROM sales.regions
FROM people SELECT id WHERE id < 3 ORDER BY id
SELECT id FROM (FROM people WHERE id > 4) AS s ORDER BY id
SELECT id FROM localsql.main.people WHERE id = 1
SELECT count(*) AS n FROM localsql.sales.regions
