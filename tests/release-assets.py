#!/usr/bin/env python3
"""Regression checks for exact-version release names, integrity and safe draft retries."""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packaging/release"))
import assets
import publish


class ReleaseTests(unittest.TestCase):
    def test_version_matches_tag_exactly(self):
        for value in ("1.2.3", "1.2.3-preview.1", "1.2.3-rc.1"):
            self.assertEqual(assets.check_version(value, "v" + value), value)
        for value in ("1.2", "v1.2.3", "01.2.3", "1.2.3-beta.01", "1.2.3-",
                      "1.2.3-preview..1", "1.2.3/path", "1.2.3\n", "1.2.3+", "1.2.3+build.17"):
            with self.assertRaises(ValueError):
                assets.check_version(value)
        with self.assertRaises(ValueError):
            assets.check_version("1.2.3", "v1.2.3-preview.1")

    def test_assemble_rejects_untrusted_and_incomplete_sets(self):
        version = "1.2.3-preview.1"
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            inputs = root / "inputs"
            inputs.mkdir()
            for platform in assets.SUFFIXES:
                folder = inputs / ("release-" + platform)
                folder.mkdir()
                for name in assets.filenames(version, platform):
                    (folder / name).write_bytes(name.encode())
                assets.finish_platform(folder, version, platform)
            output = root / "output"
            assets.assemble(inputs, output, version)
            self.assertEqual(len(list(output.iterdir())), 7)
            self.assertEqual(len((output / "SHA256SUMS").read_text().splitlines()), 6)
            windows = inputs / "release-windows-x64"
            (windows / "private.sql").touch()
            with self.assertRaises(ValueError):
                assets.assemble(inputs, root / "extra", version)
            (windows / "private.sql").unlink()
            portable = windows / f"DataStudio-{version}-windows-x64.exe"
            portable.write_bytes(b"changed")
            with self.assertRaises(ValueError):
                assets.assemble(inputs, root / "wrong-hash", version)
            portable.unlink()
            with self.assertRaises(ValueError):
                assets.assemble(inputs, root / "missing", version)

    def test_draft_accepts_only_matching_uploaded_assets(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "asset"
            path.write_bytes(b"release fixture")
            local = {path.name: path}
            asset = {"name": path.name, "size": path.stat().st_size,
                     "digest": "sha256:" + assets.candidate.sha256(path), "state": "uploaded"}
            self.assertEqual(publish.remote_assets({"assets": [asset]}, local), {"asset"})
            self.assertEqual(publish.remote_assets({"assets": []}, local), set())
            for wrong in ({"size": 1}, {"digest": None}, {"name": "extra"}, {"state": "starter"}):
                with self.assertRaises(ValueError):
                    publish.remote_assets({"assets": [{**asset, **wrong}]}, local)
            with self.assertRaises(ValueError):
                publish.remote_assets({"assets": [asset, asset]}, local)


    def test_stable_backport_preserves_the_newer_update(self):
        releases = [{"tag_name":"v2.0.1", "draft":False, "prerelease":False},
                    {"tag_name":"v3.0.0", "draft":True, "prerelease":False}]
        self.assertFalse(publish.eligible_for_latest("1.9.4", releases))
        self.assertFalse(publish.eligible_for_latest("2.0.2-rc.1", releases))
        self.assertTrue(publish.eligible_for_latest("2.0.2", releases))
        self.assertTrue(publish.eligible_for_latest("1.0.0", []))

    def test_publish_validates_draft_before_switching_visibility(self):
        for version, moved in (("1.2.3-preview.1", False), ("1.2.3", False), ("1.2.3-rc.1", True)):
            with self.subTest(version=version), tempfile.TemporaryDirectory() as temp:
                directory = Path(temp)
                names = set().union(*(assets.filenames(version, p) for p in assets.SUFFIXES))
                for name in names:
                    (directory / name).write_bytes(name.encode())
                (directory / "SHA256SUMS").write_bytes(assets.checksums(directory, names).encode("ascii"))
                revision = "a" * 40
                tag = "v" + version
                record = {}
                writes = []
                tag_checks = []
                def output(*args):
                    if args[0] == "git":
                        return revision
                    if "/git/ref/tags/" in args[-1]:
                        tag_checks.append(tag)
                        return json.dumps({"ref": "refs/tags/" + tag, "object": {"type": "tag", "sha": "tag-object"}})
                    if "/git/tags/" in args[-1]:
                        sha = "moved" if moved and len(tag_checks) > 1 else revision
                        return json.dumps({"object": {"type": "commit", "sha": sha}})
                    self.assertIn("--paginate", args)
                    return json.dumps([[record]] if record else [[]])

                def mutate(args, check):
                    self.assertTrue(check)
                    if args[1:3] == ["release", "create"]:
                        self.assertIn("--draft", args)
                        record.update(id=7, draft=True, assets=[], tag_name=tag, html_url="fixture",
                                      prerelease="--prerelease" in args, target_commitish=revision,
                                      body=args[args.index("--notes") + 1])
                        writes.append("draft")
                    elif args[1:3] == ["release", "upload"]:
                        self.assertTrue(record["draft"])
                        for path in args[4:]:
                            record["assets"].append({"name": path.name, "size": path.stat().st_size,
                                "digest": "sha256:" + assets.candidate.sha256(path), "state":"uploaded"})
                        writes.append("upload")
                    else:
                        self.assertIn("PATCH", args)
                        self.assertEqual(7, len(record["assets"]))
                        self.assertEqual(2, len(tag_checks))
                        self.assertIn("draft=false", args)
                        self.assertIn("make_latest=" + ("false" if "-" in version else "true"), args)
                        record["draft"] = False
                        writes.append("publish")

                env = {"GITHUB_EVENT_NAME":"push", "GITHUB_REF_TYPE":"tag", "GITHUB_REF_NAME":tag,
                       "GITHUB_SHA":revision, "GITHUB_REPOSITORY":"owner/repo"}
                with patch.dict(os.environ, env), patch.object(publish, "cargo_version", return_value=version), \
                        patch.object(assets.candidate, "output", side_effect=output), \
                        patch.object(publish.subprocess, "run", side_effect=mutate):
                    if moved:
                        with self.assertRaisesRegex(ValueError, "current tag"):
                            publish.publish(directory)
                        self.assertEqual(["draft", "upload"], writes)
                        self.assertTrue(record["draft"])
                    else:
                        publish.publish(directory)
                        publish.publish(directory)
                        self.assertEqual(["draft", "upload", "publish"], writes)
                        record["assets"].pop()
                        with self.assertRaisesRegex(ValueError, "Published assets differ"):
                            publish.publish(directory)
                        self.assertEqual(["draft", "upload", "publish"], writes)


if __name__ == "__main__":
    unittest.main()
