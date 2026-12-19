"""Build a disposable SQL workspace from fixed synthetic data. No external DB input."""
import json
import os
from pathlib import Path
import re
import shutil
import sys

HERE = Path(__file__).resolve().parent
ENGINES = {
    "postgres": ("PostgreSQL", "PostgreSQL"),
    "mysql": ("MySQL", "MySQL"),
    "sqlserver": ("Microsoft SQL Server", "SQLServer"),
}


def seed(engine, root):
    # Only the launcher's random fixture password may enter this bootstrap stream.
    password = (root / "preview.secret").read_text()
    if not re.fullmatch(r"Pr![a-f0-9]{24}", password):
        raise ValueError("Invalid fixture secret")
    if engine == "postgres":
        print(f"CREATE ROLE preview LOGIN CREATEDB PASSWORD '{password}';")
    elif engine == "mysql":
        print(f"CREATE USER 'preview'@'%' IDENTIFIED BY '{password}' REQUIRE SSL;")
        print("GRANT CREATE, CREATE VIEW, SHOW VIEW, SELECT, INSERT, UPDATE, DELETE, TRIGGER ON previewsandbox.* TO 'preview'@'%';")
    else:
        print(f"CREATE LOGIN preview WITH PASSWORD='{password}';")
        print("GRANT CREATE ANY DATABASE TO preview;\nGO")

    tables = (HERE / "Tables.sql").read_text()
    key = {
        "postgres": "INT GENERATED ALWAYS AS IDENTITY",
        "sqlserver": "INT IDENTITY",
        "mysql": "INT AUTO_INCREMENT",
    }[engine]
    tables += f"CREATE TABLE receipts (id {key} PRIMARY KEY, label VARCHAR(64) NOT NULL);"
    records = (HERE / "Records.sql").read_text()
    records += "INSERT INTO receipts (label) VALUES ('Counter');"
    for db, offset in (("retail", 0), ("retailcopy", 200)):
        if engine == "postgres":
            print(f"CREATE DATABASE {db} OWNER preview;\n\\connect {db}\nSET ROLE preview;")
            print("CREATE SCHEMA archive;")
            schemas = ["public", "archive"]
        elif engine == "mysql":
            print(f"CREATE DATABASE {db};\nUSE {db};")
            print(f"GRANT CREATE, CREATE VIEW, SHOW VIEW, SELECT, INSERT, UPDATE, DELETE, TRIGGER ON {db}.* TO 'preview'@'%';")
            schemas = [db]
        else:
            print(f"CREATE DATABASE {db};\nGO\nUSE [{db}];\nGO\nCREATE SCHEMA archive;\nGO")
            print("CREATE USER preview FOR LOGIN preview WITH DEFAULT_SCHEMA=dbo;")
            print("GRANT SELECT, INSERT, UPDATE, DELETE, VIEW DEFINITION, CREATE TABLE, CREATE SCHEMA, CREATE VIEW TO preview;")
            print("GRANT ALTER ON SCHEMA::dbo TO preview;\nGRANT ALTER ON SCHEMA::archive TO preview;\nGO")
            schemas = ["dbo", "archive"]
        for index, schema in enumerate(schemas):
            marker = f"INSERT INTO locations VALUES (1,'{db} / {schema}',{offset + 100 * index});"
            sql = "\n".join([tables, marker, records])
            if engine == "postgres":
                print(f"SET search_path TO {schema};")
            if engine == "sqlserver":
                # SQL Server has no per-session search_path. The fixture uses
                # only these five table positions and fixed lowercase identifiers.
                sql = re.sub(r"\b(CREATE TABLE|INSERT INTO|REFERENCES|FROM|JOIN) ([a-z_]+)",
                             rf"\1 [{schema}].[\2]", sql)
            print(sql)
            if engine == "sqlserver":
                print("GO")


def workspace(root, folder):
    profiles = []
    for key, (engine, dialect) in ENGINES.items():
        dest = folder / dialect
        dest.mkdir()
        queries = HERE / "Queries"
        files = sorted([*queries.glob("*.sql"), *(queries / dialect).glob("*.sql")],
                       key=lambda p: (p.name != "StartHere.sql", p.name))
        for source in files:
            shutil.copyfile(source, dest / source.name)
        port = (root / f"{key}.port").read_text().strip()
        profiles.append(dict(
            engine=engine, live=True, production=False, read_only=True,
            values=[f"Preview · {dialect}", "127.0.0.1", port, "retail", "", "", "", "", "", "", "30"],
            manual_commit=False, keep_alive=False, ssh=False, catalog=[[0, 0]],
            public_ca_path=str(root / "ca.pem"),
            # DataStudio keeps one primary query link per engine. Other
            # files are separate, named entries in the same QueryFiles tree.
            query_files=[[engine, list(os.fsencode(dest / "StartHere.sql"))]],
            named_query_files=[[engine, list(os.fsencode(dest / f.name))] for f in files[1:]],
        ))
    (folder / "Workspace.json").write_text(json.dumps(dict(version=2, profiles=profiles)))


if __name__ == "__main__":
    temp = Path(sys.argv[2]).resolve()
    if sys.argv[1] in ENGINES:
        seed(sys.argv[1], temp)
    elif sys.argv[1] == "workspace":
        workspace(temp, Path(sys.argv[3]).resolve())
    else:
        raise SystemExit("Use OpenSqlPreview.command")
