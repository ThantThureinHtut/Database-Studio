#!/usr/bin/env python3
"""Stage the binaries in a draft and publish after GitHub confirms every digest."""
import argparse
from contextlib import closing
from http.client import HTTPSConnection
import json
import os
from pathlib import Path
import subprocess
import sys
import time
from urllib.parse import quote

sys.dont_write_bytecode = True
from assets import SUFFIXES, candidate, cargo_version, checked_inputs, checksums, filenames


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


def change_release(method, endpoint, fields):
    # Pass exactly one JSON document. Release notes can contain @, braces and quotes.
    response = subprocess.run(["gh", "api", "--method", method, endpoint,
                               "--header", "Content-Type: application/json", "--input", "-"],
                              input=json.dumps(fields), text=True, capture_output=True,
                              check=True, timeout=60)
    return json.loads(response.stdout)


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
    if env["GITHUB_EVENT_NAME"] != "push" or env["GITHUB_REF_TYPE"] != "tag":
        raise ValueError("Only the tag push job can write a draft")
    tag = env["GITHUB_REF_NAME"]
    version = cargo_version(tag)
    repo = env["GITHUB_REPOSITORY"]
    revision = candidate.output("git", "rev-parse", "HEAD")
    prerelease = "-" in version

    def verify_tag():
        ref = json.loads(candidate.output("gh", "api", f"repos/{repo}/git/ref/tags/{tag}"))
        if ref["ref"] != "refs/tags/" + tag:
            raise ValueError("GitHub did not return the exact tag")
        target = ref["object"]
        while target["type"] == "tag":
            annotated = json.loads(candidate.output("gh", "api", f"repos/{repo}/git/tags/{target['sha']}"))
            target = annotated["object"]
        if (target["type"] != "commit" or target["sha"] != revision
                or revision != candidate.output("git", "rev-parse", env["GITHUB_SHA"] + "^{commit}")):
            raise ValueError("The current tag must point to the tested release revision")

    verify_tag()
    packages = set().union(*(filenames(version, p) for p in SUFFIXES))
    checked_inputs(directory, packages | {"SHA256SUMS"})
    if (directory / "SHA256SUMS").read_bytes() != checksums(directory, packages).encode("ascii"):
        raise ValueError("The assembled checksum file does not match the release packages")
    local = {name: directory / name for name in packages | {"SHA256SUMS"}}
    endpoint = f"repos/{repo}/releases"
    marker = f"<!-- DataStudio native release {tag} {revision} -->"

    def list_releases():
        # The /tags endpoint can omit a draft. Authenticated listings include drafts.
        pages = json.loads(candidate.output("gh", "api", "--paginate", "--slurp", endpoint + "?per_page=100"))
        return [r for page in pages for r in page]

    def check_identity(release, expected_id=None):
        release_id = release["id"]
        if (type(release_id) is not int or release_id <= 0
                or (expected_id is not None and release_id != expected_id)
                or release["tag_name"] != tag or marker not in (release["body"] or "")
                or release["target_commitish"] != revision or release["prerelease"] is not prerelease
                or type(release["draft"]) is not bool):
            raise ValueError("This tag belongs to a different release")
        return release_id

    # Look up a previous attempt once. A just-created draft may be missing from
    # listings, and its public-facing URL can contain an untagged-* placeholder.
    matches = [r for r in list_releases() if r["tag_name"] == tag or marker in (r.get("body") or "")]
    if len(matches) > 1:
        raise ValueError("Multiple releases already refer to this tag")
    if matches:
        release_id = check_identity(matches[0])
    else:
        created = change_release("POST", endpoint, {
            "tag_name": tag, "target_commitish": revision, "name": "DataStudio " + version,
            "body": release_notes(version, marker), "draft": True, "prerelease": prerelease,
        })
        release_id = check_identity(created)
        if not created["draft"]:
            raise ValueError("GitHub did not create a private draft")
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
    updated = change_release("PATCH", resource, {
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
