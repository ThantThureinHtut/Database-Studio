-- Run only via the workspace launcher in a fresh, empty sample location.
CREATE TABLE locations (
    id INT PRIMARY KEY, location_name VARCHAR(64) NOT NULL, stock_offset INT NOT NULL
);
CREATE TABLE customers (
    id INT PRIMARY KEY, name VARCHAR(64) NOT NULL, email VARCHAR(96) UNIQUE, region VARCHAR(16)
);
CREATE TABLE customer_profiles (
    customer_id INT PRIMARY KEY, tier VARCHAR(12) NOT NULL,
    FOREIGN KEY (customer_id) REFERENCES customers(id)
);
CREATE TABLE warehouses (
    tenant_id INT NOT NULL, code VARCHAR(8) NOT NULL, name VARCHAR(64) NOT NULL,
    PRIMARY KEY (tenant_id, code)
);
CREATE TABLE order_statuses (
    code VARCHAR(12) PRIMARY KEY, label VARCHAR(32) NOT NULL
);
CREATE TABLE orders (
    id INT PRIMARY KEY, customer_id INT, tenant_id INT NOT NULL, warehouse_code VARCHAR(8) NOT NULL,
    status_code VARCHAR(12) NOT NULL, total INT NOT NULL,
    FOREIGN KEY (customer_id) REFERENCES customers(id),
    FOREIGN KEY (tenant_id, warehouse_code) REFERENCES warehouses(tenant_id, code),
    FOREIGN KEY (status_code) REFERENCES order_statuses(code)
);
CREATE TABLE products (
    id INT PRIMARY KEY, name VARCHAR(64) NOT NULL, price INT NOT NULL
);
CREATE TABLE order_items (
    order_id INT NOT NULL, product_id INT NOT NULL, quantity INT NOT NULL,
    PRIMARY KEY (order_id, product_id),
    FOREIGN KEY (order_id) REFERENCES orders(id),
    FOREIGN KEY (product_id) REFERENCES products(id)
);
CREATE TABLE employees (
    id INT PRIMARY KEY, name VARCHAR(64) NOT NULL, manager_id INT,
    FOREIGN KEY (manager_id) REFERENCES employees(id)
);
CREATE TABLE items (
    id INT PRIMARY KEY, name VARCHAR(64) NOT NULL, qty INT
);
CREATE TABLE incoming (
    id INT PRIMARY KEY, name VARCHAR(64) NOT NULL, qty INT
);
CREATE TABLE changes (
    id INT PRIMARY KEY, item_id INT NOT NULL, delta INT NOT NULL,
    FOREIGN KEY (item_id) REFERENCES products(id)
);
CREATE TABLE price_list (
    id INT PRIMARY KEY, amount DECIMAL(12,2) NOT NULL,
    FOREIGN KEY (id) REFERENCES products(id)
);
CREATE TABLE order_copies (
    id INT PRIMARY KEY, label VARCHAR(64) NOT NULL, qty INT
);
CREATE TABLE batch_rows (
    id INT PRIMARY KEY, name VARCHAR(64) NOT NULL, qty INT NOT NULL
);
