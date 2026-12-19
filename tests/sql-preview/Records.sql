-- All names, addresses and transactions are synthetic.
INSERT INTO customers VALUES
    (1,'Maya','maya@example.test','East'),(2,'Leo','leo@example.test','West'),
    (3,'Noor','noor@example.test','East'),(4,'Kai',NULL,'South'),
    (5,'Zara','zara@example.test','North');
INSERT INTO customer_profiles VALUES (1,'Gold'),(2,'Silver'),(4,'Silver');
INSERT INTO warehouses VALUES (1,'HQ','Central'),(1,'W','West Depot'),(2,'HQ','Harbor');
INSERT INTO order_statuses VALUES ('open','Open'),('paid','Paid'),('closed','Closed'),('void','Canceled');
INSERT INTO orders VALUES
    (101,1,1,'HQ','paid',18),(102,2,1,'W','open',30),(103,1,2,'HQ','open',12),
    (104,NULL,1,'HQ','paid',6),(105,3,1,'W','closed',18),(106,2,2,'HQ','paid',24);
INSERT INTO products VALUES (1,'Pen',3),(2,'Notebook',6),(3,'Box',12),(4,'Tape',4),(5,'Ruler',5);
INSERT INTO order_items VALUES
    (101,1,2),(101,2,2),(102,3,2),(102,2,1),(103,4,3),
    (104,1,2),(105,3,1),(105,2,1),(106,3,2);
INSERT INTO employees VALUES (1,'Ari',NULL);
INSERT INTO employees VALUES (2,'Bea',1),(3,'Chen',1);
INSERT INTO employees VALUES (4,'Dara',2),(5,'Eli',2),(6,'Fay',3);
INSERT INTO employees VALUES (7,'Gia',6);
INSERT INTO incoming VALUES (1,'Pen',5),(2,'Notebook',0),(3,'Box',7),(5,'Ruler',NULL);
INSERT INTO changes VALUES (1,1,3),(2,1,2),(3,2,0),(4,3,7);
INSERT INTO price_list VALUES (1,22.50),(2,25.00),(3,9.99);
INSERT INTO order_copies VALUES (91,'Pending',4),(92,'Delete me',0);
INSERT INTO items (id,name,qty)
SELECT 1,'Pen',10+stock_offset FROM locations;
INSERT INTO items (id,name,qty)
SELECT 2,'Notebook',20+stock_offset FROM locations;
INSERT INTO items (id,name,qty)
SELECT 4,'Tape',30+stock_offset FROM locations;
INSERT INTO batch_rows (id,name,qty)
SELECT (a.id-1)*25 + (b.id-1)*5 + c.id, 'Pen', 1
FROM customers a CROSS JOIN products b CROSS JOIN customers c;
