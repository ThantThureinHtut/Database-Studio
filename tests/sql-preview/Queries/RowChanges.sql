-- Enable Review each in Local / Test. Every change below works independently.
-- Check Before and After, then cancel to keep the original data or confirm once.
-- 1 change | Add row 93.
INSERT INTO order_copies (id,label,qty) VALUES (93,'New copy',8);

-- 2 changes | Type order_copies to confirm both inserts.
INSERT INTO order_copies (id,label,qty) VALUES (94,'Small',2),(95,'Large',7);

-- 1 change | Pending becomes Checked and 4 becomes 6.
UPDATE order_copies SET label = 'Checked', qty = 6 WHERE id = 91;

-- 1 change | Row 92 disappears. After shows a dash.
DELETE FROM order_copies WHERE id = 92 AND qty = 0;

-- 2 changes | Rounded prices 22.50 to 20.48 and 25.00 to 22.75.
UPDATE price_list SET amount = ROUND(amount * 0.91, 2) WHERE amount > 20.00;

-- 1 change | Remove only the item priced below 10.
DELETE FROM price_list WHERE amount * 2 < 20;

-- 1 change | The key shows Generated until the server assigns it.
INSERT INTO receipts (label) VALUES ('In store');
