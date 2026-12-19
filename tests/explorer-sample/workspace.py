"""Build the isolated DataStudio Explorer sample using only the project fixtures."""
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import sys

HERE = Path(__file__).resolve().parent
SOURCE = HERE.parent / "sql-preview"
TABLES = (SOURCE / "Tables.sql").read_text()
RECORDS = (SOURCE / "Records.sql").read_text()
DATABASES = (("Nov2026Db", "Nov2026Db", 0), ("DbTest", "dbo", 200))
VIEWS = {
    "customer_orders": """SELECT o.id, c.name AS customer, o.status_code, o.total
        FROM orders o LEFT JOIN customers c ON o.customer_id = c.id""",
    "order_details": """SELECT i.order_id, i.product_id, p.name, i.quantity, i.quantity * p.price AS line_total
        FROM order_items i JOIN products p ON p.id = i.product_id""",
    "sales_by_region": """SELECT c.region, COUNT(*) AS order_count, SUM(o.total) AS sales
        FROM customers c JOIN orders o ON c.id = o.customer_id GROUP BY c.region""",
    "low_stock": "SELECT id, name, qty FROM items WHERE qty < 25",
}


def schema_sql(database, schema, offset):
    key = "INT IDENTITY" if schema else "INTEGER"
    tables = TABLES + f"CREATE TABLE receipts (id {key} PRIMARY KEY, label VARCHAR(64) NOT NULL);\n"
    marker = f"INSERT INTO locations VALUES (1,'{database} / {schema or 'main'}',{offset});\n"
    records = RECORDS + "INSERT INTO receipts (label) VALUES ('Counter');\n"
    sql = tables + marker + records
    for name, query in VIEWS.items():
        if schema:
            sql += "GO\n"
        sql += f"CREATE VIEW {name} AS {query};\n"
    if not schema:
        return sql
    # Only the fixed SQL fragments above enter this dialect conversion.
    qualified = re.sub(r"\b(CREATE TABLE|CREATE VIEW|INSERT INTO|REFERENCES|FROM|JOIN) ([a-z_]+)",
                       rf"\1 [{schema}].[\2]", sql)
    return qualified + f"""GO
CREATE SEQUENCE [{schema}].invoice_number AS INT START WITH 1001 INCREMENT BY 1;
GO
CREATE PROCEDURE [{schema}].orders_for_customer @customer_id INT AS
    SELECT id, total FROM [{schema}].orders WHERE customer_id = @customer_id;
GO
CREATE FUNCTION [{schema}].line_amount (@qty INT, @price INT)
RETURNS INT AS BEGIN RETURN @qty * @price; END;
GO
CREATE INDEX ix_orders_customer ON [{schema}].orders(customer_id);
GO
"""


def seed():
    password = sys.stdin.read(28)
    if not re.fullmatch(r"Pr![a-f0-9]{24}", password):
        raise ValueError("Invalid sample login")
    print(f"CREATE LOGIN preview WITH PASSWORD='{password}';\nGO")
    print("GRANT VIEW ANY DEFINITION TO preview;\nGO")
    for database, schema, offset in DATABASES:
        print(f"CREATE DATABASE [{database}];\nGO\nUSE [{database}];\nGO")
        if schema != "dbo":
            print(f"CREATE SCHEMA [{schema}];\nGO")
        print(f"CREATE USER preview FOR LOGIN preview WITH DEFAULT_SCHEMA=[{schema}];")
        print("GRANT SELECT, VIEW DEFINITION TO preview;\nGO")
        print(schema_sql(database, schema, offset))
        print(f"""IF (SELECT COUNT(*) FROM sys.tables WHERE is_ms_shipped=0) <> 16 THROW 50001, 'table count', 1;
IF (SELECT COUNT(*) FROM sys.views WHERE is_ms_shipped=0) <> 4 THROW 50001, 'view count', 1;
IF (SELECT SUM(p.rows) FROM sys.tables t JOIN sys.partitions p ON t.object_id=p.object_id
    WHERE t.is_ms_shipped=0 AND p.index_id IN (0,1)) <> 185 THROW 50001, 'row count', 1;
IF (SELECT COUNT(*) FROM [{schema}].order_details) <> 9 THROW 50001, 'join count', 1;
IF (SELECT qty FROM [{schema}].items WHERE id=1) <> {offset+10} THROW 50001, 'location', 1;
EXECUTE AS USER = 'preview';
IF HAS_PERMS_BY_NAME('[{schema}].[orders]', 'OBJECT', 'SELECT') <> 1 THROW 50001, 'missing read', 1;
IF HAS_PERMS_BY_NAME('[{schema}].[orders]', 'OBJECT', 'UPDATE') <> 0 THROW 50001, 'unexpected write', 1;
REVERT;
GO""")


