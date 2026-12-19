#!/usr/bin/env python3
"""Stage the binaries in a draft and publish after GitHub confirms every digest."""
import argparse
from contextlib import closing
from http.client import HTTPException, HTTPSConnection
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
from urllib.parse import quote

sys.dont_write_bytecode = True
from assets import SUFFIXES, candidate, checked_inputs, checksums, filenames
from plan import select_version


def remote_assets(release, local):
    existing = {}
    for asset in release["assets"]:
        name = asset["name"]
        if (name not in local or name in existing or asset["state"] != "uploaded"
                or asset["size"] != local[name].stat().st_size
                or asset["digest"] != "sha256:" + candidate.sha256(local[name])):
            raise ValueError("A draft asset was unexpected or differs from the verified build: " + name)
        existing[name] = asset
    return set(existing)


def eligible_for_latest(version, releases):
    if "-" in version:
        return False
    current = tuple(map(int, version.split(".")))
    for release in releases:
        tag = release["tag_name"]
        # Historical releases can have custom tags. Compare conventional stable versions only.
        if release["draft"] or release["prerelease"] or not tag.startswith("v"):
            continue
        parts = tag[1:].split(".")
        if len(parts) == 3 and all(part.isascii() and part.isdigit() for part in parts):
            if tuple(map(int, parts)) > current:
                return False
    return True


def release_notes(version, marker):
    path = candidate.ROOT / "docs/releases" / (version + ".md")
    if path.is_symlink():
        raise ValueError("Expected a regular release notes file")
    highlights = path.read_text(encoding="utf-8").strip() if path.is_file() else ""
    status = ("Native packages were built and opened on the listed operating systems. "
              "Full platform support requires review of the signing and native release gates. "
              "Mac apps use local signatures without Apple notarization. Windows and Linux "
              "packages lack publisher signatures. Check the files against SHA256SUMS.")
    return "\n\n".join(part for part in (highlights, status, marker) if part)


class GitHubWriteError(ValueError):
    def __init__(self, method, endpoint, response):
        self.status = response.status
        request_id = response.getheader("X-GitHub-Request-Id", "")
        detail = f"HTTP {self.status}"
        if re.fullmatch(r"[a-fA-F0-9:]{1,100}", request_id):
            detail += f", request {request_id}"
        if self.status == 403:
            detail += ". Check contents write access and the release commit on main"
        elif self.status == 422:
            detail += ". Check the existing tag or draft and the version"
        super().__init__(f"GitHub {method} {endpoint} failed ({detail})")


def github_write(method, endpoint, fields):
    # Never follow a redirect with the workflow token or print the response body.
    body = json.dumps(fields).encode("utf-8")
    headers = {"Authorization": "Bearer " + os.environ["GH_TOKEN"],
               "User-Agent": "DataStudio-Release", "Accept": "application/vnd.github+json",
               "Content-Type": "application/json", "Content-Length": str(len(body))}
    with closing(HTTPSConnection("api.github.com", timeout=60)) as connection:
        connection.request(method, "/" + endpoint, body=body, headers=headers)
        response = connection.getresponse()
        if response.status != {"POST": 201, "PATCH": 200}[method]:
            raise GitHubWriteError(method, endpoint, response)
        payload = response.read(1024 * 1024 + 1)
        if len(payload) > 1024 * 1024:
            raise ValueError("Unexpected GitHub release response size")
        return json.loads(payload)


def ensure_tag(repo, tag, revision):
    # A workflow-created tag cannot be relied on to start another workflow.
    # Create only a missing ref, then verify it in this same job.
    endpoint = f"repos/{repo}/git"
    name = "refs/tags/" + tag
    matches = json.loads(candidate.output("gh", "api", f"{endpoint}/matching-refs/tags/{tag}"))
    if not any(ref["ref"] == name for ref in matches):
        created = github_write("POST", endpoint + "/refs", {"ref": name, "sha": revision})
        if created["ref"] != name or created["object"]["sha"] != revision:
            raise ValueError("GitHub did not create the expected version tag")
        print(f"Created {tag} for tested commit {revision}")


def upload_asset(repo, release_id, path):
    # Never send the workflow token to a server or redirect supplied in release data.
    endpoint = f"/repos/{repo}/releases/{release_id}/assets?name={quote(path.name, safe='')}"
    headers = {"Authorization": "Bearer " + os.environ["GH_TOKEN"],
               "User-Agent": "DataStudio-Release", "Accept": "application/vnd.github+json",
               "Content-Type": "application/octet-stream", "Content-Length": str(path.stat().st_size)}
    with closing(HTTPSConnection("uploads.github.com", timeout=120)) as connection:
        with path.open("rb") as stream:
            connection.request("POST", endpoint, body=stream, headers=headers)
        response = connection.getresponse()
        if response.status != 201:
            raise ValueError(f"Upload failed for {path.name} (HTTP {response.status})")
        payload = response.read(65537)
        if len(payload) > 65536:
            raise ValueError("Unexpected release asset response size")
        asset = json.loads(payload)
    remote_assets({"assets": [asset]}, {path.name: path})


