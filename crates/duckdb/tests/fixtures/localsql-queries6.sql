SELECT tiny FROM people UNION SELECT 1 ORDER BY 1
SELECT tiny FROM people UNION ALL SELECT big FROM people ORDER BY tiny
SELECT price FROM people UNION SELECT 1 ORDER BY ALL
SELECT 1 AS x UNION SELECT 2.5 UNION SELECT 1 ORDER BY x
SELECT u FROM nums UNION SELECT s FROM nums ORDER BY 1
SELECT 1 AS x UNION ALL SELECT 2 UNION ALL SELECT 2 INTERSECT SELECT 2
SELECT 1 INTERSECT SELECT 1.0
SELECT id FROM people EXCEPT SELECT person FROM orders ORDER BY id
SELECT person FROM orders EXCEPT ALL SELECT id FROM people ORDER BY person
SELECT person FROM orders INTERSECT ALL SELECT id FROM people ORDER BY person
(SELECT id FROM people UNION SELECT 7) EXCEPT (SELECT 7 UNION SELECT 1) ORDER BY id
(SELECT id FROM people ORDER BY id LIMIT 2) UNION ALL (SELECT id FROM orders ORDER BY id DESC LIMIT 1) ORDER BY id
SELECT city FROM people UNION SELECT note FROM orders ORDER BY ALL DESC LIMIT 3
SELECT id, name, o.id AS oid, note FROM people LEFT JOIN orders o USING (id) ORDER BY id
SELECT * FROM (SELECT id, name FROM people) p JOIN (SELECT person AS id, qty FROM orders) o USING (id) ORDER BY id, qty
SELECT o.* FROM (SELECT id, name FROM people) p LEFT JOIN (SELECT person AS id, qty FROM orders) o USING (id) ORDER BY p.id, qty
SELECT * EXCLUDE (id) FROM (SELECT id, name FROM people) p JOIN (SELECT person AS id, qty FROM orders) o USING (id) ORDER BY qty, name
SELECT id FROM people p JOIN people q USING (id) JOIN people o USING (id) WHERE id = 1
SELECT string_agg(name, '-'), group_concat(id), listagg(city, '') FROM people
SELECT string_agg(name, ',' ORDER BY age DESC), string_agg(name, ',' ORDER BY age ASC NULLS FIRST, id) FROM people
SELECT string_agg(DISTINCT city, ',' ORDER BY city), count(DISTINCT city), sum(DISTINCT age), avg(DISTINCT age) FROM people
SELECT string_agg(price, ',') AS x, string_agg(born, '|') AS y, string_agg(active, '|') AS z FROM people
SELECT count(*) FILTER (WHERE id > 1), sum(age) FILTER (id > 2 AND age < 40), max(name ORDER BY id) FROM people
SELECT city, count(DISTINCT age) FILTER (WHERE id > 1) AS n FROM people GROUP BY city ORDER BY city
SELECT id, sum(id) FILTER (WHERE id > 2) OVER (ORDER BY id) AS x, string_agg(name, '-') OVER (ORDER BY id) AS y, string_agg(name, '-') OVER (ORDER BY id ROWS 1 PRECEDING) AS z FROM people ORDER BY id
SELECT id, row_number() OVER (PARTITION BY city ORDER BY id) AS rn FROM people QUALIFY rn = 1 ORDER BY id
SELECT id AS age, row_number() OVER (ORDER BY id) AS rn FROM people QUALIFY age > 5 ORDER BY 1
SELECT id FROM people QUALIFY row_number() OVER (PARTITION BY city ORDER BY id DESC) = 1 ORDER BY id
SELECT DISTINCT city FROM people QUALIFY row_number() OVER (ORDER BY id) < 3 ORDER BY city
SELECT upper(name) AS u, row_number() OVER (ORDER BY id) AS rn FROM people QUALIFY u LIKE 'A%'
SELECT * EXCLUDE (note, placed) FROM orders ORDER BY id
SELECT o.* EXCLUDE note FROM orders o WHERE id < 12 ORDER BY ALL
SELECT city, id FROM people ORDER BY ALL
SELECT city, id FROM people ORDER BY ALL DESC NULLS FIRST
SELECT DISTINCT city FROM people ORDER BY ALL
SELECT city, count(*) AS n FROM people GROUP BY ALL ORDER BY ALL DESC
