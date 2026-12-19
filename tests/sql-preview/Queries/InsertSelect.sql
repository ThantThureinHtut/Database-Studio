-- Preview independently on fresh sample data. The new IDs do not overlap.
-- 2 changes | Plain SELECT. IDs 201 and 202.
INSERT INTO order_copies (id,label,qty)
SELECT id + 200, name, qty FROM incoming WHERE id <= 2;

-- 2 changes | Inner join. IDs 301 and 302, quantities 50 and 0 at the main location.
INSERT INTO order_copies (id,label,qty)
SELECT i.id + 300, UPPER(i.name), i.qty * s.qty
FROM items i JOIN incoming s ON i.id = s.id;

-- 2 changes | LEFT JOIN. Box becomes 9 and Ruler becomes 2, even with NULL stock.
INSERT INTO order_copies (id,label,qty)
SELECT s.id + 400, s.name, COALESCE(s.qty,0) + 2
FROM incoming s LEFT JOIN items i ON s.id = i.id WHERE i.id IS NULL;

-- 2 changes | RIGHT JOIN. IDs 503 and 505, quantities 14 and 0.
INSERT INTO order_copies (id,label,qty)
SELECT s.id + 500, CONCAT(s.name,' copy'), CASE WHEN s.qty IS NULL THEN 0 ELSE s.qty * 2 END
FROM items i RIGHT JOIN incoming s ON i.id = s.id WHERE i.id IS NULL;

-- 4 changes | Composite warehouse key. Two distinct HQ warehouses.
INSERT INTO order_copies (id,label,qty)
SELECT o.id + 600, w.name, o.total
FROM orders o JOIN warehouses w ON o.tenant_id = w.tenant_id AND o.warehouse_code = w.code
WHERE o.id <= 104;

-- 2 changes | Both receipt IDs show Generated before confirmation.
INSERT INTO receipts (label)
SELECT name FROM products WHERE id <= 2;
