#!/usr/bin/env python3
"""Regression checks for exact-version release names, integrity and safe draft retries."""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch
import zipfile

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packaging/release"))
import assets
import build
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
                if platform == "windows-x64":
                    standalone = folder / f"DataStudio-{version}-windows-x64.exe"
                    portable = folder / f"DataStudio-{version}-windows-x64-portable.zip"
                    with zipfile.ZipFile(portable, "w") as archive:
                        archive.write(standalone, "DataStudio/DataStudio.exe")
                assets.finish_platform(folder, version, platform)
            output = root / "output"
            assets.assemble(inputs, output, version)
            self.assertEqual(len(list(output.iterdir())), 8)
            self.assertEqual(len((output / "SHA256SUMS").read_text().splitlines()), 7)
            windows = inputs / "release-windows-x64"
            (windows / "private.sql").touch()
            with self.assertRaises(ValueError):
                assets.assemble(inputs, root / "extra", version)
            (windows / "private.sql").unlink()
            standalone.write_bytes(b"x" * standalone.stat().st_size)
            names = assets.filenames(version, "windows-x64")
            (windows / "SHA256SUMS").write_bytes(assets.checksums(windows, names).encode("ascii"))
            with self.assertRaisesRegex(ValueError, "standalone Windows executable"):
                assets.assemble(inputs, root / "mismatch", version)
            portable.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "Native checksums differ"):
                assets.assemble(inputs, root / "wrong-hash", version)
            portable.unlink()
            with self.assertRaises(ValueError):
                assets.assemble(inputs, root / "missing", version)

    def test_windows_release_launches_the_same_executable_with_and_without_themes(self):
        version = "1.2.3-preview.1"
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            archive = root / "fixture.zip"
            output = root / "output"
            output.mkdir()
            with zipfile.ZipFile(archive, "w") as package:
                package.writestr("DataStudio/DataStudio.exe", b"synthetic program")
                package.writestr("DataStudio/themes/bearded/catalog.json", b"[]")
            expected = root / "expected"
            expected.write_bytes(b"synthetic program")
            digest = assets.candidate.sha256(expected)
            with patch.dict(os.environ, {"ProgramFiles(x86)": str(root)}), \
                    patch.object(assets.candidate, "verify_pe"), patch.object(build, "run") as run:
                build.build_windows(archive, output, version, digest, root / "work", root)
            standalone = output / f"DataStudio-{version}-windows-x64.exe"
            launched = [call.args[-1] for call in run.call_args_list if "--executable" in call.args]
            self.assertEqual(launched, [root / "work/DataStudio/DataStudio.exe", standalone])
            self.assertFalse((standalone.parent / "themes").exists())
            assets.check_windows_portables(output, version)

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

    def test_upload_refuses_redirects_bad_digests_and_oversized_responses(self):
        with tempfile.TemporaryDirectory() as temp, patch.dict(os.environ, {"GH_TOKEN": "fixture"}), \
                patch.object(publish, "HTTPSConnection") as https:
            path = Path(temp) / "SHA256SUMS"
            path.write_bytes(b"data")
            wrong = json.dumps({"name": path.name, "state": "uploaded", "size": 4,
                                "digest": "sha256:wrong"}).encode()
            response = https.return_value.getresponse.return_value
            for status, data in ((307, b""), (201, wrong), (201, bytes(65537))):
                response.status = status
                response.read.return_value = data
                with self.assertRaises(ValueError):
                    publish.upload_asset("owner/repo", 7, path)
            self.assertEqual(https.call_count, 3)
            self.assertEqual(https.return_value.close.call_count, 3)

    def test_publish_by_id_handles_stale_listings_and_retries(self):
        for version, scenario in (("1.2.3-preview.1", "preview"), ("1.2.3", "stable"),
                                  ("1.2.3-rc.1", "moved"), ("1.2.3", "backport"),
                                  ("1.2.3", "resume"), ("1.2.3", "wrong-id")):
            with self.subTest(scenario=scenario), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                directory = root / "distribution"
                directory.mkdir()
                names = set().union(*(assets.filenames(version, p) for p in assets.SUFFIXES))
                for name in names:
                    (directory / name).write_bytes(name.encode())
                (directory / "SHA256SUMS").write_bytes(assets.checksums(directory, names).encode("ascii"))
                notes = root / "docs/releases" / (version + ".md")
                notes.parent.mkdir(parents=True)
                highlights = '@fixture {owner} "quoted"'
                notes.write_text(highlights, encoding="utf-8")
                revision = "a" * 40
                tag = "v" + version
                endpoint = "repos/owner/repo/releases"
                record = {}
                writes = []
                tag_checks = []
                uploads = set()
                retrying = False
                stale_assets = True

                def output(*args):
                    nonlocal stale_assets
                    if args[0] == "git":
                        return revision
                    self.assertEqual(args[:2], ("gh", "api"))
                    if "/git/ref/tags/" in args[-1]:
                        tag_checks.append(tag)
                        return json.dumps({"ref": "refs/tags/" + tag, "object": {"type": "tag", "sha": "tag-object"}})
                    if "/git/tags/" in args[-1]:
                        sha = "moved" if scenario == "moved" and len(tag_checks) > 1 else revision
                        return json.dumps({"object": {"type": "commit", "sha": sha}})
                    if args[-1] == endpoint + "/7":
                        if scenario == "wrong-id":
                            return json.dumps({**record, "id": 8})
                        if len(uploads) == 8 and stale_assets:
                            stale_assets = False
                            return json.dumps({**record, "assets": record["assets"][:-1]})
                        return json.dumps(record)
                    self.assertIn("--paginate", args)
                    # No newly created release appears in lists until the next run.
                    listings = [record] if retrying else []
                    if scenario == "backport":
                        listings.append({"tag_name": "v2.0.0", "prerelease": False, "draft": False})
                    return json.dumps([listings])

                def mutate(args, **kwargs):
                    self.assertEqual(args[:3], ["gh", "api", "--method"])
                    self.assertEqual(args[-2:], ["--input", "-"])
                    self.assertTrue(kwargs["check"])
                    body = json.loads(kwargs["input"])
                    if args[3] == "POST":
                        self.assertEqual(args[4], endpoint)
                        self.assertFalse(record)
                        self.assertEqual(body["tag_name"], tag)
                        self.assertEqual(body["target_commitish"], revision)
                        self.assertEqual(body["name"], "DataStudio " + version)
                        self.assertIn(highlights, body["body"])
                        self.assertIn(f"<!-- DataStudio native release {tag} {revision} -->", body["body"])
                        self.assertIs(body["draft"], True)
                        self.assertIs(body["prerelease"], "-" in version)
                        record.update(**body, id=7, assets=[], html_url="untagged-placeholder")
                        writes.append("draft")
                    else:
                        self.assertEqual(args[3:5], ["PATCH", endpoint + "/7"])
                        self.assertEqual(8, len(record["assets"]))
                        self.assertGreaterEqual(len(tag_checks), 2)
                        self.assertFalse(stale_assets)
                        self.assertEqual(body, {"draft": False, "prerelease": "-" in version,
                                                "make_latest": str(scenario in ("stable", "resume")).lower()})
                        record.update(**body, html_url="fixture")
                        writes.append("publish")
                    return Mock(stdout=json.dumps(record))

                def upload(method, url, body, headers):
                    self.assertEqual(method, "POST")
                    prefix = "/" + endpoint + "/7/assets?name="
                    self.assertTrue(url.startswith(prefix))
                    self.assertTrue(record["draft"])
                    path = directory / url[len(prefix):]
                    self.assertNotIn(path.name, uploads)
                    self.assertEqual(headers["Content-Type"], "application/octet-stream")
                    self.assertEqual(headers["Content-Length"], str(path.stat().st_size))
                    self.assertEqual(headers["Authorization"], "Bearer fixture")
                    self.assertEqual(body.read(), path.read_bytes())
                    if scenario == "resume" and not retrying and len(uploads) == 2:
                        raise TimeoutError("interrupted")
                    asset = {"name": path.name, "state": "uploaded", "size": path.stat().st_size,
                             "digest": "sha256:" + assets.candidate.sha256(path)}
                    uploads.add(path.name)
                    record["assets"].append(asset)
                    response.read.return_value = json.dumps(asset).encode()

                env = {"GITHUB_EVENT_NAME": "push", "GITHUB_REF_TYPE": "tag", "GITHUB_REF_NAME": tag,
                       "GITHUB_SHA": revision, "GITHUB_REPOSITORY": "owner/repo", "GH_TOKEN": "fixture"}
                with patch.dict(os.environ, env), patch.object(publish, "cargo_version", return_value=version), \
                        patch.object(assets.candidate, "ROOT", root), patch.object(publish.time, "sleep"), \
                        patch.object(assets.candidate, "output", side_effect=output), \
                        patch.object(publish.subprocess, "run", side_effect=mutate), \
                        patch.object(publish, "HTTPSConnection") as https:
                    https.return_value.request.side_effect = upload
                    response = https.return_value.getresponse.return_value
                    response.status = 201
                    if scenario == "wrong-id":
                        with self.assertRaisesRegex(ValueError, "different release"):
                            publish.publish(directory)
                        https.assert_not_called()
                        continue
                    if scenario == "moved":
                        with self.assertRaisesRegex(ValueError, "current tag"):
                            publish.publish(directory)
                        self.assertEqual(["draft"], writes)
                        self.assertTrue(record["draft"])
                        continue
                    if scenario == "resume":
                        with self.assertRaises(TimeoutError):
                            publish.publish(directory)
                        self.assertEqual(len(uploads), 2)
                        retrying = True
                    publish.publish(directory)
                    https.assert_called_with("uploads.github.com", timeout=120)
                    self.assertEqual(uploads, names | {"SHA256SUMS"})
                    retrying = True
                    publish.publish(directory)
                    self.assertEqual(["draft", "publish"], writes)
                    record["assets"].pop()
                    with self.assertRaisesRegex(ValueError, "Published assets differ"):
                        publish.publish(directory)
                    self.assertEqual(["draft", "publish"], writes)


if __name__ == "__main__":
    unittest.main()
