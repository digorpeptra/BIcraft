SELECT sum(coalesce(price, 0)) AS a, avg(coalesce(price, 0)) AS b, sum(CASE WHEN id = 1 THEN 1.5 ELSE 2.25 END) AS c, sum(CASE WHEN id < 3 THEN price ELSE 0 END) AS d FROM people
SELECT id, sum(coalesce(price, 0)) OVER (ORDER BY id) AS a, sum(CASE WHEN id % 2 = 0 THEN 1 ELSE 0.125 END) OVER (ORDER BY id ROWS 1 PRECEDING) AS b FROM people ORDER BY id
SELECT greatest(sum(greatest(price, 0)), 1.125) AS a, sum(price * (1 - coalesce(price, 0))) AS b FROM people
SELECT round(90000000000000000000000000000000000000, -38) AS a, round(123.4::DOUBLE, -400) AS b, round(-170::BIGINT, -2) AS c, round(149::INTEGER, -2) AS d, round(-150::INTEGER, -2) AS e
