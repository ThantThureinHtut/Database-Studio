-- 7 rows | Expand the anchor and first iteration. Gia is three levels below Ari.
WITH RECURSIVE staff_tree(id, depth) AS (
    SELECT id, 0 FROM employees WHERE manager_id IS NULL
    UNION ALL
    SELECT e.id, t.depth + 1 FROM employees e JOIN staff_tree t ON e.manager_id = t.id
    WHERE t.depth < 5
)
SELECT e.name, t.depth FROM staff_tree t JOIN employees e ON e.id = t.id
ORDER BY t.depth, e.id;

-- 5 rows | A bounded number sequence with a running total ending at 15.
WITH RECURSIVE seq(n) AS (
    SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 5
)
SELECT n, SUM(n) OVER (ORDER BY n ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS running
FROM seq ORDER BY n;