def query_files(server):
    yield "Query.sql", "SELECT id, name, email, region FROM customers ORDER BY id;\n"
    for filename, view, sort in [
        ("Orders", "customer_orders", "id"),
        ("Sales", "sales_by_region", "region"),
        ("Stock", "low_stock", "id"),
        ("OrderLines", "order_details", "order_id, product_id"),
    ]:
        yield f"Reports/{filename}.sql", f"SELECT * FROM {view} ORDER BY {sort};\n"
    source = SOURCE / "Queries"
    yield "Practice/StartHere.sql", (source / "StartHere.sql").read_text()
    if server:
        for name in ["JoinPaths.sql", "DataFlow.sql", "WindowsAndSets.sql", "SQLServer/RecursiveQueries.sql"]:
            path = source / name
            # SQL Server cannot execute the preview compiler's nested WITH examples.
            statements = path.read_text().split(";")
            script = ";".join(s for s in statements if not re.search(r"AS\s*\(\s*WITH\b", s))
            yield f"Practice/{path.name}", script.rstrip() + "\n"


def check_queries():
    for database, _, _ in DATABASES:
        print(f"USE [{database}];\nGO\nEXECUTE AS USER = 'preview';\nGO")
        for _, script in query_files(True):
            print(script, "GO", sep="\n")
        print("REVERT;\nGO")


def workspace(root, setup):
    path = root / "Store.sqlite"
    if path.exists():
        raise FileExistsError("Choose a fresh sample folder")
    with sqlite3.connect(path) as db:
        db.executescript("PRAGMA foreign_keys=ON; BEGIN;\n" + schema_sql("Sample store", None, 0) + "COMMIT;")
        tables = db.execute("SELECT name FROM sqlite_master WHERE type='table'").fetchall()
        rows = sum(db.execute(f'SELECT COUNT(*) FROM "{name}"').fetchone()[0] for name, in tables)
        if len(tables) != 16 or rows != 185 or db.execute("PRAGMA foreign_key_check").fetchone():
            raise ValueError("Sample table validation failed")
        if db.execute("SELECT COUNT(*) FROM order_details").fetchone() != (9,):
            raise ValueError("Sample join validation failed")
    db.close()
    port = (setup / "port").read_text().strip()
    if not port.isdecimal() or not 1024 < int(port) < 65536:
        raise ValueError("Expected a local sample port")
    shutil.copyfile(setup / "ca.pem", root / "ca.pem")
    profiles = []
    for name, engine in (("Sample store", "SQLite"), ("@localhost", "Microsoft SQL Server")):
        folder = root / name
        queries = folder / "queries"
        server = engine == "Microsoft SQL Server"
        primary = queries / "Query.sql"
        for filename, script in query_files(server):
            file = queries / filename
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(script)
        values = [name, "127.0.0.1" if server else "", port if server else "",
                  "Nov2026Db" if server else "", "" if server else str(path), "", "", "", "", "", "60" if server else ""]
        profile = dict(engine=engine, live=True, values=values, production=False, read_only=True,
                       manual_commit=False, keep_alive=False, ssh=False, catalog=[[0, 0]],
                       public_ca_path=str(root / "ca.pem") if server else None,
                       query_files=[[engine, list(os.fsencode(primary))]])
        (folder / "connection.json").write_text(json.dumps(profile))
        profiles.append({"folder": list(os.fsencode(folder))})
    (root / "Workspace.json").write_text(json.dumps(dict(version=3, preferences={"appearance": "dark"}, profiles=profiles)))


if __name__ == "__main__":
    if sys.argv[1:] == ["seed"]:
        seed()
    elif sys.argv[1:] == ["check-queries"]:
        check_queries()
    elif len(sys.argv) == 4 and sys.argv[1] == "workspace":
        workspace(Path(sys.argv[2]).resolve(), Path(sys.argv[3]).resolve())
    else:
        raise SystemExit("Use the Explorer sample launcher")
