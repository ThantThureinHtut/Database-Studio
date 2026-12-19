-- Preview these on fresh data before any writes. None should offer a usable confirmation.
-- 0 changes | Pen already has this name.
UPDATE items SET name = 'Pen' WHERE id = 1;

-- 0 changes | No matching key.
DELETE FROM items WHERE id = 9999;

-- Blocked | Duplicate primary key.
INSERT INTO items (id,name,qty) VALUES (1,'Duplicate',99);

-- Blocked | Two different changes match Pen.
UPDATE items i INNER JOIN changes s ON i.id = s.item_id
SET i.qty = i.qty + s.delta WHERE i.id = 1;

-- Blocked | Wrong schema or database.
UPDATE wrong_location.items SET qty = 999 WHERE id = 1;

-- Blocked | Invalid calculation.
UPDATE items SET qty = qty / 0 WHERE id = 1;

-- Blocked | The review limit is 100 matches.
UPDATE items i INNER JOIN batch_rows s ON i.name = s.name
SET i.qty = i.qty + s.qty WHERE i.id = 1;
