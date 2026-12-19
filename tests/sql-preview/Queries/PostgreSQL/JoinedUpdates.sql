-- Start with fresh items. You can confirm each statement once in any order.
-- 1 change | Inner join adds 5 to Pen. Notebook matches but stays unchanged.
UPDATE items i SET qty = i.qty + s.qty
FROM incoming s
WHERE i.id = s.id AND s.id <= 2;

-- 1 change | LEFT JOIN. Tape has no source row. Subtract 3 from its stock.
UPDATE items i SET qty = i.qty - COALESCE(s.qty,3)
FROM items a LEFT JOIN incoming s ON a.id = s.id
WHERE i.id = a.id AND s.id IS NULL;

-- 1 change | RIGHT JOIN. Increase Notebook by 2. Missing items 3 and 5 stay missing.
UPDATE items i SET qty = CASE WHEN s.qty = 0 THEN i.qty + 2 ELSE i.qty END
FROM items a RIGHT JOIN incoming s ON a.id = s.id
WHERE i.id = a.id AND s.id >= 2;
