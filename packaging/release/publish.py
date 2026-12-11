#!/usr/bin/env python3
"""Stage the binaries in a draft and publish after GitHub confirms every digest."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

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

    def read_release():
        matches = [r for r in list_releases() if r["tag_name"] == tag]
        if not matches:
            return None
        if len(matches) != 1:
            raise ValueError("Multiple releases already refer to this tag")
        release = matches[0]
        if (marker not in (release["body"] or "") or release["prerelease"] != prerelease
                or release["target_commitish"] != revision):
            raise ValueError("This tag belongs to a different release")
        return release
    release = read_release()
    if release is None:
        notes = ("Native packages were built and opened on the listed operating systems. "
                 "Full platform support requires review of the signing and native release gates. "
                 "The Mac apps use local signatures, Windows packages lack a publisher signature, "
                 "and SHA256SUMS provides file integrity checks.\n\n" + marker)
        args = ["gh", "release", "create", tag, "--draft", "--verify-tag", "--target", revision,
                "--title", "DataStudio " + version, "--notes", notes]
        if prerelease:
            args.append("--prerelease")
        subprocess.run(args, check=True)
        release = read_release()
    if not release:
        raise ValueError("Could not find the created draft")
    remaining = sorted(set(local) - remote_assets(release, local))
    if not release["draft"]:
        if remaining:
            raise ValueError("Published assets differ from the verified release")
        print("Verified previously published release: " + release["html_url"])
        return
    if remaining:
        # Do not overwrite an existing asset. A failed upload remains a private draft.
        subprocess.run(["gh", "release", "upload", tag, *(local[n] for n in remaining)], check=True)
    release = read_release()
    if release is None or not release["draft"] or remote_assets(release, local) != set(local):
        raise ValueError("The draft must contain exactly the verified assets before publication")
    make_latest = eligible_for_latest(version, list_releases())
    verify_tag()
    subprocess.run(["gh", "api", "--method", "PATCH", f"{endpoint}/{release['id']}",
                    "-F", "draft=false", "-F", f"prerelease={str(prerelease).lower()}",
                    "-f", f"make_latest={str(make_latest).lower()}", "--silent"], check=True)
    published = read_release()
    if published is None or published["draft"] or remote_assets(published, local) != set(local):
        raise ValueError("Published release verification failed")
    print("Verified all seven published assets: " + published["html_url"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    publish(parser.parse_args().directory.resolve())
