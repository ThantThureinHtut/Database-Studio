import json
from pathlib import Path
import sqlite3
import tempfile
import unittest

from workspace import workspace


class WorkspaceTests(unittest.TestCase):
    def test_saved_profiles_and_queries_are_isolated_and_readable(self):
        with tempfile.TemporaryDirectory() as temp:
            setup = Path(temp).resolve()
            root = setup / "store"
            root.mkdir()
            (setup / "port").write_text("59432")
            (setup / "ca.pem").write_text("test public CA")
            workspace(root, setup)
            saved = json.loads((root / "Workspace.json").read_text())
            self.assertEqual(len(saved["profiles"]), 2)
            for entry in saved["profiles"]:
                folder = Path(bytes(entry["folder"]).decode())
                self.assertEqual(folder.parent, root)
                profile = json.loads((folder / "connection.json").read_text())
                self.assertTrue(profile["live"] and profile["read_only"])
                self.assertNotIn("password", profile)
                if profile["engine"] == "Microsoft SQL Server":
                    self.assertEqual(profile["values"][1:4], ["127.0.0.1", "59432", "Nov2026Db"])
                    self.assertEqual(profile["public_ca_path"], str(root / "ca.pem"))
            self.assertEqual(len(list(root.rglob("*.sql"))), 16)
            with sqlite3.connect(root / "Store.sqlite") as db:
                for path in (root / "Sample store").rglob("*.sql"):
                    db.executescript(path.read_text())
                self.assertEqual(db.execute("SELECT count(*) FROM batch_rows").fetchone(), (125,))
                self.assertEqual(db.execute("SELECT count(*) FROM customer_orders").fetchone(), (6,))
                self.assertEqual(db.execute("PRAGMA integrity_check").fetchone(), ("ok",))
            db.close()
            with self.assertRaises(FileExistsError):
                workspace(root, setup)


if __name__ == "__main__":
    unittest.main()
