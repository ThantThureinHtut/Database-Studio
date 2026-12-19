-- Select one statement at a time. Choose the database and schema on this tab.
-- Use Run for the first query. For the others choose Preview SQL, then load rows.
-- 1 row | Check location_name after every target switch.
SELECT id, location_name, stock_offset FROM locations ORDER BY id;

-- 3 rows | Pen has 10, 110, 210 or 310 units depending on the location.
SELECT id, name, qty FROM items ORDER BY id;

-- 5 rows | Kai has a missing email. Try sorting, finding and exporting these rows.
SELECT id, name, email, region FROM customers ORDER BY id;

-- 6 rows | Open Relationships and search warehouse_code to see the composite key.
SELECT id, customer_id, tenant_id, warehouse_code, status_code, total
FROM orders ORDER BY id;

-- 0 rows | Empty result.
SELECT id FROM orders WHERE id < 0;

-- 3 rows | Return to this query after a price update.
SELECT id, amount FROM price_list ORDER BY id;

-- 125 rows | Scroll through the grid and try sorting or exporting.
SELECT id, name, qty FROM batch_rows ORDER BY id;
