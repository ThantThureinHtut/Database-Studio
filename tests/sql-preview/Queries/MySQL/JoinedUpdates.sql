-- Start with fresh items. You can confirm each statement once in any order.
-- 1 change | Inner join adds 5 to Pen. Notebook matches but stays unchanged.
UPDATE items i INNER JOIN incoming s ON i.id = s.id
SET i.qty = i.qty + s.qty WHERE s.id <= 2;

-- 1 change | LEFT JOIN. Tape has no source row. Subtract 3 from its stock.
UPDATE items i LEFT JOIN incoming s ON i.id = s.id
SET i.qty = i.qty - COALESCE(s.qty,3) WHERE s.id IS NULL;

-- 1 change | RIGHT JOIN. Increase Notebook by 2. Missing items 3 and 5 stay missing.
UPDATE items i RIGHT JOIN incoming s ON i.id = s.id
SET i.qty = CASE WHEN s.qty = 0 THEN i.qty + 2 ELSE i.qty END WHERE s.id >= 2;
