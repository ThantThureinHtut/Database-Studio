"""Select a build from the checked-out GitHub event without making any writes."""
import os
import re
import sys

sys.dont_write_bytecode = True
from assets import candidate, cargo_version, check_version


def precedence(version):
    core, _, extra = check_version(version).partition("-")
    identifiers = tuple((0, int(p)) if p.isdigit() else (1, p) for p in extra.split("."))
    return tuple(map(int, core.split("."))), not extra, identifiers


def main_bump(before, version):
    # This path only runs on the Ubuntu release runner (Python 3.11+).
    import tomllib

    if not re.fullmatch("[0-9a-f]{40}", before) or before == "0" * 40:
        raise ValueError("Automatic releases require an existing main branch")
    previous = tomllib.loads(candidate.output("git", "show", before + ":Cargo.toml"))["package"]
    if previous["name"] != "datastudio":
        raise ValueError("The previous manifest must identify DataStudio")
    if precedence(version) <= precedence(previous["version"]):
        return False
    path = f"docs/releases/{version}.md"
    notes = candidate.ROOT / path
    if (notes.is_symlink() or not notes.is_file() or not notes.read_text(encoding="utf-8").strip()
            or candidate.output("git", "diff", "--no-renames", "--diff-filter=A", "--name-only",
                                before, "HEAD", "--", path) != path):
        raise ValueError(f"Add {path} in the same push as the version bump")
    locked = tomllib.loads((candidate.ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    if [p["version"] for p in locked["package"] if p["name"] == "datastudio"] != [version]:
        raise ValueError("The locked DataStudio version must match the release version")
    return True


def select_version(env):
    event = env["GITHUB_EVENT_NAME"]
    if event not in ("push", "workflow_dispatch"):
        raise ValueError("Unexpected release event")
    if env["GITHUB_REF_TYPE"] == "tag":
        return cargo_version(env["GITHUB_REF_NAME"])
    version = cargo_version()
    if event == "workflow_dispatch":
        return version
    if env["GITHUB_REF_TYPE"] != "branch" or env["GITHUB_REF_NAME"] != "main":
        raise ValueError("Only main can create a release from a version bump")
    return version if main_bump(env["BEFORE_SHA"], version) else ""


if __name__ == "__main__":
    print(select_version(os.environ))
