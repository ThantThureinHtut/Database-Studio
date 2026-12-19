#!/usr/bin/env python3
"""Validate the release version and assemble the native download files."""
import argparse
import json
from pathlib import Path
import re
import shutil
import sys
import zipfile

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "desktop"))
import candidate

SUFFIXES = {
    "macos-arm64": ["macos-arm64.dmg"],
    "macos-x86_64": ["macos-x86_64.dmg"],
    "windows-x64": ["windows-x64-setup.exe", "windows-x64-portable.zip", "windows-x64.exe"],
    "ubuntu-amd64": ["linux-x86_64.AppImage", "ubuntu-amd64.deb"],
}
CORE = r"(?:0|[1-9][0-9]*)"
IDENT = r"[A-Za-z0-9-]+"
SEMVER = re.compile(rf"{CORE}\.{CORE}\.{CORE}(?:-({IDENT}(?:\.{IDENT})*))?(?:\+{IDENT}(?:\.{IDENT})*)?")


def check_version(version, tag=None):
    match = SEMVER.fullmatch(version)
    if not match or any(part.isdigit() and part.startswith("0") and len(part) > 1
                        for part in (match.group(1) or "").split(".")):
        raise ValueError("Expected a Cargo SemVer version")
    if "+" in version:
        raise ValueError("Release versions must omit +build metadata so update checks can recognize them")
    if tag is not None and tag != "v" + version:
        raise ValueError(f"The tag must exactly match v{version} from Cargo.toml")
    return version


def cargo_version(tag=None):
    metadata = json.loads(candidate.output("cargo", "metadata", "--locked", "--offline",
                                           "--no-deps", "--format-version=1"))
    return check_version(next(p["version"] for p in metadata["packages"] if p["name"] == "datastudio"), tag)


def filenames(version, platform):
    return {"DataStudio-" + version + "-" + suffix for suffix in SUFFIXES[platform]}


def checked_inputs(directory, names):
    if {p.name for p in directory.iterdir()} != names:
        raise ValueError(f"Unexpected or missing release files in {directory}")
    for name in sorted(names):
        path = directory / name
        if not path.is_file() or path.is_symlink() or path.stat().st_size == 0:
            raise ValueError(f"Expected a nonempty regular file: {name}")


def checksums(directory, names):
    return "".join(f"{candidate.sha256(directory / name)}  {name}\n" for name in sorted(names))


def finish_platform(directory, version, platform):
    names = filenames(version, platform)
    checked_inputs(directory, names)
    (directory / "SHA256SUMS").write_bytes(checksums(directory, names).encode("ascii"))


def check_windows_portables(directory, version):
    standalone = directory / f"DataStudio-{version}-windows-x64.exe"
    portable = directory / f"DataStudio-{version}-windows-x64-portable.zip"
    entry = "DataStudio/DataStudio.exe"
    with zipfile.ZipFile(portable) as archive:
        if (archive.namelist().count(entry) != 1
                or archive.getinfo(entry).file_size != standalone.stat().st_size
                or candidate.sha256(zipfile.Path(archive, entry)) != candidate.sha256(standalone)):
            raise ValueError("The standalone Windows executable differs from the portable ZIP")


def assemble(source, destination, version):
    expected = {"release-" + p for p in SUFFIXES}
    if {p.name for p in source.iterdir()} != expected:
        raise ValueError("Expected exactly one artifact from each native runner")
    all_names = set()
    for platform in SUFFIXES:
        folder = source / ("release-" + platform)
        if not folder.is_dir() or folder.is_symlink():
            raise ValueError("Expected a native artifact directory")
        names = filenames(version, platform)
        checked_inputs(folder, names | {"SHA256SUMS"})
        if (folder / "SHA256SUMS").read_bytes() != checksums(folder, names).encode("ascii"):
            raise ValueError("Native checksums differ for " + platform)
        if platform == "windows-x64":
            check_windows_portables(folder, version)
        all_names.update(names)
    destination.mkdir(parents=True, exist_ok=False)
    for platform in SUFFIXES:
        for name in filenames(version, platform):
            shutil.copyfile(source / ("release-" + platform) / name, destination / name)
    (destination / "SHA256SUMS").write_bytes(checksums(destination, all_names).encode("ascii"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    version_parser = commands.add_parser("version")
    version_parser.add_argument("--tag")
    assemble_parser = commands.add_parser("assemble")
    assemble_parser.add_argument("source", type=Path)
    assemble_parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    if args.command == "version":
        print(cargo_version(args.tag))
    else:
        assemble(args.source, args.destination, cargo_version())
