-- Each statement removes a different row. Confirm these last.
-- 1 change | Inner join removes Pen.
DELETE i FROM items i INNER JOIN incoming s ON i.id = s.id WHERE s.id = 1 AND s.qty > 0;

-- 1 change | LEFT JOIN removes only Tape, which is absent from incoming.
DELETE i FROM items i LEFT JOIN incoming s ON i.id = s.id WHERE s.id IS NULL AND i.qty * 2 > 10;

-- 1 change | RIGHT JOIN removes Notebook. Unmatched incoming rows cannot be deleted here.
DELETE i FROM items i RIGHT JOIN incoming s ON i.id = s.id WHERE s.id >= 2 AND i.qty - s.qty > 0;

-- 1 change | Two changes match receipt 1. Only one receipt is removed.
DELETE r FROM receipts r JOIN changes s ON r.id = s.item_id WHERE r.id = 1;
