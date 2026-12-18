SELECT id + 1, ID * 2, p.id - 1, age / 4, age // 4, age % 5, -age, +age, - 1, -(2.5), 00012, 1.50, .5, -0, 'it''s', NULL FROM people p ORDER BY id
SELECT id, age > 30, age <> 7, age != 8, age == 36, age <= 18, NOT active, active AND age > 1 AND city = 'Paris', active OR (age < 10 OR age > 50), true, false FROM people ORDER BY id
SELECT id, age IS NULL, city IS NOT NULL, city IN ('Paris', 'Nice'), city NOT IN ('Lyon'), age BETWEEN 18 AND 40, age NOT BETWEEN 18 AND 40, name LIKE '%a%', name NOT LIKE '_o_', name ILIKE 'a%', name NOT ILIKE 'b%', name ~~ 'D%' FROM people ORDER BY id
SELECT id, name || '-' || city, lower(name), UPPER(name), length(name), substr(name, 2), substring(name, 1, 2), abs(age - 40), round(score, 1), coalesce(city, name), ifnull(age, 0), nullif(city, 'Paris') FROM people ORDER BY id
SELECT id, CASE WHEN age >= 18 THEN 'adult' WHEN age IS NULL THEN 'unknown' ELSE 'child' END, CASE city WHEN 'Paris' THEN 1 WHEN 'Lyon' THEN 2 END, CAST(age AS VARCHAR), age::BIGINT, CAST(price AS DECIMAL(6,1)), CAST(age AS DOUBLE), CAST(tiny AS INTEGER), CAST(active AS INT) FROM people ORDER BY id
SELECT city, count(*), count(age), sum(age), avg(age), min(name), max(name), sum(price) + 1 FROM people GROUP BY city ORDER BY city NULLS FIRST
SELECT * FROM (SELECT id, age + 1 FROM people) t ORDER BY id
WITH t AS (SELECT id * 10 FROM people) SELECT * FROM t ORDER BY 1
SELECT name, "name" || 'x', p."name" || 'y' FROM people p WHERE id < 3 ORDER BY id
SELECT id + 1 FROM people UNION ALL SELECT id FROM orders ORDER BY 1 LIMIT 3
SELECT id, trim(name) AS a, trim(name, 'A') AS b, ltrim(city, 'P') AS c, rtrim(city, 's') AS d, trim(' x ') AS e, replace(name, 'e', 'E') AS f, replace(city, '', 'z') AS g, strpos(name, 'e') AS h, instr(city, 'i') AS i, strpos(name, '') AS j, trim(city, NULL) AS k FROM people ORDER BY id
SELECT id, concat(name, '-', city) AS a, concat(id, active, price, born) AS b, concat(NULL) AS c, sign(age - 36) AS d, sign(score) AS e, sign(price) AS f, floor(score) AS g, ceil(score) AS h, ceiling(price) AS i, floor(price) AS j, floor(age) AS k, sign(tiny) AS l FROM people ORDER BY id
SELECT id, greatest(age, 18) AS a, least(age, 20, id) AS b, greatest(price, 1) AS c, least(score, 1) AS d, greatest(name, city) AS e, least(born, born) AS f, greatest(NULL, NULL) AS g FROM people ORDER BY id
SELECT id, greatest(tiny, 1) AS a, greatest(tiny, 300) AS b, least(big, 1) AS c FROM people WHERE tiny IS NOT NULL ORDER BY id
SELECT id, date_trunc('month', born) AS a, date_trunc('year', seen) AS b, date_trunc('week', born) AS c, date_trunc('quarter', seen) AS d, date_trunc('hour', seen) AS e, date_trunc('MINUTE', seen) AS f, year(born) AS g, month(seen) AS h, day(born) AS i, date_trunc('second', seen) AS j, date_trunc('day', seen) AS k FROM people ORDER BY id
SELECT id, strftime(born, '%Y-%m-%d') AS a, strftime(seen, '%d/%m/%Y %H:%M:%S') AS b, strftime(born, '%-d %-m %y %-y %j %-j %b %h %B %a %A %%') AS c, strftime(seen, '%I %p %f %g %W %U %w %u %-H %-I %-M %-S') AS d FROM people ORDER BY id
SELECT trim(name), ltrim(name), rtrim(name), replace(name, 'a', 'b'), strpos(name, 'a'), instr(name, 'a'), concat(name, 1), sign(age), floor(price), ceil(price), ceiling(price), greatest(age, 1), least(age, 2), date_trunc('month', born), year(born), month(born), day(born), strftime(born, '%Y') FROM people ORDER BY id
SELECT strftime(born, '%Q') AS a FROM people