def publish(directory):
    env = os.environ
    if env["GITHUB_EVENT_NAME"] != "push":
        raise ValueError("Only push events can publish")
    version = select_version(env)
    if not version or version != env["VERSION"]:
        raise ValueError("The publish job must match the version selected for native builds")
    tag = "v" + version
    repo = env["GITHUB_REPOSITORY"]
    revision = candidate.output("git", "rev-parse", "HEAD")
    if revision != candidate.output("git", "rev-parse", env["GITHUB_SHA"] + "^{commit}"):
        raise ValueError("The checked out commit differs from the tested revision")
    prerelease = "-" in version

    def verify_tag():
        # Newly created tag refs can take a moment to appear on a read replica.
        for attempt in range(4):
            try:
                ref = json.loads(candidate.output("gh", "api", f"repos/{repo}/git/ref/tags/{tag}"))
                break
            except subprocess.CalledProcessError:
                if attempt == 3:
                    raise
                time.sleep(2 ** attempt)
        if ref["ref"] != "refs/tags/" + tag:
            raise ValueError("GitHub did not return the exact tag")
        target = ref["object"]
        while target["type"] == "tag":
            annotated = json.loads(candidate.output("gh", "api", f"repos/{repo}/git/tags/{target['sha']}"))
            target = annotated["object"]
        if target["type"] != "commit" or target["sha"] != revision:
            raise ValueError("The current tag must point to the tested release revision")

    packages = set().union(*(filenames(version, p) for p in SUFFIXES))
    checked_inputs(directory, packages | {"SHA256SUMS"})
    if (directory / "SHA256SUMS").read_bytes() != checksums(directory, packages).encode("ascii"):
        raise ValueError("The assembled checksum file does not match the release packages")
    local = {name: directory / name for name in packages | {"SHA256SUMS"}}
    endpoint = f"repos/{repo}/releases"
    marker = f"<!-- DataStudio native release {tag} {revision} -->"
    notes = release_notes(version, marker)

    def list_releases():
        # The /tags endpoint can omit a draft. Authenticated listings include drafts.
        pages = json.loads(candidate.output("gh", "api", "--paginate", "--slurp", endpoint + "?per_page=100"))
        return [r for page in pages for r in page]

    def check_identity(release, expected_id=None):
        release_id = release["id"]
        if (type(release_id) is not int or release_id <= 0
                or (expected_id is not None and release_id != expected_id)
                or release["tag_name"] != tag or release["name"] != "DataStudio " + version
                or (release["body"] or "").replace("\r\n", "\n") != notes
                or release["target_commitish"] != revision or release["prerelease"] is not prerelease
                or type(release["draft"]) is not bool):
            raise ValueError("This tag belongs to a different release")
        return release_id

    def existing_release():
        matches = [r for r in list_releases() if r["tag_name"] == tag or marker in (r.get("body") or "")]
        if len(matches) > 1:
            raise ValueError("Multiple releases already refer to this tag")
        if matches:
            check_identity(matches[0])
            return matches[0]
        return None

    existing = existing_release()
    if env["GITHUB_REF_TYPE"] == "branch" and not existing:
        ensure_tag(repo, tag, revision)
    verify_tag()
    if existing:
        release_id = existing["id"]
    else:
        try:
            created = github_write("POST", endpoint, {
                "tag_name": tag, "target_commitish": revision, "name": "DataStudio " + version,
                "body": notes, "draft": True, "prerelease": prerelease,
            })
        except (GitHubWriteError, HTTPException, OSError, json.JSONDecodeError) as error:
            if isinstance(error, GitHubWriteError) and error.status < 500 and error.status != 422:
                raise
            # The POST may already have succeeded. Retry only authenticated reads.
            for delay in (1, 2, 4):
                time.sleep(delay)
                created = existing_release()
                if created:
                    break
            else:
                raise
        release_id = check_identity(created)
        if not created["draft"]:
            raise ValueError("GitHub did not create a private draft")
        print(f"Confirmed private draft {release_id} for {tag}")
    resource = f"{endpoint}/{release_id}"

    def read_release(*, complete=False, published=False):
        # Only retry reads. Interrupted writes must be reconciled by a new run.
        for attempt in range(4):
            try:
                release = json.loads(candidate.output("gh", "api", resource))
            except subprocess.CalledProcessError:
                if attempt == 3:
                    raise
            else:
                check_identity(release, release_id)
                remaining = set(local) - remote_assets(release, local)
                if (not complete or not remaining) and (not published or not release["draft"]):
                    return release, remaining
            if attempt < 3:
                time.sleep(2 ** attempt)
        raise ValueError("GitHub did not confirm the complete release by ID")

    release, remaining = read_release()
    if not release["draft"]:
        if remaining:
            raise ValueError("Published assets differ from the verified release")
        print("Verified previously published release: " + release["html_url"])
        return
    for name in sorted(remaining):
        upload_asset(repo, release_id, local[name])
    release, _ = read_release(complete=True)
    if not release["draft"]:
        raise ValueError("Release visibility changed during upload")
    make_latest = not prerelease and eligible_for_latest(version, list_releases())
    verify_tag()
    updated = github_write("PATCH", resource, {
        "draft": False, "prerelease": prerelease, "make_latest": str(make_latest).lower(),
    })
    check_identity(updated, release_id)
    if updated["draft"]:
        raise ValueError("GitHub did not publish the verified release")
    published, _ = read_release(complete=True, published=True)
    print(f"Verified all {len(local)} published assets: " + published["html_url"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    publish(parser.parse_args().directory.resolve())
