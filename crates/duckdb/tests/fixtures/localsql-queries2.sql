SELECT id, (SELECT count(*) FROM orders o WHERE o.person = p.id) AS n FROM people p ORDER BY id
SELECT id, (SELECT max(amount) FROM orders) AS m FROM people ORDER BY id
SELECT (SELECT name FROM people WHERE id > 100) AS none
SELECT (SELECT name FROM people) AS x
SELECT id FROM people WHERE id IN (SELECT person FROM orders) ORDER BY id
SELECT id FROM people WHERE id NOT IN (SELECT person FROM orders) ORDER BY id
SELECT id FROM people WHERE id NOT IN (SELECT person FROM orders WHERE person IS NOT NULL) ORDER BY id
SELECT id FROM people p WHERE EXISTS (SELECT 1 FROM orders o WHERE o.person = p.id) ORDER BY id
SELECT id FROM people p WHERE NOT EXISTS (SELECT 1 FROM orders o WHERE o.person = p.id) ORDER BY id
SELECT id, EXISTS (SELECT 1 FROM orders o WHERE o.person = p.id) AS has FROM people p ORDER BY id
SELECT s.city, s.n FROM (SELECT city, count(*) AS n FROM people GROUP BY city) AS s WHERE s.n > 1
SELECT t.id, t.a, u.q FROM (SELECT id, age + 1 AS a FROM people) t JOIN (SELECT person, sum(qty) AS q FROM orders GROUP BY person) u ON u.person = t.id ORDER BY t.id
SELECT count(*) AS n FROM people p WHERE age > (SELECT avg(age) FROM people q WHERE q.city = p.city)
WITH a AS (SELECT id, name FROM people WHERE age > 18), b AS (SELECT * FROM a WHERE id > 1) SELECT * FROM b ORDER BY id
WITH t (x, y) AS (SELECT id, city FROM people) SELECT y, count(*) AS n FROM t GROUP BY y ORDER BY y
WITH people AS (SELECT 1 AS id) SELECT * FROM people
WITH c AS (SELECT person, sum(amount) AS total FROM orders GROUP BY person) SELECT p.name, c.total FROM people p JOIN c ON c.person = p.id ORDER BY p.name
SELECT id FROM people WHERE id IN (WITH x AS (SELECT person FROM orders) SELECT person FROM x) ORDER BY id
SELECT id, row_number() OVER (ORDER BY age DESC NULLS LAST, id) AS rn, rank() OVER (ORDER BY age) AS r, dense_rank() OVER (ORDER BY age) AS dr FROM people ORDER BY id
SELECT id, city, row_number() OVER (PARTITION BY city ORDER BY id) AS rn, count(*) OVER (PARTITION BY city) AS n FROM people ORDER BY id
SELECT id, ntile(4) OVER (ORDER BY id) AS q, ntile(10) OVER (ORDER BY id) AS t FROM people ORDER BY id
SELECT id, lag(name) OVER (ORDER BY id) AS prev, lead(name, 2) OVER (ORDER BY id) AS next2, lag(age, 1, -1) OVER (ORDER BY id) AS pa FROM people ORDER BY id
SELECT id, first_value(name) OVER (ORDER BY id) AS f, last_value(name) OVER (ORDER BY id) AS l, last_value(name) OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING) AS l2 FROM people ORDER BY id
SELECT id, sum(age) OVER (ORDER BY id) AS run, sum(age) OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND 1 FOLLOWING) AS slide, min(age) OVER (ORDER BY id ROWS 2 PRECEDING) AS m2, max(name) OVER () AS mx FROM people ORDER BY id
SELECT id, sum(price) OVER (PARTITION BY active ORDER BY id) AS p, avg(age) OVER () AS a FROM people ORDER BY id
SELECT id, age, count(*) OVER (ORDER BY age) AS c, sum(id) OVER (ORDER BY age RANGE BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING) AS t FROM people ORDER BY id
SELECT o.id, p.name, sum(o.qty) OVER (PARTITION BY p.id ORDER BY o.id) AS q FROM orders o JOIN people p ON p.id = o.person ORDER BY o.id
SELECT * FROM ranked ORDER BY id
