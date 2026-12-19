-- Inspect each CTE, subquery and join in Preview SQL.
-- 2 rows | Customers with multiple orders. Maya spent 30 and Leo spent 54.
WITH totals AS (
    SELECT customer_id, COUNT(*) AS purchases, SUM(total) AS spent
    FROM orders WHERE customer_id IS NOT NULL
    GROUP BY customer_id HAVING COUNT(*) > 1
)
SELECT c.name, t.purchases, t.spent
FROM customers c JOIN totals t ON t.customer_id = c.id ORDER BY c.id;

-- 2 rows | CTE feeding a derived table and a join.
WITH recent AS (SELECT id, customer_id FROM orders WHERE id > 101)
SELECT c.name, x.id FROM customers c
JOIN (SELECT customer_id, id FROM recent WHERE id < 104) x ON x.customer_id = c.id
ORDER BY x.id;

-- 5 rows | A correlated scalar query. Two latest IDs are NULL.
SELECT c.name, (SELECT MAX(o.id) FROM orders o WHERE o.customer_id = c.id) AS latest
FROM customers c ORDER BY c.id;

-- 2 rows | Nested IN.
SELECT id, name FROM customers
WHERE id IN (SELECT customer_id FROM orders WHERE status_code = 'open') ORDER BY id;

-- 1 row | Ruler has no order lines.
SELECT p.id, p.name FROM products p
WHERE NOT EXISTS (SELECT i.product_id FROM order_items i WHERE i.product_id = p.id);

-- 2 rows | Inspect the inner WITH and the outer result.
WITH open_orders AS (
    WITH active AS (SELECT id, customer_id FROM orders WHERE status_code = 'open')
    SELECT id, customer_id FROM active
)
SELECT c.name, o.id FROM customers c
JOIN open_orders o ON o.customer_id = c.id ORDER BY o.id;
