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
import plan
import publish


class ReleaseTests(unittest.TestCase):
    def test_event_selection_and_version_precedence(self):
        env = {"GITHUB_EVENT_NAME": "push", "GITHUB_REF_TYPE": "branch",
               "GITHUB_REF_NAME": "main", "BEFORE_SHA": "e" * 40}
        with patch.object(plan, "cargo_version", return_value="1.0.0"), \
                patch.object(plan, "main_bump", return_value=False):
            self.assertEqual(plan.select_version(env), "")
            self.assertEqual(plan.select_version({**env, "GITHUB_EVENT_NAME": "workflow_dispatch"}), "1.0.0")
            for change in ({"GITHUB_EVENT_NAME": "pull_request"}, {"GITHUB_REF_NAME": "other"}):
                with self.assertRaises(ValueError):
                    plan.select_version({**env, **change})
        with patch.dict(os.environ, {"GITHUB_EVENT_NAME": "workflow_dispatch"}), \
                patch.object(publish, "github_write") as write:
            with self.assertRaisesRegex(ValueError, "push"):
                publish.publish(None)
            write.assert_not_called()
        ordered = ["0.9.0", "1.0.0-1", "1.0.0-preview.2", "1.0.0-preview.10", "1.0.0", "1.0.1"]
        self.assertEqual(sorted(reversed(ordered), key=plan.precedence), ordered)

    @unittest.skipIf(sys.version_info < (3, 11), "The release runner uses Python 3.11+")
    def test_main_release_requires_increase_matching_lock_and_new_notes(self):
        with tempfile.TemporaryDirectory() as temp, patch.object(assets.candidate, "ROOT", Path(temp)), \
                patch.object(assets.candidate, "output") as output:
            before = "e" * 40
            version = "1.0.0-preview.2"
            previous = '[package]\nname="datastudio"\nversion="1.0.0-preview.1"'
            path = "docs/releases/" + version + ".md"
            output.side_effect = lambda *args: previous if args[1] == "show" else path
            self.assertFalse(plan.main_bump(before, "1.0.0-preview.1"))
            self.assertFalse(plan.main_bump(before, "0.1.0"))
            with self.assertRaisesRegex(ValueError, "Add docs"):
                plan.main_bump(before, version)
            notes = Path(temp) / path
            notes.parent.mkdir(parents=True)
            notes.write_text("Notes")
            lock = Path(temp) / "Cargo.lock"
            lock.write_text(previous.replace("[package]", "[[package]]"))
            with self.assertRaisesRegex(ValueError, "locked"):
                plan.main_bump(before, version)
            lock.write_text(lock.read_text().replace("preview.1", "preview.2"))
            self.assertTrue(plan.main_bump(before, version))
            output.side_effect = [previous, ""]
            with self.assertRaisesRegex(ValueError, "Add docs"):
                plan.main_bump(before, version)

    def test_json_writes_are_bounded_and_errors_exclude_secrets(self):
        with patch.dict(os.environ, {"GH_TOKEN": "fixture-secret"}), patch.object(publish, "HTTPSConnection") as https:
            connection = https.return_value
            response = connection.getresponse.return_value
            response.getheader.return_value = "FA:C0:1234"
            fields = {"draft": True, "body": "notes"}
            endpoint = "repos/owner/project/releases"
            for status in (301, 403, 422, 503):
                response.status = status
                response.read.return_value = b"fixture-secret"
                with self.assertRaisesRegex(ValueError, f"HTTP {status}") as raised:
                    publish.github_write("POST", endpoint, fields)
                self.assertNotIn("fixture-secret", str(raised.exception))
                self.assertIn("FA:C0:1234", str(raised.exception))
            response.read.assert_not_called()
            response.status = 201
            response.read.return_value = b" " * (1024 * 1024 + 1)
            with self.assertRaisesRegex(ValueError, "size"):
                publish.github_write("POST", endpoint, fields)
            response.read.return_value = b'{"id": 12}'
            for method, status in (("POST", 201), ("PATCH", 200)):
                response.status = status
                self.assertEqual(publish.github_write(method, endpoint, fields), {"id": 12})
                https.assert_called_with("api.github.com", timeout=60)
                self.assertEqual(connection.request.call_args.args, (method, "/" + endpoint))
                self.assertEqual(json.loads(connection.request.call_args.kwargs["body"]), fields)
            self.assertEqual(connection.close.call_count, 7)

    def test_automatic_tag_is_create_only(self):
        with patch.object(assets.candidate, "output") as output, patch.object(publish, "github_write") as write:
            sha = "a" * 40
            tag = "v1.0.0"
            name = "refs/tags/" + tag
            output.return_value = json.dumps([{"ref": name + "-other"}])
            write.return_value = {"ref": name, "object": {"sha": sha}}
            publish.ensure_tag("owner/repo", tag, sha)
            write.assert_called_once_with("POST", "repos/owner/repo/git/refs", {"ref": name, "sha": sha})
            output.return_value = json.dumps([{"ref": name}])
            publish.ensure_tag("owner/repo", tag, sha)
            self.assertEqual(write.call_count, 1)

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
                                  ("1.2.3", "resume"), ("1.2.3", "wrong-id"),
                                  ("1.2.3-preview.2", "automatic"), ("1.2.3-rc.1", "lost-response"),
                                  ("1.2.3-rc.1", "denied"), ("1.2.3-rc.1", "edited")):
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
                    if "/git/matching-refs/" in args[-1]:
                        return "[]"
                    if "/git/ref/tags/" in args[-1]:
                        tag_checks.append(tag)
                        if scenario == "automatic":
                            if len(tag_checks) == 1:
                                raise publish.subprocess.CalledProcessError(1, "gh")
                            return json.dumps({"ref": "refs/tags/" + tag, "object": {"type": "commit", "sha": revision}})
                        return json.dumps({"ref": "refs/tags/" + tag, "object": {"type": "tag", "sha": "tag-object"}})
                    if "/git/tags/" in args[-1]:
                        sha = "moved" if scenario == "moved" and len(tag_checks) > 1 else revision
                        return json.dumps({"object": {"type": "commit", "sha": sha}})
                    if args[-1] == endpoint + "/7":
                        if scenario == "edited":
                            return json.dumps({**record, "body": "changed " + record["body"]})
                        if scenario == "wrong-id":
                            return json.dumps({**record, "id": 8})
                        if len(uploads) == 8 and stale_assets:
                            stale_assets = False
                            return json.dumps({**record, "assets": record["assets"][:-1]})
                        return json.dumps(record)
                    self.assertIn("--paginate", args)
                    # No newly created release appears in lists until the next run.
                    listings = [record] if retrying or (scenario == "lost-response" and record) else []
                    if scenario == "backport":
                        listings.append({"tag_name": "v2.0.0", "prerelease": False, "draft": False})
                    return json.dumps([listings])

                def mutate(method, url, body):
                    if url == "repos/owner/repo/git/refs":
                        self.assertEqual((method, scenario), ("POST", "automatic"))
                        self.assertEqual(body, {"ref": "refs/tags/" + tag, "sha": revision})
                        return {"ref": body["ref"], "object": {"sha": revision}}
                    if method == "POST":
                        self.assertEqual(url, endpoint)
                        self.assertFalse(record)
                        if scenario == "denied":
                            raise publish.GitHubWriteError(method, url, Mock(status=403, getheader=lambda *_: ""))
                        self.assertEqual(body["tag_name"], tag)
                        self.assertEqual(body["target_commitish"], revision)
                        self.assertEqual(body["name"], "DataStudio " + version)
                        self.assertIn(highlights, body["body"])
                        self.assertIn(f"<!-- DataStudio native release {tag} {revision} -->", body["body"])
                        self.assertIs(body["draft"], True)
                        self.assertIs(body["prerelease"], "-" in version)
                        record.update(**body, id=7, assets=[], html_url="untagged-placeholder")
                        writes.append("draft")
                        if scenario == "lost-response":
                            raise TimeoutError("response lost")
                    else:
                        self.assertEqual((method, url), ("PATCH", endpoint + "/7"))
                        self.assertEqual(8, len(record["assets"]))
                        self.assertGreaterEqual(len(tag_checks), 2)
                        self.assertFalse(stale_assets)
                        self.assertEqual(body, {"draft": False, "prerelease": "-" in version,
                                                "make_latest": str(scenario in ("stable", "resume")).lower()})
                        record.update(**body, html_url="fixture")
                        writes.append("publish")
                    return dict(record)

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
                env["VERSION"] = version
                if scenario == "automatic":
                    env.update(GITHUB_REF_TYPE="branch", GITHUB_REF_NAME="main", BEFORE_SHA="e"*40)
                with patch.dict(os.environ, env), patch.object(plan, "cargo_version", return_value=version), \
                        patch.object(plan, "main_bump", return_value=True), \
                        patch.object(assets.candidate, "ROOT", root), patch.object(publish.time, "sleep"), \
                        patch.object(assets.candidate, "output", side_effect=output), \
                        patch.object(publish, "github_write", side_effect=mutate) as write, \
                        patch.object(publish, "HTTPSConnection") as https:
                    https.return_value.request.side_effect = upload
                    response = https.return_value.getresponse.return_value
                    response.status = 201
                    if scenario == "denied":
                        with self.assertRaisesRegex(ValueError, "403"):
                            publish.publish(directory)
                        write.assert_called_once()
                        https.assert_not_called()
                        continue
                    if scenario in ("wrong-id", "edited"):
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
