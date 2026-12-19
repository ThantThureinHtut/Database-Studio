-- Start with fresh items. You can confirm each statement once in any order.
-- 1 change | Inner join adds 5 to Pen. Notebook matches but stays unchanged.
UPDATE i SET qty = i.qty + s.qty
FROM items i INNER JOIN incoming s ON i.id = s.id WHERE s.id <= 2;

-- 1 change | LEFT JOIN. Tape has no source row. Subtract 3 from its stock.
UPDATE i SET qty = i.qty - COALESCE(s.qty,3)
FROM items i LEFT JOIN incoming s ON i.id = s.id WHERE s.id IS NULL;

-- 1 change | RIGHT JOIN. Increase Notebook by 2. Missing items 3 and 5 stay missing.
UPDATE i SET qty = CASE WHEN s.qty = 0 THEN i.qty + 2 ELSE i.qty END
FROM items i RIGHT JOIN incoming s ON i.id = s.id WHERE s.id >= 2;
