SELECT INTERVAL 1 DAY, INTERVAL '90 minutes', seen - seen, -(seen - born) FROM people ORDER BY id
SELECT id, seen - born AS a, born - seen AS b, seen - TIMESTAMP '2000-01-01 12:00:00' AS c, born - DATE '2000-01-01' AS d FROM people ORDER BY id
SELECT INTERVAL 1 DAY + INTERVAL 2 HOUR AS a, INTERVAL 1 MONTH - INTERVAL 40 DAY AS b, INTERVAL 1 DAY * 3 AS c, 2 * INTERVAL 1 MONTH AS d, INTERVAL (id) MONTH * id AS e FROM people ORDER BY id
SELECT INTERVAL '29 days 24 hours' = INTERVAL '1 month' AS a, INTERVAL '29 days 48 hours' > INTERVAL '1 month' AS b, INTERVAL '1 month -1 day' < INTERVAL '30 days' AS c, INTERVAL '1 month -1 day' = INTERVAL '29 days' AS d, INTERVAL '-1 month 31 days' > INTERVAL '0 days' AS e, INTERVAL '1 month -40 days' < INTERVAL '0 days' AS f, INTERVAL '720 hours' = INTERVAL '1 month' AS g
SELECT INTERVAL '1.5' DAY AS a, INTERVAL '2.7' HOUR AS b, INTERVAL '2.7' SECOND AS c, INTERVAL '1.5 days' AS d, INTERVAL '1.5 seconds' AS e, INTERVAL '-1 day 02:30:00.25' AS f, INTERVAL '-01:00:00' AS g, INTERVAL '2.5 hours -3 minutes' AS h
SELECT id, INTERVAL (score) DAY AS a, INTERVAL (score) SECOND AS b, INTERVAL (score) MILLISECOND AS c, INTERVAL (price) HOUR AS d, INTERVAL (price) SECOND AS e, INTERVAL (score) MICROSECOND AS f, born + INTERVAL (score) DAY AS g FROM people WHERE score < 100 ORDER BY id
SELECT INTERVAL (0.0000015::DOUBLE) SECOND AS a, INTERVAL (0.0000025::DOUBLE) SECOND AS b, INTERVAL (0.0005::DOUBLE) MILLISECOND AS c, INTERVAL (0.0015::DOUBLE) MILLISECOND AS d, INTERVAL (-0.0000015::DOUBLE) SECOND AS e
SELECT CAST(INTERVAL '-1 month 3 days 04:05:06.5' AS VARCHAR) AS a, (INTERVAL 14 MONTH)::VARCHAR AS b, (INTERVAL 0 DAY)::VARCHAR AS c, (INTERVAL '-90 minutes')::VARCHAR AS d, (INTERVAL 1000 HOUR)::VARCHAR AS e, (INTERVAL 1 MICROSECOND)::VARCHAR AS f, (INTERVAL (-14) MONTH)::VARCHAR AS g
SELECT max(seen - born) AS a, min(seen - born) AS b, count(DISTINCT seen - born) AS c, string_agg(seen - born, ',') AS d FROM people
SELECT id FROM people WHERE seen - born > INTERVAL '30 years' OR seen - born < '1 day' ORDER BY seen - born
SELECT id, CASE WHEN id > 2 THEN seen - born END AS x, coalesce(seen - born, INTERVAL 0 DAY) AS y, (seen - born) || 'x' AS z, seen + (seen - born) AS t, (seen - seen) + born AS u FROM people ORDER BY id
SELECT DATE '2024-01-31', TIMESTAMP '2024-01-31 10:00:00', TIME '10:00:00', CAST('2024-01-31' AS DATETIME), CAST('1 day' AS INTERVAL)
SELECT born::TIMESTAMP, seen::DATE, seen::TIME, seen::VARCHAR, concat(seen, born) FROM people ORDER BY id
SELECT id FROM people WHERE born > DATE '2000-01-01' AND seen < TIMESTAMP '2024-02-01 08:30' ORDER BY id
SELECT id, born + 1 AS a, 1 + born AS b, born - tiny AS c, DATE '2024-02-28' + id AS d FROM people ORDER BY id
SELECT born + big AS a FROM people
SELECT DATE 'abc' AS a
SELECT INTERVAL 200000000 YEAR AS a
SELECT INTERVAL 1 DAY + born + INTERVAL 1 HOUR AS a, TIMESTAMP '2024-01-31' + INTERVAL '1 month 12:00:00' AS b FROM people ORDER BY id
SELECT seen - born AS age, count(*) AS n FROM people GROUP BY ALL ORDER BY ALL
SELECT INTERVAL '-1 day 720 hours' = INTERVAL '29 days' AS a, INTERVAL '30 days -24 hours' = INTERVAL '29 days' AS b, INTERVAL '1 month -31 days' = INTERVAL '-1 day' AS c, INTERVAL '1 day -1 hour' = INTERVAL '23 hours' AS d, INTERVAL '-29 days -24 hours' = INTERVAL '-1 month' AS e
