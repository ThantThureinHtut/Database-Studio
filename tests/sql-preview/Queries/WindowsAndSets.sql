-- 6 rows | Two overlapping sets. IDs 103 and 104 occur only once.
SELECT id FROM orders WHERE id <= 104
UNION SELECT id FROM orders WHERE id >= 103 ORDER BY id;

-- 8 rows | The same sets with both copies of 103 and 104.
SELECT id FROM orders WHERE id <= 104
UNION ALL SELECT id FROM orders WHERE id >= 103 ORDER BY id;

-- 6 rows | Running total ends at 108. The first previous value is NULL.
SELECT id, total, LAG(total) OVER (ORDER BY id) AS previous_total,
       SUM(total) OVER (ORDER BY id ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS running_total
FROM orders ORDER BY id;

-- 6 rows | Two orders share a total of 18. Compare their ranks and row numbers.
SELECT id, total, DENSE_RANK() OVER (ORDER BY total DESC) AS price_rank,
       ROW_NUMBER() OVER (PARTITION BY status_code ORDER BY id) AS status_position
FROM orders ORDER BY id;

-- 3 rows | Follow a UNION ALL into a window and inspect the highest order per customer.
WITH ranked AS (
    WITH combined AS (
        SELECT customer_id, total FROM orders WHERE status_code = 'open'
        UNION ALL SELECT customer_id, total FROM orders WHERE status_code <> 'open'
    )
    SELECT customer_id, total,
           ROW_NUMBER() OVER (PARTITION BY customer_id ORDER BY total DESC) AS pos
    FROM combined
)
SELECT c.name, r.total FROM customers c
JOIN ranked r ON c.id = r.customer_id WHERE r.pos = 1 ORDER BY c.id;
