SELECT * FROM people ORDER BY id
SELECT id, name AS who, age FROM people WHERE age > 18 ORDER BY id
SELECT p.* FROM people AS p WHERE p.city = 'Paris' ORDER BY p.id DESC
SELECT DISTINCT city FROM people ORDER BY city
SELECT DISTINCT city FROM people ORDER BY city DESC NULLS FIRST
SELECT age FROM people ORDER BY age
SELECT age FROM people ORDER BY age DESC
SELECT id FROM people ORDER BY age NULLS FIRST, id
SELECT id, age FROM people ORDER BY 2 DESC, 1 LIMIT 3 OFFSET 1
SELECT id FROM people ORDER BY id LIMIT 2
SELECT id FROM people ORDER BY id OFFSET 4
SELECT id FROM people ORDER BY name
SELECT o.id AS oid, p.name FROM orders o JOIN people p ON p.id = o.person ORDER BY o.id
SELECT o.id AS oid, p.name FROM orders o LEFT JOIN people p ON p.id = o.person ORDER BY o.id
SELECT o.id AS oid, p.name, r.code FROM orders o INNER JOIN people p ON p.id = o.person LEFT OUTER JOIN sales.regions r ON r.name = p.city ORDER BY oid
SELECT id FROM people WHERE city IN ('Paris', 'Nice') ORDER BY id
SELECT id FROM people WHERE city NOT IN ('Paris', 'Nice') ORDER BY id
SELECT id FROM people WHERE age BETWEEN 18 AND 40 ORDER BY id
SELECT id FROM people WHERE age NOT BETWEEN 18 AND 40 ORDER BY id
SELECT id FROM people WHERE name LIKE '%a%' ORDER BY id
SELECT id FROM people WHERE name ILIKE 'a%' OR name ILIKE 'É%' ORDER BY id
SELECT id FROM people WHERE name NOT LIKE '_o_' ORDER BY id
SELECT id FROM orders WHERE note LIKE '%y_z' ORDER BY id
SELECT id FROM people WHERE city IS NULL OR age IS NULL ORDER BY id
SELECT id FROM people WHERE NOT active ORDER BY id
SELECT id FROM people WHERE active AND (age > 30 OR city = 'Nice') ORDER BY id
SELECT id FROM people WHERE born >= '2000-01-01' ORDER BY id
SELECT id FROM people WHERE seen < '2024-01-31 00:00:00' ORDER BY id
SELECT id FROM people WHERE id = '3'
SELECT id FROM people WHERE price > 3.33 ORDER BY id
SELECT id FROM people WHERE score > 2 ORDER BY id
SELECT id, age + 1 AS a1, age * 2 AS a2, age / 4 AS a3, age // 4 AS a4, age % 5 AS a5, -age AS a6 FROM people ORDER BY id
SELECT id, price * 2 AS p2, price + 1 AS p3, price - 0.01 AS p4, price / 4 AS p5, price % 1 AS p6, price * price AS p7 FROM people ORDER BY id
SELECT id, score * 2 AS s2, score + age AS s3, score / 2 AS s4 FROM people ORDER BY id
SELECT 7 / 2 AS a, 7 // 2 AS b, -7 // 2 AS c, 7 % -3 AS d, -7 % 3 AS e, 1 // 0 AS f, 0.1 + 0.2 AS g, 1.50 * 2 AS h, 2 + 3 * 4 - 1 AS i, 10 - 2 - 3 AS j, 1 + 2 // 2 AS k, 'a' || 1 + 2 AS l
SELECT tiny + 1 AS t1 FROM people WHERE id <> 2 ORDER BY id
SELECT tiny + 1 AS t1 FROM people ORDER BY id
SELECT big + 1 AS b1 FROM people ORDER BY id
SELECT big * 2 AS b2 FROM people WHERE id < 4 ORDER BY id
SELECT u + 100 AS x FROM nums ORDER BY i
SELECT u + s AS x FROM nums ORDER BY i
SELECT i, u + i AS x FROM nums ORDER BY i NULLS FIRST
SELECT h + 1 AS x FROM nums ORDER BY i
SELECT id, name || '-' || city AS nc, name || id AS ni, city || NULL AS cn, name || active AS na FROM people ORDER BY id
SELECT id, lower(name) AS l, upper(name) AS u, length(name) AS n FROM people ORDER BY id
SELECT id, substr(name, 2) AS a, substr(name, 0, 2) AS b, substr(name, -2, 2) AS c, substring(name, 2, -1) AS d, substr(name, -10, 3) AS e, substr(name, 10) AS f FROM people ORDER BY id
SELECT id, coalesce(city, name, 'none') AS c, ifnull(age, 0) AS a, nullif(city, 'Paris') AS n, coalesce(age, price) AS ap FROM people ORDER BY id
SELECT id, abs(score) AS a, abs(price) AS b, abs(age - 40) AS c, round(score) AS d, round(score, 1) AS e, round(price, 1) AS f, round(price) AS g, round(age, -1) AS h FROM people ORDER BY id
SELECT round(2.5) AS a, round(-2.5) AS b, round(1.005, 2) AS c, round(15, -1) AS d, round(-15, -1) AS e, round(2.675::DOUBLE, 2) AS f, round(-0.5::DOUBLE) AS g
SELECT id, CASE WHEN age >= 18 THEN 'adult' WHEN age IS NULL THEN 'unknown' ELSE 'child' END AS kind, CASE city WHEN 'Paris' THEN 1 WHEN 'Lyon' THEN 2 END AS code, CASE WHEN active THEN price ELSE 0 END AS p FROM people ORDER BY id
SELECT id, CAST(age AS VARCHAR) AS a, CAST(price AS INTEGER) AS b, CAST(score AS INTEGER) AS c, CAST(price AS DOUBLE) AS d, CAST(age AS DECIMAL(5,1)) AS e, CAST(score AS DECIMAL(6,1)) AS f, age::BIGINT AS g, CAST(active AS INTEGER) AS h, CAST(price AS VARCHAR) AS i, CAST(born AS VARCHAR) AS j FROM people WHERE id < 6 ORDER BY id
SELECT CAST('12' AS INTEGER) AS a, CAST(' 7 ' AS BIGINT) AS b, CAST('t' AS BOOLEAN) AS c, CAST('no' AS BOOLEAN) AS d, CAST('1.25' AS DECIMAL(4,1)) AS e, CAST('2024-02-29' AS DATE) AS f, CAST(2.5 AS INTEGER) AS g, CAST(2.5::DOUBLE AS INTEGER) AS h, CAST(3.5::DOUBLE AS INTEGER) AS i, CAST(-2.5 AS INTEGER) AS j
SELECT CAST('abc' AS INTEGER) AS a
SELECT CAST(score AS INTEGER) AS c FROM people ORDER BY id
SELECT count(*) AS n, count(age) AS na, sum(age) AS sa, avg(age) AS aa, min(name) AS mn, max(name) AS mx, sum(price) AS sp, avg(price) AS ap, sum(score) AS ss, avg(score) AS sc, min(born) AS mb, max(seen) AS ms FROM people
SELECT city, count(*) AS n, sum(age) AS s FROM people GROUP BY city ORDER BY city NULLS FIRST
SELECT city AS c, count(*) AS n FROM people GROUP BY c HAVING count(*) > 1 ORDER BY c
SELECT active, avg(score) AS a FROM people GROUP BY 1 ORDER BY 1
SELECT count(*) AS n, sum(age) AS s, max(age) AS m FROM people WHERE id > 100
SELECT sum(d) AS s, avg(d) AS a FROM nums
SELECT sum(i) AS s, avg(i) AS a, sum(u) AS su, min(u) AS mu, max(s) AS ms FROM nums
SELECT sum(h) AS s FROM nums
SELECT p.name, count(o.id) AS n, sum(o.amount) AS total FROM people p LEFT JOIN orders o ON o.person = p.id GROUP BY p.name ORDER BY total DESC NULLS LAST, p.name
SELECT upper(city) AS c, min(age) AS lo FROM people GROUP BY upper(city) ORDER BY c
SELECT avg(small) AS a, sum(small) AS s, min(small) AS m FROM people
SELECT id FROM people UNION ALL SELECT id FROM orders ORDER BY id DESC LIMIT 5
SELECT name AS n FROM people WHERE id < 3 UNION ALL SELECT note FROM orders WHERE id > 13 ORDER BY 1
SELECT 1 AS x UNION ALL SELECT 2.5 ORDER BY x
SELECT * FROM adults ORDER BY id
SELECT * FROM per_city
SELECT * FROM adult_names ORDER BY who
SELECT * FROM order_lines ORDER BY id
SELECT * FROM sales.region_list ORDER BY label NULLS FIRST
SELECT * FROM recent
SELECT * FROM labels ORDER BY id
SELECT * FROM unnamed ORDER BY 1
SELECT 1 + 1 AS two, 'x' AS s, NULL AS n, true AS t
SELECT id, age > 30 AS old, city = 'Paris' AND active AS pa, NOT active AS na, age IS NOT NULL AS known FROM people ORDER BY id
SELECT id, 2 IN (1, NULL) AS a, age IN (36, NULL) AS b, age NOT IN (7, 18) AS c FROM people ORDER BY id
SELECT id, tiny * 1 AS t, tiny + 1000 AS w FROM people WHERE tiny < 100 ORDER BY id
SELECT DISTINCT active, city = 'Paris' AS paris FROM people ORDER BY active NULLS FIRST, paris
SELECT id FROM people WHERE mood IS NULL
SELECT id, price FROM people ORDER BY price DESC LIMIT 2
SELECT max(price) - min(price) AS spread, count(*) * 2 AS twice FROM people
