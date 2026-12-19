-- Select one statement and open Preview SQL. Click a join to inspect its rows.
-- 5 rows | Guest order 104 has no customer.
SELECT c.name, o.id, o.total
FROM customers c JOIN orders o ON c.id = o.customer_id
ORDER BY o.id;

-- 7 rows | Kai and Zara have no orders.
SELECT c.name, o.id FROM customers c
LEFT JOIN orders o ON o.customer_id = c.id ORDER BY c.id, o.id;

-- 6 rows | Keep guest order 104. Its customer is NULL.
SELECT c.name, o.id FROM customers c
RIGHT JOIN orders o ON o.customer_id = c.id ORDER BY o.id;

-- 6 rows | HQ appears in two tenants. Follow both key columns to the correct warehouse.
SELECT o.id, c.name AS customer, w.name AS warehouse, s.label
FROM orders o
LEFT JOIN customers c ON o.customer_id = c.id
JOIN warehouses w ON o.tenant_id = w.tenant_id AND o.warehouse_code = w.code
JOIN order_statuses s ON o.status_code = s.code
ORDER BY o.id;

-- 8 rows | Follow order_items from customers to products.
SELECT c.name AS customer, o.id AS order_id, p.name AS product, i.quantity
FROM customers c JOIN orders o ON c.id = o.customer_id
JOIN order_items i ON o.id = i.order_id
JOIN products p ON i.product_id = p.id
ORDER BY o.id, p.id;

-- 5 rows | One optional customer profile per customer.
SELECT c.name, p.tier FROM customers c
LEFT JOIN customer_profiles p ON c.id = p.customer_id ORDER BY c.id;

-- 7 rows | A self join with two different aliases.
SELECT e.name, m.name AS manager FROM employees e
LEFT JOIN employees m ON e.manager_id = m.id ORDER BY e.id;

-- 2 rows | Customers without orders.
SELECT c.id, c.name FROM customers c
LEFT JOIN orders o ON c.id = o.customer_id WHERE o.id IS NULL ORDER BY c.id;
