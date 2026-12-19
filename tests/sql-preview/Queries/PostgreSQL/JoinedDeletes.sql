-- Each statement removes a different row. Confirm these last.
-- 1 change | Inner join removes Pen.
DELETE FROM items i
USING incoming s
WHERE i.id = s.id AND s.id = 1 AND s.qty > 0;

-- 1 change | LEFT JOIN removes only Tape, which is absent from incoming.
DELETE FROM items i
USING items a LEFT JOIN incoming s ON a.id = s.id
WHERE i.id = a.id AND s.id IS NULL AND i.qty * 2 > 10;

-- 1 change | RIGHT JOIN removes Notebook. Unmatched incoming rows cannot be deleted here.
DELETE FROM items i
USING items a RIGHT JOIN incoming s ON a.id = s.id
WHERE i.id = a.id AND s.id >= 2 AND i.qty - s.qty > 0;

-- 1 change | Two changes match receipt 1. Only one receipt is removed.
DELETE FROM receipts r USING changes s WHERE r.id = s.item_id AND r.id = 1;
